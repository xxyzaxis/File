use std::ffi::c_void;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Once, OnceLock};

use anyhow::{Context, Result, anyhow, ensure};
use fw_convert::audio::{Mp3Sink, PcmSink};
use fw_convert::video::{self, GifWriter, VideoJob, VideoOptions, VideoTarget};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::core::{GUID, HRESULT, HSTRING, Interface, PCWSTR};

pub trait Reporter {
	fn progress(&mut self, Done: f64) -> bool;
	fn note(&mut self, _what: &str) {}
}

#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str("stopped")
	}
}

impl std::error::Error for Stopped {}

static START: Once = Once::new();

fn startup() {

	START.call_once(|| unsafe {
		let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
	});
	unsafe {
		let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
	}

}

type CreateReader = unsafe extern "system" fn(PCWSTR, *mut c_void, *mut *mut c_void) -> HRESULT;
type CreateWriter = unsafe extern "system" fn(PCWSTR, *mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;

fn readwrite_proc(Name: &'static [u8]) -> Result<unsafe extern "system" fn() -> isize> {

	use windows::Win32::System::LibraryLoader::GetProcAddress;
	use windows::core::{PCSTR, w};
	static LIB: OnceLock<usize> = OnceLock::new();
	let Lib = *LIB.get_or_init(|| unsafe { crate::load_system_dll(w!("mfreadwrite.dll")).map_or(0, |h| h.0 as usize) });
	ensure!(Lib != 0, "Media Foundation's reader and writer (mfreadwrite.dll) are not on this PC");
	let Proc = unsafe { GetProcAddress(windows::Win32::Foundation::HMODULE(Lib as *mut c_void), PCSTR(Name.as_ptr())) };
	Proc.ok_or_else(|| anyhow!("mfreadwrite.dll has no {}", String::from_utf8_lossy(&Name[..Name.len() - 1])))

}

fn attributes(N: u32) -> Result<IMFAttributes> {

	let mut a: Option<IMFAttributes> = None;
	unsafe { MFCreateAttributes(&mut a, N)? };
	a.ok_or_else(|| anyhow!("no attributes"))

}

fn create_reader(path: &Path, Attrs: &IMFAttributes) -> Result<IMFSourceReader> {

	let F: CreateReader = unsafe { std::mem::transmute(readwrite_proc(b"MFCreateSourceReaderFromURL\0")?) };
	let Url = HSTRING::from(path.as_os_str());
	let mut Out: *mut c_void = std::ptr::null_mut();
	unsafe { F(PCWSTR(Url.as_ptr()), Attrs.as_raw(), &mut Out).ok()? };
	ensure!(!Out.is_null(), "no reader");
	Ok(unsafe { IMFSourceReader::from_raw(Out) })

}

fn create_writer(path: &Path, Attrs: &IMFAttributes) -> Result<IMFSinkWriter> {

	let F: CreateWriter = unsafe { std::mem::transmute(readwrite_proc(b"MFCreateSinkWriterFromURL\0")?) };
	let Url = HSTRING::from(path.as_os_str());
	let mut Out: *mut c_void = std::ptr::null_mut();
	unsafe { F(PCWSTR(Url.as_ptr()), std::ptr::null_mut(), Attrs.as_raw(), &mut Out).ok()? };
	ensure!(!Out.is_null(), "no writer");
	Ok(unsafe { IMFSinkWriter::from_raw(Out) })

}

fn pack(Hi: u32, Lo: u32) -> u64 {
	((Hi as u64) << 32) | Lo as u64
}

fn unpack(V: u64) -> (u32, u32) {
	((V >> 32) as u32, V as u32)
}

#[derive(Clone, Copy, Debug)]
struct VideoInfo {
	width: u32,
	height: u32,
	fps_num: u32,
	fps_den: u32,
	rotation: u32,
	par: (u32, u32),
}

impl VideoInfo {
	fn fps(&self) -> f64 {
		self.fps_num as f64 / self.fps_den.max(1) as f64
	}

	fn shown(&self) -> (u32, u32) {

		let (N, D) = self.par;
		if N > D && D > 0 { ((self.width as u64 * N as u64 / D as u64) as u32, self.height) } else { (self.width, self.height) }

	}

	fn upright(&self) -> (u32, u32) {

		let (W, h) = self.shown();
		if self.rotation == 90 || self.rotation == 270 { (h, W) } else { (W, h) }

	}
}

fn video_info(T: &IMFMediaType) -> Result<VideoInfo> {

	let (Width, Height) = unpack(unsafe { T.GetUINT64(&MF_MT_FRAME_SIZE) }.context("the video has no size")?);
	ensure!(Width > 0 && Height > 0, "the video has no size");
	let (mut FpsNum, mut FpsDen) = unpack(unsafe { T.GetUINT64(&MF_MT_FRAME_RATE) }.unwrap_or(0));
	if FpsNum == 0 || FpsDen == 0 {
		(FpsNum, FpsDen) = (30, 1);
	}
	let Rotation = unsafe { T.GetUINT32(&MF_MT_VIDEO_ROTATION) }.unwrap_or(0) % 360;
	let Par = unpack(unsafe { T.GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO) }.unwrap_or(pack(1, 1)));
	Ok(VideoInfo { width: Width, height: Height, fps_num: FpsNum, fps_den: FpsDen, rotation: Rotation, par: Par })

}

#[derive(Default, Clone, Copy)]
struct Streams {
	video: Option<u32>,
	audio: Option<u32>,
}

fn find_streams(Reader: &IMFSourceReader) -> Streams {

	let mut S = Streams::default();
	for I in 0..64u32 {
		match unsafe { Reader.GetNativeMediaType(I, 0) } {
			Ok(T) => {
				let Major = unsafe { T.GetGUID(&MF_MT_MAJOR_TYPE) }.unwrap_or_default();
				if Major == MFMediaType_Video && S.video.is_none() {
					S.video = Some(I);
				} else if Major == MFMediaType_Audio && S.audio.is_none() {
					S.audio = Some(I);
				}
			}
			Err(E) if E.code() == MF_E_INVALIDSTREAMNUMBER => break,
			Err(_) => {}
		}
	}
	S

}

fn duration_100ns(Reader: &IMFSourceReader) -> u64 {
	unsafe { Reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION) }
		.ok()
		.and_then(|V| u64::try_from(&V).ok())
		.unwrap_or(0)
}

fn open(Source: &Path) -> Result<(IMFSourceReader, Streams)> {

	startup();
	ensure!(Source.is_file(), "{} is not a file", Source.display());
	let Attrs = attributes(4)?;
	unsafe {
		Attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
		Attrs.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 1)?;
	}
	let Reader = create_reader(Source, &Attrs).with_context(|| format!("Windows cannot open {} as a video", Source.display()))?;
	let Streams = find_streams(&Reader);
	Ok((Reader, Streams))

}

fn select_only(Reader: &IMFSourceReader, Keep: &[u32]) -> Result<()> {

	unsafe {
		Reader.SetStreamSelection(0xFFFF_FFFEu32, false)?;
		for &I in Keep {
			Reader.SetStreamSelection(I, true)?;
		}
	}
	Ok(())

}

fn video_type(Subtype: &GUID, W: u32, h: u32, Info: &VideoInfo) -> Result<IMFMediaType> {
	unsafe {
		let T = MFCreateMediaType()?;
		T.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
		T.SetGUID(&MF_MT_SUBTYPE, Subtype)?;
		T.SetUINT64(&MF_MT_FRAME_SIZE, pack(W, h))?;
		T.SetUINT64(&MF_MT_FRAME_RATE, pack(Info.fps_num, Info.fps_den))?;
		T.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
		T.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
		Ok(T)
	}
}

fn pcm_type(Rate: u32, Channels: u32) -> Result<IMFMediaType> {
	unsafe {
		let T = MFCreateMediaType()?;
		T.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
		T.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
		T.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, Channels)?;
		T.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, Rate)?;
		T.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
		T.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, Channels * 2)?;
		T.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, Rate * Channels * 2)?;
		T.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
		Ok(T)
	}
}

#[derive(Clone, Copy, Debug)]
struct Pcm {
	rate: u32,
	channels: u32,
}

fn setup_audio(Reader: &IMFSourceReader, Idx: u32, MaxChannels: u32) -> Result<Pcm> {

	let Native = unsafe { Reader.GetNativeMediaType(Idx, 0)? };
	let NRate = unsafe { Native.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) }.unwrap_or(48_000).max(8_000);
	let NCh = unsafe { Native.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) }.unwrap_or(2).max(1);
	let Rate = if NRate == 44_100 || NRate == 48_000 { NRate } else { 48_000 };
	let Channels = NCh.min(MaxChannels);
	let mut Last = None;
	for (R, C) in [(Rate, Channels), (NRate, Channels), (NRate, NCh)] {
		match unsafe { Reader.SetCurrentMediaType(Idx, None, &pcm_type(R, C)?) } {
			Ok(()) => {
				let Cur = unsafe { Reader.GetCurrentMediaType(Idx)? };
				let Rate = unsafe { Cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) }.unwrap_or(R);
				let Channels = unsafe { Cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) }.unwrap_or(C);
				return Ok(Pcm { rate: Rate, channels: Channels });
			}
			Err(E) => Last = Some(E),
		}
	}
	Err(anyhow!("the sound of this video cannot be decoded by Windows: {}", Last.map(|E| E.message()).unwrap_or_default()))

}

pub fn run(Job: &VideoJob, Rep: &mut dyn Reporter) -> Result<()> {

	ensure!(Job.source != Job.dest, "a video cannot be converted onto itself");
	match Job.target {
		VideoTarget::Mp4H264 | VideoTarget::Mp4Hevc | VideoTarget::Mp4Av1 => transcode(Job, Rep),
		VideoTarget::M4a => audio_m4a(Job, Rep),
		VideoTarget::Mp3 => audio_mp3(Job, Rep),
		VideoTarget::Wav => audio_wav(Job, Rep),
		VideoTarget::Gif => gif(Job, Rep),
		VideoTarget::FramePng | VideoTarget::FrameJpeg => frame(Job, Rep),
	}

}

fn check(Rep: &mut dyn Reporter, Done: f64) -> Result<()> {
	if Rep.progress(Done.clamp(0.0, 1.0)) { Ok(()) } else { Err(Stopped.into()) }
}

struct Lane {
	reader_idx: u32,
	sink_idx: u32,
	video: bool,
	ended: bool,
	reshape: Option<Reshape>,
}

struct Reshape {
	stride: usize,
	coded_height: usize,
	visible: (u32, u32),
	rotation: u32,
	to: (u32, u32),
}

impl Reshape {
	fn at_native_size(Reader: &IMFSourceReader, Idx: u32, Info: &VideoInfo, ShortSide: Option<u32>) -> Result<Reshape> {
		unsafe {
			let T = video_type(&MFVideoFormat_NV12, 1, 1, Info)?;
			T.DeleteItem(&MF_MT_FRAME_SIZE)?;
			Reader.SetCurrentMediaType(Idx, None, &T).context("Windows cannot read this video's pictures")?;
			let Now = Reader.GetCurrentMediaType(Idx)?;
			let (Cw, Ch) = unpack(Now.GetUINT64(&MF_MT_FRAME_SIZE)?);
			let Stride = Now.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(Cw) as i32;
			ensure!(Stride > 0, "Windows gives this video's pictures upside down");
			let mut Area = [0u8; std::mem::size_of::<MFVideoArea>()];
			let Visible = match Reader.GetNativeMediaType(Idx, 0)?.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut Area, None) {
				Ok(()) => {
					let a: MFVideoArea = std::ptr::read_unaligned(Area.as_ptr().cast());
					((a.Area.cx as u32).min(Cw), (a.Area.cy as u32).min(Ch))
				}
				Err(_) => (Cw, Ch),
			};
			let Shown = VideoInfo { width: Visible.0, height: Visible.1, ..*Info };
			let (Uw, Uh) = Shown.upright();
			let To = video::fit_short_side(Uw, Uh, ShortSide);
			Ok(Reshape { stride: Stride as usize, coded_height: Ch as usize, visible: Visible, rotation: Info.rotation, to: To })
		}
	}

	fn apply(&self, Sample: &IMFSample) -> Result<IMFSample> {
		unsafe {
			let Buffer = Sample.ConvertToContiguousBuffer()?;
			let (mut P, mut Len) = (std::ptr::null_mut::<u8>(), 0u32);
			Buffer.Lock(&mut P, None, Some(&mut Len))?;
			let Src = video::Nv12 {
				data: std::slice::from_raw_parts(P, Len as usize),
				stride: self.stride,
				coded_height: self.coded_height,
				width: self.visible.0 as usize,
				height: self.visible.1 as usize,
			};
			let Picture = video::reshape_nv12(&Src, self.rotation, self.to.0 as usize, self.to.1 as usize);
			Buffer.Unlock()?;
			let Picture = Picture.ok_or_else(|| anyhow!("Windows gave a picture of an unexpected size"))?;
			let Out = MFCreateMemoryBuffer(Picture.len() as u32)?;
			let mut To = std::ptr::null_mut::<u8>();
			Out.Lock(&mut To, None, None)?;
			std::ptr::copy_nonoverlapping(Picture.as_ptr(), To, Picture.len());
			Out.Unlock()?;
			Out.SetCurrentLength(Picture.len() as u32)?;
			let Made = MFCreateSample()?;
			Made.AddBuffer(&Out)?;
			Made.SetSampleTime(Sample.GetSampleTime()?)?;
			Made.SetSampleDuration(Sample.GetSampleDuration().unwrap_or(0))?;
			Ok(Made)
		}
	}
}

fn colour_is_lost(Source: &Path, W: u32, h: u32, Info: &VideoInfo) -> bool {

	let Look = || -> Option<bool> {
		let (Reader, Streams) = open(Source).ok()?;
		let Vidx = Streams.video?;
		select_only(&Reader, &[Vidx]).ok()?;
		unsafe { Reader.SetCurrentMediaType(Vidx, None, &video_type(&MFVideoFormat_NV12, W, h, Info).ok()?) }.ok()?;
		for _ in 0..16 {
			let mut Flags = 0u32;
			let mut Sample: Option<IMFSample> = None;
			unsafe { Reader.ReadSample(Vidx, 0, None, Some(&mut Flags), None, Some(&mut Sample)) }.ok()?;
			if Flags & (0x1u32 | 0x2u32) != 0 {
				return None;
			}
			if let Some(S) = Sample {
				unsafe {
					let Buffer = S.ConvertToContiguousBuffer().ok()?;
					let (mut P, mut Len) = (std::ptr::null_mut::<u8>(), 0u32);
					Buffer.Lock(&mut P, None, Some(&mut Len)).ok()?;
					let Data = std::slice::from_raw_parts(P, Len as usize);
					let Lost = Data[Data.len() / 3 * 2..].iter().all(|&B| B == 0);
					Buffer.Unlock().ok()?;
					return Some(Lost);
				}
			}
		}
		None
	};
	Look() == Some(true)

}

fn pump(Reader: &IMFSourceReader, Writer: &IMFSinkWriter, Lanes: &mut [Lane], Duration: u64, Rep: &mut dyn Reporter) -> Result<()> {

	while Lanes.iter().any(|L| !L.ended) {
		let (mut Actual, mut Flags, mut Ts) = (0u32, 0u32, 0i64);
		let mut Sample: Option<IMFSample> = None;
		unsafe { Reader.ReadSample(0xFFFF_FFFEu32, 0, Some(&mut Actual), Some(&mut Flags), Some(&mut Ts), Some(&mut Sample))? };
		ensure!(Flags & 0x1u32 == 0, "Windows could not read the video to its end");
		let Some(Lane) = Lanes.iter_mut().find(|L| L.reader_idx == Actual) else {
			continue;
		};
		if Flags & 0x2u32 != 0 {
			Lane.ended = true;
			unsafe { Writer.NotifyEndOfSegment(Lane.sink_idx)? };
			continue;
		}
		if Flags & 0x100u32 != 0 {
			unsafe { Writer.SendStreamTick(Lane.sink_idx, Ts)? };
		}
		if let Some(mut S) = Sample {
			if let Some(R) = &Lane.reshape {
				S = R.apply(&S)?;
			}
			unsafe { Writer.WriteSample(Lane.sink_idx, &S).context("Windows' encoder refused a picture or a piece of sound")? };
			if Lane.video || Lanes.len() == 1 {
				if Duration > 0 {
					check(Rep, Ts.max(0) as f64 / Duration as f64 * 0.98)?;
				} else {
					check(Rep, 0.0)?;
				}
			}
		}
	}
	Ok(())

}

fn finish(Writer: &IMFSinkWriter, Rep: &mut dyn Reporter) -> Result<()> {

	check(Rep, 0.98)?;
	unsafe { Writer.Finalize().context("Windows could not finish the file")? };
	check(Rep, 1.0)

}

fn writer_attributes(Container: &GUID, Hardware: bool) -> Result<IMFAttributes> {

	let a = attributes(4)?;
	unsafe {
		a.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, Container)?;
		a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, Hardware as u32)?;
		a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
	}
	Ok(a)

}

fn transcode(Job: &VideoJob, Rep: &mut dyn Reporter) -> Result<()> {

	let Hevc = Job.target == VideoTarget::Mp4Hevc;
	let Av1 = Job.target == VideoTarget::Mp4Av1;
	let (Reader, Streams) = open(&Job.source)?;
	let Vidx = Streams.video.ok_or_else(|| anyhow!("this file has no picture"))?;
	let Native = unsafe { Reader.GetNativeMediaType(Vidx, 0)? };
	let Info = real_rate(&Job.source, video_info(&Native)?);
	let Duration = duration_100ns(&Reader);
	let (Sw, Sh) = Info.upright();
	let (mut W, mut h) = video::fit_short_side(Sw, Sh, Job.options.short_side);
	let Fps = Info.fps();

	let mut Audio = None;
	if let Some(Aidx) = Streams.audio {
		match select_only(&Reader, &[Vidx, Aidx]).and_then(|_| setup_audio(&Reader, Aidx, 2)) {
			Ok(Pcm) => Audio = Some((Aidx, Pcm)),
			Err(E) => Rep.note(&format!("the video is made without its sound: {E:#}")),
		}
	}
	if Audio.is_none() {
		select_only(&Reader, &[Vidx])?;
	}
	unsafe { Reader.SetCurrentMediaType(Vidx, None, &video_type(&MFVideoFormat_NV12, W, h, &Info)?) }
		.context("Windows cannot change this video's size and colours for the encoder")?;
	let mut Reshape = None;
	if colour_is_lost(&Job.source, W, h, &Info) {
		let R = Reshape::at_native_size(&Reader, Vidx, &Info, Job.options.short_side)?;
		(W, h) = (R.to.0, R.to.1);
		Reshape = Some(R);
	}

	let Writer = create_writer(&Job.dest, &writer_attributes(&MFTranscodeContainerType_MPEG4, true)?)?;
	let Share = if Av1 {
		video::AV1_SHARE
	} else if Hevc {
		video::HEVC_SHARE
	} else {
		1.0
	};
	let Bitrate = video::video_bitrate_share(W, h, Fps, Job.options.quality, Share);
	let mut Lanes = Vec::new();
	unsafe {
		let Out = video_type(if Av1 { &MFVideoFormat_AV1 } else if Hevc { &MFVideoFormat_HEVC } else { &MFVideoFormat_H264 }, W, h, &Info)?;
		Out.SetUINT32(&MF_MT_AVG_BITRATE, Bitrate)?;
		if !Hevc && !Av1 {
			Out.SetUINT32(&MF_MT_MPEG2_PROFILE, 100)?;
		}
		let SinkV = Writer.AddStream(&Out)?;
		Writer
			.SetInputMediaType(SinkV, &video_type(&MFVideoFormat_NV12, W, h, &Info)?, None)
			.with_context(|| if Av1 { "this PC's AV1 encoder does not take this video" } else if Hevc { "this PC's HEVC encoder does not take this video" } else { "Windows' H.264 encoder does not take this video" })?;
		Lanes.push(Lane { reader_idx: Vidx, sink_idx: SinkV, video: true, ended: false, reshape: Reshape.take() });
		if let Some((Aidx, Pcm)) = Audio {
			let SinkA = Writer.AddStream(&aac_type(Pcm, Job.options.quality)?)?;
			Writer.SetInputMediaType(SinkA, &pcm_type(Pcm.rate, Pcm.channels)?, None).context("Windows' AAC encoder does not take this sound")?;
			Lanes.push(Lane { reader_idx: Aidx, sink_idx: SinkA, video: false, ended: false, reshape: None });
		}
		Writer.BeginWriting().context("Windows' encoder would not start")?;
	}
	check(Rep, 0.0)?;
	pump(&Reader, &Writer, &mut Lanes, Duration, Rep)?;
	finish(&Writer, Rep)

}

fn real_rate(Source: &Path, mut Info: VideoInfo) -> VideoInfo {

	if let Some(Real) = measure_rate(Source) {
		if (Real - Info.fps()).abs() > Info.fps() * 0.03 {
			(Info.fps_num, Info.fps_den) = video::nice_rate(Real);
		}
	}
	Info

}

fn measure_rate(Source: &Path) -> Option<f64> {

	let (Reader, Streams) = open(Source).ok()?;
	let Vidx = Streams.video?;
	select_only(&Reader, &[Vidx]).ok()?;
	let mut Times = Vec::new();
	while Times.len() < 24 {
		let (mut Flags, mut Ts) = (0u32, 0i64);
		let mut Sample: Option<IMFSample> = None;
		unsafe { Reader.ReadSample(Vidx, 0, None, Some(&mut Flags), Some(&mut Ts), Some(&mut Sample)) }.ok()?;
		if Flags & (0x1u32 | 0x2u32) != 0 {
			break;
		}
		if Sample.is_some() {
			Times.push(Ts);
		}
	}
	video::rate_from_times(&Times)

}

fn aac_type(Pcm: Pcm, Quality: video::VideoQuality) -> Result<IMFMediaType> {
	unsafe {
		let T = MFCreateMediaType()?;
		T.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
		T.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
		T.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
		T.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, Pcm.rate)?;
		T.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, Pcm.channels)?;
		T.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, video::aac_bytes_per_sec(Quality))?;
		T.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 1)?;
		T.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
		T.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)?;
		Ok(T)
	}
}

fn audio_m4a(Job: &VideoJob, Rep: &mut dyn Reporter) -> Result<()> {

	let (Reader, Streams) = open(&Job.source)?;
	let Aidx = Streams.audio.ok_or_else(|| anyhow!("this video has no sound"))?;
	let Duration = duration_100ns(&Reader);
	select_only(&Reader, &[Aidx])?;
	let Pcm = setup_audio(&Reader, Aidx, 2)?;
	let Writer = create_writer(&Job.dest, &writer_attributes(&MFTranscodeContainerType_MPEG4, false)?)?;
	let Sink = unsafe {
		let Sink = Writer.AddStream(&aac_type(Pcm, Job.options.quality)?)?;
		Writer.SetInputMediaType(Sink, &pcm_type(Pcm.rate, Pcm.channels)?, None).context("Windows' AAC encoder does not take this sound")?;
		Writer.BeginWriting().context("Windows' encoder would not start")?;
		Sink
	};
	check(Rep, 0.0)?;
	let mut Lanes = [Lane { reader_idx: Aidx, sink_idx: Sink, video: false, ended: false, reshape: None }];
	pump(&Reader, &Writer, &mut Lanes, Duration, Rep)?;
	finish(&Writer, Rep)

}

fn audio_mp3(Job: &VideoJob, Rep: &mut dyn Reporter) -> Result<()> {

	let (Reader, Streams) = open(&Job.source)?;
	let Aidx = Streams.audio.ok_or_else(|| anyhow!("this video has no sound"))?;
	let Duration = duration_100ns(&Reader);
	select_only(&Reader, &[Aidx])?;
	let Pcm = setup_audio(&Reader, Aidx, 2)?;
	let File = std::fs::OpenOptions::new().write(true).truncate(true).open(&Job.dest)?;
	let mut Sink = Mp3Sink::new(std::io::BufWriter::new(File), Pcm.rate, Pcm.channels as u16, video::mp3_kbps(Job.options.quality))?;
	let mut Samples = Vec::new();
	read_pcm(&Reader, Aidx, Duration, Rep, |Bytes| {
		Samples.clear();
		Samples.extend(Bytes.as_chunks::<2>().0.iter().map(|B| i16::from_le_bytes(*B) as f32 / 32768.0));
		Sink.write(&Samples)
	})?;
	Box::new(Sink).finish()?;
	check(Rep, 1.0)

}

fn read_pcm(Reader: &IMFSourceReader, Aidx: u32, Duration: u64, Rep: &mut dyn Reporter, mut Take: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {

	check(Rep, 0.0)?;
	loop {
		let (mut Flags, mut Ts) = (0u32, 0i64);
		let mut Sample: Option<IMFSample> = None;
		unsafe { Reader.ReadSample(Aidx, 0, None, Some(&mut Flags), Some(&mut Ts), Some(&mut Sample))? };
		ensure!(Flags & 0x1u32 == 0, "Windows could not read the sound to its end");
		if let Some(S) = Sample {
			let Buf = unsafe { S.ConvertToContiguousBuffer()? };
			let (mut P, mut Len) = (std::ptr::null_mut::<u8>(), 0u32);
			unsafe { Buf.Lock(&mut P, None, Some(&mut Len))? };
			let R = if P.is_null() { Ok(()) } else { Take(unsafe { std::slice::from_raw_parts(P, Len as usize) }) };
			unsafe { Buf.Unlock()? };
			R?;
			if Duration > 0 {
				check(Rep, Ts.max(0) as f64 / Duration as f64 * 0.98)?;
			}
		}
		if Flags & 0x2u32 != 0 {
			return Ok(());
		}
	}

}

fn audio_wav(Job: &VideoJob, Rep: &mut dyn Reporter) -> Result<()> {

	let (Reader, Streams) = open(&Job.source)?;
	let Aidx = Streams.audio.ok_or_else(|| anyhow!("this video has no sound"))?;
	let Duration = duration_100ns(&Reader);
	select_only(&Reader, &[Aidx])?;
	let Pcm = setup_audio(&Reader, Aidx, 2)?;
	let File = std::fs::OpenOptions::new().write(true).truncate(true).open(&Job.dest)?;
	let mut Out = std::io::BufWriter::with_capacity(1 << 20, File);
	Out.write_all(&wav_header(Pcm.rate, Pcm.channels, 0))?;
	let mut Bytes: u64 = 0;
	read_pcm(&Reader, Aidx, Duration, Rep, |Data| {
		Out.write_all(Data)?;
		Bytes += Data.len() as u64;
		ensure!(Bytes < u32::MAX as u64 - 64, "the sound is too long for a WAV file (4 GB)");
		Ok(())
	})?;
	Out.flush()?;
	let mut File = Out.into_inner().map_err(|E| E.into_error())?;
	File.seek(SeekFrom::Start(0))?;
	File.write_all(&wav_header(Pcm.rate, Pcm.channels, Bytes as u32))?;
	File.flush()?;
	check(Rep, 1.0)

}

pub fn wav_header(Rate: u32, Channels: u32, Data: u32) -> [u8; 44] {

	let mut h = [0u8; 44];
	let Block = (Channels * 2) as u16;
	h[0..4].copy_from_slice(b"RIFF");
	h[4..8].copy_from_slice(&Data.saturating_add(36).to_le_bytes());
	h[8..16].copy_from_slice(b"WAVEfmt ");
	h[16..20].copy_from_slice(&16u32.to_le_bytes());
	h[20..22].copy_from_slice(&1u16.to_le_bytes());
	h[22..24].copy_from_slice(&(Channels as u16).to_le_bytes());
	h[24..28].copy_from_slice(&Rate.to_le_bytes());
	h[28..32].copy_from_slice(&(Rate * Block as u32).to_le_bytes());
	h[32..34].copy_from_slice(&Block.to_le_bytes());
	h[34..36].copy_from_slice(&16u16.to_le_bytes());
	h[36..40].copy_from_slice(b"data");
	h[40..44].copy_from_slice(&Data.to_le_bytes());
	h

}

struct Frames {
	reader: IMFSourceReader,
	vidx: u32,
	info: VideoInfo,
	duration: u64,
	width: u32,
	height: u32,
	bottom_up: bool,
}

fn open_frames(Source: &Path, Size: impl Fn(u32, u32) -> (u32, u32)) -> Result<Frames> {

	let (Reader, Streams) = open(Source)?;
	let Vidx = Streams.video.ok_or_else(|| anyhow!("this file has no picture"))?;
	let Info = real_rate(Source, video_info(&unsafe { Reader.GetNativeMediaType(Vidx, 0)? })?);
	let Duration = duration_100ns(&Reader);
	select_only(&Reader, &[Vidx])?;
	let (Sw, Sh) = Info.upright();
	let (W, h) = Size(Sw, Sh);
	unsafe { Reader.SetCurrentMediaType(Vidx, None, &video_type(&MFVideoFormat_RGB32, W, h, &Info)?) }
		.context("Windows cannot give this video's pictures as colours")?;
	let Cur = unsafe { Reader.GetCurrentMediaType(Vidx)? };
	let (Width, Height) = unpack(unsafe { Cur.GetUINT64(&MF_MT_FRAME_SIZE) }.unwrap_or(pack(W, h)));
	let BottomUp = unsafe { Cur.GetUINT32(&MF_MT_DEFAULT_STRIDE) }.is_ok_and(|S| (S as i32) < 0);
	Ok(Frames { reader: Reader, vidx: Vidx, info: Info, duration: Duration, width: Width, height: Height, bottom_up: BottomUp })

}

impl Frames {
	fn rgba(&self, Sample: &IMFSample) -> Result<(u32, u32, Vec<u8>)> {

		let (W, h) = (self.width as usize, self.height as usize);
		let Buf = unsafe { Sample.ConvertToContiguousBuffer()? };
		let (mut P, mut Len) = (std::ptr::null_mut::<u8>(), 0u32);
		unsafe { Buf.Lock(&mut P, None, Some(&mut Len))? };
		let result = (|| {
			ensure!(!P.is_null() && Len as usize >= W * h * 4, "a picture of the video came back too short");
			let Src = unsafe { std::slice::from_raw_parts(P, W * h * 4) };
			let mut Out = vec![0u8; W * h * 4];
			for Y in 0..h {
				let From = if self.bottom_up { h - 1 - Y } else { Y };
				let (S, D) = (&Src[From * W * 4..(From + 1) * W * 4], &mut Out[Y * W * 4..(Y + 1) * W * 4]);
				for (Sp, Dp) in S.chunks_exact(4).zip(D.chunks_exact_mut(4)) {
					Dp.copy_from_slice(&[Sp[2], Sp[1], Sp[0], 255]);
				}
			}
			Ok(Out)
		})();
		unsafe { Buf.Unlock()? };
		let Pixels = result?;
		Ok((self.width, self.height, Pixels))

	}

	fn next(&self) -> Result<Option<(i64, IMFSample)>> {
		loop {
			let (mut Flags, mut Ts) = (0u32, 0i64);
			let mut Sample: Option<IMFSample> = None;
			unsafe { self.reader.ReadSample(self.vidx, 0, None, Some(&mut Flags), Some(&mut Ts), Some(&mut Sample))? };
			ensure!(Flags & 0x1u32 == 0, "Windows could not read the video");
			if let Some(S) = Sample {
				return Ok(Some((Ts, S)));
			}
			if Flags & 0x2u32 != 0 {
				return Ok(None);
			}
		}
	}
}

fn frame(Job: &VideoJob, Rep: &mut dyn Reporter) -> Result<()> {

	let Limit = Job.options.short_side;
	let Frames = open_frames(&Job.source, |W, h| match Limit {
		Some(L) if L >= 2 && L < W.min(h) => video::fit_short_side(W, h, Limit),
		_ => (W, h),
	})?;
	check(Rep, 0.0)?;
	let Target = (Job.options.at_secs.max(0.0) * 1e7) as i64;
	let Target = if Frames.duration > 0 { Target.min(Frames.duration as i64) } else { Target };
	if Target > 0 {
		let Pos = PROPVARIANT::from(Target);
		unsafe { Frames.reader.SetCurrentPosition(&GUID::zeroed(), &Pos)? };
	}
	let mut Last = None;
	let mut Found = None;
	for _ in 0..50_000 {
		match Frames.next()? {
			Some((Ts, S)) => {
				if Ts >= Target.saturating_sub(10_000) {
					Found = Some(S);
					break;
				}
				Last = Some(S);
			}
			None => break,
		}
	}
	let Sample = Found.or(Last).ok_or_else(|| anyhow!("the video has no picture at that time"))?;
	check(Rep, 0.5)?;
	let (W, h, Rgba) = Frames.rgba(&Sample)?;
	let Format = if Job.target == VideoTarget::FrameJpeg { fw_convert::PictureFormat::Jpeg } else { fw_convert::PictureFormat::Png };
	let Options = fw_convert::PictureOptions { quality: Job.options.quality.jpeg_quality(), max_side: None, ..Default::default() };
	let Bytes = fw_convert::encode_picture(fw_convert::Picture { width: W, height: h, rgba: &Rgba }, Format, &Options)?;
	std::fs::write(&Job.dest, Bytes)?;
	check(Rep, 1.0)

}

fn gif(Job: &VideoJob, Rep: &mut dyn Reporter) -> Result<()> {

	let Side = Job.options.gif_side;
	let Frames = open_frames(&Job.source, |W, h| video::fit_long_side(W, h, Side))?;
	let Secs = Frames.duration as f64 / 1e7;
	let Fps = video::gif_fps(Job.options.fps, Secs);
	let Step = 1e7 / Fps;
	let (W, h) = (Frames.width, Frames.height);
	let File = std::fs::OpenOptions::new().write(true).truncate(true).open(&Job.dest)?;
	let mut gif = GifWriter::new(std::io::BufWriter::new(File), W, h)?;
	check(Rep, 0.0)?;
	let mut Base: Option<i64> = None;
	let mut NextCell = 0u64;
	let mut Pending: Option<(u64, Vec<u8>)> = None;
	let Cs = |N: u64| (100.0 * N as f64 / Fps).round() as u64;
	while let Some((Ts, Sample)) = Frames.next()? {
		let Base = *Base.get_or_insert(Ts);
		let Cell = ((Ts - Base).max(0) as f64 / Step).floor() as u64;
		if Cell < NextCell {
			continue;
		}
		let (Fw, Fh, Pixels) = Frames.rgba(&Sample)?;
		ensure!((Fw, Fh) == (W, h), "the video changed its size in the middle");
		if let Some((PrevCell, mut Prev)) = Pending.take() {
			gif.push(&mut Prev, (Cs(Cell) - Cs(PrevCell)).clamp(2, 65_535) as u16)?;
		}
		Pending = Some((Cell, Pixels));
		NextCell = Cell + 1;
		if Frames.duration > 0 {
			check(Rep, (Ts - Base) as f64 / Frames.duration as f64 * 0.98)?;
		}
	}
	if let Some((Cell, mut Last)) = Pending {
		gif.push(&mut Last, video::gif_delay(Cell, Fps))?;
	}
	ensure!(gif.frames() > 0, "the video has no pictures");
	let mut Out = gif.finish()?;
	Out.flush()?;
	check(Rep, 1.0)

}

fn encoder_listed(Category: GUID, Major: GUID, Subtype: GUID) -> bool {

	startup();
	let Output = MFT_REGISTER_TYPE_INFO { guidMajorType: Major, guidSubtype: Subtype };
	let Flags = MFT_ENUM_FLAG(MFT_ENUM_FLAG_SYNCMFT.0 | MFT_ENUM_FLAG_ASYNCMFT.0 | MFT_ENUM_FLAG_HARDWARE.0 | MFT_ENUM_FLAG_LOCALMFT.0);
	let mut List: *mut Option<IMFActivate> = std::ptr::null_mut();
	let mut N = 0u32;
	let IsOk = unsafe { MFTEnumEx(Category, Flags, None, Some(&Output), &mut List, &mut N) }.is_ok();
	if !List.is_null() {
		for I in 0..N as usize {
			drop(unsafe { std::ptr::read(List.add(I)) });
		}
		unsafe { CoTaskMemFree(Some(List as *const c_void)) };
	}
	IsOk && N > 0

}

pub fn encoders() -> fw_convert::Encoders {
	fw_convert::Encoders {
		hevc: encoder_listed(MFT_CATEGORY_VIDEO_ENCODER, MFMediaType_Video, MFVideoFormat_HEVC),
		av1: encoder_listed(MFT_CATEGORY_VIDEO_ENCODER, MFMediaType_Video, MFVideoFormat_AV1),
	}
}

pub fn encoders_cached() -> fw_convert::Encoders {

	static ANSWER: OnceLock<fw_convert::Encoders> = OnceLock::new();
	static ASKED: Once = Once::new();
	if let Some(a) = ANSWER.get() {
		return *a;
	}
	ASKED.call_once(|| {
		let _ = std::thread::Builder::new().name("fw-encoder-probe".into()).spawn(|| {
			let _ = ANSWER.set(encoders());
		});
	});
	fw_convert::Encoders::default()

}

pub fn default_options() -> VideoOptions {
	VideoOptions::default()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_wav_header_counts_its_bytes() {

		let h = wav_header(48_000, 2, 1000);
		assert_eq!(&h[0..4], b"RIFF");
		assert_eq!(u32::from_le_bytes(h[4..8].try_into().unwrap()), 1036);
		assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()), 48_000);
		assert_eq!(u32::from_le_bytes(h[28..32].try_into().unwrap()), 192_000, "bytes a second");
		assert_eq!(u16::from_le_bytes(h[32..34].try_into().unwrap()), 4, "bytes a sample frame");
		assert_eq!(u32::from_le_bytes(h[40..44].try_into().unwrap()), 1000);

	}

	#[test]
	fn the_pcs_encoders_are_listed() {

		let E = encoders();
		println!("encoders on this PC: {E:?}");

	}

	#[test]
	fn a_size_packs_and_unpacks() {

		assert_eq!(unpack(pack(1920, 1080)), (1920, 1080));
		let Info = VideoInfo { width: 720, height: 480, fps_num: 30000, fps_den: 1001, rotation: 0, par: (32, 27) };
		assert_eq!(Info.shown(), (853, 480), "a DVD's wide pixels make the shown picture wider");
		assert!((Info.fps() - 29.97).abs() < 0.01);

	}

	#[test]
	fn live_probe_on_a_folder_of_samples() {

		let (Some(Src), Some(Out)) = (std::env::var_os("FW_VIDEO_SAMPLES"), std::env::var_os("FW_VIDEO_OUT")) else { return };
		let Out = std::path::PathBuf::from(Out);
		std::fs::create_dir_all(&Out).unwrap();
		struct Print;
		impl Reporter for Print {
			fn progress(&mut self, _: f64) -> bool {
				true
			}
			fn note(&mut self, What: &str) {
				println!("  note: {What}");
			}
		}
		let Only = std::env::var("FW_VIDEO_TARGETS").unwrap_or_default();
		let mut Failures = 0;
		for Entry in std::fs::read_dir(Src).unwrap().flatten() {
			let path = Entry.path();
			if !fw_convert::is_video(&fw_convert::ext_of(&path)) {
				continue;
			}
			for Target in VideoTarget::ALL {
				if !Only.is_empty() && !Only.split(',').any(|K| K == Target.key()) {
					continue;
				}
				let Dest = fw_convert::video::reserve_new(&Out, &format!("{}.{}", path.file_name().unwrap().to_string_lossy(), Target.ext())).unwrap();
				let Opts = VideoOptions { at_secs: 1.0, ..VideoOptions::default() };
				let T0 = std::time::Instant::now();
				let R = run(&VideoJob { source: path.clone(), dest: Dest.clone(), target: Target, options: Opts }, &mut Print);
				match R {
					Ok(()) => println!("OK   {} -> {} ({} bytes, {:?})", path.display(), Dest.display(), std::fs::metadata(&Dest).map_or(0, |m| m.len()), T0.elapsed()),
					Err(E) => {
						Failures += 1;
						println!("FAIL {} as {:?}: {E:#}", path.display(), Target);
						let _ = std::fs::remove_file(&Dest);
					}
				}
			}
		}
		println!("{Failures} failures");

	}

	#[test]
	fn a_file_that_is_no_video_is_an_error() {

		let Dir = std::env::temp_dir().join(format!("fw-convert-video-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let (Src, Dst) = (Dir.join("broken.mp4"), Dir.join("out.mp4"));
		std::fs::write(&Src, b"this is not a movie").unwrap();
		std::fs::write(&Dst, b"").unwrap();
		struct Quiet;
		impl Reporter for Quiet {
			fn progress(&mut self, _: f64) -> bool {
				true
			}
		}
		let Job = VideoJob { source: Src, dest: Dst, target: VideoTarget::Mp4H264, options: VideoOptions::default() };
		assert!(run(&Job, &mut Quiet).is_err());
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoTarget {
	Mp4H264,
	Mp4Hevc,
	Mp4Av1,
	M4a,
	Mp3,
	Wav,
	Gif,
	FramePng,
	FrameJpeg,
}

impl VideoTarget {
	pub const ALL: [VideoTarget; 9] = [Self::Mp4H264, Self::Mp4Hevc, Self::Mp4Av1, Self::M4a, Self::Mp3, Self::Wav, Self::Gif, Self::FramePng, Self::FrameJpeg];

	pub fn ext(self) -> &'static str {
		match self {
			Self::Mp4H264 | Self::Mp4Hevc | Self::Mp4Av1 => "mp4",
			Self::M4a => "m4a",
			Self::Mp3 => "mp3",
			Self::Wav => "wav",
			Self::Gif => "gif",
			Self::FramePng => "png",
			Self::FrameJpeg => "jpg",
		}
	}

	pub fn key(self) -> &'static str {
		match self {
			Self::Mp4H264 => "h264",
			Self::Mp4Hevc => "hevc",
			Self::Mp4Av1 => "av1",
			Other => Other.ext(),
		}
	}

	pub fn of_key(Word: &str) -> Option<Self> {
		Some(match Word.trim_start_matches('.').to_ascii_lowercase().as_str() {
			"mp4" | "h264" | "avc" => Self::Mp4H264,
			"hevc" | "h265" => Self::Mp4Hevc,
			"av1" => Self::Mp4Av1,
			"m4a" | "aac" => Self::M4a,
			"mp3" => Self::Mp3,
			"wav" => Self::Wav,
			"gif" => Self::Gif,
			"png" => Self::FramePng,
			"jpg" | "jpeg" => Self::FrameJpeg,
			_ => return None,
		})
	}

	pub fn label(self) -> &'static str {
		match self {
			Self::Mp4H264 => "MP4 (H.264)",
			Self::Mp4Hevc => "MP4 (HEVC)",
			Self::Mp4Av1 => "MP4 (AV1)",
			Self::M4a => "M4A (AAC)",
			Self::Mp3 => "MP3",
			Self::Wav => "WAV",
			Self::Gif => "GIF",
			Self::FramePng => "PNG",
			Self::FrameJpeg => "JPEG",
		}
	}

	pub fn has_picture(self) -> bool {
		!matches!(self, Self::M4a | Self::Mp3 | Self::Wav)
	}

	pub fn is_audio(self) -> bool {
		matches!(self, Self::M4a | Self::Mp3 | Self::Wav)
	}

	pub fn is_frame(self) -> bool {
		matches!(self, Self::FramePng | Self::FrameJpeg)
	}
}

const VIDEO_EXTS: &[&str] = &["mp4", "m4v", "mov", "mkv", "avi", "wmv", "asf", "3gp", "3g2", "webm", "mpg", "mpeg", "m2ts", "mts", "mxf", "dvr-ms", "wtv"];

pub fn is_video(Ext: &str) -> bool {
	VIDEO_EXTS.contains(&Ext)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Encoders {
	pub hevc: bool,
	pub av1: bool,
}

pub fn video_targets<'a>(Exts: impl IntoIterator<Item = &'a str>, Have: Encoders) -> Vec<VideoTarget> {

	let mut Any = false;
	for Ext in Exts {
		if !is_video(Ext) {
			return Vec::new();
		}
		Any = true;
	}
	if !Any {
		return Vec::new();
	}
	VideoTarget::ALL.into_iter().filter(|T| (Have.hevc || *T != VideoTarget::Mp4Hevc) && (Have.av1 || *T != VideoTarget::Mp4Av1)).collect()

}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoQuality {
	Low,
	Medium,
	High,
}

impl VideoQuality {
	pub fn from_percent(Q: u8) -> Self {
		match Q {
			0..=40 => Self::Low,
			41..=90 => Self::Medium,
			_ => Self::High,
		}
	}

	pub fn from_row(I: usize) -> Self {
		match I {
			0 => Self::Low,
			2 => Self::High,
			_ => Self::Medium,
		}
	}

	fn bits_per_pixel(self) -> f64 {
		match self {
			Self::Low => 0.045,
			Self::Medium => 0.08,
			Self::High => 0.13,
		}
	}

	pub fn jpeg_quality(self) -> u8 {
		match self {
			Self::Low => 70,
			Self::Medium => 90,
			Self::High => 97,
		}
	}

	fn key(self) -> &'static str {
		match self {
			Self::Low => "low",
			Self::Medium => "medium",
			Self::High => "high",
		}
	}

	fn of_key(S: &str) -> Option<Self> {
		Some(match S {
			"low" => Self::Low,
			"medium" => Self::Medium,
			"high" => Self::High,
			_ => return None,
		})
	}
}

pub const HEVC_SHARE: f64 = 0.65;
pub const AV1_SHARE: f64 = 0.55;

pub const GIF_MAX_FRAMES: u32 = 600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoOptions {
	pub short_side: Option<u32>,
	pub quality: VideoQuality,
	pub fps: u32,
	pub gif_side: u32,
	pub at_secs: f64,
}

impl Default for VideoOptions {
	fn default() -> Self {
		Self { short_side: None, quality: VideoQuality::Medium, fps: 10, gif_side: 480, at_secs: 0.0 }
	}
}

pub fn fit_short_side(W: u32, H: u32, Limit: Option<u32>) -> (u32, u32) {

	let Even = |V: u32| (V & !1).max(2);
	let Short = W.min(H);
	match Limit {
		Some(L) if L >= 2 && L < Short => {
			let Scale = |V: u32| Even(((V as f64 * L as f64 / Short as f64 / 2.0).round() * 2.0) as u32);
			(Scale(W), Scale(H))
		}
		_ => (Even(W), Even(H)),
	}

}

pub fn fit_long_side(W: u32, H: u32, Side: u32) -> (u32, u32) {

	let Long = W.max(H);
	let Side = Side.max(1);
	if Long <= Side {
		return (W.max(1), H.max(1));
	}
	let Scale = |V: u32| ((V as u64 * Side as u64 + Long as u64 / 2) / Long as u64).max(1) as u32;
	(Scale(W), Scale(H))

}

pub fn video_bitrate(W: u32, H: u32, Fps: f64, Quality: VideoQuality, Hevc: bool) -> u32 {
	video_bitrate_share(W, H, Fps, Quality, if Hevc { HEVC_SHARE } else { 1.0 })
}

pub fn video_bitrate_share(W: u32, H: u32, Fps: f64, Quality: VideoQuality, Share: f64) -> u32 {

	let Bits = W as f64 * H as f64 * Fps.clamp(1.0, 120.0) * Quality.bits_per_pixel() * Share;
	(Bits as u64).clamp(250_000, 60_000_000) as u32

}

pub fn rate_from_times(Times: &[i64]) -> Option<f64> {

	if Times.len() < 8 {
		return None;
	}
	let mut Sorted = Times.to_vec();
	Sorted.sort_unstable();
	let mut Gaps: Vec<i64> = Sorted.windows(2).map(|W| W[1] - W[0]).filter(|G| *G > 0).collect();
	Gaps.sort_unstable();
	let Middle = *Gaps.get(Gaps.len() / 2)?;
	Some(1e7 / Middle as f64)

}

pub fn nice_rate(Fps: f64) -> (u32, u32) {

	const COMMON: [(u32, u32); 10] = [(24_000, 1001), (24, 1), (25, 1), (30_000, 1001), (30, 1), (50, 1), (60_000, 1001), (60, 1), (120, 1), (15, 1)];
	for Tolerance in [0.0005, 0.015] {
		for (N, D) in COMMON.iter().filter(|(_, D)| *D == 1).chain(COMMON.iter().filter(|(_, D)| *D != 1)) {
			let Rate = *N as f64 / *D as f64;
			if (Fps - Rate).abs() <= Rate * Tolerance {
				return (*N, *D);
			}
		}
	}
	(Fps.round().clamp(1.0, 120.0) as u32, 1)

}

pub fn aac_bytes_per_sec(Quality: VideoQuality) -> u32 {
	match Quality {
		VideoQuality::Low => 12_000,
		VideoQuality::Medium => 16_000,
		VideoQuality::High => 24_000,
	}
}

pub fn mp3_kbps(Quality: VideoQuality) -> u32 {
	match Quality {
		VideoQuality::Low => 128,
		VideoQuality::Medium => 192,
		VideoQuality::High => 256,
	}
}

pub struct Nv12<'a> {
	pub data: &'a [u8],
	pub stride: usize,
	pub coded_height: usize,
	pub width: usize,
	pub height: usize,
}

pub fn reshape_nv12(Src: &Nv12, Rotation: u32, Dw: usize, Dh: usize) -> Option<Vec<u8>> {

	let Need = Src.stride.checked_mul(Src.coded_height + Src.height / 2)?;
	if Src.width < 2 || Src.height < 2 || Dw < 2 || Dh < 2 || Src.stride < Src.width || Src.coded_height < Src.height || Src.data.len() < Need {
		return None;
	}
	let mut Out = vec![0u8; Dw * Dh * 3 / 2];
	let (Luma, Colour) = Out.split_at_mut(Dw * Dh);
	reshape_plane(&Src.data[..], Src.stride, (Src.width, Src.height), 1, Rotation, Luma, (Dw, Dh));
	reshape_plane(&Src.data[Src.stride * Src.coded_height..], Src.stride, (Src.width / 2, Src.height / 2), 2, Rotation, Colour, (Dw / 2, Dh / 2));
	Some(Out)

}

fn reshape_plane(Src: &[u8], Stride: usize, (W, H): (usize, usize), Channels: usize, Rotation: u32, Out: &mut [u8], (Dw, Dh): (usize, usize)) {

	let Turned = Rotation == 90 || Rotation == 270;
	let (Uw, Uh) = if Turned { (H, W) } else { (W, H) };
	let Spots = |N: usize, From: usize| -> Vec<(usize, usize, u32)> {
		(0..N)
			.map(|I| {
				let At = ((I as f64 + 0.5) * From as f64 / N as f64 - 0.5).clamp(0.0, (From - 1) as f64);
				let A = At as usize;
				(A, (A + 1).min(From - 1), ((At - A as f64) * 256.0) as u32)
			})
			.collect()
	};
	let (Xs, Ys) = (Spots(Dw, Uw), Spots(Dh, Uh));
	let Index = |X: usize, Y: usize| {
		let (Sx, Sy) = match Rotation {
			90 => (Y, H - 1 - X),
			180 => (W - 1 - X, H - 1 - Y),
			270 => (W - 1 - Y, X),
			_ => (X, Y),
		};
		Sy * Stride + Sx * Channels
	};
	for (Row, &(Y0, Y1, Fy)) in Out.chunks_exact_mut(Dw * Channels).zip(&Ys) {
		for (Px, &(X0, X1, Fx)) in Row.chunks_exact_mut(Channels).zip(&Xs) {
			let (A, b, C, D) = (Index(X0, Y0), Index(X1, Y0), Index(X0, Y1), Index(X1, Y1));
			for (K, V) in Px.iter_mut().enumerate() {
				let Top = Src[A + K] as u32 * (256 - Fx) + Src[b + K] as u32 * Fx;
				let Bottom = Src[C + K] as u32 * (256 - Fx) + Src[D + K] as u32 * Fx;
				*V = ((Top * (256 - Fy) + Bottom * Fy + 32_768) >> 16) as u8;
			}
		}
	}

}

pub fn gif_fps(Asked: u32, DurationSecs: f64) -> f64 {

	let Asked = Asked.clamp(1, 30) as f64;
	if DurationSecs > 0.0 { Asked.min(GIF_MAX_FRAMES as f64 / DurationSecs).max(1.0) } else { Asked }

}

pub fn gif_delay(K: u64, Fps: f64) -> u16 {

	let At = |N: u64| (100.0 * N as f64 / Fps).round() as u64;
	(At(K + 1) - At(K)).clamp(2, 65_535) as u16

}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoJob {
	pub source: PathBuf,
	pub dest: PathBuf,
	pub target: VideoTarget,
	pub options: VideoOptions,
}

impl VideoJob {
	pub fn to_args(&self) -> Vec<String> {
		vec![
			self.source.to_string_lossy().into_owned(),
			self.dest.to_string_lossy().into_owned(),
			self.target.key().into(),
			self.options.short_side.unwrap_or(0).to_string(),
			self.options.quality.key().into(),
			self.options.fps.to_string(),
			self.options.gif_side.to_string(),
			format!("{}", (self.options.at_secs.max(0.0) * 1000.0).round() as u64),
		]
	}

	pub fn from_args(Args: &[String]) -> Option<Self> {

		let [Source, Dest, Target, Short, Quality, Fps, GifSide, AtMs] = Args else { return None };
		let Short: u32 = Short.parse().ok()?;
		Some(Self {
			source: PathBuf::from(Source),
			dest: PathBuf::from(Dest),
			target: VideoTarget::of_key(Target)?,
			options: VideoOptions {
				short_side: (Short > 0).then_some(Short),
				quality: VideoQuality::of_key(Quality)?,
				fps: Fps.parse::<u32>().ok()?.clamp(1, 30),
				gif_side: GifSide.parse::<u32>().ok()?.clamp(16, 4096),
				at_secs: AtMs.parse::<u64>().ok()? as f64 / 1000.0,
			},
		})

	}
}

pub fn reserve_new(Dir: &Path, Name: &str) -> std::io::Result<PathBuf> {

	for N in 1u32.. {
		let path = Dir.join(crate::candidate_name(Name, N));
		match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
			Ok(_) => return Ok(path),
			Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => continue,
			Err(E) => return Err(E),
		}
	}
	unreachable!("the loop only ends by returning")

}

pub struct GifWriter<W: std::io::Write> {
	encoder: gif::Encoder<W>,
	width: u16,
	height: u16,
	frames: u32,
}

impl<W: std::io::Write> GifWriter<W> {
	pub fn new(Out: W, Width: u32, Height: u32) -> anyhow::Result<Self> {

		anyhow::ensure!((1..=65_535).contains(&Width) && (1..=65_535).contains(&Height), "a GIF cannot be {Width}x{Height}");
		let mut Encoder = gif::Encoder::new(Out, Width as u16, Height as u16, &[])?;
		Encoder.set_repeat(gif::Repeat::Infinite)?;
		Ok(Self { encoder: Encoder, width: Width as u16, height: Height as u16, frames: 0 })

	}

	pub fn push(&mut self, Rgba: &mut [u8], DelayCs: u16) -> anyhow::Result<()> {

		anyhow::ensure!(Rgba.len() == self.width as usize * self.height as usize * 4, "the frame's data does not fit the GIF's size");
		let mut Frame = gif::Frame::from_rgba_speed(self.width, self.height, Rgba, 10);
		Frame.delay = DelayCs;
		self.encoder.write_frame(&Frame)?;
		self.frames += 1;
		Ok(())

	}

	pub fn finish(self) -> anyhow::Result<W> {
		Ok(self.encoder.into_inner()?)
	}

	pub fn frames(&self) -> u32 {
		self.frames
	}
}

pub fn rotate_rgba(Rgba: &[u8], W: u32, H: u32, Degrees: u32) -> (u32, u32, Vec<u8>) {

	let (W, H) = (W as usize, H as usize);
	let Px = |X: usize, Y: usize| &Rgba[(Y * W + X) * 4..(Y * W + X) * 4 + 4];
	match Degrees % 360 {
		90 => {
			let mut Out = Vec::with_capacity(Rgba.len());
			for Y in 0..W {
				for X in 0..H {
					Out.extend_from_slice(Px(Y, H - 1 - X));
				}
			}
			(H as u32, W as u32, Out)
		}
		180 => {
			let mut Out = Vec::with_capacity(Rgba.len());
			for Y in (0..H).rev() {
				for X in (0..W).rev() {
					Out.extend_from_slice(Px(X, Y));
				}
			}
			(W as u32, H as u32, Out)
		}
		270 => {
			let mut Out = Vec::with_capacity(Rgba.len());
			for Y in 0..W {
				for X in 0..H {
					Out.extend_from_slice(Px(W - 1 - Y, X));
				}
			}
			(H as u32, W as u32, Out)
		}
		_ => (W as u32, H as u32, Rgba.to_vec()),
	}

}

pub const CLI_WORDS: &str = "mp4|hevc|av1|m4a|mp3|wav";

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_selection_of_videos_is_offered_the_video_targets_and_nothing_else_is() {

		let Every = Encoders { hevc: true, av1: true };
		let All = video_targets(["mp4", "mkv"], Every);
		assert_eq!(All, VideoTarget::ALL.to_vec());
		let NoHevc = video_targets(["mov"], Encoders { hevc: false, av1: false });
		assert!(!NoHevc.contains(&VideoTarget::Mp4Hevc), "HEVC only where the PC has the encoder");
		assert!(!NoHevc.contains(&VideoTarget::Mp4Av1), "AV1 only where the PC has the encoder");
		assert!(video_targets(["mov"], Encoders { hevc: false, av1: true }).contains(&VideoTarget::Mp4Av1));
		assert!(NoHevc.contains(&VideoTarget::Mp3), "MP3 everywhere: the encoder is ours");
		assert!(NoHevc.contains(&VideoTarget::Mp4H264) && NoHevc.contains(&VideoTarget::Gif));
		assert!(video_targets(["mp4", "txt"], Every).is_empty(), "not all videos");
		assert!(video_targets([], Every).is_empty());
		assert!(video_targets(["ts"], Every).is_empty(), "a .ts is TypeScript until proven otherwise");
		assert!(video_targets(["gif"], Every).is_empty(), "a gif is a picture, the picture converter's");

	}

	#[test]
	fn the_cli_words_name_the_targets() {

		assert_eq!(VideoTarget::of_key("MP4"), Some(VideoTarget::Mp4H264));
		assert_eq!(VideoTarget::of_key(".h265"), Some(VideoTarget::Mp4Hevc));
		assert_eq!(VideoTarget::of_key("AV1"), Some(VideoTarget::Mp4Av1));
		assert_eq!(VideoTarget::of_key("jpeg"), Some(VideoTarget::FrameJpeg));
		assert_eq!(VideoTarget::of_key("docx"), None);
		for T in VideoTarget::ALL {
			assert_eq!(VideoTarget::of_key(T.key()), Some(T), "{T:?} is found again by its own key");
		}

	}

	#[test]
	fn a_size_keeps_its_shape_stays_even_and_never_grows() {

		assert_eq!(fit_short_side(1920, 1080, Some(720)), (1280, 720));
		assert_eq!(fit_short_side(1080, 1920, Some(720)), (720, 1280), "a portrait video limits its short side too");
		assert_eq!(fit_short_side(1920, 1080, None), (1920, 1080));
		assert_eq!(fit_short_side(640, 360, Some(1080)), (640, 360), "never bigger");
		assert_eq!(fit_short_side(1919, 1079, None), (1918, 1078), "odd sides are made even");
		assert_eq!(fit_short_side(3840, 2160, Some(480)), (854, 480));
		assert_eq!(fit_long_side(1920, 1080, 480), (480, 270));
		assert_eq!(fit_long_side(200, 100, 480), (200, 100));

	}

	#[test]
	fn the_bitrate_follows_the_picture_and_stays_in_bounds() {

		let Q = VideoQuality::Medium;
		let Hd = video_bitrate(1920, 1080, 30.0, Q, false);
		assert!((4_500_000..5_500_000).contains(&Hd), "1080p30 at medium is about 5 Mbit/s, got {Hd}");
		assert!(video_bitrate(1920, 1080, 30.0, Q, true) < Hd, "HEVC needs less");
		assert!(video_bitrate_share(1920, 1080, 30.0, Q, AV1_SHARE) < video_bitrate(1920, 1080, 30.0, Q, true), "AV1 needs less still");
		assert!(video_bitrate(1920, 1080, 30.0, VideoQuality::High, false) > Hd);
		assert!(video_bitrate(1920, 1080, 30.0, VideoQuality::Low, false) < Hd);
		assert_eq!(video_bitrate(64, 64, 1.0, Q, false), 250_000, "a floor");
		assert_eq!(video_bitrate(7680, 4320, 120.0, VideoQuality::High, false), 60_000_000, "a ceiling");
		assert_eq!(VideoQuality::from_percent(90), VideoQuality::Medium, "the CLI's default gives the middle");
		assert_eq!(VideoQuality::from_percent(30), VideoQuality::Low);
		assert_eq!(VideoQuality::from_percent(100), VideoQuality::High);

	}

	#[test]
	fn a_long_gif_gets_fewer_frames_a_second_and_the_delays_do_not_drift() {

		assert_eq!(gif_fps(10, 20.0), 10.0);
		assert_eq!(gif_fps(10, 300.0), 2.0, "600 frames over five minutes");
		assert_eq!(gif_fps(10, 100_000.0), 1.0, "never below one");
		assert_eq!(gif_fps(10, 0.0), 10.0, "an unknown length keeps the asked rate");
		let Total: u32 = (0..15).map(|K| gif_delay(K, 15.0) as u32).sum();
		assert_eq!(Total, 100, "15 frames at 15 per second last exactly one second");
		assert_eq!(gif_delay(0, 10.0), 10);

	}

	#[test]
	fn a_job_survives_its_trip_through_the_helper_arguments() {

		let Job = VideoJob {
			source: PathBuf::from(r"C:\a b\clip.mkv"),
			dest: PathBuf::from(r"C:\a b\clip.mp4"),
			target: VideoTarget::Mp4Hevc,
			options: VideoOptions { short_side: Some(720), quality: VideoQuality::High, fps: 15, gif_side: 640, at_secs: 12.5 },
		};
		assert_eq!(VideoJob::from_args(&Job.to_args()), Some(Job));
		let mut Args = VideoJob {
			source: "a".into(),
			dest: "b".into(),
			target: VideoTarget::Gif,
			options: VideoOptions::default(),
		}
		.to_args();
		assert!(VideoJob::from_args(&Args).is_some());
		Args[2] = "docx".into();
		assert_eq!(VideoJob::from_args(&Args), None, "a target it does not know");
		assert_eq!(VideoJob::from_args(&Args[..3]), None, "too few");

	}

	#[test]
	fn the_real_frame_rate_comes_from_the_times_and_is_made_a_common_one() {

		let Ts: Vec<i64> = [0, 33, 67, 100, 133, 167, 200, 233, 267, 300].iter().map(|Ms| Ms * 10_000).collect();
		let mut Shuffled = Ts.clone();
		Shuffled.swap(2, 3);
		let R = rate_from_times(&Shuffled).unwrap();
		assert!((R - 30.0).abs() < 0.5, "{R}");
		assert_eq!(nice_rate(R), (30, 1));
		assert_eq!(rate_from_times(&Ts[..5]), None, "too few to tell");
		assert_eq!(rate_from_times(&[5; 10]), None, "times that do not move");
		assert_eq!(nice_rate(29.97), (30_000, 1001));
		assert_eq!(nice_rate(23.98), (24_000, 1001));
		assert_eq!(nice_rate(14.99), (15, 1));
		assert_eq!(nice_rate(37.2), (37, 1));
		assert_eq!(nice_rate(0.2), (1, 1));

	}

	#[test]
	fn a_reserved_name_is_never_one_that_exists() {

		let Dir = std::env::temp_dir().join(format!("fw-video-reserve-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let A = reserve_new(&Dir, "clip.mp4").unwrap();
		let b = reserve_new(&Dir, "clip.mp4").unwrap();
		assert_eq!(A.file_name().unwrap(), "clip.mp4");
		assert_eq!(b.file_name().unwrap(), "clip (2).mp4");
		assert_eq!(std::fs::metadata(&A).unwrap().len(), 0);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_gif_written_frame_by_frame_reads_back_with_its_delays() {

		use image::AnimationDecoder;
		let mut Out = Vec::new();
		{
			let mut G = GifWriter::new(&mut Out, 4, 2).unwrap();
			G.push(&mut [255u8, 0, 0, 255].repeat(8), 10).unwrap();
			G.push(&mut [0u8, 0, 255, 255].repeat(8), 20).unwrap();
			assert!(G.push(&mut [0u8; 12], 5).is_err(), "a frame of the wrong size");
			assert_eq!(G.frames(), 2);
			G.finish().unwrap();
		}
		let Frames = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(Out)).unwrap().into_frames().collect_frames().unwrap();
		assert_eq!(Frames.len(), 2);
		assert_eq!(Frames[0].buffer().dimensions(), (4, 2));
		assert_eq!(Frames[0].delay().numer_denom_ms(), (100, 1));
		assert_eq!(Frames[1].delay().numer_denom_ms(), (200, 1));
		assert_eq!(Frames[0].buffer().get_pixel(0, 0).0, [255, 0, 0, 255]);
		assert_eq!(Frames[1].buffer().get_pixel(3, 1).0, [0, 0, 255, 255]);

	}

	#[test]
	fn a_picture_is_turned_clockwise_by_quarters() {

		let A = [1u8, 0, 0, 255];
		let b = [2u8, 0, 0, 255];
		let Src: Vec<u8> = [A, b].concat();
		let (W, H, Out) = rotate_rgba(&Src, 2, 1, 90);
		assert_eq!((W, H), (1, 2));
		assert_eq!(Out, [A, b].concat());
		let (W, H, Out) = rotate_rgba(&Src, 2, 1, 180);
		assert_eq!((W, H), (2, 1));
		assert_eq!(Out, [b, A].concat());
		let (W, H, Out) = rotate_rgba(&Src, 2, 1, 270);
		assert_eq!((W, H), (1, 2));
		assert_eq!(Out, [b, A].concat());
		assert_eq!(rotate_rgba(&Src, 2, 1, 0).2, Src);
		assert_eq!(rotate_rgba(&Src, 2, 1, 360).2, Src);

	}
}

#[cfg(test)]
mod reshape_tests {
	use super::{Nv12, reshape_nv12};

	fn source() -> Vec<u8> {

		let mut D = vec![0u8; 6 * 4 + 6];
		D[..4].copy_from_slice(&[1, 2, 3, 4]);
		D[6..10].copy_from_slice(&[5, 6, 7, 8]);
		D[24..28].copy_from_slice(&[10, 20, 30, 40]);
		D

	}

	fn run(Rotation: u32, Dw: usize, Dh: usize) -> Vec<u8> {

		let D = source();
		reshape_nv12(&Nv12 { data: &D, stride: 6, coded_height: 4, width: 4, height: 2 }, Rotation, Dw, Dh).unwrap()

	}

	#[test]
	fn padding_is_dropped_and_pictures_turn_clockwise() {

		assert_eq!(run(0, 4, 2), [1, 2, 3, 4, 5, 6, 7, 8, 10, 20, 30, 40]);
		assert_eq!(run(180, 4, 2), [8, 7, 6, 5, 4, 3, 2, 1, 30, 40, 10, 20]);
		assert_eq!(run(90, 2, 4), [5, 1, 6, 2, 7, 3, 8, 4, 10, 20, 30, 40]);
		assert_eq!(run(270, 2, 4), [4, 8, 3, 7, 2, 6, 1, 5, 30, 40, 10, 20]);

	}

	#[test]
	fn a_short_buffer_is_refused() {

		let D = [0u8; 10];
		assert!(reshape_nv12(&Nv12 { data: &D, stride: 4, coded_height: 4, width: 4, height: 4 }, 0, 4, 4).is_none());

	}
}

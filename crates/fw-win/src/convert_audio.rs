use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Once;

use anyhow::{Context, bail};
use fw_convert::audio::{AudioFormat, AudioOptions, AudioReader, PcmSink, create_new_in, output_bits, plain_output, transcode};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::{GUID, Interface, PCWSTR};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutputType {
	pub rate: u32,
	pub channels: u16,
	pub bps: u32,
}

fn pick_rate(Rates: &[u32], WantRate: u32, RateIsAsked: bool) -> Option<u32> {

	if Rates.contains(&WantRate) {
		return Some(WantRate);
	}
	let ExactFraction = if RateIsAsked { None } else { Rates.iter().copied().filter(|R| WantRate % R == 0).max() };
	ExactFraction.or_else(|| Rates.iter().copied().min_by_key(|R| (R.abs_diff(WantRate), u32::MAX - R)))

}

pub fn pick_output(Types: &[OutputType], WantRate: u32, WantChannels: u16, WantBps: u32, RateIsAsked: bool) -> Option<usize> {

	let WithChannels: Vec<usize> = (0..Types.len()).filter(|&I| Types[I].channels == WantChannels).collect();
	let Rates: Vec<u32> = WithChannels.iter().map(|&I| Types[I].rate).collect();
	let Rate = pick_rate(&Rates, WantRate, RateIsAsked)?;
	WithChannels.into_iter().filter(|&I| Types[I].rate == Rate).min_by_key(|&I| (Types[I].bps.abs_diff(WantBps), Types[I].bps))

}

static START: Once = Once::new();

fn startup() {

	START.call_once(|| unsafe {
		let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
	});
	unsafe {
		let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
	}

}

fn aac_types() -> anyhow::Result<(Vec<OutputType>, Vec<IMFMediaType>)> {

	let Collection = unsafe { MFTranscodeGetAudioOutputAvailableTypes(&MFAudioFormat_AAC, MFT_ENUM_FLAG_ALL.0 as u32, None) }
		.map_err(|E| anyhow::anyhow!("this Windows has no AAC encoder ({E})"))?;
	let N = unsafe { Collection.GetElementCount() }?;
	let (mut Infos, mut Types) = (Vec::new(), Vec::new());
	for I in 0..N {
		let Ok(Unknown) = (unsafe { Collection.GetElement(I) }) else { continue };
		let Ok(Ty) = Unknown.cast::<IMFMediaType>() else { continue };
		let Get = |Key: &GUID| unsafe { Ty.GetUINT32(Key) }.ok();
		let (Some(Rate), Some(Channels), Some(Bytes)) = (Get(&MF_MT_AUDIO_SAMPLES_PER_SECOND), Get(&MF_MT_AUDIO_NUM_CHANNELS), Get(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND)) else { continue };
		Infos.push(OutputType { rate: Rate, channels: Channels as u16, bps: Bytes.saturating_mul(8) });
		Types.push(Ty);
	}
	if Infos.is_empty() {
		bail!("this Windows has no AAC encoder");
	}
	Ok((Infos, Types))

}

struct MfSink {
	writer: IMFSinkWriter,
	rate: u32,
	channels: usize,
	frames: u64,
}

impl MfSink {
	fn new(path: &Path, Target: &IMFMediaType, Rate: u32, Channels: u16) -> anyhow::Result<Self> {
		unsafe {
			let Wide: Vec<u16> = path.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
			let Stream = MFCreateFile(MF_ACCESSMODE_READWRITE, MF_OPENMODE_RESET_IF_EXIST, MF_FILEFLAGS_NONE, PCWSTR(Wide.as_ptr()))?;
			let mut Attrs = None;
			MFCreateAttributes(&mut Attrs, 1)?;
			let Attrs = Attrs.context("no attributes")?;
			Attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
			let Writer = MFCreateSinkWriterFromURL(PCWSTR::null(), &Stream, &Attrs)?;
			Target.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
			let Index = Writer.AddStream(Target)?;
			let Input = MFCreateMediaType()?;
			Input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
			Input.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
			Input.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, Channels as u32)?;
			Input.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, Rate)?;
			Input.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
			Input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, Channels as u32 * 2)?;
			Input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, Rate * Channels as u32 * 2)?;
			Input.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
			Writer.SetInputMediaType(Index, &Input, None).map_err(|E| anyhow::anyhow!("the AAC encoder does not take this sound ({E})"))?;
			Writer.BeginWriting()?;
			Ok(Self { writer: Writer, rate: Rate, channels: Channels as usize, frames: 0 })
		}
	}
}

impl PcmSink for MfSink {
	fn write(&mut self, Interleaved: &[f32]) -> anyhow::Result<()> {

		if Interleaved.is_empty() {
			return Ok(());
		}
		let Bytes = Interleaved.len() * 2;
		unsafe {
			let Buffer = MFCreateMemoryBuffer(Bytes as u32)?;
			let mut Data = std::ptr::null_mut();
			Buffer.Lock(&mut Data, None, None)?;
			let Dst = std::slice::from_raw_parts_mut(Data as *mut i16, Interleaved.len());
			for (D, &X) in Dst.iter_mut().zip(Interleaved) {
				*D = (X * 32768.0).round().clamp(-32768.0, 32767.0) as i16;
			}
			Buffer.Unlock()?;
			Buffer.SetCurrentLength(Bytes as u32)?;
			let Sample = MFCreateSample()?;
			Sample.AddBuffer(&Buffer)?;
			let Frames = (Interleaved.len() / self.channels) as u64;
			Sample.SetSampleTime((self.frames * 10_000_000 / self.rate as u64) as i64)?;
			Sample.SetSampleDuration((Frames * 10_000_000 / self.rate as u64) as i64)?;
			self.writer.WriteSample(0, &Sample).map_err(|E| anyhow::anyhow!("the encoder failed ({E})"))?;
			self.frames += Frames;
		}
		Ok(())

	}

	fn finish(self: Box<Self>) -> anyhow::Result<()> {
		unsafe { self.writer.Finalize() }.map_err(|E| anyhow::anyhow!("the file could not be finished ({E})"))
	}
}

pub fn convert_file(
	Source: &Path,
	Format: AudioFormat,
	Options: &AudioOptions,
	OnDest: &dyn Fn(&Path),
	Progress: &mut dyn FnMut(f32),
	Cancel: &dyn Fn() -> bool,
) -> anyhow::Result<Option<PathBuf>> {

	let Reader = AudioReader::open(Source)?;
	let (SrcRate, SrcCh, SrcBits) = (Reader.sample_rate, Reader.channels, Reader.bits_per_sample);
	let Dir = Source.parent().with_context(|| format!("{} has no folder", Source.display()))?;
	let (WantRate, WantCh) = plain_output(SrcRate, SrcCh, Format, Options);
	let (Rate, Channels, Target) = match Format {
		AudioFormat::M4a => {
			startup();
			let (Infos, Types) = aac_types()?;
			let I = pick_output(&Infos, WantRate, WantCh, Options.bitrate_kbps.saturating_mul(1000), Options.sample_rate.is_some())
				.with_context(|| format!("the AAC encoder has no {WantCh}-channel sound"))?;
			(Infos[I].rate, Infos[I].channels, Some(Types[I].clone()))
		}
		AudioFormat::Mp3 => {
			let Rate = pick_rate(&fw_convert::mp3::RATES, WantRate, Options.sample_rate.is_some()).context("MP3 has no sample rate")?;
			(Rate, WantCh, None)
		}
		AudioFormat::Wav | AudioFormat::Flac => (WantRate, WantCh, None),
	};
	let (File, Dest) = create_new_in(Dir, &fw_convert::target_name(Source, Format.ext()))?;
	OnDest(&Dest);
	let Made = (|| -> anyhow::Result<bool> {
		let Sink: Box<dyn PcmSink> = match Format {
			AudioFormat::Wav => Box::new(fw_convert::audio::WavSink::new(BufWriter::new(File), Rate, Channels, output_bits(Options, SrcBits))?),
			AudioFormat::Flac => Box::new(fw_convert::audio::FlacSink::new(BufWriter::new(File), Rate, Channels, output_bits(Options, SrcBits))?),
			AudioFormat::Mp3 => Box::new(fw_convert::audio::Mp3Sink::new(BufWriter::new(File), Rate, Channels, Options.bitrate_kbps)?),
			AudioFormat::M4a => {
				drop(File);
				Box::new(MfSink::new(&Dest, Target.as_ref().context("no encoder type")?, Rate, Channels)?)
			}
		};
		transcode(Reader, Rate, Channels, Sink, Progress, Cancel)
	})();
	match Made {
		Ok(true) => {
			if Options.keep_tags {
				if let Err(E) = fw_convert::audio::copy_tags(Source, &Dest, Format) {
					log::warn!("convert audio: {}: {E:#}", Source.display());
				}
			}
			Ok(Some(Dest))
		}
		Ok(false) => {
			let _ = std::fs::remove_file(&Dest);
			Ok(None)
		}
		Err(E) => {
			let _ = std::fs::remove_file(&Dest);
			Err(E)
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn t(Rate: u32, Channels: u16, Kbps: u32) -> OutputType {
		OutputType { rate: Rate, channels: Channels, bps: Kbps * 1000 }
	}

	#[test]
	fn the_nearest_output_type_is_picked() {

		let Types = [t(44_100, 2, 128), t(44_100, 2, 192), t(48_000, 2, 192), t(48_000, 1, 96), t(44_100, 1, 64)];
		assert_eq!(pick_output(&Types, 44_100, 2, 200_000, false), Some(1));
		assert_eq!(pick_output(&Types, 48_000, 2, 128_000, true), Some(2));
		assert_eq!(pick_output(&Types, 44_100, 1, 128_000, false), Some(4));
		assert_eq!(pick_output(&Types, 88_200, 2, 192_000, false), Some(1));
		assert_eq!(pick_output(&Types, 96_000, 2, 192_000, false), Some(2));
		assert_eq!(pick_output(&Types, 32_000, 2, 128_000, false), Some(0), "nearest: 44.1 kHz");
		assert_eq!(pick_output(&Types, 40_000, 2, 128_000, true), Some(0));
		assert_eq!(pick_output(&Types, 44_100, 6, 128_000, false), None, "no six-channel type");

	}

	#[test]
	fn mp3_gets_the_nearest_rate_it_has() {

		let Pick = |Want, Asked| pick_rate(&fw_convert::mp3::RATES, Want, Asked);
		assert_eq!(Pick(44_100, false), Some(44_100));
		assert_eq!(Pick(96_000, false), Some(48_000));
		assert_eq!(Pick(88_200, false), Some(44_100));
		assert_eq!(Pick(22_050, true), Some(32_000), "no rate under 32 kHz");

	}

	#[test]
	fn a_wav_becomes_every_format() {

		use fw_convert::audio::{AudioReader, WavSink};
		let Dir = std::env::temp_dir().join(format!("fw-convert-audio-win-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Wav = Dir.join("tone.wav");
		let mut S = WavSink::new(std::fs::File::create(&Wav).unwrap(), 44_100, 2, 16).unwrap();
		let Tone: Vec<f32> = (0..44_100 * 2).flat_map(|I| {
			let X = (2.0 * std::f32::consts::PI * 440.0 * (I / 2) as f32 / 44_100.0).sin() * 0.4;
			[X, X]
		}).collect();
		S.write(&Tone).unwrap();
		Box::new(S).finish().unwrap();
		for Format in [AudioFormat::Mp3, AudioFormat::M4a, AudioFormat::Flac, AudioFormat::Wav] {
			let mut Last = 0.0;
			let Made = convert_file(&Wav, Format, &AudioOptions::default(), &|_| {}, &mut |P| Last = P, &|| false);
			let Made = match Made {
				Ok(Some(P)) => P,
				Err(E) if Format == AudioFormat::M4a && E.to_string().contains("no ") => {
					eprintln!("{} skipped: {E:#}", Format.label());
					continue;
				}
				Other => panic!("{}: {Other:?}", Format.label()),
			};
			assert_eq!(Last, 1.0);
			assert!(Made.extension().unwrap() == Format.ext(), "{}", Made.display());
			let R = AudioReader::open(&Made).unwrap_or_else(|E| panic!("{}: {E:#}", Made.display()));
			assert_eq!((R.sample_rate, R.channels), (44_100, 2), "{}", Format.label());
		}
		let Before = std::fs::read_dir(&Dir).unwrap().count();
		assert_eq!(convert_file(&Wav, AudioFormat::Flac, &AudioOptions::default(), &|_| {}, &mut |_| {}, &|| true).unwrap(), None);
		assert_eq!(std::fs::read_dir(&Dir).unwrap().count(), Before);
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

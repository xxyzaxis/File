use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, bail, ensure};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, CODEC_TYPE_OPUS, Decoder, DecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioFormat {
	Mp3,
	M4a,
	Flac,
	Wav,
}

impl AudioFormat {
	pub const ALL: [AudioFormat; 4] = [Self::Mp3, Self::Flac, Self::M4a, Self::Wav];

	pub fn ext(self) -> &'static str {
		match self {
			Self::Mp3 => "mp3",
			Self::M4a => "m4a",
			Self::Flac => "flac",
			Self::Wav => "wav",
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			Self::Mp3 => "MP3",
			Self::M4a => "AAC (M4A)",
			Self::Flac => "FLAC",
			Self::Wav => "WAV",
		}
	}

	pub fn of_ext(Ext: &str) -> Option<Self> {
		Some(match Ext {
			"mp3" => Self::Mp3,
			"m4a" | "aac" => Self::M4a,
			"flac" => Self::Flac,
			"wav" | "wave" => Self::Wav,
			_ => return None,
		})
	}

	pub fn lossy(self) -> bool {
		matches!(self, Self::Mp3 | Self::M4a)
	}

	pub fn has_bit_depth(self) -> bool {
		matches!(self, Self::Flac | Self::Wav)
	}

	fn tag_type(self) -> lofty::tag::TagType {

		use lofty::tag::TagType;
		match self {
			Self::Mp3 => TagType::Id3v2,
			Self::M4a => TagType::Mp4Ilst,
			Self::Flac => TagType::VorbisComments,
			Self::Wav => TagType::RiffInfo,
		}

	}
}

const OTHER_AUDIO: &[&str] = &["aif", "aiff", "aifc", "ogg", "oga", "opus"];

pub fn is_audio(Ext: &str) -> bool {
	AudioFormat::of_ext(Ext).is_some() || OTHER_AUDIO.contains(&Ext)
}

pub fn audio_targets<'a>(Exts: impl IntoIterator<Item = &'a str>) -> Vec<AudioFormat> {

	let mut AllAre: Option<Option<AudioFormat>> = None;
	for Ext in Exts {
		if !is_audio(Ext) {
			return Vec::new();
		}
		let This = AudioFormat::of_ext(Ext);
		AllAre = Some(match AllAre {
			None => This,
			Some(SoFar) if SoFar == This => SoFar,
			Some(_) => None,
		});
	}
	let Some(AllAre) = AllAre else { return Vec::new() };
	AudioFormat::ALL.into_iter().filter(|F| Some(*F) != AllAre).collect()

}

pub fn audio_own_format<'a>(Exts: impl IntoIterator<Item = &'a str>) -> Option<AudioFormat> {

	let mut Formats = Exts.into_iter().map(AudioFormat::of_ext);
	let First = Formats.next()??;
	Formats.all(|F| F == Some(First)).then_some(First)

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioOptions {
	pub bitrate_kbps: u32,
	pub sample_rate: Option<u32>,
	pub channels: Option<u16>,
	pub bits: Option<u8>,
	pub keep_tags: bool,
}

impl Default for AudioOptions {
	fn default() -> Self {
		Self { bitrate_kbps: 192, sample_rate: None, channels: None, bits: None, keep_tags: true }
	}
}

struct Counting {
	file: File,
	pos: Arc<AtomicU64>,
}

impl Read for Counting {
	fn read(&mut self, Buf: &mut [u8]) -> std::io::Result<usize> {

		let N = self.file.read(Buf)?;
		self.pos.fetch_add(N as u64, Ordering::Relaxed);
		Ok(N)

	}
}

impl Seek for Counting {
	fn seek(&mut self, To: SeekFrom) -> std::io::Result<u64> {

		let P = self.file.seek(To)?;
		self.pos.store(P, Ordering::Relaxed);
		Ok(P)

	}
}

impl MediaSource for Counting {
	fn is_seekable(&self) -> bool {
		true
	}
	fn byte_len(&self) -> Option<u64> {
		self.file.metadata().ok().map(|M| M.len())
	}
}

enum Engine {
	Symphonia { decoder: Box<dyn Decoder>, buf: Option<SampleBuffer<f32>> },
	Opus { decoder: filmcraft_opus::Decoder },
}

pub struct AudioReader {
	format: Box<dyn FormatReader>,
	engine: Engine,
	track_id: u32,
	pos: Arc<AtomicU64>,
	len: u64,
	block: Vec<f32>,
	first: Option<Vec<f32>>,
	pub sample_rate: u32,
	pub channels: u16,
	pub bits_per_sample: Option<u32>,
}

impl AudioReader {
	pub fn open(path: &Path) -> anyhow::Result<Self> {

		let file = File::open(path).with_context(|| format!("{} cannot be opened", path.display()))?;
		let Len = file.metadata().map(|M| M.len()).unwrap_or(0);
		let Pos = Arc::new(AtomicU64::new(0));
		let Mss = MediaSourceStream::new(Box::new(Counting { file, pos: Pos.clone() }), Default::default());
		let mut hint = Hint::new();
		if let Some(Ext) = path.extension().and_then(|E| E.to_str()) {
			hint.with_extension(Ext);
		}
		let Probed = symphonia::default::get_probe()
			.format(&hint, Mss, &FormatOptions { enable_gapless: true, ..Default::default() }, &MetadataOptions::default())
			.map_err(|_| anyhow::anyhow!("this is not an audio file the converter reads"))?;
		let Format = Probed.format;
		let Track = Format.tracks().iter().find(|T| T.codec_params.codec != CODEC_TYPE_NULL).context("the file has no sound")?;
		let TrackId = Track.id;
		let Params = Track.codec_params.clone();
		let BitsPerSample = Params.bits_per_sample.or(Params.bits_per_coded_sample);
		let Engine = if Params.codec == CODEC_TYPE_OPUS {
			let Head = Params.extra_data.as_deref().context("the Opus file has no header")?;
			let mut Decoder = filmcraft_opus::Decoder::new(Head).map_err(|E| anyhow::anyhow!("Opus: {E}"))?;
			Decoder.set_trim_pre_skip(true);
			Engine::Opus { decoder: Decoder }
		} else {
			let Decoder = symphonia::default::get_codecs().make(&Params, &DecoderOptions::default()).map_err(|_| anyhow::anyhow!("the sound's coding is not one the converter reads"))?;
			Engine::Symphonia { decoder: Decoder, buf: None }
		};
		let mut Reader = Self { format: Format, engine: Engine, track_id: TrackId, pos: Pos, len: Len, block: Vec::new(), first: None, sample_rate: 0, channels: 0, bits_per_sample: BitsPerSample };
		let First = Reader.decode_next()?.context("the file has no sound")?;
		ensure!(Reader.channels > 0 && Reader.sample_rate > 0, "the file's sound has no channels or no sample rate");
		ensure!(Reader.sample_rate <= 1_536_000u32, "the file's sample rate of {} Hz is not one of sound", Reader.sample_rate);
		Reader.first = Some(First);
		Ok(Reader)

	}

	pub fn fraction(&self) -> f32 {
		if self.len == 0 { 0.0 } else { (self.pos.load(Ordering::Relaxed) as f64 / self.len as f64).min(1.0) as f32 }
	}

	pub fn next_block(&mut self) -> anyhow::Result<Option<&[f32]>> {

		if let Some(First) = self.first.take() {
			self.block = First;
			return Ok(Some(&self.block));
		}
		match self.decode_next()? {
			Some(B) => {
				self.block = B;
				Ok(Some(&self.block))
			}
			None => Ok(None),
		}

	}

	fn decode_next(&mut self) -> anyhow::Result<Option<Vec<f32>>> {

		let mut Bad = 0u32;
		loop {
			let Packet = match self.format.next_packet() {
				Ok(P) => P,
				Err(SymError::IoError(_)) | Err(SymError::ResetRequired) => return Ok(None),
				Err(E) => bail!("the file could not be read: {E}"),
			};
			if Packet.track_id() != self.track_id {
				continue;
			}
			match &mut self.engine {
				Engine::Symphonia { decoder: Decoder, buf: Buf } => match Decoder.decode(&Packet) {
					Ok(Decoded) => {
						let Spec = *Decoded.spec();
						if Decoded.frames() == 0 {
							continue;
						}
						if self.channels == 0 {
							self.channels = Spec.channels.count() as u16;
							self.sample_rate = Spec.rate;
						}
						ensure!(Spec.channels.count() as u16 == self.channels && Spec.rate == self.sample_rate, "the sound changes its channels or sample rate in the middle");
						if Buf.as_ref().is_none_or(|B| B.capacity() < Decoded.capacity() * Spec.channels.count()) {
							*Buf = Some(SampleBuffer::<f32>::new(Decoded.capacity() as u64, Spec));
						}
						let B = Buf.as_mut().expect("just made");
						B.copy_interleaved_ref(Decoded);
						return Ok(Some(B.samples().to_vec()));
					}
					Err(SymError::DecodeError(_)) => {
						Bad += 1;
						ensure!(Bad < 500 || self.channels != 0, "the sound is damaged");
					}
					Err(SymError::IoError(_)) | Err(SymError::ResetRequired) => return Ok(None),
					Err(E) => bail!("the sound could not be decoded: {E}"),
				},
				Engine::Opus { decoder: Decoder } => match Decoder.decode(Some(Packet.buf())) {
					Ok(Planar) => {
						let Frames = Planar.first().map_or(0, Vec::len);
						if Frames == 0 {
							continue;
						}
						if self.channels == 0 {
							self.channels = Planar.len() as u16;
							self.sample_rate = Decoder.sample_rate();
						}
						ensure!(Planar.len() == self.channels as usize && Planar.iter().all(|Ch| Ch.len() >= Frames), "the sound changes its channels in the middle");
						let mut Out = Vec::with_capacity(Frames * Planar.len());
						for I in 0..Frames {
							for Ch in &Planar {
								Out.push(Ch[I]);
							}
						}
						return Ok(Some(Out));
					}
					Err(_) => {
						Bad += 1;
						ensure!(Bad < 500 || self.channels != 0, "the sound is damaged");
					}
				},
			}
		}

	}
}

pub fn mix_channels(Input: &[f32], Src: usize, Dst: usize, Out: &mut Vec<f32>) {

	Out.clear();
	if Src == Dst {
		Out.extend_from_slice(Input);
		return;
	}
	const K: f32 = std::f32::consts::FRAC_1_SQRT_2;
	for Frame in Input.chunks_exact(Src) {
		let (L, r) = match Src {
			1 => (Frame[0], Frame[0]),
			2 => (Frame[0], Frame[1]),
			3 => ((Frame[0] + K * Frame[2]) / (1.0 + K), (Frame[1] + K * Frame[2]) / (1.0 + K)),
			4 => ((Frame[0] + K * Frame[2]) / (1.0 + K), (Frame[1] + K * Frame[3]) / (1.0 + K)),
			5 => ((Frame[0] + K * Frame[2] + K * Frame[3]) / (1.0 + 2.0 * K), (Frame[1] + K * Frame[2] + K * Frame[4]) / (1.0 + 2.0 * K)),
			_ => {
				let (Ls, Rs) = (Frame.get(4).copied().unwrap_or(0.0), Frame.get(5).copied().unwrap_or(0.0));
				let (Lb, Rb) = (Frame.get(6).copied().unwrap_or(0.0), Frame.get(7).copied().unwrap_or(0.0));
				let Norm = 1.0 + 2.0 * K + if Src > 6 { K } else { 0.0 };
				((Frame[0] + K * Frame[2] + K * Ls + K * Lb) / Norm, (Frame[1] + K * Frame[2] + K * Rs + K * Rb) / Norm)
			}
		};
		if Dst == 1 {
			Out.push((L + r) * 0.5);
		} else {
			Out.push(L);
			Out.push(r);
		}
	}

}

pub struct Resampler {
	channels: usize,
	step: f64,
	half: usize,
	phases: Vec<Vec<f32>>,
	buf: Vec<f32>,
	pos: f64,
	input_frames: u64,
}

impl Resampler {
	pub fn new(SrcRate: u32, DstRate: u32, Channels: usize) -> Self {

		let Step = SrcRate as f64 / DstRate as f64;
		let Cutoff = (1.0 / Step).min(1.0);
		let Half = (12.0f64 / Cutoff).ceil() as usize;
		let Phases = (0..=512usize)
			.map(|P| {
				let Frac = P as f64 / 512usize as f64;
				let mut Taps: Vec<f64> = (0..2 * Half)
					.map(|k| {
						let X = (k as f64 - Half as f64 + 1.0) - Frac;
						let Sinc = if X.abs() < 1e-12 { 1.0 } else { (std::f64::consts::PI * X * Cutoff).sin() / (std::f64::consts::PI * X * Cutoff) };
						let W = (X / Half as f64 + 1.0) * 0.5;
						let Window = if (0.0..=1.0).contains(&W) {
							let T = 2.0 * std::f64::consts::PI * W;
							0.35875 - 0.48829 * T.cos() + 0.14128 * (2.0 * T).cos() - 0.01168 * (3.0 * T).cos()
						} else {
							0.0
						};
						Sinc * Window
					})
					.collect();
				let Sum: f64 = Taps.iter().sum();
				if Sum.abs() > 1e-9 {
					Taps.iter_mut().for_each(|T| *T /= Sum);
				}
				Taps.into_iter().map(|T| T as f32).collect()
			})
			.collect();
		Self { channels: Channels, step: Step, half: Half, phases: Phases, buf: vec![0.0; Half * Channels], pos: Half as f64, input_frames: 0 }

	}

	pub fn push(&mut self, Input: &[f32], Out: &mut Vec<f32>) {

		self.buf.extend_from_slice(Input);
		self.input_frames += (Input.len() / self.channels) as u64;
		self.run(Out, false);

	}

	pub fn finish(&mut self, Out: &mut Vec<f32>) {

		let Pad = vec![0.0; self.half * self.channels];
		self.buf.extend_from_slice(&Pad);
		self.run(Out, true);

	}

	fn run(&mut self, Out: &mut Vec<f32>, Last: bool) {

		let Frames = self.buf.len() / self.channels;
		let Ch = self.channels;
		loop {
			let Idx = self.pos.floor() as usize;
			if Idx + self.half >= Frames {
				break;
			}
			if Last && self.pos - self.half as f64 >= self.input_frames as f64 {
				break;
			}
			let Phase = (((self.pos - Idx as f64) * 512usize as f64).round() as usize).min(512usize);
			let Taps = &self.phases[Phase];
			let Base = (Idx + 1 - self.half) * Ch;
			for C in 0..Ch {
				let mut Acc = 0.0f32;
				for (k, W) in Taps.iter().enumerate() {
					Acc += W * self.buf[Base + k * Ch + C];
				}
				Out.push(Acc);
			}
			self.pos += self.step;
		}
		let KeepFrom = (self.pos.floor() as usize + 1).saturating_sub(self.half);
		if KeepFrom > 0 && !Last {
			self.buf.drain(..KeepFrom * Ch);
			self.pos -= KeepFrom as f64;
		}

	}
}

pub trait PcmSink {
	fn write(&mut self, Interleaved: &[f32]) -> anyhow::Result<()>;
	fn finish(self: Box<Self>) -> anyhow::Result<()>;
}

pub fn transcode(
	mut Reader: AudioReader,
	DstRate: u32,
	DstChannels: u16,
	mut Sink: Box<dyn PcmSink>,
	Progress: &mut dyn FnMut(f32),
	Cancel: &dyn Fn() -> bool,
) -> anyhow::Result<bool> {

	let (SrcCh, DstCh) = (Reader.channels as usize, DstChannels as usize);
	ensure!(SrcCh == DstCh || (DstCh == 1 || DstCh == 2), "{SrcCh} channels cannot be made {DstCh}");
	let mut Resampler = (Reader.sample_rate != DstRate).then(|| Resampler::new(Reader.sample_rate, DstRate, DstCh));
	let (mut Mixed, mut Resampled) = (Vec::new(), Vec::new());
	while let Some(Block) = Reader.next_block()? {
		if Cancel() {
			return Ok(false);
		}
		mix_channels(Block, SrcCh, DstCh, &mut Mixed);
		match &mut Resampler {
			Some(r) => {
				Resampled.clear();
				r.push(&Mixed, &mut Resampled);
				Sink.write(&Resampled)?;
			}
			None => Sink.write(&Mixed)?,
		}
		Progress(Reader.fraction());
	}
	if let Some(r) = &mut Resampler {
		Resampled.clear();
		r.finish(&mut Resampled);
		Sink.write(&Resampled)?;
	}
	if Cancel() {
		return Ok(false);
	}
	Sink.finish()?;
	Progress(1.0);
	Ok(true)

}

pub fn plain_output(SrcRate: u32, SrcChannels: u16, Format: AudioFormat, Options: &AudioOptions) -> (u32, u16) {

	let Channels = Options.channels.unwrap_or(match Format {
		AudioFormat::Flac => SrcChannels.min(8),
		_ => SrcChannels.min(2),
	});
	(Options.sample_rate.unwrap_or(SrcRate), Channels)

}

pub fn output_bits(Options: &AudioOptions, SourceBits: Option<u32>) -> u8 {
	Options.bits.filter(|B| matches!(B, 16 | 24)).unwrap_or(if SourceBits.is_some_and(|B| B > 16) { 24 } else { 16 })
}

fn quantize(X: f32, Bits: u8) -> i32 {

	let Max = ((1i64 << (Bits - 1)) - 1) as f32;
	let Scale = (1i64 << (Bits - 1)) as f32;
	(X * Scale).round().clamp(-Scale, Max) as i32

}

pub struct WavSink<W: Write + Seek> {
	w: W,
	bits: u8,
	data_bytes: u64,
}

impl<W: Write + Seek> WavSink<W> {
	pub fn new(mut W: W, Rate: u32, Channels: u16, Bits: u8) -> anyhow::Result<Self> {

		ensure!(matches!(Bits, 16 | 24) && (1..=2).contains(&Channels), "a WAV of {Channels} channels and {Bits} bits is not made");
		let BlockAlign = Channels * (Bits as u16 / 8);
		let mut H = Vec::with_capacity(44);
		H.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt ");
		H.extend_from_slice(&16u32.to_le_bytes());
		H.extend_from_slice(&1u16.to_le_bytes());
		H.extend_from_slice(&Channels.to_le_bytes());
		H.extend_from_slice(&Rate.to_le_bytes());
		H.extend_from_slice(&(Rate * BlockAlign as u32).to_le_bytes());
		H.extend_from_slice(&BlockAlign.to_le_bytes());
		H.extend_from_slice(&(Bits as u16).to_le_bytes());
		H.extend_from_slice(b"data\0\0\0\0");
		W.write_all(&H)?;
		Ok(Self { w: W, bits: Bits, data_bytes: 0 })

	}
}

impl<W: Write + Seek> PcmSink for WavSink<W> {
	fn write(&mut self, Interleaved: &[f32]) -> anyhow::Result<()> {

		let mut Bytes = Vec::with_capacity(Interleaved.len() * (self.bits as usize / 8));
		for &X in Interleaved {
			let V = quantize(X, self.bits);
			Bytes.extend_from_slice(&V.to_le_bytes()[..self.bits as usize / 8]);
		}
		self.data_bytes += Bytes.len() as u64;
		ensure!(self.data_bytes < u32::MAX as u64 - 64, "the result is too long for a WAV file (4 GB)");
		self.w.write_all(&Bytes)?;
		Ok(())

	}

	fn finish(mut self: Box<Self>) -> anyhow::Result<()> {

		let Pad = self.data_bytes % 2;
		if Pad == 1 {
			self.w.write_all(&[0])?;
		}
		let Data = self.data_bytes as u32;
		self.w.seek(SeekFrom::Start(4))?;
		self.w.write_all(&(36 + Data + Pad as u32).to_le_bytes())?;
		self.w.seek(SeekFrom::Start(40))?;
		self.w.write_all(&Data.to_le_bytes())?;
		self.w.flush()?;
		Ok(())

	}
}

pub struct FlacSink<W: Write + Seek> {
	w: W,
	config: flacenc::config::Encoder,
	info: flacenc::component::StreamInfo,
	ctx: flacenc::source::Context,
	channels: usize,
	bits: u8,
	pending: Vec<i32>,
	frame_no: usize,
	total: u64,
	block: u16,
	rate: u32,
}

impl<W: Write + Seek> FlacSink<W> {
	pub fn new(mut W: W, Rate: u32, Channels: u16, Bits: u8) -> anyhow::Result<Self> {

		use flacenc::error::Verify;
		ensure!(
			matches!(Bits, 16 | 24) && (1..=8).contains(&Channels) && (1..=655_350).contains(&Rate),
			"a FLAC of {Rate} Hz, {Channels} channels and {Bits} bits is not made"
		);
		let Info =
			flacenc::component::StreamInfo::new(Rate as usize, Channels as usize, Bits as usize)
				.map_err(|E| anyhow::anyhow!("FLAC: {E:?}"))?;
		Info.verify().map_err(|E| anyhow::anyhow!("FLAC: {E:?}"))?;
		W.write_all(b"fLaC")?;
		W.write_all(&[0x80, 0, 0, 34])?;
		W.write_all(&[0u8; 34])?;
		Ok(Self {
			w: W,
			config: flacenc::config::Encoder::default(),
			info: Info,
			ctx: flacenc::source::Context::new(Bits as usize, Channels as usize),
			channels: Channels as usize,
			bits: Bits,
			pending: Vec::new(),
			frame_no: 0,
			total: 0,
			block: 4096usize as u16,
			rate: Rate,
		})

	}

	fn encode(&mut self, Frames: usize) -> anyhow::Result<()> {

		use flacenc::component::BitRepr;
		use flacenc::error::Verify;
		use flacenc::source::{Fill, FrameBuf};
		let Samples: Vec<i32> = self.pending.drain(..Frames * self.channels).collect();
		let Cap = Frames.max(flacenc::constant::MIN_BLOCK_SIZE);
		let mut Fb =
			FrameBuf::with_size(self.channels, Cap).map_err(|E| anyhow::anyhow!("FLAC: {E:?}"))?;
		Fb.fill_interleaved(&Samples).map_err(|E| anyhow::anyhow!("FLAC: {E:?}"))?;
		self.ctx.fill_interleaved(&Samples).map_err(|E| anyhow::anyhow!("FLAC: {E:?}"))?;
		let Config = self.config.clone().into_verified().map_err(|E| anyhow::anyhow!("FLAC: {E:?}"))?;
		let Frame = flacenc::encode_fixed_size_frame(&Config, &Fb, self.frame_no, &self.info).map_err(|E| anyhow::anyhow!("FLAC: {E:?}"))?;
		let mut Sink = flacenc::bitsink::ByteSink::new();
		Frame.write(&mut Sink).map_err(|E| anyhow::anyhow!("FLAC: {E:?}"))?;
		self.w.write_all(Sink.as_slice())?;
		self.frame_no += 1;
		self.total += Frames as u64;
		Ok(())

	}
}

impl<W: Write + Seek> PcmSink for FlacSink<W> {
	fn write(&mut self, Interleaved: &[f32]) -> anyhow::Result<()> {

		self.pending.extend(Interleaved.iter().map(|&X| quantize(X, self.bits)));
		while self.pending.len() >= 4096usize * self.channels {
			self.encode(4096usize)?;
		}
		Ok(())

	}

	fn finish(mut self: Box<Self>) -> anyhow::Result<()> {

		let Rest = self.pending.len() / self.channels;
		if Rest > 0 {
			self.encode(Rest)?;
		}
		let mut Si = Vec::with_capacity(34);
		Si.extend_from_slice(&self.block.to_be_bytes());
		Si.extend_from_slice(&self.block.to_be_bytes());
		Si.extend_from_slice(&[0u8; 6]);
		let Packed: u64 = ((self.rate as u64) << 44) | (((self.channels - 1) as u64) << 41) | (((self.bits - 1) as u64) << 36) | (self.total & 0xF_FFFF_FFFF);
		Si.extend_from_slice(&Packed.to_be_bytes());
		Si.extend_from_slice(&self.ctx.md5_digest());
		self.w.seek(SeekFrom::Start(8))?;
		self.w.write_all(&Si)?;
		self.w.flush()?;
		Ok(())

	}
}

pub struct Mp3Sink<W: Write + Seek> {
	w: W,
	encoder: crate::mp3::Mp3Encoder,
	planar: Vec<Vec<f32>>,
}

impl<W: Write + Seek> Mp3Sink<W> {
	pub fn new(W: W, Rate: u32, Channels: u16, Kbps: u32) -> anyhow::Result<Self> {

		let Encoder = crate::mp3::Mp3Encoder::new(Rate, Channels as usize, Kbps)?;
		Ok(Self { w: W, encoder: Encoder, planar: vec![Vec::new(); Channels as usize] })

	}
}

impl<W: Write + Seek> PcmSink for Mp3Sink<W> {
	fn write(&mut self, Interleaved: &[f32]) -> anyhow::Result<()> {

		let Channels = self.planar.len();
		for (C, Samples) in self.planar.iter_mut().enumerate() {
			Samples.clear();
			Samples.extend(Interleaved.iter().skip(C).step_by(Channels).map(|X| if X.is_nan() { 0.0 } else { X.clamp(-1.0, 1.0) }));
		}
		let Refs: Vec<&[f32]> = self.planar.iter().map(Vec::as_slice).collect();
		self.w.write_all(&self.encoder.encode(&Refs))?;
		Ok(())

	}

	fn finish(mut self: Box<Self>) -> anyhow::Result<()> {

		let Rest = self.encoder.finish();
		self.w.write_all(&Rest)?;
		self.w.seek(SeekFrom::Start(0))?;
		self.w.write_all(&self.encoder.info())?;
		self.w.flush()?;
		Ok(())

	}
}

pub fn create_new_in(Dir: &Path, Name: &str) -> std::io::Result<(File, std::path::PathBuf)> {

	for N in 1u32.. {
		let path = Dir.join(crate::candidate_name(Name, N));
		match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
			Ok(file) => return Ok((file, path)),
			Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => continue,
			Err(E) => return Err(E),
		}
	}
	unreachable!("the loop over names only ends by returning")

}

pub fn copy_tags(Source: &Path, Dest: &Path, Format: AudioFormat) -> anyhow::Result<()> {

	use lofty::file::TaggedFileExt;
	use lofty::tag::TagExt;
	let Tagged = lofty::read_from_path(Source).map_err(|E| anyhow::anyhow!("tags: {E}"))?;
	let Some(tag) = Tagged.primary_tag().or_else(|| Tagged.first_tag()) else { return Ok(()) };
	let mut tag = tag.clone();
	tag.re_map(Format.tag_type());
	if tag.is_empty() {
		return Ok(());
	}
	tag.save_to_path(Dest, lofty::config::WriteOptions::default()).map_err(|E| anyhow::anyhow!("tags: {E}"))

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Cursor;

	fn ext_list<'a>(V: &'a [&'a str]) -> Vec<AudioFormat> {
		audio_targets(V.iter().copied())
	}

	#[test]
	fn targets_leave_out_what_every_file_already_is() {

		assert_eq!(ext_list(&["wav"]), [AudioFormat::Mp3, AudioFormat::Flac, AudioFormat::M4a]);
		assert_eq!(ext_list(&["flac", "flac"]), [AudioFormat::Mp3, AudioFormat::M4a, AudioFormat::Wav]);
		assert_eq!(ext_list(&["ogg"]), AudioFormat::ALL, "Vorbis is read but not written");
		assert_eq!(ext_list(&["opus", "mp3"]), AudioFormat::ALL, "a mixed selection offers every target");
		assert_eq!(ext_list(&["aac"]), [AudioFormat::Mp3, AudioFormat::Flac, AudioFormat::Wav], "AAC is the M4A target's coding");
		assert!(ext_list(&["wav", "png"]).is_empty(), "not all audio");
		assert!(ext_list(&[]).is_empty());
		assert!(is_audio("opus") && is_audio("aiff") && !is_audio("mp4") && !is_audio("txt"));

	}

	#[test]
	fn the_own_format_is_the_one_every_file_is() {

		assert_eq!(audio_own_format(["mp3", "mp3"]), Some(AudioFormat::Mp3));
		assert_eq!(audio_own_format(["m4a", "aac"]), Some(AudioFormat::M4a));
		assert_eq!(audio_own_format(["mp3", "wav"]), None);
		assert_eq!(audio_own_format(["ogg"]), None, "read but not written");
		assert_eq!(audio_own_format([]), None);

	}

	fn sine(Rate: u32, Secs: f32, Freq: f32, Channels: usize) -> Vec<f32> {

		let N = (Rate as f32 * Secs) as usize;
		let mut V = Vec::with_capacity(N * Channels);
		for I in 0..N {
			let X = (2.0 * std::f32::consts::PI * Freq * I as f32 / Rate as f32).sin() * 0.5;
			for C in 0..Channels {
				V.push(if C == 0 { X } else { -X });
			}
		}
		V

	}

	fn rms(V: &[f32]) -> f32 {
		(V.iter().map(|X| X * X).sum::<f32>() / V.len().max(1) as f32).sqrt()
	}

	#[test]
	fn the_resampler_keeps_a_tone_and_the_length() {
		for &(From, To) in &[(44_100u32, 48_000u32), (48_000, 44_100), (96_000, 44_100), (22_050, 44_100)] {
			let Input = sine(From, 1.0, 1000.0, 2);
			let mut r = Resampler::new(From, To, 2);
			let mut Out = Vec::new();
			for Chunk in Input.chunks(2 * 1000) {
				r.push(Chunk, &mut Out);
			}
			r.finish(&mut Out);
			let Frames = Out.len() / 2;
			assert!((Frames as i64 - To as i64).abs() <= 2, "{From} to {To}: {Frames} frames for a second");
			let Mid = &Out[(To as usize / 4) * 2..(To as usize * 3 / 4) * 2];
			assert!((rms(Mid) - 0.5 / 2f32.sqrt()).abs() < 0.01, "{From} to {To}: level {}", rms(Mid));
			let Crossings = Mid.chunks_exact(2).map(|F| F[0]).collect::<Vec<_>>().windows(2).filter(|W| W[0] < 0.0 && W[1] >= 0.0).count();
			let Secs = (Mid.len() / 2) as f32 / To as f32;
			assert!((Crossings as f32 / Secs - 1000.0).abs() < 10.0, "{From} to {To}: {} Hz", Crossings as f32 / Secs);
		}
	}

	#[test]
	fn channels_are_mixed_down_and_up() {

		let mut Out = Vec::new();
		mix_channels(&[0.2, 0.6], 2, 1, &mut Out);
		assert_eq!(Out, [0.4]);
		mix_channels(&[0.3], 1, 2, &mut Out);
		assert_eq!(Out, [0.3, 0.3]);
		mix_channels(&[0.1, 0.1, 0.0, 0.9, 0.0, 0.0], 6, 2, &mut Out);
		assert!(Out[0] > 0.0 && Out[0] < 0.1 && (Out[0] - Out[1]).abs() < 1e-6, "{Out:?}");
		mix_channels(&[0.5; 12], 6, 6, &mut Out);
		assert_eq!(Out.len(), 12);

	}

	#[test]
	fn a_wav_has_a_header_that_says_what_follows() {

		let mut Cur = Cursor::new(Vec::new());
		{
			let mut S = WavSink::new(&mut Cur, 48_000, 1, 24).unwrap();
			S.write(&[0.5, -0.5, 1.0]).unwrap();
			Box::new(S).finish().unwrap();
		}
		let B = Cur.into_inner();
		assert_eq!(&B[0..4], b"RIFF");
		assert_eq!(B.len(), 44 + 9 + 1);
		assert_eq!(u32::from_le_bytes(B[4..8].try_into().unwrap()) as usize, B.len() - 8);
		assert_eq!(u32::from_le_bytes(B[24..28].try_into().unwrap()), 48_000);
		assert_eq!(u16::from_le_bytes(B[34..36].try_into().unwrap()), 24);
		let Data = u32::from_le_bytes(B[40..44].try_into().unwrap()) as usize;
		assert_eq!(Data, 9);
		assert_eq!(&B[44..47], &[0x00, 0x00, 0x40]);
		assert_eq!(&B[47..50], &[0x00, 0x00, 0xC0]);
		assert_eq!(&B[50..53], &[0xFF, 0xFF, 0x7F]);

	}

	fn tmp(Name: &str) -> std::path::PathBuf {

		let D = std::env::temp_dir().join(format!("fw-convert-audio-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn decode_all(path: &Path) -> (Vec<f32>, u32, u16) {

		let mut r = AudioReader::open(path).unwrap();
		let mut All = Vec::new();
		while let Some(B) = r.next_block().unwrap() {
			All.extend_from_slice(B);
		}
		(All, r.sample_rate, r.channels)

	}

	fn write_wav(path: &Path, Rate: u32, Ch: u16, Bits: u8, Samples: &[f32]) {

		let mut S = WavSink::new(std::fs::File::create(path).unwrap(), Rate, Ch, Bits).unwrap();
		S.write(Samples).unwrap();
		Box::new(S).finish().unwrap();

	}

	#[test]
	fn flac_is_lossless_and_readable() {

		let Dir = tmp("flac");
		let Input = sine(44_100, 1.5, 440.0, 2);
		let Wav = Dir.join("a.wav");
		write_wav(&Wav, 44_100, 2, 16, &Input);
		let Flac = Dir.join("a.flac");
		let Reader = AudioReader::open(&Wav).unwrap();
		assert_eq!((Reader.sample_rate, Reader.channels), (44_100, 2));
		let Sink = Box::new(FlacSink::new(std::fs::File::create(&Flac).unwrap(), 44_100, 2, 16).unwrap());
		let mut Last = 0.0;
		assert!(transcode(Reader, 44_100, 2, Sink, &mut |p| Last = p, &|| false).unwrap());
		assert_eq!(Last, 1.0);
		let (A, Ra, Ca) = decode_all(&Wav);
		let (B, Rb, Cb) = decode_all(&Flac);
		assert_eq!((Ra, Ca), (Rb, Cb));
		assert_eq!(A.len(), B.len(), "the same number of samples");
		assert!(A == B, "a 16-bit file through FLAC is bit for bit what it was");
		assert!(std::fs::metadata(&Flac).unwrap().len() < std::fs::metadata(&Wav).unwrap().len(), "FLAC is smaller");
		let Mono = sine(48_000, 0.37, 1000.0, 1);
		let Wav24 = Dir.join("m.wav");
		write_wav(&Wav24, 48_000, 1, 24, &Mono);
		let Flac24 = Dir.join("m.flac");
		let Sink = Box::new(FlacSink::new(std::fs::File::create(&Flac24).unwrap(), 48_000, 1, 24).unwrap());
		assert!(transcode(AudioReader::open(&Wav24).unwrap(), 48_000, 1, Sink, &mut |_| {}, &|| false).unwrap());
		assert!(decode_all(&Wav24).0 == decode_all(&Flac24).0);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn mp3_keeps_the_length_the_place_and_the_tags() {

		use lofty::file::TaggedFileExt;
		use lofty::tag::{Accessor, Tag, TagExt, TagType};
		let Dir = tmp("mp3");
		for (Rate, Channels) in [(44_100u32, 2u16), (48_000, 1)] {
			let Input = sine(Rate, 1.3, 440.0, Channels as usize);
			let Wav = Dir.join(format!("{Rate}.wav"));
			write_wav(&Wav, Rate, Channels, 16, &Input);
			let mut T = Tag::new(TagType::RiffInfo);
			T.set_title("Song".into());
			T.save_to_path(&Wav, lofty::config::WriteOptions::default()).unwrap();
			let Mp3 = Dir.join(format!("{Rate}.mp3"));
			let Sink = Box::new(Mp3Sink::new(std::fs::File::create(&Mp3).unwrap(), Rate, Channels, 192).unwrap());
			assert!(transcode(AudioReader::open(&Wav).unwrap(), Rate, Channels, Sink, &mut |_| {}, &|| false).unwrap());
			copy_tags(&Wav, &Mp3, AudioFormat::Mp3).unwrap();
			let (Back, r, C) = decode_all(&Mp3);
			assert_eq!((r, C), (Rate, Channels));
			assert_eq!(Back.len(), Input.len(), "{Rate} Hz: the same number of samples");
			let Middle = Input.len() / 4..Input.len() * 3 / 4;
			let Wrong: Vec<f32> = Middle.clone().map(|I| Back[I] - Input[I]).collect();
			assert!(rms(&Wrong) < rms(&Input[Middle]) / 100.0, "{Rate} Hz: {} off", rms(&Wrong));
			let read = lofty::read_from_path(&Mp3).unwrap();
			assert_eq!(read.primary_tag().expect("a tag").title().as_deref(), Some("Song"));
		}
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn mp3_takes_samples_past_full_scale_and_what_is_no_number() {

		let mut file = Cursor::new(Vec::new());
		let mut S = Mp3Sink::new(&mut file, 44_100, 1, 128).unwrap();
		S.write(&[3.0, -3.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY].repeat(2000)).unwrap();
		Box::new(S).finish().unwrap();
		assert!(file.into_inner().len() > 1000);
		assert!(Mp3Sink::new(Cursor::new(Vec::new()), 22_050, 2, 128).is_err(), "a rate MP3 lacks is the caller's to change");

	}

	#[test]
	fn a_changed_rate_and_channel_count_reach_the_result() {

		let Dir = tmp("rate");
		let Wav = Dir.join("a.wav");
		write_wav(&Wav, 48_000, 2, 16, &sine(48_000, 1.0, 500.0, 2));
		let Out = Dir.join("b.wav");
		let Sink = Box::new(WavSink::new(std::fs::File::create(&Out).unwrap(), 22_050, 1, 16).unwrap());
		assert!(transcode(AudioReader::open(&Wav).unwrap(), 22_050, 1, Sink, &mut |_| {}, &|| false).unwrap());
		let (B, Rate, Ch) = decode_all(&Out);
		assert_eq!((Rate, Ch), (22_050, 1));
		assert!((B.len() as i64 - 22_050).abs() <= 2);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_cancel_stops_the_work() {

		let Dir = tmp("cancel");
		let Wav = Dir.join("a.wav");
		write_wav(&Wav, 44_100, 2, 16, &sine(44_100, 1.0, 500.0, 2));
		let Sink = Box::new(WavSink::new(Cursor::new(Vec::new()), 44_100, 2, 16).unwrap());
		assert!(!transcode(AudioReader::open(&Wav).unwrap(), 44_100, 2, Sink, &mut |_| {}, &|| true).unwrap());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn what_is_no_audio_is_said_and_never_a_panic() {

		let Dir = tmp("junk");
		for (Name, Bytes) in [("a.mp3", b"this is not music at all".to_vec()), ("b.flac", vec![0u8; 500]), ("c.wav", b"RIFF".to_vec()), ("d.ogg", vec![7u8; 10_000]), ("e.m4a", Vec::new())] {
			let P = Dir.join(Name);
			std::fs::write(&P, Bytes).unwrap();
			assert!(AudioReader::open(&P).is_err(), "{Name}");
		}
		assert!(AudioReader::open(&Dir.join("missing.wav")).is_err());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn tags_go_across_formats() {

		use lofty::file::TaggedFileExt;
		use lofty::tag::{Accessor, Tag, TagExt, TagType};
		let Dir = tmp("tags");
		let Wav = Dir.join("a.wav");
		write_wav(&Wav, 44_100, 2, 16, &sine(44_100, 0.5, 440.0, 2));
		let mut T = Tag::new(TagType::RiffInfo);
		T.set_title("Song".into());
		T.set_artist("Artist".into());
		T.save_to_path(&Wav, lofty::config::WriteOptions::default()).unwrap();
		let Flac = Dir.join("a.flac");
		let Sink = Box::new(FlacSink::new(std::fs::File::create(&Flac).unwrap(), 44_100, 2, 16).unwrap());
		transcode(AudioReader::open(&Wav).unwrap(), 44_100, 2, Sink, &mut |_| {}, &|| false).unwrap();
		copy_tags(&Wav, &Flac, AudioFormat::Flac).unwrap();
		let read = lofty::read_from_path(&Flac).unwrap();
		let tag = read.primary_tag().expect("a tag");
		assert_eq!((tag.title().as_deref(), tag.artist().as_deref()), (Some("Song"), Some("Artist")));
		assert!(decode_all(&Flac).0.len() > 40_000);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn flac_encodes_short_tail_blocks_and_rejects_bad_rates() {

		for (Rate, Ch, Bits) in [
			(0, 2, 16),
			(700_000, 2, 16),
			(44_100, 0, 16),
			(44_100, 9, 16),
			(44_100, 2, 8),
		] {
			assert!(
				FlacSink::new(Cursor::new(Vec::new()), Rate, Ch, Bits).is_err(),
				"({Rate}, {Ch}, {Bits})"
			);
		}

		let Dir = tmp("flac-tail");
		for Frames in [1usize, 15, 4096usize + 1, 4096usize * 2 + 15] {
			let Input: Vec<f32> = (0..Frames * 2)
				.map(|I| ((I as f32 * 0.137).sin() * 0.75).clamp(-1.0, 1.0))
				.collect();
			let Wav = Dir.join(format!("in_{Frames}.wav"));
			let Flac = Dir.join(format!("out_{Frames}.flac"));
			write_wav(&Wav, 48_000, 2, 16, &Input);
			let Sink = Box::new(
				FlacSink::new(std::fs::File::create(&Flac).unwrap(), 48_000, 2, 16).unwrap(),
			);
			assert!(
				transcode(
					AudioReader::open(&Wav).unwrap(),
					48_000,
					2,
					Sink,
					&mut |_| {},
					&|| false,
				)
				.unwrap()
			);
			let (Expected, Er, Ec) = decode_all(&Wav);
			let (Actual, Ar, Ac) = decode_all(&Flac);
			assert_eq!((Ar, Ac), (Er, Ec));
			assert_eq!(Actual.len(), Frames * 2, "frame count for {Frames}");
			assert!(
				Actual == Expected,
				"bit-exact round-trip for {Frames} frames"
			);
		}
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

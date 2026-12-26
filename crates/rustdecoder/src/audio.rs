use std::fs::File;
use std::path::Path;

use crate::flac::FlacDecoder;
use crate::mp4::{AudioTrack, Codec, Movie, Track};
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq)]
pub struct AudioInfo {
	pub sample_rate: u32,
	pub channels: u16,
	pub codec: &'static str,
	pub duration: f64,
}

#[derive(Debug, Clone)]
pub struct AudioBlock {
	pub pts: f64,
	pub samples: Vec<f32>,
}

enum Kind_ {
	Flac(Box<FlacDecoder>),
	Pcm { bits: u16, float: bool, big_endian: bool },
	#[cfg(windows)]
	Mft(MftCodec, Box<AudioMft>),
}

struct Group {
	members: Vec<Member>,
}

struct Member {
	dec: AudioDecoder,
	buf: Vec<f32>,
	start: i64,
	ended: bool,
}

impl Member {
	fn fill(&mut self) -> Result<()> {

		if self.buf.is_empty() && !self.ended {
			match self.dec.next_block()? {
				Some(B) => {
					self.start = (B.pts * self.dec.info.sample_rate as f64).round() as i64;
					self.buf = B.samples;
				}
				None => self.ended = true,
			}
		}
		Ok(())

	}
}

pub struct AudioDecoder {
	group: Option<Box<Group>>,
	file: File,
	track: Track,
	info: AudioInfo,
	kind: Kind_,
	next: usize,
	skip_frame: i64,
	cursor: i64,
	cursor_set: bool,
	drained: bool,
	end_frame: Option<i64>,
	pending: Vec<f32>,
	pending_start: i64,
	pending_off: usize,
	buf: Vec<u8>,
}

impl AudioDecoder {
	pub fn open(path: &Path) -> Result<Option<Self>> {

		let mut file = File::open(path)?;
		let Movie = crate::container::read(&mut file)?;
		let List = Movie.audio_tracks();
		let Some(Choice) = Movie::default_audio_track(&List) else { return Ok(None) };
		Self::open_choice(path, &Movie, &List[Choice]).map(Some)

	}

	pub fn open_choice(path: &Path, Movie: &Movie, Choice: &AudioTrack) -> Result<Self> {

		let First = Movie.tracks.get(*Choice.members.first().ok_or(Error::Invalid("empty audio choice"))?).ok_or(Error::Invalid("audio choice"))?;
		let mut D = Self::from_track(File::open(path)?, First.clone())?;
		if Choice.members.len() > 1 {
			let mut Members = Vec::new();
			for &M in &Choice.members {
				let T = Movie.tracks.get(M).ok_or(Error::Invalid("audio choice"))?;
				Members.push(Member { dec: Self::from_track(File::open(path)?, T.clone())?, buf: Vec::new(), start: 0, ended: false });
			}
			D.info.channels = Members.len() as u16;
			D.group = Some(Box::new(Group { members: Members }));
			D.seek(0.0);
		}
		Ok(D)

	}

	pub fn is_group(&self) -> bool {
		self.group.is_some()
	}

	fn from_track(file: File, track: Track) -> Result<Self> {

		let mut SampleRate = track.sample_rate;
		let Channels = track.channels.max(1);
		let mut FlacChannels = 0;
		let (Kind, Codec) = match &track.codec {
			Codec::Pcm { bits: Bits, float: Float, big_endian: BigEndian } => {
				if !matches!((*Bits, *Float), (8 | 16 | 24 | 32, false) | (32 | 64, true)) {
					return Err(Error::Unsupported("PCM sample size"));
				}
				(Kind_::Pcm { bits: *Bits, float: *Float, big_endian: *BigEndian }, "PCM")
			}
			#[cfg(windows)]
			Codec::Aac { config: Config } => Self::mft(MftCodec::Aac, Config, &mut SampleRate, Channels)?,
			#[cfg(windows)]
			Codec::Opus { config: Config } => Self::mft(MftCodec::Opus, Config, &mut SampleRate, Channels)?,
			Codec::Flac { config: Config } => {
				let Si = crate::flac::stream_info(Config).ok_or(Error::Invalid("FLAC STREAMINFO"))?;
				SampleRate = Si.sample_rate;
				FlacChannels = Si.channels;
				(Kind_::Flac(Box::new(FlacDecoder::new(Si)?)), "FLAC")
			}
			#[cfg(windows)]
			Codec::Mp3 => Self::mft(MftCodec::Mp3, &[], &mut SampleRate, Channels)?,
			#[cfg(windows)]
			Codec::Other if track.fourcc == *b"mp2 " => Self::mft(MftCodec::Mp2, &[], &mut SampleRate, Channels)?,
			#[cfg(windows)]
			Codec::Ac3 { config: Config } => Self::mft(MftCodec::Ac3, Config, &mut SampleRate, Channels)?,
			#[cfg(windows)]
			Codec::Eac3 { config: Config } => Self::mft(MftCodec::Eac3, Config, &mut SampleRate, Channels)?,
			#[cfg(windows)]
			Codec::Vorbis { config: Config } => Self::mft(MftCodec::Vorbis, Config, &mut SampleRate, Channels)?,
			_ => return Err(Error::Unsupported("audio codec other than PCM, AAC, Opus, FLAC, MP3, AC-3, E-AC-3 and Vorbis")),
		};
		if SampleRate == 0 {
			return Err(Error::Invalid("audio sample rate"));
		}
		let Channels = match &Kind {
			Kind_::Flac(_) => FlacChannels,
			#[cfg(windows)]
			Kind_::Mft(_, M) => M.channels,
			_ => Channels,
		};
		let Duration = {
			let Last = track.samples.last();
			match (&Kind, Last) {
				(Kind_::Pcm { .. }, Some(L)) if track.fourcc == crate::mp4::AES3 => {
					let Step = track.samples.len().checked_sub(2).map_or(0, |I| L.pts - track.samples[I].pts);
					(L.pts.max(0) + Step) as f64 / track.timescale.max(1) as f64
				}
				(Kind_::Pcm { bits: Bits, .. }, Some(L)) => {
					let Fb = (*Bits as u64 / 8) * Channels as u64;
					(L.pts.max(0) as f64 + (L.size as u64 / Fb.max(1)) as f64) / track.timescale.max(1) as f64
				}
				(_, Some(L)) => track.seconds(L.pts) + 1024.0 / SampleRate as f64,
				_ => 0.0,
			}
		};
		let Info = AudioInfo { sample_rate: SampleRate, channels: Channels, codec: Codec, duration: Duration };
		let mut D = AudioDecoder {
			group: None,
			file,
			track,
			info: Info,
			kind: Kind,
			next: 0,
			skip_frame: 0,
			cursor: 0,
			cursor_set: false,
			drained: false,
			end_frame: None,
			pending: Vec::new(),
			pending_start: 0,
			pending_off: 0,
			buf: Vec::new(),
		};
		D.end_frame = D.opus_end();
		D.seek(0.0);
		Ok(D)

	}

	#[cfg(windows)]
	fn mft(Codec: MftCodec, Config: &[u8], Rate: &mut u32, Channels: u16) -> Result<(Kind_, &'static str)> {

		let M = AudioMft::new(Codec, Config, *Rate, Channels)?;
		*Rate = M.rate;
		Ok((Kind_::Mft(Codec, Box::new(M)), Codec.name()))

	}

	fn opus_end(&mut self) -> Option<i64> {

		#[cfg(windows)]
		let IsOpus = matches!(self.kind, Kind_::Mft(MftCodec::Opus, _));
		#[cfg(not(windows))]
		let IsOpus = false;
		if !IsOpus {
			return None;
		}
		if self.track.discard_padding_ns == 0 || self.track.samples.len() < 2 {
			return None;
		}
		let N = self.track.samples.len();
		let mut Buf = Vec::new();
		self.track.read_sample(&mut self.file, 0, &mut Buf).ok()?;
		let First = opus_packet_frames(&Buf)?;
		self.track.read_sample(&mut self.file, N - 1, &mut Buf).ok()?;
		let Last = opus_packet_frames(&Buf)?;
		let Rate = self.info.sample_rate as i128;
		let Delay = (self.track.codec_delay_ns as i128 * Rate + 500_000_000) / 1_000_000_000;
		let Pad = (self.track.discard_padding_ns as i128 * Rate + 500_000_000) / 1_000_000_000;
		Some(((N as i128 - 1) * First as i128 + Last as i128 - Delay - Pad) as i64)

	}

	pub fn info(&self) -> &AudioInfo {
		&self.info
	}

	pub fn track(&self) -> &Track {
		&self.track
	}

	pub fn first_pts(&self) -> f64 {
		self.track.samples.first().map_or(0.0, |S| self.track.seconds(S.pts))
	}

	pub fn seek(&mut self, T: f64) {

		if let Some(G) = &mut self.group {
			for M in &mut G.members {
				M.dec.seek(T);
				M.buf.clear();
				M.ended = false;
			}
			return;
		}
		let T = T.max(0.0);
		let Rate = self.info.sample_rate as f64;
		self.skip_frame = (T * Rate).round() as i64;
		let Ts = self.track.timescale.max(1) as f64;
		let Target = (T * Ts).floor() as i64;
		let Idx = self.track.samples.partition_point(|S| S.pts <= Target).saturating_sub(1);
		self.next = match self.kind {
			Kind_::Pcm { .. } | Kind_::Flac(_) => Idx,
			#[cfg(windows)]
			Kind_::Mft(C, _) => Idx.saturating_sub(C.preroll()),
		};
		self.pending.clear();
		self.pending_off = 0;
		self.cursor_set = false;
		self.drained = false;
		#[cfg(windows)]
		if let Kind_::Mft(_, M) = &mut self.kind {
			M.flush();
		}

	}

	pub fn next_block(&mut self) -> Result<Option<AudioBlock>> {

		if self.group.is_some() {
			return self.group_block();
		}
		let Ch = self.info.channels as usize;
		loop {
			let Have = (self.pending.len() / Ch).saturating_sub(self.pending_off);
			if Have == 0 {
				if !self.refill()? {
					return Ok(None);
				}
				continue;
			}
			let Start = self.pending_start + self.pending_off as i64;
			let mut N = Have.min(4096usize);
			if let Some(E) = self.end_frame {
				if Start >= E {
					return Ok(None);
				}
				N = N.min((E - Start) as usize);
			}
			if Start + (N as i64) <= self.skip_frame {
				self.pending_off += N;
				continue;
			}
			let Cut = (self.skip_frame - Start).max(0) as usize;
			let From = self.pending_off + Cut;
			let N = N - Cut;
			let Samples = self.pending[From * Ch..(From + N) * Ch].to_vec();
			self.pending_off = From + N;
			return Ok(Some(AudioBlock { pts: (Start + Cut as i64) as f64 / self.info.sample_rate as f64, samples: Samples }));
		}

	}

	fn group_block(&mut self) -> Result<Option<AudioBlock>> {

		let Some(G) = &mut self.group else { return Ok(None) };
		for M in &mut G.members {
			M.fill()?;
		}
		let Some(At) = G.members.iter().filter(|M| !M.buf.is_empty()).map(|M| M.start).min() else { return Ok(None) };
		let mut N = 4096usize;
		for M in G.members.iter().filter(|M| !M.buf.is_empty()) {
			N = N.min(if M.start > At { (M.start - At) as usize } else { M.buf.len() });
		}
		let Ch = G.members.len();
		let mut Samples = vec![0.0f32; N * Ch];
		for (C, M) in G.members.iter_mut().enumerate() {
			if M.buf.is_empty() || M.start > At {
				continue;
			}
			for (F, V) in M.buf[..N].iter().enumerate() {
				Samples[F * Ch + C] = *V;
			}
			M.buf.drain(..N);
			M.start += N as i64;
		}
		Ok(Some(AudioBlock { pts: At as f64 / self.info.sample_rate as f64, samples: Samples }))

	}

	pub fn decode_all(&mut self) -> Result<(f64, Vec<f32>)> {

		let mut First = None;
		let mut Out = Vec::new();
		while let Some(B) = self.next_block()? {
			First.get_or_insert(B.pts);
			Out.extend_from_slice(&B.samples);
		}
		Ok((First.unwrap_or(0.0), Out))

	}

	fn refill(&mut self) -> Result<bool> {

		self.pending.clear();
		self.pending_off = 0;
		let Rate = self.info.sample_rate as i128;
		let Ts = self.track.timescale.max(1) as i128;
		match &mut self.kind {
			Kind_::Pcm { bits: Bits, float: Float, big_endian: BigEndian } => {
				let Some(S) = self.track.samples.get(self.next).copied() else { return Ok(false) };
				self.track.read_sample(&mut self.file, self.next, &mut self.buf)?;
				self.next += 1;
				let Derived = ((S.pts as i128 * Rate + Ts / 2).div_euclid(Ts)) as i64;
				let Slack = (Rate / Ts) as i64 + 1;
				self.pending_start = if self.cursor_set && (Derived - self.cursor).abs() <= Slack { self.cursor } else { Derived };
				self.cursor_set = true;
				convert_pcm(&self.buf, *Bits, *Float, *BigEndian, &mut self.pending);
				let Ch = self.info.channels as usize;
				self.pending.truncate(self.pending.len() / Ch * Ch);
				self.cursor = self.pending_start + (self.pending.len() / Ch) as i64;
				Ok(true)
			}
			Kind_::Flac(F) => {
				let Some(S) = self.track.samples.get(self.next).copied() else { return Ok(false) };
				self.track.read_sample(&mut self.file, self.next, &mut self.buf)?;
				self.next += 1;
				let Derived = ((S.pts as i128 * Rate + Ts / 2).div_euclid(Ts)) as i64;
				let Slack = (Rate / Ts) as i64 + 1;
				self.pending_start = if self.cursor_set && (Derived - self.cursor).abs() <= Slack { self.cursor } else { Derived };
				self.cursor_set = true;
				let N = F.decode(&self.buf, &mut self.pending)?;
				self.cursor = self.pending_start + N as i64;
				Ok(true)
			}
			#[cfg(windows)]
			Kind_::Mft(_, M) => loop {
				if let Some(Pcm) = M.pull()? {
					self.pending_start = self.cursor;
					self.cursor += (Pcm.len() / self.info.channels as usize) as i64;
					self.pending = Pcm;
					return Ok(true);
				}
				if self.drained {
					return Ok(false);
				}
				let Some(S) = self.track.samples.get(self.next).copied() else {
					M.drain();
					self.drained = true;
					continue;
				};
				self.track.read_sample(&mut self.file, self.next, &mut self.buf)?;
				if !self.cursor_set {
					self.cursor = ((S.pts as i128 * Rate + Ts / 2).div_euclid(Ts)) as i64;
					if self.next == 0 && self.track.codec_delay_ns > 0 {
						self.cursor = -((self.track.codec_delay_ns as i128 * Rate + 500_000_000) / 1_000_000_000) as i64;
					}
					self.cursor_set = true;
				}
				let Tick = |V: i64| (V as i128 * 10_000_000 / Ts) as i64;
				let At = self.next;
				let Dur = match (self.track.samples.get(At + 1), At.checked_sub(1).and_then(|P| self.track.samples.get(P))) {
					(Some(N), _) => N.pts - S.pts,
					(None, Some(P)) => S.pts - P.pts,
					_ => 0,
				};
				self.next += 1;
				M.push(&self.buf, Tick(S.pts), Tick(Dur.max(0)))?;
			},
		}

	}
}

fn opus_packet_frames(P: &[u8]) -> Option<usize> {

	let Toc = *P.first()?;
	let Config = Toc >> 3;
	let Unit = match Config {
		0..=11 => [4, 8, 16, 24][(Config % 4) as usize],
		12..=15 => [4, 8][(Config % 2) as usize],
		_ => [1, 2, 4, 8][(Config % 4) as usize],
	};
	let Count = match Toc & 3 {
		0 => 1,
		1 | 2 => 2,
		_ => (*P.get(1)? & 0x3f) as usize,
	};
	Some(Count * Unit * 120)

}

pub fn convert_pcm(B: &[u8], Bits: u16, Float: bool, Big: bool, Out: &mut Vec<f32>) {
	match (Bits, Float) {
		(8, false) => Out.extend(B.iter().map(|&X| X as i8 as f32 / 128.0)),
		(16, false) => Out.extend(B.chunks_exact(2).map(|C| {
			let V = if Big { i16::from_be_bytes([C[0], C[1]]) } else { i16::from_le_bytes([C[0], C[1]]) };
			V as f32 / 32768.0
		})),
		(24, false) => Out.extend(B.chunks_exact(3).map(|C| {
			let V = if Big { (C[0] as i32) << 16 | (C[1] as i32) << 8 | C[2] as i32 } else { (C[2] as i32) << 16 | (C[1] as i32) << 8 | C[0] as i32 };
			((V << 8) >> 8) as f32 / 8_388_608.0
		})),
		(32, false) => Out.extend(B.chunks_exact(4).map(|C| {
			let A = [C[0], C[1], C[2], C[3]];
			let V = if Big { i32::from_be_bytes(A) } else { i32::from_le_bytes(A) };
			(V as f64 / 2_147_483_648.0) as f32
		})),
		(32, true) => Out.extend(B.chunks_exact(4).map(|C| {
			let A = [C[0], C[1], C[2], C[3]];
			if Big { f32::from_be_bytes(A) } else { f32::from_le_bytes(A) }
		})),
		(64, true) => Out.extend(B.chunks_exact(8).map(|C| {
			let A: [u8; 8] = C.try_into().unwrap();
			(if Big { f64::from_be_bytes(A) } else { f64::from_le_bytes(A) }) as f32
		})),
		_ => {}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MftCodec {
	Aac,
	Opus,
	Mp3,
	Mp2,
	Ac3,
	Eac3,
	Vorbis,
}

impl MftCodec {
	pub fn name(self) -> &'static str {
		match self {
			MftCodec::Aac => "AAC",
			MftCodec::Opus => "Opus",
			MftCodec::Mp3 => "MP3",
			MftCodec::Mp2 => "MP2",
			MftCodec::Ac3 => "AC-3",
			MftCodec::Eac3 => "E-AC-3",
			MftCodec::Vorbis => "Vorbis",
		}
	}

	#[cfg(windows)]
	fn preroll(self) -> usize {
		match self {
			MftCodec::Aac | MftCodec::Ac3 | MftCodec::Eac3 => 2,
			MftCodec::Mp3 | MftCodec::Mp2 => 4,
			MftCodec::Opus => 4,
			MftCodec::Vorbis => 2,
		}
	}

	pub fn missing(self) -> &'static str {
		match self {
			MftCodec::Aac => "AAC audio: no decoder installed (the AAC decoder of Windows is missing)",
			MftCodec::Opus => "Opus audio: no decoder installed (Windows 10 1809 and later have one)",
			MftCodec::Mp3 => "MP3 audio: no decoder installed",
			MftCodec::Mp2 => "MP2 audio: no decoder installed",
			MftCodec::Ac3 => "AC-3 audio: no decoder installed (Windows has only a passthrough converter, no Dolby Digital decoder)",
			MftCodec::Eac3 => "E-AC-3 audio: no decoder installed (Windows has only a passthrough converter, no Dolby Digital Plus decoder)",
			MftCodec::Vorbis => "Vorbis audio: no decoder installed (the Web Media Extensions add one)",
		}
	}

	#[cfg(windows)]
	const ALL: [MftCodec; 7] = [MftCodec::Aac, MftCodec::Opus, MftCodec::Mp3, MftCodec::Mp2, MftCodec::Ac3, MftCodec::Eac3, MftCodec::Vorbis];
}

#[cfg(windows)]
pub fn installed_decoders() -> Vec<(&'static str, Vec<String>)> {
	MftCodec::ALL.iter().map(|C| (C.name(), mft::installed(*C))).collect()
}

#[cfg(windows)]
pub use mft::AudioMft;

#[cfg(windows)]
mod mft {
	use std::sync::Once;

	use windows::Win32::Media::MediaFoundation::*;
	use windows::Win32::System::Com::*;
	use windows::core::GUID;

	use super::MftCodec;
	use crate::{Error, Result};

	const CLSID_AAC_DEC: GUID = GUID::from_u128(0x32d186a7_218f_4c75_8876_dd77273a8999);

	fn gpu_err(What: &str, E: windows::core::Error) -> Error {
		Error::Gpu(format!("audio decoder: {What}: {E}"))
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

	fn subtype(C: MftCodec) -> GUID {
		match C {
			MftCodec::Aac => MFAudioFormat_AAC,
			MftCodec::Opus => MFAudioFormat_Opus,
			MftCodec::Mp3 => MFAudioFormat_MP3,
			MftCodec::Mp2 => MFAudioFormat_MPEG,
			MftCodec::Ac3 => MFAudioFormat_Dolby_AC3,
			MftCodec::Eac3 => MFAudioFormat_Dolby_DDPlus,
			MftCodec::Vorbis => MFAudioFormat_Vorbis,
		}
	}

	fn activates(C: MftCodec) -> Vec<IMFActivate> {

		startup();
		let Input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Audio, guidSubtype: subtype(C) };
		let mut List: *mut Option<IMFActivate> = std::ptr::null_mut();
		let mut N = 0u32;
		let Flags = MFT_ENUM_FLAG(MFT_ENUM_FLAG_SYNCMFT.0 | MFT_ENUM_FLAG_LOCALMFT.0 | MFT_ENUM_FLAG_SORTANDFILTER.0);
		let mut Out = Vec::new();
		unsafe {
			if MFTEnumEx(MFT_CATEGORY_AUDIO_DECODER, Flags, Some(&Input), None, &mut List, &mut N).is_ok() && !List.is_null() {
				for I in 0..N as usize {
					if let Some(A) = std::ptr::read(List.add(I)) {
						Out.push(A);
					}
				}
				CoTaskMemFree(Some(List as *const _));
			}
		}
		Out

	}

	fn friendly_name(A: &IMFActivate) -> String {
		unsafe {
			let mut P = windows::core::PWSTR::null();
			let mut Len = 0u32;
			if A.GetAllocatedString(&MFT_FRIENDLY_NAME_Attribute, &mut P, &mut Len).is_ok() && !P.is_null() {
				let S = String::from_utf16_lossy(std::slice::from_raw_parts(P.0, Len as usize));
				CoTaskMemFree(Some(P.0 as *const _));
				S
			} else {
				"(unnamed)".into()
			}
		}
	}

	pub fn installed(C: MftCodec) -> Vec<String> {

		if C == MftCodec::Aac {
			let T: windows::core::Result<IMFTransform> = unsafe {
				startup();
				CoCreateInstance(&CLSID_AAC_DEC, None, CLSCTX_INPROC_SERVER)
			};
			return if T.is_ok() { vec!["AAC Decoder MFT".into()] } else { Vec::new() };
		}
		activates(C).iter().map(friendly_name).collect()

	}

	fn user_data_variants(C: MftCodec, Config: &[u8]) -> Vec<Vec<u8>> {
		match C {
			MftCodec::Aac => {
				let mut User = vec![0u8; 12];
				User[2..4].copy_from_slice(&0x29u16.to_le_bytes());
				User.extend_from_slice(Config);
				vec![User]
			}
			MftCodec::Opus => {
				let mut Head = Config.to_vec();
				if Head.len() >= 12 && Head.starts_with(b"OpusHead") {
					Head[10] = 0;
					Head[11] = 0;
				}
				vec![Head, Vec::new()]
			}
			MftCodec::Mp3 => {
				let mut User = Vec::new();
				User.extend_from_slice(&1u16.to_le_bytes());
				User.extend_from_slice(&2u32.to_le_bytes());
				User.extend_from_slice(&0u16.to_le_bytes());
				User.extend_from_slice(&1u16.to_le_bytes());
				User.extend_from_slice(&0u16.to_le_bytes());
				vec![User, Vec::new()]
			}
			MftCodec::Mp2 => {
				let mut User = Vec::new();
				User.extend_from_slice(&2u16.to_le_bytes());
				User.extend_from_slice(&0u32.to_le_bytes());
				User.extend_from_slice(&1u16.to_le_bytes());
				User.extend_from_slice(&0u16.to_le_bytes());
				User.extend_from_slice(&1u16.to_le_bytes());
				User.extend_from_slice(&0x10u16.to_le_bytes());
				User.extend_from_slice(&[0u8; 8]);
				vec![User, Vec::new()]
			}
			MftCodec::Ac3 | MftCodec::Eac3 => vec![Vec::new()],
			MftCodec::Vorbis => vec![Config.to_vec(), Vec::new()],
		}
	}

	fn pick_output(T: &IMFTransform, Channels: u32) -> Option<(IMFMediaType, u32, bool)> {

		let mut Offers = Vec::new();
		let mut I = 0;
		while let Ok(O) = unsafe { T.GetOutputAvailableType(0, I) } {
			I += 1;
			let Bits = unsafe { O.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE) }.unwrap_or(16);
			let Ch = unsafe { O.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) }.ok();
			let Float = match unsafe { O.GetGUID(&MF_MT_SUBTYPE) } {
				Ok(G) if G == MFAudioFormat_Float && Bits == 32 => true,
				Ok(G) if G == MFAudioFormat_PCM && matches!(Bits, 16 | 24 | 32) => false,
				_ => continue,
			};
			Offers.push((O, Bits, Float, Ch));
		}
		let Best = |Same: bool| {
			Offers
				.iter()
				.filter(|O| !Same || O.3 == Some(Channels))
				.fold(None::<&(IMFMediaType, u32, bool, Option<u32>)>, |B, O| match B {
					Some(B) if B.2 || (!O.2 && O.1 <= B.1) => Some(B),
					_ => Some(O),
				})
				.map(|O| (O.0.clone(), O.1, O.2))
		};
		Best(true).or_else(|| Best(false))

	}

	pub struct AudioMft {
		t: IMFTransform,
		out_sample: IMFSample,
		provides: bool,
		pub rate: u32,
		pub channels: u16,
		bits: u32,
		float: bool,
		pub name: String,
	}

	unsafe impl Send for AudioMft {}

	impl AudioMft {
		pub fn new(Codec: MftCodec, Config: &[u8], Rate: u32, Channels: u16) -> Result<Self> {

			startup();
			let mut Cands: Vec<(IMFTransform, String)> = Vec::new();
			if Codec == MftCodec::Aac {
				if let Ok(T) = unsafe { CoCreateInstance::<_, IMFTransform>(&CLSID_AAC_DEC, None, CLSCTX_INPROC_SERVER) } {
					Cands.push((T, "AAC Decoder MFT".into()));
				}
			} else {
				for A in activates(Codec) {
					if let Ok(T) = unsafe { A.ActivateObject::<IMFTransform>() } {
						Cands.push((T, friendly_name(&A)));
					}
				}
			}
			if Cands.is_empty() {
				return Err(Error::Unsupported(Codec.missing()));
			}
			let mut Last = None;
			for (T, Name) in Cands {
				match Self::start(T, Name, Codec, Config, Rate, Channels) {
					Ok(M) => return Ok(M),
					Err(E) => Last = Some(E),
				}
			}
			Err(Last.unwrap_or(Error::Unsupported(Codec.missing())))

		}

		fn start(T: IMFTransform, Name: String, Codec: MftCodec, Config: &[u8], Rate: u32, Channels: u16) -> Result<Self> {

			let Bits = 16u32;
			unsafe {
				let E = |W: &'static str| move |E| gpu_err(W, E);
				let mut Set = false;
				let mut LastErr = None;
				for User in user_data_variants(Codec, Config) {
					let Ty = MFCreateMediaType().map_err(E("media type"))?;
					Ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).map_err(E("major"))?;
					Ty.SetGUID(&MF_MT_SUBTYPE, &subtype(Codec)).map_err(E("subtype"))?;
					Ty.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, Rate).map_err(E("rate"))?;
					Ty.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, Channels as u32).map_err(E("channels"))?;
					Ty.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, Bits).map_err(E("bits"))?;
					if Codec == MftCodec::Aac {
						Ty.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0).map_err(E("payload"))?;
						Ty.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29).map_err(E("profile"))?;
					} else {
						Ty.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 1).map_err(E("alignment"))?;
					}
					if !User.is_empty() {
						Ty.SetBlob(&MF_MT_USER_DATA, &User).map_err(E("user data"))?;
					}
					match T.SetInputType(0, &Ty, 0) {
						Ok(()) => {
							Set = true;
							break;
						}
						Err(Er) => LastErr = Some(Er),
					}
				}
				if !Set {
					return Err(gpu_err(&format!("{} input type ({Name})", Codec.name()), LastErr.unwrap()));
				}
				let (O, Obits, Float) = pick_output(&T, Channels as u32).ok_or(Error::Unsupported(Codec.missing()))?;
				T.SetOutputType(0, &O, 0).map_err(E("output type"))?;
				let OutRate = O.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(Rate);
				let OutCh = O.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(Channels as u32);
				T.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0).map_err(E("begin"))?;
				T.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0).map_err(E("start"))?;
				let Info = T.GetOutputStreamInfo(0).map_err(E("stream info"))?;
				let Provides = Info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
				let OutCap = Info.cbSize.max(1 << 16);
				let OutSample = MFCreateSample().map_err(E("sample"))?;
				let Buf = MFCreateMemoryBuffer(OutCap).map_err(E("buffer"))?;
				OutSample.AddBuffer(&Buf).map_err(E("add buffer"))?;
				Ok(AudioMft { t: T, out_sample: OutSample, provides: Provides, rate: OutRate, channels: OutCh as u16, bits: Obits, float: Float, name: Name })
			}

		}

		pub fn push(&mut self, Packet: &[u8], Time: i64, Duration: i64) -> Result<()> {
			unsafe {
				let Buf = MFCreateMemoryBuffer(Packet.len().max(1) as u32).map_err(|E| gpu_err("buffer", E))?;
				let mut P = std::ptr::null_mut();
				Buf.Lock(&mut P, None, None).map_err(|E| gpu_err("lock", E))?;
				std::ptr::copy_nonoverlapping(Packet.as_ptr(), P, Packet.len());
				Buf.Unlock().map_err(|E| gpu_err("unlock", E))?;
				Buf.SetCurrentLength(Packet.len() as u32).map_err(|E| gpu_err("length", E))?;
				let S = MFCreateSample().map_err(|E| gpu_err("sample", E))?;
				S.AddBuffer(&Buf).map_err(|E| gpu_err("add buffer", E))?;
				let _ = S.SetSampleTime(Time);
				let _ = S.SetSampleDuration(Duration);
				self.t.ProcessInput(0, &S, 0).map_err(|E| gpu_err("input", E))
			}
		}

		pub fn drain(&mut self) {
			unsafe {
				let _ = self.t.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
			}
		}

		pub fn flush(&mut self) {
			unsafe {
				let _ = self.t.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
				let _ = self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
			}
		}

		pub fn pull(&mut self) -> Result<Option<Vec<f32>>> {

			for _ in 0..4 {
				unsafe {
					if !self.provides {
						if let Ok(B) = self.out_sample.GetBufferByIndex(0) {
							let _ = B.SetCurrentLength(0);
						}
					}
					let Given = if self.provides { None } else { Some(self.out_sample.clone()) };
					let mut Out = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(Given), dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }];
					let mut Status = 0u32;
					let R = self.t.ProcessOutput(0, &mut Out, &mut Status);
					let [O] = Out;
					let Got = std::mem::ManuallyDrop::into_inner(O.pSample);
					drop(std::mem::ManuallyDrop::into_inner(O.pEvents));
					match R {
						Ok(()) => {
							let Sample = if self.provides { Got.ok_or(Error::Invalid("audio decoder gave no sample"))? } else { self.out_sample.clone() };
							let Buf = Sample.ConvertToContiguousBuffer().map_err(|E| gpu_err("output buffer", E))?;
							let (mut P, mut Len) = (std::ptr::null_mut(), 0u32);
							Buf.Lock(&mut P, None, Some(&mut Len)).map_err(|E| gpu_err("lock output", E))?;
							let Bytes = std::slice::from_raw_parts(P, Len as usize).to_vec();
							Buf.Unlock().map_err(|E| gpu_err("unlock output", E))?;
							let mut Pcm = Vec::with_capacity(Bytes.len() / 4);
							super::convert_pcm(&Bytes, self.bits as u16, self.float, false, &mut Pcm);
							if Pcm.is_empty() {
								continue;
							}
							return Ok(Some(Pcm));
						}
						Err(E) if E.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
						Err(E) if E.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
							let Some((C, Bits, Float)) = pick_output(&self.t, self.channels as u32) else {
								return Err(Error::Unsupported("audio decoder offers no PCM output"));
							};
							self.t.SetOutputType(0, &C, 0).map_err(|E| gpu_err("output type", E))?;
							self.rate = C.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(self.rate);
							self.channels = C.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(self.channels as u32) as u16;
							self.bits = Bits;
							self.float = Float;
						}
						Err(E) => return Err(gpu_err("output", E)),
					}
				}
			}
			Ok(None)

		}
	}
}

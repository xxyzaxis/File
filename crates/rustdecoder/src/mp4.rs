use std::io::{Read, Seek, SeekFrom};

use crate::{Error, Result};

const MOOV_MAX: u64 = 256 << 20;

#[derive(Debug, Clone)]
pub struct Movie {
	pub timescale: u32,
	pub duration: u64,
	pub tracks: Vec<Track>,
}

impl Movie {
	pub fn duration_secs(&self) -> f64 {
		if self.timescale == 0 { 0.0 } else { self.duration as f64 / self.timescale as f64 }
	}

	pub fn video(&self) -> Option<&Track> {

		let mut V = self.tracks.iter().filter(|T| T.kind == Kind::Video && !T.samples.is_empty());
		let First = V.next()?;
		if First.default { Some(First) } else { std::iter::once(First).chain(V).find(|T| T.default).or(Some(First)) }

	}

	pub fn audio_tracks(&self) -> Vec<AudioTrack> {

		let Usable: Vec<usize> = (0..self.tracks.len()).filter(|&I| self.tracks[I].kind == Kind::Audio && !self.tracks[I].samples.is_empty()).collect();
		let mut Out: Vec<AudioTrack> = Vec::new();
		let mut Taken = vec![false; self.tracks.len()];
		for &I in &Usable {
			if Taken[I] {
				continue;
			}
			let T = &self.tracks[I];
			let mut Members = vec![I];
			if T.channels == 1 && matches!(T.codec, Codec::Pcm { .. }) {
				for &J in Usable.iter().filter(|&&J| J > I && !Taken[J]) {
					if self.mono_pair(I, J) {
						Members.push(J);
					}
				}
			}
			for &M in &Members {
				Taken[M] = true;
			}
			Out.push(AudioTrack {
				channels: Members.len() as u16 * T.channels.max(1),
				codec: T.codec.audio_name(),
				sample_rate: T.sample_rate,
				language: T.meta.language.clone(),
				name: T.meta.name.clone(),
				default: Members.iter().any(|&M| self.tracks[M].default),
				members: Members,
			});
		}
		Out

	}

	pub fn default_audio_track(List: &[AudioTrack]) -> Option<usize> {
		List.iter().position(|A| A.default).or(if List.is_empty() { None } else { Some(0) })
	}

	fn mono_pair(&self, A: usize, B: usize) -> bool {

		let (X, Y) = (&self.tracks[A], &self.tracks[B]);
		let SameLang = |P: &str, Q: &str| P == Q || P.is_empty() || Q.is_empty() || P == "und" || Q == "und";
		let End = |T: &Track| T.samples.last().map_or(0.0, |S| T.seconds(S.pts));
		X.channels == 1
			&& Y.channels == 1
			&& X.codec == Y.codec
			&& X.fourcc == Y.fourcc
			&& X.sample_rate == Y.sample_rate
			&& X.samples.len() == Y.samples.len()
			&& (End(X) - End(Y)).abs() < 0.001
			&& SameLang(&X.meta.language, &Y.meta.language)

	}

	pub fn audio(&self) -> Option<&Track> {

		let mut V = self.tracks.iter().filter(|T| T.kind == Kind::Audio && !T.samples.is_empty());
		let First = V.next()?;
		if First.default { Some(First) } else { std::iter::once(First).chain(V).find(|T| T.default).or(Some(First)) }

	}
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioTrack {
	pub members: Vec<usize>,
	pub codec: &'static str,
	pub channels: u16,
	pub sample_rate: u32,
	pub language: String,
	pub name: String,
	pub default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackMeta {
	pub language: String,
	pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
	Video,
	Audio,
	Other,
}

pub const AES3: [u8; 4] = *b"aes3";

impl Codec {
	pub fn audio_name(&self) -> &'static str {
		match self {
			Codec::Aac { .. } => "AAC",
			Codec::Opus { .. } => "Opus",
			Codec::Vorbis { .. } => "Vorbis",
			Codec::Flac { .. } => "FLAC",
			Codec::Mp3 => "MP3",
			Codec::Ac3 { .. } => "AC-3",
			Codec::Eac3 { .. } => "E-AC-3",
			Codec::Pcm { .. } => "PCM",
			_ => "other",
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Codec {
	H264 { config: Vec<u8> },
	Hevc { config: Vec<u8> },
	Aac { config: Vec<u8> },
	Vp9 { config: Vec<u8> },
	Av1 { config: Vec<u8> },
	Opus { config: Vec<u8> },
	Vorbis { config: Vec<u8> },
	Flac { config: Vec<u8> },
	Mp3,
	Ac3 { config: Vec<u8> },
	Eac3 { config: Vec<u8> },
	Pcm { bits: u16, float: bool, big_endian: bool },
	Other,
}

#[derive(Debug, Clone)]
pub struct Track {
	pub id: u32,
	pub kind: Kind,
	pub fourcc: [u8; 4],
	pub codec: Codec,
	pub timescale: u32,
	pub width: u32,
	pub height: u32,
	pub rotation: u16,
	pub channels: u16,
	pub sample_rate: u32,
	pub samples: Vec<Sample>,
	pub colour: Option<Colour>,
	pub default: bool,
	pub codec_delay_ns: u64,
	pub discard_padding_ns: u64,
	pub par: Option<(u32, u32)>,
	pub storage: Storage,
	pub meta: TrackMeta,
}

#[derive(Debug, Clone, Default)]
pub enum Storage {
	#[default]
	Plain,
	Ts(std::sync::Arc<crate::ts::Layout>),
	AnnexB(std::sync::Arc<AnnexB>),
}

#[derive(Debug, Clone)]
pub struct AnnexB {
	pub hevc: bool,
	pub raw: Vec<u32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Colour {
	pub matrix: u8,
	pub transfer: u8,
	pub primaries: u8,
	pub full_range: Option<bool>,
	pub bits_per_channel: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
	pub offset: u64,
	pub size: u32,
	pub dts: i64,
	pub pts: i64,
	pub key: bool,
}

impl Track {
	pub fn seconds(&self, T: i64) -> f64 {
		if self.timescale == 0 { 0.0 } else { T as f64 / self.timescale as f64 }
	}

	pub fn read_sample<R: Read + Seek>(&self, R: &mut R, I: usize, Buf: &mut Vec<u8>) -> Result<()> {

		let S = self.samples.get(I).ok_or(Error::Invalid("sample index"))?;
		match &self.storage {
			Storage::Plain => {}
			Storage::Ts(L) => return L.read(R, S, I, Buf),
			Storage::AnnexB(A) => {
				let Size = *A.raw.get(I).ok_or(Error::Invalid("sample index"))?;
				in_file(R, S.offset, Size)?;
				let mut Raw = vec![0u8; Size as usize];
				R.seek(SeekFrom::Start(S.offset))?;
				R.read_exact(&mut Raw)?;
				Buf.clear();
				crate::nal::annexb_to_length_prefixed(&Raw, A.hevc, Buf);
				return Ok(());
			}
		}
		in_file(R, S.offset, S.size)?;
		Buf.clear();
		Buf.resize(S.size as usize, 0);
		R.seek(SeekFrom::Start(S.offset))?;
		R.read_exact(Buf)?;
		match self.codec {
			Codec::H264 { .. } | Codec::Hevc { .. } if crate::annexb::is_annexb(Buf) => {
				let Raw = std::mem::take(Buf);
				crate::annexb::to_length_prefixed(&Raw, Buf);
			}
			Codec::Pcm { bits: Bits, .. } if self.fourcc == AES3 => {
				let Raw = std::mem::take(Buf);
				crate::mxf::aes3_to_pcm(&Raw, self.channels as usize, Bits, Buf);
			}
			_ => {}
		}
		Ok(())

	}

	pub fn frame_rate(&self) -> f64 {

		let N = self.samples.len();
		if N < 2 || self.timescale == 0 {
			return 0.0;
		}
		let First = self.samples.iter().map(|S| S.dts).min().unwrap_or(0);
		let Last = self.samples.iter().map(|S| S.dts).max().unwrap_or(0);
		if Last <= First {
			return 0.0;
		}
		(N - 1) as f64 * self.timescale as f64 / (Last - First) as f64

	}
}

fn in_file<R: Seek>(R: &mut R, Offset: u64, Size: u32) -> Result<()> {

	if Size > 4 << 20 && Offset.checked_add(Size as u64).is_none_or(|E| R.seek(SeekFrom::End(0)).map_or(true, |End| E > End)) {
		return Err(Error::Invalid("a sample runs past the end of the file"));
	}
	Ok(())

}

#[cfg(test)]
mod size_tests {
	#[test]
	fn a_large_sample_that_is_not_in_the_file_is_refused_before_its_memory_is_taken() {

		let mut F = std::io::Cursor::new(vec![0u8; 5 << 20]);
		assert!(super::in_file(&mut F, 0, 5 << 20).is_ok());
		assert!(super::in_file(&mut F, 1, 5 << 20).is_err());
		assert!(super::in_file(&mut F, 0, u32::MAX).is_err());
		assert!(super::in_file(&mut F, u64::MAX, 5 << 20).is_err());

	}
}

pub fn read<R: Read + Seek>(R: &mut R) -> Result<Movie> {

	let End = R.seek(SeekFrom::End(0))?;
	let mut Pos = 0u64;
	let mut Moov = None;
	let mut Moofs: Vec<(u64, Vec<u8>)> = Vec::new();
	let mut MoofsLen = 0u64;
	while Pos + 8 <= End {
		R.seek(SeekFrom::Start(Pos))?;
		let mut h = [0u8; 16];
		R.read_exact(&mut h[..8])?;
		let Size32 = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
		let Kind = [h[4], h[5], h[6], h[7]];
		let (Size, Header) = match Size32 {
			0 => (End - Pos, 8),
			1 => {
				R.read_exact(&mut h[8..16])?;
				(u64::from_be_bytes(h[8..16].try_into().unwrap()), 16)
			}
			N => (N, 8),
		};
		if Size < Header || Pos.checked_add(Size).is_none_or(|E| E > End) {
			if Moov.is_some() {
				break;
			}
			return Err(Error::Invalid("top-level box runs past the end of the file"));
		}
		match &Kind {
			b"moov" => {
				let Len = Size - Header;
				if Len > MOOV_MAX {
					return Err(Error::Unsupported("movie header over 256 MB"));
				}
				let mut B = vec![0u8; Len as usize];
				R.read_exact(&mut B)?;
				Moov = Some(B);
			}
			b"moof" if Moov.is_some() => {
				let Len = Size - Header;
				MoofsLen += Len;
				if MoofsLen > MOOV_MAX {
					return Err(Error::Unsupported("fragment headers over 256 MB"));
				}
				let mut B = vec![0u8; Len as usize];
				R.read_exact(&mut B)?;
				Moofs.push((Pos, B));
			}
			_ => {}
		}
		Pos += Size;
	}
	let Some(Moov) = Moov else {
		return Err(Error::Invalid("no movie header (moov)"));
	};
	let (mut Movie, mut Extra) = parse_moov(&Moov)?;
	if !Moofs.is_empty() {
		for (Pos, B) in &Moofs {
			if let Err(E) = add_fragment(&mut Movie.tracks, &mut Extra, *Pos, B) {
				log::debug!("mp4: fragment at {Pos}: {E}");
				break;
			}
		}
		for (T, E) in Movie.tracks.iter_mut().zip(&Extra) {
			let From = E.moov_samples.min(T.samples.len());
			let Whole = T.samples[From..].iter().take_while(|S| S.offset.saturating_add(S.size as u64) <= End).count();
			T.samples.truncate(From + Whole);
		}
		if Movie.duration == 0 && Movie.timescale > 0 {
			Movie.duration = Movie
				.tracks
				.iter()
				.filter(|T| T.timescale > 0)
				.map(|T| {
					let N = T.samples.len();
					let Last = T.samples.iter().map(|S| S.pts).max().unwrap_or(0).max(0);
					let Step = if N >= 2 { (T.samples[N - 1].dts - T.samples[N - 2].dts).max(0) } else { 0 };
					((Last + Step) as i128 * Movie.timescale as i128 / T.timescale as i128) as u64
				})
				.max()
				.unwrap_or(0);
		}
	}
	Ok(Movie)

}

#[derive(Debug, Clone, Default)]
struct Extra {
	moov_samples: usize,
	shift: i64,
	trex: Defaults,
	next_dts: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Defaults {
	duration: u32,
	size: u32,
	flags: u32,
}

fn add_fragment(Tracks: &mut [Track], Extra: &mut [Extra], MoofPos: u64, Moof: &[u8]) -> Result<()> {

	let Boxes = children(Moof)?;
	let mut PrevEnd: Option<u64> = None;
	for (K, Traf) in &Boxes {
		if K != b"traf" {
			continue;
		}
		let Kids = children(Traf)?;
		let Tfhd = child(&Kids, b"tfhd").ok_or(Error::Invalid("no track fragment header"))?;
		let mut C = Cur::new(Tfhd);
		let (_, F) = C.full()?;
		let Id = C.u32()?;
		let BaseNamed = if F & 0x01 != 0 { Some(C.u64()?) } else { None };
		if F & 0x02 != 0 {
			C.skip(4)?;
		}
		let Some(Ti) = Tracks.iter().position(|T| T.id == Id) else { continue };
		let mut D = Extra[Ti].trex;
		if F & 0x08 != 0 {
			D.duration = C.u32()?;
		}
		if F & 0x10 != 0 {
			D.size = C.u32()?;
		}
		if F & 0x20 != 0 {
			D.flags = C.u32()?;
		}
		let Base = BaseNamed.unwrap_or(if F & 0x02_0000 != 0 { MoofPos } else { PrevEnd.unwrap_or(MoofPos) });

		if let Some(Tfdt) = child(&Kids, b"tfdt") {
			let mut C = Cur::new(Tfdt);
			let (V, _) = C.full()?;
			let T = if V == 1 { C.u64()? as i64 } else { C.u32()? as i64 };
			Extra[Ti].next_dts = Some(T + Extra[Ti].shift);
		}
		let mut DataEnd = Base;
		let mut FirstRun = true;
		for (K, Trun) in &Kids {
			if K != b"trun" {
				continue;
			}
			let mut C = Cur::new(Trun);
			let (V, F) = C.full()?;
			let N = C.u32()? as usize;
			let mut Off = if F & 0x01 != 0 { (Base as i64).wrapping_add(C.i32()? as i64) as u64 } else if FirstRun { Base } else { DataEnd };
			let FirstFlags = if F & 0x04 != 0 { Some(C.u32()?) } else { None };
			FirstRun = false;
			let Per = 4 * ((F & 0x100 != 0) as usize + (F & 0x200 != 0) as usize + (F & 0x400 != 0) as usize + (F & 0x800 != 0) as usize);
			let N = if Per == 0 { N.min(50_000_000usize) } else { N.min(C.left() / Per) };
			let T = &mut Tracks[Ti];
			if T.samples.len() + N > 50_000_000usize {
				return Err(Error::Unsupported("too many samples"));
			}
			T.samples.reserve(N);
			for I in 0..N {
				let Dur = if F & 0x100 != 0 { C.u32()? } else { D.duration };
				let Size = if F & 0x200 != 0 { C.u32()? } else { D.size };
				let Flags = if F & 0x400 != 0 { C.u32()? } else if I == 0 { FirstFlags.unwrap_or(D.flags) } else { D.flags };
				let Cts = if F & 0x800 != 0 {
					let Raw = C.u32()?;
					if V == 0 && Raw <= i32::MAX as u32 { Raw as i64 } else { Raw as i32 as i64 }
				} else {
					0
				};
				let Dts = match Extra[Ti].next_dts {
					Some(X) => X,
					None => match T.samples.as_slice() {
						[.., A, B] => B.dts.saturating_add(B.dts.saturating_sub(A.dts)),
						[B] => B.dts,
						[] => Extra[Ti].shift,
					},
				};
				T.samples.push(Sample { offset: Off, size: Size, dts: Dts, pts: Dts.saturating_add(Cts), key: Flags & (0x0001_0000u32 | 0x0100_0000u32) == 0 });
				Extra[Ti].next_dts = Some(Dts.saturating_add(Dur as i64));
				Off = Off.saturating_add(Size as u64);
			}
			DataEnd = DataEnd.max(Off);
		}
		PrevEnd = Some(DataEnd);
	}
	Ok(())

}

struct Cur<'a> {
	b: &'a [u8],
	p: usize,
}

impl<'a> Cur<'a> {
	fn new(B: &'a [u8]) -> Self {
		Self { b: B, p: 0 }
	}
	fn left(&self) -> usize {
		self.b.len() - self.p
	}
	fn bytes(&mut self, N: usize) -> Result<&'a [u8]> {

		if self.left() < N {
			return Err(Error::Invalid("box cut short"));
		}
		let S = &self.b[self.p..self.p + N];
		self.p += N;
		Ok(S)

	}
	fn skip(&mut self, N: usize) -> Result<()> {
		self.bytes(N).map(|_| ())
	}
	fn u8(&mut self) -> Result<u8> {
		Ok(self.bytes(1)?[0])
	}
	fn u16(&mut self) -> Result<u16> {
		Ok(u16::from_be_bytes(self.bytes(2)?.try_into().unwrap()))
	}
	fn u32(&mut self) -> Result<u32> {
		Ok(u32::from_be_bytes(self.bytes(4)?.try_into().unwrap()))
	}
	fn i32(&mut self) -> Result<i32> {
		Ok(self.u32()? as i32)
	}
	fn u64(&mut self) -> Result<u64> {
		Ok(u64::from_be_bytes(self.bytes(8)?.try_into().unwrap()))
	}
	fn fourcc(&mut self) -> Result<[u8; 4]> {
		Ok(self.bytes(4)?.try_into().unwrap())
	}
	fn full(&mut self) -> Result<(u8, u32)> {

		let V = self.u32()?;
		Ok(((V >> 24) as u8, V & 0x00ff_ffff))

	}
	fn rest(&mut self) -> &'a [u8] {

		let S = &self.b[self.p..];
		self.p = self.b.len();
		S

	}
}

fn children(B: &[u8]) -> Result<Vec<([u8; 4], &[u8])>> {

	let mut Out = Vec::new();
	let mut C = Cur::new(B);
	while C.left() >= 8 {
		let Size32 = C.u32()? as u64;
		let Kind = C.fourcc()?;
		let (Size, Header) = match Size32 {
			0 => (C.left() as u64 + 8, 8u64),
			1 => (C.u64()?, 16),
			N => (N, 8),
		};
		if Size < Header || Size - Header > C.left() as u64 {
			return Err(Error::Invalid("box runs past its parent"));
		}
		Out.push((Kind, C.bytes((Size - Header) as usize)?));
	}
	Ok(Out)

}

fn child<'a>(Boxes: &[([u8; 4], &'a [u8])], Kind: &[u8; 4]) -> Option<&'a [u8]> {
	Boxes.iter().find(|(K, _)| K == Kind).map(|(_, B)| *B)
}

fn parse_moov(B: &[u8]) -> Result<(Movie, Vec<Extra>)> {

	let Boxes = children(B)?;
	let Mvhd = child(&Boxes, b"mvhd").ok_or(Error::Invalid("no movie header (mvhd)"))?;
	let mut C = Cur::new(Mvhd);
	let (V, _) = C.full()?;
	let (Timescale, Duration) = if V == 1 {
		C.skip(16)?;
		(C.u32()?, C.u64()?)
	} else {
		C.skip(8)?;
		(C.u32()?, C.u32()? as u64)
	};
	let Fragmented = child(&Boxes, b"mvex").is_some();
	let mut Trex: Vec<(u32, Defaults)> = Vec::new();
	if let Some(Mvex) = child(&Boxes, b"mvex") {
		for (K, T) in children(Mvex).unwrap_or_default() {
			if &K == b"trex" {
				let mut C = Cur::new(T);
				let R = (|| -> Result<(u32, Defaults)> {
					C.full()?;
					let Id = C.u32()?;
					C.skip(4)?;
					Ok((Id, Defaults { duration: C.u32()?, size: C.u32()?, flags: C.u32()? }))
				})();
				if let Ok(X) = R {
					Trex.push(X);
				}
			}
		}
	}
	let mut Tracks = Vec::new();
	let mut Extra = Vec::new();
	for (K, T) in &Boxes {
		if K == b"trak" {
			match parse_trak(T, Timescale, Fragmented) {
				Ok((T, Shift)) => {
					Extra.push(Extra {
						moov_samples: T.samples.len(),
						shift: Shift,
						trex: Trex.iter().find(|X| X.0 == T.id).map_or(Defaults::default(), |X| X.1),
						next_dts: None,
					});
					Tracks.push(T);
				}
				Err(E) => log::debug!("mp4: skipping a track: {E}"),
			}
		}
	}
	Ok((Movie { timescale: Timescale, duration: Duration, tracks: Tracks }, Extra))

}

fn rotation(M: &[i32; 9]) -> u16 {

	let (A, B) = (M[0] as f64, M[1] as f64);
	let Deg = B.atan2(A).to_degrees();
	(((Deg / 90.0).round() as i32).rem_euclid(4) * 90) as u16

}

const MAC_LANGUAGES: [&str; 86] = [
	"eng", "fra", "deu", "ita", "nld", "swe", "spa", "dan", "por", "nor", "heb", "jpn", "ara", "fin", "ell", "isl", "mlt", "tur", "hrv", "zho", "urd", "hin", "tha", "kor", "lit", "pol", "hun", "est",
	"lav", "", "fao", "fas", "rus", "zho", "nld", "gle", "sqi", "ron", "ces", "slk", "slv", "yid", "srp", "mkd", "bul", "ukr", "bel", "uzb", "kaz", "aze", "aze", "hye", "kat", "ron", "kir", "tgk",
	"tuk", "mon", "mon", "pus", "kur", "kas", "snd", "bod", "nep", "san", "mar", "ben", "asm", "guj", "pan", "ori", "mal", "kan", "tam", "tel", "sin", "mya", "khm", "lao", "vie", "ind", "tgl", "msa",
	"msa", "amh",
];

fn parse_trak(B: &[u8], MovieTimescale: u32, Fragmented: bool) -> Result<(Track, i64)> {

	let Boxes = children(B)?;
	let Tkhd = child(&Boxes, b"tkhd").ok_or(Error::Invalid("no track header"))?;
	let mut C = Cur::new(Tkhd);
	let (V, TkhdFlags) = C.full()?;
	let Id = if V == 1 {
		C.skip(16)?;
		let Id = C.u32()?;
		C.skip(4 + 8)?;
		Id
	} else {
		C.skip(8)?;
		let Id = C.u32()?;
		C.skip(4 + 4)?;
		Id
	};
	C.skip(8 + 2 + 2 + 2 + 2)?;
	let mut M = [0i32; 9];
	for X in &mut M {
		*X = C.i32()?;
	}
	let Rot = rotation(&M);

	let Mdia = children(child(&Boxes, b"mdia").ok_or(Error::Invalid("no media box"))?)?;
	let Mdhd = child(&Mdia, b"mdhd").ok_or(Error::Invalid("no media header"))?;
	let mut C = Cur::new(Mdhd);
	let (V, _) = C.full()?;
	let Timescale = if V == 1 {
		C.skip(16)?;
		C.u32()?
	} else {
		C.skip(8)?;
		C.u32()?
	};
	let Language = (|| -> Result<String> {
		C.skip(if V == 1 { 8 } else { 4 })?;
		let L = C.u16()?;
		if L < 0x400 {
			return Ok(MAC_LANGUAGES.get(L as usize).copied().unwrap_or("").to_string());
		}
		let S: String = (0..3).map(|I| (((L >> (10 - 5 * I)) & 31) as u8 + 0x60) as char).collect();
		Ok(if S.chars().all(|C| C.is_ascii_lowercase()) { S } else { String::new() })
	})()
	.unwrap_or_default();
	let HandlerName = child(&Mdia, b"hdlr").map(|h| {
		let B = h.get(24..).unwrap_or(&[]);
		let B = if !B.is_empty() && B[0] as usize == B.len() - 1 { &B[1..] } else { B };
		String::from_utf8_lossy(B).trim_end_matches('\0').trim().to_string()
	});
	let Handler = child(&Mdia, b"hdlr").map(|h| {
		let mut C = Cur::new(h);
		let _ = C.full();
		let _ = C.u32();
		C.fourcc().unwrap_or(*b"    ")
	});
	let Kind = match Handler.as_ref() {
		Some(b"vide") => Kind::Video,
		Some(b"soun") => Kind::Audio,
		_ => Kind::Other,
	};
	let Minf = children(child(&Mdia, b"minf").ok_or(Error::Invalid("no media information"))?)?;
	let Stbl = children(child(&Minf, b"stbl").ok_or(Error::Invalid("no sample table"))?)?;

	let mut T = Track {
		id: Id,
		kind: Kind,
		fourcc: *b"    ",
		codec: Codec::Other,
		timescale: Timescale,
		width: 0,
		height: 0,
		rotation: if Kind == Kind::Video { Rot } else { 0 },
		channels: 0,
		sample_rate: 0,
		samples: Vec::new(),
		colour: None,
		default: true,
		codec_delay_ns: 0,
		discard_padding_ns: 0,
		par: None,
		storage: Storage::Plain,
		meta: TrackMeta::default(),
	};
	T.default = TkhdFlags & 1 != 0;
	T.meta.language = if Language == "und" { String::new() } else { Language };
	let UdtaName = child(&Boxes, b"udta").and_then(|U| children(U).ok()).and_then(|K| child(&K, b"name").map(|N| String::from_utf8_lossy(N).trim_end_matches('\0').trim().to_string()));
	let Stock = |N: &str| N.is_empty() || N.ends_with("Handler") || N.contains("Media Handler") || N == "Core Media Audio" || N == "Core Media Video";
	T.meta.name = match (UdtaName, HandlerName) {
		(Some(N), _) if !N.is_empty() => N,
		(_, Some(N)) if !Stock(&N) => N,
		_ => String::new(),
	};
	if let Some(Stsd) = child(&Stbl, b"stsd") {
		parse_stsd(Stsd, &mut T)?;
	}
	let Table = if Kind == Kind::Audio && matches!(T.codec, Codec::Pcm { .. }) { pcm_chunks(&Stbl) } else { samples(&Stbl) };
	T.samples = match Table {
		Ok(S) => S,
		Err(_) if Fragmented => Vec::new(),
		Err(E) => return Err(E),
	};
	let Shift = edit_shift(child(&Boxes, b"edts"), MovieTimescale, Timescale)?;
	if Shift != 0 {
		for S in &mut T.samples {
			S.dts += Shift;
			S.pts += Shift;
		}
	}
	Ok((T, Shift))

}

fn edit_shift(Edts: Option<&[u8]>, MovieTimescale: u32, Timescale: u32) -> Result<i64> {

	let Some(Edts) = Edts else { return Ok(0) };
	let Some(Elst) = child(&children(Edts)?, b"elst") else { return Ok(0) };
	let mut C = Cur::new(Elst);
	let (V, _) = C.full()?;
	let N = C.u32()?;
	let mut Delay = 0i64;
	for _ in 0..N.min(64) {
		let (Dur, MediaTime) = if V == 1 { (C.u64()? as i64, C.u64()? as i64) } else { (C.u32()? as i64, C.i32()? as i64) };
		C.skip(4)?;
		if MediaTime == -1 {
			if MovieTimescale > 0 {
				Delay += (Dur as i128 * Timescale as i128 / MovieTimescale as i128) as i64;
			}
			continue;
		}
		return Ok(Delay - MediaTime);
	}
	Ok(Delay)

}

fn parse_stsd(B: &[u8], T: &mut Track) -> Result<()> {

	let mut C = Cur::new(B);
	C.full()?;
	let N = C.u32()?;
	let Entries = children(C.rest())?;
	let Some((Fourcc, E)) = Entries.into_iter().take(N as usize).next() else { return Ok(()) };
	T.fourcc = Fourcc;
	match T.kind {
		Kind::Video => {
			let mut C = Cur::new(E);
			C.skip(6 + 2 + 2 + 2 + 12)?;
			T.width = C.u16()? as u32;
			T.height = C.u16()? as u32;
			C.skip(4 + 4 + 4 + 2 + 32 + 2 + 2)?;
			let Kids = children(C.rest())?;
			if let Some(P) = child(&Kids, b"pasp").filter(|P| P.len() >= 8) {
				let (h, V) = (u32::from_be_bytes([P[0], P[1], P[2], P[3]]), u32::from_be_bytes([P[4], P[5], P[6], P[7]]));
				if h > 0 && V > 0 {
					T.par = Some((h, V));
				}
			}
			T.codec = match &Fourcc {
				b"avc1" | b"avc3" => child(&Kids, b"avcC").map_or(Codec::Other, |X| Codec::H264 { config: X.to_vec() }),
				b"hvc1" | b"hev1" => child(&Kids, b"hvcC").map_or(Codec::Other, |X| Codec::Hevc { config: X.to_vec() }),
				b"av01" => child(&Kids, b"av1C").map_or(Codec::Other, |X| Codec::Av1 { config: X.to_vec() }),
				_ => Codec::Other,
			};
		}
		Kind::Audio => {
			let mut C = Cur::new(E);
			C.skip(6 + 2)?;
			let Version = C.u16()?;
			C.skip(2 + 4)?;
			let mut Channels = C.u16()?;
			let mut Bits = C.u16()?;
			C.skip(2 + 2)?;
			let mut Rate = C.u32()? >> 16;
			let mut LpcmFlags = 0u32;
			match Version {
				1 => C.skip(16)?,
				2 => {
					C.skip(4)?;
					Rate = f64::from_bits(C.u64()?) as u32;
					Channels = C.u32()? as u16;
					C.skip(4)?;
					Bits = C.u32()? as u16;
					LpcmFlags = C.u32()?;
					C.skip(8)?;
				}
				_ => {}
			}
			T.channels = Channels;
			T.sample_rate = Rate;
			let Kids = children(C.rest()).unwrap_or_default();
			T.codec = match &Fourcc {
				b"mp4a" => match esds(&Kids) {
					Some((0x6B | 0x69, _)) => Codec::Mp3,
					Some((_, Some(Config))) => Codec::Aac { config: Config },
					_ => Codec::Other,
				},
				b".mp3" => Codec::Mp3,
				b"Opus" => child(&Kids, b"dOps").and_then(|D| opus_head(D, Channels, Rate)).map_or(Codec::Other, |Config| Codec::Opus { config: Config }),
				b"fLaC" => child(&Kids, b"dfLa").filter(|D| D.len() > 4).map_or(Codec::Other, |D| {
					let mut Config = b"fLaC".to_vec();
					Config.extend_from_slice(&D[4..]);
					Codec::Flac { config: Config }
				}),
				b"ac-3" => Codec::Ac3 { config: child(&Kids, b"dac3").unwrap_or_default().to_vec() },
				b"ec-3" => Codec::Eac3 { config: child(&Kids, b"dec3").unwrap_or_default().to_vec() },
				b"twos" => Codec::Pcm { bits: if Bits == 8 { 8 } else { 16 }, float: false, big_endian: true },
				b"sowt" => Codec::Pcm { bits: 16, float: false, big_endian: false },
				b"in24" => Codec::Pcm { bits: 24, float: false, big_endian: !little_endian(&Kids) },
				b"in32" => Codec::Pcm { bits: 32, float: false, big_endian: !little_endian(&Kids) },
				b"fl32" => Codec::Pcm { bits: 32, float: true, big_endian: !little_endian(&Kids) },
				b"fl64" => Codec::Pcm { bits: 64, float: true, big_endian: !little_endian(&Kids) },
				b"lpcm" => Codec::Pcm { bits: Bits, float: LpcmFlags & 1 != 0, big_endian: LpcmFlags & 2 != 0 },
				b"ipcm" | b"fpcm" => {
					let Le = child(&Kids, b"pcmC").and_then(|P| P.get(4)).is_some_and(|F| F & 1 != 0);
					Codec::Pcm { bits: Bits, float: &Fourcc == b"fpcm", big_endian: !Le }
				}
				_ => Codec::Other,
			};
		}
		Kind::Other => {}
	}
	Ok(())

}

fn little_endian(Kids: &[([u8; 4], &[u8])]) -> bool {
	child(Kids, b"wave").and_then(|W| children(W).ok()).and_then(|W| child(&W, b"enda").map(|E| E.get(1) == Some(&1) || E.first() == Some(&1))).unwrap_or(false)
}

fn opus_head(D: &[u8], Channels: u16, Rate: u32) -> Option<Vec<u8>> {

	if D.len() < 11 {
		return None;
	}
	let _ = (Channels, Rate);
	let mut h = b"OpusHead".to_vec();
	h.push(1);
	h.push(D[1]);
	h.extend_from_slice(&u16::from_be_bytes([D[2], D[3]]).to_le_bytes());
	h.extend_from_slice(&u32::from_be_bytes([D[4], D[5], D[6], D[7]]).to_le_bytes());
	h.extend_from_slice(&i16::from_be_bytes([D[8], D[9]]).to_le_bytes());
	h.extend_from_slice(&D[10..]);
	Some(h)

}

fn esds(Kids: &[([u8; 4], &[u8])]) -> Option<(u8, Option<Vec<u8>>)> {

	let esds = child(Kids, b"esds").or_else(|| {
		let Wave = child(Kids, b"wave")?;
		let W = children(Wave).ok()?;
		child(&W, b"esds")
	})?;
	let mut C = Cur::new(esds);
	C.full().ok()?;
	fn desc<'a>(C: &mut Cur<'a>) -> Option<(u8, Cur<'a>)> {

		let Tag = C.u8().ok()?;
		let mut Len = 0usize;
		for _ in 0..4 {
			let B = C.u8().ok()?;
			Len = (Len << 7) | (B & 0x7f) as usize;
			if B & 0x80 == 0 {
				break;
			}
		}
		Some((Tag, Cur::new(C.bytes(Len.min(C.left())).ok()?)))

	}
	let (Tag, mut Es) = desc(&mut C)?;
	if Tag != 3 {
		return None;
	}
	Es.skip(2).ok()?;
	let Flags = Es.u8().ok()?;
	if Flags & 0x80 != 0 {
		Es.skip(2).ok()?;
	}
	if Flags & 0x40 != 0 {
		let N = Es.u8().ok()? as usize;
		Es.skip(N).ok()?;
	}
	if Flags & 0x20 != 0 {
		Es.skip(2).ok()?;
	}
	let (Tag, mut Dc) = desc(&mut Es)?;
	if Tag != 4 {
		return None;
	}
	let Oti = Dc.u8().ok()?;
	Dc.skip(12).ok()?;
	let Asc = desc(&mut Dc).and_then(|(Tag, Info)| (Tag == 5).then(|| Info.b.to_vec()));
	Some((Oti, Asc))

}

fn pcm_chunks(Stbl: &[([u8; 4], &[u8])]) -> Result<Vec<Sample>> {

	let Some(Stsz) = child(Stbl, b"stsz") else { return samples(Stbl) };
	let mut C = Cur::new(Stsz);
	C.full()?;
	let Size = C.u32()? as u64;
	let Count = C.u32()? as u64;
	if Size == 0 {
		return samples(Stbl);
	}
	let mut Stts = Vec::new();
	if let Some(B) = child(Stbl, b"stts") {
		let mut C = Cur::new(B);
		C.full()?;
		let N = (C.u32()? as usize).min(C.left() / 8);
		for _ in 0..N {
			Stts.push((C.u32()? as u64, C.u32()? as i64));
		}
	}
	let Chunks: Vec<u64> = if let Some(Stco) = child(Stbl, b"stco") {
		let mut C = Cur::new(Stco);
		C.full()?;
		let N = (C.u32()? as usize).min(C.left() / 4);
		(0..N).map(|_| C.u32().map(|X| X as u64)).collect::<Result<_>>()?
	} else if let Some(Co64) = child(Stbl, b"co64") {
		let mut C = Cur::new(Co64);
		C.full()?;
		let N = (C.u32()? as usize).min(C.left() / 8);
		(0..N).map(|_| C.u64()).collect::<Result<_>>()?
	} else {
		return Err(Error::Invalid("no chunk offsets"));
	};
	let Stsc = child(Stbl, b"stsc").ok_or(Error::Invalid("no sample-to-chunk table"))?;
	let mut C = Cur::new(Stsc);
	C.full()?;
	let N = (C.u32()? as usize).min(C.left() / 12);
	let mut Runs = Vec::with_capacity(N);
	for _ in 0..N {
		let First = C.u32()?;
		let Per = C.u32()?;
		C.skip(4)?;
		Runs.push((First.max(1) as usize, Per as u64));
	}
	let (mut Run, mut Left, mut T, mut Si) = (0usize, Count, 0i64, 0usize);
	let mut InRun = Stts.first().map_or(0, |R| R.0);
	let mut Out = Vec::with_capacity(Chunks.len());
	for (Ci, &Offset) in Chunks.iter().enumerate() {
		while Run + 1 < Runs.len() && Runs[Run + 1].0 <= Ci + 1 {
			Run += 1;
		}
		let Per = Runs.get(Run).filter(|R| R.0 <= Ci + 1).map_or(0, |R| R.1).min(Left);
		if Per == 0 {
			if Left == 0 {
				break;
			}
			continue;
		}
		let Dts = T;
		let mut K = Per;
		while K > 0 && Si < Stts.len() {
			let Take = K.min(InRun);
			T += Take as i64 * Stts[Si].1;
			K -= Take;
			InRun -= Take;
			if InRun == 0 {
				Si += 1;
				InRun = Stts.get(Si).map_or(0, |R| R.0);
			}
		}
		let Bytes = (Per * Size).min(u32::MAX as u64) as u32;
		Out.push(Sample { offset: Offset, size: Bytes, dts: Dts, pts: Dts, key: true });
		Left -= Per;
	}
	Ok(Out)

}

fn samples(Stbl: &[([u8; 4], &[u8])]) -> Result<Vec<Sample>> {

	let mut Sizes: Vec<u32> = Vec::new();
	let mut Count;
	let mut Constant = None;
	if let Some(Stsz) = child(Stbl, b"stsz") {
		let mut C = Cur::new(Stsz);
		C.full()?;
		let Size = C.u32()?;
		Count = C.u32()? as usize;
		if Size != 0 {
			Constant = Some(Size);
		} else {
			Count = Count.min(C.left() / 4);
			Sizes.reserve(Count);
			for _ in 0..Count {
				Sizes.push(C.u32()?);
			}
		}
	} else if let Some(Stz2) = child(Stbl, b"stz2") {
		let mut C = Cur::new(Stz2);
		C.full()?;
		C.skip(3)?;
		let Field = C.u8()?;
		Count = C.u32()? as usize;
		match Field {
			4 => {
				Count = Count.min(C.left() * 2);
				for I in 0..Count {
					let B = C.b[C.p + I / 2];
					Sizes.push(if I % 2 == 0 { (B >> 4) as u32 } else { (B & 15) as u32 });
				}
			}
			8 => {
				Count = Count.min(C.left());
				for _ in 0..Count {
					Sizes.push(C.u8()? as u32);
				}
			}
			16 => {
				Count = Count.min(C.left() / 2);
				for _ in 0..Count {
					Sizes.push(C.u16()? as u32);
				}
			}
			_ => return Err(Error::Invalid("compact sample size field")),
		}
	} else {
		return Ok(Vec::new());
	}

	let mut Dts: Vec<i64> = Vec::new();
	if let Some(Stts) = child(Stbl, b"stts") {
		let mut C = Cur::new(Stts);
		C.full()?;
		let N = (C.u32()? as usize).min(C.left() / 8);
		let mut T = 0i64;
		'outer: for _ in 0..N {
			let K = C.u32()?;
			let Delta = C.u32()? as i64;
			for _ in 0..K {
				if Dts.len() >= Count.min(50_000_000usize) {
					break 'outer;
				}
				Dts.push(T);
				T += Delta;
			}
		}
	}
	Count = Count.min(Dts.len()).min(50_000_000usize);
	if Constant.is_some() {
		Sizes = vec![Constant.unwrap(); Count];
	}
	Count = Count.min(Sizes.len());

	let mut Cts = vec![0i64; Count];
	if let Some(Ctts) = child(Stbl, b"ctts") {
		let mut C = Cur::new(Ctts);
		let (V, _) = C.full()?;
		let N = (C.u32()? as usize).min(C.left() / 8);
		let mut I = 0usize;
		for _ in 0..N {
			let K = C.u32()? as usize;
			let Raw = C.u32()?;
			let Off = if V == 0 && Raw <= i32::MAX as u32 { Raw as i64 } else { Raw as i32 as i64 };
			for _ in 0..K {
				if I >= Count {
					break;
				}
				Cts[I] = Off;
				I += 1;
			}
		}
	}

	let Chunks: Vec<u64> = if let Some(Stco) = child(Stbl, b"stco") {
		let mut C = Cur::new(Stco);
		C.full()?;
		let N = (C.u32()? as usize).min(C.left() / 4);
		(0..N).map(|_| C.u32().map(|X| X as u64)).collect::<Result<_>>()?
	} else if let Some(Co64) = child(Stbl, b"co64") {
		let mut C = Cur::new(Co64);
		C.full()?;
		let N = (C.u32()? as usize).min(C.left() / 8);
		(0..N).map(|_| C.u64()).collect::<Result<_>>()?
	} else {
		return Err(Error::Invalid("no chunk offsets"));
	};

	let Stsc = child(Stbl, b"stsc").ok_or(Error::Invalid("no sample-to-chunk table"))?;
	let mut C = Cur::new(Stsc);
	C.full()?;
	let N = (C.u32()? as usize).min(C.left() / 12);
	let mut Runs = Vec::with_capacity(N);
	for _ in 0..N {
		let First = C.u32()?;
		let Per = C.u32()?;
		C.skip(4)?;
		Runs.push((First.max(1) as usize, Per as usize));
	}

	let mut Key = vec![child(Stbl, b"stss").is_none(); Count];
	if let Some(Stss) = child(Stbl, b"stss") {
		let mut C = Cur::new(Stss);
		C.full()?;
		let N = (C.u32()? as usize).min(C.left() / 4);
		for _ in 0..N {
			let I = C.u32()? as usize;
			if (1..=Count).contains(&I) {
				Key[I - 1] = true;
			}
		}
	}

	let mut Out = Vec::with_capacity(Count);
	let mut I = 0usize;
	let mut Run = 0usize;
	'chunks: for (Ci, &Base) in Chunks.iter().enumerate() {
		let ChunkNo = Ci + 1;
		while Run + 1 < Runs.len() && Runs[Run + 1].0 <= ChunkNo {
			Run += 1;
		}
		let Per = Runs.get(Run).filter(|R| R.0 <= ChunkNo).map_or(0, |R| R.1);
		let mut Off = Base;
		for _ in 0..Per {
			if I >= Count {
				break 'chunks;
			}
			Out.push(Sample { offset: Off, size: Sizes[I], dts: Dts[I], pts: Dts[I] + Cts[I], key: Key[I] });
			Off += Sizes[I] as u64;
			I += 1;
		}
	}
	Ok(Out)

}

#[cfg(test)]
mod tests {
	#[test]
	fn rotation_from_the_matrix() {

		let One = 0x10000;
		assert_eq!(super::rotation(&[One, 0, 0, 0, One, 0, 0, 0, 0x4000_0000]), 0);
		assert_eq!(super::rotation(&[0, One, 0, -One, 0, 0, 0, 0, 0x4000_0000]), 90);
		assert_eq!(super::rotation(&[-One, 0, 0, 0, -One, 0, 0, 0, 0x4000_0000]), 180);
		assert_eq!(super::rotation(&[0, -One, 0, One, 0, 0, 0, 0, 0x4000_0000]), 270);

	}
}

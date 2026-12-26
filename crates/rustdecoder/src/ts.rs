use std::collections::{HashMap, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

use crate::bits::BitReader;
use crate::mp4::{Codec, Kind, Movie, Sample, Storage, Track};
use crate::{Error, Result, h264, hevc, nal};

const WRAP: i64 = 1 << 33;

pub fn detect(Head: &[u8]) -> Option<usize> {

	for Packet in [188usize, 192] {
		let First = Packet - 188;
		let N = ((Head.len().saturating_sub(First)) / Packet).min(4);
		if N >= 2 && (0..N).all(|K| Head[First + K * Packet] == 0x47u8) {
			return Some(Packet);
		}
	}
	None

}

#[derive(Debug)]
pub struct Layout {
	pub packet: usize,
	pub pid: u16,
	pub annexb: Option<bool>,
	pub(crate) skip: Vec<u32>,
	pub(crate) raw: Vec<u32>,
}

impl Layout {
	pub fn raw_size(&self, I: usize) -> u32 {
		self.raw[I]
	}

	pub fn read_raw<R: Read + Seek>(&self, R: &mut R, S: &Sample, I: usize, Out: &mut Vec<u8>) -> Result<()> {

		Out.clear();
		if self.packet == 0 {
			return self.read_raw_ps(R, S, I, Out);
		}
		let Want = *self.raw.get(I).ok_or(Error::Invalid("sample index"))? as usize;
		let mut Skip = self.skip[I] as usize;
		let mut HdrSkip = 0usize;
		R.seek(SeekFrom::Start(S.offset))?;
		let mut Block = vec![0u8; self.packet * 96];
		while Out.len() < Want {
			let N = read_full(R, &mut Block)?;
			let Whole = N / self.packet * self.packet;
			if Whole == 0 {
				break;
			}
			for P in Block[..Whole].chunks_exact(self.packet) {
				let Ts = &P[self.packet - 188..];
				if Ts[0] != 0x47u8 {
					return Err(Error::Invalid("transport stream lost sync inside a sample"));
				}
				if pid_of(Ts) != self.pid {
					continue;
				}
				let Some(mut Pay) = payload(Ts) else { continue };
				if Ts[1] & 0x40 != 0 {
					let (h, _, _) = pes_header(Pay).ok_or(Error::Invalid("PES header cut short"))?;
					HdrSkip = h;
				}
				let K = HdrSkip.min(Pay.len());
				Pay = &Pay[K..];
				HdrSkip -= K;
				let K = Skip.min(Pay.len());
				Pay = &Pay[K..];
				Skip -= K;
				let Take = Pay.len().min(Want - Out.len());
				Out.extend_from_slice(&Pay[..Take]);
				if Out.len() == Want {
					return Ok(());
				}
			}
			if N < Block.len() {
				break;
			}
		}
		Err(Error::Invalid("transport stream sample cut short"))

	}

	fn read_raw_ps<R: Read + Seek>(&self, R: &mut R, S: &Sample, I: usize, Out: &mut Vec<u8>) -> Result<()> {

		let Want = self.raw[I] as usize;
		let mut Skip = self.skip[I] as usize;
		let (Sid, Sub) = ((self.pid & 0xff) as u8, (self.pid >> 8) as u8);
		let mut Pos = S.offset;
		loop {
			R.seek(SeekFrom::Start(Pos))?;
			let mut h = [0u8; 14];
			if read_full(R, &mut h[..6])? < 6 || h[..3] != [0, 0, 1] {
				return Err(Error::Invalid("program stream sample cut short"));
			}
			match h[3] {
				0xBA => {
					read_full(R, &mut h[6..14])?;
					Pos += if h[4] >> 6 == 1 { 14 + (h[13] & 7) as u64 } else { 12 };
					continue;
				}
				0xB9 => return Err(Error::Invalid("program stream sample cut short")),
				_ => {}
			}
			let Len = u16::from_be_bytes([h[4], h[5]]) as usize;
			if h[3] == Sid {
				let mut Pkt = vec![0u8; 6 + Len];
				Pkt[..6].copy_from_slice(&h[..6]);
				R.read_exact(&mut Pkt[6..])?;
				let (Hl, _, _) = crate::ps::pes_header(&Pkt).ok_or(Error::Invalid("PES header cut short"))?;
				let mut Body = Pkt.get(Hl..).unwrap_or(&[]);
				if Sub != 0 {
					if Body.first() != Some(&Sub) {
						Pos += 6 + Len as u64;
						continue;
					}
					Body = Body.get(4..).unwrap_or(&[]);
				}
				let K = Skip.min(Body.len());
				Body = &Body[K..];
				Skip -= K;
				let Take = Body.len().min(Want - Out.len());
				Out.extend_from_slice(&Body[..Take]);
				if Out.len() == Want {
					return Ok(());
				}
			}
			Pos += 6 + Len as u64;
		}

	}

	pub fn read<R: Read + Seek>(&self, R: &mut R, S: &Sample, I: usize, Buf: &mut Vec<u8>) -> Result<()> {
		match self.annexb {
			None => self.read_raw(R, S, I, Buf),
			Some(Hevc) => {
				let mut Raw = Vec::new();
				self.read_raw(R, S, I, &mut Raw)?;
				Buf.clear();
				nal::annexb_to_length_prefixed(&Raw, Hevc, Buf);
				Ok(())
			}
		}
	}
}

fn read_full<R: Read>(R: &mut R, Buf: &mut [u8]) -> std::io::Result<usize> {

	let mut N = 0;
	while N < Buf.len() {
		match R.read(&mut Buf[N..]) {
			Ok(0) => break,
			Ok(K) => N += K,
			Err(E) if E.kind() == std::io::ErrorKind::Interrupted => {}
			Err(E) => return Err(E),
		}
	}
	Ok(N)

}

pub(crate) fn pid_of(Ts: &[u8]) -> u16 {
	(((Ts[1] & 0x1f) as u16) << 8) | Ts[2] as u16
}

fn payload(Ts: &[u8]) -> Option<&[u8]> {

	let Afc = (Ts[3] >> 4) & 3;
	if Afc & 1 == 0 {
		return None;
	}
	let mut O = 4usize;
	if Afc & 2 != 0 {
		O += 1 + Ts[4] as usize;
	}
	Ts.get(O..).filter(|P| !P.is_empty())

}

fn ts_time(B: &[u8]) -> i64 {
	(((B[0] >> 1) & 7) as i64) << 30 | (B[1] as i64) << 22 | ((B[2] >> 1) as i64) << 15 | (B[3] as i64) << 7 | (B[4] >> 1) as i64
}

pub(crate) fn pes_header(Pay: &[u8]) -> Option<(usize, Option<i64>, Option<i64>)> {

	if Pay.len() < 6 || Pay[..3] != [0, 0, 1] {
		return None;
	}
	if matches!(Pay[3], 0xBC | 0xBE | 0xBF | 0xF0 | 0xF1 | 0xF2 | 0xF8 | 0xFF) {
		return Some((6, None, None));
	}
	if Pay.len() < 9 {
		return None;
	}
	let Flags = Pay[7] >> 6;
	let Total = 9 + Pay[8] as usize;
	let (mut Pts, mut Dts) = (None, None);
	if Flags & 2 != 0 && Pay.len() >= 14 {
		Pts = Some(ts_time(&Pay[9..14]));
		Dts = if Flags == 3 && Pay.len() >= 19 { Some(ts_time(&Pay[14..19])) } else { Pts };
	}
	Some((Total, Pts, Dts))

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
	H264,
	Hevc,
	Mpeg2Video,
	Adts,
	Latm,
	Mpa,
	Ac3,
	Eac3,
	Lpcm,
	Other(&'static str),
}

pub(crate) struct PmtEntry {
	pub(crate) pid: u16,
	pub(crate) stype: u8,
	pub(crate) format: Format,
}

fn classify(Stype: u8, Descriptors: &[u8]) -> Format {
	match Stype {
		0x01 | 0x02 => Format::Mpeg2Video,
		0x1B => Format::H264,
		0x24 => Format::Hevc,
		0x0F => Format::Adts,
		0x11 => Format::Latm,
		0x03 | 0x04 => Format::Mpa,
		0x81 => Format::Ac3,
		0x84 | 0x87 | 0xA1 => Format::Eac3,
		0x80 => Format::Lpcm,
		0x82 | 0x85 | 0x86 | 0xA2 => Format::Other("DTS"),
		0x83 => Format::Other("TrueHD"),
		0xEA => Format::Other("VC-1"),
		0x90 => Format::Other("PGS subtitles"),
		0x06 => {
			let mut P = 0usize;
			while P + 2 <= Descriptors.len() {
				let Tag = Descriptors[P];
				let Len = Descriptors[P + 1] as usize;
				let Body = Descriptors.get(P + 2..P + 2 + Len).unwrap_or(&[]);
				match Tag {
					0x6A => return Format::Ac3,
					0x7A => return Format::Eac3,
					0x7B => return Format::Other("DTS"),
					0x56 => return Format::Other("teletext"),
					0x59 => return Format::Other("DVB subtitles"),
					0x05 if Body.starts_with(b"AC-3") => return Format::Ac3,
					0x05 if Body.starts_with(b"EAC3") => return Format::Eac3,
					_ => {}
				}
				P += 2 + Len;
			}
			Format::Other("private data")
		}
		_ => Format::Other("unknown stream type"),
	}
}

#[derive(Default)]
struct Section {
	buf: Vec<u8>,
}

impl Section {
	fn push(&mut self, Pusi: bool, Pay: &[u8]) -> Option<Vec<u8>> {

		if Pusi {
			let Ptr = *Pay.first()? as usize;
			self.buf.clear();
			self.buf.extend_from_slice(Pay.get(1 + Ptr..)?);
		} else if !self.buf.is_empty() {
			self.buf.extend_from_slice(Pay);
		} else {
			return None;
		}
		if self.buf.len() < 3 {
			return None;
		}
		let Len = 3 + (((self.buf[1] & 0xf) as usize) << 8 | self.buf[2] as usize);
		if self.buf.len() < Len {
			return None;
		}
		let S = self.buf[..Len].to_vec();
		self.buf.clear();
		Some(S)

	}
}

fn parse_pat(S: &[u8]) -> Vec<u16> {

	let mut Out = Vec::new();
	if S.len() < 12 || S[0] != 0 {
		return Out;
	}
	let mut P = 8;
	while P + 4 <= S.len() - 4 {
		let Program = u16::from_be_bytes([S[P], S[P + 1]]);
		let Pid = u16::from_be_bytes([S[P + 2] & 0x1f, S[P + 3]]);
		if Program != 0 {
			Out.push(Pid);
		}
		P += 4;
	}
	Out

}

fn parse_pmt(S: &[u8]) -> Vec<PmtEntry> {

	let mut Out = Vec::new();
	if S.len() < 16 || S[0] != 2 {
		return Out;
	}
	let Pil = (((S[10] & 0xf) as usize) << 8) | S[11] as usize;
	let mut P = 12 + Pil;
	let End = S.len() - 4;
	while P + 5 <= End {
		let Stype = S[P];
		let Pid = u16::from_be_bytes([S[P + 1] & 0x1f, S[P + 2]]);
		let Il = (((S[P + 3] & 0xf) as usize) << 8) | S[P + 4] as usize;
		let D = S.get(P + 5..(P + 5 + Il).min(End)).unwrap_or(&[]);
		Out.push(PmtEntry { pid: Pid, stype: Stype, format: classify(Stype, D) });
		P += 5 + Il;
	}
	Out

}

struct Frame {
	len: usize,
	strip: usize,
	samples: u32,
	rate: u32,
	channels: u16,
	info: u32,
}

enum Parse {
	Frame(Frame),
	More,
	Bad,
}

const ADTS_RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];

fn parse_adts(B: &[u8]) -> Parse {

	if B.len() < 7 {
		return if B.first().is_some_and(|&X| X != 0xFF) { Parse::Bad } else { Parse::More };
	}
	if B[0] != 0xFF || B[1] & 0xF6 != 0xF0 {
		return Parse::Bad;
	}
	let Sf = ((B[2] >> 2) & 0xf) as usize;
	if Sf >= 13 {
		return Parse::Bad;
	}
	let Len = (((B[3] & 3) as usize) << 11) | ((B[4] as usize) << 3) | (B[5] >> 5) as usize;
	let Strip = if B[1] & 1 == 1 { 7 } else { 9 };
	if Len < Strip {
		return Parse::Bad;
	}
	let Chan = ((B[2] & 1) << 2) | (B[3] >> 6);
	let Blocks = (B[6] & 3) as u32 + 1;
	let Aot = ((B[2] >> 6) & 3) + 1;
	Parse::Frame(Frame { len: Len, strip: Strip, samples: 1024 * Blocks, rate: ADTS_RATES[Sf], channels: if Chan == 7 { 8 } else { Chan as u16 }, info: (Aot as u32) << 16 | (Sf as u32) << 8 | Chan as u32 })

}

const AC3_WORDS_48: [u16; 19] = [64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 640, 768, 896, 1024, 1152, 1280];
const AC3_WORDS_44: [u16; 19] = [69, 87, 104, 121, 139, 174, 208, 243, 278, 348, 417, 487, 557, 696, 835, 975, 1114, 1253, 1393];
const AC3_WORDS_32: [u16; 19] = [96, 120, 144, 168, 192, 240, 288, 336, 384, 480, 576, 672, 768, 960, 1152, 1344, 1536, 1728, 1920];
const AC3_CHANNELS: [u16; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

fn parse_ac3(B: &[u8]) -> Parse {

	if B.len() < 8 {
		return if B.first().is_some_and(|&X| X != 0x0B) || B.get(1).is_some_and(|&X| X != 0x77) { Parse::Bad } else { Parse::More };
	}
	if B[0] != 0x0B || B[1] != 0x77 {
		return Parse::Bad;
	}
	let Bsid = B[5] >> 3;
	let Fscod = (B[4] >> 6) as usize;
	if Bsid > 10 {
		let Len = ((((B[2] & 7) as usize) << 8 | B[3] as usize) + 1) * 2;
		let (Rate, Blocks) = if Fscod == 3 {
			let R2 = (B[4] >> 4) & 3;
			if R2 == 3 {
				return Parse::Bad;
			}
			([24000, 22050, 16000][R2 as usize], 6)
		} else {
			([48000, 44100, 32000][Fscod], [1u32, 2, 3, 6][((B[4] >> 4) & 3) as usize])
		};
		let Acmod = ((B[4] >> 1) & 7) as usize;
		let Lfe = (B[4] & 1) as u16;
		return Parse::Frame(Frame { len: Len, strip: 0, samples: 256 * Blocks, rate: Rate, channels: AC3_CHANNELS[Acmod] + Lfe, info: 0 });
	}
	if Fscod == 3 {
		return Parse::Bad;
	}
	let Code = (B[4] & 0x3f) as usize;
	if Code >= 38 {
		return Parse::Bad;
	}
	let Words = match Fscod {
		0 => AC3_WORDS_48[Code / 2],
		1 => AC3_WORDS_44[Code / 2] + (Code & 1) as u16,
		_ => AC3_WORDS_32[Code / 2],
	} as usize;
	let mut R = BitReader::new(&B[6..]);
	let Acmod = R.bits(3).unwrap_or(0);
	if Acmod & 1 != 0 && Acmod != 1 {
		let _ = R.bits(2);
	}
	if Acmod & 4 != 0 {
		let _ = R.bits(2);
	}
	if Acmod == 2 {
		let _ = R.bits(2);
	}
	let Lfe = R.bits(1).unwrap_or(0);
	let Bsmod = B[5] & 7;
	let Dac3 = (Fscod as u32) << 22 | (Bsid as u32) << 17 | (Bsmod as u32) << 14 | Acmod << 11 | Lfe << 10 | ((Code / 2) as u32) << 5;
	Parse::Frame(Frame { len: Words * 2, strip: 0, samples: 1536, rate: [48000, 44100, 32000][Fscod], channels: AC3_CHANNELS[Acmod as usize] + Lfe as u16, info: Dac3 })

}

fn parse_mpa(B: &[u8]) -> Parse {

	if B.len() < 4 {
		return if B.first().is_some_and(|&X| X != 0xFF) { Parse::Bad } else { Parse::More };
	}
	if B[0] != 0xFF || B[1] & 0xE0 != 0xE0 {
		return Parse::Bad;
	}
	let Version = (B[1] >> 3) & 3;
	let Layer = (B[1] >> 1) & 3;
	let Br = (B[2] >> 4) as usize;
	let Sr = ((B[2] >> 2) & 3) as usize;
	if Version == 1 || Layer == 0 || Br == 0 || Br == 15 || Sr == 3 {
		return Parse::Bad;
	}
	const V1: [[u32; 14]; 3] = [
		[32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
		[32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
		[32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
	];
	const V2: [[u32; 14]; 2] = [[32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256], [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]];
	let L = 3 - Layer as usize;
	let Kbps = if Version == 3 { V1[L][Br - 1] } else { V2[(L > 0) as usize][Br - 1] };
	let Rate = [[11025, 12000, 8000], [0; 3], [22050, 24000, 16000], [44100, 48000, 32000]][Version as usize][Sr];
	let Pad = ((B[2] >> 1) & 1) as u32;
	let (Len, Samples) = match (L, Version) {
		(0, _) => ((12 * Kbps * 1000 / Rate + Pad) * 4, 384),
		(1, _) => (144 * Kbps * 1000 / Rate + Pad, 1152),
		(_, 3) => (144 * Kbps * 1000 / Rate + Pad, 1152),
		_ => (72 * Kbps * 1000 / Rate + Pad, 576),
	};
	Parse::Frame(Frame { len: Len as usize, strip: 0, samples: Samples, rate: Rate, channels: if B[3] >> 6 == 3 { 1 } else { 2 }, info: Layer as u32 })

}

#[derive(Default)]
pub(crate) struct Params {
	pub(crate) vps: Option<Vec<u8>>,
	pub(crate) sps: Option<Vec<u8>>,
	pub(crate) pps: Option<Vec<u8>>,
}

pub(crate) struct AuInfo {
	pub(crate) size: u32,
	pub(crate) key: bool,
}

pub(crate) fn scan_au(Au: &[u8], Hevc: bool, Params: &mut Params) -> AuInfo {

	let (mut Size, mut Key) = (0u32, false);
	for U in nal::annexb_units(Au) {
		if nal::annexb_dropped(U, Hevc) {
			continue;
		}
		Size += 4 + U.len() as u32;
		if Hevc {
			let T = (U[0] >> 1) & 0x3f;
			let Layer0 = U.len() > 1 && (U[0] & 1) == 0 && (U[1] >> 3) == 0;
			match T {
				16..=23 if Layer0 => Key = true,
				32 if Layer0 && Params.vps.is_none() => Params.vps = Some(U.to_vec()),
				33 if Layer0 && Params.sps.is_none() => Params.sps = Some(U.to_vec()),
				34 if Layer0 && Params.pps.is_none() => Params.pps = Some(U.to_vec()),
				_ => {}
			}
		} else {
			match U[0] & 0x1f {
				5 => Key = true,
				6 => Key |= sei_has_recovery_point(&U[1..]),
				7 if Params.sps.is_none() => Params.sps = Some(U.to_vec()),
				8 if Params.pps.is_none() => Params.pps = Some(U.to_vec()),
				_ => {}
			}
		}
	}
	AuInfo { size: Size, key: Key }

}

fn sei_has_recovery_point(mut B: &[u8]) -> bool {

	while B.len() > 2 {
		let mut T = 0usize;
		while B.first() == Some(&0xFF) {
			T += 255;
			B = &B[1..];
		}
		let Some((&X, Rest)) = B.split_first() else { return false };
		T += X as usize;
		B = Rest;
		let mut N = 0usize;
		while B.first() == Some(&0xFF) {
			N += 255;
			B = &B[1..];
		}
		let Some((&X, Rest)) = B.split_first() else { return false };
		N += X as usize;
		B = Rest;
		if T == 6 {
			return true;
		}
		if N > B.len() {
			return false;
		}
		B = &B[N..];
	}
	false

}

pub(crate) fn avcc_from(P: &Params) -> Option<(Vec<u8>, u32, u32)> {

	let (Sps, Pps) = (P.sps.as_ref()?, P.pps.as_ref()?);
	if Sps.len() < 4 {
		return None;
	}
	let Rbsp = nal::unescape(&Sps[1..]);
	let S = h264::sps(&mut BitReader::new(&Rbsp)).ok()?;
	let (W, h) = S.display_size();
	let mut C = vec![1, Sps[1], Sps[2], Sps[3], 0xFF, 0xE1];
	C.extend_from_slice(&(Sps.len() as u16).to_be_bytes());
	C.extend_from_slice(Sps);
	C.push(1);
	C.extend_from_slice(&(Pps.len() as u16).to_be_bytes());
	C.extend_from_slice(Pps);
	Some((C, W, h))

}

pub(crate) fn hvcc_from(P: &Params) -> Option<(Vec<u8>, u32, u32)> {

	let (Sps, Pps) = (P.sps.as_ref()?, P.pps.as_ref()?);
	let Rbsp = nal::unescape(Sps);
	let mut B = BitReader::new(&Rbsp);
	hevc::nal_header(&mut B).ok()?;
	let S = hevc::sps(&mut B).ok()?;
	let (W, h) = S.display_size();
	let Ptl = Rbsp.get(3..15)?;
	let mut C = vec![1];
	C.extend_from_slice(&Ptl[..11]);
	C.push(Ptl[11]);
	C.extend_from_slice(&[0xF0, 0, 0xFC, 0xFC | S.chroma_format_idc, 0xF8 | (S.bit_depth_luma - 8), 0xF8 | (S.bit_depth_chroma - 8), 0, 0, 0x03]);
	let Arrays: Vec<(u8, &Vec<u8>)> = [(32u8, P.vps.as_ref()), (33, Some(Sps)), (34, Some(Pps))].into_iter().filter_map(|(T, U)| U.map(|U| (T, U))).collect();
	C.push(Arrays.len() as u8);
	for (T, U) in Arrays {
		C.push(0x80 | T);
		C.extend_from_slice(&1u16.to_be_bytes());
		C.extend_from_slice(&(U.len() as u16).to_be_bytes());
		C.extend_from_slice(U);
	}
	Some((C, W, h))

}

#[derive(Default)]
struct FrameBuf {
	buf: Vec<u8>,
	pos: usize,
	base: u64,
	chunks: Vec<(u64, u64)>,
	marks: VecDeque<(u64, i64)>,
}

impl FrameBuf {
	fn total(&self) -> u64 {
		self.base + self.buf.len() as u64
	}

	fn push(&mut self, Body: &[u8], Slot: u64) {
		if !Body.is_empty() {
			self.chunks.push((self.total(), Slot));
			self.buf.extend_from_slice(Body);
		}
	}

	fn locate(&self, At: u64) -> (u64, u64) {

		let K = self.chunks.partition_point(|C| C.0 <= At).saturating_sub(1);
		let C = self.chunks[K];
		(C.1, At - C.0)

	}

	fn compact(&mut self) {

		if self.pos < (1 << 16) {
			return;
		}
		let At = self.base + self.pos as u64;
		let K = self.chunks.partition_point(|C| C.0 <= At).saturating_sub(1);
		self.chunks.drain(..K);
		self.buf.drain(..self.pos);
		self.base = At;
		self.pos = 0;

	}
}

pub(crate) struct Es {
	pid: u16,
	stype: u8,
	format: Format,
	open: bool,
	cur_off: u64,
	cur_pts: Option<i64>,
	cur_dts: Option<i64>,
	cur: Vec<u8>,
	hdr_skip: usize,
	fb: FrameBuf,
	last_time: Option<i64>,
	samples: Vec<Sample>,
	skip: Vec<u32>,
	raw: Vec<u32>,
	params: Params,
	first_frame: Option<Frame>,
	next_pts: Option<i64>,
	lpcm: Option<(u32, u16, u16)>,
	mpeg2_size: (u32, u32),
	lost: bool,
}

impl Es {
	pub(crate) fn new(E: &PmtEntry) -> Self {
		Self {
			pid: E.pid,
			stype: E.stype,
			format: E.format,
			open: false,
			cur_off: 0,
			cur_pts: None,
			cur_dts: None,
			cur: Vec::new(),
			hdr_skip: 0,
			fb: FrameBuf::default(),
			last_time: None,
			samples: Vec::new(),
			skip: Vec::new(),
			raw: Vec::new(),
			params: Params::default(),
			first_frame: None,
			next_pts: None,
			lpcm: None,
			mpeg2_size: (0, 0),
			lost: false,
		}
	}

	fn is_unit_based(&self) -> bool {
		matches!(self.format, Format::H264 | Format::Hevc | Format::Mpeg2Video | Format::Lpcm)
	}

	fn is_frame_based(&self) -> bool {
		matches!(self.format, Format::Adts | Format::Mpa | Format::Ac3 | Format::Eac3)
	}

	fn unwrap(&mut self, V: i64) -> i64 {

		let mut V = V;
		if let Some(L) = self.last_time {
			while V + (WRAP >> 1) < L {
				V += WRAP;
			}
			while V > L + (WRAP >> 1) {
				V -= WRAP;
			}
		}
		self.last_time = Some(V);
		V

	}

	fn packet(&mut self, Slot: u64, Pusi: bool, Pay: &[u8]) {

		if self.samples.len() >= 50_000_000usize || !(self.is_unit_based() || self.is_frame_based()) {
			return;
		}
		let mut Body = Pay;
		if Pusi {
			let Some((Hlen, Pts, Dts)) = pes_header(Pay) else { return };
			self.start_pes(Slot, Pts, Dts);
			Body = Pay.get(Hlen..).unwrap_or(&[]);
			self.hdr_skip = Hlen.saturating_sub(Pay.len());
		} else {
			if !self.open {
				return;
			}
			let K = self.hdr_skip.min(Body.len());
			Body = &Body[K..];
			self.hdr_skip -= K;
		}
		self.feed(Slot, Body);

	}

	pub(crate) fn pes(&mut self, Slot: u64, Pts: Option<i64>, Dts: Option<i64>, Body: &[u8]) {

		if self.samples.len() >= 50_000_000usize || !(self.is_unit_based() || self.is_frame_based()) {
			return;
		}
		self.start_pes(Slot, Pts, Dts);
		self.hdr_skip = 0;
		self.feed(Slot, Body);

	}

	fn start_pes(&mut self, Slot: u64, Pts: Option<i64>, Dts: Option<i64>) {

		self.finish_unit();
		let (PtsRaw, DtsRaw) = (Pts, Dts);
		let Pts = PtsRaw.map(|T| self.unwrap(T));
		let Dts = match (DtsRaw, PtsRaw, Pts) {
			(Some(D), Some(Pr), Some(P)) => Some(P + wrap_signed(D - Pr)),
			_ => None,
		};
		if self.is_unit_based() {
			self.open = true;
			self.cur_off = Slot;
			self.cur_pts = Pts;
			self.cur_dts = Dts;
			self.cur.clear();
		} else {
			if let Some(P) = Pts {
				let At = self.fb.total();
				self.fb.marks.push_back((At, P));
			}
			self.open = true;
		}

	}

	fn feed(&mut self, Slot: u64, Body: &[u8]) {
		if self.is_unit_based() {
			self.cur.extend_from_slice(Body);
		} else {
			self.fb.push(Body, Slot);
			self.frames();
		}
	}

	pub(crate) fn finish_unit(&mut self) {

		if !self.is_unit_based() || !self.open {
			return;
		}
		self.open = false;
		if self.cur.is_empty() || self.samples.len() >= 50_000_000usize {
			return;
		}
		let Pts = self.cur_pts.or(self.cur_dts).or(self.last_time).unwrap_or(0);
		let Dts = self.cur_dts.unwrap_or(Pts);
		let (Skip, Size, Key, PtsOut) = match self.format {
			Format::H264 | Format::Hevc => {
				let Info = scan_au(&self.cur, self.format == Format::Hevc, &mut self.params);
				(0u32, Info.size, Info.key, Pts)
			}
			Format::Mpeg2Video => {
				let mut Key = false;
				let C = &self.cur;
				let mut I = 0;
				while I + 6 < C.len() {
					if C[I] == 0 && C[I + 1] == 0 && C[I + 2] == 1 {
						if C[I + 3] == 0 {
							Key = (C[I + 5] >> 3) & 7 == 1;
							break;
						}
						if C[I + 3] == 0xB3 && self.mpeg2_size.0 == 0 {
							self.mpeg2_size = (((C[I + 4] as u32) << 4) | (C[I + 5] >> 4) as u32, (((C[I + 5] & 0xf) as u32) << 8) | C[I + 6] as u32);
						}
					}
					I += 1;
				}
				(0, self.cur.len() as u32, Key, Pts)
			}
			Format::Lpcm => {
				if self.cur.len() < 4 {
					return;
				}
				if self.lpcm.is_none() {
					let h = &self.cur;
					let Rate = match h[2] & 0xf {
						1 => 48000,
						4 => 96000,
						5 => 192000,
						_ => 0,
					};
					let Ch = [0u16, 1, 0, 2, 3, 3, 4, 4, 5, 6, 7, 8][((h[2] >> 4) as usize).min(11)];
					let Bits = match h[3] >> 6 {
						1 => 16,
						2 => 24,
						3 => 24,
						_ => 0,
					};
					if Rate == 0 || Ch == 0 || Bits == 0 {
						self.lost = true;
						return;
					}
					self.lpcm = Some((Rate, Ch, Bits));
				}
				let Rate = self.lpcm.map_or(48000, |L| L.0) as i64;
				let N = self.cur.len() as u32 - 4;
				(4, N, true, (Pts * Rate + 45000).div_euclid(90000))
			}
			_ => return,
		};
		let DtsOut = if self.format == Format::Lpcm { PtsOut } else { Dts };
		self.samples.push(Sample { offset: self.cur_off, size: Size, dts: DtsOut, pts: PtsOut, key: Key });
		self.skip.push(Skip);
		self.raw.push(self.cur.len() as u32 - Skip);
		self.cur.clear();

	}

	fn frames(&mut self) {

		loop {
			let B = &self.fb.buf[self.fb.pos..];
			if B.is_empty() {
				break;
			}
			let Parsed = match self.format {
				Format::Adts => parse_adts(B),
				Format::Ac3 | Format::Eac3 => parse_ac3(B),
				_ => parse_mpa(B),
			};
			match Parsed {
				Parse::More => break,
				Parse::Bad => {
					let Want = if matches!(self.format, Format::Ac3 | Format::Eac3) { 0x0B } else { 0xFF };
					let Skip = B[1..].iter().position(|&X| X == Want).map_or(B.len(), |P| P + 1);
					self.fb.pos += Skip;
				}
				Parse::Frame(F) => {
					if B.len() < F.len {
						break;
					}
					let At = self.fb.base + self.fb.pos as u64;
					let (Slot, InPacket) = self.fb.locate(At);
					let mut Anchor = None;
					while self.fb.marks.front().is_some_and(|M| M.0 <= At) {
						Anchor = self.fb.marks.pop_front().map(|M| M.1);
					}
					if let Some(P) = Anchor {
						let P = (P * F.rate as i64 + 45000).div_euclid(90000);
						match self.next_pts {
							Some(N) if (P - N).abs() <= F.samples as i64 / 2 => {}
							_ => self.next_pts = Some(P),
						}
					}
					if self.first_frame.is_none() {
						self.first_frame = Some(Frame { len: F.len, strip: F.strip, samples: F.samples, rate: F.rate, channels: F.channels, info: F.info });
					}
					if let Some(Pts) = self.next_pts {
						if self.samples.len() < 50_000_000usize {
							self.samples.push(Sample { offset: Slot, size: (F.len - F.strip) as u32, dts: Pts, pts: Pts, key: true });
							self.skip.push((InPacket + F.strip as u64) as u32);
							self.raw.push((F.len - F.strip) as u32);
						}
						self.next_pts = Some(Pts + F.samples as i64);
					}
					self.fb.pos += F.len;
				}
			}
		}
		self.fb.compact();

	}
}

fn wrap_signed(mut X: i64) -> i64 {

	while X < -(WRAP >> 1) {
		X += WRAP;
	}
	while X > WRAP >> 1 {
		X -= WRAP;
	}
	X

}

pub fn read<R: Read + Seek>(R: &mut R) -> Result<Movie> {

	R.seek(SeekFrom::Start(0))?;
	let mut Head = [0u8; 1024];
	let N = read_full(R, &mut Head)?;
	let Packet = detect(&Head[..N]).ok_or(Error::Invalid("not a transport stream"))?;
	R.seek(SeekFrom::Start(0))?;

	let mut Pat = Section::default();
	let mut PmtPids: Vec<u16> = Vec::new();
	let mut PmtSecs: HashMap<u16, Section> = HashMap::new();
	let mut Chosen: Option<u16> = None;
	let mut Es: Vec<Es> = Vec::new();
	let mut ByPid: HashMap<u16, usize> = HashMap::new();

	let mut Block = vec![0u8; Packet * 16384usize];
	let mut Offset = 0u64;
	'file: loop {
		let N = read_full(R, &mut Block)?;
		let Whole = N / Packet * Packet;
		for (K, P) in Block[..Whole].chunks_exact(Packet).enumerate() {
			let Ts = &P[Packet - 188..];
			if Ts[0] != 0x47u8 {
				log::warn!("transport stream: sync lost at byte {}, the rest is ignored", Offset + (K * Packet) as u64);
				break 'file;
			}
			let Pid = pid_of(Ts);
			if Pid == 0x1FFF {
				continue;
			}
			let Pusi = Ts[1] & 0x40 != 0;
			let Some(Pay) = payload(Ts) else { continue };
			if let Some(&I) = ByPid.get(&Pid) {
				Es[I].packet(Offset + (K * Packet) as u64, Pusi, Pay);
			} else if Pid == 0 {
				if let Some(S) = Pat.push(Pusi, Pay) {
					for Pm in parse_pat(&S) {
						if !PmtPids.contains(&Pm) {
							PmtPids.push(Pm);
						}
					}
				}
			} else if Chosen.is_none() && PmtPids.contains(&Pid) {
				if let Some(S) = PmtSecs.entry(Pid).or_default().push(Pusi, Pay) {
					let Entries = parse_pmt(&S);
					if Entries.iter().any(|E| matches!(E.format, Format::H264 | Format::Hevc | Format::Mpeg2Video | Format::Adts | Format::Ac3 | Format::Mpa | Format::Lpcm | Format::Eac3)) {
						Chosen = Some(Pid);
						for E in &Entries {
							if !ByPid.contains_key(&E.pid) {
								ByPid.insert(E.pid, Es.len());
								Es.push(Es::new(E));
							}
						}
					}
				}
			}
		}
		Offset += Whole as u64;
		if N < Block.len() {
			break;
		}
	}
	for E in &mut Es {
		E.finish_unit();
	}
	if Es.is_empty() {
		return Err(Error::Invalid("transport stream without a program"));
	}

	let Tracks = build_tracks(Es, Packet);
	Ok(finish_movie(Tracks))

}

pub(crate) fn build_tracks(Es: Vec<Es>, Packet: usize) -> Vec<Track> {

	let mut Tracks = Vec::new();
	let mut SeenVideo = false;
	let mut SeenAudio = false;
	for E in Es {
		let LayoutFor = |Annexb: Option<bool>, E: &Es| Arc::new(Layout { packet: Packet, pid: E.pid, annexb: Annexb, skip: E.skip.clone(), raw: E.raw.clone() });
		let mut T = Track {
			id: E.pid as u32,
			kind: Kind::Other,
			fourcc: *b"    ",
			codec: Codec::Other,
			timescale: 90000,
			width: 0,
			height: 0,
			rotation: 0,
			channels: 0,
			sample_rate: 0,
			samples: Vec::new(),
			colour: None,
			default: true,
			codec_delay_ns: 0,
			discard_padding_ns: 0,
			par: None,
			storage: Storage::Plain,
			meta: Default::default(),
		};
		match E.format {
			Format::H264 | Format::Hevc => {
				let Hevc = E.format == Format::Hevc;
				T.kind = Kind::Video;
				T.fourcc = if Hevc { *b"hvc1" } else { *b"avc1" };
				if let Some((C, W, h)) = if Hevc { hvcc_from(&E.params) } else { avcc_from(&E.params) } {
					T.codec = if Hevc { Codec::Hevc { config: C } } else { Codec::H264 { config: C } };
					T.width = W;
					T.height = h;
				} else {
					log::warn!("transport stream: no usable parameter sets on PID {}", E.pid);
				}
				T.samples = E.samples.clone();
				T.storage = Storage::Ts(LayoutFor(Some(Hevc), &E));
			}
			Format::Mpeg2Video => {
				T.kind = Kind::Video;
				T.fourcc = *b"mpg2";
				(T.width, T.height) = E.mpeg2_size;
				T.samples = E.samples.clone();
				T.storage = Storage::Ts(LayoutFor(None, &E));
			}
			Format::Lpcm => {
				if let Some((Rate, Ch, Bits)) = E.lpcm {
					T.kind = Kind::Audio;
					T.fourcc = *b"lpcm";
					T.codec = Codec::Pcm { bits: Bits, float: false, big_endian: true };
					T.timescale = Rate;
					T.sample_rate = Rate;
					T.channels = Ch;
					T.samples = E.samples.clone();
					T.storage = Storage::Ts(LayoutFor(None, &E));
				} else {
					T.kind = Kind::Audio;
				}
			}
			Format::Adts | Format::Ac3 | Format::Eac3 | Format::Mpa => {
				T.kind = Kind::Audio;
				if let Some(F) = &E.first_frame {
					T.timescale = F.rate;
					T.sample_rate = F.rate;
					T.channels = F.channels;
					(T.fourcc, T.codec) = match E.format {
						Format::Adts => {
							let (Aot, Sf, Ch) = (F.info >> 16, (F.info >> 8) & 0xf, F.info & 0xf);
							let Asc = ((Aot << 11) | (Sf << 7) | (Ch << 3)) as u16;
							(*b"mp4a", Codec::Aac { config: Asc.to_be_bytes().to_vec() })
						}
						Format::Ac3 => (*b"ac-3", Codec::Ac3 { config: F.info.to_be_bytes()[1..].to_vec() }),
						Format::Eac3 => (*b"ec-3", Codec::Eac3 { config: Vec::new() }),
						_ if F.info == 1 => (*b".mp3", Codec::Mp3),
						_ => (*b"mp2 ", Codec::Other),
					};
					T.samples = E.samples.clone();
					T.storage = Storage::Ts(LayoutFor(None, &E));
				}
			}
			Format::Latm => {
				T.kind = Kind::Audio;
				T.fourcc = *b"latm";
			}
			Format::Other(Name) => {
				T.kind = if matches!(Name, "DTS" | "TrueHD") { Kind::Audio } else { Kind::Other };
				log::debug!("transport stream: PID {} ({}) is listed, not read", E.pid, Name);
			}
		}
		let FirstOfKind = match T.kind {
			Kind::Video => !std::mem::replace(&mut SeenVideo, true),
			Kind::Audio => !std::mem::replace(&mut SeenAudio, true),
			Kind::Other => true,
		};
		T.default = FirstOfKind;
		let _ = E.stype;
		Tracks.push(T);
	}
	Tracks

}

pub(crate) fn finish_movie(mut Tracks: Vec<Track>) -> Movie {

	let To90 = |T: &Track, V: i64| (V as i128 * 90000 / T.timescale.max(1) as i128) as i64;
	let Base = Tracks.iter().filter_map(|T| T.samples.iter().map(|S| To90(T, S.pts)).min()).min().unwrap_or(0);
	let mut Dur = 0i64;
	for T in &mut Tracks {
		let B = (Base as i128 * T.timescale as i128 / 90000) as i64;
		for S in &mut T.samples {
			S.pts -= B;
			S.dts -= B;
		}
		if let Some(L) = T.samples.iter().map(|S| S.pts).max() {
			Dur = Dur.max(To90(T, L));
		}
	}
	for T in &Tracks {
		if T.samples.len() > 1 {
			let Step = if T.kind == Kind::Video {
				let mut P: Vec<i64> = T.samples.iter().map(|S| S.pts).collect();
				P.sort_unstable();
				P.windows(2).map(|W| W[1] - W[0]).filter(|&D| D > 0).min().unwrap_or(0)
			} else {
				T.samples[1].pts - T.samples[0].pts
			};
			let End = T.samples.iter().map(|S| S.pts).max().unwrap_or(0) + Step;
			Dur = Dur.max(To90(T, End));
		}
	}
	Movie { timescale: 90000, duration: Dur.max(0) as u64, tracks: Tracks }

}

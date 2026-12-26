use crate::dnxtables::*;
use crate::prores::{idct, Picture};
use crate::{Error, Result};

const ZIGZAG_AT: [[u8; 8]; 8] = [
	[0, 1, 5, 6, 14, 15, 27, 28],
	[2, 4, 7, 13, 16, 26, 29, 42],
	[3, 8, 12, 17, 25, 30, 41, 43],
	[9, 11, 18, 24, 31, 40, 44, 53],
	[10, 19, 23, 32, 39, 45, 52, 54],
	[20, 22, 33, 38, 46, 51, 55, 60],
	[21, 34, 37, 47, 50, 56, 59, 61],
	[35, 36, 48, 49, 57, 58, 62, 63],
];

const SCAN: [u8; 64] = {
	let mut s = [0u8; 64];
	let mut v = 0;
	while v < 8 {
		let mut u = 0;
		while u < 8 {
			s[ZIGZAG_AT[v][u] as usize] = (v * 8 + u) as u8;
			u += 1;
		}
		v += 1;
	}
	s
};

pub fn is_dnx_fourcc(F: &[u8; 4]) -> bool {
	matches!(F, b"AVdn" | b"AVdh")
}

struct Cid {
	set: usize,
	weights_luma: &'static [u8; 64],
	weights_chroma: &'static [u8; 64],
	p: i64,
}

fn cid_params(Cid: u32) -> Option<Cid> {

	let (Set, Wl, Wc) = match Cid {
		1235 => (0, &W1_L, &W1_C),
		1237 => (1, &W2_L, &W2_C),
		1238 => (2, &W3_L, &W3_C),
		1241 => (0, &W4_L, &W4_C),
		1242 => (1, &W5_L, &W5_C),
		1243 => (2, &W6_L, &W6_C),
		1244 => (1, &W7_L, &W7_C),
		1250 => (3, &W8_L, &W8_C),
		1251 => (4, &W9_L, &W9_C),
		1252 => (5, &W10_L, &W10_C),
		1253 => (1, &W2_L, &W2_C),
		1256 => (0, &W11_L, &W11_C),
		1258 => (5, &W10_L, &W10_C),
		1259 => (1, &W2_L, &W2_C),
		1270 => (0, &W11_L, &W11_C),
		1271 => (0, &W4_L, &W4_C),
		1272 => (2, &W3_L, &W3_C),
		1273 => (1, &W2_L, &W2_C),
		1274 => (1, &W2_L, &W2_C),
		_ => return None,
	};
	let P = if matches!(Cid, 1235 | 1241 | 1250) { 8 } else { 32 };
	Some(Cid { set: Set, weights_luma: Wl, weights_chroma: Wc, p: P })

}

#[derive(Debug, Clone)]
pub struct Header {
	pub cid: u32,
	pub width: u32,
	pub height: u32,
	pub bits: u8,
	pub chroma_444: bool,
	pub rgb_format: bool,
	pub interlaced: bool,
	pub mb_rows: usize,
	pub colour_primaries: u8,
	pub transfer: u8,
	pub matrix: u8,
	pub header_size: usize,
}

fn be16(B: &[u8], I: usize) -> usize {
	u16::from_be_bytes([B[I], B[I + 1]]) as usize
}
fn be32(B: &[u8], I: usize) -> usize {
	u32::from_be_bytes([B[I], B[I + 1], B[I + 2], B[I + 3]]) as usize
}

pub fn parse_header(Unit: &[u8]) -> Result<Header> {

	if Unit.len() < 0x280 {
		return Err(Error::Invalid("DNx header cut short"));
	}
	if Unit[0] != 0 || Unit[1] != 0 || !(1..=3).contains(&Unit[4]) {
		return Err(Error::Invalid("not a DNxHD / DNxHR frame"));
	}
	let Hvn = Unit[4];
	let HeaderSize = if Hvn == 3 { be32(Unit, 0) } else { 0x280 };
	if HeaderSize < 0x280 || HeaderSize > Unit.len() {
		return Err(Error::Invalid("DNx header size"));
	}
	let Alpf = be16(Unit, 0x18);
	let Spl = be16(Unit, 0x1A);
	let Bits = match Unit[0x21] >> 5 {
		1 => 8,
		2 => 10,
		3 => 12,
		_ => return Err(Error::Invalid("DNx sample depth")),
	};
	let SstInterlaced = Unit[0x22] & 4 != 0;
	let Cid = be32(Unit, 0x28) as u32;
	let Ccb = Unit[0x2C];
	let Ssc = (Ccb >> 5) & 3;
	let Clf = Ccb & 1;
	let Clv = (Ccb >> 1) & 3;
	let Ns = be16(Unit, 0x16C);
	if Alpf == 0 || Spl == 0 || Alpf > 16384 || Spl > 16384 || Ns == 0 {
		return Err(Error::Invalid("DNx picture size"));
	}
	let Chroma444 = match Ssc {
		0 => false,
		2 => true,
		_ => return Err(Error::Unsupported("DNx 4:2:0")),
	};
	if Cid == 1260 || cid_params(Cid).is_none() {
		return Err(Error::Unsupported("DNx compression ID"));
	}
	if HeaderSize < 0x170 + 4 * Ns {
		return Err(Error::Invalid("DNx scan index table"));
	}
	let Height = if SstInterlaced && Alpf.div_ceil(16) == Ns { Alpf * 2 } else { Alpf };
	let (Primaries, Transfer, Matrix) = match Clv {
		0 => (1, 1, 1),
		1 | 2 => (9, 14, 9),
		_ => (2, 2, 2),
	};
	Ok(Header { cid: Cid, width: Spl as u32, height: Height as u32, bits: Bits, chroma_444: Chroma444, rgb_format: Clf != 0, interlaced: SstInterlaced, mb_rows: Ns, colour_primaries: Primaries, transfer: Transfer, matrix: Matrix, header_size: HeaderSize })

}

struct Bits<'a> {
	d: &'a [u8],
	pos: usize,
}

impl<'a> Bits<'a> {
	#[inline(always)]
	fn window(&self) -> u64 {

		let Byte = self.pos >> 3;
		let V = if Byte + 8 <= self.d.len() {
			u64::from_be_bytes(self.d[Byte..Byte + 8].try_into().unwrap())
		} else {
			let mut t = [0u8; 8];
			if Byte < self.d.len() {
				let N = self.d.len() - Byte;
				t[..N].copy_from_slice(&self.d[Byte..]);
			}
			u64::from_be_bytes(t)
		};
		V << (self.pos & 7)

	}

	#[inline(always)]
	fn get(&mut self, N: u32) -> u32 {

		if N == 0 {
			return 0;
		}
		let V = (self.window() >> (64 - N)) as u32;
		self.pos += N as usize;
		V

	}

	#[inline(always)]
	fn overrun(&self) -> bool {
		self.pos > self.d.len() * 8
	}
}

struct Lut {
	bits: u32,
	t: Vec<u16>,
}

impl Lut {
	fn new(Codes: impl Iterator<Item = (u16, u8, u16)>) -> Lut {

		let Codes: Vec<_> = Codes.collect();
		let Bits = Codes.iter().map(|C| C.1 as u32).max().unwrap_or(1);
		let mut t = vec![0u16; 1 << Bits];
		for (Code, Len, Val) in Codes {
			let Lo = (Code as usize) << (Bits - Len as u32);
			let N = 1usize << (Bits - Len as u32);
			for E in &mut t[Lo..Lo + N] {
				*E = Len as u16 | (Val << 5);
			}
		}
		Lut { bits: Bits, t }

	}

	#[inline(always)]
	fn read(&self, Br: &mut Bits) -> Result<u16> {

		let Idx = (Br.window() >> (64 - self.bits)) as usize;
		let E = self.t[Idx];
		if E == 0 {
			return Err(Error::Invalid("DNx invalid codeword"));
		}
		Br.pos += (E & 31) as usize;
		Ok(E >> 5)

	}
}

struct Tables {
	ac: Lut,
	run: Lut,
	dc: Lut,
}

fn tables(Set: usize) -> &'static Tables {

	use std::sync::OnceLock;
	static T: [OnceLock<Tables>; 6] = [const { OnceLock::new() }; 6];
	T[Set].get_or_init(|| {
		let (Ac, Run, Dc): (&[AcCode; 257], &[(u16, u8, u8); 62], &[(u16, u8, u8)]) = match Set {
			0 => (&AC_A, &RUN_A, &DC_A),
			1 => (&AC_B, &RUN_B, &DC_B),
			2 => (&AC_C, &RUN_C, &DC_C),
			3 => (&AC_D, &RUN_D, &DC_D),
			4 => (&AC_E, &RUN_E, &DC_E),
			_ => (&AC_F, &RUN_F, &DC_F),
		};
		Tables {
			ac: Lut::new(Ac.iter().map(|&(C, L, A, F)| (C, L, A as u16 | ((F as u16) << 7)))),
			run: Lut::new(Run.iter().map(|&(C, L, V)| (C, L, V as u16))),
			dc: Lut::new(Dc.iter().map(|&(C, L, V)| (C, L, V as u16))),
		}
	})

}

#[derive(Clone, Copy)]
struct PlanePtr {
	p: *mut u16,
	stride: usize,
}
unsafe impl Send for PlanePtr {}
unsafe impl Sync for PlanePtr {}

struct Ctx<'a> {
	frame: &'a [u8],
	hdr: &'a Header,
	cid: &'a Cid,
	tables: &'static Tables,
	planes: [PlanePtr; 3],
	mb_w: usize,
}

#[derive(Clone, Copy)]
struct Job {
	at: usize,
	end: usize,
	mb_y: usize,
	parity: usize,
}

#[inline(always)]
fn read_block(Br: &mut Bits, t: &Tables, DcPred: &mut i32, Weights: &[u8; 64], Qsf: i64, P: i64, Bits: u8, Blk: &mut [i32; 64]) -> Result<()> {

	*Blk = [0; 64];
	let N = t.dc.read(Br)? as u32;
	let Delta = if N == 0 {
		0
	} else {
		let V = Br.get(N) as i32;
		if V >= 1 << (N - 1) { V } else { V + 1 - (1 << N) }
	};
	*DcPred = DcPred.wrapping_add(Delta);
	Blk[0] = *DcPred;
	let IndexBits = if Bits == 8 { 4 } else { 6 };
	let mut R = 1usize;
	loop {
		let E = t.ac.read(Br)?;
		if E & 0x200 != 0 {
			break;
		}
		let mut A = (E & 0x7F) as i64;
		let Neg = Br.get(1) != 0;
		if E & 0x100 != 0 {
			A += (Br.get(IndexBits) as i64) * 64;
		}
		if E & 0x80 != 0 {
			R += t.run.read(Br)? as usize;
		}
		if R >= 64 {
			return Err(Error::Invalid("DNx coefficient position past the block"));
		}
		let Pos = SCAN[R] as usize;
		let W = Weights[Pos] as i64;
		let Wq = W * Qsf;
		let Mag = ((4 * A + 3) * Wq + 2 * P) / (4 * P);
		Blk[Pos] = if Neg { -Mag as i32 } else { Mag as i32 };
		R += 1;
		if Br.overrun() {
			return Err(Error::Invalid("DNx row cut short"));
		}
	}
	Ok(())

}

fn decode_row(C: &Ctx, J: &Job) -> Result<()> {

	let Data = C.frame.get(J.at..J.end).ok_or(Error::Invalid("DNx row outside the frame"))?;
	let mut Br = Bits { d: Data, pos: 0 };
	let Bits = C.hdr.bits;
	let Mid = 1i32 << (Bits - 1);
	let Max = (1i32 << Bits) - 1;
	let IdctBits = if Bits == 12 { 14 } else { 12 };
	let C444 = C.hdr.chroma_444;
	let Nblocks = if C444 { 12 } else { 8 };
	let mut Dc = [0i32; 3];
	let mut Blk = [0i32; 64];
	for Mb in 0..C.mb_w {
		let h = Br.get(12) as i64;
		let Qsf = h >> 1;
		if C444 && C.hdr.rgb_format && h & 1 == 0 {
			return Err(Error::Unsupported("DNx RGB macroblocks"));
		}
		for K in 0..Nblocks {
			let (Comp, Dx, Dy) = if C444 {
				let Kk = K % 6;
				(Kk / 2, (Kk & 1) * 8, (K / 6) * 8)
			} else {
				match K {
					0 => (0, 0, 0),
					1 => (0, 8, 0),
					2 => (1, 0, 0),
					3 => (2, 0, 0),
					4 => (0, 0, 8),
					5 => (0, 8, 8),
					6 => (1, 0, 8),
					_ => (2, 0, 8),
				}
			};
			let Weights = if Comp == 0 || C444 { C.cid.weights_luma } else { C.cid.weights_chroma };
			read_block(&mut Br, C.tables, &mut Dc[Comp], Weights, Qsf, C.cid.p, Bits, &mut Blk)?;
			idct(&mut Blk, IdctBits);
			let MbwPx = if Comp == 0 || C444 { 16 } else { 8 };
			let X0 = Mb * MbwPx + Dx;
			let Y0 = J.mb_y * 16 + Dy;
			let Pp = C.planes[Comp];
			for R in 0..8 {
				let Y = Y0 + R;
				let Row = if C.hdr.interlaced { 2 * Y + J.parity } else { Y };
				unsafe {
					let Dst = Pp.p.add(Row * Pp.stride + X0);
					for X in 0..8 {
						*Dst.add(X) = (Blk[R * 8 + X] + Mid).clamp(0, Max) as u16;
					}
				}
			}
		}
		if Br.overrun() {
			return Err(Error::Invalid("DNx row cut short"));
		}
	}
	Ok(())

}

pub struct DnxDecoder {
	pool: Option<rayon::ThreadPool>,
	threads: usize,
}

impl DnxDecoder {
	pub fn new(Threads: usize) -> Self {

		let Threads = if Threads == 0 { std::thread::available_parallelism().map_or(4, |N| N.get()) } else { Threads };
		let Pool = if Threads > 1 { rayon::ThreadPoolBuilder::new().num_threads(Threads).thread_name(|I| format!("dnx-{I}")).build().ok() } else { None };
		DnxDecoder { pool: Pool, threads: Threads }

	}

	pub fn threads(&self) -> usize {
		if self.pool.is_some() { self.threads } else { 1 }
	}

	pub fn decode(&self, Frame: &[u8], Out: &mut Picture) -> Result<Header> {

		let Hdr = parse_header(Frame)?;
		let Cid = cid_params(Hdr.cid).ok_or(Error::Unsupported("DNx compression ID"))?;
		let MbW = (Hdr.width as usize).div_ceil(16);
		let Fields = if Hdr.interlaced { 2 } else { 1 };
		let Rows = Hdr.mb_rows * 16 * Fields;
		Out.width = Hdr.width;
		Out.height = Hdr.height;
		Out.bits = Hdr.bits;
		Out.chroma_444 = Hdr.chroma_444;
		Out.rows = Rows;
		Out.stride_y = MbW * 16;
		Out.stride_c = if Hdr.chroma_444 { MbW * 16 } else { MbW * 8 };
		Out.y.resize(Out.stride_y * Rows, 0);
		Out.u.resize(Out.stride_c * Rows, 0);
		Out.v.resize(Out.stride_c * Rows, 0);
		if (Hdr.height as usize) > Rows {
			return Err(Error::Invalid("DNx picture taller than its macroblock rows"));
		}

		let mut Jobs: Vec<Job> = Vec::new();
		let UnitLen = Frame.len() / Fields;
		for F in 0..Fields {
			let Start = F * UnitLen;
			let Unit = &Frame[Start..Frame.len().min(Start + UnitLen)];
			let Uh = if F == 0 { Hdr.clone() } else { parse_header(Unit)? };
			if Uh.mb_rows != Hdr.mb_rows || Uh.header_size != Hdr.header_size {
				return Err(Error::Invalid("DNx coding units disagree"));
			}
			let mut Idx = Vec::with_capacity(Hdr.mb_rows + 1);
			for I in 0..Hdr.mb_rows {
				Idx.push(Uh.header_size + be32(Unit, 0x170 + 4 * I));
			}
			Idx.push(Unit.len());
			for I in 0..Hdr.mb_rows {
				if Idx[I] > Idx[I + 1] || Idx[I + 1] > Unit.len() {
					return Err(Error::Invalid("DNx scan index table"));
				}
				Jobs.push(Job { at: Start + Idx[I], end: Start + Idx[I + 1], mb_y: I, parity: F });
			}
		}
		let Ctx = Ctx {
			frame: Frame,
			hdr: &Hdr,
			cid: &Cid,
			tables: tables(Cid.set),
			planes: [
				PlanePtr { p: Out.y.as_mut_ptr(), stride: Out.stride_y },
				PlanePtr { p: Out.u.as_mut_ptr(), stride: Out.stride_c },
				PlanePtr { p: Out.v.as_mut_ptr(), stride: Out.stride_c },
			],
			mb_w: MbW,
		};
		let result: Result<()> = match &self.pool {
			Some(Pool) => {
				use rayon::prelude::*;
				Pool.install(|| Jobs.par_iter().try_for_each(|J| decode_row(&Ctx, J)))
			}
			None => Jobs.iter().try_for_each(|J| decode_row(&Ctx, J)),
		};
		result?;
		Ok(Hdr)

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn scan_is_a_permutation() {

		let mut Seen = [false; 64];
		for &P in SCAN.iter() {
			assert!(!Seen[P as usize]);
			Seen[P as usize] = true;
		}
		assert_eq!(SCAN[1], 1);
		assert_eq!(SCAN[2], 8);

	}

	#[test]
	fn code_tables_are_complete() {
		for Set in 0..6 {
			let t = tables(Set);
			for L in [&t.ac, &t.run, &t.dc] {
				assert!(L.t.iter().all(|&e| e != 0), "set {Set} has a hole");
			}
		}
	}
}

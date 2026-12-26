use crate::{Error, Result};

const DC_CB: [u8; 7] = [0x04, 0x28, 0x28, 0x4D, 0x4D, 0x70, 0x70];
const RUN_CB: [u8; 16] = [0x06, 0x06, 0x05, 0x05, 0x04, 0x29, 0x29, 0x29, 0x29, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x4C];
const LEVEL_CB: [u8; 10] = [0x04, 0x0A, 0x05, 0x06, 0x04, 0x28, 0x28, 0x28, 0x28, 0x4C];

const SCAN_PROGRESSIVE: [u8; 64] = [
	0, 1, 8, 9, 2, 3, 10, 11, 16, 17, 24, 25, 18, 19, 26, 27, 4, 5, 12, 20, 13, 6, 7, 14, 21, 28, 29, 22, 15, 23, 30, 31, 32, 33, 40, 48, 41, 34, 35, 42, 49, 56, 57, 50, 43, 36, 37, 44, 51, 58, 59, 52,
	45, 38, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
const SCAN_INTERLACED: [u8; 64] = [
	0, 8, 1, 9, 16, 24, 17, 25, 2, 10, 3, 11, 18, 26, 19, 27, 32, 40, 33, 34, 41, 48, 56, 49, 42, 35, 43, 50, 57, 58, 51, 59, 4, 12, 5, 6, 13, 20, 28, 21, 14, 7, 15, 22, 29, 36, 44, 37, 30, 23, 31, 38,
	45, 52, 60, 53, 46, 39, 47, 54, 61, 62, 55, 63,
];

#[derive(Debug, Clone)]
pub struct FrameHeader {
	pub width: u32,
	pub height: u32,
	pub chroma_444: bool,
	pub interlace: u8,
	pub alpha: u8,
	pub qmat_luma: [u8; 64],
	pub qmat_chroma: [u8; 64],
	pub colour_primaries: u8,
	pub transfer: u8,
	pub matrix: u8,
	pub header_end: usize,
}

fn be16(B: &[u8], I: usize) -> Result<usize> {
	B.get(I..I + 2).map(|X| u16::from_be_bytes([X[0], X[1]]) as usize).ok_or(Error::Invalid("ProRes header cut short"))
}
fn be32(B: &[u8], I: usize) -> Result<usize> {
	B.get(I..I + 4).map(|X| u32::from_be_bytes([X[0], X[1], X[2], X[3]]) as usize).ok_or(Error::Invalid("ProRes header cut short"))
}

pub fn parse_header(Frame: &[u8]) -> Result<FrameHeader> {

	if Frame.len() < 28 || &Frame[4..8] != b"icpf" {
		return Err(Error::Invalid("not a ProRes frame"));
	}
	let H = &Frame[8..];
	let HdrSize = be16(H, 0)?;
	if HdrSize < 20 || HdrSize > H.len() {
		return Err(Error::Invalid("ProRes frame header size"));
	}
	let Width = be16(H, 8)? as u32;
	let Height = be16(H, 10)? as u32;
	if Width > 8192 || Height > 8192 {
		return Err(Error::Unsupported("ProRes frame larger than 8192 pixels"));
	}
	if Width == 0 || Height == 0 {
		return Err(Error::Invalid("ProRes frame size is zero"));
	}
	let Flags = H[12];
	let Chroma = Flags >> 6;
	let Chroma444 = match Chroma {
		2 => false,
		3 => true,
		_ => return Err(Error::Invalid("ProRes chroma format")),
	};
	let Interlace = (Flags >> 2) & 3;
	if Interlace > 2 {
		return Err(Error::Invalid("ProRes interlace mode"));
	}
	let Alpha = H[17] & 0xF;
	let Load = H[19];
	let mut At = 20;
	let mut QmatLuma = [4u8; 64];
	let mut QmatChroma = [4u8; 64];
	if Load & 2 != 0 {
		QmatLuma.copy_from_slice(H.get(At..At + 64).ok_or(Error::Invalid("ProRes quantisation matrix cut short"))?);
		At += 64;
		QmatChroma = QmatLuma;
	}
	if Load & 1 != 0 {
		QmatChroma.copy_from_slice(H.get(At..At + 64).ok_or(Error::Invalid("ProRes quantisation matrix cut short"))?);
	}
	Ok(FrameHeader { width: Width, height: Height, chroma_444: Chroma444, interlace: Interlace, alpha: Alpha, qmat_luma: QmatLuma, qmat_chroma: QmatChroma, colour_primaries: H[14], transfer: H[15], matrix: H[16], header_end: 8 + HdrSize })

}

#[derive(Debug, Clone, Default)]
pub struct Picture {
	pub width: u32,
	pub height: u32,
	pub bits: u8,
	pub chroma_444: bool,
	pub stride_y: usize,
	pub stride_c: usize,
	pub rows: usize,
	pub y: Vec<u16>,
	pub u: Vec<u16>,
	pub v: Vec<u16>,
}

impl Picture {
	pub fn chroma_size(&self) -> (u32, u32) {
		if self.chroma_444 { (self.width, self.height) } else { (self.width.div_ceil(2), self.height) }
	}

	fn prepare(&mut self, H: &FrameHeader, Bits: u8) {

		let MbW = (H.width as usize).div_ceil(16);
		let MbH = if H.interlace == 0 { (H.height as usize).div_ceil(16) } else { (H.height as usize).div_ceil(32) * 2 };
		self.width = H.width;
		self.height = H.height;
		self.bits = Bits;
		self.chroma_444 = H.chroma_444;
		self.rows = MbH * 16;
		self.stride_y = MbW * 16;
		self.stride_c = if H.chroma_444 { MbW * 16 } else { MbW * 8 };
		self.y.resize(self.stride_y * self.rows, 0);
		self.u.resize(self.stride_c * self.rows, 0);
		self.v.resize(self.stride_c * self.rows, 0);

	}
}

struct Bits<'a> {
	d: &'a [u8],
	pos: usize,
	end: usize,
}

impl<'a> Bits<'a> {
	fn new(D: &'a [u8]) -> Self {
		Bits { d: D, pos: 0, end: D.len() * 8 }
	}

	#[inline(always)]
	fn window(&self) -> u64 {

		let Byte = self.pos >> 3;
		let V = if Byte + 8 <= self.d.len() {
			u64::from_be_bytes(self.d[Byte..Byte + 8].try_into().unwrap())
		} else {
			let mut T = [0u8; 8];
			if Byte < self.d.len() {
				let N = self.d.len() - Byte;
				T[..N].copy_from_slice(&self.d[Byte..]);
			}
			u64::from_be_bytes(T)
		};
		V << (self.pos & 7)

	}

	#[inline(always)]
	fn left(&self) -> usize {
		self.end.saturating_sub(self.pos)
	}

	#[inline(always)]
	fn codeword(&mut self, Cb: u8) -> Result<u32> {

		let Rice = (Cb >> 5) as u32;
		let Exp = ((Cb >> 2) & 7) as u32;
		let T = (Cb & 3) as u32 + 0u32;
		let W = self.window();
		let Q = W.leading_zeros();
		if Q <= T {
			let V = if Rice == 0 { 0 } else { ((W << (Q + 1)) >> (64 - Rice)) as u32 };
			self.pos += (Q + 1 + Rice) as usize;
			Ok((Q << Rice) + V)
		} else {
			let K = Q - T - 1;
			let N = K + Exp;
			if Q + 1 + N > 56 || N > 32 {
				return Err(Error::Invalid("ProRes code too long"));
			}
			let Payload = if N == 0 { 0 } else { ((W << (Q + 1)) >> (64 - N)) as u32 };
			self.pos += (Q + 1 + N) as usize;
			Ok(((T + 1) << Rice).wrapping_add((((1u64 << K) - 1) << Exp) as u32).wrapping_add(Payload))
		}

	}

	#[inline(always)]
	fn bit(&mut self) -> u32 {

		let B = (self.window() >> 63) as u32;
		self.pos += 1;
		B

	}

	fn rest_is_zero(&self) -> bool {

		let N = self.left();
		N == 0 || (N < 64 && (self.window() >> (64 - N)) == 0)

	}
}

fn read_coefficients(Data: &[u8], Blocks: usize, Scan: &[u8; 64], Coef: &mut [i32]) -> Result<()> {

	let mut Br = Bits::new(Data);
	let C = Br.codeword(0xB8u8)?;
	let mut Prev = ((C >> 1) as i32) ^ -((C & 1) as i32);
	Coef[0] = Prev;
	let mut Code = 5u32;
	let mut Sign = 0i32;
	for B in 1..Blocks {
		Code = Br.codeword(DC_CB[Code.min(6) as usize])?;
		if Code != 0 {
			Sign ^= (Code & 1) as i32;
		} else {
			Sign = 0;
		}
		Prev = Prev.wrapping_add(((((Code.wrapping_add(1)) >> 1) as i32) ^ -Sign).wrapping_add(Sign));
		Coef[B * 64] = Prev;
	}
	let Log2 = Blocks.trailing_zeros();
	let Mask = Blocks - 1;
	let Total = Blocks * 64;
	let mut Pos = Mask;
	let mut Run = 4u32;
	let mut Level = 2u32;
	while !Br.rest_is_zero() {
		Run = Br.codeword(RUN_CB[Run.min(15) as usize])?;
		Level = Br.codeword(LEVEL_CB[Level.min(9) as usize])?.wrapping_add(1);
		Pos += Run as usize + 1;
		if Pos >= Total {
			return Err(Error::Invalid("ProRes coefficient position past the block"));
		}
		let S = Br.bit();
		let V = Level as i32;
		Coef[((Pos & Mask) << 6) + Scan[Pos >> Log2] as usize] = if S != 0 { -V } else { V };
	}
	Ok(())

}

#[inline(always)]
fn idct8(X: [i64; 8], Shift: i32, Round: i64) -> [i64; 8] {

	let A = Round + 65536i64 * X[0];
	let (mut A0, mut A1, mut A2, mut A3) = (A, A, A, A);
	A0 += 85627i64 * X[2] + 65536i64 * X[4] + 35468i64 * X[6];
	A1 += 35468i64 * X[2] - 65536i64 * X[4] - 85627i64 * X[6];
	A2 += -35468i64 * X[2] - 65536i64 * X[4] + 85627i64 * X[6];
	A3 += -85627i64 * X[2] + 65536i64 * X[4] - 35468i64 * X[6];
	let B0 = 90901i64 * X[1] + 77062i64 * X[3] + 51491i64 * X[5] + 18081i64 * X[7];
	let B1 = 77062i64 * X[1] - 18081i64 * X[3] - 90901i64 * X[5] - 51491i64 * X[7];
	let B2 = 51491i64 * X[1] - 90901i64 * X[3] + 18081i64 * X[5] + 77062i64 * X[7];
	let B3 = 18081i64 * X[1] - 51491i64 * X[3] + 77062i64 * X[5] - 90901i64 * X[7];
	[(A0 + B0) >> Shift, (A1 + B1) >> Shift, (A2 + B2) >> Shift, (A3 + B3) >> Shift, (A3 - B3) >> Shift, (A2 - B2) >> Shift, (A1 - B1) >> Shift, (A0 - B0) >> Shift]

}

pub(crate) fn idct(B: &mut [i32; 64], Bits: u8) {

	let ColShift = 30 - Bits as i32;
	for R in 0..8 {
		let O = R * 8;
		let X: [i64; 8] = std::array::from_fn(|I| B[O + I] as i64);
		let Y = idct8(X, 17i32, 1 << (17i32 - 1));
		for I in 0..8 {
			B[O + I] = Y[I] as i32;
		}
	}
	for C in 0..8 {
		let X: [i64; 8] = std::array::from_fn(|I| B[I * 8 + C] as i64);
		let Y = idct8(X, ColShift, 1 << (ColShift - 1));
		for I in 0..8 {
			B[I * 8 + C] = Y[I] as i32;
		}
	}

}

#[derive(Clone, Copy)]
struct Job {
	mb_x: usize,
	mb_y: usize,
	mbs: usize,
	at: usize,
	len: usize,
	parity: usize,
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
	hdr: &'a FrameHeader,
	scan: &'a [u8; 64],
	bits: u8,
	planes: [PlanePtr; 3],
	interlaced: bool,
	qmat: [&'a [u8; 64]; 3],
}

fn decode_slice(C: &Ctx, J: &Job) -> Result<()> {

	let S = C.frame.get(J.at..J.at + J.len).ok_or(Error::Invalid("ProRes slice outside the frame"))?;
	if S.len() < 6 {
		return Err(Error::Invalid("ProRes slice too short"));
	}
	let Hs = (S[0] >> 3) as usize;
	if Hs < 6 || Hs > S.len() {
		return Err(Error::Invalid("ProRes slice header size"));
	}
	let Qi = S[1] as i32;
	let Qscale = if Qi > 128 { (Qi - 96) << 2 } else { Qi };
	let Ysz = be16(S, 2)?;
	let Usz = be16(S, 4)?;
	let Vsz = if Hs > 7 { be16(S, 6)? } else { S.len().checked_sub(Hs + Ysz + Usz).ok_or(Error::Invalid("ProRes slice sizes"))? };
	if Hs + Ysz + Usz + Vsz > S.len() {
		return Err(Error::Invalid("ProRes slice sizes"));
	}
	let Parts = [&S[Hs..Hs + Ysz], &S[Hs + Ysz..Hs + Ysz + Usz], &S[Hs + Ysz + Usz..Hs + Ysz + Usz + Vsz]];
	let (BpmLuma, BpmChroma) = if C.hdr.chroma_444 { (4, 4) } else { (4, 2) };
	let mut Coef = vec![0i32; J.mbs * 4 * 64];
	for (Plane, Data) in Parts.iter().enumerate() {
		let Bpm = if Plane == 0 { BpmLuma } else { BpmChroma };
		let Blocks = J.mbs * Bpm;
		let Coef = &mut Coef[..Blocks * 64];
		Coef.fill(0);
		read_coefficients(Data, Blocks, C.scan, Coef)?;
		let Qm = C.qmat[Plane];
		let Pp = C.planes[Plane];
		let (MbPxW, MbPxH) = if Plane == 0 || C.hdr.chroma_444 { (16, 16) } else { (8, 16) };
		let Mid = 1i32 << (C.bits - 1);
		let Lo = 4i32;
		let Hi = (1i32 << C.bits) - 5;
		for Mb in 0..J.mbs {
			let X0 = (J.mb_x + Mb) * MbPxW;
			let Y0 = J.mb_y * MbPxH;
			for K in 0..Bpm {
				let (Dx, Dy) = if Bpm == 4 && Plane == 0 { [(0, 0), (8, 0), (0, 8), (8, 8)][K] } else if Bpm == 4 { [(0, 0), (0, 8), (8, 0), (8, 8)][K] } else { [(0, 0), (0, 8)][K] };
				let mut Blk = [0i32; 64];
				let Src = &Coef[(Mb * Bpm + K) * 64..][..64];
				for I in 0..64 {
					Blk[I] = Src[I].wrapping_mul(Qm[I] as i32).wrapping_mul(Qscale);
				}
				idct(&mut Blk, C.bits);
				for R in 0..8 {
					let Y = Y0 + Dy + R;
					let Row = if C.interlaced { 2 * Y + J.parity } else { Y };
					unsafe {
						let Dst = Pp.p.add(Row * Pp.stride + X0 + Dx);
						for X in 0..8 {
							*Dst.add(X) = Blk[R * 8 + X].wrapping_add(Mid).clamp(Lo, Hi) as u16;
						}
					}
				}
			}
		}
	}
	Ok(())

}

pub struct ProResDecoder {
	pool: Option<rayon::ThreadPool>,
	threads: usize,
}

impl ProResDecoder {
	pub fn new(Threads: usize) -> Self {

		let Threads = if Threads == 0 { std::thread::available_parallelism().map_or(4, |N| N.get()) } else { Threads };
		let Pool = if Threads > 1 { rayon::ThreadPoolBuilder::new().num_threads(Threads).thread_name(|I| format!("prores-{I}")).build().ok() } else { None };
		ProResDecoder { pool: Pool, threads: Threads }

	}

	pub fn threads(&self) -> usize {
		if self.pool.is_some() { self.threads } else { 1 }
	}

	pub fn decode(&self, Frame: &[u8], Bits: u8, Out: &mut Picture) -> Result<FrameHeader> {

		let Hdr = parse_header(Frame)?;
		if !(8..=12).contains(&Bits) {
			return Err(Error::Unsupported("ProRes sample depth"));
		}
		Out.prepare(&Hdr, Bits);
		let MbW = (Hdr.width as usize).div_ceil(16);
		let MbH = if Hdr.interlace == 0 { (Hdr.height as usize).div_ceil(16) } else { (Hdr.height as usize).div_ceil(32) };
		let Pictures = if Hdr.interlace == 0 { 1 } else { 2 };
		let mut Jobs: Vec<Job> = Vec::new();
		let mut At = Hdr.header_end;
		for P in 0..Pictures {
			let Ph = Frame.get(At..).ok_or(Error::Invalid("ProRes picture missing"))?;
			let PhSize = (*Ph.first().ok_or(Error::Invalid("ProRes picture header cut short"))? >> 3) as usize;
			let PicSize = be32(Ph, 1)?;
			let N = be16(Ph, 5)?;
			let Log2 = Ph.get(7).ok_or(Error::Invalid("ProRes picture header cut short"))? >> 4;
			if PhSize < 8 || PicSize < PhSize + 2 * N || At + PicSize > Frame.len() {
				return Err(Error::Invalid("ProRes picture header"));
			}
			let mut Sizes = Vec::with_capacity(N);
			for I in 0..N {
				Sizes.push(be16(Ph, PhSize + 2 * I)?);
			}
			let mut Data = At + PhSize + 2 * N;
			let mut Idx = 0;
			let Parity = if P == 0 { (Hdr.interlace == 2) as usize } else { (Hdr.interlace == 1) as usize };
			for MbY in 0..MbH {
				let mut MbX = 0;
				let mut W = 1usize << Log2.min(3);
				while MbX < MbW {
					while W > MbW - MbX {
						W >>= 1;
					}
					let Len = *Sizes.get(Idx).ok_or(Error::Invalid("ProRes slice count"))?;
					Jobs.push(Job { mb_x: MbX, mb_y: MbY, mbs: W, at: Data, len: Len, parity: Parity });
					Data += Len;
					Idx += 1;
					MbX += W;
				}
			}
			if Idx != N || Data > At + PicSize {
				return Err(Error::Invalid("ProRes slice table"));
			}
			At += PicSize;
		}
		let Ctx = Ctx {
			frame: Frame,
			hdr: &Hdr,
			scan: if Hdr.interlace == 0 { &SCAN_PROGRESSIVE } else { &SCAN_INTERLACED },
			bits: Bits,
			planes: [
				PlanePtr { p: Out.y.as_mut_ptr(), stride: Out.stride_y },
				PlanePtr { p: Out.u.as_mut_ptr(), stride: Out.stride_c },
				PlanePtr { p: Out.v.as_mut_ptr(), stride: Out.stride_c },
			],
			interlaced: Hdr.interlace != 0,
			qmat: [&Hdr.qmat_luma, &Hdr.qmat_chroma, &Hdr.qmat_chroma],
		};
		let result: Result<()> = match &self.pool {
			Some(Pool) => {
				use rayon::prelude::*;
				Pool.install(|| Jobs.par_iter().try_for_each(|J| decode_slice(&Ctx, J)))
			}
			None => Jobs.iter().try_for_each(|J| decode_slice(&Ctx, J)),
		};
		result?;
		Ok(Hdr)

	}
}

pub fn is_prores_fourcc(F: &[u8; 4]) -> bool {
	matches!(F, b"apch" | b"apcn" | b"apcs" | b"apco" | b"ap4h" | b"ap4x")
}

pub fn bits_for_fourcc(F: &[u8; 4]) -> u8 {
	if matches!(F, b"ap4h" | b"ap4x") { 12 } else { 10 }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn scans_are_permutations() {
		for S in [&SCAN_PROGRESSIVE, &SCAN_INTERLACED] {
			let mut Seen = [false; 64];
			for &P in S.iter() {
				assert!(!Seen[P as usize]);
				Seen[P as usize] = true;
			}
		}
	}
}

use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamInfo {
	pub sample_rate: u32,
	pub channels: u16,
	pub bits: u16,
}

pub fn stream_info(Config: &[u8]) -> Option<StreamInfo> {

	let mut B = Config.strip_prefix(b"fLaC").unwrap_or(Config);
	while B.len() >= 4 {
		let (Ty, Len) = (B[0] & 0x7f, u32::from_be_bytes([0, B[1], B[2], B[3]]) as usize);
		let Body = B.get(4..4 + Len)?;
		if Ty == 0 {
			let D = Body.get(..18)?;
			let Rate = (D[10] as u32) << 12 | (D[11] as u32) << 4 | (D[12] as u32) >> 4;
			let Channels = ((D[12] >> 1) & 7) as u16 + 1;
			let Bits = (((D[12] & 1) as u16) << 4 | (D[13] >> 4) as u16) + 1;
			return Some(StreamInfo { sample_rate: Rate, channels: Channels, bits: Bits });
		}
		B = &B[4 + Len..];
	}
	None

}

struct Bits<'a> {
	d: &'a [u8],
	pos: usize,
}

impl Bits<'_> {
	fn left(&self) -> usize {
		(self.d.len() * 8).saturating_sub(self.pos)
	}

	fn read(&mut self, N: u32) -> Result<u32> {

		debug_assert!(N <= 32);
		if self.left() < N as usize {
			return Err(Error::Invalid("FLAC frame ends early"));
		}
		let mut V = 0u64;
		let mut Need = N;
		while Need > 0 {
			let Byte = self.d[self.pos >> 3] as u64;
			let Avail = 8 - (self.pos & 7) as u32;
			let Take = Need.min(Avail);
			V = (V << Take) | ((Byte >> (Avail - Take)) & ((1 << Take) - 1));
			self.pos += Take as usize;
			Need -= Take;
		}
		Ok(V as u32)

	}

	fn signed(&mut self, N: u32) -> Result<i64> {

		if N == 0 {
			return Ok(0);
		}
		let V = self.read(N)? as i64;
		Ok((V << (64 - N)) >> (64 - N))

	}

	fn unary(&mut self) -> Result<u32> {

		let mut N = 0;
		while self.read(1)? == 0 {
			N += 1;
			if N > (1 << 24) {
				return Err(Error::Invalid("FLAC unary code"));
			}
		}
		Ok(N)

	}

	fn align(&mut self) {
		self.pos = (self.pos + 7) & !7;
	}
}

pub struct FlacDecoder {
	pub info: StreamInfo,
	chans: Vec<Vec<i32>>,
}

impl FlacDecoder {
	pub fn new(Info: StreamInfo) -> Result<Self> {

		if Info.channels == 0 || Info.channels > 8 || !(4..=32).contains(&Info.bits) {
			return Err(Error::Unsupported("FLAC stream parameters"));
		}
		Ok(FlacDecoder { info: Info, chans: Vec::new() })

	}

	pub fn decode(&mut self, Data: &[u8], Out: &mut Vec<f32>) -> Result<usize> {

		let mut R = Bits { d: Data, pos: 0 };
		if R.read(14)? != 0x3FFE {
			return Err(Error::Invalid("FLAC frame sync"));
		}
		R.read(2)?;
		let BsCode = R.read(4)?;
		let SrCode = R.read(4)?;
		let ChCode = R.read(4)?;
		let BpsCode = R.read(3)?;
		R.read(1)?;
		let First = R.read(8)?;
		let Extra = if First < 0x80 { 0 } else { (First as u8).leading_ones().saturating_sub(1) };
		if First >= 0x80 && !(1..=6).contains(&Extra) {
			return Err(Error::Invalid("FLAC frame number"));
		}
		for _ in 0..Extra {
			R.read(8)?;
		}
		let Bs = match BsCode {
			0 => return Err(Error::Invalid("FLAC block size")),
			1 => 192,
			2..=5 => 576usize << (BsCode - 2),
			6 => R.read(8)? as usize + 1,
			7 => R.read(16)? as usize + 1,
			_ => 256usize << (BsCode - 8),
		};
		match SrCode {
			12 => {
				R.read(8)?;
			}
			13 | 14 => {
				R.read(16)?;
			}
			15 => return Err(Error::Invalid("FLAC sample rate code")),
			_ => {}
		}
		let Bps = match BpsCode {
			0 => self.info.bits as u32,
			1 => 8,
			2 => 12,
			4 => 16,
			5 => 20,
			6 => 24,
			7 => 32,
			_ => return Err(Error::Invalid("FLAC sample size")),
		};
		R.read(8)?;
		let NCh = match ChCode {
			0..=7 => ChCode as usize + 1,
			8..=10 => 2,
			_ => return Err(Error::Invalid("FLAC channel assignment")),
		};
		if NCh != self.info.channels as usize {
			return Err(Error::Unsupported("FLAC channel count changes"));
		}
		self.chans.resize_with(NCh, Vec::new);
		for C in 0..NCh {
			let ExtraBit = matches!((ChCode, C), (8, 1) | (9, 0) | (10, 1));
			let Buf = &mut self.chans[C];
			Buf.clear();
			Buf.resize(Bs, 0);
			subframe(&mut R, Buf, Bps + ExtraBit as u32)?;
		}
		R.align();
		match ChCode {
			8 => {
				let (L, Rest) = self.chans.split_at_mut(1);
				for (L, S) in L[0].iter().zip(Rest[0].iter_mut()) {
					*S = L.wrapping_sub(*S);
				}
			}
			9 => {
				let (S, Rest) = self.chans.split_at_mut(1);
				for (S, R) in S[0].iter_mut().zip(Rest[0].iter()) {
					*S = S.wrapping_add(*R);
				}
			}
			10 => {
				let (M, S) = self.chans.split_at_mut(1);
				for (M, S) in M[0].iter_mut().zip(S[0].iter_mut()) {
					let Mid = ((*M as i64) << 1) | (*S as i64 & 1);
					let Side = *S as i64;
					*M = ((Mid + Side) >> 1) as i32;
					*S = ((Mid - Side) >> 1) as i32;
				}
			}
			_ => {}
		}
		let Scale = 1.0 / (1u64 << (Bps - 1)) as f64;
		Out.reserve(Bs * NCh);
		for I in 0..Bs {
			for C in &self.chans {
				Out.push((C[I] as f64 * Scale) as f32);
			}
		}
		Ok(Bs)

	}
}

const FIXED: [&[i64]; 5] = [&[], &[1], &[2, -1], &[3, -3, 1], &[4, -6, 4, -1]];

fn subframe(R: &mut Bits, Out: &mut [i32], Bps: u32) -> Result<()> {

	if R.read(1)? != 0 {
		return Err(Error::Invalid("FLAC subframe padding"));
	}
	let Ty = R.read(6)?;
	let Wasted = if R.read(1)? == 1 { R.unary()? + 1 } else { 0 };
	if Wasted >= Bps {
		return Err(Error::Invalid("FLAC wasted bits"));
	}
	let Bps = Bps - Wasted;
	let N = Out.len();
	let mut X = vec![0i64; N];
	match Ty {
		0 => {
			let V = R.signed(Bps)?;
			X.fill(V);
		}
		1 => {
			for S in X.iter_mut() {
				*S = R.signed(Bps)?;
			}
		}
		8..=12 => {
			let Order = (Ty - 8) as usize;
			if Order > N {
				return Err(Error::Invalid("FLAC predictor order"));
			}
			for S in X.iter_mut().take(Order) {
				*S = R.signed(Bps)?;
			}
			residual(R, &mut X, Order)?;
			let C = FIXED[Order];
			for I in Order..N {
				let mut P = 0i64;
				for (J, K) in C.iter().enumerate() {
					P += K * X[I - 1 - J];
				}
				X[I] += P;
			}
		}
		32..=63 => {
			let Order = (Ty - 31) as usize;
			if Order > N {
				return Err(Error::Invalid("FLAC predictor order"));
			}
			for S in X.iter_mut().take(Order) {
				*S = R.signed(Bps)?;
			}
			let Prec = R.read(4)? + 1;
			if Prec == 16 {
				return Err(Error::Invalid("FLAC coefficient precision"));
			}
			let Shift = R.signed(5)?;
			if Shift < 0 {
				return Err(Error::Invalid("FLAC negative shift"));
			}
			let mut Coef = Vec::with_capacity(Order);
			for _ in 0..Order {
				Coef.push(R.signed(Prec)?);
			}
			residual(R, &mut X, Order)?;
			for I in Order..N {
				let mut P = 0i64;
				for (J, K) in Coef.iter().enumerate() {
					P += K * X[I - 1 - J];
				}
				X[I] += P >> Shift;
			}
		}
		_ => return Err(Error::Invalid("FLAC subframe type")),
	}
	for (O, V) in Out.iter_mut().zip(X) {
		*O = (V << Wasted) as i32;
	}
	Ok(())

}

fn residual(R: &mut Bits, X: &mut [i64], Order: usize) -> Result<()> {

	let Method = R.read(2)?;
	if Method > 1 {
		return Err(Error::Invalid("FLAC residual method"));
	}
	let (Pbits, Escape) = if Method == 0 { (4, 15) } else { (5, 31) };
	let Porder = R.read(4)?;
	let N = X.len();
	let Parts = 1usize << Porder;
	if N >> Porder < Order || N % Parts != 0 {
		return Err(Error::Invalid("FLAC partition order"));
	}
	let mut I = Order;
	for P in 0..Parts {
		let Count = (N >> Porder) - if P == 0 { Order } else { 0 };
		let Param = R.read(Pbits)?;
		if I + Count > N {
			return Err(Error::Invalid("FLAC partition size"));
		}
		if Param == Escape {
			let Bits = R.read(5)?;
			for _ in 0..Count {
				X[I] = R.signed(Bits)?;
				I += 1;
			}
		} else {
			for _ in 0..Count {
				let Q = R.unary()? as u64;
				let Low = if Param > 0 { R.read(Param)? as u64 } else { 0 };
				let V = (Q << Param) | Low;
				X[I] = ((V >> 1) as i64) ^ -((V & 1) as i64);
				I += 1;
			}
		}
	}
	Ok(())

}

pub struct DcJpeg {
	pub rgb: Vec<u8>,
	pub bw: usize,
	pub bh: usize,
	pub ow: usize,
	pub oh: usize,
	pub segments_total: usize,
	pub segments_decoded: usize,
}

pub fn to_rgb(D: &DcJpeg) -> (usize, usize, Vec<u8>) {

	let (Ow, Oh) = (D.ow, D.oh);
	let mut Out = vec![0u8; Ow * Oh * 3];
	for J in 0..Oh {
		let Br = sample_row(J, Oh, D.bh);
		let Row = &D.rgb[Br * D.bw * 3..(Br + 1) * D.bw * 3];
		for I in 0..Ow {
			let (A, b) = (I * D.bw / Ow, ((I + 1) * D.bw / Ow).max(I * D.bw / Ow + 1));
			for C in 0..3 {
				let Sum: u32 = (A..b).map(|X| Row[X * 3 + C] as u32).sum();
				Out[(J * Ow + I) * 3 + C] = (Sum / (b - A) as u32) as u8;
			}
		}
	}
	(Ow, Oh, Out)

}

pub fn sample_row(J: usize, Oh: usize, BlockRows: usize) -> usize {
	((J * 2 + 1) * BlockRows) / (Oh * 2)
}

struct Huff {
	lut: Vec<u16>,
	aclut: Vec<u32>,
	maxcode: [i32; 18],
	valptr: [i32; 17],
	mincode: [i32; 17],
	vals: Vec<u8>,
}

const LUT_BITS: u32 = 9;
const AC_BITS: u32 = 11;

fn ac_entry(Consume: u32, Adv: u32, Extra: u32) -> u32 {
	(1 << 31) | Consume | (Adv << 5) | (Extra << 12)
}

fn build(Counts: &[u8], Vals: &[u8]) -> Option<Huff> {

	let mut H = Huff { lut: vec![0; 1 << LUT_BITS], aclut: vec![0; 1 << AC_BITS], maxcode: [-1; 18], valptr: [0; 17], mincode: [0; 17], vals: Vals.to_vec() };
	let mut Code: i32 = 0;
	let mut K: i32 = 0;
	for Len in 1..=16usize {
		let N = Counts[Len - 1] as i32;
		if Code + N > (1 << Len) {
			return None;
		}
		if N > 0 {
			H.valptr[Len] = K;
			H.mincode[Len] = Code;
			for I in 0..N {
				let C = Code + I;
				if Len as u32 <= AC_BITS {
					let Rs = Vals[(K + I) as usize] as u32;
					let (r, Sz, L) = (Rs >> 4, Rs & 15, Len as u32);
					let E = if Sz == 0 {
						if r == 15 { ac_entry(L, 16, 0) } else { ac_entry(L, 64, 0) }
					} else if L + Sz <= AC_BITS {
						ac_entry(L + Sz, r + 1, 0)
					} else {
						ac_entry(L, r + 1, Sz)
					};
					let Shift = AC_BITS - L;
					let Base = (C as usize) << Shift;
					for J in 0..(1usize << Shift) {
						H.aclut[Base + J] = E;
					}
				}
				if Len as u32 <= LUT_BITS {
					let Shift = LUT_BITS - Len as u32;
					let Base = (C as usize) << Shift;
					for J in 0..(1usize << Shift) {
						H.lut[Base + J] = ((Len as u16) << 8) | Vals[(K + I) as usize] as u16;
					}
				}
			}
			Code += N;
			K += N;
			H.maxcode[Len] = Code - 1;
		}
		Code <<= 1;
	}
	H.maxcode[17] = i32::MAX;
	Some(H)

}

struct Bits<'a> {
	d: &'a [u8],
	pos: usize,
	buf: u64,
	n: u32,
}

impl<'a> Bits<'a> {
	#[inline(always)]
	fn fill(&mut self) {

		if self.pos + 8 <= self.d.len() {
			let W = u64::from_be_bytes(self.d[self.pos..self.pos + 8].try_into().unwrap());
			let X = !W;
			let HasFf = (X.wrapping_sub(0x0101_0101_0101_0101) & !X & 0x8080_8080_8080_8080) != 0;
			if !HasFf {
				let Take = ((64 - self.n) / 8).min(7);
				self.buf |= (W >> (64 - Take * 8)) << (64 - Take * 8 - self.n);
				self.pos += Take as usize;
				self.n += Take * 8;
				return;
			}
		}
		while self.n <= 56 {
			let mut b = 0u8;
			if self.pos < self.d.len() {
				b = self.d[self.pos];
				if b == 0xFF {
					if self.d.get(self.pos + 1) == Some(&0) {
						self.pos += 2;
					} else {
						b = 0;
					}
				} else {
					self.pos += 1;
				}
			}
			self.buf |= (b as u64) << (56 - self.n);
			self.n += 8;
		}

	}
	#[inline(always)]
	fn consume(&mut self, K: u32) {

		self.buf <<= K;
		self.n -= K;

	}
	#[inline(always)]
	fn decode(&mut self, H: &Huff) -> u8 {

		if self.n < 16 {
			self.fill();
		}
		let E = H.lut[(self.buf >> (64 - LUT_BITS)) as usize];
		if E != 0 {
			self.consume((E >> 8) as u32);
			return E as u8;
		}
		for Len in (LUT_BITS as usize + 1)..=16 {
			let Code = (self.buf >> (64 - Len)) as i32;
			if Code <= H.maxcode[Len] {
				self.consume(Len as u32);
				return H.vals.get((H.valptr[Len] + Code - H.mincode[Len]) as usize).copied().unwrap_or(0);
			}
		}
		self.consume(16);
		0

	}
	#[inline(always)]
	fn receive_extend(&mut self, S: u32) -> i32 {

		if S == 0 {
			return 0;
		}
		if self.n < S {
			self.fill();
		}
		let V = (self.buf >> (64 - S)) as i32;
		self.consume(S);
		if V < (1 << (S - 1)) { V - (1 << S) + 1 } else { V }

	}
}

struct Comp {
	h: usize,
	v: usize,
	q: i32,
	dc: usize,
	ac: usize,
}

pub fn decode(Bytes: &[u8], Size: u32, Threads: usize, SkipRows: bool, Prep: &(dyn Fn() + Sync)) -> Option<DcJpeg> {

	if !Bytes.starts_with(&[0xFF, 0xD8]) {
		return None;
	}
	let mut Qt = [[0i32; 1]; 4];
	let mut DcTables: Vec<Option<Huff>> = (0..4).map(|_| None).collect();
	let mut AcTables: Vec<Option<Huff>> = (0..4).map(|_| None).collect();
	let mut Comps: Vec<(u8, Comp)> = Vec::new();
	let (mut W, mut H) = (0usize, 0usize);
	let mut Dri = 0usize;
	let mut Progressive = false;
	let Scan;
	let mut I = 2;
	let DataStart;
	loop {
		if I + 4 > Bytes.len() || Bytes[I] != 0xFF {
			return None;
		}
		let M = Bytes[I + 1];
		if M == 0xFF {
			I += 1;
			continue;
		}
		let Len = u16::from_be_bytes([Bytes[I + 2], Bytes[I + 3]]) as usize;
		if Len < 2 {
			return None;
		}
		let Seg = Bytes.get(I + 4..I + 2 + Len)?;
		match M {
			0xDB => {
				let mut J = 0;
				while J < Seg.len() {
					let (Pq, Tq) = (Seg[J] >> 4, (Seg[J] & 15) as usize);
					if Pq > 1 || Tq > 3 {
						return None;
					}
					let T = Seg.get(J + 1..J + 1 + if Pq == 0 { 64 } else { 128 })?;
					Qt[Tq][0] = if Pq == 0 { T[0] as i32 } else { u16::from_be_bytes([T[0], T[1]]) as i32 };
					J += 1 + T.len();
				}
			}
			0xC4 => {
				let mut J = 0;
				while J < Seg.len() {
					let (Tc, Th) = (Seg[J] >> 4, (Seg[J] & 15) as usize);
					if Tc > 1 || Th > 3 {
						return None;
					}
					let Counts = Seg.get(J + 1..J + 17)?;
					let Total: usize = Counts.iter().map(|&C| C as usize).sum();
					let Vals = Seg.get(J + 17..J + 17 + Total)?;
					let T = build(Counts, Vals)?;
					if Tc == 0 { DcTables[Th] = Some(T) } else { AcTables[Th] = Some(T) }
					J += 17 + Total;
				}
			}
			0xEE => {
				if Seg.starts_with(b"Adobe") && Seg.len() >= 12 && Seg[11] == 0 {
					return None;
				}
			}
			0xC0..=0xC2 => {
				if Seg.len() < 6 || Seg[0] != 8 || !Comps.is_empty() {
					return None;
				}
				Progressive = M == 0xC2;
				H = u16::from_be_bytes([Seg[1], Seg[2]]) as usize;
				W = u16::from_be_bytes([Seg[3], Seg[4]]) as usize;
				let N = Seg[5] as usize;
				if N > 4 {
					return None;
				}
				for C in 0..N {
					let b = Seg.get(6 + C * 3..9 + C * 3)?;
					Comps.push((b[0], Comp { h: (b[1] >> 4) as usize, v: (b[1] & 15) as usize, q: b[2] as i32, dc: 0, ac: 0 }));
				}
			}
			0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None,
			0xDD => Dri = u16::from_be_bytes([*Seg.first()?, *Seg.get(1)?]) as usize,
			0xDA => {
				let N = *Seg.first()? as usize;
				if N != Comps.len() {
					return None;
				}
				for C in 0..N {
					let (Id, T) = (*Seg.get(1 + C * 2)?, *Seg.get(2 + C * 2)?);
					let Comp = Comps.iter_mut().find(|(Cid, _)| *Cid == Id)?;
					Comp.1.dc = (T >> 4) as usize & 3;
					Comp.1.ac = (T & 15) as usize & 3;
				}
				let Tail = Seg.get(1 + N * 2..1 + N * 2 + 3)?;
				Scan = [Tail[0], Tail[1], Tail[2] >> 4, Tail[2] & 15];
				DataStart = I + 2 + Len;
				break;
			}
			_ => {}
		}
		I += 2 + Len;
	}
	if W == 0 || H == 0 || !(Comps.len() == 1 || Comps.len() == 3) {
		return None;
	}
	if Comps.len() == 3 && Comps[0].0 == b'R' && Comps[1].0 == b'G' && Comps[2].0 == b'B' {
		return None;
	}
	if Comps.iter().any(|(_, C)| C.h == 0 || C.v == 0 || C.h > 4 || C.v > 4) {
		return None;
	}
	let mut Comps: Vec<Comp> = Comps.into_iter().map(|(_, C)| C).collect();
	if Comps.len() == 1 {
		Comps[0].h = 1;
		Comps[0].v = 1;
	}
	for C in Comps.iter_mut() {
		C.q = Qt[(C.q as usize) & 3][0];
	}
	let Hmax = Comps.iter().map(|C| C.h).max()?;
	let Vmax = Comps.iter().map(|C| C.v).max()?;
	let (Mcux, Mcuy) = (W.div_ceil(8 * Hmax), H.div_ceil(8 * Vmax));
	if Comps.iter().any(|C| Hmax % C.h != 0 || Vmax % C.v != 0) {
		return None;
	}
	let Total = Mcux * Mcuy;
	let PerMcu: usize = Comps.iter().map(|C| C.h * C.v).sum();
	if Total.checked_mul(PerMcu)? > 8 << 20 {
		return None;
	}
	if (Mcux * Hmax).max(Mcuy * Vmax) < Size as usize {
		return None;
	}
	for C in &Comps {
		DcTables[C.dc].as_ref()?;
		if !Progressive {
			AcTables[C.ac].as_ref()?;
		}
	}

	let (Bw0, Bh0) = (Mcux * Hmax, Mcuy * Vmax);
	let Long = Bw0.max(Bh0);
	let (Ow, Oh) = ((Bw0 * Size as usize / Long).clamp(1, Bw0), (Bh0 * Size as usize / Long).clamp(1, Bh0));

	if Progressive {
		if Scan[0] != 0 || Scan[1] != 0 || Scan[2] != 0 || Scan[3] > 4 {
			return None;
		}
		let Out = prog::dc_scan(&Bytes[DataStart..], &Comps, &DcTables, Mcux, Mcuy, PerMcu, Dri, Scan[3])?;
		let All = vec![true; Mcuy];
		let (Rgb, Bw, Bh) = planes_to_rgb(&Comps, &Out, Mcux, Mcuy, Hmax, Vmax, &All);
		return Some(DcJpeg { rgb: Rgb, bw: Bw, bh: Bh, ow: Ow, oh: Oh, segments_total: 1, segments_decoded: 1 });
	}

	let Data = &Bytes[DataStart..];
	let mut Starts = vec![0usize];
	if Dri > 0 {
		let mut J = 0;
		while let Some(K) = memchr::memchr(0xFF, &Data[J..]) {
			let At = J + K;
			match Data.get(At + 1) {
				Some(&(0xD0..=0xD7)) => {
					Starts.push(At + 2);
					J = At + 2;
				}
				Some(&0) | Some(&0xFF) => J = At + 1,
				_ => break,
			}
		}
	}
	let SegMcus = if Dri > 0 { Dri } else { Total };
	let Nseg = if Dri > 0 { Total.div_ceil(Dri) } else { 1 };
	if Starts.len() < Nseg {
		return None;
	}

	let OutRows = Oh;
	let mut Need = vec![!SkipRows; Nseg];
	let mut WantedMcuRows = vec![false; Mcuy];
	let BlockRows = Mcuy * Vmax;
	for J in 0..OutRows {
		WantedMcuRows[sample_row(J, OutRows, BlockRows) / Vmax] = true;
	}
	if SkipRows {
		for (S, N) in Need.iter_mut().enumerate() {
			let (A, b) = (S * SegMcus, ((S + 1) * SegMcus).min(Total));
			*N = (A / Mcux..=(b - 1) / Mcux).any(|r| WantedMcuRows[r]);
		}
	}
	let Decoded = Need.iter().filter(|&&N| N).count();

	let Dcs: Vec<&Huff> = Comps.iter().map(|C| DcTables[C.dc].as_ref().unwrap()).collect();
	let Acs: Vec<&Huff> = Comps.iter().map(|C| AcTables[C.ac].as_ref().unwrap()).collect();
	let SlotComp: Vec<usize> = Comps.iter().enumerate().flat_map(|(Ci, C)| std::iter::repeat_n(Ci, C.h * C.v)).collect();
	let Speculative = Dri == 0 && Threads > 1;
	let mut Out = if Speculative { spec::decode(Data, &SlotComp, &Dcs, &Acs, Total * PerMcu, Threads, Prep)? } else { vec![0i16; Total * PerMcu] };
	let DecodeSeg = |S: usize, Dst: &mut [i16]| {
		let End = if S + 1 < Starts.len() { Starts[S + 1] } else { Data.len() };
		let mut b = Bits { d: &Data[Starts[S]..End], pos: 0, buf: 0, n: 0 };
		let mut Pred = [0i32; 4];
		let Mcus = Dst.len() / PerMcu;
		let mut O = 0;
		for _ in 0..Mcus {
			for (Ci, C) in Comps.iter().enumerate() {
				for _ in 0..C.h * C.v {
					let S = b.decode(Dcs[Ci]) as u32 & 15;
					Pred[Ci] = Pred[Ci].wrapping_add(b.receive_extend(S));
					Dst[O] = Pred[Ci] as i16;
					O += 1;
					let mut K = 1;
					let Ac = Acs[Ci];
					while K < 64 {
						if b.n < 16 {
							b.fill();
						}
						let E = Ac.aclut[(b.buf >> (64 - AC_BITS)) as usize];
						if E != 0 {
							b.consume(E & 31);
							let Adv = (E >> 5) & 127;
							if Adv == 64 {
								break;
							}
							let Extra = (E >> 12) & 31;
							if Extra != 0 {
								if b.n < Extra {
									b.fill();
								}
								b.consume(Extra);
							}
							K += Adv as usize;
							continue;
						}
						let Rs = b.decode(Ac);
						let (r, Sz) = ((Rs >> 4) as usize, (Rs & 15) as u32);
						if Sz == 0 {
							if r == 15 {
								K += 16;
								continue;
							}
							break;
						}
						K += r;
						if b.n < Sz {
							b.fill();
						}
						b.consume(Sz);
						K += 1;
					}
				}
			}
		}
	};
	if !Speculative {
		let mut Chunks: Vec<(usize, &mut [i16])> = Out.chunks_mut(SegMcus * PerMcu).enumerate().filter(|(S, _)| Need[*S]).collect();
		let Threads = Threads.max(1).min(Chunks.len().max(1));
		if Threads == 1 {
			for (S, Dst) in Chunks.iter_mut() {
				DecodeSeg(*S, Dst);
			}
		} else {
			let Per = Chunks.len().div_ceil(Threads);
			std::thread::scope(|Sc| {
				for Group in Chunks.chunks_mut(Per) {
					let DecodeSeg = &DecodeSeg;
					Sc.spawn(move || {
						Prep();
						for (S, Dst) in Group.iter_mut() {
							DecodeSeg(*S, Dst);
						}
					});
				}
			});
		}
	}

	let (Rgb, Bw, Bh) = planes_to_rgb(&Comps, &Out, Mcux, Mcuy, Hmax, Vmax, &WantedMcuRows);
	Some(DcJpeg { rgb: Rgb, bw: Bw, bh: Bh, ow: Ow, oh: Oh, segments_total: Nseg, segments_decoded: Decoded })

}

#[allow(clippy::too_many_arguments)]
fn planes_to_rgb(Comps: &[Comp], Out: &[i16], Mcux: usize, Mcuy: usize, Hmax: usize, Vmax: usize, Wanted: &[bool]) -> (Vec<u8>, usize, usize) {

	let (Bw, Bh) = (Mcux * Hmax, Mcuy * Vmax);
	let PerMcu: usize = Comps.iter().map(|C| C.h * C.v).sum();
	let mut Rgb = vec![0u8; Bw * Bh * 3];
	let Avg = |V: i32, Q: i32| (V * Q) as f32 / 8.0 + 128.0;
	for My in 0..Mcuy {
		if !Wanted.get(My).copied().unwrap_or(false) {
			continue;
		}
		for Mx in 0..Mcux {
			let M = My * Mcux + Mx;
			let Base = M * PerMcu;
			let mut Off = 0;
			let mut Planes: [&[i16]; 3] = [&[], &[], &[]];
			for (Ci, C) in Comps.iter().enumerate() {
				Planes[Ci] = &Out[Base + Off..Base + Off + C.h * C.v];
				Off += C.h * C.v;
			}
			for By in 0..Vmax {
				for Bx in 0..Hmax {
					let Px = (My * Vmax + By) * Bw + Mx * Hmax + Bx;
					let Pick = |Ci: usize| {
						let C = &Comps[Ci];
						let (Cx, Cy) = (Bx * C.h / Hmax, By * C.v / Vmax);
						Avg(Planes[Ci][Cy * C.h + Cx] as i32, C.q)
					};
					let (r, G, b) = if Comps.len() == 1 {
						let Y = Pick(0);
						(Y, Y, Y)
					} else {
						let (Y, Cb, Cr) = (Pick(0), Pick(1) - 128.0, Pick(2) - 128.0);
						(Y + 1.402 * Cr, Y - 0.344136 * Cb - 0.714136 * Cr, Y + 1.772 * Cb)
					};
					Rgb[Px * 3] = r.clamp(0.0, 255.0) as u8;
					Rgb[Px * 3 + 1] = G.clamp(0.0, 255.0) as u8;
					Rgb[Px * 3 + 2] = b.clamp(0.0, 255.0) as u8;
				}
			}
		}
	}
	(Rgb, Bw, Bh)

}

mod prog {
	use super::{Bits, Comp, Huff};

	pub fn dc_scan(Data: &[u8], Comps: &[Comp], Dc: &[Option<Huff>], Mcux: usize, Mcuy: usize, PerMcu: usize, Dri: usize, Al: u8) -> Option<Vec<i16>> {

		let Total = Mcux * Mcuy;
		let mut Out = vec![0i16; Total * PerMcu];
		let mut Offs = [0usize; 4];
		for (Ci, C) in Comps.iter().enumerate() {
			Offs[Ci + 1] = Offs[Ci] + C.h * C.v;
		}
		let mut Starts = vec![0usize];
		if Dri > 0 {
			let mut J = 0;
			while let Some(K) = memchr::memchr(0xFF, &Data[J..]) {
				let At = J + K;
				match Data.get(At + 1) {
					Some(&(0xD0..=0xD7)) => {
						Starts.push(At + 2);
						J = At + 2;
					}
					Some(&0) | Some(&0xFF) => J = At + 1,
					_ => break,
				}
			}
		}
		let Tables: Vec<&Huff> = Comps.iter().map(|C| Dc[C.dc].as_ref()).collect::<Option<_>>()?;
		let mut M = 0usize;
		for (S, &From) in Starts.iter().enumerate() {
			let End = Starts.get(S + 1).copied().unwrap_or(Data.len());
			let mut b = Bits { d: Data.get(From..End)?, pos: 0, buf: 0, n: 0 };
			let mut Pred = [0i32; 4];
			let Here = if Dri > 0 { Dri.min(Total - M) } else { Total };
			for _ in 0..Here {
				let Base = M * PerMcu;
				for (Ci, C) in Comps.iter().enumerate() {
					for K in 0..C.h * C.v {
						let Sz = b.decode(Tables[Ci]) as u32 & 15;
						Pred[Ci] = Pred[Ci].wrapping_add(b.receive_extend(Sz));
						Out[Base + Offs[Ci] + K] = (Pred[Ci] << Al) as i16;
					}
				}
				M += 1;
			}
		}
		(M == Total).then_some(Out)

	}
}

mod spec {
	use super::{AC_BITS, Huff, LUT_BITS};

	#[derive(Clone, Copy)]
	struct Rec {
		bit: u64,
		slot: u8,
		diff: i16,
	}

	fn unstuff(Data: &[u8]) -> Vec<u8> {

		let mut Out = Vec::with_capacity(Data.len() + 16);
		let mut J = 0;
		while let Some(K) = memchr::memchr(0xFF, &Data[J..]) {
			Out.extend_from_slice(&Data[J..J + K + 1]);
			match Data.get(J + K + 1) {
				Some(0) => J = J + K + 2,
				_ => {
					Out.pop();
					break;
				}
			}
		}
		if memchr::memchr(0xFF, &Data[J..]).is_none() {
			Out.extend_from_slice(&Data[J..]);
		}
		Out.extend_from_slice(&[0; 512usize]);
		Out

	}

	struct Reader<'a> {
		d: &'a [u8],
		bit: u64,
	}

	impl Reader<'_> {
		#[inline(always)]
		fn peek(&self) -> u64 {

			let b = (self.bit >> 3) as usize;
			let W = u64::from_be_bytes(self.d[b..b + 8].try_into().unwrap());
			W << (self.bit & 7)

		}
		#[inline(always)]
		fn sym(&mut self, H: &Huff) -> u8 {

			let P = self.peek();
			let E = H.lut[(P >> (64 - LUT_BITS)) as usize];
			if E != 0 {
				self.bit += (E >> 8) as u64;
				return E as u8;
			}
			for Len in (LUT_BITS as usize + 1)..=16 {
				let Code = (P >> (64 - Len)) as i32;
				if Code <= H.maxcode[Len] {
					self.bit += Len as u64;
					return H.vals.get((H.valptr[Len] + Code - H.mincode[Len]) as usize).copied().unwrap_or(0);
				}
			}
			self.bit += 16;
			0

		}
		#[inline(always)]
		fn block(&mut self, Dc: &Huff, Ac: &Huff) -> i16 {

			let S = self.sym(Dc) as u32 & 15;
			let Diff = if S == 0 {
				0
			} else {
				let V = (self.peek() >> (64 - S)) as i32;
				self.bit += S as u64;
				if V < (1 << (S - 1)) { V - (1 << S) + 1 } else { V }
			};
			let mut K = 1;
			while K < 64 {
				let P = self.peek();
				let E = Ac.aclut[(P >> (64 - AC_BITS)) as usize];
				if E != 0 {
					self.bit += (E & 31) as u64 + ((E >> 12) & 31) as u64;
					let Adv = (E >> 5) & 127;
					if Adv == 64 {
						break;
					}
					K += Adv as usize;
					continue;
				}
				let Rs = self.sym(Ac);
				let (r, Sz) = ((Rs >> 4) as usize, (Rs & 15) as u64);
				if Sz == 0 {
					if r == 15 {
						K += 16;
						continue;
					}
					break;
				}
				self.bit += Sz;
				K += r + 1;
			}
			Diff as i16

		}
	}

	pub fn decode(Data: &[u8], SlotComp: &[usize], Dcs: &[&Huff], Acs: &[&Huff], Blocks: usize, Threads: usize, Prep: &(dyn Fn() + Sync)) -> Option<Vec<i16>> {

		let D = unstuff(Data);
		let bits = ((D.len() - 512usize) * 8) as u64;
		let PerMcu = SlotComp.len();
		let T = Threads.max(1);
		let Piece = bits.div_ceil(T as u64).div_ceil(8) * 8;
		let Start = |I: usize| (I as u64 * Piece).min(bits);

		let mut Own: Vec<(Vec<Rec>, u64, usize)> = Vec::new();
		std::thread::scope(|Sc| {
			let Hs: Vec<_> = (0..T)
				.map(|I| {
					let D = &D;
					Sc.spawn(move || {
						Prep();
						let (From, To) = (Start(I), Start(I + 1));
						let mut r = Reader { d: D, bit: From };
						let mut Slot = 0usize;
						let mut Recs = Vec::with_capacity(((To - From) / 40) as usize);
						while r.bit < To {
							let At = r.bit;
							let Ci = SlotComp[Slot];
							let Diff = r.block(Dcs[Ci], Acs[Ci]);
							Recs.push(Rec { bit: At, slot: Slot as u8, diff: Diff });
							Slot = (Slot + 1) % PerMcu;
						}
						(Recs, r.bit, Slot)
					})
				})
				.collect();
			Own = Hs.into_iter().map(|H| H.join().unwrap()).collect();
		});

		let mut Joins: Vec<(Vec<Rec>, Option<(usize, usize)>)> = Vec::new();
		std::thread::scope(|Sc| {
			let Hs: Vec<_> = (0..T)
				.map(|I| {
					let (D, Own) = (&D, &Own);
					Sc.spawn(move || {
						Prep();
						let (_, End, EndSlot) = &Own[I];
						let mut r = Reader { d: D, bit: *End };
						let mut Slot = *EndSlot;
						let mut Ext = Vec::new();
						let (mut K, mut J) = (I + 1, 0usize);
						loop {
							while K < T {
								let Recs = &Own[K].0;
								while J < Recs.len() && Recs[J].bit < r.bit {
									J += 1;
								}
								if J < Recs.len() {
									break;
								}
								K += 1;
								J = 0;
							}
							if K < T {
								let Rec = Own[K].0[J];
								if Rec.bit == r.bit && Rec.slot as usize == Slot {
									return (Ext, Some((K, J)));
								}
							}
							if r.bit >= bits {
								return (Ext, None);
							}
							let At = r.bit;
							let Ci = SlotComp[Slot];
							let Diff = r.block(Dcs[Ci], Acs[Ci]);
							Ext.push(Rec { bit: At, slot: Slot as u8, diff: Diff });
							Slot = (Slot + 1) % PerMcu;
						}
					})
				})
				.collect();
			Joins = Hs.into_iter().map(|H| H.join().unwrap()).collect();
		});

		let mut Out = Vec::with_capacity(Blocks);
		let mut Pred = [0i32; 4];
		let (mut I, mut From) = (0usize, 0usize);
		loop {
			for Rec in Own[I].0[From..].iter().chain(Joins[I].0.iter()) {
				if Out.len() == Blocks {
					break;
				}
				let Slot = Out.len() % PerMcu;
				if Rec.slot as usize != Slot {
					return None;
				}
				let Ci = SlotComp[Slot];
				Pred[Ci] = Pred[Ci].wrapping_add(Rec.diff as i32);
				Out.push(Pred[Ci] as i16);
			}
			match Joins[I].1 {
				Some((K, J)) if Out.len() < Blocks => {
					I = K;
					From = J;
				}
				_ => break,
			}
		}
		(Out.len() == Blocks).then_some(Out)

	}
}

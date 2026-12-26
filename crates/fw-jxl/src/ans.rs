use crate::bits::{BitWriter, ceil_log2};

const ALPHA: usize = 1 << 6usize;
const LOG_BUCKET: usize = 12 - 6usize;
const SUM: u32 = 1 << 12;

#[derive(Clone, Copy, Debug)]
pub struct Token {
	pub ctx: u32,
	pub val: u32,
}

#[inline(always)]
pub fn split_value(V: u32) -> (u32, u32, u32) {
	if V < 16 {
		(V, 0, 0)
	} else {
		let N = 31 - V.leading_zeros();
		let Nbits = N - 2;
		(16 + ((N - 4) << 2) + ((V >> Nbits) & 3), Nbits, V & ((1 << Nbits) - 1))
	}
}

fn xlogx_table() -> &'static [f32] {

	use std::sync::OnceLock;
	static T: OnceLock<Vec<f32>> = OnceLock::new();
	T.get_or_init(|| (0..8192u32).map(|C| if C == 0 { 0.0 } else { C as f32 * (C as f32).log2() }).collect())

}

#[inline(always)]
fn xlogx(t: &[f32], C: u32) -> f32 {
	if (C as usize) < t.len() { t[C as usize] } else { C as f32 * (C as f32).log2() }
}

fn entropy_bits(t: &[f32], Counts: &[u32; ALPHA]) -> f32 {

	let mut Total = 0u32;
	let mut S = 0.0;
	for &C in Counts {
		Total += C;
		S += xlogx(t, C);
	}
	xlogx(t, Total) - S

}

fn merged_bits(t: &[f32], A: &[u32; ALPHA], B: &[u32; ALPHA], N: usize) -> f32 {

	let mut Total = 0u32;
	let mut S = 0.0;
	for K in 0..N {
		let C = A[K] + B[K];
		Total += C;
		S += xlogx(t, C);
	}
	xlogx(t, Total) - S

}

fn num_symbols(Counts: &[u32; ALPHA]) -> u32 {
	Counts.iter().filter(|&&C| C > 0).count() as u32
}

#[derive(Clone, Debug)]
enum Form {
	Single(u8),
	Two(u8, u8, u16),
	Complex { shift: u32, alphabet: usize, omit: usize, omit_class: u32 },
}

#[derive(Clone)]
struct ClusterCode {
	dist: [u16; ALPHA],
	form: Form,
	inv_start: [u16; ALPHA],
	inv: Vec<u16>,
	recip: [u64; ALPHA],
}

pub struct Codes {
	context_map: Vec<u8>,
	clusters: Vec<ClusterCode>,
}

fn normalize(Counts: &[u32; ALPHA]) -> [u16; ALPHA] {

	let Total: u64 = Counts.iter().map(|&C| C as u64).sum();
	let mut D = [0u16; ALPHA];
	let mut Sum = 0i32;
	for I in 0..ALPHA {
		if Counts[I] > 0 {
			let V = ((Counts[I] as u64 * SUM as u64 + Total / 2) / Total).max(1) as u16;
			D[I] = V;
			Sum += V as i32;
		}
	}
	let mut Diff = SUM as i32 - Sum;
	while Diff != 0 {
		let mut B = 0;
		for I in 0..ALPHA {
			if D[I] > D[B] {
				B = I;
			}
		}
		let Take = if Diff > 0 { Diff } else { -((D[B] as i32 - 1).min(-Diff)) };
		D[B] = (D[B] as i32 + Take) as u16;
		Diff -= Take;
		if Take == 0 {
			break;
		}
	}
	D

}

fn class_of(D: u16) -> u32 {
	if D == 0 { 0 } else if D == 1 { 1 } else { 16 - D.leading_zeros() }
}

fn mantissa_bits(Class: u32, Shift: u32) -> u32 {

	let Zeros = Class as i32 - 1;
	(Shift as i32 - ((12 - Zeros) >> 1)).clamp(0, Zeros) as u32

}

fn quantize(Dist: &[u16; ALPHA], Shift: u32) -> Option<([u16; ALPHA], usize, u32)> {

	let mut Q = *Dist;
	let mut Omit = usize::MAX;
	let mut OmitClass = 0;
	for I in 0..ALPHA {
		let C = class_of(Q[I]);
		if C > 1 {
			let Keep = mantissa_bits(C, Shift);
			let drop = (C - 1) - Keep;
			Q[I] = (Q[I] >> drop) << drop;
		}
		if C > OmitClass {
			OmitClass = C;
			Omit = I;
		}
	}
	if Omit == usize::MAX {
		return None;
	}
	let Others: u32 = Q.iter().enumerate().filter(|&(I, _)| I != Omit).map(|(_, &V)| V as u32).sum();
	if Others >= SUM {
		return None;
	}
	Q[Omit] = (SUM - Others) as u16;
	Some((Q, Omit, OmitClass))

}

fn complex_header_bits(Q: &[u16; ALPHA], Shift: u32, Alphabet: usize, Omit: usize, OmitClass: u32) -> u32 {

	let Len = shift_len(Shift);
	let mut Bits = Len + if Len < 3 { 1 } else { 0 } + Len;
	Bits += u8_bits(Alphabet as u32 - 3);
	for (I, &V) in Q.iter().enumerate().take(Alphabet) {
		let C = if I == Omit { OmitClass } else { class_of(V) };
		Bits += PREFIX_CODES[C as usize].1;
		if I != Omit && C > 1 {
			Bits += mantissa_bits(C, Shift);
		}
	}
	Bits

}

fn shift_len(Shift: u32) -> u32 {
	match Shift {
		0 => 0,
		1..=2 => 1,
		3..=6 => 2,
		_ => 3,
	}
}

fn u8_bits(V: u32) -> u32 {
	if V == 0 { 1 } else { 1 + 3 + (31 - V.leading_zeros()) }
}

fn put_u8(Bw: &mut BitWriter, V: u32) {
	if V == 0 {
		Bw.put(0, 1);
	} else {
		let N = 31 - V.leading_zeros();
		Bw.put(1, 1);
		Bw.put(N as u64, 3);
		Bw.put((V - (1 << N)) as u64, N);
	}
}

const PREFIX_CODES: [(u32, u32); 14] = [
	(17, 5),
	(11, 4),
	(15, 4),
	(3, 4),
	(9, 4),
	(7, 4),
	(4, 3),
	(2, 3),
	(5, 3),
	(6, 3),
	(0, 3),
	(33, 6),
	(1, 7),
	(65, 7),
];

impl ClusterCode {
	fn new(Counts: &[u32; ALPHA]) -> ClusterCode {

		let Nsym = num_symbols(Counts);
		let MaxSym = Counts.iter().rposition(|&C| C > 0).unwrap_or(0);
		let mut Dist = [0u16; ALPHA];
		let Form;
		if Nsym <= 1 {
			Dist[MaxSym] = SUM as u16;
			Form = Form::Single(MaxSym as u8);
		} else if Nsym == 2 {
			let First = Counts.iter().position(|&C| C > 0).unwrap();
			let Total = Counts[First] + Counts[MaxSym];
			let P = ((Counts[First] as u64 * SUM as u64 + Total as u64 / 2) / Total as u64).clamp(1, SUM as u64 - 1) as u16;
			Dist[First] = P;
			Dist[MaxSym] = SUM as u16 - P;
			Form = Form::Two(First as u8, MaxSym as u8, P);
		} else {
			let Norm = normalize(Counts);
			let Alphabet = MaxSym + 1;
			let mut Best: Option<(f32, u32, [u16; ALPHA], usize, u32)> = None;
			let t = xlogx_table();
			for Shift in 0..=13u32 {
				let Some((Q, Omit, OmitClass)) = quantize(&Norm, Shift) else { continue };
				let mut Bits = complex_header_bits(&Q, Shift, Alphabet.max(3), Omit, OmitClass) as f32;
				for I in 0..ALPHA {
					if Counts[I] > 0 {
						Bits += Counts[I] as f32 * (12.0 - xlogx(t, Q[I] as u32) / Q[I] as f32);
					}
				}
				if Best.as_ref().is_none_or(|B| Bits < B.0) {
					Best = Some((Bits, Shift, Q, Omit, OmitClass));
				}
			}
			let (_, Shift, Q, Omit, OmitClass) = Best.expect("some shift always works");
			Dist = Q;
			Form = Form::Complex { shift: Shift, alphabet: Alphabet.max(3), omit: Omit, omit_class: OmitClass };
		}
		let mut Recip = [0u64; ALPHA];
		for (R, &D) in Recip.iter_mut().zip(Dist.iter()) {
			if D > 0 {
				let L = 32 - (D as u32 - 1).leading_zeros();
				*R = ((1u128 << (32 + L)) / D as u128) as u64 + 1;
			}
		}
		let mut C = ClusterCode { dist: Dist, form: Form, inv_start: [0; ALPHA], inv: Vec::new(), recip: Recip };
		C.build_inverse();
		C

	}

	fn build_inverse(&mut self) {

		if let Form::Single(_) = self.form {
			return;
		}
		#[derive(Clone, Copy, Default)]
		struct B {
			dist: u16,
			alias_symbol: u16,
			alias_offset: u16,
			alias_cutoff: u16,
		}
		let BucketSize = 1u16 << LOG_BUCKET;
		let mut B = [B::default(); ALPHA];
		for I in 0..ALPHA {
			B[I] = B { dist: self.dist[I], alias_symbol: I as u16, alias_offset: 0, alias_cutoff: self.dist[I] };
		}
		let mut Under = Vec::new();
		let mut Over = Vec::new();
		for (I, X) in B.iter().enumerate() {
			match X.dist.cmp(&BucketSize) {
				std::cmp::Ordering::Less => Under.push(I),
				std::cmp::Ordering::Greater => Over.push(I),
				_ => {}
			}
		}
		while !Under.is_empty() && !Over.is_empty() {
			let O = Over.pop().unwrap();
			let U = Under.pop().unwrap();
			let By = BucketSize - B[U].alias_cutoff;
			B[O].alias_cutoff -= By;
			B[U].alias_symbol = O as u16;
			B[U].alias_offset = B[O].alias_cutoff;
			match B[O].alias_cutoff.cmp(&BucketSize) {
				std::cmp::Ordering::Less => Under.push(O),
				std::cmp::Ordering::Greater => Over.push(O),
				_ => {}
			}
		}
		let mut Start = 0u16;
		for S in 0..ALPHA {
			self.inv_start[S] = Start;
			Start += self.dist[S];
		}
		self.inv = vec![0; SUM as usize];
		for Idx in 0..SUM as usize {
			let I = Idx >> LOG_BUCKET;
			let Pos = (Idx & (BucketSize as usize - 1)) as u16;
			let (Sym, Off) = if B[I].alias_cutoff == BucketSize || Pos < B[I].alias_cutoff {
				(I, Pos)
			} else {
				(B[I].alias_symbol as usize, B[I].alias_offset - B[I].alias_cutoff + Pos)
			};
			debug_assert!(Off < self.dist[Sym]);
			self.inv[(self.inv_start[Sym] + Off) as usize] = Idx as u16;
		}

	}

	fn write(&self, Bw: &mut BitWriter) {
		match &self.form {
			Form::Single(S) => {
				Bw.put(0b01, 2);
				put_u8(Bw, *S as u32);
			}
			Form::Two(A, B, P) => {
				Bw.put(0b11, 2);
				put_u8(Bw, *A as u32);
				put_u8(Bw, *B as u32);
				Bw.put(*P as u64, 12);
			}
			Form::Complex { shift: Shift, alphabet: Alphabet, omit: Omit, omit_class: OmitClass } => {
				let (Omit, OmitClass) = (*Omit, *OmitClass);
				Bw.put(0, 2);
				let Len = shift_len(*Shift);
				for _ in 0..Len {
					Bw.put(1, 1);
				}
				if Len < 3 {
					Bw.put(0, 1);
				}
				Bw.put((*Shift - ((1 << Len) - 1)) as u64, Len);
				put_u8(Bw, *Alphabet as u32 - 3);
				for I in 0..*Alphabet {
					let C = if I == Omit { OmitClass } else { class_of(self.dist[I]) };
					let (Code, N) = PREFIX_CODES[C as usize];
					Bw.put(Code as u64, N);
				}
				for I in 0..*Alphabet {
					let C = class_of(self.dist[I]);
					if I != Omit && C > 1 {
						let Keep = mantissa_bits(C, *Shift);
						let drop = (C - 1) - Keep;
						let M = (self.dist[I] >> drop) & ((1 << Keep) - 1);
						Bw.put(M as u64, Keep);
					}
				}
			}
		}
	}
}

pub fn build_codes(NumContexts: usize, Streams: &[&[Token]]) -> Codes {

	let t = xlogx_table();
	let mut Slot = vec![u16::MAX; NumContexts];
	let mut Used: Vec<(usize, [u32; ALPHA])> = Vec::new();
	for S in Streams {
		for Tok in S.iter() {
			let C = Tok.ctx as usize;
			let K = split_value(Tok.val).0 as usize;
			debug_assert!(K < ALPHA, "token {K} out of the alphabet");
			let K = K.min(ALPHA - 1);
			if Slot[C] == u16::MAX {
				Slot[C] = Used.len() as u16;
				Used.push((C, [0; ALPHA]));
			}
			Used[Slot[C] as usize].1[K] += 1;
		}
	}
	if Used.is_empty() {
		Used.push((0, {
			let mut C = [0; ALPHA];
			C[0] = 1;
			C
		}));
	}
	let mut Order: Vec<usize> = (0..Used.len()).collect();
	Order.sort_by_key(|&I| std::cmp::Reverse(Used[I].1.iter().sum::<u32>()));
	let mut Clusters: Vec<[u32; ALPHA]> = Vec::new();
	let mut ClusterEnt: Vec<f32> = Vec::new();
	let mut Assign = vec![0usize; Used.len()];
	let mut ClusterHi: Vec<usize> = Vec::new();
	for &I in &Order {
		let H = &Used[I].1;
		let Hi = H.iter().rposition(|&C| C > 0).map_or(1, |P| P + 1);
		let Own = entropy_bits(t, H);
		let Header = 24.0 + 5.0 * num_symbols(H) as f32;
		let mut Best = (f32::MAX, usize::MAX);
		for (J, C) in Clusters.iter().enumerate() {
			let Inc = merged_bits(t, C, H, Hi.max(ClusterHi[J])) - ClusterEnt[J] - Own;
			if Inc < Best.0 {
				Best = (Inc, J);
			}
		}
		if Best.1 != usize::MAX && (Best.0 < Header || Clusters.len() >= 250) {
			let J = Best.1;
			for K in 0..Hi {
				Clusters[J][K] += H[K];
			}
			ClusterHi[J] = ClusterHi[J].max(Hi);
			ClusterEnt[J] = entropy_bits(t, &Clusters[J]);
			Assign[I] = J;
		} else {
			Clusters.push(*H);
			ClusterEnt.push(Own);
			ClusterHi.push(Hi);
			Assign[I] = Clusters.len() - 1;
		}
	}
	let mut ContextMap = vec![0u8; NumContexts];
	let mut Filled = vec![false; NumContexts];
	for (I, (C, _)) in Used.iter().enumerate() {
		ContextMap[*C] = Assign[I] as u8;
		Filled[*C] = true;
	}
	let mut Prev = None;
	for C in 0..NumContexts {
		if Filled[C] {
			Prev = Some(ContextMap[C]);
		} else if let Some(P) = Prev {
			ContextMap[C] = P;
		}
	}
	if let Some(First) = Filled.iter().position(|&F| F) {
		for C in 0..First {
			ContextMap[C] = ContextMap[First];
		}
	}
	let Clusters = Clusters.iter().map(ClusterCode::new).collect();
	Codes { context_map: ContextMap, clusters: Clusters }

}

impl Codes {
	pub fn write_header(&self, Bw: &mut BitWriter) {

		Bw.put(0, 1);
		if self.context_map.len() > 1 {
			write_context_map(Bw, &self.context_map, self.clusters.len());
		}
		Bw.put(0, 1);
		Bw.put((6usize - 5) as u64, 2);
		for _ in &self.clusters {
			Bw.put(4, ceil_log2(6usize + 1));
			Bw.put(2, ceil_log2(5));
			Bw.put(0, ceil_log2(3));
		}
		for C in &self.clusters {
			C.write(Bw);
		}

	}

	pub fn write_stream(&self, Bw: &mut BitWriter, Tokens: &[Token]) {

		const NONE: u32 = 1 << 16;
		let mut Words = vec![NONE; Tokens.len()];
		let mut State: u32 = 0x13_0000u32;
		for (I, Tok) in Tokens.iter().enumerate().rev() {
			let (Sym, _, _) = split_value(Tok.val);
			let C = &self.clusters[self.context_map[Tok.ctx as usize] as usize];
			if let Form::Single(_) = C.form {
				continue;
			}
			let F = C.dist[Sym as usize] as u32;
			debug_assert!(F > 0, "symbol {Sym} has no probability");
			if (State as u64) >= ((F as u64) << 20) {
				Words[I] = State & 0xffff;
				State >>= 16;
			}
			let L = 32 - (F - 1).leading_zeros();
			let Q = ((State as u64 * C.recip[Sym as usize]) >> (32 + L)) as u32;
			let R = State - Q * F;
			debug_assert_eq!(Q, State / F);
			State = (Q << 12) + C.inv[(C.inv_start[Sym as usize] as u32 + R) as usize] as u32;
		}
		Bw.put(State as u64, 32);
		for (I, Tok) in Tokens.iter().enumerate() {
			if Words[I] != NONE {
				Bw.put(Words[I] as u64, 16);
			}
			let (_, N, Bits) = split_value(Tok.val);
			if N > 0 {
				Bw.put(Bits as u64, N);
			}
		}

	}
}

fn move_to_front(Map: &[u8]) -> Vec<u8> {

	let mut Mtf: Vec<u8> = (0..=255).collect();
	Map.iter()
		.map(|&V| {
			let I = Mtf.iter().position(|&X| X == V).unwrap();
			Mtf.remove(I);
			Mtf.insert(0, V);
			I as u8
		})
		.collect()

}

pub fn write_context_map(Bw: &mut BitWriter, Map: &[u8], NumClusters: usize) {

	if NumClusters == 1 {
		Bw.put(1, 1);
		Bw.put(0, 2);
		return;
	}
	let BitsPer = ceil_log2(NumClusters);
	let SimpleCost = 3 + Map.len() as u32 * BitsPer;
	let mut Best: Option<BitWriter> = None;
	for Mtf in [false, true] {
		let Vals: Vec<u8> = if Mtf { move_to_front(Map) } else { Map.to_vec() };
		let Toks: Vec<Token> = Vals.iter().map(|&V| Token { ctx: 0, val: V as u32 }).collect();
		let Codes = build_codes(1, &[&Toks]);
		let mut W = BitWriter::new();
		W.put(0, 1);
		W.put(Mtf as u64, 1);
		Codes.write_header(&mut W);
		Codes.write_stream(&mut W, &Toks);
		if Best.as_ref().is_none_or(|B| W.bit_len() < B.bit_len()) {
			Best = Some(W);
		}
	}
	let Best = Best.unwrap();
	if BitsPer <= 3 && SimpleCost <= Best.bit_len() as u32 {
		Bw.put(1, 1);
		Bw.put(BitsPer as u64, 2);
		for &V in Map {
			Bw.put(V as u64, BitsPer);
		}
	} else {
		Bw.append(&Best);
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn join(Token: u32, Nbits: u32, Bits: u32) -> u32 {
		if Token < 16 {
			Token
		} else {
			let Hi = (Token & 3) | 4;
			let N = ((Token - 16) >> 2) + 2;
			assert_eq!(N, Nbits);
			(Hi << N) | Bits
		}
	}

	#[test]
	fn values_split_into_tokens_and_back() {
		for V in (0..70000u32).chain([1 << 20, u32::MAX >> 1]) {
			let (t, N, B) = split_value(V);
			assert_eq!(join(t, N, B), V);
			if V < 65536 {
				assert!(t < 64, "{V} needs token {t}");
			}
		}
	}

	#[test]
	fn distributions_add_up_to_4096_with_each_symbol_kept() {

		let mut Counts = [0u32; ALPHA];
		for (I, C) in Counts.iter_mut().enumerate().take(40) {
			*C = 1 + (I as u32 * I as u32) % 97;
		}
		Counts[39] = 100_000;
		let Code = ClusterCode::new(&Counts);
		assert_eq!(Code.dist.iter().map(|&d| d as u32).sum::<u32>(), SUM);
		assert!(Counts.iter().zip(Code.dist.iter()).all(|(&C, &d)| C == 0 || d > 0));

	}

	#[test]
	fn the_inverse_alias_table_covers_every_slot_once() {

		let mut Counts = [0u32; ALPHA];
		Counts[0] = 700;
		Counts[1] = 200;
		Counts[5] = 90;
		Counts[17] = 9;
		Counts[40] = 1;
		let Code = ClusterCode::new(&Counts);
		let mut Seen = vec![false; SUM as usize];
		for &Slot in &Code.inv {
			assert!(!Seen[Slot as usize], "slot {Slot} used twice");
			Seen[Slot as usize] = true;
		}
		assert!(Seen.iter().all(|&s| s));

	}
}

#[derive(Default, Clone)]
pub struct BitWriter {
	buf: Vec<u8>,
	acc: u64,
	nbits: u32,
}

impl BitWriter {
	pub fn new() -> Self {
		Self::default()
	}

	#[inline]
	pub fn put(&mut self, V: u64, N: u32) {

		debug_assert!(N <= 32 && (N == 0 || V >> N == 0), "value {V} does not fit {N} bits");
		self.acc |= V << self.nbits;
		self.nbits += N;
		if self.nbits >= 32 {
			self.buf.extend_from_slice(&(self.acc as u32).to_le_bytes());
			self.acc >>= 32;
			self.nbits -= 32;
		}

	}

	pub fn bit_len(&self) -> usize {
		self.buf.len() * 8 + self.nbits as usize
	}

	pub fn align(&mut self) {

		let Pad = (8 - self.nbits % 8) % 8;
		self.put(0, Pad);

	}

	pub fn finish(mut self) -> Vec<u8> {

		self.align();
		while self.nbits > 0 {
			self.buf.push(self.acc as u8);
			self.acc >>= 8;
			self.nbits = self.nbits.saturating_sub(8);
		}
		self.buf

	}

	pub fn append(&mut self, Other: &BitWriter) {

		for &B in &Other.buf {
			self.put(B as u64, 8);
		}
		let mut Acc = Other.acc;
		let mut N = Other.nbits;
		while N > 0 {
			let K = N.min(16);
			self.put(Acc & ((1 << K) - 1), K);
			Acc >>= K;
			N -= K;
		}

	}
}

pub enum U32Form {
	Bits(u32),
	BitsOffset(u32, u32),
}

pub fn put_u32(Bw: &mut BitWriter, V: u32, Forms: [U32Form; 4]) {

	for (Sel, F) in Forms.iter().enumerate() {
		match *F {
			U32Form::Bits(N) if N >= 32 || V >> N == 0 => {
				Bw.put(Sel as u64, 2);
				Bw.put(V as u64, N);
				return;
			}
			U32Form::BitsOffset(N, Off) if V >= Off && (N >= 32 || (V - Off) >> N == 0) => {
				Bw.put(Sel as u64, 2);
				Bw.put((V - Off) as u64, N);
				return;
			}
			_ => {}
		}
	}
	panic!("u32 {V} fits none of the forms");

}

pub fn f16_bits(V: f32) -> u16 {

	if V == 0.0 {
		return 0;
	}
	let Sign = if V < 0.0 { 0x8000u16 } else { 0 };
	let B = V.abs().to_bits();
	let Exp = ((B >> 23) & 0xff) as i32 - 127 + 15;
	debug_assert!((1..31).contains(&Exp), "{V} is out of the 16-bit float's normal range");
	let Man = B & 0x7f_ffff;
	let Rounded = ((Exp as u32) << 10) + ((Man + 0x1000) >> 13);
	Sign | Rounded as u16

}

pub fn f16_value(Bits: u16) -> f32 {

	let Exp = ((Bits >> 10) & 0x1f) as i32;
	if Exp == 0 {
		return 0.0;
	}
	let Man = (Bits & 0x3ff) as f32;
	let V = (1.0 + Man / 1024.0) * 2f32.powi(Exp - 15);
	if Bits & 0x8000 != 0 { -V } else { V }

}

pub fn ceil_log2(V: usize) -> u32 {
	if V <= 1 { 0 } else { usize::BITS - (V - 1).leading_zeros() }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn bits_come_out_least_significant_first() {

		let mut W = BitWriter::new();
		W.put(0b101, 3);
		W.put(0xff, 8);
		W.put(1, 1);
		W.align();
		assert_eq!(W.finish(), vec![0b1111_1101, 0b0000_1111]);

	}

	#[test]
	fn appending_keeps_the_bits() {

		let mut A = BitWriter::new();
		A.put(0b11, 2);
		let mut B = BitWriter::new();
		for I in 0..70 {
			B.put(I % 2, 1);
		}
		A.append(&B);
		let mut Direct = BitWriter::new();
		Direct.put(0b11, 2);
		for I in 0..70 {
			Direct.put(I % 2, 1);
		}
		assert_eq!(A.finish(), Direct.finish());

	}

	#[test]
	fn sixteen_bit_floats_round_trip() {
		for V in [0.0f32, 1.0, -1.0, 0.25, 3150.0 / 64.0, -0.4, 84.0, 0.0078125] {
			let Back = f16_value(f16_bits(V));
			assert!((Back - V).abs() <= V.abs() * 1e-3, "{V} came back as {Back}");
		}
	}

	#[test]
	fn u32_forms_pick_the_first_that_fits() {

		let mut W = BitWriter::new();
		put_u32(&mut W, 5, [U32Form::Bits(2), U32Form::BitsOffset(4, 4), U32Form::Bits(8), U32Form::Bits(30)]);
		assert_eq!(W.finish(), vec![0b0000_0101]);

	}
}

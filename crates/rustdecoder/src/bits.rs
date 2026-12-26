use crate::{Error, Result};

pub struct BitReader<'a> {
	data: &'a [u8],
	pos: usize,
	trace: Option<Vec<(String, i64)>>,
}

impl<'a> BitReader<'a> {
	pub fn new(Rbsp: &'a [u8]) -> Self {
		Self { data: Rbsp, pos: 0, trace: None }
	}

	pub fn traced(Rbsp: &'a [u8]) -> Self {
		Self { data: Rbsp, pos: 0, trace: Some(Vec::new()) }
	}

	pub fn take_trace(&mut self) -> Vec<(String, i64)> {
		self.trace.take().unwrap_or_default()
	}

	pub fn tracing(&self) -> bool {
		self.trace.is_some()
	}

	pub fn note(&mut self, Name: String, V: i64) {
		if let Some(T) = &mut self.trace {
			T.push((Name, V));
		}
	}

	pub fn bits_left(&self) -> usize {
		(self.data.len() * 8).saturating_sub(self.pos)
	}

	pub fn position(&self) -> usize {
		self.pos
	}

	pub fn byte_aligned(&self) -> bool {
		self.pos % 8 == 0
	}

	pub fn bits(&mut self, N: u32) -> Result<u32> {

		debug_assert!(N <= 32);
		if N == 0 {
			return Ok(0);
		}
		if self.bits_left() < N as usize {
			return Err(Error::Invalid("bitstream cut short"));
		}
		let mut V = 0u64;
		let mut Need = N as usize;
		while Need > 0 {
			let Byte = self.data[self.pos / 8];
			let Off = self.pos % 8;
			let Take = (8 - Off).min(Need);
			let Chunk = (Byte >> (8 - Off - Take)) & ((1u16 << Take) - 1) as u8;
			V = (V << Take) | Chunk as u64;
			self.pos += Take;
			Need -= Take;
		}
		Ok(V as u32)

	}

	pub fn skip(&mut self, N: usize) -> Result<()> {

		if self.bits_left() < N {
			return Err(Error::Invalid("bitstream cut short"));
		}
		self.pos += N;
		Ok(())

	}

	pub fn flag(&mut self) -> Result<bool> {
		Ok(self.bits(1)? == 1)
	}

	pub fn ue(&mut self) -> Result<u32> {

		let mut Zeros = 0u32;
		while !self.flag()? {
			Zeros += 1;
			if Zeros > 31 {
				return Err(Error::Invalid("Exp-Golomb code too long"));
			}
		}
		if Zeros == 0 {
			return Ok(0);
		}
		let Rest = self.bits(Zeros)? as u64;
		Ok(((1u64 << Zeros) - 1 + Rest) as u32)

	}

	pub fn se(&mut self) -> Result<i32> {

		let K = self.ue()? as i64;
		Ok(if K % 2 == 1 { (K + 1) / 2 } else { -(K / 2) } as i32)

	}

	pub fn more_rbsp_data(&self) -> bool {

		let Total = self.data.len() * 8;
		if self.pos >= Total {
			return false;
		}
		let Some(Last) = self.data.iter().rposition(|&B| B != 0) else { return false };
		let Stop = Last * 8 + 7 - self.data[Last].trailing_zeros() as usize;
		self.pos < Stop

	}
}

#[macro_export]
macro_rules! r {
	($b:expr, u $n:expr, $($name:tt)+) => {{
		let v = $b.bits($n)?;
		if $b.tracing() { $b.note(format!($($name)+), v as i64); }
		v
	}};
	($b:expr, ue, $($name:tt)+) => {{
		let v = $b.ue()?;
		if $b.tracing() { $b.note(format!($($name)+), v as i64); }
		v
	}};
	($b:expr, se, $($name:tt)+) => {{
		let v = $b.se()?;
		if $b.tracing() { $b.note(format!($($name)+), v as i64); }
		v
	}};
	($b:expr, flag, $($name:tt)+) => {{
		let v = $b.flag()?;
		if $b.tracing() { $b.note(format!($($name)+), v as i64); }
		v
	}};
}

#[cfg(test)]
mod tests {
	use super::BitReader;

	#[test]
	fn fields_and_exp_golomb() {

		let Data = [0b1011_0100, 0b1100_1000, 0b0101_0000];
		let mut B = BitReader::new(&Data);
		assert_eq!(B.bits(3).unwrap(), 0b101);
		assert_eq!(B.ue().unwrap(), 0);
		assert_eq!(B.ue().unwrap(), 1);
		assert_eq!(B.ue().unwrap(), 2);
		assert_eq!(B.ue().unwrap(), 3);
		assert_eq!(B.se().unwrap(), -2);
		assert!(B.bits(8).is_err());

	}

	#[test]
	fn wide_fields_cross_bytes() {

		let Data = [0x12, 0x34, 0x56, 0x78, 0x9a];
		let mut B = BitReader::new(&Data);
		B.skip(4).unwrap();
		assert_eq!(B.bits(32).unwrap(), 0x2345_6789);

	}

	#[test]
	fn more_data_stops_at_the_stop_bit() {

		let Data = [0b1100_0000];
		let mut B = BitReader::new(&Data);
		assert!(B.more_rbsp_data());
		B.flag().unwrap();
		assert!(!B.more_rbsp_data());

	}
}

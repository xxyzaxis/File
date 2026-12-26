pub(crate) fn slice_at(B: &[u8], Off: usize, Len: usize) -> Option<&[u8]> {
	B.get(Off..Off.checked_add(Len)?)
}

pub(crate) fn u32_at(B: &[u8], Off: usize) -> Option<u32> {

	let S = slice_at(B, Off, 4)?;
	Some(u32::from_le_bytes([S[0], S[1], S[2], S[3]]))

}

pub(crate) fn i32_at(B: &[u8], Off: usize) -> Option<i32> {
	u32_at(B, Off).map(|V| V as i32)
}

pub(crate) fn i64_at(B: &[u8], Off: usize) -> Option<i64> {

	let S = slice_at(B, Off, 8)?;
	Some(i64::from_le_bytes([S[0], S[1], S[2], S[3], S[4], S[5], S[6], S[7]]))

}

pub(crate) fn array16_at(B: &[u8], Off: usize) -> Option<[u8; 16]> {

	let S = slice_at(B, Off, 16)?;
	let mut a = [0u8; 16];
	a.copy_from_slice(S);
	Some(a)

}

pub(crate) fn wide_field(B: &[u8], Off: usize, MaxUnits: usize) -> String {

	let Avail = B.len().saturating_sub(Off) / 2;
	let mut N = Avail.min(MaxUnits);
	if N == MaxUnits {
		N -= 1;
	}
	let mut Units = Vec::with_capacity(N);
	for I in 0..N {
		let O = Off + I * 2;
		let U = u16::from_le_bytes([B[O], B[O + 1]]);
		if U == 0 {
			break;
		}
		Units.push(U);
	}
	String::from_utf16_lossy(&Units)

}

pub(crate) fn set_u32(Buf: &mut [u8], Off: usize, V: u32) {
	Buf[Off..Off + 4].copy_from_slice(&V.to_le_bytes());
}

pub(crate) fn set_i32(Buf: &mut [u8], Off: usize, V: i32) {
	set_u32(Buf, Off, V as u32);
}

pub(crate) fn set_i64(Buf: &mut [u8], Off: usize, V: i64) {
	Buf[Off..Off + 8].copy_from_slice(&V.to_le_bytes());
}

pub(crate) fn set_wide_field(Buf: &mut [u8], Off: usize, Units: usize, S: &str) {

	let mut U: Vec<u16> = S.encode_utf16().collect();
	if U.len() > Units - 1 {
		U.truncate(Units - 1);
		if matches!(U.last(), Some(0xD800..=0xDBFF)) {
			U.pop();
		}
	}
	for (I, Unit) in U.iter().enumerate() {
		Buf[Off + I * 2..Off + I * 2 + 2].copy_from_slice(&Unit.to_le_bytes());
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_are_bounds_checked() {

		let B = [1u8, 2, 3, 4, 5];
		assert_eq!(u32_at(&B, 0), Some(0x0403_0201));
		assert_eq!(u32_at(&B, 1), Some(0x0504_0302));
		assert_eq!(u32_at(&B, 2), None);
		assert_eq!(u32_at(&B, usize::MAX), None);
		assert_eq!(u32_at(&B, usize::MAX - 1), None);
		assert_eq!(i64_at(&B, 0), None);
		assert_eq!(array16_at(&B, 0), None);
		assert_eq!(u32_at(&[], 0), None);
		assert_eq!(i32_at(&[0xFF, 0xFF, 0xFF, 0xFF], 0), Some(-1));

	}

	#[test]
	fn wide_field_stops_at_nul_and_never_reads_the_last_unit() {

		let mut B = Vec::new();
		for U in [b'a' as u16, b'b' as u16, 0, b'c' as u16] {
			B.extend_from_slice(&U.to_le_bytes());
		}
		assert_eq!(wide_field(&B, 0, 4), "ab");
		let mut Full = Vec::new();
		for U in [b'a' as u16, b'b' as u16, b'c' as u16, b'd' as u16] {
			Full.extend_from_slice(&U.to_le_bytes());
		}
		assert_eq!(wide_field(&Full, 0, 4), "abc");
		assert_eq!(wide_field(&Full[..6], 0, 4), "abc");
		assert_eq!(wide_field(&Full[..5], 0, 4), "ab");
		assert_eq!(wide_field(&Full, 100, 4), "");
		assert_eq!(wide_field(&Full, usize::MAX, 4), "");

	}

	#[test]
	fn wide_field_lone_surrogate_is_replaced() {

		let B = [0x00, 0xD8, b'x', 0x00, 0, 0, 0, 0];
		assert_eq!(wide_field(&B, 0, 4), "\u{FFFD}x");

	}

	#[test]
	fn set_wide_field_cuts_without_splitting_a_pair() {

		let mut Buf = vec![0u8; 8];
		set_wide_field(&mut Buf, 0, 4, "ab\u{1F600}");
		assert_eq!(wide_field(&Buf, 0, 4), "ab");
		let mut Buf = vec![0u8; 8];
		set_wide_field(&mut Buf, 0, 4, "a\u{1F600}");
		assert_eq!(wide_field(&Buf, 0, 4), "a\u{1F600}");
		let mut Buf = vec![0u8; 8];
		set_wide_field(&mut Buf, 0, 4, "abcdef");
		assert_eq!(wide_field(&Buf, 0, 4), "abc");
		assert_eq!(&Buf[6..8], &[0, 0], "the last unit stays NUL");

	}
}

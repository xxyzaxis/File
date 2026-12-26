use crate::{Error, Result};

pub fn unescape(Nal: &[u8]) -> Vec<u8> {

	let mut Out = Vec::with_capacity(Nal.len());
	let mut Zeros = 0;
	for &B in Nal {
		if Zeros >= 2 && B == 3 {
			Zeros = 0;
			continue;
		}
		Zeros = if B == 0 { Zeros + 1 } else { 0 };
		Out.push(B);
	}
	Out

}

pub fn units(Sample: &[u8], LenSize: usize) -> impl Iterator<Item = Result<&[u8]>> {

	let mut P = 0usize;
	std::iter::from_fn(move || {
		if P >= Sample.len() {
			return None;
		}
		if P + LenSize > Sample.len() {
			P = Sample.len();
			return Some(Err(Error::Invalid("NAL length cut short")));
		}
		let N = Sample[P..P + LenSize].iter().fold(0usize, |A, &B| (A << 8) | B as usize);
		P += LenSize;
		if N > Sample.len() - P {
			P = Sample.len();
			return Some(Err(Error::Invalid("NAL unit runs past its sample")));
		}
		let U = &Sample[P..P + N];
		P += N;
		Some(Ok(U))
	})

}

fn next_start_code(D: &[u8], From: usize) -> Option<usize> {

	let mut I = From;
	while I + 2 < D.len() {
		if D[I + 2] > 1 {
			I += 3;
		} else if D[I] == 0 && D[I + 1] == 0 && D[I + 2] == 1 {
			return Some(I);
		} else {
			I += 1;
		}
	}
	None

}

pub fn annexb_units(Data: &[u8]) -> impl Iterator<Item = &[u8]> {

	let mut At = next_start_code(Data, 0);
	std::iter::from_fn(move || {
		let Start = At? + 3;
		At = next_start_code(Data, Start);
		let mut End = At.unwrap_or(Data.len());
		while End > Start && Data[End - 1] == 0 {
			End -= 1;
		}
		Some(&Data[Start..End])
	})

}

pub fn annexb_dropped(Unit: &[u8], Hevc: bool) -> bool {
	match Unit.first() {
		None => true,
		Some(B) if Hevc => matches!((B >> 1) & 0x3f, 35 | 38),
		Some(B) => matches!(B & 0x1f, 9 | 12),
	}
}

pub fn annexb_to_length_prefixed(Src: &[u8], Hevc: bool, Out: &mut Vec<u8>) {
	for U in annexb_units(Src) {
		if annexb_dropped(U, Hevc) {
			continue;
		}
		Out.extend_from_slice(&(U.len() as u32).to_be_bytes());
		Out.extend_from_slice(U);
	}
}

#[derive(Debug, Clone, Default)]
pub struct Config {
	pub len_size: usize,
	pub units: Vec<Vec<u8>>,
}

pub fn hvcc(B: &[u8]) -> Result<Config> {

	if B.len() < 23 {
		return Err(Error::Invalid("hvcC too short"));
	}
	let LenSize = (B[21] & 3) as usize + 1;
	let Arrays = B[22];
	let mut P = 23usize;
	let mut Units = Vec::new();
	for _ in 0..Arrays {
		if P + 3 > B.len() {
			return Err(Error::Invalid("hvcC array cut short"));
		}
		let N = u16::from_be_bytes([B[P + 1], B[P + 2]]);
		P += 3;
		for _ in 0..N {
			if P + 2 > B.len() {
				return Err(Error::Invalid("hvcC unit cut short"));
			}
			let Len = u16::from_be_bytes([B[P], B[P + 1]]) as usize;
			P += 2;
			let U = B.get(P..P + Len).ok_or(Error::Invalid("hvcC unit cut short"))?;
			Units.push(U.to_vec());
			P += Len;
		}
	}
	Ok(Config { len_size: LenSize, units: Units })

}

pub fn avcc(B: &[u8]) -> Result<Config> {

	if B.len() < 7 {
		return Err(Error::Invalid("avcC too short"));
	}
	let LenSize = (B[4] & 3) as usize + 1;
	let mut P = 5usize;
	let mut Units = Vec::new();
	for Group in 0..2 {
		let N = if Group == 0 { B[P] & 0x1f } else { *B.get(P).ok_or(Error::Invalid("avcC cut short"))? };
		P += 1;
		for _ in 0..N {
			if P + 2 > B.len() {
				return Err(Error::Invalid("avcC unit cut short"));
			}
			let Len = u16::from_be_bytes([B[P], B[P + 1]]) as usize;
			P += 2;
			let U = B.get(P..P + Len).ok_or(Error::Invalid("avcC unit cut short"))?;
			Units.push(U.to_vec());
			P += Len;
		}
	}
	Ok(Config { len_size: LenSize, units: Units })

}

#[cfg(test)]
mod tests {
	#[test]
	fn unescape_removes_prevention_bytes() {

		assert_eq!(super::unescape(&[0, 0, 3, 1, 0, 0, 3, 0, 0, 3]), [0, 0, 1, 0, 0, 0, 0]);
		assert_eq!(super::unescape(&[0, 3, 0, 0, 2, 3]), [0, 3, 0, 0, 2, 3]);

	}

	#[test]
	fn annexb_to_lengths() {

		let S = [0, 0, 0, 1, 9, 0xf0, 0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 0, 1, 0x65, 9, 8, 7];
		let mut O = Vec::new();
		super::annexb_to_length_prefixed(&S, false, &mut O);
		assert_eq!(O, [0, 0, 0, 3, 0x67, 1, 2, 0, 0, 0, 4, 0x65, 9, 8, 7]);
		assert_eq!(super::annexb_units(&[5, 5, 0, 0, 1, 1, 0, 0, 1, 2]).collect::<Vec<_>>(), [&[1u8][..], &[2u8][..]]);

	}

	#[test]
	fn length_prefixed_units() {

		let S = [0, 0, 0, 2, 0xaa, 0xbb, 0, 0, 0, 1, 0xcc];
		let U: Vec<&[u8]> = super::units(&S, 4).map(|U| U.unwrap()).collect();
		assert_eq!(U, [&[0xaa, 0xbb][..], &[0xcc][..]]);
		assert!(super::units(&[0, 0, 0, 9, 1], 4).next().unwrap().is_err());

	}
}

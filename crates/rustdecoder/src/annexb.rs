pub fn nal_ranges(Data: &[u8]) -> Vec<(usize, usize)> {

	let mut Starts = Vec::new();
	let mut I = 0usize;
	while I + 3 <= Data.len() {
		if Data[I + 2] > 1 {
			I += 3;
		} else if Data[I] == 0 && Data[I + 1] == 0 && Data[I + 2] == 1 {
			Starts.push(I + 3);
			I += 3;
		} else {
			I += 1;
		}
	}
	let mut Out = Vec::with_capacity(Starts.len());
	for (K, &S) in Starts.iter().enumerate() {
		let mut E = if K + 1 < Starts.len() { Starts[K + 1] - 3 } else { Data.len() };
		while E > S && Data[E - 1] == 0 {
			E -= 1;
		}
		if E > S {
			Out.push((S, E));
		}
	}
	Out

}

pub fn is_annexb(Sample: &[u8]) -> bool {
	Sample.len() >= 5 && Sample[..4] == [0, 0, 0, 1]
}

pub fn to_length_prefixed(Data: &[u8], Out: &mut Vec<u8>) {
	for (S, E) in nal_ranges(Data) {
		Out.extend_from_slice(&((E - S) as u32).to_be_bytes());
		Out.extend_from_slice(&Data[S..E]);
	}
}

pub fn h264_type(Unit: &[u8]) -> u8 {
	Unit.first().map_or(0, |B| B & 0x1f)
}

pub fn hevc_type(Unit: &[u8]) -> u8 {
	Unit.first().map_or(0, |B| (B >> 1) & 0x3f)
}

pub fn avcc_from(Data: &[u8]) -> Option<Vec<u8>> {

	let mut Sps: Vec<&[u8]> = Vec::new();
	let mut Pps: Vec<&[u8]> = Vec::new();
	for (S, E) in nal_ranges(Data) {
		let U = &Data[S..E];
		match h264_type(U) {
			7 if U.len() >= 4 && !Sps.contains(&U) => Sps.push(U),
			8 if !Pps.contains(&U) => Pps.push(U),
			_ => {}
		}
	}
	let First = Sps.first()?;
	if Pps.is_empty() {
		return None;
	}
	let mut V = vec![1, First[1], First[2], First[3], 0xff, 0xe0 | Sps.len().min(31) as u8];
	for U in Sps.iter().take(31) {
		V.extend_from_slice(&(U.len() as u16).to_be_bytes());
		V.extend_from_slice(U);
	}
	V.push(Pps.len().min(255) as u8);
	for U in Pps.iter().take(255) {
		V.extend_from_slice(&(U.len() as u16).to_be_bytes());
		V.extend_from_slice(U);
	}
	Some(V)

}

pub fn hvcc_from(Data: &[u8]) -> Option<Vec<u8>> {

	let mut Sets: [Vec<&[u8]>; 3] = Default::default();
	for (S, E) in nal_ranges(Data) {
		let U = &Data[S..E];
		let K = match hevc_type(U) {
			32 => 0,
			33 => 1,
			34 => 2,
			_ => continue,
		};
		if !Sets[K].contains(&U) {
			Sets[K].push(U);
		}
	}
	if Sets.iter().any(|S| S.is_empty()) {
		return None;
	}
	let mut V = vec![0u8; 23];
	V[0] = 1;
	V[21] = 0xfc | 3;
	V[22] = 3;
	for (K, Ty) in [32u8, 33, 34].into_iter().enumerate() {
		V.push(0x80 | Ty);
		V.extend_from_slice(&(Sets[K].len() as u16).to_be_bytes());
		for U in &Sets[K] {
			V.extend_from_slice(&(U.len() as u16).to_be_bytes());
			V.extend_from_slice(U);
		}
	}
	Some(V)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn splits_three_and_four_byte_start_codes() {

		let D = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 0, 1, 0x65, 9, 9];
		let R = nal_ranges(&D);
		assert_eq!(R, [(4, 7), (10, 12), (17, 20)]);
		let mut Out = Vec::new();
		to_length_prefixed(&D, &mut Out);
		assert_eq!(Out, [0, 0, 0, 3, 0x67, 1, 2, 0, 0, 0, 2, 0x68, 3, 0, 0, 0, 3, 0x65, 9, 9]);
		assert!(is_annexb(&D));
		assert!(!is_annexb(&Out));

	}

	#[test]
	fn avcc_has_parameter_sets() {

		let D = [0, 0, 0, 1, 0x67, 0x64, 0, 0x28, 0xac, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80, 0, 0, 0, 1, 0x65, 1];
		let C = avcc_from(&D).unwrap();
		let Cfg = crate::nal::avcc(&C).unwrap();
		assert_eq!(Cfg.len_size, 4);
		assert_eq!(Cfg.units.len(), 2);
		assert_eq!(&C[1..4], [0x64, 0, 0x28]);

	}

	#[test]
	fn hvcc_has_parameter_sets() {

		let D = [0, 0, 0, 1, 0x40, 1, 0xaa, 0, 0, 0, 1, 0x42, 1, 0xbb, 0, 0, 0, 1, 0x44, 1, 0xcc, 0, 0, 1, 0x26, 1, 5];
		let C = hvcc_from(&D).unwrap();
		let Cfg = crate::nal::hvcc(&C).unwrap();
		assert_eq!(Cfg.len_size, 4);
		assert_eq!(Cfg.units.len(), 3);

	}
}

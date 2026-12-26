use super::{be16, be32};
use image::RgbaImage;

struct Transform {
	gamma: [f32; 3],
	columns: [[f32; 3]; 3],
}

fn transform(Icc: &[u8]) -> Option<Transform> {

	if Icc.len() < 132 || be32(Icc) as usize != Icc.len() || &Icc[36..40] != b"acsp"
		|| &Icc[12..24] != b"mntrRGB XYZ " || !matches!(Icc[8], 2 | 4)
	{
		return None;
	}
	let Count = be32(&Icc[128..]) as usize;
	if !(6..=128).contains(&Count) {
		return None;
	}
	let End = 132 + 12 * Count;
	let Tags = Icc.get(132..End)?.chunks_exact(12);
	if Tags.clone().any(|t| matches!(&t[..3], b"A2B" | b"D2B" | b"B2A" | b"B2D")) {
		return None;
	}
	let Tag = |Name: &[u8; 4]| {
		let mut Entries = Tags.clone().filter(|t| &t[..4] == Name);
		let t = Entries.next()?;
		let Start = be32(&t[4..]) as usize;
		let Len = be32(&t[8..]) as usize;
		if Start < End || Start % 4 != 0 || Entries.next().is_some() {
			return None;
		}
		Icc.get(Start..Start.checked_add(Len)?)
	};
	let mut Gamma = [0.; 3];
	let mut Columns = [[0.; 3]; 3];
	for (I, c) in b"rgb".iter().copied().enumerate() {
		let Curve = Tag(&[c, b'T', b'R', b'C'])?;
		let Xyz = Tag(&[c, b'X', b'Y', b'Z'])?;
		if Curve.len() != 14 || &Curve[..4] != b"curv" || be32(&Curve[8..]) != 1
			|| Xyz.len() != 20 || &Xyz[..4] != b"XYZ " {
			return None;
		}
		Gamma[I] = f32::from(be16(&Curve[12..])) / 256.;
		if !(0.5..=4.).contains(&Gamma[I]) {
			return None;
		}
		let Fixed = |J: usize| (be32(&Xyz[J..]) as i32) as f32 / 65536.;
		let (X, Y, Z) = (Fixed(8), Fixed(12), Fixed(16));
		Columns[I] = [
			3.133856 * X - 1.616867 * Y - 0.490615 * Z,
			-0.978768 * X + 1.916142 * Y + 0.033454 * Z,
			0.071945 * X - 0.228991 * Y + 1.405243 * Z,
		];
	}
	for I in 0..3 {
		if (Columns[0][I] + Columns[1][I] + Columns[2][I] - 1.).abs() > 0.01 {
			return None;
		}
	}
	Some(Transform { gamma: Gamma, columns: Columns })

}

pub(super) fn supported(Icc: &[u8]) -> bool { transform(Icc).is_some() }

pub(super) fn convert(Icc: &[u8], Rgb: &[u8], W: u32, H: u32) -> Option<RgbaImage> {

	let Transform { gamma: Gamma, columns: Columns } = transform(Icc)?;
	if Rgb.len() != (W as usize).checked_mul(H as usize)?.checked_mul(6)? {
		return None;
	}
	let mut Out = RgbaImage::new(W, H);
	for (Dst, Src) in Out.pixels_mut().zip(Rgb.chunks_exact(6)) {
		let [R, G, B] = [0usize, 1, 2].map(|I| {
			let V = u16::from_le_bytes([Src[2*I], Src[2*I+1]]);
			(f32::from(V) / 65535.).powf(Gamma[I])
		});
		let Encode = |I: usize| {
			let L = (R * Columns[0][I] + G * Columns[1][I] + B * Columns[2][I]).clamp(0., 1.);
			let V = if L <= 0.0031308 { 12.92 * L } else { 1.055 * L.powf(1. / 2.4) - 0.055 };
			(V * 255.).round() as u8
		};
		Dst.0 = [Encode(0), Encode(1), Encode(2), 255];
	}
	Some(Out)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn matrix_neutrals_and_unsupported_profiles() {

		let mut Profile = vec![0u8; 132 + 6 * 12];
		Profile[8] = 2;
		Profile[12..24].copy_from_slice(b"mntrRGB XYZ ");
		Profile[36..40].copy_from_slice(b"acsp");
		Profile[128..132].copy_from_slice(&6u32.to_be_bytes());
		let Xyz = [[0xcc34u32, 0x49bd, 0], [0x229c, 0xb63e, 0], [0x0806, 0x0006, 0xd32d]];
		for (I, c) in b"rgb".iter().copied().enumerate() {
			let mut Color = b"XYZ \0\0\0\0".to_vec();
			for Value in Xyz[I] {
				Color.extend(Value.to_be_bytes());
			}
			let Curve = b"curv\0\0\0\0\0\0\0\x01\x01\xcd".to_vec();
			for (J, (Name, Data)) in [(b"XYZ", Color), (b"TRC", Curve)].into_iter().enumerate() {
				let At = 132 + (2*I+J)*12;
				Profile[At] = c;
				Profile[At+1..At+4].copy_from_slice(Name);
				let Offset = Profile.len() as u32;
				Profile[At+4..At+8].copy_from_slice(&Offset.to_be_bytes());
				Profile[At+8..At+12].copy_from_slice(&(Data.len() as u32).to_be_bytes());
				Profile.extend(Data);
				Profile.resize(Profile.len().next_multiple_of(4), 0);
			}
		}
		let Len = Profile.len() as u32;
		Profile[..4].copy_from_slice(&Len.to_be_bytes());
		let Mid = convert(&Profile, &[0, 128, 0, 128, 0, 128], 1, 1).unwrap();
		assert!(Mid.as_raw()[..3].iter().all(|v| v.abs_diff(146) <= 1));
		assert!(convert(&Profile, &[0; 5], 1, 1).is_none());
		Profile[132..136].copy_from_slice(b"A2B0");
		assert!(!supported(&Profile));
		assert!(!supported(&Profile[..120]));

	}
}

pub(super) fn glass_texels(Level: u32, Pad: u32, Glass: [f32; 4], LevelW: u32, LevelH: u32) -> (u32, u32, u32, u32) {

	let S = 1u32 << Level.min(31);
	let Edge = |V: f32| if V.is_finite() { V.max(0.0).round() as u32 } else { 0 };
	let (Gx0, Gy0) = (Edge(Glass[0]), Edge(Glass[1]));
	let (Gx1, Gy1) = (Edge(Glass[0] + Glass[2].max(0.0)), Edge(Glass[1] + Glass[3].max(0.0)));
	if Gx1 <= Gx0 || Gy1 <= Gy0 {
		return (0, 0, 0, 0);
	}
	let Span = |Start: u32, Len: u32, Limit: u32| {
		let Half = S / 2;
		let First = (Start.saturating_sub(Half)).div_ceil(S);
		let End = (Start + Len).saturating_sub(Half).div_ceil(S);
		let (First, End) = (First.min(Limit.saturating_sub(1)), End.min(Limit));
		if End > First {
			(First, End)
		} else {
			let Mid = ((Start + Len / 2) / S).min(Limit.saturating_sub(1));
			(Mid, Mid + 1)
		}
	};
	let (X0, X1) = Span(Pad + Gx0, Gx1 - Gx0, LevelW);
	let (Y0, Y1) = Span(Pad + Gy0, Gy1 - Gy0, LevelH);
	(X0, Y0, X1, Y1)

}

#[cfg(test)]
pub(super) fn texel_luma(V: u32) -> f32 {

	let (R, G, B) = (V & 0x3ff, (V >> 10) & 0x3ff, (V >> 20) & 0x3ff);
	(2126 * R + 7152 * G + 722 * B) as f32 / (10_000.0 * 1023.0)

}

pub(super) fn mean_luma(Bytes: &[u8], Pitch: usize, Rect: (u32, u32, u32, u32)) -> Option<f32> {

	let (X0, Y0, X1, Y1) = (Rect.0 as usize, Rect.1 as usize, Rect.2 as usize, Rect.3 as usize);
	if X1 <= X0 || Y1 <= Y0 {
		return None;
	}
	let mut Sum = 0u64;
	for Y in Y0..Y1 {
		let From = Y * Pitch + X0 * 4;
		let Row = Bytes.get(From..From + (X1 - X0) * 4)?;
		for Px in Row.as_chunks::<4>().0 {
			let V = u32::from_le_bytes(*Px);
			let (R, G, B) = ((V & 0x3ff) as u64, ((V >> 10) & 0x3ff) as u64, ((V >> 20) & 0x3ff) as u64);
			Sum += 2126 * R + 7152 * G + 722 * B;
		}
	}
	let N = ((X1 - X0) * (Y1 - Y0)) as f64;
	Some((Sum as f64 / (N * 10_000.0 * 1023.0)) as f32)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn texel(R: u32, G: u32, B: u32) -> [u8; 4] {
		(R | G << 10 | B << 20 | 3 << 30).to_le_bytes()
	}

	fn block(W: usize, H: usize, Pitch: usize, F: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {

		let mut V = vec![0xABu8; Pitch * H];
		for Y in 0..H {
			for X in 0..W {
				V[Y * Pitch + X * 4..Y * Pitch + X * 4 + 4].copy_from_slice(&F(X, Y));
			}
		}
		V

	}

	#[test]
	fn white_is_one_black_is_zero_and_grey_is_between() {

		assert!((texel_luma(u32::from_le_bytes(texel(1023, 1023, 1023))) - 1.0).abs() < 1e-6);
		assert_eq!(texel_luma(u32::from_le_bytes(texel(0, 0, 0))), 0.0);
		let Mid = texel_luma(u32::from_le_bytes(texel(512, 512, 512)));
		assert!((Mid - 512.0 / 1023.0).abs() < 1e-4, "{Mid}");

	}

	#[test]
	fn the_channels_are_weighted_like_the_eye_does() {

		let (R, G, B) = (texel(1023, 0, 0), texel(0, 1023, 0), texel(0, 0, 1023));
		let L = |T: [u8; 4]| texel_luma(u32::from_le_bytes(T));
		assert!((L(R) - 0.2126).abs() < 1e-4);
		assert!((L(G) - 0.7152).abs() < 1e-4);
		assert!((L(B) - 0.0722).abs() < 1e-4);

	}

	#[test]
	fn a_known_block_has_the_expected_mean() {

		let Pitch = 32;
		let B = block(4, 2, Pitch, |X, _| if X < 2 { texel(1023, 1023, 1023) } else { texel(0, 0, 0) });
		let M = mean_luma(&B, Pitch, (0, 0, 4, 2)).unwrap();
		assert!((M - 0.5).abs() < 1e-6, "{M}");
		assert!((mean_luma(&B, Pitch, (0, 0, 2, 2)).unwrap() - 1.0).abs() < 1e-6);
		assert_eq!(mean_luma(&B, Pitch, (2, 0, 4, 2)).unwrap(), 0.0);
		assert!((mean_luma(&B, Pitch, (1, 1, 3, 2)).unwrap() - 0.5).abs() < 1e-6);

	}

	#[test]
	fn an_empty_or_overreaching_rectangle_is_unknown() {

		let B = block(2, 2, 8, |_, _| texel(100, 100, 100));
		assert_eq!(mean_luma(&B, 8, (1, 1, 1, 2)), None);
		assert_eq!(mean_luma(&B, 8, (0, 0, 3, 2)), None, "wider than the bytes");
		assert_eq!(mean_luma(&B, 8, (0, 0, 2, 3)), None, "taller than the bytes");
		assert_eq!(mean_luma(&[], 0, (0, 0, 1, 1)), None);

	}

	#[test]
	fn the_glass_texels_leave_the_padding_out() {

		let (X0, Y0, X1, Y1) = glass_texels(2, 96, [0.0, 0.0, 300.0, 200.0], 128, 128);
		assert_eq!((X0, X1), (24, 99));
		assert_eq!((Y0, Y1), (24, 74));
		assert_eq!(glass_texels(0, 96, [0.0, 0.0, 300.0, 200.0], 512, 512), (96, 96, 396, 296));

	}

	#[test]
	fn a_texel_counts_when_its_centre_is_inside_the_glass() {

		let (X0, _, X1, _) = glass_texels(4, 100, [0.0, 0.0, 40.0, 40.0], 64, 64);
		assert_eq!((X0, X1), (6, 9), "the centres 104, 120 and 136 are inside; 88 and 152 are not");

	}

	#[test]
	fn a_glass_smaller_than_a_texel_still_has_one() {

		let (X0, Y0, X1, Y1) = glass_texels(5, 96, [0.0, 0.0, 10.0, 10.0], 32, 32);
		assert_eq!((X1 - X0, Y1 - Y0), (1, 1));
		assert!(X0 < 32 && Y0 < 32);

	}

	#[test]
	fn the_texels_never_leave_the_level() {
		for Level in 0..8 {
			for (Gw, Gh) in [(1u32, 1u32), (48, 48), (300, 200), (4000, 3000)] {
				let (Lw, Lh) = (((1024u32) >> Level).max(1), ((768u32) >> Level).max(1));
				let (X0, Y0, X1, Y1) = glass_texels(Level, 96, [0.0, 0.0, Gw as f32, Gh as f32], Lw, Lh);
				assert!(X0 < X1 && Y0 < Y1 && X1 <= Lw && Y1 <= Lh, "level {Level} glass {Gw}x{Gh}: {X0},{Y0},{X1},{Y1} in {Lw}x{Lh}");
			}
		}
	}
}

use crate::thumbs::Bgra;

pub const STRENGTH: f32 = 0.35;

fn reach(H: u32) -> usize {
	(((H + 16) / 32) as usize).max(1)
}

pub fn margin(H: u32) -> u32 {
	3 * reach(H) as u32 + 1
}

pub fn icon_side_of(LayerSide: u32) -> Option<u32> {
	(0..=LayerSide).rev().find(|&H| H + 2 * margin(H) == LayerSide)
}

fn blur_line(Src: &[f32], Dst: &mut [f32], R: usize) {

	let N = Src.len();
	let K = (2 * R + 1) as f32;
	for (I, D) in Dst.iter_mut().enumerate() {
		*D = Src[I.saturating_sub(R)..(I + R + 1).min(N)].iter().sum::<f32>() / K;
	}

}

pub fn shadow(Src: &Bgra) -> Bgra {

	let (Iw, Ih) = (Src.width as usize, Src.height as usize);
	let M = margin(Src.height) as usize;
	let (W, H) = (Iw + 2 * M, Ih + 2 * M);
	let mut Out = Bgra { width: W as u32, height: H as u32, data: vec![0; W * H * 4] };
	if Iw == 0 || Ih == 0 || Src.data.len() < Iw * Ih * 4 {
		return Out;
	}
	let R = reach(Src.height);
	let mut a = vec![0f32; W * H];
	for Y in 0..Ih {
		for X in 0..Iw {
			a[(Y + M + R) * W + X + M] = Src.data[(Y * Iw + X) * 4 + 3] as f32;
		}
	}
	let mut Tmp = vec![0f32; W.max(H)];
	let mut Line = vec![0f32; W.max(H)];
	for _ in 0..2 {
		for Row in a.chunks_exact_mut(W) {
			blur_line(Row, &mut Tmp[..W], R);
			Row.copy_from_slice(&Tmp[..W]);
		}
		for X in 0..W {
			for Y in 0..H {
				Line[Y] = a[Y * W + X];
			}
			blur_line(&Line[..H], &mut Tmp[..H], R);
			for Y in 0..H {
				a[Y * W + X] = Tmp[Y];
			}
		}
	}
	for (Px, V) in Out.data.chunks_exact_mut(4).zip(&a) {
		Px[3] = (V * STRENGTH).round() as u8;
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	fn square(Size: u32, From: u32, To: u32, Alpha: u8) -> Bgra {

		let mut B = Bgra { width: Size, height: Size, data: vec![0; (Size * Size * 4) as usize] };
		for Y in From..To {
			for X in From..To {
				let I = ((Y * Size + X) * 4) as usize;
				B.data[I..I + 4].copy_from_slice(&[255, 255, 255, Alpha]);
			}
		}
		B

	}

	fn alpha(B: &Bgra, X: u32, Y: u32) -> u8 {
		B.data[((Y * B.width + X) * 4 + 3) as usize]
	}

	#[test]
	fn nothing_in_nothing_out() {
		for Size in [16, 48, 64] {
			let S = shadow(&square(Size, 0, 0, 0));
			let Side = Size + 2 * margin(Size);
			assert_eq!((S.width, S.height), (Side, Side));
			assert!(S.data.iter().all(|&b| b == 0));
		}
	}

	#[test]
	fn the_shadow_falls_below_the_icon_and_not_above_it() {
		for Size in [16u32, 64] {
			let (From, To) = (Size * 3 / 8, Size * 5 / 8);
			let S = shadow(&square(Size, From, To, 255));
			let M = margin(Size);
			let (Mid, From, To) = (Size / 2 + M, From + M, To + M);
			assert!(alpha(&S, Mid, To) > 0, "just below the bottom edge ({Size} px)");
			assert!(alpha(&S, Mid, To + 1) > 0);
			let Clear = From.saturating_sub(reach(Size) as u32 + 1);
			for Y in 0..Clear {
				assert!((0..S.width).all(|x| alpha(&S, x, Y) == 0), "row {Y} of {Size}");
			}
			assert!(alpha(&S, Mid, Mid) > alpha(&S, Mid, From.saturating_sub(1)), "denser under the icon than at its top edge");
		}
	}

	#[test]
	fn the_shadow_is_black_and_never_darker_than_its_strength() {

		let S = shadow(&square(64, 8, 56, 255));
		assert!(S.data.chunks_exact(4).all(|P| P[..3] == [0, 0, 0]));
		let Top = S.data.chunks_exact(4).map(|P| P[3]).max().unwrap();
		assert!(Top > 0 && Top as f32 <= STRENGTH * 255.0 + 1.0, "{Top}");
		let Half = shadow(&square(64, 8, 56, 128)).data.chunks_exact(4).map(|P| P[3]).max().unwrap();
		assert!(Half < Top);

	}

	#[test]
	fn an_icon_that_fills_its_square_keeps_its_whole_shadow() {
		for Size in [16u32, 48, 64] {
			let S = shadow(&square(Size, 0, Size, 255));
			let M = margin(Size);
			assert!(alpha(&S, Size / 2 + M, Size + M) > 0, "the shadow falls past the icon's bottom edge ({Size} px)");
			let Last = S.height - 1;
			assert!((0..S.width).all(|x| alpha(&S, x, Last) == 0), "the layer's last row is clear ({Size} px)");
			assert!((0..S.height).all(|y| alpha(&S, S.width - 1, y) == 0 && alpha(&S, 0, y) == 0), "its sides are clear ({Size} px)");
		}
	}

	#[test]
	fn the_icon_side_is_found_back_from_the_layer() {
		for Size in [1u32, 16, 24, 32, 47, 48, 64, 96, 137, 256] {
			assert_eq!(icon_side_of(Size + 2 * margin(Size)), Some(Size), "{Size}");
		}
	}

	#[test]
	fn reach_grows_with_the_icon() {
		assert_eq!([reach(16), reach(24), reach(32), reach(48), reach(64), reach(137)], [1, 1, 1, 2, 2, 4]);
	}

	#[test]
	fn a_bitmap_shorter_than_it_says_gives_an_empty_shadow() {

		let S = shadow(&Bgra { width: 8, height: 8, data: vec![255; 10] });
		assert!(S.data.iter().all(|&b| b == 0));

	}
}

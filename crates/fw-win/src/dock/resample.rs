use crate::thumbs::Bgra;

fn sinc(X: f32) -> f32 {
	if X.abs() < 1e-6 {
		1.0
	} else {
		let P = std::f32::consts::PI * X;
		P.sin() / P
	}
}

fn lanczos(X: f32) -> f32 {

	let X = X.abs();
	if X >= 3.0f32 { 0.0 } else { sinc(X) * sinc(X / 3.0f32) }

}

struct Taps {
	start: usize,
	weights: Vec<f32>,
}

fn taps(SrcLen: usize, DstLen: usize) -> Vec<Taps> {

	let Ratio = SrcLen as f32 / DstLen as f32;
	let Stretch = Ratio.max(1.0);
	let Support = 3.0f32 * Stretch;
	(0..DstLen)
		.map(|I| {
			let Centre = (I as f32 + 0.5) * Ratio;
			let Left = (Centre - Support).floor().max(0.0) as usize;
			let Right = ((Centre + Support).ceil().max(0.0) as usize).min(SrcLen).max(Left + 1).min(SrcLen);
			let Left = Left.min(SrcLen - 1);
			let mut Weights: Vec<f32> = (Left..Right.max(Left + 1)).map(|J| lanczos((J as f32 + 0.5 - Centre) / Stretch)).collect();
			let Sum: f32 = Weights.iter().sum();
			if Sum.abs() > 1e-6 {
				Weights.iter_mut().for_each(|W| *W /= Sum);
			} else {
				let Last = Left + Weights.len() - 1;
				Weights.iter_mut().for_each(|W| *W = 0.0);
				Weights[(Centre as usize).clamp(Left, Last) - Left] = 1.0;
			}
			Taps { start: Left, weights: Weights }
		})
		.collect()

}

fn footprints(SrcLen: usize, DstLen: usize) -> Vec<(usize, usize)> {

	let Ratio = SrcLen as f32 / DstLen as f32;
	let Stretch = Ratio.max(1.0);
	(0..DstLen)
		.map(|I| {
			let Centre = (I as f32 + 0.5) * Ratio;
			let Lo = ((Centre - Stretch).floor().max(0.0) as usize).min(SrcLen - 1);
			let Hi = ((Centre + Stretch).ceil().max(0.0) as usize).min(SrcLen).max(Lo + 1);
			(Lo, Hi)
		})
		.collect()

}

pub fn resize(Src: &Bgra, Dw: u32, Dh: u32) -> Bgra {

	let (Sw, Sh) = (Src.width as usize, Src.height as usize);
	let mut Out = Bgra { width: Dw, height: Dh, data: vec![0; Dw as usize * Dh as usize * 4] };
	if Sw == 0 || Sh == 0 || Dw == 0 || Dh == 0 || Src.data.len() < Sw * Sh * 4 {
		return Out;
	}
	let (Dw, Dh) = (Dw as usize, Dh as usize);
	let mut Pre = vec![0f32; Sw * Sh * 4];
	for (O, P) in Pre.as_chunks_mut::<4>().0.iter_mut().zip(Src.data.as_chunks::<4>().0) {
		let a = P[3] as f32 / 255.0;
		O[0] = P[0] as f32 * a;
		O[1] = P[1] as f32 * a;
		O[2] = P[2] as f32 * a;
		O[3] = a;
	}
	let Tx = taps(Sw, Dw);
	let Fx = footprints(Sw, Dw);
	let mut Mid = vec![0f32; Dw * Sh * 4];
	let mut AMin = vec![0f32; Dw * Sh];
	let mut AMax = vec![0f32; Dw * Sh];
	for Y in 0..Sh {
		let Row = &Pre[Y * Sw * 4..(Y + 1) * Sw * 4];
		for (X, &(Lo, Hi)) in Fx.iter().enumerate() {
			let Alphas = (Lo..Hi).map(|J| Row[J * 4 + 3]);
			AMin[Y * Dw + X] = Alphas.clone().fold(1.0, f32::min);
			AMax[Y * Dw + X] = Alphas.fold(0.0, f32::max);
		}
		for (X, T) in Tx.iter().enumerate() {
			let mut Acc = [0f32; 4];
			for (K, W) in T.weights.iter().enumerate() {
				let P = &Row[(T.start + K) * 4..(T.start + K) * 4 + 4];
				for C in 0..4 {
					Acc[C] += P[C] * W;
				}
			}
			Mid[(Y * Dw + X) * 4..(Y * Dw + X) * 4 + 4].copy_from_slice(&Acc);
		}
	}
	let Ty = taps(Sh, Dh);
	let Fy = footprints(Sh, Dh);
	for (Y, T) in Ty.iter().enumerate() {
		let (Ylo, Yhi) = Fy[Y];
		for X in 0..Dw {
			let mut Acc = [0f32; 4];
			for (K, W) in T.weights.iter().enumerate() {
				let P = &Mid[((T.start + K) * Dw + X) * 4..((T.start + K) * Dw + X) * 4 + 4];
				for C in 0..4 {
					Acc[C] += P[C] * W;
				}
			}
			let Lo = (Ylo..Yhi).map(|J| AMin[J * Dw + X]).fold(1.0, f32::min);
			let Hi = (Ylo..Yhi).map(|J| AMax[J * Dw + X]).fold(0.0, f32::max);
			let a = Acc[3].clamp(Lo, Hi);
			let A8 = (a * 255.0).round();
			let O = (Y * Dw + X) * 4;
			if A8 >= 1.0 && Acc[3] > 1e-4 {
				for (Dst, V) in Out.data[O..O + 3].iter_mut().zip(&Acc) {
					*Dst = (V / Acc[3]).round().clamp(0.0, 255.0) as u8;
				}
				Out.data[O + 3] = A8 as u8;
			}
		}
	}
	Out

}

pub fn bleed(Img: &mut Bgra) {

	let (W, H) = (Img.width as usize, Img.height as usize);
	if W == 0 || H == 0 || Img.data.len() < W * H * 4 {
		return;
	}
	let mut Has: Vec<bool> = Img.data.as_chunks::<4>().0.iter().take(W * H).map(|P| P[3] > 0).collect();
	for _ in 0..2 {
		let Before = Has.clone();
		for Y in 0..H {
			for X in 0..W {
				if Before[Y * W + X] {
					continue;
				}
				let (mut Sum, mut Weight) = ([0f32; 3], 0f32);
				for Ny in Y.saturating_sub(1)..=(Y + 1).min(H - 1) {
					for Nx in X.saturating_sub(1)..=(X + 1).min(W - 1) {
						if !Before[Ny * W + Nx] {
							continue;
						}
						let P = &Img.data[(Ny * W + Nx) * 4..(Ny * W + Nx) * 4 + 4];
						let Wgt = if P[3] > 0 { P[3] as f32 } else { 1.0 };
						for C in 0..3 {
							Sum[C] += P[C] as f32 * Wgt;
						}
						Weight += Wgt;
					}
				}
				if Weight > 0.0 {
					let O = (Y * W + X) * 4;
					for (Dst, V) in Img.data[O..O + 3].iter_mut().zip(&Sum) {
						*Dst = (V / Weight).round().clamp(0.0, 255.0) as u8;
					}
					Has[Y * W + X] = true;
				}
			}
		}
	}

}

pub fn square(Src: &Bgra, Px: u32) -> Bgra {

	let Usable = Src.width > 0 && Src.height > 0 && Src.data.len() >= Src.width as usize * Src.height as usize * 4;
	let mut Out = if !Usable {
		Bgra { width: Px, height: Px, data: vec![0; Px as usize * Px as usize * 4] }
	} else if Src.width == Px && Src.height == Px {
		Bgra { width: Px, height: Px, data: Src.data[..Px as usize * Px as usize * 4].to_vec() }
	} else {
		let K = Px as f32 / Src.width.max(Src.height) as f32;
		let Dw = ((Src.width as f32 * K).round() as u32).clamp(1, Px);
		let Dh = ((Src.height as f32 * K).round() as u32).clamp(1, Px);
		let Scaled = resize(Src, Dw, Dh);
		let mut Sq = Bgra { width: Px, height: Px, data: vec![0; Px as usize * Px as usize * 4] };
		let (Ox, Oy) = ((Px - Dw) / 2, (Px - Dh) / 2);
		for Y in 0..Dh {
			let From = (Y * Dw * 4) as usize;
			let To = (((Y + Oy) * Px + Ox) * 4) as usize;
			Sq.data[To..To + (Dw * 4) as usize].copy_from_slice(&Scaled.data[From..From + (Dw * 4) as usize]);
		}
		Sq
	};
	bleed(&mut Out);
	Out

}

pub fn levels(Src: &Bgra, Sizes: &[u32]) -> Vec<Bgra> {
	Sizes.iter().map(|&s| square(Src, s)).collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn solid(W: u32, H: u32, Bgra: [u8; 4]) -> Bgra {
		Bgra { width: W, height: H, data: Bgra.iter().copied().cycle().take((W * H * 4) as usize).collect() }
	}

	fn at(B: &Bgra, X: u32, Y: u32) -> [u8; 4] {

		let I = ((Y * B.width + X) * 4) as usize;
		[B.data[I], B.data[I + 1], B.data[I + 2], B.data[I + 3]]

	}

	fn split(W: u32, H: u32, Cols: u32, Ink: [u8; 4], Ground: [u8; 4]) -> Bgra {

		let mut B = solid(W, H, Ground);
		for Y in 0..H {
			for X in 0..Cols {
				B.data[((Y * W + X) * 4) as usize..((Y * W + X) * 4 + 4) as usize].copy_from_slice(&Ink);
			}
		}
		B

	}

	#[test]
	fn a_solid_colour_and_its_alpha_survive_every_size() {
		for (From, To) in [(256u32, 69u32), (256, 44), (96, 55), (64, 44), (48, 44), (32, 69), (32, 137), (44, 88), (137, 44)] {
			let F = square(&solid(From, From, [10, 200, 90, 255]), To);
			assert_eq!((F.width, F.height), (To, To));
			for (X, Y) in [(0, 0), (To / 2, To / 2), (To - 1, To - 1), (0, To - 1)] {
				let P = at(&F, X, Y);
				assert!(P[3] == 255 && (P[0] as i32 - 10).abs() <= 1 && (P[1] as i32 - 200).abs() <= 1 && (P[2] as i32 - 90).abs() <= 1, "{From} -> {To} at {X},{Y}: {P:?}");
			}
			let T = square(&solid(From, From, [40, 60, 80, 128]), To);
			let P = at(&T, To / 2, To / 2);
			assert!((P[3] as i32 - 128).abs() <= 1 && (P[0] as i32 - 40).abs() <= 1 && (P[1] as i32 - 60).abs() <= 1 && (P[2] as i32 - 80).abs() <= 1, "{P:?}");
		}
	}

	#[test]
	fn the_exact_size_comes_back_as_it_was() {

		let B = split(44, 44, 20, [0, 0, 255, 255], [0, 0, 0, 0]);
		let F = square(&B, 44);
		for Y in 0..44 {
			for X in 0..44 {
				let (P, Q) = (at(&B, X, Y), at(&F, X, Y));
				assert_eq!(P[3], Q[3]);
				if P[3] > 0 {
					assert_eq!(P, Q);
				}
			}
		}

	}

	#[test]
	fn the_edge_of_a_picture_has_no_dark_fringe() {

		let B = split(64, 64, 30, [0, 0, 255, 255], [0, 0, 0, 0]);
		for To in [44u32, 55, 69] {
			let F = square(&B, To);
			let mut Partial = 0;
			for X in 0..To {
				let P = at(&F, X, To / 2);
				if P[3] > 0 {
					assert!(P[2] >= 250 && P[0] <= 3 && P[1] <= 3, "{To}: x={X} {P:?}");
				}
				if P[3] > 0 && P[3] < 255 {
					Partial += 1;
				}
			}
			assert!(Partial >= 1, "{To}: the boundary falls inside a pixel");
			assert_eq!(at(&F, To - 2, To / 2)[3], 0);
		}

	}

	#[test]
	fn a_hard_edge_leaves_no_ghost_of_alpha_past_the_pixel_it_falls_in() {
		for (From, Cols, To) in [(64u32, 30u32, 44u32), (256, 120, 44), (256, 120, 69), (96, 49, 55), (256, 100, 137)] {
			let B = split(From, From, Cols, [0, 0, 255, 255], [0, 0, 0, 0]);
			let F = resize(&B, To, To);
			let Edge = Cols as f32 * To as f32 / From as f32;
			let Row: Vec<u8> = (0..To).map(|X| at(&F, X, To / 2)[3]).collect();
			for (X, &a) in Row.iter().enumerate() {
				if X as f32 - 0.5 > Edge + 1.0 {
					assert_eq!(a, 0, "{From} -> {To}: x={X} past the edge at {Edge:.1}: {Row:?}");
				}
			}
		}
	}

	#[test]
	fn the_transparent_pixels_next_to_the_picture_take_its_colour_and_the_far_ones_do_not() {

		let mut B = solid(16, 16, [0, 0, 0, 0]);
		for Y in 6..10 {
			for X in 6..10 {
				B.data[((Y * 16 + X) * 4) as usize..((Y * 16 + X) * 4 + 4) as usize].copy_from_slice(&[200, 100, 50, 255]);
			}
		}
		bleed(&mut B);
		assert_eq!(at(&B, 5, 7), [200, 100, 50, 0], "one pixel out: the colour, still not drawn");
		assert_eq!(at(&B, 4, 7), [200, 100, 50, 0], "two pixels out");
		assert_eq!(at(&B, 3, 7), [0, 0, 0, 0], "three pixels out: untouched");
		assert_eq!(at(&B, 5, 5), [200, 100, 50, 0], "a corner");
		assert_eq!(at(&B, 7, 7), [200, 100, 50, 255], "the picture itself is not changed");
		let mut E = solid(4, 4, [0, 0, 0, 0]);
		bleed(&mut E);
		assert!(E.data.iter().all(|&v| v == 0));
		bleed(&mut Bgra { width: 4, height: 4, data: vec![] });

	}

	#[test]
	fn an_edge_stays_sharper_than_with_a_box_average() {

		let B = split(96, 96, 49, [255, 255, 255, 255], [0, 0, 0, 255]);
		let Width = |F: &Bgra| (0..F.width).filter(|&X| (20..236).contains(&at(F, X, 4)[0])).count();
		let Ours = resize(&B, 44, 44);
		let Old = super::super::icons::fit_square(&B, 44);
		assert!(Width(&Ours) <= Width(&Old), "ours {} px wide, old {}", Width(&Ours), Width(&Old));
		assert!(Width(&Ours) <= 2, "{}", Width(&Ours));

	}

	#[test]
	fn a_picture_that_is_reduced_keeps_its_average_colour_at_every_kept_size() {

		let mut B = solid(256, 256, [0, 0, 0, 0]);
		for Y in 0..256i32 {
			for X in 0..256i32 {
				let D = (((X - 128) * (X - 128) + (Y - 128) * (Y - 128)) as f32).sqrt();
				if D < 100.0 {
					let I = ((Y * 256 + X) * 4) as usize;
					B.data[I..I + 4].copy_from_slice(&[30, 120, 220, 255]);
				}
			}
		}
		let Mean = |F: &Bgra| {
			let N = (F.width * F.height) as f32;
			F.data.as_chunks::<4>().0.iter().map(|P| P[2] as f32 * P[3] as f32 / 255.0).sum::<f32>() / N
		};
		let Sizes = [44u32, 55, 69];
		let Made = levels(&B, &Sizes);
		assert_eq!(Made.iter().map(|F| F.width).collect::<Vec<_>>(), Sizes);
		let Reference = Mean(&B);
		for F in &Made {
			assert!((Mean(F) - Reference).abs() / Reference < 0.02, "{}: {} against {}", F.width, Mean(F), Reference);
		}

	}

	#[test]
	fn a_wide_picture_is_centred_on_a_transparent_square() {

		let F = square(&solid(64, 32, [1, 2, 3, 255]), 44);
		assert_eq!((F.width, F.height), (44, 44));
		assert_eq!(at(&F, 22, 22), [1, 2, 3, 255]);
		assert_eq!(at(&F, 22, 0)[3], 0, "above the picture");
		assert_eq!(at(&F, 22, 43)[3], 0, "below the picture");
		assert_eq!(at(&F, 0, 22)[3], 255, "the width is used in full");

	}

	#[test]
	fn a_small_picture_is_enlarged_to_the_size_without_a_panic() {
		for From in [1u32, 2, 3, 16, 32] {
			let F = square(&split(From, From, From / 2, [0, 255, 0, 255], [0, 0, 0, 0]), 69);
			assert_eq!((F.width, F.height, F.data.len()), (69, 69, 69 * 69 * 4));
		}
	}

	#[test]
	fn nonsense_input_gives_a_transparent_square_not_a_panic() {

		let F = square(&Bgra { width: 4, height: 4, data: vec![0; 3] }, 8);
		assert_eq!((F.width, F.height, F.data.len()), (8, 8, 256));
		assert!(F.data.iter().all(|&b| b == 0));
		let Z = square(&Bgra { width: 0, height: 0, data: vec![] }, 8);
		assert_eq!(Z.data.len(), 256);
		assert_eq!(resize(&solid(2, 2, [1, 1, 1, 255]), 0, 5).data.len(), 0);

	}

	#[test]
	fn the_taps_always_add_up_to_one_and_stay_inside_the_line() {
		for (s, D) in [(256usize, 69usize), (96, 44), (32, 137), (1, 9), (9, 1), (44, 44), (3, 2)] {
			for T in taps(s, D) {
				assert!(T.start + T.weights.len() <= s, "{s} -> {D}");
				assert!((T.weights.iter().sum::<f32>() - 1.0).abs() < 1e-4, "{s} -> {D}");
			}
		}
	}
}

use super::model::{IconBitmap, MAX_ICON_PX};

pub const MAX_SOURCE_PX: u32 = 2048;

pub fn from_color_and_mask(Color: &[u8], Mask: Option<&[u8]>, W: u32, H: u32) -> Option<Vec<u8>> {

	let N = (W as usize).checked_mul(H as usize)?.checked_mul(4)?;
	if Color.len() != N || Mask.is_some_and(|M| M.len() != N) {
		return None;
	}
	let mut Out = Color.to_vec();
	let HasAlpha = Color.as_chunks::<4>().0.iter().any(|P| P[3] != 0);
	if !HasAlpha {
		for (I, P) in Out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
			let Opaque = Mask.is_none_or(|M| M[I * 4] == 0);
			P[3] = if Opaque { 255 } else { 0 };
		}
	}
	Some(Out)

}

pub fn from_monochrome(Mask: &[u8], W: u32, H: u32) -> Option<Vec<u8>> {

	let Plane = (W as usize).checked_mul(H as usize)?.checked_mul(4)?;
	if Mask.len() != Plane.checked_mul(2)? {
		return None;
	}
	let (And, Xor) = Mask.split_at(Plane);
	let mut Out = vec![0u8; Plane];
	for I in 0..(Plane / 4) {
		let a = And[I * 4] != 0;
		let X = Xor[I * 4] != 0;
		let (V, Alpha) = match (a, X) {
			(true, false) => (0, 0),
			(false, false) => (0, 255),
			(false, true) => (255, 255),
			(true, true) => (255, 255),
		};
		Out[I * 4..I * 4 + 4].copy_from_slice(&[V, V, V, Alpha]);
	}
	Some(Out)

}

pub fn shrink_to_fit(Bgra: &[u8], W: u32, H: u32, Max: u32) -> Option<(u32, u32, Vec<u8>)> {

	if W == 0 || H == 0 || Bgra.len() != (W as usize).checked_mul(H as usize)?.checked_mul(4)? {
		return None;
	}
	if W <= Max && H <= Max {
		return Some((W, H, Bgra.to_vec()));
	}
	let Scale = f64::from(Max) / f64::from(W.max(H));
	let Tw = ((f64::from(W) * Scale).round() as u32).clamp(1, Max);
	let Th = ((f64::from(H) * Scale).round() as u32).clamp(1, Max);
	let mut Out = vec![0u8; (Tw * Th * 4) as usize];
	for Ty in 0..Th {
		let Y0 = (u64::from(Ty) * u64::from(H) / u64::from(Th)) as u32;
		let Y1 = ((u64::from(Ty + 1) * u64::from(H)).div_ceil(u64::from(Th)) as u32).clamp(Y0 + 1, H);
		for Tx in 0..Tw {
			let X0 = (u64::from(Tx) * u64::from(W) / u64::from(Tw)) as u32;
			let X1 = ((u64::from(Tx + 1) * u64::from(W)).div_ceil(u64::from(Tw)) as u32).clamp(X0 + 1, W);
			let (mut B, mut G, mut R, mut a, mut N) = (0u64, 0u64, 0u64, 0u64, 0u64);
			for Sy in Y0..Y1 {
				for Sx in X0..X1 {
					let P = ((Sy * W + Sx) * 4) as usize;
					let Al = u64::from(Bgra[P + 3]);
					B += u64::from(Bgra[P]) * Al;
					G += u64::from(Bgra[P + 1]) * Al;
					R += u64::from(Bgra[P + 2]) * Al;
					a += Al;
					N += 1;
				}
			}
			let O = ((Ty * Tw + Tx) * 4) as usize;
			if let (Some(Bb), Some(Gg), Some(Rr)) = (B.checked_div(a), G.checked_div(a), R.checked_div(a)) {
				Out[O] = Bb as u8;
				Out[O + 1] = Gg as u8;
				Out[O + 2] = Rr as u8;
			}
			Out[O + 3] = (a / N.max(1)) as u8;
		}
	}
	Some((Tw, Th, Out))

}

pub fn to_icon_bitmap(Bgra: Vec<u8>, W: u32, H: u32) -> Option<IconBitmap> {

	if W == 0 || H == 0 || W > MAX_SOURCE_PX || H > MAX_SOURCE_PX {
		return None;
	}
	let (Tw, Th, Data) = shrink_to_fit(&Bgra, W, H, MAX_ICON_PX)?;
	IconBitmap::new(Tw, Th, Data)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn px(B: u8, G: u8, R: u8, a: u8) -> [u8; 4] {
		[B, G, R, a]
	}

	#[test]
	fn a_colour_icon_with_alpha_keeps_its_alpha() {

		let Color: Vec<u8> = [px(1, 2, 3, 200), px(4, 5, 6, 0)].concat();
		let Mask: Vec<u8> = [px(255, 255, 255, 0), px(255, 255, 255, 0)].concat();
		let Out = from_color_and_mask(&Color, Some(&Mask), 2, 1).unwrap();
		assert_eq!(Out, Color, "alpha present: the mask is not looked at");

	}

	#[test]
	fn a_colour_icon_without_alpha_takes_it_from_the_mask() {

		let Color: Vec<u8> = [px(1, 2, 3, 0), px(4, 5, 6, 0)].concat();
		let Mask: Vec<u8> = [px(0, 0, 0, 0), px(255, 255, 255, 0)].concat();
		let Out = from_color_and_mask(&Color, Some(&Mask), 2, 1).unwrap();
		assert_eq!(Out[3], 255, "black in the mask is opaque");
		assert_eq!(Out[7], 0, "white in the mask is transparent");
		assert_eq!(&Out[0..3], &[1, 2, 3]);
		let Out = from_color_and_mask(&Color, None, 2, 1).unwrap();
		assert_eq!((Out[3], Out[7]), (255, 255));

	}

	#[test]
	fn wrong_sizes_are_refused() {

		assert!(from_color_and_mask(&[0; 7], None, 2, 1).is_none());
		assert!(from_color_and_mask(&[0; 8], Some(&[0; 4]), 2, 1).is_none());
		assert!(from_monochrome(&[0; 8], 2, 1).is_none(), "the mask must be twice as tall");
		assert!(from_color_and_mask(&[], None, u32::MAX, u32::MAX).is_none(), "no overflow on absurd sizes");
		assert!(shrink_to_fit(&[0; 3], 1, 1, 64).is_none());
		assert!(shrink_to_fit(&[], 0, 0, 64).is_none());

	}

	#[test]
	fn monochrome_planes() {

		let And: Vec<u8> = [255u8, 0, 0, 255].iter().flat_map(|&V| px(V, V, V, 0)).collect();
		let Xor: Vec<u8> = [0u8, 0, 255, 255].iter().flat_map(|&V| px(V, V, V, 0)).collect();
		let Out = from_monochrome(&[And, Xor].concat(), 4, 1).unwrap();
		assert_eq!(&Out[0..4], &[0, 0, 0, 0], "AND 1, XOR 0: transparent");
		assert_eq!(&Out[4..8], &[0, 0, 0, 255], "AND 0, XOR 0: black");
		assert_eq!(&Out[8..12], &[255, 255, 255, 255], "AND 0, XOR 1: white");
		assert_eq!(&Out[12..16], &[255, 255, 255, 255], "AND 1, XOR 1: inverted, drawn white");

	}

	#[test]
	fn a_picture_that_fits_is_left_alone() {

		let Src = vec![9u8; 16 * 16 * 4];
		let (W, H, Out) = shrink_to_fit(&Src, 16, 16, 64).unwrap();
		assert_eq!((W, H), (16, 16));
		assert_eq!(Out, Src);
		let (W, H, _) = shrink_to_fit(&vec![0u8; 64 * 64 * 4], 64, 64, 64).unwrap();
		assert_eq!((W, H), (64, 64));

	}

	#[test]
	fn a_big_picture_shrinks_keeping_the_aspect_and_the_colour() {

		let Src: Vec<u8> = px(10, 20, 30, 255).iter().copied().cycle().take(256 * 256 * 4).collect();
		let (W, H, Out) = shrink_to_fit(&Src, 256, 256, 64).unwrap();
		assert_eq!((W, H), (64, 64));
		assert!(Out.as_chunks::<4>().0.iter().all(|p| p == &[10, 20, 30, 255]), "a flat picture stays flat");
		let Src = vec![255u8; 200 * 100 * 4];
		let (W, H, Out) = shrink_to_fit(&Src, 200, 100, 64).unwrap();
		assert_eq!((W, H), (64, 32));
		assert_eq!(Out.len(), 64 * 32 * 4);
		let (W, H, _) = shrink_to_fit(&vec![255u8; 500 * 4], 500, 1, 64).unwrap();
		assert_eq!((W, H), (64, 1));

	}

	#[test]
	fn transparent_pixels_do_not_bleed_their_colour() {

		let Src = [px(0, 0, 255, 255), px(0, 255, 0, 0)].concat();
		let (W, H, Out) = shrink_to_fit(&Src, 2, 1, 1).unwrap();
		assert_eq!((W, H), (1, 1));
		assert_eq!(&Out[0..3], &[0, 0, 255], "the colour is that of the opaque pixel");
		assert_eq!(Out[3], 127, "half the alpha");

	}

	#[test]
	fn to_icon_bitmap_bounds() {

		let B = to_icon_bitmap(vec![255; 128 * 128 * 4], 128, 128).unwrap();
		assert_eq!((B.width, B.height), (64, 64));
		assert!(to_icon_bitmap(vec![0; 2049 * 4], 2049, 1).is_none(), "beyond the source limit");
		let Big = to_icon_bitmap(vec![200; 1024 * 1024 * 4], 1024, 1024).expect("a 1024 px icon is read");
		assert!(Big.width <= MAX_ICON_PX && Big.height <= MAX_ICON_PX && Big.width == Big.height, "{}x{}", Big.width, Big.height);
		assert!(to_icon_bitmap(vec![], 0, 0).is_none());
		assert!(to_icon_bitmap(vec![0; 10], 4, 4).is_none());

	}
}

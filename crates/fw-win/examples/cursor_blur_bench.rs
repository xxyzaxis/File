use std::time::Instant;

use fw_win::cursor_blur::{CursorImage, MAX_BOX, MAX_COPIES, Placed, render};

fn main() {

	let (W, H) = (64usize, 64usize);
	let mut Px = vec![0u32; W * H];
	for Y in 0..H {
		for X in 0..W {
			let D = ((X as f32 - 20.0).powi(2) + (Y as f32 - 20.0).powi(2)).sqrt();
			let A = (255.0 * (1.0 - (D - 16.0) / 6.0).clamp(0.0, 1.0)) as u32;
			let C = A * 3 / 4;
			Px[Y * W + X] = (A << 24) | (C << 16) | (C << 8) | C;
		}
	}
	let Img = CursorImage { w: W, h: H, hot_x: 0, hot_y: 0, px: Px }.cropped();
	let (W, H) = (Img.w, Img.h);
	let (Bw, Bh) = (600usize, 300usize);
	let Copies: Vec<Placed> = (0..MAX_COPIES)
		.map(|K| Placed { x: (K * (Bw - W) / (MAX_COPIES - 1)) as i32, y: (K * (Bh - H) / (MAX_COPIES - 1)) as i32, alpha: (255 * (K + 1) / (MAX_COPIES + 1)) as u8 })
		.collect();
	let Stride = (Bw + 127) / 128 * 128;
	assert!(Stride as i32 <= MAX_BOX);
	let mut Dst = vec![0u32; Stride * Bh];
	for _ in 0..200 {
		render(&mut Dst, Stride, Bw, Bh, &Img, &Copies);
	}
	let Frames = 5000;
	let T = Instant::now();
	for _ in 0..Frames {
		render(&mut Dst, Stride, Bw, Bh, &Img, &Copies);
		std::hint::black_box(&Dst);
	}
	let Us = T.elapsed().as_secs_f64() * 1e6 / Frames as f64;
	println!("{} copies of {W}x{H} over {Bw}x{Bh}: {Us:.1} us per frame ({:.2} % of a 144 Hz frame)", Copies.len(), Us / (1e6 / 144.0) * 100.0);

}

use std::io::Cursor;

use ssimulacra2::{ColorPrimaries, Rgb, TransferCharacteristic, compute_frame_ssimulacra2};

fn synthetic(W: u32, H: u32, Seed: u32) -> Vec<u8> {

	let mut Rng = Seed.wrapping_mul(2654435761).wrapping_add(12345);
	let mut Next = move || {
		Rng ^= Rng << 13;
		Rng ^= Rng >> 17;
		Rng ^= Rng << 5;
		Rng
	};
	let mut Px = Vec::with_capacity((W * H * 4) as usize);
	for Y in 0..H {
		for X in 0..W {
			let (Fx, Fy) = (X as f32 / W as f32, Y as f32 / H as f32);
			let mut R = 255.0 * Fx;
			let mut G = 255.0 * (0.5 + 0.5 * (Fx * 6.0 + Fy * 3.0).sin());
			let mut B = 255.0 * Fy;
			if (Fx - 0.5).powi(2) + (Fy - 0.5).powi(2) < 0.04 {
				R = 230.0;
				G = 60.0;
				B = 40.0;
			}
			if X % 16 < 8 && Fy > 0.7 {
				R = 20.0;
				G = 20.0;
				B = 30.0;
			}
			if Fy < 0.2 {
				let N = (Next() % 41) as f32 - 20.0;
				R += N;
				G += N;
				B += N;
			}
			Px.extend_from_slice(&[R.clamp(0.0, 255.0) as u8, G.clamp(0.0, 255.0) as u8, B.clamp(0.0, 255.0) as u8, 255]);
		}
	}
	Px

}

fn solid(W: u32, H: u32, C: [u8; 3]) -> Vec<u8> {
	(0..W * H).flat_map(|_| [C[0], C[1], C[2], 255]).collect()
}

fn noise(W: u32, H: u32) -> Vec<u8> {

	let mut S = 0x1234_5678u32;
	(0..W * H * 4)
		.map(|I| {
			S ^= S << 13;
			S ^= S >> 17;
			S ^= S << 5;
			if I % 4 == 3 { 255 } else { (S >> 8) as u8 }
		})
		.collect()

}

fn gradient(W: u32, H: u32) -> Vec<u8> {
	(0..W * H).flat_map(|I| [(I % W * 255 / W.max(1)) as u8, (I / W * 255 / H.max(1)) as u8, 128, 255]).collect()
}

fn decode_oxide(Bytes: &[u8]) -> (u32, u32, Vec<u8>) {

	let mut Img = jxl_oxide::JxlImage::builder().read(Cursor::new(Bytes)).expect("jxl-oxide reads the file");
	Img.request_color_encoding(jxl_oxide::EnumColourEncoding::srgb(jxl_oxide::RenderingIntent::Relative));
	let R = Img.render_frame(0).expect("jxl-oxide decodes the frame");
	let Fb = R.image_all_channels();
	let Ch = Fb.channels();
	let Rgb = Fb
		.buf()
		.chunks_exact(Ch)
		.flat_map(|C| [C[0], C[1], C[2]].map(|V| (V * 255.0 + 0.5).clamp(0.0, 255.0) as u8))
		.collect();
	(Fb.width() as u32, Fb.height() as u32, Rgb)

}

fn decode_jxl_rs(Bytes: &[u8]) -> (u32, u32, Vec<u8>) {

	let D = jxl_image_rs_integration::JxlDecoder::new(Cursor::new(Bytes)).expect("jxl-rs reads the file");
	let Img = image::DynamicImage::from_decoder(D).expect("jxl-rs decodes the picture").to_rgb8();
	(Img.width(), Img.height(), Img.into_raw())

}

fn score(W: u32, H: u32, ARgba: &[u8], BRgb: &[u8]) -> f64 {

	let A: Vec<[f32; 3]> = ARgba.chunks_exact(4).map(|C| [C[0] as f32 / 255.0, C[1] as f32 / 255.0, C[2] as f32 / 255.0]).collect();
	let B: Vec<[f32; 3]> = BRgb.chunks_exact(3).map(|C| [C[0] as f32 / 255.0, C[1] as f32 / 255.0, C[2] as f32 / 255.0]).collect();
	let Mk = |D| Rgb::new(D, W as usize, H as usize, TransferCharacteristic::SRGB, ColorPrimaries::BT709).unwrap();
	if W < 8 || H < 8 {
		let Worst = A.iter().zip(&B).flat_map(|(P, Q)| (0..3).map(|I| (P[I] - Q[I]).abs())).fold(0.0f32, f32::max);
		return 100.0 - Worst as f64 * 100.0;
	}
	compute_frame_ssimulacra2(Mk(A), Mk(B)).unwrap()

}

fn check(Name: &str, W: u32, H: u32, Px: &[u8], Quality: f32, Min: f64) {

	let Bytes = fw_jxl::encode(W, H, Px, false, Quality).unwrap();
	for (Who, Dec) in [("jxl-oxide", decode_oxide as fn(&[u8]) -> _), ("jxl-rs", decode_jxl_rs)] {
		let (Dw, Dh, Rgb) = Dec(&Bytes);
		assert_eq!((Dw, Dh), (W, H), "{Name}: {Who} says the size is {Dw}x{Dh}");
		let S = score(W, H, Px, &Rgb);
		eprintln!("{Name:<14} {W}x{H} q{Quality}: {} bytes, {Who} SSIMULACRA2 {S:.1}", Bytes.len());
		assert!(S > Min, "{Name}: {Who} scores {S:.1}, wanted more than {Min}");
	}

}

#[test]
fn synthetic_photo_like() {

	check("synthetic", 256, 256, &synthetic(256, 256, 1), 90.0, 70.0);
	check("synthetic", 200, 150, &synthetic(200, 150, 2), 90.0, 70.0);

}

#[test]
fn odd_sizes() {
	for (W, H) in [(1, 1), (7, 13), (8, 8), (9, 9), (17, 31), (64, 3), (3, 64), (100, 99)] {
		check("odd", W, H, &synthetic(W, H, 3), 90.0, if W.min(H) < 8 { 40.0 } else { 60.0 });
	}
}

#[test]
fn flat_colours() {

	check("flat white", 64, 64, &solid(64, 64, [255, 255, 255]), 90.0, 85.0);
	check("flat black", 64, 64, &solid(64, 64, [0, 0, 0]), 90.0, 85.0);
	check("flat colour", 64, 64, &solid(64, 64, [200, 40, 90]), 90.0, 85.0);

}

#[test]
fn gradients_and_noise() {

	check("gradient", 256, 256, &gradient(256, 256), 90.0, 70.0);
	check("noise", 128, 128, &noise(128, 128), 90.0, 30.0);

}

#[test]
fn the_ends_of_the_quality_scale() {

	let Px = synthetic(128, 96, 7);
	check("quality 100", 128, 96, &Px, 100.0, 90.0);
	check("quality 50", 128, 96, &Px, 50.0, 40.0);
	check("quality 0", 128, 96, &Px, 0.0, -50.0);
	let Sizes: Vec<usize> = [100.0, 90.0, 70.0, 40.0, 10.0].iter().map(|&Q| fw_jxl::encode(128, 96, &Px, false, Q).unwrap().len()).collect();
	assert!(Sizes.windows(2).all(|w| w[0] > w[1]), "{Sizes:?}");

}

#[test]
fn stripes_keep_their_direction() {

	let (W, H) = (64u32, 64u32);
	let Vertical: Vec<u8> = (0..W * H).flat_map(|I| { let X = (I % W) as f32; let V = (128.0 + 60.0 * (X * std::f32::consts::PI / 8.0).cos()) as u8; [V, V, V, 255] }).collect();
	let Horizontal: Vec<u8> = (0..W * H).flat_map(|I| { let Y = (I / W) as f32; let V = (128.0 + 60.0 * (Y * std::f32::consts::PI / 8.0).cos()) as u8; [V, V, V, 255] }).collect();
	{
		let Bytes = fw_jxl::encode(W, H, &Vertical, false, 90.0).unwrap();
		let (_, _, Rgb) = decode_oxide(&Bytes);
		eprintln!("orig row0: {:?}", (0..16).map(|X| Vertical[X * 4]).collect::<Vec<_>>());
		eprintln!("dec  row0: {:?}", (0..16).map(|X| Rgb[X * 3]).collect::<Vec<_>>());
		eprintln!("dec  row5: {:?}", (0..16).map(|X| Rgb[(5 * 64 + X) * 3]).collect::<Vec<_>>());
	}
	check("vertical stripes", W, H, &Vertical, 90.0, 60.0);
	check("horizontal stripes", W, H, &Horizontal, 90.0, 60.0);

}

fn with_alpha(W: u32, H: u32) -> Vec<u8> {

	let mut Px = synthetic(W, H, 5);
	for Y in 0..H {
		for X in 0..W {
			let (Fx, Fy) = (X as f32 / W as f32 - 0.5, Y as f32 / H as f32 - 0.5);
			let D = (Fx * Fx + Fy * Fy).sqrt();
			let A = ((0.42 - D) * 40.0).clamp(0.0, 1.0);
			Px[((Y * W + X) * 4 + 3) as usize] = (A * 255.0).round() as u8;
		}
	}
	Px

}

fn check_alpha(W: u32, H: u32) {

	let Px = with_alpha(W, H);
	let Bytes = fw_jxl::encode(W, H, &Px, true, 90.0).unwrap();
	let D = jxl_image_rs_integration::JxlDecoder::new(Cursor::new(&Bytes)).expect("jxl-rs reads the file");
	let RsOk = image::DynamicImage::from_decoder(D).map(|I| I.to_rgba8().into_raw());
	eprintln!("jxl-rs on {W}x{H}: {}", if RsOk.is_ok() { "ok".to_string() } else { format!("{:?}", RsOk.as_ref().err()) });
	let mut Img = jxl_oxide::JxlImage::builder().read(Cursor::new(&Bytes)).expect("jxl-oxide reads the file");
	Img.request_color_encoding(jxl_oxide::EnumColourEncoding::srgb(jxl_oxide::RenderingIntent::Relative));
	let R = Img.render_frame(0).expect("jxl-oxide decodes the frame");
	let Fb = R.image_all_channels();
	assert_eq!(Fb.channels(), 4, "colour and alpha");
	let Ox: Vec<u8> = Fb.buf().iter().map(|V| (V * 255.0 + 0.5).clamp(0.0, 255.0) as u8).collect();
	let D = jxl_image_rs_integration::JxlDecoder::new(Cursor::new(&Bytes)).expect("jxl-rs reads the file");
	let Rs = image::DynamicImage::from_decoder(D).expect("jxl-rs decodes the picture").to_rgba8().into_raw();
	for (Who, Dec) in [("jxl-oxide", &Ox), ("jxl-rs", &Rs)] {
		let (mut Sum, mut N) = (0i64, 0i64);
		for (A, B) in Px.chunks_exact(4).zip(Dec.chunks_exact(4)) {
			assert_eq!(A[3], B[3], "{Who}: alpha must be exact");
			if A[3] == 255 {
				for I in 0..3 {
					Sum += (A[I] as i32 - B[I] as i32).abs() as i64;
					N += 1;
				}
			}
		}
		let Mean = Sum as f64 / N.max(1) as f64;
		eprintln!("alpha {W}x{H}: {} bytes, {Who}: alpha exact, mean colour error on opaque pixels {Mean:.2}", Bytes.len());
		assert!(Mean < 6.0, "{Who}: colour error {Mean}");
	}

}

#[test]
fn alpha_is_exact() {

	check_alpha(100, 80);
	check_alpha(256, 256);
	check_alpha(257, 100);
	check_alpha(600, 300);
	check_alpha(1, 1);

}

fn check_big(W: u32, H: u32, Alpha: bool) {

	let Px = if Alpha { with_alpha(W, H) } else { synthetic(W, H, 9) };
	let Tuned = |Threads| {
		let mut T = fw_jxl::Tuning::from_quality(85.0);
		T.threads = Threads;
		T
	};
	let One = fw_jxl::encode_tuned(W, H, &Px, Alpha, &Tuned(1)).unwrap();
	let Many = fw_jxl::encode_tuned(W, H, &Px, Alpha, &Tuned(4)).unwrap();
	assert!(One == Many, "{W}x{H}: one thread and four give different bytes");
	let Rs = {
		let D = jxl_image_rs_integration::JxlDecoder::new(Cursor::new(&One)).expect("jxl-rs reads the file");
		image::DynamicImage::from_decoder(D).expect("jxl-rs decodes the picture").to_rgba8().into_raw()
	};
	let (Ow, Oh, Ox) = decode_oxide(&One);
	assert_eq!((Ow, Oh), (W, H));
	for (Who, A, Stride) in [("jxl-rs", &Rs, 4usize), ("jxl-oxide", &Ox, 3usize)] {
		let (mut Sum, mut N) = (0u64, 0u64);
		for (P, Q) in Px.chunks_exact(4).zip(A.chunks_exact(Stride)) {
			if Alpha {
				if Stride == 4 {
					assert_eq!(P[3], Q[3], "{Who}: alpha must be exact");
				}
				if P[3] != 255 {
					continue;
				}
			}
			for I in 0..3 {
				Sum += (P[I] as i32 - Q[I] as i32).unsigned_abs() as u64;
				N += 1;
			}
		}
		let Mean = Sum as f64 / N.max(1) as f64;
		eprintln!("big {W}x{H} alpha {Alpha}: {} bytes, {Who} mean error {Mean:.2}", One.len());
		assert!(Mean < 6.0, "{Who}: mean error {Mean}");
	}

}

#[test]
fn sixteen_by_sixteen_blocks_decode_right() {

	let mut T = fw_jxl::Tuning::from_quality(85.0);
	T.big_min_pixels = 0;
	T.big_bias = 1.3;
	T.big_max_nonzero = 1000;
	for (Name, W, H, Px) in [
		("gradient", 256u32, 256u32, gradient(256, 256)),
		("synthetic", 300, 200, synthetic(300, 200, 11)),
		("odd", 77, 51, synthetic(77, 51, 12)),
		("flat", 64, 64, solid(64, 64, [30, 90, 200])),
	] {
		let Big = fw_jxl::encode_tuned(W, H, &Px, false, &T).unwrap();
		let mut Small = T.clone();
		Small.big_blocks = false;
		let Small = fw_jxl::encode_tuned(W, H, &Px, false, &Small).unwrap();
		assert_ne!(Big, Small, "{Name}: no 16x16 block was taken");
		for (Who, Dec) in [("jxl-oxide", decode_oxide as fn(&[u8]) -> _), ("jxl-rs", decode_jxl_rs)] {
			let (_, _, Rgb) = Dec(&Big);
			let S = score(W, H, &Px, &Rgb);
			let (_, _, Rgb) = Dec(&Small);
			let SSmall = score(W, H, &Px, &Rgb);
			eprintln!("{Name:<10} {W}x{H}: {} bytes ({} with 8x8 only), {Who} SSIMULACRA2 {S:.1} ({SSmall:.1})", Big.len(), Small.len());
			assert!(S > SSmall - 3.0, "{Name}: {Who} scores {S:.1} against {SSmall:.1}");
		}
	}

}

#[test]
fn just_over_one_low_frequency_group() {

	check_big(700, 500, false);
	check_big(2049, 40, false);
	check_big(40, 2049, false);
	check_big(2100, 300, true);

}

#[test]
fn errors_instead_of_panics() {

	use fw_jxl::Error;
	assert_eq!(fw_jxl::encode(0, 5, &[], false, 80.0), Err(Error::EmptyPicture));
	assert_eq!(fw_jxl::encode(4, 4, &[0; 10], false, 80.0), Err(Error::BufferTooShort { needed: 64, got: 10 }));
	assert_eq!(fw_jxl::encode(u32::MAX, 4, &[], false, 80.0), Err(Error::TooLarge));

}

#[test]
#[ignore = "big: cargo test --release -p fw-jxl -- --ignored"]
fn very_big_pictures() {

	check_big(4096, 3072, false);
	check_big(5001, 2049, false);
	check_big(4200, 2300, true);

}

#[test]
fn bigger_than_a_group() {
	check("synthetic", 600, 400, &synthetic(600, 400, 4), 90.0, 70.0);
}

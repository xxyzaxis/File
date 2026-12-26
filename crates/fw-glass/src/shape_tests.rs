use super::gpu::{self, Geometry, Look, clamp_rect, fingerprint_texels};
use super::tests::{bare_optics, can_draw, drivers, picture, px, with_renderer};
use super::*;

fn geo(Window: (i32, i32, u32, u32), Shape: Option<[f32; 4]>, Shadow: Option<Shadow>, Radius: f32) -> Geometry {
	Geometry { w: Window.2, h: Window.3, origin: (Window.0, Window.1), scale: 1.0, radius_px: Radius, cut_corners: true, shape: Shape, shadow: Shadow, notch_ear: None }
}

fn draw(Src: &[u8], Sw: u32, Sh: u32, G: &Geometry, look: &Look, Warp: bool) -> Vec<u8> {
	with_renderer(Warp, |R| unsafe { gpu::render_on(R, Src, Sw, Sh, G, look) }).expect("render")
}

#[test]
fn the_glass_rectangle_is_the_shape_cut_to_the_window() {

	let G = |Shape| geo((0, 0, 400, 200), Shape, None, 24.0);
	assert_eq!(G(None).glass_rect(), [0.0, 0.0, 400.0, 200.0], "no shape: the whole window, as always");
	assert_eq!(G(Some([28.0, 28.0, 300.0, 48.0])).glass_rect(), [28.0, 28.0, 300.0, 48.0]);
	assert_eq!(G(Some([350.0, 150.0, 100.0, 100.0])).glass_rect(), [350.0, 150.0, 50.0, 50.0]);
	assert_eq!(G(Some([-20.0, -10.0, 60.0, 40.0])).glass_rect(), [0.0, 0.0, 40.0, 30.0]);
	assert_eq!(G(Some([500.0, 0.0, 10.0, 10.0])).glass_rect()[2], 0.0);
	assert_eq!(G(Some([10.0, 10.0, -50.0, 20.0])).glass_rect()[2], 0.0);
	assert_eq!(G(Some([f32::NAN, 0.0, 10.0, 10.0])).glass_rect(), [0.0; 4]);
	assert_eq!(G(Some([0.0, 0.0, f32::INFINITY, 10.0])).glass_rect(), [0.0; 4]);
	assert_eq!(clamp_rect([1.0, 2.0, 3.0, 4.0], 10.0, 10.0), [1.0, 2.0, 3.0, 4.0]);

}

#[test]
fn options_with_a_shape_are_cleaned_up() {

	let O = GlassOptions { shape: Some([f32::NAN, 1.0, 2.0, 3.0]), ..GlassOptions::window(true) }.sanitized();
	assert_eq!(O.shape, Some([0.0; 4]), "a shape that is not a number draws nothing, not the whole window");
	let O = GlassOptions { shape: Some([5.0, 6.0, -7.0, 8.0]), ..GlassOptions::window(true) }.sanitized();
	assert_eq!(O.shape, Some([5.0, 6.0, 0.0, 8.0]));
	assert_eq!(GlassOptions::window(true).sanitized().shape, None);
	let With = |S| GlassOptions { shadow: Some(S), ..GlassOptions::window(true) }.sanitized().shadow;
	assert_eq!(With(Shadow::SOFT), Some(Shadow::SOFT));
	assert_eq!(With(Shadow { opacity: 0.0, ..Shadow::SOFT }), None);
	assert_eq!(With(Shadow { blur: 0.0, ..Shadow::SOFT }), None);
	assert_eq!(With(Shadow { opacity: f32::NAN, ..Shadow::SOFT }), None);
	assert_eq!(With(Shadow { dy: f32::INFINITY, ..Shadow::SOFT }), None);
	assert_eq!(With(Shadow { opacity: 3.0, ..Shadow::SOFT }).map(|S| S.opacity), Some(1.0));
	let A = GlassOptions { shape: Some([1.0, 2.0, 3.0, 4.0]), shadow: Some(Shadow::SOFT), ..GlassOptions::window(true) };
	assert!(A.only_the_shape_differs(&GlassOptions { shape: Some([9.0, 2.0, 30.0, 4.0]), ..A }));
	assert!(A.only_the_shape_differs(&GlassOptions { shadow: None, ..A }));
	assert!(!A.only_the_shape_differs(&GlassOptions { dark: false, ..A }));
	assert!(!A.only_the_shape_differs(&GlassOptions { radius_px: Some(3.0), ..A }));
	assert!(!A.only_the_shape_differs(&GlassOptions { cut_corners: true, ..A }));
	let R = GlassOptions { radius_px: Some(24.0), cut_corners: true, ..A };
	assert!(R.only_the_shape_and_radius_differ(&GlassOptions { radius_px: Some(9.0), shape: Some([9.0, 2.0, 30.0, 40.0]), ..R }));
	assert!(!R.only_the_shape_and_radius_differ(&GlassOptions { radius_px: Some(9.0), ..R }), "a radius without a new shape is a DPI change");
	assert!(!R.only_the_shape_and_radius_differ(&GlassOptions { radius_px: Some(9.0), shape: Some([9.0, 2.0, 30.0, 40.0]), dark: false, ..R }));
	assert!(!A.only_the_shape_and_radius_differ(&GlassOptions { radius_px: Some(9.0), shape: Some([9.0, 2.0, 30.0, 40.0]), ..A }), "no radius asked for: the system's");

}

#[test]
fn the_shadow_falls_smoothly_from_the_outline_to_nothing() {

	let S = Shadow::SOFT;
	assert_eq!((S.opacity, S.dy, S.blur), (0.26, 4.0, 22.0));
	assert!((S.alpha(0.0) - 0.26).abs() < 1e-6, "at the outline: 26 %");
	assert_eq!(S.alpha(-10.0), 0.26, "under the moved shape (just below the glass) it is as dark as at the outline");
	assert_eq!(S.alpha(22.0), 0.0);
	assert_eq!(S.alpha(500.0), 0.0);
	let mut Last = S.alpha(0.0);
	let mut MaxStep = 0.0f32;
	for I in 1..=220 {
		let A = S.alpha(I as f32 / 10.0);
		assert!(A <= Last + 1e-7 && (0.0..=0.26 + 1e-6).contains(&A), "monotonic, in range at {I}");
		MaxStep = MaxStep.max(Last - A);
		Last = A;
	}
	assert!(MaxStep < 0.006, "no jump anywhere: {MaxStep}");
	assert!((S.alpha(0.0) - S.alpha(0.1)).abs() < 1e-4 && (S.alpha(21.9) - S.alpha(22.0)).abs() < 1e-4);
	assert!((S.alpha(11.0) - 0.13).abs() < 1e-6);
	let BelowEdge = S.alpha(10.0 - S.dy);
	let AboveEdge = S.alpha(10.0 + S.dy);
	assert!(BelowEdge > AboveEdge);
	assert_eq!(S.reach(), 26.0);

}

#[test]
fn the_shape_is_placed_by_its_centre() {

	for (Win, Shape, WantSub) in [
		((600u32, 200u32), [28.0f32, 28.0, 300.0, 48.0], (28.0 + 150.0 - 300.0, 28.0 + 24.0 - 100.0)),
		((600, 200), [0.0, 0.0, 600.0, 200.0], (0.0, 0.0)),
		((601, 200), [10.5, 20.0, 100.0, 50.0], (10.5 + 50.0 - 300.5, 20.0 + 25.0 - 100.0)),
	] {
		let G = geo((0, 0, Win.0, Win.1), Some(Shape), None, 24.0);
		assert_eq!(G.centre_shift(), [WantSub.0, WantSub.1]);
	}
	let W = geo((0, 0, 1100, 640), None, None, 8.0);
	assert_eq!(W.centre_shift(), [0.0, 0.0]);

}

#[test]
fn the_loop_guard_reads_the_shapes_backdrop_not_the_windows() {

	let Pad = 96u32;
	let Level = 3u32;
	let Size = (512u32 >> Level, 512u32 >> Level);
	assert_eq!(fingerprint_texels([0.0, 0.0, 300.0, 100.0], Pad, Level, Size), (0, 62, 0, 37));
	assert_eq!(fingerprint_texels([128.0, 40.0, 100.0, 48.0], Pad, Level, Size), (16, 53, 5, 35));
	assert_eq!(fingerprint_texels([400.0, 200.0, 500.0, 500.0], Pad, Level, Size), (50, 64, 25, 64));
	let (X0, X1, Y0, Y1) = fingerprint_texels([0.0; 4], 0, Level, Size);
	assert!(X1 >= X0 && Y1 >= Y0);
	let (X0, X1, _, _) = fingerprint_texels([1000.0, 0.0, 10.0, 10.0], Pad, Level, Size);
	assert!(X1 >= X0);
	assert_ne!(fingerprint_texels([100.0, 40.0, 300.0, 48.0], Pad, Level, Size), fingerprint_texels([60.0, 40.0, 380.0, 48.0], Pad, Level, Size));

}

#[test]
fn the_brightness_looks_at_the_texels_of_the_shape_the_fingerprint_hashes() {

	let Pad = 96u32;
	for Level in 0..6u32 {
		let Size = (((1024u32) >> Level).max(1), ((768u32) >> Level).max(1));
		for Shape in [[0.0, 0.0, 300.0, 100.0], [128.0, 40.0, 100.0, 48.0], [28.0, 28.0, 300.0, 48.0], [400.0, 200.0, 500.0, 500.0], [3.0, 5.0, 7.0, 9.0]] {
			let (Fx0, Fx1, Fy0, Fy1) = fingerprint_texels(Shape, Pad, Level, Size);
			let (Lx0, Ly0, Lx1, Ly1) = luma::glass_texels(Level, Pad, Shape, Size.0, Size.1);
			assert!(Lx0 < Lx1 && Ly0 < Ly1, "level {Level}, {Shape:?}: the shape has a texel");
			assert!(Fx0 <= Lx0 && Lx1 <= Fx1 && Fy0 <= Ly0 && Ly1 <= Fy1, "level {Level}, {Shape:?}: brightness {Lx0}..{Lx1} x {Ly0}..{Ly1} inside hash {Fx0}..{Fx1} x {Fy0}..{Fy1}");
		}
	}
	assert_ne!(luma::glass_texels(2, Pad, [28.0, 28.0, 300.0, 48.0], 128, 128), luma::glass_texels(2, Pad, [0.0, 0.0, 356.0, 104.0], 128, 128));
	assert_eq!(luma::glass_texels(0, Pad, [0.0, 0.0, 300.0, 200.0], 512, 512), (96, 96, 396, 296));
	assert_eq!(luma::glass_texels(0, Pad, [28.0, 20.0, 300.0, 48.0], 512, 512), (124, 116, 424, 164));
	assert_eq!(luma::glass_texels(2, Pad, [10.0, 10.0, 0.0, 30.0], 128, 128), (0, 0, 0, 0));
	assert_eq!(luma::glass_texels(2, Pad, [f32::NAN, 0.0, 30.0, 30.0], 128, 128), (0, 0, 0, 0));
	assert_eq!(luma::glass_texels(2, Pad, [0.0; 4], 128, 128), (0, 0, 0, 0));

}

#[test]
fn the_brightness_under_a_shape_is_that_of_the_shape_and_not_of_its_window() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (700u32, 600u32);
	let Window = (100, 100, 300, 200);
	let Shape = [60.0, 70.0, 120.0, 48.0];
	let WithShape = geo(Window, Some(Shape), None, 24.0);
	let Plain = geo(Window, None, None, 8.0);
	let look = Look::regular(false, &LookParams::DEFAULT);
	let InWindow = |X: u32, Y: u32| (100..400).contains(&X) && (100..300).contains(&Y);
	let NearShape = |X: u32, Y: u32| (148..292).contains(&X) && (158..230).contains(&Y);
	let BehindShape = |X: u32, Y: u32| (160..280).contains(&X) && (170..218).contains(&Y);
	with_renderer(true, |R| unsafe {
		let Measure = |G: &Geometry, Data: &[u8]| {
			let Region = gpu::Region::new(&R.g, G.w, G.h, gpu::region_pad(G.scale)).expect("region");
			let Src = gpu::Source::new(&R.g, Sw, Sh, Some(Data)).expect("source");
			gpu::prep(R, &Region, &Src, G, &look, false);
			Region.read_back(&R.g, G.glass_rect()).expect("read back").luma.expect("a glass has texels")
		};
		let WhiteBehindTheShape = picture(Sw, Sh, |X, Y| if BehindShape(X, Y) { [255, 255, 255] } else { [0, 0, 0] });
		let WhiteInTheMargin = picture(Sw, Sh, |X, Y| if InWindow(X, Y) && !NearShape(X, Y) { [255, 255, 255] } else { [0, 0, 0] });
		let A = Measure(&WithShape, &WhiteBehindTheShape);
		let B = Measure(&WithShape, &WhiteInTheMargin);
		let C = Measure(&Plain, &WhiteInTheMargin);
		let D = Measure(&Plain, &WhiteBehindTheShape);
		println!("shape: white behind it {A:.3}, white in the margin {B:.3}; whole-window glass: margin {C:.3}, behind the shape's place {D:.3}");
		assert!(A > 0.8, "white behind the shape: {A}");
		assert!(B < 0.12, "white in the window's margin, not behind the shape: {B}");
		assert!(C > 0.5, "the same margin is most of a glass that is the whole window: {C}");
		assert!(D < 0.2, "a small bright place is little of the whole window: {D}");
		let Grey = picture(Sw, Sh, |X, Y| if BehindShape(X, Y) { [128, 128, 128] } else { [255, 255, 255] });
		let G = Measure(&WithShape, &Grey);
		assert!((0.3..0.7).contains(&G), "mid grey behind the shape, white around it: {G}");
	});

}

#[test]
fn a_shape_is_glass_inside_and_nothing_outside() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (700u32, 400u32);
	let Src = picture(Sw, Sh, |X, Y| [(X % 251) as u8, (Y % 241) as u8, 120]);
	let Window = (100, 80, 500u32, 200u32);
	let Shape = [60.0, 70.0, 300.0, 48.0];
	let look = Look::regular(true, &LookParams::DEFAULT).sized(48.0);
	for Warp in drivers() {
		let Out = draw(&Src, Sw, Sh, &geo(Window, Some(Shape), None, 24.0), &look, Warp);
		assert_eq!(Out.len(), (Window.2 * Window.3 * 4) as usize);
		assert_eq!(px(&Out, Window.2, 210, 94)[3], 255, "the centre of the shape (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 70, 94)[3], 255, "near the left end, in the middle of the capsule's end (warp {Warp})");
		let mut Visible = 0;
		for Y in 0..Window.3 {
			for X in 0..Window.2 {
				let (Fx, Fy) = (X as f32 + 0.5, Y as f32 + 0.5);
				let Outside = Fx < Shape[0] - 2.0 || Fx > Shape[0] + Shape[2] + 2.0 || Fy < Shape[1] - 2.0 || Fy > Shape[1] + Shape[3] + 2.0;
				if Outside && px(&Out, Window.2, X, Y) != [0, 0, 0, 0] {
					Visible += 1;
				}
			}
		}
		assert_eq!(Visible, 0, "{Visible} pixels outside the shape are not transparent (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 61, 71)[3], 0, "the shape's top left corner (warp {Warp})");
	}

}

#[test]
fn a_notch_ear_is_glass_inside_and_nothing_in_the_bite() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (700u32, 400u32);
	let Src = picture(Sw, Sh, |X, Y| [(X % 251) as u8, (Y % 241) as u8, 120]);
	let Window = (100, 80, 500u32, 200u32);
	let Shape = [60.0, 70.0, 300.0, 48.0];
	let mut G = geo(Window, Some(Shape), None, 24.0);
	G.notch_ear = Some([16.0, 70.0]);
	let look = Look::regular(true, &LookParams::DEFAULT).sized(48.0);
	for Warp in drivers() {
		let Out = draw(&Src, Sw, Sh, &G, &look, Warp);
		assert_eq!(px(&Out, Window.2, 58, 71)[3], 255, "the ear's kept sliver (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 57, 72)[3], 255, "the ear next to the shape's edge (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 46, 84)[3], 0, "inside the bite (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 50, 84)[3], 0, "the bite reaches the tab's bottom (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 40, 75)[3], 0, "left of the ear (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 59, 95)[3], 0, "below the ear, left of the shape (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 50, 65)[3], 0, "above the ear (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 361, 71)[3], 255, "the right ear's kept sliver (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 374, 84)[3], 0, "the right ear's bite (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 62, 72)[3], 255, "the left top corner square (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 358, 72)[3], 255, "the right top corner square (warp {Warp})");
		assert_eq!(px(&Out, Window.2, 63, 73)[3], 255, "deeper into the left cut (warp {Warp})");
	}

}

#[test]
fn the_backdrop_behind_a_shape_is_where_the_screen_has_it() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (700u32, 400u32);
	let Window = (100, 80, 500u32, 200u32);
	let Shape = [60.0f32, 70.0, 300.0, 48.0];
	let Screen = (100 + 60, 80 + 70, 300u32, 48u32);
	let Sharp = picture(Sw, Sh, |X, Y| [(X % 13 * 19) as u8, (Y % 7 * 36) as u8, ((X / 5 + Y / 3) % 2 * 200) as u8]);
	let Smooth = picture(Sw, Sh, |X, Y| [(X / 3) as u8, (Y / 2) as u8, 90]);
	for Warp in drivers() {
		for (Name, Src, look, Tolerance) in [
			("bare optics, sharp picture", &Sharp, Look { depth: 1.6, ..bare_optics() }, 3i32),
			("the settings' look, smooth picture", &Smooth, Look::regular(false, &LookParams::DEFAULT).sized(48.0), 4),
		] {
			let Inside = draw(Src, Sw, Sh, &geo(Window, Some(Shape), None, 24.0), &look, Warp);
			let Alone = draw(Src, Sw, Sh, &geo(Screen, None, None, 24.0), &look, Warp);
			let Rim = if Warp { 0 } else { 2 };
			let mut Worst = 0i32;
			for Y in Rim..48 - Rim {
				for X in Rim..300 - Rim {
					let A = px(&Inside, Window.2, 60 + X, 70 + Y);
					let B = px(&Alone, 300, X, Y);
					for C in 0..4 {
						Worst = Worst.max((A[C] as i32 - B[C] as i32).abs());
					}
				}
			}
			assert!(Worst <= Tolerance, "{Name}: a shape inside a window differs from the same glass alone by up to {Worst} (warp {Warp})");
		}
	}

}

#[test]
fn moving_the_shape_does_not_move_the_backdrop() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (700u32, 400u32);
	let Src = picture(Sw, Sh, |X, Y| [(X * 2 % 256) as u8, (Y * 3 % 256) as u8, ((X + Y) % 256) as u8]);
	let Window = (100, 80, 500u32, 260u32);
	let look = Look { blur: 0.0, ..bare_optics() };
	for Warp in drivers() {
		let A = draw(&Src, Sw, Sh, &geo(Window, Some([40.0, 50.0, 300.0, 120.0]), None, 24.0), &look, Warp);
		let B = draw(&Src, Sw, Sh, &geo(Window, Some([71.5, 62.5, 340.0, 120.0]), None, 24.0), &look, Warp);
		for Y in 108..125u32 {
			for X in 118..294u32 {
				let (P, Q) = (px(&A, Window.2, X, Y), px(&B, Window.2, X, Y));
				for C in 0..3 {
					assert!((P[C] as i32 - Q[C] as i32).abs() <= 1, "the picture behind the shape moved at ({X}, {Y}) channel {C} (warp {Warp})");
				}
			}
		}
	}

}

#[test]
fn the_shadow_is_outside_the_glass_and_follows_its_falloff() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (700u32, 400u32);
	let Src = picture(Sw, Sh, |X, Y| [(X % 251) as u8, (Y % 241) as u8, 120]);
	let Window = (100, 80, 500u32, 200u32);
	let Shape = [100.0f32, 60.0, 300.0, 72.0];
	let look = Look::regular(false, &LookParams::DEFAULT).sized(72.0);
	let S = Shadow::SOFT;
	for Warp in drivers() {
		let Plain = draw(&Src, Sw, Sh, &geo(Window, Some(Shape), None, 24.0), &look, Warp);
		let Shaded = draw(&Src, Sw, Sh, &geo(Window, Some(Shape), Some(S), 24.0), &look, Warp);
		let mut Changed = 0;
		for I in 0..Plain.len() / 4 {
			if Plain[I * 4 + 3] == 255 && Plain[I * 4..I * 4 + 4] != Shaded[I * 4..I * 4 + 4] {
				Changed += 1;
			}
		}
		assert_eq!(Changed, 0, "{Changed} pixels of the glass changed with the shadow on (warp {Warp})");
		let Mid = 250u32;
		for K in [0u32, 2, 6, 10, 14, 18, 24, 28] {
			let P = px(&Shaded, Window.2, Mid, 132 + K);
			let Want = (S.alpha(K as f32 + 0.5 - S.dy) * 255.0).round() as i32;
			assert!((P[3] as i32 - Want).abs() <= 3, "{K} px below the glass the shadow is {} of 255, the falloff says {Want} (warp {Warp})", P[3]);
			assert_eq!(&P[..3], &[0, 0, 0], "the shadow is black (premultiplied), {K} px below (warp {Warp})");
		}
		for K in [3u32, 8, 14, 20] {
			let P = px(&Shaded, Window.2, 100 - K, 96);
			let Want = (S.alpha(K as f32 - 0.5) * 255.0).round() as i32;
			assert!((P[3] as i32 - Want).abs() <= 4, "{K} px left of the glass the shadow is {} of 255, the falloff says {Want} (warp {Warp})", P[3]);
		}
		assert!(px(&Shaded, Window.2, Mid, 60 - 6)[3] < px(&Shaded, Window.2, Mid, 132 + 6)[3], "darker below than above (warp {Warp})");
		assert_eq!(px(&Shaded, Window.2, 5, 5), [0, 0, 0, 0], "the corner of the window (warp {Warp})");
		assert_eq!(px(&Shaded, Window.2, Mid, 132 + 40)[3], 0);
	}

}

#[test]
fn an_empty_shape_draws_nothing() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (300u32, 200u32);
	let Src = picture(Sw, Sh, |X, Y| [(X % 251) as u8, (Y % 241) as u8, 120]);
	let look = Look::regular(true, &LookParams::DEFAULT);
	for Shape in [[50.0f32, 50.0, 0.0, 0.0], [f32::NAN, 0.0, 10.0, 10.0], [500.0, 500.0, 10.0, 10.0]] {
		let Out = draw(&Src, Sw, Sh, &geo((0, 0, 200, 120), Some(Shape), None, 24.0), &look, true);
		assert!(Out.as_chunks::<4>().0.iter().all(|p| p[3] == 0), "{Shape:?} drew something");
	}

}

#[test]
fn a_shape_that_is_the_whole_window_is_the_plain_glass() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (500u32, 360u32);
	let Src = picture(Sw, Sh, |X, Y| [(X % 251) as u8, (Y % 241) as u8, 120]);
	let Window = (60, 40, 360u32, 280u32);
	let look = Look::regular(false, &LookParams::DEFAULT);
	for Warp in drivers() {
		let Whole = draw(&Src, Sw, Sh, &geo(Window, None, None, 8.0), &look, Warp);
		let Shaped = draw(&Src, Sw, Sh, &geo(Window, Some([0.0, 0.0, 360.0, 280.0]), None, 8.0), &look, Warp);
		assert!(Whole == Shaped, "the whole window as a shape differs from no shape (warp {Warp})");
	}

}

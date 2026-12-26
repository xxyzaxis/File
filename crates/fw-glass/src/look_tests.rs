use super::gpu::{Look, LensLook};
use super::tests::{bare_optics, can_draw, drivers, expected_centre, picture, px, render_with, step_width};
use super::*;

fn params(Frost: f32, Tint: f32, Refraction: f32, Saturation: f32) -> LookParams {
	LookParams { frost: Frost, tint: Tint, refraction: Refraction, saturation: Saturation }
}

fn shipped(Dark: bool) -> Look {
	Look {
		depth: 1.6,
		bezel: 0.421,
		max_bezel: 44.0,
		zoom: 1.0,
		dispersion: 0.0,
		blur: 10.351,
		saturate: 2.252,
		lum: if Dark { 0.80 } else { 1.0 },
		contrast: if Dark { 1.0 } else { 0.9 },
		tint: if Dark { [20.0 / 255.0, 20.0 / 255.0, 24.0 / 255.0, 0.10] } else { [1.0, 1.0, 1.0, 0.70] },
		rim: 0.25,
		rim_width: 0.3,
		shade: 0.03,
		light: -135.0,
		rim_frost: 0.12,
		lens: LensLook {
			frost: 4.0,
			rim_max: 10.0,
			rim_frac: 0.45,
			depth: 0.9,
			zoom: 1.04,
			bright: 1.08,
			tint: [1.0, 1.0, 1.0, if Dark { 0.10 } else { 0.70 + (1.0 - 0.70) * 0.4 }],
			highlight: 0.6,
			dark_line: 0.2,
			shadow: 0.22,
			shadow_dy: 1.5,
			shadow_blur: 8.0,
		},
	}
}

#[test]
fn the_default_settings_give_exactly_the_shipped_look() {

	for Dark in [false, true] {
		let Got = Look::regular(Dark, &LookParams::DEFAULT);
		let Want = shipped(Dark);
		assert_eq!(Got.depth, Want.depth, "depth (dark {Dark})");
		assert_eq!(Got.bezel, Want.bezel);
		assert_eq!(Got.max_bezel, Want.max_bezel);
		assert_eq!(Got.zoom, Want.zoom);
		assert_eq!(Got.dispersion, Want.dispersion);
		assert_eq!(Got.blur, Want.blur, "blur (dark {Dark})");
		assert_eq!(Got.saturate, Want.saturate, "saturate (dark {Dark})");
		assert_eq!(Got.lum, Want.lum, "lum (dark {Dark})");
		assert_eq!(Got.contrast, Want.contrast);
		assert_eq!(Got.tint, Want.tint, "tint (dark {Dark})");
		assert_eq!(Got.rim, Want.rim);
		assert_eq!(Got.rim_width, Want.rim_width);
		assert_eq!(Got.shade, Want.shade);
		assert_eq!(Got.light, Want.light);
		assert_eq!(Got.rim_frost, Want.rim_frost);
		assert_eq!(Got.lens, Want.lens, "lens (dark {Dark})");
		assert!(Got == Want);
		assert_eq!(LookParams::default(), LookParams::DEFAULT);
		assert_eq!((LookParams::DEFAULT.frost, LookParams::DEFAULT.tint, LookParams::DEFAULT.refraction, LookParams::DEFAULT.saturation), (52.0, 50.0, 67.0, 62.0));
	}
	assert!((Look::regular(false, &LookParams::DEFAULT).lens.tint[3] - 0.82).abs() < 1e-6);
	assert_eq!(Look::regular(true, &LookParams::DEFAULT).lens.tint[3], 0.10, "the dark lens keeps its numbers");

}

#[test]
fn the_ends_and_the_middle_of_each_setting() {

	let Near = |A: f32, B: f32| (A - B).abs() < 1e-5;
	for Dark in [false, true] {
		let D = LookParams::DEFAULT;
		assert_eq!(Look::regular(Dark, &LookParams { frost: 0.0, ..D }).blur, 0.0);
		assert!(Near(Look::regular(Dark, &LookParams { frost: 100.0, ..D }).blur, 20.0));
		assert!(Near(Look::regular(Dark, &LookParams { frost: 26.0, ..D }).blur, 10.351 / 2.0), "straight line below the default");
		assert!(Near(Look::regular(Dark, &LookParams { frost: 76.0, ..D }).blur, (10.351 + 20.0) / 2.0), "straight line above the default");
		assert_eq!(Look::regular(Dark, &LookParams { refraction: 0.0, ..D }).depth, 0.0);
		assert!(Near(Look::regular(Dark, &LookParams { refraction: 100.0, ..D }).depth, 2.4));
		assert!(Near(Look::regular(Dark, &LookParams { saturation: 0.0, ..D }).saturate, 1.0));
		assert!(Near(Look::regular(Dark, &LookParams { saturation: 100.0, ..D }).saturate, 3.0));
		let L = Look::regular(Dark, &LookParams { frost: 0.0, refraction: 0.0, saturation: 0.0, ..D });
		assert_eq!((L.tint, L.lum), (shipped(Dark).tint, shipped(Dark).lum));
	}
	let Tint = |T: f32, Dark: bool| Look::regular(Dark, &LookParams { tint: T, ..LookParams::DEFAULT });
	let (Z, Full) = (Tint(0.0, true), Tint(100.0, true));
	assert!(Z.tint[3] == 0.0 && Near(Z.lum, 1.0), "dark, tint 0: {} {}", Z.tint[3], Z.lum);
	assert!(Near(Full.tint[3], 0.20) && Near(Full.lum, 0.60), "dark, tint 100: {} {}", Full.tint[3], Full.lum);
	assert!(Near(Tint(25.0, true).tint[3], 0.05) && Near(Tint(25.0, true).lum, 0.90));
	assert!(Near(Tint(75.0, true).tint[3], 0.15) && Near(Tint(75.0, true).lum, 0.70));
	let (Z, Full) = (Tint(0.0, false), Tint(100.0, false));
	assert!(Z.tint[3] == 0.0 && Z.lum == 1.0);
	assert!(Near(Full.tint[3], 0.92) && Full.lum == 1.0, "light, tint 100: {}", Full.tint[3]);
	assert!(Near(Tint(25.0, false).tint[3], 0.35) && Near(Tint(75.0, false).tint[3], 0.81));

}

#[test]
fn values_outside_the_scale_are_cut_and_nan_is_the_default() {

	let D = LookParams::DEFAULT;
	let Top = LookParams { frost: 100.0, tint: 100.0, refraction: 100.0, saturation: 100.0 };
	let Bottom = LookParams { frost: 0.0, tint: 0.0, refraction: 0.0, saturation: 0.0 };
	for Dark in [false, true] {
		assert!(Look::regular(Dark, &params(250.0, 1e9, f32::INFINITY, 101.0)) == Look::regular(Dark, &Top), "above the scale");
		assert!(Look::regular(Dark, &params(-3.0, -1e9, f32::NEG_INFINITY, -0.5)) == Look::regular(Dark, &Bottom), "below the scale");
		assert!(Look::regular(Dark, &params(f32::NAN, f32::NAN, f32::NAN, f32::NAN)) == Look::regular(Dark, &D), "not a number");
	}
	assert_eq!(params(f32::NAN, 7.0, 300.0, -1.0).clamped(), params(52.0, 7.0, 100.0, 0.0));

}

#[test]
fn every_setting_makes_another_look_which_is_what_the_loop_guard_compares() {

	let D = LookParams::DEFAULT;
	for Dark in [false, true] {
		let Base = Look::regular(Dark, &D);
		for P in [LookParams { frost: 10.0, ..D }, LookParams { tint: 90.0, ..D }, LookParams { refraction: 10.0, ..D }, LookParams { saturation: 10.0, ..D }] {
			assert!(Look::regular(Dark, &P) != Base, "{P:?} (dark {Dark}) must be a different look");
		}
	}

}

#[test]
fn the_light_lens_veil_stays_above_the_panes_at_every_tint() {
	for T in 0..=100 {
		let L = Look::regular(false, &LookParams { tint: T as f32, ..LookParams::DEFAULT });
		assert!(L.lens.tint[3] > L.tint[3], "tint {T}: lens veil {} is not above the pane's {}", L.lens.tint[3], L.tint[3]);
		assert!(L.lens.tint[3] <= 1.0);
		let Dk = Look::regular(true, &LookParams { tint: T as f32, ..LookParams::DEFAULT });
		assert_eq!(Dk.lens.tint[3], 0.10, "the dark lens does not follow the tint (tint {T})");
	}
}

#[test]
fn a_small_piece_gets_its_rim_bounded_by_its_size_and_a_window_does_not() {

	use super::gpu::{RIM_BOUND_BELOW, rim_width};
	for Dark in [false, true] {
		let Base = Look::regular(Dark, &LookParams::DEFAULT);
		for S in [160.0f32, 161.0, 400.0, 640.0, 1440.0, f32::INFINITY, f32::NAN] {
			assert!(Base.sized(S) == Base, "a shape of {S} px must not change");
		}
		for S in [159.0f32, 104.0, 72.0, 48.0, 30.0, 0.0, -5.0] {
			let C = Base.sized(S);
			assert_eq!(C.bezel, 1.0 / 3.0, "bezel at {S}");
			assert!(C == Look { bezel: C.bezel, ..Base }, "something besides the rim's share changed at {S}");
		}
		assert!((rim_width(&Base.sized(48.0), 48.0) - 16.0).abs() < 1e-4);
		assert!((rim_width(&Base.sized(72.0), 72.0) - 24.0).abs() < 1e-4);
		assert!((rim_width(&Base.sized(640.0), 640.0) - 44.0).abs() < 1e-4);
		assert!((rim_width(&Base.sized(160.0), 160.0) - 44.0).abs() < 1e-4);
		let mut Last = 0.0f32;
		for S in 1..400 {
			let (Small, Old) = (rim_width(&Base.sized(S as f32), S as f32), rim_width(&Base, S as f32));
			assert!(Small <= Old + 1e-4, "the bound only ever narrows the band ({S})");
			assert!(S >= RIM_BOUND_BELOW as i32 || Small <= (S as f32 / 3.0).max(4.0) + 1e-4, "a third of the short side at most ({S}): {Small}");
			assert!(Small + 1e-4 >= Last, "the band never gets narrower as the shape grows ({S})");
			Last = Small;
		}
	}
	assert_eq!(Look::regular(true, &LookParams { refraction: 0.0, ..LookParams::DEFAULT }).sized(48.0).depth, 0.0);

}

#[test]
fn a_small_piece_keeps_a_clear_centre_and_a_bending_rim() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = picture(Sw, Sh, |_, Y| [(Y.saturating_sub(60) / 2).min(255) as u8, 0, 60]);
	let Rect = (150, 120, 300u32, 48u32);
	for Warp in drivers() {
		let WindowRim = bare_optics();
		let Bounded = WindowRim.sized(48.0);
		let Flat = Look { depth: 0.0, ..WindowRim };
		let Draw = |L: &Look| render_with(&Src, Sw, Sh, Rect, 24.0, L, Warp).expect("render");
		let (A, B, F) = (Draw(&WindowRim), Draw(&Bounded), Draw(&Flat));
		let X = Rect.2 / 2;
		let Clear = |Img: &[u8]| (0..Rect.3).filter(|&Y| (px(Img, Rect.2, X, Y)[2] as i32 - px(&F, Rect.2, X, Y)[2] as i32).abs() <= 1).count();
		let (WithWindowRim, WithBounded) = (Clear(&A), Clear(&B));
		assert!(WithBounded >= 14, "the bounded rim leaves only {WithBounded} of 48 rows clear (warp {Warp})");
		assert!(WithBounded > WithWindowRim + 4, "the window's rim leaves {WithWindowRim} rows clear, the bounded one {WithBounded}: no more room in the middle (warp {Warp})");
		let Shift = |Img: &[u8]| (1..8).map(|Y| (px(Img, Rect.2, X, Y)[2] as i32 - px(&F, Rect.2, X, Y)[2] as i32).abs()).max().unwrap_or(0);
		assert!(Shift(&B) >= 4, "the bounded rim does not bend (shift {}, warp {Warp})", Shift(&B));
		let Big = (100, 40, 320u32, 280u32);
		let W1 = render_with(&Src, Sw, Sh, Big, 8.0, &WindowRim, Warp).expect("render");
		let W2 = render_with(&Src, Sw, Sh, Big, 8.0, &WindowRim.sized(280.0), Warp).expect("render");
		assert!(W1 == W2, "a 280 px glass changed with the rule (warp {Warp})");
	}

}

#[test]
fn set_look_stores_the_cut_values() {

	assert_eq!(look(), LookParams::DEFAULT);
	set_look(params(250.0, f32::NAN, -4.0, 70.0));
	assert_eq!(look(), params(100.0, 50.0, 0.0, 70.0));
	set_look(params(100.0, 50.0, 0.0, 70.0));
	assert_eq!(look(), params(100.0, 50.0, 0.0, 70.0));
	set_look(LookParams::default());
	assert_eq!(look(), LookParams::DEFAULT);

}

#[test]
fn a_uniform_grey_follows_the_tint_and_frost_settings() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (480u32, 360u32);
	let Rect = (60, 40, 360u32, 280u32);
	let Src = picture(Sw, Sh, |_, _| [140; 3]);
	for Dark in [false, true] {
		for P in [params(52.0, 0.0, 67.0, 62.0), params(52.0, 100.0, 67.0, 62.0), params(52.0, 25.0, 67.0, 62.0), params(0.0, 50.0, 0.0, 0.0), params(100.0, 75.0, 100.0, 100.0)] {
			let look = Look::regular(Dark, &P);
			for Warp in drivers() {
				let Out = render_with(&Src, Sw, Sh, Rect, 8.0, &look, Warp).expect("render");
				let C = px(&Out, Rect.2, Rect.2 / 2, Rect.3 / 2);
				let Want = expected_centre(140, &look);
				for (I, Ch) in [2usize, 1, 0].into_iter().enumerate() {
					assert!((C[Ch] as f32 - Want[I]).abs() <= 2.0, "centre channel {I} is {} but the CPU says {:.1} ({P:?}, dark {Dark}, warp {Warp})", C[Ch], Want[I]);
				}
			}
		}
	}

}

#[test]
fn the_frost_setting_widens_an_edge() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = picture(Sw, Sh, |X, _| if X < 320 { [20; 3] } else { [230; 3] });
	let Rect = (120, 60, 400u32, 280u32);
	for Warp in drivers() {
		let Width = |Frost: f32| {
			let look = Look { blur: Look::regular(false, &params(Frost, 50.0, 67.0, 62.0)).blur, ..bare_optics() };
			step_width(&render_with(&Src, Sw, Sh, Rect, 8.0, &look, Warp).expect("render"), Rect.2, Rect.3 / 2)
		};
		let (Clear, Normal, Full) = (Width(0.0), Width(52.0), Width(100.0));
		assert!(Clear <= 3, "frost 0 is clear glass, yet the edge is {Clear} px wide (warp {Warp})");
		assert!((18..=38).contains(&Normal), "frost 52 should make the edge about 26 px wide, it is {Normal} (warp {Warp})");
		assert!((42..=64).contains(&Full), "frost 100 should make the edge about 51 px wide, it is {Full} (warp {Warp})");
	}

}

#[test]
fn the_refraction_setting_moves_the_rim() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = picture(Sw, Sh, |X, Y| [(X / 3) as u8, (Y / 2) as u8, 60]);
	let Rect = (160, 60, 320u32, 280u32);
	let Bare = |P: LookParams| Look { blur: 0.0, saturate: 1.0, lum: 1.0, contrast: 1.0, tint: [1.0, 1.0, 1.0, 0.0], rim: 0.0, shade: 0.0, ..Look::regular(false, &P) };
	for Warp in drivers() {
		let Draw = |L: &Look| render_with(&Src, Sw, Sh, Rect, 8.0, L, Warp).expect("render");
		let (none, Normal, Thick) = (Draw(&Bare(params(52.0, 50.0, 0.0, 62.0))), Draw(&Bare(LookParams::DEFAULT)), Draw(&Bare(params(52.0, 50.0, 100.0, 62.0))));
		let Flat = Draw(&Look { depth: 0.0, ..Bare(LookParams::DEFAULT) });
		assert!(none == Flat, "refraction 0 is not the same as a glass with no thickness (warp {Warp})");
		let Red = |Img: &[u8]| px(Img, Rect.2, 3, Rect.3 / 2)[2] as i32;
		let (A, B, C) = (Red(&none), Red(&Normal), Red(&Thick));
		assert!(A < B && B < C, "red at the rim: {A} (refraction 0), {B} (default), {C} (100) must rise (warp {Warp})");
	}

}

#[test]
fn the_saturation_setting_strengthens_the_colours() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (480u32, 360u32);
	let Rect = (60, 40, 360u32, 280u32);
	let Src = picture(Sw, Sh, |_, _| [200, 120, 90]);
	for Warp in drivers() {
		let Chroma = |S: f32| {
			let look = Look { tint: [1.0, 1.0, 1.0, 0.0], contrast: 1.0, ..Look::regular(false, &params(52.0, 50.0, 67.0, S)) };
			let P = px(&render_with(&Src, Sw, Sh, Rect, 8.0, &look, Warp).expect("render"), Rect.2, Rect.2 / 2, Rect.3 / 2);
			P[2].max(P[1]).max(P[0]) as i32 - P[2].min(P[1]).min(P[0]) as i32
		};
		let (Zero, Normal, Full) = (Chroma(0.0), Chroma(62.0), Chroma(100.0));
		assert!((Zero - 110).abs() <= 2, "saturation 0 changed the colours: chroma {Zero} (warp {Warp})");
		assert!(Zero < Normal && Normal < Full, "chroma {Zero} / {Normal} / {Full} must rise (warp {Warp})");
	}

}

#[test]
fn a_rim_cap_narrows_the_band_and_touches_nothing_else() {

	use super::gpu::rim_width;
	for Dark in [false, true] {
		let Base = Look::regular(Dark, &LookParams::DEFAULT);
		assert!(Base.rim_capped(None) == Base);
		assert!(Base.rim_capped(Some(f32::NAN)) == Base);
		assert!(Base.rim_capped(Some(f32::INFINITY)) == Base);
		let Wide = Base.sized(150.0);
		assert!((rim_width(&Wide, 150.0) - 44.0).abs() < 1e-4);
		let Thin = Wide.rim_capped(Some(8.0));
		assert!((rim_width(&Thin, 150.0) - 8.0).abs() < 1e-4);
		assert!(Thin == Look { max_bezel: Thin.max_bezel, ..Wide }, "only the band's cap changes");
		assert!((rim_width(&Wide.rim_capped(Some(1.0)), 150.0) - 4.0).abs() < 1e-4);
		assert!(Wide.rim_capped(Some(500.0)) == Wide);
	}

}

#[test]
fn a_rim_cap_belongs_to_one_window_and_goes_with_its_glass() {

	let (A, B) = (0x7e57_0001isize, 0x7e57_0002isize);
	assert_eq!(super::rim_cap(A), None);
	super::set_rim_cap(A, Some(8.0));
	assert_eq!(super::rim_cap(A), Some(8.0));
	assert_eq!(super::rim_cap(B), None);
	super::set_rim_cap(A, Some(f32::NAN));
	assert_eq!(super::rim_cap(A), None, "not a number takes the cap back");
	super::set_rim_cap(A, Some(6.0));
	super::detach(A);
	assert_eq!(super::rim_cap(A), None);
	super::set_rim_cap(0, Some(6.0));
	assert_eq!(super::rim_cap(0), None, "no window, no cap");

}

#[test]
fn tint_opacity_override_clamps_and_anchors_on_shipped_midpoint() {

	let Near = |A: f32, B: f32| (A - B).abs() < 1e-6;
	assert_eq!(super::tint_opacity_override(), None);
	super::set_tint_opacity_override(Some(1.5));
	assert_eq!(super::tint_opacity_override(), Some(1.0));
	super::set_tint_opacity_override(Some(f32::NAN));
	assert_eq!(super::tint_opacity_override(), None);

	for Dark in [false, true] {
		let mut Mid = Look::regular(Dark, &LookParams::DEFAULT);
		let Base = Mid;
		super::engine::apply_tint_opacity_override(&mut Mid, Dark, 0.5);
		assert!(Near(Mid.tint[3], Base.tint[3]) && Near(Mid.lum, Base.lum));

		let mut Low = Base;
		super::engine::apply_tint_opacity_override(&mut Low, Dark, 0.0);
		assert!(Near(Low.tint[3], 0.0) && Near(Low.lum, 1.0));

		let mut High = Base;
		super::engine::apply_tint_opacity_override(&mut High, Dark, 1.0);
		assert!(High.tint[3] > Base.tint[3]);
	}

}

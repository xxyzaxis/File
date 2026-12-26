use super::gpu::{self, Geometry, LensDraw, LensList, Look};
use super::tests::{can_draw, drivers, picture, px, symmetric_stripes, with_renderer};
use super::*;

const GLASS: (i32, i32, u32, u32) = (160, 60, 320, 280);

fn lens_at(Rect: [f32; 4], Opacity: f32) -> LensDraw {
	LensDraw { rect: Rect, clip: [0.0, 0.0, GLASS.2 as f32, GLASS.3 as f32], radius: Rect[3] / 2.0, opacity: Opacity }
}

fn render_lenses(Src: &[u8], Sw: u32, Sh: u32, look: &Look, Lenses: &[LensDraw], Warp: bool) -> Vec<u8> {

	let Geo = Geometry { w: GLASS.2, h: GLASS.3, origin: (GLASS.0, GLASS.1), scale: 1.0, radius_px: 8.0, cut_corners: true, shape: None, shadow: None, notch_ear: None };
	let mut List = LensList { n: Lenses.len(), ..LensList::default() };
	List.l[..Lenses.len()].copy_from_slice(Lenses);
	with_renderer(Warp, |R| unsafe { gpu::render_on_lenses(R, Src, Sw, Sh, &Geo, look, &List) }).expect("render")

}

fn worst_diff(A: &[u8], B: &[u8], W: u32, Inside: impl Fn(u32, u32) -> bool) -> (i32, u32, u32) {

	let mut Worst = (0, 0, 0);
	for Y in 0..A.len() as u32 / 4 / W {
		for X in 0..W {
			if Inside(X, Y) {
				let (P, Q) = (px(A, W, X, Y), px(B, W, X, Y));
				for C in 0..4 {
					Worst = Worst.max(((P[C] as i32 - Q[C] as i32).abs(), X, Y));
				}
			}
		}
	}
	Worst

}

fn gradient_source() -> (u32, u32, Vec<u8>) {
	(640, 400, picture(640, 400, |X, Y| [(X / 3 % 256) as u8, (Y / 2 % 256) as u8, 60]))
}

#[test]
fn a_lens_of_no_opacity_or_none_leaves_the_picture_as_it_is() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh, Src) = gradient_source();
	for Dark in [false, true] {
		for Warp in drivers() {
			let look = Look::regular(Dark, &LookParams::DEFAULT);
			let none = render_lenses(&Src, Sw, Sh, &look, &[], Warp);
			let Zero = render_lenses(&Src, Sw, Sh, &look, &[lens_at([60.0, 100.0, 200.0, 36.0], 0.0)], Warp);
			assert!(none == Zero, "an invisible lens changed the picture (dark {Dark}, warp {Warp})");
			assert!(none == render_lenses(&Src, Sw, Sh, &look, &[], Warp), "the picture is not repeatable (dark {Dark}, warp {Warp})");
		}
	}

}

#[test]
fn a_lens_changes_its_own_rectangle_and_by_its_shadow_a_few_px_around_it_and_nothing_further() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh, Src) = gradient_source();
	let Lens = [60.0f32, 100.0, 200.0, 36.0];
	for Dark in [false, true] {
		for Warp in drivers() {
			let look = Look::regular(Dark, &LookParams::DEFAULT);
			let none = render_lenses(&Src, Sw, Sh, &look, &[], Warp);
			let With = render_lenses(&Src, Sw, Sh, &look, &[lens_at(Lens, 1.0)], Warp);
			let W = GLASS.2;
			let Away = |X: u32, Y: u32| {
				let Dx = (Lens[0] - X as f32).max(X as f32 - (Lens[0] + Lens[2] - 1.0)).max(0.0);
				let Dy = (Lens[1] - Y as f32).max(Y as f32 - (Lens[1] + Lens[3] - 1.0)).max(0.0);
				(Dx * Dx + Dy * Dy).sqrt()
			};
			let Inside = worst_diff(&none, &With, W, |X, Y| Away(X, Y) == 0.0 && (X as f32 - Lens[0]).min(Lens[0] + Lens[2] - X as f32) > 20.0);
			assert!(Inside.0 >= 6, "the lens hardly changed its own rectangle: {Inside:?} (dark {Dark}, warp {Warp})");
			let (A, B) = (px(&none, W, 160, 136 + 3), px(&With, W, 160, 136 + 3));
			let Lum = |P: [u8; 4]| P[0] as i32 + P[1] as i32 + P[2] as i32;
			assert!(Lum(B) < Lum(A) - 3, "no shadow 3 px below the lens: {A:?} without, {B:?} with (dark {Dark}, warp {Warp})");
			let Far = worst_diff(&none, &With, W, |X, Y| Away(X, Y) > 40.0);
			assert_eq!(Far.0, 0, "the picture changed 40 px or more away from the lens: first at x {} y {} (dark {Dark}, warp {Warp})", Far.1, Far.2);
			let Near = worst_diff(&none, &With, W, |X, Y| Away(X, Y) > 24.0);
			assert!(Near.0 <= 1, "the shadow reaches further than 24 px: {Near:?} (dark {Dark}, warp {Warp})");
		}
	}

}

#[test]
fn the_clip_rectangle_cuts_the_lens_and_its_shadow() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh, Src) = gradient_source();
	let Lens = [60.0f32, 100.0, 200.0, 36.0];
	for Warp in drivers() {
		let look = Look::regular(true, &LookParams::DEFAULT);
		let none = render_lenses(&Src, Sw, Sh, &look, &[], Warp);
		let mut Cut = lens_at(Lens, 1.0);
		Cut.clip = [0.0, 0.0, 160.0, 280.0];
		let With = render_lenses(&Src, Sw, Sh, &look, &[Cut], Warp);
		let W = GLASS.2;
		let Right = worst_diff(&none, &With, W, |X, _| X >= 162);
		assert_eq!(Right.0, 0, "something of the lens shows right of its clip rectangle: {Right:?} (warp {Warp})");
		let Left = worst_diff(&none, &With, W, |X, Y| (80..150).contains(&X) && (105..131).contains(&Y));
		assert!(Left.0 >= 6, "inside the clip rectangle the lens is gone too: {Left:?} (warp {Warp})");
		let mut Empty = lens_at(Lens, 1.0);
		Empty.clip = [10.0, 10.0, 0.0, 0.0];
		assert!(none == render_lenses(&Src, Sw, Sh, &look, &[Empty], Warp), "a lens with an empty clip rectangle shows (warp {Warp})");
	}

}

#[test]
fn half_the_opacity_is_half_way_between_nothing_and_the_lens() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = picture(Sw, Sh, |_, _| [200; 3]);
	let Lens = [60.0f32, 100.0, 200.0, 36.0];
	for Dark in [false, true] {
		for Warp in drivers() {
			let look = Look::regular(Dark, &LookParams::DEFAULT);
			let At = |Lenses: &[LensDraw]| {
				let Out = render_lenses(&Src, Sw, Sh, &look, Lenses, Warp);
				px(&Out, GLASS.2, 160, 118)
			};
			let (none, Half, Full) = (At(&[]), At(&[lens_at(Lens, 0.5)]), At(&[lens_at(Lens, 1.0)]));
			let Differs = (0..3).any(|C| (none[C] as f32 - Full[C] as f32).abs() >= 8.0);
			assert!(Differs, "the lens must differ from the glass for this test to say anything: {none:?} {Full:?} (dark {Dark}, warp {Warp})");
			for C in 0..3 {
				let (N, H, F) = (none[C] as f32, Half[C] as f32, Full[C] as f32);
				assert!((H - (N + F) / 2.0).abs() <= 2.0, "channel {C}: {N} without, {H} at half opacity, {F} at full (dark {Dark}, warp {Warp})");
			}
		}
	}

}

#[test]
fn a_lens_over_a_symmetric_source_is_symmetric() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = symmetric_stripes(Sw, Sh);
	let Lens = [60.0f32, 100.0, 200.0, 36.0];
	let mut look = Look::regular(false, &LookParams::DEFAULT);
	look.rim = 0.0;
	look.shade = 0.0;
	look.lens.highlight = 0.0;
	look.lens.dark_line = 0.0;
	for Warp in drivers() {
		let Out = render_lenses(&Src, Sw, Sh, &look, &[lens_at(Lens, 1.0)], Warp);
		let W = GLASS.2;
		let mut Worst = (0i32, 0u32, 0u32);
		for Y in 0..GLASS.3 {
			for X in 0..W / 2 {
				let (A, B) = (px(&Out, W, X, Y), px(&Out, W, W - 1 - X, Y));
				for C in 0..4 {
					Worst = Worst.max(((A[C] as i32 - B[C] as i32).abs(), X, Y));
				}
			}
		}
		assert!(Worst.0 <= 2, "left and right halves differ by up to {} of 255, first at x {} y {} (warp {Warp})", Worst.0, Worst.1, Worst.2);
		let none = render_lenses(&Src, Sw, Sh, &look, &[], Warp);
		assert!(worst_diff(&none, &Out, W, |X, Y| (100..220).contains(&X) && (105..131).contains(&Y)).0 >= 6, "the lens is not there (warp {Warp})");
	}

}

#[test]
fn lenses_of_every_shape_make_no_non_finite_pixel() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = symmetric_stripes(Sw, Sh);
	let Sets: Vec<Vec<LensDraw>> = vec![
		vec![lens_at([60.0, 100.0, 200.0, 36.0], 1.0)],
		vec![lens_at([100.0, 100.0, 36.0, 36.0], 1.0), LensDraw { radius: 500.0, ..lens_at([180.0, 20.0, 8.0, 8.0], 1.0) }, lens_at([200.0, 150.0, 20.0, 110.0], 1.0)],
		vec![lens_at([-20.0, -10.0, 100.0, 40.0], 1.0), lens_at([300.0, 260.0, 60.0, 40.0], 1.0)],
		vec![LensDraw { radius: 0.0, ..lens_at([0.0, 0.0, 320.0, 280.0], 1.0) }],
		vec![lens_at([40.0, 40.0, 120.0, 40.0], 1.0), lens_at([60.0, 50.0, 120.0, 40.0], 0.6), lens_at([80.0, 60.0, 120.0, 40.0], 1.0), lens_at([100.0, 70.0, 120.0, 40.0], 0.3)],
	];
	for Dark in [false, true] {
		for Warp in drivers() {
			for Set in &Sets {
				let Out = render_lenses(&Src, Sw, Sh, &Look::regular(Dark, &LookParams::DEFAULT), Set, Warp);
				let Bad = Out.as_chunks::<4>().0.iter().filter(|P| **P == [255, 0, 255, 255]).count();
				assert_eq!(Bad, 0, "non-finite pixels with lenses {Set:?} (dark {Dark}, warp {Warp})");
			}
		}
	}

}

#[test]
fn a_lens_is_sharp_where_the_window_glass_is_frosted() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Src = picture(Sw, Sh, |X, _| if X == GLASS.0 as u32 + 160 { [255; 3] } else { [40; 3] });
	let Lens = [60.0f32, 100.0, 200.0, 36.0];
	let Lum = |P: [u8; 4]| P[0] as i32 + P[1] as i32 + P[2] as i32;
	for Dark in [false, true] {
		for Warp in drivers() {
			let look = Look::regular(Dark, &LookParams::DEFAULT);
			let W = GLASS.2;
			let Contrast = |Lenses: &[LensDraw]| {
				let Out = render_lenses(&Src, Sw, Sh, &look, Lenses, Warp);
				let Ground = (150..154).map(|X| Lum(px(&Out, W, X, 118))).sum::<i32>() / 4;
				(150..170).map(|X| Lum(px(&Out, W, X, 118))).max().unwrap() - Ground
			};
			let (Frosted, Clear) = (Contrast(&[]), Contrast(&[lens_at(Lens, 1.0)]));
			let Least = if Dark { 20 } else { 6 };
			assert!(Clear >= 2 * Frosted.max(1) && Clear >= Least, "line contrast {Clear} in the lens, {Frosted} in the window glass (dark {Dark}, warp {Warp})");
		}
	}

}

#[test]
fn lenses_in_different_slots_do_not_mix_their_numbers() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh, Src) = gradient_source();
	let look = Look::regular(true, &LookParams::DEFAULT);
	let A = LensDraw { rect: [10.0, 40.0, 120.0, 50.0], clip: [0.0, 0.0, 130.0, 280.0], radius: 0.0, opacity: 1.0 };
	let B = LensDraw { rect: [190.0, 180.0, 120.0, 50.0], clip: [150.0, 0.0, 170.0, 205.0], radius: 25.0, opacity: 0.5 };
	for Warp in drivers() {
		let W = GLASS.2;
		let AloneA = render_lenses(&Src, Sw, Sh, &look, &[A], Warp);
		let AloneB = render_lenses(&Src, Sw, Sh, &look, &[B], Warp);
		let none = render_lenses(&Src, Sw, Sh, &look, &[], Warp);
		assert!(AloneA != none && AloneB != none, "each lens must show for this test to say anything (warp {Warp})");
		let InA = |X: u32, Y: u32| X < 100 && Y < 140;
		let InB = |X: u32, Y: u32| X >= 170 && Y >= 140;
		for Order in [[A, B], [B, A]] {
			let Both = render_lenses(&Src, Sw, Sh, &look, &Order, Warp);
			assert_eq!(worst_diff(&Both, &AloneA, W, InA).0, 0, "lens a changed by the other being in slot {} (warp {Warp})", (Order[0] == A) as u8 ^ 1);
			assert_eq!(worst_diff(&Both, &AloneB, W, InB).0, 0, "lens b changed by the other being there (warp {Warp})");
		}
		let Square = render_lenses(&Src, Sw, Sh, &look, &[LensDraw { radius: 0.0, ..lens_at([60.0, 100.0, 200.0, 36.0], 1.0) }], Warp);
		let Capsule = render_lenses(&Src, Sw, Sh, &look, &[lens_at([60.0, 100.0, 200.0, 36.0], 1.0)], Warp);
		assert!(worst_diff(&Square, &Capsule, W, |X, Y| (62..68).contains(&X) && (102..108).contains(&Y)).0 >= 6, "the corner radius has no effect (warp {Warp})");
	}

}

#[test]
fn offscreen_frames_draw_one_picture_per_frame() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh, Src) = gradient_source();
	let Shot = |Y: f32| LensShot { rect: [60.0, Y, 200.0, 36.0], clip: None, radius: 18.0, opacity: 1.0 };
	let Frames = render_offscreen_frames((&Src, Sw, Sh), GLASS, 8.0, 1.0, false, &[vec![], vec![Shot(100.0)], vec![Shot(160.0)], vec![]]).expect("frames");
	assert_eq!(Frames.len(), 4);
	assert!(Frames[0] == Frames[3], "no lens: the same picture");
	assert!(Frames[0] != Frames[1] && Frames[1] != Frames[2]);
	let Plain = render_offscreen(&Src, Sw, Sh, GLASS, 8.0, 1.0, false).expect("plain");
	assert!(Plain == Frames[0], "the lens API with no lens is the plain picture");
	let Odd = render_offscreen_frames((&Src, Sw, Sh), GLASS, 8.0, 1.0, false, &[vec![Shot(f32::NAN)]]).expect("a lens that cannot be drawn is left out");
	assert!(Odd[0] == Plain, "and leaves the picture as it is");

}

#[test]
fn the_draw_list_is_what_the_loop_guard_compares() {

	let Base = lens_at([60.0, 100.0, 200.0, 36.0], 1.0);
	let List = |D: LensDraw| LensList::from_draws([D]);
	assert!(List(Base) == List(Base));
	assert!(List(Base) != List(LensDraw { rect: [60.0, 100.5, 200.0, 36.0], ..Base }), "half a pixel is a different picture");
	assert!(List(Base) != List(LensDraw { opacity: 0.99, ..Base }));
	assert!(List(Base) != List(LensDraw { clip: [0.0, 0.0, 200.0, 280.0], ..Base }));
	assert!(LensList::from_draws([]) == LensList::default());
	assert!(List(LensDraw { opacity: 2.0, ..Base }) == List(Base));
	assert_eq!(LensList::from_draws([LensDraw { opacity: 0.0, ..Base }, LensDraw { opacity: f32::NAN, ..Base }, Base]).n, 1);
	assert_eq!(LensList::from_draws([Base; MAX_LENSES + 2]).n, MAX_LENSES);

}

#[test]
fn a_simulated_slide_runs_from_the_start_to_the_target() {

	let (From, To) = ([16.0, 120.0, 220.0, 36.0], [16.0, 264.0, 220.0, 36.0]);
	let Sim = simulate_slide(From, To, 120.0);
	assert_eq!(Sim[0], From);
	assert_eq!(*Sim.last().unwrap(), To);
	assert!(Sim.windows(2).all(|p| p[0] != p[1]), "every refresh moves it, until the last");
	assert!((60..120).contains(&Sim.len()), "{} refreshes", Sim.len());

}

#[test]
fn the_lens_is_the_lighter_piece_in_the_pane_in_both_themes() {

	if !can_draw() {
		return;
	}
	let (Sw, Sh) = (640u32, 400u32);
	let Lens = [60.0f32, 100.0, 200.0, 36.0];
	let Lum = |P: [u8; 4]| P[0] as i32 + P[1] as i32 + P[2] as i32;
	for Warp in drivers() {
		for Dark in [false, true] {
			for Tint in [0.0f32, 50.0, 100.0] {
				let look = Look::regular(Dark, &LookParams { tint: Tint, ..LookParams::DEFAULT });
				for Grey in [0u8, 128, 255] {
					let Src = picture(Sw, Sh, |_, _| [Grey; 3]);
					let W = GLASS.2;
					let Pane = px(&render_lenses(&Src, Sw, Sh, &look, &[], Warp), W, 160, 118);
					let Inside = px(&render_lenses(&Src, Sw, Sh, &look, &[lens_at(Lens, 1.0)], Warp), W, 160, 118);
					let What = format!("{} theme, tint {Tint}, backdrop {Grey}: pane {Pane:?}, lens {Inside:?} (warp {Warp})", if Dark { "dark" } else { "light" });
					if !Dark {
						assert!(Lum(Inside) >= Lum(Pane), "the light lens is darker than the pane: {What}");
						if Grey < 255 {
							assert!(Lum(Inside) >= Lum(Pane) + 6, "the light lens hardly differs from the pane: {What}");
						}
					}
					if Dark && Grey == 128 {
						for C in 0..3 {
							assert!((Inside[C] as i32 - Pane[C] as i32).abs() >= 6, "the dark lens hardly differs from the pane: {What}");
						}
						assert!(Lum(Inside) > Lum(Pane), "the dark lens is not the lighter piece: {What}");
					}
				}
			}
		}
	}

}

#[test]
fn eight_lenses_draw_each_at_its_own_place() {

	if !can_draw() {
		return;
	}
	assert_eq!(MAX_LENSES, 8);
	let (Sw, Sh, Src) = gradient_source();
	let look = Look::regular(true, &LookParams::DEFAULT);
	let Places: Vec<[f32; 4]> = (0..8).map(|I| [10.0 + 160.0 * (I / 4) as f32, 10.0 + 66.0 * (I % 4) as f32, 140.0, 36.0]).collect();
	let All: Vec<LensDraw> = Places.iter().map(|&R| lens_at(R, 1.0)).collect();
	assert_eq!(LensList::from_draws(All.iter().copied()).n, 8);
	for Warp in drivers() {
		let none = render_lenses(&Src, Sw, Sh, &look, &[], Warp);
		let With = render_lenses(&Src, Sw, Sh, &look, &All, Warp);
		let W = GLASS.2;
		for (I, R) in Places.iter().enumerate() {
			let Mid = |X: u32, Y: u32| (X as f32 - (R[0] + 70.0)).abs() <= 40.0 && (Y as f32 - (R[1] + 18.0)).abs() <= 6.0;
			assert!(worst_diff(&none, &With, W, Mid).0 >= 6, "lens {I} is not in the picture (warp {Warp})");
			let Alone = render_lenses(&Src, Sw, Sh, &look, &[lens_at(*R, 1.0)], Warp);
			assert_eq!(worst_diff(&With, &Alone, W, Mid).0, 0, "lens {I} changed by the others (warp {Warp})");
		}
		let Bad = With.as_chunks::<4>().0.iter().filter(|P| **P == [255, 0, 255, 255]).count();
		assert_eq!(Bad, 0, "non-finite pixels with eight lenses (warp {Warp})");
	}

}

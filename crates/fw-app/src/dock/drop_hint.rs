use gpui::*;

use super::look::Palette;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hint {
	#[default]
	Off,
	Can,
	Over,
}

pub fn hint(Takes: bool, Over: bool) -> Hint {
	match (Takes, Over) {
		(false, _) => Hint::Off,
		(true, false) => Hint::Can,
		(true, true) => Hint::Over,
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DropHints {
	middle: Hint,
	left: Hint,
}

impl Global for DropHints {}

fn now(Cx: &App) -> DropHints {
	Cx.try_global::<DropHints>().copied().unwrap_or_default()
}

pub fn middle(Cx: &App) -> Hint {
	now(Cx).middle
}

pub fn left(Cx: &App) -> Hint {
	now(Cx).left
}

pub fn show(Middle: Hint, Left: Hint, Cx: &mut App) {

	let Was = now(Cx);
	let Next = DropHints { middle: Middle, left: Left };
	if Was == Next {
		return;
	}
	Cx.set_global(Next);
	if Was.middle != Middle {
		for (_, Island) in super::host::middle_islands(Cx) {
			Cx.notify(Island.entity_id());
		}
	}
	if Was.left != Left {
		for Island in super::host::left_islands(Cx) {
			Cx.notify(Island.entity_id());
		}
	}

}

pub fn clear(Cx: &mut App) {
	show(Hint::Off, Hint::Off, Cx);
}

pub fn overlay(hint: Hint, Pal: Palette, Glass: Option<[Pixels; 4]>, Radius: Pixels, Plus: bool) -> Option<Div> {

	let Frame = || {
		let D = div().absolute().rounded(Radius);
		match Glass {
			Some(G) => D.left(G[0]).top(G[1]).w(G[2]).h(G[3]),
			None => D.inset_0(),
		}
	};
	let Badge = |Alpha: f32| {
		Plus.then(|| {
			div()
				.absolute()
				.right(px(6.))
				.top_0()
				.bottom_0()
				.flex()
				.items_center()
				.child(
					div()
						.size(px(18.))
						.rounded_full()
						.flex()
						.items_center()
						.justify_center()
						.bg(outline(Pal, Alpha))
						.child(fw_ui::Icon::new(fw_ui::IconName::Plus).size(px(13.)).text_color(Pal.fallback_fill().hsla())),
				)
		})
	};
	match hint {
		Hint::Off => None,
		Hint::Can => {
			let Color = outline(Pal, 0.8f32);
			let R = f32::from(Radius);
			let Moving = crate::settings::animations();
			Some(
				Frame()
					.child(
						canvas(
							|_, _, _| (),
							move |Bounds, _, Window, _| {
								let Shift = if Moving { march_offset(START.with(|S| S.elapsed()).as_secs_f32()) } else { 0.0 };
								for (X, Y) in dash_points(f32::from(Bounds.size.width), f32::from(Bounds.size.height), R, Shift) {
									let At = point(Bounds.origin.x + px(X - DASH_W / 2.0), Bounds.origin.y + px(Y - DASH_W / 2.0));
									Window.paint_quad(fill(Bounds::new(At, size(px(DASH_W), px(DASH_W))), Color));
								}
								if Moving {
									Window.request_animation_frame();
								}
							},
						)
						.absolute()
						.size_full(),
					)
					.children(Badge(0.8f32)),
			)
		}
		Hint::Over => Some(Frame().border_2().bg(Pal.hover_fill().hsla()).border_color(outline(Pal, 0.9f32)).children(Badge(0.9f32))),
	}

}

thread_local! {
	static START: std::time::Instant = std::time::Instant::now();
}

const DASH: f32 = 9.0;
const GAP: f32 = 6.0;
const DASH_W: f32 = 2.0;

fn march_offset(Secs: f32) -> f32 {
	(Secs * 18.0f32).rem_euclid(DASH + GAP)
}

fn dash_points(W: f32, H: f32, R: f32, Shift: f32) -> Vec<(f32, f32)> {

	let Inset = DASH_W / 2.0;
	let (W, H) = (W - 2.0 * Inset, H - 2.0 * Inset);
	if W <= 0.0 || H <= 0.0 {
		return Vec::new();
	}
	let R = R.clamp(0.0, W.min(H) / 2.0);
	let (Sx, Sy) = (W - 2.0 * R, H - 2.0 * R);
	let Arc = std::f32::consts::FRAC_PI_2 * R;
	let Total = 2.0 * (Sx + Sy) + 4.0 * Arc;
	let At = |mut D: f32| -> (f32, f32) {
		let Corner = |Cx: f32, Cy: f32, From: f32, D: f32| {
			let A = From + D / R.max(0.001);
			(Cx + R * A.cos(), Cy + R * A.sin())
		};
		use std::f32::consts::{FRAC_PI_2, PI};
		if D < Sx {
			return (R + D, 0.0);
		}
		D -= Sx;
		if D < Arc {
			return Corner(W - R, R, -FRAC_PI_2, D);
		}
		D -= Arc;
		if D < Sy {
			return (W, R + D);
		}
		D -= Sy;
		if D < Arc {
			return Corner(W - R, H - R, 0.0, D);
		}
		D -= Arc;
		if D < Sx {
			return (W - R - D, H);
		}
		D -= Sx;
		if D < Arc {
			return Corner(R, H - R, FRAC_PI_2, D);
		}
		D -= Arc;
		if D < Sy {
			return (0.0, H - R - D);
		}
		D -= Sy;
		Corner(R, R, PI, D.min(Arc))
	};
	let Period = DASH + GAP;
	let mut Out = Vec::with_capacity(Total as usize);
	let mut D = 0.0;
	while D < Total {
		if (D - Shift).rem_euclid(Period) < DASH {
			let (X, Y) = At(D);
			Out.push((X + Inset, Y + Inset));
		}
		D += 1.0;
	}
	Out

}

fn outline(Pal: Palette, Alpha: f32) -> Hsla {

	let mut C = Pal.text().hsla();
	C.a *= Alpha;
	C

}

#[cfg(test)]
mod tests {
	use super::{DASH, DASH_W, DropHints, GAP, Hint, dash_points, hint, march_offset};

	#[test]
	fn nothing_is_shown_until_a_drag_says_so() {
		assert_eq!(DropHints::default(), DropHints { middle: Hint::Off, left: Hint::Off });
	}

	#[test]
	fn the_dashes_go_round_the_whole_box_corners_included_and_march() {

		let (W, H, R) = (300.0, 50.0, 12.0);
		let Pts = dash_points(W, H, R, 0.0);
		let Perimeter = 2.0 * ((W - DASH_W) + (H - DASH_W)) - (8.0 - 2.0 * std::f32::consts::PI) * R;
		let Share = Pts.len() as f32 / Perimeter;
		assert!((Share - DASH / (DASH + GAP)).abs() < 0.05, "{Share}");
		let Inset = DASH_W / 2.0;
		let OnOutline = |X: f32, Y: f32| {
			let (Cx, Cy) = (X.clamp(Inset + R, W - Inset - R), Y.clamp(Inset + R, H - Inset - R));
			(((X - Cx).powi(2) + (Y - Cy).powi(2)).sqrt() - R).abs() <= 1.5
		};
		assert!(Pts.iter().all(|&(X, Y)| OnOutline(X, Y)), "{:?}", Pts.iter().find(|&&(X, Y)| !OnOutline(X, Y)));
		assert!(Pts.iter().any(|&(X, Y)| X < R && Y < R), "the top left corner is dashed too");
		assert_ne!(dash_points(W, H, R, 3.0), Pts);
		assert_eq!(march_offset(0.0), 0.0);
		assert!((march_offset((DASH + GAP) / 18.0) - 0.0).abs() < 1e-3 || (march_offset((DASH + GAP) / 18.0) - (DASH + GAP)).abs() < 1e-3);
		assert!(dash_points(1.0, 1.0, 4.0, 0.0).is_empty(), "a box with no room draws nothing");

	}

	#[test]
	fn an_island_that_takes_the_drop_is_outlined_and_lit_under_the_pointer() {

		assert_eq!(hint(true, false), Hint::Can);
		assert_eq!(hint(true, true), Hint::Over);
		assert_eq!(hint(false, false), Hint::Off);
		assert_eq!(hint(false, true), Hint::Off);

	}
}

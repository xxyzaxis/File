use std::ops::Range;

use fw_ui::{h_flex, v_flex};
use gpui::*;

use crate::theme::Palette;

pub const WIDTH: f32 = 560.;
pub const MARGIN: f32 = 44.;
pub const FIELD_H: f32 = 50.;
pub const FOOTER_H: f32 = 28.;
pub const RADIUS: f32 = 22.;
pub const ROW_RADIUS: f32 = 10.;

const GAP: f32 = 16.;
pub const LIST_MAX: f32 = 452.;
const LEAST_H: f32 = 280.;

pub fn place(Work: [f32; 4], Moved: [f32; 2]) -> (f32, f32, f32) {

	let [Left, Top, W, H] = Work;
	let Within = |V: f32, Low: f32, High: f32| V.min(High).max(Low);
	let X = Within(Left + (W - WIDTH) / 2. + Moved[0], Left + GAP, Left + W - GAP - WIDTH);
	let Y = Within(Top + H * 0.28f32 + Moved[1], Top + GAP, Top + H - GAP - LEAST_H);
	(X, Y, (Top + H - GAP - Y).max(200.))

}

pub const OPEN_MS: f32 = 520.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
	pub w: f32,
	pub h: f32,
	pub dy: f32,
	pub content: f32,
}

fn spring(Ms: f32, Period: f32, Bounce: f32) -> f32 {

	if Ms <= 0. {
		return 0.;
	}
	let (W, Damp) = (std::f32::consts::TAU / Period, 1. - Bounce);
	let Wd = W * (1. - Damp * Damp).sqrt();
	1. - (-Damp * W * Ms).exp() * ((Wd * Ms).cos() + Damp * W / Wd * (Wd * Ms).sin())

}

pub fn opening(Ms: f32, H: f32) -> Option<Shape> {

	if Ms >= OPEN_MS {
		return None;
	}
	let Land = (FIELD_H - 26.0f32) / 2.;
	if Ms < 90.0f32 {
		let T = (Ms / 90.0f32).max(0.);
		return Some(Shape { w: 26.0f32, h: 26.0f32, dy: -26.0f32 + (Land + 26.0f32) * T * T, content: 0. });
	}
	let T = Ms - 90.0f32;
	let (Wide, Tall) = (spring(T, 300., 0.18), spring(T, 240., 0.2));
	Some(Shape {
		w: 26.0f32 + (WIDTH - 26.0f32) * Wide,
		h: 26.0f32 + (H - 26.0f32) * Tall,
		dy: Land * (1. - Tall),
		content: ((T - 60.) / 120.).clamp(0., 1.),
	})

}

pub fn matched(Title: &str, Query: &str) -> Vec<Range<usize>> {

	let mut Folded = String::new();
	let mut From: Vec<Range<usize>> = Vec::new();
	for (I, C) in Title.char_indices() {
		let End = I + C.len_utf8();
		let F = super::fold(C.encode_utf8(&mut [0; 4]));
		From.extend(std::iter::repeat_n(I..End, F.len()));
		Folded.push_str(&F);
	}
	let Q = super::fold(Query.trim());
	let Find = |What: &str| Folded.find(What).map(|I| From[I].start..From[I + What.len() - 1].end);
	if Q.is_empty() {
		return Vec::new();
	}
	if let Some(R) = Find(&Q) {
		return vec![R];
	}
	let Words: Option<Vec<_>> = Q.split_whitespace().map(Find).collect();
	let mut Found = Words.unwrap_or_default();
	Found.sort_by_key(|R| R.start);
	let mut Out: Vec<Range<usize>> = Vec::new();
	for R in Found {
		match Out.last_mut() {
			Some(Last) if R.start <= Last.end => Last.end = Last.end.max(R.end),
			_ => Out.push(R),
		}
	}
	Out

}

pub fn title(Text: SharedString, Query: &str, P: &Palette) -> impl IntoElement {

	let Mark = HighlightStyle { color: Some(P.accent), font_weight: Some(FontWeight::BOLD), ..Default::default() };
	let Marks: Vec<_> = matched(&Text, Query).into_iter().map(|R| (R, Mark)).collect();
	div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).truncate().child(StyledText::new(Text).with_highlights(Marks))

}

pub fn fill(P: &Palette) -> Hsla {

	let mut C = P.card_bg;
	C.a = 1.;
	C

}

pub fn shadow() -> Vec<BoxShadow> {
	vec![BoxShadow::new(px(0.), px(8.), hsla(0., 0., 0., 0.32)).blur_radius(px(22.))]
}

pub fn tile(P: &Palette) -> Hsla {
	P.text.opacity(0.06)
}

pub fn footer(Shortcut: String, Hints: Vec<SharedString>, P: &Palette) -> impl IntoElement {
	h_flex()
		.h(px(FOOTER_H))
		.flex_shrink_0()
		.px_4()
		.gap_3()
		.items_center()
		.border_t_1()
		.border_color(P.divider)
		.text_size(px(10.))
		.text_color(P.text_tertiary)
		.child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(Shortcut))
		.children(Hints)
}

pub fn card(Shape: Option<Shape>, P: &Palette, Content: AnyElement) -> Div {

	let card = v_flex().relative().overflow_hidden().bg(fill(P)).border_1().border_color(P.border).shadow(shadow());
	match Shape {
		None => card.ml(px(MARGIN)).mt(px(MARGIN)).w(px(WIDTH)).rounded(px(RADIUS)).child(Content),
		Some(S) => {
			let Side = (WIDTH - S.w) / 2.;
			card.ml(px(MARGIN + Side))
				.mt(px(MARGIN + S.dy))
				.w(px(S.w))
				.h(px(S.h))
				.rounded(px(RADIUS.min(S.w.min(S.h) / 2.)))
				.child(div().absolute().top_0().left(px(-Side)).w(px(WIDTH)).opacity(S.content).child(Content))
		}
	}

}

#[cfg(test)]
mod tests {
	use super::{FIELD_H, GAP, LEAST_H, MARGIN, OPEN_MS, WIDTH, matched, opening, place};

	#[test]
	fn the_card_opens_in_the_upper_middle_and_leaves_the_lower_edge_free() {

		let (X, Y, MaxH) = place([100., 0., 1920., 1000.], [0., 0.]);
		assert_eq!((X, Y), (100. + (1920. - WIDTH) / 2., 280.));
		assert_eq!(Y + MaxH, 984.);

	}

	#[test]
	fn a_moved_card_keeps_its_place_and_stays_on_the_screen() {

		let Work = [100., 0., 1920., 1000.];
		let (X0, Y0, _) = place(Work, [0., 0.]);
		let (X, Y, _) = place(Work, [-40., 25.]);
		assert_eq!((X, Y), (X0 - 40., Y0 + 25.));
		let (X, Y, MaxH) = place(Work, [9000., 9000.]);
		assert_eq!((X + WIDTH, Y + MaxH), (2020. - GAP, 1000. - GAP));
		assert!(MaxH >= LEAST_H);
		let (X, Y, _) = place(Work, [-9000., -9000.]);
		assert_eq!((X, Y), (100. + GAP, GAP));

	}

	#[test]
	fn the_drop_opens_into_the_whole_card_and_stays_inside_its_window() {
		for H in [FIELD_H, 500.] {
			for Ms in 0..OPEN_MS as i32 {
				let S = opening(Ms as f32, H).unwrap();
				assert!(S.w > 0. && S.w <= WIDTH + 2. * MARGIN, "{Ms} ms: {S:?}");
				assert!(S.dy >= -MARGIN && S.dy + S.h <= H + MARGIN, "{Ms} ms: {S:?}");
			}
			let Last = opening(OPEN_MS - 1., H).unwrap();
			assert!((Last.w - WIDTH).abs() < 1. && (Last.h - H).abs() < 1. && Last.dy.abs() < 1. && Last.content == 1., "{Last:?}");
			assert_eq!(opening(OPEN_MS, H), None);
		}
	}

	#[test]
	fn the_typed_letters_are_marked_whatever_their_case_and_accents() {

		let Shown = |T: &str, Q: &str| matched(T, Q).into_iter().map(|R| T[R].to_string()).collect::<Vec<_>>();
		assert_eq!(Shown("Screen brightness", "BRI"), ["bri"]);
		assert_eq!(Shown("Şarkılar", "sarki"), ["Şarkı"]);
		assert_eq!(Shown("Report of March", "march rep"), ["Rep", "March"]);
		assert_eq!(Shown("Visual Studio Code", "vsc"), Vec::<String>::new());
		assert_eq!(Shown("Notes", "  "), Vec::<String>::new());
		assert_eq!(Shown("İstanbul 😀 plan", "plan"), ["plan"]);

	}
}

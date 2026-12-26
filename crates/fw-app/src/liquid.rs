use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gpui::*;

use crate::theme::Palette;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
	pub x: f32,
	pub y: f32,
	pub w: f32,
	pub h: f32,
}

impl Rect {
	#[cfg(test)]
	pub fn centre_x(&self) -> f32 {
		self.x + self.w / 2.0
	}

	pub fn grown(&self, K: f32) -> Rect {

		let (W, H) = (self.w * K, self.h * K);
		Rect { x: self.x - (W - self.w) / 2.0, y: self.y - (H - self.h) / 2.0, w: W, h: H }

	}
}

fn white(A: f32) -> Hsla {
	hsla(0., 0., 1., A)
}

fn black(A: f32) -> Hsla {
	hsla(0., 0., 0., A)
}

fn shadow(Y: f32, Blur: f32, Alpha: f32) -> Vec<BoxShadow> {
	vec![BoxShadow::new(px(0.), px(Y), black(Alpha)).blur_radius(px(Blur))]
}

pub const SW_W: f32 = 46.0;
pub const SW_H: f32 = 20.0;
pub const SW_INSET: f32 = 1.0;
pub const SW_THUMB_W: f32 = 0.58;
pub const SW_THUMB_H: f32 = 0.9;
pub const SW_HELD: f32 = 1.3;
pub const SW_SLIDE: Duration = fw_ui::tokens::motion::STANDARD;
pub const SW_STALE: Duration = Duration::from_secs(2);

pub fn switch_thumb(Progress: f32, Held: bool) -> Rect {

	let (W, H) = (SW_W * SW_THUMB_W, SW_H * SW_THUMB_H);
	let Travel = SW_W - 2.0 * SW_INSET - W;
	let Rest = Rect { x: SW_INSET + Progress.clamp(0.0, 1.0) * Travel, y: (SW_H - H) / 2.0, w: W, h: H };
	if Held { Rest.grown(SW_HELD) } else { Rest }

}

pub fn slide_progress(From: f32, On: bool, Elapsed: Duration, Animate: bool) -> f32 {

	let To = if On { 1.0 } else { 0.0 };
	fw_ui::motion::fade(From, To, Elapsed, SW_SLIDE, Animate)

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwitchMotion {
	on: bool,
	from: f32,
	since: Option<Instant>,
	seen: Instant,
}

impl SwitchMotion {
	pub fn new(On: bool, Now: Instant) -> SwitchMotion {
		SwitchMotion { on: On, from: if On { 1.0 } else { 0.0 }, since: None, seen: Now }
	}

	pub fn at(&self, Now: Instant, Animate: bool) -> f32 {
		match self.since {
			None => slide_progress(self.from, self.on, SW_SLIDE, false),
			Some(S) => slide_progress(self.from, self.on, Now.saturating_duration_since(S), Animate),
		}
	}

	pub fn running(&self, Now: Instant, Animate: bool) -> bool {
		Animate && self.since.is_some_and(|S| Now.saturating_duration_since(S) < SW_SLIDE)
	}

	pub fn see(&mut self, On: bool, Now: Instant, Animate: bool) -> f32 {

		if Now.saturating_duration_since(self.seen) > SW_STALE {
			*self = SwitchMotion::new(On, Now);
		}
		self.seen = Now;
		if On != self.on {
			self.from = self.at(Now, Animate);
			self.on = On;
			self.since = Some(Now);
		}
		self.at(Now, Animate)

	}
}

pub fn switch_track_fill(On: bool, Dark: bool, Disabled: bool, Accent: Hsla) -> Hsla {

	let mut C = if On {
		Accent
	} else if Dark {
		white(0.16)
	} else {
		black(0.16)
	};
	if Disabled {
		C.a *= 0.5;
	}
	C

}

pub fn switch_thumb_fill(Held: bool, Disabled: bool) -> Hsla {
	if Disabled {
		rgb(0xC8C8C8).into()
	} else if Held {
		white(0.55)
	} else {
		white(1.0)
	}
}

pub const LENS_RIM: f32 = 0.90;

fn switches() -> std::sync::MutexGuard<'static, BTreeMap<String, SwitchMotion>> {

	static SWITCHES: Mutex<BTreeMap<String, SwitchMotion>> = Mutex::new(BTreeMap::new());
	SWITCHES.lock().unwrap_or_else(|P| P.into_inner())

}

pub fn switch_track(Id: ElementId, P: &Palette, On: bool, Disabled: bool, Toggle: impl Fn(&mut Window, &mut App) + 'static) -> AnyElement {

	let Now = Instant::now();
	let Animate = crate::settings::animations();
	let (Progress, Running) = {
		let mut All = switches();
		let M = All.entry(Id.to_string()).or_insert_with(|| SwitchMotion::new(On, Now));
		(M.see(On, Now, Animate), M.running(Now, Animate))
	};
	let Group: SharedString = format!("liquid-switch-{Id}").into();
	let (Rest, Held) = (switch_thumb(Progress, false), switch_thumb(Progress, true));
	let mut Thumb = div()
		.id(ElementId::from((Id.clone(), "thumb")))
		.absolute()
		.left(px(Rest.x))
		.top(px(Rest.y))
		.w(px(Rest.w))
		.h(px(Rest.h))
		.rounded_full()
		.bg(switch_thumb_fill(false, Disabled));
	Thumb.style().box_shadow = Some(shadow(1., 2., 0.18));
	if !Disabled {
		Thumb = Thumb.group_active(Group.clone(), move |mut S| {
			S = S.left(px(Held.x)).top(px(Held.y)).w(px(Held.w)).h(px(Held.h)).bg(switch_thumb_fill(true, false)).border_1().border_color(white(LENS_RIM));
			S.box_shadow = Some(shadow(3., 10., 0.28));
			S
		});
	}
	let mut Track = div()
		.id(Id)
		.group(Group)
		.tab_index(0)
		.relative()
		.flex_shrink_0()
		.w(px(SW_W))
		.h(px(SW_H))
		.rounded_full()
		.bg(switch_track_fill(On, P.dark, Disabled, P.accent))
		.child(
			canvas(
				move |_, Window, _| {
					if Running {
						Window.request_animation_frame();
					}
				},
				|_, _, _, _| {},
			)
			.absolute()
			.top_0()
			.left_0()
			.size_full(),
		)
		.child(Thumb);
	if !Disabled {
		Track = Track.cursor_pointer().on_click(move |_, Window, Cx| Toggle(Window, Cx));
	}
	Track.into_any_element()

}

pub const SL_BOX_H: f32 = 24.0;
pub const SL_BORDER: f32 = 1.0;
pub const SL_TRACK_H: f32 = 4.0;
pub const SL_REST_W: f32 = 22.0;
pub const SL_REST_H: f32 = 14.0;
pub const SL_HELD_W: f32 = 34.0;
pub const SL_HELD_H: f32 = 22.0;

pub fn slider_thumb(Held: bool) -> Rect {

	let (W, H) = if Held { (SL_HELD_W, SL_HELD_H) } else { (SL_REST_W, SL_REST_H) };
	Rect { x: (SL_REST_W - W) / 2.0, y: (SL_REST_H - H) / 2.0, w: W, h: H }

}

#[cfg(test)]
pub fn slider_centre(Width: f32, Frac: f32) -> f32 {
	SL_REST_W / 2.0 + Frac.clamp(0.0, 1.0) * (Width - SL_REST_W)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliderLayout {
	pub track_x: f32,
	pub track_w: f32,
	pub fill_w: f32,
	pub thumb_x: f32,
}

impl SliderLayout {
	#[cfg(test)]
	pub fn fill_end(&self) -> f32 {
		self.track_x + self.fill_w
	}

	#[cfg(test)]
	pub fn centre(&self, Held: bool) -> f32 {
		self.thumb_x + slider_thumb(Held).centre_x()
	}
}

pub fn slider_layout(InnerW: f32, Frac: f32) -> SliderLayout {

	let TrackW = (InnerW - SL_REST_W).max(0.0);
	let FillW = Frac.clamp(0.0, 1.0) * TrackW;
	SliderLayout { track_x: SL_REST_W / 2.0, track_w: TrackW, fill_w: FillW, thumb_x: FillW }

}

pub fn slider_track_fill(Dark: bool) -> Hsla {
	if Dark { white(0.16) } else { black(0.14) }
}

pub fn slider_parts(Id: usize, Group: SharedString, P: &Palette, InnerW: f32, Frac: f32, Dragging: bool) -> (AnyElement, AnyElement) {

	let InnerH = SL_BOX_H - 2.0 * SL_BORDER;
	let At = slider_layout(InnerW, Frac);
	let Track = div()
		.absolute()
		.left(px(At.track_x))
		.top(px((InnerH - SL_TRACK_H) / 2.0))
		.w(px(At.track_w))
		.h(px(SL_TRACK_H))
		.rounded_full()
		.bg(slider_track_fill(P.dark))
		.child(div().h_full().w(px(At.fill_w)).rounded_full().bg(P.accent))
		.into_any_element();
	let (Rest, Held) = (slider_thumb(false), slider_thumb(true));
	let Now = if Dragging { Held } else { Rest };
	let mut Thumb = div()
		.id(("hg-thumb", Id))
		.absolute()
		.left(px(Now.x))
		.top(px(Now.y))
		.w(px(Now.w))
		.h(px(Now.h))
		.rounded_full();
	if Dragging {
		Thumb = Thumb.bg(switch_thumb_fill(true, false)).border_1().border_color(white(LENS_RIM));
		Thumb.style().box_shadow = Some(shadow(3., 10., 0.28));
	} else {
		Thumb = Thumb.bg(switch_thumb_fill(false, false)).group_active(Group, move |mut S| {
			S = S.left(px(Held.x)).top(px(Held.y)).w(px(Held.w)).h(px(Held.h)).bg(switch_thumb_fill(true, false)).border_1().border_color(white(LENS_RIM));
			S.box_shadow = Some(shadow(3., 10., 0.28));
			S
		});
		Thumb.style().box_shadow = Some(shadow(1., 2., 0.18));
	}
	let Lane = div().absolute().left(px(At.thumb_x)).top(px((InnerH - SL_REST_H) / 2.0)).w(px(SL_REST_W)).h(px(SL_REST_H)).child(Thumb).into_any_element();
	(Track, Lane)

}

pub fn dropdown_fill(Dark: bool, Hovered: bool) -> Hsla {
	match (Dark, Hovered) {
		(true, false) => white(0.10),
		(true, true) => white(0.15),
		(false, false) => black(0.06),
		(false, true) => black(0.10),
	}
}

pub fn highlight_fill(Dark: bool) -> Hsla {
	if Dark { white(0.12) } else { black(0.06) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
	pub row_h: f32,
	pub hl_h: f32,
	pub pad_x: f32,
	pub pad_y: f32,
	pub sep_h: f32,
	pub sep_inset: f32,
}

pub fn metrics(Liquid: bool) -> Metrics {

	let M = if crate::settings::compact_menus() {
		if Liquid {
			Metrics { row_h: 26.0, hl_h: 22.0, pad_x: 6.0, pad_y: 4.0, sep_h: 7.0, sep_inset: 8.0 }
		} else {
			Metrics { row_h: 24.0, hl_h: 0.0, pad_x: 4.0, pad_y: 4.0, sep_h: 7.0, sep_inset: 0.0 }
		}
	} else if Liquid {
		Metrics { row_h: 34.0, hl_h: 29.0, pad_x: 8.0, pad_y: 6.0, sep_h: 9.0, sep_inset: 10.0 }
	} else {
		Metrics { row_h: 32.0, hl_h: 0.0, pad_x: 4.0, pad_y: 4.0, sep_h: 9.0, sep_inset: 0.0 }
	};
	scaled(M, crate::settings::text_scale())

}

fn scaled(M: Metrics, Scale: f32) -> Metrics {

	let S = |V: f32| (V * Scale).round();
	Metrics { row_h: S(M.row_h), hl_h: S(M.hl_h), pad_x: S(M.pad_x), pad_y: S(M.pad_y), sep_h: S(M.sep_h), sep_inset: S(M.sep_inset) }

}

pub fn highlight_top(RowTop: f32, M: &Metrics) -> f32 {
	RowTop + (M.row_h - M.hl_h) / 2.0
}

pub const TICK_COL: f32 = 22.0;

pub fn has_tick_column(Liquid: bool, AnyChecked: bool) -> bool {
	Liquid && AnyChecked
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TickSlot {
	None,
	Blank,
	Tick,
}

pub fn tick_slot(Column: bool, Checked: bool) -> TickSlot {
	match (Column, Checked) {
		(false, _) => TickSlot::None,
		(true, false) => TickSlot::Blank,
		(true, true) => TickSlot::Tick,
	}
}

pub fn tick_cell(Slot: TickSlot, Color: Hsla) -> Option<AnyElement> {

	use fw_ui::{Icon, IconName as L, tokens::icon};
	use fw_ui::FluentBuilder as _;
	match Slot {
		TickSlot::None => None,
		S => Some(div().w(px(TICK_COL)).flex_shrink_0().flex().items_center().when(S == TickSlot::Tick, |D| D.child(Icon::new(L::Check).size(icon::SM).text_color(Color))).into_any_element()),
	}

}

pub fn row_in_view(ViewTop: f32, ViewBottom: f32, RowTop: f32, RowBottom: f32) -> bool {
	RowTop >= ViewTop - 0.5 && RowBottom <= ViewBottom + 0.5
}

pub const GLIDE: Duration = fw_ui::tokens::motion::QUICK;

pub fn glide_pos(From: f32, To: f32, Elapsed: Duration, Animate: bool) -> f32 {
	fw_ui::motion::fade(From, To, Elapsed, GLIDE, Animate)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
	from: f32,
	to: f32,
	since: Option<Instant>,
}

impl Glide {
	pub fn at(To: f32) -> Glide {
		Glide { from: To, to: To, since: None }
	}

	pub fn pos(&self, Now: Instant, Animate: bool) -> f32 {
		match self.since {
			None => self.to,
			Some(S) => glide_pos(self.from, self.to, Now.saturating_duration_since(S), Animate),
		}
	}

	pub fn running(&self, Now: Instant, Animate: bool) -> bool {
		Animate && self.since.is_some_and(|S| Now.saturating_duration_since(S) < GLIDE)
	}

	pub fn aim(&mut self, To: f32, Now: Instant, Animate: bool) -> f32 {

		if (To - self.to).abs() > 0.01 {
			self.from = self.pos(Now, Animate);
			self.to = To;
			self.since = Some(Now);
		}
		self.pos(Now, Animate)

	}

	pub fn jump(&mut self, To: f32) {
		*self = Glide::at(To);
	}
}

pub fn highlight_capsule(Top: f32, M: &Metrics, Dark: bool, Fill: Option<Hsla>) -> AnyElement {
	div().absolute().left_0().right_0().top(px(Top)).h(px(M.hl_h)).rounded_full().bg(Fill.unwrap_or_else(|| highlight_fill(Dark))).into_any_element()
}

#[cfg(test)]
mod tests {
	use super::{
		Glide, LENS_RIM, SL_BOX_H, SL_REST_H, SL_REST_W, SL_TRACK_H, SW_H, SW_STALE, SW_W, SwitchMotion, TickSlot, black, dropdown_fill, glide_pos, has_tick_column, highlight_fill,
		highlight_top, metrics, row_in_view, scaled, slide_progress, slider_centre, slider_layout, slider_thumb, slider_track_fill, switch_thumb, switch_thumb_fill, switch_track_fill, tick_cell, tick_slot, white,
	};
	use gpui::{Rgba, hsla};
	use std::time::{Duration, Instant};

	fn near(A: f32, B: f32) -> bool {
		(A - B).abs() < 1e-3
	}

	#[test]
	fn rows_follow_the_text_size_in_whole_pixels() {

		let M = metrics(true);
		let Big = scaled(M, 1.12);
		assert_eq!((Big.row_h, Big.hl_h, Big.pad_x, Big.pad_y, Big.sep_h, Big.sep_inset), (38.0, 32.0, 9.0, 7.0, 10.0, 11.0));
		let Small = scaled(metrics(false), 0.87);
		assert_eq!((Small.row_h, Small.hl_h, Small.pad_x, Small.pad_y, Small.sep_h, Small.sep_inset), (28.0, 0.0, 3.0, 3.0, 8.0, 0.0));
		assert_eq!(scaled(M, 1.0), M);

	}

	#[test]
	fn the_switch_thumb_is_a_capsule_inside_a_2_3_to_1_track() {

		assert!(near(SW_W / SW_H, 2.3));
		let (Off, On) = (switch_thumb(0.0, false), switch_thumb(1.0, false));
		assert!(near(Off.w, 46.0 * 0.58) && near(Off.h, 20.0 * 0.9), "0.58 of the width, 0.9 of the height: {Off:?}");
		assert!(Off.w > Off.h, "a capsule, not a circle");
		assert!(near(Off.x, 1.0) && near(Off.y, 1.0));
		assert!(near(On.x + On.w, 46.0 - 1.0) && near(On.y + On.h, 20.0 - 1.0));
		let Mid = switch_thumb(0.5, false);
		assert!(near(Mid.x, (Off.x + On.x) / 2.0));
		assert_eq!(switch_thumb(-3.0, false), Off);
		assert_eq!(switch_thumb(7.0, false), On);

	}

	#[test]
	fn a_held_switch_thumb_is_1_3_times_as_large_about_the_same_centre() {

		for P in [0.0, 0.4, 1.0] {
			let (R, H) = (switch_thumb(P, false), switch_thumb(P, true));
			assert!(near(H.w, R.w * 1.3) && near(H.h, R.h * 1.3));
			assert!(near(H.centre_x(), R.centre_x()), "it grows where it is");
			assert!(near(H.y + H.h / 2.0, R.y + R.h / 2.0));
		}
		let H = switch_thumb(1.0, true);
		assert!(H.x + H.w > SW_W && H.y < 0.0 && H.y + H.h > SW_H);

	}

	#[test]
	fn the_thumb_slides_over_180_ms_with_an_ease_out() {

		let Ms = Duration::from_millis;
		assert_eq!(slide_progress(0.0, true, Ms(0), true), 0.0);
		assert_eq!(slide_progress(0.0, true, Ms(180), true), 1.0);
		assert_eq!(slide_progress(0.0, true, Ms(900), true), 1.0);
		let Half = slide_progress(0.0, true, Ms(90), true);
		assert!(Half > 0.5 && Half < 1.0, "an ease-out is past the half way at half the time: {Half}");
		let mut Last = 0.0;
		for T in (0..=180).step_by(10) {
			let V = slide_progress(0.0, true, Ms(T), true);
			assert!(V >= Last, "it only goes forward");
			Last = V;
		}
		assert_eq!(slide_progress(1.0, false, Ms(0), true), 1.0);
		assert_eq!(slide_progress(1.0, false, Ms(180), true), 0.0);
		assert_eq!(slide_progress(0.0, true, Ms(0), false), 1.0);
		assert_eq!(slide_progress(1.0, false, Ms(5), false), 0.0);

	}

	#[test]
	fn a_switch_that_flips_slides_and_one_that_is_first_seen_does_not() {

		let T0 = Instant::now();
		let Ms = Duration::from_millis;
		let mut M = SwitchMotion::new(false, T0);
		assert_eq!(M.see(false, T0, true), 0.0);
		assert!(!M.running(T0, true), "a page that opens does not animate");
		assert_eq!(M.see(true, T0 + Ms(1000), true), 0.0, "the slide starts where the thumb was");
		assert!(M.running(T0 + Ms(1010), true));
		let Mid = M.see(true, T0 + Ms(1090), true);
		assert!(Mid > 0.0 && Mid < 1.0);
		assert_eq!(M.see(true, T0 + Ms(1180), true), 1.0);
		assert!(!M.running(T0 + Ms(1180), true), "no more frames once it is there");
		let mut M = SwitchMotion::new(false, T0);
		M.see(true, T0, true);
		let At = M.see(true, T0 + Ms(60), true);
		let Back = M.see(false, T0 + Ms(60), true);
		assert!(near(At, Back), "no jump when it turns round: {At} {Back}");
		assert_eq!(M.see(false, T0 + Ms(60) + Ms(180), true), 0.0);
		let mut M = SwitchMotion::new(false, T0);
		assert_eq!(M.see(true, T0, false), 1.0);
		assert!(!M.running(T0, false));

	}

	#[test]
	fn a_switch_that_was_away_comes_back_where_the_setting_is_without_sliding() {

		let T0 = Instant::now();
		let Ms = Duration::from_millis;
		let mut M = SwitchMotion::new(false, T0);
		M.see(false, T0, true);
		let Back = T0 + SW_STALE + Ms(1);
		assert_eq!(M.see(true, Back, true), 1.0, "it starts at its end");
		assert!(!M.running(Back, true), "and nothing slides");
		let mut M = SwitchMotion::new(false, T0);
		let mut T = T0;
		for _ in 0..10 {
			T += SW_STALE - Ms(1);
			M.see(false, T, true);
		}
		assert_eq!(M.see(true, T + Ms(5), true), 0.0, "a click after a long rest still starts a slide");
		assert!(M.running(T + Ms(10), true));

	}

	#[test]
	fn the_switch_colours_follow_the_sheet() {

		let Accent = hsla(0.6, 0.8, 0.6, 1.0);
		assert_eq!(switch_track_fill(true, true, false, Accent), Accent, "ON is the app's accent, in both themes");
		assert_eq!(switch_track_fill(true, false, false, Accent), Accent);
		assert_eq!(switch_track_fill(false, true, false, Accent), white(0.16));
		assert_eq!(switch_track_fill(false, false, false, Accent), black(0.16));
		assert!(near(switch_track_fill(true, true, true, Accent).a, 0.5));
		assert!(near(switch_track_fill(false, true, true, Accent).a, 0.08));
		assert_eq!(switch_thumb_fill(false, false), white(1.0));
		assert_eq!(switch_thumb_fill(true, false), white(0.55));
		let Grey = Rgba::from(switch_thumb_fill(false, true));
		assert!(near(Grey.r, 200.0 / 255.0) && Grey.a == 1.0);
		assert_eq!(switch_thumb_fill(true, true), switch_thumb_fill(false, true), "a disabled thumb does not turn to glass");
		assert!(near(LENS_RIM, 0.9));

	}

	#[test]
	fn the_slider_thumb_is_a_22_by_14_capsule_that_grows_to_34_by_22_about_the_same_centre() {

		let (R, H) = (slider_thumb(false), slider_thumb(true));
		assert_eq!((R.w, R.h), (22.0, 14.0));
		assert_eq!((H.w, H.h), (34.0, 22.0));
		assert_eq!((R.x, R.y), (0.0, 0.0), "the resting thumb is its resting box");
		assert!(near(R.centre_x(), SL_REST_W / 2.0) && near(H.centre_x(), SL_REST_W / 2.0), "the centre does not move when it grows");
		assert!(near(H.y + H.h / 2.0, SL_REST_H / 2.0));
		assert!(H.h <= SL_BOX_H);

	}

	#[test]
	fn the_slider_thumbs_centre_is_exactly_on_the_value_held_or_not() {

		let Inner = 218.0;
		for V in [0u8, 1, 37, 50, 99, 100] {
			let Frac = f32::from(V) / 100.0;
			let At = slider_layout(Inner, Frac);
			for Held in [false, true] {
				assert!(near(At.centre(Held), At.fill_end()), "v={V} held={Held}");
			}
		}
		let (First, Last) = (slider_layout(Inner, 0.0), slider_layout(Inner, 1.0));
		assert!(near(First.centre(false), 11.0) && near(Last.centre(false), Inner - 11.0), "half a resting thumb in from both ends");
		assert!(near(First.thumb_x, 0.0) && near(Last.thumb_x + SL_REST_W, Inner), "the resting box never leaves the inner box");
		assert!(near(Last.track_x + Last.track_w + SL_REST_W / 2.0, Inner), "the track ends where the thumb's centre can reach");
		assert_eq!(slider_layout(Inner, 5.0), Last, "a share out of range is cut");
		assert_eq!(slider_layout(Inner, -1.0), First);
		assert!(near(slider_centre(220.0, 0.0), 11.0) && near(slider_centre(220.0, 1.0), 209.0));
		assert_eq!(slider_centre(220.0, 5.0), slider_centre(220.0, 1.0), "a share out of range is cut");
		assert!(near(slider_thumb(true).x, -6.0));
		assert_eq!(slider_layout(10.0, 0.5).track_w, 0.0);

	}

	#[test]
	fn the_slider_track_is_a_wash_that_follows_the_theme() {

		assert_eq!(slider_track_fill(true), white(0.16));
		assert_eq!(slider_track_fill(false), black(0.14));
		assert_eq!(SL_TRACK_H, 4.0);

	}

	#[test]
	fn the_dropdown_and_the_highlight_are_washes_of_white_or_black() {

		assert_eq!(dropdown_fill(true, false), white(0.10));
		assert_eq!(dropdown_fill(false, false), black(0.06));
		assert!(dropdown_fill(true, true).a > dropdown_fill(true, false).a && dropdown_fill(false, true).a > dropdown_fill(false, false).a);
		assert_eq!(highlight_fill(true), white(0.12));
		assert_eq!(highlight_fill(false), black(0.06));

	}

	#[test]
	fn rows_are_34_high_with_a_29_capsule_inset_8_in_the_liquid_look_only() {

		let (L, C) = (metrics(true), metrics(false));
		assert_eq!((L.row_h, L.hl_h, L.pad_x, L.pad_y), (34.0, 29.0, 8.0, 6.0));
		assert_eq!(L.sep_inset + L.pad_x, 18.0, "hairlines are 18 px in from the panel's edge");
		assert_eq!((C.row_h, C.pad_x, C.pad_y, C.sep_h, C.sep_inset), (32.0, 4.0, 4.0, 9.0, 0.0));
		assert_eq!(highlight_top(68.0, &L), 68.0 + 2.5);
		assert!(near(highlight_top(0.0, &L) + L.hl_h / 2.0, L.row_h / 2.0));

	}

	#[test]
	fn the_tick_moves_to_the_leading_edge_and_the_other_rows_make_room() {

		assert!(!has_tick_column(false, true) && !has_tick_column(false, false));
		assert!(has_tick_column(true, true));
		assert!(!has_tick_column(true, false));
		assert_eq!(tick_slot(true, true), TickSlot::Tick);
		assert_eq!(tick_slot(true, false), TickSlot::Blank, "the same column, so the labels line up");
		assert_eq!(tick_slot(false, false), TickSlot::None);
		assert_eq!(tick_slot(false, true), TickSlot::None, "no column, no tick here");
		assert!(tick_cell(TickSlot::None, white(1.0)).is_none());

	}

	#[test]
	fn a_row_partly_out_of_the_list_means_the_list_will_scroll() {

		assert!(row_in_view(100.0, 400.0, 100.0, 134.0));
		assert!(row_in_view(100.0, 400.0, 366.0, 400.0), "touching the edge is inside");
		assert!(!row_in_view(100.0, 400.0, 380.0, 414.0), "cut at the bottom: the list scrolls");
		assert!(!row_in_view(100.0, 400.0, 80.0, 114.0), "cut at the top");
		assert!(!row_in_view(100.0, 400.0, 500.0, 534.0), "far below");

	}

	#[test]
	fn the_highlight_glides_over_120_ms_to_the_row_it_is_sent_to() {

		let Ms = Duration::from_millis;
		assert_eq!(glide_pos(0.0, 100.0, Ms(0), true), 0.0);
		assert_eq!(glide_pos(0.0, 100.0, Ms(120), true), 100.0);
		assert_eq!(glide_pos(0.0, 100.0, Ms(500), true), 100.0);
		let Half = glide_pos(0.0, 100.0, Ms(60), true);
		assert!(Half > 50.0 && Half < 100.0, "{Half}");
		assert!(glide_pos(100.0, 0.0, Ms(60), true) < 50.0);
		assert_eq!(glide_pos(0.0, 100.0, Ms(0), false), 100.0);
		assert_eq!(glide_pos(100.0, 3.0, Ms(10), false), 3.0);

	}

	#[test]
	fn one_capsule_moves_and_a_new_aim_starts_from_where_it_is() {

		let T0 = Instant::now();
		let Ms = Duration::from_millis;
		let mut G = Glide::at(2.5);
		assert_eq!(G.pos(T0, true), 2.5);
		assert!(!G.running(T0, true), "nothing to draw while it rests");
		assert_eq!(G.aim(2.5, T0, true), 2.5);
		assert!(!G.running(T0, true));
		assert_eq!(G.aim(36.5, T0, true), 2.5);
		assert!(G.running(T0 + Ms(10), true));
		let Mid = G.aim(36.5, T0 + Ms(60), true);
		assert!(Mid > 2.5 && Mid < 36.5);
		assert_eq!(G.aim(36.5, T0 + Ms(120), true), 36.5);
		assert!(!G.running(T0 + Ms(120), true), "no more frames once it has arrived");
		let mut G = Glide::at(0.0);
		G.aim(100.0, T0, true);
		let Here = G.pos(T0 + Ms(60), true);
		assert!(near(G.aim(200.0, T0 + Ms(60), true), Here));
		let mut G = Glide::at(0.0);
		assert_eq!(G.aim(100.0, T0, false), 100.0);
		assert!(!G.running(T0, false));
		G.aim(50.0, T0, true);
		G.jump(7.0);
		assert_eq!((G.pos(T0, true), G.running(T0, true)), (7.0, false));

	}
}

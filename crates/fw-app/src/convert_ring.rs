use std::f32::consts::{PI, TAU};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_ui::FluentBuilder as _;

use crate::fluent_menu::{Item, Run, Sub};
use crate::theme::Palette;

pub const DWELL: Duration = Duration::from_millis(420);
pub const STILL_PX: f32 = 6.0;
pub const MAX_TARGETS: usize = 14;
pub const QUIET: Duration = Duration::from_millis(300);

pub const HOLE_R: f32 = 50.0;

pub const HOLD_MS: f32 = 700.0;

static OPEN: AtomicBool = AtomicBool::new(false);

pub fn is_open() -> bool {
	OPEN.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
	Drag,
	Click,
}

#[derive(Default)]
pub struct RingState {
	pub open: Option<Ring>,
	pub rest: Option<(Point<Pixels>, u64)>,
	pub serial: u64,
	pub paths: Option<(Rc<Vec<PathBuf>>, bool)>,
	pub seen: Option<Instant>,
	pub over_target: Option<Instant>,
}

impl RingState {
	pub fn end(&mut self) -> Option<Ring> {

		self.rest = None;
		self.paths = None;
		self.seen = None;
		self.over_target = None;
		if self.open.is_some() {
			OPEN.store(false, Ordering::Relaxed);
		}
		self.open.take()

	}

	pub fn note_target(&mut self, Now: Instant) {
		self.over_target = Some(Now);
	}

	pub fn target_blocks_open(&self, Now: Instant) -> bool {
		self.over_target.is_some_and(|T| Now.saturating_duration_since(T) <= QUIET)
	}

	pub fn escape(&mut self) -> bool {
		self.end().is_some()
	}

	pub fn show(&mut self, Ring: Ring) {

		OPEN.store(true, Ordering::Relaxed);
		self.open = Some(Ring);

	}
}

pub fn still(A: Point<Pixels>, B: Point<Pixels>) -> bool {

	let (Dx, Dy) = (f32::from(A.x - B.x), f32::from(A.y - B.y));
	Dx * Dx + Dy * Dy <= STILL_PX * STILL_PX

}

#[derive(Clone)]
pub struct Target {
	pub label: SharedString,
	pub run: Run,
}

pub struct Ring {
	pub center: Point<Pixels>,
	pub targets: Vec<Target>,
	pub hot: Option<usize>,
	pub hot_since: Instant,
	pub serial: u64,
	pub opened: Instant,
	pub mode: Mode,
}

impl Ring {
	pub fn new(Center: Point<Pixels>, Targets: Vec<Target>, Serial: u64, Mode: Mode) -> Ring {

		let Now = Instant::now();
		Ring { center: Center, targets: Targets, hot: None, hot_since: Now, serial: Serial, opened: Now, mode: Mode }

	}

	pub fn point_at(&mut self, Dx: f32, Dy: f32) -> bool {

		let H = hit(Dx, Dy, self.targets.len()).flatten();
		if H == self.hot {
			return false;
		}
		self.hot = H;
		self.hot_since = Instant::now();
		true

	}

	pub fn options_armed(&self) -> bool {
		self.hot.is_some() && self.hot_since.elapsed().as_secs_f32() * 1000.0 >= HOLD_MS
	}
}

pub fn targets_of(Rows: Vec<Item>) -> Vec<Target> {

	let mut Out = Vec::new();
	for Row in Rows {
		match Row {
			Item::Action { label: Label, enabled: true, run, .. } => Out.push(Target { label: Label, run }),
			Item::Sub { items: Sub::Items(Items), .. } => Out.extend(targets_of(Items.to_vec())),
			_ => {}
		}
	}
	Out

}

pub fn outer_radius(N: usize) -> f32 {

	let Mid = if N <= 2 { 0.0 } else { 26.0 / (PI / N as f32).sin() };
	(2.0 * Mid - HOLE_R).clamp(HOLE_R + 74.0, 170.0)

}

pub fn box_half(N: usize) -> f32 {
	outer_radius(N) + 8.0f32 + 6.0 + 4.0
}

pub fn fit_center(At: Point<Pixels>, Size: Size<Pixels>, N: usize) -> Point<Pixels> {

	let M = box_half(N);
	let Fit = |V: f32, Len: f32| if Len < 2.0 * M { Len / 2.0 } else { V.clamp(M, Len - M) };
	point(px(Fit(f32::from(At.x), f32::from(Size.width))), px(Fit(f32::from(At.y), f32::from(Size.height))))

}

pub fn angle(I: usize, N: usize) -> f32 {
	-PI / 2.0 + I as f32 * TAU / N.max(1) as f32
}

pub fn hit(Dx: f32, Dy: f32, N: usize) -> Option<Option<usize>> {

	let D = (Dx * Dx + Dy * Dy).sqrt();
	if D < HOLE_R || N == 0 {
		return Some(None);
	}
	if D > outer_radius(N) + 48.0 {
		return None;
	}
	let A = Dy.atan2(Dx);
	let Step = TAU / N as f32;
	let FromFirst = (A - angle(0, N)).rem_euclid(TAU);
	Some(Some(((FromFirst / Step).round() as usize) % N))

}

fn ease_out_back(T: f32) -> f32 {

	let C1 = 1.2;
	let C3 = C1 + 1.0;
	let X = T - 1.0;
	1.0 + C3 * X * X * X + C1 * X * X

}

fn ease_out_cubic(T: f32) -> f32 {
	1.0 - (1.0 - T.clamp(0.0, 1.0)).powi(3)
}

fn slice_progress(I: usize, Ms: f32) -> f32 {
	((Ms - I as f32 * 42.0f32) / 170.0f32).clamp(0.0, 1.0)
}

fn arc(C: (f32, f32), R: f32, A0: f32, A1: f32, Out: &mut Vec<Point<Pixels>>) {

	let Steps = (((A1 - A0).abs() * R) / 4.0).ceil().max(2.0) as usize;
	for K in 0..=Steps {
		let A = A0 + (A1 - A0) * K as f32 / Steps as f32;
		Out.push(point(px(C.0 + A.cos() * R), px(C.1 + A.sin() * R)));
	}

}

fn fill(Points: &[Point<Pixels>]) -> Option<Path> {

	let mut B = PathBuilder::fill();
	B.add_polygon(Points, true);
	B.build().ok()

}

fn stroke(Points: &[Point<Pixels>], Width: f32, Closed: bool) -> Option<Path> {

	let mut B = PathBuilder::stroke(px(Width));
	B.add_polygon(Points, Closed);
	B.build().ok()

}

impl Ring {
	pub fn render(&self, P: &Palette, At: Point<Pixels>) -> AnyElement {

		let N = self.targets.len();
		let Outer = outer_radius(N);
		let Animate = crate::settings::animations();
		let Ms = if Animate { self.opened.elapsed().as_secs_f32() * 1000.0 } else { 10_000.0 };
		let HotMs = if Animate { self.hot_since.elapsed().as_secs_f32() * 1000.0 } else { 10_000.0 };
		let (Cx, Cy) = (f32::from(At.x), f32::from(At.y));
		let Grow = 0.86 + 0.14 * ease_out_back((Ms / 300.0f32).clamp(0.0, 1.0));
		let Turn = if Animate { (Ms / 1600.0f32) * TAU } else { 0.0 };
		let Hot = self.hot;
		let Lift = 8.0f32 * ease_out_cubic(HotMs / 110.0);
		let Pop = ease_out_back((Ms / (300.0f32 * 0.8)).clamp(0.0, 1.0));
		let RealHotMs = self.hot_since.elapsed().as_secs_f32() * 1000.0;
		let Arm = if Hot.is_none() || RealHotMs < HOLD_MS {
			0.0
		} else if Animate {
			ease_out_cubic((RealHotMs - HOLD_MS) / 200.0f32)
		} else {
			1.0
		};

		let Surface = P.card_bg;
		let Line = P.border;
		let Accent = P.accent;
		let Hole = P.content_bg;
		let Shadow = gpui::black().opacity(if P.dark { 0.35 } else { 0.14 });

		let Painter = canvas(
			|_, _, _| {},
			move |Bounds, _, Window, _| {
				let O = (f32::from(Bounds.origin.x) + Cx, f32::from(Bounds.origin.y) + Cy);
				let Step = TAU / N.max(1) as f32;
				let Open = ease_out_cubic(Ms / 300.0f32);
				if Open > 0.0 {
					let mut Pts = Vec::new();
					arc(O, (HOLE_R - 3.0f32) * Grow, 0.0, TAU, &mut Pts);
					if let Some(Path) = fill(&Pts) {
						Window.paint_path(Path, Hole.opacity(0.94 * Open));
					}
				}
				for I in 0..N {
					let T = slice_progress(I, Ms);
					if T <= 0.0 {
						continue;
					}
					let IsHot = Hot == Some(I);
					let RIn = HOLE_R * Grow;
					let ROut = Outer * Grow + if IsHot { Lift + 6.0 * Arm } else { -28.0 * Arm };
					let T = if IsHot { T } else { T * (1.0 - 0.72 * Arm) };
					let MidR = (RIn + ROut) / 2.0;
					let HalfGap = (3.0f32 / 2.0) / MidR;
					let A0 = angle(I, N) - Step / 2.0 + HalfGap;
					let Full = Step - 2.0 * HalfGap;
					let A1 = A0 + Full * ease_out_cubic(T);
					let mut Pts = Vec::new();
					arc(O, ROut, A0, A1, &mut Pts);
					arc(O, RIn, A1, A0, &mut Pts);
					let Shade: Vec<Point<Pixels>> = Pts.iter().map(|Q| point(Q.x, Q.y + px(3.))).collect();
					if let Some(Path) = fill(&Shade) {
						Window.paint_path(Path, Shadow.opacity(Shadow.a * T));
					}
					let Body = if IsHot { Accent } else { Surface };
					if let Some(Path) = fill(&Pts) {
						Window.paint_path(Path, Body.opacity(T * if IsHot { 1.0 } else { 0.97 }));
					}
					if !IsHot && let Some(Path) = stroke(&Pts, 1.0, true) {
						Window.paint_path(Path, Line.opacity(T));
					}
				}
				if Open > 0.0 {
					let A0 = Turn;
					let A1 = Turn + 1.5 * PI * Open;
					let mut Pts = Vec::new();
					arc(O, 37.0f32, A0, A1, &mut Pts);
					if let Some(Path) = stroke(&Pts, 2.4, false) {
						Window.paint_path(Path, Accent.opacity(Open));
					}
					let Tip = (O.0 + A1.cos() * 37.0f32, O.1 + A1.sin() * 37.0f32);
					let (Tx, Ty) = (-A1.sin(), A1.cos());
					let (Nx, Ny) = (A1.cos(), A1.sin());
					let Head = [
						point(px(Tip.0 + Tx * 6.0), px(Tip.1 + Ty * 6.0)),
						point(px(Tip.0 - Tx * 2.0 + Nx * 5.0), px(Tip.1 - Ty * 2.0 + Ny * 5.0)),
						point(px(Tip.0 - Tx * 2.0 - Nx * 5.0), px(Tip.1 - Ty * 2.0 - Ny * 5.0)),
					];
					if let Some(Path) = fill(&Head) {
						Window.paint_path(Path, Accent.opacity(Open));
					}
				}
				let R = 24.0f32 * Pop.max(0.0);
				if R > 1.0 {
					let mut Pts = Vec::new();
					arc(O, R, 0.0, TAU, &mut Pts);
					if let Some(Path) = fill(&Pts) {
						Window.paint_path(Path, Surface);
					}
					if let Some(Path) = stroke(&Pts, 1.0, true) {
						Window.paint_path(Path, Line);
					}
					let S = 20.0 / 24.0 * Pop.clamp(0.0, 1.0);
					let Zap: Vec<Point<Pixels>> = [(13.0, 2.0), (3.0, 14.0), (12.0, 14.0), (11.0, 22.0), (21.0, 10.0), (12.0, 10.0)]
						.iter()
						.map(|(X, Y)| point(px(O.0 + (X - 12.0) * S), px(O.1 + (Y - 12.0) * S)))
						.collect();
					if let Some(Path) = fill(&Zap) {
						Window.paint_path(Path, Accent);
					}
				}
			},
		)
		.absolute()
		.inset_0();

		let mut Labels = Vec::new();
		for (I, T) in self.targets.iter().enumerate() {
			let K = slice_progress(I, Ms);
			if K <= 0.0 {
				continue;
			}
			let IsHot = Hot == Some(I);
			let K = if IsHot { K } else { K * (1.0 - 0.72 * Arm) };
			let RIn = HOLE_R * Grow;
			let ROut = Outer * Grow + if IsHot { Lift + 6.0 * Arm } else { -28.0 * Arm };
			let Mid = (RIn + ROut) / 2.0;
			let A = angle(I, N);
			let (X, Y) = (Cx + A.cos() * Mid, Cy + A.sin() * Mid);
			Labels.push(
				div()
					.absolute()
					.left(px(X))
					.top(px(Y))
					.w(px(0.))
					.h(px(0.))
					.flex()
					.items_center()
					.justify_center()
					.opacity(ease_out_cubic(K))
					.child(
						div()
							.flex()
							.flex_col()
							.items_center()
							.whitespace_nowrap()
							.text_xs()
							.font_weight(FontWeight::SEMIBOLD)
							.text_color(if IsHot { P.accent_text } else { P.text })
							.child(T.label.clone())
							.when(IsHot && Arm > 0.0, |D| {
								D.child(div().opacity(Arm).mt(px(2. * Arm)).child(Icon::new(L::Settings).size(px(13.)).text_color(P.accent_text)))
							}),
					),
			);
		}

		div().absolute().inset_0().child(Painter).children(Labels).into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::{HOLE_R, ease_out_back, fit_center, hit, outer_radius, slice_progress};

	#[test]
	fn the_first_slice_is_at_the_top_and_the_pointer_picks_the_nearest() {

		let N = 6;
		let R = (HOLE_R + outer_radius(N)) / 2.0;
		assert_eq!(hit(0.0, -R, N), Some(Some(0)));
		assert_eq!(hit(R, 0.0, N), Some(Some(2)));
		assert_eq!(hit(0.0, R, N), Some(Some(3)));
		assert_eq!(hit(-10.0, -R, N), Some(Some(0)));

	}

	#[test]
	fn the_hole_chooses_nothing_and_far_away_leaves_the_ring() {

		assert_eq!(hit(5.0, 5.0, 4), Some(None));
		assert_eq!(hit(0.0, -(HOLE_R - 1.0), 4), Some(None));
		assert_eq!(hit(0.0, -(outer_radius(4) + 200.0), 4), None);
		assert_eq!(hit(80.0, 80.0, 0), Some(None), "no targets, nothing to pick");

	}

	#[test]
	fn more_slices_make_a_wider_ring_within_limits() {

		assert!(outer_radius(3) >= HOLE_R + 74.0);
		assert!(outer_radius(12) > outer_radius(6));
		assert_eq!(outer_radius(40), 170.0);

	}

	#[test]
	fn a_ring_stays_where_it_was_asked_for_unless_the_window_edge_cuts_it() {

		use gpui::{point, px, size};
		let List = size(px(800.), px(600.));
		let M = outer_radius(12) + 18.0;
		let C = fit_center(point(px(30.), px(20.)), List, 12);
		assert_eq!((f32::from(C.x), f32::from(C.y)), (M, M));
		let C = fit_center(point(px(400.), px(300.)), List, 12);
		assert_eq!((f32::from(C.x), f32::from(C.y)), (400., 300.));
		let C = fit_center(point(px(10.), px(10.)), size(px(200.), px(150.)), 12);
		assert_eq!((f32::from(C.x), f32::from(C.y)), (100., 75.));

	}

	#[test]
	fn escape_puts_an_open_ring_away_and_is_false_when_none_is_open() {

		use super::{Mode, Ring, RingState, is_open};
		use gpui::{point, px};
		let mut St = RingState::default();
		assert!(!St.escape(), "no ring: Esc is the list's own");
		for Mode in [Mode::Click, Mode::Drag] {
			St.show(Ring::new(point(px(10.), px(10.)), Vec::new(), 1, Mode));
			assert!(is_open());
			assert!(St.escape());
			assert!(St.open.is_none() && !is_open());
			assert!(!St.escape(), "the second Esc is the list's");
		}

	}

	#[test]
	fn the_opening_sweeps_slice_after_slice_and_settles() {

		assert_eq!(slice_progress(0, 0.0), 0.0);
		assert!(slice_progress(0, 100.0) > slice_progress(5, 100.0));
		assert_eq!(slice_progress(13, 1000.0), 1.0);
		assert!((ease_out_back(1.0) - 1.0).abs() < 1e-5);
		assert!(ease_out_back(0.0).abs() < 1e-5);

	}

	#[test]
	fn hovering_an_item_drop_target_blocks_the_drag_ring_until_it_leaves() {

		use super::{DWELL, QUIET, RingState};
		use std::time::{Duration, Instant};

		let T0 = Instant::now();
		let mut St = RingState::default();
		assert!(!St.target_blocks_open(T0));

		St.note_target(T0);
		assert!(St.target_blocks_open(T0));
		assert!(St.target_blocks_open(T0 + QUIET));
		assert!(!St.target_blocks_open(T0 + QUIET + Duration::from_millis(1)));
		assert!(!St.target_blocks_open(T0 + DWELL), "DWELL exceeds QUIET so resting on empty space opens on time");

		St.note_target(T0 + Duration::from_millis(100));
		assert!(St.target_blocks_open(T0 + Duration::from_millis(200)));
		St.end();
		assert!(!St.target_blocks_open(T0 + Duration::from_millis(200)));

	}
}

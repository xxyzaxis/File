use super::layout::Rect;
use super::panel::Side;
use super::startpage;

pub const OPEN_MS: u32 = 220;
pub const CLOSE_MS: u32 = 160;
pub const CONTENT_FADE_START: f32 = 0.5;
pub const ARM_ENGINE_MAX_MS: u64 = 1000;

pub const OWN_ROW_H: f32 = startpage::DIVIDER_H + startpage::FOOTER_H;

pub fn height_without_own_row(H: f32) -> f32 {
	(H - OWN_ROW_H).max(1.0)
}

pub fn height_with_own_row(ContentH: f32) -> f32 {
	ContentH + OWN_ROW_H
}

pub type FRect = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
	BottomLeft,
	BottomRight,
}

impl From<Side> for Corner {
	fn from(Side: Side) -> Corner {
		match Side {
			Side::Left => Corner::BottomLeft,
			Side::Right => Corner::BottomRight,
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stays {
	Row,
	RowAndField,
}

impl Stays {
	pub fn field_is_the_panels(self) -> bool {
		self == Stays::RowAndField
	}
}

fn lerp(a: f32, B: f32, T: f32) -> f32 {
	a + (B - a) * T
}

fn smoothstep(a: f32, B: f32, X: f32) -> f32 {

	let T = ((X - a) / (B - a)).clamp(0.0, 1.0);
	T * T * (3.0 - 2.0 * T)

}

pub fn ease_out(X: f32) -> f32 {
	super::spring::curve(X)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec {
	pub island: Rect,
	pub grown: Rect,
	pub corner: Corner,
	pub radius_from: f32,
	pub radius_to: f32,
}

pub fn grown_rect(Island: Rect, Panel: Rect) -> Rect {
	Rect::new(Island.left.min(Panel.left), Island.top.min(Panel.top), Island.right.max(Panel.right), Island.bottom.max(Panel.bottom))
}

fn frect(R: Rect) -> FRect {
	[R.left as f32, R.top as f32, R.width() as f32, R.height() as f32]
}

impl Spec {
	pub fn new(Island: Rect, Panel: Rect, Corner: Corner, RadiusFrom: f32, RadiusTo: f32) -> Spec {
		Spec { island: Island, grown: grown_rect(Island, Panel), corner: Corner, radius_from: RadiusFrom.max(0.0), radius_to: RadiusTo.max(0.0) }
	}

	pub fn corner_is_fixed(&self) -> bool {
		match self.corner {
			Corner::BottomLeft => self.grown.left == self.island.left && self.grown.bottom == self.island.bottom,
			Corner::BottomRight => self.grown.right == self.island.right && self.grown.bottom == self.island.bottom,
		}
	}

	pub fn at(&self, s: f32) -> Frame {

		let s = if s.is_finite() { s.clamp(0.0, 1.0) } else { 0.0 };
		let U = ease_out(s);
		let (a, B) = (frect(self.island), frect(self.grown));
		let Left = lerp(a[0], B[0], U);
		let Top = lerp(a[1], B[1], U);
		let Right = lerp(a[0] + a[2], B[0] + B[2], U);
		let Bottom = lerp(a[1] + a[3], B[1] + B[3], U);
		let rect = [Left, Top, Right - Left, Bottom - Top];
		let Radius = lerp(self.radius_from, self.radius_to, U).min(rect[2].min(rect[3]) / 2.0).max(0.0);
		Frame {
			s,
			u: U,
			rect,
			radius: Radius,
			content: smoothstep(CONTENT_FADE_START, 1.0, s),
		}

	}

	pub fn in_window(&self, Frame: &Frame) -> FRect {
		[Frame.rect[0] - self.grown.left as f32, Frame.rect[1] - self.grown.top as f32, Frame.rect[2], Frame.rect[3]]
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
	pub s: f32,
	pub u: f32,
	pub rect: FRect,
	pub radius: f32,
	pub content: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wash {
	pub alpha: f32,
	pub plain: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
	s0: f32,
	t0: u64,
	open: bool,
}

impl Motion {
	pub const fn closed() -> Motion {
		Motion { s0: 0.0, t0: 0, open: false }
	}

	pub fn s_at(&self, Now: u64) -> f32 {

		let Dt = Now.saturating_sub(self.t0) as f32;
		if self.open { (self.s0 + Dt / OPEN_MS as f32).min(1.0) } else { (self.s0 - Dt / CLOSE_MS as f32).max(0.0) }

	}

	pub fn open(&mut self, Now: u64, Animate: bool) {

		self.s0 = if Animate { self.s_at(Now) } else { 1.0 };
		self.t0 = Now;
		self.open = true;

	}

	pub fn close(&mut self, Now: u64, Animate: bool) {

		self.s0 = if Animate { self.s_at(Now) } else { 0.0 };
		self.t0 = Now;
		self.open = false;

	}

	pub fn is_opening(&self) -> bool {
		self.open
	}

	pub fn settled(&self, Now: u64) -> bool {
		self.s_at(Now) == if self.open { 1.0 } else { 0.0 }
	}

	pub fn remaining_ms(&self, Now: u64) -> u32 {

		let s = self.s_at(Now);
		if self.open { ((1.0 - s) * OPEN_MS as f32).ceil() as u32 } else { (s * CLOSE_MS as f32).ceil() as u32 }

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
	Running,
	Starting,
	Gone,
}

pub fn arm_done(Engine: Engine, WaitedMs: u64) -> bool {
	match Engine {
		Engine::Running | Engine::Gone => true,
		Engine::Starting => WaitedMs >= ARM_ENGINE_MAX_MS,
	}
}

pub fn set_frameless(Hwnd: isize, On: bool) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmSetWindowAttribute};
	if Hwnd == 0 {
		return;
	}
	let H = HWND(Hwnd as *mut _);
	let Corners = if On { DWMWCP_DONOTROUND } else { DWMWCP_ROUND };
	let Border: u32 = if On { DWMWA_COLOR_NONE } else { DWMWA_COLOR_DEFAULT };
	unsafe {
		let _ = DwmSetWindowAttribute(H, DWMWA_WINDOW_CORNER_PREFERENCE, &Corners as *const _ as _, size_of_val(&Corners) as u32);
		let _ = DwmSetWindowAttribute(H, DWMWA_BORDER_COLOR, &Border as *const u32 as _, size_of::<u32>() as u32);
	}

}

pub fn clear_region(Hwnd: isize) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::Graphics::Gdi::SetWindowRgn;
	if Hwnd == 0 {
		return;
	}
	unsafe {
		SetWindowRgn(HWND(Hwnd as *mut _), None, false);
	}

}

pub fn reaches_other_island(Grown: Rect, Other: Rect, Margin: i32) -> bool {
	Other.width() > 0
		&& Other.height() > 0
		&& Other.left < Grown.right + Margin
		&& Other.right > Grown.left - Margin
		&& Other.top < Grown.bottom + Margin
		&& Other.bottom > Grown.top - Margin
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
	Arming,
	Running,
	Closed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Again {
	Same,
	TurnedBack { from: f32, remaining_ms: u32 },
	Restarted,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shrink {
	Nothing,
	Shrinking { from: f32, remaining_ms: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Arrival {
	Idle,
	Late { remaining_ms: u32 },
	Opened,
	Home,
}

pub const RESIZE_MS: f32 = 380.0;
pub const RESIZE_BOUNCE: f32 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resize {
	off: [f32; 4],
	vel: [f32; 4],
	started_ms: u64,
	settle_ms: u32,
}

fn edges(R: FRect) -> [f32; 4] {
	[R[0], R[1], R[0] + R[2], R[1] + R[3]]
}

fn edges_of(R: Rect) -> [f32; 4] {
	[R.left as f32, R.top as f32, R.right as f32, R.bottom as f32]
}

impl Resize {
	fn spring() -> super::spring::Spring {
		super::spring::Spring::new(RESIZE_MS, RESIZE_BOUNCE)
	}

	pub fn start(Glass: FRect, Vel: [f32; 4], To: Rect, NowMs: u64) -> Resize {

		let (From, To) = (edges(Glass), edges_of(To));
		let Off = [From[0] - To[0], From[1] - To[1], From[2] - To[2], From[3] - To[3]];
		let Vel = Vel.map(|V| if V.is_finite() { V } else { 0.0 });
		let Settle = (0..4).map(|I| Self::spring().settle_ms(Off[I], Vel[I], 0.4)).fold(0.0f32, f32::max).ceil().min(3_000.0) as u32;
		Resize { off: Off, vel: Vel, started_ms: NowMs, settle_ms: Settle }

	}

	pub fn glass(&self, To: Rect, NowMs: u64) -> (FRect, [f32; 4]) {

		let To = edges_of(To);
		if self.done(NowMs) {
			return ([To[0], To[1], To[2] - To[0], To[3] - To[1]], [0.0; 4]);
		}
		let T = NowMs.saturating_sub(self.started_ms) as f32;
		let (mut E, mut V) = ([0.0f32; 4], [0.0f32; 4]);
		for I in 0..4 {
			if self.off[I] != 0.0 || self.vel[I] != 0.0 {
				let (Ei, Vi) = Self::spring().at(self.off[I], self.vel[I], T);
				(E[I], V[I]) = (To[I] + Ei, Vi);
			} else {
				E[I] = To[I];
			}
		}
		([E[0], E[1], (E[2] - E[0]).max(0.0), (E[3] - E[1]).max(0.0)], V)

	}

	pub fn done(&self, NowMs: u64) -> bool {
		NowMs.saturating_sub(self.started_ms) >= u64::from(self.settle_ms)
	}

	pub fn remaining_ms(&self, NowMs: u64) -> u32 {
		u64::from(self.settle_ms).saturating_sub(NowMs.saturating_sub(self.started_ms)) as u32
	}

	pub fn window(Glass: FRect, To: Rect) -> Rect {

		let (From, ToE) = (edges(Glass), edges_of(To));
		let mut Lo = [0.0f32; 4];
		let mut Hi = [0.0f32; 4];
		for I in 0..4 {
			let Past = ToE[I] - (From[I] - ToE[I]) * 0.04f32;
			Lo[I] = From[I].min(ToE[I]).min(Past);
			Hi[I] = From[I].max(ToE[I]).max(Past);
		}
		Rect::new(Lo[0].floor() as i32, Lo[1].floor() as i32, Hi[2].ceil() as i32, Hi[3].ceil() as i32)

	}
}

pub fn glass_in(Glass: FRect, Window: Rect) -> FRect {

	let (G, W) = (edges(Glass), edges_of(Window));
	let (L, T) = (G[0].clamp(W[0], W[2]), G[1].clamp(W[1], W[3]));
	let (R, B) = (G[2].clamp(L, W[2]), G[3].clamp(T, W[3]));
	[L, T, R - L, B - T]

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Run {
	pub phase: Phase,
	motion: Motion,
	pub animate: bool,
}

impl Run {
	pub const fn new(Animate: bool) -> Run {
		Run { phase: Phase::Arming, motion: Motion::closed(), animate: Animate }
	}

	pub fn s_at(&self, Now: u64) -> f32 {
		match self.phase {
			Phase::Arming | Phase::Closed => 0.0,
			Phase::Running => self.motion.s_at(Now),
		}
	}

	pub fn is_opening(&self) -> bool {
		self.motion.is_opening()
	}

	pub fn is_closing(&self) -> bool {
		self.phase == Phase::Running && !self.motion.is_opening()
	}

	pub fn moving(&self, Now: u64) -> bool {
		self.phase == Phase::Running && !self.motion.settled(Now)
	}

	pub fn remaining_ms(&self, Now: u64) -> u32 {
		self.motion.remaining_ms(Now)
	}

	pub fn reopen(&mut self, Now: u64, Animate: bool) -> Again {

		self.animate = Animate;
		match self.phase {
			Phase::Closed => {
				self.phase = Phase::Arming;
				self.motion = Motion::closed();
				Again::Restarted
			}
			Phase::Running if !self.motion.is_opening() => {
				let From = self.motion.s_at(Now);
				self.motion.open(Now, Animate);
				Again::TurnedBack { from: From, remaining_ms: self.motion.remaining_ms(Now) }
			}
			_ => Again::Same,
		}

	}

	pub fn start(&mut self, Now: u64) -> u32 {

		self.motion.open(Now, self.animate);
		self.phase = Phase::Running;
		self.motion.remaining_ms(Now)

	}

	pub fn begin_close(&mut self, Now: u64) -> Shrink {

		if self.phase != Phase::Running {
			return Shrink::Nothing;
		}
		let From = self.motion.s_at(Now);
		self.motion.close(Now, self.animate);
		Shrink::Shrinking { from: From, remaining_ms: self.motion.remaining_ms(Now) }

	}

	pub fn wash_alpha(&self, U: f32, GlassFallback: bool) -> f32 {
		match self.phase {
			Phase::Running | Phase::Closed if GlassFallback => 1.0,
			Phase::Running => U.clamp(0.0, 1.0),
			Phase::Arming | Phase::Closed => 0.0,
		}
	}

	pub fn wash(&self, U: f32, EngineRunning: bool) -> Wash {
		Wash { alpha: self.wash_alpha(U, !EngineRunning), plain: !EngineRunning }
	}

	pub fn settle(&mut self, Now: u64) -> Arrival {

		if self.phase != Phase::Running {
			return Arrival::Idle;
		}
		if !self.motion.settled(Now) {
			return Arrival::Late { remaining_ms: self.motion.remaining_ms(Now) };
		}
		if self.motion.is_opening() {
			Arrival::Opened
		} else {
			self.phase = Phase::Closed;
			Arrival::Home
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn glass_of(Height: i32) -> Rect {
		Rect::new(1500, 1300 - Height, 1880, 1300)
	}

	fn fr(R: Rect) -> FRect {
		[R.left as f32, R.top as f32, R.width() as f32, R.height() as f32]
	}

	#[test]
	fn a_standing_glass_goes_to_its_new_size_on_a_spring_and_its_anchored_edges_never_move() {

		let (Tall, Short) = (glass_of(600), glass_of(200));
		let R = Resize::start(fr(Tall), [0.0; 4], Short, 1_000);
		assert_eq!(R.glass(Short, 1_000).0, fr(Tall), "it starts where the glass is");
		let mut SwungPast = false;
		let mut LastTop = 700.0f32;
		for Ms in (0..=u64::from(R.settle_ms)).step_by(4) {
			let (G, _) = R.glass(Short, 1_000 + Ms);
			assert_eq!((G[0], G[0] + G[2], G[1] + G[3]), (1500.0, 1880.0, 1300.0), "at {Ms} ms");
			SwungPast |= G[1] > 1100.0;
			LastTop = G[1];
		}
		assert!(SwungPast, "a spring: it goes a little past its place before it rests");
		assert!((LastTop - 1100.0).abs() < 0.5, "and rests in its place ({LastTop})");
		assert!(R.done(1_000 + u64::from(R.settle_ms)) && !R.done(1_000 + u64::from(R.settle_ms) / 2));
		assert_eq!(R.glass(Short, 99_000), (fr(Short), [0.0; 4]), "arrived: exactly the new size, at rest");
		assert!(R.settle_ms > 200 && R.settle_ms < 1_500, "{} ms", R.settle_ms);

	}

	#[test]
	fn the_window_holds_the_glass_all_the_way_whether_it_grows_or_shrinks() {

		let (Tall, Short) = (glass_of(600), glass_of(200));
		for (From, To) in [(Tall, Short), (Short, Tall)] {
			let Window = Resize::window(fr(From), To);
			assert_eq!((Window.left, Window.right, Window.bottom), (1500, 1880, 1300));
			let R = Resize::start(fr(From), [0.0; 4], To, 0);
			for Ms in (0..=u64::from(R.settle_ms)).step_by(3) {
				let (G, _) = R.glass(To, Ms);
				assert!(G[1] >= Window.top as f32, "at {Ms} ms the glass's top {} is above the window's {}", G[1], Window.top);
				assert_eq!(glass_in(G, Window), G, "nothing of it is outside the window");
			}
		}
		let Window = Resize::window(fr(Short), Tall);
		assert!(Window.top < Tall.top && Tall.top - Window.top <= 20, "{Window:?}");
		assert_eq!(Resize::window(fr(Tall), Short).top, Tall.top);

	}

	#[test]
	fn a_change_in_mid_flight_starts_from_where_the_glass_is_and_as_fast_as_it_moves() {

		let (Tall, Short, Middle) = (glass_of(600), glass_of(200), glass_of(400));
		let First = Resize::start(fr(Tall), [0.0; 4], Short, 0);
		let (At, Vel) = First.glass(Short, 120);
		assert!(Vel[1] > 0.0, "the top is on its way down");
		let Second = Resize::start(At, Vel, Middle, 120);
		let (Again, Vel2) = Second.glass(Middle, 120);
		assert_eq!(Again, At, "no jump");
		assert!((Vel2[1] - Vel[1]).abs() < 1e-3, "no halt");
		assert_eq!(Second.glass(Middle, 60_000).0, fr(Middle));
		let Cut = glass_in([1500.0, 650.0, 380.0, 650.0], Tall);
		assert_eq!(Cut, fr(Tall));

	}
	use crate::dock::hit;
	use crate::dock::layout::{self, Widths};
	use crate::dock::panel::{self, GAP};
	use crate::dock::size::{self, DockSize};
	use crate::dock::startpage;

	const DPIS: [f32; 3] = [1.0, 1.25, 1.5];

	fn setup(Dpi: f32, SizeFactor: f32, Side: Side) -> (Rect, Rect, Spec) {

		let Work = Rect::new(0, 0, 2560, 1440 - (48.0 * Dpi).round() as i32);
		let Unit = size::unit(Dpi, SizeFactor);
		let Isl = layout::islands(Work, Unit, Widths { left: 330.0, middle: 600.0, right: 280.0 });
		let Island = if Side == Side::Left { Isl.left } else { Isl.right };
		let PanelRect = panel::place(Island, (startpage::PANEL_W, startpage::PANEL_MAX_H), Dpi, Side, Work);
		let Spec = Spec::new(Island, PanelRect, Side.into(), layout::radius() * Unit, 8.0 * Dpi);
		(Island, PanelRect, Spec)

	}

	#[test]
	fn the_grown_glass_holds_the_island_and_the_panel_and_keeps_the_anchored_corner() {
		for Dpi in DPIS {
			for F in DockSize::ALL.map(DockSize::factor) {
				for Side in [Side::Left, Side::Right] {
					let (Island, PanelRect, Spec) = setup(Dpi, F, Side);
					assert!(Spec.grown.covers(&Island) && Spec.grown.covers(&PanelRect), "{Dpi} {F} {Side:?}");
					assert_eq!(Spec.grown.top, PanelRect.top, "the panel's top is the glass's top");
					assert_eq!(Spec.grown.bottom, Island.bottom, "the island's bottom edge is the glass's bottom edge");
					assert!(Spec.corner_is_fixed(), "{Dpi} {F} {Side:?}: {Spec:?}");
					assert_eq!(Spec.grown.width(), PanelRect.width().max(Island.width()));
					assert_eq!(Spec.grown.height(), PanelRect.height() + layout::px(GAP, Dpi) + Island.height());
				}
			}
		}
	}

	#[test]
	fn at_the_dock_sizes_and_scales_the_glass_starts_as_the_island_and_ends_as_the_grown_rectangle() {
		for Dpi in DPIS {
			for s in DockSize::ALL {
				for Side in [Side::Left, Side::Right] {
					let (Island, _, Spec) = setup(Dpi, s.factor(), Side);
					let First = Spec.at(0.0);
					assert_eq!(First.rect, frect(Island), "{Dpi} {s:?} {Side:?}");
					assert_eq!(First.radius, Spec.radius_from.min(Island.height() as f32 / 2.0));
					assert_eq!(First.content, 0.0);
					let Last = Spec.at(1.0);
					assert_eq!(Last.rect, frect(Spec.grown));
					assert_eq!(Last.radius, Spec.radius_to);
					assert_eq!(Last.content, 1.0);
				}
			}
		}
	}

	#[test]
	fn the_anchored_corner_never_moves_and_the_glass_only_grows() {
		for Dpi in DPIS {
			for Side in [Side::Left, Side::Right] {
				let (Island, _, Spec) = setup(Dpi, 1.0, Side);
				let mut Prev = Spec.at(0.0);
				for I in 0..=1000 {
					let F = Spec.at(I as f32 / 1000.0);
					let [X, Y, W, H] = F.rect;
					match Spec.corner {
						Corner::BottomLeft => assert_eq!((X, Y + H), (Island.left as f32, Island.bottom as f32), "s={}", F.s),
						Corner::BottomRight => assert_eq!((X + W, Y + H), (Island.right as f32, Island.bottom as f32), "s={}", F.s),
					}
					assert!(W >= Prev.rect[2] - 1e-3 && H >= Prev.rect[3] - 1e-3, "it only grows: s={}", F.s);
					assert!(X >= Spec.grown.left as f32 - 1e-3 && Y >= Spec.grown.top as f32 - 1e-3, "s={}", F.s);
					assert!(X + W <= Spec.grown.right as f32 + 1e-3 && Y + H <= Spec.grown.bottom as f32 + 1e-3, "s={}", F.s);
					let (Lo, Hi) = (Spec.radius_from.min(Spec.radius_to), Spec.radius_from.max(Spec.radius_to));
					assert!(F.radius >= Lo.min(H / 2.0) - 1e-3 && F.radius <= Hi + 1e-3 && F.radius <= W.min(H) / 2.0 + 1e-3, "s={} r={}", F.s, F.radius);
					Prev = F;
				}
			}
		}
	}

	#[test]
	fn the_glass_leaves_fast_and_arrives_gently() {

		let (_, _, Spec) = setup(1.0, 1.0, Side::Left);
		let Early = Spec.at(0.25);
		assert!(Early.u > 0.55, "ease out: a quarter of the time is more than half of the way ({})", Early.u);
		let Mid = Spec.at(0.5);
		assert!(Mid.u > 0.85);
		let (a, B) = (Spec.at(0.9).u, Spec.at(1.0).u);
		assert!(B - a < 0.004, "it settles");
		assert!(Spec.at(0.05).u < 0.07);
		assert!((0..=100).all(|i| Spec.at(i as f32 / 100.0).u <= 1.0));
		assert_eq!(Spec.at(-3.0), Spec.at(0.0));
		assert_eq!(Spec.at(7.0), Spec.at(1.0));
		assert_eq!(Spec.at(f32::NAN), Spec.at(0.0), "not a number is the island");

	}

	#[test]
	fn the_content_fades_in_over_the_second_half_and_nothing_of_the_islands_row_does() {

		let (_, _, Spec) = setup(1.0, 1.0, Side::Left);
		let mut LastContent = 0.0;
		for I in 0..=100 {
			let F = Spec.at(I as f32 / 100.0);
			assert!(F.content >= LastContent - 1e-6);
			LastContent = F.content;
			if F.s <= CONTENT_FADE_START {
				assert_eq!(F.content, 0.0, "nothing of the panel before the middle: s={}", F.s);
			}
		}
		assert!(Spec.at(0.75).content > 0.0 && Spec.at(0.75).content < 1.0);
		assert_eq!(Spec.at(1.0).content, 1.0);
		assert!(Stays::RowAndField.field_is_the_panels());
		assert!(!Stays::Row.field_is_the_panels());

	}

	#[test]
	fn opening_takes_220_ms_and_closing_160() {

		let mut M = Motion::closed();
		assert!(M.settled(0) && M.s_at(10_000) == 0.0);
		M.open(1_000, true);
		assert!(M.is_opening() && !M.settled(1_000));
		assert_eq!(M.s_at(1_000), 0.0);
		assert!((M.s_at(1_110) - 0.5).abs() < 1e-5);
		assert_eq!(M.remaining_ms(1_000), 220);
		assert_eq!(M.remaining_ms(1_110), 110);
		assert!(!M.settled(1_219));
		assert!(M.settled(1_220) && M.s_at(1_220) == 1.0 && M.s_at(5_000) == 1.0);
		assert_eq!(M.remaining_ms(1_220), 0);
		M.close(2_000, true);
		assert!(!M.is_opening() && M.s_at(2_000) == 1.0);
		assert!((M.s_at(2_080) - 0.5).abs() < 1e-5);
		assert_eq!(M.remaining_ms(2_000), 160);
		assert!(!M.settled(2_159) && M.settled(2_160) && M.s_at(2_160) == 0.0);

	}

	#[test]
	fn a_reversal_turns_where_it_is_and_goes_back_the_way_it_came() {

		let mut M = Motion::closed();
		M.open(0, true);
		let s = M.s_at(110);
		M.close(110, true);
		assert_eq!(M.s_at(110), s, "no jump at the turn");
		assert_eq!(M.remaining_ms(110), 80);
		assert!(M.settled(190) && !M.settled(189));
		M.close(1_000, true);
		M.open(1_000, true);
		M.close(2_000, true);
		let Down = M.s_at(2_040);
		assert!((Down - 0.75).abs() < 1e-5);
		M.open(2_040, true);
		assert_eq!(M.s_at(2_040), Down);
		assert_eq!(M.remaining_ms(2_040), 55);
		let (_, _, Spec) = setup(1.5, 1.2, Side::Left);
		assert_eq!(Spec.at(M.s_at(2_040)), Spec.at(Down));

	}

	#[test]
	fn with_animations_off_it_is_there_in_one_frame_both_ways() {

		let mut M = Motion::closed();
		M.open(50, false);
		assert!(M.settled(50) && M.s_at(50) == 1.0 && M.remaining_ms(50) == 0);
		M.close(60, false);
		assert!(M.settled(60) && M.s_at(60) == 0.0 && M.remaining_ms(60) == 0);
		M.open(100, true);
		M.close(150, false);
		assert!(M.settled(150));
		M.open(500, true);
		assert_eq!(M.s_at(100), 0.0);

	}

	#[test]
	fn the_clock_waits_for_the_glass_but_not_for_ever() {

		assert!(!arm_done(Engine::Starting, 0));
		assert!(!arm_done(Engine::Starting, ARM_ENGINE_MAX_MS - 1));
		assert!(arm_done(Engine::Starting, ARM_ENGINE_MAX_MS));
		assert!(arm_done(Engine::Running, 0));
		assert!(arm_done(Engine::Gone, 0));

	}

	#[test]
	fn the_pointer_region_is_the_glass_at_every_frame() {
		for Dpi in DPIS {
			for Side in [Side::Left, Side::Right] {
				let (Island, PanelRect, Spec) = setup(Dpi, 1.0, Side);
				let (W, H) = (Spec.grown.width(), Spec.grown.height());
				let Parts = |s: f32| {
					let F = Spec.at(s);
					(hit::parts(Spec.in_window(&F), F.radius, &[], W, H), F)
				};
				let Inside = |P: &[hit::Part], X: i32, Y: i32| hit::takes_pointer(P, X - Spec.grown.left, Y - Spec.grown.top);
				let (P0, _) = Parts(0.0);
				let (Cx, Cy) = ((Island.left + Island.right) / 2, (Island.top + Island.bottom) / 2);
				assert!(Inside(&P0, Cx, Cy));
				assert!(!Inside(&P0, Cx, PanelRect.top + 40), "{Dpi} {Side:?}: the panel is not there yet");
				assert!(!Inside(&P0, Cx, Island.top - 6), "the gap is not the island's");
				let (P1, _) = Parts(1.0);
				assert!(Inside(&P1, Cx, PanelRect.top + 40) && Inside(&P1, Cx, Cy) && Inside(&P1, Cx, Island.top - 6));
				assert!(!Inside(&P1, Spec.grown.left, Spec.grown.top), "the rounded corner lets the pointer through");
				for I in 1..100 {
					let (P, F) = Parts(I as f32 / 100.0);
					let (Mx, My) = ((F.rect[0] + F.rect[2] / 2.0) as i32, (F.rect[1] + F.rect[3] / 2.0) as i32);
					assert!(Inside(&P, Mx, My), "{Dpi} {Side:?} s={}", F.s);
					assert!(!Inside(&P, Mx, F.rect[1] as i32 - 4), "{Dpi} {Side:?} s={}: above the glass is not ours", F.s);
					let B = hit::bounds(&P).unwrap();
					assert!(Rect::new(0, 0, W, H).covers(&B), "the region stays inside the window");
				}
			}
		}
	}

	#[test]
	fn a_growth_that_would_lie_under_the_next_island_does_not_happen() {

		let Reaches = |Width: i32, Dpi: f32, SizeFactor: f32| {
			let Work = Rect::new(0, 0, Width, 1080 - (48.0 * Dpi).round() as i32);
			let Unit = size::unit(Dpi, SizeFactor);
			let Isl = layout::islands(Work, Unit, Widths { left: 330.0, middle: 600.0, right: 280.0 });
			let PanelRect = panel::place(Isl.left, (startpage::PANEL_W, startpage::PANEL_MAX_H), Dpi, Side::Left, Work);
			let Grown = grown_rect(Isl.left, PanelRect);
			let Margin = layout::px(GAP, Dpi);
			(reaches_other_island(Grown, Isl.middle, Margin), reaches_other_island(Grown, Isl.right, Margin), Grown, Isl.middle)
		};
		let (Middle, _, Grown, Mid) = Reaches(1920, 1.25, 1.0);
		assert!(Middle && Grown.right > Mid.left, "{Grown:?} {Mid:?}");
		assert!(Reaches(1366, 1.0, 1.0).0 && Reaches(1600, 1.0, 1.0).0);
		let (Middle, Right, ..) = Reaches(2560, 1.0, 1.0);
		assert!(!Middle && !Right);
		let Any = Rect::new(0, 0, 100, 100);
		assert!(!reaches_other_island(Any, Rect::default(), 8));
		let Grown = Rect::new(10, 600, 650, 1380);
		assert!(!reaches_other_island(Grown, Rect::new(700, 1330, 1300, 1380), 8));
		assert!(reaches_other_island(Grown, Rect::new(655, 1330, 1300, 1380), 8));
		assert!(!reaches_other_island(Grown, Rect::new(655, 1330, 1300, 1380), 0));

	}

	#[test]
	fn start_narrowed_to_the_room_grows_on_the_narrower_screen_too() {

		let Work = Rect::new(0, 0, 3200, 1904);
		let (Dpi, Margin) = (2.0, layout::px(GAP, 2.0));
		let Isl = layout::islands(Work, size::unit(Dpi, 1.0), Widths { left: 200.0, middle: 510.0, right: 270.0 });
		let Grown = |W: f32| grown_rect(Isl.left, panel::place(Isl.left, (W, startpage::PANEL_MAX_H), Dpi, Side::Left, Work));
		let D = startpage::dims(85);
		assert!(reaches_other_island(Grown(D.w), Isl.middle, Margin), "as it was: {:?} {:?}", Grown(D.w), Isl.middle);
		let Room = (Isl.middle.left - Margin - Isl.left.left) as f32 / Dpi;
		let N = startpage::narrowed(D, Room);
		assert!(N.cell < D.cell && N.cols == D.cols);
		assert!(!reaches_other_island(Grown(N.w), Isl.middle, Margin), "{:?} {:?}", Grown(N.w), Isl.middle);

	}

	#[test]
	fn a_growth_runs_its_life_arming_running_home() {

		let mut R = Run::new(true);
		assert_eq!((R.phase, R.s_at(5_000), R.moving(5_000), R.is_opening()), (Phase::Arming, 0.0, false, false), "the island until the glass runs");
		assert_eq!(R.start(1_000), 220);
		assert_eq!(R.phase, Phase::Running);
		assert!(R.moving(1_100) && R.is_opening() && !R.is_closing());
		assert_eq!(R.settle(1_100), Arrival::Late { remaining_ms: 120 });
		assert_eq!(R.settle(1_220), Arrival::Opened);
		assert!(!R.moving(1_220) && R.phase == Phase::Running, "opened: nothing asks for another frame, the phase stays");
		assert_eq!(R.s_at(9_999), 1.0);
		assert_eq!(R.begin_close(2_000), Shrink::Shrinking { from: 1.0, remaining_ms: 160 });
		assert!(R.is_closing() && R.moving(2_100));
		assert_eq!(R.settle(2_100), Arrival::Late { remaining_ms: 60 });
		assert_eq!(R.phase, Phase::Running);
		assert_eq!(R.settle(2_160), Arrival::Home);
		assert_eq!((R.phase, R.s_at(2_160), R.moving(2_160)), (Phase::Closed, 0.0, false));
		assert_eq!(R.settle(2_500), Arrival::Idle, "nothing ends twice");
		assert_eq!(R.begin_close(2_500), Shrink::Nothing, "home already: the window may go at once");

	}

	#[test]
	fn pressed_again_during_a_closing_it_turns_round_from_where_it_is() {

		let (_, _, Spec) = setup(1.25, 1.0, Side::Left);
		let mut R = Run::new(true);
		R.start(0);
		R.settle(220);
		assert!(matches!(R.begin_close(1_000), Shrink::Shrinking { .. }));
		let AtTurn = R.s_at(1_080);
		assert!((AtTurn - 0.5).abs() < 1e-5);
		let Again = R.reopen(1_080, true);
		assert!(R.is_opening() && !R.is_closing());
		assert_eq!(R.s_at(1_080), AtTurn, "no jump at the turn");
		assert_eq!(Spec.at(R.s_at(1_080)), Spec.at(AtTurn));
		match Again {
			Again::TurnedBack { from: From, remaining_ms: RemainingMs } => {
				assert_eq!(From, AtTurn);
				assert_eq!(RemainingMs, 110, "the rest of the way up is the rest of 220 ms");
			}
			Other => panic!("{Other:?}"),
		}
		assert_eq!(R.reopen(1_081, true), Again::Same, "pressed while it opens: nothing turns");
		assert_eq!(R.settle(1_190), Arrival::Opened);
		let mut H = Run::new(true);
		H.start(0);
		H.begin_close(500);
		assert_eq!(H.settle(700), Arrival::Home);
		assert_eq!(H.reopen(710, true), Again::Restarted);
		assert_eq!((H.phase, H.s_at(710)), (Phase::Arming, 0.0));
		assert_eq!(Run::new(true).reopen(0, true), Again::Same);

	}

	#[test]
	fn a_panel_put_away_before_its_glass_came_has_nothing_to_shrink() {

		let mut R = Run::new(true);
		assert_eq!(R.begin_close(10), Shrink::Nothing);
		assert_eq!(R.phase, Phase::Arming);
		assert_eq!(R.settle(10), Arrival::Idle);

	}

	#[test]
	fn with_animations_off_it_is_there_in_one_frame_and_the_island_gets_its_glass_back_before_the_window_goes() {

		let mut R = Run::new(false);
		assert_eq!(R.start(100), 0);
		assert_eq!((R.s_at(100), R.moving(100)), (1.0, false));
		assert_eq!(R.settle(100), Arrival::Opened);
		assert_eq!(R.begin_close(300), Shrink::Shrinking { from: 1.0, remaining_ms: 0 });
		assert_eq!((R.s_at(300), R.moving(300)), (0.0, false));
		assert_eq!(R.phase, Phase::Running, "home is for the deadline to say");
		assert_eq!(R.settle(325), Arrival::Home);
		assert_eq!(R.phase, Phase::Closed);

	}

	#[test]
	fn the_wash_comes_in_with_the_growth_and_is_gone_when_the_island_is_home() {

		let (_, _, Spec) = setup(1.0, 1.0, Side::Left);
		let mut R = Run::new(true);
		let U = |s: f32| Spec.at(s).u;
		assert_eq!(R.wash_alpha(U(0.0), false), 0.0, "arming: the panel's fill is not drawn behind the island");
		assert_eq!(R.wash_alpha(U(0.0), true), 0.0, "not even the plain fill of a glass that has not come yet");
		R.start(0);
		assert_eq!(R.wash_alpha(U(0.0), false), 0.0, "the first frame of the motion is the island's glass");
		let mut Last = 0.0;
		for I in 0..=100 {
			let a = R.wash_alpha(U(I as f32 / 100.0), false);
			assert!(a >= Last && (0.0..=1.0).contains(&a), "i={I} a={a}");
			Last = a;
		}
		assert_eq!(Last, 1.0, "the panel as it always was");
		assert_eq!(R.wash_alpha(U(0.3), true), 1.0, "a glass that never came: the plain fill is all there is");
		R.begin_close(0);
		R.settle(160);
		assert_eq!(R.phase, Phase::Closed);
		assert_eq!(R.wash_alpha(U(0.0), false), 0.0, "home: the island's glass is back, the wash is gone");
		assert_eq!(R.wash_alpha(U(0.0), true), 1.0, "without glass the fill stays until the window goes, the island may not have drawn its own yet");

	}

	#[test]
	fn the_wash_is_thin_over_a_running_glass_and_whole_and_plain_only_where_there_is_none() {

		let (_, _, Spec) = setup(1.0, 1.0, Side::Left);
		let mut R = Run::new(true);
		assert_eq!(R.wash(Spec.at(0.0).u, false), Wash { alpha: 0.0, plain: true });
		R.start(1_000);
		for I in 0..=100 {
			let W = R.wash(Spec.at(I as f32 / 100.0).u, true);
			assert!(!W.plain, "i={I}: the engine runs, so the dense fill must never be painted");
			assert!(W.alpha <= 1.0 && W.alpha >= 0.0);
		}
		assert_eq!(R.wash(Spec.at(0.0).u, true), Wash { alpha: 0.0, plain: false }, "the first frame is the island's glass, nothing over it");
		let Early = R.wash(Spec.at(0.03).u, true);
		assert!(Early.alpha < 0.3 && !Early.plain, "a few ms in, the wash is still faint: {Early:?}");
		assert_eq!(R.wash(Spec.at(0.3).u, false), Wash { alpha: 1.0, plain: true });
		R.begin_close(1_000);
		R.settle(1_160);
		assert_eq!(R.wash(Spec.at(0.0).u, true), Wash { alpha: 0.0, plain: false });

	}

	#[test]
	fn a_slow_engine_never_gets_the_island_put_away_from_under_it() {

		for Waited in [0, 8, 90, 91, 200, 500, ARM_ENGINE_MAX_MS - 1] {
			assert!(!arm_done(Engine::Starting, Waited), "{Waited} ms and the engine is still starting");
		}
		assert!(arm_done(Engine::Starting, ARM_ENGINE_MAX_MS));
		assert_eq!(ARM_ENGINE_MAX_MS, 1000);

	}

	#[test]
	fn a_growing_start_panel_gives_up_its_own_bottom_row_and_the_content_keeps_its_height() {

		assert_eq!(OWN_ROW_H, 65.0);
		assert_eq!(height_without_own_row(720.0), 655.0);
		assert_eq!(height_with_own_row(655.0), 720.0, "the layout sees the height the panel had");
		for H in [720.0, 540.0, 300.0, 400.5] {
			assert_eq!(height_with_own_row(height_without_own_row(H)), H);
		}
		assert_eq!(height_without_own_row(1.0), 1.0);
		assert_eq!(height_without_own_row(40.0), 1.0);
		let (Island, PanelRect, Spec) = setup(1.0, 1.0, Side::Left);
		let Work = Rect::new(0, 0, 2560, 1392);
		let Shorter = panel::place(Island, (startpage::PANEL_W, height_without_own_row(startpage::PANEL_MAX_H)), 1.0, Side::Left, Work);
		assert_eq!(Shorter.bottom, PanelRect.bottom, "still 8 px above the island");
		let Grown = grown_rect(Island, Shorter);
		assert_eq!(Grown.height(), Spec.grown.height() - 65);
		assert_eq!(Grown.bottom, Island.bottom);

	}

	#[test]
	fn the_start_panel_numbers_at_100_percent_on_the_users_screen() {

		let (Island, PanelRect, Spec) = setup(1.0, 1.0, Side::Left);
		assert_eq!(Island, Rect::new(12, 1340, 342, 1388));
		assert_eq!(PanelRect, Rect::new(12, 612, 654, 1332));
		assert_eq!(Spec.grown, Rect::new(12, 612, 654, 1388));
		assert_eq!(Spec.at(1.0).rect, [12.0, 612.0, 642.0, 776.0]);
		assert_eq!(Spec.in_window(&Spec.at(0.0)), [0.0, 728.0, 330.0, 48.0]);

	}
}

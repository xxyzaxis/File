use super::hover::Slot;
use super::magnify::Frame;
use super::layout::{ICON_REST, MIDDLE_HEIGHT, MIDDLE_RESERVE, Rect, SIDE_HEIGHT, margin_bottom, px};

pub const THIN_HEIGHT: f32 = SIDE_HEIGHT;
pub const THIN_ICON: f32 = 26.0;
pub fn thin_reserved_height() -> f32 { THIN_HEIGHT + 2.0 * margin_bottom() }
pub const NEAR_ABOVE: f32 = MIDDLE_HEIGHT - THIN_HEIGHT + super::layout::HEADROOM;
pub const NEAR_SIDE: f32 = MIDDLE_RESERVE;
pub const LEAVE_MS: u64 = 0;
pub const SEEN_MS: u64 = 0;
pub const DOCK_BELOW: f32 = 12.0;
pub const DOCK_ABOVE: i32 = 2;

pub fn reserved_thickness(Unit: f32, Thin: bool) -> i32 {
	if Thin { px(thin_reserved_height(), Unit) } else { super::layout::reserved_thickness(Unit) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Squeeze {
	pub grow: f32,
	pub glass_h: f32,
	pub icon: f32,
}

fn lerp(a: f32, B: f32, T: f32) -> f32 {
	a + (B - a) * T
}

impl Squeeze {
	pub const FULL: Squeeze = Squeeze { grow: 1.0, glass_h: MIDDLE_HEIGHT, icon: 1.0 };

	pub fn at(Grow: f32) -> Squeeze {

		let G = Grow.clamp(0.0, 1.0);
		if G >= 1.0 {
			return Squeeze::FULL;
		}
		Squeeze { grow: G, glass_h: lerp(THIN_HEIGHT, MIDDLE_HEIGHT, G), icon: lerp(THIN_ICON / ICON_REST, 1.0, G) }

	}

	pub fn removed_width(&self, Slots: &[Slot], Spans: &[(f32, f32)]) -> f32 {
		Slots.iter().zip(Spans).filter(|(Slot, _)| **Slot == Slot::Icon).map(|(_, &(_, w))| w * (1.0 - self.icon)).sum()
	}

	pub fn compact_frame(&self, frame: &Frame, Slots: &[Slot]) -> Frame {

		if self.is_full() {
			return frame.clone();
		}
		let Removed = self.removed_width(Slots, &frame.spans);
		let mut Shift = Removed / 2.0;
		let Spans = frame.spans.iter().zip(Slots).map(|(&(X, w), Slot)| {
			let NextW = if *Slot == Slot::Icon { w * self.icon } else { w };
			let NextX = X + Shift;
			Shift -= w - NextW;
			(NextX, NextW)
		}).collect();
		Frame { spans: Spans, left: frame.left + Removed / 2.0, width: frame.width - Removed }

	}

	pub fn rest_pointer_x(&self, X: f32, Width: f32, Slots: &[Slot], Rest: &[(f32, f32)]) -> f32 {

		if self.is_full() {
			return X;
		}
		let Compact = Width - self.removed_width(Slots, Rest);
		if Compact > 0.0 { Width / 2.0 + (X - Width / 2.0) * Width / Compact } else { X }

	}

	pub fn is_full(&self) -> bool {
		self.grow >= 1.0
	}

	pub fn bell(&self, Presence: f32) -> f32 {
		Presence * self.grow
	}
}

pub fn glass_height_px(Sq: &Squeeze, Unit: f32, FullPx: f32) -> f32 {

	if Sq.is_full() {
		return FullPx;
	}
	lerp(px(THIN_HEIGHT, Unit) as f32, FullPx, Sq.grow)

}

pub fn thin_glass(Full: Rect, Unit: f32) -> Rect {
	Rect { top: Full.bottom - px(THIN_HEIGHT, Unit), ..Full }
}

pub fn popup_glass(Full: Rect, StaysLow: bool, Sq: &Squeeze, Unit: f32) -> Rect {

	if !StaysLow {
		return Full;
	}
	Rect { top: Full.bottom - glass_height_px(Sq, Unit, Full.height() as f32).round() as i32, ..Full }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zone {
	pub near: Rect,
	pub enter: Rect,
	pub left: Rect,
	pub right: Rect,
	pub slack: i32,
}

impl Zone {
	pub fn set_entry_width(&mut self, Full: Rect, Width: i32) {

		let Width = Width.clamp(0, Full.width().max(0));
		let Left = Full.left + (Full.width() - Width) / 2;
		self.enter.left = Left;
		self.enter.right = Left + Width;

	}

	pub fn contains(&self, X: i32, Y: i32) -> bool {
		self.near.contains(X, Y) && !self.left.contains(X, Y) && !self.right.contains(X, Y)
	}

	pub fn enters(&self, X: i32, Y: i32) -> bool {
		self.enter.contains(X, Y) && !self.left.contains(X, Y) && !self.right.contains(X, Y)
	}

	pub fn holds(&self, X: i32, Y: i32, Near: bool) -> bool {
		if Near { self.contains(X, Y) } else { self.enters(X, Y) }
	}
}

pub fn zone(Full: Rect, Left: Rect, Right: Rect, Monitor: Rect, Unit: f32) -> Zone {

	let Thin = thin_glass(Full, Unit);
	let Side = px(NEAR_SIDE, Unit);
	let Near = Rect {
		left: (Thin.left - Side).max(Monitor.left),
		right: (Thin.right + Side).min(Monitor.right),
		top: (Thin.top - px(NEAR_ABOVE, Unit)).max(Monitor.top),
		bottom: Monitor.bottom,
	};
	let Enter = Rect { bottom: Monitor.bottom, ..Thin };
	Zone { near: Near, enter: Enter, left: Left, right: Right, slack: px(INTENT_SLACK, Unit) }

}

pub const INTENT_SLACK: f32 = 5.0;
pub const INTENT_MS: u64 = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Intent {
	rest: Option<(i32, i32, u64)>,
}

impl Intent {
	pub fn inside(&mut self, Now: u64, X: i32, Y: i32, Slack: i32) -> bool {
		match self.rest {
			Some((Rx, Ry, Since)) if (X - Rx).abs() <= Slack && (Y - Ry).abs() <= Slack => Now.saturating_sub(Since) >= INTENT_MS,
			_ => {
				self.rest = Some((X, Y, Now));
				false
			}
		}
	}

	pub fn outside(&mut self) {
		self.rest = None;
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Inputs {
	pub enabled: bool,
	pub keep_thin_on_hover: bool,
	pub maximized: bool,
	pub zoomed: bool,
	pub near: bool,
	pub open: bool,
	pub thin_when_idle: bool,
	pub idle: bool,
}

impl Inputs {
	pub fn stands(&self) -> bool {
		self.maximized || (self.thin_when_idle && self.idle)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
	pub thin: bool,
	pub wake_at: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Follower {
	thin: bool,
	away_since: Option<u64>,
	seen_since: Option<u64>,
}

impl Follower {
	pub fn new() -> Follower {
		Follower::default()
	}

	pub fn thin(&self) -> bool {
		self.thin
	}

	pub fn step(&mut self, Now: u64, I: Inputs) -> Verdict {

		if !I.enabled || !I.stands() {
			self.thin = false;
			self.away_since = None;
			self.seen_since = None;
			return Verdict { thin: false, wake_at: None };
		}
		let Seen = *self.seen_since.get_or_insert(Now);
		if (I.near && !I.keep_thin_on_hover) || I.open {
			self.thin = false;
			self.away_since = None;
			return Verdict { thin: false, wake_at: None };
		}
		if self.thin {
			return Verdict { thin: true, wake_at: None };
		}
		let Since = *self.away_since.get_or_insert(Now);
		let Due = (Since + LEAVE_MS).max(Seen + SEEN_MS);
		if Now >= Due {
			self.thin = true;
			self.away_since = None;
			Verdict { thin: true, wake_at: None }
		} else {
			Verdict { thin: false, wake_at: Some(Due) }
		}

	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BandRule {
	applied: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Band {
	pub thin: bool,
	pub changed: bool,
}

impl BandRule {
	pub fn new() -> BandRule {
		BandRule::default()
	}

	pub fn thin(&self) -> bool {
		self.applied
	}

	pub fn step(&mut self, Enabled: bool) -> Band {

		let Changed = Enabled != self.applied;
		self.applied = Enabled;
		Band { thin: Enabled, changed: Changed }

	}

	pub fn reset(&mut self) -> bool {
		std::mem::take(&mut self.applied)
	}
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Model {
	pub inputs: Inputs,
	follower: Follower,
	band: BandRule,
	intent: Intent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
	pub thin: bool,
	pub band: Band,
	pub wake_at: Option<u64>,
}

impl Model {
	pub fn new() -> Model {
		Model::default()
	}

	pub fn look(&mut self, Now: u64) -> Look {

		let I = self.inputs;
		let Verdict = self.follower.step(Now, I);
		let Band = self.band.step(I.enabled);
		Look { thin: Verdict.thin, band: Band, wake_at: Verdict.wake_at }

	}

	pub fn band_thin(&self) -> bool {
		self.band.thin()
	}

	pub fn needs_polling(&self) -> bool {
		self.inputs.enabled && self.inputs.stands() && !self.inputs.keep_thin_on_hover
	}

	pub fn observe(&mut self, Inside: Option<bool>, Button: bool, Open: bool) -> bool {

		let Near = match Inside {
			_ if self.inputs.keep_thin_on_hover => false,
			_ if !self.inputs.stands() => false,
			Some(Inside) => Inside || (Button && self.inputs.near),
			None => self.inputs.near,
		};
		let Changed = Near != self.inputs.near || Open != self.inputs.open;
		self.inputs.near = Near;
		self.inputs.open = Open;
		Changed

	}

	pub fn observe_pointer(&mut self, Now: u64, At: Option<(i32, i32)>, Inside: Option<bool>, Button: bool, Open: bool, Slack: i32) -> (bool, bool) {

		if self.inputs.keep_thin_on_hover {
			self.intent.outside();
			return (self.observe(Some(false), Button, Open), false);
		}
		let mut Waiting = false;
		let Inside = match (Inside, At) {
			(Some(true), Some((X, Y))) if self.inputs.stands() && !self.inputs.near => {
				if Button || self.intent.inside(Now, X, Y, Slack) {
					Some(true)
				} else {
					Waiting = true;
					Some(false)
				}
			}
			(Other, _) => {
				self.intent.outside();
				Other
			}
		};
		(self.observe(Inside, Button, Open), Waiting)

	}

	pub fn switch_off(&mut self) -> bool {

		self.inputs = Inputs { enabled: false, ..Inputs::default() };
		self.follower = Follower::new();
		self.band.reset()

	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WinFacts {
	pub visible: bool,
	pub minimized: bool,
	pub cloaked: bool,
	pub zoomed: bool,
	pub docked: bool,
	pub has_owner: bool,
	pub ex_style: u32,
	pub own: bool,
	pub shell: bool,
	pub on_dock_monitor: bool,
	pub see_through: bool,
}

pub fn counts_as_maximized(F: &WinFacts) -> bool {
	(F.zoomed || F.docked) && counts_as_open(F)
}

pub fn counts_as_open(F: &WinFacts) -> bool {
	F.visible && !F.minimized && !F.cloaked && !F.see_through && !F.own && !F.shell && F.on_dock_monitor && crate::tasklist::style_is_task(F.has_owner, F.ex_style)
}

pub fn docked_under(Window: Rect, WorkBottom: i32, Glass: Rect, Below: i32) -> bool {
	Window.bottom >= WorkBottom - DOCK_ABOVE && Window.bottom <= WorkBottom + Below.max(0) && Window.top < WorkBottom && Window.left < Glass.right && Window.right > Glass.left
}

pub fn dock_below_px(Scale: f32) -> i32 {
	px(DOCK_BELOW, Scale)
}

pub fn any_maximized(Windows: impl IntoIterator<Item = WinFacts>) -> bool {
	Windows.into_iter().any(|F| counts_as_maximized(&F))
}

#[cfg(test)]
mod tests {
	use super::*;
	use super::super::layout::{self, Widths};

	fn on(Maximized: bool, Near: bool, Open: bool) -> Inputs {
		Inputs { enabled: true, maximized: Maximized, near: Near, open: Open, ..Inputs::default() }
	}

	const W: Widths = Widths { left: 330.0, middle: 600.0, right: 280.0 };

	#[test]
	fn without_the_setting_or_a_maximised_window_the_dock_is_the_dock_of_today() {

		let mut F = Follower::new();
		for (Now, I) in [
			(0, Inputs { enabled: false, maximized: true, near: false, open: false, ..Inputs::default() }),
			(10_000, Inputs { enabled: false, maximized: true, near: false, open: false, ..Inputs::default() }),
			(20_000, on(false, false, false)),
			(30_000, on(false, true, true)),
		] {
			assert_eq!(F.step(Now, I), Verdict { thin: false, wake_at: None }, "{I:?}");
		}

	}

	#[test]
	fn a_maximised_window_with_the_pointer_far_makes_the_dock_thin_after_the_wait() {

		let mut F = Follower::new();
		assert_eq!(SEEN_MS, 0);
		assert_eq!(F.step(1_000, on(true, false, false)), Verdict { thin: true, wake_at: None });
		assert_eq!(F.step(60_000, on(true, false, false)), Verdict { thin: true, wake_at: None });

	}

	#[test]
	fn with_the_idle_switch_an_empty_desktop_makes_the_dock_thin_and_a_window_that_opens_gives_it_back() {

		let Idle = |ThinWhenIdle: bool, Idle: bool, Near: bool, Open: bool| Inputs { thin_when_idle: ThinWhenIdle, idle: Idle, ..on(false, Near, Open) };
		let mut F = Follower::new();
		assert_eq!(F.step(0, Idle(true, true, false, false)), Verdict { thin: true, wake_at: None }, "empty desktop: thin");
		assert_eq!(F.step(1_000, Idle(true, false, false, false)), Verdict { thin: false, wake_at: None }, "a window opened: full");
		assert_eq!(F.step(2_000, Idle(true, true, false, false)).thin, true, "closed again: thin");
		assert_eq!(F.step(3_000, Idle(true, true, true, false)).thin, false, "the pointer near: grown");
		assert_eq!(F.step(3_500, Idle(true, true, false, false)).thin, true, "and thin the moment it left");
		assert_eq!(F.step(4_000, Idle(true, true, false, true)).thin, false, "a panel open: grown");
		let mut F = Follower::new();
		assert_eq!(F.step(0, Idle(false, true, false, false)).thin, false);
		assert_eq!(F.step(0, Inputs { enabled: false, ..Idle(true, true, false, false) }).thin, false);
		assert_eq!(F.step(1_000, Inputs { maximized: true, ..Idle(true, false, false, false) }).thin, true);

	}

	#[test]
	fn an_idle_thin_dock_is_polled_and_grows_under_a_resting_pointer() {

		let mut M = Model::new();
		M.inputs.enabled = true;
		M.inputs.idle = true;
		assert!(!M.needs_polling(), "the fact alone, without the switch, is nothing");
		M.observe(Some(true), false, false);
		assert!(!M.inputs.near, "the pointer on it is not near either");
		M.inputs.thin_when_idle = true;
		assert!(M.needs_polling());
		assert!(M.look(0).thin);
		assert_eq!(M.observe_pointer(1_000, Some((100, 500)), Some(true), false, false, 5), (false, true));
		assert_eq!(M.observe_pointer(1_060, Some((100, 500)), Some(true), false, false, 5), (true, false));
		assert!(M.inputs.near);
		assert!(!M.look(1_060).thin);

	}

	#[test]
	fn a_pointer_that_only_crosses_the_thin_dock_does_not_grow_it_and_one_that_rests_or_presses_does() {

		let Thin = || {
			let mut M = Model::new();
			M.inputs.enabled = true;
			M.inputs.maximized = true;
			M
		};
		let mut M = Thin();
		for K in 0..8u64 {
			assert_eq!(M.observe_pointer(K * 16, Some((100 + 12 * K as i32, 500)), Some(true), false, false, 5), (false, true), "look {K}");
		}
		assert!(!M.inputs.near);
		for K in 0..20u64 {
			M.observe_pointer(200 + K * 16, Some((100 + 2 * K as i32, 500)), Some(true), false, false, 5);
		}
		assert!(!M.inputs.near);
		assert_eq!(M.observe_pointer(900, Some((300, 100)), Some(false), false, false, 5), (false, false));
		assert_eq!(M.observe_pointer(1_000, Some((100, 500)), Some(true), false, false, 5), (false, true));
		assert_eq!(M.observe_pointer(1_016, Some((102, 501)), Some(true), false, false, 5), (false, true));
		assert_eq!(M.observe_pointer(1_032, Some((103, 500)), Some(true), false, false, 5), (false, true));
		assert_eq!(M.observe_pointer(1_050, Some((103, 500)), Some(true), false, false, 5), (true, false), "at rest for 50 ms: near");
		assert!(M.inputs.near);
		assert_eq!(M.observe_pointer(1_066, Some((400, 440)), Some(true), false, false, 5), (false, false));
		assert!(M.inputs.near);
		assert_eq!(M.observe_pointer(1_100, Some((400, 100)), Some(false), false, false, 5), (true, false));
		assert_eq!(M.observe_pointer(1_116, Some((103, 500)), Some(true), false, false, 5), (false, true));
		let mut P = Thin();
		assert_eq!(P.observe_pointer(0, Some((100, 500)), Some(true), true, false, 5), (true, false));
		assert!(P.inputs.near);
		let mut Off = Model::new();
		Off.inputs.enabled = true;
		assert_eq!(Off.observe_pointer(0, Some((100, 500)), Some(true), false, false, 5), (false, false));

	}

	#[test]
	fn the_pointer_near_or_something_open_grows_it_at_once() {

		let mut F = Follower::new();
		F.step(0, on(true, false, false));
		F.step(500, on(true, false, false));
		assert!(F.thin());
		assert!(!F.step(600, on(true, true, false)).thin, "the pointer came near");
		assert!(!F.step(700, on(true, false, true)).thin, "a panel is open and the pointer is away");
		assert!(!F.step(800, on(true, false, true)).thin);

	}

	#[test]
	fn it_goes_thin_again_only_400_ms_after_the_pointer_left_and_the_last_thing_closed() {

		let mut F = Follower::new();
		F.step(0, on(true, true, false));
		assert_eq!(F.step(1_000, on(true, false, false)), Verdict { thin: true, wake_at: None });
		F.step(2_000, on(true, true, false));
		assert!(!F.step(3_000, on(true, false, true)).thin);
		assert!(!F.step(9_000, on(true, false, true)).thin, "open for a long time");
		assert_eq!(F.step(9_000, on(true, false, false)), Verdict { thin: true, wake_at: None });

	}

	#[test]
	fn a_pointer_that_comes_back_during_the_wait_starts_the_wait_again() {

		let mut F = Follower::new();
		F.step(0, on(true, true, false));
		assert!(F.step(1_000, on(true, false, false)).thin);
		assert!(!F.step(1_300, on(true, true, false)).thin, "back: grown again at once");
		assert_eq!(F.step(1_500, on(true, false, false)), Verdict { thin: true, wake_at: None });

	}

	#[test]
	fn the_window_restored_while_the_dock_is_thin_gives_the_full_dock_back_at_once() {

		let mut F = Follower::new();
		F.step(0, on(true, false, false));
		F.step(400, on(true, false, false));
		assert!(F.thin());
		assert_eq!(F.step(401, on(false, false, false)), Verdict { thin: false, wake_at: None });
		F.step(500, on(true, false, false));
		F.step(1_000, on(true, false, false));
		assert!(F.thin());
		assert!(!F.step(1_001, Inputs { enabled: false, ..on(true, false, false) }).thin);

	}

	#[test]
	fn a_story_of_a_session() {

		struct Fact {
			at: u64,
			maximized: bool,
			near: bool,
			open: bool,
		}
		let Story = [
			Fact { at: 0, maximized: false, near: false, open: false },
			Fact { at: 1_000, maximized: true, near: false, open: false },
			Fact { at: 5_000, maximized: true, near: true, open: false },
			Fact { at: 7_000, maximized: true, near: false, open: false },
			Fact { at: 9_000, maximized: true, near: false, open: true },
			Fact { at: 10_000, maximized: true, near: false, open: false },
			Fact { at: 15_000, maximized: false, near: false, open: false },
			Fact { at: 16_000, maximized: true, near: false, open: false },
			Fact { at: 16_200, maximized: false, near: false, open: false },
			Fact { at: 16_300, maximized: true, near: false, open: false },
			Fact { at: 16_500, maximized: false, near: false, open: false },
		];
		let mut M = Model::new();
		M.inputs.enabled = true;
		let mut Fact = &Story[0];
		let (mut Looks, mut BandChanges) = (Vec::new(), Vec::new());
		let mut LastThin = false;
		for Now in (0..30_000u64).step_by(50) {
			if let Some(Next) = Story.iter().find(|s| s.at == Now) {
				Fact = Next;
			}
			M.inputs = Inputs { enabled: true, maximized: Fact.maximized, near: Fact.near, open: Fact.open, ..Inputs::default() };
			let L = M.look(Now);
			if L.band.changed {
				BandChanges.push((Now, L.band.thin));
			}
			if L.thin != LastThin {
				Looks.push((Now, L.thin));
				LastThin = L.thin;
			}
			if Fact.near || Fact.open {
				assert!(!L.thin, "grown at {Now}");
			}
		}
		assert_eq!(Looks, [(1_000, true), (5_000, false), (7_000, true), (9_000, false), (10_000, true), (15_000, false), (16_000, true), (16_200, false), (16_300, true), (16_500, false)]);
		assert_eq!(BandChanges, [(0, true)]);

	}

	#[test]
	fn the_band_is_the_thin_one_while_the_setting_is_on_whatever_the_windows_do() {

		let mut M = Model::new();
		M.inputs = Inputs { enabled: false, maximized: true, near: false, open: false, ..Inputs::default() };
		assert_eq!(M.look(0).band, Band { thin: false, changed: false });
		M.inputs = on(false, false, false);
		assert_eq!(M.look(10).band, Band { thin: true, changed: true });
		assert!(M.band_thin());
		let mut Sets = 0;
		for (T, Maximized, Near, Open) in
			[(100, true, false, false), (300, false, false, false), (400, true, false, false), (500, true, true, false), (600, true, true, true), (700, false, false, true), (800, false, false, false), (60_000, true, false, false)]
		{
			M.inputs = on(Maximized, Near, Open);
			let L = M.look(T);
			Sets += usize::from(L.band.changed);
			assert!(L.band.thin, "at {T}");
		}
		assert_eq!(Sets, 0, "a maximised window arrives in the room it keeps: nothing is moved a second time");

	}

	#[test]
	fn the_dock_itself_still_follows_the_window_and_the_pointer() {

		let mut M = Model::new();
		M.inputs = on(false, false, false);
		assert!(!M.look(0).thin, "no window on the band: the full dock, over the thin band");
		M.inputs = on(true, false, false);
		assert!(M.look(100).thin, "a window was maximised: thin in that very look");
		let Thickness = reserved_thickness(1.0, M.band_thin());
		assert_eq!(Thickness, 56);
		let mut Grown = 0;
		for (T, Near) in [(1_000, false), (1_500, true), (2_000, false), (2_500, true), (3_000, false), (3_500, false), (4_000, true)] {
			M.inputs.near = Near;
			let L = M.look(T);
			Grown += usize::from(!L.thin);
			assert_eq!(L.band, Band { thin: true, changed: false }, "at {T}");
			assert_eq!(reserved_thickness(1.0, M.band_thin()), Thickness);
		}
		assert!(Grown >= 3, "the dock itself did follow the pointer");
		M.inputs = on(false, false, false);
		let L = M.look(5_000);
		assert!(!L.thin && !L.band.changed, "restored: the full dock again, and still no change of the band");

	}

	#[test]
	fn switching_the_setting_off_gives_the_full_band_back_at_once() {

		let mut B = BandRule::new();
		assert_eq!(B.step(true), Band { thin: true, changed: true });
		assert_eq!(B.step(true), Band { thin: true, changed: false });
		assert!(B.reset(), "it was thin, so the band must be set again");
		assert!(!B.thin());
		assert!(!B.reset(), "a second reset has nothing to give back");
		assert_eq!(B.step(true), Band { thin: true, changed: true });
		assert_eq!(B.step(false), Band { thin: false, changed: true });

	}

	#[test]
	fn the_bands_thickness_in_each_state() {

		assert_eq!(reserved_thickness(1.0, false), 80);
		assert_eq!(reserved_thickness(1.0, true), 56);
		assert_eq!(reserved_thickness(0.75, true), 42);
		for Unit in [0.85, 1.0, 1.2, 1.4, 1.25, 1.5 * 1.4, 2.0] {
			let (Full, Thin) = (reserved_thickness(Unit, false), reserved_thickness(Unit, true));
			assert!(Thin < Full, "unit {Unit}");
			let Gain = (Full - Thin) as f32;
			assert!((Gain - 24.0 * Unit).abs() <= 1.0, "unit {Unit}: {Gain}");
			assert_eq!(Thin, px(THIN_HEIGHT + 2.0 * margin_bottom(), Unit));
		}

	}

	struct Wiring {
		m: Model,
		now: u64,
		wake: Option<u64>,
		sets: Vec<(u64, bool)>,
		open: bool,
	}

	impl Wiring {
		fn new() -> Wiring {

			let mut M = Model::new();
			M.inputs.enabled = true;
			Wiring { m: M, now: 0, wake: None, sets: Vec::new(), open: false }

		}

		fn look(&mut self) {

			let L = self.m.look(self.now);
			self.wake = L.wake_at;
			if L.band.changed {
				self.sets.push((self.now, L.band.thin));
			}

		}

		fn run(&mut self, Ms: u64) {

			let End = self.now + Ms;
			while self.now < End {
				self.now += 20;
				if self.wake.is_some_and(|w| w <= self.now) {
					self.look();
				}
				if self.now.is_multiple_of(60) && self.m.needs_polling() && self.m.observe(Some(false), false, self.open) {
					self.look();
				}
			}

		}
	}

	#[test]
	fn the_last_window_going_while_a_menu_is_open_changes_no_band_and_stops_the_poller() {

		let mut w = Wiring::new();
		w.look();
		assert_eq!(w.sets, [(0, true)]);
		w.m.inputs.maximized = true;
		w.look();
		w.run(1_000);
		w.open = true;
		w.m.inputs.near = true;
		w.m.inputs.open = true;
		w.look();
		w.m.inputs.maximized = false;
		w.m.inputs.near = false;
		w.look();
		w.run(10_000);
		w.open = false;
		w.run(1_000);
		assert_eq!(w.sets, [(0, true)], "the band was set once, at the start");
		assert!(w.m.band_thin());
		assert!(!w.m.needs_polling(), "no window on the band: nothing left to look at");

	}

	#[test]
	fn the_poller_runs_while_a_window_stands_on_the_band_and_never_otherwise() {

		let mut M = Model::new();
		assert!(!M.needs_polling());
		M.inputs = on(false, false, false);
		M.look(0);
		assert!(M.band_thin());
		assert!(!M.needs_polling(), "the thin band alone is no reason to look at the cursor: it does not change with what is seen");
		M.inputs.maximized = true;
		assert!(M.needs_polling());
		M.inputs.maximized = false;
		assert!(!M.needs_polling());
		M.inputs = on(true, false, false);
		M.switch_off();
		assert!(!M.needs_polling());

	}

	#[test]
	fn keeping_the_dock_thin_on_hover_stops_polling() {

		let mut M = Model::new();
		M.inputs = on(true, false, false);
		assert!(M.needs_polling());
		M.inputs.keep_thin_on_hover = true;
		assert!(!M.needs_polling());
		M.inputs.maximized = false;
		M.inputs.thin_when_idle = true;
		M.inputs.idle = true;
		assert!(!M.needs_polling());
		M.inputs.keep_thin_on_hover = false;
		assert!(M.needs_polling());

	}

	#[test]
	fn switching_the_setting_off_while_thin_gives_everything_back_at_once() {

		let mut w = Wiring::new();
		w.m.inputs.maximized = true;
		w.look();
		w.run(1_000);
		assert!(w.m.band_thin());
		assert!(w.m.switch_off(), "the band was thin: it must be set again");
		assert_eq!(w.m.inputs, Inputs::default());
		let L = w.m.look(w.now);
		assert_eq!((L.thin, L.band.thin, L.band.changed, L.wake_at), (false, false, false, None));
		assert!(!w.m.switch_off(), "nothing more to give back");

	}

	#[test]
	fn a_zone_that_is_not_known_neither_brings_the_pointer_near_nor_sends_it_away() {

		let mut M = Model::new();
		M.inputs = on(true, true, false);
		assert!(!M.observe(None, false, false));
		assert!(M.inputs.near, "a pointer resting on the dock is still on it");
		M.inputs.near = false;
		assert!(!M.observe(None, false, false));
		assert!(!M.inputs.near);
		assert!(M.observe(Some(true), false, false));
		assert!(!M.observe(Some(false), true, false), "a press that began on the dock");
		assert!(M.observe(Some(false), false, false), "the button is let go and the pointer is away");
		M.inputs.maximized = false;
		M.inputs.near = true;
		assert!(M.observe(Some(true), false, false));
		assert!(!M.inputs.near);

	}

	#[test]
	fn the_work_area_follows_the_band_in_both_directions_at_every_size_and_scale_the_thin_band_included() {

		use fw_shellguard::tbmodel::MonitorGeom;
		use fw_shellguard::tbwork::{Verdict, monitor_less_band, plan_edge, plan_edge_held};
		let mut SeenThinner = false;
		for Scale in [1.0f32, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
			let (w, H) = ((2560.0 * Scale.max(1.0)) as i32, (1440.0 * Scale.max(1.0)) as i32);
			let Monitor = [0, 0, w, H];
			let Strip = (48.0 * Scale).round() as i32;
			let Bar = [0, H - Strip, w, H];
			for Factor in [0.75f32, 0.85, 1.0, 1.4, 1.5] {
				let Unit = super::super::size::unit(Scale, Factor);
				let (Full, Thin) = (reserved_thickness(Unit, false), reserved_thickness(Unit, true));
				for (From, To) in [(Full, Thin), (Thin, Full)] {
					let M = MonitorGeom { id: "A".into(), rect: Monitor, work: monitor_less_band(Monitor, From), primary: true };
					let Held = monitor_less_band(Monitor, From);
					let Plan = plan_edge_held(&[M], &[Bar], Some(To), &[Held]);
					assert_eq!(Plan.monitors[0].verdict, Verdict::Set, "scale {Scale}, size {Factor}: band {From} -> {To} px, strip {Strip} px");
					assert_eq!(Plan.monitors[0].target, monitor_less_band(Monitor, To));
					assert_eq!(Plan.monitors[0].user_work, [0, 0, w, H - Strip], "the user's own rectangle is the monitor less the strip, whatever band was held");
				}
				if Thin < Strip - 1 {
					let M = MonitorGeom { id: "A".into(), rect: Monitor, work: monitor_less_band(Monitor, Thin), primary: true };
					assert_eq!(plan_edge(&[M], &[Bar], Some(Full)).monitors[0].verdict, Verdict::Foreign, "scale {Scale}, size {Factor}");
					SeenThinner = true;
				}
			}
		}
		assert!(SeenThinner, "the smallest sizes have a thin band below the strip: the case the memory is for");

	}

	#[test]
	fn the_thin_glass_is_the_side_islands_glass_on_the_same_line() {
		for (Area, Unit) in [
			(Rect::new(0, 0, 1920, 1032), 1.0),
			(Rect::new(0, 0, 2560, 1440), 1.0),
			(Rect::new(0, 0, 2560, 1440), 1.25),
			(Rect::new(100, 50, 2980, 1630), 1.5),
			(Rect::new(0, 0, 1366, 720), 0.85),
			(Rect::new(0, 0, 3840, 2160), 1.4),
			(Rect::new(0, 0, 3840, 2160), 1.1 * 1.2),
		] {
			let I = layout::islands(Area, Unit, W);
			let Thin = thin_glass(I.middle, Unit);
			assert_eq!(Thin.bottom, I.left.bottom, "one line at unit {Unit}");
			assert_eq!(Thin.bottom, I.right.bottom);
			assert_eq!(Thin.top, I.left.top, "the same height as the left island at unit {Unit}");
			assert_eq!(Thin.top, I.right.top);
			assert_eq!(Thin.height(), I.left.height());
			assert_eq!((Thin.left, Thin.right), (I.middle.left, I.middle.right), "as wide as it was: nothing beside it moves");
			let Sq = Squeeze::at(0.0);
			assert_eq!(glass_height_px(&Sq, Unit, I.middle.height() as f32), I.left.height() as f32);
		}
	}

	#[test]
	fn a_popup_stands_above_the_glass_that_is_drawn_when_the_dock_stays_low() {
		for (Area, Unit) in [(Rect::new(0, 0, 1920, 1080), 1.0), (Rect::new(0, 0, 1920, 1080), 1.05), (Rect::new(0, 0, 2560, 1440), 1.25), (Rect::new(0, 0, 3840, 2160), 2.0)] {
			let Full = layout::islands(Area, Unit, W).middle;
			let Low = Squeeze::at(0.0);
			assert_eq!(popup_glass(Full, true, &Low, Unit), thin_glass(Full, Unit), "the low glass at unit {Unit}");
			assert_eq!(popup_glass(Full, false, &Low, Unit), Full, "unit {Unit}");
			assert_eq!(popup_glass(Full, true, &Squeeze::FULL, Unit), Full, "unit {Unit}");
		}
	}

	#[test]
	fn the_full_squeeze_is_exactly_the_dock_of_today() {

		let s = Squeeze::at(1.0);
		assert_eq!(s, Squeeze::FULL);
		assert_eq!((s.glass_h, s.icon), (MIDDLE_HEIGHT, 1.0));
		assert_eq!(glass_height_px(&s, 1.25, 90.0), 90.0);
		assert_eq!(Squeeze::at(7.0), Squeeze::FULL, "out of range is full");
		assert_eq!(Squeeze::at(-1.0), Squeeze::at(0.0));

	}

	#[test]
	fn the_numbers_between_thin_and_full_move_together_and_never_overshoot() {

		let mut Last = Squeeze::at(0.0);
		assert_eq!((Last.glass_h, Last.icon), (48.0, THIN_ICON / ICON_REST));
		for K in 1..=100 {
			let s = Squeeze::at(K as f32 / 100.0);
			assert!(s.glass_h >= Last.glass_h && s.icon >= Last.icon && s.glass_h <= MIDDLE_HEIGHT && s.icon <= 1.0, "{s:?}");
			Last = s;
		}
		let H = Squeeze::at(0.5);
		assert!((H.glass_h - 60.0).abs() < 1e-4 && (H.icon - (1.0 + THIN_ICON / ICON_REST) / 2.0).abs() < 1e-4);

	}

	#[test]
	fn the_icon_and_its_mark_fit_the_thin_glass() {

		const { assert!(12.0f32 - 7.0f32 - 4.0f32 >= 0.0) };
		const { assert!(12.0f32 + THIN_ICON < THIN_HEIGHT) };
		const { assert!(THIN_HEIGHT - (12.0f32 + THIN_ICON) >= 4.0) };
		const { assert!(12.0f32 - (THIN_HEIGHT - (12.0f32 + THIN_ICON)) <= 2.0) };
		for Unit in [0.85, 1.0, 1.2, 1.4, 1.5 * 1.4] {
			let Glass = px(THIN_HEIGHT, Unit);
			let Top = px(12.0f32, Unit) + px(THIN_ICON, Unit);
			assert!(Top < Glass, "unit {Unit}: the icon's top is {Top}, the glass {Glass}");
			assert!(px(12.0f32, Unit) - px(7.0f32, Unit) - px(4.0f32, Unit) >= -1, "unit {Unit}: the mark is inside the glass");
		}

	}

	#[test]
	fn the_bell_is_nothing_while_thin_and_whole_when_grown() {

		assert_eq!(Squeeze::at(0.0).bell(1.0), 0.0);
		assert_eq!(Squeeze::at(1.0).bell(1.0), 1.0);
		assert_eq!(Squeeze::at(1.0).bell(0.3), 0.3, "full: the presence as it is today");
		assert!((Squeeze::at(0.5).bell(1.0) - 0.5).abs() < 1e-6);

	}

	#[test]
	fn near_is_the_band_the_thin_glass_stands_in_and_24_units_above_it() {

		let Monitor = Rect::new(0, 0, 2560, 1440);
		let I = layout::islands(Monitor, 1.0, W);
		let Z = zone(I.middle, I.left, I.right, Monitor, 1.0);
		let Thin = thin_glass(I.middle, 1.0);
		assert_eq!((Thin.top, Thin.bottom), (1388, 1436));
		assert!(Z.contains(1280, 1380));
		assert!(Z.contains(1280, 1437) && Z.contains(1280, 1439));
		assert!(!Z.contains(1280, 1440), "the monitor ends");
		assert_eq!(NEAR_ABOVE, 36.0);
		assert!(Z.contains(1280, 1388 - 24) && Z.contains(1280, 1388 - 36));
		assert!(!Z.contains(1280, 1388 - 37), "37 units above the thin glass is beyond it");
		assert!(Z.contains(1280, I.middle.top - 12));
		assert!(Z.contains(Thin.left - 40, 1380) && Z.contains(Thin.right + 39, 1380));
		assert!(!Z.contains(Thin.left - 41, 1380));
		let Grown = Rect { left: Thin.left - 40, right: Thin.right + 40, top: I.middle.top, bottom: Thin.bottom };
		for (X, Y) in [(Grown.left, Grown.top), (Grown.right - 1, Grown.top), (Grown.left, Grown.bottom - 1), (Grown.right - 1, Grown.bottom - 1)] {
			assert!(Z.contains(X, Y), "({X},{Y})");
		}

	}

	#[test]
	fn the_thin_dock_grows_only_when_the_pointer_is_on_it_and_stays_grown_over_the_grown_dock() {

		let Monitor = Rect::new(0, 0, 2560, 1440);
		let I = layout::islands(Monitor, 1.0, W);
		let Z = zone(I.middle, I.left, I.right, Monitor, 1.0);
		let Thin = thin_glass(I.middle, 1.0);
		assert!(!Z.holds(1280, Thin.top - 1, false) && !Z.holds(1280, Thin.top - 30, false));
		assert!(!Z.holds(Thin.left - 10, 1400, false));
		assert!(Z.holds(1280, Thin.top, false) && Z.holds(1280, 1420, false) && Z.holds(1280, 1439, false));
		assert!(Z.holds(1280, Thin.top - 30, true) && Z.holds(Thin.left - 10, 1400, true));
		assert!(!Z.enters(I.left.left + 5, I.left.top + 24));

	}

	#[test]
	fn the_side_islands_are_not_the_dock() {

		let Monitor = Rect::new(0, 0, 1000, 700);
		let I = layout::islands(Monitor, 1.0, W);
		let Z = zone(I.middle, I.left, I.right, Monitor, 1.0);
		let Y = I.left.top + 24;
		assert!(!Z.contains(I.left.right - 1, Y) && !Z.contains(I.left.left + 5, Y));
		assert!(!Z.contains(I.right.left + 1, Y));
		assert!(Z.contains(I.middle.left + 20, Y));

	}

	#[test]
	fn the_zone_stays_on_the_monitor() {

		let Monitor = Rect::new(-1920, 0, 0, 1080);
		let I = layout::islands(Rect::new(-1920, 0, 0, 1032), 1.0, W);
		let Z = zone(I.middle, I.left, I.right, Monitor, 1.0);
		assert!(Monitor.covers(&Z.near), "{:?}", Z.near);

	}

	fn win() -> WinFacts {
		WinFacts { visible: true, zoomed: true, on_dock_monitor: true, ..Default::default() }
	}

	#[test]
	fn a_visible_maximised_window_on_the_docks_monitor_counts() {

		assert!(counts_as_maximized(&win()));
		assert!(any_maximized([WinFacts { zoomed: false, ..win() }, win()]));
		assert!(!any_maximized(std::iter::empty()));

	}

	#[test]
	fn windows_the_user_cannot_see_or_that_are_not_windows_of_a_taskbar_do_not_count() {

		for F in [
			WinFacts { zoomed: false, ..win() },
			WinFacts { visible: false, ..win() },
			WinFacts { minimized: true, ..win() },
			WinFacts { cloaked: true, ..win() },
			WinFacts { see_through: true, ..win() },
			WinFacts { on_dock_monitor: false, ..win() },
			WinFacts { own: true, ..win() },
			WinFacts { shell: true, ..win() },
			WinFacts { has_owner: true, ..win() },
			WinFacts { ex_style: windows::Win32::UI::WindowsAndMessaging::WS_EX_TOOLWINDOW.0, ..win() },
			WinFacts { ex_style: windows::Win32::UI::WindowsAndMessaging::WS_EX_NOACTIVATE.0, ..win() },
		] {
			assert!(!counts_as_maximized(&F), "{F:?}");
		}
		assert!(counts_as_maximized(&WinFacts { has_owner: true, ex_style: windows::Win32::UI::WindowsAndMessaging::WS_EX_APPWINDOW.0, ..win() }));

	}

	#[test]
	fn any_window_with_a_taskbar_button_that_the_user_sees_counts_as_open() {

		assert!(counts_as_open(&WinFacts { zoomed: false, ..win() }));
		assert!(counts_as_open(&win()));
		for F in [
			WinFacts { zoomed: false, visible: false, ..win() },
			WinFacts { zoomed: false, minimized: true, ..win() },
			WinFacts { zoomed: false, cloaked: true, ..win() },
			WinFacts { zoomed: false, see_through: true, ..win() },
			WinFacts { zoomed: false, on_dock_monitor: false, ..win() },
			WinFacts { zoomed: false, own: true, ..win() },
			WinFacts { zoomed: false, shell: true, ..win() },
			WinFacts { zoomed: false, ex_style: windows::Win32::UI::WindowsAndMessaging::WS_EX_TOOLWINDOW.0, ..win() },
		] {
			assert!(!counts_as_open(&F), "{F:?}");
		}

	}

	#[test]
	fn a_window_snapped_to_a_half_or_a_lower_quarter_is_docked_under_the_dock() {

		let (WorkBottom, Glass, Below) = (1398, Rect::new(819, 1362, 1740, 1436), dock_below_px(1.0));
		assert_eq!(Below, 12);
		assert!(docked_under(Rect::new(-7, 0, 1287, 1405), WorkBottom, Glass, Below));
		assert!(docked_under(Rect::new(1273, 0, 2567, 1405), WorkBottom, Glass, Below));
		assert!(docked_under(Rect::new(-7, 699, 1287, 1405), WorkBottom, Glass, Below));
		assert!(docked_under(Rect::new(0, 0, 1280, 1398), WorkBottom, Glass, Below));
		assert!(docked_under(Rect::new(0, 0, 1280, 1397), WorkBottom, Glass, Below));
		assert!(!docked_under(Rect::new(-7, 0, 1287, 706), WorkBottom, Glass, Below));
		assert!(!docked_under(Rect::new(-7, 0, 815, 1405), WorkBottom, Glass, Below));
		assert!(!docked_under(Rect::new(1745, 0, 2567, 1405), WorkBottom, Glass, Below));
		assert!(!docked_under(Rect::new(600, 300, 1800, 1300), WorkBottom, Glass, Below));
		assert!(!docked_under(Rect::new(600, 700, 1800, 1500), WorkBottom, Glass, Below));
		assert!(!docked_under(Rect::new(0, 0, 1280, 1398 + 14), WorkBottom, Glass, Below));
		assert!(docked_under(Rect::new(0, 0, 1280, 1398 + 14), WorkBottom, Glass, dock_below_px(2.0)));

	}

	#[test]
	fn a_docked_window_counts_like_a_maximised_one_and_by_the_same_rules() {

		let Docked = WinFacts { zoomed: false, docked: true, ..win() };
		assert!(counts_as_maximized(&Docked));
		assert!(!counts_as_maximized(&WinFacts { zoomed: false, docked: false, ..win() }), "a window that only floats there");
		for F in [
			WinFacts { visible: false, ..Docked },
			WinFacts { minimized: true, ..Docked },
			WinFacts { cloaked: true, ..Docked },
			WinFacts { own: true, ..Docked },
			WinFacts { shell: true, ..Docked },
			WinFacts { on_dock_monitor: false, ..Docked },
			WinFacts { has_owner: true, ..Docked },
		] {
			assert!(!counts_as_maximized(&F), "{F:?}");
		}

	}
}

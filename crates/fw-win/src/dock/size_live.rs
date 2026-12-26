use std::collections::VecDeque;
use std::time::{Duration, Instant};

pub const MIN: u16 = 500;
pub const MAX: u16 = 1500;
pub const STEP: u16 = 50;
pub const DEFAULT: u16 = 1000;
pub const POSITIONS: u8 = ((MAX - MIN) / STEP) as u8;

pub fn factor(Permille: u16) -> f32 {
	f32::from(Permille) / 1000.0
}

pub fn from_number(V: f64) -> u16 {

	if V.is_nan() {
		return DEFAULT;
	}
	(V * 1000.0).round().clamp(f64::from(MIN), f64::from(MAX)) as u16

}

pub fn clamp(Permille: u16) -> u16 {
	Permille.clamp(MIN, MAX)
}

pub fn from_legacy_name(Name: &str) -> Option<u16> {
	match Name.trim().to_ascii_lowercase().as_str() {
		"small" => Some(850),
		"medium" => Some(DEFAULT),
		"large" => Some(1200),
		"xlarge" => Some(1400),
		_ => None,
	}
}

pub fn legacy_name(Permille: u16) -> Option<&'static str> {
	match Permille {
		850 => Some("small"),
		DEFAULT => Some("medium"),
		1200 => Some("large"),
		1400 => Some("xlarge"),
		_ => None,
	}
}

pub fn position_of(Permille: u16) -> u8 {
	((clamp(Permille) - MIN + STEP / 2) / STEP) as u8
}

pub fn at_position(Position: u8) -> u16 {
	MIN + STEP * u16::from(Position.min(POSITIONS))
}

pub fn percent_text(Permille: u16, Turkish: bool) -> String {

	let Percent = (u32::from(Permille) + 5) / 10;
	if Turkish { format!("%{Percent}") } else { format!("{Percent}%") }

}

pub fn fit_to_width(Permille: u16, WorkWidthLogical: f32) -> u16 {

	use crate::dock::{layout, tray_strip};
	let Permille = clamp(Permille);
	if !WorkWidthLogical.is_finite() || WorkWidthLogical <= 0.0 {
		return Permille;
	}
	let Right = 280.0f32 + tray_strip::strip_limit(WorkWidthLogical) + 2.0 * tray_strip::SEP_GAP + tray_strip::SEP_W;
	let Needed = 388.0f32 + Right + 2.0 * layout::MARGIN_SIDE + layout::MIN_GAP;
	let Room = (f64::from(WorkWidthLogical) / f64::from(Needed) * 1000.0 - 1.0).floor();
	Permille.min(Room.clamp(f64::from(MIN), f64::from(MAX)) as u16)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Msg {
	pub stamp: u64,
	pub permille: u16,
	pub released: bool,
}

pub fn message(M: Msg) -> String {
	format!("size {} {} {}", M.stamp, M.permille, u8::from(M.released))
}

pub fn parse_message(Line: &str) -> Option<Msg> {

	let mut It = Line.split_whitespace();
	if It.next()? != "size" {
		return None;
	}
	let Stamp = It.next()?.parse::<u64>().ok()?;
	let Permille = clamp(It.next()?.parse::<u16>().ok()?);
	let Released = match It.next()? {
		"0" => false,
		"1" => true,
		_ => return None,
	};
	It.next().is_none().then_some(Msg { stamp: Stamp, permille: Permille, released: Released })

}

#[derive(Default)]
pub struct Outbox {
	queue: VecDeque<Msg>,
}

impl Outbox {
	pub const fn new() -> Outbox {
		Outbox { queue: VecDeque::new() }
	}

	pub fn push(&mut self, M: Msg) {

		if self.queue.back().is_some_and(|Last| !Last.released) {
			self.queue.pop_back();
		}
		self.queue.push_back(M);

	}

	pub fn pop(&mut self) -> Option<Msg> {
		self.queue.pop_front()
	}

	pub fn len(&self) -> usize {
		self.queue.len()
	}

	pub fn is_empty(&self) -> bool {
		self.queue.is_empty()
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Redo {
	pub environment: bool,
	pub windows: bool,
	pub close_panels: bool,
	pub tray_strip: bool,
	pub reserved_band: bool,
	pub icons: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
	Environment,
	ClosePanels,
	TrayStrip,
	Windows,
	ReservedBand,
	Icons,
}

impl Redo {
	pub fn steps(self) -> Vec<Step> {
		[
			(self.environment, Step::Environment),
			(self.close_panels, Step::ClosePanels),
			(self.tray_strip, Step::TrayStrip),
			(self.windows, Step::Windows),
			(self.reserved_band, Step::ReservedBand),
			(self.icons, Step::Icons),
		]
		.into_iter()
		.filter_map(|(On, Step)| On.then_some(Step))
		.collect()
	}
}

pub const WHILE_DRAGGING: Redo = Redo { environment: true, windows: true, close_panels: true, tray_strip: true, reserved_band: false, icons: false };

pub const AT_REST: Redo = Redo { environment: false, windows: false, close_panels: false, tray_strip: false, reserved_band: true, icons: true };

pub const FROM_FILE: Redo = Redo {
	environment: WHILE_DRAGGING.environment || AT_REST.environment,
	windows: WHILE_DRAGGING.windows || AT_REST.windows,
	close_panels: WHILE_DRAGGING.close_panels || AT_REST.close_panels,
	tray_strip: WHILE_DRAGGING.tray_strip || AT_REST.tray_strip,
	reserved_band: WHILE_DRAGGING.reserved_band || AT_REST.reserved_band,
	icons: WHILE_DRAGGING.icons || AT_REST.icons,
};

pub const FRAME: Duration = Duration::from_millis(16);
pub const IDLE: Duration = Duration::from_millis(600);
pub const HOLD: Duration = Duration::from_millis(1500);
pub const STAMP_SKEW: u64 = 5_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
	Layout(u16),
	Settle(u16),
}

impl Act {
	pub fn redo(self) -> Redo {
		match self {
			Act::Layout(_) => WHILE_DRAGGING,
			Act::Settle(_) => AT_REST,
		}
	}
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Out {
	pub acts: Vec<Act>,
	pub wake: Option<Duration>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum File {
	Keep { recheck: Option<Duration> },
	Take { settle: bool },
}

pub struct Live {
	stamp: u64,
	wanted: u16,
	laid_at: u16,
	dirty: bool,
	last_layout: Option<Instant>,
	idle_at: Option<Instant>,
	last_msg: Option<Instant>,
	armed: Option<Instant>,
	recheck_asked: bool,
}

impl Live {
	pub fn new(At: u16) -> Live {

		let At = clamp(At);
		Live { stamp: 0, wanted: At, laid_at: At, dirty: false, last_layout: None, idle_at: None, last_msg: None, armed: None, recheck_asked: false }

	}

	pub fn laid_at(&self) -> u16 {
		self.laid_at
	}

	pub fn message(&mut self, Now: Instant, M: Msg) -> Out {

		if M.stamp <= self.stamp && self.stamp - M.stamp <= STAMP_SKEW {
			return Out::default();
		}
		self.stamp = M.stamp;
		self.wanted = clamp(M.permille);
		self.last_msg = Some(Now);
		let mut Acts = Vec::new();
		if M.released {
			self.idle_at = None;
			self.lay_out(Now, &mut Acts);
			self.settle(&mut Acts);
			return Out { acts: Acts, wake: None };
		}
		self.idle_at = Some(Now + IDLE);
		if self.layout_due(Now) {
			self.lay_out(Now, &mut Acts);
		}
		Out { acts: Acts, wake: self.next_wake(Now) }

	}

	pub fn tick(&mut self, Now: Instant) -> Out {

		self.armed = None;
		let mut Acts = Vec::new();
		if self.layout_due(Now) {
			self.lay_out(Now, &mut Acts);
		}
		if self.idle_at.is_some_and(|I| Now >= I) && self.laid_at == self.wanted {
			self.idle_at = None;
			self.settle(&mut Acts);
		}
		Out { acts: Acts, wake: self.next_wake(Now) }

	}

	pub fn file(&mut self, Now: Instant, FromFile: u16) -> File {

		if let Some(Since) = self.last_msg.map(|T| Now.saturating_duration_since(T)).filter(|Since| *Since < HOLD) {
			let Recheck = (!self.recheck_asked).then(|| {
				self.recheck_asked = true;
				HOLD - Since + Duration::from_millis(50)
			});
			return File::Keep { recheck: Recheck };
		}
		let FromFile = clamp(FromFile);
		let Settle = self.laid_at == FromFile && self.dirty;
		self.wanted = FromFile;
		self.laid_at = FromFile;
		self.dirty = false;
		self.idle_at = None;
		File::Take { settle: Settle }

	}

	pub fn recheck_fired(&mut self) {
		self.recheck_asked = false;
	}

	pub fn dragging(&self) -> bool {
		self.dirty
	}

	fn layout_due(&self, Now: Instant) -> bool {
		self.laid_at != self.wanted && self.last_layout.is_none_or(|T| Now.saturating_duration_since(T) >= FRAME)
	}

	fn lay_out(&mut self, Now: Instant, Acts: &mut Vec<Act>) {
		if self.laid_at != self.wanted {
			Acts.push(Act::Layout(self.wanted));
			self.laid_at = self.wanted;
			self.dirty = true;
			self.last_layout = Some(Now);
		}
	}

	fn settle(&mut self, Acts: &mut Vec<Act>) {
		if self.dirty {
			Acts.push(Act::Settle(self.wanted));
			self.dirty = false;
		}
	}

	fn next_wake(&mut self, Now: Instant) -> Option<Duration> {

		let mut At: Option<Instant> = None;
		let mut Want = |T: Instant| At = Some(At.map_or(T, |a| a.min(T)));
		if self.laid_at != self.wanted {
			Want(self.last_layout.map_or(Now, |T| T + FRAME));
		}
		if let Some(I) = self.idle_at {
			Want(I);
		}
		let At = At?;
		if self.armed.is_some_and(|a| a > Now && a <= At) {
			return None;
		}
		self.armed = Some(At);
		Some(At.saturating_duration_since(Now).max(Duration::from_millis(1)))

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn msg(Stamp: u64, Permille: u16, Released: bool) -> Msg {
		Msg { stamp: Stamp, permille: Permille, released: Released }
	}

	#[test]
	fn the_range_the_step_and_the_default() {

		assert_eq!((MIN, MAX, STEP, DEFAULT, POSITIONS), (500, 1500, 50, 1000, 20));
		assert_eq!(at_position(0), 500);
		assert_eq!(at_position(POSITIONS), 1500);
		assert_eq!(at_position(10), DEFAULT, "the default is a step of the slider");
		assert_eq!(at_position(200), 1500);
		for P in 0..=POSITIONS {
			assert_eq!(position_of(at_position(P)), P);
		}
		assert_eq!(factor(1000), 1.0);
		assert_eq!(factor(850), 0.85);
		assert_eq!(factor(500), 0.5);
		assert_eq!(factor(1250), 1.25);

	}

	#[test]
	fn a_value_between_two_steps_shows_at_the_nearer_one_and_the_ends_cut() {

		assert_eq!(position_of(1000), 10);
		assert_eq!(position_of(1024), 10);
		assert_eq!(position_of(1025), 11);
		assert_eq!(position_of(1230), 15);
		assert_eq!(position_of(0), 0);
		assert_eq!(position_of(u16::MAX), POSITIONS);

	}

	#[test]
	fn numbers_load_as_numbers_and_what_is_outside_the_range_is_cut() {

		assert_eq!(from_number(1.0), 1000);
		assert_eq!(from_number(1.25), 1250);
		assert_eq!(from_number(1.23), 1230, "a number between two steps is kept as it is");
		assert_eq!(from_number(0.5), 500);
		assert_eq!(from_number(0.75), 750);
		assert_eq!(from_number(1.5), 1500);
		assert_eq!(from_number(0.4), 500);
		assert_eq!(from_number(0.0), 500, "zero is cut to the smallest size");
		assert_eq!(from_number(-0.0), 500);
		assert_eq!(from_number(-3.0), 500);
		assert_eq!(from_number(f64::NEG_INFINITY), 500);
		assert_eq!(from_number(1.51), 1500);
		assert_eq!(from_number(2.0), 1500);
		assert_eq!(from_number(1e300), 1500);
		assert_eq!(from_number(f64::INFINITY), 1500);
		assert_eq!(from_number(f64::NAN), DEFAULT, "NaN is nothing to cut: the default");

	}

	#[test]
	fn the_four_old_names_mean_what_they_always_meant() {

		assert_eq!(from_legacy_name("small"), Some(850));
		assert_eq!(from_legacy_name("medium"), Some(1000));
		assert_eq!(from_legacy_name("large"), Some(1200));
		assert_eq!(from_legacy_name("xlarge"), Some(1400));
		assert_eq!(from_legacy_name(" Large "), Some(1200));
		assert_eq!(from_legacy_name("gigantic"), None);
		assert_eq!(from_legacy_name(""), None);
		for (Name, F) in [("small", 0.85f32), ("medium", 1.0), ("large", 1.2), ("xlarge", 1.4)] {
			assert_eq!(factor(from_legacy_name(Name).unwrap()), F, "{Name}");
			assert_eq!(legacy_name(from_legacy_name(Name).unwrap()), Some(Name));
		}
		assert_eq!(legacy_name(1250), None);
		assert_eq!(legacy_name(1001), None);

	}

	#[test]
	fn the_percent_text_is_the_value_in_whole_percent_in_each_language() {

		assert_eq!(percent_text(1000, true), "%100");
		assert_eq!(percent_text(1000, false), "100%");
		assert_eq!(percent_text(750, true), "%75");
		assert_eq!(percent_text(1500, true), "%150");
		assert_eq!(percent_text(850, true), "%85");
		assert_eq!(percent_text(1230, true), "%123");
		assert_eq!(percent_text(1235, true), "%124", "half a percent rounds up");
		assert_eq!(percent_text(1234, false), "123%");

	}

	#[test]
	fn a_message_round_trips_and_a_wrong_line_is_nothing() {

		for M in [msg(1, 750, false), msg(1731234567890, 1000, true), msg(u64::MAX, 1500, false)] {
			assert_eq!(parse_message(&message(M)), Some(M));
		}
		assert_eq!(message(msg(7, 1250, true)), "size 7 1250 1");
		assert_eq!(parse_message("size 5 3000 0").map(|M| M.permille), Some(1500));
		assert_eq!(parse_message("size 5 10 0").map(|M| M.permille), Some(500));
		for Bad in ["", "size", "size 5", "size 5 1000", "size 5 1000 2", "size x 1000 0", "size 5 -3 0", "size 5 1000 0 extra", "reload", "stop", "ping", "sizes 5 1000 0", "size 5 1e3 0"] {
			assert_eq!(parse_message(Bad), None, "{Bad:?}");
		}
		assert_eq!(parse_message("  size  5  1000  0  ").map(|M| M.stamp), Some(5));

	}

	#[test]
	fn the_outbox_keeps_the_newest_step_and_every_release() {

		let mut O = Outbox::default();
		for I in 1..=50u64 {
			O.push(msg(I, 750 + (I as u16 % 15) * 50, false));
		}
		assert_eq!(O.len(), 1, "fifty steps are one write");
		assert_eq!(O.pop().unwrap().stamp, 50);
		assert!(O.is_empty());
		O.push(msg(1, 900, false));
		O.push(msg(2, 900, true));
		O.push(msg(3, 950, false));
		O.push(msg(4, 1000, false));
		assert_eq!(O.len(), 2);
		assert_eq!(O.pop(), Some(msg(2, 900, true)));
		assert_eq!(O.pop(), Some(msg(4, 1000, false)));
		assert_eq!(O.pop(), None);
		O.push(msg(5, 1000, true));
		O.push(msg(6, 1000, true));
		assert_eq!(O.len(), 2);

	}

	#[test]
	fn while_dragging_the_band_and_the_icons_wait_and_at_rest_only_they_are_done() {

		const { assert!(WHILE_DRAGGING.environment && WHILE_DRAGGING.windows && WHILE_DRAGGING.tray_strip && WHILE_DRAGGING.close_panels); }
		const { assert!(!WHILE_DRAGGING.reserved_band, "the band resizes other programs' windows"); }
		const { assert!(!WHILE_DRAGGING.icons, "icons asked for at a size that is gone when they arrive"); }
		const { assert!(AT_REST.reserved_band && AT_REST.icons); }
		const { assert!(!AT_REST.windows && !AT_REST.environment && !AT_REST.close_panels && !AT_REST.tray_strip, "nothing is laid out twice"); }
		let All = Redo { environment: true, windows: true, close_panels: true, tray_strip: true, reserved_band: true, icons: true };
		assert_eq!(FROM_FILE, All);
		for (D, R) in [
			(WHILE_DRAGGING.environment, AT_REST.environment),
			(WHILE_DRAGGING.windows, AT_REST.windows),
			(WHILE_DRAGGING.close_panels, AT_REST.close_panels),
			(WHILE_DRAGGING.tray_strip, AT_REST.tray_strip),
			(WHILE_DRAGGING.reserved_band, AT_REST.reserved_band),
			(WHILE_DRAGGING.icons, AT_REST.icons),
		] {
			assert!(D != R, "a piece of work is done while dragging or at rest, not both and not neither");
		}
		assert_eq!(Act::Layout(1000).redo(), WHILE_DRAGGING);
		assert_eq!(Act::Settle(1000).redo(), AT_REST);

	}

	fn live() -> (Live, Instant) {
		(Live::new(DEFAULT), Instant::now())
	}

	fn ms(N: u64) -> Duration {
		Duration::from_millis(N)
	}

	#[test]
	fn the_first_step_is_laid_out_at_once_and_nothing_else_is_done_until_rest() {

		let (mut L, T0) = live();
		let out = L.message(T0, msg(1, 1100, false));
		assert_eq!(out.acts, vec![Act::Layout(1100)]);
		assert_eq!(out.wake, Some(IDLE), "the rest check is the only thing to wait for");
		assert_eq!(L.laid_at(), 1100);

	}

	#[test]
	fn steps_inside_one_frame_are_one_layout_with_the_newest_value() {

		let (mut L, T0) = live();
		assert_eq!(L.message(T0, msg(1, 1100, false)).acts, vec![Act::Layout(1100)]);
		let mut Asked = 0;
		for (I, W) in [2u64, 4, 6, 8, 10].into_iter().enumerate() {
			let out = L.message(T0 + ms(W), msg(2 + I as u64, 1150 + 50 * I as u16, false));
			assert!(out.acts.is_empty(), "step at {W} ms");
			Asked += usize::from(out.wake.is_some());
		}
		assert_eq!(Asked, 1, "one timer for the whole burst");
		let out = L.tick(T0 + FRAME);
		assert_eq!(out.acts, vec![Act::Layout(1350)]);
		assert!(L.tick(T0 + FRAME + ms(1)).acts.is_empty());

	}

	#[test]
	fn a_timer_that_fires_early_waits_the_rest_of_the_frame() {

		let (mut L, T0) = live();
		L.message(T0, msg(1, 1100, false));
		let out = L.message(T0 + ms(3), msg(2, 1200, false));
		assert_eq!(out.wake, Some(ms(13)));
		let Early = L.tick(T0 + ms(10));
		assert!(Early.acts.is_empty());
		assert_eq!(Early.wake, Some(ms(6)), "the same frame's end, asked for again");
		assert_eq!(L.tick(T0 + ms(16)).acts, vec![Act::Layout(1200)]);

	}

	#[test]
	fn at_most_one_layout_a_frame_however_many_steps() {

		let (mut L, T0) = live();
		let mut Layouts = 0;
		let mut Stamp = 0;
		let mut Due: Option<Instant> = None;
		for I in 0..1000u64 {
			let Now = T0 + ms(I);
			Stamp += 1;
			if Due.is_some_and(|D| D <= Now) {
				Due = None;
				Layouts += L.tick(Now).acts.len();
			}
			let out = L.message(Now, msg(Stamp, 750 + (I as u16 % 16) * 50, false));
			Layouts += out.acts.iter().filter(|a| matches!(a, Act::Layout(_))).count();
			if let Some(W) = out.wake {
				Due = Some(Due.map_or(Now + W, |D: Instant| D.min(Now + W)));
			}
		}
		assert!(Layouts <= 1000 / 16 + 2, "{Layouts} layouts in 1000 ms");
		assert!(Layouts >= 1000 / 16 - 2, "{Layouts}: the dock follows the slider, it does not freeze");

	}

	#[test]
	fn the_band_and_the_icons_wait_for_the_release() {

		let (mut L, T0) = live();
		L.message(T0, msg(1, 1100, false));
		L.message(T0 + ms(40), msg(2, 1300, false));
		let out = L.message(T0 + ms(80), msg(3, 1300, true));
		assert_eq!(out.acts, vec![Act::Settle(1300)]);
		assert_eq!(out.wake, None);
		assert!(L.tick(T0 + ms(80) + IDLE).acts.is_empty());

	}

	#[test]
	fn a_release_inside_a_frame_lays_out_the_final_value_first() {

		let (mut L, T0) = live();
		L.message(T0, msg(1, 1100, false));
		L.message(T0 + ms(5), msg(2, 1400, false));
		let out = L.message(T0 + ms(6), msg(3, 1400, true));
		assert_eq!(out.acts, vec![Act::Layout(1400), Act::Settle(1400)]);
		assert!(L.tick(T0 + FRAME).acts.is_empty());

	}

	#[test]
	fn a_drag_that_comes_back_to_where_it_began_still_settles() {

		let (mut L, T0) = live();
		assert_eq!(L.message(T0, msg(1, 1300, false)).acts, vec![Act::Layout(1300)]);
		assert_eq!(L.message(T0 + ms(40), msg(2, DEFAULT, false)).acts, vec![Act::Layout(DEFAULT)]);
		assert_eq!(L.message(T0 + ms(80), msg(3, DEFAULT, true)).acts, vec![Act::Settle(DEFAULT)]);
		assert!(L.message(T0 + ms(90), msg(4, DEFAULT, true)).acts.is_empty());

	}

	#[test]
	fn a_release_that_changes_nothing_does_nothing() {

		let (mut L, T0) = live();
		let out = L.message(T0, msg(1, DEFAULT, true));
		assert!(out.acts.is_empty());
		assert_eq!(out.wake, None);

	}

	#[test]
	fn a_slider_that_rests_without_a_release_is_settled_by_the_rest_check() {

		let (mut L, T0) = live();
		let out = L.message(T0, msg(1, 1200, false));
		assert_eq!(out.acts, vec![Act::Layout(1200)]);
		let mut Now = T0;
		let mut Acts = Vec::new();
		let mut Wake = out.wake;
		while let Some(W) = Wake {
			Now += W;
			let O = L.tick(Now);
			Acts.extend(O.acts);
			Wake = O.wake;
			assert!(Now - T0 < ms(2000), "the timers never end");
		}
		assert_eq!(Acts, vec![Act::Settle(1200)]);
		assert!(Now - T0 >= IDLE);
		assert!(L.message(Now + ms(1), msg(2, 1200, true)).acts.is_empty());

	}

	#[test]
	fn a_step_postpones_the_rest_check() {

		let (mut L, T0) = live();
		L.message(T0, msg(1, 1100, false));
		L.message(T0 + ms(500), msg(2, 1200, false));
		let O = L.tick(T0 + IDLE);
		assert!(O.acts.is_empty(), "{O:?}");
		assert_eq!(O.wake, Some(ms(500)));
		assert_eq!(L.tick(T0 + ms(500) + IDLE).acts, vec![Act::Settle(1200)]);

	}

	#[test]
	fn the_rest_check_waits_for_a_layout_that_is_still_held_back() {

		let (mut L, T0) = live();
		L.message(T0, msg(1, 1100, false));
		L.message(T0 + ms(2), msg(2, 1200, false));
		let out = L.tick(T0 + ms(5000));
		assert_eq!(out.acts, vec![Act::Layout(1200), Act::Settle(1200)]);

	}

	#[test]
	fn an_older_message_that_arrives_late_is_dropped() {

		let (mut L, T0) = live();
		L.message(T0, msg(10, 1200, false));
		assert!(L.message(T0 + ms(1), msg(9, 800, false)).acts.is_empty(), "older");
		assert!(L.message(T0 + ms(1), msg(10, 800, false)).acts.is_empty(), "the same stamp twice");
		let mut L = Live::new(DEFAULT);
		assert_eq!(L.message(T0, msg(20, 1300, true)).acts, vec![Act::Layout(1300), Act::Settle(1300)]);
		let Late = L.message(T0 + ms(1), msg(19, 1250, false));
		assert!(Late.acts.is_empty() && Late.wake.is_none());
		assert_eq!(L.laid_at(), 1300);

	}

	#[test]
	fn a_file_read_during_a_drag_does_not_overrule_the_slider() {

		let (mut L, T0) = live();
		L.message(T0, msg(1, 1200, false));
		assert!(matches!(L.file(T0 + ms(300), 1100), File::Keep { .. }));
		L.message(T0 + ms(400), msg(2, 1200, true));
		assert!(matches!(L.file(T0 + ms(400) + ms(1400), 1100), File::Keep { .. }));
		assert_eq!(L.file(T0 + ms(400) + HOLD, 1100), File::Take { settle: false });
		assert_eq!(L.laid_at(), 1100);

	}

	#[test]
	fn a_file_without_any_drag_is_taken_as_it_always_was() {

		let (mut L, T0) = live();
		assert_eq!(L.file(T0, 1400), File::Take { settle: false });
		assert_eq!(L.laid_at(), 1400);
		assert_eq!(L.file(T0 + ms(10), 1400), File::Take { settle: false });
		assert_eq!(L.file(T0 + ms(20), 9000), File::Take { settle: false });
		assert_eq!(L.laid_at(), MAX);

	}

	#[test]
	fn deferred_work_that_was_never_done_is_done_when_the_file_arrives() {

		let (mut L, T0) = live();
		L.message(T0, msg(1, 1200, false));
		assert_eq!(L.file(T0 + ms(5000), 1200), File::Take { settle: true });
		assert_eq!(L.file(T0 + ms(5001), 1200), File::Take { settle: false }, "once");

	}

	#[test]
	fn a_sizeless_start_is_clamped() {

		assert_eq!(Live::new(0).laid_at(), MIN);
		assert_eq!(Live::new(u16::MAX).laid_at(), MAX);

	}

	#[test]
	fn the_islands_never_overlap_at_any_slider_position_on_the_narrow_screens() {

		use crate::dock::layout::{self, MIN_GAP, Rect, Widths, px};
		use crate::dock::size::unit;
		use crate::dock::tray_strip;
		for Width in [1024i32, 1280, 1366, 1440, 1920, 2560] {
			let Work = Rect::new(0, 0, Width, 720);
			let Logical = Width as f32;
			let WidestRight = 280.0f32 + tray_strip::strip_limit(Logical) + 2.0 * tray_strip::SEP_GAP + tray_strip::SEP_W;
			for P in 0..=POSITIONS {
				let Fitted = fit_to_width(at_position(P), Logical);
				assert!(Fitted <= at_position(P) && Fitted >= MIN, "{Width} px, position {P}");
				let U = unit(1.0, factor(Fitted));
				for Icons in [4usize, 14] {
					let Middle = layout::middle_width(&vec![44.0; Icons], 1);
					let I = layout::islands(Work, U, Widths { left: 388.0f32, middle: Middle, right: WidestRight });
					assert!(I.left.right + px(MIN_GAP, U) <= I.right.left, "{Width} px, position {P} ({Fitted}), {Icons} icons: the side islands meet: {I:?}");
					if I.middle.width() > 0 {
						assert!(I.left.right + px(MIN_GAP, U) <= I.middle.left, "{Width} px, position {P}: {I:?}");
						assert!(I.middle.right + px(MIN_GAP, U) <= I.right.left, "{Width} px, position {P}: {I:?}");
					}
					assert!(Work.covers(&I.left) && Work.covers(&I.right) && Work.covers(&I.middle), "{Width} px, position {P}: inside the screen");
				}
			}
		}

	}

	#[test]
	fn what_the_screen_cuts_and_what_it_leaves() {

		for P in [850u16, 1000, 1200, 1400] {
			assert_eq!(fit_to_width(P, 1366.0), P, "{P} at 1366");
		}
		let Cut = fit_to_width(MAX, 1366.0);
		assert!((1400..1450).contains(&Cut), "{Cut}");
		assert_eq!(fit_to_width(1450, 1366.0), Cut.min(1450));
		for P in 0..=POSITIONS {
			assert_eq!(fit_to_width(at_position(P), 1920.0), at_position(P));
		}
		assert_eq!(fit_to_width(MAX, 300.0), MIN);
		assert_eq!(fit_to_width(1300, f32::NAN), 1300);
		assert_eq!(fit_to_width(1300, 0.0), 1300);
		assert_eq!(fit_to_width(1300, -5.0), 1300);
		assert_eq!(fit_to_width(60_000, 5000.0), MAX);
		assert_eq!(fit_to_width(0, 5000.0), MIN);

	}

	#[test]
	fn what_a_redo_performs_is_listed_in_order_and_the_dock_runs_exactly_that() {

		assert_eq!(WHILE_DRAGGING.steps(), vec![Step::Environment, Step::ClosePanels, Step::TrayStrip, Step::Windows]);
		assert_eq!(AT_REST.steps(), vec![Step::ReservedBand, Step::Icons]);
		assert_eq!(FROM_FILE.steps().len(), 6);
		assert_eq!(Act::Layout(1100).redo().steps(), WHILE_DRAGGING.steps());
		assert_eq!(Act::Settle(1100).redo().steps(), AT_REST.steps());
		assert!(!Act::Layout(1100).redo().steps().iter().any(|s| matches!(s, Step::ReservedBand | Step::Icons)));

	}

	#[test]
	fn a_run_of_key_steps_is_one_settling_after_the_rest() {

		let (mut L, T0) = live();
		let (mut Settles, mut Layouts) = (0, 0);
		let mut Due: Option<Instant> = None;
		let Count = |Acts: &[Act], Settles: &mut usize, Layouts: &mut usize| {
			*Settles += Acts.iter().filter(|a| matches!(a, Act::Settle(_))).count();
			*Layouts += Acts.iter().filter(|a| matches!(a, Act::Layout(_))).count();
		};
		for I in 0..34u64 {
			let Now = T0 + ms(I * 30);
			if Due.is_some_and(|D| D <= Now) {
				let O = L.tick(Now);
				Count(&O.acts, &mut Settles, &mut Layouts);
				Due = O.wake.map(|W| Now + W);
			}
			let O = L.message(Now, msg(1 + I, 1000 + 10 * (I as u16 % 40) + 10, false));
			Count(&O.acts, &mut Settles, &mut Layouts);
			if let Some(W) = O.wake {
				Due = Some(Due.map_or(Now + W, |D: Instant| D.min(Now + W)));
			}
		}
		assert_eq!(Settles, 0, "nothing is settled while the keys keep coming");
		assert!(Layouts >= 30, "{Layouts}");
		let mut Now = T0 + ms(34 * 30);
		while let Some(D) = Due.take() {
			Now = Now.max(D);
			let O = L.tick(Now);
			Count(&O.acts, &mut Settles, &mut Layouts);
			if let Some(W) = O.wake {
				Due = Some(Now + W);
			}
		}
		assert_eq!(Settles, 1);

	}

	#[test]
	fn a_clock_that_went_back_does_not_silence_the_slider() {

		let (mut L, T0) = live();
		assert_eq!(L.message(T0, msg(5_000_000_000_000, 1200, true)).acts, vec![Act::Layout(1200), Act::Settle(1200)]);
		let out = L.message(T0 + ms(30), msg(1_000_000_000_000, 1300, true));
		assert_eq!(out.acts, vec![Act::Layout(1300), Act::Settle(1300)]);
		assert!(L.message(T0 + ms(40), msg(1_000_000_000_000 - 3, 800, false)).acts.is_empty());
		assert_eq!(L.message(T0 + ms(50), msg(1_000_000_000_001, 1400, false)).acts, vec![Act::Layout(1400)]);

	}

	#[test]
	fn a_file_that_was_kept_is_looked_at_again_when_the_hold_is_over() {

		let (mut L, T0) = live();
		L.message(T0, msg(1, 1200, false));
		let File::Keep { recheck: Some(After) } = L.file(T0 + ms(400), 1100) else { panic!("a look at the file should be asked for") };
		assert!(After >= HOLD - ms(400));
		assert_eq!(L.file(T0 + ms(500), 1100), File::Keep { recheck: None });
		L.recheck_fired();
		assert_eq!(L.file(T0 + ms(400) + After, 1250), File::Take { settle: false });
		assert_eq!(L.laid_at(), 1250);

	}

	#[test]
	fn a_dock_is_dragging_between_the_first_layout_and_the_settling() {

		let (mut L, T0) = live();
		assert!(!L.dragging());
		L.message(T0, msg(1, 1100, false));
		assert!(L.dragging(), "icons wait");
		L.message(T0 + ms(40), msg(2, 1100, true));
		assert!(!L.dragging(), "the deferred work is handed out");

	}
}

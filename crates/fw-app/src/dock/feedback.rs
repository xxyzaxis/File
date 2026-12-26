use std::collections::HashMap;

use fw_win::dock::ClickAction;

pub const BOUNCE_PEAK: f32 = 10.0;
pub const BOUNCE_PEAK_2: f32 = 4.0;
pub const BOUNCE_MS: u64 = 780;

pub const ATTENTION_PERIOD_MS: u64 = 1_500;
pub const ATTENTION_MS: u64 = 10_000;
pub const PULSE_GROW: f32 = 0.10;
pub const PULSE_MS: u64 = 240;
pub const DIP_DEPTH: f32 = 4.0;
pub const DIP_MS: u64 = 220;
pub const SHAKE_AMP: f32 = 4.0;
pub const SHAKE_SWINGS: f32 = 3.0;
pub const SHAKE_MS: u64 = 360;
pub const START_TIMEOUT_MS: u64 = 5_000;
pub const DOUBLE_CLICK_MS: u64 = 300;
pub const MARK_PERIOD_MS: u64 = 900;
pub const FAILED_HOLD_MS: u64 = 1_600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
	Start,
	StillStarting,
	Raise,
	Minimize,
}

pub fn answer(Action: ClickAction, StartClickedAgoMs: Option<u64>) -> Answer {
	match Action {
		ClickAction::Start if StartClickedAgoMs.is_some_and(|Ago| Ago < DOUBLE_CLICK_MS) => Answer::StillStarting,
		ClickAction::Start => Answer::Start,
		ClickAction::Raise(_) => Answer::Raise,
		ClickAction::Minimize(_) => Answer::Minimize,
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
	Bounce,
	Pulse,
	Dip,
	Shake,
	Attention,
}

impl Motion {
	pub fn duration_ms(self) -> u64 {
		match self {
			Motion::Bounce => BOUNCE_MS,
			Motion::Pulse => PULSE_MS,
			Motion::Dip => DIP_MS,
			Motion::Shake => SHAKE_MS,
			Motion::Attention => ATTENTION_MS,
		}
	}

	pub fn of(Answer: Answer) -> Motion {
		match Answer {
			Answer::Start => Motion::Bounce,
			Answer::StillStarting | Answer::Raise => Motion::Pulse,
			Answer::Minimize => Motion::Dip,
		}
	}
}

fn arc(U: f32, Peak: f32) -> f32 {
	4.0 * Peak * U * (1.0 - U)
}

pub fn bounce_height(Ms: u64) -> f32 {

	if Ms >= BOUNCE_MS {
		return 0.0;
	}
	let U = Ms as f32 / BOUNCE_MS as f32;
	if U < 0.56f32 { arc(U / 0.56f32, BOUNCE_PEAK) } else { arc((U - 0.56f32) / (1.0 - 0.56f32), BOUNCE_PEAK_2) }

}

pub fn pulse_grow(Ms: u64) -> f32 {

	if Ms >= PULSE_MS {
		return 0.0;
	}
	PULSE_GROW * (std::f32::consts::PI * Ms as f32 / PULSE_MS as f32).sin()

}

pub fn dip_depth(Ms: u64) -> f32 {

	if Ms >= DIP_MS {
		return 0.0;
	}
	DIP_DEPTH * (std::f32::consts::PI * Ms as f32 / DIP_MS as f32).sin()

}

pub fn shake_dx(Ms: u64) -> f32 {

	if Ms >= SHAKE_MS {
		return 0.0;
	}
	let U = Ms as f32 / SHAKE_MS as f32;
	SHAKE_AMP * (2.0 * std::f32::consts::PI * SHAKE_SWINGS * U).sin() * (1.0 - U)

}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pose {
	pub up: f32,
	pub dx: f32,
	pub grow: f32,
}

impl Pose {
	#[cfg(test)]
	pub fn is_still(&self) -> bool {
		*self == Pose::default()
	}
}

pub fn pose_of(Motion: Motion, Ms: u64) -> Pose {
	match Motion {
		Motion::Bounce => Pose { up: bounce_height(Ms), ..Pose::default() },
		Motion::Pulse => Pose { grow: pulse_grow(Ms), ..Pose::default() },
		Motion::Dip => Pose { up: -dip_depth(Ms), ..Pose::default() },
		Motion::Shake => Pose { dx: shake_dx(Ms), ..Pose::default() },
		Motion::Attention if Ms < ATTENTION_MS => Pose { up: bounce_height(Ms % ATTENTION_PERIOD_MS), ..Pose::default() },
		Motion::Attention => Pose::default(),
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartEnd {
	Pending,
	WindowSeen,
	Failed,
	TimedOut,
}

pub fn start_state(Since: u64, Now: u64, WindowSeen: bool, Failed: bool) -> StartEnd {
	if WindowSeen {
		StartEnd::WindowSeen
	} else if Failed {
		StartEnd::Failed
	} else if Now.saturating_sub(Since) >= START_TIMEOUT_MS {
		StartEnd::TimedOut
	} else {
		StartEnd::Pending
	}
}

pub fn mark_phase(Ms: u64) -> f32 {

	let U = (Ms % MARK_PERIOD_MS) as f32 / MARK_PERIOD_MS as f32;
	0.5 - 0.5 * (2.0 * std::f32::consts::PI * U).cos()

}

pub fn mark_look(Phase: f32) -> (f32, f32) {
	(0.35 + 0.65 * Phase.clamp(0.0, 1.0), 0.85 + 0.3 * Phase.clamp(0.0, 1.0))
}

pub fn posed_box(X: f32, W: f32, Bottom: f32, Up: f32, Dx: f32, Grow: f32) -> [f32; 4] {

	let G = Grow.max(0.0) * W;
	let (CellTop, CellRight) = (Bottom - W, X + W);
	let (Left, Top) = (X.min(X + Dx - G), CellTop.min(CellTop - Up - G));
	let (Right, Low) = (CellRight.max(X + Dx - G + W + 2.0 * G), Bottom.max(CellTop - Up - G + W + 2.0 * G));
	[Left, Top, Right - Left, Low - Top]

}

#[derive(Clone, Copy, Debug)]
struct Entry {
	motion: Option<(Motion, u64)>,
	starting: Option<u64>,
	failed: Option<u64>,
}

#[derive(Default)]
pub struct Feedback {
	entries: HashMap<String, Entry>,
}

pub fn key_of(App: &fw_win::dock::DockApp) -> String {
	if App.pinned { format!("pin:{}", App.name.to_lowercase()) } else { format!("run:{}", App.key) }
}

impl Feedback {
	pub fn click(&mut self, Key: &str, Answer: Answer, Now: u64, Animate: bool) {

		let E = self.entries.entry(Key.to_string()).or_insert(Entry { motion: None, starting: None, failed: None });
		E.failed = None;
		if Answer == Answer::Start {
			E.starting = Some(Now);
		}
		E.motion = Animate.then(|| (Motion::of(Answer), Now));

	}

	pub fn attention(&mut self, Before: &[String], Wanting: &[String], Now: u64, Animate: bool) {

		for Key in Before.iter().filter(|K| !Wanting.contains(K)) {
			if let Some(E) = self.entries.get_mut(Key) {
				if matches!(E.motion, Some((Motion::Attention, _))) {
					E.motion = None;
				}
			}
		}
		for Key in Wanting.iter().filter(|K| Animate && !Before.contains(K)) {
			let E = self.entries.entry(Key.clone()).or_insert(Entry { motion: None, starting: None, failed: None });
			E.motion = Some((Motion::Attention, Now));
		}

	}

	pub fn start_pending(&self, Key: &str, Now: u64) -> bool {
		self.entries.get(Key).and_then(|E| E.starting).is_some_and(|Since| start_state(Since, Now, false, false) == StartEnd::Pending)
	}

	pub fn start_clicked_ago(&self, Key: &str, Now: u64) -> Option<u64> {

		let Since = self.entries.get(Key).and_then(|E| E.starting)?;
		(start_state(Since, Now, false, false) == StartEnd::Pending).then(|| Now.saturating_sub(Since))

	}

	pub fn has_pending_start(&self) -> bool {
		self.entries.values().any(|E| E.starting.is_some())
	}

	pub fn window_seen(&mut self, Key: &str) {
		if let Some(E) = self.entries.get_mut(Key) {
			E.starting = None;
		}
	}

	pub fn failed(&mut self, Key: &str, Now: u64, Animate: bool) {
		if let Some(E) = self.entries.get_mut(Key) {
			E.starting = None;
			E.motion = Animate.then_some((Motion::Shake, Now));
			E.failed = Some(Now);
		}
	}

	pub fn failed_mark(&self, Key: &str, Now: u64) -> bool {
		self.entries.get(Key).and_then(|E| E.failed).is_some_and(|T| Now.saturating_sub(T) < FAILED_HOLD_MS)
	}

	pub fn pose(&self, Key: &str, Now: u64) -> Pose {
		match self.entries.get(Key).and_then(|E| E.motion) {
			Some((M, T0)) => pose_of(M, Now.saturating_sub(T0)),
			None => Pose::default(),
		}
	}

	pub fn mark(&self, Key: &str, Now: u64, Animate: bool) -> Option<f32> {

		let Since = self.entries.get(Key)?.starting?;
		(start_state(Since, Now, false, false) == StartEnd::Pending).then(|| if Animate { mark_phase(Now.saturating_sub(Since)) } else { 1.0 })

	}

	pub fn active(&self, Now: u64, Animate: bool) -> bool {
		self.entries.values().any(|E| {
			E.motion.is_some_and(|(M, T0)| Now.saturating_sub(T0) < M.duration_ms())
				|| (Animate && E.starting.is_some_and(|S| start_state(S, Now, false, false) == StartEnd::Pending))
				|| (Animate && E.failed.is_some_and(|T| Now.saturating_sub(T) < FAILED_HOLD_MS))
		})
	}

	pub fn prune(&mut self, Now: u64) {

		for E in self.entries.values_mut() {
			if E.motion.is_some_and(|(M, T0)| Now.saturating_sub(T0) >= M.duration_ms()) {
				E.motion = None;
			}
			if E.starting.is_some_and(|S| start_state(S, Now, false, false) != StartEnd::Pending) {
				E.starting = None;
			}
			if E.failed.is_some_and(|T| Now.saturating_sub(T) >= FAILED_HOLD_MS) {
				E.failed = None;
			}
		}
		self.entries.retain(|_, E| E.motion.is_some() || E.starting.is_some() || E.failed.is_some());

	}

	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_click_gets_the_answer_for_how_the_app_stands() {

		assert_eq!(answer(ClickAction::Start, None), Answer::Start);
		assert_eq!(answer(ClickAction::Start, Some(0)), Answer::StillStarting);
		assert_eq!(answer(ClickAction::Start, Some(DOUBLE_CLICK_MS - 1)), Answer::StillStarting);
		assert_eq!(answer(ClickAction::Start, Some(DOUBLE_CLICK_MS)), Answer::Start);
		assert_eq!(answer(ClickAction::Start, Some(START_TIMEOUT_MS - 1)), Answer::Start);
		assert_eq!(answer(ClickAction::Raise(5), None), Answer::Raise);
		assert_eq!(answer(ClickAction::Minimize(5), None), Answer::Minimize);
		assert_eq!(answer(ClickAction::Raise(5), Some(1)), Answer::Raise);
		assert_eq!(answer(ClickAction::Minimize(5), Some(1)), Answer::Minimize);

	}

	#[test]
	fn each_answer_has_its_own_motion() {

		assert_eq!(Motion::of(Answer::Start), Motion::Bounce);
		assert_eq!(Motion::of(Answer::Raise), Motion::Pulse);
		assert_eq!(Motion::of(Answer::StillStarting), Motion::Pulse);
		assert_eq!(Motion::of(Answer::Minimize), Motion::Dip);

	}

	#[test]
	fn the_bounce_starts_and_ends_at_zero_stays_in_bounds_and_has_two_unequal_bounces() {

		assert_eq!(bounce_height(0), 0.0);
		assert_eq!(bounce_height(BOUNCE_MS), 0.0);
		assert_eq!(bounce_height(BOUNCE_MS + 5_000), 0.0, "and it stays ended");
		let mut Peak = 0.0f32;
		let mut Peaks = Vec::new();
		let mut Prev = 0.0;
		let mut Rising = true;
		for Ms in 0..BOUNCE_MS {
			let H = bounce_height(Ms);
			assert!((0.0..=BOUNCE_PEAK + 1e-4).contains(&H), "{Ms}: {H}");
			Peak = Peak.max(H);
			if Rising && H < Prev {
				Peaks.push(Prev);
				Rising = false;
			} else if !Rising && H > Prev {
				Rising = true;
			}
			Prev = H;
		}
		assert!((Peak - BOUNCE_PEAK).abs() < 0.3, "the first bounce reaches about its peak: {Peak}");
		assert_eq!(Peaks.len(), 2, "two bounces: {Peaks:?}");
		assert!(Peaks[1] > 2.0 && Peaks[1] < Peaks[0], "{Peaks:?}");
		let Split = (BOUNCE_MS as f32 * 0.56f32) as u64;
		assert!(bounce_height(Split) < 0.3);

	}

	#[test]
	fn the_pulse_the_dip_and_the_shake_start_and_end_at_rest() {

		for (At0, AtEnd, After) in [(pulse_grow(0), pulse_grow(PULSE_MS), pulse_grow(PULSE_MS + 1)), (dip_depth(0), dip_depth(DIP_MS), dip_depth(DIP_MS + 1)), (shake_dx(0), shake_dx(SHAKE_MS), shake_dx(SHAKE_MS + 1))] {
			assert_eq!((At0, AtEnd, After), (0.0, 0.0, 0.0));
		}
		let Top = (0..PULSE_MS).map(pulse_grow).fold(0.0f32, f32::max);
		assert!(Top > 0.09 && Top <= PULSE_GROW + 1e-4, "{Top}");
		let Low = (0..DIP_MS).map(dip_depth).fold(0.0f32, f32::max);
		assert!(Low > 3.8 && Low <= DIP_DEPTH + 1e-4, "{Low}");
		let (mut Left, mut Right) = (0.0f32, 0.0f32);
		for Ms in 0..SHAKE_MS {
			let D = shake_dx(Ms);
			assert!(D.abs() <= SHAKE_AMP + 1e-4);
			Left = Left.min(D);
			Right = Right.max(D);
		}
		assert!(Left < -1.0 && Right > 1.0, "it swings to both sides: {Left} {Right}");
		assert!((SHAKE_MS * 3 / 4..SHAKE_MS).map(|m| shake_dx(m).abs()).fold(0.0f32, f32::max) < (0..SHAKE_MS / 4).map(|m| shake_dx(m).abs()).fold(0.0f32, f32::max));

	}

	#[test]
	fn a_dip_goes_down_and_a_bounce_goes_up() {

		assert!(pose_of(Motion::Dip, DIP_MS / 2).up < 0.0);
		assert!(pose_of(Motion::Bounce, 100).up > 0.0);
		assert!(pose_of(Motion::Pulse, PULSE_MS / 2).grow > 0.0);
		assert!(pose_of(Motion::Shake, 30).dx != 0.0);
		assert!(pose_of(Motion::Bounce, BOUNCE_MS).is_still());

	}

	#[test]
	fn the_starting_mark_ends_when_the_window_is_seen_the_start_fails_or_ten_seconds_pass() {

		assert_eq!(start_state(1_000, 1_000, false, false), StartEnd::Pending);
		assert_eq!(start_state(1_000, 4_000, false, false), StartEnd::Pending);
		assert_eq!(start_state(1_000, 1_000 + START_TIMEOUT_MS - 1, false, false), StartEnd::Pending);
		assert_eq!(start_state(1_000, 1_000 + START_TIMEOUT_MS, false, false), StartEnd::TimedOut);
		assert_eq!(start_state(1_000, 99_000, false, false), StartEnd::TimedOut);
		assert_eq!(start_state(1_000, 2_000, true, false), StartEnd::WindowSeen);
		assert_eq!(start_state(1_000, 2_000, false, true), StartEnd::Failed);
		assert_eq!(start_state(1_000, 50_000, true, true), StartEnd::WindowSeen);
		assert_eq!(start_state(1_000, 10, false, false), StartEnd::Pending);

	}

	#[test]
	fn the_starting_mark_pulses_and_never_goes_dark() {

		assert!(mark_phase(0) < 0.01, "it starts at its weakest");
		assert!((mark_phase(MARK_PERIOD_MS / 2) - 1.0).abs() < 0.01);
		assert!((mark_phase(MARK_PERIOD_MS) - mark_phase(0)).abs() < 0.01, "and comes round");
		for Ms in (0..3 * MARK_PERIOD_MS).step_by(7) {
			let (Alpha, Size) = mark_look(mark_phase(Ms));
			assert!((0.35..=1.0).contains(&Alpha) && (0.85..=1.15).contains(&Size), "{Ms}: {Alpha} {Size}");
		}
		let (Alpha, Size) = mark_look(1.0);
		assert!((Alpha - 1.0).abs() < 1e-5 && (Size - 1.15).abs() < 1e-5);

	}

	#[test]
	fn an_app_that_starts_wanting_attention_bounces_again_and_again_until_seen_or_ten_seconds() {

		let mut F = Feedback::default();
		let Chat = vec!["run:chat".to_string()];
		F.attention(&[], &Chat, 100, true);
		assert!(F.pose("run:chat", 100 + 200).up > 0.0, "up in the first bounce");
		assert_eq!(F.pose("run:chat", 100 + ATTENTION_PERIOD_MS - 100).up, 0.0, "rests between bounces");
		assert!(F.pose("run:chat", 100 + ATTENTION_PERIOD_MS + 200).up > 0.0, "and bounces again");
		assert!(F.active(100 + ATTENTION_PERIOD_MS - 100, true), "frames go on through the rest");
		assert_eq!(F.pose("run:chat", 100 + ATTENTION_MS + 200).up, 0.0, "stops by itself");
		assert!(!F.active(100 + ATTENTION_MS, true));

		F.attention(&Chat, &Chat, 100 + ATTENTION_MS, true);
		assert!(!F.active(100 + ATTENTION_MS, true), "the same request does not start it over");
		F.attention(&[], &Chat, 50_000, true);
		F.attention(&Chat, &[], 50_100, true);
		assert_eq!(F.pose("run:chat", 50_200).up, 0.0);

		F.attention(&[], &Chat, 60_000, false);
		assert_eq!(F.pose("run:chat", 60_200).up, 0.0);

	}

	#[test]
	fn a_start_bounces_marks_and_is_forgotten_when_its_window_comes() {

		let mut F = Feedback::default();
		assert!(F.is_empty() && !F.has_pending_start());
		F.click("pin:a", Answer::Start, 100, true);
		assert!(F.start_pending("pin:a", 5_000) && F.has_pending_start());
		assert!(F.pose("pin:a", 300).up > 0.0, "the icon is up in its bounce");
		assert!(F.mark("pin:a", 300, true).is_some());
		assert!(F.active(300, true));
		assert_eq!(F.pose("pin:b", 300), Pose::default());
		assert!(!F.start_pending("pin:b", 300));
		F.window_seen("pin:a");
		assert!(!F.start_pending("pin:a", 400) && F.mark("pin:a", 400, true).is_none());
		F.prune(100 + BOUNCE_MS);
		assert!(F.is_empty());

	}

	#[test]
	fn a_failed_start_ends_the_mark_and_shakes_the_icon() {

		let mut F = Feedback::default();
		F.click("pin:a", Answer::Start, 0, true);
		F.failed("pin:a", 500, true);
		assert!(!F.start_pending("pin:a", 501));
		assert!(F.pose("pin:a", 530).dx != 0.0);
		F.prune(500 + SHAKE_MS);
		assert!(F.failed_mark("pin:a", 500 + SHAKE_MS), "the red mark outlasts the shake");
		F.prune(500 + FAILED_HOLD_MS);
		assert!(F.is_empty());
		F.failed("pin:zzz", 600, true);
		assert!(F.is_empty());

	}

	#[test]
	fn a_click_while_the_mark_is_on_is_a_request_of_its_own_except_the_second_half_of_a_double_click() {

		let mut F = Feedback::default();
		F.click("pin:a", Answer::Start, 1_000, true);
		assert_eq!(F.start_clicked_ago("pin:a", 1_000), Some(0));
		assert_eq!(answer(ClickAction::Start, F.start_clicked_ago("pin:a", 1_100)), Answer::StillStarting, "double click");
		assert_eq!(answer(ClickAction::Start, F.start_clicked_ago("pin:a", 2_000)), Answer::Start, "a second later");
		assert_eq!(answer(ClickAction::Start, F.start_clicked_ago("pin:a", 5_900)), Answer::Start, "mark still on");
		assert_eq!(F.start_clicked_ago("pin:a", 1_000 + START_TIMEOUT_MS), None);
		assert_eq!(answer(ClickAction::Start, F.start_clicked_ago("pin:a", 1_000 + START_TIMEOUT_MS)), Answer::Start);
		F.window_seen("pin:a");
		assert_eq!(F.start_clicked_ago("pin:a", 1_100), None);
		assert_eq!(F.start_clicked_ago("pin:other", 1_100), None);

	}

	#[test]
	fn a_start_that_never_gets_a_window_times_out() {

		let mut F = Feedback::default();
		F.click("pin:a", Answer::Start, 0, true);
		assert!(F.mark("pin:a", START_TIMEOUT_MS - 1, true).is_some());
		assert!(F.mark("pin:a", START_TIMEOUT_MS, true).is_none());
		assert!(!F.start_pending("pin:a", START_TIMEOUT_MS));
		F.prune(START_TIMEOUT_MS);
		assert!(F.is_empty());
		assert!(!F.active(START_TIMEOUT_MS, true));

	}

	#[test]
	fn with_animations_off_nothing_moves_and_the_mark_is_steady() {

		let mut F = Feedback::default();
		F.click("pin:a", Answer::Start, 0, false);
		assert_eq!(F.pose("pin:a", 100), Pose::default());
		assert_eq!(F.mark("pin:a", 100, false), Some(1.0));
		assert!(!F.active(100, false), "a steady mark needs no frames");
		F.click("pin:b", Answer::Raise, 0, false);
		F.click("pin:c", Answer::Minimize, 0, false);
		assert_eq!(F.pose("pin:b", 10), Pose::default());
		assert_eq!(F.pose("pin:c", 10), Pose::default());
		F.failed("pin:a", 200, false);
		assert_eq!(F.pose("pin:a", 210), Pose::default());

	}

	#[test]
	fn a_pulse_and_a_dip_pass_and_leave_no_trace() {

		let mut F = Feedback::default();
		F.click("run:x", Answer::Raise, 1_000, true);
		assert!(F.pose("run:x", 1_100).grow > 0.0 && F.active(1_100, true));
		F.click("run:y", Answer::Minimize, 1_000, true);
		assert!(F.pose("run:y", 1_100).up < 0.0);
		assert!(!F.active(1_000 + DIP_MS.max(PULSE_MS), true));
		F.prune(1_000 + DIP_MS.max(PULSE_MS));
		assert!(F.is_empty());

	}

	#[test]
	fn a_failed_start_leaves_a_red_mark_for_a_moment_with_animations_on_or_off() {
		for Animate in [true, false] {
			let mut F = Feedback::default();
			F.click("pin:a", Answer::Start, 0, Animate);
			assert!(!F.failed_mark("pin:a", 100), "not before it failed");
			F.failed("pin:a", 500, Animate);
			assert!(F.failed_mark("pin:a", 500) && F.failed_mark("pin:a", 500 + FAILED_HOLD_MS - 1));
			assert!(!F.failed_mark("pin:a", 500 + FAILED_HOLD_MS));
			assert!(!F.failed_mark("pin:b", 600), "another app has none");
			assert_eq!(F.active(600 + SHAKE_MS, Animate), Animate);
			F.prune(500 + FAILED_HOLD_MS);
			assert!(F.is_empty());
			F.click("pin:a", Answer::Start, 0, Animate);
			F.failed("pin:a", 10, Animate);
			F.click("pin:a", Answer::Start, 20, Animate);
			assert!(!F.failed_mark("pin:a", 30));
		}
	}

	#[test]
	fn a_raised_or_grown_picture_is_inside_the_windows_region() {

		use fw_win::dock::hit;
		let Glass = [0.0, 24.0, 400.0, 72.0];
		let (X, W, Bottom) = (100.0, 68.0, 84.0);
		let Rest = [X, Bottom - W, W, W];
		let Region = |Extra: Option<[f32; 4]>| {
			let mut Boxes = vec![Rest];
			Boxes.extend(Extra);
			hit::parts(Glass, 20.0, &Boxes, 500, 120)
		};
		let Up = 10.0;
		assert!(!hit::takes_pointer(&Region(None), 130, 10), "without the posed box the top of the bounce is outside the region");
		let Posed = posed_box(X, W, Bottom, Up, 0.0, 0.0);
		assert!(hit::takes_pointer(&Region(Some(Posed)), 130, 10), "with it the whole picture is inside");
		assert!(hit::takes_pointer(&Region(Some(Posed)), 130, 83), "and the cell still is");
		let Pulse = posed_box(X, W, Bottom, 0.0, 0.0, PULSE_GROW);
		assert!(Pulse[0] < X && Pulse[1] < Bottom - W && Pulse[2] > W && Pulse[3] > W);
		assert!(hit::takes_pointer(&Region(Some(Pulse)), (X - 4.0) as i32, 30));
		let Shake = posed_box(X, W, Bottom, 0.0, SHAKE_AMP, 0.0);
		assert_eq!((Shake[0], Shake[2]), (X, W + SHAKE_AMP));
		assert_eq!(posed_box(X, W, Bottom, -DIP_DEPTH, 0.0, 0.0), [X, Bottom - W, W, W + DIP_DEPTH]);
		assert_eq!(posed_box(X, W, Bottom, 0.0, 0.0, -0.07), Rest);
		assert_eq!(posed_box(X, W, Bottom, 0.0, 0.0, 0.0), Rest, "an icon at rest covers its cell");

	}

	#[test]
	fn a_pinned_app_keeps_one_identity_before_and_while_it_runs() {

		use fw_win::dock::{DockApp, IconSource, Launch};
		let launch = Launch::Exe { path: "C:/a/a.exe".into(), args: String::new() };
		let mut App = DockApp { key: "c:/a/a.exe".into(), name: "A".into(), pinned: true, launch: Some(launch), icon: IconSource::File("C:/a/a.exe".into()), windows: vec![], active: false };
		let Idle = key_of(&App);
		App.windows = vec![7];
		App.key = "some.aumid".into();
		assert_eq!(key_of(&App), Idle);
		App.pinned = false;
		assert_eq!(key_of(&App), "run:some.aumid");

	}
}

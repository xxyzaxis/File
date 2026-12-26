use std::time::{Duration, Instant};

pub(super) const BEHIND_FPS: f64 = 20.0;

pub(super) const HOLD: Duration = Duration::from_millis(400);

pub(super) const BEHIND_QUIET_WAIT_MS: u32 = 100;

pub(super) fn quiet_wait_ms(Base: u32, Session: bool, NoneInFront: bool) -> u32 {
	if Session && NoneInFront { Base.max(BEHIND_QUIET_WAIT_MS) } else { Base }
}

pub(super) const TRIM_AFTER: Duration = Duration::from_secs(15);

pub(super) fn trim_due(Idle: Duration) -> bool {
	Idle >= TRIM_AFTER
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Care {
	Front,
	Behind,
	Frozen,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Facts {
	pub front: bool,
	pub pointer: bool,
	pub since: Option<Duration>,
	pub freeze: bool,
	pub drawn: bool,
}

pub(super) fn care(F: &Facts) -> Care {

	if F.front || F.pointer || F.since.is_some_and(|D| D < HOLD) {
		return Care::Front;
	}
	if F.freeze && F.drawn { Care::Frozen } else { Care::Behind }

}

pub(super) fn care_under(Rules: bool, F: &Facts) -> Care {
	if Rules { care(F) } else { Care::Front }
}

pub(super) fn facts_of(OwnRoot: isize, FgRoot: isize, UnderPointer: isize, LastFront: Option<Instant>, Now: Instant, Freeze: bool, Drawn: bool) -> (Facts, Option<Instant>) {

	let Front = is_front(OwnRoot, FgRoot);
	let Pointer = OwnRoot != 0 && OwnRoot == UnderPointer;
	let Last = if Front || Pointer { Some(Now) } else { LastFront };
	(Facts { front: Front, pointer: Pointer, since: Last.map(|T| Now.saturating_duration_since(T)), freeze: Freeze, drawn: Drawn }, Last)

}

pub(super) fn rules_on() -> bool {
	behind_fps() > 0.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pace {
	Full,
	Slow,
}

pub(super) fn pace<I: IntoIterator<Item = Care>>(Cares: I) -> Pace {
	if Cares.into_iter().any(|C| C == Care::Front) { Pace::Full } else { Pace::Slow }
}

pub(super) fn interval_ticks(Normal: i64, Pace: Pace, Fps: f64) -> i64 {
	match Pace {
		Pace::Full => Normal,
		Pace::Slow if Fps > 0.0 && Fps.is_finite() => Normal.max((1e7 / Fps) as i64),
		Pace::Slow => Normal,
	}
}

pub(super) fn behind_fps() -> f64 {

	static FPS: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
	*FPS.get_or_init(|| std::env::var("FOLDWICK_GLASS_BG_FPS").ok().and_then(|V| V.trim().parse::<f64>().ok()).filter(|V| V.is_finite() && *V >= 0.0).unwrap_or(BEHIND_FPS))

}

pub(super) fn draw_due(Care: Care, Stale: bool, SinceLast: Option<Duration>, Gap: Duration) -> bool {
	match Care {
		Care::Behind if Stale => SinceLast.is_none_or(|D| D >= Gap),
		_ => true,
	}
}

pub(super) fn draw_wait(Care: Care, Stale: bool, SinceLast: Option<Duration>, Gap: Duration) -> Option<Duration> {
	if draw_due(Care, Stale, SinceLast, Gap) { None } else { Some(Gap - SinceLast.unwrap_or_default().min(Gap)) }
}

pub(super) fn gap_for(Fps: f64) -> Duration {
	if Fps > 0.0 && Fps.is_finite() { Duration::from_secs_f64(1.0 / Fps) } else { Duration::ZERO }
}

pub(super) fn is_front(OwnRoot: isize, FgRoot: isize) -> bool {
	OwnRoot != 0 && OwnRoot == FgRoot
}

#[cfg(test)]
mod tests {
	use super::*;

	fn facts() -> Facts {
		Facts { front: false, pointer: false, since: None, freeze: false, drawn: true }
	}

	#[test]
	fn a_window_in_front_or_under_the_pointer_gets_the_full_rate() {

		assert_eq!(care(&Facts { front: true, ..facts() }), Care::Front);
		assert_eq!(care(&Facts { pointer: true, ..facts() }), Care::Front);
		assert_eq!(care(&Facts { front: true, freeze: true, ..facts() }), Care::Front);
		assert_eq!(care(&Facts { pointer: true, freeze: true, ..facts() }), Care::Front);

	}

	#[test]
	fn a_window_that_just_lost_the_front_keeps_the_full_rate_for_a_moment() {

		let Just = Facts { since: Some(HOLD - Duration::from_millis(1)), ..facts() };
		assert_eq!(care(&Just), Care::Front);
		assert_eq!(care(&Facts { freeze: true, ..Just }), Care::Front);
		let Later = Facts { since: Some(HOLD), ..facts() };
		assert_eq!(care(&Later), Care::Behind);
		assert_eq!(care(&Facts { freeze: true, ..Later }), Care::Frozen);

	}

	#[test]
	fn a_window_seen_and_not_in_front_is_slowed_or_frozen_as_it_asked() {

		assert_eq!(care(&facts()), Care::Behind);
		assert_eq!(care(&Facts { freeze: true, ..facts() }), Care::Frozen);

	}

	#[test]
	fn a_window_with_no_picture_is_never_frozen() {
		assert_eq!(care(&Facts { freeze: true, drawn: false, ..facts() }), Care::Behind, "it would stay empty");
	}

	#[test]
	fn one_window_in_front_keeps_its_monitor_at_the_full_rate() {

		assert_eq!(pace([Care::Behind, Care::Front, Care::Frozen]), Pace::Full);
		assert_eq!(pace([Care::Behind, Care::Behind]), Pace::Slow);
		assert_eq!(pace([Care::Frozen]), Pace::Slow);
		assert_eq!(pace([]), Pace::Slow, "no glass on it: nothing to pace");

	}

	#[test]
	fn the_slow_pace_is_twenty_frames_a_second_and_never_faster_than_the_normal_one() {

		let Normal60 = 166_666;
		assert_eq!(interval_ticks(Normal60, Pace::Full, BEHIND_FPS), Normal60);
		assert_eq!(interval_ticks(Normal60, Pace::Slow, BEHIND_FPS), 500_000, "50 ms");
		assert_eq!(interval_ticks(333_333, Pace::Slow, BEHIND_FPS), 500_000);
		assert_eq!(interval_ticks(1_000_000, Pace::Slow, BEHIND_FPS), 1_000_000);
		assert_eq!(interval_ticks(Normal60, Pace::Slow, 0.0), Normal60);
		assert_eq!(interval_ticks(Normal60, Pace::Slow, f64::NAN), Normal60);
		assert_eq!(interval_ticks(Normal60, Pace::Slow, f64::INFINITY), Normal60);

	}

	#[test]
	fn desktop_duplication_leaves_a_gap_of_the_same_rate() {

		use super::super::capture::gap_left;
		use std::time::Instant;
		assert_eq!(gap_for(20.0), Duration::from_millis(50));
		assert_eq!(gap_for(0.0), Duration::ZERO);
		assert_eq!(gap_for(f64::NAN), Duration::ZERO);
		let T0 = Instant::now();
		let Gap = gap_for(BEHIND_FPS);
		assert_eq!(gap_left(None, Gap, T0), None);
		assert_eq!(gap_left(Some(T0), Duration::ZERO, T0), None);
		assert_eq!(gap_left(Some(T0), Gap, T0 + Duration::from_millis(10)), Some(Duration::from_millis(40)));
		assert_eq!(gap_left(Some(T0), Gap, T0 + Gap), None);
		assert_eq!(gap_left(Some(T0), Gap, T0 + Gap * 3), None);
		assert_eq!(gap_left(Some(T0 + Gap), Gap, T0), Some(Gap));

	}

	#[test]
	fn a_window_behind_another_of_the_same_monitor_still_draws_at_its_own_slow_rate() {

		let Gap = gap_for(BEHIND_FPS);
		let Ms = Duration::from_millis;
		assert!(draw_due(Care::Front, true, Some(Ms(1)), Gap));
		assert!(draw_due(Care::Behind, true, None, Gap));
		assert!(!draw_due(Care::Behind, true, Some(Ms(10)), Gap));
		assert!(!draw_due(Care::Behind, true, Some(Gap - Ms(1)), Gap));
		assert!(draw_due(Care::Behind, true, Some(Gap), Gap));
		assert!(draw_due(Care::Behind, false, Some(Ms(1)), Gap));
		assert!(draw_due(Care::Behind, true, Some(Duration::ZERO), Duration::ZERO));
		assert_eq!(draw_wait(Care::Behind, true, Some(Ms(10)), Gap), Some(Ms(40)));
		assert_eq!(draw_wait(Care::Behind, true, Some(Gap * 2), Gap), None);
		assert_eq!(draw_wait(Care::Front, true, Some(Ms(10)), Gap), None);

	}

	#[test]
	fn a_window_nobody_sees_gives_back_its_pyramid_after_a_while_and_not_before() {

		assert!(!trim_due(Duration::ZERO));
		assert!(!trim_due(TRIM_AFTER - Duration::from_millis(1)), "an Alt+Tab does not pay for a new pyramid");
		assert!(trim_due(TRIM_AFTER));
		assert!(trim_due(TRIM_AFTER * 10));
		assert!(TRIM_AFTER > Duration::from_secs(5), "longer than a capture session is kept after its last glass (SESSION_GRACE)");

	}

	#[test]
	fn with_the_rules_off_every_window_is_in_front() {

		assert_eq!(care_under(false, &facts()), Care::Front);
		assert_eq!(care_under(false, &Facts { freeze: true, ..facts() }), Care::Front, "no freezing either");
		assert_eq!(care_under(true, &facts()), Care::Behind);
		assert_eq!(care_under(true, &Facts { freeze: true, ..facts() }), Care::Frozen);

	}

	#[test]
	fn the_quiet_wait_is_longer_only_for_a_session_with_glass_seen_and_none_in_front() {

		assert_eq!(quiet_wait_ms(50, true, true), BEHIND_QUIET_WAIT_MS);
		assert_eq!(quiet_wait_ms(50, true, false), 50, "something is in front");
		assert_eq!(quiet_wait_ms(50, false, true), 50, "Desktop Duplication's wait cannot be cut short by a command");
		assert_eq!(quiet_wait_ms(250, true, true), 250, "never shorter than the wait it replaces");

	}

	#[test]
	fn the_facts_come_from_the_roots_of_the_windows() {

		let T0 = Instant::now();
		let Later = T0 + Duration::from_secs(5);
		let (F, Last) = facts_of(0x10, 0x10, 0x99, None, T0, false, true);
		assert!(F.front && !F.pointer);
		assert_eq!(Last, Some(T0));
		assert_eq!(F.since, Some(Duration::ZERO));
		let (F, Last) = facts_of(0x10, 0x20, 0x10, None, T0, false, true);
		assert!(!F.front && F.pointer);
		assert_eq!(Last, Some(T0));
		let (F, Last) = facts_of(0x10, 0x20, 0x30, Some(T0), Later, false, true);
		assert!(!F.front && !F.pointer);
		assert_eq!(Last, Some(T0), "last_front is kept");
		assert_eq!(F.since, Some(Duration::from_secs(5)));
		assert_eq!(care(&F), Care::Behind);
		let (F, Last) = facts_of(0, 0, 0, None, T0, false, true);
		assert!(!F.front && !F.pointer);
		assert_eq!(Last, None);
		assert!(!facts_of(0, 0x20, 0, None, T0, false, true).0.pointer);
		let (F, _) = facts_of(0x10, 0x20, 0x30, None, T0, true, false);
		assert!(F.freeze && !F.drawn);

	}

	#[test]
	fn the_foreground_window_and_its_popups_are_the_same_front() {

		assert!(is_front(0x10, 0x10));
		assert!(!is_front(0x10, 0x20));
		assert!(!is_front(0, 0), "no foreground window is nobody's front");

	}
}

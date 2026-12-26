#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StallEvent {
	Stalled { secs: u64 },
	Recovered { secs: u64 },
}

pub struct StallWatch {
	limit_secs: u64,
	last_beat: Option<u64>,
	last_change_at: u64,
	reported: bool,
}

impl StallWatch {
	pub fn new(LimitSecs: u64) -> StallWatch {
		StallWatch { limit_secs: LimitSecs, last_beat: None, last_change_at: 0, reported: false }
	}

	pub fn observe(&mut self, Beat: u64, NowSecs: u64) -> Option<StallEvent> {

		if self.last_beat != Some(Beat) {
			let Still = NowSecs.saturating_sub(self.last_change_at);
			self.last_beat = Some(Beat);
			self.last_change_at = NowSecs;
			return if std::mem::take(&mut self.reported) { Some(StallEvent::Recovered { secs: Still }) } else { None };
		}
		let Still = NowSecs.saturating_sub(self.last_change_at);
		if Still >= self.limit_secs && !self.reported {
			self.reported = true;
			return Some(StallEvent::Stalled { secs: Still });
		}
		None

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_beat_that_keeps_moving_is_never_a_stall() {

		let mut W = StallWatch::new(15);
		for T in 0..200u64 {
			assert_eq!(W.observe(T, T * 5), None);
		}

	}

	#[test]
	fn a_beat_that_stops_is_reported_once_after_the_limit() {

		let mut W = StallWatch::new(15);
		assert_eq!(W.observe(7, 0), None);
		assert_eq!(W.observe(7, 5), None);
		assert_eq!(W.observe(7, 10), None);
		assert_eq!(W.observe(7, 15), Some(StallEvent::Stalled { secs: 15 }));
		assert_eq!(W.observe(7, 20), None, "once per stall");
		assert_eq!(W.observe(7, 600), None);

	}

	#[test]
	fn a_beat_that_moves_again_is_reported_as_recovered_once() {

		let mut W = StallWatch::new(10);
		W.observe(1, 0);
		assert!(matches!(W.observe(1, 10), Some(StallEvent::Stalled { .. })));
		assert_eq!(W.observe(2, 15), Some(StallEvent::Recovered { secs: 15 }));
		assert_eq!(W.observe(3, 20), None);
		assert_eq!(W.observe(3, 30), Some(StallEvent::Stalled { secs: 10 }));

	}

	#[test]
	fn a_recovery_with_nothing_reported_says_nothing() {

		let mut W = StallWatch::new(10);
		W.observe(1, 0);
		assert_eq!(W.observe(2, 5), None);

	}
}

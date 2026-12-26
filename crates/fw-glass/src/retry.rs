use std::time::{Duration, Instant};

pub(super) const PAUSES: [Duration; 3] = [Duration::from_secs(10), Duration::from_secs(30), Duration::from_secs(60)];
pub(super) const LAST_PAUSE: Duration = Duration::from_secs(300);

#[derive(Debug)]
pub(super) struct SessionRetry {
	failures: usize,
	next: Instant,
}

impl SessionRetry {
	pub(super) fn new(Now: Instant) -> SessionRetry {
		SessionRetry { failures: 0, next: Now + PAUSES[0] }
	}

	pub(super) fn due(&self, Now: Instant) -> bool {
		Now >= self.next
	}

	pub(super) fn failed(&mut self, Now: Instant) {

		self.failures += 1;
		self.next = Now + PAUSES.get(self.failures).copied().unwrap_or(LAST_PAUSE);

	}

	pub(super) fn failures(&self) -> usize {
		self.failures
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_first_try_is_not_made_at_once_and_the_pauses_grow() {

		let T0 = Instant::now();
		let mut R = SessionRetry::new(T0);
		assert!(!R.due(T0), "the failure that caused the fallback is not retried in the same breath");
		assert!(!R.due(T0 + Duration::from_secs(9)));
		assert!(R.due(T0 + Duration::from_secs(10)));
		let mut Now = T0 + Duration::from_secs(10);
		R.failed(Now);
		assert!(!R.due(Now + Duration::from_secs(29)));
		assert!(R.due(Now + Duration::from_secs(30)));
		Now += Duration::from_secs(30);
		R.failed(Now);
		assert!(!R.due(Now + Duration::from_secs(59)));
		assert!(R.due(Now + Duration::from_secs(60)));
		Now += Duration::from_secs(60);
		R.failed(Now);
		for _ in 0..5 {
			assert!(!R.due(Now + LAST_PAUSE - Duration::from_secs(1)));
			assert!(R.due(Now + LAST_PAUSE));
			Now += LAST_PAUSE;
			R.failed(Now);
		}
		assert_eq!(R.failures(), 8);

	}

	#[test]
	fn a_late_look_does_not_bring_the_next_one_forward() {

		let T0 = Instant::now();
		let mut R = SessionRetry::new(T0);
		let Late = T0 + Duration::from_secs(25);
		assert!(R.due(Late));
		R.failed(Late);
		assert!(!R.due(Late + Duration::from_secs(29)));
		assert!(R.due(Late + Duration::from_secs(30)));

	}
}

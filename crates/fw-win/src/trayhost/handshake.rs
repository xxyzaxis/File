use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Handshake {
	hwnd: AtomicIsize,
	gave_up: AtomicBool,
	cancel_lock: Mutex<()>,
	cancel_wake: Condvar,
}

impl Handshake {
	pub fn new() -> Handshake {
		Handshake::default()
	}

	pub fn hwnd(&self) -> isize {
		self.hwnd.load(Ordering::SeqCst)
	}

	pub fn gave_up(&self) -> bool {
		self.gave_up.load(Ordering::SeqCst)
	}

	pub fn published(&self, Hwnd: isize) -> bool {

		self.hwnd.store(Hwnd, Ordering::SeqCst);
		self.gave_up.load(Ordering::SeqCst)

	}

	pub fn give_up(&self) -> isize {

		let _guard = self.cancel_lock.lock().unwrap_or_else(|P| P.into_inner());
		self.gave_up.store(true, Ordering::SeqCst);
		let Hwnd = self.hwnd.load(Ordering::SeqCst);
		self.cancel_wake.notify_all();
		Hwnd

	}

	pub fn wait_gave_up(&self, Timeout: Duration) -> bool {

		let mut Guard = self.cancel_lock.lock().unwrap_or_else(|P| P.into_inner());
		if self.gave_up.load(Ordering::SeqCst) {
			return true;
		}
		let Deadline = Instant::now() + Timeout;
		loop {
			let Left = Deadline.saturating_duration_since(Instant::now());
			if Left.is_zero() {
				return self.gave_up.load(Ordering::SeqCst);
			}
			let (G, Res) = self.cancel_wake.wait_timeout(Guard, Left).unwrap_or_else(|P| P.into_inner());
			Guard = G;
			if self.gave_up.load(Ordering::SeqCst) {
				return true;
			}
			if Res.timed_out() {
				return false;
			}
		}

	}

	pub fn cleared(&self) {
		self.hwnd.store(0, Ordering::SeqCst);
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::Arc;

	#[test]
	fn a_host_that_is_published_before_the_caller_gives_up_is_closed_by_the_caller() {

		let H = Handshake::new();
		assert!(!H.published(0x40));
		assert_eq!(H.give_up(), 0x40, "the caller gets the window to close");

	}

	#[test]
	fn a_host_that_publishes_after_the_caller_gave_up_closes_itself() {

		let H = Handshake::new();
		assert_eq!(H.give_up(), 0, "nothing published yet: nothing for the caller to close");
		assert!(H.published(0x40), "the host is told at once");

	}

	#[test]
	fn a_host_that_has_not_made_its_window_when_the_caller_gives_up_makes_none() {

		let H = Handshake::new();
		H.give_up();
		assert!(H.gave_up());

	}

	#[test]
	fn a_caller_that_does_not_give_up_leaves_the_host_alone() {

		let H = Handshake::new();
		assert!(!H.gave_up());
		assert!(!H.published(0x40));
		assert_eq!(H.hwnd(), 0x40);
		H.cleared();
		assert_eq!(H.hwnd(), 0);

	}

	#[test]
	fn in_every_interleaving_somebody_closes_the_window() {
		for _ in 0..2000 {
			let H = Arc::new(Handshake::new());
			let H2 = H.clone();
			let Host = std::thread::spawn(move || H2.published(0x77));
			let CallerSaw = H.give_up();
			let HostSaw = Host.join().unwrap();
			assert!(HostSaw || CallerSaw == 0x77, "the window would have been left behind");
		}
	}

	#[test]
	fn wait_gave_up_returns_immediately_when_already_stopped() {

		let H = Handshake::new();
		H.give_up();
		let Started = Instant::now();
		assert!(H.wait_gave_up(Duration::from_secs(5)));
		assert!(Started.elapsed() < Duration::from_secs(1));

	}

	#[test]
	fn wait_gave_up_wakes_when_another_thread_stops() {

		let H = Arc::new(Handshake::new());
		let H2 = H.clone();
		let T = std::thread::spawn(move || {
			std::thread::sleep(Duration::from_millis(20));
			H2.give_up();
		});
		let Started = Instant::now();
		assert!(H.wait_gave_up(Duration::from_secs(5)));
		assert!(Started.elapsed() < Duration::from_secs(2));
		T.join().unwrap();

	}

	#[test]
	fn wait_gave_up_returns_false_after_timeout() {

		let H = Handshake::new();
		assert!(!H.wait_gave_up(Duration::from_millis(10)));

	}
}

pub mod bare;
pub mod binwatch;
pub mod cornerpatch;
pub mod cover;
pub mod explorer_icons;
pub mod import;
pub mod items;
pub mod monitors;
pub mod regnotify;
pub mod registry;
pub mod render;
pub mod shared_delete;
pub mod showdesktop;
pub mod themewall;
pub mod wallcache;
pub mod wallhost;
pub mod wallpaper;
pub mod wallwatch;

pub(crate) const SHELL_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

pub(crate) fn settle<T>(Rx: &crossbeam_channel::Receiver<T>, Quiet: std::time::Duration, Max: std::time::Duration) -> bool {

	use crossbeam_channel::RecvTimeoutError;
	let Start = std::time::Instant::now();
	loop {
		let Left = Max.saturating_sub(Start.elapsed());
		if Left.is_zero() {
			return true;
		}
		match Rx.recv_timeout(Quiet.min(Left)) {
			Ok(_) => continue,
			Err(RecvTimeoutError::Timeout) => return true,
			Err(RecvTimeoutError::Disconnected) => return false,
		}
	}

}

pub(crate) struct Coalescer {
	tx: crossbeam_channel::Sender<()>,
}

impl Coalescer {
	pub(crate) fn start(Quiet: std::time::Duration, Max: std::time::Duration, Job: impl Fn() + Send + 'static) -> Coalescer {

		let (Tx, Rx) = crossbeam_channel::unbounded::<()>();
		let _ = std::thread::Builder::new().name("fw-desktop-coalesce".into()).spawn(move || {
			while Rx.recv().is_ok() {
				if !settle(&Rx, Quiet, Max) {
					return;
				}
				Job();
			}
		});
		Coalescer { tx: Tx }

	}
	pub(crate) fn poke(&self) {
		let _ = self.tx.send(());
	}
	pub(crate) fn sender(&self) -> crossbeam_channel::Sender<()> {
		self.tx.clone()
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateError {
	Busy,
	TimedOut,
}

pub struct Gate(std::sync::atomic::AtomicBool);

impl Gate {
	pub const fn new() -> Self {
		Gate(std::sync::atomic::AtomicBool::new(false))
	}

	pub fn call<R: Send + 'static>(&'static self, Limit: std::time::Duration, F: impl FnOnce() -> R + Send + 'static) -> Result<R, GateError> {
		self.call_on(Limit, F, |Limit, Job| crate::sta::call(Limit, Job))
	}

	fn call_on<R: Send + 'static>(
		&'static self,
		Limit: std::time::Duration,
		F: impl FnOnce() -> R + Send + 'static,
		Run: impl FnOnce(std::time::Duration, Box<dyn FnOnce() -> R + Send>) -> Option<R>,
	) -> Result<R, GateError> {

		use std::sync::atomic::Ordering;
		if self.0.swap(true, Ordering::AcqRel) {
			return Err(GateError::Busy);
		}
		struct Open(&'static Gate);
		impl Drop for Open {
			fn drop(&mut self) {
				self.0.0.store(false, Ordering::Release);
			}
		}
		let Guard = Open(self);
		match Run(Limit, Box::new(move || {
			let _open = Guard;
			F()
		})) {
			Some(R) => Ok(R),
			None => Err(GateError::TimedOut),
		}

	}
}

impl Default for Gate {
	fn default() -> Self {
		Self::new()
	}
}

pub(crate) static COM_ACTIVATION: Gate = Gate::new();

#[cfg(test)]
mod tests {
	use super::*;
	use std::time::{Duration, Instant};

	#[test]
	fn settle_waits_for_quiet_but_not_for_ever() {

		let (Tx, Rx) = crossbeam_channel::unbounded::<()>();
		let Sender = std::thread::spawn(move || {
			for _ in 0..75 {
				if Tx.send(()).is_err() {
					return;
				}
				std::thread::sleep(Duration::from_millis(20));
			}
		});
		let t = Instant::now();
		assert!(settle(&Rx, Duration::from_millis(80), Duration::from_millis(400)));
		let Waited = t.elapsed();
		assert!(Waited >= Duration::from_millis(390) && Waited < Duration::from_millis(900), "ended by the cap: {Waited:?}");
		drop(Rx);
		Sender.join().unwrap();
		let (Tx, Rx) = crossbeam_channel::unbounded::<()>();
		let t = Instant::now();
		assert!(settle(&Rx, Duration::from_millis(50), Duration::from_secs(10)));
		assert!(t.elapsed() < Duration::from_secs(2));
		drop(Tx);
		assert!(!settle(&Rx, Duration::from_millis(50), Duration::from_secs(10)), "a gone sender is reported");

	}

	#[test]
	fn a_burst_of_pokes_runs_the_job_once_and_a_steady_stream_still_runs_it() {

		use std::sync::Arc;
		use std::sync::atomic::{AtomicUsize, Ordering};
		let Runs = Arc::new(AtomicUsize::new(0));
		let R2 = Runs.clone();
		let Co = Coalescer::start(Duration::from_millis(80), Duration::from_millis(400), move || {
			R2.fetch_add(1, Ordering::SeqCst);
		});
		for _ in 0..10 {
			Co.poke();
		}
		std::thread::sleep(Duration::from_millis(400));
		assert_eq!(Runs.load(Ordering::SeqCst), 1, "ten pokes in a burst, one run");
		let Stop = Instant::now() + Duration::from_millis(1000);
		while Instant::now() < Stop {
			Co.poke();
			std::thread::sleep(Duration::from_millis(30));
		}
		assert!(Runs.load(Ordering::SeqCst) >= 3, "the cap made it run during the stream: {}", Runs.load(Ordering::SeqCst));
		drop(Co);

	}

	fn own_thread<R: Send + 'static>(Limit: Duration, Job: Box<dyn FnOnce() -> R + Send>) -> Option<R> {

		let (Tx, Rx) = std::sync::mpsc::sync_channel(1);
		std::thread::spawn(move || {
			let _ = Tx.send(Job());
		});
		Rx.recv_timeout(Limit).ok()

	}

	#[test]
	fn the_gate_lets_one_job_in_and_turns_the_others_away_without_queueing_them() {

		use std::sync::atomic::{AtomicUsize, Ordering};
		static GATE: Gate = Gate::new();
		static RAN: AtomicUsize = AtomicUsize::new(0);
		let (ReleaseTx, ReleaseRx) = std::sync::mpsc::channel::<()>();
		let First = GATE.call_on(Duration::from_millis(100), move || {
			RAN.fetch_add(1, Ordering::SeqCst);
			let _ = ReleaseRx.recv_timeout(Duration::from_secs(10));
		}, own_thread);
		assert_eq!(First, Err(GateError::TimedOut));
		let t = Instant::now();
		let Second = GATE.call_on(Duration::from_secs(5), || RAN.fetch_add(1, Ordering::SeqCst), own_thread);
		assert_eq!(Second, Err(GateError::Busy));
		assert!(t.elapsed() < Duration::from_millis(500));
		ReleaseTx.send(()).unwrap();
		let mut Answer = Err(GateError::Busy);
		for _ in 0..100 {
			Answer = GATE.call_on(Duration::from_secs(5), || 7, own_thread);
			if Answer != Err(GateError::Busy) {
				break;
			}
			std::thread::sleep(Duration::from_millis(20));
		}
		assert_eq!(Answer, Ok(7));
		assert_eq!(RAN.load(Ordering::SeqCst), 1, "the turned-away job never ran");

	}
}

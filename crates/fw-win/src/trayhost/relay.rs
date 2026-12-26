use std::cell::Cell;

use parking_lot::Mutex;

use super::traits::{Raw, Relay, Relayed};
use crate::tray_wire::forward::{Method, Outcome, PickPolicy, SelfIdentity, WindowInfo, pick_real_tray, should_retry};

thread_local! {
	static WAITING: Cell<bool> = const { Cell::new(false) };
}

struct WaitScope {
	nested: bool,
}

impl WaitScope {
	fn enter() -> WaitScope {
		WaitScope { nested: WAITING.with(|W| W.replace(true)) }
	}
}

impl Drop for WaitScope {
	fn drop(&mut self) {
		if !self.nested {
			WAITING.with(|W| W.set(false));
		}
	}
}

pub trait TrayFinder: Send + Sync {
	fn tray_windows(&self) -> Vec<WindowInfo>;
	fn is_tray_window(&self, Hwnd: isize) -> bool;
}

pub trait MsgSender: Send + Sync {
	fn send(&self, Target: isize, raw: Raw) -> Outcome;
	fn send_without_waiting(&self, Target: isize, raw: Raw) -> Outcome;
	fn post(&self, Target: isize, raw: Raw) -> bool;
}

struct State {
	me: SelfIdentity,
	target: Option<isize>,
}

pub struct RelayCore<F: TrayFinder, S: MsgSender> {
	finder: F,
	sender: S,
	policy: PickPolicy,
	state: Mutex<State>,
}

impl<F: TrayFinder, S: MsgSender> RelayCore<F, S> {
	pub fn new(Finder: F, Sender: S, Me: SelfIdentity) -> RelayCore<F, S> {
		RelayCore { finder: Finder, sender: Sender, policy: PickPolicy::default(), state: Mutex::new(State { me: Me, target: None }) }
	}

	fn look_up(&self) -> Option<isize> {

		let Me = self.state.lock().me.clone();
		let Found = pick_real_tray(&self.finder.tray_windows(), &Me, self.policy);
		self.state.lock().target = Found;
		Found

	}
}

impl<F: TrayFinder, S: MsgSender> Relay for RelayCore<F, S> {
	fn relay(&self, raw: Raw, Method: Method) -> Relayed {

		let Some(Target) = self.target() else { return Relayed::NoTarget };
		match Method {
			Method::Post => Relayed::Done(if self.sender.post(Target, raw) { Outcome::Posted } else { Outcome::TargetGone }),
			Method::Send | Method::Local => {
				let Wait = WaitScope::enter();
				if Wait.nested {
					return Relayed::Done(self.sender.send_without_waiting(Target, raw));
				}
				let Outcome = self.sender.send(Target, raw);
				if should_retry(Outcome) {
					return match self.look_up() {
						Some(Again) => Relayed::Done(self.sender.send(Again, raw)),
						None => Relayed::NoTarget,
					};
				}
				Relayed::Done(Outcome)
			}
		}

	}

	fn target(&self) -> Option<isize> {

		let Cached = self.state.lock().target;
		if let Some(T) = Cached
			&& self.finder.is_tray_window(T)
		{
			return Some(T);
		}
		self.look_up()

	}

	fn invalidate(&self) {
		self.state.lock().target = None;
	}

	fn set_self(&self, Hwnd: isize) {
		self.state.lock().me.hwnd = Hwnd;
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::tray_wire::TRAY_CLASS;
	use parking_lot::Mutex as PMutex;
	use std::sync::Arc;
	use std::sync::atomic::{AtomicUsize, Ordering};

	fn win(Hwnd: isize, Pid: u32, Exe: Option<&str>) -> WindowInfo {
		WindowInfo { hwnd: Hwnd, class: TRAY_CLASS.into(), pid: Pid, exe: Exe.map(str::to_string) }
	}

	#[derive(Clone, Default)]
	struct FakeFinder {
		windows: Arc<PMutex<Vec<WindowInfo>>>,
		lookups: Arc<AtomicUsize>,
	}

	impl TrayFinder for FakeFinder {
		fn tray_windows(&self) -> Vec<WindowInfo> {

			self.lookups.fetch_add(1, Ordering::SeqCst);
			self.windows.lock().clone()

		}
		fn is_tray_window(&self, Hwnd: isize) -> bool {
			self.windows.lock().iter().any(|W| W.hwnd == Hwnd)
		}
	}

	#[derive(Clone)]
	struct FakeSender {
		sent: Arc<PMutex<Vec<(isize, Raw)>>>,
		nowaited: Arc<PMutex<Vec<(isize, Raw)>>>,
		posted: Arc<PMutex<Vec<(isize, Raw)>>>,
		gone: Arc<PMutex<Vec<isize>>>,
		answer: Arc<PMutex<Outcome>>,
		hook: Arc<PMutex<Option<Arc<dyn Fn() + Send + Sync>>>>,
	}

	impl FakeSender {
		fn new() -> FakeSender {
			FakeSender { sent: Default::default(), nowaited: Default::default(), posted: Default::default(), gone: Default::default(), answer: Arc::new(PMutex::new(Outcome::Delivered(1))), hook: Default::default() }
		}

		fn set_hook(&self, f: Arc<dyn Fn() + Send + Sync>) {
			*self.hook.lock() = Some(f);
		}
	}

	impl MsgSender for FakeSender {
		fn send(&self, Target: isize, raw: Raw) -> Outcome {

			self.sent.lock().push((Target, raw));
			let Hook = self.hook.lock().clone();
			if let Some(H) = Hook {
				H();
			}
			if self.gone.lock().contains(&Target) {
				Outcome::TargetGone
			} else {
				*self.answer.lock()
			}

		}
		fn send_without_waiting(&self, Target: isize, raw: Raw) -> Outcome {

			self.nowaited.lock().push((Target, raw));
			if self.gone.lock().contains(&Target) {
				Outcome::TargetGone
			} else {
				Outcome::Posted
			}

		}
		fn post(&self, Target: isize, raw: Raw) -> bool {

			self.posted.lock().push((Target, raw));
			!self.gone.lock().contains(&Target)

		}
	}

	fn me() -> SelfIdentity {
		SelfIdentity { hwnd: 100, pid: 5000, exe: "foldwick.exe".into() }
	}

	fn raw() -> Raw {
		Raw { msg: 0x4A, wparam: 7, lparam: 0x1234 }
	}

	fn raw2() -> Raw {
		Raw { msg: 0x4B, wparam: 9, lparam: 0x5678 }
	}

	fn setup(Windows: Vec<WindowInfo>) -> (RelayCore<FakeFinder, FakeSender>, FakeFinder, FakeSender) {

		let f = FakeFinder::default();
		*f.windows.lock() = Windows;
		let s = FakeSender::new();
		(RelayCore::new(f.clone(), s.clone(), me()), f, s)

	}

	#[test]
	fn forwards_to_explorers_window_unchanged_and_returns_its_answer() {

		let (R, _f, s) = setup(vec![win(100, 5000, Some("foldwick.exe")), win(200, 1234, Some("explorer.exe"))]);
		*s.answer.lock() = Outcome::Delivered(42);
		assert_eq!(R.relay(raw(), Method::Send), Relayed::Done(Outcome::Delivered(42)));
		assert_eq!(s.sent.lock().as_slice(), &[(200, raw())], "the same message, wParam and lParam as it came");

	}

	#[test]
	fn never_forwards_to_itself() {

		let (R, _f, s) = setup(vec![win(100, 5000, Some("foldwick.exe"))]);
		assert_eq!(R.relay(raw(), Method::Send), Relayed::NoTarget);
		assert!(s.sent.lock().is_empty());
		assert_eq!(R.target(), None);

	}

	#[test]
	fn the_target_is_cached_and_checked_before_each_send() {

		let (R, f, _s) = setup(vec![win(200, 1234, Some("explorer.exe"))]);
		for _ in 0..5 {
			R.relay(raw(), Method::Send);
		}
		assert_eq!(f.lookups.load(Ordering::SeqCst), 1, "one enumeration, then the cache");

	}

	#[test]
	fn an_explorer_that_restarted_is_found_again() {

		let (R, f, s) = setup(vec![win(200, 1234, Some("explorer.exe"))]);
		R.relay(raw(), Method::Send);
		*f.windows.lock() = vec![win(300, 2222, Some("explorer.exe"))];
		assert_eq!(R.relay(raw(), Method::Send), Relayed::Done(Outcome::Delivered(1)));
		assert_eq!(s.sent.lock().last().unwrap().0, 300);
		assert_eq!(R.target(), Some(300));

	}

	#[test]
	fn a_window_that_dies_during_the_send_is_looked_up_once_more_and_the_message_sent_once_more() {

		let (R, f, s) = setup(vec![win(200, 1234, Some("explorer.exe"))]);
		assert_eq!(R.target(), Some(200));
		s.gone.lock().push(200);
		*f.windows.lock() = vec![win(200, 1234, Some("explorer.exe")), win(300, 2222, Some("explorer.exe"))];
		assert_eq!(R.relay(raw(), Method::Send), Relayed::Done(Outcome::TargetGone));
		assert_eq!(s.sent.lock().len(), 2, "one retry, no more");
		*f.windows.lock() = vec![win(300, 2222, Some("explorer.exe"))];
		R.invalidate();
		assert_eq!(R.relay(raw(), Method::Send), Relayed::Done(Outcome::Delivered(1)));

	}

	#[test]
	fn when_explorer_is_gone_for_good_there_is_no_target() {

		let (R, f, s) = setup(vec![win(200, 1234, Some("explorer.exe"))]);
		assert!(R.target().is_some());
		s.gone.lock().push(200);
		f.windows.lock().clear();
		assert_eq!(R.relay(raw(), Method::Send), Relayed::NoTarget);

	}

	#[test]
	fn a_timeout_is_reported_and_not_retried() {

		let (R, _f, s) = setup(vec![win(200, 1234, Some("explorer.exe"))]);
		*s.answer.lock() = Outcome::TimedOut;
		assert_eq!(R.relay(raw(), Method::Send), Relayed::Done(Outcome::TimedOut));
		assert_eq!(s.sent.lock().len(), 1, "a hung target is not asked twice: the sender is waiting");

	}

	#[test]
	fn a_message_that_arrives_while_a_send_waits_is_passed_on_without_waiting_again() {

		let (R, _f, s) = setup(vec![win(200, 1234, Some("explorer.exe"))]);
		let R = Arc::new(R);
		let Nested: Arc<PMutex<Option<Relayed>>> = Arc::new(PMutex::new(None));
		let N2 = Nested.clone();
		let R2 = R.clone();
		s.set_hook(Arc::new(move || {
			if N2.lock().is_none() {
				*N2.lock() = Some(Relayed::NoTarget);
				let V = R2.relay(raw2(), Method::Send);
				*N2.lock() = Some(V);
			}
		}));
		assert_eq!(R.relay(raw(), Method::Send), Relayed::Done(Outcome::Delivered(1)));
		assert_eq!(s.sent.lock().len(), 1, "one wait only, the outer one");
		assert_eq!(s.nowaited.lock().as_slice(), &[(200, raw2())], "the second message was passed on without waiting");
		assert_eq!(*Nested.lock(), Some(Relayed::Done(Outcome::Posted)));

	}

	#[test]
	fn posting_uses_post() {

		let (R, _f, s) = setup(vec![win(200, 1234, Some("explorer.exe"))]);
		assert_eq!(R.relay(raw(), Method::Post), Relayed::Done(Outcome::Posted));
		assert_eq!(s.posted.lock().len(), 1);
		assert!(s.sent.lock().is_empty());
		s.gone.lock().push(200);
		assert_eq!(R.relay(raw(), Method::Post), Relayed::Done(Outcome::TargetGone));

	}

	#[test]
	fn our_own_hwnd_is_set_after_the_window_exists() {

		let (R, f, _s) = setup(vec![win(555, 9, None)]);
		assert_eq!(R.target(), Some(555));
		R.invalidate();
		R.set_self(555);
		assert_eq!(R.target(), None, "now it is recognised as ours");
		assert!(f.lookups.load(Ordering::SeqCst) >= 2);

	}

	#[test]
	fn invalidate_makes_the_next_message_look_again() {

		let (R, f, _s) = setup(vec![win(200, 1234, Some("explorer.exe"))]);
		R.relay(raw(), Method::Send);
		R.invalidate();
		R.relay(raw(), Method::Send);
		assert_eq!(f.lookups.load(Ordering::SeqCst), 2);

	}
}

use std::sync::Arc;
use std::thread::JoinHandle;

use super::layer::KeyLayer;
use super::machine::{VK_LWIN, VK_RWIN};
use super::mask::{MaskSender, SendInputMask};
use super::queue::Posted;
use super::shared::{Clock, Shared, Tracked};
use crate::switcher::hook::{CanaryHook, KeyFeed, LowLevelHook, VK_LMENU, VK_RMENU};

pub const STALL_MS: u64 = 3_000;
pub const MIN_GAP_MS: u64 = 2_000;
pub const MAX_REINSTALLS: usize = 5;
pub const WINDOW_MS: u64 = 60_000;
pub const GIVE_UP_COOLDOWN_MS: u64 = 300_000;

pub type Deliver = Arc<dyn Fn(Posted) + Send + Sync>;

pub trait KeyProbe: Send + Sync {
	fn down(&self, Vk: u32) -> bool;
	fn lock_on(&self, _vk: u16) -> bool {
		false
	}
	fn front_out_of_reach(&self) -> bool {
		false
	}
}

pub struct SystemProbe;

impl KeyProbe for SystemProbe {
	fn down(&self, Vk: u32) -> bool {

		use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
		(unsafe { GetAsyncKeyState(Vk as i32) } as u16 & 0x8000) != 0

	}

	fn lock_on(&self, Vk: u16) -> bool {
		crate::sysstatus::hyperwatch::lock_on(Vk)
	}

	fn front_out_of_reach(&self) -> bool {
		crate::single_instance::front_out_of_reach()
	}
}

fn read_tracked(P: &dyn KeyProbe) -> Tracked {
	Tracked { win: P.down(VK_LWIN) || P.down(VK_RWIN), alt: P.down(VK_LMENU) || P.down(VK_RMENU) }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Watchdog {
	strikes: u8,
}

impl Watchdog {
	pub fn step(&mut self, Believed: Tracked, Actual: Tracked) -> bool {

		if Believed == Actual {
			self.strikes = 0;
			return false;
		}
		self.strikes = self.strikes.saturating_add(1);
		self.strikes >= 2

	}

	pub fn clear(&mut self) {
		self.strikes = 0;
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
	ThreadEnded,
	Stall,
	Disagreement,
	Unanswered,
	Pause,
}

pub trait Canary: Send {
	fn start(&mut self) -> anyhow::Result<()>;
	fn stop(&mut self);
	fn events(&self) -> u64;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Beat {
	Idle,
	Fine,
	Reinstalled(Why),
	Deferred(Why),
	GaveUp,
}

struct Running {
	shared: Arc<Shared>,
	dispatcher: Option<JoinHandle<()>>,
	stop: Arc<std::sync::atomic::AtomicBool>,
}

pub struct KeyService<F: KeyFeed> {
	feed: F,
	mask: Arc<dyn MaskSender>,
	probe: Arc<dyn KeyProbe>,
	canary: Box<dyn Canary>,
	deliver: Deliver,
	clock: Arc<Clock>,
	log_only: bool,
	running: Option<Running>,
	watchdog: Watchdog,
	last_beat: Option<u64>,
	installs: Vec<(u64, bool)>,
	canary_ok: bool,
	gave_up: bool,
	gave_up_at: Option<u64>,
	combos: bool,
	win_e: bool,
	emoji: bool,
	digits: bool,
	search: bool,
	panels: (bool, bool),
	task_manager: bool,
	grave_left: bool,
	mask_failures_logged: u32,
	chord_strikes: u8,
	unanswered_strikes: u8,
	last_canary_events: u64,
	last_hook_events: u64,
}

impl KeyService<LowLevelHook> {
	pub fn system(Deliver: Deliver, LogOnly: bool) -> KeyService<LowLevelHook> {
		KeyService::new(LowLevelHook::new(), Arc::new(SendInputMask), Box::new(SystemProbe), Box::new(CanaryHook::new()), Deliver, Arc::new(Clock::real()), LogOnly)
	}
}

impl<F: KeyFeed> KeyService<F> {
	pub fn new(Feed: F, Mask: Arc<dyn MaskSender>, Probe: Box<dyn KeyProbe>, Canary: Box<dyn Canary>, Deliver: Deliver, clock: Arc<Clock>, LogOnly: bool) -> KeyService<F> {
		KeyService {
			feed: Feed,
			mask: Mask,
			probe: Probe.into(),
			canary: Canary,
			deliver: Deliver,
			clock,
			log_only: LogOnly,
			running: None,
			watchdog: Watchdog::default(),
			last_beat: None,
			installs: Vec::new(),
			canary_ok: false,
			gave_up: false,
			gave_up_at: None,
			combos: false,
			win_e: false,
			emoji: false,
			digits: false,
			search: false,
			panels: (false, false),
			task_manager: false,
			grave_left: false,
			mask_failures_logged: 0,
			chord_strikes: 0,
			unanswered_strikes: 0,
			last_canary_events: 0,
			last_hook_events: 0,
		}
	}

	pub fn wanted(&self) -> bool {
		self.running.is_some()
	}

	pub fn installed(&self) -> bool {
		self.running.is_some() && self.feed.running()
	}

	pub fn shared(&self) -> Option<Arc<Shared>> {
		self.running.as_ref().map(|R| R.shared.clone())
	}

	pub fn feed_mut(&mut self) -> &mut F {
		&mut self.feed
	}

	pub fn log_only(&self) -> bool {
		self.log_only
	}

	pub fn set_wanted(&mut self, WinKey: bool, OwnSwitcher: bool) -> anyhow::Result<()> {

		if !WinKey && !OwnSwitcher && !self.win_e && !self.emoji && !self.task_manager {
			self.stop_because("both settings are off");
			return Ok(());
		}
		self.start_with(WinKey, OwnSwitcher)

	}

	pub fn start_disarmed(&mut self) -> anyhow::Result<()> {
		self.start_with(false, false)
	}

	fn start_with(&mut self, WinKey: bool, OwnSwitcher: bool) -> anyhow::Result<()> {

		if self.running.is_none() {
			self.gave_up = false;
			self.installs.clear();
			self.watchdog.clear();
			self.chord_strikes = 0;
			self.unanswered_strikes = 0;
			self.last_canary_events = 0;
			self.last_hook_events = 0;
			self.last_beat = None;
			let shared = Arc::new(Shared::new(self.clock.clone(), self.log_only));
			shared.set_wanted(WinKey, OwnSwitcher);
			shared.set_combos(self.combos);
			shared.set_win_e(self.win_e);
			shared.set_emoji(self.emoji);
			shared.set_digits(self.digits);
			shared.set_search(self.search);
			shared.set_panels(self.panels.0, self.panels.1);
			shared.set_task_manager(self.task_manager);
			shared.set_grave_left(self.grave_left);
			let Stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
			let Dispatcher = spawn_dispatcher(shared.clone(), Stop.clone(), self.deliver.clone(), self.mask.clone());
			if Dispatcher.is_none() {
				shared.delivery_failed();
			}
			shared.beat(false);
			self.running = Some(Running { shared, dispatcher: Dispatcher, stop: Stop });
			log::info!("keys: layer on (windows key: {}, switcher: {}, log only: {})", yn(WinKey), yn(OwnSwitcher), yn(self.log_only));
			return self.install();
		}
		if let Some(R) = &self.running {
			R.shared.set_wanted(WinKey, OwnSwitcher);
		}
		Ok(())

	}

	pub fn set_combos(&mut self, On: bool) {

		self.combos = On;
		if let Some(R) = &self.running {
			R.shared.set_combos(On);
		}

	}

	pub fn set_digits(&mut self, On: bool) {

		self.digits = On;
		if let Some(R) = &self.running {
			R.shared.set_digits(On);
		}

	}

	pub fn set_search(&mut self, On: bool) {

		self.search = On;
		if let Some(R) = &self.running {
			R.shared.set_search(On);
		}

	}

	pub fn set_panels(&mut self, ControlCentre: bool, Notifications: bool) {

		self.panels = (ControlCentre, Notifications);
		if let Some(R) = &self.running {
			R.shared.set_panels(ControlCentre, Notifications);
		}

	}

	pub fn set_task_manager(&mut self, On: bool) {

		self.task_manager = On;
		if let Some(R) = &self.running {
			R.shared.set_task_manager(On);
		}

	}

	pub fn set_grave_left(&mut self, On: bool) {

		self.grave_left = On;
		if let Some(R) = &self.running {
			R.shared.set_grave_left(On);
		}

	}

	pub fn set_clip_open(&mut self, On: bool) {
		if let Some(R) = &self.running {
			let Now = R.shared.clock().now_ms();
			R.shared.set_clip_open(On, Now.saturating_add(super::shared::CLIP_LEASE_MS));
		}
	}

	pub fn set_emoji(&mut self, On: bool) {

		self.emoji = On;
		if let Some(R) = &self.running {
			R.shared.set_emoji(On);
		}

	}

	pub fn set_win_e(&mut self, On: bool) {

		self.win_e = On;
		if let Some(R) = &self.running {
			R.shared.set_win_e(On);
		}

	}

	pub fn heartbeat(&mut self, Fullscreen: bool) -> Beat {

		if let Some(R) = &self.running { R.shared.beat(Fullscreen); }
		self.check_hook()

	}

	pub fn check_hook(&mut self) -> Beat {

		let Some(shared) = self.running.as_ref().map(|R| R.shared.clone()) else { return Beat::Idle };
		let Now = self.clock.now_ms();
		let Stalled = self.last_beat.is_some_and(|l| Now.saturating_sub(l) > STALL_MS);
		self.last_beat = Some(Now);
		if self.running.as_ref().is_some_and(|R| R.dispatcher.as_ref().is_none_or(|d| d.is_finished())) {
			shared.delivery_failed();
		}
		let Failures = shared.mask_failures();
		if Failures > self.mask_failures_logged {
			self.mask_failures_logged = Failures;
			log::warn!("keys: the system did not take the mask key {Failures} time(s); Windows' own Start may open as well");
		}
		if self.gave_up {
			let Waited = Now.saturating_sub(self.gave_up_at.unwrap_or(Now));
			if Waited < GIVE_UP_COOLDOWN_MS {
				return Beat::GaveUp;
			}
			log::warn!("keys: the layer was off for {} s after the hook kept getting lost; trying the hook again", Waited / 1000);
			self.gave_up = false;
			self.gave_up_at = None;
			self.installs.clear();
			self.watchdog.clear();
			self.chord_strikes = 0;
			self.unanswered_strikes = 0;
			if let Err(e) = self.install() {
				log::error!("keys: the hook could not be installed after the pause: {e:#}");
			}
			return Beat::Reinstalled(Why::Pause);
		}
		let Actual = read_tracked(self.probe.as_ref());
		self.watch_chord(&shared, Actual);
		let CanaryEvents = self.canary.events();
		let HookEvents = shared.hook_events();
		if CanaryEvents > self.last_canary_events && HookEvents <= self.last_hook_events {
			self.unanswered_strikes = self.unanswered_strikes.saturating_add(1);
		} else {
			self.unanswered_strikes = 0;
		}
		self.last_canary_events = CanaryEvents;
		self.last_hook_events = HookEvents;
		let Why = if !self.feed.running() {
			Some(Why::ThreadEnded)
		} else if Stalled {
			Some(Why::Stall)
		} else if self.probe.front_out_of_reach() {
			self.watchdog.clear();
			None
		} else if self.watchdog.step(shared.believed(), Actual) {
			Some(Why::Disagreement)
		} else if self.unanswered_strikes >= 2 {
			Some(Why::Unanswered)
		} else {
			None
		};
		let Some(Why) = Why else { return Beat::Fine };
		let Counted = !(Why == Why::Disagreement && self.canary_ok && self.unanswered_strikes == 0);
		self.reinstall(Why, Now, &shared, Counted)

	}

	fn watch_chord(&mut self, shared: &Arc<Shared>, Actual: Tracked) {

		if !(shared.chord_held() && !Actual.alt) {
			self.chord_strikes = 0;
			return;
		}
		self.chord_strikes = self.chord_strikes.saturating_add(1);
		if self.chord_strikes == 2 {
			log::warn!("keys: Alt was let go where the hook could not see it; the switcher is closed");
			shared.close_current_chord();
			self.watchdog.clear();
			(self.deliver)(Posted::Lost);
		}

	}

	fn reinstall(&mut self, Why: Why, Now: u64, shared: &Arc<Shared>, Counted: bool) -> Beat {

		self.installs.retain(|(T, _)| Now.saturating_sub(*T) <= WINDOW_MS);
		if Counted && self.installs.iter().filter(|(_, C)| *C).count() >= MAX_REINSTALLS {
			self.gave_up = true;
			self.gave_up_at = Some(Now);
			self.canary.stop();
			self.feed.stop();
			self.unanswered_strikes = 0;
			log::error!("keys: the hook keeps getting lost; the keyboard layer is off for {} minutes (or until the settings are switched off and on again)", GIVE_UP_COOLDOWN_MS / 60_000);
			return Beat::GaveUp;
		}
		if self.installs.last().is_some_and(|(T, _)| Now.saturating_sub(*T) < MIN_GAP_MS) {
			return Beat::Deferred(Why);
		}
		log::warn!("keys: installing the hook again ({})", match Why {
			Why::ThreadEnded => "the hook's thread had ended",
			Why::Stall => "the process was away for a long moment",
			Why::Disagreement if !Counted => "a key changed in a window the hook gets no keys from",
			Why::Disagreement => "the hook stopped seeing the keys",
			Why::Unanswered => "keys were struck that the hook was not called for",
			Why::Pause => "the pause after giving up is over",
		});
		self.feed.stop();
		self.watchdog.clear();
		self.chord_strikes = 0;
		self.unanswered_strikes = 0;
		shared.post(Posted::Lost);
		if let Err(e) = self.install_counted(Counted) {
			log::error!("keys: the hook could not be installed again: {e:#}");
		}
		Beat::Reinstalled(Why)

	}

	fn install(&mut self) -> anyhow::Result<()> {
		self.install_counted(true)
	}

	fn install_counted(&mut self, Counted: bool) -> anyhow::Result<()> {

		let Some(shared) = self.running.as_ref().map(|R| R.shared.clone()) else { return Ok(()) };
		let Now = self.clock.now_ms();
		self.installs.push((Now, Counted));
		self.canary.stop();
		self.canary_ok = false;
		let (l, R) = (self.probe.down(VK_LWIN), self.probe.down(VK_RWIN));
		let (Lalt, Ralt) = (self.probe.down(VK_LMENU), self.probe.down(VK_RMENU));
		let mut Layer = KeyLayer::new(shared.clone(), self.mask.clone(), l, R).with_alt_held(Lalt, Ralt).with_probe(self.probe.clone());
		Layer.seed_locks(self.probe.lock_on(0x14), self.probe.lock_on(0x90));
		shared.set_chord_held(false);
		let _ = shared.take_reset();
		let _ = shared.take_forget_alt();
		shared.set_believed(Tracked { win: l || R, alt: Lalt || Ralt });
		let Counted = shared.clone();
		let Started = self.feed.start_raw(Box::new(move |K| {
			Counted.note_hook_called();
			Layer.on_event(K)
		}));
		match Started {
			Ok(()) => {
				match self.canary.start() {
					Ok(()) => self.canary_ok = true,
					Err(e) => log::warn!("keys: the canary hook could not be installed: {e:#}"),
				}
				self.last_canary_events = self.canary.events();
				self.last_hook_events = shared.hook_events();
				log::info!("keys: hook installed");
				Ok(())
			}
			Err(e) => {
				log::error!("keys: the hook could not be installed: {e:#}");
				Err(e)
			}
		}

	}

	pub fn stop(&mut self) {
		self.stop_because("stopped");
	}

	pub fn stop_because(&mut self, Why: &str) {

		let Some(mut R) = self.running.take() else { return };
		self.canary.stop();
		self.feed.stop();
		R.stop.store(true, std::sync::atomic::Ordering::Release);
		if let Some(d) = R.dispatcher.take() {
			d.thread().unpark();
			let _ = d.join();
		}
		self.gave_up = false;
		self.gave_up_at = None;
		self.last_beat = None;
		log::info!("keys: layer off, hook removed ({Why})");

	}
}

impl<F: KeyFeed> Drop for KeyService<F> {
	fn drop(&mut self) {
		self.stop_because("the service was dropped");
	}
}

fn yn(B: bool) -> &'static str {
	if B { "on" } else { "off" }
}

fn spawn_dispatcher(shared: Arc<Shared>, Stop: Arc<std::sync::atomic::AtomicBool>, Deliver: Deliver, Mask: Arc<dyn MaskSender>) -> Option<JoinHandle<()>> {

	let ForWaker = shared.clone();
	let Handle = std::thread::Builder::new()
		.name("fw-keys-post".into())
		.spawn(move || {
			loop {
				while let Some(P) = shared.dispatch(Mask.as_ref()) {
					Deliver(P);
				}
				if shared.take_lost() {
					Deliver(Posted::Lost);
				}
				if Stop.load(std::sync::atomic::Ordering::Acquire) {
					break;
				}
				std::thread::park();
			}
		})
		.ok()?;
	ForWaker.set_waker(Handle.thread().clone());
	Some(Handle)

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::switcher::hook::{FakeFeed, LLKHF_ALTDOWN, VK_TAB};
	use crate::winkey::fakes::{FakeCanary, FakeMask, FakeProbe, RefusingFeed};
	use crate::winkey::shared::STALE_AFTER_MS;
	use parking_lot::Mutex;

	struct Rig {
		svc: KeyService<FakeFeed>,
		clock: Arc<Clock>,
		mask: Arc<FakeMask>,
		probe: Arc<FakeProbe>,
		canary: Arc<Mutex<FakeCanary>>,
		got: Arc<Mutex<Vec<Posted>>>,
	}

	struct SharedProbe(Arc<FakeProbe>);
	impl KeyProbe for SharedProbe {
		fn down(&self, Vk: u32) -> bool {
			self.0.down(Vk)
		}

		fn front_out_of_reach(&self) -> bool {
			self.0.front_out_of_reach()
		}
	}

	struct SharedCanary(Arc<Mutex<FakeCanary>>);
	impl Canary for SharedCanary {
		fn start(&mut self) -> anyhow::Result<()> {
			self.0.lock().start()
		}
		fn stop(&mut self) {
			self.0.lock().stop()
		}
		fn events(&self) -> u64 {
			self.0.lock().events()
		}
	}

	fn rig_with(LogOnly: bool) -> Rig {

		let clock = Arc::new(Clock::manual());
		clock.set(1_000);
		let Mask = Arc::new(FakeMask::default());
		let Probe = Arc::new(FakeProbe::default());
		let Canary = Arc::new(Mutex::new(FakeCanary::default()));
		let Got: Arc<Mutex<Vec<Posted>>> = Default::default();
		let G = Got.clone();
		let Deliver: Deliver = Arc::new(move |P| G.lock().push(P));
		let Svc = KeyService::new(FakeFeed::default(), Mask.clone(), Box::new(SharedProbe(Probe.clone())), Box::new(SharedCanary(Canary.clone())), Deliver, clock.clone(), LogOnly);
		Rig { svc: Svc, clock, mask: Mask, probe: Probe, canary: Canary, got: Got }

	}

	fn rig() -> Rig {
		rig_with(false)
	}

	fn wait_for(Got: &Arc<Mutex<Vec<Posted>>>, n: usize) -> Vec<Posted> {

		for _ in 0..400 {
			if Got.lock().len() >= n {
				break;
			}
			std::thread::sleep(std::time::Duration::from_millis(5));
		}
		Got.lock().clone()

	}

	#[test]
	fn the_worker_installs_disarmed_and_history_can_become_ready_later() {

		use crate::winkey::machine::{VK_LWIN, VK_V};
		let mut R = rig();
		R.svc.start_disarmed().unwrap();
		let shared = R.svc.shared().unwrap();
		assert!(!shared.emoji_on() && !shared.history_on() && !shared.win_on());
		R.probe.set(VK_LWIN, true);
		for Ready in [false, true, false] {
			shared.set_history(Ready);
			let Feed = R.svc.feed_mut();
			assert!(!Feed.push_raw(VK_LWIN, 0, 0, true));
			assert_eq!(Feed.push_raw(VK_V, 0, 0, true), Ready);
			assert_eq!(Feed.push_raw(VK_V, 0, 0, false), Ready);
			assert!(!Feed.push_raw(VK_LWIN, 0, 0, false));
		}
		wait_for(&R.got, 1);
		assert_eq!(R.mask.sent(), 1);

	}

	#[test]
	fn emoji_can_keep_the_hook_without_taking_start() {

		let mut R = rig();
		R.svc.set_emoji(true);
		R.svc.set_wanted(false, false).unwrap();
		assert!(R.svc.installed());
		let shared = R.svc.shared().unwrap();
		assert!(shared.emoji_on() && !shared.win_on() && !shared.combos_on());
		R.svc.set_emoji(false);
		assert!(!shared.emoji_on());
		R.svc.set_wanted(false, false).unwrap();
		assert!(!R.svc.installed());

	}

	#[test]
	fn nothing_is_installed_until_a_setting_is_on() {

		let mut R = rig();
		assert!(!R.svc.wanted() && !R.svc.installed());
		assert_eq!(R.svc.heartbeat(false), Beat::Idle);
		assert!(R.svc.shared().is_none());

	}

	#[test]
	fn the_hook_goes_in_when_the_first_setting_goes_on_and_out_when_both_are_off() {

		let mut R = rig();
		R.svc.set_wanted(true, false).unwrap();
		assert!(R.svc.installed());
		R.svc.set_wanted(true, true).unwrap();
		assert!(R.svc.installed(), "a second setting changes nothing about the hook");
		R.svc.set_wanted(false, true).unwrap();
		assert!(R.svc.installed(), "one is still on");
		R.svc.set_wanted(false, false).unwrap();
		assert!(!R.svc.installed() && !R.svc.wanted(), "both off: the hook is removed");
		assert!(R.svc.shared().is_none());

	}

	#[test]
	fn stop_removes_the_hook_and_is_safe_twice() {

		let mut R = rig();
		R.svc.set_wanted(false, true).unwrap();
		R.svc.stop();
		assert!(!R.svc.installed());
		R.svc.stop();

	}

	#[test]
	fn dropping_the_service_removes_the_hook() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		let shared = R.svc.shared().unwrap();
		drop(R.svc);
		shared.post(Posted::StartTap);
		std::thread::sleep(std::time::Duration::from_millis(30));
		assert!(R.got.lock().is_empty(), "nothing is delivered after the service is gone");

	}

	#[test]
	fn a_setting_flipping_while_installed_reaches_the_running_layer() {

		let mut R = rig();
		R.svc.set_wanted(false, true).unwrap();
		R.svc.heartbeat(false);
		R.svc.feed_mut().push_raw(VK_LWIN, 0x5B, 0, true);
		R.svc.feed_mut().push_raw(VK_LWIN, 0x5B, 0, false);
		assert_eq!(R.mask.sent(), 0);
		R.svc.set_wanted(true, true).unwrap();
		R.svc.feed_mut().push_raw(VK_LWIN, 0x5B, 0, true);
		R.svc.feed_mut().push_raw(VK_LWIN, 0x5B, 0, false);
		assert_eq!(R.mask.sent(), 1);
		assert_eq!(wait_for(&R.got, 1), vec![Posted::StartTap]);

	}

	#[test]
	fn the_layers_posts_reach_the_interface_through_the_dispatcher_thread() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		R.svc.heartbeat(false);
		let f = R.svc.feed_mut();
		f.push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		assert!(f.push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true));
		f.push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, false);
		f.push_raw(VK_LMENU, 0x38, 0, false);
		let Got = wait_for(&R.got, 2);
		assert_eq!(Got.len(), 2, "{Got:?}");
		assert!(matches!(Got[0], Posted::Chord { effect: crate::switcher::chord::Effect::Open { .. }, .. }));
		assert!(matches!(Got[1], Posted::Chord { effect: crate::switcher::chord::Effect::Choose, .. }));

	}

	#[test]
	fn the_first_beat_is_made_at_install_so_the_layer_does_not_start_out_failing_open() {

		let mut R = rig();
		R.svc.set_wanted(false, true).unwrap();
		let f = R.svc.feed_mut();
		f.push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		assert!(f.push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true));

	}

	#[test]
	fn the_layer_fails_open_when_the_interface_stops_beating() {

		let mut R = rig();
		R.svc.set_wanted(false, true).unwrap();
		R.svc.heartbeat(false);
		R.clock.set(1_000 + STALE_AFTER_MS + 10);
		let f = R.svc.feed_mut();
		f.push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		assert!(!f.push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true), "stuck interface: Alt+Tab is Windows'");

	}

	#[test]
	fn log_only_mode_is_handed_to_the_layer() {

		let mut R = rig_with(true);
		assert!(R.svc.log_only());
		R.svc.set_wanted(true, true).unwrap();
		R.svc.heartbeat(false);
		let f = R.svc.feed_mut();
		f.push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		assert!(!f.push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true));

	}

	#[test]
	fn the_watchdog_needs_two_beats_in_a_row_to_disagree() {

		let mut W = Watchdog::default();
		let Down = Tracked { win: true, alt: false };
		assert!(!W.step(Tracked::default(), Down), "one beat: a key may have gone down a moment ago");
		assert!(W.step(Tracked::default(), Down), "two beats: the hook is not seeing it");
		let mut W = Watchdog::default();
		assert!(!W.step(Tracked::default(), Down));
		assert!(!W.step(Down, Down), "agreement in between clears it");
		assert!(!W.step(Tracked::default(), Down));

	}

	#[test]
	fn a_dead_hook_thread_is_installed_again_and_the_interface_is_told_the_layer_lost_track() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		R.svc.feed_mut().stop();
		R.clock.set(1_000 + MIN_GAP_MS + 10);
		assert_eq!(R.svc.heartbeat(false), Beat::Reinstalled(Why::ThreadEnded));
		assert!(R.svc.installed());
		assert_eq!(wait_for(&R.got, 1), vec![Posted::Lost]);

	}

	#[test]
	fn a_key_held_in_a_window_the_hook_cannot_reach_is_no_lost_hook() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		R.clock.set(1_300);
		assert_eq!(R.svc.heartbeat(false), Beat::Fine);
		R.probe.set_out_of_reach(true);
		R.probe.set(VK_LMENU, true);
		for T in [3_500u64, 3_750, 4_000, 4_250] {
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine, "at {T}");
		}

	}

	#[test]
	fn a_long_stall_installs_the_hook_again() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		R.clock.set(1_100);
		assert_eq!(R.svc.heartbeat(false), Beat::Fine);
		R.clock.set(1_100 + STALL_MS + 5);
		assert_eq!(R.svc.heartbeat(false), Beat::Reinstalled(Why::Stall));

	}

	#[test]
	fn a_keyboard_that_shows_a_held_key_the_hook_never_saw_installs_the_hook_again_at_the_second_beat() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		R.clock.set(1_300);
		assert_eq!(R.svc.heartbeat(false), Beat::Fine);
		R.probe.set(VK_LWIN, true);
		R.clock.set(3_500);
		assert_eq!(R.svc.heartbeat(false), Beat::Fine, "the first disagreement");
		R.clock.set(3_750);
		assert_eq!(R.svc.heartbeat(false), Beat::Reinstalled(Why::Disagreement));
		R.svc.feed_mut().push_raw(VK_LWIN, 0x5B, 0, false);
		assert_eq!(R.mask.sent(), 0);

	}

	#[test]
	fn alt_let_go_in_a_window_no_hook_of_ours_sees_restarts_the_hook_without_counting_toward_giving_up() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		let mut T = 1_000u64 + MIN_GAP_MS;
		for _ in 0..(MAX_REINSTALLS * 3) {
			R.svc.feed_mut().push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
			R.probe.set(VK_LMENU, true);
			T += 250;
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine);
			R.probe.set(VK_LMENU, false);
			T += 250;
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine, "one beat is not yet a verdict");
			T += 250;
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Reinstalled(Why::Disagreement));
			assert!(!R.svc.shared().unwrap().believed().alt, "the fresh layer starts from the keyboard");
			T += MIN_GAP_MS;
		}
		assert!(R.svc.installed(), "never gave up");

	}

	#[test]
	fn a_disagreement_without_the_canary_still_counts_toward_giving_up() {

		let mut R = rig();
		R.canary.lock().refuse();
		R.svc.set_wanted(true, true).unwrap();
		let mut T = 1_000u64;
		let mut GaveUp = false;
		for _ in 0..(MAX_REINSTALLS * 2) {
			R.probe.set(VK_LMENU, true);
			for _ in 0..2 {
				T += 250;
				R.clock.set(T);
				if R.svc.heartbeat(false) == Beat::GaveUp {
					GaveUp = true;
				}
			}
			R.probe.set(VK_LMENU, false);
			for _ in 0..2 {
				T += 250;
				R.clock.set(T);
				if R.svc.heartbeat(false) == Beat::GaveUp {
					GaveUp = true;
				}
			}
			T += MIN_GAP_MS;
		}
		assert!(GaveUp, "with no canary a disagreement may be a dropped hook");

	}

	#[test]
	fn a_key_the_hook_did_see_is_no_disagreement() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		R.svc.heartbeat(false);
		R.svc.feed_mut().push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		R.probe.set(VK_LMENU, true);
		for T in [1_300u64, 1_550, 1_800, 2_050] {
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine);
		}

	}

	#[test]
	fn a_tab_the_hook_swallowed_is_not_compared_with_the_keyboard_so_cycling_does_not_reinstall_the_hook() {

		let mut R = rig();
		R.svc.set_wanted(false, true).unwrap();
		R.svc.heartbeat(false);
		let f = R.svc.feed_mut();
		f.push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		R.probe.set(VK_LMENU, true);
		assert!(R.svc.feed_mut().push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true), "swallowed");
		R.probe.set(VK_TAB, true);
		for T in [1_300u64, 1_550, 1_800, 2_050, 2_300] {
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine, "at {T}");
		}
		let Got = wait_for(&R.got, 1);
		assert_eq!(Got.len(), 1, "only the opening was posted: no Lost, the switcher stays: {Got:?}");

	}

	#[test]
	fn a_chord_left_open_with_alt_up_on_the_keyboard_is_closed_after_two_beats_and_stops_swallowing() {

		let mut R = rig();
		R.svc.set_wanted(false, true).unwrap();
		R.svc.heartbeat(false);
		R.svc.feed_mut().push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		assert!(R.svc.feed_mut().push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true), "opens");
		R.svc.feed_mut().push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, false);
		R.clock.set(1_300);
		assert_eq!(R.svc.heartbeat(false), Beat::Fine);
		assert_eq!(wait_for(&R.got, 1).len(), 1, "one beat is not yet a verdict");
		R.clock.set(1_550);
		assert_eq!(R.svc.heartbeat(false), Beat::Fine);
		let Got = wait_for(&R.got, 2);
		assert_eq!(Got.last(), Some(&Posted::Lost), "{Got:?}");
		assert!(!R.svc.feed_mut().push_raw(0x25, 0x4B, LLKHF_ALTDOWN, true));

	}

	#[test]
	fn closing_a_held_chord_after_a_missed_alt_release_resyncs_believed_alt_without_reinstalling() {

		let mut R = rig();
		R.svc.set_wanted(false, true).unwrap();
		R.svc.heartbeat(false);
		R.svc.feed_mut().push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		R.probe.set(VK_LMENU, true);
		assert!(R.svc.feed_mut().push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true), "opens");
		R.svc.feed_mut().push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, false);
		assert_eq!(wait_for(&R.got, 1).len(), 1);
		R.probe.set(VK_LMENU, false);
		for T in [1_300u64, 1_550, 1_800, 2_050] {
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine, "at {T}");
		}
		assert!(!R.svc.shared().unwrap().believed().alt);
		let Got = wait_for(&R.got, 2);
		assert_eq!(Got.last(), Some(&Posted::Lost), "{Got:?}");
		R.svc.feed_mut().push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		R.probe.set(VK_LMENU, true);
		assert!(R.svc.shared().unwrap().believed().alt);
		for T in [2_300u64, 2_550, 2_800] {
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine, "at {T}");
		}

	}

	#[test]
	fn a_chord_with_alt_really_held_is_never_closed_by_the_beats() {

		let mut R = rig();
		R.svc.set_wanted(false, true).unwrap();
		R.svc.heartbeat(false);
		R.svc.feed_mut().push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		R.probe.set(VK_LMENU, true);
		assert!(R.svc.feed_mut().push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true));
		for T in (1..=8).map(|I| 1_000 + I * 250) {
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine);
		}
		assert!(R.svc.feed_mut().push_raw(0x25, 0x4B, LLKHF_ALTDOWN, true), "still ours: the arrow moves in the switcher");
		std::thread::sleep(std::time::Duration::from_millis(30));
		assert_eq!(R.got.lock().iter().filter(|p| **p == Posted::Lost).count(), 0);

	}

	#[test]
	fn reinstalling_is_limited_in_rate_and_in_number() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		let mut T = 1_000u64;
		R.svc.feed_mut().stop();
		T += 100;
		R.clock.set(T);
		assert!(matches!(R.svc.heartbeat(false), Beat::Deferred(Why::ThreadEnded)), "less than the minimum gap since the install");
		let mut Reinstalled = 0;
		for _ in 0..20 {
			T += MIN_GAP_MS + 100;
			R.clock.set(T);
			R.svc.feed_mut().stop();
			match R.svc.heartbeat(false) {
				Beat::Reinstalled(_) => Reinstalled += 1,
				Beat::GaveUp => break,
				Other => panic!("{Other:?}"),
			}
		}
		assert!(Reinstalled < MAX_REINSTALLS, "{Reinstalled}");
		assert_eq!(R.svc.heartbeat(false), Beat::GaveUp);
		assert!(!R.svc.feed_mut().running(), "gave up: the hook is out and stays out");
		R.svc.set_wanted(false, false).unwrap();
		R.svc.set_wanted(true, false).unwrap();
		assert!(R.svc.installed());

	}

	#[test]
	fn a_hook_that_cannot_be_installed_is_reported_and_tried_again_at_the_beats_within_the_limits() {

		let clock = Arc::new(Clock::manual());
		clock.set(500);
		let Got: Arc<Mutex<Vec<Posted>>> = Default::default();
		let G = Got.clone();
		let Deliver: Deliver = Arc::new(move |P| G.lock().push(P));
		let mut Svc = KeyService::new(RefusingFeed::default(), Arc::new(FakeMask::default()), Box::new(SharedProbe(Arc::new(FakeProbe::default()))), Box::new(FakeCanary::default()), Deliver, clock.clone(), false);
		assert!(Svc.set_wanted(true, true).is_err());
		assert!(Svc.wanted() && !Svc.installed());
		clock.set(500 + MIN_GAP_MS + 1);
		assert_eq!(Svc.heartbeat(false), Beat::Reinstalled(Why::ThreadEnded));
		assert_eq!(Svc.feed_mut().attempts, 2);
		Svc.stop();

	}

	#[test]
	fn after_giving_up_the_layer_comes_back_by_itself_when_the_pause_is_over() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		let mut T = 1_000u64;
		for _ in 0..20 {
			T += MIN_GAP_MS + 100;
			R.clock.set(T);
			R.svc.feed_mut().stop();
			if R.svc.heartbeat(false) == Beat::GaveUp {
				break;
			}
		}
		assert!(!R.svc.feed_mut().running(), "gave up: the hook is out");
		let GaveUpAt = T;
		for Dt in [250, 5_000, 120_000, GIVE_UP_COOLDOWN_MS - 1] {
			R.clock.set(GaveUpAt + Dt);
			assert_eq!(R.svc.heartbeat(false), Beat::GaveUp, "dt = {Dt}");
			assert!(!R.svc.feed_mut().running());
		}
		R.clock.set(GaveUpAt + GIVE_UP_COOLDOWN_MS);
		assert_eq!(R.svc.heartbeat(false), Beat::Reinstalled(Why::Pause));
		assert!(R.svc.feed_mut().running() && R.svc.installed());
		R.clock.set(GaveUpAt + GIVE_UP_COOLDOWN_MS + 250);
		assert_eq!(R.svc.heartbeat(false), Beat::Fine);

	}

	#[test]
	fn a_layer_that_is_lost_again_after_the_pause_gives_up_again_for_another_pause() {

		let mut R = rig();
		R.svc.set_wanted(true, false).unwrap();
		let mut T = 1_000u64;
		let mut GaveUp = 0;
		for _ in 0..60 {
			T += MIN_GAP_MS + 100;
			R.clock.set(T);
			R.svc.feed_mut().stop();
			if R.svc.heartbeat(false) == Beat::GaveUp {
				GaveUp += 1;
				if GaveUp == 2 {
					break;
				}
				T += GIVE_UP_COOLDOWN_MS;
			}
		}
		assert_eq!(GaveUp, 2);

	}

	#[test]
	fn the_chords_setting_reaches_a_running_layer_and_one_that_starts_later() {

		let mut R = rig();
		R.svc.set_combos(true);
		R.svc.set_wanted(true, false).unwrap();
		assert!(R.svc.shared().unwrap().combos_on(), "remembered from before the layer started");
		R.svc.set_combos(false);
		assert!(!R.svc.shared().unwrap().combos_on(), "applied to the running layer");
		R.svc.set_wanted(false, false).unwrap();
		R.svc.set_combos(true);
		R.svc.set_wanted(true, false).unwrap();
		assert!(R.svc.shared().unwrap().combos_on());

	}

	#[test]
	fn keys_the_hook_was_not_called_for_install_the_hook_again_without_a_held_key() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		assert!(R.svc.installed());
		assert_eq!(R.canary.lock().started(), 1, "the canary went in with the hook");
		R.svc.heartbeat(false);
		R.canary.lock().advance();
		R.clock.set(3_500);
		assert_eq!(R.svc.heartbeat(false), Beat::Fine, "one beat of unanswered keys is not yet a verdict");
		R.canary.lock().advance();
		R.clock.set(3_750);
		assert_eq!(R.svc.heartbeat(false), Beat::Reinstalled(Why::Unanswered));
		assert!(R.svc.installed());
		assert_eq!(R.canary.lock().started(), 2);
		assert_eq!(R.canary.lock().stopped(), 2);

	}

	#[test]
	fn keys_the_hook_was_also_called_for_are_no_signal() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		R.svc.heartbeat(false);
		for T in [3_500u64, 3_750] {
			R.canary.lock().advance();
			R.svc.shared().unwrap().note_hook_called();
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine, "at {T}");
		}

	}

	#[test]
	fn beats_without_keystrokes_install_nothing() {

		let mut R = rig();
		R.svc.set_wanted(true, true).unwrap();
		for T in [3_500u64, 3_750, 4_000, 4_250] {
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine, "at {T}");
		}
		assert_eq!(R.canary.lock().started(), 1, "the canary was not churned while the keyboard was quiet");

	}

	#[test]
	fn reinstalling_while_a_chord_was_held_clears_stale_chord_state_so_no_phantom_lost_fires() {

		let mut R = rig();
		R.svc.set_wanted(false, true).unwrap();
		R.svc.heartbeat(false);
		R.svc.feed_mut().push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		R.probe.set(VK_LMENU, true);
		assert!(R.svc.feed_mut().push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true));
		assert!(R.svc.shared().unwrap().chord_held());
		let _ = wait_for(&R.got, 1);
		R.got.lock().clear();
		R.probe.set(VK_LMENU, false);
		R.svc.feed_mut().stop();
		R.clock.set(1_000 + MIN_GAP_MS + 10);
		assert_eq!(R.svc.heartbeat(false), Beat::Reinstalled(Why::ThreadEnded));
		assert!(!R.svc.shared().unwrap().chord_held(), "fresh layer starts with chord closed");
		let _ = wait_for(&R.got, 1);
		R.got.lock().clear();
		for T in [3_500u64, 3_750, 4_000] {
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine, "at {T}");
		}
		std::thread::sleep(std::time::Duration::from_millis(25));
		assert!(R.got.lock().is_empty(), "unexpected phantom posts: {:?}", R.got.lock());

	}

	#[test]
	fn reinstalling_while_alt_is_held_seeds_alt_so_releasing_it_does_not_loop_reinstalls() {

		let mut R = rig();
		R.svc.set_wanted(false, true).unwrap();
		R.svc.heartbeat(false);
		R.probe.set(VK_LMENU, true);
		R.svc.feed_mut().stop();
		R.clock.set(1_000 + MIN_GAP_MS + 10);
		assert_eq!(R.svc.heartbeat(false), Beat::Reinstalled(Why::ThreadEnded));
		assert!(R.svc.shared().unwrap().believed().alt);
		R.probe.set(VK_LMENU, false);
		R.svc.feed_mut().push_raw(VK_LMENU, 0x38, 0, false);
		assert!(!R.svc.shared().unwrap().believed().alt);
		for T in [5_500u64, 5_750, 6_000] {
			R.clock.set(T);
			assert_eq!(R.svc.heartbeat(false), Beat::Fine, "at {T}");
		}

	}

	#[test]
	fn the_service_never_asks_for_the_real_hook_in_tests() {

		let Svc = KeyService::system(Arc::new(|_: Posted| {}), true);
		assert!(!Svc.installed() && !Svc.wanted());

	}

}

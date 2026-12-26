use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use parking_lot::Mutex;

use super::model::IconBitmap;
use super::traits::{Broadcast, Clock, IconPixels, OwnerSend, Raw, Relay, Relayed, TrayWindow};
use crate::tray_wire::forward::{Method, Outcome};

pub type CallLog = Arc<Mutex<Vec<String>>>;

pub fn new_log() -> CallLog {
	Arc::new(Mutex::new(Vec::new()))
}

#[derive(Default)]
struct OwnersInner {
	windows: HashMap<isize, u32>,
	exes: HashMap<u32, String>,
	log: Vec<String>,
	sent: Vec<(isize, u32, usize, isize)>,
	fail_after: Option<usize>,
	sends: usize,
}

#[derive(Clone, Default)]
pub struct FakeOwners {
	inner: Arc<Mutex<OwnersInner>>,
}

impl FakeOwners {
	pub fn new() -> FakeOwners {
		FakeOwners::default()
	}

	pub fn add_window(&self, Hwnd: isize, Pid: u32) {
		self.inner.lock().windows.insert(Hwnd, Pid);
	}

	pub fn remove_window(&self, Hwnd: isize) {
		self.inner.lock().windows.remove(&Hwnd);
	}

	pub fn set_exe(&self, Pid: u32, Exe: &str) {
		self.inner.lock().exes.insert(Pid, Exe.to_string());
	}

	pub fn fail_sends_after(&self, N: usize) {
		self.inner.lock().fail_after = Some(N);
	}

	pub fn log(&self) -> Vec<String> {
		self.inner.lock().log.clone()
	}

	pub fn sent(&self) -> Vec<(isize, u32, usize, isize)> {
		self.inner.lock().sent.clone()
	}
}

impl OwnerSend for FakeOwners {
	fn is_window(&self, Hwnd: isize) -> bool {
		self.inner.lock().windows.contains_key(&Hwnd)
	}

	fn owner_pid(&self, Hwnd: isize) -> Option<u32> {
		self.inner.lock().windows.get(&Hwnd).copied()
	}

	fn owner_exe(&self, Pid: u32) -> Option<String> {
		self.inner.lock().exes.get(&Pid).cloned()
	}

	fn allow_foreground(&self, Pid: u32) {
		self.inner.lock().log.push(format!("allow_foreground {Pid}"));
	}

	fn send_notify(&self, Hwnd: isize, Msg: u32, Wparam: usize, Lparam: isize) -> bool {

		let mut G = self.inner.lock();
		if G.fail_after.is_some_and(|N| G.sends >= N) {
			return false;
		}
		G.sends += 1;
		G.log.push(format!("send {Hwnd:#x} {Msg:#x} {Wparam:#x} {Lparam:#x}"));
		G.sent.push((Hwnd, Msg, Wparam, Lparam));
		true

	}
}

#[derive(Clone)]
pub struct FakePixels {
	pictures: Arc<Mutex<HashMap<isize, IconBitmap>>>,
	reads: Arc<Mutex<Vec<isize>>>,
	log: Option<CallLog>,
}

impl FakePixels {
	pub fn new() -> FakePixels {
		FakePixels { pictures: Default::default(), reads: Default::default(), log: None }
	}

	pub fn with_log(Log: CallLog) -> FakePixels {
		FakePixels { log: Some(Log), ..FakePixels::new() }
	}

	pub fn set(&self, Hicon: isize, W: u32, H: u32, Fill: u8) {
		self.pictures.lock().insert(Hicon, IconBitmap::new(W, H, vec![Fill; (W * H * 4) as usize]).expect("a fake picture within bounds"));
	}

	pub fn reads(&self) -> Vec<isize> {
		self.reads.lock().clone()
	}
}

impl Default for FakePixels {
	fn default() -> Self {
		FakePixels::new()
	}
}

impl IconPixels for FakePixels {
	fn read(&self, Hicon: isize) -> Option<IconBitmap> {

		self.reads.lock().push(Hicon);
		if let Some(L) = &self.log {
			L.lock().push(format!("pixels {Hicon:#x}"));
		}
		self.pictures.lock().get(&Hicon).cloned()

	}
}

pub struct FakeRelay {
	pub log: Option<CallLog>,
	target: Mutex<Option<isize>>,
	outcome: Mutex<Outcome>,
	relayed: Mutex<Vec<(Raw, Method)>>,
	#[allow(clippy::type_complexity)]
	hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
	invalidated: AtomicUsize,
}

impl FakeRelay {
	pub fn new(Target: Option<isize>, Outcome: Outcome) -> FakeRelay {
		FakeRelay { log: None, target: Mutex::new(Target), outcome: Mutex::new(Outcome), relayed: Mutex::new(Vec::new()), hook: Mutex::new(None), invalidated: AtomicUsize::new(0) }
	}

	pub fn with_log(mut self, Log: CallLog) -> FakeRelay {

		self.log = Some(Log);
		self

	}

	pub fn set_target(&self, t: Option<isize>) {
		*self.target.lock() = t;
	}

	pub fn set_outcome(&self, O: Outcome) {
		*self.outcome.lock() = O;
	}

	pub fn set_hook(&self, F: Arc<dyn Fn() + Send + Sync>) {
		*self.hook.lock() = Some(F);
	}

	pub fn relayed(&self) -> Vec<(Raw, Method)> {
		self.relayed.lock().clone()
	}

	pub fn invalidations(&self) -> usize {
		self.invalidated.load(Ordering::SeqCst)
	}
}

impl Relay for FakeRelay {
	fn relay(&self, raw: Raw, Method: Method) -> Relayed {

		if let Some(L) = &self.log {
			L.lock().push("relay".to_string());
		}
		self.relayed.lock().push((raw, Method));
		let Hook = self.hook.lock().clone();
		if let Some(H) = Hook {
			H();
		}
		if self.target.lock().is_none() {
			return Relayed::NoTarget;
		}
		Relayed::Done(*self.outcome.lock())

	}

	fn target(&self) -> Option<isize> {
		*self.target.lock()
	}

	fn invalidate(&self) {
		self.invalidated.fetch_add(1, Ordering::SeqCst);
	}

	fn set_self(&self, _hwnd: isize) {}
}

impl<T: Relay + ?Sized> Relay for Arc<T> {
	fn relay(&self, raw: Raw, Method: Method) -> Relayed {
		(**self).relay(raw, Method)
	}
	fn target(&self) -> Option<isize> {
		(**self).target()
	}
	fn invalidate(&self) {
		(**self).invalidate()
	}
	fn set_self(&self, Hwnd: isize) {
		(**self).set_self(Hwnd)
	}
}

#[derive(Clone)]
pub struct FakeWindow {
	pub log: CallLog,
	state: Arc<Mutex<WindowState>>,
}

struct WindowState {
	exists: bool,
	first: bool,
	fail_create: bool,
}

impl FakeWindow {
	pub fn new(Log: CallLog) -> FakeWindow {
		FakeWindow { log: Log, state: Arc::new(Mutex::new(WindowState { exists: false, first: true, fail_create: false })) }
	}

	pub fn set_first(&self, First: bool) {
		self.state.lock().first = First;
	}

	pub fn fail_create(&self) {
		self.state.lock().fail_create = true;
	}

	pub fn exists(&self) -> bool {
		self.state.lock().exists
	}
}

impl TrayWindow for FakeWindow {
	fn create(&mut self) -> Result<(), String> {

		let mut S = self.state.lock();
		if S.fail_create {
			return Err("fake: cannot create".into());
		}
		S.exists = true;
		self.log.lock().push("window created".into());
		Ok(())

	}

	fn destroy(&mut self) {

		let mut S = self.state.lock();
		if S.exists {
			S.exists = false;
			self.log.lock().push("window destroyed".into());
		}

	}

	fn is_first(&mut self) -> bool {

		let S = self.state.lock();
		S.exists && S.first

	}

	fn raise(&mut self) {

		self.state.lock().first = true;
		self.log.lock().push("window raised".into());

	}

	fn mirror(&mut self, ExplorerTray: Option<isize>) {
		self.log.lock().push(format!("window mirrored {ExplorerTray:?}"));
	}

	fn hwnd(&self) -> Option<isize> {
		self.state.lock().exists.then_some(0x1000)
	}
}

pub struct FakeBroadcast {
	pub log: CallLog,
}

impl Broadcast for FakeBroadcast {
	fn taskbar_created(&mut self) {
		self.log.lock().push("broadcast TaskbarCreated".into());
	}
}

#[derive(Default)]
pub struct ManualClock(pub AtomicU64);

impl Clock for ManualClock {
	fn now_ms(&self) -> u64 {
		self.0.load(Ordering::SeqCst)
	}
}

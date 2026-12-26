use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::machine::{Message, Millis};
use crate::statefile::{ShellStateFile, WorkAreaRec};
use crate::sys::{Clock, Hotkey, HostLaunch, HostLink, PidWait, Processes, Registry, Session, StateStore, Sys, TaskbarVisibility, Ui, Wait, WorkAreas};
use crate::tbfakes::{Desktop, set_visible};
use crate::tbmodel::{self, HideRecord};

pub type Rec = Rc<RefCell<Vec<String>>>;

pub fn new_rec() -> Rec {
	Rc::new(RefCell::new(Vec::new()))
}

#[derive(Clone)]
pub struct FakeClock(pub Rc<Cell<Millis>>);

impl Clock for FakeClock {
	fn now_ms(&self) -> Millis {
		self.0.get()
	}
}

pub struct MemRegistry {
	pub shell: Option<String>,
	pub policy: Option<u32>,
	pub fail_delete: bool,
	rec: Rec,
}

impl MemRegistry {
	pub fn new(Shell: Option<&str>, Rec: Rec) -> MemRegistry {
		MemRegistry { shell: Shell.map(str::to_owned), policy: None, fail_delete: false, rec: Rec }
	}
}

impl Registry for MemRegistry {
	fn read_shell_value(&mut self) -> Result<Option<String>, String> {
		Ok(self.shell.clone())
	}
	fn read_override_policy(&mut self) -> Result<Option<u32>, String> {
		Ok(self.policy)
	}
	fn delete_shell_value(&mut self) -> Result<bool, String> {

		self.rec.borrow_mut().push("registry.delete_shell_value".into());
		if self.fail_delete {
			return Err("access denied".into());
		}
		Ok(self.shell.take().is_some())

	}
}

pub struct ScriptProcs {
	pub waits: VecDeque<(Millis, Wait)>,
	pub pid_waits: VecDeque<(Millis, PidWait)>,
	pub spawn: VecDeque<Result<u32, String>>,
	pub explorer_start: VecDeque<bool>,
	pub explorer_up: VecDeque<bool>,
	pub hung: VecDeque<bool>,
	pub self_test: bool,
	pub explorer_is_shell: bool,
	pub last_pid: u32,
	pub start_times: Vec<(u32, u64)>,
	rec: Rec,
	clock: Rc<Cell<Millis>>,
}

impl ScriptProcs {
	pub fn new(Rec: Rec, clock: Rc<Cell<Millis>>) -> ScriptProcs {
		ScriptProcs {
			waits: VecDeque::new(),
			pid_waits: VecDeque::new(),
			spawn: VecDeque::new(),
			explorer_start: VecDeque::new(),
			explorer_up: VecDeque::new(),
			hung: VecDeque::new(),
			self_test: true,
			explorer_is_shell: false,
			last_pid: 100,
			start_times: Vec::new(),
			rec: Rec,
			clock,
		}
	}
}

impl Processes for ScriptProcs {
	fn spawn_host(&mut self, Launch: &HostLaunch) -> Result<u32, String> {

		self.rec.borrow_mut().push(format!("procs.spawn_host {}", Launch.exe.display()));
		match self.spawn.pop_front() {
			Some(R) => R,
			None => {
				self.last_pid += 1;
				Ok(self.last_pid)
			}
		}

	}
	fn wait(&mut self, _extra: isize, _timeout_ms: Option<Millis>) -> Wait {

		let (Adv, W) = self.waits.pop_front().expect("test script ran out of waits");
		self.clock.set(self.clock.get() + Adv);
		W

	}
	fn wait_pid(&mut self, Pid: u32, _extra: isize, TimeoutMs: Option<Millis>) -> PidWait {

		if Pid == 0 {
			self.clock.set(self.clock.get() + TimeoutMs.unwrap_or(0));
			return PidWait::Timeout;
		}
		match self.pid_waits.pop_front() {
			Some((Adv, R)) => {
				self.clock.set(self.clock.get() + Adv);
				R
			}
			None => PidWait::Gone,
		}

	}
	fn start_time(&mut self, Pid: u32) -> Option<u64> {
		self.start_times.iter().find(|(P, _)| *P == Pid).map(|(_, T)| *T)
	}
	fn host_hung(&mut self) -> bool {
		self.hung.pop_front().unwrap_or(false)
	}
	fn kill_host(&mut self) {
		self.rec.borrow_mut().push("procs.kill_host".into());
	}
	fn adopt_host(&mut self, Pid: u32, _image: &std::path::Path) {
		self.rec.borrow_mut().push(format!("procs.adopt_host {Pid}"));
	}
	fn explorer_owns_shell_window(&mut self) -> bool {

		self.rec.borrow_mut().push("procs.explorer_owns_shell_window".into());
		self.explorer_is_shell

	}
	fn host_self_test(&mut self, _launch: &HostLaunch) -> bool {

		self.rec.borrow_mut().push("procs.host_self_test".into());
		self.self_test

	}
	fn start_explorer(&mut self) -> Result<(), String> {

		self.rec.borrow_mut().push("procs.start_explorer".into());
		if self.explorer_start.pop_front().unwrap_or(true) { Ok(()) } else { Err("cannot start".into()) }

	}
	fn explorer_shell_up(&mut self, WaitMs: Millis) -> bool {

		let Up = self.explorer_up.pop_front().unwrap_or(true);
		self.rec.borrow_mut().push(format!("procs.explorer_shell_up({WaitMs}) -> {Up}"));
		Up

	}
}

pub struct FakeHotkey {
	pub arm_ok: bool,
	pub pressed: VecDeque<bool>,
	rec: Rec,
}

impl FakeHotkey {
	pub fn new(Rec: Rec) -> FakeHotkey {
		FakeHotkey { arm_ok: true, pressed: VecDeque::new(), rec: Rec }
	}
}

impl Hotkey for FakeHotkey {
	fn arm(&mut self) -> Result<(), String> {

		self.rec.borrow_mut().push("hotkey.arm".into());
		if self.arm_ok { Ok(()) } else { Err("taken".into()) }

	}
	fn waitable(&self) -> isize {
		0
	}
	fn take_pressed(&mut self) -> bool {
		self.pressed.pop_front().unwrap_or(false)
	}
}

pub struct NoHotkey;

impl Hotkey for NoHotkey {
	fn arm(&mut self) -> Result<(), String> {
		Ok(())
	}
	fn waitable(&self) -> isize {
		0
	}
	fn take_pressed(&mut self) -> bool {
		false
	}
}

pub struct FakeSession {
	pub safe_mode: bool,
	pub shift: bool,
	pub build: Option<String>,
	pub delegate_ok: bool,
	pub guard_claimed: bool,
	pub ending: VecDeque<bool>,
	pub ready_event_ok: bool,
	rec: Rec,
}

impl FakeSession {
	pub fn new(Rec: Rec) -> FakeSession {
		FakeSession { safe_mode: false, shift: false, build: Some("26300.9974".into()), delegate_ok: false, guard_claimed: true, ending: VecDeque::new(), ready_event_ok: true, rec: Rec }
	}
}

impl Session for FakeSession {
	fn safe_mode(&mut self) -> bool {
		self.safe_mode
	}
	fn shift_held(&mut self) -> bool {
		self.shift
	}
	fn build(&mut self) -> Option<String> {
		self.build.clone()
	}
	fn create_shell_ready_event(&mut self) -> Result<(), String> {

		self.rec.borrow_mut().push("session.create_shell_ready_event".into());
		if self.ready_event_ok { Ok(()) } else { Err("denied".into()) }

	}
	fn signal_shell_ready(&mut self) -> Result<(), String> {

		self.rec.borrow_mut().push("session.signal_shell_ready".into());
		Ok(())

	}
	fn release_identity(&mut self) {
		self.rec.borrow_mut().push("session.release_identity".into());
	}
	fn signal_running_guard_panic(&mut self) -> bool {

		self.rec.borrow_mut().push("session.signal_running_guard_panic".into());
		self.delegate_ok

	}
	fn claim_guard_instance(&mut self) -> bool {

		self.rec.borrow_mut().push("session.claim_guard_instance".into());
		self.guard_claimed

	}
	fn session_ending(&mut self) -> bool {
		self.ending.pop_front().unwrap_or(false)
	}
}

pub struct NullWorkAreas {
	pub fail: bool,
	pub restored: Vec<Vec<WorkAreaRec>>,
	rec: Rec,
}

impl NullWorkAreas {
	pub fn new(Rec: Rec) -> NullWorkAreas {
		NullWorkAreas { fail: false, restored: Vec::new(), rec: Rec }
	}
}

impl WorkAreas for NullWorkAreas {
	fn restore(&mut self, Saved: &[WorkAreaRec]) -> Result<(), String> {

		self.rec.borrow_mut().push("workarea.restore".into());
		self.restored.push(Saved.to_vec());
		if self.fail { Err("busy".into()) } else { Ok(()) }

	}
}

pub struct NullTaskbar {
	pub results: VecDeque<Result<usize, String>>,
	pub desktop: Option<Desktop>,
	rec: Rec,
}

impl NullTaskbar {
	pub fn new(Rec: Rec) -> NullTaskbar {
		NullTaskbar { results: VecDeque::new(), desktop: None, rec: Rec }
	}
}

impl TaskbarVisibility for NullTaskbar {
	fn show_windows_taskbar(&mut self) -> Result<usize, String> {

		self.rec.borrow_mut().push("taskbar.show".into());
		if let (Some(D), None) = (&self.desktop, self.results.front()) {
			let Live = D.borrow().clone();
			let Targets = tbmodel::plan_sweep(&Live);
			for T in &Targets {
				set_visible(D, T, true)?;
			}
			return Ok(Live.iter().filter(|W| tbmodel::is_taskbar_class(&W.class)).count());
		}
		self.results.pop_front().unwrap_or(Ok(1))

	}
	fn show_recorded(&mut self, Rec: &HideRecord) -> Result<usize, String> {

		self.rec.borrow_mut().push("taskbar.show_recorded".into());
		if let Some(R) = self.results.pop_front() {
			return R;
		}
		let Some(D) = &self.desktop else { return Ok(Rec.windows.len()) };
		let Live = D.borrow().clone();
		let Plan = tbmodel::plan_restore(Rec, &Live);
		for T in &Plan.show {
			set_visible(D, T, true)?;
		}
		Ok(Plan.restored_count())

	}
}

pub struct FakeLink {
	pub arm_ok: bool,
	pub confirm_ok: bool,
	pub done_handle: isize,
	rec: Rec,
}

impl FakeLink {
	pub fn new(Rec: Rec) -> FakeLink {
		FakeLink { arm_ok: true, confirm_ok: true, done_handle: 77, rec: Rec }
	}
}

impl HostLink for FakeLink {
	fn arm(&mut self) -> Result<(), String> {

		self.rec.borrow_mut().push("link.arm".into());
		if self.arm_ok { Ok(()) } else { Err("no such event".into()) }

	}
	fn done_waitable(&self) -> isize {
		self.done_handle
	}
	fn confirm_ready(&mut self) -> Result<(), String> {

		self.rec.borrow_mut().push("link.confirm_ready".into());
		if self.confirm_ok { Ok(()) } else { Err("denied".into()) }

	}
}

pub struct MemStore {
	pub file: ShellStateFile,
	pub saves: usize,
}

impl MemStore {
	pub fn new(File: ShellStateFile) -> MemStore {
		MemStore { file: File, saves: 0 }
	}
}

impl StateStore for MemStore {
	fn load(&mut self) -> ShellStateFile {
		self.file.clone()
	}
	fn save(&mut self, File: &ShellStateFile) -> Result<(), String> {

		if !File.writable {
			return Err("newer version".into());
		}
		self.saves += 1;
		self.file = File.clone();
		Ok(())

	}
}

#[derive(Default)]
pub struct FakeUi {
	pub messages: Vec<Message>,
}

impl Ui for FakeUi {
	fn message(&mut self, M: Message) {
		self.messages.push(M);
	}
}

pub struct World {
	pub rec: Rec,
	pub time: Rc<Cell<Millis>>,
	pub clock: FakeClock,
	pub registry: MemRegistry,
	pub procs: ScriptProcs,
	pub hotkey: FakeHotkey,
	pub session: FakeSession,
	pub workarea: NullWorkAreas,
	pub taskbar: NullTaskbar,
	pub store: MemStore,
	pub ui: FakeUi,
}

impl World {
	pub fn new(Start: Millis) -> World {

		let Rec = new_rec();
		let Time = Rc::new(Cell::new(Start));
		World {
			clock: FakeClock(Time.clone()),
			registry: MemRegistry::new(Some("C:\\guard\\guard.exe"), Rec.clone()),
			procs: ScriptProcs::new(Rec.clone(), Time.clone()),
			hotkey: FakeHotkey::new(Rec.clone()),
			session: FakeSession::new(Rec.clone()),
			workarea: NullWorkAreas::new(Rec.clone()),
			taskbar: NullTaskbar::new(Rec.clone()),
			store: MemStore::new(ShellStateFile::empty()),
			ui: FakeUi::default(),
			rec: Rec,
			time: Time,
		}

	}

	pub fn sys(&mut self) -> Sys<'_> {
		Sys {
			clock: &self.clock,
			registry: &mut self.registry,
			procs: &mut self.procs,
			hotkey: &mut self.hotkey,
			session: &mut self.session,
			workarea: &mut self.workarea,
			taskbar: &mut self.taskbar,
			store: &mut self.store,
			ui: &mut self.ui,
		}
	}

	pub fn calls(&self) -> Vec<String> {
		self.rec.borrow().clone()
	}

	pub fn pos(&self, Prefix: &str) -> Option<usize> {
		self.rec.borrow().iter().position(|C| C.starts_with(Prefix))
	}
}

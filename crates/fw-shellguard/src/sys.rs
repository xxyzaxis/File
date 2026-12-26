use std::path::{Path, PathBuf};

use crate::machine::{Message, Millis};
use crate::statefile::{ShellStateFile, WorkAreaRec};
use crate::tbmodel::HideRecord;

pub trait Clock {
	fn now_ms(&self) -> Millis;
}

pub trait Registry {
	fn read_shell_value(&mut self) -> Result<Option<String>, String>;
	fn read_override_policy(&mut self) -> Result<Option<u32>, String>;
	fn delete_shell_value(&mut self) -> Result<bool, String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostLaunch {
	pub exe: PathBuf,
	pub args: Vec<String>,
	pub ready_event: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wait {
	HostExited { pid: u32, code: i32 },
	HostReady,
	Extra,
	Timeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PidWait {
	Gone,
	Extra,
	Timeout,
}

pub trait Processes {
	fn spawn_host(&mut self, Launch: &HostLaunch) -> Result<u32, String>;
	fn wait(&mut self, Extra: isize, TimeoutMs: Option<Millis>) -> Wait;
	fn wait_pid(&mut self, Pid: u32, Extra: isize, TimeoutMs: Option<Millis>) -> PidWait;
	fn start_time(&mut self, _pid: u32) -> Option<u64> {
		None
	}
	fn host_hung(&mut self) -> bool;
	fn kill_host(&mut self);
	fn adopt_host(&mut self, Pid: u32, Image: &Path);
	fn host_self_test(&mut self, Launch: &HostLaunch) -> bool;
	fn start_explorer(&mut self) -> Result<(), String>;
	fn explorer_shell_up(&mut self, WaitMs: Millis) -> bool;
	fn explorer_owns_shell_window(&mut self) -> bool;
}

pub trait Hotkey {
	fn arm(&mut self) -> Result<(), String>;
	fn waitable(&self) -> isize;
	fn take_pressed(&mut self) -> bool;
}

pub trait Session {
	fn safe_mode(&mut self) -> bool;
	fn shift_held(&mut self) -> bool;
	fn build(&mut self) -> Option<String>;
	fn create_shell_ready_event(&mut self) -> Result<(), String>;
	fn signal_shell_ready(&mut self) -> Result<(), String>;
	fn release_identity(&mut self);
	fn signal_running_guard_panic(&mut self) -> bool;
	fn claim_guard_instance(&mut self) -> bool {
		true
	}
	fn session_ending(&mut self) -> bool;
}

pub trait WorkAreas {
	fn restore(&mut self, Saved: &[WorkAreaRec]) -> Result<(), String>;
}

pub trait TaskbarVisibility {
	fn show_windows_taskbar(&mut self) -> Result<usize, String>;
	fn show_recorded(&mut self, Rec: &HideRecord) -> Result<usize, String>;
}

pub trait HostLink {
	fn arm(&mut self) -> Result<(), String>;
	fn done_waitable(&self) -> isize;
	fn confirm_ready(&mut self) -> Result<(), String>;
}

pub trait StateStore {
	fn load(&mut self) -> ShellStateFile;
	fn save(&mut self, File: &ShellStateFile) -> Result<(), String>;
}

pub trait Ui {
	fn message(&mut self, M: Message);
}

pub struct Sys<'a> {
	pub clock: &'a dyn Clock,
	pub registry: &'a mut dyn Registry,
	pub procs: &'a mut dyn Processes,
	pub hotkey: &'a mut dyn Hotkey,
	pub session: &'a mut dyn Session,
	pub workarea: &'a mut dyn WorkAreas,
	pub taskbar: &'a mut dyn TaskbarVisibility,
	pub store: &'a mut dyn StateStore,
	pub ui: &'a mut dyn Ui,
}

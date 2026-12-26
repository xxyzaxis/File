use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{
	CreateEventW, INFINITE, OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
	WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetShellWindow, GetWindowThreadProcessId, IsHungAppWindow, IsWindowVisible, SW_HIDE, ShowWindowAsync};
use windows::core::{BOOL, PCWSTR, PWSTR};

use super::wide;
use crate::machine::Millis;
use crate::sys::{HostLaunch, PidWait, Processes, Wait};

pub struct RealProcesses {
	child: Option<Child>,
	ready: Option<isize>,
	ready_seen: bool,
	explorer_stand_in: Option<PathBuf>,
	explorer_child: Option<Child>,
	explorer_starts: u32,
	adopted: Option<(u32, PathBuf)>,
	no_window: bool,
}

impl RealProcesses {
	pub fn new(ExplorerStandIn: Option<PathBuf>) -> RealProcesses {
		RealProcesses { child: None, ready: None, ready_seen: false, explorer_stand_in: ExplorerStandIn, explorer_child: None, explorer_starts: 0, adopted: None, no_window: false }
	}

	pub fn explorer_starts(&self) -> u32 {
		self.explorer_starts
	}

	pub fn without_windows(mut self) -> RealProcesses {

		self.no_window = true;
		self

	}

	fn close_ready(&mut self) {
		if let Some(H) = self.ready.take() {
			unsafe {
				let _ = CloseHandle(HANDLE(H as *mut _));
			}
		}
	}
}

fn sleep_ms(Ms: Millis) {
	std::thread::sleep(Duration::from_millis(Ms));
}

fn explorer_path() -> PathBuf {

	let Root = std::env::var_os("SystemRoot").filter(|V| !V.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
	Root.join("explorer.exe")

}

fn image_path_of(H: HANDLE) -> Option<PathBuf> {

	let mut Buf = [0u16; 1024];
	let mut Len = Buf.len() as u32;
	unsafe { QueryFullProcessImageNameW(H, PROCESS_NAME_FORMAT(0), PWSTR(Buf.as_mut_ptr()), &mut Len) }.ok()?;
	Some(PathBuf::from(String::from_utf16_lossy(&Buf[..Len as usize])))

}

fn image_name(Pid: u32) -> Option<String> {
	unsafe {
		let H = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid).ok()?;
		let path = image_path_of(H);
		let _ = CloseHandle(H);
		path?.file_name().map(|N| N.to_string_lossy().into_owned())
	}
}

fn same_file(a: &Path, B: &Path) -> bool {
	match (std::fs::canonicalize(a), std::fs::canonicalize(B)) {
		(Ok(X), Ok(Y)) => X.as_os_str().eq_ignore_ascii_case(Y.as_os_str()),
		_ => a.as_os_str().eq_ignore_ascii_case(B.as_os_str()),
	}
}

fn end_process_running(Pid: u32, Image: &Path) -> bool {
	unsafe {
		let Ok(H) = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, Pid) else { return false };
		let Ours = image_path_of(H).is_some_and(|P| same_file(&P, Image));
		if Ours {
			let _ = TerminateProcess(H, 1);
			WaitForSingleObject(H, 3_000);
		}
		let _ = CloseHandle(H);
		Ours
	}
}

fn shell_window_program() -> Option<String> {
	unsafe {
		let Hwnd = GetShellWindow();
		if Hwnd.0.is_null() {
			return None;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
		(Pid != 0).then(|| image_name(Pid)).flatten()
	}
}

pub const STARTUP_MARKERS: [&str; 2] = ["RunStuffHasBeenRun", "StartupHasBeenRun"];

pub fn startup_marker_path(Session: u32, Marker: &str) -> String {
	format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{Session}\{Marker}")
}

pub fn mark_startup_run() -> bool {

	use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_VOLATILE, RegCloseKey, RegCreateKeyExW};
	use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
	let mut Session = 0u32;
	let mut All = true;
	unsafe {
		if ProcessIdToSessionId(std::process::id(), &mut Session).is_err() {
			return false;
		}
		for Marker in STARTUP_MARKERS {
			let path = wide(&startup_marker_path(Session, Marker));
			let mut Key = HKEY::default();
			if RegCreateKeyExW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()), None, PCWSTR::null(), REG_OPTION_VOLATILE, KEY_WRITE, None, &mut Key, None).is_err() {
				All = false;
				continue;
			}
			let _ = RegCloseKey(Key);
		}
	}
	All

}

pub fn start_shell_app_runtime() -> Result<bool, String> {

	if shell_window_program().is_some_and(|N| N.eq_ignore_ascii_case("explorer.exe") || N.eq_ignore_ascii_case("ShellAppRuntime.exe")) {
		return Ok(false);
	}
	let Root = std::env::var_os("SystemRoot").filter(|V| !V.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
	let path = Root.join("System32").join("ShellAppRuntime.exe");
	if !path.is_file() {
		return Ok(false);
	}
	Command::new(&path)
		.stdin(Stdio::null())
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.spawn()
		.map_err(|E| format!("{}: {E}", path.display()))?;
	let Deadline = Instant::now() + Duration::from_secs(5);
	while Instant::now() < Deadline {
		if shell_window_program().is_some_and(|N| N.eq_ignore_ascii_case("ShellAppRuntime.exe")) {
			break;
		}
		std::thread::sleep(Duration::from_millis(50));
	}
	Ok(true)

}

pub fn darken_desktop_colour(Dir: &Path) -> bool {

	use windows::Win32::Foundation::COLORREF;
	use windows::Win32::Graphics::Gdi::{COLOR_BACKGROUND, SetSysColors};
	let Kept = std::fs::read_to_string(Dir.join("desktop-colour.txt")).ok().and_then(|S| {
		let V: Vec<u32> = S.split_whitespace().filter_map(|P| P.parse::<u8>().ok().map(u32::from)).collect();
		(V.len() == 3).then(|| V[0] | V[1] << 8 | V[2] << 16)
	});
	let Index = [COLOR_BACKGROUND.0];
	let Colour = [COLORREF(Kept.unwrap_or(0))];
	unsafe { SetSysColors(1, Index.as_ptr(), Colour.as_ptr()) }.is_ok()

}

pub fn hide_shell_app_runtime_desktop() -> bool {
	unsafe {
		let Hwnd = GetShellWindow();
		if Hwnd.0.is_null() || !IsWindowVisible(Hwnd).as_bool() {
			return false;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
		if Pid == 0 || !image_name(Pid).is_some_and(|N| N.eq_ignore_ascii_case("ShellAppRuntime.exe")) {
			return false;
		}
		ShowWindowAsync(Hwnd, SW_HIDE).as_bool()
	}
}

pub fn end_shell_app_runtime() -> bool {
	unsafe {
		let Hwnd = GetShellWindow();
		if Hwnd.0.is_null() {
			return false;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
		if Pid == 0 || !image_name(Pid).is_some_and(|N| N.eq_ignore_ascii_case("ShellAppRuntime.exe")) {
			return false;
		}
		let Ok(H) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, Pid) else { return false };
		let Ended = TerminateProcess(H, 1).is_ok();
		if Ended {
			let _ = WaitForSingleObject(H, 2000);
		}
		let _ = CloseHandle(H);
		Ended
	}
}

fn explorer_owns_shell_window() -> bool {
	unsafe {
		let Hwnd = GetShellWindow();
		if Hwnd.0.is_null() || !IsWindowVisible(Hwnd).as_bool() {
			return false;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
		Pid != 0 && image_name(Pid).is_some_and(|N| N.eq_ignore_ascii_case("explorer.exe"))
	}
}

struct HungSearch {
	pid: u32,
	hung: bool,
}

unsafe extern "system" fn hung_cb(Hwnd: HWND, Lparam: LPARAM) -> BOOL {

	let S = unsafe { &mut *(Lparam.0 as *mut HungSearch) };
	let mut Pid = 0u32;
	unsafe {
		GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
		if Pid == S.pid && IsWindowVisible(Hwnd).as_bool() && IsHungAppWindow(Hwnd).as_bool() {
			S.hung = true;
			return BOOL(0);
		}
	}
	BOOL(1)

}

fn wait_handles(Handles: &[HANDLE], TimeoutMs: Option<Millis>) -> Option<usize> {

	if Handles.is_empty() {
		sleep_ms(TimeoutMs.unwrap_or(1_000).min(60_000));
		return None;
	}
	let Ms = TimeoutMs.map(|M| M.min(u64::from(u32::MAX - 1)) as u32).unwrap_or(INFINITE);
	let R = unsafe { WaitForMultipleObjects(Handles, false, Ms) };
	if R == WAIT_TIMEOUT {
		return None;
	}
	if R == WAIT_FAILED {
		sleep_ms(100);
		return None;
	}
	let Idx = R.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
	(Idx < Handles.len()).then_some(Idx)

}

impl Processes for RealProcesses {
	fn spawn_host(&mut self, Launch: &HostLaunch) -> Result<u32, String> {

		self.close_ready();
		self.ready_seen = false;
		let Name = wide(&Launch.ready_event);
		let Ev = unsafe { CreateEventW(None, true, false, PCWSTR(Name.as_ptr())) }.map_err(|E| format!("the ready event: {E}"))?;
		self.ready = Some(Ev.0 as isize);
		let mut Cmd = Command::new(&Launch.exe);
		Cmd.args(&Launch.args).env("FOLDWICK_SHELL_READY_EVENT", &Launch.ready_event).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
		if self.no_window {
			Cmd.creation_flags(0x0800_0000u32);
		}
		let child = Cmd.spawn().map_err(|E| format!("{}: {E}", Launch.exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()))?;
		let Pid = child.id();
		self.child = Some(child);
		Ok(Pid)

	}

	fn wait(&mut self, Extra: isize, TimeoutMs: Option<Millis>) -> Wait {

		let mut Handles: Vec<HANDLE> = Vec::new();
		let mut Kinds: Vec<u8> = Vec::new();
		if let Some(C) = &self.child {
			Handles.push(HANDLE(C.as_raw_handle()));
			Kinds.push(0);
		}
		if let (Some(H), false) = (self.ready, self.ready_seen)
			&& self.child.is_some()
		{
			Handles.push(HANDLE(H as *mut _));
			Kinds.push(1);
		}
		if Extra != 0 {
			Handles.push(HANDLE(Extra as *mut _));
			Kinds.push(2);
		}
		match wait_handles(&Handles, TimeoutMs).map(|I| Kinds[I]) {
			Some(0) => {
				let Some(mut child) = self.child.take() else { return Wait::Timeout };
				let Pid = child.id();
				let Code = child.wait().ok().and_then(|S| S.code()).unwrap_or(-1);
				Wait::HostExited { pid: Pid, code: Code }
			}
			Some(1) => {
				self.ready_seen = true;
				Wait::HostReady
			}
			Some(_) => Wait::Extra,
			None => Wait::Timeout,
		}

	}

	fn wait_pid(&mut self, Pid: u32, Extra: isize, TimeoutMs: Option<Millis>) -> PidWait {

		let mut Handles: Vec<HANDLE> = Vec::new();
		let mut ProcHandle = None;
		if Pid != 0 {
			match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, Pid) } {
				Ok(H) => {
					Handles.push(H);
					ProcHandle = Some(H);
				}
				Err(_) => return PidWait::Gone,
			}
		}
		if Extra != 0 {
			Handles.push(HANDLE(Extra as *mut _));
		}
		let Fired = wait_handles(&Handles, TimeoutMs);
		if let Some(H) = ProcHandle {
			unsafe {
				let _ = CloseHandle(H);
			}
		}
		match Fired {
			Some(0) if ProcHandle.is_some() => PidWait::Gone,
			Some(_) => PidWait::Extra,
			None => PidWait::Timeout,
		}

	}

	fn start_time(&mut self, Pid: u32) -> Option<u64> {
		super::tbwin::process_start_time(Pid)
	}

	fn host_hung(&mut self) -> bool {

		let Some(C) = &self.child else { return false };
		let mut S = HungSearch { pid: C.id(), hung: false };
		unsafe {
			let _ = EnumWindows(Some(hung_cb), LPARAM(&mut S as *mut HungSearch as isize));
		}
		S.hung

	}

	fn kill_host(&mut self) {
		if let Some(mut C) = self.child.take() {
			let _ = C.kill();
			let _ = C.wait();
		} else if let Some((Pid, Image)) = self.adopted.take() {
			end_process_running(Pid, &Image);
		}
	}

	fn adopt_host(&mut self, Pid: u32, Image: &Path) {
		if Pid != 0 && Pid != std::process::id() {
			self.adopted = Some((Pid, Image.to_path_buf()));
		}
	}

	fn explorer_owns_shell_window(&mut self) -> bool {
		self.explorer_stand_in.is_none() && explorer_owns_shell_window()
	}

	fn host_self_test(&mut self, Launch: &HostLaunch) -> bool {

		use std::io::Read;
		let mut Magic = [0u8; 2];
		std::fs::File::open(&Launch.exe).and_then(|mut F| F.read_exact(&mut Magic)).is_ok() && &Magic == b"MZ"

	}

	fn start_explorer(&mut self) -> Result<(), String> {

		let path = self.explorer_stand_in.clone().unwrap_or_else(explorer_path);
		if !path.is_file() {
			return Err("the program to start was not found".into());
		}
		if self.explorer_child.as_mut().is_some_and(|C| matches!(C.try_wait(), Ok(None))) {
			return Ok(());
		}
		if self.explorer_stand_in.is_none() && end_shell_app_runtime() {
			eprintln!("foldwick-shellguard: ended ShellAppRuntime, which held the shell window, so Explorer can take the desktop");
		}
		let mut Cmd = Command::new(&path);
		Cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
		if self.no_window {
			Cmd.creation_flags(0x0800_0000u32);
		}
		let child = Cmd.spawn().map_err(|E| E.to_string())?;
		self.explorer_starts += 1;
		self.explorer_child = Some(child);
		Ok(())

	}

	fn explorer_shell_up(&mut self, WaitMs: Millis) -> bool {

		let Started = Instant::now();
		loop {
			let Up = match (&self.explorer_stand_in, self.explorer_child.as_mut()) {
				(Some(_), Some(C)) => matches!(C.try_wait(), Ok(None)),
				(Some(_), None) => false,
				(None, _) => explorer_owns_shell_window(),
			};
			if Up {
				return true;
			}
			if Started.elapsed() >= Duration::from_millis(WaitMs) {
				return false;
			}
			sleep_ms(250);
		}

	}
}

impl Drop for RealProcesses {
	fn drop(&mut self) {
		self.close_ready();
	}
}

#[cfg(test)]
mod startup_mark_tests {
	#[test]
	fn the_mark_is_explorers_key_for_the_session_and_it_is_there_afterwards() {

		assert_eq!(super::startup_marker_path(4, "RunStuffHasBeenRun"), r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\4\RunStuffHasBeenRun");
		assert_eq!(super::startup_marker_path(4, "StartupHasBeenRun"), r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\4\StartupHasBeenRun");
		assert!(super::mark_startup_run());
		let mut Session = 0u32;
		unsafe { windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut Session) }.unwrap();
		for Marker in ["RunStuffHasBeenRun", "StartupHasBeenRun"] {
			let Out = std::process::Command::new("reg").args(["query", &format!(r"HKCU\{}", super::startup_marker_path(Session, Marker))]).output().unwrap();
			assert!(Out.status.success(), "{Marker} is there after the call");
		}

	}
}

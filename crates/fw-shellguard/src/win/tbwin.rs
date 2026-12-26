use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, RECT};
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::{
	EnumWindows, GetClassNameW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, SWP_ASYNCWINDOWPOS, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
	SetWindowPos,
};
use windows::core::{BOOL, PWSTR};

use crate::sys::TaskbarVisibility;
use crate::tbmodel::{self, HideRecord, LiveWindow, Target};

pub fn process_start_time(Pid: u32) -> Option<u64> {
	unsafe {
		let H = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid).ok()?;
		let (mut Created, mut Exited, mut Kernel, mut User) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
		let R = GetProcessTimes(H, &mut Created, &mut Exited, &mut Kernel, &mut User);
		let _ = CloseHandle(H);
		R.ok()?;
		Some((u64::from(Created.dwHighDateTime) << 32) | u64::from(Created.dwLowDateTime))
	}
}

fn windows_explorer_path() -> PathBuf {

	let Root = std::env::var_os("SystemRoot").filter(|V| !V.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
	Root.join("explorer.exe")

}

pub fn runs_windows_explorer(Pid: u32) -> bool {

	let mut Buf = [0u16; 1024];
	let mut Len = Buf.len() as u32;
	let Path = unsafe {
		let Ok(H) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) else { return false };
		let R = QueryFullProcessImageNameW(H, PROCESS_NAME_FORMAT(0), PWSTR(Buf.as_mut_ptr()), &mut Len);
		let _ = CloseHandle(H);
		if R.is_err() {
			return false;
		}
		PathBuf::from(String::from_utf16_lossy(&Buf[..Len as usize]))
	};
	Path.as_os_str().eq_ignore_ascii_case(windows_explorer_path().as_os_str())

}

struct Collect {
	found: Vec<LiveWindow>,
	explorer: HashMap<u32, bool>,
}

unsafe extern "system" fn collect_cb(Hwnd: HWND, Lparam: LPARAM) -> BOOL {

	unsafe {
		let C = &mut *(Lparam.0 as *mut Collect);
		let mut Buf = [0u16; 64];
		let N = GetClassNameW(Hwnd, &mut Buf);
		if N <= 0 {
			return BOOL(1);
		}
		let Class = String::from_utf16_lossy(&Buf[..N as usize]);
		if !tbmodel::is_taskbar_class(&Class) {
			return BOOL(1);
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
		let Explorer = *C.explorer.entry(Pid).or_insert_with(|| Pid != 0 && runs_windows_explorer(Pid));
		let mut R = RECT::default();
		let _ = GetWindowRect(Hwnd, &mut R);
		C.found.push(LiveWindow {
			handle: Hwnd.0 as isize,
			class: Class,
			pid: Pid,
			start: if Pid != 0 { process_start_time(Pid).unwrap_or(0) } else { 0 },
			explorer: Explorer,
			visible: IsWindowVisible(Hwnd).as_bool(),
			rect: [R.left, R.top, R.right, R.bottom],
		});
	}
	BOOL(1)

}

pub fn list_taskbar_windows() -> Result<Vec<LiveWindow>, String> {

	let mut C = Collect { found: Vec::new(), explorer: HashMap::new() };
	unsafe { EnumWindows(Some(collect_cb), LPARAM(&mut C as *mut Collect as isize)) }.map_err(|E| E.to_string())?;
	Ok(C.found)

}

pub fn is_visible(Handle: isize) -> bool {
	unsafe { IsWindowVisible(HWND(Handle as *mut c_void)).as_bool() }
}

pub fn set_visible(T: &Target, Visible: bool) -> Result<(), String> {

	let Hwnd = HWND(T.handle as *mut c_void);
	unsafe {
		let mut Buf = [0u16; 64];
		let N = GetClassNameW(Hwnd, &mut Buf);
		if N <= 0 || String::from_utf16_lossy(&Buf[..N as usize]) != T.class || !tbmodel::is_taskbar_class(&T.class) {
			return Err("the window is not the one that was recorded (class)".into());
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
		if Pid != T.pid || T.start == 0 || process_start_time(Pid) != Some(T.start) {
			return Err("the window is not the one that was recorded (owner)".into());
		}
		let Action = if Visible { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
		SetWindowPos(Hwnd, None, 0, 0, 0, 0, Action | SWP_ASYNCWINDOWPOS | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE).map_err(|E| E.to_string())
	}

}

pub fn wait_visible(Targets: &[Target]) -> usize {

	for _ in 0..10 {
		if Targets.iter().all(|T| is_visible(T.handle)) {
			break;
		}
		std::thread::sleep(std::time::Duration::from_millis(50));
	}
	Targets.iter().filter(|T| !is_visible(T.handle)).count()

}

pub fn wait_hidden(Targets: &[Target]) -> Vec<Target> {

	for _ in 0..10 {
		if Targets.iter().all(|T| !is_visible(T.handle)) {
			break;
		}
		std::thread::sleep(std::time::Duration::from_millis(50));
	}
	Targets.iter().filter(|T| is_visible(T.handle)).cloned().collect()

}

fn show_and_verify(Targets: &[Target]) -> Result<(), String> {

	let mut Failed = 0;
	for T in Targets {
		if set_visible(T, true).is_err() {
			Failed += 1;
		}
	}
	let Hidden = wait_visible(Targets);
	if Failed > 0 || Hidden > 0 { Err(format!("{} taskbar window(s) did not come back", Failed.max(Hidden))) } else { Ok(()) }

}

pub fn sweep_show_all() -> Result<usize, String> {

	let Live = list_taskbar_windows()?;
	let Targets = tbmodel::plan_sweep(&Live);
	show_and_verify(&Targets)?;
	Ok(Live.iter().filter(|W| W.explorer && tbmodel::is_taskbar_class(&W.class)).count())

}

pub struct RealTaskbar;

impl TaskbarVisibility for RealTaskbar {
	fn show_windows_taskbar(&mut self) -> Result<usize, String> {
		sweep_show_all()
	}

	fn show_recorded(&mut self, Rec: &HideRecord) -> Result<usize, String> {

		let Live = list_taskbar_windows()?;
		let Plan = tbmodel::plan_restore(Rec, &Live);
		show_and_verify(&Plan.show)?;
		Ok(Plan.restored_count())

	}
}

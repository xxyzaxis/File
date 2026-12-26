use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
	EnumChildWindows, EnumWindows, GA_ROOTOWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetLastActivePopup, GetPropW, GetWindowLongPtrW, GetWindowRect,
	GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, RemovePropW, SetPropW,
};
use windows::core::{BOOL, w};

use super::rules::{Desktop, WindowFacts};

pub const DESKTOP_LIMIT: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComRoute {
	OwnThread,
	CallingThread,
}

fn hwnd(H: isize) -> HWND {
	HWND(H as *mut _)
}

const MARK: windows::core::PCWSTR = w!("foldwick.shell-window");

pub fn mark_shell_window(H: isize) {
	if H != 0 {
		unsafe {
			let _ = SetPropW(hwnd(H), MARK, Some(windows::Win32::Foundation::HANDLE(std::ptr::dangling_mut())));
		}
	}
}

pub fn unmark_shell_window(H: isize) {
	if H != 0 {
		unsafe {
			let _ = RemovePropW(hwnd(H), MARK);
		}
	}
}

pub fn is_shell_window(H: isize) -> bool {
	H != 0 && !unsafe { GetPropW(hwnd(H), MARK) }.is_invalid()
}

pub(crate) fn cloak_bits(H: HWND) -> u32 {

	let mut V: u32 = 0;
	if unsafe { DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut V as *mut u32 as *mut _, 4) }.is_ok() { V } else { 0 }

}

fn title_of(H: HWND) -> String {

	let N = unsafe { GetWindowTextLengthW(H) };
	if N <= 0 {
		return String::new();
	}
	let mut Buf = vec![0u16; N as usize + 1];
	let Got = unsafe { GetWindowTextW(H, &mut Buf) };
	String::from_utf16_lossy(&Buf[..Got.max(0) as usize])

}

fn class_of(H: HWND) -> String {

	let mut Buf = [0u16; 256];
	let N = unsafe { GetClassNameW(H, &mut Buf) };
	String::from_utf16_lossy(&Buf[..N.max(0) as usize])

}

fn facts_of(H: HWND) -> WindowFacts {

	let Raw = H.0 as isize;
	let Visible = unsafe { IsWindowVisible(H) }.as_bool();
	let ExStyle = unsafe { GetWindowLongPtrW(H, GWL_EXSTYLE) } as u32;
	let Root = unsafe { GetAncestor(H, GA_ROOTOWNER) };
	let Popup = unsafe { GetLastActivePopup(H) };
	let mut F = WindowFacts {
		hwnd: Raw,
		visible: Visible,
		ex_style: ExStyle,
		root_owner: if Root.0.is_null() { Raw } else { Root.0 as isize },
		last_popup: if Popup.0.is_null() { Raw } else { Popup.0 as isize },
		..Default::default()
	};
	if !Visible {
		return F;
	}
	F.off_taskbar = crate::tasklist::off_taskbar(Raw);
	F.cloak = cloak_bits(H);
	F.minimized = unsafe { IsIconic(H) }.as_bool();
	F.class = class_of(H);
	F.title = title_of(H);
	let mut R = RECT::default();
	if unsafe { GetWindowRect(H, &mut R) }.is_ok() {
		F.width = R.right - R.left;
		F.height = R.bottom - R.top;
		F.seen_real = super::rules::seen_at_real_size(Raw, F.width, F.height);
	}
	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
	F.pid = Pid;
	F.shell_window = is_shell_window(Raw);
	F

}

pub fn gather() -> Vec<WindowFacts> {

	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		let Out = unsafe { &mut *(L.0 as *mut Vec<WindowFacts>) };
		Out.push(facts_of(H));
		BOOL(1)

	}
	let mut Out: Vec<WindowFacts> = Vec::with_capacity(512);
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Out as *mut Vec<WindowFacts> as isize));
	}
	Out

}

fn ask_desktops(Hwnds: &[isize]) -> HashMap<isize, Desktop> {

	use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
	use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
	crate::shell::ensure_com();
	let mut Out = HashMap::new();
	let Mgr: windows::core::Result<IVirtualDesktopManager> = unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) };
	let Ok(Mgr) = Mgr else {
		log::debug!("switcher: no virtual desktop manager");
		return Out;
	};
	for &H in Hwnds {
		let D = match unsafe { Mgr.IsWindowOnCurrentVirtualDesktop(hwnd(H)) } {
			Ok(B) if B.as_bool() => Desktop::Current,
			Ok(_) => Desktop::Other,
			Err(_) => Desktop::Unknown,
		};
		Out.insert(H, D);
	}
	Out

}

pub fn desktops(Hwnds: Vec<isize>, Route: ComRoute) -> HashMap<isize, Desktop> {

	if Hwnds.is_empty() {
		return HashMap::new();
	}
	match Route {
		ComRoute::CallingThread => ask_desktops(&Hwnds),
		ComRoute::OwnThread => crate::sta::call_desktops(DESKTOP_LIMIT, move || ask_desktops(&Hwnds)).unwrap_or_default(),
	}

}

pub fn monitor_at_cursor() -> Option<crate::dock::system::MonitorInfo> {

	use crate::dock::layout::Rect;
	use windows::Win32::Foundation::POINT;
	use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
	use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext};
	use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
	let Before = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
	let Found = (|| {
		let mut P = POINT::default();
		unsafe { GetCursorPos(&mut P).ok()? };
		let Mon = unsafe { MonitorFromPoint(P, MONITOR_DEFAULTTONEAREST) };
		if Mon.is_invalid() {
			return None;
		}
		let mut Mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
		if !unsafe { GetMonitorInfoW(Mon, &mut Mi) }.as_bool() {
			return None;
		}
		let (mut Dx, mut Dy) = (0u32, 0u32);
		let Dpi = if unsafe { GetDpiForMonitor(Mon, MDT_EFFECTIVE_DPI, &mut Dx, &mut Dy) }.is_ok() && Dx > 0 { Dx } else { 96 };
		let R = |R: RECT| Rect::new(R.left, R.top, R.right, R.bottom);
		Some(crate::dock::system::MonitorInfo { handle: Mon.0 as isize, rect: R(Mi.rcMonitor), work: R(Mi.rcWork), dpi: Dpi })
	})();
	unsafe { SetThreadDpiAwarenessContext(Before) };
	Found

}

pub fn app_process(H: isize, Class: &str, FramePid: u32) -> u32 {

	if !Class.eq_ignore_ascii_case("ApplicationFrameWindow") {
		return FramePid;
	}
	struct Search {
		frame_pid: u32,
		found: u32,
	}
	unsafe extern "system" fn each(Child: HWND, L: LPARAM) -> BOOL {

		let S = unsafe { &mut *(L.0 as *mut Search) };
		if class_of(Child).eq_ignore_ascii_case("Windows.UI.Core.CoreWindow") {
			let mut Pid = 0u32;
			unsafe { GetWindowThreadProcessId(Child, Some(&mut Pid)) };
			if Pid != 0 && Pid != S.frame_pid {
				S.found = Pid;
				return BOOL(0);
			}
		}
		BOOL(1)

	}
	let mut S = Search { frame_pid: FramePid, found: 0 };
	unsafe {
		let _ = EnumChildWindows(Some(hwnd(H)), Some(each), LPARAM(&mut S as *mut Search as isize));
	}
	if S.found != 0 { S.found } else { FramePid }

}

pub fn exe_of(Pid: u32) -> Option<PathBuf> {
	crate::tasklist::exe_of(Pid)
}

pub fn is_on_current_virtual_desktop(H: isize) -> bool {

	use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
	use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
	if H == 0 {
		return false;
	}
	crate::shell::ensure_com();
	let Ok(Mgr) = (unsafe { CoCreateInstance::<_, IVirtualDesktopManager>(&VirtualDesktopManager, None, CLSCTX_ALL) }) else {
		return false;
	};
	matches!(unsafe { Mgr.IsWindowOnCurrentVirtualDesktop(hwnd(H)) }, Ok(b) if b.as_bool())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_windows_of_this_machine_have_their_basic_facts() {

		let Facts = gather();
		assert!(!Facts.is_empty());
		let Visible: Vec<&WindowFacts> = Facts.iter().filter(|F| F.visible).collect();
		assert!(Visible.iter().any(|F| F.pid != 0 && !F.class.is_empty()));
		for F in &Visible {
			assert!(F.root_owner != 0 && F.last_popup != 0);
		}

	}

	#[test]
	fn the_monitor_under_the_pointer_has_a_work_area_inside_it() {

		let Some(M) = monitor_at_cursor() else { return };
		assert!(M.rect.width() > 0 && M.rect.height() > 0);
		assert!(M.rect.covers(&M.work), "{:?} in {:?}", M.work, M.rect);
		assert!(M.dpi >= 96);

	}

	#[test]
	fn no_desktop_questions_for_no_windows() {

		assert!(desktops(Vec::new(), ComRoute::OwnThread).is_empty());
		assert!(desktops(Vec::new(), ComRoute::CallingThread).is_empty());

	}

	#[test]
	fn a_property_mark_on_no_window_is_harmless() {

		mark_shell_window(0);
		unmark_shell_window(0);
		assert!(!is_shell_window(0));

	}

	#[test]
	fn zero_handle_is_not_on_current_virtual_desktop() {
		assert!(!is_on_current_virtual_desktop(0));
	}
}

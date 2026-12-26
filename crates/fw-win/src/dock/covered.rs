use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::{
	EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
	WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

use super::layout::Rect;

pub fn meets(a: Rect, B: Rect) -> bool {
	a.left < B.right && B.left < a.right && a.top < B.bottom && B.top < a.bottom
}

fn is_desktop_class(Class: &str) -> bool {
	matches!(Class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

struct Walk<'a> {
	areas: &'a [Rect],
	own_pid: u32,
	found: bool,
}

pub fn window_over(Areas: &[Rect]) -> bool {

	if Areas.is_empty() {
		return false;
	}
	let mut Walk = Walk { areas: Areas, own_pid: std::process::id(), found: false };
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Walk as *mut Walk<'_> as isize));
	}
	Walk.found

}

unsafe extern "system" fn each(H: HWND, Lparam: LPARAM) -> BOOL {
	unsafe {
		let Walk = &mut *(Lparam.0 as *mut Walk<'_>);
		if !IsWindowVisible(H).as_bool() || IsIconic(H).as_bool() {
			return BOOL(1);
		}
		let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		if Ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 || GetWindow(H, GW_OWNER).is_ok_and(|O| !O.is_invalid()) {
			return BOOL(1);
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(H, Some(&mut Pid));
		if Pid == Walk.own_pid {
			return BOOL(1);
		}
		let mut Cloaked = 0u32;
		let _ = DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut _, size_of::<u32>() as u32);
		if Cloaked != 0 {
			return BOOL(1);
		}
		let mut Buf = [0u16; 64];
		let N = GetClassNameW(H, &mut Buf) as usize;
		if is_desktop_class(&String::from_utf16_lossy(&Buf[..N.min(Buf.len())])) {
			return BOOL(1);
		}
		let mut R = RECT::default();
		if DwmGetWindowAttribute(H, DWMWA_EXTENDED_FRAME_BOUNDS, &mut R as *mut RECT as *mut _, size_of::<RECT>() as u32).is_err() {
			return BOOL(1);
		}
		let Frame = Rect { left: R.left, top: R.top, right: R.right, bottom: R.bottom };
		if Walk.areas.iter().any(|a| meets(Frame, *a)) {
			Walk.found = true;
			return BOOL(0);
		}
		BOOL(1)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rectangles_meet_only_when_they_share_area() {

		let Dock = Rect { left: 0, top: 1380, right: 2560, bottom: 1440 };
		assert!(meets(Rect { left: 100, top: 100, right: 900, bottom: 1400 }, Dock), "a window reaching into the dock's band");
		assert!(!meets(Rect { left: 100, top: 100, right: 900, bottom: 1380 }, Dock), "a window ending at its top edge");
		assert!(!meets(Rect { left: 2560, top: 1300, right: 3000, bottom: 1440 }, Dock), "a window on the next monitor");
		assert!(is_desktop_class("WorkerW") && !is_desktop_class("Chrome_WidgetWin_1"));

	}
}

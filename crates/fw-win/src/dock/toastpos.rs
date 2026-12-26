use std::sync::OnceLock;

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::WindowsAndMessaging::{
	DispatchMessageW, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetMessageW, GetWindowLongW, GetWindowRect, MSG,
	SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, TranslateMessage, WINEVENT_OUTOFCONTEXT, WS_CHILD, WS_EX_TOPMOST,
};

pub fn lift_for(Win: RECT, WorkBottom: i32, ScreenBottom: i32) -> i32 {

	let (W, H) = (Win.right - Win.left, Win.bottom - Win.top);
	if WorkBottom >= ScreenBottom || W <= 0 || H < 48i32 || W > 700i32 || H > 900i32 {
		return 0;
	}
	let Gap = WorkBottom - Win.bottom;
	if (1..=160i32).contains(&Gap) || (Gap < 0 && Win.top < WorkBottom) { Gap } else { 0 }

}

pub fn reaches_the_top(Win: RECT, ScreenTop: i32) -> bool {
	Win.top <= ScreenTop
}

fn is_core_window(Hwnd: HWND) -> bool {

	let mut Buf = [0u16; 64];
	let N = unsafe { GetClassNameW(Hwnd, &mut Buf) } as usize;
	String::from_utf16_lossy(&Buf[..N]) == "Windows.UI.Core.CoreWindow"

}

fn is_shell_experience(Hwnd: HWND) -> bool {

	let mut Pid = 0u32;
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(Hwnd, Some(&mut Pid)) };
	static KNOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
	if Pid != 0 && KNOWN.load(std::sync::atomic::Ordering::Relaxed) == Pid {
		return true;
	}
	let Yes = crate::tasklist::process_exe_path(Pid).and_then(|P| P.file_name().map(|N| N.to_string_lossy().eq_ignore_ascii_case("ShellExperienceHost.exe"))).unwrap_or(false);
	if Yes {
		KNOWN.store(Pid, std::sync::atomic::Ordering::Relaxed);
	}
	Yes

}

pub fn is_toast_styles(Style: u32, ExStyle: u32) -> bool {
	(Style & WS_CHILD.0) == 0 && (ExStyle & WS_EX_TOPMOST.0) != 0
}

pub(crate) fn is_shell_overlay(Hwnd: HWND, ExStyle: u32) -> bool {

	if !is_core_window(Hwnd) {
		return false;
	}
	let Style = unsafe { GetWindowLongW(Hwnd, GWL_STYLE) } as u32;
	is_toast_styles(Style, ExStyle) && is_shell_experience(Hwnd)

}

fn place(Hwnd: HWND) {

	let ExStyle = unsafe { GetWindowLongW(Hwnd, GWL_EXSTYLE) } as u32;
	if !is_shell_overlay(Hwnd, ExStyle) {
		return;
	}
	let mut Win = RECT::default();
	if unsafe { GetWindowRect(Hwnd, &mut Win) }.is_err() {
		return;
	}
	let Mon = unsafe { MonitorFromWindow(Hwnd, MONITOR_DEFAULTTONEAREST) };
	let mut Info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
	if !unsafe { GetMonitorInfoW(Mon, &mut Info) }.as_bool() {
		return;
	}
	if reaches_the_top(Win, Info.rcMonitor.top) {
		return;
	}
	let Dy = lift_for(Win, Info.rcWork.bottom, Info.rcMonitor.bottom);
	if Dy != 0 {
		let _ = unsafe { SetWindowPos(Hwnd, None, Win.left, Win.top + Dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
		log::debug!("dock: Windows' notification banner moved {} px {}, to stand above the dock", Dy.abs(), if Dy > 0 { "down" } else { "up" });
	}

}

unsafe extern "system" fn on_event(_h: HWINEVENTHOOK, _event: u32, Hwnd: HWND, IdObject: i32, IdChild: i32, _thread: u32, _time: u32) {
	if IdObject == 0 && IdChild == 0 && !Hwnd.is_invalid() {
		place(Hwnd);
	}
}

pub fn start() {

	static STARTED: OnceLock<()> = OnceLock::new();
	if STARTED.set(()).is_err() {
		return;
	}
	let Spawned = std::thread::Builder::new().name("fw-dock-toasts".into()).spawn(|| unsafe {
		let a = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT);
		let B = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT);
		if a.is_invalid() && B.is_invalid() {
			log::warn!("dock: cannot watch Windows' notification banners");
			return;
		}
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	});
	if let Err(E) = Spawned {
		log::warn!("dock: cannot watch Windows' notification banners: {E}");
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn r(L: i32, T: i32, Rr: i32, B: i32) -> RECT {
		RECT { left: L, top: T, right: Rr, bottom: B }
	}

	#[test]
	fn a_banner_above_the_reserved_band_comes_down_to_it() {

		assert_eq!(lift_for(r(2164, 1184, 2560, 1336), 1392, 1440), 56);
		assert_eq!(lift_for(r(2164, 1240, 2560, 1392), 1392, 1440), 0, "already in place: its own move is not moved again");
		assert_eq!(lift_for(r(2164, 1184, 2560, 1336), 1440, 1440), 0, "no reserved band: the banner would cover the dock");
		assert_eq!(lift_for(r(1900, 300, 2560, 1380), 1392, 1440), 0, "the notification centre is no banner");
		assert_eq!(lift_for(r(2164, 600, 2560, 900), 1392, 1440), 0, "far above: not a banner Windows put there");

	}

	#[test]
	fn a_banner_that_hangs_below_the_work_area_comes_up_to_it() {

		assert_eq!(lift_for(r(2164, 1327, 2560, 1336), 1392, 1440), 0, "9 px high: still opening");
		assert_eq!(lift_for(r(2164, 1383, 2560, 1633), 1392, 1440), -241, "back up, to stand on the work area's bottom");
		assert_eq!(lift_for(r(2164, 1142, 2560, 1392), 1392, 1440), 0, "and then it is in place");
		assert_eq!(lift_for(r(2164, 1300, 2560, 1420), 1392, 1440), -28, "hanging into the dock's band only");
		assert_eq!(lift_for(r(2164, 1400, 2560, 1500), 1392, 1440), 0, "wholly in the band and below: nothing Windows shows as a banner");
		assert_eq!(lift_for(r(2164, 1383, 2560, 1633), 1440, 1440), 0, "no reserved band: left alone, as before");

	}

	#[test]
	fn a_banner_on_the_screens_bottom_edge_comes_up_above_the_dock() {

		assert_eq!(lift_for(r(2065, 1440, 2560, 1440), 1356, 1440), 0, "no banner showing: the window waits with no height");
		assert_eq!(lift_for(r(2065, 1387, 2560, 1440), 1356, 1440), 0, "still opening, and wholly in the dock's band");
		assert_eq!(lift_for(r(2065, 1227, 2560, 1440), 1356, 1440), -84, "open: up by the band's height");
		assert_eq!(lift_for(r(2065, 1143, 2560, 1356), 1356, 1440), 0, "and then it is in place");

	}

	#[test]
	fn a_window_that_reaches_the_screens_top_is_the_notification_centre_and_no_banner() {

		assert!(reaches_the_top(r(2110, 0, 2560, 1440), 0));
		assert!(!reaches_the_top(r(2065, 1227, 2560, 1440), 0));
		assert_eq!(lift_for(r(916, 0, 1366, 768), 720, 768), -48, "by its size it is a banner");
		assert!(reaches_the_top(r(916, 0, 1366, 768), 0), "its top edge is what tells it apart");
		assert!(!reaches_the_top(r(970, 616, 1366, 768), 0));
		assert_eq!(lift_for(r(970, 616, 1366, 768), 720, 768), -48);
		assert!(reaches_the_top(r(916, -768, 1366, 0), -768));
		assert!(!reaches_the_top(r(970, -152, 1366, 0), -768));

	}

	#[test]
	fn only_topmost_top_level_core_windows_are_treated_as_toasts() {

		assert!(!is_toast_styles(0x9400_0000, 0x0020_0000), "unparented DevicesFlowUI modal must be ignored");
		assert!(!is_toast_styles(0x5400_0000, 0x0028_0000), "parented DevicesFlowUI child CoreWindow must be ignored");
		assert!(!is_toast_styles(0x9400_0000 | WS_CHILD.0, 0x0820_0088), "child windows must be ignored");
		assert!(is_toast_styles(0x9400_0000, 0x0820_0088));
		assert!(is_toast_styles(0x9400_0000, 0x0020_0008));

	}
}

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::{
	EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, IsZoomed, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos,
};
use windows::core::BOOL;

struct Fit {
	from: [i32; 4],
	to: [i32; 4],
	monitor: HMONITOR,
	monitor_rect: [i32; 4],
	own: u32,
}

pub fn maximized_windows(From: [i32; 4], To: [i32; 4]) {

	let [Left, Top, Right, Bottom] = To;
	let mut Fit = Fit { from: From, to: To, monitor: HMONITOR::default(), monitor_rect: [0; 4], own: std::process::id() };
	unsafe {
		Fit.monitor = MonitorFromRect(&RECT { left: Left, top: Top, right: Right, bottom: Bottom }, MONITOR_DEFAULTTONULL);
		let mut Mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
		if Fit.monitor.is_invalid() || !GetMonitorInfoW(Fit.monitor, &mut Mi).as_bool() {
			return;
		}
		Fit.monitor_rect = [Mi.rcMonitor.left, Mi.rcMonitor.top, Mi.rcMonitor.right, Mi.rcMonitor.bottom];
		let _ = EnumWindows(Some(each), LPARAM(&mut Fit as *mut Fit as isize));
	}

}

unsafe extern "system" fn each(Hwnd: HWND, Lparam: LPARAM) -> BOOL {
	unsafe {
		let Fit = &*(Lparam.0 as *const Fit);
		if !IsWindowVisible(Hwnd).as_bool() || !IsZoomed(Hwnd).as_bool() || MonitorFromWindow(Hwnd, MONITOR_DEFAULTTONULL) != Fit.monitor {
			return true.into();
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
		let mut R = RECT::default();
		if Pid == Fit.own || GetWindowRect(Hwnd, &mut R).is_err() {
			return true.into();
		}
		let Win = [R.left, R.top, R.right, R.bottom];
		let Target = if Win == Fit.monitor_rect {
			let Ordinary = crate::dock::fullscreen::window_info(Hwnd).is_some_and(|W| W.maximized_frame && !W.shell && !W.own);
			(Ordinary && Win != Fit.to).then_some(Fit.to)
		} else {
			fw_shellguard::tbmodel::refit_maximized(Win, Fit.monitor_rect, Fit.from, Fit.to)
		};
		if let Some([L, T, Rr, B]) = Target {
			let _ = SetWindowPos(HWND(Hwnd.0 as *mut c_void), None, L, T, Rr - L, B - T, SWP_ASYNCWINDOWPOS | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE);
		}
		true.into()
	}
}

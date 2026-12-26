use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, GWL_EXSTYLE, GWLP_HWNDPARENT, GetCursorPos, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST,
	IsIconic, IsZoomed, MINMAXINFO, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
	SendMessageW, SetWindowLongPtrW, SetWindowPos, ShowWindow, WINDOW_STYLE, WM_GETMINMAXINFO, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};
use windows::core::PCWSTR;

fn h(Hwnd: isize) -> HWND {
	HWND(Hwnd as *mut _)
}

fn work_of(Mon: windows::Win32::Graphics::Gdi::HMONITOR) -> [f32; 4] {

	let mut Mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
	let (mut Dx, mut Dy) = (96u32, 96u32);
	unsafe {
		let _ = GetMonitorInfoW(Mon, &mut Mi);
		let _ = GetDpiForMonitor(Mon, MDT_EFFECTIVE_DPI, &mut Dx, &mut Dy);
	}
	let S = Dx.max(1) as f32 / 96.0;
	let R = Mi.rcWork;
	[R.left as f32 / S, R.top as f32 / S, (R.right - R.left) as f32 / S, (R.bottom - R.top) as f32 / S]

}

pub fn work_area_at_cursor() -> [f32; 4] {

	let mut Pt = POINT::default();
	unsafe {
		let _ = GetCursorPos(&mut Pt);
		work_of(MonitorFromPoint(Pt, MONITOR_DEFAULTTONEAREST))
	}

}

pub fn work_area_of(Hwnd: isize) -> [f32; 4] {
	unsafe { work_of(MonitorFromWindow(h(Hwnd), MONITOR_DEFAULTTONEAREST)) }
}

pub fn allow_any_foreground() {

	use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
	unsafe {
		let _ = AllowSetForegroundWindow(ASFW_ANY);
	}

}

pub fn set_topmost(Hwnd: isize, On: bool) {
	unsafe {
		let _ = SetWindowPos(h(Hwnd), Some(if On { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
	}
}

pub fn raise_without_focus(Hwnd: isize) {

	let Flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
	unsafe {
		if IsIconic(h(Hwnd)).as_bool() {
			let _ = ShowWindow(h(Hwnd), SW_SHOWNOACTIVATE);
		}
		let _ = SetWindowPos(h(Hwnd), Some(HWND_TOPMOST), 0, 0, 0, 0, Flags);
		let _ = SetWindowPos(h(Hwnd), Some(HWND_NOTOPMOST), 0, 0, 0, 0, Flags);
	}

}

pub fn set_rect(Hwnd: isize, Rect: [f32; 4], Scale: f32) {

	let Hwnd = h(Hwnd);
	let P = |V: f32| (V * Scale).round() as i32;
	unsafe {
		if !IsZoomed(Hwnd).as_bool() {
			let mut Limits = MINMAXINFO::default();
			SendMessageW(Hwnd, WM_GETMINMAXINFO, None, Some(LPARAM(&mut Limits as *mut _ as isize)));
			let Least = (Limits.ptMinTrackSize.x, Limits.ptMinTrackSize.y);
			let (X, W) = around((Rect[0] + Rect[2] / 2.0) * Scale, P(Rect[2]).max(Least.0));
			let (Y, h) = around((Rect[1] + Rect[3] / 2.0) * Scale, P(Rect[3]).max(Least.1));
			let _ = SetWindowPos(Hwnd, None, X, Y, W, h, SWP_NOZORDER | SWP_NOACTIVATE);
		}
	}

}

fn around(Middle: f32, Length: i32) -> (i32, i32) {

	let Room = (Middle * 2.0).round() as i32 - Length;
	((Room + i32::from(Length % 2 == 0)).div_euclid(2), Length)

}

thread_local! {
	static OWNER: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

fn hidden_owner() -> isize {
	OWNER.with(|O| {
		if O.get() == 0 {
			let Class = crate::wide::wide("STATIC");
			let Hw = unsafe {
				CreateWindowExW(
					Default::default(),
					PCWSTR(Class.as_ptr()),
					PCWSTR::null(),
					WINDOW_STYLE(0),
					0,
					0,
					0,
					0,
					None,
					None,
					None,
					None,
				)
			};
			if let Ok(Hw) = Hw {
				O.set(Hw.0 as isize);
			}
		}
		O.get()
	})
}

pub fn set_show_in_taskbar(Hwnd: isize, Show: bool) {
	unsafe {
		let Ex = GetWindowLongPtrW(h(Hwnd), GWL_EXSTYLE) & !(WS_EX_TOOLWINDOW.0 as isize);
		if Show {
			SetWindowLongPtrW(h(Hwnd), GWLP_HWNDPARENT, 0);
			SetWindowLongPtrW(h(Hwnd), GWL_EXSTYLE, Ex | WS_EX_APPWINDOW.0 as isize);
		} else {
			let Owner = hidden_owner();
			SetWindowLongPtrW(h(Hwnd), GWL_EXSTYLE, Ex & !(WS_EX_APPWINDOW.0 as isize));
			if Owner != 0 {
				SetWindowLongPtrW(h(Hwnd), GWLP_HWNDPARENT, Owner);
			}
		}
		let _ = SetWindowPos(h(Hwnd), None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
	}
}

pub fn process_running(Exe: &str) -> bool {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
	unsafe {
		let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut Found = false;
		let mut IsOk = Process32FirstW(Snap, &mut E).is_ok();
		while IsOk {
			let N = E.szExeFile.iter().position(|C| *C == 0).unwrap_or(E.szExeFile.len());
			if String::from_utf16_lossy(&E.szExeFile[..N]).eq_ignore_ascii_case(Exe) {
				Found = true;
				break;
			}
			IsOk = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
		Found
	}

}

pub fn in_top_strip(P: (i32, i32), Width: i32, Strip: i32) -> bool {
	P.0 >= 0 && P.0 < Width && P.1 >= 0 && P.1 < Strip
}

pub fn pointer_in_top_strip(Hwnd: isize, Strip: i32) -> bool {

	use windows::Win32::Foundation::RECT;
	use windows::Win32::Graphics::Gdi::ScreenToClient;
	use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetCursorPos};
	let (mut P, mut R) = (POINT::default(), RECT::default());
	unsafe {
		if GetCursorPos(&mut P).is_err() || !ScreenToClient(h(Hwnd), &mut P).as_bool() || GetClientRect(h(Hwnd), &mut R).is_err() {
			return false;
		}
	}
	in_top_strip((P.x, P.y), R.right - R.left, Strip)

}

#[cfg(test)]
mod tests {
	#[test]
	fn windows_placed_around_each_others_middle_do_not_walk() {

		assert_eq!(super::around(960.0, 418), (751, 418));
		assert_eq!(super::around(960.0, 1266), (327, 1266));
		assert_eq!(super::around(-960.0, 418), (-1169, 418), "a monitor on the left");
		for Start in [960.0f32, 959.5, -320.0] {
			let mut Middle = Start;
			for (I, Length) in [418, 1266, 1065, 641, 1065, 418, 641, 1266].into_iter().cycle().take(400).enumerate() {
				let (At, Length) = super::around(Middle, Length);
				Middle = At as f32 + Length as f32 / 2.0;
				assert!((Middle - Start).abs() <= 0.5, "step {I}: {Start} went to {Middle}");
			}
		}

	}

	#[test]
	fn a_maximized_preview_keeps_its_bounds_when_a_fit_runs() {

		use super::{CreateWindowExW, IsZoomed, PCWSTR, set_rect};
		use windows::Win32::Foundation::RECT;
		use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, GetWindowRect, WS_MAXIMIZE, WS_OVERLAPPEDWINDOW};

		let Hwnd = unsafe {
			CreateWindowExW(
				Default::default(),
				windows::core::w!("STATIC"),
				PCWSTR::null(),
				WS_OVERLAPPEDWINDOW | WS_MAXIMIZE,
				32, 32, 320, 240,
				None, None, None, None,
			)
		}.expect("create a maximized preview window");
		let (mut Before, mut After) = (RECT::default(), RECT::default());
		unsafe {
			let Maximized = IsZoomed(Hwnd).as_bool();
			let BeforeResult = GetWindowRect(Hwnd, &mut Before);
			set_rect(Hwnd.0 as isize, [52.0, 52.0, 400.0, 300.0], 1.0);
			let AfterResult = GetWindowRect(Hwnd, &mut After);
			let _ = DestroyWindow(Hwnd);
			assert!(Maximized);
			BeforeResult.unwrap();
			AfterResult.unwrap();
		}
		assert_eq!((Before.left, Before.top, Before.right, Before.bottom), (After.left, After.top, After.right, After.bottom));

	}

	#[test]
	fn the_top_strip_is_the_first_rows_of_the_client_area_and_nothing_outside_it() {

		use super::in_top_strip;
		assert!(in_top_strip((0, 0), 800, 36));
		assert!(in_top_strip((799, 35), 800, 36));
		assert!(!in_top_strip((400, 36), 800, 36), "the first row under the strip");
		assert!(!in_top_strip((800, 10), 800, 36), "right of the window");
		assert!(!in_top_strip((-1, 10), 800, 36));
		assert!(!in_top_strip((400, -1), 800, 36), "above the window");
		assert!(!in_top_strip((400, 10), 800, 0), "no strip");

	}

	#[test]
	fn finds_own_process() {

		let Me = std::env::current_exe().unwrap();
		let Name = Me.file_name().unwrap().to_string_lossy().into_owned();
		assert!(super::process_running(&Name));
		assert!(!super::process_running("bu-surec-yok-123.exe"));

	}

	#[test]
	fn raise_without_focus_restores_a_minimized_window() {

		use super::{CreateWindowExW, IsIconic, PCWSTR, SW_SHOWNOACTIVATE, ShowWindow, raise_without_focus};
		use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, SW_MINIMIZE, WS_OVERLAPPEDWINDOW};

		let Hwnd = unsafe {
			CreateWindowExW(
				Default::default(),
				windows::core::w!("STATIC"),
				PCWSTR::null(),
				WS_OVERLAPPEDWINDOW,
				40,
				40,
				240,
				160,
				None,
				None,
				None,
				None,
			)
		}
		.expect("create preview test window");
		unsafe {
			let _ = ShowWindow(Hwnd, SW_SHOWNOACTIVATE);
			let _ = ShowWindow(Hwnd, SW_MINIMIZE);
			assert!(IsIconic(Hwnd).as_bool(), "window must start minimized");
			raise_without_focus(Hwnd.0 as isize);
			let IconicAfter = IsIconic(Hwnd).as_bool();
			let _ = DestroyWindow(Hwnd);
			assert!(!IconicAfter, "raise_without_focus must restore a minimized preview");
		}

	}
}

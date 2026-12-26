use std::sync::Mutex;

use fw_core::desktop::geom::Rect;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{
	DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_EXCLUDED_FROM_PEEK, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
	DwmSetWindowAttribute,
};
use windows::Win32::UI::WindowsAndMessaging::{
	CallWindowProcW, DefWindowProcW, GCL_STYLE, HTCLIENT, SetCursor, WM_SETCURSOR, GWL_EXSTYLE, GWL_STYLE, GWLP_WNDPROC, GetClassLongPtrW, GetWindowLongPtrW, HWND_TOPMOST, SET_WINDOW_POS_FLAGS, SWP_FRAMECHANGED,
	SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetClassLongPtrW, SetWindowLongPtrW, SetWindowPos, WINDOWPOS, WM_MOUSEACTIVATE,
	WM_NCDESTROY, WM_WINDOWPOSCHANGING, WNDPROC, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut _)
}

struct Held {
	hwnd: isize,
	prev: isize,
	want: Option<Rect>,
	no_pointer: bool,
}

static HELD: Mutex<Vec<Held>> = Mutex::new(Vec::new());

fn held() -> std::sync::MutexGuard<'static, Vec<Held>> {
	HELD.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn is_ours(Hwnd: isize) -> bool {

	use windows::Win32::System::Threading::GetCurrentProcessId;
	use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(hwnd_of(Hwnd), Some(&mut Pid)) };
	Pid != 0 && Pid == unsafe { GetCurrentProcessId() }

}

pub fn guarded_rect(Want: Option<Rect>, Moves: bool, Sizes: bool, Asked: Rect) -> Option<Rect> {

	let Want = Want?;
	((Moves || Sizes) && Asked != Want).then_some(Want)

}

pub fn no_activate_reply(Msg: u32) -> Option<isize> {
	(Msg == WM_MOUSEACTIVATE).then_some(3isize)
}

unsafe extern "system" fn overlay_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Key = Hwnd.0 as isize;
	let Prev = held().iter().find(|H| H.hwnd == Key).map(|H| H.prev);
	let Some(Prev) = Prev else { return unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) } };
	if let Some(Reply) = no_activate_reply(Msg) {
		return LRESULT(Reply);
	}
	if Msg == WM_SETCURSOR && (Lp.0 & 0xFFFF) as u32 == HTCLIENT && held().iter().any(|H| H.hwnd == Key && H.no_pointer) {
		unsafe {
			SetCursor(None);
		}
		return LRESULT(1);
	}
	match Msg {
		WM_WINDOWPOSCHANGING => {
			let Pos = Lp.0 as *mut WINDOWPOS;
			if !Pos.is_null() {
				let Pos = unsafe { &mut *Pos };
				let Want = held().iter().find(|H| H.hwnd == Key).and_then(|H| H.want);
				let (Moves, Sizes) = (Pos.flags.0 & SWP_NOMOVE.0 == 0, Pos.flags.0 & SWP_NOSIZE.0 == 0);
				let (X, Y) = if Moves { (Pos.x, Pos.y) } else { Want.map_or((Pos.x, Pos.y), |W| (W.left, W.top)) };
				let (Cx, Cy) = if Sizes { (Pos.cx, Pos.cy) } else { Want.map_or((Pos.cx, Pos.cy), |W| (W.width(), W.height())) };
				if let Some(W) = guarded_rect(Want, Moves, Sizes, Rect::new(X, Y, X + Cx, Y + Cy)) {
					Pos.x = W.left;
					Pos.y = W.top;
					Pos.cx = W.width();
					Pos.cy = W.height();
					Pos.flags = SET_WINDOW_POS_FLAGS(Pos.flags.0 & !(SWP_NOMOVE.0 | SWP_NOSIZE.0));
				}
			}
		}
		WM_NCDESTROY => {
			held().retain(|H| H.hwnd != Key);
		}
		_ => {}
	}
	unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(Prev), Hwnd, Msg, Wp, Lp) }

}

pub const OVERLAY_STYLE: u32 = WS_POPUP.0 | WS_CLIPSIBLINGS.0 | WS_CLIPCHILDREN.0;

pub fn overlay_ex_style(Ex: u32) -> u32 {
	(Ex | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) & !WS_EX_APPWINDOW.0
}

pub fn prepare(Hwnd: isize) -> anyhow::Result<()> {

	let H = hwnd_of(Hwnd);
	if !crate::window::exists(Hwnd) {
		anyhow::bail!("{Hwnd:#x} is not a window");
	}
	if !is_ours(Hwnd) {
		anyhow::bail!("{Hwnd:#x} is not a window of this process");
	}
	unsafe {
		SetWindowLongPtrW(H, GWL_STYLE, OVERLAY_STYLE as isize);
		let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		SetWindowLongPtrW(H, GWL_EXSTYLE, overlay_ex_style(Ex) as isize);
		let _ = SetWindowPos(H, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
		let ClassStyle = GetClassLongPtrW(H, GCL_STYLE);
		if ClassStyle & 0x0002_0000usize != 0 {
			SetClassLongPtrW(H, GCL_STYLE, (ClassStyle & !0x0002_0000usize) as isize);
		}
		let Set = |Attr, Value: u32| {
			if let Err(E) = DwmSetWindowAttribute(H, Attr, &Value as *const u32 as *const _, size_of::<u32>() as u32) {
				log::debug!("snip: DWM attribute {Attr:?} not set on {Hwnd:#x}: {E}");
			}
		};
		Set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
		Set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
		Set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0 as u32);
		Set(DWMWA_EXCLUDED_FROM_PEEK, 1);
		install_proc(Hwnd)?;
	}
	if let Some(H) = held().iter_mut().find(|H| H.hwnd == Hwnd) {
		H.no_pointer = true;
	}
	Ok(())

}

fn install_proc(Hwnd: isize) -> anyhow::Result<()> {

	if held().iter().any(|C| C.hwnd == Hwnd) {
		return Ok(());
	}
	let Old = unsafe { SetWindowLongPtrW(hwnd_of(Hwnd), GWLP_WNDPROC, overlay_proc as *const () as usize as isize) };
	if Old == 0 {
		anyhow::bail!("the window procedure of {Hwnd:#x} could not be replaced");
	}
	held().push(Held { hwnd: Hwnd, prev: Old, want: None, no_pointer: false });
	Ok(())

}

pub fn place(Hwnd: isize, Monitor: Rect) -> bool {

	if !is_ours(Hwnd) {
		return false;
	}
	if let Some(C) = held().iter_mut().find(|C| C.hwnd == Hwnd) {
		C.want = Some(Monitor);
	}
	let O = crate::desktop::cover::outer_for_client(Monitor, crate::dock::panel::frame_insets(Hwnd));
	unsafe { SetWindowPos(hwnd_of(Hwnd), Some(HWND_TOPMOST), O.left, O.top, O.width().max(1), O.height().max(1), SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW).is_ok() }

}

pub fn prepare_small(Hwnd: isize) -> bool {

	if !is_ours(Hwnd) {
		return false;
	}
	let H = hwnd_of(Hwnd);
	unsafe {
		let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		SetWindowLongPtrW(H, GWL_EXSTYLE, overlay_ex_style(Ex) as isize);
		let _ = SetWindowPos(H, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
	}
	match install_proc(Hwnd) {
		Ok(()) => true,
		Err(E) => {
			log::warn!("snip: {E:#}");
			false
		}
	}

}

pub fn foreground() -> isize {
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }.0 as isize
}

pub fn screen_signature() -> [i32; 5] {

	use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};
	unsafe {
		[GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN), GetSystemMetrics(SM_CMONITORS)]
	}

}

pub fn cursor() -> Option<(i32, i32)> {

	let mut P = windows::Win32::Foundation::POINT::default();
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut P) }.ok().map(|()| (P.x, P.y))

}

pub fn cursor_over(Hwnd: isize) -> bool {

	let mut R = windows::Win32::Foundation::RECT::default();
	let H = windows::Win32::Foundation::HWND(Hwnd as *mut core::ffi::c_void);
	if unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(H, &mut R) }.is_err() {
		return false;
	}
	cursor().is_some_and(|(X, Y)| X >= R.left && X < R.right && Y >= R.top && Y < R.bottom)

}

pub fn escape_down() -> bool {

	use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE};
	let State = unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) };
	State as u16 & 0x8000 != 0

}

pub fn rect_of(Hwnd: isize) -> Option<Rect> {

	let mut R = windows::Win32::Foundation::RECT::default();
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd_of(Hwnd), &mut R) }.ok()?;
	Some(Rect::new(R.left, R.top, R.right, R.bottom))

}

pub fn place_small(Hwnd: isize, R: Rect) -> bool {

	if !is_ours(Hwnd) {
		return false;
	}
	unsafe { SetWindowPos(hwnd_of(Hwnd), Some(HWND_TOPMOST), R.left, R.top, R.width().max(1), R.height().max(1), SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW).is_ok() }

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_overlay_is_a_plain_pop_up_and_a_tool_window_that_is_never_activated() {

		let Ex = overlay_ex_style(WS_EX_APPWINDOW.0);
		assert_eq!(Ex & WS_EX_TOOLWINDOW.0, WS_EX_TOOLWINDOW.0, "no taskbar button, not in Alt+Tab");
		assert_eq!(Ex & WS_EX_APPWINDOW.0, 0);
		assert_eq!(Ex & WS_EX_NOACTIVATE.0, WS_EX_NOACTIVATE.0, "a click must not raise it over its own toolbar");
		assert_eq!(overlay_ex_style(0x20) & 0x20, 0x20);
		assert_eq!(OVERLAY_STYLE & WS_POPUP.0, WS_POPUP.0);

	}

	#[test]
	fn a_click_never_activates_a_window_of_the_snip_whatever_the_toolkit_answers() {

		assert_eq!(no_activate_reply(WM_MOUSEACTIVATE), Some(3));
		assert_eq!(no_activate_reply(0x0021), Some(3));
		for Msg in [0x0000, 0x0006 , 0x0007, 0x0201 , 0x0046 ] {
			assert_eq!(no_activate_reply(Msg), None, "{Msg:#x}");
		}

	}

	#[test]
	fn the_screen_signature_and_the_foreground_can_be_read() {

		let Sig = screen_signature();
		assert!(Sig[2] > 0 && Sig[3] > 0 && Sig[4] >= 1, "{Sig:?}");
		assert_eq!(Sig, screen_signature(), "steady while nothing is plugged");
		let _ = foreground();

	}

	#[test]
	fn the_guard_holds_the_rectangle_it_was_placed_at() {

		let Want = Some(Rect::new(-1440, -560, 0, 2000));
		assert_eq!(guarded_rect(Want, true, true, Rect::new(-1448, -564, 8, 2007)), Want);
		assert_eq!(guarded_rect(Want, false, false, Rect::new(0, 0, 10, 10)), None);
		assert_eq!(guarded_rect(Want, true, true, Rect::new(-1440, -560, 0, 2000)), None);
		assert_eq!(guarded_rect(None, true, true, Rect::new(0, 0, 10, 10)), None);

	}

	#[test]
	fn nothing_is_changed_on_a_window_that_is_not_ours() {

		let Shell = unsafe { windows::Win32::UI::WindowsAndMessaging::GetShellWindow() };
		if !Shell.0.is_null() {
			let H = Shell.0 as isize;
			assert!(!is_ours(H));
			assert!(prepare(H).is_err());
			assert!(!place(H, Rect::new(0, 0, 10, 10)));
			assert!(!place_small(H, Rect::new(0, 0, 10, 10)));
			assert!(!prepare_small(H));
		}
		assert!(!is_ours(0));

	}
}

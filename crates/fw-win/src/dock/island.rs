use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
	DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY,
	DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
	CallWindowProcW, DefWindowProcW, GCL_STYLE, GWL_EXSTYLE, GWLP_WNDPROC, GetClassLongPtrW, GetWindowLongPtrW, HWND_TOPMOST, IsWindowVisible, MINMAXINFO, SW_HIDE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
	SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSENDCHANGING, SWP_NOSIZE, SWP_NOZORDER, SetClassLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow,
	WM_DPICHANGED, WM_GETMINMAXINFO, WM_MOUSEACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY, WM_WINDOWPOSCHANGING, WNDPROC, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
	WS_EX_TOOLWINDOW,
};

use super::layout::Rect;

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut _)
}

pub const ISLAND_EX_ADD: u32 = WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0;

pub fn island_ex_style(Ex: u32) -> u32 {
	(Ex | ISLAND_EX_ADD) & !WS_EX_APPWINDOW.0
}

pub fn island_reply(Msg: u32) -> Option<isize> {
	(Msg == WM_MOUSEACTIVATE).then_some(3isize)
}

static PREVIOUS: std::sync::Mutex<Vec<(isize, isize)>> = std::sync::Mutex::new(Vec::new());

fn previous_proc(Hwnd: isize) -> Option<isize> {
	PREVIOUS.lock().unwrap_or_else(|P| P.into_inner()).iter().find(|(H, _)| *H == Hwnd).map(|(_, P)| *P)
}

static FRAMELESS: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

fn is_frameless(Hwnd: isize) -> bool {
	FRAMELESS.lock().unwrap_or_else(|P| P.into_inner()).contains(&Hwnd)
}

static PLACED: std::sync::Mutex<Vec<(isize, Rect)>> = std::sync::Mutex::new(Vec::new());

fn placed() -> std::sync::MutexGuard<'static, Vec<(isize, Rect)>> {
	PLACED.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn remember(Hwnd: isize, Client: Rect) {

	let mut List = placed();
	match List.iter_mut().find(|(H, _)| *H == Hwnd) {
		Some(Slot) => Slot.1 = Client,
		None => List.push((Hwnd, Client)),
	}

}

pub fn remembered(Hwnd: isize) -> Option<Rect> {
	placed().iter().find(|(H, _)| *H == Hwnd).map(|(_, R)| *R)
}

fn forget(Hwnd: isize) {
	placed().retain(|(H, _)| *H != Hwnd);
}

pub fn frameless_reply(Msg: u32, Frameless: bool) -> Option<isize> {
	(Frameless && Msg == WM_NCCALCSIZE).then_some(0)
}

unsafe extern "system" fn island_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	if let Some(Reply) = island_reply(Msg) {
		return LRESULT(Reply);
	}
	if Msg == WM_GETMINMAXINFO && Lp.0 != 0 {
		let Info = unsafe { &mut *(Lp.0 as *mut MINMAXINFO) };
		Info.ptMinTrackSize.x = 1;
		Info.ptMinTrackSize.y = 1;
		return LRESULT(0);
	}
	if Msg == WM_WINDOWPOSCHANGING {
		return LRESULT(0);
	}
	if let Some(Reply) = frameless_reply(Msg, Msg == WM_NCCALCSIZE && is_frameless(Hwnd.0 as isize)) {
		return LRESULT(Reply);
	}
	if crate::stayup::is_minimize_command(Msg, Wp.0) {
		return LRESULT(0);
	}
	if crate::stayup::was_minimized(Msg, Wp.0) {
		crate::stayup::bring_back(Hwnd.0 as isize);
	}
	let Some(Prev) = previous_proc(Hwnd.0 as isize) else { return unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) } };
	if Msg == WM_NCDESTROY {
		PREVIOUS.lock().unwrap_or_else(|P| P.into_inner()).retain(|(H, _)| *H != Hwnd.0 as isize);
		FRAMELESS.lock().unwrap_or_else(|P| P.into_inner()).retain(|H| *H != Hwnd.0 as isize);
		forget(Hwnd.0 as isize);
		crate::stayup::forget(Hwnd.0 as isize);
	}
	if Msg == WM_DPICHANGED {
		let Told = unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(Prev), Hwnd, Msg, Wp, Lp) };
		if let Some(Client) = remembered(Hwnd.0 as isize) {
			place(Hwnd.0 as isize, Client);
		}
		return Told;
	}
	unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(Prev), Hwnd, Msg, Wp, Lp) }

}

fn answer_mouse_activation(H: HWND) {

	let Key = H.0 as isize;
	if previous_proc(Key).is_some() {
		return;
	}
	let Old = unsafe { SetWindowLongPtrW(H, GWLP_WNDPROC, island_proc as *const () as usize as isize) };
	if Old == 0 {
		log::warn!("dock: the mouse activation of {Key:#x} could not be answered");
		return;
	}
	PREVIOUS.lock().unwrap_or_else(|P| P.into_inner()).push((Key, Old));

}

pub fn make_island(Hwnd: isize) -> anyhow::Result<()> {

	let H = hwnd_of(Hwnd);
	if !crate::window::exists(Hwnd) {
		anyhow::bail!("{Hwnd:#x} is not a window");
	}
	unsafe {
		let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		let New = island_ex_style(Ex);
		if New != Ex {
			let WasVisible = IsWindowVisible(H).as_bool();
			if WasVisible {
				let _ = ShowWindow(H, SW_HIDE);
			}
			SetWindowLongPtrW(H, GWL_EXSTYLE, New as isize);
			let _ = SetWindowPos(H, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
			if WasVisible {
				let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
			}
		}
		let ClassStyle = GetClassLongPtrW(H, GCL_STYLE);
		if ClassStyle & 0x0002_0000usize != 0 {
			SetClassLongPtrW(H, GCL_STYLE, (ClassStyle & !0x0002_0000usize) as isize);
		}
		let Set = |Attr, Value: u32| {
			if let Err(E) = DwmSetWindowAttribute(H, Attr, &Value as *const u32 as *const _, size_of::<u32>() as u32) {
				log::debug!("dock: DWM attribute {Attr:?} not set on {Hwnd:#x}: {E}");
			}
		};
		Set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
		Set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
		Set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0 as u32);
		crate::desktop_peek::track(H);
		answer_mouse_activation(H);
		let _ = SetWindowPos(H, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
	}
	Ok(())

}

pub fn make_popup(Hwnd: isize) -> anyhow::Result<()> {

	make_island(Hwnd)?;
	if previous_proc(Hwnd).is_none() {
		anyhow::bail!("{Hwnd:#x} has no island procedure to answer for its frame");
	}
	{
		let mut List = FRAMELESS.lock().unwrap_or_else(|P| P.into_inner());
		if !List.contains(&Hwnd) {
			List.push(Hwnd);
		}
	}
	unsafe {
		let _ = SetWindowPos(hwnd_of(Hwnd), None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
	}
	Ok(())

}

pub fn make_click_through(Hwnd: isize) -> anyhow::Result<()> {

	use windows::Win32::Foundation::COLORREF;
	use windows::Win32::UI::WindowsAndMessaging::{LWA_ALPHA, SetLayeredWindowAttributes, WS_EX_LAYERED, WS_EX_TRANSPARENT};
	make_popup(Hwnd)?;
	let H = hwnd_of(Hwnd);
	unsafe {
		let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		let New = Ex | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
		if New != Ex {
			SetWindowLongPtrW(H, GWL_EXSTYLE, New as isize);
		}
		SetLayeredWindowAttributes(H, COLORREF(0), 255, LWA_ALPHA)?;
	}
	Ok(())

}

pub fn place(Hwnd: isize, R: Rect) -> bool {

	remember(Hwnd, R);
	let O = super::panel::outer_for_client(R, super::panel::frame_insets(Hwnd));
	unsafe { SetWindowPos(hwnd_of(Hwnd), Some(HWND_TOPMOST), O.left, O.top, O.width().max(1), O.height().max(1), SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOSENDCHANGING).is_ok() }

}

pub fn raise(Hwnd: isize) {
	unsafe {
		let _ = SetWindowPos(hwnd_of(Hwnd), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
	}
}

pub fn is_above(Above: isize, Below: isize) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDPREV, GetWindow, IsWindow};
	if Above == 0 || Below == 0 || Above == Below {
		return false;
	}
	unsafe {
		if !IsWindow(Some(hwnd_of(Above))).as_bool() || !IsWindow(Some(hwnd_of(Below))).as_bool() {
			return false;
		}
		let mut Cur = hwnd_of(Below);
		for _ in 0..4096 {
			match GetWindow(Cur, GW_HWNDPREV) {
				Ok(Prev) if !Prev.0.is_null() => {
					if Prev == hwnd_of(Above) {
						return true;
					}
					Cur = Prev;
				}
				_ => return false,
			}
		}
	}
	false

}

pub fn set_visible(Hwnd: isize, Visible: bool) {

	unsafe {
		let WasVisible = ShowWindow(hwnd_of(Hwnd), if Visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
		if Visible && !WasVisible.as_bool() {
			crate::glass::shown(Hwnd);
		}
	}
	if Visible {
		raise(Hwnd);
	}

}

pub fn rect(Hwnd: isize) -> Option<Rect> {
	crate::window::rect(Hwnd).map(|(R, _)| Rect::new(R[0], R[1], R[2], R[3]))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn island_style_adds_tool_window_and_no_activate_and_drops_app_window() {

		let Ex = WS_EX_APPWINDOW.0 | 0x0000_0008  | 0x0020_0000 ;
		let New = island_ex_style(Ex);
		assert_ne!(New & WS_EX_TOOLWINDOW.0, 0);
		assert_ne!(New & WS_EX_NOACTIVATE.0, 0);
		assert_eq!(New & WS_EX_APPWINDOW.0, 0, "no taskbar button");
		assert_ne!(New & 0x0000_0008, 0, "unrelated bits stay");
		assert_ne!(New & 0x0020_0000, 0, "unrelated bits stay");
		assert_eq!(island_ex_style(New), New, "idempotent");

	}

	#[test]
	fn a_click_never_activates_an_island_and_nothing_else_is_answered_early() {

		assert_eq!(island_reply(WM_MOUSEACTIVATE), Some(3));
		assert_eq!(island_reply(0x0200 ), None);
		assert_eq!(island_reply(0x0201 ), None);
		assert_eq!(island_reply(0), None);

	}

	#[test]
	fn only_a_frameless_window_answers_for_its_frame_and_only_that_message() {

		assert_eq!(frameless_reply(WM_NCCALCSIZE, true), Some(0), "all of the window is client area");
		assert_eq!(frameless_reply(WM_NCCALCSIZE, false), None, "an island keeps the frame its window gives it");
		assert_eq!(frameless_reply(WM_MOUSEACTIVATE, true), None);
		assert_eq!(frameless_reply(0x0005 , true), None);
		assert!(!is_frameless(0) && !is_frameless(0x1234));
		assert!(make_popup(0).is_err());

	}

	#[test]
	fn a_popup_made_from_a_framed_window_has_no_frame_left() {

		use crate::dock::panel::{frame_insets, outer_for_client};
		use windows::Win32::Foundation::RECT;
		use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
		use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_CAPTION, WS_CLIPCHILDREN};
		use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
		use windows::core::w;
		let BeforeDpi = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
		let H = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_CAPTION | WS_CLIPCHILDREN, 300, 200, 220, 174, None, None, None, None) }.expect("a hidden window");
		let Key = H.0 as isize;
		let Before = frame_insets(Key);
		assert!(Before.iter().any(|i| *i > 0), "a window with a title bar's style has a frame: {Before:?}");
		make_popup(Key).expect("the window exists");
		assert!(is_frameless(Key));
		assert_eq!(frame_insets(Key), [0; 4], "no frame left");
		let Want = Rect::from_xywh(640, 480, 204, 164);
		let O = outer_for_client(Want, frame_insets(Key));
		assert_eq!(O, Want);
		unsafe { SetWindowPos(H, None, O.left, O.top, O.width(), O.height(), SWP_NOZORDER | SWP_NOACTIVATE) }.expect("moved");
		assert_eq!(frame_insets(Key), [0; 4], "and none after a move and a new size");
		assert_eq!(rect(Key), Some(Want));
		assert_eq!(crate::dock::panel::client_origin_in_window(Key), (0, 0), "a DWM picture's destination needs no shift");
		let mut F = RECT::default();
		if unsafe { DwmGetWindowAttribute(H, DWMWA_EXTENDED_FRAME_BOUNDS, &mut F as *mut RECT as *mut _, size_of::<RECT>() as u32) }.is_ok() {
			assert_eq!((F.left, F.top, F.right, F.bottom), (Want.left, Want.top, Want.right, Want.bottom), "what DWM rounds and shadows is the client area");
		}
		make_popup(Key).expect("again");
		assert_eq!(frame_insets(Key), [0; 4]);
		unsafe { DestroyWindow(H) }.expect("destroyed");
		assert!(!is_frameless(Key), "forgotten with the window");
		unsafe { SetThreadDpiAwarenessContext(BeforeDpi) };

	}

	#[test]
	fn an_island_can_be_placed_smaller_than_windows_min_track_size() {

		use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_CAPTION, WS_CLIPCHILDREN};
		use windows::core::w;
		let H = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_CAPTION | WS_CLIPCHILDREN, 300, 200, 220, 60, None, None, None, None) }.expect("a hidden window");
		let Key = H.0 as isize;
		make_popup(Key).expect("the window exists");
		let Want = Rect::from_xywh(120, 480, 48, 28);
		assert!(place(Key, Want));
		assert_eq!(rect(Key), Some(Want), "window must not be clamped up to SM_CXMINTRACK / SM_CYMINTRACK");
		unsafe { SetWindowPos(H, None, Want.left, Want.top, Want.width(), Want.height(), SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED) }.expect("resized");
		assert_eq!(rect(Key), Some(Want), "WM_WINDOWPOSCHANGING must not re-clamp height to SM_CYMIN");
		unsafe { DestroyWindow(H) }.expect("destroyed");

	}

	#[test]
	fn a_change_of_display_keeps_the_rectangle_the_dock_placed() {

		use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
		use windows::Win32::UI::WindowsAndMessaging::{
			CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_WNDPROC, SendMessageW, SetWindowLongPtrW, WINDOW_EX_STYLE, WS_CAPTION, WS_CLIPCHILDREN,
		};
		use windows::core::w;

		unsafe extern "system" fn takes_the_suggestion(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

			if Msg == WM_DPICHANGED {
				let Suggested = unsafe { *(Lp.0 as *const RECT) };
				unsafe { SetWindowPos(Hwnd, None, Suggested.left, Suggested.top, Suggested.right - Suggested.left, Suggested.bottom - Suggested.top, SWP_NOZORDER | SWP_NOACTIVATE) }
					.expect("taken");
				return LRESULT(0);
			}
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

		}

		let H = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_CAPTION | WS_CLIPCHILDREN, 300, 200, 220, 174, None, None, None, None) }.expect("a hidden window");
		let Key = H.0 as isize;
		let Before = unsafe { SetWindowLongPtrW(H, GWLP_WNDPROC, takes_the_suggestion as *const () as isize) };
		assert_ne!(Before, 0, "the window had a procedure of its own to ask");
		make_popup(Key).expect("the window exists");
		let Want = Rect::from_xywh(1200, 300, 340, 584);
		assert!(place(Key, Want));
		assert_eq!(rect(Key), Some(Want));
		let mut Suggested = RECT { left: 1200, top: 300, right: 1200 + 272, bottom: 300 + 467 };
		let Dpi = 96 | 96 << 16;
		unsafe { SendMessageW(H, WM_DPICHANGED, Some(WPARAM(Dpi)), Some(LPARAM(&mut Suggested as *mut RECT as isize))) };
		assert_eq!(rect(Key), Some(Want), "the calendar keeps the rectangle its columns were laid out for");
		assert_eq!(remembered(Key), Some(Want));
		unsafe { DestroyWindow(H) }.expect("destroyed");
		assert_eq!(remembered(Key), None, "forgotten with the window");

	}

	#[test]
	fn a_non_window_is_an_error_not_a_crash() {

		assert!(make_island(0).is_err());
		assert!(!place(0, Rect::from_xywh(0, 0, 10, 10)));
		assert!(rect(0).is_none());

	}
}

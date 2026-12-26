use std::cell::Cell;
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
	CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, SetForegroundWindow, SetWindowLongPtrW, WM_ACTIVATE, WM_LBUTTONDOWN, WM_LBUTTONUP,
	WM_MOUSEACTIVATE, WM_NCDESTROY, WNDPROC,
};

static PREVIOUS: Mutex<Vec<(isize, isize)>> = Mutex::new(Vec::new());

thread_local! {
	static HELD: Cell<isize> = const { Cell::new(0) };
	static ON_ITEM: Cell<bool> = const { Cell::new(false) };
	static AT_RELEASE: Cell<isize> = const { Cell::new(0) };
}

pub fn holds_activation(Hit: u32, MouseMsg: u32) -> bool {
	Hit == 1u32 && MouseMsg == WM_LBUTTONDOWN
}

pub fn press_on_item() {
	ON_ITEM.with(|C| C.set(true));
}

fn previous_proc(Key: isize) -> Option<isize> {
	PREVIOUS.lock().unwrap_or_else(|P| P.into_inner()).iter().find(|(H, _)| *H == Key).map(|(_, P)| *P)
}

fn activate(Hwnd: HWND) {
	let _ = unsafe { SetForegroundWindow(Hwnd) };
}

unsafe extern "system" fn proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Key = Hwnd.0 as isize;
	let Some(Prev) = previous_proc(Key) else { return unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) } };
	let Call = |Msg, Wp, Lp| unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(Prev), Hwnd, Msg, Wp, Lp) };
	match Msg {
		WM_MOUSEACTIVATE => {
			let Hit = (Lp.0 as u32) & 0xFFFF;
			let Mouse = ((Lp.0 as u32) >> 16) & 0xFFFF;
			if holds_activation(Hit, Mouse) {
				HELD.with(|C| C.set(Key));
				return LRESULT(3isize);
			}
		}
		WM_LBUTTONDOWN if HELD.with(|C| C.get()) == Key => {
			HELD.with(|C| C.set(0));
			ON_ITEM.with(|C| C.set(false));
			let R = Call(Msg, Wp, Lp);
			if ON_ITEM.with(|C| C.replace(false)) {
				AT_RELEASE.with(|C| C.set(Key));
			} else {
				activate(Hwnd);
			}
			return R;
		}
		WM_LBUTTONUP if AT_RELEASE.with(|C| C.get()) == Key => {
			AT_RELEASE.with(|C| C.set(0));
			activate(Hwnd);
		}
		WM_ACTIVATE if Wp.0 & 0xFFFF != 0usize => {
			if AT_RELEASE.with(|C| C.get()) == Key {
				AT_RELEASE.with(|C| C.set(0));
			}
		}
		WM_NCDESTROY => {
			PREVIOUS.lock().unwrap_or_else(|P| P.into_inner()).retain(|(H, _)| *H != Key);
		}
		_ => {}
	}
	Call(Msg, Wp, Lp)

}

pub fn install(Hwnd: isize) {

	if Hwnd == 0 || previous_proc(Hwnd).is_some() {
		return;
	}
	let H = HWND(Hwnd as *mut _);
	let Old = unsafe { SetWindowLongPtrW(H, GWLP_WNDPROC, proc as *const () as usize as isize) };
	if Old == 0 {
		log::warn!("press_activate: the procedure of {Hwnd:#x} could not be wrapped");
		return;
	}
	PREVIOUS.lock().unwrap_or_else(|P| P.into_inner()).push((Hwnd, Old));

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_a_left_press_in_the_client_area_is_held() {

		assert!(holds_activation(1u32, WM_LBUTTONDOWN));
		assert!(!holds_activation(2, WM_LBUTTONDOWN));
		assert!(!holds_activation(10, WM_LBUTTONDOWN));
		assert!(!holds_activation(1u32, windows::Win32::UI::WindowsAndMessaging::WM_RBUTTONDOWN));

	}
}

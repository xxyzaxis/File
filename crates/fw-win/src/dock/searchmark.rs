use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HANDLE, HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetPropW, GetWindowRect, SetPropW};

const MARK: windows::core::PCWSTR = windows::core::w!("foldwick.HyperSearch");

fn hwnd_of(Hwnd: isize) -> HWND {
	HWND(Hwnd as *mut _)
}

pub fn mark(Hwnd: isize) {
	if let Err(E) = unsafe { SetPropW(hwnd_of(Hwnd), MARK, Some(HANDLE(std::ptr::dangling_mut()))) } {
		log::warn!("quick search: its window could not be marked for the dock: {E}");
	}
}

fn is_marked(Hwnd: isize) -> bool {
	Hwnd != 0 && !unsafe { GetPropW(hwnd_of(Hwnd), MARK) }.is_invalid()
}

fn pick(Front: isize, Seen: isize, Open: impl Fn(isize) -> bool) -> isize {
	[Front, Seen].into_iter().find(|H| Open(*H)).unwrap_or(0)
}

pub fn open_at() -> Option<(i32, i32)> {

	static SEEN: AtomicIsize = AtomicIsize::new(0);
	let Front = unsafe { GetForegroundWindow() }.0 as isize;
	let Found = pick(Front, SEEN.load(Ordering::Relaxed), is_marked);
	SEEN.store(Found, Ordering::Relaxed);
	if Found == 0 {
		return None;
	}
	let mut R = RECT::default();
	unsafe { GetWindowRect(hwnd_of(Found), &mut R) }.ok()?;
	Some(((R.left + R.right) / 2, (R.top + R.bottom) / 2))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_search_is_followed_from_the_front_until_its_window_is_gone() {

		let Open = |H: isize| H == 7;
		assert_eq!(pick(3, 0, Open), 0, "another program is in front");
		assert_eq!(pick(7, 0, Open), 7, "the search is in front");
		assert_eq!(pick(3, 7, Open), 7, "its preview is in front of it");
		assert_eq!(pick(3, 7, |_| false), 0, "the search was closed");
		assert_eq!(pick(0, 0, is_marked), 0, "no window in front at all");

	}

	#[test]
	fn the_mark_is_on_the_window_and_goes_with_it() {

		use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_POPUP};
		let H = unsafe { CreateWindowExW(WS_EX_NOACTIVATE, windows::core::w!("STATIC"), None, WS_POPUP, 0, 0, 10, 10, None, None, None, None) }.unwrap();
		let Id = H.0 as isize;
		assert!(!is_marked(Id));
		mark(Id);
		assert!(is_marked(Id));
		unsafe { DestroyWindow(H) }.unwrap();
		assert!(!is_marked(Id));

	}
}

use std::sync::{Once, atomic::{AtomicBool, Ordering}};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXCLUDED_FROM_PEEK, DwmSetWindowAttribute};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

const MARK: PCWSTR = w!("Foldwick.DesktopPeek");
const SLIDE: PCWSTR = w!("VirtualDesktopHotkeySwitcher");
static SLIDING: AtomicBool = AtomicBool::new(false);

pub(crate) fn track(H: HWND) {

	static START: Once = Once::new();
	START.call_once(|| {
		if let Err(E) = std::thread::Builder::new().name("desktop-peek".into()).spawn(watch) {
			log::warn!("desktop Peek: {E}");
		}
	});
	unsafe { let _ = SetPropW(H, MARK, Some(HANDLE(std::ptr::dangling_mut()))); }
	apply(H);

}

fn apply(H: HWND) {

	let Excluded = u32::from(!SLIDING.load(Ordering::SeqCst));
	unsafe {
		let _ = DwmSetWindowAttribute(H, DWMWA_EXCLUDED_FROM_PEEK, &Excluded as *const _ as _, size_of::<u32>() as u32);
	}

}

unsafe extern "system" fn visit(H: HWND, _: LPARAM) -> BOOL {

	unsafe {
		let mut Pid = 0;
		GetWindowThreadProcessId(H, Some(&mut Pid));
		if Pid == std::process::id() && !GetPropW(H, MARK).is_invalid() {
			apply(H);
		}
	}
	BOOL(1)

}

fn slide(Active: bool) {
	if SLIDING.swap(Active, Ordering::SeqCst) != Active {
		unsafe { let _ = EnumWindows(Some(visit), LPARAM(0)); }
	}
}

fn is_switcher(Name: &[u16]) -> bool {
	Name.iter().copied().eq("VirtualDesktopHotkeySwitcher".encode_utf16())
}

thread_local! { static TIMER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

unsafe extern "system" fn event(_: HWINEVENTHOOK, _: u32, H: HWND, Object: i32, Child: i32, _: u32, _: u32) {

	if Object != 0 || Child != 0 || H.is_invalid() {
		return;
	}
	let mut Name = [0; 64];
	let N = unsafe { GetClassNameW(H, &mut Name) };
	if is_switcher(&Name[..N as usize]) {
		if TIMER.get() == 0 {
			TIMER.set(unsafe { SetTimer(None, 0, 80, None) });
		}
		if TIMER.get() != 0 {
			slide(true);
		}
	}

}

fn watch() {
	unsafe {
		let Flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
		let Hooks = [EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW].map(|E| SetWinEventHook(E, E, None, Some(event), 0, 0, Flags));
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			if Msg.message == WM_TIMER && Msg.wParam.0 == TIMER.get() {
				if !FindWindowW(SLIDE, None).is_ok_and(|H| IsWindowVisible(H).as_bool()) {
					let _ = KillTimer(None, TIMER.replace(0));
					slide(false);
				}
			} else {
				DispatchMessageW(&Msg);
			}
		}
		for Hook in Hooks {
			let _ = UnhookWinEvent(Hook);
		}
		slide(false);
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn only_the_desktop_slide_lifts_peek_exclusion() {

		let Matches = |Name: &str| super::is_switcher(&Name.encode_utf16().collect::<Vec<_>>());
		assert!(Matches("VirtualDesktopHotkeySwitcher"));
		assert!(!Matches("VirtualDesktopHotkeySwitcherPreview"));
		assert!(!Matches("MultitaskingViewFrame"));
		assert!(!Matches(""));

	}
}

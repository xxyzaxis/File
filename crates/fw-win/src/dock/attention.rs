use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::shellhost::appcmd::{Shell, shell_now};

const RAISE_FOR: Duration = Duration::from_secs(10);

pub struct Asked {
	since: Instant,
	last: Instant,
}

static WANTING: Mutex<Option<HashMap<isize, Asked>>> = Mutex::new(None);
static STARTED: OnceLock<()> = OnceLock::new();
static NOTIFY: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static SUPPRESS_MIN_RECT: AtomicBool = AtomicBool::new(false);

static IGNORED: AtomicBool = AtomicBool::new(false);

pub fn set_ignored(On: bool) {

	if IGNORED.swap(On, Ordering::Relaxed) == On || !On {
		return;
	}
	let HadSome = WANTING.lock().unwrap_or_else(|E| E.into_inner()).take().is_some_and(|S| !S.is_empty());
	if HadSome && let Some(F) = NOTIFY.get() {
		F();
	}

}

fn flash_counts(Ignored: bool, Windows: Option<u32>) -> bool {
	!Ignored && Windows != Some(0)
}

fn counts_now() -> bool {

	use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
	use windows::core::w;
	let (mut Value, mut Len) = (0u32, 4u32);
	let Read = unsafe {
		RegGetValueW(
			HKEY_CURRENT_USER,
			w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"),
			w!("TaskbarFlashing"),
			RRF_RT_REG_DWORD,
			None,
			Some((&mut Value as *mut u32).cast()),
			Some(&mut Len),
		)
	};
	flash_counts(IGNORED.load(Ordering::Relaxed), Read.is_ok().then_some(Value))

}

pub fn apply(Set: &mut HashMap<isize, Asked>, Code: usize, Hwnd: isize, Foreground: isize, Now: Instant) -> bool {
	match Code {
		0x8006usize if Hwnd != 0 && Hwnd != Foreground => {
			let New = !Set.contains_key(&Hwnd);
			let Asked = Set.entry(Hwnd).or_insert(Asked { since: Now, last: Now });
			if Now.duration_since(Asked.last) >= RAISE_FOR {
				Asked.since = Now;
			}
			Asked.last = Now;
			New
		}
		4usize | 0x8004usize | 2usize => Set.remove(&Hwnd).is_some(),
		_ => false,
	}
}

pub fn wants(Hwnd: isize) -> bool {
	WANTING.lock().unwrap_or_else(|E| E.into_inner()).as_ref().is_some_and(|S| S.contains_key(&Hwnd))
}

pub fn any_wanting() -> bool {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
	use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow, IsWindowVisible};
	let mut Guard = WANTING.lock().unwrap_or_else(|E| E.into_inner());
	let Some(Set) = Guard.as_mut() else { return false };
	if Set.is_empty() {
		return false;
	}
	let Front = unsafe { GetForegroundWindow() }.0 as isize;
	Set.retain(|&H, _| H != Front && unsafe { IsWindow(Some(HWND(H as *mut _))) }.as_bool());
	Set.iter().any(|(&H, Asked)| {
		let Hwnd = HWND(H as *mut _);
		let mut Cloaked: u32 = 0;
		let Visible = unsafe { IsWindowVisible(Hwnd) }.as_bool();
		let IsCloaked = unsafe { DwmGetWindowAttribute(Hwnd, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut _, 4) }.is_ok() && Cloaked != 0;
		raises_dock(Visible, IsCloaked, Asked.since.elapsed())
	})

}

fn raises_dock(Visible: bool, Cloaked: bool, AskedFor: Duration) -> bool {
	Visible && !Cloaked && AskedFor < RAISE_FOR
}

pub fn suppress_min_rect(On: bool) {
	SUPPRESS_MIN_RECT.store(On, Ordering::Relaxed);
}

pub fn start(Changed: impl Fn() + Send + Sync + 'static) {

	if STARTED.set(()).is_err() {
		return;
	}
	let _ = NOTIFY.set(Box::new(Changed));
	if let Err(E) = std::thread::Builder::new().name("fw-dock-attention".into()).spawn(run) {
		log::warn!("dock: cannot listen for windows that ask for attention: {E}");
	}

}

fn message_id() -> u32 {

	static ID: OnceLock<u32> = OnceLock::new();
	*ID.get_or_init(|| unsafe { windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!("SHELLHOOK")) })

}

fn run() {

	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::UI::WindowsAndMessaging::{
		CreateWindowExW, DispatchMessageW, GetMessageW, MSG, RegisterClassExW, RegisterShellHookWindow, TranslateMessage, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
	};
	use windows::core::w;
	let _ = message_id();
	unsafe {
		let Ok(Hinst) = GetModuleHandleW(None) else { return };
		let Class = w!("FoldwickDockAttention");
		let Wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: Hinst.into(), lpszClassName: Class, ..Default::default() };
		RegisterClassExW(&Wc);
		let Hwnd = match CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, Class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(Hinst.into()), None) {
			Ok(H) => H,
			Err(E) => {
				log::warn!("dock: the attention window: {E}");
				return;
			}
		};
		if !RegisterShellHookWindow(Hwnd).as_bool() {
			log::warn!("dock: RegisterShellHookWindow failed; no dots for windows that ask for attention");
			let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(Hwnd);
			return;
		}
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	}

}

unsafe extern "system" fn wndproc(Hwnd: windows::Win32::Foundation::HWND, Msg: u32, Wp: windows::Win32::Foundation::WPARAM, Lp: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {

	use windows::Win32::Foundation::LRESULT;
	use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, GetForegroundWindow};
	if Msg != message_id() {
		return unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) };
	}
	if Wp.0 == 5usize && SUPPRESS_MIN_RECT.load(Ordering::Relaxed) && shell_now() == Shell::Explorer {
		unsafe {
			crate::shellhost::shellhook::write_min_rect(Lp.0, [0; 4]);
		}
		return LRESULT(1);
	}
	if Wp.0 == 6usize {
		super::iconwatch::redrawn(Lp.0);
		return LRESULT(0);
	}
	if Wp.0 == 2usize {
		super::iconwatch::destroyed(Lp.0);
	}
	if Wp.0 == 0x8006usize && !counts_now() {
		return LRESULT(0);
	}
	let Front = unsafe { GetForegroundWindow() }.0 as isize;
	let Changed = {
		let mut Guard = WANTING.lock().unwrap_or_else(|E| E.into_inner());
		apply(Guard.get_or_insert_with(HashMap::new), Wp.0, Lp.0, Front, Instant::now())
	};
	if Changed {
		if Wp.0 == 0x8006usize {
			log::debug!("dock: window {:#x} asks for attention", Lp.0);
		}
		if let Some(F) = NOTIFY.get() {
			F();
		}
	}
	LRESULT(0)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_flash_counts_unless_windows_or_the_user_turned_flashing_off() {

		assert!(flash_counts(false, None), "never touched, or Windows 10");
		assert!(flash_counts(false, Some(1)));
		assert!(!flash_counts(false, Some(0)), "Windows' own switch is off");
		assert!(!flash_counts(true, None) && !flash_counts(true, Some(1)));

	}

	#[test]
	fn only_a_window_the_user_can_see_holds_the_dock_up() {

		assert!(raises_dock(true, false, Duration::ZERO));
		assert!(!raises_dock(false, false, Duration::ZERO), "hidden to its tray icon");
		assert!(!raises_dock(true, true, Duration::ZERO), "cloaked: another virtual desktop, a suspended app");

	}

	#[test]
	fn a_request_raises_the_dock_for_a_while_and_the_next_one_raises_it_again() {

		assert!(raises_dock(true, false, RAISE_FOR - Duration::from_millis(1)));
		assert!(!raises_dock(true, false, RAISE_FOR));

		let T = Instant::now();
		let mut S = HashMap::new();
		for Sec in 0..30 {
			apply(&mut S, 0x8006usize, 10, 99, T + Duration::from_secs(Sec));
		}
		assert_eq!(S[&10].since, T, "a window that never stops flashing is one request");
		let Later = T + Duration::from_secs(29) + RAISE_FOR;
		assert!(!apply(&mut S, 0x8006usize, 10, 99, Later), "the dot was there already");
		assert_eq!(S[&10].since, Later, "a flash after a pause is a new request");

	}

	#[test]
	fn a_window_wants_attention_from_its_flash_until_it_comes_to_the_front_or_goes() {

		let T = Instant::now();
		let mut S = HashMap::new();
		assert!(apply(&mut S, 0x8006usize, 10, 99, T), "a window in the back flashes");
		assert!(!apply(&mut S, 0x8006usize, 10, 99, T), "it flashes again: nothing new");
		assert!(!apply(&mut S, 0x8006usize, 20, 20, T), "one that flashes while in front is already seen");
		assert!(!apply(&mut S, 6, 10, 99, T), "a plain redraw changes nothing");
		assert!(S.contains_key(&10) && !S.contains_key(&20));
		assert!(!apply(&mut S, 4usize, 30, 30, T), "another window to the front");
		assert!(apply(&mut S, 0x8004usize, 10, 10, T), "the user switched to it");
		assert!(S.is_empty());
		apply(&mut S, 0x8006usize, 11, 99, T);
		assert!(apply(&mut S, 2usize, 11, 99, T), "a closed window wants nothing");
		assert!(!apply(&mut S, 0x8006usize, 0, 99, T), "no window, no dot");

	}
}

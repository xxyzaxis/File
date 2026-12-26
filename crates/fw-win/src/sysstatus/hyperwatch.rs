use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};

use super::Subscription;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
	UserKey,
	PanelBrightness(u32),
	LockKey(u16),
}

pub fn is_user_key(Vk: u16) -> bool {
	(0xAD..=0xB3).contains(&Vk)
}

pub fn is_lock_key(Vk: u16) -> bool {
	matches!(Vk, 0x14 | 0x90 | 0x91)
}

#[cfg(windows)]
pub fn lock_on(Vk: u16) -> bool {

	use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
	unsafe {
		let _ = GetKeyState(0);
		GetKeyState(i32::from(Vk)) & 1 != 0
	}

}

static HOOKS: AtomicUsize = AtomicUsize::new(0);
static WINDOW: AtomicIsize = AtomicIsize::new(0);

pub fn wants_raw_input(Hooks: usize) -> bool {
	Hooks == 0
}

#[cfg(windows)]
const WM_HOOKS_CHANGED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;
#[cfg(windows)]
const WM_HOOK_KEY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;

#[cfg(windows)]
const WM_HOOK_LOCK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 3;

#[cfg(windows)]
fn post(Msg: u32, Value: usize) {

	use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
	let W = WINDOW.load(Ordering::SeqCst);
	if W != 0 {
		let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(HWND(W as *mut _)), Msg, WPARAM(Value), LPARAM(0)) };
	}

}

#[cfg(windows)]
pub struct HookUp(());

#[cfg(windows)]
impl HookUp {
	#[allow(clippy::new_without_default)]
	pub fn new() -> HookUp {

		HOOKS.fetch_add(1, Ordering::SeqCst);
		post(WM_HOOKS_CHANGED, 0);
		HookUp(())

	}
}

#[cfg(windows)]
impl Drop for HookUp {
	fn drop(&mut self) {

		HOOKS.fetch_sub(1, Ordering::SeqCst);
		post(WM_HOOKS_CHANGED, 0);

	}
}

#[cfg(windows)]
pub fn key_from_hook(Vk: u32, Down: bool) {

	let Ok(Vk) = u16::try_from(Vk) else { return };
	if Down && is_user_key(Vk) {
		post(WM_HOOK_KEY, 0);
	} else if Down && is_lock_key(Vk) {
		post(WM_HOOK_LOCK, usize::from(Vk));
	}

}

#[cfg(windows)]
fn follow_hooks(Hwnd: windows::Win32::Foundation::HWND) {

	use windows::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_INPUTSINK, RIDEV_REMOVE, RegisterRawInputDevices};
	let On = wants_raw_input(HOOKS.load(Ordering::SeqCst));
	let Keyboard = RAWINPUTDEVICE {
		usUsagePage: 0x01,
		usUsage: 0x06,
		dwFlags: if On { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
		hwndTarget: if On { Hwnd } else { Default::default() },
	};
	if unsafe { RegisterRawInputDevices(&[Keyboard], size_of::<RAWINPUTDEVICE>() as u32) }.is_err() && On {
		log::warn!("hyperwatch: the keys cannot be watched");
	}

}

pub fn brightness_of(Data: &[u8]) -> Option<u32> {

	let B: [u8; 4] = Data.get(..4)?.try_into().ok()?;
	let V = u32::from_le_bytes(B);
	(V <= 100).then_some(V)

}

#[cfg(windows)]
pub fn start(Callback: impl Fn(Signal) + Send + 'static) -> Subscription {

	let Hwnd = Arc::new(AtomicIsize::new(0));
	let H = Hwnd.clone();
	let Spawned = std::thread::Builder::new().name("fw-hyperwatch".into()).spawn(move || run(H, Box::new(Callback)));
	if let Err(E) = Spawned {
		log::warn!("hyperwatch: the thread did not start: {E}");
	}
	Subscription::new(move || {
		use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
		use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
		let W = Hwnd.swap(-1, Ordering::AcqRel);
		if W > 0 {
			let _ = unsafe { PostMessageW(Some(HWND(W as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
		}
	})

}

#[cfg(windows)]
thread_local! {
	static CALLBACK: std::cell::RefCell<Option<Box<dyn Fn(Signal) + Send>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(windows)]
fn run(Out: Arc<AtomicIsize>, Callback: Box<dyn Fn(Signal) + Send>) {

	use windows::Win32::Foundation::HANDLE;
	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::System::Power::{RegisterPowerSettingNotification, UnregisterPowerSettingNotification};
	use windows::Win32::System::SystemServices::GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS;
	use windows::Win32::UI::WindowsAndMessaging::{
		CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG, RegisterClassW, WINDOW_EX_STYLE,
		WINDOW_STYLE, WNDCLASSW,
	};
	use windows::core::w;
	CALLBACK.with(|C| *C.borrow_mut() = Some(Callback));
	unsafe {
		let Instance = GetModuleHandleW(None).unwrap_or_default();
		let Class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: Instance.into(), lpszClassName: w!("fw-hyperwatch"), ..Default::default() };
		RegisterClassW(&Class);
		let Ok(Hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("fw-hyperwatch"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(Instance.into()), None) else {
			log::warn!("hyperwatch: no window");
			return;
		};
		if Out.compare_exchange(0, Hwnd.0 as isize, Ordering::AcqRel, Ordering::Acquire).is_err() {
			let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(Hwnd);
			return;
		}
		WINDOW.store(Hwnd.0 as isize, Ordering::SeqCst);
		follow_hooks(Hwnd);
		let Power = RegisterPowerSettingNotification(HANDLE(Hwnd.0), &GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS, DEVICE_NOTIFY_WINDOW_HANDLE);
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			DispatchMessageW(&Msg);
		}
		let _ = WINDOW.compare_exchange(Hwnd.0 as isize, 0, Ordering::SeqCst, Ordering::SeqCst);
		if let Ok(P) = Power {
			let _ = UnregisterPowerSettingNotification(P);
		}
	}
	CALLBACK.with(|C| *C.borrow_mut() = None);

}

#[cfg(windows)]
unsafe extern "system" fn proc(Hwnd: windows::Win32::Foundation::HWND, Msg: u32, Wp: windows::Win32::Foundation::WPARAM, Lp: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {

	use windows::Win32::System::Power::POWERBROADCAST_SETTING;
	use windows::Win32::UI::Input::{GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTHEADER, RID_INPUT, RIM_TYPEKEYBOARD};
	use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, DestroyWindow, PBT_POWERSETTINGCHANGE, PostQuitMessage, RI_KEY_BREAK, WM_CLOSE, WM_DESTROY, WM_INPUT, WM_POWERBROADCAST};
	let Tell = |s: Signal| CALLBACK.with(|C| if let Some(F) = C.borrow().as_ref() { F(s) });
	match Msg {
		WM_INPUT => {
			let mut Raw = RAWINPUT::default();
			let mut Size = size_of::<RAWINPUT>() as u32;
			let Got = unsafe { GetRawInputData(HRAWINPUT(Lp.0 as *mut _), RID_INPUT, Some(&mut Raw as *mut _ as *mut _), &mut Size, size_of::<RAWINPUTHEADER>() as u32) };
			if Got != u32::MAX && Raw.header.dwType == RIM_TYPEKEYBOARD.0 {
				let Kb = unsafe { Raw.data.keyboard };
				if Kb.Flags as u32 & RI_KEY_BREAK == 0 {
					if is_user_key(Kb.VKey) {
						Tell(Signal::UserKey);
					} else if is_lock_key(Kb.VKey) {
						Tell(Signal::LockKey(Kb.VKey));
					}
				}
			}
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
		}
		WM_HOOKS_CHANGED => {
			follow_hooks(Hwnd);
			windows::Win32::Foundation::LRESULT(0)
		}
		WM_HOOK_KEY => {
			Tell(Signal::UserKey);
			windows::Win32::Foundation::LRESULT(0)
		}
		WM_HOOK_LOCK => {
			Tell(Signal::LockKey(Wp.0 as u16));
			windows::Win32::Foundation::LRESULT(0)
		}
		WM_POWERBROADCAST if Wp.0 as u32 == PBT_POWERSETTINGCHANGE => {
			let s = unsafe { &*(Lp.0 as *const POWERBROADCAST_SETTING) };
			let Data = unsafe { std::slice::from_raw_parts(s.Data.as_ptr(), s.DataLength as usize) };
			if let Some(V) = brightness_of(Data) {
				Tell(Signal::PanelBrightness(V));
			}
			windows::Win32::Foundation::LRESULT(1)
		}
		WM_CLOSE => {
			let _ = unsafe { DestroyWindow(Hwnd) };
			windows::Win32::Foundation::LRESULT(0)
		}
		WM_DESTROY => {
			unsafe { PostQuitMessage(0) };
			windows::Win32::Foundation::LRESULT(0)
		}
		_ => unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) },
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_the_volume_and_media_keys_count() {

		for Vk in [0xAD, 0xAE, 0xAF, 0xB0, 0xB1, 0xB2, 0xB3] {
			assert!(is_user_key(Vk), "{Vk:#x}");
		}
		for Vk in [0x41, 0x20, 0x5B, 0xAC, 0xB4] {
			assert!(!is_user_key(Vk), "{Vk:#x}");
		}

	}

	#[test]
	fn the_lock_keys_are_not_volume_keys() {

		for Vk in [0x14, 0x90, 0x91] {
			assert!(is_lock_key(Vk) && !is_user_key(Vk), "{Vk:#x}");
		}
		assert!(!is_lock_key(0x2D) && !is_lock_key(0xAF));

	}

	#[test]
	fn the_brightness_notification_is_read_as_a_percentage() {

		assert_eq!(brightness_of(&[70, 0, 0, 0]), Some(70));
		assert_eq!(brightness_of(&[101, 0, 0, 0]), None, "not a percentage");
		assert_eq!(brightness_of(&[1, 2]), None, "too short");

	}
}

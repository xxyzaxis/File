use std::sync::atomic::Ordering;

use windows::Win32::Foundation::{CloseHandle, HANDLE, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForSingleObject};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, VK_CONTROL, VK_LMENU, VK_RMENU, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, DispatchMessageW, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, MSG, SetWindowsHookExW, TranslateMessage, WH_KEYBOARD_LL, WM_HOTKEY, WM_KEYDOWN, WM_SYSKEYDOWN};
use windows::core::PCWSTR;

use super::{signals, wide};
use crate::sys::Hotkey;

pub struct RealHotkey {
	event_name: String,
	event: Option<isize>,
}

impl RealHotkey {
	pub fn new(EventName: &str) -> RealHotkey {
		RealHotkey { event_name: EventName.to_string(), event: None }
	}
}

fn down(Vk: u16) -> bool {
	unsafe { (GetAsyncKeyState(i32::from(Vk)) as u16) & 0x8000 != 0 }
}

pub fn chord_pressed(IsDown: &dyn Fn(u16) -> bool) -> bool {
	IsDown(VK_CONTROL.0) && IsDown(VK_SHIFT.0) && IsDown(VK_LMENU.0) && !IsDown(VK_RMENU.0)
}

pub fn hotkey_message_counts(IsDown: &dyn Fn(u16) -> bool) -> bool {
	!IsDown(VK_RMENU.0)
}

fn signal() {

	let H = signals::WAKE.load(Ordering::SeqCst);
	if H != 0 {
		unsafe {
			let _ = SetEvent(HANDLE(H as *mut _));
		}
	}

}

unsafe extern "system" fn hook_proc(Code: i32, Wparam: WPARAM, Lparam: LPARAM) -> LRESULT {

	if Code >= 0 && (Wparam.0 as u32 == WM_KEYDOWN || Wparam.0 as u32 == WM_SYSKEYDOWN) {
		let Info = unsafe { &*(Lparam.0 as *const KBDLLHOOKSTRUCT) };
		if Info.vkCode == 0x45u32 && chord_pressed(&down) {
			signal();
		}
	}
	unsafe { CallNextHookEx(None, Code, Wparam, Lparam) }

}

fn thread_main() {

	unsafe {
		let _ = RegisterHotKey(None, 0x5247i32, HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0 | MOD_SHIFT.0 | MOD_NOREPEAT.0), 0x45u32);
	}
	let _hook: Option<HHOOK> = unsafe {
		let Module = GetModuleHandleW(None).ok();
		SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), Module.map(|M| windows::Win32::Foundation::HINSTANCE(M.0)), 0).ok()
	};
	let mut Msg = MSG::default();
	unsafe {
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			if Msg.message == WM_HOTKEY && hotkey_message_counts(&down) {
				signal();
			}
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	}

}

impl RealHotkey {
	pub fn create_event_only(&mut self) -> Result<(), String> {

		if self.event.is_some() {
			return Ok(());
		}
		let Name = wide(&self.event_name);
		let H = unsafe { CreateEventW(None, true, false, PCWSTR(Name.as_ptr())) }.map_err(|E| E.to_string())?;
		signals::WAKE.store(H.0 as isize, Ordering::SeqCst);
		self.event = Some(H.0 as isize);
		Ok(())

	}
}

impl Hotkey for RealHotkey {
	fn arm(&mut self) -> Result<(), String> {

		if self.event.is_some() {
			return Ok(());
		}
		self.create_event_only()?;
		let H = HANDLE(self.event.unwrap_or(0) as *mut _);
		std::thread::Builder::new().name("escape-chord".into()).spawn(thread_main).map_err(|E| {
			unsafe {
				let _ = CloseHandle(H);
			}
			self.event = None;
			signals::WAKE.store(0, Ordering::SeqCst);
			E.to_string()
		})?;
		Ok(())

	}

	fn waitable(&self) -> isize {
		self.event.unwrap_or(0)
	}

	fn take_pressed(&mut self) -> bool {
		match self.event {
			Some(H) => unsafe {
				let Handle = HANDLE(H as *mut _);
				let Pressed = WaitForSingleObject(Handle, 0) == WAIT_OBJECT_0;
				if Pressed {
					let _ = ResetEvent(Handle);
				}
				Pressed
			},
			None => false,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn keys(Down: &'static [u16]) -> impl Fn(u16) -> bool {
		move |Vk| Down.contains(&Vk)
	}

	#[test]
	fn the_chord_is_ctrl_shift_and_the_left_alt() {

		assert!(chord_pressed(&keys(&[VK_CONTROL.0, VK_SHIFT.0, VK_LMENU.0])));
		assert!(!chord_pressed(&keys(&[VK_CONTROL.0, VK_SHIFT.0])));
		assert!(!chord_pressed(&keys(&[VK_CONTROL.0, VK_LMENU.0])));
		assert!(!chord_pressed(&keys(&[VK_SHIFT.0, VK_LMENU.0])));
		assert!(!chord_pressed(&keys(&[])));

	}

	#[test]
	fn altgr_with_shift_is_not_the_chord() {

		assert!(!chord_pressed(&keys(&[VK_CONTROL.0, VK_SHIFT.0, VK_RMENU.0])));
		assert!(!chord_pressed(&keys(&[VK_CONTROL.0, VK_SHIFT.0, VK_LMENU.0, VK_RMENU.0])));

	}

	#[test]
	fn the_hotkey_backup_only_refuses_altgr() {

		assert!(hotkey_message_counts(&keys(&[])));
		assert!(hotkey_message_counts(&keys(&[VK_CONTROL.0, VK_SHIFT.0, VK_LMENU.0])));
		assert!(!hotkey_message_counts(&keys(&[VK_CONTROL.0, VK_SHIFT.0, VK_RMENU.0])));

	}
}

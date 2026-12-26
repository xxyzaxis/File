use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};

use parking_lot::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
	HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey, VkKeyScanW,
};
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, PostMessageW, RegisterClassW, TranslateMessage, WINDOW_EX_STYLE,
	WM_APP, WM_HOTKEY, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;

const WM_SET: u32 = WM_APP + 31;
const WM_SET_SECOND: u32 = WM_APP + 32;
const WM_SET_THIRD: u32 = WM_APP + 33;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyError {
	Invalid,
	Taken,
}

struct Hotkey {
	hwnd: isize,
	pending: Mutex<Option<(Option<(HOT_KEY_MODIFIERS, u32)>, Sender<Result<(), HotkeyError>>)>>,
	on_press: Mutex<Option<Box<dyn Fn() + Send>>>,
	pending_second: Mutex<Option<(Option<(HOT_KEY_MODIFIERS, u32)>, Sender<Result<(), HotkeyError>>)>>,
	on_press_second: Mutex<Option<Box<dyn Fn() + Send>>>,
	pending_third: Mutex<Option<(Option<(HOT_KEY_MODIFIERS, u32)>, Sender<Result<(), HotkeyError>>)>>,
	on_press_third: Mutex<Option<Box<dyn Fn() + Send>>>,
}

fn hotkey() -> &'static Hotkey {

	static H: OnceLock<Hotkey> = OnceLock::new();
	H.get_or_init(|| {
		let (Tx, Rx) = channel::<isize>();
		std::thread::Builder::new()
			.name("fw-hotkey".into())
			.spawn(move || unsafe {
				let Inst = GetModuleHandleW(None).unwrap_or_default();
				let Class = w!("foldwick.Hotkey");
				let Wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: Inst.into(), lpszClassName: Class, ..Default::default() };
				RegisterClassW(&Wc);
				let Hwnd = CreateWindowExW(WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0), Class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(Inst.into()), None)
					.map(|h| h.0 as isize)
					.unwrap_or(0);
				let _ = Tx.send(Hwnd);
				let mut Msg = MSG::default();
				while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
			})
			.expect("spawn hotkey thread");
		Hotkey {
			hwnd: Rx.recv().unwrap_or(0),
			pending: Mutex::new(None),
			on_press: Mutex::new(None),
			pending_second: Mutex::new(None),
			on_press_second: Mutex::new(None),
			pending_third: Mutex::new(None),
			on_press_third: Mutex::new(None),
		}
	})

}

fn apply_pending(Hwnd: HWND, Id: i32, Pending: &Mutex<Option<(Option<(HOT_KEY_MODIFIERS, u32)>, Sender<Result<(), HotkeyError>>)>>) {
	if let Some((Keys, Reply)) = Pending.lock().take() {
		unsafe {
			let _ = UnregisterHotKey(Some(Hwnd), Id);
		}
		let R = match Keys {
			None => Ok(()),
			Some((Mods, Vk)) => unsafe { RegisterHotKey(Some(Hwnd), Id, Mods | MOD_NOREPEAT, Vk) }.map_err(|_| HotkeyError::Taken),
		};
		let _ = Reply.send(R);
	}
}

unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {
	match Msg {
		WM_HOTKEY if Wp.0 as i32 == 0x5251i32 => {
			if let Some(F) = hotkey().on_press.lock().as_ref() {
				F();
			}
			LRESULT(0)
		}
		WM_HOTKEY if Wp.0 as i32 == 0x5252i32 => {
			if let Some(F) = hotkey().on_press_second.lock().as_ref() {
				F();
			}
			LRESULT(0)
		}
		WM_HOTKEY if Wp.0 as i32 == 0x5253i32 => {
			if let Some(F) = hotkey().on_press_third.lock().as_ref() {
				F();
			}
			LRESULT(0)
		}
		WM_SET_THIRD => {
			apply_pending(Hwnd, 0x5253i32, &hotkey().pending_third);
			LRESULT(0)
		}
		WM_SET => {
			apply_pending(Hwnd, 0x5251i32, &hotkey().pending);
			LRESULT(0)
		}
		WM_SET_SECOND => {
			apply_pending(Hwnd, 0x5252i32, &hotkey().pending_second);
			LRESULT(0)
		}
		_ => unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) },
	}
}

pub fn set_handler(F: impl Fn() + Send + 'static) {
	*hotkey().on_press.lock() = Some(Box::new(F));
}

pub fn set_second_handler(F: impl Fn() + Send + 'static) {
	*hotkey().on_press_second.lock() = Some(Box::new(F));
}

fn set_on(Pending: &Mutex<Option<(Option<(HOT_KEY_MODIFIERS, u32)>, Sender<Result<(), HotkeyError>>)>>, WmSet: u32, Keys: Option<&str>) -> Result<(), HotkeyError> {

	let Parsed = match Keys {
		None => None,
		Some(K) => Some(parse(K).ok_or(HotkeyError::Invalid)?),
	};
	let h = hotkey();
	if h.hwnd == 0 {
		return Err(HotkeyError::Taken);
	}
	let (Tx, Rx) = channel();
	*Pending.lock() = Some((Parsed, Tx));
	unsafe {
		let _ = PostMessageW(Some(HWND(h.hwnd as *mut _)), WmSet, WPARAM(0), LPARAM(0));
	}
	Rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(Err(HotkeyError::Taken))

}

pub fn set(Keys: Option<&str>) -> Result<(), HotkeyError> {
	set_on(&hotkey().pending, WM_SET, Keys)
}

pub fn set_second(Keys: Option<&str>) -> Result<(), HotkeyError> {
	set_on(&hotkey().pending_second, WM_SET_SECOND, Keys)
}

pub fn set_third_handler(F: impl Fn() + Send + 'static) {
	*hotkey().on_press_third.lock() = Some(Box::new(F));
}

pub fn set_third(Keys: Option<&str>) -> Result<(), HotkeyError> {
	set_on(&hotkey().pending_third, WM_SET_THIRD, Keys)
}

fn scanned_key(Scan: i16, Mods: HOT_KEY_MODIFIERS) -> Option<(HOT_KEY_MODIFIERS, u32)> {

	if Scan == -1 {
		return None;
	}
	let Needed = (Scan as u16 >> 8) as u8;
	if Needed & !0b111 != 0 {
		return None;
	}
	let mut Mods = Mods;
	if Needed & 1 != 0 {
		Mods |= MOD_SHIFT;
	}
	if Needed & 2 != 0 {
		Mods |= MOD_CONTROL;
	}
	if Needed & 4 != 0 {
		Mods |= MOD_ALT;
	}
	Some((Mods, (Scan & 0xFF) as u32))

}

pub fn parse(Keys: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {

	let Keys = Keys.trim().to_ascii_lowercase();
	let (ModsPart, Key) = match Keys.strip_suffix("--") {
		Some(M) => (M.to_string(), "-".to_string()),
		None => match Keys.rsplit_once('-') {
			Some((M, K)) => (M.to_string(), K.to_string()),
			None => (String::new(), Keys.clone()),
		},
	};
	let mut Mods = HOT_KEY_MODIFIERS(0);
	for M in ModsPart.split('-').filter(|M| !M.is_empty()) {
		Mods |= match M {
			"ctrl" => MOD_CONTROL,
			"alt" => MOD_ALT,
			"shift" => MOD_SHIFT,
			"win" => MOD_WIN,
			_ => return None,
		};
	}
	if Mods.0 == 0 {
		return None;
	}
	let Vk = match Key.as_str() {
		"space" => 0x20,
		"enter" => 0x0D,
		"tab" => 0x09,
		"backspace" => 0x08,
		"escape" => return None,
		"home" => 0x24,
		"end" => 0x23,
		"pageup" => 0x21,
		"pagedown" => 0x22,
		"insert" => 0x2D,
		"delete" => 0x2E,
		"left" => 0x25,
		"up" => 0x26,
		"right" => 0x27,
		"down" => 0x28,
		K if K.len() >= 2 && K.starts_with('f') && K[1..].parse::<u32>().is_ok_and(|N| (1..=24).contains(&N)) => 0x6F + K[1..].parse::<u32>().ok()?,
		K if K.chars().count() == 1 => {
			let C = K.chars().next()?;
			if C.is_ascii_alphanumeric() {
				C.to_ascii_uppercase() as u32
			} else {
				let (ScannedMods, Vk) = scanned_key(unsafe { VkKeyScanW(C as u16) }, Mods)?;
				Mods = ScannedMods;
				Vk
			}
		}
		_ => return None,
	};
	Some((Mods, Vk))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_shortcuts() {

		assert_eq!(parse("alt-space"), Some((MOD_ALT, 0x20)));
		assert_eq!(parse("ctrl-shift-k"), Some((MOD_CONTROL | MOD_SHIFT, 0x4B)));
		assert_eq!(parse("win-alt-f5"), Some((MOD_WIN | MOD_ALT, 0x74)));
		assert_eq!(parse("ctrl-1"), Some((MOD_CONTROL, 0x31)));
		assert_eq!(parse("space"), None);
		assert_eq!(parse("ctrl-nothing"), None);
		assert_eq!(parse("ctrl-escape"), None);
		assert_eq!(parse("@"), None);

	}

	#[test]
	fn a_scanned_character_keeps_the_modifiers_that_type_it() {

		assert_eq!(scanned_key(0x132, MOD_CONTROL), Some((MOD_CONTROL | MOD_SHIFT, 0x32)));
		assert_eq!(scanned_key(0x0BD, MOD_CONTROL), Some((MOD_CONTROL, 0xBD)));
		assert_eq!(scanned_key(0x645, MOD_ALT), Some((MOD_CONTROL | MOD_ALT, 0x45)));
		assert_eq!(scanned_key(0x645, MOD_CONTROL | MOD_ALT), Some((MOD_CONTROL | MOD_ALT, 0x45)));
		assert_eq!(scanned_key(-1, MOD_CONTROL), None);
		assert_eq!(scanned_key(0x832, MOD_CONTROL), None);

	}

	#[test]
	fn registers_and_drops() {

		assert_eq!(set(Some("ctrl-alt-shift-f23")), Ok(()));
		assert_eq!(set(None), Ok(()));
		assert_eq!(set(Some("space")), Err(HotkeyError::Invalid));

	}

	#[test]
	fn registers_and_drops_the_second() {

		assert_eq!(set_second(Some("ctrl-alt-shift-f22")), Ok(()));
		assert_eq!(set_second(None), Ok(()));
		assert_eq!(set_second(Some("space")), Err(HotkeyError::Invalid));

	}
}

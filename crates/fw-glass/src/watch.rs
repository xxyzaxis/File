use std::sync::OnceLock;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MENUPOPUPSTART, GetMessageW, MSG, TranslateMessage, WINEVENT_OUTOFCONTEXT};

use super::Cmd;

static HOOKED: OnceLock<bool> = OnceLock::new();

unsafe extern "system" fn on_foreground(_hook: HWINEVENTHOOK, _event: u32, _hwnd: HWND, _id_object: i32, _id_child: i32, _thread: u32, _time: u32) {
	super::send_if_running(Cmd::CareChanged);
}

unsafe extern "system" fn on_menu(_hook: HWINEVENTHOOK, _event: u32, _hwnd: HWND, _id_object: i32, _id_child: i32, _thread: u32, _time: u32) {
	super::send_if_running(Cmd::ScanNow);
}

pub(super) fn start() -> bool {

	if cfg!(test) {
		return false;
	}
	*HOOKED.get_or_init(|| {
		let (Tx, Rx) = std::sync::mpsc::channel::<bool>();
		let Spawned = std::thread::Builder::new().name("fw-glass-watch".into()).spawn(move || {
			let Hook = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT) };
			let _ = Tx.send(!Hook.is_invalid());
			if Hook.is_invalid() {
				return;
			}
			let MenuHook = unsafe { SetWinEventHook(EVENT_SYSTEM_MENUPOPUPSTART, EVENT_SYSTEM_MENUPOPUPSTART, None, Some(on_menu), 0, 0, WINEVENT_OUTOFCONTEXT) };
			let mut Msg = MSG::default();
			unsafe {
				while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
				let _ = UnhookWinEvent(Hook);
				if !MenuHook.is_invalid() {
					let _ = UnhookWinEvent(MenuHook);
				}
			}
		});
		let IsOk = Spawned.is_ok() && Rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(false);
		if !IsOk {
			log::info!("glass: the foreground window cannot be watched by an event; the engine keeps looking on its own clock");
		}
		IsOk
	})

}

pub(super) fn running() -> bool {
	HOOKED.get().copied().unwrap_or(false)
}

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Child;
use std::sync::OnceLock;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::System::JobObjects::*;

pub fn secret() -> Option<[u8; 24]> {

	let mut Bytes = [0; 24];
	unsafe { BCryptGenRandom(None, &mut Bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_ok().then_some(Bytes)

}

pub fn private_job(child: &Child) -> windows::core::Result<OwnedHandle> {

	let mut Limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
	Limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
	unsafe {
		let Job = CreateJobObjectW(None, None)?;
		let Owner = OwnedHandle::from_raw_handle(Job.0);
		SetInformationJobObject(Job, JobObjectExtendedLimitInformation, std::ptr::from_ref(&Limits).cast(), std::mem::size_of_val(&Limits) as u32)?;
		AssignProcessToJobObject(Job, HANDLE(child.as_raw_handle()))?;
		Ok(Owner)
	}

}

type SessionCheck = Box<dyn Fn(bool) -> Option<String> + Send + Sync>;
static CHECK: OnceLock<SessionCheck> = OnceLock::new();
static WINDOW: OnceLock<isize> = OnceLock::new();

pub fn set_session_check(Check: impl Fn(bool) -> Option<String> + Send + Sync + 'static) {
	let _ = CHECK.set(Box::new(Check));
}

pub fn watch_session() -> bool {

	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::UI::WindowsAndMessaging::*;
	use windows::core::w;
	if CHECK.get().is_none() { return false; }
	*WINDOW.get_or_init(|| {
		let (Tx, Rx) = std::sync::mpsc::channel();
		let Worker = std::thread::Builder::new().name("fw-drive-session".into()).spawn(move || unsafe {
			let Instance = GetModuleHandleW(None).unwrap_or_default();
			let Class = w!("foldwick.DriveSession");
			let Wc = WNDCLASSW { lpfnWndProc: Some(session_proc), hInstance: Instance.into(), lpszClassName: Class, ..Default::default() };
			RegisterClassW(&Wc);
			let Ok(Hwnd) = CreateWindowExW(WS_EX_TOOLWINDOW, Class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(Instance.into()), None) else { return };
			if Tx.send(Hwnd.0 as isize).is_err() { return; }
			let mut Msg = MSG::default();
			while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
				DispatchMessageW(&Msg);
			}
		});
		if Worker.is_err() { return 0; }
		Rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(0)
	}) != 0

}

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub fn clear_session_reason() {
	if let Some(&Raw) = WINDOW.get().filter(|&&H| H != 0) {
		unsafe { let _ = PostMessageW(Some(HWND(Raw as *mut _)), WM_APP, WPARAM(0), LPARAM(0)); }
	}
}

unsafe extern "system" fn session_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	use windows::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
	use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, WM_ENDSESSION, WM_QUERYENDSESSION};
	unsafe {
		match Msg {
			WM_QUERYENDSESSION => {
				let _ = ShutdownBlockReasonDestroy(Hwnd);
				if let Some(Reason) = CHECK.get().and_then(|Check| Check(false)) {
					let Reason = crate::wide::wide(Reason);
					let _ = ShutdownBlockReasonCreate(Hwnd, windows::core::PCWSTR(Reason.as_ptr()));
					return LRESULT(0);
				}
				LRESULT(1)
			}
			WM_ENDSESSION if Wp.0 != 0 => {
				if let Some(Check) = CHECK.get() { let _ = Check(true); }
				LRESULT(0)
			}
			WM_APP => {
				let _ = ShutdownBlockReasonDestroy(Hwnd);
				LRESULT(0)
			}
			_ => DefWindowProcW(Hwnd, Msg, Wp, Lp),
		}
	}

}

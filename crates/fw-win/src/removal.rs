use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Storage::FileSystem::{
	CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW,
	GetLogicalDrives, OPEN_EXISTING,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DBT_CUSTOMEVENT, DBT_DEVICEARRIVAL, DBT_DEVICEQUERYREMOVE, DBT_DEVICEQUERYREMOVEFAILED,
	DBT_DEVICEREMOVECOMPLETE, DBT_DEVICEREMOVEPENDING, DBT_DEVTYP_HANDLE, DEV_BROADCAST_HANDLE, DEV_BROADCAST_HDR,
	DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DispatchMessageW, GUID_IO_VOLUME_DISMOUNT, GUID_IO_VOLUME_DISMOUNT_FAILED,
	GUID_IO_VOLUME_LOCK, GUID_IO_VOLUME_LOCK_FAILED, GUID_IO_VOLUME_MOUNT, GUID_IO_VOLUME_UNLOCK, GetMessageW, HDEVNOTIFY, MSG,
	RegisterClassW, RegisterDeviceNotificationW,
	SetTimer, TranslateMessage, UnregisterDeviceNotification, WM_DEVICECHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW,
	WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::wide::wide;

type OnQuery = Box<dyn Fn(char, Sender<()>) + Send>;

struct Reg {
	handle: isize,
	notify: isize,
}

#[derive(Default)]
struct State {
	hwnd: isize,
	regs: HashMap<char, Reg>,
	released: HashMap<char, Instant>,
	refused: std::collections::HashSet<char>,
	let_go_of: std::collections::HashSet<char>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static CALLBACK: OnceLock<Mutex<Option<OnQuery>>> = OnceLock::new();
static STAYED: OnceLock<Box<dyn Fn(char) + Send + Sync>> = OnceLock::new();

const APP_WAIT: Duration = Duration::from_secs(3);
const SETTLE: Duration = Duration::from_millis(300);
const RELEASE_GRACE: Duration = Duration::from_secs(20);

fn state() -> &'static Mutex<State> {
	STATE.get_or_init(|| Mutex::new(State::default()))
}

pub fn start(OnQueryRemove: impl Fn(char, Sender<()>) + Send + 'static) {
	let _ = start_inner(OnQueryRemove);
}

pub fn on_stayed(F: impl Fn(char) + Send + Sync + 'static) {
	let _ = STAYED.set(Box::new(F));
}

fn start_inner(OnQueryRemove: impl Fn(char, Sender<()>) + Send + 'static) -> Option<std::sync::mpsc::Receiver<()>> {

	let Cb = CALLBACK.get_or_init(|| Mutex::new(None));
	{
		let mut c = Cb.lock();
		if c.is_some() {
			return None;
		}
		*c = Some(Box::new(OnQueryRemove));
	}
	let (Tx, Rx) = std::sync::mpsc::channel::<()>();
	let _ = std::thread::Builder::new().name("fw-removal".into()).spawn(move || unsafe {
		let Hinst = GetModuleHandleW(None).unwrap_or_default();
		let Class = w!("foldwick.DeviceRemoval");
		let Wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: Hinst.into(), lpszClassName: Class, ..Default::default() };
		RegisterClassW(&Wc);
		let Hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, Class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(Hinst.into()), None)
			.unwrap_or_default();
		state().lock().hwnd = Hwnd.0 as isize;
		sync(Hwnd);
		let _ = Tx.send(());
		SetTimer(Some(Hwnd), 1, 3000, None);
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	});
	Some(Rx)

}

fn system_drive() -> char {
	std::env::var("SystemDrive").ok().and_then(|S| S.chars().next()).unwrap_or('C').to_ascii_uppercase()
}

fn sync(Hwnd: HWND) {

	let Mask = unsafe { GetLogicalDrives() };
	let Sys = system_drive();
	let mut St = state().lock();
	St.released.retain(|L, T| T.elapsed() < RELEASE_GRACE && Mask & (1 << (*L as u8 - b'A')) != 0);
	St.refused.retain(|L| Mask & (1 << (*L as u8 - b'A')) != 0);
	let Gone: Vec<char> = St.regs.keys().copied().filter(|L| Mask & (1 << (*L as u8 - b'A')) == 0).collect();
	for L in Gone {
		if let Some(R) = St.regs.remove(&L) {
			unregister(R);
		}
	}
	for I in 0..26u8 {
		let L = (b'A' + I) as char;
		if Mask & (1 << I) == 0 || L == Sys || St.regs.contains_key(&L) || St.released.contains_key(&L) || St.refused.contains(&L) {
			continue;
		}
		match register(Hwnd, L) {
			Ok(Some(R)) => {
				St.regs.insert(L, R);
			}
			Ok(None) => {}
			Err(()) => {
				St.refused.insert(L);
			}
		}
	}
	St.let_go_of.retain(|L| Mask & (1 << (*L as u8 - b'A')) != 0);
	let Back: Vec<char> = St.let_go_of.iter().copied().filter(|L| St.regs.contains_key(L)).collect();
	for L in &Back {
		St.let_go_of.remove(L);
	}
	drop(St);
	if let Some(F) = STAYED.get() {
		Back.into_iter().for_each(F);
	}

}

fn register(Hwnd: HWND, Letter: char) -> Result<Option<Reg>, ()> {

	let Root = format!("{Letter}:\\");
	let Rw = wide(&Root);
	let T = unsafe { GetDriveTypeW(PCWSTR(Rw.as_ptr())) };
	if !matches!(T, 2 | 3 | 5) {
		return Ok(None);
	}
	unsafe {
		let H = CreateFileW(
			PCWSTR(Rw.as_ptr()),
			0,
			FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
			None,
			OPEN_EXISTING,
			FILE_FLAG_BACKUP_SEMANTICS,
			None,
		);
		let Ok(H) = H else { return Ok(None) };
		let mut Filter = DEV_BROADCAST_HANDLE {
			dbch_size: std::mem::size_of::<DEV_BROADCAST_HANDLE>() as u32,
			dbch_devicetype: DBT_DEVTYP_HANDLE.0,
			dbch_handle: H,
			..Default::default()
		};
		match RegisterDeviceNotificationW(HANDLE(Hwnd.0), &mut Filter as *mut _ as *const _, DEVICE_NOTIFY_WINDOW_HANDLE) {
			Ok(N) => Ok(Some(Reg { handle: H.0 as isize, notify: N.0 as isize })),
			Err(E) => {
				log::info!("{Letter}: can't watch for removal ({E}), not trying again");
				let _ = CloseHandle(H);
				Err(())
			}
		}
	}

}

fn unregister(R: Reg) {
	unsafe {
		let _ = UnregisterDeviceNotification(HDEVNOTIFY(R.notify as *mut _));
		let _ = CloseHandle(HANDLE(R.handle as *mut _));
	}
}

fn letter_for(handle: isize, Notify: isize) -> Option<char> {
	state().lock().regs.iter().find(|(_, R)| R.handle == handle || R.notify == Notify).map(|(L, _)| *L)
}

unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {
	match Msg {
		WM_TIMER => {
			sync(Hwnd);
			LRESULT(0)
		}
		WM_DEVICECHANGE => on_device_change(Hwnd, Wp.0 as u32, Lp),
		_ => unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) },
	}
}

fn on_device_change(Hwnd: HWND, Event: u32, Lp: LPARAM) -> LRESULT {

	let HandleInfo = || -> Option<(isize, isize)> {
		if Lp.0 == 0 {
			return None;
		}
		let Hdr = unsafe { &*(Lp.0 as *const DEV_BROADCAST_HDR) };
		if Hdr.dbch_devicetype != DBT_DEVTYP_HANDLE {
			return None;
		}
		let H = unsafe { &*(Lp.0 as *const DEV_BROADCAST_HANDLE) };
		Some((H.dbch_handle.0 as isize, H.dbch_hdevnotify.0 as isize))
	};
	match Event {
		DBT_DEVICEQUERYREMOVE => {
			if let Some(Letter) = HandleInfo().and_then(|(H, N)| letter_for(H, N)) {
				log::info!("{Letter}: Windows asks to remove it");
				let_go(Letter);
			}
			LRESULT(1)
		}
		DBT_CUSTOMEVENT => {
			let Told = HandleInfo().and_then(|(H, N)| {
				let Guid = unsafe { (*(Lp.0 as *const DEV_BROADCAST_HANDLE)).dbch_eventguid };
				Some((letter_for(H, N)?, volume_word(Guid.to_u128())?))
			});
			match Told {
				Some((Letter, VolumeWord::GetOutOfTheWay)) => {
					log::info!("{Letter}: a lock or dismount of it is announced");
					let_go(Letter);
				}
				Some((Letter, VolumeWord::ItStays)) => {
					state().lock().released.remove(&Letter);
					sync(Hwnd);
				}
				None => {}
			}
			LRESULT(1)
		}
		DBT_DEVICEQUERYREMOVEFAILED => {
			state().lock().released.clear();
			sync(Hwnd);
			LRESULT(1)
		}
		DBT_DEVICEREMOVECOMPLETE | DBT_DEVICEREMOVEPENDING | DBT_DEVICEARRIVAL => {
			sync(Hwnd);
			LRESULT(1)
		}
		_ => LRESULT(1),
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VolumeWord {
	GetOutOfTheWay,
	ItStays,
}

fn volume_word(Guid: u128) -> Option<VolumeWord> {

	let Is = |G: windows::core::GUID| G.to_u128() == Guid;
	if Is(GUID_IO_VOLUME_LOCK) || Is(GUID_IO_VOLUME_DISMOUNT) {
		Some(VolumeWord::GetOutOfTheWay)
	} else if Is(GUID_IO_VOLUME_LOCK_FAILED) || Is(GUID_IO_VOLUME_DISMOUNT_FAILED) || Is(GUID_IO_VOLUME_UNLOCK) || Is(GUID_IO_VOLUME_MOUNT) {
		Some(VolumeWord::ItStays)
	} else {
		None
	}

}

fn let_go(Letter: char) {

	if crate::ownfolder::leave_drive(Letter) {
		log::info!("{Letter}: is being removed; this process left its working directory on it");
	}
	{
		let mut St = state().lock();
		if let Some(R) = St.regs.remove(&Letter) {
			unregister(R);
		}
		St.released.insert(Letter, Instant::now());
		St.let_go_of.insert(Letter);
	}
	let (Tx, Rx) = std::sync::mpsc::channel();
	if let Some(Cb) = CALLBACK.get().and_then(|c| c.lock().as_ref().map(|F| F as *const OnQuery)) {
		unsafe { (*Cb)(Letter, Tx) };
		if Rx.recv_timeout(APP_WAIT).is_ok() {
			std::thread::sleep(SETTLE);
		}
	}

}

pub fn registered() -> Vec<char> {

	let mut V: Vec<char> = state().lock().regs.keys().copied().collect();
	V.sort();
	V

}

#[cfg(test)]
mod tests {
	use super::*;
	use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

	#[test]
	fn a_lock_or_dismount_means_out_of_the_way_and_their_failure_means_it_stays() {

		use windows::Win32::UI::WindowsAndMessaging::{GUID_IO_VOLUME_CHANGE, GUID_IO_VOLUME_NAME_CHANGE};
		assert_eq!(volume_word(GUID_IO_VOLUME_LOCK.to_u128()), Some(VolumeWord::GetOutOfTheWay));
		assert_eq!(volume_word(GUID_IO_VOLUME_DISMOUNT.to_u128()), Some(VolumeWord::GetOutOfTheWay));
		for G in [GUID_IO_VOLUME_LOCK_FAILED, GUID_IO_VOLUME_DISMOUNT_FAILED, GUID_IO_VOLUME_UNLOCK, GUID_IO_VOLUME_MOUNT] {
			assert_eq!(volume_word(G.to_u128()), Some(VolumeWord::ItStays));
		}
		assert_eq!(volume_word(GUID_IO_VOLUME_CHANGE.to_u128()), None);
		assert_eq!(volume_word(GUID_IO_VOLUME_NAME_CHANGE.to_u128()), None);
		assert_eq!(volume_word(0), None);

	}

	#[test]
	fn query_remove_releases_and_failed_removal_reregisters() {

		let (SeenTx, SeenRx) = std::sync::mpsc::channel::<char>();
		let SeenTx = Mutex::new(SeenTx);
		let (StayedTx, StayedRx) = std::sync::mpsc::channel::<char>();
		on_stayed(move |L| {
			let _ = StayedTx.send(L);
		});
		if let Some(Ready) = start_inner(move |L, Ack| {
			let _ = SeenTx.lock().send(L);
			let _ = Ack.send(());
		}) {
			let _ = Ready.recv_timeout(Duration::from_secs(5));
		}
		let Regs = registered();
		let Some(&Letter) = Regs.first() else {
			eprintln!("no non-system volume on this machine; skipped");
			return;
		};
		let (Hwnd, handle, Notify) = {
			let St = state().lock();
			let R = &St.regs[&Letter];
			(St.hwnd, R.handle, R.notify)
		};
		let mut Msg = DEV_BROADCAST_HANDLE {
			dbch_size: std::mem::size_of::<DEV_BROADCAST_HANDLE>() as u32,
			dbch_devicetype: DBT_DEVTYP_HANDLE.0,
			dbch_handle: HANDLE(handle as *mut _),
			dbch_hdevnotify: HDEVNOTIFY(Notify as *mut _),
			..Default::default()
		};
		let Hwnd = HWND(Hwnd as *mut _);
		let R = unsafe {
			SendMessageW(Hwnd, WM_DEVICECHANGE, Some(WPARAM(DBT_DEVICEQUERYREMOVE as usize)), Some(LPARAM(&mut Msg as *mut _ as isize)))
		};
		assert_eq!(R.0, 1, "removal allowed");
		assert_eq!(SeenRx.recv_timeout(Duration::from_secs(1)).unwrap(), Letter);
		assert!(!registered().contains(&Letter), "handle released");
		unsafe { SendMessageW(Hwnd, WM_TIMER, Some(WPARAM(1)), Some(LPARAM(0))) };
		assert!(!registered().contains(&Letter));
		unsafe { SendMessageW(Hwnd, WM_DEVICECHANGE, Some(WPARAM(DBT_DEVICEQUERYREMOVEFAILED as usize)), Some(LPARAM(&mut Msg as *mut _ as isize))) };
		assert!(registered().contains(&Letter), "watched again after a failed removal");
		assert_eq!(StayedRx.recv_timeout(Duration::from_secs(1)).unwrap(), Letter, "and the app is told it stayed (issue 5738)");

	}
}

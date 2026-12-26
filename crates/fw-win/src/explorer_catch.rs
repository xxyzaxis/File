use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::WindowsAndMessaging::{
	DispatchMessageW, EVENT_OBJECT_SHOW, GA_ROOT, GWL_EXSTYLE, GetAncestor, GetMessageW, GetWindowLongPtrW, KillTimer, LWA_ALPHA, MSG, OBJID_WINDOW,
	PostMessageW, SW_HIDE, SW_SHOW, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, ShowWindow, TranslateMessage, WINEVENT_OUTOFCONTEXT,
	WINEVENT_SKIPOWNPROCESS, WM_CLOSE, WM_TIMER, WS_EX_LAYERED,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caught {
	pub folder: PathBuf,
	pub selected: Option<PathBuf>,
}

static ON: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
static QUIET_UNTIL: AtomicU64 = AtomicU64::new(0);
static HANDLER: Mutex<Option<Box<dyn Fn(Caught) + Send>>> = Mutex::new(None);

const SETTLE: Duration = Duration::from_millis(600);
const GIVE_UP: Duration = Duration::from_secs(4);

fn now_ms() -> u64 {
	SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn quiet_for(d: Duration) {

	let Until = now_ms() + d.as_millis() as u64;
	QUIET_UNTIL.store(Until, Ordering::Relaxed);
	let _ = std::fs::write(quiet_log(), Until.to_string());

}

fn quiet_log() -> PathBuf {
	std::env::temp_dir().join("foldwick-explorer-quiet.txt")
}

fn quiet_until_in(Text: &str) -> u64 {
	Text.trim().parse().unwrap_or(0)
}

fn quiet_now() -> bool {

	let Now = now_ms();
	if Now < QUIET_UNTIL.load(Ordering::Relaxed) {
		return true;
	}
	std::fs::read_to_string(quiet_log()).is_ok_and(|Text| Now < quiet_until_in(&Text))

}

pub fn set(On: bool, Found: impl Fn(Caught) + Send + 'static) {

	ON.store(On, Ordering::Relaxed);
	if !On {
		return;
	}
	if let Ok(mut H) = HANDLER.lock() {
		*H = Some(Box::new(Found));
	}
	if STARTED.swap(true, Ordering::Relaxed) {
		return;
	}
	std::thread::Builder::new().name("explorer-catch".into()).spawn(run).ok();

}

thread_local! {
	static SEEN: std::cell::RefCell<HashSet<isize>> = std::cell::RefCell::new(HashSet::new());
	static WAITING: std::cell::RefCell<Vec<(isize, Instant)>> = const { std::cell::RefCell::new(Vec::new()) };
	static VEILED: std::cell::RefCell<Vec<(isize, Option<isize>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, Hwnd: HWND, IdObject: i32, IdChild: i32, _: u32, _: u32) {

	if IdObject != OBJID_WINDOW.0 || IdChild != 0 || Hwnd.is_invalid() || !ON.load(Ordering::Relaxed) {
		return;
	}
	if unsafe { GetAncestor(Hwnd, GA_ROOT) } != Hwnd || crate::look::target::class_of(Hwnd) != "CabinetWClass" {
		return;
	}
	let Key = Hwnd.0 as isize;
	if !SEEN.with(|S| S.borrow_mut().insert(Key)) {
		return;
	}
	if quiet_now() {
		return;
	}
	let veil = veil(Hwnd);
	VEILED.with(|V| V.borrow_mut().push((Key, veil)));
	WAITING.with(|W| W.borrow_mut().push((Key, Instant::now())));

}

fn veil(Hwnd: HWND) -> Option<isize> {
	unsafe {
		let Ex = GetWindowLongPtrW(Hwnd, GWL_EXSTYLE);
		if Ex & WS_EX_LAYERED.0 as isize == 0 {
			let _ = SetWindowLongPtrW(Hwnd, GWL_EXSTYLE, Ex | WS_EX_LAYERED.0 as isize);
		}
		if SetLayeredWindowAttributes(Hwnd, windows::Win32::Foundation::COLORREF(0), 0, LWA_ALPHA).is_ok() {
			return Some(Ex);
		}
		let _ = SetWindowLongPtrW(Hwnd, GWL_EXSTYLE, Ex);
		let _ = ShowWindow(Hwnd, SW_HIDE);
		None
	}
}

fn give_back(Key: isize) {

	let Hwnd = HWND(Key as *mut _);
	let How = VEILED.with(|V| {
		let mut V = V.borrow_mut();
		let At = V.iter().position(|(K, _)| *K == Key);
		At.map(|I| V.remove(I).1)
	});
	unsafe {
		match How {
			Some(Some(Ex)) => {
				let _ = SetLayeredWindowAttributes(Hwnd, windows::Win32::Foundation::COLORREF(0), 255, LWA_ALPHA);
				if Ex & WS_EX_LAYERED.0 as isize == 0 {
					let _ = SetWindowLongPtrW(Hwnd, GWL_EXSTYLE, Ex);
				}
			}
			_ => {
				let _ = ShowWindow(Hwnd, SW_SHOW);
			}
		}
	}

}

fn run() {

	let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
	let Hook = unsafe {
		SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
	};
	if Hook.is_invalid() {
		log::warn!("explorer catch: the window hook could not be set");
		return;
	}
	let Timer = unsafe { SetTimer(None, 0, 200, None) };
	let mut Msg = MSG::default();
	while unsafe { GetMessageW(&mut Msg, None, 0, 0) }.as_bool() {
		if Msg.message == WM_TIMER {
			look_at_waiting();
			continue;
		}
		unsafe {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	}
	let _ = unsafe { KillTimer(None, Timer) };

}

fn look_at_waiting() {

	let Due: Vec<(isize, Instant)> = WAITING.with(|W| W.borrow().iter().copied().filter(|(_, T)| T.elapsed() >= SETTLE).collect());
	for (Key, First) in Due {
		if !ON.load(Ordering::Relaxed) {
			for (K, _) in WAITING.with(|W| std::mem::take(&mut *W.borrow_mut())) {
				give_back(K);
			}
			return;
		}
		let Hwnd = HWND(Key as *mut _);
		use crate::look::target::ExplorerPlace;
		let Done = match crate::look::target::explorer_place_now(Key) {
			ExplorerPlace::Folder(c) => {
				VEILED.with(|V| V.borrow_mut().retain(|(K, _)| *K != Key));
				let _ = unsafe { PostMessageW(Some(Hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
				log::info!("explorer catch: took over {:?}", c.folder);
				if let Ok(H) = HANDLER.lock()
					&& let Some(F) = H.as_ref()
				{
					F(c);
				}
				true
			}
			ExplorerPlace::Elsewhere => {
				give_back(Key);
				true
			}
			ExplorerPlace::NotReady => {
				let Over = First.elapsed() >= GIVE_UP;
				if Over {
					give_back(Key);
				}
				Over
			}
		};
		if Done {
			WAITING.with(|W| W.borrow_mut().retain(|(K, _)| *K != Key));
		}
	}

}

pub fn args_for(c: &Caught) -> Vec<std::ffi::OsString> {
	match &c.selected {
		Some(Item) if Item.parent() == Some(c.folder.as_path()) => {
			let mut a = std::ffi::OsString::from("/select,");
			a.push(Item.as_os_str());
			vec![a]
		}
		_ => vec![c.folder.clone().into_os_string()],
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_shared_quiet_note_reads_back() {

		assert_eq!(quiet_until_in("1797838378000"), 1797838378000);
		assert_eq!(quiet_until_in(" 1797838378000\n"), 1797838378000);
		assert_eq!(quiet_until_in(""), 0);
		assert_eq!(quiet_until_in("soon"), 0);

	}

	#[test]
	fn a_selected_item_of_the_folder_is_selected_and_anything_else_opens_the_folder() {

		let c = |F: &str, S: Option<&str>| Caught { folder: PathBuf::from(F), selected: S.map(PathBuf::from) };
		assert_eq!(args_for(&c(r"C:\Downloads", Some(r"C:\Downloads\a.zip"))), vec![std::ffi::OsString::from(r"/select,C:\Downloads\a.zip")]);
		assert_eq!(args_for(&c(r"C:\Downloads", None)), vec![std::ffi::OsString::from(r"C:\Downloads")]);
		assert_eq!(args_for(&c(r"C:\Downloads", Some(r"D:\x\a.zip"))), vec![std::ffi::OsString::from(r"C:\Downloads")]);

	}
}

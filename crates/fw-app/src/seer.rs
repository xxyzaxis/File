use std::borrow::Cow;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, Once};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COPYDATA};
use windows::core::{PCWSTR, w};

const MIN_INTERVAL: Duration = Duration::from_millis(200);
const START_WAIT: Duration = Duration::from_secs(6);

fn normalize_path(path: &Path) -> Cow<'_, str> {

	let S = path.to_string_lossy();
	if let Some(Unc) = S.strip_prefix(r"\\?\UNC\") {
		Cow::Owned(format!(r"\\{Unc}"))
	} else if let Some(Rest) = S.strip_prefix(r"\\?\") {
		Cow::Owned(Rest.to_string())
	} else {
		S
	}

}

fn encode_path(path: &Path) -> Vec<u16> {

	let Norm = normalize_path(path);
	std::ffi::OsStr::new(Norm.as_ref()).encode_wide().chain(std::iter::once(0)).collect()

}

fn seer_window() -> Option<HWND> {
	unsafe { FindWindowW(w!("SeerWindowClass"), PCWSTR::null()) }.ok().filter(|H| !H.is_invalid())
}

fn send_copydata(Hwnd: HWND, Cmd: usize, Wide: Option<&[u16]>, TimeoutMs: u32) -> Option<usize> {

	let (Cb, Ptr) = match Wide {
		Some(Buf) => ((Buf.len() * std::mem::size_of::<u16>()) as u32, Buf.as_ptr() as *mut std::ffi::c_void),
		None => (0, std::ptr::null_mut()),
	};
	let Cds = COPYDATASTRUCT { dwData: Cmd, cbData: Cb, lpData: Ptr };
	let mut Result = 0usize;
	let IsOk = unsafe {
		SendMessageTimeoutW(
			Hwnd,
			WM_COPYDATA,
			WPARAM(0),
			LPARAM(&Cds as *const _ as isize),
			SMTO_ABORTIFHUNG,
			TimeoutMs,
			Some(&mut Result),
		)
	};
	(IsOk.0 != 0).then_some(Result)

}

fn is_visible() -> bool {
	seer_window().and_then(|H| send_copydata(H, 5004usize, None, 1000u32)).is_some_and(|R| R != 0)
}

fn invoke(path: &Path) -> bool {

	let Some(Hwnd) = seer_window() else { return false };
	let Wide = encode_path(path);
	send_copydata(Hwnd, 5000usize, Some(&Wide), 5000u32).is_some()

}

fn desktop_exe() -> Option<PathBuf> {

	let mut Places = Vec::new();
	for Var in ["ProgramFiles", "ProgramFiles(x86)"] {
		if let Some(D) = std::env::var_os(Var) {
			Places.push(PathBuf::from(D).join(r"Seer\Seer.exe"));
		}
	}
	if let Some(D) = std::env::var_os("LOCALAPPDATA") {
		let Base = PathBuf::from(D);
		Places.push(Base.join(r"Programs\Seer\Seer.exe"));
		Places.push(Base.join(r"Seer\Seer.exe"));
	}
	Places.into_iter().find(|P| P.is_file()).or_else(|| fw_win::editors::registered_program("Seer", "Seer.exe"))

}

fn start() -> bool {
	desktop_exe().is_some_and(|Exe| std::process::Command::new(Exe).spawn().is_ok())
}

pub fn toggle(path: &Path) -> bool {

	if invoke(path) {
		return true;
	}
	if !start() {
		log::warn!("seer: not running and could not be started");
		return false;
	}
	let Until = Instant::now() + START_WAIT;
	while Instant::now() < Until {
		std::thread::sleep(Duration::from_millis(150));
		if invoke(path) {
			return true;
		}
	}
	log::warn!("seer: started, but SeerWindowClass did not appear");
	false

}

fn should_follow(path: &Path, Shown: Option<&Path>, Visible: bool) -> bool {
	Visible && Shown.is_none_or(|S| !S.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Request {
	Space(PathBuf),
	Follow(PathBuf),
}

fn enqueue_pending(Slot: &mut Option<Request>, Req: Request) {

	if matches!(Req, Request::Follow(_)) && matches!(Slot, Some(Request::Space(_))) {
		return;
	}
	*Slot = Some(Req);

}

static USED: AtomicBool = AtomicBool::new(false);
static FOLLOWED: Mutex<Option<PathBuf>> = Mutex::new(None);
static PENDING: Mutex<Option<Request>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();
static WORKER_STARTED: Once = Once::new();

fn ensure_worker() {
	WORKER_STARTED.call_once(|| {
		let _ = std::thread::Builder::new().name("seer-ipc".into()).spawn(worker_loop);
	});
}

fn worker_loop() {

	let mut LastInvoke: Option<Instant> = None;
	let mut Shown: Option<PathBuf> = None;
	loop {
		let mut Req = {
			let mut Guard = PENDING.lock().unwrap_or_else(|E| E.into_inner());
			while Guard.is_none() {
				Guard = WAKE.wait(Guard).unwrap_or_else(|E| E.into_inner());
			}
			Guard.take().unwrap()
		};
		while let Some(Prev) = LastInvoke
			&& let Some(Wait) = MIN_INTERVAL.checked_sub(Prev.elapsed())
		{
			if matches!(Req, Request::Follow(_)) {
				let Guard = PENDING.lock().unwrap_or_else(|E| E.into_inner());
				let (mut Guard, _) = WAKE.wait_timeout(Guard, Wait).unwrap_or_else(|E| E.into_inner());
				if let Some(Newer) = Guard.take() {
					Req = Newer;
				}
			} else {
				std::thread::sleep(Wait);
			}
		}
		match Req {
			Request::Space(path) => {
				let IsOk = toggle(&path);
				log::info!("seer: Space on {} -> {}", path.display(), if IsOk { "sent" } else { "not reached" });
				LastInvoke = Some(Instant::now());
				if IsOk {
					USED.store(true, Ordering::Relaxed);
					Shown = is_visible().then_some(path);
				}
			}
			Request::Follow(path) => {
				let Visible = is_visible();
				if !Visible {
					Shown = None;
					continue;
				}
				if !should_follow(&path, Shown.as_deref(), true) {
					continue;
				}
				if invoke(&path) {
					LastInvoke = Some(Instant::now());
					Shown = is_visible().then_some(path);
				}
			}
		}
	}

}

pub fn space(path: PathBuf) {

	*FOLLOWED.lock().unwrap_or_else(|E| E.into_inner()) = Some(path.clone());
	ensure_worker();
	enqueue_pending(&mut PENDING.lock().unwrap_or_else(|E| E.into_inner()), Request::Space(path));
	WAKE.notify_one();

}

pub fn selection_is(path: &Path) {

	if !USED.load(Ordering::Relaxed) {
		return;
	}
	let mut Last = FOLLOWED.lock().unwrap_or_else(|E| E.into_inner());
	if Last.as_deref() == Some(path) {
		return;
	}
	*Last = Some(path.to_path_buf());
	drop(Last);
	ensure_worker();
	enqueue_pending(&mut PENDING.lock().unwrap_or_else(|E| E.into_inner()), Request::Follow(path.to_path_buf()));
	WAKE.notify_one();

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn normalize_path_strips_verbatim_prefixes() {

		assert_eq!(normalize_path(Path::new(r"C:\A folder\photo.jpg")), r"C:\A folder\photo.jpg");
		assert_eq!(normalize_path(Path::new(r"\\?\C:\A folder\photo.jpg")), r"C:\A folder\photo.jpg");
		assert_eq!(normalize_path(Path::new(r"\\?\UNC\server\share\a.txt")), r"\\server\share\a.txt");

	}

	#[test]
	fn encode_path_is_utf16_with_trailing_nul() {

		let Wide = encode_path(Path::new(r"\\?\C:\a.txt"));
		let Expected: Vec<u16> = r"C:\a.txt".encode_utf16().chain(std::iter::once(0)).collect();
		assert_eq!(Wide, Expected);

	}

	#[test]
	fn follow_skips_when_hidden_or_already_shown() {

		let A = Path::new(r"C:\dir\a.txt");
		let AUpper = Path::new(r"c:\DIR\A.TXT");
		let B = Path::new(r"C:\dir\b.txt");
		assert!(!should_follow(B, Some(A), false), "hidden preview must not be opened by moving selection");
		assert!(!should_follow(A, Some(A), true), "re-sending the shown file would toggle Seer closed");
		assert!(!should_follow(AUpper, Some(A), true), "Windows paths match case-insensitively");
		assert!(should_follow(B, Some(A), true));
		assert!(should_follow(B, None, true));

	}

	#[test]
	fn pending_follow_does_not_overwrite_space() {

		let mut Slot = None;
		enqueue_pending(&mut Slot, Request::Follow(PathBuf::from(r"C:\a")));
		enqueue_pending(&mut Slot, Request::Follow(PathBuf::from(r"C:\b")));
		assert_eq!(Slot, Some(Request::Follow(PathBuf::from(r"C:\b"))), "rapid follows coalesce to latest");

		enqueue_pending(&mut Slot, Request::Space(PathBuf::from(r"C:\c")));
		enqueue_pending(&mut Slot, Request::Follow(PathBuf::from(r"C:\d")));
		assert_eq!(Slot, Some(Request::Space(PathBuf::from(r"C:\c"))), "follow must not drop an unhandled Space");

	}

	#[test]
	#[ignore]
	fn manual_toggle() {

		let P = PathBuf::from(std::env::var("FW_SEER_PATH").unwrap());
		println!("window {:?}, visible {}", seer_window(), is_visible());
		println!("toggle -> {}, visible {}", toggle(&P), is_visible());

	}
}

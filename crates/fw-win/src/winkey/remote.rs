use std::sync::Mutex;

const BROWSERS: &[&str] = &["chrome.exe", "msedge.exe", "brave.exe", "vivaldi.exe", "opera.exe", "chromium.exe"];

const CLIENTS: &[&str] = &["mstsc.exe", "msrdc.exe", "msrdcw.exe"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExeKind {
	RemoteClient,
	Browser,
	Other,
}

fn classify_exe(Exe: &str) -> ExeKind {

	let File = Exe.rsplit(['\\', '/']).next().unwrap_or(Exe).trim().to_ascii_lowercase();
	if File.is_empty() {
		return ExeKind::Other;
	}
	if CLIENTS.contains(&File.as_str()) || File.starts_with("remoting_") || File.starts_with("remote_assistance_host") {
		return ExeKind::RemoteClient;
	}
	if BROWSERS.contains(&File.as_str()) {
		return ExeKind::Browser;
	}
	ExeKind::Other

}

fn title_is_crd(Title: &str) -> bool {
	Title.to_ascii_lowercase().contains("chrome remote desktop")
}

pub fn is_remote_client(Exe: &str, Title: &str) -> bool {
	match classify_exe(Exe) {
		ExeKind::RemoteClient => true,
		ExeKind::Browser => title_is_crd(Title),
		ExeKind::Other => false,
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ForegroundCache {
	entry: Option<(usize, u32, ExeKind)>,
}

impl ForegroundCache {
	fn cached(&self, Hwnd: usize, Pid: u32) -> Option<ExeKind> {
		match self.entry {
			Some((H, P, Kind)) if H == Hwnd && P == Pid => Some(Kind),
			_ => None,
		}
	}

	fn store(&mut self, Hwnd: usize, Pid: u32, Kind: ExeKind) {
		self.entry = Some((Hwnd, Pid, Kind));
	}

	fn clear(&mut self) {
		self.entry = None;
	}

	#[cfg(test)]
	fn resolve(
		&mut self,
		Hwnd: usize,
		Pid: u32,
		ReadExe: impl FnOnce() -> Option<String>,
		ReadTitle: impl FnOnce() -> String,
	) -> bool {

		if Hwnd == 0 || Pid == 0 {
			self.clear();
			return false;
		}
		let Kind = match self.cached(Hwnd, Pid) {
			Some(Kind) => Kind,
			None => {
				let Kind = ReadExe().as_deref().map_or(ExeKind::Other, classify_exe);
				self.store(Hwnd, Pid, Kind);
				Kind
			}
		};
		match Kind {
			ExeKind::RemoteClient => true,
			ExeKind::Browser => title_is_crd(&ReadTitle()),
			ExeKind::Other => false,
		}

	}
}

static FOREGROUND_CACHE: Mutex<ForegroundCache> = Mutex::new(ForegroundCache { entry: None });

fn read_process_kind(Pid: u32) -> ExeKind {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
	unsafe {
		let Ok(P) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) else { return ExeKind::Other };
		let mut Buf = [0u16; 1024];
		let mut N = Buf.len() as u32;
		let IsOk = QueryFullProcessImageNameW(P, PROCESS_NAME_WIN32, windows::core::PWSTR(Buf.as_mut_ptr()), &mut N).is_ok();
		let _ = CloseHandle(P);
		if !IsOk {
			return ExeKind::Other;
		}
		let Exe = String::from_utf16_lossy(&Buf[..N as usize]);
		classify_exe(&Exe)
	}

}

pub fn foreground_is_remote_client() -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};
	unsafe {
		let H = GetForegroundWindow();
		if H.0.is_null() {
			FOREGROUND_CACHE.lock().unwrap_or_else(|E| E.into_inner()).clear();
			return false;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(H, Some(&mut Pid));
		if Pid == 0 {
			FOREGROUND_CACHE.lock().unwrap_or_else(|E| E.into_inner()).clear();
			return false;
		}
		let Hwnd = H.0 as usize;
		let Cached = FOREGROUND_CACHE.lock().unwrap_or_else(|E| E.into_inner()).cached(Hwnd, Pid);
		let Kind = match Cached {
			Some(Kind) => Kind,
			None => {
				let Kind = read_process_kind(Pid);
				FOREGROUND_CACHE.lock().unwrap_or_else(|E| E.into_inner()).store(Hwnd, Pid, Kind);
				Kind
			}
		};
		match Kind {
			ExeKind::RemoteClient => true,
			ExeKind::Browser => {
				let mut T = [0u16; 256];
				let Len = GetWindowTextW(H, &mut T);
				let Title = String::from_utf16_lossy(&T[..Len.max(0) as usize]);
				title_is_crd(&Title)
			}
			ExeKind::Other => false,
		}
	}

}

#[cfg(test)]
mod tests {
	use super::{ForegroundCache, is_remote_client};

	#[test]
	fn the_windows_remote_desktop_clients_are_known_by_their_program() {

		assert!(is_remote_client(r"C:\Windows\System32\mstsc.exe", ""));
		assert!(is_remote_client(r"C:\Program Files\Remote Desktop\msrdc.exe", "PC - Remote Desktop"));
		assert!(is_remote_client("MSRDCW.EXE", ""));

	}

	#[test]
	fn chrome_remote_desktop_is_a_browser_window_with_its_title() {

		assert!(is_remote_client(r"C:\Program Files\Google\Chrome\Application\chrome.exe", "OFFICE-PC - Chrome Remote Desktop"));
		assert!(is_remote_client("msedge.exe", "chrome remote desktop"));
		assert!(!is_remote_client("chrome.exe", "Wikipedia - Google Chrome"), "an ordinary tab keeps Alt+Tab ours");
		assert!(!is_remote_client("notepad.exe", "Chrome Remote Desktop notes.txt"), "the title alone is not enough");

	}

	#[test]
	fn the_host_side_programs_of_chrome_remote_desktop_count() {

		assert!(is_remote_client(r"C:\Program Files (x86)\Google\Chrome Remote Desktop\130.0\remoting_desktop.exe", ""));
		assert!(is_remote_client("remote_assistance_host_uiaccess.exe", ""));

	}

	#[test]
	fn other_programs_and_empty_names_are_not_remote_clients() {

		assert!(!is_remote_client("", "Chrome Remote Desktop"));
		assert!(!is_remote_client(r"C:\Windows\explorer.exe", ""));
		assert!(!is_remote_client("foldwick.exe", "Remote Desktop"));

	}

	#[test]
	fn foreground_cache_reuses_same_hwnd_and_pid_and_still_rereads_browser_title() {

		let mut Cache = ForegroundCache::default();
		let mut ExeReads = 0u32;
		let mut TitleReads = 0u32;

		assert!(!Cache.resolve(0x100, 10, || { ExeReads += 1; Some(r"C:\Windows\notepad.exe".into()) }, || { TitleReads += 1; String::new() }));
		assert_eq!((ExeReads, TitleReads), (1, 0));

		assert!(!Cache.resolve(0x100, 10, || { ExeReads += 1; Some(r"C:\Windows\mstsc.exe".into()) }, || { TitleReads += 1; String::new() }));
		assert_eq!((ExeReads, TitleReads), (1, 0));

		assert!(!Cache.resolve(0x200, 20, || { ExeReads += 1; Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe".into()) }, || { TitleReads += 1; "Docs - Google Chrome".into() }));
		assert_eq!((ExeReads, TitleReads), (2, 1));
		assert!(Cache.resolve(0x200, 20, || { ExeReads += 1; None }, || { TitleReads += 1; "OFFICE-PC - Chrome Remote Desktop".into() }));
		assert_eq!((ExeReads, TitleReads), (2, 2), "browser cache hit still re-checks the tab title");
		assert!(!Cache.resolve(0x200, 20, || { ExeReads += 1; None }, || { TitleReads += 1; "Inbox - Google Chrome".into() }));
		assert_eq!((ExeReads, TitleReads), (2, 3));

	}

	#[test]
	fn foreground_cache_invalidates_on_new_hwnd_recycled_pid_or_missing_window() {

		let mut Cache = ForegroundCache::default();
		let mut ExeReads = 0u32;
		let mut TitleReads = 0u32;

		assert!(Cache.resolve(0x300, 30, || { ExeReads += 1; Some(r"C:\Windows\System32\mstsc.exe".into()) }, || { TitleReads += 1; String::new() }));
		assert!(Cache.resolve(0x300, 30, || { ExeReads += 1; None }, || { TitleReads += 1; String::new() }));
		assert_eq!((ExeReads, TitleReads), (1, 0));

		assert!(!Cache.resolve(0x300, 31, || { ExeReads += 1; Some("notepad.exe".into()) }, || { TitleReads += 1; String::new() }));
		assert_eq!(ExeReads, 2);

		assert!(Cache.resolve(0x301, 31, || { ExeReads += 1; Some("msrdc.exe".into()) }, || { TitleReads += 1; String::new() }));
		assert_eq!(ExeReads, 3);

		assert!(!Cache.resolve(0, 31, || { ExeReads += 1; Some("mstsc.exe".into()) }, || String::new()));
		assert!(!Cache.resolve(0x301, 31, || { ExeReads += 1; Some("notepad.exe".into()) }, || String::new()));
		assert_eq!(ExeReads, 4);

	}
}

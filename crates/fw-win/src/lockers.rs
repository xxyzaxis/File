use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, ERROR_MORE_DATA, ERROR_SUCCESS, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_READ, TerminateProcess};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE};
use windows_core::BOOL;
use windows::Win32::System::RestartManager::{CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources, RmStartSession};
use windows::core::{PCWSTR, PWSTR};

use crate::wide::wide;

pub const MAX_FILES: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locker {
	pub pid: u32,
	pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldFile {
	pub path: PathBuf,
	pub lockers: Vec<Locker>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Holdings {
	pub files: Vec<HeldFile>,
	pub folder_lockers: Vec<Locker>,
	pub partial: bool,
}

pub fn who_holds(Paths: &[PathBuf]) -> anyhow::Result<Vec<Locker>> {

	let Dirs: Vec<PathBuf> = Paths.iter().filter(|P| P.is_dir()).cloned().collect();
	let mut Out = holding_files(Paths)?;
	for L in working_in(&Dirs) {
		if !Out.iter().any(|O| O.pid == L.pid) {
			Out.push(L);
		}
	}
	Out.sort_by(|a, B| a.name.to_lowercase().cmp(&B.name.to_lowercase()));
	Ok(Out)

}

pub fn holdings(Paths: &[PathBuf]) -> anyhow::Result<Holdings> {

	let mut Out = Holdings::default();
	let mut Dirs: Vec<PathBuf> = Vec::new();
	for P in Paths {
		if !P.is_dir() {
			let Lockers = query(std::slice::from_ref(P))?;
			if !Lockers.is_empty() {
				Out.files.push(HeldFile { path: P.clone(), lockers: Lockers });
			}
			continue;
		}
		Dirs.push(P.clone());
		let Scan = scan_folder(P);
		let mut Partial = Scan.partial;
		if Scan.files.is_empty() {
			Out.partial |= Partial;
			continue;
		}
		let Overall = query(&Scan.files)?;
		if !Overall.is_empty() {
			let mut Candidates: Vec<PathBuf> = Scan.files.iter().filter(|F| held_open(F)).cloned().collect();
			if Candidates.len() > 64usize {
				Candidates.truncate(64usize);
				Partial = true;
			}
			for F in Candidates {
				match query(std::slice::from_ref(&F)) {
					Ok(Lockers) if !Lockers.is_empty() => Out.files.push(HeldFile { path: F, lockers: Lockers }),
					Ok(_) => {}
					Err(E) => log::warn!("lockers: could not ask about {}: {E:#}", F.display()),
				}
			}
			let Named = |Pid: u32| Out.files.iter().any(|F| F.lockers.iter().any(|L| L.pid == Pid));
			for L in Overall {
				if !Named(L.pid) {
					push_locker(&mut Out.folder_lockers, L);
				}
			}
		}
		Out.partial |= Partial;
	}
	for L in working_in(&Dirs) {
		if !Out.files.iter().any(|F| F.lockers.iter().any(|X| X.pid == L.pid)) {
			push_locker(&mut Out.folder_lockers, L);
		}
	}
	Out.files.sort_by(|a, B| a.path.to_string_lossy().to_lowercase().cmp(&B.path.to_string_lossy().to_lowercase()));
	Out.folder_lockers.sort_by(|a, B| a.name.to_lowercase().cmp(&B.name.to_lowercase()));
	Ok(Out)

}

fn push_locker(List: &mut Vec<Locker>, L: Locker) {
	if !List.iter().any(|X| X.pid == L.pid) {
		List.push(L);
	}
}

fn held_open(File: &Path) -> bool {

	use std::os::windows::fs::OpenOptionsExt;

	match std::fs::OpenOptions::new().read(true).share_mode(0).custom_flags(0x0010_0000u32).open(File) {
		Ok(_) => false,
		Err(E) => E.kind() != std::io::ErrorKind::NotFound,
	}

}

fn holding_files(Paths: &[PathBuf]) -> anyhow::Result<Vec<Locker>> {
	query(&files_of(Paths))
}

fn query(Files: &[PathBuf]) -> anyhow::Result<Vec<Locker>> {

	if Files.is_empty() {
		return Ok(Vec::new());
	}
	holders_with(&Files, std::time::Instant::now() + ONE_BY_ONE, &in_session)

}

const ONE_BY_ONE: std::time::Duration = std::time::Duration::from_millis(1500);

fn holders_with(Files: &[PathBuf], Until: std::time::Instant, Ask: &dyn Fn(&[PathBuf]) -> anyhow::Result<Vec<Locker>>) -> anyhow::Result<Vec<Locker>> {

	let Refused = match Ask(Files) {
		Ok(Found) => return Ok(Found),
		Err(E) if Files.len() < 2 => return Err(E),
		Err(E) => E,
	};
	let mut Out: Vec<Locker> = Vec::new();
	let mut Told = false;
	for F in Files.iter().take(64usize) {
		if std::time::Instant::now() >= Until {
			break;
		}
		if let Ok(Found) = Ask(std::slice::from_ref(F)) {
			Told = true;
			for L in Found {
				if !Out.iter().any(|O| O.pid == L.pid) {
					Out.push(L);
				}
			}
		}
	}
	if Told { Ok(Out) } else { Err(Refused) }

}

pub fn who_holds_within(Paths: &[PathBuf], Limit: std::time::Duration) -> Vec<Locker> {

	let Owned = Paths.to_vec();
	match within(Limit, move || who_holds(&Owned)) {
		Some(Ok(Found)) => Found,
		Some(Err(E)) => {
			log::info!("in use: the programs holding {} item(s) could not be told: {E:#}", Paths.len());
			Vec::new()
		}
		None => {
			log::warn!("in use: Windows did not name the programs holding {} item(s) within {Limit:?}; asking without the list", Paths.len());
			Vec::new()
		}
	}

}

pub fn holdings_within(Paths: &[PathBuf], Limit: std::time::Duration) -> Holdings {

	let Owned = Paths.to_vec();
	match within(Limit, move || holdings(&Owned)) {
		Some(Ok(Found)) => Found,
		Some(Err(E)) => {
			log::info!("in use: the programs holding {} item(s) could not be told: {E:#}", Paths.len());
			Holdings::default()
		}
		None => {
			log::warn!("in use: Windows did not name the programs holding {} item(s) within {Limit:?}; asking without the list", Paths.len());
			Holdings::default()
		}
	}

}

fn within<T: Send + 'static>(Limit: std::time::Duration, Job: impl FnOnce() -> T + Send + 'static) -> Option<T> {

	let (Tx, Rx) = std::sync::mpsc::channel();
	std::thread::Builder::new()
		.name("fw-lockers".into())
		.spawn(move || {
			let _ = Tx.send(Job());
		})
		.ok()?;
	Rx.recv_timeout(Limit).ok()

}

fn in_session(Files: &[PathBuf]) -> anyhow::Result<Vec<Locker>> {

	let mut Session = 0u32;
	let mut Key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
	let R = unsafe { RmStartSession(&mut Session, None, PWSTR(Key.as_mut_ptr())) };
	anyhow::ensure!(R == ERROR_SUCCESS, "Restart Manager did not start: {}", R.0);
	let Out = list(Session, Files);
	unsafe {
		let _ = RmEndSession(Session);
	}
	Out

}

fn list(Session: u32, Files: &[PathBuf]) -> anyhow::Result<Vec<Locker>> {

	let Wides: Vec<Vec<u16>> = Files.iter().map(|F| wide(F)).collect();
	let Names: Vec<PCWSTR> = Wides.iter().map(|W| PCWSTR(W.as_ptr())).collect();
	for Part in Names.chunks(256) {
		let R = unsafe { RmRegisterResources(Session, Some(Part), None, None) };
		anyhow::ensure!(R == ERROR_SUCCESS, "Restart Manager did not take the files: {}", R.0);
	}
	let mut Infos: Vec<RM_PROCESS_INFO> = Vec::new();
	for _ in 0..4 {
		let (mut Needed, mut Count, mut Reasons) = (0u32, Infos.len() as u32, 0u32);
		let Ptr = if Infos.is_empty() { None } else { Some(Infos.as_mut_ptr()) };
		let R = unsafe { RmGetList(Session, &mut Needed, &mut Count, Ptr, &mut Reasons) };
		if R == ERROR_SUCCESS {
			Infos.truncate(Count as usize);
			return Ok(lockers_of(&Infos));
		}
		anyhow::ensure!(R == ERROR_MORE_DATA, "Restart Manager gave no list: {}", R.0);
		Infos = vec![RM_PROCESS_INFO::default(); Needed as usize + 4];
	}
	anyhow::bail!("the list of programs kept changing")

}

fn lockers_of(Infos: &[RM_PROCESS_INFO]) -> Vec<Locker> {

	let mut Out: Vec<Locker> = Vec::new();
	for I in Infos {
		let N = I.strAppName.iter().position(|&c| c == 0).unwrap_or(I.strAppName.len());
		let Name = String::from_utf16_lossy(&I.strAppName[..N]);
		let Pid = I.Process.dwProcessId;
		if !Out.iter().any(|L| L.pid == Pid) {
			Out.push(Locker { pid: Pid, name: Name });
		}
	}
	Out.sort_by(|a, B| a.name.to_lowercase().cmp(&B.name.to_lowercase()));
	Out

}

fn files_of(Paths: &[PathBuf]) -> Vec<PathBuf> {

	let mut Out = Vec::new();
	for P in Paths {
		if P.is_dir() {
			Out.extend(scan_folder(P).files);
		} else {
			Out.push(P.clone());
		}
		if Out.len() >= MAX_FILES {
			Out.truncate(MAX_FILES);
			break;
		}
	}
	Out

}

struct Scan {
	files: Vec<PathBuf>,
	partial: bool,
}

fn scan_folder(Dir: &Path) -> Scan {

	let mut Files = Vec::new();
	let mut Partial = false;
	walk(Dir, 0, MAX_FILES, 4usize, &mut Files, &mut Partial);
	Scan { files: Files, partial: Partial }

}

fn walk(Dir: &Path, Depth: usize, MaxFiles: usize, MaxDepth: usize, Out: &mut Vec<PathBuf>, Partial: &mut bool) {

	if Out.len() >= MaxFiles {
		*Partial = true;
		return;
	}
	let Ok(Rd) = std::fs::read_dir(Dir) else {
		*Partial = true;
		return;
	};
	let mut Sub = Vec::new();
	for E in Rd.flatten() {
		let Ok(t) = E.file_type() else {
			*Partial = true;
			continue;
		};
		if t.is_dir() {
			if !t.is_symlink() {
				if Depth < MaxDepth {
					Sub.push(E.path());
				} else {
					*Partial = true;
				}
			}
		} else if Out.len() < MaxFiles {
			Out.push(E.path());
		} else {
			*Partial = true;
			return;
		}
	}
	for D in Sub {
		if Out.len() >= MaxFiles {
			*Partial = true;
			return;
		}
		walk(&D, Depth + 1, MaxFiles, MaxDepth, Out, Partial);
	}

}

#[link(name = "ntdll")]
unsafe extern "system" {
	fn NtQueryInformationProcess(process: HANDLE, class: u32, info: *mut core::ffi::c_void, len: u32, ret: *mut u32) -> i32;
}

pub fn working_in(Dirs: &[PathBuf]) -> Vec<Locker> {

	let mut Out = Vec::new();
	if Dirs.is_empty() {
		return Out;
	}
	let Dirs: Vec<String> = Dirs.iter().map(|D| D.to_string_lossy().trim_end_matches('\\').to_lowercase()).collect();
	for (Pid, Name) in processes() {
		if Pid <= 4 {
			continue;
		}
		if let Some(Cwd) = working_folder(Pid) {
			if Dirs.iter().any(|D| inside(&Cwd, D)) {
				Out.push(Locker { pid: Pid, name: Name });
			}
		}
	}
	Out

}

fn inside(Cwd: &str, Dir: &str) -> bool {

	let Cwd = Cwd.trim_end_matches('\\').to_lowercase();
	Cwd == Dir || Cwd.strip_prefix(Dir).is_some_and(|Rest| Rest.starts_with('\\'))

}

fn processes() -> Vec<(u32, String)> {

	let mut Out = Vec::new();
	unsafe {
		let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Out };
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut More = Process32FirstW(Snap, &mut E).is_ok();
		while More {
			let N = E.szExeFile.iter().position(|&c| c == 0).unwrap_or(E.szExeFile.len());
			Out.push((E.th32ProcessID, String::from_utf16_lossy(&E.szExeFile[..N])));
			More = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
	}
	Out

}

fn working_folder(Pid: u32) -> Option<String> {

	#[repr(C)]
	#[derive(Default)]
	struct Basic {
		exit_status: isize,
		peb: usize,
		affinity: usize,
		priority: isize,
		pid: usize,
		parent: usize,
	}
	unsafe {
		let H = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, Pid).ok()?;
		let Read = |At: usize, Buf: *mut core::ffi::c_void, Len: usize| {
			let mut Got = 0usize;
			ReadProcessMemory(H, At as *const _, Buf, Len, Some(&mut Got)).is_ok() && Got == Len
		};
		let R = (|| {
			let mut B = Basic::default();
			let mut Ret = 0u32;
			if NtQueryInformationProcess(H, 0, &mut B as *mut _ as *mut _, std::mem::size_of::<Basic>() as u32, &mut Ret) != 0 || B.peb == 0 {
				return None;
			}
			let mut Params = 0usize;
			if !Read(B.peb + 0x20, &mut Params as *mut _ as *mut _, 8) || Params == 0 {
				return None;
			}
			let (mut Len, mut Buf) = (0u16, 0usize);
			if !Read(Params + 0x38, &mut Len as *mut _ as *mut _, 2) || !Read(Params + 0x40, &mut Buf as *mut _ as *mut _, 8) || Len == 0 || Len % 2 != 0 || Buf == 0 {
				return None;
			}
			let mut Text = vec![0u16; (Len / 2) as usize];
			Read(Buf, Text.as_mut_ptr() as *mut _, Len as usize).then(|| String::from_utf16_lossy(&Text))
		})();
		let _ = CloseHandle(H);
		R
	}

}

pub fn can_close(L: &Locker) -> bool {

	const NEVER: [&str; 10] =
		["explorer.exe", "windows explorer", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "svchost.exe", "dwm.exe", "system"];
	L.pid != std::process::id() && L.pid > 4 && !NEVER.contains(&L.name.to_lowercase().as_str())

}

pub fn ask_to_close(Pid: u32) -> usize {

	unsafe extern "system" fn each(H: HWND, Lp: LPARAM) -> BOOL {

		unsafe {
			let St = &mut *(Lp.0 as *mut (u32, usize));
			let mut Pid = 0u32;
			GetWindowThreadProcessId(H, Some(&mut Pid));
			let Free = GetWindow(H, GW_OWNER).map_or(true, |O| O.is_invalid() || !IsWindowVisible(O).as_bool());
			if Pid == St.0 && IsWindowVisible(H).as_bool() && Free {
				let _ = PostMessageW(Some(H), WM_CLOSE, WPARAM(0), LPARAM(0));
				St.1 += 1;
			}
		}
		BOOL(1)

	}
	let mut St = (Pid, 0usize);
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut St as *mut _ as isize));
	}
	St.1

}

pub fn end(Pid: u32) -> anyhow::Result<()> {

	unsafe {
		let H = OpenProcess(PROCESS_TERMINATE, false, Pid)?;
		let R = TerminateProcess(H, 1);
		let _ = CloseHandle(H);
		R?;
	}
	Ok(())

}

pub fn began_after(Pid: u32, When: std::time::SystemTime) -> bool {

	use windows::Win32::Foundation::FILETIME;
	let Made = unsafe {
		let Ok(H) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) else { return false };
		let (mut Made, mut B, mut c, mut D) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
		let IsOk = windows::Win32::System::Threading::GetProcessTimes(H, &mut Made, &mut B, &mut c, &mut D).is_ok();
		let _ = CloseHandle(H);
		if !IsOk {
			return false;
		}
		((Made.dwHighDateTime as u64) << 32) | Made.dwLowDateTime as u64
	};
	let Ok(Since) = When.duration_since(std::time::UNIX_EPOCH) else { return false };
	Made > 116_444_736_000_000_000 + (Since.as_nanos() / 100) as u64

}

pub fn running(Pid: u32) -> bool {
	unsafe {
		let Ok(H) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) else { return false };
		let mut Code = 0u32;
		let Alive = GetExitCodeProcess(H, &mut Code).is_ok() && Code == 259;
		let _ = CloseHandle(H);
		Alive
	}
}

#[cfg(test)]
mod tests {
	use std::io::Write;

	#[test]
	fn a_program_that_began_later_is_told_from_the_one_that_was_found() {

		let Now = std::time::SystemTime::now();
		assert!(!super::began_after(std::process::id(), Now));
		assert!(super::began_after(std::process::id(), Now - std::time::Duration::from_secs(30 * 24 * 3600)));

	}

	#[test]
	fn a_file_held_open_names_the_program_that_holds_it() {

		let Dir = std::env::temp_dir().join(format!("fw-lockers-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join("held.txt");
		let mut F = std::fs::File::create(&path).unwrap();
		F.write_all(b"x").unwrap();
		let Held = super::who_holds(&[path.clone()]).unwrap();
		assert!(Held.iter().any(|l| l.pid == std::process::id()), "{Held:?}");
		drop(F);
		let Free = super::who_holds(&[path.clone()]).unwrap();
		assert!(!Free.iter().any(|l| l.pid == std::process::id()), "{Free:?}");
		let F2 = std::fs::File::open(&path).unwrap();
		let ByFolder = super::who_holds(&[Dir.clone()]).unwrap();
		assert!(ByFolder.iter().any(|l| l.pid == std::process::id()), "{ByFolder:?}");
		drop(F2);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_program_working_in_a_folder_is_named_for_it() {

		use std::os::windows::process::CommandExt;
		let Base = std::env::temp_dir().join(format!("fw-lockers-cwd-{}", std::process::id()));
		let Inner = Base.join("work").join("deeper");
		std::fs::create_dir_all(&Inner).unwrap();
		std::fs::create_dir_all(Base.join("worker")).unwrap();
		let mut Child = std::process::Command::new("powershell")
			.args(["-NoProfile", "-NonInteractive", "-Command", "Start-Sleep 20"])
			.current_dir(&Inner)
			.creation_flags(0x08000000)
			.spawn()
			.unwrap();
		let Pid = Child.id();
		let Held = |D: &std::path::Path| super::working_in(&[D.to_path_buf()]).iter().any(|L| L.pid == Pid);
		let Seen = (0..100).any(|_| {
			std::thread::sleep(std::time::Duration::from_millis(50));
			Held(&Inner)
		});
		let (Parent, Beside) = (Held(&Base.join("work")), Held(&Base.join("worker")));
		let H = super::holdings(&[Base.clone()]).unwrap();
		let FolderLevel = H.folder_lockers.iter().any(|L| L.pid == Pid);
		let Files = H.files.len();
		let _ = Child.kill();
		let _ = Child.wait();
		let _ = std::fs::remove_dir_all(&Base);
		assert!(Seen, "the child's own folder");
		assert!(Parent, "the folder around it");
		assert!(!Beside, "a folder whose name only starts the same");
		assert!(FolderLevel, "folder-level holder: {:?}", H.folder_lockers);
		assert_eq!(Files, 0, "no held files were invented");

	}

	#[test]
	fn an_open_file_is_found_without_restart_manager() {

		let Dir = std::env::temp_dir().join(format!("fw-lockers-open-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let (Held, Free) = (Dir.join("held.txt"), Dir.join("free.txt"));
		let F = std::fs::File::create(&Held).unwrap();
		std::fs::write(&Free, b"x").unwrap();
		assert!(super::held_open(&Held), "somebody has it open");
		assert!(!super::held_open(&Free), "nobody has it open");
		assert!(!super::held_open(&Dir.join("missing.txt")), "a missing file is not held");
		drop(F);
		assert!(!super::held_open(&Held), "closed");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_folder_scan_says_when_it_stopped_early() {

		let Dir = std::env::temp_dir().join(format!("fw-lockers-scan-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("sub")).unwrap();
		for Name in ["a.txt", "b.txt", "c.txt", "sub/inner.txt"] {
			std::fs::write(Dir.join(Name), b"x").unwrap();
		}
		let Scan = |MaxFiles, MaxDepth| {
			let mut Files = Vec::new();
			let mut Partial = false;
			super::walk(&Dir, 0, MaxFiles, MaxDepth, &mut Files, &mut Partial);
			(Files.len(), Partial)
		};
		assert_eq!(Scan(10, 4), (4, false), "everything fits");
		assert_eq!(Scan(4, 4), (4, false), "exactly the limit is not partial");
		assert_eq!(Scan(3, 4), (3, true), "one file over the limit");
		assert_eq!(Scan(10, 0), (3, true), "a subfolder beyond the depth limit");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn each_held_file_is_named_with_its_own_program() {

		let Dir = std::env::temp_dir().join(format!("fw-lockers-items-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("logs")).unwrap();
		std::fs::create_dir_all(Dir.join("docs")).unwrap();
		let Log = Dir.join("logs").join("latest.log");
		let Doc = Dir.join("docs").join("notes.docx");
		std::fs::write(&Log, b"x").unwrap();
		std::fs::write(&Doc, b"x").unwrap();
		std::fs::write(Dir.join("free.txt"), b"x").unwrap();
		let HeldLog = std::fs::File::create(&Log).unwrap();
		let HeldDoc = std::fs::File::create(&Doc).unwrap();
		let H = super::holdings(&[Dir.clone()]).unwrap();
		drop(HeldLog);
		drop(HeldDoc);
		let Rel: Vec<String> = H
			.files
			.iter()
			.map(|F| F.path.strip_prefix(&Dir).unwrap().to_string_lossy().replace('\\', "/"))
			.collect();
		assert_eq!(Rel, ["docs/notes.docx", "logs/latest.log"]);
		for F in &H.files {
			assert!(F.lockers.iter().any(|l| l.pid == std::process::id()), "{F:?}");
		}
		assert!(H.folder_lockers.is_empty(), "every holder was matched to its file: {:?}", H.folder_lockers);
		assert!(!H.partial, "a small folder is not partial");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn inside_is_the_folder_or_below_it() {

		assert!(super::inside(r"C:\A\b\", r"c:\a\b"));
		assert!(super::inside(r"C:\A\b\c", r"c:\a\b"));
		assert!(!super::inside(r"C:\A\bc", r"c:\a\b"));

	}

	#[test]
	fn the_shell_and_this_program_are_not_closed() {

		use super::{Locker, can_close};
		assert!(!can_close(&Locker { pid: 1234, name: "explorer.exe".into() }));
		assert!(!can_close(&Locker { pid: std::process::id(), name: "foldwick.exe".into() }));
		assert!(can_close(&Locker { pid: 1234, name: "Code.exe".into() }));

	}
	#[test]
	fn a_refused_file_does_not_hide_the_holders_of_the_others() {

		use std::path::PathBuf;
		use std::time::{Duration, Instant};
		let Files: Vec<PathBuf> = ["a.tmp", "bad.tmp", "b.tmp"].iter().map(PathBuf::from).collect();
		let Ask = |Set: &[PathBuf]| -> anyhow::Result<Vec<super::Locker>> {
			anyhow::ensure!(!Set.iter().any(|f| f.ends_with("bad.tmp")), "gave no list: 6");
			Ok(vec![super::Locker { pid: 7, name: "Chrome".into() }])
		};
		let Far = Instant::now() + Duration::from_secs(60);
		let Found = super::holders_with(&Files, Far, &Ask).unwrap();
		assert_eq!(Found, vec![super::Locker { pid: 7, name: "Chrome".into() }], "told once, though two files name it");
		let Bad = vec![PathBuf::from("bad.tmp"), PathBuf::from("x/bad.tmp")];
		assert!(super::holders_with(&Bad, Far, &Ask).is_err());
		assert!(super::holders_with(&Bad[..1], Far, &Ask).is_err());
		assert!(super::holders_with(&Files, Instant::now() - Duration::from_millis(1), &Ask).is_err());
		assert_eq!(super::holders_with(&Files[..1], Far, &Ask).unwrap().len(), 1);

	}

	#[test]
	fn the_wait_for_an_answer_has_an_end() {

		use std::time::{Duration, Instant};
		let t = Instant::now();
		assert_eq!(super::within(Duration::from_millis(50), || { std::thread::sleep(Duration::from_secs(3)); 1 }), None);
		assert!(t.elapsed() < Duration::from_secs(2), "the caller went on without the answer");
		assert_eq!(super::within(Duration::from_secs(5), || 2), Some(2));

	}
}

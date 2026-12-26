use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, ERROR_ELEVATION_REQUIRED, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TOKEN_STATISTICS, TokenElevationType, TokenElevationTypeLimited, TokenStatistics};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLongPathNameW};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Registry::{
	HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_BINARY, REG_DWORD,
	REG_EXPAND_SZ, REG_SZ, RegCloseKey, RegDeleteValueW, RegEnumValueW, RegOpenKeyExW, RegQueryInfoKeyW,
};
use windows::Win32::System::SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW};
use windows::Win32::System::Threading::{
	CreateProcessW, GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess, OpenProcessToken, PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
	FOLDERID_CommonStartup, FOLDERID_Startup, KF_FLAG_DEFAULT, SEE_MASK_DOENVSUBST, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
	SHELLEXECUTEINFOW, SHGetKnownFolderPath, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CLEANBOOT, SW_SHOWNORMAL};
use windows::core::{GUID, PCWSTR, PWSTR};

use super::collect::{FolderFile, Machine, ProcessSnapshot, RegistryRead, RunningImages, RunningSet, ShortcutData, Shortcuts, StartupFolders, collect};
use super::command::{Environment, Files, expand_with};
use super::gate::ShellModeToken;
use super::model::{Hive, Presence, RegData, RegValue, Source, SourceKind, StartupEntry, View};
use super::plan::PlanOptions;
use super::run::{LaunchError, LaunchOutcome, LaunchRequest, Launcher, Pacer, RunOnceStore, SessionMarker};
use crate::wide::{from_wide, wide};

const SHELL_LIMIT: Duration = Duration::from_secs(5);
const LAUNCH_LIMIT: Duration = Duration::from_secs(15);
const NETWORK_PROBE_LIMIT: Duration = Duration::from_secs(3);

const MAX_VALUE_BYTES: u32 = 4 * 1024 * 1024;

pub fn is_safe_mode() -> bool {
	unsafe { GetSystemMetrics(SM_CLEANBOOT) != 0 }
}

pub fn session_options() -> PlanOptions {
	PlanOptions { safe_mode: is_safe_mode(), ..PlanOptions::default() }
}

pub fn list() -> Vec<StartupEntry> {
	collect(&Machine {
		registry: &SystemRegistry,
		folders: &SystemFolders,
		shortcuts: &SystemShortcuts::default(),
		processes: &SystemProcesses,
		files: &SystemFiles::default(),
		env: &SystemEnv,
	})
}

fn root_of(Hive: Hive) -> HKEY {
	match Hive {
		Hive::CurrentUser => HKEY_CURRENT_USER,
		Hive::LocalMachine => HKEY_LOCAL_MACHINE,
	}
}

fn view_flag(view: View) -> windows::Win32::System::Registry::REG_SAM_FLAGS {
	match view {
		View::Native => KEY_WOW64_64KEY,
		View::Wow32 => KEY_WOW64_32KEY,
	}
}

fn decode_value(Ty: u32, Bytes: &[u8]) -> RegData {

	let Text = |b: &[u8]| {
		let Units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
		from_wide(&Units)
	};
	if Ty == REG_SZ.0 {
		RegData::Sz(Text(Bytes))
	} else if Ty == REG_EXPAND_SZ.0 {
		RegData::ExpandSz(Text(Bytes))
	} else if Ty == REG_BINARY.0 {
		RegData::Binary(Bytes.to_vec())
	} else if Ty == REG_DWORD.0 && Bytes.len() == 4 {
		RegData::Dword(u32::from_le_bytes([Bytes[0], Bytes[1], Bytes[2], Bytes[3]]))
	} else {
		RegData::Other(Ty)
	}

}

pub struct SystemRegistry;

impl RegistryRead for SystemRegistry {
	fn values(&self, Hive: Hive, view: View, Key: &str) -> Option<Vec<RegValue>> {

		let Sub = wide(Key);
		let mut H = HKEY::default();
		unsafe {
			if RegOpenKeyExW(root_of(Hive), PCWSTR(Sub.as_ptr()), None, KEY_QUERY_VALUE | view_flag(view), &mut H) != ERROR_SUCCESS {
				return None;
			}
			let Out = enum_values(H);
			let _ = RegCloseKey(H);
			Some(Out)
		}

	}
}

unsafe fn enum_values(H: HKEY) -> Vec<RegValue> {

	let (mut Count, mut MaxName, mut MaxData) = (0u32, 0u32, 0u32);
	let Info = unsafe { RegQueryInfoKeyW(H, None, None, None, None, None, None, Some(&mut Count), Some(&mut MaxName), Some(&mut MaxData), None, None) };
	if Info != ERROR_SUCCESS {
		return Vec::new();
	}
	let MaxData = MaxData.min(MAX_VALUE_BYTES);
	let mut NameBuf = vec![0u16; MaxName as usize + 2];
	let mut DataBuf = vec![0u8; MaxData as usize + 2];
	let mut Out = Vec::new();
	for I in 0..Count {
		let mut NameLen = NameBuf.len() as u32;
		let mut DataLen = DataBuf.len() as u32;
		let mut Ty = 0u32;
		let R = unsafe { RegEnumValueW(H, I, Some(PWSTR(NameBuf.as_mut_ptr())), &mut NameLen, None, Some(&mut Ty), Some(DataBuf.as_mut_ptr()), Some(&mut DataLen)) };
		if R == ERROR_NO_MORE_ITEMS {
			break;
		}
		if R == ERROR_MORE_DATA {
			if let Some(Name) = NameBuf.get(..NameLen as usize) {
				Out.push(RegValue { name: String::from_utf16_lossy(Name), data: RegData::Other(Ty) });
			}
			continue;
		}
		if R != ERROR_SUCCESS {
			continue;
		}
		let Name = String::from_utf16_lossy(&NameBuf[..(NameLen as usize).min(NameBuf.len())]);
		if Name.is_empty() {
			continue;
		}
		Out.push(RegValue { name: Name, data: decode_value(Ty, &DataBuf[..(DataLen as usize).min(DataBuf.len())]) });
	}
	Out

}

fn known_folder(Id: GUID) -> Option<PathBuf> {
	crate::sta::call(SHELL_LIMIT, move || unsafe {
		let P = SHGetKnownFolderPath(&Id, KF_FLAG_DEFAULT, None).ok()?;
		let S = P.to_string().ok();
		windows::Win32::System::Com::CoTaskMemFree(Some(P.0 as *const _));
		S.map(PathBuf::from)
	})
	.flatten()
}

pub struct SystemFolders;

impl StartupFolders for SystemFolders {
	fn files(&self, Source: Source) -> Option<Vec<FolderFile>> {

		use std::os::windows::fs::MetadataExt;

		let Id = match Source {
			Source::StartupFolderUser => FOLDERID_Startup,
			Source::StartupFolderCommon => FOLDERID_CommonStartup,
			_ => return None,
		};
		let Dir = known_folder(Id)?;
		let mut Out = Vec::new();
		for Entry in std::fs::read_dir(&Dir).ok()?.flatten() {
			let Ok(Meta) = Entry.metadata() else { continue };
			if Meta.is_dir() {
				continue;
			}
			Out.push(FolderFile {
				name: Entry.file_name().to_string_lossy().into_owned(),
				path: Entry.path().to_string_lossy().into_owned(),
				hidden: Meta.file_attributes() & 0x2u32 != 0,
			});
		}
		Some(Out)

	}
}

#[derive(Default)]
pub(crate) struct GiveUp(Cell<bool>);

impl GiveUp {
	pub(crate) fn through<T>(&self, Ask: impl FnOnce() -> Option<T>) -> Option<T> {

		if self.0.get() {
			return None;
		}
		let Answer = Ask();
		if Answer.is_none() {
			self.0.set(true);
		}
		Answer

	}
}

#[derive(Default)]
pub struct SystemShortcuts {
	gave_up: GiveUp,
}

impl Shortcuts for SystemShortcuts {
	fn read(&self, path: &str) -> Option<ShortcutData> {

		let P = PathBuf::from(path);
		let D = self.gave_up.through(|| crate::sta::call(SHELL_LIMIT, move || crate::shortcut::details(&P).ok()))??;
		Some(ShortcutData { target: D.target, args: D.args, working_dir: D.working_dir, show: D.show, run_as_admin: D.run_as_admin })

	}
}

#[link(name = "kernel32")]
unsafe extern "system" {
	fn ProcessIdToSessionId(process_id: u32, session_id: *mut u32) -> i32;
}

fn session_of(Pid: u32) -> Option<u32> {

	let mut S = 0u32;
	(unsafe { ProcessIdToSessionId(Pid, &mut S) } != 0).then_some(S)

}

pub struct SystemProcesses;

impl RunningImages for SystemProcesses {
	fn images(&self) -> Vec<String> {
		self.snapshot().images
	}

	fn snapshot(&self) -> ProcessSnapshot {

		let mut Out = ProcessSnapshot::default();
		unsafe {
			let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Out };
			let Ours = session_of(GetCurrentProcessId());
			let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
			let mut More = Process32FirstW(Snap, &mut E).is_ok();
			while More {
				let Pid = E.th32ProcessID;
				if Pid != 0 && Ours.is_some() && session_of(Pid) == Ours {
					match crate::tasklist::exe_of(Pid) {
						Some(P) => Out.images.push(P.to_string_lossy().into_owned()),
						None => Out.unreadable_names.push(from_wide(&E.szExeFile)),
					}
				}
				More = Process32NextW(Snap, &mut E).is_ok();
			}
			let _ = CloseHandle(Snap);
		}
		Out

	}
}

pub(crate) fn is_network_path(path: &str, drive_is_remote: impl Fn(char) -> bool) -> bool {

	let P = path.trim_start();
	if let Some(Rest) = P.strip_prefix(r"\\?\") {
		return Rest.get(..4).is_some_and(|U| U.eq_ignore_ascii_case(r"UNC\"));
	}
	if P.starts_with(r"\\") || P.starts_with("//") {
		return true;
	}
	let b = P.as_bytes();
	b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() && drive_is_remote(b[0] as char)

}

fn drive_is_remote(Letter: char) -> bool {

	let Root = wide(format!("{Letter}:\\"));
	unsafe { GetDriveTypeW(PCWSTR(Root.as_ptr())) == 4u32 }

}

#[derive(Default)]
pub struct SystemFiles {
	network_down: GiveUp,
}

impl SystemFiles {
	fn probe(&self, path: &str, Want: impl Fn(&std::fs::Metadata) -> bool + Send + 'static) -> bool {

		if path.contains('\0') {
			return false;
		}
		if !is_network_path(path, drive_is_remote) {
			return std::fs::metadata(path).is_ok_and(|M| Want(&M));
		}
		let P = path.to_string();
		let Answer = self.network_down.through(|| {
			let (Tx, Rx) = std::sync::mpsc::channel();
			std::thread::spawn(move || {
				let _ = Tx.send(std::fs::metadata(&P).is_ok_and(|M| Want(&M)));
			});
			Rx.recv_timeout(NETWORK_PROBE_LIMIT).ok()
		});
		Answer.unwrap_or(false)

	}
}

impl Files for SystemFiles {
	fn is_file(&self, path: &str) -> bool {
		self.probe(path, |M| M.is_file())
	}
	fn exists(&self, path: &str) -> bool {
		self.probe(path, |_| true)
	}
	fn long_path(&self, path: &str) -> String {

		if is_network_path(path, drive_is_remote) {
			return path.to_string();
		}
		let W = wide(path);
		let mut Buf = vec![0u16; 1024];
		let n = unsafe { GetLongPathNameW(PCWSTR(W.as_ptr()), Some(&mut Buf)) } as usize;
		if n == 0 || n > Buf.len() {
			return path.to_string();
		}
		String::from_utf16_lossy(&Buf[..n])

	}
}

pub struct SystemEnv;

impl Environment for SystemEnv {
	fn expand(&self, S: &str) -> String {
		expand_with(S, &|Name| std::env::var_os(Name).map(|V| V.to_string_lossy().into_owned()))
	}

	fn search_dirs(&self) -> Vec<String> {

		let mut Dirs = Vec::new();
		let mut Buf = vec![0u16; 1024];
		unsafe {
			let n = GetSystemDirectoryW(Some(&mut Buf)) as usize;
			if n > 0 && n <= Buf.len() {
				Dirs.push(String::from_utf16_lossy(&Buf[..n]));
			}
			let n = GetWindowsDirectoryW(Some(&mut Buf)) as usize;
			if n > 0 && n <= Buf.len() {
				Dirs.push(String::from_utf16_lossy(&Buf[..n]));
			}
		}
		if let Some(path) = std::env::var_os("PATH") {
			for D in std::env::split_paths(&path) {
				let D = D.to_string_lossy().trim().trim_matches('"').to_string();
				if !D.is_empty() {
					Dirs.push(self.expand(&D));
				}
			}
		}
		Dirs

	}
}

pub(crate) fn windows_dir() -> String {

	let mut Buf = vec![0u16; 512];
	let n = unsafe { GetWindowsDirectoryW(Some(&mut Buf)) } as usize;
	if n == 0 || n > Buf.len() { String::new() } else { String::from_utf16_lossy(&Buf[..n]) }

}

pub struct ShellLauncher(());

impl ShellLauncher {
	pub fn new(_token: &ShellModeToken) -> ShellLauncher {
		ShellLauncher(())
	}
}

fn shell_execute(File: &str, Params: &str, Dir: &str, Show: i32, KeepProcess: bool) -> Result<Option<isize>, LaunchError> {

	let (File, Params, Dir) = (wide(File), wide(Params), wide(Dir));
	let mut Mask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI | SEE_MASK_DOENVSUBST;
	if KeepProcess {
		Mask |= SEE_MASK_NOCLOSEPROCESS;
	}
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: Mask,
		lpFile: PCWSTR(File.as_ptr()),
		lpParameters: if Params.len() > 1 { PCWSTR(Params.as_ptr()) } else { PCWSTR::null() },
		lpDirectory: if Dir.len() > 1 { PCWSTR(Dir.as_ptr()) } else { PCWSTR::null() },
		nShow: Show,
		..Default::default()
	};
	crate::shell::ensure_com();
	unsafe { ShellExecuteExW(&mut Info) }.map_err(|E| LaunchError::Failed(E.to_string()))?;
	Ok((KeepProcess && !Info.hProcess.is_invalid()).then_some(Info.hProcess.0 as isize))

}

fn elevates_silently(ConsentAdmin: Option<u32>, LimitedAdmin: bool) -> bool {
	LimitedAdmin && ConsentAdmin == Some(0)
}

fn this_session_elevates_silently() -> bool {

	let Consent = windows_registry::LOCAL_MACHINE
		.open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System")
		.and_then(|K| K.get_u32("ConsentPromptBehaviorAdmin"))
		.ok();
	let mut Limited = false;
	let mut Token = HANDLE::default();
	unsafe {
		if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut Token).is_ok() {
			let mut Kind = TOKEN_ELEVATION_TYPE::default();
			let mut Returned = 0u32;
			let Got = GetTokenInformation(Token, TokenElevationType, Some(&mut Kind as *mut _ as *mut _), std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as u32, &mut Returned);
			Limited = Got.is_ok() && Kind == TokenElevationTypeLimited;
			let _ = CloseHandle(Token);
		}
	}
	elevates_silently(Consent, Limited)

}

fn create_process(Program: &str, Args: &str, Dir: &str, Show: i32, KeepProcess: bool) -> Result<Option<isize>, LaunchError> {

	let App = wide(Program);
	let mut Cmd = wide(if Args.is_empty() { format!("\"{Program}\"") } else { format!("\"{Program}\" {Args}") });
	let DirW = wide(Dir);
	let Si = STARTUPINFOW {
		cb: std::mem::size_of::<STARTUPINFOW>() as u32,
		dwFlags: STARTF_USESHOWWINDOW,
		wShowWindow: u16::try_from(Show).unwrap_or(1),
		..Default::default()
	};
	let mut Pi = PROCESS_INFORMATION::default();
	let Created = unsafe {
		CreateProcessW(
			PCWSTR(App.as_ptr()),
			Some(PWSTR(Cmd.as_mut_ptr())),
			None,
			None,
			false,
			Default::default(),
			None,
			if Dir.is_empty() { PCWSTR::null() } else { PCWSTR(DirW.as_ptr()) },
			&Si,
			&mut Pi,
		)
	};
	if let Err(E) = Created {
		return Err(LaunchError::Failed(if E.code() == windows::core::HRESULT::from_win32(ERROR_ELEVATION_REQUIRED.0) {
			"the program asks for administrator rights; not started".to_string()
		} else {
			E.to_string()
		}));
	}
	unsafe {
		let _ = CloseHandle(Pi.hThread);
		if KeepProcess {
			Ok(Some(Pi.hProcess.0 as isize))
		} else {
			let _ = CloseHandle(Pi.hProcess);
			Ok(None)
		}
	}

}

fn is_exe(Program: &str) -> bool {
	Program.rsplit(['\\', '/']).next().is_some_and(|n| n.to_lowercase().ends_with(".exe"))
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Slice {
	Ended(u32),
	NotYet,
	Broken,
}

pub(crate) fn wait_in_slices(TotalMs: u32, Stop: &dyn Fn() -> bool, mut WaitSlice: impl FnMut(u32) -> Slice) -> Result<LaunchOutcome, LaunchError> {

	let mut Waited = 0u32;
	loop {
		if Stop() {
			return Err(LaunchError::Interrupted);
		}
		if Waited >= TotalMs {
			return Err(LaunchError::TimedOut);
		}
		let Slice = 250u32.min(TotalMs - Waited);
		match WaitSlice(Slice) {
			Slice::Ended(Code) => return Ok(LaunchOutcome::Exited(Code)),
			Slice::NotYet => Waited += Slice,
			Slice::Broken => return Err(LaunchError::Failed("waiting for the process failed".into())),
		}
	}

}

fn wait_for_handle(H: HANDLE, TotalMs: u32, Stop: &dyn Fn() -> bool) -> Result<LaunchOutcome, LaunchError> {
	wait_in_slices(TotalMs, Stop, |Ms| unsafe {
		let R = WaitForSingleObject(H, Ms);
		if R == WAIT_OBJECT_0 {
			let mut Code = 0u32;
			match GetExitCodeProcess(H, &mut Code) {
				Ok(()) => Slice::Ended(Code),
				Err(_) => Slice::Ended(0),
			}
		} else if R == WAIT_TIMEOUT {
			Slice::NotYet
		} else {
			Slice::Broken
		}
	})
}

impl Launcher for ShellLauncher {
	fn already_running(&mut self, Entry: &StartupEntry) -> bool {

		let Now = RunningSet::new(&SystemProcesses.snapshot());
		matches!(Now.state_of(&Entry.program, Entry.presence == Presence::Found), super::model::Running::Yes | super::model::Running::Maybe)

	}

	fn launch(&mut self, Req: &LaunchRequest) -> Result<LaunchOutcome, LaunchError> {

		let E = Req.entry;
		let Wait = Req.wait_exit_ms;
		let Show = E.show.unwrap_or(SW_SHOWNORMAL.0);
		let Handle = if !E.program.is_empty() && is_exe(&E.program) {
			match create_process(&E.program, &E.args, &E.working_dir, Show, Wait.is_some()) {
				Err(LaunchError::Failed(M)) if M == "the program asks for administrator rights; not started" && this_session_elevates_silently() => {
					let (File, Params, Dir) = (E.program.clone(), E.args.clone(), E.working_dir.clone());
					crate::sta::call(LAUNCH_LIMIT, move || shell_execute(&File, &Params, &Dir, Show, Wait.is_some()))
						.ok_or_else(|| LaunchError::Failed("the shell thread did not answer in time; the program may still start".into()))??
				}
				Other => Other?,
			}
		} else {
			let (File, Params, Dir) = match &E.file_path {
				Some(P) => (P.clone(), String::new(), String::new()),
				None if E.program.is_empty() => return Err(LaunchError::Failed("the command names no program".into())),
				None => (E.program.clone(), E.args.clone(), E.working_dir.clone()),
			};
			crate::sta::call(LAUNCH_LIMIT, move || shell_execute(&File, &Params, &Dir, Show, Wait.is_some()))
				.ok_or_else(|| LaunchError::Failed("the shell thread did not answer in time; the program may still start".into()))??
		};
		let (Some(H), Some(Ms)) = (Handle, Wait) else {
			if let Some(H) = Handle {
				unsafe {
					let _ = CloseHandle(HANDLE(H as *mut _));
				}
			}
			return Ok(LaunchOutcome::Started);
		};
		let H = HANDLE(H as *mut _);
		let R = wait_for_handle(H, Ms, Req.stop);
		unsafe {
			let _ = CloseHandle(H);
		}
		R

	}
}

pub struct RegistryRunOnce(());

impl RegistryRunOnce {
	pub fn new(_token: &ShellModeToken) -> RegistryRunOnce {
		RegistryRunOnce(())
	}
}

impl RunOnceStore for RegistryRunOnce {
	fn delete(&mut self, Source: Source, Name: &str) -> Result<(), String> {

		if Source.kind() != SourceKind::RunOnce {
			return Err("not a RunOnce source".into());
		}
		if Name.is_empty() || Name.contains('\0') {
			return Err("no valid value name".into());
		}
		let Some((Hive, view, Key)) = Source.registry_key() else { return Err("no registry key".into()) };
		let (Sub, Value) = (wide(Key), wide(Name));
		let mut H = HKEY::default();
		unsafe {
			let Opened = RegOpenKeyExW(root_of(Hive), PCWSTR(Sub.as_ptr()), None, KEY_SET_VALUE | view_flag(view), &mut H);
			if Opened != ERROR_SUCCESS {
				return Err(format!("opening the RunOnce key failed ({})", Opened.0));
			}
			let Deleted = RegDeleteValueW(H, PCWSTR(Value.as_ptr()));
			let _ = RegCloseKey(H);
			if Deleted == ERROR_SUCCESS { Ok(()) } else { Err(format!("deleting the value failed ({})", Deleted.0)) }
		}

	}
}

pub fn logon_session_key() -> Option<String> {
	logon_session_keys().into_iter().min()
}

pub fn logon_session_keys() -> Vec<String> {

	use windows::Win32::Security::{TOKEN_LINKED_TOKEN, TokenLinkedToken};
	fn luid_of(Token: HANDLE) -> Option<String> {

		let mut Stats = TOKEN_STATISTICS::default();
		let mut Returned = 0u32;
		unsafe { GetTokenInformation(Token, TokenStatistics, Some(&mut Stats as *mut _ as *mut _), std::mem::size_of::<TOKEN_STATISTICS>() as u32, &mut Returned) }.ok()?;
		Some(format!("{:x}-{:x}", Stats.AuthenticationId.HighPart, Stats.AuthenticationId.LowPart))

	}
	let mut Token = HANDLE::default();
	let mut Keys = Vec::new();
	unsafe {
		if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut Token).is_err() {
			return Keys;
		}
		Keys.extend(luid_of(Token));
		let mut Linked = TOKEN_LINKED_TOKEN::default();
		let mut Returned = 0u32;
		if GetTokenInformation(Token, TokenLinkedToken, Some(&mut Linked as *mut _ as *mut _), std::mem::size_of::<TOKEN_LINKED_TOKEN>() as u32, &mut Returned).is_ok()
			&& !Linked.LinkedToken.is_invalid()
		{
			Keys.extend(luid_of(Linked.LinkedToken));
			let _ = CloseHandle(Linked.LinkedToken);
		}
		let _ = CloseHandle(Token);
	}
	Keys.dedup();
	Keys

}

pub struct FileSessionMarker {
	path: PathBuf,
	key: String,
	also: Vec<String>,
}

impl FileSessionMarker {
	pub const FILE_NAME: &'static str = "shell-startup-session.txt";

	pub fn new(Dir: &Path, Key: &str) -> FileSessionMarker {
		FileSessionMarker { path: Dir.join(Self::FILE_NAME), key: Key.trim().to_string(), also: Vec::new() }
	}

	pub fn with_keys(Dir: &Path, Keys: &[String]) -> FileSessionMarker {

		let mut Keys: Vec<String> = Keys.iter().map(|K| K.trim().to_string()).filter(|K| !K.is_empty()).collect();
		Keys.sort();
		Keys.dedup();
		let Key = Keys.first().cloned().unwrap_or_default();
		FileSessionMarker { path: Dir.join(Self::FILE_NAME), key: Key, also: Keys }

	}

	pub fn for_this_sign_in(Dir: &Path) -> Option<FileSessionMarker> {

		let Keys = logon_session_keys();
		(!Keys.is_empty()).then(|| FileSessionMarker::with_keys(Dir, &Keys))

	}
}

impl SessionMarker for FileSessionMarker {
	fn already_ran(&self) -> bool {
		!self.key.is_empty()
			&& std::fs::read_to_string(&self.path).is_ok_and(|t| t.trim() == self.key || self.also.iter().any(|K| K == t.trim()))
	}

	fn mark_ran(&mut self) {

		if self.key.is_empty() {
			return;
		}
		if let Some(Dir) = self.path.parent() {
			let _ = std::fs::create_dir_all(Dir);
		}
		let Tmp = self.path.with_extension("tmp");
		if std::fs::write(&Tmp, &self.key).is_ok() && std::fs::rename(&Tmp, &self.path).is_err() {
			let _ = std::fs::remove_file(&Tmp);
		}

	}
}

#[derive(Default)]
pub struct ThreadPacer {
	ready: Option<Receiver<()>>,
	ready_seen: bool,
	stop: Option<Receiver<()>>,
	stopped: bool,
}

impl ThreadPacer {
	pub fn new(Ready: Option<Receiver<()>>, Stop: Option<Receiver<()>>) -> ThreadPacer {
		ThreadPacer { ready: Ready, ready_seen: false, stop: Stop, stopped: false }
	}
}

impl Pacer for ThreadPacer {
	fn wait(&mut self, Ms: u32) {

		let D = Duration::from_millis(u64::from(Ms));
		match &self.stop {
			None => std::thread::sleep(D),
			Some(Rx) => {
				if !matches!(Rx.recv_timeout(D), Err(RecvTimeoutError::Timeout)) {
					self.stopped = true;
				}
			}
		}

	}

	fn wait_shell_ready(&mut self, LimitMs: u32) -> bool {

		if self.ready_seen {
			return true;
		}
		let Some(Rx) = &self.ready else { return true };
		self.ready_seen = Rx.recv_timeout(Duration::from_millis(u64::from(LimitMs))).is_ok();
		self.ready_seen

	}

	fn stop_requested(&mut self) -> bool {

		if !self.stopped
			&& let Some(Rx) = &self.stop
		{
			self.stopped = !matches!(Rx.try_recv(), Err(TryRecvError::Empty));
		}
		self.stopped

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_program_that_asks_for_admin_rights_starts_only_where_no_prompt_would_come() {

		assert!(elevates_silently(Some(0), true));
		for Prompting in [1, 2, 3, 4, 5] {
			assert!(!elevates_silently(Some(Prompting), true), "{Prompting}: Windows would ask");
		}
		assert!(!elevates_silently(None, true), "no policy value: the default, which asks");
		assert!(!elevates_silently(Some(0), false), "a standard user or an elevated token: not this case");

	}

	#[test]
	fn the_real_list_is_consistent() {

		let list = list();
		for (I, E) in list.iter().enumerate() {
			assert!(E.ordinal >= 1, "entry {I}");
			assert!(!E.name.is_empty());
			assert_eq!(E.approval == super::super::model::Approval::NotApplicable, E.source.approval_key().is_none(), "{}", E.source.label());
		}
		for S in Source::ALL {
			let O: Vec<usize> = list.iter().filter(|E| E.source == S).map(|E| E.ordinal).collect();
			assert_eq!(O, (1..=O.len()).collect::<Vec<_>>(), "{}", S.label());
		}
		assert!(list.windows(2).all(|p| p[0].source <= p[1].source));

	}

	#[test]
	fn a_key_that_is_not_there_is_none_and_a_key_that_is_there_lists_values() {

		let R = SystemRegistry;
		assert!(R.values(Hive::CurrentUser, View::Native, r"Software\foldwick-no-such-key-9f3a").is_none());
		let V = R.values(Hive::LocalMachine, View::Native, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").unwrap();
		assert!(V.iter().any(|x| x.name == "ProductName" && matches!(x.data, RegData::Sz(_))));

	}

	#[test]
	fn the_real_environment_expands_and_has_search_folders() {

		let E = SystemEnv;
		let Windir = std::env::var("SystemRoot").unwrap();
		assert_eq!(E.expand("%SystemRoot%\\x"), format!("{Windir}\\x"));
		assert_eq!(E.expand("%foldwick_no_such_var_7%"), "%foldwick_no_such_var_7%");
		let Dirs = E.search_dirs();
		assert!(Dirs.iter().any(|d| d.to_lowercase().ends_with("system32")));

	}

	#[test]
	fn the_real_disk_tells_a_file_from_a_folder() {

		let F = SystemFiles::default();
		let Windir = std::env::var("SystemRoot").unwrap();
		assert!(!F.is_file(&Windir) && F.exists(&Windir));
		assert!(F.is_file(&format!("{Windir}\\System32\\cmd.exe")));
		assert!(!F.exists(&format!("{Windir}\\no-such-file-9f3a.exe")));
		assert!(!F.is_file("C:\\a\0b"));
		let Cmd = format!("{Windir}\\System32\\cmd.exe");
		assert_eq!(F.long_path(&Cmd).to_lowercase(), Cmd.to_lowercase());

	}

	#[test]
	fn this_process_is_among_the_running_images_of_its_session() {

		let Me = std::env::current_exe().unwrap().to_string_lossy().into_owned();
		let Images = SystemProcesses.images();
		assert!(Images.iter().any(|p| super::super::command::path_key(p) == super::super::command::path_key(&Me)), "{} images", Images.len());

	}

	#[test]
	fn the_pacer_waits_for_its_events_and_for_nothing_else() {

		let (ReadyTx, ReadyRx) = std::sync::mpsc::channel::<()>();
		let (StopTx, StopRx) = std::sync::mpsc::channel::<()>();
		let mut P = ThreadPacer::new(Some(ReadyRx), Some(StopRx));
		assert!(!P.wait_shell_ready(20), "nothing was sent: the limit runs out");
		ReadyTx.send(()).unwrap();
		assert!(P.wait_shell_ready(1_000));
		assert!(P.wait_shell_ready(0), "once seen, always ready");
		assert!(!P.stop_requested());
		P.wait(10);
		assert!(!P.stop_requested());
		StopTx.send(()).unwrap();
		let t = std::time::Instant::now();
		P.wait(5_000);
		assert!(t.elapsed() < Duration::from_secs(2), "a stop ends a wait at once");
		assert!(P.stop_requested());
		let mut Q = ThreadPacer::default();
		assert!(Q.wait_shell_ready(0));
		Q.wait(1);
		assert!(!Q.stop_requested());

	}

	#[test]
	fn the_run_once_store_refuses_everything_that_is_not_a_runonce_source_without_touching_the_registry() {

		let mut S = RegistryRunOnce::new(&ShellModeToken::for_tests());
		for Src in [Source::RunUser, Source::RunMachine, Source::PolicyRunUser, Source::StartupFolderUser] {
			assert!(S.delete(Src, "x").is_err(), "{}", Src.label());
		}
		assert!(S.delete(Source::RunOnceUser, "").is_err());
		assert!(S.delete(Source::RunOnceUser, "a\0b").is_err());

	}

	#[test]
	fn after_one_missing_answer_the_rest_are_not_asked() {

		let Gate = GiveUp::default();
		let Asked = Cell::new(0);
		assert_eq!(Gate.through(|| { Asked.set(Asked.get() + 1); Some(1) }), Some(1));
		assert_eq!(Gate.through(|| { Asked.set(Asked.get() + 1); None::<i32> }), None, "this one gets no answer");
		assert_eq!(Gate.through(|| { Asked.set(Asked.get() + 1); Some(3) }), None, "and the next is not even asked");
		assert_eq!(Asked.get(), 2);

	}

	#[test]
	fn network_paths_are_told_from_local_ones() {

		let none = |_: char| false;
		let Z = |c: char| c == 'Z';
		assert!(is_network_path(r"\\server\share\x.exe", none));
		assert!(is_network_path("//server/share/x.exe", none));
		assert!(is_network_path(r"\\?\UNC\server\share\x.exe", none));
		assert!(!is_network_path(r"\\?\C:\x.exe", none), "long spelling of a local path");
		assert!(!is_network_path(r"C:\x.exe", none));
		assert!(is_network_path(r"Z:\x.exe", Z));
		assert!(!is_network_path(r"Y:\x.exe", Z));
		assert!(!is_network_path("x.exe", Z) && !is_network_path("", Z) && !is_network_path("Z", Z));

	}

	#[test]
	fn a_wait_ends_with_the_process_the_stop_request_or_the_time() {

		let Never = || false;
		let mut n = 0;
		let R = wait_in_slices(10_000, &Never, |Ms| { n += 1; assert!(Ms <= 250u32); if n == 3 { Slice::Ended(7) } else { Slice::NotYet } });
		assert_eq!(R, Ok(LaunchOutcome::Exited(7)));
		let mut Slices = Vec::new();
		let R = wait_in_slices(600, &Never, |Ms| { Slices.push(Ms); Slice::NotYet });
		assert_eq!(R, Err(LaunchError::TimedOut));
		assert_eq!(Slices, vec![250, 250, 100]);
		let Asked = Cell::new(0);
		let Stop = || { Asked.set(Asked.get() + 1); Asked.get() > 2 };
		let mut Slices = 0;
		let R = wait_in_slices(60_000, &Stop, |_| { Slices += 1; Slice::NotYet });
		assert_eq!(R, Err(LaunchError::Interrupted));
		assert_eq!(Slices, 2, "two slices were waited, the third question was a stop");
		let R = wait_in_slices(60_000, &|| true, |_| panic!("no wait"));
		assert_eq!(R, Err(LaunchError::Interrupted));
		assert!(matches!(wait_in_slices(1_000, &Never, |_| Slice::Broken), Err(LaunchError::Failed(_))));
		assert_eq!(wait_in_slices(0, &Never, |_| panic!("no wait")), Err(LaunchError::TimedOut));

	}

	#[test]
	fn only_exe_files_are_started_without_the_shell() {

		assert!(is_exe(r"C:\a\b.exe") && is_exe(r"C:\a\B.EXE") && is_exe("c:/a/b.exe"));
		assert!(!is_exe(r"C:\a\b.bat") && !is_exe(r"C:\a\b.exe.txt") && !is_exe("") && !is_exe(r"C:\a\.exe\x"));

	}

	#[test]
	fn the_logon_session_key_is_there_and_does_not_change() {

		let a = logon_session_key().expect("a process token can be read");
		assert!(!a.is_empty());
		assert_eq!(logon_session_key().as_deref(), Some(a.as_str()));

	}

	#[test]
	fn the_file_marker_remembers_its_own_sign_in_only() {

		let Dir = std::env::temp_dir().join(format!("fw-startup-marker-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
		let mut First = FileSessionMarker::new(&Dir.join("deeper"), "1a-2b");
		assert!(!First.already_ran(), "no file yet");
		First.mark_ran();
		assert!(First.already_ran());
		assert!(FileSessionMarker::new(&Dir.join("deeper"), " 1a-2b\n").already_ran());
		assert!(!FileSessionMarker::new(&Dir.join("deeper"), "1a-2c").already_ran());
		assert!(FileSessionMarker::with_keys(&Dir.join("deeper"), &["1a-2c".into(), "1a-2b".into()]).already_ran());
		assert!(!FileSessionMarker::with_keys(&Dir.join("deeper"), &["1a-2c".into(), "1a-2d".into()]).already_ran());
		let mut Second = FileSessionMarker::new(&Dir.join("deeper"), "1a-2c");
		Second.mark_ran();
		assert!(Second.already_ran() && !First.already_ran());
		assert!(!Dir.join("deeper").join("shell-startup-session.tmp").exists(), "no half-written file is left");
		let mut none = FileSessionMarker::new(&Dir.join("other"), "  ");
		none.mark_ran();
		assert!(!none.already_ran() && !Dir.join("other").exists());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn the_snapshot_of_this_session_has_this_process_and_a_file_name_for_every_unreadable_one() {

		let Snap = SystemProcesses.snapshot();
		assert!(!Snap.images.is_empty());
		assert!(Snap.unreadable_names.iter().all(|n| !n.contains('\0')));

	}
}

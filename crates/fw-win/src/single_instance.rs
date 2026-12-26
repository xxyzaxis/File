use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, ERROR_PIPE_BUSY, GENERIC_WRITE, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
	CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_INBOUND, ReadFile, WriteFile,
};
use windows::Win32::System::Pipes::{
	ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES,
	PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::Threading::{CreateMutexW, INFINITE, OpenMutexW, ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject};
use windows::core::PCWSTR;

use crate::wide::wide;

const SESSION_SCOPED: &[&str] = &["foldwick-dock"];

pub fn session_id() -> u32 {

	use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
	use windows::Win32::System::Threading::GetCurrentProcessId;
	let mut Id = 0u32;
	if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut Id) }.is_ok() { Id } else { 0 }

}

pub(crate) fn names_for(App: &str) -> (String, String) {
	names_in_session(App, session_id())
}

fn names_in_session(App: &str, Session: u32) -> (String, String) {

	let User = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
	let Dir = std::env::var_os("FOLDWICK_CONFIG_DIR").or_else(|| crate::portable::data_dir().map(|D| D.into_os_string()));
	let Suffix = match Dir {
		Some(Dir) => {
			use std::hash::{Hash, Hasher};
			let mut H = std::collections::hash_map::DefaultHasher::new();
			Dir.to_string_lossy().to_lowercase().hash(&mut H);
			format!("-{:08x}", H.finish() as u32)
		}
		None => String::new(),
	};
	let Session = if SESSION_SCOPED.contains(&App) && Session > 1u32 { format!("-s{Session}") } else { String::new() };
	(format!("Local\\{App}-{User}{Suffix}{Session}"), format!(r"\\.\pipe\{App}-{User}{Suffix}{Session}"))

}

pub enum Role {
	Primary(InstanceGuard),
	Forwarded,
}

pub struct InstanceGuard(pub(crate) HANDLE);
unsafe impl Send for InstanceGuard {}
impl Drop for InstanceGuard {
	fn drop(&mut self) {
		unsafe {
			let _ = CloseHandle(self.0);
		}
	}
}

pub struct Presence(HANDLE);
impl Drop for Presence {
	fn drop(&mut self) {
		unsafe {
			let _ = ReleaseMutex(self.0);
			let _ = CloseHandle(self.0);
		}
	}
}

fn presence_name(What: &str) -> Vec<u16> {
	wide(&format!("{}-here", names_for(What).0))
}

pub fn announce(What: &str) -> Option<Presence> {

	let W = presence_name(What);
	unsafe {
		let H = CreateMutexW(None, true, PCWSTR(W.as_ptr())).ok()?;
		if GetLastError() == ERROR_ALREADY_EXISTS {
			let Got = WaitForSingleObject(H, 1000);
			if Got != WAIT_OBJECT_0 && Got != WAIT_ABANDONED {
				let _ = CloseHandle(H);
				return None;
			}
		}
		Some(Presence(H))
	}

}

pub fn is_announced(What: &str) -> bool {

	let W = presence_name(What);
	unsafe {
		match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(W.as_ptr())) {
			Ok(H) => {
				let _ = CloseHandle(H);
				true
			}
			Err(_) => false,
		}
	}

}

pub fn runs_elevated_elsewhere(App: &str) -> bool {

	let (MutexName, _) = names_for(App);
	let W = wide(&MutexName);
	let Refused = unsafe {
		match OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(W.as_ptr())) {
			Ok(H) => {
				let _ = CloseHandle(H);
				false
			}
			Err(E) => E.code() == windows::Win32::Foundation::ERROR_ACCESS_DENIED.to_hresult(),
		}
	};
	Refused

}

pub fn elevated_copy_runs() -> bool {
	!elevation_of(None).unwrap_or(false) && same_program_runs_elevated()
}

pub fn front_out_of_reach() -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
	static ME_ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	if *ME_ELEVATED.get_or_init(|| elevation_of(None).unwrap_or(false)) {
		return false;
	}
	let Pid = unsafe {
		let Front = GetForegroundWindow();
		if Front.0.is_null() {
			return false;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Front, Some(&mut Pid));
		Pid
	};
	Pid != 0 && Pid != std::process::id() && elevation_of(Some(Pid)).unwrap_or(true)

}

fn elevation_of(Pid: Option<u32>) -> Option<bool> {

	use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
	use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
	unsafe {
		let Process = match Pid {
			None => GetCurrentProcess(),
			Some(P) => OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, P).ok()?,
		};
		let mut Token = HANDLE::default();
		let Opened = OpenProcessToken(Process, TOKEN_QUERY, &mut Token).is_ok();
		if Pid.is_some() {
			let _ = CloseHandle(Process);
		}
		if !Opened {
			return None;
		}
		let mut E = TOKEN_ELEVATION::default();
		let mut Len = 0u32;
		let IsOk = GetTokenInformation(Token, TokenElevation, Some(&mut E as *mut _ as *mut _), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut Len);
		let _ = CloseHandle(Token);
		IsOk.ok().map(|_| E.TokenIsElevated != 0)
	}

}

pub(crate) fn server_is_this_user(H: HANDLE) -> bool {

	use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
	use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
	use windows::Win32::System::Threading::{
		GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
	};
	use windows::Win32::Security::TOKEN_QUERY;
	unsafe {
		let mut Pid = 0u32;
		if GetNamedPipeServerProcessId(H, &mut Pid).is_err() || Pid == 0 {
			return false;
		}
		if Pid == GetCurrentProcessId() {
			return true;
		}
		let Ok(Process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) else { return false };
		let mut Token = HANDLE::default();
		let Theirs = if OpenProcessToken(Process, TOKEN_QUERY, &mut Token).is_ok() {
			let Sid = crate::dock::startuser::sid_of_token(Token);
			let _ = CloseHandle(Token);
			Sid
		} else {
			None
		};
		let Answer = match (Theirs, crate::dock::startuser::current_sid()) {
			(Some(Theirs), Some(Mine)) => Theirs.eq_ignore_ascii_case(&Mine),
			(None, Some(_)) => {
				let mut Buf = [0u16; 1024];
				let mut Len = Buf.len() as u32;
				let Image = QueryFullProcessImageNameW(Process, PROCESS_NAME_WIN32, windows::core::PWSTR(Buf.as_mut_ptr()), &mut Len)
					.is_ok()
					.then(|| std::path::PathBuf::from(String::from_utf16_lossy(&Buf[..Len as usize])));
				let mut S = u32::MAX;
				let SameSession = ProcessIdToSessionId(Pid, &mut S).is_ok() && S == session_id();
				let Folder = |P: &std::path::Path| P.parent().map(|D| D.to_string_lossy().to_lowercase());
				let SameFolder = match (Image, std::env::current_exe().ok()) {
					(Some(Theirs), Some(Mine)) => Folder(&Theirs).is_some() && Folder(&Theirs) == Folder(&Mine),
					_ => false,
				};
				SameSession && SameFolder
			}
			_ => false,
		};
		let _ = CloseHandle(Process);
		if !Answer {
			log::warn!("pipe: the process {Pid} serving a foldwick pipe is not this account's; nothing was sent to it");
		}
		Answer
	}

}

fn same_program_runs_elevated() -> bool {

	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
	use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
	use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
	let Ok(Me) = std::env::current_exe() else { return false };
	let Some(MyName) = Me.file_name().map(|N| N.to_string_lossy().to_lowercase()) else { return false };
	let ImageOf = |Pid: u32| -> Option<std::path::PathBuf> {
		unsafe {
			let H = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid).ok()?;
			let mut Buf = [0u16; 1024];
			let mut Len = Buf.len() as u32;
			let IsOk = QueryFullProcessImageNameW(H, PROCESS_NAME_WIN32, windows::core::PWSTR(Buf.as_mut_ptr()), &mut Len).is_ok();
			let _ = CloseHandle(H);
			IsOk.then(|| std::path::PathBuf::from(String::from_utf16_lossy(&Buf[..Len as usize])))
		}
	};
	unsafe {
		let Mine = GetCurrentProcessId();
		let mut Session = 0u32;
		let _ = ProcessIdToSessionId(Mine, &mut Session);
		let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut Found = false;
		let mut More = Process32FirstW(Snap, &mut E).is_ok();
		while More && !Found {
			let N = E.szExeFile.iter().position(|&C| C == 0).unwrap_or(E.szExeFile.len());
			let Pid = E.th32ProcessID;
			if Pid != Mine && String::from_utf16_lossy(&E.szExeFile[..N]).to_lowercase() == MyName {
				let mut S = u32::MAX;
				let SameSession = ProcessIdToSessionId(Pid, &mut S).is_ok() && S == Session;
				let SameFile = ImageOf(Pid).is_some_and(|P| P.to_string_lossy().eq_ignore_ascii_case(&Me.to_string_lossy()));
				Found = SameSession && SameFile && elevation_of(Some(Pid)).unwrap_or(true);
			}
			More = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
		Found
	}

}

pub fn notice(Title: &str, Text: &str) {

	use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
	let (T, X) = (wide(Title), wide(Text));
	unsafe {
		let _ = MessageBoxW(None, PCWSTR(X.as_ptr()), PCWSTR(T.as_ptr()), MB_OK | MB_ICONINFORMATION);
	}

}

pub fn wait_until_gone(What: &str) -> bool {

	let W = presence_name(What);
	unsafe {
		let Ok(H) = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(W.as_ptr())) else { return false };
		let Got = WaitForSingleObject(H, INFINITE);
		if Got == WAIT_OBJECT_0 || Got == WAIT_ABANDONED {
			let _ = ReleaseMutex(H);
		}
		let _ = CloseHandle(H);
		true
	}

}

pub fn wait_for_process(Pid: u32) -> bool {

	use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
	unsafe {
		let Ok(H) = OpenProcess(PROCESS_SYNCHRONIZE, false, Pid) else { return false };
		let _ = WaitForSingleObject(H, INFINITE);
		let _ = CloseHandle(H);
		true
	}

}

pub fn acquire(Message: &str) -> Role {
	acquire_app(&instance_name(), Message)
}

pub fn instance_name() -> String {
	match std::env::var("FOLDWICK_INSTANCE") {
		Ok(N) if !N.is_empty() => format!("foldwick-{N}"),
		_ => "foldwick".to_string(),
	}
}

pub fn acquire_app(App: &str, Message: &str) -> Role {

	let (MutexName, PipeName) = names_for(App);
	let W = wide(&MutexName);
	let Handle = unsafe { CreateMutexW(None, false, PCWSTR(W.as_ptr())) };
	let Exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
	match Handle {
		Ok(H) if !Exists => Role::Primary(InstanceGuard(H)),
		Ok(H) => {
			for _ in 0..40 {
				if send(&PipeName, Message) {
					unsafe {
						let _ = CloseHandle(H);
					}
					return Role::Forwarded;
				}
				std::thread::sleep(std::time::Duration::from_millis(50));
			}
			Role::Primary(InstanceGuard(H))
		}
		Err(_) => Role::Primary(InstanceGuard(HANDLE::default())),
	}

}

pub fn send_to(App: &str, Message: &str) -> bool {
	send(&names_for(App).1, Message)
}

fn send(Pipe: &str, Message: &str) -> bool {

	let W = wide(Pipe);
	unsafe {
		let mut Tries = 0;
		let H = loop {
			match CreateFileW(PCWSTR(W.as_ptr()), GENERIC_WRITE.0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) {
				Ok(H) => break H,
				Err(E) if E.code() == ERROR_PIPE_BUSY.to_hresult() && Tries < 5u32 => {
					Tries += 1;
					let _ = WaitNamedPipeW(PCWSTR(W.as_ptr()), 200u32);
				}
				Err(_) => return false,
			}
		};
		if !server_is_this_user(H) {
			let _ = CloseHandle(H);
			return false;
		}
		let mut Bytes = Message.as_bytes().to_vec();
		Bytes.push(b'\n');
		let IsOk = WriteFile(H, Some(&Bytes), None, None).is_ok();
		let _ = CloseHandle(H);
		IsOk
	}

}

pub fn serve(OnMessage: impl Fn(String) + Send + Sync + 'static) {
	serve_app(&instance_name(), OnMessage)
}

pub fn serve_app(App: &str, OnMessage: impl Fn(String) + Send + Sync + 'static) {

	let OnMessage = std::sync::Arc::new(OnMessage);
	let (_, PipeName) = names_for(App);
	std::thread::Builder::new()
		.name("fw-instance-pipe".into())
		.spawn(move || {
			let W = wide(&PipeName);
			let Make = |First: bool| unsafe {
				let Access = if First { PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE } else { PIPE_ACCESS_INBOUND };
				CreateNamedPipeW(
					PCWSTR(W.as_ptr()),
					Access,
					PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
					PIPE_UNLIMITED_INSTANCES,
					0,
					64 * 1024,
					0,
					None,
				)
			};
			let mut Listening = Make(true);
			for _ in 0..30 {
				if !Listening.is_invalid() {
					break;
				}
				std::thread::sleep(std::time::Duration::from_millis(100));
				Listening = Make(true);
			}
			loop {
				let Pipe = Listening;
				if Pipe.is_invalid() {
					log::warn!("single instance pipe failed");
					return;
				}
				unsafe {
					let _ = ConnectNamedPipe(Pipe, None);
				}
				Listening = Make(false);
				let Raw = Pipe.0 as isize;
				let Cb = OnMessage.clone();
				std::thread::spawn(move || unsafe {
					let Pipe = HANDLE(Raw as *mut _);
					let mut Buf = vec![0u8; 16 * 1024];
					let mut Total = Vec::new();
					loop {
						let mut N = 0u32;
						if ReadFile(Pipe, Some(&mut Buf), Some(&mut N), None).is_err() || N == 0 {
							break;
						}
						Total.extend_from_slice(&Buf[..N as usize]);
						if Total.len() > 64 * 1024 {
							break;
						}
					}
					let _ = DisconnectNamedPipe(Pipe);
					let _ = CloseHandle(Pipe);
					for Line in String::from_utf8_lossy(&Total).lines() {
						Cb(Line.to_string());
					}
				});
			}
		})
		.ok();

}

#[cfg(test)]
mod app_tests {
	use super::*;

	#[test]
	fn apps_have_separate_names() {

		let (M1, P1) = names_for("foldwick");
		let (M2, P2) = names_for("directlook");
		assert_ne!(M1, M2);
		assert_ne!(P1, P2);
		assert!(P2.contains("directlook"));

	}

	#[test]
	fn the_shell_host_group_is_told_apart_by_session_and_the_others_are_not() {

		let (M1, P1) = names_in_session("foldwick-dock", 1);
		let (M2, P2) = names_in_session("foldwick-dock", 2);
		let (M3, P3) = names_in_session("foldwick-dock", 3);
		assert_ne!(P1, P2, "a pipe is machine-wide: it must carry the session");
		assert_ne!(P2, P3);
		assert_ne!(M1, M2);
		assert_ne!(M2, M3);
		assert!(M1.starts_with("Local\\"), "the mutex stays in the per-session namespace");
		assert_eq!(names_in_session("foldwick-dock", 0), (M1.clone(), P1.clone()));
		assert!(!P1.contains("-s1"), "{P1}");
		assert_eq!(names_in_session("foldwick-dock", 1), (M1, P1));
		assert_eq!(names_in_session("foldwick", 1), names_in_session("foldwick", 2));
		assert_eq!(names_in_session("directlook", 1), names_in_session("directlook", 5));
		assert!(session_id() < 1_000_000);

	}

	#[test]
	fn send_reaches_a_serving_app_and_fails_without_one() {

		let App = format!("fw-test-{}", std::process::id());
		assert!(!send_to(&App, "yok"));
		let (Tx, Rx) = std::sync::mpsc::channel();
		let Tx = std::sync::Mutex::new(Tx);
		serve_app(&App, move |M| {
			let _ = Tx.lock().unwrap().send(M);
		});
		let T = std::time::Instant::now();
		while !send_to(&App, "merhaba") {
			assert!(T.elapsed().as_secs() < 3, "pipe never came up");
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		assert_eq!(Rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap(), "merhaba");

	}

	#[test]
	fn messages_sent_one_right_after_the_other_all_arrive() {

		let App = format!("fw-test-burst-{}", std::process::id());
		let (Tx, Rx) = std::sync::mpsc::channel();
		let Tx = std::sync::Mutex::new(Tx);
		serve_app(&App, move |M| {
			let _ = Tx.lock().unwrap().send(M);
		});
		let T = std::time::Instant::now();
		while !send_to(&App, "up") {
			assert!(T.elapsed().as_secs() < 3, "pipe never came up");
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		std::thread::sleep(std::time::Duration::from_millis(50));
		let mut Refused = 0;
		for I in 0..200 {
			if !send_to(&App, "ping") || !send_to(&App, &format!("stop {I}")) {
				Refused += 1;
			}
		}
		assert_eq!(Refused, 0, "a message that follows another at once must not be lost");
		let mut Got = 0;
		while let Ok(M) = Rx.recv_timeout(std::time::Duration::from_secs(2)) {
			Got += usize::from(M.starts_with("stop "));
			if Got == 200 {
				break;
			}
		}
		assert_eq!(Got, 200);

	}

	#[test]
	fn a_presence_is_seen_and_its_end_is_waited_for() {

		let What = format!("fw-test-here-{}", std::process::id());
		assert!(!is_announced(&What));
		assert!(!wait_until_gone(&What), "nothing announced: no wait");
		let (Go, Wait) = std::sync::mpsc::channel::<()>();
		let (Up, IsUp) = std::sync::mpsc::channel::<()>();
		let Owner = {
			let What = What.clone();
			std::thread::spawn(move || {
				let Here = announce(&What).expect("announced");
				Up.send(()).unwrap();
				Wait.recv().unwrap();
				drop(Here);
			})
		};
		IsUp.recv().unwrap();
		assert!(is_announced(&What));
		let Waiter = {
			let What = What.clone();
			std::thread::spawn(move || {
				let T = std::time::Instant::now();
				assert!(wait_until_gone(&What));
				T.elapsed()
			})
		};
		std::thread::sleep(std::time::Duration::from_millis(150));
		assert!(!Waiter.is_finished(), "it waits while the owner keeps the sign");
		Go.send(()).unwrap();
		Owner.join().unwrap();
		assert!(Waiter.join().unwrap() >= std::time::Duration::from_millis(100));
		assert!(!is_announced(&What));
		let Dies = {
			let What = What.clone();
			std::thread::spawn(move || std::mem::forget(announce(&What).expect("announced again")))
		};
		Dies.join().unwrap();
		assert!(wait_until_gone(&What));

	}
}

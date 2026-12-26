use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HMODULE, HWND, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcessId};
use windows::Win32::UI::WindowsAndMessaging::{
	AllowSetForegroundWindow, ASFW_ANY, DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostQuitMessage, QS_ALLINPUT,
	TranslateMessage, WM_QUIT,
};
use windows::core::{HSTRING, PCWSTR};

use crate::proto::{Request, Response};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

fn own_dir() -> Option<PathBuf> {
	unsafe {
		let mut M = HMODULE::default();
		GetModuleHandleExW(
			GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
			PCWSTR(own_dir as *const c_void as *const u16),
			&mut M,
		)
		.ok()?;
		let mut Buf = vec![0u16; 32768];
		let n = GetModuleFileNameW(Some(M), &mut Buf) as usize;
		if n == 0 {
			return None;
		}
		PathBuf::from(String::from_utf16_lossy(&Buf[..n])).parent().map(|P| P.to_path_buf())
	}
}

struct Handle(HANDLE);
impl Drop for Handle {
	fn drop(&mut self) {
		unsafe {
			let _ = CloseHandle(self.0);
		}
	}
}

fn pump_until(Event: HANDLE, Timeout: Option<Duration>) -> bool {

	let Start = Instant::now();
	loop {
		let Left = Timeout.map(|T| T.saturating_sub(Start.elapsed()));
		if Left == Some(Duration::ZERO) {
			return false;
		}
		let Ms = Left.map_or(u32::MAX, |L| L.as_millis().min(u32::MAX as u128 - 1) as u32);
		let R = unsafe { MsgWaitForMultipleObjectsEx(Some(&[Event]), Ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
		if R == WAIT_OBJECT_0 {
			return true;
		}
		if R.0 == WAIT_OBJECT_0.0 + 1 {
			let mut Msg = MSG::default();
			unsafe {
				while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
					if Msg.message == WM_QUIT {
						PostQuitMessage(Msg.wParam.0 as i32);
						return false;
					}
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
			}
			continue;
		}
		return false;
	}

}

fn abandon(Pipe: HANDLE, Ov: &OVERLAPPED) {

	let mut n = 0u32;
	unsafe {
		let _ = CancelIoEx(Pipe, Some(Ov));
		let _ = GetOverlappedResult(Pipe, Ov, &mut n, true);
	}

}

fn io(Pipe: HANDLE, Event: HANDLE, Buf: &mut [u8], Write: bool) -> bool {

	let mut Done = 0usize;
	while Done < Buf.len() {
		let mut Ov = OVERLAPPED { hEvent: Event, ..Default::default() };
		let mut n = 0u32;
		let R = unsafe {
			if Write {
				WriteFile(Pipe, Some(&Buf[Done..]), Some(&mut n), Some(&mut Ov))
			} else {
				ReadFile(Pipe, Some(&mut Buf[Done..]), Some(&mut n), Some(&mut Ov))
			}
		};
		match R {
			Ok(()) => {}
			Err(E) if E.code() == ERROR_IO_PENDING.to_hresult() => {
				if !pump_until(Event, None) {
					abandon(Pipe, &Ov);
					return false;
				}
				if unsafe { GetOverlappedResult(Pipe, &Ov, &mut n, false) }.is_err() {
					return false;
				}
			}
			Err(_) => return false,
		}
		if n == 0 {
			return false;
		}
		Done += n as usize;
	}
	true

}

fn unguessable() -> String {

	use std::hash::{BuildHasher, Hasher};
	let Half = |Salt: u64| {
		let mut H = std::collections::hash_map::RandomState::new().build_hasher();
		H.write_u64(Salt);
		H.write_u128(Instant::now().elapsed().as_nanos());
		H.finish()
	};
	format!("{:016x}{:016x}", Half(1), Half(2))

}

fn client_image(Pipe: HANDLE) -> Option<PathBuf> {

	use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
	let mut Pid = 0u32;
	unsafe { GetNamedPipeClientProcessId(Pipe, &mut Pid) }.ok()?;
	let H = Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) }.ok()?);
	let mut Buf = vec![0u16; 1024];
	let mut Len = Buf.len() as u32;
	unsafe { QueryFullProcessImageNameW(H.0, PROCESS_NAME_WIN32, windows::core::PWSTR(Buf.as_mut_ptr()), &mut Len) }.ok()?;
	Some(PathBuf::from(String::from_utf16_lossy(&Buf[..Len as usize])))

}

fn same_file(A: &std::path::Path, B: &std::path::Path) -> bool {

	let Plain = |P: &std::path::Path| std::fs::canonicalize(P).unwrap_or_else(|_| P.to_path_buf()).to_string_lossy().trim_start_matches(r"\\?\").to_string();
	Plain(A).eq_ignore_ascii_case(&Plain(B))

}

fn store_package_exe(Img: &std::path::Path) -> bool {

	let Some(Pf) = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")) else { return false };
	let Prefix = format!(r"{}\WindowsApps\Foldwick.foldwick_", std::path::Path::new(&Pf).display()).to_lowercase();
	let Img = Img.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase();
	Img.starts_with(&Prefix) && Img.ends_with(r"\foldwick.exe") && !Img.contains(r"\..\")

}

#[cfg(test)]
mod tests {
	#[test]
	fn only_foldwick_in_our_package_folder_is_the_store_edition() {

		let Pf = std::path::PathBuf::from(std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).unwrap());
		let Ours = Pf.join(r"WindowsApps\Foldwick.foldwick_1.3.0.0_x64__abcdefghjkmnp\foldwick.exe");
		assert!(super::store_package_exe(&Ours));
		assert!(super::store_package_exe(std::path::Path::new(&format!(r"\\?\{}", Ours.display()))));
		assert!(!super::store_package_exe(&Pf.join(r"WindowsApps\Other.app_1.0.0.0_x64__x\foldwick.exe")));
		assert!(!super::store_package_exe(&Pf.join(r"WindowsApps\Foldwick.foldwick_1.3.0.0_x64__abcdefghjkmnp\other.exe")));
		assert!(!super::store_package_exe(std::path::Path::new(r"C:\Users\x\AppData\Local\WindowsApps\Foldwick.foldwick_1\foldwick.exe")));

	}

	#[test]
	fn a_path_through_a_junction_names_the_same_file() {

		let Root = std::env::temp_dir().join(format!("fw-dialog-junction-{}", std::process::id()));
		let Real = Root.join("1.2.1");
		std::fs::create_dir_all(&Real).unwrap();
		std::fs::write(Real.join("foldwick.exe"), b"x").unwrap();
		std::fs::write(Real.join("other.exe"), b"y").unwrap();
		let Link = Root.join("current");
		let Made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&Link).arg(&Real).output().is_ok_and(|O| O.status.success());
		if Made {
			assert!(super::same_file(&Real.join("foldwick.exe"), &Link.join("foldwick.exe")));
			assert!(!super::same_file(&Real.join("other.exe"), &Link.join("foldwick.exe")));
		}
		let _ = std::fs::remove_dir(&Link);
		let _ = std::fs::remove_dir_all(&Root);
		assert!(super::same_file(std::path::Path::new(r"C:\Windows\notepad.exe"), std::path::Path::new(r"\\?\c:\windows\NOTEPAD.EXE")));

	}
}

pub fn pick(Req: &Request, Owner: HWND) -> Option<Response> {

	static N: AtomicU32 = AtomicU32::new(0);
	let Name = format!(r"\\.\pipe\foldwick-pick-{}-{}-{}", unsafe { GetCurrentProcessId() }, N.fetch_add(1, Ordering::Relaxed), unguessable());
	let Dir = own_dir()?;
	let Exe = Some(Dir.join("foldwick.exe"))
		.filter(|P| P.exists())
		.or_else(|| std::fs::read_to_string(Dir.join("foldwick-exe.txt")).ok().map(|S| PathBuf::from(S.trim())).filter(|P| P.exists()));
	let Some(Exe) = Exe else {
		crate::log(&format!("pick: no foldwick.exe found from {}", Dir.display()));
		return None;
	};
	unsafe {
		let Pipe = Handle(
			CreateNamedPipeW(
				&HSTRING::from(Name.as_str()),
				PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
				PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
				1,
				64 << 10,
				64 << 10,
				0,
				None,
			),
		);
		if Pipe.0.is_invalid() {
			return None;
		}
		let Event = Handle(CreateEventW(None, true, false, None).ok()?);
		let _ = AllowSetForegroundWindow(ASFW_ANY);
		if let Err(E) = std::process::Command::new(&Exe).args(["--pick", &Name]).spawn() {
			crate::log(&format!("pick: can't start {}: {E}", Exe.display()));
			return None;
		}

		let mut Ov = OVERLAPPED { hEvent: Event.0, ..Default::default() };
		match ConnectNamedPipe(Pipe.0, Some(&mut Ov)) {
			Ok(()) => {}
			Err(E) if E.code() == ERROR_PIPE_CONNECTED.to_hresult() => {}
			Err(E) if E.code() == ERROR_IO_PENDING.to_hresult() => {
				if !pump_until(Event.0, Some(CONNECT_TIMEOUT)) {
					crate::log("pick: foldwick didn't connect");
					abandon(Pipe.0, &Ov);
					return None;
				}
			}
			Err(_) => return None,
		}
		let _ = Owner;
		match client_image(Pipe.0) {
			Some(Img) if same_file(&Img, &Exe) || store_package_exe(&Img) => {}
			Other => {
				crate::log(&format!("pick: the pipe's other end is not foldwick ({:?}); Windows' dialog instead", Other));
				return None;
			}
		}
		let mut Out = Vec::new();
		crate::proto::write_msg(&mut Out, Req).ok()?;
		if !io(Pipe.0, Event.0, &mut Out, true) {
			return None;
		}
		let mut Len = [0u8; 4];
		if !io(Pipe.0, Event.0, &mut Len, false) {
			crate::log("pick: the answer didn't arrive (pipe closed)");
			return None;
		}
		let mut Body = vec![0u8; u32::from_le_bytes(Len).min(16 << 20) as usize];
		crate::log(&format!("pick: answer of {} bytes", Body.len()));
		if !io(Pipe.0, Event.0, &mut Body, false) {
			return None;
		}
		serde_json::from_slice(&Body).ok()
	}

}

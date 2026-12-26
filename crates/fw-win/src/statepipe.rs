use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
	CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_OUTBOUND, ReadFile, WriteFile,
};
use windows::Win32::System::Pipes::{
	ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, PeekNamedPipe,
	WaitNamedPipeW,
};
use windows::core::PCWSTR;

use crate::wide::wide;

pub fn pipe_name() -> String {

	let User = std::env::var("USERNAME").unwrap_or_default().to_lowercase();
	format!(r"\\.\pipe\foldwick-state-{User}-{}", crate::single_instance::session_id())

}

fn sddl(Sid: &str) -> String {
	format!("D:P(A;;GA;;;{Sid})(A;;GA;;;SY)(A;;GA;;;BA)")
}

pub fn serve(Answer: impl Fn() -> String + Send + 'static) -> bool {
	serve_at(pipe_name(), Answer)
}

fn serve_at(Name: String, Answer: impl Fn() -> String + Send + 'static) -> bool {

	let Some(Sid) = crate::dock::startuser::current_sid() else { return false };
	let mut Sd = PSECURITY_DESCRIPTOR::default();
	let Text = wide(sddl(&Sid));
	if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(Text.as_ptr()), SDDL_REVISION_1, &mut Sd, None) }.is_err() {
		return false;
	}
	let SdAddr = Sd.0 as usize;
	std::thread::Builder::new()
		.name("fw-state-pipe".into())
		.spawn(move || {
			let W = wide(&Name);
			loop {
				let Attrs = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: SdAddr as *mut _, bInheritHandle: false.into() };
				let Pipe = unsafe {
					CreateNamedPipeW(
						PCWSTR(W.as_ptr()),
						PIPE_ACCESS_OUTBOUND,
						PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
						PIPE_UNLIMITED_INSTANCES,
						1 << 20,
						0,
						0,
						Some(&Attrs),
					)
				};
				if Pipe.is_invalid() {
					log::warn!("state pipe: could not be made");
					break;
				}
				let Connected = unsafe { ConnectNamedPipe(Pipe, None) }.is_ok() || unsafe { windows::Win32::Foundation::GetLastError() } == windows::Win32::Foundation::ERROR_PIPE_CONNECTED;
				if Connected {
					let Text = Answer();
					let mut Wrote = 0u32;
					let _ = unsafe { WriteFile(Pipe, Some(Text.as_bytes()), Some(&mut Wrote), None) };
					let _ = unsafe { windows::Win32::Storage::FileSystem::FlushFileBuffers(Pipe) };
					let _ = unsafe { DisconnectNamedPipe(Pipe) };
				}
				let _ = unsafe { CloseHandle(Pipe) };
			}
			let _ = unsafe { LocalFree(Some(HLOCAL(SdAddr as *mut _))) };
		})
		.is_ok()

}

const READ_LIMIT: Duration = Duration::from_secs(5);

pub fn ask(Wait: Duration) -> Option<String> {
	ask_at(&pipe_name(), Wait, READ_LIMIT)
}

fn ask_at(Name: &str, Wait: Duration, ReadLimit: Duration) -> Option<String> {

	let W = wide(Name);
	unsafe {
		let _ = WaitNamedPipeW(PCWSTR(W.as_ptr()), Wait.as_millis().min(u32::MAX as u128) as u32);
		let H: HANDLE = CreateFileW(PCWSTR(W.as_ptr()), FILE_GENERIC_READ.0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
		let Until = std::time::Instant::now() + ReadLimit;
		let mut Out = Vec::new();
		let mut Buf = vec![0u8; 64 * 1024];
		let Ended = loop {
			let mut Ready = 0u32;
			if PeekNamedPipe(H, None, 0, None, Some(&mut Ready), None).is_err() {
				break true;
			}
			if Ready == 0 {
				if std::time::Instant::now() >= Until {
					break false;
				}
				std::thread::sleep(Duration::from_millis(5));
				continue;
			}
			let mut Got = 0u32;
			let N = (Ready as usize).min(Buf.len());
			if ReadFile(H, Some(&mut Buf[..N]), Some(&mut Got), None).is_err() || Got == 0 {
				break true;
			}
			Out.extend_from_slice(&Buf[..Got as usize]);
		};
		let _ = CloseHandle(H);
		if !Ended {
			return None;
		}
		String::from_utf8(Out).ok()
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_descriptor_names_only_the_user_system_and_admins() {
		assert_eq!(sddl("S-1-5-21-1-2-3-1001"), "D:P(A;;GA;;;S-1-5-21-1-2-3-1001)(A;;GA;;;SY)(A;;GA;;;BA)");
	}

	fn test_pipe(What: &str) -> String {
		format!(r"\\.\pipe\foldwick-state-test-{What}-{}", std::process::id())
	}

	#[test]
	fn an_answer_goes_through() {

		let Name = test_pipe("answer");
		assert!(serve_at(Name.clone(), || "{\"ok\":true}".to_string()));
		let Got = (0..50).find_map(|_| {
			std::thread::sleep(Duration::from_millis(20));
			ask_at(&Name, Duration::from_millis(200), READ_LIMIT)
		});
		assert_eq!(Got.as_deref(), Some("{\"ok\":true}"));

	}

	#[test]
	fn a_long_answer_comes_whole() {

		let Name = test_pipe("long");
		let Text: String = (0..20_000).map(|I| format!("{I},")).collect();
		let Want = Text.clone();
		assert!(serve_at(Name.clone(), move || Text.clone()));
		let Got = (0..50).find_map(|_| {
			std::thread::sleep(Duration::from_millis(20));
			ask_at(&Name, Duration::from_millis(200), READ_LIMIT)
		});
		assert_eq!(Got.map(|g| g.len()), Some(Want.len()));

	}

	#[test]
	fn a_pipe_that_never_answers_is_given_up_on() {

		let Name = test_pipe("silent");
		let W = wide(&Name);
		let Pipe = unsafe {
			CreateNamedPipeW(PCWSTR(W.as_ptr()), PIPE_ACCESS_OUTBOUND, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, 1 << 16, 0, 0, None)
		};
		assert!(!Pipe.is_invalid());
		let H = Pipe.0 as isize;
		let Server = std::thread::spawn(move || {
			let _ = unsafe { ConnectNamedPipe(HANDLE(H as *mut _), None) };
		});
		let T = std::time::Instant::now();
		assert_eq!(ask_at(&Name, Duration::from_secs(2), Duration::from_millis(300)), None);
		assert!(T.elapsed() < Duration::from_secs(5), "{:?}", T.elapsed());
		Server.join().unwrap();
		let _ = unsafe { CloseHandle(Pipe) };

	}
}

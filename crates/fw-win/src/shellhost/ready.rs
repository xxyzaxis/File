use std::ffi::OsStr;

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
use windows::core::PCWSTR;

pub const VAR: &str = "FOLDWICK_SHELL_READY_EVENT";

pub fn signal_if_asked() -> Result<bool, String> {
	match std::env::var_os(VAR) {
		Some(Name) if !Name.is_empty() => signal(&Name).map(|_| true),
		_ => Ok(false),
	}
}

pub fn signal(Name: &OsStr) -> Result<(), String> {

	use std::os::windows::ffi::OsStrExt;
	let W: Vec<u16> = Name.encode_wide().chain(std::iter::once(0)).collect();
	unsafe {
		let H = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(W.as_ptr())).map_err(|E| format!("open {}: {E}", Name.to_string_lossy()))?;
		let R = SetEvent(H).map_err(|E| format!("set {}: {E}", Name.to_string_lossy()));
		let _ = CloseHandle(H);
		R
	}

}

#[cfg(test)]
mod tests {
	use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT};
	use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
	use windows::core::PCWSTR;

	#[test]
	fn the_guards_event_is_signalled() {

		let Name = format!("Local\\foldwick-shell-ready-test-{}", std::process::id());
		let W: Vec<u16> = Name.encode_utf16().chain(std::iter::once(0)).collect();
		unsafe {
			let Ev = CreateEventW(None, true, false, PCWSTR(W.as_ptr())).unwrap();
			assert_eq!(WaitForSingleObject(Ev, 0), WAIT_TIMEOUT, "not signalled yet");
			super::signal(std::ffi::OsStr::new(&Name)).unwrap();
			assert_eq!(WaitForSingleObject(Ev, 0), WAIT_OBJECT_0, "signalled");
			let _ = CloseHandle(Ev);
		}

	}

	#[test]
	fn a_missing_event_is_an_error() {
		assert!(super::signal(std::ffi::OsStr::new("Local\\foldwick-no-such-event-for-a-test")).is_err());
	}
}

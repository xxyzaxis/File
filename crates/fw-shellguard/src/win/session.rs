use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Console::{CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT, SetConsoleCtrlHandler};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};
use windows::core::{BOOL, PCWSTR};

use super::{signals, wide};
use crate::sys::Session;
use crate::winro;

#[derive(Clone)]
pub struct Names {
	pub shell_ready: String,
	pub escape: String,
	pub guard_mutex: String,
}

impl Names {
	pub fn real() -> Names {
		Names {
			shell_ready: "ShellReadyEvent".into(),
			escape: "Local\\foldwick-shellguard-escape".into(),
			guard_mutex: "Local\\foldwick-shellguard-instance".into(),
		}
	}

	pub fn test() -> Names {
		Names {
			shell_ready: "Local\\foldwick-test-ShellReadyEvent".into(),
			escape: "Local\\foldwick-test-shellguard-escape".into(),
			guard_mutex: "Local\\foldwick-test-shellguard-instance".into(),
		}
	}
}

pub const PANIC_ACK_MS: u64 = 3_000;

pub struct RealSession {
	names: Names,
	ready: Option<isize>,
	guard_mutex: Option<isize>,
	panic_ack_ms: u64,
}

impl RealSession {
	pub fn new(Names: Names) -> RealSession {
		RealSession { names: Names, ready: None, guard_mutex: None, panic_ack_ms: PANIC_ACK_MS }
	}

	pub fn with_panic_ack_ms(mut self, Ms: u64) -> RealSession {

		self.panic_ack_ms = Ms;
		self

	}
}

impl Drop for RealSession {
	fn drop(&mut self) {

		self.release_identity();
		if let Some(H) = self.guard_mutex.take() {
			unsafe {
				let _ = CloseHandle(HANDLE(H as *mut _));
			}
		}

	}
}

unsafe extern "system" fn on_ctrl(CtrlType: u32) -> BOOL {

	if CtrlType == CTRL_LOGOFF_EVENT || CtrlType == CTRL_SHUTDOWN_EVENT {
		signals::ENDING.store(true, std::sync::atomic::Ordering::SeqCst);
		let H = signals::WAKE.load(std::sync::atomic::Ordering::SeqCst);
		if H != 0 {
			unsafe {
				let _ = SetEvent(HANDLE(H as *mut _));
			}
		}
		return BOOL(1);
	}
	BOOL(0)

}

pub fn install_end_session_handler() {
	unsafe {
		let _ = SetConsoleCtrlHandler(None, false);
		let _ = SetConsoleCtrlHandler(Some(on_ctrl), true);
	}
}

impl Session for RealSession {
	fn safe_mode(&mut self) -> bool {
		winro::safe_mode()
	}

	fn shift_held(&mut self) -> bool {
		winro::shift_held()
	}

	fn build(&mut self) -> Option<String> {
		winro::build()
	}

	fn create_shell_ready_event(&mut self) -> Result<(), String> {

		if self.ready.is_some() {
			return Ok(());
		}
		let Name = wide(&self.names.shell_ready);
		let H = unsafe { CreateEventW(None, true, false, PCWSTR(Name.as_ptr())) }.map_err(|E| E.to_string())?;
		if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
		}
		self.ready = Some(H.0 as isize);
		Ok(())

	}

	fn signal_shell_ready(&mut self) -> Result<(), String> {

		let Some(H) = self.ready else { return Err("ShellReadyEvent was never created".into()) };
		unsafe { SetEvent(HANDLE(H as *mut _)) }.map_err(|E| E.to_string())

	}

	fn release_identity(&mut self) {
		if let Some(H) = self.ready.take() {
			unsafe {
				let _ = CloseHandle(HANDLE(H as *mut _));
			}
		}
	}

	fn signal_running_guard_panic(&mut self) -> bool {

		let Name = wide(&self.names.escape);
		match unsafe { OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(Name.as_ptr())) } {
			Ok(H) => {
				let mut Taken = unsafe { SetEvent(H) }.is_ok();
				if Taken {
					let Started = Instant::now();
					while unsafe { WaitForSingleObject(H, 0) } == WAIT_OBJECT_0 {
						if Started.elapsed() >= Duration::from_millis(self.panic_ack_ms) {
							Taken = false;
							break;
						}
						std::thread::sleep(Duration::from_millis(25));
					}
				}
				unsafe {
					let _ = CloseHandle(H);
				}
				Taken
			}
			Err(_) => false,
		}

	}

	fn claim_guard_instance(&mut self) -> bool {

		if self.guard_mutex.is_some() {
			return true;
		}
		let Name = wide(&self.names.guard_mutex);
		let Ok(H) = (unsafe { CreateMutexW(None, false, PCWSTR(Name.as_ptr())) }) else {
			return true;
		};
		if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
			unsafe {
				let _ = CloseHandle(H);
			}
			return false;
		}
		self.guard_mutex = Some(H.0 as isize);
		true

	}

	fn session_ending(&mut self) -> bool {
		signals::ending() || unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn guard_instance_mutex_allows_one_owner_and_releases_on_drop() {

		let Names = Names {
			shell_ready: format!("Local\\foldwick-test-ready-{}", std::process::id()),
			escape: format!("Local\\foldwick-test-escape-{}", std::process::id()),
			guard_mutex: format!("Local\\foldwick-test-guard-mutex-{}", std::process::id()),
		};
		let mut First = RealSession::new(Names.clone());
		let mut Second = RealSession::new(Names.clone());
		assert!(First.claim_guard_instance(), "first guard claims the session mutex");
		assert!(First.claim_guard_instance(), "repeat call by the same guard stays idempotent");
		assert!(!Second.claim_guard_instance(), "second guard sees the first guard already running");
		drop(First);
		assert!(Second.claim_guard_instance(), "after the first guard drops, the next guard can claim it");

	}
}

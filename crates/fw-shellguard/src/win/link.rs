use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SYNCHRONIZATION_ACCESS_RIGHTS, SYNCHRONIZATION_SYNCHRONIZE, SetEvent};
use windows::core::PCWSTR;

use super::wide;
use crate::sys::HostLink;

pub struct RealLink {
	ready_name: String,
	done_name: String,
	ready: Option<isize>,
	done: Option<isize>,
}

impl RealLink {
	pub fn new(ReadyName: &str, DoneName: &str) -> RealLink {
		RealLink { ready_name: ReadyName.to_string(), done_name: DoneName.to_string(), ready: None, done: None }
	}
}

fn open(Name: &str, Rights: SYNCHRONIZATION_ACCESS_RIGHTS) -> Result<isize, String> {

	let W = wide(Name);
	unsafe { OpenEventW(Rights, false, PCWSTR(W.as_ptr())) }.map(|H| H.0 as isize).map_err(|E| format!("{Name}: {E}"))

}

impl HostLink for RealLink {
	fn arm(&mut self) -> Result<(), String> {

		self.ready = Some(open(&self.ready_name, EVENT_MODIFY_STATE)?);
		self.done = Some(open(&self.done_name, SYNCHRONIZATION_SYNCHRONIZE)?);
		Ok(())

	}

	fn done_waitable(&self) -> isize {
		self.done.unwrap_or(0)
	}

	fn confirm_ready(&mut self) -> Result<(), String> {

		let Some(H) = self.ready else { return Err("not armed".into()) };
		unsafe { SetEvent(HANDLE(H as *mut _)) }.map_err(|E| E.to_string())

	}
}

impl Drop for RealLink {
	fn drop(&mut self) {
		for H in [self.ready.take(), self.done.take()].into_iter().flatten() {
			unsafe {
				let _ = CloseHandle(HANDLE(H as *mut _));
			}
		}
	}
}

use fw_shellguard::sys::HostLink;
use fw_shellguard::win::link::RealLink;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::core::PCWSTR;

fn wide(S: &str) -> Vec<u16> {
	S.encode_utf16().chain(std::iter::once(0)).collect()
}

fn create(Name: &str) -> HANDLE {

	let W = wide(Name);
	unsafe { CreateEventW(None, true, false, PCWSTR(W.as_ptr())) }.expect("event")

}

#[test]
fn the_guard_sets_ready_and_hears_done_through_the_hosts_events() {

	let Pid = std::process::id();
	let (Rn, Dn) = (format!("Local\\fw-shellguard-test-link-ready-{Pid}"), format!("Local\\fw-shellguard-test-link-done-{Pid}"));
	let (Ready, Done) = (create(&Rn), create(&Dn));
	let mut Link = RealLink::new(&Rn, &Dn);
	assert_eq!(Link.done_waitable(), 0, "not armed yet");
	assert!(Link.confirm_ready().is_err(), "cannot confirm before it is armed");
	Link.arm().expect("arm");
	assert_ne!(Link.done_waitable(), 0);
	unsafe {
		assert_eq!(WaitForSingleObject(Ready, 0), WAIT_TIMEOUT);
		Link.confirm_ready().expect("confirm");
		assert_eq!(WaitForSingleObject(Ready, 0), WAIT_OBJECT_0, "the host sees the guard's confirmation");
		assert_eq!(WaitForSingleObject(HANDLE(Link.done_waitable() as *mut _), 0), WAIT_TIMEOUT);
		SetEvent(Done).expect("set done");
		assert_eq!(WaitForSingleObject(HANDLE(Link.done_waitable() as *mut _), 0), WAIT_OBJECT_0, "the guard sees the host's word");
	}
	drop(Link);
	unsafe {
		let _ = CloseHandle(Ready);
		let _ = CloseHandle(Done);
	}

}

#[test]
fn events_that_do_not_exist_cannot_be_armed() {

	let Pid = std::process::id();
	let mut Link = RealLink::new(&format!("Local\\fw-shellguard-test-nolink-a-{Pid}"), &format!("Local\\fw-shellguard-test-nolink-b-{Pid}"));
	assert!(Link.arm().is_err());
	assert_eq!(Link.done_waitable(), 0);

}

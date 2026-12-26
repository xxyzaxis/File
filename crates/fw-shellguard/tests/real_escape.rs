use std::time::{Duration, Instant};

use fw_shellguard::sys::{Hotkey, Processes, Session, Wait};
use fw_shellguard::win::hotkey::RealHotkey;
use fw_shellguard::win::procs::RealProcesses;
use fw_shellguard::win::session::{Names, RealSession};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
use windows::core::PCWSTR;

fn name(Tag: &str) -> String {
	format!("Local\\fw-shellguard-test-escape-{}-{Tag}", std::process::id())
}

fn session_for(Escape: &str, AckMs: u64) -> RealSession {
	RealSession::new(Names { shell_ready: format!("{Escape}-unused-ready"), escape: Escape.to_string(), guard_mutex: format!("{Escape}-unused-guard") }).with_panic_ack_ms(AckMs)
}

fn press(EventName: &str) {

	let Wide: Vec<u16> = EventName.encode_utf16().chain(std::iter::once(0)).collect();
	unsafe {
		let H = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(Wide.as_ptr())).unwrap();
		SetEvent(H).unwrap();
		let _ = CloseHandle(H);
	}

}

#[test]
fn a_press_survives_the_wait_that_woke_the_runner() {

	let N = name("press");
	let mut Hk = RealHotkey::new(&N);
	Hk.create_event_only().unwrap();
	let mut Procs = RealProcesses::new(None).without_windows();

	assert_eq!(Procs.wait(Hk.waitable(), Some(50)), Wait::Timeout);
	assert!(!Hk.take_pressed());

	press(&N);
	assert_eq!(Procs.wait(Hk.waitable(), Some(5_000)), Wait::Extra);
	assert!(Hk.take_pressed(), "the wait must not use the press up");
	assert!(!Hk.take_pressed());
	assert_eq!(Procs.wait(Hk.waitable(), Some(50)), Wait::Timeout, "and the wait does not fire again for the same press");

}

#[test]
fn two_presses_before_the_runner_looks_are_one_escape() {

	let N = name("double");
	let mut Hk = RealHotkey::new(&N);
	Hk.create_event_only().unwrap();
	press(&N);
	press(&N);
	assert!(Hk.take_pressed());
	assert!(!Hk.take_pressed());

}

#[test]
fn a_running_guard_that_takes_the_request_up_answers_the_panic_process() {

	let N = name("ack");
	let mut Hk = RealHotkey::new(&N);
	Hk.create_event_only().unwrap();
	let Guard = std::thread::spawn(move || {
		let Until = Instant::now() + Duration::from_secs(10);
		while Instant::now() < Until {
			if Hk.take_pressed() {
				return true;
			}
			std::thread::sleep(Duration::from_millis(10));
		}
		false
	});
	assert!(session_for(&N, 5_000).signal_running_guard_panic(), "handed over");
	assert!(Guard.join().unwrap(), "and the guard saw it");

}

#[test]
fn a_hung_guard_does_not_count_as_handed_over() {

	let N = name("hung");
	let mut Hk = RealHotkey::new(&N);
	Hk.create_event_only().unwrap();
	let T = Instant::now();
	assert!(!session_for(&N, 300).signal_running_guard_panic());
	assert!(T.elapsed() >= Duration::from_millis(250), "it waited for an answer first");
	assert!(Hk.take_pressed());

}

#[test]
fn no_guard_at_all_is_not_handed_over() {
	assert!(!session_for(&name("none"), 300).signal_running_guard_panic());
}

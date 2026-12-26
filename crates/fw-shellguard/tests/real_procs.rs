use std::path::PathBuf;

use fw_shellguard::sys::{HostLaunch, PidWait, Processes, Wait};
use fw_shellguard::win::procs::RealProcesses;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{EVENT_MODIFY_STATE, OpenEventW, SetEvent};
use windows::core::PCWSTR;

fn system32(Name: &str) -> PathBuf {
	PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join(Name)
}

fn launch(Exe: PathBuf, Args: &[&str], Tag: &str) -> HostLaunch {
	HostLaunch { exe: Exe, args: Args.iter().map(|S| S.to_string()).collect(), ready_event: format!("Local\\fw-shellguard-test-ready-{}-{Tag}", std::process::id()) }
}

fn procs() -> RealProcesses {
	RealProcesses::new(None).without_windows()
}

#[test]
fn the_exit_code_of_a_host_comes_back_with_its_pid() {

	let mut P = procs();
	let Pid = P.spawn_host(&launch(system32("cmd.exe"), &["/c", "exit 3"], "exit")).unwrap();
	assert_eq!(P.wait(0, Some(15_000)), Wait::HostExited { pid: Pid, code: 3 });
	assert_eq!(P.wait(0, Some(50)), Wait::Timeout);

}

#[test]
fn a_running_host_times_out_is_not_hung_and_can_be_killed() {

	let mut P = procs();
	let Pid = P.spawn_host(&launch(system32("PING.EXE"), &["-n", "20", "127.0.0.1"], "kill")).unwrap();
	assert_eq!(P.wait(0, Some(200)), Wait::Timeout);
	assert!(!P.host_hung(), "a console program has no window to hang");
	assert_eq!(P.wait_pid(Pid, 0, Some(100)), PidWait::Timeout, "alive");
	P.kill_host();
	assert_eq!(P.wait_pid(Pid, 0, Some(5_000)), PidWait::Gone);
	assert_eq!(P.wait(0, Some(50)), Wait::Timeout, "no host, nothing to report");

}

#[test]
fn a_process_id_that_does_not_exist_counts_as_gone_and_zero_is_a_plain_sleep() {

	let mut P = procs();
	assert_eq!(P.wait_pid(0xFFFF_FF00, 0, Some(10)), PidWait::Gone);
	let T = std::time::Instant::now();
	assert_eq!(P.wait_pid(0, 0, Some(120)), PidWait::Timeout);
	assert!(T.elapsed().as_millis() >= 100);

}

#[test]
fn the_ready_event_wakes_the_wait_once() {

	let mut P = procs();
	let L = launch(system32("PING.EXE"), &["-n", "20", "127.0.0.1"], "ready");
	P.spawn_host(&L).unwrap();
	assert_eq!(P.wait(0, Some(100)), Wait::Timeout);
	let Name: Vec<u16> = L.ready_event.encode_utf16().chain(std::iter::once(0)).collect();
	unsafe {
		let H = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(Name.as_ptr())).unwrap();
		SetEvent(H).unwrap();
		let _ = CloseHandle(H);
	}
	assert_eq!(P.wait(0, Some(5_000)), Wait::HostReady);
	assert_eq!(P.wait(0, Some(100)), Wait::Timeout);
	P.kill_host();

}

#[test]
fn a_host_that_does_not_exist_is_an_error_not_a_crash() {

	let mut P = procs();
	let Failure = P.spawn_host(&launch(system32("no-such-host.exe"), &[], "missing")).unwrap_err();
	assert!(Failure.contains("no-such-host.exe"), "{Failure}");

}

#[test]
fn the_self_test_wants_a_program_not_a_text_file() {

	let mut P = procs();
	assert!(P.host_self_test(&launch(system32("cmd.exe"), &[], "st")));
	assert!(!P.host_self_test(&launch(system32("no-such-host.exe"), &[], "st")));
	let Txt = std::env::temp_dir().join(format!("fw-shellguard-test-{}-selftest.txt", std::process::id()));
	std::fs::write(&Txt, b"hello").unwrap();
	assert!(!P.host_self_test(&launch(Txt.clone(), &[], "st")));
	let _ = std::fs::remove_file(&Txt);

}

#[test]
fn a_missing_explorer_stand_in_is_reported_and_nothing_is_started() {

	let mut P = RealProcesses::new(Some(PathBuf::from("Z:\\no\\such\\stand-in.exe"))).without_windows();
	assert!(P.start_explorer().is_err());
	assert!(!P.explorer_shell_up(0));

}

#[test]
fn the_read_only_queries_run() {

	assert!(fw_shellguard::winro::read_shell_value().is_ok());
	assert!(fw_shellguard::winro::read_override_policy().is_ok());
	assert!(fw_shellguard::winro::build().is_some());
	let _ = fw_shellguard::winro::safe_mode();
	let _ = fw_shellguard::winro::shift_held();

}

fn spawn_ping() -> std::process::Child {

	use std::os::windows::process::CommandExt;
	std::process::Command::new(system32("PING.EXE"))
		.args(["-n", "30", "127.0.0.1"])
		.creation_flags(0x0800_0000)
		.stdin(std::process::Stdio::null())
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.spawn()
		.unwrap()

}

#[test]
fn an_adopted_host_with_the_right_image_is_ended() {

	let mut Orphan = spawn_ping();
	let mut P = procs();
	P.kill_host();
	assert!(Orphan.try_wait().unwrap().is_none(), "not adopted: untouched");
	P.adopt_host(Orphan.id(), &system32("PING.EXE"));
	P.kill_host();
	assert!(Orphan.try_wait().unwrap().is_some(), "adopted and ended");

}

#[test]
fn an_adopted_process_running_some_other_program_is_left_alone() {

	let mut Other = spawn_ping();
	let mut P = procs();
	P.adopt_host(Other.id(), &system32("cmd.exe"));
	P.kill_host();
	assert!(Other.try_wait().unwrap().is_none(), "wrong image: not ended");
	let _ = Other.kill();
	let _ = Other.wait();

}

#[test]
fn adopting_this_process_or_a_dead_id_ends_nothing() {

	let mut P = procs();
	P.adopt_host(std::process::id(), &std::env::current_exe().unwrap());
	P.kill_host();
	P.adopt_host(0xFFFF_FF00, &system32("PING.EXE"));
	P.kill_host();
	P.adopt_host(0, &system32("PING.EXE"));
	P.kill_host();

}

fn temp_cmd(Tag: &str, Body: &str) -> (PathBuf, PathBuf) {

	let Dir = std::env::temp_dir().join(format!("fw-shellguard-test-{}-{Tag}", std::process::id()));
	let _ = std::fs::remove_dir_all(&Dir);
	std::fs::create_dir_all(&Dir).unwrap();
	let File = Dir.join("standin.cmd");
	std::fs::write(&File, Body).unwrap();
	(Dir, File)

}

#[test]
fn a_second_start_while_the_first_explorer_still_runs_starts_nothing() {

	let (Dir, File) = temp_cmd("slow-explorer", "@ping -n 6 127.0.0.1 >nul\r\n");
	let mut P = RealProcesses::new(Some(File)).without_windows();
	P.start_explorer().unwrap();
	assert_eq!(P.explorer_starts(), 1);
	assert!(P.explorer_shell_up(0));
	P.start_explorer().unwrap();
	P.start_explorer().unwrap();
	assert_eq!(P.explorer_starts(), 1, "still the first one");
	let T = std::time::Instant::now();
	while P.explorer_shell_up(0) && T.elapsed().as_secs() < 15 {
		std::thread::sleep(std::time::Duration::from_millis(100));
	}
	let _ = std::fs::remove_dir_all(&Dir);

}

#[test]
fn a_second_start_after_the_first_explorer_ended_starts_another() {

	let (Dir, File) = temp_cmd("dead-explorer", "@exit /b 0\r\n");
	let mut P = RealProcesses::new(Some(File)).without_windows();
	P.start_explorer().unwrap();
	let T = std::time::Instant::now();
	while P.explorer_shell_up(0) && T.elapsed().as_secs() < 10 {
		std::thread::sleep(std::time::Duration::from_millis(50));
	}
	assert!(!P.explorer_shell_up(0), "the stand-in ended");
	P.start_explorer().unwrap();
	assert_eq!(P.explorer_starts(), 2);
	let _ = std::fs::remove_dir_all(&Dir);

}

#[test]
fn a_test_run_never_looks_at_the_real_explorer() {

	let mut P = RealProcesses::new(Some(PathBuf::from(r"Z:\no\such\stand-in.exe"))).without_windows();
	assert!(!P.explorer_owns_shell_window());

}

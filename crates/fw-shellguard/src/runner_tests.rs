use std::path::PathBuf;

use crate::beside::run_beside;
use crate::fakes::World;
use crate::machine::{Crash, Message, Outcome, Persist, Reason};
use crate::runner::{RunConfig, RunReport, run_guard};
use crate::statefile::{ShellStateFile, WorkAreaRec};
use crate::sys::{HostLaunch, PidWait, StateStore, Sys, Wait};

fn cfg(Panic: bool) -> RunConfig {
	RunConfig { launch: HostLaunch { exe: PathBuf::from("C:\\app\\foldwick.exe"), args: vec!["--shell".into()], ready_event: "Local\\ready".into() }, panic: Panic }
}

fn world() -> World {

	let mut W = World::new(1_000_000);
	W.store.file.apply(&Persist::Ready { build: Some("26300.9974".into()), crashes: vec![] });
	W

}

fn go(W: &mut World, Panic: bool) -> (RunReport, Vec<String>) {

	let mut Lines = Vec::new();
	let Report = {
		let mut Log = |S: &str| Lines.push(S.to_string());
		let mut Sys = W.sys();
		run_guard(&mut Sys, &cfg(Panic), &mut Log)
	};
	(Report, Lines)

}

fn count(W: &World, Prefix: &str) -> usize {
	W.calls().iter().filter(|C| C.starts_with(Prefix)).count()
}

fn ready(Pid: u32) -> (u64, Wait) {

	let _ = Pid;
	(0, Wait::HostReady)

}

#[test]
fn run_then_escape_returns_to_explorer_in_the_planned_order() {

	let mut W = world();
	W.procs.waits.extend([ready(101), (1000, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report, RunReport { outcome: Some(Outcome::FellBack(Reason::Escape)), exit_code: 0 });

	let Calls = W.calls();
	let P = |Prefix: &str| W.pos(Prefix).unwrap_or_else(|| panic!("{Prefix} was never called: {Calls:?}"));
	assert!(P("hotkey.arm") < P("procs.spawn_host"));
	assert!(P("session.create_shell_ready_event") < P("procs.spawn_host"));
	assert!(P("procs.spawn_host") < P("session.signal_shell_ready"));
	assert!(P("session.release_identity") < P("registry.delete_shell_value"), "identity goes first");
	assert!(P("registry.delete_shell_value") < P("procs.start_explorer"), "the value goes before Explorer starts: {Calls:?}");
	assert!(P("procs.kill_host") < P("procs.start_explorer"));
	assert!(P("workarea.restore") < P("procs.start_explorer"));

	assert!(W.registry.shell.is_none());
	assert!(W.ui.messages.is_empty());
	let F = &W.store.file;
	assert_eq!(F.fallback_reason(), Some(Reason::Escape));
	assert_eq!(F.value_cleared(), Some(true));
	assert_eq!(F.unresolved(), None);

}

#[test]
fn a_host_that_keeps_crashing_ends_in_explorer_and_the_switch_turns_off() {

	let mut W = world();
	W.procs.waits.extend([(0, Wait::HostExited { pid: 101, code: 1 }), (0, Wait::HostExited { pid: 102, code: 1 })]);
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::CrashLoop)));
	assert_eq!(count(&W, "procs.spawn_host"), 2);
	assert_eq!(count(&W, "taskbar.show"), 2, "after the first crash, and once in the fall-back that the second crash goes straight into");
	assert!(W.registry.shell.is_none());
	assert_eq!(W.store.file.fallback_reason(), Some(Reason::CrashLoop));
	assert!(W.store.file.crashes().is_empty(), "a cleared switch starts with a clean log");
	assert_eq!(count(&W, "procs.start_explorer"), 1);

}

#[test]
fn a_host_that_cannot_be_started_at_all_ends_in_explorer() {

	let mut W = world();
	W.procs.spawn.extend([Err("not found".into()), Err("not found".into())]);
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::CrashLoop)));
	assert_eq!(count(&W, "procs.spawn_host"), 2);
	assert!(W.registry.shell.is_none());

}

#[test]
fn backoff_goes_through_the_runner_and_the_fake_clock() {

	let mut W = world();
	W.procs.waits.extend([
		ready(101),
		(20_000, Wait::HostExited { pid: 101, code: 1 }),
		ready(102),
		(20_000, Wait::HostExited { pid: 102, code: 1 }),
		(1_000, Wait::Timeout),
		ready(103),
		(5_000, Wait::Extra),
	]);
	W.hotkey.pressed.push_back(true);
	let Before = W.time.get();
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Escape)));
	assert_eq!(count(&W, "procs.spawn_host"), 3);
	assert_eq!(W.time.get() - Before, 20_000 + 20_000 + 1_000 + 5_000);

}

#[test]
fn a_hung_host_is_killed_and_restarted() {

	let mut W = world();
	W.procs.waits.extend([
		ready(101),
		(10_000, Wait::Timeout),
		(10_000, Wait::Timeout),
		ready(102),
		(1_000, Wait::Extra),
	]);
	W.procs.hung.extend([true, true]);
	W.hotkey.pressed.push_back(true);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Escape)));
	assert!(count(&W, "procs.kill_host") >= 2, "once for the hang, once in the fall-back: {:?}", W.calls());
	assert_eq!(count(&W, "procs.spawn_host"), 2);

}

#[test]
fn the_host_asking_to_leave_returns_to_explorer() {

	let mut W = world();
	W.procs.waits.extend([ready(101), (3_600_000, Wait::HostExited { pid: 101, code: crate::machine::EXIT_LEAVE })]);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::UserExit)));
	assert!(W.registry.shell.is_none());
	assert_eq!(count(&W, "procs.start_explorer"), 0, "Explorer was reported up already by the default fake");

}

#[test]
fn a_host_that_exits_zero_while_the_user_signs_out_leaves_the_switch_alone() {

	let mut W = world();
	W.procs.waits.extend([ready(101), (3_600_000, Wait::HostExited { pid: 101, code: 0 })]);
	W.session.ending.push_back(true);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report, RunReport { outcome: Some(Outcome::SessionEnded), exit_code: 0 });
	assert!(W.registry.shell.is_some(), "the Shell value stays");
	assert_eq!(count(&W, "registry."), 0);
	assert_eq!(count(&W, "procs.start_explorer"), 0);
	assert_eq!(count(&W, "procs.spawn_host"), 1, "and the host is not started again");

}

#[test]
fn a_crash_while_the_user_signs_out_is_not_a_crash() {

	let mut W = world();
	W.procs.waits.extend([ready(101), (1_000, Wait::HostExited { pid: 101, code: 1 })]);
	W.session.ending.push_back(true);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::SessionEnded));
	assert!(W.registry.shell.is_some());
	assert!(W.store.file.crashes().is_empty());

}

#[test]
fn a_host_that_exits_zero_on_its_own_is_started_again_and_the_switch_stays_on() {

	let mut W = world();
	W.procs.waits.extend([ready(101), (3_600_000, Wait::HostExited { pid: 101, code: 0 }), ready(102), (1, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Escape)), "only the escape chord ended it");
	assert_eq!(count(&W, "procs.spawn_host"), 2);
	assert_eq!(count(&W, "registry.delete_shell_value"), 1, "once, in the fall-back at the end");
	assert!(W.pos("procs.spawn_host").unwrap() < W.pos("registry.delete_shell_value").unwrap());

}

#[test]
fn explorer_already_the_shell_stops_the_guard_before_it_starts_a_host() {

	let mut W = world();
	W.procs.explorer_is_shell = true;
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report, RunReport { outcome: Some(Outcome::ExplorerHasShell), exit_code: 0 });
	assert_eq!(count(&W, "procs.spawn_host"), 0);
	assert_eq!(count(&W, "session.create_shell_ready_event"), 0, "Explorer's ShellReadyEvent is not touched either");
	assert!(W.registry.shell.is_some(), "the value stays: this run was not the one that decides");
	assert_eq!(count(&W, "procs.start_explorer"), 0);

}

#[test]
fn panic_does_not_ask_whether_explorer_is_the_shell() {

	let mut W = world();
	W.procs.explorer_is_shell = true;
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, true);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Panic)));
	assert_eq!(count(&W, "procs.explorer_owns_shell_window"), 0);
	assert!(W.registry.shell.is_none());

}

#[test]
fn the_host_pid_is_kept_in_the_state_file_only_while_the_host_runs() {

	let mut W = world();
	W.procs.waits.extend([ready(101), (1_000, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	go(&mut W, false);
	assert_eq!(W.store.file.host_pid(), None);

	struct Spy {
		inner: crate::fakes::MemStore,
		seen: Vec<Option<u32>>,
	}
	impl StateStore for Spy {
		fn load(&mut self) -> ShellStateFile {
			self.inner.load()
		}
		fn save(&mut self, F: &ShellStateFile) -> Result<(), String> {

			self.seen.push(F.host_pid());
			self.inner.save(F)

		}
	}
	let mut W = world();
	W.procs.waits.extend([ready(101), (1_000, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	let mut Spy = Spy { inner: crate::fakes::MemStore::new(W.store.file.clone()), seen: vec![] };
	run_with_store(&mut W, &mut Spy, false);
	assert!(Spy.seen.contains(&Some(101)), "{:?}", Spy.seen);
	assert_eq!(Spy.seen.last().copied().flatten(), None);

}

fn run_with_store(W: &mut World, Store: &mut dyn StateStore, Panic: bool) -> RunReport {

	let mut Log = |_: &str| {};
	let mut Sys = Sys {
		clock: &W.clock,
		registry: &mut W.registry,
		procs: &mut W.procs,
		hotkey: &mut W.hotkey,
		session: &mut W.session,
		workarea: &mut W.workarea,
		taskbar: &mut W.taskbar,
		store: Store,
		ui: &mut W.ui,
	};
	run_guard(&mut Sys, &cfg(Panic), &mut Log)

}

#[test]
fn a_standalone_panic_ends_the_host_the_dead_guard_left() {

	let mut W = world();
	W.store.file.set_host_pid(Some(4242));
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, true);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Panic)));
	let Calls = W.calls();
	let P = |Prefix: &str| W.pos(Prefix).unwrap_or_else(|| panic!("{Prefix} missing: {Calls:?}"));
	assert!(P("procs.adopt_host 4242") < P("procs.kill_host"));
	assert!(P("procs.kill_host") < P("procs.start_explorer"), "the host's window is gone before Explorer starts");
	assert_eq!(W.store.file.host_pid(), None);

}

#[test]
fn a_panic_that_was_handed_to_a_running_guard_adopts_nothing() {

	let mut W = world();
	W.store.file.set_host_pid(Some(4242));
	W.session.delegate_ok = true;
	go(&mut W, true);
	assert_eq!(count(&W, "procs.adopt_host"), 0);
	assert_eq!(W.store.file.host_pid(), Some(4242), "the running guard owns that host");

}

#[test]
fn no_host_pid_in_the_file_means_nothing_is_adopted() {

	let mut W = world();
	W.procs.explorer_up.extend([false, true]);
	go(&mut W, true);
	assert_eq!(count(&W, "procs.adopt_host"), 0);

}

#[test]
fn what_the_host_wrote_after_the_guard_started_survives_the_guards_writes_and_is_restored() {

	struct HostWrites {
		inner: crate::fakes::MemStore,
		loads: usize,
	}
	impl StateStore for HostWrites {
		fn load(&mut self) -> ShellStateFile {

			self.loads += 1;
			if self.loads == 2 {
				self.inner.file.set_original_work_areas(&[WorkAreaRec { monitor: "A".into(), rect: [0, 0, 1920, 1040] }]);
				self.inner.file.set_pending_restore(true);
			}
			self.inner.load()

		}
		fn save(&mut self, F: &ShellStateFile) -> Result<(), String> {
			self.inner.save(F)
		}
	}
	let mut W = world();
	W.procs.waits.extend([ready(101), (50_000, Wait::HostExited { pid: 101, code: 1 }), ready(102), (1, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	let mut Store = HostWrites { inner: crate::fakes::MemStore::new(W.store.file.clone()), loads: 0 };
	run_with_store(&mut W, &mut Store, false);
	let FirstRestore = &W.workarea.restored[0];
	assert_eq!(FirstRestore, &vec![WorkAreaRec { monitor: "A".into(), rect: [0, 0, 1920, 1040] }], "restored from what the host wrote, not from the copy read at start");
	assert!(!Store.inner.file.pending_restore(), "cleared after the restore");
	assert_eq!(Store.inner.file.original_work_areas().len(), 1, "the host's keys are still there");

}

#[test]
fn a_write_of_the_guard_keeps_keys_the_host_added_in_between() {

	struct HostAdds {
		inner: crate::fakes::MemStore,
		loads: usize,
	}
	impl StateStore for HostAdds {
		fn load(&mut self) -> ShellStateFile {

			self.loads += 1;
			if self.loads == 2 {
				self.inner.file.set_host_exe("C:\\app\\foldwick.exe");
				self.inner.file.set_original_work_areas(&[WorkAreaRec { monitor: "A".into(), rect: [0, 0, 10, 10] }]);
			}
			self.inner.load()

		}
		fn save(&mut self, F: &ShellStateFile) -> Result<(), String> {
			self.inner.save(F)
		}
	}
	let mut W = world();
	W.procs.waits.extend([ready(101), (1, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	let mut Store = HostAdds { inner: crate::fakes::MemStore::new(W.store.file.clone()), loads: 0 };
	run_with_store(&mut W, &mut Store, false);
	assert_eq!(Store.inner.file.host_exe(), Some("C:\\app\\foldwick.exe"));
	assert_eq!(Store.inner.file.original_work_areas().len(), 1);

}

#[test]
fn a_planned_restart_does_not_count_and_does_not_touch_explorer() {

	let mut W = world();
	W.procs.waits.extend([ready(101), (60_000, Wait::HostExited { pid: 101, code: crate::machine::EXIT_RESTART }), ready(102), (1, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Escape)));
	assert_eq!(count(&W, "procs.spawn_host"), 2);

}

#[test]
fn a_failed_self_test_never_starts_the_host() {

	let mut W = World::new(0);
	W.procs.self_test = false;
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::SelfTestFailed)));
	assert_eq!(count(&W, "procs.spawn_host"), 0);
	assert!(W.registry.shell.is_none());
	assert!(W.pos("procs.host_self_test").is_some());

}

#[test]
fn the_self_test_passes_once_and_is_not_repeated_for_the_same_build() {

	let mut W = World::new(0);
	W.procs.waits.extend([ready(101), (1, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	go(&mut W, false);
	assert_eq!(count(&W, "procs.host_self_test"), 1);
	assert_eq!(W.store.file.last_known_good_build(), Some("26300.9974"));

}

#[test]
fn safe_mode_starts_explorer_and_leaves_the_value() {

	let mut W = world();
	W.session.safe_mode = true;
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::SafeMode)));
	assert!(W.registry.shell.is_some(), "the value stays for the next normal sign-in");
	assert_eq!(count(&W, "registry.delete"), 0);
	assert_eq!(count(&W, "procs.spawn_host"), 0);
	assert_eq!(count(&W, "procs.start_explorer"), 1);
	assert_eq!(W.store.file.unresolved(), None);

}

#[test]
fn shift_at_sign_in_skips_the_shell_once() {

	let mut W = world();
	W.session.shift = true;
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::UserSkip)));
	assert!(W.registry.shell.is_some());
	assert_eq!(count(&W, "procs.start_explorer"), 1);

}

#[test]
fn panic_deletes_the_value_and_starts_explorer() {

	let mut W = world();
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, true);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Panic)));
	assert!(W.registry.shell.is_none());
	assert_eq!(count(&W, "procs.start_explorer"), 1);
	assert_eq!(count(&W, "hotkey.arm"), 0, "a panic process arms nothing");
	assert!(W.pos("session.signal_running_guard_panic").is_some(), "it asks a running guard first");

}

#[test]
fn panic_in_safe_mode_still_deletes_the_value() {

	let mut W = world();
	W.session.safe_mode = true;
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, true);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Panic)));
	assert!(W.registry.shell.is_none());

}

#[test]
fn panic_handed_to_a_running_guard_does_nothing_itself() {

	let mut W = world();
	W.session.delegate_ok = true;
	let (Report, _) = go(&mut W, true);
	assert_eq!(Report, RunReport { outcome: Some(Outcome::Delegated), exit_code: 0 });
	assert!(W.registry.shell.is_some());
	assert_eq!(count(&W, "procs.start_explorer"), 0, "two Explorer starts would open a folder window");
	assert_eq!(count(&W, "registry.delete"), 0);

}

#[test]
fn the_session_ending_exits_quietly() {

	let mut W = world();
	W.procs.waits.extend([ready(101), (1, Wait::Extra)]);
	W.session.ending.push_back(true);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report, RunReport { outcome: Some(Outcome::SessionEnded), exit_code: 0 });
	assert!(W.registry.shell.is_some());
	assert_eq!(count(&W, "procs.start_explorer"), 0);

}

#[test]
fn a_spurious_wake_of_the_extra_handle_is_ignored() {

	let mut W = world();
	W.procs.waits.extend([ready(101), (1, Wait::Extra), (1, Wait::Extra)]);
	W.hotkey.pressed.extend([false, true]);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Escape)));

}

#[test]
fn a_value_that_cannot_be_cleared_is_reported_and_retried_at_the_next_start_without_a_second_explorer() {

	let mut W = world();
	W.registry.fail_delete = true;
	W.procs.waits.extend([ready(101), (1, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Escape)));
	assert_eq!(W.ui.messages, vec![Message { value_left: true, explorer_down: false }]);
	assert_eq!(count(&W, "procs.start_explorer"), 1, "the user still gets a desktop");
	assert_eq!(W.store.file.unresolved(), Some(Reason::Escape));
	assert!(W.registry.shell.is_some());

	W.registry.fail_delete = false;
	W.ui.messages.clear();
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Escape)));
	assert!(W.registry.shell.is_none());
	assert_eq!(W.store.file.unresolved(), None);
	assert_eq!(count(&W, "procs.spawn_host"), 1, "the second start never launched the host");
	assert_eq!(count(&W, "procs.start_explorer"), 1, "Explorer was up already: not started a second time");
	assert!(W.ui.messages.is_empty());

}

#[test]
fn an_unresolved_record_is_ignored_when_the_value_is_gone() {

	let mut W = world();
	W.store.file.apply(&Persist::FallbackStart { reason: Reason::Escape, crashes: vec![] });
	W.registry.shell = None;
	W.procs.waits.extend([ready(101), (1, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	let (_, Lines) = go(&mut W, false);
	assert_eq!(count(&W, "procs.spawn_host"), 1, "the guard carries on normally: {Lines:?}");

}

#[test]
fn explorer_that_never_starts_gives_a_message_and_exit_code_one() {

	let mut W = world();
	W.procs.explorer_up.extend([false, false, false]);
	W.procs.explorer_start.extend([true, true]);
	let (Report, _) = go(&mut W, true);
	assert_eq!(Report, RunReport { outcome: Some(Outcome::FellBack(Reason::Panic)), exit_code: 1 });
	assert_eq!(W.ui.messages, vec![Message { value_left: false, explorer_down: true }]);
	assert_eq!(count(&W, "procs.start_explorer"), 2);

}

#[test]
fn work_areas_saved_by_the_host_are_put_back_when_the_host_dies() {

	let mut W = world();
	W.procs.waits.extend([ready(101), (50_000, Wait::HostExited { pid: 101, code: 1 }), ready(102), (1, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	go(&mut W, false);
	assert!(!W.workarea.restored.is_empty() && W.workarea.restored.iter().all(|r| r.is_empty()));
	assert!(W.pos("workarea.restore").is_some());

}

#[test]
fn a_pending_restore_in_the_state_file_is_carried_out_once_and_cleared() {

	let Dir = std::env::temp_dir().join(format!("fw-shellguard-test-{}-run-pending", std::process::id()));
	let _ = std::fs::remove_dir_all(&Dir);
	std::fs::create_dir_all(&Dir).unwrap();
	let Path = Dir.join("shell-state.json");
	std::fs::write(
		&Path,
		r#"{"version":1,"pending_restore":true,"last_known_good_build":"26300.9974","original_work_areas":[{"monitor":"A","rect":[0,0,1920,1040]},{"monitor":"B","rect":[-1080,-200,0,1720]}]}"#,
	)
	.unwrap();
	let mut W = World::new(5_000_000);
	W.store.file = ShellStateFile::load(&Path);
	W.procs.waits.extend([ready(101), (1, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	go(&mut W, false);
	assert_eq!(W.workarea.restored[0], vec![WorkAreaRec { monitor: "A".into(), rect: [0, 0, 1920, 1040] }, WorkAreaRec { monitor: "B".into(), rect: [-1080, -200, 0, 1720] }]);
	assert!(!W.store.file.pending_restore(), "cleared once it was done");
	assert!(W.pos("workarea.restore").unwrap() < W.pos("procs.spawn_host").unwrap(), "undone before the new host starts");
	let _ = std::fs::remove_dir_all(&Dir);

}

#[test]
fn a_corrupt_state_file_means_a_restore_is_assumed_pending() {

	let Dir = std::env::temp_dir().join(format!("fw-shellguard-test-{}-run-corrupt", std::process::id()));
	let _ = std::fs::remove_dir_all(&Dir);
	std::fs::create_dir_all(&Dir).unwrap();
	let Path = Dir.join("shell-state.json");
	std::fs::write(&Path, b"{ this is not json").unwrap();
	let mut W = World::new(0);
	W.store.file = ShellStateFile::load(&Path);
	W.procs.waits.extend([ready(101), (1, Wait::Extra)]);
	W.hotkey.pressed.push_back(true);
	go(&mut W, false);
	assert!(W.pos("workarea.restore").is_some());
	assert!(W.pos("taskbar.show").is_some());
	let _ = std::fs::remove_dir_all(&Dir);

}

#[test]
fn a_state_file_from_a_newer_version_does_not_stop_the_way_back() {

	let Dir = std::env::temp_dir().join(format!("fw-shellguard-test-{}-run-newer", std::process::id()));
	let _ = std::fs::remove_dir_all(&Dir);
	std::fs::create_dir_all(&Dir).unwrap();
	let Path = Dir.join("shell-state.json");
	std::fs::write(&Path, r#"{"version":9,"crashes":[]}"#).unwrap();
	let mut W = World::new(0);
	W.store.file = ShellStateFile::load(&Path);
	assert!(!W.store.file.writable);
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, true);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::Panic)));
	assert!(W.registry.shell.is_none());
	assert_eq!(W.store.saves, 0, "nothing was written over the newer file");
	let _ = std::fs::remove_dir_all(&Dir);

}

#[test]
fn crashes_logged_by_an_earlier_guard_count_in_this_one() {

	let mut W = world();
	let Now = W.time.get();
	W.store.file.apply(&Persist::Crashes(vec![Crash { at: Now - 20_000, uptime_ms: 5_000 }, Crash { at: Now - 10_000, uptime_ms: 5_000 }]));
	W.procs.waits.extend([(0, Wait::HostExited { pid: 101, code: 1 })]);
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report.outcome, Some(Outcome::FellBack(Reason::CrashLoop)), "the third crash inside a minute, across guard restarts");

}

fn beside(W: &mut World, Pid: u32) -> (i32, Vec<String>) {

	let mut Lines = Vec::new();
	let Code = {
		let mut Log = |S: &str| Lines.push(S.to_string());
		let mut Sys = W.sys();
		run_beside(&mut Sys, Pid, &mut Log)
	};
	(Code, Lines)

}

#[test]
fn beside_guard_shows_the_taskbar_when_the_host_dies_and_clears_the_flag() {

	let mut W = world();
	W.store.file.set_pending_restore(true);
	W.procs.pid_waits.extend([(0, PidWait::Timeout) , (500, PidWait::Gone)]);
	let (Code, _) = beside(&mut W, 4242);
	assert_eq!(Code, 0);
	assert_eq!(count(&W, "taskbar.show"), 1);
	assert!(!W.store.file.pending_restore());
	assert_eq!(count(&W, "registry."), 0);
	assert_eq!(count(&W, "procs.start_explorer"), 0);
	assert_eq!(count(&W, "procs.spawn_host"), 0);

}

#[test]
fn beside_guard_puts_the_work_areas_back_before_it_clears_the_shared_flag() {

	let mut W = world();
	W.store.file.set_pending_restore(true);
	W.store.file.set_original_work_areas(&[WorkAreaRec { monitor: "A".into(), rect: [0, 0, 1920, 1040] }]);
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (500, PidWait::Gone)]);
	let (Code, _) = beside(&mut W, 4242);
	assert_eq!(Code, 0);
	assert_eq!(W.workarea.restored, vec![vec![WorkAreaRec { monitor: "A".into(), rect: [0, 0, 1920, 1040] }]]);
	assert!(W.pos("taskbar.show").unwrap() < W.pos("workarea.restore").unwrap());
	assert!(!W.store.file.pending_restore());
	assert_eq!(W.store.file.original_work_areas().len(), 1, "the rectangles stay for the host's next run");

}

#[test]
fn beside_guard_keeps_the_flag_when_the_work_areas_cannot_be_put_back() {

	let mut W = world();
	W.store.file.set_pending_restore(true);
	W.store.file.set_original_work_areas(&[WorkAreaRec { monitor: "A".into(), rect: [0, 0, 1920, 1040] }]);
	W.workarea.fail = true;
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (500, PidWait::Gone)]);
	let (_, Lines) = beside(&mut W, 4242);
	assert!(W.store.file.pending_restore(), "so that the next start tries again");
	assert!(Lines.iter().any(|l| l.contains("work areas not restored")));

}

#[test]
fn beside_guard_with_nothing_pending_touches_no_work_area() {

	let mut W = world();
	W.store.file.set_original_work_areas(&[WorkAreaRec { monitor: "A".into(), rect: [0, 0, 1920, 1040] }]);
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (500, PidWait::Gone)]);
	beside(&mut W, 4242);
	assert_eq!(count(&W, "workarea.restore"), 0, "the host never said it changed one");

}

#[test]
fn beside_guard_with_a_host_already_dead_acts_at_once() {

	let mut W = world();
	let (Code, _) = beside(&mut W, 4242);
	assert_eq!(Code, 0);
	assert_eq!(count(&W, "taskbar.show"), 1);

}

#[test]
fn beside_guard_waits_for_explorer_to_come_back_and_gives_up_in_the_end() {

	let mut W = world();
	W.store.file.set_pending_restore(true);
	W.taskbar.results.extend([Err("no".to_string()), Ok(0), Ok(1)]);
	let Before = W.time.get();
	let (Code, _) = beside(&mut W, 4242);
	assert_eq!(Code, 0);
	assert_eq!(count(&W, "taskbar.show"), 3);
	assert_eq!(W.time.get() - Before, 2 * crate::beside::RETRY_MS, "a second between tries");

	let mut W = world();
	W.store.file.set_pending_restore(true);
	W.taskbar.results.extend(std::iter::repeat_n(Err("no".to_string()), 10));
	let (Code, _) = beside(&mut W, 4242);
	assert_eq!(Code, 1);
	assert_eq!(count(&W, "taskbar.show"), crate::beside::RETRIES as usize);
	assert!(W.store.file.pending_restore(), "the flag stays so the next start tries again");

}

#[test]
fn beside_guard_exits_quietly_when_the_session_ends() {

	let mut W = world();
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Gone)]);
	W.session.ending.push_back(true);
	let (Code, _) = beside(&mut W, 4242);
	assert_eq!(Code, 0);
	assert_eq!(count(&W, "taskbar.show"), 0);

}

#[test]
fn duplicate_guard_leaves_the_running_shell_alone_and_arms_no_hotkey() {

	let mut W = world();
	W.session.guard_claimed = false;
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report, RunReport { outcome: Some(Outcome::AnotherGuard), exit_code: 0 });
	assert_eq!(count(&W, "procs.spawn_host"), 0);
	assert_eq!(count(&W, "hotkey.arm"), 0);
	assert_eq!(count(&W, "registry.delete_shell_value"), 0);
	assert_eq!(count(&W, "procs.start_explorer"), 0);
	assert!(W.registry.shell.is_some());

	let mut W = world();
	W.session.guard_claimed = false;
	W.procs.explorer_up.extend([false, true]);
	let (Report, _) = go(&mut W, true);
	assert_eq!(Report, RunReport { outcome: Some(Outcome::FellBack(Reason::Panic)), exit_code: 0 });
	assert!(W.registry.shell.is_none());

}

#[test]
fn host_exiting_with_another_host_code_leaves_switch_and_crash_log_clean() {

	let mut W = world();
	W.procs.waits.push_back((100, Wait::HostExited { pid: 101, code: crate::machine::EXIT_ANOTHER_HOST }));
	let (Report, _) = go(&mut W, false);
	assert_eq!(Report, RunReport { outcome: Some(Outcome::AnotherHost), exit_code: 0 });
	assert_eq!(count(&W, "procs.spawn_host"), 1);
	assert_eq!(count(&W, "registry.delete_shell_value"), 0);
	assert_eq!(count(&W, "procs.start_explorer"), 0);
	assert_eq!(count(&W, "workarea.restore"), 0);
	assert_eq!(count(&W, "taskbar.show"), 0);
	assert!(W.registry.shell.is_some());
	assert!(W.store.file.crashes().is_empty());
	assert_eq!(W.store.file.fallback_reason(), None);

}

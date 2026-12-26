use crate::beside::{EXIT_NOT_ARMED, EXIT_NOT_CONFIRMED, run_beside, run_beside_linked};
use crate::fakes::{FakeLink, World};
use crate::statefile::WorkAreaRec;
use crate::sys::{HostLink, PidWait};
use crate::tbctl::Controller;
use crate::tbfakes::*;
use crate::tbmodel::{HideRecord, PRIMARY, SECONDARY, Target};

fn world_with(Desktop: &Desktop) -> World {

	let mut W = World::new(1_000_000);
	W.taskbar.desktop = Some(Desktop.clone());
	W.procs.start_times.push((4242u32, 133_700_000_000_000_000u64));
	W

}

fn count(W: &World, Prefix: &str) -> usize {
	W.calls().iter().filter(|C| C.starts_with(Prefix)).count()
}

fn exact(W: &World, Call: &str) -> usize {
	W.calls().iter().filter(|C| *C == Call).count()
}

fn target(H: isize, Class: &str) -> Target {
	Target { handle: H, class: Class.into(), pid: EXPLORER_PID, start: EXPLORER_START }
}

fn record(HostPid: u32, HostStart: u64, Handles: &[(isize, &str)]) -> HideRecord {
	HideRecord { host_pid: HostPid, host_start: HostStart, at_ms: 1, windows: Handles.iter().map(|(H, C)| target(*H, C)).collect() }
}

fn hide_both(D: &Desktop, W: &mut World, HostPid: u32, HostStart: u64) {

	for X in D.borrow_mut().iter_mut() {
		X.visible = false;
	}
	W.store.file.set_hidden_taskbar(&record(HostPid, HostStart, &[(0x1001, PRIMARY), (0x1002, SECONDARY)]));
	W.store.file.set_pending_restore(true);

}

fn run(W: &mut World, Link: Option<&mut FakeLink>) -> (i32, Vec<String>) {

	let mut Lines = Vec::new();
	let Code = {
		let mut Log = |s: &str| Lines.push(s.to_string());
		let mut Sys = W.sys();
		match Link {
			Some(L) => run_beside_linked(&mut Sys, Some(L as &mut dyn HostLink), 4242u32, &mut Log),
			None => run_beside(&mut Sys, 4242u32, &mut Log),
		}
	};
	(Code, Lines)

}

#[test]
fn the_host_crashes_with_the_taskbar_hidden_the_guard_shows_exactly_the_recorded_windows() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	hide_both(&D, &mut W, 4242u32, 133_700_000_000_000_000u64);
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (500, PidWait::Gone)]);
	let (Code, _) = run(&mut W, None);
	assert_eq!(Code, 0);
	assert_eq!(visible_handles(&D), vec![0x1001, 0x1002]);
	assert_eq!(count(&W, "taskbar.show_recorded"), 1);
	assert_eq!(exact(&W, "taskbar.show"), 0, "a record is there, so no sweep");
	assert!(!W.store.file.pending_restore() && !W.store.file.has_hidden_taskbar_key(), "flag and record are cleared");
	assert_eq!(count(&W, "registry."), 0);
	assert_eq!(count(&W, "procs.start_explorer"), 0);

}

#[test]
fn the_host_is_killed_in_task_manager_and_the_work_areas_come_back_before_the_record_is_cleared() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	hide_both(&D, &mut W, 4242u32, 133_700_000_000_000_000u64);
	W.store.file.set_original_work_areas(&[WorkAreaRec { monitor: "A".into(), rect: [0, 0, 2560, 1392] }]);
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (500, PidWait::Gone)]);
	run(&mut W, None);
	assert_eq!(visible_handles(&D).len(), 2);
	assert_eq!(W.workarea.restored.len(), 1);
	assert!(W.pos("taskbar.show_recorded").unwrap() < W.pos("workarea.restore").unwrap());

}

#[test]
fn a_record_that_names_windows_of_another_owner_leaves_them_alone_and_the_guard_still_finishes() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	{
		let mut Dd = D.borrow_mut();
		Dd[0].pid = 31337;
		Dd[0].start = 77;
		Dd[0].visible = false;
	}
	W.store.file.set_hidden_taskbar(&record(4242u32, 133_700_000_000_000_000u64, &[(0x1001, PRIMARY)]));
	W.store.file.set_pending_restore(true);
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Gone)]);
	let (Code, _) = run(&mut W, None);
	assert_eq!(Code, 0);
	assert!(!D.borrow()[0].visible, "foreign window untouched");
	assert!(!W.store.file.has_hidden_taskbar_key());

}

#[test]
fn a_garbled_record_falls_back_to_showing_every_hidden_taskbar_of_explorer() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	for X in D.borrow_mut().iter_mut() {
		X.visible = false;
	}
	let Dir = std::env::temp_dir().join(format!("fw-tbbeside-{}", std::process::id()));
	std::fs::create_dir_all(&Dir).unwrap();
	let P = crate::statefile::path_in(&Dir);
	std::fs::write(&P, r#"{"version":1,"hidden_taskbar":{"host_pid":"x"},"pending_restore":true}"#).unwrap();
	W.store.file = crate::statefile::ShellStateFile::load(&P);
	let _ = std::fs::remove_dir_all(&Dir);
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Gone)]);
	let (Code, _) = run(&mut W, None);
	assert_eq!(Code, 0);
	assert_eq!(exact(&W, "taskbar.show"), 1, "the sweep ran once");
	assert_eq!(exact(&W, "taskbar.show_recorded"), 0);
	assert_eq!(visible_handles(&D).len(), 2);

}

#[test]
fn a_record_that_is_only_partly_readable_is_swept_whole_so_no_recorded_window_is_orphaned() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	for X in D.borrow_mut().iter_mut() {
		X.visible = false;
	}
	let Dir = std::env::temp_dir().join(format!("fw-tbbeside-partly-{}", std::process::id()));
	std::fs::create_dir_all(&Dir).unwrap();
	let P = crate::statefile::path_in(&Dir);
	std::fs::write(&P, r#"{"version":1,"hidden_taskbar":{"host_pid":4242,"windows":[{"hwnd":"x"},{"hwnd":4098,"class":"Shell_SecondaryTrayWnd","pid":8800,"start":133699000000000001}]},"pending_restore":true}"#).unwrap();
	W.store.file = crate::statefile::ShellStateFile::load(&P);
	let _ = std::fs::remove_dir_all(&Dir);
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Gone)]);
	let (Code, _) = run(&mut W, None);
	assert_eq!(Code, 0);
	assert_eq!(exact(&W, "taskbar.show"), 1, "the sweep ran, not the partial record");
	assert_eq!(exact(&W, "taskbar.show_recorded"), 0);
	assert_eq!(visible_handles(&D).len(), 2, "both windows are back, including the one the record could not name");

}

#[test]
fn a_stale_record_of_an_earlier_host_is_undone_before_the_guard_says_it_is_armed() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	hide_both(&D, &mut W, 777, 5);
	let mut Link = FakeLink::new(W.rec.clone());
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Gone)]);
	let (Code, _) = run(&mut W, Some(&mut Link));
	assert_eq!(Code, 0);
	let Shown = W.pos("taskbar.show_recorded").unwrap();
	let Armed = W.pos("link.confirm_ready").unwrap();
	assert!(Shown < Armed, "the host is told only after the old mess is cleaned: {:?}", W.calls());
	assert_eq!(visible_handles(&D).len(), 2);

}

#[test]
fn a_reused_process_id_makes_the_record_stale_too() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	hide_both(&D, &mut W, 4242u32, 133_700_000_000_000_000u64 - 99);
	let mut Link = FakeLink::new(W.rec.clone());
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Gone)]);
	run(&mut W, Some(&mut Link));
	assert!(W.pos("taskbar.show_recorded").unwrap() < W.pos("link.confirm_ready").unwrap());

}

#[test]
fn a_record_of_this_very_host_is_not_stale_and_is_left_for_the_end() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	hide_both(&D, &mut W, 4242u32, 133_700_000_000_000_000u64);
	let mut Link = FakeLink::new(W.rec.clone());
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Extra)]);
	run(&mut W, Some(&mut Link));
	assert_eq!(count(&W, "taskbar."), 0);

}

#[test]
fn the_guard_arms_then_confirms_then_waits_and_exits_quietly_when_told() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	let mut Link = FakeLink::new(W.rec.clone());
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Extra)]);
	let (Code, Lines) = run(&mut W, Some(&mut Link));
	assert_eq!(Code, 0);
	assert!(W.pos("link.arm").unwrap() < W.pos("link.confirm_ready").unwrap());
	assert_eq!(count(&W, "taskbar."), 0, "told: nothing is shown, nothing is looked at");
	assert!(Lines.iter().any(|l| l.contains("armed")));

}

#[test]
fn told_means_done_even_if_a_record_has_already_been_written_for_the_next_guard() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	hide_both(&D, &mut W, 4242u32, 133_700_000_000_000_000u64);
	let mut Link = FakeLink::new(W.rec.clone());
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Extra)]);
	let (Code, _) = run(&mut W, Some(&mut Link));
	assert_eq!(Code, 0);
	assert_eq!(visible_handles(&D), Vec::<isize>::new(), "the new guard's hiding is not undone by the old guard");
	assert!(W.store.file.hidden_taskbar().is_some());

}

#[test]
fn events_that_cannot_be_opened_mean_no_confirmation_and_an_exit() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	let mut Link = FakeLink::new(W.rec.clone());
	Link.arm_ok = false;
	let (Code, _) = run(&mut W, Some(&mut Link));
	assert_eq!(Code, EXIT_NOT_ARMED);
	assert_eq!(count(&W, "link.confirm_ready"), 0);

}

#[test]
fn a_confirmation_that_cannot_be_sent_ends_the_guard_without_pretending() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	let mut Link = FakeLink::new(W.rec.clone());
	Link.confirm_ok = false;
	W.procs.pid_waits.extend([(0, PidWait::Timeout)]);
	let (Code, _) = run(&mut W, Some(&mut Link));
	assert_eq!(Code, EXIT_NOT_CONFIRMED);

}

#[test]
fn a_host_that_is_already_dead_when_the_guard_starts_is_not_confirmed_and_the_taskbar_is_shown() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	hide_both(&D, &mut W, 4242u32, 133_700_000_000_000_000u64);
	let mut Link = FakeLink::new(W.rec.clone());
	let (Code, _) = run(&mut W, Some(&mut Link));
	assert_eq!(Code, 0);
	assert_eq!(count(&W, "link.confirm_ready"), 0, "nobody is there to confirm to");
	assert_eq!(visible_handles(&D).len(), 2);

}

#[test]
fn the_session_ending_leaves_everything_as_it_is() {

	let D = two_monitor_desktop();
	let mut W = world_with(&D);
	hide_both(&D, &mut W, 4242u32, 133_700_000_000_000_000u64);
	let mut Link = FakeLink::new(W.rec.clone());
	W.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Gone)]);
	W.session.ending.push_back(true);
	let (Code, _) = run(&mut W, Some(&mut Link));
	assert_eq!(Code, 0);
	assert_eq!(count(&W, "taskbar."), 0);

}

#[test]
fn host_and_guard_together_a_crash_of_the_host_after_hiding_brings_the_taskbar_back() {

	let D = two_monitor_desktop();
	let mut Hw = FakeWorld::new(D.clone());
	let mut C = Controller::new(4242u32, 133_700_000_000_000_000u64);
	C.set_wanted(&mut Hw, true);
	assert_eq!(visible_handles(&D), Vec::<isize>::new());
	let mut Gw = world_with(&D);
	Gw.store.file = Hw.state.clone();
	Gw.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Gone)]);
	let (Code, _) = run(&mut Gw, None);
	assert_eq!(Code, 0);
	assert_eq!(visible_handles(&D), vec![0x1001, 0x1002]);
	assert!(!Gw.store.file.has_hidden_taskbar_key());

}

#[test]
fn host_and_guard_together_a_clean_exit_leaves_nothing_for_the_guard_to_do() {

	let D = two_monitor_desktop();
	let mut Hw = FakeWorld::new(D.clone());
	let mut C = Controller::new(4242u32, 133_700_000_000_000_000u64);
	C.set_wanted(&mut Hw, true);
	C.quit(&mut Hw);
	assert!(Hw.guard_done);
	assert_eq!(visible_handles(&D).len(), 2);
	let mut Gw = world_with(&D);
	Gw.store.file = Hw.state.clone();
	let mut Link = FakeLink::new(Gw.rec.clone());
	Gw.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Extra)]);
	let (Code, _) = run(&mut Gw, Some(&mut Link));
	assert_eq!(Code, 0);
	assert_eq!(count(&Gw, "taskbar."), 0);

}

#[test]
fn host_and_guard_together_a_crash_of_the_host_with_the_edge_taken_gives_the_users_work_areas_back() {

	use crate::tbmodel::MonitorGeom;
	let D = two_monitor_desktop();
	let mut Hw = FakeWorld::new(D.clone());
	Hw.monitors = vec![
		MonitorGeom { id: "A".into(), rect: [0, 0, 2560, 1440], work: [0, 0, 2560, 1314], primary: true },
		MonitorGeom { id: "B".into(), rect: [-1440, -200, 0, 2359], work: [-1440, -200, 0, 2311], primary: false },
	];
	Hw.dock_band = Some(78);
	Hw.dock_wants_band = Some(78);
	let mut C = Controller::new(4242u32, 133_700_000_000_000_000u64).with_band(Some(78));
	C.set_wanted(&mut Hw, true);
	assert_eq!(Hw.monitors[0].work, [0, 0, 2560, 1362], "the edge is the dock's");
	let mut Gw = world_with(&D);
	Gw.store.file = Hw.state.clone();
	Gw.procs.pid_waits.extend([(0, PidWait::Timeout), (0, PidWait::Gone)]);
	let (Code, _) = run(&mut Gw, None);
	assert_eq!(Code, 0);
	assert_eq!(visible_handles(&D), vec![0x1001, 0x1002]);
	assert_eq!(Gw.workarea.restored.len(), 1);
	assert_eq!(
		Gw.workarea.restored[0],
		vec![WorkAreaRec { monitor: "A".into(), rect: [0, 0, 2560, 1392] }, WorkAreaRec { monitor: "B".into(), rect: [-1440, -200, 0, 2311] }]
	);
	assert!(Gw.pos("taskbar.show_recorded").unwrap() < Gw.pos("workarea.restore").unwrap());
	assert!(!Gw.store.file.pending_restore() && !Gw.store.file.has_hidden_taskbar_key());

}

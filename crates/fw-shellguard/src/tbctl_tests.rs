use crate::tbctl::{Controller, FIGHT_MOST, RESPAWN_BACKOFF_MS, RESTORE_RETRY_BASE_MS, RESTORE_RETRY_LIMIT, Status};
use crate::tbfakes::*;
use crate::tbmodel::{GuardStatus, HideRecord, PRIMARY, Refusal, SECONDARY, Target};

fn ctl() -> Controller {
	Controller::new(4242u32, 133_700_000_000_000_000u64)
}

fn world() -> FakeWorld {
	FakeWorld::new(two_monitor_desktop())
}

fn on(C: &mut Controller, W: &mut FakeWorld) {
	C.set_wanted(W, true);
}

fn target(H: isize, Class: &str) -> Target {
	Target { handle: H, class: Class.into(), pid: EXPLORER_PID, start: EXPLORER_START }
}

#[test]
fn switching_on_starts_the_guard_waits_for_it_records_and_only_then_hides() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	assert_eq!(visible_handles(&W.desktop), Vec::<isize>::new(), "both taskbar windows are hidden");
	assert_eq!(C.status(), Status::Hidden(2));
	let Order = ["guard.start", "guard.ready", "save", "hide:1001"];
	let At: Vec<usize> = Order.iter().map(|P| W.pos(P).unwrap_or_else(|| panic!("{P} missing in {:?}", W.calls))).collect();
	assert!(At.windows(2).all(|P| P[0] < P[1]), "{:?}", W.calls);
	let Rec = W.state.hidden_taskbar().unwrap();
	assert_eq!((Rec.host_pid, Rec.host_start), (4242u32, 133_700_000_000_000_000u64));
	assert_eq!(Rec.windows, vec![target(0x1001, PRIMARY), target(0x1002, SECONDARY)]);
	assert!(W.state.pending_restore());

}

#[test]
fn the_record_is_on_disk_before_each_hide_not_after_the_last() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	let Save = W.pos("save").unwrap();
	assert!(Save < W.pos("hide:1001").unwrap() && Save < W.pos("hide:1002").unwrap());

}

#[test]
fn nothing_is_hidden_when_the_guard_is_missing() {

	let (mut C, mut W) = (ctl(), world());
	W.guard_exists = false;
	on(&mut C, &mut W);
	assert_eq!(W.count("hide:"), 0);
	assert_eq!(W.count("save"), 0, "no record either: nothing changed");
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardMissing));
	assert_eq!(visible_handles(&W.desktop).len(), 2);

}

#[test]
fn nothing_is_hidden_when_the_guard_does_not_start() {

	let (mut C, mut W) = (ctl(), world());
	W.guard_start_ok = false;
	on(&mut C, &mut W);
	assert_eq!((W.count("hide:"), W.count("save")), (0, 0));
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardNotConfirmed));

}

#[test]
fn nothing_is_hidden_when_the_guard_does_not_confirm_and_it_is_ended() {

	let (mut C, mut W) = (ctl(), world());
	W.guard_ready_ok = false;
	on(&mut C, &mut W);
	assert_eq!((W.count("hide:"), W.count("save")), (0, 0));
	assert!(W.guard_killed && !W.guard_running, "a guard that never confirmed is not left running");
	assert_eq!(C.guard_status(), GuardStatus::Absent);

}

#[test]
fn nothing_is_hidden_when_the_state_file_cannot_be_written() {

	let (mut C, mut W) = (ctl(), world());
	W.save_fails = true;
	on(&mut C, &mut W);
	assert_eq!(W.count("hide:"), 0, "no record, no hiding");
	assert_eq!(C.status(), Status::Waiting(Refusal::RecordNotSaved));
	assert_eq!(visible_handles(&W.desktop).len(), 2);

}

#[test]
fn nothing_is_hidden_when_explorer_is_not_the_shell_and_no_guard_is_started() {

	let (mut C, mut W) = (ctl(), world());
	W.explorer_shell = false;
	on(&mut C, &mut W);
	assert_eq!((W.count("hide:"), W.count("guard.start")), (0, 0));
	assert_eq!(C.status(), Status::Waiting(Refusal::NoExplorerShell));

}

#[test]
fn nothing_is_hidden_when_explorer_has_no_visible_taskbar_yet_and_a_later_tick_does_it() {

	let (mut C, mut W) = (ctl(), world());
	let Saved: Vec<_> = W.desktop.borrow_mut().drain(..).collect();
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Waiting(Refusal::NothingToHide));
	*W.desktop.borrow_mut() = Saved;
	C.tick(&mut W);
	assert_eq!(C.status(), Status::Hidden(2));

}

#[test]
fn a_taskbar_hidden_only_after_the_wait_gave_up_is_taken_on_at_the_next_look() {

	let (mut C, mut W) = (ctl(), world());
	W.hide_after_wait = vec![0x1001];
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Hidden(1), "only the secondary was confirmed");
	C.tick(&mut W);
	assert_eq!(C.status(), Status::Hidden(2), "the primary, hidden by now, is ours too");
	assert!(W.lines.iter().any(|l| l.contains("taken on as ours")), "{:?}", W.lines);
	C.set_wanted(&mut W, false);
	assert_eq!(visible_handles(&W.desktop), vec![0x1001, 0x1002]);

}

#[test]
fn a_taskbar_that_was_already_hidden_by_something_else_is_not_ours_to_show() {

	let (mut C, mut W) = (ctl(), world());
	W.desktop.borrow_mut()[1].visible = false;
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Hidden(1));
	C.set_wanted(&mut W, false);
	assert_eq!(visible_handles(&W.desktop), vec![0x1001], "the primary came back; the other one stays as it was");
	assert_eq!(W.count("show:1002"), 0);

}

#[test]
fn a_window_that_cannot_be_hidden_is_not_counted() {

	let (mut C, mut W) = (ctl(), world());
	W.hide_fails = vec![0x1002];
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Hidden(1));

}

#[test]
fn the_setting_going_off_shows_the_taskbar_clears_the_record_and_then_tells_the_guard() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	C.set_wanted(&mut W, false);
	assert_eq!(visible_handles(&W.desktop).len(), 2);
	assert!(W.state.hidden_taskbar().is_none() && !W.state.has_hidden_taskbar_key() && !W.state.pending_restore());
	assert!(W.guard_done && !W.guard_killed);
	assert!(W.pos("show:1001").unwrap() < W.pos("guard.done").unwrap(), "the guard is told after the windows are back");
	assert_eq!(C.status(), Status::Off);

}

#[test]
fn quitting_the_host_does_the_same() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	C.quit(&mut W);
	assert_eq!(visible_handles(&W.desktop).len(), 2);
	assert!(W.guard_done);
	assert!(!W.state.has_hidden_taskbar_key());

}

#[test]
fn a_window_that_cannot_be_shown_keeps_the_record_and_leaves_the_guard_to_finish() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.show_fails = vec![0x1002];
	C.quit(&mut W);
	assert!(W.state.hidden_taskbar().is_some(), "so that the guard (or the next start) tries again");
	assert!(!W.guard_done && W.guard_running, "the guard is not told it can go");

}

#[test]
fn switching_off_when_nothing_was_ever_hidden_touches_nothing() {

	let (mut C, mut W) = (ctl(), world());
	C.set_wanted(&mut W, false);
	C.quit(&mut W);
	assert_eq!(W.calls.len(), 0, "{:?}", W.calls);

}

#[test]
fn the_guard_ending_while_hidden_brings_the_taskbar_back_at_the_next_tick_and_hiding_stops() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.guard_running = false;
	C.tick(&mut W);
	assert_eq!(visible_handles(&W.desktop).len(), 2, "shown again at once");
	W.guard_start_ok = false;
	W.now += RESPAWN_BACKOFF_MS[0] + 1;
	C.tick(&mut W);
	assert_eq!(visible_handles(&W.desktop).len(), 2);
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardNotConfirmed));

}

#[test]
fn a_lost_guard_is_replaced_after_a_pause_and_hiding_resumes() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.guard_running = false;
	C.tick(&mut W);
	assert_eq!(W.guard_starts, 1);
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!(W.guard_starts, 1, "not started again within the pause");
	assert_eq!(visible_handles(&W.desktop).len(), 2);
	W.now += RESPAWN_BACKOFF_MS[0];
	C.tick(&mut W);
	assert_eq!(W.guard_starts, 2);
	assert_eq!(C.status(), Status::Hidden(2));

}

#[test]
fn a_guard_that_keeps_dying_waits_longer_each_time() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	for (Round, Pause) in RESPAWN_BACKOFF_MS.iter().enumerate() {
		W.guard_running = false;
		C.tick(&mut W);
		let Starts = W.guard_starts;
		W.now += Pause - 1;
		C.tick(&mut W);
		assert_eq!(W.guard_starts, Starts, "round {Round}: still pausing");
		W.now += 1;
		C.tick(&mut W);
		assert_eq!(W.guard_starts, Starts + 1, "round {Round}: tried again");
	}

}

#[test]
fn the_controllers_startup_undoes_a_record_left_by_a_crashed_host_whatever_the_setting_is() {

	let (mut C, mut W) = (ctl(), world());
	let Old = HideRecord { host_pid: 777, host_start: 5, at_ms: 1, windows: vec![target(0x1001, PRIMARY), target(0x1002, SECONDARY)] };
	for H in [0x1001, 0x1002] {
		W.desktop.borrow_mut().iter_mut().find(|X| X.handle == H).unwrap().visible = false;
	}
	W.state.set_hidden_taskbar(&Old);
	W.state.set_pending_restore(true);
	C.startup(&mut W);
	assert_eq!(visible_handles(&W.desktop).len(), 2);
	assert!(!W.state.has_hidden_taskbar_key() && !W.state.pending_restore());
	assert_eq!(W.count("guard.start"), 0, "no guard for this: the setting is off");

}

#[test]
fn a_record_of_a_reused_process_id_is_also_stale() {

	let (mut C, mut W) = (ctl(), world());
	let Old = HideRecord { host_pid: 4242u32, host_start: 133_700_000_000_000_000u64 - 1, at_ms: 1, windows: vec![target(0x1001, PRIMARY)] };
	W.desktop.borrow_mut()[0].visible = false;
	W.state.set_hidden_taskbar(&Old);
	C.startup(&mut W);
	assert_eq!(visible_handles(&W.desktop), vec![0x1001, 0x1002]);

}

#[test]
fn after_a_reboot_the_old_handles_are_gone_and_nothing_foreign_is_touched() {

	let (mut C, mut W) = (ctl(), world());
	let Old = HideRecord {
		host_pid: 777,
		host_start: 5,
		at_ms: 1,
		windows: vec![Target { handle: 0x1001, class: PRIMARY.into(), pid: 1111, start: 42 }, Target { handle: 0x9999, class: SECONDARY.into(), pid: 1111, start: 42 }],
	};
	W.desktop.borrow_mut()[0].visible = false;
	W.state.set_hidden_taskbar(&Old);
	C.startup(&mut W);
	assert_eq!(W.count("show:"), 0, "{:?}", W.calls);
	assert_eq!(visible_handles(&W.desktop), vec![0x1002]);
	assert!(!W.state.has_hidden_taskbar_key(), "the stale record is gone");

}

#[test]
fn an_unreadable_record_shows_every_hidden_explorer_taskbar() {

	let (mut C, mut W) = (ctl(), world());
	for X in W.desktop.borrow_mut().iter_mut() {
		X.visible = false;
	}
	let D = std::env::temp_dir().join(format!("fw-tbctl-{}", std::process::id()));
	std::fs::create_dir_all(&D).unwrap();
	let P = crate::statefile::path_in(&D);
	std::fs::write(&P, r#"{"version":1,"hidden_taskbar":"???","pending_restore":true}"#).unwrap();
	W.state = crate::statefile::ShellStateFile::load(&P);
	let _ = std::fs::remove_dir_all(&D);
	C.startup(&mut W);
	assert_eq!(visible_handles(&W.desktop).len(), 2);
	assert!(!W.state.has_hidden_taskbar_key());

}

#[test]
fn explorer_restarting_forgets_the_old_handles_and_hides_the_new_taskbar_when_still_wanted() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	let Newbie = |H, Class: &str, R| {
		let mut X = window(H, Class, R);
		X.pid = 9100;
		X.start = EXPLORER_START + 77;
		X
	};
	*W.desktop.borrow_mut() = vec![Newbie(0x2001, PRIMARY, [0, 1392, 2560, 1440]), Newbie(0x2002, SECONDARY, [-1440, 2311, 0, 2359])];
	C.explorer_restarted(&mut W);
	assert_eq!(visible_handles(&W.desktop), Vec::<isize>::new());
	assert_eq!(C.status(), Status::Hidden(2));
	assert_eq!(W.count("show:"), 0);
	let Rec = W.state.hidden_taskbar().unwrap();
	assert!(Rec.windows.iter().any(|t| t.handle == 0x2001 && t.pid == 9100));

}

#[test]
fn explorer_restarting_with_the_setting_off_does_nothing() {

	let (mut C, mut W) = (ctl(), world());
	C.explorer_restarted(&mut W);
	assert_eq!(W.calls.len(), 0);

}

#[test]
fn a_new_monitor_gets_its_secondary_taskbar_recorded_and_then_hidden() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.calls.clear();
	W.desktop.borrow_mut().push(window(0x1003, SECONDARY, [1920, 1040, 3840, 1080]));
	C.displays_changed(&mut W);
	assert!(W.pos("save").unwrap() < W.pos("hide:1003").unwrap(), "record first: {:?}", W.calls);
	assert_eq!(C.status(), Status::Hidden(3));
	assert_eq!(W.state.hidden_taskbar().unwrap().windows.len(), 3);

}

#[test]
fn a_monitor_that_went_away_leaves_a_harmless_entry_that_is_skipped_at_restore() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.desktop.borrow_mut().retain(|X| X.handle != 0x1002);
	C.quit(&mut W);
	assert_eq!(W.count("show:1002"), 0);
	assert!(W.guard_done, "a window that no longer exists is not a failure");

}

#[test]
fn explorer_showing_the_taskbar_again_is_hidden_again_at_the_next_tick() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.desktop.borrow_mut()[0].visible = true;
	C.tick(&mut W);
	assert_eq!(visible_handles(&W.desktop), Vec::<isize>::new());

}

fn exhaust_fight(C: &mut Controller, W: &mut FakeWorld) {

	on(C, W);
	for I in 0..FIGHT_MOST {
		W.desktop.borrow_mut()[0].visible = true;
		W.now += 600;
		C.tick(W);
		assert_eq!(visible_handles(&W.desktop), Vec::<isize>::new(), "re-hide {}", I);
	}
	W.desktop.borrow_mut()[0].visible = true;
	W.now += 600;
	let Hides = W.count("hide:1001");
	C.tick(W);
	assert_eq!(W.count("hide:1001"), Hides, "no further hide is asked for the window that keeps coming back");
	assert_eq!(visible_handles(&W.desktop), vec![0x1001], "a window that keeps coming back wins after the budget");
	let Rec = W.state.hidden_taskbar().unwrap();
	assert_eq!(Rec.windows, vec![target(0x1002, SECONDARY)], "the given-up window is out of the record");
	assert!(W.lines.iter().any(|l| l.contains("keeps coming back")));

}

#[test]
fn a_window_that_keeps_coming_back_faster_than_the_tick_is_left_visible_after_the_budget() {

	let (mut C, mut W) = (ctl(), world());
	exhaust_fight(&mut C, &mut W);
	for _ in 0..3 {
		W.now += 600;
		C.tick(&mut W);
	}
	assert_eq!(visible_handles(&W.desktop), vec![0x1001]);
	assert_eq!(W.count("hide:1001"), 1 + FIGHT_MOST as usize, "the first hide and twelve re-hides, not one more");

}

#[test]
fn the_fight_budget_trips_at_the_real_one_second_tick_rate_and_with_wait_hidden_stalls() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	for I in 0..FIGHT_MOST {
		W.desktop.borrow_mut()[0].visible = true;
		W.now += 1_000;
		C.tick(&mut W);
		assert_eq!(visible_handles(&W.desktop), Vec::<isize>::new(), "1s tick re-hide {I}");
	}
	W.desktop.borrow_mut()[0].visible = true;
	W.now += 1_000;
	let Hides = W.count("hide:1001");
	C.tick(&mut W);
	assert_eq!(W.count("hide:1001"), Hides, "budget exhausted at 1 s tick cadence");
	assert_eq!(visible_handles(&W.desktop), vec![0x1001]);
	assert!(W.lines.iter().any(|l| l.contains("keeps coming back")));

	let (mut C, mut W) = (ctl(), world());
	W.hide_lost = vec![0x1001, 0x1002];
	on(&mut C, &mut W);
	for _ in 0..FIGHT_MOST {
		W.now += 1_500;
		C.tick(&mut W);
	}
	let HidesBefore = W.count("hide:");
	W.now += 1_500;
	C.tick(&mut W);
	assert_eq!(W.count("hide:"), HidesBefore, "stops hiding windows that stay visible across wait_hidden");
	assert_eq!(visible_handles(&W.desktop), vec![0x1001, 0x1002]);
	assert!(W.state.hidden_taskbar().is_none(), "no given-up windows remain in the record");
	for _ in 0..3 {
		W.now += 1_000;
		C.tick(&mut W);
	}
	assert_eq!(W.count("hide:"), HidesBefore);

	let (mut C, mut W) = (ctl(), world());
	W.now = 25_000;
	on(&mut C, &mut W);
	for _ in 0..FIGHT_MOST {
		W.desktop.borrow_mut()[0].visible = true;
		W.now += 1_000;
		C.tick(&mut W);
	}
	W.desktop.borrow_mut()[0].visible = true;
	W.now += 1_000;
	let Hides = W.count("hide:1001");
	C.tick(&mut W);
	assert_eq!(W.count("hide:1001"), Hides, "first re-hide anchored window at now, not 0");
	assert_eq!(visible_handles(&W.desktop), vec![0x1001]);

}

#[test]
fn a_screen_change_gives_the_fight_a_fresh_start() {

	let (mut C, mut W) = (ctl(), world());
	exhaust_fight(&mut C, &mut W);
	C.screens_changed(&mut W);
	W.desktop.borrow_mut()[0].visible = true;
	W.now += 600;
	C.tick(&mut W);
	assert_eq!(visible_handles(&W.desktop), Vec::<isize>::new(), "the ordinary re-show around a display change is hidden again");

}

#[test]
fn a_taskbar_made_again_after_the_fight_is_hidden_again() {

	let (mut C, mut W) = (ctl(), world());
	exhaust_fight(&mut C, &mut W);
	{
		let mut D = W.desktop.borrow_mut();
		D[0].handle = 0x2001;
		D[0].visible = true;
	}
	C.explorer_restarted(&mut W);
	C.tick(&mut W);
	assert_eq!(visible_handles(&W.desktop), Vec::<isize>::new(), "the new taskbar is hidden like any other");
	let Rec = W.state.hidden_taskbar().unwrap();
	assert!(Rec.windows.iter().any(|t| t.handle == 0x2001));

}

#[test]
fn a_pid_reused_by_another_program_window_is_not_hidden_or_shown() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	{
		let mut D = W.desktop.borrow_mut();
		D[0].pid = 31337;
		D[0].start = 99;
		D[0].explorer = false;
		D[0].visible = true;
	}
	C.quit(&mut W);
	assert_eq!(W.count("show:1001"), 0, "{:?}", W.calls);
	assert_eq!(visible_handles(&W.desktop), vec![0x1001, 0x1002]);

}

#[test]
fn the_guard_is_not_started_for_a_session_without_a_taskbar_even_when_asked_twice() {

	let (mut C, mut W) = (ctl(), world());
	W.explorer_shell = false;
	on(&mut C, &mut W);
	on(&mut C, &mut W);
	assert_eq!(W.guard_starts, 0);

}

#[test]
fn a_listing_that_fails_hides_nothing_and_changes_no_state() {

	let (mut C, mut W) = (ctl(), world());
	W.list_fails = true;
	on(&mut C, &mut W);
	assert_eq!((W.count("hide:"), W.count("save")), (0, 0));

}

#[test]
fn hiding_twice_is_idempotent() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	let Hides = W.count("hide:");
	on(&mut C, &mut W);
	C.tick(&mut W);
	assert_eq!(W.count("hide:"), Hides, "windows that are hidden are not hidden again");
	assert_eq!(W.guard_starts, 1);

}

#[test]
fn a_show_that_is_accepted_but_never_happens_is_not_a_restore_the_record_and_the_guard_stay() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.show_lost = vec![0x1001, 0x1002];
	C.quit(&mut W);
	assert_eq!(visible_handles(&W.desktop), Vec::<isize>::new(), "still hidden");
	assert!(W.state.hidden_taskbar().is_some() && W.state.pending_restore(), "the record is NOT removed on the strength of an Ok");
	assert!(!W.guard_done && W.guard_running, "the guard is not told it can go");
	assert!(C.restore_pending());

}

#[test]
fn a_show_that_takes_effect_while_it_is_waited_for_is_a_restore() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.show_late = vec![0x1001, 0x1002];
	C.set_wanted(&mut W, false);
	assert_eq!(visible_handles(&W.desktop).len(), 2);
	assert!(W.state.hidden_taskbar().is_none() && W.guard_done && !C.restore_pending());
	assert!(W.pos("show:1001").unwrap() < W.pos("wait_visible").unwrap() && W.pos("wait_visible").unwrap() < W.pos("guard.done").unwrap());

}

#[test]
fn the_setting_off_with_a_lost_show_is_retried_on_later_ticks_until_it_works() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.show_lost = vec![0x1001];
	C.set_wanted(&mut W, false);
	assert!(C.restore_pending() && !W.guard_done);
	W.show_lost.clear();
	W.now += RESTORE_RETRY_BASE_MS - 1;
	C.tick(&mut W);
	assert!(C.restore_pending(), "the pause is not over yet");
	W.now += 1;
	C.tick(&mut W);
	assert_eq!(visible_handles(&W.desktop).len(), 2);
	assert!(!C.restore_pending() && W.guard_done, "done, so the guard is told it can go");
	assert!(W.state.hidden_taskbar().is_none() && !W.state.pending_restore());
	assert_eq!(C.status(), Status::Off);

}

#[test]
fn the_retries_wait_longer_each_time_and_stop_after_the_limit_with_the_guard_still_there() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.show_fails = vec![0x1002];
	C.quit(&mut W);
	let mut Tries = 0;
	let mut LastGap = 0;
	let mut Gap = 0u64;
	for _ in 0..200_000 {
		if !C.restore_pending() {
			break;
		}
		let Before = W.count("show:1002");
		W.now += 500;
		Gap += 500;
		C.tick(&mut W);
		if W.count("show:1002") > Before {
			Tries += 1;
			assert!(Gap >= LastGap, "the pause grows: {Gap} after {LastGap}");
			LastGap = Gap;
			Gap = 0;
		}
	}
	assert!(!C.restore_pending(), "gave up");
	assert_eq!(Tries, RESTORE_RETRY_LIMIT, "{:?}", W.calls);
	assert!(W.state.hidden_taskbar().is_some() && !W.guard_done && W.guard_running, "the record and the guard are what is left");

}

#[test]
fn a_lost_guard_with_a_restore_that_fails_is_retried_before_anything_is_hidden_again() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.guard_running = false;
	W.show_lost = vec![0x1001, 0x1002];
	C.tick(&mut W);
	assert!(C.restore_pending(), "the show did not happen");
	assert_eq!(visible_handles(&W.desktop).len(), 0);
	W.show_lost.clear();
	W.now += RESTORE_RETRY_BASE_MS;
	C.tick(&mut W);
	assert_eq!(visible_handles(&W.desktop).len(), 2, "shown by the retry although no guard was confirmed");
	assert!(!C.restore_pending());
	assert_eq!(W.guard_starts, 1, "no new guard yet: its pause is not over");

}

#[test]
fn a_restore_that_is_run_twice_touches_nothing_the_second_time() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	C.set_wanted(&mut W, false);
	let Calls = W.calls.len();
	C.quit(&mut W);
	C.set_wanted(&mut W, false);
	C.tick(&mut W);
	assert_eq!(W.calls.len(), Calls, "{:?}", &W.calls[Calls..]);

}

#[test]
fn the_panic_net_and_the_timer_know_when_a_restore_is_owed() {

	let (mut C, mut W) = (ctl(), world());
	assert!(!C.holds_windows() && !C.restore_pending());
	on(&mut C, &mut W);
	assert!(C.holds_windows());
	W.show_lost = vec![0x1001];
	C.set_wanted(&mut W, false);
	assert!(C.holds_windows() && C.restore_pending(), "still owed after the setting went off");
	W.show_lost.clear();
	W.now += RESTORE_RETRY_BASE_MS;
	C.tick(&mut W);
	assert!(!C.holds_windows() && !C.restore_pending());

}

#[test]
fn a_guard_that_is_missing_keeps_saying_so_through_the_pauses_between_looks() {

	let (mut C, mut W) = (ctl(), world());
	W.guard_exists = false;
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardMissing));
	for Pause in RESPAWN_BACKOFF_MS {
		W.now += Pause / 2;
		C.tick(&mut W);
		assert_eq!(C.status(), Status::Waiting(Refusal::GuardMissing), "inside the {Pause} ms pause");
		W.now += Pause;
		C.tick(&mut W);
		assert_eq!(C.status(), Status::Waiting(Refusal::GuardMissing), "at the look after the {Pause} ms pause");
	}
	assert_eq!(W.count("hide:"), 0);
	W.guard_exists = true;
	W.now += RESPAWN_BACKOFF_MS[2] + 1;
	C.tick(&mut W);
	assert_eq!(C.status(), Status::Hidden(2));

}

#[test]
fn a_guard_that_did_not_confirm_keeps_saying_so_through_the_pause() {

	let (mut C, mut W) = (ctl(), world());
	W.guard_ready_ok = false;
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardNotConfirmed));
	W.now += RESPAWN_BACKOFF_MS[0] / 2;
	C.tick(&mut W);
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardNotConfirmed), "inside the pause");

}

#[test]
fn a_guard_that_ended_says_lost_through_the_pause_and_then_what_the_next_try_finds() {

	let (mut C, mut W) = (ctl(), world());
	on(&mut C, &mut W);
	W.guard_running = false;
	C.tick(&mut W);
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardLost));
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardLost), "still the pause after the loss");
	W.guard_exists = false;
	W.now += RESPAWN_BACKOFF_MS[0];
	C.tick(&mut W);
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardMissing));
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardMissing), "and it stays the reason inside the next pause");

}

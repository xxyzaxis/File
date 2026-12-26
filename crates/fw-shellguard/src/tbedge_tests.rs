use crate::statefile::WorkAreaRec;
use crate::tbctl::{Controller, EDGE_DOCK_WAIT_MS, EDGE_RETRY_MS, Edge, RESTORE_RETRY_BASE_MS, Status};
use crate::tbfakes::*;
use crate::tbmodel::{GuardStatus, MonitorGeom, PRIMARY, Refusal, SECONDARY};
use std::cell::RefCell;
use std::rc::Rc;

const A: [i32; 4] = [0, 0, 2560, 1440];
const B: [i32; 4] = [-1440, -200, 0, 2359];

fn world(DockReserve: bool) -> (Controller, FakeWorld) {

	let Band = DockReserve.then_some(78i32);
	let C = Controller::new(4242u32, 133_700_000_000_000_000u64).with_band(Band);
	let mut W = FakeWorld::new(two_monitor_desktop());
	W.monitors = vec![
		MonitorGeom { id: "A".into(), rect: A, work: [0, 0, 2560, 1392 - Band.unwrap_or(0)], primary: true },
		MonitorGeom { id: "B".into(), rect: B, work: [-1440, -200, 0, 2311], primary: false },
	];
	W.dock_band = Band;
	W.dock_wants_band = Band;
	(C, W)

}

fn on(C: &mut Controller, W: &mut FakeWorld) {
	C.set_wanted(W, true);
}

fn work_a(W: &FakeWorld) -> [i32; 4] {
	W.monitors[0].work
}

fn work_b(W: &FakeWorld) -> [i32; 4] {
	W.monitors[1].work
}

fn in_order(W: &FakeWorld, Steps: &[&str]) {

	let mut From = 0;
	for S in Steps {
		match W.calls[From..].iter().position(|C| C.starts_with(S)) {
			Some(I) => From += I + 1,
			None => panic!("{S} is missing, or comes before the step before it, in {:?}", W.calls),
		}
	}

}

#[test]
fn the_edge_is_taken_in_a_fixed_order_and_the_dock_floats_at_the_bottom_of_the_monitor() {

	let (mut C, mut W) = world(true);
	assert_eq!(work_a(&W), [0, 0, 2560, 1314], "the trial's before-picture: the strip and the band");
	on(&mut C, &mut W);
	in_order(
		&W,
		&[
			"guard.start",
			"guard.ready",
			"save",
			"hide:1001",
			"wait_hidden",
			"save",
			"dock.take:0,1362,2560,1440",
			"dock.ready?",
			"work:0,0,2560,1362",
		],
	);
	assert_eq!(C.status(), Status::Hidden(2));
	assert_eq!(C.edge(), Edge::Ours);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362], "the work area ends where the dock's band begins: no 48 px strip under the dock");
	assert_eq!(work_b(&W), B, "the other monitor: the whole monitor");
	assert_eq!(W.dock_edge, Some([0, 1362, 2560, 1440]), "the dock's band is the bottom strip of the monitor");
	assert_eq!(
		W.state.original_work_areas(),
		vec![WorkAreaRec { monitor: "A".into(), rect: [0, 0, 2560, 1392] }, WorkAreaRec { monitor: "B".into(), rect: [-1440, -200, 0, 2311] }]
	);
	assert!(W.state.pending_restore() && W.state.hidden_taskbar().is_some());

}

#[test]
fn without_dock_reserve_the_whole_monitor_is_given_and_the_islands_still_sit_on_the_edge() {

	let (mut C, mut W) = world(false);
	assert_eq!(work_a(&W), [0, 0, 2560, 1392]);
	on(&mut C, &mut W);
	assert_eq!(work_a(&W), A);
	assert_eq!(work_b(&W), B);
	assert_eq!(W.dock_edge, Some([0, 1440, 2560, 1440]), "an empty strip at the very bottom");
	assert_eq!(W.state.original_work_areas()[0].rect, [0, 0, 2560, 1392]);

}

#[test]
fn the_user_s_work_areas_are_written_down_before_the_first_change_the_dock_letting_go_included() {

	let (mut C, mut W) = world(true);
	on(&mut C, &mut W);
	let Saves: Vec<usize> = W.calls.iter().enumerate().filter(|(_, X)| *X == "save").map(|(I, _)| I).collect();
	assert_eq!(Saves.len(), 2, "{:?}", W.calls);
	assert!(Saves[1] < W.pos("dock.take").unwrap(), "{:?}", W.calls);
	assert!(Saves[1] < W.pos("work:").unwrap());

}

#[test]
fn nothing_is_set_while_the_hide_is_not_confirmed() {

	let (mut C, mut W) = world(true);
	W.hide_lost = vec![0x1001, 0x1002];
	on(&mut C, &mut W);
	assert!(W.pos("hide:1001").is_some() && W.pos("wait_hidden").is_some());
	assert_eq!((W.count("dock."), W.count("work:")), (0, 0), "{:?}", W.calls);
	assert!(W.state.original_work_areas().is_empty(), "the work areas are not even written down");
	assert_eq!((C.edge(), work_a(&W), W.dock_edge), (Edge::Free, [0, 0, 2560, 1314], None), "the dock keeps its band");
	assert!(!matches!(C.status(), Status::Hidden(_)));
	W.hide_lost.clear();
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!(C.status(), Status::Hidden(2));
	assert_eq!(C.edge(), Edge::Ours);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);

}

#[test]
fn a_hide_that_takes_effect_while_it_is_waited_for_is_a_confirmed_hide() {

	let (mut C, mut W) = world(true);
	W.hide_late = vec![0x1001, 0x1002];
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Hidden(2));
	assert!(W.pos("wait_hidden").unwrap() < W.pos("dock.take").unwrap());
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);

}

#[test]
fn only_the_confirmed_windows_count_and_only_their_monitors_are_touched() {

	let (mut C, mut W) = world(true);
	W.hide_lost = vec![0x1002];
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Hidden(1));
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2311], "its taskbar is still there: its strip is its own");

}

#[test]
fn a_hide_that_is_refused_a_missing_guard_and_an_unwritable_record_set_nothing() {
	for What in ["refused", "no guard", "guard silent", "no record", "not the shell"] {
		let (mut C, mut W) = world(true);
		match What {
			"refused" => W.hide_fails = vec![0x1001, 0x1002],
			"no guard" => W.guard_exists = false,
			"guard silent" => W.guard_ready_ok = false,
			"no record" => W.save_fails = true,
			_ => W.explorer_shell = false,
		}
		on(&mut C, &mut W);
		assert_eq!((W.count("dock."), W.count("work:")), (0, 0), "{What}: {:?}", W.calls);
		assert_eq!((C.edge(), work_a(&W)), (Edge::Free, [0, 0, 2560, 1314]), "{What}");
		assert!(W.dock_edge.is_none() && W.state.original_work_areas().is_empty(), "{What}");
	}
}

#[test]
fn originals_that_cannot_be_written_mean_the_dock_is_not_touched_and_the_try_is_made_again_later() {

	let (mut C, mut W) = world(true);
	W.save_fails_after = Some(1);
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Hidden(2), "the taskbar is hidden; only the edge waits");
	assert_eq!((W.count("dock."), W.count("work:"), C.edge()), (0, 0, Edge::Free));
	W.save_fails_after = None;
	W.now += EDGE_RETRY_MS[0] - 1;
	C.tick(&mut W);
	assert_eq!(W.count("dock."), 0);
	W.now += 1;
	C.tick(&mut W);
	assert_eq!(C.edge(), Edge::Ours);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);

}

#[test]
fn a_dock_that_is_slow_to_let_go_is_waited_for_and_no_work_area_is_set_before_it_has() {

	let (mut C, mut W) = world(true);
	W.dock_release_after = 2;
	on(&mut C, &mut W);
	assert!(matches!(C.edge(), Edge::Releasing { .. }) && C.edge_waiting());
	assert_eq!(W.count("work:"), 0);
	assert_eq!(work_a(&W), [0, 0, 2560, 1314], "Explorer still has the dock's band");
	W.now += 100;
	C.tick(&mut W);
	assert_eq!(W.count("work:"), 0, "{:?}", W.calls);
	W.now += 100;
	C.tick(&mut W);
	assert_eq!(C.edge(), Edge::Ours);
	assert!(!C.edge_waiting());
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);
	assert!(W.pos("dock.take").unwrap() < W.pos("work:").unwrap());

}

#[test]
fn a_dock_that_never_lets_go_gets_its_band_back_and_is_asked_again_after_a_pause() {

	let (mut C, mut W) = world(true);
	W.dock_stuck = true;
	on(&mut C, &mut W);
	assert_eq!(W.count("work:"), 0);
	W.now += EDGE_DOCK_WAIT_MS;
	C.tick(&mut W);
	assert_eq!(C.edge(), Edge::Free);
	assert_eq!((W.count("dock.give"), W.count("work:")), (1, 0), "the dock has its band again, nothing was set");
	assert_eq!(work_a(&W), [0, 0, 2560, 1314]);
	assert_eq!(C.status(), Status::Hidden(2), "the taskbar stays hidden; the strip stays too, as before this increment");
	W.dock_stuck = false;
	W.now += EDGE_RETRY_MS[0] - 1;
	C.tick(&mut W);
	assert_eq!(W.count("dock.take"), 1);
	W.now += 1;
	C.tick(&mut W);
	assert_eq!(W.count("dock.take"), 2);
	assert_eq!(C.edge(), Edge::Ours);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);

}

fn settled() -> (Controller, FakeWorld) {

	let (mut C, mut W) = world(true);
	on(&mut C, &mut W);
	assert_eq!(C.edge(), Edge::Ours);
	W.calls.clear();
	(C, W)

}

#[test]
fn switching_off_puts_things_back_in_a_fixed_order_and_the_dock_registers_its_band_again() {

	let (mut C, mut W) = settled();
	C.set_wanted(&mut W, false);
	in_order(
		&W,
		&[
			"show:1001",
			"wait_visible",
			"work:0,0,2560,1392",
			"work:-1440,-200,0,2311",
			"dock.give",
			"save",
			"guard.done",
		],
	);
	assert_eq!(visible_handles(&W.desktop).len(), 2);
	assert_eq!((C.edge(), C.status()), (Edge::Free, Status::Off));
	assert_eq!(work_a(&W), [0, 0, 2560, 1314], "the taskbar's strip and the dock's band, as before");
	assert_eq!(work_b(&W), [-1440, -200, 0, 2311]);
	assert!(W.state.hidden_taskbar().is_none() && !W.state.pending_restore() && W.state.original_work_areas().is_empty());

}

#[test]
fn quitting_does_the_same_in_the_same_order() {

	let (mut C, mut W) = settled();
	C.quit(&mut W);
	in_order(&W, &["show:1001", "wait_visible", "work:0,0,2560,1392", "dock.give", "save", "guard.done"]);
	assert_eq!(work_a(&W), [0, 0, 2560, 1314]);
	assert!(W.guard_done && W.dock_edge.is_none());

}

#[test]
fn a_show_that_never_happens_leaves_the_edge_the_dock_and_the_guard_as_they_are() {

	let (mut C, mut W) = settled();
	W.show_lost = vec![0x1001];
	C.set_wanted(&mut W, false);
	assert_eq!((W.count("work:"), W.count("dock.give")), (0, 0), "nothing is put back for a taskbar that is not back: {:?}", W.calls);
	assert_eq!(C.edge(), Edge::Ours);
	assert!(C.restore_pending() && !W.guard_done && W.guard_running);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);
	W.show_lost.clear();
	W.now += RESTORE_RETRY_BASE_MS;
	C.tick(&mut W);
	assert!(!C.restore_pending() && W.guard_done);
	assert_eq!(C.edge(), Edge::Free);
	assert_eq!(work_a(&W), [0, 0, 2560, 1314]);

}

#[test]
fn work_areas_that_cannot_be_put_back_keep_the_record_the_edge_and_the_guard() {

	let (mut C, mut W) = settled();
	W.work_fails = true;
	C.quit(&mut W);
	assert!(W.state.hidden_taskbar().is_some() && W.state.pending_restore() && !W.state.original_work_areas().is_empty());
	assert_eq!((C.edge(), W.count("dock.give")), (Edge::Ours, 0));
	assert!(!W.guard_done);
	W.work_fails = false;
	W.now += RESTORE_RETRY_BASE_MS;
	C.tick(&mut W);
	assert_eq!((C.edge(), W.guard_done), (Edge::Free, true));
	assert!(W.state.hidden_taskbar().is_none());

}

#[test]
fn a_guard_that_ended_brings_everything_back_in_order_and_hiding_stops() {

	let (mut C, mut W) = settled();
	W.guard_running = false;
	C.tick(&mut W);
	in_order(&W, &["show:1001", "wait_visible", "work:0,0,2560,1392", "dock.give", "save"]);
	assert_eq!((C.edge(), C.guard_status()), (Edge::Free, GuardStatus::Lost));
	assert_eq!(work_a(&W), [0, 0, 2560, 1314]);
	assert_eq!(C.status(), Status::Waiting(Refusal::GuardLost));
	let Hides = W.count("hide:");
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!(W.count("hide:"), Hides, "nothing is hidden without a guard, so nothing is taken");
	assert_eq!(W.count("dock.take"), 0);

}

#[test]
fn a_restore_run_twice_does_not_touch_the_dock_or_the_work_area_again() {

	let (mut C, mut W) = settled();
	C.set_wanted(&mut W, false);
	let N = W.calls.len();
	C.quit(&mut W);
	C.tick(&mut W);
	assert_eq!(W.calls.len(), N, "{:?}", &W.calls[N..]);

}

#[test]
fn a_settled_edge_is_quiet_on_every_tick() {

	let (mut C, mut W) = settled();
	for _ in 0..10 {
		W.now += 1_000;
		C.tick(&mut W);
	}
	assert_eq!((W.count("work:"), W.count("dock."), W.count("save"), W.count("hide:")), (0, 0, 0, 0), "{:?}", W.calls);

}

#[test]
fn explorer_taking_the_strip_back_is_answered_a_few_times_and_then_left_alone() {

	let (mut C, mut W) = world(true);
	on(&mut C, &mut W);
	let First = W.work_sets.len();
	assert_eq!(First, 2, "both monitors, in one go");
	for _ in 0..8 {
		W.monitors[0].work = [0, 0, 2560, 1392];
		W.now += 1_000;
		C.work_area_changed(&mut W);
	}
	assert_eq!(W.work_sets.len(), First + 3, "{:?}", W.work_sets);
	assert!(W.lines.iter().any(|l| l.contains("too often")));
	W.now += 60_000;
	C.work_area_changed(&mut W);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);

}

#[test]
fn a_display_change_after_explorer_was_throttled_sets_the_work_area_again_at_once() {

	let (mut C, mut W) = settled();
	for _ in 0..8 {
		W.monitors[0].work = [0, 0, 2560, 1392];
		W.now += 1_000;
		C.work_area_changed(&mut W);
	}
	assert!(W.lines.iter().any(|l| l.contains("too often")));
	W.monitors[0].work = [0, 0, 2560, 1392];
	W.now += 1_000;
	C.screens_changed(&mut W);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);
	let Before = W.work_sets.len();
	for _ in 0..8 {
		W.monitors[0].work = [0, 0, 2560, 1392];
		W.now += 1_000;
		C.work_area_changed(&mut W);
	}
	assert_eq!(W.work_sets.len(), Before + 2, "after 2 and 6 s, not every second: {:?}", W.work_sets);

}

#[test]
fn the_look_again_after_an_explorer_restart_does_not_free_the_throttle() {

	let (mut C, mut W) = settled();
	for _ in 0..8 {
		W.monitors[0].work = [0, 0, 2560, 1392];
		W.now += 1_000;
		C.work_area_changed(&mut W);
	}
	let Before = W.work_sets.len();
	W.monitors[0].work = [0, 0, 2560, 1392];
	W.now += 700;
	C.displays_changed(&mut W);
	assert_eq!(W.work_sets.len(), Before, "{:?}", W.work_sets);

}

#[test]
fn another_toolbar_on_the_primary_monitor_leaves_that_monitor_and_the_dock_alone() {

	let (mut C, mut W) = world(true);
	W.monitors[0].work = [0, 30, 2560, 1314];
	on(&mut C, &mut W);
	assert_eq!(W.dock_edge, None, "the dock keeps its own registration here");
	assert_eq!(work_a(&W), [0, 30, 2560, 1314]);
	assert_eq!(work_b(&W), B, "the other monitor is still ours");
	assert_eq!(W.state.original_work_areas(), vec![WorkAreaRec { monitor: "B".into(), rect: [-1440, -200, 0, 2311] }]);
	assert!(W.lines.iter().any(|l| l.contains("another toolbar")));
	C.quit(&mut W);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2311]);
	assert_eq!(W.count("dock.give"), 0, "the dock was never told, so there is nothing to give back");

}

#[test]
fn the_docks_band_changing_moves_the_edge_and_keeps_the_first_originals() {

	let (mut C, mut W) = settled();
	C.set_band(&mut W, Some(92));
	assert_eq!(W.dock_edge, Some([0, 1348, 2560, 1440]));
	assert_eq!(work_a(&W), [0, 0, 2560, 1348]);
	assert_eq!(W.state.original_work_areas()[0].rect, [0, 0, 2560, 1392], "the user's own rectangle, not ours");
	W.now += 1_000;
	C.set_band(&mut W, None);
	assert_eq!(W.dock_edge, Some([0, 1440, 2560, 1440]));
	assert_eq!(work_a(&W), A);
	let N = W.calls.len();
	C.set_band(&mut W, None);
	assert_eq!(W.calls.len(), N);

}

#[test]
fn the_docks_own_band_changes_are_not_held_back_by_the_throttle_that_guards_against_explorer() {

	let (mut C, mut W) = settled();
	for I in 0..12u32 {
		W.now += 2_000;
		let Band = if I % 2 == 0 { 92 } else { 68 };
		C.set_band(&mut W, Some(Band));
		assert_eq!(work_a(&W), [0, 0, 2560, 1440 - Band], "flip {I} at {} ms", W.now);
		assert_eq!(W.dock_edge, Some([0, 1440 - Band, 2560, 1440]), "flip {I}");
	}
	assert!(!W.lines.iter().any(|l| l.contains("too often")), "{:?}", W.lines);

}

#[test]
fn explorer_taking_the_work_area_back_is_still_throttled_after_the_docks_own_changes() {

	let (mut C, mut W) = settled();
	for (I, Band) in [92, 68, 92, 68, 92, 68].into_iter().enumerate() {
		W.now += 2_000;
		C.set_band(&mut W, Some(Band));
		assert_eq!(work_a(&W)[3], 1440 - Band, "{I}");
	}
	let Before = W.work_sets.len();
	for _ in 0..8 {
		W.monitors[0].work = [0, 0, 2560, 1392];
		W.now += 1_000;
		C.work_area_changed(&mut W);
	}
	assert_eq!(W.work_sets.len(), Before + 3, "{:?}", W.work_sets);
	assert!(W.lines.iter().any(|l| l.contains("too often")));

}

#[test]
fn a_band_that_changes_before_the_hide_is_just_the_wish_when_it_comes() {

	let (mut C, mut W) = world(true);
	C.set_band(&mut W, Some(92));
	assert_eq!(W.calls.len(), 0, "nothing is wanted yet: nothing is touched");
	on(&mut C, &mut W);
	assert_eq!(work_a(&W), [0, 0, 2560, 1348]);

}

#[test]
fn a_taskbar_created_that_is_not_an_explorer_restart_keeps_the_hide_accounted_for() {

	let (mut C, mut W) = settled();
	C.explorer_restarted(&mut W);
	assert_eq!(C.status(), Status::Hidden(2), "the hidden windows are still ours");
	assert!(C.holds_windows());
	assert_eq!((W.count("hide:"), W.count("dock."), W.count("work:"), W.count("save")), (0, 0, 0, 0), "{:?}", W.calls);

}

#[test]
fn a_real_explorer_restart_hides_the_new_taskbar_and_sets_the_work_area_again_without_a_new_dock_round() {

	let (mut C, mut W) = settled();
	{
		let mut D = W.desktop.borrow_mut();
		for X in D.iter_mut() {
			X.handle += 0x1000;
			X.pid = 9900;
			X.start = EXPLORER_START + 77;
			X.visible = true;
		}
	}
	W.monitors[0].work = [0, 0, 2560, 1392];
	W.monitors[1].work = [-1440, -200, 0, 2311];
	C.explorer_restarted(&mut W);
	assert_eq!(C.status(), Status::Hidden(2));
	assert_eq!(visible_handles(&W.desktop), Vec::<isize>::new());
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);
	assert_eq!(W.count("dock.take"), 0, "the dock already has the edge");
	assert_eq!(W.count("dock.give"), 0);

}

#[test]
fn a_controller_that_is_never_asked_does_nothing_at_all() {

	let (mut C, mut W) = world(true);
	C.tick(&mut W);
	C.work_area_changed(&mut W);
	C.displays_changed(&mut W);
	C.set_band(&mut W, Some(10));
	assert!(W.calls.is_empty(), "{:?}", W.calls);

}

#[test]
fn an_earlier_unfinished_run_s_rectangle_is_kept_not_overwritten() {

	let (mut C, mut W) = world(true);
	W.state.set_original_work_areas(&[WorkAreaRec { monitor: "A".into(), rect: [0, 0, 2560, 1380] }]);
	W.monitors[0].work = [0, 0, 2560, 1362];
	W.dock_band = None;
	on(&mut C, &mut W);
	assert_eq!(W.state.original_work_areas()[0].rect, [0, 0, 2560, 1380]);

}

fn primary_only() -> (Controller, FakeWorld) {

	let C = Controller::new(4242u32, 133_700_000_000_000_000u64).with_band(Some(78i32));
	let mut W = FakeWorld::new(Rc::new(RefCell::new(vec![window(0x1001, PRIMARY, [0, 1392, 2560, 1440])])));
	W.monitors = vec![MonitorGeom { id: "A".into(), rect: A, work: [0, 0, 2560, 1392 - 78i32], primary: true }];
	W.dock_band = Some(78i32);
	W.dock_wants_band = Some(78i32);
	(C, W)

}

fn plug_in_b(W: &mut FakeWorld) {

	W.desktop.borrow_mut().push(window(0x1002, SECONDARY, [-1440, 2311, 0, 2359]));
	W.monitors.push(MonitorGeom { id: "B".into(), rect: B, work: [-1440, -200, 0, 2311], primary: false });

}

#[test]
fn a_monitor_that_becomes_ours_after_the_edge_was_taken_is_written_down_before_its_work_area_is_set() {

	let (mut C, mut W) = primary_only();
	on(&mut C, &mut W);
	assert_eq!(C.edge(), Edge::Ours);
	assert_eq!(W.state.original_work_areas(), vec![WorkAreaRec { monitor: "A".into(), rect: [0, 0, 2560, 1392] }]);
	W.calls.clear();
	plug_in_b(&mut W);
	W.now += 1_000;
	C.displays_changed(&mut W);
	assert_eq!(C.status(), Status::Hidden(2));
	assert_eq!(work_b(&W), B);
	assert_eq!(
		W.state.original_work_areas(),
		vec![WorkAreaRec { monitor: "A".into(), rect: [0, 0, 2560, 1392] }, WorkAreaRec { monitor: "B".into(), rect: [-1440, -200, 0, 2311] }],
		"the first record is kept and the new monitor's is added"
	);
	let Saved = W.calls.iter().rposition(|C| C == "save").unwrap();
	assert!(Saved < W.pos("work:-1440").unwrap(), "written down before the first change to it: {:?}", W.calls);
	C.quit(&mut W);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2311], "the shown taskbar does not overlap the second monitor's windows");
	assert_eq!(work_a(&W), [0, 0, 2560, 1314]);

}

#[test]
fn a_new_monitor_whose_original_cannot_be_written_is_not_touched() {

	let (mut C, mut W) = primary_only();
	on(&mut C, &mut W);
	plug_in_b(&mut W);
	W.save_fails_after = Some(W.calls.iter().filter(|C| *C == "save").count() + 1);
	W.now += 1_000;
	C.displays_changed(&mut W);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2311], "no change without the way back on disk");
	assert_eq!(W.state.original_work_areas().len(), 1);

}

#[test]
fn a_resolution_change_while_hidden_is_not_answered_with_a_rectangle_of_the_old_screen() {

	let (mut C, mut W) = settled();
	W.desktop.borrow_mut()[0].rect = [0, 1032, 1920, 1080];
	W.monitors[0].rect = [0, 0, 1920, 1080];
	W.monitors[0].work = [0, 0, 1920, 1080];
	C.quit(&mut W);
	assert_eq!(W.count("work:0,0,2560,1392"), 0, "the old screen's rectangle is not applied: {:?}", W.calls);
	assert!(W.work_sets.contains(&[0, 0, 1920, 1032]), "worked out again: the monitor less the taskbar: {:?}", W.work_sets);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2311], "the other monitor did not change");
	assert!(W.lines.iter().any(|l| l.contains("screen changed")));
	assert!(W.state.hidden_taskbar().is_none() && W.state.original_work_areas().is_empty(), "and the restore is complete");

}

#[test]
fn a_monitor_that_was_unplugged_while_hidden_gets_no_work_area_and_its_rectangle_lands_nowhere_else() {

	let (mut C, mut W) = settled();
	W.monitors.remove(1);
	W.desktop.borrow_mut().remove(1);
	C.quit(&mut W);
	assert_eq!(W.count("work:-1440"), 0, "{:?}", W.calls);
	assert_eq!(W.work_sets, vec![[0, 0, 2560, 1362], [-1440, -200, 0, 2359], [0, 0, 2560, 1392]], "only the primary monitor is put back");
	assert_eq!((C.edge(), C.status()), (Edge::Free, Status::Off));
	assert!(W.state.original_work_areas().is_empty() && W.guard_done);

}

#[test]
fn a_taskbar_that_cannot_be_hidden_after_an_explorer_restart_gives_the_dock_its_band_back() {

	let (mut C, mut W) = settled();
	W.calls.clear();
	{
		let mut D = W.desktop.borrow_mut();
		for X in D.iter_mut() {
			X.handle += 0x1000;
			X.pid = 9900;
			X.start = EXPLORER_START + 77;
			X.visible = true;
		}
	}
	W.hide_lost = vec![0x2001, 0x2002];
	W.monitors[0].work = [0, 0, 2560, 1392];
	W.monitors[1].work = [-1440, -200, 0, 2311];
	C.explorer_restarted(&mut W);
	assert!(!matches!(C.status(), Status::Hidden(_)));
	assert_eq!((C.edge(), W.dock_edge, W.count("dock.give")), (Edge::Free, None, 1), "the dock is not left on the edge with no band and a visible taskbar: {:?}", W.calls);
	assert_eq!(W.dock_band, Some(78i32), "and registers its band with Explorer again");
	W.hide_lost.clear();
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!((C.status(), C.edge()), (Status::Hidden(2), Edge::Ours));
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);

}

#[test]
fn the_same_while_the_dock_is_still_letting_go() {

	let (mut C, mut W) = world(true);
	W.dock_release_after = 50;
	on(&mut C, &mut W);
	assert!(matches!(C.edge(), Edge::Releasing { .. }));
	{
		let mut D = W.desktop.borrow_mut();
		for X in D.iter_mut() {
			X.handle += 0x1000;
			X.pid = 9900;
			X.start = EXPLORER_START + 77;
			X.visible = true;
		}
	}
	W.hide_lost = vec![0x2001, 0x2002];
	C.explorer_restarted(&mut W);
	assert_eq!((C.edge(), W.dock_edge, C.edge_waiting()), (Edge::Free, None, false), "the 100 ms look does not run for ever for nothing");
	assert_eq!(W.count("work:"), 0);

}

#[test]
fn a_removal_that_explorer_did_not_take_sets_nothing_and_the_dock_gets_its_band_back() {

	let (mut C, mut W) = world(true);
	W.explorer_keeps_band = true;
	on(&mut C, &mut W);
	assert!(matches!(C.edge(), Edge::Releasing { .. }), "the dock's own word is not enough");
	assert_eq!(W.count("work:"), 0, "{:?}", W.calls);
	assert_eq!(work_a(&W), [0, 0, 2560, 1314]);
	W.now += EDGE_DOCK_WAIT_MS;
	C.tick(&mut W);
	assert_eq!((C.edge(), W.count("work:"), W.count("dock.give")), (Edge::Free, 0, 1));
	assert_eq!(work_a(&W), [0, 0, 2560, 1314], "nothing changed for the user");
	W.explorer_keeps_band = false;
	W.now += EDGE_RETRY_MS[0];
	C.tick(&mut W);
	assert_eq!(C.edge(), Edge::Ours);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);

}

#[test]
fn nothing_is_taken_until_the_dock_has_said_what_its_band_is() {

	let mut C = Controller::new(4242u32, 133_700_000_000_000_000u64);
	let (_, mut W) = world(true);
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Hidden(2));
	assert_eq!((W.count("dock."), W.count("work:"), C.edge()), (0, 0, Edge::Free), "{:?}", W.calls);
	C.tick(&mut W);
	assert_eq!(W.count("work:"), 0, "still waiting on a tick");
	C.set_band(&mut W, Some(78i32));
	assert_eq!(C.edge(), Edge::Ours);
	assert_eq!(W.work_sets, vec![[0, 0, 2560, 1362], B]);
	assert_eq!(W.dock_edge, Some([0, 1362, 2560, 1440]));
	let mut C = Controller::new(4242u32, 133_700_000_000_000_000u64);
	let (_, mut W) = world(false);
	on(&mut C, &mut W);
	assert_eq!(W.count("work:"), 0);
	C.set_band(&mut W, None);
	assert_eq!((C.edge(), work_a(&W)), (Edge::Ours, A));
	assert_eq!(W.dock_edge, Some([0, 1440, 2560, 1440]));

}

#[test]
fn a_side_taskbar_releases_its_strip_and_restores_it_after_quit() {
	for (Bar, Strip) in [
		([0, 0, 48, 1440], [48, 0, 2560, 1440]),
		([2512, 0, 2560, 1440], [0, 0, 2512, 1440]),
	] {
		let mut C = Controller::new(4242u32, 133_700_000_000_000_000u64).with_band(Some(78i32));
		let mut W = FakeWorld::new(Rc::new(RefCell::new(vec![window(0x1001, PRIMARY, Bar)])));
		let Registered = crate::tbwork::monitor_less_band(Strip, 78i32);
		W.monitors = vec![MonitorGeom { id: "A".into(), rect: A, work: Registered, primary: true }];
		W.dock_band = Some(78i32);
		W.dock_wants_band = Some(78i32);
		on(&mut C, &mut W);
		assert_eq!(C.status(), Status::Hidden(1));
		assert_eq!(C.edge(), Edge::Ours);
		assert_eq!(work_a(&W), [0, 0, 2560, 1440 - 78i32]);
		assert_eq!(W.state.original_work_areas()[0].rect, Strip);
		C.set_wanted(&mut W, false);
		assert_eq!(work_a(&W), Registered);
		assert!(W.state.original_work_areas().is_empty());
	}
}

#[test]
fn an_auto_hiding_taskbar_that_is_up_is_put_back_as_the_whole_monitor() {

	let (mut C, mut W) = world(false);
	W.monitors[0].work = A;
	W.dock_band = None;
	on(&mut C, &mut W);
	assert_eq!(W.state.original_work_areas()[0], WorkAreaRec { monitor: "A".into(), rect: A }, "what was read, not the monitor less a strip nobody reserved");
	C.quit(&mut W);
	assert_eq!(W.work_sets.iter().filter(|r| **r == A).count(), 1, "put back as the whole monitor: {:?}", W.work_sets);

}

#[test]
fn the_dock_on_the_second_monitor_reserves_its_own_band_there_and_the_user_s_work_area_comes_back_on_the_way_out() {

	let (mut C, mut W) = settled();
	assert_eq!(work_b(&W), B, "before the second dock: the whole monitor, as it always was");
	C.set_other_bands(&mut W, vec![("B".into(), 80)]);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2279], "the work area ends where the second dock's band begins");
	assert_eq!(work_a(&W), [0, 0, 2560, 1362], "the primary monitor is not touched by it");
	assert_eq!(W.dock_edge, Some([0, 1362, 2560, 1440]), "nor is the dock registered on the primary one");
	assert!(W.state.original_work_areas().contains(&WorkAreaRec { monitor: "B".into(), rect: [-1440, -200, 0, 2311] }));
	C.quit(&mut W);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2311], "{:?}", W.calls);
	assert_eq!(work_a(&W), [0, 0, 2560, 1314]);
	assert!(W.guard_done && W.state.original_work_areas().is_empty());

}

#[test]
fn the_second_docks_band_follows_the_thin_dock_however_thin_and_is_given_back_when_the_dock_goes() {

	let (mut C, mut W) = settled();
	C.set_other_bands(&mut W, vec![("B".into(), 80)]);
	for (I, Band) in [56, 80, 56, 80, 56].into_iter().enumerate() {
		W.now += 2_000;
		C.set_other_bands(&mut W, vec![("B".into(), Band)]);
		assert_eq!(work_b(&W), [-1440, -200, 0, 2359 - Band], "flip {I}");
	}
	assert!(!W.lines.iter().any(|l| l.contains("too often")), "the dock's own changes are not throttled: {:?}", W.lines);
	let N = W.calls.len();
	C.set_other_bands(&mut W, vec![("B".into(), 56)]);
	assert_eq!(W.calls.len(), N);
	C.set_other_bands(&mut W, Vec::new());
	assert_eq!(work_b(&W), B);

}

#[test]
fn a_band_for_a_monitor_whose_taskbar_was_not_hidden_or_is_foreign_changes_nothing() {

	let mut C = Controller::new(4242u32, 133_700_000_000_000_000u64).with_band(Some(78i32));
	let mut W = FakeWorld::new(Rc::new(RefCell::new(vec![window(0x1001, PRIMARY, [0, 1392, 2560, 1440])])));
	W.monitors = vec![
		MonitorGeom { id: "A".into(), rect: A, work: [0, 0, 2560, 1392 - 78i32], primary: true },
		MonitorGeom { id: "B".into(), rect: B, work: [-1440, -200, 0, 2311], primary: false },
	];
	W.dock_band = Some(78i32);
	W.dock_wants_band = Some(78i32);
	on(&mut C, &mut W);
	assert_eq!(C.edge(), Edge::Ours);
	C.set_other_bands(&mut W, vec![("B".into(), 80)]);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2311], "the second monitor keeps Explorer's own taskbar strip");

}

#[test]
fn bands_for_other_monitors_wait_for_the_edge_and_cost_nothing_when_nothing_is_hidden() {

	let (mut C, mut W) = world(true);
	C.set_other_bands(&mut W, vec![("B".into(), 80)]);
	assert_eq!((W.count("work:"), W.count("dock."), C.edge()), (0, 0, Edge::Free), "{:?}", W.calls);
	on(&mut C, &mut W);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2279]);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);

}

#[test]
fn fullscreen_on_any_monitor_leaves_parked_secondary_and_work_areas_alone_777() {

	let (mut C, mut W) = settled();
	C.set_other_bands(&mut W, vec![("B".into(), 78i32)]);
	W.fullscreen_active = true;
	{
		let mut Desktop = W.desktop.borrow_mut();
		let Secondary = Desktop.iter_mut().find(|Bar| Bar.class == SECONDARY).unwrap();
		Secondary.rect = [-1440, 2357, 0, 2405];
		Secondary.visible = true;
	}
	W.monitors[0].work = A;
	W.monitors[1].work = B;
	let Before = W.work_sets.len();
	let Hides = W.count("hide:");
	let Dock = W.count("dock.");
	for _ in 0..70 {
		W.now += 1_000;
		C.tick(&mut W);
		C.work_area_changed(&mut W);
	}
	C.set_band(&mut W, Some(68));
	assert_eq!(W.work_sets.len(), Before);
	assert_eq!(W.count("hide:"), Hides);
	assert_eq!(W.count("dock."), Dock);
	assert_eq!((work_a(&W), work_b(&W)), (A, B));
	W.fullscreen_active = false;
	W.desktop.borrow_mut().iter_mut().find(|Bar| Bar.class == SECONDARY).unwrap().rect = [-1440, 2311, 0, 2359];
	C.tick(&mut W);
	assert_eq!(work_a(&W), [0, 0, 2560, 1372]);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2281]);

}

#[test]
fn single_monitor_parked_taskbar_recovers_lost_band_soon_and_then_at_most_once_per_minute() {

	let (mut C, mut W) = world(true);
	W.monitors.truncate(1);
	W.desktop.borrow_mut().retain(|Bar| Bar.class == PRIMARY);
	on(&mut C, &mut W);
	W.desktop.borrow_mut()[0].rect = [0, 1438, 2560, 1486];
	W.monitors[0].work = A;
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);
	let Before = W.work_sets.len();
	W.now += 1_000;
	W.monitors[0].work = A;
	C.tick(&mut W);
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!(work_a(&W), [0, 0, 2560, 1362]);
	assert_eq!(W.work_sets.len(), Before + 1);
	for _ in 0..600 {
		W.now += 1_000;
		W.monitors[0].work = A;
		C.tick(&mut W);
	}
	let Answers = W.work_sets.len() - Before;
	assert!((10..=16).contains(&Answers), "{Answers} answers in ten minutes");

}

fn autohiding() -> (Controller, FakeWorld) {

	let (mut C, mut W) = world(true);
	W.autohides = true;
	W.monitors[0].work = [0, 0, 2560, 1440 - 78i32];
	W.monitors[1].work = B;
	C.set_other_bands(&mut W, vec![("B".into(), 78i32)]);
	(C, W)

}

#[test]
fn with_explorers_auto_hide_on_the_dock_keeps_its_band_with_explorer_and_no_work_area_is_ever_set() {

	let (mut C, mut W) = autohiding();
	on(&mut C, &mut W);
	assert_eq!(C.status(), Status::Hidden(2));
	assert_eq!(C.edge(), Edge::Free, "the edge is not taken: Explorer computes the work area from the dock's own band");
	assert_eq!(W.count("dock.take"), 0);
	assert_eq!(W.count("work:"), 0);
	assert_eq!(W.count("dock.others:B=78"), 1, "the dock on the other monitor registers its band with Explorer, too");
	for _ in 0..90 {
		W.now += 1_000;
		W.monitors[0].work = A;
		C.work_area_changed(&mut W);
		C.tick(&mut W);
	}
	assert_eq!(W.count("work:"), 0);
	assert_eq!(W.count("dock.take"), 0);
	assert_eq!(W.count("dock.others:"), 1, "said once, not at every look");
	assert!(W.state.original_work_areas().is_empty(), "nothing was changed, so nothing is written down to put back");

}

#[test]
fn an_edge_taken_before_the_auto_hide_came_on_is_given_back_to_explorer() {

	let (mut C, mut W) = settled();
	C.set_other_bands(&mut W, vec![("B".into(), 78i32)]);
	W.calls.clear();
	W.autohides = true;
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!(C.edge(), Edge::Free);
	assert_eq!(W.count("dock.give"), 1, "the dock registers its band with Explorer again");
	assert_eq!(W.count("dock.others:B=78"), 1);
	assert!(W.state.original_work_areas().is_empty(), "the rectangles written down for the taken edge are not put back later");
	assert!(W.state.hidden_taskbar().is_some(), "the record of the hidden windows stays");
	let Sets = W.count("work:");
	for _ in 0..10 {
		W.now += 1_000;
		C.tick(&mut W);
	}
	assert_eq!(W.count("dock.give"), 1);
	assert_eq!(W.count("work:"), Sets);

}

#[test]
fn when_the_auto_hide_goes_off_the_other_docks_bands_come_back_and_the_edge_is_taken_as_before() {

	let (mut C, mut W) = autohiding();
	on(&mut C, &mut W);
	W.calls.clear();
	W.autohides = false;
	W.monitors[0].work = [0, 0, 2560, 1392 - 78i32];
	W.monitors[1].work = [-1440, -200, 0, 2311];
	W.now += 1_000;
	C.tick(&mut W);
	in_order(&W, &["dock.others:", "dock.take:0,1362,2560,1440", "work:0,0,2560,1362"]);
	assert_eq!(W.calls.iter().find(|C| C.starts_with("dock.others:")).map(String::as_str), Some("dock.others:"), "an empty list: none");
	assert_eq!(C.edge(), Edge::Ours);
	assert_eq!(work_b(&W), [-1440, -200, 0, 2359 - 78i32]);

}

#[test]
fn leaving_takes_the_other_docks_bands_back_from_explorer() {

	let (mut C, mut W) = autohiding();
	on(&mut C, &mut W);
	W.calls.clear();
	C.set_wanted(&mut W, false);
	assert_eq!(W.calls.iter().filter(|C| C.starts_with("dock.others:")).map(String::as_str).collect::<Vec<_>>(), ["dock.others:"]);
	assert_eq!(W.count("work:"), 0, "no work area was ours, so none is put back");
	assert_eq!(C.status(), Status::Off);

}

#[test]
fn a_changed_band_of_another_dock_is_told_again_while_explorer_keeps_the_bands() {

	let (mut C, mut W) = autohiding();
	on(&mut C, &mut W);
	C.set_other_bands(&mut W, vec![("B".into(), 30)]);
	assert_eq!(W.count("dock.others:B=30"), 1);
	C.set_other_bands(&mut W, vec![]);
	assert_eq!(W.calls.last().map(String::as_str), Some("dock.others:"));

}

#[test]
fn a_full_screen_program_on_one_monitor_does_not_keep_the_other_monitors_taskbar_visible() {

	let (mut C, mut W) = settled();
	W.fullscreen_active = true;
	W.fullscreen_on = vec!["A".into()];
	{
		let mut Desktop = W.desktop.borrow_mut();
		let Secondary = Desktop.iter_mut().find(|Bar| Bar.class == SECONDARY).unwrap();
		Secondary.rect = [-1440, 2357, 0, 2405];
		Secondary.visible = true;
	}
	let (Sets, Dock) = (W.work_sets.len(), W.count("dock."));
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!(W.count("hide:1002"), 1, "B's taskbar is hidden again: {:?}", W.calls);
	assert_eq!(W.count("hide:1001"), 0, "the full-screen monitor's own taskbar window is left alone");
	assert_eq!((W.work_sets.len(), W.count("dock.")), (Sets, Dock), "no work area and no dock edge change meanwhile");

}

#[test]
fn a_taskbar_on_the_full_screen_monitor_is_not_hidden_again() {

	let (mut C, mut W) = settled();
	W.fullscreen_active = true;
	W.fullscreen_on = vec!["A".into()];
	W.desktop.borrow_mut().iter_mut().find(|Bar| Bar.class == PRIMARY).unwrap().visible = true;
	W.now += 1_000;
	C.tick(&mut W);
	assert_eq!(W.count("hide:"), 0, "{:?}", W.calls);

}

use crate::machine::*;

const S: Millis = 1_000;

fn facts() -> Facts {
	Facts::default()
}

fn kinds(Actions: &[Action]) -> Vec<ActionKind> {
	Actions.iter().map(Action::kind).collect()
}

fn boot(F: Facts, Now: Millis) -> (State, Vec<Action>) {
	step(State::new(), Event::Boot(F), Now)
}

fn running_state(Pid: u32, Since: Millis, Crashes: Vec<Crash>) -> State {
	State { phase: Phase::Running { pid: Pid, since: Since, hung_ticks: 0 }, crashes: Crashes, last_seen: Since, build: Some("26300.1".into()) }
}

fn with_phase(Phase: Phase) -> State {

	let LastSeen = match &Phase {
		Phase::Starting { since: Since, .. } | Phase::Running { since: Since, .. } | Phase::Backoff { since: Since, .. } => *Since,
		_ => 0,
	};
	State { phase: Phase, crashes: vec![], last_seen: LastSeen, build: None }

}

fn crash(At: Millis, UptimeMs: Millis) -> Crash {
	Crash { at: At, uptime_ms: UptimeMs }
}

fn up(Now: Millis) -> State {

	let (St, _) = boot(facts(), Now);
	let (St, _) = step(St, Event::HostStarted { pid: 7 }, Now);
	let (St, _) = step(St, Event::HostReady, Now);
	assert!(matches!(St.phase, Phase::Running { pid: 7, .. }));
	St

}

fn walk(mut St: State, First: Vec<Action>, Now: Millis, Answer: &dyn Fn(&Action) -> bool) -> (State, Vec<Action>) {

	let mut Seen = Vec::new();
	let mut Pending = First;
	for _ in 0..40 {
		let Some(a) = Pending.into_iter().next() else { panic!("the machine issued no action; seen {Seen:?}") };
		Seen.push(a.clone());
		if matches!(a, Action::Exit { .. }) {
			return (St, Seen);
		}
		let (N, Acts) = step(St, Event::Done { kind: a.kind(), ok: Answer(&a) }, Now);
		St = N;
		Pending = Acts;
	}
	panic!("the fall-back did not finish: {Seen:?}");

}

fn fallback_reason(St: &State) -> Option<Reason> {
	match &St.phase {
		Phase::Fallback(Fb) => Some(Fb.reason()),
		Phase::Done(Outcome::FellBack(R)) => Some(*R),
		_ => None,
	}
}

fn all_ok(_: &Action) -> bool {
	true
}

fn only_probe_fails(a: &Action) -> bool {
	a.kind() != ActionKind::ProbeExplorer
}

#[test]
fn a_normal_boot_claims_the_identity_and_starts_the_host() {

	let (St, a) = boot(facts(), 1000);
	assert_eq!(a, vec![Action::ClaimIdentity, Action::StartHost]);
	assert_eq!(St.phase, Phase::Launching);

}

#[test]
fn a_changed_build_runs_the_self_test_first() {

	let (St, a) = boot(Facts { build_changed: true, ..facts() }, 0);
	assert_eq!(a, vec![Action::SelfTest]);
	assert_eq!(St.phase, Phase::SelfTest);
	let (St2, a) = step(St.clone(), Event::Done { kind: ActionKind::SelfTest, ok: true }, 0);
	assert_eq!(a, vec![Action::ClaimIdentity, Action::StartHost]);
	assert_eq!(St2.phase, Phase::Launching);
	let (St3, a) = step(St, Event::Done { kind: ActionKind::SelfTest, ok: false }, 0);
	assert_eq!(fallback_reason(&St3), Some(Reason::SelfTestFailed));
	assert!(matches!(a[0], Action::WriteState(Persist::FallbackStart { reason: Reason::SelfTestFailed, .. })));

}

#[test]
fn a_pending_restore_is_undone_before_anything_else() {

	let (_, a) = boot(Facts { pending_restore: true, ..facts() }, 0);
	assert_eq!(kinds(&a), vec![ActionKind::RestoreWorkAreas, ActionKind::ShowTaskbar, ActionKind::ClaimIdentity, ActionKind::StartHost]);
	let (_, a) = boot(Facts { pending_restore: true, build_changed: true, ..facts() }, 0);
	assert_eq!(kinds(&a), vec![ActionKind::RestoreWorkAreas, ActionKind::ShowTaskbar, ActionKind::SelfTest]);

}

#[test]
fn safe_mode_and_shift_start_explorer_but_leave_the_value() {
	for (F, Reason) in [(Facts { safe_mode: true, ..facts() }, Reason::SafeMode), (Facts { shift_held: true, ..facts() }, Reason::UserSkip)] {
		let (St, a) = boot(F, 0);
		assert_eq!(fallback_reason(&St), Some(Reason));
		let (End, Seen) = walk(St, a, 0, &only_probe_fails);
		assert!(!kinds(&Seen).contains(&ActionKind::ClearShellValue), "{Reason:?} must not delete the value");
		assert!(kinds(&Seen).contains(&ActionKind::StartExplorer));
		assert_eq!(Seen.last(), Some(&Action::Exit { code: 0 }));
		assert_eq!(End.outcome(), Some(Outcome::FellBack(Reason)));
	}
}

#[test]
fn safe_mode_beats_shift_and_panic_beats_both() {

	let (St, _) = boot(Facts { safe_mode: true, shift_held: true, ..facts() }, 0);
	assert_eq!(fallback_reason(&St), Some(Reason::SafeMode));
	let (St, _) = boot(Facts { safe_mode: true, shift_held: true, panic: true, ..facts() }, 0);
	assert_eq!(fallback_reason(&St), Some(Reason::Panic));

}

#[test]
fn panic_hands_over_to_a_running_guard_and_starts_nothing() {

	let (St, a) = boot(Facts { panic: true, panic_delegated: true, ..facts() }, 0);
	assert_eq!(a, vec![Action::Exit { code: 0 }]);
	assert_eq!(St.outcome(), Some(Outcome::Delegated));

}

#[test]
fn an_unresolved_earlier_fallback_is_finished_first() {

	let (St, a) = boot(Facts { unresolved: Some(Reason::CrashLoop), ..facts() }, 0);
	assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop));
	assert!(matches!(a[0], Action::WriteState(Persist::FallbackStart { reason: Reason::CrashLoop, .. })));
	let (St, _) = boot(Facts { unresolved: Some(Reason::SafeMode), ..facts() }, 0);
	assert_eq!(St.phase, Phase::Launching);

}

#[test]
fn a_crash_loop_in_the_persisted_log_goes_straight_to_explorer() {

	let Now = 10_000_000;
	let Crashes = vec![crash(Now - 50 * S, 20 * S), crash(Now - 30 * S, 20 * S), crash(Now - 5 * S, 20 * S)];
	let (St, _) = boot(Facts { crashes: Crashes, ..facts() }, Now);
	assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop));

}

#[test]
fn the_way_back_has_the_planned_order_and_clears_the_value_before_explorer_starts() {

	let St = up(0);
	let (St, a) = step(St, Event::EscapePressed, 5 * S);
	let (End, Seen) = walk(St, a, 5 * S, &only_probe_fails);
	let K = kinds(&Seen);
	assert_eq!(
		K,
		vec![
			ActionKind::WriteState,
			ActionKind::ReleaseIdentity,
			ActionKind::ClearShellValue,
			ActionKind::KillHost,
			ActionKind::RestoreWorkAreas,
			ActionKind::ShowTaskbar,
			ActionKind::ProbeExplorer,
			ActionKind::StartExplorer,
			ActionKind::WaitExplorerUp,
			ActionKind::WriteState,
			ActionKind::Exit,
		]
	);
	let Pos = |Kind| K.iter().position(|X| *X == Kind).unwrap();
	assert!(Pos(ActionKind::ReleaseIdentity) < Pos(ActionKind::ClearShellValue), "identity first");
	assert!(Pos(ActionKind::ClearShellValue) < Pos(ActionKind::StartExplorer), "the value goes before Explorer starts");
	assert!(Pos(ActionKind::ReleaseIdentity) < Pos(ActionKind::StartExplorer));
	assert!(matches!(Seen[0], Action::WriteState(Persist::FallbackStart { reason: Reason::Escape, .. })));
	assert!(matches!(Seen[9], Action::WriteState(Persist::FallbackEnd { reason: Reason::Escape, cleared: true, explorer_up: true })));
	assert_eq!(Seen[10], Action::Exit { code: 0 });
	assert_eq!(End.outcome(), Some(Outcome::FellBack(Reason::Escape)));

}

#[test]
fn explorer_already_up_is_not_started_a_second_time() {

	let (St, a) = boot(Facts { panic: true, ..facts() }, 0);
	let (_, Seen) = walk(St, a, 0, &all_ok);
	let K = kinds(&Seen);
	assert!(K.contains(&ActionKind::ProbeExplorer));
	assert!(!K.contains(&ActionKind::StartExplorer) && !K.contains(&ActionKind::WaitExplorerUp));
	assert!(matches!(Seen[Seen.len() - 2], Action::WriteState(Persist::FallbackEnd { explorer_up: true, cleared: true, .. })));

}

#[test]
fn when_clearing_the_value_fails_explorer_still_starts_and_the_user_is_told() {

	let St = up(0);
	let (St, a) = step(St, Event::EscapePressed, 0);
	let (_, Seen) = walk(St, a, 0, &|a| a.kind() != ActionKind::ClearShellValue && a.kind() != ActionKind::ProbeExplorer);
	let K = kinds(&Seen);
	assert!(K.contains(&ActionKind::StartExplorer), "the user must get a desktop even if the value is stuck");
	assert!(matches!(Seen[Seen.len() - 3], Action::WriteState(Persist::FallbackEnd { cleared: false, explorer_up: true, .. })));
	assert_eq!(Seen[Seen.len() - 2], Action::ShowMessage(Message { value_left: true, explorer_down: false }));
	assert_eq!(Seen[Seen.len() - 1], Action::Exit { code: 0 });

}

#[test]
fn explorer_that_never_comes_up_is_tried_twice_then_reported() {

	let (St, a) = boot(Facts { panic: true, ..facts() }, 0);
	let (End, Seen) = walk(St, a, 0, &|a| !matches!(a.kind(), ActionKind::WaitExplorerUp | ActionKind::ProbeExplorer));
	let K = kinds(&Seen);
	assert_eq!(K.iter().filter(|x| **x == ActionKind::StartExplorer).count(), 2);
	assert_eq!(K.iter().filter(|x| **x == ActionKind::WaitExplorerUp).count(), 2);
	assert_eq!(Seen[Seen.len() - 2], Action::ShowMessage(Message { value_left: false, explorer_down: true }));
	assert_eq!(Seen[Seen.len() - 1], Action::Exit { code: 1 });
	assert_eq!(End.outcome(), Some(Outcome::FellBack(Reason::Panic)));

}

#[test]
fn a_start_that_fails_outright_counts_as_an_attempt() {

	let (St, a) = boot(Facts { panic: true, ..facts() }, 0);
	let (_, Seen) = walk(St, a, 0, &|a| !matches!(a.kind(), ActionKind::StartExplorer | ActionKind::ProbeExplorer));
	let K = kinds(&Seen);
	assert_eq!(K.iter().filter(|x| **x == ActionKind::StartExplorer).count(), 2);
	assert!(!K.contains(&ActionKind::WaitExplorerUp));
	assert_eq!(Seen[Seen.len() - 1], Action::Exit { code: 1 });

}

#[test]
fn explorer_that_needs_a_second_try_is_fine() {

	let (St, a) = boot(Facts { panic: true, ..facts() }, 0);
	let Waits = std::cell::Cell::new(0);
	let (_, Seen) = walk(St, a, 0, &|a| match a.kind() {
		ActionKind::ProbeExplorer => false,
		ActionKind::WaitExplorerUp => {
			Waits.set(Waits.get() + 1);
			Waits.get() == 2
		}
		_ => true,
	});
	assert_eq!(Seen[Seen.len() - 1], Action::Exit { code: 0 });
	assert!(!Seen.iter().any(|a| matches!(a, Action::ShowMessage(_))));

}

#[test]
fn both_failures_give_one_message_that_says_both() {

	let (St, a) = boot(Facts { panic: true, ..facts() }, 0);
	let (_, Seen) = walk(St, a, 0, &|a| !matches!(a.kind(), ActionKind::ClearShellValue | ActionKind::WaitExplorerUp | ActionKind::ProbeExplorer));
	assert_eq!(Seen[Seen.len() - 2], Action::ShowMessage(Message { value_left: true, explorer_down: true }));

}

#[test]
fn safe_mode_with_a_dead_explorer_reports_only_the_explorer() {

	let (St, a) = boot(Facts { safe_mode: true, ..facts() }, 0);
	let (_, Seen) = walk(St, a, 0, &|a| !matches!(a.kind(), ActionKind::WaitExplorerUp | ActionKind::ProbeExplorer));
	assert_eq!(Seen[Seen.len() - 2], Action::ShowMessage(Message { value_left: false, explorer_down: true }));

}

#[test]
fn stale_results_do_not_move_the_fallback() {

	let St = up(0);
	let (St, _) = step(St, Event::EscapePressed, 0);
	let Before = St.clone();
	let (After, a) = step(St, Event::Done { kind: ActionKind::ShowTaskbar, ok: true }, 0);
	assert_eq!(After, Before);
	assert!(a.is_empty());

}

#[test]
fn a_second_trigger_while_falling_back_changes_nothing() {

	let St = up(0);
	let (St, _) = step(St, Event::EscapePressed, 0);
	let Before = St.clone();
	for Ev in [Event::EscapePressed, Event::HostReady, Event::HostExited { pid: 7, code: 1 }, Event::Tick { host_hung: true }, Event::HostSpawnFailed] {
		let (After, a) = step(St.clone(), Ev, 0);
		assert_eq!(After, Before);
		assert!(a.is_empty());
	}

}

#[test]
fn panic_upgrades_a_safe_mode_fallback_that_has_not_reached_the_value() {

	let (St, _) = boot(Facts { safe_mode: true, ..facts() }, 0);
	let (St, a) = step(St, Event::PanicRequested, 0);
	assert!(a.is_empty());
	assert_eq!(fallback_reason(&St), Some(Reason::Panic));
	let (St, a) = boot(Facts { safe_mode: true, ..facts() }, 0);
	let (St, _a2) = step(St, Event::Done { kind: ActionKind::WriteState, ok: true }, 0);
	let (St, _a3) = step(St, Event::Done { kind: ActionKind::ReleaseIdentity, ok: true }, 0);
	let (St, _a4) = step(St, Event::Done { kind: ActionKind::KillHost, ok: true }, 0);
	assert!(matches!(a[0], Action::WriteState(_)));
	let (St, _) = step(St, Event::PanicRequested, 0);
	assert_eq!(fallback_reason(&St), Some(Reason::SafeMode));

}

fn every_live_phase() -> Vec<State> {
	vec![
		State::new(),
		with_phase(Phase::SelfTest),
		with_phase(Phase::Launching),
		with_phase(Phase::Starting { pid: 3, since: 0 }),
		running_state(3, 0, vec![]),
		with_phase(Phase::Backoff { since: 0, delay: 1000 }),
	]
}

#[test]
fn panic_works_from_every_state() {
	for St in every_live_phase() {
		let Label = format!("{:?}", St.phase);
		let (N, a) = step(St, Event::PanicRequested, 50);
		assert_eq!(fallback_reason(&N), Some(Reason::Panic), "{Label}");
		assert!(matches!(a[0], Action::WriteState(Persist::FallbackStart { reason: Reason::Panic, .. })), "{Label}");
		let (End, Seen) = walk(N, a, 50, &only_probe_fails);
		assert!(kinds(&Seen).contains(&ActionKind::ClearShellValue), "{Label}");
		assert_eq!(End.outcome(), Some(Outcome::FellBack(Reason::Panic)), "{Label}");
	}
}

#[test]
fn escape_works_from_every_live_state() {
	for St in every_live_phase() {
		let Label = format!("{:?}", St.phase);
		let (N, _) = step(St, Event::EscapePressed, 50);
		assert_eq!(fallback_reason(&N), Some(Reason::Escape), "{Label}");
	}
}

#[test]
fn the_session_ending_just_exits_from_every_live_state() {
	for St in every_live_phase() {
		let (N, a) = step(St, Event::SessionEnding, 50);
		assert_eq!(a, vec![Action::Exit { code: 0 }]);
		assert_eq!(N.outcome(), Some(Outcome::SessionEnded));
	}
}

#[test]
fn a_finished_machine_ignores_everything() {

	let St = with_phase(Phase::Done(Outcome::SessionEnded));
	for Ev in [Event::PanicRequested, Event::EscapePressed, Event::SessionEnding, Event::HostReady, Event::Tick { host_hung: true }] {
		let (N, a) = step(St.clone(), Ev, 0);
		assert_eq!(N, St);
		assert!(a.is_empty());
	}

}

#[test]
fn ready_moves_to_running_and_signals_the_shell_ready_event() {

	let (St, _) = boot(facts(), 0);
	let (St, a) = step(St, Event::HostStarted { pid: 9 }, 100);
	assert_eq!(St.phase, Phase::Starting { pid: 9, since: 100 });
	assert!(a.is_empty());
	let (St, a) = step(St, Event::HostReady, 200);
	assert!(matches!(St.phase, Phase::Running { pid: 9, since: 100, .. }));
	assert_eq!(kinds(&a), vec![ActionKind::SignalShellReady, ActionKind::WriteState]);
	assert!(matches!(&a[1], Action::WriteState(Persist::Ready { .. })));

}

#[test]
fn a_host_that_dies_before_ready_has_crashed_whatever_its_exit_code() {
	for Code in [0, 1, EXIT_RESTART, -1073741819] {
		let (St, _) = boot(facts(), 0);
		let (St, _) = step(St, Event::HostStarted { pid: 9 }, 0);
		let (St, a) = step(St, Event::HostExited { pid: 9, code: Code }, 500);
		assert_eq!(St.crashes.len(), 1, "code {Code}");
		assert!(kinds(&a).contains(&ActionKind::RestoreWorkAreas));
		assert_eq!(St.crashes[0].uptime_ms, 500);
	}
}

#[test]
fn the_ready_deadline_edges() {

	let (St, _) = boot(facts(), 0);
	let (St, _) = step(St, Event::HostStarted { pid: 9 }, 1000);
	let (Same, a) = step(St.clone(), Event::Tick { host_hung: false }, 1000 + READY_DEADLINE_MS - 1);
	assert!(a.is_empty() && matches!(Same.phase, Phase::Starting { .. }));
	let (Dead, a) = step(St.clone(), Event::Tick { host_hung: false }, 1000 + READY_DEADLINE_MS);
	assert_eq!(a[0], Action::KillHost);
	assert_eq!(Dead.crashes.len(), 1);
	assert_eq!(Dead.crashes[0].uptime_ms, READY_DEADLINE_MS);
	assert_eq!(St.next_wake_ms(1000), Some(READY_DEADLINE_MS));
	assert_eq!(St.next_wake_ms(1000 + READY_DEADLINE_MS - 1), Some(1));
	assert_eq!(St.next_wake_ms(1000 + READY_DEADLINE_MS + 5), Some(1));

}

#[test]
fn a_spawn_failure_is_a_crash_with_no_uptime() {

	let (St, _) = boot(facts(), 10);
	let (St, a) = step(St, Event::HostSpawnFailed, 10);
	assert_eq!(St.crashes, vec![crash(10, 0)]);
	assert!(kinds(&a).contains(&ActionKind::ShowTaskbar));

}

#[test]
fn exit_codes_of_a_running_host() {

	let (St, a) = step(up(0), Event::HostExited { pid: 7, code: EXIT_LEAVE }, 60 * S);
	assert_eq!(fallback_reason(&St), Some(Reason::UserExit));
	assert!(matches!(a[0], Action::WriteState(Persist::FallbackStart { reason: Reason::UserExit, .. })));
	let (St, a) = step(up(0), Event::HostExited { pid: 7, code: EXIT_RESTART }, 60 * S);
	assert_eq!(a, vec![Action::ClaimIdentity, Action::StartHost]);
	assert!(St.crashes.is_empty() && St.phase == Phase::Launching);
	let (St, a) = step(up(0), Event::HostExited { pid: 7, code: EXIT_CLEAN }, 60 * S);
	assert_eq!(a, vec![Action::ClaimIdentity, Action::StartHost]);
	assert!(St.crashes.is_empty() && St.phase == Phase::Launching);
	for Code in [1, 3, -1073741819, 255] {
		let (St, _) = step(up(0), Event::HostExited { pid: 7, code: Code }, 60 * S);
		assert_eq!(St.crashes.len(), 1, "code {Code}");
	}

}

#[test]
fn a_restart_request_right_after_start_counts_as_a_crash() {
	for (Uptime, Counted) in [(FAST_CRASH_MS, true), (FAST_CRASH_MS + 1, false)] {
		let (St, _) = step(up(0), Event::HostExited { pid: 7, code: EXIT_RESTART }, Uptime);
		assert_eq!(St.crashes.len() == 1, Counted, "uptime {Uptime}");
	}
}

#[test]
fn an_exit_of_some_other_process_is_ignored() {

	let (St, a) = step(up(0), Event::HostExited { pid: 999, code: 1 }, 100);
	assert!(a.is_empty() && St.crashes.is_empty());
	let (St, _) = boot(facts(), 0);
	let (St, _) = step(St, Event::HostStarted { pid: 9 }, 0);
	let (St2, a) = step(St.clone(), Event::HostExited { pid: 1, code: 1 }, 5);
	assert!(a.is_empty() && St2.phase == St.phase);

}

#[test]
fn hang_detection_needs_two_checks_in_a_row() {

	let St = up(0);
	let (St, a) = step(St, Event::Tick { host_hung: true }, 10 * S);
	assert!(a.is_empty());
	let (St, a) = step(St, Event::Tick { host_hung: false }, 20 * S);
	assert!(a.is_empty());
	assert!(matches!(St.phase, Phase::Running { hung_ticks: 0, .. }), "a good check resets the count");
	let (St, _) = step(St, Event::Tick { host_hung: true }, 30 * S);
	let (St, a) = step(St, Event::Tick { host_hung: true }, 40 * S);
	assert_eq!(a[0], Action::KillHost);
	assert_eq!(St.crashes.len(), 1);
	assert_eq!(St.crashes[0].uptime_ms, 40 * S);

}

#[test]
fn a_running_host_is_checked_every_ten_seconds() {
	assert_eq!(up(0).next_wake_ms(5), Some(HANG_TICK_MS));
}

#[test]
fn backoff_is_zero_then_one_then_three_seconds() {

	assert_eq!([backoff_for(1), backoff_for(2), backoff_for(3), backoff_for(4), backoff_for(5)], [0, 1000, 3000, 3000, 3000]);
	let (St, a) = step(running_state(7, 0, vec![]), Event::HostExited { pid: 7, code: 1 }, 20 * S);
	assert_eq!(kinds(&a), vec![ActionKind::WriteState, ActionKind::RestoreWorkAreas, ActionKind::ShowTaskbar, ActionKind::ClaimIdentity, ActionKind::StartHost]);
	assert_eq!(St.phase, Phase::Launching);
	let St = running_state(7, 100 * S, vec![crash(20 * S, 20 * S)]);
	let (St, a) = step(St, Event::HostExited { pid: 7, code: 1 }, 130 * S);
	assert_eq!(St.phase, Phase::Backoff { since: 130 * S, delay: 1000 });
	assert_eq!(kinds(&a), vec![ActionKind::WriteState, ActionKind::RestoreWorkAreas, ActionKind::ShowTaskbar]);
	let St = running_state(7, 200 * S, vec![crash(20 * S, 20 * S), crash(130 * S, 20 * S)]);
	let (St, _) = step(St, Event::HostExited { pid: 7, code: 1 }, 230 * S);
	assert_eq!(St.phase, Phase::Backoff { since: 230 * S, delay: 3000 });

}

#[test]
fn backoff_waits_exactly_its_delay() {

	let St = with_phase(Phase::Backoff { since: 1000, delay: 3000 });
	let (Same, a) = step(St.clone(), Event::Tick { host_hung: false }, 3999);
	assert!(a.is_empty() && Same.phase == St.phase);
	let (N, a) = step(St.clone(), Event::Tick { host_hung: false }, 4000);
	assert_eq!(a, vec![Action::ClaimIdentity, Action::StartHost]);
	assert_eq!(N.phase, Phase::Launching);
	assert_eq!(St.next_wake_ms(1000), Some(3000));
	assert_eq!(St.next_wake_ms(3500), Some(500));
	assert_eq!(St.next_wake_ms(9999), Some(1));

}

#[test]
fn three_crashes_within_a_minute_edges() {

	let Earlier = vec![crash(0, 10 * S), crash(30 * S, 10 * S)];
	let (St, _) = step(running_state(7, 50 * S, Earlier.clone()), Event::HostExited { pid: 7, code: 1 }, 60 * S);
	assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop));
	let (St, _) = step(running_state(7, 50 * S, Earlier.clone()), Event::HostExited { pid: 7, code: 1 }, 60 * S + 1);
	assert_eq!(fallback_reason(&St), None);
	assert!(matches!(St.phase, Phase::Backoff { delay: 3000, .. }));
	let (St, _) = step(running_state(7, 50 * S, Earlier), Event::HostExited { pid: 7, code: 1 }, 60 * S - 1);
	assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop));

}

#[test]
fn two_fast_crashes_edges() {

	for (Uptime, Loops) in [(FAST_CRASH_MS, true), (FAST_CRASH_MS + 1, false)] {
		let St = running_state(7, 100 * S - Uptime, vec![crash(90 * S, FAST_CRASH_MS)]);
		let (St, _) = step(St, Event::HostExited { pid: 7, code: 1 }, 100 * S);
		assert_eq!(fallback_reason(&St) == Some(Reason::CrashLoop), Loops, "uptime {Uptime}");
	}
	let St = running_state(7, 99 * S, vec![crash(90 * S, FAST_CRASH_MS + 1)]);
	let (St, _) = step(St, Event::HostExited { pid: 7, code: 1 }, 100 * S);
	assert_eq!(fallback_reason(&St), None);
	let St = running_state(7, 100 * S, vec![crash(10 * S, 100)]);
	let (St, _) = step(St, Event::HostExited { pid: 7, code: 1 }, 100 * S + 100);
	assert_eq!(fallback_reason(&St), None);

}

#[test]
fn six_crashes_in_ten_minutes_edges() {

	let Earlier: Vec<Crash> = (0..5).map(|I| crash(I * 120 * S, 60 * S)).collect();
	let (St, _) = step(running_state(7, 570 * S, Earlier.clone()), Event::HostExited { pid: 7, code: 1 }, 600 * S);
	assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop), "six within exactly ten minutes");
	let (St, _) = step(running_state(7, 570 * S, Earlier.clone()), Event::HostExited { pid: 7, code: 1 }, 600 * S + 1);
	assert_eq!(fallback_reason(&St), None, "the first has aged out");
	assert_eq!(St.crashes.len(), 5);
	let (St, _) = step(running_state(7, 570 * S, Earlier[1..].to_vec()), Event::HostExited { pid: 7, code: 1 }, 600 * S);
	assert_eq!(fallback_reason(&St), None);

}

#[test]
fn old_crashes_are_forgotten() {

	let St = running_state(7, 0, vec![crash(0, 10 * S), crash(1000, 10 * S)]);
	let (St, a) = step(St, Event::HostExited { pid: 7, code: 1 }, 3_600 * S);
	assert_eq!(St.crashes.len(), 1);
	assert_eq!(St.phase, Phase::Launching, "first crash: no wait");
	assert_eq!(a.last(), Some(&Action::StartHost));

}

#[test]
fn the_crash_log_is_capped() {

	let mut Log: Vec<Crash> = (0..100).map(|I| crash(1_000_000 + I, 10 * S)).collect();
	prune(&mut Log, 1_000_100);
	assert_eq!(Log.len(), 32);
	assert_eq!(Log.last().unwrap().at, 1_000_099);

}

fn run_cycles(mut St: State, Start: Millis, Uptime: Millis, Code: Option<i32>) -> (State, usize) {

	let mut T = Start;
	let mut Cycles = 0;
	while !matches!(St.phase, Phase::Fallback(_) | Phase::Done(_)) {
		Cycles += 1;
		assert!(Cycles < 50, "never ends: {:?}", St.phase);
		if let Phase::Backoff { delay: Delay, .. } = St.phase {
			T += Delay;
			St = step(St, Event::Tick { host_hung: false }, T).0;
		}
		match Code {
			None => {
				St = step(St, Event::HostSpawnFailed, T).0;
			}
			Some(Code) => {
				let Pid = 100 + Cycles as u32;
				St = step(St, Event::HostStarted { pid: Pid }, T).0;
				if !matches!(Code, 1000) {
					St = step(St, Event::HostReady, T).0;
				}
				T += Uptime;
				St = step(St, Event::HostExited { pid: Pid, code: Code }, T).0;
			}
		}
	}
	(St, Cycles)

}

#[test]
fn a_host_that_exits_at_once_for_ever_ends_in_explorer_after_two_cycles() {
	for Code in [1, -1073741819, EXIT_RESTART, 1000 ] {
		let (Booted, _) = boot(facts(), 5000);
		let (St, Cycles) = run_cycles(Booted, 5000, 0, Some(Code));
		assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop), "code {Code}");
		assert_eq!(Cycles, 2, "code {Code}");
	}
}

#[test]
fn a_host_that_cannot_even_be_started_ends_in_explorer_after_two_attempts() {

	let (Booted, _) = boot(facts(), 5000);
	let (St, Cycles) = run_cycles(Booted, 5000, 0, None);
	assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop));
	assert_eq!(Cycles, 2);

}

#[test]
fn a_host_that_crashes_every_ten_seconds_is_stopped_by_the_minute_rule() {

	let (Booted, _) = boot(facts(), 0);
	let (St, Cycles) = run_cycles(Booted, 0, 10 * S, Some(1));
	assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop));
	assert_eq!(Cycles, 3);

}

#[test]
fn a_host_that_crashes_every_hundred_seconds_is_stopped_by_the_ten_minute_rule() {

	let (Booted, _) = boot(facts(), 0);
	let (St, Cycles) = run_cycles(Booted, 0, 100 * S, Some(1));
	assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop));
	assert_eq!(Cycles, 6);

}

#[test]
fn a_host_that_crashes_every_two_minutes_never_trips_a_rule_and_is_restarted_each_time() {

	let (St, _) = boot(facts(), 0);
	let mut St = St;
	let mut T = 0;
	for I in 0..20u32 {
		if let Phase::Backoff { delay: Delay, .. } = St.phase {
			T += Delay;
			St = step(St, Event::Tick { host_hung: false }, T).0;
		}
		St = step(St, Event::HostStarted { pid: 10 + I }, T).0;
		St = step(St, Event::HostReady, T).0;
		T += 120 * S;
		St = step(St, Event::HostExited { pid: 10 + I, code: 1 }, T).0;
		assert!(!matches!(St.phase, Phase::Fallback(_)), "cycle {I}");
	}

}

#[test]
fn a_host_that_exits_zero_is_not_a_request_to_leave() {

	assert_ne!(EXIT_LEAVE, 0);
	let (St, a) = step(up(0), Event::HostExited { pid: 7, code: 0 }, 60 * S);
	assert_eq!(fallback_reason(&St), None);
	assert!(!kinds(&a).contains(&ActionKind::ClearShellValue));
	assert_eq!(a, vec![Action::ClaimIdentity, Action::StartHost]);

}

#[test]
fn a_host_that_exits_zero_at_once_for_ever_ends_in_the_crash_loop_rule() {

	let mut St = with_phase(Phase::Launching);
	let mut T = 10 * S;
	let mut Ended = false;
	for I in 0..10 {
		St = step(St, Event::HostStarted { pid: 20 + I }, T).0;
		let (Next, _) = step(St, Event::HostExited { pid: 20 + I, code: 0 }, T + 100);
		St = Next;
		T += 200;
		if matches!(St.phase, Phase::Fallback(_)) {
			assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop));
			Ended = true;
			break;
		}
		if let Phase::Backoff { delay: Delay, .. } = St.phase {
			T += Delay;
			St = step(St, Event::Tick { host_hung: false }, T).0;
		}
	}
	assert!(Ended, "ten instant exits with code 0 must reach Explorer");

}

#[test]
fn explorer_already_the_shell_means_the_host_is_not_started() {

	let (St, a) = boot(Facts { explorer_is_shell: true, ..facts() }, 0);
	assert_eq!(St.phase, Phase::Done(Outcome::ExplorerHasShell));
	assert_eq!(a, vec![Action::Exit { code: 0 }]);
	let (St, _) = boot(Facts { explorer_is_shell: true, panic: true, ..facts() }, 0);
	assert_eq!(fallback_reason(&St), Some(Reason::Panic));
	let (St, _) = boot(Facts { explorer_is_shell: true, safe_mode: true, ..facts() }, 0);
	assert_eq!(fallback_reason(&St), Some(Reason::SafeMode));
	let (St, _) = boot(Facts { explorer_is_shell: true, shift_held: true, ..facts() }, 0);
	assert_eq!(fallback_reason(&St), Some(Reason::UserSkip));
	let Crashes = (1..=3).map(|I| Crash { at: 100 * S - I * S, uptime_ms: 10 * S }).collect();
	let (St, _) = boot(Facts { explorer_is_shell: true, crashes: Crashes, ..facts() }, 100 * S);
	assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop));

}

#[test]
fn a_backoff_does_not_freeze_when_the_clock_jumps_back() {

	let St = with_phase(Phase::Backoff { since: 10_000_000, delay: 3000 });
	let Now = 100;
	let (St, a) = step(St, Event::Tick { host_hung: false }, Now);
	assert!(a.is_empty());
	assert_eq!(St.phase, Phase::Backoff { since: Now, delay: 3000 }, "the timer is re-based to the new clock");
	assert_eq!(St.next_wake_ms(Now), Some(3000));
	let (St, a) = step(St, Event::Tick { host_hung: false }, Now + 3000);
	assert_eq!(a, vec![Action::ClaimIdentity, Action::StartHost]);
	assert_eq!(St.phase, Phase::Launching);

}

#[test]
fn the_runner_never_waits_longer_than_the_timer_even_before_the_machine_noticed_the_jump() {

	let St = with_phase(Phase::Backoff { since: 10_000_000, delay: 3000 });
	assert_eq!(St.next_wake_ms(100), Some(3000));
	let St = with_phase(Phase::Starting { pid: 1, since: 10_000_000 });
	assert_eq!(St.next_wake_ms(100), Some(READY_DEADLINE_MS));

}

#[test]
fn a_starting_host_gets_a_fresh_deadline_after_a_jump_back() {

	let (St, _) = boot(facts(), 10_000_000);
	let (St, _) = step(St, Event::HostStarted { pid: 1 }, 10_000_000);
	let (St, a) = step(St, Event::Tick { host_hung: false }, 500);
	assert!(a.is_empty());
	assert_eq!(St.phase, Phase::Starting { pid: 1, since: 500 });
	let (_, a) = step(St, Event::Tick { host_hung: false }, 500 + READY_DEADLINE_MS);
	assert_eq!(a[0], Action::KillHost);

}

#[test]
fn a_host_exit_after_a_jump_back_does_not_underflow_and_counts_as_a_fast_crash() {

	let (St, _) = step(running_state(7, 5_000_000, vec![]), Event::HostExited { pid: 7, code: 1 }, 1000);
	assert_eq!(St.crashes, vec![crash(1000, 0)]);

}

#[test]
fn crashes_stamped_in_the_future_are_pulled_back_so_they_cannot_hide() {

	let Now = 50_000_000;
	let Earlier = vec![crash(Now + 7_200_000, 10 * S), crash(Now + 7_200_100, 10 * S)];
	let (St, _) = step(running_state(7, Now - 10 * S, Earlier), Event::HostExited { pid: 7, code: 1 }, Now);
	assert_eq!(fallback_reason(&St), Some(Reason::CrashLoop));

}

#[test]
fn crashes_from_a_wildly_wrong_clock_are_thrown_away_at_boot() {

	let Now = 50_000_000;
	let mut Log = vec![crash(Now + FUTURE_TOLERANCE_MS + 1, 10 * S), crash(Now + FUTURE_TOLERANCE_MS, 10 * S), crash(Now - 1, 10 * S)];
	prune(&mut Log, Now);
	assert_eq!(Log, vec![crash(Now, 10 * S), crash(Now - 1, 10 * S)]);

}

#[test]
fn time_going_backwards_during_boot_is_harmless() {

	let (St, _) = boot(Facts { crashes: vec![crash(2_000_000, 10 * S)], ..facts() }, 1_000_000);
	assert_eq!(St.crashes, vec![crash(1_000_000, 10 * S)]);

}

#[test]
fn reasons_round_trip_and_only_two_leave_the_value() {

	let All = [Reason::SafeMode, Reason::UserSkip, Reason::Panic, Reason::SelfTestFailed, Reason::UserExit, Reason::Escape, Reason::CrashLoop];
	for R in All {
		assert_eq!(Reason::parse(R.as_str()), Some(R));
	}
	assert_eq!(Reason::parse("nonsense"), None);
	let Keepers: Vec<Reason> = All.into_iter().filter(|R| !R.deletes_value()).collect();
	assert_eq!(Keepers, vec![Reason::SafeMode, Reason::UserSkip]);

}

#[test]
fn every_action_describes_itself() {

	let Samples = [
		Action::ClaimIdentity,
		Action::StartHost,
		Action::SignalShellReady,
		Action::ReleaseIdentity,
		Action::ClearShellValue,
		Action::KillHost,
		Action::RestoreWorkAreas,
		Action::ShowTaskbar,
		Action::ProbeExplorer,
		Action::StartExplorer,
		Action::WaitExplorerUp { ms: 10_000 },
		Action::SelfTest,
		Action::WriteState(Persist::Crashes(vec![])),
		Action::ShowMessage(Message { value_left: true, explorer_down: false }),
		Action::Exit { code: 0 },
	];
	for a in Samples {
		assert!(!a.describe().is_empty());
	}

}

#[test]
fn host_exiting_to_another_host_before_or_after_ready_is_not_a_crash() {

	let (St, _) = boot(facts(), 0);
	let (St, _) = step(St, Event::HostStarted { pid: 9 }, 100);
	let (St, a) = step(St, Event::HostExited { pid: 9, code: EXIT_ANOTHER_HOST }, 200);
	assert_eq!(St.phase, Phase::Done(Outcome::AnotherHost));
	assert!(St.crashes.is_empty());
	assert_eq!(a, vec![Action::ReleaseIdentity, Action::Exit { code: 0 }]);

	let (St, a) = step(up(0), Event::HostExited { pid: 7, code: EXIT_ANOTHER_HOST }, 50);
	assert_eq!(St.phase, Phase::Done(Outcome::AnotherHost));
	assert!(St.crashes.is_empty());
	assert_eq!(a, vec![Action::ReleaseIdentity, Action::Exit { code: 0 }]);

}

#[test]
fn a_second_guard_in_the_same_session_exits_quietly_without_starting_a_host() {

	let (St, a) = boot(
		Facts { another_guard: true, pending_restore: true, build_changed: true, crashes: vec![crash(0, 100), crash(100, 100)], ..facts() },
		200,
	);
	assert_eq!(St.phase, Phase::Done(Outcome::AnotherGuard));
	assert_eq!(a, vec![Action::Exit { code: 0 }]);

	let (St, _) = boot(Facts { panic: true, another_guard: true, ..facts() }, 200);
	assert_eq!(fallback_reason(&St), Some(Reason::Panic));

}

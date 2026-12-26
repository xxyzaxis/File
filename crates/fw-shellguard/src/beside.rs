use crate::sys::{HostLink, PidWait, Sys};
use crate::tbmodel;

pub const RETRIES: u8 = 5;
pub const RETRY_MS: u64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskbarResult {
	Shown,
	NoneFound,
	Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BState {
	Init,
	Watching,
	Showing { attempt: u8 },
	Retrying { attempt: u8, last_failed: bool },
	Clearing { code: i32 },
	Done { code: i32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BEvent {
	Boot { host_alive: bool },
	HostGone,
	Taskbar(TaskbarResult),
	Delayed,
	PendingCleared,
	SessionEnding,
	Told,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BAction {
	ShowTaskbar,
	Delay { ms: u64 },
	ClearPending,
	Exit { code: i32 },
}

impl BAction {
	pub fn describe(&self) -> String {
		match self {
			BAction::ShowTaskbar => "show the Windows taskbar again".into(),
			BAction::Delay { ms: Ms } => format!("wait {Ms} ms (Explorer may be restarting)"),
			BAction::ClearPending => "restore the saved work areas and clear pending_restore in the state file".into(),
			BAction::Exit { code: Code } => format!("exit with code {Code}"),
		}
	}
}

pub fn step(St: BState, Ev: BEvent) -> (BState, Vec<BAction>) {

	use BAction as A;
	use BState as S;
	match (St, Ev) {
		(S::Done { code: Code }, _) => (S::Done { code: Code }, vec![]),
		(_, BEvent::SessionEnding) => (S::Done { code: 0 }, vec![A::Exit { code: 0 }]),
		(S::Watching, BEvent::Told) => (S::Done { code: 0 }, vec![A::Exit { code: 0 }]),
		(S::Init, BEvent::Boot { host_alive: true }) => (S::Watching, vec![]),
		(S::Init, BEvent::Boot { host_alive: false }) | (S::Watching, BEvent::HostGone) => (S::Showing { attempt: 1 }, vec![A::ShowTaskbar]),
		(S::Showing { attempt: Attempt }, BEvent::Taskbar(R)) => match R {
			TaskbarResult::Shown => (S::Clearing { code: 0 }, vec![A::ClearPending]),
			_ if Attempt < RETRIES => (S::Retrying { attempt: Attempt, last_failed: R == TaskbarResult::Failed }, vec![A::Delay { ms: RETRY_MS }]),
			TaskbarResult::NoneFound => (S::Clearing { code: 0 }, vec![A::ClearPending]),
			TaskbarResult::Failed => (S::Done { code: 1 }, vec![A::Exit { code: 1 }]),
		},
		(S::Retrying { attempt: Attempt, .. }, BEvent::Delayed) => (S::Showing { attempt: Attempt + 1 }, vec![A::ShowTaskbar]),
		(S::Clearing { code: Code }, BEvent::PendingCleared) => (S::Done { code: Code }, vec![A::Exit { code: Code }]),
		(St, _) => (St, vec![]),
	}

}

pub const EXIT_NOT_ARMED: i32 = 3;
pub const EXIT_NOT_CONFIRMED: i32 = 4;

pub fn run_beside(Sys: &mut Sys, Pid: u32, Log: &mut dyn FnMut(&str)) -> i32 {
	run_beside_linked(Sys, None, Pid, Log)
}

fn restore_now(Sys: &mut Sys, Rec: &tbmodel::HideRecord, Log: &mut dyn FnMut(&str)) -> bool {

	match Sys.taskbar.show_recorded(Rec) {
		Ok(N) => Log(&format!("beside-guard: {N} recorded window(s) are visible")),
		Err(E) => {
			Log(&format!("beside-guard: the recorded windows were not all shown: {E}"));
			return false;
		}
	}
	clear_pending(Sys, Log);
	true

}

fn release_taskbar_autohide(Log: &mut dyn FnMut(&str)) {

	let Ok(Me) = std::env::current_exe() else { return };
	let Some(Dir) = Me.parent() else { return };
	let Exe = Dir.join("foldwick.exe");
	if !Exe.is_file() {
		return;
	}
	match std::process::Command::new(&Exe).arg("--release-taskbar-autohide").status() {
		Ok(s) if s.success() => Log("beside-guard: asked foldwick to restore taskbar auto-hide"),
		Ok(s) => Log(&format!("beside-guard: foldwick --release-taskbar-autohide exited with {s}")),
		Err(E) => Log(&format!("beside-guard: could not start foldwick to restore taskbar auto-hide: {E}")),
	}

}

fn clear_pending(Sys: &mut Sys, Log: &mut dyn FnMut(&str)) {

	let F = Sys.store.load();
	let mut Restored = true;
	if F.pending_restore()
		&& let Err(E) = Sys.workarea.restore(&F.original_work_areas())
	{
		Log(&format!("beside-guard: work areas not restored: {E}"));
		Restored = false;
	}
	if Restored {
		let mut F = Sys.store.load();
		F.set_pending_restore(false);
		F.clear_hidden_taskbar();
		if let Err(E) = Sys.store.save(&F) {
			Log(&format!("beside-guard: state file: {E}"));
		}
	}
	release_taskbar_autohide(Log);

}

fn undo_stale_record(Sys: &mut Sys, HostPid: u32, Log: &mut dyn FnMut(&str)) {

	let F = Sys.store.load();
	let Some(Rec) = F.hidden_taskbar() else { return };
	let Start = Sys.procs.start_time(HostPid);
	if !tbmodel::is_stale(&Rec, HostPid, Start) {
		return;
	}
	Log("beside-guard: a record of hidden windows from an earlier host was found; showing them first");
	restore_now(Sys, &Rec, Log);

}

pub fn run_beside_linked(Sys: &mut Sys, mut Link: Option<&mut dyn HostLink>, Pid: u32, Log: &mut dyn FnMut(&str)) -> i32 {

	if let Some(L) = Link.as_deref_mut()
		&& let Err(E) = L.arm()
	{
		Log(&format!("beside-guard: the host's events could not be opened: {E}"));
		return EXIT_NOT_ARMED;
	}
	let Alive = Sys.procs.wait_pid(Pid, 0, Some(0)) != PidWait::Gone;
	Log(&format!("beside-guard: host pid {Pid} alive at start: {Alive}"));
	if Alive {
		undo_stale_record(Sys, Pid, Log);
		if let Some(L) = Link.as_deref_mut()
			&& let Err(E) = L.confirm_ready()
		{
			Log(&format!("beside-guard: could not say that it is armed: {E}"));
			return EXIT_NOT_CONFIRMED;
		}
		Log("beside-guard: armed");
	}
	let Done = Link.as_deref().map_or(0, |L| L.done_waitable());
	let mut State = BState::Init;
	let mut Pending = std::collections::VecDeque::from([BEvent::Boot { host_alive: Alive }]);
	loop {
		while let Some(Ev) = Pending.pop_front() {
			let (Next, Actions) = step(State, Ev);
			State = Next;
			for a in Actions {
				Log(&format!("beside-guard: {}", a.describe()));
				match a {
					BAction::ShowTaskbar => {
						let F = Sys.store.load();
						let Shown = match F.hidden_taskbar() {
							Some(Rec) => Sys.taskbar.show_recorded(&Rec),
							None => Sys.taskbar.show_windows_taskbar(),
						};
						let R = match Shown {
							Ok(0) => TaskbarResult::NoneFound,
							Ok(_) => TaskbarResult::Shown,
							Err(E) => {
								Log(&format!("beside-guard: showing the taskbar failed: {E}"));
								TaskbarResult::Failed
							}
						};
						Pending.push_back(BEvent::Taskbar(R));
					}
					BAction::Delay { ms: Ms } => {
						let _ = Sys.procs.wait_pid(0, 0, Some(Ms));
						Pending.push_back(BEvent::Delayed);
					}
					BAction::ClearPending => {
						clear_pending(Sys, Log);
						Pending.push_back(BEvent::PendingCleared);
					}
					BAction::Exit { code: Code } => return Code,
				}
			}
		}
		if let BState::Done { code: Code } = State {
			return Code;
		}
		let Woke = Sys.procs.wait_pid(Pid, Done, None);
		if Sys.session.session_ending() {
			Pending.push_back(BEvent::SessionEnding);
		} else if Woke == PidWait::Extra && Done != 0 {
			Pending.push_back(BEvent::Told);
		} else {
			Pending.push_back(BEvent::HostGone);
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use BAction as A;
	use BState as S;

	#[test]
	fn host_alive_means_watch_and_nothing_else() {

		let (s, a) = step(S::Init, BEvent::Boot { host_alive: true });
		assert_eq!((s, a), (S::Watching, vec![]));

	}

	#[test]
	fn host_already_dead_at_start_shows_the_taskbar_at_once() {

		let (s, a) = step(S::Init, BEvent::Boot { host_alive: false });
		assert_eq!((s, a), (S::Showing { attempt: 1 }, vec![A::ShowTaskbar]));

	}

	#[test]
	fn host_death_shows_then_clears_the_flag_then_exits_zero() {

		let (s, a) = step(S::Watching, BEvent::HostGone);
		assert_eq!(a, vec![A::ShowTaskbar]);
		let (s, a) = step(s, BEvent::Taskbar(TaskbarResult::Shown));
		assert_eq!(a, vec![A::ClearPending]);
		let (s, a) = step(s, BEvent::PendingCleared);
		assert_eq!((s, a), (S::Done { code: 0 }, vec![A::Exit { code: 0 }]));

	}

	#[test]
	fn explorer_restarting_is_retried_with_a_pause_then_gives_up() {

		let mut s = S::Showing { attempt: 1 };
		for Attempt in 1..RETRIES {
			let (N, a) = step(s, BEvent::Taskbar(TaskbarResult::Failed));
			assert_eq!(a, vec![A::Delay { ms: RETRY_MS }], "attempt {Attempt}");
			let (N, a) = step(N, BEvent::Delayed);
			assert_eq!(a, vec![A::ShowTaskbar]);
			s = N;
		}
		assert_eq!(s, S::Showing { attempt: RETRIES });
		let (s, a) = step(s, BEvent::Taskbar(TaskbarResult::Failed));
		assert_eq!((s, a), (S::Done { code: 1 }, vec![A::Exit { code: 1 }]));

	}

	#[test]
	fn no_taskbar_found_after_all_tries_is_a_clean_finish() {

		let (s, a) = step(S::Showing { attempt: RETRIES }, BEvent::Taskbar(TaskbarResult::NoneFound));
		assert_eq!((s, a), (S::Clearing { code: 0 }, vec![A::ClearPending]));

	}

	#[test]
	fn a_taskbar_that_appears_on_a_retry_ends_it() {

		let (s, _) = step(S::Showing { attempt: 1 }, BEvent::Taskbar(TaskbarResult::NoneFound));
		let (s, _) = step(s, BEvent::Delayed);
		let (_, a) = step(s, BEvent::Taskbar(TaskbarResult::Shown));
		assert_eq!(a, vec![A::ClearPending]);

	}

	#[test]
	fn session_end_exits_without_touching_anything_from_any_state() {
		for s in [S::Init, S::Watching, S::Showing { attempt: 2 }, S::Retrying { attempt: 2, last_failed: true }, S::Clearing { code: 0 }] {
			let (N, a) = step(s, BEvent::SessionEnding);
			assert_eq!((N, a), (S::Done { code: 0 }, vec![A::Exit { code: 0 }]));
		}
	}

	#[test]
	fn done_is_final_and_stale_events_are_ignored() {

		assert_eq!(step(S::Done { code: 1 }, BEvent::HostGone), (S::Done { code: 1 }, vec![]));
		assert_eq!(step(S::Watching, BEvent::Delayed), (S::Watching, vec![]));
		assert_eq!(step(S::Watching, BEvent::PendingCleared), (S::Watching, vec![]));

	}
}

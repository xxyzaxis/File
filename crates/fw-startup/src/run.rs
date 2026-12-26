use std::cell::RefCell;
use std::collections::HashSet;

use super::model::{Source, StartupEntry};
use super::plan::{DeleteWhen, Plan, SkipReason, Step, clean};

pub struct LaunchRequest<'a> {
	pub entry: &'a StartupEntry,
	pub wait_exit_ms: Option<u32>,
	pub stop: &'a dyn Fn() -> bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchOutcome {
	Started,
	Exited(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchError {
	Failed(String),
	TimedOut,
	Interrupted,
}

pub trait Launcher {
	fn launch(&mut self, Req: &LaunchRequest) -> Result<LaunchOutcome, LaunchError>;

	fn already_running(&mut self, _entry: &StartupEntry) -> bool {
		false
	}
}

pub trait RunOnceStore {
	fn delete(&mut self, Source: Source, Name: &str) -> Result<(), String>;
}

pub trait Pacer {
	fn wait(&mut self, Ms: u32);
	fn wait_shell_ready(&mut self, LimitMs: u32) -> bool;
	fn stop_requested(&mut self) -> bool {
		false
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
	Skipped(SkipReason),
	Launched,
	LaunchedAndEnded(u32),
	LaunchFailed(String),
	LaunchTimedOut,
	LaunchInterrupted,
	NotLaunchedDeleteFailed,
	Deleted(DeleteWhen),
	DeleteFailed(DeleteWhen, String),
	ShellReady(bool),
	BadIndex,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
	pub entry: Option<usize>,
	pub outcome: Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RunReport {
	pub records: Vec<Record>,
	pub stopped_early: bool,
}

impl RunReport {
	pub fn launched(&self) -> usize {
		self.records.iter().filter(|R| matches!(R.outcome, Outcome::Launched | Outcome::LaunchedAndEnded(_))).count()
	}
	pub fn failed(&self) -> usize {
		self.records.iter().filter(|R| matches!(R.outcome, Outcome::LaunchFailed(_) | Outcome::LaunchTimedOut | Outcome::NotLaunchedDeleteFailed)).count()
	}

	pub fn log_lines(&self, Entries: &[StartupEntry]) -> Vec<String> {
		self.records
			.iter()
			.map(|R| {
				let Who = R.entry.and_then(|I| Entries.get(I)).map(|E| format!("{} #{} {}", E.source.label(), E.ordinal, clean(&E.name))).unwrap_or_else(|| "-".into());
				let What = match &R.outcome {
					Outcome::Skipped(Reason) => format!("skipped: {}", Reason.short()),
					Outcome::Launched => "launched".into(),
					Outcome::LaunchedAndEnded(Code) => format!("launched, ended with {Code}"),
					Outcome::LaunchFailed(Why) => format!("launch failed: {Why}"),
					Outcome::LaunchTimedOut => "launched, did not end in time".into(),
					Outcome::LaunchInterrupted => "launched, the wait for its end was stopped".into(),
					Outcome::NotLaunchedDeleteFailed => "not launched: its RunOnce value could not be deleted".into(),
					Outcome::Deleted(DeleteWhen::BeforeLaunch) => "RunOnce value deleted before launch".into(),
					Outcome::Deleted(DeleteWhen::AfterRun) => "RunOnce value deleted after the run".into(),
					Outcome::DeleteFailed(_, Why) => format!("RunOnce value not deleted: {Why}"),
					Outcome::ShellReady(true) => "shell ready".into(),
					Outcome::ShellReady(false) => "shell not ready in time, going on".into(),
					Outcome::BadIndex => "step names an entry that is not in the list".into(),
				};
				format!("{Who}: {What}")
			})
			.collect()
	}
}

pub trait SessionMarker {
	fn already_ran(&self) -> bool;
	fn mark_ran(&mut self);
}

pub fn run_session(
	Entries: &[StartupEntry],
	plan: &Plan,
	Launcher: &mut dyn Launcher,
	Store: &mut dyn RunOnceStore,
	Pacer: &mut dyn Pacer,
	Marker: &mut dyn SessionMarker,
) -> Option<RunReport> {

	if Marker.already_ran() {
		return None;
	}
	let Report = run_all(Entries, plan, Launcher, Store, Pacer);
	if !Report.stopped_early {
		Marker.mark_ran();
	}
	Some(Report)

}

pub fn run_all(Entries: &[StartupEntry], plan: &Plan, Launcher: &mut dyn Launcher, Store: &mut dyn RunOnceStore, Pacer: &mut dyn Pacer) -> RunReport {

	let mut Report = RunReport::default();
	let mut Blocked: HashSet<usize> = HashSet::new();
	let mut Ended: HashSet<usize> = HashSet::new();
	let Pacer = RefCell::new(Pacer);
	let mut Push = |Entry: Option<usize>, Outcome: Outcome| Report.records.push(Record { entry: Entry, outcome: Outcome });
	let mut Stopped = false;
	let mut Owed = false;
	for step in &plan.steps {
		if !Owed && Pacer.borrow_mut().stop_requested() {
			Stopped = true;
			break;
		}
		Owed = false;
		match *step {
			Step::WaitShellReady { limit_ms: LimitMs } => {
				let Ready = Pacer.borrow_mut().wait_shell_ready(LimitMs);
				Push(None, Outcome::ShellReady(Ready));
			}
			Step::Wait { ms: Ms } => Pacer.borrow_mut().wait(Ms),
			Step::Skip { entry: Entry, reason: Reason } => Push(Some(Entry), Outcome::Skipped(Reason)),
			Step::DeleteRunOnce { entry: Entry, when: When } => {
				let Some(E) = Entries.get(Entry) else {
					Push(Some(Entry), Outcome::BadIndex);
					continue;
				};
				if When == DeleteWhen::AfterRun && !Ended.contains(&Entry) {
					continue;
				}
				match Store.delete(E.source, &E.name) {
					Ok(()) => {
						Push(Some(Entry), Outcome::Deleted(When));
						Owed = When == DeleteWhen::BeforeLaunch;
					}
					Err(Why) => {
						if When == DeleteWhen::BeforeLaunch {
							Blocked.insert(Entry);
						}
						Push(Some(Entry), Outcome::DeleteFailed(When, Why));
					}
				}
			}
			Step::Launch { entry: Entry, wait_exit_ms: WaitExitMs, recheck_running: RecheckRunning, .. } => {
				let Some(E) = Entries.get(Entry) else {
					Push(Some(Entry), Outcome::BadIndex);
					continue;
				};
				if Blocked.contains(&Entry) {
					Push(Some(Entry), Outcome::NotLaunchedDeleteFailed);
					continue;
				}
				if RecheckRunning && Launcher.already_running(E) {
					Push(Some(Entry), Outcome::Skipped(SkipReason::AlreadyRunning));
					continue;
				}
				let Stop = || Pacer.borrow_mut().stop_requested();
				match Launcher.launch(&LaunchRequest { entry: E, wait_exit_ms: WaitExitMs, stop: &Stop }) {
					Ok(LaunchOutcome::Started) => Push(Some(Entry), Outcome::Launched),
					Ok(LaunchOutcome::Exited(Code)) => {
						Ended.insert(Entry);
						Owed = true;
						Push(Some(Entry), Outcome::LaunchedAndEnded(Code));
					}
					Err(LaunchError::TimedOut) => Push(Some(Entry), Outcome::LaunchTimedOut),
					Err(LaunchError::Interrupted) => Push(Some(Entry), Outcome::LaunchInterrupted),
					Err(LaunchError::Failed(Why)) => Push(Some(Entry), Outcome::LaunchFailed(Why)),
				}
			}
		}
	}
	Report.stopped_early = Stopped;
	Report

}

#[cfg(test)]
mod tests {
	use super::super::model::{Presence, Running};
	use super::super::plan::{PlanOptions, build, test_entry};
	use super::*;
	use Source::*;

	#[derive(Default)]
	struct FakeLauncher {
		started: Vec<String>,
		fail: HashSet<String>,
		time_out: HashSet<String>,
		exits: bool,
		asked_to_wait: Vec<(String, Option<u32>)>,
		running_now: HashSet<String>,
		waits_until_stopped: HashSet<String>,
		rechecked: Vec<String>,
	}

	impl Launcher for FakeLauncher {
		fn already_running(&mut self, Entry: &StartupEntry) -> bool {

			self.rechecked.push(Entry.name.clone());
			self.running_now.contains(&Entry.name)

		}
		fn launch(&mut self, Req: &LaunchRequest) -> Result<LaunchOutcome, LaunchError> {

			self.asked_to_wait.push((Req.entry.name.clone(), Req.wait_exit_ms));
			if self.fail.contains(&Req.entry.name) {
				return Err(LaunchError::Failed("no".into()));
			}
			self.started.push(Req.entry.name.clone());
			if self.waits_until_stopped.contains(&Req.entry.name) {
				return if (Req.stop)() { Err(LaunchError::Interrupted) } else { Err(LaunchError::TimedOut) };
			}
			if self.time_out.contains(&Req.entry.name) {
				return Err(LaunchError::TimedOut);
			}
			Ok(if Req.wait_exit_ms.is_some() && self.exits { LaunchOutcome::Exited(0) } else { LaunchOutcome::Started })

		}
	}

	#[derive(Default)]
	struct FakeStore {
		deleted: Vec<(Source, String)>,
		refuse: HashSet<String>,
	}

	impl RunOnceStore for FakeStore {
		fn delete(&mut self, Source: Source, Name: &str) -> Result<(), String> {

			if self.refuse.contains(Name) {
				return Err("access denied".into());
			}
			self.deleted.push((Source, Name.to_string()));
			Ok(())

		}
	}

	#[derive(Default)]
	struct FakePacer {
		waits: Vec<u32>,
		ready_asked: Vec<u32>,
		ready: bool,
		stop_after: Option<usize>,
		calls: usize,
	}

	impl Pacer for FakePacer {
		fn wait(&mut self, Ms: u32) {
			self.waits.push(Ms);
		}
		fn wait_shell_ready(&mut self, LimitMs: u32) -> bool {

			self.ready_asked.push(LimitMs);
			self.ready

		}
		fn stop_requested(&mut self) -> bool {

			self.calls += 1;
			self.stop_after.is_some_and(|N| self.calls > N)

		}
	}

	fn list() -> Vec<StartupEntry> {
		vec![
			test_entry(RunMachine, 1, "a", r"C:\a.exe", ""),
			test_entry(RunUser, 1, "off", r"C:\off.exe", ""),
			test_entry(RunUser, 2, "b", r"C:\b.exe", ""),
			test_entry(RunOnceUser, 1, "once", r"C:\once.exe", ""),
			test_entry(RunOnceUser, 2, "!after", r"C:\after.exe", ""),
		]
	}

	#[test]
	fn a_run_starts_the_entries_in_order_waits_where_the_plan_says_and_deletes_runonce_values() {

		let mut l = list();
		l[1].approval = super::super::model::Approval::Disabled { since: None };
		let plan = build(&l, &PlanOptions::default());
		let (mut Launcher, mut Store, mut Pacer) = (FakeLauncher { exits: true, ..Default::default() }, FakeStore::default(), FakePacer { ready: true, ..Default::default() });
		let Report = run_all(&l, &plan, &mut Launcher, &mut Store, &mut Pacer);
		assert_eq!(Launcher.started, vec!["a", "b", "once", "!after"]);
		assert_eq!(Store.deleted, vec![(RunOnceUser, "once".to_string()), (RunOnceUser, "!after".to_string())], "the stored names, prefixes and all");
		assert_eq!(Pacer.ready_asked, vec![30_000]);
		assert_eq!(Pacer.waits, vec![2_000, 500, 500, 500]);
		assert_eq!(Launcher.asked_to_wait.iter().find(|(n, _)| n == "!after").unwrap().1, Some(60_000));
		assert_eq!(Launcher.asked_to_wait.iter().find(|(n, _)| n == "a").unwrap().1, None);
		assert_eq!(Report.launched(), 4);
		assert_eq!(Report.failed(), 0);
		assert!(!Report.stopped_early);
		assert!(Report.records.iter().any(|r| r.entry == Some(1) && r.outcome == Outcome::Skipped(SkipReason::Disabled)));

	}

	#[test]
	fn the_order_of_delete_and_launch_is_the_plans() {

		use std::cell::RefCell;
		use std::rc::Rc;
		let Log: Rc<RefCell<Vec<String>>> = Rc::default();
		struct L(Rc<RefCell<Vec<String>>>);
		struct S(Rc<RefCell<Vec<String>>>);
		impl Launcher for L {
			fn launch(&mut self, Req: &LaunchRequest) -> Result<LaunchOutcome, LaunchError> {

				self.0.borrow_mut().push(format!("launch {}", Req.entry.name));
				Ok(if Req.wait_exit_ms.is_some() { LaunchOutcome::Exited(3) } else { LaunchOutcome::Started })

			}
		}
		impl RunOnceStore for S {
			fn delete(&mut self, _: Source, Name: &str) -> Result<(), String> {

				self.0.borrow_mut().push(format!("delete {Name}"));
				Ok(())

			}
		}
		let l = vec![test_entry(RunOnceUser, 1, "once", r"C:\o.exe", ""), test_entry(RunOnceUser, 2, "!late", r"C:\l.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		run_all(&l, &plan, &mut L(Log.clone()), &mut S(Log.clone()), &mut FakePacer { ready: true, ..Default::default() });
		assert_eq!(*Log.borrow(), vec!["delete once", "launch once", "launch !late", "delete !late"]);

	}

	#[test]
	fn a_runonce_value_that_cannot_be_deleted_first_is_not_started() {

		let l = vec![test_entry(RunOnceUser, 1, "once", r"C:\o.exe", ""), test_entry(RunUser, 1, "b", r"C:\b.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Store = FakeStore { refuse: ["once".to_string()].into(), ..Default::default() };
		let mut Launcher = FakeLauncher::default();
		let Report = run_all(&l, &plan, &mut Launcher, &mut Store, &mut FakePacer { ready: true, ..Default::default() });
		assert_eq!(Launcher.started, vec!["b"]);
		assert!(Report.records.iter().any(|r| r.entry == Some(0) && r.outcome == Outcome::NotLaunchedDeleteFailed));
		assert!(Report.records.iter().any(|r| matches!(r.outcome, Outcome::DeleteFailed(DeleteWhen::BeforeLaunch, _))));
		assert_eq!(Report.failed(), 1);

	}

	#[test]
	fn a_delete_after_is_done_only_when_the_command_ran_to_its_end() {

		let l = vec![test_entry(RunOnceUser, 1, "!timeout", r"C:\t.exe", ""), test_entry(RunOnceUser, 2, "!fail", r"C:\f.exe", ""), test_entry(RunOnceUser, 3, "!ok", r"C:\k.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Launcher = FakeLauncher { exits: true, time_out: ["!timeout".to_string()].into(), fail: ["!fail".to_string()].into(), ..Default::default() };
		let mut Store = FakeStore::default();
		let Report = run_all(&l, &plan, &mut Launcher, &mut Store, &mut FakePacer { ready: true, ..Default::default() });
		assert_eq!(Store.deleted, vec![(RunOnceUser, "!ok".to_string())], "the others stay for the next sign-in");
		assert!(Report.records.iter().any(|r| r.outcome == Outcome::LaunchTimedOut));
		assert!(Report.records.iter().any(|r| matches!(r.outcome, Outcome::LaunchFailed(_))));
		assert_eq!(Report.failed(), 2);

	}

	#[test]
	fn a_launch_that_fails_does_not_stop_the_run() {

		let l = vec![test_entry(RunUser, 1, "a", r"C:\a.exe", ""), test_entry(RunUser, 2, "b", r"C:\b.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Launcher = FakeLauncher { fail: ["a".to_string()].into(), ..Default::default() };
		let Report = run_all(&l, &plan, &mut Launcher, &mut FakeStore::default(), &mut FakePacer { ready: true, ..Default::default() });
		assert_eq!(Launcher.started, vec!["b"]);
		assert_eq!((Report.launched(), Report.failed()), (1, 1));

	}

	#[test]
	fn a_shell_that_is_not_ready_in_time_is_logged_and_the_run_goes_on() {

		let l = vec![test_entry(RunUser, 1, "a", r"C:\a.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Launcher = FakeLauncher::default();
		let Report = run_all(&l, &plan, &mut Launcher, &mut FakeStore::default(), &mut FakePacer { ready: false, ..Default::default() });
		assert_eq!(Launcher.started, vec!["a"]);
		assert!(Report.records.iter().any(|r| r.outcome == Outcome::ShellReady(false)));
		let Lines = Report.log_lines(&l);
		assert!(Lines.iter().any(|x| x == "-: shell not ready in time, going on"), "{Lines:?}");
		assert!(Lines.iter().any(|x| x == "HKCU Run #1 a: launched"), "{Lines:?}");

	}

	#[test]
	fn a_stop_request_ends_the_run_between_steps() {

		let l = vec![test_entry(RunUser, 1, "a", r"C:\a.exe", ""), test_entry(RunUser, 2, "b", r"C:\b.exe", ""), test_entry(RunUser, 3, "c", r"C:\c.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Pacer = FakePacer { ready: true, stop_after: Some(4), ..Default::default() };
		let mut Launcher = FakeLauncher::default();
		let Report = run_all(&l, &plan, &mut Launcher, &mut FakeStore::default(), &mut Pacer);
		assert_eq!(Launcher.started, vec!["a"]);
		assert!(Report.stopped_early);

	}

	#[test]
	fn a_stop_request_between_the_delete_of_a_runonce_value_and_its_launch_does_not_lose_the_job() {

		let l = vec![test_entry(RunOnceUser, 1, "once", r"C:\o.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Pacer = FakePacer { ready: true, stop_after: Some(3), ..Default::default() };
		let (mut Launcher, mut Store) = (FakeLauncher::default(), FakeStore::default());
		run_all(&l, &plan, &mut Launcher, &mut Store, &mut Pacer);
		assert_eq!(Store.deleted, vec![(RunOnceUser, "once".to_string())]);
		assert_eq!(Launcher.started, vec!["once"], "a value that was deleted is started: it will not be there at the next sign-in");

	}

	#[test]
	fn a_stop_request_between_a_launch_that_ended_and_its_delete_after_still_deletes() {

		let l = vec![test_entry(RunOnceUser, 1, "!job", r"C:\j.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Pacer = FakePacer { ready: true, stop_after: Some(3), ..Default::default() };
		let (mut Launcher, mut Store) = (FakeLauncher { exits: true, ..Default::default() }, FakeStore::default());
		run_all(&l, &plan, &mut Launcher, &mut Store, &mut Pacer);
		assert_eq!(Launcher.started, vec!["!job"]);
		assert_eq!(Store.deleted, vec![(RunOnceUser, "!job".to_string())], "the job ran to its end, so its value goes");

	}

	#[test]
	fn a_stop_request_after_a_pair_ends_the_run() {

		let l = vec![test_entry(RunOnceUser, 1, "once", r"C:\o.exe", ""), test_entry(RunUser, 1, "b", r"C:\b.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Pacer = FakePacer { ready: true, stop_after: Some(3), ..Default::default() };
		let mut Launcher = FakeLauncher::default();
		let Report = run_all(&l, &plan, &mut Launcher, &mut FakeStore::default(), &mut Pacer);
		assert_eq!(Launcher.started, vec!["once"], "the pair is finished, nothing after it starts");
		assert!(Report.stopped_early);

	}

	#[test]
	fn a_wait_for_a_bang_job_ends_when_the_host_asks_to_stop_and_the_value_stays() {

		let l = vec![test_entry(RunOnceUser, 1, "!hung", r"C:\h.exe", ""), test_entry(RunOnceUser, 2, "!hung2", r"C:\h2.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Pacer = FakePacer { ready: true, stop_after: Some(3), ..Default::default() };
		let mut Launcher = FakeLauncher { waits_until_stopped: ["!hung".to_string(), "!hung2".to_string()].into(), ..Default::default() };
		let mut Store = FakeStore::default();
		let Report = run_all(&l, &plan, &mut Launcher, &mut Store, &mut Pacer);
		assert!(Report.records.iter().any(|r| r.outcome == Outcome::LaunchInterrupted));
		assert!(Store.deleted.is_empty(), "a job that did not end keeps its value");
		assert_eq!(Launcher.started, vec!["!hung"], "and the next job does not start");
		assert!(Report.stopped_early);
		assert_eq!(Report.failed(), 0, "a stop is not a failure");
		assert!(Report.log_lines(&l).iter().any(|x| x.ends_with("launched, the wait for its end was stopped")));

	}

	#[test]
	fn an_entry_that_runs_by_the_time_its_turn_comes_is_skipped_and_one_that_was_known_to_run_is_not_asked_about() {

		let l = vec![test_entry(RunUser, 1, "late", r"C:\late.exe", ""), test_entry(RunUser, 2, "calm", r"C:\calm.exe", ""), test_entry(RunOnceUser, 1, "job", r"C:\job.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Launcher = FakeLauncher { running_now: ["late".to_string(), "job".to_string()].into(), ..Default::default() };
		let Report = run_all(&l, &plan, &mut Launcher, &mut FakeStore::default(), &mut FakePacer { ready: true, ..Default::default() });
		assert_eq!(Launcher.rechecked, vec!["late", "calm"], "a RunOnce job is not a program that should stay up: not asked");
		assert!(Report.records.iter().any(|r| r.entry == Some(0) && r.outcome == Outcome::Skipped(SkipReason::AlreadyRunning)));
		assert_eq!(Launcher.started, vec!["calm", "job"]);
		let plan = build(&l, &PlanOptions { skip_running: false, ..Default::default() });
		let mut Launcher = FakeLauncher { running_now: ["late".to_string()].into(), ..Default::default() };
		run_all(&l, &plan, &mut Launcher, &mut FakeStore::default(), &mut FakePacer { ready: true, ..Default::default() });
		assert!(Launcher.rechecked.is_empty());
		assert_eq!(Launcher.started.len(), 3);

	}

	#[derive(Default)]
	struct FakeMarker {
		ran: bool,
		marks: usize,
	}

	impl SessionMarker for FakeMarker {
		fn already_ran(&self) -> bool {
			self.ran
		}
		fn mark_ran(&mut self) {

			self.ran = true;
			self.marks += 1;

		}
	}

	#[test]
	fn a_second_run_in_the_same_sign_in_starts_nothing() {

		let l = vec![test_entry(RunUser, 1, "a", r"C:\a.exe", ""), test_entry(RunOnceUser, 1, "once", r"C:\o.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Marker = FakeMarker::default();
		let mut Launcher = FakeLauncher::default();
		let mut Store = FakeStore::default();
		let First = run_session(&l, &plan, &mut Launcher, &mut Store, &mut FakePacer { ready: true, ..Default::default() }, &mut Marker);
		assert_eq!(First.unwrap().launched(), 2);
		assert_eq!(Marker.marks, 1);
		let Again = run_session(&l, &plan, &mut Launcher, &mut Store, &mut FakePacer { ready: true, ..Default::default() }, &mut Marker);
		assert!(Again.is_none());
		assert_eq!(Launcher.started, vec!["a", "once"]);
		assert_eq!(Store.deleted.len(), 1, "and nothing is deleted a second time");

	}

	#[test]
	fn a_run_that_was_stopped_is_not_marked_as_done() {

		let l = vec![test_entry(RunUser, 1, "a", r"C:\a.exe", ""), test_entry(RunUser, 2, "b", r"C:\b.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let mut Marker = FakeMarker::default();
		let mut Launcher = FakeLauncher::default();
		let Stopped = run_session(&l, &plan, &mut Launcher, &mut FakeStore::default(), &mut FakePacer { ready: true, stop_after: Some(3), ..Default::default() }, &mut Marker);
		assert!(Stopped.unwrap().stopped_early);
		assert!(!Marker.ran);
		let mut Again = l.clone();
		Again[0].running = Running::Yes;
		let plan = build(&Again, &PlanOptions::default());
		let mut Launcher = FakeLauncher::default();
		let Report = run_session(&Again, &plan, &mut Launcher, &mut FakeStore::default(), &mut FakePacer { ready: true, ..Default::default() }, &mut Marker).unwrap();
		assert_eq!(Launcher.started, vec!["b"]);
		assert!(!Report.stopped_early && Marker.ran);

	}

	#[test]
	fn log_lines_hold_one_line_per_record_whatever_a_value_name_holds() {

		let l = vec![test_entry(RunUser, 1, "bad\nname\u{7}", r"C:\a.exe", "")];
		let plan = build(&l, &PlanOptions::default());
		let Report = run_all(&l, &plan, &mut FakeLauncher::default(), &mut FakeStore::default(), &mut FakePacer { ready: true, ..Default::default() });
		let Lines = Report.log_lines(&l);
		assert!(Lines.iter().all(|x| !x.contains(['\n', '\u{7}', '\0'])), "{Lines:?}");
		assert!(Lines.iter().any(|x| x == "HKCU Run #1 bad?name?: launched"), "{Lines:?}");

	}

	#[test]
	fn a_plan_with_an_index_outside_the_list_is_survived() {

		let plan = Plan {
			steps: vec![
				Step::Launch { entry: 7, critical: false, wait_exit_ms: None, recheck_running: false },
				Step::DeleteRunOnce { entry: 7, when: DeleteWhen::BeforeLaunch },
				Step::Skip { entry: 7, reason: SkipReason::Disabled },
			],
		};
		let Report = run_all(&[], &plan, &mut FakeLauncher::default(), &mut FakeStore::default(), &mut FakePacer::default());
		assert_eq!(Report.records.iter().filter(|r| r.outcome == Outcome::BadIndex).count(), 2);
		assert!(Report.log_lines(&[]).iter().all(|l| l.starts_with("-: ")));

	}

	#[test]
	fn nothing_that_is_skipped_reaches_the_launcher_or_the_store() {

		let mut l = list();
		for E in &mut l {
			E.presence = Presence::Missing;
			E.running = Running::Yes;
		}
		let plan = build(&l, &PlanOptions::default());
		let (mut Launcher, mut Store) = (FakeLauncher::default(), FakeStore::default());
		let Report = run_all(&l, &plan, &mut Launcher, &mut Store, &mut FakePacer::default());
		assert!(Launcher.started.is_empty() && Launcher.asked_to_wait.is_empty());
		assert!(Store.deleted.is_empty());
		assert_eq!(Report.launched(), 0);

	}
}

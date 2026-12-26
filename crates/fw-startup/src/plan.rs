use super::command::{file_name_lower, path_key};
use super::model::{Approval, Presence, Running, ShortcutState, Source, SourceKind, StartupEntry};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UnknownApproval {
	Skip,
	Run,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanOptions {
	pub safe_mode: bool,
	pub elevated: bool,
	pub unknown_approval: UnknownApproval,
	pub skip_running: bool,
	pub critical_programs: Vec<String>,
	pub critical_gap_ms: u32,
	pub shell_ready_limit_ms: u32,
	pub settle_ms: u32,
	pub stagger_ms: u32,
	pub runonce_wait_ms: u32,
}

impl Default for PlanOptions {
	fn default() -> Self {
		PlanOptions {
			safe_mode: false,
			elevated: false,
			unknown_approval: UnknownApproval::Skip,
			skip_running: true,
			critical_programs: vec!["ctfmon.exe".to_string()],
			critical_gap_ms: 100,
			shell_ready_limit_ms: 30_000,
			settle_ms: 2_000,
			stagger_ms: 500,
			runonce_wait_ms: 60_000,
		}
	}
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SkipReason {
	SafeMode,
	NeedsAdmin,
	Disabled,
	ApprovalUnknown,
	ShortcutUnreadable,
	NoProgram,
	MissingProgram,
	UnexpandedVariable,
	NeedsElevation,
	AlreadyRunning,
	Duplicate(usize),
}

impl SkipReason {
	pub fn short(self) -> &'static str {
		match self {
			SkipReason::SafeMode => "safe-mode",
			SkipReason::NeedsAdmin => "needs-admin",
			SkipReason::Disabled => "disabled",
			SkipReason::ApprovalUnknown => "approval-unknown",
			SkipReason::ShortcutUnreadable => "shortcut-unreadable",
			SkipReason::NoProgram => "no-program",
			SkipReason::MissingProgram => "missing",
			SkipReason::UnexpandedVariable => "unexpanded-variable",
			SkipReason::NeedsElevation => "needs-elevation",
			SkipReason::AlreadyRunning => "already-running",
			SkipReason::Duplicate(_) => "duplicate",
		}
	}
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DeleteWhen {
	BeforeLaunch,
	AfterRun,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Step {
	WaitShellReady { limit_ms: u32 },
	Wait { ms: u32 },
	Skip { entry: usize, reason: SkipReason },
	DeleteRunOnce { entry: usize, when: DeleteWhen },
	Launch { entry: usize, critical: bool, wait_exit_ms: Option<u32>, recheck_running: bool },
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Plan {
	pub steps: Vec<Step>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct PlanSummary {
	pub launches: usize,
	pub critical_launches: usize,
	pub skips: Vec<(&'static str, usize)>,
	pub deletes_before: usize,
	pub deletes_after: usize,
	pub waits_ms: u64,
}

impl Plan {
	pub fn summary(&self) -> PlanSummary {

		let mut S = PlanSummary::default();
		for Step in &self.steps {
			match *Step {
				Step::Launch { critical: Critical, .. } => {
					S.launches += 1;
					S.critical_launches += usize::from(Critical);
				}
				Step::Skip { reason: Reason, .. } => {
					let Name = Reason.short();
					match S.skips.iter_mut().find(|(N, _)| *N == Name) {
						Some((_, C)) => *C += 1,
						None => S.skips.push((Name, 1)),
					}
				}
				Step::DeleteRunOnce { when: DeleteWhen::BeforeLaunch, .. } => S.deletes_before += 1,
				Step::DeleteRunOnce { when: DeleteWhen::AfterRun, .. } => S.deletes_after += 1,
				Step::Wait { ms: Ms } => S.waits_ms += u64::from(Ms),
				Step::WaitShellReady { .. } => {}
			}
		}
		S

	}
}

fn waits_for_exit(E: &StartupEntry) -> bool {
	E.source.kind() == SourceKind::RunOnce && E.runonce.is_some_and(|F| F.delete_after)
}

fn is_critical(E: &StartupEntry, Opts: &PlanOptions) -> bool {
	!E.program.is_empty() && Opts.critical_programs.iter().any(|C| *C == file_name_lower(&E.program))
}

fn skip_reason(E: &StartupEntry, Opts: &PlanOptions) -> Option<SkipReason> {

	let Kind = E.source.kind();
	if Opts.safe_mode && !(Kind == SourceKind::RunOnce && E.runonce.is_some_and(|F| F.run_in_safe_mode)) {
		return Some(SkipReason::SafeMode);
	}
	if Kind == SourceKind::RunOnce && E.source.is_machine_wide() && !Opts.elevated {
		return Some(SkipReason::NeedsAdmin);
	}
	match E.approval {
		Approval::Disabled { .. } => return Some(SkipReason::Disabled),
		Approval::Unknown if Opts.unknown_approval == UnknownApproval::Skip => return Some(SkipReason::ApprovalUnknown),
		_ => {}
	}
	if E.shortcut == ShortcutState::Unreadable {
		return Some(SkipReason::ShortcutUnreadable);
	}
	if E.file_path.is_none() && E.program.is_empty() {
		return Some(SkipReason::NoProgram);
	}
	if E.presence == Presence::Missing {
		return Some(SkipReason::MissingProgram);
	}
	if E.file_path.is_none() && E.presence == Presence::Unknown {
		return Some(SkipReason::UnexpandedVariable);
	}
	if E.run_as_admin {
		return Some(SkipReason::NeedsElevation);
	}
	if Opts.skip_running && Kind != SourceKind::RunOnce && E.probably_running() {
		return Some(SkipReason::AlreadyRunning);
	}
	None

}

fn same_command_key(E: &StartupEntry) -> String {
	match (&E.file_path, E.program.is_empty()) {
		(Some(F), true) => format!("file:{}", path_key(F)),
		_ => format!("{}\u{1}{}", path_key(&E.program), E.args.trim().to_lowercase()),
	}
}

pub fn shell_plan(Entries: &[StartupEntry], mut Opts: PlanOptions, WallpaperReady: bool) -> Plan {

	if WallpaperReady {
		Opts.critical_programs.extend(["wallpaper32.exe".into(), "wallpaper64.exe".into()]);
	}
	build(Entries, &Opts)

}

pub fn build(Entries: &[StartupEntry], Opts: &PlanOptions) -> Plan {

	let Critical: Vec<usize> = (0..Entries.len()).filter(|&I| is_critical(&Entries[I], Opts)).collect();
	let mut Ordinary: Vec<usize> = (0..Entries.len()).filter(|&I| !is_critical(&Entries[I], Opts)).collect();
	Ordinary.sort_by_key(|&I| waits_for_exit(&Entries[I]));

	let mut WillLaunch: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
	let mut Decide = |I: usize| -> Option<SkipReason> {
		let E = &Entries[I];
		if let Some(R) = skip_reason(E, Opts) {
			return Some(R);
		}
		if E.source.kind() == SourceKind::RunOnce {
			return None;
		}
		let Key = same_command_key(E);
		if let Some(&First) = WillLaunch.get(&Key) {
			return Some(SkipReason::Duplicate(First));
		}
		WillLaunch.insert(Key, I);
		None
	};
	let CriticalDecisions: Vec<(usize, Option<SkipReason>)> = Critical.iter().map(|&I| (I, Decide(I))).collect();
	let OrdinaryDecisions: Vec<(usize, Option<SkipReason>)> = Ordinary.iter().map(|&I| (I, Decide(I))).collect();

	let mut Steps = Vec::new();
	emit_group(Entries, Opts, &CriticalDecisions, true, Opts.critical_gap_ms, &mut Steps);
	if OrdinaryDecisions.iter().any(|(_, D)| D.is_none()) {
		Steps.push(Step::WaitShellReady { limit_ms: Opts.shell_ready_limit_ms });
		if Opts.settle_ms > 0 {
			Steps.push(Step::Wait { ms: Opts.settle_ms });
		}
	}
	emit_group(Entries, Opts, &OrdinaryDecisions, false, Opts.stagger_ms, &mut Steps);
	Plan { steps: Steps }

}

fn emit_group(Entries: &[StartupEntry], Opts: &PlanOptions, Group: &[(usize, Option<SkipReason>)], Critical: bool, GapMs: u32, Steps: &mut Vec<Step>) {

	let mut First = true;
	for &(I, Decision) in Group {
		if let Some(Reason) = Decision {
			Steps.push(Step::Skip { entry: I, reason: Reason });
			continue;
		}
		if !First && GapMs > 0 {
			Steps.push(Step::Wait { ms: GapMs });
		}
		First = false;
		let E = &Entries[I];
		let Flags = E.runonce;
		let IsRunonce = E.source.kind() == SourceKind::RunOnce;
		let DeleteAfter = IsRunonce && Flags.is_some_and(|F| F.delete_after);
		if IsRunonce && !DeleteAfter {
			Steps.push(Step::DeleteRunOnce { entry: I, when: DeleteWhen::BeforeLaunch });
		}
		let RecheckRunning = Opts.skip_running && !IsRunonce && E.running == Running::No;
		Steps.push(Step::Launch { entry: I, critical: Critical, wait_exit_ms: DeleteAfter.then_some(Opts.runonce_wait_ms), recheck_running: RecheckRunning });
		if DeleteAfter {
			Steps.push(Step::DeleteRunOnce { entry: I, when: DeleteWhen::AfterRun });
		}
	}

}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Names {
	Show,
	Hide,
}

pub(crate) fn clean(S: &str) -> String {
	S.chars().map(|C| if C.is_control() { '?' } else { C }).collect()
}

fn describe(E: &StartupEntry, Names: Names) -> String {
	match Names {
		Names::Show => format!("{} #{} \"{}\"", E.source.label(), E.ordinal, clean(&E.name)),
		Names::Hide => format!("{} #{}", E.source.label(), E.ordinal),
	}
}

fn state_text(E: &StartupEntry) -> String {

	let Presence = match E.presence {
		Presence::Found => "exists",
		Presence::Missing => "missing",
		Presence::Unknown => "existence unknown",
	};
	let Approval = match E.approval {
		Approval::NotApplicable => "no on/off setting",
		Approval::NoRecord | Approval::Enabled { .. } => "enabled",
		Approval::Disabled { .. } => "disabled",
		Approval::Unknown => "setting unreadable",
	};
	let running = match E.running {
		Running::Yes => "already running",
		Running::Maybe => "a process of that name runs (path unreadable)",
		Running::No => "not running",
		Running::NotChecked => "running not checked",
	};
	format!("{Presence}, {Approval}, {running}")

}

pub fn reason_text(R: SkipReason, Entries: &[StartupEntry], Names: Names) -> String {
	match R {
		SkipReason::SafeMode => "Safe Mode".into(),
		SkipReason::NeedsAdmin => "machine-wide RunOnce needs an elevated shell".into(),
		SkipReason::Disabled => "disabled by the user".into(),
		SkipReason::ApprovalUnknown => "on/off value of unknown layout".into(),
		SkipReason::ShortcutUnreadable => "shortcut cannot be read".into(),
		SkipReason::NoProgram => "no program in the command".into(),
		SkipReason::MissingProgram => "program missing".into(),
		SkipReason::UnexpandedVariable => "command holds a %VARIABLE% that is not expanded".into(),
		SkipReason::NeedsElevation => "shortcut asks to run as administrator".into(),
		SkipReason::AlreadyRunning => "already running".into(),
		SkipReason::Duplicate(I) => match Entries.get(I) {
			Some(E) => format!("same command as {}", describe(E, Names)),
			None => "same command as an earlier entry".into(),
		},
	}
}

pub fn format_plan(Entries: &[StartupEntry], Plan: &Plan, Names: Names) -> String {

	use std::fmt::Write;
	let mut Out = String::new();
	let Line = |I: usize| Entries.get(I).map(|E| format!("{}: {}", describe(E, Names), state_text(E))).unwrap_or_else(|| format!("entry {I}: not in the list"));
	for Step in &Plan.steps {
		let _ = match *Step {
			Step::WaitShellReady { limit_ms: LimitMs } => writeln!(Out, "  .. wait for the shell to be ready (at most {LimitMs} ms)"),
			Step::Wait { ms: Ms } => writeln!(Out, "  .. wait {Ms} ms"),
			Step::Skip { entry: Entry, reason: Reason } => writeln!(Out, "  {} -> skip ({})", Line(Entry), reason_text(Reason, Entries, Names)),
			Step::DeleteRunOnce { entry: Entry, when: When } => {
				let When = match When {
					DeleteWhen::BeforeLaunch => "before it starts",
					DeleteWhen::AfterRun => "after it ran",
				};
				writeln!(Out, "     delete the RunOnce value of {} {When}", Entries.get(Entry).map(|E| describe(E, Names)).unwrap_or_default())
			}
			Step::Launch { entry: Entry, critical: Critical, wait_exit_ms: WaitExitMs, .. } => {
				let mut Extra = String::new();
				if Critical {
					Extra.push_str(" [first: shell-critical]");
				}
				if let Some(Ms) = WaitExitMs {
					let _ = write!(Extra, " [waits for it to end, at most {Ms} ms]");
				}
				writeln!(Out, "  {} -> launch{Extra}", Line(Entry))
			}
		};
	}
	Out

}

pub fn format_summary(S: &PlanSummary) -> String {

	let Skips: Vec<String> = S.skips.iter().map(|(N, C)| format!("{C} {N}")).collect();
	format!(
		"{} to launch ({} shell-critical), skipped: {}; RunOnce values deleted: {} before, {} after; fixed waits {} ms",
		S.launches,
		S.critical_launches,
		if Skips.is_empty() { "none".to_string() } else { Skips.join(", ") },
		S.deletes_before,
		S.deletes_after,
		S.waits_ms
	)

}

pub fn launched_sources(Entries: &[StartupEntry], Plan: &Plan) -> Vec<Source> {
	Plan.steps.iter().filter_map(|S| if let Step::Launch { entry: Entry, .. } = S { Entries.get(*Entry).map(|E| E.source) } else { None }).collect()
}

#[cfg(test)]
pub(crate) fn test_entry(Source: Source, Ordinal: usize, Name: &str, Program: &str, Args: &str) -> StartupEntry {
	StartupEntry {
		source: Source,
		ordinal: Ordinal,
		name: Name.into(),
		command: format!("{Program} {Args}"),
		expanded: format!("{Program} {Args}"),
		program: Program.into(),
		args: Args.into(),
		working_dir: String::new(),
		show: None,
		file_path: (Source.kind() == SourceKind::Folder).then(|| format!(r"C:\Startup\{Name}")),
		runonce: (Source.kind() == SourceKind::RunOnce).then(|| super::runonce::parse_name(Name).0),
		shortcut: ShortcutState::NotShortcut,
		run_as_admin: false,
		approval: match Source.approval_key() {
			Some(_) => Approval::NoRecord,
			None => Approval::NotApplicable,
		},
		presence: Presence::Found,
		running: Running::No,
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use Source::*;

	fn e(Source: Source, N: usize, Name: &str, Program: &str) -> StartupEntry {
		test_entry(Source, N, Name, Program, "")
	}

	fn launches(_entries: &[StartupEntry], Plan: &Plan) -> Vec<usize> {
		Plan.steps.iter().filter_map(|S| if let Step::Launch { entry: Entry, .. } = S { Some(*Entry) } else { None }).collect()
	}

	fn skips(Plan: &Plan) -> Vec<(usize, SkipReason)> {
		Plan.steps.iter().filter_map(|S| if let Step::Skip { entry: Entry, reason: Reason } = S { Some((*Entry, *Reason)) } else { None }).collect()
	}

	#[test]
	fn launches_follow_the_list_order_with_the_shell_wait_and_the_stagger() {

		let List = vec![e(RunMachine, 1, "a", r"C:\a.exe"), e(RunUser, 1, "b", r"C:\b.exe"), e(StartupFolderUser, 1, "c.exe", r"C:\Startup\c.exe")];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(
			Plan.steps,
			vec![
				Step::WaitShellReady { limit_ms: 30_000 },
				Step::Wait { ms: 2_000 },
				Step::Launch { entry: 0, critical: false, wait_exit_ms: None, recheck_running: true },
				Step::Wait { ms: 500 },
				Step::Launch { entry: 1, critical: false, wait_exit_ms: None, recheck_running: true },
				Step::Wait { ms: 500 },
				Step::Launch { entry: 2, critical: false, wait_exit_ms: None, recheck_running: true },
			]
		);
		assert_eq!(launched_sources(&List, &Plan), vec![RunMachine, RunUser, StartupFolderUser]);
		let S = Plan.summary();
		assert_eq!((S.launches, S.critical_launches, S.waits_ms), (3, 0, 3_000));

	}

	#[test]
	fn wallpaper_priority_requires_a_host_and_respects_startup_policy() {
		for Player in [r"C:\Steam Apps\Wallpaper32.EXE", r"D:\wallpaper64.exe"] {
			let mut List = vec![e(RunUser, 1, "other", r"C:\other.exe"), e(RunUser, 2, "player", Player)];
			let Plan = |Entries: &[StartupEntry]| shell_plan(Entries, PlanOptions::default(), true);
			assert_eq!(launches(&List, &shell_plan(&List, PlanOptions::default(), false)), vec![0, 1]);
			assert_eq!(launches(&List, &Plan(&List)), vec![1, 0]);
			assert!(matches!(Plan(&List).steps[0], Step::Launch { entry: 1, critical: true, recheck_running: true, .. }));
			List[1].running = Running::Yes;
			assert_eq!(launches(&List, &Plan(&List)), vec![0]);
			List[1].running = Running::No;
			List[1].approval = Approval::Disabled { since: None };
			assert_eq!(launches(&List, &Plan(&List)), vec![0]);
		}
	}

	#[test]
	fn critical_entries_go_first_at_once_and_the_rest_waits_for_the_shell() {

		let List = vec![e(RunMachine, 1, "a", r"C:\a.exe"), e(RunUser, 1, "ime", r"C:\WINDOWS\system32\CTFMON.EXE"), e(RunUser, 2, "b", r"C:\b.exe")];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(Plan.steps[0], Step::Launch { entry: 1, critical: true, wait_exit_ms: None, recheck_running: true });
		assert_eq!(Plan.steps[1], Step::WaitShellReady { limit_ms: 30_000 });
		assert_eq!(launches(&List, &Plan), vec![1, 0, 2]);
		assert_eq!(Plan.summary().critical_launches, 1);
		let List = vec![e(RunUser, 1, "x", r"C:\ctfmon.exe"), e(RunUser, 2, "y", r"C:\other\ctfmon.exe")];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(
			Plan.steps,
			vec![
				Step::Launch { entry: 0, critical: true, wait_exit_ms: None, recheck_running: true },
				Step::Wait { ms: 100 },
				Step::Launch { entry: 1, critical: true, wait_exit_ms: None, recheck_running: true },
			],
			"two different files with the same name are two programs; only critical ones: no wait for the shell"
		);

	}

	#[test]
	fn the_critical_list_is_the_callers() {

		let List = vec![e(RunUser, 1, "a", r"C:\a.exe"), e(RunUser, 2, "b", r"C:\b.exe")];
		let Opts = PlanOptions { critical_programs: vec!["b.exe".into()], ..Default::default() };
		assert_eq!(launches(&List, &build(&List, &Opts)), vec![1, 0]);
		let none = PlanOptions { critical_programs: vec![], ..Default::default() };
		assert_eq!(launches(&List, &build(&List, &none)), vec![0, 1]);

	}

	#[test]
	fn without_ordinary_launches_the_run_does_not_wait_for_the_shell() {

		let mut Off = e(RunUser, 1, "a", r"C:\a.exe");
		Off.approval = Approval::Disabled { since: Some(1) };
		let Plan = build(&[Off], &PlanOptions::default());
		assert_eq!(Plan.steps.len(), 1);
		assert!(matches!(Plan.steps[0], Step::Skip { reason: SkipReason::Disabled, .. }));
		assert!(build(&[], &PlanOptions::default()).steps.is_empty());

	}

	#[test]
	fn disabled_missing_running_and_unreadable_entries_are_skipped_with_their_reasons() {

		let mut Disabled = e(RunUser, 1, "d", r"C:\d.exe");
		Disabled.approval = Approval::Disabled { since: None };
		let mut Missing = e(RunUser, 2, "m", r"C:\m.exe");
		Missing.presence = Presence::Missing;
		let mut running = e(RunUser, 3, "r", r"C:\r.exe");
		running.running = Running::Yes;
		let mut Broken = e(StartupFolderUser, 1, "b.lnk", "");
		Broken.shortcut = ShortcutState::Unreadable;
		Broken.presence = Presence::Unknown;
		let mut Noprog = e(RunUser, 4, "n", "");
		Noprog.presence = Presence::Missing;
		let IsOk = e(RunUser, 5, "ok", r"C:\ok.exe");
		let List = vec![Disabled, Missing, running, Broken, Noprog, IsOk];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(
			skips(&Plan),
			vec![
				(0, SkipReason::Disabled),
				(1, SkipReason::MissingProgram),
				(2, SkipReason::AlreadyRunning),
				(3, SkipReason::ShortcutUnreadable),
				(4, SkipReason::NoProgram),
			]
		);
		assert_eq!(launches(&List, &Plan), vec![5]);
		let S = Plan.summary();
		assert_eq!(S.skips.len(), 5);
		assert!(format_summary(&S).starts_with("1 to launch (0 shell-critical), skipped: 1 disabled, 1 missing"));

	}

	#[test]
	fn a_disabled_entry_that_is_also_missing_says_disabled() {

		let mut X = e(RunUser, 1, "d", r"C:\d.exe");
		X.approval = Approval::Disabled { since: None };
		X.presence = Presence::Missing;
		assert_eq!(skips(&build(&[X], &PlanOptions::default())), vec![(0, SkipReason::Disabled)]);

	}

	#[test]
	fn an_unknown_approval_value_follows_the_option_and_is_never_read_as_an_answer() {

		let mut X = e(RunUser, 1, "o", r"C:\o.exe");
		X.approval = Approval::Unknown;
		let List = vec![X];
		assert_eq!(skips(&build(&List, &PlanOptions::default())), vec![(0, SkipReason::ApprovalUnknown)]);
		let Run = PlanOptions { unknown_approval: UnknownApproval::Run, ..Default::default() };
		assert_eq!(launches(&List, &build(&List, &Run)), vec![0]);

	}

	#[test]
	fn existence_unknown_still_launches_and_running_can_be_switched_off() {

		let mut X = e(StartupFolderUser, 1, "uwp.lnk", "");
		X.presence = Presence::Unknown;
		X.shortcut = ShortcutState::Resolved;
		let mut R = e(RunUser, 1, "r", r"C:\r.exe");
		R.running = Running::Yes;
		let List = vec![X, R];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(launches(&List, &Plan), vec![0], "a shortcut to a non-file target is opened as the shortcut");
		let All = PlanOptions { skip_running: false, ..Default::default() };
		assert_eq!(launches(&List, &build(&List, &All)), vec![0, 1]);

	}

	#[test]
	fn the_same_program_in_two_sources_starts_once() {

		let mut A = test_entry(RunMachine, 1, "a", r"C:\Apps\Discord\Update.exe", "--processStart Discord.exe");
		A.expanded = A.command.clone();
		let B = test_entry(RunUser, 1, "b", r"c:/apps/discord/UPDATE.EXE", "--processstart discord.exe");
		let C = test_entry(RunUser, 2, "c", r"C:\Apps\Discord\Update.exe", "--other");
		let List = vec![A, B, C];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(launches(&List, &Plan), vec![0, 2], "other arguments are another command");
		assert_eq!(skips(&Plan), vec![(1, SkipReason::Duplicate(0))]);
		let Text = format_plan(&List, &Plan, Names::Hide);
		assert!(Text.contains("HKCU Run #1: exists, enabled, not running -> skip (same command as HKLM Run #1)"), "{Text}");

	}

	#[test]
	fn a_duplicate_of_a_skipped_entry_is_not_skipped() {

		let mut Off = e(RunMachine, 1, "a", r"C:\a.exe");
		Off.approval = Approval::Disabled { since: None };
		let On = e(RunUser, 1, "a", r"C:\a.exe");
		let List = vec![Off, On];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(launches(&List, &Plan), vec![1]);
		assert_eq!(skips(&Plan), vec![(0, SkipReason::Disabled)]);

	}

	#[test]
	fn duplicates_of_a_critical_entry_point_at_it_even_though_it_moved() {

		let List = vec![e(RunMachine, 1, "a", r"C:\x\ctfmon.exe"), e(RunUser, 1, "b", r"C:\x\ctfmon.exe")];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(launches(&List, &Plan), vec![0]);
		assert_eq!(skips(&Plan), vec![(1, SkipReason::Duplicate(0))]);

	}

	#[test]
	fn folder_entries_with_no_program_are_compared_by_their_file() {

		let mut A = e(StartupFolderUser, 1, "a.lnk", "");
		A.shortcut = ShortcutState::Resolved;
		A.presence = Presence::Unknown;
		let mut B = A.clone();
		B.ordinal = 2;
		B.name = "b.lnk".into();
		B.file_path = Some(r"C:\Startup\b.lnk".into());
		let List = vec![A, B];
		assert_eq!(launches(&List, &build(&List, &PlanOptions::default())), vec![0, 1]);

	}

	#[test]
	fn runonce_default_deletes_before_the_launch() {

		let List = vec![e(RunOnceUser, 1, "job", r"C:\job.exe")];
		let Plan = build(&List, &PlanOptions::default());
		let Rel: Vec<Step> = Plan.steps[2..].to_vec();
		assert_eq!(
			Rel,
			vec![Step::DeleteRunOnce { entry: 0, when: DeleteWhen::BeforeLaunch }, Step::Launch { entry: 0, critical: false, wait_exit_ms: None, recheck_running: false }]
		);
		let S = Plan.summary();
		assert_eq!((S.deletes_before, S.deletes_after), (1, 0));

	}

	#[test]
	fn runonce_with_bang_waits_for_the_command_and_deletes_after() {

		let List = vec![e(RunOnceUser, 1, "!job", r"C:\job.exe")];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(
			Plan.steps[2..].to_vec(),
			vec![Step::Launch { entry: 0, critical: false, wait_exit_ms: Some(60_000), recheck_running: false }, Step::DeleteRunOnce { entry: 0, when: DeleteWhen::AfterRun }]
		);
		let S = Plan.summary();
		assert_eq!((S.deletes_before, S.deletes_after), (0, 1));

	}

	#[test]
	fn machine_runonce_needs_an_elevated_shell() {

		let List = vec![e(RunOnceMachine, 1, "msedge_cleanup", r"C:\x.exe"), e(RunOnceMachine32, 1, "other", r"C:\y.exe")];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(skips(&Plan), vec![(0, SkipReason::NeedsAdmin), (1, SkipReason::NeedsAdmin)]);
		assert!(!Plan.steps.iter().any(|s| matches!(s, Step::DeleteRunOnce { .. })), "a value that is not started is not deleted");
		let Admin = PlanOptions { elevated: true, ..Default::default() };
		assert_eq!(launches(&List, &build(&List, &Admin)), vec![0, 1]);

	}

	#[test]
	fn a_runonce_value_that_is_skipped_is_not_deleted() {

		let mut Gone = e(RunOnceUser, 1, "job", r"C:\gone.exe");
		Gone.presence = Presence::Missing;
		let Plan = build(&[Gone], &PlanOptions::default());
		assert_eq!(Plan.steps, vec![Step::Skip { entry: 0, reason: SkipReason::MissingProgram }]);

	}

	#[test]
	fn a_runonce_command_is_started_even_if_its_program_runs() {

		let mut X = e(RunOnceUser, 1, "job", r"C:\job.exe");
		X.running = Running::Yes;
		let List = vec![X];
		assert_eq!(launches(&List, &build(&List, &PlanOptions::default())), vec![0]);

	}

	#[test]
	fn safe_mode_runs_only_runonce_values_marked_with_a_star() {

		let List = vec![
			e(RunUser, 1, "a", r"C:\a.exe"),
			e(StartupFolderUser, 1, "f.exe", r"C:\Startup\f.exe"),
			e(RunOnceUser, 1, "plain", r"C:\p.exe"),
			e(RunOnceUser, 2, "*star", r"C:\s.exe"),
			e(RunOnceUser, 3, "*!both", r"C:\b.exe"),
		];
		let Opts = PlanOptions { safe_mode: true, ..Default::default() };
		let Plan = build(&List, &Opts);
		assert_eq!(launches(&List, &Plan), vec![3, 4]);
		assert_eq!(skips(&Plan), vec![(0, SkipReason::SafeMode), (1, SkipReason::SafeMode), (2, SkipReason::SafeMode)]);

	}

	#[test]
	fn a_hostile_list_makes_a_plan_without_panicking() {

		let mut List = Vec::new();
		for I in 0..2_000 {
			let mut X = e(RunUser, I + 1, &"n".repeat(I % 50), &format!(r"C:\{}.exe", I % 7));
			X.args = "a\0b".repeat(I % 5);
			List.push(X);
		}
		let Plan = build(&List, &PlanOptions::default());
		let S = Plan.summary();
		assert_eq!(S.launches + S.skips.iter().map(|(_, c)| c).sum::<usize>(), 2_000, "every entry is either launched or skipped");
		assert!(S.launches <= 7 * 5);
		let Text = format_plan(&List, &Plan, Names::Hide);
		assert!(!Text.contains('\0'));
		List[0].name = "a\0b\nfake line -> launch\r\u{7}".into();
		let Shown = format_plan(&List, &build(&List, &PlanOptions::default()), Names::Show);
		assert!(!Shown.contains(['\0', '\u{7}', '\r']), "control characters in the printed plan");
		let First = Shown.lines().find(|L| L.contains("HKCU Run #1 \"")).unwrap();
		assert!(First.contains("\"a?b?fake line -> launch??\""), "{First}");
		assert_eq!(Shown.lines().count(), format_plan(&List, &build(&List, &PlanOptions::default()), Names::Hide).lines().count());

	}

	#[test]
	fn a_shortcut_that_asks_for_administrator_is_skipped_and_never_prompts() {

		let mut Admin = e(StartupFolderUser, 1, "a.lnk", r"C:\a.exe");
		Admin.run_as_admin = true;
		Admin.shortcut = ShortcutState::Resolved;
		let Plain = e(StartupFolderUser, 2, "b.lnk", r"C:\b.exe");
		let List = vec![Admin, Plain];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(skips(&Plan), vec![(0, SkipReason::NeedsElevation)]);
		assert_eq!(launches(&List, &Plan), vec![1]);
		assert!(format_plan(&List, &Plan, Names::Hide).contains("skip (shortcut asks to run as administrator)"));
		let mut Gone = e(StartupFolderUser, 3, "c.lnk", r"C:\c.exe");
		Gone.run_as_admin = true;
		Gone.presence = Presence::Missing;
		assert_eq!(skips(&build(&[Gone], &PlanOptions::default())), vec![(0, SkipReason::MissingProgram)]);

	}

	#[test]
	fn a_registry_command_with_an_unexpanded_variable_is_not_started_but_a_shortcut_to_a_non_file_is() {

		let mut Var = e(RunUser, 1, "v", r"%ProgramFiles%\My");
		Var.args = r"App\app.exe -x".into();
		Var.presence = Presence::Unknown;
		let mut Uwp = e(StartupFolderUser, 1, "uwp.lnk", "");
		Uwp.program = String::new();
		Uwp.presence = Presence::Unknown;
		Uwp.shortcut = ShortcutState::Resolved;
		let List = vec![Var, Uwp];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(skips(&Plan), vec![(0, SkipReason::UnexpandedVariable)]);
		assert_eq!(launches(&List, &Plan), vec![1]);

	}

	#[test]
	fn a_process_of_the_same_name_with_an_unreadable_path_counts_as_running() {

		let mut M = e(RunUser, 1, "elevated", r"C:\a.exe");
		M.running = Running::Maybe;
		let List = vec![M];
		assert_eq!(skips(&build(&List, &PlanOptions::default())), vec![(0, SkipReason::AlreadyRunning)]);
		assert!(format_plan(&List, &build(&List, &PlanOptions::default()), Names::Hide).contains("a process of that name runs (path unreadable)"));
		assert_eq!(launches(&List, &build(&List, &PlanOptions { skip_running: false, ..Default::default() })), vec![0]);

	}

	#[test]
	fn only_a_program_that_was_known_not_to_run_is_checked_again_before_its_launch() {

		let mut Unknown = e(RunUser, 2, "host", r"C:\WINDOWS\system32\rundll32.exe");
		Unknown.running = Running::NotChecked;
		let List = vec![e(RunUser, 1, "a", r"C:\a.exe"), Unknown, e(RunOnceUser, 1, "job", r"C:\j.exe")];
		let Flags = |Opts: &PlanOptions| -> Vec<(usize, bool)> {
			build(&List, Opts).steps.iter().filter_map(|S| if let Step::Launch { entry: Entry, recheck_running: RecheckRunning, .. } = S { Some((*Entry, *RecheckRunning)) } else { None }).collect()
		};
		assert_eq!(Flags(&PlanOptions::default()), vec![(0, true), (1, false), (2, false)]);
		assert_eq!(Flags(&PlanOptions { skip_running: false, ..Default::default() }), vec![(0, false), (1, false), (2, false)]);

	}

	#[test]
	fn jobs_that_are_waited_for_go_after_the_ordinary_entries_and_keep_their_order_among_themselves() {

		let List = vec![
			e(RunOnceUser, 1, "!first", r"C:\1.exe"),
			e(RunUser, 1, "a", r"C:\a.exe"),
			e(RunOnceUser, 2, "once", r"C:\o.exe"),
			e(RunOnceUser, 3, "!second", r"C:\2.exe"),
			e(StartupFolderUser, 1, "f.exe", r"C:\Startup\f.exe"),
		];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(launches(&List, &Plan), vec![1, 2, 4, 0, 3], "bang jobs last, the rest in source order");

	}

	#[test]
	fn a_runonce_job_is_never_a_duplicate_of_a_run_entry_and_so_is_deleted_and_started() {

		let List = vec![e(RunUser, 1, "same", r"C:\same.exe"), e(RunOnceUser, 1, "job", r"C:\same.exe"), e(RunOnceUser, 2, "job2", r"C:\same.exe")];
		let Plan = build(&List, &PlanOptions::default());
		assert_eq!(launches(&List, &Plan), vec![0, 1, 2]);
		assert!(skips(&Plan).is_empty());
		assert_eq!(Plan.summary().deletes_before, 2, "both values go: nobody else would delete them");
		let Two = vec![e(RunUser, 1, "x", r"C:\x.exe"), e(StartupFolderUser, 1, "x.exe", r"C:\x.exe")];
		assert_eq!(skips(&build(&Two, &PlanOptions::default())), vec![(1, SkipReason::Duplicate(0))]);

	}

	#[test]
	fn the_anonymous_print_names_no_program_and_no_name() {

		let mut Secret = test_entry(RunUser, 3, "SecretApp", r"C:\Secret\secret.exe", "--secret-flag");
		Secret.running = Running::Yes;
		let List = vec![Secret, e(RunOnceUser, 1, "!job", r"C:\job.exe")];
		let Plan = build(&List, &PlanOptions::default());
		let Hidden = format_plan(&List, &Plan, Names::Hide);
		for Word in ["Secret", "secret", "job", "C:\\"] {
			assert!(!Hidden.contains(Word), "{Word} in:\n{Hidden}");
		}
		assert!(Hidden.contains("HKCU Run #3: exists, enabled, already running -> skip (already running)"), "{Hidden}");
		assert!(Hidden.contains("HKCU RunOnce #1: exists, no on/off setting, not running -> launch [waits for it to end, at most 60000 ms]"), "{Hidden}");
		assert!(Hidden.contains("delete the RunOnce value of HKCU RunOnce #1 after it ran"), "{Hidden}");
		let Shown = format_plan(&List, &Plan, Names::Show);
		assert!(Shown.contains("HKCU Run #3 \"SecretApp\""));

	}

	#[test]
	fn an_index_outside_the_list_prints_without_panicking() {

		let Plan = Plan { steps: vec![Step::Skip { entry: 9, reason: SkipReason::Duplicate(8) }, Step::Launch { entry: 9, critical: true, wait_exit_ms: None, recheck_running: false }] };
		let Text = format_plan(&[], &Plan, Names::Hide);
		assert!(Text.contains("entry 9: not in the list"));

	}
}

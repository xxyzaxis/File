pub type Millis = u64;

pub const CRASH_WINDOW_MS: Millis = 60_000;
pub const CRASH_LIMIT: usize = 3;
pub const FAST_CRASH_MS: Millis = 3_000;
pub const FAST_CRASH_LIMIT: usize = 2;
pub const LONG_WINDOW_MS: Millis = 600_000;
pub const LONG_LIMIT: usize = 6;
pub const READY_DEADLINE_MS: Millis = 30_000;
pub const HANG_TICK_MS: Millis = 10_000;
pub const HANG_TICKS: u32 = 2;
pub const BACKOFF_MS: [Millis; 3] = [0, 1_000, 3_000];
pub const EXPLORER_WAIT_MS: Millis = 10_000;
pub const FUTURE_TOLERANCE_MS: Millis = 86_400_000;
pub const EXIT_LEAVE: i32 = 78;
pub const EXIT_CLEAN: i32 = 0;
pub const EXIT_RESTART: i32 = 77;
pub const EXIT_ANOTHER_HOST: i32 = 79;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
	SafeMode,
	UserSkip,
	Panic,
	SelfTestFailed,
	UserExit,
	Escape,
	CrashLoop,
}

impl Reason {
	pub fn as_str(self) -> &'static str {
		match self {
			Reason::SafeMode => "safe_mode",
			Reason::UserSkip => "user_skip",
			Reason::Panic => "panic",
			Reason::SelfTestFailed => "self_test_failed",
			Reason::UserExit => "user_exit",
			Reason::Escape => "escape",
			Reason::CrashLoop => "crash_loop",
		}
	}

	pub fn parse(S: &str) -> Option<Reason> {
		Some(match S {
			"safe_mode" => Reason::SafeMode,
			"user_skip" => Reason::UserSkip,
			"panic" => Reason::Panic,
			"self_test_failed" => Reason::SelfTestFailed,
			"user_exit" => Reason::UserExit,
			"escape" => Reason::Escape,
			"crash_loop" => Reason::CrashLoop,
			_ => return None,
		})
	}

	pub fn deletes_value(self) -> bool {
		!matches!(self, Reason::SafeMode | Reason::UserSkip)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crash {
	pub at: Millis,
	pub uptime_ms: Millis,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
	pub safe_mode: bool,
	pub shift_held: bool,
	pub panic: bool,
	pub panic_delegated: bool,
	pub another_guard: bool,
	pub pending_restore: bool,
	pub build_changed: bool,
	pub explorer_is_shell: bool,
	pub unresolved: Option<Reason>,
	pub crashes: Vec<Crash>,
	pub build: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Persist {
	Crashes(Vec<Crash>),
	Ready { build: Option<String>, crashes: Vec<Crash> },
	FallbackStart { reason: Reason, crashes: Vec<Crash> },
	FallbackEnd { reason: Reason, cleared: bool, explorer_up: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Message {
	pub value_left: bool,
	pub explorer_down: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
	ClaimIdentity,
	StartHost,
	SignalShellReady,
	ReleaseIdentity,
	ClearShellValue,
	KillHost,
	RestoreWorkAreas,
	ShowTaskbar,
	ProbeExplorer,
	StartExplorer,
	WaitExplorerUp { ms: Millis },
	SelfTest,
	WriteState(Persist),
	ShowMessage(Message),
	Exit { code: i32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
	ClaimIdentity,
	StartHost,
	SignalShellReady,
	ReleaseIdentity,
	ClearShellValue,
	KillHost,
	RestoreWorkAreas,
	ShowTaskbar,
	ProbeExplorer,
	StartExplorer,
	WaitExplorerUp,
	SelfTest,
	WriteState,
	ShowMessage,
	Exit,
}

impl Action {
	pub fn kind(&self) -> ActionKind {
		match self {
			Action::ClaimIdentity => ActionKind::ClaimIdentity,
			Action::StartHost => ActionKind::StartHost,
			Action::SignalShellReady => ActionKind::SignalShellReady,
			Action::ReleaseIdentity => ActionKind::ReleaseIdentity,
			Action::ClearShellValue => ActionKind::ClearShellValue,
			Action::KillHost => ActionKind::KillHost,
			Action::RestoreWorkAreas => ActionKind::RestoreWorkAreas,
			Action::ShowTaskbar => ActionKind::ShowTaskbar,
			Action::ProbeExplorer => ActionKind::ProbeExplorer,
			Action::StartExplorer => ActionKind::StartExplorer,
			Action::WaitExplorerUp { .. } => ActionKind::WaitExplorerUp,
			Action::SelfTest => ActionKind::SelfTest,
			Action::WriteState(_) => ActionKind::WriteState,
			Action::ShowMessage(_) => ActionKind::ShowMessage,
			Action::Exit { .. } => ActionKind::Exit,
		}
	}

	pub fn describe(&self) -> String {
		match self {
			Action::ClaimIdentity => "create the session's ShellReadyEvent (not signalled yet)".into(),
			Action::StartHost => "start the shell host".into(),
			Action::SignalShellReady => "signal ShellReadyEvent (the desktop is usable)".into(),
			Action::ReleaseIdentity => "release the shell identity (before Explorer starts)".into(),
			Action::ClearShellValue => "delete the Winlogon Shell value of the current user".into(),
			Action::KillHost => "stop the shell host if it is still alive".into(),
			Action::RestoreWorkAreas => "restore the saved work areas".into(),
			Action::ShowTaskbar => "show the Windows taskbar again".into(),
			Action::ProbeExplorer => "check whether Explorer's desktop is already up".into(),
			Action::StartExplorer => "start explorer.exe by its full path".into(),
			Action::WaitExplorerUp { ms: Ms } => format!("wait up to {} s for Explorer's desktop", Ms / 1000),
			Action::SelfTest => "self-test: the host program is there and starts like a program (it is not run)".into(),
			Action::WriteState(P) => match P {
				Persist::Crashes(C) => format!("write the state file ({} crash(es) logged)", C.len()),
				Persist::Ready { .. } => "write the state file (last known good build)".into(),
				Persist::FallbackStart { reason: Reason, .. } => format!("write the state file (fall-back reason: {})", Reason.as_str()),
				Persist::FallbackEnd { cleared: Cleared, explorer_up: ExplorerUp, .. } => {
					format!("write the state file (value cleared: {Cleared}, Explorer up: {ExplorerUp})")
				}
			},
			Action::ShowMessage(M) => format!("show a message (value still set: {}, Explorer down: {})", M.value_left, M.explorer_down),
			Action::Exit { code: Code } => format!("exit the guard with code {Code}"),
		}
	}
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
	Boot(Facts),
	Done { kind: ActionKind, ok: bool },
	HostStarted { pid: u32 },
	HostSpawnFailed,
	HostReady,
	HostExited { pid: u32, code: i32 },
	Tick { host_hung: bool },
	EscapePressed,
	PanicRequested,
	SessionEnding,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
	FellBack(Reason),
	SessionEnded,
	Delegated,
	ExplorerHasShell,
	AnotherGuard,
	AnotherHost,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
	Init,
	SelfTest,
	Launching,
	Starting { pid: u32, since: Millis },
	Running { pid: u32, since: Millis, hung_ticks: u32 },
	Backoff { since: Millis, delay: Millis },
	Fallback(Fallback),
	Done(Outcome),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FbStep {
	Persist,
	Release,
	Clear,
	Kill,
	Restore,
	Taskbar,
	Probe,
	Start,
	Wait,
	Final,
	Message,
	Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExplorerState {
	Unknown,
	AlreadyUp,
	Started,
	Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fallback {
	reason: Reason,
	step: FbStep,
	cleared: Option<bool>,
	explorer: ExplorerState,
	attempts: u8,
	crashes: Vec<Crash>,
}

impl Fallback {
	pub fn reason(&self) -> Reason {
		self.reason
	}

	fn new(Reason: Reason, Crashes: Vec<Crash>) -> Fallback {
		Fallback { reason: Reason, step: FbStep::Persist, cleared: None, explorer: ExplorerState::Unknown, attempts: 0, crashes: Crashes }
	}

	fn needs_message(&self) -> bool {
		(self.reason.deletes_value() && self.cleared == Some(false)) || self.explorer == ExplorerState::Failed
	}

	fn action(&mut self) -> Action {
		loop {
			match self.step {
				FbStep::Persist => return Action::WriteState(Persist::FallbackStart { reason: self.reason, crashes: self.crashes.clone() }),
				FbStep::Release => return Action::ReleaseIdentity,
				FbStep::Clear if self.reason.deletes_value() => return Action::ClearShellValue,
				FbStep::Clear => self.step = FbStep::Kill,
				FbStep::Kill => return Action::KillHost,
				FbStep::Restore => return Action::RestoreWorkAreas,
				FbStep::Taskbar => return Action::ShowTaskbar,
				FbStep::Probe => return Action::ProbeExplorer,
				FbStep::Start => return Action::StartExplorer,
				FbStep::Wait => return Action::WaitExplorerUp { ms: EXPLORER_WAIT_MS },
				FbStep::Final => {
					return Action::WriteState(Persist::FallbackEnd {
						reason: self.reason,
						cleared: self.cleared == Some(true) || !self.reason.deletes_value(),
						explorer_up: matches!(self.explorer, ExplorerState::AlreadyUp | ExplorerState::Started),
					});
				}
				FbStep::Message if self.needs_message() => {
					return Action::ShowMessage(Message {
						value_left: self.reason.deletes_value() && self.cleared == Some(false),
						explorer_down: self.explorer == ExplorerState::Failed,
					});
				}
				FbStep::Message => self.step = FbStep::Exit,
				FbStep::Exit => return Action::Exit { code: if self.explorer == ExplorerState::Failed { 1 } else { 0 } },
			}
		}
	}

	fn expects(&self) -> ActionKind {
		match self.step {
			FbStep::Persist | FbStep::Final => ActionKind::WriteState,
			FbStep::Release => ActionKind::ReleaseIdentity,
			FbStep::Clear => ActionKind::ClearShellValue,
			FbStep::Kill => ActionKind::KillHost,
			FbStep::Restore => ActionKind::RestoreWorkAreas,
			FbStep::Taskbar => ActionKind::ShowTaskbar,
			FbStep::Probe => ActionKind::ProbeExplorer,
			FbStep::Start => ActionKind::StartExplorer,
			FbStep::Wait => ActionKind::WaitExplorerUp,
			FbStep::Message => ActionKind::ShowMessage,
			FbStep::Exit => ActionKind::Exit,
		}
	}

	fn done(&mut self, IsOk: bool) -> Action {

		self.step = match self.step {
			FbStep::Persist => FbStep::Release,
			FbStep::Release => FbStep::Clear,
			FbStep::Clear => {
				self.cleared = Some(IsOk);
				FbStep::Kill
			}
			FbStep::Kill => FbStep::Restore,
			FbStep::Restore => FbStep::Taskbar,
			FbStep::Taskbar => FbStep::Probe,
			FbStep::Probe => {
				if IsOk {
					self.explorer = ExplorerState::AlreadyUp;
					FbStep::Final
				} else {
					FbStep::Start
				}
			}
			FbStep::Start if IsOk => FbStep::Wait,
			FbStep::Start | FbStep::Wait if IsOk => {
				self.explorer = ExplorerState::Started;
				FbStep::Final
			}
			FbStep::Start | FbStep::Wait => {
				self.attempts += 1;
				if self.attempts < 2 {
					FbStep::Start
				} else {
					self.explorer = ExplorerState::Failed;
					FbStep::Final
				}
			}
			FbStep::Final => FbStep::Message,
			FbStep::Message => FbStep::Exit,
			FbStep::Exit => FbStep::Exit,
		};
		self.action()

	}
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
	pub phase: Phase,
	pub crashes: Vec<Crash>,
	pub(crate) last_seen: Millis,
	pub(crate) build: Option<String>,
}

impl State {
	pub fn new() -> State {
		State { phase: Phase::Init, crashes: Vec::new(), last_seen: 0, build: None }
	}

	pub fn is_done(&self) -> bool {
		matches!(self.phase, Phase::Done(_))
	}

	pub fn outcome(&self) -> Option<Outcome> {
		match self.phase {
			Phase::Done(O) => Some(O),
			_ => None,
		}
	}

	pub fn next_wake_ms(&self, Now: Millis) -> Option<Millis> {
		match &self.phase {
			Phase::Starting { since: Since, .. } => Some((*Since + READY_DEADLINE_MS).saturating_sub(Now).clamp(1, READY_DEADLINE_MS)),
			Phase::Running { .. } => Some(HANG_TICK_MS),
			Phase::Backoff { since: Since, delay: Delay } => Some((*Since + *Delay).saturating_sub(Now).clamp(1, (*Delay).max(1))),
			_ => None,
		}
	}
}

impl Default for State {
	fn default() -> Self {
		State::new()
	}
}

fn launch_actions() -> Vec<Action> {
	vec![Action::ClaimIdentity, Action::StartHost]
}

fn normalize(St: &mut State, Now: Millis) {

	if Now < St.last_seen {
		match &mut St.phase {
			Phase::Starting { since: Since, .. } | Phase::Running { since: Since, .. } | Phase::Backoff { since: Since, .. } => *Since = (*Since).min(Now),
			_ => {}
		}
	}
	for C in &mut St.crashes {
		C.at = C.at.min(Now);
	}
	St.last_seen = Now;

}

pub fn prune(Crashes: &mut Vec<Crash>, Now: Millis) {

	Crashes.retain(|C| C.at <= Now.saturating_add(FUTURE_TOLERANCE_MS) && Now.saturating_sub(C.at) <= LONG_WINDOW_MS);
	for C in Crashes.iter_mut() {
		C.at = C.at.min(Now);
	}
	if Crashes.len() > 32usize {
		let Extra = Crashes.len() - 32usize;
		Crashes.drain(..Extra);
	}

}

pub fn is_crash_loop(Crashes: &[Crash], Now: Millis) -> bool {

	let Recent = Crashes.iter().filter(|C| Now.saturating_sub(C.at) <= CRASH_WINDOW_MS).count();
	if Recent >= CRASH_LIMIT {
		return true;
	}
	if Crashes.len() >= LONG_LIMIT && Crashes.iter().filter(|C| Now.saturating_sub(C.at) <= LONG_WINDOW_MS).count() >= LONG_LIMIT {
		return true;
	}
	if Crashes.len() >= FAST_CRASH_LIMIT {
		let Last = &Crashes[Crashes.len() - FAST_CRASH_LIMIT..];
		if Last.iter().all(|C| C.uptime_ms <= FAST_CRASH_MS && Now.saturating_sub(C.at) <= CRASH_WINDOW_MS) {
			return true;
		}
	}
	false

}

pub fn backoff_for(CrashCount: usize) -> Millis {
	BACKOFF_MS[CrashCount.clamp(1, BACKOFF_MS.len()) - 1]
}

fn enter_fallback(mut St: State, Reason: Reason) -> (State, Vec<Action>) {

	let mut Fb = Fallback::new(Reason, St.crashes.clone());
	let First = Fb.action();
	St.phase = Phase::Fallback(Fb);
	(St, vec![First])

}

fn crashed(mut St: State, Now: Millis, UptimeMs: Millis) -> (State, Vec<Action>) {

	St.crashes.push(Crash { at: Now, uptime_ms: UptimeMs });
	prune(&mut St.crashes, Now);
	if is_crash_loop(&St.crashes, Now) {
		return enter_fallback(St, Reason::CrashLoop);
	}
	let mut Actions = vec![Action::WriteState(Persist::Crashes(St.crashes.clone())), Action::RestoreWorkAreas, Action::ShowTaskbar];
	let Delay = backoff_for(St.crashes.len());
	if Delay == 0 {
		St.phase = Phase::Launching;
		Actions.extend(launch_actions());
	} else {
		St.phase = Phase::Backoff { since: Now, delay: Delay };
	}
	(St, Actions)

}

fn launch(mut St: State) -> (State, Vec<Action>) {

	St.phase = Phase::Launching;
	(St, launch_actions())

}

fn boot(mut St: State, Facts: Facts, Now: Millis) -> (State, Vec<Action>) {

	St.build = Facts.build.clone();
	St.crashes = Facts.crashes.clone();
	prune(&mut St.crashes, Now);
	if Facts.panic {
		if Facts.panic_delegated {
			St.phase = Phase::Done(Outcome::Delegated);
			return (St, vec![Action::Exit { code: 0 }]);
		}
		return enter_fallback(St, Reason::Panic);
	}
	if Facts.another_guard {
		St.phase = Phase::Done(Outcome::AnotherGuard);
		return (St, vec![Action::Exit { code: 0 }]);
	}
	if let Some(R) = Facts.unresolved.filter(|R| R.deletes_value()) {
		return enter_fallback(St, R);
	}
	if Facts.safe_mode {
		return enter_fallback(St, Reason::SafeMode);
	}
	if Facts.shift_held {
		return enter_fallback(St, Reason::UserSkip);
	}
	if is_crash_loop(&St.crashes, Now) {
		return enter_fallback(St, Reason::CrashLoop);
	}
	if Facts.explorer_is_shell {
		St.phase = Phase::Done(Outcome::ExplorerHasShell);
		return (St, vec![Action::Exit { code: 0 }]);
	}
	let mut Actions = Vec::new();
	if Facts.pending_restore {
		Actions.push(Action::RestoreWorkAreas);
		Actions.push(Action::ShowTaskbar);
	}
	if Facts.build_changed {
		St.phase = Phase::SelfTest;
		Actions.push(Action::SelfTest);
		return (St, Actions);
	}
	let (St, More) = launch(St);
	Actions.extend(More);
	(St, Actions)

}

pub fn step(mut St: State, Ev: Event, Now: Millis) -> (State, Vec<Action>) {

	normalize(&mut St, Now);
	match (&Ev, &St.phase) {
		(_, Phase::Done(_)) => return (St, vec![]),
		(Event::PanicRequested, Phase::Fallback(Fb)) => {
			if !Fb.reason.deletes_value() && matches!(Fb.step, FbStep::Persist | FbStep::Release | FbStep::Clear) {
				let mut Fb = Fb.clone();
				Fb.reason = Reason::Panic;
				St.phase = Phase::Fallback(Fb);
			}
			return (St, vec![]);
		}
		(Event::PanicRequested, _) => return enter_fallback(St, Reason::Panic),
		(Event::EscapePressed, Phase::Fallback(_)) => return (St, vec![]),
		(Event::EscapePressed, _) => return enter_fallback(St, Reason::Escape),
		(Event::SessionEnding, _) => {
			St.phase = Phase::Done(Outcome::SessionEnded);
			return (St, vec![Action::Exit { code: 0 }]);
		}
		_ => {}
	}

	match (St.phase.clone(), Ev) {
		(Phase::Init, Event::Boot(Facts)) => boot(St, Facts, Now),

		(Phase::SelfTest, Event::Done { kind: ActionKind::SelfTest, ok: IsOk }) => {
			if IsOk {
				launch(St)
			} else {
				enter_fallback(St, Reason::SelfTestFailed)
			}
		}

		(Phase::Launching, Event::HostStarted { pid: Pid }) => {
			St.phase = Phase::Starting { pid: Pid, since: Now };
			(St, vec![])
		}
		(Phase::Launching, Event::HostSpawnFailed) => crashed(St, Now, 0),

		(Phase::Starting { pid: Pid, since: Since }, Event::HostReady) => {
			St.phase = Phase::Running { pid: Pid, since: Since, hung_ticks: 0 };
			let Ready = Persist::Ready { build: St.build.clone(), crashes: St.crashes.clone() };
			(St, vec![Action::SignalShellReady, Action::WriteState(Ready)])
		}
		(Phase::Starting { pid: Pid, since: Since }, Event::HostExited { pid: P, code: Code }) if P == Pid => {
			if Code == EXIT_ANOTHER_HOST {
				St.phase = Phase::Done(Outcome::AnotherHost);
				(St, vec![Action::ReleaseIdentity, Action::Exit { code: 0 }])
			} else {
				crashed(St, Now, Now.saturating_sub(Since))
			}
		}
		(Phase::Starting { since: Since, .. }, Event::Tick { .. }) => {
			if Now.saturating_sub(Since) >= READY_DEADLINE_MS {
				let Up = Now.saturating_sub(Since);
				let (St, mut Actions) = crashed(St, Now, Up);
				Actions.insert(0, Action::KillHost);
				(St, Actions)
			} else {
				(St, vec![])
			}
		}

		(Phase::Running { pid: Pid, since: Since, .. }, Event::HostExited { pid: P, code: Code }) if P == Pid => {
			let Up = Now.saturating_sub(Since);
			match Code {
				EXIT_LEAVE => enter_fallback(St, Reason::UserExit),
				EXIT_ANOTHER_HOST => {
					St.phase = Phase::Done(Outcome::AnotherHost);
					(St, vec![Action::ReleaseIdentity, Action::Exit { code: 0 }])
				}
				EXIT_RESTART | EXIT_CLEAN if Up > FAST_CRASH_MS => launch(St),
				_ => crashed(St, Now, Up),
			}
		}
		(Phase::Running { pid: Pid, since: Since, hung_ticks: HungTicks }, Event::Tick { host_hung: HostHung }) => {
			let Ticks = if HostHung { HungTicks + 1 } else { 0 };
			if Ticks >= HANG_TICKS {
				let (St, mut Actions) = crashed(St, Now, Now.saturating_sub(Since));
				Actions.insert(0, Action::KillHost);
				(St, Actions)
			} else {
				St.phase = Phase::Running { pid: Pid, since: Since, hung_ticks: Ticks };
				(St, vec![])
			}
		}

		(Phase::Backoff { since: Since, delay: Delay }, Event::Tick { .. }) => {
			if Now.saturating_sub(Since) >= Delay {
				launch(St)
			} else {
				(St, vec![])
			}
		}

		(Phase::Fallback(mut Fb), Event::Done { kind: Kind, ok: IsOk }) if Kind == Fb.expects() => {
			let Next = Fb.done(IsOk);
			if let Action::Exit { .. } = Next {
				St.phase = Phase::Done(Outcome::FellBack(Fb.reason));
			} else {
				St.phase = Phase::Fallback(Fb);
			}
			(St, vec![Next])
		}

		_ => (St, vec![]),
	}

}

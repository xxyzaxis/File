use std::path::{Path, PathBuf};

use crate::beside;
use crate::cli::{Args, Mode, Simulation};
use crate::machine::{Action, ActionKind, Event, Millis, Phase, State, step};
use crate::paths;
use crate::runner::make_facts;
use crate::statefile::{self, ShellStateFile};
use crate::winro;

pub struct Inputs {
	pub shell_value: Result<Option<String>, String>,
	pub override_policy: Result<Option<u32>, String>,
	pub safe_mode: bool,
	pub shift_held: bool,
	pub build: Option<String>,
	pub state: ShellStateFile,
	pub state_path: PathBuf,
	pub host: PathBuf,
	pub host_exists: bool,
}

pub fn gather(Args: &Args) -> Inputs {

	let Dir = paths::state_dir(Args.state_dir.as_deref(), &|K| std::env::var_os(K));
	let StatePath = statefile::path_in(&Dir);
	let state = ShellStateFile::peek(&StatePath);
	let Host = paths::host_exe(Args.host.as_deref(), &state, std::env::current_exe().ok().as_deref());
	let HostExists = std::fs::metadata(&Host).map(|M| M.is_file()).unwrap_or(false);
	Inputs {
		shell_value: winro::read_shell_value(),
		override_policy: winro::read_override_policy(),
		safe_mode: winro::safe_mode(),
		shift_held: winro::shift_held(),
		build: winro::build(),
		state,
		state_path: StatePath,
		host: Host,
		host_exists: HostExists,
	}

}

fn program_name(Command: &str) -> String {

	let First = if let Some(Rest) = Command.strip_prefix('"') { Rest.split('"').next().unwrap_or("") } else { Command.split(' ').next().unwrap_or("") };
	Path::new(First).file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_else(|| "?".into())

}

pub fn render(Inp: &Inputs, Args: &Args, Now: Millis) -> Vec<String> {

	let mut Out = vec![
		"foldwick-shellguard --dry-run".to_string(),
		"Nothing is written, no window is created, no program is started, no hotkey or hook is registered.".to_string(),
		String::new(),
	];
	if let Mode::Beside(Pid) = Args.mode {
		Out.push(format!("Mode: beside-guard for process {Pid} (not probed in a dry run)."));
		Out.push("If the host is alive: wait on its process handle, doing nothing else. When it exits:".into());
		let mut S = beside::BState::Watching;
		let mut Ev = beside::BEvent::HostGone;
		for _ in 0..4 {
			let (Next, Actions) = beside::step(S, Ev);
			for a in &Actions {
				Out.push(format!("  would: {}", a.describe()));
			}
			S = Next;
			Ev = match Actions.first() {
				Some(beside::BAction::ShowTaskbar) => beside::BEvent::Taskbar(beside::TaskbarResult::Shown),
				Some(beside::BAction::ClearPending) => beside::BEvent::PendingCleared,
				_ => break,
			};
		}
		return Out;
	}

	Out.push("Read from this PC (read-only):".into());
	Out.push(match &Inp.shell_value {
		Ok(Some(V)) => format!("  Winlogon Shell value (current user): set (program: {})", program_name(V)),
		Ok(None) => "  Winlogon Shell value (current user): not set, so Windows starts Explorer".into(),
		Err(E) => format!("  Winlogon Shell value (current user): could not be read ({E})"),
	});
	Out.push(match &Inp.override_policy {
		Ok(Some(V)) => format!("  OverrideShellProgram policy: {V}{}", if *V == 1 { " (the organisation sets the shell: the user's value is ignored)" } else { "" }),
		Ok(None) => "  OverrideShellProgram policy: not set".into(),
		Err(E) => format!("  OverrideShellProgram policy: could not be read ({E})"),
	});
	Out.push(format!("  Safe Mode: {}   Shift held now: {}   Windows build: {}", Inp.safe_mode, Inp.shift_held, Inp.build.as_deref().unwrap_or("unknown")));
	Out.push(format!("  State file: {:?}", Inp.state.status));
	Out.push(format!(
		"  Shell host program: {} ({})",
		Inp.host.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
		if Inp.host_exists { "found" } else { "NOT found next to the guard" }
	));
	let WouldStart = matches!(&Inp.shell_value, Ok(Some(_))) && Inp.host_exists;
	Out.push(format!("  Would the host be started by a real run at sign-in: {}", if WouldStart { "yes" } else { "no (see above)" }));
	Out.push("  (A real run also checks whether Explorer already owns the desktop and then starts no host; a dry run does not probe that.)".into());
	Out.push(String::new());

	let ValuePresent = match &Inp.shell_value {
		Ok(V) => Some(V.is_some()),
		Err(_) => None,
	};
	let Facts = make_facts(&Inp.state, Inp.build.clone(), Inp.safe_mode, Inp.shift_held, Args.panic, false, false, ValuePresent, false);
	Out.push("Plan, step by step (every step assumed to succeed; Explorer assumed not to be up yet):".into());
	if Args.panic {
		Out.push("  (--panic first asks a running guard to do this itself and starts nothing if one answers)".into());
	}
	Out.extend(simulate(Facts, Args.simulate, Now));
	Out

}

pub fn simulate(Facts: crate::machine::Facts, Sim: Option<Simulation>, Start: Millis) -> Vec<String> {

	let mut Lines = Vec::new();
	let mut St = State::new();
	let mut T = Start;
	let mut Queue = std::collections::VecDeque::from([Event::Boot(Facts)]);
	let mut N = 0;
	let mut CrashesFed = 0;
	for _ in 0..400 {
		let Some(Ev) = Queue.pop_front() else {
			match (&St.phase, Sim) {
				(Phase::Running { pid: Pid, .. }, Some(Simulation::CrashLoop)) => {
					Lines.push("  -- scenario: the host crashes 1 s after it started, again and again --".into());
					T += 1_000;
					Queue.push_back(Event::HostExited { pid: *Pid, code: 1 });
					CrashesFed += 1;
				}
				(Phase::Running { pid: Pid, .. }, Some(Simulation::UserExit)) => {
					Lines.push("  -- scenario: the user chooses \"Return to Explorer\" (the host exits with code 78) --".into());
					T += 60_000;
					Queue.push_back(Event::HostExited { pid: *Pid, code: crate::machine::EXIT_LEAVE });
				}
				(Phase::Running { .. }, Some(Simulation::Escape)) => {
					Lines.push("  -- scenario: Ctrl+Alt+Shift+E is pressed --".into());
					T += 60_000;
					Queue.push_back(Event::EscapePressed);
				}
				(Phase::Running { .. }, None) => {
					Lines.push("  then: the guard waits on the host's process handle, the escape chord and a 10 s hang check; nothing more happens until one of them fires.".into());
					break;
				}
				(Phase::Backoff { delay: Delay, .. }, _) => {
					T += Delay;
					Queue.push_back(Event::Tick { host_hung: false });
				}
				(Phase::Starting { .. }, _) => Queue.push_back(Event::HostReady),
				_ => break,
			}
			continue;
		};
		let (Next, Actions) = step(St, Ev, T);
		St = Next;
		for a in Actions {
			N += 1;
			Lines.push(format!("  {N:>2}. would: {}", a.describe()));
			match a {
				Action::StartHost => Queue.push_back(Event::HostStarted { pid: 1000 + CrashesFed }),
				Action::Exit { .. } => return Lines,
				Other => {
					let IsOk = Other.kind() != ActionKind::ProbeExplorer;
					Queue.push_back(Event::Done { kind: Other.kind(), ok: IsOk });
				}
			}
		}
		if let Some(O) = St.outcome() {
			Lines.push(format!("  (ended: {O:?})"));
			break;
		}
	}
	Lines

}

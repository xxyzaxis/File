use std::collections::VecDeque;

use crate::machine::{Action, Event, Facts, Outcome, Phase, State, step};
use crate::statefile::ShellStateFile;
use crate::sys::{HostLaunch, Sys, Wait};

pub struct RunConfig {
	pub launch: HostLaunch,
	pub panic: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct RunReport {
	pub outcome: Option<Outcome>,
	pub exit_code: i32,
}

#[allow(clippy::too_many_arguments)]
pub fn make_facts(
	File: &ShellStateFile,
	Build: Option<String>,
	SafeMode: bool,
	ShiftHeld: bool,
	Panic: bool,
	PanicDelegated: bool,
	AnotherGuard: bool,
	ValuePresent: Option<bool>,
	ExplorerIsShell: bool,
) -> Facts {
	Facts {
		safe_mode: SafeMode,
		explorer_is_shell: ExplorerIsShell,
		shift_held: ShiftHeld,
		panic: Panic,
		panic_delegated: PanicDelegated,
		another_guard: AnotherGuard,
		pending_restore: File.pending_restore() || File.is_corrupt(),
		build_changed: !(Build.is_some() && File.last_known_good_build().map(str::to_owned) == Build),
		unresolved: File.unresolved().filter(|_| ValuePresent != Some(false)),
		crashes: File.crashes(),
		build: Build,
	}
}

pub fn gather_facts(Sys: &mut Sys, Cfg: &RunConfig, File: &ShellStateFile) -> Facts {

	let Build = Sys.session.build();
	let PanicDelegated = Cfg.panic && Sys.session.signal_running_guard_panic();
	let AnotherGuard = !Cfg.panic && !Sys.session.claim_guard_instance();
	let ValuePresent = Sys.registry.read_shell_value().ok().map(|V| V.is_some());
	let (SafeMode, ShiftHeld) = (Sys.session.safe_mode(), Sys.session.shift_held());
	let ExplorerIsShell = !Cfg.panic && !AnotherGuard && Sys.procs.explorer_owns_shell_window();
	make_facts(File, Build, SafeMode, ShiftHeld, Cfg.panic, PanicDelegated, AnotherGuard, ValuePresent, ExplorerIsShell)

}

struct Runner<'s, 'a> {
	sys: &'s mut Sys<'a>,
	cfg: &'s RunConfig,
	start_corrupt: bool,
	exit_code: i32,
	log: &'s mut dyn FnMut(&str),
}

impl Runner<'_, '_> {
	fn update(&mut self, Change: impl FnOnce(&mut ShellStateFile) -> bool) -> bool {

		let mut File = self.sys.store.load();
		if !Change(&mut File) {
			return true;
		}
		match self.sys.store.save(&File) {
			Ok(()) => true,
			Err(E) => {
				(self.log)(&format!("state file not written: {E}"));
				false
			}
		}

	}

	fn forget_host(&mut self) {
		self.update(|F| {
			let Had = F.host_pid().is_some();
			F.set_host_pid(None);
			Had
		});
	}

	fn exec(&mut self, action: &Action) -> Option<Event> {

		(self.log)(&format!("action: {}", action.describe()));
		let Kind = action.kind();
		let IsOk = match action {
			Action::ClaimIdentity => self.sys.session.create_shell_ready_event().map_err(|E| (self.log)(&format!("ShellReadyEvent: {E}"))).is_ok(),
			Action::StartHost => {
				return Some(match self.sys.procs.spawn_host(&self.cfg.launch) {
					Ok(Pid) => {
						self.update(|F| {
							F.set_host_pid(Some(Pid));
							true
						});
						Event::HostStarted { pid: Pid }
					}
					Err(E) => {
						(self.log)(&format!("the host did not start: {E}"));
						Event::HostSpawnFailed
					}
				});
			}
			Action::SignalShellReady => self.sys.session.signal_shell_ready().map_err(|E| (self.log)(&format!("ShellReadyEvent: {E}"))).is_ok(),
			Action::ReleaseIdentity => {
				self.sys.session.release_identity();
				true
			}
			Action::ClearShellValue => match self.sys.registry.delete_shell_value() {
				Ok(WasThere) => {
					(self.log)(if WasThere { "the Shell value is deleted" } else { "there was no Shell value" });
					true
				}
				Err(E) => {
					(self.log)(&format!("the Shell value could not be deleted: {E}"));
					false
				}
			},
			Action::KillHost => {
				self.sys.procs.kill_host();
				self.forget_host();
				true
			}
			Action::RestoreWorkAreas => {
				let Saved = self.sys.store.load().original_work_areas();
				let R = self.sys.workarea.restore(&Saved);
				if let Err(E) = &R {
					(self.log)(&format!("work areas not restored: {E}"));
				} else {
					let AssumePending = self.start_corrupt;
					self.update(|F| {
						let Pending = F.pending_restore() || AssumePending;
						if Pending {
							F.set_pending_restore(false);
						}
						Pending
					});
				}
				R.is_ok()
			}
			Action::ShowTaskbar => match self.sys.taskbar.show_windows_taskbar() {
				Ok(_) => true,
				Err(E) => {
					(self.log)(&format!("taskbar not shown: {E}"));
					false
				}
			},
			Action::ProbeExplorer => self.sys.procs.explorer_shell_up(0),
			Action::StartExplorer => match self.sys.procs.start_explorer() {
				Ok(()) => true,
				Err(E) => {
					(self.log)(&format!("explorer.exe did not start: {E}"));
					false
				}
			},
			Action::WaitExplorerUp { ms: Ms } => self.sys.procs.explorer_shell_up(*Ms),
			Action::SelfTest => self.sys.procs.host_self_test(&self.cfg.launch),
			Action::WriteState(P) => self.update(|F| {
				F.apply(P);
				true
			}),
			Action::ShowMessage(M) => {
				self.sys.ui.message(*M);
				true
			}
			Action::Exit { code: Code } => {
				self.exit_code = *Code;
				return None;
			}
		};
		Some(Event::Done { kind: Kind, ok: IsOk })

	}
}

pub fn run_guard(Sys: &mut Sys, Cfg: &RunConfig, Log: &mut dyn FnMut(&str)) -> RunReport {

	let File = Sys.store.load();
	(Log)(&format!("state file: {:?}", File.status));
	let Facts = gather_facts(Sys, Cfg, &File);
	(Log)(&format!("facts: {Facts:?}"));
	if !Cfg.panic && !Facts.another_guard && let Err(E) = Sys.hotkey.arm() {
		(Log)(&format!("the escape chord could not be armed: {E}"));
	}

	if Cfg.panic && !Facts.panic_delegated && let Some(Pid) = File.host_pid() {
		Sys.procs.adopt_host(Pid, &Cfg.launch.exe);
	}
	let mut R = Runner { sys: Sys, cfg: Cfg, start_corrupt: File.is_corrupt(), exit_code: 0, log: Log };
	let mut state = State::new();
	let mut Queue: VecDeque<Event> = VecDeque::from([Event::Boot(Facts)]);
	loop {
		while let Some(Ev) = Queue.pop_front() {
			let Now = R.sys.clock.now_ms();
			(R.log)(&format!("event: {}", short(&Ev)));
			let (Next, Actions) = step(state, Ev, Now);
			state = Next;
			for a in &Actions {
				if let Some(E) = R.exec(a) {
					Queue.push_back(E);
				}
			}
			if state.is_done() {
				return RunReport { outcome: state.outcome(), exit_code: R.exit_code };
			}
		}
		let Now = R.sys.clock.now_ms();
		let Extra = R.sys.hotkey.waitable();
		let Ev = match R.sys.procs.wait(Extra, state.next_wake_ms(Now)) {
			Wait::HostExited { pid: Pid, code: Code } => {
				R.forget_host();
				if R.sys.session.session_ending() { Event::SessionEnding } else { Event::HostExited { pid: Pid, code: Code } }
			}
			Wait::HostReady => Event::HostReady,
			Wait::Extra => {
				if R.sys.session.session_ending() {
					Event::SessionEnding
				} else if R.sys.hotkey.take_pressed() {
					Event::EscapePressed
				} else {
					continue;
				}
			}
			Wait::Timeout => Event::Tick { host_hung: matches!(state.phase, Phase::Running { .. }) && R.sys.procs.host_hung() },
		};
		Queue.push_back(Ev);
	}

}

fn short(Ev: &Event) -> String {
	match Ev {
		Event::Boot(_) => "Boot".into(),
		Event::Done { kind: Kind, ok: IsOk } => format!("Done({Kind:?}, {IsOk})"),
		Other => format!("{Other:?}"),
	}
}

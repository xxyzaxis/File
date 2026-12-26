#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Facts {
	pub default_fm: bool,
	pub catch_explorer: bool,
	pub background: bool,
	pub start_with_windows: bool,
	pub dock: bool,
	pub shell: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
	Beside,
	Instead,
	WithDock,
	Shell,
}

impl Mode {
	pub const ALL: [Mode; 4] = [Mode::Beside, Mode::Instead, Mode::WithDock, Mode::Shell];
}

pub fn mode_of(F: &Facts) -> Option<Mode> {

	let Shell = F.shell.unwrap_or(false);
	match (F.default_fm, F.catch_explorer, F.background, F.dock, Shell) {
		(false, false, _, false, false) => Some(Mode::Beside),
		(true, true, true, false, false) => Some(Mode::Instead),
		(true, true, true, true, false) => Some(Mode::WithDock),
		(true, _, _, true, true) => Some(Mode::Shell),
		_ => None,
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Plan {
	pub default_fm: Option<bool>,
	pub catch_explorer: Option<bool>,
	pub background: Option<bool>,
	pub start_with_windows: Option<bool>,
	pub dock: Option<bool>,
	pub shell: Option<bool>,
	pub dock_kept_for_now: bool,
}

pub fn plan(To: Mode, Now: &Facts, RunningAsShell: bool) -> Plan {

	let mut P = Plan::default();
	let Set = |Slot: &mut Option<bool>, Current: bool, Want: bool| {
		if Current != Want {
			*Slot = Some(Want);
		}
	};
	let (Fm, Catch, Bg, Start, Dock, Shell) = match To {
		Mode::Beside => (false, false, None, None, false, false),
		Mode::Instead => (true, true, Some(true), Some(true), false, false),
		Mode::WithDock => (true, true, Some(true), Some(true), true, false),
		Mode::Shell => (true, true, Some(true), None, true, true),
	};
	let Start = Start.filter(|_| !cfg!(target_os = "linux"));
	Set(&mut P.default_fm, Now.default_fm, Fm);
	Set(&mut P.catch_explorer, Now.catch_explorer, Catch);
	if let Some(Bg) = Bg {
		Set(&mut P.background, Now.background, Bg);
	}
	if let Some(Start) = Start {
		Set(&mut P.start_with_windows, Now.start_with_windows, Start);
	}
	if !Dock && Now.dock && RunningAsShell {
		P.dock_kept_for_now = true;
	} else {
		Set(&mut P.dock, Now.dock, Dock);
	}
	if let Some(On) = Now.shell {
		Set(&mut P.shell, On, Shell);
	}
	P

}

pub fn facts(S: &crate::settings::Settings, DefaultFm: bool, StartWithWindows: bool, Shell: Option<bool>) -> Facts {
	Facts { default_fm: DefaultFm, catch_explorer: S.catch_explorer_windows, background: S.run_in_background, start_with_windows: StartWithWindows, dock: S.dock_enabled, shell: Shell }
}

pub fn apply_settings(S: &mut crate::settings::Settings, Plan: &Plan) {

	if let Some(V) = Plan.catch_explorer {
		S.catch_explorer_windows = V;
	}
	if let Some(V) = Plan.background {
		S.run_in_background = V;
	}
	if let Some(V) = Plan.dock {
		S.dock_enabled = V;
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn facts(DefaultFm: bool, CatchExplorer: bool, Background: bool, Dock: bool, Shell: bool) -> Facts {
		Facts { default_fm: DefaultFm, catch_explorer: CatchExplorer, background: Background, start_with_windows: false, dock: Dock, shell: Some(Shell) }
	}

	#[test]
	fn the_switches_make_one_mode_or_custom() {

		assert_eq!(mode_of(&Facts::default()), Some(Mode::Beside));
		assert_eq!(plan(Mode::Instead, &Facts::default(), false).start_with_windows, (!cfg!(target_os = "linux")).then_some(true));
		assert_eq!(mode_of(&facts(false, false, true, false, false)), Some(Mode::Beside), "running in the background alone is still beside");
		assert_eq!(mode_of(&facts(true, true, true, false, false)), Some(Mode::Instead));
		assert_eq!(mode_of(&facts(true, true, true, true, false)), Some(Mode::WithDock));
		assert_eq!(mode_of(&facts(true, true, true, true, true)), Some(Mode::Shell));
		assert_eq!(mode_of(&facts(false, false, false, true, false)), None);
		assert_eq!(mode_of(&facts(true, false, false, false, false)), None);
		assert_eq!(mode_of(&Facts { shell: None, ..facts(true, true, true, true, false) }), Some(Mode::WithDock));

	}

	#[test]
	fn choosing_a_mode_makes_the_switches_read_as_that_mode() {

		let Starts = [Facts::default(), facts(false, false, false, false, false), facts(true, true, true, true, true), facts(false, false, false, true, false), facts(true, false, true, false, false)];
		for Now in Starts {
			for To in Mode::ALL.into_iter().filter(|M| *M != Mode::Shell || Now.shell.is_some()) {
				let P = plan(To, &Now, false);
				let After = Facts {
					default_fm: P.default_fm.unwrap_or(Now.default_fm),
					catch_explorer: P.catch_explorer.unwrap_or(Now.catch_explorer),
					background: P.background.unwrap_or(Now.background),
					start_with_windows: P.start_with_windows.unwrap_or(Now.start_with_windows),
					dock: P.dock.unwrap_or(Now.dock),
					shell: P.shell.or(Now.shell),
				};
				assert_eq!(mode_of(&After), Some(To), "from {Now:?} to {To:?}");
			}
		}

	}

	#[test]
	fn a_mode_changes_only_what_differs() {

		let Now = facts(true, true, true, false, false);
		assert_eq!(plan(Mode::Instead, &Facts { start_with_windows: true, ..Now }, false), Plan::default());
		let P = plan(Mode::WithDock, &Now, false);
		assert_eq!(P, Plan { dock: Some(true), start_with_windows: (!cfg!(target_os = "linux")).then_some(true), ..Plan::default() });
		let P = plan(Mode::Beside, &Now, false);
		assert_eq!((P.background, P.start_with_windows), (None, None));

	}

	#[test]
	fn leaving_the_shell_while_it_runs_keeps_the_dock_until_the_next_sign_in() {

		let Now = facts(true, true, true, true, true);
		let P = plan(Mode::Instead, &Now, true);
		assert_eq!((P.shell, P.dock, P.dock_kept_for_now), (Some(false), None, true));
		let P = plan(Mode::Instead, &Now, false);
		assert_eq!((P.dock, P.dock_kept_for_now), (Some(false), false));

	}

	#[test]
	fn without_a_guard_the_shell_switch_is_not_touched() {

		let Now = Facts { shell: None, ..facts(false, false, false, false, false) };
		assert_eq!(plan(Mode::Shell, &Now, false).shell, None);

	}
}

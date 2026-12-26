pub fn decide(SwitchOn: bool, ExplorerUp: bool, GuardRunning: bool) -> bool {
	SwitchOn && !ExplorerUp && !GuardRunning
}

pub fn looks_at_start(FirstArg: Option<&str>) -> bool {
	FirstArg.is_none_or(|A| !A.starts_with("--") || A.starts_with("--settings="))
}

pub fn restart_if_lost() {

	let Some(Guard) = std::env::current_exe().ok().and_then(|E| fw_win::shell_switch::guard_next_to(&E)) else { return };
	let SwitchOn = fw_win::shell_switch::is_on(&Guard);
	if !SwitchOn {
		if let Some(Dir) = crate::settings::app_dir()
			&& fw_win::desktop_colour::give_back(&Dir)
		{
			log::info!("shell: the user's own desktop colour was written back (foldwick is not the shell any more)");
		}
		return;
	}
	let ExplorerUp = fw_win::shell_switch::explorer_is_shell() || fw_win::explorer_age_ms().is_some();
	if !decide(SwitchOn, ExplorerUp, fw_win::shell_switch::guard_running()) {
		return;
	}
	match fw_win::shell_switch::start_guard(&Guard) {
		Ok(()) => log::warn!("shell: foldwick is this session's shell but no guard ran (an update ends it): the guard was started again"),
		Err(E) => log::error!("shell: foldwick is this session's shell but no guard runs, and it could not be started: {E}"),
	}

}

#[cfg(test)]
mod tests {
	use super::{decide, looks_at_start};

	#[test]
	fn a_settings_start_after_an_update_looks_for_the_guard_too() {

		assert!(looks_at_start(None));
		assert!(looks_at_start(Some(r"C:\Users")));
		assert!(looks_at_start(Some("--settings=dock/dock")), "issue 4907");
		assert!(!looks_at_start(Some("--background")));
		assert!(!looks_at_start(Some("--pick")));

	}

	#[test]
	fn the_guard_is_started_again_only_when_the_session_lost_it() {

		assert!(decide(true, false, false), "shell mode, no Explorer, no guard: the update ended it");
		assert!(!decide(true, false, true), "the guard runs");
		assert!(!decide(true, true, false), "the switch is only set for the next sign-in, Explorer is the shell");
		assert!(!decide(false, false, false), "not shell mode");

	}
}

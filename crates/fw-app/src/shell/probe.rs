use std::io::Write as _;

use fw_win::shellhost::probe::{self, Inputs};

use crate::dock::parts::Part;
use crate::settings::Settings;

pub const ARG: &str = "--shell-probe";

pub fn settings_on(S: &Settings) -> Vec<String> {
	[
		("dock_enabled", S.dock_enabled),
		("dock_reserve", S.dock_reserve),
		("dock_own_start", S.dock_own_start),
		("dock_own_control_centre", S.dock_own_control_centre),
		("shell_desktop_cover", crate::dock::parts::runs(S, Part::Desktop)),
		("shell_win_key", crate::dock::parts::runs(S, Part::WinKey)),
		("shell_own_switcher", crate::dock::parts::runs(S, Part::Switcher)),
		("shell_tray_host", crate::dock::parts::runs(S, Part::TrayHost)),
		("shell_hide_taskbar", crate::dock::parts::runs(S, Part::Taskbar)),
		("shell_volume_keys", crate::dock::parts::runs(S, Part::VolumeKeys)),
	]
	.into_iter()
	.filter(|(_, On)| *On)
	.map(|(Name, _)| Name.to_string())
	.collect()
}

pub fn report(Args: &[String], settings: &Settings) -> String {

	let RequestedMode = super::requested_mode(Args).map(|M| M.name().to_string());
	probe::gather(Inputs { requested_mode: RequestedMode, settings_on: settings_on(settings) }).to_pretty_string()

}

pub fn run() -> i32 {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	let settings = Settings::load_readonly().unwrap_or_default();
	let Text = report(&Args, &settings);
	let mut Out = std::io::stdout().lock();
	let _ = writeln!(Out, "{Text}");
	let _ = Out.flush();
	0

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_settings_that_are_on_are_named_and_the_experimental_one_is_not_by_default() {

		let On = settings_on(&Settings::default());
		assert!(!On.contains(&"shell_desktop_cover".to_string()), "off with the dock");
		assert!(!On.contains(&"dock_enabled".to_string()), "the dock is off by default too");
		assert!(On.contains(&"dock_reserve".to_string()));
		let All = settings_on(&Settings { dock_enabled: true, ..Default::default() });
		assert!(All.contains(&"shell_desktop_cover".to_string()) && All.contains(&"dock_enabled".to_string()), "the one switch brings the parts");
		let Held = settings_on(&Settings { dock_enabled: true, shell_win_key: false, ..Default::default() });
		assert!(!Held.contains(&"shell_win_key".to_string()) && Held.contains(&"shell_tray_host".to_string()));

	}

	#[test]
	fn the_report_is_json_and_carries_what_was_asked() {

		let Text = report(&["--shell-probe".to_string(), "--mode".to_string(), "shell".to_string()], &Settings { dock_enabled: true, ..Default::default() });
		let J: serde_json::Value = serde_json::from_str(&Text).expect("JSON");
		assert_eq!(J["requested_mode"], "shell");
		assert!(J["mode"] == "beside" || J["mode"] == "shell");
		assert!(J["settings_on"].as_array().unwrap().iter().any(|v| v == "shell_desktop_cover"));
		assert!(J["monitors"].as_array().is_some_and(|m| !m.is_empty()));
		assert!(J["guard"]["program"].as_str().is_some_and(|p| p.ends_with(".exe")));

	}
}

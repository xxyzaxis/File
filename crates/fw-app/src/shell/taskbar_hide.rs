use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::*;
use fw_win::taskbar_hide::{self, Config, TaskbarHider};

use crate::dock::parts::{self, Part};
use crate::settings::Settings;

static BAND: Mutex<Option<Option<i32>>> = Mutex::new(None);
static EDGE: Mutex<fw_win::dock::layout::DockEdge> = Mutex::new(fw_win::dock::layout::DockEdge::Bottom);

fn note_band(Band: Option<i32>) -> bool {

	let mut G = BAND.lock().unwrap_or_else(|P| P.into_inner());
	let Changed = *G != Some(Band);
	*G = Some(Band);
	Changed

}

pub(super) fn current_band() -> Option<Option<i32>> {
	*BAND.lock().unwrap_or_else(|P| P.into_inner())
}

pub(super) fn other_bands() -> Vec<(String, i32)> {
	OTHER_BANDS.lock().unwrap_or_else(|P| P.into_inner()).clone()
}

pub fn band_changed(Band: Option<i32>, Cx: &App) {

	let Edge = crate::dock::dock_edge(Cx);
	let Changed = {
		let mut Last = EDGE.lock().unwrap_or_else(|P| P.into_inner());
		let Changed = *Last != Edge;
		*Last = Edge;
		Changed
	};
	if (note_band(Band) || Changed) && let Some(H) = Cx.try_global::<Hiding>() {
		H.hider.set_band_on(Band, Edge);
	}

}

static OTHER_BANDS: Mutex<Vec<(String, i32)>> = Mutex::new(Vec::new());

pub fn other_bands_changed(Bands: Vec<(String, i32)>, Cx: &App) {

	{
		let mut G = OTHER_BANDS.lock().unwrap_or_else(|P| P.into_inner());
		if *G == Bands {
			return;
		}
		G.clone_from(&Bands);
	}
	if let Some(H) = Cx.try_global::<Hiding>() {
		H.hider.set_other_bands(Bands);
	}

}

pub fn in_force(Cx: &App) -> bool {
	Cx.try_global::<Hiding>().is_some_and(|H| H.hider.in_force())
}

struct Hiding {
	hider: TaskbarHider,
	fully_hidden: bool,
}

impl Global for Hiding {}

static STALE_LOOKED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
	Start,
	TurnOff,
	StaleCheck,
	Nothing,
}

pub fn decide(Want: bool, Running: bool, AlreadyLooked: bool) -> Action {
	match (Want, Running) {
		(true, false) => Action::Start,
		(false, true) => Action::TurnOff,
		(false, false) if !AlreadyLooked => Action::StaleCheck,
		_ => Action::Nothing,
	}
}

pub fn on_settings(Cx: &mut App) {

	let Want = Cx.try_global::<Settings>().is_some_and(|S| crate::dock::parts::runs(S, Part::Taskbar));
	match decide(Want, Cx.has_global::<Hiding>(), STALE_LOOKED.load(Ordering::SeqCst)) {
		Action::Start => {
			STALE_LOOKED.store(true, Ordering::SeqCst);
			start(Cx);
		}
		Action::TurnOff => turn_off(Cx),
		Action::StaleCheck => {
			STALE_LOOKED.store(true, Ordering::SeqCst);
			stale_check();
		}
		Action::Nothing => {
			follow_fully_hidden(Cx);
			if Cx.has_global::<Hiding>() {
				fw_win::dock::attention::suppress_min_rect(!keeps_flight(Cx));
			}
		}
	}

}

fn keeps_flight(Cx: &App) -> bool {
	Cx.try_global::<Settings>().is_some_and(|S| S.dock_minimize_flight)
}

fn follow_fully_hidden(Cx: &mut App) {

	let Now = Cx.try_global::<Settings>().is_some_and(|S| S.shell_taskbar_fully_hidden);
	if !Cx.has_global::<Hiding>() || Cx.global::<Hiding>().fully_hidden == Now {
		return;
	}
	Cx.global_mut::<Hiding>().fully_hidden = Now;
	let Some(Dir) = state_dir() else { return };
	let _ = std::thread::Builder::new().name("taskbar-autohide".into()).spawn(move || {
		if Now { fw_win::taskbar_autohide::release(&Dir) } else { fw_win::taskbar_autohide::engage(&Dir) }
	});

}

fn state_dir() -> Option<std::path::PathBuf> {
	crate::settings::path().and_then(|P| P.parent().map(std::path::Path::to_path_buf))
}

fn stale_check() {

	let Some(Dir) = state_dir() else { return };
	let Spawned = std::thread::Builder::new().name("taskbar-stale-check".into()).spawn(move || {
		fw_win::taskbar_autohide::release(&Dir);
		if !taskbar_hide::stale_record_present(&Dir) {
			return;
		}
		log::warn!("taskbar hiding: the setting is off but an earlier run left a record of hidden windows; undoing it");
		let Cfg = Config { state_dir: Dir, guard_exe: taskbar_hide::guard_next_to_exe(), band_px: None, band_known: false };
		match TaskbarHider::start(Cfg) {
			Ok(Hider) => Hider.finish(Duration::from_secs(10)),
			Err(E) => log::warn!("taskbar hiding: the earlier run's record could not be undone: {E}"),
		}
	});
	if let Err(E) = Spawned {
		log::warn!("taskbar hiding: the stale-record check could not start: {E}");
	}

}

fn start(Cx: &mut App) {

	let Some(state_dir) = state_dir() else {
		log::warn!("taskbar hiding: there is no folder for the state file; nothing is hidden");
		crate::dock::parts_status::note(Part::Taskbar, Some(parts::Why::RecordNotSaved));
		return;
	};
	let Band = current_band();
	let FullyHidden = Cx.try_global::<Settings>().is_some_and(|S| S.shell_taskbar_fully_hidden);
	if !FullyHidden {
		let Dir = state_dir.clone();
		let _ = std::thread::Builder::new().name("taskbar-autohide".into()).spawn(move || fw_win::taskbar_autohide::engage(&Dir));
	}
	let Cfg = Config { state_dir, guard_exe: taskbar_hide::guard_next_to_exe(), band_px: Band.flatten(), band_known: Band.is_some() };
	match TaskbarHider::start_on(Cfg, crate::dock::dock_edge(Cx)) {
		Ok(Hider) => {
			Hider.set_wanted(true);
			let Others = OTHER_BANDS.lock().unwrap_or_else(|P| P.into_inner()).clone();
			if !Others.is_empty() {
				Hider.set_other_bands(Others);
			}
			Cx.set_global(Hiding { hider: Hider, fully_hidden: FullyHidden });
			crate::dock::parts_status::note(Part::Taskbar, None);
			fw_win::dock::attention::suppress_min_rect(!keeps_flight(Cx));
		}
		Err(E) => {
			log::warn!("taskbar hiding could not start: {E}");
			crate::dock::parts_status::note(Part::Taskbar, Some(parts::Why::NotStarted));
		}
	}

}

pub fn goes_first(Cx: &App) -> bool {

	let Want = Cx.try_global::<Settings>().is_some_and(|S| crate::dock::parts::runs(S, Part::Taskbar));
	goes_first_when(Cx.has_global::<Hiding>(), Want)

}

pub fn goes_first_when(Running: bool, Want: bool) -> bool {
	Running && !Want
}

pub fn fault(Cx: &App) -> Option<taskbar_hide::Fault> {
	Cx.try_global::<Hiding>().and_then(|H| H.hider.fault())
}

fn turn_off(Cx: &mut App) {

	crate::dock::parts_status::note(Part::Taskbar, None);
	fw_win::dock::attention::suppress_min_rect(false);
	let Hiding { hider: Hider, .. } = Cx.remove_global::<Hiding>();
	Hider.set_wanted(false);
	let Dir = state_dir();
	std::thread::spawn(move || {
		Hider.stop(Duration::from_secs(5));
		if let Some(Dir) = Dir {
			fw_win::taskbar_autohide::release(&Dir);
		}
	});

}

pub fn release_autohide_now() {

	let Some(Dir) = state_dir() else { return };
	let (Tx, Rx) = std::sync::mpsc::channel();
	let Spawned = std::thread::Builder::new().name("taskbar-autohide".into()).spawn(move || {
		fw_win::taskbar_autohide::release(&Dir);
		let _ = Tx.send(());
	});
	if Spawned.is_ok() {
		let _ = Rx.recv_timeout(Duration::from_secs(2));
	}

}

pub fn stop(Cx: &mut App) {

	fw_win::dock::attention::suppress_min_rect(false);
	if !Cx.has_global::<Hiding>() {
		return;
	}
	let Hiding { hider: Hider, .. } = Cx.remove_global::<Hiding>();
	Hider.stop(Duration::from_secs(3));

}

#[cfg(test)]
mod tests {
	use super::{Action, current_band, decide, note_band};
	use crate::settings::Settings;

	#[test]
	fn the_wiring_starts_hides_turns_off_and_looks_for_a_stale_record_once_when_the_setting_is_off() {

		assert_eq!(decide(true, false, false), Action::Start);
		assert_eq!(decide(true, false, true), Action::Start);
		assert_eq!(decide(true, true, false), Action::Nothing, "already running");
		assert_eq!(decide(false, true, true), Action::TurnOff);
		assert_eq!(decide(false, false, false), Action::StaleCheck, "the setting off at the first look: undo an earlier host's record");
		assert_eq!(decide(false, false, true), Action::Nothing, "and only once per process");

	}

	#[test]
	fn the_taskbar_is_shown_before_the_other_parts_go_and_hidden_after_they_are_in_place() {

		use super::goes_first_when;
		assert!(goes_first_when(true, false), "turning off: first");
		assert!(!goes_first_when(false, true), "turning on: last");
		assert!(!goes_first_when(true, true) && !goes_first_when(false, false), "no change: the order does not matter");

	}

	#[test]
	fn the_stale_check_starts_the_worker_only_for_a_state_file_that_holds_a_record() {

		let Text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/shell/taskbar_hide.rs")).unwrap().replace("\r\n", "\n");
		let Body = &Text[Text.find("fn stale_check()").unwrap()..];
		let Body = &Body[..Body.find("\n}\n").unwrap()];
		let Present = Body.find("stale_record_present").expect("looks for a record");
		let Started = Body.find("TaskbarHider::start").expect("starts the worker");
		assert!(Body.contains("std::thread::Builder") && Present < Started, "a thread, and the look comes before the start");

	}

	#[test]
	fn it_comes_with_the_dock_switch_unless_its_own_value_holds_it_off() {

		use super::{Part, parts::runs};
		assert!(!runs(&Settings::default(), Part::Taskbar), "the dock is off: Windows' taskbar is left alone");
		assert!(!runs(&Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap(), Part::Taskbar));
		let On = Settings { dock_enabled: true, ..Default::default() };
		assert!(runs(&On, Part::Taskbar));
		let Back = Settings::parse_lenient_pub(&toml::to_string(&On).unwrap()).unwrap();
		assert!(runs(&Back, Part::Taskbar));
		assert!(!runs(&Settings::parse_lenient_pub("dock_enabled = true\nshell_hide_taskbar = false\n").unwrap(), Part::Taskbar));

	}

	#[test]
	fn the_work_area_follows_the_switch_and_no_environment_variable_is_read() {

		let Text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/shell/taskbar_hide.rs")).unwrap();
		let Code: String = Text.lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
		let BeforeTests = &Code[..Code.find("#[cfg(test)]").unwrap()];
		assert!(!BeforeTests.contains("env::var"), "the switch is the switch: no variable decides the work area any more");
		assert!(!BeforeTests.contains("FOLDWICK_TASKBAR_WORKAREA"));

	}

	#[test]
	fn the_docks_band_is_remembered_and_only_a_change_is_passed_on() {

		assert_eq!(current_band(), None, "before the dock has said anything: unknown, which is not the same as no band");
		assert!(note_band(Some(78)), "the first word is news");
		assert_eq!(current_band(), Some(Some(78)));
		assert!(!note_band(Some(78)), "the same again is not");
		assert!(note_band(Some(92)));
		assert!(note_band(None), "dock_reserve switched off is a change, too");
		assert_eq!(current_band(), Some(None), "said, and it is none");
		assert!(!note_band(None));

	}

	#[test]
	fn the_report_names_the_setting_only_when_it_is_on() {

		use crate::shell::probe::settings_on;
		assert!(!settings_on(&Settings::default()).contains(&"shell_hide_taskbar".to_string()));
		assert!(settings_on(&Settings { dock_enabled: true, ..Default::default() }).contains(&"shell_hide_taskbar".to_string()));
		assert!(!settings_on(&Settings { dock_enabled: true, shell_hide_taskbar: false, ..Default::default() }).contains(&"shell_hide_taskbar".to_string()));

	}

	#[test]
	fn this_file_changes_no_window_and_no_taskbar_setting_itself() {

		let Text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/shell/taskbar_hide.rs")).unwrap();
		let Code: String = Text.lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
		let BeforeTests = &Code[..Code.find("#[cfg(test)]").unwrap()];
		for Bad in [["Set", "WindowPos"].concat(), ["Show", "Window"].concat(), ["SHApp", "BarMessage"].concat(), ["System", "ParametersInfo"].concat(), ["Reg", "SetValue"].concat(), ["Send", "Message"].concat()] {
			assert!(!BeforeTests.contains(&Bad), "taskbar_hide.rs names {Bad}");
		}

	}
}

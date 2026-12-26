use std::path::PathBuf;

use gpui::*;
use fw_win::dock::ownpins::{self, Changed};
use fw_win::dock::pinorder::Placed;
use fw_win::dock::{DockApp, PinnedApp};

use super::middle::MiddleIsland;

pub fn path() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join(ownpins::FILE))
}

pub fn effective_pins() -> Vec<PinnedApp> {

	static LAST_OWN: std::sync::Mutex<Option<Vec<PinnedApp>>> = std::sync::Mutex::new(None);
	let Some(P) = path() else { return taskbar_pins() };
	ownpins::heal(&P);
	let mut Last = LAST_OWN.lock().unwrap_or_else(|E| E.into_inner());
	match ownpins::effective(&P, |F| F.exists()) {
		ownpins::Effective::Own(Own) => {
			*Last = Some(Own.clone());
			Own
		}
		ownpins::Effective::Unreadable => {
			log::warn!("dock: {} could not be read; the pins shown before stay", P.display());
			Last.clone().unwrap_or_else(taskbar_pins)
		}
		ownpins::Effective::Taskbar => {
			*Last = None;
			taskbar_pins()
		}
	}

}

fn taskbar_pins() -> Vec<PinnedApp> {

	static LAST: std::sync::Mutex<Option<Vec<PinnedApp>>> = std::sync::Mutex::new(None);
	let mut Last = LAST.lock().unwrap_or_else(|E| E.into_inner());
	match fw_win::dock::pins::read_pins_checked() {
		Some(Pins) => {
			*Last = Some(Pins.clone());
			Pins
		}
		None => {
			log::warn!("dock: the taskbar's pins could not be read in time; the pins shown before stay");
			Last.clone().unwrap_or_default()
		}
	}

}

pub fn left_launchers() -> Vec<PinnedApp> {

	static LAST: std::sync::Mutex<Vec<PinnedApp>> = std::sync::Mutex::new(Vec::new());
	let Some(P) = path() else { return Vec::new() };
	let mut Last = LAST.lock().unwrap_or_else(|E| E.into_inner());
	let Loaded = ownpins::load_checked(&P);
	note_screens(&Loaded);
	match Loaded {
		ownpins::Loaded::Found(F) => *Last = F.left_alive(|F| F.exists()),
		ownpins::Loaded::Absent => Last.clear(),
		ownpins::Loaded::Unreadable => {}
	}
	Last.clone()

}

static SCREENS: std::sync::Mutex<Vec<(PinnedApp, String)>> = std::sync::Mutex::new(Vec::new());

fn note_screens(Loaded: &ownpins::Loaded) {

	let mut Last = SCREENS.lock().unwrap_or_else(|E| E.into_inner());
	match Loaded {
		ownpins::Loaded::Found(F) => *Last = F.alive_screens(|F| F.exists()),
		ownpins::Loaded::Absent => Last.clear(),
		ownpins::Loaded::Unreadable => {}
	}

}

pub fn screen_pins(Docks: &[String]) -> Vec<(PinnedApp, Option<String>)> {

	let Given = SCREENS.lock().unwrap_or_else(|E| E.into_inner()).clone();
	if Given.is_empty() {
		return Vec::new();
	}
	let Monitors = fw_win::desktop::monitors::list();
	Given.into_iter().map(|(Pin, Screen)| (Pin, dock_of(&Screen, &Monitors, Docks))).collect()

}

fn dock_of(Screen: &str, Monitors: &[fw_win::desktop::monitors::MonitorInfo], Docks: &[String]) -> Option<String> {
	Monitors.iter().find(|M| M.device_key == Screen).map(|M| M.adapter_name.clone()).filter(|Name| Docks.contains(Name))
}

#[derive(Default)]
struct Islands(Vec<WeakEntity<MiddleIsland>>);

impl Global for Islands {}

pub fn register(Island: WeakEntity<MiddleIsland>, Cx: &mut App) {

	if !Cx.has_global::<Islands>() {
		Cx.set_global(Islands::default());
	}
	let List = &mut Cx.global_mut::<Islands>().0;
	List.retain(|I| I.upgrade().is_some());
	List.push(Island);

}

fn reload_islands(Cx: &mut App) {

	let islands: Vec<WeakEntity<MiddleIsland>> = Cx.try_global::<Islands>().map(|I| I.0.clone()).unwrap_or_default();
	for Island in islands {
		let _ = Island.update(Cx, |Me, Cx| Me.reload_pins(Cx));
	}

}

pub fn set_pinned(App: DockApp, Pin: bool, Cx: &mut App) {

	let KeepScreen = Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_pins_main_only);
	Cx.spawn(async move |Cx| {
		let Done = Cx.background_executor().spawn(async move { apply(&App, Pin, KeepScreen) }).await;
		match Done {
			Ok(Changed::Written) => {
				log::info!("dock: {} {} the dock's own pin list", if Pin { "pinned" } else { "took off" }, if Pin { "to" } else { "from" });
				Cx.update(reload_islands);
			}
			Ok(Changed::Same) => log::info!("dock: the pin list needed no change ({} for the app of the menu)", if Pin { "it is already on it, or cannot be pinned" } else { "it is not on the dock's own list" }),
			Err(E) => log::warn!("dock: cannot change the pin list: {E:?}"),
		}
	})
	.detach();

}

pub fn pin_to_screen(App: DockApp, Dock: Option<String>, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Done = Cx
			.background_executor()
			.spawn(async move {
				let Monitors = fw_win::desktop::monitors::list();
				let Screen = Monitors.into_iter().find(|M| match &Dock {
					Some(Name) => M.adapter_name == *Name,
					None => M.primary,
				});
				match Screen {
					Some(M) => apply_with(|F| F.pin_on(&App, Some(M.device_key), |P| P.exists())),
					None => Ok(Changed::Same),
				}
			})
			.await;
		match Done {
			Ok(Changed::Written) => {
				log::info!("dock: gave a pin to one screen's dock");
				Cx.update(reload_islands);
			}
			Ok(Changed::Same) => log::info!("dock: the pin is that screen's already, or the app cannot be pinned"),
			Err(E) => log::warn!("dock: cannot give the pin to one screen: {E:?}"),
		}
	})
	.detach();
}

pub fn set_order(Placed: Vec<Placed>, Before: Vec<String>, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Done = Cx.background_executor().spawn(async move { apply_with(|F| F.apply_order(&Placed, &Before, |P| P.exists())) }).await;
		match Done {
			Ok(Changed::Written) => log::info!("dock: wrote the dragged order to the dock's own pin list"),
			Ok(Changed::Same) => log::info!("dock: the dragged order needed no change in the pin list"),
			Err(E) => log::warn!("dock: cannot write the dragged order to the pin list: {E:?}"),
		}
		Cx.update(reload_islands);
	})
	.detach();
}

pub fn start_app_dock_state(App: &fw_win::apps::App) -> (bool, bool) {

	use fw_win::dock::startdrag;
	let Shortcut = startdrag::shortcut_of(App);
	let Some(Pin) = startdrag::dock_pin_of(App, Shortcut.as_deref()) else { return (false, false) };
	let Pins = effective_pins();
	let Left = left_launchers();
	(true, startdrag::on_dock_lists(&Pins, &Left, &Pin))

}

pub fn pin_start_app(App: fw_win::apps::App, Cx: &mut App) {
	pin_start_app_then(App, Cx, |_, _| {});
}

pub fn pin_start_app_then(App: fw_win::apps::App, Cx: &mut App, OnDone: impl FnOnce(bool, &mut App) + 'static) {
	Cx.spawn(async move |Cx| {
		let Done = Cx.background_executor().spawn(async move { apply_start_app(&App) }).await;
		let Pinned = match Done {
			Ok(Changed::Written) => {
				log::info!("dock: an app of the Start panel was added to the dock's own pin list");
				Cx.update(reload_islands);
				true
			}
			Ok(Changed::Same) => {
				log::info!("dock: the app dropped on the dock is on the pin list already, or cannot be started again");
				false
			}
			Err(E) => {
				log::warn!("dock: cannot add the dropped app to the pin list: {E:?}");
				false
			}
		};
		let _ = Cx.update(|Cx| OnDone(Pinned, Cx));
	})
	.detach();
}

pub fn unpin_start_app(App: fw_win::apps::App, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Done = Cx.background_executor().spawn(async move { apply_unpin_start_app(&App) }).await;
		match Done {
			Ok(Changed::Written) => {
				log::info!("dock: an app of the Start panel was taken off the dock's own pin list");
				Cx.update(reload_islands);
			}
			Ok(Changed::Same) => log::info!("dock: the app to unpin from the dock is not on the pin list"),
			Err(E) => log::warn!("dock: cannot remove the app from the dock's pin list: {E:?}"),
		}
	})
	.detach();
}

pub fn pin_left_app(App: DockApp, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Done = Cx.background_executor().spawn(async move { apply_with(|F| F.pin_left_app(&App)) }).await;
		left_done(Done, Cx);
	})
	.detach();
}

pub fn unpin_left_to_middle(App: DockApp, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Done = Cx.background_executor().spawn(async move { apply_with(|F| F.pin_middle_app(&App)) }).await;
		match Done {
			Ok(Changed::Written) => {
				log::info!("dock: a launcher of the left island went back to the middle island");
				let _ = Cx.update(reload_islands);
			}
			Ok(Changed::Same) => log::info!("dock: the launcher let go over the middle island is not one of the left island's own"),
			Err(E) => log::warn!("dock: cannot move the launcher to the middle island: {E:?}"),
		}
	})
	.detach();
}

pub fn pin_left_paths(Paths: Vec<PathBuf>, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Done = Cx
			.background_executor()
			.spawn(async move {
				let mut Last = Ok(Changed::Same);
				for Path in Paths {
					let Name = Path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
					let IsDir = Path.is_dir();
					match add_left_path(&Path, IsDir, Name) {
						Ok(Changed::Written) => Last = Ok(Changed::Written),
						Ok(Changed::Same) => {}
						Err(E) => {
							if !matches!(Last, Ok(Changed::Written)) {
								Last = Err(E);
							}
						}
					}
				}
				Last
			})
			.await;
		left_done(Done, Cx);
	})
	.detach();
}

pub fn pin_left_start_app(App: fw_win::apps::App, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Done = Cx
			.background_executor()
			.spawn(async move {
				use fw_win::dock::startdrag;
				let Shortcut = startdrag::shortcut_of(&App);
				let Some(Pin) = startdrag::dock_pin_of(&App, Shortcut.as_deref()) else { return Ok(Changed::Same) };
				left_pin_added(Pin)
			})
			.await;
		left_done(Done, Cx);
	})
	.detach();
}

fn left_done(Done: Result<Changed, ownpins::ChangeError>, Cx: &mut gpui::AsyncApp) {
	match Done {
		Ok(Changed::Written) => {
			log::info!("dock: the left island got a launcher of its own");
			let _ = Cx.update(reload_islands);
		}
		Ok(Changed::Same) => log::info!("dock: what was dropped on the left island is there already, or is nothing that can be started"),
		Err(E) => log::warn!("dock: cannot add what was dropped on the left island: {E:?}"),
	}
}

fn left_pin_added(Pin: PinnedApp) -> Result<Changed, ownpins::ChangeError> {

	let Folder = path().and_then(|P| P.parent().map(|D| D.join("dock-pins")));
	apply_with(move |F| {
		let mut Tried = F.clone();
		if !Tried.pin_left(ownpins::OwnPin::from_pinned(&Pin)) {
			return false;
		}
		if Tried.pins.len() < F.pins.len() {
			*F = Tried;
			return true;
		}
		let Own = match &Folder {
			Some(Dir) => fw_win::dock::startdrag::localized(Pin, Dir),
			None => Pin,
		};
		F.pin_left(ownpins::OwnPin::from_pinned(&Own))
	})

}

fn add_left_path(Path: &std::path::Path, IsDir: bool, Name: String) -> Result<Changed, ownpins::ChangeError> {

	let IsLink = !IsDir && Path.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk"));
	if IsLink {
		let (Link, Shown) = (Path.to_path_buf(), Name.clone());
		let Read = fw_win::sta::call(std::time::Duration::from_secs(15), move || fw_win::dock::pins::pinned_from_shortcut(&Link, &Shown)).flatten();
		if let Some(Pin) = Read {
			return left_pin_added(Pin);
		}
	}
	match desktop_path_pin(Path, IsDir, Name)? {
		Some(Pin) => apply_with(|F| F.pin_left(Pin)),
		None => Ok(Changed::Same),
	}

}

pub fn pin_desktop_virtual(Kind: fw_core::desktop::virtuals::VirtualKind, Name: String, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Done = Cx.background_executor().spawn(async move { apply_desktop_virtual(Kind, Name) }).await;
		match Done {
			Ok(Changed::Written) => {
				log::info!("dock: pinned {Kind:?} to the dock's own pin list");
				Cx.update(reload_islands);
			}
			Ok(Changed::Same) => log::info!("dock: {Kind:?} is already pinned on the dock"),
			Err(E) => log::warn!("dock: cannot pin {Kind:?} to the dock: {E:?}"),
		}
	})
	.detach();
}

pub fn pin_desktop_path(Path: PathBuf, IsDir: bool, Name: String, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Done = Cx.background_executor().spawn(async move { apply_desktop_path(&Path, IsDir, Name) }).await;
		match Done {
			Ok(Changed::Written) => {
				log::info!("dock: pinned desktop item to the dock's own pin list");
				Cx.update(reload_islands);
			}
			Ok(Changed::Same) => log::info!("dock: desktop item is already pinned on the dock or cannot be pinned"),
			Err(E) => log::warn!("dock: cannot pin desktop item to the dock: {E:?}"),
		}
	})
	.detach();
}

fn windows_root() -> PathBuf {
	PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()))
}

fn apply_desktop_virtual(Kind: fw_core::desktop::virtuals::VirtualKind, Name: String) -> Result<Changed, ownpins::ChangeError> {

	use ownpins::{IconRec, LaunchRec, OwnPin};
	use fw_core::desktop::virtuals::VirtualKind;
	let Parsing = Kind.parsing_name();
	let launch = match Kind {
		VirtualKind::ControlPanel => LaunchRec::Exe { path: windows_root().join("System32").join("control.exe"), args: String::new() },
		VirtualKind::UserFiles => {
			let Exe = std::env::current_exe().map_err(|E| ownpins::ChangeError::Disk(E.to_string()))?;
			let Args = fw_win::desktop::items::profile_dir()
				.map(|P| format!("\"{}\"", P.display()))
				.unwrap_or_else(|| Parsing.clone());
			LaunchRec::Exe { path: Exe, args: Args }
		}
		VirtualKind::Network => LaunchRec::Exe { path: windows_root().join("explorer.exe"), args: Parsing.clone() },
		VirtualKind::ThisPc | VirtualKind::RecycleBin => {
			let Exe = std::env::current_exe().map_err(|E| ownpins::ChangeError::Disk(E.to_string()))?;
			LaunchRec::Exe { path: Exe, args: Parsing.clone() }
		}
	};
	let Pin = OwnPin {
		name: Name,
		aumid: Some(format!("foldwick:virtual:{}", Parsing.to_lowercase())),
		exe: None,
		launch,
		icon: IconRec::Shell { name: Parsing },
		screen: None,
	};
	apply_with(|F| F.pin_custom(Pin))

}

fn apply_desktop_path(Path: &std::path::Path, IsDir: bool, Name: String) -> Result<Changed, ownpins::ChangeError> {
	match desktop_path_pin(Path, IsDir, Name)? {
		Some(Pin) => apply_with(|F| F.pin_custom(Pin)),
		None => Ok(Changed::Same),
	}
}

fn desktop_path_pin(Path: &std::path::Path, IsDir: bool, Name: String) -> Result<Option<ownpins::OwnPin>, ownpins::ChangeError> {

	use ownpins::{IconRec, LaunchRec, OwnPin};
	if IsDir {
		let Exe = std::env::current_exe().map_err(|E| ownpins::ChangeError::Disk(E.to_string()))?;
		let Pin = OwnPin {
			name: Name,
			aumid: Some(format!("foldwick:folder:{}", Path.to_string_lossy().to_lowercase())),
			exe: None,
			launch: LaunchRec::Exe { path: Exe, args: format!("\"{}\"", Path.display()) },
			icon: IconRec::File { path: Path.to_path_buf() },
			screen: None,
		};
		return Ok(Some(Pin));
	}
	let Ext = Path.extension().map(|E| E.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
	if Ext == "lnk" || Ext == "url" {
		if let Some(Parsed) = fw_win::dock::pins::pinned_from_shortcut(Path, &Name) {
			let Some(CfgPath) = self::path() else { return Err(ownpins::ChangeError::Disk("no config folder".into())) };
			let Copies = CfgPath.parent().map(|D| D.join("dock-pins"));
			let Pinned = match Copies.as_deref() {
				Some(Dir) => fw_win::dock::startdrag::localized(Parsed, Dir),
				None => Parsed,
			};
			return Ok(Some(OwnPin::from_pinned(&Pinned)));
		}
		if Ext == "url" {
			return Ok(None);
		}
		let Some(CfgPath) = self::path() else { return Err(ownpins::ChangeError::Disk("no config folder".into())) };
		let Copies = CfgPath.parent().map(|D| D.join("dock-pins"));
		let Target = Copies.as_deref().and_then(|Dir| copy_shortcut(Path, Dir)).unwrap_or_else(|| Path.to_path_buf());
		let Pin = OwnPin {
			name: Name,
			aumid: None,
			exe: None,
			launch: LaunchRec::Link { path: Target.clone() },
			icon: IconRec::File { path: Target },
			screen: None,
		};
		return Ok(Some(Pin));
	}
	if Ext == "exe" {
		let Pin = OwnPin {
			name: Name,
			aumid: None,
			exe: Some(Path.to_string_lossy().to_lowercase()),
			launch: LaunchRec::Exe { path: Path.to_path_buf(), args: String::new() },
			icon: IconRec::File { path: Path.to_path_buf() },
			screen: None,
		};
		return Ok(Some(Pin));
	}
	Ok(None)

}

fn apply_start_app(App: &fw_win::apps::App) -> Result<Changed, ownpins::ChangeError> {

	use fw_win::dock::startdrag;
	let Some(path) = path() else { return Err(ownpins::ChangeError::Disk("no config folder".into())) };
	let Shortcut = startdrag::shortcut_of(App);
	let Some(Pin) = startdrag::dock_pin_of(App, Shortcut.as_deref()) else { return Ok(Changed::Same) };
	let Folder = path.parent().map(|D| D.join("dock-pins"));
	let CopyLinks = {
		let Folder = Folder.clone();
		move |Pins: Vec<PinnedApp>| match Folder {
			Some(Dir) => ownpins::localize_links(Pins, |F| copy_shortcut(F, &Dir)),
			None => Pins,
		}
	};
	ownpins::change(&path, read_taskbar_for_seed, CopyLinks, |F| {
		startdrag::add_to_dock(F, &Pin, |P| match &Folder {
			Some(Dir) => startdrag::localized(P, Dir),
			None => P,
		})
	})

}

fn apply_unpin_start_app(App: &fw_win::apps::App) -> Result<Changed, ownpins::ChangeError> {

	use fw_win::dock::startdrag;
	let Shortcut = startdrag::shortcut_of(App);
	let Some(Pin) = startdrag::dock_pin_of(App, Shortcut.as_deref()) else { return Ok(Changed::Same) };
	apply_with(|F| startdrag::remove_from_dock(F, &Pin))

}

fn apply(App: &DockApp, Pin: bool, KeepScreen: bool) -> Result<Changed, ownpins::ChangeError> {
	apply_with(|F| if Pin { pin_from_menu(F, App, KeepScreen, |P| P.exists()) } else { F.unpin(App) })
}

fn pin_from_menu(F: &mut ownpins::PinFile, App: &DockApp, KeepScreen: bool, Exists: impl Fn(&std::path::Path) -> bool) -> bool {
	if KeepScreen { F.pin_with(App, Exists) } else { F.pin_on(App, None, Exists) }
}

fn apply_with(Edit: impl FnOnce(&mut ownpins::PinFile) -> bool) -> Result<Changed, ownpins::ChangeError> {

	let Some(path) = path() else { return Err(ownpins::ChangeError::Disk("no config folder".into())) };
	let Folder = path.parent().map(|D| D.join("dock-pins"));
	let CopyLinks = move |Pins: Vec<PinnedApp>| match Folder {
		Some(Dir) => ownpins::localize_links(Pins, |F| copy_shortcut(F, &Dir)),
		None => Pins,
	};
	ownpins::change(&path, read_taskbar_for_seed, CopyLinks, Edit)

}

const SEED_ATTEMPTS: usize = 3;
const SEED_RETRY_PAUSE: std::time::Duration = std::time::Duration::from_secs(1);

fn retry_attempts<T>(Attempts: usize, mut Attempt: impl FnMut() -> Option<T>, mut Pause: impl FnMut(usize)) -> Option<T> {

	for N in 1..=Attempts {
		if let Some(Value) = Attempt() {
			return Some(Value);
		}
		if N < Attempts {
			Pause(N);
		}
	}
	None

}

fn read_taskbar_for_seed() -> Option<Vec<PinnedApp>> {

	use fw_win::dock::pins;
	let mut UnreadableBefore: Option<Vec<String>> = None;
	loop {
		let Some(Reports) = retry_attempts(
			SEED_ATTEMPTS,
			|| fw_win::sta::call(std::time::Duration::from_secs(15), || pins::inspect_pins(&pins::RealDisk)),
			|Attempt| {
				log::warn!("dock: the shell did not answer with the taskbar's pins in time (attempt {Attempt}/{SEED_ATTEMPTS}); retrying");
				std::thread::sleep(SEED_RETRY_PAUSE);
			},
		) else {
			log::warn!("dock: the shell did not answer with the taskbar's pins in time; nothing is seeded now");
			return None;
		};
		let Apps: Vec<PinnedApp> = Reports.iter().filter_map(|R| R.app.clone()).collect();
		if !Apps.is_empty() {
			log::info!("dock: {} of the taskbar's {} pins are copied to the Dock", Apps.len(), Reports.len());
			return Some(Apps);
		}
		let Listed = match pins::pin_folder() {
			Some(Dir) => match std::fs::read_dir(&Dir) {
				Ok(_) => true,
				Err(E) => E.kind() == std::io::ErrorKind::NotFound,
			},
			None => false,
		};
		let Unreadable: Vec<String> = Reports.iter().filter(|R| R.unreadable()).map(|R| R.file.clone()).collect();
		if ownpins::empty_read_is_believable(Listed, Unreadable.len()) {
			log::info!("dock: the taskbar has no pins that are apps ({} entries, folder listed: {Listed}); the Dock begins with its places only", Reports.len());
			return Some(Apps);
		}
		if Listed && let Some(Before) = &UnreadableBefore {
			if ownpins::unreadable_lasts(Before, &Unreadable) {
				log::warn!("dock: {} of the taskbar's shortcuts cannot be read twice in a row ({}); they are left out and the Dock begins with its places only", Unreadable.len(), Unreadable.join(", "));
				return Some(Apps);
			}
		}
		if !Listed || UnreadableBefore.is_some() {
			log::warn!("dock: the taskbar's pins came back empty but could not be read properly (folder listed: {Listed}, unreadable shortcuts: {}); nothing is seeded", Unreadable.len());
			return None;
		}
		UnreadableBefore = Some(Unreadable);
		std::thread::sleep(SEED_RETRY_PAUSE);
	}

}

fn copy_shortcut(From: &std::path::Path, Dir: &std::path::Path) -> Option<PathBuf> {
	fw_win::dock::startdrag::copy_link_unique(From, Dir)
}

#[cfg(test)]
mod tests {
	use super::{copy_shortcut, dock_of, pin_from_menu, retry_attempts};

	#[test]
	fn pin_to_the_dock_takes_no_screen_away_while_the_pins_are_on_the_main_screen_only() {

		use fw_win::dock::ownpins::PinFile;
		use fw_win::dock::{DockApp, IconSource, Launch};
		let Tool = r"c:\apps\tool.exe";
		let App = DockApp { key: Tool.into(), name: "Tool".into(), pinned: false, launch: Some(Launch::Exe { path: Tool.into(), args: String::new() }), icon: IconSource::Window(1), windows: vec![1], active: false };
		let mut F = PinFile { seeded: true, ..PinFile::default() };
		assert!(F.pin_left_app(&App) && F.pin_on(&App, Some("side".into()), |_| true));
		assert!(!pin_from_menu(&mut F, &App, true, |_| true), "it is on the dock: nothing changes");
		assert_eq!(F.left[0].screen.as_deref(), Some("side"));
		assert!(pin_from_menu(&mut F, &App, false, |_| true));
		assert_eq!(F.left[0].screen, None);

	}

	#[test]
	fn a_pin_of_one_screen_is_on_that_screens_dock_or_on_the_main_one() {

		use fw_win::desktop::monitors::MonitorInfo;
		let Monitor = |Key: &str, Name: &str, Primary: bool| MonitorInfo { device_key: Key.into(), adapter_name: Name.into(), rect: Default::default(), work: Default::default(), primary: Primary, dpi: 96, scale_percent: 100 };
		let Monitors = [Monitor("main", r"\\.\DISPLAY1", true), Monitor("left", r"\\.\DISPLAY2", false)];
		let Docks = [r"\\.\DISPLAY2".to_string()];
		assert_eq!(dock_of("left", &Monitors, &Docks).as_deref(), Some(r"\\.\DISPLAY2"));
		assert_eq!(dock_of("main", &Monitors, &Docks), None);
		assert_eq!(dock_of("gone", &Monitors, &Docks), None);
		assert_eq!(dock_of("left", &Monitors, &[]), None);
		let Again = [Monitor("main", r"\\.\DISPLAY1", true), Monitor("left", r"\\.\DISPLAY5", false)];
		assert_eq!(dock_of("left", &Again, &[r"\\.\DISPLAY5".to_string()]).as_deref(), Some(r"\\.\DISPLAY5"));
		let Swapped = [Monitor("main", r"\\.\DISPLAY1", false), Monitor("left", r"\\.\DISPLAY2", true)];
		let Docks = [r"\\.\DISPLAY1".to_string()];
		assert_eq!(dock_of("main", &Swapped, &Docks).as_deref(), Some(r"\\.\DISPLAY1"));
		assert_eq!(dock_of("left", &Swapped, &Docks), None);

	}

	#[test]
	fn a_shortcut_is_copied_beside_the_pin_file_and_the_original_is_left_alone() {

		let Dir = std::env::temp_dir().join(format!("fw-dockpins-copy-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Original = Dir.join("Original.lnk");
		std::fs::write(&Original, b"link bytes").unwrap();
		let Copies = Dir.join("dock-pins");
		let Copy = copy_shortcut(&Original, &Copies).unwrap();
		assert_eq!(Copy, Copies.join("Original.lnk"));
		assert_eq!(std::fs::read(&Copy).unwrap(), b"link bytes");
		assert_eq!(std::fs::read(&Original).unwrap(), b"link bytes", "the original is untouched");
		assert!(copy_shortcut(&Dir.join("missing.lnk"), &Copies).is_none(), "a shortcut that is not there gives no copy");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_same_named_shortcut_does_not_replace_the_copy_that_is_there() {

		let Dir = std::env::temp_dir().join(format!("fw-dockpins-copy-same-name-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		let First = Dir.join("one");
		let Second = Dir.join("two");
		std::fs::create_dir_all(&First).unwrap();
		std::fs::create_dir_all(&Second).unwrap();
		std::fs::write(First.join("App.lnk"), b"first pin").unwrap();
		std::fs::write(Second.join("App.lnk"), b"second pin").unwrap();
		let Copies = Dir.join("dock-pins");
		let FirstCopy = copy_shortcut(&First.join("App.lnk"), &Copies).unwrap();
		let SecondCopy = copy_shortcut(&Second.join("App.lnk"), &Copies).unwrap();
		assert_eq!(FirstCopy, Copies.join("App.lnk"));
		assert_eq!(SecondCopy, Copies.join("App (2).lnk"));
		assert_eq!(std::fs::read(&FirstCopy).unwrap(), b"first pin", "the copy that was there is untouched");
		assert_eq!(std::fs::read(&SecondCopy).unwrap(), b"second pin");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn retry_attempts_stops_on_success_and_only_pauses_between_failures() {

		let mut Calls = 0usize;
		let mut Pauses = Vec::new();
		let Got = retry_attempts(
			3,
			|| {
				Calls += 1;
				Some(42)
			},
			|N| Pauses.push(N),
		);
		assert_eq!(Got, Some(42));
		assert_eq!(Calls, 1, "a first-try answer does not retry");
		assert!(Pauses.is_empty(), "a first-try answer does not pause");

		let mut Calls = 0usize;
		let mut Pauses = Vec::new();
		let Got = retry_attempts(
			3,
			|| {
				Calls += 1;
				(Calls == 2).then_some(7)
			},
			|N| Pauses.push(N),
		);
		assert_eq!(Got, Some(7));
		assert_eq!(Calls, 2, "stops as soon as an attempt answers");
		assert_eq!(Pauses, vec![1], "pauses once after the timed-out first attempt");

		let mut Calls = 0usize;
		let mut Pauses = Vec::new();
		let Got: Option<i32> = retry_attempts(
			3,
			|| {
				Calls += 1;
				None
			},
			|N| Pauses.push(N),
		);
		assert_eq!(Got, None);
		assert_eq!(Calls, 3, "tries up to the limit before giving up");
		assert_eq!(Pauses, vec![1, 2], "does not pause after the last failed attempt");

		let mut Calls = 0usize;
		let mut Pauses = Vec::new();
		let Got: Option<i32> = retry_attempts(
			0,
			|| {
				Calls += 1;
				Some(1)
			},
			|N| Pauses.push(N),
		);
		assert_eq!(Got, None);
		assert_eq!(Calls, 0);
		assert!(Pauses.is_empty());

	}
}

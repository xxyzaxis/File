use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::settings::Settings;

pub const APP: &str = "foldwick-dock";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
	Stop,
	Restart,
	Reload,
	Snip,
	Size(fw_win::dock::size_live::Msg),
	ToggleNotifications,
	ToggleCalendar,
	Nothing,
}

pub fn parse_command(Line: &str) -> Command {
	match Line.trim() {
		"stop" => Command::Stop,
		"restart" => Command::Restart,
		"reload" => Command::Reload,
		crate::snip::ARG => Command::Snip,
		"notifications" if fw_win::toasts::fake_from_env().is_some() => Command::ToggleNotifications,
		"calendar" if fw_win::toasts::fake_from_env().is_some() => Command::ToggleCalendar,
		Other => fw_win::dock::size_live::parse_message(Other).map_or(Command::Nothing, Command::Size),
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
	Start,
	Stop,
	Reload,
	Nothing,
}

pub fn plan(Wanted: bool, Running: bool) -> Step {
	match (Wanted, Running) {
		(true, false) => Step::Start,
		(true, true) => Step::Reload,
		(false, true) => Step::Stop,
		(false, false) => Step::Nothing,
	}
}

fn disabled_by_environment() -> bool {
	std::env::var_os("FOLDWICK_NO_DOCK").is_some_and(|V| !V.is_empty() && V != "0")
}

pub fn may_send_size() -> bool {
	may_send_size_in(crate::background::side_process(), disabled_by_environment(), std::env::var_os("FOLDWICK_CONFIG_DIR").is_some_and(|D| !D.is_empty()))
}

fn may_send_size_in(SideProcess: bool, NoDock: bool, ConfigDirOverride: bool) -> bool {
	!SideProcess && !NoDock && !ConfigDirOverride
}

pub fn is_running() -> bool {
	fw_win::single_instance::send_to(APP, "ping")
}

fn start_process() -> std::io::Result<()> {

	use std::os::windows::process::CommandExt;

	let Exe = std::env::current_exe()?;
	std::process::Command::new(Exe)
		.arg(super::ARG)
		.stdin(std::process::Stdio::null())
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.creation_flags(0x0000_0008u32 | 0x0000_0200u32)
		.spawn()
		.map(|_| ())

}

static BUSY: Mutex<()> = Mutex::new(());

struct Told {
	started: Option<Instant>,
	keys: Option<Keys>,
}

static TOLD: Mutex<Told> = Mutex::new(Told { started: None, keys: None });

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keys {
	pub reserve: bool,
	pub position: crate::settings::DockPosition,
	pub city: String,
	pub weather_location: bool,
	pub weather_fahrenheit: bool,
	pub look: [u8; 4],
	pub magnify: crate::settings::DockMagnify,
	pub animations: crate::settings::AnimPref,
	pub own_start: bool,
	pub emoji_panel: bool,
	pub emoji_panel_stay_open: bool,
	pub emoji_look: Option<(crate::settings::Lang, Option<String>, u16, crate::settings::MenuMaterial)>,
	pub shell_clip_panel: bool,
	pub own_control_centre: bool,
	pub volume_mixer: bool,
	pub own_calendar: bool,
	pub calendar_weeks: bool,
	pub own_notifications: bool,
	pub status: [Vec<String>; 2],
	pub side_tall: bool,
	pub seasonal: bool,
	pub side_same: bool,
	pub side_size: u8,
	pub other_same: bool,
	pub other_size: u8,
	pub tray_compact: bool,
	pub tray_two_rows: bool,
	pub tray_all_icons: bool,
	pub show_desktop: bool,
	pub clock_seconds: bool,
	pub start_logo_round: bool,
	pub clock_hide_date: bool,
	pub battery_level: bool,
	pub battery_block: bool,
	pub network_speed: bool,
	pub labels: bool,
	pub pins_left: bool,
	pub apps_left: bool,
	pub left_centre: Option<u8>,
	pub merge_left: bool,
	pub hover_previews: bool,
	pub hyperisland: bool,
	pub app_menu: bool,
	pub app_menu_hidden: Vec<String>,
	pub middle_click_close: bool,
	pub gap_menu: bool,
	pub thin_when_maximized: bool,
	pub keep_thin_on_hover: bool,
	pub thin_when_idle: bool,
	pub middle_low: bool,
	pub compact_when_thin: bool,
	pub window_titles: bool,
	pub maximized_backdrop: crate::settings::DockMaximizedBackdrop,
	pub backdrop_always: bool,
	pub unified: bool,
	pub app_theme: Option<(crate::settings::ThemePref, String, String, crate::settings::BackdropPref)>,
	pub start_recommended: bool,
	pub power_skip_confirmation: bool,
	pub start_app_overview: bool,
	pub start_grow: bool,
	pub start_size: u8,
	pub size: super::size_pref::DockSizePref,
	pub all_monitors: bool,
	pub apps_where: crate::settings::DockAppsWhere,
	pub pins_main_only: bool,
	pub all_desktops: bool,
	pub middle_shape: (bool, bool, bool, String, bool, bool, bool),
	pub shell: [bool; 6],
	pub corner_radius: u8,
	pub edge_gap: u8,
	pub icon_gap: u8,
	pub preview_size: u8,
	pub desktop_live_wallpaper: bool,
	pub cursor_blur: (bool, u8, u8, u8, bool, bool),
	pub icon_shadow: bool,
	pub window_title_size: u8,
	pub text_color: String,
	pub app_icon: Option<String>,
}

impl Keys {
	pub fn of(S: &Settings) -> Keys {
		Keys {
			reserve: S.dock_reserve,
			position: S.dock_position,
			city: S.dock_weather_city.trim().to_string(),
			weather_location: S.dock_weather_location,
			weather_fahrenheit: S.dock_weather_fahrenheit,
			look: [S.hg_frost, S.hg_tint, S.hg_refraction, S.hg_saturation],
			magnify: S.dock_magnify,
			animations: S.animations,
			own_start: S.dock_own_start,
			emoji_panel: S.emoji_panel,
			emoji_panel_stay_open: S.emoji_panel_stay_open,
			emoji_look: (S.emoji_panel || S.shell_clip_panel).then(|| (S.language, S.font.clone(), S.text_percent, S.menu_material)),
			shell_clip_panel: S.shell_clip_panel,
			own_control_centre: S.dock_own_control_centre,
			volume_mixer: S.dock_volume_mixer,
			own_calendar: S.dock_own_calendar,
			calendar_weeks: S.dock_calendar_weeks,
			own_notifications: S.dock_own_notifications,
			status: [S.dock_status_order.clone(), S.dock_status_hidden.clone()],
			side_tall: S.dock_side_tall,
			seasonal: crate::seasonal::dock_decorated(S),
			side_same: S.dock_side_same,
			side_size: S.dock_side_size,
			other_same: S.dock_other_same,
			other_size: S.dock_other_size,
			tray_compact: S.dock_tray_compact,
			tray_two_rows: S.dock_tray_two_rows,
			tray_all_icons: S.dock_tray_all_icons,
			show_desktop: S.dock_show_desktop,
			clock_seconds: S.dock_clock_seconds,
			start_logo_round: S.dock_start_logo_round,
			clock_hide_date: S.dock_clock_hide_date,
			battery_level: S.dock_battery_level,
			battery_block: S.dock_battery_block,
			network_speed: S.dock_network_speed,
			labels: S.dock_labels,
			text_color: S.dock_text_color.clone(),
			pins_left: S.dock_pins_left,
			apps_left: S.dock_apps_left,
			left_centre: (S.dock_left_centre || S.dock_apps_left).then_some(S.dock_left_centre_space),
			merge_left: S.dock_merge_left,
			hover_previews: S.dock_hover_previews,
			hyperisland: S.dock_hyperisland,
			app_menu: S.dock_app_menu,
			app_menu_hidden: S.dock_app_menu_hidden.clone(),
			middle_click_close: S.dock_middle_click_close,
			gap_menu: S.dock_gap_menu,
			thin_when_maximized: S.dock_thin_when_maximized,
			keep_thin_on_hover: S.dock_keep_thin_on_hover,
			thin_when_idle: S.dock_thin_when_idle,
			middle_low: S.dock_middle_low,
			compact_when_thin: S.dock_compact_when_thin,
			window_titles: S.dock_window_titles,
			maximized_backdrop: S.dock_maximized_backdrop,
			backdrop_always: S.dock_backdrop_always,
			unified: S.dock_unified,
			app_theme: (S.emoji_panel || S.shell_clip_panel || crate::dock::host::follows_app_theme(S)).then(|| (S.theme, S.theme_folder.clone(), S.accent_color.clone(), S.backdrop)),
			start_recommended: S.dock_start_recommended,
			power_skip_confirmation: S.dock_power_skip_confirmation,
			start_app_overview: S.dock_start_app_overview,
			start_grow: S.dock_start_grow,
			start_size: S.dock_start_size,
			size: S.dock_size,
			all_monitors: S.dock_all_monitors,
			apps_where: S.dock_apps_where,
			middle_shape: (S.dock_hide_recycle_bin, S.dock_hide_downloads, S.dock_running_divider, S.dock_ignored_apps.clone(), S.dock_show_task_manager, S.dock_recent_apps, S.dock_places_main_only),
			pins_main_only: S.dock_pins_main_only,
			all_desktops: S.dock_all_desktops,
			shell: super::parts::run_flags(S),
			corner_radius: S.dock_corner_radius,
			edge_gap: S.dock_edge_gap,
			icon_gap: S.dock_icon_gap,
			preview_size: S.dock_preview_size,
			desktop_live_wallpaper: S.desktop_live_wallpaper,
			cursor_blur: (S.cursor_blur, S.cursor_blur_opacity, S.cursor_blur_length, S.cursor_blur_speed, S.cursor_blur_hide, S.cursor_shake),
			icon_shadow: S.dock_icon_shadow,
			window_title_size: S.dock_window_title_size,
			app_icon: S.app_icon.clone(),
		}
	}
}

pub fn needs_reload(Told: &mut Option<Keys>, Now: Keys) -> bool {

	if Told.as_ref() == Some(&Now) {
		return false;
	}
	*Told = Some(Now);
	true

}

const STARTING: Duration = Duration::from_secs(8);

pub fn may_still_be_starting(Started: Option<Instant>, Now: Instant) -> bool {
	Started.is_some_and(|T| Now.saturating_duration_since(T) < STARTING)
}

fn wait_until_running(Started: Option<Instant>) -> bool {

	while may_still_be_starting(Started, Instant::now()) {
		if is_running() {
			return true;
		}
		std::thread::sleep(Duration::from_millis(100));
	}
	is_running()

}

pub fn sync_process(S: &Settings) {

	if crate::background::side_process() || disabled_by_environment() || std::env::args().nth(1).as_deref() == Some("--pick") {
		return;
	}
	let _one_at_a_time = BUSY.lock().unwrap_or_else(|P| P.into_inner());
	let mut Running = is_running();
	if !Running {
		let Started = TOLD.lock().unwrap_or_else(|P| P.into_inner()).started;
		if may_still_be_starting(Started, Instant::now()) {
			Running = wait_until_running(Started);
		}
	}
	match plan(S.dock_enabled, Running) {
		Step::Start if shell_session_owns_the_dock() => {
			log::info!("dock: foldwick is this session's shell: its guard starts the dock, not this process");
		}
		Step::Start => match start_process() {
			Ok(()) => {
				log::info!("dock: started");
				let mut Told = TOLD.lock().unwrap_or_else(|P| P.into_inner());
				Told.started = Some(Instant::now());
				Told.keys = Some(Keys::of(S));
			}
			Err(E) => log::warn!("dock: cannot start: {E}"),
		},
		Step::Stop if shell_session_owns_the_dock() => {
			log::info!("dock: foldwick is this session's shell: the Dock stays on so the session keeps a taskbar");
			let mut Told = TOLD.lock().unwrap_or_else(|P| P.into_inner());
			Told.started = None;
			Told.keys = None;
		}
		Step::Stop => {
			if tell_to_stop() {
				log::info!("dock: asked to stop");
			} else {
				log::warn!("dock: could not be told to stop; it stops by itself when it reads the settings");
			}
			let mut Told = TOLD.lock().unwrap_or_else(|P| P.into_inner());
			Told.started = None;
			Told.keys = None;
		}
		Step::Reload => {
			let Send = needs_reload(&mut TOLD.lock().unwrap_or_else(|P| P.into_inner()).keys, Keys::of(S));
			if Send {
				let _ = fw_win::single_instance::send_to(APP, "reload");
			}
		}
		Step::Nothing => {}
	}

}

fn tell_to_stop() -> bool {

	for _ in 0..20 {
		if fw_win::single_instance::send_to(APP, "stop") {
			return true;
		}
		std::thread::sleep(Duration::from_millis(100));
		if !is_running() {
			return false;
		}
	}
	false

}

pub fn stop_for_update() {

	if disabled_by_environment() || !is_running() {
		return;
	}
	if tell_to_stop() {
		log::info!("dock: asked to stop for an update");
	}
	for _ in 0..30 {
		std::thread::sleep(Duration::from_millis(100));
		if !is_running() {
			break;
		}
	}
	let mut Told = TOLD.lock().unwrap_or_else(|P| P.into_inner());
	Told.started = None;
	Told.keys = None;

}

pub fn stop_now() -> bool {

	if disabled_by_environment() || !is_running() {
		return false;
	}
	fw_win::single_instance::send_to(APP, "stop")

}

pub fn start_early(S: &Settings) -> bool {

	if !S.dock_enabled || crate::background::side_process() || disabled_by_environment() {
		return false;
	}
	if shell_session_owns_the_dock() {
		log::info!("dock: foldwick is this session's shell: its guard starts the dock, not the sign-in start");
		return false;
	}
	let _one_at_a_time = BUSY.lock().unwrap_or_else(|P| P.into_inner());
	if is_running() {
		return false;
	}
	match start_process() {
		Ok(()) => {
			let mut Told = TOLD.lock().unwrap_or_else(|P| P.into_inner());
			Told.started = Some(Instant::now());
			Told.keys = Some(Keys::of(S));
			true
		}
		Err(E) => {
			log::warn!("dock: cannot start at sign-in: {E}");
			false
		}
	}

}

fn shell_switch_on() -> bool {
	std::env::current_exe().ok().and_then(|E| fw_win::shell_switch::guard_next_to(&E)).is_some_and(|G| fw_win::shell_switch::is_on(&G))
}

fn shell_owns_the_dock(SwitchOn: bool, ExplorerIsShell: bool) -> bool {
	SwitchOn && !ExplorerIsShell
}

pub fn shell_session_owns_the_dock() -> bool {

	if fw_win::shellhost::mode::detect() != fw_win::shellhost::ShellMode::Shell {
		return false;
	}
	let SwitchOn = shell_switch_on();
	shell_session(SwitchOn, true, SwitchOn || fw_win::shell_switch::guard_running())

}

fn shell_session(SwitchOn: bool, RunningAsShell: bool, GuardRunning: bool) -> bool {
	RunningAsShell && (SwitchOn || GuardRunning)
}

pub const MENU_SETTINGS_PREFIX: &str = "\u{1}dock-menu-settings:";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MenuSettings {
	status_hidden: Vec<String>,
	show_desktop: bool,
	tray_compact: bool,
	tray_two_rows: bool,
	tray_all_icons: bool,
	autohide: bool,
	lock_icons: bool,
	labels: bool,
	magnify: crate::settings::DockMagnify,
	hide_recycle_bin: bool,
	hide_downloads: bool,
	show_task_manager: bool,
}

impl MenuSettings {
	pub fn of(S: &Settings) -> Self {
		Self {
			status_hidden: S.dock_status_hidden.clone(),
			show_desktop: S.dock_show_desktop,
			tray_compact: S.dock_tray_compact,
			tray_two_rows: S.dock_tray_two_rows,
			tray_all_icons: S.dock_tray_all_icons,
			autohide: S.dock_autohide,
			lock_icons: S.dock_lock_icons,
			labels: S.dock_labels,
			magnify: S.dock_magnify,
			hide_recycle_bin: S.dock_hide_recycle_bin,
			hide_downloads: S.dock_hide_downloads,
			show_task_manager: S.dock_show_task_manager,
		}
	}

	pub fn apply(self, S: &mut Settings) {

		S.dock_status_hidden = self.status_hidden;
		S.dock_show_desktop = self.show_desktop;
		S.dock_tray_compact = self.tray_compact;
		S.dock_tray_two_rows = self.tray_two_rows;
		S.dock_tray_all_icons = self.tray_all_icons;
		S.dock_autohide = self.autohide;
		S.dock_lock_icons = self.lock_icons;
		S.dock_labels = self.labels;
		S.dock_magnify = self.magnify;
		S.dock_hide_recycle_bin = self.hide_recycle_bin;
		S.dock_hide_downloads = self.hide_downloads;
		S.dock_show_task_manager = self.show_task_manager;

	}

	pub fn encode(&self) -> String {
		format!("{MENU_SETTINGS_PREFIX}{}", serde_json::to_string(self).unwrap_or_default())
	}

	pub fn decode(Msg: &str) -> Option<Self> {
		serde_json::from_str(Msg.trim().strip_prefix(MENU_SETTINGS_PREFIX)?).ok()
	}
}

pub fn tell_main_app(S: &Settings) {

	if !crate::background::DOCK_PROCESS.load(std::sync::atomic::Ordering::Relaxed) {
		return;
	}
	let Msg = MenuSettings::of(S).encode();
	std::thread::spawn(move || {
		let _ = fw_win::single_instance::send_to(&fw_win::single_instance::instance_name(), &Msg);
	});

}

pub fn start_if_wanted(S: &Settings) {

	if !S.dock_enabled || crate::background::side_process() || disabled_by_environment() {
		return;
	}
	let S = S.clone();
	std::thread::spawn(move || sync_process(&S));

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_sign_in_start_leaves_the_dock_to_the_shell_guard() {

		assert!(shell_owns_the_dock(true, false), "shell mode: the guard's host owns the dock");
		assert!(!shell_owns_the_dock(true, true), "switched on during an Explorer session: started as before");
		assert!(!shell_owns_the_dock(false, false) && !shell_owns_the_dock(false, true), "no shell mode: as before");
		assert!(shell_session(false, true, true), "shell mode was turned off for the next sign-in: this session still belongs to the guard");
		assert!(!shell_session(true, false, true), "Explorer is the shell: the Dock switch works as before");
		assert!(!shell_session(false, true, false), "another shell and no guard of ours: the Dock switch works as before");

	}

	#[test]
	fn the_menus_settings_travel_to_the_main_app() {

		let mut Dock = Settings::default();
		Dock.dock_magnify = crate::settings::DockMagnify::Full;
		Dock.dock_autohide = !Dock.dock_autohide;
		Dock.dock_labels = !Dock.dock_labels;
		Dock.dock_status_hidden = vec!["network".to_string()];
		let Msg = MenuSettings::of(&Dock).encode();
		assert!(Msg.starts_with(MENU_SETTINGS_PREFIX) && !Msg.contains('\n'), "one line on the pipe: {Msg}");
		let mut Main = Settings::default();
		Main.dock_enabled = !Dock.dock_enabled;
		MenuSettings::decode(&Msg).expect("the message reads back").apply(&mut Main);
		assert_eq!(MenuSettings::of(&Main), MenuSettings::of(&Dock));
		assert_eq!(Main.dock_enabled, !Dock.dock_enabled, "a setting the menu does not change stays the main app's");
		assert_eq!(MenuSettings::decode("C:\\Users\\x"), None, "a folder to open is not this message");
		assert_eq!(MenuSettings::decode(&format!("{MENU_SETTINGS_PREFIX}{{broken")), None);

	}

	#[test]
	fn messages_are_understood_and_unknown_ones_are_harmless() {

		assert_eq!(parse_command("stop"), Command::Stop);
		assert_eq!(parse_command("stop\r"), Command::Stop);
		assert_eq!(parse_command("  reload "), Command::Reload);
		assert_eq!(parse_command("--snip"), Command::Snip);
		assert_eq!(parse_command("ping"), Command::Nothing);
		assert_eq!(parse_command("hello"), Command::Nothing);
		assert_eq!(parse_command(""), Command::Nothing);
		assert_eq!(parse_command("STOP now"), Command::Nothing);

	}

	#[test]
	fn only_the_real_settings_may_resize_the_real_dock() {

		assert!(may_send_size_in(false, false, false));
		assert!(!may_send_size_in(true, false, false), "a side process");
		assert!(!may_send_size_in(false, true, false), "FOLDWICK_NO_DOCK");
		assert!(!may_send_size_in(false, false, true), "a test copy with its own settings folder");

	}

	#[test]
	fn a_size_message_is_a_command_and_a_malformed_one_is_harmless() {

		use fw_win::dock::size_live::Msg;
		assert_eq!(parse_command("size 12 1250 0"), Command::Size(Msg { stamp: 12, permille: 1250, released: false }));
		assert_eq!(parse_command("size 13 1250 1\r"), Command::Size(Msg { stamp: 13, permille: 1250, released: true }));
		for Bad in ["size", "size 1", "size 1 2", "size a b c", "size 1 1000 5", "sizes 1 1000 0"] {
			assert_eq!(parse_command(Bad), Command::Nothing, "{Bad}");
		}

	}

	#[test]
	fn what_to_do_about_the_dock() {

		assert_eq!(plan(true, false), Step::Start);
		assert_eq!(plan(true, true), Step::Reload);
		assert_eq!(plan(false, true), Step::Stop);
		assert_eq!(plan(false, false), Step::Nothing);

	}

	fn keys(Reserve: bool, City: &str) -> Keys {
		Keys { reserve: Reserve, position: crate::settings::DockPosition::Bottom, city: City.into(), weather_location: false, weather_fahrenheit: false, look: [52, 50, 67, 62], magnify: crate::settings::DockMagnify::Full, animations: crate::settings::AnimPref::System, own_start: true, emoji_panel: false, emoji_panel_stay_open: false, emoji_look: None, shell_clip_panel: false, own_control_centre: true, volume_mixer: false, own_calendar: true, calendar_weeks: false, own_notifications: true, status: Default::default(), side_tall: false, side_same: true, side_size: 100, other_same: true, other_size: 100, tray_compact: false, tray_two_rows: false, tray_all_icons: false, show_desktop: false, clock_seconds: false, start_logo_round: false, battery_level: false, battery_block: false, network_speed: false, labels: false, pins_left: false, apps_left: false, left_centre: None, merge_left: false, seasonal: false, hover_previews: true, hyperisland: false, app_menu: true, app_menu_hidden: Vec::new(), middle_click_close: false, gap_menu: false, thin_when_maximized: true, compact_when_thin: false, window_titles: false, maximized_backdrop: crate::settings::DockMaximizedBackdrop::Off, backdrop_always: false, unified: false, app_theme: None, start_recommended: true, power_skip_confirmation: false, start_app_overview: false, start_grow: true, start_size: 100, size: Default::default(), all_monitors: true, apps_where: crate::settings::DockAppsWhere::All, middle_shape: (false, false, false, String::new(), false, false, false), shell: [false; 6], corner_radius: 24, edge_gap: 4, icon_gap: 10, preview_size: 100, desktop_live_wallpaper: false, cursor_blur: (false, fw_win::cursor_blur::Params::default().opacity, fw_win::cursor_blur::Params::default().length, fw_win::cursor_blur::Params::default().min_speed, fw_win::cursor_blur::Params::default().hide, false), icon_shadow: false, keep_thin_on_hover: false, thin_when_idle: false, middle_low: false, window_title_size: crate::settings::DOCK_WINDOW_TITLE_SIZE, clock_hide_date: false, text_color: String::new(), pins_main_only: false, app_icon: None, all_desktops: false }
	}

	#[test]
	fn the_dock_reads_the_file_again_only_when_a_setting_it_acts_on_changed() {

		let mut Told = None;
		assert!(needs_reload(&mut Told, keys(true, "Ankara")), "never told anything yet");
		assert!(!needs_reload(&mut Told, keys(true, "Ankara")), "an unrelated save");
		assert!(needs_reload(&mut Told, keys(false, "Ankara")));
		assert!(needs_reload(&mut Told, keys(false, "")));
		assert!(!needs_reload(&mut Told, keys(false, "")));

	}

	#[test]
	fn the_look_the_growth_and_the_animations_are_the_docks_to_follow() {

		let Base = Settings::default();
		let K = Keys::of(&Base);
		let mut Told = Some(K.clone());
		assert!(!needs_reload(&mut Told, Keys::of(&Base)), "nothing changed");
		for Change in [
			Settings { hg_frost: 80, ..Base.clone() },
			Settings { hg_tint: 10, ..Base.clone() },
			Settings { hg_refraction: 100, ..Base.clone() },
			Settings { hg_saturation: 0, ..Base.clone() },
			Settings { dock_magnify: crate::settings::DockMagnify::Off, ..Base.clone() },
			Settings { animations: crate::settings::AnimPref::Off, ..Base.clone() },
			Settings { dock_own_start: false, ..Base.clone() },
			Settings { emoji_panel: true, ..Base.clone() },
			Settings { emoji_panel_stay_open: true, ..Base.clone() },
			Settings { shell_clip_panel: true, ..Base.clone() },
			Settings { dock_own_control_centre: false, ..Base.clone() },
			Settings { dock_volume_mixer: true, ..Base.clone() },
			Settings { dock_own_calendar: false, ..Base.clone() },
			Settings { dock_calendar_weeks: true, ..Base.clone() },
			Settings { dock_own_notifications: false, ..Base.clone() },
			Settings { dock_hover_previews: false, ..Base.clone() },
			Settings { dock_app_menu: false, ..Base.clone() },
			Settings { dock_app_menu_hidden: vec!["admin".into()], ..Base.clone() },
			Settings { dock_middle_click_close: true, ..Base.clone() },
			Settings { dock_gap_menu: true, ..Base.clone() },
			Settings { dock_thin_when_maximized: false, ..Base.clone() },
			Settings { dock_keep_thin_on_hover: true, ..Base.clone() },
			Settings { dock_thin_when_idle: true, ..Base.clone() },
			Settings { dock_middle_low: true, ..Base.clone() },
			Settings { dock_compact_when_thin: true, ..Base.clone() },
			Settings { dock_window_titles: true, ..Base.clone() },
			Settings { dock_window_title_size: 14, ..Base.clone() },
			Settings { dock_clock_hide_date: true, ..Base.clone() },
			Settings { dock_text_color: "#FFFFFF".into(), ..Base.clone() },
			Settings { dock_maximized_backdrop: crate::settings::DockMaximizedBackdrop::Blur, ..Base.clone() },
			Settings { dock_backdrop_always: true, ..Base.clone() },
			Settings { dock_unified: true, ..Base.clone() },
			Settings { dock_start_recommended: false, ..Base.clone() },
			Settings { dock_power_skip_confirmation: true, ..Base.clone() },
			Settings { dock_start_app_overview: true, ..Base.clone() },
			Settings { dock_start_grow: false, ..Base.clone() },
			Settings { dock_start_size: 130, ..Base.clone() },
			Settings { dock_size: crate::dock::size_pref::DockSizePref::from_permille(1400), ..Base.clone() },
			Settings { dock_size: crate::dock::size_pref::DockSizePref::from_permille(1050), ..Base.clone() },
			Settings { dock_weather_location: true, ..Base.clone() },
			Settings { dock_weather_fahrenheit: true, ..Base.clone() },
			Settings { dock_all_monitors: false, ..Base.clone() },
			Settings { dock_apps_where: crate::settings::DockAppsWhere::Window, ..Base.clone() },
			Settings { dock_pins_main_only: true, ..Base.clone() },
			Settings { dock_all_desktops: true, ..Base.clone() },
			Settings { dock_status_order: vec!["volume".into(), "network".into()], ..Base.clone() },
			Settings { dock_status_hidden: vec!["security".into()], ..Base.clone() },
			Settings { dock_network_speed: true, ..Base.clone() },
			Settings { dock_side_tall: true, ..Base.clone() },
			Settings { dock_merge_left: true, ..Base.clone() },
			Settings { dock_side_same: false, ..Base.clone() },
			Settings { dock_side_size: 125, ..Base.clone() },
			Settings { dock_other_same: false, ..Base.clone() },
			Settings { dock_other_size: 125, ..Base.clone() },
			Settings { dock_position: crate::settings::DockPosition::Right, ..Base.clone() },
			Settings { dock_hide_recycle_bin: true, ..Base.clone() },
			Settings { dock_hide_downloads: true, ..Base.clone() },
			Settings { dock_places_main_only: true, ..Base.clone() },
			Settings { desktop_live_wallpaper: true, ..Base.clone() },
			Settings { cursor_blur: true, ..Base.clone() },
			Settings { cursor_blur_opacity: 80, ..Base.clone() },
			Settings { cursor_blur_length: 20, ..Base.clone() },
			Settings { cursor_blur_speed: 60, ..Base.clone() },
			Settings { cursor_blur_hide: false, ..Base.clone() },
			Settings { cursor_shake: true, ..Base.clone() },
			Settings { app_icon: Some(r"C:\icons\rf.ico".into()), ..Base.clone() },
		] {
			let mut Told = Some(K.clone());
			assert!(needs_reload(&mut Told, Keys::of(&Change)), "{:?}", Keys::of(&Change));
		}
		let mut Told = Some(K.clone());
		assert!(!needs_reload(&mut Told, Keys::of(&Settings { hg_surface: 99, ..Base.clone() })));
		let Themed = |S: Settings| [
			Settings { theme: crate::settings::ThemePref::Dark, ..S.clone() },
			Settings { theme_folder: "custom".into(), ..S.clone() },
			Settings { accent_color: "#0078D4".into(), ..S.clone() },
			Settings { backdrop: crate::settings::BackdropPref::Solid, ..S },
		];
		for Change in Themed(Base.clone()) {
			let mut Told = Some(K.clone());
			assert!(!needs_reload(&mut Told, Keys::of(&Change)), "{:?}", Keys::of(&Change));
		}
		for Panel in [Settings { emoji_panel: true, ..Base.clone() }, Settings { shell_clip_panel: true, ..Base.clone() }] {
			for Change in Themed(Panel.clone()) {
				let mut Told = Some(Keys::of(&Panel));
				assert!(needs_reload(&mut Told, Keys::of(&Change)));
			}
		}
		let mut Bar = Base;
		Bar.set_dock_backdrop_always(true);
		Bar.dock_bar_app_theme = true;
		let mut Told = Some(Keys::of(&Settings { dock_bar_app_theme: false, ..Bar.clone() }));
		assert!(needs_reload(&mut Told, Keys::of(&Bar)), "the switch itself");
		for Change in Themed(Bar.clone()) {
			let mut Told = Some(Keys::of(&Bar));
			assert!(needs_reload(&mut Told, Keys::of(&Change)), "{:?}", Keys::of(&Change));
		}

	}

	#[test]
	fn the_dock_reads_the_file_again_when_what_runs_changes_and_not_otherwise() {

		use super::super::parts::Part;
		let Base = Settings { dock_enabled: true, ..Default::default() };
		let mut Told = Some(Keys::of(&Base));
		assert!(!needs_reload(&mut Told, Keys::of(&Base)));
		let mut Told = Some(Keys::of(&Base));
		assert!(needs_reload(&mut Told, Keys::of(&Settings { dock_enabled: false, ..Base.clone() })));
		assert_eq!(Keys::of(&Settings { dock_enabled: false, ..Base.clone() }).shell, [false; 6]);
		assert_eq!(Keys::of(&Base).shell, [true; 6]);
		for (I, P) in Part::ALL.into_iter().enumerate() {
			let mut S = Base.clone();
			P.set_own_value(&mut S, false);
			let mut Told = Some(Keys::of(&Base));
			assert!(needs_reload(&mut Told, Keys::of(&S)), "{P:?}");
			let mut Want = [true; 6];
			Want[I] = false;
			assert_eq!(Keys::of(&S).shell, Want);
			let Off = Settings { dock_enabled: false, ..Default::default() };
			let mut OffHeld = Off.clone();
			P.set_own_value(&mut OffHeld, false);
			let mut Told = Some(Keys::of(&Off));
			assert!(!needs_reload(&mut Told, Keys::of(&OffHeld)), "{P:?}: nothing runs either way");
		}

	}

	#[test]
	fn the_keys_are_trimmed_like_the_dock_trims_them() {

		let S = Settings { dock_weather_city: "  Erzincan ".into(), dock_reserve: false, ..Default::default() };
		assert_eq!(Keys::of(&S), keys(false, "Erzincan"));

	}

	#[test]
	fn a_dock_just_started_may_not_have_a_pipe_yet() {

		let T0 = Instant::now();
		assert!(!may_still_be_starting(None, T0));
		assert!(may_still_be_starting(Some(T0), T0 + Duration::from_secs(1)));
		assert!(!may_still_be_starting(Some(T0), T0 + Duration::from_secs(9)));
		assert!(may_still_be_starting(Some(T0 + Duration::from_secs(5)), T0));

	}
}

use fw_win::dock::{ClickAction, DockApp, Launch, Place};

pub fn quick_search_args() -> Vec<String> {
	vec![crate::quick_search::LAUNCH_ARG.to_string()]
}

pub fn place_args(place: Place) -> Vec<String> {
	vec![place.open_argument()]
}

pub(crate) fn run_foldwick(Args: Vec<String>) {
	std::thread::spawn(move || {
		let Exe = match std::env::current_exe() {
			Ok(E) => E,
			Err(E) => {
				log::warn!("dock: cannot find foldwick.exe: {E}");
				return;
			}
		};
		if let Err(E) = std::process::Command::new(Exe).args(&Args).spawn() {
			log::warn!("dock: cannot start foldwick {Args:?}: {E}");
		}
	});
}

pub fn open_quick_search() {
	run_foldwick(quick_search_args());
}

pub fn background_main_args() -> Vec<String> {
	vec![crate::search_pipe::START_ARG.to_string()]
}

pub fn start_main_in_background() {
	run_foldwick(background_main_args());
}

pub fn settings_args() -> Vec<String> {
	vec!["--settings=overview".to_string()]
}

pub fn show_in_folder_args(Path: &std::path::Path) -> Vec<String> {
	vec![format!("/select,{}", Path.display())]
}

pub fn open_place(place: Place) {
	match place {
		Place::TaskManager => open_task_manager(),
		_ => run_foldwick(place_args(place)),
	}
}

pub fn empty_bin() {
	std::thread::spawn(|| {
		fw_win::shell::ensure_com();
		if let Err(E) = fw_win::recycle::empty(true) {
			log::warn!("dock: empty the Recycle Bin: {E:#}");
		}
	});
}

pub fn restore_last_deleted() {
	std::thread::spawn(|| {
		fw_win::shell::ensure_com();
		match fw_win::recycle::latest_item() {
			Ok(Some(It)) => {
				if let Err(E) = fw_win::recycle::restore(std::slice::from_ref(&It)) {
					log::warn!("dock: restore the last deleted item: {E:#}");
				}
			}
			Ok(None) => {}
			Err(E) => log::warn!("dock: list the Recycle Bin: {E:#}"),
		}
	});
}

static TASK_MANAGER: std::sync::Mutex<fw_win::dock::taskmgr::StartGate> = std::sync::Mutex::new(fw_win::dock::taskmgr::StartGate::new());

fn gate_ms() -> u64 {

	use std::sync::LazyLock;
	static START: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);
	START.elapsed().as_millis() as u64

}

pub fn open_task_manager() {
	open_task_manager_using(crate::settings::task_manager_program(), crate::settings::dock_hypertask());
}

pub fn open_task_manager_using(Chosen: Option<std::path::PathBuf>, Hypertask: bool) {

	let Go = TASK_MANAGER.lock().map(|mut G| G.begin(gate_ms())).unwrap_or(false);
	if !Go {
		return;
	}
	let IsChosen = Chosen.is_some();
	let Addon = if Hypertask && !IsChosen { crate::addons::program("hypertask") } else { None };
	let Addon = Addon.map(|Path| addon_launch(Path, crate::i18n::active().code(), crate::settings::theme_override()));
	let Other = Chosen.map(|Path| Launch::Exe { path: Path, args: String::new() }).or(Addon);
	let Front = fw_win::dock::foreground_root();
	fw_win::sta::run(move |_| {
		let Started = match Other {
			Some(launch) => start_other(&launch, Front).or_else(|E| {
				if IsChosen && fw_win::dock::taskmgr::was_cancelled(&E) {
					return Err(E);
				}
				log::warn!("dock: cannot start {}, starting Windows' Task Manager: {E:#}", if IsChosen { "the chosen task manager" } else { "HyperTask" });
				fw_win::dock::launch::start(&fw_win::dock::taskmgr::launch())
			}),
			None => fw_win::dock::launch::start(&fw_win::dock::taskmgr::launch()),
		};
		match Started {
			Ok(()) => {}
			Err(E) if fw_win::dock::taskmgr::was_cancelled(&E) => log::debug!("dock: Task Manager was not started: the prompt was declined"),
			Err(E) => log::warn!("dock: cannot start Task Manager: {E:#}"),
		}
		if let Ok(mut G) = TASK_MANAGER.lock() {
			G.finished(gate_ms());
		}
	});

}

fn start_other(launch: &Launch, Front: isize) -> anyhow::Result<()> {

	if let Launch::Exe { path: Path, .. } = launch {
		anyhow::ensure!(Path.is_file(), "{} is not there", Path.display());
	}
	fw_win::dock::launch::start_and_activate(launch, Front)

}

fn addon_launch(Path: std::path::PathBuf, Lang: &str, Theme: crate::settings::ThemePref) -> Launch {
	Launch::Exe { path: Path, args: format!("--lang {Lang} --theme {}", Theme.code()) }
}

pub fn click_app(App: &DockApp, Foreground: isize) {

	let Action = fw_win::dock::model::click_action(&fw_win::switcher::mru::last_used_first(&App.windows), Foreground, fw_win::window::is_minimized(Foreground));
	let Cursor = fw_win::window::cursor_pos().unwrap_or((0, 0));
	if Action == ClickAction::Start {
		fw_win::look::win::allow_any_foreground();
	}
	perform(Action, App.launch.clone(), None, Cursor, true, |_| {});

}

pub fn click_app_reporting(App: &DockApp, Foreground: isize, Here: Option<super::open_here::Wish>, Done: impl FnOnce(Option<String>) + Send + 'static) {

	let Action = fw_win::dock::model::click_action(&fw_win::switcher::mru::last_used_first(&App.windows), Foreground, fw_win::window::is_minimized(Foreground));
	let Cursor = fw_win::window::cursor_pos().unwrap_or((0, 0));
	if Action == ClickAction::Start {
		fw_win::look::win::allow_any_foreground();
	}
	perform(Action, App.launch.clone(), Here, Cursor, true, Done);

}

pub fn middle_click_app(App: &DockApp, Here: Option<super::open_here::Wish>) {

	let Cursor = fw_win::window::cursor_pos().unwrap_or((0, 0));
	fw_win::look::win::allow_any_foreground();
	perform(fw_win::dock::model::middle_click_action(), App.launch.clone(), Here, Cursor, false, |_| {});

}

pub fn end_task_app(Windows: Vec<fw_win::dock::winops::WinRef>, Name: String) {
	std::thread::spawn(move || {
		let (Ended, Refused) = fw_win::dock::winops::end_task(&Windows);
		log::info!("dock: end task for {Name:?}: {Ended} process(es) ended, {Refused} refused");
	});
}

pub fn close_last_window(App: &DockApp) {
	if let Some(W) = fw_win::dock::winops::refs(&App.windows).first().copied() {
		fw_win::dock::winops::close_window(W);
	}
}

fn perform(Action: ClickAction, launch: Option<Launch>, Here: Option<super::open_here::Wish>, Cursor: (i32, i32), AllowTrayRestore: bool, Done: impl FnOnce(Option<String>) + Send + 'static) {
	std::thread::spawn(move || {
		let Follow = Here.filter(|_| Action == ClickAction::Start && launch.is_some()).map(super::open_here::Wish::begin);
		match perform_in_app(Action, launch.as_ref(), Cursor, AllowTrayRestore) {
			Ok(()) => {
				Done(None);
				if let Some(Follow) = Follow {
					Follow.run();
				}
			}
			Err(E) => {
				log::warn!("dock: {Action:?} failed: {E:#}");
				Done(Some(crate::shellless::start_failure_text(&E)));
			}
		}
	});
}

fn perform_in_app(Action: ClickAction, launch: Option<&Launch>, Cursor: (i32, i32), AllowTrayRestore: bool) -> anyhow::Result<()> {

	if Action == ClickAction::Start && !AllowTrayRestore {
		return match launch {
			Some(L) => fw_win::dock::launch::start(L),
			None => Ok(()),
		};
	}
	if Action == ClickAction::Start
		&& AllowTrayRestore
		&& let Some(L) = launch
		&& let Some(Exe) = fw_win::dock::launch::resolve_tray_chat_program(L)
	{
		if restore_tray_chat_program(&Exe, Cursor) {
			return Ok(());
		}
		return fw_win::dock::launch::start(L);
	}
	fw_win::dock::launch::perform(Action, launch)

}

fn restore_tray_chat_program(Exe: &std::path::Path, Cursor: (i32, i32)) -> bool {

	use fw_win::dock::tray_strip::ClickKind;
	use std::time::{Duration, Instant};

	let mut Clicked = crate::dock::tray_source::click_program(Exe, ClickKind::Left, Cursor);

	if !Clicked && crate::dock::tray_source::has_host() && fw_win::tasklist::has_running_windows_for_program(Exe) {
		let Told = fw_win::tasklist::request_tray_reregister_for_program(Exe);
		if Told > 0 {
			let Deadline = Instant::now() + Duration::from_millis(300);
			while Instant::now() < Deadline {
				std::thread::sleep(Duration::from_millis(30));
				if crate::dock::tray_source::click_program(Exe, ClickKind::Left, Cursor) {
					Clicked = true;
					break;
				}
			}
		}
	}

	if Clicked {
		if let Some(Hwnd) = wait_for_chat_window(Exe, Duration::from_millis(450)) {
			ensure_chat_window_front(Hwnd);
			return true;
		}
		if crate::dock::tray_source::click_program(Exe, ClickKind::LeftDouble, Cursor)
			&& let Some(Hwnd) = wait_for_chat_window(Exe, Duration::from_millis(450))
		{
			ensure_chat_window_front(Hwnd);
			return true;
		}
		if let Some(Hwnd) = fw_win::tasklist::hidden_main_window_of(Exe) {
			fw_win::dock::launch::restore_hidden_main_window(Hwnd);
		}
		return true;
	}

	if let Some(Hwnd) = fw_win::tasklist::hidden_main_window_of(Exe) {
		fw_win::dock::launch::restore_hidden_main_window(Hwnd);
		return true;
	}

	false

}

fn wait_for_chat_window(Exe: &std::path::Path, Limit: std::time::Duration) -> Option<isize> {

	let Deadline = std::time::Instant::now() + Limit;
	loop {
		if let Some(Hwnd) = fw_win::tasklist::window_for_program_matching(Exe) {
			return Some(Hwnd);
		}
		if std::time::Instant::now() >= Deadline {
			return None;
		}
		std::thread::sleep(std::time::Duration::from_millis(25));
	}

}

fn ensure_chat_window_front(Hwnd: isize) {
	if fw_win::window::is_minimized(Hwnd) || fw_win::dock::foreground_root() != Hwnd {
		fw_win::dock::launch::activate(Hwnd);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_search_field_opens_the_quick_search_the_way_the_launch_argument_does() {
		assert_eq!(quick_search_args(), vec!["--quick-search".to_string()]);
	}

	#[test]
	fn the_start_panels_actions_use_the_command_lines_foldwick_understands() {

		assert_eq!(background_main_args(), vec!["--no-window".to_string()]);
		assert_eq!(settings_args(), vec!["--settings=overview".to_string()]);
		assert_eq!(show_in_folder_args(std::path::Path::new(r"C:\Users\x\a b\c.txt")), vec![r"/select,C:\Users\x\a b\c.txt".to_string()]);

	}

	#[test]
	fn task_manager_is_started_on_the_shell_thread_and_not_on_a_thread_of_our_own() {

		let Src = include_str!("actions.rs");
		let Body = Src.split("pub fn open_task_manager_using(").nth(1).and_then(|Rest| Rest.split("\n}").next()).expect("the function is there");
		assert!(Body.contains("fw_win::sta::run("), "the shell call belongs on the shell thread");
		assert!(!Body.contains("thread::spawn"), "a worker that calls the shell becomes an apartment that never pumps");

	}

	#[test]
	fn a_task_manager_that_was_removed_is_an_error_and_not_a_box_of_the_shell() {

		let Gone = std::env::temp_dir().join("fw-no-such-task-manager.exe");
		let E = start_other(&Launch::Exe { path: Gone, args: String::new() }, 0).unwrap_err();
		assert!(E.to_string().contains("is not there"), "{E:#}");
		assert!(!fw_win::dock::taskmgr::was_cancelled(&E), "so Windows' Task Manager opens");

	}

	#[test]
	fn hypertask_gets_the_language_and_theme() {

		let Path = std::path::PathBuf::from(r"C:\data\addons\hypertask\0.1.1\hypertask.exe");
		let launch = addon_launch(Path.clone(), "ru-RU", crate::settings::ThemePref::Black);
		assert_eq!(launch, Launch::Exe { path: Path, args: "--lang ru-RU --theme black".into() });

	}

	#[test]
	fn the_places_open_with_their_own_argument() {

		let Bin = place_args(Place::RecycleBin);
		assert_eq!(Bin, vec!["shell:RecycleBinFolder".to_string()]);
		let Downloads = place_args(Place::Downloads);
		assert_eq!(Downloads.len(), 1);
		assert!(!Downloads[0].is_empty());
		let Tm = place_args(Place::TaskManager);
		assert_eq!(Tm, vec!["taskmgr".to_string()]);

	}
}

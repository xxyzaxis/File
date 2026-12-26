pub const DIALOGS_KEY: &str = "open_save_dialogs";

pub const PROGRAM_KEYS: &[&str] = &[
	"git_path",
	"ide_path",
	"terminal_path",
	"terminal_profile",
	"terminal_arguments",
	"text_editor_path",
	"docx_template",
	"quicklook_path",
	"open_rules",
	"toolbar_commands",
	"app_icon",
	"theme_folder",
	"background_image",
	"dock_start_icon",
	"dock_task_manager_program",
	"ferry_enabled",
	"ferry_visibility",
	"ferry_auto_accept_trusted",
	"state_api",
];

pub const FOLDER_KEYS: &[&str] = &["pinned", "startup_pages", "new_tab_folder", "folder_aliases"];

pub const PRIVATE_KEYS: &[&str] = &[
	"before_bundle",
	"search_history",
	"session_tabs",
	"session_panes",
	"session_tab_marks",
	"session_tab_used",
	"session_active",
	"saved_sessions",
	"dialog_folders",
	"dialog_last_folders",
	"dock_weather_city",
	"dock_weather_location",
	"dock_calendar_url",
	"ferry_name",
	"ferry_inbox",
	"hd_downloads",
	"recent_cleared_ms",
	"recent_hidden",
	"recent_removed",
	"window",
	"settings_recent",
	"settings_page",
];

pub fn changed_programs(Imported: &toml::Table, Current: &toml::Table) -> Vec<&'static str> {

	let Programs = PROGRAM_KEYS.iter().copied().filter(|K| Imported.get(*K).is_some_and(|V| Some(V) != Current.get(*K)));
	let Folders = FOLDER_KEYS.iter().copied().filter(|K| {
		let Of = |T: &toml::Table| T.get(*K).map(network_addresses).unwrap_or_default();
		let Ours = Of(Current);
		Of(Imported).iter().any(|A| !Ours.contains(A))
	});
	Programs.chain(Folders).collect()

}

fn network_addresses(V: &toml::Value) -> Vec<String> {
	match V {
		toml::Value::String(S) => {
			let Slash = |c: Option<char>| matches!(c, Some('\\' | '/'));
			let mut c = S.trim_start().chars();
			if Slash(c.next()) && Slash(c.next()) { vec![S.to_lowercase()] } else { Vec::new() }
		}
		toml::Value::Array(A) => A.iter().flat_map(network_addresses).collect(),
		toml::Value::Table(T) => T.values().flat_map(network_addresses).collect(),
		_ => Vec::new(),
	}
}
const PROFILE_VAR: &str = "%USERPROFILE%";

fn to_portable(Value: &str, Profile: &str) -> String {

	let P = Profile.trim_end_matches('\\');
	if P.is_empty() || Value.len() < P.len() || !Value.is_char_boundary(P.len()) {
		return Value.to_string();
	}
	let (Head, Rest) = Value.split_at(P.len());
	if Head.eq_ignore_ascii_case(P) && (Rest.is_empty() || Rest.starts_with('\\')) { format!("{PROFILE_VAR}{Rest}") } else { Value.to_string() }

}

fn from_portable(Value: &str, Profile: &str) -> String {

	let N = PROFILE_VAR.len();
	if Value.len() >= N && Value.is_char_boundary(N) && Value[..N].eq_ignore_ascii_case(PROFILE_VAR) && (Value.len() == N || Value[N..].starts_with('\\')) {
		format!("{}{}", Profile.trim_end_matches('\\'), &Value[N..])
	} else {
		Value.to_string()
	}

}

fn map_strings(V: &mut toml::Value, F: &dyn Fn(&str) -> String) {
	match V {
		toml::Value::String(S) => *S = F(S),
		toml::Value::Array(A) => A.iter_mut().for_each(|X| map_strings(X, F)),
		toml::Value::Table(T) => T.iter_mut().for_each(|(_, X)| map_strings(X, F)),
		_ => {}
	}
}

pub fn export_text(Settings: &toml::Table, DialogsOn: bool, Profile: &str) -> Result<String, toml::ser::Error> {

	let mut T = Settings.clone();
	for K in PRIVATE_KEYS {
		T.remove(*K);
	}
	let mut V = toml::Value::Table(T);
	map_strings(&mut V, &|S| to_portable(S, Profile));
	let toml::Value::Table(mut T) = V else { unreachable!() };
	T.insert(DIALOGS_KEY.into(), toml::Value::Boolean(DialogsOn));
	toml::to_string_pretty(&T)

}

pub fn import_text(Text: &str, Profile: &str) -> Result<(String, Option<bool>), String> {

	let mut T: toml::Table = toml::from_str(Text).map_err(|E| E.to_string())?;
	let Dialogs = T.remove(DIALOGS_KEY).and_then(|V| V.as_bool());
	for K in PRIVATE_KEYS {
		T.remove(*K);
	}
	let mut V = toml::Value::Table(T);
	map_strings(&mut V, &|S| from_portable(S, Profile));
	Ok((toml::to_string(&V).map_err(|E| E.to_string())?, Dialogs))

}

pub fn profile() -> String {
	std::env::var("USERPROFILE").unwrap_or_default()
}

pub fn apply_import(Text: String, Dialogs: Option<bool>, TakePrograms: bool, Cx: &mut gpui::App) -> bool {

	let Classes = fw_win::dialog_reg::CLASSES;
	if let Some(Want) = Dialogs
		&& Want != fw_win::dialog_reg::is_enabled(Classes)
		&& (!Want || TakePrograms)
	{
		let R = crate::set_file_dialogs(Want);
		if let Err(E) = R {
			log::warn!("import: Open / Save dialogs: {E:#}");
		}
		crate::FILE_DIALOGS.store(fw_win::dialog_reg::is_enabled(Classes), std::sync::atomic::Ordering::Relaxed);
	}
	match crate::settings::Settings::parse_lenient_pub(&Text) {
		Err(E) => {
			log::warn!("import settings: the file could not be read as settings: {E}");
			false
		}
		Ok(New) => {
			crate::settings::update(Cx, |S| {
				let Old = S.clone();
				*S = New;
				S.window = Old.window;
				S.session_tabs = Old.session_tabs.clone();
				S.session_panes = Old.session_panes.clone();
				S.session_tab_marks = Old.session_tab_marks.clone();
				S.session_tab_used = Old.session_tab_used.clone();
				S.session_active = Old.session_active;
				S.saved_sessions = Old.saved_sessions.clone();
				S.search_history = Old.search_history.clone();
				S.dialog_folders = Old.dialog_folders.clone();
				S.dialog_last_folders = Old.dialog_last_folders.clone();
				S.dock_weather_city = Old.dock_weather_city.clone();
				S.dock_weather_location = Old.dock_weather_location;
				S.dock_calendar_url = Old.dock_calendar_url.clone();
				S.ferry_name = Old.ferry_name.clone();
				S.ferry_inbox = Old.ferry_inbox.clone();
				S.hd_downloads = Old.hd_downloads.clone();
				S.recent_cleared_ms = Old.recent_cleared_ms;
				S.recent_removed = Old.recent_removed.clone();
				S.settings_recent = Old.settings_recent.clone();
				S.settings_page = Old.settings_page.clone();
S.recent_hidden = Old.recent_hidden.clone();
				if !TakePrograms {
					S.git_path = Old.git_path.clone();
					S.ide_path = Old.ide_path.clone();
					S.terminal_path = Old.terminal_path.clone();
					S.terminal_profile = Old.terminal_profile.clone();
					S.terminal_arguments = Old.terminal_arguments.clone();
					S.text_editor_path = Old.text_editor_path.clone();
					S.docx_template = Old.docx_template.clone();
					S.quicklook_path = Old.quicklook_path.clone();
					S.open_rules = Old.open_rules.clone();
					S.toolbar_commands = Old.toolbar_commands.clone();
					S.app_icon = Old.app_icon.clone();
					S.theme_folder = Old.theme_folder.clone();
					S.before_bundle = Old.before_bundle.clone();
					S.background_image = Old.background_image.clone();
					S.dock_start_icon = Old.dock_start_icon.clone();
					S.dock_task_manager_program = Old.dock_task_manager_program.clone();
					S.ferry_enabled = Old.ferry_enabled;
					S.ferry_visibility = Old.ferry_visibility;
					S.ferry_auto_accept_trusted = Old.ferry_auto_accept_trusted;
					S.state_api = Old.state_api;
					S.pinned = Old.pinned.clone();
					S.startup_pages = Old.startup_pages.clone();
					S.new_tab_folder = Old.new_tab_folder.clone();
					S.folder_aliases = Old.folder_aliases.clone();
				}
			});
			true
		}
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn programs_are_found_and_private_things_neither_leave_nor_arrive() {

		let Current: toml::Table = toml::from_str("git_path = \"\"\nterminal_path = \"wt.exe\"\n").unwrap();
		let Imported: toml::Table = toml::from_str("git_path = \"\\\\\\\\host\\\\x.exe\"\nterminal_path = \"wt.exe\"\nshow_hidden = true\n").unwrap();
		assert_eq!(changed_programs(&Imported, &Current), ["git_path"]);
		let mut S = toml::Table::new();
		S.insert("search_history".into(), toml::Value::Array(vec!["secret".into()]));
		S.insert("recent_hidden".into(), toml::Value::Array(vec!["secret-path".into()]));
		S.insert("show_hidden".into(), true.into());
		let Text = export_text(&S, false, r"C:\Users\Me").unwrap();
		assert!(!Text.contains("secret") && !Text.contains("secret-path") && Text.contains("show_hidden"));
		let (Back, _) = import_text("search_history = [\"theirs\"]\nrecent_hidden = [\"theirs-path\"]\nshow_hidden = true\n", r"C:\Users\Me").unwrap();
		assert!(!Back.contains("theirs") && !Back.contains("theirs-path"));
		assert_eq!(from_portable("%USERPROFILE%x", r"C:\Users\Me"), "%USERPROFILE%x", "only as a whole path part");
		assert_eq!(from_portable(r"%USERPROFILE%\Docs", r"C:\Users\Me"), r"C:\Users\Me\Docs");

	}

	#[test]
	fn every_private_setting_is_kept_from_this_pc_on_import() {

		let Src = include_str!("settings_transfer.rs");
		for K in PRIVATE_KEYS {
			let Kept = [format!("s.{K} = old.{K}.clone();"), format!("s.{K} = old.{K};")];
			assert!(Kept.iter().any(|l| Src.to_lowercase().contains(&l.to_lowercase())), "{K} is not kept from this PC on import");
		}

	}

	#[test]
	fn every_program_setting_is_kept_from_this_pc_when_the_programs_are_not_taken() {

		let Src = include_str!("settings_transfer.rs");
		for K in PROGRAM_KEYS.iter().chain(FOLDER_KEYS) {
			let Kept = [format!("s.{K} = old.{K}.clone();"), format!("s.{K} = old.{K};")];
			assert!(Kept.iter().any(|l| Src.to_lowercase().contains(&l.to_lowercase())), "{K} is not kept from this PC when the programs are not taken");
		}
		for K in ["background_image", "dock_start_icon", "dock_task_manager_program", "ferry_enabled", "ferry_visibility", "ferry_auto_accept_trusted"] {
			assert!(PROGRAM_KEYS.contains(&K), "{K}");
		}
		assert!(PRIVATE_KEYS.contains(&"hd_downloads"));
		let Current: toml::Table = toml::from_str("ferry_enabled = false").unwrap();
		let Imported: toml::Table = toml::from_str(
			r"ferry_enabled = true
background_image = '\\host\share\a.png'
show_hidden = true",
		)
		.unwrap();
		assert_eq!(changed_programs(&Imported, &Current), ["background_image", "ferry_enabled"]);
		let (Back, _) = import_text(
			r"hd_downloads = 'C:\Users\Me\AppData\Startup'
show_hidden = true",
			r"C:\Users\Me",
		)
		.unwrap();
		assert!(!Back.contains("Startup"));

	}

	#[test]
	fn a_folder_on_another_computer_is_asked_about_unless_this_pc_has_it() {

		let Current: toml::Table = toml::from_str(r"pinned = ['\\nas\films', 'C:\Work']").unwrap();
		let Asks = |Text: &str| changed_programs(&toml::from_str(Text).unwrap(), &Current);
		assert!(Asks(r"pinned = ['D:\Other', '\\NAS\films']").is_empty(), "nothing new on another computer");
		assert_eq!(Asks(r"pinned = ['\\elsewhere\x']"), ["pinned"]);
		assert_eq!(Asks(r"new_tab_folder = '//elsewhere/x'"), ["new_tab_folder"]);
		assert_eq!(Asks("[folder_aliases]\nx = '\\\\elsewhere\\x'"), ["folder_aliases"]);

	}

	#[test]
	fn the_calendar_feed_address_neither_leaves_nor_arrives() {

		let mut S = toml::Table::new();
		S.insert("dock_calendar_url".into(), "https://calendar.example/private-token/basic.ics".into());
		let Text = export_text(&S, false, r"C:\Users\Me").unwrap();
		assert!(!Text.contains("private-token"));
		let (Back, _) = import_text("dock_calendar_url = \"https://x.example/t.ics\"\n", r"C:\Users\Me").unwrap();
		assert!(!Back.contains("x.example"));

	}

	#[test]
	fn other_terminal_arguments_require_import_confirmation() {

		let Imported: toml::Table = toml::from_str("terminal_arguments = '-d . some-program'").unwrap();
		assert_eq!(changed_programs(&Imported, &toml::Table::new()), ["terminal_arguments"]);
		let Current = toml::Table::try_from(crate::settings::Settings::default()).unwrap();
		assert_eq!(changed_programs(&Imported, &Current), ["terminal_arguments"]);
		assert!(include_str!("settings_transfer.rs").lines().any(|l| l.trim() == "S.terminal_arguments = Old.terminal_arguments.clone();"));

	}

	#[test]
	fn a_different_quicklook_executable_requires_import_confirmation() {

		let Current = toml::Table::new();
		let Imported: toml::Table = toml::from_str(r"quicklook_path = 'C:\Portable\QuickLook\QuickLook.exe'").unwrap();
		assert_eq!(changed_programs(&Imported, &Current), ["quicklook_path"]);

	}

	#[test]
	fn profile_paths_travel_as_the_variable_and_come_back_as_this_pcs() {

		let mut T = toml::Table::new();
		T.insert(
			"pinned".into(),
			toml::Value::Array(vec![
				r"C:\Users\Myself\Downloads".into(),
				r"c:\users\myself".into(),
				r"C:\Users\Myselfie\Desktop".into(),
				r"D:\Work".into(),
			]),
		);
		T.insert("theme".into(), "dark".into());
		let Text = export_text(&T, false, r"C:\Users\Myself").unwrap();
		assert!(Text.contains(r"%USERPROFILE%\Downloads"), "{Text}");
		assert!(Text.contains(r"C:\Users\Myselfie\Desktop"), "another user's folder is not the profile");
		assert!(Text.contains(r"D:\Work"));
		assert!(Text.contains("open_save_dialogs = false"));
		let (Back, Dialogs) = import_text(&Text, r"C:\Users\Other\").unwrap();
		assert_eq!(Dialogs, Some(false));
		let T: toml::Table = toml::from_str(&Back).unwrap();
		let Pinned: Vec<&str> = T["pinned"].as_array().unwrap().iter().map(|V| V.as_str().unwrap()).collect();
		assert_eq!(Pinned, [r"C:\Users\Other\Downloads", r"C:\Users\Other", r"C:\Users\Myselfie\Desktop", r"D:\Work"]);
		assert!(!T.contains_key(DIALOGS_KEY), "not a setting of the file");

	}

	#[test]
	fn a_file_that_is_not_toml_is_an_error_not_an_empty_import() {
		assert!(import_text("theme = ", r"C:\Users\x").is_err());
	}

	#[test]
	fn an_older_export_has_no_dialog_choice() {

		let (_, Dialogs) = import_text("theme = \"dark\"", r"C:\Users\x").unwrap();
		assert_eq!(Dialogs, None);

	}
}

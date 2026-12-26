use crate::look::config::LookSettings;
use crate::settings::Settings;
use crate::settings_nav::Sub;

pub(crate) const KEEP_ALWAYS: &[&str] = &[
	"disk_list_width",

	"strip_answered_ms", "discord_shown_ms", "discord_answered_ms", "discord_next_ms",
	"review_shown_ms", "review_answered_ms", "review_next_ms",
	"adaptive_offered", "background_notice_due", "background_offered", "dock_one_switch", "flight_offered",
	"first_start_ms", "live_wallpaper_notice_due",
	"live_wallpaper_offered", "parts_unnamed_in_old_file", "quick_setup_clicked",
	"seasonal_notice", "seasonal_strip_seen", "star_asked", "starts", "tip_answered_ms",
	"tips_done", "tips_waiting", "whats_new_seen",
	"seasonal_reset_done", "sidebar_devices_split",
];

pub(crate) const KEEP_PRIVATE: &[&str] = &[

	"dialog_folders", "dialog_last_folders", "dock_weather_city", "ferry_inbox", "ferry_name",
	"picker_place", "picker_preview_open", "picker_search_everywhere", "picker_size", "props_size",
	"recent_cleared_ms", "saved_sessions", "search_history", "session_active", "session_panes",
	"session_tab_marks", "session_tab_used", "session_tabs", "sidebar_folded", "window", "window_display",
	"recent_hidden", "recent_removed", "sidebar_groups",
	"projects", "project_open", "projects_outside_pinned", "projects_outside_groups",
	"settings_recent", "settings_page",
];

pub(crate) const LOOK_FIELDS_ON: &[(Sub, &[&str])] = &[
	(Sub::LookWindow, &["look_auto_reload", "look_backdrop", "look_backdrop_color", "look_close_on_lost_focus", "look_fit_each_file", "look_focus_on_open", "look_hold_to_close", "look_ignore_quicklook", "look_show_in_taskbar", "look_show_reload", "look_software_render", "look_svg_web", "look_system_wide", "look_text_detect_format", "look_topmost", "look_transition", "look_tray_icon"]),
	(Sub::LookContent, &["look_ext_allow_mode", "look_ext_allowlist", "look_ext_blocklist", "look_image_theme", "look_loop", "look_muted", "look_pdf_borderless", "look_text_font", "look_text_font_size", "look_text_line_numbers", "look_text_wrap"]),
];

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const LOOK_KEEP: &[&str] = &["look_topmost_settled", "look_volume"];

pub fn look_fields_on(sub: Sub) -> Vec<&'static str> {
	LOOK_FIELDS_ON.iter().find(|(S, _)| *S == sub).map(|(_, Fields)| Fields.to_vec()).unwrap_or_default()
}

pub fn look_changed_on(Look: &LookSettings, sub: Sub) -> Vec<&'static str> {

	let Mine = toml::Table::try_from(Look.clone()).unwrap_or_default();
	let Theirs = toml::Table::try_from(LookSettings::default()).unwrap_or_default();
	look_fields_on(sub).into_iter().filter(|F| Mine.get(*F) != Theirs.get(*F)).collect()

}

pub fn reset_look_fields(Look: &mut LookSettings, sub: Sub) {

	let Defaults = toml::Table::try_from(LookSettings::default()).unwrap_or_default();
	let mut Table = toml::Table::try_from(Look.clone()).unwrap_or_default();
	for Field in look_fields_on(sub) {
		match Defaults.get(Field) {
			Some(Value) => {
				Table.insert(Field.to_string(), Value.clone());
			}
			None => {
				Table.remove(Field);
			}
		}
	}
	match toml::Value::Table(Table).try_into::<LookSettings>() {
		Ok(Back) => *Look = Back,
		Err(E) => log::warn!("directlook settings: the reset could not be read back: {E}"),
	}

}

fn reset_by_a_page(Place: &crate::settings_spec::Place) -> bool {
	Place.role != crate::settings_spec::Role::Bookkeeping && !KEEP_PRIVATE.contains(&Place.field)
}

pub(crate) fn sub_of_field(Field: &str) -> Option<Sub> {

	let Place = crate::settings_spec::place_of(Field).filter(|P| reset_by_a_page(P))?;
	Place.page.map(crate::settings_nav::drawn_on)

}

pub fn fields_on(sub: Sub) -> Vec<&'static str> {
	crate::settings_spec::PLACEMENT
		.iter()
		.filter(|P| reset_by_a_page(P) && P.page.map(crate::settings_nav::drawn_on) == Some(sub))
		.map(|P| P.field)
		.collect()
}

pub fn reset_fields(settings: &mut Settings, sub: Sub) {

	let Defaults = Settings::default();
	if fields_on(sub).contains(&"pinned") {
		crate::projects::open(settings, None);
	}
	for Field in fields_on(sub) {
		if Field != "language" {
			copy_field(settings, &Defaults, Field);
		}
	}
	if fields_on(sub).contains(&"theme_folder") {
		settings.before_bundle = None;
	}

}

pub fn reset_all_fields(settings: &mut Settings) {

	crate::projects::open(settings, None);
	let mut Target = Settings::default();
	Target.language = settings.language;
	for Field in KEEP_ALWAYS.iter().chain(KEEP_PRIVATE.iter()) {
		copy_field(&mut Target, settings, Field);
	}
	*settings = Target;

}

fn copy_field(To: &mut Settings, From: &Settings, Field: &str) {

	let FromTable = toml::Table::try_from(From.clone()).unwrap_or_default();
	let mut Table = toml::Table::try_from(To.clone()).unwrap_or_default();
	match FromTable.get(Field) {
		Some(Value) => {
			Table.insert(Field.to_string(), Value.clone());
		}
		None => {
			Table.remove(Field);
		}
	}
	if let Ok(Restored) = Settings::parse_lenient_pub(&toml::to_string(&Table).unwrap_or_default()) {
		*To = Restored;
	}

}

pub fn changed_on(settings: &Settings, sub: Sub) -> Vec<&'static str> {

	let Defaults = Settings::default();
	let Mine = toml::Table::try_from(settings.clone()).unwrap_or_default();
	let Theirs = toml::Table::try_from(&Defaults).unwrap_or_default();
	fields_on(sub)
		.into_iter()
		.filter(|F| *F != "language" && Mine.get(*F) != Theirs.get(*F))
		.collect()

}

pub fn changed_all(settings: &Settings) -> Vec<&'static str> {

	let Defaults = Settings::default();
	let Mine = toml::Table::try_from(settings.clone()).unwrap_or_default();
	let Theirs = toml::Table::try_from(&Defaults).unwrap_or_default();
	crate::settings_spec::PLACEMENT
		.iter()
		.filter(|P| reset_by_a_page(P) && P.field != "language" && Mine.get(P.field) != Theirs.get(P.field))
		.map(|P| P.field)
		.collect()

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_field_is_on_one_page_or_kept() {

		let InStruct = crate::settings_spec::struct_fields();
		let Subs: Vec<Sub> = crate::settings_nav::SUBS.iter().map(|I| I.sub).collect();
		for F in &InStruct {
			let Kept = KEEP_ALWAYS.contains(F) || KEEP_PRIVATE.contains(F);
			let Pages: Vec<Sub> = Subs.iter().copied().filter(|S| fields_on(*S).contains(F)).collect();
			assert!(Kept != (Pages.len() == 1), "{F}: kept {Kept}, reset by {Pages:?} (exactly one of the two)");
			assert_eq!(sub_of_field(F), Pages.first().copied(), "{F}");
		}
		for F in KEEP_ALWAYS.iter().chain(KEEP_PRIVATE.iter()) {
			assert!(InStruct.contains(F), "{F} is kept but is no field of Settings (a serde rename?)");
		}
		let Table = toml::Table::try_from(Settings::default()).unwrap();
		let Renamed: Vec<&str> = Table.keys().map(String::as_str).filter(|K| !InStruct.contains(K)).collect();
		assert!(Renamed.is_empty(), "keys of the default's table that are no field of struct Settings (a serde rename?): {Renamed:?}");

	}

	#[test]
	fn the_reset_all_lists_every_page_field() {

		let mut S = Settings::default();
		S.vertical_tabs = !S.vertical_tabs;
		S.dock_hyperisland = !S.dock_hyperisland;
		S.starts = 7;
		S.search_history = vec!["x".into()];
		S.language = crate::i18n::Lang::En;
		let mut Changed = changed_all(&S);
		Changed.sort();
		assert_eq!(Changed, ["dock_hyperisland", "vertical_tabs"]);

	}

	#[test]
	fn a_pages_reset_puts_its_fields_back_and_keeps_the_rest() {

		let mut S = Settings::default();
		S.delete_to_bin = false;
		S.theme = crate::settings::ThemePref::Dark;
		S.language = crate::i18n::Lang::En;
		reset_fields(&mut S, Sub::FilesDelete);
		assert!(S.delete_to_bin, "the page's own field went back");
		assert_eq!(S.theme, crate::settings::ThemePref::Dark, "another page's field stayed");
		assert_eq!(S.language, crate::i18n::Lang::En, "the language stays (issue 2143)");
		reset_fields(&mut S, Sub::AppearanceTheme);
		assert_eq!(S.theme, crate::settings::ThemePref::System, "the theme page resets the theme");
		assert_eq!(S.language, crate::i18n::Lang::En, "the language still stays");

	}

	#[test]
	fn a_reset_keeps_the_folders_of_an_open_project() {

		let ResetPage = |S: &mut Settings| reset_fields(S, sub_of_field("pinned").unwrap());
		for Reset in [&ResetPage as &dyn Fn(&mut Settings), &reset_all_fields] {
			let mut S = Settings { projects_on: true, ..Default::default() };
			crate::projects::add(&mut S, "Farm", Some("C:/farm".into()));
			Reset(&mut S);
			assert_eq!(S.projects[0].pinned, [std::path::PathBuf::from("C:/farm")]);
			assert_eq!((S.project_open, S.pinned), (None, Settings::default().pinned));
		}

	}

	#[test]
	fn the_reset_all_keeps_the_language_the_bookkeeping_and_the_history() {

		let mut S = Settings::default();
		S.delete_to_bin = false;
		S.language = crate::i18n::Lang::En;
		S.starts = 42;
		S.strip_answered_ms = 100;
		S.discord_shown_ms = 200;
		S.discord_answered_ms = 300;
		S.discord_next_ms = 400;
		S.review_shown_ms = 500;
		S.review_answered_ms = 600;
		S.review_next_ms = 700;
		S.tips_done = vec!["x".into()];
		S.search_history = vec!["secret".into()];
		S.session_tabs = vec!["C:\\".into()];
		S.dock_weather_city = "Erzincan".into();
		S.sidebar_groups = vec![crate::settings::SidebarGroup { name: "Work".into(), ..Default::default() }];
		S.recent_removed = vec![("C:\\x".into(), 1)];
		reset_all_fields(&mut S);
		assert!(S.delete_to_bin);
		assert_eq!(S.language, crate::i18n::Lang::En);
		assert_eq!(S.starts, 42, "the bookkeeping stayed");
		assert_eq!(S.strip_answered_ms, 100);
		assert_eq!((S.discord_shown_ms, S.discord_answered_ms, S.discord_next_ms), (200, 300, 400));
		assert_eq!((S.review_shown_ms, S.review_answered_ms, S.review_next_ms), (500, 600, 700));
		assert_eq!(S.tips_done, vec![String::from("x")]);
		assert_eq!(S.search_history, vec![String::from("secret")], "the history stayed");
		assert_eq!(S.session_tabs, vec![String::from("C:\\")], "the saved tabs stayed (issue 2143)");
		assert_eq!(S.dock_weather_city, "Erzincan");
		assert_eq!(S.sidebar_groups.len(), 1, "the user's own sidebar groups stayed");
		assert_eq!(S.recent_removed.len(), 1, "what was taken off Recent stayed");
		let Table = toml::Table::try_from(&S).unwrap();
		assert_eq!(Table.get("delete_to_bin"), Some(&toml::Value::Boolean(true)), "a reset field goes back to its default in the file");

	}

	#[test]
	fn directlooks_pages_reset_its_own_file() {

		let Src = include_str!("look/config.rs");
		let Body = Src.split_once("pub struct LookSettings {").unwrap().1.split_once("\n}").unwrap().0;
		let Fields: Vec<&str> = Body.lines().filter_map(|L| L.trim().strip_prefix("pub ")?.split_once(':').map(|(N, _)| N.trim())).collect();
		assert!(Fields.len() >= 27, "the source scan found too little: {Fields:?}");
		let mut Named: Vec<&str> = LOOK_FIELDS_ON.iter().flat_map(|(_, F)| F.iter().copied()).chain(LOOK_KEEP.iter().copied()).collect();
		Named.sort();
		let mut Want = Fields.clone();
		Want.sort();
		assert_eq!(Named, Want, "each field of LookSettings on one page's list or kept, once");
		let mut L = LookSettings { look_loop: true, look_topmost: true, look_backdrop_color: Some(0x123456), look_topmost_settled: false, ..LookSettings::default() };
		assert_eq!(look_changed_on(&L, Sub::LookContent), vec!["look_loop"]);
		assert_eq!(look_changed_on(&L, Sub::LookWindow), vec!["look_backdrop_color", "look_topmost"]);
		reset_look_fields(&mut L, Sub::LookContent);
		assert!(!L.look_loop, "the page's own field went back");
		assert!(L.look_topmost, "the other page's stayed");
		reset_look_fields(&mut L, Sub::LookWindow);
		assert!(!L.look_topmost);
		assert_eq!(L.look_backdrop_color, None, "a field whose default writes no key goes back too");
		assert!(!L.look_topmost_settled, "the bookkeeping stays");
		assert!(look_fields_on(Sub::FilesView).is_empty(), "no other page touches the file");

	}

	#[test]
	fn a_page_without_fields_resets_nothing() {

		let mut S = Settings::default();
		S.delete_to_bin = false;
		let Before = S.clone();
		reset_fields(&mut S, Sub::Tags);
		assert_eq!(toml::Table::try_from(&S).unwrap(), toml::Table::try_from(&Before).unwrap());

	}
}

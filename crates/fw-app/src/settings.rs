use std::sync::atomic::Ordering;

use gpui::*;

pub use fw_settings::*;
#[cfg(target_os = "linux")]
use crate::gpui_platform_windows;

pub(crate) trait SettingsExt {
	fn load() -> Self;
	fn apply_side_effects(&self);
	fn apply_text_size(&self);
}

impl SettingsExt for Settings {
	fn load() -> Self {

		let S = Settings::load_raw();
		S.apply_side_effects();
		S

	}

	fn apply_side_effects(&self) {

		fw_core::history::HOME_AS_THIS_PC.store(self.home_as_this_pc, Ordering::Relaxed);
		fw_win::dock::layout::set_radius(self.dock_corner_radius as f32);
		fw_win::dock::layout::set_edge_gap(self.dock_edge_gap as f32);
		fw_win::dock::layout::set_icon_gap(self.dock_icon_gap as f32);
		fw_win::dock::preview::set_size(self.dock_preview_size.max(1) as f32 / 100.0);
		fw_win::dock::fullscreen::set_ignored_apps(&self.dock_fullscreen_ignored_apps);
		sync_name_index(self.name_index, &self.index_excluded, &self.index_let_in, self.index_hard_drives, &self.index_drives, &self.index_clouds);
		crate::folder_history::set_excluded(&self.history_excluded);
		crate::i18n::set(self.language);
		crate::i18n::set_layout(self.layout_direction, self.language);
		crate::aliases::set(self.folder_aliases.clone());
		crate::quick_search::set_file_search_options(self.show_hidden, self.quick_search_file_limit());
		fw_win::openrules::set(self.open_rules.clone());
		fw_win::openrules::set_open_alone(self.open_packaged_alone);
		fw_win::shell::set_terminal(&self.terminal_path, &self.terminal_profile, argument_list(&self.terminal_arguments));
		fw_win::git_program::set(&self.git_path);
		fw_win::drives::set_hidden(fw_win::drives::mask_of_letters(&self.hidden_drives));
		fw_win::accent::set_override(fw_win::accent::parse_hex(&self.accent_color));
		fw_win::tray::set_icon_file(self.app_icon.as_deref());
		crate::background::sync_tray(self.run_in_background, self.hide_tray_icon);
		crate::background::sync_explorer_catch(self.catch_explorer_windows);
		crate::cursor_blur::sync(self);
		crate::themes::set(&self.theme_folder);
		fw_win::thumb_disk::configure(
			local_data_dir().map(|D| D.join("thumbcache")),
			self.thumb_disk_cache,
			fw_core::thumbcache::disk_limit_mb(self.thumb_disk_mb) as u64,
		);
		crate::quick_search::sync(self);
		crate::usb_hotkey::sync(self);
		fw_core::format::set_system_format(fw_win::datefmt::short_date_time);
		fw_core::format::set_system_date(fw_win::datefmt::short_date);
		fw_core::format::set_date_style(match self.date_format {
			DatePref::Application => fw_core::format::DateStyle::Relative,
			DatePref::System => fw_core::format::DateStyle::Local,
			DatePref::Universal => fw_core::format::DateStyle::Universal,
		});
		fw_core::format::set_decimal_sizes(self.decimal_sizes);
		fw_core::format::set_binary_prefixes(self.binary_prefixes);
		SOLID.store(self.backdrop == BackdropPref::Solid, Ordering::Relaxed);
		BACKDROP_KIND.store(match self.backdrop { BackdropPref::Mica => 0, BackdropPref::MicaAlt => 1, BackdropPref::Acrylic => 2, BackdropPref::Solid => 3, BackdropPref::Glass => 4 }, Ordering::Relaxed);
		HOME_RECENT_OWN_MENU.store(self.menu.home_recent_own_menu, Ordering::Relaxed);
		WINDOWS_PLACEHOLDER_ICONS.store(self.windows_placeholder_icons.as_u8(), Ordering::Relaxed);
		SOLID_CLEARTYPE.store(self.solid_cleartype, Ordering::Relaxed);
		EXPLORER_METRICS.store(self.windows_file_explorer_theme && self.explorer_metrics, Ordering::Relaxed);
		COMPACT_MENUS.store(self.windows_file_explorer_theme && self.compact_menus, Ordering::Relaxed);
		self.apply_text_size();
		COMMAND_BAR_HEIGHT.store(self.command_bar_height, Ordering::Relaxed);
		DOCK_ON_RIGHT.store(self.dock_position == DockPosition::Right, Ordering::Relaxed);
		MAIN_ONLY.store(main_window_only(self.backdrop), Ordering::Relaxed);
		let DockStill = self.dock_performance && crate::background::DOCK_PROCESS.load(Ordering::Relaxed);
		ANIM.store(if DockStill { AnimPref::Off as u8 } else { self.animations as u8 }, Ordering::Relaxed);
		FOLDER_ANIM.store(self.folder_animations.to_u8(), Ordering::Relaxed);
		SCROLLBAR_ALWAYS.store(self.scrollbar_always, Ordering::Relaxed);
		DOCK_HYPERTASK.store(self.dock_hypertask, Ordering::Relaxed);
		TASK_MANAGER_PROGRAM.write().clone_from(&self.dock_task_manager_program);
		HG_SURFACE.store(self.hg_surface.min(100), Ordering::Relaxed);
		fw_win::glass::set_look(self.hyperglass_look());
		fw_win::glass::set_flat_maximized(self.hg_flat_maximized);
		if crate::background::DOCK_PROCESS.load(Ordering::Relaxed) {
			fw_win::glass::set_tint_opacity_override(self.dock_opacity.map(|V| f32::from(V.min(100)) / 100.0));
		}
		fw_win::glass::set_freeze_when_behind(self.hg_freeze_behind);
		gpui_platform_windows::SMOOTH_SCROLL.store(self.smooth_scroll, Ordering::Relaxed);
		WINDOWS_FILE_EXPLORER_THEME.store(self.windows_file_explorer_theme, Ordering::Relaxed);
		SHORTCUT_ARROWS_HIDDEN.store(self.hide_shortcut_arrows, Ordering::Relaxed);
		SHORT_SHORTCUT_NAMES.store(self.short_shortcut_names, Ordering::Relaxed);
		COMPACT_WINDOW.store(self.compact_window, Ordering::Relaxed);
		COMPACT_ITEMS.store(self.compact_items, Ordering::Relaxed);
		TILE_NAME_LINES.store(self.tile_name_lines.clamp(2, 4), Ordering::Relaxed);
		TILE_SIZE_LINE.store(self.tile_size_line, Ordering::Relaxed);
		fw_core::sort::set_folders_first_by_name_only(self.folders_first_by_name_only);
		crate::archive_view::set_remember_passwords(self.archive_remember_passwords);
		crate::places::RECENT_ARRIVALS.store(self.recent_arrivals, Ordering::Relaxed);
		fw_win::dnd::set_plain_drag(match self.plain_drag {
			PlainDrag::Auto => 0,
			PlainDrag::Move => 1,
			PlainDrag::Copy => 2,
		});
		fw_win::embedded_thumb::set_enabled(self.own_thumbnails);
		let WantedDark = match self.theme {
			ThemePref::System => None,
			ThemePref::Light => Some(false),
			ThemePref::Dark | ThemePref::Black => Some(true),
		};
		fw_win::menu_theme::set_wanted(WantedDark);
		gpui_platform_windows::set_frame_dark(WantedDark);
		THEME.store(
			match self.theme {
				ThemePref::System => 0,
				ThemePref::Light => 1,
				ThemePref::Dark => 2,
				ThemePref::Black => 3,
			},
			Ordering::Relaxed,
		);
		set_effective_dark(compute_effective_dark());
		ICON_THEME.store(match self.icon_theme {
			IconThemePref::Freedesktop => 2,
			IconThemePref::Windows | IconThemePref::Legacy => 0,
		}, Ordering::Relaxed);
		*ICON_PACK.get_or_init(|| parking_lot::RwLock::new(String::new())).write() = self.icon_theme_pack.clone();
		gpui_platform_windows::hybrid::set_auto_policy(true);
		if std::env::var_os("FOLDWICK_RENDERER").is_none() {
			gpui_platform_windows::hybrid::set_mode(renderer_mode(self.renderer, crate::background::DOCK_PROCESS.load(Ordering::Relaxed)));
		}
		let Cpu = match env_renderer_pref() {
			Some(p) => p == RendererPref::Cpu,
			None => self.renderer == RendererPref::Cpu,
		};
		set_glass_cpu_renderer(Cpu);

	}

	fn apply_text_size(&self) {
		TEXT_PERCENT.store(crate::themes::text_percent().unwrap_or(self.text_percent), Ordering::Relaxed);
	}
}

pub(crate) fn renderer_mode(Pref: RendererPref, Dock: bool) -> gpui_platform_windows::hybrid::RendererMode {

	use gpui_platform_windows::hybrid::RendererMode;
	match Pref {
		RendererPref::Auto if Dock => RendererMode::Gpu,
		RendererPref::Auto => RendererMode::Auto,
		RendererPref::Gpu => RendererMode::Gpu,
		RendererPref::Cpu => RendererMode::Cpu,
	}

}

fn env_renderer_pref() -> Option<RendererPref> {
	match std::env::var("FOLDWICK_RENDERER").ok()?.trim().to_ascii_lowercase().as_str() {
		"auto" => Some(RendererPref::Auto),
		"gpu" => Some(RendererPref::Gpu),
		"cpu" => Some(RendererPref::Cpu),
		_ => None,
	}
}

fn text_renderer_pref(Text: &str) -> RendererPref {
	match toml::from_str::<toml::Table>(Text).ok().and_then(|T| T.get("renderer").and_then(|V| V.as_str()).map(str::to_owned)).as_deref() {
		Some("gpu") => RendererPref::Gpu,
		Some("cpu") => RendererPref::Cpu,
		_ => RendererPref::Auto,
	}
}

pub fn start_renderer_mode(Dock: bool) -> gpui_platform_windows::hybrid::RendererMode {

	let Pref = env_renderer_pref().unwrap_or_else(|| path().and_then(|p| std::fs::read_to_string(p).ok()).map_or(RendererPref::Auto, |T| text_renderer_pref(&T)));
	renderer_mode(Pref, Dock)

}

pub fn follow_system_appearance(Cx: &mut App) {
	if matches!(Cx.global::<Settings>().theme, ThemePref::System) {
		apply_window_theme(Cx);
	}
}

#[cfg(windows)]
pub(crate) fn follow_system_motion(Cx: &mut App) {
	Cx.set_reduce_motion(!fw_win::sysparams::client_area_animation());
}

#[cfg(target_os = "linux")]
pub(crate) fn follow_system_motion(Cx: &mut App) {

	use ashpd::desktop::settings::{ReducedMotion, Settings as Portal};
	use futures::StreamExt as _;

	Cx.spawn(async move |Cx| {
		let Ok(Portal) = Portal::new().await else { return };
		let Changes = Portal.receive_reduced_motion_changed().await;
		let mut Last = false;
		let mut Apply = |Value| {
			let _ = Cx.try_update(|Cx| {
				if Cx.reduce_motion() == Last {
					Last = Value == ReducedMotion::ReducedMotion;
					Cx.set_reduce_motion(Last);
				}
			});
		};
		if let Ok(Value) = Portal.reduced_motion().await {
			Apply(Value);
		}
		if let Ok(mut Changes) = Changes {
			while let Some(Value) = Changes.next().await {
				Apply(Value);
			}
		}
	}).detach();

}

pub(crate) fn popup_material(Choice: MenuMaterial) -> fw_ui::look::Material {

	use fw_ui::look::Material;
	match Choice {
		MenuMaterial::Automatic => Material::Automatic,
		MenuMaterial::Solid => Material::Solid,
		MenuMaterial::Mica => Material::Mica,
		MenuMaterial::MicaAlt => Material::MicaAlt,
		MenuMaterial::Acrylic => Material::Acrylic,
		MenuMaterial::Glass => Material::Glass,
	}

}

pub fn apply_window_theme(Cx: &mut App) {

	let Family = refresh_interface_font(Cx);
	#[cfg(windows)]
	if let Some(Panel) = crate::dock::panel_theme(Cx) {
		return Panel.install(Family, Cx);
	}
	let mut p = crate::theme::Palette::for_appearance(Cx.global::<Settings>().theme, || Cx.window_appearance());
	crate::themes::apply(&mut p);
	p.install(Family, Cx);
	crate::addon_look::refresh(Cx);

}

pub(crate) struct InterfaceFont(pub SharedString);
impl Global for InterfaceFont {}

pub(crate) fn refresh_interface_font(Cx: &mut App) -> SharedString {

	crate::themes::prepare_font(Cx);
	let S = Cx.global::<Settings>();
	let ExplorerFont = S.windows_file_explorer_theme && S.explorer_metrics;
	let Chosen = crate::themes::font().or_else(|| S.font.clone());
	let Family: SharedString = if let Some(F) = Chosen {
		crate::ui_font::prepare(&F, Cx);
		F.into()
	} else if ExplorerFont {
		"Segoe UI".into()
	} else {
		fw_ui::theme::system_font(Cx)
	};
	Cx.set_global(InterfaceFont(Family.clone()));
	Family

}

pub fn prewarm_icon_pack(Cx: &mut App) {

	let S = Cx.global::<Settings>();
	if S.icon_theme != IconThemePref::Freedesktop || S.icon_theme_pack.is_empty() {
		return;
	}
	crate::icon_theme::prewarm_known_folders();
	let Pack = S.icon_theme_pack.clone();
	Cx.spawn(async move |Cx| {
		Cx.background_executor().spawn(async move { crate::icon_theme::prewarm(&Pack) }).await;
		Cx.update(|Cx| Cx.refresh_windows());
	})
	.detach();

}

pub(crate) fn window_theme_changed(Old: &Settings, New: &Settings) -> bool {
	Old.theme != New.theme || Old.theme_folder != New.theme_folder || Old.accent_color != New.accent_color
		|| Old.menu_material != New.menu_material || Old.font != New.font || Old.text_percent != New.text_percent
		|| Old.windows_file_explorer_theme != New.windows_file_explorer_theme || Old.explorer_metrics != New.explorer_metrics
}

static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn changes() -> u64 {
	CHANGES.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn hide_names(S: &Settings) -> Vec<String> {
	if S.hide_names { fw_core::entry::name_patterns(&S.hide_name_list) } else { Vec::new() }
}

pub fn update(Cx: &mut App, F: impl FnOnce(&mut Settings)) {

	let Old = Cx.global::<Settings>().clone();
	Cx.update_global::<Settings, _>(|S, _| F(S));
	CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	#[cfg(windows)]
	if Old.hyperdrive_enabled && !Cx.global::<Settings>().hyperdrive_enabled
		&& crate::hyperdrive::mount::defer(crate::hyperdrive::mount::End::Disable, Cx) {
		Cx.update_global::<Settings, _>(|S, _| S.hyperdrive_enabled = true);
	}
	let S = Cx.global::<Settings>().clone();
	let WindowChanged = window_theme_changed(&Old, &S);
	let DirectlookReload = WindowChanged
		|| S.run_in_background != Old.run_in_background
		|| S.hide_tray_icon != Old.hide_tray_icon;
	if S.dialog_windows_apps != Old.dialog_windows_apps || S.dialog_windows_off != Old.dialog_windows_off {
		crate::picker::mirror_windows_apps(S.dialog_windows_apps.clone(), S.dialog_windows_off.clone());
	}
	if S.state_api != Old.state_api {
		crate::state_api::apply(S.state_api, Cx);
	}
	#[cfg(windows)]
	if S.hyperdrive_enabled != Old.hyperdrive_enabled && !crate::background::side_process() && !crate::background::one_shot() {
		crate::hyperdrive::apply(S.hyperdrive_enabled, Cx);
	}
	S.apply_side_effects();
	if WindowChanged {
		apply_window_theme(Cx);
	}
	let IconPackChanged = S.icon_theme != Old.icon_theme || S.icon_theme_pack != Old.icon_theme_pack || S.theme_folder != Old.theme_folder;
	let ThemeChanged = S.theme != Old.theme;
	std::thread::spawn(move || {
		S.save();
		if DirectlookReload {
			crate::look::ipc::send(crate::look::ipc::Msg::Reload, false);
		}
		crate::dock::control::sync_process(&S);
	});
	crate::ferry::apply(Cx);
	if IconPackChanged || ThemeChanged {
		crate::icon_theme::clear_caches();
		crate::image_cache::clear_for_pack_change(Cx);
	}
	if IconPackChanged {
		crate::icon_theme::refresh_packs();
		prewarm_icon_pack(Cx);
	}
	crate::addon_look::refresh(Cx);
	Cx.refresh_windows();

}

pub fn update_live(Cx: &mut App, F: impl FnOnce(&mut Settings)) {

	static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
	let Old = Cx.global::<Settings>().clone();
	Cx.update_global::<Settings, _>(|S, _| F(S));
	CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	Cx.global::<Settings>().apply_side_effects();
	let LookChanged = Old.theme != Cx.global::<Settings>().theme;
	if LookChanged {
		apply_window_theme(Cx);
		crate::icon_theme::clear_caches();
		crate::image_cache::clear_for_pack_change(Cx);
		prewarm_icon_pack(Cx);
	}
	crate::addon_look::refresh(Cx);
	Cx.refresh_windows();
	let Mine = SERIAL.fetch_add(1, Ordering::Relaxed) + 1;
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
		if SERIAL.load(Ordering::Relaxed) == Mine {
			Cx.update(|Cx| {
				let Snapshot = Cx.global::<Settings>().clone();
				std::thread::spawn(move || {
					Snapshot.save();
					crate::dock::control::sync_process(&Snapshot);
				});
			});
		}
	})
	.detach();

}

pub fn starts_rename_after_create(S: &Settings) -> bool {
	S.rename_new_item
}

#[cfg(test)]
mod tests {
	#[test]
	fn duration_column_defaults_off_and_roundtrips_in_settings() {

		let Def = Settings::default();
		assert!(!Def.columns.duration, "the Duration column is opt-in");
		assert_eq!(Def.columns.duration_width, 90);
		let Older = Settings::parse_lenient("[columns]\nmodified = true\n").unwrap();
		assert!(!Older.columns.duration && Older.columns.duration_width == 90);
		let mut S = Settings::default();
		S.columns.duration = true;
		S.columns.duration_width = 124;
		let Text = toml::to_string_pretty(&S).unwrap();
		let Back: Settings = toml::from_str(&Text).unwrap();
		assert!(Back.columns.duration);
		assert_eq!(Back.columns.duration_width, 124);
		let mut Reset = S;
		crate::settings_reset::reset_all_fields(&mut Reset);
		assert!(!Reset.columns.duration && Reset.columns.duration_width == 90);

	}

	#[test]
	fn theme_updates_include_fonts_and_accents_but_skip_unrelated_switches() {

		let Old = Settings::default();
		let mut New = Old.clone();
		New.rename_new_item = !New.rename_new_item;
		assert!(!super::window_theme_changed(&Old, &New));
		New.font = Some("Inal Sans".into());
		assert!(super::window_theme_changed(&Old, &New));
		New.font = None;
		New.accent_color = "#348CAB".into();
		assert!(super::window_theme_changed(&Old, &New));

	}

	#[test]
	fn renaming_a_new_item_is_on_by_default_and_survives_save_and_load() {

		let Def = Settings::default();
		assert!(Def.rename_new_item, "discussion 2907: on by default");
		assert!(super::starts_rename_after_create(&Def), "a new item opens its rename box by default");

		let mut settings = Settings::parse_lenient("").unwrap();
		assert!(settings.rename_new_item);
		settings.rename_new_item = false;
		assert!(!super::starts_rename_after_create(&settings));
		let Text = toml::to_string_pretty(&settings).unwrap();
		assert!(Text.contains("rename_new_item = false"), "{Text}");
		let Restored = Settings::parse_migrated(&Text).unwrap();
		assert!(!Restored.rename_new_item);
		assert!(!super::starts_rename_after_create(&Restored));

		let ExplicitOn = Settings::parse_migrated("rename_new_item = true\n").unwrap();
		assert!(ExplicitOn.rename_new_item);
		assert!(super::starts_rename_after_create(&ExplicitOn));

	}

	#[test]
	fn a_resized_folder_follows_settings_for_which_columns_are_on() {

		let mut settings = super::ColumnPrefs::default();
		settings.created = true;
		settings.git = false;
		let mut Folder = super::ColumnPrefs::default();
		Folder.widths[1] = 220;
		Folder.follow_settings(&settings);
		assert!(Folder.created && !Folder.git);
		assert_eq!(Folder.widths[1], 220);

		let Before = Folder.clone();
		Folder.widths[1] = 240;
		Folder.properties = vec!["System.Media.Duration:180".into()];
		Folder.note_folder_choice(&Before);
		assert!(Folder.chosen_in_folder);

		let mut Resized = Before.clone();
		Resized.widths[1] = 240;
		Resized.note_folder_choice(&Before);
		assert!(!Resized.chosen_in_folder);

		Folder.created = false;
		Folder.follow_settings(&settings);
		assert!(!Folder.created);

	}

	#[test]
	fn hypersearch_file_result_limit_defaults_and_survives_save_and_load() {

		let mut settings = super::Settings::parse_lenient("quick_search = true\n").unwrap();
		assert_eq!(settings.quick_search_file_limit(), 7);

		settings.quick_search_file_limit = 30;
		let Text = toml::to_string_pretty(&settings).unwrap();
		let mut Restored = super::Settings::parse_migrated(&Text).unwrap();
		assert_eq!(Restored.quick_search_file_limit(), 30);

		Restored.quick_search_file_limit = 0;
		assert_eq!(Restored.quick_search_file_limit(), 1);
		Restored.quick_search_file_limit = usize::MAX;
		assert_eq!(Restored.quick_search_file_limit(), 60);

	}

	#[test]
	fn usb_stop_hotkey_is_off_by_default_and_survives_save_and_load() {

		let mut settings = super::Settings::parse_lenient("").unwrap();
		assert!(!settings.usb_stop_hotkey);
		assert!(settings.usb_stop_hotkey_keys.is_empty());

		settings.usb_stop_hotkey = true;
		settings.usb_stop_hotkey_keys = "ctrl-alt-u".into();
		let Text = toml::to_string_pretty(&settings).unwrap();
		let Restored = super::Settings::parse_migrated(&Text).unwrap();
		assert!(Restored.usb_stop_hotkey);
		assert_eq!(Restored.usb_stop_hotkey_keys, "ctrl-alt-u");

	}

	#[test]
	fn the_default_sort_columns_after_the_first_survive_save_and_load() {

		use fw_core::{SortDir, SortKey};
		let mut S = super::Settings::parse_lenient("").unwrap();
		assert!(S.default_sort_then.is_empty());
		S.default_sort = SortKey::Type;
		S.default_sort_then = vec![(SortKey::Size, SortDir::Desc), (SortKey::Name, SortDir::Asc)];
		let Text = toml::to_string_pretty(&S).unwrap();
		let Back = super::Settings::parse_migrated(&Text).unwrap();
		assert_eq!(Back.default_sort, SortKey::Type);
		assert_eq!(Back.default_sort_then, S.default_sort_then, "{Text}");
		let mut Single = Back;
		Single.default_sort_then.clear();
		assert!(!toml::to_string_pretty(&Single).unwrap().contains("default_sort_then"));

	}

	#[test]
	fn search_max_results_defaults_and_survives_save_and_load() {

		let mut settings = super::Settings::parse_lenient("").unwrap();
		assert_eq!(settings.search_max_results, 50_000);
		settings.search_max_results = 200_000;
		let Text = toml::to_string_pretty(&settings).unwrap();
		assert!(Text.contains("search_max_results = 200000"), "{Text}");
		let Restored = super::Settings::parse_migrated(&Text).unwrap();
		assert_eq!(Restored.search_max_results, 200_000);

	}

	#[test]
	fn quicklook_path_roundtrips_without_enabling_external_preview() {

		let mut S = Settings::parse_lenient("").unwrap();
		assert!(!S.space_quicklook && S.quicklook_path.is_empty());
		S.quicklook_path = r"C:\Portable Apps\QuickLook\QuickLook.exe".into();
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&S).unwrap()).unwrap();
		assert!(!Back.space_quicklook);
		assert_eq!(Back.quicklook_path, S.quicklook_path);

	}

	#[test]
	fn emoji_panel_is_independent_and_off_for_old_settings() {

		assert!(!Settings::default().emoji_panel);
		assert!(!Settings::default().emoji_panel_stay_open);
		let Old = Settings::parse_lenient("").unwrap();
		assert!(!Old.emoji_panel && !Old.emoji_panel_stay_open);
		let Bad = Settings::parse_lenient("emoji_panel_stay_open = \"yes\"\n").unwrap();
		assert!(!Bad.emoji_panel_stay_open);
		let S = Settings { emoji_panel: true, emoji_panel_stay_open: true, ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&S).unwrap()).unwrap();
		assert!(Back.emoji_panel && Back.emoji_panel_stay_open && !Back.shell_clip_panel);

	}

	#[test]
	fn the_keys_left_to_other_programs_are_off_by_default() {

		let D = Settings::default();
		assert!(!D.dock_leave_win_shift_s && !D.dock_leave_win_v);
		let Old = Settings::parse_lenient("dock_enabled = true\n").unwrap();
		assert!(!Old.dock_leave_win_shift_s && !Old.dock_leave_win_v);
		let S = Settings { dock_leave_win_shift_s: true, dock_leave_win_v: true, ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&S).unwrap()).unwrap();
		assert!(Back.dock_leave_win_shift_s && Back.dock_leave_win_v);

	}

	#[test]
	fn shell_clip_panel_is_off_by_default() {

		assert!(!Settings::default().shell_clip_panel);
		assert!(!Settings::parse_lenient("").unwrap().shell_clip_panel, "a file from before the switch reads it as off");
		let mut S = Settings::default();
		S.shell_clip_panel = true;
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&S).unwrap()).unwrap();
		assert!(Back.shell_clip_panel);
		S.shell_clip_panel = false;
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&S).unwrap()).unwrap();
		assert!(!Back.shell_clip_panel);

	}

	#[test]
	fn an_ftp_pin_survives_a_save_and_a_load() {

		let mut S = super::Settings::default();
		let Url = std::path::PathBuf::from("ftp://user:pw@host/enpub/sub");
		S.pinned = Some(vec![Url.clone()]);
		let Text = toml::to_string_pretty(&S).unwrap();
		let Back = super::Settings::parse_migrated(&Text).unwrap();
		assert_eq!(Back.pinned, Some(vec![Url]), "{Text}");

	}

	#[test]
	fn the_start_reads_the_renderer_from_the_settings_text() {

		use super::{RendererPref as P, text_renderer_pref};
		assert_eq!(text_renderer_pref("renderer = \"cpu\"\nlanguage = \"tr\"\n"), P::Cpu);
		assert_eq!(text_renderer_pref("renderer = \"gpu\"\n"), P::Gpu);
		assert_eq!(text_renderer_pref("renderer = \"auto\"\n"), P::Auto);
		assert_eq!(text_renderer_pref("language = \"tr\"\n"), P::Auto);
		assert_eq!(text_renderer_pref("not toml {{{"), P::Auto);

	}

	#[test]
	fn the_dock_stays_on_the_graphics_card_unless_the_user_chose_the_software_renderer() {

		use super::{RendererPref as P, renderer_mode};
		#[cfg(target_os = "linux")]
		use crate::gpui_platform_windows;
		use gpui_platform_windows::hybrid::RendererMode as M;
		assert_eq!(renderer_mode(P::Auto, false), M::Auto, "the file manager keeps the automatic switch");
		assert_eq!(renderer_mode(P::Auto, true), M::Gpu, "the dock never builds a software device on its own");
		assert_eq!(renderer_mode(P::Cpu, true), M::Cpu, "a choice made on purpose is kept");
		assert_eq!(renderer_mode(P::Gpu, true), M::Gpu);
		assert_eq!(renderer_mode(P::Gpu, false), M::Gpu);
		assert_eq!(renderer_mode(P::Cpu, false), M::Cpu);

	}

	#[test]
	fn the_snow_density_preset_becomes_the_amount_slider_once() {

		let Light = super::Settings::parse_migrated("seasonal_snow_density = \"light\"\n").unwrap();
		assert_eq!(Light.snow().amount, 60);
		assert_eq!(Light.seasonal_snow_density, super::SnowDensity::Normal);
		let Heavy = super::Settings::parse_migrated("seasonal_snow_density = \"heavy\"\n").unwrap();
		assert_eq!(Heavy.snow().amount, 220);
		let Plain = super::Settings::parse_migrated("seasonal_snow_density = \"normal\"\n").unwrap();
		assert_eq!(Plain.snow(), super::SnowConfig::default());
		assert_eq!(super::Settings::parse_migrated("").unwrap().snow(), super::SnowConfig::default());
		let Set = super::Settings::parse_migrated("seasonal_snow_density = \"light\"\nseasonal_snow_amount = 250\nseasonal_snow_size = 150\n").unwrap();
		assert_eq!((Set.snow().amount, Set.snow().size), (250, 150));
		let Back = super::Settings::parse_migrated(&toml::to_string_pretty(&Set).unwrap()).unwrap();
		assert_eq!(Back.snow(), Set.snow());
		let Wild = super::Settings::parse_migrated("seasonal_snow_amount = 9000\nseasonal_snow_speed = 9000\n").unwrap();
		assert_eq!((Wild.snow().amount, Wild.snow().speed), (320, 250));

	}

	#[test]
	fn the_new_years_decorations_are_turned_off_once() {

		let mut S = super::Settings::parse_lenient("seasonal_decor = true\n").unwrap();
		S.migrate();
		assert!(!S.seasonal_decor && S.seasonal_reset_done);
		let mut S = super::Settings::parse_lenient("seasonal_decor = true\nseasonal_reset_done = true\n").unwrap();
		S.migrate();
		assert!(S.seasonal_decor);

	}

	#[test]
	fn keeping_the_decorations_off_the_dock_is_read_from_the_file_and_off_by_default() {

		let mut S = super::Settings::parse_lenient("seasonal_decor = true\nseasonal_reset_done = true\n").unwrap();
		S.migrate();
		assert!(S.seasonal_decor && !S.seasonal_decor_no_dock);
		let mut S = super::Settings::parse_lenient("seasonal_decor = true\nseasonal_reset_done = true\nseasonal_decor_no_dock = true\n").unwrap();
		S.migrate();
		assert!(S.seasonal_decor && S.seasonal_decor_no_dock);

	}

	#[test]
	fn the_minimize_flight_is_turned_on_once_where_off_was_the_old_default() {

		let Before = "first_start_ms = 1795000000000\ndock_minimize_flight = false\n";
		let mut S = super::Settings::parse_lenient(Before).unwrap();
		S.migrate();
		assert!(S.dock_minimize_flight && S.flight_offered);
		let mut S = super::Settings::parse_lenient(&format!("{Before}flight_offered = true\n")).unwrap();
		S.migrate();
		assert!(!S.dock_minimize_flight);
		let mut S = super::Settings::parse_lenient("first_start_ms = 1797700000000\ndock_minimize_flight = false\n").unwrap();
		S.migrate();
		assert!(!S.dock_minimize_flight && S.flight_offered);
		let mut S = super::Settings::parse_lenient("dock_minimize_flight = false\n").unwrap();
		S.migrate();
		assert!(!S.dock_minimize_flight);

	}

	#[test]
	fn background_is_turned_on_once_where_off_was_the_old_default() {

		let Before = "first_start_ms = 1795000000000\nrun_in_background = false\n";
		let mut S = super::Settings::parse_lenient(Before).unwrap();
		S.migrate();
		assert!(S.run_in_background && S.background_notice_due && S.background_offered);
		let mut S = super::Settings::parse_lenient(&format!("{Before}background_offered = true\n")).unwrap();
		S.migrate();
		assert!(!S.run_in_background && !S.background_notice_due);
		let mut S = super::Settings::parse_lenient(&format!("{Before}tips_done = [\"background\"]\n")).unwrap();
		S.migrate();
		assert!(!S.run_in_background && !S.background_notice_due);
		let mut S = super::Settings::parse_lenient("first_start_ms = 1797000000000\nrun_in_background = false\n").unwrap();
		S.migrate();
		assert!(!S.run_in_background && !S.background_notice_due);
		let mut S = super::Settings::parse_lenient("run_in_background = false\n").unwrap();
		S.migrate();
		assert!(!S.run_in_background && !S.background_notice_due);
		let mut S = super::Settings::parse_lenient("first_start_ms = 1795000000000\n").unwrap();
		S.migrate();
		assert!(S.run_in_background && !S.background_notice_due);

	}

	#[test]
	fn a_built_in_switch_off_list_starts_empty_and_is_kept_as_written() {

		assert!(super::Settings::default().dialog_windows_off.is_empty());
		let mut S = super::Settings::parse_lenient("dialog_windows_off = [\"firefox.exe\"]\n").unwrap();
		S.migrate();
		assert_eq!(S.dialog_windows_off, vec!["firefox.exe".to_string()]);

	}
	#[test]
	fn details_moves_to_adaptive_once() {

		let mut S = super::Settings::parse_lenient("default_view = \"details\"\n").unwrap();
		S.migrate();
		assert_eq!(S.default_view, super::DefaultView::Adaptive);
		assert!(S.adaptive_offered);
		let mut S = super::Settings::parse_lenient("default_view = \"details\"\nadaptive_offered = true\n").unwrap();
		S.migrate();
		assert_eq!(S.default_view, super::DefaultView::Details);
		let mut S = super::Settings::parse_lenient("default_view = \"grid\"\n").unwrap();
		S.migrate();
		assert_eq!(S.default_view, super::DefaultView::Grid);

	}

	use super::{ArchiveOpen, Settings, SidebarRecyclePlace, ThemePref};

	#[test]
	fn dock_hide_places_migrates_and_independent_switches_roundtrip() {

		let Def = Settings::parse_migrated("").unwrap();
		assert!(!Def.dock_hide_places && !Def.dock_hide_recycle_bin && !Def.dock_hide_downloads);
		let Text = toml::to_string(&Def).unwrap();
		assert!(!Text.contains("dock_hide_places"));

		let Migrated = Settings::parse_migrated("dock_hide_places = true\n").unwrap();
		assert!(Migrated.dock_hide_recycle_bin && Migrated.dock_hide_downloads);
		assert!(!Migrated.dock_hide_places);
		assert!(!toml::to_string(&Migrated).unwrap().contains("dock_hide_places"));

		let Explicit = Settings::parse_migrated("dock_hide_places = true\ndock_hide_recycle_bin = true\ndock_hide_downloads = false\n").unwrap();
		assert!(Explicit.dock_hide_recycle_bin && !Explicit.dock_hide_downloads && !Explicit.dock_hide_places);

		let OnlyBin = Settings::parse_migrated("dock_hide_recycle_bin = true\n").unwrap();
		assert!(OnlyBin.dock_hide_recycle_bin && !OnlyBin.dock_hide_downloads);
		let OnlyDl = Settings::parse_migrated("dock_hide_downloads = true\n").unwrap();
		assert!(!OnlyDl.dock_hide_recycle_bin && OnlyDl.dock_hide_downloads);

	}

	#[test]
	fn devices_hidden_with_the_drives_stay_hidden_once() {

		let mut S = Settings::parse_migrated("sidebar_hidden = [\"drives\", \"cloud\"]\n").unwrap();
		assert_eq!(S.sidebar_hidden, ["drives", "cloud", "devices"]);
		S.sidebar_hidden.retain(|H| H != "devices");
		let Back = Settings::parse_migrated(&toml::to_string(&S).unwrap()).unwrap();
		assert_eq!(Back.sidebar_hidden, ["drives", "cloud"]);
		assert!(Settings::parse_migrated("").unwrap().sidebar_hidden.is_empty());
		assert_eq!(Settings::parse_migrated("sidebar_hidden = [\"network\"]\n").unwrap().sidebar_hidden, ["network"]);
		assert_eq!(Settings::parse_migrated("sidebar_hidden = [\"devices\", \"drives\"]\n").unwrap().sidebar_hidden, ["devices", "drives"]);

	}

	#[test]
	fn recycle_bin_placement_defaults_migrates_and_roundtrips() {

		let Old: Settings = Settings::parse_migrated("sidebar_hidden = [\"recycle\"]\n").unwrap();
		assert_eq!(Old.sidebar_recycle_place, SidebarRecyclePlace::Bottom);
		assert!(!Old.sidebar_bin_in_list);
		assert_eq!(Old.recycle_pin_position, None);
		let Text = toml::to_string(&Old).unwrap();
		assert!(!Text.contains("sidebar_recycle_place"));
		assert!(!Text.contains("sidebar_bin_in_list"));

		let Migrated = Settings::parse_migrated("sidebar_bin_in_list = true\n").unwrap();
		assert_eq!(Migrated.sidebar_recycle_place, SidebarRecyclePlace::List);
		assert!(!Migrated.sidebar_bin_in_list);

		let Explicit = Settings::parse_migrated("sidebar_bin_in_list = true\nsidebar_recycle_place = \"pinned\"\n").unwrap();
		assert_eq!(Explicit.sidebar_recycle_place, SidebarRecyclePlace::Pinned);
		assert!(!Explicit.sidebar_bin_in_list);

		let Chosen = Settings {
			sidebar_recycle_place: SidebarRecyclePlace::Pinned,
			recycle_pin_position: Some(2),
			..Old
		};
		let Back = Settings::parse_migrated(&toml::to_string(&Chosen).unwrap()).unwrap();
		assert_eq!(Back.sidebar_recycle_place, SidebarRecyclePlace::Pinned);
		assert_eq!(Back.recycle_pin_position, Some(2));
		assert_eq!(Back.sidebar_hidden, vec!["recycle"]);

	}

	#[test]
	fn extra_compact_sidebar_preserves_existing_density_choices() {
		for OldCompact in [false, true] {
			let Old: Settings = toml::from_str(&format!("sidebar_compact = {OldCompact}")).unwrap();
			assert_eq!(Old.sidebar_compact, OldCompact);
			assert!(!Old.sidebar_extra_compact);
			let Text = toml::to_string(&Old).unwrap();
			assert!(!Text.contains("sidebar_extra_compact"));
			let Chosen = Settings { sidebar_extra_compact: true, ..Old };
			let Back: Settings = toml::from_str(&toml::to_string(&Chosen).unwrap()).unwrap();
			assert!(Back.sidebar_extra_compact);
			assert_eq!(Back.sidebar_compact, OldCompact);
		}
	}

	#[test]
	fn hide_tray_icon_defaults_off_and_persists_across_roundtrip() {

		let Def = Settings::default();
		assert!(!Def.hide_tray_icon);
		assert!(Def.run_in_background);
		let DefaultToml = toml::to_string_pretty(&Def).unwrap();
		assert!(!DefaultToml.contains("hide_tray_icon"), "default settings must not gain hide_tray_icon key");

		let Hidden = Settings { hide_tray_icon: true, ..Def };
		let Text = toml::to_string_pretty(&Hidden).unwrap();
		assert!(Text.contains("hide_tray_icon = true"), "{Text}");
		let Back = Settings::parse_migrated(&Text).unwrap();
		assert!(Back.hide_tray_icon);
		assert!(Back.run_in_background);

		let ExplicitOff = Settings::parse_migrated("hide_tray_icon = false\n").unwrap();
		assert!(!ExplicitOff.hide_tray_icon);

	}

	#[test]
	fn dock_power_skip_confirmation_defaults_off_and_persists_across_roundtrip() {

		let Def = Settings::default();
		assert!(!Def.dock_power_skip_confirmation);
		let DefaultToml = toml::to_string_pretty(&Def).unwrap();
		assert!(!DefaultToml.contains("dock_power_skip_confirmation"), "default settings must not gain dock_power_skip_confirmation key");

		let Skipped = Settings { dock_power_skip_confirmation: true, ..Def };
		let Text = toml::to_string_pretty(&Skipped).unwrap();
		assert!(Text.contains("dock_power_skip_confirmation = true"), "{Text}");
		let Back = Settings::parse_migrated(&Text).unwrap();
		assert!(Back.dock_power_skip_confirmation);

		let ExplicitOff = Settings::parse_migrated("dock_power_skip_confirmation = false\n").unwrap();
		assert!(!ExplicitOff.dock_power_skip_confirmation);
		assert!(!Settings::parse_lenient("dock_power_skip_confirmation = \"yes\"\n").unwrap().dock_power_skip_confirmation, "a wrong value falls back to off");

	}

	#[test]
	fn roundtrip_and_defaults() {

		let S = Settings { show_hidden: true, session_tabs: vec!["C:\\".into()], ..Default::default() };
		let T = toml::to_string_pretty(&S).unwrap();
		let Back: Settings = toml::from_str(&T).unwrap();
		assert!(Back.show_hidden);
		assert_eq!(Back.session_tabs, vec!["C:\\".to_string()]);
		let Partial: Settings = toml::from_str("theme = \"dark\"").unwrap();
		assert_eq!(Partial.theme, ThemePref::Dark);
		assert_eq!(Partial.icon_theme, super::IconThemePref::Windows);
		let Legacy: Settings = toml::from_str("icon_theme = \"xp\"").unwrap();
		assert_eq!(Legacy.icon_theme, super::IconThemePref::Legacy);
		assert!(Partial.restore_session);

	}

	#[test]
	fn icon_theme_choice_and_pack_roundtrip() {

		let S = Settings { icon_theme: super::IconThemePref::Freedesktop, icon_theme_pack: "Papirus".into(), ..Default::default() };
		let Back: Settings = toml::from_str(&toml::to_string_pretty(&S).unwrap()).unwrap();
		assert_eq!(Back.icon_theme, super::IconThemePref::Freedesktop);
		assert_eq!(Back.icon_theme_pack, "Papirus");
		let Modern: Settings = toml::from_str("icon_theme = \"freedesktop\"\nicon_theme_pack = \"Adwaita\"\n").unwrap();
		assert_eq!(Modern.icon_theme, super::IconThemePref::Freedesktop);
		assert_eq!(Modern.icon_theme_pack, "Adwaita");
		let Bad = Settings::parse_lenient("icon_theme = \"nope\"\nicon_theme_pack = 7\n").unwrap();
		assert_eq!(Bad.icon_theme, super::IconThemePref::Legacy, "an unknown older value stays inert");
		assert!(Bad.icon_theme_pack.is_empty(), "a non-string pack is ignored");

	}

	#[test]
	fn the_sessions_second_panes_survive_the_file() {

		use super::SessionPane;
		let Panes = vec![SessionPane { tab: 0, location: "D:\\Yedek".into(), active: true }, SessionPane { tab: 2, location: String::new(), active: false }];
		let S = Settings { session_tabs: vec!["C:\\".into(), "E:\\".into(), "F:\\".into()], session_panes: Panes.clone(), ..Default::default() };
		let Back: Settings = toml::from_str(&toml::to_string_pretty(&S).unwrap()).unwrap();
		assert_eq!(Back.session_panes, Panes);
		assert_eq!(Back.session_tabs.len(), 3);
		let Old: Settings = toml::from_str("session_tabs = [\"C:\\\\\"]").unwrap();
		assert!(Old.session_panes.is_empty());
		let Part: Settings = toml::from_str("[[session_panes]]\ntab = 1").unwrap();
		assert_eq!(Part.session_panes, [SessionPane { tab: 1, location: String::new(), active: false }]);

	}

	#[test]
	fn the_preview_position_leaves_no_key_until_it_is_asked_for() {

		use fw_core::previewpane::{BOTTOM_DEFAULT_H, PreviewPos};
		let D = Settings::default();
		assert_eq!((D.preview_position, D.preview_height, D.preview_picture_height), (PreviewPos::Right, BOTTOM_DEFAULT_H, None));
		let Text = toml::to_string_pretty(&D).unwrap();
		assert!(!Text.contains("preview_position") && !Text.contains("preview_height") && !Text.contains("preview_picture_height"), "default settings must not gain keys");
		let Resized = Settings { preview_picture_height: Some(380.), ..Default::default() };
		let Back: Settings = toml::from_str(&toml::to_string_pretty(&Resized).unwrap()).unwrap();
		assert_eq!(Back.preview_picture_height, Some(380.));
		let Bottom = Settings { preview_position: PreviewPos::Bottom, preview_height: 260., ..Default::default() };
		let Text = toml::to_string_pretty(&Bottom).unwrap();
		assert!(Text.contains("preview_position = \"bottom\"") && Text.contains("preview_height = 260.0"), "{Text}");
		let Back: Settings = toml::from_str(&Text).unwrap();
		assert_eq!((Back.preview_position, Back.preview_height), (PreviewPos::Bottom, 260.));
		let Odd: Settings = toml::from_str("preview_position = \"left\"
show_hidden = true").unwrap();
		assert_eq!(Odd.preview_position, PreviewPos::Right);
		assert!(Odd.show_hidden);

	}

	#[test]
	fn a_sidebar_section_folds_and_opens_again_and_is_kept() {

		let mut S = Settings::default();
		assert!(!S.sidebar_section_folded("drives"), "every section starts open");
		assert!(!toml::to_string_pretty(&S).unwrap().contains("sidebar_folded"), "default settings must not gain keys");
		S.toggle_sidebar_section("drives");
		S.toggle_sidebar_section("tags");
		assert!(S.sidebar_section_folded("drives") && S.sidebar_section_folded("tags"));
		assert!(!S.sidebar_section_folded("pinned"), "folding one section leaves the others open");
		let Back: Settings = toml::from_str(&toml::to_string_pretty(&S).unwrap()).unwrap();
		assert!(Back.sidebar_section_folded("drives") && Back.sidebar_section_folded("tags"), "kept across a restart");
		S.toggle_sidebar_section("drives");
		assert!(!S.sidebar_section_folded("drives"), "a second click opens it again");
		assert_eq!(S.sidebar_folded, ["tags"], "opened, it leaves nothing behind");
		let Old: Settings = toml::from_str("sidebar_hidden = [\"network\"]").unwrap();
		assert!(Old.sidebar_folded.is_empty());

	}

	#[test]
	fn menu_prefs_default_to_true() {

		use crate::settings::MenuPrefs;
		let Prefs = MenuPrefs::default();
		assert!(Prefs.open, "Open should be visible by default");
		assert!(Prefs.properties, "Properties should be visible by default");
		assert!(Prefs.refresh, "Refresh should be visible by default");
		assert!(Prefs.show_hidden, "Show hidden items should be visible by default");
		let Old: MenuPrefs = toml::from_str("refresh = false").unwrap();
		assert!(!Old.refresh && Old.sort && Old.group_by && Old.disk_usage && Old.copy_name);
		assert!(!Prefs.open_in_background_tab, "Open in new tab in background is off by default: \"Open in new tab\" stays a side button");

	}

	#[test]
	fn a_double_click_on_a_tab_does_not_close_it_until_asked() {

		assert!(!Settings::default().double_click_closes_tab, "issue 2906: off by default, a double click is easy to make by accident");
		let Old: Settings = serde_json::from_str("{}").unwrap();
		assert!(!Old.double_click_closes_tab);

	}

	#[test]
	fn archives_open_here_unless_the_user_chose_otherwise() {

		assert_eq!(Settings::default().archives_open_in, ArchiveOpen::Here, "a settings file written before the other pane existed opens archives as it did");
		for (Json, Choice) in [
			("\"here\"", ArchiveOpen::Here),
			("\"new_tab\"", ArchiveOpen::NewTab),
			("\"new_window\"", ArchiveOpen::NewWindow),
			("\"other_pane\"", ArchiveOpen::OtherPane),
		] {
			assert_eq!(serde_json::from_str::<ArchiveOpen>(Json).unwrap(), Choice);
			assert_eq!(serde_json::to_string(&Choice).unwrap(), Json);
		}

	}
}

pub(crate) fn argument_list(Text: &str) -> Vec<String> {
	match crate::program_launch::split_arguments(Text) {
		Ok(Args) => Args.into_iter().map(|Arg| Arg.to_string_lossy().into_owned()).collect(),
		Err(E) => {
			log::warn!("arguments {Text:?}: {E:#}");
			Vec::new()
		}
	}
}

#[cfg(test)]
mod lenient_tests {
	use super::{DEFAULT_EXPLORER_SIDEBAR_WIDTH, DEFAULT_SIDEBAR_WIDTH, Settings};

	#[test]
	fn popup_material_defaults_to_automatic_and_parses_saved_choices() {

		use super::MenuMaterial;
		assert_eq!(Settings::parse_lenient("").unwrap().menu_material, MenuMaterial::Automatic);
		for (Stored, Expected) in [
			("auto", MenuMaterial::Automatic),
			("automatic", MenuMaterial::Automatic),
			("mica", MenuMaterial::Mica),
			("micaalt", MenuMaterial::MicaAlt),
			("acrylic", MenuMaterial::Acrylic),
			("solid", MenuMaterial::Solid),
			("glass", MenuMaterial::Glass),
		] {
			assert_eq!(Settings::parse_lenient(&format!("menu_material = \"{Stored}\"")).unwrap().menu_material, Expected);
		}

	}

	#[test]
	fn popup_material_automatic_preserves_host_and_explorer_appearance() {

		use super::MenuMaterial::{Automatic, Glass, Mica, Solid};
		use fw_ui::look::Popup;
		let Resolve = |Choice, Owner, Explorer, Materials, glass| super::popup_material(Choice).resolve(Owner, Explorer, Materials, glass);
		assert_eq!(Resolve(Automatic, false, false, true, true), Popup::Acrylic);
		assert_eq!(Resolve(Automatic, true, false, true, true), Popup::Glass);
		assert_eq!(Resolve(Automatic, true, true, true, true), Popup::Card);
		assert_eq!(Resolve(Automatic, false, true, false, true), Popup::Card);
		assert_eq!(Resolve(Automatic, false, false, false, true), Popup::Plain);
		assert_eq!(Resolve(Mica, true, true, true, true), Popup::Mica);
		assert_eq!(Resolve(Mica, true, true, false, true), Popup::Card);
		assert_eq!(Resolve(Solid, true, false, true, true), Popup::Card);
		assert_eq!(Resolve(Glass, false, true, true, true), Popup::Glass);
		assert_eq!(Resolve(Glass, false, true, false, true), Popup::Glass);
		assert_eq!(Resolve(Glass, true, false, false, false), Popup::Card);

	}

	#[test]
	fn windows_file_explorer_theme_defaults_off_and_round_trips() {

		assert!(!Settings::default().windows_file_explorer_theme);
		assert_eq!(Settings::default().sidebar_width, DEFAULT_SIDEBAR_WIDTH);
		assert_eq!(Settings::default().explorer_sidebar_width, None);
		assert_eq!(Settings::default().sidebar_width_for_explorer_look(), DEFAULT_EXPLORER_SIDEBAR_WIDTH);
		assert_eq!(
			Settings { sidebar_width: 420., ..Default::default() }.sidebar_width_for_explorer_look(),
			420.
		);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().windows_file_explorer_theme, "older settings files omit the new option");

		let Enabled = Settings { windows_file_explorer_theme: true, explorer_sidebar_width: Some(410.), ..Default::default() };
		let Text = toml::to_string_pretty(&Enabled).unwrap();
		assert!(Text.contains("windows_file_explorer_theme = true"));
		let Back = Settings::parse_lenient(&Text).unwrap();
		assert!(Back.windows_file_explorer_theme);
		assert_eq!(Back.explorer_sidebar_width, Some(410.));
		assert_eq!(Back.sidebar_width_for_explorer_look(), 410.);

	}

	#[test]
	fn user_folders_section_defaults_off_and_round_trips() {

		assert!(!Settings::default().sidebar_user_folders);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().sidebar_user_folders, "older settings files omit the new option");
		let On = Settings { sidebar_user_folders: true, ..Default::default() };
		let Text = toml::to_string_pretty(&On).unwrap();
		assert!(Text.contains("sidebar_user_folders = true"));
		let Back = Settings::parse_lenient(&Text).unwrap();
		assert!(Back.sidebar_user_folders);
		assert_eq!(Back.pinned, Settings::default().pinned);

	}

	#[test]
	fn folder_groups_default_off_and_round_trip_beside_the_pins() {

		let S = Settings::parse_lenient("theme = \"dark\"\npinned = ['C:\\Work']\n").unwrap();
		assert!(!S.sidebar_groups_on && S.sidebar_groups.is_empty(), "older settings files have no groups");
		let Groups = vec![
			super::SidebarGroup { name: "Projects".into(), folders: vec![r"D:\Projects\website".into(), r"D:\Projects\app".into()], folded: false },
			super::SidebarGroup { name: "Work".into(), folders: vec![r"C:\Work\clients".into()], folded: true },
		];
		let On = Settings { sidebar_groups_on: true, sidebar_groups: Groups.clone(), pinned: S.pinned.clone(), ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&On).unwrap()).unwrap();
		assert!(Back.sidebar_groups_on);
		assert_eq!(Back.sidebar_groups, Groups);
		assert_eq!(Back.pinned, Some(vec![std::path::PathBuf::from(r"C:\Work")]), "the pins are a list of their own");

	}

	#[test]
	fn unknown_values_fall_back_per_field() {

		let S = Settings::parse_lenient("theme = \"mor\"
show_hidden = true
sidebar_width = \"geniş\"
yeni_alan = 3").unwrap();
		assert!(S.show_hidden, "valid fields survive");
		assert_eq!(S.sidebar_width, Settings::default().sidebar_width);
		assert!(Settings::parse_lenient("[[[bozuk").is_err(), "syntax errors still fail");

	}

	#[test]
	fn glass_backdrop_round_trips() {

		use super::BackdropPref;
		let S = Settings { backdrop: BackdropPref::Glass, ..Default::default() };
		let Text = toml::to_string_pretty(&S).unwrap();
		assert!(Text.contains("backdrop = \"glass\""), "serialized as \"glass\": {Text}");
		let Back: Settings = toml::from_str(&Text).unwrap();
		assert_eq!(Back.backdrop, BackdropPref::Glass);
		assert_eq!(Settings::parse_lenient(&Text).unwrap().backdrop, BackdropPref::Glass);
		assert_eq!(Settings::default().backdrop, BackdropPref::Mica);

	}

	#[test]
	fn hyperglass_defaults_match_the_engine_and_the_shipped_look() {

		let D = Settings::default();
		let Engine = fw_win::glass::LookParams::DEFAULT;
		assert_eq!(D.hyperglass_look(), Engine, "the settings default is the engine's default");
		assert_eq!(super::HG_DEFAULT.map(f32::from)[..4], [Engine.frost, Engine.tint, Engine.refraction, Engine.saturation]);
		assert_eq!(D.hg_surface, 50);
		assert_eq!(super::hg_surface(), 50, "the palette's atomic starts at the default as well");

	}

	#[test]
	fn hyperglass_values_round_trip() {

		let S = Settings { hg_frost: 0, hg_tint: 100, hg_refraction: 13, hg_flat_maximized: true, hg_saturation: 77, hg_surface: 5, ..Default::default() };
		let Text = toml::to_string_pretty(&S).unwrap();
		let Back = Settings::parse_lenient(&Text).unwrap();
		assert_eq!((Back.hg_frost, Back.hg_tint, Back.hg_refraction, Back.hg_saturation, Back.hg_surface), (0, 100, 13, 77, 5));
		assert!(Back.hg_flat_maximized);
		let Old = Settings::parse_lenient("theme = \"dark\"
").unwrap();
		assert_eq!(super::HG_DEFAULT, [Old.hg_frost, Old.hg_tint, Old.hg_refraction, Old.hg_saturation, Old.hg_surface]);
		assert!(!Old.hg_flat_maximized);

	}

	#[test]
	fn a_bad_hyperglass_value_costs_only_that_field() {

		let S = Settings::parse_lenient(
			"hg_frost = -3
hg_tint = \"cok\"
hg_refraction = 12.5
hg_saturation = 9999
hg_surface = 80
show_hidden = true
",
		)
		.unwrap();
		assert_eq!(S.hg_frost, super::HG_DEFAULT[0]);
		assert_eq!(S.hg_tint, super::HG_DEFAULT[1]);
		assert_eq!(S.hg_refraction, super::HG_DEFAULT[2]);
		assert_eq!(S.hg_saturation, super::HG_DEFAULT[3]);
		assert_eq!(S.hg_surface, 80, "the good value next to the bad ones is kept");
		assert!(S.show_hidden);

	}

	#[test]
	fn a_hyperglass_value_above_100_is_cut_when_used() {

		let S = Settings::parse_lenient("hg_frost = 200
hg_tint = 101
").unwrap();
		assert_eq!((S.hg_frost, S.hg_tint), (200, 101), "the file's number is kept as it is");
		let Look = S.hyperglass_look();
		assert_eq!((Look.frost, Look.tint), (100.0, 100.0));

	}

	#[test]
	fn resetting_hyperglass_leaves_the_rest_alone() {

		let mut S = Settings { hg_frost: 1, hg_tint: 2, hg_refraction: 3, hg_saturation: 4, hg_surface: 5, show_hidden: true, ..Default::default() };
		S.reset_hyperglass();
		assert_eq!(super::HG_DEFAULT, [S.hg_frost, S.hg_tint, S.hg_refraction, S.hg_saturation, S.hg_surface]);
		assert!(S.show_hidden);

	}

	#[test]
	fn unknown_backdrop_value_costs_only_that_field() {

		use super::BackdropPref;
		let S = Settings::parse_lenient("backdrop = \"cam\"
show_hidden = true
theme = \"dark\"
").unwrap();
		assert_eq!(S.backdrop, BackdropPref::Mica);
		assert!(S.show_hidden);
		assert_eq!(S.theme, super::ThemePref::Dark);

	}

	#[test]
	fn placeholder_icons_applies_by_item_kind() {

		use super::PlaceholderIconsPref as P;
		assert!(!P::Off.applies(true) && !P::Off.applies(false));
		assert!(P::Folders.applies(true) && !P::Folders.applies(false));
		assert!(!P::Files.applies(true) && P::Files.applies(false));
		assert!(P::All.applies(true) && P::All.applies(false));
		for Pref in [P::Off, P::Folders, P::Files, P::All] {
			assert_eq!(P::from_u8(Pref.as_u8()), Pref);
		}
		assert_eq!(P::from_u8(99), P::Off);

	}

	#[test]
	fn placeholder_icons_round_trip_and_legacy_booleans() {

		use super::PlaceholderIconsPref as P;
		assert_eq!(Settings::parse_lenient("windows_placeholder_icons = false\n").unwrap().windows_placeholder_icons, P::Off);
		assert_eq!(Settings::parse_lenient("windows_placeholder_icons = true\n").unwrap().windows_placeholder_icons, P::All);
		assert!(toml::to_string_pretty(&Settings { windows_placeholder_icons: P::Off, ..Default::default() }).unwrap().contains("windows_placeholder_icons = false"));
		assert!(toml::to_string_pretty(&Settings { windows_placeholder_icons: P::All, ..Default::default() }).unwrap().contains("windows_placeholder_icons = true"));
		for (Pref, Expected) in [(P::Folders, "windows_placeholder_icons = \"folders\""), (P::Files, "windows_placeholder_icons = \"files\"")] {
			let Text = toml::to_string_pretty(&Settings { windows_placeholder_icons: Pref, ..Default::default() }).unwrap();
			assert!(Text.contains(Expected), "{Text}");
			assert_eq!(Settings::parse_lenient(&Text).unwrap().windows_placeholder_icons, Pref);
		}
		assert_eq!(Settings::parse_lenient("windows_placeholder_icons = \"off\"\n").unwrap().windows_placeholder_icons, P::Off);
		assert_eq!(Settings::parse_lenient("windows_placeholder_icons = \"all\"\n").unwrap().windows_placeholder_icons, P::All);
		let Bad = Settings::parse_lenient("windows_placeholder_icons = \"bogus\"\nshow_hidden = true\n").unwrap();
		assert_eq!(Bad.windows_placeholder_icons, P::Off);
		assert!(Bad.show_hidden);
		let LegacyOn = Settings::parse_lenient("windows_placeholder_icons = true\n").unwrap();
		assert_eq!(LegacyOn.windows_preview_icons, None);
		assert_eq!(LegacyOn.effective_windows_preview_icons(), P::All);
		assert!(!toml::to_string_pretty(&LegacyOn).unwrap().contains("windows_preview_icons"));
		let Split = Settings { windows_placeholder_icons: P::Folders, windows_preview_icons: Some(P::Off), ..Default::default() };
		assert_eq!(Split.effective_windows_preview_icons(), P::Off);
		let SplitText = toml::to_string_pretty(&Split).unwrap();
		assert!(SplitText.contains("windows_preview_icons = false"), "{SplitText}");
		let SplitBack = Settings::parse_lenient(&SplitText).unwrap();
		assert_eq!((SplitBack.windows_placeholder_icons, SplitBack.windows_preview_icons), (P::Folders, Some(P::Off)));

	}

	#[test]
	fn statusbar_media_duration_defaults_off_and_round_trips() {

		assert!(!Settings::default().statusbar_media_duration);

		let Empty: Settings = toml::from_str("").unwrap();
		assert!(!Empty.statusbar_media_duration);

		let Legacy = Settings::parse_lenient("theme = \"dark\"\n").unwrap();
		assert!(!Legacy.statusbar_media_duration);

		let On = Settings { statusbar_media_duration: true, ..Default::default() };
		let Text = toml::to_string_pretty(&On).unwrap();
		let Back: Settings = toml::from_str(&Text).unwrap();
		assert!(Back.statusbar_media_duration);
		let LenientBack = Settings::parse_lenient(&Text).unwrap();
		assert!(LenientBack.statusbar_media_duration);

	}

	#[test]
	fn folder_animations_defaults_off_and_round_trips_all_modes() {

		use super::FolderAnimPref;

		assert_eq!(Settings::default().folder_animations, FolderAnimPref::Off);
		assert_eq!(toml::from_str::<Settings>("").unwrap().folder_animations, FolderAnimPref::Off);

		for Mode in [
			FolderAnimPref::Off,
			FolderAnimPref::Auto,
			FolderAnimPref::BottomToTop,
			FolderAnimPref::TopToBottom,
			FolderAnimPref::RightToLeft,
			FolderAnimPref::LeftToRight,
		] {
			let S = Settings { folder_animations: Mode, ..Default::default() };
			let Text = toml::to_string_pretty(&S).unwrap();
			assert_eq!(toml::from_str::<Settings>(&Text).unwrap().folder_animations, Mode);
			assert_eq!(Settings::parse_lenient(&Text).unwrap().folder_animations, Mode);
			assert_eq!(FolderAnimPref::from_u8(Mode.to_u8()), Mode);
		}

	}
}

fn sync_name_index(On: bool, Excluded: &[String], LetIn: &[String], HardDrives: bool, Drives: &[String], Clouds: &[String]) {

	use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
	if crate::background::side_process() {
		return;
	}
	static STATE: AtomicU8 = AtomicU8::new(0);
	static EXCLUDED: parking_lot::Mutex<Option<Vec<String>>> = parking_lot::Mutex::new(None);
	static HARD_DRIVES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
	static DRIVES: parking_lot::Mutex<Option<Vec<String>>> = parking_lot::Mutex::new(None);
	static CLOUDS: parking_lot::Mutex<Option<Vec<String>>> = parking_lot::Mutex::new(None);
	static LET_IN: parking_lot::Mutex<Option<Vec<String>>> = parking_lot::Mutex::new(None);
	let ListChanged = {
		let mut E = EXCLUDED.lock();
		let ExcludedChanged = E.as_deref() != Some(Excluded);
		let mut c = CLOUDS.lock();
		let CloudsChanged = c.as_deref() != Some(Clouds);
		if CloudsChanged {
			*c = Some(Clouds.to_vec());
		}
		if ExcludedChanged || CloudsChanged {
			let Picked: Vec<String> = Clouds.iter().map(|S| S.trim_end_matches('\\').to_lowercase()).collect();
			let mut Skip: Vec<std::path::PathBuf> = Excluded.iter().map(std::path::PathBuf::from).collect();
			for R in fw_win::syncroots::list() {
				let p = R.path.to_string_lossy().trim_end_matches('\\').to_lowercase();
				if !Picked.iter().any(|K| *K == p) {
					Skip.push(R.path.clone());
				}
			}
			fw_win::nameindex::set_excluded(&Skip);
		}
		if ExcludedChanged {
			*E = Some(Excluded.to_vec());
		}
		let mut Changed = HARD_DRIVES.swap(HardDrives, Ordering::Relaxed) != HardDrives || ExcludedChanged || CloudsChanged;
		let mut D = DRIVES.lock();
		if D.as_deref() != Some(Drives) {
			*D = Some(Drives.to_vec());
			Changed = true;
		}
		let mut L = LET_IN.lock();
		if L.as_deref() != Some(LetIn) {
			fw_win::nameindex::set_let_in(LetIn);
			*L = Some(LetIn.to_vec());
			Changed = true;
		}
		Changed
	};
	let Want = if On { 2 } else { 1 };
	let Was = STATE.swap(Want, Ordering::Relaxed);
	if Was == Want && !(On && ListChanged && Was != 0) {
		return;
	}
	static NEWEST: AtomicU64 = AtomicU64::new(0);
	static TURN: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
	let Mine = NEWEST.fetch_add(1, Ordering::Relaxed) + 1;
	if !On {
		std::thread::spawn(move || {
			let _turn = TURN.lock();
			if NEWEST.load(Ordering::Relaxed) == Mine {
				fw_win::indexer::stop();
			}
		});
		return;
	}
	let Delay = if Was == 0 { 5 } else { 0 };
	let Choices: Vec<String> = Excluded.iter().chain(Clouds).chain(LetIn).cloned().collect();
	let Drives = Drives.to_vec();
	let Clouds = Clouds.to_vec();
	std::thread::spawn(move || {
		std::thread::sleep(std::time::Duration::from_secs(Delay));
		let _turn = TURN.lock();
		if NEWEST.load(Ordering::Relaxed) != Mine {
			return;
		}
		let Extra = (std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_some() || std::env::var_os("FOLDWICK_INSTANCE").is_some()) && std::env::var_os("FOLDWICK_INDEX").is_none();
		if STATE.load(Ordering::Relaxed) != 2 || std::env::var_os("FOLDWICK_NO_INDEX").is_some() || Extra {
			return;
		}
		let Dir = match std::env::var_os("FOLDWICK_CONFIG_DIR").map(std::path::PathBuf::from).or_else(fw_win::portable::data_dir) {
			Some(Cfg) => Cfg.join("index"),
			None => std::env::var_os("LOCALAPPDATA").map_or_else(std::env::temp_dir, std::path::PathBuf::from).join("foldwick").join("index"),
		};
		fw_win::indexer::forget_made_otherwise(&Dir, &Choices);
		let Roots = match std::env::var("FOLDWICK_INDEX_ROOTS") {
			Ok(V) => V.split(';').filter(|S| !S.is_empty()).map(std::path::PathBuf::from).collect(),
			Err(_) => {
				let mut Roots = if Drives.is_empty() { fw_win::indexer::local_roots(HARD_DRIVES.load(Ordering::Relaxed)) } else { fw_win::indexer::roots_for_letters(&Drives) };
				Roots.extend(Clouds.iter().map(std::path::PathBuf::from));
				Roots
			}
		};
		fw_win::indexer::start(Roots, Dir);
	});

}

#[cfg(test)]
mod dock_tests {
	use super::Settings;

	#[test]
	fn the_dock_is_off_keeps_windows_out_from_under_it_and_has_no_city() {

		let S = Settings::default();
		assert!(!S.dock_enabled, "experimental: off until asked for");
		assert!(S.dock_reserve);
		assert!(S.dock_weather_city.is_empty(), "no city, so no weather request");
		let Old = Settings::parse_lenient("theme = \"dark\"\n").unwrap();
		assert!(!Old.dock_enabled && Old.dock_reserve && Old.dock_weather_city.is_empty());
		assert!(!Old.dock_window_titles);
		assert!(!Old.dock_bar_app_theme);

	}

	#[test]
	fn the_dock_opens_our_own_control_centre_unless_told_not_to() {

		assert!(Settings::default().dock_own_control_centre);
		assert!(Settings::parse_lenient("theme = \"dark\"
").unwrap().dock_own_control_centre, "a file from before it: on");
		let off = Settings { dock_own_control_centre: false, ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&off).unwrap()).unwrap();
		assert!(!Back.dock_own_control_centre);
		assert!(Settings::parse_lenient("dock_own_control_centre = 3
").unwrap().dock_own_control_centre, "a wrong value falls back to the default");

	}

	#[test]
	fn the_volume_symbol_opens_the_mixer_only_when_asked_to() {

		assert!(!Settings::default().dock_volume_mixer);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_volume_mixer, "a file from before it: off");
		let On = Settings { dock_volume_mixer: true, ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&On).unwrap()).unwrap();
		assert!(Back.dock_volume_mixer, "on survives a save and a load");
		assert!(!Settings::parse_lenient("dock_volume_mixer = \"yes\"\n").unwrap().dock_volume_mixer, "a wrong value falls back to the default");

	}

	#[test]
	fn the_volume_right_click_menu_is_off_unless_asked_for() {

		assert!(!Settings::default().dock_volume_right_click_menu);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_volume_right_click_menu, "a file from before it: off");
		let On = Settings { dock_volume_right_click_menu: true, ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&On).unwrap()).unwrap();
		assert!(Back.dock_volume_right_click_menu, "on survives a save and a load");
		assert!(!Settings::parse_lenient("dock_volume_right_click_menu = \"yes\"\n").unwrap().dock_volume_right_click_menu, "a wrong value falls back to the default");

	}

	#[test]
	fn hyperisland_is_off_unless_turned_on() {

		assert!(!Settings::default().dock_hyperisland);
		assert!(!Settings::default().dock_hyperisland_lock_keys);
		assert!(!Settings::default().dock_hyperisland_hide_music_fullscreen);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_hyperisland_hide_music_fullscreen, "a file from before it: off");
		let On = Settings { dock_hyperisland: true, dock_hyperisland_hide_music_fullscreen: true, ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&On).unwrap()).unwrap();
		assert!(Back.dock_hyperisland, "on survives a save and a load");
		assert!(Back.dock_hyperisland_hide_music_fullscreen, "hide music in full screen survives a save and a load");
		assert!(!Settings::parse_lenient("dock_hyperisland = 3\n").unwrap().dock_hyperisland, "a wrong value falls back to off");
		assert!(!Settings::parse_lenient("dock_hyperisland_hide_music_fullscreen = 3\n").unwrap().dock_hyperisland_hide_music_fullscreen, "a wrong value falls back to off");

	}

	#[test]
	fn dock_calendar_weeks_are_opt_in_and_survive_a_save() {

		assert!(!Settings::default().dock_calendar_weeks);
		assert!(!Settings::parse_lenient("dock_own_calendar = true\n").unwrap().dock_calendar_weeks);
		let On = Settings { dock_calendar_weeks: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&On).unwrap()).unwrap().dock_calendar_weeks);

	}

	#[test]
	fn the_dock_opens_our_own_calendar_and_notification_panels_unless_told_not_to() {

		let D = Settings::default();
		assert!(D.dock_own_calendar && D.dock_own_notifications);
		let Old = Settings::parse_lenient("theme = \"dark\"
").unwrap();
		assert!(Old.dock_own_calendar && Old.dock_own_notifications, "a file from before them: on");
		let off = Settings { dock_own_calendar: false, dock_own_notifications: false, ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&off).unwrap()).unwrap();
		assert!(!Back.dock_own_calendar && !Back.dock_own_notifications, "off survives a save and a load");
		let Wrong = Settings::parse_lenient("dock_own_calendar = \"nein\"
dock_own_notifications = 3
").unwrap();
		assert!(Wrong.dock_own_calendar && Wrong.dock_own_notifications, "wrong values fall back to the default");

	}

	#[test]
	fn the_language_at_the_caret_is_off_unless_asked_for() {

		assert!(!Settings::default().dock_language_hint);
		assert!(!Settings::parse_lenient("theme = \"dark\"
").unwrap().dock_language_hint, "a file from before it: off");
		let On = Settings { dock_language_hint: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&On).unwrap()).unwrap().dock_language_hint);
		assert!(!Settings::parse_lenient("dock_language_hint = \"yes\"
").unwrap().dock_language_hint, "a wrong value: off");

	}

	#[test]
	fn the_weather_from_the_position_is_off_unless_asked_for() {

		assert!(!Settings::default().dock_weather_location);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_weather_location, "a file from before it: off");
		let On = Settings { dock_weather_location: true, ..Default::default() };
		let Text = toml::to_string_pretty(&On).unwrap();
		assert!(Settings::parse_lenient(&Text).unwrap().dock_weather_location);
		assert!(!Settings::parse_lenient("dock_weather_location = \"yes\"\n").unwrap().dock_weather_location, "a wrong value falls back to off");
		assert!(!Text.to_lowercase().contains("latitude") && !Text.to_lowercase().contains("longitude"));

	}

	#[test]
	fn the_icon_shadow_is_off_unless_asked_for() {

		assert!(!Settings::default().dock_icon_shadow);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_icon_shadow, "a file from before it: off");
		let On = Settings { dock_icon_shadow: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&On).unwrap()).unwrap().dock_icon_shadow);
		assert!(!Settings::parse_lenient("dock_icon_shadow = \"yes\"\n").unwrap().dock_icon_shadow, "a wrong value falls back to off");

	}

	#[test]
	fn the_dock_opens_our_own_start_unless_told_not_to() {

		assert!(Settings::default().dock_own_start);
		assert!(Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_own_start, "a file from before it: on");
		let off = Settings { dock_own_start: false, ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&off).unwrap()).unwrap();
		assert!(!Back.dock_own_start);
		assert!(Settings::parse_lenient("dock_own_start = \"nein\"\n").unwrap().dock_own_start, "a wrong value falls back to the default");

	}

	#[test]
	fn the_dock_settings_round_trip() {

		use super::DockPosition;
		assert_eq!(Settings::default().dock_position, DockPosition::Bottom);
		assert!(Settings::default().dock_start_icon.is_empty());
		assert!(Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_start_icon.is_empty());
		let S = Settings { dock_enabled: true, dock_reserve: false, dock_show_task_manager: true, dock_window_titles: true, dock_bar_app_theme: true, dock_position: DockPosition::Right, dock_weather_city: "Erzincan".into(), dock_start_icon: "custom-start.png".into(), ..Default::default() };
		let Text = toml::to_string_pretty(&S).unwrap();
		let Back = Settings::parse_lenient(&Text).unwrap();
		assert!(Back.dock_enabled);
		assert!(!Back.dock_reserve);
		assert!(Back.dock_show_task_manager);
		assert!(!Settings::default().dock_show_task_manager);
		assert!(Back.dock_window_titles);
		assert!(Back.dock_bar_app_theme);
		assert_eq!(Back.dock_weather_city, "Erzincan");
		assert_eq!(Back.dock_start_icon, "custom-start.png");
		assert_eq!(Back.dock_position, DockPosition::Right);
		assert_eq!(Back.dock_position.edge(), fw_win::dock::layout::DockEdge::Right);
		assert_eq!(Settings::default().dock_maximized_backdrop, super::DockMaximizedBackdrop::Off);
		assert!(!Settings::default().dock_backdrop_always);
		assert!(!Settings::default().dock_unified);
		let Unified = Settings { dock_unified: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&Unified).unwrap()).unwrap().dock_unified);
		assert!(!super::DockMaximizedBackdrop::Off.is_on());
		assert!(!super::DockMaximizedBackdrop::Off.needs_maximized_watch(false, false));
		assert!(!super::DockMaximizedBackdrop::Off.needs_maximized_watch(true, false));
		assert!(!super::DockMaximizedBackdrop::Off.needs_maximized_watch(true, true));
		for Mode in [
			super::DockMaximizedBackdrop::MergeBar,
			super::DockMaximizedBackdrop::Blur,
			super::DockMaximizedBackdrop::Solid,
		] {
			assert!(Mode.is_on());
			assert!(Mode.needs_maximized_watch(false, false));
			assert!(!Mode.needs_maximized_watch(true, false));
			assert!(Mode.needs_maximized_watch(true, true), "stepping the bar back needs the maximised state even with the bar always on");
			for Always in [false, true] {
				let M = Settings { dock_maximized_backdrop: Mode, dock_backdrop_always: Always, ..Default::default() };
				let BackM = Settings::parse_lenient(&toml::to_string_pretty(&M).unwrap()).unwrap();
				assert_eq!(BackM.dock_maximized_backdrop, Mode);
				assert_eq!(BackM.dock_backdrop_always, Always);
			}
		}
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_backdrop_always);
		assert!(!Settings::parse_lenient("dock_backdrop_always = \"yes\"\n").unwrap().dock_backdrop_always);
		let Removed = Settings::parse_lenient("dock_maximized_backdrop = \"always_bar\"\nshow_hidden = true\n").unwrap();
		assert_eq!(Removed.dock_maximized_backdrop, super::DockMaximizedBackdrop::Off);
		assert!(Removed.show_hidden);

	}

	#[test]
	fn one_or_many_calendar_addresses_load_and_round_trip() {

		assert!(Settings::default().dock_calendar_url.is_empty());
		let Old = Settings::parse_lenient("dock_calendar_url = \"https://a.example/a.ics\"\n").unwrap();
		assert_eq!(Old.dock_calendar_url, "https://a.example/a.ics", "an address saved before several feeds stays as it was");
		let Many = "https://a.example/a.ics\nhttps://b.example/b.ics\n";
		let S = Settings { dock_calendar_url: Many.into(), ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&S).unwrap()).unwrap();
		assert_eq!(Back.dock_calendar_url, Many);

	}

	#[test]
	fn dock_backdrop_always_activates_merge_bar_and_blocks_off() {

		use super::DockMaximizedBackdrop::{Blur, MergeBar, Off, Solid};

		assert!(Off.allowed_when_always(false));
		assert!(!Off.allowed_when_always(true));
		for Mode in [MergeBar, Blur, Solid] {
			assert!(Mode.allowed_when_always(false));
			assert!(Mode.allowed_when_always(true));
		}

		let mut S = Settings::default();
		assert_eq!((S.dock_maximized_backdrop, S.dock_backdrop_always), (Off, false));
		S.set_dock_backdrop_always(true);
		assert_eq!((S.dock_maximized_backdrop, S.dock_backdrop_always), (MergeBar, true));

		for Mode in [Blur, Solid] {
			let mut S = Settings { dock_maximized_backdrop: Mode, dock_backdrop_always: false, ..Default::default() };
			S.set_dock_backdrop_always(true);
			assert_eq!((S.dock_maximized_backdrop, S.dock_backdrop_always), (Mode, true));
			S.set_dock_backdrop_always(false);
			assert_eq!((S.dock_maximized_backdrop, S.dock_backdrop_always), (Mode, false));
		}

		let mut S = Settings { dock_maximized_backdrop: MergeBar, dock_backdrop_always: true, ..Default::default() };
		S.set_dock_maximized_backdrop(Off);
		assert_eq!(S.dock_maximized_backdrop, MergeBar);
		for Mode in [Blur, Solid, MergeBar] {
			S.set_dock_maximized_backdrop(Mode);
			assert_eq!(S.dock_maximized_backdrop, Mode);
		}
		S.set_dock_backdrop_always(false);
		assert_eq!(S.dock_maximized_backdrop, MergeBar);
		S.set_dock_maximized_backdrop(Off);
		assert_eq!(S.dock_maximized_backdrop, Off);

	}

	#[test]
	fn the_magnification_is_full_by_default_and_round_trips() {

		use super::DockMagnify;
		use fw_win::dock::magnify::Strength;
		assert_eq!(Settings::default().dock_magnify, DockMagnify::Full);
		assert!(Settings::default().open_rules.is_empty());
		assert!(Settings::default().accent_color.is_empty());
		assert_eq!(Settings::parse_lenient("accent_color = '#F7630C'\n").unwrap().accent_color, "#F7630C");
		assert_eq!(fw_win::accent::parse_hex(&Settings::parse_lenient("accent_color = 'turuncu'\n").unwrap().accent_color), None);
		let Rule = fw_core::openrules::OpenRule { exts: vec!["dll".into(), "sys".into()], programs: vec![r"C:\Araçlar\dnSpy.exe".into()], double_click: false, only_these: true };
		let Text = toml::to_string_pretty(&Settings { open_rules: vec![Rule.clone()], ..Default::default() }).unwrap();
		assert!(Text.contains("[[open_rules]]"), "{Text}");
		assert_eq!(Settings::parse_lenient(&Text).unwrap().open_rules, vec![Rule]);
		let ByHand = Settings::parse_lenient("[[open_rules]]\nexts = [\"js\"]\nprograms = ['C:\\x.exe']\n").unwrap();
		assert!(ByHand.open_rules[0].double_click, "a list written by hand without the switch opens on a double click");
		assert!(Settings::default().dock_scroll_volume);
		assert!(Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_scroll_volume);
		assert!(!Settings::parse_lenient("dock_scroll_volume = false\n").unwrap().dock_scroll_volume);
		assert!(!Settings::default().dock_scroll_volume_overall);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_scroll_volume_overall);
		assert!(Settings::parse_lenient("dock_scroll_volume_overall = true\n").unwrap().dock_scroll_volume_overall);
		assert_eq!(Settings::default().dock_scroll_volume_step, 0);
		assert_eq!(Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_scroll_volume_step, 0);
		assert_eq!(Settings::parse_lenient("dock_scroll_volume_step = 1\n").unwrap().dock_scroll_volume_step, 1);
		assert_eq!(Settings::parse_lenient("theme = \"dark\"\n").unwrap().dock_magnify, DockMagnify::Full, "a file from before has none: the default");
		for (M, S, Name) in [(DockMagnify::Off, Strength::Off, "off"), (DockMagnify::Highlight, Strength::Off, "highlight"), (DockMagnify::Subtle, Strength::Subtle, "subtle"), (DockMagnify::Full, Strength::Full, "full")] {
			assert_eq!(M.strength(), S);
			assert_eq!(M.highlights(), M == DockMagnify::Highlight);
			let Text = toml::to_string_pretty(&Settings { dock_magnify: M, ..Default::default() }).unwrap();
			assert!(Text.contains(&format!("dock_magnify = \"{Name}\"")), "{Text}");
			assert_eq!(Settings::parse_lenient(&Text).unwrap().dock_magnify, M);
		}
		let S = Settings::parse_lenient("dock_magnify = \"huge\"\nshow_hidden = true\n").unwrap();
		assert_eq!(S.dock_magnify, DockMagnify::Full);
		assert!(S.show_hidden);

	}

	#[test]
	fn performance_mode_shows_a_plate_instead_of_magnifying() {

		use super::DockMagnify::{self, Full, Highlight, Off, Subtle};
		let Hover = |DockMagnify: DockMagnify, DockPerformance| Settings { dock_magnify: DockMagnify, dock_performance: DockPerformance, ..Default::default() }.dock_hover();
		for (Chosen, InPerformance) in [(Off, Off), (Highlight, Highlight), (Subtle, Highlight), (Full, Highlight)] {
			assert_eq!(Hover(Chosen, false), Chosen);
			assert_eq!(Hover(Chosen, true), InPerformance);
		}

	}

	#[test]
	fn a_wrong_dock_value_falls_back_without_costing_the_other_settings() {

		let S = Settings::parse_lenient("dock_enabled = \"evet\"\ndock_reserve = false\nshow_hidden = true\n").unwrap();
		assert!(!S.dock_enabled);
		assert!(!S.dock_reserve);
		assert!(S.show_hidden);

	}

	#[test]
	fn tab_focus_cycle_defaults_off_and_round_trips() {

		assert!(!Settings::default().tab_focus_cycle);
		let Older = Settings::parse_lenient("theme = \"dark\"
").unwrap();
		assert!(!Older.tab_focus_cycle);
		let Custom = Settings { tab_focus_cycle: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&Custom).unwrap()).unwrap().tab_focus_cycle);

	}

	#[test]
	fn backspace_defaults_to_history_and_parent_mode_round_trips() {

		assert!(!Settings::default().backspace_to_parent);
		let Older = Settings::parse_lenient("theme = \"dark\"\n").unwrap();
		assert!(!Older.backspace_to_parent);

		let Custom = Settings { backspace_to_parent: true, ..Default::default() };
		let Text = toml::to_string_pretty(&Custom).unwrap();
		assert!(Settings::parse_lenient(&Text).unwrap().backspace_to_parent);

	}

	#[test]
	fn this_pc_opens_home_defaults_on_and_round_trips() {

		assert!(Settings::default().this_pc_opens_home);
		let Older = Settings::parse_lenient("theme = \"dark\"\n").unwrap();
		assert!(Older.this_pc_opens_home);
		let Custom = Settings { this_pc_opens_home: false, ..Default::default() };
		assert!(!Settings::parse_lenient(&toml::to_string_pretty(&Custom).unwrap()).unwrap().this_pc_opens_home);

	}

	#[test]
	fn pane_nav_buttons_default_off_and_round_trip() {

		assert!(!Settings::default().pane_nav_buttons);
		let Older = Settings::parse_lenient("theme = \"dark\"\n").unwrap();
		assert!(!Older.pane_nav_buttons);
		let Custom = Settings { pane_nav_buttons: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&Custom).unwrap()).unwrap().pane_nav_buttons);

	}

	#[test]
	fn parent_row_defaults_off_and_round_trips() {

		assert!(!Settings::default().parent_row);
		let Older = Settings::parse_lenient("theme = \"dark\"
").unwrap();
		assert!(!Older.parent_row);
		let Custom = Settings { parent_row: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&Custom).unwrap()).unwrap().parent_row);

	}

	#[test]
	fn ctrl_number_tab_settings_default_on_and_round_trip() {

		let D = Settings::default();
		assert!(D.ctrl_number_tabs);
		assert!(D.ctrl_9_last_tab);

		let Older = Settings::parse_lenient("theme = \"dark\"\n").unwrap();
		assert!(Older.ctrl_number_tabs);
		assert!(Older.ctrl_9_last_tab);

		let Custom = Settings { ctrl_number_tabs: false, ctrl_9_last_tab: false, ..Default::default() };
		let Text = toml::to_string_pretty(&Custom).unwrap();
		let Parsed = Settings::parse_lenient(&Text).unwrap();
		assert!(!Parsed.ctrl_number_tabs);
		assert!(!Parsed.ctrl_9_last_tab);

	}

	#[test]
	fn reuse_window_on_launch_default_off_and_round_trips() {

		assert!(!Settings::default().reuse_window_on_launch);
		let Older = Settings::parse_lenient("theme = \"dark\"\n").unwrap();
		assert!(!Older.reuse_window_on_launch);
		let Custom = Settings { reuse_window_on_launch: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&Custom).unwrap()).unwrap().reuse_window_on_launch);

	}

	#[test]
	fn tc_confirm_ops_default_off_and_round_trips() {

		assert!(!Settings::default().tc_confirm_ops);
		let Older = Settings::parse_lenient("theme = \"dark\"\n").unwrap();
		assert!(!Older.tc_confirm_ops);
		let Custom = Settings { tc_confirm_ops: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&Custom).unwrap()).unwrap().tc_confirm_ops);

	}

	#[test]
	fn tc_arrows_unmark_default_off_and_round_trip() {

		assert!(!Settings::default().tc_arrows_unmark);
		assert!(!Settings::parse_lenient("tc_keys = true\n").unwrap().tc_arrows_unmark);
		let Custom = Settings { tc_arrows_unmark: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&Custom).unwrap()).unwrap().tc_arrows_unmark);

	}

	#[test]
	fn tc_keys_default_off_and_round_trip() {

		assert!(!Settings::default().tc_keys);
		let Older = Settings::parse_lenient("theme = \"dark\"
").unwrap();
		assert!(!Older.tc_keys);
		let Custom = Settings { tc_keys: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&Custom).unwrap()).unwrap().tc_keys);

	}

	#[test]
	fn vertical_tabs_default_off_and_round_trip() {

		assert!(!Settings::default().vertical_tabs);
		assert_eq!(Settings::default().vertical_tabs_width, 200.0);
		assert!(!Settings::default().vertical_tabs_collapsed);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().vertical_tabs);

		let Custom = Settings { vertical_tabs: true, vertical_tabs_width: 240.0, vertical_tabs_collapsed: true, ..Default::default() };
		let Text = toml::to_string_pretty(&Custom).unwrap();
		let Parsed = Settings::parse_lenient(&Text).unwrap();
		assert!(Parsed.vertical_tabs);
		assert_eq!(Parsed.vertical_tabs_width, 240.0);
		assert!(Parsed.vertical_tabs_collapsed);

	}

	#[test]
	fn dual_pane_tab_card_defaults_off_and_round_trips() {

		assert!(!Settings::default().dual_pane_tab_card);
		let Older = Settings::parse_lenient("theme = \"dark\"
").unwrap();
		assert!(!Older.dual_pane_tab_card);
		let Custom = Settings { dual_pane_tab_card: true, ..Default::default() };
		assert!(Settings::parse_lenient(&toml::to_string_pretty(&Custom).unwrap()).unwrap().dual_pane_tab_card);

	}

	#[test]
	fn glass_availability_only_depends_on_the_no_backdrop_override() {

		assert!(super::glass_available_for(false));
		assert!(!super::glass_available_for(true));

	}

	#[test]
	fn hide_shortcut_extensions_defaults_off_and_round_trips() {

		assert!(!Settings::default().hide_shortcut_extensions);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().hide_shortcut_extensions);
		let Custom = Settings { hide_shortcut_extensions: true, ..Default::default() };
		let Text = toml::to_string_pretty(&Custom).unwrap();
		assert!(Settings::parse_lenient(&Text).unwrap().hide_shortcut_extensions);

	}

	#[test]
	fn middle_click_up_defaults_off_and_round_trips() {

		assert!(!Settings::default().middle_click_up);
		assert!(!Settings::parse_lenient("theme = \"dark\"\n").unwrap().middle_click_up);
		let Custom = Settings { middle_click_up: true, ..Default::default() };
		let Text = toml::to_string_pretty(&Custom).unwrap();
		assert!(Settings::parse_lenient(&Text).unwrap().middle_click_up);

	}
}

#[cfg(test)]
mod hidden_recent_tests {
	use super::HiddenRecent;

	#[test]
	fn a_removal_hides_the_same_path_until_it_is_used_again() {

		let H = HiddenRecent { path: r"C:\a.txt".into(), used_ms: 100 };
		assert!(H.hides(r"c:\A.TXT", 100), "paths compare without case");
		assert!(H.hides(r"C:\a.txt", 90), "an older use is the one removed");
		assert!(!H.hides(r"C:\a.txt", 110), "used again later: shown again");
		assert!(!H.hides(r"C:\b.txt", 100), "another path");

	}

	#[test]
	fn whole_file_fast_path_agrees_with_the_key_by_key_loop() {

		use super::Settings;
		let mut S = Settings::default();
		S.show_hidden = true;
		S.dismissed_update = Some("9.9.9".into());
		let Good = toml::to_string_pretty(&S).unwrap();
		let Fast = Settings::parse_lenient(&Good).unwrap();
		assert_eq!(toml::to_string_pretty(&Fast).unwrap(), Good);
		let Bad = Good.lines().map(|L| if L.starts_with("theme = ") { "theme = \"mor\"" } else { L }).collect::<Vec<_>>().join("\n");
		assert!(Bad != Good, "the test file really has a theme line to spoil");
		let Slow = Settings::parse_lenient(&Bad).unwrap();
		assert!(Slow.show_hidden && Slow.dismissed_update.as_deref() == Some("9.9.9"));

	}

	#[test]
	#[ignore]
	fn settings_parse_timing() {

		use super::Settings;
		let Good = toml::to_string_pretty(&Settings::default()).unwrap();
		let Keys = Good.lines().filter(|L| L.contains(" = ")).count();
		let T = std::time::Instant::now();
		for _ in 0..20 {
			Settings::parse_lenient(&Good).unwrap();
		}
		let Fast = T.elapsed() / 20;
		let Bad = Good.lines().map(|L| if L.starts_with("theme = ") { "theme = \"mor\"" } else { L }).collect::<Vec<_>>().join("\n");
		let T = std::time::Instant::now();
		for _ in 0..20 {
			Settings::parse_lenient(&Bad).unwrap();
		}
		let Slow = T.elapsed() / 20;
		let Table: toml::Table = toml::from_str(&Good).unwrap();
		let T = std::time::Instant::now();
		let WholeOk = <Settings as serde::Deserialize>::deserialize(toml::Value::Table(Table.clone())).is_ok();
		eprintln!("top-level keys {}, whole deserialize ok={WholeOk} in {:?}", Table.len(), T.elapsed());
		eprintln!("settings lines ~{Keys}: whole-file parse {Fast:?}, key-by-key parse {Slow:?}");

	}
}

use gpui::{
	Animation, AnimationExt as _, AnyElement, App, ClickEvent, ClipboardItem, Div, ElementId, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
	ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement as _, Styled, Window, div, px,
};
use fw_ui::{FluentBuilder as _, h_flex};

use crate::settings::Settings;
use crate::settings_view::switch;
use crate::t;
use crate::theme::Palette;

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Page {
	Overview,
	WindowsExplorer,
	WindowsStartup,
	WindowsDialogs,
	AppearanceTheme,
	AppearanceGlass,
	AppearanceText,
	AppearanceWindow,
	AppearanceBars,
	AppearanceSidebar,
	AppearanceHome,
	AppearanceDecorations,
	Dock,
	DockLook,
	DockStart,
	DockApps,
	DockTray,
	DockAltTab,
	DockDesktop,
	FilesView,
	FilesLayout,
	FilesBehaviour,
	FilesDelete,
	FilesCopy,
	FilesArchives,
	FilesSizes,
	FilesTags,
	FilesAliases,
	FilesTypes,
	TabsOpening,
	Tabs,
	DualPane,
	ContextMenu,
	PreviewPane,
	DirectLook,
	DirectLookContent,
	HyperSearch,
	SearchFiles,
	Shortcuts,
	ShortcutsGlobal,
	Mouse,
	HyperMouse,
	AddonStore,
	AddonHyperDownload,
	AddonHyperTask,
	AddonInalterm,
	AddonHypersnip,
	AddonHyperdrive,
	Ferry,
	Organizer,
	Language,
	Updates,
	Backup,
	Performance,
	Permissions,
	Tools,
	Diagnostics,
	Privacy,
	About,
	Help,
}

#[cfg_attr(not(test), allow(dead_code))]
impl Page {
	pub(crate) const ALL: [Page; 60] = [
		Page::Overview,
		Page::WindowsExplorer, Page::WindowsStartup, Page::WindowsDialogs,
		Page::AppearanceTheme, Page::AppearanceGlass, Page::AppearanceText, Page::AppearanceWindow, Page::AppearanceBars,
		Page::AppearanceSidebar, Page::AppearanceHome, Page::AppearanceDecorations,
		Page::Dock, Page::DockLook, Page::DockStart, Page::DockApps, Page::DockTray, Page::DockAltTab, Page::DockDesktop,
		Page::FilesView, Page::FilesLayout, Page::FilesBehaviour, Page::FilesDelete, Page::FilesCopy, Page::FilesArchives,
		Page::FilesSizes, Page::FilesTags, Page::FilesAliases, Page::FilesTypes,
		Page::TabsOpening, Page::Tabs, Page::DualPane,
		Page::ContextMenu,
		Page::PreviewPane, Page::DirectLook, Page::DirectLookContent,
		Page::HyperSearch, Page::SearchFiles,
		Page::Shortcuts, Page::ShortcutsGlobal, Page::Mouse, Page::HyperMouse,
		Page::AddonStore, Page::AddonHyperDownload, Page::AddonHyperTask, Page::AddonInalterm, Page::AddonHypersnip,
		Page::AddonHyperdrive, Page::Ferry, Page::Organizer,
		Page::Language, Page::Updates, Page::Backup, Page::Performance, Page::Permissions, Page::Tools, Page::Diagnostics,
		Page::Privacy,
		Page::About, Page::Help,
	];

	pub(crate) fn address(self) -> &'static str {
		match self {
			Page::Overview => "overview",
			Page::WindowsExplorer => "windows/explorer",
			Page::WindowsStartup => "windows/startup",
			Page::WindowsDialogs => "windows/dialogs",
			Page::AppearanceTheme => "appearance/theme",
			Page::AppearanceGlass => "appearance/glass",
			Page::AppearanceText => "appearance/text",
			Page::AppearanceWindow => "appearance/window",
			Page::AppearanceBars => "appearance/bars",
			Page::AppearanceSidebar => "appearance/sidebar",
			Page::AppearanceHome => "appearance/home",
			Page::AppearanceDecorations => "appearance/decorations",
			Page::Dock => "dock/dock",
			Page::DockLook => "dock/look",
			Page::DockStart => "dock/start",
			Page::DockApps => "dock/apps",
			Page::DockTray => "dock/tray",
			Page::DockAltTab => "dock/alttab",
			Page::DockDesktop => "dock/desktop",
			Page::FilesView => "files/view",
			Page::FilesLayout => "files/layout",
			Page::FilesBehaviour => "files/behaviour",
			Page::FilesDelete => "files/delete",
			Page::FilesCopy => "files/copy",
			Page::FilesArchives => "files/archives",
			Page::FilesSizes => "files/sizes",
			Page::FilesTags => "files/tags",
			Page::FilesAliases => "files/aliases",
			Page::FilesTypes => "files/filetypes",
			Page::TabsOpening => "tabs/opening",
			Page::Tabs => "tabs/tabs",
			Page::DualPane => "tabs/dualpane",
			Page::ContextMenu => "contextmenu",
			Page::PreviewPane => "preview/pane",
			Page::DirectLook => "preview/directlook",
			Page::DirectLookContent => "preview/content",
			Page::HyperSearch => "search/hypersearch",
			Page::SearchFiles => "search/files",
			Page::Shortcuts => "input/shortcuts",
			Page::ShortcutsGlobal => "input/global",
			Page::Mouse => "input/mouse",
			Page::HyperMouse => "input/hypermouse",
			Page::AddonStore => "addons/store",
			Page::AddonHyperDownload => "addons/hyperdownload",
			Page::AddonHyperTask => "addons/hypertask",
			Page::AddonInalterm => "addons/inalterm",
			Page::AddonHypersnip => "addons/hypersnip",
			Page::AddonHyperdrive => "addons/hyperdrive",
			Page::Ferry => "addons/ferry",
			Page::Organizer => "addons/organizer",
			Page::Language => "system/language",
			Page::Updates => "system/updates",
			Page::Backup => "system/backup",
			Page::Performance => "system/performance",
			Page::Permissions => "system/permissions",
			Page::Tools => "system/tools",
			Page::Diagnostics => "system/diagnostics",
			Page::Privacy => "system/privacy",
			Page::About => "about/about",
			Page::Help => "about/help",
		}
	}
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
	Hero,
	Top,
	Child,
	State,
	Bookkeeping,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
	pub field: &'static str,
	pub page: Option<Page>,
	pub role: Role,
}

#[cfg_attr(not(test), allow(dead_code))]
const fn p(Field: &'static str, Page: Option<Page>, Role: Role) -> Place {
	Place { field: Field, page: Page, role: Role }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) const PLACEMENT: &[Place] = {
	use Page::*;
	use Role::*;
	&[
	p("catch_explorer_windows", Some(WindowsExplorer), Child),
	p("run_in_background", Some(WindowsStartup), Top),
	p("hide_tray_icon", Some(WindowsStartup), Child),
	p("picker_see_through", Some(WindowsDialogs), Child),
	p("picker_sidebar_rail", Some(WindowsDialogs), Child),
	p("dialog_placement", Some(WindowsDialogs), Child),
	p("dialog_auto_jump", Some(WindowsDialogs), Child),
	p("dialog_folders", Some(WindowsDialogs), Child),
	p("dialog_windows_apps", Some(WindowsDialogs), Top),
	p("dialog_windows_off", Some(WindowsDialogs), Child),
	p("dialog_last_folders", Some(WindowsDialogs), State),
	p("picker_preview_open", Some(WindowsDialogs), State),
	p("picker_size", Some(WindowsDialogs), State),
	p("picker_place", Some(WindowsDialogs), State),
	p("picker_search_everywhere", Some(WindowsDialogs), State),
	p("theme", Some(AppearanceTheme), Top),
	p("accent_color", Some(AppearanceTheme), Top),
	p("accent_active_tab", Some(AppearanceTheme), Child),
	p("accent_address_bar", Some(AppearanceTheme), Child),
	p("accent_commandbar", Some(AppearanceTheme), Child),
	p("toolbar_accent_icons", Some(AppearanceTheme), Child),
	p("tint", Some(AppearanceTheme), Top),
	p("background_image", Some(AppearanceTheme), Top),
	p("background_opacity", Some(AppearanceTheme), Child),
	p("icon_theme", Some(AppearanceTheme), Top),
	p("icon_theme_pack", Some(AppearanceTheme), Top),
	p("app_icon", Some(AppearanceTheme), Top),
	p("theme_folder", Some(AppearanceTheme), Top),
	p("file_type_colors", Some(AppearanceTheme), Top),
	p("theme_empty_folder_icon", Some(AppearanceTheme), Top),
	p("before_bundle", Some(AppearanceTheme), State),
	p("backdrop", Some(AppearanceGlass), Top),
	p("solid_cleartype", Some(AppearanceGlass), Child),
	p("menu_material", Some(AppearanceGlass), Top),
	p("hg_frost", Some(AppearanceGlass), Child),
	p("hg_tint", Some(AppearanceGlass), Child),
	p("hg_refraction", Some(AppearanceGlass), Child),
	p("hg_saturation", Some(AppearanceGlass), Child),
	p("hg_surface", Some(AppearanceGlass), Child),
	p("hg_flat_maximized", Some(AppearanceGlass), Child),
	p("hg_freeze_behind", Some(AppearanceGlass), Child),
	p("dock_opaque", Some(AppearanceGlass), Top),
	p("dock_opacity", Some(AppearanceGlass), Top),
	p("dock_adaptive_tone", Some(AppearanceGlass), Top),
	p("dock_icon_shadow", Some(AppearanceGlass), Top),
	p("dock_performance", Some(AppearanceGlass), Top),
	p("font", Some(AppearanceText), Top),
	p("text_percent", Some(AppearanceText), Top),
	p("sidebar_text_percent", Some(AppearanceText), Top),
	p("sidebar_icon_px", Some(AppearanceText), Top),
	p("compact_window", Some(AppearanceText), Top),
	p("sidebar_compact", Some(AppearanceText), Top),
	p("sidebar_medium", Some(AppearanceText), Top),
	p("sidebar_extra_compact", Some(AppearanceText), Top),
	p("windows_file_explorer_theme", Some(AppearanceWindow), Top),
	p("explorer_metrics", Some(AppearanceWindow), Child),
	p("compact_menus", Some(AppearanceWindow), Child),
	p("commandbar_over_list", Some(AppearanceWindow), Child),
	p("animations", Some(AppearanceWindow), Top),
	p("selection_fade_ms", Some(AppearanceWindow), Top),
	p("folder_animations", Some(AppearanceWindow), Child),
	p("folder_animations_on_tabs", Some(AppearanceWindow), Child),
	p("show_scrollbar", Some(AppearanceWindow), Top),
	p("scrollbar_always", Some(AppearanceWindow), Child),
	p("show_statusbar", Some(AppearanceWindow), Top),
	p("statusbar_media_duration", Some(AppearanceWindow), Child),
	p("show_perf_info", Some(AppearanceWindow), Child),
	p("hide_app_name_in_title", Some(AppearanceWindow), Top),
	p("sidebar_windows_icons", Some(AppearanceWindow), Top),
	p("toolbar_windows_icons", Some(AppearanceWindow), Top),
	p("menu_windows_icons", Some(AppearanceWindow), Top),
	p("show_toolbar", Some(AppearanceBars), Top),
	p("command_bar_height", Some(AppearanceBars), Child),
	p("commandbar_on_home", Some(AppearanceBars), Child),
	p("commandbar_on_home_explorer_look", Some(AppearanceBars), Child),
	p("toolbar_icon_size", Some(AppearanceBars), Child),
	p("toolbar_hidden", Some(AppearanceBars), Top),
	p("toolbar_extra", Some(AppearanceBars), Top),
	p("toolbar_order", Some(AppearanceBars), Top),
	p("toolbar_right_order", Some(AppearanceBars), Top),
	p("toolbar_look", Some(AppearanceBars), Top),
	p("toolbar_commands", Some(AppearanceBars), Child),
	p("address_commands", Some(AppearanceBars), Top),
	p("address_real_names", Some(AppearanceBars), Top),
	p("drive_menu_on_path_click", Some(AppearanceBars), Top),
	p("bookmarks_bar", Some(AppearanceBars), Top),
	p("bookmarks_live_drag", Some(AppearanceBars), Child),
	p("bookmarks_bar_tab_height", Some(AppearanceBars), State),
	p("sidebar_rail", Some(AppearanceSidebar), Top),
	p("sidebar_user_folders", Some(AppearanceSidebar), Top),
	p("sidebar_recent", Some(AppearanceSidebar), Top),
	p("history_excluded", Some(AppearanceSidebar), Top),
	p("sidebar_groups_on", Some(AppearanceSidebar), Top),
	p("sidebar_groups", Some(AppearanceSidebar), State),
	p("projects_on", Some(AppearanceSidebar), Top),
	p("projects", Some(AppearanceSidebar), State),
	p("project_open", Some(AppearanceSidebar), State),
	p("projects_outside_pinned", Some(AppearanceSidebar), State),
	p("projects_outside_groups", Some(AppearanceSidebar), State),
	p("sidebar_hidden", Some(AppearanceSidebar), Top),
	p("sidebar_drive_bars", Some(AppearanceSidebar), Child),
	p("sidebar_drive_space", Some(AppearanceSidebar), Child),
	p("sidebar_drive_free", Some(AppearanceSidebar), Child),
	p("sidebar_eject_button", Some(AppearanceSidebar), Child),
	p("hidden_drives", Some(AppearanceSidebar), Child),
	p("hidden_places", Some(AppearanceSidebar), Child),
	p("drive_places", Some(AppearanceSidebar), State),
	p("drive_place_icons", Some(AppearanceSidebar), State),
	p("show_libraries", Some(AppearanceSidebar), Top),
	p("sidebar_network_drives_apart", Some(AppearanceSidebar), Child),
	p("sidebar_recycle_place", Some(AppearanceSidebar), Child),
	p("sidebar_bin_in_list", Some(AppearanceSidebar), State),
	p("sidebar_tree", Some(AppearanceSidebar), Top),
	p("sidebar_tree_follow", Some(AppearanceSidebar), Child),
	p("sidebar_open", Some(AppearanceSidebar), State),
	p("sidebar_width", Some(AppearanceSidebar), State),
	p("explorer_sidebar_width", Some(AppearanceSidebar), State),
	p("pinned", Some(AppearanceSidebar), State),
	p("pinned_names", Some(AppearanceSidebar), State),
	p("recycle_pin_position", Some(AppearanceSidebar), State),
	p("sidebar_folded", Some(AppearanceSidebar), State),
	p("home_hidden", Some(AppearanceHome), Top),
	p("home_split_drives", Some(AppearanceHome), Child),
	p("home_as_this_pc", Some(AppearanceHome), Top),
	p("home_drives_list", Some(AppearanceHome), Child),
	p("recent_arrivals", Some(AppearanceHome), Child),
	p("recent_hidden", Some(AppearanceHome), State),
	p("recent_removed", Some(AppearanceHome), State),
	p("recent_cleared_ms", Some(AppearanceHome), State),
	p("seasonal_decor", Some(AppearanceDecorations), Top),
	p("seasonal_decor_no_dock", Some(AppearanceDecorations), Child),
	p("seasonal_desktop_snow", Some(AppearanceDecorations), Top),
	p("seasonal_snow_amount", Some(AppearanceDecorations), Child),
	p("seasonal_snow_density", Some(AppearanceDecorations), Child),
	p("seasonal_snow_size", Some(AppearanceDecorations), Child),
	p("seasonal_snow_speed", Some(AppearanceDecorations), Child),
	p("seasonal_snow_sway", Some(AppearanceDecorations), Child),
	p("seasonal_snow_smooth", Some(AppearanceDecorations), Child),
	p("dock_enabled", Some(Dock), Hero),
	p("dock_size", Some(Dock), Top),
	p("dock_merge_left", Some(Dock), Top),
	p("dock_side_same", Some(Dock), Child),
	p("dock_side_size", Some(Dock), Child),
	p("dock_other_same", Some(Dock), Child),
	p("dock_other_size", Some(Dock), Child),
	p("dock_side_tall", Some(Dock), Top),
	p("dock_position", Some(Dock), Top),
	p("dock_edge_gap", Some(Dock), Top),
	p("dock_all_monitors", Some(Dock), Top),
	p("dock_apps_where", Some(Dock), Child),
	p("dock_pins_main_only", Some(Dock), Child),
	p("dock_places_main_only", Some(Dock), Top),
	p("dock_open_on_clicked_monitor", Some(Dock), Top),
	p("dock_autohide_search", Some(Dock), Child),
	p("dock_thin_when_idle", Some(DockLook), Child),
	p("dock_animation_speed", Some(DockLook), Top),
	p("dock_start_logo_round", Some(DockStart), Top),
	p("dock_leave_digits", Some(DockStart), Top),
	p("dock_start_main_only", Some(Dock), Child),
	p("dock_autohide", Some(Dock), Top),
	p("dock_autohide_windows", Some(Dock), Child),
	p("dock_autohide_delay", Some(Dock), Child),
	p("dock_autohide_slide", Some(Dock), Child),
	p("dock_reveal_delay", Some(Dock), Child),
	p("dock_reserve", Some(Dock), Top),
	p("dock_fullscreen_ignored_apps", Some(Dock), Top),
	p("shell_hide_taskbar", Some(Dock), Top),
	p("shell_taskbar_fully_hidden", Some(Dock), Child),
	p("dock_minimize_flight", Some(Dock), Child),
	p("dock_gap_menu", Some(Dock), Top),
	p("dock_backdrop_always", Some(DockLook), Top),
	p("dock_unified", Some(DockLook), Top),
	p("dock_maximized_backdrop", Some(DockLook), Top),
	p("dock_bar_app_theme", Some(DockLook), Child),
	p("dock_window_titles", Some(DockLook), Child),
	p("dock_window_title_size", Some(DockLook), Child),
	p("dock_backdrop_hide_maximized", Some(DockLook), Child),
	p("dock_magnify", Some(DockLook), Top),
	p("dock_thin_when_maximized", Some(DockLook), Top),
	p("dock_keep_thin_on_hover", Some(DockLook), Child),
	p("dock_compact_when_thin", Some(DockLook), Child),
	p("dock_middle_low", Some(DockLook), Top),
	p("dock_corner_radius", Some(DockLook), Top),
	p("dock_icon_gap", Some(DockLook), Top),
	p("dock_labels", Some(DockLook), Top),
	p("dock_text_color", Some(DockLook), Top),
	p("dock_lively", Some(DockLook), Top),
	p("dock_start_grow", Some(DockLook), Top),
	p("dock_lock_icons", Some(DockLook), Top),
	p("dock_apps_left", Some(DockStart), Top),
	p("dock_left_centre", Some(DockStart), Top),
	p("dock_left_centre_space", Some(DockStart), Child),
	p("dock_own_start", Some(DockStart), Top),
	p("dock_start_icon", Some(DockStart), Child),
	p("dock_start_app_overview", Some(DockStart), Child),
	p("dock_start_recommended", Some(DockStart), Child),
	p("dock_start_size", Some(DockStart), Child),
	p("dock_power_skip_confirmation", Some(DockStart), Child),
	p("shell_win_key", Some(DockStart), Top),
	p("dock_win_search", Some(DockStart), Child),
	p("dock_search", Some(DockStart), Top),
	p("dock_search_hypersearch", Some(DockStart), Child),
	p("dock_weather_city", Some(DockStart), Top),
	p("dock_weather_location", Some(DockStart), Child),
	p("dock_weather_fahrenheit", Some(DockStart), Child),
	p("dock_hyperisland", Some(DockApps), Top),
	p("dock_hyperisland_lock_keys", Some(DockApps), Child),
	p("dock_hover_previews", Some(DockApps), Top),
	p("dock_preview_size", Some(DockApps), Child),
	p("dock_preview_near", Some(DockApps), Child),
	p("dock_preview_middle_close", Some(DockApps), Child),
	p("dock_middle_click_end_task", Some(DockApps), Top),
	p("dock_app_menu", Some(DockApps), Top),
	p("dock_app_menu_hidden", Some(DockApps), Child),
	p("dock_middle_click_close", Some(DockApps), Top),
	p("dock_hyperisland_hide_music_fullscreen", Some(DockApps), Child),
	p("dock_scroll_volume_step", Some(DockApps), Top),
	p("dock_ignore_attention", Some(DockApps), Top),
	p("dock_all_desktops", Some(DockApps), Top),
	p("dock_cc_windows_button", Some(DockTray), Top),
	p("dock_calendar_weeks", Some(DockTray), Child),
	p("dock_scroll_volume", Some(DockApps), Top),
	p("dock_scroll_volume_overall", Some(DockApps), Top),
	p("dock_attention_bounce", Some(DockApps), Top),
	p("dock_app_badges", Some(DockApps), Top),
	p("dock_pins_left", Some(DockApps), Top),
	p("dock_running_divider", Some(DockApps), Top),
	p("dock_recent_apps", Some(DockApps), Top),
	p("dock_hide_recycle_bin", Some(DockApps), Top),
	p("dock_hide_downloads", Some(DockApps), Top),
	p("dock_hide_places", Some(DockApps), State),
	p("dock_show_task_manager", Some(DockApps), Top),
	p("dock_task_manager_program", Some(DockApps), Top),
	p("dock_ignored_apps", Some(DockApps), Top),
	p("shell_tray_host", Some(DockTray), Top),
	p("dock_tray_all_icons", Some(DockTray), Child),
	p("dock_tray_compact", Some(DockTray), Child),
	p("dock_tray_two_rows", Some(DockTray), Child),
	p("dock_status_order", Some(DockTray), Top),
	p("dock_status_hidden", Some(DockTray), Top),
	p("dock_show_desktop", Some(DockTray), Top),
	p("dock_own_control_centre", Some(DockTray), Top),
	p("dock_cc_hidden", Some(DockTray), Child),
	p("dock_monitor_brightness", Some(DockTray), Child),
	p("dock_volume_preview_sound", Some(DockTray), Child),
	p("dock_volume_mixer", Some(DockTray), Child),
	p("dock_volume_right_click_menu", Some(DockTray), Top),
	p("shell_volume_keys", Some(DockTray), Top),
	p("dock_own_calendar", Some(DockTray), Top),
	p("dock_calendar_url", Some(DockTray), Child),
	p("dock_clock_seconds", Some(DockTray), Top),
	p("dock_clock_hide_date", Some(DockTray), Top),
	p("dock_own_notifications", Some(DockTray), Top),
	p("dock_battery_level", Some(DockTray), Top),
	p("dock_battery_block", Some(DockTray), Child),
	p("dock_network_speed", Some(DockTray), Top),
	p("dock_language_hint", Some(DockTray), Top),
	p("shell_own_switcher", Some(DockAltTab), Hero),
	p("dock_switcher_hover_selects", Some(DockAltTab), Top),
	p("dock_switcher_glass", Some(DockAltTab), Top),
	p("dock_switcher_leave_grave", Some(DockAltTab), Top),
	p("shell_desktop_cover", Some(DockDesktop), Hero),
	p("desktop_show_icons", Some(DockDesktop), Top),
	p("desktop_corner_radius", Some(DockDesktop), Top),
	p("desktop_live_wallpaper", Some(DockDesktop), Top),
	p("desktop_hide_arrows", Some(DockDesktop), Top),
	p("desktop_copy_windows", Some(DockDesktop), Top),
	p("desktop_icon_this_pc", Some(DockDesktop), Top),
	p("desktop_icon_user_files", Some(DockDesktop), Top),
	p("desktop_icon_network", Some(DockDesktop), Top),
	p("desktop_icon_recycle_bin", Some(DockDesktop), Top),
	p("desktop_icon_control_panel", Some(DockDesktop), Top),
	p("show_extensions", Some(FilesView), Top),
	p("hide_shortcut_extensions", Some(FilesView), Child),
	p("hide_shortcut_arrows", Some(FilesView), Top),
	p("show_overlays", Some(FilesView), Top),
	p("show_checkboxes", Some(FilesView), Top),
	p("parent_row", Some(FilesView), Top),
	p("show_hidden", Some(FilesView), Top),
	p("show_system_files", Some(FilesView), Child),
	p("show_dot_files", Some(FilesView), Child),
	p("hide_names", Some(FilesView), Top),
	p("hide_name_list", Some(FilesView), Child),
	p("show_thumbnails", Some(FilesView), Top),
	p("list_thumbnails", Some(FilesView), Child),
	p("video_badge", Some(FilesView), Child),
	p("video_badge_corner", Some(FilesView), Child),
	p("tile_flip", Some(FilesView), Child),
	p("thumb_app_badge", Some(FilesView), Child),
	p("thumb_sharp_pixels", Some(FilesView), Child),
	p("sound_waves", Some(FilesView), Child),
	p("sound_hover_play", Some(FilesView), Child),
	p("windows_placeholder_icons", Some(FilesView), Child),
	p("windows_preview_icons", Some(FilesView), Child),
	p("own_thumbnails", Some(FilesView), State),
	p("compact_items", Some(FilesView), Top),
	p("alternating_rows", Some(FilesView), Top),
	p("grid_lines", Some(FilesView), Top),
	p("size_column_unit", Some(FilesView), Top),
	p("selection_accent", Some(FilesView), Top),
	p("scroll_past_end", Some(FilesView), Top),
	p("hide_folder_thumbnails", Some(FilesView), Child),
	p("tile_name_lines", Some(FilesView), Top),
	p("tile_size_line", Some(FilesView), Top),
	p("grid_fill_width", Some(FilesView), Top),
	p("heatmap", Some(FilesView), Top),
	p("heatmap_style", Some(FilesView), Child),
	p("sync_layout", Some(FilesLayout), Top),
	p("default_view", Some(FilesLayout), Top),
	p("column_view_start_at_folder", Some(FilesLayout), Top),
	p("column_view_keep_open", Some(FilesLayout), Top),
	p("folders_follow_sort", Some(FilesLayout), Top),
	p("remember_folded_groups", Some(FilesLayout), Top),
	p("name_column_fills", Some(FilesLayout), Top),
	p("default_row_size", Some(FilesLayout), Top),
	p("default_grid_size", Some(FilesLayout), Top),
	p("default_sort", Some(FilesLayout), Top),
	p("default_sort_desc", Some(FilesLayout), Top),
	p("folders_first", Some(FilesLayout), Top),
	p("folders_first_by_name_only", Some(FilesLayout), Top),
	p("default_group", Some(FilesLayout), Top),
	p("files_first", Some(FilesLayout), State),
	p("default_sort_then", Some(FilesLayout), State),
	p("list_columns_first", Some(FilesLayout), State),
	p("list_item_width", Some(FilesLayout), State),
	p("columns", Some(FilesLayout), Child),
	p("single_click", Some(FilesBehaviour), Top),
	p("double_click_up", Some(FilesBehaviour), Top),
	p("middle_click_up", Some(FilesBehaviour), Top),
	p("ctrl_double_new_tab", Some(FilesBehaviour), Top),
	p("this_pc_opens_home", Some(FilesBehaviour), Top),
	p("item_hover_details", Some(FilesBehaviour), Top),
	p("type_to_filter", Some(FilesBehaviour), Top),
	p("type_to_search", Some(FilesBehaviour), Top),
	p("filter_arrow_navigation", Some(FilesBehaviour), Top),
	p("select_on_hover", Some(FilesBehaviour), Top),
	p("row_selection_box", Some(FilesBehaviour), Top),
	p("details_box_in_columns", Some(FilesBehaviour), Top),
	p("details_name_only", Some(FilesBehaviour), Top),
	p("select_previous_on_up", Some(FilesBehaviour), Top),
	p("delete_to_bin", Some(FilesDelete), Top),
	p("fast_recycle", Some(FilesDelete), Child),
	p("confirm_delete", Some(FilesDelete), Top),
	p("warn_extension_change", Some(FilesDelete), Top),
	p("fix_name_characters", Some(FilesDelete), Top),
	p("rename_several_in_place", Some(FilesDelete), Top),
	p("rename_several_select_all", Some(FilesDelete), Top),
	p("same_name_number", Some(FilesDelete), Top),
	p("rename_new_item", Some(FilesDelete), Top),
	p("rename_arrows", Some(FilesDelete), Top),
	p("plain_drag", Some(FilesCopy), Top),
	p("spring_folders", Some(FilesCopy), Top),
	p("paste_image_format", Some(FilesCopy), Top),
	p("short_shortcut_names", Some(FilesCopy), Top),
	p("fast_file_ops", Some(FilesCopy), Top),
	p("copy_disk_kinds", Some(FilesCopy), Child),
	p("wsl_drop_zone", Some(FilesCopy), Child),
	p("copy_verify", Some(FilesCopy), Child),
	p("conflict_primary", Some(FilesCopy), Top),
	p("conflict_in_dialog", Some(FilesCopy), Top),
	p("copy_speed_limit", Some(FilesCopy), Child),
	p("copy_queue_one", Some(FilesCopy), Top),
	p("transfer_progress", Some(FilesCopy), Top),
	p("status_clear_hours", Some(FilesCopy), Top),
	p("notify_long_ops", Some(FilesCopy), Top),
	p("sound_long_ops", Some(FilesCopy), Top),
	p("browse_archives", Some(FilesArchives), Top),
	p("archives_open_in", Some(FilesArchives), Child),
	p("archive_remember_passwords", Some(FilesArchives), Top),
	p("quick_compress", Some(FilesArchives), Top),
	p("quick_extract", Some(FilesArchives), Top),
	p("open_after_extract", Some(FilesArchives), Top),
	p("extract_taken", Some(FilesArchives), Top),
	p("extract_on_open", Some(FilesArchives), Top),
	p("recycle_after_extract", Some(FilesArchives), Top),
	p("archive_choices", Some(FilesArchives), State),
	p("convert_defaults", Some(FilesArchives), State),
	p("calculate_folder_sizes", Some(FilesSizes), Top),
	p("folder_sizes_on_network", Some(FilesSizes), Child),
	p("folder_size_on_disk", Some(FilesSizes), Child),
	p("folder_size_on_hover", Some(FilesSizes), Top),
	p("preview_folder_size_on_request", Some(FilesSizes), Top),
	p("folder_sizes_everything", Some(FilesSizes), Top),
	p("duplicates_min_mb", Some(FilesSizes), Top),
	p("folder_sizes_button", Some(FilesSizes), Top),
	p("disk_list_width", None, Bookkeeping),
	p("folder_aliases", Some(FilesAliases), Top),
	p("open_rules", Some(FilesTypes), Top),
	p("open_packaged_alone", Some(FilesTypes), Top),
	p("launch_in_new_window", Some(TabsOpening), Top),
	p("reuse_window_on_launch", Some(TabsOpening), Top),
	p("reuse_existing_tab", Some(TabsOpening), Top),
	p("open_folders_in_new_tab", Some(TabsOpening), Top),
	p("sidebar_in_new_tab", Some(TabsOpening), Top),
	p("bookmarks_in_new_tab", Some(TabsOpening), Top),
	p("pages_in_new_tab", Some(TabsOpening), Top),
	p("sessions_in_this_window", Some(TabsOpening), Top),
	p("startup", Some(TabsOpening), Top),
	p("startup_pages", Some(TabsOpening), Child),
	p("restore_session", Some(TabsOpening), State),
	p("session_tabs", Some(TabsOpening), State),
	p("session_active", Some(TabsOpening), State),
	p("session_panes", Some(TabsOpening), State),
	p("session_tab_marks", Some(TabsOpening), State),
	p("session_tab_used", Some(TabsOpening), State),
	p("saved_sessions", Some(TabsOpening), State),
	p("new_tab_opens", Some(Tabs), Top),
	p("reuse_new_tab", Some(Tabs), Top),
	p("new_tab_folder", Some(Tabs), Child),
	p("new_tab_address", Some(Tabs), Top),
	p("new_tabs_beside", Some(Tabs), Top),
	p("focus_new_tab", Some(Tabs), Top),
	p("last_tab_close", Some(Tabs), Top),
	p("double_click_closes_tab", Some(Tabs), Top),
	p("close_unused_tabs_hours", Some(Tabs), Top),
	p("tab_close_buttons", Some(Tabs), Top),
	p("tab_title_centered", Some(Tabs), Top),
	p("tabs_fit_names", Some(Tabs), Top),
	p("inactive_tab_style", Some(Tabs), Top),
	p("tab_shows_path", Some(Tabs), Top),
	p("tab_terminal_button", Some(Tabs), Top),
	p("tabs_reach_top", Some(Tabs), Top),
	p("vertical_tabs", Some(Tabs), Top),
	p("vertical_tabs_collapsed", Some(Tabs), Child),
	p("vertical_tabs_width", Some(Tabs), State),
	p("ctrl_number_tabs", Some(Tabs), Top),
	p("ctrl_9_last_tab", Some(Tabs), Child),
	p("dual_pane_new_tabs", Some(DualPane), Top),
	p("reveal_single_pane", Some(DualPane), Child),
	p("dual_pane_vertical", Some(DualPane), Top),
	p("dual_pane_close", Some(DualPane), Top),
	p("dual_pane_paths", Some(DualPane), Top),
	p("pane_nav_buttons", Some(DualPane), Top),
	p("dual_pane_tab_titles", Some(DualPane), Top),
	p("dual_pane_tab_card", Some(DualPane), Top),
	p("dual_pane_split", Some(DualPane), State),
	p("menu", Some(ContextMenu), Top),
	p("menu_show_all", Some(ContextMenu), Top),
	p("show_flatten", Some(ContextMenu), Top),
	p("menu_side_buttons", Some(ContextMenu), Top),
	p("preview_open", Some(PreviewPane), Top),
	p("preview_position", Some(PreviewPane), Child),
	p("preview_details", Some(PreviewPane), Child),
	p("preview_folder_contents", Some(PreviewPane), Child),
	p("preview_autoplay_video", Some(PreviewPane), Child),
	p("preview_narrow_mode", Some(PreviewPane), Child),
	p("preview_compare", Some(PreviewPane), Child),
	p("preview_pdf_own", Some(PreviewPane), Top),
	p("preview_width", Some(PreviewPane), State),
	p("preview_height", Some(PreviewPane), State),
	p("preview_picture_height", Some(PreviewPane), State),
	p("directlook_enabled", Some(DirectLook), Hero),
	p("space_quicklook", Some(DirectLook), Top),
	p("space_seer", Some(DirectLook), Top),
	p("quicklook_path", Some(DirectLook), Child),
	p("look_pictures_open", Some(DirectLook), Top),
	p("quick_search", Some(HyperSearch), Hero),
	p("quick_search_win_key", Some(HyperSearch), Child),
	p("quick_search_keys", Some(HyperSearch), Top),
	p("quick_search_file_limit", Some(HyperSearch), Top),
	p("web_search", Some(HyperSearch), Top),
	p("quick_search_bookmarks", Some(HyperSearch), Top),
	p("quick_search_recent", Some(HyperSearch), Top),
	p("quick_search_bar", Some(HyperSearch), Top),
	p("quick_search_bar_moved", Some(HyperSearch), Child),
	p("quick_search_allow_fullscreen", Some(HyperSearch), Top),
	p("name_index", Some(SearchFiles), Top),
	p("index_hard_drives", Some(SearchFiles), Child),
	p("index_drives", Some(SearchFiles), Child),
	p("index_clouds", Some(SearchFiles), Child),
	p("index_excluded", Some(SearchFiles), Child),
	p("index_let_in", Some(SearchFiles), Child),
	p("search_index", Some(SearchFiles), Top),
	p("search_as_you_type", Some(SearchFiles), Top),
	p("search_max_results", Some(SearchFiles), State),
	p("search_history", Some(SearchFiles), State),
	p("keybindings", Some(Shortcuts), Top),
	p("palette_folder_history", Some(Shortcuts), Top),
	p("tab_focus_cycle", Some(Shortcuts), Top),
	p("backspace_to_parent", Some(Shortcuts), Top),
	p("tc_keys", Some(Shortcuts), Top),
	p("tc_confirm_ops", Some(Shortcuts), Child),
	p("tc_arrows_unmark", Some(Shortcuts), Child),
	p("shell_clip_panel", Some(ShortcutsGlobal), Top),
	p("dock_leave_win_shift_s", Some(ShortcutsGlobal), Top),
	p("dock_leave_win_v", Some(ShortcutsGlobal), Top),
	p("emoji_panel", Some(ShortcutsGlobal), Top),
	p("emoji_panel_stay_open", Some(ShortcutsGlobal), Child),
	p("usb_stop_hotkey", Some(ShortcutsGlobal), Top),
	p("usb_stop_hotkey_keys", Some(ShortcutsGlobal), Child),
	p("snip_autosave", Some(ShortcutsGlobal), Top),
	p("snip_sound", Some(ShortcutsGlobal), Top),
	p("smooth_scroll", Some(Mouse), Top),
	p("swipe_history", Some(Mouse), Top),
	p("ctrl_wheel_layouts", Some(Mouse), Top),
	p("ctrl_wheel_scrolls", Some(Mouse), Top),
	p("pinch_zoom", Some(Mouse), Top),
	p("cursor_blur", Some(HyperMouse), Top),
	p("cursor_blur_opacity", Some(HyperMouse), Child),
	p("cursor_blur_length", Some(HyperMouse), Child),
	p("cursor_blur_speed", Some(HyperMouse), Child),
	p("cursor_blur_hide", Some(HyperMouse), Child),
	p("cursor_shake", Some(HyperMouse), Top),
	p("addons_auto_update", Some(AddonStore), Top),
	p("addons_in_start", Some(AddonStore), Top),
	p("hd_downloads", Some(AddonHyperDownload), Top),
	p("hd_own_window", Some(AddonHyperDownload), Top),
	p("hd_downloads_in_tab", Some(AddonHyperDownload), Top),
	p("hd_torrent_notices", Some(AddonHyperDownload), Top),
	p("hd_pinned_top", Some(AddonHyperDownload), Top),
	p("dock_hypertask", Some(AddonHyperTask), Top),
	p("hypertask_key", Some(AddonHyperTask), Top),
	p("hypersnip_snip", Some(AddonHypersnip), Top),
	p("hyperdrive_enabled", Some(AddonHyperdrive), Top),
	p("hyperdrive_letters", Some(AddonHyperdrive), State),
	p("ferry_enabled", Some(Ferry), Hero),
	p("ferry_visibility", Some(Ferry), Child),
	p("ferry_name", Some(Ferry), Child),
	p("ferry_inbox", Some(Ferry), Child),
	p("ferry_auto_accept_trusted", Some(Ferry), Child),
	p("language", Some(Language), Top),
	p("layout_direction", Some(Language), Top),
	p("date_format", Some(Language), Top),
	p("decimal_sizes", Some(Language), Top),
	p("binary_prefixes", Some(Language), Top),
	p("auto_update", Some(Updates), Top),
	p("beta_updates", Some(Updates), Top),
	p("show_whats_new", Some(Updates), Top),
	p("dismissed_update", Some(Updates), Top),
	p("renderer", Some(Performance), Top),
	p("thumb_cache_mb", Some(Performance), Top),
	p("thumb_disk_cache", Some(Performance), Top),
	p("thumb_disk_mb", Some(Performance), Child),
	p("terminal_path", Some(Tools), Top),
	p("terminal_profile", Some(Tools), Child),
	p("terminal_arguments", Some(Tools), Child),
	p("text_editor_path", Some(Tools), Top),
	p("ide_path", Some(Tools), Top),
	p("ide_button", Some(Tools), Child),
	p("git_integration", Some(Tools), Top),
	p("git_path", Some(Tools), Child),
	p("docx_template", Some(Tools), Top),
	p("state_api", Some(Tools), Top),
	p("quick_setup_closed", Some(Help), Top),
	p("tips_off", Some(Help), Top),
	p("strip_answered_ms", None, Bookkeeping),
	p("discord_shown_ms", None, Bookkeeping),
	p("discord_answered_ms", None, Bookkeeping),
	p("discord_next_ms", None, Bookkeeping),
	p("review_shown_ms", None, Bookkeeping),
	p("review_answered_ms", None, Bookkeeping),
	p("review_next_ms", None, Bookkeeping),
	p("first_start_ms", None, Bookkeeping),
	p("star_asked", None, Bookkeeping),
	p("starts", None, Bookkeeping),
	p("adaptive_offered", None, Bookkeeping),
	p("background_offered", None, Bookkeeping),
	p("background_notice_due", None, Bookkeeping),
	p("flight_offered", None, Bookkeeping),
	p("live_wallpaper_offered", None, Bookkeeping),
	p("live_wallpaper_notice_due", None, Bookkeeping),
	p("quick_setup_clicked", None, Bookkeeping),
	p("tip_answered_ms", None, Bookkeeping),
	p("tips_done", None, Bookkeeping),
	p("tips_waiting", None, Bookkeeping),
	p("seasonal_notice", None, Bookkeeping),
	p("seasonal_strip_seen", None, Bookkeeping),
	p("seasonal_reset_done", None, Bookkeeping),
	p("sidebar_devices_split", None, Bookkeeping),
	p("whats_new_seen", None, Bookkeeping),
	p("dock_one_switch", None, Bookkeeping),
	p("parts_unnamed_in_old_file", None, Bookkeeping),
	p("window", None, Bookkeeping),
	p("window_display", None, Bookkeeping),
	p("props_size", None, Bookkeeping),
	p("settings_recent", None, Bookkeeping),
	p("settings_page", None, Bookkeeping),
	]
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Needs {
	Nothing,
	DockOn,
	AutoHide,
	HyperIsland,
	Glass,
	Taskbar,
	OwnStart,
	WinKey,
	Switcher,
	TrayHost,
	StartBeside,
	AsShell,
	AsShellNoHistory,
	SeparateIslands,
}

fn as_shell() -> bool {

	#[cfg(windows)]
	{
		crate::dock_page::shell_holds_dock_on()
	}
	#[cfg(not(windows))]
	{
		false
	}

}

impl Needs {
	pub(crate) fn met(self, s: &Settings) -> bool {
		match self {
			Needs::Nothing => true,
			Needs::DockOn => s.dock_enabled,
			Needs::AutoHide => s.dock_enabled && s.dock_autohide,
			Needs::HyperIsland => s.dock_enabled && s.dock_hyperisland,
			Needs::Glass => s.dock_enabled && !s.dock_opaque && !s.dock_performance,
			Needs::Taskbar => s.dock_enabled && s.shell_hide_taskbar,
			Needs::OwnStart => s.dock_enabled && s.dock_own_start,
			Needs::WinKey => s.dock_enabled && s.dock_own_start && s.shell_win_key,
			Needs::Switcher => s.dock_enabled && s.shell_own_switcher,
			Needs::TrayHost => s.dock_enabled && s.shell_tray_host,
			Needs::StartBeside => s.dock_enabled && (s.dock_apps_left || s.dock_left_centre),
			Needs::AsShell => as_shell(),
			Needs::AsShellNoHistory => as_shell() && !s.shell_clip_panel,
			Needs::SeparateIslands => s.dock_enabled && !s.dock_unified && !s.dock_backdrop_always,
		}
	}

	pub(crate) fn fix(self) -> Option<fn(&mut Settings)> {
		match self {
			Needs::Taskbar => Some(|s| s.shell_hide_taskbar = true),
			Needs::OwnStart => Some(|s| s.dock_own_start = true),
			Needs::WinKey => Some(|s| {
				s.dock_own_start = true;
				s.shell_win_key = true;
			}),
			Needs::Switcher => Some(|s| s.shell_own_switcher = true),
			Needs::TrayHost => Some(|s| s.shell_tray_host = true),
			Needs::Nothing | Needs::DockOn | Needs::AutoHide | Needs::HyperIsland | Needs::Glass | Needs::StartBeside | Needs::AsShell | Needs::AsShellNoHistory | Needs::SeparateIslands => None,
		}
	}

	pub(crate) fn reason(self) -> &'static str {
		match self {
			Needs::Nothing => "",
			Needs::DockOn => t!("Dock kapalı: bu ayar yalnızca Dock çalışırken işe yarar. Açmak için sayfanın başındaki Dock anahtarını kullanın."),
			Needs::AutoHide => t!("Otomatik gizleme kapalı: bu ayar yalnızca \"Dock'u otomatik gizle\" açıkken işe yarar."),
			Needs::HyperIsland => t!("HyperIsland kapalı: bu ayar yalnızca HyperIsland açıkken işe yarar."),
			Needs::Glass => t!("Dock düz ya da performans kipindeyken cam yoktur: bu ayar yalnızca Dock'un adaları camken işe yarar."),
			Needs::Taskbar => t!("Windows görev çubuğu gizlenmiyor: bu ayar yalnızca “Dock çalışırken Windows görev çubuğunu gizle” açıkken işe yarar."),
			Needs::StartBeside => t!("Görev çubuğu düzeni “Başlat solda, uygulamalar ortada”: bu ayar yalnızca Başlat ile uygulamalar yan yana dururken işe yarar."),
			Needs::AsShell => t!("Yalnızca foldwick Windows kabuğuyken işe yarar."),
			Needs::AsShellNoHistory => t!("foldwick pano geçmişi açıkken Win+V onundur."),
			Needs::OwnStart => t!("Windows'un Başlat menüsü seçili: bu ayar yalnızca “foldwick Başlat menüsünü kullan” açıkken işe yarar."),
			Needs::WinKey => t!("Windows tuşu foldwick Başlat'ını açmıyor: bu ayar yalnızca “foldwick Başlat menüsünü kullan” ve “Windows tuşu foldwick Başlat'ını açsın” açıkken işe yarar."),
			Needs::Switcher => t!("Alt+Tab Windows'unkini açıyor: bu ayar yalnızca “Alt+Tab foldwick'in pencere değiştiricisini açsın” açıkken işe yarar."),
			Needs::TrayHost => t!("Programların tepsi simgeleri Dock'ta değil: bu ayar yalnızca “Programların tepsi simgeleri Dock'ta” açıkken işe yarar."),
			Needs::SeparateIslands => t!("Bu ayar yalnızca ayrı adalar düzeninde geçerlidir; Tek ada veya Her zaman tek çubuk seçiliyken kullanılamaz."),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowState {
	Live,
	Inert,
}

pub(crate) fn dimmed<E: Styled>(Body: E, state: RowState) -> E {
	if state == RowState::Inert { Body.opacity(0.55) } else { Body }
}

pub(crate) fn reason_line(P: &Palette, Needs: Needs) -> Div {
	note_line(P, Needs.reason(), false)
}

pub(crate) fn note_line(P: &Palette, Text: impl Into<SharedString>, Warning: bool) -> Div {
	div().pl(px(50.)).pr_4().pb_3().text_xs().text_color(if Warning { P.danger } else { P.text_secondary }).child(Text.into())
}

pub(crate) fn inert_switch(Id: &'static str, P: &Palette, On: bool) -> AnyElement {

	if P.liquid {
		return switch(Id, P, On, |_, _| {});
	}
	h_flex()
		.gap_3()
		.items_center()
		.child(div().text_sm().text_color(P.text_secondary).child(if On { t!("Açık") } else { t!("Kapalı") }))
		.child(
			h_flex()
				.w(px(40.))
				.h(px(20.))
				.px(px(3.))
				.items_center()
				.rounded_full()
				.border_1()
				.border_color(P.text_secondary)
				.when(On, |D| D.justify_end())
				.child(div().size(px(12.)).rounded_full().bg(P.text_secondary)),
		)
		.into_any_element()

}

pub(crate) fn inert_value(P: &Palette, Text: String) -> AnyElement {
	div().h(px(32.)).px_3().flex().items_center().rounded(crate::theme::RADIUS_SM).border_1().border_color(P.border).text_sm().child(Text).into_any_element()
}

pub(crate) struct Changes(toml::Table);

impl Changes {
	pub(crate) fn of(s: &Settings) -> Self {
		Changes(toml::Table::try_from(s).unwrap_or_default())
	}

	pub(crate) fn any(&self, Fields: &[&str]) -> bool {

		let Defaults = default_table();
		Fields.iter().any(|F| self.0.get(*F) != Defaults.get(*F))

	}
}

fn default_table() -> &'static toml::Table {

	static DEFAULTS: std::sync::OnceLock<toml::Table> = std::sync::OnceLock::new();
	DEFAULTS.get_or_init(|| toml::Table::try_from(Settings::default()).unwrap_or_default())

}

#[derive(Clone)]
pub(crate) struct RowMenu {
	pub id: &'static str,
	pub fields: Vec<&'static str>,
	pub path: Vec<&'static str>,
	pub default: Option<String>,
	pub reset: Option<std::rc::Rc<dyn Fn(&mut Settings)>>,
}

pub(crate) fn card_for(P: &Palette, Row: RowMenu, Changed: bool, Body: impl IntoElement) -> Div {

	let menu = Row.clone();
	crate::settings_view::shell(P)
		.relative()
		.group("set-row")
		.on_mouse_down(MouseButton::Right, move |Ev: &MouseDownEvent, window, Cx| {
			open_row_menu(&menu, Ev.position, window, Cx);
			Cx.stop_propagation();
		})
		.child(h_flex().relative().w_full().child(div().flex_1().min_w_0().child(Body)).child(menu_button(P, Row.clone())))
		.when(Changed, |D| D.child(modified_bar(P, &Row)))

}

fn modified_bar(P: &Palette, Row: &RowMenu) -> AnyElement {

	let Tip: SharedString = changed_tip(Row.default.as_deref()).into();
	let Bar = div()
		.id(ElementId::Name(format!("{}-changed", Row.id).into()))
		.absolute()
		.left_0()
		.top(px(10.))
		.bottom(px(10.))
		.w(px(8.))
		.child(div().h_full().w(px(3.)).rounded(px(2.)).bg(P.accent))
		.tooltip(move |_, Cx| fw_ui::tooltip::text(Tip.clone(), Cx));
	if crate::settings::animations() {
		Bar.with_animation(ElementId::Name(format!("{}-changed-fade", Row.id).into()), Animation::new(fw_ui::tokens::motion::QUICK), |El, T| El.opacity(T))
			.into_any_element()
	} else {
		Bar.into_any_element()
	}

}

fn menu_button(P: &Palette, Row: RowMenu) -> AnyElement {

	let Pressed = P.pressed;
	div()
		.id(ElementId::Name(format!("{}-menu", Row.id).into()))
		.absolute()
		.right_0()
		.top_0()
		.bottom_0()
		.w(fw_ui::tokens::space::LG)
		.flex()
		.flex_col()
		.gap(px(2.))
		.items_center()
		.justify_center()
		.rounded(crate::theme::RADIUS_SM)
		.cursor_pointer()
		.invisible()
		.group_hover("set-row", |s| s.visible())
		.hover(move |s| s.bg(Pressed))
		.tooltip(|_, Cx| fw_ui::tooltip::text(t!("Diğer seçenekler"), Cx))
		.children((0..3).map(|_| div().size(px(3.)).rounded_full().bg(P.text_secondary)))
		.on_click(move |Ev: &ClickEvent, window, Cx| {
			open_row_menu(&Row, Ev.position(), window, Cx);
			Cx.stop_propagation();
		})
		.into_any_element()

}

pub(crate) fn open_row_menu(Row: &RowMenu, Pos: Point<Pixels>, window: &mut Window, Cx: &mut App) {

	use crate::fluent_menu::{Item, Menu, MenuIcon};
	let s = Cx.global::<Settings>().clone();
	let CanReset = Row.reset.as_ref().is_some_and(|Reset| {
		let mut After = s.clone();
		Reset(&mut After);
		Changes::of(&s).any(&Row.fields) && !Changes::of(&After).any(&Row.fields)
	});
	let Reset = Row.reset.clone();
	let mut Items = vec![
		Item::action(reset_label(Row.default.as_deref()), MenuIcon::Lucide(fw_ui::IconName::RotateCcw), move |window, Cx| {
			let was = crate::settings_risky::win_key_on(Cx);
			if let Some(Reset) = Reset.clone() {
				crate::settings::update(Cx, |s| Reset(s));
			}
			crate::settings_risky::ask_if_win_key_turned_on(was, window, Cx);
			window.refresh();
		})
		.enabled(CanReset),
	];
	if let Some(Link) = Row.fields.first().and_then(|F| link_of(F)) {
		Items.push(Item::action(t!("Bağlantıyı kopyala"), MenuIcon::Lucide(fw_ui::IconName::Link), move |_, Cx| {
			Cx.write_to_clipboard(ClipboardItem::new_string(Link.clone()));
		}));
	}
	let Path = Row.path.clone();
	Items.push(Item::action(t!("Yolu kopyala"), MenuIcon::Lucide(fw_ui::IconName::Copy), move |_, Cx| {
		Cx.write_to_clipboard(ClipboardItem::new_string(path_words(&Path, false)));
	}));
	if crate::i18n::active().resolve() != crate::i18n::Lang::En {
		let Path = Row.path.clone();
		Items.push(Item::action(t!("Yolu İngilizce kopyala"), MenuIcon::None, move |_, Cx| {
			Cx.write_to_clipboard(ClipboardItem::new_string(path_words(&Path, true)));
		}));
	}
	crate::fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Pos, window, Cx);

}

pub(crate) fn reset_label(Default: Option<&str>) -> String {
	match Default {
		Some(Word) => format!("{} ({Word})", t!("Varsayılana döndür")),
		None => t!("Varsayılana döndür").to_string(),
	}
}

pub(crate) fn changed_tip(Default: Option<&str>) -> String {
	match Default {
		Some(Word) => format!("{} · {} {Word}", t!("Değiştirildi"), t!("varsayılan:")),
		None => t!("Değiştirildi").to_string(),
	}
}

pub(crate) fn path_words(Path: &[&'static str], English: bool) -> String {
	Path.iter()
		.map(|Part| if English { crate::i18n::english_of(Part).unwrap_or(*Part) } else { *Part })
		.collect::<Vec<_>>()
		.join(" › ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shown {
	Name,
	Switch,
	Flipped,
}

pub(crate) const LABELS: &[(&str, &str, Shown)] = &[
	("binary_prefixes", "Boyut biçimi", Shown::Name),
	("date_format", "Tarih biçimi", Shown::Name),
	("decimal_sizes", "Boyut biçimi", Shown::Name),
	("language", "Dil", Shown::Name),
	("quick_setup_closed", "Hızlı kurulum", Shown::Name),
	("tips_off", "Öneriler", Shown::Flipped),
	("hide_tray_icon", "Tepsi simgesini gizle", Shown::Switch),
	("run_in_background", "Pencere kapatılınca arka planda çalışmaya devam et", Shown::Switch),
	("notify_long_ops", "Uzun işlemler bitince bildirim göster", Shown::Switch),
	("sound_long_ops", "Uzun işlemler bitince ses çal", Shown::Switch),
	("status_clear_hours", "Biten işlemleri temizle", Shown::Name),
	("transfer_progress", "İlerleme nerede görünsün", Shown::Name),
	("seasonal_decor", "Yılbaşı süsleri", Shown::Switch),
	("seasonal_decor_no_dock", "Dock'ta süs olmasın", Shown::Switch),
	("seasonal_snow_amount", "Kar tanesi sayısı", Shown::Name),
	("seasonal_snow_size", "Kar tanesi boyutu", Shown::Name),
	("seasonal_snow_speed", "Düşme hızı", Shown::Name),
	("seasonal_snow_sway", "Yana salınım", Shown::Name),
	("background_image", "Arka plan resmi", Shown::Name),
	("background_opacity", "Resmin belirginliği", Shown::Name),
	("font", "Yazı tipi", Shown::Name),
	("hg_frost", "Bulanıklık", Shown::Name),
	("hg_tint", "Ton", Shown::Name),
	("hg_refraction", "Kenar kırılması", Shown::Name),
	("hg_saturation", "Renk doygunluğu", Shown::Name),
	("hg_surface", "Yüzey örtüsü", Shown::Name),
	("hg_flat_maximized", "Ekranı kaplayan pencerelerde kenar kırılmasını kapat", Shown::Switch),
	("hg_freeze_behind", "Odakta değilken camı dondur", Shown::Switch),
	("menu_material", "Menü arka planı", Shown::Name),
	("solid_cleartype", "ClearType yazı", Shown::Switch),
	("text_percent", "Yazı boyutu", Shown::Name),
	("theme", "Tema", Shown::Name),
	("accent_color", "Vurgu rengi", Shown::Name),
	("tint", "Arka plan rengi", Shown::Name),
	("animations", "Animasyonlar", Shown::Name),
	("folder_animations", "Klasör geçişleri", Shown::Name),
	("folder_animations_on_tabs", "Sekme değiştirirken de geçiş oynat", Shown::Switch),
	("compact_menus", "Kompakt menüler", Shown::Switch),
	("compact_window", "Kompakt pencere", Shown::Switch),
	("explorer_metrics", "Dosya Gezgini'nin boyutları ve aralıkları", Shown::Switch),
	("scrollbar_always", "Kaydırma çubuğu hep görünsün", Shown::Switch),
	("show_scrollbar", "Kaydırma çubuğunu göster", Shown::Switch),
	("show_statusbar", "Durum çubuğunu göster", Shown::Switch),
	("hide_app_name_in_title", "Pencere başlığında \" - foldwick\" gizle", Shown::Switch),
	("statusbar_media_duration", "Durum çubuğunda toplam medya süresi", Shown::Switch),
	("windows_file_explorer_theme", "Windows Dosya Gezgini gibi görünsün", Shown::Switch),
	("bookmarks_bar", "Yer imleri çubuğu", Shown::Switch),
	("bookmarks_live_drag", "Sürüklenen yer imine yer açılsın", Shown::Switch),
	("command_bar_height", "Araç çubuğunun yüksekliği", Shown::Name),
	("commandbar_on_home", "Araç çubuğu Ana Sayfa'da da kalsın", Shown::Switch),
	("commandbar_on_home_explorer_look", "Araç çubuğu Ana Sayfa'da da kalsın", Shown::Switch),
	("commandbar_over_list", "Komut çubuğu yalnızca listenin üstünde", Shown::Switch),
	("show_toolbar", "Araç çubuğunu göster (Ctrl+Shift+B)", Shown::Switch),
	("toolbar_accent_icons", "Simgeler vurgu renginde", Shown::Switch),
	("toolbar_icon_size", "Simge boyutu", Shown::Name),
	("toolbar_windows_icons", "Windows'un simgeleri: araç çubuğunda", Shown::Switch),
	("show_libraries", "Kütüphaneler", Shown::Switch),
	("sidebar_compact", "Kenar çubuğu satırları", Shown::Name),
	("sidebar_drive_bars", "Sürücülerin doluluk çubuğu", Shown::Switch),
	("sidebar_drive_free", "Boş alanı göster", Shown::Switch),
	("sidebar_drive_space", "Sürücü alanı sayıyla", Shown::Switch),
	("sidebar_eject_button", "Güvenle çıkar düğmesi", Shown::Switch),
	("sidebar_extra_compact", "Kenar çubuğu satırları", Shown::Name),
	("sidebar_icon_px", "Kenar çubuğunda simge boyutu", Shown::Name),
	("sidebar_groups_on", "Klasör grupları", Shown::Switch),
	("projects_on", "Projeler", Shown::Switch),
	("sidebar_medium", "Kenar çubuğu satırları", Shown::Name),
	("sidebar_network_drives_apart", "Ağ sürücüleri Ağ bölümünde", Shown::Switch),
	("sidebar_rail", "Dar kenar çubuğu (yalnızca simgeler)", Shown::Switch),
	("sidebar_recycle_place", "Geri Dönüşüm Kutusu'nun yeri", Shown::Name),
	("sidebar_text_percent", "Kenar çubuğunda yazı boyutu", Shown::Name),
	("sidebar_tree", "Klasör ağacı", Shown::Switch),
	("sidebar_tree_follow", "Açık klasörü izle", Shown::Switch),
	("sidebar_user_folders", "Kullanıcı klasörleri", Shown::Switch),
	("sidebar_recent", "Son klasörler", Shown::Name),
	("sidebar_windows_icons", "Windows'un simgeleri: kenar çubuğunda ve sekmelerde", Shown::Switch),
	("recent_arrivals", "Son kullanılanlarda indirilen ve kopyalanan dosyalar", Shown::Switch),
	("ctrl_9_last_tab", "Ctrl+9 son sekmeye geçsin", Shown::Switch),
	("ctrl_number_tabs", "Ctrl+1–9 ile sekmeler arasında geç", Shown::Switch),
	("focus_new_tab", "Yeni sekmede açılan klasöre her zaman geç", Shown::Switch),
	("new_tabs_beside", "Yeni sekmeler geçerli sekmenin yanında açılsın", Shown::Switch),
	("last_tab_close", "Son sekme kapatılınca", Shown::Name),
	("close_unused_tabs_hours", "Kullanılmayan sekmeleri kapat", Shown::Name),
	("launch_in_new_window", "Başka programlardan açılan klasörler şurada açılsın", Shown::Name),
	("reuse_window_on_launch", "foldwick'i yeniden başlatmak açık pencereyi öne getirsin", Shown::Switch),
	("new_tab_address", "Yeni sekmede adres çubuğuna yaz", Shown::Switch),
	("new_tab_folder", "Yeni sekmenin klasörü", Shown::Name),
	("new_tab_opens", "Yeni sekme şunu açar", Shown::Name),
	("startup", "foldwick açılınca", Shown::Name),
	("startup_pages", "Belirli sayfalar", Shown::Name),
	("pages_in_new_tab", "Ayarlar ve Geri Dönüşüm Kutusu yeni sekmede açılsın", Shown::Switch),
	("reuse_existing_tab", "Klasör zaten bir sekmede açıksa yenisini açmak yerine o sekmeye geç", Shown::Switch),
	("sessions_in_this_window", "Kayıtlı oturumlar bu pencerede açılsın", Shown::Switch),
	("tab_close_buttons", "Sekmelerde kapatma düğmesi", Shown::Switch),
	("tab_title_centered", "Sekmenin simgesi ve adı ortada", Shown::Switch),
	("double_click_closes_tab", "Sekmeye çift tıklayınca kapat", Shown::Switch),
	("vertical_tabs", "Dikey sekmeler", Shown::Switch),
	("vertical_tabs_collapsed", "Daraltılmış sekme sütunu", Shown::Switch),
	("tab_shows_path", "Sekmede klasörün yolu", Shown::Switch),
	("tab_terminal_button", "Sekmelerde terminal düğmesi", Shown::Switch),
	("tabs_fit_names", "Sekmeler adları kadar geniş", Shown::Switch),
	("inactive_tab_style", "Etkin olmayan sekmeler", Shown::Name),
	("tabs_reach_top", "Pencere büyükken sekmeler ekranın üst kenarına kadar", Shown::Switch),
	("dual_pane_close", "Çift bölme kapanınca kapanan bölme", Shown::Name),
	("dual_pane_new_tabs", "Yeni sekmeleri çift bölmeyle aç", Shown::Switch),
	("dual_pane_paths", "Çift bölmede her bölmenin yolu", Shown::Switch),
	("pane_nav_buttons", "Çift bölmede her bölmenin Geri ve Yukarı düğmeleri", Shown::Switch),
	("dual_pane_tab_card", "Sekmenin üzerine gelince öbür bölmenin klasörü", Shown::Switch),
	("dual_pane_tab_titles", "Sekme başlığında iki klasör", Shown::Switch),
	("dual_pane_vertical", "Bölmeler", Shown::Name),
	("reveal_single_pane", "\"Klasörde göster\" istekleri tek bölmede açılsın", Shown::Switch),
	("alternating_rows", "Dönüşümlü satır renkleri", Shown::Switch),
	("grid_lines", "Kılavuz çizgileri", Shown::Name),
	("size_column_unit", "Boyut sütununun birimi", Shown::Name),
	("columns", "Sütunlar", Shown::Name),
	("compact_items", "Sıkışık öğeler", Shown::Switch),
	("heatmap", "Son değişiklikler ısı haritası", Shown::Switch),
	("heatmap_style", "Isı haritası stili", Shown::Name),
	("hide_shortcut_arrows", "Kısayol oklarını gizle", Shown::Switch),
	("hide_shortcut_extensions", "Kısayol uzantılarını gizle", Shown::Switch),
	("list_thumbnails", "Liste düzeninde de", Shown::Switch),
	("parent_row", "Listenin başında üst klasör (..) satırı", Shown::Switch),
	("show_checkboxes", "Seçerken onay kutularını göster", Shown::Switch),
	("show_dot_files", "Nokta ile başlayan dosyaları göster", Shown::Switch),
	("hide_names", "Dosyaları ada göre gizle", Shown::Switch),
	("hide_name_list", "Gizlenecek adlar", Shown::Name),
	("show_extensions", "Dosya uzantılarını göster", Shown::Switch),
	("show_hidden", "Gizli öğeleri göster", Shown::Switch),
	("show_overlays", "Diğer programların simge rozetleri", Shown::Switch),
	("show_system_files", "Korunan işletim sistemi dosyaları da", Shown::Switch),
	("show_thumbnails", "Küçük resimleri göster", Shown::Switch),
	("thumb_app_badge", "Küçük resimlerde uygulamanın simgesi", Shown::Switch),
	("thumb_sharp_pixels", "Çok küçük resimlerin pikselleri keskin", Shown::Switch),
	("sound_waves", "Seslerin dalga biçimi", Shown::Name),
	("sound_hover_play", "Seslerin dalga biçimi", Shown::Name),
	("tile_name_lines", "Izgarada ad satırları", Shown::Name),
	("tile_size_line", "Izgarada adın altında boyut", Shown::Switch),
	("grid_fill_width", "Döşemeler satırı doldurur", Shown::Switch),
	("video_badge", "Videolarda oynat işareti", Shown::Name),
	("video_badge_corner", "Videolarda oynat işareti", Shown::Name),
	("tile_flip", "Videoların üzerinde kaydırarak gezin", Shown::Switch),
	("windows_placeholder_icons", "Yüklenirken Windows simgeleri", Shown::Name),
	("windows_preview_icons", "…önizleme panelinde", Shown::Name),
	("ctrl_wheel_layouts", "Ctrl+tekerlek", Shown::Name),
	("ctrl_wheel_scrolls", "Ctrl+tekerlek", Shown::Name),
	("pinch_zoom", "Dokunmatik yüzeyle sıkıştırınca boyut değişsin", Shown::Switch),
	("default_grid_size", "Simge boyutu (Izgara)", Shown::Name),
	("default_group", "Gruplandır", Shown::Name),
	("default_row_size", "Satır boyutu (Ayrıntılar)", Shown::Name),
	("default_sort", "Sırala", Shown::Name),
	("default_sort_desc", "Azalan sırada", Shown::Switch),
	("default_view", "Yeni klasörlerin düzeni", Shown::Name),
	("folders_first", "Önce klasörler", Shown::Switch),
	("folders_first_by_name_only", "Önce klasörler yalnızca ada göre sıralamada", Shown::Switch),
	("sync_layout", "Her klasörde aynı düzen ve sıralama", Shown::Switch),
	("address_commands", "Adres çubuğundan komut çalıştır", Shown::Switch),
	("address_real_names", "Adres çubuğunda klasörlerin gerçek adları", Shown::Switch),
	("backspace_to_parent", "Backspace ile üst klasöre git", Shown::Switch),
	("ctrl_double_new_tab", "Ctrl+çift tıklamayla klasörü yeni sekmede aç", Shown::Switch),
	("details_box_in_columns", "Ayrıntılar'da seçim kutusu yalnızca sütunların içinden başlasın", Shown::Switch),
	("details_name_only", "Ayrıntılar'da yalnızca ad ve simge seçsin", Shown::Switch),
	("double_click_up", "Boş alana çift tıklayınca üst klasöre çık", Shown::Switch),
	("filter_arrow_navigation", "Klasörde yazınca", Shown::Name),
	("item_hover_details", "Üzerine gelince ayrıntıları göster", Shown::Switch),
	("open_folders_in_new_tab", "Listeden açılan klasörler yeni sekmede açılsın", Shown::Switch),
	("row_selection_box", "Satırın boş yerinden sürükleyince seçim kutusu çizilsin", Shown::Switch),
	("select_on_hover", "Üzerine gelince seç", Shown::Switch),
	("select_previous_on_up", "Yukarı çıkınca önceki klasörü seç", Shown::Switch),
	("single_click", "Öğeleri tek tıklamayla aç", Shown::Name),
	("tc_keys", "Total Commander tuşları", Shown::Switch),
	("tc_confirm_ops", "Total Commander tuşları önce sorsun (F5, F6, F8)", Shown::Switch),
	("tc_arrows_unmark", "Total Commander tuşlarında oklar işaretleri kaldırsın", Shown::Switch),
	("this_pc_opens_home", "Bu bilgisayar yerine Ana Sayfayı aç", Shown::Switch),
	("type_to_filter", "Klasörde yazınca", Shown::Name),
	("type_to_search", "Klasörde yazınca", Shown::Name),
	("confirm_delete", "Silmeden önce sor", Shown::Name),
	("delete_to_bin", "Silinenleri Geri Dönüşüm Kutusu'na taşı", Shown::Switch),
	("fast_recycle", "Hızlı Geri Dönüşüm Kutusu", Shown::Switch),
	("fix_name_characters", "Windows'un adlarda izin vermediği karakterleri düzelt", Shown::Switch),
	("rename_new_item", "Yeni öğeyi hemen yeniden adlandır", Shown::Switch),
	("rename_several_in_place", "F2 birden çok öğeyi yerinde yeniden adlandırır", Shown::Switch),
	("rename_several_select_all", "F2 ile birkaç öğe yeniden adlandırılırken adın tamamı seçili gelir", Shown::Switch),
	("same_name_number", "Aynı adı alan öğelerin numarası", Shown::Name),
	("warn_extension_change", "Uzantı değişince uyar", Shown::Switch),
	("copy_disk_kinds", "Kopyalamada disk türleri", Shown::Name),
	("copy_queue_one", "Kopyalama ve taşıma işlerini sırayla çalıştır", Shown::Switch),
	("copy_speed_limit", "Kopyalama hız sınırı", Shown::Name),
	("copy_verify", "Kopyaları doğrula", Shown::Name),
	("fast_file_ops", "Hızlı dosya işlemleri", Shown::Switch),
	("plain_drag", "Sürükleyip bırakınca", Shown::Name),
	("short_shortcut_names", "Yeni kısayollara kısa ad", Shown::Switch),
	("spring_folders", "Sürüklerken üzerinde bekletilen klasör açılsın", Shown::Switch),
	("paste_image_format", "Yapıştırılan resmin biçimi", Shown::Name),
	("wsl_drop_zone", "WSL'e kopyalarken indirme işaretini bırakma", Shown::Switch),
	("folder_aliases", "Takma adlar", Shown::Name),
	("archive_remember_passwords", "Şifreli arşiv parolalarını oturum boyunca hatırla", Shown::Switch),
	("archives_open_in", "Arşivler nerede açılsın", Shown::Name),
	("browse_archives", "Arşivleri klasör gibi aç", Shown::Switch),
	("extract_taken", "Çıkarılan dosyanın adı zaten varsa", Shown::Name),
	("open_after_extract", "Çıkardıktan sonra klasörü aç", Shown::Switch),
	("quick_compress", "Sıkıştır'a tıklayınca", Shown::Name),
	("quick_extract", "Çıkar'a tıklayınca", Shown::Name),
	("calculate_folder_sizes", "Klasör boyutlarını hesapla", Shown::Switch),
	("folder_size_on_hover", "Üzerine gelince klasör boyutlarını hesapla", Shown::Switch),
	("duplicates_min_mb", "En küçük kopya dosya", Shown::Name),
	("folder_size_on_disk", "Klasörlerde disk üzerindeki boyutu göster", Shown::Switch),
	("folder_sizes_everything", "Klasör boyutlarını Everything'den al", Shown::Switch),
	("folder_sizes_on_network", "Ağ sürücülerinde de hesapla", Shown::Switch),
	("preview_details", "Önizlemede dosya bilgileri", Shown::Switch),
	("preview_folder_contents", "Önizlemede klasör içeriği", Shown::Switch),
	("preview_autoplay_video", "Videolar kendiliğinden oynasın", Shown::Switch),
	("preview_narrow_mode", "Pencere darken önizleme paneli", Shown::Name),
	("preview_compare", "Önizlemede iki dosyayı karşılaştır", Shown::Switch),
	("preview_folder_size_on_request", "Klasör boyutu yalnızca istenince", Shown::Switch),
	("preview_open", "Önizleme paneli", Shown::Switch),
	("preview_position", "Önizleme paneli yeri", Shown::Name),
	("open_packaged_alone", "Windows'un kendi uygulamaları klasörü değil, yalnızca dosyayı açsın", Shown::Switch),
	("menu", "Menüdeki komutlar", Shown::Name),
	("menu_show_all", "Tüm komutları göster", Shown::Switch),
	("menu_side_buttons", "Benzer komutlar satırın yanında düğme olarak", Shown::Switch),
	("menu_windows_icons", "Windows'un simgeleri: menülerde", Shown::Switch),
	("show_flatten", "Düzleştirme seçeneğini göster", Shown::Switch),
	("shell_clip_panel", "Win+V ile foldwick pano geçmişini aç", Shown::Switch),
	("emoji_panel", "Win+. ile foldwick emoji panelini aç", Shown::Switch),
	("emoji_panel_stay_open", "Emoji ekledikten sonra paneli açık tut", Shown::Switch),
	("palette_folder_history", "Komut paletinde geçmiş klasörleri göster", Shown::Switch),
	("tab_focus_cycle", "Tab ile sekmeler, kenar çubuğu ve paneller arasında dolaş", Shown::Switch),
	("usb_stop_hotkey", "USB sürücüyü zorla durdurma ya da yeniden bağlama kısayolu", Shown::Switch),
	("smooth_scroll", "Akıcı kaydırma", Shown::Switch),
	("cursor_blur", "İmleç hareket bulanıklığı", Shown::Switch),
	("cursor_blur_opacity", "Opaklık", Shown::Name),
	("cursor_blur_length", "İz uzunluğu", Shown::Name),
	("cursor_blur_speed", "Başlangıç hızı", Shown::Name),
	("cursor_blur_hide", "Hızlıyken gerçek imleci gizle", Shown::Switch),
	("cursor_shake", "Sallayınca imleci büyüt", Shown::Switch),
	("quick_search", "HyperSearch: tek kısayolla her şeyi ara", Shown::Switch),
	("quick_search_bar", "Çubuk görünümü", Shown::Switch),
	("quick_search_allow_fullscreen", "Tam ekran uygulamaların üzerinde aç", Shown::Switch),
	("quick_search_bookmarks", "Chrome ve Edge yer imlerini de ara", Shown::Switch),
	("quick_search_file_limit", "Gösterilen dosya ve klasör sayısı", Shown::Name),
	("quick_search_recent", "Boşken son kullanılanları göster", Shown::Switch),
	("web_search", "Web araması", Shown::Name),
	("index_hard_drives", "Sabit diskleri de dizinle", Shown::Switch),
	("name_index", "foldwick'in ad dizini (hızlı)", Shown::Switch),
	("search_index", "Windows Arama dizini (dosya içerikleri, kind:, size:)", Shown::Switch),
	("catch_explorer_windows", "Explorer pencereleri foldwick'e taşınsın", Shown::Switch),
	("picker_see_through", "Aç / Kaydet penceresinde de HyperGlass", Shown::Switch),
	("picker_sidebar_rail", "Aç / Kaydet penceresinde kenar çubuğu açık", Shown::Flipped),
	("dialog_placement", "Aç / Kaydet penceresi nerede açılsın", Shown::Name),
	("dialog_auto_jump", "Aç / Kaydet penceresi açık foldwick klasöründe başlasın", Shown::Switch),
	("dialog_windows_apps", "Windows'un Aç / Kaydet penceresini alan programlar", Shown::Name),
	("directlook_enabled", "DirectLook: Boşlukla önizleme", Shown::Switch),
	("quicklook_path", "QuickLook program yolu", Shown::Name),
	("look_pictures_open", "Çift tıklama resimleri DirectLook'ta açsın", Shown::Switch),
	("addons_auto_update", "Eklentileri kendiliğinden güncelle", Shown::Switch),
	("addons_in_start", "Eklentiler Başlat menüsünde", Shown::Switch),
	("hd_downloads", "İndirme klasörü", Shown::Name),
	("hd_own_window", "İndirilenler ayrı pencerede açılsın", Shown::Switch),
	("hd_downloads_in_tab", "İndirilenler foldwick sekmesinde açılsın", Shown::Switch),
	("hd_torrent_notices", "Torrent başlayınca ve bitince bildir", Shown::Switch),
	("hypertask_key", "Ctrl+Shift+Esc HyperTask'i açsın", Shown::Switch),
	("hypersnip_snip", "Ekran alıntısını hypersnip alsın", Shown::Switch),
	("hyperdrive_enabled", "hyperdrive hesaplarını göster", Shown::Switch),
	("renderer", "Çizim", Shown::Name),
	("show_perf_info", "Durum çubuğunda performans bilgisi", Shown::Switch),
	("git_integration", "Git durumunu göster", Shown::Switch),
	("ide_button", "Durum çubuğunda \"Düzenleyicide aç\" düğmesi", Shown::Name),
	("ide_path", "Kod düzenleyici (“Düzenleyicide aç”)", Shown::Name),
	("state_api", "Betikler açık klasörleri okuyabilsin", Shown::Switch),
	("text_editor_path", "Metin düzenleyici (F4)", Shown::Name),
	("terminal_arguments", "Windows Terminal bağımsız değişkenleri", Shown::Name),
	("auto_update", "Güncellemeleri kendiliğinden denetle ve indir", Shown::Switch),
	("show_whats_new", "Güncellemeden sonra yenilikleri göster", Shown::Switch),
	("layout_direction", "Yerleşim yönü", Shown::Name),
	("reuse_new_tab", "Yeni sekme zaten açıksa ona geç", Shown::Switch),
	("drive_menu_on_path_click", "Yol çubuğunda sürücüye tıklayınca sürücü listesini aç", Shown::Switch),
	("selection_accent", "Seçili dosyalar", Shown::Name),
	("scroll_past_end", "Son öğenin ötesine kaydır", Shown::Switch),
	("hide_folder_thumbnails", "Klasörlerin küçük resimlerini gizle", Shown::Switch),
	("column_view_start_at_folder", "Sütun görünümünü açılan klasörden başlat", Shown::Switch),
	("column_view_keep_open", "Boş yere tıklayınca sonraki sütunlar açık kalsın", Shown::Switch),
	("folders_follow_sort", "Klasörler sıralamayla birlikte döner", Shown::Switch),
	("remember_folded_groups", "Daraltılan grupları hatırla", Shown::Switch),
	("name_column_fills", "Boş kalan genişliği Ad sütunu alsın", Shown::Switch),
	("file_type_colors", "Dosya adlarını türüne göre renklendir", Shown::Switch),
	("theme_empty_folder_icon", "Boş klasörler için ayrı tema simgesi kullan", Shown::Switch),
	("home_as_this_pc", "Ana sayfanın adı \"Bu bilgisayar\" olsun", Shown::Switch),
	("conflict_primary", "Ad çakışmasında öne çıkan yanıt", Shown::Name),
	("conflict_in_dialog", "Ad çakışmasını pencerenin ortasında sor", Shown::Switch),
	("extract_on_open", "Arşivleri çift tıklayınca çıkar", Shown::Switch),
	("recycle_after_extract", "Çıkardıktan sonra arşivi Geri Dönüşüm Kutusu'na taşı", Shown::Switch),
	("folder_sizes_button", "Tüm klasör boyutları için düğme", Shown::Switch),
	("preview_pdf_own", "PDF dosyalarını foldwick gösterir", Shown::Switch),
	("swipe_history", "İki parmakla kaydırarak geri veya ileri git", Shown::Switch),
	("docx_template", "DOCX şablonu", Shown::Name),
	("middle_click_up", "Orta tuşa tıklayınca üst klasöre çık", Shown::Switch),
	("rename_arrows", "Ad düzenlenirken ↑ ve ↓ komşu öğenin adına geçer", Shown::Switch),
	("bookmarks_in_new_tab", "Yer imlerini yeni sekmede aç", Shown::Switch),
	("sidebar_in_new_tab", "Kenar çubuğundakileri yeni sekmede aç", Shown::Switch),
	("search_as_you_type", "Yazarken alt klasörlerde de ara", Shown::Switch),
	("quick_search_win_key", "Windows tuşu HyperSearch'ü açsın", Shown::Switch),
];

pub(crate) const RESET_LINES: usize = 12;

pub(crate) fn reset_lines(s: &Settings, Changed: &[&'static str], Page: &str) -> Vec<String> {

	let mut Lines: Vec<(String, usize)> = Vec::new();
	let mut Left: Vec<&'static str> = Changed.to_vec();
	for (Title, Now, Default, Fields) in crate::dock_page::changed_rows(s) {
		let Count = Fields.iter().filter(|F| Changed.contains(F)).count();
		if Count == 0 {
			continue;
		}
		Left.retain(|F| !Fields.contains(F));
		Lines.push((change_line(Title, Now.zip(Default)), Count));
	}
	let Mine = toml::Table::try_from(s).unwrap_or_default();
	let switch = |F: &str| Mine.get(F).and_then(|v| v.as_bool()).zip(default_table().get(F).and_then(|v| v.as_bool()));
	let mut Named: Vec<(&str, usize)> = Vec::new();
	let mut Unnamed = 0;
	for F in Left {
		let Some((_, Title, Shown)) = LABELS.iter().find(|(K, ..)| *K == F) else {
			Unnamed += 1;
			continue;
		};
		if let Some(&(_, At)) = Named.iter().find(|(T, _)| T == Title) {
			Lines[At].1 += 1;
			continue;
		}
		Named.push((Title, Lines.len()));
		let Words = |On: bool| if On { t!("Açık") } else { t!("Kapalı") }.to_string();
		let Values = match Shown {
			Shown::Name => None,
			Shown::Switch => switch(F).map(|(Now, Default)| (Words(Now), Words(Default))),
			Shown::Flipped => switch(F).map(|(Now, Default)| (Words(!Now), Words(!Default))),
		};
		Lines.push((change_line(crate::i18n::t(Title), Values), 1));
	}
	let Kept = Lines.len().min(RESET_LINES);
	let More = Lines[Kept..].iter().map(|(_, n)| n).sum::<usize>() + Unnamed;
	let mut Out: Vec<String> = Lines.into_iter().take(Kept).map(|(Line, _)| Line).collect();
	if Out.is_empty() && More > 0 {
		Out.push(t!("{page} sayfasının ayarları: {n}").replace("{page}", Page).replace("{n}", &More.to_string()));
	} else if More > 0 {
		Out.push(t!("ve {n} ayar daha").replace("{n}", &More.to_string()));
	}
	Out

}

pub(crate) fn value_words(Field: &str, s: &Settings) -> Option<String> {

	if let Some(Words) = crate::dock_page::words_of(Field, s) {
		return Words;
	}
	let Words = |On: bool| if On { t!("Açık") } else { t!("Kapalı") }.to_string();
	if let Some((On, _)) = crate::desktop_page::switch_of(s, Field) {
		return Some(Words(On));
	}
	let (_, _, Shown) = LABELS.iter().find(|(K, ..)| *K == Field)?;
	let On = toml::Table::try_from(s).ok()?.get(Field)?.as_bool()?;
	match Shown {
		Shown::Name => None,
		Shown::Switch => Some(Words(On)),
		Shown::Flipped => Some(Words(!On)),
	}

}

fn change_line(Title: &str, Values: Option<(String, String)>) -> String {
	match Values {
		Some((Now, Default)) => format!("{Title}: {Now} → {Default}"),
		None => Title.to_string(),
	}
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn place_of(Field: &str) -> Option<&'static Place> {
	PLACEMENT.iter().find(|P| P.field == Field)
}

pub(crate) fn link_of(Field: &str) -> Option<String> {

	let Page = place_of(Field)?.page?;
	Some(format!("foldwick.exe --settings={}#{Field}", Page.address()))

}

pub(crate) const RENAMED_UNTIL: &str = "1.3.6";
pub(crate) const MOVED_UNTIL: &str = "1.3.5";

pub(crate) fn trail_shown(Now: &str, Until: &str) -> bool {

	fn nums(v: &str) -> Option<(u32, u32, u32)> {

		let Core = v.trim().trim_start_matches('v').split(['-', '+']).next()?;
		let mut It = Core.split('.').map(|n| n.parse::<u32>().ok());
		Some((It.next()??, It.next().flatten().unwrap_or(0), It.next().flatten().unwrap_or(0)))

	}
	match (nums(Now), nums(Until)) {
		(Some(n), Some(U)) => n <= U,
		_ => true,
	}

}

pub(crate) const MOVED_HERE: &[(crate::settings_nav::Sub, &str)] = &[
	(crate::settings_nav::Sub::DockLeft, "Dock: sol ada"),
	(crate::settings_nav::Sub::DockMiddle, "Dock: orta ada"),
	(crate::settings_nav::Sub::DockRight, "Dock: sağ ada"),
	(crate::settings_nav::Sub::FilesCopy, "İşlemler ve bildirimler"),
	(crate::settings_nav::Sub::Scrolling, "Kaydırma ve fare"),
];

pub(crate) fn moved_line(sub: crate::settings_nav::Sub) -> Option<String> {

	if !trail_shown(env!("CARGO_PKG_VERSION"), MOVED_UNTIL) {
		return None;
	}
	let (_, Old) = MOVED_HERE.iter().find(|(s, _)| *s == sub)?;
	Some(t!("Buraya ‘{x}’ sayfasından taşındı").replace("{x}", crate::i18n::t(Old)))

}

#[cfg(test)]
pub(crate) fn struct_fields() -> Vec<&'static str> {

	let Src = include_str!("../../fw-settings/src/lib.rs");
	let Body = Src.split_once("\npub struct Settings {").expect("struct Settings in fw-settings").1;
	let Body = Body.split_once("\n}").expect("the end of struct Settings").0;
	Body.lines()
		.filter_map(|L| {
			let Rest = L.trim_start().strip_prefix("pub ")?;
			let (Name, _) = Rest.split_once(':')?;
			let Name = Name.trim();
			Name.chars().all(|C| C.is_ascii_lowercase() || C.is_ascii_digit() || C == '_').then_some(Name)
		})
		.collect()

}

#[cfg(test)]
pub(crate) mod tests {
	use super::*;
	use std::collections::{HashMap, HashSet};

	#[test]
	fn every_struct_field_is_placed_once() {

		let Fields = struct_fields();
		assert!(Fields.len() >= 479, "the source scan found too little: {}", Fields.len());
		let mut Seen = HashSet::new();
		let Twice: Vec<&str> = PLACEMENT.iter().map(|P| P.field).filter(|F| !Seen.insert(*F)).collect();
		assert!(Twice.is_empty(), "fields placed twice: {Twice:?}");
		let Missing: Vec<&str> = Fields.iter().copied().filter(|F| place_of(F).is_none()).collect();
		assert!(Missing.is_empty(), "fields of Settings with no place (add each to PLACEMENT, design section 1): {Missing:?}");
		let Unknown: Vec<&str> = PLACEMENT.iter().map(|P| P.field).filter(|F| !Fields.contains(F)).collect();
		assert!(Unknown.is_empty(), "placed names that are not fields of Settings: {Unknown:?}");
		let Wrong: Vec<&str> = PLACEMENT.iter().filter(|P| P.page.is_none() != (P.role == Role::Bookkeeping)).map(|P| P.field).collect();
		assert!(Wrong.is_empty(), "a setting with no page, or bookkeeping with one: {Wrong:?}");

	}

	#[test]
	fn the_reset_lists_agree_with_the_placement() {

		use crate::settings_reset as r;
		for Place in PLACEMENT {
			let F = Place.field;
			let Kept = r::KEEP_ALWAYS.contains(&F) || r::KEEP_PRIVATE.contains(&F);
			if Place.role == Role::Bookkeeping {
				assert!(Kept, "{F} is bookkeeping (design 1.14) but a reset touches it");
			} else {
				assert!(!r::KEEP_ALWAYS.contains(&F), "{F} has a page but is in KEEP_ALWAYS");
			}
			let Want = (!Kept).then(|| crate::settings_nav::drawn_on(Place.page.unwrap()));
			assert_eq!(r::sub_of_field(F), Want, "{F}");
		}

	}

	#[test]
	fn every_page_has_its_own_address() {

		let mut Seen = HashSet::new();
		for Page in Page::ALL {
			assert!(Seen.insert(Page.address()), "{Page:?} shares its address");
		}
		let List = include_str!("../../../addons.json");
		for Page in [Page::AddonHyperDownload, Page::AddonHyperTask, Page::AddonInalterm, Page::AddonHypersnip, Page::AddonHyperdrive] {
			let Id = Page.address().strip_prefix("addons/").unwrap();
			assert!(List.contains(&format!("\"id\": \"{Id}\"")), "{Id} is not an add-on of addons.json");
		}

	}

	fn page_sources() -> [&'static str; 3] {
		[include_str!("settings_view.rs"), include_str!("open_rules_page.rs"), include_str!("addons_page.rs")]
	}

	fn writes(window: &str, Field: &str) -> bool {

		let Code = window.replace("S.", "s.");
		let window = Code.as_str();
		let At = format!("s.{Field}");
		window.match_indices(&At).any(|(I, _)| {
			let Rest = &window[I + At.len()..];
			let Next = Rest.chars().next().unwrap_or(' ');
			if Next.is_ascii_alphanumeric() || Next == '_' {
				return false;
			}
			let Rest = match Rest.strip_prefix('.') {
				Some(R) if R.trim_start_matches(|C: char| C.is_ascii_alphanumeric() || C == '_').trim_start().starts_with('=') => {
					R.trim_start_matches(|C: char| C.is_ascii_alphanumeric() || C == '_')
				}
				_ => Rest,
			};
			let T = Rest.trim_start();
			(T.starts_with('=') && !T.starts_with("==")) || ["push", "retain", "insert", "remove", "clear", "toggle", "set"].iter().any(|M| Rest.starts_with(&format!(".{M}")))
		}) || window.contains(&format!("s.set_{Field}("))

	}

	fn knob_ties_title(Src: &str, Lit: &str, Field: &str) -> bool {

		let IsVarChar = |C: char| C.is_ascii_alphanumeric() || C == '_' || C == ':';
		Src.match_indices(Lit).any(|(I, _)| {
			let Some(BeforeArrow) = Src[..I].trim_end().strip_suffix("=>") else { return false };
			let AfterLit = Src[I + Lit.len()..].trim_start();
			if !AfterLit.is_empty() && !AfterLit.starts_with([',', '}']) {
				return false;
			}
			let Variant = BeforeArrow.trim_end().rsplit(|C: char| !IsVarChar(C)).next().unwrap_or("");
			let mut Parts = Variant.split("::");
			let (Some(Ty), Some(ArmName), None) = (Parts.next(), Parts.next(), Parts.next()) else { return false };
			if !Ty.chars().next().is_some_and(|C| C.is_ascii_uppercase()) || !ArmName.chars().next().is_some_and(|C| C.is_ascii_uppercase()) {
				return false;
			}
			Src.match_indices(Variant).any(|(Vi, _)| {
				let LeftOk = Src[..Vi].chars().next_back().is_none_or(|C| !IsVarChar(C));
				let Some(Arm) = Src[Vi + Variant.len()..].trim_start().strip_prefix("=>") else { return false };
				let End = Arm.find([',', '}', '\n']).unwrap_or(Arm.len());
				LeftOk && writes(&Arm[..End], Field)
			})
		})

	}

	#[test]
	fn every_label_is_drawn_with_its_field() {

		let Sources = page_sources();
		let En: HashSet<&str> = crate::i18n_en::EN.iter().map(|(K, _)| *K).collect();
		let mut Seen = HashSet::new();
		for (Field, Title, _) in LABELS {
			assert!(Seen.insert(*Field), "{Field} has two labels");
			assert!(crate::settings_reset::sub_of_field(Field).is_some(), "{Field} is reset by no page: it never shows in a page reset's list");
			assert!(En.contains(Title), "no English for the label {Title:?}");
			let Lit = format!("t!(\"{}\")", Title.replace('"', "\\\""));
			let Tied = Sources.iter().any(|Src| {
				Src.match_indices(&Lit).any(|(I, _)| {
					let End = (I + Lit.len() + 1300).min(Src.len());
					let End = (End..Src.len()).find(|E| Src.is_char_boundary(*E)).unwrap_or(Src.len());
					writes(&Src[I..End], Field)
				}) || knob_ties_title(Src, &Lit, Field)
			});
			assert!(Tied, "no row titled {Title:?} writes {Field}");
		}

	}

	#[test]
	fn knob_tie_matches_same_variant_only() {

		let Src = r#"
impl Knob {
    fn set(self, s: &mut Settings, v: u8) {
        match self {
            Knob::Frost => s.hg_frost = v,
            Knob::Tint => s.hg_tint = v,
            OtherKnob::Frost => s.hg_refraction = v,
        }
    }
    fn title(self) -> &'static str {
        match self {
            Knob::Frost => t!("Bulanıklık"),
            Knob::Tint => t!("Ton").into(),
        }
    }
}
"#;
		assert!(knob_ties_title(Src, "t!(\"Bulanıklık\")", "hg_frost"));
		assert!(!knob_ties_title(Src, "t!(\"Bulanıklık\")", "hg_tint"));
		assert!(!knob_ties_title(Src, "t!(\"Bulanıklık\")", "hg_refraction"), "different enum with same variant must not match");
		assert!(!knob_ties_title(Src, "t!(\"Ton\")", "hg_tint"), "trailing .into() is not a bare title arm");

	}

	#[test]
	fn the_reset_list_names_what_changes() {

		use crate::settings_nav::Sub;
		use crate::settings_reset::changed_on;
		crate::dock_page::while_turkish(|| {
			let D = Settings::default();
			let s = Settings { show_hidden: !D.show_hidden, show_extensions: !D.show_extensions, ..Default::default() };
			let Lines = reset_lines(&s, &changed_on(&s, Sub::FilesView), "Görünüm");
			let Word = |On: bool| if On { "Açık" } else { "Kapalı" };
			assert!(Lines.contains(&format!("Gizli öğeleri göster: {} → {}", Word(s.show_hidden), Word(D.show_hidden))), "{Lines:?}");
			assert!(Lines.contains(&format!("Dosya uzantılarını göster: {} → {}", Word(s.show_extensions), Word(D.show_extensions))), "{Lines:?}");
			assert_eq!(Lines.len(), 2, "{Lines:?}");
			let s = Settings { tips_off: !D.tips_off, ..Default::default() };
			let Lines = reset_lines(&s, &changed_on(&s, Sub::GeneralStartup), "Yardım ve ipuçları");
			assert_eq!(Lines, [format!("Öneriler: {} → {}", Word(!s.tips_off), Word(!D.tips_off))]);
			let s = Settings { decimal_sizes: !D.decimal_sizes, binary_prefixes: !D.binary_prefixes, ..Default::default() };
			assert_eq!(reset_lines(&s, &changed_on(&s, Sub::GeneralLanguage), "Dil"), ["Boyut biçimi"]);
			let s = Settings { dock_autohide: !D.dock_autohide, ..Default::default() };
			let Title = crate::dock_page::entries().into_iter().find(|E| E.field == "dock_autohide").unwrap().title;
			assert_eq!(reset_lines(&s, &changed_on(&s, Sub::DockGeneral), "Dock"), [format!("{Title}: {} → {}", Word(s.dock_autohide), Word(D.dock_autohide))]);
			assert!(reset_lines(&D, &changed_on(&D, Sub::FilesView), "Görünüm").is_empty());
		});

	}

	#[test]
	fn unlabelled_changes_are_counted_with_the_page_name() {

		use crate::settings_nav::Sub;
		use crate::settings_reset::changed_on;
		crate::dock_page::while_turkish(|| {
			let D = Settings::default();
			let Unlabelled = ["preview_width", "preview_height"];
			assert!(Unlabelled.iter().all(|f| !LABELS.iter().any(|(k, ..)| k == f)), "the test needs fields with no label");
			let s = Settings { preview_width: D.preview_width + 40., preview_height: D.preview_height + 40., ..Default::default() };
			let Changed = changed_on(&s, Sub::FilesPreview);
			assert_eq!(Changed.len(), 2, "{Changed:?}");
			assert_eq!(reset_lines(&s, &Changed, "Önizleme bölmesi"), ["Önizleme bölmesi sayfasının ayarları: 2"]);
			let s = Settings { preview_width: D.preview_width + 40., preview_open: !D.preview_open, ..Default::default() };
			let Lines = reset_lines(&s, &changed_on(&s, Sub::FilesPreview), "Önizleme bölmesi");
			assert_eq!(Lines.len(), 2, "{Lines:?}");
			assert_eq!(Lines[1], "ve 1 ayar daha");
		});

	}

	#[test]
	fn a_long_reset_list_counts_the_rest() {

		use crate::settings_nav::Sub;
		use crate::settings_reset::{changed_on, fields_on};
		crate::dock_page::while_turkish(|| {
			let Page = fields_on(Sub::FilesView);
			let Switches: Vec<&str> = LABELS.iter().filter(|(F, _, Shown)| *Shown == Shown::Switch && Page.contains(F)).map(|(F, ..)| *F).collect();
			assert!(Switches.len() > RESET_LINES, "the test needs more switches than lines");
			let mut Table = toml::Table::try_from(Settings::default()).unwrap();
			for F in &Switches {
				let On = Table.get(*F).and_then(|v| v.as_bool()).unwrap();
				Table.insert(F.to_string(), toml::Value::Boolean(!On));
			}
			let s = Settings::parse_lenient_pub(&toml::to_string(&Table).unwrap()).unwrap();
			let Changed = changed_on(&s, Sub::FilesView);
			let Lines = reset_lines(&s, &Changed, "Görünüm");
			assert_eq!(Lines.len(), RESET_LINES + 1, "{Lines:?}");
			let Rest = Changed.len() - RESET_LINES;
			assert_eq!(Lines.last().unwrap(), &format!("ve {Rest} ayar daha"));
		});

	}
	fn page_texts() -> Vec<(&'static str, usize, String)> {

		let files = [
			("settings_view.rs", include_str!("settings_view.rs")),
			("dock_page.rs", include_str!("dock_page.rs")),
			("desktop_page.rs", include_str!("desktop_page.rs")),
			("addons_page.rs", include_str!("addons_page.rs")),
			("open_rules_page.rs", include_str!("open_rules_page.rs")),
			("settings_spec.rs", include_str!("settings_spec.rs")),
			("settings_search.rs", include_str!("settings_search.rs")),
			("settings_related.rs", include_str!("settings_related.rs")),
			("settings_overview.rs", include_str!("settings_overview.rs")),
			("settings_changed.rs", include_str!("settings_changed.rs")),
			("settings_risky.rs", include_str!("settings_risky.rs")),
			("settings_cards.rs", include_str!("settings_cards.rs")),
		];
		let mut Out = Vec::new();
		for (Name, Src) in files {
			for (I, _) in Src.match_indices("t!(\"") {
				if Src[..I].chars().next_back().is_some_and(|C| C.is_alphanumeric() || C == '_') {
					continue;
				}
				let mut Text = String::new();
				let mut Chars = Src[I + 4..].chars();
				while let Some(C) = Chars.next() {
					match C {
						'"' => break,
						'\\' => match Chars.next() {
							Some('n') => Text.push('\n'),
							Some(E) => Text.push(E),
							None => break,
						},
						C => Text.push(C),
					}
				}
				Out.push((Name, Src[..I].lines().count(), Text));
			}
		}
		Out

	}

	#[test]
	fn every_settings_text_has_a_turkish_source_and_its_english() {

		const SAME_IN_BOTH: &[&str] = &[
			"Dock", "Alt+Tab", "HyperTask", "HyperSearch", "HyperIsland", "HyperMouse", "hyperdownload", "Ferry", "inalterm", "hypersnip", "hyperdrive",
			"Terminal", "Normal", "SATA SSD", "NVMe SSD",
		];
		let En: HashMap<&str, &str> = crate::i18n_en::EN.iter().copied().collect();
		let mut Texts = page_texts();
		for I in crate::settings_nav::SUBS.iter() {
			Texts.push(("settings_nav.rs", 0, I.name.to_string()));
			Texts.push(("settings_nav.rs", 0, I.blurb.to_string()));
		}
		for C in crate::settings_nav::CATS.iter() {
			Texts.push(("settings_nav.rs", 0, C.2.to_string()));
		}
		assert!(Texts.len() > 1000, "the pages' texts were read ({})", Texts.len());
		let mut Used = HashSet::new();
		for (File, Line, Text) in &Texts {
			if SAME_IN_BOTH.contains(&Text.as_str()) {
				Used.insert(Text.as_str());
				continue;
			}
			let English = En.get(Text.as_str()).unwrap_or_else(|| panic!("{File}:{Line}: no English for {Text:?}"));
			assert!(*English != Text.as_str(), "{File}:{Line}: {Text:?} is English in the Turkish source");
		}
		for Name in SAME_IN_BOTH {
			assert!(Used.contains(Name), "{Name:?} is no longer a Settings text: take it off the list");
		}

	}

	#[test]
	fn every_copied_link_opens_its_page_at_its_row() {

		let mut n = 0;
		for Pl in PLACEMENT.iter().filter(|Pl| matches!(Pl.role, Role::Hero | Role::Top | Role::Child)) {
			let Some(Page) = Pl.page else { continue };
			let Link = link_of(Pl.field).unwrap();
			let Arg = Link.strip_prefix("foldwick.exe --settings=").expect("the command line");
			for Arg in [Arg.to_string(), Arg.replacen(Page.address(), &Page.address().to_uppercase(), 1)] {
				let Target = crate::settings_nav::place_from_arg(&Arg);
				assert_eq!(Target.place.and_then(|p| p.sub), Some(crate::settings_nav::drawn_on(Page)), "{Link}");
				assert_eq!(Target.id.as_deref(), Some(Pl.field), "{Link}");
			}
			n += 1;
		}
		assert!(n > 300, "only {n} links");
		assert_eq!(link_of("settings_recent"), None, "bookkeeping has no row to link to");

	}

	#[test]
	fn the_trail_is_shown_until_its_version() {

		assert!(trail_shown("1.3.4-beta.3", "1.3.6"));
		assert!(trail_shown("1.3.6", "1.3.6"));
		assert!(!trail_shown("1.3.7", "1.3.6"));
		assert!(!trail_shown("1.4.0-beta.1", "1.3.6"));
		assert!(trail_shown("garbage", "1.3.6"), "an unreadable version keeps the line");
		assert!(trail_shown(MOVED_UNTIL, RENAMED_UNTIL), "the moves go before the renames");
		let En: HashSet<&str> = crate::i18n_en::EN.iter().map(|(K, _)| *K).collect();
		let mut Subs = HashSet::new();
		for (sub, Old) in MOVED_HERE {
			assert!(Subs.insert(*sub), "{sub:?} twice");
			assert!(En.contains(Old), "{Old} has no English");
		}
		crate::dock_page::while_turkish(|| assert!(moved_line(crate::settings_nav::Sub::DockLeft).unwrap().contains("Dock: sol ada")));
		assert!(moved_line(crate::settings_nav::Sub::Overview).is_none());

	}
}

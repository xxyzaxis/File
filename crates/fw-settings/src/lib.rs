#[cfg(target_os = "linux")]
extern crate fw_linux as fw_win;

pub mod appearance;
pub mod dock_parts;
pub mod keybindings;
pub mod merge;
pub mod quick_command;
pub mod size_pref;

pub const DEFAULT_FILE_RESULT_LIMIT: usize = 7;
pub const MAX_FILE_RESULT_LIMIT: usize = 60;

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{Global, Pixels, Window, px};
use serde::{Deserialize, Serialize};

pub use fw_i18n::Lang;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
	#[default]
	System,
	Light,
	Dark,
	Black,
}

impl ThemePref {
	pub fn code(self) -> &'static str {
		match self {
			ThemePref::System => "system",
			ThemePref::Light => "light",
			ThemePref::Dark => "dark",
			ThemePref::Black => "black",
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum IconThemePref {
	#[default]
	Windows,
	Freedesktop,
	#[serde(other)]
	Legacy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DualPaneClose {
	#[default]
	Right,
	Left,
	Inactive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProgramCommands {
	#[default]
	Both,
	NewMenu,
	Classic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DefaultView {
	Details,
	Grid,
	Columns,
	List,
	Cards,
	#[default]
	Adaptive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CopyVerify {
	#[default]
	Off,
	Quick,
	Full,
}

impl CopyVerify {
	pub fn engine(self) -> fw_win::fastcopy::Verify {
		match self {
			CopyVerify::Off => fw_win::fastcopy::Verify::Off,
			CopyVerify::Quick => fw_win::fastcopy::Verify::Quick,
			CopyVerify::Full => fw_win::fastcopy::Verify::Full,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PasteImageFormat {
	#[default]
	Png,
	Jpeg,
	Webp,
}

impl PasteImageFormat {
	pub fn ext(self) -> &'static str {
		match self {
			PasteImageFormat::Png => ".png",
			PasteImageFormat::Jpeg => ".jpg",
			PasteImageFormat::Webp => ".webp",
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TransferProgress {
	#[default]
	StatusBar,
	#[serde(rename = "card")]
	FloatingCard,
	#[serde(rename = "statuscenter")]
	StatusCenter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum HeatStyle {
	#[default]
	Row,
	Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LayoutDirection {
	#[default]
	Auto,
	Ltr,
	Rtl,
}

impl LayoutDirection {
	pub fn is_rtl(self, Lang: Lang) -> bool {
		match self {
			Self::Auto => Lang.resolve().is_rtl(),
			Self::Ltr => false,
			Self::Rtl => true,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DatePref {
	#[default]
	Application,
	System,
	Universal,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NamedSession {
	pub name: String,
	pub tabs: Vec<String>,
	pub panes: Vec<SessionPane>,
	pub active: usize,
	pub marks: Vec<SessionTabMark>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionTabMark {
	pub tab: usize,
	pub pinned: bool,
	pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidebarGroup {
	pub name: String,
	pub folders: Vec<std::path::PathBuf>,
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub folded: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
	pub name: String,
	pub color: u32,
	pub pinned: Vec<std::path::PathBuf>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub groups: Vec<SidebarGroup>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionPane {
	pub tab: usize,
	pub location: String,
	pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StartupPref {
	#[default]
	Continue,
	NewTab,
	Pages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AnimPref {
	#[default]
	System,
	On,
	Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum InactiveTabStyle {
	#[default]
	Off,
	Dividers,
	ThickDividers,
	Outlines,
	Pills,
}

pub fn default_selection_fade_ms() -> u16 {
	100
}

pub fn selection_fade_ms(S: &Settings) -> u16 {
	S.selection_fade_ms.min(400)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SnowDensity {
	Light,
	#[default]
	Normal,
	Heavy,
}

impl SnowDensity {
	pub fn flakes(self) -> u16 {
		match self {
			SnowDensity::Light => 60,
			SnowDensity::Normal => 120,
			SnowDensity::Heavy => 220,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnowConfig {
	pub amount: u16,
	pub size: u16,
	pub speed: u16,
	pub sway: u16,
}

impl Default for SnowConfig {
	fn default() -> Self {
		SnowConfig { amount: 180, size: 100, speed: 100, sway: 100 }
	}
}

impl SnowConfig {
	pub const AMOUNT: (u16, u16) = (20, 320);
	pub const SIZE: (u16, u16) = (50, 200);
	pub const SPEED: (u16, u16) = (25, 250);
	pub const SWAY: (u16, u16) = (0, 200);

	pub fn clamped(self) -> Self {
		SnowConfig {
			amount: self.amount.clamp(Self::AMOUNT.0, Self::AMOUNT.1),
			size: self.size.clamp(Self::SIZE.0, Self::SIZE.1),
			speed: self.speed.clamp(Self::SPEED.0, Self::SPEED.1),
			sway: self.sway.clamp(Self::SWAY.0, Self::SWAY.1),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FolderAnimPref {
	#[default]
	Off,
	Auto,
	BottomToTop,
	TopToBottom,
	RightToLeft,
	LeftToRight,
}

impl FolderAnimPref {
	pub const fn to_u8(self) -> u8 {
		match self {
			Self::Off => 0,
			Self::Auto => 1,
			Self::BottomToTop => 2,
			Self::TopToBottom => 3,
			Self::RightToLeft => 4,
			Self::LeftToRight => 5,
		}
	}

	pub const fn from_u8(v: u8) -> Self {
		match v {
			1 => Self::Auto,
			2 => Self::BottomToTop,
			3 => Self::TopToBottom,
			4 => Self::RightToLeft,
			5 => Self::LeftToRight,
			_ => Self::Off,
		}
	}

	pub const fn is_on(self) -> bool {
		!matches!(self, Self::Off)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DockMagnify {
	Off,
	Highlight,
	Subtle,
	#[default]
	Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DockMaximizedBackdrop {
	#[default]
	Off,
	MergeBar,
	Blur,
	Solid,
}

impl DockMaximizedBackdrop {
	pub fn is_on(self) -> bool {
		self != DockMaximizedBackdrop::Off
	}

	pub fn needs_maximized_watch(self, Always: bool, HideMaximized: bool) -> bool {
		self.is_on() && (!Always || HideMaximized)
	}

	pub fn allowed_when_always(self, Always: bool) -> bool {
		!Always || self.is_on()
	}
}

impl DockMagnify {
	pub fn strength(self) -> fw_win::dock::magnify::Strength {

		use fw_win::dock::magnify::Strength;
		match self {
			DockMagnify::Off | DockMagnify::Highlight => Strength::Off,
			DockMagnify::Subtle => Strength::Subtle,
			DockMagnify::Full => Strength::Full,
		}

	}

	pub fn highlights(self) -> bool {
		self == DockMagnify::Highlight
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DockSearch {
	#[default]
	Field,
	Icon,
	Hidden,
}

pub const DOCK_WINDOW_TITLE_SIZE: u8 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DockPosition {
	#[default]
	Bottom,
	Right,
}

impl DockPosition {
	pub fn edge(self) -> fw_win::dock::layout::DockEdge {
		match self {
			Self::Bottom => fw_win::dock::layout::DockEdge::Bottom,
			Self::Right => fw_win::dock::layout::DockEdge::Right,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DockAppsWhere {
	#[default]
	All,
	Window,
	Main,
}

impl DockAppsWhere {
	pub fn rule_on(self, Home: bool) -> fw_win::dock::monitors::AppsWhere {
		match self {
			DockAppsWhere::All => fw_win::dock::monitors::AppsWhere::Everywhere,
			DockAppsWhere::Main if Home => fw_win::dock::monitors::AppsWhere::Everywhere,
			DockAppsWhere::Window | DockAppsWhere::Main => fw_win::dock::monitors::AppsWhere::WindowMonitor,
		}
	}

	pub fn rule(self) -> fw_win::dock::monitors::AppsWhere {
		self.rule_on(false)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BackdropPref {
	#[default]
	Mica,
	MicaAlt,
	Acrylic,
	Solid,
	Glass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum MenuMaterial {
	#[default]
	#[serde(alias = "auto")]
	Automatic,
	Mica,
	Solid,
	MicaAlt,
	Acrylic,
	Glass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolbarIconSize {
	Small,
	#[default]
	Medium,
	Large,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LookBackdrop {
	#[default]
	Mica,
	Acrylic,
	Tabbed,
	None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LookImageTheme {
	#[default]
	Dark,
	Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DeletePref {
	Always,
	#[default]
	PermanentOnly,
	Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClickPref {
	#[default]
	Never,
	Home,
	Folders,
	Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpdateChannel {
	#[default]
	Stable,
	Canary,
	Nightly,
}

impl UpdateChannel {
	pub fn accepts(self, Version: &str) -> bool {

		let v = Version.trim().trim_start_matches('v').split('+').next().unwrap_or("");
		let Some((_, Pre)) = v.split_once('-') else { return true };
		match self {
			Self::Stable => false,
			Self::Canary => Pre.starts_with("beta"),
			Self::Nightly => true,
		}

	}

	pub fn effective(self, ThisVersion: &str) -> Self {

		let v = ThisVersion.trim().trim_start_matches('v').split('+').next().unwrap_or("");
		let Own = match v.split_once('-') {
			None => Self::Stable,
			Some((_, Pre)) if Pre.starts_with("beta") => Self::Canary,
			Some(_) => Self::Nightly,
		};
		match (self, Own) {
			(Self::Nightly, _) | (_, Self::Nightly) => Self::Nightly,
			(Self::Canary, _) | (_, Self::Canary) => Self::Canary,
			_ => Self::Stable,
		}

	}
}

impl Serialize for UpdateChannel {
	fn serialize<S: serde::Serializer>(&self, Serializer: S) -> Result<S::Ok, S::Error> {
		match self {
			Self::Stable => Serializer.serialize_bool(false),
			Self::Canary => Serializer.serialize_bool(true),
			Self::Nightly => Serializer.serialize_str("nightly"),
		}
	}
}

impl<'de> Deserialize<'de> for UpdateChannel {
	fn deserialize<D: serde::Deserializer<'de>>(Deserializer: D) -> Result<Self, D::Error> {

		struct Visitor;
		impl serde::de::Visitor<'_> for Visitor {
			type Value = UpdateChannel;
			fn expecting(&self, F: &mut std::fmt::Formatter) -> std::fmt::Result {
				F.write_str("a boolean or one of \"stable\", \"canary\", \"nightly\"")
			}
			fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
				Ok(if v { UpdateChannel::Canary } else { UpdateChannel::Stable })
			}
			fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
				match v.trim().to_ascii_lowercase().as_str() {
					"stable" | "public" | "false" => Ok(UpdateChannel::Stable),
					"canary" | "beta" | "tester" | "true" => Ok(UpdateChannel::Canary),
					"nightly" | "dev" | "development" => Ok(UpdateChannel::Nightly),
					_ => Err(E::invalid_value(serde::de::Unexpected::Str(v), &self)),
				}
			}
		}
		Deserializer.deserialize_any(Visitor)

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaceholderIconsPref {
	#[default]
	Off,
	Folders,
	Files,
	All,
}

impl PlaceholderIconsPref {
	pub fn applies(self, IsDir: bool) -> bool {
		match self {
			Self::Off => false,
			Self::Folders => IsDir,
			Self::Files => !IsDir,
			Self::All => true,
		}
	}

	pub fn as_u8(self) -> u8 {
		match self {
			Self::Off => 0,
			Self::Folders => 1,
			Self::Files => 2,
			Self::All => 3,
		}
	}

	pub fn from_u8(v: u8) -> Self {
		match v {
			1 => Self::Folders,
			2 => Self::Files,
			3 => Self::All,
			_ => Self::Off,
		}
	}
}

impl Serialize for PlaceholderIconsPref {
	fn serialize<S: serde::Serializer>(&self, Serializer: S) -> Result<S::Ok, S::Error> {
		match self {
			Self::Off => Serializer.serialize_bool(false),
			Self::Folders => Serializer.serialize_str("folders"),
			Self::Files => Serializer.serialize_str("files"),
			Self::All => Serializer.serialize_bool(true),
		}
	}
}

impl<'de> Deserialize<'de> for PlaceholderIconsPref {
	fn deserialize<D: serde::Deserializer<'de>>(Deserializer: D) -> Result<Self, D::Error> {

		struct Visitor;
		impl serde::de::Visitor<'_> for Visitor {
			type Value = PlaceholderIconsPref;

			fn expecting(&self, F: &mut std::fmt::Formatter) -> std::fmt::Result {
				F.write_str("a boolean or one of \"off\", \"folders\", \"files\", \"all\"")
			}

			fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
				Ok(if v { PlaceholderIconsPref::All } else { PlaceholderIconsPref::Off })
			}

			fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
				match v.trim().to_ascii_lowercase().as_str() {
					"off" | "none" | "never" | "false" => Ok(PlaceholderIconsPref::Off),
					"folders" | "folder" => Ok(PlaceholderIconsPref::Folders),
					"files" | "file" => Ok(PlaceholderIconsPref::Files),
					"all" | "both" | "always" | "true" => Ok(PlaceholderIconsPref::All),
					_ => Err(E::invalid_value(serde::de::Unexpected::Str(v), &self)),
				}
			}
		}
		Deserializer.deserialize_any(Visitor)

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum IdePref {
	#[default]
	GitRepos,
	Always,
	Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveOpen {
	#[default]
	Here,
	NewTab,
	NewWindow,
	OtherPane,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlainDrag {
	#[default]
	Auto,
	Move,
	Copy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QuickExtract {
	Menu,
	#[default]
	Named,
	Smart,
	Here,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ExtractTaken {
	#[default]
	Ask,
	Replace,
	Skip,
	KeepBoth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPrimary {
	#[default]
	KeepBoth,
	Replace,
	Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QuickCompress {
	Menu,
	#[default]
	Zip,
	SevenZ,
	TarZst,
	TarGz,
	Tar,
	Rar,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArchiveChoices {
	pub format: String,
	pub level: Option<u32>,
	pub part: u64,
	pub own: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MenuPrefs {
	pub open_in_new_tab: bool,
	pub open_in_background_tab: bool,
	pub open_in_new_window: bool,
	pub copy_path: bool,
	pub create_shortcut: bool,
	pub pin: bool,
	pub compress: bool,
	pub convert: bool,
	pub convert_ring: bool,
	pub tags: bool,
	pub select: bool,
	pub shelf: bool,
	pub terminal: bool,
	pub send_to: bool,
	pub print: bool,
	pub move_to: bool,
	pub git_menu: bool,
	pub shell_submenu: bool,
	pub quick_as_rows: bool,
	pub prefer_classic_commands: bool,
	pub program_commands: ProgramCommands,
	pub hidden_commands: Vec<String>,
	pub always_classic: bool,
	pub shift_classic: bool,
	pub home_recent_own_menu: bool,
	pub prepare_on_hover: bool,
	pub open: bool,
	pub properties: bool,
	pub refresh: bool,
	pub show_hidden: bool,
	pub sort: bool,
	pub group_by: bool,
	pub disk_usage: bool,
	pub open_in_bridge: bool,
	pub copy_name: bool,
}

impl Default for MenuPrefs {
	fn default() -> Self {
		Self {
			open_in_new_tab: true,
			open_in_background_tab: false,
			open_in_new_window: true,
			copy_path: true,
			create_shortcut: true,
			pin: true,
			compress: true,
			convert: true,
			convert_ring: true,
			tags: true,
			select: true,
			shelf: true,
			terminal: true,
			send_to: true,
			print: false,
			move_to: false,
			git_menu: true,
			shell_submenu: true,
			quick_as_rows: false,
			prefer_classic_commands: false,
			program_commands: ProgramCommands::Both,
			hidden_commands: Vec::new(),
			always_classic: false,
			shift_classic: false,
			home_recent_own_menu: false,
			prepare_on_hover: false,
			open: true,
			properties: true,
			refresh: true,
			show_hidden: true,
			sort: true,
			group_by: true,
			disk_usage: true,
			open_in_bridge: false,
			copy_name: true,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnPrefs {
	pub order: Vec<String>,
	pub modified: bool,
	pub created: bool,
	pub kind: bool,
	pub size: bool,
	pub widths: [u16; 4],
	pub duration: bool,
	pub duration_width: u16,
	pub tags: bool,
	pub git: bool,
	pub sync: bool,
	pub extra_widths: [u16; 3],
	pub modified_age_width: u16,
	pub git_message: bool,
	pub git_author: bool,
	pub git_date: bool,
	pub git_hash: bool,
	pub git_widths: [u16; 4],
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub properties: Vec<String>,
	#[serde(skip_serializing_if = "is_zero_u16")]
	pub name_width: u16,
	#[serde(skip_serializing_if = "is_zero_u16")]
	pub location_width: u16,
	#[serde(skip_serializing_if = "is_false")]
	pub chosen_in_folder: bool,
}

pub fn is_hundred(v: &u16) -> bool {
	*v == 100
}

pub fn rem_for(Percent: u16) -> f32 {
	16.0 * f32::from(Percent.clamp(75, 125)) / 100.0
}

pub fn is_zero_u16(v: &u16) -> bool {
	*v == 0
}

pub fn is_false(v: &bool) -> bool {
	!*v
}

pub const DEFAULT_SEARCH_MAX_RESULTS: usize = 50_000;

pub fn default_search_max_results() -> usize {
	DEFAULT_SEARCH_MAX_RESULTS
}

pub fn is_default_search_max_results(v: &usize) -> bool {
	*v == DEFAULT_SEARCH_MAX_RESULTS
}

impl Default for ColumnPrefs {
	fn default() -> Self {
		Self {
			order: Vec::new(),
			modified: true,
			created: false,
			kind: true,
			size: true,
			widths: [150, 150, 150, 100],
			duration: false,
			duration_width: 90,
			tags: true,
			git: true,
			sync: true,
			extra_widths: [130, 120, 150],
			modified_age_width: 84,
			git_message: false,
			git_author: false,
			git_date: false,
			git_hash: false,
			git_widths: [240, 130, 140, 90],
			properties: Vec::new(),
			name_width: 0,
			location_width: 0,
			chosen_in_folder: false,
		}
	}
}

impl ColumnPrefs {
	pub fn follow_settings(&mut self, settings: &Self) {

		if self.chosen_in_folder {
			return;
		}
		self.modified = settings.modified;
		self.created = settings.created;
		self.kind = settings.kind;
		self.size = settings.size;
		self.tags = settings.tags;
		self.git = settings.git;
		self.sync = settings.sync;
		self.git_message = settings.git_message;
		self.git_author = settings.git_author;
		self.git_date = settings.git_date;
		self.git_hash = settings.git_hash;

	}

	pub fn note_folder_choice(&mut self, Before: &Self) {

		let Shown = |C: &Self| {
			(
				C.modified, C.created, C.kind, C.size, C.tags, C.git, C.sync, C.git_message, C.git_author, C.git_date,
				C.git_hash,
			)
		};
		fn names(C: &ColumnPrefs) -> Vec<&str> {

			let mut names: Vec<&str> = C.properties.iter().map(|P| P.split(':').next().unwrap_or(P.as_str())).collect();
			names.sort_unstable();
			names

		}
		if Shown(self) != Shown(Before) || names(self) != names(Before) {
			self.chosen_in_folder = true;
		}

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WebSearch {
	#[default]
	Google,
	Bing,
	DuckDuckGo,
	Brave,
	Yandex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RendererPref {
	#[default]
	Auto,
	Gpu,
	Cpu,
}

pub fn is_true(B: &bool) -> bool {
	*B
}

pub fn is_default_preview_height(H: &f32) -> bool {
	*H == fw_core::previewpane::BOTTOM_DEFAULT_H
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiddenRecent {
	pub path: String,
	pub used_ms: i64,
}

impl HiddenRecent {
	pub fn hides(&self, Path: &str, UsedMs: i64) -> bool {
		self.used_ms >= UsedMs && self.path.eq_ignore_ascii_case(Path)
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NarrowPreviewMode {
	#[default]
	Hide,
	Float,
	Normal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DialogPlacement {
	#[default]
	Center,
	TopLeft,
	Last,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
	pub theme: ThemePref,
	pub language: Lang,
	pub layout_direction: LayoutDirection,
	pub default_view: DefaultView,
	pub default_row_size: u8,
	pub default_grid_size: u8,
	pub show_hidden: bool,
	pub preview_open: bool,
	pub picker_preview_open: bool,
	pub picker_sidebar_rail: bool,
	pub picker_see_through: bool,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub picker_size: Option<[u16; 2]>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub picker_place: Option<(String, [f32; 2])>,
	pub dialog_placement: DialogPlacement,
	pub dialog_auto_jump: bool,
	pub sidebar_open: bool,
	pub sidebar_rail: bool,
	pub sidebar_width: f32,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub explorer_sidebar_width: Option<f32>,
	pub sidebar_hidden: Vec<String>,
	pub sidebar_devices_split: bool,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub sidebar_folded: Vec<String>,
	#[serde(skip_serializing_if = "is_zero_u16")]
	pub sidebar_text_percent: u16,
	pub sidebar_icon_px: u16,
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub sidebar_compact: bool,
	pub sidebar_medium: bool,
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub sidebar_extra_compact: bool,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub drive_places: Vec<std::path::PathBuf>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub drive_place_icons: Vec<(std::path::PathBuf, String)>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub sidebar_groups: Vec<SidebarGroup>,
	pub sidebar_groups_on: bool,
	pub projects_on: bool,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub projects: Vec<Project>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub project_open: Option<String>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub projects_outside_pinned: Option<Vec<PathBuf>>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub projects_outside_groups: Vec<SidebarGroup>,
	pub home_hidden: Vec<String>,
	pub home_split_drives: bool,
	pub home_drives_list: bool,
	pub recent_cleared_ms: i64,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub recent_hidden: Vec<HiddenRecent>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub recent_removed: Vec<(std::path::PathBuf, i64)>,
	pub search_history: Vec<String>,
	#[serde(default = "default_search_max_results", skip_serializing_if = "is_default_search_max_results")]
	pub search_max_results: usize,
	pub toolbar_hidden: Vec<String>,
	pub toolbar_extra: Vec<String>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub toolbar_order: Vec<String>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub toolbar_right_order: Vec<String>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub toolbar_look: Vec<String>,
	pub toolbar_icon_size: ToolbarIconSize,
	pub toolbar_windows_icons: bool,
	pub sidebar_windows_icons: bool,
	pub toolbar_accent_icons: bool,
	pub menu_windows_icons: bool,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub toolbar_commands: Vec<crate::quick_command::QuickCommand>,
	pub preview_width: f32,
	#[serde(skip_serializing_if = "fw_core::previewpane::PreviewPos::is_right")]
	pub preview_position: fw_core::previewpane::PreviewPos,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub props_size: Option<[f32; 2]>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub app_icon: Option<String>,
	#[serde(skip_serializing_if = "is_default_preview_height")]
	pub preview_height: f32,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub preview_picture_height: Option<f32>,
	pub preview_details: bool,
	pub preview_folder_contents: bool,
	pub preview_autoplay_video: bool,
	pub preview_narrow_mode: NarrowPreviewMode,
	pub renderer: RendererPref,
	pub restore_session: bool,
	pub session_tabs: Vec<String>,
	pub session_active: usize,
	pub session_panes: Vec<SessionPane>,
	pub session_tab_marks: Vec<SessionTabMark>,
	pub session_tab_used: Vec<u64>,
	pub saved_sessions: Vec<NamedSession>,
	pub pinned: Option<Vec<PathBuf>>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub pinned_names: Vec<(PathBuf, String)>,
	pub folder_aliases: std::collections::BTreeMap<String, PathBuf>,
	pub hidden_drives: Vec<String>,
	#[serde(skip_serializing_if = "Vec::is_empty")]
	pub hidden_places: Vec<String>,
	pub accent_color: String,
	pub accent_active_tab: bool,
	pub accent_address_bar: bool,
	pub accent_commandbar: bool,
	pub open_rules: Vec<fw_core::openrules::OpenRule>,
	pub open_packaged_alone: bool,
	pub run_in_background: bool,
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub hide_tray_icon: bool,
	pub show_perf_info: bool,
	pub notify_long_ops: bool,
	pub sound_long_ops: bool,
	pub auto_update: bool,
	#[serde(alias = "update_channel")]
	pub beta_updates: UpdateChannel,
	pub dismissed_update: Option<String>,
	pub show_whats_new: bool,
	pub whats_new_seen: String,
	pub first_start_ms: i64,
	pub starts: u32,
	pub star_asked: bool,
	pub strip_answered_ms: i64,
	pub discord_shown_ms: i64,
	pub discord_answered_ms: i64,
	pub discord_next_ms: i64,
	pub review_shown_ms: i64,
	pub review_answered_ms: i64,
	pub review_next_ms: i64,
	pub quick_setup_closed: bool,
	pub quick_setup_clicked: Vec<String>,
	pub tips_off: bool,
	pub tips_done: Vec<String>,
	pub tips_waiting: Vec<String>,
	pub tip_answered_ms: i64,
	pub adaptive_offered: bool,
	pub background_offered: bool,
	pub flight_offered: bool,
	pub background_notice_due: bool,
	pub show_extensions: bool,
	pub hide_shortcut_extensions: bool,
	pub hide_shortcut_arrows: bool,
	pub short_shortcut_names: bool,
	pub keybindings: keybindings::Keybindings,
	pub dialog_folders: std::collections::BTreeMap<String, String>,
	pub dialog_last_folders: std::collections::BTreeMap<String, String>,
	pub dialog_windows_apps: Vec<String>,
	pub dialog_windows_off: Vec<String>,

	pub window: Option<[f32; 5]>,
	pub window_display: Option<(String, [f32; 2])>,

	pub date_format: DatePref,
	pub startup: StartupPref,
	pub startup_pages: Vec<String>,
	pub focus_new_tab: bool,
	pub reuse_existing_tab: bool,
	pub new_tabs_beside: bool,
	pub new_tab_opens: NewTabOpens,
	pub new_tab_folder: String,
	pub reuse_new_tab: bool,
	pub last_tab_close: LastTabClose,
	pub tab_close_buttons: bool,
	pub tab_title_centered: bool,
	pub double_click_closes_tab: bool,
	pub close_unused_tabs_hours: u32,
	pub tabs_reach_top: bool,
	pub menu_side_buttons: bool,
	pub menu_show_all: bool,
	pub new_tab_address: bool,
	pub backspace_to_parent: bool,
	pub drive_menu_on_path_click: bool,
	pub this_pc_opens_home: bool,
	pub tc_keys: bool,
	pub tc_confirm_ops: bool,
	pub tc_arrows_unmark: bool,
	pub ctrl_number_tabs: bool,
	pub ctrl_9_last_tab: bool,
	pub pages_in_new_tab: bool,
	pub item_hover_details: bool,
	pub launch_in_new_window: bool,
	pub reuse_window_on_launch: bool,
	pub sessions_in_this_window: bool,
	pub dual_pane_new_tabs: bool,
	pub reveal_single_pane: bool,
	pub dual_pane_close: DualPaneClose,
	pub dual_pane_vertical: bool,
	pub dual_pane_paths: bool,
	pub pane_nav_buttons: bool,
	pub dual_pane_tab_titles: bool,
	pub dual_pane_tab_card: bool,
	pub dual_pane_split: f32,
	pub menu: MenuPrefs,
	pub convert_defaults: std::collections::BTreeMap<String, Vec<usize>>,
	pub smooth_scroll: bool,

	pub show_scrollbar: bool,
	pub scrollbar_always: bool,
	pub icon_theme: IconThemePref,
	pub icon_theme_pack: String,
	pub animations: AnimPref,
	#[serde(default = "default_selection_fade_ms")]
	pub selection_fade_ms: u16,
	pub folder_animations: FolderAnimPref,
	pub folder_animations_on_tabs: bool,
	pub windows_file_explorer_theme: bool,
	pub menu_material: MenuMaterial,
	#[serde(default)]
	pub compact_window: bool,
	pub explorer_metrics: bool,
	pub compact_menus: bool,
	pub commandbar_over_list: bool,
	pub commandbar_on_home: bool,
	pub commandbar_on_home_explorer_look: bool,
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub picker_search_everywhere: bool,
	pub command_bar_height: u8,
	#[serde(default)]
	pub compact_items: bool,
	#[serde(default)]
	pub alternating_rows: bool,
	#[serde(default)]
	pub grid_lines: GridLines,
	#[serde(default)]
	pub size_column_unit: SizeUnit,
	#[serde(default)]
	pub selection_accent: u8,
	#[serde(default)]
	pub scroll_past_end: bool,
	#[serde(default)]
	pub heatmap: bool,
	#[serde(default)]
	pub heatmap_style: HeatStyle,
	pub tile_name_lines: u8,
	pub tile_size_line: bool,
	pub grid_fill_width: bool,
	pub video_badge: bool,
	pub video_badge_corner: bool,
	pub thumb_app_badge: bool,
	pub thumb_sharp_pixels: bool,
	pub tile_flip: bool,
	pub sound_waves: bool,
	pub sound_hover_play: bool,
	pub backdrop: BackdropPref,
	pub solid_cleartype: bool,
	pub tint: Option<u32>,
	pub background_image: Option<PathBuf>,
	pub background_opacity: f32,
	pub hg_frost: u8,
	pub hg_tint: u8,
	pub hg_refraction: u8,
	pub hg_flat_maximized: bool,
	pub hg_saturation: u8,
	pub hg_surface: u8,
	pub hg_freeze_behind: bool,
	pub cursor_blur: bool,
	pub cursor_blur_opacity: u8,
	pub cursor_blur_length: u8,
	pub cursor_blur_speed: u8,
	pub cursor_blur_hide: bool,
	pub cursor_shake: bool,
	pub font: Option<String>,
	#[serde(skip_serializing_if = "is_hundred")]
	pub text_percent: u16,
	pub seasonal_decor: bool,
	pub seasonal_decor_no_dock: bool,
	pub seasonal_desktop_snow: bool,
	pub seasonal_snow_density: SnowDensity,
	pub seasonal_snow_amount: u16,
	pub seasonal_snow_size: u16,
	pub seasonal_snow_speed: u16,
	pub seasonal_snow_sway: u16,
	pub seasonal_snow_smooth: bool,
	pub seasonal_notice: String,
	pub seasonal_strip_seen: String,
	pub seasonal_reset_done: bool,
	pub show_toolbar: bool,
	pub show_statusbar: bool,
	pub hide_app_name_in_title: bool,
	pub statusbar_media_duration: bool,

	pub sync_layout: bool,
	pub default_sort: fw_core::SortKey,
	pub default_sort_desc: bool,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub default_sort_then: Vec<(fw_core::SortKey, fw_core::SortDir)>,
	pub default_group: String,
	pub remember_folded_groups: bool,
	pub name_column_fills: bool,
	pub folders_first: bool,
	pub folders_first_by_name_only: bool,
	pub files_first: bool,
	pub folders_follow_sort: bool,
	pub columns: ColumnPrefs,

	pub show_system_files: bool,
	pub show_dot_files: bool,
	pub hide_names: bool,
	pub hide_name_list: String,
	pub show_thumbnails: bool,
	pub list_thumbnails: bool,
	pub hide_folder_thumbnails: bool,
	pub windows_placeholder_icons: PlaceholderIconsPref,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub windows_preview_icons: Option<PlaceholderIconsPref>,
	pub bookmarks_bar: bool,
	pub bookmarks_live_drag: bool,
	pub bookmarks_bar_tab_height: bool,
	pub show_overlays: bool,
	pub show_checkboxes: bool,
	pub state_api: bool,
	pub single_click: ClickPref,
	pub open_folders_in_new_tab: bool,
	pub bookmarks_in_new_tab: bool,
	pub sidebar_in_new_tab: bool,
	pub confirm_delete: DeletePref,
	pub delete_to_bin: bool,
	pub warn_extension_change: bool,
	pub fix_name_characters: bool,
	pub rename_several_in_place: bool,
	pub rename_several_select_all: bool,
	pub same_name_number: SameNameNumber,
	pub rename_new_item: bool,
	pub rename_arrows: bool,
	pub select_on_hover: bool,
	pub tabs_fit_names: bool,
	pub inactive_tab_style: InactiveTabStyle,
	pub vertical_tabs: bool,
	pub vertical_tabs_width: f32,
	pub vertical_tabs_collapsed: bool,
	pub list_columns_first: bool,
	pub column_view_start_at_folder: bool,
	pub column_view_keep_open: bool,
	pub list_item_width: u8,
	pub ctrl_wheel_layouts: bool,
	pub ctrl_wheel_scrolls: bool,
	pub pinch_zoom: bool,
	pub swipe_history: bool,
	pub recent_arrivals: bool,
	pub tab_shows_path: bool,
	pub catch_explorer_windows: bool,
	pub theme_folder: String,
	pub file_type_colors: bool,
	pub theme_empty_folder_icon: bool,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub before_bundle: Option<crate::appearance::Appearance>,
	pub tab_terminal_button: bool,
	pub type_to_filter: bool,
	pub filter_arrow_navigation: bool,
	pub type_to_search: bool,
	pub ctrl_double_new_tab: bool,
	pub double_click_up: bool,
	pub middle_click_up: bool,
	pub parent_row: bool,
	pub row_selection_box: bool,
	pub details_box_in_columns: bool,
	pub details_name_only: bool,
	pub select_previous_on_up: bool,
	pub decimal_sizes: bool,
	pub binary_prefixes: bool,
	pub calculate_folder_sizes: bool,
	pub search_as_you_type: bool,
	pub home_as_this_pc: bool,
	pub disk_list_width: f32,
	pub folder_sizes_button: bool,
	pub preview_folder_size_on_request: bool,
	pub preview_compare: bool,
	pub preview_pdf_own: bool,
	pub folder_sizes_on_network: bool,
	pub folder_sizes_everything: bool,
	pub duplicates_min_mb: u32,
	pub folder_size_on_disk: bool,
	pub folder_size_on_hover: bool,
	pub fast_file_ops: bool,
	#[serde(default)]
	pub copy_disk_kinds: std::collections::BTreeMap<String, fw_win::drives::DiskKind>,
	pub fast_recycle: bool,
	pub copy_verify: CopyVerify,
	pub conflict_primary: ConflictPrimary,
	pub conflict_in_dialog: bool,
	pub paste_image_format: PasteImageFormat,
	pub wsl_drop_zone: bool,
	pub copy_speed_limit: u32,
	pub copy_queue_one: bool,
	pub transfer_progress: TransferProgress,
	pub status_clear_hours: u32,
	pub thumb_cache_mb: Option<u32>,
	pub thumb_disk_cache: bool,
	pub thumb_disk_mb: Option<u32>,
	pub show_libraries: bool,
	pub sidebar_user_folders: bool,
	pub sidebar_recent: usize,
	pub hd_pinned_top: bool,
	pub hd_own_window: bool,
	pub hd_torrent_notices: bool,
	pub hd_downloads_in_tab: bool,
	pub hyperdrive_enabled: bool,
	pub hyperdrive_letters: std::collections::BTreeMap<String, char>,
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub sidebar_bin_in_list: bool,
	#[serde(skip_serializing_if = "SidebarRecyclePlace::is_bottom")]
	pub sidebar_recycle_place: SidebarRecyclePlace,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub recycle_pin_position: Option<usize>,
	pub addons_auto_update: bool,
	pub addons_in_start: bool,
	pub sidebar_drive_space: bool,
	pub sidebar_drive_bars: bool,
	pub sidebar_drive_free: bool,
	pub sidebar_eject_button: bool,
	pub sidebar_network_drives_apart: bool,
	pub sidebar_tree: bool,
	pub sidebar_tree_follow: bool,
	pub address_commands: bool,
	pub address_real_names: bool,
	pub browse_archives: bool,
	pub extract_on_open: bool,
	pub archive_remember_passwords: bool,
	pub archives_open_in: ArchiveOpen,
	pub quick_compress: QuickCompress,
	pub archive_choices: ArchiveChoices,
	pub quick_extract: QuickExtract,
	pub extract_taken: ExtractTaken,
	pub plain_drag: PlainDrag,
	pub spring_folders: bool,
	#[serde(skip_serializing_if = "is_true")]
	pub own_thumbnails: bool,
	pub open_after_extract: bool,
	pub recycle_after_extract: bool,
	pub search_index: bool,
	pub name_index: bool,
	pub index_excluded: Vec<String>,
	pub index_let_in: Vec<String>,
	pub history_excluded: Vec<String>,
	pub index_hard_drives: bool,
	pub index_drives: Vec<String>,
	pub index_clouds: Vec<String>,

	pub ide_button: IdePref,
	pub ide_path: String,
	pub terminal_path: String,
	pub terminal_profile: String,
	pub terminal_arguments: String,
	pub text_editor_path: String,
	pub git_path: String,
	pub git_integration: bool,
	pub docx_template: String,

	pub show_flatten: bool,

	pub directlook_enabled: bool,
	pub space_quicklook: bool,
	pub quicklook_path: String,
	pub space_seer: bool,
	pub look_pictures_open: bool,

	pub quick_search: bool,
	pub quick_search_keys: String,
	pub web_search: WebSearch,
	pub quick_search_bookmarks: bool,
	pub quick_search_file_limit: usize,
	pub quick_search_recent: bool,
	pub quick_search_win_key: bool,
	pub quick_search_bar: bool,
	pub quick_search_allow_fullscreen: bool,
	pub quick_search_bar_moved: Option<[f32; 2]>,
	pub palette_folder_history: bool,
	pub tab_focus_cycle: bool,
	pub emoji_panel: bool,
	pub emoji_panel_stay_open: bool,
	pub usb_stop_hotkey: bool,
	pub usb_stop_hotkey_keys: String,

	pub dock_enabled: bool,
	pub dock_reserve: bool,
	pub dock_maximized_backdrop: DockMaximizedBackdrop,
	pub dock_backdrop_always: bool,
	pub dock_unified: bool,
	pub dock_backdrop_hide_maximized: bool,
	pub dock_bar_app_theme: bool,
	pub dock_position: DockPosition,
	pub dock_weather_city: String,
	pub dock_weather_location: bool,
	pub dock_weather_fahrenheit: bool,
	pub dock_own_start: bool,
	pub dock_start_icon: String,
	pub dock_own_control_centre: bool,
	pub dock_monitor_brightness: bool,
	pub dock_volume_preview_sound: bool,
	pub dock_volume_mixer: bool,
	pub dock_volume_right_click_menu: bool,
	pub dock_cc_windows_button: bool,
	pub dock_cc_hidden: Vec<String>,
	pub dock_own_calendar: bool,
	pub dock_calendar_weeks: bool,
	pub dock_own_notifications: bool,
	pub dock_status_order: Vec<String>,
	pub dock_status_hidden: Vec<String>,
	pub dock_language_hint: bool,
	pub dock_side_tall: bool,
	pub dock_merge_left: bool,
	pub dock_side_same: bool,
	pub dock_side_size: u8,
	pub dock_other_same: bool,
	pub dock_other_size: u8,
	pub dock_autohide: bool,
	pub dock_autohide_windows: bool,
	pub dock_autohide_search: bool,
	pub dock_autohide_delay: u8,
	pub dock_autohide_slide: bool,
	pub dock_start_main_only: bool,
	pub dock_start_logo_round: bool,
	#[serde(skip_serializing_if = "String::is_empty")]
	pub dock_calendar_url: String,
	pub dock_reveal_delay: u8,
	pub dock_opaque: bool,
	#[serde(default)]
	pub dock_opacity: Option<u8>,
	pub dock_adaptive_tone: bool,
	pub dock_icon_shadow: bool,
	pub dock_performance: bool,
	pub dock_show_desktop: bool,
	pub dock_hypertask: bool,
	pub dock_task_manager_program: String,
	pub hypertask_key: bool,
	pub hypersnip_snip: bool,
	pub dock_clock_seconds: bool,
	pub dock_clock_hide_date: bool,
	pub dock_battery_level: bool,
	pub dock_battery_block: bool,
	pub dock_network_speed: bool,
	pub dock_labels: bool,
	pub dock_text_color: String,
	pub dock_pins_left: bool,
	pub dock_apps_left: bool,
	pub dock_left_centre: bool,
	pub dock_left_centre_space: u8,
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub dock_hide_places: bool,
	pub dock_hide_recycle_bin: bool,
	pub dock_hide_downloads: bool,
	pub dock_show_task_manager: bool,
	pub dock_running_divider: bool,
	pub dock_recent_apps: bool,
	pub dock_switcher_hover_selects: bool,
	pub dock_switcher_leave_grave: bool,
	pub dock_leave_win_shift_s: bool,
	pub dock_leave_win_v: bool,
	pub dock_leave_digits: bool,
	#[serde(skip_serializing_if = "is_true")]
	pub dock_switcher_glass: bool,
	pub dock_app_badges: bool,
	pub dock_attention_bounce: bool,
	pub dock_ignore_attention: bool,
	pub dock_lively: bool,
	pub dock_animation_speed: u8,
	pub dock_lock_icons: bool,
	pub dock_corner_radius: u8,
	pub dock_edge_gap: u8,
	pub dock_icon_gap: u8,
	pub dock_preview_size: u8,
	pub dock_preview_near: bool,
	#[serde(skip_serializing_if = "String::is_empty")]
	pub dock_ignored_apps: String,
	#[serde(skip_serializing_if = "String::is_empty")]
	pub dock_fullscreen_ignored_apps: String,
	pub dock_search: DockSearch,
	pub dock_search_hypersearch: bool,
	pub dock_win_search: bool,
	pub shell_clip_panel: bool,
	pub dock_tray_compact: bool,
	pub dock_tray_two_rows: bool,
	pub dock_tray_all_icons: bool,
	pub dock_scroll_volume: bool,
	pub dock_scroll_volume_overall: bool,
	pub dock_scroll_volume_step: u8,
	pub dock_magnify: DockMagnify,
	pub dock_hover_previews: bool,
	pub dock_hyperisland: bool,
	pub dock_hyperisland_lock_keys: bool,
	pub dock_hyperisland_hide_music_fullscreen: bool,
	pub dock_preview_middle_close: bool,
	pub dock_middle_click_end_task: bool,
	pub dock_middle_click_close: bool,
	pub dock_app_menu: bool,
	pub dock_app_menu_hidden: Vec<String>,
	pub dock_gap_menu: bool,
	pub dock_thin_when_maximized: bool,
	pub dock_keep_thin_on_hover: bool,
	pub dock_thin_when_idle: bool,
	pub dock_middle_low: bool,
	pub dock_compact_when_thin: bool,
	pub dock_window_titles: bool,
	pub dock_window_title_size: u8,
	pub dock_start_recommended: bool,
	#[serde(skip_serializing_if = "std::ops::Not::not")]
	pub dock_power_skip_confirmation: bool,
	pub dock_start_app_overview: bool,
	pub dock_start_grow: bool,
	pub dock_start_size: u8,
	pub dock_size: crate::size_pref::DockSizePref,
	pub dock_all_monitors: bool,
	pub dock_apps_where: DockAppsWhere,
	pub dock_pins_main_only: bool,
	pub dock_places_main_only: bool,
	pub dock_open_on_clicked_monitor: bool,
	pub dock_all_desktops: bool,

	pub shell_desktop_cover: bool,
	pub shell_win_key: bool,
	pub shell_own_switcher: bool,
	pub shell_tray_host: bool,
	pub shell_hide_taskbar: bool,
	pub shell_taskbar_fully_hidden: bool,
	pub shell_volume_keys: bool,
	pub dock_minimize_flight: bool,
	pub snip_autosave: bool,
	pub snip_sound: bool,
	pub dock_one_switch: bool,
	#[serde(skip)]
	pub parts_unnamed_in_old_file: Vec<String>,

	pub desktop_icon_this_pc: fw_core::desktop::virtuals::IconChoice,
	pub desktop_icon_user_files: fw_core::desktop::virtuals::IconChoice,
	pub desktop_icon_network: fw_core::desktop::virtuals::IconChoice,
	pub desktop_icon_recycle_bin: fw_core::desktop::virtuals::IconChoice,
	pub desktop_icon_control_panel: fw_core::desktop::virtuals::IconChoice,
	pub desktop_show_icons: fw_core::desktop::virtuals::IconChoice,
	pub desktop_corner_radius: u8,
	pub desktop_live_wallpaper: bool,
	pub desktop_hide_arrows: bool,
	pub live_wallpaper_offered: bool,
	pub live_wallpaper_notice_due: bool,
	pub desktop_copy_windows: bool,

	pub ferry_enabled: bool,
	pub ferry_visibility: FerryVisibility,
	pub ferry_name: String,
	pub ferry_inbox: String,
	pub hd_downloads: String,
	pub ferry_auto_accept_trusted: bool,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub settings_recent: Vec<(String, String, i64)>,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub settings_page: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SameNameNumber {
	#[default]
	Spaced,
	Tight,
	Plain,
	Underscore,
}

impl SameNameNumber {
	pub fn text(self, n: u32) -> String {
		match self {
			Self::Spaced => format!(" ({n})"),
			Self::Tight => format!("({n})"),
			Self::Plain => n.to_string(),
			Self::Underscore => format!("_{n:02}"),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LastTabClose {
	#[default]
	Window,
	Home,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GridLines {
	#[default]
	Off,
	Horizontal,
	Vertical,
	Both,
}

impl GridLines {
	pub fn rows(self) -> bool {
		matches!(self, Self::Horizontal | Self::Both)
	}

	pub fn columns(self) -> bool {
		matches!(self, Self::Vertical | Self::Both)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SizeUnit {
	#[default]
	Auto,
	Bytes,
	Kb,
	Mb,
	Gb,
}

impl SizeUnit {
	pub fn step(self) -> Option<usize> {
		match self {
			Self::Auto => None,
			Self::Bytes => Some(0),
			Self::Kb => Some(1),
			Self::Mb => Some(2),
			Self::Gb => Some(3),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NewTabOpens {
	#[default]
	Home,
	Current,
	Folder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FerryVisibility {
	Off,
	#[default]
	Trusted,
	Everyone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SidebarRecyclePlace {
	#[default]
	Bottom,
	List,
	Pinned,
}

impl SidebarRecyclePlace {
	pub fn is_bottom(&self) -> bool {
		matches!(self, Self::Bottom)
	}
}

impl Default for Settings {
	fn default() -> Self {
		Self {
			theme: ThemePref::System,
			language: Lang::System,
			layout_direction: LayoutDirection::Auto,
			default_view: DefaultView::Adaptive,
			default_row_size: 1,
			default_grid_size: 2,
			show_hidden: false,
			preview_open: true,
			picker_preview_open: true,
			picker_sidebar_rail: true,
			picker_see_through: false,
			picker_size: None,
			picker_place: None,
			dialog_placement: DialogPlacement::default(),
			dialog_auto_jump: false,
			sidebar_open: true,
			sidebar_rail: false,
			sidebar_width: DEFAULT_SIDEBAR_WIDTH,
			sidebar_text_percent: 0,
			sidebar_icon_px: 16,
			sidebar_compact: false,
			sidebar_medium: false,
			sidebar_extra_compact: false,
			explorer_sidebar_width: None,
			sidebar_hidden: Vec::new(),
			sidebar_devices_split: false,
			sidebar_folded: Vec::new(),
			drive_places: Vec::new(),
			sidebar_groups: Vec::new(),
			sidebar_groups_on: false,
			projects_on: false,
			projects: Vec::new(),
			project_open: None,
			projects_outside_pinned: None,
			projects_outside_groups: Vec::new(),
			drive_place_icons: Vec::new(),
			home_hidden: Vec::new(),
			home_split_drives: false,
			home_drives_list: false,
			recent_cleared_ms: 0,
			recent_hidden: Vec::new(),
			recent_removed: Vec::new(),
			search_history: Vec::new(),
			search_max_results: DEFAULT_SEARCH_MAX_RESULTS,
			toolbar_hidden: Vec::new(),
			toolbar_order: Vec::new(),
			toolbar_right_order: Vec::new(),
			toolbar_look: Vec::new(),
			toolbar_icon_size: ToolbarIconSize::Medium,
			toolbar_windows_icons: false,
			sidebar_windows_icons: false,
			toolbar_accent_icons: false,
			menu_windows_icons: false,
			toolbar_extra: Vec::new(),
			toolbar_commands: Vec::new(),
			preview_width: 300.,
			preview_position: fw_core::previewpane::PreviewPos::Right,
			preview_height: fw_core::previewpane::BOTTOM_DEFAULT_H,
			preview_picture_height: None,
			restore_session: true,
			session_tabs: Vec::new(),
			session_panes: Vec::new(),
			session_tab_marks: Vec::new(),
			session_tab_used: Vec::new(),
			session_active: 0,
			saved_sessions: Vec::new(),
			pinned: None,
			pinned_names: Vec::new(),
			folder_aliases: Default::default(),
			hidden_drives: Vec::new(),
			hidden_places: Vec::new(),
			accent_color: String::new(),
			accent_active_tab: false,
			accent_address_bar: false,
			accent_commandbar: false,
			open_rules: Vec::new(),
			open_packaged_alone: false,
			run_in_background: true,
			hide_tray_icon: false,
			show_perf_info: false,
			notify_long_ops: true,
			sound_long_ops: false,
			auto_update: true,
			beta_updates: UpdateChannel::Stable,
			dismissed_update: None,
			show_whats_new: true,
			whats_new_seen: String::new(),
			first_start_ms: 0,
			starts: 0,
			star_asked: false,
			strip_answered_ms: 0,
			discord_shown_ms: 0,
			discord_answered_ms: 0,
			discord_next_ms: 0,
			review_shown_ms: 0,
			review_answered_ms: 0,
			review_next_ms: 0,
			quick_setup_closed: false,
			quick_setup_clicked: Vec::new(),
			tips_off: false,
			tips_done: Vec::new(),
			tips_waiting: Vec::new(),
			tip_answered_ms: 0,
			adaptive_offered: false,
			background_offered: false,
			flight_offered: false,
			background_notice_due: false,
			show_extensions: true,
			hide_shortcut_extensions: false,
			hide_shortcut_arrows: false,
			short_shortcut_names: false,
			keybindings: Default::default(),
			dialog_folders: Default::default(),
			dialog_last_folders: Default::default(),
			dialog_windows_apps: Vec::new(),
			dialog_windows_off: Vec::new(),
			window: None,
			window_display: None,
			date_format: DatePref::Application,
			startup: StartupPref::Continue,
			startup_pages: Vec::new(),
			focus_new_tab: false,
			reuse_existing_tab: false,
			new_tabs_beside: false,
			new_tab_opens: NewTabOpens::Home,
			new_tab_folder: String::new(),
			reuse_new_tab: false,
			last_tab_close: LastTabClose::Window,
			tab_close_buttons: true,
			tab_title_centered: false,
			double_click_closes_tab: false,
			close_unused_tabs_hours: 0,
			tabs_reach_top: true,
			menu_side_buttons: true,
			menu_show_all: false,
			new_tab_address: false,
			backspace_to_parent: false,
			drive_menu_on_path_click: false,
			this_pc_opens_home: true,
			tc_keys: false,
			tc_arrows_unmark: false,
			tc_confirm_ops: false,
			ctrl_number_tabs: true,
			ctrl_9_last_tab: true,
			pages_in_new_tab: false,
			item_hover_details: true,
			launch_in_new_window: false,
			reuse_window_on_launch: false,
			sessions_in_this_window: false,
			dual_pane_new_tabs: false,
			reveal_single_pane: false,
			dual_pane_close: DualPaneClose::Right,
			dual_pane_vertical: true,
			dual_pane_paths: true,
			pane_nav_buttons: false,
			dual_pane_tab_titles: false,
			dual_pane_tab_card: false,
			dual_pane_split: 0.5,
			menu: MenuPrefs::default(),
			convert_defaults: Default::default(),
			smooth_scroll: true,
			show_scrollbar: true,
			scrollbar_always: false,
			icon_theme: IconThemePref::Windows,
			icon_theme_pack: String::new(),
			animations: AnimPref::System,
			selection_fade_ms: default_selection_fade_ms(),
			folder_animations: FolderAnimPref::Off,
			folder_animations_on_tabs: true,
			windows_file_explorer_theme: false,
			menu_material: MenuMaterial::default(),
			compact_window: false,
			explorer_metrics: false,
			compact_menus: false,
			commandbar_over_list: false,
			commandbar_on_home: false,
			commandbar_on_home_explorer_look: true,
			picker_search_everywhere: false,
			command_bar_height: 0,
			compact_items: false,
			alternating_rows: false,
			grid_lines: GridLines::Off,
			size_column_unit: SizeUnit::Auto,
			selection_accent: 0,
			scroll_past_end: false,
			heatmap: false,
			heatmap_style: HeatStyle::Row,
			tile_name_lines: 2,
			tile_size_line: false,
			grid_fill_width: false,
			video_badge: true,
			video_badge_corner: false,
			thumb_app_badge: false,
			thumb_sharp_pixels: false,
			tile_flip: false,
			sound_waves: false,
			sound_hover_play: false,
			props_size: None,
			app_icon: None,
			backdrop: BackdropPref::Mica,
			solid_cleartype: false,
			tint: None,
			background_image: None,
			background_opacity: 0.2,
			hg_frost: HG_DEFAULT[0],
			hg_tint: HG_DEFAULT[1],
			hg_refraction: HG_DEFAULT[2],
			hg_flat_maximized: false,
			hg_saturation: HG_DEFAULT[3],
			hg_surface: HG_DEFAULT[4],
			hg_freeze_behind: false,
			cursor_blur: false,
			cursor_blur_opacity: fw_win::cursor_blur::Params::default().opacity,
			cursor_blur_length: fw_win::cursor_blur::Params::default().length,
			cursor_blur_speed: fw_win::cursor_blur::Params::default().min_speed,
			cursor_blur_hide: fw_win::cursor_blur::Params::default().hide,
			cursor_shake: false,
			font: None,
			text_percent: 100,
			seasonal_decor: false,
			seasonal_decor_no_dock: false,
			seasonal_desktop_snow: false,
			seasonal_snow_density: SnowDensity::Normal,
			seasonal_snow_amount: SnowConfig::default().amount,
			seasonal_snow_size: SnowConfig::default().size,
			seasonal_snow_speed: SnowConfig::default().speed,
			seasonal_snow_sway: SnowConfig::default().sway,
			seasonal_snow_smooth: false,
			seasonal_notice: String::new(),
			seasonal_strip_seen: String::new(),
			seasonal_reset_done: false,
			show_toolbar: true,
			show_statusbar: true,
			hide_app_name_in_title: false,
			statusbar_media_duration: false,
			sync_layout: false,
			default_sort: fw_core::SortKey::Name,
			default_sort_desc: false,
			default_sort_then: Vec::new(),
			default_group: "none".into(),
			remember_folded_groups: false,
			name_column_fills: false,
			folders_first: true,
			folders_first_by_name_only: false,
			files_first: false,
			folders_follow_sort: false,
			columns: ColumnPrefs::default(),
			show_system_files: false,
			show_dot_files: true,
			hide_names: false,
			hide_name_list: String::new(),
			show_thumbnails: true,
			list_thumbnails: true,
			hide_folder_thumbnails: false,
			windows_placeholder_icons: PlaceholderIconsPref::Off,
			windows_preview_icons: None,
			bookmarks_bar: false,
			bookmarks_live_drag: true,
			bookmarks_bar_tab_height: false,
			show_overlays: true,
			show_checkboxes: false,
			state_api: false,
			single_click: ClickPref::Never,
			open_folders_in_new_tab: false,
			bookmarks_in_new_tab: false,
			sidebar_in_new_tab: false,
			confirm_delete: DeletePref::PermanentOnly,
			delete_to_bin: true,
			warn_extension_change: true,
			fix_name_characters: true,
			rename_several_in_place: false,
			rename_several_select_all: false,
			same_name_number: SameNameNumber::Spaced,
			rename_new_item: true,
			rename_arrows: false,
			select_on_hover: false,
			tabs_fit_names: false,
			inactive_tab_style: InactiveTabStyle::Off,
			vertical_tabs: false,
			vertical_tabs_width: 200.0,
			vertical_tabs_collapsed: false,
			list_columns_first: false,
			column_view_start_at_folder: false,
			column_view_keep_open: false,
			list_item_width: 1,
			ctrl_wheel_layouts: false,
			ctrl_wheel_scrolls: false,
			pinch_zoom: false,
			swipe_history: false,
			recent_arrivals: true,
			tab_shows_path: false,
			catch_explorer_windows: false,
			theme_folder: String::new(),
			file_type_colors: false,
			theme_empty_folder_icon: false,
			before_bundle: None,
			tab_terminal_button: true,
			preview_details: true,
			preview_folder_contents: false,
			preview_autoplay_video: false,
			preview_narrow_mode: NarrowPreviewMode::Hide,
			renderer: RendererPref::Auto,
			type_to_filter: false,
			filter_arrow_navigation: false,
			type_to_search: false,
			ctrl_double_new_tab: false,
			double_click_up: true,
			middle_click_up: false,
			parent_row: false,
			row_selection_box: true,
			details_box_in_columns: false,
			details_name_only: false,
			select_previous_on_up: true,
			decimal_sizes: false,
			binary_prefixes: false,
			calculate_folder_sizes: false,
			search_as_you_type: false,
			home_as_this_pc: false,
			disk_list_width: 430.,
			folder_sizes_button: false,
			preview_folder_size_on_request: false,
			preview_compare: false,
			preview_pdf_own: cfg!(target_os = "linux"),
			folder_sizes_on_network: true,
			folder_sizes_everything: false,
			duplicates_min_mb: 1,
			folder_size_on_disk: false,
			folder_size_on_hover: false,
			fast_file_ops: true,
			copy_disk_kinds: Default::default(),
			fast_recycle: true,
			copy_verify: CopyVerify::Off,
			conflict_primary: ConflictPrimary::KeepBoth,
			conflict_in_dialog: false,
			paste_image_format: PasteImageFormat::Png,
			wsl_drop_zone: false,
			copy_speed_limit: 0,
			copy_queue_one: false,
			status_clear_hours: 0,
			transfer_progress: TransferProgress::StatusBar,
			thumb_cache_mb: None,
			thumb_disk_cache: true,
			thumb_disk_mb: None,
			show_libraries: false,
			sidebar_user_folders: false,
			sidebar_recent: 0,
			hd_pinned_top: false,
			hd_own_window: false,
			hd_torrent_notices: true,
			hd_downloads_in_tab: false,
			hyperdrive_enabled: false,
			hyperdrive_letters: Default::default(),
			sidebar_bin_in_list: false,
			sidebar_recycle_place: SidebarRecyclePlace::Bottom,
			recycle_pin_position: None,
			addons_auto_update: false,
			addons_in_start: true,
			sidebar_drive_space: false,
			sidebar_drive_bars: true,
			sidebar_drive_free: false,
			sidebar_eject_button: true,
			sidebar_network_drives_apart: false,
			sidebar_tree: false,
			sidebar_tree_follow: true,
			address_commands: true,
			address_real_names: false,
			browse_archives: true,
			extract_on_open: false,
			archive_remember_passwords: true,
			quick_compress: QuickCompress::Zip,
			archive_choices: ArchiveChoices::default(),
			quick_extract: QuickExtract::Named,
			extract_taken: ExtractTaken::Ask,
			plain_drag: PlainDrag::Auto,
			spring_folders: false,
			own_thumbnails: true,
			archives_open_in: ArchiveOpen::Here,
			open_after_extract: false,
			recycle_after_extract: false,
			search_index: true,
			name_index: true,
			index_excluded: Vec::new(),
			index_let_in: Vec::new(),
			history_excluded: Vec::new(),
			index_hard_drives: false,
			index_drives: Vec::new(),
			index_clouds: Vec::new(),
			ide_button: IdePref::GitRepos,
			ide_path: String::new(),
			terminal_path: String::new(),
			terminal_profile: String::new(),
			terminal_arguments: String::new(),
			text_editor_path: String::new(),
			git_path: String::new(),
			git_integration: true,
			docx_template: String::new(),
			show_flatten: false,
			space_quicklook: false,
			quicklook_path: String::new(),
			space_seer: false,
			look_pictures_open: false,
			directlook_enabled: true,
			quick_search: true,
			quick_search_keys: "alt-space".into(),
			web_search: WebSearch::Google,
			quick_search_bookmarks: true,
			quick_search_file_limit: crate::DEFAULT_FILE_RESULT_LIMIT,
			quick_search_recent: true,
			quick_search_win_key: false,
			quick_search_bar: false,
			quick_search_allow_fullscreen: false,
			quick_search_bar_moved: None,
			palette_folder_history: true,
			tab_focus_cycle: false,
			emoji_panel: false,
			emoji_panel_stay_open: false,
			usb_stop_hotkey: false,
			usb_stop_hotkey_keys: String::new(),
			dock_enabled: false,
			dock_reserve: true,
			dock_maximized_backdrop: DockMaximizedBackdrop::Off,
			dock_backdrop_always: false,
			dock_unified: false,
			dock_backdrop_hide_maximized: false,
			dock_bar_app_theme: false,
			dock_position: DockPosition::Bottom,
			dock_weather_city: String::new(),
			dock_weather_location: false,
			dock_weather_fahrenheit: false,
			dock_own_start: true,
			dock_start_icon: String::new(),
			dock_own_control_centre: true,
			dock_monitor_brightness: true,
			dock_volume_preview_sound: false,
			dock_volume_mixer: false,
			dock_volume_right_click_menu: false,
			dock_cc_windows_button: false,
			dock_cc_hidden: Vec::new(),
			dock_own_calendar: true,
			dock_calendar_weeks: false,
			dock_own_notifications: true,
			dock_status_order: Vec::new(),
			dock_status_hidden: Vec::new(),
			dock_language_hint: false,
			dock_side_tall: false,
			dock_merge_left: false,
			dock_side_same: true,
			dock_side_size: 100,
			dock_other_same: true,
			dock_other_size: 100,
			dock_autohide: false,
			dock_autohide_windows: false,
			dock_autohide_search: false,
			dock_autohide_delay: 9,
			dock_autohide_slide: true,
			dock_start_main_only: false,
			dock_start_logo_round: false,
			dock_calendar_url: String::new(),
			dock_reveal_delay: 0,
			dock_opaque: false,
			dock_opacity: None,
			dock_adaptive_tone: false,
			dock_icon_shadow: false,
			dock_performance: false,
			dock_show_desktop: false,
			dock_hypertask: false,
			dock_task_manager_program: String::new(),
			hypertask_key: false,
			hypersnip_snip: true,
			dock_clock_seconds: false,
			dock_clock_hide_date: false,
			dock_battery_level: false,
			dock_battery_block: false,
			dock_network_speed: false,
			dock_labels: false,
			dock_text_color: String::new(),
			dock_pins_left: false,
			dock_apps_left: false,
			dock_left_centre: false,
			dock_left_centre_space: fw_win::dock::layout::LEFT_CENTRE_SPACE as u8,
			dock_hide_places: false,
			dock_hide_recycle_bin: false,
			dock_hide_downloads: false,
			dock_show_task_manager: false,
			dock_running_divider: false,
			dock_recent_apps: false,
			dock_switcher_hover_selects: false,
			dock_switcher_leave_grave: false,
			dock_leave_win_shift_s: false,
			dock_leave_win_v: false,
			dock_leave_digits: false,
			dock_switcher_glass: true,
			dock_app_badges: false,
			dock_attention_bounce: false,
			dock_ignore_attention: false,
			dock_lively: false,
			dock_animation_speed: 100,
			dock_lock_icons: false,
			dock_corner_radius: 24,
			dock_edge_gap: 4,
			dock_icon_gap: 10,
			dock_preview_size: 100,
			dock_preview_near: false,
			dock_ignored_apps: String::new(),
			dock_fullscreen_ignored_apps: String::new(),
			dock_search: DockSearch::Field,
			dock_search_hypersearch: false,
			dock_win_search: false,
			shell_clip_panel: false,
			dock_tray_compact: false,
			dock_tray_two_rows: false,
			dock_tray_all_icons: false,
			dock_scroll_volume: true,
			dock_scroll_volume_overall: false,
			dock_scroll_volume_step: 0,
			dock_magnify: DockMagnify::Full,
			dock_hover_previews: true,
			dock_hyperisland: false,
			dock_hyperisland_lock_keys: false,
			dock_hyperisland_hide_music_fullscreen: false,
			dock_preview_middle_close: false,
			dock_middle_click_end_task: false,
			dock_middle_click_close: false,
			dock_app_menu: true,
			dock_app_menu_hidden: Vec::new(),
			dock_gap_menu: false,
			dock_thin_when_maximized: true,
			dock_keep_thin_on_hover: false,
			dock_thin_when_idle: false,
			dock_middle_low: false,
			dock_compact_when_thin: false,
			dock_window_titles: false,
			dock_window_title_size: DOCK_WINDOW_TITLE_SIZE,
			dock_start_recommended: true,
			dock_power_skip_confirmation: false,
			dock_start_app_overview: false,
			dock_start_grow: true,
			dock_start_size: 100,
			dock_size: Default::default(),
			dock_all_monitors: true,
			dock_apps_where: DockAppsWhere::All,
			dock_pins_main_only: false,
			dock_places_main_only: false,
			dock_open_on_clicked_monitor: false,
			dock_all_desktops: false,
			shell_desktop_cover: true,
			shell_win_key: true,
			shell_own_switcher: true,
			shell_tray_host: true,
			shell_hide_taskbar: true,
			shell_taskbar_fully_hidden: false,
			shell_volume_keys: true,
			dock_minimize_flight: true,
			snip_autosave: false,
			snip_sound: true,
			dock_one_switch: false,
			parts_unnamed_in_old_file: Vec::new(),
			desktop_icon_this_pc: Default::default(),
			desktop_icon_user_files: Default::default(),
			desktop_icon_network: Default::default(),
			desktop_icon_recycle_bin: Default::default(),
			desktop_icon_control_panel: Default::default(),
			desktop_show_icons: Default::default(),
			desktop_corner_radius: 0,
			desktop_live_wallpaper: false,
			desktop_hide_arrows: false,
			live_wallpaper_offered: false,
			live_wallpaper_notice_due: false,
			desktop_copy_windows: false,
			ferry_enabled: false,
			ferry_visibility: FerryVisibility::Trusted,
			ferry_name: String::new(),
			ferry_inbox: String::new(),
			hd_downloads: String::new(),
			ferry_auto_accept_trusted: true,
			settings_recent: Vec::new(),
			settings_page: String::new(),
		}
	}
}

impl Global for Settings {}

pub const HG_DEFAULT: [u8; 5] = [52, 50, 67, 62, 50];

pub static THEME: AtomicU8 = AtomicU8::new(0);
pub static WINDOWS_FILE_EXPLORER_THEME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static SHORTCUT_ARROWS_HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static SHORT_SHORTCUT_NAMES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn shortcut_arrows_hidden() -> bool {
	SHORTCUT_ARROWS_HIDDEN.load(Ordering::Relaxed)
}
pub static COMPACT_WINDOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static COMPACT_ITEMS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static ICON_THEME: AtomicU8 = AtomicU8::new(0);
pub static ICON_PACK: std::sync::OnceLock<parking_lot::RwLock<String>> = std::sync::OnceLock::new();
pub static HG_SURFACE: AtomicU8 = AtomicU8::new(HG_DEFAULT[4]);
pub static SOLID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static BACKDROP_KIND: AtomicU8 = AtomicU8::new(0);

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn backdrop_kind() -> BackdropPref {
	match BACKDROP_KIND.load(Ordering::Relaxed) {
		1 => BackdropPref::MicaAlt,
		2 => BackdropPref::Acrylic,
		3 => BackdropPref::Solid,
		4 if glass_gpu() => BackdropPref::Glass,
		4 => BackdropPref::Acrylic,
		_ => BackdropPref::Mica,
	}
}
pub static HOME_RECENT_OWN_MENU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static WINDOWS_PLACEHOLDER_ICONS: AtomicU8 = AtomicU8::new(0);
pub static SOLID_CLEARTYPE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static EXPLORER_METRICS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static COMPACT_MENUS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static DOCK_ON_RIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn dock_on_right() -> bool {
	DOCK_ON_RIGHT.load(Ordering::Relaxed)
}
pub static COMMAND_BAR_HEIGHT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub static TEXT_PERCENT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(100);
pub static MAIN_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub static ANIM: AtomicU8 = AtomicU8::new(0);
pub static FOLDER_ANIM: AtomicU8 = AtomicU8::new(0);

pub static DOCK_HYPERTASK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn dock_hypertask() -> bool {
	DOCK_HYPERTASK.load(Ordering::Relaxed)
}

pub static TASK_MANAGER_PROGRAM: parking_lot::RwLock<String> = parking_lot::RwLock::new(String::new());

pub fn task_manager_program() -> Option<std::path::PathBuf> {

	let Path = TASK_MANAGER_PROGRAM.read();
	let Path = Path.trim();
	(!Path.is_empty()).then(|| Path.into())

}

pub fn other_task_manager() -> bool {
	dock_hypertask() || task_manager_program().is_some()
}

pub static SCROLLBAR_ALWAYS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn animations() -> bool {
	match ANIM.load(Ordering::Relaxed) {
		X if X == AnimPref::On as u8 => true,
		X if X == AnimPref::Off as u8 => false,
		_ => fw_win::sysparams::client_area_animation(),
	}
}

pub fn folder_animations() -> FolderAnimPref {

	if !animations() {
		return FolderAnimPref::Off;
	}
	FolderAnimPref::from_u8(FOLDER_ANIM.load(Ordering::Relaxed))

}

pub fn home_recent_own_menu() -> bool {
	HOME_RECENT_OWN_MENU.load(Ordering::Relaxed)
}

pub fn windows_placeholder_icons() -> PlaceholderIconsPref {
	PlaceholderIconsPref::from_u8(WINDOWS_PLACEHOLDER_ICONS.load(Ordering::Relaxed))
}

pub fn windows_placeholder_icons_for(IsDir: bool) -> bool {
	windows_placeholder_icons().applies(IsDir)
}

pub fn solid_cleartype() -> bool {
	SOLID_CLEARTYPE.load(Ordering::Relaxed)
}

pub fn explorer_metrics() -> bool {
	EXPLORER_METRICS.load(Ordering::Relaxed)
}

pub fn list_text_px(window: &Window) -> Pixels {
	if explorer_metrics() { px(12.) } else { px(f32::from(window.rem_size()) * 0.875) }
}

pub fn compact_menus() -> bool {
	COMPACT_MENUS.load(Ordering::Relaxed)
}

pub fn text_rem() -> f32 {
	rem_for(TEXT_PERCENT.load(Ordering::Relaxed))
}

pub fn text_scale() -> f32 {
	text_rem() / 16.0
}

pub fn command_bar_height() -> u8 {
	COMMAND_BAR_HEIGHT.load(Ordering::Relaxed)
}

pub fn solid_backdrop() -> bool {
	SOLID.load(Ordering::Relaxed) || (!materials_available() && !MAIN_ONLY.load(Ordering::Relaxed))
}

pub fn main_window_only(B: BackdropPref) -> bool {
	matches!(B, BackdropPref::Acrylic | BackdropPref::Glass)
}

pub fn materials_available() -> bool {

	static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*V.get_or_init(|| std::env::var_os("FOLDWICK_NO_BACKDROP").is_none() && fw_win::osver::system_backdrops())

}

pub fn glass_available() -> bool {

	static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*V.get_or_init(|| glass_available_for(std::env::var_os("FOLDWICK_NO_BACKDROP").is_some())) && glass_gpu()

}

static GLASS_CPU_RENDERER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static GLASS_NO_DEVICE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn glass_gpu() -> bool {
	!GLASS_CPU_RENDERER.load(Ordering::Relaxed) && !GLASS_NO_DEVICE.load(Ordering::Relaxed)
}

pub fn set_glass_cpu_renderer(On: bool) {
	GLASS_CPU_RENDERER.store(On, Ordering::Relaxed);
}

pub fn set_glass_no_device(On: bool) {
	GLASS_NO_DEVICE.store(On, Ordering::Relaxed);
}

pub fn glass_gpu_block() -> Option<bool> {
	if GLASS_CPU_RENDERER.load(Ordering::Relaxed) {
		Some(true)
	} else if GLASS_NO_DEVICE.load(Ordering::Relaxed) {
		Some(false)
	} else {
		None
	}
}

pub fn glass_available_for(NoBackdropEnv: bool) -> bool {
	!NoBackdropEnv
}

pub fn hg_surface() -> u8 {
	HG_SURFACE.load(Ordering::Relaxed)
}

pub fn theme_override() -> ThemePref {
	match THEME.load(Ordering::Relaxed) {
		1 => ThemePref::Light,
		2 => ThemePref::Dark,
		3 => ThemePref::Black,
		_ => ThemePref::System,
	}
}

pub fn compact_window() -> bool {
	COMPACT_WINDOW.load(Ordering::Relaxed)
}

pub fn tile_name_lines() -> u8 {
	TILE_NAME_LINES.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn tile_size_line() -> bool {
	TILE_SIZE_LINE.load(std::sync::atomic::Ordering::Relaxed)
}

pub static TILE_SIZE_LINE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub static TILE_NAME_LINES: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(2);

pub fn compact_items() -> bool {
	COMPACT_ITEMS.load(Ordering::Relaxed)
}

pub fn windows_file_explorer_theme() -> bool {
	WINDOWS_FILE_EXPLORER_THEME.load(Ordering::Relaxed)
}

pub static EFFECTIVE_DARK: OnceLock<std::sync::atomic::AtomicBool> = OnceLock::new();

pub fn effective_dark() -> bool {
	EFFECTIVE_DARK.get_or_init(|| std::sync::atomic::AtomicBool::new(compute_effective_dark())).load(Ordering::Relaxed)
}

pub fn compute_effective_dark() -> bool {
	match theme_override() {
		ThemePref::Light => false,
		ThemePref::Dark | ThemePref::Black => true,
		ThemePref::System => fw_win::accent::system_is_dark(),
	}
}

pub fn system_dark_changed(Dark: bool) -> bool {

	static LAST: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
	LAST.swap(if Dark { 2 } else { 1 }, Ordering::Relaxed) != if Dark { 2 } else { 1 }

}

pub fn system_appearance_changed(Dark: bool) {
	if theme_override() == ThemePref::System {
		set_effective_dark(Dark);
	}
}

pub fn set_effective_dark(Dark: bool) {
	EFFECTIVE_DARK.get_or_init(|| std::sync::atomic::AtomicBool::new(Dark)).store(Dark, Ordering::Relaxed);
}

pub fn icon_theme() -> IconThemePref {
	match ICON_THEME.load(Ordering::Relaxed) {
		2 => IconThemePref::Freedesktop,
		_ => IconThemePref::Windows,
	}
}

pub fn icon_theme_pack() -> String {
	ICON_PACK.get_or_init(|| parking_lot::RwLock::new(String::new())).read().clone()
}

pub fn path() -> Option<PathBuf> {
	app_dir().map(|D| D.join("settings.toml"))
}

pub enum FileRead {
	Missing,
	Bad,
	Read(Box<Settings>),
}

pub const DEFAULT_SIDEBAR_WIDTH: f32 = 232.;
pub const DEFAULT_EXPLORER_SIDEBAR_WIDTH: f32 = 366.;

impl Settings {
	pub fn dock_hover(&self) -> DockMagnify {
		match self.dock_magnify {
			DockMagnify::Subtle | DockMagnify::Full if self.dock_performance => DockMagnify::Highlight,
			Chosen => Chosen,
		}
	}

	pub fn quick_search_file_limit(&self) -> usize {
		self.quick_search_file_limit.clamp(1, crate::MAX_FILE_RESULT_LIMIT)
	}

	pub fn thumbnails_for(&self, IsDir: bool) -> bool {
		self.show_thumbnails && !(IsDir && self.hide_folder_thumbnails)
	}

	pub fn sidebar_section_folded(&self, Key: &str) -> bool {
		self.sidebar_folded.iter().any(|K| K == Key)
	}

	pub fn toggle_sidebar_section(&mut self, Key: &str) {
		if self.sidebar_section_folded(Key) {
			self.sidebar_folded.retain(|K| K != Key);
		} else {
			self.sidebar_folded.push(Key.to_string());
		}
	}

	pub fn sidebar_width_for_explorer_look(&self) -> f32 {
		self.explorer_sidebar_width.unwrap_or_else(|| {
			if self.sidebar_width == DEFAULT_SIDEBAR_WIDTH {
				DEFAULT_EXPLORER_SIDEBAR_WIDTH
			} else {
				self.sidebar_width
			}
		})
	}

	pub fn read_file(SetAsideBad: bool) -> FileRead {

		let Some(P) = path() else { return FileRead::Missing };
		Self::read_file_at(&P, SetAsideBad, std::time::Duration::from_secs(if SetAsideBad { 2 } else { 0 }))

	}

	fn read_file_at(P: &std::path::Path, SetAsideBad: bool, Patience: std::time::Duration) -> FileRead {

		let Began = std::time::Instant::now();
		let Text = loop {
			match fw_core::read_config(P) {
				Ok(T) => break T,
				Err(E) if E.kind() == std::io::ErrorKind::NotFound => return FileRead::Missing,
				Err(E) if E.kind() == std::io::ErrorKind::InvalidData => {
					log::warn!("settings: {E}");
					if SetAsideBad {
						fw_core::backup_corrupt(P);
					}
					return FileRead::Bad;
				}
				Err(_) if Began.elapsed() < Patience => {}
				Err(E) => {
					log::warn!("settings: the file cannot be read now ({E}); it is left as it is");
					return FileRead::Bad;
				}
			}
		};
		match Self::parse_lenient(Text.trim_start_matches('\u{feff}')) {
			Ok(S) => FileRead::Read(Box::new(S)),
			Err(E) => {
				log::warn!("settings: {E}");
				if SetAsideBad {
					fw_core::backup_corrupt(P);
				}
				FileRead::Bad
			}
		}

	}

	pub fn load_raw() -> Self {

		let mut S = match Self::read_file(true) {
			FileRead::Read(S) => *S,
			FileRead::Missing | FileRead::Bad => Settings::default(),
		};
		*BASELINE.lock() = toml::Table::try_from(&S).ok();
		S.migrate();
		S

	}

	pub fn load_readonly() -> Option<Self> {
		Self::load_followed_with(false).map(|(S, _)| S)
	}

	pub fn dismissed_update_only() -> Option<String> {

		let Text = fw_core::read_config(&path()?).ok()?;
		let Table: toml::Table = toml::from_str(Text.trim_start_matches('\u{feff}')).ok()?;
		Table.get("dismissed_update")?.as_str().map(str::to_string)

	}

	pub fn load_followed() -> Option<(Self, toml::Table)> {
		Self::load_followed_with(true)
	}

	pub fn load_followed_with(WantFile: bool) -> Option<(Self, toml::Table)> {

		let mut S = match Self::read_file(false) {
			FileRead::Read(S) => *S,
			FileRead::Missing => Settings::default(),
			FileRead::Bad => return None,
		};
		let File = if WantFile { toml::Table::try_from(&S).unwrap_or_default() } else { toml::Table::new() };
		S.migrate();
		Some((S, File))

	}

	pub fn follow_file(File: toml::Table) {
		crate::merge::follow(&BASELINE, File);
	}

	pub fn backdrop_in_use(&self) -> BackdropPref {

		let Chosen = if self.backdrop == BackdropPref::Glass && !glass_gpu() { BackdropPref::Acrylic } else { self.backdrop };
		if materials_available() || main_window_only(Chosen) { Chosen } else { BackdropPref::Solid }

	}

	pub fn migrate(&mut self) {

		if !self.restore_session && self.startup == StartupPref::Continue {
			self.startup = StartupPref::NewTab;
			self.restore_session = true;
		}
		if self.dock_hide_places {
			if !self.dock_hide_recycle_bin && !self.dock_hide_downloads {
				self.dock_hide_recycle_bin = true;
				self.dock_hide_downloads = true;
			}
			self.dock_hide_places = false;
		}
		if self.sidebar_bin_in_list {
			if self.sidebar_recycle_place == SidebarRecyclePlace::Bottom {
				self.sidebar_recycle_place = SidebarRecyclePlace::List;
			}
			self.sidebar_bin_in_list = false;
		}
		if !self.sidebar_devices_split {
			let Hides = |Key: &str| self.sidebar_hidden.iter().any(|H| H == Key);
			if Hides("drives") && !Hides("devices") {
				self.sidebar_hidden.push("devices".into());
			}
			self.sidebar_devices_split = true;
		}
		if !self.adaptive_offered {
			if self.default_view == DefaultView::Details {
				self.default_view = DefaultView::Adaptive;
			}
			self.adaptive_offered = true;
		}
		if !self.background_offered {
			if !self.run_in_background && background_off_is_old_default(self.first_start_ms, &self.tips_done) {
				self.run_in_background = true;
				self.background_notice_due = true;
			}
			self.background_offered = true;
		}
		if !self.flight_offered {
			if !self.dock_minimize_flight && flight_off_is_old_default(self.first_start_ms) {
				self.dock_minimize_flight = true;
			}
			self.flight_offered = true;
		}
		if !self.dock_one_switch {
			for Field in std::mem::take(&mut self.parts_unnamed_in_old_file) {
				if let Some(Part) = crate::dock_parts::Part::from_field(&Field) {
					Part.set_own_value(self, false);
				}
			}
			self.dock_one_switch = true;
		}
		self.parts_unnamed_in_old_file.clear();
		if !self.seasonal_reset_done {
			self.seasonal_decor = false;
			self.seasonal_reset_done = true;
		}
		if self.seasonal_snow_density != SnowDensity::Normal {
			if self.seasonal_snow_amount == SnowConfig::default().amount {
				self.seasonal_snow_amount = self.seasonal_snow_density.flakes();
			}
			self.seasonal_snow_density = SnowDensity::Normal;
		}

	}

	pub fn snow(&self) -> SnowConfig {
		SnowConfig {
			amount: self.seasonal_snow_amount,
			size: self.seasonal_snow_size,
			speed: self.seasonal_snow_speed,
			sway: self.seasonal_snow_sway,
		}
		.clamped()
	}

	pub fn parse_lenient(Text: &str) -> Result<Settings, toml::de::Error> {

		let Table: toml::Table = toml::from_str(Text)?;
		let Unnamed: Vec<String> = if matches!(Table.get("dock_enabled"), Some(toml::Value::Boolean(true))) && !Table.contains_key("dock_one_switch") {
			crate::dock_parts::Part::ALL.iter().map(|P| P.field()).filter(|F| !Table.contains_key(*F)).map(str::to_string).collect()
		} else {
			Vec::new()
		};
		let mut Base = toml::Table::try_from(Settings::default()).unwrap_or_default();
		{
			let mut Whole = Base.clone();
			for (K, v) in &Table {
				Whole.insert(K.clone(), v.clone());
			}
			if let Ok(mut S) = Settings::deserialize(toml::Value::Table(Whole)) {
				S.parts_unnamed_in_old_file = Unnamed;
				return Ok(S);
			}
		}
		for (K, v) in Table {
			let mut Trial = Base.clone();
			Trial.insert(K.clone(), v);
			if Settings::deserialize(toml::Value::Table(Trial.clone())).is_ok() {
				Base = Trial;
			} else {
				log::warn!("settings: ignoring invalid value for '{K}'");
				if crate::dock_parts::Part::from_field(&K).is_some() {
					Base.insert(K, toml::Value::Boolean(false));
				}
			}
		}
		let mut S = Settings::deserialize(toml::Value::Table(Base)).unwrap_or_default();
		S.parts_unnamed_in_old_file = Unnamed;
		Ok(S)

	}

	#[doc(hidden)]
	pub fn parse_migrated(Text: &str) -> Result<Settings, toml::de::Error> {

		let mut S = Self::parse_lenient(Text)?;
		S.migrate();
		Ok(S)

	}

	pub fn hyperglass_look(&self) -> fw_win::glass::LookParams {
		fw_win::glass::LookParams {
			frost: f32::from(self.hg_frost.min(100)),
			tint: f32::from(self.hg_tint.min(100)),
			refraction: f32::from(self.hg_refraction.min(100)),
			saturation: f32::from(self.hg_saturation.min(100)),
		}
	}

	pub fn reset_hyperglass(&mut self) {
		[self.hg_frost, self.hg_tint, self.hg_refraction, self.hg_saturation, self.hg_surface] = HG_DEFAULT;
	}

	pub fn effective_windows_preview_icons(&self) -> PlaceholderIconsPref {
		self.windows_preview_icons.unwrap_or(self.windows_placeholder_icons)
	}

	pub fn set_dock_backdrop_always(&mut self, On: bool) {

		self.dock_backdrop_always = On;
		if On && !self.dock_maximized_backdrop.is_on() {
			self.dock_maximized_backdrop = DockMaximizedBackdrop::MergeBar;
		}

	}

	pub fn set_dock_maximized_backdrop(&mut self, Mode: DockMaximizedBackdrop) {
		if Mode.allowed_when_always(self.dock_backdrop_always) {
			self.dock_maximized_backdrop = Mode;
		}
	}

	pub fn parse_lenient_pub(Text: &str) -> Result<Settings, toml::de::Error> {
		Self::parse_lenient(Text)
	}

	pub fn choose_terminal(&mut self, Program: String) {

		self.terminal_path = Program;
		self.terminal_profile.clear();
		self.terminal_arguments.clear();

	}

	pub fn save(&self) {

		static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
		let _one = LOCK.lock();
		let Some(P) = path() else { return };
		let Mine = match toml::Table::try_from(self) {
			Ok(T) => T,
			Err(E) => {
				log::warn!("settings save: {E}");
				return;
			}
		};
		crate::merge::save_tracked(&BASELINE, &P, Mine, || toml::Table::try_from(Settings::default()).unwrap_or_default());

	}
}

pub const BACKGROUND_DEFAULT_SINCE_MS: i64 = 1_796_923_978_000;

pub fn background_off_is_old_default(FirstStartMs: i64, TipsDone: &[String]) -> bool {
	FirstStartMs > 0 && FirstStartMs < BACKGROUND_DEFAULT_SINCE_MS && !TipsDone.iter().any(|T| T == "background")
}

pub const FLIGHT_DEFAULT_SINCE_MS: i64 = 1_797_698_965_000;

pub fn flight_off_is_old_default(FirstStartMs: i64) -> bool {
	FirstStartMs > 0 && FirstStartMs < FLIGHT_DEFAULT_SINCE_MS
}

pub static BASELINE: crate::merge::BaselineCell = parking_lot::Mutex::new(None);

pub fn local_data_dir() -> Option<std::path::PathBuf> {

	if let Some(D) = std::env::var_os("FOLDWICK_CONFIG_DIR").filter(|D| !D.is_empty()) {
		return Some(std::path::PathBuf::from(D));
	}
	if let Some(D) = fw_win::portable::data_dir() {
		return Some(D);
	}
	dirs::data_local_dir().map(|D| D.join("foldwick"))

}

pub fn app_dir() -> Option<std::path::PathBuf> {

	if let Some(D) = std::env::var_os("FOLDWICK_CONFIG_DIR").filter(|D| !D.is_empty()) {
		return Some(std::path::PathBuf::from(D));
	}
	if let Some(D) = fw_win::portable::data_dir() {
		return Some(D);
	}
	dirs::config_dir().map(|D| D.join("foldwick"))

}

#[cfg(all(test, windows))]
mod locked_file_tests {
	use super::{FileRead, Settings};
	use std::os::windows::fs::OpenOptionsExt;
	use std::time::Duration;

	#[test]
	fn a_held_settings_file_is_waited_for_and_never_moved_aside() {

		let D = std::env::temp_dir().join(format!("fw-settings-held-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		let P = D.join("settings.toml");
		std::fs::write(&P, "sidebar_width = 311.0\n").unwrap();
		let Hold = || std::fs::OpenOptions::new().read(true).share_mode(4).open(&P).unwrap();

		let Held = Hold();
		assert!(matches!(Settings::read_file_at(&P, true, Duration::ZERO), FileRead::Bad));
		assert!(P.exists(), "moved aside");
		drop(Held);

		let Held = Hold();
		let LetGo = std::thread::spawn(move || {
			std::thread::sleep(Duration::from_millis(500));
			drop(Held);
		});
		let FileRead::Read(S) = Settings::read_file_at(&P, true, Duration::from_secs(20)) else { panic!("not waited for") };
		assert_eq!(S.sidebar_width, 311.0);
		LetGo.join().unwrap();

		std::fs::write(&P, [0xff, 0xfe, 0x00]).unwrap();
		assert!(matches!(Settings::read_file_at(&P, true, Duration::ZERO), FileRead::Bad));
		assert!(!P.exists());
		let _ = std::fs::remove_dir_all(&D);

	}
}

#[cfg(test)]
mod thumbnail_tests {
	use super::Settings;

	#[test]
	fn folders_can_keep_their_plain_icon_while_files_show_pictures() {

		let mut S = Settings::default();
		assert!(S.thumbnails_for(true) && S.thumbnails_for(false), "as before the setting: a folder shows what is in it");
		S.hide_folder_thumbnails = true;
		assert!(!S.thumbnails_for(true) && S.thumbnails_for(false));
		S.show_thumbnails = false;
		assert!(!S.thumbnails_for(true) && !S.thumbnails_for(false));
		S.hide_folder_thumbnails = false;
		assert!(!S.thumbnails_for(true) && !S.thumbnails_for(false));

	}
}

#[cfg(test)]
mod history_excluded_tests {
	use super::Settings;

	#[test]
	fn the_folders_left_out_of_the_history_survive_a_save() {

		assert!(Settings::default().history_excluded.is_empty());
		assert!(Settings::parse_lenient("name_index = true\n").unwrap().history_excluded.is_empty());
		let S = Settings { history_excluded: vec![r"C:\Secret".into(), r"\\server\share".into()], ..Default::default() };
		let Back = Settings::parse_lenient(&toml::to_string_pretty(&S).unwrap()).unwrap();
		assert_eq!(Back.history_excluded, S.history_excluded);
		assert!(Back.index_excluded.is_empty(), "a list of its own");

	}
}

#[cfg(test)]
mod layout_direction_tests {
	use super::{Lang, LayoutDirection, Settings};

	#[test]
	fn the_layout_direction_follows_the_language_unless_chosen() {

		assert_eq!(Settings::default().layout_direction, LayoutDirection::Auto);
		let Old = Settings::parse_lenient("language = \"fa-IR\"\n").unwrap();
		assert_eq!(Old.layout_direction, LayoutDirection::Auto, "a file from before the setting: automatic");
		for (Dir, Text) in [(LayoutDirection::Auto, "auto"), (LayoutDirection::Ltr, "ltr"), (LayoutDirection::Rtl, "rtl")] {
			let S = Settings { layout_direction: Dir, ..Default::default() };
			let Saved = toml::to_string_pretty(&S).unwrap();
			assert!(Saved.contains(&format!("layout_direction = \"{Text}\"")), "{Dir:?} is written as {Text}");
			assert_eq!(Settings::parse_lenient(&Saved).unwrap().layout_direction, Dir, "{Dir:?} survives a save");
		}
		assert_eq!(Settings::parse_lenient("layout_direction = \"sideways\"\n").unwrap().layout_direction, LayoutDirection::Auto, "a wrong value: automatic");

		let RtlLangs = ["ar", "he-IL", "fa-IR"].map(Lang::from_code);
		let LtrLangs = [Lang::Tr, Lang::En, Lang::from_code("de-DE"), Lang::from_code("ja-JP")];
		for L in RtlLangs {
			assert!(L.is_rtl(), "{L:?}");
			assert!(LayoutDirection::Auto.is_rtl(L), "automatic follows {L:?}");
			assert!(!LayoutDirection::Ltr.is_rtl(L), "left to right wins over {L:?}");
			assert!(LayoutDirection::Rtl.is_rtl(L));
		}
		for L in LtrLangs {
			assert!(!LayoutDirection::Auto.is_rtl(L), "automatic follows {L:?}");
			assert!(!LayoutDirection::Ltr.is_rtl(L));
			assert!(LayoutDirection::Rtl.is_rtl(L), "right to left wins over {L:?}");
		}
		assert_eq!(LayoutDirection::Auto.is_rtl(Lang::System), Lang::System.resolve().is_rtl());
		assert!(!LayoutDirection::Ltr.is_rtl(Lang::System));
		assert!(LayoutDirection::Rtl.is_rtl(Lang::System));

	}
}

#[cfg(test)]
mod inactive_tab_style_tests {
	use super::{InactiveTabStyle, Settings};

	#[test]
	fn inactive_tab_style_defaults_off_and_round_trips() {

		assert_eq!(Settings::default().inactive_tab_style, InactiveTabStyle::Off);
		assert_eq!(Settings::parse_lenient("").unwrap().inactive_tab_style, InactiveTabStyle::Off);
		for (Style, Text) in [
			(InactiveTabStyle::Off, "off"),
			(InactiveTabStyle::Dividers, "dividers"),
			(InactiveTabStyle::ThickDividers, "thickdividers"),
			(InactiveTabStyle::Outlines, "outlines"),
			(InactiveTabStyle::Pills, "pills"),
		] {
			let S = Settings { inactive_tab_style: Style, ..Default::default() };
			let Saved = toml::to_string_pretty(&S).unwrap();
			assert!(Saved.contains(&format!("inactive_tab_style = \"{Text}\"")), "{Style:?} is written as {Text}");
			assert_eq!(Settings::parse_lenient(&Saved).unwrap().inactive_tab_style, Style, "{Style:?} survives a save");
		}
		assert_eq!(
			Settings::parse_lenient("inactive_tab_style = \"unknown\"\n").unwrap().inactive_tab_style,
			InactiveTabStyle::Off,
			"an unknown value falls back to off"
		);

	}
}

#[cfg(test)]
mod preview_pdf_tests {
	use super::Settings;

	#[test]
	fn the_preview_pane_draws_pdf_files_itself_where_there_is_no_preview_handler() {

		assert_eq!(Settings::default().preview_pdf_own, cfg!(target_os = "linux"));
		let Unsaid: Settings = toml::from_str("").unwrap();
		assert_eq!(Unsaid.preview_pdf_own, cfg!(target_os = "linux"));
		let Off: Settings = toml::from_str("preview_pdf_own = false").unwrap();
		assert!(!Off.preview_pdf_own);

	}
}

#[cfg(test)]
mod dialog_auto_jump_tests {
	use super::Settings;

	#[test]
	fn dialog_auto_jump_defaults_off_and_round_trips() {

		assert!(!Settings::default().dialog_auto_jump);
		assert!(!Settings::parse_lenient("").unwrap().dialog_auto_jump);
		let S = Settings { dialog_auto_jump: true, ..Default::default() };
		let Saved = toml::to_string_pretty(&S).unwrap();
		assert!(Settings::parse_lenient(&Saved).unwrap().dialog_auto_jump);

	}
}

#[cfg(test)]
mod theme_empty_folder_icon_tests {
	use super::Settings;

	#[test]
	fn theme_empty_folder_icon_defaults_off_and_round_trips() {

		assert!(!Settings::default().theme_empty_folder_icon);
		assert!(!Settings::parse_lenient("").unwrap().theme_empty_folder_icon);
		let S = Settings { theme_empty_folder_icon: true, ..Default::default() };
		let Saved = toml::to_string_pretty(&S).unwrap();
		assert!(Settings::parse_lenient(&Saved).unwrap().theme_empty_folder_icon);

	}
}

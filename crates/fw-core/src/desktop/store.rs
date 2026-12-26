use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::sort::{SortDir, SortKey};

use super::grid::{GridMetrics, IconSize, Room, Spacing, metrics_spaced};

pub const STORE_VERSION: u32 = 1;

pub const CLOCK_LIMIT: u64 = 1 << 62;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Slot {
	pub col: u32,
	pub row: u32,
	#[serde(default)]
	pub dx: i32,
	#[serde(default)]
	pub dy: i32,
	#[serde(default)]
	pub at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Removed {
	pub col: u32,
	pub row: u32,
	#[serde(default)]
	pub dx: i32,
	#[serde(default)]
	pub dy: i32,
	#[serde(default)]
	pub at: u64,
	pub gone_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct MonitorLayout {
	#[serde(default)]
	pub items: BTreeMap<String, Slot>,
	#[serde(default)]
	pub removed: BTreeMap<String, Removed>,
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub provisional: BTreeMap<String, Slot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SortName {
	#[default]
	Name,
	Size,
	Type,
	Modified,
}

impl SortName {
	pub fn key(self) -> SortKey {
		match self {
			SortName::Name => SortKey::Name,
			SortName::Size => SortKey::Size,
			SortName::Type => SortKey::Type,
			SortName::Modified => SortKey::Modified,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SortPref {
	pub key: SortName,
	pub descending: bool,
}

impl SortPref {
	pub fn dir(self) -> SortDir {
		if self.descending { SortDir::Desc } else { SortDir::Asc }
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
	NewerVersion(u32),
	Unreadable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadOutcome {
	NoFile,
	Loaded,
	Recovered { aside: Option<PathBuf>, reason: String },
	Newer { found: u32 },
	Unreadable { reason: String },
}

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
	#[error("the layout file is not written: {0:?}")]
	Blocked(Blocked),
	#[error("could not write the layout file: {0}")]
	Io(#[from] std::io::Error),
	#[error("could not serialise the layout: {0}")]
	Json(#[from] serde_json::Error),
}

fn default_true() -> bool {
	true
}
fn default_icon_size() -> u32 {
	IconSize::Medium.px()
}
fn default_version() -> u32 {
	STORE_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Store {
	#[serde(default = "default_version")]
	pub version: u32,
	#[serde(default = "default_icon_size")]
	pub icon_size: u32,
	#[serde(default)]
	pub auto_arrange: bool,
	#[serde(default = "default_true")]
	pub align_to_grid: bool,
	#[serde(default)]
	pub sort: SortPref,
	#[serde(default = "default_true")]
	pub show_icons: bool,
	#[serde(default)]
	pub clock: u64,
	#[serde(default)]
	pub imported_from_explorer: bool,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub spacing: Option<Spacing>,
	#[serde(default, skip_serializing_if = "Room::is_normal")]
	pub room: Room,
	#[serde(default)]
	pub layouts: BTreeMap<String, BTreeMap<String, MonitorLayout>>,
	#[serde(skip)]
	pub(crate) dirty: bool,
	#[serde(skip)]
	pub(crate) blocked: Option<Blocked>,
}

impl Default for Store {
	fn default() -> Self {
		Store {
			version: STORE_VERSION,
			icon_size: IconSize::Medium.px(),
			auto_arrange: false,
			align_to_grid: true,
			sort: SortPref::default(),
			show_icons: true,
			clock: 0,
			imported_from_explorer: false,
			spacing: None,
			room: Room::default(),
			layouts: BTreeMap::new(),
			dirty: false,
			blocked: None,
		}
	}
}

impl Store {
	pub fn icon_size_step(&self) -> IconSize {
		IconSize::from_px(self.icon_size)
	}
	pub fn metrics_at(&self, ScalePercent: u32) -> GridMetrics {
		metrics_spaced(self.icon_size_step(), ScalePercent, self.room.of(self.spacing))
	}
	pub fn set_spacing(&mut self, spacing: Option<Spacing>) {
		if self.spacing != spacing {
			self.spacing = spacing;
			self.mark();
		}
	}
	pub fn is_dirty(&self) -> bool {
		self.dirty
	}
	pub fn blocked(&self) -> Option<&Blocked> {
		self.blocked.as_ref()
	}
	pub(crate) fn mark(&mut self) {
		self.dirty = true;
	}
	pub(crate) fn tick(&mut self) -> u64 {

		self.clock = self.clock.saturating_add(1);
		self.dirty = true;
		self.clock

	}

	pub fn set_auto_arrange(&mut self, On: bool) {
		if self.auto_arrange != On {
			self.auto_arrange = On;
			self.dirty = true;
		}
	}
	pub fn set_align_to_grid(&mut self, On: bool) {
		if self.align_to_grid != On {
			self.align_to_grid = On;
			self.dirty = true;
		}
	}
	pub fn set_sort(&mut self, Sort: SortPref) {
		if self.sort != Sort {
			self.sort = Sort;
			self.dirty = true;
		}
	}
	pub fn set_show_icons(&mut self, On: bool) {
		if self.show_icons != On {
			self.show_icons = On;
			self.dirty = true;
		}
	}
	pub fn mark_imported(&mut self) {
		if !self.imported_from_explorer {
			self.imported_from_explorer = true;
			self.dirty = true;
		}
	}

	pub fn load(path: &Path) -> (Store, LoadOutcome) {

		let Text = match crate::read_config(path) {
			Ok(T) => T,
			Err(E) if E.kind() == std::io::ErrorKind::NotFound => return (Store::default(), LoadOutcome::NoFile),
			Err(E) if E.kind() == std::io::ErrorKind::InvalidData => return Self::corrupt(path, format!("not text: {E}")),
			Err(E) => {
				let Reason = E.to_string();
				let S = Store { blocked: Some(Blocked::Unreadable(Reason.clone())), ..Store::default() };
				return (S, LoadOutcome::Unreadable { reason: Reason });
			}
		};
		let Value: serde_json::Value = match serde_json::from_str(&Text) {
			Ok(V) => V,
			Err(E) => return Self::corrupt(path, format!("not JSON: {E}")),
		};
		let Some(Version) = Value.get("version").and_then(|V| V.as_u64()) else {
			return Self::corrupt(path, "no version number".into());
		};
		if Version > STORE_VERSION as u64 {
			let Found = Version.min(u32::MAX as u64) as u32;
			let S = Store { blocked: Some(Blocked::NewerVersion(Found)), ..Store::default() };
			return (S, LoadOutcome::Newer { found: Found });
		}
		if Version == 0 {
			return Self::corrupt(path, "version 0".into());
		}
		match serde_json::from_value::<Store>(Value) {
			Ok(mut S) => {
				S.sanitise();
				(S, LoadOutcome::Loaded)
			}
			Err(E) => Self::corrupt(path, format!("wrong shape: {E}")),
		}

	}

	fn sanitise(&mut self) {

		self.clock = self.clock.min(CLOCK_LIMIT);
		let Clock = self.clock;
		for L in self.layouts.values_mut().flat_map(|ByKey| ByKey.values_mut()) {
			for S in L.items.values_mut().chain(L.provisional.values_mut()) {
				S.at = S.at.min(Clock);
			}
			for R in L.removed.values_mut() {
				R.at = R.at.min(Clock);
			}
		}

	}

	fn corrupt(path: &Path, Reason: String) -> (Store, LoadOutcome) {

		let Before = aside_names(path);
		crate::backup_corrupt(path);
		let Aside = aside_names(path).into_iter().find(|P| !Before.contains(P));
		(Store::default(), LoadOutcome::Recovered { aside: Aside, reason: Reason })

	}

	pub fn save(&mut self, path: &Path) -> Result<(), SaveError> {

		if let Some(B) = &self.blocked {
			return Err(SaveError::Blocked(B.clone()));
		}
		let Text = serde_json::to_string_pretty(self)?;
		if let Some(Dir) = path.parent() {
			std::fs::create_dir_all(Dir)?;
		}
		let mut Tmp = path.as_os_str().to_owned();
		Tmp.push(format!(".tmp-{}", std::process::id()));
		let Tmp = PathBuf::from(Tmp);
		let R = std::fs::write(&Tmp, Text).and_then(|_| std::fs::rename(&Tmp, path));
		if R.is_err() {
			let _ = std::fs::remove_file(&Tmp);
		}
		R?;
		self.dirty = false;
		Ok(())

	}

	pub fn save_if_dirty(&mut self, path: &Path) -> Result<bool, SaveError> {

		if !self.dirty {
			return Ok(false);
		}
		self.save(path).map(|_| true)

	}
}

fn aside_names(path: &Path) -> Vec<PathBuf> {

	let (Some(Dir), Some(Name)) = (path.parent(), path.file_name().and_then(|N| N.to_str())) else { return Vec::new() };
	let Prefix = format!("{Name}.bozuk-");
	std::fs::read_dir(Dir)
		.map(|Rd| Rd.flatten().filter(|E| E.file_name().to_string_lossy().starts_with(&Prefix)).map(|E| E.path()).collect())
		.unwrap_or_default()

}

#[cfg(test)]
mod tests {
	use super::*;

	fn temp(Tag: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-layout-{Tag}-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|D| D.as_nanos()).unwrap_or(0)));
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn sample() -> Store {

		let mut S = Store { icon_size: 96, auto_arrange: true, align_to_grid: false, show_icons: false, clock: 7, imported_from_explorer: true, ..Store::default() };
		S.sort = SortPref { key: SortName::Modified, descending: true };
		let mut L = MonitorLayout::default();
		L.items.insert("u:notes.txt".into(), Slot { col: 3, row: 4, dx: 5, dy: 6, at: 7 });
		L.items.insert("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into(), Slot { col: 0, row: 0, dx: 0, dy: 0, at: 1 });
		L.removed.insert("p:old.lnk".into(), Removed { col: 1, row: 1, dx: 0, dy: 0, at: 2, gone_ms: 1_700_000_000_000 });
		S.layouts.entry(r"\\?\DISPLAY#X#1&2".into()).or_default().insert("2560x1440@125".into(), L);
		S

	}

	#[test]
	fn round_trip() {

		let Dir = temp("rt");
		let path = Dir.join("desktop-layout.json");
		let mut S = sample();
		S.save(&path).unwrap();
		assert!(!S.is_dirty());
		let Text = std::fs::read_to_string(&path).unwrap();
		assert!(Text.contains("\"version\": 1") && Text.contains("\"key\": \"modified\"") && Text.contains("2560x1440@125"), "{Text}");
		let (Back, Outcome) = Store::load(&path);
		assert_eq!(Outcome, LoadOutcome::Loaded);
		assert_eq!(Back, S);
		let Left: Vec<_> = std::fs::read_dir(&Dir).unwrap().flatten().map(|E| E.file_name().to_string_lossy().into_owned()).collect();
		assert_eq!(Left, ["desktop-layout.json"]);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn no_file_is_a_fresh_store_and_the_first_save_creates_the_folder() {

		let Dir = temp("fresh");
		let path = Dir.join("deeper").join("desktop-layout.json");
		let (mut S, Outcome) = Store::load(&path);
		assert_eq!(Outcome, LoadOutcome::NoFile);
		assert_eq!(S, Store::default());
		assert!(!S.save_if_dirty(&path).unwrap(), "nothing to write");
		S.set_auto_arrange(true);
		assert!(S.save_if_dirty(&path).unwrap());
		assert!(path.exists());
		assert!(!S.save_if_dirty(&path).unwrap());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn missing_fields_take_their_defaults_and_unknown_ones_are_ignored() {

		let Dir = temp("lenient");
		let path = Dir.join("l.json");
		std::fs::write(&path, r#"{ "version": 1, "future_field": [1,2,3], "layouts": { "m": { "1x1@100": { "items": { "u:a": { "col": 1, "row": 2 } }, "extra": 1 } } } }"#).unwrap();
		let (S, Outcome) = Store::load(&path);
		assert_eq!(Outcome, LoadOutcome::Loaded);
		assert_eq!((S.icon_size, S.align_to_grid, S.show_icons, S.auto_arrange), (48, true, true, false));
		assert_eq!(S.layouts["m"]["1x1@100"].items["u:a"], Slot { col: 1, row: 2, dx: 0, dy: 0, at: 0 });
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_broken_file_is_renamed_aside_never_replaced_by_an_empty_layout() {
		for (Tag, Junk) in [("garbage", "this is not json {{{"), ("noversion", r#"{"layouts":{}}"#), ("wrongshape", r#"{"version":1,"layouts":[1,2]}"#), ("array", "[1,2,3]"), ("zero", r#"{"version":0}"#)] {
			let Dir = temp(Tag);
			let path = Dir.join("desktop-layout.json");
			std::fs::write(&path, Junk).unwrap();
			let (mut S, Outcome) = Store::load(&path);
			let LoadOutcome::Recovered { aside: Aside, reason: Reason } = Outcome else { panic!("{Tag}: {Outcome:?}") };
			assert!(!Reason.is_empty());
			let Aside = Aside.unwrap_or_else(|| panic!("{Tag}: no aside path"));
			assert_eq!(std::fs::read_to_string(&Aside).unwrap(), Junk, "{Tag}: the user's bytes are kept");
			assert!(Aside.file_name().unwrap().to_string_lossy().starts_with("desktop-layout.json.bozuk-"));
			assert!(!path.exists(), "{Tag}: the broken file no longer sits where the next save would overwrite it");
			assert_eq!(S, Store::default());
			S.set_show_icons(false);
			S.save(&path).unwrap();
			assert!(Aside.exists());
			assert_eq!(Store::load(&path).1, LoadOutcome::Loaded);
			let _ = std::fs::remove_dir_all(&Dir);
		}
	}

	#[test]
	fn a_file_from_a_newer_version_is_left_alone() {

		let Dir = temp("newer");
		let path = Dir.join("desktop-layout.json");
		let Newer = r#"{ "version": 2, "something_new": { "layouts_v2": [] } }"#;
		std::fs::write(&path, Newer).unwrap();
		let (mut S, Outcome) = Store::load(&path);
		assert_eq!(Outcome, LoadOutcome::Newer { found: 2 });
		assert_eq!(S.blocked(), Some(&Blocked::NewerVersion(2)));
		S.set_auto_arrange(true);
		assert!(matches!(S.save(&path), Err(SaveError::Blocked(Blocked::NewerVersion(2)))));
		assert!(matches!(S.save_if_dirty(&path), Err(SaveError::Blocked(_))));
		assert_eq!(std::fs::read_to_string(&path).unwrap(), Newer, "byte for byte as the newer version left it");
		assert_eq!(std::fs::read_dir(&Dir).unwrap().count(), 1, "nothing renamed aside either");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn an_unreadable_file_blocks_saving_it_does_not_count_as_empty() {

		let Dir = temp("unreadable");
		let path = Dir.join("desktop-layout.json");
		std::fs::create_dir_all(&path).unwrap();
		let (mut S, Outcome) = Store::load(&path);
		assert!(matches!(Outcome, LoadOutcome::Unreadable { .. }), "{Outcome:?}");
		assert!(matches!(S.blocked(), Some(Blocked::Unreadable(_))));
		assert!(matches!(S.save(&path), Err(SaveError::Blocked(_))));
		assert!(path.is_dir());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn the_chosen_room_is_written_and_read_back_and_left_out_while_it_is_the_usual_one() {

		let Text = |S: &Store| serde_json::to_string(S).unwrap();
		assert!(!Text(&Store::default()).contains("room"));
		let S = Store { room: Room::ExtraWide, ..Store::default() };
		assert!(Text(&S).contains("\"room\":\"extra_wide\""));
		assert_eq!(serde_json::from_str::<Store>(&Text(&S)).unwrap().room, Room::ExtraWide);
		assert_eq!(serde_json::from_str::<Store>("{\"version\":1}").unwrap().room, Room::Normal, "a file from before it");

	}

	#[test]
	fn setters_mark_dirty_only_on_a_real_change() {

		let mut S = Store::default();
		S.set_align_to_grid(true);
		S.set_auto_arrange(false);
		S.set_show_icons(true);
		S.set_sort(SortPref::default());
		assert!(!S.is_dirty());
		S.set_sort(SortPref { key: SortName::Size, descending: false });
		assert!(S.is_dirty());
		assert_eq!(S.sort.key.key(), SortKey::Size);
		assert_eq!(S.sort.dir(), SortDir::Asc);
		assert_eq!(Store { icon_size: 96, ..Store::default() }.icon_size_step(), IconSize::Large);

	}

	#[test]
	fn numbers_from_a_file_nobody_checked_are_brought_into_range() {

		let Dir = temp("clock");
		let path = Dir.join("desktop-layout.json");
		std::fs::write(&path, r#"{ "version": 1, "clock": 18446744073709551615, "layouts": { "m": { "1x1@100": { "items": { "u:a": { "col": 0, "row": 0, "at": 18446744073709551615 } }, "removed": { "u:b": { "col": 0, "row": 0, "at": 18446744073709551615, "gone_ms": 5 } } } } } }"#).unwrap();
		let (mut S, Outcome) = Store::load(&path);
		assert_eq!(Outcome, LoadOutcome::Loaded);
		assert_eq!(S.clock, CLOCK_LIMIT);
		assert_eq!(S.layouts["m"]["1x1@100"].items["u:a"].at, CLOCK_LIMIT, "no slot is newer than the counter");
		assert_eq!(S.layouts["m"]["1x1@100"].removed["u:b"].at, CLOCK_LIMIT);
		assert_eq!(S.tick(), CLOCK_LIMIT + 1, "and the next placement is newer than all of them");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn provisional_places_round_trip_and_are_left_out_when_empty() {

		let Dir = temp("prov");
		let path = Dir.join("desktop-layout.json");
		let mut S = Store { clock: 1, ..Store::default() };
		let mut L = MonitorLayout::default();
		L.items.insert("u:a".into(), Slot { col: 1, row: 2, dx: 0, dy: 0, at: 1 });
		S.layouts.entry("m".into()).or_default().insert("100x100@100".into(), L.clone());
		S.set_show_icons(false);
		S.save(&path).unwrap();
		assert!(!std::fs::read_to_string(&path).unwrap().contains("provisional"));
		L.provisional.insert("u:b".into(), Slot { col: 0, row: 0, dx: 0, dy: 0, at: 0 });
		S.layouts.get_mut("m").unwrap().insert("100x100@100".into(), L);
		S.set_show_icons(true);
		S.save(&path).unwrap();
		let (Back, Outcome) = Store::load(&path);
		assert_eq!(Outcome, LoadOutcome::Loaded);
		assert_eq!(Back, S);
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

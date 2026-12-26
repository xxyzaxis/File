use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::sync::{OnceLock, mpsc};

use gpui::*;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "FolderLayoutFile", into = "FolderLayoutFile")]
pub struct FolderLayout {
	pub view: u8,
	pub sort: fw_core::SortKey,
	pub desc: bool,
	pub dirs_first: bool,
	#[serde(default)]
	pub files_first: bool,
	#[serde(default = "default_row")]
	pub row_size: u8,
	#[serde(default = "default_grid")]
	pub grid_size: u8,
	pub group: u8,
	pub then: fw_core::SortThen,
	pub sort_property: Option<String>,
	pub group_property: Option<String>,
	pub photo_group_off: bool,
	pub pinned: bool,
}

#[derive(Serialize, Deserialize)]
struct FolderLayoutFile {
	view: u8,
	sort: fw_core::SortKey,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	sort_x: Option<String>,
	desc: bool,
	dirs_first: bool,
	#[serde(default)]
	files_first: bool,
	#[serde(default = "default_row")]
	row_size: u8,
	#[serde(default = "default_grid")]
	grid_size: u8,
	group: u8,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	then: Vec<(fw_core::SortKey, fw_core::SortDir)>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	sort_property: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	group_property: Option<String>,
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	photo_group_off: bool,
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pinned: bool,
}

impl From<FolderLayout> for FolderLayoutFile {
	fn from(L: FolderLayout) -> Self {

		let (Sort, SortX) = L.sort.stored();
		FolderLayoutFile {
			view: L.view,
			sort: Sort,
			sort_x: SortX.map(str::to_string),
			desc: L.desc,
			dirs_first: L.dirs_first,
			files_first: L.files_first,
			row_size: L.row_size,
			grid_size: L.grid_size,
			group: L.group,
			then: L.then.to_list(),
			sort_property: L.sort_property,
			group_property: L.group_property,
			photo_group_off: L.photo_group_off,
			pinned: L.pinned,
		}

	}
}

impl From<FolderLayoutFile> for FolderLayout {
	fn from(F: FolderLayoutFile) -> Self {

		let Sort = fw_core::SortKey::from_stored(F.sort, F.sort_x.as_deref());
		FolderLayout {
			view: F.view,
			sort: Sort,
			then: fw_core::SortThen::from_list(Sort, &F.then),
			desc: F.desc,
			dirs_first: F.dirs_first,
			files_first: F.files_first,
			row_size: F.row_size,
			grid_size: F.grid_size,
			group: F.group,
			sort_property: F.sort_property,
			group_property: F.group_property,
			photo_group_off: F.photo_group_off,
			pinned: F.pinned,
		}

	}
}

fn default_row() -> u8 {
	1
}
fn default_grid() -> u8 {
	2
}

#[derive(Default)]
struct Layouts {
	map: HashMap<String, FolderLayout>,
	loaded: bool,
	dirty_gen: u64,
}
impl Global for Layouts {}

const MAX: usize = 4000;

enum WriteJob {
	Layouts(std::path::PathBuf, HashMap<String, FolderLayout>),
	Columns(std::path::PathBuf, HashMap<String, crate::settings::ColumnPrefs>),
	FolderDefaults(std::path::PathBuf, HashMap<String, FolderDefault>),
	Folds(std::path::PathBuf, HashMap<String, FoldedGroups>),
}

fn write_job(Job: WriteJob) -> Result<(), String> {

	let (path, Text) = match Job {
		WriteJob::Layouts(path, Map) => (path, serde_json::to_vec(&Map)),
		WriteJob::Columns(path, Map) => (path, serde_json::to_vec(&Map)),
		WriteJob::FolderDefaults(path, Map) => (path, serde_json::to_vec(&Map)),
		WriteJob::Folds(path, Map) => (path, serde_json::to_vec(&Map)),
	};
	let Text = Text.map_err(|E| format!("{}: {E}", path.display()))?;
	if let Some(Dir) = path.parent() {
		std::fs::create_dir_all(Dir).map_err(|E| format!("{}: {E}", Dir.display()))?;
	}
	let Tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
	std::fs::write(&Tmp, Text).map_err(|E| format!("{}: {E}", Tmp.display()))?;
	std::fs::rename(&Tmp, &path).map_err(|E| format!("{}: {E}", path.display()))

}

fn write_jobs(Rx: mpsc::Receiver<WriteJob>) {
	for Job in Rx {
		if let Err(E) = write_job(Job) {
			log::error!("layout: could not write: {E}");
		}
	}
}

fn write_later(Job: WriteJob) {

	static WRITER: OnceLock<mpsc::Sender<WriteJob>> = OnceLock::new();
	let Writer = WRITER.get_or_init(|| {
		let (Tx, Rx) = mpsc::channel();
		if let Err(E) = std::thread::Builder::new().name("fw-layout-writer".into()).spawn(move || write_jobs(Rx)) {
			log::error!("layout: could not start writer: {E}");
		}
		Tx
	});
	if let Err(E) = Writer.send(Job) {
		log::error!("layout: could not queue write: {E}");
	}

}

fn file() -> Option<std::path::PathBuf> {
	crate::settings::app_dir().map(|D| D.join("layouts.json"))
}

fn key(P: &Path) -> String {
	P.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

fn store(Cx: &mut App) -> &mut Layouts {

	if !Cx.has_global::<Layouts>() {
		Cx.set_global(Layouts::default());
	}
	let L = Cx.global_mut::<Layouts>();
	if !L.loaded {
		L.loaded = true;
		if let Some(Text) = file().and_then(|F| std::fs::read_to_string(F).ok()) {
			L.map = serde_json::from_str(&Text).unwrap_or_default();
		}
	}
	L

}

pub fn get(path: &Path, Cx: &mut App) -> Option<FolderLayout> {
	store(Cx).map.get(&key(path)).cloned()
}

pub fn pinned(path: &Path, Cx: &mut App) -> Option<FolderLayout> {
	get(path, Cx).filter(|L| L.pinned)
}

pub fn is_pinned(path: &Path, Cx: &mut App) -> bool {
	pinned(path, Cx).is_some()
}

fn evict_half(Map: &mut HashMap<String, FolderLayout>) {

	let mut drop: Vec<String> = Map.iter().filter(|(_, v)| !v.pinned).map(|(K, _)| K.clone()).take(MAX / 2).collect();
	if drop.len() < MAX / 2 {
		let Need = MAX / 2 - drop.len();
		drop.extend(Map.iter().filter(|(_, v)| v.pinned).map(|(K, _)| K.clone()).take(Need));
	}
	for K in drop {
		Map.remove(&K);
	}

}

pub fn set(path: &Path, Layout: FolderLayout, Cx: &mut App) {

	let S = store(Cx);
	if S.map.get(&key(path)) == Some(&Layout) {
		return;
	}
	if S.map.len() >= MAX {
		evict_half(&mut S.map);
	}
	S.map.insert(key(path), Layout);
	write_soon(Cx);

}

pub fn set_order_everywhere(Up: (bool, bool), Down: (bool, bool), Cx: &mut App) {
	if apply_order(&mut store(Cx).map, Up, Down) {
		write_soon(Cx);
	}
}

pub fn forget_folder_layouts(Cx: &mut App) -> usize {

	let N = forget_folders(&mut store(Cx).map);
	if N > 0 {
		write_soon(Cx);
	}
	N

}

pub fn folder_layout_count(Cx: &mut App) -> usize {
	store(Cx).map.keys().filter(|K| is_folder_key(K)).count()
}

fn is_folder_key(K: &str) -> bool {
	!K.starts_with('<')
}

fn forget_folders(Map: &mut HashMap<String, FolderLayout>) -> usize {

	let Before = Map.len();
	Map.retain(|K, _| !is_folder_key(K));
	Before - Map.len()

}

fn apply_order(Map: &mut HashMap<String, FolderLayout>, Up: (bool, bool), Down: (bool, bool)) -> bool {

	let mut Changed = false;
	for L in Map.values_mut() {
		let (DirsFirst, FilesFirst) = if L.desc { Down } else { Up };
		if (L.dirs_first, L.files_first) != (DirsFirst, FilesFirst) {
			L.dirs_first = DirsFirst;
			L.files_first = FilesFirst;
			Changed = true;
		}
	}
	Changed

}

fn write_soon(Cx: &mut App) {

	let S = store(Cx);
	S.dirty_gen += 1;
	let Gen = S.dirty_gen;
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(std::time::Duration::from_millis(800)).await;
		let _ = Cx.update(|Cx| {
			let S = store(Cx);
			if S.dirty_gen != Gen {
				return;
			}
			if let Some(F) = file() {
				write_later(WriteJob::Layouts(F, S.map.clone()));
			} else {
				log::error!("layout: no configuration directory");
			}
		});
	})
	.detach();

}

#[derive(Default)]
struct FolderColumns {
	map: HashMap<String, crate::settings::ColumnPrefs>,
	loaded: bool,
	dirty_gen: u64,
}
impl Global for FolderColumns {}

fn columns_file() -> Option<std::path::PathBuf> {
	crate::settings::app_dir().map(|D| D.join("folder-columns.json"))
}

fn columns_store(Cx: &mut App) -> &mut FolderColumns {

	if !Cx.has_global::<FolderColumns>() {
		Cx.set_global(FolderColumns::default());
	}
	let c = Cx.global_mut::<FolderColumns>();
	if !c.loaded {
		c.loaded = true;
		if let Some(Text) = columns_file().and_then(|F| std::fs::read_to_string(F).ok()) {
			c.map = serde_json::from_str(&Text).unwrap_or_default();
		}
	}
	c

}

pub fn columns(path: &Path, Cx: &mut App) -> Option<crate::settings::ColumnPrefs> {
	columns_store(Cx).map.get(&key(path)).cloned()
}

pub fn set_columns(path: &Path, Cols: crate::settings::ColumnPrefs, Cx: &mut App) {

	let S = columns_store(Cx);
	if S.map.get(&key(path)) == Some(&Cols) {
		return;
	}
	if S.map.len() >= MAX {
		let drop: Vec<String> = S.map.keys().take(MAX / 2).cloned().collect();
		for K in drop {
			S.map.remove(&K);
		}
	}
	S.map.insert(key(path), Cols);
	S.dirty_gen += 1;
	let Gen = S.dirty_gen;
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(std::time::Duration::from_millis(800)).await;
		let _ = Cx.update(|Cx| {
			let S = columns_store(Cx);
			if S.dirty_gen != Gen {
				return;
			}
			if let Some(F) = columns_file() {
				write_later(WriteJob::Columns(F, S.map.clone()));
			} else {
				log::error!("layout: no configuration directory");
			}
		});
	})
	.detach();

}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderDefault {
	pub layout: FolderLayout,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub columns: Option<crate::settings::ColumnPrefs>,
}

#[derive(Default)]
struct FolderDefaults {
	map: HashMap<String, FolderDefault>,
	loaded: bool,
	dirty_gen: u64,
}
impl Global for FolderDefaults {}

fn defaults_file() -> Option<std::path::PathBuf> {
	crate::settings::app_dir().map(|D| D.join("folder-defaults.json"))
}

fn defaults_store(Cx: &mut App) -> &mut FolderDefaults {

	if !Cx.has_global::<FolderDefaults>() {
		Cx.set_global(FolderDefaults::default());
	}
	let S = Cx.global_mut::<FolderDefaults>();
	if !S.loaded {
		S.loaded = true;
		if let Some(Text) = defaults_file().and_then(|F| std::fs::read_to_string(F).ok()) {
			S.map = serde_json::from_str(&Text).unwrap_or_default();
		}
	}
	S

}

fn put_capped<K, V: PartialEq>(Map: &mut HashMap<K, V>, K: K, v: V, Cap: usize) -> bool
where
	K: std::hash::Hash + Eq + Clone,
{

	if Map.get(&K) == Some(&v) {
		return false;
	}
	if Map.len() >= Cap {
		let drop: Vec<K> = Map.keys().take(Cap / 2).cloned().collect();
		for Dk in drop {
			Map.remove(&Dk);
		}
	}
	Map.insert(K, v);
	true

}

fn write_defaults_later(Cx: &mut App) {

	let S = defaults_store(Cx);
	S.dirty_gen += 1;
	let Gen = S.dirty_gen;
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(std::time::Duration::from_millis(800)).await;
		let _ = Cx.update(|Cx| {
			let S = defaults_store(Cx);
			if S.dirty_gen != Gen {
				return;
			}
			if let Some(F) = defaults_file() {
				write_later(WriteJob::FolderDefaults(F, S.map.clone()));
			} else {
				log::error!("layout: no configuration directory");
			}
		});
	})
	.detach();

}

pub fn set_default(path: &Path, Value: FolderDefault, Cx: &mut App) {
	if put_capped(&mut defaults_store(Cx).map, key(path), Value, 2000usize) {
		write_defaults_later(Cx);
	}
}

pub fn remove_default(path: &Path, Cx: &mut App) {
	if defaults_store(Cx).map.remove(&key(path)).is_some() {
		write_defaults_later(Cx);
	}
}

pub fn own_default(path: &Path, Cx: &mut App) -> Option<FolderDefault> {
	defaults_store(Cx).map.get(&key(path)).cloned()
}

pub fn covering_default(path: &Path, Cx: &mut App) -> Option<(String, FolderDefault)> {

	let S = defaults_store(Cx);
	covering_in(&S.map, &key(path))

}

fn covering_in(Map: &HashMap<String, FolderDefault>, K: &str) -> Option<(String, FolderDefault)> {

	let mut Cur = K;
	loop {
		if let Some(v) = Map.get(Cur) {
			return Some((Cur.to_string(), v.clone()));
		}
		match Cur.rfind('\\') {
			Some(I) if I > 0 => Cur = &Cur[..I],
			_ => return None,
		}
	}

}

pub fn covering_default_columns(path: &Path, Cx: &mut App) -> Option<crate::settings::ColumnPrefs> {
	covering_columns_in(&defaults_store(Cx).map, &key(path))
}

fn covering_columns_in(Map: &HashMap<String, FolderDefault>, K: &str) -> Option<crate::settings::ColumnPrefs> {

	let mut Cur = K.to_string();
	loop {
		match Cur.rfind('\\') {
			Some(I) if I > 0 => {
				Cur.truncate(I);
				if let Some(D) = Map.get(&Cur) {
					if let Some(c) = &D.columns {
						return Some(c.clone());
					}
				}
			}
			_ => return None,
		}
	}

}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct FoldedGroups {
	group: u8,
	labels: BTreeSet<String>,
}

#[derive(Default)]
struct Folds {
	map: HashMap<String, FoldedGroups>,
	loaded: bool,
	dirty_gen: u64,
}
impl Global for Folds {}

fn folds_file() -> Option<std::path::PathBuf> {
	crate::settings::app_dir().map(|D| D.join("folded-groups.json"))
}

fn folds_store(Cx: &mut App) -> &mut Folds {

	if !Cx.has_global::<Folds>() {
		Cx.set_global(Folds::default());
	}
	let S = Cx.global_mut::<Folds>();
	if !S.loaded {
		S.loaded = true;
		if let Some(Text) = folds_file().and_then(|F| std::fs::read_to_string(F).ok()) {
			S.map = serde_json::from_str(&Text).unwrap_or_default();
		}
	}
	S

}

pub fn folds(path: &Path, Group: u8, Cx: &mut App) -> HashSet<String> {
	folds_of(&folds_store(Cx).map, path, Group)
}

fn folds_of(Map: &HashMap<String, FoldedGroups>, path: &Path, Group: u8) -> HashSet<String> {
	Map.get(&key(path)).filter(|F| F.group == Group).map(|F| F.labels.iter().cloned().collect()).unwrap_or_default()
}

pub fn set_folds(path: &Path, Group: u8, Folded: &HashSet<String>, Cx: &mut App) {

	let S = folds_store(Cx);
	if !put_folds(&mut S.map, path, Group, Folded) {
		return;
	}
	S.dirty_gen += 1;
	let Gen = S.dirty_gen;
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(std::time::Duration::from_millis(800)).await;
		let _ = Cx.update(|Cx| {
			let S = folds_store(Cx);
			if S.dirty_gen != Gen {
				return;
			}
			if let Some(F) = folds_file() {
				write_later(WriteJob::Folds(F, S.map.clone()));
			} else {
				log::error!("layout: no configuration directory");
			}
		});
	})
	.detach();

}

fn put_folds(Map: &mut HashMap<String, FoldedGroups>, path: &Path, Group: u8, Folded: &HashSet<String>) -> bool {

	let K = key(path);
	if Folded.is_empty() {
		return Map.remove(&K).is_some();
	}
	let New = FoldedGroups { group: Group, labels: Folded.iter().cloned().collect() };
	if Map.get(&K) == Some(&New) {
		return false;
	}
	if Map.len() >= MAX && !Map.contains_key(&K) {
		let drop: Vec<String> = Map.keys().take(MAX / 2).cloned().collect();
		for K in drop {
			Map.remove(&K);
		}
	}
	Map.insert(K, New);
	true

}

#[cfg(test)]
mod tests {
	use std::collections::{HashMap, HashSet};
	use std::path::Path;

	use fw_core::SortKey;
	use serde::Deserialize;

	use super::{FolderDefault, FolderLayout, MAX, WriteJob, apply_order, covering_columns_in, covering_in, default_grid, default_row, evict_half, folds_of, forget_folders, put_capped, put_folds, write_job, write_jobs};

	fn layout(Sort: SortKey) -> FolderLayout {
		FolderLayout { view: 0, sort: Sort, desc: true, dirs_first: true, files_first: false, row_size: 1, grid_size: 2, group: 0, then: fw_core::SortThen::NONE, sort_property: None, group_property: None, photo_group_off: false, pinned: false }
	}

	#[test]
	fn folded_groups_come_back_from_the_file_under_their_own_grouping_only() {

		let Folded: HashSet<String> = ["Last week", "Older"].map(String::from).into();
		let Dir = Path::new(r"C:\Users\a\Downloads");
		let mut Map = HashMap::new();
		assert!(put_folds(&mut Map, Dir, 3, &Folded));
		assert!(!put_folds(&mut Map, Dir, 3, &Folded), "nothing new: nothing to write");
		let mut Map: HashMap<_, _> = serde_json::from_str(&serde_json::to_string(&Map).unwrap()).unwrap();
		assert_eq!(folds_of(&Map, Path::new(r"c:\users\A\downloads\"), 3), Folded, "the same folder, however it is written");
		assert!(folds_of(&Map, Dir, 2).is_empty(), "grouped by something else now");
		assert!(folds_of(&Map, Path::new(r"C:\Users\a"), 3).is_empty(), "another folder");
		assert!(put_folds(&mut Map, Dir, 3, &HashSet::new()));
		assert!(Map.is_empty());

	}

	#[test]
	fn grouping_off_in_photos_survives_a_round_trip_and_old_files_read_as_on() {

		let mut L = layout(SortKey::Name);
		L.photo_group_off = true;
		let Text = serde_json::to_string(&L).unwrap();
		assert!(Text.contains("photo_group_off"), "{Text}");
		assert_eq!(serde_json::from_str::<FolderLayout>(&Text).unwrap(), L);
		let Old = r#"{"view":5,"sort":"Name","desc":true,"dirs_first":true,"group":0}"#;
		assert!(!serde_json::from_str::<FolderLayout>(Old).unwrap().photo_group_off);
		let Plain = serde_json::to_string(&layout(SortKey::Name)).unwrap();
		assert!(!Plain.contains("photo_group_off"), "{Plain}");

	}

	#[test]
	fn the_settings_order_reaches_every_remembered_layout() {

		let mut Map = HashMap::from([("c:\\a".to_string(), layout(SortKey::Name)), ("c:\\b".to_string(), FolderLayout { dirs_first: false, files_first: true, ..layout(SortKey::Size) })]);
		assert!(apply_order(&mut Map, (false, false), (false, false)), "one layout held another order");
		assert!(Map.values().all(|l| !l.dirs_first && !l.files_first), "both layouts took the mixed order");
		assert_eq!(Map["c:\\b"].sort, SortKey::Size, "the rest of a layout is left as it was");
		assert!(!apply_order(&mut Map, (false, false), (false, false)), "the same order again changes nothing");
		Map.get_mut("c:\\a").unwrap().desc = false;
		apply_order(&mut Map, (true, false), (false, true));
		assert!(Map["c:\\a"].dirs_first && Map["c:\\b"].files_first, "each by its own direction (issue 5179)");

	}

	#[test]
	fn applying_the_defaults_forgets_the_folders_layouts_only() {

		let mut Map = HashMap::from([
			("c:\\a".to_string(), layout(SortKey::Name)),
			("\\\\server\\share".to_string(), layout(SortKey::Size)),
			("<all folders>".to_string(), layout(SortKey::Modified)),
			("<search results>".to_string(), layout(SortKey::Modified)),
			("<tag 3>".to_string(), layout(SortKey::Type)),
		]);
		assert_eq!(forget_folders(&mut Map), 2, "the two folders forget theirs");
		let mut Left: Vec<&str> = Map.keys().map(String::as_str).collect();
		Left.sort();
		assert_eq!(Left, ["<all folders>", "<search results>", "<tag 3>"], "the layouts that are no folder's stay");
		assert_eq!(forget_folders(&mut Map), 0);

	}

	#[test]
	fn layout_writer_keeps_the_last_queued_snapshot() {

		let Stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
		let Dir = std::env::temp_dir().join(format!("foldwick-layout-writer-{}-{Stamp}", std::process::id()));
		let File = Dir.join("layouts.json");
		let (Tx, Rx) = std::sync::mpsc::channel();
		let Worker = std::thread::spawn(move || write_jobs(Rx));
		for Sort in [SortKey::Name, SortKey::Modified, SortKey::Size] {
			Tx.send(WriteJob::Layouts(File.clone(), HashMap::from([("c:\\a".into(), layout(Sort))]))).unwrap();
		}
		drop(Tx);
		Worker.join().unwrap();
		let Saved: HashMap<String, FolderLayout> = serde_json::from_slice(&std::fs::read(&File).unwrap()).unwrap();
		assert_eq!(Saved["c:\\a"].sort, SortKey::Size);
		assert!(write_job(WriteJob::Layouts(File.join("invalid.json"), HashMap::new())).is_err());
		std::fs::remove_file(File).unwrap();
		std::fs::remove_dir(Dir).unwrap();

	}

	#[derive(Deserialize, Debug, PartialEq)]
	enum OldKey {
		Name,
		Modified,
		Created,
		Size,
		Type,
	}
	#[derive(Deserialize, Debug)]
	#[allow(dead_code)]
	struct OldLayout {
		view: u8,
		sort: OldKey,
		desc: bool,
		dirs_first: bool,
		#[serde(default)]
		files_first: bool,
		#[serde(default = "default_row")]
		row_size: u8,
		#[serde(default = "default_grid")]
		grid_size: u8,
		group: u8,
	}

	#[test]
	fn a_layout_file_written_before_the_new_keys_still_loads() {

		let Old = r#"{"c:\\a":{"view":0,"sort":"Size","desc":true,"dirs_first":true,"group":3},
                      "c:\\b":{"view":1,"sort":"Type","desc":false,"dirs_first":false,"files_first":true,"row_size":2,"grid_size":3,"group":0}}"#;
		let Map: HashMap<String, FolderLayout> = serde_json::from_str(Old).expect("old file parses");
		assert_eq!(Map["c:\\a"].sort, SortKey::Size);
		assert_eq!(Map["c:\\a"].row_size, 1, "fields missing in the old file take their defaults");
		assert!(Map["c:\\b"].files_first);
		assert_eq!(Map["c:\\b"].sort, SortKey::Type);

	}

	#[test]
	fn a_new_key_survives_a_round_trip() {
		for K in [SortKey::Tag, SortKey::Path, SortKey::Sync, SortKey::Modified] {
			let Text = serde_json::to_string(&layout(K)).unwrap();
			let Back: FolderLayout = serde_json::from_str(&Text).unwrap();
			assert_eq!(Back, layout(K), "{Text}");
		}
	}

	#[test]
	fn a_new_key_is_written_as_name_so_that_an_older_build_reads_the_file() {

		let mut Map = HashMap::new();
		Map.insert("c:\\t".to_string(), layout(SortKey::Tag));
		Map.insert("c:\\s".to_string(), layout(SortKey::Size));
		let Text = serde_json::to_string(&Map).unwrap();
		assert!(Text.contains(r#""sort_x":"tag""#), "{Text}");
		let Old: HashMap<String, OldLayout> = serde_json::from_str(&Text).expect("an older build parses the file");
		assert_eq!(Old["c:\\t"].sort, OldKey::Name);
		assert!(Old["c:\\t"].desc);
		assert_eq!(Old["c:\\s"].sort, OldKey::Size);
		assert!(!serde_json::to_string(&layout(SortKey::Size)).unwrap().contains("sort_x"));

	}

	#[test]
	fn the_keys_after_the_first_are_kept_per_folder_and_an_old_file_has_none() {

		use fw_core::{SortDir, SortThen};
		let Then = SortThen::from_list(SortKey::Name, &[(SortKey::Size, SortDir::Desc), (SortKey::Type, SortDir::Asc)]);
		let With = FolderLayout { then: Then, ..layout(SortKey::Name) };
		let Text = serde_json::to_string(&With).unwrap();
		let Back: FolderLayout = serde_json::from_str(&Text).unwrap();
		assert_eq!(Back.then.to_list(), vec![(SortKey::Size, SortDir::Desc), (SortKey::Type, SortDir::Asc)]);
		let Old: OldLayout = serde_json::from_str(&Text).expect("an older build parses it");
		assert_eq!(Old.sort, OldKey::Name);
		assert!(!serde_json::to_string(&layout(SortKey::Size)).unwrap().contains("then"));
		let OldFile = r#"{"view":0,"sort":"Size","desc":true,"dirs_first":true,"group":0}"#;
		assert!(serde_json::from_str::<FolderLayout>(OldFile).unwrap().then.is_empty());
		let Odd = r#"{"view":0,"sort":"Size","desc":true,"dirs_first":true,"group":0,"then":[["Size","Asc"],["Tag","Asc"],["Name","Desc"]]}"#;
		assert_eq!(serde_json::from_str::<FolderLayout>(Odd).unwrap().then.to_list(), vec![(SortKey::Name, SortDir::Desc)]);

	}

	#[test]
	fn a_key_name_from_a_later_build_leaves_the_key_an_older_build_would_read() {

		let Text = r#"{"view":0,"sort":"Modified","sort_x":"owner","desc":false,"dirs_first":true,"group":0}"#;
		let L: FolderLayout = serde_json::from_str(Text).unwrap();
		assert_eq!(L.sort, SortKey::Modified);

	}

	#[test]
	fn a_folder_default_covers_its_subtree_and_only_its_subtree() {

		let Dl = FolderDefault { layout: layout(SortKey::Size), columns: None };
		let mut Map = HashMap::from([("c:\\users\\noah\\downloads".to_string(), Dl.clone())]);
		assert_eq!(covering_in(&Map, "c:\\users\\noah\\downloads").map(|(k, _)| k).as_deref(), Some("c:\\users\\noah\\downloads"), "a folder's own default covers itself");
		assert_eq!(covering_in(&Map, "c:\\users\\noah\\downloads\\media\\2026").map(|(k, _)| k).as_deref(), Some("c:\\users\\noah\\downloads"), "a subfolder is covered by the nearest ancestor above it");
		assert_eq!(covering_in(&Map, "c:\\users\\noah\\documents"), None, "a folder outside the subtree is not covered");
		assert_eq!(covering_in(&Map, "c:\\users\\noah\\download"), None, "a name that merely starts alike is not inside the subtree");
		assert_eq!(covering_in(&Map, "c:\\"), None, "the drive root is not inside any folder's subtree");
		assert_eq!(covering_in(&Map, ""), None, "an empty key has no ancestors");
		Map.insert("c:\\users\\noah".to_string(), FolderDefault { layout: layout(SortKey::Name), columns: None });
		assert_eq!(covering_in(&Map, "c:\\users\\noah\\downloads\\media").unwrap().1.layout.sort, SortKey::Size, "the nearest ancestor's default is the one that applies");
		assert_eq!(covering_in(&Map, "c:\\users\\noah\\documents").map(|(k, _)| k).as_deref(), Some("c:\\users\\noah"), "a folder with no nearer default takes the next one up");

	}

	#[test]
	fn a_folder_default_round_trips_and_an_old_file_has_no_default() {

		let WithCols = FolderDefault { layout: layout(SortKey::Modified), columns: Some(crate::settings::ColumnPrefs::default()) };
		let Text = serde_json::to_string(&WithCols).unwrap();
		assert_eq!(serde_json::from_str::<FolderDefault>(&Text).unwrap(), WithCols);
		let Without = FolderDefault { layout: layout(SortKey::Size), columns: None };
		let Text = serde_json::to_string(&Without).unwrap();
		assert!(!Text.contains("columns"), "columns the folder never set are not written: {Text}");
		assert_eq!(serde_json::from_str::<FolderDefault>(&Text).unwrap(), Without, "a file without columns reads as none");
		let Map: HashMap<String, FolderDefault> = HashMap::from([("c:\\a".to_string(), Without.clone())]);
		let Text = serde_json::to_string(&Map).unwrap();
		assert_eq!(serde_json::from_str::<HashMap<String, FolderDefault>>(&Text).unwrap(), Map);

	}

	#[test]
	fn a_folder_default_without_columns_of_its_own_leaves_the_walk_running() {

		let Cols = crate::settings::ColumnPrefs { modified: false, ..Default::default() };
		let mut Map = HashMap::from([
			("c:\\a".to_string(), FolderDefault { layout: layout(SortKey::Name), columns: Some(Cols.clone()) }),
			("c:\\a\\b".to_string(), FolderDefault { layout: layout(SortKey::Size), columns: None }),
		]);
		assert_eq!(covering_columns_in(&Map, "c:\\a\\b\\c"), Some(Cols.clone()), "a default without columns of its own hands nothing down, so the walk reaches the one above it");
		assert_eq!(covering_columns_in(&Map, "c:\\a\\b"), Some(Cols.clone()), "the folder's own default without columns leaves its own columns to the one above");
		assert_eq!(covering_columns_in(&Map, "c:\\a"), None, "a folder's own default is not above itself");
		assert_eq!(covering_columns_in(&Map, "c:\\x"), None, "no default above, no columns");
		Map.insert("c:\\a\\b".to_string(), FolderDefault { layout: layout(SortKey::Size), columns: Some(crate::settings::ColumnPrefs { size: false, ..Default::default() }) });
		assert_eq!(covering_columns_in(&Map, "c:\\a\\b\\c").map(|c| c.size), Some(false), "a nearer default with columns of its own is the one that hands them down");

	}

	#[test]
	fn a_full_default_map_forgets_half_and_the_same_value_changes_nothing() {

		let mut Map: HashMap<String, FolderDefault> = HashMap::new();
		let D = FolderDefault { layout: layout(SortKey::Name), columns: None };
		assert!(put_capped(&mut Map, "c:\\a".to_string(), D.clone(), 4));
		assert!(!put_capped(&mut Map, "c:\\a".to_string(), D.clone(), 4), "the same value again changes nothing");
		for N in 0..4 {
			put_capped(&mut Map, format!("c:\\{N}"), D.clone(), 4);
		}
		assert!(Map.len() <= 4, "the cap holds: {} entries", Map.len());

	}

	#[test]
	fn property_sort_and_group_survive_a_round_trip_and_old_readers() {

		let mut L = layout(SortKey::Modified);
		L.sort_property = Some("System.Photo.DateTaken".into());
		L.group_property = Some("System.Music.AlbumTitle".into());
		let Text = serde_json::to_string(&L).unwrap();
		assert_eq!(serde_json::from_str::<FolderLayout>(&Text).unwrap(), L);
		let Old: OldLayout = serde_json::from_str(&Text).unwrap();
		assert_eq!(Old.sort, OldKey::Modified);
		let OldFile = r#"{"view":0,"sort":"Size","desc":true,"dirs_first":true,"group":0}"#;
		let Old: FolderLayout = serde_json::from_str(OldFile).unwrap();
		assert_eq!(Old.sort_property, None);
		assert_eq!(Old.group_property, None);

	}

	#[test]
	fn pinned_layout_round_trips_and_omits_when_false() {

		let mut L = layout(SortKey::Modified);
		L.group = 3;
		let Plain = serde_json::to_string(&L).unwrap();
		assert!(!Plain.contains("pinned"), "{Plain}");
		assert!(!serde_json::from_str::<FolderLayout>(&Plain).unwrap().pinned);

		L.pinned = true;
		let Text = serde_json::to_string(&L).unwrap();
		assert!(Text.contains(r#""pinned":true"#), "{Text}");
		let Back: FolderLayout = serde_json::from_str(&Text).unwrap();
		assert_eq!(Back, L);

	}

	#[test]
	fn eviction_prefers_unpinned_layouts() {

		let mut Map = HashMap::new();
		let mut Pinned = layout(SortKey::Modified);
		Pinned.pinned = true;
		Map.insert("c:\\users\\me\\downloads".to_string(), Pinned);
		for I in 0..MAX {
			Map.insert(format!("c:\\tmp\\f{I}"), layout(SortKey::Name));
		}
		evict_half(&mut Map);
		assert!(Map.contains_key("c:\\users\\me\\downloads"), "pinned folder must survive eviction");
		assert!(Map["c:\\users\\me\\downloads"].pinned);
		assert_eq!(Map.len(), MAX + 1 - MAX / 2);

	}
}

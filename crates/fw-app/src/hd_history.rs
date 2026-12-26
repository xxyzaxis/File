use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

static GENERATION: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
	pub name: String,
	pub path: PathBuf,
	pub size: u64,
	#[serde(default)]
	pub source: String,
	#[serde(default)]
	pub torrent: bool,
	pub finished_ms: i64,
}

fn file() -> Option<PathBuf> {
	crate::settings::local_data_dir().map(|D| D.join("hyperdownload-history.json"))
}

pub fn generation() -> u64 {
	GENERATION.load(Ordering::Relaxed)
}

pub fn load() -> Vec<Entry> {
	file().and_then(|F| std::fs::read(F).ok()).and_then(|B| serde_json::from_slice(&B).ok()).unwrap_or_default()
}

fn save(List: &[Entry]) {

	let Some(F) = file() else { return };
	if let Some(D) = F.parent() {
		let _ = std::fs::create_dir_all(D);
	}
	let Tmp = F.with_extension("json.tmp");
	if serde_json::to_vec_pretty(List).ok().is_some_and(|B| std::fs::write(&Tmp, B).is_ok()) {
		let _ = std::fs::rename(&Tmp, &F);
	}
	GENERATION.fetch_add(1, Ordering::Relaxed);

}

pub fn with_entry(mut List: Vec<Entry>, E: Entry) -> Vec<Entry> {

	List.retain(|O| O.path != E.path);
	List.insert(0, E);
	List.truncate(500usize);
	List

}

pub fn record(E: Entry) {
	save(&with_entry(load(), E));
}

pub fn forget(path: &Path) {

	let mut List = load();
	List.retain(|E| E.path != path);
	save(&List);

}

pub fn clear() {
	save(&[]);
}

pub fn now_ms() -> i64 {
	std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis() as i64)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn e(path: &str, At: i64) -> Entry {
		Entry { name: path.into(), path: PathBuf::from(path), size: 1, source: String::new(), torrent: false, finished_ms: At }
	}

	#[test]
	fn the_newest_comes_first_and_a_file_is_listed_once() {

		let List = with_entry(with_entry(Vec::new(), e("a", 1)), e("b", 2));
		assert_eq!(List.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["b", "a"]);
		let List = with_entry(List, e("a", 3));
		assert_eq!(List.iter().map(|x| (x.name.as_str(), x.finished_ms)).collect::<Vec<_>>(), [("a", 3), ("b", 2)]);
		let Many = (0..500usize + 10).fold(Vec::new(), |L, I| with_entry(L, e(&I.to_string(), I as i64)));
		assert_eq!(Many.len(), 500usize);
		assert_eq!(Many[0].name, (500usize + 9).to_string());

	}
}

use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use fw_core::Location;
use serde::{Deserialize, Serialize};

const SAVE_AFTER: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visit {
	pub path: PathBuf,
	pub last_ms: i64,
	pub count: u32,
}

#[derive(Default)]
struct Store {
	visits: Vec<Visit>,
	loaded: bool,
	save_pending: bool,
	listed: Vec<PathBuf>,
	forgotten: Vec<(String, i64)>,
	excluded: Vec<String>,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(|| Mutex::new(Store::default()));

fn file() -> Option<PathBuf> {

	if cfg!(test) {
		return None;
	}
	crate::settings::local_data_dir().map(|D| D.join("folder_history.json"))

}

fn now_ms() -> i64 {
	SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |D| D.as_millis() as i64)
}

fn read_file() -> Vec<Visit> {
	file().and_then(|p| std::fs::read(p).ok()).and_then(|B| serde_json::from_slice(&B).ok()).unwrap_or_default()
}

fn loaded(St: &mut Store) -> &mut Vec<Visit> {

	if !St.loaded {
		take_in(St, read_file());
	}
	&mut St.visits

}

fn take_in(St: &mut Store, OnDisk: Vec<Visit>) {

	St.loaded = true;
	St.visits = merge(std::mem::take(&mut St.visits), OnDisk);
	let Store { visits: Visits, forgotten: Forgotten, excluded: Excluded, .. } = St;
	Visits.retain(|V| !is_excluded(&V.path, Excluded));
	Visits.retain(|V| !Forgotten.iter().any(|(K, At)| V.last_ms <= *At && (K.is_empty() || *K == key(&V.path))));

}

fn key(p: &Path) -> String {
	p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase()
}

pub fn record(Loc: &Location) {

	let Location::Path(p) = Loc else { return };
	let S = p.to_string_lossy();
	if S.is_empty() || fw_core::history::redact_credentials(&S) != S {
		return;
	}
	let mut St = STORE.lock();
	if !visit_in(&mut St, p, now_ms()) {
		return;
	}
	if !St.save_pending {
		St.save_pending = true;
		let _ = std::thread::Builder::new().name("fw-history-save".into()).spawn(|| {
			std::thread::sleep(SAVE_AFTER);
			save();
		});
	}

}

fn touch(Visits: &mut Vec<Visit>, p: &Path, Now: i64) {

	let K = key(p);
	match Visits.iter().position(|V| key(&V.path) == K) {
		Some(I) => {
			let mut V = Visits.remove(I);
			if I != 0 {
				V.count = V.count.saturating_add(1);
			}
			V.last_ms = Now;
			V.path = p.to_path_buf();
			Visits.insert(0, V);
		}
		None => {
			Visits.insert(0, Visit { path: p.to_path_buf(), last_ms: Now, count: 1 });
			Visits.truncate(500usize);
		}
	}

}

fn is_excluded(p: &Path, Excluded: &[String]) -> bool {

	let K = key(p);
	Excluded.iter().filter(|E| !E.is_empty()).any(|E| {
		K.strip_prefix(&key(Path::new(E))).is_some_and(|Rest| Rest.is_empty() || Rest.starts_with(['\\', '/']))
	})

}

fn visit_in(St: &mut Store, p: &Path, Now: i64) -> bool {

	if is_excluded(p, &St.excluded) {
		return false;
	}
	touch(&mut St.visits, p, Now);
	true

}

fn exclude_in(St: &mut Store, Excluded: &[String]) -> bool {

	if St.excluded == Excluded {
		return false;
	}
	St.excluded = Excluded.to_vec();
	St.visits.retain(|V| !is_excluded(&V.path, Excluded));
	true

}

pub fn set_excluded(Excluded: &[String]) {

	let Changed = exclude_in(&mut STORE.lock(), Excluded);
	if Changed && !Excluded.is_empty() {
		std::thread::spawn(save);
	}

}

pub fn leave_out(List: &mut Vec<String>, Dir: &Path) {

	let D = Dir.to_string_lossy().trim_end_matches('\\').to_string();
	if !D.is_empty() && !List.iter().any(|E| E.eq_ignore_ascii_case(&D)) {
		List.push(D);
	}

}

fn merge(A: Vec<Visit>, B: Vec<Visit>) -> Vec<Visit> {

	let mut Out: Vec<Visit> = Vec::with_capacity(A.len().max(B.len()));
	for V in A.into_iter().chain(B) {
		let K = key(&V.path);
		match Out.iter_mut().find(|O| key(&O.path) == K) {
			Some(O) => {
				if V.last_ms > O.last_ms {
					O.last_ms = V.last_ms;
					O.path = V.path;
				}
				O.count = O.count.max(V.count);
			}
			None => Out.push(V),
		}
	}
	Out.sort_by(|X, Y| Y.last_ms.cmp(&X.last_ms));
	Out.truncate(500usize);
	Out

}

fn save() {

	let Some(path) = file() else { return };
	let OnDisk = read_file();
	let mut St = STORE.lock();
	St.save_pending = false;
	take_in(&mut St, OnDisk);
	let All = St.visits.clone();
	drop(St);
	let Ok(Json) = serde_json::to_vec(&All) else { return };
	if let Some(Dir) = path.parent() {
		let _ = std::fs::create_dir_all(Dir);
	}
	let Tmp = path.with_extension("json.tmp");
	if let Err(E) = std::fs::write(&Tmp, Json).and_then(|_| std::fs::rename(&Tmp, &path)) {
		log::warn!("folder history save: {E}");
	}

}

pub fn snapshot() -> Vec<Visit> {
	loaded(&mut STORE.lock()).clone()
}

pub fn load() {

	let OnDisk = read_file();
	let mut St = STORE.lock();
	if !St.loaded {
		take_in(&mut St, OnDisk);
	}

}

pub fn listed(N: usize, Pins: &[PathBuf]) -> Option<Vec<PathBuf>> {

	let mut St = STORE.lock();
	if !St.loaded {
		return None;
	}
	St.listed = in_place(&St.listed, latest(&St.visits, N, Pins));
	Some(St.listed.clone())

}

pub fn is_listed(p: &Path) -> bool {
	STORE.lock().listed.iter().any(|L| L == p)
}

pub fn forget(Folder: Option<&Path>) {

	let K = Folder.map(key).unwrap_or_default();
	let mut St = STORE.lock();
	St.visits.retain(|V| !K.is_empty() && key(&V.path) != K);
	St.forgotten.push((K, now_ms()));
	drop(St);
	std::thread::spawn(save);

}

fn latest(Visits: &[Visit], N: usize, Pins: &[PathBuf]) -> Vec<PathBuf> {

	let Pins: Vec<String> = Pins.iter().map(|p| key(p)).collect();
	let mut After: Option<(String, i64)> = None;
	Visits
		.iter()
		.filter(|V| {
			let K = key(&V.path);
			let Passed = After.as_ref().is_some_and(|(Next, Ms)| Ms - V.last_ms < 5000i64 && *Next != K && Path::new(Next).starts_with(&K));
			let Keep = !Passed && !K.is_empty() && !K.ends_with(':') && !Pins.contains(&K);
			After = Some((K, V.last_ms));
			Keep
		})
		.take(N)
		.map(|V| V.path.clone())
		.collect()

}

fn in_place(Shown: &[PathBuf], mut Latest: Vec<PathBuf>) -> Vec<PathBuf> {

	let mut Rest = Latest.split_off(Latest.iter().position(|p| Shown.contains(p)).unwrap_or(Latest.len()));
	Rest.sort_by_key(|p| Shown.iter().position(|S| S == p).unwrap_or(usize::MAX));
	Latest.append(&mut Rest);
	Latest

}

pub fn rank<'a>(Visits: &'a [Visit], Q: &str) -> Vec<(i32, &'a Visit)> {

	let Q = Q.trim().to_lowercase();
	let mut V: Vec<(i32, i32, usize)> = Visits
		.iter()
		.enumerate()
		.filter_map(|(I, V)| {
			let Matched = if Q.is_empty() {
				0
			} else {
				let Name = fw_core::history::display_name(&V.path);
				let ByName = crate::command_palette::score(&Name, &Q).map(|S| S + 20);
				let ByPath = crate::command_palette::score(&V.path.to_string_lossy(), &Q);
				ByName.max(ByPath)?
			};
			let Recent = 10 - I.min(10) as i32;
			let Often = V.count.clamp(1, 32).ilog2() as i32;
			Some((Matched, Matched + Recent + Often, I))
		})
		.collect();
	V.sort_by(|A, B| B.1.cmp(&A.1).then(A.2.cmp(&B.2)));
	V.into_iter().map(|(M, _, I)| (M, &Visits[I])).collect()

}

#[cfg(test)]
mod tests {
	use super::*;

	fn visit(p: &str, LastMs: i64, Count: u32) -> Visit {
		Visit { path: PathBuf::from(p), last_ms: LastMs, count: Count }
	}

	#[test]
	fn a_visit_goes_to_the_front_once_and_a_reload_is_not_counted() {

		let mut V = Vec::new();
		touch(&mut V, Path::new(r"C:\a"), 1);
		touch(&mut V, Path::new(r"C:\b"), 2);
		touch(&mut V, Path::new(r"c:\A\"), 3);
		assert_eq!(V.len(), 2);
		assert_eq!((V[0].path.as_path(), V[0].count), (Path::new(r"c:\A\"), 2));
		touch(&mut V, Path::new(r"C:\a"), 4);
		assert_eq!(V[0].count, 2, "the latest folder again is a reload");
		assert_eq!(V[0].last_ms, 4);

	}

	#[test]
	fn merging_keeps_the_latest_visit_and_the_larger_count() {

		let M = merge(vec![visit(r"C:\a", 5, 1), visit(r"C:\b", 1, 9)], vec![visit(r"c:\B", 7, 2), visit(r"C:\c", 3, 1)]);
		let Got: Vec<_> = M.iter().map(|V| (V.path.to_string_lossy().into_owned(), V.last_ms, V.count)).collect();
		assert_eq!(Got, [(r"c:\B".into(), 7, 9), (r"C:\a".into(), 5, 1), (r"C:\c".into(), 3, 1)]);

	}

	#[test]
	fn the_sidebar_lists_the_last_folders_without_those_on_the_way() {

		let V = [
			visit(r"C:\Work\App\src", 60_000, 1),
			visit(r"C:\Work\App", 59_000, 1),
			visit(r"C:\Work", 58_000, 3),
			visit(r"C:\", 57_000, 9),
			visit(r"D:\Music", 50_000, 1),
			visit(r"C:\Work\Notes", 40_000, 1),
			visit(r"C:\Work\Plans", 30_000, 1),
			visit(r"D:\Old", 1, 1),
		];
		let Of = |N, Pins: &[PathBuf]| latest(&V, N, Pins).iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>();
		assert_eq!(Of(3, &[]), [r"C:\Work\App\src", r"D:\Music", r"C:\Work\Notes"]);
		assert_eq!(Of(9, &[PathBuf::from(r"d:\music\")]), [r"C:\Work\App\src", r"C:\Work\Notes", r"C:\Work\Plans", r"D:\Old"]);
		let V = [visit(r"C:\Work\App", 60_000, 1), visit(r"C:\Work", 50_000, 1)];
		assert_eq!(latest(&V, 5, &[]).len(), 2);

	}

	#[test]
	fn a_listed_folder_keeps_its_row() {

		let p = |Names: &[&str]| Names.iter().map(PathBuf::from).collect::<Vec<_>>();
		assert_eq!(in_place(&[], p(&["a", "b"])), p(&["a", "b"]));
		assert_eq!(in_place(&p(&["a", "b", "c"]), p(&["c", "a", "b"])), p(&["a", "b", "c"]), "opened from the list");
		assert_eq!(in_place(&p(&["a", "b", "c"]), p(&["new", "c", "a"])), p(&["new", "a", "c"]));
		assert_eq!(in_place(&p(&["a", "b", "c"]), p(&["c", "a", "older"])), p(&["a", "c", "older"]), "b was removed");

	}

	#[test]
	fn a_forgotten_folder_does_not_come_back_from_the_file() {

		let Disk = || vec![visit(r"C:\a", 5, 1), visit(r"C:\b", 4, 1)];
		let mut St = Store { forgotten: vec![(key(Path::new(r"C:\A")), 10)], ..Default::default() };
		take_in(&mut St, Disk());
		assert_eq!(St.visits, [visit(r"C:\b", 4, 1)]);
		St.visits.insert(0, visit(r"C:\a", 11, 1));
		take_in(&mut St, Disk());
		assert_eq!(St.visits.len(), 2);
		let mut St = Store { forgotten: vec![(String::new(), 10)], ..Default::default() };
		take_in(&mut St, Disk());
		assert!(St.visits.is_empty(), "all of them");

	}

	#[test]
	fn the_name_beats_the_parents_and_recency_breaks_ties() {

		let V = [visit(r"C:\Users\me\Downloads\old", 3, 1), visit(r"D:\Downloads", 2, 1), visit(r"E:\x", 1, 1)];
		let R: Vec<_> = rank(&V, "down").into_iter().map(|(_, V)| V.path.to_string_lossy().into_owned()).collect();
		assert_eq!(R, [r"D:\Downloads", r"C:\Users\me\Downloads\old"]);
		let All: Vec<_> = rank(&V, "").into_iter().map(|(_, V)| V.last_ms).collect();
		assert_eq!(All, [3, 2, 1]);
		assert!(rank(&V, "zzz").is_empty());

	}

	fn left_out(List: &[&str]) -> Vec<String> {
		List.iter().map(|S| S.to_string()).collect()
	}

	#[test]
	fn a_left_out_folder_covers_itself_and_what_is_below_it() {

		let Of = |p: &str, E: &str| is_excluded(Path::new(p), &left_out(&[E]));
		assert!(Of(r"C:\Foo", r"c:\foo"));
		assert!(Of(r"c:\FOO\bar\baz", r"C:\Foo"));
		assert!(Of(r"C:\Foo\", r"C:\Foo"), "a trailing separator on the folder");
		assert!(Of(r"C:\Foo\bar", r"C:\Foo\"), "and on the entry");
		assert!(!Of(r"C:\Foobar", r"C:\Foo"), "whole names only");
		assert!(!Of(r"C:\", r"C:\Foo"));
		assert!(Of(r"D:\", r"D:\"), "a drive");
		assert!(Of(r"D:\a\b", r"D:\"));
		assert!(!Of(r"C:\a", r"D:\"));
		assert!(Of(r"\\Server\Share\x", r"\\server\share"));
		assert!(Of(r"\\server\share", r"\\server\share\"));
		assert!(!Of(r"\\server\share2", r"\\server\share"));
		assert!(!Of(r"C:\a", ""), "an empty entry leaves nothing out");
		assert!(!is_excluded(Path::new(r"C:\a"), &[]));

	}

	#[test]
	fn a_visit_to_a_left_out_folder_is_not_recorded() {

		let mut St = Store::default();
		exclude_in(&mut St, &left_out(&[r"C:\Secret"]));
		assert!(!visit_in(&mut St, Path::new(r"c:\secret\inside"), 1));
		assert!(!visit_in(&mut St, Path::new(r"C:\Secret"), 2));
		assert!(visit_in(&mut St, Path::new(r"C:\Secrets"), 3));
		assert_eq!(St.visits, [visit(r"C:\Secrets", 3, 1)]);

	}

	#[test]
	fn leaving_a_folder_out_drops_it_from_the_list_and_from_the_file() {

		let Disk = || vec![visit(r"C:\a\b", 5, 1), visit(r"C:\a", 4, 1), visit(r"C:\ab", 3, 1)];
		let mut St = Store::default();
		take_in(&mut St, Disk());
		assert!(exclude_in(&mut St, &left_out(&[r"C:\A"])));
		assert_eq!(St.visits, [visit(r"C:\ab", 3, 1)]);
		take_in(&mut St, Disk());
		assert_eq!(St.visits, [visit(r"C:\ab", 3, 1)]);
		assert!(!exclude_in(&mut St, &left_out(&[r"C:\A"])), "the same list again");
		assert!(exclude_in(&mut St, &[]));
		assert!(visit_in(&mut St, Path::new(r"C:\a"), 9));
		assert_eq!(St.visits[0], visit(r"C:\a", 9, 1));

	}

	#[test]
	fn a_path_with_a_password_is_not_kept() {

		let Before = snapshot().len();
		record(&Location::Path(PathBuf::from("ftp://user:secret@host/share")));
		assert_eq!(snapshot().len(), Before);

	}
}

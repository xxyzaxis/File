use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

use fw_core::Entry;

#[path = "../../fw-win/src/search/matcher.rs"]
mod matcher;
pub use matcher::Matcher;

pub fn name_matcher(Pattern: &str) -> impl Fn(&str) -> bool + use<> {

	let Matcher = Matcher::new(Pattern);
	move |Name| Matcher.is_match(Name)

}

const NOT_WALKED: &[&str] = &["/proc", "/sys", "/dev"];

#[derive(Debug, Clone)]
pub struct SearchQuery {
	pub root: PathBuf,
	pub pattern: String,
	pub include_hidden: bool,
	pub max_results: usize,
}

#[derive(Debug, Clone)]
pub struct SearchHit {
	pub path: PathBuf,
	pub entry: Entry,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchStats {
	pub dirs_scanned: usize,
	pub entries_scanned: usize,
	pub hits: usize,
	pub skipped_dirs: usize,
	pub truncated: bool,
	pub cancelled: bool,
}

struct Shared<'a> {
	matcher: &'a Matcher,
	include_hidden: bool,
	max: usize,
	stop: &'a AtomicBool,
	reserved: &'a AtomicUsize,
	dirs: &'a AtomicUsize,
	entries: &'a AtomicUsize,
	skipped: &'a AtomicUsize,
	tx: Sender<Vec<SearchHit>>,
}

fn walk<'s>(Sc: &rayon::Scope<'s>, Sh: &'s Shared<'s>, Dir: PathBuf) {

	if Sh.stop.load(Ordering::Relaxed) {
		return;
	}
	let Rd = match std::fs::read_dir(&Dir) {
		Ok(Rd) => Rd,
		Err(E) => {
			if E.kind() != std::io::ErrorKind::PermissionDenied {
				log::debug!("search: {} failed ({E})", Dir.display());
			}
			Sh.dirs.fetch_add(1, Ordering::Relaxed);
			Sh.skipped.fetch_add(1, Ordering::Relaxed);
			return;
		}
	};
	let mut Batch: Vec<SearchHit> = Vec::new();
	let mut Subdirs: Vec<PathBuf> = Vec::new();
	let mut Count = 0usize;
	for Item in Rd {
		if Sh.stop.load(Ordering::Relaxed) {
			break;
		}
		let Ok(De) = Item else { continue };
		Count += 1;
		let FileName = De.file_name();
		let Name = FileName.to_string_lossy();
		if !Sh.include_hidden && Name.starts_with('.') {
			continue;
		}
		let Ok(Kind) = De.file_type() else { continue };
		if Kind.is_dir() {
			let path = De.path();
			if !NOT_WALKED.iter().any(|N| path == Path::new(N)) {
				Subdirs.push(path);
			}
		}
		if Sh.matcher.is_match(&Name) {
			let Link = Kind.is_symlink();
			let path = De.path();
			let Ok(Meta) = (if Link { std::fs::metadata(&path).or_else(|_| De.metadata()) } else { De.metadata() }) else { continue };
			let entry = crate::platform::listing::entry_from(&Name, &Meta, Link);
			if Sh.reserved.fetch_add(1, Ordering::Relaxed) >= Sh.max {
				Sh.stop.store(true, Ordering::Relaxed);
				break;
			}
			Batch.push(SearchHit { path, entry });
			if Batch.len() >= 200usize {
				let _ = Sh.tx.send(std::mem::take(&mut Batch));
			}
		}
	}
	Sh.dirs.fetch_add(1, Ordering::Relaxed);
	Sh.entries.fetch_add(Count, Ordering::Relaxed);
	if !Batch.is_empty() {
		let _ = Sh.tx.send(Batch);
	}
	for Sub in Subdirs {
		Sc.spawn(move |Sc| walk(Sc, Sh, Sub));
	}

}

pub fn search(
	Q: &SearchQuery,
	Cancelled: &dyn Fn() -> bool,
	OnBatch: &mut dyn FnMut(Vec<SearchHit>),
) -> anyhow::Result<SearchStats> {

	anyhow::ensure!(Q.root.is_dir(), crate::tr::tr("Klasör bulunamadı: {path}").replace("{path}", &Q.root.display().to_string()));
	let Matcher = Matcher::new(&Q.pattern);
	let Max = Q.max_results;
	let Stop = AtomicBool::new(false);
	let Reserved = AtomicUsize::new(0);
	let (Dirs, Entries, Skipped) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
	let (Tx, Rx) = channel::<Vec<SearchHit>>();

	let Threads = std::thread::available_parallelism().map_or(4, |N| N.get()).clamp(4, 8);
	let Pool = rayon::ThreadPoolBuilder::new()
		.num_threads(Threads)
		.thread_name(|I| format!("fw-search-{I}"))
		.start_handler(|_| {
			unsafe {
				libc::setpriority(libc::PRIO_PROCESS, 0, 5);
			}
		})
		.build()?;

	let Shared = Shared {
		matcher: &Matcher,
		include_hidden: Q.include_hidden,
		max: Max,
		stop: &Stop,
		reserved: &Reserved,
		dirs: &Dirs,
		entries: &Entries,
		skipped: &Skipped,
		tx: Tx,
	};
	let mut Hits = 0usize;
	let mut WasCancelled = false;
	let mut Emit = |mut B: Vec<SearchHit>, WasCancelled: bool| {
		if WasCancelled || Hits >= Max {
			return;
		}
		B.truncate(Max - Hits);
		Hits += B.len();
		OnBatch(B);
	};
	std::thread::scope(|Ts| {
		let Walker = Ts.spawn(move || {
			if Max > 0 {
				let Sh = &Shared;
				Pool.scope(|Sc| walk(Sc, Sh, Q.root.clone()));
			}
		});
		loop {
			if !WasCancelled && Cancelled() {
				WasCancelled = true;
				Stop.store(true, Ordering::Relaxed);
			}
			match Rx.recv_timeout(Duration::from_millis(10)) {
				Ok(B) => Emit(B, WasCancelled),
				Err(RecvTimeoutError::Timeout) => continue,
				Err(RecvTimeoutError::Disconnected) => break,
			}
		}
		let _ = Walker.join();
	});

	Ok(SearchStats {
		dirs_scanned: Dirs.load(Ordering::Relaxed),
		entries_scanned: Entries.load(Ordering::Relaxed),
		hits: Hits,
		skipped_dirs: Skipped.load(Ordering::Relaxed),
		truncated: !WasCancelled && Reserved.load(Ordering::Relaxed) > Max,
		cancelled: WasCancelled,
	})

}

#[cfg(test)]
mod tests {
	use super::*;

	fn tree(Tag: &str) -> PathBuf {

		let Root = std::env::temp_dir().join(format!("fw-search-{Tag}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(Root.join("a/b/c")).unwrap();
		std::fs::create_dir_all(Root.join("d")).unwrap();
		for F in ["Report.TXT", "a/report2.txt", "a/b/c/deep_report.md", "a/b/notes.txt", "d/İstanbul.txt", "d/other.bin"] {
			std::fs::write(Root.join(F), b"x").unwrap();
		}
		Root

	}

	fn run(Root: &Path, Pat: &str, Max: usize, Hidden: bool) -> (Vec<String>, SearchStats) {

		let Q = SearchQuery { root: Root.to_path_buf(), pattern: Pat.into(), include_hidden: Hidden, max_results: Max };
		let mut Names = Vec::new();
		let St = search(&Q, &|| false, &mut |B| Names.extend(B.into_iter().map(|H| H.entry.name.to_string()))).unwrap();
		Names.sort();
		(Names, St)

	}

	#[test]
	fn substring_case_insensitive_nested() {

		let Root = tree("sub");
		let (N, St) = run(&Root, "REPORT", 100, false);
		assert_eq!(N, vec!["Report.TXT", "deep_report.md", "report2.txt"]);
		assert_eq!(St.hits, 3);
		assert!(St.dirs_scanned >= 5 && !St.truncated && !St.cancelled);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn wildcards_and_turkish_letters() {

		let Root = tree("glob");
		assert_eq!(run(&Root, "*.txt", 100, false).0, vec!["Report.TXT", "notes.txt", "report2.txt", "İstanbul.txt"]);
		assert_eq!(run(&Root, "report?.txt", 100, false).0, vec!["report2.txt"]);
		assert_eq!(run(&Root, "*", 100, false).0.len(), 6 + 4);
		assert_eq!(run(&Root, "istanbul", 100, false).0, vec!["İstanbul.txt"]);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn dot_names_are_hidden_and_links_are_not_followed() {

		let Root = tree("hidden");
		std::fs::create_dir_all(Root.join(".cache/inner")).unwrap();
		std::fs::write(Root.join(".cache/inner/report_cached.txt"), b"x").unwrap();
		std::fs::write(Root.join(".report_dot"), b"x").unwrap();
		std::os::unix::fs::symlink(&Root, Root.join("a/loop_report")).unwrap();
		let (N, _) = run(&Root, "report", 100, false);
		assert_eq!(N, vec!["Report.TXT", "deep_report.md", "loop_report", "report2.txt"]);
		let (N, _) = run(&Root, "report", 100, true);
		assert_eq!(N, vec![".report_dot", "Report.TXT", "deep_report.md", "loop_report", "report2.txt", "report_cached.txt"]);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn a_name_miss_still_descends_into_directories_and_counts_skipped_names() {

		let Root = tree("selective");
		std::fs::write(Root.join(".hidden"), b"x").unwrap();
		std::os::unix::fs::symlink(Root.join("missing"), Root.join("broken.link")).unwrap();
		let (Names, Stats) = run(&Root, "deep_report", 100, false);
		assert_eq!(Names, ["deep_report.md"]);
		assert_eq!((Stats.dirs_scanned, Stats.entries_scanned), (5, 12));
		assert_eq!(run(&Root, "broken", 100, false).0, ["broken.link"]);
		assert_eq!(run(&Root, "absent", 100, false).1.hits, 0);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn max_results_and_cancel() {

		let Root = tree("max");
		let (N, St) = run(&Root, "*.txt", 2, false);
		assert_eq!(N.len(), 2);
		assert!(St.truncated);
		let Q = SearchQuery { root: Root.clone(), pattern: "*".into(), include_hidden: false, max_results: 100 };
		let mut Got = 0;
		let St = search(&Q, &|| true, &mut |B| Got += B.len()).unwrap();
		assert!(St.cancelled);
		assert_eq!(Got, 0);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn streams_in_batches() {

		let Root = std::env::temp_dir().join(format!("fw-search-big-{}", std::process::id()));
		std::fs::create_dir_all(&Root).unwrap();
		for I in 0..450 {
			std::fs::write(Root.join(format!("f{I}.dat")), b"").unwrap();
		}
		let Q = SearchQuery { root: Root.clone(), pattern: ".dat".into(), include_hidden: false, max_results: 10_000 };
		let mut Sizes = Vec::new();
		search(&Q, &|| false, &mut |B| Sizes.push(B.len())).unwrap();
		assert_eq!(Sizes.iter().sum::<usize>(), 450);
		assert!(Sizes.iter().all(|&s| s <= 200usize) && Sizes.len() >= 3);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn a_missing_folder_is_an_error() {

		let Q = SearchQuery { root: "/no/such/folder/here".into(), pattern: "x".into(), include_hidden: false, max_results: 10 };
		assert!(search(&Q, &|| false, &mut |_| {}).is_err());

	}
}

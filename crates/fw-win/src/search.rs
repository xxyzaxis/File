use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use crossbeam_channel::{RecvTimeoutError, Sender, unbounded};
use fw_core::{Entry, attrs};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, GetLastError};
use windows::Win32::Storage::FileSystem::{
	FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
	WIN32_FIND_DATAW,
};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
use windows::core::PCWSTR;

use crate::listing::to_entry;
use crate::wide::{from_wide, long_path};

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

mod matcher;
pub use matcher::Matcher;

pub fn name_matcher(Pattern: &str) -> impl Fn(&str) -> bool + use<> {

	let Matcher = Matcher::new(Pattern);
	move |Name| Matcher.is_match(Name)

}
#[cfg(test)]
use matcher::{fold, glob_match};

pub(crate) fn for_each_raw(Dir: &Path, mut F: impl FnMut(&WIN32_FIND_DATAW)) -> Result<(), u32> {
	for_each_raw_while(Dir, |D| {
		F(D);
		ControlFlow::Continue(())
	})
}

fn for_each_raw_while(Dir: &Path, mut F: impl FnMut(&WIN32_FIND_DATAW) -> ControlFlow<()>) -> Result<(), u32> {

	let mut Pattern = long_path(Dir);
	Pattern.pop();
	if Pattern.last() != Some(&(b'\\' as u16)) {
		Pattern.push(b'\\' as u16);
	}
	Pattern.push(b'*' as u16);
	Pattern.push(0);
	let mut Data = WIN32_FIND_DATAW::default();
	let Handle = unsafe {
		FindFirstFileExW(
			PCWSTR(Pattern.as_ptr()),
			FindExInfoBasic,
			&mut Data as *mut _ as *mut _,
			FindExSearchNameMatch,
			None,
			FIND_FIRST_EX_LARGE_FETCH,
		)
	};
	let Ok(Handle) = Handle else {
		let E = unsafe { GetLastError() };
		return if E == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(E.0) };
	};
	let Res = loop {
		if F(&Data).is_break() {
			break Ok(());
		}
		if unsafe { FindNextFileW(Handle, &mut Data) }.is_err() {
			let E = unsafe { GetLastError() };
			break if E == ERROR_NO_MORE_FILES { Ok(()) } else { Err(E.0) };
		}
	};
	unsafe {
		let _ = FindClose(Handle);
	}
	Res

}

fn is_dot_dir(Name: &[u16; 260]) -> bool {
	Name[0] == b'.' as u16 && (Name[1] == 0 || (Name[1] == b'.' as u16 && Name[2] == 0))
}

fn is_cloud_tag(Tag: u32) -> bool {

	Tag & !0x0000_F000u32 == 0x9000_001Au32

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
	tx: &'a Sender<Vec<SearchHit>>,
}

fn walk<'s>(Sc: &rayon::Scope<'s>, Sh: &'s Shared<'s>, Dir: PathBuf) {

	if Sh.stop.load(Ordering::Relaxed) {
		return;
	}
	let mut Batch: Vec<SearchHit> = Vec::new();
	let mut Subdirs: Vec<PathBuf> = Vec::new();
	let mut Count = 0usize;
	let mut Ascii = [0u8; 260];
	let R = for_each_raw_while(&Dir, |D| {
		if Sh.stop.load(Ordering::Relaxed) {
			return ControlFlow::Break(());
		}
		if is_dot_dir(&D.cFileName) {
			return ControlFlow::Continue(());
		}
		Count += 1;
		let RawAttrs = D.dwFileAttributes;
		if RawAttrs & attrs::HIDDEN != 0 && !Sh.include_hidden {
			return ControlFlow::Continue(());
		}
		let Len = D.cFileName.iter().position(|&U| U == 0 || U > 0x7f).unwrap_or(D.cFileName.len());
		let Decoded;
		let Name = if D.cFileName.get(Len).is_none_or(|&U| U == 0) {
			for (Src, Dst) in D.cFileName[..Len].iter().zip(&mut Ascii[..Len]) {
				*Dst = *Src as u8;
			}
			std::str::from_utf8(&Ascii[..Len]).expect("ASCII file name")
		} else {
			Decoded = from_wide(&D.cFileName);
			&Decoded
		};
		if RawAttrs & attrs::DIRECTORY != 0 && (RawAttrs & attrs::REPARSE_POINT == 0 || is_cloud_tag(D.dwReserved0)) {
			Subdirs.push(Dir.join(Name));
		}
		if Sh.matcher.is_match(Name) {
			if Sh.reserved.fetch_add(1, Ordering::Relaxed) >= Sh.max {
				Sh.stop.store(true, Ordering::Relaxed);
				return ControlFlow::Break(());
			}
			if let Some(entry) = to_entry(D) {
				Batch.push(SearchHit { path: Dir.join(&*entry.name), entry });
				if Batch.len() >= 200usize {
					let _ = Sh.tx.send(std::mem::take(&mut Batch));
				}
			}
		}
		ControlFlow::Continue(())
	});
	Sh.dirs.fetch_add(1, Ordering::Relaxed);
	Sh.entries.fetch_add(Count, Ordering::Relaxed);
	if let Err(Code) = R {
		if Code != ERROR_ACCESS_DENIED.0 {
			log::debug!("search: {} failed ({Code})", Dir.display());
		}
		Sh.skipped.fetch_add(1, Ordering::Relaxed);
	}
	if !Batch.is_empty() {
		let _ = Sh.tx.send(Batch);
	}
	if !Sh.stop.load(Ordering::Relaxed) {
		for Sub in Subdirs {
			Sc.spawn(move |Sc| walk(Sc, Sh, Sub));
		}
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
	let (Tx, Rx) = unbounded::<Vec<SearchHit>>();

	let Threads = std::thread::available_parallelism().map_or(4, |N| N.get()).clamp(4, 8);
	let Pool = rayon::ThreadPoolBuilder::new()
		.num_threads(Threads)
		.thread_name(|I| format!("fw-search-{I}"))
		.start_handler(|_| unsafe {
			let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
		})
		.build()?;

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
		let Walker = Ts.spawn(|| {
			let Tx = Tx;
			if Max > 0 {
				let shared = Shared {
					matcher: &Matcher,
					include_hidden: Q.include_hidden,
					max: Max,
					stop: &Stop,
					reserved: &Reserved,
					dirs: &Dirs,
					entries: &Entries,
					skipped: &Skipped,
					tx: &Tx,
				};
				Pool.scope(|Sc| walk(Sc, &shared, Q.root.clone()));
			}
		});
		loop {
			if !WasCancelled && Cancelled() {
				WasCancelled = true;
				Stop.store(true, Ordering::Relaxed);
			}
			match Rx.recv_timeout(Duration::from_millis(10)) {
				Ok(B) => Emit(B, WasCancelled),
				Err(RecvTimeoutError::Timeout) => {
					if Walker.is_finished() {
						while let Ok(B) = Rx.try_recv() {
							Emit(B, WasCancelled);
						}
						break;
					}
				}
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

	fn run(Root: &Path, Pat: &str, Max: usize) -> (Vec<String>, SearchStats) {

		let Q = SearchQuery { root: Root.to_path_buf(), pattern: Pat.into(), include_hidden: false, max_results: Max };
		let mut Names = Vec::new();
		let St = search(&Q, &|| false, &mut |B| Names.extend(B.into_iter().map(|H| H.entry.name.to_string()))).unwrap();
		Names.sort();
		(Names, St)

	}

	#[test]
	fn substring_case_insensitive_nested() {

		let Root = tree("sub");
		let (N, St) = run(&Root, "REPORT", 100);
		assert_eq!(N, vec!["Report.TXT", "deep_report.md", "report2.txt"]);
		assert_eq!(St.hits, 3);
		assert!(St.dirs_scanned >= 5 && !St.truncated && !St.cancelled);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn wildcards() {

		let Root = tree("glob");
		assert_eq!(run(&Root, "*.txt", 100).0, vec!["Report.TXT", "notes.txt", "report2.txt", "İstanbul.txt"]);
		assert_eq!(run(&Root, "report?.txt", 100).0, vec!["report2.txt"]);
		assert_eq!(run(&Root, "*", 100).0.len(), 6 + 4);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn turkish_case_folding() {

		let Root = tree("tr");
		assert_eq!(run(&Root, "istanbul", 100).0, vec!["İstanbul.txt"]);
		assert_eq!(run(&Root, "İSTANBUL", 100).0, vec!["İstanbul.txt"]);
		std::fs::remove_dir_all(&Root).unwrap();
		assert!(Matcher::new("sarki").is_match("Şarkı listesi.mp3"));
		assert!(Matcher::new("ÖĞRENCİ").is_match("ogrenci.xlsx"));
		assert!(Matcher::new("*cocuk*").is_match("Çocuk.jpg"));
		assert!(!Matcher::new("sarki").is_match("saray.txt"));

	}

	#[test]
	fn arabic_names_are_found_without_hamza() {

		let Root = tree("ar");
		for F in ["d/أحمد.txt", "d/تقرير ٢٠٢٦.txt"] {
			std::fs::write(Root.join(F), b"x").unwrap();
		}
		assert_eq!(run(&Root, "احمد", 100).0, vec!["أحمد.txt"]);
		assert_eq!(run(&Root, "تقرير 2026", 100).0, vec!["تقرير ٢٠٢٦.txt"]);
		assert_eq!(run(&Root, "اح*.txt", 100).0, vec!["أحمد.txt"]);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn persian_names_are_found_with_and_without_the_half_space() {

		let Root = tree("fa");
		std::fs::write(Root.join("d/می\u{200C}خواهم.txt"), b"x").unwrap();
		for Typed in ["میخواهم", "می\u{200C}خواهم", "می*م.txt"] {
			assert_eq!(run(&Root, Typed, 100).0, vec!["می\u{200C}خواهم.txt"], "{Typed}");
		}
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn max_results_and_cancel() {

		let Root = tree("max");
		let (N, St) = run(&Root, "*.txt", 2);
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
	fn arabic_and_plain_spellings_match() {

		assert!(Matcher::new("الكتاب").is_match("ٱلْكِتَاب.pdf"));
		assert!(Matcher::new("sarki").is_match("Şarkı.mp3"));
		assert!(Matcher::new("cafe").is_match("cafe\u{0301}.pdf"));

	}

	#[test]
	fn glob_edge_cases() {

		let G = |P: &str, N: &str| glob_match(&fold(P), &fold(N));
		assert!(G("a*b*c", "aXXbYYc"));
		assert!(!G("a*b*c", "aXXbYY"));
		assert!(G("*", ""));
		assert!(G("?", "x") && !G("?", ""));

	}

	#[test]
	fn early_exit_stops_directory_enumeration_on_max_results_and_cancel() {

		let Root = std::env::temp_dir().join(format!("fw-search-early-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&Root).unwrap();
		for I in 0..200 {
			std::fs::write(Root.join(format!("f{I:03}.txt")), b"").unwrap();
		}

		let mut Seen = 0usize;
		for_each_raw_while(&Root, |_| {
			Seen += 1;
			if Seen >= 5 { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
		})
		.unwrap();
		assert_eq!(Seen, 5);

		let (N, St) = run(&Root, "*.txt", 5);
		assert_eq!(N.len(), 5);
		assert!(St.truncated);
		assert_eq!(St.entries_scanned, 6);

		let ExactDir = Root.join("exact");
		std::fs::create_dir_all(&ExactDir).unwrap();
		for I in 0..5 {
			std::fs::write(ExactDir.join(format!("e{I}.txt")), b"").unwrap();
		}
		let (N, St) = run(&ExactDir, "*.txt", 5);
		assert_eq!(N.len(), 5);
		assert!(!St.truncated);
		assert_eq!(St.entries_scanned, 5);

		let Q = SearchQuery { root: Root.clone(), pattern: "*.txt".into(), include_hidden: false, max_results: 1000 };
		let mut Got = 0usize;
		let St = search(&Q, &|| true, &mut |B| Got += B.len()).unwrap();
		assert!(St.cancelled);
		assert_eq!(Got, 0);

		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn hidden_entries_are_counted_but_skipped_unless_included() {

		use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};

		let Root = std::env::temp_dir().join(format!("fw-search-hidden-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let HiddenDir = Root.join("hidden_dir");
		std::fs::create_dir_all(&HiddenDir).unwrap();
		let Visible = Root.join("visible.txt");
		let Other = Root.join("other.bin");
		let Secret = Root.join("secret_visible.txt");
		let Nested = HiddenDir.join("nested_visible.txt");
		for P in [&Visible, &Other, &Secret, &Nested] {
			std::fs::write(P, b"x").unwrap();
		}
		for P in [&Secret, &HiddenDir] {
			let W = crate::wide::wide(P);
			unsafe {
				SetFileAttributesW(PCWSTR(W.as_ptr()), FILE_ATTRIBUTE_HIDDEN).unwrap();
			}
		}

		let RunHidden = |IncludeHidden: bool| {
			let Q = SearchQuery { root: Root.clone(), pattern: "visible".into(), include_hidden: IncludeHidden, max_results: 100 };
			let mut Names = Vec::new();
			let St = search(&Q, &|| false, &mut |B| Names.extend(B.into_iter().map(|H| H.entry.name.to_string()))).unwrap();
			Names.sort();
			(Names, St)
		};

		let (Names, St) = RunHidden(false);
		assert_eq!(Names, vec!["visible.txt"]);
		assert_eq!(St.dirs_scanned, 1);
		assert_eq!(St.entries_scanned, 4);

		let (Names, St) = RunHidden(true);
		assert_eq!(Names, vec!["nested_visible.txt", "secret_visible.txt", "visible.txt"]);
		assert_eq!(St.dirs_scanned, 2);
		assert_eq!(St.entries_scanned, 5);

		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn dot_dir_and_cloud_tag_helpers_preserve_walk_invariants() {

		let WideBuf = |S: &str| {
			let mut Buf = [0u16; 260];
			for (Dst, U) in Buf.iter_mut().zip(S.encode_utf16()) {
				*Dst = U;
			}
			Buf
		};
		assert!(is_dot_dir(&WideBuf(".")));
		assert!(is_dot_dir(&WideBuf("..")));
		assert!(!is_dot_dir(&WideBuf("...")));
		assert!(!is_dot_dir(&WideBuf(".gitignore")));
		assert!(!is_dot_dir(&WideBuf("a.")));
		assert!(!is_dot_dir(&WideBuf("")));

		for Tag in [0x9000_001A, 0x9000_401A, 0x9000_601A, 0x9000_F01A] {
			assert!(is_cloud_tag(Tag), "{Tag:#x}");
		}
		for Tag in [0xA000_0003, 0xA000_000C, 0x8000_0013, 0] {
			assert!(!is_cloud_tag(Tag), "{Tag:#x}");
		}

	}
}

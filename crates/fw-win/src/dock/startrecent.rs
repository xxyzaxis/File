use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::toasts::{self, Ago};

pub const LIMIT: usize = 6;
pub const SCAN: usize = 40;
const RESOLVE_LIMIT: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
	File(PathBuf),
	App(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
	pub name: String,
	pub source: Source,
	pub at_ms: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
	Ago(Ago),
	Added,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
	pub name: String,
	pub source: Source,
	pub at_ms: i64,
	pub when: When,
}

fn same(a: &Source, b: &Source) -> bool {
	match (a, b) {
		(Source::File(X), Source::File(Y)) => X.as_os_str().eq_ignore_ascii_case(Y.as_os_str()),
		(Source::App(X), Source::App(Y)) => X.eq_ignore_ascii_case(Y),
		_ => false,
	}
}

pub fn choose(mut Candidates: Vec<Candidate>, NowMs: i64, Limit: usize, day_of: impl Fn(i64) -> i64, Exists: impl Fn(&Candidate) -> bool) -> Vec<Pick> {

	Candidates.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
	let Today = day_of(NowMs);
	let mut Out: Vec<Pick> = Vec::new();
	for c in Candidates {
		if Out.len() >= Limit {
			break;
		}
		if c.name.trim().is_empty() || c.at_ms <= 0 || Out.iter().any(|P| same(&P.source, &c.source)) || !Exists(&c) {
			continue;
		}
		let When = match c.source {
			Source::App(_) => When::Added,
			Source::File(_) => When::Ago(toasts::ago((NowMs - c.at_ms) / 1000, Today, day_of(c.at_ms))),
		};
		Out.push(Pick { name: c.name, source: c.source, at_ms: c.at_ms, when: When });
	}
	Out

}

pub fn list_links(Dir: &Path, Scan: usize) -> Vec<(i64, PathBuf)> {

	let Ok(Rd) = std::fs::read_dir(Dir) else { return Vec::new() };
	let mut Links: Vec<(i64, PathBuf)> = Rd
		.filter_map(Result::ok)
		.filter(|E| E.path().extension().is_some_and(|X| X.eq_ignore_ascii_case("lnk")))
		.filter_map(|E| {
			let T = E.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
			Some((T.as_millis() as i64, E.path()))
		})
		.collect();
	Links.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
	Links.truncate(Scan);
	Links

}

pub fn candidates_from(Links: &[(i64, PathBuf)], mut Resolve: impl FnMut(&Path) -> Option<PathBuf>) -> Vec<Candidate> {

	let mut Out: Vec<Candidate> = Vec::new();
	for (AtMs, Link) in Links {
		let Some(Target) = Resolve(Link).filter(|T| !T.as_os_str().is_empty()) else { continue };
		let Some(Name) = Target.file_name().map(|N| N.to_string_lossy().into_owned()) else { continue };
		let Source = Source::File(Target);
		if Out.iter().any(|c| same(&c.source, &Source)) {
			continue;
		}
		Out.push(Candidate { name: Name, source: Source, at_ms: *AtMs });
	}
	Out

}

pub fn is_local(path: &Path) -> bool {

	use windows::Win32::Storage::FileSystem::GetDriveTypeW;
	let S = path.to_string_lossy();
	if S.starts_with(r"\\") {
		return false;
	}
	let b = S.as_bytes();
	if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' {
		return false;
	}
	let Root = crate::wide::wide(format!("{}:\\", b[0] as char));
	matches!(unsafe { GetDriveTypeW(windows::core::PCWSTR(Root.as_ptr())) }, 2 | 3 | 6)

}

pub fn still_there(c: &Candidate) -> bool {
	match &c.source {
		Source::File(P) => is_local(P) && std::fs::metadata(P).is_ok_and(|M| M.is_file()),
		Source::App(_) => true,
	}
}

pub fn recent_dir() -> Option<PathBuf> {
	std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Microsoft").join("Windows").join("Recent"))
}

pub fn recent_tracking_on() -> bool {

	let Dword = |Hive, Key: &str, Value: &str| -> Option<u32> {
		use windows::Win32::System::Registry::{RRF_RT_REG_DWORD, RegGetValueW};
		let (Key, Value) = (crate::wide::wide(Key), crate::wide::wide(Value));
		let mut V = 0u32;
		let mut Len = 4u32;
		unsafe { RegGetValueW(Hive, windows::core::PCWSTR(Key.as_ptr()), windows::core::PCWSTR(Value.as_ptr()), RRF_RT_REG_DWORD, None, Some((&mut V as *mut u32).cast()), Some(&mut Len)) }
			.is_ok()
			.then_some(V)
	};
	use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
	let Policy = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
	if Dword(HKEY_CURRENT_USER, Policy, "NoRecentDocsHistory") == Some(1) || Dword(HKEY_LOCAL_MACHINE, Policy, "NoRecentDocsHistory") == Some(1) {
		return false;
	}
	Dword(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced", "Start_TrackDocs") != Some(0)

}

pub const BATCH: usize = 6;

pub fn gather(Links: &[(i64, PathBuf)], Batch: usize, Want: usize, mut ResolveBatch: impl FnMut(&[(i64, PathBuf)]) -> Option<Vec<Candidate>>, Exists: impl Fn(&Candidate) -> bool) -> Vec<Candidate> {

	let mut Found: Vec<Candidate> = Vec::new();
	let mut There = 0usize;
	for Chunk in Links.chunks(Batch.max(1)) {
		let Some(Got) = ResolveBatch(Chunk) else { break };
		for c in Got {
			if Found.iter().any(|F| same(&F.source, &c.source)) {
				continue;
			}
			if Exists(&c) {
				There += 1;
			}
			Found.push(c);
		}
		if There >= Want {
			break;
		}
	}
	Found

}

pub fn recent_candidates() -> Vec<Candidate> {

	let Some(Dir) = recent_dir() else { return Vec::new() };
	let Links = list_links(&Dir, SCAN);
	if Links.is_empty() {
		return Vec::new();
	}
	let Started = std::time::Instant::now();
	gather(
		&Links,
		BATCH,
		LIMIT,
		|Chunk| {
			let Left = RESOLVE_LIMIT.checked_sub(Started.elapsed())?;
			let Chunk = Chunk.to_vec();
			crate::sta::call(Left, move || candidates_from(&Chunk, |P| crate::shortcut::resolve(P).ok().map(|I| I.target)))
		},
		still_there,
	)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn day_of(Ms: i64) -> i64 {
		Ms.div_euclid(86_400_000i64)
	}

	fn file(Name: &str, AtMs: i64) -> Candidate {
		Candidate { name: Name.into(), source: Source::File(PathBuf::from(format!(r"C:\Docs\{Name}"))), at_ms: AtMs }
	}

	fn app(Name: &str, AtMs: i64) -> Candidate {
		Candidate { name: Name.into(), source: Source::App(format!("{Name}!App")), at_ms: AtMs }
	}

	const NOW: i64 = 20 * 86_400_000i64 + 12 * 3_600_000;

	fn pick(c: Vec<Candidate>) -> Vec<Pick> {
		choose(c, NOW, LIMIT, day_of, |_| true)
	}

	#[test]
	fn the_newest_come_first_and_at_most_six_are_chosen() {

		let c: Vec<Candidate> = (0..10).map(|I| file(&format!("f{I}.txt"), NOW - 1_000 * I)).collect();
		let Got = pick(c);
		assert_eq!(Got.len(), LIMIT);
		let Names: Vec<&str> = Got.iter().map(|P| P.name.as_str()).collect();
		assert_eq!(Names, ["f0.txt", "f1.txt", "f2.txt", "f3.txt", "f4.txt", "f5.txt"]);
		assert_eq!(choose((0..10).map(|I| file(&format!("f{I}"), NOW - I)).collect(), NOW, 2, day_of, |_| true).len(), 2);
		assert!(pick(Vec::new()).is_empty(), "nothing to recommend: an empty list, which hides the section");

	}

	#[test]
	fn a_file_that_is_gone_is_not_recommended_and_the_next_one_takes_its_place() {

		let c: Vec<Candidate> = (0..8).map(|I| file(&format!("f{I}"), NOW - 1_000 * I)).collect();
		let Got = choose(c, NOW, LIMIT, day_of, |c| c.name != "f1" && c.name != "f2");
		let Names: Vec<&str> = Got.iter().map(|P| P.name.as_str()).collect();
		assert_eq!(Names, ["f0", "f3", "f4", "f5", "f6", "f7"]);

	}

	#[test]
	fn each_thing_once_whatever_the_case_of_its_path() {

		let a = file("Report.docx", NOW - 10_000);
		let b = Candidate { source: Source::File(PathBuf::from(r"c:\docs\REPORT.DOCX")), ..file("REPORT.DOCX", NOW - 5_000) };
		let Got = pick(vec![a, b, file("other.txt", NOW - 20_000)]);
		assert_eq!(Got.len(), 2);
		assert_eq!(Got[0].name, "REPORT.DOCX", "the newer reading is the one kept");

	}

	#[test]
	fn a_time_that_was_never_recorded_and_a_blank_name_are_left_out() {

		let Got = pick(vec![file("zero.txt", 0), file("negative.txt", -5), file("  ", NOW - 1), file("fine.txt", NOW - 1)]);
		assert_eq!(Got.len(), 1);
		assert_eq!(Got[0].name, "fine.txt");

	}

	#[test]
	fn the_same_moment_keeps_a_steady_order() {

		let a = pick(vec![file("b.txt", NOW - 5), file("A.txt", NOW - 5), file("c.txt", NOW - 5)]);
		let b = pick(vec![file("c.txt", NOW - 5), file("b.txt", NOW - 5), file("A.txt", NOW - 5)]);
		assert_eq!(a, b);
		assert_eq!(a.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["A.txt", "b.txt", "c.txt"]);

	}

	#[test]
	fn the_second_line_says_how_long_ago_and_yesterday_is_the_day_before_not_the_last_day() {

		let Min = 60_000;
		let Hour = 60 * Min;
		let Got = pick(vec![
			file("now", NOW - 20_000),
			file("min", NOW - 5 * Min),
			file("hours", NOW - 3 * Hour),
			file("evening", NOW - 15 * Hour),
			file("yesterday", NOW - 28 * Hour),
			file("older", NOW - 3 * 86_400_000i64),
		]);
		let When = |N: &str| Got.iter().find(|P| P.name == N).unwrap().when;
		assert_eq!(When("now"), When::Ago(Ago::Now));
		assert_eq!(When("min"), When::Ago(Ago::Minutes(5)));
		assert_eq!(When("hours"), When::Ago(Ago::Hours(3)));
		assert_eq!(When("evening"), When::Ago(Ago::Hours(15)));
		assert_eq!(When("yesterday"), When::Ago(Ago::Yesterday));
		assert_eq!(When("older"), When::Ago(Ago::Date));

	}

	#[test]
	fn a_clock_that_is_behind_the_file_says_now_and_an_app_says_it_was_added() {

		let Got = pick(vec![file("future", NOW + 90_000), app("Paint", NOW - 2 * 86_400_000i64)]);
		assert_eq!(Got[0].name, "future");
		assert_eq!(Got[0].when, When::Ago(Ago::Now));
		assert_eq!(Got[1].when, When::Added, "an app's second line is 'Son eklenen', whatever its age");
		assert_eq!(Got[1].source, Source::App("Paint!App".into()));

	}

	#[test]
	fn files_and_apps_are_ordered_together_by_their_time() {

		let Got = pick(vec![file("old.txt", NOW - 3 * 86_400_000i64), app("New App", NOW - 1_000), file("mid.txt", NOW - 86_400_000i64)]);
		assert_eq!(Got.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["New App", "mid.txt", "old.txt"]);

	}

	#[test]
	fn the_shortcuts_are_listed_newest_first_and_only_the_lnk_files() {

		let Dir = std::env::temp_dir().join(format!("fw-startrecent-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let T0 = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
		for (I, Name) in ["old.lnk", "new.LNK", "mid.lnk", "notes.txt", "another.lnk"].iter().enumerate() {
			let F = std::fs::File::create(Dir.join(Name)).unwrap();
			F.set_modified(T0 + Duration::from_secs([10u64, 300, 100, 999, 200][I])).unwrap();
		}
		let Got = list_links(&Dir, 10);
		let Names: Vec<String> = Got.iter().map(|(_, P)| P.file_name().unwrap().to_string_lossy().into_owned()).collect();
		assert_eq!(Names, ["new.LNK", "another.lnk", "mid.lnk", "old.lnk"]);
		assert_eq!(Got[0].0, 1_700_000_300_000);
		assert_eq!(list_links(&Dir, 2).len(), 2, "the scan is cut");
		assert!(list_links(&Dir.join("nothing here"), 10).is_empty(), "a folder that is not there is an empty list");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_shortcut_that_cannot_be_read_or_points_at_nothing_is_skipped_and_a_target_is_listed_once() {

		let Links = vec![
			(300, PathBuf::from("a.lnk")),
			(200, PathBuf::from("broken.lnk")),
			(150, PathBuf::from("empty.lnk")),
			(100, PathBuf::from("b.lnk")),
			(50, PathBuf::from("dir.lnk")),
		];
		let Got = candidates_from(&Links, |P| match P.to_str().unwrap() {
			"a.lnk" => Some(PathBuf::from(r"C:\Docs\Plan.docx")),
			"broken.lnk" => None,
			"empty.lnk" => Some(PathBuf::new()),
			"b.lnk" => Some(PathBuf::from(r"c:\docs\PLAN.DOCX")),
			_ => Some(PathBuf::from(r"C:\")),
		});
		assert_eq!(Got.len(), 1, "{Got:?}");
		assert_eq!(Got[0].name, "Plan.docx");
		assert_eq!(Got[0].at_ms, 300, "the newer shortcut's time");

	}

	#[test]
	fn the_reading_goes_a_batch_at_a_time_and_stops_when_there_are_enough_files() {

		let Links: Vec<(i64, PathBuf)> = (0..40).map(|I| (1_000 - I, PathBuf::from(format!("l{I}.lnk")))).collect();
		let mut Batches = 0;
		let Got = gather(
			&Links,
			6,
			LIMIT,
			|Chunk| {
				Batches += 1;
				assert!(Chunk.len() <= 6, "a job on the shell thread is a few shortcuts, not forty");
				Some(candidates_from(Chunk, |P| Some(PathBuf::from(format!(r"C:\Docs\{}.txt", P.file_stem().unwrap().to_string_lossy())))))
			},
			|_| true,
		);
		assert_eq!(Batches, 1, "six files are there after the first batch of six");
		assert_eq!(Got.len(), 6);
		let mut Batches = 0;
		let Got = gather(
			&Links,
			6,
			LIMIT,
			|Chunk| {
				Batches += 1;
				Some(candidates_from(Chunk, |P| Some(PathBuf::from(format!(r"C:\Docs\{}.txt", P.file_stem().unwrap().to_string_lossy())))))
			},
			still_there_fake,
		);
		assert!(Batches > 1 && Batches < 7, "{Batches}: not all forty at once");
		assert!(Got.len() < 40);
		assert!(Got.iter().filter(|c| still_there_fake(c)).count() >= LIMIT);

	}

	fn still_there_fake(c: &Candidate) -> bool {
		matches!(&c.source, Source::File(p) if ["3.txt", "7.txt", "9.txt", "1.txt", "5.txt", "0.txt"].iter().any(|e| p.to_string_lossy().ends_with(e)))
	}

	#[test]
	fn a_batch_that_does_not_answer_ends_the_reading_with_what_there_is_and_a_target_is_kept_once_across_batches() {

		let Links: Vec<(i64, PathBuf)> = (0..12).map(|I| (100 - I, PathBuf::from(format!("l{I}.lnk")))).collect();
		let mut N = 0;
		let Got = gather(
			&Links,
			4,
			LIMIT,
			|Chunk| {
				N += 1;
				if N == 3 {
					return None;
				}
				Some(candidates_from(Chunk, |P| {
					let I: usize = P.file_stem().unwrap().to_string_lossy()[1..].parse().unwrap();
					Some(PathBuf::from(if I.is_multiple_of(4) { r"C:\Docs\same-a.txt".to_string() } else if I % 4 == 1 { r"c:\docs\SAME-B.txt".to_string() } else { format!(r"C:\Docs\own{I}.txt") }))
				}))
			},
			|_| false,
		);
		assert_eq!(N, 3, "the third batch did not answer: nothing after it is asked");
		assert_eq!(Got.len(), 6, "{Got:?}");
		assert_eq!(Got.iter().filter(|c| c.name.eq_ignore_ascii_case("same-a.txt")).count(), 1);
		assert_eq!(Got[0].at_ms, 100, "the newest shortcut's reading is the one kept");

	}

	#[test]
	fn network_paths_and_unreadable_roots_are_not_touched() {

		assert!(!is_local(Path::new(r"\\server\share\a.txt")));
		assert!(!is_local(Path::new("relative.txt")));
		assert!(!is_local(Path::new("")));
		assert!(!still_there(&file("x", NOW)), "a file that does not exist");
		assert!(still_there(&app("Paint", NOW)), "an app is checked by whoever knows it");

	}

	#[test]
	fn a_real_file_in_a_temp_folder_is_there_and_a_folder_is_not_recommended() {

		let Dir = std::env::temp_dir().join(format!("fw-startrecent-there-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("sub")).unwrap();
		std::fs::write(Dir.join("doc.txt"), b"x").unwrap();
		let c = |P: PathBuf| Candidate { name: "x".into(), source: Source::File(P), at_ms: 1 };
		assert!(still_there(&c(Dir.join("doc.txt"))));
		assert!(!still_there(&c(Dir.join("sub"))));
		assert!(!still_there(&c(Dir.join("gone.txt"))));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn reads_this_pcs_recent_documents_without_changing_anything() {

		let T = std::time::Instant::now();
		let Candidates = recent_candidates();
		let N = Candidates.len();
		let There = choose(Candidates, 1_000_000_000_000_000, LIMIT, |_| 0, still_there).len();
		eprintln!("recent documents: {N} candidates, {There} chosen, in {} ms", T.elapsed().as_millis());
		assert!(There <= LIMIT);

	}
}

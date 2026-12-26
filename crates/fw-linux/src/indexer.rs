use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State { Building, Ready, Failed }

static STATUS: AtomicU8 = AtomicU8::new(0);
static EXCLUDED: parking_lot::RwLock<Vec<PathBuf>> = parking_lot::RwLock::new(Vec::new());

pub(crate) fn set_excluded(Dirs: &[PathBuf]) { *EXCLUDED.write() = Dirs.to_vec(); }

pub fn start(_roots: Vec<PathBuf>, _dir: PathBuf) {

	let Ready = crate::on_path("baloosearch6") && crate::on_path("timeout");
	STATUS.store(if Ready { 1 } else { 2 }, Ordering::Release);

}
pub fn stop() { STATUS.store(0, Ordering::Release); }
pub fn forget_made_otherwise(_dir: &Path, _left_out: &[String]) {}
pub fn running() -> bool { STATUS.load(Ordering::Acquire) == 1 }

pub fn status() -> Vec<(PathBuf, State, usize, usize)> {

	let State = match STATUS.load(Ordering::Acquire) {
		1 => State::Ready,
		2 => State::Failed,
		_ => return Vec::new(),
	};
	vec![(PathBuf::new(), State, 0, 0)]

}

pub fn local_roots(_hard_drives: bool) -> Vec<PathBuf> { Vec::new() }
pub fn network_roots() -> Vec<PathBuf> { Vec::new() }
pub fn roots_for_letters(_letters: &[String]) -> Vec<PathBuf> { Vec::new() }
pub fn entries_so_far() -> Vec<(PathBuf, usize)> { Vec::new() }
pub fn release_drive(_letter: char) -> usize { 0 }

fn term(Pattern: &str) -> Option<&str> {
	Pattern.split(|C: char| !C.is_alphanumeric())
		.filter(|S| !S.is_empty() && !matches!(*S, "AND" | "OR"))
		.max_by_key(|S| S.len())
}

fn terms(Pattern: &str) -> Vec<String> {

	let Filter = fw_core::namefilter::parse(Pattern);
	if let Some(Word) = term(&Filter.name) {
		return vec![Word.to_owned()];
	}
	let mut Words = Vec::new();
	for Word in Filter.exts.iter().filter_map(|Ext| term(Ext)).take(64) {
		if !Words.is_empty() { Words.push("OR".into()); }
		Words.push(Word.to_owned());
	}
	Words

}

fn visible(path: &Path, Hidden: bool, Excluded: &[PathBuf]) -> bool {
	path.is_absolute() && !Excluded.iter().any(|Dir| path.starts_with(Dir))
		&& path.components().all(|C| match C {
			Component::RootDir => true,
			Component::Normal(Name) => Hidden || !Name.as_encoded_bytes().starts_with(b"."),
			_ => false,
		})
}

fn candidates(Pattern: &str, Under: &Path, Hidden: bool, Max: usize) -> Option<Vec<PathBuf>> {

	if !Under.as_os_str().is_empty() || !running() { return None; }
	if Max == 0 { return Some(Vec::new()); }
	let Words = terms(Pattern);
	if Words.is_empty() { return Some(Vec::new()); }
	let Limit = Max.saturating_mul(4).clamp(128, 4096);
	let Output = Command::new("timeout")
		.args(["-k", "0.2s", "1s", "baloosearch6", "--scope", "filename", "-l"])
		.arg(Limit.to_string()).arg("--").args(Words)
		.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
	if !Output.status.success() { return None; }
	let Excluded = EXCLUDED.read().clone();
	let mut Paths = Vec::new();
	for Line in Output.stdout.split(|B| *B == b'\n') {
		let Ok(Name) = std::str::from_utf8(Line) else { continue };
		let path = Path::new(Name);
		if visible(path, Hidden, &Excluded) && path.file_name().is_some() {
			Paths.push(path.to_owned());
		}
	}
	Some(Paths)

}

pub fn search(Query: &str, Under: &Path, Hidden: bool, Max: usize) -> Option<Vec<PathBuf>> {

	let Matches = crate::search::name_matcher(Query);
	Some(candidates(Query, Under, Hidden, Max)?.into_iter()
		.filter(|P| P.file_name().and_then(|S| S.to_str()).is_some_and(&Matches))
		.take(Max).collect())

}

type Rank<'a> = &'a (dyn Fn(&str) -> Option<i32> + Sync);

pub fn search_ranked(Query: &str, Under: &Path, Hidden: bool, Max: usize, Rank: Rank<'_>) -> Option<Vec<(i32, PathBuf)>> {
	Some(search_ranked_entries(Query, Under, Hidden, false, Max, Rank)?.into_iter()
		.map(|(Score, path, _)| (Score, path)).collect())
}

pub fn search_ranked_entries(Pattern: &str, Under: &Path, Hidden: bool, DirsOnly: bool, Max: usize, Rank: Rank<'_>) -> Option<Vec<(i32, PathBuf, bool)>> {

	let Glob = Pattern.contains(['*', '?']).then(|| crate::search::name_matcher(Pattern));
	let mut Hits: Vec<_> = candidates(Pattern, Under, Hidden, Max)?.into_iter().filter_map(|path| {
		let Name = path.file_name()?.to_str()?;
		if Glob.as_ref().is_some_and(|Matches| !Matches(Name)) { return None; }
		Some((Rank(Name)?, path))
	}).collect();
	Hits.sort_by_key(|(Score, _)| std::cmp::Reverse(*Score));
	Some(Hits.into_iter().filter_map(|(Score, path)| {
		let Dir = path.metadata().ok()?.is_dir();
		(!DirsOnly || Dir).then_some((Score, path, Dir))
	}).take(Max).collect())

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ordinary_folder_search_never_claims_index_coverage() {
		assert!(search("report", Path::new("/tmp"), false, 10).is_none());
	}

	#[test]
	fn baloo_gets_a_literal_word_even_for_a_glob() {

		assert_eq!(term("*.pdf"), Some("pdf"));
		assert_eq!(term("--ação?.md"), Some("ação"));
		assert_eq!(term("*?"), None);
		assert_eq!(terms("ext:png,jpg"), ["png", "OR", "jpg"]);
		assert_eq!(terms("cat -ext:jpeg"), ["cat"]);
		assert_eq!(terms("ext"), ["ext"]);

	}

	#[test]
	fn filter_hidden_ancestors_and_excluded_trees() {

		let Excluded = [PathBuf::from("/home/u/cache")];
		for Name in ["/home/u/.a/x", "/home/u/cache/x", "/home/u/../x", "relative"] {
			assert!(!visible(Path::new(Name), false, &Excluded));
		}
		assert!(visible(Path::new("/home/u/.a/x"), true, &Excluded));
		assert!(visible(Path::new("/home/u/cache2/x"), false, &Excluded));

	}
}

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use fw_core::openrules::{self, OpenRule};
use fw_core::{SortDir, SortKey, SortSpec};

static RULES: RwLock<Option<Arc<Vec<OpenRule>>>> = RwLock::new(None);

static OPEN_ALONE: AtomicBool = AtomicBool::new(false);

pub fn set_open_alone(On: bool) {
	OPEN_ALONE.store(On, Ordering::Relaxed);
}

pub fn opens_with_its_folder(path: &Path) -> bool {
	!OPEN_ALONE.load(Ordering::Relaxed) && crate::neighbours::opens_in_packaged_app(path)
}

pub fn set(Rules: Vec<OpenRule>) {
	if let Ok(mut R) = RULES.write() {
		*R = Some(Arc::new(Rules));
	}
}

pub fn rules() -> Arc<Vec<OpenRule>> {
	RULES.read().ok().and_then(|R| R.clone()).unwrap_or_default()
}

pub fn programs_for(path: &Path) -> Vec<String> {
	match openrules::ext_of(path) {
		Some(Ext) => openrules::programs_for(&rules(), &Ext).to_vec(),
		None => Vec::new(),
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opened {
	Default,
	With(String),
	Fallback { program: String, error: String },
}

pub fn default_for(path: &Path, Rules: &[OpenRule], IsDir: impl Fn(&Path) -> bool) -> Option<String> {

	let Ext = openrules::ext_of(path)?;
	let Program = openrules::default_program(Rules, &Ext)?;
	(!IsDir(path)).then(|| Program.to_string())

}

pub fn open(path: &Path) -> anyhow::Result<Opened> {
	open_in_order(path, fw_core::sort::SortKey::Name, true)
}

pub fn open_in_order(path: &Path, Key: fw_core::sort::SortKey, Ascending: bool) -> anyhow::Result<Opened> {

	let path = crate::wide::openable_path(path)?;
	let path = path.as_path();
	let Some(Program) = default_for(path, &rules(), |P| P.is_dir()) else {
		if opens_with_its_folder(path) {
			if crate::neighbours::opens_in_photos(path) && takes_the_site(Ascending, || crate::fileinfo::zone_blocked(path)) {
				let Item = path.to_path_buf();
				let Property = crate::neighbours::sort_property(Key);
				let Done = crate::sta::call(std::time::Duration::from_secs(30), move || {
					crate::ctxmenu::invoke_default_sorted(windows::Win32::Foundation::HWND::default(), &Item, Property, Ascending)
				});
				match Done {
					Some(Ok(())) => return Ok(Opened::Default),
					Some(Err(E)) => log::warn!("open {path:?} with its sort site: {E:#}. The helper query was tried next"),
					None => log::warn!("open {path:?} with its sort site: the shell did not answer. The helper query was tried next"),
				}
			}
			match crate::neighbours::launch(path, crate::neighbours::sort_property(Key), Ascending) {
				Ok(()) => return Ok(Opened::Default),
				Err(E) => log::warn!("open {path:?} with its folder: {E:#}; opened alone"),
			}
		}
		crate::shell::open(path)?;
		return Ok(Opened::Default);
	};
	match open_in(&Program, path) {
		Ok(()) => Ok(Opened::With(Program)),
		Err(E) => {
			log::warn!("open rules: {Program:?} could not be started for {path:?}: {E:#}");
			crate::shell::open(path)?;
			Ok(Opened::Fallback { program: Program, error: format!("{E:#}") })
		}
	}

}

fn takes_the_site(Ascending: bool, Downloaded: impl FnOnce() -> bool) -> bool {
	!Ascending || Downloaded()
}

pub fn together_or_alone(Files: Vec<std::path::PathBuf>, Own: impl Fn(&Path) -> bool) -> (Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) {

	if Files.iter().filter(|F| !Own(F)).count() < 2 {
		return (Vec::new(), Files);
	}
	let (Alone, Together): (Vec<_>, Vec<_>) = Files.into_iter().partition(|F| Own(F));
	(Together, Alone)

}

fn for_the_player(Files: Vec<std::path::PathBuf>, Plays: impl Fn(&Path) -> bool) -> (Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) {

	if Files.iter().filter(|F| Plays(F)).count() < 2 {
		return (Vec::new(), Files);
	}
	Files.into_iter().partition(|F| Plays(F))

}

pub fn open_many(Files: Vec<std::path::PathBuf>, Sort: SortSpec) {

	let mut Resolved = Vec::with_capacity(Files.len());
	for F in Files {
		match crate::wide::openable_path(&F) {
			Ok(P) => Resolved.push(P),
			Err(E) => log::warn!("open {F:?}: {E:#}"),
		}
	}
	let rules = rules();
	let Ruled = |F: &Path| default_for(F, &rules, |P| P.is_dir()).is_some();
	let (Played, Files) = for_the_player(Resolved, |F| !Ruled(F) && crate::neighbours::opens_in_media_player(F));
	let (Together, Alone) = together_or_alone(Files, |F| Ruled(F) || opens_with_its_folder(F));
	let Left = open_together(Played).into_iter().chain(open_together(Together));
	open_each(Alone.into_iter().chain(Left), Sort, |F, Key, Ascending| {
		match open_in_order(F, Key, Ascending) {
			Ok(_) if F.is_file() => crate::shell::note_recent(F),
			Ok(_) => {}
			Err(E) => log::warn!("open {F:?}: {E:#}"),
		}
	});

}

fn open_together(Files: Vec<std::path::PathBuf>) -> Vec<std::path::PathBuf> {

	if Files.is_empty() {
		return Files;
	}
	let Items = Files.clone();
	let Done = crate::sta::call(std::time::Duration::from_secs(30), move || {
		crate::ctxmenu::invoke_default(windows::Win32::Foundation::HWND::default(), &crate::ctxmenu::ShellTarget::Items(Items))
	});
	match Done {
		Some(Ok(())) => {
			Files.iter().filter(|F| F.is_file()).for_each(|F| crate::shell::note_recent(F));
			return Vec::new();
		}
		Some(Err(E)) => log::warn!("open {} files together: {E:#}; opened one by one", Files.len()),
		None => log::warn!("open {} files together: the shell did not answer; opened one by one", Files.len()),
	}
	Files

}

fn open_each(Files: impl Iterator<Item = std::path::PathBuf>, Sort: SortSpec, mut open: impl FnMut(&Path, SortKey, bool)) {
	for File in Files {
		open(&File, Sort.key, Sort.dir == SortDir::Asc);
	}
}

pub fn open_in(Program: &str, File: &Path) -> anyhow::Result<()> {

	let File = crate::wide::openable_path(File)?;
	crate::shell::run_program(Path::new(Program), &openrules::file_argument(&File), File.parent())

}

#[cfg(test)]
mod tests {
	#[test]
	fn a_downloaded_or_descending_picture_takes_the_site() {

		use super::takes_the_site;
		assert!(takes_the_site(false, || false));
		assert!(takes_the_site(true, || true));
		assert!(!takes_the_site(true, || false));

	}

	use super::*;

	#[test]
	fn each_picture_keeps_the_sort_order_of_its_folder() {

		let Files = [r"C:\photos\b.jpg", r"C:\photos\a.jpg"].map(std::path::PathBuf::from);
		for (Key, Dir, Ascending) in [(SortKey::Name, SortDir::Desc, false), (SortKey::Modified, SortDir::Asc, true)] {
			let Sort = SortSpec { key: Key, dir: Dir, ..Default::default() };
			let mut Seen = Vec::new();
			open_each(Files.clone().into_iter(), Sort, |path, Column, Asc| {
				Seen.push((path.to_owned(), Column, Asc));
			});
			assert_eq!(Seen, Files.clone().map(|p| (p, Key, Ascending)));
		}

	}

	#[test]
	fn files_with_windows_default_open_together_the_rest_alone() {

		use std::path::PathBuf;
		let P = |S: &str| PathBuf::from(S);
		let Own = |F: &Path| F.extension().is_some_and(|E| E == "txt");
		let (Together, Alone) = together_or_alone(vec![P("a.mp3"), P("b.mp3"), P("c.txt"), P("d.flac")], Own);
		assert_eq!(Together, [P("a.mp3"), P("b.mp3"), P("d.flac")]);
		assert_eq!(Alone, [P("c.txt")]);
		let (Together, Alone) = together_or_alone(vec![P("a.mp3"), P("c.txt")], Own);
		assert!(Together.is_empty());
		assert_eq!(Alone, [P("a.mp3"), P("c.txt")]);

	}

	#[test]
	fn songs_go_to_the_player_together_and_apart_from_the_rest() {

		use std::path::PathBuf;
		let List = |Names: &[&str]| Names.iter().map(PathBuf::from).collect::<Vec<_>>();
		let Plays = |F: &Path| F.extension().is_some_and(|E| E == "mp3");
		let (Played, Rest) = for_the_player(List(&["a.mp3", "b.jpg", "c.mp3", "d.txt"]), Plays);
		assert_eq!((Played, Rest), (List(&["a.mp3", "c.mp3"]), List(&["b.jpg", "d.txt"])));
		let (Played, Rest) = for_the_player(List(&["a.mp3", "b.jpg"]), Plays);
		assert_eq!((Played, Rest), (List(&[]), List(&["a.mp3", "b.jpg"])));

	}

	#[test]
	fn with_the_setting_on_no_file_is_opened_with_its_folder() {

		use std::path::PathBuf;
		let Picture = PathBuf::from(r"C:\a\b.jpg");
		set_open_alone(true);
		assert!(!opens_with_its_folder(&Picture), "the setting asks for the file alone");
		set_open_alone(false);
		assert_eq!(opens_with_its_folder(&Picture), crate::neighbours::opens_in_packaged_app(&Picture), "off, the folder comes back");

	}

	fn rule(Exts: &[&str], Programs: &[&str], DoubleClick: bool) -> OpenRule {
		OpenRule { exts: Exts.iter().map(|S| S.to_string()).collect(), programs: Programs.iter().map(|S| S.to_string()).collect(), double_click: DoubleClick, ..Default::default() }
	}

	#[test]
	fn a_double_click_takes_the_users_program_only_for_a_file_of_a_listed_type() {

		let Rules = [rule(&["dll"], &[r"C:\t\dnSpy.exe", r"C:\t\ghidra.bat"], true), rule(&["exe"], &[r"C:\t\ghidra.bat"], false)];
		let File = |_: &Path| false;
		assert_eq!(default_for(Path::new(r"C:\a\Lib.DLL"), &Rules, File), Some(r"C:\t\dnSpy.exe".into()));
		assert_eq!(default_for(Path::new(r"C:\a\notes.txt"), &Rules, File), None);
		assert_eq!(default_for(Path::new(r"C:\a\setup.exe"), &Rules, File), None, "the list leaves the double click to Windows");
		assert_eq!(default_for(Path::new(r"C:\a\README"), &Rules, File), None);
		assert_eq!(default_for(Path::new(r"C:\a\backup.dll"), &Rules, |_| true), None);
		assert_eq!(default_for(Path::new(r"C:\a\Lib.dll"), &[], File), None);

	}

	#[test]
	fn a_dotfile_takes_the_list_for_its_own_name() {

		let Rules = [rule(&["gitignore"], &[r"C:\t\code.exe"], true)];
		let File = |_: &Path| false;
		assert_eq!(default_for(Path::new(r"C:\a\.gitignore"), &Rules, File), Some(r"C:\t\code.exe".into()));
		assert_eq!(default_for(Path::new(r"C:\a\notes.txt"), &Rules, File), None);

	}

	#[test]
	fn a_program_that_is_not_there_is_an_error() {

		let Missing = std::env::temp_dir().join(format!("fw-openrules-{}", std::process::id())).join("no-such-program.exe");
		assert!(open_in(&Missing.to_string_lossy(), Path::new(r"C:\Windows\win.ini")).is_err());

	}
}

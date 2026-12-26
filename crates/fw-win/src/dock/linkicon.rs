use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::model::IconSource;

const REFRESH_AFTER: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkIcon {
	pub file: PathBuf,
	pub index: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartMenuShortcut {
	pub target: PathBuf,
	pub name: String,
	pub icon: Option<LinkIcon>,
	pub has_arguments: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum OwnAppIcon {
	#[default]
	Unset,
	Default,
	Custom(LinkIcon),
}

#[derive(Default)]
struct Index {
	shortcuts: Vec<StartMenuShortcut>,
	built_at: Option<Instant>,
	building: bool,
	own_app_icon: OwnAppIcon,
}

fn index() -> &'static Mutex<Index> {

	static INDEX: OnceLock<Mutex<Index>> = OnceLock::new();
	INDEX.get_or_init(Mutex::default)

}

pub fn program_key(P: &Path) -> String {
	P.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

pub fn custom_icon_of(Target: &Path, IconFile: &str, IconIndex: i32, Exists: impl Fn(&Path) -> bool) -> Option<LinkIcon> {

	let IconFile = IconFile.trim().trim_matches('"');
	if IconFile.is_empty() || Target.as_os_str().is_empty() {
		return None;
	}
	let File = PathBuf::from(IconFile);
	if program_key(&File) == program_key(Target) && IconIndex == 0 {
		return None;
	}
	Exists(&File).then_some(LinkIcon { file: File, index: IconIndex })

}

pub fn icon_source(Icon: &LinkIcon) -> IconSource {

	let IsIco = Icon.file.extension().is_some_and(|E| E.eq_ignore_ascii_case("ico"));
	if IsIco { IconSource::File(Icon.file.clone()) } else { IconSource::Resource { file: Icon.file.clone(), index: Icon.index } }

}

pub fn is_own_program(Program: &Path) -> bool {
	Program.file_name().is_some_and(|N| N.eq_ignore_ascii_case("foldwick.exe"))
}

fn own_app_icon_of(Wanted: Option<&str>, ForceDefault: bool, Exists: impl Fn(&Path) -> bool) -> OwnAppIcon {
	match Wanted.map(str::trim).filter(|W| !W.is_empty()) {
		Some(W) => {
			let File = PathBuf::from(W);
			if Exists(&File) {
				OwnAppIcon::Custom(LinkIcon { file: File, index: 0 })
			} else if ForceDefault {
				OwnAppIcon::Default
			} else {
				OwnAppIcon::Unset
			}
		}
		None if ForceDefault => OwnAppIcon::Default,
		None => OwnAppIcon::Unset,
	}
}

pub fn set_own_app_icon(Wanted: Option<&str>, ForceDefault: bool) {

	let Next = own_app_icon_of(Wanted, ForceDefault, |P| !crate::folder_custom::icon_on_another_computer(P, None) && P.is_file());
	if let Ok(mut Ix) = index().lock() {
		Ix.own_app_icon = Next;
	}

}

pub fn own_app_icon_override() -> Option<Option<IconSource>> {

	let Ix = index().lock().ok()?;
	match &Ix.own_app_icon {
		OwnAppIcon::Unset => None,
		OwnAppIcon::Default => Some(None),
		OwnAppIcon::Custom(Icon) => Some(Some(icon_source(Icon))),
	}

}

pub fn refresh_now() {
	rebuild();
}

pub fn start_menu_icon(Program: &Path) -> Option<IconSource> {

	let Key = program_key(Program);
	if !Key.ends_with(".exe") {
		return None;
	}
	let mut Ix = index().lock().ok()?;
	if is_own_program(Program) {
		match &Ix.own_app_icon {
			OwnAppIcon::Custom(Icon) => return Some(icon_source(Icon)),
			OwnAppIcon::Default => return None,
			OwnAppIcon::Unset => {}
		}
	}
	let Stale = Ix.built_at.is_none_or(|T| T.elapsed() >= REFRESH_AFTER);
	if Stale && !Ix.building {
		Ix.building = true;
		let Spawned = std::thread::Builder::new().name("dock-link-icons".into()).spawn(rebuild);
		if Spawned.is_err() {
			Ix.building = false;
		}
	}
	own_icon(&Ix.shortcuts, Program).map(|Icon| icon_source(&Icon))

}

fn program_stem(Program: &Path) -> String {

	let Key = program_key(Program);
	let File = Key.rsplit('\\').next().unwrap_or(&Key);
	File.strip_suffix(".exe").unwrap_or(File).to_string()

}

pub fn own_icon(Shortcuts: &[StartMenuShortcut], Program: &Path) -> Option<LinkIcon> {

	let Key = program_key(Program);
	let mut Own: Vec<&StartMenuShortcut> = Shortcuts.iter().filter(|S| !S.has_arguments && program_key(&S.target) == Key).collect();
	if Own.len() > 1 {
		let Stem = program_stem(Program);
		Own.retain(|S| S.name.to_lowercase() == Stem);
	}
	match Own.as_slice() {
		[One] => One.icon.clone(),
		_ => None,
	}

}

fn rebuild() {

	let mut Found = Vec::new();
	for Root in crate::apps_direct::start_menu_roots() {
		collect(&Root, 4usize, &mut Found);
	}
	if let Ok(mut Ix) = index().lock() {
		Ix.shortcuts = Found;
		Ix.built_at = Some(Instant::now());
		Ix.building = false;
	}

}

fn collect(Dir: &Path, Depth: usize, Found: &mut Vec<StartMenuShortcut>) {

	let Ok(Entries) = std::fs::read_dir(Dir) else { return };
	for Entry in Entries.flatten() {
		let path = Entry.path();
		let Ok(Kind) = Entry.file_type() else { continue };
		if Kind.is_dir() {
			if Depth > 0 {
				collect(&path, Depth - 1, Found);
			}
			continue;
		}
		if !path.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk")) {
			continue;
		}
		let Some(Facts) = super::pins::read_link(&path) else { continue };
		Found.push(StartMenuShortcut {
			target: Facts.target.clone(),
			name: path.file_stem().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default(),
			icon: custom_icon_of(&Facts.target, &Facts.icon_file, Facts.icon_index, |P| !crate::folder_custom::icon_on_another_computer(P, None) && P.is_file()),
			has_arguments: !Facts.args.trim().is_empty(),
		});
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_shortcut_with_its_own_picture_names_it() {

		let Target = Path::new(r"C:\Apps\Player\player.exe");
		let Got = custom_icon_of(Target, r"C:\Users\u\AppData\Roaming\player\icons\official.ico", 0, |_| true);
		assert_eq!(Got, Some(LinkIcon { file: PathBuf::from(r"C:\Users\u\AppData\Roaming\player\icons\official.ico"), index: 0 }));
		assert_eq!(icon_source(&Got.unwrap()), IconSource::File(PathBuf::from(r"C:\Users\u\AppData\Roaming\player\icons\official.ico")));

	}

	#[test]
	fn the_programs_own_first_icon_is_not_a_custom_one() {

		let Target = Path::new(r"C:\Apps\Player\player.exe");
		assert_eq!(custom_icon_of(Target, r"c:/apps/player/PLAYER.EXE", 0, |_| true), None);
		assert_eq!(custom_icon_of(Target, "", 0, |_| true), None);
		let Other = custom_icon_of(Target, r"C:\Apps\Player\player.exe", 3, |_| true).unwrap();
		assert_eq!(icon_source(&Other), IconSource::Resource { file: PathBuf::from(r"C:\Apps\Player\player.exe"), index: 3 });

	}

	#[test]
	fn a_picture_that_is_gone_is_ignored() {

		let Target = Path::new(r"C:\Apps\Player\player.exe");
		assert_eq!(custom_icon_of(Target, r"C:\gone.ico", 0, |_| false), None);

	}

	#[test]
	fn only_programs_are_looked_up() {
		assert_eq!(start_menu_icon(Path::new(r"C:\Users\u\Pictures\cat.png")), None);
	}

	#[test]
	fn a_shortcut_that_opens_a_site_does_not_give_the_browser_its_icon() {

		let Firefox = Path::new(r"C:\Program Files\Mozilla Firefox\firefox.exe");
		let D2l = LinkIcon { file: PathBuf::from(r"C:\Users\u\AppData\Local\Mozilla\firefox\icons\d2l.ico"), index: 0 };
		let Shortcuts = [
			StartMenuShortcut { target: Firefox.into(), name: "Firefox".into(), icon: None, has_arguments: false },
			StartMenuShortcut { target: Firefox.into(), name: "D2L".into(), icon: Some(D2l.clone()), has_arguments: true },
		];
		assert_eq!(own_icon(&Shortcuts, Firefox), None, "the dock draws firefox.exe's own icon, as the file list does");

	}

	#[test]
	fn the_programs_own_shortcut_still_gives_its_icon() {

		let Program = Path::new(r"C:\Apps\ytm-rs\ytm-rs.exe");
		let Chosen = LinkIcon { file: PathBuf::from(r"C:\Users\u\AppData\Roaming\ytm-rs\data\icons\official.ico"), index: 0 };
		let Shortcuts = [StartMenuShortcut { target: Program.into(), name: "ytm-rs".into(), icon: Some(Chosen.clone()), has_arguments: false }];
		assert_eq!(own_icon(&Shortcuts, Program), Some(Chosen));

	}

	#[test]
	fn when_several_shortcuts_start_a_program_the_one_named_after_it_decides() {

		let Program = Path::new(r"C:\Program Files\Mozilla Firefox\firefox.exe");
		let Firefox = LinkIcon { file: PathBuf::from(r"C:\Program Files\Mozilla Firefox\firefox.exe"), index: 3 };
		let D2l = LinkIcon { file: PathBuf::from(r"C:\Users\u\AppData\Local\Mozilla\firefox\icons\d2l.ico"), index: 0 };
		let Shortcuts = [
			StartMenuShortcut { target: Program.into(), name: "Firefox".into(), icon: Some(Firefox.clone()), has_arguments: false },
			StartMenuShortcut { target: Program.into(), name: "D2L".into(), icon: Some(D2l), has_arguments: false },
		];
		assert_eq!(own_icon(&Shortcuts, Program), Some(Firefox), "Firefox.lnk stands for firefox.exe, D2L.lnk does not");

	}

	#[test]
	fn own_app_icon_override_tracks_custom_default_and_unset_states() {

		assert!(is_own_program(Path::new(r"C:\Users\u\AppData\Local\foldwick\current\foldwick.exe")));
		assert!(is_own_program(Path::new(r"C:\Apps\FOLDWICK.EXE")));
		assert!(!is_own_program(Path::new(r"C:\Apps\notepad.exe")));

		assert_eq!(own_app_icon_of(None, false, |_| true), OwnAppIcon::Unset);
		assert_eq!(own_app_icon_of(None, true, |_| true), OwnAppIcon::Default);
		assert_eq!(own_app_icon_of(Some("   "), true, |_| true), OwnAppIcon::Default);
		assert_eq!(
			own_app_icon_of(Some(r" C:\icons\rf.ico "), true, |_| true),
			OwnAppIcon::Custom(LinkIcon { file: PathBuf::from(r"C:\icons\rf.ico"), index: 0 })
		);
		assert_eq!(own_app_icon_of(Some(r"C:\icons\missing.ico"), true, |_| false), OwnAppIcon::Default);
		assert_eq!(own_app_icon_of(Some(r"C:\icons\missing.ico"), false, |_| false), OwnAppIcon::Unset);

	}
}

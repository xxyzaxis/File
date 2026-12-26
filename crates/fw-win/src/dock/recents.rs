use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::model::{DockApp, DockItem};
use super::ownpins::{self, LaunchRec, OwnPin};

pub const FILE: &str = "dock-recents.json";
pub const KEPT: usize = 12;
pub const SHOWN: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
	pub key: String,
	pub app: OwnPin,
	pub used_ms: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct RecentFile {
	#[serde(default)]
	apps: Vec<Recent>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Noted {
	Nothing,
	Order,
	Apps,
}

fn is_never_recent(Text: &str) -> bool {

	let Text = Text.to_lowercase();
	Text.contains("lockapp") || Text.contains("searchhost")

}

fn app_is_never_recent(App: &DockApp) -> bool {
	is_never_recent(&App.key)
		|| is_never_recent(&App.name)
		|| App.launch.as_ref().is_some_and(|launch| match launch {
			super::model::Launch::Exe { path, .. } | super::model::Launch::Link(path) => is_never_recent(&path.to_string_lossy()),
			super::model::Launch::Packaged(Id) => is_never_recent(Id),
		})
}

fn recent_is_never_recent(Recent: &Recent) -> bool {
	is_never_recent(&Recent.key)
		|| is_never_recent(&Recent.app.name)
		|| Recent.app.aumid.as_deref().is_some_and(is_never_recent)
		|| Recent.app.exe.as_deref().is_some_and(is_never_recent)
		|| match &Recent.app.launch {
			LaunchRec::Exe { path, .. } | LaunchRec::Link { path } => is_never_recent(&path.to_string_lossy()),
			LaunchRec::Packaged { id: Id } => is_never_recent(Id),
		}
}

pub fn note(List: &mut Vec<Recent>, Items: &[DockItem], NowMs: u64) -> Noted {

	let Before: Vec<String> = List.iter().map(|R| R.key.clone()).collect();
	List.retain(|R| !recent_is_never_recent(R));
	for Item in Items {
		let DockItem::App(App) = Item else { continue };
		if !App.running() || app_is_never_recent(App) {
			continue;
		}
		match List.iter_mut().find(|R| R.key == App.key) {
			Some(Known) => {
				if App.active {
					Known.used_ms = NowMs;
				}
			}
			None => {
				if let Some(Pin) = ownpins::pin_from_app(App) {
					List.push(Recent { key: App.key.clone(), app: Pin, used_ms: NowMs });
				}
			}
		}
	}
	List.sort_by(|a, B| B.used_ms.cmp(&a.used_ms));
	List.truncate(KEPT);
	let After: Vec<&str> = List.iter().map(|R| R.key.as_str()).collect();
	if Before.iter().map(String::as_str).eq(After.iter().copied()) {
		return Noted::Nothing;
	}
	let mut a: Vec<&str> = Before.iter().map(String::as_str).collect();
	let mut B = After;
	a.sort_unstable();
	B.sort_unstable();
	if a == B { Noted::Order } else { Noted::Apps }

}

fn same_app(a: &DockApp, R: &Recent) -> bool {
	a.key == R.key
		|| R.app.aumid.as_deref() == Some(a.key.as_str())
		|| R.app.exe.as_deref() == Some(a.key.as_str())
		|| a.launch.as_ref().is_some_and(|L| *L == R.app.to_pinned().launch)
}

pub fn idle(List: &[Recent], Items: &[DockItem], Elsewhere: &[String], Limit: usize) -> Vec<DockApp> {

	let Shown: Vec<&DockApp> = Items.iter().filter_map(|I| if let DockItem::App(a) = I { Some(a) } else { None }).collect();
	List.iter()
		.filter(|R| !recent_is_never_recent(R) && !Elsewhere.contains(&R.key) && !Shown.iter().any(|a| same_app(a, R)))
		.take(Limit)
		.map(|R| {
			let Pin = R.app.to_pinned();
			DockApp { key: R.key.clone(), name: Pin.name, pinned: false, launch: Some(Pin.launch), icon: Pin.icon, windows: Vec::new(), active: false }
		})
		.collect()

}

pub fn place(mut Items: Vec<DockItem>, Recent: Vec<DockApp>) -> Vec<DockItem> {

	if Recent.is_empty() {
		return Items;
	}
	let PlacesAt = Items.iter().position(|I| matches!(I, DockItem::Place(_))).unwrap_or(Items.len());
	let Lined = PlacesAt > 0 && matches!(Items[PlacesAt - 1], DockItem::Separator);
	let At = if Lined { PlacesAt - 1 } else { PlacesAt };
	let mut Add = Vec::with_capacity(Recent.len() + 2);
	if At > 0 && !matches!(Items[At - 1], DockItem::Separator) {
		Add.push(DockItem::Separator);
	}
	Add.extend(Recent.into_iter().map(DockItem::App));
	if !Lined && PlacesAt < Items.len() {
		Add.push(DockItem::Separator);
	}
	Items.splice(At..At, Add);
	Items

}

pub fn load(path: &Path, Exists: impl Fn(&Path) -> bool) -> Vec<Recent> {

	let Ok(Text) = std::fs::read_to_string(path) else { return Vec::new() };
	let File: RecentFile = serde_json::from_str(Text.trim_start_matches('\u{feff}')).unwrap_or_default();
	let mut Apps: Vec<Recent> = File
		.apps
		.into_iter()
		.filter(|R| !recent_is_never_recent(R))
		.filter(|R| match &R.app.launch {
			LaunchRec::Exe { path, .. } | LaunchRec::Link { path } => Exists(path),
			LaunchRec::Packaged { .. } => true,
		})
		.collect();
	Apps.sort_by(|a, B| B.used_ms.cmp(&a.used_ms));
	Apps.truncate(KEPT);
	Apps

}

pub fn save(path: &Path, List: &[Recent]) -> std::io::Result<()> {

	if let Some(Dir) = path.parent() {
		std::fs::create_dir_all(Dir)?;
	}
	let Text = serde_json::to_string_pretty(&RecentFile { apps: List.to_vec() }).map_err(std::io::Error::other)?;
	let Tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
	{
		let mut F = std::fs::File::create(&Tmp)?;
		F.write_all(Text.as_bytes())?;
		F.sync_all()?;
	}
	std::fs::rename(&Tmp, path).inspect_err(|_| {
		let _ = std::fs::remove_file(&Tmp);
	})

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dock::model::{IconSource, Launch, Place};
	use std::path::PathBuf;

	fn app(Name: &str, Pinned: bool, Windows: &[isize], Active: bool) -> DockItem {

		let path = PathBuf::from(format!(r"c:\apps\{Name}.exe"));
		DockItem::App(DockApp {
			key: path.to_string_lossy().to_lowercase(),
			name: Name.into(),
			pinned: Pinned,
			launch: Some(Launch::Exe { path: path.clone(), args: String::new() }),
			icon: IconSource::File(path),
			windows: Windows.to_vec(),
			active: Active,
		})

	}

	fn names(Items: &[DockItem]) -> Vec<String> {
		Items
			.iter()
			.map(|I| match I {
				DockItem::App(a) => a.name.clone(),
				DockItem::Separator => "|".into(),
				DockItem::Place(_) => "place".into(),
			})
			.collect()
	}

	fn keys(List: &[Recent]) -> Vec<&str> {
		List.iter().map(|R| R.app.name.as_str()).collect()
	}

	#[test]
	fn running_apps_are_noted_and_the_one_in_front_is_the_newest() {

		let mut List = Vec::new();
		assert_eq!(note(&mut List, &[app("a", false, &[1], false), app("b", true, &[2], false)], 100), Noted::Apps);
		assert_eq!(keys(&List), ["a", "b"]);
		assert_eq!(note(&mut List, &[app("a", false, &[1], false), app("b", true, &[2], false)], 200), Noted::Nothing);
		assert_eq!(note(&mut List, &[app("a", false, &[1], false), app("b", true, &[2], true)], 300), Noted::Order);
		assert_eq!(keys(&List), ["b", "a"]);
		assert_eq!(note(&mut List, &[app("b", true, &[2], true)], 400), Noted::Nothing);
		assert_eq!(List[0].used_ms, 400);
		let mut Dead = app("ghost", false, &[9], true);
		if let DockItem::App(a) = &mut Dead {
			a.launch = None;
		}
		assert_eq!(note(&mut List, &[app("idle", true, &[], false), Dead, DockItem::Separator, DockItem::Place(Place::RecycleBin)], 500), Noted::Nothing);
		assert_eq!(keys(&List), ["b", "a"]);

	}

	#[test]
	fn the_lock_screen_is_never_a_recent_app() {

		let mut List = Vec::new();
		assert_eq!(note(&mut List, &[app("LockApp", false, &[1], true), app("a", false, &[2], true)], 100), Noted::Apps);
		assert_eq!(keys(&List), ["a"]);
		assert_eq!(idle(&List, &[], &[], SHOWN).iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["a"]);
		let mut Saved = List[0].clone();
		Saved.key = "microsoft.lockapp_cw5n1h2txyewy!lockapp".into();
		Saved.app.name = "LockApp".into();
		Saved.used_ms = 200;
		List.push(Saved);
		assert!(idle(&List, &[], &[], SHOWN).iter().all(|a| a.name != "LockApp"), "never shown");
		let Dir = std::env::temp_dir().join(format!("fw-recents-lock-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		let path = Dir.join(FILE);
		save(&path, &List).unwrap();
		assert_eq!(keys(&load(&path, |_| true)), ["a"], "dropped on load");
		let _ = std::fs::remove_dir_all(&Dir);
		assert_eq!(note(&mut List, &[], 300), Noted::Apps);
		assert_eq!(keys(&List), ["a"], "dropped on note");

	}

	#[test]
	fn windows_search_is_never_a_recent_app() {

		let mut List = Vec::new();
		assert_eq!(note(&mut List, &[app("SearchHost", false, &[1], true), app("a", false, &[2], true)], 100), Noted::Apps);
		assert_eq!(keys(&List), ["a"]);
		assert_eq!(idle(&List, &[], &[], SHOWN).iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["a"]);
		let mut Saved = List[0].clone();
		Saved.key = r"c:\windows\systemapps\microsoftwindows.client.cbs_cw5n1h2txyewy\searchhost.exe".into();
		Saved.app.name = "Search".into();
		Saved.used_ms = 200;
		List.push(Saved);
		assert!(idle(&List, &[], &[], SHOWN).iter().all(|a| a.name != "Search"), "never shown");
		let Dir = std::env::temp_dir().join(format!("fw-recents-search-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		let path = Dir.join(FILE);
		save(&path, &List).unwrap();
		assert_eq!(keys(&load(&path, |_| true)), ["a"], "dropped on load");
		let _ = std::fs::remove_dir_all(&Dir);
		assert_eq!(note(&mut List, &[], 300), Noted::Apps);
		assert_eq!(keys(&List), ["a"], "dropped on note");

	}

	#[test]
	fn only_the_newest_are_kept() {

		let mut List = Vec::new();
		for N in 0..(KEPT as u64 + 3) {
			note(&mut List, &[app(&format!("app{N}"), false, &[1], true)], 1000 + N);
		}
		assert_eq!(List.len(), KEPT);
		assert_eq!(List[0].app.name, format!("app{}", KEPT + 2), "the newest first");
		assert!(!List.iter().any(|r| r.app.name == "app0"), "the oldest fell off");

	}

	#[test]
	fn recent_apps_are_those_the_island_does_not_show_already() {

		let mut List = Vec::new();
		for (N, Name) in ["old", "pinned", "running", "other-monitor", "newest"].iter().enumerate() {
			note(&mut List, &[app(Name, false, &[1], true)], 100 + N as u64);
		}
		let Items = [app("pinned", true, &[], false), app("running", false, &[5], false)];
		let Elsewhere = [r"c:\apps\other-monitor.exe".to_string()];
		let Got: Vec<String> = idle(&List, &Items, &Elsewhere, SHOWN).into_iter().map(|a| a.name).collect();
		assert_eq!(Got, ["newest", "old"]);
		let First = &idle(&List, &Items, &Elsewhere, SHOWN)[0];
		assert!(!First.pinned && !First.running() && First.launch.is_some());
		assert_eq!(idle(&List, &[], &[], 2).len(), 2);

	}

	#[test]
	fn a_pin_known_by_its_program_or_what_it_starts_is_not_shown_twice() {

		let mut List = Vec::new();
		note(&mut List, &[app("chrome", false, &[1], true)], 100);
		let mut ByExe = app("Google Chrome", true, &[], false);
		if let DockItem::App(a) = &mut ByExe {
			a.key = r"c:\apps\chrome.exe".into();
			a.launch = Some(Launch::Link(PathBuf::from(r"c:\pins\Google Chrome.lnk")));
		}
		assert!(idle(&List, &[ByExe], &[], SHOWN).is_empty());
		let mut ByLaunch = app("chrome", true, &[], false);
		if let DockItem::App(a) = &mut ByLaunch {
			a.key = "some.app.id".into();
		}
		assert!(idle(&List, &[ByLaunch], &[], SHOWN).is_empty());

	}

	#[test]
	fn the_recent_apps_stand_after_the_apps_and_before_the_places() {

		let Recent = |names: &[&str]| -> Vec<DockApp> {
			names.iter().filter_map(|N| if let DockItem::App(a) = app(N, false, &[], false) { Some(a) } else { None }).collect()
		};
		let Bin = DockItem::Place(Place::RecycleBin);
		let Items = vec![app("p", true, &[], false), app("r", false, &[1], false), DockItem::Separator, Bin.clone()];
		assert_eq!(names(&place(Items.clone(), Recent(&["x", "y"]))), ["p", "r", "|", "x", "y", "|", "place"]);
		assert_eq!(place(Items.clone(), Vec::new()), Items);
		assert_eq!(names(&place(vec![app("p", true, &[], false)], Recent(&["x"]))), ["p", "|", "x"]);
		assert_eq!(names(&place(vec![Bin.clone()], Recent(&["x"]))), ["x", "|", "place"]);
		assert_eq!(names(&place(Vec::new(), Recent(&["x"]))), ["x"]);

	}

	#[test]
	fn the_file_comes_back_as_it_was_written_without_the_programs_that_are_gone() {

		let Dir = std::env::temp_dir().join(format!("fw-recents-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		let path = Dir.join(FILE);
		let mut List = Vec::new();
		note(&mut List, &[app("kept", false, &[1], true)], 100);
		note(&mut List, &[app("gone", false, &[1], true)], 200);
		save(&path, &List).unwrap();
		assert_eq!(load(&path, |_| true), List);
		let Left = load(&path, |P| !P.to_string_lossy().contains("gone"));
		assert_eq!(keys(&Left), ["kept"]);
		assert!(load(&Dir.join("none.json"), |_| true).is_empty());
		std::fs::write(&path, "not json").unwrap();
		assert!(load(&path, |_| true).is_empty());
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

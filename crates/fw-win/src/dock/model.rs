use std::path::{Path, PathBuf};

use crate::tasklist::{Relaunch, Task};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
	Link(PathBuf),
	Exe { path: PathBuf, args: String },
	Packaged(String),
}

impl Launch {
	pub fn file(&self) -> Option<&std::path::Path> {
		match self {
			Launch::Link(p) | Launch::Exe { path: p, .. } => Some(p),
			Launch::Packaged(_) => None,
		}
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IconSource {
	File(PathBuf),
	Resource { file: PathBuf, index: i32 },
	Packaged(String),
	Shell(String),
	Window(isize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedApp {
	pub name: String,
	pub aumid: Option<String>,
	pub exe: Option<String>,
	pub launch: Launch,
	pub icon: IconSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
	RecycleBin,
	Downloads,
	TaskManager,
}

pub fn recycle_bin_icon(Full: bool) -> Option<IconSource> {

	use windows::Win32::System::Registry::{HKEY_CLASSES_ROOT, HKEY_CURRENT_USER};
	const CLSID: &str = "{645FF040-5081-101B-9F08-00AA002F954E}";
	let Value = if Full { "full" } else { "empty" };
	let User = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{CLSID}\DefaultIcon");
	let Machine = format!(r"CLSID\{CLSID}\DefaultIcon");
	let Text = crate::bench::reg_string(HKEY_CURRENT_USER, &User, Value).or_else(|| crate::bench::reg_string(HKEY_CLASSES_ROOT, &Machine, Value))?;
	let Text = Text.split(char::from(0)).next().unwrap_or_default();
	let (File, Index) = crate::tasklist::icon_resource(&crate::localized::expand_env(Text))?;
	Some(IconSource::Resource { file: File, index: Index })

}

impl Place {
	pub fn icon_source(self) -> IconSource {
		match self {
			Place::RecycleBin => IconSource::Shell("shell:RecycleBinFolder".into()),
			Place::Downloads => match crate::known::KnownFolder::Downloads.path() {
				Some(p) => IconSource::File(p),
				None => IconSource::Shell("shell:Downloads".into()),
			},
			Place::TaskManager => IconSource::File(super::taskmgr::system_dir().join(super::taskmgr::PROGRAM)),
		}
	}

	pub fn open_argument(self) -> String {
		match self {
			Place::RecycleBin => "shell:RecycleBinFolder".into(),
			Place::Downloads => crate::known::KnownFolder::Downloads.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "shell:Downloads".into()),
			Place::TaskManager => "taskmgr".into(),
		}
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockApp {
	pub key: String,
	pub name: String,
	pub pinned: bool,
	pub launch: Option<Launch>,
	pub icon: IconSource,
	pub windows: Vec<isize>,
	pub active: bool,
}

impl DockApp {
	pub fn running(&self) -> bool {
		!self.windows.is_empty()
	}

	pub fn icon_chain(&self) -> Vec<IconSource> {

		let mut Chain = vec![self.icon.clone()];
		let Same = |a: &IconSource, b: &IconSource| match (a, b) {
			(IconSource::Packaged(X), IconSource::Packaged(Y)) => X.eq_ignore_ascii_case(Y),
			_ => a == b,
		};
		let mut Add = |S: IconSource| {
			if !Chain.iter().any(|c| Same(c, &S)) {
				Chain.push(S);
			}
		};
		for &W in self.windows.iter().take(3) {
			Add(IconSource::Window(W));
		}
		let ChosenPicture = matches!(&self.icon, IconSource::File(p) if super::iconload::is_picture_file(p));
		if looks_packaged(&self.key) && !ChosenPicture {
			Add(IconSource::Packaged(self.key.clone()));
		}
		Chain

	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockItem {
	App(DockApp),
	Separator,
	Place(Place),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickAction {
	Start,
	Raise(isize),
	Minimize(isize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconMiddleClick {
	CloseLast,
	NewInstance,
}

pub fn click_action(Windows: &[isize], Foreground: isize, ForegroundMinimized: bool) -> ClickAction {
	match Windows.first() {
		None => ClickAction::Start,
		Some(&First) => {
			if Windows.contains(&Foreground) && !ForegroundMinimized {
				ClickAction::Minimize(Foreground)
			} else if Windows.contains(&Foreground) {
				ClickAction::Raise(Foreground)
			} else {
				ClickAction::Raise(First)
			}
		}
	}
}

pub fn middle_click_action() -> ClickAction {
	ClickAction::Start
}

pub fn icon_middle_click(Running: bool, Close: bool) -> IconMiddleClick {
	if Running && Close {
		IconMiddleClick::CloseLast
	} else {
		IconMiddleClick::NewInstance
	}
}

pub fn pin_matches(Pin: &PinnedApp, Group: &str, Tasks: &[Task]) -> bool {

	if let Some(Id) = &Pin.aumid
		&& Id == Group
	{
		return true;
	}
	let PinPublisher = Pin.aumid.as_deref().and_then(|Id| Id.split_once('!').and_then(|(Family, _)| Family.rsplit_once('_').map(|(_, Pubid)| Pubid)));
	let GroupPublisher = Group.split_once('!').and_then(|(Family, _)| Family.rsplit_once('_').map(|(_, Pubid)| Pubid));
	let SamePublisher = PinPublisher.is_some() && PinPublisher == GroupPublisher
		&& PinPublisher != Some("8wekyb3d8bbwe")
		&& Pin.aumid.as_deref().is_some_and(looks_packaged)
		&& looks_packaged(Group);
	if SamePublisher && Pin.exe.is_some() && Pin.exe.as_deref() == Tasks.first().and_then(|T| T.exe.as_deref()).map(|p| p.to_string_lossy().to_lowercase()).as_deref() {
		return true;
	}
	let Firefox = Pin.exe.as_deref().is_some_and(|Exe| Exe.ends_with("\\firefox.exe") || Exe.ends_with("/firefox.exe"))
		|| Tasks.iter().any(|T| T.exe.as_deref().and_then(|Exe| Exe.file_name()).is_some_and(|Name| Name.eq_ignore_ascii_case("firefox.exe")));
	let FirefoxSite = Firefox && (is_uuid(Group) || Pin.aumid.as_deref().is_some_and(is_uuid));
	if FirefoxSite
		|| is_web_app(Group)
		|| (looks_packaged(Group) && !SamePublisher)
		|| Pin.aumid.as_deref().is_some_and(|Id| is_web_app(Id) || (looks_packaged(Id) && !SamePublisher))
	{
		return false;
	}
	if let Some(Exe) = &Pin.exe {
		if Exe == Group {
			return true;
		}
		let Same = |p: &std::path::Path| p.to_string_lossy().to_lowercase() == *Exe;
		return Tasks.iter().any(|T| T.exe.as_deref().is_some_and(Same) || T.relaunch.as_ref().is_some_and(|R| Same(&R.program)));
	}
	false

}

pub fn is_web_app(Aumid: &str) -> bool {
	Aumid.contains("._crx_") || Aumid.contains(":taskbartab")
}

pub(super) fn is_uuid(Text: &str) -> bool {

	let mut Parts = Text.split('-');
	[8, 4, 4, 4, 12].into_iter().all(|Len| Parts.next().is_some_and(|Part| Part.len() == Len && Part.bytes().all(|Byte| Byte.is_ascii_hexdigit()))) && Parts.next().is_none()

}

pub fn looks_packaged(Aumid: &str) -> bool {

	let Some((Family, App)) = Aumid.split_once('!') else { return false };
	!App.is_empty() && Family.contains('_') && !Aumid.contains(char::is_whitespace) && !Aumid.contains(['\\', '/', ':'])

}

pub fn jump_identity(App: &DockApp) -> (Option<String>, Option<PathBuf>) {

	let Aumid = match &App.launch {
		Some(Launch::Packaged(Id)) => Some(Id.clone()),
		_ if looks_packaged(&App.key) => Some(App.key.clone()),
		_ => None,
	};
	let Exe = match &App.launch {
		Some(Launch::Exe { path, .. }) => Some(path.clone()),
		_ => match &App.icon {
			IconSource::File(p) if p.extension().is_some_and(|E| E.eq_ignore_ascii_case("exe")) => Some(p.clone()),
			_ => None,
		},
	};
	(Aumid, Exe)

}

pub fn fallback_name(Tasks: &[Task]) -> String {

	let T = Tasks.first();
	if let Some(Name) = T.and_then(|T| T.relaunch.as_ref()).and_then(|R| R.name.clone()) {
		return Name;
	}
	let Program = T.and_then(|T| T.relaunch.as_ref().map(|R| &R.program).or(T.exe.as_ref()));
	if let Some(Stem) = Program.and_then(|p| p.file_stem()).map(|S| S.to_string_lossy().into_owned()) {
		let mut c = Stem.chars();
		return match c.next() {
			Some(F) => F.to_uppercase().collect::<String>() + c.as_str(),
			None => Stem,
		};
	}
	if let Some(T) = T {
		if !T.title.is_empty() {
			return T.title.clone();
		}
		if let Some(Id) = &T.app_id {
			return Id.clone();
		}
	}
	String::new()

}

fn shown_by_explorer(Group: &str, First: &Task) -> bool {

	let Explorer = First.exe.as_deref().and_then(|p| p.file_name()).is_some_and(|N| N.eq_ignore_ascii_case("explorer.exe"));
	Explorer && First.app_id.is_some() && Group != "microsoft.windows.explorer"

}

fn relaunch_icon(R: &Relaunch, Exe: Option<&PathBuf>, HasIcon: impl FnOnce(&Path) -> bool) -> IconSource {

	if let Some((File, Index)) = &R.icon {
		return IconSource::Resource { file: File.clone(), index: *Index };
	}
	let path = if HasIcon(&R.program) || Exe.is_none() { &R.program } else { Exe.unwrap() };
	IconSource::File(path.clone())

}

fn office_module(Tasks: &[Task], Foreground: isize) -> Option<IconSource> {

	let task = Tasks.iter().find(|T| T.hwnd == Foreground).or_else(|| Tasks.first())?;
	let Exe = task.exe.as_ref()?;
	let Name = Exe.file_name()?;
	if !Name.eq_ignore_ascii_case("soffice.bin") && !Name.eq_ignore_ascii_case("soffice.exe") { return None; }
	let Title = task.title.to_lowercase();
	let Id = task.app_id.as_deref().unwrap_or_default().to_lowercase();
	for (Module, Launcher) in [("writer", "swriter.exe"), ("calc", "scalc.exe"), ("impress", "simpress.exe"),
		("draw", "sdraw.exe"), ("base", "sbase.exe"), ("math", "smath.exe")] {
		if Title.contains(&format!("libreoffice {Module}")) || (!Title.contains("libreoffice ") && Id.ends_with(&format!(".{Module}"))) {
			return Some(IconSource::Resource { file: Exe.with_file_name(Launcher), index: 0 });
		}
	}
	None

}

fn running_app_with(Group: &str, Tasks: &[Task], Foreground: isize, HasIcon: impl Fn(&Path) -> bool, KnowsId: &dyn Fn(&str) -> bool) -> DockApp {

	let First = &Tasks[0];
	let Active = Foreground != 0 && Tasks.iter().any(|T| T.hwnd == Foreground && !T.minimized);
	let Windows: Vec<isize> = Tasks.iter().map(|T| T.hwnd).collect();
	if shown_by_explorer(Group, First) {
		let ControlPanel = Group == "microsoft.windows.controlpanel";
		let icon = if ControlPanel { IconSource::Shell("shell:ControlPanelFolder".into()) } else { IconSource::Window(First.hwnd) };
		let Launch = ControlPanel.then(|| Launch::Exe { path: First.exe.clone().unwrap_or_default(), args: "shell:ControlPanelFolder".into() });
		let Name = if First.title.is_empty() { fallback_name(Tasks) } else { First.title.clone() };
		return DockApp { key: Group.to_string(), name: Name, pinned: false, launch: Launch, icon, active: Active, windows: Windows };
	}
	let Again = First.relaunch.as_ref();
	let ById = First.app_id.as_deref().filter(|Id| looks_packaged(Id) || (Again.is_none() && is_web_app(&Id.to_lowercase()) && KnowsId(Id)));
	let Launch = match (ById, Again, &First.exe) {
		(Some(Id), _, _) => Some(Launch::Packaged(Id.to_string())),
		(None, Some(R), _) => Some(Launch::Exe { path: R.program.clone(), args: R.args.clone() }),
		(None, None, Some(Exe)) => Some(Launch::Exe { path: Exe.clone(), args: String::new() }),
		(None, None, None) => None,
	};
	let icon = match (ById, Again, &First.exe) {
		(Some(Id), _, _) => IconSource::Packaged(Id.to_string()),
		(None, Some(R), _) => relaunch_icon(R, First.exe.as_ref(), HasIcon),
		(None, None, Some(Exe)) => IconSource::File(Exe.clone()),
		(None, None, None) => IconSource::Window(First.hwnd),
	};
	let icon = office_module(Tasks, Foreground).unwrap_or(icon);
	DockApp { key: Group.to_string(), name: fallback_name(Tasks), pinned: false, launch: Launch, icon, active: Active, windows: Windows }

}

pub fn merge(Pins: &[PinnedApp], Groups: Vec<(String, Vec<Task>)>, Foreground: isize) -> Vec<DockItem> {

	let mut Items = merge_with(Pins, Groups, Foreground, super::iconload::has_own_icon_cached, &apps_folder_knows);
	use_start_menu_icons(&mut Items, super::linkicon::start_menu_icon);
	apply_own_app_icon(&mut Items, super::linkicon::own_app_icon_override());
	Items

}

fn apply_own_app_icon(Items: &mut [DockItem], Own: Option<Option<IconSource>>) {

	let Some(Chosen) = Own else { return };
	for Item in Items {
		let DockItem::App(App) = Item else { continue };
		let OwnExe = match &App.launch {
			Some(Launch::Exe { path, .. }) if super::linkicon::is_own_program(path) => Some(path.clone()),
			_ => match &App.icon {
				IconSource::File(p) if super::linkicon::is_own_program(p) => Some(p.clone()),
				_ => {
					let KeyPath = Path::new(&App.key);
					super::linkicon::is_own_program(KeyPath).then(|| KeyPath.to_path_buf())
				}
			},
		};
		let Some(Exe) = OwnExe else { continue };
		App.icon = match &Chosen {
			Some(Src) => Src.clone(),
			None => IconSource::File(Exe),
		};
	}

}

fn use_start_menu_icons(Items: &mut [DockItem], StartMenuIcon: impl Fn(&Path) -> Option<IconSource>) {
	for Item in Items {
		let DockItem::App(App) = Item else { continue };
		let IconSource::File(Program) = &App.icon else { continue };
		if let Some(icon) = StartMenuIcon(Program) {
			App.icon = icon;
		}
	}
}

fn apps_folder_knows(Id: &str) -> bool {

	use std::collections::HashMap;
	use std::sync::Mutex;
	use std::time::{Duration, Instant};
	static SEEN: Mutex<Option<HashMap<String, (Option<bool>, Instant)>>> = Mutex::new(None);
	const KEEP: Duration = Duration::from_secs(300);
	let Ok(mut M) = SEEN.lock() else { return true };
	let M = M.get_or_insert_with(HashMap::new);
	if let Some((Known, At)) = M.get(Id) && At.elapsed() < KEEP {
		return Known.unwrap_or(true);
	}
	let Last = M.get(Id).and_then(|(K, _)| *K).unwrap_or(true);
	M.insert(Id.to_string(), (M.get(Id).and_then(|(K, _)| *K), Instant::now()));
	let Id = Id.to_string();
	std::thread::spawn(move || {
		let Known = super::pins::packaged_name(&Id).is_some();
		if let Ok(mut M) = SEEN.lock() {
			M.get_or_insert_with(HashMap::new).insert(Id, (Some(Known), Instant::now()));
		}
	});
	Last

}

fn merge_with(Pins: &[PinnedApp], Groups: Vec<(String, Vec<Task>)>, Foreground: isize, HasIcon: impl Fn(&Path) -> bool, KnowsId: &dyn Fn(&str) -> bool) -> Vec<DockItem> {

	let mut Groups: Vec<Option<(String, Vec<Task>)>> = Groups.into_iter().filter(|(_, T)| !T.is_empty()).map(Some).collect();
	let mut Items = Vec::new();
	for Pin in Pins {
		let Hit = Groups.iter().position(|G| G.as_ref().is_some_and(|(K, T)| pin_matches(Pin, K, T)));
		let (Key, Windows, Active, RunningIcon) = match Hit {
			Some(I) => {
				let (K, T) = Groups[I].take().unwrap_or_default();
				if T.is_empty() {
					(K, Vec::new(), false, None)
				} else {
					let App = running_app_with(&K, &T, Foreground, &HasIcon, KnowsId);
					(K, App.windows, App.active, Some(App.icon))
				}
			}
			None => (Pin.aumid.clone().or_else(|| Pin.exe.clone()).unwrap_or_else(|| Pin.name.to_lowercase()), Vec::new(), false, None),
		};
		let icon = match (&Pin.icon, RunningIcon) {
			(IconSource::File(p) | IconSource::Resource { file: p, .. }, Some(Module @ IconSource::Resource { .. }))
				if p.file_name().is_some_and(|N| N.eq_ignore_ascii_case("soffice.exe") || N.eq_ignore_ascii_case("soffice.bin")) => Module,
			(IconSource::File(p), Some(Better)) if !HasIcon(p) => Better,
			_ => Pin.icon.clone(),
		};
		Items.push(DockItem::App(DockApp {
			key: Key,
			name: Pin.name.clone(),
			pinned: true,
			launch: Some(Pin.launch.clone()),
			icon,
			active: Active,
			windows: Windows,
		}));
	}
	for (K, T) in Groups.into_iter().flatten() {
		Items.push(DockItem::App(running_app_with(&K, &T, Foreground, &HasIcon, KnowsId)));
	}
	Items.push(DockItem::Separator);
	Items.push(DockItem::Place(Place::RecycleBin));
	Items.push(DockItem::Place(Place::Downloads));
	drop_lone_separator(&mut Items);
	Items

}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HiddenPlaces {
	pub recycle_bin: bool,
	pub downloads: bool,
}

impl HiddenPlaces {
	pub const NONE: Self = Self { recycle_bin: false, downloads: false };
	pub const ALL: Self = Self { recycle_bin: true, downloads: true };

	pub fn hides(self, place: Place) -> bool {
		match place {
			Place::RecycleBin => self.recycle_bin,
			Place::Downloads => self.downloads,
			Place::TaskManager => false,
		}
	}
}

pub fn shape(Items: Vec<DockItem>, HiddenPlaces: HiddenPlaces, Ignored: &str, Divider: bool, ShowTaskManager: bool) -> Vec<DockItem> {

	let Ignored: Vec<String> = Ignored.split([',', ';']).map(|S| S.trim().to_lowercase()).filter(|S| !S.is_empty()).collect();
	let IsIgnored = |a: &DockApp| {
		let File = match &a.launch {
			Some(Launch::Exe { path, .. }) => path.file_name().map(|N| N.to_string_lossy().to_lowercase()),
			Some(Launch::Link(path)) => path.file_stem().map(|N| N.to_string_lossy().to_lowercase()),
			_ => None,
		};
		let Name = a.name.to_lowercase();
		Ignored.iter().any(|I| {
			*I == Name
				|| I.strip_suffix(".exe") == Some(Name.as_str())
				|| File.as_deref().is_some_and(|F| F == I || F.strip_suffix(".exe") == Some(I.as_str()))
				|| a.key.ends_with(&format!("\\{I}"))
				|| a.key.ends_with(&format!("\\{I}.exe"))
		})
	};
	let mut Out: Vec<DockItem> = Items
		.into_iter()
		.filter(|I| match I {
			DockItem::Place(p) => !HiddenPlaces.hides(*p),
			DockItem::App(a) => !IsIgnored(a),
			DockItem::Separator => true,
		})
		.collect();
	if !Out.iter().any(|I| matches!(I, DockItem::Place(_))) {
		while matches!(Out.last(), Some(DockItem::Separator)) {
			Out.pop();
		}
	}
	if ShowTaskManager && !Out.iter().any(|I| matches!(I, DockItem::Place(Place::TaskManager))) {
		if !Out.is_empty() && !Out.iter().any(|I| matches!(I, DockItem::Place(_))) && !matches!(Out.last(), Some(DockItem::Separator)) {
			Out.push(DockItem::Separator);
		}
		Out.push(DockItem::Place(Place::TaskManager));
	}
	drop_lone_separator(&mut Out);
	if Divider {
		let LastPinned = Out.iter().rposition(|I| matches!(I, DockItem::App(a) if a.pinned));
		let FirstRunning = Out.iter().position(|I| matches!(I, DockItem::App(a) if !a.pinned));
		if let (Some(Lp), Some(Fr)) = (LastPinned, FirstRunning)
			&& Fr == Lp + 1
		{
			Out.insert(Fr, DockItem::Separator);
		}
	}
	Out

}

pub fn drop_lone_separator(Items: &mut Vec<DockItem>) {
	if !Items.iter().any(|I| matches!(I, DockItem::App(_))) {
		Items.retain(|I| !matches!(I, DockItem::Separator));
	}
}

pub fn keep_order(Seen: &mut Vec<String>, Groups: Vec<(String, Vec<Task>)>) -> Vec<(String, Vec<Task>)> {

	Seen.retain(|K| Groups.iter().any(|(G, T)| G == K && !T.is_empty()));
	for (K, T) in &Groups {
		if !T.is_empty() && !Seen.contains(K) {
			Seen.push(K.clone());
		}
	}
	let place = |K: &str| Seen.iter().position(|S| S == K).unwrap_or(usize::MAX);
	let mut Groups = Groups;
	Groups.sort_by_key(|(K, _)| place(K));
	Groups

}

pub fn slots(Items: &[DockItem]) -> Vec<super::hover::Slot> {
	Items.iter().map(|I| if matches!(I, DockItem::Separator) { super::hover::Slot::Separator } else { super::hover::Slot::Icon }).collect()
}

#[cfg(test)]
mod shape_tests {
	use super::*;

	fn app(Name: &str, Exe: &str, Pinned: bool) -> DockItem {
		DockItem::App(DockApp {
			key: format!("c:\\apps\\{Exe}"),
			name: Name.into(),
			pinned: Pinned,
			launch: Some(Launch::Exe { path: PathBuf::from(format!("C:\\Apps\\{Exe}")), args: String::new() }),
			icon: IconSource::Window(0),
			windows: Vec::new(),
			active: false,
		})
	}

	fn names(Items: &[DockItem]) -> Vec<String> {
		Items
			.iter()
			.map(|I| match I {
				DockItem::App(a) => a.name.clone(),
				DockItem::Separator => "|".into(),
				DockItem::Place(p) => format!("{p:?}"),
			})
			.collect()
	}

	#[test]
	fn the_middle_island_follows_the_users_choices() {

		let Items = || vec![app("Code", "code.exe", true), app("Chrome", "chrome.exe", false), app("Spotify", "spotify.exe", false), DockItem::Separator, DockItem::Place(Place::RecycleBin), DockItem::Place(Place::Downloads)];
		assert_eq!(names(&shape(Items(), HiddenPlaces::NONE, "", false, false)), names(&Items()), "nothing asked: as it was");
		assert_eq!(names(&shape(Items(), HiddenPlaces::NONE, "", false, true)), ["Code", "Chrome", "Spotify", "|", "RecycleBin", "Downloads", "TaskManager"], "with Task Manager at the end");
		assert_eq!(names(&shape(Items(), HiddenPlaces::ALL, "", false, true)), ["Code", "Chrome", "Spotify", "|", "TaskManager"], "Task Manager stays when both places are hidden, with its line");
		assert_eq!(names(&shape(Items(), HiddenPlaces::ALL, "", false, false)), ["Code", "Chrome", "Spotify"], "no places, and no line before them");
		assert_eq!(names(&shape(Items(), HiddenPlaces { recycle_bin: true, downloads: false }, "", false, false)), ["Code", "Chrome", "Spotify", "|", "Downloads"], "only the Recycle Bin hidden: Downloads and the line stay");
		assert_eq!(names(&shape(Items(), HiddenPlaces { recycle_bin: false, downloads: true }, "", false, true)), ["Code", "Chrome", "Spotify", "|", "RecycleBin", "TaskManager"], "only Downloads hidden: Task Manager still follows the Recycle Bin");
		assert_eq!(names(&shape(Items(), HiddenPlaces { recycle_bin: true, downloads: false }, "code; chrome; spotify", false, false)), ["Downloads"], "all apps ignored with one place left: no lone leading line");
		assert_eq!(names(&shape(Items(), HiddenPlaces::ALL, "code; chrome; spotify", false, true)), ["TaskManager"], "all apps ignored and both places hidden: Task Manager alone, no lone leading line");
		assert_eq!(names(&shape(Items(), HiddenPlaces::NONE, "chrome.exe; SPOTIFY", false, false)), ["Code", "|", "RecycleBin", "Downloads"], "by file name or by name");
		assert_eq!(names(&shape(Items(), HiddenPlaces::ALL, "chrome", true, false)), ["Code", "|", "Spotify"], "a line between the pinned and the running");
		assert_eq!(names(&shape(Items(), HiddenPlaces::ALL, "spotify, chrome", true, false)), ["Code"], "no running app left: no line");
		let Store = || {
			vec![DockItem::App(DockApp {
				key: "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".into(),
				name: "Spotify".into(),
				pinned: true,
				launch: Some(Launch::Packaged("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".into())),
				icon: IconSource::Window(0),
				windows: Vec::new(),
				active: false,
			})]
		};
		assert!(shape(Store(), HiddenPlaces::ALL, "Spotify.exe", false, false).is_empty(), "a Store app by the program name people know");

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_recycle_bin_has_its_own_picture_for_full_and_for_empty() {

		let (Full, Empty) = (recycle_bin_icon(true), recycle_bin_icon(false));
		let (Some(IconSource::Resource { file: Ff, index: Fi }), Some(IconSource::Resource { file: Ef, index: Ei })) = (Full, Empty) else {
			panic!("no DefaultIcon for the bin's states");
		};
		assert!(Ff.exists() && Ef.exists(), "{Ff:?} {Ef:?}");
		assert!(!Ff.to_string_lossy().contains('%'), "environment variables expanded");
		assert_ne!((&Ff, Fi), (&Ef, Ei));
		let Got = crate::dock::iconload::load_levels(&[IconSource::Resource { file: Ff, index: Fi }], &[64]).expect("the full bin's picture");
		assert_eq!(Got.levels[0].width, 64);

	}

	fn task(Hwnd: isize, Exe: &str, Id: Option<&str>) -> Task {
		Task { hwnd: Hwnd, title: format!("w{Hwnd}"), pid: Hwnd as u32, exe: Some(PathBuf::from(Exe)), app_id: Id.map(String::from), minimized: false, relaunch: None }
	}

	#[test]
	fn office_switching_modules_changes_the_source_on_the_same_window() {

		let mut T = task(7, r"C:\LibreOffice\program\soffice.bin", None);
		assert_eq!(office_module(std::slice::from_ref(&T), 7), None);
		for (Name, File) in [("Writer", "swriter.exe"), ("Calc", "scalc.exe")] {
			T.title = format!("Untitled 1 - LibreOffice {Name}");
			let Expected = T.exe.as_ref().unwrap().with_file_name(File);
			assert_eq!(office_module(std::slice::from_ref(&T), 7), Some(IconSource::Resource { file: Expected, index: 0 }));
		}

	}

	fn group(Tasks: Vec<Task>) -> (String, Vec<Task>) {

		let K = Tasks[0].group();
		(K, Tasks)

	}

	fn pin(Name: &str, Exe: Option<&str>, Id: Option<&str>) -> PinnedApp {
		PinnedApp {
			name: Name.into(),
			aumid: Id.map(|S| S.to_lowercase()),
			exe: Exe.map(|S| S.to_lowercase()),
			launch: Launch::Link(PathBuf::from(format!(r"C:\pins\{Name}.lnk"))),
			icon: IconSource::File(PathBuf::from(Exe.unwrap_or("x.exe"))),
		}
	}

	#[test]
	fn a_running_program_takes_the_picture_its_start_menu_shortcut_was_given() {

		let mut Items = merge_with(&[], vec![group(vec![task(1, r"C:\p\player.exe", None)]), group(vec![task(2, r"C:\o\other.exe", None)])], 0, |_| true, &|_| true);
		let Chosen = IconSource::File(PathBuf::from(r"C:\Users\u\AppData\Roaming\player\icons\official.ico"));
		use_start_menu_icons(&mut Items, |p| (p == Path::new(r"C:\p\player.exe")).then(|| Chosen.clone()));
		let Icons: Vec<IconSource> = Items.iter().filter_map(|I| if let DockItem::App(a) = I { Some(a.icon.clone()) } else { None }).collect();
		assert_eq!(Icons, vec![Chosen, IconSource::File(PathBuf::from(r"C:\o\other.exe"))]);

	}

	#[test]
	fn own_app_icon_override_updates_foldwick_pin_even_with_stored_ico_and_restores_default() {

		let Exe = PathBuf::from(r"C:\Users\u\AppData\Local\foldwick\current\foldwick.exe");
		let OldIco = PathBuf::from(r"C:\icons\old.ico");
		let NewIco = PathBuf::from(r"C:\icons\new.ico");
		let FwPin = PinnedApp {
			name: "foldwick".into(),
			aumid: None,
			exe: Some(Exe.to_string_lossy().to_lowercase()),
			launch: Launch::Exe { path: Exe.clone(), args: String::new() },
			icon: IconSource::File(OldIco.clone()),
		};
		let OtherPin = pin("Other", Some(r"C:\Apps\other.exe"), None);
		let mut Items = merge_with(&[FwPin, OtherPin], Vec::new(), 0, |_| true, &|_| true);

		apply_own_app_icon(&mut Items, None);
		let FirstIcon = |Items: &[DockItem]| Items.iter().find_map(|I| if let DockItem::App(a) = I { Some(a.icon.clone()) } else { None }).unwrap();
		assert_eq!(FirstIcon(&Items), IconSource::File(OldIco));

		apply_own_app_icon(&mut Items, Some(Some(IconSource::File(NewIco.clone()))));
		let Icons: Vec<IconSource> = Items.iter().filter_map(|I| if let DockItem::App(a) = I { Some(a.icon.clone()) } else { None }).collect();
		assert_eq!(Icons, vec![IconSource::File(NewIco), IconSource::File(PathBuf::from(r"C:\Apps\other.exe"))]);

		apply_own_app_icon(&mut Items, Some(None));
		assert_eq!(FirstIcon(&Items), IconSource::File(Exe));

	}

	#[test]
	fn running_apps_keep_the_order_they_were_first_seen_in_when_one_is_activated() {

		let Keys = |G: &[(String, Vec<Task>)]| G.iter().map(|(K, _)| K.clone()).collect::<Vec<_>>();
		let Terminal = || group(vec![task(1, r"C:\t\terminal.exe", None)]);
		let Discord = || group(vec![task(2, r"C:\d\discord.exe", None)]);
		let Notepad = || group(vec![task(3, r"C:\n\notepad.exe", None)]);
		let mut Seen = Vec::new();
		let First = keep_order(&mut Seen, vec![Terminal(), Discord()]);
		let Order = Keys(&First);
		assert_eq!(Keys(&keep_order(&mut Seen, vec![Discord(), Terminal()])), Order);
		let WithNew = keep_order(&mut Seen, vec![Notepad(), Discord(), Terminal()]);
		assert_eq!(Keys(&WithNew)[..2], Order[..]);
		assert_eq!(Keys(&WithNew).len(), 3);
		let Without = keep_order(&mut Seen, vec![Notepad(), Discord()]);
		assert_eq!(Keys(&Without), vec![Order[1].clone(), Keys(&WithNew)[2].clone()]);
		let Back = keep_order(&mut Seen, vec![Terminal(), Notepad(), Discord()]);
		assert_eq!(Keys(&Back)[2], Order[0]);
		assert_eq!(Keys(&keep_order(&mut Seen, vec![Discord(), Terminal(), Notepad()])), Keys(&Back));
		let mut EmptySeen = Vec::new();
		keep_order(&mut EmptySeen, vec![("x".to_string(), Vec::new())]);
		assert!(EmptySeen.is_empty());

	}

	fn app_of(Key: &str, Launch: Option<Launch>, icon: IconSource) -> DockApp {
		DockApp { key: Key.into(), name: "x".into(), pinned: false, launch: Launch, icon, windows: vec![1], active: false }
	}

	#[test]
	fn a_launcher_without_an_icon_does_not_hide_the_window_programs_icon() {

		let R = Relaunch { program: PathBuf::from(r"C:\apps\argus-launcher.exe"), args: String::new(), name: None, icon: None };
		let Exe = PathBuf::from(r"C:\apps\argus-admin.exe");
		assert_eq!(relaunch_icon(&R, Some(&Exe), |p| p == Exe.as_path()), IconSource::File(Exe.clone()), "a stub yields to the window's program");
		assert_eq!(relaunch_icon(&R, Some(&Exe), |_| true), IconSource::File(R.program.clone()), "a launcher with its own icon still wins");
		assert_eq!(relaunch_icon(&R, None, |_| false), IconSource::File(R.program.clone()), "with no window program there is nothing better");

	}

	#[test]
	fn a_pin_to_an_iconless_launcher_uses_the_running_programs_icon() {

		let Stub = r"C:\apps\argus-launcher.exe";
		let Real = r"C:\apps\argus-admin.exe";
		let Window = || {
			let mut T = task(7, Real, Some("dev.argus.taskmanager"));
			T.relaunch = Some(Relaunch { program: PathBuf::from(Stub), args: String::new(), name: None, icon: None });
			T
		};
		let Pins = vec![pin("Argus", Some(Stub), None)];
		let Items = merge_with(&Pins, vec![group(vec![Window()])], 0, |p| !p.to_string_lossy().contains("launcher"), &|_| true);
		assert_eq!(apps(&Items)[0].icon, IconSource::File(PathBuf::from(Real)), "a pinned stub yields to the window's program");
		let Items = merge_with(&Pins, vec![group(vec![Window()])], 0, |_| true, &|_| true);
		assert_eq!(apps(&Items)[0].icon, IconSource::File(PathBuf::from(Stub)), "a launcher with its own icon keeps the pin's");

	}

	#[test]
	fn a_jump_list_is_looked_up_by_the_packaged_id_and_the_program_whichever_the_app_has() {

		let Exe = PathBuf::from(r"C:\a\Code.exe");
		let (Aumid, Found) = jump_identity(&app_of(r"c:\a\code.exe", Some(Launch::Exe { path: Exe.clone(), args: String::new() }), IconSource::Window(1)));
		assert_eq!((Aumid, Found), (None, Some(Exe.clone())));
		let (Aumid, Found) = jump_identity(&app_of("microsoft.paint_8wekyb3d8bbwe!app", Some(Launch::Packaged("Microsoft.Paint_8wekyb3d8bbwe!App".into())), IconSource::Window(1)));
		assert_eq!((Aumid.as_deref(), Found), (Some("Microsoft.Paint_8wekyb3d8bbwe!App"), None));
		let (Aumid, Found) = jump_identity(&app_of("vendor.app_abc!main", None, IconSource::File(Exe.clone())));
		assert_eq!((Aumid.as_deref(), Found), (Some("vendor.app_abc!main"), Some(Exe)));
		let (Aumid, Found) = jump_identity(&app_of("pid:42", None, IconSource::File(PathBuf::from(r"C:\a\doc.txt"))));
		assert_eq!((Aumid, Found), (None, None));

	}

	fn apps(Items: &[DockItem]) -> Vec<&DockApp> {
		Items.iter().filter_map(|I| if let DockItem::App(a) = I { Some(a) } else { None }).collect()
	}

	#[test]
	fn only_a_non_minimized_foreground_window_gets_the_wide_mark() {

		let Exe = r"C:\d\discord.exe";
		for Pins in [vec![], vec![pin("Discord", Some(Exe), None)]] {
			let mut First = task(10, Exe, None);
			First.minimized = true;
			for (Foreground, Minimized, Active) in [(0, false, false), (99, false, false), (11, false, true), (10, true, false), (10, false, false)] {
				let mut Second = task(11, Exe, None);
				Second.minimized = Minimized;
				let Items = merge_with(&Pins, vec![group(vec![First.clone(), Second])], Foreground, |_| true, &|_| false);
				let a = apps(&Items);
				assert_eq!(a.len(), 1);
				assert_eq!(a[0].windows, vec![10, 11]);
				assert_eq!(a[0].active, Active, "foreground {Foreground}, second minimized {Minimized}");
			}
		}

	}

	#[test]
	fn pinned_first_in_their_order_then_the_other_running_apps_then_the_places() {

		let Pins = vec![pin("Chrome", Some(r"C:\a\chrome.exe"), None), pin("Code", Some(r"C:\b\code.exe"), Some("Microsoft.VisualStudioCode")), pin("Paint", Some(r"C:\c\mspaint.exe"), None)];
		let Groups = vec![
			group(vec![task(10, r"C:\z\notepad.exe", None)]),
			group(vec![task(11, r"C:\b\code.exe", Some("Microsoft.VisualStudioCode")), task(12, r"C:\b\code.exe", Some("Microsoft.VisualStudioCode"))]),
			group(vec![task(13, r"C:\a\Chrome.exe", None)]),
			group(vec![task(14, r"C:\y\other.exe", None)]),
		];
		let Items = merge(&Pins, Groups, 12);
		let a = apps(&Items);
		assert_eq!(a.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), vec!["Chrome", "Code", "Paint", "Notepad", "Other"]);
		assert_eq!(a.iter().map(|a| a.pinned).collect::<Vec<_>>(), vec![true, true, true, false, false]);
		assert_eq!(a[0].windows, vec![13]);
		assert_eq!(a[1].windows, vec![11, 12]);
		assert!(a[2].windows.is_empty(), "Paint is pinned and not running");
		assert!(a[1].active && !a[0].active && !a[3].active);
		assert_eq!(Items[5], DockItem::Separator);
		assert_eq!(Items[6], DockItem::Place(Place::RecycleBin));
		assert_eq!(Items[7], DockItem::Place(Place::Downloads));
		assert_eq!(Items.len(), 8);

	}

	#[test]
	fn the_control_panel_is_not_file_explorer() {

		let Explorer = r"C:\Windows\explorer.exe";
		let Items = merge(&[], vec![group(vec![task(1, Explorer, Some("Microsoft.Windows.ControlPanel"))]), group(vec![task(2, Explorer, None)])], 0);
		let Apps: Vec<&DockApp> = Items.iter().filter_map(|I| if let DockItem::App(a) = I { Some(a) } else { None }).collect();
		assert_eq!(Apps[0].icon, IconSource::Shell("shell:ControlPanelFolder".into()));
		assert_eq!(Apps[0].name, "w1", "the window's title, not \"Explorer\"");
		assert_eq!(Apps[1].icon, IconSource::File(PathBuf::from(Explorer)), "a folder window stays File Explorer");

	}

	#[test]
	fn a_running_group_is_taken_by_one_pin_only() {

		let Pins = vec![pin("Chrome", Some(r"C:\a\chrome.exe"), None), pin("Chrome (work)", Some(r"C:\a\chrome.exe"), None)];
		let Items = merge(&Pins, vec![group(vec![task(1, r"C:\a\chrome.exe", None)])], 0);
		let a = apps(&Items);
		assert_eq!(a.len(), 2);
		assert_eq!(a[0].windows, vec![1]);
		assert!(a[1].windows.is_empty());

	}

	#[test]
	fn a_pin_matches_by_app_id_then_by_program() {

		let T = |Exe: &str, Id: Option<&str>| vec![task(1, Exe, Id)];
		let p = pin("X", Some(r"C:\x\x.exe"), Some("Vendor.X"));
		assert!(pin_matches(&p, "vendor.x", &T(r"C:\other.exe", Some("Vendor.X"))), "same app id");
		assert!(pin_matches(&p, "something.else", &T(r"C:\X\x.exe", Some("Something.Else"))), "the window names itself differently: same program");
		assert!(!pin_matches(&p, "vendor.y", &T(r"C:\y\y.exe", Some("Vendor.Y"))));
		let NoExe = pin("Store app", None, Some("Pkg_abc!App"));
		assert!(pin_matches(&NoExe, "pkg_abc!app", &[]));
		assert!(!pin_matches(&NoExe, r"c:\x\x.exe", &T(r"C:\x\x.exe", None)));
		let Q = pin("Q", Some(r"C:\q\q.exe"), None);
		assert!(pin_matches(&Q, r"c:\q\q.exe", &T(r"C:\q\q.exe", None)));

	}

	#[test]
	fn a_window_that_names_what_starts_it_again_is_that_program() {

		use crate::tasklist::relaunch_of;
		let mut W = task(7, "C:/Steam/bin/cef/steamwebhelper.exe", Some("Valve.Steam.Client"));
		W.relaunch = relaunch_of(r#""C:/Steam/steam.exe" -foreground"#, Some("@C:/Steam/steam.exe,-1".into()));
		let Items = merge(&[], vec![group(vec![W.clone()])], 0);
		let DockItem::App(a) = &Items[0] else { panic!("an app") };
		assert_eq!(a.launch, Some(Launch::Exe { path: PathBuf::from("C:/Steam/steam.exe"), args: "-foreground".into() }));
		assert_eq!(a.name, "Steam", "named after what is started, not after the helper");
		let Chosen = |HasIcon: fn(&Path) -> bool| running_app_with("valve.steam.client", &[W.clone()], 0, HasIcon, &|_| true).icon;
		assert_eq!(Chosen(|_| true), IconSource::File(PathBuf::from("C:/Steam/steam.exe")), "a launcher with an icon still supplies it");
		assert_eq!(Chosen(|_| false), IconSource::File(PathBuf::from("C:/Steam/bin/cef/steamwebhelper.exe")), "a stub without one does not");
		let Steam = pin("Steam", Some("c:/steam/steam.exe"), None);
		assert!(pin_matches(&Steam, "valve.steam.client", &[W.clone()]));
		let Other = pin("Other", Some("c:/o/o.exe"), None);
		assert!(!pin_matches(&Other, "valve.steam.client", &[W]));

	}

	#[test]
	fn packaged_apps_start_by_their_id_and_others_by_their_program() {

		let Items = merge(
			&[],
			vec![
				group(vec![task(1, r"C:\Windows\System32\ApplicationFrameHost.exe", Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"))]),
				group(vec![task(2, r"C:\p\chrome.exe", Some("Chrome"))]),
			],
			0,
		);
		let a = apps(&Items);
		assert_eq!(a[0].launch, Some(Launch::Packaged("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into())));
		assert_eq!(a[0].icon, IconSource::Packaged("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()));
		assert_eq!(a[1].launch, Some(Launch::Exe { path: PathBuf::from(r"C:\p\chrome.exe"), args: String::new() }));
		assert_eq!(a[1].icon, IconSource::File(PathBuf::from(r"C:\p\chrome.exe")));
		assert_eq!(a[1].name, "Chrome");

	}

	#[test]
	fn a_program_nobody_can_name_still_gets_a_button() {

		let T = Task { hwnd: 5, title: "Secret".into(), pid: 9, exe: None, app_id: None, minimized: false, relaunch: None };
		let Items = merge(&[], vec![group(vec![T])], 0);
		let a = apps(&Items);
		assert_eq!(a.len(), 1);
		assert_eq!(a[0].launch, None);
		assert_eq!(a[0].icon, IconSource::Window(5));
		assert_eq!(a[0].name, "Secret");
		assert_eq!(a[0].key, "pid:9");

	}

	#[test]
	fn a_web_app_and_its_browser_keep_their_own_windows() {

		const CHROME: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
		let Browser = pin("Chrome", Some(CHROME), Some("Chrome"));
		let Web = pin("NotebookLM", Some(r"C:\Program Files\Google\Chrome\Application\chrome_proxy.exe"), Some("Chrome._crx_abcdefghijklmnop"));
		let AppWindow = task(1, CHROME, Some("Chrome._crx_abcdefghijklmnop"));
		let Tab = task(2, CHROME, Some("Chrome"));
		let Items = merge(&[Browser.clone(), Web.clone()], vec![group(vec![Tab.clone()]), group(vec![AppWindow])], 0);
		let Windows = |I: usize| match &Items[I] {
			DockItem::App(a) => a.windows.clone(),
			_ => panic!("not an app"),
		};
		assert_eq!(Windows(0), vec![2], "the browser has its own window only");
		assert_eq!(Windows(1), vec![1], "the web app has its window");
		let Items = merge(&[Web, Browser], vec![group(vec![Tab])], 0);
		assert!(matches!(&Items[0], DockItem::App(a) if a.windows.is_empty()));
		assert!(matches!(&Items[1], DockItem::App(a) if a.windows == vec![2]));

	}

	#[test]
	fn a_firefox_site_and_its_browser_keep_their_own_windows() {

		let Browser = pin("Firefox", Some(r"C:\Program Files\Mozilla Firefox\firefox.exe"), Some("308046B0AF4A39CB"));
		let Site = pin("eBay", Some(r"C:\Program Files\Mozilla Firefox\firefox.exe"), Some("123e4567-e89b-12d3-a456-426614174000"));
		let SiteWindow = task(1, r"C:\Program Files\Mozilla Firefox\firefox.exe", Some("123e4567-e89b-12d3-a456-426614174000"));
		let Tab = task(2, r"C:\Program Files\Mozilla Firefox\firefox.exe", Some("308046B0AF4A39CB"));
		let packaged = "mozilla.firefox_n80bbvh6b1yt2!app:taskbartab-123e4567-e89b-12d3-a456-426614174000";
		assert!(!pin_matches(&Browser, packaged, &[task(3, r"C:\Program Files\Mozilla Firefox\firefox.exe", Some(packaged))]));
		let Items = merge(&[Browser.clone(), Site.clone()], vec![group(vec![SiteWindow]), group(vec![Tab.clone()])], 0);
		let Windows = |I: usize| match &Items[I] {
			DockItem::App(a) => a.windows.clone(),
			_ => panic!("not an app"),
		};
		assert_eq!(Windows(0), vec![2], "the browser has its own window only");
		assert_eq!(Windows(1), vec![1], "the site has its window");
		let Items = merge(&[Site, Browser], vec![group(vec![Tab])], 0);
		assert!(matches!(&Items[0], DockItem::App(a) if a.windows.is_empty()));
		assert!(matches!(&Items[1], DockItem::App(a) if a.windows == vec![2]));

	}

	#[test]
	fn a_store_app_hosted_by_edge_keeps_its_own_place() {

		let Edge = pin("Microsoft Edge", Some(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"), Some("msedge"));
		let Prime = pin("Prime Video", Some(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"), Some("AmazonVideo.PrimeVideo_pwbj9vvecjh7j!App"));
		let PrimeWindow = task(1, r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", Some("AmazonVideo.PrimeVideo_pwbj9vvecjh7j!App"));
		let EdgeWindow = task(2, r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", Some("msedge"));
		let Items = merge(&[Edge.clone(), Prime.clone()], vec![group(vec![PrimeWindow.clone()]), group(vec![EdgeWindow.clone()])], 0);
		let a = apps(&Items);
		assert_eq!(a.len(), 2);
		assert_eq!(a[0].windows, vec![2], "Edge keeps its own window");
		assert_eq!(a[1].windows, vec![1], "the Store app has its window");
		let Items = merge(&[Edge], vec![group(vec![PrimeWindow])], 0);
		let a = apps(&Items);
		assert_eq!(a.len(), 2, "the Store app stands on its own when only Edge is pinned");
		assert!(a[0].windows.is_empty(), "the Edge pin stays empty");
		assert_eq!(a[1].windows, vec![1]);
		let Items = merge(&[Prime], vec![group(vec![EdgeWindow])], 0);
		let a = apps(&Items);
		assert_eq!(a.len(), 2, "Edge stands on its own when only the Store app is pinned");
		assert!(a[0].windows.is_empty(), "the Store app pin stays empty");
		assert_eq!(a[1].windows, vec![2]);

	}

	#[test]
	fn a_pinned_store_app_takes_its_window_under_another_id_of_the_same_package() {

		let Chatgpt = pin("ChatGPT", Some(r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1201.5006.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe"), Some("OpenAI.ChatGPT_2p2nqsd0c76g0!ChatGPT"));
		let Window = task(1, r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1201.5006.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe", Some("OpenAI.Codex_2p2nqsd0c76g0!App"));
		assert!(pin_matches(&Chatgpt, &Window.group(), std::slice::from_ref(&Window)), "another entry of the same package is this app");
		let Items = merge(&[Chatgpt.clone()], vec![group(vec![Window])], 0);
		let a = apps(&Items);
		assert_eq!(a.len(), 1, "one ChatGPT, not a pin and a second icon");
		assert_eq!(a[0].windows, vec![1], "the pin carries the running mark");
		assert!(a[0].pinned && a[0].running());
		let OtherWindow = task(2, r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1201.5006.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe", Some("AmazonVideo.PrimeVideo_pwbj9vvecjh7j!App"));
		assert!(!pin_matches(&Chatgpt, &OtherWindow.group(), std::slice::from_ref(&OtherWindow)), "a different package never joins by program");
		let PlainWindow = task(3, r"C:\Program Files\WindowsApps\OpenAI.Codex_26.1201.5006.0_x64__2p2nqsd0c76g0\app\ChatGPT.exe", None);
		assert!(!pin_matches(&Chatgpt, &PlainWindow.group(), std::slice::from_ref(&PlainWindow)), "no package on the window: the host program alone is not this app");

	}

	#[test]
	fn two_of_microsofts_own_apps_on_one_program_stay_apart() {

		let Sticky = pin("Sticky Notes", Some(r"C:\Program Files\WindowsApps\Microsoft.Office.OneNote_16001.18000.0_x64__8wekyb3d8bbwe\onenote.exe"), Some("Microsoft.MicrosoftStickyNotes_8wekyb3d8bbwe!App"));
		let Window = task(1, r"C:\Program Files\WindowsApps\Microsoft.Office.OneNote_16001.18000.0_x64__8wekyb3d8bbwe\onenote.exe", Some("Microsoft.Office.OneNote_8wekyb3d8bbwe!microsoft.onenoteim"));
		assert!(!pin_matches(&Sticky, &Window.group(), std::slice::from_ref(&Window)), "OneNote is not Sticky Notes");
		let Items = merge(&[Sticky], vec![group(vec![Window])], 0);
		assert_eq!(apps(&Items).len(), 2, "the pin and OneNote's own icon");

	}

	#[test]
	fn an_installed_site_whose_window_names_no_command_is_known_by_its_id() {

		const CHROME: &str = r"C:\Program Files\Google\Chrome\Application\chrome.exe";

		let Window = task(7, CHROME, Some("Chrome._crx_nmdapfmgcgajkdlodpddjgclnn"));
		let Items = merge_with(&[], vec![group(vec![Window.clone()])], 0, |_| true, &|_| true);
		let a = apps(&Items)[0].clone();
		assert_eq!(a.icon, IconSource::Packaged("Chrome._crx_nmdapfmgcgajkdlodpddjgclnn".into()));
		assert_eq!(a.launch, Some(Launch::Packaged("Chrome._crx_nmdapfmgcgajkdlodpddjgclnn".into())));
		let Pinned = crate::dock::ownpins::pin_from_app(&a).unwrap().to_pinned();
		assert!(pin_matches(&Pinned, &Window.group(), std::slice::from_ref(&Window)));
		let Tab = task(8, CHROME, Some("Chrome"));
		let Gone = merge_with(&[], vec![group(vec![Window.clone()])], 0, |_| true, &|_| false);
		assert_eq!(apps(&Gone)[0].icon, IconSource::File(CHROME.into()));
		assert!(!pin_matches(&Pinned, &Tab.group(), std::slice::from_ref(&Tab)));

	}

	#[test]
	fn no_pins_no_windows_leaves_the_places_alone() {

		let Items = merge(&[], vec![], 0);
		assert_eq!(Items, vec![DockItem::Place(Place::RecycleBin), DockItem::Place(Place::Downloads)]);

	}

	#[test]
	fn click_decision() {

		assert_eq!(click_action(&[], 7, false), ClickAction::Start, "not running: start it");
		assert_eq!(click_action(&[3, 4], 9, false), ClickAction::Raise(3), "running, not in front: its last used window");
		assert_eq!(click_action(&[3, 4], 4, false), ClickAction::Minimize(4), "in front: minimise the one in front");
		assert_eq!(click_action(&[3, 4], 3, false), ClickAction::Minimize(3));
		assert_eq!(click_action(&[3], 0, false), ClickAction::Raise(3), "nothing in front at all");
		assert_eq!(middle_click_action(), ClickAction::Start, "middle click: another instance");

	}

	#[test]
	fn middle_click_decision() {

		use IconMiddleClick::*;
		assert_eq!(icon_middle_click(true, true), CloseLast);
		assert_eq!(icon_middle_click(true, false), NewInstance, "the switch off: another instance, as before");
		assert_eq!(icon_middle_click(false, true), NewInstance, "nothing runs: nothing to close");

	}

	#[test]
	fn a_minimised_window_that_is_still_in_front_is_restored_by_the_click() {

		assert_eq!(click_action(&[3, 4], 3, true), ClickAction::Raise(3), "the window in front is the minimised one");
		assert_eq!(click_action(&[3, 4], 4, true), ClickAction::Raise(4), "whichever of its windows it is");
		assert_eq!(click_action(&[3], 0, true), ClickAction::Raise(3), "another window in front: its last used one, as before");

	}

	fn packaged_pin(Name: &str, Id: &str) -> PinnedApp {
		PinnedApp { name: Name.into(), aumid: Some(Id.to_lowercase()), exe: None, launch: Launch::Packaged(Id.into()), icon: IconSource::Packaged(Id.into()) }
	}

	#[test]
	fn a_packaged_app_is_one_item_whether_pinned_or_not() {

		let Pins = vec![packaged_pin("Telegram Desktop", "TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store"), packaged_pin("Spotify", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify")];
		let Tasks = vec![
			task(10, r"C:\Program Files\WindowsApps\telegrammessengerllp.telegramdesktop_7.3.3.0_x64__t4vj0pshhgkwm\telegram.exe", None),
			task(11, r"C:\Program Files\WindowsApps\spotifyab.spotifymusic_1.308.620.0_x64__zpdnekdrzrea0\spotify.exe", None),
			task(12, r"C:\Program Files\WindowsApps\5319275a.whatsappdesktop_2.2642.101.0_x64__cv1g1gvanyjgm\whatsapp.root.exe", None),
		];
		let Ids = |Pid: u32| match Pid {
			10 => Some("TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store".to_string()),
			11 => Some("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".to_string()),
			12 => Some("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".to_string()),
			_ => None,
		};
		let Items = merge(&Pins, crate::tasklist::grouped(super::super::identity::with_process_ids(Tasks, Ids)), 0);
		let a = apps(&Items);
		assert_eq!(a.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), vec!["Telegram Desktop", "Spotify", "Whatsapp.root"], "no second Telegram or Spotify");
		assert_eq!(a[0].windows, vec![10]);
		assert_eq!(a[1].windows, vec![11]);
		assert!(a[0].pinned && a[1].pinned && !a[2].pinned);
		assert_eq!(a[2].icon, IconSource::Packaged("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into()));
		assert_eq!(a[2].launch, Some(Launch::Packaged("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".into())));
		let Tasks = vec![task(10, r"C:\Program Files\WindowsApps\telegrammessengerllp.telegramdesktop_7.3.3.0_x64__t4vj0pshhgkwm\telegram.exe", None)];
		let Items = merge(&Pins[..1], crate::tasklist::grouped(Tasks), 0);
		assert_eq!(apps(&Items).len(), 2, "the id is what lets the pin and the window meet");

	}

	#[test]
	fn a_pin_and_a_window_that_name_the_same_id_in_other_case_still_meet() {

		let p = packaged_pin("Spotify", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify");
		assert!(pin_matches(&p, &"SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify".to_lowercase(), &[]));
		assert!(!pin_matches(&p, &"TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store".to_lowercase(), &[]), "another package");
		assert!(!pin_matches(&p, "spotifyab.spotifymusic_zpdnekdrzrea0!other", &[]), "another app of the same package is another app");

	}

	#[test]
	fn the_icon_chain_tries_the_app_then_its_windows_then_its_package() {

		let T = |H: isize| task(H, r"C:\x\a.exe", None);
		let app = |a: Vec<DockItem>| match a.into_iter().next() {
			Some(DockItem::App(a)) => a,
			_ => panic!("an app"),
		};
		let Plain = app(merge(&[], vec![group(vec![T(1), T(2), T(3), T(4)])], 0));
		assert_eq!(Plain.icon_chain(), vec![IconSource::File(PathBuf::from(r"C:\x\a.exe")), IconSource::Window(1), IconSource::Window(2), IconSource::Window(3)]);
		let Pk = app(merge(&[], vec![group(vec![task(9, r"C:\p\telegram.exe", Some("TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store"))])], 0));
		assert_eq!(Pk.icon_chain(), vec![IconSource::Packaged("TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store".into()), IconSource::Window(9)]);
		let Idle = app(merge(&[pin("Idle", Some(r"C:\i\i.exe"), None)], vec![], 0));
		assert_eq!(Idle.icon_chain().len(), 1);
		let mut PackagedPinRunning = app(merge(&[pin("P", Some(r"C:\i\i.exe"), Some("Pkg.Name_abcdefghijklm!App"))], vec![group(vec![T(5)])], 0));
		PackagedPinRunning.windows = vec![5];
		assert_eq!(PackagedPinRunning.icon_chain().last(), Some(&IconSource::Packaged("pkg.name_abcdefghijklm!app".into())));
		PackagedPinRunning.icon = IconSource::File(PathBuf::from(r"C:\icons\mine.ico"));
		assert!(!PackagedPinRunning.icon_chain().iter().any(|s| matches!(s, IconSource::Packaged(_))));

	}

	#[test]
	fn a_pin_with_a_picture_of_its_own_keeps_it_while_the_app_runs() {

		let mut p = pin("Firefox", Some(r"C:\f\firefox.exe"), None);
		p.icon = IconSource::File(PathBuf::from(r"C:\icons\fox.ico"));
		let PictureIsAnIcon = |F: &Path| super::super::iconload::is_picture_file(F);
		let Items = merge_with(&[p], vec![group(vec![task(7, r"C:\f\firefox.exe", None)])], 0, PictureIsAnIcon, &|_| true);
		match Items.into_iter().next() {
			Some(DockItem::App(a)) => assert_eq!(a.icon, IconSource::File(PathBuf::from(r"C:\icons\fox.ico"))),
			_ => panic!("an app"),
		}
		assert!(super::super::iconload::is_picture_file(Path::new(r"C:\a\B.ICO")));
		assert!(!super::super::iconload::is_picture_file(Path::new(r"C:\a\b.exe")));

	}

	#[test]
	fn packaged_ids_are_recognised() {

		assert!(looks_packaged("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
		assert!(looks_packaged("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
		assert!(!looks_packaged("Chrome"));
		assert!(!looks_packaged("Microsoft.Windows.Explorer"));
		assert!(!looks_packaged(r"C:\Program Files\x_y!z.exe"));
		assert!(!looks_packaged("Pkg_abc!"));

	}

	#[test]
	fn slots_follow_the_items() {

		let Items = merge(&[pin("A", Some("a.exe"), None)], vec![], 0);
		use super::super::hover::Slot::*;
		assert_eq!(slots(&Items), vec![Icon, Separator, Icon, Icon]);

	}

	#[test]
	fn places_know_their_icon_and_open_argument() {

		assert_eq!(Place::RecycleBin.open_argument(), "shell:RecycleBinFolder");
		assert!(!Place::Downloads.open_argument().is_empty());
		assert_eq!(Place::TaskManager.open_argument(), "taskmgr");
		assert!(matches!(Place::RecycleBin.icon_source(), IconSource::Shell(_)));
		assert!(matches!(Place::TaskManager.icon_source(), IconSource::File(_)));

	}
}

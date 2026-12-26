use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::model::{DockApp, IconSource, Launch, PinnedApp, is_uuid, is_web_app, looks_packaged};

pub const FILE: &str = "dock-pins.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum LaunchRec {
	Link { path: PathBuf },
	Exe { path: PathBuf, #[serde(default)] args: String },
	Packaged { id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum IconRec {
	File { path: PathBuf },
	Resource { file: PathBuf, index: i32 },
	Packaged { id: String },
	Shell { name: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnPin {
	pub name: String,
	#[serde(default)]
	pub aumid: Option<String>,
	#[serde(default)]
	pub exe: Option<String>,
	pub launch: LaunchRec,
	pub icon: IconRec,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub screen: Option<String>,
}

impl OwnPin {
	pub fn from_pinned(P: &PinnedApp) -> OwnPin {
		OwnPin {
			name: P.name.clone(),
			aumid: P.aumid.clone(),
			exe: P.exe.clone(),
			launch: match &P.launch {
				Launch::Link(path) => LaunchRec::Link { path: path.clone() },
				Launch::Exe { path, args: Args } => LaunchRec::Exe { path: path.clone(), args: Args.clone() },
				Launch::Packaged(Id) => LaunchRec::Packaged { id: Id.clone() },
			},
			icon: match &P.icon {
				IconSource::File(path) => IconRec::File { path: path.clone() },
				IconSource::Resource { file: File, index: Index } => IconRec::Resource { file: File.clone(), index: *Index },
				IconSource::Packaged(Id) => IconRec::Packaged { id: Id.clone() },
				IconSource::Shell(Name) => IconRec::Shell { name: Name.clone() },
				IconSource::Window(_) => IconRec::Shell { name: String::new() },
			},
			screen: None,
		}
	}

	pub fn to_pinned(&self) -> PinnedApp {
		PinnedApp {
			name: self.name.clone(),
			aumid: self.aumid.clone(),
			exe: self.exe.clone(),
			launch: match &self.launch {
				LaunchRec::Link { path } => Launch::Link(path.clone()),
				LaunchRec::Exe { path, args: Args } => Launch::Exe { path: path.clone(), args: Args.clone() },
				LaunchRec::Packaged { id: Id } => Launch::Packaged(Id.clone()),
			},
			icon: match &self.icon {
				IconRec::File { path } => IconSource::File(path.clone()),
				IconRec::Resource { file: File, index: Index } => IconSource::Resource { file: File.clone(), index: *Index },
				IconRec::Packaged { id: Id } => IconSource::Packaged(Id.clone()),
				IconRec::Shell { name: Name } => IconSource::Shell(Name.clone()),
			},
		}
	}

	fn program(&self) -> Option<String> {
		self.exe.clone().or_else(|| match &self.launch {
			LaunchRec::Exe { path, .. } | LaunchRec::Link { path } => Some(path.to_string_lossy().to_lowercase()),
			LaunchRec::Packaged { .. } => None,
		})
	}
}

fn app_id_of(Key: &str, Exe: &str) -> Option<String> {

	let Key = Key.to_lowercase();
	let Program = Key == Exe || Key.contains(['\\', '/']) || Key.starts_with("pid:");
	(!Key.is_empty() && !Program && !is_web_app(&Key) && !is_uuid(&Key)).then_some(Key)

}

pub fn pin_from_app(App: &DockApp) -> Option<OwnPin> {

	let launch = App.launch.as_ref()?;
	let (LaunchRec, Exe, Aumid) = match launch {
		Launch::Link(path) => (LaunchRec::Link { path: path.clone() }, None, None),
		Launch::Exe { path, args: Args } => {
			let Exe = path.to_string_lossy().to_lowercase();
			let Id = app_id_of(&App.key, &Exe);
			(LaunchRec::Exe { path: path.clone(), args: Args.clone() }, Some(Exe), Id)
		}
		Launch::Packaged(Id) => (LaunchRec::Packaged { id: Id.clone() }, None, Some(Id.to_lowercase())),
	};
	let Icon = match &App.icon {
		IconSource::File(path) => IconRec::File { path: path.clone() },
		IconSource::Resource { file: File, index: Index } => IconRec::Resource { file: File.clone(), index: *Index },
		IconSource::Packaged(Id) => IconRec::Packaged { id: Id.clone() },
		IconSource::Shell(Name) => IconRec::Shell { name: Name.clone() },
		IconSource::Window(_) => match launch {
			Launch::Exe { path, .. } | Launch::Link(path) => IconRec::File { path: path.clone() },
			Launch::Packaged(Id) => IconRec::Packaged { id: Id.clone() },
		},
	};
	Some(OwnPin { name: App.name.clone(), aumid: Aumid, exe: Exe, launch: LaunchRec, icon: Icon, screen: None })

}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinFile {
	pub version: u32,
	pub seeded: bool,
	pub pins: Vec<OwnPin>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub left: Vec<OwnPin>,
}

impl Default for PinFile {
	fn default() -> Self {
		PinFile { version: 1, seeded: false, pins: Vec::new(), left: Vec::new() }
	}
}

fn same_pin(P: &OwnPin, Pin: &OwnPin) -> bool {
	(Pin.aumid.is_some() && P.aumid == Pin.aumid)
		|| (Pin.exe.is_some() && P.exe == Pin.exe)
		|| match (&P.launch, &Pin.launch) {
			(LaunchRec::Link { path: a }, LaunchRec::Link { path: b }) => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
			(LaunchRec::Exe { path: Pa, args: Aa }, LaunchRec::Exe { path: Pb, args: Ab }) => {
				Pa.to_string_lossy().eq_ignore_ascii_case(&Pb.to_string_lossy()) && Aa == Ab
			}
			(LaunchRec::Packaged { id: a }, LaunchRec::Packaged { id: b }) => a.eq_ignore_ascii_case(b),
			_ => false,
		}
}

fn find_in(List: &[OwnPin], App: &DockApp) -> Option<usize> {

	let Key = App.key.to_lowercase();
	let Same = |F: &dyn Fn(&OwnPin) -> bool| List.iter().position(F);
	Same(&|P| P.aumid.as_deref() == Some(Key.as_str()))
		.or_else(|| Same(&|P| P.exe.as_deref() == Some(Key.as_str())))
		.or_else(|| {
			let Theirs = match &App.launch {
				Some(Launch::Exe { path, .. }) | Some(Launch::Link(path)) => Some(path.to_string_lossy().to_lowercase()),
				_ => None,
			}?;
			Same(&|P| P.program().as_deref() == Some(Theirs.as_str()))
		})
		.or_else(|| {
			let Name = App.name.trim().to_lowercase();
			(App.pinned && !Name.is_empty()).then(|| Same(&|P| P.name.trim().to_lowercase() == Name)).flatten()
		})

}

fn starts_in(List: &[OwnPin], App: &DockApp) -> Option<usize> {

	let Key = App.key.to_lowercase();
	if !App.pinned && (is_web_app(&Key) || is_uuid(&Key)) {
		return None;
	}
	List.iter().position(|P| Some(&P.to_pinned().launch) == App.launch.as_ref())

}

fn sure_in(List: &[OwnPin], App: &DockApp) -> Option<usize> {

	let Key = App.key.to_lowercase();
	starts_in(List, App).or_else(|| List.iter().position(|P| P.aumid.as_deref() == Some(Key.as_str()))).or_else(|| {
		let I = find_in(List, App).filter(|_| !is_web_app(&Key) && !is_uuid(&Key))?;
		let Program = List[I].program()?;
		(List.iter().filter(|P| P.program().as_ref() == Some(&Program)).count() == 1).then_some(I)
	})

}

fn alive_in(List: &[OwnPin], Exists: impl Fn(&Path) -> bool) -> Vec<usize> {
	List.iter()
		.enumerate()
		.filter(|(_, P)| match &P.launch {
			LaunchRec::Link { path } | LaunchRec::Exe { path, .. } => Exists(path),
			LaunchRec::Packaged { .. } => true,
		})
		.map(|(I, _)| I)
		.collect()
}

impl PinFile {
	pub fn to_json(&self) -> String {
		serde_json::to_string_pretty(self).unwrap_or_default()
	}

	pub fn parse(Text: &str) -> Option<PinFile> {

		let V: serde_json::Value = serde_json::from_str(Text).ok()?;
		let Obj = V.as_object()?;
		let Pins = Obj
			.get("pins")
			.and_then(|P| P.as_array())
			.map(|a| a.iter().filter_map(|E| serde_json::from_value::<OwnPin>(E.clone()).ok()).filter(|P| !P.name.trim().is_empty()).collect())
			.unwrap_or_default();
		let Left = Obj
			.get("left")
			.and_then(|P| P.as_array())
			.map(|a| a.iter().filter_map(|E| serde_json::from_value::<OwnPin>(E.clone()).ok()).filter(|P| !P.name.trim().is_empty()).collect())
			.unwrap_or_default();
		Some(PinFile {
			version: Obj.get("version").and_then(|X| X.as_u64()).unwrap_or(1) as u32,
			seeded: Obj.get("seeded").and_then(|X| X.as_bool()).unwrap_or(false),
			pins: Pins,
			left: Left,
		})

	}

	pub fn seed(&mut self, Taskbar: &[PinnedApp]) {

		if self.seeded {
			return;
		}
		if self.pins.is_empty() {
			self.pins = Taskbar.iter().map(OwnPin::from_pinned).collect();
		}
		self.seeded = true;

	}

	pub fn find(&self, App: &DockApp) -> Option<usize> {
		find_in(&self.pins, App)
	}

	pub fn find_left(&self, App: &DockApp) -> Option<usize> {
		find_in(&self.left, App)
	}

	pub fn is_pinned(&self, App: &DockApp) -> bool {
		self.find(App).is_some() || self.find_left(App).is_some()
	}

	pub fn pin(&mut self, App: &DockApp) -> bool {
		self.pin_with(App, |_| true)
	}

	pub fn pin_with(&mut self, App: &DockApp, Exists: impl Fn(&Path) -> bool) -> bool {

		if self.find_left(App).is_some() {
			return false;
		}
		if let Some(I) = self.find(App) {
			let Alive = match &self.pins[I].launch {
				LaunchRec::Link { path } | LaunchRec::Exe { path, .. } => Exists(path),
				LaunchRec::Packaged { .. } => true,
			};
			if Alive {
				return false;
			}
			return match pin_from_app(App) {
				Some(P) => {
					self.pins[I] = P;
					true
				}
				None => false,
			};
		}
		match pin_from_app(App) {
			Some(P) => {
				self.pins.push(P);
				true
			}
			None => false,
		}

	}

	pub(super) fn has_screen(&self, App: &DockApp) -> bool {

		let Pin = sure_in(&self.pins, App).map(|I| &self.pins[I]).or_else(|| sure_in(&self.left, App).map(|I| &self.left[I]));
		Pin.is_some_and(|P| P.screen.is_some())

	}

	pub fn pin_on(&mut self, App: &DockApp, Screen: Option<String>, Exists: impl Fn(&Path) -> bool) -> bool {

		let Pinned = starts_in(&self.pins, App).is_some();
		if !Pinned && let Some(I) = sure_in(&self.left, App) {
			return std::mem::replace(&mut self.left[I].screen, Screen.clone()) != Screen;
		}
		let Added = !Pinned && self.pin_with(App, Exists);
		let Some(I) = sure_in(&self.pins, App) else { return Added };
		if self.pins[I].screen == Screen {
			return Added;
		}
		self.pins[I].screen = Screen;
		true

	}

	pub fn pin_custom(&mut self, Pin: OwnPin) -> bool {

		let Same = self.pins.iter().chain(&self.left).any(|P| same_pin(P, &Pin));
		if Same {
			return false;
		}
		self.pins.push(Pin);
		true

	}

	pub fn unpin(&mut self, App: &DockApp) -> bool {
		match self.find(App) {
			Some(I) => {
				self.pins.remove(I);
				true
			}
			None => match self.find_left(App) {
				Some(I) => {
					self.left.remove(I);
					true
				}
				None => false,
			},
		}
	}

	pub fn pin_left(&mut self, Pin: OwnPin) -> bool {

		if self.left.iter().any(|P| same_pin(P, &Pin)) {
			return false;
		}
		match self.pins.iter().position(|P| same_pin(P, &Pin)) {
			Some(I) => {
				let Own = self.pins.remove(I);
				self.left.push(Own);
			}
			None => self.left.push(Pin),
		}
		true

	}

	pub fn pin_left_app(&mut self, App: &DockApp) -> bool {

		if self.find_left(App).is_some() {
			return false;
		}
		match self.find(App) {
			Some(I) => {
				let Own = self.pins.remove(I);
				self.left.push(Own);
				true
			}
			None => match pin_from_app(App) {
				Some(Pin) => {
					self.left.push(Pin);
					true
				}
				None => false,
			},
		}

	}

	pub fn pin_middle_app(&mut self, App: &DockApp) -> bool {
		match self.find_left(App) {
			Some(I) => {
				let Own = self.left.remove(I);
				self.pins.push(Own);
				true
			}
			None => false,
		}
	}

	pub fn left_alive(&self, Exists: impl Fn(&Path) -> bool) -> Vec<PinnedApp> {
		alive_in(&self.left, Exists).into_iter().map(|I| self.left[I].to_pinned()).collect()
	}

	pub fn alive(&self, Exists: impl Fn(&Path) -> bool) -> Vec<PinnedApp> {
		self.alive_indices(Exists).into_iter().map(|I| self.pins[I].to_pinned()).collect()
	}

	pub fn alive_screens(&self, Exists: impl Fn(&Path) -> bool) -> Vec<(PinnedApp, String)> {

		let Given = self.pins.iter().chain(&self.left).filter_map(|P| P.screen.clone().map(|S| (P, S)));
		Given.filter(|(P, _)| !alive_in(std::slice::from_ref(*P), &Exists).is_empty()).map(|(P, S)| (P.to_pinned(), S)).collect()

	}

	pub fn alive_indices(&self, Exists: impl Fn(&Path) -> bool) -> Vec<usize> {
		alive_in(&self.pins, Exists)
	}
}

pub fn localize_links(Pins: Vec<PinnedApp>, mut Copy: impl FnMut(&Path) -> Option<PathBuf>) -> Vec<PinnedApp> {
	Pins.into_iter()
		.map(|mut P| {
			if let Launch::Link(Original) = &P.launch
				&& let Some(Own) = Copy(Original)
			{
				P.launch = Launch::Link(Own);
			}
			P
		})
		.collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded {
	Absent,
	Unreadable,
	Found(PinFile),
}

pub fn load_checked(path: &Path) -> Loaded {

	let mut Last = Loaded::Unreadable;
	for Attempt in 0..4 {
		if Attempt > 0 {
			std::thread::sleep(std::time::Duration::from_millis(40));
		}
		Last = match std::fs::read_to_string(path) {
			Ok(Text) => PinFile::parse(&Text).map_or(Loaded::Unreadable, Loaded::Found),
			Err(E) if E.kind() == std::io::ErrorKind::NotFound => return Loaded::Absent,
			Err(_) => Loaded::Unreadable,
		};
		if Last != Loaded::Unreadable {
			return Last;
		}
	}
	Last

}

#[derive(Debug, PartialEq, Eq)]
pub enum Effective {
	Own(Vec<PinnedApp>),
	Taskbar,
	Unreadable,
}

pub fn effective(path: &Path, Exists: impl Fn(&Path) -> bool) -> Effective {
	match load_checked(path) {
		Loaded::Found(F) if F.seeded => Effective::Own(F.alive(Exists)),
		Loaded::Unreadable => Effective::Unreadable,
		_ => Effective::Taskbar,
	}
}

pub fn set_aside(path: &Path) -> std::io::Result<PathBuf> {

	for n in 1..100 {
		let Name = if n == 1 { "broken".to_string() } else { format!("broken{n}") };
		let To = path.with_extension(format!("json.{Name}"));
		if !To.exists() {
			std::fs::rename(path, &To)?;
			return Ok(To);
		}
	}
	Err(std::io::Error::other("too many set-aside dock pin files"))

}

pub fn save(path: &Path, File: &PinFile) -> std::io::Result<()> {

	if let Some(Dir) = path.parent() {
		std::fs::create_dir_all(Dir)?;
	}
	let Tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
	{
		let mut F = std::fs::File::create(&Tmp)?;
		F.write_all(File.to_json().as_bytes())?;
		F.sync_all()?;
	}
	std::fs::rename(&Tmp, path).inspect_err(|_| {
		let _ = std::fs::remove_file(&Tmp);
	})

}

pub fn relocated(path: &Path, ListDirs: impl Fn(&Path) -> Vec<PathBuf>, Exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {

	let File = path.file_name()?;
	let Folder = path.parent()?;
	let Base = Folder.parent()?;
	let Name = Folder.file_name()?.to_string_lossy().to_string();
	let Stem = version_stem(&Name)?;
	ListDirs(Base)
		.into_iter()
		.filter(|d| d.as_path() != Folder)
		.filter(|d| d.file_name().is_some_and(|n| version_stem(&n.to_string_lossy()).as_deref() == Some(Stem.as_str())))
		.map(|d| d.join(File))
		.filter(|F| Exists(F))
		.max_by(|a, b| version_key(a).cmp(&version_key(b)))

}

fn addon_in_use(path: &Path) -> Option<PathBuf> {

	let Addon = path.parent()?.parent()?;
	if !Addon.parent()?.file_name()?.eq_ignore_ascii_case("addons") {
		return None;
	}
	let Installed: serde_json::Value = serde_json::from_slice(&std::fs::read(Addon.join("installed.json")).ok()?).ok()?;
	let Program = Addon.join(Installed["version"].as_str()?).join(path.file_name()?);
	(Program != path && Program.exists()).then_some(Program)

}

fn version_stem(Name: &str) -> Option<String> {

	let At = Name.find(|c: char| c.is_ascii_digit())?;
	let Rest = &Name[At..];
	Rest.contains('.').then(|| Name[..At].to_lowercase())

}

fn version_key(Program: &Path) -> Vec<u64> {

	let Name = Program.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
	Name.split(|c: char| !c.is_ascii_digit()).filter(|S| !S.is_empty()).filter_map(|S| S.parse().ok()).collect()

}

fn repair_taskbar_tab_icon(Pin: &mut OwnPin) -> bool {

	let Program = match &Pin.launch {
		LaunchRec::Exe { path, .. } => Some(path.clone()),
		_ => Pin.exe.as_ref().map(PathBuf::from),
	};
	let Some(Program) = Program.filter(|P| {
		let Text = P.to_string_lossy().replace('/', "\\");
		Text.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case("firefox.exe"))
	}) else {
		return false;
	};
	let Wrong = match &Pin.icon {
		IconRec::File { path } | IconRec::Resource { file: path, .. } => {
			let P = path.to_string_lossy().replace('/', "\\").to_lowercase();
			P.contains("\\taskbartabs\\icons\\") && P.ends_with(".ico")
		}
		_ => false,
	};
	if !Wrong {
		return false;
	}
	Pin.icon = IconRec::File { path: Program };
	true

}

fn repair_link_pins(Pins: &mut [OwnPin], Resolve: impl Fn(&Path, &str) -> Option<PinnedApp>) -> usize {

	let mut Count = 0;
	for Pin in Pins {
		if Pin.exe.is_some() || Pin.aumid.is_some() {
			continue;
		}
		let LaunchRec::Link { path } = &Pin.launch else { continue };
		let path = path.clone();
		let Some(Read) = Resolve(&path, &Pin.name) else { continue };
		if Read.exe.is_none() && Read.aumid.is_none() {
			continue;
		}
		Pin.exe = Read.exe.clone();
		Pin.aumid = Read.aumid.clone();
		if matches!(&Pin.icon, IconRec::File { path: icon } if *icon == path) {
			Pin.icon = OwnPin::from_pinned(&Read).icon;
		}
		Count += 1;
	}
	Count

}

pub fn heal(path: &Path) -> usize {

	let _guard = LOCK.lock().unwrap_or_else(|P| P.into_inner());
	let Loaded::Found(mut File) = load_checked(path) else { return 0 };
	let ListDirs = |d: &Path| -> Vec<PathBuf> {
		std::fs::read_dir(d).map(|R| R.flatten().filter(|E| E.path().is_dir()).map(|E| E.path()).collect()).unwrap_or_default()
	};
	let mut Changed = repair_store_pins(&mut File.pins, super::identity::store_id);
	Changed += repair_link_pins(&mut File.pins, super::pins::pinned_from_shortcut);
	Changed += repair_link_pins(&mut File.left, super::pins::pinned_from_shortcut);
	let Started: Vec<PathBuf> = File.pins.iter().chain(&File.left).filter_map(|P| match &P.launch {
		LaunchRec::Exe { path, .. } => Some(path.clone()),
		_ => None,
	}).collect();
	for Pin in File.pins.iter_mut().chain(File.left.iter_mut()) {
		if repair_taskbar_tab_icon(Pin) {
			log::info!("dock: the pin of {} got its own icon back", Pin.name);
			Changed += 1;
		}
		let LaunchRec::Exe { path: Old, .. } = &Pin.launch else { continue };
		let InUse = addon_in_use(Old).filter(|New| !Started.contains(New));
		if InUse.is_none() && Old.exists() {
			let IconGone = match &Pin.icon {
				IconRec::File { path } | IconRec::Resource { file: path, .. } => {
					path != Old && !path.exists() && path.to_string_lossy().replace('/', "\\").to_lowercase().contains("\\microsoft\\installer\\")
				}
				_ => false,
			};
			if IconGone {
				Pin.icon = IconRec::File { path: Old.clone() };
				log::info!("dock: the pin of {} lost its icon file, the program's own icon stands in", Pin.name);
				Changed += 1;
			}
			continue;
		}
		let Some(New) = InUse.or_else(|| relocated(Old, ListDirs, |F| F.exists())) else { continue };
		let Old = Old.clone();
		if let LaunchRec::Exe { path, .. } = &mut Pin.launch {
			*path = New.clone();
		}
		let OldLower = Old.to_string_lossy().to_lowercase();
		if Pin.exe.as_deref() == Some(OldLower.as_str()) {
			Pin.exe = Some(New.to_string_lossy().to_lowercase());
		}
		match &mut Pin.icon {
			IconRec::File { path } if *path == Old => *path = New.clone(),
			IconRec::Resource { file: File, .. } if *File == Old => *File = New.clone(),
			_ => {}
		}
		log::info!("dock: the pin of {} moved to {} (the app updated itself)", Pin.name, New.display());
		Changed += 1;
	}
	if Changed > 0
		&& let Err(E) = save(path, &File)
	{
		log::warn!("dock: the healed pins could not be written: {E}");
	}
	Changed

}

fn repair_store_pins(Pins: &mut Vec<OwnPin>, Resolve: impl Fn(&Path) -> Option<String>) -> usize {

	let mut Known: Vec<String> = Pins.iter().filter_map(|P| match &P.launch {
		LaunchRec::Packaged { id: Id } => Some(Id.to_lowercase()),
		_ => None,
	}).collect();
	let mut Count = 0;
	Pins.retain_mut(|Pin| {
		let LaunchRec::Exe { path, args: Args } = &Pin.launch else { return true };
		if !Args.is_empty() || Pin.aumid.as_deref().is_some_and(|Id| looks_packaged(Id) || is_web_app(Id) || is_uuid(Id)) || !matches!(&Pin.icon, IconRec::File { path: icon } if icon == path) {
			return true;
		}
		let Some(Id) = Resolve(path) else { return true };
		Count += 1;
		let Key = Id.to_lowercase();
		if Known.contains(&Key) { return false; }
		Known.push(Key.clone());
		Pin.aumid = Some(Key);
		Pin.exe = None;
		Pin.launch = LaunchRec::Packaged { id: Id.clone() };
		Pin.icon = IconRec::Packaged { id: Id };
		true
	});
	Count

}

#[derive(Debug, PartialEq, Eq)]
pub enum ChangeError {
	TaskbarUnavailable,
	Disk(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Changed {
	Written,
	Same,
}

static LOCK: Mutex<()> = Mutex::new(());

pub fn empty_read_is_believable(FolderListed: bool, UnreadableLinks: usize) -> bool {
	FolderListed && UnreadableLinks == 0
}

pub fn unreadable_lasts(First: &[String], Again: &[String]) -> bool {
	!First.is_empty() && First == Again
}

pub fn change(
	path: &Path,
	Taskbar: impl FnOnce() -> Option<Vec<PinnedApp>>,
	CopyLinks: impl FnOnce(Vec<PinnedApp>) -> Vec<PinnedApp>,
	Edit: impl FnOnce(&mut PinFile) -> bool,
) -> Result<Changed, ChangeError> {

	let _guard = LOCK.lock().unwrap_or_else(|P| P.into_inner());
	let loaded = load_checked(path);
	let mut SeededNow: Vec<OwnPin> = Vec::new();
	let mut File = match &loaded {
		Loaded::Found(F) if F.seeded => F.clone(),
		Other => {
			let Taskbar = Taskbar().ok_or(ChangeError::TaskbarUnavailable)?;
			let mut F = match Other {
				Loaded::Found(F) => F.clone(),
				_ => PinFile::default(),
			};
			let WasEmpty = F.pins.is_empty();
			F.seed(&Taskbar);
			if WasEmpty {
				SeededNow = F.pins.clone();
			}
			F
		}
	};
	if !Edit(&mut File) {
		return Ok(Changed::Same);
	}
	let At: Vec<usize> = File.pins.iter().enumerate().filter(|(_, P)| SeededNow.contains(P)).map(|(I, _)| I).collect();
	if !At.is_empty() {
		let Local = CopyLinks(At.iter().map(|&I| File.pins[I].to_pinned()).collect());
		for (&I, L) in At.iter().zip(Local) {
			File.pins[I] = OwnPin::from_pinned(&L);
		}
	}
	if loaded == Loaded::Unreadable {
		set_aside(path).map_err(|E| ChangeError::Disk(E.to_string()))?;
	}
	save(path, &File).map_err(|E| ChangeError::Disk(E.to_string()))?;
	Ok(Changed::Written)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn own(E: Effective) -> Vec<PinnedApp> {
		match E {
			Effective::Own(V) => V,
			Other => panic!("not the dock's own list: {Other:?}"),
		}
	}

	fn pinned(Name: &str, Aumid: Option<&str>, Exe: Option<&str>) -> PinnedApp {
		PinnedApp {
			name: Name.into(),
			aumid: Aumid.map(str::to_lowercase),
			exe: Exe.map(str::to_lowercase),
			launch: Launch::Link(PathBuf::from(format!(r"C:\pins\{Name}.lnk"))),
			icon: IconSource::File(PathBuf::from(Exe.unwrap_or("x.exe"))),
		}
	}

	fn dock_app(Name: &str, Key: &str, launch: Option<Launch>, Pinned: bool) -> DockApp {
		DockApp { key: Key.into(), name: Name.into(), pinned: Pinned, launch, icon: IconSource::Window(7), windows: vec![7], active: false }
	}

	fn tmp(Name: &str) -> PathBuf {

		let d = std::env::temp_dir().join(format!("fw-dockpins-{}-{Name}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		d

	}

	#[test]
	fn only_a_plain_store_exe_pin_is_repaired_and_the_original_start_pin_wins() {

		let Id = "Demo_publisher!App";
		let path = PathBuf::from(r"C:\Apps\sample.exe");
		let Plain = OwnPin { name: "Sample".into(), aumid: None, exe: Some(path.to_string_lossy().to_lowercase()),
			launch: LaunchRec::Exe { path: path.clone(), args: String::new() }, icon: IconRec::File { path: path.clone() }, screen: None };
		let mut Pins = vec![Plain.clone()];
		assert_eq!(repair_store_pins(&mut Pins, |_| Some(Id.into())), 1);
		assert_eq!(Pins[0].icon, IconRec::Packaged { id: Id.into() });
		assert_eq!(Pins[0].launch, LaunchRec::Packaged { id: Id.into() });
		let mut Start = Pins[0].clone();
		Start.name = "From Start".into();
		let Custom = OwnPin { icon: IconRec::File { path: "chosen.ico".into() }, ..Plain.clone() };
		let Args = OwnPin { launch: LaunchRec::Exe { path, args: "--profile work".into() }, ..Plain.clone() };
		let mut Pins = vec![Plain, Custom.clone(), Start.clone(), Args.clone()];
		assert_eq!(repair_store_pins(&mut Pins, |_| Some(Id.into())), 1);
		assert_eq!(Pins, [Custom, Start, Args]);
		assert_eq!(repair_store_pins(&mut Pins, |_| panic!("nothing to repair")), 0);
		let Named = |Id: &str| OwnPin { aumid: Some(Id.into()), exe: Some(r"c:\apps\sample.exe".into()), launch: LaunchRec::Exe { path: r"C:\Apps\sample.exe".into(), args: String::new() },
			icon: IconRec::File { path: r"C:\Apps\sample.exe".into() }, name: "Sample".into(), screen: None };
		let mut Pins = vec![Named("desktop.runtime"), Named("other_family!app")];
		assert_eq!(repair_store_pins(&mut Pins, |_| Some(Id.into())), 1);
		assert_eq!(Pins[0].launch, LaunchRec::Packaged { id: Id.into() });
		assert_eq!(Pins[1], Named("other_family!app"));

	}

	#[test]
	fn a_desktop_shortcut_pin_saved_without_its_program_learns_it_from_the_shortcut() {

		let Link = PathBuf::from(r"C:\pins\YapFast.lnk");
		let Saved = OwnPin { name: "YapFast".into(), aumid: None, exe: None,
			launch: LaunchRec::Link { path: Link.clone() }, icon: IconRec::File { path: Link.clone() }, screen: None };
		let Known = OwnPin { exe: Some(r"c:\apps\other.exe".into()), ..Saved.clone() };
		let Unreadable = OwnPin { name: "Gone".into(), launch: LaunchRec::Link { path: PathBuf::from(r"C:\pins\Gone.lnk") }, ..Saved.clone() };
		let mut Pins = vec![Saved, Known.clone(), Unreadable.clone()];
		let Read = |path: &Path, Name: &str| {
			(path == Link).then(|| PinnedApp {
				name: Name.into(),
				aumid: None,
				exe: Some(r"c:\apps\yapfast.exe".into()),
				launch: Launch::Link(path.to_path_buf()),
				icon: IconSource::Resource { file: PathBuf::from(r"C:\icons\mine.ico"), index: 0 },
			})
		};
		assert_eq!(repair_link_pins(&mut Pins, Read), 1);
		assert_eq!(Pins[0].exe.as_deref(), Some(r"c:\apps\yapfast.exe"));
		assert_eq!(Pins[0].icon, IconRec::Resource { file: PathBuf::from(r"C:\icons\mine.ico"), index: 0 }, "the chosen icon stays");
		assert_eq!(Pins[1], Known, "a pin that knows its program is left alone");
		assert_eq!(Pins[2], Unreadable, "a shortcut that cannot be read changes nothing");
		assert_eq!(repair_link_pins(&mut Pins, Read), 0, "nothing more to repair");

	}

	#[test]
	fn an_app_dropped_on_the_left_island_stands_there_and_nowhere_else() {

		let (a, b) = (pinned("A", None, Some(r"c:\a.exe")), pinned("B", None, Some(r"c:\b.exe")));
		let mut F = PinFile::default();
		F.seed(&[a.clone(), b.clone()]);
		assert!(!F.to_json().contains("\"left\""), "a file with no left launchers is written as it always was");
		let RunningA = DockApp { windows: vec![7], ..dock_app("A", r"c:\a.exe", Some(a.launch.clone()), true) };
		assert!(F.pin_left_app(&RunningA));
		assert_eq!(F.alive(|_| true), [b.clone()]);
		assert_eq!(F.left_alive(|_| true), [a.clone()]);
		assert!(!F.pin_left_app(&RunningA), "it is there already");
		assert!(F.is_pinned(&RunningA), "its menu says it is on the dock");
		assert!(!F.pin(&RunningA), "and it is not pinned a second time in the middle");
		let c = dock_app("C", r"c:\c.exe", Some(Launch::Exe { path: PathBuf::from(r"c:\c.exe"), args: String::new() }), false);
		assert!(F.pin_left_app(&c));
		assert!(!F.pin_left_app(&dock_app("Ghost", "ghost", None, false)));
		assert_eq!(F.left.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["A", "C"]);
		assert!(!F.pin_left(OwnPin::from_pinned(&a)));
		assert!(F.pin_left(OwnPin::from_pinned(&b)));
		assert!(F.pins.is_empty() && F.left.len() == 3);
		let Back = PinFile::parse(&F.to_json()).unwrap();
		assert_eq!(Back, F);
		assert_eq!(Back.left_alive(|p| !p.to_string_lossy().contains("C.lnk") && !p.to_string_lossy().ends_with("c.exe")).len(), 2);
		let mut H = Back.clone();
		assert!(H.pin_middle_app(&RunningA));
		assert_eq!(H.pins.last().map(|p| p.name.as_str()), Some("A"));
		assert!(H.find_left(&RunningA).is_none() && !H.pin_middle_app(&RunningA));
		let mut G = Back.clone();
		assert!(G.unpin(&RunningA));
		assert!(G.find_left(&RunningA).is_none() && !G.is_pinned(&RunningA));
		assert!(PinFile::parse(r#"{"version":1,"seeded":true,"pins":[]}"#).unwrap().left.is_empty());

	}

	#[test]
	fn a_pin_given_to_one_screen_is_that_screens_until_it_is_given_back() {

		let mut F = PinFile::default();
		F.seed(&[pinned("A", None, Some(r"c:\a.exe")), pinned("B", None, Some(r"c:\b.exe"))]);
		assert!(!F.to_json().contains("\"screen\""), "a list with no such pin is written as it always was");
		let a = dock_app("A", r"c:\a.exe", None, true);
		let Left = r"\\?\DISPLAY#ABC1234#1".to_string();
		assert!(F.pin_on(&a, Some(Left.clone()), |_| true));
		assert!(!F.pin_on(&a, Some(Left.clone()), |_| true), "it is that screen's already");
		assert_eq!(F.pins.len(), 2, "the pin it had, not a second one");
		let Back = PinFile::parse(&F.to_json()).unwrap();
		assert_eq!(Back, F);
		assert_eq!(Back.alive_screens(|_| true), [(pinned("A", None, Some(r"c:\a.exe")), Left.clone())]);
		let c = dock_app("C", r"c:\c.exe", Some(Launch::Exe { path: PathBuf::from(r"c:\c.exe"), args: String::new() }), false);
		assert!(F.pin_on(&c, Some(Left.clone()), |_| true));
		assert_eq!(F.pins.last().and_then(|p| p.screen.clone()), Some(Left.clone()));
		assert!(!F.pin_on(&dock_app("Ghost", "ghost", None, false), Some(Left.clone()), |_| true));
		let mut G = F.clone();
		assert!(G.pin_left_app(&a));
		assert!(G.pin_on(&a, None, |_| true) && !G.pin_on(&a, None, |_| true));
		assert!(G.alive_screens(|_| true).iter().all(|(p, _)| p.name != "A"));
		assert!(G.pin_on(&a, Some(Left.clone()), |_| true));
		assert_eq!((G.pins.len(), G.left[0].screen.clone()), (2, Some(Left.clone())));
		assert!(G.alive_screens(|_| true).iter().any(|(p, s)| p.name == "A" && *s == Left), "the island is told of it with the pins");
		assert!(F.pin_on(&a, None, |_| true));
		assert!(!F.pin_on(&a, None, |_| true));
		assert_eq!(F.pins[0].screen, None);
		assert!(F.alive_screens(|p| !p.to_string_lossy().ends_with("c.exe")).is_empty());
		let Newer = PinFile::parse(r#"{"version":1,"seeded":true,"pins":[{"name":"Ok","launch":{"kind":"link","path":"a.lnk"},"icon":{"kind":"file","path":"a.exe"},"screen":"s","later":1}]}"#).unwrap();
		assert_eq!(Newer.pins[0].screen.as_deref(), Some("s"));

	}

	#[test]
	fn a_screen_is_given_to_the_pin_whose_menu_it_is_and_to_no_neighbour() {

		let Left = r"\\?\DISPLAY#ABC1234#1".to_string();
		let Screens = |F: &PinFile| F.pins.iter().map(|P| P.screen.clone()).collect::<Vec<_>>();
		let Exe = r"c:\tools\tool.exe";
		let mut F = PinFile { seeded: true, pins: ["One", "Two", "Three"].iter().map(|n| OwnPin::from_pinned(&pinned(n, None, Some(Exe)))).collect(), ..PinFile::default() };
		let Two = dock_app("Two", Exe, Some(pinned("Two", None, Some(Exe)).launch), true);
		assert_eq!(F.find(&Two), Some(0), "by the program it is the first");
		assert!(F.pin_on(&Two, Some(Left.clone()), |_| true));
		assert_eq!(Screens(&F), [None, Some(Left.clone()), None]);
		assert!(F.pin_on(&Two, None, |_| true));
		assert_eq!(Screens(&F), [None, None, None]);
		let Bare = dock_app("Tool", Exe, Some(Launch::Exe { path: PathBuf::from(Exe), args: String::new() }), false);
		assert!(!F.pin_on(&Bare, Some(Left.clone()), |_| true));
		assert_eq!(Screens(&F), [None, None, None]);

		let Browser = r"c:\apps\chrome.exe";
		let mut F = PinFile::default();
		F.seed(&[pinned("Chrome", None, Some(Browser))]);
		let Site = dock_app("Mail", "chrome._crx_abc", Some(Launch::Exe { path: PathBuf::from(Browser), args: "--app-id=abc".into() }), false);
		assert_eq!(F.find(&Site), Some(0));
		assert!(!F.pin_on(&Site, Some(Left.clone()), |_| true));
		assert_eq!(Screens(&F), [None]);
		let Known = dock_app("Mail", "chrome._crx_abc", Some(Launch::Packaged("Chrome._crx_abc".into())), false);
		assert!(F.pin_on(&Known, Some(Left.clone()), |_| true));
		assert_eq!(Screens(&F), [None, Some(Left)]);

	}

	#[test]
	fn a_site_window_that_starts_as_its_browser_does_is_not_the_browsers_launcher() {

		let Start = Launch::Exe { path: PathBuf::from(r"c:\apps\browser.exe"), args: String::new() };
		let mut F = PinFile { seeded: true, ..PinFile::default() };
		assert!(F.pin_left_app(&dock_app("Browser", "0123456789abcdef", Some(Start.clone()), false)));
		let Site = dock_app("Browser", "11111111-2222-3333-4444-555555555555", Some(Start), false);
		assert!(!F.pin_on(&Site, Some("left".into()), |_| true));
		assert_eq!((F.pins.len(), F.left[0].screen.clone()), (0, None));
		let Own = DockApp { pinned: true, ..Site.clone() };
		assert!(F.pin_on(&Own, Some("left".into()), |_| true));
		assert_eq!(F.left[0].screen.as_deref(), Some("left"));
		assert!(F.has_screen(&Own) && !F.has_screen(&Site), "and a drop of the site's window is not refused for the launcher's screen");

	}

	#[test]
	fn a_pin_keeps_its_screen_between_the_left_island_and_the_middle() {

		let mut F = PinFile::default();
		F.seed(&[pinned("A", None, Some(r"c:\a.exe")), pinned("B", None, Some(r"c:\b.exe"))]);
		let (a, b) = (dock_app("A", r"c:\a.exe", None, true), dock_app("B", r"c:\b.exe", None, true));
		assert!(F.pin_on(&a, Some("left".into()), |_| true));
		assert!(F.pin_left_app(&a) && F.pin_left_app(&b));
		assert_eq!(F.left.iter().map(|p| (p.name.as_str(), p.screen.as_deref())).collect::<Vec<_>>(), [("A", Some("left")), ("B", None)]);
		assert!(F.has_screen(&a) && !F.has_screen(&b));
		assert!(F.pin_middle_app(&a) && F.pin_middle_app(&b));
		assert_eq!(F.pins.iter().map(|p| (p.name.as_str(), p.screen.as_deref())).collect::<Vec<_>>(), [("A", Some("left")), ("B", None)]);

	}

	#[test]
	fn a_pin_survives_the_round_trip_through_json() {

		let P = pinned("Paint", Some("Microsoft.Paint_8wekyb3d8bbwe!App"), None);
		let mut P2 = pinned("Chrome", None, Some(r"C:\a\chrome.exe"));
		P2.launch = Launch::Exe { path: PathBuf::from(r"C:\a\chrome.exe"), args: "--x".into() };
		P2.icon = IconSource::Resource { file: PathBuf::from(r"C:\a\chrome.exe"), index: 3 };
		let mut F = PinFile::default();
		F.seed(&[P.clone(), P2.clone()]);
		let Back = PinFile::parse(&F.to_json()).unwrap();
		assert_eq!(Back, F);
		assert_eq!(Back.pins[0].to_pinned(), P);
		assert_eq!(Back.pins[1].to_pinned(), P2);

	}

	#[test]
	fn seeded_shortcuts_are_copies_so_that_unpinning_in_windows_does_not_take_the_docks_pin_away() {

		let mut ExePin = pinned("Moved", None, Some("m.exe"));
		ExePin.launch = Launch::Exe { path: PathBuf::from("m.exe"), args: "--a".into() };
		let mut Pkg = pinned("Store", Some("a_b!c"), None);
		Pkg.launch = Launch::Packaged("a_b!c".into());
		let Taskbar = vec![pinned("A", None, Some("a.exe")), ExePin.clone(), Pkg.clone(), pinned("NoCopy", None, Some("n.exe"))];
		let mut Asked: Vec<PathBuf> = Vec::new();
		let Local = localize_links(Taskbar, |F| {
			Asked.push(F.to_path_buf());
			(!F.to_string_lossy().contains("NoCopy")).then(|| PathBuf::from(r"D:\cfg\dock-pins").join(F.file_name().unwrap()))
		});
		assert_eq!(Asked.len(), 2, "only shortcuts are copied");
		assert_eq!(Local[0].launch, Launch::Link(PathBuf::from(r"D:\cfg\dock-pins\A.lnk")));
		assert_eq!(Local[1], ExePin, "a program pin is left alone");
		assert_eq!(Local[2], Pkg, "a package pin is left alone");
		assert_eq!(Local[3].launch, Launch::Link(PathBuf::from(r"C:\pins\NoCopy.lnk")), "a failed copy keeps the original");
		let mut F = PinFile::default();
		F.seed(&Local);
		let Shown = F.alive(|P| P.starts_with(r"D:\cfg\dock-pins"));
		assert_eq!(Shown.iter().map(|P| P.name.as_str()).collect::<Vec<_>>(), vec!["A", "Store"], "the copy exists; the original and the program pin do not; a package pin always does");

	}

	#[test]
	fn a_packaged_pin_and_a_shell_place_icon_keep_their_kind() {

		let mut P = pinned("Paint", Some("a_b!c"), None);
		P.launch = Launch::Packaged("A_b!c".into());
		P.icon = IconSource::Packaged("A_b!c".into());
		assert_eq!(OwnPin::from_pinned(&P).to_pinned(), P);
		P.icon = IconSource::Shell("shell:RecycleBinFolder".into());
		assert_eq!(OwnPin::from_pinned(&P).to_pinned(), P);

	}

	#[test]
	fn an_entry_that_cannot_be_read_costs_only_itself_and_a_wrong_file_is_no_file() {

		let Text = r#"{"version":1,"seeded":true,"pins":[{"name":"Ok","launch":{"kind":"link","path":"a.lnk"},"icon":{"kind":"file","path":"a.exe"}},{"name":"Bad","launch":{"kind":"nonsense"},"icon":{"kind":"file","path":"x"}},{"name":"  ","launch":{"kind":"link","path":"b.lnk"},"icon":{"kind":"file","path":"b"}}]}"#;
		let F = PinFile::parse(Text).unwrap();
		assert!(F.seeded);
		assert_eq!(F.pins.len(), 1);
		assert_eq!(F.pins[0].name, "Ok");
		assert!(PinFile::parse("{ not json").is_none());
		assert!(PinFile::parse("[1, 2]").is_none());

	}

	#[test]
	fn seeding_happens_once_and_an_empty_list_after_it_is_the_users_choice() {

		let mut F = PinFile::default();
		F.seed(&[pinned("A", None, Some("a.exe")), pinned("B", None, Some("b.exe"))]);
		assert!(F.seeded);
		assert_eq!(F.pins.len(), 2);
		F.pins.clear();
		F.seed(&[pinned("C", None, Some("c.exe"))]);
		assert!(F.pins.is_empty(), "the user took them all off; the taskbar does not refill the list");

	}

	#[test]
	fn the_seed_keeps_every_pin_the_taskbar_returned() {

		let Many: Vec<PinnedApp> = (0..42).map(|I| pinned(&format!("A{I}"), None, Some(&format!("a{I}.exe")))).collect();
		let mut F = PinFile::default();
		F.seed(&Many);
		assert_eq!(F.pins.len(), Many.len());
		assert_eq!(F.pins[41].name, "A41");

	}

	#[test]
	fn a_running_app_is_found_by_the_surest_identity_first() {

		let mut F = PinFile::default();
		F.seed(&[
			pinned("Chrome", None, Some(r"C:\a\chrome.exe")),
			pinned("Code", Some("Microsoft.VisualStudioCode"), Some(r"C:\b\code.exe")),
			pinned("Notepad", None, Some(r"C:\n\notepad.exe")),
		]);
		assert_eq!(F.find(&dock_app("x", "microsoft.visualstudiocode", None, true)), Some(1));
		assert_eq!(F.find(&dock_app("x", r"c:\a\chrome.exe", None, true)), Some(0));
		let a = dock_app("x", "some.other.id", Some(Launch::Exe { path: PathBuf::from(r"C:\N\Notepad.exe"), args: String::new() }), true);
		assert_eq!(F.find(&a), Some(2));
		assert_eq!(F.find(&dock_app("chrome", "unknown", None, true)), Some(0));
		assert_eq!(F.find(&dock_app("chrome", "unknown", None, false)), None, "another program with the same name is not the pinned one");
		assert_eq!(F.find(&dock_app("Unknown", "unknown", None, false)), None);
		assert_eq!(F.find(&dock_app("", "", None, false)), None, "an empty name matches nothing");

	}

	#[test]
	fn a_pin_whose_shortcut_is_gone_is_replaced_when_the_app_is_pinned_again() {

		let mut F = PinFile { seeded: true, ..PinFile::default() };
		let OldLink = PathBuf::from(r"C:\cfg\pins\Firefox (3).lnk");
		F.pins.push(OwnPin {
			name: "Firefox".into(),
			aumid: None,
			exe: Some(r"c:\program files\mozilla firefox\firefox.exe".into()),
			launch: LaunchRec::Link { path: OldLink.clone() },
			icon: IconRec::File { path: OldLink.clone() },
			screen: None,
		});
		let Firefox = PathBuf::from(r"C:\Program Files\Mozilla Firefox\firefox.exe");
		let App = dock_app("Firefox", r"c:\program files\mozilla firefox\firefox.exe", Some(Launch::Exe { path: Firefox.clone(), args: String::new() }), false);
		let Gone = |P: &Path| P != OldLink.as_path();
		assert!(F.alive_indices(Gone).is_empty(), "the dock no longer shows it");
		assert!(F.pin_with(&App, Gone), "pinned again: the dead pin is replaced");
		assert_eq!(F.pins.len(), 1, "replaced, not added beside it");
		assert_eq!(F.alive_indices(Gone), vec![0]);
		assert!(!F.pin_with(&App, Gone), "now alive: a second pin does nothing");

	}

	#[test]
	fn pinning_a_running_app_makes_a_pin_that_starts_it_and_a_second_pin_does_nothing() {

		let mut F = PinFile { seeded: true, ..PinFile::default() };
		let App = dock_app("Notepad", r"c:\n\notepad.exe", Some(Launch::Exe { path: PathBuf::from(r"C:\N\notepad.exe"), args: String::new() }), false);
		assert!(F.pin(&App));
		assert!(!F.pin(&App), "already on the list");
		let P = F.pins[0].to_pinned();
		assert_eq!(P.name, "Notepad");
		assert_eq!(P.exe.as_deref(), Some(r"c:\n\notepad.exe"));
		assert_eq!(P.launch, Launch::Exe { path: PathBuf::from(r"C:\N\notepad.exe"), args: String::new() });
		assert_eq!(P.icon, IconSource::File(PathBuf::from(r"C:\N\notepad.exe")));
		assert!(F.is_pinned(&App));

	}

	#[test]
	fn a_classic_app_pinned_from_its_window_keeps_its_id_when_it_is_closed() {

		let mut F = PinFile { seeded: true, ..PinFile::default() };
		let Running = dock_app("Devenv", "VisualStudio.e4cb6bf8", Some(Launch::Exe { path: PathBuf::from(r"C:\Program Files\Microsoft Visual Studio\18\Community\Common7\IDE\devenv.exe"), args: String::new() }), false);
		assert!(F.pin(&Running));
		assert_eq!(F.pins[0].aumid.as_deref(), Some("visualstudio.e4cb6bf8"));
		assert_eq!(F.pins[0].exe, Some(r"C:\Program Files\Microsoft Visual Studio\18\Community\Common7\IDE\devenv.exe".to_lowercase()), "a window that names itself otherwise is still matched by its program");
		assert!(F.is_pinned(&Running));
		let Items = super::super::model::merge(&[F.pins[0].to_pinned()], vec![], 0);
		let super::super::model::DockItem::App(Closed) = &Items[0] else { panic!("the pin is not shown") };
		assert!(!Closed.running());
		assert_eq!(crate::jumplists::AppKey::from_dock_app(Closed).aumid.as_deref(), Some("visualstudio.e4cb6bf8"));

	}

	#[test]
	fn a_pin_that_starts_the_program_takes_no_id_from_a_path_a_process_or_a_site() {

		let Exe = r"C:\B\browser.exe";
		for Key in [r"c:\b\browser.exe", r"c:\b\helper.exe", "pid:5", "", "chrome._crx_abc", "firefox:taskbartab", "0b0e4c1a-1111-2222-3333-444455556666"] {
			let App = dock_app("Browser", Key, Some(Launch::Exe { path: PathBuf::from(Exe), args: String::new() }), false);
			assert_eq!(pin_from_app(&App).unwrap().aumid, None, "{Key}");
		}
		let Bare = dock_app("Notepad", "n.exe", Some(Launch::Exe { path: PathBuf::from("n.exe"), args: String::new() }), false);
		assert_eq!(pin_from_app(&Bare).unwrap().aumid, None);

	}

	#[test]
	fn a_packaged_app_is_pinned_by_its_package_id() {

		let mut F = PinFile { seeded: true, ..PinFile::default() };
		let Id = "Microsoft.Paint_8wekyb3d8bbwe!App";
		let mut App = dock_app("Paint", &Id.to_lowercase(), Some(Launch::Packaged(Id.into())), false);
		App.icon = IconSource::Packaged(Id.into());
		assert!(F.pin(&App));
		let P = &F.pins[0];
		assert_eq!(P.aumid.as_deref(), Some("microsoft.paint_8wekyb3d8bbwe!app"));
		assert_eq!(P.launch, LaunchRec::Packaged { id: Id.into() });
		assert!(F.unpin(&App));
		assert!(F.pins.is_empty());

	}

	#[test]
	fn an_app_that_cannot_be_started_is_not_pinned() {

		let mut F = PinFile { seeded: true, ..PinFile::default() };
		assert!(!F.pin(&dock_app("Mystery", "pid:5", None, false)));
		assert!(F.pins.is_empty());
		assert!(pin_from_app(&dock_app("Mystery", "pid:5", None, false)).is_none());

	}

	#[test]
	fn unpinning_takes_the_one_pin_and_says_when_there_was_none() {

		let mut F = PinFile::default();
		F.seed(&[pinned("A", None, Some("a.exe")), pinned("B", None, Some("b.exe"))]);
		assert!(F.unpin(&dock_app("B", "b.exe", None, true)));
		assert_eq!(F.pins.len(), 1);
		assert!(!F.unpin(&dock_app("B", "b.exe", None, true)));

	}

	#[test]
	fn pins_whose_program_is_gone_stay_in_the_file_and_out_of_the_island() {

		let mut F = PinFile::default();
		F.seed(&[pinned("Here", None, Some("here.exe")), pinned("Gone", None, Some("gone.exe"))]);
		F.pins.push(OwnPin { name: "Store".into(), aumid: Some("a_b!c".into()), exe: None, launch: LaunchRec::Packaged { id: "a_b!c".into() }, icon: IconRec::Packaged { id: "a_b!c".into() }, screen: None });
		let Shown = F.alive(|P| P.to_string_lossy().contains("Here"));
		assert_eq!(Shown.iter().map(|P| P.name.as_str()).collect::<Vec<_>>(), vec!["Here", "Store"]);
		assert_eq!(F.pins.len(), 3);

	}

	#[test]
	fn the_island_follows_the_taskbar_until_the_file_is_seeded() {

		let Dir = tmp("effective");
		let path = Dir.join(FILE);
		assert_eq!(effective(&path, |_| true), Effective::Taskbar, "no file");
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(&path, "{ broken").unwrap();
		assert_eq!(effective(&path, |_| true), Effective::Unreadable, "an unreadable file is not the list, nor the taskbar's");
		let mut F = PinFile::default();
		F.pins.push(OwnPin::from_pinned(&pinned("A", None, Some("a.exe"))));
		save(&path, &F).unwrap();
		assert_eq!(effective(&path, |_| true), Effective::Taskbar, "a file that was never seeded is not in force");
		F.seeded = true;
		save(&path, &F).unwrap();
		assert_eq!(own(effective(&path, |_| true)).len(), 1);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn the_first_change_seeds_from_the_taskbar_and_applies_the_edit() {

		let Dir = tmp("first");
		let path = Dir.join(FILE);
		let Taskbar = vec![pinned("A", None, Some("a.exe")), pinned("B", None, Some("b.exe"))];
		let App = dock_app("Notepad", "n.exe", Some(Launch::Exe { path: PathBuf::from("n.exe"), args: String::new() }), false);
		let Out = change(&path, || Some(Taskbar.clone()), |P| P, |F| F.pin(&App));
		assert_eq!(Out, Ok(Changed::Written));
		let F = match load_checked(&path) {
			Loaded::Found(F) => F,
			Other => panic!("{Other:?}"),
		};
		assert!(F.seeded);
		assert_eq!(F.pins.iter().map(|P| P.name.as_str()).collect::<Vec<_>>(), vec!["A", "B", "Notepad"]);
		let Out = change(&path, || panic!("seeded already"), |P| P, |F| F.unpin(&dock_app("A", "a.exe", None, true)));
		assert_eq!(Out, Ok(Changed::Written));
		assert_eq!(own(effective(&path, |_| true)).len(), 2);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_change_whose_taskbar_read_failed_writes_nothing() {

		let Dir = tmp("failed");
		let path = Dir.join(FILE);
		let Out = change(&path, || None, |P| P, |F| F.pin(&dock_app("X", "x.exe", Some(Launch::Exe { path: PathBuf::from("x.exe"), args: String::new() }), false)));
		assert_eq!(Out, Err(ChangeError::TaskbarUnavailable));
		assert!(!path.exists() && !Dir.exists(), "not even the folder");

	}

	#[test]
	fn an_unreadable_file_is_set_aside_not_written_over() {

		let Dir = tmp("broken");
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join(FILE);
		std::fs::write(&path, "{ the user's own words, damaged").unwrap();
		let Out = change(&path, || Some(vec![pinned("A", None, Some("a.exe"))]), |P| P, |F| F.unpin(&dock_app("A", "a.exe", None, true)));
		assert_eq!(Out, Ok(Changed::Written));
		let Kept = std::fs::read_to_string(Dir.join(format!("{FILE}.broken"))).unwrap();
		assert!(Kept.contains("damaged"), "the old file is still there, under another name");
		assert!(own(effective(&path, |_| true)).is_empty());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn unpinning_what_is_not_pinned_changes_nothing_on_disk() {

		let Dir = tmp("same");
		let path = Dir.join(FILE);
		change(&path, || Some(vec![pinned("A", None, Some("a.exe"))]), |P| P, |_| true).unwrap();
		let Before = std::fs::read_to_string(&path).unwrap();
		let Out = change(&path, || None, |P| P, |F| F.unpin(&dock_app("Nope", "nope.exe", None, false)));
		assert_eq!(Out, Ok(Changed::Same));
		assert_eq!(std::fs::read_to_string(&path).unwrap(), Before);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_change_that_changes_nothing_copies_no_shortcut() {

		let Dir = tmp("nocopy");
		let path = Dir.join(FILE);
		let Copies = std::cell::Cell::new(0usize);
		let Out = change(
			&path,
			|| Some(vec![pinned("A", None, Some("a.exe")), pinned("B", None, Some("b.exe"))]),
			|P| {
				Copies.set(Copies.get() + P.len());
				P
			},
			|F| F.unpin(&dock_app("Nope", "nope.exe", None, false)),
		);
		assert_eq!(Out, Ok(Changed::Same));
		assert_eq!(Copies.get(), 0, "no shortcut was copied");
		assert!(!path.exists() && !Dir.exists());

	}

	#[test]
	fn the_seeded_shortcuts_are_copied_once_the_change_is_made_and_a_removed_pin_is_not() {

		let Dir = tmp("copyafter");
		let path = Dir.join(FILE);
		let Asked: std::cell::RefCell<Vec<String>> = Default::default();
		let Out = change(
			&path,
			|| Some(vec![pinned("A", None, Some("a.exe")), pinned("B", None, Some("b.exe"))]),
			|P| {
				Asked.borrow_mut().extend(P.iter().map(|X| X.name.clone()));
				localize_links(P, |F| Some(PathBuf::from(r"D:\cfg\dock-pins").join(F.file_name().unwrap())))
			},
			|F| F.unpin(&dock_app("A", "a.exe", None, true)),
		);
		assert_eq!(Out, Ok(Changed::Written));
		assert_eq!(*Asked.borrow(), vec!["B".to_string()], "only the pin that stays is copied");
		let Shown = own(effective(&path, |_| true));
		assert_eq!(Shown.len(), 1);
		assert_eq!(Shown[0].launch, Launch::Link(PathBuf::from(r"D:\cfg\dock-pins\B.lnk")));
		let Again = change(&path, || panic!("seeded already"), |_| panic!("not seeded by this change"), |F| F.pin(&dock_app("C", "c.exe", Some(Launch::Exe { path: PathBuf::from("c.exe"), args: String::new() }), false)));
		assert_eq!(Again, Ok(Changed::Written));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn an_empty_taskbar_read_is_believed_only_when_the_folder_was_listed_and_no_shortcut_was_unreadable() {

		assert!(empty_read_is_believable(true, 0), "a folder with no pins in it, or none at all");
		assert!(!empty_read_is_believable(false, 0), "the folder could not be listed: not 'no pins'");
		assert!(!empty_read_is_believable(true, 2), "shortcuts were there and could not be read");

	}

	#[test]
	fn a_shortcut_that_cannot_be_read_twice_in_a_row_is_taken_for_broken() {

		let a = vec!["Broken.lnk".to_string()];
		assert!(unreadable_lasts(&a, &a.clone()), "the same shortcut failed again: broken, left out");
		assert!(!unreadable_lasts(&a, &[]), "it could be read the second time: it was held for a moment");
		assert!(!unreadable_lasts(&a, &["Other.lnk".to_string()]), "another one failed: still a passing failure");
		assert!(!unreadable_lasts(&[], &[]), "nothing was unreadable: nothing to decide here");

	}

	#[test]
	fn writes_leave_no_temporary_file_behind() {

		let Dir = tmp("tmp");
		let path = Dir.join(FILE);
		save(&path, &PinFile::default()).unwrap();
		let Names: Vec<String> = std::fs::read_dir(&Dir).unwrap().flatten().map(|E| E.file_name().to_string_lossy().into_owned()).collect();
		assert_eq!(Names, vec![FILE.to_string()]);
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

#[cfg(test)]
mod relocate_tests {
	use super::relocated;
	use std::path::{Path, PathBuf};

	#[test]
	fn a_program_that_moved_to_a_newer_version_folder_is_found_there() {

		let Base = Path::new(r"C:\Users\u\AppData\Local\Discord");
		let Dirs = vec![Base.join("app-1.0.9120"), Base.join("app-1.0.9130"), Base.join("app-1.0.10"), Base.join("packages")];
		let Have = |F: &Path| F.ends_with("Discord.exe") && !F.starts_with(Base.join("app-1.0.9120"));
		let Found = relocated(&Base.join(r"app-1.0.9120\Discord.exe"), |_| Dirs.clone(), Have);
		assert_eq!(Found, Some(Base.join(r"app-1.0.9130\Discord.exe")), "the newest, numbers compared as numbers");
		let Plain = Path::new(r"C:\Program Files\App\bin\app.exe");
		assert_eq!(relocated(Plain, |_| vec![PathBuf::from(r"C:\Program Files\App\bin2")], |_| true), None);
		let Other = vec![Base.join("packages"), Base.join("tools-2.0")];
		assert_eq!(relocated(&Base.join(r"app-1.0.9120\Discord.exe"), |_| Other.clone(), |_| true), None);

	}

	#[test]
	fn heal_points_a_pin_at_the_new_version_and_writes_the_file() {

		use super::{IconRec, LaunchRec, OwnPin, PinFile, heal, load_checked, save, Loaded};
		let Root = std::env::temp_dir().join(format!("fw-heal-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let NewDir = Root.join("App").join("app-2.0.1");
		std::fs::create_dir_all(&NewDir).unwrap();
		std::fs::create_dir_all(Root.join("App").join("app-2.0.0")).unwrap();
		std::fs::write(NewDir.join("App.exe"), b"").unwrap();
		let Old = Root.join("App").join("app-1.9.0").join("App.exe");
		let Pin = OwnPin {
			name: "App".into(),
			aumid: None,
			exe: Some(Old.to_string_lossy().to_lowercase()),
			launch: LaunchRec::Exe { path: Old.clone(), args: String::new() },
			icon: IconRec::File { path: Old.clone() },
			screen: None,
		};
		let FilePath = Root.join("dock-pins.json");
		save(&FilePath, &PinFile { version: 1, seeded: true, pins: vec![Pin], left: Vec::new() }).unwrap();
		assert_eq!(heal(&FilePath), 1);
		let Loaded::Found(F) = load_checked(&FilePath) else { panic!("the file is gone") };
		let Want = NewDir.join("App.exe");
		assert_eq!(F.pins[0].launch, LaunchRec::Exe { path: Want.clone(), args: String::new() });
		assert_eq!(F.pins[0].exe, Some(Want.to_string_lossy().to_lowercase()));
		assert_eq!(F.pins[0].icon, IconRec::File { path: Want });
		assert_eq!(heal(&FilePath), 0, "nothing more to move");
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn heal_moves_an_addons_pin_while_the_older_version_is_still_there() {

		use super::{IconRec, LaunchRec, Loaded, OwnPin, PinFile, heal, load_checked, save};
		let Root = std::env::temp_dir().join(format!("fw-heal-addon-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let Addon = Root.join("addons").join("term");
		let Program = |Version: &str| Addon.join(Version).join("term.exe");
		for Version in ["0.1.9", "0.2.0"] {
			std::fs::create_dir_all(Addon.join(Version)).unwrap();
			std::fs::write(Program(Version), b"").unwrap();
		}
		let Pin = |Version: &str| OwnPin {
			name: "Term".into(),
			aumid: None,
			exe: Some(Program(Version).to_string_lossy().to_lowercase()),
			launch: LaunchRec::Exe { path: Program(Version), args: String::new() },
			icon: IconRec::File { path: Program(Version) },
			screen: None,
		};
		let FilePath = Root.join("dock-pins.json");
		let Pins = |Pins: Vec<OwnPin>| save(&FilePath, &PinFile { version: 1, seeded: true, pins: Pins, left: Vec::new() }).unwrap();
		let Now = || {
			let Loaded::Found(F) = load_checked(&FilePath) else { panic!("the file is gone") };
			F.pins
		};
		std::fs::write(Addon.join("installed.json"), br#"{"version":"0.1.9","exe":"term.exe"}"#).unwrap();
		Pins(vec![Pin("0.1.9")]);
		assert_eq!(heal(&FilePath), 0);
		std::fs::write(Addon.join("installed.json"), br#"{"version":"0.2.0","exe":"term.exe"}"#).unwrap();
		assert_eq!(heal(&FilePath), 1);
		assert_eq!(Now(), vec![Pin("0.2.0")]);
		assert_eq!(heal(&FilePath), 0, "nothing more to move");
		Pins(vec![Pin("0.1.9"), Pin("0.2.0")]);
		assert_eq!(heal(&FilePath), 0);
		assert_eq!(Now(), vec![Pin("0.1.9"), Pin("0.2.0")]);
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn heal_gives_a_saved_firefox_pin_its_own_icon_back() {

		use super::{IconRec, LaunchRec, Loaded, OwnPin, PinFile, heal, load_checked, save};
		let Root = std::env::temp_dir().join(format!("fw-heal-firefox-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&Root).unwrap();
		let Firefox = PathBuf::from(r"C:\Program Files\Mozilla Firefox\firefox.exe");
		let Site = PathBuf::from(r"C:\Users\u\AppData\Roaming\Mozilla\Firefox\Profiles\abc\taskbartabs\icons\site.ico");
		let Pin = |Name: &str, Program: PathBuf, Icon: PathBuf| OwnPin {
			name: Name.into(),
			aumid: None,
			exe: Some(Program.to_string_lossy().to_lowercase()),
			launch: LaunchRec::Exe { path: Program, args: String::new() },
			icon: IconRec::File { path: Icon },
			screen: None,
		};
		let Custom = PathBuf::from(r"C:\icons\mine.ico");
		let Other = PathBuf::from(r"C:\Apps\Other\other.exe");
		let Pins = vec![Pin("Firefox", Firefox.clone(), Site.clone()), Pin("Firefox custom", Firefox.clone(), Custom.clone()), Pin("Other", Other, Site)];
		let FilePath = Root.join("dock-pins.json");
		save(&FilePath, &PinFile { version: 1, seeded: true, pins: Pins, left: Vec::new() }).unwrap();
		assert_eq!(heal(&FilePath), 1);
		let Loaded::Found(F) = load_checked(&FilePath) else { panic!("the file is gone") };
		assert_eq!(F.pins[0].icon, IconRec::File { path: Firefox });
		assert_eq!(F.pins[1].icon, IconRec::File { path: Custom }, "a chosen picture stays");
		assert!(matches!(&F.pins[2].icon, IconRec::File { path } if path.to_string_lossy().ends_with("site.ico")), "another program is left alone");
		assert_eq!(heal(&FilePath), 0, "nothing more to repair");
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn heal_stands_the_program_in_for_a_missing_icon_file() {

		use super::{IconRec, LaunchRec, Loaded, OwnPin, PinFile, heal, load_checked, save};
		let Root = std::env::temp_dir().join(format!("fw-heal-icon-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&Root).unwrap();
		let Program = Root.join("frame-rust.exe");
		std::fs::write(&Program, b"x").unwrap();
		let KeptIcon = Root.join("mine.ico");
		std::fs::write(&KeptIcon, b"x").unwrap();
		let Pin = |Name: &str, Icon: PathBuf| OwnPin {
			name: Name.into(),
			aumid: None,
			exe: Some(Program.to_string_lossy().to_lowercase()),
			launch: LaunchRec::Exe { path: Program.clone(), args: String::new() },
			icon: IconRec::File { path: Icon },
			screen: None,
		};
		let Gone = Root.join("Microsoft").join("Installer").join("{old-product}").join("AppIcon.ico");
		let Pins = vec![Pin("Gone", Gone), Pin("Kept", KeptIcon.clone()), Pin("Chosen", Root.join("mine-gone.ico"))];
		let FilePath = Root.join("dock-pins.json");
		save(&FilePath, &PinFile { version: 1, seeded: true, pins: Pins, left: Vec::new() }).unwrap();
		assert_eq!(heal(&FilePath), 1);
		let Loaded::Found(F) = load_checked(&FilePath) else { panic!("the file is gone") };
		assert_eq!(F.pins[0].icon, IconRec::File { path: Program });
		assert_eq!(F.pins[1].icon, IconRec::File { path: KeptIcon }, "an icon file that is still there stays");
		assert!(matches!(&F.pins[2].icon, IconRec::File { path } if path.ends_with("mine-gone.ico")), "a chosen picture that is away for now stays");
		assert_eq!(heal(&FilePath), 0, "nothing more to repair");
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_custom_virtual_pin_is_deduplicated_and_kept_alive() {

		use super::{IconRec, LaunchRec, OwnPin, PinFile};
		use std::path::{Path, PathBuf};

		let mut F = PinFile { version: 1, seeded: true, pins: Vec::new(), left: Vec::new() };
		let ThisPc = OwnPin {
			name: "This PC".into(),
			aumid: Some("foldwick:virtual:::{20d04fe0-3aea-1069-a2d8-08002b30309d}".into()),
			exe: None,
			launch: LaunchRec::Exe { path: PathBuf::from(r"C:\app\foldwick.exe"), args: "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into() },
			icon: IconRec::Shell { name: "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".into() },
			screen: None,
		};
		assert!(F.pin_custom(ThisPc.clone()));
		assert!(!F.pin_custom(ThisPc));
		let Alive = F.alive(|P| P == Path::new(r"C:\app\foldwick.exe"));
		assert_eq!(Alive.len(), 1);
		assert_eq!(Alive[0].name, "This PC");

	}
}

use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::model::PinnedApp;
use crate::apps::App;

pub const FILE: &str = "start-pins.json";

pub const SEED_MAX: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
	pub id: String,
	pub name: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub folder: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinFile {
	pub version: u32,
	pub seeded: bool,
	pub pins: Vec<Pin>,
}

impl Default for PinFile {
	fn default() -> Self {
		PinFile { version: 1, seeded: false, pins: Vec::new() }
	}
}

pub fn same_id(a: &str, b: &str) -> bool {
	a.eq_ignore_ascii_case(b)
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
			.map(|a| a.iter().filter_map(|E| serde_json::from_value::<Pin>(E.clone()).ok()).filter(|P| !P.id.trim().is_empty()).collect())
			.unwrap_or_default();
		Some(PinFile {
			version: Obj.get("version").and_then(|X| X.as_u64()).unwrap_or(1) as u32,
			seeded: Obj.get("seeded").and_then(|X| X.as_bool()).unwrap_or(false),
			pins: dedupe(Pins),
		})

	}

	pub fn is_pinned(&self, Id: &str) -> bool {
		self.pins.iter().any(|P| same_id(&P.id, Id))
	}

	pub fn pin(&mut self, app: &App) -> bool {

		if self.is_pinned(&app.id) {
			return false;
		}
		self.pins.push(Pin { id: app.id.clone(), name: app.name.clone(), folder: None });
		true

	}

	pub fn unpin(&mut self, Id: &str) -> bool {

		let Before = self.pins.len();
		self.pins.retain(|P| !same_id(&P.id, Id));
		self.pins.len() != Before

	}

	pub fn resolve<'a>(&'a self, Apps: &[App]) -> Vec<(usize, &'a Pin)> {
		self.pins.iter().filter_map(|P| Apps.iter().position(|a| same_id(&a.id, &P.id)).map(|I| (I, P))).collect()
	}
}

fn dedupe(Pins: Vec<Pin>) -> Vec<Pin> {

	let mut Out: Vec<Pin> = Vec::with_capacity(Pins.len());
	for P in Pins {
		if !Out.iter().any(|O| same_id(&O.id, &P.id)) {
			Out.push(P);
		}
	}
	Out

}

pub fn seed(Taskbar: &[PinnedApp], Apps: &[App]) -> Vec<Pin> {

	let mut Out: Vec<Pin> = Vec::new();
	for T in Taskbar {
		let Found = find_app(T, Apps);
		if let Some(a) = Found
			&& !Out.iter().any(|O| same_id(&O.id, &a.id))
		{
			Out.push(Pin { id: a.id.clone(), name: a.name.clone(), folder: None });
		}
		if Out.len() >= SEED_MAX {
			break;
		}
	}
	Out

}

fn find_app<'a>(T: &PinnedApp, Apps: &'a [App]) -> Option<&'a App> {

	if let Some(Aumid) = T.aumid.as_deref().filter(|a| !a.is_empty())
		&& let Some(a) = Apps.iter().find(|a| same_id(&a.id, Aumid))
	{
		return Some(a);
	}
	if let Some(Exe) = T.exe.as_deref() {
		let Tail = last_two_parts(Exe);
		if !Tail.is_empty()
			&& let Some(a) = Apps.iter().find(|a| a.id.to_lowercase().replace('/', "\\").ends_with(&Tail))
		{
			return Some(a);
		}
	}
	let Name = fold(&T.name);
	if Name.is_empty() {
		return None;
	}
	Apps.iter().find(|a| fold(&a.name) == Name)

}

fn last_two_parts(path: &str) -> String {

	let P = path.to_lowercase().replace('/', "\\");
	let Parts: Vec<&str> = P.split('\\').filter(|S| !S.is_empty()).collect();
	if Parts.len() < 2 {
		return String::new();
	}
	format!("\\{}\\{}", Parts[Parts.len() - 2], Parts[Parts.len() - 1])

}

fn fold(S: &str) -> String {
	S.trim().chars().flat_map(char::to_lowercase).filter(|c| *c != '\u{307}').collect()
}

pub fn load(path: &Path) -> Option<PinFile> {
	match load_checked(path) {
		Loaded::Found(F) => Some(F),
		_ => None,
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loaded {
	Absent,
	Unreadable,
	Found(PinFile),
}

pub fn load_checked(path: &Path) -> Loaded {
	match std::fs::read_to_string(path) {
		Ok(Text) => PinFile::parse(&Text).map_or(Loaded::Unreadable, Loaded::Found),
		Err(E) if E.kind() == std::io::ErrorKind::NotFound => Loaded::Absent,
		Err(_) => Loaded::Unreadable,
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plan {
	Use(PinFile),
	Seed { base: PinFile, set_aside: bool },
	Wait,
}

pub fn plan(Loaded: Loaded, AppsKnown: bool) -> Plan {
	match Loaded {
		Loaded::Found(F) if F.seeded => Plan::Use(F),
		_ if !AppsKnown => Plan::Wait,
		Loaded::Found(Base) => Plan::Seed { base: Base, set_aside: false },
		Loaded::Absent => Plan::Seed { base: PinFile::default(), set_aside: false },
		Loaded::Unreadable => Plan::Seed { base: PinFile::default(), set_aside: true },
	}
}

pub fn seeded_file(mut Base: PinFile, Taskbar: Option<&[PinnedApp]>, Apps: &[App]) -> Option<PinFile> {

	let Taskbar = Taskbar?;
	if Base.pins.is_empty() {
		Base.pins = seed(Taskbar, Apps);
	}
	Base.seeded = true;
	Some(Base)

}

pub fn set_aside(path: &Path) -> std::io::Result<std::path::PathBuf> {

	for N in 1..100 {
		let Name = if N == 1 { "broken".to_string() } else { format!("broken{N}") };
		let To = path.with_extension(format!("json.{Name}"));
		if !To.exists() {
			std::fs::rename(path, &To)?;
			return Ok(To);
		}
	}
	Err(std::io::Error::other("too many set-aside pin files"))

}

pub struct OrderedWriter {
	next: std::sync::atomic::AtomicU64,
	done: std::sync::Mutex<u64>,
}

impl OrderedWriter {
	pub const fn new() -> Self {
		OrderedWriter { next: std::sync::atomic::AtomicU64::new(0), done: std::sync::Mutex::new(0) }
	}

	pub fn ticket(&self) -> u64 {
		self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
	}

	pub fn write(&self, Ticket: u64, path: &Path, File: &PinFile) -> std::io::Result<bool> {

		let mut Done = self.done.lock().unwrap_or_else(|P| P.into_inner());
		if Ticket < *Done {
			return Ok(false);
		}
		save(path, File)?;
		*Done = Ticket;
		Ok(true)

	}
}

impl Default for OrderedWriter {
	fn default() -> Self {
		Self::new()
	}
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

pub fn app_for_dock(Dock: &super::model::DockApp, Apps: &[App]) -> Option<usize> {

	let (_, Exe) = super::model::jump_identity(Dock);
	let Name = if Dock.pinned || Dock.launch.is_some() || Exe.is_some() { Dock.name.as_str() } else { "" };
	dock_app_in(&Dock.key, Name, Dock.launch.as_ref(), Apps, known_folder_id, cached_program).or_else(|| {
		dock_app_in(&Exe?.to_string_lossy(), Name, None, Apps, known_folder_id, cached_program)
	})

}

pub fn app_for_path(path: &Path, ByName: bool, Apps: &[App]) -> Option<usize> {

	let P = path.to_string_lossy().into_owned();
	let launch = super::model::Launch::Exe { path: path.to_path_buf(), args: String::new() };
	let Name = if ByName {
		path.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_default()
	} else {
		String::new()
	};
	dock_app_in(&P, &Name, Some(&launch), Apps, known_folder_id, cached_program)

}

fn dock_app_in(Key: &str, Name: &str, launch: Option<&super::model::Launch>, Apps: &[App], Expand: impl Fn(&str) -> Option<String>, Program: impl Fn(&App) -> Option<String>) -> Option<usize> {

	use super::model::Launch;
	let mut Names: Vec<String> = vec![Key.to_string()];
	let mut Exes: Vec<String> = Vec::new();
	match launch {
		Some(Launch::Packaged(Aumid)) => Names.push(Aumid.clone()),
		Some(Launch::Exe { path, .. }) => {
			let P = path.to_string_lossy().into_owned();
			Names.push(P.clone());
			Exes.push(P);
		}
		Some(Launch::Link(_)) | None => {}
	}
	if Key.contains('\\') || Key.contains('/') {
		Exes.push(Key.to_string());
	}
	Names.retain(|N| !N.is_empty());
	let Named = |Id: &str| Names.iter().any(|N| same_id(Id, N) || (Path::new(Id).is_absolute() && Path::new(N).is_absolute() && same_program(Id, N)));
	if let Some(I) = Apps.iter().position(|a| Named(&a.id)) {
		return Some(I);
	}
	if let Some(I) = Apps.iter().position(|a| Expand(&a.id).is_some_and(|P| Named(&P))) {
		return Some(I);
	}
	Exes.retain(|P| Path::new(P).is_absolute());
	if Exes.is_empty() {
		return None;
	}
	let Wanted = fold(Name);
	let mut Found = None;
	for (I, app) in Apps.iter().enumerate() {
		let TailMatches = Exes.iter().any(|Exe| {
			let Tail = last_two_parts(Exe);
			!Tail.is_empty() && app.id.to_lowercase().replace('/', "\\").ends_with(&Tail)
		});
		if !TailMatches && (Wanted.is_empty() || fold(&app.name) != Wanted) {
			continue;
		}
		if (Path::new(&app.id).is_absolute() && !app.id.to_ascii_lowercase().ends_with(".lnk")) || Expand(&app.id).is_some() {
			continue;
		}
		if Program(app).is_some_and(|P| Exes.iter().any(|Exe| same_program(Exe, &P))) {
			if Found.is_some() {
				return None;
			}
			Found = Some(I);
		}
	}
	Found

}

fn program_path(path: &str) -> String {

	let path = path.replace('/', "\\");
	if path.get(..8).is_some_and(|P| P.eq_ignore_ascii_case(r"\\?\UNC\")) {
		return format!(r"\\{}", &path[8..]);
	}
	if let Some(Rest) = path.strip_prefix(r"\\?\")
		&& Path::new(Rest).is_absolute()
	{
		return Rest.to_string();
	}
	path

}

fn same_program(a: &str, b: &str) -> bool {
	crate::apps_direct::same_target(Path::new(&program_path(a)), Path::new(&program_path(b)))
}

enum ProgramState {
	Pending,
	Found(String),
	Missing,
}

type Programs = std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, ProgramState)>>>;

fn cached_program(app: &App) -> Option<String> {

	static PROGRAMS: std::sync::OnceLock<Programs> = std::sync::OnceLock::new();
	program_in(app, PROGRAMS.get_or_init(Default::default), super::startapps::location)

}

fn program_in(app: &App, Programs: &Programs, Read: impl FnOnce(&App) -> Option<std::path::PathBuf> + Send + 'static) -> Option<String> {

	use std::time::{Duration, Instant};
	let app = App { name: app.name.clone(), id: program_path(&app.id) };
	let Key = app.id.to_lowercase();
	let At = Instant::now();
	{
		let mut Memo = Programs.lock().ok()?;
		if let Some((At, State)) = Memo.get(&Key) {
			match State {
				ProgramState::Pending => return None,
				ProgramState::Found(path) if At.elapsed() < Duration::from_secs(300) => return Some(path.clone()),
				ProgramState::Missing if At.elapsed() < Duration::from_secs(2) => return None,
				_ => {}
			}
		}
		if Memo.len() >= 256 && !Memo.contains_key(&Key) {
			let Oldest = Memo.iter().filter(|(_, (_, State))| !matches!(State, ProgramState::Pending))
				.min_by_key(|(_, (At, _))| *At).map(|(Key, _)| Key.clone())?;
			Memo.remove(&Oldest);
		}
		Memo.insert(Key.clone(), (At, ProgramState::Pending));
	}
	let Programs = Programs.clone();
	std::thread::spawn(move || {
		let path = Read(&app).map(|P| P.to_string_lossy().into_owned());
		if let Ok(mut Memo) = Programs.lock()
			&& let Some(Entry) = Memo.get_mut(&Key).filter(|E| E.0 == At && matches!(E.1, ProgramState::Pending))
		{
			*Entry = (Instant::now(), path.map_or(ProgramState::Missing, ProgramState::Found));
		}
	});
	None

}

fn known_folder_id(Id: &str) -> Option<String> {

	use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
	let (Guid, Rest) = Id.strip_prefix('{')?.split_once("}\\")?;
	static PLACES: std::sync::Mutex<Option<std::collections::HashMap<String, Option<String>>>> = std::sync::Mutex::new(None);
	let mut Places = PLACES.lock().ok()?;
	let Base = Places.get_or_insert_with(Default::default).entry(Guid.to_ascii_lowercase()).or_insert_with(|| {
		let Guid = windows::core::GUID::try_from(Guid).ok()?;
		unsafe {
			let P = SHGetKnownFolderPath(&Guid, KF_FLAG_DEFAULT, None).ok()?;
			let S = P.to_string().ok();
			windows::Win32::System::Com::CoTaskMemFree(Some(P.0 as *const _));
			S
		}
	});
	let Base = Base.clone()?;
	Some(format!("{}\\{Rest}", Base.trim_end_matches('\\')))

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dock::model::{IconSource, Launch};
	use std::path::PathBuf;

	fn app(Name: &str, Id: &str) -> App {
		App { name: Name.into(), id: Id.into() }
	}

	fn taskbar(Name: &str, Aumid: Option<&str>, Exe: Option<&str>) -> PinnedApp {
		PinnedApp {
			name: Name.into(),
			aumid: Aumid.map(str::to_lowercase),
			exe: Exe.map(str::to_lowercase),
			launch: Launch::Link(PathBuf::from(format!("{Name}.lnk"))),
			icon: IconSource::File(PathBuf::from("x")),
		}
	}

	fn apps() -> Vec<App> {
		vec![
			app("Hesap Makinesi", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
			app("Google Chrome", r"{6D809377-6AF0-444B-8957-A3773F02200E}\Google\Chrome\Application\chrome.exe"),
			app("Not Defteri", r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe"),
			app("Paint", "Microsoft.Paint_8wekyb3d8bbwe!App"),
			app("Işık Ayarları", "isik"),
		]
	}

	fn tmp(Name: &str) -> PathBuf {

		let d = std::env::temp_dir().join(format!("fw-startpins-{}-{Name}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		d

	}

	#[test]
	fn a_missing_file_is_a_first_run_and_an_unreadable_one_is_not() {

		let Dir = tmp("loaded");
		let path = Dir.join(FILE);
		assert_eq!(load_checked(&path), Loaded::Absent);
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(&path, "{ this is not json").unwrap();
		assert_eq!(load_checked(&path), Loaded::Unreadable);
		assert_eq!(load(&path), None);
		let mut F = PinFile::default();
		F.pin(&app("Paint", "p!App"));
		save(&path, &F).unwrap();
		assert_eq!(load_checked(&path), Loaded::Found(F));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn the_plan_never_seeds_over_a_users_list_and_sets_an_unreadable_file_aside() {

		let mut Mine = PinFile::default();
		Mine.pin(&app("Paint", "p!App"));
		Mine.seeded = true;
		assert_eq!(plan(Loaded::Found(Mine.clone()), false), Plan::Use(Mine.clone()));
		assert_eq!(plan(Loaded::Found(Mine.clone()), true), Plan::Use(Mine));
		for L in [Loaded::Absent, Loaded::Unreadable, Loaded::Found(PinFile::default())] {
			assert_eq!(plan(L, false), Plan::Wait);
		}
		assert_eq!(plan(Loaded::Absent, true), Plan::Seed { base: PinFile::default(), set_aside: false });
		assert_eq!(plan(Loaded::Found(PinFile::default()), true), Plan::Seed { base: PinFile::default(), set_aside: false });
		assert_eq!(plan(Loaded::Unreadable, true), Plan::Seed { base: PinFile::default(), set_aside: true });

	}

	#[test]
	fn a_seeding_whose_taskbar_read_failed_is_not_marked_as_done() {

		let Pins = vec![taskbar("Paint", None, None)];
		let Done = seeded_file(PinFile::default(), Some(&Pins), &apps()).unwrap();
		assert!(Done.seeded);
		assert_eq!(Done.pins.len(), 1);
		assert_eq!(seeded_file(PinFile::default(), None, &apps()), None);
		let Empty = seeded_file(PinFile::default(), Some(&[]), &apps()).unwrap();
		assert!(Empty.seeded && Empty.pins.is_empty());

	}

	#[test]
	fn an_unreadable_file_is_moved_aside_without_overwriting_an_earlier_one() {

		let Dir = tmp("aside");
		std::fs::create_dir_all(&Dir).unwrap();
		let path = Dir.join(FILE);
		std::fs::write(&path, "one").unwrap();
		let a = set_aside(&path).unwrap();
		assert!(!path.exists() && a.exists());
		std::fs::write(&path, "two").unwrap();
		let b = set_aside(&path).unwrap();
		assert_ne!(a, b);
		assert_eq!(std::fs::read_to_string(&a).unwrap(), "one");
		assert_eq!(std::fs::read_to_string(&b).unwrap(), "two");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn two_quick_saves_leave_the_later_list_even_when_the_older_thread_runs_last() {

		let Dir = tmp("ordered");
		let path = Dir.join(FILE);
		let W = OrderedWriter::new();
		let (First, Second) = (W.ticket(), W.ticket());
		let mut a = PinFile::default();
		a.pin(&app("A", "a!App"));
		let mut b = a.clone();
		b.pin(&app("B", "b!App"));
		assert!(W.write(Second, &path, &b).unwrap());
		assert!(!W.write(First, &path, &a).unwrap(), "the stale snapshot is dropped");
		assert_eq!(load(&path).unwrap().pins.len(), 2);
		let Third = W.ticket();
		assert!(W.write(Third, &path, &a).unwrap());
		assert_eq!(load(&path).unwrap().pins.len(), 1);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_pin_file_survives_a_round_trip_through_text() {

		let F = PinFile {
			version: 1,
			seeded: true,
			pins: vec![Pin { id: "Microsoft.Paint_8wekyb3d8bbwe!App".into(), name: "Paint".into(), folder: None }, Pin { id: r"{6D809377}\Notepad++\notepad++.exe".into(), name: "Notepad++".into(), folder: None }, Pin { id: "isik".into(), name: "Işık Ayarları".into(), folder: None }],
		};
		assert_eq!(PinFile::parse(&F.to_json()), Some(F));

	}

	#[test]
	fn the_file_on_disk_is_written_whole_and_read_back() {

		let Dir = tmp("disk");
		let path = Dir.join(FILE);
		assert_eq!(load(&path), None, "no file yet");
		let mut F = PinFile::default();
		F.pin(&app("Paint", "p!App"));
		F.seeded = true;
		save(&path, &F).unwrap();
		assert_eq!(load(&path), Some(F.clone()));
		F.pin(&app("Calc", "c!App"));
		save(&path, &F).unwrap();
		assert_eq!(load(&path).unwrap().pins.len(), 2);
		let Left: Vec<_> = std::fs::read_dir(&Dir).unwrap().filter_map(|E| E.ok()).map(|E| E.file_name().to_string_lossy().into_owned()).collect();
		assert_eq!(Left, vec![FILE.to_string()]);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn text_that_is_not_a_pin_file_is_not_one_and_a_bad_entry_costs_only_itself() {

		assert_eq!(PinFile::parse("not json"), None);
		assert_eq!(PinFile::parse("[1,2]"), None);
		let F = PinFile::parse(r#"{"version":1,"seeded":true,"pins":[{"id":"a","name":"A"},{"id":5},{"name":"no id"},{"id":"  ","name":"blank"},{"id":"A","name":"again"},{"id":"b","name":"B"}]}"#).unwrap();
		assert!(F.seeded);
		assert_eq!(F.pins.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["a", "b"], "the unreadable, blank and repeated ones are gone");
		let G = PinFile::parse(r#"{"version":9}"#).unwrap();
		assert!(G.pins.is_empty() && !G.seeded && G.version == 9);

	}

	#[test]
	fn pinning_and_unpinning_keep_the_order_and_never_repeat() {

		let mut F = PinFile::default();
		assert!(F.pin(&app("A", "a!App")));
		assert!(F.pin(&app("B", "b!App")));
		assert!(!F.pin(&app("A again", "A!APP")), "the same app in another case");
		assert_eq!(F.pins.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["A", "B"]);
		assert!(F.is_pinned("B!app"));
		assert!(F.unpin("a!app"));
		assert!(!F.unpin("a!app"));
		assert_eq!(F.pins.len(), 1);

	}

	#[test]
	fn an_uninstalled_app_stays_in_the_file_and_out_of_the_grid() {

		let mut F = PinFile::default();
		F.pin(&app("Paint", "Microsoft.Paint_8wekyb3d8bbwe!App"));
		F.pin(&app("Gone", "gone!App"));
		F.pin(&app("Hesap", "microsoft.windowscalculator_8wekyb3d8bbwe!app"));
		let Shown = F.resolve(&apps());
		assert_eq!(Shown.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [3, 0], "in the file's order, the missing one skipped");
		assert_eq!(F.pins.len(), 3, "nothing is deleted for being missing");

	}

	#[test]
	fn the_first_seeding_takes_the_taskbars_pins_in_its_order_by_id_program_or_name() {

		let Pins = vec![
			taskbar("Hesap Makinesi", Some("microsoft.windowscalculator_8wekyb3d8bbwe!app"), None),
			taskbar("Chrome", None, Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe")),
			taskbar("işık ayarları", None, None),
			taskbar("Unknown", Some("nothing"), Some(r"C:\Nowhere\none.exe")),
			taskbar("Hesap Makinesi", None, None),
			taskbar("Paint", None, None),
		];
		let Got = seed(&Pins, &apps());
		assert_eq!(Got.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Hesap Makinesi", "Google Chrome", "Işık Ayarları", "Paint"]);
		assert_eq!(Got[1].id, r"{6D809377-6AF0-444B-8957-A3773F02200E}\Google\Chrome\Application\chrome.exe");

	}

	#[test]
	fn a_bare_file_name_is_too_weak_to_match_a_program_by() {

		let Pins = vec![taskbar("Whatever", None, Some("notepad.exe"))];
		assert!(seed(&Pins, &apps()).is_empty(), "only its name could match, and it does not");
		assert_eq!(last_two_parts("notepad.exe"), "");
		assert_eq!(last_two_parts(r"C:\A\b.exe"), r"\a\b.exe");

	}

	#[test]
	fn seeding_stops_at_the_cap() {

		let Many: Vec<App> = (0..40).map(|I| app(&format!("App{I}"), &format!("id{I}"))).collect();
		let Pins: Vec<PinnedApp> = (0..40).map(|I| taskbar(&format!("App{I}"), None, None)).collect();
		assert_eq!(seed(&Pins, &Many).len(), SEED_MAX);

	}

	#[test]
	fn same_stem_apps_in_different_vendor_folders_keep_their_exact_identity_in_either_order() {

		let a = app("Tool", r"C:\VendorA\Tool\tool.exe");
		let b = app("Tool", r"C:\VendorB\Tool\tool.exe");
		for Apps in [vec![a.clone(), b.clone()], vec![b.clone(), a.clone()]] {
			for Wanted in [&a, &b] {
				let launch = Launch::Exe { path: PathBuf::from(&Wanted.id), args: String::new() };
				let Found = dock_app_in(&Wanted.id, "Tool", Some(&launch), &Apps, |_| None, |_| None).unwrap();
				assert_eq!(Apps[Found].id, Wanted.id);
			}
		}

	}

	#[test]
	fn same_stem_apps_do_not_match_another_vendor_or_an_unknown_install_in_either_order() {

		let a = app("Tool", r"C:\VendorA\Tool\tool.exe");
		let b = app("Tool", r"C:\VendorB\Tool\tool.exe");
		for Apps in [vec![a.clone(), b.clone()], vec![b.clone(), a.clone()], vec![b]] {
			let path = if Apps.len() == 1 { &a.id } else { r"D:\VendorC\Tool\tool.exe" };
			let launch = Launch::Exe { path: PathBuf::from(path), args: String::new() };
			assert_eq!(dock_app_in(path, "Tool", Some(&launch), &Apps, |_| None, |_| None), None, "a shared tail and name do not confirm the vendor");
		}

	}

	#[test]
	fn identical_display_names_and_bare_ids_do_not_confirm_a_program_in_either_order() {

		let a = app("Tool", "VendorA.Tool");
		let b = app("Tool", "VendorB.Tool");
		let launch = Launch::Exe { path: PathBuf::from(r"C:\VendorA\Tool\tool.exe"), args: String::new() };
		for Apps in [vec![a.clone(), b.clone()], vec![b, a.clone()], vec![a]] {
			assert_eq!(dock_app_in("unknown", "Tool", Some(&launch), &Apps, |_| None, |_| None), None);
			assert_eq!(dock_app_in("unknown", "Tool", None, &Apps, |_| None, |_| None), None, "a unique name still has no path evidence");
		}

	}

	#[test]
	fn known_folder_expansion_compares_the_full_vendor_path_before_any_shared_tail() {

		let a = app("Tool", r"{PF}\VendorA\Tool\tool.exe");
		let b = app("Tool", r"{PF}\VendorB\Tool\tool.exe");
		let Expand = |Id: &str| Id.strip_prefix(r"{PF}\").map(|R| format!(r"C:\Program Files\{R}"));
		for Apps in [vec![a.clone(), b.clone()], vec![b.clone(), a.clone()]] {
			for Wanted in [&a, &b] {
				let path = Expand(&Wanted.id).unwrap();
				let launch = Launch::Exe { path: PathBuf::from(&path), args: String::new() };
				let Found = dock_app_in(&path, "Tool", Some(&launch), &Apps, Expand, |_| None).unwrap();
				assert_eq!(Apps[Found].id, Wanted.id);
			}
			assert_eq!(dock_app_in(r"D:\VendorC\Tool\tool.exe", "Tool", None, &Apps, Expand, |_| None), None);
			assert_eq!(dock_app_in(r"C:\Program Files\VendorA\Tool\tool.exe", "Tool", None, &Apps, |_| None, |_| None), None, "an unexpanded folder does not confirm a path");
		}

	}

	#[test]
	fn exact_ids_and_launch_identities_take_precedence_over_same_named_apps() {

		let Apps = [app("Tool", "VendorB.Tool!App"), app("Tool", "VendorA.Tool!App")];
		assert_eq!(dock_app_in("vendora.tool!app", "Tool", None, &Apps, |_| None, |_| None), Some(1));
		let launch = Launch::Packaged("VENDORA.TOOL!APP".into());
		assert_eq!(dock_app_in("unknown", "Tool", Some(&launch), &Apps, |_| None, |_| None), Some(1));
		let Apps = [app("Tool", r"C:\VendorB\Tool\tool.exe"), app("Tool", r"C:\VendorA\Tool\tool.exe")];
		let launch = Launch::Exe { path: PathBuf::from(r"C:\VendorA\Tool\tool.exe"), args: String::new() };
		assert_eq!(dock_app_in("unknown", "Tool", Some(&launch), &Apps, |_| None, |_| None), Some(1));

	}

	#[test]
	fn a_dock_app_is_found_in_all_apps_by_its_id_or_its_program_under_a_known_folder() {

		let Apps = [app("Paint", "Microsoft.Paint_8wekyb3d8bbwe!App"), app("Notepad++", r"{PF}\Notepad++\notepad++.exe"), app("Chrome", "Chrome")];
		let Expand = |Id: &str| Id.strip_prefix(r"{PF}\").map(|R| format!(r"C:\Program Files\{R}"));
		let Exe = Launch::Exe { path: PathBuf::from(r"C:\Program Files\Notepad++\notepad++.exe"), args: String::new() };
		assert_eq!(dock_app_in("microsoft.paint_8wekyb3d8bbwe!app", "", None, &Apps, Expand, |_| None), Some(0), "the AppUserModelID, in any case");
		assert_eq!(dock_app_in(r"c:\program files\notepad++\notepad++.exe", "", Some(&Exe), &Apps, Expand, |_| None), Some(1), "the program under a known folder");
		assert_eq!(dock_app_in("chrome", "", Some(&Launch::Link(PathBuf::from(r"C:\x\Chrome.lnk"))), &Apps, Expand, |_| None), Some(2));
		let Portable = Launch::Exe { path: PathBuf::from(r"D:\tools\x.exe"), args: String::new() };
		assert_eq!(dock_app_in(r"d:\tools\x.exe", "", Some(&Portable), &Apps, Expand, |_| None), None, "a program not in All apps");
		assert_eq!(dock_app_in(r"d:\tools\x.exe", "Chrome", Some(&Portable), &Apps, Expand, |_| None), None, "a dock pin's name cannot confirm another program");
		assert_eq!(dock_app_in(r"d:\tools\x.exe", "GitHub - Chrome - some window title", Some(&Portable), &Apps, Expand, |_| None), None, "a window title is not a name to match by");

	}

	#[test]
	fn a_per_user_install_is_found_by_its_name_only_when_its_target_confirms_the_full_path() {

		let Apps = [
			app("Brave", "Brave"),
			app("NVIDIA Broadcast", "NVIDIA Broadcast "),
			app("Notepad++", r"C:\Vendor\Notepad++\notepad++.exe"),
		];
		let Brave = Launch::Exe { path: PathBuf::from(r"C:\Users\x\AppData\Local\Programs\Brave\brave.exe"), args: String::new() };
		let Nvidia = Launch::Exe {
			path: PathBuf::from(r"C:\Program Files\NVIDIA Corporation\NVIDIA Broadcast\NVIDIA Broadcast.exe"),
			args: String::new(),
		};
		let Program = |app: &App| match app.id.as_str() {
			"Brave" => Some(r"C:\Users\x\AppData\Local\Programs\Brave\brave.exe".to_string()),
			"NVIDIA Broadcast " => Some(r"C:\Program Files\NVIDIA Corporation\NVIDIA Broadcast\NVIDIA Broadcast.exe".to_string()),
			_ => None,
		};
		assert_eq!(
			dock_app_in(r"c:\users\x\appdata\local\programs\brave\brave.exe", "Brave", Some(&Brave), &Apps, |_| None, Program),
			Some(0),
			"a bare per-user id is reached through its confirmed target"
		);
		assert_eq!(
			dock_app_in(r"c:\users\x\appdata\local\programs\brave\brave.exe", "Brave", Some(&Brave), &Apps, |_| None, |_| None),
			None,
			"an unavailable or pending target is not guessed"
		);
		assert_eq!(
			dock_app_in(r"c:\program files\nvidia corporation\nvidia broadcast\nvidia broadcast.exe", "NVIDIA Broadcast", Some(&Nvidia), &Apps, |_| None, Program),
			Some(1),
			"the target confirms an opaque id even when it carries a trailing space"
		);
		let Np = Launch::Exe { path: PathBuf::from(r"D:\tools\Notepad++\notepad++.exe"), args: String::new() };
		assert_eq!(
			dock_app_in(r"d:\tools\notepad++\notepad++.exe", "NP++", Some(&Np), &Apps, |_| None, Program),
			None,
			"a matching tail under another folder is a different installation"
		);

	}

	#[test]
	fn cached_targets_disambiguate_same_named_per_user_apps_in_either_order() {

		let a = app("Tool", "VendorA.Tool");
		let b = app("Tool", "VendorB.Tool");
		let TargetA = r"C:\VendorA\Tool\tool.exe";
		let TargetB = r"C:\VendorB\Tool\tool.exe";
		for Apps in [vec![a.clone(), b.clone()], vec![b, a.clone()]] {
			let Program = |app: &App| Some(if app.id == a.id { TargetA } else { TargetB }.to_string());
			let Found = dock_app_in(TargetA, "Tool", None, &Apps, |_| None, Program).unwrap();
			assert_eq!(Apps[Found].id, a.id);
			assert_eq!(dock_app_in(TargetA, "Tool", None, &Apps, |_| None, |_| Some(TargetB.into())), None, "the wrong vendor's cached path is rejected");
			assert_eq!(dock_app_in(TargetA, "Tool", None, &Apps, |_| None, |_| Some(TargetA.into())), None, "two confirmed entries for the same program remain ambiguous");
		}

	}

	#[test]
	fn full_paths_and_cached_targets_accept_case_and_slash_variants() {

		let path = r"c:/vendora/tool/TOOL.exe";
		let Apps = [app("Tool", r"C:\VendorA\Tool\tool.exe")];
		assert_eq!(dock_app_in(path, "Tool", None, &Apps, |_| None, |_| panic!("an exact path needs no metadata")), Some(0));
		let Apps = [app("Tool", "VendorA.Tool")];
		assert_eq!(dock_app_in(path, "Tool", None, &Apps, |_| None, |_| Some(r"C:\VendorA\Tool\tool.exe".into())), Some(0));
		let Apps = [app("Tool", r"{PF}\VendorA\Tool\tool.exe")];
		let Expand = |Id: &str| Id.strip_prefix(r"{PF}\").map(|R| format!(r"C:\Program Files\{R}"));
		assert_eq!(dock_app_in("c:/program files/vendora/tool/TOOL.exe", "Tool", None, &Apps, Expand, |_| panic!("an expanded path needs no metadata")), Some(0));

	}

	#[test]
	fn a_different_explicit_path_is_not_overruled_by_cached_metadata() {

		let Apps = [app("Tool", r"C:\VendorB\Tool\tool.exe"), app("Tool", r"{PF}\VendorB\Tool\tool.exe")];
		let Expand = |Id: &str| Id.strip_prefix(r"{PF}\").map(|R| format!(r"C:\Program Files\{R}"));
		assert_eq!(dock_app_in(r"C:\VendorA\Tool\tool.exe", "Tool", None, &Apps, Expand, |_| panic!("a different explicit folder already rules this app out")), None);

	}

	#[test]
	fn extended_program_paths_compare_with_shell_targets_without_losing_the_vendor() {

		let a = r"C:\VendorA\Tool\tool.exe";
		let Extended = r"\\?\C:\VendorA\Tool\tool.exe";
		assert!(same_program(a, Extended));
		assert!(same_program(r"\\server\share\VendorA\Tool\tool.exe", r"\\?\UNC\server\share\VendorA\Tool\tool.exe"));
		assert!(!same_program(a, r"\\?\C:\VendorB\Tool\tool.exe"));
		assert!(!same_program("", ""));
		assert_eq!(program_path(r"\\?\C:\VendorA\Tool.lnk"), r"C:\VendorA\Tool.lnk");
		let Apps = [app("Tool", a)];
		assert_eq!(dock_app_in(Extended, "Tool", None, &Apps, |_| None, |_| panic!("the complete path already matches")), Some(0));
		let Apps = [app("Tool", "VendorA.Tool")];
		assert_eq!(dock_app_in(Extended, "Tool", None, &Apps, |_| None, |_| Some(a.into())), Some(0));
		assert_eq!(dock_app_in(a, "Tool", None, &Apps, |_| None, |_| Some(Extended.into())), Some(0));

	}

	#[test]
	fn the_program_cache_never_waits_for_the_shell_or_queues_the_same_lookup_twice() {

		use std::sync::mpsc;
		use std::time::{Duration, Instant};
		let Programs = Programs::default();
		let app = app("Tool", "VendorA.Tool");
		let (Started, Running) = mpsc::channel();
		let (Release, Wait) = mpsc::channel();
		let Owner = std::thread::current().id();
		assert_eq!(program_in(&app, &Programs, move |_| {
			assert_ne!(std::thread::current().id(), Owner);
			Started.send(()).unwrap();
			Wait.recv_timeout(Duration::from_secs(5)).unwrap();
			Some(PathBuf::from(r"C:\VendorA\Tool\tool.exe"))
		}), None);
		Running.recv_timeout(Duration::from_secs(5)).unwrap();
		assert_eq!(program_in(&app, &Programs, |_| panic!("the lookup is already pending")), None);
		Release.send(()).unwrap();
		let Until = Instant::now() + Duration::from_secs(5);
		loop {
			if program_in(&app, &Programs, |_| panic!("the target is already cached")).is_some() {
				break;
			}
			assert!(Instant::now() < Until, "the background target should arrive");
			std::thread::yield_now();
		}
		assert_eq!(program_in(&app, &Programs, |_| panic!("the target is already cached")), Some(r"C:\VendorA\Tool\tool.exe".into()));

	}

	#[test]
	fn expired_targets_are_not_used_while_the_background_refresh_runs() {

		use std::sync::mpsc;
		use std::time::{Duration, Instant};
		let Programs = Programs::default();
		let app = app("Tool", "VendorA.Tool");
		Programs.lock().unwrap().insert(app.id.to_lowercase(), (Instant::now() - Duration::from_secs(301), ProgramState::Found(r"C:\Old\Tool\tool.exe".into())));
		let (Release, Wait) = mpsc::channel();
		assert_eq!(program_in(&app, &Programs, move |_| {
			Wait.recv_timeout(Duration::from_secs(5)).unwrap();
			Some(PathBuf::from(r"C:\New\Tool\tool.exe"))
		}), None, "a stale cached path is never used for pinning");
		assert_eq!(program_in(&app, &Programs, |_| panic!("the refresh is already pending")), None);
		Release.send(()).unwrap();
		let Until = Instant::now() + Duration::from_secs(5);
		loop {
			if let Some(path) = program_in(&app, &Programs, |_| panic!("the refreshed target is already cached")) {
				assert_eq!(path, r"C:\New\Tool\tool.exe");
				break;
			}
			assert!(Instant::now() < Until, "the refreshed target should arrive");
			std::thread::yield_now();
		}

	}

	fn wait_for_program_result(Programs: &Programs, app: &App) -> Option<String> {

		use std::time::{Duration, Instant};
		let Key = program_path(&app.id).to_lowercase();
		let Until = Instant::now() + Duration::from_secs(5);
		loop {
			match &Programs.lock().unwrap().get(&Key).unwrap().1 {
				ProgramState::Found(path) => return Some(path.clone()),
				ProgramState::Missing => return None,
				ProgramState::Pending => {}
			}
			assert!(Instant::now() < Until, "the background lookup should complete");
			std::thread::yield_now();
		}

	}

	#[test]
	fn a_completed_missing_target_retries_after_a_short_backoff() {

		use std::time::{Duration, Instant};
		let Programs = Programs::default();
		let app = app("Tool", "VendorA.Tool");
		let Key = app.id.to_lowercase();
		assert_eq!(program_in(&app, &Programs, |_| None), None);
		assert_eq!(wait_for_program_result(&Programs, &app), None);
		let Completed = Programs.lock().unwrap()[&Key].0;
		for _ in 0..32 {
			assert_eq!(program_in(&app, &Programs, |_| panic!("a fresh miss must back off")), None);
		}
		{
			let mut Memo = Programs.lock().unwrap();
			let Entry = Memo.get_mut(&Key).unwrap();
			assert_eq!(Entry.0, Completed, "the backoff must not start more jobs");
			assert!(matches!(Entry.1, ProgramState::Missing));
			Entry.0 = Instant::now() - Duration::from_secs(3);
		}
		let Target = r"C:\VendorA\Tool\tool.exe";
		assert_eq!(program_in(&app, &Programs, move |_| Some(PathBuf::from(Target))), None);
		assert_eq!(wait_for_program_result(&Programs, &app), Some(Target.into()));
		assert_eq!(program_in(&app, &Programs, |_| panic!("a successful retry stays cached")), Some(Target.into()));

	}

	#[test]
	fn even_an_old_pending_target_keeps_its_job_and_does_not_retry() {

		use std::time::{Duration, Instant};
		let Programs = Programs::default();
		let app = app("Tool", "VendorA.Tool");
		let Key = app.id.to_lowercase();
		let Owner = Instant::now() - Duration::from_secs(301);
		Programs.lock().unwrap().insert(Key.clone(), (Owner, ProgramState::Pending));
		for _ in 0..32 {
			assert_eq!(program_in(&app, &Programs, |_| panic!("the old job is still pending")), None);
		}
		let Memo = Programs.lock().unwrap();
		assert_eq!(Memo.len(), 1);
		assert_eq!(Memo[&Key].0, Owner, "pending work cannot expire and be queued again");
		assert!(matches!(Memo[&Key].1, ProgramState::Pending));

	}

	#[test]
	fn equivalent_program_spellings_share_pending_and_completed_targets() {

		use std::sync::mpsc;
		use std::time::Duration;
		for Variants in [
			[r"C:\VendorA\Tool.lnk", r"c:/vendora/TOOL.lnk", r"\\?\C:\VendorA\Tool.lnk"],
			[r"\\server\share\Tool.lnk", r"//SERVER/share/TOOL.lnk", r"\\?\uNc\server\share\Tool.lnk"],
		] {
			let Programs = Programs::default();
			let First = app("Tool", Variants[2]);
			let (Started, Running) = mpsc::channel();
			let (Release, Wait) = mpsc::channel();
			assert_eq!(program_in(&First, &Programs, move |app| {
				Started.send(app.id.clone()).unwrap();
				Wait.recv_timeout(Duration::from_secs(5)).unwrap();
				Some(PathBuf::from(r"C:\VendorA\Tool\tool.exe"))
			}), None);
			assert_eq!(Running.recv_timeout(Duration::from_secs(5)).unwrap(), Variants[0], "the key and shell input use the same normalized path");
			let Key = program_path(&First.id).to_lowercase();
			let Owner = Programs.lock().unwrap()[&Key].0;
			for Id in Variants {
				assert_eq!(program_in(&app("Tool", Id), &Programs, |_| panic!("an equivalent lookup is pending")), None);
			}
			{
				let Memo = Programs.lock().unwrap();
				assert_eq!(Memo.len(), 1);
				assert_eq!(Memo[&Key].0, Owner);
				assert!(matches!(Memo[&Key].1, ProgramState::Pending));
			}
			Release.send(()).unwrap();
			let Target = wait_for_program_result(&Programs, &First);
			assert_eq!(Target, Some(r"C:\VendorA\Tool\tool.exe".into()));
			for Id in Variants {
				assert_eq!(program_in(&app("Tool", Id), &Programs, |_| panic!("an equivalent target is cached")), Target);
			}
			assert_eq!(Programs.lock().unwrap().len(), 1);
		}

	}

	#[test]
	fn a_full_completed_cache_evicts_its_oldest_result_for_a_new_app() {

		use std::time::{Duration, Instant};
		let Programs = Programs::default();
		let Now = Instant::now();
		for I in 0..256 {
			let At = if I == 0 { Now - Duration::from_secs(1) } else { Now };
			let State = if I % 2 == 0 { ProgramState::Found(r"C:\Tool.exe".into()) } else { ProgramState::Missing };
			Programs.lock().unwrap().insert(format!("app{I}"), (At, State));
		}
		let app = app("New Tool", "New.Tool");
		assert_eq!(program_in(&app, &Programs, |_| Some(PathBuf::from(r"C:\New\Tool.exe"))), None);
		assert_eq!(wait_for_program_result(&Programs, &app), Some(r"C:\New\Tool.exe".into()));
		let Memo = Programs.lock().unwrap();
		assert_eq!(Memo.len(), 256);
		assert!(!Memo.contains_key("app0"));
		assert!((1..256).all(|I| Memo.contains_key(&format!("app{I}"))));

	}

	#[test]
	fn a_full_pending_cache_waits_for_a_completion_before_accepting_a_new_app() {

		use std::time::{Duration, Instant};
		let Programs = Programs::default();
		let Owner = Instant::now() - Duration::from_secs(301);
		for I in 0..256 {
			Programs.lock().unwrap().insert(format!("app{I}"), (Owner, ProgramState::Pending));
		}
		let app = app("New Tool", "New.Tool");
		assert_eq!(program_in(&app, &Programs, |_| panic!("all slots still own pending work")), None);
		{
			let mut Memo = Programs.lock().unwrap();
			assert_eq!(Memo.len(), 256);
			assert!(!Memo.contains_key("new.tool"));
			assert!(Memo.values().all(|(at, state)| *at == Owner && matches!(state, ProgramState::Pending)));
			Memo.insert("app0".into(), (Instant::now(), ProgramState::Missing));
		}
		assert_eq!(program_in(&app, &Programs, |_| Some(PathBuf::from(r"C:\New\Tool.exe"))), None);
		assert_eq!(wait_for_program_result(&Programs, &app), Some(r"C:\New\Tool.exe".into()));
		let Memo = Programs.lock().unwrap();
		assert_eq!(Memo.len(), 256);
		assert!(!Memo.contains_key("app0"), "even older pending jobs must survive eviction");
		assert!((1..256).all(|I| matches!(Memo[&format!("app{I}")].1, ProgramState::Pending)));

	}

	#[test]
	fn a_stale_background_job_cannot_replace_a_newer_entry() {

		use std::sync::mpsc;
		use std::time::{Duration, Instant};
		let Programs = Programs::default();
		let app = app("Tool", "VendorA.Tool");
		let (Release, Wait) = mpsc::channel();
		assert_eq!(program_in(&app, &Programs, move |_| {
			Wait.recv_timeout(Duration::from_secs(5)).unwrap();
			Some(PathBuf::from(r"C:\Old\Tool.exe"))
		}), None);
		let Key = app.id.to_lowercase();
		let Owner = Programs.lock().unwrap()[&Key].0 + Duration::from_secs(1);
		Programs.lock().unwrap().insert(Key.clone(), (Owner, ProgramState::Pending));
		Release.send(()).unwrap();
		let Until = Instant::now() + Duration::from_secs(5);
		while std::sync::Arc::strong_count(&Programs) > 1 {
			assert!(Instant::now() < Until, "the stale job should finish");
			std::thread::yield_now();
		}
		let Memo = Programs.lock().unwrap();
		assert_eq!(Memo[&Key].0, Owner);
		assert!(matches!(Memo[&Key].1, ProgramState::Pending));

	}

	#[test]
	#[ignore]
	fn the_taskbars_apps_in_all_apps_on_this_pc() {

		crate::shell::ensure_com();
		let Apps = crate::apps::list().unwrap();
		let Items = crate::dock::model::merge(&crate::dock::pins::read_pins(), Vec::new(), 0);
		for It in Items {
			if let crate::dock::model::DockItem::App(a) = It {
				let Found = app_for_dock(&a, &Apps).map(|I| Apps[I].id.clone());
				println!("{:<40} key={:<70} -> {:?}", a.name, a.key, Found);
			}
		}

	}
}

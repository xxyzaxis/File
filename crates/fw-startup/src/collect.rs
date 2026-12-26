use std::collections::{HashMap, HashSet};

use super::approved;
use super::command::{Environment, Files, file_name_lower, path_key, running_check_is_meaningful, split_command};
use super::model::{
	Approval, Hive, Presence, RegData, RegValue, Running, ShortcutState, Source, SourceKind, StartupEntry, View,
};
use super::runonce;

pub trait RegistryRead {
	fn values(&self, Hive: Hive, view: View, Key: &str) -> Option<Vec<RegValue>>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderFile {
	pub name: String,
	pub path: String,
	pub hidden: bool,
}

pub trait StartupFolders {
	fn files(&self, Source: Source) -> Option<Vec<FolderFile>>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortcutData {
	pub target: String,
	pub args: String,
	pub working_dir: String,
	pub show: i32,
	pub run_as_admin: bool,
}

pub trait Shortcuts {
	fn read(&self, Path: &str) -> Option<ShortcutData>;
}

pub trait RunningImages {
	fn images(&self) -> Vec<String>;

	fn snapshot(&self) -> ProcessSnapshot {
		ProcessSnapshot { images: self.images(), unreadable_names: Vec::new() }
	}
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessSnapshot {
	pub images: Vec<String>,
	pub unreadable_names: Vec<String>,
}

pub struct RunningSet {
	paths: HashSet<String>,
	unreadable_names: HashSet<String>,
}

impl RunningSet {
	pub fn new(Snap: &ProcessSnapshot) -> RunningSet {
		RunningSet { paths: Snap.images.iter().map(|P| path_key(P)).collect(), unreadable_names: Snap.unreadable_names.iter().map(|N| N.to_lowercase()).collect() }
	}

	pub fn state_of(&self, Program: &str, Found: bool) -> Running {

		if !Found || Program.is_empty() || !running_check_is_meaningful(Program) {
			return Running::NotChecked;
		}
		if self.paths.contains(&path_key(Program)) {
			Running::Yes
		} else if self.unreadable_names.contains(&file_name_lower(Program)) {
			Running::Maybe
		} else {
			Running::No
		}

	}
}

pub struct Machine<'a> {
	pub registry: &'a dyn RegistryRead,
	pub folders: &'a dyn StartupFolders,
	pub shortcuts: &'a dyn Shortcuts,
	pub processes: &'a dyn RunningImages,
	pub files: &'a dyn Files,
	pub env: &'a dyn Environment,
}

fn cut_nul(S: &str) -> &str {
	S.split('\0').next().unwrap_or("")
}

fn has_variable(S: &str) -> bool {

	let mut Parts = S.split('%');
	Parts.next();
	let Rest: Vec<&str> = Parts.collect();
	Rest.iter().take(Rest.len().saturating_sub(1)).any(|Name| !Name.is_empty() && !Name.contains(|C: char| C.is_whitespace() || C == '"'))

}

fn decode_approval_table(Values: Vec<RegValue>) -> HashMap<String, Approval> {
	Values
		.into_iter()
		.map(|V| {
			let A = match &V.data {
				RegData::Binary(B) => approved::decode(B),
				_ => Approval::Unknown,
			};
			(cut_nul(&V.name).to_lowercase(), A)
		})
		.collect()
}

fn approvals(M: &Machine, Source: Source) -> Option<HashMap<String, Approval>> {

	let (Hive, Key) = Source.approval_key()?;
	let mut Map = decode_approval_table(M.registry.values(Hive, View::Native, &Key).unwrap_or_default());
	if Hive == Hive::LocalMachine {
		let UserValues = M.registry.values(Hive::CurrentUser, View::Native, &Key).unwrap_or_default();
		Map.extend(decode_approval_table(UserValues));
	}
	Some(Map)

}

fn approval_of(Table: &Option<HashMap<String, Approval>>, Name: &str) -> Approval {
	match Table {
		None => Approval::NotApplicable,
		Some(T) => T.get(&Name.to_lowercase()).copied().unwrap_or(Approval::NoRecord),
	}
}

pub fn collect(M: &Machine) -> Vec<StartupEntry> {

	let running = RunningSet::new(&M.processes.snapshot());
	let mut Out = Vec::new();
	for Source in Source::ALL {
		let approvals = approvals(M, Source);
		let mut Ordinal = 0usize;
		match Source.kind() {
			SourceKind::Run | SourceKind::RunOnce => {
				let Some((Hive, view, Key)) = Source.registry_key() else { continue };
				for V in M.registry.values(Hive, view, Key).unwrap_or_default() {
					let (Raw, Expand) = match &V.data {
						RegData::Sz(S) => (cut_nul(S).to_string(), false),
						RegData::ExpandSz(S) => (cut_nul(S).to_string(), true),
						_ => continue,
					};
					if Source.kind() == SourceKind::RunOnce && V.name.contains('\0') {
						continue;
					}
					Ordinal += 1;
					let Name = cut_nul(&V.name).to_string();
					Out.push(registry_entry(M, &running, Source, Ordinal, &Name, &Raw, Expand, approval_of(&approvals, &Name)));
				}
			}
			SourceKind::Folder => {
				let mut files = M.folders.files(Source).unwrap_or_default();
				files.sort_by_key(|F| F.name.to_lowercase());
				for F in files {
					if F.hidden || F.name.eq_ignore_ascii_case("desktop.ini") {
						continue;
					}
					Ordinal += 1;
					let Approval = approval_of(&approvals, &F.name);
					Out.push(folder_entry(M, &running, Source, Ordinal, &F, Approval));
				}
			}
		}
	}
	Out

}

#[allow(clippy::too_many_arguments)]
fn registry_entry(
	M: &Machine,
	running: &RunningSet,
	Source: Source,
	Ordinal: usize,
	Name: &str,
	Raw: &str,
	Expand: bool,
	Approval: Approval,
) -> StartupEntry {

	let Expanded = if Expand { M.env.expand(Raw) } else { Raw.to_string() };
	let (Program, Args, Found, SplitOk) = match split_command(&Expanded, M.files, M.env) {
		Ok(S) => (S.program, S.args, S.found, true),
		Err(_) => (String::new(), String::new(), false, false),
	};
	let Presence = if Found {
		Presence::Found
	} else if SplitOk && !Expand && has_variable(Raw) {
		Presence::Unknown
	} else {
		Presence::Missing
	};
	let Program = if Found { M.files.long_path(&Program) } else { Program };
	let running = running.state_of(&Program, Found);
	let Runonce = (Source.kind() == SourceKind::RunOnce).then(|| runonce::parse_name(Name).0);
	StartupEntry {
		source: Source,
		ordinal: Ordinal,
		name: Name.to_string(),
		command: Raw.to_string(),
		expanded: Expanded,
		program: Program,
		args: Args,
		working_dir: String::new(),
		show: None,
		file_path: None,
		runonce: Runonce,
		shortcut: ShortcutState::NotShortcut,
		run_as_admin: false,
		approval: Approval,
		presence: Presence,
		running,
	}

}

fn quote_if_needed(S: &str) -> String {
	if S.contains(' ') { format!("\"{S}\"") } else { S.to_string() }
}

fn folder_entry(M: &Machine, running: &RunningSet, Source: Source, Ordinal: usize, F: &FolderFile, Approval: Approval) -> StartupEntry {

	let mut E = StartupEntry {
		source: Source,
		ordinal: Ordinal,
		name: F.name.clone(),
		command: quote_if_needed(&F.path),
		expanded: quote_if_needed(&F.path),
		program: F.path.clone(),
		args: String::new(),
		working_dir: String::new(),
		show: None,
		file_path: Some(F.path.clone()),
		runonce: None,
		shortcut: ShortcutState::NotShortcut,
		run_as_admin: false,
		approval: Approval,
		presence: Presence::Found,
		running: Running::NotChecked,
	};
	let IsLnk = F.name.to_lowercase().ends_with(".lnk");
	if !IsLnk {
		E.running = running.state_of(&E.program, true);
		return E;
	}
	match M.shortcuts.read(&F.path) {
		None => {
			E.shortcut = ShortcutState::Unreadable;
			E.program = String::new();
			E.presence = Presence::Unknown;
		}
		Some(D) => {
			E.shortcut = ShortcutState::Resolved;
			let Target = M.env.expand(cut_nul(&D.target));
			let Args = M.env.expand(cut_nul(&D.args));
			E.working_dir = M.env.expand(cut_nul(&D.working_dir));
			E.show = Some(D.show);
			E.run_as_admin = D.run_as_admin;
			if Target.is_empty() {
				E.program = String::new();
				E.presence = Presence::Unknown;
				E.command = quote_if_needed(&F.path);
			} else {
				let There = M.files.exists(&Target);
				E.presence = if There { Presence::Found } else { Presence::Missing };
				E.command = if Args.is_empty() { quote_if_needed(&Target) } else { format!("{} {}", quote_if_needed(&Target), Args) };
				E.expanded = E.command.clone();
				let Target = if There { M.files.long_path(&Target) } else { Target };
				E.running = running.state_of(&Target, There);
				E.program = Target;
				E.args = Args;
			}
		}
	}
	E

}

#[cfg(test)]
pub(crate) mod fakes {
	use super::*;
	use std::cell::RefCell;

	#[derive(Default)]
	pub struct FakeRegistry {
		pub keys: HashMap<(Hive, View, String), Vec<RegValue>>,
	}

	impl FakeRegistry {
		pub fn put(&mut self, Hive: Hive, view: View, Key: &str, Values: Vec<RegValue>) {
			self.keys.insert((Hive, view, Key.to_lowercase()), Values);
		}
	}

	impl RegistryRead for FakeRegistry {
		fn values(&self, Hive: Hive, view: View, Key: &str) -> Option<Vec<RegValue>> {
			self.keys.get(&(Hive, view, Key.to_lowercase())).cloned()
		}
	}

	pub fn sz(Name: &str, Data: &str) -> RegValue {
		RegValue { name: Name.into(), data: RegData::Sz(Data.into()) }
	}
	pub fn expand_sz(Name: &str, Data: &str) -> RegValue {
		RegValue { name: Name.into(), data: RegData::ExpandSz(Data.into()) }
	}
	pub fn bin(Name: &str, First: u32, Ft: u64) -> RegValue {

		let mut B = First.to_le_bytes().to_vec();
		B.extend_from_slice(&Ft.to_le_bytes());
		RegValue { name: Name.into(), data: RegData::Binary(B) }

	}

	#[derive(Default)]
	pub struct FakeFolders {
		pub user: Option<Vec<FolderFile>>,
		pub common: Option<Vec<FolderFile>>,
	}

	impl StartupFolders for FakeFolders {
		fn files(&self, Source: Source) -> Option<Vec<FolderFile>> {
			match Source {
				Source::StartupFolderUser => self.user.clone(),
				Source::StartupFolderCommon => self.common.clone(),
				_ => None,
			}
		}
	}

	pub fn file(Name: &str) -> FolderFile {
		FolderFile { name: Name.into(), path: format!(r"C:\Startup\{Name}"), hidden: false }
	}

	#[derive(Default)]
	pub struct FakeShortcuts {
		pub by_path: HashMap<String, ShortcutData>,
		pub asked: RefCell<Vec<String>>,
	}

	impl Shortcuts for FakeShortcuts {
		fn read(&self, Path: &str) -> Option<ShortcutData> {

			self.asked.borrow_mut().push(Path.to_string());
			self.by_path.get(Path).cloned()

		}
	}

	#[derive(Default)]
	pub struct FakeProcesses(pub Vec<String>, pub Vec<String>);

	impl RunningImages for FakeProcesses {
		fn images(&self) -> Vec<String> {
			self.0.clone()
		}
		fn snapshot(&self) -> ProcessSnapshot {
			ProcessSnapshot { images: self.0.clone(), unreadable_names: self.1.clone() }
		}
	}
}

#[cfg(test)]
mod tests {
	use super::super::command::fakes::{FakeEnv, FakeFiles};
	use super::fakes::*;
	use super::*;

	const APPROVED: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

	struct World {
		reg: FakeRegistry,
		folders: FakeFolders,
		shortcuts: FakeShortcuts,
		processes: FakeProcesses,
		files: FakeFiles,
		env: FakeEnv,
	}

	impl World {
		fn new(files: &[&str]) -> World {
			World {
				reg: FakeRegistry::default(),
				folders: FakeFolders::default(),
				shortcuts: FakeShortcuts::default(),
				processes: FakeProcesses::default(),
				files: FakeFiles::with(files),
				env: FakeEnv::standard(),
			}
		}
		fn collect(&self) -> Vec<StartupEntry> {
			collect(&Machine {
				registry: &self.reg,
				folders: &self.folders,
				shortcuts: &self.shortcuts,
				processes: &self.processes,
				files: &self.files,
				env: &self.env,
			})
		}
	}

	#[test]
	fn sources_come_in_the_order_of_the_notes_and_ordinals_count_per_source() {

		let mut W = World::new(&[r"C:\a.exe", r"C:\b.exe", r"C:\c.exe", r"C:\d.exe", r"C:\e.exe"]);
		W.reg.put(Hive::CurrentUser, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("u1", r"C:\a.exe"), sz("u2", r"C:\b.exe")]);
		W.reg.put(Hive::LocalMachine, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("m1", r"C:\c.exe")]);
		W.reg.put(Hive::LocalMachine, View::Wow32, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("w1", r"C:\d.exe")]);
		W.reg.put(Hive::LocalMachine, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run", vec![sz("p1", r"C:\e.exe")]);
		W.reg.put(Hive::CurrentUser, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce", vec![sz("o1", r"C:\a.exe")]);
		W.folders.user = Some(vec![file("z.exe"), file("A.lnk")]);
		W.folders.common = Some(vec![file("c.exe")]);
		let List = W.collect();
		let Order: Vec<(Source, usize, &str)> = List.iter().map(|E| (E.source, E.ordinal, E.name.as_str())).collect();
		assert_eq!(
			Order,
			vec![
				(Source::PolicyRunMachine, 1, "p1"),
				(Source::RunMachine, 1, "m1"),
				(Source::RunMachine32, 1, "w1"),
				(Source::RunUser, 1, "u1"),
				(Source::RunUser, 2, "u2"),
				(Source::RunOnceUser, 1, "o1"),
				(Source::StartupFolderUser, 1, "A.lnk"),
				(Source::StartupFolderUser, 2, "z.exe"),
				(Source::StartupFolderCommon, 1, "c.exe"),
			]
		);
		assert!(Source::ALL.windows(2).all(|p| p[0] < p[1]), "Source::ALL is in source order");

	}

	#[test]
	fn an_entry_has_its_command_split_its_program_checked_and_its_running_state_read() {

		let mut W = World::new(&[r"C:\Program Files\Foo\foo.exe", r"C:\Program Files\Bar\bar.exe"]);
		W.reg.put(
			Hive::CurrentUser,
			View::Native,
			r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
			vec![
				expand_sz("Foo", r#""%ProgramFiles%\Foo\foo.exe" --min"#),
				sz("Bar", r"C:\Program Files\Bar\bar.exe"),
				sz("Gone", r"C:\Gone\gone.exe /s"),
			],
		);
		W.processes.0 = vec![r"c:\program files\foo\FOO.EXE".into()];
		let List = W.collect();
		let Foo = &List[0];
		assert_eq!(Foo.program, r"C:\Program Files\Foo\foo.exe");
		assert_eq!(Foo.args, "--min");
		assert_eq!(Foo.expanded, r#""C:\Program Files\Foo\foo.exe" --min"#);
		assert_eq!(Foo.command, r#""%ProgramFiles%\Foo\foo.exe" --min"#, "the command is kept as stored");
		assert_eq!((Foo.presence, Foo.running), (Presence::Found, Running::Yes), "the same file under another spelling");
		let Bar = &List[1];
		assert_eq!((Bar.presence, Bar.running), (Presence::Found, Running::No));
		let Gone = &List[2];
		assert_eq!((Gone.presence, Gone.running), (Presence::Missing, Running::NotChecked));
		assert_eq!(Gone.args, "/s");
		assert!(Foo.enabled() && !Foo.missing() && Foo.already_running());
		assert!(Gone.missing());

	}

	#[test]
	fn only_an_expand_value_is_expanded_a_plain_one_with_a_variable_is_unknown_not_missing() {

		let mut W = World::new(&[r"C:\Program Files\Foo\foo.exe"]);
		W.reg.put(
			Hive::CurrentUser,
			View::Native,
			r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
			vec![sz("Plain", r"%ProgramFiles%\Foo\foo.exe"), sz("PlainGone", r"C:\Gone\gone.exe"), expand_sz("ExpandGone", r"%ProgramFiles%\Nope\n.exe")],
		);
		let List = W.collect();
		assert_eq!(List[0].presence, Presence::Unknown);
		assert_eq!(List[0].expanded, r"%ProgramFiles%\Foo\foo.exe", "a REG_SZ is read as written");
		assert_eq!(List[1].presence, Presence::Missing);
		assert_eq!(List[2].presence, Presence::Missing, "an expanded variable that leads nowhere is a missing program");

	}

	#[test]
	fn values_that_are_not_command_lines_are_not_entries() {

		let mut W = World::new(&[]);
		W.reg.put(
			Hive::CurrentUser,
			View::Native,
			r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
			vec![RegValue { name: "n".into(), data: RegData::Dword(1) }, RegValue { name: "b".into(), data: RegData::Binary(vec![1]) }, sz("real", "C:\\x.exe")],
		);
		let List = W.collect();
		assert_eq!(List.len(), 1);
		assert_eq!(List[0].ordinal, 1);

	}

	#[test]
	fn startup_approved_decides_per_source_and_name_case_insensitively() {

		let mut W = World::new(&[r"C:\a.exe", r"C:\b.exe", r"C:\c.exe", r"C:\d.exe", r"C:\e.exe"]);
		W.reg.put(
			Hive::CurrentUser,
			View::Native,
			r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
			vec![sz("Off", r"C:\a.exe"), sz("On", r"C:\b.exe"), sz("Absent", r"C:\c.exe"), sz("Odd", r"C:\d.exe"), sz("WrongKind", r"C:\e.exe")],
		);
		W.reg.put(
			Hive::CurrentUser,
			View::Native,
			&format!(r"{APPROVED}\Run"),
			vec![
				bin("OFF", 3, 77),
				bin("on", 2, 0),
				bin("Odd", 5, 0),
				RegValue { name: "WrongKind".into(), data: RegData::Dword(3) },
			],
		);
		W.reg.put(Hive::LocalMachine, View::Native, &format!(r"{APPROVED}\Run32"), vec![bin("Absent", 3, 1)]);
		let List = W.collect();
		assert_eq!(List[0].approval, Approval::Disabled { since: Some(77) });
		assert_eq!(List[1].approval, Approval::Enabled { changed: None });
		assert_eq!(List[2].approval, Approval::NoRecord);
		assert_eq!(List[3].approval, Approval::Unknown);
		assert_eq!(List[4].approval, Approval::Unknown, "a value of another kind is not a layout we know");
		assert!(List[0].disabled() && !List[0].enabled());
		assert!(List[2].enabled());
		assert!(List[3].approval_unknown() && !List[3].enabled() && !List[3].disabled());

	}

	#[test]
	fn the_32_bit_run_key_uses_run32_and_hklm_is_overlaid_by_hkcu() {

		let mut W = World::new(&[r"C:\a.exe", r"C:\b.exe"]);
		W.reg.put(Hive::LocalMachine, View::Wow32, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("W", r"C:\a.exe")]);
		W.reg.put(Hive::LocalMachine, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("N", r"C:\b.exe")]);
		W.reg.put(Hive::LocalMachine, View::Native, &format!(r"{APPROVED}\Run32"), vec![bin("W", 3, 5)]);
		W.reg.put(Hive::LocalMachine, View::Native, &format!(r"{APPROVED}\Run"), vec![bin("N", 6, 0)]);
		W.reg.put(Hive::CurrentUser, View::Native, &format!(r"{APPROVED}\Run"), vec![bin("N", 3, 9), bin("W", 3, 9)]);
		let List = W.collect();
		let N = List.iter().find(|E| E.name == "N").unwrap();
		let Wow = List.iter().find(|E| E.name == "W").unwrap();
		assert_eq!(N.approval, Approval::Disabled { since: Some(9) });
		assert_eq!(Wow.approval, Approval::Disabled { since: Some(5) });

	}

	#[test]
	fn policy_and_runonce_entries_have_no_approval_and_runonce_names_carry_their_flags() {

		let mut W = World::new(&[r"C:\a.exe"]);
		W.reg.put(Hive::LocalMachine, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run", vec![sz("P", r"C:\a.exe")]);
		W.reg.put(Hive::CurrentUser, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce", vec![sz("!*job", r"C:\a.exe"), sz("plain", r"C:\a.exe")]);
		let List = W.collect();
		assert_eq!(List[0].approval, Approval::NotApplicable);
		assert_eq!(List[0].runonce, None);
		assert_eq!(List[1].name, "!*job", "the stored name is kept for deleting the value later");
		let F = List[1].runonce.unwrap();
		assert!(F.delete_after && F.run_in_safe_mode);
		assert_eq!(List[2].runonce, Some(Default::default()));
		assert!(List[0].enabled());

	}

	#[test]
	fn startup_folder_files_hidden_ones_and_desktop_ini_are_left_out() {

		let mut W = World::new(&[r"C:\Startup\prog.exe"]);
		W.folders.user = Some(vec![
			file("prog.exe"),
			FolderFile { name: "hidden.exe".into(), path: r"C:\Startup\hidden.exe".into(), hidden: true },
			file("desktop.ini"),
			file("Desktop.INI"),
			file("notes.bat"),
		]);
		W.reg.put(Hive::CurrentUser, View::Native, &format!(r"{APPROVED}\StartupFolder"), vec![bin("NOTES.BAT", 3, 1)]);
		let List = W.collect();
		let Names: Vec<&str> = List.iter().map(|E| E.name.as_str()).collect();
		assert_eq!(Names, vec!["notes.bat", "prog.exe"]);
		assert!(List[0].disabled());
		assert_eq!(List[0].presence, Presence::Found);
		assert_eq!(List[0].running, Running::NotChecked, "a .bat has no image of its own");
		assert_eq!(List[1].file_path.as_deref(), Some(r"C:\Startup\prog.exe"));

	}

	#[test]
	fn common_folder_entries_let_hkcu_override_hklm_approval() {

		let mut W = World::new(&[]);
		W.folders.common = Some(vec![file("c.lnk")]);
		W.shortcuts.by_path.insert(r"C:\Startup\c.lnk".into(), ShortcutData { target: r"C:\x.exe".into(), args: String::new(), working_dir: String::new(), show: 1, run_as_admin: false });
		W.reg.put(Hive::LocalMachine, View::Native, &format!(r"{APPROVED}\StartupFolder"), vec![bin("c.lnk", 3, 4)]);
		W.reg.put(Hive::CurrentUser, View::Native, &format!(r"{APPROVED}\StartupFolder"), vec![bin("c.lnk", 2, 0)]);
		assert_eq!(W.collect()[0].approval, Approval::Enabled { changed: None });

	}

	#[test]
	fn hkcu_disabled_overrides_hklm_norecord_and_enabled_for_machine_sources() {

		let mut W = World::new(&[r"C:\a.exe", r"C:\b.exe", r"C:\c.exe", r"C:\d.exe", r"C:\e.exe"]);
		W.reg.put(
			Hive::LocalMachine,
			View::Native,
			r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
			vec![sz("NoHklmKey", r"C:\a.exe"), sz("HklmEnabled", r"C:\b.exe"), sz("UnknownOverride", r"C:\e.exe")],
		);
		W.reg.put(
			Hive::LocalMachine,
			View::Wow32,
			r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
			vec![sz("W32Enabled", r"C:\c.exe"), sz("W32NoRec", r"C:\d.exe")],
		);
		W.folders.common = Some(vec![file("common.lnk")]);
		W.shortcuts.by_path.insert(
			r"C:\Startup\common.lnk".into(),
			ShortcutData { target: r"C:\a.exe".into(), args: String::new(), working_dir: String::new(), show: 1, run_as_admin: false },
		);

		W.reg.put(
			Hive::LocalMachine,
			View::Native,
			&format!(r"{APPROVED}\Run"),
			vec![bin("HklmEnabled", 6, 0), bin("UnknownOverride", 3, 1)],
		);
		W.reg.put(
			Hive::LocalMachine,
			View::Native,
			&format!(r"{APPROVED}\Run32"),
			vec![bin("W32Enabled", 2, 0)],
		);

		W.reg.put(
			Hive::CurrentUser,
			View::Native,
			&format!(r"{APPROVED}\Run"),
			vec![
				bin("NoHklmKey", 3, 10),
				bin("HklmEnabled", 3, 20),
				RegValue { name: "UnknownOverride".into(), data: RegData::Dword(2) },
			],
		);
		W.reg.put(
			Hive::CurrentUser,
			View::Native,
			&format!(r"{APPROVED}\Run32"),
			vec![bin("W32Enabled", 3, 30), bin("W32NoRec", 3, 31)],
		);
		W.reg.put(
			Hive::CurrentUser,
			View::Native,
			&format!(r"{APPROVED}\StartupFolder"),
			vec![bin("COMMON.LNK", 3, 40)],
		);

		let List = W.collect();
		let Find = |Src: Source, Name: &str| List.iter().find(|E| E.source == Src && E.name == Name).unwrap().approval;
		assert_eq!(Find(Source::RunMachine, "NoHklmKey"), Approval::Disabled { since: Some(10) });
		assert_eq!(Find(Source::RunMachine, "HklmEnabled"), Approval::Disabled { since: Some(20) });
		assert_eq!(Find(Source::RunMachine, "UnknownOverride"), Approval::Unknown);
		assert_eq!(Find(Source::RunMachine32, "W32Enabled"), Approval::Disabled { since: Some(30) });
		assert_eq!(Find(Source::RunMachine32, "W32NoRec"), Approval::Disabled { since: Some(31) });
		assert_eq!(Find(Source::StartupFolderCommon, "common.lnk"), Approval::Disabled { since: Some(40) });

	}

	#[test]
	fn hklm_approval_applies_when_hkcu_has_no_record_or_key_is_absent() {

		let mut W = World::new(&[r"C:\a.exe", r"C:\b.exe", r"C:\c.exe"]);
		W.reg.put(Hive::LocalMachine, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("M", r"C:\a.exe")]);
		W.reg.put(Hive::LocalMachine, View::Wow32, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("W", r"C:\b.exe")]);
		W.folders.common = Some(vec![file("c.lnk")]);
		W.shortcuts.by_path.insert(
			r"C:\Startup\c.lnk".into(),
			ShortcutData { target: r"C:\c.exe".into(), args: String::new(), working_dir: String::new(), show: 1, run_as_admin: false },
		);

		W.reg.put(Hive::LocalMachine, View::Native, &format!(r"{APPROVED}\Run"), vec![bin("M", 3, 11)]);
		W.reg.put(Hive::LocalMachine, View::Native, &format!(r"{APPROVED}\Run32"), vec![bin("W", 3, 12)]);
		W.reg.put(Hive::LocalMachine, View::Native, &format!(r"{APPROVED}\StartupFolder"), vec![bin("c.lnk", 3, 13)]);
		W.reg.put(Hive::CurrentUser, View::Native, &format!(r"{APPROVED}\Run"), vec![bin("Other", 2, 0)]);

		W.reg.put(Hive::CurrentUser, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("M", r"C:\a.exe")]);
		W.folders.user = Some(vec![file("c.lnk")]);
		W.shortcuts.by_path.insert(
			r"C:\Startup\c.lnk".into(),
			ShortcutData { target: r"C:\c.exe".into(), args: String::new(), working_dir: String::new(), show: 1, run_as_admin: false },
		);

		let List = W.collect();
		let Find = |Src: Source, Name: &str| List.iter().find(|E| E.source == Src && E.name == Name).unwrap().approval;
		assert_eq!(Find(Source::RunMachine, "M"), Approval::Disabled { since: Some(11) });
		assert_eq!(Find(Source::RunMachine32, "W"), Approval::Disabled { since: Some(12) });
		assert_eq!(Find(Source::StartupFolderCommon, "c.lnk"), Approval::Disabled { since: Some(13) });
		assert_eq!(Find(Source::RunUser, "M"), Approval::NoRecord);
		assert_eq!(Find(Source::StartupFolderUser, "c.lnk"), Approval::NoRecord);

	}

	#[test]
	fn a_shortcut_is_resolved_on_target_arguments_working_folder_and_show_command() {

		let mut W = World::new(&[r"C:\Program Files\App\app.exe"]);
		W.folders.user = Some(vec![file("App.lnk")]);
		W.shortcuts.by_path.insert(
			r"C:\Startup\App.lnk".into(),
			ShortcutData {
				target: r"%ProgramFiles%\App\app.exe".into(),
				args: "--tray %APPDATA%".into(),
				working_dir: r"%ProgramFiles%\App".into(),
				show: 7,
				run_as_admin: false,
			},
		);
		W.processes.0 = vec![r"C:\Program Files\App\app.exe".into()];
		let E = &W.collect()[0];
		assert_eq!(E.shortcut, ShortcutState::Resolved);
		assert_eq!(E.program, r"C:\Program Files\App\app.exe");
		assert_eq!(E.args, r"--tray C:\Users\u\AppData\Roaming");
		assert_eq!(E.working_dir, r"C:\Program Files\App");
		assert_eq!(E.show, Some(7));
		assert_eq!((E.presence, E.running), (Presence::Found, Running::Yes));
		assert_eq!(E.file_path.as_deref(), Some(r"C:\Startup\App.lnk"), "it is the shortcut that is opened to start it");
		assert_eq!(E.command, r#""C:\Program Files\App\app.exe" --tray C:\Users\u\AppData\Roaming"#);

	}

	#[test]
	fn a_shortcut_that_cannot_be_resolved_is_marked_and_its_program_is_unknown() {

		let mut W = World::new(&[]);
		W.folders.user = Some(vec![file("Broken.lnk")]);
		let E = &W.collect()[0];
		assert_eq!(E.shortcut, ShortcutState::Unreadable);
		assert_eq!(E.presence, Presence::Unknown);
		assert_eq!(E.running, Running::NotChecked);
		assert_eq!(E.program, "");
		assert!(E.file_path.is_some());

	}

	#[test]
	fn a_shortcut_to_a_missing_file_and_one_to_a_non_file_target() {

		let mut W = World::new(&[]);
		W.folders.user = Some(vec![file("Gone.lnk"), file("Uwp.lnk")]);
		W.shortcuts.by_path.insert(r"C:\Startup\Gone.lnk".into(), ShortcutData { target: r"C:\Gone\g.exe".into(), args: "-x".into(), working_dir: String::new(), show: 1, run_as_admin: false });
		W.shortcuts.by_path.insert(r"C:\Startup\Uwp.lnk".into(), ShortcutData { target: String::new(), args: String::new(), working_dir: String::new(), show: 1, run_as_admin: false });
		let List = W.collect();
		assert_eq!(List[0].presence, Presence::Missing);
		assert_eq!(List[1].presence, Presence::Unknown);
		assert_eq!(List[1].shortcut, ShortcutState::Resolved);

	}

	#[test]
	fn a_shortcut_to_a_folder_is_not_a_missing_program() {

		let mut W = World::new(&[]);
		W.files.dirs.insert(path_key(r"C:\Some\Folder"));
		W.folders.user = Some(vec![file("Dir.lnk")]);
		W.shortcuts.by_path.insert(r"C:\Startup\Dir.lnk".into(), ShortcutData { target: r"C:\Some\Folder".into(), args: String::new(), working_dir: String::new(), show: 1, run_as_admin: false });
		assert_eq!(W.collect()[0].presence, Presence::Found);

	}

	#[test]
	fn generic_hosts_and_broken_commands_are_not_checked_for_running() {

		let Rd = r"C:\WINDOWS\system32\rundll32.exe";
		let mut W = World::new(&[Rd]);
		W.reg.put(Hive::LocalMachine, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("Rd", &format!("{Rd} shell32.dll,Foo")), sz("None", ""), sz("Quotes", "\"\"")]);
		W.processes.0 = vec![Rd.into()];
		let List = W.collect();
		assert_eq!((List[0].presence, List[0].running), (Presence::Found, Running::NotChecked));
		for E in &List[1..] {
			assert_eq!((E.program.as_str(), E.presence, E.running), ("", Presence::Missing, Running::NotChecked));
		}

	}

	#[test]
	fn hostile_strings_do_not_break_the_list() {

		let mut W = World::new(&[]);
		let Long = "x".repeat(200_000);
		W.reg.put(
			Hive::CurrentUser,
			View::Native,
			r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
			vec![
				sz("a\0hidden", "C:\\a.exe\0 --evil"),
				sz(&Long, &Long),
				sz("spaces", &" ".repeat(50_000)),
				sz("quote", "\""),
				expand_sz("percent", "%%%%"),
			],
		);
		let List = W.collect();
		assert_eq!(List.len(), 5);
		assert_eq!(List[0].name, "a");
		assert_eq!(List[0].program, r"C:\a.exe");
		assert_eq!(List[0].args, "");
		assert_eq!(List[1].program, "", "too long for CreateProcess: no program");
		assert_eq!(List[2].program, "");
		assert_eq!(List[3].program, "");
		assert_eq!(List[4].presence, Presence::Missing);

	}

	#[test]
	fn a_shortcut_that_asks_for_administrator_carries_the_flag() {

		let mut W = World::new(&[r"C:\Tools\t.exe"]);
		W.folders.user = Some(vec![file("Admin.lnk"), file("Plain.lnk")]);
		let Mk = |Admin| ShortcutData { target: r"C:\Tools\t.exe".into(), args: String::new(), working_dir: String::new(), show: 1, run_as_admin: Admin };
		W.shortcuts.by_path.insert(r"C:\Startup\Admin.lnk".into(), Mk(true));
		W.shortcuts.by_path.insert(r"C:\Startup\Plain.lnk".into(), Mk(false));
		let List = W.collect();
		assert!(List[0].run_as_admin && !List[1].run_as_admin);
		W.reg.put(Hive::CurrentUser, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("r", r"C:\Tools\t.exe")]);
		assert!(W.collect().iter().filter(|e| e.source == Source::RunUser).all(|e| !e.run_as_admin));

	}

	#[test]
	fn a_process_whose_path_cannot_be_read_makes_the_same_file_name_a_maybe() {

		let mut W = World::new(&[r"C:\Apps\elev.exe", r"C:\Apps\other.exe", r"C:\Apps\seen.exe"]);
		W.reg.put(Hive::CurrentUser, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("elev", r"C:\Apps\elev.exe"), sz("other", r"C:\Apps\other.exe"), sz("seen", r"C:\Apps\seen.exe")]);
		W.processes.0 = vec![r"C:\Apps\seen.exe".into()];
		W.processes.1 = vec!["ELEV.exe".into()];
		let List = W.collect();
		assert_eq!(List[0].running, Running::Maybe);
		assert_eq!(List[1].running, Running::No);
		assert_eq!(List[2].running, Running::Yes);
		assert!(List[0].probably_running() && !List[0].already_running());
		assert!(!List[1].probably_running());

	}

	#[test]
	fn an_unreadable_process_name_says_nothing_about_a_generic_host() {

		let Rd = r"C:\WINDOWS\system32\rundll32.exe";
		let mut W = World::new(&[Rd]);
		W.reg.put(Hive::LocalMachine, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("Rd", &format!("{Rd} x.dll,Go"))]);
		W.processes.1 = vec!["rundll32.exe".into()];
		assert_eq!(W.collect()[0].running, Running::NotChecked);

	}

	#[test]
	fn a_runonce_value_whose_name_holds_a_nul_is_not_listed_so_it_is_never_deleted_by_the_wrong_name() {

		let mut W = World::new(&[r"C:\a.exe", r"C:\b.exe"]);
		W.reg.put(Hive::CurrentUser, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce", vec![sz("job\0x", r"C:\a.exe"), sz("job", r"C:\b.exe")]);
		let List = W.collect();
		assert_eq!(List.len(), 1);
		assert_eq!((List[0].name.as_str(), List[0].program.as_str(), List[0].ordinal), ("job", r"C:\b.exe", 1));

	}

	#[test]
	fn only_a_real_variable_pair_counts_as_one() {

		assert!(has_variable(r"%ProgramFiles%\x.exe"));
		assert!(has_variable(r"C:\x.exe -d %APPDATA%"));
		assert!(!has_variable(r"C:\a.exe -p 50% -q 20%"), "percent signs around white space are arguments");
		assert!(!has_variable("100%"));
		assert!(!has_variable("%%"));
		assert!(!has_variable(""));
		assert!(has_variable("a%b%c %d"));
		let mut W = World::new(&[]);
		W.reg.put(Hive::CurrentUser, View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", vec![sz("p", r"C:\Gone\a.exe -p 50% -q 20%")]);
		assert_eq!(W.collect()[0].presence, Presence::Missing);

	}

	#[test]
	fn an_empty_machine_gives_an_empty_list() {
		assert!(World::new(&[]).collect().is_empty());
	}

	#[test]
	fn counts_per_source_cover_every_source_and_match_the_entries() {

		let mut W = World::new(&[r"C:\a.exe", r"C:\b.exe", r"C:\c.exe"]);
		W.reg.put(
			Hive::CurrentUser,
			View::Native,
			r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
			vec![sz("A", r"C:\a.exe"), sz("B", r"C:\b.exe"), sz("C", r"C:\c.exe"), sz("D", r"C:\gone.exe"), sz("E", r"C:\a.exe")],
		);
		W.reg.put(Hive::CurrentUser, View::Native, &format!(r"{APPROVED}\Run"), vec![bin("B", 3, 1), bin("C", 9, 0)]);
		W.processes.0 = vec![r"C:\a.exe".into()];
		let Counts = super::super::model::counts_by_source(&W.collect());
		assert_eq!(Counts.len(), Source::ALL.len());
		let User = Counts.iter().find(|(S, _)| *S == Source::RunUser).unwrap().1;
		assert_eq!(User.total, 5);
		assert_eq!(User.enabled, 3, "A, D and E have no record");
		assert_eq!(User.disabled, 1);
		assert_eq!(User.approval_unknown, 1);
		assert_eq!(User.missing_program, 1);
		assert_eq!(User.already_running, 2);
		assert_eq!(Counts.iter().map(|(_, c)| c.total).sum::<usize>(), 5);

	}
}

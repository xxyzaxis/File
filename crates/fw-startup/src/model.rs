#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Hive {
	CurrentUser,
	LocalMachine,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum View {
	Native,
	Wow32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegData {
	Sz(String),
	ExpandSz(String),
	Binary(Vec<u8>),
	Dword(u32),
	Other(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegValue {
	pub name: String,
	pub data: RegData,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Source {
	PolicyRunMachine,
	PolicyRunMachine32,
	PolicyRunUser,
	RunMachine,
	RunMachine32,
	RunUser,
	RunOnceMachine,
	RunOnceMachine32,
	RunOnceUser,
	StartupFolderUser,
	StartupFolderCommon,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SourceKind {
	Run,
	RunOnce,
	Folder,
}

const APPROVED_BASE: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

impl Source {
	pub const ALL: [Source; 11] = [
		Source::PolicyRunMachine,
		Source::PolicyRunMachine32,
		Source::PolicyRunUser,
		Source::RunMachine,
		Source::RunMachine32,
		Source::RunUser,
		Source::RunOnceMachine,
		Source::RunOnceMachine32,
		Source::RunOnceUser,
		Source::StartupFolderUser,
		Source::StartupFolderCommon,
	];

	pub fn label(self) -> &'static str {
		match self {
			Source::PolicyRunMachine => "HKLM Policies Run",
			Source::PolicyRunMachine32 => "HKLM Policies Run (32-bit)",
			Source::PolicyRunUser => "HKCU Policies Run",
			Source::RunMachine => "HKLM Run",
			Source::RunMachine32 => "HKLM Run (32-bit)",
			Source::RunUser => "HKCU Run",
			Source::RunOnceMachine => "HKLM RunOnce",
			Source::RunOnceMachine32 => "HKLM RunOnce (32-bit)",
			Source::RunOnceUser => "HKCU RunOnce",
			Source::StartupFolderUser => "Startup folder (user)",
			Source::StartupFolderCommon => "Startup folder (common)",
		}
	}

	pub fn kind(self) -> SourceKind {
		match self {
			Source::PolicyRunMachine | Source::PolicyRunMachine32 | Source::PolicyRunUser | Source::RunMachine | Source::RunMachine32 | Source::RunUser => {
				SourceKind::Run
			}
			Source::RunOnceMachine | Source::RunOnceMachine32 | Source::RunOnceUser => SourceKind::RunOnce,
			Source::StartupFolderUser | Source::StartupFolderCommon => SourceKind::Folder,
		}
	}

	pub fn hive(self) -> Hive {
		match self {
			Source::PolicyRunUser | Source::RunUser | Source::RunOnceUser | Source::StartupFolderUser => Hive::CurrentUser,
			_ => Hive::LocalMachine,
		}
	}

	pub fn is_machine_wide(self) -> bool {
		self.hive() == Hive::LocalMachine
	}

	pub fn registry_key(self) -> Option<(Hive, View, &'static str)> {

		let (View, Path) = match self {
			Source::PolicyRunMachine => (View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run"),
			Source::PolicyRunMachine32 => (View::Wow32, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run"),
			Source::PolicyRunUser => (View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run"),
			Source::RunMachine | Source::RunUser => (View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run"),
			Source::RunMachine32 => (View::Wow32, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run"),
			Source::RunOnceMachine | Source::RunOnceUser => (View::Native, r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce"),
			Source::RunOnceMachine32 => (View::Wow32, r"SOFTWARE\Microsoft\Windows\CurrentVersion\RunOnce"),
			Source::StartupFolderUser | Source::StartupFolderCommon => return None,
		};
		Some((self.hive(), View, Path))

	}

	pub fn approval_subkey(self) -> Option<&'static str> {
		match self {
			Source::RunMachine | Source::RunUser => Some("Run"),
			Source::RunMachine32 => Some("Run32"),
			Source::StartupFolderUser | Source::StartupFolderCommon => Some("StartupFolder"),
			_ => None,
		}
	}

	pub fn user_approval_key(self) -> Option<String> {
		self.approval_subkey().map(|Sub| format!(r"{APPROVED_BASE}\{Sub}"))
	}

	pub fn approval_key(self) -> Option<(Hive, String)> {
		self.approval_subkey().map(|Sub| (self.hive(), format!(r"{APPROVED_BASE}\{Sub}")))
	}
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Approval {
	NotApplicable,
	NoRecord,
	Enabled { changed: Option<u64> },
	Disabled { since: Option<u64> },
	Unknown,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub struct RunOnceFlags {
	pub delete_after: bool,
	pub run_in_safe_mode: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Presence {
	Found,
	Missing,
	Unknown,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Running {
	Yes,
	No,
	Maybe,
	NotChecked,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ShortcutState {
	NotShortcut,
	Resolved,
	Unreadable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupEntry {
	pub source: Source,
	pub ordinal: usize,
	pub name: String,
	pub command: String,
	pub expanded: String,
	pub program: String,
	pub args: String,
	pub working_dir: String,
	pub show: Option<i32>,
	pub file_path: Option<String>,
	pub runonce: Option<RunOnceFlags>,
	pub shortcut: ShortcutState,
	pub run_as_admin: bool,
	pub approval: Approval,
	pub presence: Presence,
	pub running: Running,
}

impl StartupEntry {
	pub fn enabled(&self) -> bool {
		matches!(self.approval, Approval::NotApplicable | Approval::NoRecord | Approval::Enabled { .. })
	}
	pub fn disabled(&self) -> bool {
		matches!(self.approval, Approval::Disabled { .. })
	}
	pub fn approval_unknown(&self) -> bool {
		self.approval == Approval::Unknown
	}
	pub fn missing(&self) -> bool {
		self.presence == Presence::Missing
	}
	pub fn already_running(&self) -> bool {
		self.running == Running::Yes
	}
	pub fn probably_running(&self) -> bool {
		matches!(self.running, Running::Yes | Running::Maybe)
	}
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
	pub total: usize,
	pub enabled: usize,
	pub disabled: usize,
	pub approval_unknown: usize,
	pub missing_program: usize,
	pub already_running: usize,
}

pub fn counts_by_source(Entries: &[StartupEntry]) -> Vec<(Source, Counts)> {
	Source::ALL
		.iter()
		.map(|&S| {
			let mut C = Counts::default();
			for E in Entries.iter().filter(|E| E.source == S) {
				C.total += 1;
				C.enabled += usize::from(E.enabled());
				C.disabled += usize::from(E.disabled());
				C.approval_unknown += usize::from(E.approval_unknown());
				C.missing_program += usize::from(E.missing());
				C.already_running += usize::from(E.already_running());
			}
			(S, C)
		})
		.collect()
}

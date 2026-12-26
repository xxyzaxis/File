use std::path::PathBuf;

use fw_win::dock::{DockApp, IconSource};
use fw_win::jumplists::{AppKey, JumpItem, JumpTarget, Which};

use crate::t;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpApp {
	pub key: String,
	pub name: String,
	pub pinned: bool,
	pub aumid: Option<String>,
	pub exe: Option<PathBuf>,
}

impl JumpApp {
	pub fn of(App: &DockApp) -> JumpApp {

		let (Aumid, Exe) = fw_win::dock::model::jump_identity(App);
		JumpApp { key: App.key.clone(), name: App.name.clone(), pinned: App.pinned, aumid: Aumid, exe: Exe }

	}
}

pub fn display_name(App: &JumpApp) -> Option<String> {

	if App.pinned {
		return None;
	}
	let Known = fw_win::dock::launch::known_names(fw_win::dock::launch::packaged_id(App.aumid.as_deref()), App.exe.as_deref());
	better_name(App, &Known)

}

fn better_name(App: &JumpApp, Known: &fw_win::dock::launch::KnownNames) -> Option<String> {
	fw_win::dock::appmenu::better_name(App.pinned, &App.name, Known.display.as_deref(), Known.description.as_deref())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action(pub String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
	pub title: String,
	pub icon: Option<IconSource>,
	pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
	pub title: Option<String>,
	pub entries: Vec<Entry>,
}

pub fn sections(App: &JumpApp) -> Vec<Section> {

	let Key = app_key(App);
	if Key.is_empty() {
		return Vec::new();
	}
	let List = fw_win::jumplists::read(&Key, 10usize);
	let mut Out: Vec<Section> = Vec::new();
	let mut Push = |Title: String, Items: &[JumpItem]| {
		let mut Title = Some(Title);
		for Group in Items.split(|I| matches!(I.target, JumpTarget::Separator)) {
			let Entries: Vec<Entry> = Group.iter().filter_map(|I| Some(Entry { title: I.title.clone(), icon: I.icon.clone(), action: encode(&I.target)? })).collect();
			if !Entries.is_empty() {
				Out.push(Section { title: Title.take(), entries: Entries });
			}
		}
	};
	Push(t!("Sabitlenenler").to_string(), &List.pinned);
	for c in &List.custom {
		Push(c.name.clone(), &c.items);
	}
	let Automatic = if List.which == Which::Frequent { t!("Sık kullanılanlar") } else { t!("Son kullanılanlar") };
	Push(Automatic.to_string(), List.automatic());
	Push(t!("Görevler").to_string(), &List.tasks);
	Out

}

const SEP: char = '\u{1f}';

fn app_key(App: &JumpApp) -> AppKey {

	let Key = App.key.trim();
	let IsPath = Key.contains('\\') || Key.contains('/');
	let Aumid = App.aumid.clone().or_else(|| (!Key.is_empty() && !IsPath && !Key.starts_with("pid:")).then(|| Key.to_string()));
	let Exe = App.exe.clone().or_else(|| IsPath.then(|| PathBuf::from(Key)));
	AppKey { aumid: Aumid, exe: Exe }

}

fn encode(T: &JumpTarget) -> Option<Action> {

	let Path = |P: &std::path::Path| P.to_string_lossy().into_owned();
	match T {
		JumpTarget::File(P) => Some(Action(format!("file{SEP}{}", Path(P)))),
		JumpTarget::Link { program: Program, arguments: Arguments, working_dir: WorkingDir, aumid: Aumid } => Some(Action(
			["link", &Path(Program), Arguments, &WorkingDir.as_deref().map(Path).unwrap_or_default(), Aumid.as_deref().unwrap_or_default()].join(&SEP.to_string()),
		)),
		JumpTarget::Separator => None,
	}

}

fn decode(A: &Action) -> Option<JumpTarget> {

	let Parts: Vec<&str> = A.0.split(SEP).collect();
	let some = |S: &str| (!S.is_empty()).then(|| S.to_string());
	match Parts.as_slice() {
		["file", P] if !P.is_empty() => Some(JumpTarget::File(PathBuf::from(P))),
		["link", Program, Arguments, Dir, Aumid] if !Program.is_empty() || !Aumid.is_empty() => {
			Some(JumpTarget::Link { program: PathBuf::from(Program), arguments: Arguments.to_string(), working_dir: some(Dir).map(PathBuf::from), aumid: some(Aumid) })
		}
		_ => None,
	}

}

pub fn run(_app: &JumpApp, action: &Action) -> anyhow::Result<()> {

	let Target = decode(action).ok_or_else(|| anyhow::anyhow!("not an entry of a jump list"))?;
	fw_win::jumplists::open(&JumpItem { title: String::new(), icon: None, target: Target })

}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_win::dock::Launch;

	fn app(Key: &str, launch: Option<Launch>, Icon: IconSource) -> DockApp {
		DockApp { key: Key.into(), name: "x".into(), pinned: true, launch, icon: Icon, windows: vec![], active: false }
	}

	#[test]
	fn a_packaged_app_is_found_by_its_package_id_and_a_classic_one_by_its_program() {

		let P = JumpApp::of(&app("microsoft.paint_8wekyb3d8bbwe!app", Some(Launch::Packaged("Microsoft.Paint_8wekyb3d8bbwe!App".into())), IconSource::Packaged("x".into())));
		assert_eq!(P.aumid.as_deref(), Some("Microsoft.Paint_8wekyb3d8bbwe!App"));
		assert_eq!(P.exe, None);
		let c = JumpApp::of(&app(r"c:\a\code.exe", Some(Launch::Exe { path: PathBuf::from(r"C:\a\Code.exe"), args: String::new() }), IconSource::File(PathBuf::from(r"C:\a\Code.exe"))));
		assert_eq!(c.aumid, None);
		assert_eq!(c.exe, Some(PathBuf::from(r"C:\a\Code.exe")));

	}

	#[test]
	fn a_pinned_shortcut_app_still_gives_its_program_when_the_icon_names_it() {

		let A = JumpApp::of(&app("k", Some(Launch::Link(PathBuf::from(r"C:\pins\X.lnk"))), IconSource::File(PathBuf::from(r"C:\a\x.exe"))));
		assert_eq!(A.exe, Some(PathBuf::from(r"C:\a\x.exe")));
		let none = JumpApp::of(&app("k", Some(Launch::Link(PathBuf::from(r"C:\pins\X.lnk"))), IconSource::Window(5)));
		assert_eq!(none.exe, None);

	}

	#[test]
	fn an_app_with_nothing_to_go_by_has_no_jump_list_and_a_strange_action_runs_nothing() {

		let A = JumpApp { key: "pid:42".into(), name: "x".into(), pinned: false, aumid: None, exe: None };
		assert!(app_key(&A).is_empty());
		assert!(sections(&A).is_empty());
		assert!(run(&A, &Action("anything".into())).is_err());
		assert!(run(&A, &Action(String::new())).is_err());

	}

	#[test]
	fn the_dock_s_key_becomes_the_reader_s_identity() {

		let K = app_key(&JumpApp { key: "microsoft.visualstudiocode".into(), name: "x".into(), pinned: false, aumid: None, exe: Some(PathBuf::from(r"C:\a\Code.exe")) });
		assert_eq!((K.aumid.as_deref(), K.exe), (Some("microsoft.visualstudiocode"), Some(PathBuf::from(r"C:\a\Code.exe"))));
		let K = app_key(&JumpApp { key: r"c:\a\code.exe".into(), name: "x".into(), pinned: false, aumid: None, exe: Some(PathBuf::from(r"C:\a\Code.exe")) });
		assert_eq!((K.aumid, K.exe), (None, Some(PathBuf::from(r"C:\a\Code.exe"))));
		let K = app_key(&JumpApp { key: r"c:\a\code.exe".into(), name: "x".into(), pinned: false, aumid: None, exe: None });
		assert_eq!(K.exe, Some(PathBuf::from(r"c:\a\code.exe")));
		let K = app_key(&JumpApp { key: "microsoft.paint_8wekyb3d8bbwe!app".into(), name: "x".into(), pinned: false, aumid: Some("Microsoft.Paint_8wekyb3d8bbwe!App".into()), exe: None });
		assert_eq!(K.aumid.as_deref(), Some("Microsoft.Paint_8wekyb3d8bbwe!App"));

	}

	fn named(Name: &str, Pinned: bool) -> JumpApp {
		JumpApp { key: "k".into(), name: Name.into(), pinned: Pinned, aumid: None, exe: None }
	}

	#[test]
	fn a_running_app_nobody_pinned_gets_the_name_the_shell_shows_and_a_pinned_one_keeps_its_own() {

		use fw_win::dock::launch::KnownNames;
		let Known = KnownNames { display: Some("Terminal".into()), description: Some("Windows Terminal".into()) };
		assert_eq!(better_name(&named("WindowsTerminal", false), &Known).as_deref(), Some("Terminal"));
		assert_eq!(better_name(&named("WindowsTerminal", true), &Known), None, "a pin's name stays");
		assert_eq!(better_name(&named("Code", false), &KnownNames::default()), None);
		assert_eq!(better_name(&named("Terminal", false), &Known), None, "already the name: nothing to change");
		let Described = KnownNames { display: None, description: Some("Visual Studio Code".into()) };
		assert_eq!(better_name(&named("Code", false), &Described).as_deref(), Some("Visual Studio Code"));

	}

	#[test]
	fn a_pinned_app_is_not_even_asked() {
		assert_eq!(display_name(&named("Chrome", true)), None);
	}

	#[test]
	fn the_app_of_a_dock_item_carries_whether_it_is_pinned() {

		let mut A = app("k", None, IconSource::Window(1));
		assert!(JumpApp::of(&A).pinned);
		A.pinned = false;
		assert!(!JumpApp::of(&A).pinned);

	}

	#[test]
	fn an_action_carries_its_whole_target_and_comes_back_the_same() {

		let Targets = [
			JumpTarget::File(PathBuf::from(r"C:\Belgeler\rapor 2026.docx")),
			JumpTarget::Link { program: PathBuf::from(r"C:\a\app.exe"), arguments: "--new-window \"a b\"".into(), working_dir: Some(PathBuf::from(r"C:\a")), aumid: None },
			JumpTarget::Link { program: PathBuf::from(r"C:\a\app.exe"), arguments: String::new(), working_dir: None, aumid: None },
			JumpTarget::Link { program: PathBuf::new(), arguments: "x".into(), working_dir: None, aumid: Some("Pkg_1!App".into()) },
		];
		for T in Targets {
			let A = encode(&T).unwrap();
			assert_eq!(decode(&A), Some(T));
		}
		assert_eq!(encode(&JumpTarget::Separator), None);
		let Sep = SEP.to_string();
		assert_eq!(decode(&Action(["link", "", "args", "", ""].join(&Sep))), None);
		assert_eq!(decode(&Action(["link", "a.exe"].join(&Sep))), None);
		assert_eq!(decode(&Action(["file", ""].join(&Sep))), None);
		assert_eq!(decode(&Action(["run", "a.exe"].join(&Sep))), None);

	}
}

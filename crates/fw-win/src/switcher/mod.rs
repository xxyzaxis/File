pub mod activate;
pub mod chord;
pub mod hook;
pub mod layout;
pub mod mru;
pub mod rules;
pub mod select;
pub mod session;
pub mod source;
pub mod thumbs;
pub mod watch;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::dock::model::{IconSource, looks_packaged};

pub use rules::{Counts, Desktop, Options};
pub use source::{ComRoute, is_shell_window, mark_shell_window, monitor_at_cursor, unmark_shell_window};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitchItem {
	pub hwnd: isize,
	pub title: String,
	pub pid: u32,
	pub exe: Option<PathBuf>,
	pub app_id: Option<String>,
	pub group: String,
	pub minimized: bool,
	pub suspended: bool,
	pub other_desktop: bool,
}

impl SwitchItem {
	pub fn no_live_picture(&self) -> bool {
		self.minimized || self.suspended || self.other_desktop
	}

	pub fn icon_chain(&self) -> Vec<IconSource> {
		self.icon_chain_with(crate::dock::linkicon::start_menu_icon)
	}

	fn icon_chain_with(&self, StartMenuIcon: impl Fn(&Path) -> Option<IconSource>) -> Vec<IconSource> {

		let mut Chain = Vec::new();
		match (&self.app_id, &self.exe) {
			(Some(Id), _) if looks_packaged(Id) => Chain.push(IconSource::Packaged(Id.clone())),
			(_, Some(Exe)) => {
				Chain.extend(StartMenuIcon(Exe));
				Chain.push(IconSource::File(Exe.clone()));
			}
			_ => {}
		}
		Chain.push(IconSource::Window(self.hwnd));
		Chain

	}

	pub fn icon_key(&self, Side: u32) -> String {
		format!("{:?}@{Side}", self.icon_chain().first())
	}

	pub fn icon_key_is_stable(&self) -> bool {
		!matches!(self.icon_chain().first(), Some(IconSource::Window(_)) | None)
	}
}

fn group_of(AppId: &Option<String>, Exe: &Option<PathBuf>, Pid: u32) -> String {
	match (AppId, Exe) {
		(Some(Id), _) => Id.to_lowercase(),
		(None, Some(Exe)) => Exe.to_string_lossy().to_lowercase(),
		(None, None) => format!("pid:{Pid}"),
	}
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Timings {
	pub facts: Duration,
	pub desktops: Duration,
	pub items: Duration,
	pub total: Duration,
}

#[derive(Clone, Debug)]
pub struct Listing {
	pub items: Vec<SwitchItem>,
	pub front_listed: bool,
	pub counts: Counts,
	pub took: Timings,
}

pub fn list(Route: ComRoute, Opts: Options) -> Listing {

	let T0 = Instant::now();
	mru::used(crate::dock::foreground_root());
	let Facts = mru::order(source::gather());
	let TFacts = T0.elapsed();

	let T1 = Instant::now();
	let Desktops: HashMap<isize, Desktop> = source::desktops(rules::needing_desktop(&Facts), Route);
	let TDesktops = T1.elapsed();

	let T2 = Instant::now();
	let (mut Chosen, Counts) = rules::select(&Facts, &Desktops, Opts);
	let FrontListed = rules::promote_foreground(&mut Chosen, &Facts, crate::dock::foreground_root());
	let mut Exes: HashMap<u32, (Option<PathBuf>, Option<String>)> = HashMap::new();
	let Items = Chosen
		.iter()
		.map(|c| {
			let F = &Facts[c.index];
			let Pid = source::app_process(F.hwnd, &F.class, F.pid);
			let (Exe, AppId) = Exes.entry(Pid).or_insert_with(|| (source::exe_of(Pid), crate::dock::identity::process_aumid(Pid))).clone();
			SwitchItem {
				hwnd: F.hwnd,
				title: F.title.clone(),
				pid: Pid,
				group: group_of(&AppId, &Exe, Pid),
				exe: Exe,
				app_id: AppId,
				minimized: F.minimized,
				suspended: c.suspended,
				other_desktop: c.other_desktop,
			}
		})
		.collect();
	let TItems = T2.elapsed();
	Listing { items: Items, front_listed: FrontListed, counts: Counts, took: Timings { facts: TFacts, desktops: TDesktops, items: TItems, total: T0.elapsed() } }

}

#[cfg(test)]
mod tests {
	use super::*;

	fn item(AppId: Option<&str>, Exe: Option<&str>) -> SwitchItem {
		SwitchItem {
			hwnd: 9,
			title: "t".into(),
			pid: 1,
			exe: Exe.map(PathBuf::from),
			app_id: AppId.map(String::from),
			group: String::new(),
			minimized: false,
			suspended: false,
			other_desktop: false,
		}
	}

	#[test]
	fn the_icon_chain_is_the_apps_own_then_its_window() {

		let Plain = item(None, Some(r"C:\x\a.exe"));
		assert_eq!(Plain.icon_chain_with(|_| None), vec![IconSource::File(PathBuf::from(r"C:\x\a.exe")), IconSource::Window(9)]);
		let none = item(None, None);
		assert_eq!(none.icon_chain_with(|_| None), vec![IconSource::Window(9)]);

	}

	#[test]
	fn the_icon_a_start_menu_shortcut_was_given_comes_before_the_programs_own() {

		let Chosen = IconSource::File(PathBuf::from(r"C:\Users\u\AppData\Roaming\ytm-rs\data\icons\official.ico"));
		let App = item(None, Some(r"C:\x\ytm-rs.exe"));
		let Chain = App.icon_chain_with(|P| (P == Path::new(r"C:\x\ytm-rs.exe")).then(|| Chosen.clone()));
		assert_eq!(Chain, vec![Chosen.clone(), IconSource::File(PathBuf::from(r"C:\x\ytm-rs.exe")), IconSource::Window(9)]);
		let Pk = item(Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), Some(r"C:\Program Files\WindowsApps\x\calc.exe"));
		assert_eq!(Pk.icon_chain_with(|_| Some(Chosen.clone()))[0], IconSource::Packaged("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()), "a package keeps its own");

	}

	#[test]
	fn a_packaged_app_asks_for_its_package_not_for_its_program_under_windowsapps() {

		let Pk = item(Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), Some(r"C:\Program Files\WindowsApps\x\calc.exe"));
		assert_eq!(Pk.icon_chain_with(|_| None), vec![IconSource::Packaged("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()), IconSource::Window(9)]);

	}

	#[test]
	fn an_icon_is_kept_by_where_it_comes_from_and_how_big_it_was_drawn() {

		let a = item(None, Some(r"C:\x\a.exe"));
		assert_ne!(a.icon_key(32), a.icon_key(48), "another size is another bitmap");
		assert_eq!(a.icon_key(32), item(None, Some(r"C:\x\a.exe")).icon_key(32));
		assert_ne!(a.icon_key(32), item(None, Some(r"C:\x\b.exe")).icon_key(32));
		assert!(a.icon_key_is_stable());
		let Pk = item(Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), None);
		assert!(Pk.icon_key_is_stable());

	}

	#[test]
	fn an_icon_that_comes_from_a_window_handle_is_not_kept_for_the_next_opening() {

		let W = item(None, None);
		assert!(!W.icon_key_is_stable());
		let Other = SwitchItem { hwnd: 77, ..item(None, None) };
		assert_ne!(W.icon_key(32), Other.icon_key(32));

	}

	#[test]
	fn nothing_in_the_switcher_sends_a_key_or_registers_a_hotkey() {

		let Files = [
			("activate.rs", include_str!("activate.rs")),
			("source.rs", include_str!("source.rs")),
			("thumbs.rs", include_str!("thumbs.rs")),
			("rules.rs", include_str!("rules.rs")),
			("session.rs", include_str!("session.rs")),
			("layout.rs", include_str!("layout.rs")),
			("select.rs", include_str!("select.rs")),
			("chord.rs", include_str!("chord.rs")),
			("hook.rs", include_str!("hook.rs")),
			("watch.rs", include_str!("watch.rs")),
			("mod.rs", include_str!("mod.rs")),
		];
		for (Name, Text) in Files {
			let Code: String =
				Text.split("#[cfg(test)]").next().unwrap_or(Text).lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
			for Call in ["SendInput", "keybd_event", "PostMessageW", "SendMessageW", "SendNotifyMessage", "RegisterHotKey"] {
				assert!(!Code.contains(Call), "{Name} uses {Call}");
			}
		}

	}

	#[test]
	fn groups_are_the_package_then_the_program_case_insensitively() {

		assert_eq!(group_of(&Some("Pkg_abc!App".into()), &Some(PathBuf::from("C:\\A.exe")), 1), "pkg_abc!app");
		assert_eq!(group_of(&None, &Some(PathBuf::from(r"C:\A\Chrome.exe")), 1), r"c:\a\chrome.exe");
		assert_eq!(group_of(&None, &None, 7), "pid:7");

	}

	#[test]
	fn minimized_suspended_and_other_desktop_windows_have_no_live_picture() {

		let mut I = item(None, None);
		assert!(!I.no_live_picture());
		I.minimized = true;
		assert!(I.no_live_picture());
		I.minimized = false;
		I.suspended = true;
		assert!(I.no_live_picture());
		I.suspended = false;
		I.other_desktop = true;
		assert!(I.no_live_picture());

	}

	#[test]
	fn the_real_list_obeys_the_rules() {

		let L = list(ComRoute::CallingThread, Options::default());
		assert_eq!(L.counts.listed, L.items.len());
		assert_eq!(L.counts.minimized, L.items.iter().filter(|I| I.minimized).count());
		let mut Seen = std::collections::HashSet::new();
		for I in &L.items {
			assert!(Seen.insert(I.hwnd), "a window is listed once");
			assert!(I.pid != 0 || !crate::window::exists(I.hwnd));
			assert!(!I.other_desktop, "other desktops are left out by default");
		}

	}
}

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fw_core::addrcmd::{self, Intent};
use fw_win::runcmd::{self, Started};

use crate::shell_address::Open;

use super::*;

struct Asked {
	tab: Entity<FolderView>,
	nth: u32,
	at: Location,
}

impl Asked {
	fn new(Tab: Entity<FolderView>, Cx: &mut App) -> Self {

		let (Nth, At) = Tab.update(Cx, |V, _| {
			V.address_asks = V.address_asks.wrapping_add(1);
			(V.address_asks, V.location().clone())
		});
		Asked { tab: Tab, nth: Nth, at: At }

	}

	fn wanted(&self, Cx: &App) -> bool {

		let V = self.tab.read(Cx);
		still_wanted((self.nth, &self.at), (V.address_asks, V.location()))

	}
}

fn still_wanted(Asked: (u32, &Location), Now: (u32, &Location)) -> bool {
	Asked == Now
}

enum Outcome {
	Go(PathBuf),
	File(PathBuf),
	Shell(Location),
	Neither,
	Started,
	Failed(String),
}

impl Workspace {
	#[cfg(target_os = "linux")]
	pub(super) fn connect_network_place(&mut self, Uri: String, Password: Option<String>, Window: &mut Window, Cx: &mut Context<Self>) {

		let U = Uri.clone();
		let Work = Cx.background_spawn(async move {
			let Limit = Duration::from_secs(30);
			match Password {
				Some(Pw) => fw_win::gvfs::mount_with_password(&U, &Pw, Limit),
				None => fw_win::gvfs::mount(&U, Limit),
			}
		});
		Cx.spawn_in(Window, async move |This, Cx| {
			let Result = Work.await;
			let _ = This.update_in(Cx, |Ws, Window, Cx| match Result {
				Ok(Dir) => {
					Ws.places.update(Cx, |P, Cx| P.refresh(Cx));
					Ws.navigate(Location::Path(Dir), Window, Cx);
				}
				Err(E) if fw_win::gvfs::wants_login(&E) => Ws.ask_network_password(Uri, fw_win::gvfs::login_refused(&E), Window, Cx),
				Err(E) => crate::prompt::notice(crate::t!("Could not connect to the network place"), format!("{E:#}"), Window, Cx),
			});
		})
		.detach();

	}

	#[cfg(target_os = "linux")]
	fn ask_network_password(&mut self, Uri: String, Refused: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		use crate::prompt::{Button, Kind};
		let Msg = if Refused {
			crate::t!("The password was not accepted. Try again.")
		} else {
			crate::t!("This place asks for a password. It is used for this connection only and is not saved. To sign in as another user, put the name in the address: smb://name@server/share")
		};
		let Me = Cx.entity().downgrade();
		crate::prompt::show_secret(
			format!("{} — {}", crate::t!("Parola"), fw_win::gvfs::login_target(&Uri)),
			Some(Msg.to_string()),
			crate::t!("Parola").to_string(),
			vec![
				Button::new(crate::t!("Tamam"), Kind::Primary, move |text, Window, Cx| {
					let pw = text.unwrap_or_default();
					if pw.is_empty() {
						return Err(crate::t!("Parola boş olamaz").to_string());
					}
					let Uri = Uri.clone();
					let _ = Me.update(Cx, |ws, Cx| ws.connect_network_place(Uri, Some(pw), Window, Cx));
					Ok(())
				}),
				Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	#[cfg(target_os = "linux")]
	pub(super) fn disconnect_network_place(&mut self, Dir: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		let D = Dir.clone();
		let Work = Cx.background_spawn(async move { fw_win::gvfs::unmount(&D, Duration::from_secs(30)) });
		Cx.spawn_in(Window, async move |This, Cx| {
			let Result = Work.await;
			let _ = This.update_in(Cx, |Ws, Window, Cx| {
				Ws.places.update(Cx, |P, Cx| P.refresh(Cx));
				match Result {
					Ok(()) => {
						if matches!(Ws.active_tab().read(Cx).location(), Location::Path(P) if P.starts_with(&Dir)) {
							Ws.navigate(Location::Home, Window, Cx);
						}
					}
					Err(E) => crate::prompt::notice(crate::t!("Could not disconnect the network place"), format!("{E:#}"), Window, Cx),
				}
			});
		})
		.detach();

	}

	pub(super) fn enter_address_text(&mut self, Text: String, FromCompletion: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		#[cfg(target_os = "linux")]
		if fw_win::gvfs::is_uri(&Text) {
			self.focus_active(Window, Cx);
			self.connect_network_place(Text.trim().to_string(), None, Window, Cx);
			Cx.notify();
			return;
		}
		let Asked = Asked::new(self.active_tab().clone(), Cx);
		let OpenShell = Asked.tab.read(Cx).shell_address.clone().map(|A| (A, Asked.at.clone()));
		if !FromCompletion && OpenShell.as_ref().is_some_and(|(A, _)| A == Text.trim()) {
			self.navigate(Asked.at, Window, Cx);
			self.focus_active(Window, Cx);
			Cx.notify();
			return;
		}
		if !FromCompletion && self.picker.is_none() && fw_core::addrcmd::is_name_pattern(&Text) {
			self.run_search(Text.trim().to_string(), Window, Cx);
			Cx.notify();
			return;
		}
		let Some(Loc) = parse_location(&Text) else {
			self.focus_active(Window, Cx);
			Cx.notify();
			return;
		};
		if Loc.cloud_address().is_some() {
			#[cfg(windows)]
			if self.picker.is_none() && crate::hyperdrive::enabled() {
				self.navigate(Loc, Window, Cx);
			}
			self.focus_active(Window, Cx);
			Cx.notify();
			return;
		}
		let Typed = match &Loc {
			Location::Path(P) => P.clone(),
			_ => PathBuf::new(),
		};
		let OpenDir = match &Asked.at {
			Location::Path(P) if !fw_core::hyperdrive::is_cloud(P) && !fw_win::ftp::is_remote(P) && fw_win::network::server_root(P).is_none() && crate::archive_view::split(P).is_none() => Some(P.clone()),
			_ => None,
		};
		if self.picker.is_some() {
			if let Location::Path(P) = &Loc {
				let Candidate = resolve_typed_path(P, OpenDir.as_deref());
				let CheckFile = picker_file_check_possible(P, &Candidate, &Text, FromCompletion);
				let ByNames = !FromCompletion && crate::shell_address::may_be(P);
				let Dest = if CheckFile || (P.is_relative() && OpenDir.is_some()) { Location::Path(Candidate.clone()) } else { Loc };
				if CheckFile || ByNames {
					let Work = Cx.background_spawn(async move { resolve_in_picker(&Text, Candidate, Dest, CheckFile, ByNames, OpenShell.as_ref()) });
					self.focus_active(Window, Cx);
					Cx.spawn_in(Window, async move |This, Cx| {
						let (IsFile, Dest) = Work.await;
						let _ = This.update_in(Cx, |Ws, Window, Cx| Ws.finish_picker_address(IsFile, Dest, Asked, Window, Cx));
					})
					.detach();
					Cx.notify();
					return;
				}
				self.navigate(Dest, Window, Cx);
				self.focus_active(Window, Cx);
				Cx.notify();
				return;
			}
			self.navigate(Loc, Window, Cx);
			self.focus_active(Window, Cx);
			Cx.notify();
			return;
		}
		let Commands = Cx.global::<crate::settings::Settings>().address_commands;
		let BrowseArchives = Cx.global::<crate::settings::Settings>().browse_archives;
		let command_possible = command_possible(
			matches!(Loc, Location::Path(_)),
			FromCompletion,
			self.picker.is_some(),
			true,
			&Text,
			Typed.is_relative() && OpenDir.is_some(),
		);
		let ByNames = matches!(Loc, Location::Path(_)) && !FromCompletion && crate::shell_address::may_be(&Typed);
		if !command_possible && !ByNames {
			self.navigate(Loc, Window, Cx);
			self.focus_active(Window, Cx);
			Cx.notify();
			return;
		}
		let Work = Cx.background_spawn(async move { resolve_and_run(&Text, &Typed, OpenDir.as_deref(), OpenShell.as_ref(), Commands && command_possible, BrowseArchives) });
		self.focus_active(Window, Cx);
		Cx.spawn_in(Window, async move |This, Cx| {
			let Outcome = Work.await;
			let _ = This.update_in(Cx, |Ws, Window, Cx| Ws.finish_address_text(Outcome, Asked, Loc, Window, Cx));
		})
		.detach();
		Cx.notify();

	}

	fn finish_address_text(&mut self, Outcome: Outcome, Asked: Asked, Typed: Location, Window: &mut Window, Cx: &mut Context<Self>) {

		if !matches!(Outcome, Outcome::Started | Outcome::Failed(_)) && !Asked.wanted(Cx) {
			return;
		}
		let Tab = Asked.tab;
		let Go = |Ws: &mut Self, Loc: Location, Window: &mut Window, Cx: &mut Context<Self>| {
			if Ws.tabs.get(Ws.active).is_some_and(|t| t.view() == &Tab) {
				Ws.navigate(Loc, Window, Cx);
			} else {
				Tab.update(Cx, |V, Cx| V.navigate(Loc, Cx));
			}
		};
		match Outcome {
			Outcome::Go(P) => Go(self, Location::Path(P), Window, Cx),
			Outcome::File(File) => {
				let Some(Dir) = File.parent().map(Path::to_path_buf) else { return Go(self, Location::Path(File), Window, Cx) };
				Go(self, Location::Path(Dir), Window, Cx);
				Tab.update(Cx, |V, Cx| V.open_file_after_load(File, Cx));
			}
			Outcome::Shell(Loc) => Go(self, Loc, Window, Cx),
			Outcome::Neither => Go(self, Typed, Window, Cx),
			Outcome::Started => {}
			Outcome::Failed(Why) => {
				use crate::prompt::{Button, Kind};
				crate::prompt::show(t!("Program başlatılamadı"), Some(Why), None, vec![Button::new(t!("Tamam"), Kind::Primary, |_, _, _| Ok(()))], Window, Cx);
			}
		}
		Cx.notify();

	}

	fn finish_picker_address(&mut self, IsFile: bool, Loc: Location, Asked: Asked, Window: &mut Window, Cx: &mut Context<Self>) {

		if !Asked.wanted(Cx) {
			return;
		}
		let Tab = Asked.tab;
		if IsFile && self.picker.is_some() && let Location::Path(File) = Loc {
			crate::picker::pick_address_file(self, Tab, File, Window, Cx);
			Cx.notify();
			return;
		}
		if self.tabs.get(self.active).is_some_and(|t| t.view() == &Tab) {
			self.navigate(Loc, Window, Cx);
		} else {
			Tab.update(Cx, |V, Cx| V.navigate(Loc, Cx));
		}
		Cx.notify();

	}
}

fn has_trailing_sep(Raw: &str) -> bool {
	Raw.trim().trim_matches('"').ends_with(['\\', '/'])
}

fn picker_file_check_possible(Typed: &Path, Candidate: &Path, RawText: &str, FromCompletion: bool) -> bool {
	!FromCompletion
		&& !has_trailing_sep(RawText)
		&& !fw_win::ftp::is_remote(Typed)
		&& fw_win::network::server_root(Typed).is_none()
		&& Candidate.is_absolute()
		&& Candidate.parent().is_some()
}

fn command_possible(IsPath: bool, FromCompletion: bool, PickerOpen: bool, Enabled: bool, Text: &str, RelativeInOpenDir: bool) -> bool {
	IsPath && !FromCompletion && !PickerOpen && Enabled && (RelativeInOpenDir || !addrcmd::is_plain_place(Text))
}

const LOOK_LIMIT: Duration = Duration::from_millis(1500);

fn within<T: Send + 'static>(Limit: Duration, F: impl FnOnce() -> T + Send + 'static) -> Option<T> {

	let (Tx, Rx) = std::sync::mpsc::sync_channel(1);
	std::thread::Builder::new().name("fw-addr-look".into()).spawn(move || drop(Tx.send(F()))).ok()?;
	Rx.recv_timeout(Limit).ok()

}

fn path_exists_in_time(P: &Path, Began: Instant) -> bool {

	let Left = LOOK_LIMIT.saturating_sub(Began.elapsed()).max(Duration::from_millis(1));
	let P = P.to_path_buf();
	within(Left, move || path_exists(&P)).unwrap_or_else(|| {
		log::warn!("address command: the disk did not answer in time; the text is taken as a place");
		true
	})

}

fn path_is_file_in_time(P: &Path, Began: Instant) -> bool {

	let Left = LOOK_LIMIT.saturating_sub(Began.elapsed()).max(Duration::from_millis(1));
	let P = P.to_path_buf();
	within(Left, move || std::fs::metadata(&P).is_ok_and(|M| M.is_file())).unwrap_or_else(|| {
		log::warn!("picker address: the disk did not answer in time; treating as folder");
		false
	})

}

const SHELL_LOOK_LIMIT: Duration = Duration::from_secs(10);

fn shell_place_in_time(Text: &str, open: Option<&Open>) -> Option<Location> {

	let Stop = Arc::new(AtomicBool::new(false));
	let (Text, open, Stopped) = (Text.to_string(), open.cloned(), Stop.clone());
	within(SHELL_LOOK_LIMIT, move || crate::shell_address::find(&Text, open.as_ref(), &Stopped)).unwrap_or_else(|| {
		log::warn!("address: the device did not answer in time");
		Stop.store(true, Ordering::Relaxed);
		None
	})

}

fn resolve_in_picker(Text: &str, Candidate: PathBuf, Dest: Location, CheckFile: bool, ByNames: bool, OpenShell: Option<&Open>) -> (bool, Location) {

	let Began = Instant::now();
	if CheckFile && path_is_file_in_time(&Candidate, Began) {
		return (true, Location::Path(Candidate));
	}
	if !ByNames || (Candidate.is_absolute() && path_exists_in_time(&Candidate, Began)) {
		return (false, Dest);
	}
	match shell_place_in_time(Text, OpenShell) {
		Some(Location::Path(P)) => (!has_trailing_sep(Text) && path_is_file_in_time(&P, Instant::now()), Location::Path(P)),
		Found => (false, Found.unwrap_or(Dest)),
	}

}

fn resolve_typed_path(Typed: &Path, OpenDir: Option<&Path>) -> PathBuf {

	let One = match OpenDir.filter(|_| Typed.is_relative()) {
		Some(Dir) => Dir.join(Typed),
		None => Typed.to_path_buf(),
	};
	addrcmd::normalize_lexical(&One)

}

fn place_readings(Typed: &Path, OpenDir: Option<&Path>) -> Vec<PathBuf> {
	vec![resolve_typed_path(Typed, OpenDir)]
}

fn path_exists(P: &Path) -> bool {
	match std::fs::metadata(P) {
		Ok(_) => true,
		Err(E) => E.kind() == std::io::ErrorKind::PermissionDenied,
	}
}

fn working_dir(OpenDir: Option<&Path>) -> PathBuf {
	OpenDir.filter(|D| D.is_dir()).map(Path::to_path_buf).or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from(r"C:\"))
}

fn opens_as_file(P: &Path, IsFile: bool, BrowseArchives: bool) -> bool {
	IsFile && !(BrowseArchives && crate::archive_view::is_browsable(P) && !crate::archive_view::runs_as_program(P))
}

fn resolve_and_run(Text: &str, Typed: &Path, OpenDir: Option<&Path>, OpenShell: Option<&Open>, Commands: bool, BrowseArchives: bool) -> Outcome {

	let Began = Instant::now();
	let Intent = addrcmd::decide(Text, &place_readings(Typed, OpenDir), &|P| path_exists_in_time(P, Began));
	if !matches!(Intent, Intent::Place(_)) && crate::shell_address::may_be(Typed) && let Some(Loc) = shell_place_in_time(Text, OpenShell) {
		return match Loc {
			Location::Path(P) if opens_as_file(&P, path_is_file_in_time(&P, Instant::now()), BrowseArchives) => Outcome::File(P),
			Loc => Outcome::Shell(Loc),
		};
	}
	match Intent {
		Intent::Place(P) => {
			if opens_as_file(&P, path_is_file_in_time(&P, Began), BrowseArchives) { Outcome::File(P) } else { Outcome::Go(P) }
		}
		Intent::Neither => Outcome::Neither,
		Intent::Command(_) if !Commands => Outcome::Neither,
		Intent::Command(Readings) => {
			let Dir = working_dir(OpenDir);
			let Some(Found) = runcmd::find(&Readings, &Dir) else { return Outcome::Neither };
			match runcmd::start(&Found, &Dir) {
				Started::Yes => {
					log::info!("address command: started (arguments: {} characters)", Found.args.chars().count());
					Outcome::Started
				}
				Started::Declined => {
					log::info!("address command: the program's own prompt was declined");
					Outcome::Started
				}
				Started::Pending => {
					log::warn!("address command: still starting when the wait ended");
					Outcome::Started
				}
				Started::Failed(Why) => {
					log::warn!("address command: {Why}");
					Outcome::Failed(Why)
				}
			}
		}
	}

}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	fn sources() -> Vec<(PathBuf, String)> {

		fn walk(Dir: &std::path::Path, Out: &mut Vec<(PathBuf, String)>) {
			for E in std::fs::read_dir(Dir).unwrap().flatten() {
				let P = E.path();
				if P.is_dir() {
					walk(&P, Out);
				} else if P.extension().is_some_and(|X| X == "rs") {
					Out.push((P.clone(), std::fs::read_to_string(&P).unwrap()));
				}
			}
		}
		let mut Out = Vec::new();
		walk(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut Out);
		Out

	}

	#[test]
	fn only_the_enter_handler_can_reach_the_code_that_starts_programs() {

		let All = sources();
		for (path, Text) in &All {
			let Name = path.file_name().unwrap().to_string_lossy().into_owned();
			if Name == "address_cmd.rs" {
				continue;
			}
			assert!(!Text.contains("runcmd::"), "{Name} reaches fw_win::runcmd");
			if Name != "workspace.rs" {
				assert!(!Text.contains("enter_address_text("), "{Name} calls enter_address_text");
			}
		}
		let (_, Ws) = All.iter().find(|(P, _)| P.file_name().is_some_and(|N| N == "workspace.rs")).expect("workspace.rs");
		assert_eq!(Ws.matches("enter_address_text(").count(), 1, "one caller");
		let At = Ws.find("enter_address_text(").unwrap();
		let mut Start = At.saturating_sub(2500);
		while !Ws.is_char_boundary(Start) {
			Start -= 1;
		}
		let Before = &Ws[Start..At];
		assert!(Before.contains("InputEvent::PressEnter"), "the caller is the address field's Enter handler");
		let Parse = &Ws[Ws.find("fn parse_location").unwrap()..Ws.find("fn expand_env").unwrap()];
		assert!(!Parse.contains("address_cmd") && !Parse.contains("runcmd") && !Parse.contains("spawn"));

	}

	fn scratch(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-addr-{}-{Name}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn run(Text: &str, OpenDir: Option<&std::path::Path>, Commands: bool) -> super::Outcome {

		let Some(super::Location::Path(Typed)) = super::parse_location(Text) else { panic!("not a path: {Text}") };
		super::resolve_and_run(Text, &Typed, OpenDir, None, Commands, true)

	}

	#[test]
	fn a_typed_file_is_opened_a_typed_folder_is_entered_a_missing_path_is_left_alone() {

		use super::Outcome as O;
		let D = scratch("decide");
		std::fs::write(D.join("note.txt"), b"x").unwrap();
		std::fs::write(D.join("a b.txt"), b"x").unwrap();
		std::fs::write(D.join("pack.zip"), b"PK").unwrap();
		std::fs::create_dir_all(D.join("sub")).unwrap();
		let S = |P: &str| D.join(P).to_string_lossy().into_owned();
		assert!(matches!(run(&S("note.txt"), None, true), O::File(P) if P == D.join("note.txt")));
		assert!(matches!(run(&S("note.txt"), None, false), O::File(_)));
		assert!(matches!(run(&format!("\"{}\"", S("a b.txt")), None, true), O::File(P) if P == D.join("a b.txt")));
		assert!(matches!(run(&format!("  {}  ", S("note.txt")), None, true), O::File(_)));
		assert!(matches!(run(&S("note.txt").replace('\\', "/"), None, true), O::File(_)));
		assert!(matches!(run("note.txt", Some(&D), true), O::File(P) if P == D.join("note.txt")));
		assert!(matches!(run("sub\\..\\note.txt", Some(&D), true), O::File(P) if P == D.join("note.txt")));
		assert!(matches!(run(&S("sub"), None, true), O::Go(P) if P == D.join("sub")));
		assert!(matches!(run(&S("pack.zip"), None, true), O::Go(_)));
		assert!(matches!(run(&S("nope.txt"), None, true), O::Neither));
		unsafe { std::env::set_var("FW_ADDR_TEST_DIR", &D) };
		assert!(matches!(run("%FW_ADDR_TEST_DIR%\\note.txt", None, true), O::File(_)));
		assert!(matches!(run("https://example.com/a.txt", None, true), O::Neither));
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn the_address_field_looks_at_the_disk_only_when_it_may() {

		use super::command_possible as ok;
		assert!(ok(true, false, false, true, "cmd /k dir", false));
		assert!(!ok(true, false, false, false, "cmd /k dir", false));
		assert!(!ok(true, true, false, true, "cmd /k dir", false));
		assert!(!ok(true, false, true, true, "cmd /k dir", false));
		assert!(!ok(false, false, false, true, "home", false));
		assert!(!ok(true, false, false, true, r"\\server\share", false));
		assert!(!ok(true, false, false, true, r"C:\Users\", false));
		assert!(ok(true, false, false, true, r"docs\", true));
		assert!(ok(true, false, false, true, r"cmd /k cd C:\", false));

	}

	#[test]
	fn a_relative_name_is_read_against_the_open_folder_only_and_dots_are_folded() {

		use super::place_readings;
		use std::path::Path;
		let open = Path::new(r"C:\a\b");
		assert_eq!(place_readings(Path::new("cmd.exe"), Some(open)), vec![PathBuf::from(r"C:\a\b\cmd.exe")]);
		assert_eq!(place_readings(Path::new(".."), Some(open)), vec![PathBuf::from(r"C:\a")]);
		assert_eq!(place_readings(Path::new(r"..\c"), Some(open)), vec![PathBuf::from(r"C:\a\c")]);
		assert_eq!(place_readings(Path::new(r"docs\"), Some(open)), place_readings(Path::new("docs"), Some(open)));
		assert_eq!(place_readings(Path::new("cmd.exe"), None), vec![PathBuf::from("cmd.exe")]);
		assert_eq!(place_readings(Path::new(r"D:\x\..\y"), Some(open)), vec![PathBuf::from(r"D:\y")]);

	}

	#[test]
	fn a_slow_disk_look_is_cut_short() {

		use std::time::{Duration, Instant};
		assert_eq!(super::within(Duration::from_secs(5), || 7), Some(7));
		let t = Instant::now();
		assert_eq!(super::within(Duration::from_millis(30), || std::thread::sleep(Duration::from_millis(600))), None);
		assert!(t.elapsed() < Duration::from_millis(400));
		let Missing = std::env::temp_dir().join(format!("fw-addrcmd-missing-{}", std::process::id()));
		assert!(!super::path_exists_in_time(&Missing, Instant::now()));

	}

	#[test]
	fn a_relative_name_is_tried_inside_the_open_folder_first_and_a_program_only_when_no_place_exists() {

		let Root = std::env::temp_dir().join(format!("fw-addrcmd-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(Root.join("cmd")).unwrap();
		std::fs::create_dir_all(Root.join("docs")).unwrap();
		assert!(matches!(super::resolve_and_run("cmd", std::path::Path::new("cmd"), Some(&Root), None, true, true), super::Outcome::Go(p) if p == Root.join("cmd")));
		assert!(matches!(super::resolve_and_run("docs", std::path::Path::new("docs"), Some(&Root), None, true, true), super::Outcome::Go(p) if p == Root.join("docs")));
		assert!(matches!(super::resolve_and_run(&Root.to_string_lossy(), &Root, None, None, true, true), super::Outcome::Go(p) if p == Root));
		assert!(matches!(super::resolve_and_run("no-such-thing-foldwick", std::path::Path::new("no-such-thing-foldwick"), Some(&Root), None, true, true), super::Outcome::Neither));
		assert!(matches!(super::resolve_and_run("https://example.com", std::path::Path::new("https://example.com"), Some(&Root), None, true, true), super::Outcome::Neither));
		assert!(matches!(super::resolve_and_run(r"Z:\no\such\dir", std::path::Path::new(r"Z:\no\such\dir"), None, None, true, true), super::Outcome::Neither));
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	#[cfg(windows)]
	fn an_address_by_names_is_a_place_unless_the_open_folder_has_one_of_that_name() {

		use super::Outcome as O;
		let Name = fw_win::shellfolder::display_name(fw_win::shellfolder::THIS_PC).expect("This PC has a name");
		let D = scratch("by-names");
		assert!(matches!(run(&Name, None, true), O::Shell(l) if l.is_this_pc()));
		assert!(matches!(run(&format!("{Name}\\"), Some(&D), false), O::Shell(l) if l.is_this_pc()));
		assert!(matches!(run(&format!("{Name}\\no such phone"), None, true), O::Neither));
		std::fs::write(D.join("note.txt"), b"x").unwrap();
		let (Drive, Rest) = D.to_str().and_then(|S| S.split_once('\\')).expect("the temp folder is on a drive");
		let mut Drives = Vec::new();
		let _ = fw_win::shellfolder::list(fw_win::shellfolder::THIS_PC, &|| false, &mut |B| Drives.extend(B));
		let Drive = Drives.into_iter().find(|c| c.fs_path.as_deref() == Some(std::path::Path::new(&format!("{Drive}\\"))));
		if let Some(Drive) = Drive {
			let File = format!("{Name}\\{}\\{Rest}\\note.txt", Drive.name);
			assert!(matches!(run(&File, None, true), O::File(p) if p == D.join("note.txt")));
			let Picked = super::resolve_in_picker(&File, PathBuf::from(&File), super::Location::Home, false, true, None);
			assert_eq!(Picked, (true, super::Location::Path(D.join("note.txt"))));
		}
		std::fs::create_dir_all(D.join(&Name)).unwrap();
		assert!(matches!(run(&Name, Some(&D), true), O::Go(p) if p == D.join(&Name)));
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn an_answer_counts_only_while_the_tab_stands_where_it_was_asked() {

		use super::{Location, still_wanted};
		let (home, Docs) = (Location::Home, Location::Path(PathBuf::from("docs")));
		assert!(still_wanted((3, &home), (3, &home)));
		assert!(!still_wanted((3, &home), (3, &Docs)), "gone elsewhere");
		assert!(!still_wanted((3, &home), (4, &home)), "another Enter since");

	}

	#[test]
	fn a_dialog_keeps_the_typed_place_when_no_address_by_names_is_found() {

		use super::{Location, resolve_in_picker};
		let Dest = Location::Path(PathBuf::from("no-such-place-foldwick"));
		for ByNames in [false, true] {
			assert_eq!(resolve_in_picker("no-such-place-foldwick", PathBuf::from("no-such-place-foldwick"), Dest.clone(), false, ByNames, None), (false, Dest.clone()));
		}

	}

	#[test]
	fn picker_address_only_checks_disk_for_plausible_file_paths() {

		use super::{picker_file_check_possible, resolve_typed_path};
		use std::path::Path;

		let open = Path::new(r"C:\Users\tb\Documents");
		let Check = |Raw: &str, Typed: &str, OpenDir: Option<&Path>, FromCompletion: bool| {
			let t = Path::new(Typed);
			let c = resolve_typed_path(t, OpenDir);
			picker_file_check_possible(t, &c, Raw, FromCompletion)
		};

		assert!(Check(r"C:\a\b.xpi", r"C:\a\b.xpi", None, false));
		assert!(Check(r#""C:\a\b.zip""#, r"C:\a\b.zip", None, false));
		assert!(Check("C:/a/b.txt", "C:/a/b.txt", None, false));
		assert!(Check(r"\\nas\share\file.txt", r"\\nas\share\file.txt", None, false));
		assert!(Check("file.xpi", "file.xpi", Some(open), false));

		assert!(!Check("file.xpi", "file.xpi", None, false), "relative without open_dir");
		assert!(!Check(r"C:\a\b.xpi", r"C:\a\b.xpi", None, true), "picked from completion");
		assert!(!Check(r"C:\a\dir\", r"C:\a\dir\", None, false), "trailing backslash");
		assert!(!Check("C:/a/dir/", "C:/a/dir/", None, false), "trailing forward slash");
		assert!(!Check(r"C:\", r"C:\", None, false), "drive root");
		assert!(!Check(r"\\nas", r"\\nas", None, false), "server root");
		assert!(!Check(r"\\nas\share", r"\\nas\share", None, false), "share root");
		assert!(!Check("ftp://host/file.txt", "ftp://host/file.txt", None, false), "FTP path");

	}

	#[test]
	fn picker_file_check_distinguishes_files_archives_dirs_and_missing_paths() {

		use std::time::Instant;
		let Root = std::env::temp_dir().join(format!("fw-picker-addr-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(Root.join("sub")).unwrap();
		let Txt = Root.join("note.txt");
		let Xpi = Root.join("ext.xpi");
		let Zip = Root.join("pack.zip");
		std::fs::write(&Txt, b"hi").unwrap();
		std::fs::write(&Xpi, b"PK").unwrap();
		std::fs::write(&Zip, b"PK").unwrap();

		assert!(super::path_is_file_in_time(&Txt, Instant::now()));
		assert!(super::path_is_file_in_time(&Xpi, Instant::now()));
		assert!(super::path_is_file_in_time(&Zip, Instant::now()));
		assert!(!super::path_is_file_in_time(&Root.join("sub"), Instant::now()));
		assert!(!super::path_is_file_in_time(&Root.join("missing.txt"), Instant::now()));

		let _ = std::fs::remove_dir_all(&Root);

	}
}

use std::path::PathBuf;

use super::ShowOpts;

pub const APP: &str = "directlook";

pub fn app_name() -> String {
	match std::env::var("FOLDWICK_LOOK_INSTANCE") {
		Ok(X) if !X.is_empty() => format!("{APP}-{X}"),
		_ => APP.to_string(),
	}
}
pub const PARENT_ARG: &str = "--parent";
const PREFIX: &str = "\u{1}dl:";
const TO_APP_PREFIX: &str = "\u{1}directlook:";
const PAIR: char = '\u{1F}';

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
	Show(PathBuf, ShowOpts),
	Toggle(PathBuf),
	Follow(PathBuf),
	Compare(PathBuf, PathBuf),
	Close,
	Reload,
	Quit,
	Wake,
	TrayAgain,
	ParentGone,
	AfterDelete(Option<PathBuf>),
}

impl Msg {
	pub fn grants_foreground(&self) -> bool {
		matches!(self, Msg::Show(..) | Msg::Toggle(..) | Msg::Compare(..))
	}

	pub fn encode(&self) -> String {

		let Opts = |O: &ShowOpts| [(O.topmost, "top"), (O.pin, "pin")].iter().filter(|(On, _)| *On).map(|(_, N)| *N).collect::<Vec<_>>().join(",");
		match self {
			Msg::Show(P, O) => format!("{PREFIX}show|{}|{}", Opts(O), P.display()),
			Msg::Toggle(P) => format!("{PREFIX}toggle|{}", P.display()),
			Msg::Follow(P) => format!("{PREFIX}follow|{}", P.display()),
			Msg::Compare(A, B) => format!("{PREFIX}compare|{}{PAIR}{}", A.display(), B.display()),
			Msg::Close => format!("{PREFIX}close"),
			Msg::Reload => format!("{PREFIX}reload"),
			Msg::Quit => format!("{PREFIX}quit"),
			Msg::Wake => String::new(),
			Msg::TrayAgain => format!("{PREFIX}tray"),
			Msg::ParentGone => format!("{PREFIX}parent-gone"),
			Msg::AfterDelete(P) => format!("{PREFIX}after-delete|{}", P.as_ref().map(|P| P.display().to_string()).unwrap_or_default()),
		}

	}

	pub fn decode(S: &str) -> Option<Msg> {

		if S.trim().is_empty() {
			return Some(Msg::Wake);
		}
		let Rest = S.strip_prefix(PREFIX)?;
		let (Verb, Arg) = Rest.split_once('|').unwrap_or((Rest, ""));
		Some(match Verb {
			"show" => {
				let (Opts, Path) = Arg.split_once('|')?;
				let mut O = ShowOpts::default();
				for W in Opts.split(',') {
					match W {
						"top" => O.topmost = true,
						"pin" => O.pin = true,
						_ => {}
					}
				}
				Msg::Show(PathBuf::from(Path), O)
			}
			"toggle" => Msg::Toggle(PathBuf::from(Arg)),
			"follow" => Msg::Follow(PathBuf::from(Arg)),
			"compare" => {
				let (A, B) = Arg.split_once(PAIR)?;
				Msg::Compare(PathBuf::from(A), PathBuf::from(B))
			}
			"close" => Msg::Close,
			"reload" => Msg::Reload,
			"quit" => Msg::Quit,
			"tray" => Msg::TrayAgain,
			"parent-gone" => Msg::ParentGone,
			"after-delete" => Msg::AfterDelete((!Arg.is_empty()).then(|| PathBuf::from(Arg))),
			_ => return None,
		})

	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToApp {
	LookClosed,
	OpenSettings,
	Step(bool),
	Delete(PathBuf, bool),
}

impl ToApp {
	pub fn encode(&self) -> String {
		match self {
			ToApp::LookClosed => format!("{TO_APP_PREFIX}closed"),
			ToApp::OpenSettings => format!("{TO_APP_PREFIX}settings"),
			ToApp::Step(true) => format!("{TO_APP_PREFIX}next"),
			ToApp::Step(false) => format!("{TO_APP_PREFIX}prev"),
			ToApp::Delete(P, false) => format!("{TO_APP_PREFIX}delete|{}", P.display()),
			ToApp::Delete(P, true) => format!("{TO_APP_PREFIX}delete-permanently|{}", P.display()),
		}
	}

	pub fn decode(S: &str) -> Option<ToApp> {

		let Rest = S.strip_prefix(TO_APP_PREFIX)?;
		if let Some((Verb, Path)) = Rest.split_once('|') {
			return match Verb {
				_ if Path.is_empty() => None,
				"delete" => Some(ToApp::Delete(PathBuf::from(Path), false)),
				"delete-permanently" => Some(ToApp::Delete(PathBuf::from(Path), true)),
				_ => None,
			};
		}
		match Rest {
			"closed" => Some(ToApp::LookClosed),
			"settings" => Some(ToApp::OpenSettings),
			"next" => Some(ToApp::Step(true)),
			"prev" => Some(ToApp::Step(false)),
			_ => None,
		}

	}
}

pub fn exe() -> Option<PathBuf> {

	let Me = std::env::current_exe().ok()?;
	let P = Me.with_file_name(format!("foldwick{}", std::env::consts::EXE_SUFFIX));
	Some(if P.exists() { P } else { Me })

}

pub fn start_with_windows_command() -> Option<(PathBuf, Vec<&'static str>)> {

	let Me = std::env::current_exe().ok()?;
	let Stub = Me.with_file_name(format!("directlook{}", std::env::consts::EXE_SUFFIX));
	if cfg!(windows) && Stub.exists() {
		return Some((Stub, vec!["--background"]));
	}
	Some((exe()?, vec![super::app::DISPATCH_ARG, "--background"]))

}

pub fn send(Msg: Msg, Start: bool) {

	if Msg.grants_foreground() {
		fw_win::look::win::allow_any_foreground();
	}
	std::thread::spawn(move || {
		let Text = Msg.encode();
		if fw_win::single_instance::send_to(&app_name(), &Text) {
			return;
		}
		if !Start {
			return;
		}
		let Some(exe) = exe() else {
			log::warn!("DirectLook: the program could not be found");
			return;
		};
		let mut Cmd = std::process::Command::new(exe);
		Cmd.arg(super::app::DISPATCH_ARG);
		if Text.is_empty() {
			Cmd.arg("--background");
		} else {
			Cmd.args(["--msg", &Text]);
		}
		Cmd.args([PARENT_ARG, &std::process::id().to_string()]);
		match Cmd.spawn() {
			#[cfg(unix)]
			Ok(mut Child) => {
				let _ = Child.wait();
			}
			#[cfg(not(unix))]
			Ok(_) => {}
			Err(E) => log::warn!("directlook başlatılamadı: {E}"),
		}
	});

}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::{Msg, ToApp};
	use crate::look::ShowOpts;

	#[test]
	fn messages_round_trip() {

		let P = PathBuf::from(r"C:\a b\ş|x.mp4");
		for M in [
			Msg::Show(P.clone(), ShowOpts { topmost: true, pin: false }),
			Msg::Toggle(P.clone()),
			Msg::Follow(P.clone()),
			Msg::Compare(P.clone(), PathBuf::from(r"D:\yedek\ş|x.mp4")),
			Msg::Close,
			Msg::Reload,
			Msg::Quit,
			Msg::Wake,
			Msg::TrayAgain,
			Msg::ParentGone,
			Msg::AfterDelete(Some(P.clone())),
			Msg::AfterDelete(None),
		] {
			assert_eq!(Msg::decode(&M.encode()), Some(M.clone()), "{M:?}");
		}
		assert_eq!(Msg::decode(r"C:\klasör"), None);
		assert_eq!(Msg::decode("\u{1}dl:compare|C:\\a.txt"), None);
		assert_eq!(Msg::decode(""), Some(Msg::Wake));

	}

	#[test]
	fn messages_to_foldwick() {

		let P = PathBuf::from(r"C:\a b\ş|x.jpg");
		for M in [ToApp::LookClosed, ToApp::OpenSettings, ToApp::Step(true), ToApp::Step(false), ToApp::Delete(P.clone(), false), ToApp::Delete(P, true)] {
			assert_eq!(ToApp::decode(&M.encode()), Some(M.clone()));
		}
		assert_eq!(ToApp::decode(r"C:\Windows"), None);
		assert_eq!(ToApp::decode("\u{1}directlook:delete|"), None, "no path, nothing to delete");

	}

	#[test]
	fn only_open_messages_grant_foreground() {

		let P = PathBuf::from(r"C:\a.jpg");
		assert!(Msg::Show(P.clone(), ShowOpts::default()).grants_foreground());
		assert!(Msg::Toggle(P.clone()).grants_foreground());
		assert!(Msg::Compare(P.clone(), P.clone()).grants_foreground());
		for M in [Msg::Follow(P), Msg::Close, Msg::Reload, Msg::Quit, Msg::Wake, Msg::TrayAgain, Msg::ParentGone] {
			assert!(!M.grants_foreground(), "{M:?} must not grant foreground");
		}

	}
}

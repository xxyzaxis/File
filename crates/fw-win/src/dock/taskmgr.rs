use std::path::{Path, PathBuf};

use super::model::Launch;

pub const PROGRAM: &str = "taskmgr.exe";

fn system_dir_from(Known: Option<PathBuf>, SystemRoot: Option<std::ffi::OsString>) -> PathBuf {
	Known.filter(|P| P.is_absolute()).unwrap_or_else(|| {
		let Root = SystemRoot.map(PathBuf::from).filter(|P| P.is_absolute()).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
		Root.join("System32")
	})
}

pub fn system_dir() -> PathBuf {

	use windows::Win32::System::Com::CoTaskMemFree;
	use windows::Win32::UI::Shell::{FOLDERID_System, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
	let Known = unsafe {
		SHGetKnownFolderPath(&FOLDERID_System, KF_FLAG_DEFAULT, None).ok().and_then(|P| {
			let S = P.to_string().ok();
			CoTaskMemFree(Some(P.0 as *const _));
			S.map(PathBuf::from)
		})
	};
	system_dir_from(Known, std::env::var_os("SystemRoot"))

}

pub fn launch_in(SystemDir: &Path) -> Launch {
	Launch::Exe { path: SystemDir.join(PROGRAM), args: String::new() }
}

pub fn launch() -> Launch {
	launch_in(&system_dir())
}

const CANCELLED: i32 = 0x800704C7_u32 as i32;

pub fn was_cancelled(e: &anyhow::Error) -> bool {
	e.downcast_ref::<windows::core::Error>().is_some_and(|W| W.code().0 == CANCELLED)
}

pub const MAX_BUSY_MS: u64 = 300_000;
pub const COOLDOWN_MS: u64 = 2_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartGate {
	busy_since: Option<u64>,
	quiet_until: u64,
}

impl StartGate {
	pub const fn new() -> StartGate {
		StartGate { busy_since: None, quiet_until: 0 }
	}

	pub fn begin(&mut self, Now: u64) -> bool {

		if let Some(Since) = self.busy_since
			&& Now.saturating_sub(Since) < MAX_BUSY_MS
		{
			return false;
		}
		if Now < self.quiet_until {
			return false;
		}
		self.busy_since = Some(Now);
		true

	}

	pub fn finished(&mut self, Now: u64) {

		self.busy_since = None;
		self.quiet_until = Now + COOLDOWN_MS;

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_first_right_click_starts_it_and_a_second_while_it_starts_does_not() {

		let mut G = StartGate::default();
		assert!(G.begin(1_000));
		assert!(!G.begin(1_050), "still starting");
		assert!(!G.begin(1_900));

	}

	#[test]
	fn after_it_started_the_gate_stays_shut_for_the_cooldown_and_then_opens() {

		let mut G = StartGate::default();
		assert!(G.begin(0));
		G.finished(300);
		assert!(!G.begin(301), "the window has not appeared yet");
		assert!(!G.begin(300 + COOLDOWN_MS - 1));
		assert!(G.begin(300 + COOLDOWN_MS), "a later right click starts it again (or brings the open one forward)");

	}

	#[test]
	fn a_start_that_never_came_back_does_not_shut_the_door_for_good() {

		let mut G = StartGate::default();
		assert!(G.begin(0));
		assert!(!G.begin(MAX_BUSY_MS - 1));
		assert!(G.begin(MAX_BUSY_MS));

	}

	#[test]
	fn a_start_waiting_for_the_user_at_an_elevation_prompt_keeps_the_door_shut() {

		let mut G = StartGate::default();
		assert!(G.begin(0));
		assert!(!G.begin(60_000));
		assert!(!G.begin(120_000));
		G.finished(125_000);
		assert!(!G.begin(125_001));
		assert!(G.begin(125_000 + COOLDOWN_MS));

	}

	#[test]
	fn a_declined_elevation_prompt_is_told_from_a_fault() {

		let Hr = |V: u32| windows::core::Error::from(windows::core::HRESULT(V as i32));
		assert!(was_cancelled(&anyhow::Error::from(Hr(0x800704C7))));
		assert!(was_cancelled(&anyhow::Error::from(Hr(0x800704C7)).context("start")));
		assert!(!was_cancelled(&anyhow::Error::from(Hr(0x80070002))));
		assert!(!was_cancelled(&anyhow::anyhow!("no such program")));

	}

	#[test]
	fn a_failed_start_also_waits_out_the_cooldown() {

		let mut G = StartGate::default();
		assert!(G.begin(10));
		G.finished(20);
		assert!(!G.begin(21));
		assert!(G.begin(20 + COOLDOWN_MS));

	}

	#[test]
	fn it_asks_the_shell_to_open_the_program_by_its_full_path_and_asks_for_nothing_else() {

		match launch_in(Path::new(r"C:\Windows\System32")) {
			Launch::Exe { path, args: Args } => {
				assert_eq!(path, Path::new(r"C:\Windows\System32\taskmgr.exe"));
				assert!(Args.is_empty());
			}
			Other => panic!("{Other:?}"),
		}
		match launch() {
			Launch::Exe { path, .. } => {
				assert!(path.is_absolute(), "{path:?}");
				assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("taskmgr.exe"));
				assert!(path.exists(), "{path:?}");
			}
			Other => panic!("{Other:?}"),
		}
		let Src = include_str!("launch.rs");
		assert!(Src.contains("lpVerb: w!(\"open\")"));
		assert!(!Src.contains("runas"));

	}

	#[test]
	fn the_system_folder_falls_back_to_something_absolute() {

		let Known = PathBuf::from(r"D:\Win\System32");
		assert_eq!(system_dir_from(Some(Known.clone()), None), Known);
		assert_eq!(system_dir_from(None, Some(r"E:\WINNT".into())), PathBuf::from(r"E:\WINNT\System32"));
		assert_eq!(system_dir_from(None, None), PathBuf::from(r"C:\Windows\System32"));
		assert_eq!(system_dir_from(Some("System32".into()), Some(r"..\x".into())), PathBuf::from(r"C:\Windows\System32"));

	}
}

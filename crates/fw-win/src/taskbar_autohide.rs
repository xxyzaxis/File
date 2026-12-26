use std::path::{Path, PathBuf};

use windows::Win32::UI::Shell::{ABM_GETSTATE, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE};

pub const NOTE_FILE: &str = "taskbar-autohide-before";
pub const RELEASE_ARG: &str = "--release-taskbar-autohide";

pub fn get() -> Option<bool> {

	let State = crate::dock::system::explorer_state_message(ABM_GETSTATE, 0)? as u32;
	Some(State & ABS_AUTOHIDE != 0)

}

pub fn set(On: bool) -> bool {

	let Flags = (if On { ABS_AUTOHIDE } else { 0 } | ABS_ALWAYSONTOP) as isize;
	if crate::dock::system::explorer_state_message(ABM_SETSTATE, Flags).is_none() {
		return false;
	}
	get() == Some(On)

}

fn note(Dir: &Path) -> PathBuf {
	Dir.join(NOTE_FILE)
}

pub fn noted(Dir: &Path) -> Option<bool> {
	std::fs::read_to_string(note(Dir)).ok().map(|s| s.trim() == "1")
}

pub fn engage(Dir: &Path) {

	let mut Now = None;
	for Attempt in 0..5 {
		if let Some(V) = get() {
			Now = Some(V);
			break;
		}
		if crate::shellhost::mode::detect() != crate::shellhost::ShellMode::Beside || Attempt == 4 {
			return;
		}
		std::thread::sleep(std::time::Duration::from_secs(2));
	}
	let Some(Now) = Now else { return };
	if noted(Dir).is_none() && std::fs::write(note(Dir), if Now { "1" } else { "0" }).is_err() {
		log::warn!("taskbar auto-hide: the user's value could not be noted; left as it is");
		return;
	}
	if !Now && !set(true) {
		log::warn!("taskbar auto-hide: could not be turned on");
	}

}

pub fn release(Dir: &Path) {
	release_with(Dir, get, set);
}

fn release_with(Dir: &Path, get: impl FnOnce() -> Option<bool>, set: impl FnOnce(bool) -> bool) {

	let Some(Before) = noted(Dir) else { return };
	match get() {
		None => {
			log::warn!("taskbar auto-hide: Explorer did not answer; the note is kept for the next try");
			return;
		}
		Some(Now) if Now != Before && !set(Before) => {
			log::warn!("taskbar auto-hide: the user's value could not be put back; the note is kept for the next try");
			return;
		}
		Some(_) => {}
	}
	let _ = std::fs::remove_file(note(Dir));

}

#[cfg(test)]
mod tests {
	#[test]
	fn the_note_reads_back_and_a_missing_note_is_none() {

		let Dir = std::env::temp_dir().join(format!("fw-autohide-test-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		assert_eq!(super::noted(&Dir), None);
		std::fs::write(Dir.join(super::NOTE_FILE), "1").unwrap();
		assert_eq!(super::noted(&Dir), Some(true));
		std::fs::write(Dir.join(super::NOTE_FILE), "0\n").unwrap();
		assert_eq!(super::noted(&Dir), Some(false));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn release_keeps_the_note_when_explorer_does_not_answer() {

		let Dir = std::env::temp_dir().join(format!("fw-autohide-release-none-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(Dir.join(super::NOTE_FILE), "0").unwrap();
		super::release_with(&Dir, || None, |_| panic!("nothing is set without an answer"));
		assert_eq!(super::noted(&Dir), Some(false), "the user's value is still noted for the next try");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn release_removes_the_note_once_the_value_is_back() {

		let Dir = std::env::temp_dir().join(format!("fw-autohide-release-back-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(Dir.join(super::NOTE_FILE), "0").unwrap();
		super::release_with(&Dir, || Some(true), |On| !On);
		assert_eq!(super::noted(&Dir), None, "the note goes once the noted value is restored");
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

#[cfg(test)]
mod live {
	#[test]
	#[ignore]
	fn engage_and_release_put_the_users_value_back_and_the_sign_in_task_comes_and_goes() {

		let Dir = std::env::temp_dir().join(format!("fw-autohide-live-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Before = super::get().expect("Explorer's taskbar");
		super::engage(&Dir);
		assert_eq!(super::get(), Some(true), "auto-hide on while the hide is wanted");
		assert_eq!(super::noted(&Dir), Some(Before), "the user's value noted");
		super::engage(&Dir);
		assert_eq!(super::noted(&Dir), Some(Before), "a second engage keeps the first note");
		super::release(&Dir);
		assert_eq!(super::get(), Some(Before), "the user's value is back");
		assert_eq!(super::noted(&Dir), None, "and the note is gone");
		let _ = std::fs::remove_dir_all(&Dir);

		let Exe = std::env::current_exe().unwrap();
		let Name = format!("foldwick start ({})", std::env::var("USERNAME").unwrap_or_default());
		let Query = || std::process::Command::new("schtasks").args(["/Query", "/TN", &Name]).output().map(|O| O.status.success()).unwrap_or(false);
		crate::dialogs::set_sign_in_task(&Exe, true).expect("made without administrator rights");
		assert!(Query(), "the task is there");
		let Xml = std::process::Command::new("schtasks").args(["/Query", "/TN", &Name, "/XML"]).output().unwrap();
		let Xml = String::from_utf8_lossy(&Xml.stdout).into_owned();
		eprintln!("{}", Xml.lines().filter(|l| l.contains("LogonTrigger") || l.contains("Priority") || l.contains("Command") || l.contains("Arguments") || l.contains("RunLevel")).collect::<Vec<_>>().join("\n"));
		crate::dialogs::set_sign_in_task(&Exe, false).unwrap();
		assert!(!Query(), "and gone");

	}
}

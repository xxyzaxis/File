use std::path::{Path, PathBuf};

fn parts(P: &Path) -> Vec<String> {

	let S = P.to_string_lossy();
	let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
	S.split(['\\', '/']).filter(|c| !c.is_empty()).map(str::to_lowercase).collect()

}

pub fn is_inside(Dir: &Path, Root: &Path) -> bool {

	let (d, R) = (parts(Dir), parts(Root));
	!R.is_empty() && d.len() >= R.len() && d[..R.len()] == R[..]

}

pub fn install_root(Exe: &Path) -> Option<PathBuf> {

	let Dir = Exe.parent()?;
	let IsCurrent = Dir.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("current"));
	match Dir.parent() {
		Some(Up) if IsCurrent && Up.parent().is_some() => Some(Up.to_path_buf()),
		_ => Some(Dir.to_path_buf()),
	}

}

pub fn neutral(Profile: Option<PathBuf>, temp: PathBuf) -> PathBuf {
	Profile.unwrap_or(temp)
}

pub fn must_leave(Exe: &Path, Cwd: &Path) -> bool {
	install_root(Exe).is_some_and(|Root| is_inside(Cwd, &Root))
}

pub fn needs_the_folder(Args: &[String]) -> bool {

	let mut Args = Args.iter().map(|a| a.trim().trim_matches('"'));
	while let Some(a) = Args.next() {
		if a == "--parent" {
			Args.next();
			continue;
		}
		let Whole = Path::new(a).is_absolute() || a.starts_with(r"\\") || a.starts_with("::") || a.contains("://") || a.to_ascii_lowercase().starts_with("shell:");
		let BareOption = a.starts_with("--") && !a.contains('=');
		if !(a.is_empty() || Whole || BareOption || is_bare_drive(a)) {
			return true;
		}
	}
	false

}

fn is_bare_drive(a: &str) -> bool {

	let B = a.as_bytes();
	B.len() == 2 && B[0].is_ascii_alphabetic() && B[1] == b':'

}

pub fn leave() -> Option<PathBuf> {

	let Exe = std::env::current_exe().ok()?;
	let Cwd = std::env::current_dir().ok()?;
	let Args: Vec<String> = std::env::args().skip(1).collect();
	if !must_leave(&Exe, &Cwd) && needs_the_folder(&Args) {
		return None;
	}
	let To = neutral(std::env::var_os("USERPROFILE").map(PathBuf::from).filter(|P| P.is_dir()), std::env::temp_dir());
	if parts(&To) == parts(&Cwd) {
		return None;
	}
	if is_inside(&To, &install_root(&Exe)?) {
		return None;
	}
	std::env::set_current_dir(&To).ok().map(|()| To)

}

pub fn leave_drive(Letter: char) -> bool {

	let Ok(Cwd) = std::env::current_dir() else { return false };
	let S = Cwd.to_string_lossy();
	let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
	let mut c = S.chars();
	if !matches!((c.next(), c.next()), (Some(l), Some(':')) if l.eq_ignore_ascii_case(&Letter)) {
		return false;
	}
	let To = neutral(std::env::var_os("USERPROFILE").map(PathBuf::from).filter(|P| P.is_dir()), std::env::temp_dir());
	std::env::set_current_dir(&To).is_ok()

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_installation_is_the_folder_above_current() {

		assert_eq!(install_root(Path::new(r"C:\Users\x\AppData\Local\foldwick\current\foldwick.exe")), Some(PathBuf::from(r"C:\Users\x\AppData\Local\foldwick")));
		assert_eq!(install_root(Path::new(r"C:\Users\x\AppData\Local\foldwick\CURRENT\directlook.exe")), Some(PathBuf::from(r"C:\Users\x\AppData\Local\foldwick")));
		assert_eq!(install_root(Path::new(r"D:\tools\foldwick\foldwick.exe")), Some(PathBuf::from(r"D:\tools\foldwick")));
		assert_eq!(install_root(Path::new(r"C:\dev\foldwick\target\release\foldwick.exe")), Some(PathBuf::from(r"C:\dev\foldwick\target\release")));
		assert_eq!(install_root(Path::new(r"C:\current\foldwick.exe")), Some(PathBuf::from(r"C:\current")));

	}

	#[test]
	fn a_process_started_in_its_installation_leaves_and_any_other_stays() {

		let Exe = Path::new(r"C:\Users\x\AppData\Local\foldwick\current\foldwick.exe");
		assert!(must_leave(Exe, Path::new(r"C:\Users\x\AppData\Local\foldwick\current")));
		assert!(must_leave(Exe, Path::new(r"C:\Users\x\AppData\Local\foldwick\current\")));
		assert!(must_leave(Exe, Path::new(r"\\?\C:\Users\x\AppData\Local\foldwick\current")));
		assert!(must_leave(Exe, Path::new(r"c:\users\X\appdata\local\FOLDWICK\Current")), "cases are not told apart");
		assert!(must_leave(Exe, Path::new(r"C:\Users\x\AppData\Local\foldwick")), "the installation itself: an uninstall removes it");
		assert!(must_leave(Exe, Path::new(r"C:/Users/x/AppData/Local/foldwick/current")));
		assert!(!must_leave(Exe, Path::new(r"C:\Users\x\Documents")));
		assert!(!must_leave(Exe, Path::new(r"C:\Users\x\AppData\Local")));
		assert!(!must_leave(Exe, Path::new(r"C:\Users\x\AppData\Local\foldwick-data")), "a folder that only begins with the same letters");
		assert!(!must_leave(Exe, Path::new(r"D:\")));
		let Copy = Path::new(r"C:\Users\x\AppData\Local\Temp\foldwick-update\foldwick-update.exe");
		assert!(!must_leave(Copy, Path::new(r"C:\Users\x\AppData\Local\Temp")));
		assert!(must_leave(Copy, Path::new(r"C:\Users\x\AppData\Local\Temp\foldwick-update")));

	}

	#[test]
	fn only_an_argument_written_from_the_folder_keeps_the_process_in_it() {

		let Needs = |a: &[&str]| needs_the_folder(&a.iter().map(|S| S.to_string()).collect::<Vec<_>>());
		assert!(!Needs(&[]));
		assert!(!Needs(&[r"N:\"]));
		assert!(!Needs(&[r#""N:\Photos\2026""#]));
		assert!(!Needs(&[r"\\server\share\x"]));
		assert!(!Needs(&["--dock"]));
		assert!(!Needs(&["--background"]));
		assert!(!Needs(&["shell:Downloads"]));
		assert!(!Needs(&["::{645FF040-5081-101B-9F08-00AA002F954E}"]));
		assert!(!Needs(&["ftp://example.org/pub"]));
		assert!(Needs(&["."]));
		assert!(Needs(&[r"sub\file.txt"]));
		assert!(Needs(&["notes.txt"]));
		assert!(Needs(&["C:notes.txt"]), "a drive without a root is read from that drive's own directory");
		assert!(Needs(&["--select", "notes.txt"]));
		assert!(Needs(&["--select=notes.txt"]));
		assert!(Needs(&["/select,notes.txt"]));
		assert!(Needs(&[r"N:\", "."]));

	}

	#[test]
	fn a_bare_drive_and_our_own_process_number_need_no_folder() {

		let Needs = |a: &[&str]| needs_the_folder(&a.iter().map(|S| S.to_string()).collect::<Vec<_>>());
		assert!(!Needs(&["I:"]));
		assert!(!Needs(&[r#""i:""#]));
		assert!(!Needs(&["--background", "--parent", "26788"]));
		assert!(Needs(&["--msg", "x"]), "an option's other values still count");
		assert!(!Needs(&["--parent", "26788", "--background"]));
		assert!(Needs(&["--parent", "26788", "notes.txt"]));
		assert!(Needs(&["I:notes.txt"]));
		assert!(Needs(&["I:."]));
		assert!(!is_bare_drive("I"));
		assert!(!is_bare_drive("1:"));
		assert!(!is_bare_drive("I:\\"));

	}

	#[test]
	fn a_process_not_standing_on_the_drive_stays_put() {

		let Here = std::env::current_dir().unwrap();
		let On = Here.to_string_lossy().chars().next().unwrap().to_ascii_uppercase();
		let Other = if On == 'Q' { 'R' } else { 'Q' };
		assert!(!leave_drive(Other));
		assert_eq!(std::env::current_dir().unwrap(), Here);

	}

	#[test]
	fn inside_means_the_folder_or_below_it() {

		assert!(is_inside(Path::new(r"C:\a\b"), Path::new(r"C:\a")));
		assert!(is_inside(Path::new(r"C:\a"), Path::new(r"C:\a")));
		assert!(!is_inside(Path::new(r"C:\a"), Path::new(r"C:\a\b")));
		assert!(!is_inside(Path::new(r"C:\ab"), Path::new(r"C:\a")));
		assert!(!is_inside(Path::new(r"C:\a"), Path::new("")), "no folder holds everything");

	}

	#[test]
	fn the_way_out_is_the_profile_and_the_temporary_folder_without_one() {

		assert_eq!(neutral(Some(PathBuf::from(r"C:\Users\x")), PathBuf::from(r"C:\T")), PathBuf::from(r"C:\Users\x"));
		assert_eq!(neutral(None, PathBuf::from(r"C:\T")), PathBuf::from(r"C:\T"));

	}

	#[test]
	fn a_folder_that_is_a_working_directory_cannot_be_renamed_until_the_process_is_gone() {

		let Base = std::env::temp_dir().join(format!("fw-ownfolder-{}", std::process::id()));
		let (Here, Moved) = (Base.join("here"), Base.join("moved"));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(&Here).unwrap();
		let mut Child = std::process::Command::new("ping")
			.args(["-n", "6", "127.0.0.1"])
			.stdout(std::process::Stdio::null())
			.stderr(std::process::Stdio::null())
			.current_dir(&Here)
			.spawn()
			.expect("ping starts");
		std::thread::sleep(std::time::Duration::from_millis(300));
		let Blocked = std::fs::rename(&Here, &Moved).is_err();
		let _ = Child.kill();
		let _ = Child.wait();
		let Free = (0..20).any(|_| {
			std::thread::sleep(std::time::Duration::from_millis(100));
			std::fs::rename(&Here, &Moved).is_ok()
		});
		let _ = std::fs::remove_dir_all(&Base);
		assert!(Blocked, "Windows renamed a folder that was a working directory: the reason for this module is gone");
		assert!(Free, "the folder could not be renamed after the process had ended");

	}
}

use super::collect::ProcessSnapshot;
use super::command::path_key;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
	ExplorerRunning,
	ProcessListUnreadable,
}

#[derive(Debug)]
pub struct ShellModeToken(());

impl ShellModeToken {
	pub fn detect() -> Result<ShellModeToken, Refusal> {

		use super::collect::RunningImages;
		let Windows = super::system::windows_dir();
		Self::check(&super::system::SystemProcesses.snapshot(), &Windows)

	}

	pub(crate) fn check(Snap: &ProcessSnapshot, WindowsDir: &str) -> Result<ShellModeToken, Refusal> {

		if Snap.images.is_empty() && Snap.unreadable_names.is_empty() {
			return Err(Refusal::ProcessListUnreadable);
		}
		let Explorer = path_key(&format!("{}\\explorer.exe", WindowsDir.trim_end_matches(['\\', '/'])));
		if Snap.images.iter().any(|P| path_key(P) == Explorer) || Snap.unreadable_names.iter().any(|N| N.eq_ignore_ascii_case("explorer.exe")) {
			return Err(Refusal::ExplorerRunning);
		}
		Ok(ShellModeToken(()))

	}

	#[cfg(test)]
	pub(crate) fn for_tests() -> ShellModeToken {
		ShellModeToken(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn snap(Images: &[&str], Unreadable: &[&str]) -> ProcessSnapshot {
		ProcessSnapshot { images: Images.iter().map(|S| S.to_string()).collect(), unreadable_names: Unreadable.iter().map(|S| S.to_string()).collect() }
	}

	#[test]
	fn no_explorer_in_the_session_gives_a_token() {

		let S = snap(&[r"C:\Windows\System32\sihost.exe", r"C:\x\foldwick.exe"], &[]);
		assert!(ShellModeToken::check(&S, r"C:\Windows").is_ok());

	}

	#[test]
	fn the_windows_explorer_in_any_spelling_is_refused() {
		for P in [r"C:\Windows\explorer.exe", r"c:\WINDOWS\Explorer.EXE", r"C:/Windows//explorer.exe", r"\\?\C:\Windows\explorer.exe"] {
			let S = snap(&[P, r"C:\x\foldwick.exe"], &[]);
			assert_eq!(ShellModeToken::check(&S, r"C:\Windows\").unwrap_err(), Refusal::ExplorerRunning, "{P}");
		}
	}

	#[test]
	fn an_explorer_whose_path_cannot_be_read_is_refused_by_its_name() {

		let S = snap(&[r"C:\x\foldwick.exe"], &["Explorer.EXE"]);
		assert_eq!(ShellModeToken::check(&S, r"C:\Windows").unwrap_err(), Refusal::ExplorerRunning);

	}

	#[test]
	fn another_program_called_explorer_in_another_folder_is_not_the_windows_one() {

		let S = snap(&[r"D:\tools\explorer.exe"], &[]);
		assert!(ShellModeToken::check(&S, r"C:\Windows").is_ok());

	}

	#[test]
	fn an_empty_process_list_is_no_answer_and_so_a_refusal() {
		assert_eq!(ShellModeToken::check(&snap(&[], &[]), r"C:\Windows").unwrap_err(), Refusal::ProcessListUnreadable);
	}

	#[test]
	fn on_this_machine_the_real_question_can_be_asked_without_side_effects() {
		let _ = ShellModeToken::detect();
	}
}

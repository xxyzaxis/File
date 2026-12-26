#[cfg(windows)]
use std::ffi::OsStr;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use gpui::{App, Window};

use crate::i18n::tx;

#[cfg(windows)]
pub(crate) fn split_arguments(Text: &str) -> anyhow::Result<Vec<OsString>> {

	use std::os::windows::ffi::{OsStrExt, OsStringExt};
	use windows::Win32::Foundation::{HLOCAL, LocalFree};
	use windows::Win32::UI::Shell::CommandLineToArgvW;
	use windows::core::PCWSTR;

	anyhow::ensure!(!Text.contains('\0'), "Invalid command arguments");
	let Line = format!("program {Text}");
	let Wide: Vec<u16> = OsStr::new(&Line).encode_wide().chain([0]).collect();
	let mut Count = 0;
	unsafe {
		let Argv = CommandLineToArgvW(PCWSTR(Wide.as_ptr()), &mut Count);
		if Argv.is_null() {
			return Err(std::io::Error::last_os_error().into());
		}
		let Args = std::slice::from_raw_parts(Argv, Count as usize).iter().skip(1)
			.map(|P| OsString::from_wide(P.as_wide())).collect();
		let _ = LocalFree(Some(HLOCAL(Argv.cast())));
		Ok(Args)
	}

}

#[cfg(not(windows))]
pub(crate) fn split_arguments(Text: &str) -> anyhow::Result<Vec<OsString>> {

	anyhow::ensure!(!Text.contains('\0'), "Invalid command arguments");
	let mut Args = Vec::new();
	let mut Cur = String::new();
	let mut Quote: Option<char> = None;
	for Ch in Text.chars() {
		match Quote {
			Some(Q) if Ch == Q => Quote = None,
			Some(_) => Cur.push(Ch),
			None if Ch == '"' || Ch == '\'' => Quote = Some(Ch),
			None if Ch.is_whitespace() => {
				if !Cur.is_empty() {
					Args.push(OsString::from(std::mem::take(&mut Cur)));
				}
			}
			None => Cur.push(Ch),
		}
	}
	if !Cur.is_empty() {
		Args.push(OsString::from(Cur));
	}
	Ok(Args)

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Arg {
	Text(OsString),
	Path(OsString),
}

#[cfg(windows)]
fn quoted_for_cmd(path: &OsStr) -> OsString {

	let mut Q = OsString::from("\"");
	Q.push(path);
	if path.to_string_lossy().ends_with('\\') {
		Q.push("\\");
	}
	Q.push("\"");
	Q

}

pub(crate) fn accepts_program(path: &Path) -> bool {
	path.extension().is_some_and(|E| ["exe", "com", "bat", "cmd", "lnk"].iter().any(|Ext| E.eq_ignore_ascii_case(Ext)))
}

pub(crate) fn takes_drops(path: &Path) -> bool {

	use std::collections::HashMap;
	use std::sync::{Mutex, OnceLock};
	use std::time::{Duration, Instant};
	static SEEN: OnceLock<Mutex<HashMap<String, (bool, Instant)>>> = OnceLock::new();
	let Some(Ext) = path.extension().map(|E| E.to_string_lossy().to_lowercase()) else { return false };
	let mut Seen = SEEN.get_or_init(Default::default).lock().unwrap_or_else(|P| P.into_inner());
	if let Some(&(Yes, At)) = Seen.get(&Ext)
		&& At.elapsed() < Duration::from_secs(60)
	{
		return Yes;
	}
	let Yes = fw_win::fileactions::has_drop_handler(path);
	Seen.insert(Ext, (Yes, Instant::now()));
	Yes

}

pub(crate) fn launch(Program: PathBuf, Arguments: Vec<Arg>, Folder: Option<PathBuf>) -> anyhow::Result<Option<PathBuf>> {

	#[cfg(windows)]
	use std::os::windows::process::CommandExt as _;
	let UsesPaths = Arguments.iter().any(|A| matches!(A, Arg::Path(_)));
	let (Exe, Existing, WorkingDir) = if Program.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk")) {
		let Shortcut = fw_win::shortcut::resolve(&Program)?;
		if Shortcut.target.is_dir() {
			return Ok(Some(Shortcut.target));
		}
		(Shortcut.target, split_arguments(&Shortcut.args)?, Some(Shortcut.working_dir))
	} else {
		(Program, Vec::new(), None)
	};
	anyhow::ensure!(Exe.is_absolute() && accepts_program(&Exe) && fw_win::runfind::is_program_file(&Exe),
		"{}", tx("Program bulunamadı.", "Program not found."));
	let ToCmd = Exe.file_stem().is_some_and(|S| S.eq_ignore_ascii_case("cmd"));
	if UsesPaths && ToCmd {
		anyhow::ensure!(
			!Arguments.iter().any(|A| matches!(A, Arg::Path(P) if P.to_string_lossy().contains(['&', '|', '<', '>', '^', '%', '!', '"', '\r', '\n']))),
			"{}", tx("Bu bağımsız değişkenleri doğrudan bir .bat veya .cmd dosyasına verin.", "Pass these arguments directly to a .bat or .cmd file."));
	}
	if UsesPaths && Exe.file_stem().is_some_and(|S| S.eq_ignore_ascii_case("powershell") || S.eq_ignore_ascii_case("pwsh")) {
		let All: Vec<String> = Existing
			.iter()
			.cloned()
			.chain(Arguments.iter().map(|A| match A {
				Arg::Text(T) | Arg::Path(T) => T.clone(),
			}))
			.map(|A| A.to_string_lossy().into_owned())
			.collect();
		anyhow::ensure!(fw_core::launchguard::powershell_runs_a_file(&All), "{}", tx("Dosya yollarını geçirmek için PowerShell -File kullanın.", "Use PowerShell -File to pass file paths."));
	}
	if Arguments.iter().any(|A| matches!(A, Arg::Path(P) if fw_core::launchguard::splits_terminal(&Exe, &P.to_string_lossy()))) {
		anyhow::bail!("{}", tx("Adında noktalı virgül olan bir yol Windows Terminal'e verilemez.", "A path with a semicolon in its name cannot be passed to Windows Terminal."));
	}
	let mut Command = std::process::Command::new(&Exe);
	Command.args(Existing);
	for A in Arguments {
		match A {
			#[cfg(windows)]
			Arg::Path(P) if ToCmd => {
				Command.raw_arg(quoted_for_cmd(&P));
			}
			Arg::Text(T) | Arg::Path(T) => {
				Command.arg(T);
			}
		}
	}
	if let Some(Dir) = WorkingDir.filter(|P| P.is_dir()).or(Folder).or_else(|| Exe.parent().map(Path::to_path_buf)) {
		Command.current_dir(Dir);
	}
	#[cfg(windows)]
	fw_win::stdhandles::drop_null_std_handles();
	Command.spawn()?;
	Ok(None)

}

pub(crate) fn launch_error(Error: anyhow::Error, window: &mut Window, Cx: &mut App) {
	crate::prompt::notice(tx("Program başlatılamadı", "Could not start the program"), Error.to_string(), window, Cx);
}

#[cfg(test)]
mod tests {
	use super::{Arg, launch};

	#[test]
	fn cmd_gets_a_path_with_parentheses_in_quotes_and_still_refuses_an_ampersand() {

		let Dir = std::env::temp_dir().join(format!("fw-cmd-paren-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Input = Dir.join("a (bc).txt");
		let Output = Dir.join("out (1).txt");
		std::fs::write(&Input, "paren data").unwrap();
		let Cmd = std::path::PathBuf::from(std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()));
		let Text = |S: &str| Arg::Text(S.into());
		let Args = vec![Text("/c"), Text("copy"), Text("/Y"), Arg::Path(Input.clone().into_os_string()), Arg::Path(Output.clone().into_os_string())];
		assert_eq!(launch(Cmd.clone(), Args, None).unwrap(), None);
		let Until = std::time::Instant::now() + std::time::Duration::from_secs(4);
		let Copied = loop {
			if let Ok(c) = std::fs::read_to_string(&Output)
				&& !c.is_empty()
			{
				break c;
			}
			assert!(std::time::Instant::now() < Until, "cmd did not copy the file with parentheses in its name");
			std::thread::sleep(std::time::Duration::from_millis(20));
		};
		assert_eq!(Copied, "paren data");
		let Refused = launch(Cmd, vec![Text("/c"), Text("type"), Arg::Path(Dir.join("x & y.txt").into_os_string())], None);
		assert!(Refused.is_err(), "an ampersand still reaches cmd's parsing");
		let Until = std::time::Instant::now() + std::time::Duration::from_secs(4);
		while std::fs::remove_dir_all(&Dir).is_err() && std::time::Instant::now() < Until {
			std::thread::sleep(std::time::Duration::from_millis(20));
		}

	}

	#[test]
	fn batch_shortcut_receives_a_file_path_with_spaces_and_ampersand() {

		let Dir = std::env::temp_dir().join(format!("fw-quick-command-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Input = Dir.join("file & name.txt");
		let Output = Dir.join("copied.txt");
		let Batch = Dir.join("receive.bat");
		let Shortcut = Dir.join("receive.lnk");
		std::fs::write(&Input, "test data").unwrap();
		std::fs::write(&Batch, b"@copy /Y \"%~1\" \"%~dp0copied.txt\" >nul\r\n").unwrap();
		fw_win::shortcut::create(&Shortcut, &Batch).unwrap();
		assert_eq!(launch(Shortcut, vec![Arg::Path(Input.into_os_string())], None).unwrap(), None);
		let Until = std::time::Instant::now() + std::time::Duration::from_secs(4);
		let Copied = loop {
			if let Ok(Contents) = std::fs::read_to_string(&Output)
				&& !Contents.is_empty()
			{
				break Contents;
			}
			assert!(std::time::Instant::now() < Until, "the batch file did not copy the argument");
			std::thread::sleep(std::time::Duration::from_millis(20));
		};
		assert_eq!(Copied, "test data");

		let Until = std::time::Instant::now() + std::time::Duration::from_secs(4);
		loop {
			match std::fs::remove_dir_all(&Dir) {
				Ok(()) => break,
				Err(Failure) if Failure.raw_os_error() == Some(32) && std::time::Instant::now() < Until => {
					std::thread::sleep(std::time::Duration::from_millis(20));
				}
				Err(Failure) => panic!("could not clean up the batch test: {Failure}"),
			}
		}

	}
}

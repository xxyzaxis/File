#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

#[allow(dead_code)]
#[path = "../../fw-win/src/default_fm_undo.rs"]
mod default_fm_undo;
#[allow(dead_code)]
#[path = "../../fw-win/src/dialog_reg.rs"]
mod dialog_reg;

pub const CHECK_VALUE: &str = "foldwick uninstall check";

fn main() -> ExitCode {

	let Args: Vec<OsString> = std::env::args_os().skip(1).collect();
	let Some(Local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return ExitCode::FAILURE };
	let Alias = Local.join(r"Microsoft\WindowsApps\foldwick.exe");
	let Check = Args.len() == 1 && Args[0] == "--uninstall-check";
	if installed(&Alias) {
		if Check {
			return ExitCode::SUCCESS;
		}
		return match Command::new(&Alias).args(&Args).spawn() {
			Ok(Child) => {
				let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(Child.id()) };
				ExitCode::SUCCESS
			}
			Err(_) => ExitCode::FAILURE,
		};
	}
	std::thread::sleep(Duration::from_secs(4));
	if installed(&Alias) {
		if !Check {
			let _ = Command::new(&Alias).args(&Args).spawn();
		}
		return ExitCode::SUCCESS;
	}
	undo_everything(&Local);
	if !Check {
		match Args.first() {
			None => {
				let _ = Command::new(explorer()).spawn();
			}
			Some(A) if !A.to_string_lossy().starts_with("--") => {
				let _ = Command::new(explorer()).arg(A).spawn();
			}
			Some(_) => {}
		}
	}
	tell_the_user();
	remove_self(&Local);
	ExitCode::SUCCESS

}

fn installed(Alias: &Path) -> bool {
	Alias.exists() || package_registered()
}

fn package_registered() -> bool {

	let Ok(Key) = windows_registry::CURRENT_USER.open(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages") else { return false };
	let Ok(Names) = Key.keys() else { return false };
	Names.into_iter().any(|N| N.starts_with("Foldwick.foldwick_"))

}

fn windows_dir() -> PathBuf {
	std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

fn explorer() -> PathBuf {
	windows_dir().join("explorer.exe")
}

fn undo_everything(Local: &Path) {

	let Me = std::env::current_exe().unwrap_or_default();
	let Classes = default_fm_undo::CLASSES;
	undo_default_fm(Classes, &Me);
	undo_dialogs(dialog_reg::CLASSES, &Me);
	undo_run(r"Software\Microsoft\Windows\CurrentVersion\Run", &Me);
	let Task = format!("foldwick start ({})", std::env::var("USERNAME").unwrap_or_default());
	let Schtasks = windows_dir().join(r"System32\schtasks.exe");
	let NamedUs = Command::new(&Schtasks)
		.args(["/Query", "/TN", &Task, "/XML"])
		.creation_flags(0x0800_0000u32)
		.output()
		.is_ok_and(|O| ours(&String::from_utf16_lossy(&utf16(&O.stdout)), &Me) || ours(&String::from_utf8_lossy(&O.stdout), &Me));
	if NamedUs {
		let _ = Command::new(&Schtasks).args(["/Delete", "/TN", &Task, "/F"]).creation_flags(0x0800_0000u32).status();
	}
	if github_edition_installed(Local) {
		return;
	}
	if let Some(Roaming) = std::env::var_os("APPDATA").map(PathBuf::from) {
		taskbar_back(&Roaming.join("foldwick"));
	}
	addons_away(Local);
	helper_away();

}

fn ours(Text: &str, Me: &Path) -> bool {

	let T = Text.to_lowercase();
	let Me = Me.to_string_lossy().to_lowercase();
	(!Me.is_empty() && T.contains(&Me))
		|| T.contains(r"\microsoft\windowsapps\foldwick.exe")
		|| T.contains(r"\windowsapps\foldwick.foldwick_")
		|| T.contains(r"\foldwick\store\foldwick-open.exe")

}

fn utf16(Bytes: &[u8]) -> Vec<u16> {
	Bytes.chunks_exact(2).map(|C| u16::from_le_bytes([C[0], C[1]])).collect()
}

fn github_edition_installed(Local: &Path) -> bool {
	Local.join(r"foldwick\current\foldwick.exe").is_file()
}

fn undo_default_fm(Classes: &str, Me: &Path) {

	let Open = default_fm_undo::verb_command(Classes, r"Folder\shell\open").unwrap_or_default();
	let Explore = default_fm_undo::verb_command(Classes, r"Folder\shell\explore").unwrap_or_default();
	if ours(&Open, Me) || ours(&Explore, Me) {
		let _ = default_fm_undo::disable(Classes);
	}

}

fn undo_dialogs(Classes: &str, Me: &Path) {

	let NamedUs = dialog_reg::registered_paths(Classes).iter().any(|Dll| {
		std::fs::read_to_string(Path::new(Dll).with_file_name("foldwick-exe.txt")).is_ok_and(|Exe| ours(&Exe, Me))
	});
	if NamedUs {
		let _ = dialog_reg::disable(Classes);
	}

}

fn undo_run(RunKey: &str, Me: &Path) {

	let Ok(Run) = windows_registry::CURRENT_USER.options().read().write().open(RunKey) else { return };
	for Name in ["foldwick", "DirectLook"] {
		if Run.get_string(Name).is_ok_and(|V| ours(&V, Me)) {
			let _ = Run.remove_value(Name);
		}
	}
	let _ = Run.remove_value(CHECK_VALUE);

}

fn taskbar_back(Settings: &Path) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::Shell::{ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage};
	use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, SW_SHOWNA, ShowWindow};
	use windows::core::w;
	let Note = Settings.join("taskbar-autohide-before");
	if let Ok(Before) = std::fs::read_to_string(&Note) {
		let Flags = (if Before.trim() == "1" { ABS_AUTOHIDE } else { 0 } | ABS_ALWAYSONTOP) as isize;
		let mut D = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
		D.lParam = windows::Win32::Foundation::LPARAM(Flags);
		unsafe { SHAppBarMessage(ABM_SETSTATE, &mut D) };
		let _ = std::fs::remove_file(&Note);
	}
	unsafe {
		if let Ok(Tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
			let _ = ShowWindow(Tray, SW_SHOWNA);
		}
		let mut After = HWND::default();
		while let Ok(Second) = FindWindowExW(None, Some(After), w!("Shell_SecondaryTrayWnd"), None) {
			let _ = ShowWindow(Second, SW_SHOWNA);
			After = Second;
		}
	}
	let _ = std::fs::remove_file(Settings.join("shell-state.json"));

}

fn addons_away(Local: &Path) {

	let Root = Local.join("foldwick-addons");
	if !Root.exists() {
		return;
	}
	if let Ok(Versions) = std::fs::read_dir(Root.join("hyperdownload")) {
		for V in Versions.flatten() {
			let Exe = V.path().join("hyperdownload.exe");
			if Exe.exists() {
				let _ = Command::new(&Exe).arg("--unregister").creation_flags(0x0800_0000u32).status();
				break;
			}
		}
	}
	const HOSTS: [&str; 4] = [r"Google\Chrome", r"Microsoft\Edge", r"BraveSoftware\Brave-Browser", "Chromium"];
	for Browser in HOSTS {
		let _ = windows_registry::CURRENT_USER.remove_tree(format!(r"Software\{Browser}\NativeMessagingHosts\app.foldwick.hyperdownload"));
	}
	if let Some(Roaming) = std::env::var_os("APPDATA").map(PathBuf::from) {
		let Programs = Roaming.join(r"Microsoft\Windows\Start Menu\Programs");
		for Lnk in ["inalterm.lnk", "HyperTask.lnk", "RustyWallpaper.lnk"] {
			let _ = std::fs::remove_file(Programs.join(Lnk));
		}
	}
	let _ = std::fs::remove_dir_all(&Root);

}

fn helper_away() {

	let Some(Pf) = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")) else { return };
	let Helper = PathBuf::from(Pf).join(r"foldwick-helper\foldwick-elevated.exe");
	let Some(Sid) = user_sid().filter(|_| Helper.exists()) else { return };
	use windows::Win32::UI::Shell::ShellExecuteW;
	use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
	use windows::core::{HSTRING, w};
	let File = HSTRING::from(Helper.as_os_str());
	let Params = HSTRING::from(format!("uninstall --user {Sid}"));
	unsafe { ShellExecuteW(None, w!("runas"), &File, &Params, None, SW_HIDE) };

}

fn user_sid() -> Option<String> {

	let Out = Command::new(windows_dir().join(r"System32\whoami.exe")).args(["/user", "/fo", "csv", "/nh"]).creation_flags(0x0800_0000u32).output().ok()?;
	let Text = String::from_utf8_lossy(&Out.stdout);
	let Sid = Text.trim().rsplit(',').next()?.trim().trim_matches('"').to_string();
	Sid.starts_with("S-1-").then_some(Sid)

}

fn tell_the_user() {

	use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
	use windows::core::w;
	unsafe {
		MessageBoxW(
			None,
			w!("foldwick was uninstalled, so the Windows settings it changed have been put back. Folders open in File Explorer again."),
			w!("foldwick"),
			MB_OK | MB_ICONINFORMATION,
		)
	};

}

fn remove_self(Local: &Path) {

	let Dir = Local.join(r"foldwick\store");
	let Cmd = format!("ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"", Dir.display());
	let _ = Command::new(windows_dir().join(r"System32\cmd.exe")).arg("/c").raw_arg(Cmd).current_dir(windows_dir()).creation_flags(0x0800_0000u32).spawn();

}

#[cfg(test)]
mod tests {
	use super::*;

	fn scratch(Tag: &str) -> String {
		format!(r"Software\foldwick-open-test-{Tag}-{}\Classes", std::process::id())
	}

	fn set(Root: &str, Verb: &str, command: &str) {
		windows_registry::CURRENT_USER.create(format!(r"{Root}\{Verb}\command")).unwrap().set_string("", command).unwrap();
	}

	#[test]
	fn only_a_registration_naming_this_launcher_or_the_package_is_ours() {

		let Me = Path::new(r"C:\Users\u\AppData\Local\foldwick\store\foldwick-open.exe");
		assert!(ours(r#""C:\Users\u\AppData\Local\foldwick\store\foldwick-open.exe" "%1""#, Me));
		assert!(ours(r#""C:\Users\u\AppData\Local\Microsoft\WindowsApps\foldwick.exe" "%1""#, Me));
		assert!(ours(r"C:\Program Files\WindowsApps\Foldwick.foldwick_1.3.0.0_x64__abcdefghjkmnp\foldwick.exe", Me));
		assert!(!ours(r#""C:\Users\u\AppData\Local\foldwick\current\foldwick.exe" "%1""#, Me));
		assert!(!ours(r#""C:\Users\u\scoop\apps\foldwick\current\current\foldwick.exe" "%1""#, Me));
		assert!(!ours(r#""E:\apps\fpilot\FPilot.exe" "%1""#, Me));

	}

	#[test]
	fn the_default_file_manager_goes_only_when_it_names_us() {

		let Me = Path::new(r"C:\x\foldwick\store\foldwick-open.exe");
		let Theirs = scratch("theirs");
		set(&Theirs, r"Folder\shell\open", r#""C:\Users\u\AppData\Local\foldwick\current\foldwick.exe" "%1""#);
		undo_default_fm(&Theirs, Me);
		assert!(default_fm_undo::verb_command(&Theirs, r"Folder\shell\open").is_some(), "the GitHub edition's registration stays");
		let Mine = scratch("mine");
		set(&Mine, r"Folder\shell\open", r#""C:\x\foldwick\store\foldwick-open.exe" "%1""#);
		set(&Mine, r"Folder\shell\explore", r#""C:\x\foldwick\store\foldwick-open.exe" "%1""#);
		undo_default_fm(&Mine, Me);
		assert!(default_fm_undo::verb_command(&Mine, r"Folder\shell\open").is_none(), "ours goes");
		assert!(default_fm_undo::verb_command(&Mine, r"Folder\shell\explore").is_none());
		for Root in [Theirs, Mine] {
			let _ = windows_registry::CURRENT_USER.remove_tree(Root.trim_end_matches(r"\Classes"));
		}

	}

	#[test]
	fn only_the_run_values_naming_us_go() {

		let Key = format!(r"Software\foldwick-open-test-run-{}", std::process::id());
		let Me = Path::new(r"C:\x\foldwick\store\foldwick-open.exe");
		let Run = windows_registry::CURRENT_USER.create(&Key).unwrap();
		Run.set_string("foldwick", r#""C:\x\foldwick\store\foldwick-open.exe" --background"#).unwrap();
		Run.set_string("DirectLook", r#""C:\Users\u\AppData\Local\foldwick\current\directlook.exe" --background"#).unwrap();
		Run.set_string(CHECK_VALUE, r#""C:\x\foldwick\store\foldwick-open.exe" --uninstall-check"#).unwrap();
		undo_run(&Key, Me);
		assert!(Run.get_string("foldwick").is_err());
		assert!(Run.get_string(CHECK_VALUE).is_err());
		assert!(Run.get_string("DirectLook").is_ok(), "the GitHub edition's DirectLook start stays");
		let _ = windows_registry::CURRENT_USER.remove_tree(&Key);

	}
}

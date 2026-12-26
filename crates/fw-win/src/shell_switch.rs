use std::path::{Path, PathBuf};

pub const GUARD_FILE: &str = "foldwick-shellguard.exe";

pub fn shell_app_runtime_path_in(SystemRoot: Option<&std::ffi::OsStr>) -> PathBuf {

	let Root = SystemRoot.filter(|V| !V.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
	Root.join("System32").join("ShellAppRuntime.exe")

}

pub fn has_shell_app_runtime() -> bool {
	shell_app_runtime_path_in(std::env::var_os("SystemRoot").as_deref()).is_file()
}

pub fn guard_next_to(Exe: &Path) -> Option<PathBuf> {
	Some(Exe.parent()?.join(GUARD_FILE)).filter(|G| G.is_file())
}

pub fn value_for(Guard: &Path) -> String {
	format!("\"{}\"", Guard.display())
}

pub fn names_guard(Value: &str, Guard: &Path) -> bool {

	let V = Value.trim().trim_matches('"');
	V.eq_ignore_ascii_case(&Guard.display().to_string())

}

pub fn current() -> Option<String> {
	windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon").ok()?.get_string("Shell").ok().filter(|V| !V.trim().is_empty())
}

pub fn is_on(Guard: &Path) -> bool {
	current().is_some_and(|V| names_guard(&V, Guard))
}

pub fn set(Guard: &Path, On: bool) -> windows::core::Result<()> {

	let Key = windows_registry::CURRENT_USER.create(r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon")?;
	if On {
		Key.set_string("Shell", value_for(Guard))
	} else {
		match Key.get_string("Shell") {
			Ok(V) if V.to_ascii_lowercase().contains(&GUARD_FILE.to_ascii_lowercase()) => Key.remove_value("Shell"),
			_ => Ok(()),
		}
	}

}

pub fn is_ours(Value: &str) -> bool {
	Value.to_ascii_lowercase().contains(&GUARD_FILE.to_ascii_lowercase())
}

pub fn explorer_is_shell() -> bool {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
	use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId, IsWindowVisible};
	unsafe {
		let Hwnd = GetShellWindow();
		if Hwnd.0.is_null() || !IsWindowVisible(Hwnd).as_bool() {
			return false;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
		let Ok(Process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) else { return false };
		let mut Buf = [0u16; 1024];
		let mut Len = Buf.len() as u32;
		let Named = QueryFullProcessImageNameW(Process, PROCESS_NAME_WIN32, windows::core::PWSTR(Buf.as_mut_ptr()), &mut Len).is_ok();
		let _ = CloseHandle(Process);
		Named && Path::new(&String::from_utf16_lossy(&Buf[..Len as usize])).file_name().is_some_and(|N| N.eq_ignore_ascii_case("explorer.exe"))
	}

}

pub const GUARD_EVENT: &str = "Local\\foldwick-shellguard-escape";

pub fn guard_running() -> bool {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
	use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
	use windows::Win32::System::Threading::{GetCurrentProcessId, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE};
	let Name: Vec<u16> = GUARD_EVENT.encode_utf16().chain(Some(0)).collect();
	unsafe {
		if let Ok(H) = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, windows::core::PCWSTR(Name.as_ptr())) {
			let _ = CloseHandle(H);
			return true;
		}
		let mut Mine = 0u32;
		let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut Mine);
		let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return true };
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut Found = false;
		let mut More = Process32FirstW(Snap, &mut E).is_ok();
		while More {
			let N = E.szExeFile.iter().position(|&c| c == 0).unwrap_or(E.szExeFile.len());
			if String::from_utf16_lossy(&E.szExeFile[..N]).eq_ignore_ascii_case(GUARD_FILE) {
				let mut Session = u32::MAX;
				if ProcessIdToSessionId(E.th32ProcessID, &mut Session).is_err() || Session == Mine {
					Found = true;
					break;
				}
			}
			More = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
		Found
	}

}

pub fn allow_ctrl_c() {

	use windows::Win32::System::Console::SetConsoleCtrlHandler;
	unsafe {
		let _ = SetConsoleCtrlHandler(None, false);
	}

}

pub fn start_guard(Guard: &Path) -> std::io::Result<()> {

	use std::os::windows::process::CommandExt;

	let mut Cmd = std::process::Command::new(Guard);
	if let Some(Home) = std::env::var_os("USERPROFILE").filter(|H| !H.is_empty()) {
		Cmd.current_dir(Home);
	}
	Cmd.env_remove(crate::shellhost::ready::VAR)
		.stdin(std::process::Stdio::null())
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.creation_flags(0x0000_0008u32 | 0x0000_0200u32)
		.spawn()
		.map(|_| ())

}

pub fn undo_for_uninstall() -> bool {

	if !current().is_some_and(|V| is_ours(&V)) {
		return false;
	}
	if let Err(E) = set(Path::new(""), false) {
		log::warn!("uninstall: the Winlogon Shell value could not be removed: {E}");
	}
	if !explorer_is_shell() {
		let Root = std::env::var_os("SystemRoot").filter(|V| !V.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
		if let Err(E) = std::process::Command::new(Root.join("explorer.exe")).spawn() {
			log::warn!("uninstall: Explorer could not be started: {E}");
		}
	}
	true

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_shell_value_is_ours_when_it_names_the_guard_wherever_it_was_installed() {

		assert!(is_ours(r#""C:\Users\Me\AppData\Local\foldwick\current\foldwick-shellguard.exe""#));
		assert!(is_ours(r"D:\Apps\FOLDWICK-SHELLGUARD.EXE"));
		assert!(!is_ours("explorer.exe"));
		assert!(!is_ours(r"C:\Program Files\OtherShell\shell.exe"));

	}

	#[test]
	fn the_shell_question_answers_without_failing() {
		let _ = explorer_is_shell();
	}

	#[test]
	fn the_value_is_the_guard_in_quotes_and_is_recognised_either_way() {

		let G = Path::new(r"C:\Users\Me\AppData\Local\foldwick\current\foldwick-shellguard.exe");
		assert_eq!(value_for(G), r#""C:\Users\Me\AppData\Local\foldwick\current\foldwick-shellguard.exe""#);
		assert!(names_guard(&value_for(G), G));
		assert!(names_guard(r"c:\users\me\appdata\local\foldwick\current\FOLDWICK-SHELLGUARD.EXE", G));
		assert!(!names_guard("explorer.exe", G));

	}

	#[test]
	fn shell_app_runtime_path_falls_back_to_c_windows() {

		use std::ffi::OsStr;
		assert_eq!(shell_app_runtime_path_in(None), Path::new(r"C:\Windows\System32\ShellAppRuntime.exe"));
		assert_eq!(shell_app_runtime_path_in(Some(OsStr::new(""))), Path::new(r"C:\Windows\System32\ShellAppRuntime.exe"));
		assert_eq!(shell_app_runtime_path_in(Some(OsStr::new(r"D:\Win"))), Path::new(r"D:\Win\System32\ShellAppRuntime.exe"));

	}
}

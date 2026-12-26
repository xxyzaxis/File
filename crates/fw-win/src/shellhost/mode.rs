use std::path::PathBuf;

use crate::startup::command::path_key;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellMode {
	Beside,
	Shell,
}

impl ShellMode {
	pub fn name(self) -> &'static str {
		match self {
			ShellMode::Beside => "beside",
			ShellMode::Shell => "shell",
		}
	}

	pub fn parse(S: &str) -> Option<ShellMode> {
		match S.trim().to_ascii_lowercase().as_str() {
			"beside" => Some(ShellMode::Beside),
			"shell" => Some(ShellMode::Shell),
			_ => None,
		}
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
	pub class: String,
	pub program: String,
	pub path: Option<String>,
	pub pid: u32,
	pub own_process: bool,
}

pub fn decide(ShellWindowOwner: Option<&Owner>, WindowsDir: &str) -> ShellMode {

	let Some(O) = ShellWindowOwner else { return ShellMode::Shell };
	if O.own_process {
		return ShellMode::Shell;
	}
	let Explorer = path_key(&format!("{}\\explorer.exe", WindowsDir.trim_end_matches(['\\', '/'])));
	let IsExplorer = match &O.path {
		Some(P) => path_key(P) == Explorer,
		None => O.program.eq_ignore_ascii_case("explorer.exe"),
	};
	if IsExplorer { ShellMode::Beside } else { ShellMode::Shell }

}

pub fn shell_window_owner() -> Option<Owner> {

	use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
	let H = unsafe { GetShellWindow() };
	if H.0.is_null() {
		return None;
	}
	Some(owner_of(H.0 as isize))

}

pub fn tray_window_owner() -> Option<Owner> {

	use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
	use windows::core::w;
	let H = unsafe { FindWindowW(w!("Shell_TrayWnd"), windows::core::PCWSTR::null()) }.ok()?;
	if H.0.is_null() {
		return None;
	}
	Some(owner_of(H.0 as isize))

}

pub fn owner_of(Hwnd: isize) -> Owner {

	use windows::Win32::Foundation::{CloseHandle, HWND};
	use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
	use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowThreadProcessId};
	use windows::core::PWSTR;
	let H = HWND(Hwnd as *mut _);
	let mut Class = [0u16; 128];
	let N = unsafe { GetClassNameW(H, &mut Class) };
	let Class = String::from_utf16_lossy(&Class[..N.max(0) as usize]);
	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
	let mut Path: Option<String> = None;
	if Pid != 0
		&& let Ok(P) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) }
	{
		let mut Buf = vec![0u16; 1024];
		let mut Len = Buf.len() as u32;
		if unsafe { QueryFullProcessImageNameW(P, PROCESS_NAME_FORMAT(0), PWSTR(Buf.as_mut_ptr()), &mut Len) }.is_ok() {
			Path = Some(String::from_utf16_lossy(&Buf[..Len as usize]));
		}
		let _ = unsafe { CloseHandle(P) };
	}
	let Program = Path.as_deref().and_then(|P| PathBuf::from(P).file_name().map(|N| N.to_string_lossy().into_owned())).unwrap_or_default();
	Owner { class: Class, program: Program, path: Path, pid: Pid, own_process: Pid != 0 && Pid == unsafe { GetCurrentProcessId() } }

}

pub fn hide_app_runtime_desktop() -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, IsWindowVisible, SW_HIDE, ShowWindowAsync};
	let H = unsafe { GetShellWindow() };
	if H.0.is_null() || !unsafe { IsWindowVisible(H) }.as_bool() {
		return false;
	}
	let O = owner_of(H.0 as isize);
	if O.own_process || !O.program.eq_ignore_ascii_case("ShellAppRuntime.exe") {
		return false;
	}
	unsafe { ShowWindowAsync(H, SW_HIDE) }.as_bool()

}

pub fn detect() -> ShellMode {
	decide(shell_window_owner().as_ref(), &crate::startup::system::windows_dir())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn owner(Program: &str, Path: Option<&str>, Own: bool) -> Owner {
		Owner { class: "Progman".into(), program: Program.into(), path: Path.map(str::to_string), pid: 1234, own_process: Own }
	}

	#[test]
	fn explorer_owning_the_shell_window_is_beside() {

		let O = owner("explorer.exe", Some(r"C:\Windows\explorer.exe"), false);
		assert_eq!(decide(Some(&O), r"C:\Windows"), ShellMode::Beside);
		let O = owner("EXPLORER.EXE", Some(r"c:\windows\Explorer.EXE"), false);
		assert_eq!(decide(Some(&O), r"C:\Windows\"), ShellMode::Beside);
		let O = owner("explorer.exe", Some(r"\\?\C:\Windows\explorer.exe"), false);
		assert_eq!(decide(Some(&O), r"C:\Windows"), ShellMode::Beside);

	}

	#[test]
	fn nobody_owning_it_is_shell() {
		assert_eq!(decide(None, r"C:\Windows"), ShellMode::Shell);
	}

	#[test]
	fn another_program_or_ourselves_owning_it_is_shell() {

		assert_eq!(decide(Some(&owner("cairodesktop.exe", Some(r"C:\Cairo\CairoDesktop.exe"), false)), r"C:\Windows"), ShellMode::Shell);
		assert_eq!(decide(Some(&owner("foldwick.exe", Some(r"C:\x\foldwick.exe"), true)), r"C:\Windows"), ShellMode::Shell);
		assert_eq!(decide(Some(&owner("explorer.exe", Some(r"C:\Windows\explorer.exe"), true)), r"C:\Windows"), ShellMode::Shell);

	}

	#[test]
	fn a_program_called_explorer_in_another_folder_is_not_explorer() {
		assert_eq!(decide(Some(&owner("explorer.exe", Some(r"D:\tools\explorer.exe"), false)), r"C:\Windows"), ShellMode::Shell);
	}

	#[test]
	fn an_owner_whose_path_could_not_be_read_is_judged_by_its_name() {

		assert_eq!(decide(Some(&owner("explorer.exe", None, false)), r"C:\Windows"), ShellMode::Beside);
		assert_eq!(decide(Some(&owner("", None, false)), r"C:\Windows"), ShellMode::Shell);
		assert_eq!(decide(Some(&owner("other.exe", None, false)), r"C:\Windows"), ShellMode::Shell);

	}

	#[test]
	fn the_mode_argument_is_understood_and_named() {

		assert_eq!(ShellMode::parse("shell"), Some(ShellMode::Shell));
		assert_eq!(ShellMode::parse(" Beside "), Some(ShellMode::Beside));
		assert_eq!(ShellMode::parse("both"), None);
		assert_eq!((ShellMode::Beside.name(), ShellMode::Shell.name()), ("beside", "shell"));

	}

	#[test]
	fn the_real_check_returns_without_side_effects() {

		let _ = detect();
		let _ = tray_window_owner();

	}
}

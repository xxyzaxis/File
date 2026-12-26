use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
	Done,
	Declined,
	Failed,
}

pub fn offered_for(Dir: &Path) -> bool {

	let s = Dir.to_string_lossy();
	let B = s.as_bytes();
	B.len() >= 3 && B[0].is_ascii_alphabetic() && B[1] == b':' && B[2] == b'\\' && !s.contains('"')

}

pub fn icacls_args(Dir: &Path, Sid: &str) -> Option<String> {

	if !offered_for(Dir) || !Sid.starts_with("S-1-") || !Sid[4..].chars().all(|c| c.is_ascii_digit() || c == '-') {
		return None;
	}
	let mut path = Dir.to_string_lossy().into_owned();
	if path.ends_with('\\') {
		path.push('.');
	}
	Some(format!("\"{path}\" /grant *{Sid}:(OI)(CI)RX"))

}

pub fn grant_read(Dir: &Path) -> Outcome {

	use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
	use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
	use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
	use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
	use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
	use windows::core::{PCWSTR, w};

	let Some(Sid) = crate::dock::startuser::current_sid() else { return Outcome::Failed };
	let Some(Args) = icacls_args(Dir, &Sid) else { return Outcome::Failed };
	let mut Sys = [0u16; 260];
	let N = unsafe { GetSystemDirectoryW(Some(&mut Sys)) } as usize;
	if N == 0 || N >= Sys.len() {
		return Outcome::Failed;
	}
	let Exe = crate::wide::wide(Path::new(&String::from_utf16_lossy(&Sys[..N])).join("icacls.exe"));
	let Args = crate::wide::wide(&Args);
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: SEE_MASK_NOCLOSEPROCESS,
		lpVerb: w!("runas"),
		lpFile: PCWSTR(Exe.as_ptr()),
		lpParameters: PCWSTR(Args.as_ptr()),
		nShow: SW_HIDE.0,
		..Default::default()
	};
	unsafe {
		if let Err(e) = ShellExecuteExW(&mut Info) {
			return if e.code() == ERROR_CANCELLED.to_hresult() { Outcome::Declined } else { Outcome::Failed };
		}
		if Info.hProcess.is_invalid() {
			return Outcome::Failed;
		}
		let Waited = WaitForSingleObject(Info.hProcess, 30_000);
		let mut Code = 1u32;
		let IsOk = Waited == WAIT_OBJECT_0 && GetExitCodeProcess(Info.hProcess, &mut Code).is_ok() && Code == 0;
		let _ = CloseHandle(Info.hProcess);
		if IsOk { Outcome::Done } else { Outcome::Failed }
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_folders_on_a_local_drive_letter_are_offered() {

		assert!(offered_for(Path::new(r"C:\Windows\Temp")));
		assert!(offered_for(Path::new(r"d:\")));
		assert!(!offered_for(Path::new(r"\\server\share\x")));
		assert!(!offered_for(Path::new(r"\\?\C:\Windows")));
		assert!(!offered_for(Path::new("shell:RecycleBinFolder")));
		assert!(!offered_for(Path::new("C:")));

	}

	#[test]
	fn the_folder_is_quoted_and_the_account_named_by_its_sid() {

		let Sid = "S-1-5-21-1-2-3-1001";
		assert_eq!(icacls_args(Path::new(r"C:\Windows\Temp"), Sid).unwrap(), r#""C:\Windows\Temp" /grant *S-1-5-21-1-2-3-1001:(OI)(CI)RX"#);
		assert_eq!(icacls_args(Path::new(r"E:\"), Sid).unwrap(), r#""E:\." /grant *S-1-5-21-1-2-3-1001:(OI)(CI)RX"#);
		assert_eq!(icacls_args(Path::new(r"C:\with space\x"), Sid).unwrap(), r#""C:\with space\x" /grant *S-1-5-21-1-2-3-1001:(OI)(CI)RX"#);

	}

	#[test]
	fn nothing_odd_reaches_the_command_line() {

		assert!(icacls_args(Path::new(r"C:\x"), "Everyone").is_none());
		assert!(icacls_args(Path::new(r"C:\x"), "S-1-5-21 /T").is_none());
		assert!(icacls_args(Path::new(r"\\nas\share"), "S-1-5-21-1").is_none());

	}
}

use std::path::{Path, PathBuf};

pub fn lies_in(Exe: &Path, Dir: &Path) -> bool {

	let (Exe, Dir) = (Exe.to_string_lossy().to_lowercase(), Dir.to_string_lossy().to_lowercase());
	let Dir = Dir.trim_end_matches(['\\', '/']);
	!Dir.is_empty() && Exe.len() > Dir.len() + 1 && Exe.starts_with(Dir) && matches!(Exe.as_bytes()[Dir.len()], b'\\' | b'/')

}

pub fn running_in(Dir: &Path) -> Vec<(u32, PathBuf)> {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
	use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
	let mut Out = Vec::new();
	unsafe {
		let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Out };
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut More = Process32FirstW(Snap, &mut E).is_ok();
		while More {
			if let Ok(P) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, E.th32ProcessID) {
				let mut Buf = [0u16; 1024];
				let mut Len = Buf.len() as u32;
				if QueryFullProcessImageNameW(P, PROCESS_NAME_WIN32, windows::core::PWSTR(Buf.as_mut_ptr()), &mut Len).is_ok() {
					let Exe = PathBuf::from(String::from_utf16_lossy(&Buf[..Len as usize]));
					if lies_in(&Exe, Dir) {
						Out.push((E.th32ProcessID, Exe));
					}
				}
				let _ = CloseHandle(P);
			}
			More = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
	}
	Out

}

pub fn end_in(Dir: &Path, Wait: std::time::Duration) -> usize {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject};
	let mut Ended = 0;
	for (Pid, Exe) in running_in(Dir) {
		unsafe {
			let Ok(P) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, Pid) else { continue };
			if TerminateProcess(P, 1).is_ok() {
				Ended += 1;
				log::info!("ended {} ({Pid}) before its folder is removed", Exe.display());
				let _ = WaitForSingleObject(P, Wait.as_millis().min(u32::MAX as u128) as u32);
			}
			let _ = CloseHandle(P);
		}
	}
	Ended

}

#[cfg(test)]
mod tests {
	use super::lies_in;
	use std::path::Path;

	#[test]
	fn a_program_lies_in_its_folder_and_not_in_a_folder_of_a_longer_name() {

		let Dir = Path::new(r"C:\Users\me\AppData\Roaming\foldwick\addons\hyperdownload");
		assert!(lies_in(Path::new(r"C:\Users\me\AppData\Roaming\foldwick\addons\hyperdownload\hyperdownload.exe"), Dir));
		assert!(lies_in(Path::new(r"c:\users\ME\appdata\roaming\foldwick\addons\HyperDownload\bin\x.exe"), Dir));
		assert!(lies_in(Path::new(r"C:\Users\me\AppData\Roaming\foldwick\addons\hyperdownload\a.exe"), Path::new(r"C:\Users\me\AppData\Roaming\foldwick\addons\hyperdownload\")));
		assert!(!lies_in(Path::new(r"C:\Users\me\AppData\Roaming\foldwick\addons\hyperdownload2\x.exe"), Dir));
		assert!(!lies_in(Path::new(r"C:\Users\me\AppData\Roaming\foldwick\addons\hyperdownload"), Dir));
		assert!(!lies_in(Path::new(r"C:\x.exe"), Path::new("")));

	}
}

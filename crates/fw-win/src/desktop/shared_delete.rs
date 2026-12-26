use std::path::{Component, Path, PathBuf};

pub const ARG: &str = "--delete-shared-desktop";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
	Done,
	Declined,
	Failed,
}

pub fn is_direct_child(path: &Path, Dir: &Path) -> bool {

	let Norm = |P: &Path| P.to_string_lossy().replace('/', "\\").trim_start_matches(r"\\?\").trim_end_matches('\\').to_lowercase();
	let (P, D) = (Norm(path), Norm(Dir));
	let Some(Rest) = P.strip_prefix(&D) else { return false };
	let Some(Name) = Rest.strip_prefix('\\') else { return false };
	if Name.is_empty() || Name.contains('\\') || Name == "." || Name == ".." {
		return false;
	}
	!Path::new(&P).components().any(|c| matches!(c, Component::ParentDir | Component::CurDir))

}

pub fn command_line(Paths: &[PathBuf]) -> Option<String> {

	let mut Line = String::from(ARG);
	for P in Paths {
		let S = P.to_string_lossy();
		if S.is_empty() || S.contains('"') || S.ends_with('\\') {
			return None;
		}
		Line.push_str(" \"");
		Line.push_str(&S);
		Line.push('"');
	}
	Some(Line)

}

#[cfg(windows)]
pub fn delete_elevated(Paths: &[PathBuf]) -> Outcome {

	use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, WAIT_OBJECT_0};
	use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
	use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
	use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
	use windows::core::{PCWSTR, w};
	if Paths.is_empty() {
		return Outcome::Done;
	}
	let Some(Line) = command_line(Paths) else { return Outcome::Failed };
	let Ok(Exe) = std::env::current_exe() else { return Outcome::Failed };
	let Wide = |S: &str| S.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
	let (File, Args) = (Wide(&Exe.to_string_lossy()), Wide(&Line));
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: SEE_MASK_NOCLOSEPROCESS,
		lpVerb: w!("runas"),
		lpFile: PCWSTR(File.as_ptr()),
		lpParameters: PCWSTR(Args.as_ptr()),
		nShow: SW_HIDE.0,
		..Default::default()
	};
	unsafe {
		if let Err(E) = ShellExecuteExW(&mut Info) {
			if E.code() == ERROR_CANCELLED.to_hresult() {
				return Outcome::Declined;
			}
			log::warn!("shared desktop: the elevated delete could not start: {E}");
			return Outcome::Failed;
		}
		if Info.hProcess.is_invalid() {
			return Outcome::Failed;
		}
		let Waited = WaitForSingleObject(Info.hProcess, 60_000);
		let mut Code = 1u32;
		let IsOk = Waited == WAIT_OBJECT_0 && GetExitCodeProcess(Info.hProcess, &mut Code).is_ok() && Code == 0;
		let _ = CloseHandle(Info.hProcess);
		if !IsOk {
			log::warn!("shared desktop: the elevated delete ended with {Code} (wait {})", Waited.0);
		}
		if IsOk { Outcome::Done } else { Outcome::Failed }
	}

}

#[cfg(windows)]
pub fn helper_main(Args: &[String]) -> i32 {

	let Some(Public) = super::items::public_desktop_dir() else { return 2 };
	let mut Failed = 0;
	for A in Args {
		let P = PathBuf::from(A);
		if !is_direct_child(&P, &Public) || delete_one(&P).is_err() {
			Failed += 1;
		}
	}
	if Failed == 0 { 0 } else { 2 }

}

#[cfg(windows)]
fn delete_one(P: &Path) -> std::io::Result<()> {

	let Meta = std::fs::symlink_metadata(P)?;
	let Ft = Meta.file_type();
	if Ft.is_symlink() {
		return std::fs::remove_dir(P).or_else(|_| std::fs::remove_file(P));
	}
	if Ft.is_dir() {
		return std::fs::remove_dir_all(P);
	}
	let mut Perms = Meta.permissions();
	if Perms.readonly() {
		#[allow(clippy::permissions_set_readonly_false)]
		Perms.set_readonly(false);
		let _ = std::fs::set_permissions(P, Perms);
	}
	std::fs::remove_file(P)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_items_directly_in_the_public_desktop_are_taken() {

		assert!(is_direct_child(Path::new(r"C:\Users\Public\Desktop\Steam.lnk"), Path::new(r"C:\Users\Public\Desktop")));
		assert!(is_direct_child(Path::new(r"c:\users\public\desktop\Tools"), Path::new(r"C:\Users\Public\Desktop")), "names are compared as Windows does");
		assert!(is_direct_child(Path::new(r"\\?\C:\Users\Public\Desktop\a.lnk"), Path::new(r"C:\Users\Public\Desktop")));
		assert!(!is_direct_child(Path::new(r"C:\Users\Public\Desktop"), Path::new(r"C:\Users\Public\Desktop")), "not the folder itself");
		assert!(!is_direct_child(Path::new(r"C:\Users\Public\Desktop\Tools\x.lnk"), Path::new(r"C:\Users\Public\Desktop")), "one name below it only");
		assert!(!is_direct_child(Path::new(r"C:\Users\Public\Desktop2\a.lnk"), Path::new(r"C:\Users\Public\Desktop")), "a sibling folder is not it");
		assert!(!is_direct_child(Path::new(r"C:\Users\Public\Desktop\..\Documents"), Path::new(r"C:\Users\Public\Desktop")));
		assert!(!is_direct_child(Path::new(r"C:\Users\Public\Desktop\.."), Path::new(r"C:\Users\Public\Desktop")));
		assert!(!is_direct_child(Path::new(r"C:\Windows\System32\a.dll"), Path::new(r"C:\Users\Public\Desktop")));

	}

	#[test]
	fn the_command_line_quotes_every_path_and_refuses_what_cannot_be_quoted() {

		let P = |S: &str| PathBuf::from(S);
		assert_eq!(
			command_line(&[P(r"C:\Users\Public\Desktop\Google Chrome.lnk"), P(r"C:\Users\Public\Desktop\VLC.lnk")]).as_deref(),
			Some(r#"--delete-shared-desktop "C:\Users\Public\Desktop\Google Chrome.lnk" "C:\Users\Public\Desktop\VLC.lnk""#)
		);
		assert_eq!(command_line(&[P(r#"C:\Users\Public\Desktop\a" --x"#)]), None);
		assert_eq!(command_line(&[P(r"C:\Users\Public\Desktop\Tools\")]), None);
		assert_eq!(command_line(&[P("")]), None);

	}
}

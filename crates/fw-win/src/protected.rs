use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::{DELETE, FILE_ATTRIBUTE_HIDDEN, FILE_FLAG_DELETE_ON_CLOSE};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::PCWSTR;

#[derive(Debug)]
pub struct Blocked;

impl std::fmt::Display for Blocked {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str("blocked by Controlled folder access")
	}
}

impl std::error::Error for Blocked {}

fn is_on() -> bool {
	[
		r"SOFTWARE\Microsoft\Windows Defender\Windows Defender Exploit Guard\Controlled Folder Access",
		r"SOFTWARE\Policies\Microsoft\Windows Defender\Windows Defender Exploit Guard\Controlled Folder Access",
	]
	.into_iter()
	.any(|Key| {
		let (Key, Name) = (crate::wide::wide(Key), crate::wide::wide("EnableControlledFolderAccess"));
		let mut V = 0u32;
		let mut Len = size_of::<u32>() as u32;
		let R = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, PCWSTR(Key.as_ptr()), PCWSTR(Name.as_ptr()), RRF_RT_REG_DWORD, None, Some((&raw mut V).cast()), Some(&mut Len)) };
		R.is_ok() && V == 1
	})
}

pub fn refused(Dir: &Path, E: &std::io::Error) -> bool {
	E.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) && Dir.is_dir() && is_on()
}

pub fn refuses(Dir: &Path) -> bool {

	if !is_on() {
		return false;
	}
	let Probe = Dir.join(format!(".foldwick-{}.tmp", std::process::id()));
	std::fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.access_mode(GENERIC_WRITE.0 | DELETE.0)
		.attributes(FILE_ATTRIBUTE_HIDDEN.0)
		.custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
		.open(Probe)
		.is_err_and(|E| refused(Dir, &E))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_folder_that_takes_new_files_is_not_called_protected() {

		let Dir = std::env::temp_dir().join(format!("fw-protected-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		assert!(!refuses(&Dir));
		assert_eq!(std::fs::read_dir(&Dir).unwrap().count(), 0, "the file it tries with is gone again");
		let Failure = |Code| std::io::Error::from_raw_os_error(Code);
		assert!(!refused(&Dir, &Failure(5)));
		assert!(!refused(&Dir, &Failure(3)));
		std::fs::remove_dir_all(&Dir).unwrap();
		assert!(!refused(&Dir, &Failure(2)));

	}

	#[test]
	#[ignore = "needs Controlled folder access to be on"]
	fn a_protected_folder_says_that_it_is_protected() {

		let Dir = Path::new(r"C:\Users\Public\Documents");
		assert!(refuses(Dir));
		assert!(crate::fileops::new_folder(Dir, "fw-protected").unwrap_err().is::<Blocked>());
		assert!(crate::fileops::new_text_file(Dir, "fw-protected").unwrap_err().is::<Blocked>());
		use crate::fileops::{Tracker, Transfer};
		let From = std::env::temp_dir().join(format!("fw-protected-from-{}", std::process::id()));
		std::fs::create_dir_all(From.join("fw-full")).unwrap();
		std::fs::create_dir_all(From.join("fw-empty")).unwrap();
		std::fs::write(From.join("fw-one.txt"), b"x").unwrap();
		std::fs::write(From.join("fw-full").join("a.txt"), b"x").unwrap();
		for Kind in [Transfer::Copy, Transfer::Move] {
			for Name in ["fw-one.txt", "fw-full", "fw-empty"] {
				let Tracker = std::sync::Arc::new(Tracker::new(Box::new(|_, _, _| {}), Default::default()));
				let E = crate::fastcopy::transfer(Kind, &[From.join(Name)], Dir, Tracker.clone()).unwrap_err();
				assert!(E.is::<Blocked>(), "{Name}: {E:#}");
				assert!(Tracker.results.lock().unwrap().is_empty(), "nothing to undo");
				assert!(From.join(Name).exists() && !Dir.join(Name).exists());
			}
		}
		std::fs::remove_dir_all(&From).unwrap();

	}
}

use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::{
	CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::FSCTL_SET_REPARSE_POINT;
use windows::core::PCWSTR;

pub fn point(Link: &Path, Target: &Path) -> anyhow::Result<()> {

	let Data = reparse_data(Target)?;
	let Made = match std::fs::create_dir(Link) {
		Ok(()) => true,
		Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => false,
		Err(E) => return Err(E.into()),
	};
	let Set = write(Link, &Data);
	if Set.is_err() && Made {
		let _ = std::fs::remove_dir(Link);
	}
	Set

}

fn write(Link: &Path, Data: &[u8]) -> anyhow::Result<()> {

	let Name = crate::wide::wide(Link);
	unsafe {
		let H = CreateFileW(
			PCWSTR(Name.as_ptr()),
			GENERIC_WRITE.0,
			FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
			None,
			OPEN_EXISTING,
			FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
			None,
		)?;
		let R = DeviceIoControl(H, FSCTL_SET_REPARSE_POINT, Some(Data.as_ptr() as *const _), Data.len() as u32, None, 0, None, None);
		let _ = CloseHandle(H);
		R?;
	}
	Ok(())

}

fn reparse_data(Target: &Path) -> anyhow::Result<Vec<u8>> {

	use std::os::windows::ffi::OsStrExt;
	let Shown: Vec<u16> = Target.as_os_str().encode_wide().collect();
	let Drive = Shown.first().is_some_and(|c| u8::try_from(*c).is_ok_and(|c| c.is_ascii_alphabetic()));
	if !Drive || Shown.get(1) != Some(&(b':' as u16)) || Shown.get(2) != Some(&(b'\\' as u16)) || Shown.contains(&0) {
		anyhow::bail!("a junction needs a full path with a drive letter: {}", Target.display());
	}
	let mut Kept: Vec<u16> = r"\??\".encode_utf16().collect();
	Kept.extend_from_slice(&Shown);
	let Bytes = |N: usize| u16::try_from(N * 2).map_err(|_| anyhow::anyhow!("the path is too long for a junction"));
	let (KeptLen, ShownLen) = (Bytes(Kept.len())?, Bytes(Shown.len())?);
	let ShownAt = Bytes(Kept.len() + 1)?;
	let DataLen = Bytes(4 + Kept.len() + 1 + Shown.len() + 1)?;
	let mut Out = Vec::with_capacity(8 + DataLen as usize);
	Out.extend_from_slice(&0xA000_0003u32.to_le_bytes());
	for V in [DataLen, 0, 0, KeptLen, ShownAt, ShownLen] {
		Out.extend_from_slice(&V.to_le_bytes());
	}
	for c in Kept.iter().chain([&0]).chain(Shown.iter()).chain([&0]) {
		Out.extend_from_slice(&c.to_le_bytes());
	}
	Ok(Out)

}

#[cfg(test)]
mod tests {
	use super::point;
	use std::path::Path;

	#[test]
	fn a_junction_leads_to_its_folder_and_is_turned_to_another_in_place() {

		let Dir = std::env::temp_dir().join(format!("fw-junction-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		let (One, Two) = (Dir.join("1.0"), Dir.join("2.0 ğ"));
		for (D, T) in [(&One, "one"), (&Two, "two")] {
			std::fs::create_dir_all(D).unwrap();
			std::fs::write(D.join("v.txt"), T).unwrap();
		}
		let Link = Dir.join("current");
		point(&Link, &One).unwrap();
		assert_eq!(std::fs::read_to_string(Link.join("v.txt")).unwrap(), "one");
		assert_eq!(std::fs::read_link(&Link).unwrap(), One, "read back as it was given");
		point(&Link, &Two).unwrap();
		assert_eq!(std::fs::read_to_string(Link.join("v.txt")).unwrap(), "two");
		std::fs::remove_dir(&Link).unwrap();
		assert!(Two.join("v.txt").is_file());
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_folder_with_files_in_it_is_not_turned_into_a_junction() {

		let Dir = std::env::temp_dir().join(format!("fw-junction-full-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("target")).unwrap();
		std::fs::create_dir_all(Dir.join("mine")).unwrap();
		std::fs::write(Dir.join("mine").join("a.txt"), "a").unwrap();
		assert!(point(&Dir.join("mine"), &Dir.join("target")).is_err());
		assert_eq!(std::fs::read_to_string(Dir.join("mine").join("a.txt")).unwrap(), "a");
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn only_a_full_path_with_a_drive_letter_is_taken() {

		for Bad in ["", "current", r"C:current", r"\\server\share\x", r"\\?\C:\x"] {
			assert!(super::reparse_data(Path::new(Bad)).is_err(), "{Bad}");
		}
		assert!(super::reparse_data(Path::new(r"C:\x")).is_ok());

	}
}

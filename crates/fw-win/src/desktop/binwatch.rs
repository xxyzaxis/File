use std::path::PathBuf;

use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows::core::PCWSTR;

pub fn fixed_letters(Mask: u32, IsFixed: impl Fn(char) -> bool) -> Vec<char> {
	(0..26u32).filter(|I| Mask & (1 << I) != 0).map(|I| (b'A' + I as u8) as char).filter(|c| IsFixed(*c)).collect()
}

pub fn bin_dirs(Letters: &[char], Sid: &str) -> Vec<PathBuf> {
	Letters.iter().map(|L| PathBuf::from(format!("{L}:\\$Recycle.Bin\\{Sid}"))).collect()
}

pub fn pluggable(Bus: Option<crate::drives::Bus>, Removable: bool) -> bool {

	use crate::drives::Bus;
	Removable || matches!(Bus, Some(Bus::Usb | Bus::Sd))

}

pub fn existing_bin_dirs() -> Vec<PathBuf> {

	let Some(Sid) = crate::dock::startuser::current_sid() else { return Vec::new() };
	let Letters = fixed_letters(unsafe { GetLogicalDrives() }, |c| {
		let Root: Vec<u16> = format!("{c}:\\").encode_utf16().chain(std::iter::once(0)).collect();
		if unsafe { GetDriveTypeW(PCWSTR(Root.as_ptr())) } != 3 {
			return false;
		}
		let Disk = crate::drives::disk_info(std::path::Path::new(&format!("{c}:\\")));
		!pluggable(Disk.bus, Disk.removable)
	});
	bin_dirs(&Letters, &Sid).into_iter().filter(|d| d.is_dir()).collect()

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_usb_or_sd_disk_is_pluggable_an_internal_one_is_not() {

		use crate::drives::Bus;
		assert!(pluggable(Some(Bus::Usb), false), "a USB disk Windows counts as fixed");
		assert!(pluggable(Some(Bus::Sd), false));
		assert!(pluggable(None, true), "a disk that says it is removable");
		assert!(!pluggable(Some(Bus::Nvme), false));
		assert!(!pluggable(Some(Bus::Sata), false));
		assert!(!pluggable(None, false), "nothing known: watched as before");

	}

	#[test]
	fn letters_come_from_the_mask_and_only_fixed_ones_stay() {

		let Mask = (1 << 2) | (1 << 3) | (1 << 5);
		assert_eq!(fixed_letters(Mask, |c| c != 'D'), vec!['C', 'F']);
		assert!(fixed_letters(0, |_| true).is_empty());
		assert_eq!(fixed_letters(1 << 25, |_| true), vec!['Z']);

	}

	#[test]
	fn the_bin_folder_is_the_users_own_on_each_drive() {

		let d = bin_dirs(&['C', 'E'], "S-1-5-21-1-2-3-1001");
		assert_eq!(d, vec![PathBuf::from(r"C:\$Recycle.Bin\S-1-5-21-1-2-3-1001"), PathBuf::from(r"E:\$Recycle.Bin\S-1-5-21-1-2-3-1001")]);
		assert!(bin_dirs(&[], "S-1").is_empty());

	}

	#[test]
	fn the_real_lookup_only_lists_folders_and_never_fails() {

		let Dirs = existing_bin_dirs();
		assert!(Dirs.iter().all(|d| d.is_dir()));

	}
}

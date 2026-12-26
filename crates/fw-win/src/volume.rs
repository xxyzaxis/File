use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{CMF_NORMAL, CMINVOKECOMMANDINFO, IContextMenu, IShellFolder, SHBindToParent, SHParseDisplayName};
use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, SW_SHOWNORMAL};
use windows::core::{PCSTR, PCWSTR, s};

use crate::shell::ensure_com;
use crate::wide::{from_wide, wide};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeInfo {
	pub root: PathBuf,
	pub label: String,
	pub filesystem: String,
	pub serial: u32,
	pub total: u64,
	pub free: u64,
	pub drive_type: String,
}

impl VolumeInfo {
	pub fn serial_string(&self) -> String {
		format!("{:04X}-{:04X}", self.serial >> 16, self.serial & 0xFFFF)
	}
}

pub fn drive_type_name(T: u32) -> &'static str {
	match T {
		2 => "Çıkarılabilir Disk",
		3 => "Yerel Disk",
		4 => "Ağ Sürücüsü",
		5 => "Optik Sürücü (CD/DVD)",
		6 => "RAM Disk",
		1 => "Bağlı Değil",
		_ => "Bilinmiyor",
	}
}

pub fn volume_info(Root: &Path) -> anyhow::Result<VolumeInfo> {

	let mut R = Root.to_string_lossy().to_string();
	if !R.ends_with('\\') {
		R.push('\\');
	}
	let W = wide(&R);
	let DriveType = drive_type_name(unsafe { GetDriveTypeW(PCWSTR(W.as_ptr())) }).to_string();
	let mut Label = [0u16; 261];
	let mut Fs = [0u16; 261];
	let mut Serial = 0u32;
	let HasVol = unsafe {
		GetVolumeInformationW(PCWSTR(W.as_ptr()), Some(&mut Label), Some(&mut Serial), None, None, Some(&mut Fs))
	};
	let (mut Free, mut Total) = (0u64, 0u64);
	if HasVol.is_ok() {
		unsafe {
			let _ = GetDiskFreeSpaceExW(PCWSTR(W.as_ptr()), Some(&mut Free), Some(&mut Total), None);
		}
	} else if DriveType != "Optik Sürücü (CD/DVD)" {
		HasVol?;
	}
	Ok(VolumeInfo {
		root: PathBuf::from(R),
		label: from_wide(&Label),
		filesystem: from_wide(&Fs),
		serial: Serial,
		total: Total,
		free: Free,
		drive_type: DriveType,
	})

}

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
	fn drop(&mut self) {
		if !self.0.is_null() {
			unsafe { CoTaskMemFree(Some(self.0 as *const _)) }
		}
	}
}

pub fn set_label(Root: &Path, Label: &str) -> std::io::Result<()> {

	use windows::Win32::Storage::FileSystem::SetVolumeLabelW;
	let mut R = Root.to_string_lossy().into_owned();
	if !R.ends_with('\\') {
		R.push('\\');
	}
	let (Wr, Wl) = (crate::wide::wide(&R), crate::wide::wide(Label));
	let Label = if Label.is_empty() { windows::core::PCWSTR::null() } else { windows::core::PCWSTR(Wl.as_ptr()) };
	unsafe { SetVolumeLabelW(windows::core::PCWSTR(Wr.as_ptr()), Label) }.map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xffff))

}

pub fn bitlocker_state(Letter: char) -> Option<u32> {

	use windows::Win32::System::Com::StructuredStorage::PropVariantToUInt32;
	use windows::Win32::UI::Shell::PropertiesSystem::{GPS_DEFAULT, IPropertyStore, PSGetPropertyKeyFromName, SHGetPropertyStoreFromParsingName};
	use windows::core::w;
	ensure_com();
	let Root = wide(&format!("{Letter}:\\"));
	unsafe {
		let Store: IPropertyStore = SHGetPropertyStoreFromParsingName(PCWSTR(Root.as_ptr()), None, GPS_DEFAULT).ok()?;
		let mut Key = Default::default();
		PSGetPropertyKeyFromName(w!("System.Volume.BitLockerProtection"), &mut Key).ok()?;
		let V = Store.GetValue(&Key).ok()?;
		PropVariantToUInt32(&V).ok()
	}

}

pub fn bitlocker_locked(Letter: char) -> bool {
	bitlocker_state(Letter) == Some(6)
}

pub fn bitlocker_unlock_prompt(Letter: char) -> std::io::Result<()> {

	let System = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
	std::process::Command::new(System.join("System32").join("bdeunlock.exe")).arg(format!("{Letter}:")).status().map(|_| ())

}

pub fn removable_drives() -> Vec<(char, String)> {

	let Mask = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
	(0..26u32)
		.filter(|I| Mask & (1 << I) != 0)
		.filter_map(|I| {
			let Letter = (b'A' + I as u8) as char;
			let Root = format!("{Letter}:\\");
			let Rw = wide(&Root);
			let T = unsafe { GetDriveTypeW(PCWSTR(Rw.as_ptr())) };
			if T != 2 && !(T == 3 && crate::drives::external_bus(Letter)) {
				return None;
			}
			volume_info(Path::new(&Root)).ok().map(|V| (Letter, V.label))
		})
		.collect()

}

pub fn may_eject(DriveType: u32, External: bool) -> bool {
	matches!(DriveType, 2 | 5) || (DriveType == 3 && External)
}

pub fn eject(DriveLetter: char) -> anyhow::Result<()> {

	let Letter = DriveLetter.to_ascii_uppercase();
	anyhow::ensure!(Letter.is_ascii_uppercase(), crate::tr::tr("Geçersiz sürücü harfi"));
	let Root = format!("{Letter}:\\");
	let Rw = wide(&Root);
	let T = unsafe { GetDriveTypeW(PCWSTR(Rw.as_ptr())) };
	anyhow::ensure!(may_eject(T, T == 3 && crate::drives::external_bus(Letter)), crate::tr::tr("{letter}: sürücüsü çıkarılabilir değil").replace("{letter}", &Letter.to_string()));
	if T == 3 {
		return crate::device_eject::eject(Letter);
	}

	ensure_com();
	unsafe {
		let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
		SHParseDisplayName(PCWSTR(Rw.as_ptr()), None, &mut pidl, 0, None)?;
		let pidl = Pidl(pidl);
		let mut Child: *mut ITEMIDLIST = std::ptr::null_mut();
		let Parent: IShellFolder = SHBindToParent(pidl.0, Some(&mut Child))?;
		let Cm: IContextMenu = Parent.GetUIObjectOf(HWND::default(), &[Child as *const ITEMIDLIST], None)?;
		let Menu = CreatePopupMenu()?;
		let Res = (|| -> anyhow::Result<()> {
			Cm.QueryContextMenu(Menu, 0, 1, 0x7FFF, CMF_NORMAL).ok()?;
			let Info = CMINVOKECOMMANDINFO {
				cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
				fMask: 0x0000_0400,
				lpVerb: PCSTR(s!("eject").as_ptr()),
				nShow: SW_SHOWNORMAL.0,
				..Default::default()
			};
			Cm.InvokeCommand(&Info)?;
			Ok(())
		})();
		let _ = DestroyMenu(Menu);
		Res
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn c_drive_info() {

		let V = volume_info(Path::new("C:\\")).unwrap();
		assert_eq!(V.drive_type, "Yerel Disk");
		assert!(V.total > 0 && V.free <= V.total);
		assert!(!V.filesystem.is_empty());
		assert_eq!(V.serial_string().len(), 9);

	}

	#[test]
	fn an_external_disk_may_be_ejected_and_an_internal_one_may_not() {

		assert!(may_eject(2, false), "a USB stick, a card");
		assert!(may_eject(5, false), "a disc drive");
		assert!(may_eject(3, true), "an external hard disk: fixed, on an outside bus (issue 622)");
		assert!(!may_eject(3, false), "an internal disk");
		assert!(!may_eject(4, false) && !may_eject(4, true), "a network drive");
		assert!(!may_eject(0, true) && !may_eject(1, true));

	}

	#[test]
	fn the_drives_offered_for_removal_are_the_ones_eject_takes() {
		for (Letter, _) in removable_drives() {
			let Rw = wide(&format!("{Letter}:\\"));
			let T = unsafe { GetDriveTypeW(PCWSTR(Rw.as_ptr())) };
			assert!(may_eject(T, T == 3 && crate::drives::external_bus(Letter)), "{Letter}: is offered but eject refuses it");
			assert_ne!(Letter, 'C', "the system disk is offered for removal");
		}
	}

	#[test]
	fn eject_rejects_fixed_drive() {
		assert!(eject('C').is_err());
	}
}

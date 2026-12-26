use std::path::PathBuf;

use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::core::PCWSTR;

use crate::wide::{from_wide, wide};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
	Fixed,
	Removable,
	Network,
	Optical,
	RamDisk,
	Unknown,
}

#[derive(Debug, Clone)]
pub struct Drive {
	pub root: PathBuf,
	pub letter: char,
	pub label: String,
	pub kind: DriveKind,
	pub total: u64,
	pub free: u64,
	pub fs: String,
	pub external: bool,
	pub no_media: bool,
}

impl Drive {
	pub fn display_name(&self) -> String {

		let Label = if self.label.is_empty() {
			match self.kind {
				DriveKind::Removable => "USB Sürücü",
				DriveKind::Network => "Ağ Sürücüsü",
				DriveKind::Optical => "DVD Sürücü",
				_ => "Yerel Disk",
			}
			.to_string()
		} else {
			self.label.clone()
		};
		format!("{Label} ({}:)", self.letter)

	}
	pub fn used_fraction(&self) -> f32 {
		if self.total == 0 { 0.0 } else { 1.0 - self.free as f32 / self.total as f32 }
	}
}

pub fn letter_bit(Letter: char) -> Option<u32> {

	let L = Letter.to_ascii_uppercase();
	L.is_ascii_uppercase().then(|| 1u32 << (L as u8 - b'A'))

}

pub fn mask_of_letters<S: AsRef<str>>(Letters: &[S]) -> u32 {
	Letters.iter().filter_map(|s| s.as_ref().trim().chars().next().and_then(letter_bit)).fold(0, |M, B| M | B)
}

pub fn letters_of_mask(Mask: u32) -> Vec<char> {
	(0..26u8).filter(|I| Mask & (1 << I) != 0).map(|I| (b'A' + I) as char).collect()
}

static HIDDEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn set_hidden(Mask: u32) {
	HIDDEN.store(Mask, std::sync::atomic::Ordering::Relaxed);
}

pub fn hidden() -> u32 {
	HIDDEN.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn policy_hidden() -> u32 {

	let Read = |Root: &windows_registry::Key| Root.open(r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer").ok().and_then(|K| K.get_u32("NoDrives").ok()).unwrap_or(0);
	(Read(windows_registry::CURRENT_USER) | Read(windows_registry::LOCAL_MACHINE)) & 0x03FF_FFFF

}

pub fn visible_drives() -> Vec<Drive> {
	list_drives_except(hidden() | policy_hidden()).into_iter().filter(|d| !d.no_media).collect()
}

pub fn letter_present(Letter: char) -> bool {

	let L = Letter.to_ascii_uppercase();
	L.is_ascii_uppercase() && unsafe { GetLogicalDrives() } & (1 << (L as u32 - 'A' as u32)) != 0

}

pub fn winfsp_installed() -> bool {

	let Dll = if cfg!(target_arch = "aarch64") { "winfsp-a64.dll" } else { "winfsp-x64.dll" };
	[r"SOFTWARE\WOW6432Node\WinFsp", r"SOFTWARE\WinFsp"].iter().any(|Key| {
		windows_registry::LOCAL_MACHINE.open(*Key).and_then(|K| K.get_string("InstallDir"))
			.map(PathBuf::from).is_ok_and(|Dir| Dir.is_absolute() && Dir.join("bin").join(Dll).is_file())
	})

}

fn free_letters(Present: u32, Reserved: u32) -> Vec<char> {

	if Present == 0 { return Vec::new(); }
	('D'..='Z').rev().filter(|&c| (Present | Reserved) & letter_bit(c).unwrap() == 0).collect()

}

pub fn free_mount_letters(Reserved: u32) -> Vec<char> {

	let Remembered = windows_registry::CURRENT_USER.open("Network")
		.and_then(|K| K.keys().map(|Keys| Keys.filter(|Key| Key.len() == 1)
			.filter_map(|Key| Key.chars().next().and_then(letter_bit)).fold(0, |M, Bit| M | Bit)))
		.unwrap_or_default();
	free_letters(drive_mask(), Reserved | Remembered | hidden() | policy_hidden())

}

pub fn list_drives() -> Vec<Drive> {
	list_drives_except(0)
}

fn list_drives_except(Skip: u32) -> Vec<Drive> {

	let Mask = unsafe { GetLogicalDrives() } & !Skip;
	let Letters: Vec<(char, DriveKind)> = (0..26u32)
		.filter(|I| Mask & (1 << I) != 0)
		.map(|I| {
			let Letter = (b'A' + I as u8) as char;
			(Letter, kind_of(Letter))
		})
		.collect();
	let Asks: Vec<_> = Letters
		.iter()
		.map(|&(Letter, Kind)| {
			let (Tx, Rx) = std::sync::mpsc::channel();
			let _ = std::thread::Builder::new().name("drive info".into()).spawn(move || {
				let _ = Tx.send(volume_of(Letter, Kind));
			});
			Rx
		})
		.collect();
	let Deadline = std::time::Instant::now() + NETWORK_WAIT;
	let mut Drives: Vec<Drive> = Letters
		.into_iter()
		.zip(Asks)
		.map(|((Letter, Kind), Rx)| {
			let Got = if Kind == DriveKind::Network { Rx.recv_timeout(Deadline.saturating_duration_since(std::time::Instant::now())).ok() } else { Rx.recv().ok() };
			Got.unwrap_or_else(|| {
				if Kind == DriveKind::Network {
					log::info!("drives: {Letter}: did not answer in time (a network drive whose server is away?), listed without its name");
				}
				Drive { root: PathBuf::from(format!("{Letter}:\\")), letter: Letter, label: String::new(), kind: Kind, total: 0, free: 0, fs: String::new(), external: false, no_media: false }
			})
		})
		.collect();
	if Drives.iter().any(|d| d.kind == DriveKind::Network) {
		let Mapped = mapped_drives();
		for d in Drives.iter_mut().filter(|d| d.kind == DriveKind::Network) {
			if let Some(Name) = Mapped.iter().find(|(L, _)| *L == d.letter).and_then(|(_, Share)| mapped_label(Share).or_else(|| share_label(Share))) {
				d.label = Name;
			}
		}
	}
	add_remembered(&mut Drives, Mask | Skip, &remembered_mappings());
	Drives

}

pub fn remembered_mappings() -> Vec<(char, String)> {

	let Ok(Net) = windows_registry::CURRENT_USER.open("Network") else { return Vec::new() };
	let Ok(Keys) = Net.keys() else { return Vec::new() };
	Keys.filter_map(|K| {
		let mut c = K.chars();
		let L = c.next()?.to_ascii_uppercase();
		if c.next().is_some() || !L.is_ascii_uppercase() {
			return None;
		}
		let Share = Net.open(&K).ok()?.get_string("RemotePath").ok()?;
		Some((L, Share))
	})
	.collect()

}

pub fn waiting_mapping(Letter: char) -> bool {
	!letter_present(Letter) && remembered_mappings().iter().any(|(L, _)| L.eq_ignore_ascii_case(&Letter))
}

fn add_remembered(Drives: &mut Vec<Drive>, Taken: u32, Remembered: &[(char, String)]) {

	for (Letter, Share) in Remembered {
		let Some(Bit) = letter_bit(*Letter) else { continue };
		if Taken & Bit != 0 || Drives.iter().any(|d| d.letter == *Letter) {
			continue;
		}
		let Label = mapped_label(Share).or_else(|| share_label(Share)).unwrap_or_default();
		Drives.push(Drive { root: PathBuf::from(format!("{Letter}:\\")), letter: *Letter, label: Label, kind: DriveKind::Network, total: 0, free: 0, fs: String::new(), external: false, no_media: false });
	}
	Drives.sort_by_key(|d| d.letter);

}

pub fn share_label(Share: &str) -> Option<String> {

	let Rest = Share.strip_prefix(r"\\")?;
	let (Server, path) = Rest.split_once('\\')?;
	let Name = path.trim_end_matches('\\').rsplit('\\').next().filter(|N| !N.is_empty())?;
	(!Server.is_empty()).then(|| format!(r"{Name} (\\{Server})"))

}

fn mount_point_key(Share: &str) -> String {
	format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2\{}", Share.replace('\\', "#"))
}

pub fn mapped_label(Share: &str) -> Option<String> {
	windows_registry::CURRENT_USER.open(mount_point_key(Share)).ok()?.get_string("_LabelFromReg").ok().filter(|L| !L.trim().is_empty())
}

pub fn set_mapped_label(Share: &str, Label: &str) -> std::io::Result<()> {

	let Key = windows_registry::CURRENT_USER.create(mount_point_key(Share)).map_err(std::io::Error::other)?;
	let Label = Label.trim();
	if Label.is_empty() || share_label(Share).as_deref() == Some(Label) {
		let _ = Key.remove_value("_LabelFromReg");
	} else {
		Key.set_string("_LabelFromReg", Label).map_err(std::io::Error::other)?;
	}
	Ok(())

}

pub fn share_of(Letter: char) -> Option<String> {
	mapped_drives().into_iter().find(|(L, _)| L.eq_ignore_ascii_case(&Letter)).map(|(_, s)| s)
}

const NETWORK_WAIT: std::time::Duration = std::time::Duration::from_millis(400);

pub(crate) fn kind_of(Letter: char) -> DriveKind {

	let w = wide(&format!("{Letter}:\\"));
	match unsafe { GetDriveTypeW(PCWSTR(w.as_ptr())) } {
		2 => DriveKind::Removable,
		3 => DriveKind::Fixed,
		4 => DriveKind::Network,
		5 => DriveKind::Optical,
		6 => DriveKind::RamDisk,
		_ => DriveKind::Unknown,
	}

}

pub fn mapped_drives() -> Vec<(char, String)> {

	use windows::Win32::NetworkManagement::WNet::WNetGetConnectionW;
	let Letters = letters_of_mask(unsafe { GetLogicalDrives() });
	Letters
		.into_iter()
		.filter(|&L| kind_of(L) == DriveKind::Network)
		.filter_map(|L| {
			let Local = wide(&format!("{L}:"));
			let mut Buf = vec![0u16; 1024];
			let mut Len = Buf.len() as u32;
			let R = unsafe { WNetGetConnectionW(PCWSTR(Local.as_ptr()), Some(windows::core::PWSTR(Buf.as_mut_ptr())), &mut Len) };
			(R.0 == 0).then(|| (L, from_wide(&Buf)))
		})
		.collect()

}

pub fn is_network_path(P: &std::path::Path) -> bool {

	let s = P.to_string_lossy();
	let s = match s.strip_prefix(r"\\?\UNC\") {
		Some(Rest) => format!(r"\\{Rest}"),
		None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(),
	};
	if s.starts_with(r"\\") {
		return true;
	}
	let mut c = s.chars();
	matches!((c.next(), c.next()), (Some(l), Some(':')) if l.is_ascii_alphabetic() && kind_of(l) == DriveKind::Network)

}

pub fn space_of(Root: &std::path::Path) -> Option<(u64, u64)> {

	let w = wide(Root);
	let (mut Free, mut Total) = (0u64, 0u64);
	unsafe { GetDiskFreeSpaceExW(PCWSTR(w.as_ptr()), Some(&mut Free), Some(&mut Total), None) }.ok()?;
	Some((Free, Total))

}

pub fn label_and_fs_of(Root: &std::path::Path) -> Option<(String, String)> {

	let w = wide(Root);
	let mut Label = [0u16; 261];
	let mut Fs = [0u16; 261];
	unsafe { GetVolumeInformationW(PCWSTR(w.as_ptr()), Some(&mut Label), None, None, None, Some(&mut Fs)) }.ok()?;
	Some((from_wide(&Label), from_wide(&Fs)))

}

fn volume_of(Letter: char, Kind: DriveKind) -> Drive {

	let Root = format!("{Letter}:\\");
	let w = wide(&Root);
	let mut Label = [0u16; 261];
	let mut Fs = [0u16; 261];
	let Asked = unsafe { GetVolumeInformationW(PCWSTR(w.as_ptr()), Some(&mut Label), None, None, None, Some(&mut Fs)) };
	let HasVol = Asked.is_ok();
	let NoMedia = Kind == DriveKind::Removable && Asked.as_ref().is_err_and(|e| is_no_media_hresult(e.code()));
	let (mut Free, mut Total) = (0u64, 0u64);
	if HasVol {
		unsafe {
			let _ = GetDiskFreeSpaceExW(PCWSTR(w.as_ptr()), Some(&mut Free), Some(&mut Total), None);
		}
	}
	let External = Kind == DriveKind::Fixed && external_bus(Letter);
	Drive { root: PathBuf::from(Root), letter: Letter, label: from_wide(&Label), kind: Kind, total: Total, free: Free, fs: from_wide(&Fs), external: External, no_media: NoMedia }

}

fn is_no_media_hresult(Code: windows::core::HRESULT) -> bool {
	Code == windows::Win32::Foundation::ERROR_NOT_READY.to_hresult()
		|| Code == windows::Win32::Foundation::ERROR_NO_MEDIA_IN_DRIVE.to_hresult()
}

pub(crate) fn has_no_media(Letter: char) -> bool {

	let Root = format!("{Letter}:\\");
	let w = wide(&Root);
	unsafe { GetVolumeInformationW(PCWSTR(w.as_ptr()), None, None, None, None, None) }.is_err_and(|e| {
		let c = e.code();
		is_no_media_hresult(c) || c == windows::Win32::Foundation::ERROR_INVALID_PARAMETER.to_hresult()
	})

}

pub fn external_bus(Letter: char) -> bool {

	let Q = [0u32.to_le_bytes(), 0u32.to_le_bytes(), [0; 4]].concat();
	storage_query(std::path::Path::new(&format!("{Letter}:\\")), &Q, 1024).and_then(|d| u32_at(&d, 28)).is_some_and(|B| matches!(B, 4 | 7 | 12 | 13))

}

#[cfg(test)]
mod tests {
	use super::{letter_bit, letters_of_mask, list_drives_except, mask_of_letters, policy_hidden};

	#[test]
	fn remembered_mappings_without_a_letter_are_listed() {

		let Present = |L: char| super::Drive { root: format!("{L}:\\").into(), letter: L, label: String::new(), kind: super::DriveKind::Fixed, total: 1, free: 1, fs: String::new(), external: false, no_media: false };
		let mut Drives = vec![Present('C'), Present('Y')];
		let Taken = letter_bit('C').unwrap() | letter_bit('Y').unwrap() | letter_bit('X').unwrap();
		let Remembered = [('Z', r"\\nas-fw-test-2294\media".to_string()), ('Y', r"\\nas\y".to_string()), ('X', r"\\nas\hidden".to_string())];
		super::add_remembered(&mut Drives, Taken, &Remembered);
		let Letters: Vec<char> = Drives.iter().map(|d| d.letter).collect();
		assert_eq!(Letters, ['C', 'Y', 'Z']);
		let Z = &Drives[2];
		assert_eq!(Z.kind, super::DriveKind::Network);
		assert_eq!(Z.label, r"media (\\nas-fw-test-2294)");
		assert_eq!(Z.root, std::path::PathBuf::from(r"Z:\"));
		assert_eq!(Drives[1].kind, super::DriveKind::Fixed, "a connected letter keeps what it is");

	}

	#[test]
	fn mounts_skip_used_reserved_and_system_letters() {

		let c = letter_bit('C').unwrap();
		assert_eq!(super::free_letters(c, 0)[0], 'Z');
		assert_eq!(super::free_letters(c | mask_of_letters(&["Z", "X"]), mask_of_letters(&["Y", "W"]))[0], 'V');
		assert_eq!(super::free_letters(c, !15), ['D']);
		assert!(super::free_letters(c, !7).is_empty());
		assert!(super::free_letters(0, 0).is_empty());

	}

	#[test]
	fn hidden_drives_are_a_mask_of_their_letters() {

		assert_eq!(letter_bit('A'), Some(1));
		assert_eq!(letter_bit('c'), Some(4));
		assert_eq!(letter_bit('Z'), Some(1 << 25));
		assert_eq!(letter_bit('1'), None);
		assert_eq!(letter_bit('ç'), None);
		assert_eq!(mask_of_letters(&["V", "c:", " Z:\\ ", "", "9", "é"]), (1 << 21) | 4 | (1 << 25));
		assert_eq!(mask_of_letters::<&str>(&[]), 0);
		assert_eq!(letters_of_mask((1 << 21) | 4 | 1), ['A', 'C', 'V']);
		assert!(letters_of_mask(0).is_empty());
		let Letters: Vec<String> = letters_of_mask(0b1010_0100).into_iter().map(String::from).collect();
		assert_eq!(mask_of_letters(&Letters), 0b1010_0100);

	}

	#[test]
	fn a_hidden_drive_is_left_out_of_the_list() {

		let All: Vec<char> = list_drives_except(0).into_iter().map(|d| d.letter).collect();
		let Some(&First) = All.first() else { return };
		let Without: Vec<char> = list_drives_except(letter_bit(First).unwrap()).into_iter().map(|d| d.letter).collect();
		assert_eq!(Without, All[1..]);
		assert!(list_drives_except(0x03FF_FFFF).is_empty(), "every letter hidden: nothing is listed");
		assert_eq!(policy_hidden() & !0x03FF_FFFF, 0);

	}

	#[test]
	fn slow_places() {

		use std::path::Path;
		assert!(super::slow_to_read(Path::new(r"\\nas\share\film.mkv")));
		assert!(super::slow_to_read(Path::new(r"\\?\UNC\nas\share\film.mkv")));
		assert!(!super::slow_to_read(&std::env::temp_dir()));
		assert!(!super::slow_to_read(Path::new(r"C:\Windows\notepad.exe")));

	}

	#[test]
	fn has_c_drive() {

		let d = super::list_drives();
		let c = d.iter().find(|d| d.letter == 'C').expect("C: exists");
		assert!(c.total > 0 && c.free <= c.total);

	}
}

pub fn is_removable(path: &std::path::Path) -> bool {

	let s = path.to_string_lossy();
	let B = s.as_bytes();
	if B.len() < 2 || B[1] != b':' {
		return false;
	}
	let Root = crate::wide::wide(format!("{}:\\", B[0] as char));
	unsafe { GetDriveTypeW(PCWSTR(Root.as_ptr())) == 2 }

}

pub fn slow_to_read(path: &std::path::Path) -> bool {

	if crate::localized::is_network(path) {
		return true;
	}
	let s = path.to_string_lossy();
	let Letter = match s.as_bytes() {
		[L, b':', ..] => Some(*L),
		[b'\\', b'\\', b'?', b'\\', L, b':', ..] => Some(*L),
		_ => None,
	};
	if let Some(L) = Letter {
		let Root = crate::wide::wide(format!("{}:\\", L as char));
		if matches!(unsafe { GetDriveTypeW(PCWSTR(Root.as_ptr())) }, 2 | 5) {
			return true;
		}
	}
	use std::os::windows::fs::MetadataExt;
	std::fs::metadata(path).is_ok_and(|M| M.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) != 0)

}

pub fn drive_mask() -> u32 {
	unsafe { GetLogicalDrives() }
}

pub fn seek_penalty(path: &std::path::Path) -> Option<bool> {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
	use windows::Win32::System::IO::DeviceIoControl;
	use windows::Win32::System::Ioctl::{
		DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_PROPERTY_QUERY,
		StorageDeviceSeekPenaltyProperty,
	};
	let s = path.to_str()?;
	let B = s.as_bytes();
	if B.len() < 2 || B[1] != b':' || !B[0].is_ascii_alphabetic() {
		return None;
	}
	let Dev = crate::wide::wide(format!(r"\\.\{}:", B[0] as char));
	unsafe {
		let H = CreateFileW(
			windows::core::PCWSTR(Dev.as_ptr()),
			0,
			FILE_SHARE_READ | FILE_SHARE_WRITE,
			None,
			OPEN_EXISTING,
			FILE_FLAGS_AND_ATTRIBUTES(0),
			None,
		)
		.map_err(|e| log::debug!("seek_penalty open: {e}"))
		.ok()?;
		let Q = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
		let mut d = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
		let mut Got = 0u32;
		let IsOk = DeviceIoControl(
			H,
			IOCTL_STORAGE_QUERY_PROPERTY,
			Some(&Q as *const _ as *const _),
			std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
			Some(&mut d as *mut _ as *mut _),
			std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
			Some(&mut Got),
			None,
		);
		let _ = CloseHandle(H);
		IsOk.map_err(|e| log::debug!("seek_penalty ioctl: {e}")).ok()?;
		Some(d.IncursSeekPenalty)
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
	Nvme,
	Sata,
	Usb,
	Sd,
	Raid,
	Spaces,
	Scsi,
	Virtual,
	Other(u32),
}

impl Bus {
	fn from_raw(v: u32) -> Bus {
		match v {
			17 => Bus::Nvme,
			11 | 3 => Bus::Sata,
			7 => Bus::Usb,
			12 | 13 => Bus::Sd,
			8 => Bus::Raid,
			16 => Bus::Spaces,
			1 | 10 => Bus::Scsi,
			14 | 15 => Bus::Virtual,
			v => Bus::Other(v),
		}
	}
}

#[derive(Debug, Clone, Default)]
pub struct DiskInfo {
	pub bus: Option<Bus>,
	pub model: Option<String>,
	pub seek_penalty: Option<bool>,
	pub removable: bool,
	pub host_memory_buffer_kib: Option<(u32, u32)>,
}

impl DiskInfo {
	pub fn dramless(&self) -> Option<bool> {
		self.host_memory_buffer_kib.map(|(Preferred, Min)| Preferred > 0 || Min > 0)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DiskKind {
	Hdd,
	SataSsd,
	NvmeSsd,
	DramlessSsd,
	UsbStick,
	Network,
	Unknown,
}

impl DiskKind {
	pub const CHOICES: [DiskKind; 6] = [DiskKind::Hdd, DiskKind::SataSsd, DiskKind::NvmeSsd, DiskKind::DramlessSsd, DiskKind::UsbStick, DiskKind::Network];
}

pub fn disk_kind(path: &std::path::Path) -> DiskKind {

	if is_network_path(path) || crate::localized::is_network(path) {
		return DiskKind::Network;
	}
	kind_from(&disk_info(path))

}

pub fn kind_from(I: &DiskInfo) -> DiskKind {
	match (I.seek_penalty, I.bus, I.removable) {
		(Some(true), _, _) => DiskKind::Hdd,
		(_, _, true) => DiskKind::UsbStick,
		(None, Some(Bus::Usb), _) => DiskKind::Hdd,
		(_, Some(Bus::Nvme), _) if I.dramless() == Some(true) => DiskKind::DramlessSsd,
		(_, Some(Bus::Nvme), _) => DiskKind::NvmeSsd,
		(Some(false), _, _) => DiskKind::SataSsd,
		_ => DiskKind::Unknown,
	}
}

#[cfg(test)]
mod disk_kind_tests {
	use super::{Bus, DiskInfo, DiskKind, kind_from};

	#[test]
	fn what_windows_says_becomes_a_kind() {

		let d = |Seek, Bus, Removable, Hmb| DiskInfo { seek_penalty: Seek, bus: Bus, removable: Removable, host_memory_buffer_kib: Hmb, model: None };
		assert_eq!(kind_from(&d(Some(true), Some(Bus::Sata), false, None)), DiskKind::Hdd);
		assert_eq!(kind_from(&d(None, Some(Bus::Usb), false, None)), DiskKind::Hdd, "a USB enclosure that doesn't say");
		assert_eq!(kind_from(&d(None, Some(Bus::Usb), true, None)), DiskKind::UsbStick);
		assert_eq!(kind_from(&d(Some(false), Some(Bus::Nvme), false, Some((0, 0)))), DiskKind::NvmeSsd);
		assert_eq!(kind_from(&d(Some(false), Some(Bus::Nvme), false, Some((65536, 3292)))), DiskKind::DramlessSsd);
		assert_eq!(kind_from(&d(Some(false), Some(Bus::Sata), false, None)), DiskKind::SataSsd);
		assert_eq!(kind_from(&d(Some(false), Some(Bus::Usb), false, None)), DiskKind::SataSsd, "a USB SSD that says so");
		assert_eq!(kind_from(&d(None, None, false, None)), DiskKind::Unknown);

	}
}

fn storage_query(path: &std::path::Path, Input: &[u8], OutLen: usize) -> Option<Vec<u8>> {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
	use windows::Win32::System::IO::DeviceIoControl;
	use windows::Win32::System::Ioctl::IOCTL_STORAGE_QUERY_PROPERTY;
	let s = path.to_str()?;
	let B = s.strip_prefix(r"\\?\").unwrap_or(s).as_bytes();
	if B.len() < 2 || B[1] != b':' || !B[0].is_ascii_alphabetic() {
		return None;
	}
	let Dev = crate::wide::wide(format!(r"\\.\{}:", B[0] as char));
	let mut Out = vec![0u8; OutLen.max(Input.len())];
	unsafe {
		let H = CreateFileW(windows::core::PCWSTR(Dev.as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?;
		let mut Got = 0u32;
		let IsOk = DeviceIoControl(
			H,
			IOCTL_STORAGE_QUERY_PROPERTY,
			Some(Input.as_ptr() as *const _),
			Input.len() as u32,
			Some(Out.as_mut_ptr() as *mut _),
			Out.len() as u32,
			Some(&mut Got),
			None,
		);
		let _ = CloseHandle(H);
		IsOk.map_err(|e| log::debug!("storage query: {e}")).ok()?;
		Out.truncate(Got as usize);
	}
	Some(Out)

}

fn u32_at(B: &[u8], At: usize) -> Option<u32> {
	B.get(At..At + 4).map(|X| u32::from_le_bytes([X[0], X[1], X[2], X[3]]))
}

pub fn disk_info(path: &std::path::Path) -> DiskInfo {

	let mut Info = DiskInfo { seek_penalty: seek_penalty(path), removable: is_removable(path), ..Default::default() };
	let Q = [0u32.to_le_bytes(), 0u32.to_le_bytes(), [0; 4]].concat();
	if let Some(d) = storage_query(path, &Q, 1024) {
		Info.bus = u32_at(&d, 28).map(Bus::from_raw);
		Info.removable |= d.get(10).is_some_and(|&R| R != 0);
		if let Some(Off) = u32_at(&d, 16).filter(|&O| O > 0 && (O as usize) < d.len()) {
			let Name: Vec<u8> = d[Off as usize..].iter().take_while(|&&c| c != 0).copied().collect();
			let Name = String::from_utf8_lossy(&Name).trim().to_string();
			Info.model = (!Name.is_empty()).then_some(Name);
		}
	}
	if Info.bus == Some(Bus::Nvme) {
		Info.host_memory_buffer_kib = nvme_host_memory_buffer(path);
	}
	Info

}

fn nvme_host_memory_buffer(path: &std::path::Path) -> Option<(u32, u32)> {

	let mut Q = Vec::with_capacity((8 + 40u32 + 4096u32) as usize);
	Q.extend_from_slice(&49u32.to_le_bytes());
	Q.extend_from_slice(&0u32.to_le_bytes());
	for v in [3u32, 1, 1, 0, 40u32, 4096u32, 0, 0, 0, 0] {
		Q.extend_from_slice(&v.to_le_bytes());
	}
	Q.resize((8 + 40u32 + 4096u32) as usize, 0);
	let d = storage_query(path, &Q, Q.len())?;
	let DataAt = 8 + u32_at(&d, 8 + 16)? as usize;
	let Hmpre = u32_at(&d, DataAt + 272)?;
	let Hmmin = u32_at(&d, DataAt + 276)?;
	Some((Hmpre * 4, Hmmin * 4))

}

#[cfg(test)]
mod network_tests {
	use super::is_network_path;

	#[test]
	fn a_mapped_share_is_named_as_explorer_names_it() {

		assert_eq!(super::share_label(r"\\nas\media").as_deref(), Some(r"media (\\nas)"));
		assert_eq!(super::share_label(r"\\RADNIK\d\").as_deref(), Some(r"d (\\RADNIK)"));
		assert_eq!(super::share_label(r"\\srv\data\projects").as_deref(), Some(r"projects (\\srv)"));
		assert_eq!(super::share_label(r"C:\x"), None);
		assert_eq!(super::share_label(r"\\srv"), None);
		assert_eq!(super::mount_point_key(r"\\nas\media"), r"Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2\##nas#media");

	}
	use std::path::Path;

	#[test]
	fn shares_are_on_the_network_and_the_system_drive_is_not() {

		assert!(is_network_path(Path::new(r"\\server\share\folder")));
		assert!(is_network_path(Path::new(r"\\?\UNC\server\share")));
		let Sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
		assert!(!is_network_path(Path::new(&format!(r"{Sys}\Windows"))));
		assert!(!is_network_path(Path::new(&format!(r"\\?\{Sys}\Windows"))));
		assert!(!is_network_path(Path::new("relative")));

	}
}

#[cfg(test)]
mod seek_tests {
	#[test]
	fn system_drive_answers() {

		let Sys = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
		let _ = super::seek_penalty(std::path::Path::new(&format!("{Sys}\\")));
		assert_eq!(super::seek_penalty(std::path::Path::new(r"\\server\share")), None);

	}
}

use std::os::windows::fs::MetadataExt;
use std::path::Path;

use windows::Win32::Storage::FileSystem::{
	CreateFileW, DecryptFileW, EncryptFileW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_READONLY, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAGS_AND_ATTRIBUTES,
	FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetCompressedFileSizeW, GetDiskFreeSpaceW, GetVolumeInformationW, GetVolumePathNameW,
	INVALID_FILE_SIZE, OPEN_EXISTING, SetFileAttributesW,
};
use windows::Win32::UI::Shell::{ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR, ASSOCSTR_FRIENDLYAPPNAME, ASSOCSTR_FRIENDLYDOCNAME, AssocQueryStringW};
use windows::core::{PCWSTR, PWSTR, w};

use crate::wide::{from_wide, wide};

#[derive(Debug, Clone, Default)]
pub struct Info {
	pub is_dir: bool,
	pub size: u64,
	pub size_on_disk: Option<u64>,
	pub created_ms: i64,
	pub modified_ms: i64,
	pub accessed_ms: i64,
	pub attrs: u32,
	pub opens_with: Option<String>,
	pub type_name: Option<String>,
}

fn ms(t: std::io::Result<std::time::SystemTime>) -> i64 {
	t.ok()
		.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
		.map(|D| D.as_millis() as i64)
		.unwrap_or(0)
}

pub fn keeping_access_time<T>(path: &Path, Read: impl FnOnce() -> T) -> T {

	use std::os::windows::fs::OpenOptionsExt;
	let Keeper = std::fs::OpenOptions::new().access_mode(0x80 | 0x100).share_mode(7).custom_flags(0x0200_0000).open(path).ok();
	let Before = Keeper.as_ref().and_then(|F| F.metadata().ok()).and_then(|M| M.accessed().ok());
	let Out = Read();
	if let (Some(F), Some(Before)) = (Keeper.as_ref(), Before)
		&& F.metadata().ok().and_then(|M| M.accessed().ok()).is_some_and(|Now| Now != Before)
	{
		let _ = F.set_times(std::fs::FileTimes::new().set_accessed(Before));
	}
	Out

}

pub fn info(path: &Path) -> std::io::Result<Info> {

	let mut info = info_for_totals(path)?;
	if !info.is_dir {
		info.opens_with = opens_with(path);
		info.type_name = type_name(path);
	}
	Ok(info)

}

pub fn info_for_totals(path: &Path) -> std::io::Result<Info> {

	let M = std::fs::metadata(path)?;
	let IsDir = M.is_dir();
	Ok(Info {
		is_dir: IsDir,
		size: if IsDir { 0 } else { M.len() },
		size_on_disk: if IsDir { None } else { size_on_disk(path, M.len()) },
		created_ms: ms(M.created()),
		modified_ms: ms(M.modified()),
		accessed_ms: ms(M.accessed()),
		attrs: M.file_attributes(),
		opens_with: None,
		type_name: None,
	})

}

pub fn size_on_disk(path: &Path, Size: u64) -> Option<u64> {

	let Raw = if crate::netprobe::on_router_share(path) { Size } else { held_bytes(path)? };
	let Cluster = cluster_size(path).unwrap_or(4096).max(1);
	Some(Raw.div_ceil(Cluster) * Cluster)

}

pub fn held_bytes(path: &Path) -> Option<u64> {

	if crate::netprobe::on_router_share(path) {
		return None;
	}
	let W = wide(path);
	let mut High = 0u32;
	let Low = unsafe { GetCompressedFileSizeW(PCWSTR(W.as_ptr()), Some(&mut High)) };
	if Low == INVALID_FILE_SIZE && unsafe { windows::Win32::Foundation::GetLastError() }.0 != 0 {
		return None;
	}
	Some(((High as u64) << 32) | Low as u64)

}

fn cluster_size(path: &Path) -> Option<u64> {

	let Root = path.ancestors().last()?.to_path_buf();
	let mut R = Root.to_string_lossy().to_string();
	if !R.ends_with('\\') {
		R.push('\\');
	}
	let W = wide(R);
	let (mut Spc, mut Bps, mut Free, mut Total) = (0u32, 0u32, 0u32, 0u32);
	unsafe { GetDiskFreeSpaceW(PCWSTR(W.as_ptr()), Some(&mut Spc), Some(&mut Bps), Some(&mut Free), Some(&mut Total)) }.ok()?;
	Some(Spc as u64 * Bps as u64)

}

pub fn opens_with(path: &Path) -> Option<String> {
	assoc_string(path, ASSOCSTR_FRIENDLYAPPNAME, w!("open"))
}

pub fn type_name(path: &Path) -> Option<String> {
	assoc_string(path, ASSOCSTR_FRIENDLYDOCNAME, PCWSTR::null())
}

fn assoc_string(path: &Path, What: ASSOCSTR, Verb: PCWSTR) -> Option<String> {

	let Ext = wide(format!(".{}", fw_core::openrules::type_ext(path)?));
	let mut Buf = [0u16; 1024];
	let mut Len = Buf.len() as u32;
	unsafe {
		AssocQueryStringW(ASSOCF_INIT_IGNOREUNKNOWN, What, PCWSTR(Ext.as_ptr()), Verb, Some(PWSTR(Buf.as_mut_ptr())), &mut Len).ok().ok()?;
	}
	Some(from_wide(&Buf)).filter(|S| !S.trim().is_empty())

}

fn zone_stream(path: &Path) -> std::ffi::OsString {

	let mut S = path.as_os_str().to_owned();
	S.push(":Zone.Identifier");
	S

}

pub fn zone_blocked(path: &Path) -> bool {
	std::fs::read(zone_stream(path)).is_ok_and(|B| {
		let Text = if B.starts_with(&[0xff, 0xfe]) {
			String::from_utf16_lossy(&B[2..].chunks_exact(2).map(|C| u16::from_le_bytes([C[0], C[1]])).collect::<Vec<_>>())
		} else {
			String::from_utf8_lossy(&B).into_owned()
		};
		Text.lines().any(|L| L.trim().strip_prefix("ZoneId=").and_then(|V| V.trim().parse::<u32>().ok()).is_some_and(|Z| Z >= 3))
	})
}

pub fn streams(path: &Path) -> Vec<(String, u64)> {

	use windows::Win32::Storage::FileSystem::{FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard, WIN32_FIND_STREAM_DATA};
	let mut Out = Vec::new();
	let W = wide(path);
	let mut Data = WIN32_FIND_STREAM_DATA::default();
	unsafe {
		let Ok(H) = FindFirstStreamW(PCWSTR(W.as_ptr()), FindStreamInfoStandard, &mut Data as *mut _ as *mut _, Some(0)) else { return Out };
		loop {
			let Raw = from_wide(&Data.cStreamName);
			if let Some(Name) = stream_name(&Raw) {
				Out.push((Name.to_string(), Data.StreamSize.max(0) as u64));
			}
			if FindNextStreamW(H, &mut Data as *mut _ as *mut _).is_err() {
				break;
			}
		}
		let _ = FindClose(H);
	}
	Out

}

fn stream_name(Raw: &str) -> Option<&str> {

	let Rest = Raw.strip_prefix(':')?;
	let Name = Rest.split(':').next().unwrap_or(Rest);
	(!Name.is_empty()).then_some(Name)

}

pub fn mark_downloaded(path: &Path, From: &str) -> std::io::Result<()> {

	let From: String = From.chars().filter(|C| !C.is_control()).collect();
	std::fs::write(zone_stream(path), format!("[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl={From}\r\n"))

}

pub fn unblock(path: &Path) -> std::io::Result<()> {
	match std::fs::remove_file(zone_stream(path)) {
		Err(E) if E.kind() == std::io::ErrorKind::NotFound => Ok(()),
		R => R,
	}
}

pub fn set_flags(path: &Path, Readonly: Option<bool>, Hidden: Option<bool>) -> std::io::Result<()> {

	let Cur = std::fs::metadata(path)?.file_attributes();
	let mut a = Cur;
	let mut Put = |Bit: u32, On: Option<bool>| match On {
		Some(true) => a |= Bit,
		Some(false) => a &= !Bit,
		None => {}
	};
	Put(FILE_ATTRIBUTE_READONLY.0, Readonly);
	Put(FILE_ATTRIBUTE_HIDDEN.0, Hidden);
	if a == Cur {
		return Ok(());
	}
	let W = wide(path);
	unsafe { SetFileAttributesW(PCWSTR(W.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(a)) }.map_err(|E| std::io::Error::from_raw_os_error(E.code().0 & 0xFFFF))

}

pub const ARCHIVE: u32 = 0x20;
pub const NOT_INDEXED: u32 = 0x2000;
pub const COMPRESSED: u32 = 0x800;
pub const ENCRYPTED: u32 = 0x4000;

const SETTABLE: u32 = 0x1u32 | 0x2u32 | ARCHIVE | NOT_INDEXED;

fn os_err(E: windows::core::Error) -> std::io::Error {
	std::io::Error::from_raw_os_error(E.code().0 & 0xFFFF)
}

pub fn set_attrs(path: &Path, Set: u32, Clear: u32) -> std::io::Result<()> {
	set_attrs_changed(path, Set, Clear).map(|_| ())
}

fn set_attrs_changed(path: &Path, Set: u32, Clear: u32) -> std::io::Result<bool> {

	let Cur = std::fs::symlink_metadata(path)?.file_attributes();
	let a = (Cur & !(Clear & SETTABLE)) | (Set & SETTABLE);
	if a == Cur {
		return Ok(false);
	}
	let a = if a == 0 { 0x80 } else { a };
	let W = wide(path);
	unsafe { SetFileAttributesW(PCWSTR(W.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(a)) }.map_err(os_err)?;
	Ok(true)

}

pub fn set_attrs_tree(Dir: &Path, Set: u32, Clear: u32, Cancel: &dyn Fn() -> bool) -> std::io::Result<usize> {

	let mut Changed = 0usize;
	if Cancel() {
		return Ok(0);
	}
	if set_attrs_changed(Dir, Set, Clear)? {
		Changed += 1;
	}
	if std::fs::symlink_metadata(Dir)?.file_attributes() & 0x400u32 != 0 {
		return Ok(Changed);
	}
	let mut Stack = vec![Dir.to_path_buf()];
	while let Some(D) = Stack.pop() {
		for E in std::fs::read_dir(&D)? {
			if Cancel() {
				return Ok(Changed);
			}
			let P = E?.path();
			if set_attrs_changed(&P, Set, Clear)? {
				Changed += 1;
			}
			let M = std::fs::symlink_metadata(&P)?;
			if M.is_dir() && M.file_attributes() & 0x400u32 == 0 {
				Stack.push(P);
			}
		}
	}
	Ok(Changed)

}

pub fn set_compressed(path: &Path, On: bool) -> std::io::Result<()> {

	use windows::Win32::System::IO::DeviceIoControl;
	use windows::Win32::System::Ioctl::FSCTL_SET_COMPRESSION;
	let W = wide(path);
	let H = unsafe {
		CreateFileW(
			PCWSTR(W.as_ptr()),
			0xC000_0000,
			FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
			None,
			OPEN_EXISTING,
			FILE_FLAG_BACKUP_SEMANTICS,
			None,
		)
	}
	.map_err(os_err)?;
	let Fmt: u16 = if On { 1 } else { 0 };
	let mut Ret = 0u32;
	let R = unsafe { DeviceIoControl(H, FSCTL_SET_COMPRESSION, Some(&Fmt as *const u16 as *const _), 2, None, 0, Some(&mut Ret), None) };
	let _ = unsafe { windows::Win32::Foundation::CloseHandle(H) };
	R.map_err(os_err)

}

pub fn set_encrypted(path: &Path, On: bool) -> std::io::Result<()> {

	let W = wide(path);
	if On {
		unsafe { EncryptFileW(PCWSTR(W.as_ptr())) }.map_err(os_err)
	} else {
		unsafe { DecryptFileW(PCWSTR(W.as_ptr()), None) }.map_err(os_err)
	}

}

pub fn volume_caps(path: &Path) -> (bool, bool) {

	let W = wide(path);
	let mut Root = [0u16; 261];
	if unsafe { GetVolumePathNameW(PCWSTR(W.as_ptr()), &mut Root) }.is_err() {
		return (false, false);
	}
	let mut Flags = 0u32;
	if unsafe { GetVolumeInformationW(PCWSTR(Root.as_ptr()), None, None, None, Some(&mut Flags), None) }.is_err() {
		return (false, false);
	}
	(Flags & 0x10 != 0, Flags & 0x2_0000 != 0)

}

pub fn share_of(Dir: &Path) -> Option<String> {

	let Key = windows_registry::LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Services\LanmanServer\Shares").ok()?;
	let Want = Dir.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
	for (Name, _) in Key.values().ok()? {
		if Name.ends_with('$') {
			continue;
		}
		let Ok(Lines) = Key.get_multi_string(&Name) else { continue };
		let path = Lines.iter().find_map(|L| L.strip_prefix("Path=")).map(|P| P.trim_end_matches(['\\', '/']).to_lowercase());
		if path.as_deref() == Some(Want.as_str()) {
			let Pc = std::env::var("COMPUTERNAME").unwrap_or_default();
			return Some(format!(r"\\{Pc}\{Name}"));
		}
	}
	None

}

#[cfg(test)]
mod tests {
	#[test]
	fn a_read_that_stamps_the_access_time_is_undone() {

		let Dir = std::env::temp_dir().join(format!("fw-atime-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("x.txt");
		std::fs::write(&File, b"x").unwrap();
		let Old = std::time::SystemTime::now() - std::time::Duration::from_secs(5 * 24 * 3600);
		std::fs::File::options().write(true).open(&File).unwrap().set_times(std::fs::FileTimes::new().set_accessed(Old)).unwrap();
		let Was = std::fs::metadata(&File).unwrap().accessed().unwrap();
		let Out = keeping_access_time(&File, || {
			std::fs::File::options().write(true).open(&File).unwrap().set_times(std::fs::FileTimes::new().set_accessed(std::time::SystemTime::now())).unwrap();
			7
		});
		assert_eq!(Out, 7);
		assert_eq!(std::fs::metadata(&File).unwrap().accessed().unwrap(), Was);
		assert_eq!(keeping_access_time(&Dir.join("none"), || 1), 1);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn named_streams_are_listed() {
		assert_eq!(super::stream_name(":Zone.Identifier:$DATA"), Some("Zone.Identifier"));
	}

	#[test]
	fn a_marked_file_is_blocked_until_unblocked() {

		let Dir = std::env::temp_dir().join(format!("fw-motw-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let F = Dir.join("got.exe");
		std::fs::write(&F, b"MZ").unwrap();
		assert!(!super::zone_blocked(&F));
		super::mark_downloaded(&F, "ferry://Mac\u{0}").unwrap();
		assert!(super::zone_blocked(&F));
		super::unblock(&F).unwrap();
		assert!(!super::zone_blocked(&F));
		let _ = std::fs::remove_dir_all(&Dir);
		assert_eq!(super::stream_name("::$DATA"), None);
		let F = std::env::temp_dir().join(format!("fw-streams-{}.txt", std::process::id()));
		std::fs::write(&F, b"content").unwrap();
		assert!(super::streams(&F).is_empty());
		let mut Named = F.as_os_str().to_owned();
		Named.push(":not");
		if std::fs::write(&Named, b"12345").is_ok() {
			assert_eq!(super::streams(&F), vec![("not".to_string(), 5)]);
		}
		let _ = std::fs::remove_file(&F);

	}

	#[test]
	fn archive_and_not_indexed_toggle() {

		let Dir = std::env::temp_dir().join(format!("fw-attrs-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let F = Dir.join("a.txt");
		std::fs::write(&F, b"x").unwrap();
		super::set_attrs(&F, super::NOT_INDEXED, super::ARCHIVE).unwrap();
		let a = super::info(&F).unwrap().attrs;
		assert!(a & super::NOT_INDEXED != 0 && a & super::ARCHIVE == 0);
		super::set_attrs(&F, super::ARCHIVE, super::NOT_INDEXED).unwrap();
		let a = super::info(&F).unwrap().attrs;
		assert!(a & super::NOT_INDEXED == 0 && a & super::ARCHIVE != 0);
		super::set_attrs(&F, super::COMPRESSED | super::ENCRYPTED, 0).unwrap();
		assert!(super::info(&F).unwrap().attrs & (super::COMPRESSED | super::ENCRYPTED) == 0);
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn compression_toggles_on_ntfs() {

		let Dir = std::env::temp_dir().join(format!("fw-compress-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let F = Dir.join("a.txt");
		std::fs::write(&F, vec![b'a'; 100_000]).unwrap();
		if super::volume_caps(&F).0 {
			super::set_compressed(&F, true).unwrap();
			assert!(super::info(&F).unwrap().attrs & super::COMPRESSED != 0);
			super::set_compressed(&F, false).unwrap();
			assert!(super::info(&F).unwrap().attrs & super::COMPRESSED == 0);
		}
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn attrs_tree_and_share_lookup() {

		use super::{NOT_INDEXED, info, set_attrs_tree};
		let Dir = std::env::temp_dir().join(format!("fw-attrs-tree-{}", std::process::id()));
		std::fs::create_dir_all(Dir.join("alt/derin")).unwrap();
		std::fs::write(Dir.join("a.txt"), b"x").unwrap();
		std::fs::write(Dir.join("alt/b.txt"), b"x").unwrap();
		std::fs::write(Dir.join("alt/derin/c.txt"), b"x").unwrap();
		assert_eq!(set_attrs_tree(&Dir, NOT_INDEXED, 0, &|| false).unwrap(), 6);
		assert!(info(&Dir.join("alt/derin/c.txt")).unwrap().attrs & NOT_INDEXED != 0);
		assert!(info(&Dir).unwrap().attrs & NOT_INDEXED != 0);
		assert_eq!(set_attrs_tree(&Dir, NOT_INDEXED, 0, &|| false).unwrap(), 0);
		assert_eq!(set_attrs_tree(&Dir, 0, NOT_INDEXED, &|| true).unwrap(), 0);
		assert_eq!(set_attrs_tree(&Dir, 0, NOT_INDEXED, &|| false).unwrap(), 6);
		assert_eq!(super::share_of(&Dir), None);
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn downloaded_mark_is_read_and_removed() {

		let P = std::env::temp_dir().join(format!("fw-zone-{}.exe", std::process::id()));
		std::fs::write(&P, b"MZ").unwrap();
		assert!(!super::zone_blocked(&P));
		std::fs::write(super::zone_stream(&P), "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.com/\r\n").unwrap();
		assert!(super::zone_blocked(&P));
		super::unblock(&P).unwrap();
		assert!(!super::zone_blocked(&P));
		assert_eq!(std::fs::read(&P).unwrap(), b"MZ");
		super::unblock(&P).unwrap();
		std::fs::write(super::zone_stream(&P), "[ZoneTransfer]\r\nZoneId=1\r\n").unwrap();
		assert!(!super::zone_blocked(&P));
		std::fs::remove_file(&P).unwrap();

	}

	use super::*;

	#[test]
	fn info_and_flags_roundtrip() {

		let Dir = std::env::temp_dir().join(format!("fw-fileinfo-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let F = Dir.join("a.txt");
		std::fs::write(&F, vec![b'x'; 10]).unwrap();
		let I = info(&F).unwrap();
		assert_eq!(I.size, 10);
		assert!(I.size_on_disk.unwrap() >= 10 || I.size_on_disk == Some(0));
		set_flags(&F, Some(true), Some(true)).unwrap();
		let a = info(&F).unwrap().attrs;
		assert!(a & FILE_ATTRIBUTE_READONLY.0 != 0 && a & FILE_ATTRIBUTE_HIDDEN.0 != 0);
		set_flags(&F, Some(false), Some(false)).unwrap();
		let a = info(&F).unwrap().attrs;
		assert!(a & FILE_ATTRIBUTE_READONLY.0 == 0 && a & FILE_ATTRIBUTE_HIDDEN.0 == 0);
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn totals_info_is_info_without_the_names() {

		let Dir = std::env::temp_dir().join(format!("fw-totals-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let F = Dir.join("a.txt");
		std::fs::write(&F, vec![b'x'; 5000]).unwrap();
		for P in [&F, &Dir] {
			let (Full, Light) = (info(P).unwrap(), info_for_totals(P).unwrap());
			assert_eq!(
				(Light.is_dir, Light.size, Light.size_on_disk, Light.attrs, Light.created_ms, Light.modified_ms),
				(Full.is_dir, Full.size, Full.size_on_disk, Full.attrs, Full.created_ms, Full.modified_ms)
			);
			assert_eq!((Light.opens_with, Light.type_name), (None, None));
		}
		let Full = info(&F).unwrap();
		assert_eq!((Full.opens_with, Full.type_name), (opens_with(&F), type_name(&F)));
		std::fs::remove_dir_all(&Dir).unwrap();

	}
}

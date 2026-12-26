use std::path::Path;

use fw_core::format::filetime_to_unix_ms;
use fw_core::{Entry, EntryKind, attrs};
use windows::Win32::Foundation::{
	ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND, GetLastError,
};
use windows::Win32::Storage::FileSystem::{
	FIND_FIRST_EX_FLAGS, FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExInfoStandard, FindExSearchLimitToDirectories, FindExSearchNameMatch,
	FindFirstFileExW,
	FindNextFileW, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

use crate::wide::{from_wide, long_path};

#[derive(Debug, thiserror::Error)]
pub enum ListError {
	#[error("Klasör bulunamadı")]
	NotFound,
	#[error("Erişim reddedildi")]
	AccessDenied,
	#[error("Geçersiz klasör adı")]
	InvalidName,
	#[error("Sürücü hazır değil")]
	NotReady,
	#[error("Sürücüde medya yok")]
	NoMedia,
	#[error("Ağ yolu bulunamadı")]
	NetworkPath,
	#[error("Sunucu cevap vermiyor")]
	ServerSilent,
	#[error("Listeleme hatası (kod {0})")]
	Os(u32),
	#[error("İptal edildi")]
	Cancelled,
}

impl ListError {
	pub fn is_no_media_text(Text: &str) -> bool {
		Text == "Sürücüde medya yok"
	}
}

pub fn list_dir(
	dir: &Path,
	BatchSize: usize,
	cancelled: &dyn Fn() -> bool,
	OnBatch: &mut dyn FnMut(Vec<Entry>),
) -> Result<usize, ListError> {
	match list_dir_here(dir, BatchSize, cancelled, OnBatch) {
		Err(ListError::AccessDenied) => match link_target(dir) {
			Some(Target) if Target != dir && Target.is_dir() => list_dir_here(&Target, BatchSize, cancelled, OnBatch),
			_ => Err(ListError::AccessDenied),
		},
		Result => Result,
	}
}

pub(crate) fn link_target(dir: &Path) -> Option<std::path::PathBuf> {

	let Target = std::fs::read_link(dir).ok()?;
	Some(joined_target(dir, Target))

}

fn joined_target(dir: &Path, Target: std::path::PathBuf) -> std::path::PathBuf {
	if Target.is_absolute() {
		Target
	} else {
		dir.parent().map_or(Target.clone(), |Parent| Parent.join(Target))
	}
}

struct SeePlaceholders(i8);

#[link(name = "ntdll")]
unsafe extern "system" {
	fn RtlSetThreadPlaceholderCompatibilityMode(mode: i8) -> i8;
}

impl SeePlaceholders {
	fn new() -> Self {

		Self(unsafe { RtlSetThreadPlaceholderCompatibilityMode(2i8) })

	}
}

impl Drop for SeePlaceholders {
	fn drop(&mut self) {
		if self.0 >= 0 {
			unsafe { RtlSetThreadPlaceholderCompatibilityMode(self.0) };
		}
	}
}

fn list_dir_here(
	dir: &Path,
	BatchSize: usize,
	cancelled: &dyn Fn() -> bool,
	OnBatch: &mut dyn FnMut(Vec<Entry>),
) -> Result<usize, ListError> {

	if crate::localized::is_network(dir) && crate::netprobe::server_of(dir).is_some_and(|S| !crate::netprobe::answers(&S)) {
		return Err(ListError::ServerSilent);
	}
	let _see = SeePlaceholders::new();
	let mut Pattern = long_path(dir);
	Pattern.pop();
	if Pattern.last() != Some(&(b'\\' as u16)) {
		Pattern.push(b'\\' as u16);
	}
	Pattern.push(b'*' as u16);
	Pattern.push(0);

	let mut Data = WIN32_FIND_DATAW::default();
	let Handle = unsafe {
		FindFirstFileExW(
			PCWSTR(Pattern.as_ptr()),
			FindExInfoBasic,
			&mut Data as *mut _ as *mut _,
			FindExSearchNameMatch,
			None,
			FIND_FIRST_EX_LARGE_FETCH,
		)
	};
	let Handle = match Handle {
		Ok(H) => H,
		Err(_) => {
			let Failure = unsafe { GetLastError() };
			if !asks_again_plainly(Failure.0) {
				return classify_find_failure(dir, Failure.0);
			}
			let Again = unsafe { FindFirstFileExW(PCWSTR(Pattern.as_ptr()), FindExInfoStandard, &mut Data as *mut _ as *mut _, FindExSearchNameMatch, None, FIND_FIRST_EX_FLAGS(0)) };
			match Again {
				Ok(H) => H,
				Err(_) => {
					let Failure = unsafe { GetLastError() };
					return classify_find_failure(dir, Failure.0);
				}
			}
		}
	};

	let mut Total = 0usize;
	let mut Batch = Vec::with_capacity(BatchSize.min(4096));
	let Localize = !crate::localized::is_network(dir);
	let Roots = sync_root_paths();
	let FoldedRoots = folded_paths(&Roots);
	let InSync = inside_folded_sync_root(dir, &FoldedRoots);
	let Result = loop {
		if let Some(mut e) = to_entry(&Data) {
			if InSync || (e.is_dir() && child_is_sync_root(dir, &e.name, &FoldedRoots)) {
				e.cloud = true;
			}
			if Localize && e.is_dir() && e.attrs & (attrs::READONLY | attrs::SYSTEM) != 0 {
				e.label = crate::localized::folder_label(&dir.join(&*e.name), Some(e.attrs));
			}
			Batch.push(e);
			if Batch.len() >= BatchSize {
				Total += Batch.len();
				OnBatch(std::mem::replace(&mut Batch, Vec::with_capacity(BatchSize.min(4096))));
				if cancelled() {
					break Err(ListError::Cancelled);
				}
			}
		}
		if unsafe { FindNextFileW(Handle, &mut Data) }.is_err() {
			let Failure = unsafe { GetLastError() };
			if Failure == ERROR_NO_MORE_FILES {
				break Ok(());
			}
			break Err(ListError::Os(Failure.0));
		}
	};
	unsafe {
		let _ = FindClose(Handle);
	}
	if !Batch.is_empty() {
		Total += Batch.len();
		OnBatch(Batch);
	}
	Result.map(|_| Total)

}

pub fn has_subfolder(dir: &Path) -> Option<bool> {

	let mut Pattern = long_path(&dir.join("*"));
	if Pattern.last() != Some(&0) {
		Pattern.push(0);
	}
	let mut Data = WIN32_FIND_DATAW::default();
	let Handle = unsafe {
		FindFirstFileExW(PCWSTR(Pattern.as_ptr()), FindExInfoBasic, &mut Data as *mut _ as *mut _, FindExSearchLimitToDirectories, None, FIND_FIRST_EX_LARGE_FETCH)
	}
	.ok()?;
	let mut Found = false;
	loop {
		if Data.dwFileAttributes & attrs::DIRECTORY != 0 {
			let Name = from_wide(&Data.cFileName);
			if Name != "." && Name != ".." {
				Found = true;
				break;
			}
		}
		if unsafe { FindNextFileW(Handle, &mut Data) }.is_err() {
			break;
		}
	}
	unsafe {
		let _ = FindClose(Handle);
	}
	Some(Found)

}

pub fn stat_entry(dir: &Path, Name: &str) -> Result<Option<Entry>, ListError> {

	let _see = SeePlaceholders::new();
	if Name.is_empty() || Name.contains(['*', '?', '\\', '/']) {
		return Err(ListError::InvalidName);
	}
	let mut Pattern = long_path(&dir.join(Name));
	if Pattern.last() != Some(&0) {
		Pattern.push(0);
	}
	let mut Data = WIN32_FIND_DATAW::default();
	let Handle = unsafe { FindFirstFileExW(PCWSTR(Pattern.as_ptr()), FindExInfoBasic, &mut Data as *mut _ as *mut _, FindExSearchNameMatch, None, Default::default()) };
	let Handle = match Handle {
		Ok(H) => H,
		Err(_) => {
			let Failure = unsafe { GetLastError() };
			return match Failure {
				ERROR_FILE_NOT_FOUND => Ok(None),
				ERROR_PATH_NOT_FOUND => Err(ListError::NotFound),
				ERROR_ACCESS_DENIED => Err(ListError::AccessDenied),
				e => Err(ListError::Os(e.0)),
			};
		}
	};
	unsafe {
		let _ = FindClose(Handle);
	}
	let Some(mut e) = to_entry(&Data) else { return Ok(None) };
	let Roots = sync_root_paths();
	let FoldedRoots = folded_paths(&Roots);
	if inside_folded_sync_root(dir, &FoldedRoots) || child_is_sync_root(dir, &e.name, &FoldedRoots) {
		e.cloud = true;
	}
	if e.is_dir() && e.attrs & (attrs::READONLY | attrs::SYSTEM) != 0 && !crate::localized::is_network(dir) {
		e.label = crate::localized::folder_label(&dir.join(&*e.name), Some(e.attrs));
	}
	Ok(Some(e))

}

pub(crate) fn to_entry(d: &WIN32_FIND_DATAW) -> Option<Entry> {

	let Len = d.cFileName.iter().position(|&U| U == 0 || U > 0x7f).unwrap_or(d.cFileName.len());
	let mut Ascii;
	let Decoded;
	let Name = if d.cFileName.get(Len).is_none_or(|&U| U == 0) {
		Ascii = [0u8; 260];
		for (Src, Dst) in d.cFileName[..Len].iter().zip(&mut Ascii[..Len]) {
			*Dst = *Src as u8;
		}
		std::str::from_utf8(&Ascii[..Len]).expect("ASCII file name")
	} else {
		Decoded = from_wide(&d.cFileName);
		&Decoded
	};
	if Name == "." || Name == ".." {
		return None;
	}
	let a = d.dwFileAttributes;
	let Kind = if a & attrs::DIRECTORY != 0 { EntryKind::Dir } else { EntryKind::File };
	let Size = ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64;
	let Ft = |f: windows::Win32::Foundation::FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
	let mut e = Entry::new(
		Name,
		Kind,
		if Kind == EntryKind::Dir { 0 } else { Size },
		filetime_to_unix_ms(Ft(d.ftLastWriteTime)),
		filetime_to_unix_ms(Ft(d.ftCreationTime)),
		a,
	);
	e.link = a & attrs::REPARSE_POINT != 0 && is_link_tag(d.dwReserved0);
	e.cloud = a & attrs::REPARSE_POINT != 0 && is_cloud_tag(d.dwReserved0);
	if e.cloud {
		e.attrs &= !attrs::REPARSE_POINT;
	}
	Some(e)

}

fn asks_again_plainly(Code: u32) -> bool {
	matches!(Code, 18 | 87 | 50 | 1)
}

fn classify_find_failure(dir: &Path, Code: u32) -> Result<usize, ListError> {

	let DriveRoot = is_drive_root(dir);
	let NoMedia = match Code {
		21 => drive_letter(dir).is_some_and(|l| matches!(crate::drives::kind_of(l), crate::drives::DriveKind::Optical | crate::drives::DriveKind::Removable)),
		87 if DriveRoot => drive_letter(dir).is_some_and(|l| {
			matches!(crate::drives::kind_of(l), crate::drives::DriveKind::Optical | crate::drives::DriveKind::Removable)
				&& crate::drives::has_no_media(l)
		}),
		_ => false,
	};
	find_failure(Code, DriveRoot, NoMedia)

}

fn find_failure(Code: u32, DriveRoot: bool, NoMedia: bool) -> Result<usize, ListError> {
	Err(match Code {
		2 | 18 => return Ok(0),
		1 | 1005 if DriveRoot => return Ok(0),
		3 => ListError::NotFound,
		5 => ListError::AccessDenied,
		123 | 267 | 161 => ListError::InvalidName,
		1112 => ListError::NoMedia,
		21 if NoMedia => ListError::NoMedia,
		87 if DriveRoot && NoMedia => ListError::NoMedia,
		21 | 55 => ListError::NotReady,
		53 | 67 | 1231 | 1222 | 64 => ListError::NetworkPath,
		e => ListError::Os(e),
	})
}

fn drive_letter(dir: &Path) -> Option<char> {

	let S = dir.to_string_lossy();
	let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
	let B = S.as_bytes();
	(B.len() >= 2 && B[0].is_ascii_alphabetic() && B[1] == b':').then(|| (B[0] as char).to_ascii_uppercase())

}

fn is_drive_root(dir: &Path) -> bool {

	let S = dir.to_string_lossy();
	let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
	let B = S.trim_end_matches('\\').as_bytes();
	B.len() == 2 && B[0].is_ascii_alphabetic() && B[1] == b':'

}

fn is_cloud_tag(Tag: u32) -> bool {

	Tag & !0x0000_F000u32 == 0x9000_001Au32

}

fn sync_root_paths() -> Vec<std::path::PathBuf> {

	use std::sync::Mutex;
	use std::time::{Duration, Instant};
	static CACHE: Mutex<Option<(Instant, Vec<std::path::PathBuf>)>> = Mutex::new(None);
	let mut Cache = CACHE.lock().unwrap_or_else(|P| P.into_inner());
	if let Some((At, Roots)) = &*Cache {
		if At.elapsed() < Duration::from_secs(60) {
			return Roots.clone();
		}
	}
	let Roots: Vec<std::path::PathBuf> = crate::syncroots::list().into_iter().map(|R| R.path).collect();
	*Cache = Some((Instant::now(), Roots.clone()));
	Roots

}

fn folded_path(P: &Path) -> String {

	let S = P.to_string_lossy().replace('/', "\\");
	let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
	S.trim_end_matches('\\').to_lowercase()

}

fn folded_paths(Roots: &[std::path::PathBuf]) -> Vec<String> {
	Roots.iter().map(|R| folded_path(R)).collect()
}

fn child_is_sync_root(dir: &Path, Name: &str, FoldedRoots: &[String]) -> bool {

	if FoldedRoots.is_empty() {
		return false;
	}
	let Child = folded_path(&dir.join(Name));
	FoldedRoots.iter().any(|Root| *Root == Child)

}

#[cfg(test)]
fn inside_sync_root(dir: &Path, Roots: &[std::path::PathBuf]) -> bool {
	inside_folded_sync_root(dir, &folded_paths(Roots))
}

fn inside_folded_sync_root(dir: &Path, FoldedRoots: &[String]) -> bool {

	let dir = folded_path(dir);
	FoldedRoots.iter().any(|Root| {
		dir == *Root || dir.strip_prefix(Root.as_str()).is_some_and(|Rest| Rest.starts_with('\\'))
	})

}

fn is_link_tag(Tag: u32) -> bool {

	matches!(Tag, 0xA000_0003u32 | 0xA000_000Cu32)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn find_record_name_conversion_preserves_names_and_metadata() {

		let Names = ["Normal.TXT", "x", ".gitignore", "folder.", "Şarkı.mp3", "file-é.pdf", "文件📷.pdf", "cafe\u{0301}.png"];
		for Name in Names {
			let mut d = WIN32_FIND_DATAW::default();
			let Units: Vec<_> = Name.encode_utf16().collect();
			d.cFileName[..Units.len()].copy_from_slice(&Units);
			d.cFileName[Units.len() + 1] = 0xd800;
			d.nFileSizeHigh = 1;
			d.nFileSizeLow = 123;
			d.ftCreationTime.dwHighDateTime = 0x01dc9360;
			d.ftLastWriteTime.dwHighDateTime = 0x01dc9361;
			let Expected = Entry::new(
				&from_wide(&d.cFileName), EntryKind::File, (1u64 << 32) + 123,
				filetime_to_unix_ms(0x01dc9361u64 << 32), filetime_to_unix_ms(0x01dc9360u64 << 32), 0,
			);
			let entry = to_entry(&d).unwrap();
			assert_eq!(entry.name, Expected.name);
			assert_eq!(entry.ext, Expected.ext);
			assert_eq!(entry.kind, Expected.kind);
			assert_eq!(entry.size, Expected.size);
			assert_eq!(entry.modified_ms, Expected.modified_ms);
			assert_eq!(entry.created_ms, Expected.created_ms);
			assert_eq!(entry.attrs, Expected.attrs);
			assert_eq!(entry.label, Expected.label);
			assert!(!entry.cloud && !entry.link);
			d.dwFileAttributes = attrs::DIRECTORY | attrs::REPARSE_POINT;
			d.dwReserved0 = 0xa000000c;
			let entry = to_entry(&d).unwrap();
			assert_eq!(entry.name, Expected.name);
			assert!(entry.is_dir() && entry.link && !entry.cloud);
			assert!(entry.ext.is_empty());
			assert_eq!(entry.size, 0);
			assert_eq!(entry.attrs, d.dwFileAttributes);
			d.dwReserved0 = 0x9000601a;
			let entry = to_entry(&d).unwrap();
			assert!(entry.is_dir() && !entry.link && entry.cloud);
			assert_eq!(entry.attrs, attrs::DIRECTORY);
		}
		let mut Broken = WIN32_FIND_DATAW::default();
		Broken.cFileName[..5].copy_from_slice(&[b'x' as u16, 0xd800, b'.' as u16, b't' as u16, b'x' as u16]);
		assert_eq!(to_entry(&Broken).unwrap().name.as_ref(), from_wide(&Broken.cFileName));
		let mut Full = WIN32_FIND_DATAW::default();
		Full.cFileName.fill(b'a' as u16);
		assert_eq!(to_entry(&Full).unwrap().name.as_ref(), from_wide(&Full.cFileName));
		for Name in [".", ".."] {
			let mut d = WIN32_FIND_DATAW::default();
			let Units: Vec<_> = Name.encode_utf16().collect();
			d.cFileName[..Units.len()].copy_from_slice(&Units);
			assert!(to_entry(&d).is_none());
		}

	}

	#[test]
	fn a_blank_disc_is_an_empty_drive() {

		assert_eq!(find_failure(1, true, false).ok(), Some(0));
		assert_eq!(find_failure(1005, true, false).ok(), Some(0));
		assert!(matches!(find_failure(1, false, false), Err(ListError::Os(1))));
		assert!(matches!(find_failure(21, true, false), Err(ListError::NotReady)));
		assert_eq!(find_failure(2, false, false).ok(), Some(0));
		assert_eq!(find_failure(18, true, false).ok(), Some(0));
		assert_eq!(find_failure(18, false, false).ok(), Some(0));
		assert!(super::asks_again_plainly(18) && super::asks_again_plainly(87) && super::asks_again_plainly(50) && super::asks_again_plainly(1));
		assert!(!super::asks_again_plainly(5) && !super::asks_again_plainly(3) && !super::asks_again_plainly(2));
		assert!(is_drive_root(Path::new("E:")) && is_drive_root(Path::new(r"E:\")) && is_drive_root(Path::new(r"\\?\E:\")));
		assert!(!is_drive_root(Path::new(r"E:\a")) && !is_drive_root(Path::new(r"\\server\share")));

	}

	#[test]
	fn an_empty_removable_or_optical_drive_reports_no_media() {

		assert!(matches!(find_failure(1112, true, false), Err(ListError::NoMedia)));
		assert!(matches!(find_failure(1112, false, false), Err(ListError::NoMedia)));
		assert!(matches!(find_failure(21, true, true), Err(ListError::NoMedia)));
		assert!(matches!(find_failure(21, false, true), Err(ListError::NoMedia)));
		assert!(matches!(find_failure(87, true, true), Err(ListError::NoMedia)));
		assert!(matches!(find_failure(87, false, true), Err(ListError::Os(87))));
		assert!(matches!(find_failure(87, true, false), Err(ListError::Os(87))));
		assert!(matches!(find_failure(21, true, false), Err(ListError::NotReady)));
		assert!(ListError::is_no_media_text(&ListError::NoMedia.to_string()));
		assert!(!ListError::is_no_media_text(&ListError::NotReady.to_string()));
		assert_eq!(drive_letter(Path::new("d:")), Some('D'));
		assert_eq!(drive_letter(Path::new(r"D:\")), Some('D'));
		assert_eq!(drive_letter(Path::new(r"\\?\d:\sub")), Some('D'));
		assert_eq!(drive_letter(Path::new(r"\\server\share")), None);

	}

	#[test]
	fn a_cloud_files_tag_of_any_provider_is_a_cloud_item() {

		for Tag in [0x9000_001A, 0x9000_401A, 0x9000_601A, 0x9000_701A, 0x9000_F01A] {
			assert!(is_cloud_tag(Tag), "{Tag:#x}");
		}
		for Tag in [0xA000_0003, 0xA000_000C, 0x8000_0013, 0x8000_0017, 0] {
			assert!(!is_cloud_tag(Tag), "{Tag:#x}");
		}

	}

	#[test]
	fn a_folder_inside_a_sync_root_counts_as_synced_and_one_beside_it_does_not() {

		let Roots = vec![std::path::PathBuf::from(r"C:\Users\me\OneDrive")];
		assert!(inside_sync_root(Path::new(r"C:\Users\me\OneDrive"), &Roots));
		assert!(inside_sync_root(Path::new(r"c:\users\me\onedrive\Photos\2026"), &Roots));
		assert!(inside_sync_root(Path::new(r"\\?\C:\Users\me\OneDrive\Photos"), &Roots));
		assert!(!inside_sync_root(Path::new(r"C:\Users\me"), &Roots));
		assert!(!inside_sync_root(Path::new(r"C:\Users\me\OneDrive old"), &Roots));
		assert!(!inside_sync_root(Path::new(r"D:\OneDrive\Photos"), &Roots));
		let Folded = folded_paths(&Roots);
		assert!(inside_folded_sync_root(Path::new(r"c:\users\me\onedrive\Photos"), &Folded));
		assert!(!inside_folded_sync_root(Path::new(r"C:\Users\me\OneDrive old"), &Folded));
		assert!(child_is_sync_root(Path::new(r"C:\Users\me"), "OneDrive", &Folded));
		assert!(child_is_sync_root(Path::new(r"C:\Users\me"), "onedrive", &Folded));
		assert!(!child_is_sync_root(Path::new(r"C:\Users\me"), "OneDrive old", &Folded));
		assert!(!child_is_sync_root(Path::new(r"C:\Users\me"), "OneDrive", &[]));

	}

	#[test]
	fn a_folder_with_files_only_has_no_subfolder() {

		let dir = std::env::temp_dir().join(format!("fw-subfolder-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(dir.join("leaf")).unwrap();
		std::fs::write(dir.join("leaf").join("a.txt"), b"x").unwrap();
		std::fs::create_dir_all(dir.join("branch").join("inner")).unwrap();
		std::fs::create_dir_all(dir.join("empty")).unwrap();
		assert_eq!(has_subfolder(&dir.join("leaf")), Some(false), "files only");
		assert_eq!(has_subfolder(&dir.join("empty")), Some(false));
		assert_eq!(has_subfolder(&dir.join("branch")), Some(true));
		assert_eq!(has_subfolder(&dir.join("gone")), None, "can't be told");
		let _ = std::fs::remove_dir_all(&dir);

	}

	#[test]
	fn a_junction_is_listed_as_a_link() {

		let dir = std::env::temp_dir().join(format!("fw-link-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(dir.join("real")).unwrap();
		let Made = std::process::Command::new("cmd")
			.args(["/c", "mklink", "/J"])
			.arg(dir.join("joined"))
			.arg(dir.join("real"))
			.output()
			.is_ok_and(|O| O.status.success());
		if !Made {
			let _ = std::fs::remove_dir_all(&dir);
			eprintln!("mklink /J did not run here: skipped");
			return;
		}
		let mut Seen = Vec::new();
		list_dir(&dir, 100, &|| false, &mut |B| Seen.extend(B)).unwrap();
		let LinkOf = |N: &str| Seen.iter().find(|e| &*e.name == N).map(|e| e.link);
		assert_eq!((LinkOf("joined"), LinkOf("real")), (Some(true), Some(false)));
		assert!(!is_link_tag(0x9000_601A), "a cloud placeholder's tag is not a link");
		let _ = std::fs::remove_dir(dir.join("joined"));
		let _ = std::fs::remove_dir_all(&dir);

	}

	#[test]
	fn lists_temp_dir() {

		let dir = std::env::temp_dir().join(format!("fw-list-test-{}", std::process::id()));
		std::fs::create_dir_all(dir.join("sub")).unwrap();
		for I in 0..250 {
			std::fs::write(dir.join(format!("f{I}.txt")), b"hello").unwrap();
		}
		let mut All = Vec::new();
		let mut Batches = 0;
		let N = list_dir(&dir, 100, &|| false, &mut |B| {
			Batches += 1;
			All.extend(B)
		})
		.unwrap();
		assert_eq!(N, 251);
		assert_eq!(All.len(), 251);
		assert!(Batches >= 3);
		assert!(All.iter().any(|e| e.is_dir() && &*e.name == "sub"));
		assert!(All.iter().any(|e| &*e.name == "f7.txt" && e.size == 5 && &*e.ext == "txt"));
		std::fs::remove_dir_all(&dir).unwrap();

	}

	#[test]
	fn a_link_target_is_joined_to_the_links_parent() {

		let dir = Path::new(r"C:\ProgramData\Application Data");
		assert_eq!(joined_target(dir, r"C:\ProgramData".into()), Path::new(r"C:\ProgramData"));
		assert_eq!(joined_target(dir, r"..\Shared".into()), Path::new(r"C:\ProgramData\..\Shared"));

	}

	#[test]
	fn a_denied_junction_lists_its_target() {

		let dir = std::env::temp_dir().join(format!("fw-denied-link-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(dir.join("real")).unwrap();
		std::fs::write(dir.join("real").join("inside.txt"), b"x").unwrap();
		let Link = dir.join("joined");
		let Made = std::process::Command::new("cmd")
			.args(["/c", "mklink", "/J"])
			.arg(&Link)
			.arg(dir.join("real"))
			.output()
			.is_ok_and(|O| O.status.success());
		let Denied = Made
			&& std::process::Command::new("icacls")
				.arg(&Link)
				.args(["/deny", "Everyone:(RD)", "/L"])
				.output()
				.is_ok_and(|O| O.status.success());
		if !Denied {
			let _ = std::fs::remove_dir(&Link);
			let _ = std::fs::remove_dir_all(&dir);
			eprintln!("a denied junction could not be set up here: skipped");
			return;
		}
		let mut Seen = Vec::new();
		let Listed = list_dir(&Link, 100, &|| false, &mut |B| Seen.extend(B));
		let _ = std::fs::remove_dir(&Link);
		let _ = std::fs::remove_dir_all(&dir);
		assert_eq!(Listed.ok(), Some(1));
		assert!(Seen.iter().any(|e| &*e.name == "inside.txt"));

	}

	#[test]
	fn missing_dir() {

		let R = list_dir(Path::new(r"C:\definitely\not\here\rf"), 100, &|| false, &mut |_| {});
		assert!(matches!(R, Err(ListError::NotFound)));

	}
}

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Storage::FileSystem::{GetVolumeInformationW, MOVE_FILE_FLAGS, MoveFileExW};
use windows::core::PCWSTR;

use crate::fileops::Tracker;
use crate::wide::{long_path, wide};

pub fn info_bytes(Size: u64, Deleted: u64, Original: &str) -> Vec<u8> {

	let path: Vec<u16> = Original.encode_utf16().chain(std::iter::once(0)).collect();
	let mut B = Vec::with_capacity(28 + path.len() * 2);
	B.extend_from_slice(&2u64.to_le_bytes());
	B.extend_from_slice(&Size.to_le_bytes());
	B.extend_from_slice(&Deleted.to_le_bytes());
	B.extend_from_slice(&(path.len() as u32).to_le_bytes());
	for U in path {
		B.extend_from_slice(&U.to_le_bytes());
	}
	B

}

pub fn bin_names(Item: &Path, Six: &str) -> (String, String) {

	let Ext = Item.extension().map(|E| format!(".{}", E.to_string_lossy())).unwrap_or_default();
	(format!("$R{Six}{Ext}"), format!("$I{Six}{Ext}"))

}

fn six_of(mut N: u64) -> String {

	const A: &[u8; 36] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
	(0..6)
		.map(|_| {
			let c = A[(N % 36) as usize] as char;
			N /= 36;
			c
		})
		.collect()

}

fn online_only(Attrs: u32) -> bool {
	Attrs & (0x1000 | 0x40000 | 0x400000) != 0
}

fn attrs_of(M: &std::fs::Metadata) -> u32 {

	use std::os::windows::fs::MetadataExt;
	M.file_attributes()

}

fn size_of(P: &Path) -> (u64, bool) {

	let Ok(M) = std::fs::symlink_metadata(P) else { return (0, false) };
	let Cloud = online_only(attrs_of(&M));
	if !M.is_dir() || Cloud {
		return (M.len(), Cloud);
	}
	let mut Total = 0;
	let mut Cloud = false;
	let mut Stack = vec![P.to_path_buf()];
	while let Some(Dir) = Stack.pop() {
		let Ok(Rd) = std::fs::read_dir(&Dir) else { continue };
		for E in Rd.flatten() {
			let Ok(M) = E.metadata() else { continue };
			let EntryCloud = online_only(attrs_of(&M));
			Cloud |= EntryCloud;
			if M.is_dir() && !M.file_type().is_symlink() && !EntryCloud {
				Stack.push(E.path());
			} else {
				Total += M.len();
			}
		}
	}
	(Total, Cloud)

}

pub(crate) fn size_of_parallel(P: &Path) -> (u64, bool) {

	let Ok(M) = std::fs::symlink_metadata(P) else { return (0, false) };
	let Cloud = online_only(attrs_of(&M));
	if !M.is_dir() || Cloud {
		return (M.len(), Cloud);
	}
	let Ok(Rd) = std::fs::read_dir(P) else { return (0, false) };
	let mut Total = 0;
	let mut Cloud = false;
	let mut Dirs = Vec::new();
	for E in Rd.flatten() {
		let Ok(M) = E.metadata() else { continue };
		let EntryCloud = online_only(attrs_of(&M));
		Cloud |= EntryCloud;
		if M.is_dir() && !M.file_type().is_symlink() && !EntryCloud {
			Dirs.push(E.path());
		} else {
			Total += M.len();
		}
	}
	let Threads = std::thread::available_parallelism().map_or(2, |N| N.get()).min(8).min(Dirs.len());
	if Threads <= 1 {
		let (Bytes, InnerCloud) = Dirs.iter().map(|d| size_of(d)).fold((0, false), |(B, c), (Db, Dc)| (B + Db, c || Dc));
		return (Total + Bytes, Cloud || InnerCloud);
	}
	let Groups: Vec<&[PathBuf]> = Dirs.chunks(Dirs.len().div_ceil(Threads)).collect();
	let (Bytes, InnerCloud) = std::thread::scope(|s| {
		let Handles: Vec<_> = Groups
			.into_iter()
			.map(|G| s.spawn(move || G.iter().map(|d| size_of(d)).fold((0, false), |(B, c), (Db, Dc)| (B + Db, c || Dc))))
			.collect();
		Handles.into_iter().map(|H| H.join().unwrap_or((0, false))).fold((0, false), |(B, c), (Db, Dc)| (B + Db, c || Dc))
	});
	(Total + Bytes, Cloud || InnerCloud)

}

fn drive_root(P: &Path) -> Option<String> {

	let s = P.to_string_lossy();
	let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
	let B = s.as_bytes();
	(B.len() >= 3 && B[0].is_ascii_alphabetic() && B[1] == b':' && B[2] == b'\\').then(|| format!("{}:\\", (B[0] as char).to_ascii_uppercase()))

}

fn is_ntfs(Root: &str) -> bool {

	let W = wide(Root);
	let mut Fs = [0u16; 32];
	unsafe { GetVolumeInformationW(PCWSTR(W.as_ptr()), None, None, None, None, Some(&mut Fs)) }.is_ok()
		&& String::from_utf16_lossy(&Fs[..Fs.iter().position(|&c| c == 0).unwrap_or(0)]).eq_ignore_ascii_case("NTFS")

}

fn record_size(path: &Path) -> Option<u64> {

	use std::io::Read;
	let mut Head = [0u8; 16];
	std::fs::File::open(path).and_then(|mut F| F.read_exact(&mut Head)).ok()?;
	Some(u64::from_le_bytes(Head[8..16].try_into().unwrap()))

}

fn held_in(Bin: &Path) -> Option<u64> {

	let Rd = std::fs::read_dir(Bin).ok()?;
	let mut Records: HashMap<String, PathBuf> = HashMap::new();
	let mut Items: Vec<(String, PathBuf, bool, u64)> = Vec::new();
	for E in Rd.flatten() {
		let Name = E.file_name();
		let Name = Name.to_string_lossy();
		if let Some(Key) = Name.strip_prefix("$I") {
			Records.insert(Key.to_string(), E.path());
		} else if let Some(Key) = Name.strip_prefix("$R") {
			let Ok(M) = E.metadata() else { continue };
			Items.push((Key.to_string(), E.path(), M.is_dir(), M.len()));
		}
	}
	let (mut Files, mut Folders) = (0u64, Vec::new());
	let mut Walked = Vec::new();
	for (Key, path, IsDir, Len) in Items {
		match Records.remove(&Key) {
			Some(Record) if IsDir => Folders.push(Record),
			Some(_) => Files += Len,
			None if IsDir => Walked.push(path),
			None => Files += Len,
		}
	}
	let mut Total = Files;
	if !Folders.is_empty() {
		use rayon::prelude::*;
		Total += Folders.par_iter().filter_map(|P| record_size(P)).sum::<u64>();
	}
	for Dir in Walked {
		Total += size_of(&Dir).0;
	}
	for Record in Records.into_values() {
		Total += record_size(&Record).unwrap_or(0);
	}
	Some(Total)

}

static CACHE_FILE: OnceLock<Option<PathBuf>> = OnceLock::new();
static BIN_SIZES: OnceLock<Mutex<HashMap<String, (u128, u64)>>> = OnceLock::new();

pub fn set_cache_file(path: PathBuf) {
	let _ = CACHE_FILE.set(Some(path));
}

fn load_cache(path: &Path) -> HashMap<String, (u128, u64)> {

	let mut Map = HashMap::new();
	let Ok(Text) = std::fs::read_to_string(path) else { return Map };
	for Line in Text.lines() {
		let mut Fields = Line.split('\t');
		let (Some(Key), Some(Stamp), Some(Bytes), None) = (Fields.next(), Fields.next(), Fields.next(), Fields.next()) else { continue };
		if let (Ok(Stamp), Ok(Bytes)) = (Stamp.parse::<u128>(), Bytes.parse::<u64>()) {
			Map.insert(Key.to_string(), (Stamp, Bytes));
		}
	}
	Map

}

fn save_cache(path: &Path, Map: &HashMap<String, (u128, u64)>) {

	let mut Text = String::new();
	for (Key, (Stamp, Bytes)) in Map {
		Text.push_str(&format!("{Key}\t{Stamp}\t{Bytes}\n"));
	}
	let Tmp = path.with_extension("tmp");
	if std::fs::write(&Tmp, Text).is_ok() && std::fs::rename(&Tmp, path).is_err() {
		let _ = std::fs::remove_file(&Tmp);
	}

}

fn cache_map() -> &'static Mutex<HashMap<String, (u128, u64)>> {
	BIN_SIZES.get_or_init(|| {
		let Map = CACHE_FILE.get().and_then(|P| P.as_deref()).map(load_cache).unwrap_or_default();
		Mutex::new(Map)
	})
}

fn bin_stamp(Bin: &Path) -> Option<u128> {

	let T = std::fs::metadata(Bin).ok()?.modified().ok()?;
	Some(T.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos())

}

fn cached_size(Key: &str, Stamp: u128) -> Option<u64> {

	let Map = cache_map().lock().unwrap_or_else(|E| E.into_inner());
	Map.get(Key).filter(|(s, _)| *s == Stamp).map(|(_, B)| *B)

}

fn remember_size(Key: &str, Stamp: u128, Bytes: u64) {

	let mut Map = cache_map().lock().unwrap_or_else(|E| E.into_inner());
	Map.insert(Key.to_string(), (Stamp, Bytes));
	if let Some(path) = CACHE_FILE.get().and_then(|P| P.as_deref()) {
		save_cache(path, &Map);
	}

}

fn bin_held(Bin: &Path) -> Option<u64> {

	let Key = Bin.to_string_lossy().to_lowercase();
	let Stamp = bin_stamp(Bin);
	if let Some(Stamp) = Stamp
		&& let Some(Bytes) = cached_size(&Key, Stamp)
	{
		return Some(Bytes);
	}
	let Bytes = held_in(Bin)?;
	if let Some(Stamp) = Stamp
		&& bin_stamp(Bin) == Some(Stamp)
	{
		remember_size(&Key, Stamp, Bytes);
	}
	Some(Bytes)

}

fn remember_added(Bin: &Path, Already: u64, Bytes: u64) {
	if let Some(Stamp) = bin_stamp(Bin) {
		remember_size(&Bin.to_string_lossy().to_lowercase(), Stamp, Already + Bytes);
	}
}

fn bin_size(Root: &str) -> Option<u64> {

	use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
	let W = wide(Root);
	let mut Info = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
	unsafe { SHQueryRecycleBinW(PCWSTR(W.as_ptr()), &mut Info) }.ok()?;
	Some(Info.i64Size.max(0) as u64)

}

fn now_filetime() -> u64 {

	let F = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
	((F.dwHighDateTime as u64) << 32) | F.dwLowDateTime as u64

}

fn is_reparse(P: &Path) -> bool {

	use std::os::windows::fs::MetadataExt;

	std::fs::symlink_metadata(P).map_or(true, |M| M.file_attributes() & 0x400u32 != 0)

}

fn owned_by_user_or_system(Owner: Option<&str>, User: &str) -> bool {
	matches!(Owner, Some(o) if o.eq_ignore_ascii_case(User) || o == "S-1-5-18" || o == "S-1-5-32-544")
}

pub fn recycle(Paths: &[PathBuf], Tracker: &Arc<Tracker>) -> Vec<PathBuf> {

	let All = || Paths.to_vec();
	let Some(Root) = Paths.first().and_then(|P| drive_root(P)) else { return All() };
	if Paths.iter().any(|P| drive_root(P).as_deref() != Some(Root.as_str())) || !crate::organize::on_fixed_drive(Path::new(&Root)) || !is_ntfs(&Root) {
		return All();
	}
	let Some(Sid) = crate::dock::startuser::current_sid() else { return All() };
	let Bin = PathBuf::from(format!(r"{Root}$Recycle.Bin\{Sid}"));
	if !Bin.is_dir() {
		return All();
	}
	let Top = PathBuf::from(format!(r"{Root}$Recycle.Bin"));
	if is_reparse(&Top) || is_reparse(&Bin) || !owned_by_user_or_system(crate::security::owner_sid(&Bin).as_deref(), &Sid) {
		log::warn!("recycle: the Recycle Bin folder of {Root} is not the one Windows makes; the shell's engine recycles");
		return All();
	}
	let BinLower = PathBuf::from(format!(r"{Root}$recycle.bin")).to_string_lossy().to_lowercase();
	let InBin = |P: &Path| {
		let P = P.to_string_lossy().to_lowercase().replace('/', "\\");
		P.strip_prefix(r"\\?\").unwrap_or(&P).starts_with(&BinLower)
	};
	if Paths.iter().any(|P| InBin(P) || P.parent().is_none()) {
		return All();
	}
	let Sizes: Vec<(u64, bool)> = Paths.iter().map(|P| size_of_parallel(P)).collect();
	let Settings = crate::organize::bin_settings(Path::new(&Root));
	let Some(Already) = bin_held(&Bin).or_else(|| bin_size(&Root)) else { return All() };
	if !crate::organize::bin_accepts(Settings, Already + Sizes.iter().filter(|(_, Cloud)| !Cloud).map(|(Size, _)| Size).sum::<u64>()) {
		return All();
	}

	let mut Rest = Vec::new();
	let mut Added = 0u64;
	let Deleted = now_filetime();
	let mut Seed = Deleted ^ (std::process::id() as u64).rotate_left(32);
	for (I, (P, &(Size, Cloud))) in Paths.iter().zip(&Sizes).enumerate() {
		if Tracker.stopped() {
			Rest.extend_from_slice(&Paths[I..]);
			break;
		}
		(Tracker.on_progress)(Paths.len() as u32, I as u32, P.file_name().map(|N| N.to_string_lossy().into_owned()));
		if Cloud {
			Rest.push(P.clone());
			continue;
		}
		let Original = P.to_string_lossy();
		let Original = Original.strip_prefix(r"\\?\").unwrap_or(&Original).to_string();
		match recycle_one(P, &Original, Size, Deleted, &Bin, &mut Seed) {
			Some(R) => {
				notify_gone(P, R.is_dir);
				Tracker.results.lock().unwrap().push((P.clone(), R.path));
				Added += Size;
			}
			None => Rest.push(P.clone()),
		}
	}
	(Tracker.on_progress)(Paths.len() as u32, (Paths.len() - Rest.len()) as u32, None);
	if Rest.len() < Paths.len() {
		notify_bin();
		remember_added(&Bin, Already, Added);
	}
	Rest

}

pub fn bin_refuses(Settings: crate::organize::BinSettings, Fixed: bool, Size: u64) -> bool {
	!Fixed || Settings.disabled || Settings.max_bytes.is_some_and(|Max| Size > Max)
}

pub fn bin_refuses_any(Paths: &[PathBuf]) -> bool {
	Paths.iter().any(|P| {
		let Fixed = crate::organize::on_fixed_drive(P);
		if !Fixed {
			return true;
		}
		let Settings = crate::organize::bin_settings(P);
		Settings.disabled || Settings.max_bytes.is_some_and(|_| bin_refuses(Settings, true, size_of(P).0))
	})
}

struct Done {
	path: PathBuf,
	is_dir: bool,
}

fn recycle_one(P: &Path, Original: &str, Size: u64, Deleted: u64, Bin: &Path, Seed: &mut u64) -> Option<Done> {

	let IsDir = std::fs::symlink_metadata(P).ok()?.is_dir();
	for _ in 0..20 {
		*Seed = Seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
		let (R, I) = bin_names(P, &six_of(*Seed >> 16));
		let (R, I) = (Bin.join(R), Bin.join(I));
		if R.exists() || I.exists() {
			continue;
		}
		let mut F = std::fs::OpenOptions::new().write(true).create_new(true).open(&I).ok()?;
		if std::io::Write::write_all(&mut F, &info_bytes(Size, Deleted, Original)).is_err() {
			drop(F);
			let _ = std::fs::remove_file(&I);
			return None;
		}
		drop(F);
		let (From, To) = (long_path(P), long_path(&R));
		if unsafe { MoveFileExW(PCWSTR(From.as_ptr()), PCWSTR(To.as_ptr()), MOVE_FILE_FLAGS(0)) }.is_ok() {
			return Some(Done { path: R, is_dir: IsDir });
		}
		let _ = std::fs::remove_file(&I);
		return None;
	}
	None

}

fn update_bin_icon() {

	use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
	use windows::core::{s, w};
	unsafe {
		let Module = GetModuleHandleW(w!("shell32.dll")).or_else(|_| LoadLibraryW(w!("shell32.dll")));
		let Ok(Module) = Module else { return };
		if let Some(F) = GetProcAddress(Module, s!("SHUpdateRecycleBinIcon")) {
			let F: unsafe extern "system" fn() = std::mem::transmute(F);
			F();
		}
	}

}

pub(crate) fn notify_bin() {

	update_bin_icon();
	use windows::Win32::UI::Shell::{FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, SHCNE_UPDATEDIR, SHCNE_UPDATEITEM, SHCNF_IDLIST, SHChangeNotify, SHGetKnownFolderIDList};
	if let Ok(Pidl) = unsafe { SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT.0 as u32, None) } {
		unsafe {
			SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_IDLIST, Some(Pidl as *const _), None);
			SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_IDLIST, Some(Pidl as *const _), None);
			windows::Win32::System::Com::CoTaskMemFree(Some(Pidl as *const _));
		}
	}

}

fn notify_gone(P: &Path, IsDir: bool) {

	use windows::Win32::UI::Shell::{SHCNE_DELETE, SHCNE_RMDIR, SHCNF_PATHW, SHChangeNotify};
	let W = wide(P);
	unsafe { SHChangeNotify(if IsDir { SHCNE_RMDIR } else { SHCNE_DELETE }, SHCNF_PATHW, Some(W.as_ptr().cast()), None) };

}

#[cfg(test)]
mod tests {
	#[test]
	fn the_bin_and_the_items_are_measured_from_the_disk() {

		let Dir = std::env::temp_dir().join(format!("fw-held-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(Dir.join("$IABC123.txt"), super::info_bytes(1000, 0, r"C:\a.txt")).unwrap();
		std::fs::write(Dir.join("$RABC123.txt"), vec![0u8; 1000]).unwrap();
		std::fs::create_dir_all(Dir.join("$RDEF456")).unwrap();
		std::fs::write(Dir.join("$RDEF456").join("inside.bin"), [0u8; 3]).unwrap();
		std::fs::write(Dir.join("$IDEF456"), super::info_bytes(2500, 0, r"C:\b")).unwrap();
		std::fs::write(Dir.join("$IGHI789"), super::info_bytes(300, 0, r"C:\c")).unwrap();
		assert_eq!(super::held_in(&Dir), Some(3800), "files from their $R listing, folders and loose records from their $I record");
		let Tree = Dir.join("tree");
		for F in 0..5 {
			let d = Tree.join(format!("part {F}"));
			std::fs::create_dir_all(d.join("deeper")).unwrap();
			std::fs::write(d.join("a.bin"), vec![1u8; 100 + F]).unwrap();
			std::fs::write(d.join("deeper").join("b.bin"), vec![1u8; 10]).unwrap();
		}
		std::fs::write(Tree.join("top.bin"), [1u8; 7]).unwrap();
		assert_eq!(super::size_of_parallel(&Tree), super::size_of(&Tree));
		assert_eq!(super::size_of(&Tree), (7 + (100 + 101 + 102 + 103 + 104) + 5 * 10, false));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn the_bin_size_cache_round_trips_and_ignores_bad_lines() {

		let path = std::env::temp_dir().join(format!("fw-bin-sizes-{}.tsv", std::process::id()));
		let _ = std::fs::remove_file(&path);
		let mut Map = HashMap::new();
		Map.insert(r"d:\$recycle.bin\sid".to_string(), (123456789u128, 42u64));
		Map.insert(r"c:\$recycle.bin\sid".to_string(), (987u128, 7u64));
		super::save_cache(&path, &Map);
		assert!(!path.with_extension("tmp").exists(), "no temporary file left behind");
		assert_eq!(super::load_cache(&path), Map);
		std::fs::write(&path, "bad line without fields\nd:\\$recycle.bin\\sid\tnotanumber\t5\n").unwrap();
		assert!(super::load_cache(&path).is_empty(), "bad lines are skipped");
		let _ = std::fs::remove_file(&path);

	}

	#[test]
	fn a_remembered_bin_size_holds_until_the_bin_changes() {

		let Bin = std::env::temp_dir().join(format!("fw-bin-memory-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Bin);
		std::fs::create_dir_all(&Bin).unwrap();
		std::fs::write(Bin.join("$RAAA111.bin"), [0u8; 500]).unwrap();
		assert_eq!(super::bin_held(&Bin), Some(500));
		std::fs::write(Bin.join("$RBBB222.txt"), []).unwrap();
		super::remember_added(&Bin, 501, 0);
		assert_eq!(super::bin_held(&Bin), Some(501), "remembered, not measured again");
		std::thread::sleep(std::time::Duration::from_millis(20));
		std::fs::write(Bin.join("$RCCC333.bin"), [0u8; 40]).unwrap();
		assert_eq!(super::bin_held(&Bin), Some(540), "measured again");
		let _ = std::fs::remove_dir_all(&Bin);

	}

	#[test]
	fn online_only_attributes_are_known() {

		assert!(super::online_only(0x400000));
		assert!(super::online_only(0x40000 | 0x20));
		assert!(super::online_only(0x1000));
		assert!(!super::online_only(0x20));
		assert!(!super::online_only(0));

	}

	#[test]
	fn bin_refuses_only_when_sure() {

		use super::bin_refuses;
		use crate::organize::BinSettings;
		let Gb = 1024 * 1024 * 1024;
		let Set = BinSettings { disabled: false, max_bytes: Some(10 * Gb), drive_bytes: 500 * Gb };
		assert!(!bin_refuses(Set, true, 2 * Gb));
		assert!(bin_refuses(Set, true, 11 * Gb));
		assert!(bin_refuses(BinSettings { disabled: true, ..Set }, true, 1));
		assert!(bin_refuses(Set, false, 1));
		assert!(!bin_refuses(BinSettings { max_bytes: None, ..Set }, true, 400 * Gb));

	}

	#[test]
	fn the_bins_icon_state_follows_its_content_after_an_update() {

		use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
		super::update_bin_icon();
		let mut Q = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
		unsafe { SHQueryRecycleBinW(windows::core::PCWSTR::null(), &mut Q) }.unwrap();
		let Key = windows_registry::CURRENT_USER
			.open(r"Software\Microsoft\Windows\CurrentVersion\Explorer\CLSID\{645FF040-5081-101B-9F08-00AA002F954E}\DefaultIcon")
			.unwrap();
		let (Now, Full, Empty) = (Key.get_string("").unwrap(), Key.get_string("full").unwrap(), Key.get_string("empty").unwrap());
		assert_eq!(Now.to_lowercase(), if Q.i64NumItems > 0 { Full } else { Empty }.to_lowercase(), "{} items", Q.i64NumItems);

	}

	#[test]
	fn only_a_bin_of_the_user_or_the_system_is_used() {

		let Me = "S-1-5-21-1-2-3-1001";
		assert!(super::owned_by_user_or_system(Some(Me), Me));
		assert!(super::owned_by_user_or_system(Some("S-1-5-18"), Me));
		assert!(super::owned_by_user_or_system(Some("S-1-5-32-544"), Me));
		assert!(!super::owned_by_user_or_system(Some("S-1-5-21-1-2-3-1002"), Me), "another user's folder");
		assert!(!super::owned_by_user_or_system(None, Me), "an owner that cannot be read");

	}

	#[test]
	fn this_users_own_bin_passes() {

		let Some(Sid) = crate::dock::startuser::current_sid() else { return };
		let Bin = std::path::PathBuf::from(format!(r"C:\$Recycle.Bin\{Sid}"));
		if !Bin.is_dir() {
			return;
		}
		assert!(!super::is_reparse(&Bin) && !super::is_reparse(std::path::Path::new(r"C:\$Recycle.Bin")));
		assert!(super::owned_by_user_or_system(crate::security::owner_sid(&Bin).as_deref(), &Sid), "{:?}", crate::security::owner_sid(&Bin));

	}

	use super::*;

	#[test]
	fn the_record_is_windows_own_format() {

		let B = info_bytes(1234, 0x01DB_0000_0000_0001, r"C:\a\ğ.txt");
		assert_eq!(&B[0..8], &2u64.to_le_bytes());
		assert_eq!(&B[8..16], &1234u64.to_le_bytes());
		assert_eq!(&B[16..24], &0x01DB_0000_0000_0001u64.to_le_bytes());
		let N = u32::from_le_bytes(B[24..28].try_into().unwrap()) as usize;
		assert_eq!(N, r"C:\a\ğ.txt".encode_utf16().count() + 1);
		assert_eq!(B.len(), 28 + N * 2);
		let Units: Vec<u16> = B[28..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
		assert_eq!(String::from_utf16(&Units[..N - 1]).unwrap(), r"C:\a\ğ.txt");
		assert_eq!(Units[N - 1], 0);

	}

	#[test]
	fn names_keep_the_extension() {

		assert_eq!(bin_names(Path::new(r"C:\x\a.tar.gz"), "ABC123"), ("$RABC123.gz".into(), "$IABC123.gz".into()));
		assert_eq!(bin_names(Path::new(r"C:\x\folder"), "ABC123"), ("$RABC123".into(), "$IABC123".into()));
		let s = six_of(u64::MAX);
		assert_eq!(s.len(), 6);
		assert!(s.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));

	}

	#[test]
	fn only_drive_letter_paths() {

		assert_eq!(drive_root(Path::new(r"c:\a")), Some(r"C:\".into()));
		assert_eq!(drive_root(Path::new(r"\\?\D:\a")), Some(r"D:\".into()));
		assert_eq!(drive_root(Path::new(r"\\server\share\a")), None);

	}

	#[test]
	#[ignore]
	fn round_trip() {

		let Dir = std::env::current_dir().unwrap().join("target").join(format!("fw-fastrecycle-{}", std::process::id()));
		std::fs::create_dir_all(Dir.join("inner")).unwrap();
		for I in 0..2000 {
			std::fs::write(Dir.join("inner").join(format!("f{I}.txt")), format!("file {I}")).unwrap();
		}
		let Tracker = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Default::default()));
		let T = std::time::Instant::now();
		let Rest = recycle(std::slice::from_ref(&Dir), &Tracker);
		eprintln!("2000 files recycled in {:?}, left to the engine: {Rest:?}", T.elapsed());
		assert!(Rest.is_empty(), "the drive of target\\ should take the fast way");
		assert!(!Dir.exists());
		let BinPath = Tracker.results.lock().unwrap()[0].1.clone();
		let Item = crate::recycle::list().unwrap().into_iter().find(|It| It.parsing_path.eq_ignore_ascii_case(&BinPath.to_string_lossy()));
		let Item = Item.expect("Windows lists the item");
		eprintln!("listed by Windows: {} from {} ({} bytes)", Item.name, Item.original_location, Item.size);
		crate::recycle::restore(&[Item]).unwrap();
		assert!(Dir.join("inner").join("f1999.txt").is_file(), "restored by Windows");
		std::fs::remove_dir_all(&Dir).unwrap();

	}
}

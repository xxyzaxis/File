use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HWND, PROPERTYKEY, S_OK};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::System::SystemServices::{SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::System::Variant::{PSTF_UTC, VARIANT, VariantToFileTime, VariantToStringAlloc, VariantToUInt64};
use windows::Win32::UI::Shell::{
	CMF_NORMAL, CMINVOKECOMMANDINFO, FOLDERID_RecycleBinFolder, IContextMenu, IEnumIDList, IShellFolder, IShellFolder2,
	KF_FLAG_DEFAULT, SHBindToObject, SHCONTF_FOLDERS, SHCONTF_INCLUDEHIDDEN, SHCONTF_NONFOLDERS,
	SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHGDN_FORPARSING, SHGDN_NORMAL,
	FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOFX_SHOWELEVATIONPROMPT, SHCreateShellItemArray, SHGetKnownFolderIDList, SHQUERYRBINFO, SHQueryRecycleBinW, StrRetToBufW,
};
use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, SW_SHOWNORMAL};
use windows::core::{GUID, Interface, PCSTR, PCWSTR, s};

use crate::shell::ensure_com;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecycleItem {
	pub name: String,
	pub original_location: String,
	pub deleted_ms: i64,
	pub size: u64,
	pub parsing_path: String,
	pub is_dir: bool,
}

const FMTID_DISPLACED: GUID = GUID::from_u128(0x9B174B33_40FF_11D2_A27E_00C04FC30871);
const PKEY_DELETED_FROM: PROPERTYKEY = PROPERTYKEY { fmtid: FMTID_DISPLACED, pid: 2 };
const PKEY_DATE_DELETED: PROPERTYKEY = PROPERTYKEY { fmtid: FMTID_DISPLACED, pid: 3 };
const PKEY_SIZE: PROPERTYKEY =
	PROPERTYKEY { fmtid: GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC), pid: 12 };

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
	fn drop(&mut self) {
		if !self.0.is_null() {
			unsafe { CoTaskMemFree(Some(self.0 as *const _)) }
		}
	}
}

fn bin_folder() -> anyhow::Result<IShellFolder2> {

	ensure_com();
	unsafe {
		let pidl = Pidl(SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT.0 as u32, None)?);
		Ok(SHBindToObject::<_, _, IShellFolder2>(None, pidl.0, None)?)
	}

}

fn for_each_item(Folder: &IShellFolder2, mut f: impl FnMut(&IShellFolder2, *mut ITEMIDLIST)) -> anyhow::Result<()> {

	unsafe {
		let mut En: Option<IEnumIDList> = None;
		let Flags = (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0 | SHCONTF_INCLUDEHIDDEN.0) as u32;
		let Hr = Folder.EnumObjects(HWND::default(), Flags, &mut En);
		if Hr != S_OK {
			Hr.ok()?;
			return Ok(());
		}
		let Some(En) = En else { return Ok(()) };
		loop {
			let mut Item = [std::ptr::null_mut::<ITEMIDLIST>()];
			let mut Fetched = 0u32;
			if En.Next(&mut Item, Some(&mut Fetched)) != S_OK || Fetched == 0 {
				break;
			}
			let P = Pidl(Item[0]);
			f(Folder, P.0);
		}
	}
	Ok(())

}

fn display_name(Folder: &IShellFolder2, pidl: *mut ITEMIDLIST, Flags: windows::Win32::UI::Shell::SHGDNF) -> String {
	unsafe {
		let mut Sr = STRRET::default();
		if Folder.GetDisplayNameOf(pidl as *const _, Flags, &mut Sr).is_err() {
			return String::new();
		}
		let mut Buf = [0u16; 1024];
		if StrRetToBufW(&mut Sr, Some(pidl as *const _), &mut Buf).is_ok() {
			crate::wide::from_wide(&Buf)
		} else {
			String::new()
		}
	}
}

fn detail(Folder: &IShellFolder2, pidl: *mut ITEMIDLIST, Key: &PROPERTYKEY) -> Option<VARIANT> {
	unsafe { Folder.GetDetailsEx(pidl as *const _, Key).ok() }
}

fn read_item(Folder: &IShellFolder2, pidl: *mut ITEMIDLIST) -> RecycleItem {

	let Full = display_name(Folder, pidl, SHGDN_NORMAL);
	let Name = Full.rsplit('\\').next().unwrap_or(&Full).to_string();
	let ParsingPath = display_name(Folder, pidl, SHGDN_FORPARSING);
	let OriginalLocation = detail(Folder, pidl, &PKEY_DELETED_FROM)
		.and_then(|V| unsafe { VariantToStringAlloc(&V).ok() })
		.map(|P| unsafe {
			let s = P.to_string().unwrap_or_default();
			CoTaskMemFree(Some(P.0 as *const _));
			s
		})
		.unwrap_or_default();
	let DeletedMs = detail(Folder, pidl, &PKEY_DATE_DELETED)
		.and_then(|V| unsafe { VariantToFileTime(&V, PSTF_UTC).ok() })
		.map(|Ft| fw_core::format::filetime_to_unix_ms(((Ft.dwHighDateTime as u64) << 32) | Ft.dwLowDateTime as u64))
		.unwrap_or(0);
	let Size = detail(Folder, pidl, &PKEY_SIZE).and_then(|V| unsafe { VariantToUInt64(&V).ok() }).unwrap_or(0);
	let mut Attrs: u32 = SFGAO_FOLDER.0 | SFGAO_STREAM.0;
	let ShellOk = unsafe { Folder.GetAttributesOf(&[pidl as *const _], &mut Attrs) }.is_ok();
	let ShellFolder = ShellOk && Attrs & SFGAO_FOLDER.0 != 0;
	let ShellStream = ShellOk && Attrs & SFGAO_STREAM.0 != 0;
	let FsIsDir = if ShellFolder {
		std::fs::symlink_metadata(&ParsingPath).ok().and_then(|M| fw_core::recycle_bin::fs_dir_answer(M.is_dir(), M.file_type().is_symlink()))
	} else {
		None
	};
	let IsDir = ShellFolder && fw_core::recycle_bin::is_real_folder(ShellFolder, ShellStream, FsIsDir);
	RecycleItem { name: Name, original_location: OriginalLocation, deleted_ms: DeletedMs, size: Size, parsing_path: ParsingPath, is_dir: IsDir }

}

pub fn attribute_survey() -> anyhow::Result<(usize, usize, usize, usize, usize)> {

	let Folder = bin_folder()?;
	let mut s = (0usize, 0usize, 0usize, 0usize, 0usize);
	for_each_item(&Folder, |f, P| {
		s.0 += 1;
		let mut Attrs: u32 = SFGAO_FOLDER.0 | SFGAO_STREAM.0;
		let IsOk = unsafe { f.GetAttributesOf(&[P as *const _], &mut Attrs) }.is_ok();
		let (ShellFolder, Stream) = (IsOk && Attrs & SFGAO_FOLDER.0 != 0, IsOk && Attrs & SFGAO_STREAM.0 != 0);
		let FsDir = std::fs::symlink_metadata(display_name(f, P, SHGDN_FORPARSING)).ok().map(|M| M.is_dir());
		s.1 += usize::from(ShellFolder);
		s.2 += usize::from(ShellFolder && Stream);
		s.3 += usize::from(FsDir == Some(true));
		s.4 += usize::from(ShellFolder && FsDir == Some(false));
	})?;
	Ok(s)

}

pub fn list_keys_only() -> anyhow::Result<Vec<String>> {

	let Folder = bin_folder()?;
	let mut Out = Vec::new();
	for_each_item(&Folder, |f, P| Out.push(fw_core::recycle_bin::key_of(&display_name(f, P, SHGDN_FORPARSING))))?;
	Ok(Out)

}

fn refuse_without_shell(Op: crate::engine_guard::Op) -> anyhow::Result<()> {

	use crate::engine_guard::{NoShellEngine, Plan, plan, shell_present};
	match plan(Op, shell_present()) {
		Plan::Shell => Ok(()),
		_ => Err(NoShellEngine { op: Op }.into()),
	}

}

pub fn list() -> anyhow::Result<Vec<RecycleItem>> {

	let Folder = bin_folder()?;
	let mut Out = Vec::new();
	for_each_item(&Folder, |f, P| Out.push(read_item(f, P)))?;
	Ok(Out)

}

pub fn restore(Items: &[RecycleItem]) -> anyhow::Result<()> {

	if Items.is_empty() {
		return Ok(());
	}
	refuse_without_shell(crate::engine_guard::Op::RestoreFromBin)?;
	invoke_on(Items, s!("undelete"))

}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Restored {
	pub done: Vec<(std::path::PathBuf, std::path::PathBuf)>,
	pub gone: usize,
	pub taken: Vec<(std::path::PathBuf, std::path::PathBuf)>,
}

pub fn restore_moved(Pairs: &[(std::path::PathBuf, std::path::PathBuf)], Cancel: &dyn Fn() -> bool) -> Restored {

	let mut Out = Restored::default();
	for (Orig, Bin) in Pairs {
		if Cancel() {
			break;
		}
		if std::fs::symlink_metadata(Bin).is_err() {
			Out.gone += 1;
			continue;
		}
		if std::fs::symlink_metadata(Orig).is_ok() {
			Out.taken.push((Orig.clone(), Bin.clone()));
			continue;
		}
		if let Some(Dir) = Orig.parent() {
			let _ = std::fs::create_dir_all(Dir);
		}
		match std::fs::rename(Bin, Orig) {
			Ok(()) => {
				Out.done.push((Orig.clone(), Bin.clone()));
				if let Some(Info) = info_record_of(Bin) {
					let _ = std::fs::remove_file(Info);
				}
			}
			Err(E) => {
				log::warn!("restore {}: {E}", Orig.display());
				Out.taken.push((Orig.clone(), Bin.clone()));
			}
		}
	}
	if !Out.done.is_empty() {
		crate::fastrecycle::notify_bin();
	}
	Out

}

fn info_record_of(Bin: &std::path::Path) -> Option<std::path::PathBuf> {

	let Name = Bin.file_name()?.to_string_lossy().into_owned();
	let Rest = Name.strip_prefix("$R")?;
	Some(Bin.with_file_name(format!("$I{Rest}")))

}

pub fn cut(Items: &[RecycleItem]) -> anyhow::Result<()> {

	if Items.is_empty() {
		return Ok(());
	}
	invoke_on(Items, s!("cut"))

}

fn data_object(Keys: &[String]) -> anyhow::Result<windows::Win32::System::Com::IDataObject> {

	let Folder = bin_folder()?;
	let Found = find_by_keys(&Folder, Keys)?;
	anyhow::ensure!(!Found.is_empty() && Found.len() == Keys.len(), crate::tr::tr("Öğeler Geri Dönüşüm Kutusu'nda bulunamadı"));
	let Raw: Vec<*const ITEMIDLIST> = Found.iter().map(|P| P.0 as *const _).collect();
	Ok(unsafe { Folder.GetUIObjectOf(HWND::default(), &Raw, None)? })

}

pub fn drag_out(Owner: HWND, UiThread: u32, Keys: &[String]) -> anyhow::Result<windows::Win32::System::Ole::DROPEFFECT> {

	let Data = data_object(Keys)?;
	crate::dnd::drag_data(Owner, UiThread, Data, windows::Win32::System::Ole::DROPEFFECT_MOVE)

}

pub fn drop_into(Owner: HWND, Dir: &std::path::Path, BinPaths: &[std::path::PathBuf]) -> anyhow::Result<()> {

	refuse_without_shell(crate::engine_guard::Op::RestoreFromBin)?;
	let Keys: Vec<String> = BinPaths.iter().map(|P| P.to_string_lossy().into_owned()).collect();
	let Data = data_object(&Keys)?;
	crate::sendto::drop_data(Owner, Dir, &Data, windows::Win32::System::Ole::DROPEFFECT_MOVE)

}

pub fn in_bin(path: &std::path::Path) -> bool {
	path.to_string_lossy().to_lowercase().contains("\\$recycle.bin\\")
}

fn invoke_on(Items: &[RecycleItem], Verb: PCSTR) -> anyhow::Result<()> {

	let Folder = bin_folder()?;
	let Wanted: Vec<String> = Items.iter().map(|I| I.parsing_path.clone()).collect();
	let Found = find_by_keys(&Folder, &Wanted)?;
	anyhow::ensure!(!Found.is_empty() && Found.len() == Wanted.len(), crate::tr::tr("Öğeler Geri Dönüşüm Kutusu'nda bulunamadı"));
	unsafe {
		let Raw: Vec<*const ITEMIDLIST> = Found.iter().map(|P| P.0 as *const _).collect();
		let Cm: IContextMenu = Folder.GetUIObjectOf(HWND::default(), &Raw, None)?;
		let Menu = CreatePopupMenu()?;
		let Res = (|| -> anyhow::Result<()> {
			Cm.QueryContextMenu(Menu, 0, 1, 0x7FFF, CMF_NORMAL).ok()?;
			let Info = CMINVOKECOMMANDINFO {
				cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
				lpVerb: Verb,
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

fn find_by_keys(Folder: &IShellFolder2, Wanted: &[String]) -> anyhow::Result<Vec<Pidl>> {

	let Bin: IShellFolder = Folder.cast()?;
	let mut Asked = HashSet::new();
	let mut Found = Vec::new();
	for path in Wanted {
		let Key = fw_core::recycle_bin::key_of(path);
		if path.is_empty() || !Asked.insert(Key.clone()) {
			continue;
		}
		let W: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
		let mut Child = std::ptr::null_mut();
		let Result = unsafe { Bin.ParseDisplayName(HWND::default(), None, PCWSTR(W.as_ptr()), None, &mut Child, std::ptr::null_mut()) };
		if let Err(E) = Result {
			if std::fs::symlink_metadata(path).is_err_and(|Failure| Failure.kind() == std::io::ErrorKind::NotFound) {
				continue;
			}
			return Err(E.into());
		}
		let pidl = Pidl(Child);
		anyhow::ensure!(!Child.is_null() && fw_core::recycle_bin::key_of(&display_name(Folder, Child, SHGDN_FORPARSING)) == Key,
			crate::tr::tr("Öğeler Geri Dönüşüm Kutusu'nda bulunamadı"));
		Found.push(pidl);
	}
	Ok(Found)

}

pub fn items_by_keys(Keys: &[String]) -> anyhow::Result<Vec<RecycleItem>> {

	let Folder = bin_folder()?;
	let Found = find_by_keys(&Folder, Keys)?;
	Ok(Found.iter().map(|P| read_item(&Folder, P.0)).collect())

}

const BIN_DELETE_QUIET_FLAGS: u32 = FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0 | FOF_SILENT.0;

const BIN_DELETE_ELEVATE_FLAGS: u32 = FOF_NOCONFIRMATION.0 | FOFX_SHOWELEVATIONPROMPT.0;

pub fn delete_by_keys(Keys: &[String]) -> anyhow::Result<()> {

	anyhow::ensure!(!Keys.is_empty(), "no items to delete");
	refuse_without_shell(crate::engine_guard::Op::DeleteFromBin)?;
	let Folder = bin_folder()?;
	let Found = find_by_keys(&Folder, Keys)?;
	anyhow::ensure!(!Found.is_empty(), crate::tr::tr("Öğeler Geri Dönüşüm Kutusu'nda bulunamadı"));
	anyhow::ensure!(Found.len() <= Keys.len(), "more items matched than were asked for");
	let Root = Pidl(unsafe { SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT.0 as u32, None)? });
	let mut Initial = Some(Found);
	run_delete_passes(
		|Flags| {
			let Pidls = match Initial.take() {
				Some(First) => First,
				None => {
					let Remaining = find_by_keys(&Folder, Keys)?;
					if Remaining.is_empty() {
						return Ok(None);
					}
					Remaining
				}
			};
			let Children: Vec<*const ITEMIDLIST> = Pidls.iter().map(|P| P.0 as *const _).collect();
			let Items = unsafe { SHCreateShellItemArray(Some(Root.0), None, Some(&Children))? };
			crate::fileops::delete_array_pass(&Items, Flags).map(Some)
		},
		crate::fastrecycle::notify_bin,
	)

}

fn run_delete_passes(
	mut RunPass: impl FnMut(u32) -> anyhow::Result<Option<crate::fileops::DeleteArrayPass>>,
	Notify: impl FnOnce(),
) -> anyhow::Result<()> {

	let Some(First) = RunPass(BIN_DELETE_QUIET_FLAGS)? else {
		return finish_delete_items(false, Notify);
	};
	let NeedsElevation = First.failures.iter().any(|&Hr| crate::fileops::needs_rights(Hr));
	if !NeedsElevation {
		if let Some(Failure) = First.perform_err {
			Notify();
			return Err(Failure.into());
		}
		return finish_delete_items(First.aborted, Notify);
	}
	match RunPass(BIN_DELETE_ELEVATE_FLAGS)? {
		Some(Second) => {
			if let Some(Failure) = Second.perform_err {
				Notify();
				return Err(Failure.into());
			}
			finish_delete_items(Second.aborted, Notify)
		}
		None => finish_delete_items(false, Notify),
	}

}

fn finish_delete_items(Aborted: bool, Notify: impl FnOnce()) -> anyhow::Result<()> {

	Notify();
	anyhow::ensure!(!Aborted, "the deletion was cancelled");
	Ok(())

}

pub struct ShellBin {
	dirs: Vec<PathBuf>,
	paths: HashMap<String, String>,
}

impl ShellBin {
	pub fn new(Paths: &[String]) -> Self {

		let Dirs: HashSet<_> = Paths.iter().filter_map(|P| Path::new(P).parent().map(Path::to_owned)).collect();
		let Paths = Paths.iter().map(|P| (fw_core::recycle_bin::key_of(P), P.clone())).collect();
		Self { dirs: Dirs.into_iter().collect(), paths: Paths }

	}
}

const SHELL_LIMIT: std::time::Duration = std::time::Duration::from_secs(600);

impl fw_core::recycle_bin::BinBackend for ShellBin {
	fn list_keys(&self) -> anyhow::Result<Vec<String>> {
		keys_of_dirs(&self.dirs)
	}
	fn delete_keys(&self, Keys: &[String]) -> anyhow::Result<()> {

		let Paths = Keys.iter().map(|K| self.paths.get(K).cloned()).collect::<Option<Vec<_>>>()
			.ok_or_else(|| anyhow::anyhow!(crate::tr::tr("Öğeler Geri Dönüşüm Kutusu'nda bulunamadı")))?;
		crate::sta::call(SHELL_LIMIT, move || delete_by_keys(&Paths)).unwrap_or_else(|| Err(anyhow::Error::new(fw_core::recycle_bin::TimedOut)))

	}
}

pub fn empty(Confirm: bool) -> anyhow::Result<()> {

	ensure_com();
	let Flags = if Confirm { 0 } else { SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND };
	unsafe { SHEmptyRecycleBinW(crate::fileops::dialog_owner(), PCWSTR::null(), Flags)? };
	Ok(())

}

pub fn empty_verified(Confirm: bool) -> fw_core::recycle_bin::EmptyReport {

	struct SystemEmpty {
		confirm: bool,
	}
	impl fw_core::recycle_bin::EmptyBackend for SystemEmpty {
		fn count(&self) -> anyhow::Result<u64> {
			info().map(|(N, _)| N)
		}
		fn empty(&self) -> anyhow::Result<()> {
			empty(self.confirm)
		}
	}
	fw_core::recycle_bin::empty_through(&SystemEmpty { confirm: Confirm })

}

pub fn info() -> anyhow::Result<(u64, u64)> {

	let mut I = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
	unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut I)? };
	Ok((I.i64NumItems.max(0) as u64, I.i64Size.max(0) as u64))

}

const RECORD_MAX: u64 = 128 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoRecord {
	pub size: u64,
	pub deleted: u64,
	pub original: String,
}

pub fn parse_info_record(Bytes: &[u8]) -> Option<InfoRecord> {

	let Word = |At: usize| -> Option<u64> { Bytes.get(At..At + 8).map(|B| u64::from_le_bytes(B.try_into().unwrap())) };
	let Version = Word(0)?;
	let Size = Word(8)?;
	let Deleted = Word(16)?;
	let Units: Vec<u16> = match Version {
		2 => {
			let Len = u32::from_le_bytes(Bytes.get(24..28)?.try_into().ok()?) as usize;
			Bytes.get(28..28usize.checked_add(Len.checked_mul(2)?)?)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
		}
		1 => Bytes.get(24..24 + 260 * 2)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect(),
		_ => return None,
	};
	let End = Units.iter().position(|&U| U == 0).unwrap_or(Units.len());
	let Original = String::from_utf16_lossy(&Units[..End]);
	(!Original.is_empty()).then_some(InfoRecord { size: Size, deleted: Deleted, original: Original })

}

fn read_record(Input: impl std::io::Read) -> std::io::Result<Option<InfoRecord>> {

	use std::io::Read;
	let mut Bytes = Vec::with_capacity(544);
	Input.take(RECORD_MAX + 1).read_to_end(&mut Bytes)?;
	Ok(if Bytes.len() as u64 > RECORD_MAX { None } else { parse_info_record(&Bytes) })

}

fn user_dirs() -> anyhow::Result<(Vec<PathBuf>, bool)> {

	let Sid = crate::dock::startuser::current_sid().ok_or_else(|| anyhow::anyhow!("missing user SID"))?;
	let Mask = unsafe { GetLogicalDrives() };
	anyhow::ensure!(Mask != 0, std::io::Error::last_os_error());
	let Letters: Vec<char> = (0..26u32)
		.filter(|I| Mask & (1 << I) != 0)
		.map(|I| (b'A' + I as u8) as char)
		.filter(|c| {
			let Root: Vec<u16> = format!("{c}:\\").encode_utf16().chain(std::iter::once(0)).collect();
			let Kind = unsafe { GetDriveTypeW(PCWSTR(Root.as_ptr())) };
			matches!(Kind, 2 | 3 | 6)
		})
		.collect();
	let mut Complete = true;
	let Dirs: Vec<PathBuf> = Letters
		.iter()
		.map(|&L| {
			let Fs = crate::drives::label_and_fs_of(Path::new(&format!("{L}:\\"))).map(|(_, Fs)| Fs).unwrap_or_default();
			bin_dir_for(L, &Sid, &Fs)
		})
		.collect();
	let Dirs = Dirs.into_iter().filter(|d| match d.try_exists() {
		Ok(Exists) => Exists,
		Err(E) if E.raw_os_error() == Some(windows::Win32::Foundation::ERROR_NOT_READY.0 as i32) => false,
		Err(E) => {
			Complete = false;
			log::debug!("recycle bin {}: {E}", d.display());
			false
		}
	}).collect();
	Ok((Dirs, Complete))

}

fn bin_dir_for(Letter: char, Sid: &str, FileSystem: &str) -> PathBuf {

	let Root = PathBuf::from(format!("{Letter}:\\$Recycle.Bin"));
	if FileSystem.to_ascii_uppercase().contains("FAT") { Root } else { Root.join(Sid) }

}

fn directory_attribute(Attributes: u32) -> bool {
	Attributes & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY.0 != 0
}

fn item_of_record(Dir: &Path, Record: &str, Rec: &InfoRecord) -> std::io::Result<Option<RecycleItem>> {

	use std::os::windows::fs::MetadataExt;
	let Some(Rest) = Record.strip_prefix("$I") else { return Ok(None) };
	let Parsing = Dir.join(format!("$R{Rest}"));
	let Meta = match std::fs::symlink_metadata(&Parsing) {
		Ok(Meta) => Meta,
		Err(E) if E.kind() == std::io::ErrorKind::NotFound => return Ok(None),
		Err(E) => return Err(E),
	};
	let IsDir = directory_attribute(Meta.file_attributes());
	let (OriginalLocation, Name) = match Rec.original.rsplit_once('\\') {
		Some((Folder, Name)) => (if Folder.ends_with(':') { format!("{Folder}\\") } else { Folder.to_string() }, Name.to_string()),
		None => (String::new(), Rec.original.clone()),
	};
	Ok(Some(RecycleItem {
		name: Name,
		original_location: OriginalLocation,
		deleted_ms: fw_core::format::filetime_to_unix_ms(Rec.deleted),
		size: Rec.size,
		parsing_path: Parsing.to_string_lossy().into_owned(),
		is_dir: IsDir,
	}))

}

#[derive(Default)]
pub struct Listing {
	pub skipped: usize,
	pub errors: usize,
}

fn visit_records(Dirs: &[PathBuf], Cancel: &dyn Fn() -> bool, mut Visit: impl FnMut(RecycleItem) -> bool) -> Listing {

	let mut Result = Listing::default();
	for Dir in Dirs {
		let Ok(Entries) = std::fs::read_dir(Dir) else {
			Result.errors += 1;
			continue;
		};
		for Entry in Entries {
			if Cancel() {
				return Result;
			}
			let Ok(E) = Entry else {
				Result.errors += 1;
				continue;
			};
			let Record = E.file_name();
			let Record = Record.to_string_lossy();
			if !Record.starts_with("$I") {
				continue;
			}
			match std::fs::File::open(E.path()).and_then(read_record).and_then(|Rec| match Rec {
				Some(Rec) => item_of_record(Dir, &Record, &Rec),
				None => Ok(None),
			}) {
				Ok(Some(Item)) => if !Visit(Item) { return Result; },
				Ok(None) => Result.skipped += 1,
				Err(_) => Result.errors += 1,
			}
		}
	}
	Result

}

fn list_records(Dirs: &[PathBuf], Batch: usize, Cancel: &dyn Fn() -> bool, OnBatch: &mut dyn FnMut(Vec<RecycleItem>)) -> Listing {

	let mut Out = Vec::new();
	let Result = visit_records(Dirs, Cancel, |Item| {
		Out.push(Item);
		if Out.len() >= Batch.max(1) {
			OnBatch(std::mem::take(&mut Out));
		}
		true
	});
	if !Out.is_empty() && !Cancel() {
		OnBatch(Out);
	}
	Result

}

pub fn load_records(Batch: usize, Cancel: &dyn Fn() -> bool, OnBatch: &mut dyn FnMut(Vec<RecycleItem>)) -> anyhow::Result<Listing> {

	let (Dirs, Complete) = user_dirs()?;
	if Dirs.is_empty() && !Complete {
		let Items = list()?;
		for Chunk in Items.chunks(Batch.max(1)) {
			if Cancel() { break; }
			OnBatch(Chunk.to_vec());
		}
		return Ok(Listing::default());
	}
	let mut Result = list_records(&Dirs, Batch, Cancel, OnBatch);
	Result.errors += usize::from(!Complete);
	Ok(Result)

}

fn has_records(Dirs: &[PathBuf]) -> Option<bool> {

	let mut Full = false;
	let Result = visit_records(Dirs, &|| false, |_| {
		Full = true;
		false
	});
	(Full || Result.errors == 0).then_some(Full)

}

pub fn is_full() -> Option<bool> {

	let (Dirs, Complete) = user_dirs().ok()?;
	has_records(&Dirs).filter(|Full| *Full || Complete)

}

fn latest_in(Dirs: &[PathBuf]) -> anyhow::Result<Option<RecycleItem>> {

	use std::io::{ErrorKind, Read};
	let Folders = Dirs.iter().map(std::fs::read_dir).collect::<std::io::Result<Vec<_>>>()?;
	let Entries = std::sync::Mutex::new(Folders.into_iter().flatten().enumerate());

	let Scan = || -> std::io::Result<Option<((u64, usize), RecycleItem)>> {
		let mut Best = None;
		loop {
			let Some((Index, Entry)) = Entries.lock().unwrap().next() else { break };
			let Entry = Entry?;
			let Name = Entry.file_name();
			let Name = Name.to_string_lossy();
			if !Name.starts_with("$I") {
				continue;
			}
			let path = Entry.path();
			let mut File = std::fs::File::open(&path)?;
			let mut Header = [0u8; 24];
			if let Err(E) = File.read_exact(&mut Header) {
				if E.kind() == ErrorKind::UnexpectedEof {
					continue;
				}
				return Err(E);
			}
			let Rank = (u64::from_le_bytes(Header[16..24].try_into().unwrap()), Index);
			if Best.as_ref().is_some_and(|(Old, _)| *Old >= Rank) {
				continue;
			}
			if let Some(Record) = read_record(Header.as_slice().chain(File))?
				&& let Some(Item) = item_of_record(path.parent().unwrap(), &Name, &Record)?
			{
				Best = Some((Rank, Item));
			}
		}
		Ok(Best)
	};

	std::thread::scope(|Scope| {
		let Helper = std::thread::Builder::new().spawn_scoped(Scope, &Scan).ok();
		let Local = Scan()?;
		let Other = match Helper {
			Some(Handle) => Handle.join().map_err(|_| anyhow::anyhow!("recycle bin reader failed"))??,
			None => None,
		};
		Ok(Local.into_iter().chain(Other).max_by_key(|(Rank, _)| *Rank).map(|(_, Item)| Item))
	})

}

pub fn latest_item() -> anyhow::Result<Option<RecycleItem>> {

	let (Dirs, Complete) = user_dirs()?;
	anyhow::ensure!(Complete, "incomplete recycle bin listing");
	latest_in(&Dirs)

}

fn keys_of_dirs(Dirs: &[PathBuf]) -> anyhow::Result<Vec<String>> {

	let mut Out = Vec::new();
	for Dir in Dirs {
		for Entry in std::fs::read_dir(Dir)? {
			let E = Entry?;
			if E.file_name().to_string_lossy().starts_with("$R") {
				Out.push(fw_core::recycle_bin::key_of(&E.path().to_string_lossy()));
			}
		}
	}
	Ok(Out)

}

#[cfg(test)]
mod tests {
	#[test]
	fn a_fat_volume_keeps_its_bin_files_in_the_bin_root() {

		use std::path::PathBuf;
		assert_eq!(super::bin_dir_for('F', "S-1-5-21-1", "exFAT"), PathBuf::from(r"F:\$Recycle.Bin"));
		assert_eq!(super::bin_dir_for('G', "S-1-5-21-1", "FAT32"), PathBuf::from(r"G:\$Recycle.Bin"));
		assert_eq!(super::bin_dir_for('C', "S-1-5-21-1", "NTFS"), PathBuf::from(r"C:\$Recycle.Bin\S-1-5-21-1"));
		assert_eq!(super::bin_dir_for('D', "S-1-5-21-1", ""), PathBuf::from(r"D:\$Recycle.Bin\S-1-5-21-1"), "unknown: as before");

	}

	use super::*;

	#[test]
	#[ignore]
	fn dropped_from_the_bin_on_a_folder_it_is_restored_there() {

		let Root = std::env::temp_dir().join(format!("fw-bindrop-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let (From, To) = (Root.join("from"), Root.join("to"));
		std::fs::create_dir_all(&From).unwrap();
		std::fs::create_dir_all(&To).unwrap();
		let Name = format!("fw-bindrop-{}.txt", std::process::id());
		std::fs::write(From.join(&Name), b"drop me").unwrap();
		crate::fileops::delete(&[From.join(&Name)], false).unwrap();
		let Item = list().unwrap().into_iter().find(|I| I.name == Name).expect("the file is in the bin");
		let BinPath = std::path::PathBuf::from(&Item.parsing_path);
		let Dir = To.clone();
		let (Tx, Rx) = std::sync::mpsc::channel();
		crate::sta::run(move |Owner| {
			let _ = Tx.send(drop_into(Owner, &Dir, &[BinPath]).map_err(|E| format!("{E:#}")));
		});
		Rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap().unwrap();
		let Arrived = To.join(&Name);
		let Deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
		while !Arrived.exists() && std::time::Instant::now() < Deadline {
			std::thread::sleep(std::time::Duration::from_millis(100));
		}
		assert_eq!(std::fs::read(&Arrived).ok().as_deref(), Some(&b"drop me"[..]), "restored under its own name");
		assert!(!list().unwrap().iter().any(|I| I.name == Name), "it left the bin");
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	#[ignore = "uses the real shell engine and the user's bin"]
	fn deleting_from_the_bin_opens_no_progress_window() {

		let Dir = std::env::temp_dir().join(format!("fw-bindel-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Name = format!("fw-bindel-{}.txt", std::process::id());
		std::fs::write(Dir.join(&Name), b"delete me").unwrap();
		crate::fileops::delete(&[Dir.join(&Name)], false).unwrap();
		let Item = list().unwrap().into_iter().find(|I| I.name == Name).expect("the file is in the bin");
		let Key = fw_core::recycle_bin::key_of(&Item.parsing_path);
		let (R, Seen) = crate::fileops::probe::engine_windows_during(move || {
			crate::sta::call(std::time::Duration::from_secs(60), move || delete_by_keys(&[Key])).map(|R| R.map_err(|E| format!("{E:#}")))
		});
		let _ = std::fs::remove_dir_all(&Dir);
		assert_eq!(R, Some(Ok(())));
		assert!(!list().unwrap().iter().any(|I| I.name == Name), "it left the bin");
		assert!(!crate::fileops::probe::opened(&Seen, "OperationStatusWindow"), "the engine showed its progress window: {Seen:?}");

	}

	#[test]
	#[ignore]
	fn cut_from_the_bin_and_paste_restores_it_there() {

		let Root = std::env::temp_dir().join(format!("fw-bincut-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let (From, To) = (Root.join("from"), Root.join("to"));
		std::fs::create_dir_all(&From).unwrap();
		std::fs::create_dir_all(&To).unwrap();
		let Name = format!("fw-bincut-{}.txt", std::process::id());
		std::fs::write(From.join(&Name), b"cut me").unwrap();
		crate::fileops::delete(&[From.join(&Name)], false).unwrap();
		let Item = list().unwrap().into_iter().find(|I| I.name == Name).expect("the file is in the bin");
		let (Ctx, Crx) = std::sync::mpsc::channel();
		crate::sta::run(move |_| {
			let _ = Ctx.send(cut(&[Item]).map_err(|E| format!("{E:#}")));
		});
		Crx.recv_timeout(std::time::Duration::from_secs(20)).unwrap().unwrap();
		let Target = crate::ctxmenu::ShellTarget::Background(To.clone());
		let (Tx, Rx) = std::sync::mpsc::channel();
		crate::sta::run(move |Owner| {
			let _ = Tx.send(crate::ctxmenu::invoke_verb(Owner, &Target, "paste", (0, 0)).map_err(|E| format!("{E:#}")));
		});
		Rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap().unwrap();
		let Landed = To.join(&Name);
		for _ in 0..50 {
			if Landed.exists() {
				break;
			}
			std::thread::sleep(std::time::Duration::from_millis(100));
		}
		assert!(Landed.exists(), "pasted under its own name");
		assert_eq!(std::fs::read(&Landed).unwrap(), b"cut me");
		assert!(!list().unwrap().iter().any(|I| I.name == Name), "gone from the bin");
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	#[ignore]
	fn many_deleted_from_the_bin_at_once() {

		let Root = std::env::temp_dir().join(format!("fw-binmany-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&Root).unwrap();
		let Tag = format!("fw-binmany-{}-", std::process::id());
		let Files: Vec<std::path::PathBuf> = (0..300).map(|I| Root.join(format!("{Tag}{I}.txt"))).collect();
		for f in &Files {
			std::fs::write(f, b"x").unwrap();
		}
		crate::fileops::delete(&Files, false).unwrap();
		let All = list().unwrap();
		let Keys: Vec<String> = All.iter().filter(|I| I.name.starts_with(&Tag)).map(|I| fw_core::recycle_bin::key_of(&I.parsing_path)).collect();
		eprintln!("{} in the bin, {} of them ours; deleting", All.len(), Keys.len());
		let T = std::time::Instant::now();
		let R = fw_core::recycle_bin::BinBackend::delete_keys(&ShellBin::new(&Keys), &Keys);
		eprintln!("delete_keys: {R:?} after {:?}", T.elapsed());
		let After = list().unwrap();
		eprintln!("{} in the bin after", After.len());
		let _ = std::fs::remove_dir_all(&Root);
		assert_eq!(After.iter().filter(|I| I.name.starts_with(&Tag)).count(), 0);

	}

	#[test]
	fn items_are_put_back_without_the_shell_and_missing_ones_are_counted() {

		let Root = std::env::temp_dir().join(format!("fw-restore-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let Bin = Root.join("bin");
		std::fs::create_dir_all(&Bin).unwrap();
		std::fs::write(Bin.join("$RA1.txt"), b"a").unwrap();
		std::fs::write(Bin.join("$IA1.txt"), b"info").unwrap();
		std::fs::write(Bin.join("$RC3.txt"), b"c").unwrap();
		std::fs::create_dir_all(Root.join("here")).unwrap();
		std::fs::write(Root.join("here").join("c.txt"), b"new c").unwrap();
		std::fs::write(Bin.join("$RD4.txt"), b"d").unwrap();
		let Pairs = vec![
			(Root.join("here").join("a.txt"), Bin.join("$RA1.txt")),
			(Root.join("here").join("b.txt"), Bin.join("$RB2.txt")),
			(Root.join("here").join("c.txt"), Bin.join("$RC3.txt")),
			(Root.join("gone").join("d.txt"), Bin.join("$RD4.txt")),
		];
		let R = restore_moved(&Pairs, &|| false);
		assert_eq!(R.done, vec![Pairs[0].clone(), Pairs[3].clone()]);
		assert_eq!(R.gone, 1);
		assert_eq!(R.taken, vec![(Root.join("here").join("c.txt"), Bin.join("$RC3.txt"))]);
		assert_eq!(std::fs::read(Root.join("here").join("a.txt")).unwrap(), b"a");
		assert!(!Bin.join("$IA1.txt").exists(), "the record goes with it");
		assert_eq!(std::fs::read(Root.join("gone").join("d.txt")).unwrap(), b"d", "its folder is made again");
		assert_eq!(std::fs::read(Root.join("here").join("c.txt")).unwrap(), b"new c", "a taken place is left alone");
		std::fs::write(Bin.join("$RE5.txt"), b"e").unwrap();
		let R = restore_moved(&[(Root.join("here").join("e.txt"), Bin.join("$RE5.txt"))], &|| true);
		assert_eq!(R, Restored::default());
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn info_works() {

		let (Count, Bytes) = info().unwrap();
		println!("recycle bin: {Count} items, {Bytes} bytes");

	}

	#[test]
	fn list_is_ok_and_consistent() {

		let Items = list().unwrap();
		for I in &Items {
			assert!(!I.parsing_path.is_empty() && !I.name.contains('\\'));
		}
		println!("{Items:#?}");

	}

	#[test]
	fn the_keys_only_listing_matches_the_full_one() {

		let mut Full: Vec<String> = list().unwrap().iter().map(|I| fw_core::recycle_bin::key_of(&I.parsing_path)).collect();
		let mut Keys = list_keys_only().unwrap();
		Full.sort();
		Keys.sort();
		assert_eq!(Keys, Full);
		println!("bin keys: {}", Keys.len());

	}

	#[test]
	fn restore_empty_slice_is_noop() {
		restore(&[]).unwrap();
	}

	#[test]
	fn without_a_shell_restoring_and_deleting_in_the_bin_are_refused() {

		use crate::engine_guard::{NoShellEngine, Op, with_no_shell};
		let Item = RecycleItem { name: "x".into(), original_location: String::new(), deleted_ms: 0, size: 0, parsing_path: "no-such-item".into(), is_dir: false };
		let E = with_no_shell(|| restore(&[Item])).expect_err("refused");
		assert_eq!(E.downcast_ref::<NoShellEngine>().map(|n| n.op), Some(Op::RestoreFromBin));
		let E = with_no_shell(|| delete_by_keys(&["no-such-key".to_string()])).expect_err("refused");
		assert_eq!(E.downcast_ref::<NoShellEngine>().map(|n| n.op), Some(Op::DeleteFromBin));

	}

	#[test]
	fn permanent_bin_delete_notifies_shell_icon_on_completion_or_partial_abort() {

		let mut Notified = false;
		super::finish_delete_items(false, || Notified = true).unwrap();
		assert!(Notified);

		let mut AbortedNotified = false;
		let Failure = super::finish_delete_items(true, || AbortedNotified = true).expect_err("aborted returns error");
		assert!(Failure.to_string().contains("cancelled"));
		assert!(AbortedNotified);

	}

	#[test]
	fn bin_delete_retries_with_elevation_only_on_access_denied_or_elevation_required() {

		use windows::Win32::Foundation::E_FAIL;
		use windows::Win32::UI::Shell::{COPYENGINE_E_ACCESS_DENIED_SRC, COPYENGINE_E_REQUIRES_ELEVATION};
		use crate::fileops::DeleteArrayPass;

		let mut Seen = Vec::new();
		let mut Notified = false;
		run_delete_passes(
			|Flags| {
				Seen.push(Flags);
				Ok(Some(DeleteArrayPass { aborted: false, failures: Vec::new(), perform_err: None }))
			},
			|| Notified = true,
		)
		.unwrap();
		assert_eq!(Seen, vec![BIN_DELETE_QUIET_FLAGS]);
		assert!(Notified);

		for RightsHr in [COPYENGINE_E_ACCESS_DENIED_SRC, COPYENGINE_E_REQUIRES_ELEVATION, windows::core::HRESULT(0x80070005_u32 as i32)] {
			let mut Seen = Vec::new();
			let mut Notified = false;
			run_delete_passes(
				|Flags| {
					Seen.push(Flags);
					if Seen.len() == 1 {
						Ok(Some(DeleteArrayPass { aborted: true, failures: vec![RightsHr], perform_err: None }))
					} else {
						Ok(Some(DeleteArrayPass { aborted: false, failures: Vec::new(), perform_err: None }))
					}
				},
				|| Notified = true,
			)
			.unwrap();
			assert_eq!(Seen, vec![BIN_DELETE_QUIET_FLAGS, BIN_DELETE_ELEVATE_FLAGS]);
			assert_eq!(BIN_DELETE_ELEVATE_FLAGS & FOF_NOERRORUI.0, 0);
			assert_eq!(BIN_DELETE_ELEVATE_FLAGS & FOF_SILENT.0, 0);
			assert_ne!(BIN_DELETE_ELEVATE_FLAGS & FOFX_SHOWELEVATIONPROMPT.0, 0);
			assert_ne!(BIN_DELETE_ELEVATE_FLAGS & FOF_NOCONFIRMATION.0, 0);
			assert!(Notified);
		}

		let mut Seen = Vec::new();
		let mut Notified = false;
		let Failure = run_delete_passes(
			|Flags| {
				Seen.push(Flags);
				if Seen.len() == 1 {
					Ok(Some(DeleteArrayPass { aborted: true, failures: vec![COPYENGINE_E_ACCESS_DENIED_SRC], perform_err: None }))
				} else {
					Ok(Some(DeleteArrayPass { aborted: true, failures: Vec::new(), perform_err: None }))
				}
			},
			|| Notified = true,
		)
		.expect_err("declined UAC must return cancelled");
		assert_eq!(Seen, vec![BIN_DELETE_QUIET_FLAGS, BIN_DELETE_ELEVATE_FLAGS]);
		assert!(Failure.to_string().contains("cancelled"));
		assert!(Notified);

		let mut Seen = Vec::new();
		let mut Notified = false;
		let Failure = run_delete_passes(
			|Flags| {
				Seen.push(Flags);
				Ok(Some(DeleteArrayPass { aborted: false, failures: vec![E_FAIL], perform_err: Some(windows::core::Error::from(E_FAIL)) }))
			},
			|| Notified = true,
		)
		.expect_err("non-rights error propagates");
		assert_eq!(Seen, vec![BIN_DELETE_QUIET_FLAGS]);
		assert!(Notified);
		let _ = Failure;

	}

	#[test]
	fn checked_delete_never_treats_an_unavailable_drive_as_success() {

		use fw_core::recycle_bin::{BinBackend, delete_through};
		struct LostDrive {
			bin: ShellBin,
			calls: std::cell::Cell<usize>,
			missing: PathBuf,
		}
		impl BinBackend for LostDrive {
			fn list_keys(&self) -> anyhow::Result<Vec<String>> {
				if self.calls.get() == 0 {
					self.bin.list_keys()
				} else {
					keys_of_dirs(&[self.bin.dirs[0].clone(), self.missing.clone()])
				}
			}
			fn delete_keys(&self, _: &[String]) -> anyhow::Result<()> {

				self.calls.set(self.calls.get() + 1);
				Ok(())

			}
		}
		let Root = std::env::temp_dir().join(format!("fw-verify-{}", std::process::id()));
		let a = Root.join("a");
		let B = Root.join("b");
		std::fs::create_dir(&Root).unwrap();
		std::fs::create_dir(&a).unwrap();
		std::fs::create_dir(&B).unwrap();
		let Paths = [a.join("$RABCDEF.İ"), B.join("$RAAAAAA.txt")].map(|P| {
			std::fs::write(&P, b"data").unwrap();
			P.to_string_lossy().into_owned()
		});
		let Fake = LostDrive { bin: ShellBin::new(&Paths), calls: 0.into(), missing: Root.join("unavailable") };
		assert_eq!(Fake.bin.paths[&fw_core::recycle_bin::key_of(&Paths[0])], Paths[0]);
		let Report = delete_through(&Fake, &Paths);
		assert!(Report.unknown && Report.error.is_some());
		assert_eq!((Report.deleted, Report.collateral, Fake.calls.get()), (0, 0, 1));
		let Unavailable = Fake.missing.join("$RABCDEF.İ").to_string_lossy().into_owned();
		let Before = LostDrive { bin: ShellBin::new(&[Paths[0].clone(), Unavailable]), calls: 0.into(), missing: Fake.missing };
		let Report = delete_through(&Before, &Paths);
		assert!(Report.error.is_some());
		assert_eq!(Before.calls.get(), 0);
		for P in Paths {
			std::fs::remove_file(P).unwrap();
		}
		for d in [a, B, Root] {
			std::fs::remove_dir(d).unwrap();
		}

	}

	#[test]
	fn record_links_use_the_directory_bit_without_following_the_target() {

		use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT};
		assert!(!directory_attribute(FILE_ATTRIBUTE_REPARSE_POINT.0));
		assert!(directory_attribute(FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_DIRECTORY.0));

	}

	#[test]
	fn record_latest_uses_the_full_filetime_and_breaks_ties_in_listing_order() {

		let Root = std::env::temp_dir().join(format!("fw-latest-time-{}", std::process::id()));
		std::fs::create_dir(&Root).unwrap();
		let Dirs = [Root.join("first"), Root.join("last")];
		for Dir in &Dirs {
			std::fs::create_dir(Dir).unwrap();
			std::fs::write(Dir.join("$Rtest"), b"data").unwrap();
		}
		let Time = 133_000_000_000_000_000;
		let Write = |I: usize, Deleted| {
			let Bytes = crate::fastrecycle::info_bytes(4, Deleted, &format!(r"C:\item{I}"));
			std::fs::write(Dirs[I].join("$Itest"), Bytes).unwrap();
		};
		Write(0, Time + 1);
		Write(1, Time);
		assert_eq!(latest_in(&Dirs).unwrap().unwrap().name, "item0");
		Write(1, Time + 1);
		assert_eq!(latest_in(&Dirs).unwrap().unwrap().name, "item1");
		let Bytes = crate::fastrecycle::info_bytes(4, Time + 2, r"C:\broken");
		std::fs::write(Dirs[1].join("$Itest"), &Bytes[..24]).unwrap();
		assert_eq!(latest_in(&Dirs).unwrap().unwrap().name, "item0");
		for Dir in &Dirs {
			std::fs::remove_file(Dir.join("$Itest")).unwrap();
			std::fs::remove_file(Dir.join("$Rtest")).unwrap();
			std::fs::remove_dir(Dir).unwrap();
		}
		std::fs::remove_dir(Root).unwrap();

	}

	#[test]
	fn record_icons_and_restore_last_require_an_intact_pair() {

		let Root = std::env::temp_dir().join(format!("fw-latest-{}", std::process::id()));
		std::fs::create_dir(&Root).unwrap();
		let Dirs = [Root.join("a"), Root.join("b")];
		for d in &Dirs {
			std::fs::create_dir(d).unwrap();
		}
		let Write = |Drive: usize, Suffix: &str, When: u64| {
			let Bytes = crate::fastrecycle::info_bytes(1, 133_000_000_000_000_000 + When * 10_000, &format!(r"C:\{Suffix}"));
			std::fs::write(Dirs[Drive].join(format!("$I{Suffix}")), Bytes).unwrap();
		};
		Write(0, "orphan", 3);
		std::fs::write(Dirs[0].join("$Ibad"), b"invalid").unwrap();
		std::fs::write(Dirs[0].join("$Rbad"), b"data").unwrap();
		assert_eq!(has_records(&Dirs), Some(false));
		assert_eq!(latest_in(&Dirs).unwrap(), None);
		Write(1, "new", 2);
		std::fs::write(Dirs[1].join("$Rnew"), b"data").unwrap();
		assert_eq!(has_records(&Dirs), Some(true));
		Write(0, "old", 1);
		std::fs::write(Dirs[0].join("$Rold"), b"data").unwrap();
		assert_eq!(latest_in(&Dirs).unwrap().unwrap().name, "new");
		assert!(latest_in(&[Dirs[0].clone(), Root.join("missing")]).is_err());
		for File in ["$Iorphan", "$Ibad", "$Rbad", "$Iold", "$Rold"] {
			std::fs::remove_file(Dirs[0].join(File)).unwrap();
		}
		for File in ["$Inew", "$Rnew"] {
			std::fs::remove_file(Dirs[1].join(File)).unwrap();
		}
		for d in &Dirs {
			std::fs::remove_dir(d).unwrap();
		}
		std::fs::remove_dir(Root).unwrap();

	}

	#[test]
	fn a_record_reads_back_as_it_was_written_and_older_ones_too() {

		let Bytes = crate::fastrecycle::info_bytes(78_391, 133_000_000_000_000_000, r"D:\a\b\c.o");
		assert_eq!(parse_info_record(&Bytes), Some(InfoRecord { size: 78_391, deleted: 133_000_000_000_000_000, original: r"D:\a\b\c.o".into() }));

		let mut V1 = 1u64.to_le_bytes().to_vec();
		V1.extend_from_slice(&7u64.to_le_bytes());
		V1.extend_from_slice(&9u64.to_le_bytes());
		let mut path: Vec<u16> = r"C:\eski.txt".encode_utf16().collect();
		path.resize(260, 0);
		for U in path {
			V1.extend_from_slice(&U.to_le_bytes());
		}
		assert_eq!(parse_info_record(&V1), Some(InfoRecord { size: 7, deleted: 9, original: r"C:\eski.txt".into() }));

		assert_eq!(parse_info_record(&[]), None);
		assert_eq!(parse_info_record(&Bytes[..20]), None, "shorter than a header");
		let mut OtherVersion = Bytes.clone();
		OtherVersion[0] = 3;
		assert_eq!(parse_info_record(&OtherVersion), None, "a version this does not know");
		let mut LyingLength = Bytes.clone();
		LyingLength[24] = 200;
		assert_eq!(parse_info_record(&LyingLength), None, "says the path is longer than the file");
		let mut NoPath = 2u64.to_le_bytes().to_vec();
		NoPath.extend_from_slice(&0u64.to_le_bytes());
		NoPath.extend_from_slice(&0u64.to_le_bytes());
		NoPath.extend_from_slice(&1u32.to_le_bytes());
		NoPath.extend_from_slice(&0u16.to_le_bytes());
		assert_eq!(parse_info_record(&NoPath), None, "says nothing about where the item came from");

	}

	#[test]
	fn the_items_of_a_bin_folder_are_listed_from_their_records() {

		let Root = std::env::temp_dir().join(format!("fw-binrecords-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let Bin = Root.join("bin");
		std::fs::create_dir_all(&Bin).unwrap();
		let Record = |Rest: &str, Size: u64, Deleted: u64, Original: &str| {
			std::fs::write(Bin.join(format!("$I{Rest}")), crate::fastrecycle::info_bytes(Size, Deleted, Original)).unwrap();
		};
		Record("AAAAAA.txt", 1234, 133_000_000_000_000_000, r"D:\İş\rapor.txt");
		std::fs::write(Bin.join("$RAAAAAA.txt"), b"x").unwrap();
		Record("BBBBBB", 0, 133_000_000_001_000_000, r"C:\klasör");
		std::fs::create_dir_all(Bin.join("$RBBBBBB")).unwrap();
		Record("CCCCCC.txt", 5, 0, r"C:\gone.txt");
		std::fs::write(Bin.join("$IDDDDDD.txt"), b"not a record").unwrap();
		std::fs::write(Bin.join("$RDDDDDD.txt"), b"x").unwrap();

		let mut Batches: Vec<Vec<RecycleItem>> = Vec::new();
		let Unreadable = list_records(&[Bin.clone()], 1, &|| false, &mut |B| Batches.push(B));
		assert_eq!(Unreadable.skipped, 2, "the record without its item and the one that is no record");
		assert_eq!(Batches.len(), 2, "one item in a batch");
		let Items: Vec<&RecycleItem> = Batches.iter().flatten().collect();
		assert_eq!(Items.len(), 2);

		let File = Items.iter().find(|I| I.name == "rapor.txt").expect("the file");
		assert_eq!(File.original_location, r"D:\İş");
		assert_eq!(File.size, 1234);
		assert_eq!(File.deleted_ms, fw_core::format::filetime_to_unix_ms(133_000_000_000_000_000));
		assert_eq!(File.parsing_path, Bin.join("$RAAAAAA.txt").to_string_lossy());
		assert!(!File.is_dir);

		let Folder = Items.iter().find(|I| I.name == "klasör").expect("the folder");
		assert_eq!(Folder.original_location, r"C:\", "the root of a drive keeps its backslash");
		assert!(Folder.is_dir);
		assert_eq!(Folder.parsing_path, Bin.join("$RBBBBBB").to_string_lossy());

		let Calls = std::cell::Cell::new(0);
		let mut none: Vec<Vec<RecycleItem>> = Vec::new();
		let _ = list_records(&[Bin.clone()], 10, &|| {
			Calls.set(Calls.get() + 1);
			Calls.get() > 1
		}, &mut |B| none.push(B));
		assert!(none.is_empty(), "cancelled before the first item was handed over");

		assert_eq!(has_records(&[Bin.clone()]), Some(true), "it has records");
		let Empty = Root.join("empty");
		std::fs::create_dir_all(&Empty).unwrap();
		assert_eq!(has_records(&[Empty.clone()]), Some(false), "a folder without records is an empty bin");
		assert_eq!(has_records(&[Empty.clone(), Root.join("no-such-folder")]), None);
		assert_eq!(has_records(&[Empty, Bin.clone()]), Some(true));
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn the_keys_of_a_bin_folder_are_its_items() {

		let Root = std::env::temp_dir().join(format!("fw-binkeys-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let Bin = Root.join("bin");
		std::fs::create_dir_all(&Bin).unwrap();
		std::fs::write(Bin.join("$RAAAAAA.txt"), b"x").unwrap();
		std::fs::write(Bin.join("$IAAAAAA.txt"), b"info").unwrap();
		std::fs::create_dir_all(Bin.join("$RBBBBBB")).unwrap();

		let mut Keys = keys_of_dirs(&[Bin.clone()]).unwrap();
		Keys.sort();
		let mut Wanted = vec![
			fw_core::recycle_bin::key_of(&Bin.join("$RAAAAAA.txt").to_string_lossy()),
			fw_core::recycle_bin::key_of(&Bin.join("$RBBBBBB").to_string_lossy()),
		];
		Wanted.sort();
		assert_eq!(Keys, Wanted);
		assert!(keys_of_dirs(&[Root.join("no-such-folder")]).is_err());
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	#[ignore]
	fn an_item_is_found_by_its_key_without_listing_the_bin() {

		let Dir = std::env::temp_dir().join(format!("fw-binkey-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Name = format!("fw-binkey-{}.txt", std::process::id());
		std::fs::write(Dir.join(&Name), b"find me").unwrap();

		let Dirs = user_dirs().unwrap().0;
		let Before: HashSet<String> = keys_of_dirs(&Dirs).unwrap().into_iter().collect();
		crate::fileops::delete(&[Dir.join(&Name)], false).unwrap();
		let Key = keys_of_dirs(&Dirs).unwrap().into_iter().find(|K| !Before.contains(K)).expect("the file is in the bin");
		let NotThere = "c:\\$recycle.bin\\no-such-user\\$rnosuchitem.txt".to_string();

		let (Tx, Rx) = std::sync::mpsc::channel();
		let (K, G, N) = (Key.clone(), NotThere.clone(), Name.clone());
		crate::sta::run(move |_| {
			let Out = (|| -> anyhow::Result<std::time::Duration> {
				let Folder = bin_folder()?;
				let T = std::time::Instant::now();
				let Found = find_by_keys(&Folder, &[K.clone(), G.clone()])?;
				let Took = T.elapsed();
				let Names: Vec<String> = Found.iter().map(|P| fw_core::recycle_bin::key_of(&display_name(&Folder, P.0, SHGDN_FORPARSING))).collect();
				anyhow::ensure!(Names.contains(&K), "the item asked for was not found");
				anyhow::ensure!(!Names.contains(&G), "an item that is not in the bin was found");
				let Items = items_by_keys(&[K.clone()])?;
				anyhow::ensure!(Items.len() == 1 && Items[0].name == N && fw_core::recycle_bin::key_of(&Items[0].parsing_path) == K, "read back as the one item: {Items:?}");
				delete_by_keys(&[K])?;
				Ok(Took)
			})();
			let _ = Tx.send(Out.map_err(|E| format!("{E:#}")));
		});
		let R = Rx.recv_timeout(std::time::Duration::from_secs(180)).unwrap();
		eprintln!("found by its key, read back and deleted: {R:?}");
		let _ = std::fs::remove_dir_all(&Dir);
		R.unwrap();
		assert!(!keys_of_dirs(&user_dirs().unwrap().0).unwrap().contains(&Key), "it left the bin");

	}
}

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::EnhancedStorage::{PKEY_DateCreated, PKEY_DateModified, PKEY_FileName, PKEY_Size};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FLAGS, SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
	BHID_EnumItems, IEnumShellItems, ILGetSize, IShellItem, IShellItem2, SEE_MASK_FLAG_NO_UI, SEE_MASK_IDLIST, SEE_MASK_NOASYNC,
	SHCreateItemFromIDList, SHCreateItemFromParsingName, SHELLEXECUTEINFOW, SHGetIDListFromObject, SHParseDisplayName,
	ShellExecuteExW, SIGDN, SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{Interface, PCWSTR};

use crate::shell::ensure_com;

pub const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
pub const NETWORK: &str = "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellChild {
	pub name: String,
	pub parsing: String,
	pub is_folder: bool,
	pub fs_path: Option<PathBuf>,
	pub size: Option<u64>,
	pub modified_ms: Option<i64>,
	pub created_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
	pub parsing: String,
	pub name: String,
	pub fs_path: Option<PathBuf>,
}

fn display(Item: &IShellItem, Sigdn: SIGDN) -> Option<String> {
	unsafe {
		let P = Item.GetDisplayName(Sigdn).ok()?;
		let S = P.to_string().ok();
		CoTaskMemFree(Some(P.0 as *const _));
		S
	}
}

fn attrs(Item: &IShellItem, Mask: SFGAO_FLAGS) -> SFGAO_FLAGS {
	unsafe { Item.GetAttributes(Mask).unwrap_or_default() }
}

fn filetime_ms(Ft: FILETIME) -> i64 {

	let T = (u64::from(Ft.dwHighDateTime) << 32) | u64::from(Ft.dwLowDateTime);
	(T / 10_000) as i64 - 11_644_473_600_000

}

pub(crate) fn bind(Parsing: &str) -> anyhow::Result<IShellItem> {

	ensure_com();
	let Target = Parsing.trim();
	match by_name(Target) {
		Ok(Item) => Ok(Item),
		Err(E) => by_id_list(Target).or_else(|| walk_to(Target)).ok_or_else(|| anyhow::Error::from(E)),
	}

}

static ID_LISTS: Mutex<Option<IdLists>> = Mutex::new(None);

const ID_LISTS_MAX_BYTES: usize = 32 << 20;

struct IdLists {
	map: HashMap<String, Vec<u8>>,
	bytes: usize,
	max: usize,
}

impl IdLists {
	fn new(Max: usize) -> Self {
		Self { map: HashMap::new(), bytes: 0, max: Max }
	}

	fn insert(&mut self, Parsing: &str, Id: Vec<u8>) {

		if Id.len() > self.max {
			return;
		}
		if self.bytes + Id.len() > self.max {
			self.map.clear();
			self.bytes = 0;
		}
		self.bytes += Id.len();
		if let Some(Old) = self.map.insert(Parsing.to_lowercase(), Id) {
			self.bytes -= Old.len();
		}

	}

	fn get(&self, Parsing: &str) -> Option<&[u8]> {
		self.map.get(&Parsing.to_lowercase()).map(Vec::as_slice)
	}
}

fn remember(Item: &IShellItem, Parsing: &str) {

	let Ok(Pidl) = (unsafe { SHGetIDListFromObject(Item) }) else { return };
	let Id = unsafe { std::slice::from_raw_parts(Pidl as *const u8, ILGetSize(Some(Pidl)) as usize).to_vec() };
	unsafe { CoTaskMemFree(Some(Pidl as *const _)) };
	ID_LISTS.lock().get_or_insert_with(|| IdLists::new(ID_LISTS_MAX_BYTES)).insert(Parsing, Id);

}

fn by_id_list(Parsing: &str) -> Option<IShellItem> {

	let Id = ID_LISTS.lock().as_ref()?.get(Parsing)?.to_vec();
	unsafe { SHCreateItemFromIDList(Id.as_ptr() as *const ITEMIDLIST) }.ok()

}

fn by_name(Parsing: &str) -> windows::core::Result<IShellItem> {

	let W = crate::wide::shell_name(Parsing);
	unsafe { SHCreateItemFromParsingName(PCWSTR(W.as_ptr()), None) }

}

fn walk_to(Target: &str) -> Option<IShellItem> {

	let mut Cut = Target.len();
	let mut Found = None;
	for _ in 0..12 {
		Cut = Target[..Cut].rfind('\\')?;
		let Above = &Target[..Cut];
		if Above.len() < 3 || Above.ends_with('\\') || Above.ends_with('?') {
			continue;
		}
		if let Ok(Item) = by_name(Above) {
			Found = Some(Item);
			break;
		}
	}
	let mut Item = Found?;
	for _ in 0..64 {
		let Here = display(&Item, SIGDN_DESKTOPABSOLUTEPARSING)?;
		if Here.eq_ignore_ascii_case(Target) {
			return Some(Item);
		}
		Item = child_toward(&Item, Target)?;
	}
	None

}

fn child_toward(Item: &IShellItem, Target: &str) -> Option<IShellItem> {

	let En: IEnumShellItems = unsafe { Item.BindToHandler(None, &BHID_EnumItems).ok()? };
	loop {
		let mut Buf: [Option<IShellItem>; 32] = Default::default();
		let mut Got = 0u32;
		let _ = unsafe { En.Next(&mut Buf, Some(&mut Got)) };
		if Got == 0 {
			return None;
		}
		for c in Buf.into_iter().take(Got as usize).flatten() {
			let Some(Name) = display(&c, SIGDN_DESKTOPABSOLUTEPARSING) else { continue };
			remember(&c, &Name);
			if leads_to(&Name, Target) {
				return Some(c);
			}
		}
		if Got < 32 {
			return None;
		}
	}

}

fn leads_to(Name: &str, Target: &str) -> bool {

	let (N, T) = (Name.to_lowercase(), Target.to_lowercase());
	T == N || T.strip_prefix(&N).is_some_and(|Rest| Rest.starts_with('\\'))

}

fn name_with_extension(Display: &str, FileName: &str) -> Option<String> {

	let (Stem, Ext) = FileName.rsplit_once('.')?;
	(!Ext.is_empty() && !Ext.contains(['\\', '/']) && Stem == Display).then(|| FileName.to_string())

}

fn child_of(Item: &IShellItem) -> Option<ShellChild> {

	let Parsing = display(Item, SIGDN_DESKTOPABSOLUTEPARSING)?;
	let mut Name = display(Item, SIGDN_NORMALDISPLAY).unwrap_or_else(|| Parsing.clone());
	let a = attrs(Item, SFGAO_FOLDER | SFGAO_FILESYSTEM | SFGAO_STREAM);
	let IsFolder = a.contains(SFGAO_FOLDER) && !a.contains(SFGAO_STREAM);
	let FsPath = a.contains(SFGAO_FILESYSTEM).then(|| display(Item, SIGDN_FILESYSPATH)).flatten().map(PathBuf::from);
	if FsPath.is_none() {
		remember(Item, &Parsing);
	}
	let (mut Size, mut ModifiedMs, mut CreatedMs) = (None, None, None);
	if let Ok(I2) = Item.cast::<IShellItem2>() {
		if !IsFolder {
			Size = unsafe { I2.GetUInt64(&PKEY_Size).ok() };
		}
		if !IsFolder && FsPath.is_none() {
			let FileName = unsafe { I2.GetString(&PKEY_FileName) }.ok().and_then(|P| unsafe {
				let S = P.to_string().ok();
				CoTaskMemFree(Some(P.0 as *const _));
				S
			});
			if let Some(Full) = FileName.as_deref().and_then(|F| name_with_extension(&Name, F)) {
				Name = Full;
			}
		}
		ModifiedMs = unsafe { I2.GetFileTime(&PKEY_DateModified).ok() }.map(filetime_ms).filter(|&M| M > 0);
		CreatedMs = unsafe { I2.GetFileTime(&PKEY_DateCreated).ok() }.map(filetime_ms).filter(|&M| M > 0);
	}
	Some(ShellChild { name: Name, parsing: Parsing, is_folder: IsFolder, fs_path: FsPath, size: Size, modified_ms: ModifiedMs, created_ms: CreatedMs })

}

fn enumerate(Item: &IShellItem, PerBatch: usize, Cancel: &dyn Fn() -> bool, OnBatch: &mut dyn FnMut(Vec<ShellChild>)) -> anyhow::Result<usize> {

	let En: IEnumShellItems = match unsafe { Item.BindToHandler(None, &BHID_EnumItems) } {
		Ok(En) => En,
		Err(E) if needs_folder_enum(E.code()) => return enumerate_folder(Item, PerBatch, Cancel, OnBatch),
		Err(E) => return Err(E.into()),
	};
	let mut Total = 0;
	let PerBatch = PerBatch.clamp(1, 32);
	loop {
		if Cancel() {
			break;
		}
		let mut Buf: [Option<IShellItem>; 32] = Default::default();
		let mut Got = 0u32;
		let _ = unsafe { En.Next(&mut Buf[..PerBatch], Some(&mut Got)) };
		if Got == 0 {
			break;
		}
		let Batch: Vec<ShellChild> = Buf.iter().take(Got as usize).flatten().filter_map(child_of).collect();
		Total += Batch.len();
		if !Batch.is_empty() {
			OnBatch(Batch);
		}
		if (Got as usize) < PerBatch {
			break;
		}
	}
	Ok(Total)

}

fn needs_folder_enum(Code: windows::core::HRESULT) -> bool {
	Code == windows::Win32::Foundation::E_NOINTERFACE || Code == windows::Win32::Foundation::E_NOTIMPL
}

fn enumerate_folder(Item: &IShellItem, PerBatch: usize, Cancel: &dyn Fn() -> bool, OnBatch: &mut dyn FnMut(Vec<ShellChild>)) -> anyhow::Result<usize> {

	use windows::Win32::UI::Shell::{BHID_SFObject, IEnumIDList, IShellFolder, SHCONTF_FOLDERS, SHCONTF_INCLUDEHIDDEN, SHCONTF_NONFOLDERS, SHCreateItemWithParent};
	let Folder: IShellFolder = unsafe { Item.BindToHandler(None, &BHID_SFObject)? };
	let mut En: Option<IEnumIDList> = None;
	let Flags = (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0 | SHCONTF_INCLUDEHIDDEN.0) as u32;
	unsafe { Folder.EnumObjects(windows::Win32::Foundation::HWND::default(), Flags, &mut En) }.ok()?;
	let Some(En) = En else { return Ok(0) };
	let PerBatch = PerBatch.clamp(1, 32);
	let mut Total = 0;
	let mut Batch = Vec::with_capacity(PerBatch);
	loop {
		if Cancel() {
			break;
		}
		let mut Pidl = [std::ptr::null_mut::<ITEMIDLIST>(); 1];
		let mut Got = 0u32;
		if unsafe { En.Next(&mut Pidl, Some(&mut Got)) }.is_err() || Got == 0 {
			break;
		}
		let Child: Option<IShellItem> = unsafe { SHCreateItemWithParent(None, &Folder, Pidl[0]) }.ok();
		unsafe { CoTaskMemFree(Some(Pidl[0] as *const _)) };
		if let Some(c) = Child.as_ref().and_then(child_of) {
			Batch.push(c);
		}
		if Batch.len() >= PerBatch {
			Total += Batch.len();
			OnBatch(std::mem::take(&mut Batch));
		}
	}
	if !Batch.is_empty() {
		Total += Batch.len();
		OnBatch(Batch);
	}
	Ok(Total)

}

pub fn file_attributes(path: &Path) -> Option<u32> {

	use windows::Win32::Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
	let Value = unsafe { GetFileAttributesW(PCWSTR(crate::wide::long_path(path).as_ptr())) };
	(Value != INVALID_FILE_ATTRIBUTES).then_some(Value)

}

pub fn list(Parsing: &str, Cancel: &dyn Fn() -> bool, OnBatch: &mut dyn FnMut(Vec<ShellChild>)) -> anyhow::Result<usize> {

	let Item = bind(Parsing).inspect_err(|E| log::warn!("shell folder: could not open {Parsing}: {E:#}"))?;
	let PerBatch = if Parsing.eq_ignore_ascii_case(NETWORK) { 1 } else { 32 };
	enumerate(&Item, PerBatch, Cancel, OnBatch).inspect_err(|E| log::warn!("shell folder: could not list {Parsing}: {E:#}"))

}

pub fn to_lines(Children: &[ShellChild]) -> String {
	Children
		.iter()
		.filter(|c| !c.parsing.contains(['\t', '\n']) && !c.name.contains(['\t', '\n']))
		.map(|c| format!("{}\t{}\t{}\n", u8::from(c.is_folder), c.parsing, c.name))
		.collect()
}

pub fn from_lines(Text: &str) -> Vec<ShellChild> {
	Text.lines()
		.filter_map(|L| {
			let mut Parts = L.splitn(3, '\t');
			let Folder = Parts.next()? == "1";
			let Parsing = Parts.next().filter(|P| !P.is_empty())?.to_string();
			let Name = Parts.next()?.to_string();
			Some(ShellChild { name: Name, parsing: Parsing, is_folder: Folder, fs_path: None, size: None, modified_ms: None, created_ms: None })
		})
		.collect()
}

pub fn display_name(Parsing: &str) -> Option<String> {
	display(&bind(Parsing).ok()?, SIGDN_NORMALDISPLAY)
}

pub fn parent(Parsing: &str) -> Option<Place> {

	let Item = bind(Parsing).ok()?;
	let Up = unsafe { Item.GetParent().ok()? };
	place_of(&Up)

}

fn place_of(Item: &IShellItem) -> Option<Place> {

	let Parsing = display(Item, SIGDN_DESKTOPABSOLUTEPARSING)?;
	let Name = display(Item, SIGDN_NORMALDISPLAY).unwrap_or_else(|| Parsing.clone());
	let FsPath = attrs(Item, SFGAO_FILESYSTEM).contains(SFGAO_FILESYSTEM).then(|| display(Item, SIGDN_FILESYSPATH)).flatten().map(PathBuf::from);
	Some(Place { parsing: Parsing, name: Name, fs_path: FsPath })

}

const APPLETS: &[&str] = &[
	"26ee0668-a00a-44d7-9371-beb064c98683",
	"21ec2020-3aea-1069-a2dd-08002b30309d",
	"5399e694-6ce5-4d6c-8fce-1d8870fdcba0",
	"ed7ba470-8e54-465e-825c-99712043e01c",
	"2227a280-3aea-1069-a2de-08002b30309d",
	"7007acc7-3202-11d1-aad2-00805fc1270e",
	"7b81be6a-ce2b-4676-a29e-eb907a5126c5",
	"4234d49b-0245-4df3-b780-3893943456e1",
	"e7de9b1a-7533-4556-b2f7-9b3ac4b0cb2d",
	"9343812e-1c37-4a49-a12e-4b2d810d956b",
];

pub fn is_applet(Parsing: &str) -> bool {

	let P = Parsing.to_ascii_lowercase();
	APPLETS.iter().any(|G| P.contains(G))

}

pub fn browsable(S: &str) -> Option<Place> {

	let Item = bind(S).ok()?;
	if !attrs(&Item, SFGAO_FOLDER).contains(SFGAO_FOLDER) {
		return None;
	}
	let place = place_of(&Item)?;
	if is_applet(&place.parsing) || is_applet(S) {
		return None;
	}
	unsafe { Item.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems).ok()? };
	Some(place)

}

pub fn devices() -> Vec<ShellChild> {

	let mut Out = Vec::new();
	let Ok(Pc) = bind(THIS_PC) else { return Out };
	let _ = enumerate(&Pc, 32, &|| false, &mut |B| Out.extend(B.into_iter().filter(|c| c.fs_path.is_none() && c.is_folder)));
	Out.retain(|c| !is_applet(&c.parsing));
	Out

}

pub fn copy_out(Sources: &[String], Dest: &Path) -> anyhow::Result<bool> {

	use windows::Win32::UI::Shell::FOF_NOCONFIRMMKDIR;
	let Src: Vec<PathBuf> = Sources.iter().map(PathBuf::from).collect();
	match crate::fileops::shell_copy(&Src, Dest, FOF_NOCONFIRMMKDIR.0 as u32) {
		Ok(()) => Ok(true),
		Err(E) if E.to_string().contains("aborted") => Ok(false),
		Err(E) => Err(E),
	}

}

pub(crate) fn device_of(Name: &str) -> Option<&str> {

	let Head = Name.get(..THIS_PC.len()).filter(|H| H.eq_ignore_ascii_case(THIS_PC))?;
	let Rest = Name[Head.len()..].strip_prefix('\\')?;
	let Own = if Rest.starts_with(r"\\?\") { 4 } else { 0 };
	let End = Rest[Own..].find('\\').map_or(Rest.len(), |I| Own + I);
	(End > Own).then(|| &Name[..Head.len() + 1 + End])

}

pub(crate) fn is_namespace_name(S: &str) -> bool {
	S.trim_start().starts_with("::")
}

pub(crate) fn id_list(Parsing: &str) -> anyhow::Result<*mut ITEMIDLIST> {

	ensure_com();
	let W = crate::wide::shell_name(Parsing.trim());
	let mut Pidl: *mut ITEMIDLIST = std::ptr::null_mut();
	match unsafe { SHParseDisplayName(PCWSTR(W.as_ptr()), None, &mut Pidl, 0, None) } {
		Ok(()) => Ok(Pidl),
		Err(E) if is_namespace_name(Parsing) => {
			let Item = bind(Parsing).map_err(|_| anyhow::Error::from(E))?;
			Ok(unsafe { windows::Win32::UI::Shell::SHGetIDListFromObject(&Item)? })
		}
		Err(E) => Err(E.into()),
	}

}

pub fn open(Parsing: &str) -> anyhow::Result<()> {

	let Pidl = id_list(Parsing)?;
	unsafe {
		let mut Info = SHELLEXECUTEINFOW {
			cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
			fMask: SEE_MASK_IDLIST | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
			lpIDList: Pidl as *mut _,
			nShow: SW_SHOWNORMAL.0,
			..Default::default()
		};
		let R = ShellExecuteExW(&mut Info);
		CoTaskMemFree(Some(Pidl as *const _));
		R?;
	}
	Ok(())

}

pub fn last_segment(Parsing: &str) -> &str {

	let T = Parsing.trim_end_matches('\\');
	T.rsplit('\\').next().unwrap_or(T)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_hidden_extension_comes_back_from_the_file_name() {

		assert_eq!(name_with_extension("IMG_0542", "IMG_0542.JPG").as_deref(), Some("IMG_0542.JPG"));
		assert_eq!(name_with_extension("IMG_0543", "IMG_0543.HEIC").as_deref(), Some("IMG_0543.HEIC"));
		assert_eq!(name_with_extension("IMG_0542.JPG", "IMG_0542.JPG"), None, "already shown with it");
		assert_eq!(name_with_extension("Camera", "DCIM_100.JPG"), None, "another name entirely");
		assert_eq!(name_with_extension("notes", "notes"), None);
		assert_eq!(name_with_extension("notes", "notes."), None);

	}

	#[test]
	fn a_kept_list_reads_back() {

		let Kids = vec![
			ShellChild { name: "NAS".into(), parsing: r"\\NAS".into(), is_folder: true, fs_path: None, size: None, modified_ms: None, created_ms: None },
			ShellChild { name: "Printer".into(), parsing: "::{X}\\uuid:1".into(), is_folder: false, fs_path: None, size: None, modified_ms: None, created_ms: None },
		];
		assert_eq!(from_lines(&to_lines(&Kids)), Kids);
		assert!(from_lines("garbage\n\t\t\n").is_empty());

	}

	#[test]
	fn shell_items_read_creation_and_modification_times() {

		assert!(filetime_ms(FILETIME::default()) <= 0, "an unset FILETIME filters out to None");
		let Dir = std::env::temp_dir().join(format!("fw-shellfolder-dates-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(Dir.join("photo.jpg"), b"jpeg").unwrap();
		let mut Got = Vec::new();
		list(&Dir.to_string_lossy(), &|| false, &mut |B| Got.extend(B)).expect("temp dir enumerates");
		let _ = std::fs::remove_dir_all(&Dir);
		let Item = Got.iter().find(|c| c.name.starts_with("photo")).unwrap_or_else(|| panic!("photo.jpg in {Got:?}"));
		assert!(Item.modified_ms.is_some_and(|m| m > 0), "{Item:?}");
		assert!(Item.created_ms.is_some_and(|c| c > 0), "{Item:?}");

	}

	#[test]
	fn libraries_list_and_parsing_names_round_trip() {

		let mut Got = Vec::new();
		let N = list("::{031E4825-7B94-4DC3-B131-E946B44C8DD5}", &|| false, &mut |B| Got.extend(B)).expect("libraries enumerate");
		assert_eq!(N, Got.len());
		for c in &Got {
			assert!(!c.name.is_empty() && !c.parsing.is_empty(), "{c:?}");
			assert_eq!(display_name(&c.parsing).as_deref(), Some(c.name.as_str()), "{c:?}");
		}
		eprintln!("libraries: {:?}", Got.iter().map(|c| (&c.name, &c.parsing, c.is_folder)).collect::<Vec<_>>());

	}

	#[test]
	fn this_pc_children_and_devices_do_not_panic() {

		let mut Got = Vec::new();
		list(THIS_PC, &|| false, &mut |B| Got.extend(B)).expect("this pc");
		assert!(Got.iter().any(|c| c.fs_path.is_some()), "a drive is expected: {Got:?}");
		for D in devices() {
			assert!(D.fs_path.is_none() && D.is_folder, "{D:?}");
		}

	}

	#[test]
	fn network_enumerates_or_fails_cleanly() {

		let mut N = 0;
		let _ = list(NETWORK, &|| false, &mut |B| N += B.len());
		eprintln!("network items: {N}");

	}

	#[test]
	fn cancel_stops_early() {

		let mut Batches = 0;
		let _ = list(THIS_PC, &|| true, &mut |_| Batches += 1);
		assert_eq!(Batches, 0);

	}

	#[test]
	fn applets_are_left_to_explorer() {

		assert!(is_applet("::{26EE0668-A00A-44D7-9371-BEB064C98683}"));
		assert!(is_applet("::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0\\::{21EC2020-3AEA-1069-A2DD-08002B30309D}"));
		assert!(!is_applet("::{031E4825-7B94-4DC3-B131-E946B44C8DD5}"));
		assert!(browsable("::{26EE0668-A00A-44D7-9371-BEB064C98683}").is_none());
		assert!(browsable("shell:ControlPanelFolder").is_none());
		let Lib = browsable("::{031E4825-7B94-4DC3-B131-E946B44C8DD5}").expect("libraries browse");
		assert!(!Lib.name.is_empty());
		assert!(browsable("::{00000000-0000-0000-0000-000000000000}").is_none());

	}

	#[test]
	fn parent_goes_up_the_namespace() {

		let mut Got = Vec::new();
		list("::{031E4825-7B94-4DC3-B131-E946B44C8DD5}", &|| false, &mut |B| Got.extend(B)).unwrap();
		if let Some(c) = Got.first() {
			let Up = parent(&c.parsing).expect("a library has a parent");
			assert!(!Up.name.is_empty());
		}

	}

	#[test]
	fn items_without_a_path_copy_out() {

		if crate::engine_guard::not_run_without_shell("items_without_a_path_copy_out") {
			return;
		}
		let Dir = std::env::temp_dir().join(format!("fw-shellfolder-test-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("src")).unwrap();
		std::fs::write(Dir.join("src").join("hello.txt"), b"hello from a shell folder").unwrap();
		let Zip = Dir.join("t.zip");
		let Status = std::process::Command::new("powershell")
			.args(["-NoProfile", "-Command", &format!("Compress-Archive -Path '{}' -DestinationPath '{}'", Dir.join("src").join("hello.txt").display(), Zip.display())])
			.status()
			.expect("powershell");
		assert!(Status.success());
		let mut Got = Vec::new();
		list(&Zip.to_string_lossy(), &|| false, &mut |B| Got.extend(B)).expect("zip enumerates");
		let Item = Got.iter().find(|c| c.name.starts_with("hello")).unwrap_or_else(|| panic!("hello.txt in {Got:?}"));
		assert!(Item.fs_path.is_none(), "{Item:?}");
		assert!(!Item.is_folder);
		assert_eq!(Item.size, Some(25), "{Item:?}");
		let Out = Dir.join("out");
		std::fs::create_dir_all(&Out).unwrap();
		assert!(copy_out(&[Item.parsing.clone()], &Out).expect("copy out"));
		let Copied: Vec<_> = std::fs::read_dir(&Out).unwrap().map(|E| E.unwrap().path()).collect();
		assert_eq!(Copied.len(), 1, "{Copied:?}");
		assert_eq!(std::fs::read(&Copied[0]).unwrap(), b"hello from a shell folder");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn last_segment_of_parsing_names() {

		assert_eq!(last_segment(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\Foo"), "Foo");
		assert_eq!(last_segment("Foo"), "Foo");

	}
}

#[cfg(test)]
mod walk_tests {
	use super::leads_to;

	#[test]
	fn a_folder_without_an_item_enumerator_is_listed_the_older_way() {

		use windows::Win32::Foundation::{E_ACCESSDENIED, E_NOINTERFACE, E_NOTIMPL};
		assert!(super::needs_folder_enum(E_NOINTERFACE), "0x80004002, the Xunlei folder of issue 2210");
		assert!(super::needs_folder_enum(E_NOTIMPL));
		assert!(!super::needs_folder_enum(E_ACCESSDENIED), "a refusal stays a refusal");

	}

	#[test]
	fn a_child_leads_to_the_target_when_it_is_the_target_or_a_folder_above_it() {

		let Phone = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_18d1&pid_4ee1#3a1#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";
		let Storage = format!(r"{Phone}\SID-{{10001,,118648832000}}");
		let Dcim = format!(r"{Storage}\{{0000000A-0004-0000-0000-000000000000}}");
		assert!(leads_to(&Storage, &Storage));
		assert!(leads_to(&Storage, &Dcim), "the storage lies above DCIM");
		assert!(leads_to(&Storage.to_uppercase(), &Dcim), "letters' case does not matter");
		assert!(!leads_to(&format!(r"{Phone}\SID-{{10001,,1}}"), &Dcim), "another storage, whose name starts the same, does not");
		assert!(!leads_to(&Dcim, &Storage), "below the target is not toward it");

	}

	#[test]
	fn the_walk_reaches_a_folder_from_the_one_above_it() {

		let Dir = std::env::temp_dir().join(format!("fw-walk-test-{}", std::process::id()));
		std::fs::create_dir_all(Dir.join("inner")).unwrap();
		let Long = std::fs::canonicalize(&Dir).unwrap();
		let Dir = std::path::PathBuf::from(Long.to_string_lossy().trim_start_matches(r"\\?\"));
		let Target = Dir.join("inner").to_string_lossy().into_owned();
		super::ensure_com();
		let Found = super::walk_to(&Target).and_then(|I| super::display(&I, super::SIGDN_DESKTOPABSOLUTEPARSING));
		let _ = std::fs::remove_dir_all(&Dir);
		assert_eq!(Found.map(|s| s.to_lowercase()), Some(Target.to_lowercase()));

	}

	#[test]
	fn a_devices_items_are_known_by_their_device() {

		let Phone = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04e8&pid_6860&ms_comp_mtp&samsung_android#8&35eb5018&0&0000#{6ac27878-a6fa-4155-ba85-f98f491d4f33}";
		let Photo = format!(r"{Phone}\SID-{{10001,,114154254336}}\{{EC5B07D7-FFFF-FFFF-0000-000000000000}}\{{88C035FA-0000-0000-0000-000000000000}}");
		assert_eq!(super::device_of(&Photo), Some(Phone));
		assert_eq!(super::device_of(Phone), Some(Phone), "the device itself");
		assert_eq!(super::device_of(&Photo.to_lowercase()), Some(Phone.to_lowercase().as_str()), "letters' case does not matter");
		let Net = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\uuid:7d5896dc-d2be-4a2a-919d-0355b639a99d";
		assert_eq!(super::device_of(&format!(r"{Net}\Music")), Some(Net));
		for Other in [super::THIS_PC, r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\", r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\", r"::{645FF040-5081-101B-9F08-00AA002F954E}", r"C:\DCIM\a.jpg", "shell:AppsFolder\\x", "::", ""] {
			assert_eq!(super::device_of(Other), None, "{Other}");
		}

	}

	#[test]
	fn an_id_list_is_found_by_its_parsing_name_in_any_case() {

		let mut Ids = super::IdLists::new(100);
		Ids.insert(r"::{20D04FE0}\\?\usb#vid_05ac\SID-{10001}\IMG_0007.JPG", vec![1, 2, 3]);
		assert_eq!(Ids.get(r"::{20d04fe0}\\?\USB#VID_05AC\sid-{10001}\img_0007.jpg"), Some(&[1u8, 2, 3][..]));
		assert_eq!(Ids.get(r"::{20D04FE0}\\?\usb#vid_05ac\SID-{10001}\IMG_0053.JPG"), None);

	}

	#[test]
	fn the_id_lists_keep_their_byte_count_and_stay_under_their_limit() {

		let mut Ids = super::IdLists::new(10);
		Ids.insert("a", vec![0; 4]);
		Ids.insert("a", vec![0; 2]);
		assert_eq!(Ids.bytes, 2, "an item listed again replaces its old ID list");
		Ids.insert("b", vec![0; 6]);
		assert_eq!(Ids.bytes, 8);
		Ids.insert("c", vec![0; 4]);
		assert_eq!((Ids.bytes, Ids.map.len()), (4, 1), "past the limit the lot is dropped, the new one kept");
		assert!(Ids.get("c").is_some() && Ids.get("a").is_none());
		Ids.insert("d", vec![0; 11]);
		assert!(Ids.get("d").is_none() && Ids.get("c").is_some(), "one bigger than the limit is not kept and drops nothing");

	}

	#[test]
	fn a_kept_id_list_gives_the_item_back() {

		let Dir = std::env::temp_dir().join(format!("fw-idlist-test-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		super::ensure_com();
		let Name = Dir.to_string_lossy().into_owned();
		let Item = super::by_name(&Name).unwrap();
		let Parsing = super::display(&Item, super::SIGDN_DESKTOPABSOLUTEPARSING).unwrap();
		super::remember(&Item, &Parsing);
		let Again = super::by_id_list(&Parsing).and_then(|I| super::display(&I, super::SIGDN_DESKTOPABSOLUTEPARSING));
		let _ = std::fs::remove_dir_all(&Dir);
		assert_eq!(Again, Some(Parsing));

	}
}

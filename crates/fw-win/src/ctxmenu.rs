use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_POINTER, HWND, LPARAM, LRESULT, POINT, PROPERTYKEY, ERROR_NOT_FOUND, WPARAM};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{IDataObject, CoTaskMemFree, IPersist, IPersist_Impl, IServiceProvider, IServiceProvider_Impl};
use windows::Win32::UI::Shell::{CM_COLUMNINFO, CM_ENUM_FLAGS, FVM_DETAILS, IColumnManager, IColumnManager_Impl, IPersistIDList, IPersistIDList_Impl, SHGetIDListFromObject};
use windows::Win32::System::Ole::IObjectWithSite;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
	CMF_ASYNCVERBSTATE, CMF_CANRENAME, CMF_EXPLORE, CMF_EXTENDEDVERBS, CMF_NORMAL, CMIC_MASK_PTINVOKE,
	CMINVOKECOMMANDINFO, CMINVOKECOMMANDINFOEX, FOLDERVIEWMODE, FVTEXTTYPE, GCS_VERBW, IContextMenu, IContextMenu2, IContextMenu3, IFolderView, IFolderView2,
	IFolderView2_Impl, IFolderView_Impl, ILFindLastID, IShellFolder, IShellItem, IShellItemArray, SHBindToObject, SHCreateItemFromIDList,
	SHCreateShellItemArrayFromShellItem, SHParseDisplayName, SORTCOLUMN, SORTDIRECTION, SORT_ASCENDING, SORT_DESCENDING, SVGIO_SELECTION, SVGIO_TYPE_MASK, _SVGIO,
};
use windows::Win32::UI::WindowsAndMessaging::{
	CreatePopupMenu, DestroyMenu, InsertMenuW, MF_BYPOSITION, MF_GRAYED, MF_SEPARATOR, MF_STRING, PostMessageW, SW_SHOWNORMAL, SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON,
	TrackPopupMenuEx, WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR, WM_NULL,
};
use windows::core::{BOOL, GUID, IUnknownImpl, Interface, PCSTR, PCWSTR, PSTR, implement};

use crate::sta::MENU_HOOK;

use crate::wide::wide;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuOutcome {
	Dismissed,
	Rename,
	Invoked(String),
	Custom(u32),
	OpenLocation(PathBuf),
	NewFolder,
	NewFile(PathBuf),
}

#[derive(Debug, Clone)]
pub struct ExtraItem {
	pub id: u32,
	pub label: String,
	pub enabled: bool,
}

struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
	fn drop(&mut self) {
		if !self.0.is_null() {
			unsafe { CoTaskMemFree(Some(self.0 as *const _)) }
		}
	}
}

fn parse(path: &Path) -> anyhow::Result<Pidl> {

	let w = crate::wide::shell_name(path);
	let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
	match unsafe { SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut pidl, 0, None) } {
		Ok(()) => Ok(Pidl(pidl)),
		Err(_) if crate::shellfolder::is_namespace_name(&path.to_string_lossy()) => Ok(Pidl(crate::shellfolder::id_list(&path.to_string_lossy())?)),
		Err(e) => Err(e.into()),
	}

}

fn folder(path: &Path) -> anyhow::Result<IShellFolder> {

	let pidl = parse(path)?;
	Ok(unsafe { SHBindToObject::<_, _, IShellFolder>(None, pidl.0, None)? })

}

fn menu_for_items(Owner: HWND, Items: &[PathBuf]) -> anyhow::Result<IContextMenu> {

	let Some(Parent) = Items.first().and_then(|P| P.parent()) else {
		return if Items.len() == 1 { menu_for_one(Owner, &Items[0]) } else { menu_across_folders(Owner, Items) };
	};
	if Items.iter().all(|P| P.parent() == Some(Parent)) {
		match ui_object_for_items(Owner, Items) {
			Ok(Cm) => return Ok(Cm),
			Err(e) if Items.len() == 1 => {
				log::debug!("context menu through the folder: {e}; through the item's own parent");
				return menu_for_one(Owner, &Items[0]);
			}
			Err(e) => log::debug!("context menu through the folder: {e}; through the desktop"),
		}
	}
	match menu_across_folders(Owner, Items) {
		Ok(Cm) => Ok(Cm),
		Err(e) => {
			log::debug!("context menu across folders with associations: {e}; the plain one");
			ui_object_for_items(Owner, Items)
		}
	}

}

fn menu_across_folders(Owner: HWND, Items: &[PathBuf]) -> anyhow::Result<IContextMenu> {

	use std::mem::ManuallyDrop;
	use windows::Win32::UI::Shell::{DEFCONTEXTMENU, IQueryAssociations, SHBindToParent, SHCreateDefaultContextMenu, SHGetDesktopFolder};
	let Abs: Vec<Pidl> = Items.iter().map(|P| parse(P)).collect::<anyhow::Result<_>>()?;
	let Assoc: IQueryAssociations = unsafe {
		let mut Last: *mut ITEMIDLIST = std::ptr::null_mut();
		let Sf: IShellFolder = SHBindToParent(Abs[0].0, Some(&mut Last))?;
		Sf.GetUIObjectOf(Owner, &[Last as *const ITEMIDLIST], None)?
	};
	let Desktop = unsafe { SHGetDesktopFolder()? };
	let mut Full: Vec<*mut ITEMIDLIST> = Abs.iter().map(|P| P.0).collect();
	let mut Dcm = DEFCONTEXTMENU {
		hwnd: Owner,
		pcmcb: ManuallyDrop::new(None),
		pidlFolder: std::ptr::null_mut(),
		psf: ManuallyDrop::new(Some(Desktop)),
		cidl: Full.len() as u32,
		apidl: Full.as_mut_ptr(),
		punkAssociationInfo: ManuallyDrop::new(Some(Assoc.cast()?)),
		cKeys: 0,
		aKeys: std::ptr::null(),
	};
	let Cm = unsafe { SHCreateDefaultContextMenu::<IContextMenu>(&Dcm) };
	unsafe {
		ManuallyDrop::drop(&mut Dcm.psf);
		ManuallyDrop::drop(&mut Dcm.punkAssociationInfo);
	}
	Ok(Cm?)

}

fn ui_object_for_items<T: Interface>(Owner: HWND, Items: &[PathBuf]) -> anyhow::Result<T> {

	anyhow::ensure!(!Items.is_empty(), "no items");
	let Parent = Items[0].parent().ok_or_else(|| anyhow::anyhow!("no parent"))?;
	let Abs: Vec<Pidl> = Items.iter().map(|P| parse(P)).collect::<anyhow::Result<_>>()?;
	if Items.iter().all(|P| P.parent() == Some(Parent)) {
		let Sf = folder(Parent)?;
		let Children: Vec<*const ITEMIDLIST> = Abs.iter().map(|P| unsafe { ILFindLastID(P.0) as *const _ }).collect();
		return Ok(unsafe { Sf.GetUIObjectOf(Owner, &Children, None)? });
	}
	let Desktop = unsafe { windows::Win32::UI::Shell::SHGetDesktopFolder()? };
	let Full: Vec<*const ITEMIDLIST> = Abs.iter().map(|P| P.0 as *const _).collect();
	Ok(unsafe { Desktop.GetUIObjectOf(Owner, &Full, None)? })

}

pub fn data_object_for(Items: &[PathBuf]) -> anyhow::Result<IDataObject> {
	ui_object_for_items(HWND::default(), Items)
}

fn menu_for_one(Owner: HWND, Item: &Path) -> anyhow::Result<IContextMenu> {

	let Abs = parse(Item)?;
	let mut Last: *mut ITEMIDLIST = std::ptr::null_mut();
	let Sf: IShellFolder = unsafe { windows::Win32::UI::Shell::SHBindToParent(Abs.0, Some(&mut Last))? };
	let Children = [Last as *const ITEMIDLIST];
	Ok(unsafe { Sf.GetUIObjectOf(Owner, &Children, None)? })

}

#[implement(IServiceProvider, IFolderView, IFolderView2, IPersistIDList, IColumnManager, Agile = false)]
struct BackgroundSite {
	folder: IShellFolder,
	folder_item: IShellItem,
	selection_item: IShellItem,
	sort: Option<(PROPERTYKEY, bool)>,
}

fn sort_direction(Ascending: bool) -> SORTDIRECTION {
	if Ascending { SORT_ASCENDING } else { SORT_DESCENDING }
}

impl IServiceProvider_Impl for BackgroundSite_Impl {
	fn QueryService(&self, Guidservice: *const GUID, Riid: *const GUID, Ppvobject: *mut *mut core::ffi::c_void) -> windows::core::Result<()> {

		if Guidservice.is_null() || Riid.is_null() || Ppvobject.is_null() {
			return Err(E_POINTER.into());
		}
		unsafe {
			*Ppvobject = std::ptr::null_mut();
			if *Guidservice == IFolderView::IID || *Guidservice == IFolderView2::IID {
				let Fv: IFolderView2 = self.to_interface();
				return Fv.query(Riid, Ppvobject).ok();
			}
		}
		Err(E_NOINTERFACE.into())

	}
}

impl IFolderView_Impl for BackgroundSite_Impl {
	fn GetCurrentViewMode(&self) -> windows::core::Result<u32> { Ok(FVM_DETAILS.0 as u32) }
	fn SetCurrentViewMode(&self, _: u32) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetFolder(&self, Riid: *const GUID, Ppv: *mut *mut core::ffi::c_void) -> windows::core::Result<()> {

		if Riid.is_null() || Ppv.is_null() {
			return Err(E_POINTER.into());
		}
		unsafe {
			*Ppv = std::ptr::null_mut();
			if *Riid == IShellItem::IID {
				return self.folder_item.query(Riid, Ppv).ok();
			}
			self.folder.query(Riid, Ppv).ok()
		}

	}
	fn Item(&self, _: i32) -> windows::core::Result<*mut ITEMIDLIST> { Err(E_NOTIMPL.into()) }
	fn ItemCount(&self, _: &_SVGIO) -> windows::core::Result<i32> { Err(E_NOTIMPL.into()) }
	fn Items(&self, Uflags: &_SVGIO, Riid: *const GUID, Ppv: *mut *mut core::ffi::c_void) -> windows::core::Result<()> {

		if Riid.is_null() || Ppv.is_null() {
			return Err(E_POINTER.into());
		}
		unsafe {
			*Ppv = std::ptr::null_mut();
			if (Uflags.0 & SVGIO_TYPE_MASK.0) == SVGIO_SELECTION.0 && *Riid == IShellItemArray::IID {
				let Arr: IShellItemArray = SHCreateShellItemArrayFromShellItem(&self.selection_item)?;
				return Arr.query(Riid, Ppv).ok();
			}
		}
		Err(E_NOTIMPL.into())

	}
	fn GetSelectionMarkedItem(&self) -> windows::core::Result<i32> { Err(E_NOTIMPL.into()) }
	fn GetFocusedItem(&self) -> windows::core::Result<i32> { Err(E_NOTIMPL.into()) }
	fn GetItemPosition(&self, _: *const ITEMIDLIST) -> windows::core::Result<POINT> { Err(E_NOTIMPL.into()) }
	fn GetSpacing(&self, _: *mut POINT) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetDefaultSpacing(&self) -> windows::core::Result<POINT> { Err(E_NOTIMPL.into()) }
	fn GetAutoArrange(&self) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn SelectItem(&self, _: i32, _: u32) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn SelectAndPositionItems(&self, _: u32, _: *const *const ITEMIDLIST, _: *const POINT, _: u32) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
}

impl IFolderView2_Impl for BackgroundSite_Impl {
	fn SetGroupBy(&self, _: *const PROPERTYKEY, _: BOOL) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetGroupBy(&self, Pkey: *mut PROPERTYKEY, Pfascending: *mut BOOL) -> windows::core::Result<()> {

		if Pkey.is_null() {
			return Err(E_POINTER.into());
		}
		unsafe {
			*Pkey = PROPERTYKEY::default();
			if !Pfascending.is_null() {
				*Pfascending = BOOL(1);
			}
		}
		Ok(())

	}
	fn SetViewProperty(&self, _: *const ITEMIDLIST, _: *const PROPERTYKEY, _: *const PROPVARIANT) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetViewProperty(&self, _: *const ITEMIDLIST, _: *const PROPERTYKEY) -> windows::core::Result<PROPVARIANT> { Err(E_NOTIMPL.into()) }
	fn SetTileViewProperties(&self, _: *const ITEMIDLIST, _: &PCWSTR) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn SetExtendedTileViewProperties(&self, _: *const ITEMIDLIST, _: &PCWSTR) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn SetText(&self, _: FVTEXTTYPE, _: &PCWSTR) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn SetCurrentFolderFlags(&self, _: u32, _: u32) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetCurrentFolderFlags(&self) -> windows::core::Result<u32> { Ok(0) }
	fn GetSortColumnCount(&self) -> windows::core::Result<i32> { Ok(i32::from(self.sort.is_some())) }
	fn SetSortColumns(&self, _: *const SORTCOLUMN, _: i32) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetSortColumns(&self, Rgsortcolumns: *mut SORTCOLUMN, Ccolumns: i32) -> windows::core::Result<()> {

		let Some((Propkey, Ascending)) = self.sort else { return Err(E_NOTIMPL.into()) };
		if Rgsortcolumns.is_null() {
			return Err(E_POINTER.into());
		}
		if Ccolumns < 1 {
			return Err(E_INVALIDARG.into());
		}
		unsafe {
			*Rgsortcolumns = SORTCOLUMN { propkey: Propkey, direction: sort_direction(Ascending) };
		}
		Ok(())

	}
	fn GetItem(&self, _: i32, _: *const GUID, _: *mut *mut core::ffi::c_void) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetVisibleItem(&self, _: i32, _: BOOL) -> windows::core::Result<i32> { Err(E_NOTIMPL.into()) }
	fn GetSelectedItem(&self, Istart: i32) -> windows::core::Result<i32> {
		selected_from(Istart).map_err(windows::core::Error::from)
	}
	fn GetSelection(&self, _: BOOL) -> windows::core::Result<IShellItemArray> {
		unsafe { SHCreateShellItemArrayFromShellItem(&self.selection_item) }
	}
	fn GetSelectionState(&self, _: *const ITEMIDLIST) -> windows::core::Result<u32> { Err(E_NOTIMPL.into()) }
	fn InvokeVerbOnSelection(&self, _: &PCSTR) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn SetViewModeAndIconSize(&self, _: FOLDERVIEWMODE, _: i32) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetViewModeAndIconSize(&self, Pviewmode: *mut FOLDERVIEWMODE, Piimagesize: *mut i32) -> windows::core::Result<()> {

		if Pviewmode.is_null() || Piimagesize.is_null() {
			return Err(E_POINTER.into());
		}
		unsafe {
			*Pviewmode = FVM_DETAILS;
			*Piimagesize = 16;
		}
		Ok(())

	}
	fn SetGroupSubsetCount(&self, _: u32) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetGroupSubsetCount(&self) -> windows::core::Result<u32> { Ok(0) }
	fn SetRedraw(&self, _: BOOL) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn IsMoveInSameFolder(&self) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn DoRename(&self) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
}

impl IPersist_Impl for BackgroundSite_Impl {
	fn GetClassID(&self) -> windows::core::Result<GUID> {
		unsafe { self.folder.cast::<IPersist>()?.GetClassID() }
	}
}

impl IPersistIDList_Impl for BackgroundSite_Impl {
	fn SetIDList(&self, _: *const ITEMIDLIST) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetIDList(&self) -> windows::core::Result<*mut ITEMIDLIST> {
		unsafe { SHGetIDListFromObject(&self.folder_item) }
	}
}

fn selected_from(Istart: i32) -> Result<i32, windows::core::HRESULT> {
	match Istart {
		0 => Ok(0),
		I if I < 0 => Err(E_INVALIDARG),
		_ => Err(ERROR_NOT_FOUND.to_hresult()),
	}
}

const NAME_COLUMN: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac), pid: 10 };

fn site_columns(Sort: Option<(PROPERTYKEY, bool)>) -> Vec<PROPERTYKEY> {

	let mut Columns = Vec::new();
	if let Some((Key, _)) = Sort {
		Columns.push(Key);
	}
	if !Columns.contains(&NAME_COLUMN) {
		Columns.push(NAME_COLUMN);
	}
	Columns

}

impl IColumnManager_Impl for BackgroundSite_Impl {
	fn SetColumnInfo(&self, _: *const PROPERTYKEY, _: *const CM_COLUMNINFO) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetColumnInfo(&self, _: *const PROPERTYKEY, _: *mut CM_COLUMNINFO) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
	fn GetColumnCount(&self, _: CM_ENUM_FLAGS) -> windows::core::Result<u32> { Ok(site_columns(self.sort).len() as u32) }
	fn GetColumns(&self, _: CM_ENUM_FLAGS, Rgkeyorder: *mut PROPERTYKEY, Ccolumns: u32) -> windows::core::Result<()> {

		if Rgkeyorder.is_null() {
			return Err(E_POINTER.into());
		}
		for (I, Key) in site_columns(self.sort).into_iter().take(Ccolumns as usize).enumerate() {
			unsafe { *Rgkeyorder.add(I) = Key };
		}
		Ok(())

	}
	fn SetColumns(&self, _: *const PROPERTYKEY, _: u32) -> windows::core::Result<()> { Err(E_NOTIMPL.into()) }
}

struct AttachedSite(IObjectWithSite);
impl Drop for AttachedSite {
	fn drop(&mut self) {
		let _ = unsafe { self.0.SetSite(None) };
	}
}

fn menu_for_background(Owner: HWND, Dir: &Path) -> anyhow::Result<(IContextMenu, Option<AttachedSite>)> {

	let pidl = parse(Dir)?;
	let Sf: IShellFolder = unsafe { SHBindToObject(None, pidl.0, None)? };
	let Cm: IContextMenu = unsafe { Sf.CreateViewObject(Owner)? };
	let mut Attached = None;
	if let Ok(Item) = unsafe { SHCreateItemFromIDList::<IShellItem>(pidl.0) }
		&& let Ok(Ows) = Cm.cast::<IObjectWithSite>()
	{
		let Site: IServiceProvider = BackgroundSite { folder: Sf, folder_item: Item.clone(), selection_item: Item, sort: None }.into();
		if unsafe { Ows.SetSite(&Site) }.is_ok() {
			Attached = Some(AttachedSite(Ows));
		}
	}
	Ok((Cm, Attached))

}

pub fn show_for_items(
	Owner: HWND,
	Items: &[PathBuf],
	Screen: (i32, i32),
	Extended: bool,
	Extra: &[ExtraItem],
) -> anyhow::Result<MenuOutcome> {

	let Cm = menu_for_items(Owner, Items)?;
	run_menu(Owner, &Cm, working_dir(&ShellTarget::Items(Items.to_vec())).as_deref(), Items, Screen, Extended, true, Extra)

}

pub fn show_for_one(
	Owner: HWND,
	Item: &Path,
	Screen: (i32, i32),
	Extended: bool,
	Extra: &[ExtraItem],
) -> anyhow::Result<MenuOutcome> {

	let Cm = menu_for_one(Owner, Item)?;
	run_menu(Owner, &Cm, working_dir(&ShellTarget::One(Item.to_path_buf())).as_deref(), &[Item.to_path_buf()], Screen, Extended, false, Extra)

}

pub fn show_for_background(
	Owner: HWND,
	Dir: &Path,
	Screen: (i32, i32),
	Extended: bool,
	Extra: &[ExtraItem],
) -> anyhow::Result<MenuOutcome> {

	let (Cm, _site) = menu_for_background(Owner, Dir)?;
	run_menu(Owner, &Cm, Some(Dir), &[], Screen, Extended, false, Extra)

}

#[derive(Debug, Clone)]
pub enum ShellTarget {
	Items(Vec<PathBuf>),
	One(PathBuf),
	Background(PathBuf),
}

#[derive(Debug, Clone)]
pub struct ShellIcon {
	pub width: u32,
	pub height: u32,
	pub bgra: Vec<u8>,
	pub monochrome: bool,
}

#[derive(Debug, Clone)]
pub struct ShellItem {
	pub id: u32,
	pub label: String,
	pub hint: Option<String>,
	pub mnemonic: Option<char>,
	pub verb: String,
	pub icon: Option<ShellIcon>,
	pub enabled: bool,
	pub checked: bool,
	pub separator: bool,
	pub children: Vec<ShellItem>,
	pub deferred: Option<u8>,
}

pub const MAX_DEFERRED: usize = 4;

struct Session {
	id: u64,
	cm: IContextMenu,
	site: Option<AttachedSite>,
	dir: Option<PathBuf>,
	hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU,
	deferred: Vec<(u32, windows::Win32::UI::WindowsAndMessaging::HMENU)>,
	ext: Option<String>,
	items: Vec<PathBuf>,
}

impl Drop for Session {
	fn drop(&mut self) {

		self.site = None;
		unsafe {
			let _ = DestroyMenu(self.hmenu);
		}

	}
}

thread_local! {
	static SESSIONS: std::cell::RefCell<Vec<Session>> = const { std::cell::RefCell::new(Vec::new()) };
}
const MAX_SESSIONS: usize = 4;

fn keep_session(s: Session) {

	let mut Evicted = Vec::new();
	SESSIONS.with(|v| {
		let mut v = v.borrow_mut();
		v.push(s);
		while v.len() > MAX_SESSIONS {
			Evicted.push(v.remove(0));
		}
	});
	drop(Evicted);

}

fn take_session(Id: u64) -> Option<Session> {
	SESSIONS.with(|v| {
		let mut v = v.borrow_mut();
		let I = v.iter().position(|s| s.id == Id)?;
		Some(v.remove(I))
	})
}
static NEXT_SESSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn working_dir(Target: &ShellTarget) -> Option<PathBuf> {

	let One = |P: &Path| match std::fs::metadata(P) {
		Ok(Meta) if Meta.is_dir() => Some(P.to_path_buf()),
		Ok(_) => P.parent().map(Path::to_path_buf),
		Err(e) => {
			log::debug!("working_dir: {P:?}: {e}; no directory");
			None
		}
	};
	match Target {
		ShellTarget::Items(Items) => match Items.as_slice() {
			[Item] => One(Item),
			_ => Items.first().and_then(|P| P.parent()).map(Path::to_path_buf),
		},
		ShellTarget::One(Item) => One(Item),
		ShellTarget::Background(Dir) => Some(Dir.clone()),
	}

}

fn open_with_ext(Target: &ShellTarget) -> Option<String> {

	let Ext = |P: &Path| P.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase()));
	match Target {
		ShellTarget::Items(Items) => {
			let First = Ext(Items.first()?)?;
			Items.iter().all(|P| Ext(P).as_ref() == Some(&First)).then_some(First)
		}
		ShellTarget::One(Item) => Ext(Item),
		ShellTarget::Background(_) => None,
	}

}

fn is_opaque(Icon: &ShellIcon) -> bool {
	!Icon.monochrome && Icon.bgra.chunks_exact(4).all(|P| P[3] == 255)
}

fn package_icon_file(Location: &str) -> Option<(String, String)> {

	let Inner = Location.strip_prefix("@{")?.strip_suffix('}')?;
	let (FullName, Resource) = Inner.split_once('?')?;
	let Parts: Vec<&str> = FullName.split('_').collect();
	let [Name, _, _, _, Publisher] = Parts[..] else { return None };
	let path = Resource.strip_prefix("ms-resource://")?;
	let At = path.to_ascii_lowercase().find("/files/")?;
	let File = &path[At + "/files/".len()..];
	(!Name.is_empty() && !Publisher.is_empty() && !File.is_empty()).then(|| (format!("{Name}_{Publisher}"), File.to_string()))

}

fn open_with_icon_locations(Ext: &str) -> std::collections::HashMap<String, String> {

	use windows::Win32::UI::Shell::{ASSOC_FILTER_NONE, IAssocHandler, SHAssocEnumHandlers};
	let Take = |P: windows::core::PWSTR| -> String {
		if P.is_null() {
			return String::new();
		}
		let s = unsafe { P.to_string() }.unwrap_or_default();
		unsafe { CoTaskMemFree(Some(P.0 as _)) };
		s
	};
	let mut Out = std::collections::HashMap::new();
	let Ok(En) = (unsafe { SHAssocEnumHandlers(&windows::core::HSTRING::from(Ext), ASSOC_FILTER_NONE) }) else {
		return Out;
	};
	loop {
		let mut H: [Option<IAssocHandler>; 1] = [None];
		let mut N = 0u32;
		if unsafe { En.Next(&mut H, Some(&mut N)) }.is_err() || N == 0 {
			break;
		}
		let Some(H) = H[0].take() else { break };
		let Name = unsafe { H.GetUIName() }.map(Take).unwrap_or_default();
		let mut Location = windows::core::PWSTR::null();
		let mut Index = 0i32;
		if !Name.is_empty() && unsafe { H.GetIconLocation(&mut Location, &mut Index) }.is_ok() {
			Out.insert(readable_label(&Name).to_string(), Take(Location));
		}
	}
	Out

}

fn unplate_app_icons(Items: &mut [ShellItem], Ext: &str) {

	if Items.iter().any(|It| It.verb.eq_ignore_ascii_case("openas")) && Items.iter().any(|It| It.icon.as_ref().is_some_and(is_opaque)) {
		let Locations = open_with_icon_locations(Ext);
		let Px = (16 * unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() }.max(96)).div_ceil(96);
		for It in Items.iter_mut().filter(|It| It.icon.as_ref().is_some_and(is_opaque)) {
			let Some((Family, File)) = Locations.get(&It.label).and_then(|L| package_icon_file(L)) else { continue };
			if let Some(B) = crate::dock::iconload::package_unplated_file(&Family, &File, Px) {
				It.icon = Some(ShellIcon { width: B.width, height: B.height, bgra: B.data, monochrome: false });
			}
		}
	}
	for It in Items.iter_mut() {
		unplate_app_icons(&mut It.children, Ext);
	}

}

fn context_menu_for(Owner: HWND, Target: &ShellTarget) -> anyhow::Result<(IContextMenu, bool, Option<AttachedSite>)> {
	Ok(match Target {
		ShellTarget::Items(Items) => (menu_for_items(Owner, Items)?, true, None),
		ShellTarget::One(Item) => (menu_for_one(Owner, Item)?, false, None),
		ShellTarget::Background(Dir) => {
			let (Cm, Site) = menu_for_background(Owner, Dir)?;
			(Cm, false, Site)
		}
	})
}

pub fn build(Owner: HWND, Target: &ShellTarget, Extended: bool) -> anyhow::Result<(u64, Vec<ShellItem>)> {
	build_ex(Owner, Target, Extended, false)
}

pub fn build_deferring(Owner: HWND, Target: &ShellTarget) -> anyhow::Result<(u64, Vec<ShellItem>)> {
	build_ex(Owner, Target, false, true)
}

pub fn fill_deferred(Session: u64) -> anyhow::Result<Vec<(u8, Vec<ShellItem>)>> {

	let (Cm, Deferred, Ext) = SESSIONS.with(|v| {
		let v = v.borrow();
		let s = v.iter().find(|s| s.id == Session).ok_or_else(|| anyhow::anyhow!("menu session expired"))?;
		Ok::<_, anyhow::Error>((s.cm.clone(), s.deferred.clone(), s.ext.clone()))
	})?;
	let Cm3: Option<IContextMenu3> = Cm.cast().ok();
	let Cm2: Option<IContextMenu2> = Cm.cast().ok();
	let mut Out = Vec::new();
	for (K, &(Pos, Sub)) in Deferred.iter().enumerate() {
		unsafe {
			init_submenu(Cm3.as_ref(), Cm2.as_ref(), Sub, Pos);
			let mut Children = read_menu(&Cm, Cm3.as_ref(), Cm2.as_ref(), Sub, 1, None);
			trim_separators(&mut Children);
			if let Some(Ext) = &Ext {
				unplate_app_icons(&mut Children, Ext);
			}
			Out.push((K as u8, Children));
		}
	}
	crate::extpin::pin_loaded();
	Ok(Out)

}

unsafe fn init_submenu(
	Cm3: Option<&IContextMenu3>,
	Cm2: Option<&IContextMenu2>,
	Sub: windows::Win32::UI::WindowsAndMessaging::HMENU,
	Pos: u32,
) {

	let (Wp, Lp) = (WPARAM(Sub.0 as usize), LPARAM(Pos as isize));
	unsafe {
		if let Some(C3) = Cm3 {
			let mut Res = LRESULT(0);
			let _ = C3.HandleMenuMsg2(WM_INITMENUPOPUP, Wp, Lp, Some(&mut Res));
		} else if let Some(C2) = Cm2 {
			let _ = C2.HandleMenuMsg(WM_INITMENUPOPUP, Wp, Lp);
		}
	}

}

const PLAIN_GREY_VERBS: &[&str] = &["cut", "copy", "paste", "pastelink", "delete", "rename", "undelete", "link"];

fn needs_state_wait(Items: &[ShellItem]) -> bool {
	Items.iter().any(|I| {
		if I.separator {
			return false;
		}
		if I.children.is_empty() && I.deferred.is_none() {
			I.id != 0 && !I.enabled && !PLAIN_GREY_VERBS.contains(&I.verb.to_ascii_lowercase().as_str())
		} else {
			needs_state_wait(&I.children)
		}
	})
}

fn apply_states(Items: &mut [ShellItem], Fresh: &[ShellItem]) {
	for I in Items.iter_mut() {
		if I.id != 0 {
			if let Some(F) = Fresh.iter().find(|F| F.id == I.id) {
				I.enabled = F.enabled;
				I.checked = F.checked;
			}
		}
		if !I.children.is_empty() {
			let Kids: Vec<&ShellItem> = Fresh.iter().filter(|F| F.label == I.label).flat_map(|F| F.children.iter()).collect();
			let Kids: Vec<ShellItem> = Kids.into_iter().cloned().collect();
			apply_states(&mut I.children, &Kids);
		}
	}
}

fn pump_messages_for(Ms: u64) {

	use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage};
	let End = std::time::Instant::now() + std::time::Duration::from_millis(Ms);
	while std::time::Instant::now() < End {
		unsafe {
			let mut Msg = MSG::default();
			while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
				let _ = TranslateMessage(&Msg);
				DispatchMessageW(&Msg);
			}
		}
		std::thread::sleep(std::time::Duration::from_millis(10));
	}

}

fn trim_separators(Items: &mut Vec<ShellItem>) {

	while Items.first().is_some_and(|c| c.separator) {
		Items.remove(0);
	}
	while Items.last().is_some_and(|c| c.separator) {
		Items.pop();
	}

}

fn query_flags(CanRename: bool, Extended: bool, IsWin11: bool) -> u32 {

	let mut Flags = CMF_NORMAL | CMF_EXPLORE;
	if IsWin11 {
		Flags |= CMF_ASYNCVERBSTATE;
	}
	if CanRename {
		Flags |= CMF_CANRENAME;
	}
	if Extended {
		Flags |= CMF_EXTENDEDVERBS;
	}
	Flags

}

fn build_ex(Owner: HWND, Target: &ShellTarget, Extended: bool, Defer: bool) -> anyhow::Result<(u64, Vec<ShellItem>)> {

	let (Cm, CanRename, Site) = context_menu_for(Owner, Target)?;
	unsafe {
		let Hmenu = CreatePopupMenu()?;
		let IsWin11 = crate::osver::is_win11();
		let Flags = query_flags(CanRename, Extended, IsWin11);
		if let Err(e) = Cm.QueryContextMenu(Hmenu, 0, 1, 0x7FFF, Flags).ok() {
			let _ = DestroyMenu(Hmenu);
			return Err(e.into());
		}
		let Cm3: Option<IContextMenu3> = Cm.cast().ok();
		let Cm2: Option<IContextMenu2> = Cm.cast().ok();
		init_submenu(Cm3.as_ref(), Cm2.as_ref(), Hmenu, 0);
		let mut Deferred = Vec::new();
		let mut Items = read_menu(&Cm, Cm3.as_ref(), Cm2.as_ref(), Hmenu, 0, Defer.then_some(&mut Deferred));
		if IsWin11 && !Items.is_empty() && needs_state_wait(&Items) {

			let mut Waited = 0;
			while Waited < 300u64 && needs_state_wait(&Items) {
				pump_messages_for(25u64);
				Waited += 25u64;
				let Fresh = read_menu(&Cm, Cm3.as_ref(), Cm2.as_ref(), Hmenu, 0, None);
				apply_states(&mut Items, &Fresh);
			}
		}
		let Ext = open_with_ext(Target);
		if let Some(Ext) = &Ext {
			unplate_app_icons(&mut Items, Ext);
		}
		crate::extpin::pin_loaded();
		let Id = NEXT_SESSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
		keep_session(Session { id: Id, cm: Cm, site: Site, dir: working_dir(Target), hmenu: Hmenu, deferred: Deferred, ext: Ext, items: target_items(Target) });
		Ok((Id, Items))
	}

}

pub fn invoke(Owner: HWND, Session: u64, Id: u32, Screen: (i32, i32)) -> anyhow::Result<MenuOutcome> {

	let Some(s) = take_session(Session) else {
		anyhow::bail!("menu session expired");
	};
	let R = invoke_offset(Owner, &s.cm, s.dir.as_deref(), &s.items, Id - 1, Screen, false);
	drop(s);
	crate::extpin::pin_loaded();
	R

}

pub fn release(Session: u64) {
	drop(take_session(Session));
}

pub fn invoke_verb(Owner: HWND, Target: &ShellTarget, Verb: &str, Screen: (i32, i32)) -> anyhow::Result<()> {

	let (Cm, _, _site) = context_menu_for(Owner, Target)?;
	unsafe {
		let Hmenu = CreatePopupMenu()?;
		let _ = Cm.QueryContextMenu(Hmenu, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXPLORE);
		let VerbA = std::ffi::CString::new(Verb).unwrap_or_default();
		let VerbW = wide(Verb);
		let Dir = working_dir(Target);
		let DirA = Dir.as_ref().filter(|D| D.to_string_lossy().is_ascii()).and_then(|D| std::ffi::CString::new(D.to_string_lossy().as_bytes()).ok());
		let DirW = Dir.as_ref().map(|D| wide(D));
		let Info = CMINVOKECOMMANDINFOEX {
			cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
			fMask: 0x4000u32 | CMIC_MASK_PTINVOKE,
			hwnd: Owner,
			lpDirectory: DirA.as_ref().map_or(PCSTR::null(), |D| PCSTR(D.as_ptr() as *const u8)),
			lpDirectoryW: DirW.as_ref().map_or(PCWSTR::null(), |D| PCWSTR(D.as_ptr())),
			lpVerb: PCSTR(VerbA.as_ptr() as *const u8),
			lpVerbW: PCWSTR(VerbW.as_ptr()),
			nShow: SW_SHOWNORMAL.0,
			ptInvoke: POINT { x: Screen.0, y: Screen.1 },
			..Default::default()
		};
		let R = Cm.InvokeCommand(&Info as *const _ as *const CMINVOKECOMMANDINFO);
		let _ = DestroyMenu(Hmenu);
		crate::extpin::pin_loaded();
		R.map_err(Into::into)
	}

}

pub fn invoke_default(Owner: HWND, Target: &ShellTarget) -> anyhow::Result<()> {

	let (Cm, _, _site) = context_menu_for(Owner, Target)?;
	let Dir = working_dir(Target);
	invoke_default_on(Owner, &Cm, Dir.as_deref())

}

pub fn invoke_default_sorted(Owner: HWND, Item: &Path, Property: &str, Ascending: bool) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
	let Parent = Item.parent().ok_or_else(|| anyhow::anyhow!("the file has no folder"))?;
	let FolderPidl = parse(Parent)?;
	let FolderItem: IShellItem = unsafe { SHCreateItemFromIDList(FolderPidl.0)? };
	let ItemPidl = parse(Item)?;
	let SelectionItem: IShellItem = unsafe { SHCreateItemFromIDList(ItemPidl.0)? };
	let Name = wide(Property);
	let mut Propkey = PROPERTYKEY::default();
	unsafe { PSGetPropertyKeyFromName(PCWSTR(Name.as_ptr()), &mut Propkey)? };
	let Cm = menu_for_one(Owner, Item)?;
	let Ows: IObjectWithSite = Cm.cast()?;
	let Site: IServiceProvider = BackgroundSite { folder: folder(Parent)?, folder_item: FolderItem, selection_item: SelectionItem, sort: Some((Propkey, Ascending)) }.into();
	unsafe { Ows.SetSite(&Site)? };
	let _attached = AttachedSite(Ows);
	invoke_default_on(Owner, &Cm, Some(Parent))

}

fn invoke_default_on(Owner: HWND, Cm: &IContextMenu, Dir: Option<&Path>) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::CMF_DEFAULTONLY;
	use windows::Win32::UI::WindowsAndMessaging::{GMDI_GOINTOPOPUPS, GetMenuDefaultItem};
	unsafe {
		let Hmenu = CreatePopupMenu()?;
		let _ = Cm.QueryContextMenu(Hmenu, 0, 1, 0x7FFF, CMF_DEFAULTONLY);
		let Id = GetMenuDefaultItem(Hmenu, 0, GMDI_GOINTOPOPUPS);
		let R = if Id == u32::MAX || Id == 0 {
			Err(anyhow::anyhow!("the shell menu has no default command"))
		} else {
			invoke_offset(Owner, Cm, Dir, &[], Id - 1, (0, 0), false).map(|_| ())
		};
		let _ = DestroyMenu(Hmenu);
		crate::extpin::pin_loaded();
		R
	}

}

pub fn is_windows_terminal_verb(Verb: &str) -> bool {

	const WT: [&str; 2] = ["{9f156763-7844-4dc4-b2b1-901f640f5155}", "{02db545a-3e20-46de-83a5-1329b1e88b6b}"];
	WT.iter().any(|v| v.eq_ignore_ascii_case(Verb.trim()))

}

fn remove_verbs(Hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU, Cm: &IContextMenu, Hide: fn(&str) -> bool) {

	use windows::Win32::UI::WindowsAndMessaging::{DeleteMenu, GetMenuItemCount, GetMenuItemID, MF_BYPOSITION};
	unsafe {
		let N = GetMenuItemCount(Some(Hmenu));
		for Pos in (0..N.max(0)).rev() {
			let Id = GetMenuItemID(Hmenu, Pos);
			if (1..=0x7FFF).contains(&Id) && Hide(&verb_of(Cm, (Id - 1) as usize)) {
				let _ = DeleteMenu(Hmenu, Pos as u32, MF_BYPOSITION);
			}
		}
	}

}

fn verb_of(Cm: &IContextMenu, Offset: usize) -> String {

	let mut Buf = [0u16; 256];
	unsafe {
		Cm.GetCommandString(Offset, GCS_VERBW, None, PSTR(Buf.as_mut_ptr() as *mut u8), Buf.len() as u32)
			.ok()
			.map(|_| crate::wide::from_wide(&Buf))
			.unwrap_or_default()
	}

}

fn target_items(Target: &ShellTarget) -> Vec<PathBuf> {
	match Target {
		ShellTarget::Items(v) => v.clone(),
		ShellTarget::One(P) => vec![P.clone()],
		ShellTarget::Background(_) => Vec::new(),
	}
}

pub fn open_location(path: &Path) -> PathBuf {

	if !is_shortcut(path) {
		return path.to_path_buf();
	}
	match crate::shortcut::resolve(path) {
		Ok(Info) if !Info.target.as_os_str().is_empty() && Info.target.exists() => Info.target,
		_ => path.to_path_buf(),
	}

}

fn shortcut_location(Items: &[PathBuf]) -> Option<PathBuf> {

	let [One] = Items else { return None };
	let Target = open_location(One);
	(Target != *One).then_some(Target)

}

fn is_shortcut(path: &Path) -> bool {
	path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
}

fn new_folder_is_ours(Verb: &str, Items: &[PathBuf], OwnRows: bool) -> bool {
	OwnRows && Items.is_empty() && Verb.eq_ignore_ascii_case("NewFolder")
}

fn new_file_ext<'a>(Verb: &'a str, Items: &[PathBuf], OwnRows: bool) -> Option<&'a str> {

	let Ext = Verb.strip_prefix('.')?;
	(OwnRows && Items.is_empty() && !Ext.is_empty() && !Ext.contains(['.', '/', '\\'])).then_some(Ext)

}

fn names_with_ext(Dir: &Path, Ext: &str) -> std::collections::HashSet<std::ffi::OsString> {

	let Ok(Rd) = std::fs::read_dir(Dir) else { return Default::default() };
	Rd.flatten()
		.map(|e| e.file_name())
		.filter(|N| Path::new(N).extension().is_some_and(|e| e.eq_ignore_ascii_case(Ext)))
		.collect()

}

fn made_file(Before: &std::collections::HashSet<std::ffi::OsString>, After: std::collections::HashSet<std::ffi::OsString>) -> Option<std::ffi::OsString> {

	let mut New = After.into_iter().filter(|N| !Before.contains(N));
	let One = New.next()?;
	New.next().is_none().then_some(One)

}

fn invoke_offset(Owner: HWND, Cm: &IContextMenu, Dir: Option<&Path>, Items: &[PathBuf], Offset: u32, (X, Y): (i32, i32), OwnRows: bool) -> anyhow::Result<MenuOutcome> {

	let Verb = verb_of(Cm, Offset as usize);
	if Verb.eq_ignore_ascii_case("rename") {
		return Ok(MenuOutcome::Rename);
	}
	if Dir.is_some() && new_folder_is_ours(&Verb, Items, OwnRows) {
		return Ok(MenuOutcome::NewFolder);
	}
	if Verb.eq_ignore_ascii_case("opencontaining")
		&& let Some(Target) = shortcut_location(Items)
	{
		return Ok(MenuOutcome::OpenLocation(Target));
	}
	let DirA = Dir.filter(|D| D.to_string_lossy().is_ascii()).and_then(|D| std::ffi::CString::new(D.to_string_lossy().as_bytes()).ok());
	let DirW = Dir.map(|D| wide(D));
	let Info = CMINVOKECOMMANDINFOEX {
		lpDirectory: DirA.as_ref().map_or(PCSTR::null(), |D| PCSTR(D.as_ptr() as *const u8)),
		lpDirectoryW: DirW.as_ref().map_or(PCWSTR::null(), |D| PCWSTR(D.as_ptr())),
		cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
		fMask: 0x4000u32 | CMIC_MASK_PTINVOKE,
		hwnd: Owner,
		lpVerb: PCSTR(Offset as usize as *const u8),
		lpVerbW: PCWSTR(Offset as usize as *const u16),
		nShow: SW_SHOWNORMAL.0,
		ptInvoke: POINT { x: X, y: Y },
		..Default::default()
	};
	let NewFile = Dir.zip(new_file_ext(&Verb, Items, OwnRows)).map(|(D, Ext)| (D, Ext.to_owned(), names_with_ext(D, Ext)));
	unsafe { Cm.InvokeCommand(&Info as *const _ as *const CMINVOKECOMMANDINFO) }?;
	if let Some((D, Ext, Before)) = NewFile
		&& let Some(Name) = made_file(&Before, names_with_ext(D, &Ext))
	{
		return Ok(MenuOutcome::NewFile(D.join(Name)));
	}
	Ok(MenuOutcome::Invoked(Verb))

}

pub fn parse_label(Raw: &str) -> (String, Option<String>, Option<char>) {

	let (Text, Hint) = match Raw.split_once('\t') {
		Some((t, H)) => (t, Some(H.trim().to_string()).filter(|H| !H.is_empty())),
		None => (Raw, None),
	};
	let mut Out = String::with_capacity(Text.len());
	let mut Mnemonic = None;
	let mut Chars = Text.chars().peekable();
	while let Some(c) = Chars.next() {
		if c == '&' {
			if Chars.peek() == Some(&'&') {
				Chars.next();
				Out.push('&');
			} else if Mnemonic.is_none()
				&& let Some(&Next) = Chars.peek()
				&& Next.is_alphanumeric()
			{
				Mnemonic = Next.to_lowercase().next();
			}
			continue;
		}
		Out.push(c);
	}
	(readable_label(Out.trim()).to_string(), Hint, Mnemonic)

}

pub fn readable_label(Label: &str) -> &str {

	let Around = |c: char| c == '\u{FFFD}' || c.is_whitespace();
	let Inner = Label.trim_matches(Around);
	let DamagedEnd = Label.contains('\u{FFFD}') && !Inner.contains('\u{FFFD}');
	if DamagedEnd && Inner.chars().any(char::is_alphanumeric) { Inner } else { Label }

}

pub fn clean_label(Raw: &str) -> (String, Option<String>) {

	let (Label, Hint, _) = parse_label(Raw);
	(Label, Hint)

}

unsafe fn read_menu(
	Cm: &IContextMenu,
	Cm3: Option<&IContextMenu3>,
	Cm2: Option<&IContextMenu2>,
	Hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU,
	Depth: u32,
	mut Defer: Option<&mut Vec<(u32, windows::Win32::UI::WindowsAndMessaging::HMENU)>>,
) -> Vec<ShellItem> {

	use windows::Win32::UI::WindowsAndMessaging::{
		GetMenuItemCount, GetMenuItemInfoW, MENUITEMINFOW, MFS_DISABLED, MFT_OWNERDRAW, MFT_SEPARATOR, MIIM_BITMAP,
		MIIM_CHECKMARKS, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING, MIIM_SUBMENU,
	};
	use windows::core::PWSTR;
	let mut Out = Vec::new();
	let N = unsafe { GetMenuItemCount(Some(Hmenu)) };
	for I in 0..N.max(0) {
		let mut Buf = [0u16; 512];
		let mut Mii = MENUITEMINFOW {
			cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
			fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING | MIIM_BITMAP | MIIM_CHECKMARKS,
			dwTypeData: PWSTR(Buf.as_mut_ptr()),
			cch: (Buf.len() - 1) as u32,
			..Default::default()
		};
		if unsafe { GetMenuItemInfoW(Hmenu, I as u32, true, &mut Mii) }.is_err() {
			continue;
		}
		if Mii.fType.contains(MFT_SEPARATOR) {
			Out.push(ShellItem {
				id: 0,
				label: String::new(),
				hint: None,
				mnemonic: None,
				verb: String::new(),
				icon: None,
				enabled: false,
				checked: false,
				separator: true,
				children: Vec::new(),
				deferred: None,
			});
			continue;
		}
		let Raw = String::from_utf16_lossy(&Buf[..(Mii.cch as usize).min(Buf.len())]);
		let (Label, Hint, Mnemonic) = parse_label(&Raw);
		if Label.is_empty() || Mii.fType.contains(MFT_OWNERDRAW) && Label.is_empty() {
			continue;
		}
		let mut Children = Vec::new();
		if !Mii.hSubMenu.is_invalid() {
			if Depth >= 3 {
				continue;
			}
			if let Some(List) = Defer.as_deref_mut()
				&& List.len() < MAX_DEFERRED
				&& unsafe { is_placeholder_submenu(Mii.hSubMenu, &Raw) }
			{
				let K = List.len() as u8;
				List.push((I as u32, Mii.hSubMenu));
				let Verb = if (1..=0x7FFF).contains(&Mii.wID) { verb_of(Cm, (Mii.wID - 1) as usize) } else { String::new() };
				Out.push(ShellItem {
					id: 0,
					label: Label,
					hint: Hint,
					mnemonic: Mnemonic,
					verb: Verb,
					icon: unsafe { item_icon(&Mii) },
					enabled: !Mii.fState.contains(MFS_DISABLED),
					checked: has_tick(&Mii),
					separator: false,
					children: Vec::new(),
					deferred: Some(K),
				});
				continue;
			}
			unsafe { init_submenu(Cm3, Cm2, Mii.hSubMenu, I as u32) };
			Children = unsafe { read_menu(Cm, Cm3, Cm2, Mii.hSubMenu, Depth + 1, None) };
			trim_separators(&mut Children);
			if Children.is_empty() {
				continue;
			}
		}
		let Id = if Mii.hSubMenu.is_invalid() && (1..=0x7FFF).contains(&Mii.wID) { Mii.wID } else { 0 };
		if Id == 0 && Children.is_empty() {
			continue;
		}
		let Verb = if Id > 0 { verb_of(Cm, (Id - 1) as usize) } else { String::new() };
		Out.push(ShellItem {
			id: Id,
			label: Label,
			hint: Hint,
			mnemonic: Mnemonic,
			verb: Verb,
			icon: unsafe { item_icon(&Mii) },
			enabled: !Mii.fState.contains(MFS_DISABLED),
			checked: has_tick(&Mii),
			separator: false,
			children: Children,
			deferred: None,
		});
	}
	Out

}

unsafe fn is_placeholder_submenu(Sub: windows::Win32::UI::WindowsAndMessaging::HMENU, ParentRaw: &str) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GetMenuItemCount, GetMenuItemInfoW, MENUITEMINFOW, MIIM_STRING};
	unsafe {
		if GetMenuItemCount(Some(Sub)) != 1 {
			return false;
		}
		let mut Buf = [0u16; 512];
		let mut Mii = MENUITEMINFOW {
			cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
			fMask: MIIM_STRING,
			dwTypeData: windows::core::PWSTR(Buf.as_mut_ptr()),
			cch: (Buf.len() - 1) as u32,
			..Default::default()
		};
		if GetMenuItemInfoW(Sub, 0, true, &mut Mii).is_err() {
			return false;
		}
		let Text = String::from_utf16_lossy(&Buf[..(Mii.cch as usize).min(Buf.len())]);
		!Text.is_empty() && Text == ParentRaw
	}

}

unsafe fn item_icon(Mii: &windows::Win32::UI::WindowsAndMessaging::MENUITEMINFOW) -> Option<ShellIcon> {

	use windows::Win32::UI::WindowsAndMessaging::MFS_CHECKED;
	let Mark = if Mii.fState.contains(MFS_CHECKED) { Mii.hbmpChecked } else { Mii.hbmpUnchecked };
	unsafe { bitmap_bgra(Mii.hbmpItem).or_else(|| bitmap_bgra(Mark)) }

}

fn has_tick(Mii: &windows::Win32::UI::WindowsAndMessaging::MENUITEMINFOW) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::MFS_CHECKED;
	Mii.fState.contains(MFS_CHECKED) && Mii.hbmpChecked.is_invalid()

}

unsafe fn bitmap_bgra(Hbm: windows::Win32::Graphics::Gdi::HBITMAP) -> Option<ShellIcon> {

	use windows::Win32::Graphics::Gdi::{
		BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDC, GetDIBits, GetObjectW, HGDIOBJ, ReleaseDC,
	};
	let Raw = Hbm.0 as isize;
	if (-1..=11).contains(&Raw) {
		return None;
	}
	let mut Bm = BITMAP::default();
	if unsafe { GetObjectW(HGDIOBJ(Hbm.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut Bm as *mut _ as *mut _)) } == 0 {
		return None;
	}
	let (w, H) = (Bm.bmWidth, Bm.bmHeight.abs());
	if Bm.bmBitsPixel == 0 || w <= 0 || H <= 0 || w > 256 || H > 256 {
		return None;
	}
	let mut Bi = BITMAPINFO {
		bmiHeader: BITMAPINFOHEADER {
			biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
			biWidth: w,
			biHeight: -H,
			biPlanes: 1,
			biBitCount: 32,
			biCompression: BI_RGB.0,
			..Default::default()
		},
		..Default::default()
	};
	let mut Buf = vec![0u8; (w * H * 4) as usize];
	let Hdc = unsafe { GetDC(None) };
	let Lines = unsafe { GetDIBits(Hdc, Hbm, 0, H as u32, Some(Buf.as_mut_ptr() as *mut _), &mut Bi, DIB_RGB_COLORS) };
	unsafe {
		ReleaseDC(None, Hdc);
	}
	if Lines == 0 {
		return None;
	}
	let Monochrome = Bm.bmBitsPixel == 1;
	if Monochrome {
		for P in Buf.chunks_exact_mut(4) {
			if P[0] > 127 {
				P.copy_from_slice(&[0, 0, 0, 0]);
			} else {
				P.copy_from_slice(&[0, 0, 0, 255]);
			}
		}
	} else if Bm.bmBitsPixel < 32 || Buf.chunks_exact(4).all(|P| P[3] == 0) {
		for P in Buf.chunks_exact_mut(4) {
			P[3] = 255;
		}
	}
	Some(ShellIcon { width: w as u32, height: H as u32, bgra: Buf, monochrome: Monochrome })

}

fn run_menu(
	Owner: HWND,
	Cm: &IContextMenu,
	Dir: Option<&Path>,
	Items: &[PathBuf],
	(X, Y): (i32, i32),
	Extended: bool,
	CanRename: bool,
	Extra: &[ExtraItem],
) -> anyhow::Result<MenuOutcome> {
	unsafe {
		let Hmenu = CreatePopupMenu()?;
		let Flags = query_flags(CanRename, Extended, crate::osver::is_win11());
		if let Err(e) = Cm.QueryContextMenu(Hmenu, 0, 1, 0x7FFF, Flags).ok() {
			let _ = DestroyMenu(Hmenu);
			return Err(e.into());
		}
		insert_extras(Hmenu, Extra);
		if crate::shell::is_inalterm_selected() {
			remove_verbs(Hmenu, Cm, is_windows_terminal_verb);
		}
		crate::extpin::pin_loaded();

		let Cm2: Option<IContextMenu2> = Cm.cast().ok();
		let Cm3: Option<IContextMenu3> = Cm.cast().ok();
		MENU_HOOK.with(|H| {
			*H.borrow_mut() = Some(Box::new(move |Msg: u32, Wp: WPARAM, Lp: LPARAM| -> Option<LRESULT> {
				match Msg {
					WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => {
						if let Some(C3) = &Cm3 {
							let mut Res = LRESULT(0);
							if C3.HandleMenuMsg2(Msg, Wp, Lp, Some(&mut Res)).is_ok() {
								return Some(Res);
							}
						} else if let Some(C2) = &Cm2 {
							if C2.HandleMenuMsg(Msg, Wp, Lp).is_ok() {
								return Some(LRESULT(0));
							}
						}
						None
					}
					_ => None,
				}
			}));
		});

		let _ = SetForegroundWindow(Owner);
		crate::menu_theme::apply();
		let Cmd = TrackPopupMenuEx(Hmenu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, X, Y, Owner, None);
		let _ = PostMessageW(Some(Owner), WM_NULL, WPARAM(0), LPARAM(0));
		MENU_HOOK.with(|H| *H.borrow_mut() = None);

		let Id = Cmd.0 as u32;
		let Result = if Id == 0 {
			Ok(MenuOutcome::Dismissed)
		} else if Id >= 0x9000u32 {
			Ok(MenuOutcome::Custom(Id - 0x9000u32))
		} else {
			invoke_offset(Owner, Cm, Dir, Items, Id - 1, (X, Y), !Extra.is_empty())
		};
		let _ = DestroyMenu(Hmenu);
		crate::extpin::pin_loaded();
		Result
	}
}

pub fn plain_label(s: &str) -> String {
	s.split('\t').next().unwrap_or("").replace('&', "").trim().to_lowercase()
}

pub fn extras_not_in(Extra: &[ExtraItem], Existing: &[String]) -> Vec<ExtraItem> {
	Extra.iter().filter(|It| !Existing.contains(&plain_label(&It.label))).cloned().collect()
}

fn labels_of(Hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU) -> Vec<String> {

	use windows::Win32::UI::WindowsAndMessaging::{GetMenuItemCount, GetMenuStringW, MF_BYPOSITION};
	let N = unsafe { GetMenuItemCount(Some(Hmenu)) }.max(0);
	(0..N)
		.map(|I| {
			let mut Buf = [0u16; 260];
			let Len = unsafe { GetMenuStringW(Hmenu, I as u32, Some(&mut Buf), MF_BYPOSITION) }.max(0) as usize;
			plain_label(&String::from_utf16_lossy(&Buf[..Len.min(Buf.len())]))
		})
		.collect()

}

fn insert_extras(Hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU, Extra: &[ExtraItem]) {

	let Extra = extras_not_in(Extra, &labels_of(Hmenu));
	if Extra.is_empty() {
		return;
	}
	let (At, Before, After) = extras_place(&separators_of(Hmenu));
	let mut I = At as u32;
	unsafe {
		if Before {
			let _ = InsertMenuW(Hmenu, I, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
			I += 1;
		}
		for It in &Extra {
			let Label = crate::wide::wide(&It.label);
			let mut F = MF_BYPOSITION | MF_STRING;
			if !It.enabled {
				F |= MF_GRAYED;
			}
			let _ = InsertMenuW(Hmenu, I, F, (0x9000u32 + It.id) as usize, PCWSTR(Label.as_ptr()));
			I += 1;
		}
		if After {
			let _ = InsertMenuW(Hmenu, I, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
		}
	}

}

fn separators_of(Hmenu: windows::Win32::UI::WindowsAndMessaging::HMENU) -> Vec<bool> {

	use windows::Win32::UI::WindowsAndMessaging::{GetMenuItemCount, GetMenuItemInfoW, MENUITEMINFOW, MFT_SEPARATOR, MIIM_FTYPE};
	let N = unsafe { GetMenuItemCount(Some(Hmenu)) }.max(0);
	(0..N)
		.map(|I| {
			let mut Mii = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE, ..Default::default() };
			unsafe { GetMenuItemInfoW(Hmenu, I as u32, true, &mut Mii) }.is_ok() && Mii.fType.contains(MFT_SEPARATOR)
		})
		.collect()

}

fn extras_place(Separators: &[bool]) -> (usize, bool, bool) {
	match Separators.iter().position(|s| *s) {
		Some(0) => (0, false, true),
		None if Separators.is_empty() => (0, false, false),
		Some(First) => (First, true, false),
		None => (Separators.len(), true, false),
	}
}

pub fn show_simple(Owner: HWND, Screen: (i32, i32), Items: &[ExtraItem]) -> Option<u32> {
	unsafe {
		let Hmenu = CreatePopupMenu().ok()?;
		for (I, It) in Items.iter().enumerate() {
			if It.label == "-" {
				let _ = InsertMenuW(Hmenu, I as u32, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
				continue;
			}
			let Label = crate::wide::wide(&It.label);
			let mut F = MF_BYPOSITION | MF_STRING;
			if !It.enabled {
				F |= MF_GRAYED;
			}
			let _ = InsertMenuW(Hmenu, I as u32, F, (0x9000u32 + It.id) as usize, PCWSTR(Label.as_ptr()));
		}
		let _ = SetForegroundWindow(Owner);
		crate::menu_theme::apply();
		let Cmd = TrackPopupMenuEx(Hmenu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, Screen.0, Screen.1, Owner, None);
		let _ = PostMessageW(Some(Owner), WM_NULL, WPARAM(0), LPARAM(0));
		let _ = DestroyMenu(Hmenu);
		let Id = Cmd.0 as u32;
		(Id >= 0x9000u32).then(|| Id - 0x9000u32)
	}
}

#[cfg(test)]
mod tests {

	#[test]
	fn the_shells_new_folder_is_ours_only_in_a_folders_own_menu() {

		let none: [std::path::PathBuf; 0] = [];
		assert!(super::new_folder_is_ours("NewFolder", &none, true));
		assert!(super::new_folder_is_ours("newfolder", &none, true));
		assert!(!super::new_folder_is_ours("NewFolder", &none, false), "a menu with no rows of the app's: the shell's stays");
		assert!(!super::new_folder_is_ours("NewFolder", &[std::path::PathBuf::from("C:/a")], true), "an item's menu has no New");
		assert!(!super::new_folder_is_ours("NewLink", &none, true));

	}

	#[test]
	fn a_new_file_item_is_known_by_its_extension_verb() {

		let none: [std::path::PathBuf; 0] = [];
		assert_eq!(super::new_file_ext(".txt", &none, true), Some("txt"));
		assert_eq!(super::new_file_ext(".docx", &none, true), Some("docx"));
		assert_eq!(super::new_file_ext(".txt", &none, false), None, "a menu with no rows of the app's");
		assert_eq!(super::new_file_ext(".txt", &[std::path::PathBuf::from("C:/a")], true), None, "an item's menu has no New");
		for Verb in ["NewFolder", "NewLink", "open", "", ".", "..", ".tar.gz", "./x", ".\\x"] {
			assert_eq!(super::new_file_ext(Verb, &none, true), None, "{Verb:?}");
		}

	}

	#[test]
	fn the_made_file_is_the_one_new_name() {

		let Set = |Names: &[&str]| Names.iter().map(std::ffi::OsString::from).collect::<std::collections::HashSet<_>>();
		let Before = Set(&["New Text Document.txt", "notes.txt"]);
		assert_eq!(super::made_file(&Before, Set(&["New Text Document.txt", "notes.txt", "New Text Document (2).txt"])), Some("New Text Document (2).txt".into()));
		assert_eq!(super::made_file(&Set(&[]), Set(&["Nuevo documento de texto.txt"])), Some("Nuevo documento de texto.txt".into()));
		assert_eq!(super::made_file(&Before, Before.clone()), None);
		assert_eq!(super::made_file(&Before, Set(&["New Text Document.txt"])), None, "a file gone is not a file made");
		assert_eq!(super::made_file(&Before, Set(&["New Text Document.txt", "notes.txt", "a.txt", "b.txt"])), None);

	}

	fn leaf(Id: u32, Verb: &str, Enabled: bool) -> ShellItem {
		ShellItem { id: Id, label: format!("row{Id}"), hint: None, mnemonic: None, verb: Verb.into(), icon: None, enabled: Enabled, checked: false, separator: false, children: Vec::new(), deferred: None }
	}

	#[test]
	fn query_flags_uses_async_verb_state_only_on_win11() {

		let Win10 = super::query_flags(false, false, false);
		assert_eq!(Win10 & super::CMF_ASYNCVERBSTATE, 0);
		assert_ne!(Win10 & super::CMF_EXPLORE, 0);

		let Win11 = super::query_flags(true, true, true);
		assert_ne!(Win11 & super::CMF_ASYNCVERBSTATE, 0);
		assert_ne!(Win11 & super::CMF_CANRENAME, 0);
		assert_ne!(Win11 & super::CMF_EXTENDEDVERBS, 0);

	}

	#[test]
	fn state_wait_only_for_unexplained_grey_rows() {

		assert!(!needs_state_wait(&[leaf(1, "open", true), leaf(2, "paste", false)]));
		assert!(needs_state_wait(&[leaf(1, "open", true), leaf(2, "", false)]));

	}

	#[test]
	fn fresh_states_are_applied_by_id() {

		let mut Items = vec![leaf(1, "", false), leaf(2, "open", true)];
		assert!(needs_state_wait(&Items));
		apply_states(&mut Items, &[leaf(1, "", true), leaf(2, "open", true)]);
		assert!(Items[0].enabled && Items[1].enabled);
		assert!(!needs_state_wait(&Items));
		apply_states(&mut Items, &[ShellItem { checked: true, ..leaf(1, "", true) }]);
		assert!(Items[0].checked && !Items[1].checked);

	}
	#[test]
	fn only_a_single_shortcut_is_looked_into_for_open_file_location() {

		assert!(super::is_shortcut(std::path::Path::new("C:/Users/a/Desktop/Tool.lnk")));
		assert!(super::is_shortcut(std::path::Path::new("C:/x/Upper.LNK")));
		assert!(!super::is_shortcut(std::path::Path::new("C:/x/notes.txt")));
		assert!(super::shortcut_location(&[]).is_none());
		assert!(super::shortcut_location(&["a.lnk".into(), "b.lnk".into()]).is_none(), "several items: Windows' own command");
		assert!(super::shortcut_location(&["C:/no/such/folder/gone.lnk".into()]).is_none(), "an unreadable shortcut: Windows' own");

	}

	#[test]
	fn open_file_location_goes_to_a_file_that_is_not_a_shortcut_itself() {

		let P = std::path::Path::new("C:/Users/a/Desktop/notes.txt");
		assert_eq!(super::open_location(P), P);
		assert_eq!(super::open_location(std::path::Path::new("C:/Users/a/Desktop/Builds")), std::path::PathBuf::from("C:/Users/a/Desktop/Builds"));

	}

	use super::{ExtraItem, extras_not_in, plain_label};

	#[test]
	fn a_row_windows_already_has_is_not_added_twice() {

		let Row = |Id, Label: &str| ExtraItem { id: Id, label: Label.into(), enabled: true };
		let Ours = [Row(1, "Open in terminal"), Row(2, "Copy path	Ctrl+Shift+C")];
		let Windows = vec![plain_label("Open in &Terminal"), plain_label("Properties")];
		let Kept: Vec<u32> = extras_not_in(&Ours, &Windows).iter().map(|e| e.id).collect();
		assert_eq!(Kept, vec![2]);
		assert_eq!(plain_label("Yolu kopyala	Ctrl+Shift+C"), "yolu kopyala");

	}

	use super::*;

	#[test]
	fn labels() {

		assert_eq!(clean_label("&Open"), ("Open".to_string(), None));
		assert_eq!(clean_label("Save && Close\tCtrl+S"), ("Save & Close".to_string(), Some("Ctrl+S".to_string())));
		assert_eq!(clean_label("  Gönder  "), ("Gönder".to_string(), None));
		assert_eq!(parse_label("반디집(&G)"), ("반디집(G)".to_string(), None, Some('g')));
		assert_eq!(parse_label("반디뷰로 보기(&1)"), ("반디뷰로 보기(1)".to_string(), None, Some('1')));
		assert_eq!(parse_label("새 폴더.7z로 압축(&7)"), ("새 폴더.7z로 압축(7)".to_string(), None, Some('7')));
		assert_eq!(parse_label("Save && &Close\tCtrl+S"), ("Save & Close".to_string(), Some("Ctrl+S".to_string()), Some('c')));
		assert_eq!(parse_label("Save && Close"), ("Save & Close".to_string(), None, None));
		assert_eq!(parse_label("Rock & Roll"), ("Rock  Roll".to_string(), None, None));
		assert_eq!(parse_label("Trailing&"), ("Trailing".to_string(), None, None));

	}

	#[test]
	fn damage_around_a_readable_name_is_not_shown() {

		for Raw in ["\u{FFFD}\u{FFFD} EmEditor \u{FFFD}\u{FFFD}", "\u{FFFD}\u{FFFD} EmEditor", "EmEditor \u{FFFD}", " \u{FFFD} \u{FFFD}EmEditor\u{FFFD} "] {
			assert_eq!(readable_label(Raw), "EmEditor", "{Raw:?}");
		}
		assert_eq!(parse_label("\u{FFFD}\u{FFFD} Em&Editor \u{FFFD}\u{FFFD}\tCtrl+E"), ("EmEditor".to_string(), Some("Ctrl+E".to_string()), Some('e')));
		assert_eq!(parse_label("\u{FFFD}\u{FFFD} EmEditor(&E) \u{FFFD}\u{FFFD}"), ("EmEditor(E)".to_string(), None, Some('e')));
		assert_eq!(readable_label(&String::from_utf16_lossy(&[0xD800, 0x20, 0x41, 0x20, 0xDC00])), "A");
		for Raw in ["Em\u{FFFD}Editor", "\u{FFFD} Em\u{FFFD}Editor \u{FFFD}", "\u{FFFD}\u{FFFD}", "\u{FFFD} \u{FFFD}", "\u{FFFD} ... \u{FFFD}", "  EmEditor  ", "-", ""] {
			assert_eq!(readable_label(Raw), Raw, "{Raw:?}");
		}

	}

	#[windows::core::implement(IContextMenu)]
	struct NoVerbs;

	impl windows::Win32::UI::Shell::IContextMenu_Impl for NoVerbs_Impl {
		fn QueryContextMenu(&self, _: windows::Win32::UI::WindowsAndMessaging::HMENU, _: u32, _: u32, _: u32, _: u32) -> windows::core::HRESULT {
			E_NOTIMPL
		}
		fn InvokeCommand(&self, _: *const windows::Win32::UI::Shell::CMINVOKECOMMANDINFO) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
		fn GetCommandString(&self, _: usize, _: u32, _: *const u32, _: windows::core::PSTR, _: u32) -> windows::core::Result<()> {
			Err(E_NOTIMPL.into())
		}
	}

	#[test]
	fn a_damaged_menu_row_is_read_by_its_readable_name_and_keeps_its_id() {
		unsafe {
			let Damaged = crate::wide::wide("\u{FFFD}\u{FFFD} Em&Editor \u{FFFD}\u{FFFD}");
			let Hmenu = CreatePopupMenu().unwrap();
			InsertMenuW(Hmenu, 0, MF_BYPOSITION | MF_STRING, 7, PCWSTR(Damaged.as_ptr())).unwrap();
			let Sub = CreatePopupMenu().unwrap();
			InsertMenuW(Sub, 0, MF_BYPOSITION | MF_STRING, 8, PCWSTR(Damaged.as_ptr())).unwrap();
			InsertMenuW(Hmenu, 1, MF_BYPOSITION | MF_STRING | windows::Win32::UI::WindowsAndMessaging::MF_POPUP, Sub.0 as usize, PCWSTR(Damaged.as_ptr())).unwrap();
			let Cm: IContextMenu = NoVerbs.into();
			let mut Later = Vec::new();
			let Items = read_menu(&Cm, None, None, Hmenu, 0, Some(&mut Later));
			let Got: Vec<_> = Items.iter().map(|I| (I.label.as_str(), I.id, I.mnemonic, I.deferred)).collect();
			assert_eq!(Got, [("EmEditor", 7, Some('e'), None), ("EmEditor", 0, Some('e'), Some(0))]);
			let _ = DestroyMenu(Hmenu);
		}
	}

	#[test]
	fn our_entries_follow_the_first_block_of_windows_menu() {

		assert_eq!(extras_place(&[false, false, false, true, false, true, false]), (3, true, false));
		assert_eq!(extras_place(&[false, false]), (2, true, false));
		assert_eq!(extras_place(&[true, false, false]), (0, false, true));
		assert_eq!(extras_place(&[]), (0, false, false));

	}

	#[test]
	fn our_entries_land_below_the_first_block_of_a_real_menu() {

		let Rows = |Hmenu| -> Vec<String> {
			use windows::Win32::UI::WindowsAndMessaging::{GetMenuStringW, MF_BYPOSITION};
			let Separators = separators_of(Hmenu);
			(0..Separators.len())
				.map(|I| {
					let mut Buf = [0u16; 64];
					let N = unsafe { GetMenuStringW(Hmenu, I as u32, Some(&mut Buf), MF_BYPOSITION) }.max(0) as usize;
					if Separators[I] { "-".to_string() } else { String::from_utf16_lossy(&Buf[..N]) }
				})
				.collect()
		};
		unsafe {
			let Hmenu = CreatePopupMenu().unwrap();
			for (I, Label) in ["Install", "Repair", "Uninstall", "", "Open with", "", "Properties"].iter().enumerate() {
				let w = crate::wide::wide(Label);
				let F = if Label.is_empty() { MF_BYPOSITION | MF_SEPARATOR } else { MF_BYPOSITION | MF_STRING };
				InsertMenuW(Hmenu, I as u32, F, I + 1, PCWSTR(w.as_ptr())).unwrap();
			}
			let Extra = [ExtraItem { id: 1, label: "Copy path".into(), enabled: true }, ExtraItem { id: 2, label: "Tag...".into(), enabled: true }];
			insert_extras(Hmenu, &Extra);
			assert_eq!(Rows(Hmenu), ["Install", "Repair", "Uninstall", "-", "Copy path", "Tag...", "-", "Open with", "-", "Properties"]);
			let _ = DestroyMenu(Hmenu);
		}

	}

	#[test]
	fn an_icon_set_as_the_check_mark_bitmap_is_read() {

		use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HBITMAP, HGDIOBJ};
		use windows::Win32::UI::WindowsAndMessaging::{
			GetMenuItemInfoW, InsertMenuItemW, MENUITEMINFOW, MFS_CHECKED, MIIM_BITMAP, MIIM_CHECKMARKS, MIIM_ID, MIIM_STATE, MIIM_STRING,
		};
		unsafe {
			let Px = vec![0x80u8; 16 * 16 * 4];
			let Colour = CreateBitmap(16, 16, 1, 32, Some(Px.as_ptr() as *const _));
			let MonoBits: Vec<u16> = (0..13).map(|Row| if Row % 2 == 0 { 0xAAAA } else { 0x5555 }).collect();
			let Mono = CreateBitmap(13, 13, 1, 1, Some(MonoBits.as_ptr() as *const _));
			let Hmenu = CreatePopupMenu().unwrap();
			let Insert = |Pos: u32, Checked: bool, UncheckedBm: HBITMAP, CheckedBm: HBITMAP| {
				let mut Label = crate::wide::wide("7-Zip");
				let Mii = MENUITEMINFOW {
					cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
					fMask: MIIM_ID | MIIM_STRING | MIIM_STATE | MIIM_CHECKMARKS,
					fState: if Checked { MFS_CHECKED } else { Default::default() },
					wID: Pos + 1,
					dwTypeData: windows::core::PWSTR(Label.as_mut_ptr()),
					hbmpUnchecked: UncheckedBm,
					hbmpChecked: CheckedBm,
					..Default::default()
				};
				InsertMenuItemW(Hmenu, Pos, true, &Mii).unwrap();
			};
			Insert(0, false, Colour, HBITMAP::default());
			Insert(1, false, Mono, HBITMAP::default());
			Insert(2, true, HBITMAP::default(), HBITMAP::default());
			Insert(3, true, HBITMAP::default(), Colour);

			let Info = |I: u32| {
				let mut Mii = MENUITEMINFOW {
					cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
					fMask: MIIM_STATE | MIIM_BITMAP | MIIM_CHECKMARKS,
					..Default::default()
				};
				GetMenuItemInfoW(Hmenu, I, true, &mut Mii).unwrap();
				Mii
			};
			let Read = |I: u32| item_icon(&Info(I));
			let Icon = Read(0).expect("the colour picture is the icon");
			assert_eq!((Icon.width, Icon.height), (16, 16));
			assert!(!Icon.monochrome);

			let ZipIcon = Read(1).expect("7-Zip's 1-bit MenuLogo bitmap is read as an icon");
			assert_eq!((ZipIcon.width, ZipIcon.height), (13, 13));
			assert!(ZipIcon.monochrome, "1-bit bitmap is flagged as monochrome mask");
			assert_eq!(&ZipIcon.bgra[0..4], &[0, 0, 0, 0], "1-bit white pixel is transparent");
			assert_eq!(&ZipIcon.bgra[4..8], &[0, 0, 0, 255], "1-bit black pixel is opaque");
			assert!(ZipIcon.bgra.chunks_exact(4).all(|p| p == [0, 0, 0, 0] || p == [0, 0, 0, 255]));

			assert!(Read(2).is_none(), "a standard Windows check mark has null handles and yields no icon");
			let CheckedIcon = Read(3).expect("checked item reads hbmpChecked");
			assert_eq!((CheckedIcon.width, CheckedIcon.height), (16, 16));
			assert!(!CheckedIcon.monochrome);
			assert_eq!([0, 1, 2, 3].map(|I| has_tick(&Info(I))), [false, false, true, false]);

			let _ = DestroyMenu(Hmenu);
			let _ = DeleteObject(HGDIOBJ(Colour.0));
			let _ = DeleteObject(HGDIOBJ(Mono.0));
		}

	}

	fn dump(Items: &[ShellItem], Depth: usize) {
		for I in Items {
			if I.separator {
				println!("{}----", "  ".repeat(Depth));
				continue;
			}
			println!(
				"{}[{}] {:?} verb={:?} icon={} enabled={}",
				"  ".repeat(Depth),
				I.id,
				I.label,
				I.verb,
				I.icon.as_ref().map(|c| format!("{}x{}", c.width, c.height)).unwrap_or_default(),
				I.enabled
			);
			dump(&I.children, Depth + 1);
		}
	}

	#[test]
	#[ignore]
	fn dump_shell_menu() {

		let P = PathBuf::from(std::env::var("FW_MENU_DUMP").unwrap_or_else(|_| std::env::var("USERPROFILE").unwrap()));
		let (Tx, Rx) = std::sync::mpsc::channel();
		crate::sta::run(move |Owner| {
			let T0 = std::time::Instant::now();
			let Item = build(Owner, &ShellTarget::Items(vec![P.clone()]), false).map(|(_, v)| v);
			let T1 = T0.elapsed();
			let Bg = build(Owner, &ShellTarget::Background(P.parent().unwrap().to_path_buf()), false).map(|(_, v)| v);
			let _ = Tx.send((Item.map_err(|e| e.to_string()), T1, Bg.map_err(|e| e.to_string()), T0.elapsed()));
		});
		let (Item, T1, Bg, T2) = Rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
		println!("== item menu ({T1:?})");
		dump(&Item.unwrap(), 0);
		println!("== background menu ({T2:?} total)");
		dump(&Bg.unwrap(), 0);

	}

	#[test]
	fn a_packaged_apps_icon_location_names_its_family_and_logo_file() {

		use super::package_icon_file;
		let Paint = "@{Microsoft.Paint_11.2609.441.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.Paint/Files/Assets/PaintAppList.png}";
		assert_eq!(package_icon_file(Paint), Some(("Microsoft.Paint_8wekyb3d8bbwe".into(), "Assets/PaintAppList.png".into())));
		let Photos = "@{Microsoft.Windows.Photos_2608.1401.21.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.Windows.Photos/Files/Assets/Retail/PhotosAppList.png}";
		assert_eq!(package_icon_file(Photos).map(|(_, f)| f), Some("Assets/Retail/PhotosAppList.png".into()));
		assert_eq!(package_icon_file(r"C:\Program Files\Krita (x64)\bin\krita.exe"), None);
		assert_eq!(package_icon_file("@{Broken?ms-resource://X/Files/a.png}"), None, "not a package full name");
		assert_eq!(package_icon_file("@{A_1.0.0.0_x64__p?ms-resource://A/Strings/Name}"), None, "a text, not a file");

	}

	#[test]
	fn a_descending_list_gives_the_shell_a_descending_sort_column() {

		use super::sort_direction;
		use windows::Win32::UI::Shell::{SORT_ASCENDING, SORT_DESCENDING};
		assert_eq!(sort_direction(true), SORT_ASCENDING);
		assert_eq!(sort_direction(false), SORT_DESCENDING);

	}

	#[test]
	fn the_view_lists_the_sort_column_first_and_name_once() {

		use super::{NAME_COLUMN, site_columns};
		use windows::Win32::Foundation::PROPERTYKEY;
		let Date = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac), pid: 14 };
		assert_eq!(site_columns(Some((Date, false))), vec![Date, NAME_COLUMN]);
		assert_eq!(site_columns(Some((NAME_COLUMN, false))), vec![NAME_COLUMN]);
		assert_eq!(site_columns(None), vec![NAME_COLUMN]);

	}

	#[test]
	fn the_only_selected_item_is_found_from_zero_and_none_past_it() {

		use super::selected_from;
		use windows::Win32::Foundation::{E_INVALIDARG, ERROR_NOT_FOUND};
		assert_eq!(selected_from(0), Ok(0));
		assert_eq!(selected_from(1), Err(ERROR_NOT_FOUND.to_hresult()));
		assert_eq!(selected_from(-1), Err(E_INVALIDARG));

	}

	#[test]
	fn open_with_is_for_the_items_one_extension() {

		use super::{ShellTarget, open_with_ext};
		use std::path::PathBuf;
		let Items = |v: &[&str]| ShellTarget::Items(v.iter().map(PathBuf::from).collect());
		assert_eq!(open_with_ext(&Items(&[r"C:\a\x.JPG", r"C:\a\y.jpg"])), Some(".jpg".into()));
		assert_eq!(open_with_ext(&Items(&[r"C:\a\x.jpg", r"C:\a\y.png"])), None);
		assert_eq!(open_with_ext(&Items(&[r"C:\a\folder"])), None);
		assert_eq!(open_with_ext(&ShellTarget::Background(PathBuf::from(r"C:\a"))), None);

	}

	#[test]
	fn only_an_icon_without_transparency_counts_as_plated() {

		use super::{ShellIcon, is_opaque};
		let Icon = |Alpha: &[u8], Monochrome| ShellIcon {
			width: Alpha.len() as u32,
			height: 1,
			bgra: Alpha.iter().flat_map(|&a| [1, 2, 3, a]).collect(),
			monochrome: Monochrome,
		};
		assert!(is_opaque(&Icon(&[255, 255], false)));
		assert!(!is_opaque(&Icon(&[255, 0], false)));
		assert!(!is_opaque(&Icon(&[255, 128], false)));
		assert!(!is_opaque(&Icon(&[255, 255], true)), "a check-mark mask is tinted, not replaced");

	}

	#[test]
	fn a_share_and_a_drive_root_have_windows_menu() {

		use super::{ShellTarget, build};
		use std::path::PathBuf;
		for P in [r"\\localhost\C$", r"C:\"] {
			let P = PathBuf::from(P);
			assert!(P.parent().is_none(), "{} has no parent of its own", P.display());
			let (Tx, Rx) = std::sync::mpsc::channel();
			let Item = P.clone();
			crate::sta::run(move |Owner| {
				let _ = Tx.send(build(Owner, &ShellTarget::Items(vec![Item]), false).map(|(_, v)| v.len()).map_err(|e| format!("{e:#}")));
			});
			let Rows = Rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
			assert!(Rows.as_ref().is_ok_and(|n| *n > 0), "{}: {Rows:?}", P.display());
		}

	}
}

#[cfg(test)]
mod items_of_several_folders {
	#[test]
	fn same_names_in_two_folders_stay_two_files() {

		use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
		use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
		use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
		crate::shell::ensure_com();
		let Root = std::env::temp_dir().join(format!("fw-743-{}", std::process::id()));
		let (a, B) = (Root.join("test1").join("same.pdf"), Root.join("test2").join("same.pdf"));
		for P in [&a, &B] {
			std::fs::create_dir_all(P.parent().unwrap()).unwrap();
			std::fs::write(P, b"x").unwrap();
		}
		let Obj: IDataObject = super::ui_object_for_items(windows::Win32::Foundation::HWND::default(), &[a.clone(), B.clone()]).unwrap();
		let Fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
		let mut Medium = unsafe { Obj.GetData(&Fmt) }.unwrap();
		let drop = HDROP(unsafe { Medium.u.hGlobal.0 });
		let N = unsafe { DragQueryFileW(drop, u32::MAX, None) };
		let mut Got = Vec::new();
		for I in 0..N {
			let mut Buf = [0u16; 520];
			let Len = unsafe { DragQueryFileW(drop, I, Some(&mut Buf)) } as usize;
			Got.push(std::path::PathBuf::from(String::from_utf16_lossy(&Buf[..Len])));
		}
		unsafe { ReleaseStgMedium(&mut Medium) };
		let canon = |P: &std::path::Path| std::fs::canonicalize(P).unwrap_or_else(|_| P.to_path_buf()).to_string_lossy().to_lowercase();
		let (Got, Want): (Vec<String>, Vec<String>) = (Got.iter().map(|P| canon(P)).collect(), vec![canon(&a), canon(&B)]);
		let _ = std::fs::remove_dir_all(&Root);
		assert_eq!(Got, Want);

	}
}

#[cfg(test)]
mod background_cascading_menus {
	use std::path::{Path, PathBuf};
	use std::sync::atomic::{AtomicU64, Ordering};

	static UNIQUE: AtomicU64 = AtomicU64::new(1);

	struct TempDirGuard(PathBuf);
	impl TempDirGuard {
		fn new(Tag: &str) -> Self {

			let Pid = std::process::id();
			loop {
				let N = UNIQUE.fetch_add(1, Ordering::Relaxed);
				let Dir = std::env::temp_dir().join(format!("fw-837-{Tag}-{Pid}-{N}"));
				match std::fs::create_dir(&Dir) {
					Ok(()) => return Self(Dir),
					Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
					Err(e) => panic!("create temp dir {}: {e}", Dir.display()),
				}
			}

		}
	}
	impl Drop for TempDirGuard {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	struct RegTreeGuard(String);
	impl Drop for RegTreeGuard {
		fn drop(&mut self) {
			let _ = windows_registry::CURRENT_USER.remove_tree(&self.0);
		}
	}

	struct SessionGuard(Option<u64>);
	impl SessionGuard {
		fn take(&mut self) -> u64 {
			self.0.take().expect("session already taken")
		}
	}
	impl Drop for SessionGuard {
		fn drop(&mut self) {
			if let Some(Id) = self.0.take() {
				super::release(Id);
			}
		}
	}

	struct MenuGuard(windows::Win32::UI::WindowsAndMessaging::HMENU);
	impl Drop for MenuGuard {
		fn drop(&mut self) {
			unsafe {
				let _ = windows::Win32::UI::WindowsAndMessaging::DestroyMenu(self.0);
			}
		}
	}

	fn canon(P: &Path) -> anyhow::Result<String> {
		Ok(std::fs::canonicalize(P)?.to_string_lossy().to_lowercase())
	}

	fn item_path(Item: &windows::Win32::UI::Shell::IShellItem) -> anyhow::Result<PathBuf> {

		use windows::Win32::System::Com::CoTaskMemFree;
		use windows::Win32::UI::Shell::SIGDN_FILESYSPATH;
		unsafe {
			let Raw = Item.GetDisplayName(SIGDN_FILESYSPATH)?;
			let s = Raw.to_string();
			CoTaskMemFree(Some(Raw.0 as *const _));
			Ok(PathBuf::from(s?))
		}

	}

	#[test]
	fn background_site_serves_folder_view_and_enforces_com_contract() {

		use windows::Win32::Foundation::{E_NOINTERFACE, E_NOTIMPL, E_POINTER, PROPERTYKEY, S_OK};
		use windows::Win32::System::Com::IServiceProvider;
		use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
		use windows::Win32::UI::Shell::{
			CM_ENUM_VISIBLE, IColumnManager, IFolderView, IFolderView2, IPersistIDList, IShellFolder, IShellItem, IShellItemArray, SHBindToObject,
			SHCreateItemFromIDList, SORTCOLUMN, SORT_DESCENDING,
			SVGIO_ALLVIEW, SVGIO_FLAG_VIEWORDER, SVGIO_SELECTION, _SVGIO,
		};
		use windows::core::PCWSTR;
		use windows::core::{GUID, IUnknown, Interface};

		let DirGuard = TempDirGuard::new("site");
		let Dir = DirGuard.0.clone();
		let (Tx, Rx) = std::sync::mpsc::channel();
		crate::sta::run(move |_| {
			let Res = (|| -> anyhow::Result<()> {
				let pidl = super::parse(&Dir)?;
				let Sf: IShellFolder = unsafe { SHBindToObject(None, pidl.0, None)? };
				let Item: IShellItem = unsafe { SHCreateItemFromIDList(pidl.0)? };
				let Name = crate::wide::wide("System.ItemNameDisplay");
				let mut Propkey = PROPERTYKEY::default();
				unsafe { PSGetPropertyKeyFromName(PCWSTR(Name.as_ptr()), &mut Propkey)? };
				let Sp: IServiceProvider = super::BackgroundSite { folder: Sf, folder_item: Item.clone(), selection_item: Item.clone(), sort: Some((Propkey, false)) }.into();

				let Fv: IFolderView = unsafe { Sp.QueryService(&IFolderView::IID)? };
				let Fv2: IFolderView2 = unsafe { Sp.QueryService(&IFolderView2::IID)? };
				anyhow::ensure!(unsafe { Fv2.GetSortColumnCount()? } == 1);
				let mut Column = SORTCOLUMN::default();
				anyhow::ensure!(unsafe { (Interface::vtable(&Fv2).GetSortColumns)(Fv2.as_raw(), &mut Column, 1) } == S_OK);
				anyhow::ensure!(Column.propkey == Propkey);
				anyhow::ensure!(Column.direction == SORT_DESCENDING);

				let mut Group = PROPERTYKEY::default();
				unsafe { Fv2.GetGroupBy(&mut Group, None)? };
				anyhow::ensure!(Group == PROPERTYKEY::default());
				let List: IPersistIDList = Fv.cast()?;
				let Shown = super::Pidl(unsafe { List.GetIDList()? });
				let Shown: IShellItem = unsafe { SHCreateItemFromIDList(Shown.0)? };
				anyhow::ensure!(canon(&item_path(&Shown)?)? == canon(&Dir)?);
				let Columns: IColumnManager = Fv.cast()?;
				anyhow::ensure!(unsafe { Columns.GetColumnCount(CM_ENUM_VISIBLE)? } == 1);
				let mut Keys = [PROPERTYKEY::default(); 1];
				unsafe { Columns.GetColumns(CM_ENUM_VISIBLE, &mut Keys)? };
				anyhow::ensure!(Keys[0] == Propkey);

				let Unk: IUnknown = unsafe { Sp.QueryService(&IFolderView::IID)? };
				anyhow::ensure!(Unk.cast::<IFolderView>().is_ok());

				let Bogus = GUID::from_u128(0x1111_2222_3333_4444_5555_6666_7777_8888);
				anyhow::ensure!(unsafe { Sp.QueryService::<IFolderView>(&Bogus) }.is_err_and(|e| e.code() == E_NOINTERFACE));
				let mut Raw: *mut core::ffi::c_void = std::ptr::null_mut();
				anyhow::ensure!(unsafe { (Interface::vtable(&Sp).QueryService)(Sp.as_raw(), &IFolderView::IID, &Bogus, &mut Raw) } == E_NOINTERFACE);
				anyhow::ensure!(Raw.is_null());
				anyhow::ensure!(unsafe { (Interface::vtable(&Sp).QueryService)(Sp.as_raw(), std::ptr::null(), &IFolderView::IID, &mut Raw) } == E_POINTER);

				let FolderItem: IShellItem = unsafe { Fv.GetFolder()? };
				anyhow::ensure!(canon(&item_path(&FolderItem)?)? == canon(&Dir)?);
				let _folder_sf: IShellFolder = unsafe { Fv.GetFolder()? };

				let Flags = _SVGIO(SVGIO_SELECTION.0 | SVGIO_FLAG_VIEWORDER.0);
				let Arr: IShellItemArray = unsafe { Fv.Items(Flags)? };
				anyhow::ensure!(unsafe { Arr.GetCount()? } == 1);
				let GotItem = unsafe { Arr.GetItemAt(0)? };
				anyhow::ensure!(canon(&item_path(&GotItem)?)? == canon(&Dir)?);

				anyhow::ensure!(unsafe { Fv.Items::<IShellItemArray>(SVGIO_ALLVIEW) }.is_err_and(|e| e.code() == E_NOTIMPL));
				anyhow::ensure!(unsafe { Fv.ItemCount(Flags) }.is_err_and(|e| e.code() == E_NOTIMPL));
				Ok(())
			})();
			let _ = Tx.send(Res.map_err(|e| format!("{e:#}")));
		});
		Rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap().unwrap();

	}

	#[test]
	fn background_menu_attaches_and_clears_site_without_touching_item_menus() {

		use windows::Win32::System::Com::IServiceProvider;
		use windows::Win32::System::Ole::IObjectWithSite;
		use windows::Win32::UI::Shell::{IFolderView, IShellItemArray, SVGIO_FLAG_VIEWORDER, SVGIO_SELECTION, _SVGIO};
		use windows::core::Interface;

		let DirGuard = TempDirGuard::new("attach");
		let Dir = DirGuard.0.clone();
		let File = Dir.join("sample.txt");
		std::fs::write(&File, b"ok").unwrap();

		let (Tx, Rx) = std::sync::mpsc::channel();
		crate::sta::run(move |Owner| {
			let Res = (|| -> anyhow::Result<()> {
				let (Cm, Site) = super::menu_for_background(Owner, &Dir)?;
				anyhow::ensure!(Site.is_some(), "menu_for_background should attach BackgroundSite");
				let Ows: IObjectWithSite = Cm.cast()?;
				let Sp: IServiceProvider = unsafe { Ows.GetSite()? };
				let Fv: IFolderView = unsafe { Sp.QueryService(&IFolderView::IID)? };
				let Arr: IShellItemArray = unsafe { Fv.Items(_SVGIO(SVGIO_SELECTION.0 | SVGIO_FLAG_VIEWORDER.0))? };
				anyhow::ensure!(canon(&item_path(&unsafe { Arr.GetItemAt(0)? })?)? == canon(&Dir)?);
				drop(Fv);
				drop(Sp);
				drop(Site);
				anyhow::ensure!(unsafe { Ows.GetSite::<IServiceProvider>() }.is_err(), "site should be cleared on drop");

				let (_, _, ItemsSite) = super::context_menu_for(Owner, &super::ShellTarget::Items(vec![File.clone()]))?;
				anyhow::ensure!(ItemsSite.is_none());
				let (_, _, OneSite) = super::context_menu_for(Owner, &super::ShellTarget::One(File))?;
				anyhow::ensure!(OneSite.is_none());

				let mut Ids = Vec::new();
				for _ in 0..=super::MAX_SESSIONS {
					let (Sid, _) = super::build(Owner, &super::ShellTarget::Background(Dir.clone()), false)?;
					Ids.push(Sid);
				}
				for Sid in Ids {
					super::release(Sid);
				}
				Ok(())
			})();
			let _ = Tx.send(Res.map_err(|e| format!("{e:#}")));
		});
		Rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap().unwrap();

	}

	#[test]
	#[ignore]
	fn subcommands_nested_shell_populates_and_invokes() {

		let Pid = std::process::id();
		let N = UNIQUE.fetch_add(1, Ordering::Relaxed);
		let Verb = format!("FoldwickTest837Build{Pid}_{N}");
		let Label = format!("WinTerminalTest837Build{Pid}_{N}");
		let Base = format!(r"Software\Classes\Directory\Background\shell\{Verb}");
		let _reg = RegTreeGuard(Base.clone());

		let DirGuard = TempDirGuard::new("build");
		let Dir = DirGuard.0.clone();
		let Script = Dir.join("record.ps1");
		std::fs::write(
			&Script,
			"param([string]$d)\r\n[IO.File]::WriteAllText((Join-Path $d 'invoked.txt'), $d, [Text.UTF8Encoding]::new($false))\r\n",
		)
		.unwrap();
		let Marker = Dir.join("invoked.txt");

		let RootKey = windows_registry::CURRENT_USER.create(&Base).unwrap();
		RootKey.set_string("MUIVerb", &Label).unwrap();
		RootKey.set_string("SubCommands", "").unwrap();
		let WriteCmd = format!(
			"powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File \"{}\" \"%V\"",
			Script.display()
		);
		for (Sub, Title, Cmd) in [
			("01_open", "Open Terminal", "cmd.exe /d /c exit 0"),
			("02_here", "Open Here", WriteCmd.as_str()),
			("03_admin", "Open As Admin", "cmd.exe /d /c exit 0"),
		] {
			let SubKey = windows_registry::CURRENT_USER.create(&format!(r"{Base}\shell\{Sub}")).unwrap();
			SubKey.set_string("MUIVerb", Title).unwrap();
			let CmdKey = windows_registry::CURRENT_USER.create(&format!(r"{Base}\shell\{Sub}\command")).unwrap();
			CmdKey.set_string("", Cmd).unwrap();
		}

		let DirForSta = Dir.clone();
		let LabelForSta = Label.clone();
		let (Tx, Rx) = std::sync::mpsc::channel();
		crate::sta::run(move |Owner| {
			let Res = (|| -> anyhow::Result<Vec<String>> {
				let (Session, Items) = super::build(Owner, &super::ShellTarget::Background(DirForSta), false)?;
				let mut Guard = SessionGuard(Some(Session));
				let Parent = Items
					.iter()
					.find(|It| It.label == LabelForSta)
					.ok_or_else(|| anyhow::anyhow!("cascading parent {LabelForSta:?} missing from background menu"))?;
				let Names: Vec<String> = Parent.children.iter().map(|c| c.label.clone()).collect();
				let HereId = Parent
					.children
					.iter()
					.find(|c| c.label == "Open Here")
					.map(|c| c.id)
					.ok_or_else(|| anyhow::anyhow!("child 'Open Here' missing"))?;
				super::invoke(Owner, Guard.take(), HereId, (0, 0))?;
				Ok(Names)
			})();
			let _ = Tx.send(Res.map_err(|e| format!("{e:#}")));
		});
		let ChildNames = Rx.recv().unwrap().unwrap();
		assert_eq!(ChildNames, vec!["Open Terminal", "Open Here", "Open As Admin"]);

		let Deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
		let Written = loop {
			if let Ok(Text) = std::fs::read_to_string(&Marker)
				&& !Text.trim().is_empty()
			{
				break Text;
			}
			if std::time::Instant::now() >= Deadline {
				panic!("invoked child command did not write {}", Marker.display());
			}
			std::thread::sleep(std::time::Duration::from_millis(50));
		};
		assert_eq!(canon(Path::new(Written.trim())).unwrap(), canon(&Dir).unwrap());

	}

	#[test]
	#[ignore]
	fn classic_initmenupopup_populates_subcommands_and_extended_key() {

		use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
		use windows::Win32::UI::Shell::{CMF_EXPLORE, CMF_EXTENDEDVERBS, CMF_NORMAL, IContextMenu2, IContextMenu3};
		use windows::Win32::UI::WindowsAndMessaging::{
			CreatePopupMenu, GetMenuItemCount, GetMenuItemInfoW, HMENU, MENUITEMINFOW, MIIM_STRING, MIIM_SUBMENU, WM_INITMENUPOPUP,
		};
		use windows::core::{Interface, PWSTR};

		let Pid = std::process::id();
		let N = UNIQUE.fetch_add(1, Ordering::Relaxed);
		let NestedVerb = format!("FoldwickTest837Classic{Pid}_{N}");
		let NestedLabel = format!("WinTerminalTest837Classic{Pid}_{N}");
		let NestedBase = format!(r"Software\Classes\Directory\Background\shell\{NestedVerb}");
		let _reg_nested = RegTreeGuard(NestedBase.clone());

		let K = windows_registry::CURRENT_USER.create(&NestedBase).unwrap();
		K.set_string("MUIVerb", &NestedLabel).unwrap();
		K.set_string("SubCommands", "").unwrap();
		let Sk = windows_registry::CURRENT_USER.create(&format!(r"{NestedBase}\shell\01_one")).unwrap();
		Sk.set_string("MUIVerb", "Classic Child One").unwrap();
		windows_registry::CURRENT_USER.create(&format!(r"{NestedBase}\shell\01_one\command")).unwrap().set_string("", "cmd.exe /d /c exit 0").unwrap();

		let ExtVerb = format!("FoldwickTest837Ext{Pid}_{N}");
		let ExtLabel = format!("WinTerminalTest837Ext{Pid}_{N}");
		let ExtBase = format!(r"Software\Classes\Directory\Background\shell\{ExtVerb}");
		let ExtTarget = format!("FoldwickTest837SubTarget{Pid}_{N}");
		let ExtTargetPath = format!(r"Software\Classes\{ExtTarget}");
		let _reg_ext = RegTreeGuard(ExtBase.clone());
		let _reg_target = RegTreeGuard(ExtTargetPath.clone());

		let Ek = windows_registry::CURRENT_USER.create(&ExtBase).unwrap();
		Ek.set_string("MUIVerb", &ExtLabel).unwrap();
		Ek.set_string("ExtendedSubCommandsKey", &ExtTarget).unwrap();
		let Esk = windows_registry::CURRENT_USER.create(&format!(r"{ExtTargetPath}\shell\01_ext")).unwrap();
		Esk.set_string("MUIVerb", "Extended Child One").unwrap();
		windows_registry::CURRENT_USER.create(&format!(r"{ExtTargetPath}\shell\01_ext\command")).unwrap().set_string("", "cmd.exe /d /c exit 0").unwrap();

		let DirGuard = TempDirGuard::new("classic");
		let Dir = DirGuard.0.clone();

		let (Nl, El) = (NestedLabel.clone(), ExtLabel.clone());
		let (Tx, Rx) = std::sync::mpsc::channel();
		crate::sta::run(move |Owner| {
			let Res = (|| -> anyhow::Result<(Vec<String>, Vec<String>)> {
				let (Cm, _site) = super::menu_for_background(Owner, &Dir)?;
				unsafe {
					let Hmenu = MenuGuard(CreatePopupMenu()?);
					Cm.QueryContextMenu(Hmenu.0, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXPLORE | CMF_EXTENDEDVERBS).ok()?;
					let Cm3: Option<IContextMenu3> = Cm.cast().ok();
					let Cm2: Option<IContextMenu2> = Cm.cast().ok();
					let ReadSub = |Sub: HMENU| -> Vec<String> {
						let mut Out = Vec::new();
						let N = GetMenuItemCount(Some(Sub)).max(0);
						for J in 0..N {
							let mut Buf = [0u16; 256];
							let mut Mii = MENUITEMINFOW {
								cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
								fMask: MIIM_STRING,
								dwTypeData: PWSTR(Buf.as_mut_ptr()),
								cch: 255,
								..Default::default()
							};
							if GetMenuItemInfoW(Sub, J as u32, true, &mut Mii).is_ok() {
								Out.push(String::from_utf16_lossy(&Buf[..(Mii.cch as usize).min(Buf.len())]));
							}
						}
						Out
					};
					let mut NestedChildren = Vec::new();
					let mut ExtChildren = Vec::new();
					let N = GetMenuItemCount(Some(Hmenu.0)).max(0);
					for I in 0..N {
						let mut Buf = [0u16; 256];
						let mut Mii = MENUITEMINFOW {
							cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
							fMask: MIIM_STRING | MIIM_SUBMENU,
							dwTypeData: PWSTR(Buf.as_mut_ptr()),
							cch: 255,
							..Default::default()
						};
						if GetMenuItemInfoW(Hmenu.0, I as u32, true, &mut Mii).is_err() || Mii.hSubMenu.is_invalid() {
							continue;
						}
						let Text = String::from_utf16_lossy(&Buf[..(Mii.cch as usize).min(Buf.len())]);
						if Text == Nl || Text == El {
							let (Wp, Lp) = (WPARAM(Mii.hSubMenu.0 as usize), LPARAM(I as isize));
							if let Some(C3) = &Cm3 {
								let mut R = LRESULT(0);
								let _ = C3.HandleMenuMsg2(WM_INITMENUPOPUP, Wp, Lp, Some(&mut R));
							} else if let Some(C2) = &Cm2 {
								let _ = C2.HandleMenuMsg(WM_INITMENUPOPUP, Wp, Lp);
							}
							let Got = ReadSub(Mii.hSubMenu);
							if Text == Nl {
								NestedChildren = Got;
							} else {
								ExtChildren = Got;
							}
						}
					}
					Ok((NestedChildren, ExtChildren))
				}
			})();
			let _ = Tx.send(Res.map_err(|e| format!("{e:#}")));
		});
		let (NestedChildren, ExtChildren) = Rx.recv().unwrap().unwrap();
		assert_eq!(NestedChildren, vec!["Classic Child One"]);
		assert_eq!(ExtChildren, vec!["Extended Child One"]);

	}

	#[test]
	fn a_single_selected_folder_is_the_commands_working_directory() {

		use super::{ShellTarget, working_dir};
		let DirGuard = TempDirGuard::new("working-dir");
		let Parent = DirGuard.0.join("parent");
		let Folder = Parent.join("my app");
		let Other = Parent.join("other");
		let File = Parent.join("notes.txt");
		for D in [&Folder, &Other] {
			std::fs::create_dir_all(D).unwrap();
		}
		std::fs::write(&File, b"x").unwrap();
		assert_eq!(working_dir(&ShellTarget::Items(vec![Folder.clone()])), Some(Folder.clone()), "a single folder is its own");
		assert_eq!(working_dir(&ShellTarget::One(Folder.clone())), Some(Folder.clone()), "a single folder is its own");
		assert_eq!(working_dir(&ShellTarget::Items(vec![File.clone()])), Some(Parent.clone()), "a file's folder holds it");
		assert_eq!(working_dir(&ShellTarget::One(File.clone())), Some(Parent.clone()), "a file's folder holds it");
		assert_eq!(working_dir(&ShellTarget::Items(vec![File.clone(), Folder.clone()])), Some(Parent.clone()), "several items keep the folder");
		assert_eq!(working_dir(&ShellTarget::Items(vec![Folder.clone(), Other])), Some(Parent.clone()), "several folders keep the folder");
		assert_eq!(working_dir(&ShellTarget::Background(Folder.clone())), Some(Folder.clone()), "the empty area is its folder");
		assert_eq!(working_dir(&ShellTarget::Items(Vec::new())), None);
		let Missing = Parent.join("gone");
		assert_eq!(working_dir(&ShellTarget::Items(vec![Missing.clone()])), None, "an unreadable item names no directory");
		assert_eq!(working_dir(&ShellTarget::One(Missing)), None, "an unreadable item names no directory");

	}

	#[test]
	#[ignore]
	fn a_folder_items_shell_verb_gets_the_selected_folder() {

		let Pid = std::process::id();
		let N = UNIQUE.fetch_add(1, Ordering::Relaxed);
		let Verb = format!("FoldwickTest4387{Pid}_{N}");
		let Label = format!("Foldwick 4387 test {Pid}_{N}");
		let Base = format!(r"Software\Classes\Directory\shell\{Verb}");
		let _reg = RegTreeGuard(Base.clone());

		let DirGuard = TempDirGuard::new("4387");
		let Parent = DirGuard.0.clone();
		let Selected = Parent.join("a fairly long folder name my app 子 dépôt");
		std::fs::create_dir_all(&Selected).unwrap();
		let Script = Parent.join("record.ps1");
		let Body = [
			"\u{feff}",
			concat!(
				"param([string]$v, [string]$one)\r\n",
				"$text = $v + \"`n\" + $one + \"`n\" + (Get-Location).Path\r\n",
				"[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'invoked.txt'), $text, [Text.UTF8Encoding]::new($false))\r\n",
			),
		]
		.concat();
		std::fs::write(&Script, Body).unwrap();
		let Marker = Parent.join("invoked.txt");
		let Cmd = format!(
			"powershell.exe -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File \"{}\" \"%V\" \"%1\"",
			Script.display()
		);
		let K = windows_registry::CURRENT_USER.create(&Base).unwrap();
		K.set_string("MUIVerb", &Label).unwrap();
		windows_registry::CURRENT_USER.create(&format!(r"{Base}\command")).unwrap().set_string("", &Cmd).unwrap();

		let LabelForSta = Label.clone();
		let SelectedForSta = Selected.clone();
		let (Tx, Rx) = std::sync::mpsc::channel();
		crate::sta::run(move |Owner| {
			let Res = (|| -> anyhow::Result<()> {
				let (Session, Items) = super::build(Owner, &super::ShellTarget::Items(vec![SelectedForSta]), false)?;
				let mut Guard = SessionGuard(Some(Session));
				let Row = Items
					.iter()
					.find(|It| It.label == LabelForSta)
					.ok_or_else(|| anyhow::anyhow!("{LabelForSta:?} is not in the folder's menu: {:?}", Items.iter().map(|I| I.label.clone()).collect::<Vec<_>>()))?;
				anyhow::ensure!(Row.id != 0, "the test verb has no command id");
				let Id = Row.id;
				super::invoke(Owner, Guard.take(), Id, (0, 0))?;
				Ok(())
			})();
			let _ = Tx.send(Res.map_err(|e| format!("{e:#}")));
		});
		Rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap().unwrap();

		let Deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
		let Text = loop {
			if let Ok(Text) = std::fs::read_to_string(&Marker)
				&& Text.lines().count() >= 3
			{
				break Text;
			}
			if std::time::Instant::now() >= Deadline {
				panic!("the folder verb's command did not write {}", Marker.display());
			}
			std::thread::sleep(std::time::Duration::from_millis(50));
		};
		let Lines: Vec<&str> = Text.lines().collect();
		let Got = |I: usize| canon(Path::new(Lines[I].trim_end_matches(['\\', '/']))).unwrap();
		let Want = canon(&Selected).unwrap();
		assert_eq!(Got(0), Want, "%V is the selected folder; the command wrote {Text:?}");
		assert_eq!(Got(1), Want, "%1 is the selected folder; the command wrote {Text:?}");
		assert_eq!(Got(2), Want, "the command's working directory is the selected folder; the command wrote {Text:?}");

	}

	#[test]
	fn the_shells_new_text_document_reports_the_file_it_made() {

		use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
		use windows::Win32::UI::Shell::{CMF_NORMAL, IContextMenu3};
		use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemID, GetSubMenu, WM_INITMENUPOPUP};
		use windows::core::Interface;

		let DirGuard = TempDirGuard::new("newtxt");
		let Dir = DirGuard.0.clone();
		std::fs::write(Dir.join("New Text Document.txt"), b"").unwrap();
		let (Tx, Rx) = std::sync::mpsc::channel();
		crate::sta::run(move |Owner| {
			let Res = (|| -> anyhow::Result<Option<super::MenuOutcome>> {
				let (Cm, _site) = super::menu_for_background(Owner, &Dir)?;
				unsafe {
					let Hmenu = CreatePopupMenu()?;
					Cm.QueryContextMenu(Hmenu, 0, 1, 0x7FFF, CMF_NORMAL).ok()?;
					let Cm3: IContextMenu3 = Cm.cast()?;
					let mut Txt = None;
					for I in 0..GetMenuItemCount(Some(Hmenu)) {
						let Sub = GetSubMenu(Hmenu, I);
						if Sub.is_invalid() {
							continue;
						}
						let mut R = LRESULT(0);
						let _ = Cm3.HandleMenuMsg2(WM_INITMENUPOPUP, WPARAM(Sub.0 as usize), LPARAM(I as isize), Some(&mut R));
						for J in 0..GetMenuItemCount(Some(Sub)) {
							let Id = GetMenuItemID(Sub, J);
							if Id != u32::MAX && Id > 0 && super::verb_of(&Cm, (Id - 1) as usize) == ".txt" {
								Txt = Some(Id);
							}
						}
					}
					let Out = match Txt {
						Some(Id) => Some(super::invoke_offset(Owner, &Cm, Some(&Dir), &[], Id - 1, (0, 0), true)?),
						None => None,
					};
					let _ = DestroyMenu(Hmenu);
					Ok(Out)
				}
			})();
			let _ = Tx.send(Res.map_err(|e| format!("{e:#}")));
		});
		let Some(Outcome) = Rx.recv().unwrap().unwrap() else {
			eprintln!("this Windows has no New > Text Document: skipped");
			return;
		};
		let super::MenuOutcome::NewFile(Made) = Outcome else { panic!("{Outcome:?}") };
		assert!(Made.is_file(), "{}", Made.display());
		assert_eq!(Made.parent(), Some(DirGuard.0.as_path()));
		assert_ne!(Made.file_name().unwrap(), "New Text Document.txt", "the file that was there before is not the new one");
		assert!(Made.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt")));

	}

	#[test]
	fn windows_terminal_s_classic_verb_is_known() {

		assert!(super::is_windows_terminal_verb("{9F156763-7844-4DC4-B2B1-901F640F5155}"));
		assert!(super::is_windows_terminal_verb("{02db545a-3e20-46de-83a5-1329b1e88b6b}"));
		assert!(!super::is_windows_terminal_verb("open"));

	}
}

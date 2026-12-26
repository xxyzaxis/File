use std::path::{Path, PathBuf};

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, TRUE};
use windows::core::BOOL;
use windows::Win32::System::Com::{CoGetCallerTID, CoTaskMemFree, IDataObject};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetSystemMetrics, GetWindowThreadProcessId, IsWindowVisible, SM_SWAPBUTTON, SW_HIDE, ShowWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{ILFindLastID, SHCreateDataObject, SHDoDragDrop, SHParseDisplayName};
use windows::core::PCWSTR;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::fileops::Transfer;

pub(crate) struct Pidl(pub(crate) *mut ITEMIDLIST);
impl Drop for Pidl {
	fn drop(&mut self) {
		if !self.0.is_null() {
			unsafe { CoTaskMemFree(Some(self.0 as *const _)) }
		}
	}
}

pub(crate) fn parse(path: &Path) -> anyhow::Result<Pidl> {

	let W = crate::wide::shell_name(path);
	let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
	unsafe { SHParseDisplayName(PCWSTR(W.as_ptr()), None, &mut pidl, 0, None)? };
	Ok(Pidl(pidl))

}

pub fn data_object(Items: &[PathBuf]) -> anyhow::Result<IDataObject> {

	use windows::Win32::UI::Shell::{BHID_DataObject, ILCombine, IShellFolder, IShellItemArray, SHCreateShellItemArrayFromIDLists, SHGetDesktopFolder};
	anyhow::ensure!(!Items.is_empty(), "no items");
	let Parent = Items[0].parent().ok_or_else(|| anyhow::anyhow!("no parent"))?;
	if Items.iter().any(|P| P.parent() != Some(Parent)) {
		let Desktop = unsafe { SHGetDesktopFolder().ok() };
		let mut Parents: std::collections::HashMap<&Path, (Pidl, Option<IShellFolder>)> = std::collections::HashMap::new();
		let mut Kept: Vec<Pidl> = Vec::with_capacity(Items.len());
		for P in Items {
			let pidl = if let (Some(Dir), Some(Name)) = (P.parent(), P.file_name()) {
				let (ParentPidl, Sf) = match Parents.entry(Dir) {
					std::collections::hash_map::Entry::Occupied(E) => E.into_mut(),
					std::collections::hash_map::Entry::Vacant(E) => {
						let ParentPidl = parse(Dir)?;
						let Sf = Desktop.as_ref().and_then(|d| unsafe { d.BindToObject(ParentPidl.0, None) }.ok());
						E.insert((ParentPidl, Sf))
					}
				};
				if let Some(Child) = Sf.as_ref().and_then(|S| parse_child_pidl(S, Name)) {
					let Combined = unsafe { ILCombine(Some(ParentPidl.0), Some(Child.0)) };
					if !Combined.is_null() { Pidl(Combined) } else { parse(P)? }
				} else {
					parse(P)?
				}
			} else {
				parse(P)?
			};
			Kept.push(pidl);
		}
		let Pidls: Vec<*const ITEMIDLIST> = Kept.iter().map(|P| P.0 as *const _).collect();
		let Array: IShellItemArray = unsafe { SHCreateShellItemArrayFromIDLists(&Pidls)? };
		return Ok(unsafe { Array.BindToHandler(None, &BHID_DataObject)? });
	}
	let Folder = parse(Parent)?;
	let ShellFolder: Option<IShellFolder> = unsafe { SHGetDesktopFolder().and_then(|d| d.BindToObject(Folder.0, None)).ok() };
	let mut Kept: Vec<(Pidl, bool)> = Vec::with_capacity(Items.len());
	for P in Items {
		let ByName = ShellFolder.as_ref().zip(P.file_name()).and_then(|(Sf, Name)| parse_child_pidl(Sf, Name));
		Kept.push(match ByName {
			Some(c) => (c, true),
			None => (parse(P)?, false),
		});
	}
	let Children: Vec<*const ITEMIDLIST> = Kept.iter().map(|(P, Relative)| if *Relative { P.0 as *const _ } else { unsafe { ILFindLastID(P.0) as *const _ } }).collect();
	Ok(unsafe { SHCreateDataObject(Some(Folder.0), Some(&Children), None)? })

}

fn parse_child_pidl(Sf: &windows::Win32::UI::Shell::IShellFolder, Name: &std::ffi::OsStr) -> Option<Pidl> {

	let W: Vec<u16> = Name.to_string_lossy().encode_utf16().chain(Some(0)).collect();
	let mut Child: *mut ITEMIDLIST = std::ptr::null_mut();
	unsafe { Sf.ParseDisplayName(HWND::default(), None, PCWSTR(W.as_ptr()), None, &mut Child, std::ptr::null_mut()) }.ok()?;
	(!Child.is_null()).then_some(Pidl(Child))

}

pub fn drag_out(Owner: HWND, UiThread: u32, Items: &[PathBuf]) -> anyhow::Result<DROPEFFECT> {
	drag_out_allowing(Owner, UiThread, Items, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK)
}

pub fn drag_out_copy_only(Owner: HWND, UiThread: u32, Items: &[PathBuf]) -> anyhow::Result<DROPEFFECT> {

	mark_copy_only(Items, DRAG_LIMIT);
	let R = drag_out_allowing(Owner, UiThread, Items, DROPEFFECT_COPY | DROPEFFECT_LINK);
	mark_copy_only(Items, AFTER_DRAG);
	R

}

pub fn held_drag_button() -> Option<u16> {
	[VK_LBUTTON.0, VK_RBUTTON.0].into_iter().find(|&Key| drag_button_down(Key))
}

pub fn drag_button_down(Key: u16) -> bool {
	(unsafe { GetAsyncKeyState(Key as i32) } as u16 & 0x8000) != 0
}

pub fn drag_downloads(Owner: HWND, UiThread: u32, Items: &[PathBuf], Button: u16) -> anyhow::Result<DROPEFFECT> {

	let Data = data_object(Items)?;
	if !drag_button_down(Button) { return Ok(DROPEFFECT(0)); }
	mark_copy_only(Items, DRAG_LIMIT);
	let Result = drag_data(Owner, UiThread, Data, DROPEFFECT_COPY);
	mark_copy_only(Items, AFTER_DRAG);
	Result

}

pub fn drag_out_deferred(
	Owner: HWND,
	UiThread: u32,
	Members: Vec<PathBuf>,
	Ready: std::thread::JoinHandle<anyhow::Result<Vec<PathBuf>>>,
	Cancel: Arc<AtomicBool>,
) -> anyhow::Result<DROPEFFECT> {

	let Resolved = Arc::new(std::sync::OnceLock::new());
	let GaveMembers = Arc::new(AtomicBool::new(false));
	let Own = OwnWindow { thread: UiThread, members: Members.clone(), gave_members: GaveMembers.clone() };
	let Data = deferred_data_object(Ready, Resolved.clone(), Own);
	let R = drag_data(Owner, UiThread, Data, DROPEFFECT_COPY | DROPEFFECT_LINK);
	if let Some(Ok(Paths)) = Resolved.get() {
		mark_copy_only(Paths, AFTER_DRAG);
	} else if GaveMembers.load(Ordering::Relaxed) {
		mark_copy_only(&Members, AFTER_DRAG);
		Cancel.store(true, Ordering::Relaxed);
	}
	R

}

pub fn drag_out_large(Owner: HWND, UiThread: u32, Members: Vec<PathBuf>) -> anyhow::Result<DROPEFFECT> {

	let Windows = data_object(&Members).inspect_err(|E| log::info!("drag: Windows cannot read this archive, only our own windows take the drop: {E:#}")).ok();
	let GaveMembers = Arc::new(AtomicBool::new(false));
	let Own = OwnWindow { thread: UiThread, members: Members.clone(), gave_members: GaveMembers.clone() };
	let R = drag_data(Owner, UiThread, LargeDrop { own: Own, windows: Windows }.into(), DROPEFFECT_COPY | DROPEFFECT_LINK);
	if GaveMembers.load(Ordering::Relaxed) {
		mark_copy_only(&Members, AFTER_DRAG);
	}
	R

}

struct OwnWindow {
	thread: u32,
	members: Vec<PathBuf>,
	gave_members: Arc<AtomicBool>,
}

impl OwnWindow {
	fn asks(&self) -> bool {
		unsafe { GetCurrentThreadId() == self.thread || CoGetCallerTID().ok() == Some(self.thread) }
	}

	fn give(&self) -> &[PathBuf] {

		mark_copy_only(&self.members, DRAG_LIMIT);
		self.gave_members.store(true, Ordering::Relaxed);
		&self.members

	}
}

fn deferred_data_object(
	Ready: std::thread::JoinHandle<anyhow::Result<Vec<PathBuf>>>,
	Resolved: Arc<std::sync::OnceLock<Result<Vec<PathBuf>, String>>>,
	Own: OwnWindow,
) -> IDataObject {

	let PreferredFmt = unsafe {
		windows::Win32::System::DataExchange::RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect")) as u16
	};
	DeferredDrop {
		ready: Mutex::new(Some(Ready)),
		resolved: Resolved,
		preferred_fmt: PreferredFmt,
		own: Own,
	}
	.into()

}

#[windows::core::implement(windows::Win32::System::Com::IDataObject)]
struct DeferredDrop {
	ready: Mutex<Option<std::thread::JoinHandle<anyhow::Result<Vec<PathBuf>>>>>,
	resolved: Arc<std::sync::OnceLock<Result<Vec<PathBuf>, String>>>,
	preferred_fmt: u16,
	own: OwnWindow,
}

impl DeferredDrop {
	fn members_for_own_window(&self) -> Option<&[PathBuf]> {

		let Running = self.ready.lock().is_ok_and(|R| R.as_ref().is_some_and(|H| !H.is_finished()));
		(Running && self.own.asks()).then(|| self.own.give())

	}

	fn paths(&self) -> Result<&[PathBuf], &str> {

		let Res = self.resolved.get_or_init(|| {
			let Some(Handle) = self.ready.lock().ok().and_then(|mut G| G.take()) else {
				return Err("drag: extraction handle already taken".to_string());
			};
			match Handle.join() {
				Ok(Ok(Paths)) => {
					mark_copy_only(&Paths, DRAG_LIMIT);
					Ok(Paths)
				}
				Ok(Err(E)) => {
					log::warn!("drag: could not extract from the archive: {E:#}");
					Err(E.to_string())
				}
				Err(_) => {
					log::warn!("drag: archive extraction thread panicked");
					Err("extraction panicked".to_string())
				}
			}
		});
		match Res {
			Ok(Paths) => Ok(Paths.as_slice()),
			Err(E) => Err(E.as_str()),
		}

	}
}

fn hglobal_medium(Bytes: &[u8]) -> windows::core::Result<windows::Win32::System::Com::STGMEDIUM> {

	use std::mem::ManuallyDrop;
	use windows::Win32::System::Com::{STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL};
	use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
	unsafe {
		let H = GlobalAlloc(GMEM_MOVEABLE, Bytes.len())?;
		let P = GlobalLock(H) as *mut u8;
		std::ptr::copy_nonoverlapping(Bytes.as_ptr(), P, Bytes.len());
		let _ = GlobalUnlock(H);
		Ok(STGMEDIUM {
			tymed: TYMED_HGLOBAL.0 as u32,
			u: STGMEDIUM_0 { hGlobal: H },
			pUnkForRelease: ManuallyDrop::new(None),
		})
	}

}

fn hdrop_bytes(Paths: &[PathBuf]) -> Vec<u8> {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::UI::Shell::DROPFILES;
	let Header = DROPFILES {
		pFiles: std::mem::size_of::<DROPFILES>() as u32,
		pt: POINT::default(),
		fNC: false.into(),
		fWide: true.into(),
	};
	let mut Bytes = Vec::new();
	Bytes.extend_from_slice(unsafe {
		std::slice::from_raw_parts(&Header as *const _ as *const u8, std::mem::size_of::<DROPFILES>())
	});
	for P in Paths {
		for c in crate::wide::wide(P) {
			Bytes.extend_from_slice(&c.to_le_bytes());
		}
	}
	Bytes.extend_from_slice(&[0, 0]);
	Bytes

}

#[allow(non_snake_case)]
impl windows::Win32::System::Com::IDataObject_Impl for DeferredDrop_Impl {
	fn GetData(&self, F: *const windows::Win32::System::Com::FORMATETC) -> windows::core::Result<windows::Win32::System::Com::STGMEDIUM> {

		use windows::Win32::Foundation::{DV_E_FORMATETC, E_FAIL};
		use windows::Win32::System::Com::TYMED_HGLOBAL;
		use windows::Win32::System::Ole::CF_HDROP;
		let F = unsafe { &*F };
		if F.tymed & (TYMED_HGLOBAL.0 as u32) == 0 {
			return Err(DV_E_FORMATETC.into());
		}
		if F.cfFormat == self.preferred_fmt {
			return hglobal_medium(&DROPEFFECT_COPY.0.to_le_bytes());
		}
		if F.cfFormat == CF_HDROP.0 {
			if let Some(Members) = self.members_for_own_window() {
				return hglobal_medium(&hdrop_bytes(Members));
			}
			let Paths = self.paths().map_err(|_| windows::core::Error::from(E_FAIL))?;
			return hglobal_medium(&hdrop_bytes(Paths));
		}
		Err(DV_E_FORMATETC.into())

	}
	fn GetDataHere(&self, _: *const windows::Win32::System::Com::FORMATETC, _: *mut windows::Win32::System::Com::STGMEDIUM) -> windows::core::Result<()> {
		Err(windows::Win32::Foundation::E_NOTIMPL.into())
	}
	fn QueryGetData(&self, F: *const windows::Win32::System::Com::FORMATETC) -> windows::core::HRESULT {

		use windows::Win32::Foundation::{DV_E_FORMATETC, S_OK};
		use windows::Win32::System::Com::TYMED_HGLOBAL;
		use windows::Win32::System::Ole::CF_HDROP;
		let F = unsafe { &*F };
		if F.tymed & (TYMED_HGLOBAL.0 as u32) != 0 && (F.cfFormat == CF_HDROP.0 || F.cfFormat == self.preferred_fmt) {
			S_OK
		} else {
			DV_E_FORMATETC
		}

	}
	fn GetCanonicalFormatEtc(&self, _: *const windows::Win32::System::Com::FORMATETC, _: *mut windows::Win32::System::Com::FORMATETC) -> windows::core::HRESULT {
		windows::Win32::Foundation::E_NOTIMPL
	}
	fn SetData(&self, _: *const windows::Win32::System::Com::FORMATETC, _: *const windows::Win32::System::Com::STGMEDIUM, _: BOOL) -> windows::core::Result<()> {
		Err(windows::Win32::Foundation::E_NOTIMPL.into())
	}
	fn EnumFormatEtc(&self, Direction: u32) -> windows::core::Result<windows::Win32::System::Com::IEnumFORMATETC> {

		use windows::Win32::System::Com::{DATADIR_GET, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
		use windows::Win32::System::Ole::CF_HDROP;
		if Direction != DATADIR_GET.0 as u32 {
			return Err(windows::Win32::Foundation::E_NOTIMPL.into());
		}
		let Fmt = |Cf: u16| FORMATETC { cfFormat: Cf, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
		unsafe { windows::Win32::UI::Shell::SHCreateStdEnumFmtEtc(&[Fmt(CF_HDROP.0), Fmt(self.preferred_fmt)]) }

	}
	fn DAdvise(&self, _: *const windows::Win32::System::Com::FORMATETC, _: u32, _: windows::core::Ref<windows::Win32::System::Com::IAdviseSink>) -> windows::core::Result<u32> {
		Err(windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED.into())
	}
	fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
		Err(windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED.into())
	}
	fn EnumDAdvise(&self) -> windows::core::Result<windows::Win32::System::Com::IEnumSTATDATA> {
		Err(windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED.into())
	}
}

#[windows::core::implement(windows::Win32::System::Com::IDataObject)]
struct LargeDrop {
	own: OwnWindow,
	windows: Option<IDataObject>,
}

impl LargeDrop {
	fn for_own_window(&self, F: *const windows::Win32::System::Com::FORMATETC) -> bool {

		let F = unsafe { &*F };
		F.cfFormat == windows::Win32::System::Ole::CF_HDROP.0 && F.tymed & (windows::Win32::System::Com::TYMED_HGLOBAL.0 as u32) != 0 && self.own.asks()

	}
}

#[allow(non_snake_case)]
impl windows::Win32::System::Com::IDataObject_Impl for LargeDrop_Impl {
	fn GetData(&self, F: *const windows::Win32::System::Com::FORMATETC) -> windows::core::Result<windows::Win32::System::Com::STGMEDIUM> {

		if self.for_own_window(F) {
			return hglobal_medium(&hdrop_bytes(self.own.give()));
		}
		let Windows = self.windows.as_ref().ok_or(windows::Win32::Foundation::DV_E_FORMATETC)?;
		unsafe { Windows.GetData(F) }

	}
	fn GetDataHere(&self, F: *const windows::Win32::System::Com::FORMATETC, M: *mut windows::Win32::System::Com::STGMEDIUM) -> windows::core::Result<()> {

		let Windows = self.windows.as_ref().ok_or(windows::Win32::Foundation::DV_E_FORMATETC)?;
		unsafe { Windows.GetDataHere(F, M) }

	}
	fn QueryGetData(&self, F: *const windows::Win32::System::Com::FORMATETC) -> windows::core::HRESULT {

		if self.for_own_window(F) {
			return windows::Win32::Foundation::S_OK;
		}
		self.windows.as_ref().map_or(windows::Win32::Foundation::DV_E_FORMATETC, |W| unsafe { W.QueryGetData(F) })

	}
	fn GetCanonicalFormatEtc(&self, F: *const windows::Win32::System::Com::FORMATETC, Out: *mut windows::Win32::System::Com::FORMATETC) -> windows::core::HRESULT {
		self.windows.as_ref().map_or(windows::Win32::Foundation::E_NOTIMPL, |W| unsafe { W.GetCanonicalFormatEtc(F, Out) })
	}
	fn SetData(&self, F: *const windows::Win32::System::Com::FORMATETC, M: *const windows::Win32::System::Com::STGMEDIUM, Release: BOOL) -> windows::core::Result<()> {

		let Windows = self.windows.as_ref().ok_or(windows::Win32::Foundation::E_NOTIMPL)?;
		unsafe { Windows.SetData(F, M, Release.as_bool()) }

	}
	fn EnumFormatEtc(&self, Direction: u32) -> windows::core::Result<windows::Win32::System::Com::IEnumFORMATETC> {

		let Windows = self.windows.as_ref().ok_or(windows::Win32::Foundation::E_NOTIMPL)?;
		unsafe { Windows.EnumFormatEtc(Direction) }

	}
	fn DAdvise(&self, _: *const windows::Win32::System::Com::FORMATETC, _: u32, _: windows::core::Ref<windows::Win32::System::Com::IAdviseSink>) -> windows::core::Result<u32> {
		Err(windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED.into())
	}
	fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
		Err(windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED.into())
	}
	fn EnumDAdvise(&self) -> windows::core::Result<windows::Win32::System::Com::IEnumSTATDATA> {
		Err(windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED.into())
	}
}

const DRAG_LIMIT: Duration = Duration::from_secs(600);
const AFTER_DRAG: Duration = Duration::from_secs(5);

static COPY_ONLY: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

fn key(P: &Path) -> String {
	P.to_string_lossy().to_lowercase()
}

pub fn mark_copy_only(Items: &[PathBuf], ForHowLong: Duration) {

	let Now = Instant::now();
	let Ok(mut Marks) = COPY_ONLY.lock() else { return };
	Marks.retain(|(_, Until)| *Until > Now);
	for P in Items {
		let K = key(P);
		Marks.retain(|(M, _)| *M != K);
		Marks.push((K, Now + ForHowLong));
	}

}

fn copy_only_at(Sources: &[PathBuf], Now: Instant) -> bool {

	let Ok(Marks) = COPY_ONLY.lock() else { return false };
	!Sources.is_empty() && Sources.iter().all(|S| Marks.iter().any(|(M, Until)| *Until > Now && *M == key(S)))

}

fn drag_out_allowing(Owner: HWND, UiThread: u32, Items: &[PathBuf], Allowed: DROPEFFECT) -> anyhow::Result<DROPEFFECT> {
	drag_data(Owner, UiThread, data_object(Items)?, Allowed)
}

pub(crate) fn drag_data(Owner: HWND, UiThread: u32, Data: IDataObject, Allowed: DROPEFFECT) -> anyhow::Result<DROPEFFECT> {

	let Waited = asked_ms_ago();
	unsafe {
		let Down = |Vk: i32| (GetAsyncKeyState(Vk) as u16 & 0x8000) != 0;
		if !Down(VK_LBUTTON.0 as i32) && !Down(VK_RBUTTON.0 as i32) {
			log::warn!("drag: not begun, the button was up again {} after the drag was asked for", ms(Waited));
			return Ok(DROPEFFECT(0));
		}
		if Waited.is_some_and(|W| W >= 200) {
			log::warn!("drag: begins {} after it was asked for", ms(Waited));
		}
		let Me = GetCurrentThreadId();
		let Attached = UiThread != 0 && AttachThreadInput(Me, UiThread, true).as_bool();
		buttons_into_key_state();
		let Serial = DRAGS.fetch_add(1, Ordering::SeqCst) + 1;
		DRAGGING.store(true, Ordering::SeqCst);
		let _taskbar_hover = TaskbarHoverGuard::start();
		let Began = Instant::now();
		let R = SHDoDragDrop(Some(Owner), &Data, None, Allowed);
		drop(_taskbar_hover);
		let Took = Began.elapsed().as_millis();
		if Took < 60 {
			log::warn!("drag: Windows ended it after {Took} ms ({R:?}); the thread's input was {}", if Attached { "joined to the window's" } else { "NOT joined to the window's" });
		}
		if let Ok(Effect) = &R {
			front_to_drop_target(*Effect);
		}
		if Attached {
			let _ = AttachThreadInput(Me, UiThread, false);
		}
		DRAGGING.store(false, Ordering::SeqCst);
		put_away_drag_images(Serial);
		Ok(R?)
	}

}

static SAID_KEY_STATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn buttons_into_key_state() {

	use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardState, SetKeyboardState, VK_CONTROL, VK_MENU, VK_SHIFT};
	let mut State = [0u8; 256];
	unsafe {
		if GetKeyboardState(&mut State).is_err() {
			return;
		}
		let Swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
		for Vk in [VK_LBUTTON.0, VK_RBUTTON.0, VK_CONTROL.0, VK_SHIFT.0, VK_MENU.0] {
			let Held = (GetAsyncKeyState(physical_button(Vk, Swapped) as i32) as u16 & 0x8000) != 0;
			let Was = State[Vk as usize] & 0x80 != 0;
			if Held != Was && !SAID_KEY_STATE.swap(true, Ordering::Relaxed) {
				log::warn!("drag: the key state of the drag's thread had key {Vk:#04x} {} while it is {} (written back; said once a run)", if Was { "down" } else { "up" }, if Held { "down" } else { "up" });
			}
			State[Vk as usize] = (State[Vk as usize] & !0x80) | if Held { 0x80 } else { 0 };
		}
		let _ = SetKeyboardState(&State);
	}

}

fn physical_button(Vk: u16, Swapped: bool) -> u16 {
	match Vk {
		_ if !Swapped => Vk,
		V if V == VK_LBUTTON.0 => VK_RBUTTON.0,
		V if V == VK_RBUTTON.0 => VK_LBUTTON.0,
		_ => Vk,
	}
}

static ASKED: Mutex<Option<Instant>> = Mutex::new(None);

pub fn drag_asked() {

	if DRAGGING.load(Ordering::SeqCst) {
		log::warn!("drag: asked for while the drag before it has not ended: it waits for that one");
	}
	*ASKED.lock().unwrap_or_else(|P| P.into_inner()) = Some(Instant::now());

}

fn asked_ms_ago() -> Option<u128> {
	ASKED.lock().unwrap_or_else(|P| P.into_inner()).take().map(|T| T.elapsed().as_millis())
}

fn ms(Waited: Option<u128>) -> String {
	Waited.map_or_else(|| "an unknown time".to_string(), |W| format!("{W} ms"))
}

static DRAGS: AtomicU32 = AtomicU32::new(0);
static DRAGGING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn our_drag_running() -> bool {
	DRAGGING.load(Ordering::SeqCst)
}

pub fn sweep_drag_images() {
	if !DRAGGING.load(Ordering::SeqCst) {
		let N = hide_drag_images();
		if N > 0 {
			log::info!("dnd: hid {N} drag picture(s) left on the screen after a drag");
		}
	}
}

fn put_away_drag_images(Serial: u32) {

	hide_drag_images();
	std::thread::spawn(move || {
		for Wait in [600u64, 1400, 3000] {
			std::thread::sleep(Duration::from_millis(Wait));
			if DRAGS.load(Ordering::SeqCst) != Serial || DRAGGING.load(Ordering::SeqCst) {
				return;
			}
			let N = hide_drag_images();
			if N > 0 {
				log::info!("dnd: hid {N} drag picture(s) still on the screen {Wait} ms into the clean-up");
			}
		}
	});

}

static SAID_FRONT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn hands_foreground(Effect: u32, TargetPid: u32, Me: u32, Class: &str) -> bool {

	const SHELL: [&str; 4] = ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];
	Effect != 0 && TargetPid != 0 && TargetPid != Me && !SHELL.iter().any(|c| c.eq_ignore_ascii_case(Class))

}

fn is_taskbar_target_meta(RootClass: &str, Pid: u32, TaskbarPid: u32, MyPid: u32) -> bool {

	if Pid == 0 || Pid == MyPid {
		return false;
	}
	const TASKBAR_CLASSES: [&str; 3] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd", "TaskListThumbnailWnd"];
	if TASKBAR_CLASSES.iter().any(|c| c.eq_ignore_ascii_case(RootClass)) {
		return true;
	}
	TaskbarPid != 0
		&& Pid == TaskbarPid
		&& (RootClass.eq_ignore_ascii_case("Xaml_WindowedPopupClass") || RootClass.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow"))

}

fn explorer_taskbar_pid(MyPid: u32) -> u32 {

	struct Search {
		my_pid: u32,
		found: u32,
	}
	unsafe extern "system" fn each(Hwnd: HWND, Lp: LPARAM) -> BOOL {
		unsafe {
			let S = &mut *(Lp.0 as *mut Search);
			if class_of(Hwnd).eq_ignore_ascii_case("Shell_TrayWnd") {
				let mut Pid = 0u32;
				GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
				if Pid != 0 && Pid != S.my_pid {
					S.found = Pid;
					return BOOL(0);
				}
			}
			TRUE
		}
	}
	let mut Search = Search { my_pid: MyPid, found: 0 };
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Search as *mut Search as isize));
	}
	Search.found

}

fn is_taskbar_hwnd(Hwnd: HWND, TaskbarPid: u32, MyPid: u32) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor};
	if Hwnd.is_invalid() {
		return false;
	}
	let Root = unsafe { GetAncestor(Hwnd, GA_ROOT) };
	let Target = if Root.is_invalid() { Hwnd } else { Root };
	let mut Pid = 0u32;
	unsafe {
		GetWindowThreadProcessId(Target, Some(&mut Pid));
	}
	is_taskbar_target_meta(&class_of(Target), Pid, TaskbarPid, MyPid)

}

struct TaskbarHoverGuard {
	stop: Arc<(Mutex<bool>, std::sync::Condvar)>,
	handle: Option<std::thread::JoinHandle<()>>,
}

impl TaskbarHoverGuard {
	const POLL: Duration = Duration::from_millis(50);

	fn start() -> Self {

		let Stop = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
		let MyPid = unsafe { GetCurrentProcessId() };
		let TaskbarPid = explorer_taskbar_pid(MyPid);
		let Signal = Stop.clone();
		let Handle = std::thread::Builder::new()
			.name("fw-drag-taskbar".into())
			.spawn(move || Self::run(Signal, TaskbarPid, MyPid))
			.ok();
		Self { stop: Stop, handle: Handle }

	}

	fn run(Signal: Arc<(Mutex<bool>, std::sync::Condvar)>, TaskbarPid: u32, MyPid: u32) {

		use windows::Win32::Foundation::POINT;
		use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, GetCursorPos};
		let (Lock, Cvar) = &*Signal;
		let mut Stopped = match Lock.lock() {
			Ok(G) => G,
			Err(E) => E.into_inner(),
		};
		while !*Stopped {
			let (Next, _) = match Cvar.wait_timeout(Stopped, Self::POLL) {
				Ok(R) => R,
				Err(E) => E.into_inner(),
			};
			Stopped = Next;
			if *Stopped {
				break;
			}
			let mut At = POINT::default();
			if unsafe { GetCursorPos(&mut At) }.is_ok() {
				let Hit = top_window_at(At);
				if !Hit.is_invalid() && is_taskbar_hwnd(Hit, TaskbarPid, MyPid) {
					unsafe {
						let _ = AllowSetForegroundWindow(ASFW_ANY);
					}
				}
			}
		}

	}
}

impl Drop for TaskbarHoverGuard {
	fn drop(&mut self) {

		let (Lock, Cvar) = &*self.stop;
		if let Ok(mut Stopped) = Lock.lock() {
			*Stopped = true;
			Cvar.notify_all();
		}
		if let Some(Handle) = self.handle.take() {
			let _ = Handle.join();
		}

	}
}

fn top_window_at(At: windows::Win32::Foundation::POINT) -> HWND {

	use windows::Win32::Foundation::{POINT, RECT};
	use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, IsIconic, WS_EX_TRANSPARENT};
	struct Hit {
		at: POINT,
		found: HWND,
	}
	unsafe extern "system" fn each(Hwnd: HWND, Lp: LPARAM) -> BOOL {
		unsafe {
			let Hit = &mut *(Lp.0 as *mut Hit);
			if !IsWindowVisible(Hwnd).as_bool() || IsIconic(Hwnd).as_bool() || crate::tasklist::cloaked(Hwnd) {
				return TRUE;
			}
			if GetWindowLongPtrW(Hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0 != 0 {
				return TRUE;
			}
			let mut R = RECT::default();
			if GetWindowRect(Hwnd, &mut R).is_err() || Hit.at.x < R.left || Hit.at.x >= R.right || Hit.at.y < R.top || Hit.at.y >= R.bottom {
				return TRUE;
			}
			if class_of(Hwnd) == "SysDragImage" {
				return TRUE;
			}
			Hit.found = Hwnd;
			BOOL(0)
		}
	}
	let mut Hit = Hit { at: At, found: HWND::default() };
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Hit as *mut Hit as isize));
	}
	Hit.found

}

fn front_to_drop_target(Effect: DROPEFFECT) {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, SetForegroundWindow};
	unsafe {
		let mut At = POINT::default();
		if GetCursorPos(&mut At).is_err() {
			return;
		}
		let Found = top_window_at(At);
		if Found.is_invalid() {
			return;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Found, Some(&mut Pid));
		if !hands_foreground(Effect.0, Pid, GetCurrentProcessId(), &class_of(Found)) {
			return;
		}
		let Fg = GetForegroundWindow();
		let mut FgPid = 0u32;
		GetWindowThreadProcessId(Fg, Some(&mut FgPid));
		if FgPid == Pid {
			return;
		}
		let IsOk = SetForegroundWindow(Found).as_bool();
		if !SAID_FRONT.swap(true, Ordering::Relaxed) {
			log::warn!("drag: the window dropped on did not come forward by itself; brought forward: {IsOk} (said once a run)");
		}
	}

}

fn class_of(Hwnd: HWND) -> String {

	let mut Buf = [0u16; 64];
	let N = unsafe { GetClassNameW(Hwnd, &mut Buf) }.max(0) as usize;
	String::from_utf16_lossy(&Buf[..N])

}

pub fn hide_drag_images() -> usize {

	unsafe extern "system" fn each(Hwnd: HWND, Lp: LPARAM) -> BOOL {

		unsafe {
			let mut Pid = 0u32;
			GetWindowThreadProcessId(Hwnd, Some(&mut Pid));
			if Pid == GetCurrentProcessId() && IsWindowVisible(Hwnd).as_bool() {
				let mut Buf = [0u16; 32];
				let N = GetClassNameW(Hwnd, &mut Buf) as usize;
				if String::from_utf16_lossy(&Buf[..N]) == "SysDragImage" {
					let _ = ShowWindow(Hwnd, SW_HIDE);
					*(Lp.0 as *mut usize) += 1;
				}
			}
		}
		TRUE

	}
	let mut Hidden = 0usize;
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Hidden as *mut usize as isize));
	}
	Hidden

}

static PLAIN_DRAG: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_plain_drag(Kind: u8) {
	PLAIN_DRAG.store(Kind.min(2), std::sync::atomic::Ordering::Relaxed);
}

pub fn default_transfer(Sources: &[PathBuf], DestDir: &Path, Ctrl: bool, Shift: bool) -> Transfer {
	transfer_with(Sources, DestDir, Ctrl, Shift, PLAIN_DRAG.load(std::sync::atomic::Ordering::Relaxed))
}

fn transfer_with(Sources: &[PathBuf], DestDir: &Path, Ctrl: bool, Shift: bool, Plain: u8) -> Transfer {

	if copy_only_at(Sources, Instant::now()) {
		return Transfer::Copy;
	}
	if Ctrl {
		return Transfer::Copy;
	}
	if Shift {
		return Transfer::Move;
	}
	match Plain {
		1 => return Transfer::Move,
		2 => return Transfer::Copy,
		_ => {}
	}
	let Vol = |P: &Path| P.components().next().map(|c| c.as_os_str().to_string_lossy().to_lowercase());
	match Sources.first() {
		Some(S) if Vol(S) == Vol(DestDir) => Transfer::Move,
		_ => Transfer::Copy,
	}

}

pub fn is_invalid_drop(Sources: &[PathBuf], DestDir: &Path) -> bool {
	is_invalid_drop_as(Sources, DestDir, Transfer::Move)
}

pub fn is_invalid_drop_as(Sources: &[PathBuf], DestDir: &Path, Kind: Transfer) -> bool {
	Sources.iter().any(|S| DestDir == S || DestDir.starts_with(S))
		|| (Kind == Transfer::Move && Sources.iter().all(|S| S.parent() == Some(DestDir)))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_taken_drop_on_another_program_brings_it_forward() {

		assert!(hands_foreground(DROPEFFECT_COPY.0, 42, 7, "Chrome_WidgetWin_1"));
		assert!(!hands_foreground(0, 42, 7, "Chrome_WidgetWin_1"), "refused or cancelled drop");
		assert!(!hands_foreground(DROPEFFECT_MOVE.0, 7, 7, "GPUI::Window"), "our own window");
		assert!(!hands_foreground(DROPEFFECT_COPY.0, 0, 7, "X"), "unknown process");
		for Shell in ["Progman", "WorkerW", "Shell_TrayWnd", "shell_secondarytraywnd"] {
			assert!(!hands_foreground(DROPEFFECT_COPY.0, 42, 7, Shell), "{Shell}");
		}

	}

	#[test]
	fn taskbar_target_detection_matches_taskbar_and_thumbnails_only() {

		let (Explorer, Me, Other) = (100, 7, 200);
		for Cls in ["Shell_TrayWnd", "shell_secondarytraywnd", "TaskListThumbnailWnd"] {
			assert!(is_taskbar_target_meta(Cls, Explorer, Explorer, Me), "{Cls}");
			assert!(!is_taskbar_target_meta(Cls, Me, Explorer, Me), "own {Cls} ignored");
		}
		assert!(is_taskbar_target_meta("Xaml_WindowedPopupClass", Explorer, Explorer, Me));
		assert!(is_taskbar_target_meta("Windows.UI.Core.CoreWindow", Explorer, Explorer, Me));
		assert!(!is_taskbar_target_meta("Xaml_WindowedPopupClass", Other, Explorer, Me), "non-taskbar XAML popup ignored");
		assert!(!is_taskbar_target_meta("CabinetWClass", Explorer, Explorer, Me), "Explorer folder window is not taskbar");
		assert!(!is_taskbar_target_meta("Progman", Explorer, Explorer, Me), "Desktop is not taskbar");
		assert!(!is_taskbar_target_meta("WorkerW", Explorer, Explorer, Me), "WorkerW is not taskbar");
		assert!(!is_taskbar_target_meta("Shell_TrayWnd", 0, Explorer, Me), "zero PID ignored");

	}

	#[test]
	fn taskbar_hover_guard_stops_and_joins_promptly() {

		let Began = Instant::now();
		let Guard = TaskbarHoverGuard::start();
		drop(Guard);
		assert!(Began.elapsed() < Duration::from_secs(1), "guard should stop promptly when dropped");

	}

	#[test]
	fn transfer_rules() {

		let Src = vec![PathBuf::from(r"C:\a\x.txt")];
		assert_eq!(default_transfer(&Src, Path::new(r"C:\b"), false, false), Transfer::Move);
		assert_eq!(default_transfer(&Src, Path::new(r"D:\b"), false, false), Transfer::Copy);
		assert_eq!(default_transfer(&Src, Path::new(r"D:\b"), false, true), Transfer::Move);
		assert_eq!(default_transfer(&Src, Path::new(r"C:\b"), true, false), Transfer::Copy);
		assert_eq!(transfer_with(&Src, Path::new(r"C:"), false, false, 2), Transfer::Copy);
		assert_eq!(transfer_with(&Src, Path::new(r"C:"), false, true, 2), Transfer::Move);
		assert_eq!(transfer_with(&Src, Path::new(r"D:"), false, false, 1), Transfer::Move);
		assert_eq!(transfer_with(&Src, Path::new(r"D:"), true, false, 1), Transfer::Copy);
		assert_eq!(transfer_with(&Src, Path::new(r"D:"), false, false, 0), Transfer::Copy);
		assert!(is_invalid_drop(&Src, Path::new(r"C:\a")));
		assert!(is_invalid_drop(&[PathBuf::from(r"C:\a")], Path::new(r"C:\a\sub")));
		assert!(!is_invalid_drop(&Src, Path::new(r"C:\b")));
		assert!(!is_invalid_drop_as(&Src, Path::new(r"C:\a"), Transfer::Copy));
		assert!(is_invalid_drop_as(&[PathBuf::from(r"C:\a")], Path::new(r"C:\a"), Transfer::Copy));
		assert!(is_invalid_drop_as(&[PathBuf::from(r"C:\a")], Path::new(r"C:\a\sub"), Transfer::Copy));

	}

	#[test]
	fn with_the_buttons_swapped_the_held_primary_button_is_read_from_the_right_one() {

		let (L, R, Ctrl) = (VK_LBUTTON.0, VK_RBUTTON.0, windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL.0);
		assert_eq!(physical_button(L, false), L);
		assert_eq!(physical_button(R, false), R);
		assert_eq!(physical_button(L, true), R);
		assert_eq!(physical_button(R, true), L);
		assert_eq!(physical_button(Ctrl, true), Ctrl, "keys are not swapped");

	}

	#[test]
	fn a_file_dragged_copy_only_is_copied_by_our_own_windows_even_on_the_same_drive() {

		let Mine = PathBuf::from("C:/fw-copy-only-test/mine.txt");
		let Other = PathBuf::from("C:/fw-copy-only-test/other.txt");
		let One = |P: &PathBuf, Shift: bool| default_transfer(std::slice::from_ref(P), Path::new("C:/fw-copy-only-dest"), false, Shift);
		assert_eq!(One(&Mine, false), Transfer::Move);
		mark_copy_only(std::slice::from_ref(&Mine), Duration::from_secs(60));
		assert_eq!(One(&Mine, false), Transfer::Copy);
		assert_eq!(One(&Mine, true), Transfer::Copy, "Shift does not move it");
		assert_eq!(default_transfer(&[PathBuf::from("c:/FW-COPY-ONLY-TEST/MINE.TXT")], Path::new("C:/fw-copy-only-dest"), false, false), Transfer::Copy, "case does not matter");
		assert_eq!(One(&Other, false), Transfer::Move);
		assert_eq!(default_transfer(&[Mine.clone(), Other], Path::new("C:/fw-copy-only-dest"), false, false), Transfer::Move);
		assert!(copy_only_at(std::slice::from_ref(&Mine), Instant::now()));
		assert!(!copy_only_at(std::slice::from_ref(&Mine), Instant::now() + Duration::from_secs(61)));
		mark_copy_only(std::slice::from_ref(&Mine), Duration::ZERO);
		assert_eq!(One(&Mine, false), Transfer::Move);

	}

	#[test]
	fn a_drag_picture_left_on_the_screen_is_hidden_and_other_windows_are_not() {

		use windows::Win32::System::LibraryLoader::GetModuleHandleW;
		use windows::Win32::UI::WindowsAndMessaging::*;
		use windows::core::{PCWSTR, w};
		unsafe extern "system" fn proc_(H: HWND, M: u32, Wp: windows::Win32::Foundation::WPARAM, Lp: LPARAM) -> windows::Win32::Foundation::LRESULT {
			unsafe { DefWindowProcW(H, M, Wp, Lp) }
		}
		unsafe {
			let Hinst = GetModuleHandleW(None).unwrap();
			let Make = |Class: PCWSTR| {
				let Wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: Hinst.into(), lpszClassName: Class, ..Default::default() };
				RegisterClassW(&Wc);
				let H = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, Class, w!(""), WS_POPUP, -32000, -32000, 1, 1, None, None, Some(Hinst.into()), None).unwrap();
				let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
				H
			};
			let Picture = Make(w!("SysDragImage"));
			let Other = Make(w!("foldwick.NotADragImage"));
			assert!(IsWindowVisible(Picture).as_bool());
			assert!(hide_drag_images() >= 1);
			assert!(!IsWindowVisible(Picture).as_bool(), "the drag picture is hidden");
			assert!(IsWindowVisible(Other).as_bool(), "another window is left alone");
			assert_eq!(hide_drag_images(), 0, "nothing more to hide");
			let _ = DestroyWindow(Picture);
			let _ = DestroyWindow(Other);
		}

	}

	#[test]
	fn builds_data_object() {

		let d = std::env::temp_dir().join(format!("fw-dnd-{}", std::process::id()));
		std::fs::create_dir_all(&d).unwrap();
		std::fs::write(d.join("a.txt"), b"x").unwrap();
		crate::shell::ensure_com();
		assert!(data_object(&[d.join("a.txt")]).is_ok());
		std::fs::remove_dir_all(&d).unwrap();

	}

	#[test]
	fn builds_cross_folder_data_object() {

		let Root = std::env::temp_dir().join(format!("fw-dnd-cross-{}", std::process::id()));
		let D1 = Root.join("sub1");
		let D2 = Root.join("sub2");
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&D1).unwrap();
		std::fs::create_dir_all(&D2).unwrap();
		let F1 = D1.join("first.txt");
		let F2 = D2.join("second.txt");
		let F3 = D1.join("third.txt");
		std::fs::write(&F1, b"1").unwrap();
		std::fs::write(&F2, b"2").unwrap();
		std::fs::write(&F3, b"3").unwrap();

		let (F1C, F2C, F3C) = (F1.clone(), F2.clone(), F3.clone());
		let Got = std::thread::spawn(move || {
			use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
			use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
			use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

			let Hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
			assert!(Hr.is_ok(), "CoInitializeEx failed: {Hr:?}");
			let Res = (|| -> anyhow::Result<Vec<PathBuf>> {
				let Obj = data_object(&[F1C, F2C, F3C])?;
				let Fmt = FORMATETC {
					cfFormat: CF_HDROP.0,
					ptd: std::ptr::null_mut(),
					dwAspect: DVASPECT_CONTENT.0,
					lindex: -1,
					tymed: TYMED_HGLOBAL.0 as u32,
				};
				let mut Medium = unsafe { Obj.GetData(&Fmt)? };
				let Hdrop = HDROP(unsafe { Medium.u.hGlobal }.0);
				let Count = unsafe { DragQueryFileW(Hdrop, u32::MAX, None) };
				let mut Paths = Vec::with_capacity(Count as usize);
				for I in 0..Count {
					let Need = unsafe { DragQueryFileW(Hdrop, I, None) } as usize;
					let mut Buf = vec![0u16; Need + 1];
					let Len = unsafe { DragQueryFileW(Hdrop, I, Some(&mut Buf)) } as usize;
					Paths.push(PathBuf::from(String::from_utf16_lossy(&Buf[..Len])));
				}
				unsafe { ReleaseStgMedium(&mut Medium) };
				Ok(Paths)
			})();
			unsafe { CoUninitialize() };
			Res
		})
		.join()
		.unwrap();

		let Paths = Got.expect("cross-folder data_object GetData(CF_HDROP)");
		let Norm = |P: &Path| std::fs::canonicalize(P).unwrap_or_else(|_| P.to_path_buf());
		let GotNorm: Vec<PathBuf> = Paths.iter().map(|P| Norm(P)).collect();
		let F1Norm = Norm(&F1);
		let F2Norm = Norm(&F2);
		let F3Norm = Norm(&F3);
		let _ = std::fs::remove_dir_all(&Root);
		assert_eq!(GotNorm.len(), 3, "expected 3 files in CF_HDROP, got {Paths:?}");
		assert!(GotNorm.contains(&F1Norm), "missing {F1Norm:?} in {GotNorm:?}");
		assert!(GotNorm.contains(&F2Norm), "missing {F2Norm:?} in {GotNorm:?}");
		assert!(GotNorm.contains(&F3Norm), "missing {F3Norm:?} in {GotNorm:?}");

	}

	#[test]
	fn deferred_data_object_answers_query_before_extraction_and_resolves_on_get_data() {

		use std::sync::mpsc;
		use windows::Win32::Foundation::S_OK;
		use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
		use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
		use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

		let (Tx, Rx) = mpsc::channel::<()>();
		let Want = vec![PathBuf::from(r"C:\temp\from-zip\hello.txt")];
		let WantClone = Want.clone();
		let Handle = std::thread::spawn(move || {
			let _ = Rx.recv();
			Ok(WantClone)
		});
		let Resolved = std::sync::Arc::new(std::sync::OnceLock::new());
		let Own = OwnWindow { thread: u32::MAX, members: Vec::new(), gave_members: Default::default() };
		let Obj = deferred_data_object(Handle, Resolved.clone(), Own);

		let Fmt = FORMATETC {
			cfFormat: CF_HDROP.0,
			ptd: std::ptr::null_mut(),
			dwAspect: DVASPECT_CONTENT.0,
			lindex: -1,
			tymed: TYMED_HGLOBAL.0 as u32,
		};
		assert_eq!(unsafe { Obj.QueryGetData(&Fmt) }, S_OK);
		assert!(Resolved.get().is_none(), "QueryGetData must not block on extraction");

		let En = unsafe { Obj.EnumFormatEtc(windows::Win32::System::Com::DATADIR_GET.0 as u32) }.expect("formats are listed");
		let mut Listed = [FORMATETC::default(); 4];
		let mut Got = 0u32;
		let _ = unsafe { En.Next(&mut Listed, Some(&mut Got)) };
		assert_eq!(Got, 2);
		assert_eq!(Listed[0].cfFormat, CF_HDROP.0);
		assert!(Resolved.get().is_none(), "EnumFormatEtc must not block on extraction");

		Tx.send(()).unwrap();
		let mut Medium = unsafe { Obj.GetData(&Fmt) }.unwrap();
		let Hdrop = HDROP(unsafe { Medium.u.hGlobal }.0);
		let Count = unsafe { DragQueryFileW(Hdrop, u32::MAX, None) };
		assert_eq!(Count, 1);
		let mut Buf = vec![0u16; 260];
		let Len = unsafe { DragQueryFileW(Hdrop, 0, Some(&mut Buf)) } as usize;
		assert_eq!(PathBuf::from(String::from_utf16_lossy(&Buf[..Len])), Want[0]);
		unsafe { ReleaseStgMedium(&mut Medium) };
		assert!(copy_only_at(&Want, Instant::now()), "extracted paths are marked copy-only");

	}

	#[test]
	fn a_large_drag_gives_our_own_windows_the_members() {

		use windows::Win32::Foundation::S_OK;
		use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
		use windows::Win32::System::Ole::{CF_HDROP, OleInitialize, OleUninitialize, ReleaseStgMedium};
		use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

		let First = |Obj: &IDataObject, Fmt: &FORMATETC| unsafe {
			let mut Medium = Obj.GetData(Fmt).unwrap();
			let mut Buf = [0u16; 260];
			let Len = DragQueryFileW(HDROP(Medium.u.hGlobal.0), 0, Some(&mut Buf)) as usize;
			ReleaseStgMedium(&mut Medium);
			PathBuf::from(String::from_utf16_lossy(&Buf[..Len]))
		};
		let Fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
		let Member = PathBuf::from(r"C:\fw-5153\1.part01.rar\film.mkv");
		let File = std::env::temp_dir().join(format!("fw-5153-{}.txt", std::process::id()));
		std::fs::write(&File, "x").unwrap();
		unsafe { OleInitialize(None) }.unwrap();
		let Me = unsafe { GetCurrentThreadId() };
		let DropOf = |Thread: u32, Windows: Option<IDataObject>| -> (IDataObject, Arc<AtomicBool>) {
			let Gave = Arc::new(AtomicBool::new(false));
			(LargeDrop { own: OwnWindow { thread: Thread, members: vec![Member.clone()], gave_members: Gave.clone() }, windows: Windows }.into(), Gave)
		};

		for Windows in [None, Some(data_object(std::slice::from_ref(&File)).unwrap())] {
			let (Ours, Gave) = DropOf(Me, Windows);
			assert_eq!(unsafe { Ours.QueryGetData(&Fmt) }, S_OK);
			assert_eq!(First(&Ours, &Fmt), Member);
			assert!(Gave.load(Ordering::Relaxed));
		}
		assert!(copy_only_at(std::slice::from_ref(&Member), Instant::now()), "an archive's items are never moved out of it");

		let (Unreadable, Gave) = DropOf(u32::MAX, None);
		assert_ne!(unsafe { Unreadable.QueryGetData(&Fmt) }, S_OK);
		assert!(unsafe { Unreadable.GetData(&Fmt) }.is_err());
		let (Readable, _) = DropOf(u32::MAX, Some(data_object(std::slice::from_ref(&File)).unwrap()));
		assert_eq!(First(&Readable, &Fmt).file_name(), File.file_name());
		assert!(!Gave.load(Ordering::Relaxed));

		drop((Unreadable, Readable));
		let _ = std::fs::remove_file(&File);
		unsafe { OleUninitialize() };

	}

	#[test]
	fn our_own_window_does_not_wait_for_the_extraction() {

		use std::sync::mpsc;
		use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
		use windows::Win32::System::Ole::{CF_HDROP, OleInitialize, OleUninitialize, ReleaseStgMedium};
		use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
		use windows::core::AgileReference;

		fn files(Obj: &IDataObject) -> Vec<PathBuf> {

			let Fmt = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
			unsafe {
				let mut Medium = Obj.GetData(&Fmt).unwrap();
				let drop = HDROP(Medium.u.hGlobal.0);
				let Out = (0..DragQueryFileW(drop, u32::MAX, None))
					.map(|I| {
						let mut Buf = [0u16; 260];
						let Len = DragQueryFileW(drop, I, Some(&mut Buf)) as usize;
						PathBuf::from(String::from_utf16_lossy(&Buf[..Len]))
					})
					.collect();
				ReleaseStgMedium(&mut Medium);
				Out
			}

		}

		let Members = vec![PathBuf::from(r"C:\fw-5819\big.zip\film.mkv")];
		let Copies = vec![PathBuf::from(r"C:\fw-5819-temp\film.mkv")];
		let GaveMembers = Arc::new(AtomicBool::new(false));
		let (Go, Wait) = mpsc::channel::<()>();
		let (Over, IsOver) = mpsc::channel::<()>();
		let (Send, Receive) = mpsc::channel();
		unsafe { OleInitialize(None) }.unwrap();
		let Own = OwnWindow { thread: unsafe { GetCurrentThreadId() }, members: Members.clone(), gave_members: GaveMembers.clone() };
		let Extracted = Copies.clone();
		crate::sta::run_drag(move |_| {
			let Ready = std::thread::spawn(move || {
				let _ = Wait.recv();
				let _ = Over.send(());
				Ok(Extracted)
			});
			let _ = Send.send(AgileReference::new(&deferred_data_object(Ready, Default::default(), Own)));
		});
		let Obj = Receive.recv().unwrap().unwrap().resolve().unwrap();

		assert_eq!(files(&Obj), Members);
		assert!(GaveMembers.load(Ordering::Relaxed));
		assert!(copy_only_at(&Members, Instant::now()), "an archive's items are never moved out of it");
		Go.send(()).unwrap();
		IsOver.recv().unwrap();
		let Began = Instant::now();
		while files(&Obj) != Copies {
			assert!(Began.elapsed() < Duration::from_secs(5), "the extracted files are given once they are there");
		}
		drop(Obj);
		unsafe { OleUninitialize() };

	}
}

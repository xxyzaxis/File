#![allow(non_snake_case)]

pub mod proto;
#[cfg(windows)]
#[cfg_attr(test, allow(dead_code))]
mod ipc;

#[cfg(windows)]
pub(crate) fn log(Line: &str) {

	use std::io::Write;
	let Some(Base) = std::env::var_os("LOCALAPPDATA") else { return };
	let Dir = std::path::PathBuf::from(Base).join("foldwick");
	let Path = Dir.join("dialog.log");
	if std::fs::metadata(&Path).is_ok_and(|M| M.len() > 256 << 10) {
		let _ = std::fs::remove_file(&Path);
	}
	let _ = std::fs::create_dir_all(&Dir);
	if let Ok(mut F) = std::fs::OpenOptions::new().create(true).append(true).open(&Path) {
		let Secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_secs());
		let App = std::env::current_exe().ok().and_then(|P| P.file_name().map(|N| N.to_string_lossy().into_owned())).unwrap_or_default();
		let _ = writeln!(F, "{Secs} {App}[{}] dll {}-{} {Line}", std::process::id(), env!("CARGO_PKG_VERSION"), env!("FOLDWICK_COMMIT"));
	}

}

#[cfg(windows)]
pub use com::*;

#[cfg(windows)]
mod com {
	use std::cell::RefCell;
	use std::ffi::c_void;

	use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_NOINTERFACE, E_POINTER, ERROR_CANCELLED, HWND, S_FALSE, S_OK};
	use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree, IClassFactory, IClassFactory_Impl};
	use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
	use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
	use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST};
	use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyDescriptionList, IPropertyStore};
	use windows::Win32::UI::Shell::*;
	use windows::Win32::System::Ole::IOleWindow;
	use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
	use windows::core::{GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement, w};
	use windows_core::{BOOL as WBOOL, IUnknownImpl as _};

	use crate::proto::{Filter, Mode, Request};

	const SECOND_OFFER_MS: u64 = 700;

	type DllGetClassObjectFn = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;

	fn comdlg32_class_object() -> Result<DllGetClassObjectFn> {
		unsafe {
			let Lib = LoadLibraryW(w!("comdlg32.dll"))?;
			let F = GetProcAddress(Lib, windows::core::s!("DllGetClassObject")).ok_or_else(|| windows::core::Error::from(E_FAIL))?;
			Ok(std::mem::transmute::<unsafe extern "system" fn() -> isize, DllGetClassObjectFn>(F))
		}
	}

	fn real_dialog(Clsid: &GUID) -> Result<IFileDialog> {
		unsafe {
			let F = comdlg32_class_object()?;
			let mut Factory: *mut c_void = std::ptr::null_mut();
			F(Clsid, &IClassFactory::IID, &mut Factory).ok()?;
			let Factory = IClassFactory::from_raw(Factory);
			Factory.CreateInstance::<Option<&IUnknown>, IFileDialog>(None)
		}
	}

	fn wstr(P: &PCWSTR) -> String {
		if P.is_null() { String::new() } else { unsafe { P.to_string().unwrap_or_default() } }
	}

	fn co_string(S: &str) -> Result<PWSTR> {

		let W: Vec<u16> = S.encode_utf16().chain(std::iter::once(0)).collect();
		unsafe {
			let P = CoTaskMemAlloc(W.len() * 2) as *mut u16;
			if P.is_null() {
				return Err(E_FAIL.into());
			}
			std::ptr::copy_nonoverlapping(W.as_ptr(), P, W.len());
			Ok(PWSTR(P))
		}

	}

	fn item_path(Item: &IShellItem) -> Option<String> {
		unsafe {
			let P = Item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
			let S = P.to_string().ok();
			CoTaskMemFree(Some(P.0 as *const c_void));
			S
		}
	}

	fn item_for(Path: &str) -> Result<IShellItem> {

		let Wide: Vec<u16> = Path.encode_utf16().chain(std::iter::once(0)).collect();
		unsafe {
			if let Ok(I) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(Wide.as_ptr()), None) {
				return Ok(I);
			}
			if let Ok(Bc) = windows::Win32::System::Com::CreateBindCtx(0) {
				let Opts = windows::Win32::System::Com::BIND_OPTS {
					cbStruct: std::mem::size_of::<windows::Win32::System::Com::BIND_OPTS>() as u32,
					grfFlags: 0,
					grfMode: windows::Win32::System::Com::STGM_CREATE.0,
					dwTickCountDeadline: 0,
				};
				if Bc.SetBindOptions(&Opts).is_ok() {
					if let Ok(I) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(Wide.as_ptr()), &Bc) {
						return Ok(I);
					}
				}
			}
			let Pidl = SHSimpleIDListFromPath(PCWSTR(Wide.as_ptr()));
			if Pidl.is_null() {
				return Err(E_FAIL.into());
			}
			let R = SHCreateItemFromIDList::<IShellItem>(Pidl);
			CoTaskMemFree(Some(Pidl as *const c_void));
			R
		}

	}

	fn items_for(Paths: &[String]) -> Result<IShellItemArray> {

		let mut Pidls: Vec<*mut ITEMIDLIST> = Vec::new();
		for P in Paths {
			let Pidl = item_for(P).ok().and_then(|I| unsafe { SHGetIDListFromObject(&I) }.ok()).unwrap_or_else(|| {
				let Wide: Vec<u16> = P.encode_utf16().chain(std::iter::once(0)).collect();
				unsafe { SHSimpleIDListFromPath(PCWSTR(Wide.as_ptr())) }
			});
			if !Pidl.is_null() {
				Pidls.push(Pidl);
			}
		}
		let Consts: Vec<*const ITEMIDLIST> = Pidls.iter().map(|P| *P as *const _).collect();
		let R = unsafe { SHCreateShellItemArrayFromIDLists(&Consts) };
		for P in Pidls {
			unsafe { CoTaskMemFree(Some(P as *const c_void)) };
		}
		R

	}

	fn trace(Call: &str) {

		static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
		if *ON.get_or_init(|| std::env::var_os("FW_DIALOG_TRACE").is_some()) {
			crate::log(&format!("call {Call}"));
		}

	}

	fn exe_name() -> String {
		std::env::current_exe().ok().and_then(|P| P.file_name().map(|N| N.to_string_lossy().into_owned())).unwrap_or_default()
	}

	#[derive(Default)]
	struct State {
		options: FILEOPENDIALOGOPTIONS,
		title: String,
		ok_label: String,
		filters: Vec<Filter>,
		type_index: u32,
		default_ext: String,
		folder: Option<String>,
		default_folder: Option<String>,
		file_name: String,
		customized: bool,
		sinks: Vec<(u32, IFileDialogEvents)>,
		properties: Option<IPropertyStore>,
		result: Option<Vec<String>>,
		probe: Option<String>,
		showing_owner: Option<isize>,
	}

	#[implement(IFileOpenDialog, IFileSaveDialog, IFileDialog2, IFileDialogCustomize, IOleWindow, windows::Win32::System::Ole::IObjectWithSite, Agile = false)]
	pub struct Dialog {
		save: bool,
		real: IFileDialog,
		st: RefCell<State>,
	}

	impl Dialog {
		fn picked(&self) -> Option<Vec<String>> {
			self.st.borrow().result.clone()
		}

		fn first_picked(&self) -> Option<String> {
			self.st.borrow().result.as_ref().and_then(|R| R.first().cloned())
		}
	}

	impl Drop for Dialog {
		fn drop(&mut self) {

			let Cookies: Vec<u32> = self.st.get_mut().sinks.drain(..).map(|(C, _)| C).collect();
			for C in Cookies {
				let _ = unsafe { self.real.Unadvise(C) };
			}

		}
	}

	const TABLES: [(GUID, usize); 7] = [
		(IUnknown::IID, size_of::<windows_core::IInspectable_Vtbl>() / size_of::<usize>()),
		(IFileOpenDialog::IID, size_of::<IFileOpenDialog_Vtbl>() / size_of::<usize>()),
		(IFileSaveDialog::IID, size_of::<IFileSaveDialog_Vtbl>() / size_of::<usize>()),
		(IFileDialog2::IID, size_of::<IFileDialog2_Vtbl>() / size_of::<usize>()),
		(IFileDialogCustomize::IID, size_of::<IFileDialogCustomize_Vtbl>() / size_of::<usize>()),
		(IOleWindow::IID, size_of::<windows::Win32::System::Ole::IOleWindow_Vtbl>() / size_of::<usize>()),
		(windows::Win32::System::Ole::IObjectWithSite::IID, size_of::<windows::Win32::System::Ole::IObjectWithSite_Vtbl>() / size_of::<usize>()),
	];

	static COPIES: std::sync::Mutex<Vec<(usize, usize)>> = std::sync::Mutex::new(Vec::new());

	unsafe extern "system" fn query_without_inspectable(This: *mut c_void, Iid: *const GUID, Out: *mut *mut c_void) -> HRESULT {
		unsafe {
			if !Iid.is_null() && *Iid == windows::core::IInspectable::IID {
				if !Out.is_null() {
					*Out = std::ptr::null_mut();
				}
				return E_NOINTERFACE;
			}
			let Table = *(This as *const *const usize);
			let Original = *Table.sub(1) as *const usize;
			let Query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(*Original);
			Query(This, Iid, Out)
		}
	}

	fn make(Save: bool) -> Result<IUnknown> {

		let Unk: IUnknown = Dialog::new(Save)?.into();
		let mut Copies = COPIES.lock().unwrap_or_else(|E| E.into_inner());
		for (Iid, Len) in TABLES {
			let mut Slot = std::ptr::null_mut();
			if unsafe { Unk.query(&Iid, &mut Slot) }.is_err() || Slot.is_null() {
				continue;
			}
			let Field = unsafe { IUnknown::from_raw(Slot) }.as_raw() as *mut usize;
			let Table = unsafe { *Field };
			if Copies.iter().any(|&(_, Copy)| Copy == Table) {
				continue;
			}
			let Copy = match Copies.iter().find(|&&(Orig, _)| Orig == Table) {
				Some(&(_, Copy)) => Copy,
				None => {
					let mut T = Vec::with_capacity(Len + 1);
					T.push(Table);
					T.push(query_without_inspectable as *const () as usize);
					T.extend((1..Len).map(|I| unsafe { *(Table as *const usize).add(I) }));
					let Copy = unsafe { Box::leak(T.into_boxed_slice()).as_ptr().add(1) } as usize;
					Copies.push((Table, Copy));
					Copy
				}
			};
			unsafe { *Field = Copy };
		}
		Ok(Unk)

	}

	impl Dialog {
		fn new(Save: bool) -> Result<Dialog> {

			let Real = real_dialog(if Save { &FileSaveDialog } else { &FileOpenDialog })?;
			let Options = unsafe { Real.GetOptions() }.unwrap_or_default();
			Ok(Dialog { save: Save, real: Real, st: RefCell::new(State { type_index: 1, options: Options, ..Default::default() }) })

		}

		fn request(&self, Owner: HWND) -> Request {

			let St = self.st.borrow();
			let Mode = if St.options.0 & FOS_PICKFOLDERS.0 != 0 {
				Mode::Folder
			} else if self.save {
				Mode::Save
			} else {
				Mode::Open
			};
			let (FileDir, CleanFileName) = {
				let P = std::path::Path::new(&St.file_name);
				if P.is_absolute() {
					(P.parent().map(|D| D.to_string_lossy().into_owned()), P.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_else(|| St.file_name.clone()))
				} else {
					(None, St.file_name.clone())
				}
			};
			let FolderFromApp = St.folder.is_some() || FileDir.is_some();
			let Folder = St
				.folder
				.clone()
				.or_else(|| St.default_folder.clone())
				.or(FileDir)
				.or_else(|| unsafe { self.real.GetFolder() }.ok().and_then(|Item| item_path(&Item)));
			let Folder = Folder.and_then(|F| {
				crate::proto::nearest_existing_folder(std::path::Path::new(&F), &|P| P.is_dir()).map(|P| P.to_string_lossy().into_owned())
			});
			Request {
				mode: Mode,
				multi: St.options.0 & FOS_ALLOWMULTISELECT.0 != 0,
				title: St.title.clone(),
				ok_label: St.ok_label.clone(),
				folder: Folder,
				file_name: CleanFileName,
				filters: St.filters.clone(),
				filter_index: St.type_index.max(1),
				default_ext: St.default_ext.trim_start_matches('.').to_string(),
				overwrite_prompt: self.save && St.options.0 & FOS_OVERWRITEPROMPT.0 != 0,
				owner: Owner.0 as isize,
				app: exe_name(),
				folder_label: String::new(),
				folder_from_app: Some(FolderFromApp),
			}

		}
	}

	fn probe_paths() -> Option<(String, String)> {

		let Dir = std::path::PathBuf::from(std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir"))?);
		let File = ["win.ini", "notepad.exe", "explorer.exe"].iter().map(|N| Dir.join(N)).find(|P| P.is_file())?;
		Dir.is_dir().then(|| (Dir.to_string_lossy().into_owned(), File.to_string_lossy().into_owned()))

	}

	impl Dialog_Impl {
		fn folder_label(&self) -> String {

			let (Sinks, Before, PlainOpen) = {
				let St = self.st.borrow();
				(St.sinks.iter().map(|(_, S)| S.clone()).collect::<Vec<IFileDialogEvents>>(), St.ok_label.clone(), !self.save && St.options.0 & FOS_PICKFOLDERS.0 == 0)
			};
			if !PlainOpen || Sinks.is_empty() {
				return String::new();
			}
			let Some((Folder, File)) = probe_paths() else { return String::new() };
			let Ok(Me) = self.to_interface::<IFileOpenDialog>().cast::<IFileDialog>() else { return String::new() };
			let Ask = |Path: &str| -> String {
				{
					let mut St = self.st.borrow_mut();
					St.probe = Some(Path.to_string());
					St.ok_label = String::new();
				}
				for S in &Sinks {
					let _ = unsafe { (Interface::vtable(S).OnSelectionChange)(Interface::as_raw(S), Interface::as_raw(&Me)) };
				}
				self.st.borrow().ok_label.clone()
			};
			let ForFolder = Ask(&Folder);
			let ForFile = Ask(&File);
			{
				let mut St = self.st.borrow_mut();
				St.probe = None;
				St.ok_label = if ForFile.trim().is_empty() { Before } else { ForFile.clone() };
			}
			crate::proto::folder_label_from(&ForFolder, &ForFile)

		}
	}

	impl IModalWindow_Impl for Dialog_Impl {
		fn Show(&self, Owner: HWND) -> Result<()> {

			trace("Show");
			struct Shown<'a>(&'a RefCell<State>);
			impl Drop for Shown<'_> {
				fn drop(&mut self) {
					self.0.borrow_mut().showing_owner = None;
				}
			}
			let _shown = Shown(&self.st);
			let Off = std::env::var_os("FOLDWICK_DIALOG_OFF").is_some();
			if Off || self.st.borrow().customized {
				crate::log(&format!("show: Windows' dialog (customized={})", self.st.borrow().customized));
				return unsafe { self.real.Show(Some(Owner)) };
			}
			let FolderLabel = self.folder_label();
			let mut Req = self.request(Owner);
			if !FolderLabel.is_empty() {
				crate::log(&format!("show: the app takes a folder too (its button says {FolderLabel:?} for one)"));
			}
			Req.folder_label = FolderLabel;
			let HasOwner = !Owner.is_invalid();
			{
				use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
				let mut Pid = 0u32;
				unsafe { GetWindowThreadProcessId(Owner, Some(&mut Pid)) };
				let Front = unsafe { GetForegroundWindow() } == Owner;
				crate::log(&format!("show: {:?}, owner {:?} of process {Pid}, owner in front: {Front}", Req.mode, Owner.0));
			}
			if HasOwner {
				unsafe {
					let _ = EnableWindow(Owner, false);
				}
			}
			{
				let Sinks: Vec<IFileDialogEvents> = self.st.borrow().sinks.iter().map(|(_, S)| S.clone()).collect();
				if Req.folder_label.is_empty()
					&& !Sinks.is_empty()
					&& let Ok(Me) = self.to_interface::<IFileOpenDialog>().cast::<IFileDialog>()
				{
					for S in &Sinks {
						let _ = unsafe { (Interface::vtable(S).OnFolderChange)(Interface::as_raw(S), Interface::as_raw(&Me)) };
					}
				}
			}
			self.st.borrow_mut().showing_owner = Some(Owner.0 as isize);
			#[cfg(test)]
			let Answer = tests::CANNED.with(|C| C.borrow_mut().take());
			#[cfg(not(test))]
			let Answer = crate::ipc::pick(&Req, Owner);
			if HasOwner {
				unsafe {
					let _ = EnableWindow(Owner, true);
					let _ = SetForegroundWindow(Owner);
				}
			}
			let Some(Resp) = Answer else {
				crate::log(&format!("show: no answer from foldwick ({:?}), Windows' dialog", Req.mode));
				return unsafe { self.real.Show(Some(Owner)) };
			};
			match crate::proto::pick_end(Some(&Resp), false) {
				crate::proto::PickEnd::Windows => {
					if Resp.windows {
						crate::log("show: the user chose Windows' dialog for this app");
					} else {
						crate::log("show: the answer named no file, Windows' dialog");
					}
					return unsafe { self.real.Show(Some(Owner)) };
				}
				crate::proto::PickEnd::Cancelled => {
					crate::log("show: cancelled");
					return Err(ERROR_CANCELLED.to_hresult().into());
				}
				_ => {}
			}
			crate::log(&format!("show: {:?} picked {} item(s), {} event sink(s)", Req.mode, Resp.paths.len(), self.st.borrow().sinks.len()));
			{
				let mut St = self.st.borrow_mut();
				St.type_index = if St.filters.is_empty() { 0 } else { Resp.filter_index.max(1) };
				St.file_name = std::path::Path::new(&Resp.paths[0]).file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
				St.result = Some(Resp.paths.clone());
			}
			let Me: IFileDialog = self.to_interface::<IFileOpenDialog>().cast()?;
			let Sinks: Vec<IFileDialogEvents> = self.st.borrow().sinks.iter().map(|(_, S)| S.clone()).collect();
			let PickedIn = {
				let St = self.st.borrow();
				let First = St.result.as_ref().and_then(|R| R.first().cloned()).unwrap_or_default();
				if Req.mode == Mode::Folder { Some(First) } else { std::path::Path::new(&First).parent().map(|D| D.to_string_lossy().into_owned()) }
			};
			if let Some(Dir) = PickedIn.filter(|D| !D.is_empty())
				&& let Ok(Item) = item_for(&Dir)
			{
				for S in &Sinks {
					let _ = unsafe { (Interface::vtable(S).OnFolderChanging)(Interface::as_raw(S), Interface::as_raw(&Me), Interface::as_raw(&Item)) };
				}
			}
			let mut Refused = false;
			for S in Sinks {
				let IsOk = || unsafe { (Interface::vtable(&S).OnFileOk)(Interface::as_raw(&S), Interface::as_raw(&Me)) };
				let mut Hr = IsOk();
				if Hr == S_FALSE {
					std::thread::sleep(std::time::Duration::from_millis(SECOND_OFFER_MS));
					Hr = IsOk();
					crate::log(&format!("show: OnFileOk said S_FALSE, offered again after {SECOND_OFFER_MS} ms: {}", if Hr == S_FALSE { "refused" } else { "taken" }));
				}
				if Hr == S_FALSE {
					crate::log("show: the app refused the choice in OnFileOk (S_FALSE)");
					Refused = true;
					break;
				}
				if Hr != S_OK {
					crate::log(&format!("show: OnFileOk answered {Hr:?}, taken as accepted"));
				}
			}
			if crate::proto::pick_end(Some(&Resp), Refused) == crate::proto::PickEnd::Refused {
				self.st.borrow_mut().result = None;
				crate::log("show: the app refused the pick, Windows' dialog");
				return unsafe { self.real.Show(Some(Owner)) };
			}
			Ok(())

		}
	}

	impl windows::Win32::System::Ole::IOleWindow_Impl for Dialog_Impl {
		fn GetWindow(&self) -> Result<HWND> {

			trace("GetWindow");
			if let Some(H) = self.st.borrow().showing_owner {
				return Ok(HWND(H as *mut c_void));
			}
			unsafe { self.real.cast::<windows::Win32::System::Ole::IOleWindow>()?.GetWindow() }

		}
		fn ContextSensitiveHelp(&self, Enter: WBOOL) -> Result<()> {

			trace("ContextSensitiveHelp");
			unsafe { self.real.cast::<windows::Win32::System::Ole::IOleWindow>()?.ContextSensitiveHelp(Enter.as_bool()) }

		}
	}

	impl IFileDialog2_Impl for Dialog_Impl {
		fn SetCancelButtonLabel(&self, Label: &PCWSTR) -> Result<()> {

			trace("SetCancelButtonLabel");
			unsafe { self.real.cast::<IFileDialog2>()?.SetCancelButtonLabel(*Label) }

		}
		fn SetNavigationRoot(&self, Psi: Ref<IShellItem>) -> Result<()> {

			trace("SetNavigationRoot");
			unsafe { self.real.cast::<IFileDialog2>()?.SetNavigationRoot(Psi.ok()?) }

		}
	}

	impl windows::Win32::System::Ole::IObjectWithSite_Impl for Dialog_Impl {
		fn SetSite(&self, Site: Ref<IUnknown>) -> Result<()> {

			trace("SetSite");
			unsafe { self.real.cast::<windows::Win32::System::Ole::IObjectWithSite>()?.SetSite(Site.as_ref()) }

		}
		fn GetSite(&self, Iid: *const GUID, Out: *mut *mut c_void) -> Result<()> {

			trace("GetSite");
			unsafe { (Interface::vtable(&self.real.cast::<windows::Win32::System::Ole::IObjectWithSite>()?).GetSite)(Interface::as_raw(&self.real.cast::<windows::Win32::System::Ole::IObjectWithSite>()?), Iid, Out).ok() }

		}
	}

	impl IFileDialog_Impl for Dialog_Impl {
		fn SetFileTypes(&self, N: u32, Specs: *const COMDLG_FILTERSPEC) -> Result<()> {

			trace("SetFileTypes");
			if Specs.is_null() {
				return Err(E_POINTER.into());
			}
			let Specs = unsafe { std::slice::from_raw_parts(Specs, N as usize) };
			self.st.borrow_mut().filters = Specs.iter().map(|S| Filter { name: wstr(&S.pszName), spec: wstr(&S.pszSpec) }).collect();
			unsafe { self.real.SetFileTypes(Specs) }

		}
		fn SetFileTypeIndex(&self, I: u32) -> Result<()> {

			trace("SetFileTypeIndex");
			self.st.borrow_mut().type_index = I;
			unsafe { self.real.SetFileTypeIndex(I) }

		}
		fn GetFileTypeIndex(&self) -> Result<u32> {

			trace("GetFileTypeIndex");
			if self.st.borrow().result.is_some() {
				return Ok(self.st.borrow().type_index);
			}
			unsafe { self.real.GetFileTypeIndex() }

		}
		fn Advise(&self, Sink: Ref<IFileDialogEvents>) -> Result<u32> {

			trace("Advise");
			let S = Sink.ok()?;
			let Me = self.to_interface::<IFileOpenDialog>().cast::<IFileDialog>()?;
			let MeCustom = self.to_interface::<IFileDialogCustomize>();
			let Relay: IFileDialogEvents = Relay { app: S.clone(), me: Me.as_raw(), me_custom: MeCustom.as_raw() }.into();
			let Cookie = unsafe { self.real.Advise(&Relay)? };
			self.st.borrow_mut().sinks.push((Cookie, S.clone()));
			Ok(Cookie)

		}
		fn Unadvise(&self, Cookie: u32) -> Result<()> {

			trace("Unadvise");
			self.st.borrow_mut().sinks.retain(|(C, _)| *C != Cookie);
			unsafe { self.real.Unadvise(Cookie) }

		}
		fn SetOptions(&self, Fos: FILEOPENDIALOGOPTIONS) -> Result<()> {

			trace("SetOptions");
			self.st.borrow_mut().options = Fos;
			unsafe { self.real.SetOptions(Fos) }

		}
		fn GetOptions(&self) -> Result<FILEOPENDIALOGOPTIONS> {

			trace("GetOptions");
			unsafe { self.real.GetOptions() }

		}
		fn SetDefaultFolder(&self, Psi: Ref<IShellItem>) -> Result<()> {

			trace("SetDefaultFolder");
			let I = Psi.ok()?;
			self.st.borrow_mut().default_folder = item_path(I);
			unsafe { self.real.SetDefaultFolder(I) }

		}
		fn SetFolder(&self, Psi: Ref<IShellItem>) -> Result<()> {

			trace("SetFolder");
			let I = Psi.ok()?;
			self.st.borrow_mut().folder = item_path(I);
			unsafe { self.real.SetFolder(I) }

		}
		fn GetFolder(&self) -> Result<IShellItem> {

			trace("GetFolder");
			if let Some(First) = self.first_picked() {
				crate::log("GetFolder");
				if let Some(Dir) = std::path::Path::new(&First).parent() {
					return item_for(&Dir.to_string_lossy());
				}
			}
			unsafe { self.real.GetFolder() }

		}
		fn GetCurrentSelection(&self) -> Result<IShellItem> {

			trace("GetCurrentSelection");
			let Probe = self.st.borrow().probe.clone();
			if let Some(P) = Probe {
				return item_for(&P);
			}
			if let Some(First) = self.first_picked() {
				return item_for(&First);
			}
			unsafe { self.real.GetCurrentSelection() }

		}
		fn SetFileName(&self, Name: &PCWSTR) -> Result<()> {

			trace("SetFileName");
			self.st.borrow_mut().file_name = wstr(Name);
			unsafe { self.real.SetFileName(*Name) }

		}
		fn GetFileName(&self) -> Result<PWSTR> {

			trace("GetFileName");
			if self.st.borrow().probe.is_some() {
				return co_string(&self.st.borrow().file_name);
			}
			if self.st.borrow().result.is_some() {
				crate::log("GetFileName");
				return co_string(&self.st.borrow().file_name);
			}
			unsafe { self.real.GetFileName() }

		}
		fn SetTitle(&self, Title: &PCWSTR) -> Result<()> {

			trace("SetTitle");
			self.st.borrow_mut().title = wstr(Title);
			unsafe { self.real.SetTitle(*Title) }

		}
		fn SetOkButtonLabel(&self, Text: &PCWSTR) -> Result<()> {

			trace("SetOkButtonLabel");
			self.st.borrow_mut().ok_label = wstr(Text);
			unsafe { self.real.SetOkButtonLabel(*Text) }

		}
		fn SetFileNameLabel(&self, Label: &PCWSTR) -> Result<()> {

			trace("SetFileNameLabel");
			unsafe { self.real.SetFileNameLabel(*Label) }

		}
		fn GetResult(&self) -> Result<IShellItem> {

			trace("GetResult");
			if let Some(Picked) = self.picked() {
				if Picked.len() != 1 {
					crate::log(&format!("GetResult -> FAILED ({} items picked)", Picked.len()));
					return Err(E_FAIL.into());
				}
				let First = Picked.into_iter().next().unwrap();
				let R = item_for(&First);
				let Fs = R.as_ref().ok().and_then(|I| unsafe { I.GetAttributes(windows::Win32::System::SystemServices::SFGAO_FILESYSTEM) }.ok()).is_some_and(|A| A.0 & windows::Win32::System::SystemServices::SFGAO_FILESYSTEM.0 != 0);
				crate::log(&format!("GetResult -> {}, file system item: {Fs}", if R.is_ok() { "ok" } else { "FAILED" }));
				return R;
			}
			unsafe { self.real.GetResult() }

		}
		fn AddPlace(&self, Psi: Ref<IShellItem>, Fdap: FDAP) -> Result<()> {

			trace("AddPlace");
			unsafe { self.real.AddPlace(Psi.ok()?, Fdap) }

		}
		fn SetDefaultExtension(&self, Ext: &PCWSTR) -> Result<()> {

			trace("SetDefaultExtension");
			self.st.borrow_mut().default_ext = wstr(Ext);
			unsafe { self.real.SetDefaultExtension(*Ext) }

		}
		fn Close(&self, Hr: HRESULT) -> Result<()> {

			trace("Close");
			unsafe { self.real.Close(Hr) }

		}
		fn SetClientGuid(&self, Guid: *const GUID) -> Result<()> {

			trace("SetClientGuid");
			if Guid.is_null() {
				return Err(E_POINTER.into());
			}
			unsafe { self.real.SetClientGuid(&*Guid) }

		}
		fn ClearClientData(&self) -> Result<()> {

			trace("ClearClientData");
			unsafe { self.real.ClearClientData() }

		}
		fn SetFilter(&self, Filter: Ref<IShellItemFilter>) -> Result<()> {

			trace("SetFilter");
			unsafe { self.real.SetFilter(Filter.ok()?) }

		}
	}

	impl IFileOpenDialog_Impl for Dialog_Impl {
		fn GetResults(&self) -> Result<IShellItemArray> {

			trace("GetResults");
			if let Some(R) = self.picked() {
				let A = items_for(&R);
				crate::log(&format!("GetResults -> {}", if A.is_ok() { "ok" } else { "FAILED" }));
				return A;
			}
			unsafe { self.real.cast::<IFileOpenDialog>()?.GetResults() }

		}
		fn GetSelectedItems(&self) -> Result<IShellItemArray> {

			trace("GetSelectedItems");
			if let Some(R) = self.picked() {
				return items_for(&R);
			}
			unsafe { self.real.cast::<IFileOpenDialog>()?.GetSelectedItems() }

		}
	}

	impl IFileSaveDialog_Impl for Dialog_Impl {
		fn SetSaveAsItem(&self, Psi: Ref<IShellItem>) -> Result<()> {

			trace("SetSaveAsItem");
			let I = Psi.ok()?;
			if let Some(P) = item_path(I) {
				let Path = std::path::Path::new(&P);
				let mut St = self.st.borrow_mut();
				St.folder = Path.parent().map(|D| D.to_string_lossy().into_owned());
				St.file_name = Path.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
			}
			unsafe { self.real.cast::<IFileSaveDialog>()?.SetSaveAsItem(I) }

		}
		fn SetProperties(&self, Store: Ref<IPropertyStore>) -> Result<()> {

			trace("SetProperties");
			let S = Store.ok()?;
			self.st.borrow_mut().properties = Some(S.clone());
			unsafe { self.real.cast::<IFileSaveDialog>()?.SetProperties(S) }

		}
		fn SetCollectedProperties(&self, List: Ref<IPropertyDescriptionList>, AppendDefault: WBOOL) -> Result<()> {

			trace("SetCollectedProperties");
			unsafe { self.real.cast::<IFileSaveDialog>()?.SetCollectedProperties(List.ok()?, AppendDefault.as_bool()) }

		}
		fn GetProperties(&self) -> Result<IPropertyStore> {

			trace("GetProperties");
			if self.st.borrow().result.is_some() {
				if let Some(S) = self.st.borrow().properties.clone() {
					return Ok(S);
				}
				let mut P: *mut c_void = std::ptr::null_mut();
				unsafe { windows::Win32::UI::Shell::PropertiesSystem::PSCreateMemoryPropertyStore(&IPropertyStore::IID, &mut P)? };
				return Ok(unsafe { IPropertyStore::from_raw(P) });
			}
			unsafe { self.real.cast::<IFileSaveDialog>()?.GetProperties() }

		}
		fn ApplyProperties(&self, Psi: Ref<IShellItem>, Store: Ref<IPropertyStore>, Hwnd: HWND, Sink: Ref<IFileOperationProgressSink>) -> Result<()> {

			trace("ApplyProperties");
			unsafe { self.real.cast::<IFileSaveDialog>()?.ApplyProperties(Psi.ok()?, Store.ok()?, Hwnd, Sink.as_ref()) }

		}
	}

	#[implement(IFileDialogEvents, IFileDialogControlEvents)]
	struct Relay {
		app: IFileDialogEvents,
		me: *mut c_void,
		me_custom: *mut c_void,
	}

	fn pass(Hr: HRESULT) -> Result<()> {
		if Hr == S_OK { Ok(()) } else { Err(windows::core::Error::from_hresult(Hr)) }
	}

	impl IFileDialogEvents_Impl for Relay_Impl {
		fn OnFileOk(&self, _: Ref<IFileDialog>) -> Result<()> {
			pass(unsafe { (Interface::vtable(&self.app).OnFileOk)(Interface::as_raw(&self.app), self.me) })
		}
		fn OnFolderChanging(&self, _: Ref<IFileDialog>, Folder: Ref<IShellItem>) -> Result<()> {

			let F = Folder.as_ref().map_or(std::ptr::null_mut(), Interface::as_raw);
			pass(unsafe { (Interface::vtable(&self.app).OnFolderChanging)(Interface::as_raw(&self.app), self.me, F) })

		}
		fn OnFolderChange(&self, _: Ref<IFileDialog>) -> Result<()> {
			pass(unsafe { (Interface::vtable(&self.app).OnFolderChange)(Interface::as_raw(&self.app), self.me) })
		}
		fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> Result<()> {
			pass(unsafe { (Interface::vtable(&self.app).OnSelectionChange)(Interface::as_raw(&self.app), self.me) })
		}
		fn OnShareViolation(&self, _: Ref<IFileDialog>, Item: Ref<IShellItem>) -> Result<FDE_SHAREVIOLATION_RESPONSE> {

			let I = Item.as_ref().map_or(std::ptr::null_mut(), Interface::as_raw);
			let mut R = FDE_SHAREVIOLATION_RESPONSE::default();
			pass(unsafe { (Interface::vtable(&self.app).OnShareViolation)(Interface::as_raw(&self.app), self.me, I, &mut R) }).map(|_| R)

		}
		fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> {
			pass(unsafe { (Interface::vtable(&self.app).OnTypeChange)(Interface::as_raw(&self.app), self.me) })
		}
		fn OnOverwrite(&self, _: Ref<IFileDialog>, Item: Ref<IShellItem>) -> Result<FDE_OVERWRITE_RESPONSE> {

			let I = Item.as_ref().map_or(std::ptr::null_mut(), Interface::as_raw);
			let mut R = FDE_OVERWRITE_RESPONSE::default();
			pass(unsafe { (Interface::vtable(&self.app).OnOverwrite)(Interface::as_raw(&self.app), self.me, I, &mut R) }).map(|_| R)

		}
	}

	impl IFileDialogControlEvents_Impl for Relay_Impl {
		fn OnItemSelected(&self, _: Ref<IFileDialogCustomize>, Id: u32, Item: u32) -> Result<()> {

			let C: IFileDialogControlEvents = self.app.cast().map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))?;
			pass(unsafe { (Interface::vtable(&C).OnItemSelected)(Interface::as_raw(&C), self.me_custom, Id, Item) })

		}
		fn OnButtonClicked(&self, _: Ref<IFileDialogCustomize>, Id: u32) -> Result<()> {

			let C: IFileDialogControlEvents = self.app.cast().map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))?;
			pass(unsafe { (Interface::vtable(&C).OnButtonClicked)(Interface::as_raw(&C), self.me_custom, Id) })

		}
		fn OnCheckButtonToggled(&self, _: Ref<IFileDialogCustomize>, Id: u32, Checked: WBOOL) -> Result<()> {

			let C: IFileDialogControlEvents = self.app.cast().map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))?;
			pass(unsafe { (Interface::vtable(&C).OnCheckButtonToggled)(Interface::as_raw(&C), self.me_custom, Id, Checked) })

		}
		fn OnControlActivating(&self, _: Ref<IFileDialogCustomize>, Id: u32) -> Result<()> {

			let C: IFileDialogControlEvents = self.app.cast().map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_NOTIMPL))?;
			pass(unsafe { (Interface::vtable(&C).OnControlActivating)(Interface::as_raw(&C), self.me_custom, Id) })

		}
	}

	macro_rules! custom {
		($self:ident, $mark:expr, $call:expr) => {{
			if $mark {
				$self.st.borrow_mut().customized = true;
			}
			let c: IFileDialogCustomize = $self.real.cast()?;
			#[allow(unused_unsafe)]
			unsafe {
				$call(c)
			}
		}};
	}

	impl IFileDialogCustomize_Impl for Dialog_Impl {
		fn EnableOpenDropDown(&self, Id: u32) -> Result<()> {
			custom!(self, true, |c: IFileDialogCustomize| c.EnableOpenDropDown(Id))
		}
		fn AddMenu(&self, Id: u32, Label: &PCWSTR) -> Result<()> {
			custom!(self, true, |c: IFileDialogCustomize| c.AddMenu(Id, *Label))
		}
		fn AddPushButton(&self, Id: u32, Label: &PCWSTR) -> Result<()> {
			custom!(self, true, |c: IFileDialogCustomize| c.AddPushButton(Id, *Label))
		}
		fn AddComboBox(&self, Id: u32) -> Result<()> {
			custom!(self, true, |c: IFileDialogCustomize| c.AddComboBox(Id))
		}
		fn AddRadioButtonList(&self, Id: u32) -> Result<()> {
			custom!(self, true, |c: IFileDialogCustomize| c.AddRadioButtonList(Id))
		}
		fn AddCheckButton(&self, Id: u32, Label: &PCWSTR, Checked: WBOOL) -> Result<()> {
			custom!(self, true, |c: IFileDialogCustomize| c.AddCheckButton(Id, *Label, Checked.as_bool()))
		}
		fn AddEditBox(&self, Id: u32, Text: &PCWSTR) -> Result<()> {
			custom!(self, true, |c: IFileDialogCustomize| c.AddEditBox(Id, *Text))
		}
		fn AddSeparator(&self, Id: u32) -> Result<()> {
			custom!(self, true, |c: IFileDialogCustomize| c.AddSeparator(Id))
		}
		fn AddText(&self, Id: u32, Text: &PCWSTR) -> Result<()> {
			custom!(self, true, |c: IFileDialogCustomize| c.AddText(Id, *Text))
		}
		fn SetControlLabel(&self, Id: u32, Label: &PCWSTR) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.SetControlLabel(Id, *Label))
		}
		fn GetControlState(&self, Id: u32) -> Result<CDCONTROLSTATEF> {
			custom!(self, false, |c: IFileDialogCustomize| c.GetControlState(Id))
		}
		fn SetControlState(&self, Id: u32, State: CDCONTROLSTATEF) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.SetControlState(Id, State))
		}
		fn GetEditBoxText(&self, Id: u32) -> Result<*mut u16> {
			custom!(self, false, |c: IFileDialogCustomize| c.GetEditBoxText(Id))
		}
		fn SetEditBoxText(&self, Id: u32, Text: &PCWSTR) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.SetEditBoxText(Id, *Text))
		}
		fn GetCheckButtonState(&self, Id: u32) -> Result<WBOOL> {
			custom!(self, false, |c: IFileDialogCustomize| c.GetCheckButtonState(Id))
		}
		fn SetCheckButtonState(&self, Id: u32, Checked: WBOOL) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.SetCheckButtonState(Id, Checked.as_bool()))
		}
		fn AddControlItem(&self, Id: u32, Item: u32, Label: &PCWSTR) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.AddControlItem(Id, Item, *Label))
		}
		fn RemoveControlItem(&self, Id: u32, Item: u32) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.RemoveControlItem(Id, Item))
		}
		fn RemoveAllControlItems(&self, Id: u32) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.RemoveAllControlItems(Id))
		}
		fn GetControlItemState(&self, Id: u32, Item: u32) -> Result<CDCONTROLSTATEF> {
			custom!(self, false, |c: IFileDialogCustomize| c.GetControlItemState(Id, Item))
		}
		fn SetControlItemState(&self, Id: u32, Item: u32, State: CDCONTROLSTATEF) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.SetControlItemState(Id, Item, State))
		}
		fn GetSelectedControlItem(&self, Id: u32) -> Result<u32> {
			custom!(self, false, |c: IFileDialogCustomize| c.GetSelectedControlItem(Id))
		}
		fn SetSelectedControlItem(&self, Id: u32, Item: u32) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.SetSelectedControlItem(Id, Item))
		}
		fn StartVisualGroup(&self, Id: u32, Label: &PCWSTR) -> Result<()> {
			custom!(self, true, |c: IFileDialogCustomize| c.StartVisualGroup(Id, *Label))
		}
		fn EndVisualGroup(&self) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.EndVisualGroup())
		}
		fn MakeProminent(&self, Id: u32) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.MakeProminent(Id))
		}
		fn SetControlItemText(&self, Id: u32, Item: u32, Label: &PCWSTR) -> Result<()> {
			custom!(self, false, |c: IFileDialogCustomize| c.SetControlItemText(Id, Item, *Label))
		}
	}

	#[cfg(test)]
	pub(super) mod tests {
		use super::*;
		use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

		#[test]
		fn a_dialog_is_no_winrt_or_agile_object_as_windows_own_is_not() {

			const NO: [GUID; 3] = [
				windows::core::IInspectable::IID,
				GUID::from_u128(0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90),
				GUID::from_u128(0x00000003_0000_0000_c000_000000000046),
			];
			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
				for Save in [false, true] {
					let Unk = make(Save).unwrap();
					let Froms: [IUnknown; 4] = [
						Unk.clone(),
						Unk.cast::<IFileDialog>().unwrap().cast().unwrap(),
						Unk.cast::<IFileDialogCustomize>().unwrap().into(),
						Unk.cast::<IOleWindow>().unwrap().into(),
					];
					for From in &Froms {
						for Iid in NO {
							let mut P = std::ptr::null_mut();
							assert_eq!(From.query(&Iid, &mut P), E_NOINTERFACE, "{Iid:?}");
							assert!(P.is_null());
						}
					}
					let Custom: IFileDialogCustomize = Unk.cast().unwrap();
					assert_eq!(Custom.cast::<IUnknown>().unwrap(), Unk, "one identity");
					let Dialog: IFileDialog = Custom.cast().unwrap();
					Dialog.SetTitle(w!("fw-dialog test")).unwrap();
					Dialog.SetOptions(FOS_NOCHANGEDIR).unwrap();
					assert!(Dialog.GetOptions().unwrap().contains(FOS_NOCHANGEDIR));
					assert!(Dialog.cast::<IFileSaveDialog>().is_ok());
				}
			}

		}

		#[test]
		fn picked_items_are_file_system_items() {

			use windows::Win32::System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER};
			let Temp = std::env::temp_dir();
			let Temp = Temp.canonicalize().map(|P| std::path::PathBuf::from(P.to_string_lossy().trim_start_matches(r"\\?\"))).unwrap_or(Temp);
			let Dir = Temp.join(format!("fw-dialog-items-{}", std::process::id()));
			std::fs::create_dir_all(&Dir).unwrap();
			let NotYet = Dir.join("new file.txt");
			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
				let Paths = vec![Dir.to_string_lossy().into_owned(), NotYet.to_string_lossy().into_owned()];
				let Arr = items_for(&Paths).unwrap();
				assert_eq!(Arr.GetCount().unwrap(), 2);
				let Folder = Arr.GetItemAt(0).unwrap();
				let Attrs = Folder.GetAttributes(SFGAO_FILESYSTEM | SFGAO_FOLDER).unwrap();
				assert!(Attrs.contains(SFGAO_FILESYSTEM) && Attrs.contains(SFGAO_FOLDER), "{Attrs:?}");
				assert_eq!(item_path(&Folder).map(std::path::PathBuf::from), Some(Dir.clone()));
				let File = Arr.GetItemAt(1).unwrap();
				assert!(File.GetAttributes(SFGAO_FILESYSTEM).unwrap().contains(SFGAO_FILESYSTEM));
				assert_eq!(item_path(&File).map(std::path::PathBuf::from), Some(NotYet));
			}
			let _ = std::fs::remove_dir_all(&Dir);

		}

		#[test]
		fn the_shell_gets_windows_own_class() {

			for Exe in ["explorer.exe", "EXPLORER.EXE", "sihost.exe", "StartMenuExperienceHost.exe", "SearchHost.exe"] {
				assert!(is_shell(Exe), "{Exe}");
			}
			for Exe in ["notepad.exe", "chrome.exe", "WhatsApp.Root.exe", "foldwick.exe", "explorer.exe.bak", ""] {
				assert!(!is_shell(Exe), "{Exe}");
			}

		}

		#[test]
		fn a_process_with_a_hook_module_gets_windows_own_class() {

			use std::os::windows::ffi::OsStrExt;
			assert_eq!(hooked_by(), None);
			let Dir = std::env::temp_dir().join(format!("fw-dialog-hook-{}", std::process::id()));
			std::fs::create_dir_all(&Dir).unwrap();
			let Fake = Dir.join("SecurityEv.dll");
			std::fs::copy(r"C:\Windows\System32\mscms.dll", &Fake).unwrap();
			let Wide: Vec<u16> = Fake.as_os_str().encode_wide().chain([0]).collect();
			let Lib = unsafe { LoadLibraryW(PCWSTR(Wide.as_ptr())) }.expect("the copy loads");
			assert_eq!(hooked_by().as_deref(), Some("SecurityEv.dll"));
			let mut Out: *mut c_void = std::ptr::null_mut();
			let Hr = unsafe { DllGetClassObject(&FileOpenDialog, &IClassFactory::IID, &mut Out) };
			assert_eq!(Hr, S_OK);
			let Factory = unsafe { IClassFactory::from_raw(Out) };
			let Vtable = unsafe { *(Out as *const *const c_void) };
			let mut Module = windows::Win32::Foundation::HMODULE::default();
			unsafe {
				windows::Win32::System::LibraryLoader::GetModuleHandleExW(
					windows::Win32::System::LibraryLoader::GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS
						| windows::Win32::System::LibraryLoader::GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
					PCWSTR(Vtable as *const u16),
					&mut Module,
				)
				.unwrap();
				assert_eq!(Module, GetModuleHandleW(w!("comdlg32.dll")).unwrap(), "Windows' factory");
			}
			drop(Factory);
			unsafe { windows::Win32::Foundation::FreeLibrary(Lib).unwrap() };
			assert_eq!(hooked_by(), None);
			let _ = std::fs::remove_dir_all(&Dir);

		}

		thread_local! {
			pub static CANNED: RefCell<Option<crate::proto::Response>> = const { RefCell::new(None) };
		}

		#[implement(IFileDialogEvents)]
		struct WpfLike {
			got: std::rc::Rc<RefCell<Option<(isize, String)>>>,
		}

		#[allow(non_snake_case)]
		impl IFileDialogEvents_Impl for WpfLike_Impl {
			fn OnFileOk(&self, Pfd: Ref<IFileDialog>) -> Result<()> {

				let D = Pfd.ok()?;
				let Window = unsafe { D.cast::<IOleWindow>()?.GetWindow()? };
				let Path = unsafe { D.GetResult()?.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?.to_string()? };
				*self.got.borrow_mut() = Some((Window.0 as isize, Path));
				Ok(())

			}
			fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<()> {
				Ok(())
			}
			fn OnFolderChange(&self, _: Ref<IFileDialog>) -> Result<()> {
				Ok(())
			}
			fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> Result<()> {
				Ok(())
			}
			fn OnShareViolation(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
				Ok(FDESVR_DEFAULT)
			}
			fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> {
				Ok(())
			}
			fn OnOverwrite(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_OVERWRITE_RESPONSE> {
				Ok(FDEOR_DEFAULT)
			}
		}

		#[implement(IFileDialogEvents)]
		struct Remembers {
			told: std::rc::Rc<RefCell<Vec<*mut c_void>>>,
		}

		#[allow(non_snake_case)]
		impl IFileDialogEvents_Impl for Remembers_Impl {
			fn OnFileOk(&self, Pfd: Ref<IFileDialog>) -> Result<()> {

				self.told.borrow_mut().push(Pfd.ok()?.as_raw());
				Err(windows::core::Error::from_hresult(S_FALSE))

			}
			fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<()> {
				Ok(())
			}
			fn OnFolderChange(&self, _: Ref<IFileDialog>) -> Result<()> {
				Ok(())
			}
			fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> Result<()> {
				Ok(())
			}
			fn OnShareViolation(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
				Ok(FDESVR_DEFAULT)
			}
			fn OnTypeChange(&self, Pfd: Ref<IFileDialog>) -> Result<()> {

				self.told.borrow_mut().push(Pfd.ok()?.as_raw());
				Ok(())

			}
			fn OnOverwrite(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_OVERWRITE_RESPONSE> {
				Ok(FDEOR_DEFAULT)
			}
		}

		#[test]
		fn windows_dialog_events_reach_the_app_with_its_own_dialog() {

			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
			}
			let Dialog: IFileSaveDialog = Dialog::new(true).unwrap().into();
			let Mine = Dialog.cast::<IFileDialog>().unwrap();
			let Told = std::rc::Rc::new(RefCell::new(Vec::new()));
			let Sink: IFileDialogEvents = Remembers { told: Told.clone() }.into();
			let Theirs = real_dialog(&FileSaveDialog).unwrap();
			let Relay: IFileDialogEvents =
				Relay { app: Sink, me: Mine.as_raw(), me_custom: Dialog.cast::<IFileDialogCustomize>().unwrap().as_raw() }.into();
			let IsOk = unsafe { (Interface::vtable(&Relay).OnFileOk)(Interface::as_raw(&Relay), Interface::as_raw(&Theirs)) };
			let _ = unsafe { Relay.OnTypeChange(&Theirs) };
			assert_eq!(IsOk, S_FALSE, "the app's refusal reaches Windows' dialog");
			assert_eq!(*Told.borrow(), vec![Mine.as_raw(), Mine.as_raw()], "the app is told about the dialog it holds");
			assert!(Dialog.cast::<IFileDialog2>().is_ok() && Dialog.cast::<windows::Win32::System::Ole::IObjectWithSite>().is_ok());

		}

		#[test]
		fn a_wpf_app_reads_the_picked_path_in_on_file_ok() {

			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
			}
			let Dialog: IFileSaveDialog = Dialog::new(true).unwrap().into();
			let Got = std::rc::Rc::new(RefCell::new(None));
			let Sink: IFileDialogEvents = WpfLike { got: Got.clone() }.into();
			unsafe {
				Dialog.Advise(&Sink).unwrap();
				Dialog.SetFileName(w!("default name.mp4")).unwrap();
			}
			let Temp = std::env::temp_dir();
			let Temp = Temp.canonicalize().map(|P| std::path::PathBuf::from(P.to_string_lossy().trim_start_matches(r"\\?\"))).unwrap_or(Temp);
			let Picked = Temp.join("fw-dialog-wpf-test.mp4").to_string_lossy().into_owned();
			CANNED.with(|C| *C.borrow_mut() = Some(crate::proto::Response { ok: true, paths: vec![Picked.clone()], filter_index: 1, windows: false }));
			unsafe { Dialog.Show(None).unwrap() };
			let (_, Path) = Got.borrow().clone().expect("OnFileOk ran and read the result");
			assert_eq!(Path, Picked, "the app gets the path picked in foldwick, not its own default name");
			let _ = unsafe { Dialog.cast::<IOleWindow>().unwrap().GetWindow() };

		}

		#[implement(IFileDialogEvents)]
		struct QtLike {
			folder: std::rc::Rc<RefCell<Option<String>>>,
			at_ok: std::rc::Rc<RefCell<Option<String>>>,
		}

		#[allow(non_snake_case)]
		impl IFileDialogEvents_Impl for QtLike_Impl {
			fn OnFileOk(&self, _: Ref<IFileDialog>) -> Result<()> {

				*self.at_ok.borrow_mut() = self.folder.borrow().clone();
				Ok(())

			}
			fn OnFolderChanging(&self, _: Ref<IFileDialog>, Folder: Ref<IShellItem>) -> Result<()> {

				let Path = unsafe { Folder.ok()?.GetDisplayName(SIGDN_FILESYSPATH)?.to_string()? };
				*self.folder.borrow_mut() = Some(Path);
				Ok(())

			}
			fn OnFolderChange(&self, _: Ref<IFileDialog>) -> Result<()> {
				Ok(())
			}
			fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> Result<()> {
				Ok(())
			}
			fn OnShareViolation(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
				Ok(FDESVR_DEFAULT)
			}
			fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> {
				Ok(())
			}
			fn OnOverwrite(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_OVERWRITE_RESPONSE> {
				Ok(FDEOR_DEFAULT)
			}
		}

		#[test]
		fn a_qt_app_is_told_the_folder_of_the_pick_before_on_file_ok() {

			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
			}
			let Temp = std::env::temp_dir();
			let Temp = Temp.canonicalize().map(|P| std::path::PathBuf::from(P.to_string_lossy().trim_start_matches(r"\\?\"))).unwrap_or(Temp);
			let Dir = Temp.join(format!("fw-dialog-qt-{}", std::process::id()));
			std::fs::create_dir_all(&Dir).unwrap();
			let DirS = Dir.to_string_lossy().into_owned();
			for FolderPicker in [true, false] {
				let Dialog: IFileOpenDialog = Dialog::new(false).unwrap().into();
				let (Folder, AtOk) = (std::rc::Rc::new(RefCell::new(None)), std::rc::Rc::new(RefCell::new(None)));
				let Sink: IFileDialogEvents = QtLike { folder: Folder.clone(), at_ok: AtOk.clone() }.into();
				unsafe {
					Dialog.Advise(&Sink).unwrap();
					if FolderPicker {
						Dialog.SetOptions(FOS_PICKFOLDERS).unwrap();
					}
				}
				let Picked = if FolderPicker { DirS.clone() } else { Dir.join("a file.txt").to_string_lossy().into_owned() };
				CANNED.with(|C| *C.borrow_mut() = Some(crate::proto::Response { ok: true, paths: vec![Picked], filter_index: 1, windows: false }));
				unsafe { Dialog.Show(None).unwrap() };
				assert_eq!(AtOk.borrow().as_deref(), Some(DirS.as_str()), "folder picker: {FolderPicker}");
			}
			let _ = std::fs::remove_dir_all(&Dir);

		}

		#[test]
		fn get_result_fails_when_many_files_are_picked() {

			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
			}
			let Temp = std::env::temp_dir();
			let Temp = Temp.canonicalize().map(|P| std::path::PathBuf::from(P.to_string_lossy().trim_start_matches(r"\\?\"))).unwrap_or(Temp);
			let Dir = Temp.join(format!("fw-dialog-many-{}", std::process::id()));
			std::fs::create_dir_all(&Dir).unwrap();
			let Paths: Vec<String> = ["one.dwg", "two.dwg"].iter().map(|Name| Dir.join(Name).to_string_lossy().into_owned()).collect();
			for Path in &Paths {
				std::fs::write(Path, b"x").unwrap();
			}
			for Count in [1, 2] {
				let Dialog: IFileOpenDialog = Dialog::new(false).unwrap().into();
				CANNED.with(|C| *C.borrow_mut() = Some(crate::proto::Response { ok: true, paths: Paths[..Count].to_vec(), filter_index: 1, windows: false }));
				unsafe { Dialog.Show(None).unwrap() };
				let One = unsafe { Dialog.cast::<IFileDialog>().unwrap().GetResult() };
				assert_eq!(One.is_ok(), Count == 1, "picked: {Count}");
				assert_eq!(unsafe { Dialog.GetResults().unwrap().GetCount().unwrap() }, Count as u32, "picked: {Count}");
			}
			let _ = std::fs::remove_dir_all(&Dir);

		}

		#[implement(IFileDialogEvents)]
		struct FolderTaker {
			folder_changes: std::rc::Rc<std::cell::Cell<usize>>,
			takes_folder: bool,
		}

		#[allow(non_snake_case)]
		impl IFileDialogEvents_Impl for FolderTaker_Impl {
			fn OnFileOk(&self, _: Ref<IFileDialog>) -> Result<()> {
				Ok(())
			}
			fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<()> {
				Ok(())
			}
			fn OnFolderChange(&self, _: Ref<IFileDialog>) -> Result<()> {

				self.folder_changes.set(self.folder_changes.get() + 1);
				Ok(())

			}
			fn OnSelectionChange(&self, Pfd: Ref<IFileDialog>) -> Result<()> {

				if self.takes_folder {
					let D = Pfd.ok()?;
					let Path = unsafe { D.GetCurrentSelection()?.GetDisplayName(SIGDN_FILESYSPATH)?.to_string()? };
					let Label = if std::path::Path::new(&Path).is_dir() { w!("Select Folder") } else { w!("Open") };
					unsafe { D.SetOkButtonLabel(Label)? };
				}
				Ok(())

			}
			fn OnShareViolation(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
				Ok(FDESVR_DEFAULT)
			}
			fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> {
				Ok(())
			}
			fn OnOverwrite(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_OVERWRITE_RESPONSE> {
				Ok(FDEOR_DEFAULT)
			}
		}

		#[test]
		fn a_pick_without_file_types_has_type_zero() {

			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
			}
			let Types = [COMDLG_FILTERSPEC { pszName: w!("Text"), pszSpec: w!("*.txt") }, COMDLG_FILTERSPEC { pszName: w!("All"), pszSpec: w!("*.*") }];
			let Picked = std::env::temp_dir().join("export.har").to_string_lossy().into_owned();
			for (Types, Answered, Expected) in [(&Types[..0], 1, 0), (&Types[..], 0, 1), (&Types[..], 2, 2)] {
				let Dialog: IFileSaveDialog = Dialog::new(true).unwrap().into();
				CANNED.with(|C| *C.borrow_mut() = Some(crate::proto::Response { ok: true, paths: vec![Picked.clone()], filter_index: Answered, windows: false }));
				unsafe {
					if !Types.is_empty() {
						Dialog.SetFileTypes(Types).unwrap();
					}
					Dialog.Show(None).unwrap();
					assert_eq!(Dialog.GetFileTypeIndex().unwrap(), Expected, "{} types, {Answered} answered", Types.len());
				}
			}

		}

		#[test]
		fn a_cancelled_pick_tells_no_folder_change_to_an_app_that_takes_a_folder() {

			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
			}
			for (TakesFolder, Told) in [(true, 0), (false, 1)] {
				let Dialog: IFileOpenDialog = Dialog::new(false).unwrap().into();
				let FolderChanges = std::rc::Rc::new(std::cell::Cell::new(0));
				let Sink: IFileDialogEvents = FolderTaker { folder_changes: FolderChanges.clone(), takes_folder: TakesFolder }.into();
				unsafe { Dialog.Advise(&Sink).unwrap() };
				CANNED.with(|C| *C.borrow_mut() = Some(crate::proto::Response { ok: false, paths: Vec::new(), filter_index: 1, windows: false }));
				let shown = unsafe { Dialog.Show(None) };
				assert!(shown.is_err(), "a cancel stays a cancel");
				assert_eq!(FolderChanges.get(), Told, "takes a folder: {TakesFolder}");
			}

		}

		#[test]
		fn request_extracts_folder_from_absolute_file_name() {

			unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
			}
			let D = Dialog::new(true).unwrap();
			let Folder = std::env::temp_dir().join(format!("fw-dialog-folder-{}", std::process::id()));
			std::fs::create_dir_all(&Folder).unwrap();
			let FullFile = Folder.join("project.aep");
			D.st.borrow_mut().file_name = FullFile.to_string_lossy().into_owned();
			let Req = D.request(HWND::default());
			assert_eq!(Req.folder, Some(Folder.to_string_lossy().into_owned()));
			assert_eq!(Req.file_name, "project.aep");
			let _ = std::fs::remove_dir_all(&Folder);

		}
	}

	const HOOKED_BY: [PCWSTR; 2] = [w!("SecurityEv_x64.dll"), w!("SecurityEv.dll")];

	const SHELL: [&str; 12] = [
		"explorer.exe",
		"sihost.exe",
		"ShellExperienceHost.exe",
		"StartMenuExperienceHost.exe",
		"ShellHost.exe",
		"SearchHost.exe",
		"SearchApp.exe",
		"TextInputHost.exe",
		"ApplicationFrameHost.exe",
		"RuntimeBroker.exe",
		"LockApp.exe",
		"taskhostw.exe",
	];

	fn is_shell(Exe: &str) -> bool {
		SHELL.iter().any(|S| Exe.eq_ignore_ascii_case(S))
	}

	fn hooked_by() -> Option<String> {
		HOOKED_BY.iter().find(|M| unsafe { GetModuleHandleW(**M) }.is_ok()).map(|M| wstr(M))
	}

	#[implement(IClassFactory)]
	struct Factory {
		save: bool,
	}

	impl IClassFactory_Impl for Factory_Impl {
		fn CreateInstance(&self, Outer: Ref<IUnknown>, Iid: *const GUID, Object: *mut *mut c_void) -> Result<()> {

			if Object.is_null() || Iid.is_null() {
				return Err(E_POINTER.into());
			}
			unsafe { *Object = std::ptr::null_mut() };
			if Outer.is_some() {
				return Err(CLASS_E_NOAGGREGATION.into());
			}
			let Exe = exe_name();
			let Listed = || {
				let Text = crate::proto::windows_apps_path().and_then(|P| std::fs::read_to_string(P).ok()).unwrap_or_default();
				crate::proto::keeps_windows_dialog(&Text, &Exe)
			};
			let EnvBypass = || crate::env_bypass_enabled(std::env::var("FOLDWICK_WINDOWS_DIALOG").ok().as_deref());
			if let Some(App) = EnvBypass()
				.then_some("FOLDWICK_WINDOWS_DIALOG")
				.or_else(|| Listed().then_some("built in or listed by the user"))
			{
				crate::log(&format!("create: {App}, Windows' dialog"));
				let Real = real_dialog(if self.save { &FileSaveDialog } else { &FileOpenDialog })?;
				return unsafe { Real.query(Iid, Object).ok() };
			}
			let Unk = make(self.save)?;
			unsafe { Unk.query(Iid, Object).ok() }

		}
		fn LockServer(&self, _lock: WBOOL) -> Result<()> {
			Ok(())
		}
	}

	#[unsafe(no_mangle)]
	pub unsafe extern "system" fn DllGetClassObject(Clsid: *const GUID, Iid: *const GUID, Out: *mut *mut c_void) -> HRESULT {

		if Clsid.is_null() || Iid.is_null() || Out.is_null() {
			return E_POINTER;
		}
		unsafe { *Out = std::ptr::null_mut() };
		let Save = match unsafe { *Clsid } {
			C if C == FileOpenDialog => false,
			C if C == FileSaveDialog => true,
			_ => return CLASS_E_CLASSNOTAVAILABLE,
		};
		if is_shell(&exe_name()) {
			return match comdlg32_class_object() {
				Ok(F) => unsafe { F(Clsid, Iid, Out) },
				Err(E) => E.code(),
			};
		}
		if let Some(M) = hooked_by() {
			crate::log(&format!("create: {M} is loaded, Windows' dialog class"));
			return match comdlg32_class_object() {
				Ok(F) => unsafe { F(Clsid, Iid, Out) },
				Err(E) => E.code(),
			};
		}
		let F: IClassFactory = Factory { save: Save }.into();
		unsafe { F.query(Iid, Out) }

	}

	#[unsafe(no_mangle)]
	pub extern "system" fn DllCanUnloadNow() -> HRESULT {
		S_FALSE
	}

	#[allow(dead_code)]
	const _: (HRESULT, HRESULT) = (S_OK, E_NOINTERFACE);
}

#[cfg(any(windows, test))]
pub(crate) fn env_bypass_enabled(Val: Option<&str>) -> bool {
	Val.map(str::trim).is_some_and(|V| V.eq_ignore_ascii_case("1") || V.eq_ignore_ascii_case("true") || V.eq_ignore_ascii_case("yes") || V.eq_ignore_ascii_case("on"))
}

#[cfg(test)]
mod tests {
	use super::env_bypass_enabled;

	#[test]
	fn env_bypass_parses_truthy_values_only() {

		assert!(env_bypass_enabled(Some("1")));
		assert!(env_bypass_enabled(Some(" true ")));
		assert!(env_bypass_enabled(Some("YES")));
		assert!(env_bypass_enabled(Some("On")));
		assert!(!env_bypass_enabled(None));
		assert!(!env_bypass_enabled(Some("")));
		assert!(!env_bypass_enabled(Some("0")));
		assert!(!env_bypass_enabled(Some("false")));

	}
}

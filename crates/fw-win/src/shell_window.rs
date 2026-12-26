use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{E_NOINTERFACE, E_NOTIMPL, HWND, LPARAM, RECT, S_FALSE, SHANDLE_PTR, VARIANT_BOOL, VARIANT_FALSE, VARIANT_TRUE, WPARAM};
use windows::Win32::System::Com::{
	CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO, IDispatch, IDispatch_Impl, IServiceProvider,
	IServiceProvider_Impl, ITypeInfo,
};
use windows::Win32::System::Ole::IOleWindow_Impl;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::Variant::{InitVariantFromBuffer, VARIANT};
use windows::Win32::UI::Controls::LPFNSVADDPROPSHEETPAGE;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
	FOLDERSETTINGS, ILCombine, ILFree, ILGetSize, IShellBrowser, IShellView, IShellView_Impl, IShellWindows, IWebBrowser_Impl, IWebBrowserApp, IWebBrowserApp_Impl, SHGetNameFromIDList,
	SHParseDisplayName, SIGDN_FILESYSPATH, SVSI_EDIT, SVSI_ENSUREVISIBLE, SVSI_FOCUSED, SVSI_SELECT, SWC_BROWSER, ShellWindows, _SVGIO,
};
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer, MSG, PostMessageW, SetTimer, TranslateMessage, WINDOW_STYLE, WM_APP, WM_TIMER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, BSTR, GUID, HRESULT, HSTRING, IUnknown, IUnknownImpl, Interface, PCWSTR, Ref, Result, implement, w};

#[implement(IWebBrowserApp, IServiceProvider, IShellView)]
struct ShellWindow {
	hwnd: HWND,
	folder: Vec<u8>,
	name: String,
	picked: Arc<Mutex<Option<PathBuf>>>,
}

fn not_impl<T>() -> Result<T> {
	Err(E_NOTIMPL.into())
}

impl IDispatch_Impl for ShellWindow_Impl {
	fn GetTypeInfoCount(&self) -> Result<u32> {
		Ok(0)
	}
	fn GetTypeInfo(&self, _: u32, _: u32) -> Result<ITypeInfo> {
		not_impl()
	}
	fn GetIDsOfNames(&self, _: *const GUID, _: *const PCWSTR, _: u32, _: u32, _: *mut i32) -> Result<()> {
		not_impl()
	}
	fn Invoke(&self, _: i32, _: *const GUID, _: u32, _: DISPATCH_FLAGS, _: *const DISPPARAMS, _: *mut VARIANT, _: *mut EXCEPINFO, _: *mut u32) -> Result<()> {
		not_impl()
	}
}

impl IWebBrowser_Impl for ShellWindow_Impl {
	fn GoBack(&self) -> Result<()> {
		not_impl()
	}
	fn GoForward(&self) -> Result<()> {
		not_impl()
	}
	fn GoHome(&self) -> Result<()> {
		not_impl()
	}
	fn GoSearch(&self) -> Result<()> {
		not_impl()
	}
	fn Navigate(&self, _: &BSTR, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT, _: *const VARIANT) -> Result<()> {
		not_impl()
	}
	fn Refresh(&self) -> Result<()> {
		Ok(())
	}
	fn Refresh2(&self, _: *const VARIANT) -> Result<()> {
		Ok(())
	}
	fn Stop(&self) -> Result<()> {
		Ok(())
	}
	fn Application(&self) -> Result<IDispatch> {
		self.to_interface::<IWebBrowserApp>().cast()
	}
	fn Parent(&self) -> Result<IDispatch> {
		self.to_interface::<IWebBrowserApp>().cast()
	}
	fn Container(&self) -> Result<IDispatch> {
		not_impl()
	}
	fn Document(&self) -> Result<IDispatch> {

		crate::handover::trace("shell window: the shell asked for its document");
		self.to_interface::<IWebBrowserApp>().cast()

	}
	fn TopLevelContainer(&self) -> Result<VARIANT_BOOL> {
		Ok(VARIANT_TRUE)
	}
	fn Type(&self) -> Result<BSTR> {
		Ok(BSTR::from("File Folder"))
	}
	fn Left(&self) -> Result<i32> {
		Ok(0)
	}
	fn SetLeft(&self, _: i32) -> Result<()> {
		Ok(())
	}
	fn Top(&self) -> Result<i32> {
		Ok(0)
	}
	fn SetTop(&self, _: i32) -> Result<()> {
		Ok(())
	}
	fn Width(&self) -> Result<i32> {
		Ok(0)
	}
	fn SetWidth(&self, _: i32) -> Result<()> {
		Ok(())
	}
	fn Height(&self) -> Result<i32> {
		Ok(0)
	}
	fn SetHeight(&self, _: i32) -> Result<()> {
		Ok(())
	}
	fn LocationName(&self) -> Result<BSTR> {
		Ok(BSTR::from(self.name.as_str()))
	}
	fn LocationURL(&self) -> Result<BSTR> {
		not_impl()
	}
	fn Busy(&self) -> Result<VARIANT_BOOL> {
		Ok(VARIANT_FALSE)
	}
}

impl IWebBrowserApp_Impl for ShellWindow_Impl {
	fn Quit(&self) -> Result<()> {
		Ok(())
	}
	fn ClientToWindow(&self, _: *mut i32, _: *mut i32) -> Result<()> {
		not_impl()
	}
	fn PutProperty(&self, _: &BSTR, _: &VARIANT) -> Result<()> {
		not_impl()
	}
	fn GetProperty(&self, _: &BSTR) -> Result<VARIANT> {
		not_impl()
	}
	fn Name(&self) -> Result<BSTR> {
		Ok(BSTR::from("foldwick"))
	}
	fn HWND(&self) -> Result<SHANDLE_PTR> {
		Ok(SHANDLE_PTR(self.hwnd.0 as isize))
	}
	fn FullName(&self) -> Result<BSTR> {
		not_impl()
	}
	fn Path(&self) -> Result<BSTR> {
		not_impl()
	}
	fn Visible(&self) -> Result<VARIANT_BOOL> {
		Ok(VARIANT_TRUE)
	}
	fn SetVisible(&self, _: VARIANT_BOOL) -> Result<()> {
		Ok(())
	}
	fn StatusBar(&self) -> Result<VARIANT_BOOL> {
		Ok(VARIANT_FALSE)
	}
	fn SetStatusBar(&self, _: VARIANT_BOOL) -> Result<()> {
		Ok(())
	}
	fn StatusText(&self) -> Result<BSTR> {
		Ok(BSTR::new())
	}
	fn SetStatusText(&self, _: &BSTR) -> Result<()> {
		Ok(())
	}
	fn ToolBar(&self) -> Result<i32> {
		Ok(0)
	}
	fn SetToolBar(&self, _: i32) -> Result<()> {
		Ok(())
	}
	fn MenuBar(&self) -> Result<VARIANT_BOOL> {
		Ok(VARIANT_FALSE)
	}
	fn SetMenuBar(&self, _: VARIANT_BOOL) -> Result<()> {
		Ok(())
	}
	fn FullScreen(&self) -> Result<VARIANT_BOOL> {
		Ok(VARIANT_FALSE)
	}
	fn SetFullScreen(&self, _: VARIANT_BOOL) -> Result<()> {
		Ok(())
	}
}

impl IServiceProvider_Impl for ShellWindow_Impl {
	fn QueryService(&self, Service: *const GUID, Riid: *const GUID, Ppv: *mut *mut core::ffi::c_void) -> Result<()> {

		let Unk: IUnknown = self.to_interface::<IShellView>().cast()?;
		let R = unsafe { Unk.query(Riid, Ppv).ok() };
		if crate::handover::tracing() {
			let G = |P: *const GUID| if P.is_null() { "-".to_string() } else { format!("{:?}", unsafe { *P }) };
			crate::handover::trace(&format!("shell window: the shell asked for service {} as {}: {}", G(Service), G(Riid), if R.is_ok() { "given" } else { "not given" }));
		}
		R

	}
}

impl IOleWindow_Impl for ShellWindow_Impl {
	fn GetWindow(&self) -> Result<HWND> {
		Ok(self.hwnd)
	}
	fn ContextSensitiveHelp(&self, _: BOOL) -> Result<()> {
		not_impl()
	}
}

impl IShellView_Impl for ShellWindow_Impl {
	fn TranslateAccelerator(&self, _: *const MSG) -> HRESULT {
		S_FALSE
	}
	fn EnableModeless(&self, _: BOOL) -> Result<()> {
		Ok(())
	}
	fn UIActivate(&self, _: u32) -> Result<()> {
		Ok(())
	}
	fn Refresh(&self) -> Result<()> {
		Ok(())
	}
	fn CreateViewWindow(&self, _: Ref<IShellView>, _: *const FOLDERSETTINGS, _: Ref<IShellBrowser>, _: *const RECT) -> Result<HWND> {
		not_impl()
	}
	fn DestroyViewWindow(&self) -> Result<()> {
		Ok(())
	}
	fn GetCurrentInfo(&self) -> Result<FOLDERSETTINGS> {
		Ok(FOLDERSETTINGS::default())
	}
	fn AddPropertySheetPages(&self, _: u32, _: LPFNSVADDPROPSHEETPAGE, _: LPARAM) -> Result<()> {
		not_impl()
	}
	fn SaveViewState(&self) -> Result<()> {
		Ok(())
	}
	fn SelectItem(&self, Item: *const ITEMIDLIST, Flags: u32) -> Result<()> {

		let Wanted = (SVSI_SELECT.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0 | SVSI_EDIT.0) as u32;
		crate::handover::trace(&format!("shell window: SelectItem, flags {Flags:#x}, item {}", if Item.is_null() { "none" } else { "given" }));
		if Item.is_null() || Flags & Wanted == 0 {
			return Ok(());
		}
		unsafe {
			let Full = ILCombine(Some(self.folder.as_ptr().cast()), Some(Item));
			if Full.is_null() {
				return Ok(());
			}
			let Name = SHGetNameFromIDList(Full, SIGDN_FILESYSPATH);
			ILFree(Some(Full));
			if let Ok(Name) = Name {
				let path = Name.to_string().ok().map(PathBuf::from);
				CoTaskMemFree(Some(Name.0 as *const _));
				if let Some(path) = path {
					*self.picked.lock().unwrap_or_else(|E| E.into_inner()) = Some(path);
					let _ = PostMessageW(Some(self.hwnd), WM_PICKED, WPARAM(0), LPARAM(0));
				}
			}
		}
		Ok(())

	}
	fn GetItemObject(&self, _: &_SVGIO, _: *const GUID, Ppv: *mut *mut core::ffi::c_void) -> Result<()> {

		if !Ppv.is_null() {
			unsafe { *Ppv = std::ptr::null_mut() };
		}
		Err(E_NOINTERFACE.into())

	}
}

pub fn wait_for_select(Folder: &Path, Wait: Duration) -> Option<PathBuf> {
	unsafe {
		let Init = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
		let R = register_and_wait(Folder, Wait);
		if Init {
			CoUninitialize();
		}
		R
	}
}

unsafe fn id_lists(Folder: &Path) -> Vec<Vec<u8>> {
	unsafe {
		let Name = HSTRING::from(Folder.as_os_str());
		let mut Out: Vec<Vec<u8>> = Vec::new();
		let mut Take = |Pidl: *mut ITEMIDLIST| {
			if !Pidl.is_null() {
				let Bytes = std::slice::from_raw_parts(Pidl as *const u8, ILGetSize(Some(Pidl)) as usize).to_vec();
				CoTaskMemFree(Some(Pidl as *const _));
				if !Out.contains(&Bytes) {
					Out.push(Bytes);
				}
			}
		};
		let mut Parsed: *mut ITEMIDLIST = std::ptr::null_mut();
		if SHParseDisplayName(&Name, None, &mut Parsed, 0, None).is_ok() {
			Take(Parsed);
		}
		Take(windows::Win32::UI::Shell::ILCreateFromPathW(&Name));
		Out
	}
}

unsafe fn register_and_wait(Folder: &Path, Wait: Duration) -> Option<PathBuf> {
	unsafe {
		let Lists = id_lists(Folder);
		if Lists.is_empty() {
			return None;
		}
		let Picked = Arc::new(Mutex::new(None));
		let Name = Folder.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_else(|| Folder.to_string_lossy().into_owned());
		let Windows: IShellWindows = match CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) {
			Ok(W) => W,
			Err(E) => {
				crate::handover::trace(&format!("shell window: no window list: {E}"));
				return None;
			}
		};
		let mut Held: Vec<(HWND, IWebBrowserApp, Option<i32>)> = Vec::new();
		for Bytes in &Lists {
			let Ok(Location) = InitVariantFromBuffer(Bytes.as_ptr().cast(), Bytes.len() as u32) else { continue };
			let Ok(Hwnd) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!("foldwick shell window"), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, None, None) else { continue };
			let App: IWebBrowserApp = ShellWindow { hwnd: Hwnd, folder: Bytes.clone(), name: Name.clone(), picked: Picked.clone() }.into();
			let Registered = (|| -> Result<i32> {
				let Empty = VARIANT::default();
				Windows.RegisterPending(GetCurrentThreadId() as i32, &Location, &Empty, SWC_BROWSER)?;
				let Dispatch: IDispatch = App.cast()?;
				let Cookie = Windows.Register(&Dispatch, Hwnd.0 as isize as i32, SWC_BROWSER)?;
				Windows.OnNavigate(Cookie, &Location)?;
				Ok(Cookie)
			})();
			match &Registered {
				Ok(_) => {
					crate::handover::trace(&format!("shell window: registered for {} (ID list of {} bytes)", Folder.display(), Bytes.len()));
					if crate::handover::tracing() {
						let mut Found = 0i32;
						let Empty = VARIANT::default();
						let Seen = Windows.FindWindowSW(&Location, &Empty, SWC_BROWSER, &mut Found, windows::Win32::UI::Shell::SWFO_NEEDDISPATCH);
						crate::handover::trace(&format!("shell window: found again by that ID list: {}", if Seen.is_ok() { "yes" } else { "no" }));
					}
				}
				Err(E) => {
					log::warn!("shell window for {}: {E}", Folder.display());
					crate::handover::trace(&format!("shell window: registration for {} ({} bytes) failed: {E}", Folder.display(), Bytes.len()));
				}
			}
			Held.push((Hwnd, App, Registered.ok()));
		}
		if let Some(&(Main, _, _)) = Held.iter().find(|H| H.2.is_some()) {
			SetTimer(Some(Main), 1, Wait.as_millis().min(u32::MAX as u128) as u32, None);
			let mut Msg = MSG::default();
			while GetMessageW(&mut Msg, None, 0, 0).0 > 0 {
				let Ours = Held.iter().any(|H| H.0 == Msg.hwnd);
				if Ours && (Msg.message == WM_PICKED || (Msg.hwnd == Main && Msg.message == WM_TIMER)) {
					break;
				}
				let _ = TranslateMessage(&Msg);
				DispatchMessageW(&Msg);
			}
			let _ = KillTimer(Some(Main), 1);
		}
		for (Hwnd, App, Cookie) in Held {
			if let Some(c) = Cookie {
				let _ = Windows.Revoke(c);
			}
			let _ = DestroyWindow(Hwnd);
			drop(App);
		}
		let Got = Picked.lock().unwrap_or_else(|E| E.into_inner()).take();
		crate::handover::trace(if Got.is_some() { "shell window: an item to select came" } else { "shell window: no item came before the wait ended" });
		Got
	}
}

const WM_PICKED: u32 = WM_APP + 1;

#[cfg(test)]
mod tests {
	use super::*;
	use windows::Win32::System::Com::IServiceProvider;
	use windows::Win32::UI::Shell::{IFolderView, SWFO_NEEDDISPATCH};

	#[test]
	#[ignore]
	fn desktop_pidls() {

		use windows::Win32::UI::Shell::{ILClone, ILIsEqual, ILRemoveLastID};
		let File = PathBuf::from(std::env::var("FW_DESKTOP_FILE").unwrap());
		let Dir = File.parent().unwrap().to_path_buf();
		unsafe {
			let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
			let Parse = |P: &Path| {
				let mut Pidl: *mut ITEMIDLIST = std::ptr::null_mut();
				SHParseDisplayName(&HSTRING::from(P.as_os_str()), None, &mut Pidl, 0, None).unwrap();
				Pidl
			};
			let (F, D) = (Parse(&File), Parse(&Dir));
			let Parent = ILClone(F);
			let _ = ILRemoveLastID(Some(Parent));
			println!("file pidl {} bytes, its parent {} bytes, the folder {} bytes, parent == folder: {}", ILGetSize(Some(F)), ILGetSize(Some(Parent)), ILGetSize(Some(D)), ILIsEqual(Parent, D).as_bool());
		}

	}

	#[test]
	fn the_shell_finds_the_window_and_selection_arrives() {
		shell_select_round(false);
	}

	#[test]
	fn the_shell_finds_the_window_by_chromiums_id_list_too() {
		shell_select_round(true);
	}

	fn shell_select_round(Chromium: bool) {

		if crate::engine_guard::not_run_without_shell("shell_window::tests::shell_select_round") {
			return;
		}
		let Dir = std::env::temp_dir().join(format!("fw-shellwin-{}-{Chromium}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Dir = std::fs::canonicalize(&Dir).map(|P| std::path::PathBuf::from(P.to_string_lossy().trim_start_matches(r"\\?\"))).unwrap_or(Dir);
		let File = Dir.join("rapor ü.txt");
		std::fs::write(&File, b"x").unwrap();
		let D = Dir.clone();
		let T0 = std::time::Instant::now();
		let Waiter = std::thread::spawn(move || (wait_for_select(&D, Duration::from_secs(10)), T0.elapsed()));
		let Shell = std::thread::spawn({
			let Dir = Dir.clone();
			move || unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
				let Windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).unwrap();
				let Pidl = if Chromium {
					windows::Win32::UI::Shell::ILCreateFromPathW(&HSTRING::from(Dir.as_os_str()))
				} else {
					let mut Pidl: *mut ITEMIDLIST = std::ptr::null_mut();
					SHParseDisplayName(&HSTRING::from(Dir.as_os_str()), None, &mut Pidl, 0, None).unwrap();
					Pidl
				};
				let Loc = InitVariantFromBuffer(Pidl as *const _, ILGetSize(Some(Pidl))).unwrap();
				let Empty = VARIANT::default();
				let mut Found = None;
				for _ in 0..100 {
					let mut Hwnd = 0i32;
					if let Ok(Disp) = Windows.FindWindowSW(&Loc, &Empty, SWC_BROWSER, &mut Hwnd, SWFO_NEEDDISPATCH) {
						Found = Some(Disp);
						break;
					}
					std::thread::sleep(Duration::from_millis(50));
				}
				let Disp = Found.expect("registered window found");
				let App: IWebBrowserApp = Disp.cast().unwrap();
				let Doc = App.Document().unwrap();
				let Sp: IServiceProvider = Doc.cast().unwrap();
				let View: IShellView = Sp.QueryService::<IShellView>(&IFolderView::IID).unwrap();
				let mut Fpidl: *mut ITEMIDLIST = std::ptr::null_mut();
				if Chromium {
					Fpidl = windows::Win32::UI::Shell::ILCreateFromPathW(&HSTRING::from(Dir.join("rapor ü.txt").as_os_str()));
				} else {
					SHParseDisplayName(&HSTRING::from(Dir.join("rapor ü.txt").as_os_str()), None, &mut Fpidl, 0, None).unwrap();
				}
				let Child = windows::Win32::UI::Shell::ILFindLastID(Fpidl);
				View.SelectItem(Child, (SVSI_SELECT.0 | SVSI_ENSUREVISIBLE.0 | SVSI_FOCUSED.0) as u32).unwrap();
				CoTaskMemFree(Some(Pidl as *const _));
				CoTaskMemFree(Some(Fpidl as *const _));
				CoUninitialize();
			}
		});
		Shell.join().unwrap();
		let (Got, Took) = Waiter.join().unwrap();
		eprintln!("selection after {Took:?}");
		assert!(Took < Duration::from_secs(5), "{Took:?}");
		let _ = std::fs::remove_dir_all(&Dir);
		assert_eq!(Got.as_deref().map(|P| P.to_string_lossy().to_lowercase()), Some(File.to_string_lossy().to_lowercase()));

	}

	#[test]
	#[ignore]
	fn probe_lookup_by_ilcreatefrompath() {

		let Plain = std::env::temp_dir().join(format!("fw-shellwin-probe-{}", std::process::id()));
		std::fs::create_dir_all(&Plain).unwrap();
		for Dir in [PathBuf::from(std::env::var("USERPROFILE").unwrap()).join("Downloads"), Plain.clone()] {
			let D = Dir.clone();
			let Waiter = std::thread::spawn(move || wait_for_select(&D, Duration::from_secs(3)));
			let Found = unsafe {
				let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
				let Windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).unwrap();
				let Lookups = [("ILCreateFromPathW", windows::Win32::UI::Shell::ILCreateFromPathW(&HSTRING::from(Dir.as_os_str()))), ("SHParseDisplayName", {
					let mut P: *mut ITEMIDLIST = std::ptr::null_mut();
					SHParseDisplayName(&HSTRING::from(Dir.as_os_str()), None, &mut P, 0, None).unwrap();
					P
				})];
				let mut Out = Vec::new();
				std::thread::sleep(Duration::from_millis(300));
				for (How, Pidl) in Lookups {
					let Loc = InitVariantFromBuffer(Pidl as *const _, ILGetSize(Some(Pidl))).unwrap();
					let Empty = VARIANT::default();
					let mut Hwnd = 0i32;
					let IsOk = Windows.FindWindowSW(&Loc, &Empty, SWC_BROWSER, &mut Hwnd, SWFO_NEEDDISPATCH).is_ok();
					Out.push(format!("{How} ({} bytes): {}", ILGetSize(Some(Pidl)), if IsOk { "found" } else { "NOT found" }));
					CoTaskMemFree(Some(Pidl as *const _));
				}
				Out
			};
			let _ = Waiter.join();
			println!("{}: {}", Dir.display(), Found.join(", "));
		}
		let _ = std::fs::remove_dir_all(&Plain);

	}
}

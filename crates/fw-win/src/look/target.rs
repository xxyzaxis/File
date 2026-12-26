use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IDataObject, IDispatch, IServiceProvider};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
	CSIDL_DESKTOP, IShellBrowser, IShellItemArray, IShellWindows, SHCreateShellItemArrayFromDataObject, SID_STopLevelBrowser,
	SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, SVGIO_SELECTION, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
	FindWindowExW, GA_ROOT, GUI_CARETBLINKING, GUI_INMENUMODE, GUI_POPUPMENUMODE, GUITHREADINFO, GetAncestor, GetClassNameW,
	GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId,
};
use windows::core::{Interface, PCWSTR};

use crate::wide::wide;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind { Explorer, Desktop, Dialog, Everything, DirectoryOpus, None }

pub fn classify(Class: &str, _title: &str, HasShellView: bool, HasDuiView: bool) -> TargetKind {
	match Class {
		"CabinetWClass" | "ExploreWClass" => TargetKind::Explorer,
		"Progman" | "WorkerW" if HasShellView => TargetKind::Desktop,
		"#32770" if HasDuiView => TargetKind::Dialog,
		"dopus.lister" => TargetKind::DirectoryOpus,
		C if C.starts_with("EVERYTHING") => TargetKind::Everything,
		_ => TargetKind::None,
	}
}

pub(crate) fn class_of(H: HWND) -> String {

	let mut Buf = [0u16; 256];
	let N = unsafe { GetClassNameW(H, &mut Buf) };
	String::from_utf16_lossy(&Buf[..N.max(0) as usize])

}

fn child(Parent: HWND, Class: &str) -> Option<HWND> {

	let C = wide(Class);
	unsafe { FindWindowExW(Some(Parent), None, PCWSTR(C.as_ptr()), PCWSTR::null()) }.ok().filter(|H| !H.is_invalid())

}

pub fn foreground_target() -> (TargetKind, isize) {

	let H = unsafe { GetForegroundWindow() };
	if H.is_invalid() {
		return (TargetKind::None, 0);
	}
	let Class = class_of(H);
	let ShellView = matches!(Class.as_str(), "Progman" | "WorkerW") && child(H, "SHELLDLL_DefView").is_some();
	let Dui = Class == "#32770" && child(H, "DUIViewWndClassName").is_some();
	(classify(&Class, "", ShellView, Dui), H.0 as isize)

}

pub fn is_typing(Hwnd: isize) -> bool {

	let H = HWND(Hwnd as *mut _);
	let Tid = unsafe { GetWindowThreadProcessId(H, None) };
	if Tid == 0 {
		return false;
	}
	let mut Info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
	if unsafe { GetGUIThreadInfo(Tid, &mut Info) }.is_err() {
		return false;
	}
	if !Info.hwndCaret.is_invalid() || (Info.flags.0 & (GUI_CARETBLINKING.0 | GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0)) != 0 {
		return true;
	}
	!Info.hwndFocus.is_invalid() && class_of(Info.hwndFocus) == "Windows.UI.Core.CoreWindow"

}

fn browser_of(Disp: &IDispatch) -> Option<IShellBrowser> {

	let Sp: IServiceProvider = Disp.cast().ok()?;
	unsafe { Sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) }.ok()

}

fn explorer_browser(Windows: &IShellWindows, Hwnd: HWND) -> Option<IShellBrowser> {

	let Tab = child(Hwnd, "ShellTabWindowClass");
	let Count = unsafe { Windows.Count() }.ok()?;
	let mut Fallback = None;
	for I in 0..Count {
		let Ok(Disp) = (unsafe { Windows.Item(&VARIANT::from(I)) }) else { continue };
		let Some(B) = browser_of(&Disp) else { continue };
		let Ok(Bh) = (unsafe { B.GetWindow() }) else { continue };
		if Some(Bh) == Tab {
			return Some(B);
		}
		if Bh == Hwnd || unsafe { GetAncestor(Bh, GA_ROOT) } == Hwnd {
			Fallback.get_or_insert(B);
		}
	}
	Fallback

}

fn desktop_browser(Windows: &IShellWindows) -> Option<IShellBrowser> {

	let Loc = VARIANT::from(CSIDL_DESKTOP as i32);
	let Empty = VARIANT::default();
	let mut H = 0i32;
	let Disp = unsafe { Windows.FindWindowSW(&Loc, &Empty, SWC_DESKTOP, &mut H, SWFO_NEEDDISPATCH) }.ok()?;
	browser_of(&Disp)

}

pub fn selected_path(Kind: TargetKind, Hwnd: isize) -> Option<PathBuf> {

	let Windows: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }.ok()?;
	let Browser = match Kind {
		TargetKind::Explorer => explorer_browser(&Windows, HWND(Hwnd as *mut _))?,
		TargetKind::Desktop => desktop_browser(&Windows)?,
		_ => return None,
	};
	let View = unsafe { Browser.QueryActiveShellView() }.ok()?;
	first_selected(&View)

}

pub fn explorer_place(Hwnd: isize) -> Option<crate::explorer_catch::Caught> {
	match explorer_place_now(Hwnd) {
		ExplorerPlace::Folder(C) => Some(C),
		_ => None,
	}
}

pub enum ExplorerPlace {
	NotReady,
	Elsewhere,
	Folder(crate::explorer_catch::Caught),
}

pub fn explorer_place_now(Hwnd: isize) -> ExplorerPlace {

	use windows::Win32::UI::Shell::{IFolderView, IPersistFolder2, SHGetNameFromIDList};
	let Read = || -> Option<(windows::Win32::UI::Shell::IShellView, *mut windows::Win32::UI::Shell::Common::ITEMIDLIST)> {
		let Windows: IShellWindows = unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_ALL) }.ok()?;
		let Browser = explorer_browser(&Windows, HWND(Hwnd as *mut _))?;
		let View = unsafe { Browser.QueryActiveShellView() }.ok()?;
		let Fv: IFolderView = View.cast().ok()?;
		let Pf: IPersistFolder2 = unsafe { Fv.GetFolder() }.ok()?;
		let Pidl = unsafe { Pf.GetCurFolder() }.ok()?;
		Some((View, Pidl))
	};
	let Some((View, Pidl)) = Read() else { return ExplorerPlace::NotReady };
	let Name = unsafe { SHGetNameFromIDList(Pidl, SIGDN_FILESYSPATH) };
	unsafe { CoTaskMemFree(Some(Pidl as *const _)) };
	let Ok(Name) = Name else { return ExplorerPlace::Elsewhere };
	let Folder = unsafe { Name.to_string() }.ok();
	unsafe { CoTaskMemFree(Some(Name.0 as *const _)) };
	match Folder.filter(|S| !S.is_empty()) {
		Some(F) => ExplorerPlace::Folder(crate::explorer_catch::Caught { folder: PathBuf::from(F), selected: first_selected(&View) }),
		None => ExplorerPlace::Elsewhere,
	}

}

pub fn open_explorer_folders() -> Vec<PathBuf> {

	use windows::Win32::UI::Shell::{IFolderView, IPersistFolder2, SHGetNameFromIDList};
	crate::shell::ensure_com();
	let Ok(Windows) = (unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) }) else {
		return Vec::new();
	};
	let Ok(Count) = (unsafe { Windows.Count() }) else {
		return Vec::new();
	};
	let mut Out: Vec<PathBuf> = Vec::new();
	for I in 0..Count {
		let Ok(Disp) = (unsafe { Windows.Item(&VARIANT::from(I)) }) else { continue };
		let Some(Browser) = browser_of(&Disp) else { continue };
		let Ok(View) = (unsafe { Browser.QueryActiveShellView() }) else { continue };
		let Ok(Fv) = View.cast::<IFolderView>() else { continue };
		let Ok(Pf) = (unsafe { Fv.GetFolder::<IPersistFolder2>() }) else { continue };
		let Ok(Pidl) = (unsafe { Pf.GetCurFolder() }) else { continue };
		let Name = unsafe { SHGetNameFromIDList(Pidl, SIGDN_FILESYSPATH) };
		unsafe { CoTaskMemFree(Some(Pidl as *const _)) };
		let Ok(Name) = Name else { continue };
		let Folder = unsafe { Name.to_string() }.ok();
		unsafe { CoTaskMemFree(Some(Name.0 as *const _)) };
		let Some(F) = Folder.filter(|S| !S.is_empty()) else { continue };
		let P = PathBuf::from(F);
		if !Out.iter().any(|O| O.as_os_str().eq_ignore_ascii_case(P.as_os_str())) {
			Out.push(P);
		}
	}
	Out

}

fn first_selected(View: &windows::Win32::UI::Shell::IShellView) -> Option<PathBuf> {

	let Data: IDataObject = unsafe { View.GetItemObject(SVGIO_SELECTION) }.ok()?;
	let Items: IShellItemArray = unsafe { SHCreateShellItemArrayFromDataObject(&Data) }.ok()?;
	if unsafe { Items.GetCount() }.ok()? == 0 {
		return None;
	}
	let Item = unsafe { Items.GetItemAt(0) }.ok()?;
	for Sigdn in [SIGDN_FILESYSPATH, SIGDN_DESKTOPABSOLUTEPARSING] {
		if let Ok(P) = unsafe { Item.GetDisplayName(Sigdn) } {
			let S = unsafe { P.to_string() }.ok();
			unsafe { CoTaskMemFree(Some(P.0 as *const _)) };
			if let Some(S) = S.filter(|S| !S.is_empty()) {
				return Some(PathBuf::from(S));
			}
		}
	}
	None

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn classify_windows() {

		assert_eq!(classify("CabinetWClass", "Belgeler", false, false), TargetKind::Explorer);
		assert_eq!(classify("Progman", "", true, false), TargetKind::Desktop);
		assert_eq!(classify("WorkerW", "", true, false), TargetKind::Desktop);
		assert_eq!(classify("WorkerW", "", false, false), TargetKind::None);
		assert_eq!(classify("#32770", "Farklı Kaydet", false, true), TargetKind::Dialog);
		assert_eq!(classify("dopus.lister", "", false, false), TargetKind::DirectoryOpus);
		assert_eq!(classify("EVERYTHING", "", false, false), TargetKind::Everything);
		assert_eq!(classify("Notepad", "", false, false), TargetKind::None);

	}

	#[test]
	#[ignore = "opens an Explorer window on a scratch folder"]
	fn reads_explorer_selection() {

		use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
		crate::shell::ensure_com();
		let Dir = std::env::temp_dir().join(format!("fw-look-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("a.txt");
		std::fs::write(&File, b"x").unwrap();
		std::process::Command::new("explorer.exe").arg(format!("/select,{}", File.display())).spawn().unwrap();
		let Start = std::time::Instant::now();
		let mut Got = None;
		while Start.elapsed().as_secs() < 15 && Got.is_none() {
			std::thread::sleep(std::time::Duration::from_millis(300));
			let (Kind, H) = foreground_target();
			if Kind == TargetKind::Explorer && selected_path(Kind, H).as_deref() == Some(File.as_path()) {
				Got = Some(H);
			}
		}
		let H = Got.expect("Explorer selection not read");
		unsafe {
			let _ = PostMessageW(Some(HWND(H as *mut _)), WM_CLOSE, Default::default(), Default::default());
		}
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

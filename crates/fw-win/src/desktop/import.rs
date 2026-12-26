use std::path::{Path, PathBuf};

use fw_core::desktop::import::{ImportFailure, RawPosition};
use fw_core::desktop::items::{FolderOrigin, ItemId};
use fw_core::desktop::virtuals::VirtualKind;
use fw_core::desktop::wallpaper::normalise_path;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, IServiceProvider};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::{
	IEnumIDList, IFolderView, IFolderView2, IShellBrowser, IShellFolder, IShellWindows, SHGDN_FORPARSING, SID_STopLevelBrowser, SVGIO_ALLVIEW, ShellWindows, StrRetToStrW, SWC_DESKTOP,
	SWFO_NEEDDISPATCH,
};
use windows::core::PWSTR;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExplorerPositions {
	pub positions: Vec<RawPosition>,
	pub total: usize,
	pub unmapped: usize,
	pub spacing: Option<(i32, i32)>,
	pub icon_px: Option<i32>,
}

pub fn classify(Parsing: &str, UserDir: Option<&Path>, PublicDir: Option<&Path>) -> Option<ItemId> {

	let P = Parsing.trim();
	if P.starts_with("::{") {
		return VirtualKind::from_clsid(P).map(ItemId::virtual_item);
	}
	let path = PathBuf::from(P.replace('/', "\\"));
	let Parent = normalise_path(path.parent()?).trim_end_matches('\\').to_string();
	let Name = path.file_name()?.to_str()?;
	for (Origin, Dir) in [(FolderOrigin::User, UserDir), (FolderOrigin::Public, PublicDir)] {
		if let Some(D) = Dir
			&& normalise_path(D).trim_end_matches('\\') == Parent
		{
			return Some(ItemId::file(Origin, Name));
		}
	}
	None

}

fn take(P: PWSTR) -> String {

	if P.is_null() {
		return String::new();
	}
	let S = unsafe { P.to_string() }.unwrap_or_default();
	unsafe { CoTaskMemFree(Some(P.0 as *const _)) };
	S

}

fn com(Step: &str, E: windows::core::Error) -> ImportFailure {
	ImportFailure::Com(format!("{Step}: {E}"))
}

fn read_on_shell_thread(UserDir: Option<PathBuf>, PublicDir: Option<PathBuf>) -> Result<ExplorerPositions, ImportFailure> {
	unsafe {
		let Windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).map_err(|E| com("CoCreateInstance(ShellWindows)", E))?;
		let Loc = VARIANT::from(0i32);
		let Root = VARIANT::default();
		let mut Hwnd = 0i32;
		let Disp = Windows.FindWindowSW(&Loc, &Root, SWC_DESKTOP, &mut Hwnd, SWFO_NEEDDISPATCH).map_err(|_| ImportFailure::NoExplorerDesktop)?;
		let Sp: IServiceProvider = windows::core::Interface::cast(&Disp).map_err(|E| com("IServiceProvider", E))?;
		let Browser: IShellBrowser = Sp.QueryService(&SID_STopLevelBrowser).map_err(|E| com("QueryService(top level browser)", E))?;
		let View = Browser.QueryActiveShellView().map_err(|E| com("QueryActiveShellView", E))?;
		let Fv: IFolderView = windows::core::Interface::cast(&View).map_err(|E| com("IFolderView", E))?;
		let Folder: IShellFolder = Fv.GetFolder().map_err(|E| com("IFolderView::GetFolder", E))?;
		let En: IEnumIDList = Fv.Items(SVGIO_ALLVIEW).map_err(|E| com("IFolderView::Items", E))?;

		let mut Out = ExplorerPositions::default();
		let mut Sp = windows::Win32::Foundation::POINT::default();
		if Fv.GetSpacing(&mut Sp).is_ok() && Sp.x > 0 && Sp.y > 0 {
			Out.spacing = Some((Sp.x, Sp.y));
		}
		if let Ok(Fv2) = windows::core::Interface::cast::<IFolderView2>(&View) {
			let (mut Mode, mut Icon) = (Default::default(), 0i32);
			if Fv2.GetViewModeAndIconSize(&mut Mode, &mut Icon).is_ok() && Icon > 0 {
				Out.icon_px = Some(Icon);
			}
		}
		loop {
			let mut Batch = [std::ptr::null_mut::<ITEMIDLIST>(); 32];
			let mut Got = 0u32;
			let Hr = En.Next(&mut Batch, Some(&mut Got));
			for &Pidl in Batch.iter().take(Got as usize) {
				Out.total += 1;
				let Named = (|| {
					let mut Sr = STRRET::default();
					Folder.GetDisplayNameOf(Pidl, SHGDN_FORPARSING, &mut Sr).ok()?;
					let mut Ws = PWSTR::null();
					StrRetToStrW(&mut Sr, Some(Pidl), &mut Ws).ok()?;
					classify(&take(Ws), UserDir.as_deref(), PublicDir.as_deref())
				})();
				match (Named, Fv.GetItemPosition(Pidl)) {
					(Some(Id), Ok(Pt)) => Out.positions.push(RawPosition { id: Id, x: Pt.x, y: Pt.y }),
					_ => Out.unmapped += 1,
				}
				CoTaskMemFree(Some(Pidl as *const _));
			}
			if Hr.0 != 0 || Got == 0 {
				break;
			}
		}
		if Out.total == 0 {
			return Err(ImportFailure::NoItems);
		}
		Ok(Out)
	}
}

pub fn read_explorer_positions(UserDir: Option<PathBuf>, PublicDir: Option<PathBuf>) -> Result<ExplorerPositions, ImportFailure> {

	if !explorer_is_the_shell() {
		return Err(ImportFailure::NoExplorerDesktop);
	}
	match super::COM_ACTIVATION.call(std::time::Duration::from_secs(10), move || read_on_shell_thread(UserDir, PublicDir)) {
		Ok(R) => R,
		Err(_) => Err(ImportFailure::TimedOut),
	}

}

pub fn explorer_is_the_shell() -> bool {
	unsafe { !windows::Win32::UI::WindowsAndMessaging::GetShellWindow().0.is_null() }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn names_from_explorers_view_become_our_identities() {

		let U = Path::new(r"C:\Users\Ada\OneDrive\Masaüstü");
		let P = Path::new(r"C:\Users\Public\Desktop");
		let Id = |S: &str| classify(S, Some(U), Some(P));
		assert_eq!(Id(r"C:\Users\Ada\OneDrive\Masaüstü\Notes.TXT"), Some(ItemId::user("notes.txt")));
		assert_eq!(Id(r"c:\users\public\desktop\Zoom.lnk"), Some(ItemId::public("zoom.lnk")));
		assert_eq!(Id(r"\\?\C:\Users\Public\Desktop\Zoom.lnk"), Some(ItemId::public("zoom.lnk")));
		assert_eq!(Id("C:/Users/Ada/OneDrive/Masaüstü/slash.txt"), Some(ItemId::user("slash.txt")));
		assert_eq!(Id("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), Some(ItemId::virtual_item(VirtualKind::ThisPc)));
		assert_eq!(Id("::{645ff040-5081-101b-9f08-00aa002f954e}"), Some(ItemId::virtual_item(VirtualKind::RecycleBin)));
		assert_eq!(Id("::{031E4825-7B94-4DC3-B131-E946B44C8DD5}"), None);
		assert_eq!(Id(r"C:\Users\Ada"), None);
		assert_eq!(Id(r"C:\Users\Ada\OneDrive\Masaüstü\Sub\deep.txt"), None);
		assert_eq!(Id("Notes.txt"), None);
		assert_eq!(Id(""), None);
		assert_eq!(classify(r"C:\Users\Ada\OneDrive\Masaüstü\Notes.TXT", None, None), None);
		assert_eq!(classify(r"C:\d\a.txt", Some(Path::new(r"C:\d\")), None), Some(ItemId::user("a.txt")));

	}
}

use std::path::{Path, PathBuf};

use crate::shortcut;

pub fn candidates() -> Vec<PathBuf> {

	let mut Out = Vec::new();
	if let Some(Appdata) = std::env::var_os("APPDATA").map(PathBuf::from) {
		Out.push(Appdata.join(r"Microsoft\Windows\Start Menu\Programs").join("foldwick.lnk"));
		Out.push(Appdata.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar").join("foldwick.lnk"));
	}
	if let Some(Desktop) = crate::desktop::items::user_desktop_dir() {
		Out.push(Desktop.join("foldwick.lnk"));
	}
	Out

}

pub(crate) fn points_at_us(Target: &str) -> bool {
	Path::new(Target).file_name().is_some_and(|N| N.eq_ignore_ascii_case("foldwick.exe"))
}

fn wanted_location(Wanted: Option<&str>) -> (String, i32) {
	match Wanted.map(str::trim).filter(|W| !W.is_empty()) {
		Some(W) => (W.to_string(), 0),
		None => (String::new(), 0),
	}
}

pub fn apply_to(Links: &[PathBuf], Wanted: Option<&str>) -> usize {

	let (Icon, Index) = wanted_location(Wanted);
	let mut Changed = 0;
	for Link in Links.iter().filter(|L| L.is_file()) {
		let Ok(mut D) = shortcut::details(Link) else { continue };
		if !points_at_us(&D.target) || (D.icon.eq_ignore_ascii_case(&Icon) && D.icon_index == Index) {
			continue;
		}
		D.icon = Icon.clone();
		D.icon_index = Index;
		match shortcut::save(Link, &D) {
			Ok(()) => Changed += 1,
			Err(E) => log::warn!("app icon: {}: {E:#}", Link.display()),
		}
	}
	Changed

}

pub fn apply(Wanted: Option<&str>) -> usize {

	let Changed = apply_to(&candidates(), Wanted);
	let Entry = crate::default_fm::set_app_icon(Wanted, crate::default_fm::CLASSES);
	if Changed > 0 || Entry {
		unsafe {
			use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
			SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
		}
	}
	Changed

}

pub(crate) fn load_window_icon(Wanted: Option<&str>, Size: i32) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {

	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::UI::Shell::ExtractIconExW;
	use windows::Win32::UI::WindowsAndMessaging::{HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LR_LOADFROMFILE, LoadImageW};
	use windows::core::PCWSTR;
	let (Icon, _) = wanted_location(Wanted);
	unsafe {
		if Icon.is_empty() {
			let Module = GetModuleHandleW(None).ok()?;
			return LoadImageW(Some(Module.into()), PCWSTR(1 as *const u16), IMAGE_ICON, Size, Size, LR_DEFAULTCOLOR).ok().map(|H| HICON(H.0));
		}
		let W = crate::wide::wide(&Icon);
		if Path::new(&Icon).extension().is_some_and(|E| E.eq_ignore_ascii_case("ico")) {
			return LoadImageW(None, PCWSTR(W.as_ptr()), IMAGE_ICON, Size, Size, LR_LOADFROMFILE | LR_DEFAULTCOLOR).ok().map(|H| HICON(H.0));
		}
		let mut Big = [HICON::default()];
		let mut Small = [HICON::default()];
		if ExtractIconExW(PCWSTR(W.as_ptr()), 0, Some(Big.as_mut_ptr()), Some(Small.as_mut_ptr()), 1) == 0 {
			return None;
		}
		let (Keep, drop) = if Size > 20 { (Big[0], Small[0]) } else { (Small[0], Big[0]) };
		if !drop.is_invalid() {
			let _ = windows::Win32::UI::WindowsAndMessaging::DestroyIcon(drop);
		}
		(!Keep.is_invalid()).then_some(Keep)
	}

}

pub fn apply_to_windows(Wanted: Option<&str>) -> usize {

	use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
	use windows::core::BOOL;
	use windows::Win32::System::Threading::GetCurrentProcessId;
	use windows::Win32::UI::WindowsAndMessaging::{
		EnumWindows, GCLP_HICON, GCLP_HICONSM, GetClassNameW, GetWindowThreadProcessId, ICON_BIG, ICON_SMALL, SMTO_ABORTIFHUNG, SendMessageTimeoutW, SetClassLongPtrW, WM_SETICON,
	};
	unsafe extern "system" fn cb(H: HWND, L: LPARAM) -> BOOL {

		let Out = unsafe { &mut *(L.0 as *mut Vec<isize>) };
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
		let mut Name = [0u16; 32];
		let N = unsafe { GetClassNameW(H, &mut Name) };
		let Class = String::from_utf16_lossy(&Name[..N.max(0) as usize]);
		if Pid == unsafe { GetCurrentProcessId() } && (Class == "GPUI::Window" || Class == "Zed::Window") {
			Out.push(H.0 as isize);
		}
		BOOL(1)

	}
	let (Some(Big), Some(Small)) = (load_window_icon(Wanted, 32), load_window_icon(Wanted, 16)) else { return 0 };
	let mut Windows: Vec<isize> = Vec::new();
	for _ in 0..40 {
		Windows.clear();
		unsafe {
			let _ = EnumWindows(Some(cb), LPARAM(&mut Windows as *mut _ as isize));
		}
		if !Windows.is_empty() {
			break;
		}
		std::thread::sleep(std::time::Duration::from_millis(250));
	}
	for (I, &H) in Windows.iter().enumerate() {
		let H = HWND(H as *mut _);
		unsafe {
			if I == 0 {
				SetClassLongPtrW(H, GCLP_HICON, Big.0 as isize);
				SetClassLongPtrW(H, GCLP_HICONSM, Small.0 as isize);
			}
			for (Kind, Icon) in [(ICON_BIG, Big), (ICON_SMALL, Small)] {
				let _ = SendMessageTimeoutW(H, WM_SETICON, WPARAM(Kind as usize), LPARAM(Icon.0 as isize), SMTO_ABORTIFHUNG, 500, None);
			}
		}
	}
	Windows.len()

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_our_own_shortcuts_get_the_icon_and_the_default_clears_it() {

		crate::shell::ensure_com();
		let Dir = std::env::temp_dir().join(format!("fw-app-icon-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Exe = Dir.join("foldwick.exe");
		let Other = Dir.join("notepad.exe");
		std::fs::write(&Exe, b"x").unwrap();
		std::fs::write(&Other, b"x").unwrap();
		let Ours = Dir.join("ours.lnk");
		let Theirs = Dir.join("theirs.lnk");
		shortcut::create(&Ours, &Exe).unwrap();
		shortcut::create(&Theirs, &Other).unwrap();
		let Icon = Dir.join("mine.ico").to_string_lossy().into_owned();
		let Links = [Ours.clone(), Theirs.clone(), Dir.join("gone.lnk")];
		assert_eq!(apply_to(&Links, Some(&Icon)), 1, "only the shortcut to foldwick.exe");
		assert_eq!(shortcut::details(&Ours).unwrap().icon, Icon);
		assert_eq!(shortcut::details(&Theirs).unwrap().icon, "");
		assert_eq!(apply_to(&Links, Some(&Icon)), 0, "nothing to do the second time");
		assert_eq!(apply_to(&Links, None), 1);
		assert_eq!(shortcut::details(&Ours).unwrap().icon, "", "the default: the program's own icon");
		std::fs::remove_dir_all(&Dir).unwrap();

	}
}

use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::UI::Shell::{IShellLinkDataList, IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD;
use windows::core::{Interface, PCWSTR};

use crate::shell::ensure_com;
use crate::wide::{from_wide, wide};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortcutInfo {
	pub target: PathBuf,
	pub args: String,
	pub working_dir: PathBuf,
	pub icon: String,
	pub icon_index: i32,
}

pub fn resolve(path: &Path) -> anyhow::Result<ShortcutInfo> {

	ensure_com();
	unsafe {
		let Link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
		let File: IPersistFile = Link.cast()?;
		let W = wide(path);
		File.Load(PCWSTR(W.as_ptr()), STGM_READ)?;

		let mut Buf = vec![0u16; 32768];
		let mut Fd = WIN32_FIND_DATAW::default();
		let _ = Link.GetPath(&mut Buf, &mut Fd, 0);
		let Target = from_wide(&Buf);
		Buf.fill(0);
		let _ = Link.GetArguments(&mut Buf);
		let Args = from_wide(&Buf);
		Buf.fill(0);
		let _ = Link.GetWorkingDirectory(&mut Buf);
		let WorkingDir = from_wide(&Buf);
		Buf.fill(0);
		let mut IconIndex = 0i32;
		let _ = Link.GetIconLocation(&mut Buf, &mut IconIndex);
		let Icon = from_wide(&Buf);

		Ok(ShortcutInfo { target: Target.into(), args: Args, working_dir: WorkingDir.into(), icon: Icon, icon_index: IconIndex })
	}

}

pub fn create(LinkPath: &Path, Target: &Path) -> anyhow::Result<()> {

	ensure_com();
	unsafe {
		let Link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
		let T = wide(Target);
		Link.SetPath(PCWSTR(T.as_ptr()))?;
		let Dir = if Target.is_dir() { Some(Target) } else { Target.parent() };
		if let Some(D) = Dir.filter(|D| !D.as_os_str().is_empty()) {
			let Dw = wide(D);
			let _ = Link.SetWorkingDirectory(PCWSTR(Dw.as_ptr()));
		}
		let File: IPersistFile = Link.cast()?;
		let L = wide(LinkPath);
		File.Save(PCWSTR(L.as_ptr()), true)?;
	}
	Ok(())

}

pub fn create_for_item(LinkPath: &Path, ParsingName: &str) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::{Common::ITEMIDLIST, ILFree, SHParseDisplayName};
	ensure_com();
	unsafe {
		let Name = wide(Path::new(ParsingName));
		let mut Pidl: *mut ITEMIDLIST = std::ptr::null_mut();
		SHParseDisplayName(PCWSTR(Name.as_ptr()), None, &mut Pidl, 0, None)?;
		let Link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
		let Set = Link.SetIDList(Pidl);
		ILFree(Some(Pidl));
		Set?;
		let File: IPersistFile = Link.cast()?;
		let L = wide(LinkPath);
		File.Save(PCWSTR(L.as_ptr()), true)?;
	}
	Ok(())

}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Details {
	pub target: String,
	pub args: String,
	pub working_dir: String,
	pub comment: String,
	pub show: i32,
	pub hotkey: u16,
	pub icon: String,
	pub icon_index: i32,
	pub run_as_admin: bool,
}

fn load_link(path: &Path) -> anyhow::Result<(IShellLinkW, IPersistFile)> {

	ensure_com();
	unsafe {
		let Link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
		let File: IPersistFile = Link.cast()?;
		let W = wide(path);
		File.Load(PCWSTR(W.as_ptr()), STGM_READ)?;
		Ok((Link, File))
	}

}

pub(crate) fn target_parsing_name(path: &Path) -> Option<String> {

	use windows::Win32::System::Com::CoTaskMemFree;
	use windows::Win32::UI::Shell::{SHGetNameFromIDList, SIGDN_DESKTOPABSOLUTEPARSING};
	let (Link, _file) = load_link(path).ok()?;
	unsafe {
		let Pidl = Link.GetIDList().ok()?;
		let Name = SHGetNameFromIDList(Pidl, SIGDN_DESKTOPABSOLUTEPARSING);
		CoTaskMemFree(Some(Pidl as *const _));
		let Raw = Name.ok()?;
		let S = Raw.to_string().ok();
		CoTaskMemFree(Some(Raw.0 as *const _));
		S
	}

}

pub fn details(path: &Path) -> anyhow::Result<Details> {

	let (Link, _file) = load_link(path)?;
	unsafe {
		let mut Buf = vec![0u16; 32768];
		let mut Fd = WIN32_FIND_DATAW::default();
		let _ = Link.GetPath(&mut Buf, &mut Fd, 0x4u32);
		let Target = from_wide(&Buf);
		Buf.fill(0);
		let _ = Link.GetArguments(&mut Buf);
		let Args = from_wide(&Buf);
		Buf.fill(0);
		let _ = Link.GetWorkingDirectory(&mut Buf);
		let WorkingDir = from_wide(&Buf);
		Buf.fill(0);
		let _ = Link.GetDescription(&mut Buf);
		let Comment = from_wide(&Buf);
		Buf.fill(0);
		let mut IconIndex = 0i32;
		let _ = Link.GetIconLocation(&mut Buf, &mut IconIndex);
		let Icon = from_wide(&Buf);
		let Show = Link.GetShowCmd().map(|S| S.0).unwrap_or(1);
		let Hotkey = Link.GetHotkey().unwrap_or(0);
		let RunAsAdmin = Link.cast::<IShellLinkDataList>().and_then(|Dl| Dl.GetFlags()).is_ok_and(|F| F & 0x2000u32 != 0);
		Ok(Details { target: Target, args: Args, working_dir: WorkingDir, comment: Comment, show: Show, hotkey: Hotkey, icon: Icon, icon_index: IconIndex, run_as_admin: RunAsAdmin })
	}

}

pub fn save(path: &Path, D: &Details) -> anyhow::Result<()> {

	let (Link, File) = load_link(path)?;
	unsafe {
		let mut Buf = vec![0u16; 32768];
		let mut Fd = WIN32_FIND_DATAW::default();
		let _ = Link.GetPath(&mut Buf, &mut Fd, 0x4u32);
		if !D.target.is_empty() && from_wide(&Buf) != D.target {
			Link.SetPath(PCWSTR(wide(&D.target).as_ptr()))?;
		}
		Link.SetArguments(PCWSTR(wide(&D.args).as_ptr()))?;
		Link.SetWorkingDirectory(PCWSTR(wide(&D.working_dir).as_ptr()))?;
		Link.SetDescription(PCWSTR(wide(&D.comment).as_ptr()))?;
		Link.SetShowCmd(SHOW_WINDOW_CMD(D.show))?;
		Link.SetHotkey(D.hotkey)?;
		Link.SetIconLocation(PCWSTR(wide(&D.icon).as_ptr()), D.icon_index)?;
		if let Ok(Dl) = Link.cast::<IShellLinkDataList>() {
			let Flags = Dl.GetFlags()?;
			let Want = if D.run_as_admin { Flags | 0x2000u32 } else { Flags & !0x2000u32 };
			if Want != Flags {
				Dl.SetFlags(Want)?;
			}
		}
		let W = wide(path);
		File.Save(PCWSTR(W.as_ptr()), true)?;
	}
	Ok(())

}

pub fn hotkey_text(Hotkey: u16) -> String {
	fw_core::hotkey::text(Hotkey)
}

pub fn is_access_denied(Failure: &anyhow::Error) -> bool {
	Failure.downcast_ref::<windows::core::Error>()
		.is_some_and(|E| E.code() == windows::Win32::Foundation::E_ACCESSDENIED)
		|| format!("{Failure:#}").contains("0x80070005")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn save_then_details() {

		let Dir = std::env::temp_dir().join(format!("fw-lnk-save-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Target = Dir.join("hedef.txt");
		std::fs::write(&Target, b"x").unwrap();
		let Lnk = Dir.join("hedef.lnk");
		create(&Lnk, &Target).unwrap();
		let mut D = details(&Lnk).unwrap();
		assert!(D.target.ends_with("hedef.txt"), "{}", D.target);
		D.args = "--bayrak \"a b\"".into();
		D.comment = "deneme".into();
		D.show = 3;
		D.hotkey = 0x0200 | 0x0400 | b'K' as u16;
		D.run_as_admin = true;
		D.icon = r"C:\Windows\System32\shell32.dll".into();
		D.icon_index = 4;
		save(&Lnk, &D).unwrap();
		let Back = details(&Lnk).unwrap();
		assert_eq!(Back.args, D.args);
		assert_eq!(Back.comment, "deneme");
		assert_eq!(Back.show, 3);
		assert_eq!(Back.hotkey, D.hotkey);
		assert!(Back.run_as_admin);
		assert_eq!(Back.icon.to_lowercase(), D.icon.to_lowercase());
		assert_eq!(Back.icon_index, 4);
		assert_eq!(Back.target, D.target);
		assert_eq!(hotkey_text(Back.hotkey), "Ctrl + Alt + K");
		assert_eq!(hotkey_text(0), "");
		assert_eq!(hotkey_text(0x0100 | 0x70), "Shift + F1");
		D.run_as_admin = false;
		save(&Lnk, &D).unwrap();
		assert!(!details(&Lnk).unwrap().run_as_admin);
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_decided_hotkey_is_saved_and_nothing_else_changes() {

		use fw_core::hotkey::{Decision, Held, decide, text};
		let Dir = std::env::temp_dir().join(format!("fw-lnk-hotkey-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Target = Dir.join("hedef.txt");
		std::fs::write(&Target, b"x").unwrap();
		let Lnk = Dir.join("hedef.lnk");
		create(&Lnk, &Target).unwrap();
		let mut D0 = details(&Lnk).unwrap();
		D0.args = "--a".into();
		D0.comment = "açıklama".into();
		D0.show = 7;
		D0.run_as_admin = false;
		save(&Lnk, &D0).unwrap();
		let D0 = details(&Lnk).unwrap();
		assert_eq!(D0.hotkey, 0);
		save(&Lnk, &D0).unwrap();
		let Base = std::fs::read(&Lnk).unwrap();
		let Decision::Set(W) = decide(b'K', Held::default()) else { panic!("K alone must be taken") };
		let mut D1 = D0.clone();
		D1.hotkey = W;
		save(&Lnk, &D1).unwrap();
		let WithKey = std::fs::read(&Lnk).unwrap();
		assert_eq!(Base.len(), WithKey.len(), "the file's size must not change");
		let Differing: Vec<usize> = (0..Base.len()).filter(|&I| Base[I] != WithKey[I]).collect();
		assert!(!Differing.is_empty() && Differing.iter().all(|&I| (64..66).contains(&I)), "bytes that differ: {Differing:?}");
		assert_eq!(u16::from_le_bytes([WithKey[64], WithKey[65]]), W);
		let Back = details(&Lnk).unwrap();
		assert_eq!(text(Back.hotkey), "Ctrl + Alt + K");
		assert_eq!(Details { hotkey: 0, ..Back.clone() }, D0, "only the hot key may differ");
		assert_eq!(decide(0x08, Held::default()), Decision::Clear);
		let mut D2 = Back.clone();
		D2.hotkey = 0;
		save(&Lnk, &D2).unwrap();
		assert_eq!(details(&Lnk).unwrap(), D0);
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn create_then_resolve() {

		let Dir = std::env::temp_dir().join(format!("fw-lnk-test-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Target = Dir.join("hedef.txt");
		std::fs::write(&Target, b"x").unwrap();
		let Lnk = Dir.join("hedef.lnk");
		create(&Lnk, &Target).unwrap();
		assert!(Lnk.exists());
		let Info = resolve(&Lnk).unwrap();
		let Same = |A: &std::path::Path, B: &std::path::Path| std::fs::canonicalize(A).unwrap() == std::fs::canonicalize(B).unwrap();
		assert!(Same(&Info.target, &Target), "{:?} vs {:?}", Info.target, Target);
		assert!(Info.args.is_empty());
		assert!(Same(&Info.working_dir, &Dir), "{:?} vs {:?}", Info.working_dir, Dir);
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn access_denied_detection() {

		let E = anyhow::Error::new(windows::core::Error::from(windows::Win32::Foundation::E_ACCESSDENIED));
		assert!(is_access_denied(&E));
		let Txt = anyhow::anyhow!("IPersistFile::Save failed (0x80070005)");
		assert!(is_access_denied(&Txt));
		let Other = anyhow::anyhow!("not found");
		assert!(!is_access_denied(&Other));

	}
}

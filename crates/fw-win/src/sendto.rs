use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HWND, POINTL};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, IDropTarget};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
	FOLDERID_SendTo, IShellFolder, IShellItem, KF_FLAG_DEFAULT, SHBindToParent, SHCreateItemFromParsingName, SHGetKnownFolderPath,
	SIGDN_NORMALDISPLAY,
};
use windows::core::PCWSTR;

use crate::wide::wide;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
	pub path: PathBuf,
	pub name: String,
}

pub fn folder() -> Option<PathBuf> {
	unsafe {
		let P = SHGetKnownFolderPath(&FOLDERID_SendTo, KF_FLAG_DEFAULT, None).ok()?;
		let S = P.to_string().ok();
		CoTaskMemFree(Some(P.0 as *const _));
		S.map(PathBuf::from)
	}
}

pub fn targets() -> Vec<Target> {

	let Some(Dir) = folder() else { return Vec::new() };
	let Ok(Read) = std::fs::read_dir(&Dir) else { return Vec::new() };
	let mut Out: Vec<Target> = Read
		.flatten()
		.filter_map(|E| {
			let Attrs = E.metadata().ok()?.file_attributes();
			if Attrs & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0 {
				return None;
			}
			let path = E.path();
			let Name = display_name(&path).unwrap_or_else(|| fallback_name(&path));
			Some(Target { path, name: Name })
		})
		.collect();
	Out.sort_by_key(|T| T.name.to_lowercase());
	Out

}

fn fallback_name(path: &Path) -> String {
	path.file_stem().or(path.file_name()).map(|S| S.to_string_lossy().into_owned()).unwrap_or_default()
}

fn display_name(path: &Path) -> Option<String> {

	let W = wide(path);
	unsafe {
		let Item: IShellItem = SHCreateItemFromParsingName(PCWSTR(W.as_ptr()), None).ok()?;
		let P = Item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
		let S = P.to_string().ok();
		CoTaskMemFree(Some(P.0 as *const _));
		S.filter(|S| !S.is_empty())
	}

}

pub fn send(Owner: HWND, Target: &Path, Items: &[PathBuf]) -> anyhow::Result<()> {

	let Data = crate::dnd::data_object(Items)?;
	let drop = drop_target(Owner, Target)?;
	let Pt = POINTL::default();
	let mut Effect = DROPEFFECT_COPY | DROPEFFECT_LINK;
	unsafe { drop.DragEnter(&Data, MK_LBUTTON, Pt, &mut Effect)? };
	if Effect == DROPEFFECT_NONE {
		unsafe {
			let _ = drop.DragLeave();
		}
		anyhow::bail!("{} takes none of these items", Target.display());
	}
	let mut Effect = DROPEFFECT_COPY | DROPEFFECT_LINK;
	unsafe { drop.Drop(&Data, MK_LBUTTON, Pt, &mut Effect)? };
	Ok(())

}

pub fn drop_on(Owner: HWND, Target: &Path, Items: &[PathBuf]) -> anyhow::Result<()> {

	let Data = crate::dnd::data_object(Items)?;
	let drop = drop_target(Owner, Target)?;
	let Pt = POINTL::default();
	let mut Effect = DROPEFFECT_COPY | DROPEFFECT_LINK;
	unsafe { drop.DragEnter(&Data, MK_LBUTTON, Pt, &mut Effect)? };
	let mut Effect = DROPEFFECT_COPY | DROPEFFECT_LINK;
	unsafe { drop.DragOver(MK_LBUTTON, Pt, &mut Effect)? };
	if Effect == DROPEFFECT_NONE {
		unsafe {
			let _ = drop.DragLeave();
		}
		anyhow::bail!("{} takes none of these items", Target.display());
	}
	let mut Effect = DROPEFFECT_COPY | DROPEFFECT_LINK;
	unsafe { drop.Drop(&Data, MODIFIERKEYS_FLAGS(0), Pt, &mut Effect)? };
	Ok(())

}

pub(crate) fn drop_data(Owner: HWND, Dir: &Path, Data: &windows::Win32::System::Com::IDataObject, Effect: windows::Win32::System::Ole::DROPEFFECT) -> anyhow::Result<()> {

	let drop = drop_target(Owner, Dir)?;
	let Pt = POINTL::default();
	let mut E = Effect;
	unsafe { drop.DragEnter(Data, MK_LBUTTON, Pt, &mut E)? };
	let mut E = Effect;
	unsafe { drop.DragOver(MK_LBUTTON, Pt, &mut E)? };
	if E == DROPEFFECT_NONE {
		unsafe {
			let _ = drop.DragLeave();
		}
		anyhow::bail!("{} takes none of these items", Dir.display());
	}
	let mut E = Effect;
	unsafe { drop.Drop(Data, MODIFIERKEYS_FLAGS(0), Pt, &mut E)? };
	Ok(())

}

fn drop_target(Owner: HWND, path: &Path) -> anyhow::Result<IDropTarget> {

	let Abs = crate::dnd::parse(path)?;
	let mut Last: *mut ITEMIDLIST = std::ptr::null_mut();
	let Folder: IShellFolder = unsafe { SHBindToParent(Abs.0, Some(&mut Last))? };
	let Children = [Last as *const ITEMIDLIST];
	Ok(unsafe { Folder.GetUIObjectOf(Owner, &Children, None)? })

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_name_without_the_shell_drops_the_extension() {

		assert_eq!(fallback_name(Path::new(r"C:\x\SendTo\Documents.mydocs")), "Documents");
		assert_eq!(fallback_name(Path::new(r"C:\x\SendTo\Transcode for Discord.lnk")), "Transcode for Discord");
		assert_eq!(fallback_name(Path::new(r"C:\x\SendTo\noext")), "noext");

	}

	#[test]
	fn the_sendto_folder_is_found_and_its_desktop_ini_is_left_out() {

		crate::shell::ensure_com();
		let Some(Dir) = folder() else { return };
		assert!(Dir.ends_with("SendTo"), "{}", Dir.display());
		assert!(targets().iter().all(|t| !t.path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("desktop.ini"))));

	}

	#[test]
	#[ignore]
	fn manual_drop_on_a_python_script() {

		crate::shell::ensure_com();
		let Dir = std::env::temp_dir().join("fw-drop-on-probe");
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Script = Dir.join("echo.py");
		std::fs::write(&Script, "import sys, pathlib
pathlib.Path(sys.argv[0]).with_name('out.txt').write_text('|'.join(sys.argv[1:]))
").unwrap();
		let Input = Dir.join("clip.mp4");
		std::fs::write(&Input, b"x").unwrap();
		drop_on(HWND::default(), &Script, std::slice::from_ref(&Input)).unwrap();
		let Out = Dir.join("out.txt");
		for _ in 0..100 {
			if Out.exists() {
				break;
			}
			std::thread::sleep(std::time::Duration::from_millis(100));
		}
		let Got = std::fs::read_to_string(&Out).unwrap_or_default();
		let _ = std::fs::remove_dir_all(&Dir);
		assert!(Got.eq_ignore_ascii_case(&Input.to_string_lossy()), "the script got {Got:?}");

	}

	#[test]
	#[ignore]
	fn manual_send_to_the_zip_entry() {

		crate::shell::ensure_com();
		let ZipTarget = targets().into_iter().find(|T| T.path.extension().is_some_and(|E| E.eq_ignore_ascii_case("ZFSendToTarget")));
		let Some(ZipTarget) = ZipTarget else { panic!("no Compressed (zipped) folder entry in SendTo") };
		println!("entry: {} ({})", ZipTarget.name, ZipTarget.path.display());
		let Dir = std::env::temp_dir().join(format!("fw-sendto-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("hello.txt");
		std::fs::write(&File, b"hello").unwrap();
		send(HWND::default(), &ZipTarget.path, &[File]).unwrap();
		let Start = std::time::Instant::now();
		let Zip = loop {
			let Found = std::fs::read_dir(&Dir).unwrap().flatten().map(|E| E.path()).find(|P| P.extension().is_some_and(|E| E.eq_ignore_ascii_case("zip")));
			if let Some(Z) = Found.filter(|Z| std::fs::metadata(Z).is_ok_and(|M| M.len() > 0)) {
				break Z;
			}
			assert!(Start.elapsed() < std::time::Duration::from_secs(15), "no zip after 15 s");
			unsafe {
				use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage};
				let mut Msg = MSG::default();
				while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
			}
			std::thread::sleep(std::time::Duration::from_millis(100));
		};
		println!("made {} in {:?}", Zip.display(), Start.elapsed());
		std::thread::sleep(std::time::Duration::from_millis(500));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	#[ignore]
	fn manual_send_to_a_shortcut_runs_its_script_with_the_file() {

		crate::shell::ensure_com();
		let Dir = std::env::temp_dir().join(format!("fw-sendto-lnk-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Out = Dir.join("got.txt");
		let Script = Dir.join("take.cmd");
		std::fs::write(&Script, format!("@echo %~1> \"{}\"\r\n", Out.display())).unwrap();
		let Link = Dir.join("Take it.lnk");
		crate::shortcut::create(&Link, &Script).unwrap();
		let File = Dir.join("clip.mp4");
		std::fs::write(&File, b"not a video").unwrap();
		send(HWND::default(), &Link, std::slice::from_ref(&File)).unwrap();
		let Start = std::time::Instant::now();
		let Got = loop {
			if let Ok(S) = std::fs::read_to_string(&Out) {
				break S;
			}
			assert!(Start.elapsed() < std::time::Duration::from_secs(15), "the script did not run in 15 s");
			std::thread::sleep(std::time::Duration::from_millis(100));
		};
		println!("the script got {:?} after {:?}", Got.trim(), Start.elapsed());
		assert_eq!(Got.trim(), File.to_string_lossy());
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
	DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, SHFILEINFOW,
	SHGFI_ICONLOCATION, SHGetFileInfoW, ShellLink,
};
use windows::Win32::Storage::EnhancedStorage::PKEY_Title;
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::core::{Interface, PCWSTR};

use crate::shell::ensure_com;
use crate::wide::{from_wide, wide};

pub const NEW_WINDOW_ARG: &str = "--new-window";

fn link(Exe: &Path, Args: &str, Title: &str, Icon: Option<(&str, i32)>) -> windows::core::Result<IShellLinkW> {
	unsafe {
		let L: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
		let We = wide(Exe);
		L.SetPath(PCWSTR(We.as_ptr()))?;
		let Wa = wide(Args);
		L.SetArguments(PCWSTR(Wa.as_ptr()))?;
		match Icon {
			Some((File, Ix)) => {
				let Wi = wide(File);
				L.SetIconLocation(PCWSTR(Wi.as_ptr()), Ix)?;
			}
			None => L.SetIconLocation(PCWSTR(We.as_ptr()), 0)?,
		}
		let Store: IPropertyStore = L.cast()?;
		Store.SetValue(&PKEY_Title, &PROPVARIANT::from(Title))?;
		Store.Commit()?;
		Ok(L)
	}
}

fn usable_icon(File: PathBuf, Index: i32, Folder: &Path) -> Option<(String, i32)> {

	if File.as_os_str().is_empty() || crate::folder_custom::icon_on_another_computer(&File, Some(Folder)) || !File.exists() {
		return None;
	}
	Some((File.to_string_lossy().into_owned(), Index))

}

fn custom_folder_icon(path: &Path) -> Option<(String, i32)> {

	let Attrs = std::fs::metadata(path).ok().map(|M| std::os::windows::fs::MetadataExt::file_attributes(&M))?;
	if !crate::thumbs::folder_has_own_icon(Attrs) {
		return None;
	}
	let (File, Index) = crate::folder_custom::folder_icon(path)?;
	let File = PathBuf::from(crate::folder_custom::expand_env(&File));
	let File = if File.is_relative() { path.join(File) } else { File };
	usable_icon(File, Index, path)

}

fn shell_folder_icon(path: &Path) -> Option<(String, i32)> {

	let W = wide(path);
	let mut Info = SHFILEINFOW::default();
	let Got = unsafe {
		SHGetFileInfoW(PCWSTR(W.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut Info), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICONLOCATION)
	};
	if Got == 0 {
		return None;
	}
	let File = from_wide(&Info.szDisplayName);
	usable_icon(PathBuf::from(crate::folder_custom::expand_env(&File)), Info.iIcon, path)

}

fn icon_of_folder(path: &Path, Fallback: &str) -> (String, i32) {
	custom_folder_icon(path).or_else(|| shell_folder_icon(path)).unwrap_or_else(|| (Fallback.to_string(), 3))
}

pub type Category = (String, Vec<(String, PathBuf)>);

static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn busy(Hresult: u32) -> bool {
	matches!(Hresult, 0x8007_0497 | 0x8007_0498 | 0x8007_0499 | 0x8007_0020 | 0x8007_0021 | 0x8007_00B7)
}

pub fn categories_refused(Hresult: u32) -> bool {
	Hresult == 0x8007_0005
}

pub fn set(Exe: &Path, Tasks: &[(&str, &str)], Categories: &[Category]) -> anyhow::Result<()> {

	ensure_com();
	let _turn = WRITING.lock().unwrap_or_else(|Poisoned| Poisoned.into_inner());
	let mut Tried = 0;
	loop {
		match write(Exe, Tasks, Categories) {
			Ok(()) => return Ok(()),
			Err(E) if Tried < 2u32 && busy(E.code().0 as u32) => {
				Tried += 1;
				std::thread::sleep(std::time::Duration::from_millis(150u64 * u64::from(Tried)));
			}
			Err(E) => return Err(E.into()),
		}
	}

}

fn write(Exe: &Path, Tasks: &[(&str, &str)], Categories: &[Category]) -> windows::core::Result<()> {

	unsafe {
		let List: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
		let mut Slots = 0u32;
		let _removed: IObjectArray = List.BeginList(&mut Slots)?;
		let FallbackIcon = std::env::var("SystemRoot").map(|R| format!(r"{R}\System32\imageres.dll")).unwrap_or_default();
		let mut Room = Slots.max(5) as usize;
		for (CatTitle, Folders) in Categories {
			if Folders.is_empty() || Room == 0 {
				continue;
			}
			let Coll: IObjectCollection = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
			for (Title, path) in Folders.iter().take(Room) {
				let Args = format!("\"{}\"", path.display());
				let Icon = icon_of_folder(path, &FallbackIcon);
				if let Ok(L) = link(Exe, &Args, Title, Some((&Icon.0, Icon.1))) {
					Coll.AddObject(&L)?;
				}
			}
			Room = Room.saturating_sub(Folders.len());
			let Wt = wide(CatTitle);
			match List.AppendCategory(PCWSTR(Wt.as_ptr()), &Coll.cast::<IObjectArray>()?) {
				Ok(()) => {}
				Err(E) if categories_refused(E.code().0 as u32) => break,
				Err(E) => return Err(E),
			}
		}
		if !Tasks.is_empty() {
			let Coll: IObjectCollection = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
			for (Title, Args) in Tasks {
				Coll.AddObject(&link(Exe, Args, Title, None)?)?;
			}
			List.AddUserTasks(&Coll.cast::<IObjectArray>()?)?;
		}
		List.CommitList()?;
	}
	Ok(())

}

#[cfg(test)]
mod tests {
	#[test]
	fn builds_jump_list() {

		let Exe = std::env::current_exe().unwrap();
		let Pins = vec![("Belgeler".to_string(), std::env::temp_dir())];
		let Recent = vec![("Son".to_string(), std::env::temp_dir()), ("Önceki".to_string(), std::env::temp_dir())];
		let Cats = [("Sabitlenenler".to_string(), Pins), ("Son klasörler".to_string(), Recent), ("Boş".to_string(), Vec::new())];
		super::set(&Exe, &[("Yeni pencere", super::NEW_WINDOW_ARG)], &Cats).unwrap();

	}

	#[test]
	fn a_folder_with_its_own_icon_keeps_it_in_the_list() {

		let Dir = std::env::temp_dir().join(format!("fw-jumplist-icon-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Shell32 = format!(r"{}\System32\shell32.dll", std::env::var("SystemRoot").unwrap());
		crate::folder_custom::set_folder_icon(&Dir, Some((&Shell32, 15))).unwrap();
		let Icon = super::icon_of_folder(&Dir, r"C:\Windows\System32\imageres.dll");
		assert_eq!(Icon, (Shell32, 15));
		let _ = crate::folder_custom::set_folder_icon(&Dir, None);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn only_the_privacy_refusal_lets_the_tasks_go_on() {

		assert!(super::categories_refused(0x8007_0005), "E_ACCESSDENIED: recent items are off");
		assert!(!super::categories_refused(0x8004_0F03), "no file type registration: a real failure");
		assert!(!super::categories_refused(0x8007_0497), "a busy file is tried again, not skipped");

	}

	fn one_category(I: usize) -> [super::Category; 1] {
		[("Son klasörler".to_string(), vec![(format!("Klasör {I}"), std::env::temp_dir())])]
	}

	#[test]
	fn writers_at_once_take_turns() {

		let Exe = std::env::current_exe().unwrap();
		let Writers: Vec<_> = (0..6)
			.map(|I| {
				let Exe = Exe.clone();
				std::thread::spawn(move || super::set(&Exe, &[("Yeni pencere", super::NEW_WINDOW_ARG)], &one_category(I)).map_err(|E| format!("{E:#}")))
			})
			.collect();
		for W in Writers {
			W.join().unwrap().unwrap();
		}

	}

	#[test]
	#[ignore]
	fn writers_at_once_without_turns() {

		let Exe = std::env::current_exe().unwrap();
		let Writers: Vec<_> = (0..6)
			.map(|I| {
				let Exe = Exe.clone();
				std::thread::spawn(move || {
					crate::shell::ensure_com();
					super::write(&Exe, &[("Yeni pencere", super::NEW_WINDOW_ARG)], &one_category(I)).map_err(|E| format!("{:#x} {}", E.code().0, E.message()))
				})
			})
			.collect();
		for (I, W) in Writers.into_iter().enumerate() {
			eprintln!("writer {I}: {:?}", W.join().unwrap());
		}

	}

	#[test]
	fn a_list_file_in_other_hands_is_worth_another_try_other_failures_are_not() {

		for Code in [0x8007_0497u32, 0x8007_0498, 0x8007_0499, 0x8007_0020, 0x8007_0021, 0x8007_00B7] {
			assert!(super::busy(Code), "{Code:#x}");
		}
		for Code in [0x8007_0005u32, 0x8007_0002, 0x8007_000E, 0x8000_4005, 0] {
			assert!(!super::busy(Code), "{Code:#x}");
		}

	}
}

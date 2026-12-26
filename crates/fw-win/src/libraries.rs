use std::path::PathBuf;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::UI::Shell::{
	DSFT_DETECT, IShellItem, IShellItemArray, IShellLibrary, LFF_FORCEFILESYSTEM, SHCreateItemFromParsingName,
	SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, ShellLibrary,
};
use windows::core::PCWSTR;

use crate::shell::ensure_com;
use crate::wide::wide;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
	pub file: PathBuf,
	pub name: String,
	pub folders: Vec<PathBuf>,
	pub default_save: Option<PathBuf>,
}

fn libraries_dir() -> Option<PathBuf> {
	std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Libraries"))
}

fn display(Item: &IShellItem, Sigdn: windows::Win32::UI::Shell::SIGDN) -> Option<String> {
	unsafe {
		let P = Item.GetDisplayName(Sigdn).ok()?;
		let S = P.to_string().ok();
		CoTaskMemFree(Some(P.0 as *const _));
		S
	}
}

pub fn load(File: &std::path::Path) -> Option<Library> {

	ensure_com();
	let W = wide(File);
	unsafe {
		let Item: IShellItem = SHCreateItemFromParsingName(PCWSTR(W.as_ptr()), None).ok()?;
		let Lib: IShellLibrary = CoCreateInstance(&ShellLibrary, None, CLSCTX_INPROC_SERVER).ok()?;
		Lib.LoadLibraryFromItem(&Item, STGM_READ.0).ok()?;
		let Name = display(&Item, SIGDN_NORMALDISPLAY)
			.unwrap_or_else(|| File.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_default());
		let mut Folders = Vec::new();
		if let Ok(Arr) = Lib.GetFolders::<IShellItemArray>(LFF_FORCEFILESYSTEM) {
			let N = Arr.GetCount().unwrap_or(0);
			for I in 0..N {
				if let Ok(It) = Arr.GetItemAt(I) {
					if let Some(P) = display(&It, SIGDN_FILESYSPATH) {
						Folders.push(PathBuf::from(P));
					}
				}
			}
		}
		let DefaultSave = Lib
			.GetDefaultSaveFolder::<IShellItem>(DSFT_DETECT)
			.ok()
			.and_then(|It| display(&It, SIGDN_FILESYSPATH))
			.map(PathBuf::from);
		Some(Library { file: File.to_path_buf(), name: Name, folders: Folders, default_save: DefaultSave })
	}

}

pub fn list() -> Vec<Library> {

	let Some(Dir) = libraries_dir() else { return Vec::new() };
	let Ok(Rd) = std::fs::read_dir(&Dir) else { return Vec::new() };
	let mut Out: Vec<Library> = Rd
		.filter_map(|E| E.ok().map(|E| E.path()))
		.filter(|P| P.extension().is_some_and(|X| X.eq_ignore_ascii_case("library-ms")))
		.filter_map(|P| load(&P))
		.filter(|L| !L.folders.is_empty())
		.collect();
	Out.sort_by(|a, B| fw_core::sort::natural_cmp(&a.name, &B.name));
	Out

}

#[cfg(test)]
mod tests {
	#[test]
	fn lists_libraries() {

		let Libs = super::list();
		for L in &Libs {
			assert!(!L.folders.is_empty(), "{L:?}");
			eprintln!("{} -> {:?} (save: {:?})", L.name, L.folders, L.default_save);
		}

	}
}

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
	FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
	FOLDERID_Profile, FOLDERID_Videos, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::core::GUID;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KnownFolder {
	Desktop,
	Downloads,
	Documents,
	Pictures,
	Music,
	Videos,
	Profile,
}

impl KnownFolder {
	pub const PINNED_DEFAULTS: [KnownFolder; 6] = [
		KnownFolder::Desktop,
		KnownFolder::Downloads,
		KnownFolder::Documents,
		KnownFolder::Pictures,
		KnownFolder::Music,
		KnownFolder::Videos,
	];

	pub fn title(self) -> &'static str {
		match self {
			KnownFolder::Desktop => "Masaüstü",
			KnownFolder::Downloads => "İndirilenler",
			KnownFolder::Documents => "Belgeler",
			KnownFolder::Pictures => "Resimler",
			KnownFolder::Music => "Müzik",
			KnownFolder::Videos => "Videolar",
			KnownFolder::Profile => "Kullanıcı",
		}
	}

	pub fn this_pc_name(self) -> &'static str {
		match self {
			KnownFolder::Desktop => r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\::{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}",
			KnownFolder::Downloads => r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\::{088E3905-0323-4B02-9826-5D99428E115F}",
			KnownFolder::Documents => r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\::{D3162B92-9365-467A-956B-92703ACA08AF}",
			KnownFolder::Pictures => r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\::{24AD3AD4-A569-4530-98E1-AB02F9417AA8}",
			KnownFolder::Music => r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\::{3DFDF296-DBEC-4FB4-81D1-6A3438BCF4DE}",
			KnownFolder::Videos => r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\::{F86FA3AB-70D2-4FC7-9C99-FCBF05467F3A}",
			KnownFolder::Profile => r"::{59031A47-3F72-44A7-89C5-5595FE6B30EE}",
		}
	}

	fn id(self) -> GUID {
		match self {
			KnownFolder::Desktop => FOLDERID_Desktop,
			KnownFolder::Downloads => FOLDERID_Downloads,
			KnownFolder::Documents => FOLDERID_Documents,
			KnownFolder::Pictures => FOLDERID_Pictures,
			KnownFolder::Music => FOLDERID_Music,
			KnownFolder::Videos => FOLDERID_Videos,
			KnownFolder::Profile => FOLDERID_Profile,
		}
	}

	pub fn path(self) -> Option<PathBuf> {
		unsafe {
			let P = SHGetKnownFolderPath(&self.id(), KF_FLAG_DEFAULT, None).ok()?;
			let S = P.to_string().ok();
			CoTaskMemFree(Some(P.0 as *const _));
			S.map(PathBuf::from)
		}
	}
}

pub fn known_folders() -> Vec<(KnownFolder, PathBuf)> {
	KnownFolder::PINNED_DEFAULTS
		.iter()
		.filter_map(|K| K.path().map(|P| (*K, P)))
		.collect()
}

fn all_known_ids() -> Vec<GUID> {

	use windows::Win32::UI::Shell::{
		FOLDERID_CameraRoll, FOLDERID_Contacts, FOLDERID_Favorites, FOLDERID_Links, FOLDERID_Objects3D, FOLDERID_PublicDocuments,
		FOLDERID_SavedGames, FOLDERID_SavedPictures, FOLDERID_Screenshots, FOLDERID_SavedSearches,
	};
	vec![
		FOLDERID_Downloads, FOLDERID_Documents, FOLDERID_Pictures, FOLDERID_Music, FOLDERID_Videos, FOLDERID_Profile,
		FOLDERID_Links, FOLDERID_Contacts, FOLDERID_Favorites, FOLDERID_SavedGames, FOLDERID_SavedSearches, FOLDERID_Objects3D,
		FOLDERID_CameraRoll, FOLDERID_Screenshots, FOLDERID_SavedPictures, FOLDERID_PublicDocuments,
	]

}

fn kf_path(Id: &GUID) -> Option<PathBuf> {
	unsafe {
		let P = SHGetKnownFolderPath(Id, KF_FLAG_DEFAULT, None).ok()?;
		let S = P.to_string().ok();
		CoTaskMemFree(Some(P.0 as *const _));
		S.map(PathBuf::from).filter(|P| !P.as_os_str().is_empty())
	}
}

pub fn screenshots_folder() -> Option<PathBuf> {

	use windows::Win32::UI::Shell::{FOLDERID_Screenshots, KF_FLAG_DONT_VERIFY};
	unsafe {
		let P = SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_DONT_VERIFY, None).ok()?;
		let S = P.to_string().ok();
		CoTaskMemFree(Some(P.0 as *const _));
		S.map(PathBuf::from).filter(|P| !P.as_os_str().is_empty())
	}

}

pub fn same_folder(A: &Path, b: &Path) -> bool {

	let Norm = |P: &Path| P.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
	let (A, b) = (Norm(A), Norm(b));
	!A.is_empty() && A == b

}

pub fn pick_known<T: Copy>(path: &Path, Known: &[(T, PathBuf)]) -> Option<T> {
	Known.iter().find(|(_, P)| same_folder(path, P)).map(|(Id, _)| *Id)
}

pub fn known_folder_id_for(path: &Path) -> Option<GUID> {

	let Known: Vec<(GUID, PathBuf)> = all_known_ids().into_iter().filter_map(|Id| kf_path(&Id).map(|P| (Id, P))).collect();
	pick_known(path, &Known)

}

#[cfg(test)]
mod tests {
	#[test]
	fn a_path_is_matched_to_its_known_folder() {

		use std::path::{Path, PathBuf};
		let Known = vec![(1, PathBuf::from(r"C:\Users\me\Music")), (2, PathBuf::from(r"B:\")), (3, PathBuf::from(r"K:\Графика"))];
		assert_eq!(super::pick_known(Path::new(r"c:\users\ME\music\"), &Known), Some(1));
		assert_eq!(super::pick_known(Path::new("B:"), &Known), Some(2));
		assert_eq!(super::pick_known(Path::new(r"B:\"), &Known), Some(2));
		assert_eq!(super::pick_known(Path::new(r"K:\графика"), &Known), Some(3));
		assert_eq!(super::pick_known(Path::new(r"C:\Users\me\Music\Albums"), &Known), None);
		assert_eq!(super::pick_known(Path::new(""), &Known), None);

	}

	#[test]
	fn the_shell_has_a_path_for_the_user_folders() {
		assert!(super::known_folder_id_for(&super::KnownFolder::Music.path().unwrap()).is_some());
	}

	#[test]
	fn resolves_desktop() {

		let P = super::KnownFolder::Desktop.path().unwrap();
		assert!(P.exists());

	}

	#[test]
	fn the_shell_knows_every_this_pc_name() {

		use super::KnownFolder;
		use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName};
		use windows::core::HSTRING;
		crate::shell::ensure_com();
		for K in KnownFolder::PINNED_DEFAULTS.into_iter().chain([KnownFolder::Profile]) {
			let Item: windows::core::Result<IShellItem> = unsafe { SHCreateItemFromParsingName(&HSTRING::from(K.this_pc_name()), None) };
			assert!(Item.is_ok(), "{K:?}: {:?}", Item.err());
		}

	}
}

use std::path::Path;

use fw_core::desktop::items::Origin;
use fw_win::fileops::Transfer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
	ReadOnly,
	NotYours,
	RealBin,
}

pub fn change_items(ReadOnly: bool, Origins: &[Origin]) -> Result<(), Refusal> {

	if ReadOnly {
		return Err(Refusal::ReadOnly);
	}
	if Origins.iter().any(|O| *O != Origin::User) {
		return Err(Refusal::NotYours);
	}
	Ok(())

}

pub fn delete_items(ReadOnly: bool, Scratch: bool, Origins: &[Origin]) -> Result<bool, Refusal> {

	if ReadOnly {
		return Err(Refusal::ReadOnly);
	}
	let Shared = Origins.contains(&Origin::Public);
	if Origins.iter().any(|O| !matches!(O, Origin::User | Origin::Public)) || (Shared && Scratch) {
		return Err(Refusal::NotYours);
	}
	Ok(Shared)

}

pub fn origin_of_path(path: &Path, Public: Option<&Path>) -> Origin {
	if Public.is_some_and(|D| is_under(path, D)) { Origin::Public } else { Origin::User }
}

pub fn empty_bin(ReadOnly: bool, Scratch: bool) -> Result<(), Refusal> {
	if ReadOnly {
		Err(Refusal::ReadOnly)
	} else if Scratch {
		Err(Refusal::RealBin)
	} else {
		Ok(())
	}
}

pub fn add_to_desktop(ReadOnly: bool) -> Result<(), Refusal> {
	if ReadOnly { Err(Refusal::ReadOnly) } else { Ok(()) }
}

pub fn into_folder(ReadOnly: bool, SourcesPublic: bool, DestPublic: bool, Default: Transfer) -> Result<Transfer, Refusal> {

	add_to_desktop(ReadOnly)?;
	if DestPublic {
		return Err(Refusal::NotYours);
	}
	Ok(if SourcesPublic { Transfer::Copy } else { Default })

}

pub fn links_into_folder(ReadOnly: bool, DestPublic: bool) -> Result<(), Refusal> {
	into_folder(ReadOnly, false, DestPublic, Transfer::Copy).map(|_| ())
}

pub fn is_under(path: &Path, Dir: &Path) -> bool {

	let Norm = |P: &Path| P.to_string_lossy().to_lowercase().replace('/', "\\").trim_start_matches(r"\\?\").trim_end_matches('\\').to_string();
	let (P, D) = (Norm(path), Norm(Dir));
	!D.is_empty() && (P == D || P.starts_with(&format!("{D}\\")))

}

pub const CONFIRM_OPEN_ABOVE: usize = 15;
pub const MAX_FOLDER_WINDOWS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenPlan {
	pub confirm: bool,
	pub dirs_skipped: usize,
}

pub fn open_plan(Files: usize, Dirs: usize) -> OpenPlan {
	OpenPlan { confirm: Files + Dirs > CONFIRM_OPEN_ABOVE, dirs_skipped: Dirs.saturating_sub(MAX_FOLDER_WINDOWS) }
}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_core::desktop::virtuals::VirtualKind;

	const VIRT: Origin = Origin::Virtual(VirtualKind::ThisPc);

	#[test]
	fn shared_desktop_items_may_be_deleted_but_virtual_ones_never() {

		assert_eq!(delete_items(false, false, &[Origin::User]), Ok(false));
		assert_eq!(delete_items(false, false, &[Origin::Public]), Ok(true), "after a question and Windows' administrator prompt");
		assert_eq!(delete_items(false, false, &[Origin::User, Origin::Public]), Ok(true));
		assert_eq!(delete_items(false, false, &[Origin::Public, VIRT]), Err(Refusal::NotYours));
		assert_eq!(delete_items(true, false, &[Origin::Public]), Err(Refusal::ReadOnly));
		assert_eq!(delete_items(false, true, &[Origin::Public]), Err(Refusal::NotYours), "not the real Public Desktop from a scratch one");
		assert_eq!(delete_items(false, true, &[Origin::User]), Ok(false));

	}

	#[test]
	fn a_path_below_the_public_desktop_is_a_shared_item_and_any_other_is_the_users_own() {

		let Public = Path::new(r"C:\Users\Public\Desktop");
		assert_eq!(origin_of_path(Path::new(r"C:\Users\Public\Desktop\Steam.lnk"), Some(Public)), Origin::Public);
		assert_eq!(origin_of_path(Path::new(r"C:\Users\Public\Desktop2\a.lnk"), Some(Public)), Origin::User);
		assert_eq!(origin_of_path(Path::new(r"C:\Users\me\Desktop\a.lnk"), Some(Public)), Origin::User);
		assert_eq!(origin_of_path(Path::new(r"C:\Users\Public\Desktop\a.lnk"), None), Origin::User);

	}

	#[test]
	fn changing_items_needs_a_writable_desktop_and_the_users_own_files() {

		assert_eq!(change_items(false, &[Origin::User, Origin::User]), Ok(()));
		assert_eq!(change_items(true, &[Origin::User]), Err(Refusal::ReadOnly));
		assert_eq!(change_items(false, &[Origin::User, Origin::Public]), Err(Refusal::NotYours));
		assert_eq!(change_items(false, &[VIRT]), Err(Refusal::NotYours));
		assert_eq!(change_items(true, &[Origin::Public]), Err(Refusal::ReadOnly));
		assert_eq!(change_items(true, &[Origin::User]), Err(Refusal::ReadOnly), "the Properties window is locked in the read-only preview");

	}

	#[test]
	fn the_bin_is_emptied_only_from_the_real_writable_desktop() {

		assert_eq!(empty_bin(false, false), Ok(()));
		assert_eq!(empty_bin(true, false), Err(Refusal::ReadOnly));
		assert_eq!(empty_bin(false, true), Err(Refusal::RealBin), "a scratch desktop's bin icon is the real bin");
		assert_eq!(empty_bin(true, true), Err(Refusal::ReadOnly), "read-only is what the status line says first");

	}

	#[test]
	fn adding_to_the_desktop_needs_a_writable_one() {

		assert_eq!(add_to_desktop(false), Ok(()));
		assert_eq!(add_to_desktop(true), Err(Refusal::ReadOnly));

	}

	#[test]
	fn a_folder_takes_files_only_when_writable_and_never_in_the_public_desktop() {

		for Default in [Transfer::Copy, Transfer::Move] {
			assert_eq!(into_folder(false, false, false, Default), Ok(Default));
			assert_eq!(into_folder(true, false, false, Default), Err(Refusal::ReadOnly));
			assert_eq!(into_folder(false, false, true, Default), Err(Refusal::NotYours), "a folder of the Public Desktop is not written into");
		}
		assert_eq!(into_folder(false, true, false, Transfer::Move), Ok(Transfer::Copy));
		assert_eq!(into_folder(true, true, false, Transfer::Move), Err(Refusal::ReadOnly));

	}

	#[test]
	fn a_shortcut_to_a_folder_cannot_move_desktop_files_in_the_read_only_preview() {
		for Default in [Transfer::Copy, Transfer::Move] {
			assert_eq!(into_folder(true, false, false, Default), Err(Refusal::ReadOnly));
		}
	}

	#[test]
	fn shortcuts_go_into_a_folder_wherever_a_copy_could() {

		assert_eq!(links_into_folder(false, false), Ok(()));
		assert_eq!(links_into_folder(true, false), Err(Refusal::ReadOnly));
		assert_eq!(links_into_folder(false, true), Err(Refusal::NotYours), "nothing is written into the Public Desktop");
		assert_eq!(links_into_folder(true, true), Err(Refusal::ReadOnly), "read-only is what the status line says first");

	}

	#[test]
	fn under_is_by_components_and_ignores_case_and_slash_direction() {

		let Public = Path::new(r"C:\Users\Public\Desktop");
		assert!(is_under(Path::new(r"C:\Users\Public\Desktop\a.txt"), Public));
		assert!(is_under(Path::new(r"c:/users/public/desktop/Sub/a.txt"), Public));
		assert!(is_under(Path::new(r"C:\Users\Public\Desktop\"), Public));
		assert!(is_under(Public, Public));
		assert!(!is_under(Path::new(r"C:\Users\Public\Desktop2\a.txt"), Public), "a longer name is another folder");
		assert!(!is_under(Path::new(r"C:\Users\Public\DesktopX"), Public));
		assert!(!is_under(Path::new(r"C:\Users\Public"), Public));
		assert!(!is_under(Path::new(r"C:\anything"), Path::new("")), "no folder, nothing is below it");
		assert!(is_under(Path::new(r"\\?\C:\Users\Public\Desktop\x"), Public));

	}

	#[test]
	fn many_items_are_asked_about_and_many_folders_are_capped() {

		assert_eq!(open_plan(1, 0), OpenPlan { confirm: false, dirs_skipped: 0 });
		assert_eq!(open_plan(10, 5), OpenPlan { confirm: false, dirs_skipped: 0 }, "15 is still fine");
		assert_eq!(open_plan(10, 6), OpenPlan { confirm: true, dirs_skipped: 0 });
		assert_eq!(open_plan(100, 0), OpenPlan { confirm: true, dirs_skipped: 0 });
		assert_eq!(open_plan(0, 8), OpenPlan { confirm: false, dirs_skipped: 0 });
		assert_eq!(open_plan(0, 12), OpenPlan { confirm: false, dirs_skipped: 4 });
		assert_eq!(open_plan(20, 30), OpenPlan { confirm: true, dirs_skipped: 22 });

	}
}

use std::time::Instant;

use fw_win::dock::model::{self, DockItem, IconSource};
use fw_win::dock::{appmenu, identity, launch};
use fw_win::jumplists::lnk::is_package_path;
use fw_win::jumplists::{self, AppKey, JumpItem};

fn package_icon(I: &JumpItem) -> bool {
	match &I.icon {
		Some(IconSource::File(P)) | Some(IconSource::Resource { file: P, .. }) => is_package_path(P),
		_ => false,
	}
}

fn main() {

	let T = Instant::now();
	let Groups = identity::running_groups();
	let Items = model::merge(&[], Groups, fw_win::dock::foreground_root());
	let Apps: Vec<_> = Items.iter().filter_map(|I| if let DockItem::App(A) = I { Some(A) } else { None }).collect();
	println!("== RUNNING APPS: {} read in {:?}", Apps.len(), T.elapsed());

	let (mut WithList, mut Entries, mut NoIcon, mut PackageIcons) = (0usize, 0usize, 0usize, 0usize);
	let T = Instant::now();
	for A in &Apps {
		let (Aumid, Exe) = model::jump_identity(A);
		if Aumid.is_none() && Exe.is_none() {
			continue;
		}
		let List = jumplists::read(&AppKey { aumid: Aumid, exe: Exe }, 10);
		let All: Vec<&JumpItem> = List.tasks.iter().chain(List.custom.iter().flat_map(|C| &C.items)).chain(&List.pinned).chain(List.automatic()).collect();
		let Real: Vec<&&JumpItem> = All.iter().filter(|I| !matches!(I.target, jumplists::JumpTarget::Separator)).collect();
		if !Real.is_empty() {
			WithList += 1;
		}
		Entries += Real.len();
		NoIcon += Real.iter().filter(|I| I.icon.is_none()).count();
		PackageIcons += Real.iter().filter(|I| package_icon(I)).count();
	}
	println!("== JUMP-LIST ICONS: {WithList} apps with a list, {Entries} entries, {NoIcon} without an icon of their own (the app's is drawn), {PackageIcons} still naming an alias or package file (must be 0), read in {:?}", T.elapsed());

	let T = Instant::now();
	let (mut Asked, mut ByDisplay, mut ByDescription, mut Unchanged) = (0usize, 0usize, 0usize, 0usize);
	for A in &Apps {
		let (Aumid, Exe) = model::jump_identity(A);
		Asked += 1;
		let Known = launch::known_names(launch::packaged_id(Aumid.as_deref()), Exe.as_deref());
		match appmenu::better_name(A.pinned, &A.name, Known.display.as_deref(), Known.description.as_deref()) {
			None => Unchanged += 1,
			Some(Name) if Known.display.as_deref().map(str::trim) == Some(Name.as_str()) => ByDisplay += 1,
			Some(_) => ByDescription += 1,
		}
	}
	println!("== NAME LINE: {Asked} apps asked; {ByDisplay} get the name \"All apps\" shows, {ByDescription} the file's description, {Unchanged} keep the file name; in {:?}", T.elapsed());

}

use std::path::{Path, PathBuf};

use fw_ui::IconName as L;
use gpui::{App, AppContext as _, Window};

use crate::fluent_menu::{Item, MenuIcon};
use crate::settings::SidebarGroup;
use crate::t;

pub fn checked_name(Groups: &[SidebarGroup], Name: &str, Except: Option<&str>) -> Result<String, String> {

	let Name = Name.trim();
	if Name.is_empty() {
		return Err(t!("Bir ad yazın.").to_string());
	}
	let Taken = Groups.iter().any(|G| Except != Some(G.name.as_str()) && G.name.to_lowercase() == Name.to_lowercase());
	if Taken {
		return Err(t!("Bu adla bir grup var.").to_string());
	}
	Ok(Name.to_string())

}

pub fn find(Groups: &[SidebarGroup], Name: &str) -> Option<usize> {
	Groups.iter().position(|G| G.name == Name)
}

pub fn add_folders(Groups: &mut [SidebarGroup], Name: &str, Folders: &[PathBuf]) -> bool {

	let Some(G) = find(Groups, Name).map(|I| &mut Groups[I]) else { return false };
	let Before = G.folders.len();
	for F in Folders {
		if !G.folders.contains(F) {
			G.folders.push(F.clone());
		}
	}
	G.folders.len() != Before

}

pub fn remove_folder(Groups: &mut [SidebarGroup], Name: &str, folder: &Path) -> bool {

	let Some(G) = find(Groups, Name).map(|I| &mut Groups[I]) else { return false };
	let Before = G.folders.len();
	G.folders.retain(|F| F != folder);
	G.folders.len() != Before

}

pub fn move_folder(Groups: &mut [SidebarGroup], From: &str, folder: &Path, To: &str, Target: Option<&Path>) -> bool {

	let (Some(Fi), Some(Ti)) = (find(Groups, From), find(Groups, To)) else { return false };
	let Some(At) = Groups[Fi].folders.iter().position(|F| F == folder) else { return false };
	if Target == Some(folder) {
		return false;
	}
	let Moving = Groups[Fi].folders.remove(At);
	if Fi != Ti && Groups[Ti].folders.contains(&Moving) {
		return true;
	}
	let Dest = &mut Groups[Ti].folders;
	let Ix = match Target.and_then(|t| Dest.iter().position(|F| F == t)) {
		Some(t) if Fi == Ti && t >= At => t + 1,
		Some(t) => t,
		None => Dest.len(),
	};
	Dest.insert(Ix.min(Dest.len()), Moving);
	true

}

pub fn move_group(Groups: &mut [SidebarGroup], Name: &str, Up: bool) -> bool {

	let Some(I) = find(Groups, Name) else { return false };
	let J = if Up { I.checked_sub(1) } else { Some(I + 1).filter(|J| *J < Groups.len()) };
	let Some(J) = J else { return false };
	Groups.swap(I, J);
	true

}

pub fn after_move(Groups: &[SidebarGroup], From: &Path, To: Option<&Path>) -> Option<Vec<SidebarGroup>> {

	let mut Changed = false;
	let Next = Groups
		.iter()
		.map(|G| match crate::places::pins_after(&G.folders, From, To) {
			Some(Folders) => {
				Changed = true;
				SidebarGroup { folders: Folders, ..G.clone() }
			}
			None => G.clone(),
		})
		.collect();
	Changed.then_some(Next)

}

pub fn update(Cx: &mut App, F: impl FnOnce(&mut Vec<SidebarGroup>)) {
	crate::settings::update(Cx, |S| F(&mut S.sidebar_groups));
}

pub fn follow(Cx: &mut App, From: &Path, To: Option<&Path>) {
	if let Some(Next) = after_move(&Cx.global::<crate::settings::Settings>().sidebar_groups, From, To) {
		crate::settings::update(Cx, move |S| S.sidebar_groups = Next);
	}
}

pub fn new_group_dialog(Folders: Vec<PathBuf>, window: &mut Window, Cx: &mut App) {
	crate::prompt::show(
		t!("Yeni grup"),
		None,
		Some((String::new(), t!("Grup adı").to_string())),
		vec![
			crate::prompt::Button::new(t!("Oluştur"), crate::prompt::Kind::Primary, move |text, _, Cx| {
				let groups = Cx.global::<crate::settings::Settings>().sidebar_groups.clone();
				let name = checked_name(&groups, &text.unwrap_or_default(), None)?;
				let Folders = Folders.clone();
				update(Cx, move |g| g.push(SidebarGroup { name, folders: Folders, folded: false }));
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		window,
		Cx,
	);
}

pub fn rename_dialog(Name: String, window: &mut Window, Cx: &mut App) {
	crate::prompt::show(
		t!("Yeniden adlandır"),
		None,
		Some((Name.clone(), t!("Grup adı").to_string())),
		vec![
			crate::prompt::Button::new(t!("Kaydet"), crate::prompt::Kind::Primary, move |text, _, Cx| {
				let groups = Cx.global::<crate::settings::Settings>().sidebar_groups.clone();
				let new = checked_name(&groups, &text.unwrap_or_default(), Some(&Name))?;
				let old = Name.clone();
				update(Cx, move |g| {
					if let Some(i) = find(g, &old) {
						g[i].name = new;
					}
				});
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		window,
		Cx,
	);
}

pub fn delete_dialog(Name: String, window: &mut Window, Cx: &mut App) {

	let Remove = {
		let Name = Name.clone();
		move |Cx: &mut App| update(Cx, |G| G.retain(|X| X.name != Name))
	};
	let Empty = Cx.global::<crate::settings::Settings>().sidebar_groups.iter().find(|G| G.name == Name).is_none_or(|G| G.folders.is_empty());
	if Empty {
		Remove(Cx);
		return;
	}
	crate::prompt::show(
		t!("Emin misiniz?"),
		Some(format!("{Name}\n\n{}", t!("Bu grup kenar çubuğundan kaldırılacak. İçindeki klasörler silinmez."))),
		None,
		vec![
			crate::prompt::Button::new(t!("Grubu sil"), crate::prompt::Kind::Danger, move |_, _, Cx| {
				Remove(Cx);
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		window,
		Cx,
	);

}

pub fn add_dropped(Name: String, Paths: Vec<PathBuf>, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let Dirs: Vec<PathBuf> =
			Cx.background_spawn(async move { Paths.into_iter().filter(|p| !fw_win::ftp::is_remote(p) && p.is_dir()).collect() }).await;
		if !Dirs.is_empty() {
			let _ = Cx.update(|Cx| update(Cx, |G| {
				add_folders(G, &Name, &Dirs);
			}));
		}
	})
	.detach();
}

pub fn menu_items(folder: &Path, Cx: &App) -> Vec<Item> {

	let S = Cx.global::<crate::settings::Settings>();
	if !S.sidebar_groups_on {
		return Vec::new();
	}
	let mut Add: Vec<Item> = S
		.sidebar_groups
		.iter()
		.filter(|G| !G.folders.iter().any(|F| F == folder))
		.map(|G| {
			let (Name, F) = (G.name.clone(), folder.to_path_buf());
			Item::action(G.name.clone(), MenuIcon::Lucide(L::Layers), move |_, Cx| update(Cx, |G| {
				add_folders(G, &Name, std::slice::from_ref(&F));
			}))
		})
		.collect();
	if !Add.is_empty() {
		Add.push(Item::Separator);
	}
	let F = folder.to_path_buf();
	Add.push(Item::action(t!("Yeni grup…"), MenuIcon::Lucide(L::Plus), move |W, Cx| new_group_dialog(vec![F.clone()], W, Cx)));
	let mut Items = vec![Item::sub(t!("Gruba ekle"), MenuIcon::Lucide(L::Layers), Add)];
	let Holding: Vec<&SidebarGroup> = S.sidebar_groups.iter().filter(|G| G.folders.iter().any(|F| F == folder)).collect();
	for G in &Holding {
		let (Name, F) = (G.name.clone(), folder.to_path_buf());
		let Label = if Holding.len() > 1 { format!("{} ({})", t!("Gruptan kaldır"), G.name) } else { t!("Gruptan kaldır").to_string() };
		Items.push(Item::action(Label, MenuIcon::Lucide(L::X), move |_, Cx| update(Cx, |G| {
			remove_folder(G, &Name, &F);
		})));
	}
	Items

}

#[cfg(test)]
mod tests {
	use super::*;

	fn group(Name: &str, Folders: &[&str]) -> SidebarGroup {
		SidebarGroup { name: Name.into(), folders: Folders.iter().map(PathBuf::from).collect(), folded: false }
	}

	fn names(G: &SidebarGroup) -> Vec<String> {
		G.folders.iter().map(|F| F.to_string_lossy().into_owned()).collect()
	}

	#[test]
	fn a_name_is_trimmed_and_kept_unique_whatever_its_letter_case() {

		let Groups = [group("Projects", &[]), group("Work", &[])];
		assert_eq!(checked_name(&Groups, "  Photos ", None), Ok("Photos".to_string()));
		assert!(checked_name(&Groups, "   ", None).is_err());
		assert!(checked_name(&Groups, "work", None).is_err());
		assert_eq!(checked_name(&Groups, "WORK", Some("Work")), Ok("WORK".to_string()));
		assert!(checked_name(&Groups, "Projects", Some("Work")).is_err());

	}

	#[test]
	fn folders_are_added_once_and_removed_by_path() {

		let mut Groups = vec![group("P", &[r"D:\a"])];
		assert!(add_folders(&mut Groups, "P", &[r"D:\b".into(), r"D:\a".into()]));
		assert_eq!(names(&Groups[0]), [r"D:\a", r"D:\b"]);
		assert!(!add_folders(&mut Groups, "P", &[r"D:\b".into()]), "a folder the group holds is not added twice");
		assert!(!add_folders(&mut Groups, "nope", &[r"D:\c".into()]));
		assert!(remove_folder(&mut Groups, "P", Path::new(r"D:\a")));
		assert_eq!(names(&Groups[0]), [r"D:\b"]);
		assert!(!remove_folder(&mut Groups, "P", Path::new(r"D:\a")));

	}

	#[test]
	fn a_folder_moves_within_its_group_as_the_pins_do() {

		let mut Groups = vec![group("P", &["a", "b", "c", "d"])];
		assert!(move_folder(&mut Groups, "P", Path::new("a"), "P", Some(Path::new("c"))));
		assert_eq!(names(&Groups[0]), ["b", "c", "a", "d"]);
		assert!(move_folder(&mut Groups, "P", Path::new("d"), "P", Some(Path::new("b"))));
		assert_eq!(names(&Groups[0]), ["d", "b", "c", "a"]);
		assert!(move_folder(&mut Groups, "P", Path::new("d"), "P", None));
		assert_eq!(names(&Groups[0]), ["b", "c", "a", "d"]);
		assert!(!move_folder(&mut Groups, "P", Path::new("b"), "P", Some(Path::new("b"))), "let go on itself: nothing moves");

	}

	#[test]
	fn a_folder_moves_into_another_group() {

		let mut Groups = vec![group("P", &["a", "b"]), group("T", &["x", "y"])];
		assert!(move_folder(&mut Groups, "P", Path::new("a"), "T", Some(Path::new("y"))));
		assert_eq!(names(&Groups[0]), ["b"]);
		assert_eq!(names(&Groups[1]), ["x", "a", "y"]);
		assert!(move_folder(&mut Groups, "P", Path::new("b"), "T", None));
		assert_eq!(names(&Groups[1]), ["x", "a", "y", "b"]);
		let mut Groups = vec![group("P", &["a"]), group("T", &["a", "x"])];
		assert!(move_folder(&mut Groups, "P", Path::new("a"), "T", Some(Path::new("x"))));
		assert!(Groups[0].folders.is_empty());
		assert_eq!(names(&Groups[1]), ["a", "x"]);

	}

	#[test]
	fn groups_move_up_and_down_within_bounds() {

		let mut Groups = vec![group("A", &[]), group("B", &[]), group("C", &[])];
		assert!(!move_group(&mut Groups, "A", true));
		assert!(!move_group(&mut Groups, "C", false));
		assert!(move_group(&mut Groups, "C", true));
		assert!(move_group(&mut Groups, "A", false));
		assert_eq!(Groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["C", "A", "B"]);

	}

	#[test]
	fn rows_follow_a_folder_renamed_or_deleted() {

		let Groups = vec![group("P", &[r"D:\Projects\website", r"D:\Projects\app\web"]), group("T", &[r"C:\Work"])];
		let Moved = after_move(&Groups, Path::new(r"D:\Projects\app"), Some(Path::new(r"D:\Projects\app2"))).unwrap();
		assert_eq!(names(&Moved[0]), [r"D:\Projects\website", r"D:\Projects\app2\web"]);
		assert_eq!(Moved[1], Groups[1]);
		let Gone = after_move(&Groups, Path::new(r"D:\Projects\website"), None).unwrap();
		assert_eq!(names(&Gone[0]), [r"D:\Projects\app\web"]);
		assert!(after_move(&Groups, Path::new(r"E:\other"), None).is_none(), "nothing in a group: nothing to write");

	}
}

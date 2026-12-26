use std::path::{Path, PathBuf};

use crate::settings::{Project, Settings};

pub fn open(S: &mut Settings, Name: Option<&str>) {

	if S.project_open.as_deref() == Name || Name.is_some_and(|N| find(S, N).is_none()) {
		return;
	}
	put_away(S);
	match Name.and_then(|N| find(S, N)) {
		Some(I) => {
			S.pinned = Some(std::mem::take(&mut S.projects[I].pinned));
			S.sidebar_groups = std::mem::take(&mut S.projects[I].groups);
			S.project_open = Some(S.projects[I].name.clone());
		}
		None => {
			S.pinned = S.projects_outside_pinned.take();
			S.sidebar_groups = std::mem::take(&mut S.projects_outside_groups);
			S.project_open = None;
		}
	}

}

fn put_away(S: &mut Settings) {

	let (Pinned, Groups) = (S.pinned.take(), std::mem::take(&mut S.sidebar_groups));
	match S.project_open.take().and_then(|N| find(S, &N)) {
		Some(I) => {
			S.projects[I].pinned = Pinned.unwrap_or_default();
			S.projects[I].groups = Groups;
		}
		None => {
			S.projects_outside_pinned = Pinned;
			S.projects_outside_groups = Groups;
		}
	}

}

fn find(S: &Settings, Name: &str) -> Option<usize> {
	S.projects.iter().position(|P| P.name == Name)
}

pub fn add(S: &mut Settings, Name: &str, Folder: Option<PathBuf>) {

	let Name = free_name(S, Name, None);
	let Color = crate::tags::COLORS[S.projects.len() % crate::tags::COLORS.len()].1;
	S.projects.push(Project { name: Name.clone(), color: Color, pinned: Folder.into_iter().collect(), groups: Vec::new() });
	open(S, Some(&Name));

}

pub fn rename(S: &mut Settings, Name: &str, New: &str) {

	let Some(I) = find(S, Name).filter(|_| !New.trim().is_empty()) else { return };
	let New = free_name(S, New.trim(), Some(Name));
	if S.project_open.as_deref() == Some(Name) {
		S.project_open = Some(New.clone());
	}
	S.projects[I].name = New;

}

pub fn remove(S: &mut Settings, Name: &str) {

	if S.project_open.as_deref() == Some(Name) {
		open(S, None);
	}
	S.projects.retain(|P| P.name != Name);

}

pub fn recolor(S: &mut Settings, Name: &str, Color: u32) {
	if let Some(I) = find(S, Name) {
		S.projects[I].color = Color;
	}
}

fn free_name(S: &Settings, Name: &str, Except: Option<&str>) -> String {

	let Taken = |N: &str| S.projects.iter().any(|P| Some(P.name.as_str()) != Except && P.name.to_lowercase() == N.to_lowercase());
	if !Taken(Name) {
		return Name.to_string();
	}
	(2..).map(|I| format!("{Name} {I}")).find(|N| !Taken(N)).unwrap_or_default()

}

pub fn follow(S: &mut Settings, From: &Path, To: Option<&Path>) -> bool {

	let mut Changed = false;
	for project in &mut S.projects {
		Changed |= follow_in(&mut project.pinned, From, To);
		for Group in &mut project.groups {
			Changed |= follow_in(&mut Group.folders, From, To);
		}
	}
	if let Some(Pinned) = &mut S.projects_outside_pinned {
		Changed |= follow_in(Pinned, From, To);
	}
	for Group in &mut S.projects_outside_groups {
		Changed |= follow_in(&mut Group.folders, From, To);
	}
	Changed

}

fn follow_in(Folders: &mut Vec<PathBuf>, From: &Path, To: Option<&Path>) -> bool {

	let Some(Next) = crate::places::pins_after(Folders, From, To) else { return false };
	*Folders = Next;
	true

}

#[cfg(test)]
mod tests {
	use super::*;

	fn paths(List: &[&str]) -> Vec<PathBuf> {
		List.iter().map(PathBuf::from).collect()
	}

	#[test]
	fn each_project_has_its_own_folders() {

		let mut S = Settings { pinned: Some(paths(&["C:\\Everyday"])), ..Default::default() };
		add(&mut S, "Farm", Some("C:\\Farm".into()));
		assert_eq!((S.project_open.as_deref(), S.pinned.clone()), (Some("Farm"), Some(paths(&["C:\\Farm"]))));
		S.pinned = Some(paths(&["C:\\Farm", "C:\\Art"]));
		add(&mut S, "Film", None);
		assert_eq!(S.pinned, Some(Vec::new()));
		open(&mut S, Some("Farm"));
		assert_eq!(S.pinned, Some(paths(&["C:\\Farm", "C:\\Art"])));
		open(&mut S, Some("no such project"));
		assert_eq!(S.project_open.as_deref(), Some("Farm"));
		open(&mut S, None);
		assert_eq!((S.project_open.clone(), S.pinned.clone()), (None, Some(paths(&["C:\\Everyday"]))));

	}

	#[test]
	fn pins_nobody_changed_stay_the_usual_ones() {

		let mut S = Settings::default();
		assert_eq!(S.pinned, None);
		add(&mut S, "A", None);
		remove(&mut S, "A");
		assert_eq!((S.pinned, S.projects.len(), S.project_open), (None, 0, None));

	}

	#[test]
	fn names_stay_apart_and_the_open_project_is_renamed_with_its_folders() {

		let mut S = Settings::default();
		add(&mut S, "Art", None);
		add(&mut S, "art", Some("C:\\a".into()));
		assert_eq!(S.project_open.as_deref(), Some("art 2"));
		rename(&mut S, "art 2", " Models ");
		rename(&mut S, "Models", "  ");
		open(&mut S, None);
		open(&mut S, Some("Models"));
		assert_eq!(S.pinned, Some(paths(&["C:\\a"])));

	}

	#[test]
	fn folders_put_away_follow_a_rename() {

		let mut S = Settings { pinned: Some(paths(&["C:\\x\\y"])), ..Default::default() };
		add(&mut S, "A", Some("C:\\x".into()));
		add(&mut S, "B", None);
		assert!(follow(&mut S, Path::new("C:\\x"), Some(Path::new("C:\\z"))));
		assert_eq!(S.projects_outside_pinned, Some(paths(&["C:\\z\\y"])));
		assert_eq!(S.projects[0].pinned, paths(&["C:\\z"]));
		assert!(!follow(&mut S, Path::new("C:\\other"), None));

	}
}

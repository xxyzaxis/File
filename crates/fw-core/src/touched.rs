use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::navtree::norm;

#[derive(Debug, Clone, Default)]
pub struct Mapped(Vec<(char, String)>);

impl Mapped {
	pub fn new(List: impl IntoIterator<Item = (char, String)>) -> Self {
		Self(List.into_iter().map(|(L, Share)| (L.to_ascii_lowercase(), key(Path::new(&Share)))).filter(|(_, K)| K.starts_with(r"\\")).collect())
	}

	fn key(&self, P: &Path) -> String {

		let K = key(P);
		let mut C = K.chars();
		if let (Some(L), Some(':')) = (C.next(), C.next())
			&& let Some((_, Share)) = self.0.iter().find(|(M, _)| *M == L)
		{
			return format!("{Share}{}", C.as_str().trim_end_matches('\\'));
		}
		K

	}

	fn on_letters(&self, Key: &str) -> impl Iterator<Item = String> {
		self.0.iter().filter_map(move |(L, Share)| match Key.strip_prefix(Share.as_str())? {
			"" => Some(format!("{L}:\\")),
			Rest => Rest.starts_with('\\').then(|| format!("{L}:{Rest}")),
		})
	}
}

#[derive(Debug, Clone, Default)]
pub struct Touched {
	dirs: HashMap<String, bool>,
	trees: HashMap<String, bool>,
	mapped: Mapped,
}

fn key(P: &Path) -> String {

	let K = norm(P);
	let K = match K.strip_prefix(r"\\?\unc\") {
		Some(Rest) => format!(r"\\{Rest}"),
		None => K,
	};
	match K.strip_prefix(r"\\wsl$\") {
		Some(Rest) => format!(r"\\wsl.localhost\{Rest}"),
		None => K,
	}

}

fn split(Key: &str) -> Option<(String, &str)> {

	let (Dir, Name) = Key.rsplit_once('\\')?;
	if Dir.is_empty() || Name.is_empty() {
		return None;
	}
	Some((if Dir.ends_with(':') { format!("{Dir}\\") } else { Dir.to_string() }, Name))

}

impl Touched {
	pub fn by_transfer(Moved: bool, Sources: &[PathBuf], Dest: &Path, mapped: Mapped, mut Remote: impl FnMut(&Path) -> bool) -> Self {

		let mut T = Self { mapped, ..Self::default() };
		let (To, ToRemote) = (T.mapped.key(Dest), Remote(Dest));
		for S in Sources {
			let From = T.mapped.key(S);
			let Some((Dir, Name)) = split(&From) else { continue };
			T.trees.insert(format!("{}\\{Name}", To.trim_end_matches('\\')), ToRemote);
			if Moved {
				let Remote = *T.dirs.entry(Dir).or_insert_with(|| Remote(S));
				T.trees.insert(From, Remote);
			}
		}
		T.dirs.insert(To, ToRemote);
		T

	}

	pub fn by_delete(Paths: &[PathBuf], mapped: Mapped, mut Remote: impl FnMut(&Path) -> bool) -> Self {

		let mut T = Self { mapped, ..Self::default() };
		for P in Paths {
			let Item = T.mapped.key(P);
			let Some((Dir, _)) = split(&Item) else { continue };
			let Remote = *T.dirs.entry(Dir).or_insert_with(|| Remote(P));
			T.trees.insert(Item, Remote);
		}
		T

	}

	pub fn within(Dirs: &[PathBuf], mapped: Mapped, mut Remote: impl FnMut(&Path) -> bool) -> Self {

		let mut T = Self { mapped, ..Self::default() };
		for D in Dirs {
			let Key = T.mapped.key(D);
			if T.dirs.contains_key(&Key) {
				continue;
			}
			let Remote = Remote(D);
			T.dirs.insert(Key.clone(), Remote);
			T.trees.insert(Key, Remote);
		}
		T

	}

	pub fn changed(&self, Dir: &Path) -> Option<bool> {

		let mut At = self.mapped.key(Dir);
		if let Some(&Remote) = self.dirs.get(&At) {
			return Some(Remote);
		}
		loop {
			if let Some(&Remote) = self.trees.get(&At) {
				return Some(Remote);
			}
			At = split(&At)?.0;
		}

	}

	pub fn inside(&self, Dir: &Path) -> bool {

		let At = self.mapped.key(Dir);
		let Below = format!("{}\\", At.trim_end_matches('\\'));
		self.dirs.keys().chain(self.trees.keys()).any(|K| *K == At || K.starts_with(&Below))

	}

	pub fn all_dirs(&self) -> Vec<PathBuf> {

		let mut Out = Vec::new();
		for Key in self.dirs.keys().chain(self.trees.keys()) {
			Out.push(PathBuf::from(Key));
			Out.extend(self.mapped.on_letters(Key).map(PathBuf::from));
		}
		Out

	}

	pub fn remote_dirs(&self) -> Vec<PathBuf> {

		let mut Out = Vec::new();
		for (Key, _) in self.dirs.iter().filter(|&(_, &Remote)| Remote) {
			Out.push(PathBuf::from(Key));
			Out.extend(self.mapped.on_letters(Key).map(PathBuf::from));
			if let Some(Rest) = Key.strip_prefix(r"\\wsl.localhost\") {
				Out.push(PathBuf::from(format!(r"\\wsl$\{Rest}")));
			}
		}
		Out

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn paths(List: &[&str]) -> Vec<PathBuf> {
		List.iter().map(PathBuf::from).collect()
	}

	fn unc(P: &Path) -> bool {
		P.to_string_lossy().starts_with(r"\\")
	}

	#[test]
	fn a_move_changes_the_folder_it_takes_from_and_the_one_it_goes_to() {

		let T = Touched::by_transfer(true, &paths(&[r"\\wsl.localhost\Ubuntu\home\me\a.txt"]), Path::new(r"C:\in"), Mapped::default(), unc);
		assert_eq!(T.changed(Path::new(r"\\wsl.localhost\Ubuntu\home\me")), Some(true));
		assert_eq!(T.changed(Path::new(r"\\WSL.LOCALHOST\ubuntu\home\me\")), Some(true), "case and a closing separator");
		assert_eq!(T.changed(Path::new(r"C:\in")), Some(false), "a local folder has its watcher");
		assert_eq!(T.changed(Path::new(r"\\wsl.localhost\Ubuntu\home")), None);
		assert_eq!(T.changed(Path::new(r"\\wsl.localhost\Ubuntu\home\me\other")), None);
		assert_eq!(T.remote_dirs(), paths(&[r"\\wsl.localhost\ubuntu\home\me", r"\\wsl$\ubuntu\home\me"]));

	}

	#[test]
	fn a_change_anywhere_inside_a_folder_is_inside_it_and_nowhere_else() {

		let T = Touched::by_delete(&paths(&[r"C:\top\data\sub\g.bin"]), Mapped::default(), unc);
		assert!(T.inside(Path::new(r"C:\top\data\sub")), "the folder the item was deleted from");
		assert!(T.inside(Path::new(r"C:\top\data")), "a folder above it");
		assert!(T.inside(Path::new(r"C:\")), "the drive");
		assert!(T.inside(Path::new(r"c:\TOP\")), "case and a closing separator");
		assert!(!T.inside(Path::new(r"C:\top\database")), "a name that only begins the same");
		assert!(!T.inside(Path::new(r"C:\top\data\other")), "a folder beside it");
		let M = Touched::by_transfer(false, &paths(&[r"D:\a.txt"]), Path::new(r"C:\top\in"), Mapped::default(), unc);
		assert!(M.inside(Path::new(r"C:\top")), "a paste into a folder inside it");
		assert!(!M.inside(Path::new(r"D:\")), "a copy changes nothing where it takes from");

	}

	#[test]
	fn work_in_a_folder_changes_its_list_and_what_is_under_it() {

		let mut Asked = 0;
		let Dirs = paths(&[r"\\wsl.localhost\Ubuntu\home\me", r"\\WSL.LOCALHOST\ubuntu\home\me\", r"C:\pics"]);
		let T = Touched::within(&Dirs, Mapped::default(), |P| {
			Asked += 1;
			unc(P)
		});
		assert_eq!(Asked, 2, "one question for each folder, whatever its spelling");
		assert_eq!(T.changed(Path::new(r"\\wsl.localhost\Ubuntu\home\me")), Some(true), "an archive made there");
		assert_eq!(T.changed(Path::new(r"\\wsl$\Ubuntu\home\me\archive")), Some(true), "the folder an extraction made there");
		assert_eq!(T.changed(Path::new(r"C:\pics")), Some(false), "a local folder has its watcher");
		assert_eq!(T.changed(Path::new(r"\\wsl.localhost\Ubuntu\home")), None, "the folder above is not changed");
		assert!(T.inside(Path::new(r"\\wsl.localhost\Ubuntu\home")), "but its size is");

	}

	#[test]
	fn a_copy_leaves_the_folder_it_takes_from_alone() {

		let T = Touched::by_transfer(false, &paths(&[r"\\nas\share\a.txt"]), Path::new(r"\\nas\in"), Mapped::default(), unc);
		assert_eq!(T.changed(Path::new(r"\\nas\share")), None);
		assert_eq!(T.changed(Path::new(r"\\nas\in")), Some(true));

	}

	#[test]
	fn an_upload_changes_the_servers_folder_it_goes_into() {

		for (Dest, Shown) in [
			("ftp://u:pw@h:2121/in", r"ftp://u:pw@h:2121\in"),
			(r"ftp://h\in", "ftp://h/in/"),
			("sftp://me@h:22/in", r"SFTP://me@h:22\in"),
		] {
			let T = Touched::by_transfer(false, &paths(&[r"C:\out\album"]), Path::new(Dest), Mapped::default(), unc);
			assert_eq!(T.changed(Path::new(Shown)), Some(false), "{Shown}");
			assert_eq!(T.changed(&Path::new(Shown).join("album")), Some(false), "a folder that was written into");
			assert_eq!(T.changed(&Path::new(Shown).join("other")), None);
			assert_eq!(T.changed(Path::new("ftp://other/in")), None, "another server");
			assert_eq!(T.changed(Path::new(r"C:\out")), None, "a copy changes nothing where it takes from");
		}
		let Root = Touched::by_transfer(true, &paths(&[r"C:\out\a.txt"]), Path::new("ftp://h/"), Mapped::default(), unc);
		assert_eq!(Root.changed(Path::new("ftp://h")), Some(false), "the server's root, with and without its slash");
		assert_eq!(Root.changed(Path::new("ftp://h/in")), None);
		assert_eq!(Root.changed(Path::new(r"C:\out")), Some(false), "a move changes the folder it takes from");

	}

	#[test]
	fn the_spellings_of_one_wsl_folder_are_the_same_folder() {

		let T = Touched::by_transfer(true, &paths(&[r"\\wsl$\Ubuntu\tmp\a.txt"]), Path::new(r"C:\in"), Mapped::default(), unc);
		assert_eq!(T.changed(Path::new(r"\\wsl.localhost\Ubuntu\tmp")), Some(true));
		assert_eq!(T.changed(Path::new(r"\\?\UNC\wsl$\Ubuntu\tmp")), Some(true));

	}

	#[test]
	fn a_pane_in_a_moved_folder_or_in_one_that_was_merged_into_is_reached() {

		let T = Touched::by_transfer(true, &paths(&[r"\\nas\share\album"]), Path::new(r"Z:\"), Mapped::default(), |P| unc(P) || P.starts_with(r"Z:\"));
		assert_eq!(T.changed(Path::new(r"\\nas\share\album\2024")), Some(true));
		assert_eq!(T.changed(Path::new(r"\\nas\share\albums")), None, "a name that only begins the same");
		assert_eq!(T.changed(Path::new(r"Z:\album\2024")), Some(true));
		assert_eq!(T.changed(Path::new(r"Z:\")), Some(true), "a drive's root");
		assert_eq!(T.changed(Path::new(r"Z:\other")), None);

	}

	#[test]
	fn a_move_out_of_a_drives_root_names_that_root() {

		let T = Touched::by_transfer(true, &paths(&[r"Z:\a.txt", r"Z:\b.txt"]), Path::new(r"C:\in"), Mapped::default(), |P| P.to_string_lossy().starts_with("Z:"));
		assert_eq!(T.changed(Path::new(r"Z:\")), Some(true));
		assert_eq!(T.remote_dirs(), paths(&[r"z:\"]));

	}

	#[test]
	fn a_connected_letter_and_its_share_are_the_same_folder() {

		let mapped = || Mapped::new([('Z', r"\\NAS\Media".to_string()), ('W', r"\\wsl$\Ubuntu".to_string()), ('Y', r"\\nas\media\deep".to_string())]);
		let Net = |P: &Path| unc(P) || !P.to_string_lossy().starts_with("C:");
		let T = Touched::by_transfer(true, &paths(&[r"\\nas\media\new\a.txt"]), Path::new(r"C:\in"), mapped(), Net);
		assert_eq!(T.changed(Path::new(r"Z:\new")), Some(true));
		assert_eq!(T.changed(Path::new(r"\\?\Z:\New\")), Some(true));
		assert_eq!(T.changed(Path::new(r"Z:\")), None);
		assert_eq!(T.remote_dirs(), paths(&[r"\\nas\media\new", r"z:\new"]));
		let T = Touched::by_transfer(true, &paths(&[r"Z:\deep\a.txt"]), Path::new(r"C:\in"), mapped(), Net);
		assert_eq!(T.changed(Path::new(r"\\nas\media\deep")), Some(true));
		assert_eq!(T.changed(Path::new(r"Y:\")), Some(true), "a letter connected to a folder inside the share");
		assert_eq!(T.remote_dirs(), paths(&[r"\\nas\media\deep", r"z:\deep", r"y:\"]));
		let T = Touched::by_delete(&paths(&[r"Z:\a.txt", r"\\nas\media2\b.txt"]), mapped(), Net);
		assert_eq!(T.changed(Path::new(r"\\nas\media")), Some(true));
		let Dirs = T.remote_dirs();
		assert_eq!(Dirs.len(), 3, "{Dirs:?}");
		assert!(Dirs.contains(&PathBuf::from(r"z:\")) && Dirs.contains(&PathBuf::from(r"\\nas\media2")));
		let T = Touched::by_delete(&paths(&[r"\\wsl.localhost\Ubuntu\tmp\a.txt"]), mapped(), Net);
		assert_eq!(T.changed(Path::new(r"W:\tmp")), Some(true));

	}

	#[test]
	fn a_letter_that_is_not_connected_stays_itself() {

		let mapped = Mapped::new([('Z', r"\\nas\media".to_string()), ('X', "not a share".to_string())]);
		let T = Touched::by_delete(&paths(&[r"X:\d\a.txt", r"C:\d\b.txt"]), mapped, |_| false);
		assert_eq!(T.changed(Path::new(r"X:\d")), Some(false));
		assert_eq!(T.changed(Path::new(r"C:\d")), Some(false));
		assert_eq!(T.changed(Path::new(r"Z:\d")), None);

	}

	#[test]
	fn a_deletion_changes_the_folders_the_items_were_in_and_what_was_in_them() {

		let T = Touched::by_delete(&paths(&[r"\\nas\share\album", r"\\wsl$\Ubuntu\tmp\a.txt", r"C:\x\b.txt"]), Mapped::default(), unc);
		assert_eq!(T.changed(Path::new(r"\\nas\share")), Some(true));
		assert_eq!(T.changed(Path::new(r"\\nas\share\album\2024")), Some(true), "a pane in the deleted folder");
		assert_eq!(T.changed(Path::new(r"\\nas\share\other")), None);
		assert_eq!(T.changed(Path::new(r"\\wsl.localhost\Ubuntu\tmp")), Some(true));
		assert_eq!(T.changed(Path::new(r"C:\x")), Some(false), "a local folder has its watcher");

	}

	#[test]
	fn each_folder_is_asked_about_once() {

		let mut Asked = 0;
		let Sources: Vec<PathBuf> = (0..1000).map(|I| PathBuf::from(format!(r"Z:\from\{I}.txt"))).collect();
		Touched::by_transfer(true, &Sources, Path::new(r"C:\in"), Mapped::default(), |_| {
			Asked += 1;
			true
		});
		assert_eq!(Asked, 2);

	}
}

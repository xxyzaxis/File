use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::GroupBy;

const KEPT: usize = 64;

#[derive(Default)]
pub(super) struct FoldMemory(Vec<(PathBuf, GroupBy, HashSet<String>)>);

impl FoldMemory {
	pub(super) fn keep(&mut self, path: &Path, Group: GroupBy, Folded: &HashSet<String>) {

		self.0.retain(|(P, ..)| P != path);
		if Folded.is_empty() {
			return;
		}
		self.0.push((path.to_path_buf(), Group, Folded.clone()));
		if self.0.len() > KEPT {
			self.0.remove(0);
		}

	}

	pub(super) fn of(&self, path: &Path) -> Option<(GroupBy, HashSet<String>)> {
		self.0.iter().find(|(P, ..)| P == path).map(|(_, Group, Folded)| (*Group, Folded.clone()))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn folded(Labels: &[&str]) -> HashSet<String> {
		Labels.iter().map(|S| S.to_string()).collect()
	}

	#[test]
	fn the_folded_groups_of_a_folder_come_back_with_their_grouping() {

		let mut M = FoldMemory::default();
		let Dir = Path::new(r"C:\a");
		M.keep(Dir, GroupBy::Modified, &folded(&["Last week", "Earlier this month"]));
		assert_eq!(M.of(Dir), Some((GroupBy::Modified, folded(&["Last week", "Earlier this month"]))));
		assert_eq!(M.of(Path::new(r"C:\b")), None);

	}

	#[test]
	fn a_folder_left_all_open_is_forgotten() {

		let mut M = FoldMemory::default();
		let Dir = Path::new(r"C:\a");
		M.keep(Dir, GroupBy::Modified, &folded(&["Today"]));
		M.keep(Dir, GroupBy::Modified, &HashSet::new());
		assert_eq!(M.of(Dir), None);

	}

	#[test]
	fn leaving_a_folder_again_replaces_what_was_kept_and_the_oldest_folder_goes_first() {

		let mut M = FoldMemory::default();
		let Dir = Path::new(r"C:\a");
		M.keep(Dir, GroupBy::Modified, &folded(&["Today"]));
		M.keep(Dir, GroupBy::Modified, &folded(&["Yesterday"]));
		assert_eq!(M.of(Dir), Some((GroupBy::Modified, folded(&["Yesterday"]))));
		for I in 0..KEPT {
			M.keep(&PathBuf::from(format!(r"C:\f{I}")), GroupBy::Modified, &folded(&["Today"]));
		}
		assert_eq!(M.of(Dir), None, "older than the {KEPT} folders left after it");
		assert!(M.of(Path::new(r"C:\f0")).is_some());

	}
}

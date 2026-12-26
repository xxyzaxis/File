use std::cmp::Ordering;
use std::collections::HashMap;

use crate::entry::Entry;
use crate::sort::{SortKey, natural_cmp};

pub const NO_RANK: u32 = u32::MAX;

pub const ATTR_PINNED: u32 = 0x0008_0000;

pub const SYNC_ONLINE_ONLY: u8 = 0;
pub const SYNC_AVAILABLE: u8 = 1;
pub const SYNC_ALWAYS_HERE: u8 = 2;
pub const SYNC_NONE: u8 = 3;

pub fn sync_rank(E: &Entry) -> u8 {
	if E.is_cloud_placeholder() {
		SYNC_ONLINE_ONLY
	} else if E.cloud && E.attrs & ATTR_PINNED != 0 {
		SYNC_ALWAYS_HERE
	} else if E.cloud {
		SYNC_AVAILABLE
	} else {
		SYNC_NONE
	}
}

pub fn tag_rank(Tags: &[u32], OrderOf: &dyn Fn(u32) -> Option<u32>) -> u32 {
	Tags.iter().filter_map(|&T| OrderOf(T)).min().unwrap_or(NO_RANK)
}

pub fn path_cmp(A: &str, B: &str) -> Ordering {

	let mut Ai = A.split(['\\', '/']).filter(|C| !C.is_empty());
	let mut Bi = B.split(['\\', '/']).filter(|C| !C.is_empty());
	loop {
		match (Ai.next(), Bi.next()) {
			(None, None) => return Ordering::Equal,
			(None, Some(_)) => return Ordering::Less,
			(Some(_), None) => return Ordering::Greater,
			(Some(X), Some(Y)) => {
				let O = natural_cmp(X, Y);
				if O != Ordering::Equal {
					return O;
				}
			}
		}
	}

}

pub fn rank_paths<'a>(Folders: impl IntoIterator<Item = &'a str>) -> Vec<u32> {

	let Keys: Vec<String> = Folders.into_iter().map(folder_key).collect();
	let mut Distinct: Vec<&str> = {
		let mut Seen: HashMap<&str, ()> = HashMap::new();
		Keys.iter().map(|K| K.as_str()).filter(|K| Seen.insert(*K, ()).is_none()).collect()
	};
	Distinct.sort_by(|X, Y| path_cmp(X, Y));
	let mut RankOf: HashMap<&str, u32> = HashMap::with_capacity(Distinct.len());
	let mut Next = 0u32;
	for (I, F) in Distinct.iter().enumerate() {
		if I > 0 && path_cmp(Distinct[I - 1], F) != Ordering::Equal {
			Next += 1;
		}
		RankOf.insert(*F, Next);
	}
	Keys.iter().map(|K| RankOf[K.as_str()]).collect()

}

fn folder_key(F: &str) -> String {

	let mut Out = String::with_capacity(F.len());
	for C in F.split(['\\', '/']).filter(|C| !C.is_empty()) {
		if !Out.is_empty() {
			Out.push('\\');
		}
		Out.push_str(&C.to_lowercase());
	}
	Out

}

pub fn patch_ranked(
	Spec: &crate::sort::SortSpec,
	Fresh: &[Entry],
	Kept: usize,
	SortedOld: &[u32],
	Remap: &[u32],
	OldRanks: &[u32],
	RankOfNew: impl Fn(&Entry) -> u32,
) -> Vec<u32> {

	let mut Ranks = vec![NO_RANK; Fresh.len()];
	for (Old, &New) in Remap.iter().enumerate() {
		if New != u32::MAX {
			Ranks[New as usize] = OldRanks.get(Old).copied().unwrap_or(NO_RANK);
		}
	}
	for J in Kept..Fresh.len() {
		Ranks[J] = RankOfNew(&Fresh[J]);
	}
	let mut V: Vec<u32> = SortedOld.iter().filter_map(|&I| Remap.get(I as usize).copied().filter(|&J| J != u32::MAX)).collect();
	for J in Kept..Fresh.len() {
		let Pos = V.partition_point(|&X| Spec.compare_ranked(&Fresh[X as usize], Ranks[X as usize], &Fresh[J], Ranks[J]) == Ordering::Less);
		V.insert(Pos, J as u32);
	}
	V

}

impl SortKey {
	pub fn is_extra(self) -> bool {
		matches!(self, SortKey::Tag | SortKey::Path | SortKey::Sync)
	}

	pub fn needs_ranks(self) -> bool {
		matches!(self, SortKey::Tag | SortKey::Path)
	}

	pub fn stored(self) -> (SortKey, Option<&'static str>) {
		match self {
			SortKey::Tag => (SortKey::Name, Some("tag")),
			SortKey::Path => (SortKey::Name, Some("path")),
			SortKey::Sync => (SortKey::Name, Some("sync")),
			Old => (Old, None),
		}
	}

	pub fn from_stored(Base: SortKey, Extra: Option<&str>) -> SortKey {
		match Extra {
			Some("tag") => SortKey::Tag,
			Some("path") => SortKey::Path,
			Some("sync") => SortKey::Sync,
			_ => Base,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::entry::{EntryKind, attrs};
	use crate::sort::{SortDir, SortSpec};

	fn file(Name: &str, A: u32) -> Entry {
		Entry::new(Name, EntryKind::File, 1, 1, 1, A)
	}

	#[test]
	fn a_pinned_attribute_without_the_cloud_tag_is_no_sync_state() {

		let Old = file("old", attrs::DIRECTORY | ATTR_PINNED);
		assert_eq!(sync_rank(&Old), SYNC_NONE);
		let mut Live = file("live", attrs::DIRECTORY | ATTR_PINNED);
		Live.cloud = true;
		assert_eq!(sync_rank(&Live), SYNC_ALWAYS_HERE);

	}

	#[test]
	fn sync_states_follow_the_columns_three_cases_in_the_stated_order() {

		let Online = file("a", attrs::OFFLINE);
		let Recall = file("b", attrs::RECALL_ON_DATA_ACCESS);
		let mut Here = file("c", attrs::ARCHIVE);
		Here.cloud = true;
		let mut Pinned = file("d", attrs::ARCHIVE | ATTR_PINNED);
		Pinned.cloud = true;
		let Both = file("e", attrs::OFFLINE | ATTR_PINNED);
		let Plain = file("f", attrs::DIRECTORY);
		assert_eq!([&Online, &Recall, &Here, &Pinned, &Both, &Plain].map(sync_rank), [0, 0, 1, 2, 0, SYNC_NONE]);
		let Es = vec![Pinned, Here, Online, Recall, Plain];
		let mut Idx: Vec<u32> = (0..5).collect();
		SortSpec { key: SortKey::Sync, ..SortSpec::default() }.sort_indices(&Es, &mut Idx);
		assert_eq!(Idx, vec![2, 3, 1, 0, 4]);
		SortSpec { key: SortKey::Sync, dir: SortDir::Desc, ..SortSpec::default() }.sort_indices(&Es, &mut Idx);
		assert_eq!(Idx, vec![0, 1, 3, 2, 4]);

	}

	#[test]
	fn a_tag_rank_is_the_lowest_position_in_the_users_list() {

		let Order = |T: u32| match T {
			10 => Some(0),
			20 => Some(1),
			30 => Some(2),
			_ => None,
		};
		assert_eq!(tag_rank(&[30, 20], &Order), 1);
		assert_eq!(tag_rank(&[20, 10], &Order), 0);
		assert_eq!(tag_rank(&[], &Order), NO_RANK);
		assert_eq!(tag_rank(&[99], &Order), NO_RANK);
		assert_eq!(tag_rank(&[99, 30], &Order), 2);

	}

	#[test]
	fn tagged_items_come_first_by_tag_order_then_name_and_untagged_stay_last_both_ways() {

		let Es = vec![
			file("untagged-b", 0),
			file("blue-a", 0),
			file("red-z", 0),
			file("red-a", 0),
			file("untagged-a", 0),
			Entry::new("a-dir", EntryKind::Dir, 0, 1, 1, 0),
		];
		let Ranks = vec![NO_RANK, 1, 0, 0, NO_RANK, 0];
		let mut Idx: Vec<u32> = (0..6).collect();
		let Asc = SortSpec { key: SortKey::Tag, ..SortSpec::default() };
		Asc.sort_indices_ranked(&Es, &Ranks, &mut Idx);
		assert_eq!(Idx, vec![5, 3, 2, 1, 4, 0]);
		let Desc = SortSpec { dir: SortDir::Desc, ..Asc };
		Desc.sort_indices_ranked(&Es, &Ranks, &mut Idx);
		assert_eq!(Idx, vec![5, 1, 2, 3, 0, 4]);
		let Mixed = SortSpec { dirs_first: false, ..Asc };
		Mixed.sort_indices_ranked(&Es, &Ranks, &mut Idx);
		assert_eq!(Idx, vec![5, 3, 2, 1, 4, 0]);

	}

	#[test]
	fn a_rank_vector_that_is_too_short_does_not_panic_and_counts_as_none() {

		let Es = vec![file("b", 0), file("a", 0), file("c", 0)];
		let mut Idx: Vec<u32> = (0..3).collect();
		SortSpec { key: SortKey::Tag, ..SortSpec::default() }.sort_indices_ranked(&Es, &[0], &mut Idx);
		assert_eq!(Idx, vec![0, 1, 2]);

	}

	#[test]
	fn folder_paths_compare_component_by_component() {

		assert_eq!(path_cmp(r"C:\a\z", r"C:\a b"), Ordering::Less);
		assert_eq!(path_cmp(r"C:\a", r"C:\a\b"), Ordering::Less);
		assert_eq!(path_cmp(r"C:\d2", r"C:\d10"), Ordering::Less);
		assert_ne!(path_cmp(r"C:\A", r"c:\a"), Ordering::Equal);
		assert_eq!(path_cmp(r"C:\A", r"c:\a"), path_cmp(r"c:\a", r"C:\A").reverse());
		assert_eq!(path_cmp(r"C:\x\", r"C:\x"), Ordering::Equal);
		assert_eq!(path_cmp("C:/x/y", r"C:\x\y"), Ordering::Equal);

	}

	#[test]
	fn paths_are_ranked_by_folder_and_equal_folders_share_a_rank() {

		let Folders = [r"D:\b", r"C:\z", r"C:\a\sub", r"D:\b", r"C:\a", r"C:\z"];
		assert_eq!(rank_paths(Folders), vec![3, 2, 1, 3, 0, 2]);
		assert!(rank_paths(std::iter::empty::<&str>()).is_empty());

	}

	#[test]
	fn a_sort_by_path_groups_by_folder_then_name() {

		let Es = vec![file("b.txt", 0), file("a.txt", 0), file("z.txt", 0), file("a.txt", 0)];
		let Folders = [r"C:\two", r"C:\two", r"C:\one", r"C:\one"];
		let Ranks = rank_paths(Folders);
		let mut Idx: Vec<u32> = (0..4).collect();
		let Spec = SortSpec { key: SortKey::Path, ..SortSpec::default() };
		Spec.sort_indices_ranked(&Es, &Ranks, &mut Idx);
		assert_eq!(Idx, vec![3, 2, 1, 0]);
		let Desc = SortSpec { dir: SortDir::Desc, ..Spec };
		Desc.sort_indices_ranked(&Es, &Ranks, &mut Idx);
		assert_eq!(Idx, vec![0, 1, 2, 3]);

	}

	#[test]
	fn spellings_of_one_folder_that_differ_in_case_share_a_rank_and_stay_one_block() {

		let Folders = [r"C:\Users\Foo", r"C:\Users\Zed", r"c:\users\foo"];
		assert_eq!(rank_paths(Folders), vec![0, 1, 0]);
		let Es = vec![file("b.txt", 0), file("a.txt", 0), file("c.txt", 0)];
		let Ranks = rank_paths(Folders);
		let mut Idx: Vec<u32> = (0..3).collect();
		SortSpec { key: SortKey::Path, ..SortSpec::default() }.sort_indices_ranked(&Es, &Ranks, &mut Idx);
		assert_eq!(Idx, vec![0, 2, 1]);

	}

	#[test]
	fn a_sort_by_path_keeps_each_folders_hits_together_with_folders_first_only_inside_a_folder() {

		let Dir = |N: &str| Entry::new(N, EntryKind::Dir, 0, 1, 1, 0);
		let Es = vec![Dir("x"), file("a", 0), Dir("y"), file("b", 0)];
		let Folders = [r"C:\two", r"C:\one", r"C:\one", r"C:\two"];
		let Ranks = rank_paths(Folders);
		let mut Idx: Vec<u32> = (0..4).collect();
		let Spec = SortSpec { key: SortKey::Path, ..SortSpec::default() };
		Spec.sort_indices_ranked(&Es, &Ranks, &mut Idx);
		assert_eq!(Idx, vec![2, 1, 0, 3]);
		let Desc = SortSpec { dir: SortDir::Desc, ..Spec };
		Desc.sort_indices_ranked(&Es, &Ranks, &mut Idx);
		assert_eq!(Idx, vec![0, 3, 2, 1]);
		let Mixed = SortSpec { dirs_first: false, ..Spec };
		Mixed.sort_indices_ranked(&Es, &Ranks, &mut Idx);
		assert_eq!(Idx, vec![1, 2, 3, 0]);

	}

	#[test]
	fn patching_a_ranked_order_removes_the_gone_and_places_the_new_by_their_rank() {

		let OldRanks = vec![0, NO_RANK, 1, NO_RANK];
		let OldSorted = vec![0u32, 2, 1, 3];
		let Fresh = vec![file("a", 0), file("d", 0), file("e", 0), file("c", 0)];
		let Remap = vec![0, u32::MAX, u32::MAX, 1];
		let Spec = SortSpec { key: SortKey::Tag, ..SortSpec::default() };
		let V = patch_ranked(&Spec, &Fresh, 2, &OldSorted, &Remap, &OldRanks, |E| if &*E.name == "c" { 1 } else { NO_RANK });
		assert_eq!(V, vec![0, 3, 1, 2]);
		let Ranks = vec![0, NO_RANK, NO_RANK, 1];
		let mut Full: Vec<u32> = (0..4).collect();
		Spec.sort_indices_ranked(&Fresh, &Ranks, &mut Full);
		assert_eq!(V, Full);

	}

	#[test]
	fn the_new_keys_are_stored_as_name_plus_their_own_name_and_read_back() {

		for K in [SortKey::Tag, SortKey::Path, SortKey::Sync] {
			let (Base, Extra) = K.stored();
			assert_eq!(Base, SortKey::Name, "an older build must be able to read {K:?}");
			assert_eq!(SortKey::from_stored(Base, Extra), K);
			assert!(K.is_extra());
		}
		for K in [SortKey::Name, SortKey::Modified, SortKey::Created, SortKey::Size, SortKey::Type] {
			assert_eq!(K.stored(), (K, None));
			assert_eq!(SortKey::from_stored(K, None), K);
			assert!(!K.is_extra());
		}
		assert_eq!(SortKey::from_stored(SortKey::Size, Some("owner")), SortKey::Size);
		assert!(SortKey::Tag.needs_ranks() && SortKey::Path.needs_ranks());
		assert!(!SortKey::Sync.needs_ranks() && !SortKey::Name.needs_ranks());

	}
}

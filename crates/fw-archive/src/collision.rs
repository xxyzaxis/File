use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::{ArchiveEntry, sanitize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictEntry {
	pub path: String,
	pub dest: String,
	pub size: u64,
	pub is_dir: bool,
	pub modified_ms: i64,
	rel: PathBuf,
	order: usize,
}

impl ConflictEntry {
	fn key(&self) -> MemberKey {
		(self.dest.clone(), self.is_dir)
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseConflict {
	pub name: String,
	pub entries: Vec<ConflictEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CollisionChoice {
	#[default]
	KeepBoth,
	KeepFirst,
	KeepLast,
}

type MemberKey = (String, bool);

pub fn plan(Entries: &[ArchiveEntry], CaseInsensitive: bool) -> Vec<CaseConflict> {

	let Ordered: Vec<(usize, &ArchiveEntry)> = Entries.iter().enumerate().collect();
	plan_ordered(&Ordered, CaseInsensitive)

}

pub(crate) fn plan_ordered(Entries: &[(usize, &ArchiveEntry)], CaseInsensitive: bool) -> Vec<CaseConflict> {

	let mut Buckets: HashMap<String, Vec<ConflictEntry>> = HashMap::new();
	let mut OrderOfKey: Vec<String> = Vec::new();
	let mut ImplicitDir: HashMap<String, (usize, String, PathBuf)> = HashMap::new();

	for &(Ix, E) in Entries {
		if E.is_link {
			continue;
		}
		let Ok(Some(Rel)) = sanitize(&E.path) else { continue };
		let Parts: Vec<String> = Rel.components().map(|C| C.as_os_str().to_string_lossy().into_owned()).collect();
		if Parts.is_empty() {
			continue;
		}
		let mut Anc = String::new();
		let mut AncPath = PathBuf::new();
		for (I, Part) in Parts.iter().enumerate() {
			if I > 0 {
				Anc.push('/');
			}
			Anc.push_str(Part);
			AncPath.push(Part);
			if I + 1 < Parts.len() {
				let Folded = if CaseInsensitive { Anc.to_lowercase() } else { Anc.clone() };
				ImplicitDir.entry(Folded).or_insert_with(|| (Ix, Anc.clone(), AncPath.clone()));
			}
		}
		let Dest = Parts.join("/");
		let Key = if CaseInsensitive { Dest.to_lowercase() } else { Dest.clone() };
		if !Buckets.contains_key(&Key) {
			OrderOfKey.push(Key.clone());
		}
		Buckets.entry(Key).or_default().push(ConflictEntry {
			path: E.path.clone(),
			dest: Dest,
			size: E.size,
			is_dir: E.is_dir,
			modified_ms: E.modified_ms,
			rel: Rel,
			order: Ix,
		});
	}

	let mut Out = Vec::new();
	for Key in OrderOfKey {
		let mut Members = Buckets.remove(&Key).unwrap_or_default();
		if Members.is_empty() {
			continue;
		}
		if !Members.iter().any(|M| M.is_dir)
			&& let Some((Order, Dest, Rel)) = ImplicitDir.get(&Key)
		{
			Members.push(ConflictEntry {
				path: format!("{Dest}/"),
				dest: Dest.clone(),
				size: 0,
				is_dir: true,
				modified_ms: 0,
				rel: Rel.clone(),
				order: *Order,
			});
		}
		if Members.len() < 2 || Members.iter().all(|M| M.is_dir) {
			continue;
		}
		Members.sort_by_key(|M| M.order);
		Out.push(CaseConflict { name: Key, entries: Members });
	}
	Out.sort_by_key(|C| C.entries.iter().map(|E| E.order).min().unwrap_or(usize::MAX));
	Out

}

#[derive(Debug, Clone, Default)]
pub(crate) struct CollisionFilter {
	skip: Arc<HashSet<MemberKey>>,
	skip_dirs: Arc<HashSet<String>>,
	skip_orders: Arc<HashSet<usize>>,
	case_insensitive: bool,
	rename_files: Arc<HashSet<MemberKey>>,
}

impl CollisionFilter {
	pub(crate) fn for_choice(Conflicts: &[CaseConflict], Choice: CollisionChoice, CaseInsensitive: bool) -> Self {

		if Choice == CollisionChoice::KeepBoth {
			let mut RenameFiles = HashSet::new();
			for C in Conflicts {
				if C.entries.iter().any(|E| E.is_dir) {
					for E in C.entries.iter().filter(|E| !E.is_dir) {
						RenameFiles.insert(E.key());
					}
				}
			}
			return Self { case_insensitive: CaseInsensitive, rename_files: Arc::new(RenameFiles), ..Self::default() };
		}
		let mut Skip = HashSet::new();
		let mut SkipDirs = HashSet::new();
		let mut SkipOrders = HashSet::new();
		for C in Conflicts {
			let Entries = &C.entries;
			let Some(Winner) = (match Choice {
				CollisionChoice::KeepFirst => Entries.first(),
				CollisionChoice::KeepLast => Entries.last(),
				CollisionChoice::KeepBoth => None,
			}) else {
				continue;
			};
			if Winner.is_dir {
				for E in Entries.iter().filter(|E| !E.is_dir) {
					Skip.insert(E.key());
				}
				continue;
			}
			let WinnerKey = Winner.key();
			for E in Entries {
				if E.is_dir {
					Skip.insert(E.key());
					SkipDirs.insert(C.name.clone());
				} else if E.key() == WinnerKey {
					if E.order != Winner.order {
						SkipOrders.insert(E.order);
					}
				} else {
					Skip.insert(E.key());
				}
			}
		}
		Self {
			skip: Arc::new(Skip),
			skip_dirs: Arc::new(SkipDirs),
			skip_orders: Arc::new(SkipOrders),
			case_insensitive: CaseInsensitive,
			rename_files: Arc::new(HashSet::new()),
		}

	}

	pub(crate) fn file_yields_name(&self, Rel: &Path) -> bool {

		if self.rename_files.is_empty() {
			return false;
		}
		self.rename_files.contains(&member_key(Rel, false))

	}

	pub(crate) fn admits(&self, Rel: &Path, IsDir: bool, Order: Option<usize>) -> bool {

		if !self.skip_dirs.is_empty() {
			let Parts: Vec<_> = Rel.components().collect();
			let mut Anc = String::new();
			for (I, Part) in Parts.iter().enumerate() {
				if I + 1 == Parts.len() {
					break;
				}
				if I > 0 {
					Anc.push('/');
				}
				Anc.push_str(&Part.as_os_str().to_string_lossy());
				let Dropped = if self.case_insensitive {
					self.skip_dirs.contains(&Anc.to_lowercase())
				} else {
					self.skip_dirs.contains(Anc.as_str())
				};
				if Dropped {
					return false;
				}
			}
		}
		let Key = member_key(Rel, IsDir);
		if self.skip.contains(&Key) {
			return false;
		}
		if Order.is_some_and(|O| self.skip_orders.contains(&O)) {
			return false;
		}
		true

	}
}

fn member_key(Rel: &Path, IsDir: bool) -> MemberKey {
	(Rel.components().map(|C| C.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"), IsDir)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn ent(path: &str, IsDir: bool) -> ArchiveEntry {
		ArchiveEntry { path: path.into(), size: if IsDir { 0 } else { 4 }, packed: 0, is_dir: IsDir, modified_ms: 0, encrypted: false, is_link: false }
	}

	fn paths(C: &CaseConflict) -> Vec<&str> {
		C.entries.iter().map(|E| E.path.as_str()).collect()
	}

	fn admits(F: &CollisionFilter, P: &str, Dir: bool) -> bool {
		F.admits(Path::new(P), Dir, None)
	}

	fn admits_at(F: &CollisionFilter, Order: usize, P: &str, Dir: bool) -> bool {
		F.admits(Path::new(P), Dir, Some(Order))
	}

	#[test]
	fn case_only_files_collide_and_each_choice_leaves_the_chosen_one() {

		let Entries = [ent("icons/appimage.ico", false), ent("icons/Appimage.ico", false)];
		let plan = plan(&Entries, true);
		assert_eq!(plan.len(), 1);
		assert_eq!(paths(&plan[0]), ["icons/appimage.ico", "icons/Appimage.ico"]);
		assert_eq!(plan[0].name, "icons/appimage.ico");

		let Both = CollisionFilter::for_choice(&plan, CollisionChoice::KeepBoth, true);
		assert!(admits(&Both, "icons/appimage.ico", false) && admits(&Both, "icons/Appimage.ico", false));

		let First = CollisionFilter::for_choice(&plan, CollisionChoice::KeepFirst, true);
		assert!(admits(&First, "icons/appimage.ico", false));
		assert!(!admits(&First, "icons/Appimage.ico", false));

		let Last = CollisionFilter::for_choice(&plan, CollisionChoice::KeepLast, true);
		assert!(!admits(&Last, "icons/appimage.ico", false));
		assert!(admits(&Last, "icons/Appimage.ico", false));

	}

	#[test]
	fn separators_trailing_characters_and_unicode_case_fold_like_extraction() {

		let Entries = [
			ent(r"icons\appimage.ico", false),
			ent("icons/Appimage.ico", false),
			ent("rapor.", false),
			ent("RAPOR_", false),
			ent("Café/CAFÉ.TXT", false),
			ent("café/café.txt", false),
		];
		let plan = plan(&Entries, true);
		let Names: Vec<Vec<&str>> = plan.iter().map(paths).collect();
		assert!(Names.contains(&vec![r"icons\appimage.ico", "icons/Appimage.ico"]), "{Names:?}");
		assert!(Names.contains(&vec!["rapor.", "RAPOR_"]), "{Names:?}");
		assert!(Names.contains(&vec!["Café/CAFÉ.TXT", "café/café.txt"]), "{Names:?}");
		assert_eq!(plan.len(), 3);

	}

	#[test]
	fn a_file_against_a_folder_or_its_child_is_a_collision() {

		let Entries = [
			ent("icons/Appimage.ico", false),
			ent("icons/Appimage.ico/", true),
			ent("icons/Appimage.ico/x.txt", false),
		];
		let plan = plan(&Entries, true);
		let Group = plan.iter().find(|C| C.name == "icons/appimage.ico").expect("file and folder collide");
		assert_eq!(paths(Group), ["icons/Appimage.ico", "icons/Appimage.ico/"]);

		let First = CollisionFilter::for_choice(&plan, CollisionChoice::KeepFirst, true);
		assert!(admits(&First, "icons/Appimage.ico", false));
		assert!(!admits(&First, "icons/Appimage.ico", true));
		assert!(!admits(&First, "icons/Appimage.ico/x.txt", false), "children cannot live under the kept file");

		let Last = CollisionFilter::for_choice(&plan, CollisionChoice::KeepLast, true);
		assert!(!admits(&Last, "icons/Appimage.ico", false));
		assert!(admits(&Last, "icons/Appimage.ico", true));
		assert!(admits(&Last, "icons/Appimage.ico/x.txt", false));

	}

	#[test]
	fn an_implicit_folder_from_a_child_collides_with_a_file_of_that_name() {

		let Entries = [ent("foo", false), ent("foo/bar.txt", false)];
		let Conflicts = plan(&Entries, true);
		assert_eq!(Conflicts.len(), 1);
		assert_eq!(paths(&Conflicts[0]), ["foo", "foo/"]);
		let First = CollisionFilter::for_choice(&Conflicts, CollisionChoice::KeepFirst, true);
		assert!(admits(&First, "foo", false));
		assert!(!admits(&First, "foo/bar.txt", false));
		let Last = CollisionFilter::for_choice(&Conflicts, CollisionChoice::KeepLast, true);
		assert!(!admits(&Last, "foo", false));
		assert!(admits(&Last, "foo/bar.txt", false));
		let Mixed = [ent("FOO", false), ent("foo/bar.txt", false)];
		let MixedPlan = plan(&Mixed, true);
		let KeepFile = CollisionFilter::for_choice(&MixedPlan, CollisionChoice::KeepFirst, true);
		assert!(admits(&KeepFile, "FOO", false));
		assert!(!admits(&KeepFile, "foo/bar.txt", false));
		let KeepDir = CollisionFilter::for_choice(&MixedPlan, CollisionChoice::KeepLast, true);
		assert!(!admits(&KeepDir, "FOO", false));
		assert!(admits(&KeepDir, "foo/bar.txt", false));

	}

	#[test]
	fn exact_duplicates_collide_and_one_copy_stays_when_one_is_chosen() {

		let Entries = [ent("same.txt", false), ent("same.txt", false), ent("a.txt", false)];
		let plan = plan(&Entries, true);
		assert_eq!(plan.len(), 1);
		assert_eq!(paths(&plan[0]), ["same.txt", "same.txt"]);

		let Both = CollisionFilter::for_choice(&plan, CollisionChoice::KeepBoth, true);
		assert!(admits(&Both, "same.txt", false) && admits(&Both, "same.txt", false));
		assert!(admits(&Both, "a.txt", false));

		let First = CollisionFilter::for_choice(&plan, CollisionChoice::KeepFirst, true);
		assert!(admits_at(&First, 0, "same.txt", false));
		assert!(!admits_at(&First, 1, "same.txt", false));
		assert!(admits(&First, "a.txt", false));

		let Last = CollisionFilter::for_choice(&plan, CollisionChoice::KeepLast, true);
		assert!(!admits_at(&Last, 0, "same.txt", false));
		assert!(admits_at(&Last, 1, "same.txt", false));
		assert!(admits(&Last, "a.txt", false));

	}

	#[test]
	fn identical_duplicates_choose_first_or_last_by_archive_order_not_arrival() {

		let Entries = [ent("same.txt", false), ent("same.txt", false), ent("same.txt", false), ent("other.txt", false)];
		let Conflicts = plan(&Entries, true);
		assert_eq!(Conflicts[0].entries.iter().map(|e| e.order).collect::<Vec<_>>(), [0, 1, 2]);

		let First = CollisionFilter::for_choice(&Conflicts, CollisionChoice::KeepFirst, true);
		for Order in [2, 0, 1] {
			assert_eq!(admits_at(&First, Order, "same.txt", false), Order == 0, "arrival {Order}");
		}
		assert!(admits_at(&First, 3, "other.txt", false));

		let Last = CollisionFilter::for_choice(&Conflicts, CollisionChoice::KeepLast, true);
		for Order in [0, 2, 1] {
			assert_eq!(admits_at(&Last, Order, "same.txt", false), Order == 2, "arrival {Order}");
		}
		assert!(admits_at(&Last, 3, "other.txt", false));

		let Mixed = [ent("Same.txt", false), ent("same.txt", false), ent("SAME.TXT", false)];
		let plan = plan(&Mixed, true);
		let First = CollisionFilter::for_choice(&plan, CollisionChoice::KeepFirst, true);
		assert_eq!([0, 1, 2].map(|Order| admits_at(&First, Order, &Mixed[Order].path, false)), [true, false, false]);
		let Last = CollisionFilter::for_choice(&plan, CollisionChoice::KeepLast, true);
		assert_eq!([2, 0, 1].map(|Order| admits_at(&Last, Order, &Mixed[Order].path, false)), [true, false, false]);

	}

	#[test]
	fn unique_names_and_plain_folders_keep_extracting_everything() {

		let Entries = [ent("icons/appimage.ico", false), ent("photos/", true), ent("Photos/", true), ent("photos/a.jpg", false), ent("Photos/b.jpg", false), ent("readme.txt", false)];
		let plan = plan(&Entries, true);
		assert!(plan.is_empty(), "{plan:?}");
		for Choice in [CollisionChoice::KeepBoth, CollisionChoice::KeepFirst, CollisionChoice::KeepLast] {
			let F = CollisionFilter::for_choice(&plan, Choice, true);
			for E in &Entries {
				assert!(admits(&F, &E.path, E.is_dir), "{Choice:?} {}", E.path);
			}
		}

	}

	#[test]
	fn parallel_rar_decoder_keeps_the_chosen_identical_duplicate_by_archive_order() {

		use crate::rar::fixture::{Item, volume};
		let Base = std::env::temp_dir().join(format!("fw-collision-rar-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(&Base).unwrap();
		let path = Base.join("dupes.rar");
		let Bytes = volume(&[Item::File("same.txt", b"FIRST"), Item::File("same.txt", b"SECOND")], 0, false);
		std::fs::write(&path, Bytes).unwrap();
		let Entries = crate::list_with(&path, &crate::Options::default()).unwrap();
		assert_eq!(Entries.iter().filter(|e| e.path == "same.txt").count(), 2, "{Entries:?}");
		let Conflicts = plan(&Entries, true);
		assert_eq!(Conflicts.len(), 1, "{Conflicts:?}");
		assert_eq!(Conflicts[0].entries.iter().map(|e| e.order).collect::<Vec<_>>(), [0, 1]);

		for (I, (Choice, Want)) in [
			(CollisionChoice::KeepFirst, &b"FIRST"[..]),
			(CollisionChoice::KeepLast, &b"SECOND"[..]),
		]
		.into_iter()
		.enumerate()
		{
			let Filter = CollisionFilter::for_choice(&Conflicts, Choice, true);
			let Out = Base.join(format!("out{I}"));
			let mut Progress = |_| {};
			let Never = || false;
			crate::extract_with_plan(&path, &Out, &crate::Options::default(), &Filter, &mut Progress, &Never).unwrap();
			assert_eq!(std::fs::read(Out.join("same.txt")).unwrap(), Want, "{Choice:?}");
			assert_eq!(std::fs::read_dir(&Out).unwrap().count(), 1, "{Choice:?}: one copy only");
		}
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_case_sensitive_destination_keeps_case_only_names_but_not_exact_duplicates() {

		let Entries = [ent("icons/appimage.ico", false), ent("icons/Appimage.ico", false), ent("same.txt", false), ent("same.txt", false)];
		let plan = plan(&Entries, false);
		assert_eq!(plan.len(), 1);
		assert_eq!(plan[0].name, "same.txt");
		let Both = CollisionFilter::for_choice(&plan, CollisionChoice::KeepBoth, false);
		for P in ["icons/appimage.ico", "icons/Appimage.ico", "same.txt"] {
			assert!(admits(&Both, P, false), "{P}");
		}

	}

	#[test]
	fn a_dropped_folder_filters_children_with_the_destination_case_rule() {

		let Entries = [ent("Foo", false), ent("Foo/child.txt", false), ent("foo/other.txt", false)];
		let Conflicts = plan(&Entries, false);
		assert_eq!(Conflicts.len(), 1, "{Conflicts:?}");
		assert_eq!(Conflicts[0].name, "Foo");
		assert_eq!(paths(&Conflicts[0]), ["Foo", "Foo/"]);

		let First = CollisionFilter::for_choice(&Conflicts, CollisionChoice::KeepFirst, false);
		assert!(admits_at(&First, 0, "Foo", false));
		assert!(!admits_at(&First, 1, "Foo/child.txt", false), "child must leave with the dropped mixed-case folder");
		assert!(admits_at(&First, 2, "foo/other.txt", false), "a different-case folder is not folded on a case-sensitive host");
		let Last = CollisionFilter::for_choice(&Conflicts, CollisionChoice::KeepLast, false);
		assert!(!admits_at(&Last, 0, "Foo", false));
		assert!(admits_at(&Last, 1, "Foo/child.txt", false));
		assert!(admits_at(&Last, 2, "foo/other.txt", false));

		let Conflicts = plan(&Entries, true);
		assert_eq!(Conflicts.len(), 1, "{Conflicts:?}");
		let First = CollisionFilter::for_choice(&Conflicts, CollisionChoice::KeepFirst, true);
		assert!(admits_at(&First, 0, "Foo", false));
		assert!(!admits_at(&First, 1, "Foo/child.txt", false));
		assert!(!admits_at(&First, 2, "foo/other.txt", false));
		let Last = CollisionFilter::for_choice(&Conflicts, CollisionChoice::KeepLast, true);
		assert!(!admits_at(&Last, 0, "Foo", false));
		assert!(admits_at(&Last, 1, "Foo/child.txt", false));
		assert!(admits_at(&Last, 2, "foo/other.txt", false));

	}

	#[test]
	fn symlink_entries_are_not_part_of_name_collisions() {

		let mut Link = ent("icons/Appimage.ico", false);
		Link.is_link = true;
		let Entries = [ent("icons/appimage.ico", false), Link];
		let plan = plan(&Entries, true);
		assert!(plan.is_empty(), "{plan:?}");

	}

	#[test]
	fn keep_both_gives_a_file_that_meets_a_folder_the_numbered_name() {

		let Entries = [
			ent("icons/Appimage.ico", false),
			ent("icons/appimage.ico/", true),
			ent("icons/appimage.ico/child.txt", false),
		];
		let Conflicts = plan(&Entries, true);
		assert_eq!(Conflicts.len(), 1, "{Conflicts:?}");
		let Both = CollisionFilter::for_choice(&Conflicts, CollisionChoice::KeepBoth, true);
		assert!(admits(&Both, "icons/Appimage.ico", false));
		assert!(admits(&Both, "icons/appimage.ico", true));
		assert!(admits(&Both, "icons/appimage.ico/child.txt", false));
		assert!(Both.file_yields_name(Path::new("icons/Appimage.ico")));
		assert!(!Both.file_yields_name(Path::new("icons/appimage.ico/child.txt")));

		let Entries = [ent("Foo", false), ent("foo/bar.txt", false), ent("other.txt", false)];
		let Conflicts = plan(&Entries, true);
		assert_eq!(Conflicts.len(), 1, "{Conflicts:?}");
		let Both = CollisionFilter::for_choice(&Conflicts, CollisionChoice::KeepBoth, true);
		assert!(Both.file_yields_name(Path::new("Foo")));
		assert!(!Both.file_yields_name(Path::new("foo/bar.txt")));
		assert!(!Both.file_yields_name(Path::new("other.txt")));

		for Choice in [CollisionChoice::KeepFirst, CollisionChoice::KeepLast] {
			let Filter = CollisionFilter::for_choice(&Conflicts, Choice, true);
			assert!(!Filter.file_yields_name(Path::new("Foo")), "{Choice:?}");
		}

	}
}

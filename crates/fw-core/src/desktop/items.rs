use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::entry::{Entry, EntryKind, Filter, attrs};
use crate::sort::{SortDir, SortKey, SortSpec, natural_cmp};

use super::layout::OwnedListing;
use super::virtuals::VirtualKind;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemId(String);

impl ItemId {
	pub fn user(Name: &str) -> Self {
		ItemId(format!("u:{}", Name.to_lowercase()))
	}
	pub fn public(Name: &str) -> Self {
		ItemId(format!("p:{}", Name.to_lowercase()))
	}
	pub fn virtual_item(K: VirtualKind) -> Self {
		ItemId(K.parsing_name())
	}
	pub fn file(Origin: FolderOrigin, Name: &str) -> Self {
		match Origin {
			FolderOrigin::User => Self::user(Name),
			FolderOrigin::Public => Self::public(Name),
		}
	}
	pub fn from_stored(S: &str) -> Self {
		ItemId(S.to_string())
	}
	pub fn as_str(&self) -> &str {
		&self.0
	}
	pub fn origin(&self) -> Option<Origin> {
		if self.0.starts_with("u:") {
			Some(Origin::User)
		} else if self.0.starts_with("p:") {
			Some(Origin::Public)
		} else {
			VirtualKind::from_clsid(&self.0).map(Origin::Virtual)
		}
	}
}

impl std::fmt::Display for ItemId {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str(&self.0)
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FolderOrigin {
	User,
	Public,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
	User,
	Public,
	Virtual(VirtualKind),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopFile {
	pub name: String,
	pub is_dir: bool,
	pub size: u64,
	pub modified_ms: i64,
	pub attrs: u32,
}

impl DesktopFile {
	pub fn from_entry(E: &Entry) -> Self {
		DesktopFile { name: E.name.to_string(), is_dir: E.is_dir(), size: E.size, modified_ms: E.modified_ms, attrs: E.attrs }
	}
	fn to_entry(&self) -> Entry {
		Entry::new(&self.name, if self.is_dir { EntryKind::Dir } else { EntryKind::File }, self.size, self.modified_ms, 0, self.attrs)
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Visibility {
	pub show_hidden: bool,
	pub show_system: bool,
	pub dot_hidden: bool,
	pub hide_names: Vec<String>,
}

impl Visibility {
	fn accepts(&self, F: &DesktopFile) -> bool {
		Filter { show_hidden: self.show_hidden, show_system: self.show_system, dot_hidden: self.dot_hidden, hide_names: self.hide_names.clone(), ..Default::default() }.accepts(&F.to_entry())
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopItem {
	pub id: ItemId,
	pub origin: Origin,
	pub name: String,
	pub is_dir: bool,
	pub size: u64,
	pub modified_ms: i64,
	pub attrs: u32,
	pub dimmed: bool,
	pub same_name_elsewhere: bool,
	pub cloud_placeholder: bool,
	pub recycle_full: Option<bool>,
}

impl DesktopItem {
	pub fn is_virtual(&self) -> bool {
		matches!(self.origin, Origin::Virtual(_))
	}
	fn to_entry(&self) -> Entry {
		Entry::new(&self.name, if self.is_dir { EntryKind::Dir } else { EntryKind::File }, self.size, self.modified_ms, 0, self.attrs)
	}
	fn fingerprint(&self) -> (bool, u64, i64, u32) {
		(self.is_dir, self.size, self.modified_ms, self.attrs)
	}
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VirtualState {
	pub shown: Vec<VirtualKind>,
	pub recycle_full: bool,
	pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemChange {
	Added(ItemId),
	Removed(ItemId),
	Renamed { from: ItemId, to: ItemId },
	Changed(ItemId),
}

#[derive(Debug, Clone, Default)]
pub struct DesktopModel {
	vis: Visibility,
	user: BTreeMap<String, DesktopFile>,
	public: BTreeMap<String, DesktopFile>,
	virt: VirtualState,
	listed: (bool, bool),
}

impl DesktopModel {
	pub fn new(Vis: Visibility) -> Self {
		DesktopModel { vis: Vis, ..Default::default() }
	}

	pub fn listed(&self, O: FolderOrigin) -> bool {
		match O {
			FolderOrigin::User => self.listed.0,
			FolderOrigin::Public => self.listed.1,
		}
	}

	pub fn listing(&self) -> OwnedListing {

		let Shown: Vec<ItemId> = self.items().into_iter().map(|I| I.id).collect();
		let On: std::collections::BTreeSet<&ItemId> = Shown.iter().collect();
		let mut Kept: Vec<ItemId> = Vec::new();
		for K in VirtualKind::ALL {
			let Id = ItemId::virtual_item(K);
			if !On.contains(&Id) {
				Kept.push(Id);
			}
		}
		for (Origin, Files) in [(FolderOrigin::User, &self.user), (FolderOrigin::Public, &self.public)] {
			for F in Files.values() {
				let Id = ItemId::file(Origin, &F.name);
				if !On.contains(&Id) {
					Kept.push(Id);
				}
			}
		}
		OwnedListing { shown: Shown, kept: Kept, complete: self.listed.0 && self.listed.1 }

	}

	fn folder(&mut self, O: FolderOrigin) -> &mut BTreeMap<String, DesktopFile> {
		match O {
			FolderOrigin::User => &mut self.user,
			FolderOrigin::Public => &mut self.public,
		}
	}

	pub fn items(&self) -> Vec<DesktopItem> {

		if self.virt.disabled {
			return Vec::new();
		}
		let mut Out = Vec::new();
		for K in VirtualKind::ALL {
			if self.virt.shown.contains(&K) {
				Out.push(DesktopItem {
					id: ItemId::virtual_item(K),
					origin: Origin::Virtual(K),
					name: K.english_name().to_string(),
					is_dir: true,
					size: 0,
					modified_ms: 0,
					attrs: 0,
					dimmed: false,
					same_name_elsewhere: false,
					cloud_placeholder: false,
					recycle_full: (K == VirtualKind::RecycleBin).then_some(self.virt.recycle_full),
				});
			}
		}
		for (Origin, Files, Other) in [(FolderOrigin::User, &self.user, &self.public), (FolderOrigin::Public, &self.public, &self.user)] {
			let mut Shown: Vec<&DesktopFile> = Files.values().filter(|F| self.vis.accepts(F)).collect();
			Shown.sort_by(|A, B| B.is_dir.cmp(&A.is_dir).then_with(|| natural_cmp(&A.name, &B.name)));
			for F in Shown {
				Out.push(DesktopItem {
					id: ItemId::file(Origin, &F.name),
					origin: match Origin {
						FolderOrigin::User => Origin::User,
						FolderOrigin::Public => Origin::Public,
					},
					name: F.name.clone(),
					is_dir: F.is_dir,
					size: F.size,
					modified_ms: F.modified_ms,
					attrs: F.attrs,
					dimmed: F.attrs & attrs::HIDDEN != 0,
					same_name_elsewhere: Other.contains_key(&F.name.to_lowercase()),
					cloud_placeholder: F.attrs & (attrs::OFFLINE | attrs::RECALL_ON_OPEN | attrs::RECALL_ON_DATA_ACCESS) != 0,
					recycle_full: None,
				});
			}
		}
		Out

	}

	fn changed_by(&mut self, f: impl FnOnce(&mut Self)) -> Vec<ItemChange> {

		let Before = self.items();
		f(self);
		diff(&Before, &self.items())

	}

	pub fn set_files(&mut self, Origin: FolderOrigin, Files: Vec<DesktopFile>) -> Vec<ItemChange> {
		self.changed_by(|M| {
			match Origin {
				FolderOrigin::User => M.listed.0 = true,
				FolderOrigin::Public => M.listed.1 = true,
			}
			let Map = M.folder(Origin);
			Map.clear();
			for F in Files {
				Map.insert(F.name.to_lowercase(), F);
			}
		})
	}

	pub fn apply_stats(&mut self, Origin: FolderOrigin, Stats: Vec<(String, Option<DesktopFile>)>) -> Vec<ItemChange> {
		self.changed_by(|M| {
			let Map = M.folder(Origin);
			for (Name, Now) in Stats {
				match Now {
					Some(F) => {
						Map.insert(F.name.to_lowercase(), F);
					}
					None => {
						Map.remove(&Name.to_lowercase());
					}
				}
			}
		})
	}

	pub fn set_virtuals(&mut self, V: VirtualState) -> Vec<ItemChange> {
		self.changed_by(|M| M.virt = V)
	}

	pub fn set_visibility(&mut self, Vis: Visibility) -> Vec<ItemChange> {
		self.changed_by(|M| M.vis = Vis)
	}

	pub fn set_hide_names(&mut self, Names: Vec<String>) -> Vec<ItemChange> {
		self.changed_by(|M| M.vis.hide_names = Names)
	}

	pub fn known_names(&self, Origin: FolderOrigin) -> Vec<String> {
		match Origin {
			FolderOrigin::User => self.user.values().map(|F| F.name.clone()).collect(),
			FolderOrigin::Public => self.public.values().map(|F| F.name.clone()).collect(),
		}
	}
}

pub fn diff(Before: &[DesktopItem], After: &[DesktopItem]) -> Vec<ItemChange> {

	let B: BTreeMap<&ItemId, &DesktopItem> = Before.iter().map(|I| (&I.id, I)).collect();
	let A: BTreeMap<&ItemId, &DesktopItem> = After.iter().map(|I| (&I.id, I)).collect();
	let mut Removed: Vec<&DesktopItem> = B.iter().filter(|(Id, _)| !A.contains_key(*Id)).map(|(_, I)| *I).collect();
	let mut Added: Vec<&DesktopItem> = A.iter().filter(|(Id, _)| !B.contains_key(*Id)).map(|(_, I)| *I).collect();
	let Changed: Vec<ItemChange> = A.iter().filter(|(Id, I)| B.get(*Id).is_some_and(|Old| Old != *I)).map(|(Id, _)| ItemChange::Changed((*Id).clone())).collect();

	let mut Out = Vec::new();
	let mut PairedFrom = Vec::new();
	for R in &Removed {
		if R.is_virtual() {
			continue;
		}
		let SameR = Removed.iter().filter(|X| X.origin == R.origin && X.fingerprint() == R.fingerprint()).count();
		let Cands: Vec<&&DesktopItem> = Added.iter().filter(|X| X.origin == R.origin && X.fingerprint() == R.fingerprint()).collect();
		if SameR == 1 && Cands.len() == 1 {
			let To = Cands[0].id.clone();
			Out.push(ItemChange::Renamed { from: R.id.clone(), to: To.clone() });
			PairedFrom.push((R.id.clone(), To));
		}
	}
	Removed.retain(|R| !PairedFrom.iter().any(|(F, _)| *F == R.id));
	Added.retain(|X| !PairedFrom.iter().any(|(_, T)| *T == X.id));
	Out.extend(Removed.into_iter().map(|I| ItemChange::Removed(I.id.clone())));
	Out.extend(Added.into_iter().map(|I| ItemChange::Added(I.id.clone())));
	Out.extend(Changed);
	Out

}

pub fn sort_items(Items: &mut [DesktopItem], Key: SortKey, Dir: SortDir) {

	let Spec = SortSpec { key: Key, dir: Dir, dirs_first: true, files_first: false };
	Items.sort_by(|A, B| match (A.origin, B.origin) {
		(Origin::Virtual(X), Origin::Virtual(Y)) => X.cmp(&Y),
		(Origin::Virtual(_), _) => std::cmp::Ordering::Less,
		(_, Origin::Virtual(_)) => std::cmp::Ordering::Greater,
		_ => Spec.compare(&A.to_entry(), &B.to_entry()).then_with(|| origin_rank(A.origin).cmp(&origin_rank(B.origin))),
	});

}

fn origin_rank(O: Origin) -> u8 {
	match O {
		Origin::Virtual(_) => 0,
		Origin::User => 1,
		Origin::Public => 2,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn f(Name: &str) -> DesktopFile {
		DesktopFile { name: Name.into(), is_dir: false, size: Name.len() as u64 * 10, modified_ms: 1000 + Name.len() as i64, attrs: attrs::ARCHIVE }
	}
	fn dir(Name: &str) -> DesktopFile {
		DesktopFile { name: Name.into(), is_dir: true, size: 0, modified_ms: 5, attrs: attrs::DIRECTORY }
	}
	fn hidden(Name: &str, Extra: u32) -> DesktopFile {
		DesktopFile { attrs: attrs::HIDDEN | Extra, ..f(Name) }
	}
	fn names(M: &DesktopModel) -> Vec<String> {
		M.items().into_iter().map(|I| I.id.to_string()).collect()
	}

	#[test]
	fn identity_includes_the_folder_and_ignores_case() {

		assert_eq!(ItemId::user("Foo.TXT"), ItemId::user("foo.txt"));
		assert_ne!(ItemId::user("a.txt"), ItemId::public("a.txt"));
		assert_eq!(ItemId::user("\u{130}şlem.txt").as_str(), "u:i\u{307}şlem.txt");
		assert_eq!(ItemId::virtual_item(VirtualKind::ThisPc).as_str(), "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}");
		assert_eq!(ItemId::user("x").origin(), Some(Origin::User));
		assert_eq!(ItemId::public("x").origin(), Some(Origin::Public));
		assert_eq!(ItemId::virtual_item(VirtualKind::RecycleBin).origin(), Some(Origin::Virtual(VirtualKind::RecycleBin)));
		assert_eq!(ItemId::from_stored("garbage").origin(), None);

	}

	#[test]
	fn the_two_folders_merge_and_a_shared_name_shows_twice() {

		let mut M = DesktopModel::new(Visibility::default());
		M.set_files(FolderOrigin::User, vec![f("Notes.txt"), dir("Projects"), f("shared.lnk")]);
		M.set_files(FolderOrigin::Public, vec![f("Zoom.lnk"), f("SHARED.lnk")]);
		let Items = M.items();
		assert_eq!(names(&M), ["u:projects", "u:notes.txt", "u:shared.lnk", "p:shared.lnk", "p:zoom.lnk"]);
		let Shared: Vec<_> = Items.iter().filter(|I| I.name.eq_ignore_ascii_case("shared.lnk")).collect();
		assert_eq!(Shared.len(), 2);
		assert!(Shared.iter().all(|I| I.same_name_elsewhere));
		assert!(!Items.iter().find(|I| I.name == "Notes.txt").unwrap().same_name_elsewhere);
		assert_eq!(Items[3].name, "SHARED.lnk", "each keeps the case it has on disk");

	}

	#[test]
	fn natural_order_within_a_folder() {

		let mut M = DesktopModel::new(Visibility::default());
		M.set_files(FolderOrigin::User, vec![f("file10.txt"), f("file2.txt"), f("File1.txt"), dir("zeta"), dir("Alpha")]);
		assert_eq!(names(&M), ["u:alpha", "u:zeta", "u:file1.txt", "u:file2.txt", "u:file10.txt"]);

	}

	#[test]
	fn hidden_and_system_files_follow_the_settings() {

		let Files = vec![f("a.txt"), hidden("secret.txt", 0), hidden("desktop.ini", attrs::SYSTEM), f(".gitignore")];
		let mut M = DesktopModel::new(Visibility::default());
		M.set_files(FolderOrigin::User, Files);
		assert_eq!(names(&M), ["u:.gitignore", "u:a.txt"], "hidden and system are out by default");
		M.set_visibility(Visibility { show_hidden: true, ..Default::default() });
		assert_eq!(names(&M), ["u:.gitignore", "u:a.txt", "u:secret.txt"]);
		assert!(M.items().iter().find(|i| i.name == "secret.txt").unwrap().dimmed);
		assert!(!M.items().iter().find(|i| i.name == "a.txt").unwrap().dimmed);
		M.set_visibility(Visibility { show_hidden: true, show_system: true, ..Default::default() });
		assert_eq!(names(&M), ["u:.gitignore", "u:a.txt", "u:desktop.ini", "u:secret.txt"]);
		M.set_visibility(Visibility { dot_hidden: true, ..Default::default() });
		assert_eq!(names(&M), ["u:a.txt"]);

	}

	#[test]
	fn files_named_in_the_list_leave_the_desktop_and_come_back() {

		let mut M = DesktopModel::new(Visibility { show_hidden: true, ..Default::default() });
		M.set_files(FolderOrigin::User, vec![f("plan.doc"), f("ZZZZZ1757762254.doc"), hidden("!!!!!776999041.doc", 0)]);
		let names = |M: &DesktopModel| M.items().iter().map(|I| I.name.clone()).collect::<Vec<_>>();
		assert_eq!(names(&M).len(), 3);
		assert_eq!(M.set_hide_names(crate::entry::name_patterns("zzzzz*.doc; !!!!!*")).len(), 2);
		assert_eq!(names(&M), ["plan.doc"]);
		assert_eq!(M.set_hide_names(Vec::new()).len(), 2);
		assert_eq!(names(&M).len(), 3);

	}

	#[test]
	fn visibility_is_the_same_rule_as_the_file_lists() {

		let Samples = [f("a"), hidden("h", 0), hidden("s", attrs::SYSTEM), f(".d"), DesktopFile { attrs: attrs::SYSTEM, ..f("sys") }];
		for Sh in [false, true] {
			for Ss in [false, true] {
				for Dot in [false, true] {
					let V = Visibility { show_hidden: Sh, show_system: Ss, dot_hidden: Dot, ..Default::default() };
					let Flt = Filter { show_hidden: Sh, show_system: Ss, dot_hidden: Dot, ..Default::default() };
					for S in &Samples {
						assert_eq!(V.accepts(S), Flt.accepts(&S.to_entry()), "{Sh} {Ss} {Dot} {}", S.name);
					}
				}
			}
		}

	}

	#[test]
	fn virtual_items_come_first_in_a_fixed_order() {

		let mut M = DesktopModel::new(Visibility::default());
		M.set_files(FolderOrigin::User, vec![f("a.txt")]);
		M.set_virtuals(VirtualState { shown: vec![VirtualKind::RecycleBin, VirtualKind::ThisPc], recycle_full: true, disabled: false });
		let Items = M.items();
		assert_eq!(Items[0].id.as_str(), VirtualKind::ThisPc.parsing_name());
		assert_eq!(Items[1].origin, Origin::Virtual(VirtualKind::RecycleBin));
		assert_eq!(Items[1].recycle_full, Some(true));
		assert_eq!(Items[0].recycle_full, None);
		assert_eq!(Items.len(), 3);
		let Ch = M.set_virtuals(VirtualState { shown: vec![VirtualKind::RecycleBin, VirtualKind::ThisPc], recycle_full: false, disabled: false });
		assert_eq!(Ch, vec![ItemChange::Changed(ItemId::virtual_item(VirtualKind::RecycleBin))]);
		let Ch = M.set_virtuals(VirtualState { shown: vec![VirtualKind::RecycleBin], recycle_full: false, disabled: false });
		assert_eq!(Ch, vec![ItemChange::Removed(ItemId::virtual_item(VirtualKind::ThisPc))]);
		let Ch = M.set_virtuals(VirtualState { shown: vec![VirtualKind::RecycleBin], recycle_full: false, disabled: true });
		assert_eq!(Ch.len(), 2);
		assert!(M.items().is_empty());
		M.set_virtuals(VirtualState { shown: vec![VirtualKind::RecycleBin], recycle_full: false, disabled: false });
		assert_eq!(M.items().len(), 2);

	}

	#[test]
	fn cloud_placeholders_are_flagged() {

		let mut M = DesktopModel::new(Visibility::default());
		M.set_files(FolderOrigin::User, vec![DesktopFile { attrs: attrs::RECALL_ON_DATA_ACCESS, ..f("online.docx") }, f("local.docx")]);
		let Items = M.items();
		assert!(Items.iter().find(|i| i.name == "online.docx").unwrap().cloud_placeholder);
		assert!(!Items.iter().find(|i| i.name == "local.docx").unwrap().cloud_placeholder);

	}

	#[test]
	fn a_watcher_burst_becomes_added_removed_and_changed() {

		let mut M = DesktopModel::new(Visibility::default());
		M.set_files(FolderOrigin::User, vec![f("keep.txt"), f("edit.txt"), f("gone.txt")]);
		let mut Edited = f("edit.txt");
		Edited.size += 1;
		Edited.modified_ms += 1;
		let Ch = M.apply_stats(
			FolderOrigin::User,
			vec![("new-file.txt".into(), Some(f("new-file.txt"))), ("edit.txt".into(), Some(Edited)), ("gone.txt".into(), None), ("never-existed.txt".into(), None)],
		);
		assert_eq!(
			Ch,
			vec![ItemChange::Removed(ItemId::user("gone.txt")), ItemChange::Added(ItemId::user("new-file.txt")), ItemChange::Changed(ItemId::user("edit.txt"))]
		);
		assert_eq!(M.known_names(FolderOrigin::User).len(), 3);

	}

	#[test]
	fn a_rename_is_a_removal_and_an_addition_with_the_same_fingerprint() {

		let mut M = DesktopModel::new(Visibility::default());
		let Old = DesktopFile { name: "old.txt".into(), size: 77, modified_ms: 5000, ..f("x") };
		let New = DesktopFile { name: "Brand New.txt".into(), ..Old.clone() };
		M.set_files(FolderOrigin::User, vec![Old.clone(), f("other.txt")]);
		let Ch = M.apply_stats(FolderOrigin::User, vec![("old.txt".into(), None), ("Brand New.txt".into(), Some(New.clone()))]);
		assert_eq!(Ch, vec![ItemChange::Renamed { from: ItemId::user("old.txt"), to: ItemId::user("brand new.txt") }]);
		let mut M = DesktopModel::new(Visibility::default());
		M.set_files(FolderOrigin::Public, vec![dir("Old Dir")]);
		let Ch = M.set_files(FolderOrigin::Public, vec![dir("New Dir")]);
		assert_eq!(Ch, vec![ItemChange::Renamed { from: ItemId::public("old dir"), to: ItemId::public("new dir") }]);

	}

	#[test]
	fn renames_are_not_guessed_when_ambiguous_or_across_folders() {

		let Twin = |N: &str| DesktopFile { name: N.into(), size: 9, modified_ms: 9, ..f("x") };
		let mut M = DesktopModel::new(Visibility::default());
		M.set_files(FolderOrigin::User, vec![Twin("a1"), Twin("a2")]);
		let Ch = M.set_files(FolderOrigin::User, vec![Twin("b1"), Twin("b2")]);
		assert_eq!(Ch.len(), 4);
		assert!(Ch.iter().all(|c| !matches!(c, ItemChange::Renamed { .. })));
		let mut M = DesktopModel::new(Visibility::default());
		M.set_files(FolderOrigin::User, vec![f("mv.txt")]);
		M.set_files(FolderOrigin::Public, vec![]);
		let Before = M.items();
		M.set_files(FolderOrigin::User, vec![]);
		M.set_files(FolderOrigin::Public, vec![f("mv.txt")]);
		let Ch = diff(&Before, &M.items());
		assert_eq!(Ch, vec![ItemChange::Removed(ItemId::user("mv.txt")), ItemChange::Added(ItemId::public("mv.txt"))]);
		assert!(M.items().iter().all(|i| !i.same_name_elsewhere));

	}

	#[test]
	fn a_case_only_rename_is_a_change_of_the_same_item() {

		let mut M = DesktopModel::new(Visibility::default());
		M.set_files(FolderOrigin::User, vec![f("report.txt")]);
		let Ch = M.apply_stats(FolderOrigin::User, vec![("Report.txt".into(), Some(DesktopFile { name: "Report.txt".into(), ..f("report.txt") }))]);
		assert_eq!(Ch, vec![ItemChange::Changed(ItemId::user("report.txt"))]);
		assert_eq!(M.items()[0].name, "Report.txt");

	}

	#[test]
	fn hiding_by_setting_reads_as_removed_and_added() {

		let mut M = DesktopModel::new(Visibility { show_hidden: true, ..Default::default() });
		M.set_files(FolderOrigin::User, vec![hidden("h.txt", 0), f("v.txt")]);
		let Ch = M.set_visibility(Visibility::default());
		assert_eq!(Ch, vec![ItemChange::Removed(ItemId::user("h.txt"))]);
		let Ch = M.set_visibility(Visibility { show_hidden: true, ..Default::default() });
		assert_eq!(Ch, vec![ItemChange::Added(ItemId::user("h.txt"))]);

	}

	#[test]
	fn sort_commands() {

		let mut M = DesktopModel::new(Visibility::default());
		let Mk = |N: &str, Size: u64, T: i64| DesktopFile { name: N.into(), size: Size, modified_ms: T, ..f(N) };
		M.set_files(FolderOrigin::User, vec![Mk("b.txt", 5, 300), Mk("a.png", 50, 100), dir("Zdir"), Mk("c.txt", 1, 200)]);
		M.set_files(FolderOrigin::Public, vec![Mk("a.txt", 5, 300)]);
		M.set_virtuals(VirtualState { shown: vec![VirtualKind::RecycleBin, VirtualKind::ThisPc], ..Default::default() });
		let Order = |Key, dir| {
			let mut It = M.items();
			sort_items(&mut It, Key, dir);
			It.into_iter().map(|I| I.name).collect::<Vec<_>>()
		};
		assert_eq!(Order(SortKey::Name, SortDir::Asc), ["This PC", "Recycle Bin", "Zdir", "a.png", "a.txt", "b.txt", "c.txt"].map(String::from));
		assert_eq!(Order(SortKey::Name, SortDir::Desc), ["This PC", "Recycle Bin", "Zdir", "c.txt", "b.txt", "a.txt", "a.png"].map(String::from));
		assert_eq!(Order(SortKey::Size, SortDir::Asc)[2..], ["Zdir", "c.txt", "a.txt", "b.txt", "a.png"].map(String::from));
		assert_eq!(Order(SortKey::Modified, SortDir::Desc)[2..], ["Zdir", "b.txt", "a.txt", "c.txt", "a.png"].map(String::from));
		assert_eq!(Order(SortKey::Type, SortDir::Asc)[2..], ["Zdir", "a.png", "a.txt", "b.txt", "c.txt"].map(String::from));

	}

	#[test]
	fn the_listing_tells_hidden_and_switched_off_from_gone_and_unknown() {

		let mut M = DesktopModel::new(Visibility::default());
		let L = M.listing();
		assert!(!L.complete && L.shown.is_empty());
		assert_eq!(L.kept.len(), VirtualKind::ALL.len(), "the virtual items are known to exist, they are just not shown");
		M.set_files(FolderOrigin::User, vec![f("a.txt"), hidden("h.txt", 0)]);
		assert!(!M.listing().complete, "the Public folder has not been listed");
		M.set_files(FolderOrigin::Public, vec![f("p.lnk")]);
		M.set_virtuals(VirtualState { shown: vec![VirtualKind::RecycleBin], ..Default::default() });
		let L = M.listing();
		assert!(L.complete);
		assert_eq!(L.shown, [ItemId::virtual_item(VirtualKind::RecycleBin), ItemId::user("a.txt"), ItemId::public("p.lnk")]);
		assert!(L.kept.contains(&ItemId::user("h.txt")), "hidden by the setting: kept");
		assert!(L.kept.contains(&ItemId::virtual_item(VirtualKind::ThisPc)), "switched off: kept");
		assert!(!L.kept.contains(&ItemId::user("a.txt")));
		M.set_visibility(Visibility { show_hidden: true, ..Default::default() });
		let L = M.listing();
		assert!(L.shown.contains(&ItemId::user("h.txt")) && !L.kept.contains(&ItemId::user("h.txt")));
		M.set_virtuals(VirtualState { shown: vec![VirtualKind::RecycleBin], disabled: true, ..Default::default() });
		let L = M.listing();
		assert!(L.shown.is_empty() && L.complete);
		assert_eq!(L.kept.len(), VirtualKind::ALL.len() + 3);

	}
}

use std::collections::HashMap;
use std::path::Path;

use fw_core::sortkeys::{self, NO_RANK};

use super::*;
use fw_ui::tokens::icon;

struct Ranks {
	key: SortKey,
	entries_gen: u64,
	ranks: Arc<Vec<u32>>,
}

struct Job {
	key: SortKey,
	entries_gen: u64,
	epoch: u64,
	_task: Task<()>,
}

#[derive(Default)]
pub(super) struct SortxState {
	ranks: Option<Ranks>,
	stale: bool,
	carry: Option<HashMap<Arc<str>, u32>>,
	job: Option<Job>,
	epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SortOffers {
	pub tag: bool,
	pub path: bool,
	pub sync: bool,
}

pub(super) enum Folders {
	Same(PathBuf),
	Each(Vec<Arc<Path>>),
}

impl Folders {
	fn of(&self, I: usize) -> &Path {
		match self {
			Folders::Same(P) => P,
			Folders::Each(V) => V.get(I).map_or(Path::new(""), |P| P),
		}
	}
}

pub(super) fn tag_table(Store: &fw_core::tags::TagStore) -> HashMap<String, u32> {

	let Order: HashMap<u32, u32> = Store.defs.iter().enumerate().map(|(I, D)| (D.id, I as u32)).collect();
	Store
		.items
		.iter()
		.map(|(K, V)| (K.clone(), sortkeys::tag_rank(&V.tags, &|T| Order.get(&T).copied())))
		.filter(|&(_, R)| R != NO_RANK)
		.collect()

}

pub(super) fn tag_table_in(Store: &fw_core::tags::TagStore, Folder: &Path) -> HashMap<String, u32> {

	let mut Prefix = Folder.to_string_lossy().to_lowercase();
	if !Prefix.ends_with('\\') {
		Prefix.push('\\');
	}
	let Order: HashMap<u32, u32> = Store.defs.iter().enumerate().map(|(I, D)| (D.id, I as u32)).collect();
	Store
		.items
		.range::<str, _>((std::ops::Bound::Included(Prefix.as_str()), std::ops::Bound::Unbounded))
		.take_while(|(K, _)| K.starts_with(&Prefix))
		.filter(|(K, _)| !K[Prefix.len()..].contains('\\'))
		.map(|(K, V)| (K.clone(), sortkeys::tag_rank(&V.tags, &|T| Order.get(&T).copied())))
		.filter(|&(_, R)| R != NO_RANK)
		.collect()

}

pub(super) fn ranks_order_the_list(Key: SortKey, PropertySortActive: bool) -> bool {
	Key.needs_ranks() && !PropertySortActive
}

pub(super) fn key_after_reset(Key: SortKey, ResultsFromManyFolders: bool) -> SortKey {
	if Key == SortKey::Path && !ResultsFromManyFolders { SortKey::Name } else { Key }
}

pub(super) fn offers_for(Key: SortKey, IsSearch: bool, HasPath: bool, SyncPossible: bool) -> SortOffers {
	SortOffers {
		tag: Key == SortKey::Tag || IsSearch || HasPath,
		path: Key == SortKey::Path || IsSearch,
		sync: Key == SortKey::Sync || SyncPossible,
	}
}

pub(super) fn make_ranks(Key: SortKey, Entries: &[Entry], folders: &Folders, tags: &HashMap<String, u32>) -> Vec<u32> {
	match Key {
		SortKey::Tag => {
			if tags.is_empty() {
				return vec![NO_RANK; Entries.len()];
			}
			Entries
				.iter()
				.enumerate()
				.map(|(I, E)| {
					let K = folders.of(I).join(&*E.name).to_string_lossy().to_lowercase();
					tags.get(&K).copied().unwrap_or(NO_RANK)
				})
				.collect()
		}
		SortKey::Path => match folders {
			Folders::Same(_) => vec![0; Entries.len()],
			Folders::Each(V) => {
				let Text: Vec<std::borrow::Cow<'_, str>> = V.iter().map(|P| P.to_string_lossy()).collect();
				let mut Ranks = sortkeys::rank_paths(Text.iter().map(|c| &**c));
				Ranks.resize(Entries.len(), NO_RANK);
				Ranks
			}
		},
		_ => Vec::new(),
	}
}

impl FolderView {
	pub(super) fn sortx_ranks(&self) -> Option<Arc<Vec<u32>>> {

		let Key = self.sort.key;
		if !self.sortx_wants() {
			return None;
		}
		match &self.sortx.ranks {
			Some(R) if R.key == Key && R.entries_gen == self.entries_gen && R.ranks.len() == self.entries.len() => Some(R.ranks.clone()),
			_ => self.sortx.carry.as_ref().filter(|_| self.sortx.ranks.as_ref().is_some_and(|R| R.key == Key)).map(|ByName| {
				Arc::new(self.entries.iter().map(|E| ByName.get(&E.name).copied().unwrap_or(NO_RANK)).collect())
			}),
		}

	}

	pub(super) fn sortx_must_wait(&self) -> bool {
		self.sortx_wants() && self.sortx.job.is_some() && self.sortx_ranks().is_none()
	}

	fn sortx_wants(&self) -> bool {
		ranks_order_the_list(self.sort.key, self.props.sort_active())
	}

	pub(super) fn sortx_fresh_ranks(&self) -> Option<Arc<Vec<u32>>> {

		let Key = self.sort.key;
		if !self.sortx_wants() {
			return None;
		}
		self.sortx.ranks.as_ref().filter(|R| R.key == Key && R.entries_gen == self.entries_gen && R.ranks.len() == self.entries.len()).map(|R| R.ranks.clone())

	}

	pub(super) fn sortx_ensure(&mut self, Cx: &mut Context<Self>) {

		let Key = self.sort.key;
		if !Key.needs_ranks() {
			if self.sortx.ranks.is_some() || self.sortx.job.is_some() || self.sortx.carry.is_some() {
				self.sortx_reset();
			}
			return;
		}
		if !self.sortx_wants() {
			return;
		}
		if self.loading {
			return;
		}
		let Fresh = self.sortx.ranks.as_ref().is_some_and(|R| R.key == Key && R.entries_gen == self.entries_gen && R.ranks.len() == self.entries.len());
		if Fresh && !self.sortx.stale {
			return;
		}
		if self.sortx.job.as_ref().is_some_and(|J| J.key == Key && J.entries_gen == self.entries_gen && !self.sortx.stale) {
			return;
		}
		let folders = if !self.parents.is_empty() && self.parents.len() == self.entries.len() {
			Folders::Each(self.parents.clone())
		} else if let Some(P) = self.location().path() {
			Folders::Same(P.to_path_buf())
		} else {
			return;
		};
		let tags = match (&folders, Key) {
			(_, K) if K != SortKey::Tag => HashMap::new(),
			(Folders::Same(P), _) => tag_table_in(&Cx.global::<crate::tags::Tags>().0, P),
			(Folders::Each(_), _) => tag_table(&Cx.global::<crate::tags::Tags>().0),
		};
		let Entries = self.entries.clone();
		let Spec = self.sort;
		let EntriesGen = self.entries_gen;
		self.sortx.epoch += 1;
		self.sortx.stale = false;
		let Epoch = self.sortx.epoch;
		let Work = Cx.background_spawn(async move {
			let Ranks = make_ranks(Key, &Entries, &folders, &tags);
			let mut Order: Vec<u32> = (0..Entries.len() as u32).collect();
			Spec.sort_indices_ranked(&Entries, &Ranks, &mut Order);
			(Ranks, Order)
		});
		let Task = Cx.spawn(async move |This, Cx| {
			let (Ranks, Order) = Work.await;
			let _ = This.update(Cx, |V, Cx| V.sortx_done(Epoch, Key, EntriesGen, Spec, Ranks, Order, Cx));
		});
		self.sortx.job = Some(Job { key: Key, entries_gen: EntriesGen, epoch: Epoch, _task: Task });

	}

	#[allow(clippy::too_many_arguments)]
	fn sortx_done(&mut self, Epoch: u64, Key: SortKey, EntriesGen: u64, Spec: SortSpec, Ranks: Vec<u32>, Order: Vec<u32>, Cx: &mut Context<Self>) {

		if self.sortx.job.as_ref().is_none_or(|J| J.epoch != Epoch) {
			return;
		}
		self.sortx.job = None;
		if self.sort.key != Key || self.entries_gen != EntriesGen || Ranks.len() != self.entries.len() {
			self.sortx_ensure(Cx);
			return;
		}
		self.sortx.ranks = Some(Ranks { key: Key, entries_gen: EntriesGen, ranks: Arc::new(Ranks) });
		self.sortx.carry = None;
		if !self.sortx_wants() {
			return;
		}
		if Spec == self.sort {
			self.sorted_cache = Some((Spec, EntriesGen, Arc::new(Order)));
		}
		self.rebuild_visible();
		Cx.notify();

	}

	pub(super) fn sortx_before_swap(&mut self) {

		let Key = self.sort.key;
		if !self.sortx_wants() {
			return;
		}
		if let Some(R) = self.sortx.ranks.as_ref().filter(|R| R.key == Key && R.entries_gen == self.entries_gen && R.ranks.len() == self.entries.len()) {
			self.sortx.carry = Some(self.entries.iter().zip(R.ranks.iter()).map(|(E, &Rank)| (E.name.clone(), Rank)).collect());
		}

	}

	pub(super) fn sortx_tags_changed(&mut self, Cx: &mut Context<Self>) {

		if self.sort.key != SortKey::Tag {
			return;
		}
		self.sortx.stale = true;
		self.sortx_ensure(Cx);

	}

	pub(super) fn sortx_reset(&mut self) {

		self.sortx = SortxState::default();
		self.sort.key = key_after_reset(self.sort.key, self.is_search());

	}

	fn sync_column_possible(&self, Cx: &App) -> bool {

		if !self.col_prefs(Cx).sync || self.location().path().is_none() {
			return false;
		}
		match self.cloud_cache.get() {
			Some((G, Any)) if G == self.entries_gen => Any,
			_ => {
				let Any = self.entries.iter().any(|E| sortkeys::sync_rank(E) != sortkeys::SYNC_NONE);
				self.cloud_cache.set(Some((self.entries_gen, Any)));
				Any
			}
		}

	}

	pub(crate) fn sort_offers(&self, Cx: &App) -> SortOffers {

		let Key = self.sort.key;
		let SyncPossible = Key != SortKey::Sync && self.sync_column_possible(Cx);
		offers_for(Key, self.is_search(), self.location().path().is_some(), SyncPossible)

	}

	pub(super) fn sortx_header(&self, Id: &'static str, Label: &'static str, Width: f32, Key: SortKey, P: &Palette, Cx: &mut Context<Self>) -> Stateful<Div> {

		let Place = self.header_sort_place(Key);
		let Active = Place.is_some();
		h_flex()
			.id(Id)
			.h_full()
			.px_2()
			.gap_1()
			.items_center()
			.w(px(Width))
			.flex_shrink_0()
			.overflow_hidden()
			.cursor_pointer()
			.hover(|S| S.bg(P.hover))
			.text_color(if Active { P.text } else { P.text_secondary })
			.child(div().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(Label))
			.when_some(Place, |D, Place| D.child(self.sort_mark(Place, P)))
			.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| {
				if Ev.modifiers().shift { This.set_sort_added(Key, Cx) } else { This.set_sort(Key, Cx) }
			}))
			.relative()

	}

	pub(super) fn header_sort_place(&self, Key: SortKey) -> Option<(usize, SortDir)> {

		if self.props.sort_active() {
			return None;
		}
		self.sort.place_of(&self.sort_then, Key)

	}

	pub(super) fn sort_mark(&self, Place: (usize, SortDir), P: &Palette) -> Div {

		let Arrow = if Place.1 == SortDir::Asc { L::ChevronUp } else { L::ChevronDown };
		h_flex()
			.flex_shrink_0()
			.items_center()
			.child(Icon::new(Arrow).size(icon::XS).text_color(P.text_secondary))
			.when(!self.sort_then.is_empty(), |D| D.child(div().text_size(px(10.)).text_color(P.text_secondary).child(format!("{}", Place.0 + 1))))

	}
}

#[cfg(test)]
mod tests {
	use std::collections::HashMap;
	use std::path::{Path, PathBuf};

	use fw_core::sortkeys::NO_RANK;
	use fw_core::tags::{TagDef, TagStore, Tagged};
	use fw_core::{Entry, EntryKind, SortKey, SortSpec};

	use super::{Folders, SortOffers, key_after_reset, make_ranks, offers_for, ranks_order_the_list, tag_table, tag_table_in};

	fn file(Name: &str) -> Entry {
		Entry::new(Name, EntryKind::File, 1, 1, 1, 0)
	}

	fn store() -> TagStore {

		let mut S = TagStore::default();
		S.defs.clear();
		S.next_id = 10;
		S.defs.push(TagDef { id: 7, name: "Mavi".into(), color: 1 });
		S.defs.push(TagDef { id: 3, name: "Kırmızı".into(), color: 2 });
		let mut Add = |path: &str, tags: &[u32]| {
			S.items.insert(path.to_lowercase(), Tagged { path: path.into(), tags: tags.to_vec() });
		};
		Add(r"C:\Docs\Report.txt", &[3]);
		Add(r"C:\Docs\both.txt", &[3, 7]);
		Add(r"C:\Docs\gone.txt", &[99]);
		S

	}

	#[test]
	fn the_tag_table_holds_the_lowest_position_of_each_tagged_path() {

		let T = tag_table(&store());
		assert_eq!(T.get(r"c:\docs\report.txt"), Some(&1));
		assert_eq!(T.get(r"c:\docs\both.txt"), Some(&0));
		assert!(!T.contains_key(r"c:\docs\gone.txt"));
		assert_eq!(T.len(), 2);

	}

	#[test]
	fn a_property_sort_in_force_keeps_the_ranks_from_ordering_the_list() {

		assert!(ranks_order_the_list(SortKey::Tag, false));
		assert!(ranks_order_the_list(SortKey::Path, false));
		assert!(!ranks_order_the_list(SortKey::Tag, true));
		assert!(!ranks_order_the_list(SortKey::Path, true));
		for K in [SortKey::Name, SortKey::Modified, SortKey::Created, SortKey::Size, SortKey::Type, SortKey::Sync] {
			assert!(!ranks_order_the_list(K, false) && !ranks_order_the_list(K, true), "{K:?}");
		}

	}

	#[test]
	fn a_sort_by_path_ends_in_a_plain_folder_and_nothing_else_changes() {

		assert_eq!(key_after_reset(SortKey::Path, false), SortKey::Name);
		assert_eq!(key_after_reset(SortKey::Path, true), SortKey::Path);
		for K in [SortKey::Name, SortKey::Modified, SortKey::Created, SortKey::Size, SortKey::Type, SortKey::Tag, SortKey::Sync] {
			assert_eq!(key_after_reset(K, false), K);
			assert_eq!(key_after_reset(K, true), K);
		}

	}

	#[test]
	fn the_sort_menu_offers_tag_where_items_have_paths_path_only_in_results_and_sync_only_where_it_shows() {

		assert_eq!(offers_for(SortKey::Name, false, true, false), SortOffers { tag: true, path: false, sync: false });
		assert_eq!(offers_for(SortKey::Name, false, true, true), SortOffers { tag: true, path: false, sync: true });
		assert_eq!(offers_for(SortKey::Name, true, false, false), SortOffers { tag: true, path: true, sync: false });
		assert_eq!(offers_for(SortKey::Name, false, false, false), SortOffers { tag: false, path: false, sync: false });
		assert!(offers_for(SortKey::Path, false, true, false).path);
		assert!(offers_for(SortKey::Sync, false, false, false).sync);
		assert!(offers_for(SortKey::Tag, false, false, false).tag);

	}

	#[test]
	fn the_table_of_a_plain_folder_holds_only_the_tagged_items_directly_in_it() {

		let mut S = store();
		let mut Add = |path: &str| {
			S.items.insert(path.to_lowercase(), Tagged { path: path.into(), tags: vec![3] });
		};
		Add(r"C:\Docs\Sub\deep.txt");
		Add(r"C:\DocsX\near.txt");
		Add(r"D:\Docs\other.txt");
		Add(r"C:\Doc\before.txt");
		let T = tag_table_in(&S, Path::new(r"C:\Docs"));
		let mut Keys: Vec<&String> = T.keys().collect();
		Keys.sort();
		assert_eq!(Keys, vec![r"c:\docs\both.txt", r"c:\docs\report.txt"]);
		assert_eq!(T[r"c:\docs\both.txt"], 0);
		assert_eq!(tag_table_in(&S, Path::new(r"C:\Docs\")), T);
		assert_eq!(tag_table_in(&S, Path::new(r"C:\")).len(), 0);
		let mut Root = store();
		Root.items.insert(r"c:\top.txt".into(), Tagged { path: r"C:\top.txt".into(), tags: vec![7] });
		assert_eq!(tag_table_in(&Root, Path::new(r"C:\")).keys().collect::<Vec<_>>(), vec![r"c:\top.txt"]);
		for (K, V) in &T {
			assert_eq!(tag_table(&S)[K], *V);
		}

	}

	#[test]
	fn tag_ranks_are_found_by_the_lower_cased_path_of_each_entry() {

		let T = tag_table(&store());
		let Es = vec![file("REPORT.txt"), file("other.txt"), file("both.txt"), file("gone.txt")];
		let R = make_ranks(SortKey::Tag, &Es, &Folders::Same(PathBuf::from(r"C:\Docs")), &T);
		assert_eq!(R, vec![1, NO_RANK, 0, NO_RANK]);
		let Each = Folders::Each(vec![Path::new(r"C:\Docs").into(), Path::new(r"D:\Elsewhere").into(), Path::new(r"C:\Docs").into(), Path::new(r"C:\Docs").into()]);
		assert_eq!(make_ranks(SortKey::Tag, &Es, &Each, &T), vec![1, NO_RANK, 0, NO_RANK]);

	}

	#[test]
	fn with_nothing_tagged_no_path_is_built_and_every_rank_is_none() {

		let Es = vec![file("a"), file("b")];
		let R = make_ranks(SortKey::Tag, &Es, &Folders::Same(PathBuf::from(r"C:\x")), &HashMap::new());
		assert_eq!(R, vec![NO_RANK, NO_RANK]);

	}

	#[test]
	fn path_ranks_follow_the_folders_of_the_hits() {

		let Es = vec![file("a"), file("b"), file("c")];
		let Each = Folders::Each(vec![Path::new(r"C:\z").into(), Path::new(r"C:\a").into(), Path::new(r"C:\z").into()]);
		assert_eq!(make_ranks(SortKey::Path, &Es, &Each, &HashMap::new()), vec![1, 0, 1]);
		assert_eq!(make_ranks(SortKey::Path, &Es, &Folders::Same(PathBuf::from(r"C:\q")), &HashMap::new()), vec![0, 0, 0]);

	}

	#[test]
	#[ignore]
	fn making_the_tag_ranks_of_100000_entries_is_one_pass() {

		let mut S = store();
		for I in 0..1000 {
			let P = format!(r"C:\Big\file{I:06}.txt");
			S.items.insert(P.to_lowercase(), Tagged { path: P.into(), tags: vec![3] });
		}
		let T0 = std::time::Instant::now();
		let Table = tag_table(&S);
		let T1 = std::time::Instant::now();
		let Es: Vec<Entry> = (0..100_000).map(|I| file(&format!("File{I:06}.txt"))).collect();
		let Ranks = make_ranks(SortKey::Tag, &Es, &Folders::Same(PathBuf::from(r"C:\Big")), &Table);
		let T2 = std::time::Instant::now();
		println!("tag table of {} paths: {:?}; ranks of 100 000 entries: {:?}", Table.len(), T1 - T0, T2 - T1);
		assert_eq!(Ranks.iter().filter(|&&r| r != NO_RANK).count(), 1000);

	}

	#[test]
	fn a_sort_by_tag_made_from_the_table_puts_the_users_first_tag_first() {

		let T = tag_table(&store());
		let Es = vec![file("zeta.txt"), file("report.txt"), file("both.txt"), file("alpha.txt")];
		let Ranks = make_ranks(SortKey::Tag, &Es, &Folders::Same(PathBuf::from(r"C:\Docs")), &T);
		let mut Idx: Vec<u32> = (0..4).collect();
		SortSpec { key: SortKey::Tag, ..SortSpec::default() }.sort_indices_ranked(&Es, &Ranks, &mut Idx);
		assert_eq!(Idx, vec![2, 1, 3, 0]);

	}
}

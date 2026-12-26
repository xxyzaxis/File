use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::FluentBuilder as _;
use fw_core::Location;
use fw_core::panecompare::{self, ContentCheck, ContentChecks, Item, Mark, Marks};
use fw_core::treecompare::{self, Side, TreeItem, TreeSource};

use super::FolderView;
use crate::t;
use crate::theme::Palette;

#[derive(Default)]
pub(crate) struct SharedChecks {
	folders: Option<(PathBuf, PathBuf)>,
	map: ContentChecks,
	generation: u64,
}

impl SharedChecks {
	fn for_folders(&self, Left: &Path, Right: &Path) -> Option<&ContentChecks> {
		self.folders.as_ref().filter(|(L, r)| L == Left && r == Right).map(|_| &self.map)
	}

	fn add(&mut self, Left: PathBuf, Right: PathBuf, Answers: Vec<(String, ContentCheck)>) {

		if self.folders.as_ref().is_none_or(|(L, r)| *L != Left || *r != Right) {
			self.map.clear();
			self.folders = Some((Left, Right));
		}
		self.map.extend(Answers);
		self.generation += 1;

	}
}

type MarksKey = (u64, u64, u64, u64, PathBuf, PathBuf);

pub(crate) struct SharedTree {
	on: bool,
	roots: Option<(PathBuf, PathBuf)>,
	found: Option<Arc<TreeFound>>,
	pending: Option<Task<()>>,
	seen: Option<(PathBuf, PathBuf, u64, u64)>,
	stale: bool,
	last: Option<(Instant, Duration)>,
	generation: u64,
	cancel: Arc<AtomicBool>,
	panes: [WeakEntity<FolderView>; 2],
}

impl Drop for SharedTree {
	fn drop(&mut self) {
		self.cancel.store(true, Ordering::Relaxed);
	}
}

pub(crate) struct TreeFound {
	roots: (PathBuf, PathBuf),
	differs: HashSet<String>,
	outcome: treecompare::Outcome,
	too_many: bool,
}

impl TreeFound {
	fn key_of(&self, Left: &Path, Right: &Path) -> Option<String> {
		same_place(&self.roots, Left, Right)
	}
}

fn same_place(Roots: &(PathBuf, PathBuf), Left: &Path, Right: &Path) -> Option<String> {

	let K = treecompare::key_under(&Roots.0, Left)?;
	(treecompare::key_under(&Roots.1, Right)? == K).then_some(K)

}

struct DiskTree {
	roots: (PathBuf, PathBuf),
	cancel: Arc<AtomicBool>,
}

impl TreeSource for DiskTree {
	fn list(&mut self, Side: Side, Rel: &str) -> std::io::Result<Vec<TreeItem>> {

		let Root = if Side == Side::Left { &self.roots.0 } else { &self.roots.1 };
		let Dir = if Rel.is_empty() { Root.clone() } else { Root.join(Rel) };
		let mut Items = Vec::new();
		let Cancel = &self.cancel;
		fw_win::listing::list_dir(&Dir, 4096, &|| Cancel.load(Ordering::Relaxed), &mut |Batch| {
			Items.extend(Batch.into_iter().map(|E| TreeItem { name: E.name.to_string(), dir: E.is_dir(), size: E.size, modified_ms: E.modified_ms, link: E.link }))
		})
		.map_err(|E| std::io::Error::other(E.to_string()))?;
		Ok(Items)

	}
}

fn walk_disk(Roots: (PathBuf, PathBuf), Cancel: Arc<AtomicBool>) -> Option<TreeFound> {

	let mut Source = DiskTree { roots: Roots.clone(), cancel: Cancel.clone() };
	let mut Differs = HashSet::new();
	let TooMany = Cell::new(false);
	let Stop = || Cancel.load(Ordering::Relaxed) || TooMany.get();
	let Outcome = treecompare::walk(&mut Source, &treecompare::Options::default(), &Stop, &mut |F| {
		if F.left_mark == Some(Mark::DiffersInside) {
			Differs.insert(F.key.to_string());
			if Differs.len() >= 250_000usize {
				TooMany.set(true);
			}
		}
	});
	if Cancel.load(Ordering::Relaxed) {
		return None;
	}
	if !Outcome.unreadable.is_empty() {
		for U in &Outcome.unreadable {
			log::warn!("pane compare: {:?} {}: {}", U.side, U.path, U.error);
		}
	}
	Some(TreeFound { roots: Roots, differs: Differs, outcome: Outcome, too_many: TooMany.get() })

}

fn look_at_tree(Tree: &Rc<RefCell<SharedTree>>, LeftDir: &Path, RightDir: &Path, Gens: (u64, u64), Cx: &App) {

	let Start = {
		let mut T = Tree.borrow_mut();
		if !T.on {
			return;
		}
		if T.roots.as_ref().and_then(|r| same_place(r, LeftDir, RightDir)).is_none() {
			T.roots = Some((LeftDir.to_path_buf(), RightDir.to_path_buf()));
			T.stale = true;
		} else if let Some((L, r, Lg, Rg)) = &T.seen
			&& L == LeftDir
			&& r == RightDir
			&& (*Lg, *Rg) != Gens
		{
			T.stale = true;
		}
		T.seen = Some((LeftDir.to_path_buf(), RightDir.to_path_buf(), Gens.0, Gens.1));
		T.stale && T.pending.is_none()
	};
	if Start {
		walk_trees(Tree, Cx);
	}

}

fn walk_trees(Tree: &Rc<RefCell<SharedTree>>, Cx: &App) {

	let (Roots, Cancel, Wait) = {
		let mut T = Tree.borrow_mut();
		let Some(Roots) = T.roots.clone() else { return };
		T.stale = false;
		let Wait = T.last.map_or(Duration::ZERO, |(Ended, Took)| Took.saturating_sub(Ended.elapsed()));
		(Roots, T.cancel.clone(), Wait)
	};
	let Weak = Rc::downgrade(Tree);
	let Task = Cx.spawn(async move |Cx| {
		if !Wait.is_zero() {
			Cx.background_executor().timer(Wait).await;
		}
		let Started = Instant::now();
		let Found = Cx.background_spawn(async move { walk_disk(Roots, Cancel) }).await;
		let Some(Tree) = Weak.upgrade() else { return };
		let Panes = {
			let mut T = Tree.borrow_mut();
			T.pending = None;
			T.last = Some((Instant::now(), Started.elapsed()));
			if let Some(Found) = Found {
				T.found = Some(Arc::new(Found));
				T.generation += 1;
			}
			T.panes.clone()
		};
		for Pane in &Panes {
			let _ = Pane.update(Cx, |_, Cx| Cx.notify());
		}
	});
	Tree.borrow_mut().pending = Some(Task);

}

struct WorkedOut {
	key: MarksKey,
	left: Rc<Marks>,
	right: Rc<Marks>,
}

struct SharedMarks {
	done: Option<WorkedOut>,
	pending: Option<Task<()>>,
	select_when_ready: [bool; 2],
	panes: [WeakEntity<FolderView>; 2],
}

struct OwnedItem {
	name: String,
	dir: bool,
	size: u64,
	modified_ms: i64,
}

impl OwnedItem {
	fn of(E: &fw_core::Entry) -> Self {

		let I = Item::of(E);
		OwnedItem { name: I.name.to_string(), dir: I.dir, size: I.size, modified_ms: I.modified_ms }

	}

	fn item(&self) -> Item<'_> {
		Item { name: &self.name, dir: self.dir, size: self.size, modified_ms: self.modified_ms }
	}
}

pub(crate) struct CompareLink {
	other: WeakEntity<FolderView>,
	left: bool,
	checks: Rc<RefCell<SharedChecks>>,
	marks: Rc<RefCell<SharedMarks>>,
	tree: Rc<RefCell<SharedTree>>,
}

impl CompareLink {
	pub(crate) fn pair(First: &Entity<FolderView>, Second: &Entity<FolderView>) -> (CompareLink, CompareLink) {

		let Checks = Rc::new(RefCell::new(SharedChecks::default()));
		let Marks = Rc::new(RefCell::new(SharedMarks { done: None, pending: None, select_when_ready: [false; 2], panes: [First.downgrade(), Second.downgrade()] }));
		let Tree = Rc::new(RefCell::new(SharedTree {
			on: false,
			roots: None,
			found: None,
			pending: None,
			seen: None,
			stale: false,
			last: None,
			generation: 0,
			cancel: Arc::default(),
			panes: [First.downgrade(), Second.downgrade()],
		}));
		let Link = |Other: &Entity<FolderView>, Left| CompareLink { other: Other.downgrade(), left: Left, checks: Checks.clone(), marks: Marks.clone(), tree: Tree.clone() };
		(Link(Second, true), Link(First, false))

	}

	fn side(&self) -> usize {
		if self.left { 0 } else { 1 }
	}
}

fn work_out_marks(Shared: &Rc<RefCell<SharedMarks>>, Key: MarksKey, Left: &FolderView, Right: &FolderView, Checks: ContentChecks, Inside: Option<(Arc<TreeFound>, String)>, Cx: &App) {

	let Owned = |V: &FolderView| V.entries.iter().map(OwnedItem::of).collect::<Vec<_>>();
	let (Left, Right) = (Owned(Left), Owned(Right));
	let Work = Cx.background_spawn(async move {
		let L: Vec<Item> = Left.iter().map(OwnedItem::item).collect();
		let r: Vec<Item> = Right.iter().map(OwnedItem::item).collect();
		let c = match &Inside {
			Some((Found, At)) => panecompare::compare_with_inside(&L, &r, &Checks, &|K| Found.differs.contains(&treecompare::child_key(At, K))),
			None => panecompare::compare(&L, &r, &Checks),
		};
		(c.left, c.right)
	});
	let Weak = Rc::downgrade(Shared);
	let Task = Cx.spawn(async move |Cx| {
		let (Left, Right) = Work.await;
		let Some(Shared) = Weak.upgrade() else { return };
		let (Panes, Select) = {
			let mut S = Shared.borrow_mut();
			S.done = Some(WorkedOut { key: Key, left: Rc::new(Left), right: Rc::new(Right) });
			S.pending = None;
			(S.panes.clone(), std::mem::take(&mut S.select_when_ready))
		};
		for (Pane, Select) in Panes.iter().zip(Select) {
			let _ = Pane.update(Cx, |V, Cx| if Select { V.select_compare_differences(Cx) } else { Cx.notify() });
		}
	});
	Shared.borrow_mut().pending = Some(Task);

}

fn look(mark: Mark) -> (L, Hsla, &'static str) {

	let c = |X: u32| -> Hsla { rgb(X).into() };
	match mark {
		Mark::Unique => (L::Plus, c(0x0A84FF), t!("Diğer panelde yok")),
		Mark::Newer => (L::ArrowUp, c(0x30D158), t!("Diğer paneldekinden yeni")),
		Mark::Older => (L::ArrowDown, c(0x8E8E93), t!("Diğer paneldekinden eski")),
		Mark::Differs => (L::Diff, c(0xFF9F0A), t!("Tarihi aynı, boyutu farklı")),
		Mark::KindDiffers => (L::TriangleAlert, c(0xBF5AF2), t!("Bir panelde dosya, diğerinde klasör")),
		Mark::ContentDiffers => (L::FileDiff, c(0xFF453A), t!("Boyutu ve tarihi aynı, içeriği farklı")),
		Mark::DiffersInside => (L::FolderTree, c(0xFF9F0A), t!("İçinde diğer paneldekinden farklı olan var")),
	}

}

pub(crate) fn badge(mark: Mark, Vi: usize) -> Stateful<Div> {

	let (icon, Color, Words) = look(mark);
	div()
		.id(("cmp", Vi))
		.flex_shrink_0()
		.px_0p5()
		.child(Icon::new(icon).size(px(13.)).text_color(Color))
		.tooltip(move |_, Cx| fw_ui::tooltip::label(Words, Cx))

}

fn diff_pair(mark: Mark, HereIsLeft: bool, Here: PathBuf, There: PathBuf) -> Option<(PathBuf, PathBuf)> {
	match mark {
		Mark::Newer | Mark::Older | Mark::Differs | Mark::ContentDiffers => Some(if HereIsLeft { (Here, There) } else { (There, Here) }),
		Mark::Unique | Mark::KindDiffers | Mark::DiffersInside => None,
	}
}

pub(crate) fn summary_chips(S: &panecompare::Summary, Busy: bool, P: &Palette) -> Vec<AnyElement> {

	if S.total() == 0 && Busy {
		return Vec::new();
	}
	if S.total() == 0 {
		return vec![
			fw_ui::h_flex()
				.gap_1()
				.items_center()
				.child(Icon::new(L::CircleCheck).size(icon::XS).text_color(rgb(0x30D158)))
				.child(t!("Klasörler aynı"))
				.into_any_element(),
		];
	}
	[(Mark::Unique, S.unique), (Mark::Newer, S.newer), (Mark::Older, S.older), (Mark::Differs, S.differs)]
		.into_iter()
		.filter(|(_, N)| *N > 0)
		.map(|(mark, N)| {
			let (icon, Color, Words) = look(mark);
			let Words = if mark == Mark::Differs { t!("Farklı") } else { Words };
			fw_ui::h_flex()
				.id(("cmp-sum", mark as usize))
				.gap_0p5()
				.items_center()
				.text_color(P.text_secondary)
				.child(Icon::new(icon).size(icon::XS).text_color(Color))
				.child(N.to_string())
				.tooltip(move |_, Cx| fw_ui::tooltip::label(Words, Cx))
				.into_any_element()
		})
		.collect()

}

impl FolderView {
	pub(crate) fn compared_folder(&self) -> Option<&Path> {
		match self.location() {
			Location::Path(P) if !fw_core::hyperdrive::is_cloud(P) && !crate::archive_view::is_browsable_path(P) => Some(P),
			_ => None,
		}
	}

	pub(crate) fn is_compared(&self) -> bool {
		self.compare.is_some()
	}

	pub(crate) fn leave_split(&mut self) {

		self.dual = false;
		self.compare = None;

	}

	pub(crate) fn compare_marks(&self, Cx: &App) -> Option<Rc<Marks>> {
		self.compare_marks_now(Cx).map(|(Marks, _)| Marks)
	}

	fn compare_marks_now(&self, Cx: &App) -> Option<(Rc<Marks>, bool)> {

		let Link = self.compare.as_ref()?;
		let Other = Link.other.upgrade()?;
		let Other = Other.read(Cx);
		let (Here, There) = (self.compared_folder()?, Other.compared_folder()?);
		let (Left, Right) = if Link.left { (self, Other) } else { (Other, self) };
		let (LeftDir, RightDir) = if Link.left { (Here, There) } else { (There, Here) };
		let Checks = Link.checks.borrow();
		let Listed = !self.loading && !Other.loading;
		if Listed {
			look_at_tree(&Link.tree, LeftDir, RightDir, (Left.entries_gen, Right.entries_gen), Cx);
		}
		let (TreeGen, Inside) = {
			let T = Link.tree.borrow();
			let Found = T.found.as_ref().filter(|F| T.on && T.roots.as_ref() == Some(&F.roots));
			(T.generation, Found.and_then(|F| Some((F.clone(), F.key_of(LeftDir, RightDir)?))))
		};
		let Key: MarksKey = (Left.entries_gen, Right.entries_gen, Checks.generation, TreeGen, LeftDir.to_path_buf(), RightDir.to_path_buf());
		let Side = |W: &WorkedOut| if Link.left { W.left.clone() } else { W.right.clone() };
		let (Fresh, Stale, Idle) = {
			let Shared = Link.marks.borrow();
			let Done = Shared.done.as_ref();
			(
				Done.filter(|W| W.key == Key).map(Side),
				Done.filter(|W| W.key.4 == Key.4 && W.key.5 == Key.5).map(Side),
				Shared.pending.is_none(),
			)
		};
		if let Some(Marks) = Fresh {
			return Some((Marks, true));
		}
		if Idle && Listed {
			let Known = Checks.for_folders(LeftDir, RightDir).cloned().unwrap_or_default();
			work_out_marks(&Link.marks, Key, Left, Right, Known, Inside, Cx);
		}
		Stale.map(|Marks| (Marks, false))

	}

	pub(crate) fn compare_mark_of(&self, Marks: &Marks, Ei: u32) -> Option<Mark> {

		if self.parent_of(Ei)? != self.compared_folder()? {
			return None;
		}
		Marks.get(&self.entries.get(Ei as usize)?.name)

	}

	pub(crate) fn compare_subfolders(&self) -> bool {
		self.compare.as_ref().is_some_and(|L| L.tree.borrow().on)
	}

	pub(crate) fn set_compare_subfolders(&mut self, On: bool) {

		let Some(Link) = self.compare.as_ref() else { return };
		let mut T = Link.tree.borrow_mut();
		if T.on != On || !On {
			T.cancel.store(true, Ordering::Relaxed);
			T.cancel = Arc::default();
			T.pending = None;
			T.found = None;
			T.roots = None;
			T.seen = None;
			T.last = None;
		}
		T.on = On;
		T.stale = On;
		T.generation += 1;

	}

	pub(crate) fn compare_tree_busy(&self) -> bool {
		self.compare.as_ref().is_some_and(|L| {
			let T = L.tree.borrow();
			T.on && (T.pending.is_some() || T.found.is_none())
		})
	}

	pub(crate) fn compare_tree_chips(&self, P: &Palette) -> Vec<AnyElement> {

		let Some(Link) = self.compare.as_ref() else { return Vec::new() };
		let T = Link.tree.borrow();
		if !T.on {
			return Vec::new();
		}
		let Chip = |Id: &'static str, icon: L, Color: Hsla, Words: String, Tip: Option<String>| {
			fw_ui::h_flex()
				.id(Id)
				.gap_1()
				.items_center()
				.text_color(P.text_secondary)
				.child(Icon::new(icon).size(icon::XS).text_color(Color))
				.child(Words)
				.when_some(Tip, |El, Tip| El.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx)))
				.into_any_element()
		};
		if T.pending.is_some() || T.found.is_none() {
			return vec![Chip("cmp-tree", L::FolderTree, P.text_secondary, t!("Alt klasörler karşılaştırılıyor…").to_string(), None)];
		}
		let Some(Found) = T.found.as_ref() else { return Vec::new() };
		let O = &Found.outcome;
		let mut Why: Vec<String> = Vec::new();
		if O.unreadable_count > 0 {
			let First = O.unreadable.first().map(|U| format!(": {} ({})", U.path, U.error)).unwrap_or_default();
			Why.push(format!("{}{First}", crate::organizer::plural(O.unreadable_count, t!("1 klasör okunamadı"), t!("{n} klasör okunamadı"))));
		}
		if Found.too_many {
			Why.push(t!("Çok fazla fark var: alt klasörlerin hepsine bakılmadı").to_string());
		}
		if O.too_deep > 0 {
			Why.push(t!("Çok derindeki klasörlere bakılmadı").to_string());
		}
		if Why.is_empty() {
			return Vec::new();
		}
		let Words = Why.remove(0);
		let Tip = (!Why.is_empty()).then(|| Why.join("\n"));
		vec![Chip("cmp-tree", L::TriangleAlert, rgb(0xFF9F0A).into(), Words, Tip)]

	}

	pub(crate) fn compare_follow(&self, To: &Location, Cx: &App) -> Option<(WeakEntity<FolderView>, Location)> {

		let Link = self.compare.as_ref()?;
		let Tree = Link.tree.borrow();
		let Roots = Tree.roots.as_ref().filter(|_| Tree.on)?;
		let Location::Path(To) = To else { return None };
		let Here = self.compared_folder()?;
		let Other = Link.other.upgrade()?;
		let Other = Other.read(Cx);
		let There = Other.compared_folder()?;
		let (Left, Right) = if Link.left { (Here, There) } else { (There, Here) };
		let At = same_place(Roots, Left, Right)?;
		let Target = if To.parent() == Some(Here) {
			let Name = panecompare::name_key(&To.file_name()?.to_string_lossy());
			let Ei = (0..Other.entries.len() as u32)
				.find(|&Ei| Other.parent_of(Ei) == Some(There) && Other.entries[Ei as usize].is_dir() && panecompare::name_key(&Other.entries[Ei as usize].name) == Name)?;
			There.join(&*Other.entries[Ei as usize].name)
		} else if !At.is_empty() && Here.parent() == Some(To.as_path()) {
			There.parent()?.to_path_buf()
		} else {
			return None;
		};
		Some((Link.other.clone(), Location::Path(Target)))

	}

	pub(crate) fn compare_pair_at_cursor(&self, Cx: &App) -> Option<(PathBuf, PathBuf)> {

		let Link = self.compare.as_ref()?;
		let Ei = self.cursor_entry()?;
		let E = self.entries.get(Ei as usize)?;
		if E.is_dir() {
			return None;
		}
		let mark = self.compare_mark_of(&*self.compare_marks(Cx)?, Ei)?;
		let Here = self.path_of(Ei)?;
		let There = Link.other.upgrade()?.read(Cx).compared_folder()?.join(&*E.name);
		diff_pair(mark, Link.left, Here, There)

	}

	pub(crate) fn select_compare_differences(&mut self, Cx: &mut Context<Self>) {

		let Some(Link) = self.compare.as_ref() else { return };
		let Side = Link.side();
		let Some((Marks, true)) = self.compare_marks_now(Cx) else {
			if let Some(Link) = self.compare.as_ref() {
				Link.marks.borrow_mut().select_when_ready[Side] = true;
			}
			return;
		};
		self.selected = self.visible.iter().copied().filter(|&Ei| self.compare_mark_of(&Marks, Ei).is_some_and(Mark::worth_copying)).collect();
		self.bump_selection();
		self.focus_walk = false;
		Cx.notify();

	}
}

pub(crate) fn check_contents(First: &Entity<FolderView>, Second: &Entity<FolderView>, Window: &mut Window, Cx: &mut App) {

	let (L, r) = (First.read(Cx), Second.read(Cx));
	let Some(Checks) = L.compare.as_ref().map(|c| c.checks.clone()) else { return };
	let (Some(LeftDir), Some(RightDir)) = (L.compared_folder().map(Path::to_path_buf), r.compared_folder().map(Path::to_path_buf)) else { return };
	if L.loading || r.loading {
		return;
	}
	let Pairs = {
		let none = ContentChecks::new();
		let Shared = Checks.borrow();
		let Known = Shared.for_folders(&LeftDir, &RightDir).unwrap_or(&none);
		let Li: Vec<Item> = L.entries.iter().map(Item::of).collect();
		let Ri: Vec<Item> = r.entries.iter().map(Item::of).collect();
		panecompare::content_pairs(&Li, &Ri, Known)
	};
	if Pairs.is_empty() {
		crate::prompt::show(
			t!("Okunacak dosya yok"),
			Some(t!("İki panelde adı, boyutu ve tarihi aynı olan dosyaların hepsi zaten karşılaştırıldı ya da böyle dosya yok.").to_string()),
			None,
			vec![crate::prompt::Button::new(t!("Tamam"), crate::prompt::Kind::Primary, |_, _, _| Ok(()))],
			Window,
			Cx,
		);
		return;
	}
	let TotalBytes: u64 = Pairs.iter().map(|P| P.size).sum();
	let Count = Pairs.len();
	let Answers: Arc<Mutex<Vec<(String, ContentCheck)>>> = Arc::default();
	let Found = Answers.clone();
	let (DirsForDone, Views) = ((LeftDir.clone(), RightDir.clone()), (First.downgrade(), Second.downgrade()));
	let IdCell = Rc::new(std::cell::Cell::new(0u64));
	let IdForDone = IdCell.clone();
	let Title = format!("{} {}", t!("İçerikler karşılaştırılıyor:"), fw_core::history::display_name(&LeftDir));
	let Id = crate::status_center::start_with_id(
		Cx,
		Title,
		move |T| {
			let Cancelled = || T.cancel.load(Ordering::Relaxed);
			let mut Read = 0u64;
			let mut Failed: Vec<(String, String)> = Vec::new();
			T.bytes.set(0, TotalBytes);
			for (I, Pair) in Pairs.iter().enumerate() {
				(T.on_progress)(Count as u32, I as u32, Some(Pair.left_name.clone()));
				let Progress = &mut |N: u64| {
					Read += N;
					T.bytes.set(Read, TotalBytes);
				};
				match panecompare::same_content(&LeftDir.join(&Pair.left_name), &RightDir.join(&Pair.right_name), Progress, &Cancelled) {
					Ok(Some(Same)) => Found.lock().unwrap().push((Pair.key.clone(), Pair.checked(Same))),
					Ok(None) => return Ok(false),
					Err(E) => Failed.push((Pair.left_name.clone(), E.to_string())),
				}
			}
			if let Some((Name, Why)) = Failed.first() {
				for (N, E) in &Failed {
					log::warn!("pane compare: {N}: {E}");
				}
				let N = crate::organizer::plural(Failed.len(), t!("1 dosya okunamadı"), t!("{n} dosya okunamadı"));
				anyhow::bail!("{N} · {Name}: {Why}");
			}
			Ok(true)
		},
		Some(Box::new(move |_ok, Cx| {
			let Answers = std::mem::take(&mut *Answers.lock().unwrap());
			let Differ = Answers.iter().filter(|(_, c)| !c.same).count();
			let Read = Answers.len();
			Checks.borrow_mut().add(DirsForDone.0, DirsForDone.1, Answers);
			for V in [&Views.0, &Views.1] {
				let _ = V.update(Cx, |_, Cx| Cx.notify());
			}
			let Words = format!(
				"{} · {}",
				crate::organizer::plural(Read, t!("1 dosya okundu"), t!("{n} dosya okundu")),
				crate::organizer::plural(Differ, t!("içeriği farklı 1 dosya"), t!("içeriği farklı {n} dosya"))
			);
			crate::status_center::set_result(Cx, IdForDone.get(), Some(Words), None);
		})),
	);
	IdCell.set(Id);

}

#[cfg(test)]
mod diff_pair_tests {
	use super::diff_pair;
	use fw_core::panecompare::Mark;
	use std::path::PathBuf;

	#[test]
	fn a_differing_file_is_compared_with_the_other_panes_left_pane_first() {

		let (L, r) = (PathBuf::from(r"C:\A\notes.txt"), PathBuf::from(r"D:\B\notes.txt"));
		for mark in [Mark::Newer, Mark::Older, Mark::Differs, Mark::ContentDiffers] {
			assert_eq!(diff_pair(mark, true, L.clone(), r.clone()), Some((L.clone(), r.clone())), "Space in the left pane: {mark:?}");
			assert_eq!(diff_pair(mark, false, r.clone(), L.clone()), Some((L.clone(), r.clone())), "Space in the right pane: {mark:?}");
		}

	}

	#[test]
	fn nothing_to_compare_with_when_the_other_side_has_no_file_of_that_name() {

		let (L, r) = (PathBuf::from(r"C:\A\x"), PathBuf::from(r"D:\B\x"));
		assert_eq!(diff_pair(Mark::Unique, true, L.clone(), r.clone()), None);
		assert_eq!(diff_pair(Mark::KindDiffers, true, L, r), None, "a file against a folder");

	}
}

#[cfg(test)]
mod disk_tree_tests {
	use super::walk_disk;
	use std::sync::Arc;

	#[test]
	fn the_walk_on_disk_finds_differences_deep_down_and_does_not_enter_a_junction() {

		let Base = std::env::temp_dir().join(format!("fw-treecompare-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		let (L, r) = (Base.join("L"), Base.join("R"));
		for (Root, Text) in [(&L, "x"), (&r, "xy")] {
			std::fs::create_dir_all(Root.join("sub").join("deeper")).unwrap();
			std::fs::write(Root.join("sub").join("deeper").join("a.txt"), Text).unwrap();
			std::fs::write(Root.join("same.txt"), "same").unwrap();
		}
		let Made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(L.join("loop")).arg(&L).output().unwrap();
		assert!(Made.status.success(), "{}", String::from_utf8_lossy(&Made.stderr));
		std::fs::create_dir(r.join("loop")).unwrap();
		let Found = walk_disk((L.clone(), r.clone()), Arc::default()).expect("not cancelled");
		let _ = std::fs::remove_dir(L.join("loop"));
		let _ = std::fs::remove_dir_all(&Base);
		let mut Differs: Vec<&str> = Found.differs.iter().map(String::as_str).collect();
		Differs.sort();
		assert_eq!(Differs, ["sub", "sub\\deeper"]);
		assert_eq!(Found.outcome.links_not_entered, 1);
		assert!(Found.outcome.complete(), "{:?}", Found.outcome);
		assert!(!Found.too_many);

	}
}

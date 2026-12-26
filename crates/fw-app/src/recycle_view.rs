use crate::t;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use futures::{SinkExt, StreamExt};
use fw_ui::input::{InputEvent, InputState};
use fw_ui::scrollbar::Scrollbar;
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::format;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::recycle::RecycleItem;

use crate::actions::{CutItems, DeleteItems, DeletePermanently, ExtendFirst, ExtendLast, ExtendLeft, ExtendNext, ExtendPageDown, ExtendPageUp, ExtendPrev, ExtendRight, InvertSelection, PageDown, PageUp, SelectAll, SelectFirst, SelectLast, SelectLeft, SelectNext, SelectPrev, SelectRight};
use crate::fluent_menu::{self, Item, Menu, MenuIcon};
use crate::folder_view::GroupBy;
use crate::image_cache::ImageCache;
use crate::recycle_groups::{self, Groups, Line};
use crate::recycle_settings_view::{BinDialogEvent, BinSettingsDialog, Store};
use crate::recycle_text;
use crate::theme::{self, Palette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Col {
	Name,
	Location,
	Deleted,
	Size,
}

struct ResizeColumn {
	column: Col,
	start_x: Pixels,
	width: f32,
	name_width: f32,
}

pub(crate) struct BinBar {
	pub has_sel: bool,
	pub busy: bool,
	pub loading: bool,
	pub empty: bool,
	pub count: usize,
	pub shown: usize,
	pub total: u64,
	pub status: Option<(String, bool)>,
}

struct ResizeGhost;

impl Render for ResizeGhost {
	fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
		div()
	}
}

fn name_cell(cell: Div, Width: Option<f32>) -> Div {
	match Width {
		Some(Width) => cell.w(px(Width)).flex_shrink_0(),
		None => cell.flex_1().min_w(px(120.0f32)),
	}
}

struct Band {
	start: Point<Pixels>,
	cur: Point<Pixels>,
	base: HashSet<usize>,
}

pub struct RecycleView {
	items: Rows,
	order: Vec<usize>,
	group: GroupBy,
	groups: Groups,
	selected: HashSet<usize>,
	anchor: Option<usize>,
	cursor: Option<usize>,
	sweep: Option<usize>,
	drag_from: Option<(usize, Point<Pixels>)>,
	band: Option<Band>,
	row_hit: bool,
	scroll: UniformListScrollHandle,
	sort: (Col, bool),
	name_width: Option<f32>,
	location_width: f32,
	deleted_width: f32,
	size_width: f32,
	column_scroll: ScrollHandle,
	column_resize: Option<ResizeColumn>,
	search: Option<Entity<InputState>>,
	_search_sub: Option<Subscription>,
	activity: Activity,
	incomplete: bool,
	sort_lock: Arc<futures::lock::Mutex<()>>,
	_task: Option<Task<()>>,
	cancel: Option<Arc<AtomicBool>>,
	load_gen: u64,
	arrange_gen: Arc<AtomicU64>,
	focus: FocusHandle,
	took_focus: bool,
	status: Option<(String, bool)>,
	settings: Option<Entity<BinSettingsDialog>>,
	_settings_sub: Option<Subscription>,
	images: Entity<ImageCache>,
	_images_sub: Subscription,
	_bin_watches: Vec<fw_win::watch::DirWatch>,
	_bin_task: Option<Task<()>>,
}

fn arrange(Items: &Rows, Query: &str, Col: Col, Desc: bool) -> Vec<usize> {

	let Q = fw_core::entry::fold_case(Query.trim());
	let mut V: Vec<usize> = (0..Items.len()).filter(|&I| matches(&Items[I], &Q)).collect();
	V.sort_by(|&A, &B| {
		let (X, Y) = (&Items[A], &Items[B]);
		let O = match Col {
			Col::Name => std::cmp::Ordering::Equal,
			Col::Location => fw_core::sort::natural_cmp(&X.original_location, &Y.original_location),
			Col::Deleted => X.deleted_ms.cmp(&Y.deleted_ms),
			Col::Size => X.size.cmp(&Y.size),
		}
		.then_with(|| fw_core::sort::natural_cmp(&X.name, &Y.name));
		if Desc { O.reverse() } else { O }
	});
	V

}

fn arrange_groups(Items: &Rows, Order: &[usize], Group: GroupBy) -> Vec<(String, Vec<usize>)> {

	if Group == GroupBy::None {
		return Vec::new();
	}
	let Entries: Vec<fw_core::Entry> = Order
		.iter()
		.map(|&I| {
			let It = &Items[I];
			let Kind = if It.is_dir { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File };
			fw_core::Entry::new(&It.name, Kind, It.size, It.deleted_ms, 0, 0)
		})
		.collect();
	let mut Groups = crate::folder_view::groups_of(&Entries, Group);
	for (_, rows) in &mut Groups {
		rows.iter_mut().for_each(|At| *At = Order[*At]);
	}
	Groups

}

fn matches(It: &RecycleItem, Q: &str) -> bool {
	Q.is_empty() || fw_core::entry::fold_case(&It.name).contains(Q) || fw_core::entry::fold_case(&It.original_location).contains(Q)
}

const BATCH: usize = 1000;

#[derive(Default)]
struct Activity {
	loading: bool,
	busy: bool,
	arranging: bool,
}

impl Activity {
	fn begin_load(&mut self) {

		self.loading = true;
		self.arranging = false;

	}

	fn blocked(&self) -> bool {
		self.busy || self.arranging
	}
}

#[derive(Clone, Default)]
struct Rows {
	batches: Vec<Arc<[RecycleItem]>>,
	len: usize,
	total: u64,
}

impl Rows {
	fn push(&mut self, Batch: Vec<RecycleItem>) {

		debug_assert!(self.len % BATCH == 0 && Batch.len() <= BATCH);
		self.len += Batch.len();
		self.total = Batch.iter().fold(self.total, |Sum, item| Sum.saturating_add(item.size));
		self.batches.push(Batch.into());

	}

	fn append_visible(&mut self, Batch: Vec<RecycleItem>, Query: &str, Shown: &mut Vec<usize>) {

		let Q = fw_core::entry::fold_case(Query.trim());
		let From = self.len;
		self.push(Batch);
		Shown.extend((From..self.len).filter(|&I| matches(&self[I], &Q)));

	}

	fn len(&self) -> usize { self.len }
	fn is_empty(&self) -> bool { self.len == 0 }

	fn get(&self, I: usize) -> Option<&RecycleItem> {
		self.batches.get(I / BATCH)?.get(I % BATCH)
	}
}

impl std::ops::Index<usize> for Rows {
	type Output = RecycleItem;
	fn index(&self, I: usize) -> &Self::Output {
		&self.batches[I / BATCH][I % BATCH]
	}
}

fn apply_order(Current: u64, Turn: u64, Shown: &mut Vec<usize>, PreviousLen: usize, mut Order: Vec<usize>) -> bool {

	if Current != Turn {
		return false;
	}
	Order.extend_from_slice(&Shown[PreviousLen..]);
	*Shown = Order;
	true

}

impl RecycleView {
	pub fn new(Images: Entity<ImageCache>, Cx: &mut Context<Self>) -> Self {

		let _images_sub = Cx.observe(&Images, |_, _, Cx| Cx.notify());
		let mut This = Self {
			items: Rows::default(),
			order: Vec::new(),
			group: crate::layouts::get(std::path::Path::new("::recycle-bin"), Cx).map(|L| GroupBy::from_index(L.group)).filter(|G| recycle_groups::KEYS.contains(G)).unwrap_or(GroupBy::None),
			groups: Groups::default(),
			selected: HashSet::new(),
			anchor: None,
			cursor: None,
			sweep: None,
			drag_from: None,
			band: None,
			row_hit: false,
			scroll: UniformListScrollHandle::new(),
			sort: (Col::Deleted, true),
			name_width: None,
			location_width: 260.,
			deleted_width: 130.,
			size_width: 90.,
			column_scroll: ScrollHandle::new(),
			column_resize: None,
			search: None,
			_search_sub: None,
			activity: Activity::default(),
			incomplete: false,
			sort_lock: Arc::new(futures::lock::Mutex::new(())),
			_task: None,
			cancel: None,
			load_gen: 0,
			arrange_gen: Arc::new(AtomicU64::new(0)),
			focus: Cx.focus_handle(),
			took_focus: false,
			status: None,
			settings: None,
			_settings_sub: None,
			images: Images,
			_images_sub,
			_bin_watches: Vec::new(),
			_bin_task: None,
		};
		This.reload(Cx);
		This.watch_bin(Cx);
		This

	}

	fn watch_bin(&mut self, Cx: &mut Context<Self>) {

		let (Tx, mut Pokes) = futures::channel::mpsc::unbounded::<()>();
		self._bin_task = Some(Cx.spawn(async move |This, Cx| {
			let Dirs = Cx.background_spawn(async { fw_win::desktop::binwatch::existing_bin_dirs() }).await;
			let Watches: Vec<fw_win::watch::DirWatch> = Dirs
				.iter()
				.filter_map(|Dir| {
					let Poke = Tx.clone();
					fw_win::watch::watch_dir(Dir, std::time::Duration::from_millis(400), move || {
						let _ = Poke.unbounded_send(());
					})
					.map_err(|E| log::warn!("recycle bin: {} not watched: {E}", Dir.display()))
					.ok()
				})
				.collect();
			drop(Tx);
			if This.update(Cx, |V, _| V._bin_watches = Watches).is_err() {
				return;
			}
			while Pokes.next().await.is_some() {
				if This.update(Cx, |V, Cx| if !V.activity.busy { V.reload(Cx) }).is_err() {
					return;
				}
			}
		}));

	}

	pub fn reload(&mut self, Cx: &mut Context<Self>) {

		if let Some(Old) = self.cancel.take() {
			Old.store(true, Ordering::Relaxed);
		}
		let Cancel = Arc::new(AtomicBool::new(false));
		self.cancel = Some(Arc::clone(&Cancel));
		self.load_gen += 1;
		let Reading = self.load_gen;
		self.arrange_gen.fetch_add(1, Ordering::Relaxed);
		self.activity.begin_load();
		self.incomplete = false;
		self.items = Rows::default();
		self.order.clear();
		self.groups.set(Vec::new());
		self.selected.clear();
		self.reset_gesture();
		let (mut Tx, mut Rx) = futures::channel::mpsc::channel(3);
		let Work = Cx.background_spawn(async move {
			fw_win::recycle::load_records(BATCH, &|| Cancel.load(Ordering::Relaxed), &mut |Batch| {
				if futures::executor::block_on(Tx.send(Batch)).is_err() {
					Cancel.store(true, Ordering::Relaxed);
				}
			})
		});
		self._task = Some(Cx.spawn(async move |This, Cx| {
			while let Some(Batch) = Rx.next().await {
				if This.update(Cx, |V, Cx| {
					if V.load_gen == Reading {
						V.push_batch(Batch, Cx);
					}
				}).is_err() {
					return;
				}
			}
			let Result = Work.await;
			let _ = This.update(Cx, |V, Cx| {
				if V.load_gen != Reading {
					return;
				}
				V.activity.loading = false;
				let Complete = match Result {
					Ok(Report) => {
						if Report.skipped + Report.errors > 0 {
							log::warn!("recycle bin: {} invalid pairs, {} read errors", Report.skipped, Report.errors);
						}
						Report.errors == 0
					}
					Err(E) => {
						log::warn!("recycle bin: {E:#}");
						false
					}
				};
				if Complete || !V.items.is_empty() {
					crate::workspace::set_recycle_full(!V.items.is_empty(), Cx);
				}
				V.incomplete = !Complete;
				V.rearrange(false, Cx);
				Cx.notify();
			});
		}));
		Cx.notify();

	}

	fn reset_gesture(&mut self) {

		self.anchor = None;
		self.cursor = None;
		self.sweep = None;
		self.drag_from = None;
		self.band = None;

	}

	fn query(&self, Cx: &App) -> String {
		self.search.as_ref().map(|S| S.read(Cx).value().to_string()).unwrap_or_default()
	}

	fn push_batch(&mut self, Batch: Vec<RecycleItem>, Cx: &mut Context<Self>) {

		self.ungroup();
		self.items.append_visible(Batch, &self.query(Cx), &mut self.order);
		Cx.notify();

	}

	fn display_status(&self) -> Option<(String, bool)> {
		self.status.clone().or_else(|| self.incomplete.then(|| (t!("Geri Dönüşüm Kutusu'nun tamamı okunamadı").to_string(), true)))
	}

	fn rearrange(&mut self, Typing: bool, Cx: &mut Context<Self>) {

		let Turn = self.arrange_gen.fetch_add(1, Ordering::Relaxed) + 1;
		self.activity.arranging = true;
		self.reset_gesture();
		if Typing {
			self.order.clear();
			self.groups.set(Vec::new());
			self.selected.clear();
		}
		let PreviousLen = self.order.len();
		let Items = self.items.clone();
		let (Query, Sort, Group) = (self.query(Cx), self.sort, self.group);
		let Newest = Arc::clone(&self.arrange_gen);
		let Lock = Arc::clone(&self.sort_lock);
		Cx.spawn(async move |This, Cx| {
			if Typing {
				Cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
			}
			if Newest.load(Ordering::Relaxed) != Turn {
				return;
			}
			let Order = Cx.background_spawn(async move {
				let _guard = Lock.lock().await;
				(Newest.load(Ordering::Relaxed) == Turn).then(|| {
					let Order = arrange(&Items, &Query, Sort.0, Sort.1);
					let Groups = arrange_groups(&Items, &Order, Group);
					(Order, Groups)
				})
			}).await;
			let Some((Order, Groups)) = Order else { return };
			let _ = This.update(Cx, |V, Cx| {
				let Arranged = Order.len();
				if apply_order(V.arrange_gen.load(Ordering::Relaxed), Turn, &mut V.order, PreviousLen, Order) {
					if V.order.len() == Arranged && !Groups.is_empty() {
						V.groups.set(Groups);
						V.show_groups();
					} else {
						V.groups.set(Vec::new());
					}
					V.activity.arranging = false;
					V.reset_gesture();
					Cx.notify();
				}
			});
		})
		.detach();

	}

	fn show_groups(&mut self) {

		self.order = self.groups.shown();
		let Shown: HashSet<usize> = self.order.iter().copied().collect();
		self.selected.retain(|I| Shown.contains(I));

	}

	fn ungroup(&mut self) {
		if self.groups.on() {
			self.order = self.groups.dissolve();
		}
	}

	fn matching(&self) -> usize {
		if self.groups.on() { self.groups.count() } else { self.order.len() }
	}

	fn set_group(&mut self, Group: GroupBy, Cx: &mut Context<Self>) {

		if self.group == Group {
			return;
		}
		self.group = Group;
		self.ungroup();
		self.groups.reset();
		let Layout = crate::layouts::FolderLayout {
			view: 0,
			sort: fw_core::SortKey::Name,
			desc: false,
			dirs_first: true,
			files_first: false,
			row_size: 1,
			grid_size: 2,
			group: Group.index(),
			then: Default::default(),
			sort_property: None,
			group_property: None,
			photo_group_off: false,
			pinned: false,
		};
		crate::layouts::set(std::path::Path::new("::recycle-bin"), Layout, Cx);
		self.rearrange(false, Cx);
		Cx.notify();

	}

	fn fold_group(&mut self, N: usize, Fold: bool, Cx: &mut Context<Self>) {

		if self.activity.blocked() {
			return;
		}
		self.groups.fold(N, Fold);
		self.show_groups();
		Cx.notify();

	}

	fn select_group(&mut self, N: usize, Cx: &mut Context<Self>) {

		if self.activity.blocked() {
			return;
		}
		self.groups.fold(N, false);
		self.show_groups();
		self.selected = self.groups.items(N).iter().copied().collect();
		self.anchor = self.groups.items(N).first().copied();
		self.cursor = self.groups.items(N).last().copied();
		Cx.notify();

	}

	fn group_items(&self, Cx: &mut Context<Self>) -> Vec<Item> {
		recycle_groups::KEYS
			.into_iter()
			.map(|G| {
				let Label = match G {
					GroupBy::Type => t!("Tür"),
					GroupBy::Modified => t!("Silinme tarihi"),
					GroupBy::Size => t!("Boyut"),
					_ => t!("Yok"),
				};
				let Me = Cx.entity().downgrade();
				Item::action(Label, MenuIcon::None, move |_, Cx| {
					let _ = Me.update(Cx, |V, Cx| V.set_group(G, Cx));
				})
				.checked(self.group == G)
			})
			.collect()
	}

	pub(crate) fn group_menu(&mut self, At: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		let Items = self.group_items(Cx);
		fluent_menu::show(Menu { quick: Vec::new(), items: Items }, At, Window, Cx);

	}

	fn render_heading(&self, N: usize, P: &Palette, Cx: &mut Context<Self>) -> Option<AnyElement> {

		let (Label, Count, Folded) = self.groups.heading(N)?;
		Some(
			h_flex()
				.id(("rb-group", N))
				.w_full()
				.h(theme::ROW_H)
				.px_2()
				.pt_2()
				.gap_2()
				.items_center()
				.text_xs()
				.font_weight(FontWeight::SEMIBOLD)
				.text_color(P.text_secondary)
				.cursor_pointer()
				.hover(|S| S.text_color(P.text))
				.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
				.on_click(Cx.listener(move |This, _, Window, Cx| {
					Window.focus(&This.focus, Cx);
					This.select_group(N, Cx);
				}))
				.child(
					div()
						.id(("rb-fold", N))
						.on_click(Cx.listener(move |This, _, _, Cx| {
							Cx.stop_propagation();
							This.fold_group(N, !Folded, Cx);
						}))
						.child(Icon::new(if Folded { L::ChevronRight } else { L::ChevronDown }).size(icon::XS)),
				)
				.child(crate::i18n::td(Label))
				.child(div().text_color(P.text_tertiary).child(Count.to_string()))
				.child(div().flex_1().h(px(1.)).bg(P.divider))
				.into_any_element(),
		)

	}

	pub(crate) fn search_box(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> Entity<InputState> {
		match &self.search {
			Some(S) => S.clone(),
			None => {
				let S = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Kutuda ara")));
				self._search_sub = Some(Cx.subscribe(&S, |This, _, Ev: &InputEvent, Cx| {
					if let InputEvent::Change = Ev {
						This.rearrange(true, Cx);
						Cx.notify();
					}
				}));
				self.search = Some(S.clone());
				S
			}
		}
	}

	pub(crate) fn bar(&self) -> BinBar {
		BinBar {
			has_sel: !self.selected.is_empty(),
			busy: self.activity.blocked(),
			loading: self.activity.loading,
			empty: self.items.is_empty(),
			count: self.items.len(),
			shown: self.matching(),
			total: self.items.total,
			status: self.display_status(),
		}
	}

	pub(crate) fn key_move(&mut self, Delta: isize, Extend: bool, Cx: &mut Context<Self>) {

		if self.activity.blocked() {
			return;
		}
		if let Some((Selected, Anchor, Cursor, Place)) = fw_core::recycle_bin::key_selection(&self.order, &self.selected, self.anchor, self.cursor, Delta, Extend) {
			self.selected = Selected;
			self.anchor = Anchor;
			self.cursor = Some(Cursor);
			self.scroll.scroll_to_item(self.groups.line_of(Place), ScrollStrategy::Nearest);
			Cx.notify();
		}

	}

	pub(crate) fn keyboard_entered(&mut self, Cx: &mut Context<Self>) {

		if self.order.is_empty() {
			return;
		}
		let Place = self.cursor.and_then(|Row| self.order.iter().position(|r| *r == Row)).or_else(|| self.anchor.and_then(|Row| self.order.iter().position(|r| *r == Row))).or_else(|| self.order.iter().position(|r| self.selected.contains(r)));
		let Place = match Place {
			Some(Place) => Place,
			None => {
				let Row = self.order[0];
				self.selected = HashSet::from([Row]);
				self.anchor = Some(Row);
				self.cursor = Some(Row);
				0
			}
		};
		self.scroll.scroll_to_item(self.groups.line_of(Place), ScrollStrategy::Nearest);
		Cx.notify();

	}

	pub(crate) fn select_all(&mut self, Cx: &mut Context<Self>) {

		if self.activity.blocked() {
			return;
		}
		self.selected = self.order.iter().copied().collect();
		Cx.notify();

	}

	pub(crate) fn invert_selection(&mut self, Cx: &mut Context<Self>) {

		if self.activity.blocked() {
			return;
		}
		self.selected = fw_core::recycle_bin::inverted(&self.order, &self.selected);
		Cx.notify();

	}

	fn sort_by(&mut self, Col: Col, Cx: &mut Context<Self>) {

		self.sort = if self.sort.0 == Col { (Col, !self.sort.1) } else { (Col, matches!(Col, Col::Deleted | Col::Size)) };
		self.rearrange(false, Cx);
		Cx.notify();

	}

	fn run(&mut self, Cx: &mut Context<Self>, F: impl FnOnce() -> anyhow::Result<()> + Send + 'static) {

		self.activity.busy = true;
		let Work = Cx.background_spawn(async move {
			fw_win::shell::ensure_com();
			F()
		});
		Cx.spawn(async move |This, Cx| {
			let Result = Work.await;
			let _ = This.update(Cx, |V, Cx| {
				if let Err(E) = Result {
					log::warn!("recycle: {E:#}");
					V.status = Some((E.to_string(), true));
				}
				V.activity.busy = false;
				V.reload(Cx);
			});
		})
		.detach();
		Cx.notify();

	}

	pub(crate) fn restore_selected(&mut self, Cx: &mut Context<Self>) {

		if self.activity.blocked() {
			return;
		}
		let Items: Vec<RecycleItem> = fw_core::recycle_bin::command_targets(&self.order, &self.selected).into_iter().filter_map(|I| self.items.get(I).cloned()).collect();
		if !Items.is_empty() {
			self.status = None;
			self.run(Cx, move || fw_win::recycle::restore(&Items));
		}

	}

	fn drag_rows_out(&mut self, Cx: &mut Context<Self>) {

		if self.activity.blocked() {
			return;
		}
		let Keys: Vec<String> = fw_core::recycle_bin::command_targets(&self.order, &self.selected)
			.into_iter()
			.filter_map(|I| self.items.get(I))
			.map(|It| It.parsing_path.clone())
			.collect();
		if Keys.is_empty() {
			return;
		}
		#[cfg(windows)]
		let UiThread = unsafe {
			let Tid = windows::Win32::System::Threading::GetCurrentThreadId();
			let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
			Tid
		};
		#[cfg(not(windows))]
		let UiThread = 0u32;
		self.activity.busy = true;
		Cx.notify();
		fw_win::dnd::drag_asked();
		let (Tx, Rx) = futures::channel::oneshot::channel::<()>();
		fw_win::sta::run_drag(move |Owner| {
			if let Err(E) = fw_win::recycle::drag_out(Owner, UiThread, &Keys) {
				log::warn!("recycle bin: drag: {E:#}");
			}
			let _ = Tx.send(());
		});
		Cx.spawn(async move |This, Cx| {
			let Completed = Rx.await.is_ok();
			let Ok(Reading) = This.update(Cx, |V, Cx| {
				V.activity.busy = false;
				V.reload(Cx);
				V.load_gen
			}) else { return };
			if Completed {
				Cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
				let _ = This.update(Cx, |V, Cx| {
					if V.load_gen == Reading && !V.activity.busy {
						V.reload(Cx);
					}
				});
			}
		})
		.detach();

	}

	fn cut_selected(&mut self, Cx: &mut Context<Self>) {

		if self.activity.blocked() {
			return;
		}
		let Items: Vec<RecycleItem> = fw_core::recycle_bin::command_targets(&self.order, &self.selected).into_iter().filter_map(|I| self.items.get(I).cloned()).collect();
		if Items.is_empty() {
			return;
		}
		self.status = None;
		self.activity.busy = true;
		let (Tx, Rx) = futures::channel::oneshot::channel();
		fw_win::sta::run(move |_| {
			let _ = Tx.send(fw_win::recycle::cut(&Items));
		});
		Cx.spawn(async move |This, Cx| {
			let Result = Rx.await;
			let _ = This.update(Cx, |V, Cx| {
				V.activity.busy = false;
				if let Ok(Err(E)) = Result {
					V.status = Some((E.to_string(), true));
				}
				Cx.notify();
			});
		}).detach();
		Cx.notify();

	}

	pub(crate) fn empty_bin(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.items.is_empty() || self.activity.blocked() {
			return;
		}
		let Me = Cx.entity().downgrade();
		confirm_empty(Window, Cx, move |Cx| {
			let _ = Me.update(Cx, |V, Cx| {
				if V.activity.blocked() {
					return;
				}
				V.status = None;
				V.activity.busy = true;
				let Work = Cx.background_spawn(async move {
					fw_win::shell::ensure_com();
					fw_win::recycle::empty_verified(false)
				});
				let Me = Cx.entity().downgrade();
				Cx.spawn(async move |_, Cx| {
					let Report = Work.await;
					if !Report.all_done() {
						log::warn!("recycle empty: before {}, deleted {}, left {}, unknown {}, error {:?}", Report.before, Report.deleted, Report.left, Report.unknown, Report.error);
					}
					let _ = Me.update(Cx, |V, Cx| {
						V.activity.busy = false;
						V.status = recycle_text::empty_status(&Report);
						V.reload(Cx);
					});
				})
				.detach();
				Cx.notify();
			});
		});

	}

	fn delete_key(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		Cx.stop_propagation();
		if self.search.as_ref().is_some_and(|S| S.read(Cx).focus_handle(Cx).is_focused(Window)) {
			return;
		}
		self.delete_selected(Window, Cx);

	}

	pub fn delete_selected(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.activity.blocked() || self.settings.is_some() {
			return;
		}
		let rows = fw_core::recycle_bin::command_targets(&self.order, &self.selected);
		if rows.is_empty() {
			return;
		}
		let Facts = fw_core::recycle_bin::delete_facts(rows.iter().map(|&I| (self.items[I].is_dir, self.items[I].size)));
		let Name = (rows.len() == 1).then(|| self.items[rows[0]].name.clone());
		let Keys: Vec<String> = rows.iter().map(|&I| self.items[I].parsing_path.clone()).collect();
		let Reading = self.load_gen;
		let Query = self.query(Cx);
		let Me = Cx.entity().downgrade();
		crate::prompt::show(
			recycle_text::delete_title(),
			Some(recycle_text::delete_message(Facts, Name.as_deref())),
			None,
			vec![
				crate::prompt::Button::new(t!("Kalıcı olarak sil"), crate::prompt::Kind::Danger, move |_, _, Cx| {
					Me.update(Cx, |v, Cx| {
						if v.activity.busy || v.load_gen != Reading || v.query(Cx) != Query {
							return Err(t!("Liste değişti. Öğeleri yeniden seçin.").to_string());
						}
						v.delete_now(Keys.clone(), Cx);
						Ok(())
					}).unwrap_or(Ok(()))
				}),
				crate::prompt::Button::cancel(),
			],
			Window,
			Cx,
		);

	}

	fn delete_now(&mut self, Keys: Vec<String>, Cx: &mut Context<Self>) {

		self.activity.busy = true;
		self.status = Some((format!("{} {}", t!("Kalıcı olarak siliniyor:"), crate::i18n::items(Keys.len())), false));
		let Work = Cx.background_spawn(async move { fw_core::recycle_bin::delete_through(&fw_win::recycle::ShellBin::new(&Keys), &Keys) });
		Cx.spawn(async move |This, Cx| {
			let Report = Work.await;
			if Report.error.is_some() || Report.collateral > 0 {
				log::warn!("recycle delete: requested {}, deleted {}, left {}, collateral {}, error {:?}", Report.requested, Report.deleted, Report.left, Report.collateral, Report.error);
			}
			let _ = This.update(Cx, |V, Cx| {
				V.activity.busy = false;
				V.status = Some(recycle_text::delete_status(&Report));
				V.reload(Cx);
			});
		})
		.detach();
		Cx.notify();

	}

	pub(crate) fn open_settings(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.settings.is_some() {
			return;
		}
		let store: Store = std::sync::Arc::new(fw_win::recycle_settings::SystemBinSettings);
		let Dlg = Cx.new(|Cx| BinSettingsDialog::new(store, Window, Cx));
		self._settings_sub = Some(Cx.subscribe_in(&Dlg, Window, |This, _, Ev: &BinDialogEvent, Window, Cx| {
			let BinDialogEvent::Closed(Saved) = Ev;
			This.settings = None;
			This.status = match Saved {
				Some(fw_core::recycle_bin::SaveOutcome::Saved { .. }) => Some((t!("Geri Dönüşüm Kutusu ayarları kaydedildi").to_string(), false)),
				Some(fw_core::recycle_bin::SaveOutcome::Unchanged) => Some((t!("Ayarlarda değişiklik yok").to_string(), false)),
				None => This.status.take(),
			};
			Window.focus(&This.focus, Cx);
			Cx.notify();
		}));
		self.settings = Some(Dlg);
		Cx.notify();

	}

	fn context_menu(&mut self, Row: Option<usize>, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.settings.is_some() {
			return;
		}
		if let Some(I) = Row {
			if !self.selected.contains(&I) {
				self.selected.clear();
				self.selected.insert(I);
			}
			Cx.notify();
		}
		let HasSel = !self.selected.is_empty() && !self.activity.blocked();
		let Me = Cx.entity().downgrade();
		let mut Items = Vec::new();
		{
			let Me = Me.clone();
			Items.push(
				Item::action(t!("Geri yükle"), MenuIcon::Lucide(L::Undo2), move |_, Cx| {
					let _ = Me.update(Cx, |V, Cx| V.restore_selected(Cx));
				})
				.enabled(HasSel),
			);
		}
		{
			let Me = Me.clone();
			Items.push(
				Item::action(t!("Kes"), MenuIcon::Lucide(L::Scissors), move |_, Cx| {
					let _ = Me.update(Cx, |V, Cx| V.cut_selected(Cx));
				})
				.hint("Ctrl+X")
				.enabled(HasSel),
			);
		}
		{
			let Me = Me.clone();
			Items.push(
				Item::action(t!("Kalıcı olarak sil"), MenuIcon::Lucide(L::TrashOff), move |Window, Cx| {
					let _ = Me.update(Cx, |V, Cx| V.delete_selected(Window, Cx));
				})
				.hint("Shift+Del")
				.enabled(HasSel),
			);
		}
		Items.push(Item::Separator);
		Items.push(Item::sub(t!("Gruplandır"), MenuIcon::Lucide(L::ListTree), self.group_items(Cx)));
		Items.push(Item::action(t!("Geri Dönüşüm Kutusu ayarları…"), MenuIcon::Lucide(L::Settings), move |Window, Cx| {
			let _ = Me.update(Cx, |V, Cx| V.open_settings(Window, Cx));
		}));
		fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Window.mouse_position(), Window, Cx);

	}
}

fn button(Id: &'static str, icon: L, Label: &'static str, Enabled: bool, P: &Palette) -> Stateful<Div> {
	h_flex()
		.id(Id)
		.h(px(30.))
		.px_3()
		.gap_2()
		.items_center()
		.rounded(theme::RADIUS_SM)
		.text_sm()
		.bg(P.hover)
		.when(Enabled, |D| D.hover(|S| S.bg(P.pressed)).cursor_pointer())
		.when(!Enabled, |D| D.opacity(0.5))
		.child(Icon::new(icon).size(icon::SM))
		.child(Label)
}

fn row_category(It: &RecycleItem) -> crate::icons::Category {

	if It.is_dir {
		return crate::icons::Category::Folder;
	}
	let Ext = It.name.rsplit_once('.').map(|(_, E)| E.to_ascii_lowercase()).unwrap_or_default();
	crate::icons::category_for_ext(&Ext)

}

fn row_icon(It: &RecycleItem) -> L {
	crate::icons::icon_for(row_category(It))
}

fn bin_icon(Images: &Entity<ImageCache>, It: &RecycleItem, Cx: &mut Context<RecycleView>) -> Option<std::sync::Arc<RenderImage>> {

	let Path = std::path::Path::new(&It.parsing_path);
	let (Dir, Name) = (Path.parent()?, Path.file_name()?.to_str()?);
	let Kind = if It.is_dir { fw_core::EntryKind::Dir } else { fw_core::EntryKind::File };
	let Entry = fw_core::Entry::new(Name, Kind, 0, 0, 0, 0);
	Images.update(Cx, |c, Cx| c.icon(Dir, &Entry, Cx))

}

fn bin_thumb(Images: &Entity<ImageCache>, It: &RecycleItem, Cx: &mut Context<RecycleView>) -> Option<std::sync::Arc<RenderImage>> {

	use crate::icons::Category;
	if It.is_dir || !matches!(row_category(It), Category::Image | Category::Video) || !Cx.global::<crate::settings::Settings>().show_thumbnails {
		return None;
	}
	let Path = std::path::Path::new(&It.parsing_path);
	let (Dir, Name) = (Path.parent()?, Path.file_name()?.to_str()?);
	let Entry = fw_core::Entry::new(Name, fw_core::EntryKind::File, 0, 0, 0, 0);
	Images.update(Cx, |c, Cx| c.thumbnail(Dir, &Entry, (24.0f32 * 2.) as u32, Cx))

}

struct BinPictureTip {
	images: Entity<ImageCache>,
	dir: std::path::PathBuf,
	entry: fw_core::Entry,
	name: SharedString,
}

impl Render for BinPictureTip {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		use fw_ui::tokens::{space, typography};
		let Picture = self.images.update(Cx, |c, Cx| c.thumbnail(&self.dir, &self.entry, 192u32, Cx));
		typography::CAPTION.apply(fw_ui::tooltip::card(Cx))
			.flex()
			.flex_col()
			.py(space::SM)
			.gap(space::XS)
			.max_w(px(192u32 as f32) + space::SM.to_pixels(Window.rem_size()) * 2.)
			.text_color(Cx.global::<fw_ui::Theme>().text_secondary)
			.child(match Picture {
				Some(Im) => img(Im).max_w(px(192u32 as f32)).max_h(px(192u32 as f32)).object_fit(ObjectFit::Contain).into_any_element(),
				None => div().size(px(192u32 as f32 / 2.)).into_any_element(),
			})
			.child(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(self.name.clone()))

	}
}

fn picture_tip(Images: &Entity<ImageCache>, rows: &Rows, I: usize, Cx: &App) -> Option<impl Fn(&mut Window, &mut App) -> AnyView + 'static> {

	use crate::icons::Category;
	let It = &rows[I];
	if It.is_dir || !matches!(row_category(It), Category::Image | Category::Video) || !Cx.global::<crate::settings::Settings>().show_thumbnails {
		return None;
	}
	let Batch = rows.batches[I / BATCH].clone();
	let Images = Images.clone();
	Some(move |_: &mut Window, Cx: &mut App| -> AnyView {
		let item = &Batch[I % BATCH];
		let Path = std::path::Path::new(&item.parsing_path);
		let (Some(Dir), Some(File)) = (Path.parent(), Path.file_name().and_then(|N| N.to_str())) else {
			return Cx.new(|_| gpui::EmptyView).into();
		};
		let Entry = fw_core::Entry::new(File, fw_core::EntryKind::File, 0, 0, 0, 0);
		Cx.new(|Cx| {
			Cx.observe(&Images, |_, _, Cx| Cx.notify()).detach();
			BinPictureTip { images: Images.clone(), dir: Dir.to_path_buf(), entry: Entry, name: SharedString::from(&item.name) }
		})
		.into()
	})

}

impl RecycleView {
	fn selection_check(&self, I: usize, Selected: bool, P: &Palette, Cx: &mut Context<Self>) -> Stateful<Div> {
		div()
			.id(("rb-chk", I))
			.size(px(16.))
			.flex_shrink_0()
			.flex()
			.items_center()
			.justify_center()
			.rounded(px(4.))
			.border_1()
			.when(Selected, |D| D.bg(P.accent).border_color(P.accent))
			.when(!Selected, |D| D.bg(P.card_bg).border_color(P.text_tertiary).invisible().group_hover("rbrow", |S| S.visible()))
			.when(Selected, |D| D.child(Icon::new(L::Check).size(px(11.)).text_color(P.accent_text)))
			.on_mouse_down(
				MouseButton::Left,
				Cx.listener(move |This, _: &MouseDownEvent, _, Cx| {
					Cx.stop_propagation();
					This.row_hit = true;
					if !This.selected.remove(&I) {
						This.selected.insert(I);
					}
					This.anchor = Some(I);
					This.drag_from = None;
					This.sweep = None;
					Cx.notify();
				}),
			)
			.on_mouse_up(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
	}

	fn look_selected(&mut self, Cx: &mut Context<Self>) -> bool {

		use std::sync::atomic::Ordering;
		if !Cx.global::<crate::settings::Settings>().directlook_enabled {
			return false;
		}
		if crate::folder_view::QUICK_LOOK_OPEN.load(Ordering::Relaxed) {
			crate::look::ipc::send(crate::look::ipc::Msg::Close, false);
			crate::folder_view::QUICK_LOOK_OPEN.store(false, Ordering::Relaxed);
			return true;
		}
		let mut Sel = self.selected.iter().copied();
		let (Some(I), None) = (Sel.next(), Sel.next()) else { return false };
		let Some(It) = self.items.get(I).filter(|It| !It.is_dir && !It.parsing_path.is_empty()) else { return false };
		crate::archive_view::look_send(std::path::PathBuf::from(&It.parsing_path), It.size, false);
		crate::folder_view::QUICK_LOOK_OPEN.store(true, Ordering::Relaxed);
		true

	}

	fn content_point(&self, Pos: Point<Pixels>) -> Point<Pixels> {

		let St = self.scroll.0.borrow();
		let B = St.base_handle.bounds();
		let Off = St.base_handle.offset();
		point(Pos.x - B.origin.x - Off.x, Pos.y - B.origin.y - Off.y)

	}

	fn band_moved(&mut self, Ev: &MouseMoveEvent, Cx: &mut Context<Self>) {

		if self.band.is_none() {
			return;
		}
		if Ev.pressed_button != Some(MouseButton::Left) {
			self.band = None;
			Cx.notify();
			return;
		}
		let Cur = self.content_point(Ev.position);
		let Some(B) = self.band.as_mut() else { return };
		B.cur = Cur;
		let Pad = f32::from(LIST_PAD);
		let (Top, Bottom, RowH) = (f32::from(B.start.y) - Pad, f32::from(Cur.y) - Pad, f32::from(theme::ROW_H));
		let Now = if self.groups.on() {
			B.base.iter().copied().chain(self.groups.band(Top, Bottom, RowH).into_iter().map(|Place| self.order[Place])).collect()
		} else {
			fw_core::recycle_bin::band_selection(&self.order, &B.base, Top, Bottom, RowH)
		};
		self.selected = Now;
		Cx.notify();

	}

	fn end_press(&mut self, Cx: &mut Context<Self>) {

		self.sweep = None;
		if let Some((I, _)) = self.drag_from.take() {
			(self.selected, self.anchor) = fw_core::recycle_bin::click_selection(&self.order, &self.selected, self.anchor, I, false, false);
			self.cursor = Some(I);
			Cx.notify();
		}
		if self.band.take().is_some() {
			Cx.notify();
		}

	}

	fn render_band(&self, P: &Palette) -> Option<AnyElement> {

		let B = self.band.as_ref()?;
		let Off = self.scroll.0.borrow().base_handle.offset();
		let (W, H) = ((B.start.x - B.cur.x).abs(), (B.start.y - B.cur.y).abs());
		if W < px(3.) && H < px(3.) {
			return None;
		}
		Some(
			div()
				.absolute()
				.left(B.start.x.min(B.cur.x) + Off.x)
				.top(B.start.y.min(B.cur.y) + Off.y)
				.w(W)
				.h(H)
				.bg(P.selection)
				.border_1()
				.border_color(P.selection_border)
				.into_any_element(),
		)

	}
}

const LIST_PAD: Pixels = px(6.);

impl Render for RecycleView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		self.row_hit = false;
		let P = Palette::for_window(Window);
		let Total: u64 = self.items.total;
		let HasSel = !self.selected.is_empty();
		let Search = self.search_box(Window, Cx);
		let Matching = self.matching();
		let Filtered = Matching != self.items.len();
		let Checkboxes = Cx.global::<crate::settings::Settings>().show_checkboxes;
		let (SortCol, SortDesc) = self.sort;
		let NameWidth = Rc::new(Cell::new(self.name_width.unwrap_or(120.0f32)));
		let MeasureName = Rc::clone(&NameWidth);
		let ColHead = |Id: &'static str, Label: &'static str, Col: Col, Width: Option<f32>, Cx: &mut Context<Self>| {
			let NameWidth = Rc::clone(&NameWidth);
			let Resize = crate::rtl::at_trailing_edge(div().id(("rb-column-resize", Col as usize)), gpui::layout_rtl())
				.absolute()
				.top_0()
				.w(px(8.))
				.h_full()
				.flex()
				.justify_end()
				.cursor_col_resize()
				.child(div().w(px(1.)).h_full().bg(P.divider))
				.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
					Cx.stop_propagation();
					let NameWidth = NameWidth.get();
					This.column_resize = Some(ResizeColumn { column: Col, start_x: Ev.position.x, width: Width.unwrap_or(NameWidth), name_width: NameWidth });
				}))
				.on_drag(Col, |_, _, _, Cx| Cx.new(|_| ResizeGhost));
			let Label = h_flex()
				.id(Id)
				.size_full()
				.pr(px(8.))
				.gap_1()
				.items_center()
				.when(Col == Col::Size, |D| D.justify_end())
				.cursor_pointer()
				.hover(|S| S.text_color(P.text))
				.child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Label))
				.when(SortCol == Col, |D| D.child(Icon::new(if SortDesc { L::ChevronDown } else { L::ChevronUp }).size(icon::XS)))
				.on_click(Cx.listener(move |This, _, _, Cx| This.sort_by(Col, Cx)));
			let cell = div().relative().h_full().child(Label).child(Resize);
			if Col == Col::Name {
				name_cell(cell, Width)
			} else {
				cell.w(px(Width.unwrap_or_default())).flex_shrink_0()
			}
		};
		let Columns = h_flex()
			.h(px(30.))
			.flex_shrink_0()
			.mx_1p5()
			.px_3()
			.gap_2()
			.items_center()
			.text_xs()
			.text_color(P.text_secondary)
			.border_b_1()
			.border_color(P.divider)
			.when(Checkboxes, |D| D.child(div().w(px(16.)).flex_shrink_0()))
			.child(div().w(px(24.0f32)).flex_shrink_0())
			.child(ColHead("rb-h-name", t!("Ad"), Col::Name, self.name_width, Cx).child(
				canvas(move |Bounds, _, _| MeasureName.set(f32::from(Bounds.size.width)), |_, _, _, _| {}).absolute().inset_0(),
			))
			.child(ColHead("rb-h-loc", t!("Özgün konum"), Col::Location, Some(self.location_width), Cx))
			.child(ColHead("rb-h-del", t!("Silinme tarihi"), Col::Deleted, Some(self.deleted_width), Cx))
			.child(ColHead("rb-h-size", t!("Boyut"), Col::Size, Some(self.size_width), Cx));
		let Header = (!Cx.global::<crate::settings::Settings>().show_toolbar).then(|| h_flex()
			.px_4()
			.py_3()
			.gap_2()
			.items_center()
			.border_b_1()
			.border_color(P.divider)
			.child(Icon::new(L::Trash).size(icon::LG).text_color(P.text_secondary))
			.child(
				v_flex()
					.flex_1()
					.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(t!("Geri Dönüşüm Kutusu")))
					.child(div().text_xs().text_color(P.text_secondary).child(if self.activity.loading {
						format!("{} · {}", t!("Yükleniyor…"), crate::i18n::items(self.items.len()))
					} else if Filtered {
						format!("{} / {} · {}", Matching, crate::i18n::items(self.items.len()), format::size(Total))
					} else {
						format!("{} · {}", crate::i18n::items(self.items.len()), format::size(Total))
					}))
					.children(self.display_status().as_ref().map(|(S, Problem)| {
						div().text_xs().text_color(if *Problem { P.danger } else { P.text_secondary }).child(S.clone())
					})),
			)
			.child(crate::text_menu::bin_search(&Search, &P))
			.child(
				button("rb-restore", L::Undo2, t!("Geri yükle"), HasSel && !self.activity.blocked(), &P)
					.when(HasSel && !self.activity.blocked(), |B| B.on_click(Cx.listener(|This, _, _, Cx| This.restore_selected(Cx)))),
			)
			.child(
				button("rb-delete", L::TrashOff, t!("Kalıcı olarak sil"), HasSel && !self.activity.blocked(), &P)
					.when(HasSel && !self.activity.blocked(), |B| B.on_click(Cx.listener(|This, _, Window, Cx| This.delete_selected(Window, Cx)))),
			)
			.child(
				button("rb-empty", L::Trash, t!("Kutuyu boşalt"), !self.items.is_empty() && !self.activity.blocked(), &P)
					.when(!self.items.is_empty() && !self.activity.blocked(), |B| B.on_click(Cx.listener(|This, _, Window, Cx| This.empty_bin(Window, Cx)))),
			)
			.child(
				button("rb-group", L::ListTree, t!("Gruplandır"), true, &P).on_click(Cx.listener(|This, Ev: &ClickEvent, Window, Cx| This.group_menu(Ev.position(), Window, Cx))),
			)
			.child(
				button("rb-settings", L::Settings, t!("Ayarlar"), true, &P).on_click(Cx.listener(|This, _, Window, Cx| This.open_settings(Window, Cx))),
			));

		let Body: AnyElement = if (self.activity.loading && self.items.is_empty()) || (self.activity.arranging && Matching == 0) {
			div().p_6().text_sm().text_color(P.text_secondary).child(t!("Yükleniyor…")).into_any_element()
		} else if self.items.is_empty() && self.incomplete {
			div().p_6().text_sm().text_color(P.text_secondary).child(t!("Geri Dönüşüm Kutusu'nun tamamı okunamadı")).into_any_element()
		} else if self.items.is_empty() {
			v_flex()
				.flex_1()
				.items_center()
				.justify_center()
				.gap_2()
				.child(Icon::new(L::Trash).size(px(40.)).text_color(P.text_tertiary))
				.child(div().text_color(P.text_secondary).child(t!("Geri dönüşüm kutusu boş")))
				.into_any_element()
		} else if Matching == 0 {
			div().p_6().text_sm().text_color(P.text_secondary).child(t!("Eşleşen öğe yok")).into_any_element()
		} else {
			let N = if self.groups.on() { self.groups.lines().len() } else { self.order.len() };
			let Images = self.images.clone();
			let List = uniform_list(
				"recycle-rows",
				N,
				Cx.processor(move |This, Range: std::ops::Range<usize>, Window, Cx| {
					let P = Palette::for_window(Window);
					Range
						.filter_map(|Line| {
							let Row = match This.groups.lines().get(Line) {
								Some(Line::Heading(N)) => return This.render_heading(*N, &P, Cx),
								Some(Line::Row(Row)) => *Row,
								None => Line,
							};
							let I = *This.order.get(Row)?;
							let It = &This.items[I];
							let Sel = This.selected.contains(&I);
							let SelAbove = Sel && Row > 0 && This.order.get(Row - 1).is_some_and(|J| This.selected.contains(J));
							let SelBelow = Sel && This.order.get(Row + 1).is_some_and(|J| This.selected.contains(J));
							let ShellIcon = bin_icon(&Images, It, Cx);
							let Thumb = bin_thumb(&Images, It, Cx);
							let Tip = picture_tip(&Images, &This.items, I, Cx);
							let Row = h_flex()
								.id(("rb", I))
								.group("rbrow")
								.relative()
								.when_some(Tip, |D, Tip| D.tooltip(Tip))
								.w_full()
								.h(theme::ROW_H)
								.px_3()
								.gap_2()
								.items_center()
								.when(!Sel || !SelAbove, |D| D.rounded_tl(theme::RADIUS_SM).rounded_tr(theme::RADIUS_SM))
								.when(!Sel || !SelBelow, |D| D.rounded_bl(theme::RADIUS_SM).rounded_br(theme::RADIUS_SM))
								.text_sm()
								.when(Sel, |D| D.bg(theme::selected_item(&P, Cx)).child(theme::selection_pill_joined(&P, SelAbove, SelBelow)))
								.when(!Sel, |D| D.hover(|S| S.bg(P.hover)))
								.when(Checkboxes, |D| D.child(This.selection_check(I, Sel, &P, Cx)))
								.child(
									div().size(px(24.0f32)).flex_shrink_0().flex().items_center().justify_center().child(match (Thumb, ShellIcon) {
										(Some(Im), _) => img(Im)
											.max_w(px(24.0f32))
											.max_h(px(24.0f32))
											.object_fit(ObjectFit::Contain)
											.rounded(px(3.))
											.into_any_element(),
										(None, Some(Im)) => img(Im).size(px(16.)).flex_shrink_0().into_any_element(),
										(None, None) => {
											Icon::new(row_icon(It)).size(icon::MD).text_color(theme::kind_color(row_category(It), P.dark)).into_any_element()
										}
									}),
								)
								.child(name_cell(div().overflow_hidden().text_ellipsis().whitespace_nowrap().child(crate::rtl::display_text(&It.name)), This.name_width))
								.child(
									div()
										.w(px(This.location_width))
										.flex_shrink_0()
										.overflow_hidden()
										.text_ellipsis()
										.whitespace_nowrap()
										.text_color(P.text_secondary)
										.child(crate::rtl::display_path(&It.original_location)),
								)
								.child(div().w(px(This.deleted_width)).flex_shrink_0().overflow_hidden().text_ellipsis().whitespace_nowrap().text_color(P.text_secondary).child(format::datetime(It.deleted_ms)))
								.child(
									div()
										.w(px(This.size_width))
										.pr(px(8.))
										.overflow_hidden()
										.whitespace_nowrap()
										.flex_shrink_0()
										.flex()
										.justify_end()
										.text_color(P.text_secondary)
										.child(format::size(It.size)),
								)
								.on_mouse_down(
									MouseButton::Right,
									Cx.listener(move |This, _: &MouseDownEvent, Window, Cx| {
										Cx.stop_propagation();
										Window.focus(&This.focus, Cx);
										This.context_menu(Some(I), Window, Cx);
									}),
								)
								.on_mouse_down(
									MouseButton::Left,
									Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| {
										This.row_hit = true;
										Window.focus(&This.focus, Cx);
										let Plain = !Ev.modifiers.control && !Ev.modifiers.shift;
										if Plain && This.selected.contains(&I) {
											This.drag_from = Some((I, Ev.position));
											This.sweep = None;
											return;
										}
										let (Selected, Anchor) = fw_core::recycle_bin::click_selection(&This.order, &This.selected, This.anchor, I, Ev.modifiers.control, Ev.modifiers.shift);
										(This.selected, This.anchor) = (Selected, Anchor);
										This.cursor = Some(I);
										This.sweep = (!Ev.modifiers.control && !Ev.modifiers.shift).then_some(Row);
										Cx.notify();
									}),
								)
								.on_mouse_move(Cx.listener(move |This, Ev: &MouseMoveEvent, _, Cx| {
									if let Some((_, At)) = This.drag_from {
										if Ev.pressed_button != Some(MouseButton::Left) {
											This.drag_from = None;
										} else if (Ev.position.x - At.x).abs() > px(4.) || (Ev.position.y - At.y).abs() > px(4.) {
											This.drag_from = None;
											This.drag_rows_out(Cx);
										}
										return;
									}
									let Some(From) = This.sweep else { return };
									if Ev.pressed_button != Some(MouseButton::Left) {
										This.sweep = None;
										return;
									}
									let Now = fw_core::recycle_bin::sweep_selection(&This.order, From, Row);
									if Now != This.selected {
										This.selected = Now;
										Cx.notify();
									}
								}))
								.into_any_element();
							Some(Row)
						})
						.collect::<Vec<_>>()
				}),
			)
			.track_scroll(&self.scroll)
			.size_full()
			.p_1p5();
			div()
				.id("recycle-list")
				.relative()
				.flex_1()
				.min_h_0()
				.overflow_hidden()
				.on_mouse_down(
					MouseButton::Left,
					Cx.listener(|This, Ev: &MouseDownEvent, Window, Cx| {
						if std::mem::take(&mut This.row_hit) {
							return;
						}
						Window.focus(&This.focus, Cx);
						let At = This.content_point(Ev.position);
						let Base = if Ev.modifiers.control || Ev.modifiers.shift { This.selected.clone() } else { HashSet::new() };
						This.selected = Base.clone();
						This.band = Some(Band { start: At, cur: At, base: Base });
						Cx.notify();
					}),
				)
				.child(List)
				.children(self.render_band(&P))
				.into_any_element()
		};
		if !self.took_focus {
			self.took_focus = true;
			Window.focus(&self.focus, Cx);
		}
		v_flex()
			.id("recycle-view")
			.relative()
			.size_full()
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| {
				let M = &Ev.keystroke.modifiers;
				if Ev.keystroke.key != "space" || M.control || M.alt || M.shift || M.platform || Ev.is_held {
					return;
				}
				if This.look_selected(Cx) {
					Cx.stop_propagation();
				}
			}))
			.on_action(Cx.listener(|This, _: &DeleteItems, Window, Cx| This.delete_key(Window, Cx)))
			.on_action(Cx.listener(|This, _: &CutItems, _, Cx| This.cut_selected(Cx)))
			.on_action(Cx.listener(|This, _: &DeletePermanently, Window, Cx| This.delete_key(Window, Cx)))
			.on_action(Cx.listener(|This, _: &SelectAll, _, Cx| This.select_all(Cx)))
			.on_action(Cx.listener(|This, _: &InvertSelection, _, Cx| This.invert_selection(Cx)))
			.on_action(Cx.listener(|This, _: &SelectNext, _, Cx| This.key_move(1, false, Cx)))
			.on_action(Cx.listener(|This, _: &SelectPrev, _, Cx| This.key_move(-1, false, Cx)))
			.on_action(Cx.listener(|This, _: &SelectRight, _, Cx| This.key_move(1, false, Cx)))
			.on_action(Cx.listener(|This, _: &SelectLeft, _, Cx| This.key_move(-1, false, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendNext, _, Cx| This.key_move(1, true, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendPrev, _, Cx| This.key_move(-1, true, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendRight, _, Cx| This.key_move(1, true, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendLeft, _, Cx| This.key_move(-1, true, Cx)))
			.on_action(Cx.listener(|This, _: &PageDown, _, Cx| This.key_move(20, false, Cx)))
			.on_action(Cx.listener(|This, _: &PageUp, _, Cx| This.key_move(-20, false, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendPageDown, _, Cx| This.key_move(20, true, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendPageUp, _, Cx| This.key_move(-20, true, Cx)))
			.on_action(Cx.listener(|This, _: &SelectFirst, _, Cx| This.key_move(isize::MIN / 2, false, Cx)))
			.on_action(Cx.listener(|This, _: &SelectLast, _, Cx| This.key_move(isize::MAX / 2, false, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendFirst, _, Cx| This.key_move(isize::MIN / 2, true, Cx)))
			.on_action(Cx.listener(|This, _: &ExtendLast, _, Cx| This.key_move(isize::MAX / 2, true, Cx)))
			.on_mouse_down(
				MouseButton::Right,
				Cx.listener(|This, _: &MouseDownEvent, Window, Cx| {
					Window.focus(&This.focus, Cx);
					This.context_menu(None, Window, Cx);
				}),
			)
			.on_mouse_move(Cx.listener(|This, Ev: &MouseMoveEvent, _, Cx| This.band_moved(Ev, Cx)))
			.when(self.band.is_some(), |D| {
				let Me = Cx.entity().downgrade();
				D.child(
					canvas(
						|_, _, _| {},
						move |_, _, Window, _| {
							let View = Me.clone();
							Window.on_mouse_event(move |Ev: &MouseMoveEvent, Phase, _, Cx| {
								if Phase == gpui::DispatchPhase::Capture {
									let _ = View.update(Cx, |V, Cx| V.band_moved(Ev, Cx));
								}
							});
						},
					)
					.absolute()
					.size_0(),
				)
			})
			.on_mouse_up(MouseButton::Left, Cx.listener(|This, _: &MouseUpEvent, _, Cx| This.end_press(Cx)))
			.on_mouse_up_out(MouseButton::Left, Cx.listener(|This, _: &MouseUpEvent, _, Cx| This.end_press(Cx)))
			.on_drag_move(Cx.listener(|This, Ev: &DragMoveEvent<Col>, _, Cx| {
				let Some(Drag) = &This.column_resize else { return };
				let Width = Drag.width + crate::rtl::widened(f32::from(Drag.start_x), f32::from(Ev.event.position.x), gpui::layout_rtl());
				This.name_width.get_or_insert(Drag.name_width);
				match Drag.column {
					Col::Name => This.name_width = Some(Width.clamp(120.0f32, 4000.).round()),
					Col::Location => This.location_width = Width.clamp(70., 1000.).round(),
					Col::Deleted => This.deleted_width = Width.clamp(70., 1000.).round(),
					Col::Size => This.size_width = Width.clamp(70., 1000.).round(),
				}
				Cx.notify();
			}))
			.children(Header)
			.child(if self.items.is_empty() {
				Body
			} else {
				let Width = self.name_width.unwrap_or(120.0f32) + self.location_width + self.deleted_width + self.size_width;
				let ShowRows = Cx.global::<crate::settings::Settings>().show_scrollbar;
				let Mode = crate::folder_view::scrollbar_mode();
				let ColumnsBar = Scrollbar::horizontal("recycle-column-scrollbar", &self.column_scroll, Mode);
				let Padding = 2. * (6. + 12.) + 4. * 8. + 24.0f32 + if Checkboxes { 16. + 8. } else { 0. };
				div()
					.relative()
					.flex_1()
					.min_h_0()
					.child(
						div().id("recycle-column-scroll").size_full().overflow_x_scroll().restrict_scroll_to_axis().track_scroll(&self.column_scroll).child(
							v_flex().size_full().min_w(px(Width + Padding)).child(Columns).child(Body),
						),
					)
					.child(if ShowRows { ColumnsBar.beside_rows(&self.scroll) } else { ColumnsBar })
					.when(ShowRows, |D| {
						D.child(Scrollbar::list("recycle-scrollbar", &self.scroll, Mode).within_columns(&self.column_scroll))
					})
					.into_any_element()
			})
			.children(self.settings.clone())

	}
}

#[cfg(test)]
mod tests {
	use super::{Col, arrange};
	use fw_win::recycle::RecycleItem;

	fn item(Name: &str, From: &str, DeletedMs: i64, Size: u64) -> RecycleItem {
		RecycleItem { name: Name.into(), original_location: From.into(), deleted_ms: DeletedMs, size: Size, parsing_path: String::new(), is_dir: false }
	}

	#[test]
	fn a_new_query_excludes_old_rows_and_keeps_matches_arriving_during_the_search() {

		use super::{BATCH, Rows, apply_order};
		let mut Items = Rows::default();
		let mut Shown = Vec::new();
		let mut Batch = vec![item("old.log", "", 0, 3); BATCH];
		Batch[5].name = "old.txt".to_string();
		Items.append_visible(Batch, "", &mut Shown);
		let Snapshot = Items.clone();
		let PreviousLen = Shown.len();
		Items.append_visible(vec![item("new.txt", "", 1, 5), item("new.log", "", 2, 4)], "txt", &mut Shown);
		assert_eq!(Items.total, 3 * BATCH as u64 + 9);
		assert_eq!(Snapshot.len(), BATCH);
		assert!(apply_order(2, 2, &mut Shown, PreviousLen, arrange(&Snapshot, "txt", Col::Name, false)));
		let Selected = Shown.iter().copied().collect();
		assert_eq!(fw_core::recycle_bin::command_targets(&Shown, &Selected), [5, BATCH]);
		assert!(!apply_order(2, 1, &mut Shown, PreviousLen, vec![0]));
		assert_eq!(Shown, [5, BATCH]);
		assert_eq!(arrange(&Items, "txt", Col::Name, false), [BATCH, 5]);

	}

	#[test]
	fn a_large_listing_can_be_filtered_and_cleared_across_batch_boundaries() {

		use super::{BATCH, Rows, apply_order};
		let mut Items = Rows::default();
		let mut Shown = Vec::new();
		let Count = 132_609;
		for Start in (0..Count).step_by(BATCH) {
			let Batch = (Start..(Start + BATCH).min(Count)).map(|I| {
				item(if I % BATCH == 0 { "match.txt" } else { "other.log" }, "", I as i64, 7)
			}).collect();
			Items.append_visible(Batch, "txt", &mut Shown);
		}
		assert_eq!(Shown.len(), 133);
		assert_eq!(Items.total, Count as u64 * 7);
		assert_eq!(Items[Count - 1].deleted_ms, (Count - 1) as i64);
		let PreviousLen = Shown.len();
		assert!(apply_order(3, 3, &mut Shown, PreviousLen, arrange(&Items, "", Col::Deleted, true)));
		assert_eq!(Shown.len(), Count);
		assert_eq!(Shown[0], Count - 1);

	}

	#[test]
	fn a_reload_and_late_sort_cannot_release_an_active_command() {

		let mut Activity = super::Activity::default();
		Activity.begin_load();
		assert!(!Activity.blocked());
		Activity.busy = true;
		Activity.begin_load();
		Activity.loading = false;
		assert!(Activity.blocked());
		Activity.arranging = true;
		Activity.busy = false;
		assert!(Activity.blocked());
		Activity.arranging = false;
		assert!(!Activity.blocked());
		let mut Shown = Vec::new();
		assert!(!super::apply_order(9, 8, &mut Shown, 100, vec![99]));
		assert!(Shown.is_empty());

	}

	#[test]
	fn a_zip_in_the_bin_is_drawn_as_an_archive_and_a_folder_as_a_folder() {

		use super::row_icon;
		use fw_ui::IconName as L;
		let mut Z = item("belgeler.zip", r"C:\x", 1, 1);
		assert!(matches!(row_icon(&Z), L::FileArchive));
		Z.name = "foto.JPG".into();
		assert!(matches!(row_icon(&Z), L::FileImage));
		Z.name = "README".into();
		assert!(matches!(row_icon(&Z), L::File));
		Z.name = "klasör".into();
		Z.is_dir = true;
		assert!(matches!(row_icon(&Z), L::Folder));

	}

	#[test]
	fn the_list_sorts_by_a_column_and_filters_by_name_or_location() {

		let mut Items = super::Rows::default();
		Items.push(vec![item("rapor 10.pdf", r"C:\Belgeler", 300, 5), item("Rapor 2.pdf", r"D:\İş", 100, 50), item("foto.jpg", r"C:\Resimler", 200, 500)]);
		assert_eq!(arrange(&Items, "", Col::Deleted, true), vec![0, 2, 1]);
		assert_eq!(arrange(&Items, "", Col::Size, false), vec![0, 1, 2]);
		assert_eq!(arrange(&Items, "", Col::Name, false), vec![2, 1, 0]);
		assert_eq!(arrange(&Items, "", Col::Location, false), vec![0, 2, 1]);
		assert_eq!(arrange(&Items, "RAPOR", Col::Name, false), vec![1, 0]);
		assert_eq!(arrange(&Items, "iş", Col::Name, false), vec![1]);
		assert!(arrange(&Items, "yok", Col::Name, false).is_empty());

	}

	#[test]
	fn the_list_is_grouped_by_type_by_the_day_of_deletion_and_by_size() {

		use super::{GroupBy, arrange_groups};
		let Now = chrono::Local::now().timestamp_millis();
		let mut folder = item("eski", r"C:\", 1, 0);
		folder.is_dir = true;
		let mut Items = super::Rows::default();
		Items.push(vec![item("b.pdf", r"C:\", Now, 5), folder, item("a.pdf", r"C:\", 1, 20 << 20), item("c.txt", r"C:\", Now, 7)]);
		let Order = arrange(&Items, "", Col::Name, false);
		let rows = |Group| arrange_groups(&Items, &Order, Group).into_iter().map(|(_, rows)| rows).collect::<Vec<_>>();
		assert!(rows(GroupBy::None).is_empty());
		let ByType = rows(GroupBy::Type);
		assert_eq!(ByType[0], [1], "folders first");
		assert!(ByType.contains(&vec![2, 0]) && ByType.contains(&vec![3]) && ByType.len() == 3);
		assert_eq!(rows(GroupBy::Modified), [vec![0, 3], vec![2, 1]], "today, then long ago");
		assert_eq!(rows(GroupBy::Size), [vec![1], vec![0, 3], vec![2]]);
		let Found = arrange(&Items, "pdf", Col::Name, false);
		assert_eq!(arrange_groups(&Items, &Found, GroupBy::Type).len(), 1);

	}
}

pub(crate) fn confirm_empty(Window: &mut Window, Cx: &mut App, OnYes: impl Fn(&mut App) + 'static) {

	let OnYes = std::rc::Rc::new(OnYes);
	crate::prompt::show(
		t!("Geri Dönüşüm Kutusu boşaltılsın mı?"),
		Some(t!("Kutudaki tüm öğeler kalıcı olarak silinecek. Bu geri alınamaz.").to_string()),
		None,
		vec![
			crate::prompt::Button::new(t!("Boşalt"), crate::prompt::Kind::Danger, move |_, _, Cx| {
				OnYes(Cx);
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);

}

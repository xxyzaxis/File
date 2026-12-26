use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, AtomicUsize};

use parking_lot::Mutex;
use fw_core::propcols::{self as pc, ChosenColumn, ChosenColumns, PropCache, PropCell, PropKind, PropValue};
use fw_win::propcols as wp;

use super::*;
use fw_ui::tokens::icon;
use crate::fluent_menu::{self, Item, Menu, MenuIcon};

const READ_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(60);
const BACKOFF_CAP: usize = 4096;
const REFRESH_GAP: std::time::Duration = std::time::Duration::from_secs(1);

static CACHE: OnceLock<Mutex<PropCache>> = OnceLock::new();
static CACHE_VERSION: AtomicU64 = AtomicU64::new(0);
static BACKOFF: OnceLock<Mutex<Backoff>> = OnceLock::new();
static CATALOG: OnceLock<Mutex<HashMap<String, wp::PropInfo>>> = OnceLock::new();
static LIST: OnceLock<Arc<Vec<wp::PropInfo>>> = OnceLock::new();

fn cache() -> &'static Mutex<PropCache> {
	CACHE.get_or_init(Default::default)
}

#[derive(Default)]
struct Backoff {
	files: HashMap<std::path::PathBuf, (u64, i64, Instant)>,
}

impl Backoff {
	fn note(&mut self, path: std::path::PathBuf, Size: u64, ModifiedMs: i64, Now: Instant) {

		if self.files.len() >= BACKOFF_CAP {
			self.files.retain(|_, (_, _, At)| Now.duration_since(*At) < RETRY_AFTER);
			if self.files.len() >= BACKOFF_CAP {
				self.files.clear();
			}
		}
		self.files.insert(path, (Size, ModifiedMs, Now));

	}

	fn is_waiting(&self, path: &Path, Size: u64, ModifiedMs: i64, Now: Instant) -> bool {
		self.files.get(path).is_some_and(|(S, M, At)| *S == Size && *M == ModifiedMs && Now.duration_since(*At) < RETRY_AFTER)
	}
}

fn backoff() -> &'static Mutex<Backoff> {
	BACKOFF.get_or_init(Default::default)
}

pub(super) fn shared_cache() -> &'static Mutex<PropCache> {
	cache()
}

pub(super) fn bump_cache_version() {
	CACHE_VERSION.fetch_add(1, Ordering::Relaxed);
}

pub(super) fn backoff_is_waiting(path: &Path, Size: u64, ModifiedMs: i64, Now: Instant) -> bool {
	backoff().lock().is_waiting(path, Size, ModifiedMs, Now)
}

pub(super) fn backoff_note(path: PathBuf, Size: u64, ModifiedMs: i64, Now: Instant) {
	backoff().lock().note(path, Size, ModifiedMs, Now);
}

fn catalog() -> &'static Mutex<HashMap<String, wp::PropInfo>> {
	CATALOG.get_or_init(Default::default)
}

pub(crate) fn property_list() -> Option<Arc<Vec<wp::PropInfo>>> {
	LIST.get().cloned()
}

pub(crate) fn set_property_list(List: Vec<wp::PropInfo>) -> Arc<Vec<wp::PropInfo>> {

	{
		let mut c = catalog().lock();
		for P in &List {
			c.insert(P.canonical.clone(), P.clone());
		}
	}
	LIST.get_or_init(|| Arc::new(List)).clone()

}

fn kind_of(Name: &str) -> PropKind {
	catalog().lock().get(Name).map_or(PropKind::Text, |P| P.kind)
}

fn label_of(Name: &str) -> String {
	catalog().lock().get(Name).map_or_else(|| pc::fallback_label(Name), |P| P.display.clone())
}

#[derive(Clone)]
pub(super) struct PropResize(EntityId);

enum Ev {
	Changed,
	Progress,
	JobEnd(u64, JobOutcome),
}

enum JobOutcome {
	Sorted(Arc<Vec<u32>>),
	Grouped(Arc<Vec<(u32, String)>>),
	Stalled,
	Cancelled,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
	Sort,
	Group,
}

struct JobHandle {
	id: u64,
	cancel: Arc<AtomicBool>,
	done: Arc<AtomicUsize>,
	total: Arc<AtomicUsize>,
	entries_gen: u64,
}

struct PropSort {
	name: Arc<str>,
	dir: SortDir,
	by_column: bool,
}

type GroupKeys = (u64, Arc<Vec<(u32, String)>>);

type Carry = (Arc<Vec<(u32, String)>>, HashMap<Arc<str>, u32>);

struct PropGroup {
	name: Arc<str>,
	keys: Option<GroupKeys>,
	carry: Option<Carry>,
}

#[derive(Default)]
pub(super) struct PropState {
	queue: Option<wp::ReadQueue>,
	tx: Option<mpsc::UnboundedSender<Ev>>,
	pump: Option<Task<()>>,
	plan_key: Option<(usize, usize, u64, u64, u64)>,
	plan_names: Vec<Arc<str>>,
	catalog_asked: HashSet<String>,
	drag: Option<(usize, f32, u16)>,
	live: Option<Vec<u16>>,
	save_gen: u64,
	sort: Option<PropSort>,
	group: Option<PropGroup>,
	sort_job: Option<JobHandle>,
	group_job: Option<JobHandle>,
	next_job: u64,
	notice: Option<(SharedString, Instant)>,
	local: std::cell::RefCell<Option<(std::path::PathBuf, bool)>>,
	last_refresh: Option<Instant>,
	refresh_pending: bool,
}

impl Drop for PropState {
	fn drop(&mut self) {
		for J in [self.sort_job.take(), self.group_job.take()].into_iter().flatten() {
			J.cancel.store(true, Ordering::Relaxed);
		}
	}
}

impl PropState {
	pub(super) fn sort_active(&self) -> bool {
		self.sort.is_some()
	}

	pub(super) fn stored_sort(&self) -> Option<(String, SortDir)> {
		self.sort.as_ref().map(|S| (S.name.to_string(), S.dir))
	}

	pub(super) fn stored_group(&self) -> Option<String> {
		self.group.as_ref().map(|G| G.name.to_string())
	}
}

impl FolderView {
	fn props_applicable(&self) -> bool {
		self.view_mode == ViewMode::Details && self.props_local()
	}

	pub(super) fn props_local(&self) -> bool {

		let Location::Path(P) = self.location() else { return false };
		if fw_core::hyperdrive::is_cloud(P) { return false }
		let mut Memo = self.props.local.borrow_mut();
		match &*Memo {
			Some((path, Local)) if path.as_path() == P.as_path() => *Local,
			_ => {
				let Local = plain_local_path(P);
				*Memo = Some((P.clone(), Local));
				Local
			}
		}

	}

	fn props_chosen(&self, Cx: &App) -> ChosenColumns {

		let S = &self.col_prefs(Cx).properties;
		if S.is_empty() || !self.props_applicable() {
			return ChosenColumns::default();
		}
		let mut c = ChosenColumns::from_setting(S);
		if let Some(Live) = &self.props.live {
			for (I, W) in Live.iter().enumerate() {
				c.set_width(I, *W);
			}
		}
		c

	}

	pub(super) fn props_visible(&self, Cx: &App) -> Vec<(usize, ChosenColumn)> {

		let Chosen = self.props_chosen(Cx);
		if Chosen.is_empty() {
			return Vec::new();
		}
		Chosen.iter().cloned().enumerate().collect()

	}

	pub(super) fn props_used_width(&self, Cx: &App) -> f32 {

		if self.col_prefs(Cx).properties.is_empty() {
			return 0.;
		}
		self.props_visible(Cx).iter().map(|(_, c)| f32::from(c.width)).sum()

	}

	pub(super) fn props_header_cells(&self, P: &Palette, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let Vis = self.props_visible(Cx);
		let Drawn = self.drawn_widths(Cx).props;
		let Accent = P.accent;
		let mut Out = Vec::with_capacity(Vis.len());
		for (N, (Ix, Col)) in Vis.into_iter().enumerate() {
			let Name: Arc<str> = Arc::from(Col.name.as_str());
			let Right = kind_of(&Col.name) == PropKind::Number;
			let Sorted = self.props.sort.as_ref().filter(|S| *S.name == *Name).map(|S| S.dir);
			let Arrow = if Sorted == Some(SortDir::Desc) { L::ChevronDown } else { L::ChevronUp };
			let N2 = Name.clone();
			Out.push(
				h_flex()
					.id(("h-prop", Ix))
					.relative()
					.h_full()
					.px_2()
					.gap_1()
					.items_center()
					.w(px(Drawn.get(N).copied().unwrap_or(f32::from(Col.width))))
					.flex_shrink_0()
					.cursor_pointer()
					.hover(|S| S.bg(P.hover))
					.text_color(if Sorted.is_some() { P.text } else { P.text_secondary })
					.when(Right, |D| D.justify_end())
					.overflow_hidden()
					.child(div().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(label_of(&Col.name)))
					.when(Sorted.is_some(), |D| D.child(Icon::new(Arrow).size(icon::XS).text_color(P.text_secondary)))
					.on_click(Cx.listener(move |This, _, _, Cx| This.props_header_click(&N2, Cx)))
					.on_drag(ColumnMove(ColPlace::Prop(Ix)), |_, _, _, Cx| Cx.new(|_| ColumnGhost))
					.drag_over::<ColumnMove>(move |S, _, _, _| S.border_l_2().border_color(Accent))
					.on_drop(Cx.listener(move |This, M: &ColumnMove, _, Cx| This.move_column(M.0, ColPlace::Prop(Ix), Cx)))
					.child(
						crate::rtl::at_trailing_edge(div().id(("prop-resize", Ix)), gpui::layout_rtl())
							.when(Drawn.get(N).is_some_and(|&D| D < f32::from(Col.width)), |D| D.invisible())
							.absolute()
							.top_0()
							.h_full()
							.w(px(8.))
							.flex()
							.justify_end()
							.cursor_col_resize()
							.child(div().w(px(1.)).h_full().bg(P.divider))
							.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| This.prop_edge_pressed(Ix, Ev, Cx)))
							.on_drag(PropResize(Cx.entity_id()), |_, _, _, Cx| Cx.new(|_| ColumnGhost)),
					)
					.into_any_element(),
			);
		}
		Out

	}

	pub(super) fn props_header_grips(&self, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let Drawn = self.drawn_widths(Cx).props;
		let mut Out = Vec::new();
		for (N, (Ix, Col)) in self.props_visible(Cx).into_iter().enumerate() {
			let Width = Drawn.get(N).copied().unwrap_or(f32::from(Col.width));
			let Grip = div()
				.id(("prop-grip", Ix))
				.absolute()
				.top_0()
				.h_full()
				.w(px(super::GRIP_W))
				.cursor_col_resize()
				.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| This.prop_edge_pressed(Ix, Ev, Cx)))
				.on_drag(PropResize(Cx.entity_id()), |_, _, _, Cx| Cx.new(|_| ColumnGhost));
			let Place = div().h_full().w(px(Width)).flex_shrink_0().relative();
			Out.push(
				Place
					.when(Width >= f32::from(Col.width), |D| D.child(crate::rtl::past_trailing_edge(Grip, super::GRIP_W, gpui::layout_rtl())))
					.into_any_element(),
			);
		}
		Out

	}

	fn prop_edge_pressed(&mut self, Ix: usize, Ev: &MouseDownEvent, Cx: &mut Context<Self>) {

		Cx.stop_propagation();
		if Ev.click_count >= 2 {
			self.props.drag = None;
			self.update_cols(Cx, move |Cols| {
				let mut c = ChosenColumns::from_setting(&Cols.properties);
				c.set_width(Ix, pc::DEFAULT_WIDTH);
				Cols.properties = c.to_setting();
			});
			return;
		}
		let Name = self.name_now(Cx).round();
		let Held = self.name_fixed(Cx).is_none() && !Cx.global::<crate::settings::Settings>().name_column_fills;
		self.drag_room = (Name, if Held { 0. } else { self.spare_width(Cx) });
		let Cur = self.props_chosen(Cx).get(Ix).map_or(pc::DEFAULT_WIDTH, |c| c.width);
		self.props.drag = Some((Ix, f32::from(Ev.position.x), Cur));

	}

	pub(super) fn props_drag_move(&mut self, E: &DragMoveEvent<PropResize>, Cx: &mut Context<Self>) {

		let Some((Ix, Sx, Sw)) = self.props.drag else { return };
		if E.drag(Cx).0 != Cx.entity_id() {
			return;
		}
		let mut Widths: Vec<u16> = self.props_chosen(Cx).iter().map(|c| c.width).collect();
		if Widths.get(Ix).is_none() {
			return;
		}
		let (Name0, Spare0) = self.drag_room;
		let Sw = f32::from(Sw);
		let Most = (Sw + Spare0 + (Name0 - 180.).max(0.)).clamp(Sw.min(600.), 600.);
		let W = (Sw + crate::rtl::widened(Sx, f32::from(E.event.position.x), gpui::layout_rtl())).clamp(70., Most.max(70.)).round();
		Widths[Ix] = W as u16;
		let Past = (W - Sw - Spare0).max(0.);
		self.name_live = Some((Name0 - Past).max(180.).min(Name0).round());
		self.props.live = Some(Widths);
		self.props.save_gen += 1;
		let Generation = self.props.save_gen;
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
			let _ = This.update(Cx, |V, Cx| {
				if V.props.save_gen != Generation {
					return;
				}
				if Cx.global::<crate::settings::Settings>().name_column_fills {
					V.schedule_col_save(Cx);
				} else if let Some(N) = V.name_live.take() {
					V.update_cols(Cx, |c| c.name_width = N.round().clamp(120., 4000.) as u16);
				}
				if let Some(Widths) = V.props.live.take() {
					V.update_cols(Cx, move |Cols| {
						let mut c = ChosenColumns::from_setting(&Cols.properties);
						for (I, W) in Widths.iter().enumerate() {
							c.set_width(I, *W);
						}
						Cols.properties = c.to_setting();
					});
				}
			});
		})
		.detach();
		Cx.notify();

	}

	pub(super) fn props_row_ctx(&self, Cx: &App) -> Option<PropRowCtx> {

		let Vis = self.props_visible(Cx);
		if Vis.is_empty() {
			return None;
		}
		let Drawn = self.drawn_widths(Cx).props;
		Some(PropRowCtx {
			cols: Vis.into_iter().enumerate().map(|(N, (_, c))| (Arc::from(c.name.as_str()), Drawn.get(N).copied().unwrap_or(f32::from(c.width)))).collect(),
		})

	}

	pub(super) fn duration_cell(&self, Ei: u32, Width: f32, P: &Palette, Cx: &Context<Self>) -> AnyElement {

		let E = &self.entries[Ei as usize];
		let Text: Option<Arc<str>> = if E.is_dir() || E.is_cloud_placeholder() {
			None
		} else {
			self.path_of(Ei).and_then(|path| {
				let Guard = cache().lock();
				duration_clock(Guard.get(&path, E.size, E.modified_ms, "System.Media.Duration")?).map(Arc::from)
			})
		};
		div()
			.w(px(Width))
			.flex_shrink_0()
			.px_2()
			.flex()
			.text_color(P.text_secondary)
			.whitespace_nowrap()
			.overflow_hidden()
			.text_ellipsis()
			.children(Text.map(|T| Self::held_text(T.to_string(), Cx)))
			.into_any_element()

	}

	pub(super) fn props_cells(&self, Ctx: &PropRowCtx, Ei: u32, P: &Palette, Cx: &Context<Self>) -> Vec<AnyElement> {

		let E = &self.entries[Ei as usize];
		let FolderNote = Ctx.cols.iter().any(|(Name, _)| &**Name == wp::COMMENT || &**Name == wp::RATING);
		let FolderLink = E.link && Ctx.cols.iter().any(|(Name, _)| &**Name == wp::LINK_TARGET);
		let path = ((!E.is_dir() || FolderNote || FolderLink) && !E.is_cloud_placeholder()).then(|| self.path_of(Ei)).flatten();
		let Guard = path.as_ref().map(|_| cache().lock());
		Ctx.cols
			.iter()
			.map(|(Name, Width)| {
				let Text: Option<Arc<str>> = match (&path, &Guard) {
					(Some(path), Some(G)) => G.get(path, E.size, E.modified_ms, Name).and_then(|c| {
						if &**Name == wp::RATING {
							pc::rating_cell_stars(c).map(|S| Arc::from(pc::rating_stars_text(S)))
						} else {
							(!c.text.is_empty()).then(|| c.text.clone())
						}
					}),
					_ => None,
				};
				let Right = &**Name != wp::RATING && kind_of(Name) == PropKind::Number;
				div()
					.w(px(*Width))
					.flex_shrink_0()
					.px_2()
					.flex()
					.when(Right, |D| D.justify_end())
					.text_color(P.text_secondary)
					.whitespace_nowrap()
					.overflow_hidden()
					.text_ellipsis()
					.children(Text.map(|T| Self::held_text(T.to_string(), Cx)))
					.into_any_element()
			})
			.collect()

	}

	pub(super) fn props_after_rows(&mut self, Shown: Option<(usize, usize)>, On: bool, Cx: &mut Context<Self>) {

		if self.props_stale(Cx) {
			Cx.spawn(async move |This, Cx| {
				let _ = This.update(Cx, |V, Cx| V.props_prune(Cx));
			})
			.detach();
		}
		if !On {
			return;
		}
		let Some((First, Last)) = Shown else { return };
		let mut Names = self.props_chosen(Cx).names();
		if self.visible_cols(Cx).duration && !Names.iter().any(|N| &**N == "System.Media.Duration") {
			Names.push(Arc::from("System.Media.Duration"));
		}
		let Key = (First, Last, self.entries_gen, CACHE_VERSION.load(Ordering::Relaxed), visible_hash(&self.visible, First, Last));
		if self.props.plan_key == Some(Key) && self.props.plan_names == Names {
			return;
		}
		self.props.plan_key = Some(Key);
		self.props.plan_names = Names.clone();
		self.ensure_pump(Cx);
		self.props_ensure_catalog(&Names, Cx);
		let Wanted: Vec<wp::QueueJob> = {
			let Guard = cache().lock();
			let Waiting = backoff().lock();
			let Now = Instant::now();
			let CommentWanted = Names.iter().any(|N| &**N == wp::COMMENT || &**N == wp::RATING);
			let LinkWanted = Names.iter().any(|N| &**N == wp::LINK_TARGET);
			let Done = |Vi: usize| -> bool {
				let Some(&Ei) = self.visible.get(Vi) else { return true };
				let E = &self.entries[Ei as usize];
				let FolderRead = (CommentWanted && E.attrs & (fw_core::attrs::READONLY | fw_core::attrs::SYSTEM) != 0)
					|| (LinkWanted && E.link);
				if E.is_cloud_placeholder() || (E.is_dir() && !FolderRead) {
					return true;
				}
				match self.path_of(Ei) {
					Some(path) => Guard.has_all(&path, E.size, E.modified_ms, &Names) || Waiting.is_waiting(&path, E.size, E.modified_ms, Now),
					None => true,
				}
			};
			pc::plan(First..Last + 1, 30usize, self.visible.len(), Done, 150usize)
				.into_iter()
				.filter_map(|Vi| {
					let Ei = *self.visible.get(Vi)?;
					let E = &self.entries[Ei as usize];
					Some(wp::QueueJob { path: self.path_of(Ei)?, size: E.size, modified_ms: E.modified_ms })
				})
				.collect()
		};
		if Wanted.is_empty() && self.props.queue.is_none() {
			return;
		}
		let Some(Tx) = self.props.tx.clone() else { return };
		let Queue = self.props.queue.get_or_insert_with(|| {
			let Src: Arc<dyn wp::PropSource> = Arc::new(wp::SystemSource::new(READ_LIMIT));
			wp::ReadQueue::new(Src, move |D: wp::Done| {
				let Cells: Vec<(Arc<str>, PropCell)> = match D.result {
					Ok(c) => D.names.iter().cloned().zip(c).collect(),
					Err(wp::ReadFail::Timeout) => {
						backoff().lock().note(D.job.path, D.job.size, D.job.modified_ms, Instant::now());
						CACHE_VERSION.fetch_add(1, Ordering::Relaxed);
						let _ = Tx.unbounded_send(Ev::Changed);
						return;
					}
					Err(_) => D.names.iter().map(|N| (N.clone(), PropCell::empty())).collect(),
				};
				cache().lock().put(D.job.path, D.job.size, D.job.modified_ms, Cells);
				CACHE_VERSION.fetch_add(1, Ordering::Relaxed);
				let _ = Tx.unbounded_send(Ev::Changed);
			})
		});
		Queue.replace(Arc::from(Names), Wanted);

	}

	fn props_ensure_catalog(&mut self, Names: &[Arc<str>], Cx: &mut Context<Self>) {

		let Missing: Vec<Arc<str>> = Names
			.iter()
			.filter(|N| !catalog().lock().contains_key(&***N) && self.props.catalog_asked.insert(N.to_string()))
			.cloned()
			.collect();
		if Missing.is_empty() {
			return;
		}
		Cx.spawn(async move |This, Cx| {
			let Ask = Missing.clone();
			let Infos = Cx.background_executor().spawn(async move { wp::describe(&Ask) }).await;
			for (N, Info) in Missing.iter().zip(Infos) {
				if let Some(Info) = Info {
					catalog().lock().insert(N.to_string(), Info);
				}
			}
			let _ = This.update(Cx, |_, Cx| Cx.notify());
		})
		.detach();

	}

	fn ensure_pump(&mut self, Cx: &mut Context<Self>) {

		if self.props.pump.is_some() {
			return;
		}
		let (Tx, mut Rx) = mpsc::unbounded::<Ev>();
		self.props.tx = Some(Tx);
		self.props.pump = Some(Cx.spawn(async move |This, Cx| {
			while let Some(First) = Rx.next().await {
				Cx.background_executor().timer(std::time::Duration::from_millis(30)).await;
				let mut Evs = vec![First];
				while let Ok(E) = Rx.try_recv() {
					Evs.push(E);
				}
				if This.update(Cx, |V, Cx| V.props_events(Evs, Cx)).is_err() {
					break;
				}
			}
		}));

	}

	fn props_events(&mut self, Evs: Vec<Ev>, Cx: &mut Context<Self>) {

		for Ev in Evs {
			match Ev {
				Ev::Changed | Ev::Progress => {}
				Ev::JobEnd(Id, Out) => self.props_job_end(Id, Out, Cx),
			}
		}
		Cx.notify();

	}

	fn props_header_click(&mut self, Name: &Arc<str>, Cx: &mut Context<Self>) {

		if self.loading || !self.props_applicable() {
			return;
		}
		let Dir = match &self.props.sort {
			Some(S) if S.name == *Name => S.dir.flip(),
			_ => SortDir::Asc,
		};
		self.props.sort = Some(PropSort { name: Name.clone(), dir: Dir, by_column: true });
		let SortSpec { dirs_first: DirsFirst, files_first: FilesFirst, .. } = super::folders_follow(SortSpec { dir: Dir, ..self.sort }, Cx.global());
		self.sort = SortSpec { dirs_first: DirsFirst, files_first: FilesFirst, ..self.sort };
		self.props_start_job(Purpose::Sort, Cx);
		self.remember_layout(Cx);
		Cx.notify();

	}

	pub(crate) fn props_sort_by(&mut self, Name: Arc<str>, Cx: &mut Context<Self>) {

		if self.loading || !self.props_local() {
			return;
		}
		self.props.sort = Some(PropSort { name: Name, dir: self.sort.dir, by_column: false });
		self.props_start_job(Purpose::Sort, Cx);
		self.remember_layout(Cx);
		Cx.notify();

	}

	fn menu_properties(&self, Cx: &App) -> Vec<String> {

		if !self.props_local() {
			return Vec::new();
		}
		let Kind = pc::dominant_category(self.entries.iter().take(5000).map(|E| if E.is_dir() { None } else { E.name.rsplit_once('.').map(|(_, X)| X) }));
		let mut Names: Vec<String> = Kind.map(|K| pc::common_of(K).iter().map(|S| S.to_string()).collect()).unwrap_or_default();
		for Col in ChosenColumns::from_setting(&self.col_prefs(Cx).properties).iter() {
			if !Names.contains(&Col.name) {
				Names.push(Col.name.clone());
			}
		}
		Names

	}

	pub(crate) fn property_sort_items(&self, Me: &WeakEntity<FolderView>, Cx: &App) -> (Vec<Item>, bool) {

		let Sorting = self.props.sort.is_some();
		if !self.props_local() {
			return (Vec::new(), Sorting);
		}
		let Names = self.menu_properties(Cx);
		if Names.is_empty() {
			return (Vec::new(), Sorting);
		}
		let mut Items = vec![Item::Separator];
		for N in Names {
			let Name: Arc<str> = Arc::from(N.as_str());
			let On = self.props.sort.as_ref().is_some_and(|S| S.name == Name);
			let Me = Me.clone();
			Items.push(
				Item::action(label_of(&N), MenuIcon::None, move |_, Cx| {
					let _ = Me.update(Cx, |V, Cx| V.props_sort_by(Name.clone(), Cx));
				})
				.checked(On),
			);
		}
		(Items, Sorting)

	}

	pub(crate) fn props_group_by(&mut self, Name: Arc<str>, Cx: &mut Context<Self>) {

		if self.loading || !self.props_local() {
			return;
		}
		self.props.group = Some(PropGroup { name: Name, keys: None, carry: None });
		self.props_start_job(Purpose::Group, Cx);
		self.remember_layout(Cx);
		Cx.notify();

	}

	fn props_start_job(&mut self, Purpose: Purpose, Cx: &mut Context<Self>) {

		let (Name, Dir) = match Purpose {
			Purpose::Sort => match &self.props.sort {
				Some(S) => (S.name.clone(), S.dir),
				None => return,
			},
			Purpose::Group => match &self.props.group {
				Some(G) => (G.name.clone(), self.sort.dir),
				None => return,
			},
		};
		let Slot = if Purpose == Purpose::Sort { &mut self.props.sort_job } else { &mut self.props.group_job };
		if let Some(Old) = Slot.take() {
			Old.cancel.store(true, Ordering::Relaxed);
		}
		let Some(Base) = self.location().path().map(|P| P.to_path_buf()) else { return };
		self.ensure_pump(Cx);
		let Some(Tx) = self.props.tx.clone() else { return };
		self.props.next_job += 1;
		let Handle = JobHandle {
			id: self.props.next_job,
			cancel: Arc::new(AtomicBool::new(false)),
			done: Arc::new(AtomicUsize::new(0)),
			total: Arc::new(AtomicUsize::new(usize::MAX)),
			entries_gen: self.entries_gen,
		};
		let Job = JobInput {
			id: Handle.id,
			purpose: Purpose,
			base: Base,
			entries: self.entries.clone(),
			name: Name.clone(),
			kind: kind_of(&Name),
			spec: SortSpec { dir: Dir, ..self.sort },
			cancel: Handle.cancel.clone(),
			done: Handle.done.clone(),
			total: Handle.total.clone(),
		};
		let Spawned = std::thread::Builder::new().name("fw-propjob".into()).spawn(move || run_job(Job, Tx));
		if Spawned.is_err() {
			return;
		}
		match Purpose {
			Purpose::Sort => self.props.sort_job = Some(Handle),
			Purpose::Group => self.props.group_job = Some(Handle),
		}

	}

	fn props_job_end(&mut self, Id: u64, Out: JobOutcome, Cx: &mut Context<Self>) {

		let IsSort = self.props.sort_job.as_ref().is_some_and(|J| J.id == Id);
		let IsGroup = self.props.group_job.as_ref().is_some_and(|J| J.id == Id);
		if !IsSort && !IsGroup {
			return;
		}
		let Handle = if IsSort { self.props.sort_job.take() } else { self.props.group_job.take() };
		let Some(Handle) = Handle else { return };
		match Out {
			JobOutcome::Cancelled => {}
			JobOutcome::Stalled => {
				if IsSort {
					self.props.sort = None;
				} else {
					self.props.group = None;
				}
				self.props.notice = Some((t!("Bir özellik işleyicisi yanıt vermedi, sıralama yapılamadı").into(), Instant::now()));
				self.props_notice_timer(Cx);
			}
			JobOutcome::Sorted(Order) => {
				if Handle.entries_gen != self.entries_gen || Order.len() != self.entries.len() {
					self.props_start_job(Purpose::Sort, Cx);
				} else if let Some(S) = self.props.sort.as_ref() {
					self.sort = spec_of_property_sort(self.sort, S.dir);
					self.sorted_cache = Some((self.sort, self.entries_gen, Order));
					self.rebuild_visible();
					self.remember_layout(Cx);
				}
			}
			JobOutcome::Grouped(Keys) => {
				if Handle.entries_gen != self.entries_gen || Keys.len() != self.entries.len() {
					self.props_start_job(Purpose::Group, Cx);
				} else if let Some(G) = self.props.group.as_mut() {
					let First = G.keys.is_none() && G.carry.is_none();
					G.keys = Some((self.entries_gen, Keys));
					G.carry = None;
					self.group = GroupBy::Property;
					if First {
						self.collapsed.clear();
					}
					self.rebuild_visible();
					self.remember_layout(Cx);
				}
			}
		}
		Cx.notify();

	}

	fn props_notice_timer(&mut self, Cx: &mut Context<Self>) {
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_secs(8u64 + 1)).await;
			let _ = This.update(Cx, |_, Cx| Cx.notify());
		})
		.detach();
	}

	pub(super) fn props_group_key(&self, I: u32) -> (u32, String) {

		let none = || (u32::MAX, pc::UNSPECIFIED.to_string());
		match &self.props.group {
			Some(PropGroup { keys: Some((Generation, Keys)), .. }) if *Generation == self.entries_gen => {
				Keys.get(I as usize).cloned().unwrap_or_else(none)
			}
			Some(PropGroup { carry: Some((Old, ByName)), .. }) => {
				self.entries.get(I as usize).and_then(|E| ByName.get(&E.name)).and_then(|&K| Old.get(K as usize)).cloned().unwrap_or_else(none)
			}
			_ => none(),
		}

	}

	pub(super) fn props_before_swap(&mut self) {

		let Some(G) = self.props.group.as_mut() else { return };
		if let Some((Generation, Keys)) = &G.keys
			&& *Generation == self.entries_gen
			&& Keys.len() == self.entries.len()
		{
			let ByName = self.entries.iter().enumerate().map(|(I, E)| (E.name.clone(), I as u32)).collect();
			G.carry = Some((Keys.clone(), ByName));
		}

	}

	pub(super) fn props_entries_changed(&mut self, Cx: &mut Context<Self>) {

		let Offered: Vec<Arc<str>> = self.menu_properties(Cx).iter().map(|N| Arc::from(N.as_str())).collect();
		self.props_ensure_catalog(&Offered, Cx);
		if self.props.sort.is_none() && self.props.group.is_none() {
			return;
		}
		let Now = Instant::now();
		let Wait = self.props.last_refresh.map_or(std::time::Duration::ZERO, |T| REFRESH_GAP.saturating_sub(Now.duration_since(T)));
		if Wait.is_zero() {
			self.props.last_refresh = Some(Now);
			self.props_refresh_now(Cx);
			return;
		}
		if self.props.refresh_pending {
			return;
		}
		self.props.refresh_pending = true;
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Wait).await;
			let _ = This.update(Cx, |V, Cx| {
				V.props.refresh_pending = false;
				V.props.last_refresh = Some(Instant::now());
				V.props_refresh_now(Cx);
			});
		})
		.detach();

	}

	fn props_refresh_now(&mut self, Cx: &mut Context<Self>) {

		if self.props.sort.is_some() {
			self.props_start_job(Purpose::Sort, Cx);
		}
		if self.props.group.is_some() {
			self.props_start_job(Purpose::Group, Cx);
		}

	}

	pub(super) fn props_reset(&mut self) {

		for J in [self.props.sort_job.take(), self.props.group_job.take()].into_iter().flatten() {
			J.cancel.store(true, Ordering::Relaxed);
		}
		if let Some(Q) = &self.props.queue {
			Q.clear();
		}
		self.props.sort = None;
		self.props.group = None;
		self.props.plan_key = None;
		self.props.notice = None;
		if self.group == GroupBy::Property {
			self.group = GroupBy::None;
		}

	}

	pub(super) fn props_drop_sort(&mut self) {
		if self.props.sort.take().is_some() {
			if let Some(J) = self.props.sort_job.take() {
				J.cancel.store(true, Ordering::Relaxed);
			}
			self.sorted_cache = None;
		}
	}

	pub(super) fn props_drop_group(&mut self) {

		self.props.group = None;
		if let Some(J) = self.props.group_job.take() {
			J.cancel.store(true, Ordering::Relaxed);
		}

	}

	pub(super) fn props_sort_spec_changed(&mut self, Spec: SortSpec, Cx: &mut Context<Self>) -> bool {

		let Some(S) = self.props.sort.as_mut() else { return false };
		if !follows_property_sort(Spec, self.sort) {
			return false;
		}
		S.dir = Spec.dir;
		self.sort = Spec;
		self.sorted_cache = None;
		self.props_start_job(Purpose::Sort, Cx);
		self.remember_layout(Cx);
		true

	}

	pub(super) fn props_sort_again(&mut self, Cx: &mut Context<Self>) -> bool {

		if self.props.sort.is_none() {
			return false;
		}
		self.props_start_job(Purpose::Sort, Cx);
		true

	}

	pub(super) fn props_fixed_sort(&self, Key: SortKey) -> SortSpec {

		let Dir = match Key {
			SortKey::Modified | SortKey::Created | SortKey::Size => SortDir::Desc,
			_ => SortDir::Asc,
		};
		SortSpec { key: Key, dir: Dir, ..self.sort }

	}

	fn props_stale(&self, Cx: &App) -> bool {

		if self.props.sort.is_none() && self.props.group.is_none() {
			return false;
		}
		let Chosen = self.props_chosen(Cx);
		let ColumnSort = self.props.sort.as_ref().filter(|S| S.by_column && self.view_mode == ViewMode::Details).map(|S| &*S.name);
		prune_needed(ColumnSort, None, |N| Chosen.contains(N))

	}

	fn props_prune(&mut self, Cx: &mut Context<Self>) {

		if !self.props_stale(Cx) {
			return;
		}
		let Chosen = self.props_chosen(Cx);
		if self.props.sort.as_ref().is_some_and(|S| S.by_column && self.view_mode == ViewMode::Details && !Chosen.contains(&S.name)) {
			self.props_drop_sort();
		}
		self.rebuild_visible();
		Cx.notify();

	}

	pub(crate) fn prop_status(&self) -> Option<String> {

		if let Some(J) = self.props.sort_job.as_ref().or(self.props.group_job.as_ref()) {
			let Total = J.total.load(Ordering::Relaxed);
			return Some(if Total == usize::MAX {
				t!("Özellikler okunuyor…").to_string()
			} else {
				format!("{} {} / {}", t!("Özellikler okunuyor…"), J.done.load(Ordering::Relaxed).min(Total), Total)
			});
		}
		self.props.notice.as_ref().filter(|(_, At)| At.elapsed().as_secs() < 8u64).map(|(M, _)| M.to_string())

	}

	pub(super) fn show_header_menu(&mut self, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		let c = self.col_prefs(Cx).clone();
		let Me = Cx.entity().downgrade();
		let Fixed = |Label: &str, On: bool, Set: fn(&mut crate::settings::ColumnPrefs)| {
			let Me = Me.clone();
			Item::action(Label.to_string(), MenuIcon::None, move |_, Cx| {
				let _ = Me.update(Cx, |V, Cx| V.update_cols(Cx, Set));
			})
			.checked(On)
		};
		let mut Items = vec![
			Fixed(t!("Değiştirme tarihi"), c.modified, |c| c.modified = !c.modified),
			Fixed(t!("Oluşturma tarihi"), c.created, |c| c.created = !c.created),
			Fixed(t!("Tür"), c.kind, |c| c.kind = !c.kind),
			Fixed(t!("Boyut"), c.size, |c| c.size = !c.size),
			Fixed(t!("Süre"), c.duration, |c| c.duration = !c.duration),
		];
		let Chosen = self.props_chosen(Cx);
		if !Chosen.is_empty() {
			Items.push(Item::Separator);
			for Col in Chosen.iter() {
				let (Name, Me) = (Col.name.clone(), Me.clone());
				Items.push(
					Item::action(label_of(&Col.name), MenuIcon::None, move |_, Cx| {
						let Name = Name.clone();
						let _ = Me.update(Cx, |V, Cx| {
							V.update_cols(Cx, move |Cols| {
								let mut c = ChosenColumns::from_setting(&Cols.properties);
								c.toggle(&Name, pc::DEFAULT_WIDTH);
								Cols.properties = c.to_setting();
							})
						});
					})
					.checked(true),
				);
			}
		}
		Items.push(Item::Separator);
		let Fit = Me.clone();
		Items.push(Item::action(t!("Tüm sütunları sığdır"), MenuIcon::Lucide(L::MoveHorizontal), move |Window, Cx| {
			let _ = Fit.update(Cx, |V, Cx| V.fit_all_cols(Window, Cx));
		}));
		if self.props_local() {
			let ChooserFor = Me.clone();
			Items.push(Item::action(t!("Diğer sütunlar…"), MenuIcon::Lucide(L::Columns3), move |Window, Cx| {
				let Me = ChooserFor.clone();
				Window.defer(Cx, move |Window, Cx| crate::prop_chooser::open_for(Some(Me), Window, Cx))
			}));
		}
		fluent_menu::show(Menu { quick: Vec::new(), items: Items }, Pos, Window, Cx);

	}

	pub(crate) fn property_group_items(&self, Me: &WeakEntity<FolderView>, Cx: &App) -> Vec<Item> {

		let Names = self.menu_properties(Cx);
		if Names.is_empty() {
			return Vec::new();
		}
		let mut Items = vec![Item::Separator];
		for N in &Names {
			let Name: Arc<str> = Arc::from(N.as_str());
			let On = self.group == GroupBy::Property && self.props.group.as_ref().is_some_and(|G| G.name == Name);
			let Me = Me.clone();
			Items.push(
				Item::action(label_of(N), MenuIcon::None, move |_, Cx| {
					let _ = Me.update(Cx, |V, Cx| V.props_group_by(Name.clone(), Cx));
				})
				.checked(On),
			);
		}
		Items

	}
}

pub(super) struct PropRowCtx {
	cols: Vec<(Arc<str>, f32)>,
}

struct JobInput {
	id: u64,
	purpose: Purpose,
	base: PathBuf,
	entries: Arc<Vec<Entry>>,
	name: Arc<str>,
	kind: PropKind,
	spec: SortSpec,
	cancel: Arc<AtomicBool>,
	done: Arc<AtomicUsize>,
	total: Arc<AtomicUsize>,
}

struct Progress {
	cancel: Arc<AtomicBool>,
	done: Arc<AtomicUsize>,
	total: Arc<AtomicUsize>,
}

fn gather(
	Entries: &[Entry],
	Base: &Path,
	Name: &Arc<str>,
	Src: &dyn wp::PropSource,
	Cache: &Mutex<PropCache>,
	progress: &Progress,
	Ping: &dyn Fn(),
) -> (Vec<PropCell>, wp::BatchEnd) {

	let Names = [Name.clone()];
	let mut Cells: Vec<PropCell> = Vec::with_capacity(Entries.len());
	let mut Todo: Vec<usize> = Vec::new();
	for (Ci, Chunk) in Entries.chunks(2048).enumerate() {
		let Guard = Cache.lock();
		for (K, E) in Chunk.iter().enumerate() {
			let FolderRead = ((&**Name == wp::COMMENT || &**Name == wp::RATING) && E.attrs & (fw_core::attrs::READONLY | fw_core::attrs::SYSTEM) != 0)
				|| (&**Name == wp::LINK_TARGET && E.link);
			if E.is_cloud_placeholder() || (E.is_dir() && !FolderRead) {
				Cells.push(PropCell::empty());
				continue;
			}
			match Guard.get(&Base.join(&*E.name), E.size, E.modified_ms, Name) {
				Some(c) => Cells.push(c.clone()),
				None => {
					Cells.push(PropCell::empty());
					Todo.push(Ci * 2048 + K);
				}
			}
		}
	}
	progress.total.store(Todo.len(), Ordering::Relaxed);
	Ping();
	let mut LastPing = Instant::now();
	let Jobs = Todo.iter().map(|&I| (I, Base.join(&*Entries[I].name)));
	let End = wp::read_batch(Src, Jobs, &Names, &progress.cancel, |I, R| {
		let E = &Entries[I];
		let path = Base.join(&*E.name);
		match R {
			Ok(c) => {
				let Cell = c.into_iter().next().unwrap_or_else(PropCell::empty);
				Cache.lock().put(path, E.size, E.modified_ms, vec![(Name.clone(), Cell.clone())]);
				Cells[I] = Cell;
			}
			Err(wp::ReadFail::Timeout) => backoff().lock().note(path, E.size, E.modified_ms, Instant::now()),
			Err(_) => Cache.lock().put(path, E.size, E.modified_ms, vec![(Name.clone(), PropCell::empty())]),
		}
		progress.done.fetch_add(1, Ordering::Relaxed);
		if LastPing.elapsed() >= std::time::Duration::from_millis(250) {
			LastPing = Instant::now();
			Ping();
		}
	});
	CACHE_VERSION.fetch_add(1, Ordering::Relaxed);
	(Cells, End)

}

fn run_job(Job: JobInput, Tx: mpsc::UnboundedSender<Ev>) {

	let JobInput { id: Id, purpose: Purpose, base: Base, entries: Entries, name: Name, kind: Kind, spec: Spec, cancel: Cancel, done: Done, total: Total } = Job;
	let Src = wp::SystemSource::new(READ_LIMIT);
	let progress = Progress { cancel: Cancel, done: Done, total: Total };
	let (Cells, End) = gather(&Entries, &Base, &Name, &Src, cache(), &progress, &|| {
		let _ = Tx.unbounded_send(Ev::Progress);
	});
	let Out = match End {
		wp::BatchEnd::Cancelled => JobOutcome::Cancelled,
		wp::BatchEnd::Stalled => JobOutcome::Stalled,
		wp::BatchEnd::Finished => match Purpose {
			Purpose::Sort => {
				let Values: Vec<PropValue> = Cells.into_iter().map(|c| c.value).collect();
				JobOutcome::Sorted(Arc::new(pc::sort_order(&Entries, &Values, &Spec)))
			}
			Purpose::Group => {
				let Month = |M: u32| crate::i18n::t(MONTHS[(M as usize).saturating_sub(1).min(11)]).to_string();
				JobOutcome::Grouped(Arc::new(pc::group_keys(&Cells, Kind, &Month)))
			}
		},
	};
	let _ = Tx.unbounded_send(Ev::JobEnd(Id, Out));

}

fn prune_needed(Sort: Option<&str>, Group: Option<&str>, IsChosen: impl Fn(&str) -> bool) -> bool {
	Sort.is_some_and(|N| !IsChosen(N)) || Group.is_some_and(|N| !IsChosen(N))
}

fn visible_hash(Visible: &[u32], First: usize, Last: usize) -> u64 {

	let mut H = std::collections::hash_map::DefaultHasher::new();
	let End = Last.saturating_add(1).min(Visible.len());
	Visible.get(First.min(End)..End).unwrap_or(&[]).hash(&mut H);
	H.finish()

}

fn duration_clock(Cell: &PropCell) -> Option<String> {
	match &Cell.value {
		PropValue::Int(Ticks) if *Ticks > 0 => {
			let Secs = fw_core::format::duration_secs_from_100ns(*Ticks as u64)?;
			Some(fw_core::format::duration(Secs))
		}
		_ => None,
	}
}

fn spec_of_property_sort(Sort: SortSpec, Dir: SortDir) -> SortSpec {
	SortSpec { dir: Dir, ..Sort }
}

fn follows_property_sort(Spec: SortSpec, Current: SortSpec) -> bool {
	Spec != Current && Spec.key == Current.key
}

pub(super) fn plain_local_path(P: &Path) -> bool {
	!crate::archive_view::is_browsable_path(P) && !fw_win::ftp::is_remote(P) && !fw_win::localized::is_network(P)
}

#[cfg(test)]
mod tests {
	use std::path::{Path, PathBuf};
	use std::sync::Arc;
	use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
	use std::time::Instant;

	use fw_core::propcols::{PropCell, PropValue};
	use fw_core::{SortDir, SortKey, SortSpec};

	use super::{
		BACKOFF_CAP, Backoff, JobHandle, PropState, duration_clock, follows_property_sort, plain_local_path,
		prune_needed, spec_of_property_sort, visible_hash,
	};
	#[cfg(windows)]
	use {
		std::time::Duration,
		parking_lot::Mutex,
		fw_core::propcols::PropCache,
		fw_core::{Entry, EntryKind},
		fw_win::propcols::{FakeSource, ReadFail},
		super::{Progress, RETRY_AFTER, backoff, gather, pc, wp},
	};
	use crate::folder_view::GroupBy;

	#[cfg(windows)]
	fn files(N: usize) -> Vec<Entry> {
		(0..N).map(|I| Entry::new(&format!("f{I}"), EntryKind::File, 10, 5, 5, 0)).collect()
	}

	#[cfg(windows)]
	fn progress() -> Progress {
		Progress { cancel: Arc::new(AtomicBool::new(false)), done: Arc::new(AtomicUsize::new(0)), total: Arc::new(AtomicUsize::new(usize::MAX)) }
	}

	#[cfg(windows)]
	fn index_of(P: &Path) -> i64 {
		P.file_name().unwrap().to_string_lossy()[1..].parse().unwrap()
	}

	#[cfg(windows)]
	#[test]
	fn a_job_keeps_every_value_it_read_although_the_shared_cache_drops_entries() {

		let Cache = Mutex::new(PropCache::with_cap(8));
		let Entries = files(40);
		let Src = FakeSource::new(|P, _| Ok(vec![PropCell::new("v", PropValue::Int(index_of(P)))]));
		let Name: Arc<str> = Arc::from("System.Media.Duration");
		let (Cells, End) = gather(&Entries, Path::new("C:/fw-prop-gather-test-a"), &Name, &Src, &Cache, &progress(), &|| {});
		assert_eq!(End, wp::BatchEnd::Finished);
		assert!(Cache.lock().len() <= 8, "the cache really did drop entries");
		let Got: Vec<PropValue> = Cells.into_iter().map(|c| c.value).collect();
		assert_eq!(Got, (0..40).map(PropValue::Int).collect::<Vec<_>>(), "no value turned into none on the way");
		let Order = pc::sort_order(&Entries, &Got, &SortSpec { dir: SortDir::Desc, ..SortSpec::default() });
		assert_eq!(Order.first(), Some(&39));
		assert_eq!(Order.last(), Some(&0));

	}

	#[cfg(windows)]
	#[test]
	fn a_value_already_in_the_cache_is_used_and_not_read_again() {

		let Cache = Mutex::new(PropCache::with_cap(100));
		let Entries = files(6);
		let Name: Arc<str> = Arc::from("System.Media.Duration");
		let Base = Path::new("C:/fw-prop-gather-test-b");
		Cache.lock().put(Base.join("f2"), 10, 5, vec![(Name.clone(), PropCell::new("cached", PropValue::Int(99)))]);
		let Src = FakeSource::new(|P, _| Ok(vec![PropCell::new("v", PropValue::Int(index_of(P)))]));
		let P = progress();
		let (Cells, _) = gather(&Entries, Base, &Name, &Src, &Cache, &P, &|| {});
		assert_eq!(Src.calls.load(Ordering::SeqCst), 5);
		assert_eq!(P.total.load(Ordering::Relaxed), 5);
		assert_eq!(Cells[2].value, PropValue::Int(99));
		assert_eq!(Cells[3].value, PropValue::Int(3));

	}

	#[cfg(windows)]
	#[test]
	fn a_file_that_ran_out_of_time_has_no_value_but_is_not_stored_as_having_none() {

		let Cache = Mutex::new(PropCache::with_cap(100));
		let Entries = files(5);
		let Name: Arc<str> = Arc::from("System.Media.Duration");
		let Base = Path::new("C:/fw-prop-gather-test-c");
		let Src = FakeSource::new(|P, _| if index_of(P) == 2 { Err(ReadFail::Timeout) } else { Ok(vec![PropCell::new("v", PropValue::Int(index_of(P)))]) });
		let (Cells, End) = gather(&Entries, Base, &Name, &Src, &Cache, &progress(), &|| {});
		assert_eq!(End, wp::BatchEnd::Finished);
		assert!(Cells[2].value.is_empty());
		assert!(Cache.lock().get(&Base.join("f2"), 10, 5, &Name).is_none(), "a slow answer is not a stored no-value");
		assert!(Cache.lock().get(&Base.join("f3"), 10, 5, &Name).is_some());
		let Now = Instant::now();
		assert!(backoff().lock().is_waiting(&Base.join("f2"), 10, 5, Now), "it is not asked again at once");
		assert!(!backoff().lock().is_waiting(&Base.join("f2"), 10, 5, Now + RETRY_AFTER + Duration::from_secs(1)), "but after a while");
		assert!(!backoff().lock().is_waiting(&Base.join("f2"), 11, 5, Now), "a changed file is a new file");
		assert!(!backoff().lock().is_waiting(&Base.join("f3"), 10, 5, Now));

	}

	#[cfg(windows)]
	#[test]
	fn a_job_stops_when_it_is_cancelled() {

		let Cache = Mutex::new(PropCache::with_cap(100));
		let Entries = files(50);
		let Name: Arc<str> = Arc::from("System.Media.Duration");
		let P = progress();
		let Cancel = P.cancel.clone();
		let Src = FakeSource::new(move |F, _| {
			if index_of(F) == 3 {
				Cancel.store(true, Ordering::Relaxed);
			}
			Ok(vec![PropCell::new("v", PropValue::Int(1))])
		});
		let (_, End) = gather(&Entries, Path::new("C:/fw-prop-gather-test-d"), &Name, &Src, &Cache, &P, &|| {});
		assert_eq!(End, wp::BatchEnd::Cancelled);
		assert_eq!(Src.calls.load(Ordering::SeqCst), 4, "nothing was read after the cancel");

	}

	#[test]
	fn a_sort_by_a_column_that_is_chosen_but_does_not_fit_the_pane_is_not_dropped() {

		let Chosen = |N: &str| N == "System.Media.Duration";
		assert!(!prune_needed(Some("System.Media.Duration"), None, Chosen));
		assert!(!prune_needed(Some("System.Media.Duration"), Some("System.Media.Duration"), Chosen));
		assert!(!prune_needed(None, None, Chosen));
		assert!(prune_needed(Some("System.Music.Artist"), None, Chosen));
		assert!(prune_needed(Some("System.Media.Duration"), Some("System.Music.Artist"), Chosen));
		assert!(prune_needed(Some("System.Media.Duration"), None, |_| false));

	}

	#[test]
	fn other_files_on_the_same_rows_change_the_plan_key() {

		let A: Vec<u32> = (0..100).collect();
		let mut B = A.clone();
		B.reverse();
		assert_eq!(visible_hash(&A, 0, 40), visible_hash(&A, 0, 40));
		assert_ne!(visible_hash(&A, 0, 40), visible_hash(&B, 0, 40));
		let mut c = A.clone();
		c[90] = 5000;
		assert_eq!(visible_hash(&A, 0, 40), visible_hash(&c, 0, 40));
		let _ = visible_hash(&A, 95, 200);
		let _ = visible_hash(&A, 300, 400);
		let _ = visible_hash(&[], 0, 10);

	}

	#[test]
	fn closing_the_view_cancels_its_background_reads() {

		let Handle = |Id: u64, Flag: &Arc<AtomicBool>| JobHandle {
			id: Id,
			cancel: Flag.clone(),
			done: Arc::new(AtomicUsize::new(0)),
			total: Arc::new(AtomicUsize::new(0)),
			entries_gen: 0,
		};
		let (SortFlag, GroupFlag) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
		let mut St = PropState::default();
		St.sort_job = Some(Handle(1, &SortFlag));
		St.group_job = Some(Handle(2, &GroupFlag));
		assert!(!SortFlag.load(Ordering::Relaxed));
		drop(St);
		assert!(SortFlag.load(Ordering::Relaxed) && GroupFlag.load(Ordering::Relaxed));

	}

	#[test]
	fn the_sort_menu_follows_the_direction_of_the_property_sort() {

		let Fixed = SortSpec { key: SortKey::Name, dir: SortDir::Asc, ..SortSpec::default() };
		let InForce = spec_of_property_sort(Fixed, SortDir::Desc);
		assert_eq!(InForce.dir, SortDir::Desc);
		assert_eq!(InForce.key, SortKey::Name);
		let menu = |Dir: SortDir| SortSpec { dir: Dir, ..InForce };
		assert!(follows_property_sort(menu(SortDir::Asc), InForce), "ascending sorts the property ascending");
		assert!(!follows_property_sort(menu(SortDir::Desc), InForce), "the chosen item ends the property sort");
		assert!(!follows_property_sort(SortSpec { key: SortKey::Size, ..InForce }, InForce));

	}

	#[test]
	fn only_plain_local_folders_get_property_columns() {

		assert!(!plain_local_path(Path::new(r"\\server\share\music")));
		assert!(!plain_local_path(Path::new(r"\\?\UNC\server\share\music")));
		assert!(plain_local_path(&std::env::temp_dir()));

	}

	#[test]
	fn a_backoff_does_not_grow_without_end() {

		let mut B = Backoff::default();
		let Now = Instant::now();
		for I in 0..BACKOFF_CAP + 10 {
			B.note(PathBuf::from(format!("f{I}")), 1, 1, Now);
		}
		assert!(B.files.len() <= BACKOFF_CAP);
		assert!(B.is_waiting(Path::new(&format!("f{}", BACKOFF_CAP + 9)), 1, 1, Now));

	}

	#[test]
	fn the_chosen_properties_are_in_the_settings_file_only_when_there_are_some() {

		let mut S = crate::settings::Settings::default();
		let ColumnsHasKey = |S: &crate::settings::Settings| {
			let Table = toml::Table::try_from(S).unwrap();
			Table["columns"].as_table().unwrap().contains_key("properties")
		};
		assert!(!ColumnsHasKey(&S), "with none chosen the file is as it was before");
		S.columns.properties = vec!["System.Media.Duration:140".into(), "System.Music.Artist:130".into()];
		assert!(ColumnsHasKey(&S));
		let Text = toml::to_string_pretty(&S).unwrap();
		let Back = crate::settings::Settings::parse_lenient_pub(&Text).unwrap();
		assert_eq!(Back.columns.properties, S.columns.properties);
		let Old = crate::settings::Settings::parse_lenient_pub("[columns]\nsize = false\n").unwrap();
		assert!(Old.columns.properties.is_empty() && !Old.columns.size);

	}

	#[test]
	fn duration_column_formats_a_player_clock_and_blanks_unknown_values() {

		let Cell = |Value: PropValue| PropCell { text: Arc::from(""), value: Value };
		assert_eq!(duration_clock(&Cell(PropValue::Int(3 * 10_000_000))).as_deref(), Some("0:03"));
		assert_eq!(duration_clock(&Cell(PropValue::Int(65 * 10_000_000))).as_deref(), Some("1:05"));
		assert_eq!(duration_clock(&Cell(PropValue::Int(3_723 * 10_000_000))).as_deref(), Some("1:02:03"));
		assert_eq!(duration_clock(&Cell(PropValue::Int(1))).as_deref(), Some("0:01"));
		assert_eq!(duration_clock(&Cell(PropValue::Int(0))), None);
		assert_eq!(duration_clock(&Cell(PropValue::Int(-5))), None);
		assert_eq!(duration_clock(&Cell(PropValue::Text("not a duration".into()))), None);
		assert_eq!(duration_clock(&Cell(PropValue::Empty)), None);

	}

	#[test]
	fn a_property_group_keeps_the_legacy_group_index() {

		assert_eq!(GroupBy::Property.index(), 0, "older readers see no grouping");
		assert!(GroupBy::ALL.iter().all(|(g, _)| *g != GroupBy::Property));
		assert!(GroupBy::Property.needs_extra());

	}
}

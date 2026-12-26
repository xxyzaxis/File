use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use fw_ui::input::InputState;
use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_ui::FluentBuilder as _;
use fw_ui::size::{RenameSize, rename_frame};
use fw_core::desktop::geom::{Rect, Rgb, Size};
use fw_core::desktop::grid::{Cell, Grid};
use fw_core::desktop::items::{DesktopItem, ItemChange, ItemId, Origin, Visibility, sort_items};
use fw_core::desktop::layout::{Listing, Resolved};
use fw_core::desktop::placement::Position;
use fw_core::desktop::store::{LoadOutcome, Store};
use fw_core::desktop::virtuals::VirtualKind;
use fw_core::desktop::wallpaper::Wallpaper;
use fw_core::entry::{Entry, EntryKind};

use super::args::PreviewArgs;
use super::drop::{self, Accepts, DropAction, Over, Where};use super::geometry::Mapping;
use super::label;
use super::label_shadow::{self, Area, LightGrid, Shadow, Strength};
use super::names;
use super::select::{Placed, Selection, rect_of};
use super::shared::{Peers, SharedStore};
use super::source::{self, Backend, Loaded};
use super::tile::TileLayout;
use super::typeahead::TypeSelect;
use super::wall;
use crate::icons;
use crate::image_cache::{ImageCache, to_render_image};
use crate::t;
use crate::theme::{self, Palette};

pub(super) const STATUS_H: f32 = 26.0;

pub(super) enum Msg {
	Loaded(Box<Loaded>),
	Changed(Vec<ItemChange>),
	Wallpaper { wp: Box<Wallpaper>, force: bool },
	VirtualNames(Vec<(VirtualKind, String)>),
}

pub(super) struct Press {
	pub id: ItemId,
	pub at: Point<Pixels>,
	pub open_on_release: bool,
}

pub(super) struct Band {
	pub start: (i32, i32),
	pub cur: (i32, i32),
	pub base: BTreeSet<ItemId>,
	pub additive: bool,
}

pub(super) struct BandFade {
	pub rect: Rect,
	pub started: Instant,
}

pub(super) const BAND_FADE_MS: f32 = 100.0;

fn band_radius(W: f32, H: f32) -> f32 {
	4.0_f32.min(W / 2.0).min(H / 2.0).max(0.0)
}

fn band_fade_left(ElapsedMs: f32, DurationMs: f32) -> f32 {

	if DurationMs <= 0.0 {
		return 0.0;
	}
	let X = (ElapsedMs / DurationMs).clamp(0.0, 1.0);
	if X <= 0.0 {
		return 1.0;
	}
	if X >= 1.0 {
		return 0.0;
	}
	let (mut Lo, mut Hi) = (0.0_f32, 1.0_f32);
	for _ in 0..24 {
		let T = (Lo + Hi) / 2.0;
		let Bx = 1.2 * (1.0 - T).powi(2) * T + 3.0 * (1.0 - T) * T * T + T.powi(3);
		if Bx < X { Lo = T } else { Hi = T }
	}
	let T = (Lo + Hi) / 2.0;
	let Progress = 3.0 * (1.0 - T) * T * T + T.powi(3);
	1.0 - Progress

}

pub(super) struct Landing {
	from: (f32, f32),
	to: (f32, f32),
	started: Instant,
}

fn landing_progress(ElapsedMs: f32, DurationMs: f32) -> f32 {

	if DurationMs <= 0.0 {
		return 1.0;
	}
	let T = (ElapsedMs / DurationMs).clamp(0.0, 1.0);
	1.0 - (1.0 - T).powi(3)

}

impl Landing {
	fn at(&self, Now: Instant, DurationMs: f32) -> ((f32, f32), bool) {

		let K = landing_progress(Now.duration_since(self.started).as_secs_f32() * 1000.0, DurationMs);
		((self.from.0 + (self.to.0 - self.from.0) * K, self.from.1 + (self.to.1 - self.from.1) * K), K < 1.0 && self.from != self.to)

	}

	fn head_for(&mut self, To: (f32, f32), Now: Instant, DurationMs: f32) {
		if self.to != To {
			self.from = self.at(Now, DurationMs).0;
			self.to = To;
			self.started = Now;
		}
	}
}

pub(super) struct Drag {
	pub ids: Vec<ItemId>,
	pub grabbed: ItemId,
	pub start: (i32, i32),
	pub cur: (i32, i32),
	pub over: Option<Over>,
	pub files: bool,
}

pub(super) struct Near {
	pub ids: Vec<ItemId>,
	pub at: (i32, i32),
	pub since: Instant,
}

pub(super) struct Renaming {
	pub id: ItemId,
	pub input: Entity<InputState>,
	pub old: String,
	pub is_dir: bool,
	pub hidden_ext: Option<String>,
}

struct WallImage {
	image: Arc<RenderImage>,
	size: Size,
	shadows: Option<PictureShadows>,
}

struct PictureShadows {
	grid: Arc<LightGrid>,
	strengths: HashMap<Area, Shadow>,
	pending: Vec<Area>,
}

impl PictureShadows {
	fn new(grid: LightGrid, Areas: Vec<Area>) -> Self {

		let Strengths = Areas.into_iter().map(|Area| (Area, Shadow::for_area(&grid, Area))).collect();
		Self { grid: Arc::new(grid), strengths: Strengths, pending: Vec::new() }

	}

	fn lookup(Picture: Option<&mut Self>, Area: Area, Previous: Option<Area>) -> Shadow {

		let Some(Picture) = Picture else { return Shadow::FIXED };
		if let Some(&S) = Picture.strengths.get(&Area) {
			return S;
		}
		let Last = Previous.and_then(|P| Picture.strengths.get(&P).copied()).unwrap_or(Shadow::FIXED);
		Picture.strengths.insert(Area, Last);
		Picture.pending.push(Area);
		Last

	}
}

struct LabelLayout {
	hit: Rect,
	area: Option<Area>,
}

#[derive(Clone)]
struct Wrapped {
	lines: Arc<[SharedString]>,
	width: f32,
}

#[derive(Hash, PartialEq, Eq)]
struct WrapKey {
	name: String,
	width: u32,
	font: u32,
	family: SharedString,
	limit: usize,
}

impl WrapKey {
	fn new(Name: &str, Width: f32, Font: f32, Family: &SharedString, Limit: usize) -> Self {
		Self { name: Name.to_string(), width: (Width * 4.0) as u32, font: (Font * 4.0) as u32, family: Family.clone(), limit: Limit }
	}
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
	Normal,
	Faded,
	Ghost,
}

struct Frame {
	p: Palette,
	tl: TileLayout,
	work: Rect,
	show_ext: bool,
	thumbs: bool,
	drop_y: Option<f32>,
	folder_thumbs: bool,
	font: f32,
	family: SharedString,
	icon_px: u32,
}

pub struct Hosted {
	pub backend: Arc<Backend>,
	pub store: SharedStore,
	pub peers: Peers,
	pub note: Option<String>,
	pub wallpaper: Option<Wallpaper>,
	pub virtual_names: Vec<(VirtualKind, String)>,
}

pub struct DesktopView {
	pub(super) backend: Option<Arc<Backend>>,
	pub(super) store: SharedStore,
	pub(super) peers: Peers,
	pub(super) cover: Option<isize>,
	hot_sent: Vec<Rect>,
	wall_cache: &'static str,
	pub(super) images: Entity<ImageCache>,
	pub(super) focus: FocusHandle,
	focused_once: bool,
	pub(super) items: Vec<DesktopItem>,
	pub(super) by_id: HashMap<ItemId, usize>,
	pub(super) resolved: Resolved,
	pub(super) placed: Vec<Placed>,
	pub(super) grid: Option<Grid>,
	pub(super) tl: Option<TileLayout>,
	virtual_names: HashMap<VirtualKind, String>,
	pub(super) map: Mapping,
	pub(super) sel: Selection,
	pub(super) typing: super::typeahead::TypeSelect,
	pub(super) press: Option<Press>,
	pub(super) slow_click: Option<(ItemId, u64)>,
	pub(super) slow_serial: u64,
	pub(super) label_hit: bool,
	pub(super) band: Option<Band>,
	pub(super) band_fade: Option<BandFade>,
	pub(super) drag: Option<Drag>,
	pub(super) landing: Option<Landing>,
	pub(super) ext_hover: Option<(i32, i32)>,
	pub(super) renaming: Option<Renaming>,
	pub(super) want_rename: Option<(ItemId, Instant)>,
	pub(super) reselect: Option<(Vec<ItemId>, Instant)>,
	pub(super) near: Option<Near>,
	pub(super) menu_at: super::menupoint::MenuPoint,
	last_virtual: HashMap<VirtualKind, Arc<RenderImage>>,
	pub(super) wheel: f32,
	pub(super) wheel_ms: u64,
	pub(super) notice: Option<String>,
	pub(super) boot: Instant,
	pub(super) rename_sub: Option<Subscription>,
	wall_src: Option<Wallpaper>,
	wall: Option<WallImage>,
	wall_asked: Option<Size>,
	wall_busy: bool,
	wall_gen: u64,
	live_active: bool,
	wrap: HashMap<WrapKey, Wrapped>,
	pub(super) expanded: Option<ItemId>,
	label_layout: HashMap<ItemId, LabelLayout>,
	touched: bool,
	ops_line: Option<String>,
	ops_failure: u64,
	pub(super) ops_busy: bool,
	save_task: Option<Task<()>>,
	snow_task: Option<Task<()>>,
	snow_covered: bool,
	snow_checked: Option<Instant>,
	pub(super) load_note: Option<String>,
	pub(super) tx: mpsc::UnboundedSender<Msg>,
}

fn now_ms() -> i64 {
	chrono::Utc::now().timestamp_millis()
}

fn rgb_of(C: Rgb) -> Hsla {
	gpui::rgb((u32::from(C.0) << 16) | (u32::from(C.1) << 8) | u32::from(C.2)).into()
}

fn white(A: f32) -> Hsla {
	hsla(0.0, 0.0, 1.0, A)
}

fn black(A: f32) -> Hsla {
	hsla(0.0, 0.0, 0.0, A)
}

impl DesktopView {
	pub(super) fn slideshow_running(&self) -> bool {
		self.wall_src.as_ref().is_some_and(|W| W.slideshow.map_or(W.kind == fw_core::desktop::wallpaper::BackgroundKind::Slideshow, |S| S.running))
	}

	fn start(Cx: &mut Context<Self>) -> (Entity<ImageCache>, mpsc::UnboundedSender<Msg>) {

		let Images = Cx.new(ImageCache::new_foreground);
		Cx.observe(&Images, |_, _, Cx| Cx.notify()).detach();
		if let Some(Ops) = Cx.try_global::<crate::status_center::OpsGlobal>().map(|G| G.0.clone()) {
			Cx.observe(&Ops, |This, Ops, Cx| This.on_ops(&Ops, Cx)).detach();
		}
		let (Tx, mut Rx) = mpsc::unbounded::<Msg>();
		Cx.spawn(async move |This, Cx| {
			while let Some(M) = Rx.next().await {
				if This.update(Cx, |V, Cx| V.on_msg(M, Cx)).is_err() {
					break;
				}
			}
		})
		.detach();
		(Images, Tx)

	}

	pub fn new(Args: PreviewArgs, _window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let (Images, Tx) = Self::start(Cx);

		let Settings = Cx.global::<crate::settings::Settings>();
		let visibility = Visibility { show_hidden: Settings.show_hidden, show_system: Settings.show_system_files, dot_hidden: false, hide_names: crate::settings::hide_names(Settings) };
		super::choices::update_from_settings(Settings);
		Cx.observe_global::<crate::settings::Settings>(|This, Cx| This.settings_changed(Cx)).detach();
		let ConfigDir = crate::settings::app_dir();
		let (WorkerTx, WorkerArgs) = (Tx.clone(), Args.clone());
		let Spawned = std::thread::Builder::new().name("fw-desktop-load".into()).spawn(move || {
			let ChangeTx = parking_lot::Mutex::new(WorkerTx.clone());
			let loaded = source::load(&WorkerArgs, visibility, ConfigDir, move |C| {
				let _ = ChangeTx.lock().unbounded_send(Msg::Changed(C));
			});
			let Infos = loaded.backend.infos.clone();
			let _ = WorkerTx.unbounded_send(Msg::Loaded(Box::new(loaded)));
			let Wp = source::read_wallpaper(&Infos);
			let _ = WorkerTx.unbounded_send(Msg::Wallpaper { wp: Box::new(Wp), force: false });
			let Names = fw_win::sta::call(Duration::from_secs(5), || {
				VirtualKind::ALL.iter().filter_map(|K| fw_win::shellfolder::display_name(&K.parsing_name()).map(|N| (*K, N))).collect::<Vec<_>>()
			})
			.unwrap_or_default();
			let _ = WorkerTx.unbounded_send(Msg::VirtualNames(Names));
		});
		if let Err(E) = Spawned {
			log::error!("desktop preview: could not start the loader: {E}");
		}

		Self::blank(Images, Tx, SharedStore::new(Store::default()), Peers::default(), None, "wallcache-preview", Cx)

	}

	pub fn hosted(H: Hosted, Cx: &mut Context<Self>) -> Self {

		let (Images, Tx) = Self::start(Cx);
		let mut V = Self::blank(Images, Tx, H.store, H.peers.clone(), Some(0), "wallcache", Cx);
		V.load_note = H.note;
		V.backend = Some(H.backend);
		V.virtual_names.extend(H.virtual_names);
		if let Some(Wp) = H.wallpaper {
			V.wall_src = Some(Wp);
			V.wall_gen += 1;
		}
		V.touched = source::hosted_keeps_layout(V.backend.as_ref().is_some_and(|B| B.is_scratch()), V.store.get().imported_from_explorer);
		H.peers.add(Cx.weak_entity());
		V.recompute(Cx);
		V

	}

	#[allow(clippy::too_many_arguments)]
	fn blank(Images: Entity<ImageCache>, Tx: mpsc::UnboundedSender<Msg>, store: SharedStore, peers: Peers, Cover: Option<isize>, WallCache: &'static str, Cx: &mut Context<Self>) -> Self {
		DesktopView {
			backend: None,
			store,
			peers,
			cover: Cover,
			hot_sent: Vec::new(),
			wall_cache: WallCache,
			images: Images,
			focus: Cx.focus_handle(),
			focused_once: false,
			items: Vec::new(),
			by_id: HashMap::new(),
			resolved: Resolved::default(),
			placed: Vec::new(),
			grid: None,
			tl: None,
			virtual_names: HashMap::new(),
			map: Mapping::new(Size::new(1920, 1080), (1920.0, 1080.0), 1.0),
			sel: Selection::default(),
			typing: TypeSelect::default(),
			press: None,
			slow_click: None,
			slow_serial: 0,
			label_hit: false,
			band: None,
			band_fade: None,
			drag: None,
			landing: None,
			ext_hover: None,
			renaming: None,
			want_rename: None,
			reselect: None,
			near: None,
			menu_at: super::menupoint::MenuPoint::default(),
			last_virtual: HashMap::new(),
			wheel: 0.0,
			wheel_ms: 0,
			notice: None,
			boot: Instant::now(),
			rename_sub: None,
			wall_src: None,
			wall: None,
			wall_asked: None,
			wall_busy: false,
			wall_gen: 0,
			live_active: false,
			wrap: HashMap::new(),
			expanded: None,
			label_layout: HashMap::new(),
			touched: false,
			ops_line: None,
			ops_busy: false,
			ops_failure: 0,
			save_task: None,
			snow_task: None,
			snow_covered: false,
			snow_checked: None,
			load_note: None,
			tx: Tx,
		}
	}

	fn sync_snow(&mut self, Cx: &mut Context<Self>) {

		let Want = crate::seasonal::desktop_snow_on(Cx);
		if !Want {
			self.snow_task = None;
			return;
		}
		if self.snow_task.is_some() {
			return;
		}
		self.snow_task = Some(Cx.spawn(async move |This, Cx| {
			loop {
				let Ok(Smooth) = This.update(Cx, |_, Cx| Cx.global::<crate::settings::Settings>().seasonal_snow_smooth) else { break };
				Cx.background_executor().timer(Duration::from_millis(if Smooth { 500 } else { 33 })).await;
				let More = This.update(Cx, |V, Cx| {
					if !crate::seasonal::desktop_snow_on(Cx) {
						V.snow_task = None;
						Cx.notify();
						return false;
					}
					if V.cover.is_some() && V.snow_checked.is_none_or(|At| At.elapsed() >= Duration::from_millis(500)) {
						V.snow_checked = Some(Instant::now());
						V.snow_covered = V.backend.as_ref().and_then(|B| B.specs.get(B.canvas)).is_some_and(|Spec| {
							let R = Spec.rect;
							fw_win::dock::fullscreen::on_monitor(fw_win::dock::layout::Rect::new(R.left, R.top, R.right, R.bottom))
						});
					}
					if !V.snow_covered {
						Cx.notify();
					}
					true
				});
				if !matches!(More, Ok(true)) {
					break;
				}
			}
		}));

	}

	fn status_h(&self) -> f32 {
		if self.cover.is_some() { 0.0 } else { STATUS_H }
	}

	pub(super) fn now_ms(&self) -> u64 {
		self.boot.elapsed().as_millis() as u64
	}

	pub fn set_window(&mut self, Hwnd: isize) {
		if self.cover.is_some() {
			self.cover = Some(Hwnd);
			self.hot_sent.clear();
		}
	}

	pub fn set_live_active(&mut self, Active: bool, Cx: &mut Context<Self>) {

		if self.live_active == Active {
			return;
		}
		self.live_active = Active;
		if Active {
			self.drop_wallpaper(Cx);
		}
		Cx.notify();

	}

	pub fn items_changed(&mut self, Changes: Vec<ItemChange>, Cx: &mut Context<Self>) {
		self.on_msg(Msg::Changed(Changes), Cx);
	}

	pub fn wallpaper_changed(&mut self, Wp: Wallpaper, Rewritten: bool, Cx: &mut Context<Self>) {
		self.on_msg(Msg::Wallpaper { wp: Box::new(Wp), force: Rewritten }, Cx);
	}

	pub fn monitors_changed(&mut self, Infos: Vec<fw_win::desktop::monitors::MonitorInfo>, Key: &str, Cx: &mut Context<Self>) {

		let Some(B) = self.backend.clone() else { return };
		let Some(Canvas) = Infos.iter().position(|M| M.device_key == Key) else { return };
		let Next = B.with_monitors(Infos, Canvas);
		let OldSpec = B.specs.get(B.canvas);
		let NewSpec = Next.specs.get(Next.canvas);
		let OwnGeometryChanged = match (OldSpec, NewSpec) {
			(Some(A), Some(C)) => A.size != C.size || A.rect != C.rect || A.scale_percent != C.scale_percent,
			_ => true,
		};
		let VirtualLayoutChanged = self
			.wall_src
			.as_ref()
			.is_some_and(|W| W.position == fw_core::desktop::placement::Position::Span || W.position == fw_core::desktop::placement::Position::Tile)
			&& B.specs.iter().map(|S| (&S.device, S.rect)).ne(Next.specs.iter().map(|S| (&S.device, S.rect)));
		self.backend = Some(Arc::new(Next));
		if OwnGeometryChanged || VirtualLayoutChanged {
			self.wall_asked = None;
		}
		self.recompute(Cx);

	}

	pub(super) fn refresh_peers(&self, Cx: &mut Context<Self>) {

		let (Me, peers) = (Cx.entity_id(), self.peers.clone());
		peers.for_others(Me, Cx, |V, Cx| V.recompute(Cx));

	}

	pub(super) fn read_only(&self) -> bool {
		self.backend.as_ref().is_none_or(|B| B.read_only)
	}

	pub(super) fn item(&self, Id: &ItemId) -> Option<&DesktopItem> {
		self.by_id.get(Id).and_then(|I| self.items.get(*I))
	}

	fn canvas_size(&self) -> Size {
		self.backend.as_ref().and_then(|B| B.specs.get(B.canvas)).map_or(Size::new(1920, 1080), |S| S.size)
	}

	pub(super) fn scale_percent(&self) -> u32 {
		self.backend.as_ref().and_then(|B| B.specs.get(B.canvas)).map_or(100, |S| S.scale_percent)
	}

	pub(super) fn shown_name(&self, It: &DesktopItem, ShowExt: bool) -> String {
		match It.origin {
			Origin::Virtual(K) => self.virtual_names.get(&K).cloned().unwrap_or_else(|| It.name.clone()),
			_ => names::display_name(&It.name, It.is_dir, ShowExt),
		}
	}

	fn on_msg(&mut self, M: Msg, Cx: &mut Context<Self>) {
		match M {
			Msg::Loaded(L) => {
				let Loaded { backend, store, outcome: Outcome, note: Note } = *L;
				self.store.replace(store);
				self.load_note = match (&Outcome, Note) {
					(LoadOutcome::Recovered { .. }, _) => Some(t!("Yerleşim dosyası okunamadı; yenisi kullanılıyor").to_string()),
					(LoadOutcome::Newer { .. } | LoadOutcome::Unreadable { .. }, _) => Some(t!("Yerleşim dosyası kaydedilmeyecek (daha yeni bir sürümden ya da okunamıyor)").to_string()),
					(_, Some(N)) => {
						log::warn!("desktop preview: {N}");
						Some(t!("İstenen klasör kullanılmadı; gerçek masaüstü korumalı gösteriliyor").to_string())
					}
					_ => None,
				};
				self.backend = Some(Arc::new(backend));
				self.recompute(Cx);
			}
			Msg::Changed(Changes) => {
				for C in &Changes {
					if let ItemChange::Renamed { from: From, to: To } = C {
						self.store.edit().rename(From, To);
						self.sel.renamed(From, To);
					}
				}
				self.recompute(Cx);
			}
			Msg::Wallpaper { wp: Wp, force: Force } => {
				let Target = self.backend.as_ref().and_then(|B| B.infos.get(B.canvas).map(|M| (M.rect, M.device_key.clone(), B.canvas)));
				let Unchanged = self.wall_src.as_ref().zip(Target).is_some_and(|(Old, (rect, Dev, Canvas))| {
					wall::keep_rendered(Old, &Wp, rect, &Dev, Canvas, self.cover.is_some(), Force)
				}) && (self.wall.is_some() || self.wall_asked.is_some());
				self.wall_src = Some(*Wp);
				if !Unchanged {
					self.wall_gen += 1;
					self.wall_asked = None;
					if let Some(W) = &mut self.wall {
						W.size = Size::default();
					}
					Cx.notify();
				}
			}
			Msg::VirtualNames(V) => {
				self.virtual_names.extend(V);
				self.wrap.clear();
				Cx.notify();
			}
		}
	}

	pub(super) fn recompute(&mut self, Cx: &mut Context<Self>) {

		let Some(B) = self.backend.clone() else { return };
		let mut Items = B.items.items();
		let (SortKey, SortDir) = {
			let St = self.store.get();
			(St.sort.key.key(), St.sort.dir())
		};
		sort_items(&mut Items, SortKey, SortDir);
		let Model = B.items.listing();
		let Shown: Vec<ItemId> = Items.iter().map(|I| I.id.clone()).collect();
		let resolved = self.store.edit().resolve(&B.specs, Listing { shown: &Shown, kept: &Model.kept, complete: Model.complete }, now_ms());
		self.by_id = Items.iter().enumerate().map(|(I, It)| (It.id.clone(), I)).collect();
		self.label_layout.retain(|Id, _| self.by_id.contains_key(Id));
		self.items = Items;
		self.resolved = resolved;
		let Arrived = self.place_arrivals(&B);
		self.rebuild_placed();
		self.sel.retain_existing(&self.placed);
		if let Some((Ids, Since)) = self.reselect.take() {
			let There: BTreeSet<ItemId> = Ids.iter().filter(|I| self.by_id.contains_key(*I)).cloned().collect();
			if !There.is_empty() {
				self.sel.selected = There.clone();
				self.sel.cursor = There.iter().next().cloned();
				self.sel.anchor = self.sel.cursor.clone();
			}
			if There.len() < Ids.len() && Since.elapsed() < Duration::from_secs(5) {
				self.reselect = Some((Ids, Since));
			}
		}
		if Arrived {
			self.refresh_peers(Cx);
		}
		self.schedule_save(Cx);
		Cx.notify();

	}

	fn place_arrivals(&mut self, B: &Backend) -> bool {

		let Some(N) = self.near.take() else { return false };
		let There: Vec<ItemId> = N.ids.iter().filter(|I| self.resolved.placed.contains_key(*I)).cloned().collect();
		if There.is_empty() {
			if N.since.elapsed() < Duration::from_secs(5) {
				self.near = Some(N);
			}
			return false;
		}
		let Moved = fw_core::desktop::arrival::place_near(&mut self.store.edit(), &B.specs, &mut self.resolved, &There, B.canvas, N.at);
		if Moved.is_empty() {
			return false;
		}
		self.touch_layout();
		let Rest: Vec<ItemId> = N.ids.into_iter().filter(|I| !There.contains(I)).collect();
		if !Rest.is_empty() && N.since.elapsed() < Duration::from_secs(5) {
			self.near = Some(Near { ids: Rest, at: N.at, since: N.since });
		}
		true

	}

	pub(super) fn take_menu_point(&mut self, Via: super::menupoint::Via) -> Option<(i32, i32)> {
		self.menu_at.take(Via, Instant::now())
	}

	fn settings_changed(&mut self, Cx: &mut Context<Self>) {

		let Changed = super::choices::update_from_settings(Cx.global::<crate::settings::Settings>());
		if Changed {
			self.reread_system_icons();
		}
		Cx.notify();

	}

	pub(super) fn reread_system_icons(&self) {
		if let Some(B) = self.backend.clone() {
			let Spawned = std::thread::Builder::new().name("fw-desktop-icons".into()).spawn(move || B.items.reread());
			if let Err(E) = Spawned {
				log::warn!("desktop: could not start the system icons' refresh: {E}");
			}
		}
	}

	pub(super) fn rebuild_placed(&mut self) {

		let Some(B) = self.backend.clone() else { return };
		let Some(Spec) = B.specs.get(B.canvas) else {
			self.placed.clear();
			self.grid = None;
			self.tl = None;
			return;
		};
		let M = self.store.get().metrics_at(Spec.scale_percent);
		let grid = Grid::new(Spec.work, M);
		let Tl = TileLayout::new(M, Spec.scale_percent);
		let mut Placed: Vec<Placed> = self
			.items
			.iter()
			.filter_map(|It| {
				let P = self.resolved.placed.get(&It.id).filter(|P| P.monitor == B.canvas)?;
				let R = grid.cell_rect(P.cell).offset(P.dx, P.dy);
				Some(Placed { id: It.id.clone(), cell: P.cell, hit: Tl.hit(R.left, R.top) })
			})
			.collect();
		Placed.sort_by_key(|P| (P.cell.col, P.cell.row));
		self.placed = Placed;
		self.grid = Some(grid);
		self.tl = Some(Tl);

	}

	pub(super) fn cell_rect_on(&self, Id: &ItemId) -> Option<(usize, Rect)> {

		let P = self.resolved.placed.get(Id)?;
		let B = self.backend.as_ref()?;
		if P.monitor == B.canvas {
			let G = self.grid.as_ref()?;
			return Some((P.monitor, G.cell_rect(P.cell).offset(P.dx, P.dy)));
		}
		let Spec = B.specs.get(P.monitor)?;
		let G = Grid::new(Spec.work, self.store.get().metrics_at(Spec.scale_percent));
		Some((P.monitor, G.cell_rect(P.cell).offset(P.dx, P.dy)))

	}

	pub(super) fn cell_rect_of(&self, Id: &ItemId) -> Option<Rect> {

		let G = self.grid.as_ref()?;
		let P = self.resolved.placed.get(Id)?;
		Some(G.cell_rect(P.cell).offset(P.dx, P.dy))

	}

	pub(super) fn touch_layout(&mut self) {

		self.touched = true;
		let Scratch = self.backend.as_ref().is_some_and(|B| B.is_scratch());
		source::arranged_by_user(&mut self.store.edit(), Scratch);

	}

	fn keeps_layout(&self) -> bool {
		source::keeps_layout(self.backend.as_ref().is_some_and(|B| B.is_scratch()), self.touched)
	}

	pub(super) fn schedule_save(&mut self, Cx: &mut Context<Self>) {

		if !self.keeps_layout() || !self.store.get().is_dirty() || self.save_task.is_some() {
			return;
		}
		self.save_task = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Duration::from_millis(500)).await;
			let _ = This.update(Cx, |V, _| {
				V.save_task = None;
				V.save_now();
			});
		}));

	}

	pub(super) fn save_now(&mut self) {

		if !self.keeps_layout() {
			return;
		}
		let Some(B) = &self.backend else { return };
		let Saved = self.store.edit().save_if_dirty(&B.layout_path);
		if let Err(E) = Saved {
			log::warn!("desktop layout not saved: {E}");
		}

	}

	fn drop_wallpaper(&mut self, Cx: &mut Context<Self>) {

		if self.wall.is_none() && self.wall_asked.is_none() {
			return;
		}
		self.wall_asked = None;
		self.wall_gen = self.wall_gen.wrapping_add(1);
		if let Some(Old) = self.wall.take() {
			Cx.defer(move |Cx| Cx.drop_image(Old.image, None));
		}

	}

	fn want_wallpaper(&mut self, Want: Size, Cx: &mut Context<Self>) {

		if self.wall_src.is_none() || self.backend.is_none() {
			return;
		}
		if Want.is_empty() || self.wall.as_ref().is_some_and(|W| W.size == Want) || self.wall_asked == Some(Want) {
			return;
		}
		self.wall_asked = Some(Want);
		if !self.wall_busy {
			self.start_wallpaper(Cx);
		}

	}

	fn start_wallpaper(&mut self, Cx: &mut Context<Self>) {

		let (Some(Wp), Some(B)) = (self.wall_src.clone(), self.backend.clone()) else { return };
		let First = self.wall.is_none();
		let GenNow = self.wall_gen;
		let CacheName = self.wall_cache;
		let CacheDir = crate::settings::local_data_dir().map(|D| D.join(CacheName));
		let Cover = self.cover.is_some();
		let Shadow = B.label_shadow;
		let Target = B.infos.get(B.canvas).map(|M| (M.rect, M.device_key.clone()));
		self.wall_busy = true;
		Cx.spawn(async move |This, Cx| {
			if !First {
				loop {
					let Ok(Seen) = This.update(Cx, |V, _| V.wall_asked) else { return };
					Cx.background_executor().timer(Duration::from_millis(150)).await;
					match This.update(Cx, |V, _| V.wall_asked) {
						Ok(Now) if Now == Seen => break,
						Ok(_) => {}
						Err(_) => return,
					}
				}
			}
			let Ok(Some((Want, Areas))) = This.update(Cx, |V, _| {
				V.wall_asked.map(|size| (size, V.label_layout.values().filter_map(|L| L.area).collect()))
			}) else {
				let _ = This.update(Cx, |V, _| V.wall_busy = false);
				return;
			};
			let Canvas = B.canvas;
			let Primary = Target.as_ref().is_none_or(|(R, _)| R.left == 0 && R.top == 0);
			let (Rendered, Shadows) = Cx
				.background_spawn(async move {
					let Rendered = match (Cover, Target) {
						(true, Some((rect, Device))) => wall::render_cover(&Wp, rect, &Device, Canvas, Want, CacheDir),
						_ => wall::render(&Wp, Canvas, Want, CacheDir),
					};
					if Primary
						&& Rendered.note.is_none()
						&& fw_win::shellhost::mode::detect() == fw_win::shellhost::ShellMode::Shell
						&& let Some(rgb) = fw_win::desktop_colour::average(&Rendered.bitmap.data)
						&& let Some(Dir) = crate::settings::app_dir()
						&& fw_win::desktop_colour::keep(&Dir, rgb)
					{
						log::info!("desktop: the bare desktop's colour is the wallpaper's now ({})", fw_win::desktop_colour::format(rgb));
					}
					let Shadows = Shadow.then(|| PictureShadows::new(LightGrid::new(&Rendered.bitmap), Areas));
					(Rendered, Shadows)
				})
				.await;
			let _ = This.update(Cx, |V, Cx| {
				V.wall_busy = false;
				if V.wall_gen == GenNow && V.wall_asked == Some(Want) {
					if let Some(Note) = &Rendered.note {
						log::warn!("desktop wallpaper: {Note}");
					}
					if let Some(Image) = to_render_image(&Rendered.bitmap)
						&& let Some(Old) = V.wall.replace(WallImage { image: Image, size: Want, shadows: Shadows })
					{
						Cx.defer(move |Cx| Cx.drop_image(Old.image, None));
					}
				} else if V.wall_asked.is_some()
					&& (V.wall_asked.is_some_and(|A| A != Want && V.wall.as_ref().is_none_or(|W| W.size != A)) || V.wall_gen != GenNow)
				{
					V.start_wallpaper(Cx);
				}
				Cx.notify();
			});
		})
		.detach();

	}

	fn on_ops(&mut self, Ops: &Entity<crate::status_center::Ops>, Cx: &mut Context<Self>) {

		let G = Ops.read(Cx).glance();
		let Busy = G.running.is_some();
		self.ops_line = G.running.map(|(Title, Pct)| match Pct {
			Some(P) => format!("{Title} {}", crate::i18n::pct(P as f32)),
			None => Title,
		});
		self.ops_busy_changed(Busy);
		if let Some((Id, Why)) = G.failed
			&& Id > self.ops_failure
		{
			self.ops_failure = Id;
			self.notice = Some(format!("{}: {Why}", t!("İşlem başarısız oldu")));
		}
		Cx.notify();

	}

	fn wrap_label(&mut self, Name: &str, Width: f32, OneLineW: f32, Limit: usize, Frame: &Frame, Window: &Window) -> Wrapped {

		let Key = WrapKey::new(Name, Width, Frame.font, &Frame.family, Limit);
		if let Some(L) = self.wrap.get(&Key) {
			return L.clone();
		}
		if self.wrap.len() > 4000 {
			self.wrap.clear();
		}
		let Ts = Window.text_system().clone();
		let mut StyleFont = Window.text_style().font();
		StyleFont.family = Frame.family.clone();
		let Measure = move |S: &str| -> f32 {
			if S.is_empty() {
				return 0.0;
			}
			let Run = TextRun { len: S.len(), font: StyleFont.clone(), color: black(1.0), background_color: None, underline: None, strikethrough: None };
			f32::from(Ts.layout_line(S, px(Frame.font), &[Run], None).width)
		};
		let Lines = label::wrap_with_slack(Name, Width, OneLineW, Limit, &Measure);
		let Width = Lines.iter().map(|S| Measure(S)).fold(0.0, f32::max);
		let Lines = Lines.into_iter().map(SharedString::from).collect();
		let Wrapped = Wrapped { lines: Lines, width: Width };
		self.wrap.insert(Key, Wrapped.clone());
		Wrapped

	}

	fn update_label_shadows(&mut self, Cx: &mut Context<Self>) {

		let Some(Shadows) = self.wall.as_mut().and_then(|W| W.shadows.as_mut()) else { return };
		if Shadows.pending.is_empty() {
			return;
		}
		if Shadows.strengths.len() > self.label_layout.len() * 2 + 128 {
			let Visible: std::collections::HashSet<_> = self.label_layout.values().filter_map(|L| L.area).collect();
			Shadows.strengths.retain(|Area, _| Visible.contains(Area));
		}
		let Pending = std::mem::take(&mut Shadows.pending);
		let grid = Shadows.grid.clone();
		Cx.spawn(async move |This, Cx| {
			let (grid, Measured) = Cx.background_spawn(async move {
				let Measured: Vec<_> = Pending.into_iter().map(|Area| (Area, Shadow::for_area(&grid, Area))).collect();
				(grid, Measured)
			}).await;
			let _ = This.update(Cx, |V, Cx| {
				if let Some(Current) = V.wall.as_mut().and_then(|W| W.shadows.as_mut())
					&& Arc::ptr_eq(&grid, &Current.grid)
				{
					Current.strengths.extend(Measured);
					Cx.notify();
				}
			});
		}).detach();

	}

	fn label_line(Text: &SharedString, W: f32, H: f32, Frame: &Frame, Strength: Strength) -> Div {

		let One = || div().absolute().w(px(W)).h(px(H)).flex().justify_center().whitespace_nowrap().text_size(px(Frame.font)).line_height(px(H)).child(Text.clone());
		let mut Line = div().relative().w(px(W)).h(px(H));
		if Frame.drop_y.is_some() && Strength.glow > 0.0 {
			let (Blur, Spread, Pad) = label_shadow::glow(Frame.font);
			let Glow = gpui::BoxShadow {
				color: black(Strength.glow),
				offset: gpui::point(px(0.), px(label_shadow::glow_drop(Frame.font))),
				blur_radius: px(Blur),
				spread_radius: px(Spread),
				inset: false,
			};
			Line = Line.child(
				div().absolute().left(px(0.)).top(px(0.)).w(px(W)).h(px(H)).flex().justify_center().items_center().child(
					div()
						.px(px(Pad))
						.h(px(H * 0.7))
						.rounded(px(H))
						.shadow(vec![Glow])
						.whitespace_nowrap()
						.text_size(px(Frame.font))
						.line_height(px(H * 0.7))
						.text_color(black(0.0))
						.child(Text.clone()),
				),
			);
		}
		if let Some(Dy) = Frame.drop_y {
			Line = Line.child(One().left(px(0.)).top(px(Dy)).text_color(black(Strength.copy)));
		}
		Line.child(One().left(px(0.)).top(px(0.)).text_color(white(label_shadow::TEXT_ALPHA)))

	}

	fn icon_for(&mut self, It: &DesktopItem, Frame: &Frame, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let B = self.backend.clone()?;
		let Px = Frame.icon_px;
		match It.origin {
			Origin::Virtual(K) => {
				let State = It.recycle_full.map_or(0u8, |Full| if Full { 2 } else { 1 });
				let Got = self.images.update(Cx, |C, Cx| C.shell_icon_state(&K.parsing_name(), Px, State, Some(Px), Cx));
				match Got {
					Some(Img) => {
						self.last_virtual.insert(K, Img.clone());
						Some(Img)
					}
					None => self.last_virtual.get(&K).cloned(),
				}
			}
			O => {
				let Dir = B.dir_of(O)?;
				let E = Entry::new(&It.name, if It.is_dir { EntryKind::Dir } else { EntryKind::File }, It.size, It.modified_ms, 0, It.attrs);
				let Thumbs = if It.is_dir { Frame.folder_thumbs } else { Frame.thumbs };
				self.images.update(Cx, |C, Cx| {
					if Thumbs && !It.cloud_placeholder {
						C.thumbnail_fit(&Dir, &E, Frame.tl.icon, Px, Cx)
					} else {
						C.icon_sized(&Dir, &E, Px, Cx)
					}
				})
			}
		}

	}

	fn fallback_icon(It: &DesktopItem, size: f32, Dark: bool) -> AnyElement {
		match It.origin {
			Origin::Virtual(VirtualKind::RecycleBin) => Icon::new(L::Trash).size(px(size)).text_color(white(0.9)).into_any_element(),
			Origin::Virtual(VirtualKind::ThisPc) => Icon::new(L::Monitor).size(px(size)).text_color(white(0.9)).into_any_element(),
			Origin::Virtual(VirtualKind::Network) => Icon::new(L::Network).size(px(size)).text_color(white(0.9)).into_any_element(),
			Origin::Virtual(VirtualKind::UserFiles) => Icon::new(L::User).size(px(size)).text_color(white(0.9)).into_any_element(),
			Origin::Virtual(VirtualKind::ControlPanel) => Icon::new(L::Settings).size(px(size)).text_color(white(0.9)).into_any_element(),
			_ => {
				let E = Entry::new(&It.name, if It.is_dir { EntryKind::Dir } else { EntryKind::File }, It.size, It.modified_ms, 0, It.attrs);
				let Cat = icons::category(&E);
				Icon::new(icons::icon_for(Cat)).size(px(size * 0.7)).text_color(theme::kind_color(Cat, Dark)).into_any_element()
			}
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn tile(&mut self, Ix: usize, It: &DesktopItem, cell: Rect, Shift: (i32, i32), Look: Look, DropTarget: bool, Frame: &Frame, Window: &Window, Cx: &mut Context<Self>) -> AnyElement {

		let ghost = Look == Look::Ghost;
		let Tl = Frame.tl;
		let P = &Frame.p;
		let Selected = self.sel.is_selected(&It.id) && !ghost;
		let Renaming = self.renaming.as_ref().filter(|R| R.id == It.id).map(|R| R.input.clone());
		let Name = self.shown_name(It, Frame.show_ext);
		let TextW = self.map.len(Tl.text_w() as f32);
		let Limit = if self.expanded.as_ref() == Some(&It.id) { label::FOCUSED_LINES } else { label::NORMAL_LINES };
		let OneLineW = TextW + self.map.len((4 * (Tl.text_pad + Tl.margin)) as f32);
		let Lines = if Renaming.is_some() { None } else { Some(self.wrap_label(&Name, TextW, OneLineW, Limit, Frame, Window)) };
		let Nlines = Lines.as_ref().map_or(label::NORMAL_LINES, |L| L.lines.len());
		let Bounds = Tl.bounds(cell, Nlines, Frame.work);
		let Area = Frame.drop_y.and(Lines.as_ref()).map(|L| {
			let Width = (L.width / self.map.unit()).ceil() as u32;
			let Left = Bounds.rect.left + (Tl.tile_w as i32 - Width as i32) / 2;
			let Top = Bounds.rect.top + Bounds.label_y as i32;
			let Text = Rect::from_size(Left, Top, Width, Tl.line_h * Nlines as u32);
			Area { canvas: self.map.canvas, text: Text, font: Tl.font }
		});
		let Previous = self.label_layout.insert(It.id.clone(), LabelLayout { hit: Bounds.hit, area: Area });
		let R = Bounds.rect.offset(Shift.0, Shift.1);
		let (X, Y, W, H) = self.map.rect(R);
		let (IconX, IconY) = (Tl.icon_at().0, Bounds.icon_y);
		let IconL = Frame.icon_px as f32 / self.map.window_scale;

		let Image = self.icon_for(It, Frame, Cx);
		let Visual: AnyElement = match Image {
			Some(Im) => img(Im).size(px(IconL)).object_fit(ObjectFit::Contain).into_any_element(),
			None => {
				crate::shell::timing::icon_pending(&It.name);
				Self::fallback_icon(It, IconL, P.dark)
			}
		};
		let LabelTop = self.map.len(Bounds.label_y as f32);
		let Label: AnyElement = match (&Renaming, &Lines) {
			(Some(Inp), _) => {
				let Line = px(self.map.len(Tl.line_h as f32));
				let BoxEl = rename_frame(P.card_bg, P.accent)
					.font_family(Frame.family.clone())
					.absolute()
					.left(px(self.map.len(Tl.text_pad as f32 / 2.0)))
					.top(px(LabelTop - 2.0))
					.w(px(W - self.map.len(Tl.text_pad as f32)))
					.occlude()
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.on_mouse_down(MouseButton::Right, |_, _, Cx| Cx.stop_propagation())
					.child(fw_ui::input::Textarea::rename(Inp, crate::text_menu::show_at, RenameSize::caption(), Some(Line), px(0.)));
				deferred(BoxEl).with_priority(1).into_any_element()
			}
			(None, Some(L)) => {
				let Lh = self.map.len(Tl.line_h as f32);
				let Shadow = Area.map_or(Shadow::FIXED, |Area| {
					PictureShadows::lookup(self.wall.as_mut().and_then(|W| W.shadows.as_mut()), Area, Previous.and_then(|L| L.area))
				});
				let Strength = if Selected || DropTarget { Shadow.selected } else { Shadow.normal };
				let mut Col = div()
					.font_family(Frame.family.clone())
					.absolute()
					.left(px(self.map.len(Tl.text_pad as f32)))
					.top(px(LabelTop))
					.w(px(TextW))
					.h(px(Lh * Nlines as f32))
					.flex()
					.flex_col()
					.on_mouse_down(MouseButton::Left, Cx.listener(|This, _: &MouseDownEvent, _, _| This.label_hit = true));
				for Line in L.lines.iter() {
					Col = Col.child(Self::label_line(Line, TextW, Lh, Frame, Strength));
				}
				Col.into_any_element()
			}
			_ => div().into_any_element(),
		};

		let Badge: Option<AnyElement> = names::arrow(&It.name, It.is_virtual(), It.is_dir,
			Cx.global::<crate::settings::Settings>().desktop_hide_arrows || crate::settings::shortcut_arrows_hidden()).then(|| {
			let Side = (IconL * 0.34).max(10.0);
			div()
				.absolute()
				.left(px(self.map.len(IconX as f32) + IconL * 0.03))
				.top(px(self.map.len(IconY as f32) + IconL - Side - IconL * 0.03))
				.size(px(Side))
				.rounded(px(Side * 0.2))
				.bg(white(0.97))
				.border_1()
				.border_color(black(0.35))
				.flex()
				.items_center()
				.justify_center()
				.child(Icon::new(L::ArrowUpRight).size(px(Side * 0.78)).text_color(hsla(0.58, 0.85, 0.40, 1.0)))
				.into_any_element()
		});
		let Id = It.id.clone();
		let Radius = px(self.map.len(6.0 * self.scale_percent() as f32 / 100.0).max(3.0));
		let SelBg = Hsla { a: label_shadow::SELECTION_ALPHA, ..P.accent };
		let Dimmed = It.dimmed || (crate::cut_marks::any() && self.path_of(&It.id).is_some_and(|Path| crate::cut_marks::is_cut(&Path)));
		let mut El = div()
			.id(("dtile", Ix + if ghost { 100_000 } else { 0 }))
			.absolute()
			.left(px(X))
			.top(px(Y))
			.w(px(W))
			.h(px(H))
			.rounded(Radius)
			.border_1()
			.border_color(transparent_black())
			.when(Dimmed || Look != Look::Normal, |D| D.opacity(match Look { Look::Ghost => 0.6, Look::Faded => 0.35, Look::Normal => 0.6 }))
			.when(Selected, |D| D.bg(SelBg).border_color(P.selection_border))
			.when(DropTarget, |D| D.bg(Hsla { a: 0.45, ..P.accent }).border_color(P.accent))
			.when(!Selected && !ghost && !DropTarget, |D| D.hover(|S| S.bg(white(0.10))))
			.child(div().absolute().left(px(self.map.len(IconX as f32))).top(px(self.map.len(IconY as f32))).size(px(IconL)).flex().items_center().justify_center().child(Visual))
			.children(Badge)
			.child(Label);
		if !ghost {
			let Accepts = self.accepts_of_item(It);
			let Takes = self.takes_files(It, Accepts);
			let (Id1, Id2) = (Id.clone(), Id.clone());
			El = El
				.when(Nlines > label::NORMAL_LINES, |D| D.block_mouse_except_scroll())
				.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, Window, Cx| This.on_tile_down(&Id1, Ev, Window, Cx)))
				.on_mouse_down(MouseButton::Right, Cx.listener(move |This, _: &MouseDownEvent, Window, Cx| This.on_tile_right(&Id2, Window, Cx)));
			if Takes {
				let (Acc, Id3) = (P.accent, Id.clone());
				El = El
					.drag_over::<ExternalPaths>(move |S, _, _, _| S.bg(Hsla { a: 0.45, ..Acc }).border_color(Acc))
					.on_drop(Cx.listener(move |This, Paths: &ExternalPaths, Window, Cx| This.on_external_drop_on_tile(&Id3, Paths, Window, Cx)));
			} else if Nlines > label::NORMAL_LINES {
				El = El.on_drop(Cx.listener(|This, Paths: &ExternalPaths, Window, Cx| This.on_external_drop_background(Paths, Window, Cx)));
			}
		}
		El.into_any_element()

	}

	fn takes_files(&self, It: &DesktopItem, Accepts: Accepts) -> bool {
		match Accepts {
			Accepts::Nothing => false,
			Accepts::Program => true,
			Accepts::Folder | Accepts::RecycleBin => !self.read_only() && It.origin != Origin::Public,
		}
	}

	fn tell_window_where_the_icons_are(&mut self) {

		let Some(Hwnd) = self.cover.filter(|H| *H != 0) else { return };
		let Hits: Vec<Rect> = self.placed.iter().map(|P| P.hit).collect();
		if Hits != self.hot_sent {
			fw_win::desktop::cover::set_hot_regions(Hwnd, &Hits);
			self.hot_sent = Hits;
		}

	}

	fn cover_notice(&self, P: &Palette) -> Option<AnyElement> {

		self.cover?;
		let (Text, Color) = match (&self.notice, &self.ops_line, &self.load_note) {
			(Some(N), _, _) => (N.clone(), P.danger),
			(None, Some(O), _) => (O.clone(), P.accent),
			(None, None, Some(L)) => (L.clone(), P.text_secondary),
			_ => return None,
		};
		let (W, H) = self.map.shown_size();
		Some(
			div()
				.absolute()
				.left(px(0.))
				.top(px(H - 96.0))
				.w(px(W))
				.flex()
				.justify_center()
				.child(div().px_3().py_1().rounded(px(6.)).bg(black(0.62)).text_xs().text_color(Color).child(Text))
				.into_any_element(),
		)

	}

	fn refresh_hits(&mut self) {
		for Item in &mut self.placed {
			if let Some(Label) = self.label_layout.get(&Item.id) {
				Item.hit = Label.hit;
			}
		}
	}

	pub(super) fn accepts_of_item(&self, It: &DesktopItem) -> Accepts {

		let Program = !It.is_dir && drop::is_program_name(&It.name);
		drop::accepts_of(It.is_dir, Program, matches!(It.origin, Origin::Virtual(VirtualKind::RecycleBin)), It.is_virtual())

	}

	fn on_other_display(&self) -> usize {

		let Some(B) = &self.backend else { return 0 };
		self.items.iter().filter(|It| self.resolved.placed.get(&It.id).is_some_and(|P| P.monitor != B.canvas)).count()

	}

	fn status(&self, P: &Palette, Scaled: Option<u32>) -> Div {

		let Piece = |Text: String, Color: Hsla| div().min_w_0().truncate().text_color(Color).child(Text);
		let mut Bar = div().w_full().h(px(STATUS_H)).flex_shrink_0().px_3().flex().items_center().gap_4().bg(P.card_bg).border_t_1().border_color(P.divider).text_xs().text_color(P.text_secondary);
		if self.backend.is_none() {
			return Bar.child(Piece(t!("Yükleniyor…").to_string(), P.text_secondary));
		}
		if self.read_only() {
			Bar = Bar.child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).text_color(P.accent).child(t!("Salt okunur önizleme")));
		} else if self.backend.as_ref().is_some_and(|B| B.is_scratch()) {
			Bar = Bar.child(div().flex_shrink_0().text_color(P.accent).child(t!("Deneme klasörü masaüstü yerine geçiyor")));
		}
		if let Some(N) = &self.notice {
			Bar = Bar.child(Piece(N.clone(), P.danger));
		}
		if let Some(L) = &self.ops_line {
			Bar = Bar.child(Piece(L.clone(), P.accent));
		}
		if let Some(N) = &self.load_note {
			Bar = Bar.child(Piece(N.clone(), P.text_secondary));
		}
		if let Some(Pct) = Scaled {
			Bar = Bar.child(Piece(t!("Masaüstü pencereye sığsın diye %{n} ölçeğinde gösteriliyor").replace("{n}", &Pct.to_string()), P.text_secondary));
		}
		if self.wall_src.as_ref().is_some_and(|W| W.position == Position::Span) {
			Bar = Bar.child(Piece(t!("Yayılmış duvar kâğıdı: önizleme resmin tamamını bu tek ekrana sığdırır").to_string(), P.text_secondary));
		}
		let Other = self.on_other_display();
		if Other > 0 {
			Bar = Bar.child(Piece(t!("Diğer ekranda {n} öğe var").replace("{n}", &Other.to_string()), P.text_secondary));
		}
		let N = self.sel.selected.len();
		Bar.child(div().flex_1()).child(div().flex_shrink_0().child(if N > 0 { crate::i18n::items_selected(N) } else { crate::i18n::items(self.placed.len()) }))

	}
}

impl Render for DesktopView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		crate::shell::timing::mark("desktop: first render");
		if !std::mem::replace(&mut self.focused_once, true) {
			Window.focus(&self.focus, Cx);
			Cx.on_focus(&self.focus, Window, |_, _, Cx| Cx.notify()).detach();
			Cx.on_blur(&self.focus, Window, |_, _, Cx| Cx.notify()).detach();
			Cx.observe_window_activation(Window, |This, Window, Cx| {
				if !Window.is_window_active() {
					This.cancel_pointer(Cx);
				}
				Cx.notify();
			})
			.detach();
		}
		if self.renaming.as_ref().is_some_and(|R| !self.by_id.contains_key(&R.id)) {
			self.cancel_rename(Window, Cx);
		}
		if let Some((Id, Since)) = self.want_rename.clone() {
			if Since.elapsed() > Duration::from_secs(5) {
				self.want_rename = None;
			} else if self.by_id.contains_key(&Id) {
				self.want_rename = None;
				self.sel.only(&Id);
				self.begin_rename_of(&Id, Window, Cx);
			}
		}

		let Vp = Window.viewport_size();
		let (Vw, Vh) = (f32::from(Vp.width), (f32::from(Vp.height) - self.status_h()).max(1.0));
		let CanvasPx = self.canvas_size();
		self.map = if self.cover.is_some() { Mapping::full(CanvasPx, Window.scale_factor()) } else { Mapping::new(CanvasPx, (Vw, Vh), Window.scale_factor()) };
		let (Sw, Sh) = self.map.shown_size();
		let (ShowExt, Thumbs, FolderThumbs, Radius) = {
			let Settings = Cx.global::<crate::settings::Settings>();
			(Settings.show_extensions, Settings.show_thumbnails, Settings.thumbnails_for(true), f32::from(Settings.desktop_corner_radius))
		};
		self.sync_snow(Cx);
		let LiveWallpaper = self.cover.is_some() && self.live_active;
		if LiveWallpaper {
			self.drop_wallpaper(Cx);
		} else {
			let Want = Size::new((Sw * Window.scale_factor()).round().max(1.0) as u32, (Sh * Window.scale_factor()).round().max(1.0) as u32);
			self.want_wallpaper(Want, Cx);
		}

		self.expanded = if Window.is_window_active() && self.focus.is_focused(Window) && self.renaming.is_none() {
			self.sel.focused_selection().cloned()
		} else {
			None
		};
		let Frame = match (self.tl, self.backend.as_ref()) {
			(Some(Tl), Some(B)) => {
				let Family = Cx.global::<crate::settings::InterfaceFont>().0.clone();
				let DropY = label_shadow::drop_offset(B.label_shadow, self.map.window_scale);
				let Work = B.specs.get(B.canvas).map_or(Rect::from_size(0, 0, CanvasPx.w, CanvasPx.h), |S| S.work);
				Some(Frame { p: P, tl: Tl, work: Work, show_ext: ShowExt, thumbs: Thumbs, folder_thumbs: FolderThumbs, drop_y: DropY, font: self.map.len(Tl.font as f32), family: Family, icon_px: self.map.picture_px(Tl.icon) })
			}
			_ => None,
		};

		let Bg = self.wall_src.as_ref().map_or(Rgb(32, 32, 32), |W| W.background);
		let wallpaper: Option<AnyElement> = (!LiveWallpaper).then(|| match &self.wall {
			Some(W) => img(W.image.clone()).absolute().left(px(0.)).top(px(0.)).w(px(Sw)).h(px(Sh)).object_fit(ObjectFit::Fill).rounded(px(Radius)).into_any_element(),
			None => div().absolute().left(px(0.)).top(px(0.)).w(px(Sw)).h(px(Sh)).bg(rgb_of(Bg)).rounded(px(Radius)).into_any_element(),
		});
		let Snow: Option<AnyElement> = crate::seasonal::desktop_snow_on(Cx)
			.then(|| crate::seasonal::falling_snow(Cx.global::<crate::settings::Settings>().snow(), self.boot.elapsed().as_secs_f32()));
		if Snow.is_some() && !self.snow_covered && Cx.global::<crate::settings::Settings>().seasonal_snow_smooth {
			Window.request_animation_frame();
		}
		let Behind = (!LiveWallpaper && Radius > 0.0).then(|| div().absolute().left(px(0.)).top(px(0.)).w(px(Sw)).h(px(Sh)).bg(gpui::black()));

		let mut Tiles: Vec<AnyElement> = Vec::new();
		let mut Front = None;
		let mut Ghosts: Vec<AnyElement> = Vec::new();
		let mut Outline: Option<AnyElement> = None;
		let mut LandAt: Option<(f32, f32, f32, f32, Hsla)> = None;
		let Align = self.store.get().align_to_grid;
		if let Some(Frame) = &Frame {
			let Dragging: BTreeSet<ItemId> = self.drag.as_ref().map(|D| D.ids.iter().cloned().collect()).unwrap_or_default();
			let Ro = self.read_only();
			let Hot: Option<ItemId> = self.drag.as_ref().and_then(|D| D.over.as_ref().filter(|O| drop::lights_up(&D.ids, O, D.files, Ro)).map(|O| O.id.clone()));
			let Order: Vec<(usize, DesktopItem)> = self.placed.iter().filter_map(|Pl| self.by_id.get(&Pl.id).map(|I| (*I, self.items[*I].clone()))).collect();
			crate::shell::timing::frame_begin();
			for (Ix, It) in &Order {
				let Some(cell) = self.cell_rect_of(&It.id) else { continue };
				let AtRest = !Dragging.contains(&It.id);
				let Look = if AtRest { Look::Normal } else { Look::Faded };
				let Tile = self.tile(*Ix, It, cell, (0, 0), Look, Hot.as_ref() == Some(&It.id), Frame, Window, Cx);
				if self.expanded.as_ref() == Some(&It.id) {
					Front = Some(Tile);
				} else {
					Tiles.push(Tile);
				}
				if let (false, Some(D)) = (AtRest, self.drag.as_ref()) {
					let Delta = (D.cur.0 - D.start.0, D.cur.1 - D.start.1);
					Ghosts.push(self.tile(*Ix, It, cell, Delta, Look::Ghost, false, Frame, Window, Cx));
				}
			}
			crate::shell::timing::frame_done(Order.len());
			self.update_label_shadows(Cx);
			if let (Some(D), Some(G)) = (self.drag.as_ref(), self.grid.as_ref())
				&& let Some(cell) = self.cell_rect_of(&D.grabbed)
				&& matches!(drop::decide_icons(&D.ids, &Where { over: D.over.as_ref(), cell: Some(Cell::new(0, 0)) }, D.files, Ro), DropAction::MoveIcons { .. })
				&& self.map.contains(D.cur)
				&& !self.store.get().auto_arrange
			{
				let Delta = (D.cur.0 - D.start.0, D.cur.1 - D.start.1);
				let (CellC, _, _) = G.snap(cell.left + Delta.0, cell.top + Delta.1, Align).unwrap_or((Cell::new(0, 0), 0, 0));
				let Target = if Align { G.cell_rect(CellC) } else { Rect::from_size(cell.left + Delta.0, cell.top + Delta.1, G.metrics.pitch_x, G.metrics.pitch_y) };
				let (X, Y, W, H) = self.map.rect(Target);
				LandAt = Some((X, Y, W, H, Frame.p.accent));
			}
		}
		match LandAt {
			Some((X, Y, W, H, Accent)) => {
				let Now = Instant::now();
				let Dur = if Align && crate::settings::animations() { 110.0f32 } else { 0.0 };
				let Land = self.landing.get_or_insert(Landing { from: (X, Y), to: (X, Y), started: Now });
				Land.head_for((X, Y), Now, Dur);
				let ((Bx, By), Moving) = Land.at(Now, Dur);
				if Moving {
					Window.request_animation_frame();
				}
				Outline = Some(div().absolute().left(px(Bx)).top(px(By)).w(px(W)).h(px(H)).rounded(px(6.)).bg(Hsla { a: 0.22, ..Accent }).into_any_element());
			}
			None => self.landing = None,
		}

		self.refresh_hits();
		self.tell_window_where_the_icons_are();

		let Band: Option<AnyElement> = {
			let Live = self.band.as_ref().map(|B| (rect_of(B.start, B.cur), 1.0));
			let Fading = match (&self.band_fade, Live.is_none()) {
				(Some(F), true) => {
					let Left = band_fade_left(F.started.elapsed().as_secs_f32() * 1000.0, f32::from(crate::settings::selection_fade_ms(Cx.global::<crate::settings::Settings>())));
					if Left > 0.0 {
						Window.request_animation_frame();
						Some((F.rect, Left))
					} else {
						self.band_fade = None;
						None
					}
				}
				_ => None,
			};
			Live.or(Fading).and_then(|(R, Left)| {
				if R.width() < 3 && R.height() < 3 {
					return None;
				}
				let (X, Y, W, H) = self.map.rect(R);
				Some(
					div()
						.absolute()
						.left(px(X))
						.top(px(Y))
						.w(px(W))
						.h(px(H))
						.rounded(px(band_radius(W, H)))
						.bg(Hsla { a: 0.3 * Left, ..P.accent })
						.border_1()
						.border_color(Hsla { a: 0.85 * Left, ..P.accent })
						.into_any_element(),
				)
			})
		};

		let This = Cx.entity();
		let Events = canvas(
			|_, _, _| (),
			move |_, _, Window, _| {
				let T = This.clone();
				Window.on_mouse_event(move |Ev: &MouseMoveEvent, Phase, Window, Cx| {
					if Phase == DispatchPhase::Capture {
						T.update(Cx, |V, Cx| V.on_pointer_move(Ev, Window, Cx));
					}
				});
				let T = This.clone();
				Window.on_mouse_event(move |Ev: &MouseUpEvent, Phase, Window, Cx| {
					if Phase == DispatchPhase::Capture && Ev.button == MouseButton::Left {
						T.update(Cx, |V, Cx| V.on_pointer_up(Ev, Window, Cx));
					}
				});
			},
		)
		.absolute()
		.size_full();

		let NoteOverCanvas: Option<AnyElement> = match (&self.backend, self.items.is_empty()) {
			(None, _) => Some(t!("Yükleniyor…")),
			(Some(_), true) if self.load_note.is_none() && self.cover.is_none() => Some(t!("Bu masaüstünde öğe yok")),
			_ => None,
		}
		.map(|Text| div().absolute().left(px(0.)).top(px(0.)).w(px(Sw)).h(px(Sh)).flex().items_center().justify_center().text_color(white(0.85)).child(Text).into_any_element());
		let Scaled = self.map.scaled_down().then(|| self.map.percent());
		let Area = div()
			.id("desktop-canvas")
			.relative()
			.w_full()
			.h(px(Vh))
			.flex_shrink_0()
			.overflow_hidden();
		let Area = if LiveWallpaper { Area } else { Area.bg(P.card_bg) };
		let Area = Area
			.on_mouse_down(MouseButton::Left, Cx.listener(|This, Ev: &MouseDownEvent, Window, Cx| This.on_background_down(Ev, Window, Cx)))
			.on_mouse_down(MouseButton::Right, Cx.listener(|This, _: &MouseDownEvent, Window, Cx| This.on_background_right(Window, Cx)))
			.on_scroll(Cx.listener(|This, Ev: &ScrollEvent, _, Cx| This.on_wheel(Ev, Cx)))
			.on_drag_move::<ExternalPaths>(Cx.listener(|This, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| This.on_external_move(Ev, Cx)))
			.on_drop(Cx.listener(|This, Paths: &ExternalPaths, Window, Cx| This.on_external_drop_background(Paths, Window, Cx)))
			.child(Events)
			.children(Behind)
			.children(wallpaper)
			.children(Snow)
			.children(Tiles)
			.children(Front)
			.children(Outline)
			.children(Ghosts)
			.children(Band)
			.children(NoteOverCanvas)
			.children(self.cover_notice(&P));

		let Root = div()
			.id("desktop-view")
			.key_context(KeyContext::parse(super::CTX).unwrap_or_default())
			.track_focus(&self.focus)
			.size_full()
			.flex()
			.flex_col()
			.text_color(P.text);
		let Root = self.bind_actions(Root, Cx).child(Area);
		let Root = if self.cover.is_some() { Root } else { Root.child(self.status(&P, Scaled)) };
		Root.children(crate::prompt::current(Window, Cx)).children(crate::conflict_dialog::current(Window, Cx))

	}
}

impl Drop for DesktopView {
	fn drop(&mut self) {
		self.save_now();
	}
}

#[cfg(test)]
mod label_tests {
	use super::{Area, LightGrid, PictureShadows, Rect, Size, Shadow, Strength, WrapKey};

	#[test]
	fn a_move_uses_the_last_shadow_until_the_new_position_has_been_measured_once() {

		let Canvas = Size::new(128, 48);
		let Left = Area { canvas: Canvas, text: Rect::new(16, 16, 48, 31), font: 12 };
		let Right = Area { text: Left.text.offset(64, 0), ..Left };
		let Fallback = PictureShadows::lookup(None, Left, None);
		assert_eq!(Fallback.normal, Strength { glow: 0.42, copy: 0.26 });
		assert_eq!(Fallback.selected, Fallback.normal);

		let Data = (0..Canvas.w * Canvas.h).flat_map(|I| {
			let C = if I % Canvas.w < 64 { 0 } else { 255 };
			[C, C, C, 255]
		}).collect();
		let grid = LightGrid::new(&fw_win::thumbs::Bgra { width: Canvas.w, height: Canvas.h, data: Data });
		let mut Picture = PictureShadows::new(grid, vec![Left]);
		let Dark = PictureShadows::lookup(Some(&mut Picture), Left, None);
		assert_eq!(Dark.normal.glow, 0.0);
		assert!(Picture.pending.is_empty());
		assert_eq!(PictureShadows::lookup(Some(&mut Picture), Right, Some(Left)), Dark);
		assert_eq!(PictureShadows::lookup(Some(&mut Picture), Right, Some(Right)), Dark);
		assert_eq!(Picture.pending, [Right]);
		for Area in Picture.pending.drain(..) {
			Picture.strengths.insert(Area, Shadow::for_area(&Picture.grid, Area));
		}
		assert_eq!(PictureShadows::lookup(Some(&mut Picture), Right, None).normal.glow, 0.6);
		assert_eq!(PictureShadows::lookup(Some(&mut Picture), Left, Some(Right)), Dark);
		assert!(Picture.pending.is_empty());

	}

	#[test]
	fn only_the_same_name_width_size_family_and_line_limit_reuse_the_line_breaks() {

		let Key = |Name: &str, Width, size, Family: &'static str| WrapKey::new(Name, Width, size, &Family.into(), 2);
		let mut Cache = std::collections::HashSet::new();
		assert!(Cache.insert(Key("Notes.txt", 71.0, 12.0, "Segoe UI")));
		assert!(!Cache.insert(Key("Notes.txt", 71.0, 12.0, "Segoe UI")));
		assert!(Cache.insert(WrapKey::new("Notes.txt", 71.0, 12.0, &"Segoe UI".into(), 8)));
		assert!(Cache.insert(Key("Notes.txt", 71.0, 12.0, "Inal Sans")));
		assert!(Cache.insert(Key("Notes.txt", 71.0, 13.0, "Segoe UI")));
		assert!(Cache.insert(Key("Notes.txt", 70.0, 12.0, "Segoe UI")));
		assert!(Cache.insert(Key("Other.txt", 71.0, 12.0, "Segoe UI")));

	}
}

#[cfg(test)]
mod landing_tests {
	use super::{BAND_FADE_MS, Landing, band_fade_left, band_radius, landing_progress};
	use std::time::{Duration, Instant};

	#[test]
	fn the_landing_box_glides_to_the_next_cell_and_turns_mid_way() {

		assert_eq!(landing_progress(0.0, 110.0), 0.0);
		assert_eq!(landing_progress(110.0, 110.0), 1.0);
		assert_eq!(landing_progress(500.0, 110.0), 1.0);
		assert!(landing_progress(55.0, 110.0) > 0.8, "fast first, gentle at the end");
		assert_eq!(landing_progress(0.0, 0.0), 1.0, "animations off: it steps");
		let T0 = Instant::now();
		let mut B = Landing { from: (0.0, 0.0), to: (0.0, 0.0), started: T0 };
		assert_eq!(B.at(T0, 110.0), ((0.0, 0.0), false));
		B.head_for((100.0, 0.0), T0, 110.0);
		let (Mid, Moving) = B.at(T0 + Duration::from_millis(55), 110.0);
		assert!(Moving && Mid.0 > 80.0 && Mid.0 < 100.0, "{Mid:?}");
		B.head_for((100.0, 0.0), T0 + Duration::from_millis(55), 110.0);
		assert_eq!(B.at(T0 + Duration::from_millis(110), 110.0), ((100.0, 0.0), false));
		let Turn = T0 + Duration::from_millis(165);
		B.head_for((100.0, 80.0), Turn, 110.0);
		B.head_for((0.0, 80.0), Turn + Duration::from_millis(55), 110.0);
		let ((X, Y), _) = B.at(Turn + Duration::from_millis(55), 110.0);
		assert!(X == 100.0 && Y > 60.0 && Y < 80.0, "it turns from ({X}, {Y})");

	}

	#[test]
	fn the_released_rubber_band_fades_out_and_its_corners_round() {

		assert_eq!(band_fade_left(0.0, BAND_FADE_MS), 1.0);
		assert_eq!(band_fade_left(BAND_FADE_MS, BAND_FADE_MS), 0.0);
		assert_eq!(band_fade_left(BAND_FADE_MS * 2.0, BAND_FADE_MS), 0.0);
		assert!(band_fade_left(BAND_FADE_MS / 2.0, BAND_FADE_MS) > 0.5, "the ease-in holds it early");
		let Steps: Vec<f32> = (0..=10).map(|I| band_fade_left(BAND_FADE_MS * I as f32 / 10.0, BAND_FADE_MS)).collect();
		assert_eq!(band_fade_left(0.0, 0.0), 0.0, "zero duration is gone at once");
		assert!(band_fade_left(100.0, 400.0) > band_fade_left(100.0, BAND_FADE_MS), "a longer setting fades slower");
		assert!(Steps.windows(2).all(|w| w[0] >= w[1]), "never back: {Steps:?}");
		assert_eq!(band_radius(200.0, 100.0), 4.0);
		assert_eq!(band_radius(200.0, 4.0), 2.0);
		assert_eq!(band_radius(0.0, 100.0), 0.0);

	}
}

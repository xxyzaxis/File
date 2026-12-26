use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::future::{Either, select};
use fw_ui::input::{InputEvent, InputState};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::apps::App as AppEntry;
use fw_win::dock::IconSource;
use fw_win::dock::panel::{self as geo, CloseCause, PanelId};
use fw_win::dock::power::{self, Action as PowerAction, Menu as PowerMenu, Step as PowerStep};
use fw_win::dock::startapps;
use fw_win::dock::startkeys::{self, FieldAt};
use fw_win::dock::startlist::{self, Cursor, Move, Row};
use fw_win::dock::startpage::{self as page, Page, Spot};
use fw_win::dock::startpins::{self, Loaded, PinFile, Plan};

use super::icons::{self, IconCache};
use super::look::{Env, Palette};
use super::search::{self, Entry, Files, Note, Selection};
use crate::glass_watch::{self, PopupGlass};
use crate::quick_search::{self, Item, Section, Target};
use crate::search_pipe::{self, Reply};
use crate::settings::Settings;
use crate::t;
use crate::theme::{self, Palette as ThemePalette};

const PAD: f32 = page::SIDE_PAD;
const BOTTOM_H: f32 = page::FOOTER_H;
const CELL_W: f32 = page::CELL_W;
const RESULTS_TOP: f32 = page::TOP_PAD + page::SEARCH_H + page::SECTION_GAP;
const OUTCOME_WAIT: Duration = Duration::from_millis(300);
const QUIET: Duration = Duration::from_millis(350);
const INDEX_COLS: usize = 4;
const ROW_H: f32 = 40.0;

#[cfg(test)]
const PANEL_W: f32 = super::panel::START_SIZE.0;
const PANEL_H: f32 = super::panel::START_SIZE.1;

const FILES_PATIENCE: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
	Open,
	ShowInFolder,
}

struct AppMenu {
	app: AppEntry,
	at: Point<Pixels>,
	location: Option<PathBuf>,
	can_pin_dock: bool,
	pinned_dock: bool,
	in_folder: bool,
}

fn auto_start_due(Last: Option<Instant>, Now: Instant) -> bool {
	Last.is_none_or(|T| Now.duration_since(T) >= AUTO_START_EVERY)
}

const AUTO_START_EVERY: Duration = Duration::from_secs(60);

fn acts(Shown: bool, Closing: bool, Now: Instant, QuietUntil: Instant) -> bool {
	Shown && !Closing && Now >= QuietUntil
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppMenuItem {
	Pin,
	PinDock,
	Admin,
	Location,
	OutOfFolder,
	DesktopShortcut,
}

pub(super) fn app_link_cache() -> PathBuf {
	std::env::temp_dir().join("foldwick-app-links")
}

fn free_link_path(Dir: &std::path::Path, Name: &str) -> PathBuf {

	let First = Dir.join(format!("{Name}.lnk"));
	if !First.exists() {
		return First;
	}
	(2..1000).map(|N| Dir.join(format!("{Name} ({N}).lnk"))).find(|P| !P.exists()).unwrap_or(First)

}

impl AppMenu {
	fn items(&self) -> Vec<AppMenuItem> {

		let mut V = vec![AppMenuItem::Pin];
		if self.pinned_dock || self.can_pin_dock {
			V.push(AppMenuItem::PinDock);
		}
		if self.in_folder {
			V.push(AppMenuItem::OutOfFolder);
		}
		V.push(AppMenuItem::Admin);
		if self.location.is_some() {
			V.push(AppMenuItem::Location);
		}
		V.push(AppMenuItem::DesktopShortcut);
		V

	}
}

pub(super) fn dims(Cx: &App) -> page::Dims {

	let D = Cx.try_global::<Settings>().map_or(page::DIMS, |S| page::dims(S.dock_start_size));
	super::grow_host::start_room(Cx).map_or(D, |Room| page::narrowed(D, Room))

}

pub struct StartView {
	hwnd: isize,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	shown: bool,
	closing: bool,
	anim: Option<(Instant, bool)>,
	notice: Option<SharedString>,
	quiet_until: Instant,

	apps: Arc<Vec<AppEntry>>,
	rows: Vec<Row>,
	source: Option<Arc<Vec<AppEntry>>>,
	apps_ready: bool,
	apps_failed: bool,
	loading: bool,
	loading_user: bool,
	turkish: bool,
	pins: PinFile,
	pins_loaded: bool,
	pin_cells: Vec<usize>,
	pin_folders: Vec<Option<folder::PinFolder>>,
	pin_places: Vec<Vec<usize>>,
	folder: Option<folder::OpenFolder>,
	user: String,
	avatar: Option<Arc<RenderImage>>,
	avatar_px: u32,
	recs: Vec<home::RecEntry>,
	recs_wanted: bool,
	recs_loaded: bool,
	_recs_task: Option<Task<()>>,

	input: Entity<InputState>,
	placeholder_short: bool,
	query: String,
	best_is_file: bool,
	page: Page,
	spot: Option<Spot>,
	cursor: Option<Cursor>,
	grid_page: usize,
	layout: page::HomeLayout,
	pub(super) dims: page::Dims,
	wheel: page::WheelPager,
	page_button_drawn: bool,
	overview: bool,
	alphabet: Option<usize>,
	list_scroll: UniformListScrollHandle,
	results_scroll: ScrollHandle,
	reveal_results: bool,
	app_menu: Option<AppMenu>,
	app_hi: usize,
	power: PowerMenu,
	power_hi: usize,
	power_items: Vec<PowerAction>,
	power_since: Option<Instant>,
	confirm_yes: bool,
	_grace: Option<Task<()>>,
	power_on_shown: bool,
	page_focus: FocusHandle,
	settings_focus: FocusHandle,
	power_focus: FocusHandle,

	generation: u64,
	local_for: u64,
	local: Vec<Item>,
	files: Vec<Item>,
	files_state: Files,
	files_req: u64,
	entries: Vec<Entry>,
	selection: Selection,
	sel_ix: usize,
	pending: Option<How>,
	_search: Option<Task<()>>,
	_files: Option<Task<()>>,
	_starter: Option<Task<()>>,
	_apps_changed: Task<()>,
	auto_started: Option<Instant>,

	icons: IconCache,
	icon_scale: f32,
	_subs: Vec<Subscription>,

	drag: drag::DragState,

	detail: detail::Detail,
	_detail: Option<Task<()>>,
	pane_cursor: Option<usize>,
}

use std::cell::RefCell;
use std::rc::Rc;

#[path = "start_home.rs"]
mod home;
#[path = "start_row.rs"]
mod row;
#[path = "start_drag.rs"]
mod drag;
#[path = "start_pane.rs"]
mod detail;
#[path = "start_folder.rs"]
mod folder;

static WRITER: startpins::OrderedWriter = startpins::OrderedWriter::new();

fn pins_path() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join(startpins::FILE))
}

fn load_or_seed_pins(Apps: &[AppEntry]) -> Option<PinFile> {

	let Path = pins_path();
	let loaded = Path.as_ref().map_or(Loaded::Absent, |P| startpins::load_checked(P));
	match startpins::plan(loaded, !Apps.is_empty()) {
		Plan::Use(F) => Some(F),
		Plan::Wait => None,
		Plan::Seed { base: Base, set_aside: SetAside } => {
			if SetAside && let Some(P) = &Path {
				match startpins::set_aside(P) {
					Ok(To) => log::warn!("start pins: {} could not be read, kept as {}", P.display(), To.display()),
					Err(E) => {
						log::warn!("start pins: {} could not be read nor set aside ({E}); left alone", P.display());
						return None;
					}
				}
			}
			let Taskbar = fw_win::dock::pins::read_pins_checked();
			let F = startpins::seeded_file(Base, Taskbar.as_deref(), Apps)?;
			save_pins(F.clone());
			Some(F)
		}
	}

}

fn save_pins(File: PinFile) {

	let Some(Path) = pins_path() else { return };
	let Ticket = WRITER.ticket();
	std::thread::spawn(move || {
		if let Err(E) = WRITER.write(Ticket, &Path, &File) {
			log::warn!("start pins: cannot save {}: {E}", Path.display());
		}
	});

}

pub fn dock_pin_state(App: &fw_win::dock::DockApp, Cx: &App) -> Option<bool> {

	if !Cx.global::<Settings>().dock_own_start {
		return None;
	}
	if let Some(View) = super::panel::view(Cx).filter(|V| V.read(Cx).pins_loaded) {
		let S = View.read(Cx);
		let I = startpins::app_for_dock(App, &S.apps)?;
		return Some(S.pins.is_pinned(&S.apps[I].id));
	}
	let Some(Apps) = quick_search::apps_if_read() else {
		std::thread::spawn(|| {
			let _ = quick_search::apps();
		});
		return None;
	};
	let I = startpins::app_for_dock(App, &Apps)?;
	let Pinned = match pins_path().map(|P| startpins::load_checked(&P)) {
		Some(Loaded::Found(F)) => F.is_pinned(&Apps[I].id),
		_ => false,
	};
	Some(Pinned)

}

pub fn pin_dock_app(App: fw_win::dock::DockApp, Pin: bool, Cx: &mut App) {

	let mut Done = false;
	if let Some(View) = super::panel::view(Cx).filter(|V| V.read(Cx).pins_loaded) {
		View.update(Cx, |S, Cx| {
			let Some(I) = startpins::app_for_dock(&App, &S.apps) else { return };
			let entry = S.apps[I].clone();
			if !set_pin(&mut S.pins, &entry, Pin) {
				return;
			}
			S.rebuild_pin_cells();
			save_pins(S.pins.clone());
			Done = true;
			Cx.notify();
		});
		if Done {
			return;
		}
	}
	std::thread::spawn(move || {
		let Apps = quick_search::apps();
		let Some(I) = startpins::app_for_dock(&App, &Apps) else {
			log::info!("start pins: the dock's app is not in All apps, so it cannot be pinned in Start");
			return;
		};
		let Some(mut Pins) = load_or_seed_pins(&Apps) else { return };
		if set_pin(&mut Pins, &Apps[I], Pin) {
			save_pins(Pins);
		}
	});

}

fn set_pin(Pins: &mut PinFile, App: &AppEntry, Pin: bool) -> bool {
	if Pin {
		Pins.pin(App)
	} else if Pins.unpin(&App.id) {
		fw_win::dock::startdrag::tidy_folders(&mut Pins.pins);
		true
	} else {
		false
	}
}

impl StartView {
	pub fn new(Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Input = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(placeholder_for(FieldAt::Top)));
		let Subs = vec![Cx.subscribe_in(&Input, Window, |this: &mut Self, _, ev: &InputEvent, _, Cx| {
			if let InputEvent::Change = ev {
				this.on_query_changed(Cx);
			}
		})];
		let Me = StartView {
			hwnd: crate::look::window::hwnd_of(Window),
			popup: None,
			_watch: None,
			shown: false,
			closing: false,
			anim: None,
			notice: None,
			quiet_until: Instant::now(),
			apps: Arc::new(Vec::new()),
			rows: Vec::new(),
			source: None,
			apps_ready: false,
			apps_failed: false,
			loading: false,
			loading_user: false,
			turkish: fw_win::encoding::user_locale_is_turkish(),
			pins: PinFile::default(),
			pins_loaded: false,
			pin_cells: Vec::new(),
			pin_folders: Vec::new(),
			pin_places: Vec::new(),
			folder: None,
			user: String::new(),
			avatar: None,
			avatar_px: 0,
			recs: Vec::new(),
			recs_wanted: true,
			recs_loaded: false,
			_recs_task: None,
			input: Input,
			placeholder_short: false,
			query: String::new(),
			best_is_file: false,
			page: Page::Home,
			spot: None,
			cursor: None,
			grid_page: 0,
			layout: page::home_layout_in(dims(Cx), dims(Cx).max_h, 0, page::REC_MAX),
			dims: dims(Cx),
			wheel: page::WheelPager::default(),
			page_button_drawn: false,
			overview: false,
			alphabet: None,
			list_scroll: UniformListScrollHandle::new(),
			results_scroll: ScrollHandle::new(),
			reveal_results: false,
			app_menu: None,
			app_hi: 0,
			power: PowerMenu::Closed,
			power_hi: 0,
			power_items: power::items(false, false),
			power_since: None,
			confirm_yes: false,
			_grace: None,
			power_on_shown: false,
			page_focus: Cx.focus_handle(),
			settings_focus: Cx.focus_handle(),
			power_focus: Cx.focus_handle(),
			generation: 0,
			local_for: 0,
			local: Vec::new(),
			files: Vec::new(),
			files_state: Files::Idle,
			files_req: 0,
			entries: Vec::new(),
			selection: Selection::First,
			sel_ix: 0,
			pending: None,
			_search: None,
			_files: None,
			_starter: None,
			_apps_changed: Self::follow_apps(Cx),
			auto_started: None,
			icons: IconCache::default(),
			icon_scale: 0.0,
			_subs: Subs,
			drag: drag::DragState::default(),
			detail: detail::Detail::default(),
			_detail: None,
			pane_cursor: None,
		};
		Me

	}

	fn follow_apps(Cx: &mut Context<Self>) -> Task<()> {

		let mut Changed = quick_search::apps_changed();
		Cx.spawn(async move |This, Cx| {
			while futures::StreamExt::next(&mut Changed).await.is_some() {
				let Alive = This.update(Cx, |Me, Cx| {
					if Me.open() {
						Me.load_data(Cx);
					}
				});
				if Alive.is_err() {
					return;
				}
			}
		})

	}

	pub fn on_open(&mut self, _dark: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.notice = None;
		self.anim = Some((Instant::now(), true));
		self.app_menu = None;
		self.power = PowerMenu::Closed;
		self.power_since = None;
		self.confirm_yes = false;
		self._grace = None;
		self.page = Page::Home;
		self.overview = Cx.global::<Settings>().dock_start_app_overview;
		self.dims = dims(Cx);
		self.alphabet = None;
		self.spot = None;
		self.cursor = None;
		self.grid_page = 0;
		self.wheel = page::WheelPager::default();
		self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
		self.pending = None;
		self.reset_drag(Cx);
		self.reset_query(Window, Cx);
		quick_search::reload_usage();
		self.load_data(Cx);
		self.load_recs(Cx);
		Cx.notify();

	}

	pub fn on_reopen(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.anim = None;
		super::panel::set_typed(&self.query, Cx);
		if search::wants_files(&self.query) {
			self.run_local(Cx);
			self.request_files(Cx);
		}
		self.focus_field(Window, Cx);
		Cx.notify();

	}

	pub fn sync_placeholder(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Short = field_at(Cx) == FieldAt::Bottom;
		if Short != self.placeholder_short {
			self.placeholder_short = Short;
			let Text = if Short { "" } else { placeholder_for(FieldAt::Top) };
			self.input.update(Cx, |S, Cx| S.set_placeholder(Text, Window, Cx));
		}

	}

	pub fn focus_search(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {
		if self.open() {
			self.focus_field(Window, Cx);
		}
	}

	pub fn show_power_menu(&mut self, Cx: &mut Context<Self>) {
		if self.open() && self.shown {
			self.app_menu = None;
			self.power_hi = 0;
			self.set_power(PowerMenu::Open, Cx);
		} else {
			self.power_on_shown = true;
		}
	}

	pub fn open_field_menu(&mut self, ScreenPos: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {
		if self.open() {
			self.focus_field(Window, Cx);
			let At = ScreenPos - Window.bounds().origin;
			crate::text_menu::show_at(&self.input, At, Window, Cx);
		}
	}

	pub fn on_shown(&mut self, Dark: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.popup.is_none() && self.shown {
			self.popup = Some(match super::grow_host::shape_for_attach(PanelId::START, Cx) {
				Some((Shape, Radius)) => PopupGlass::start_dock_panel_shaped(self.hwnd, Dark, Shape, Radius),
				None => PopupGlass::start_dock_panel(self.hwnd, Dark),
			});
			self._watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.popup.as_mut()));
		}
		self.sync_placeholder(Window, Cx);
		self.focus_field(Window, Cx);
		if std::mem::take(&mut self.power_on_shown) {
			self.power_hi = 0;
			self.set_power(PowerMenu::Open, Cx);
		}
		Cx.notify();

	}

	pub fn on_close(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.cancel_drag(Cx);
		self.closing = true;
		self.anim = Some((Instant::now(), false));
		self._search = None;
		self._files = None;
		self._starter = None;
		self._grace = None;
		self.pending = None;
		self.files_req = 0;
		self.app_menu = None;
		self.folder = None;
		self.power = PowerMenu::Closed;
		self.power_on_shown = false;
		Cx.notify();

	}

	pub fn on_hidden(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.cancel_drag(Cx);
		self.shown = false;
		self.closing = false;
		self.anim = None;
		self.popup = None;
		self._watch = None;
		self.trim_icons_on_hide(Cx);
		self._recs_task = None;
		self.reset_query(Window, Cx);
		Cx.notify();

	}

	fn open(&self) -> bool {
		self.shown && !self.closing
	}

	fn live(&self) -> bool {
		acts(self.shown, self.closing, Instant::now(), self.quiet_until)
	}

	fn say(&mut self, Text: impl Into<SharedString>, Cx: &mut Context<Self>) {

		self.notice = Some(Text.into());
		Cx.notify();

	}

	fn reset_query(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.query.clear();
		self.generation += 1;
		self.local.clear();
		self.files.clear();
		self.files_state = Files::Idle;
		self.entries.clear();
		self.selection = Selection::First;
		self.sel_ix = 0;
		self.detail = detail::Detail::default();
		self._detail = None;
		self.pane_cursor = None;
		self.input.update(Cx, |S, Cx| S.set_value("", Window, Cx));
		super::panel::set_typed("", Cx);

	}

	fn focus_field(&self, Window: &mut Window, Cx: &mut Context<Self>) {
		self.input.update(Cx, |S, Cx| S.focus(Window, Cx));
	}

	fn load_data(&mut self, Cx: &mut Context<Self>) {

		crate::settings_rows::warm();
		self.load_user(Cx);
		if self.loading {
			return;
		}
		self.loading = true;
		let Turkish = self.turkish;
		let HavePins = self.pins_loaded;
		let Last = self.source.clone();
		Cx.spawn(async move |This, Cx| {
			let Work = Cx.background_executor().spawn(async move {
				let List = quick_search::apps();
				let Fresh = Last.as_ref().is_none_or(|L| !Arc::ptr_eq(L, &List));
				let Sorted = Fresh.then(|| {
					startlist::sort_and_rows((*List).clone(), Turkish)
				});
				let Pins = if HavePins { None } else { load_or_seed_pins(&List) };
				(List, Sorted, Pins)
			});
			let (List, Sorted, Pins) = Work.await;
			let _ = This.update(Cx, |Me, Cx| {
				Me.loading = false;
				let Newer = quick_search::apps_if_read().is_some_and(|L| !Arc::ptr_eq(&L, &List));
				Me.source = Some(List);
				if let Some((V, Rows)) = Sorted {
					Me.apps_ready = !V.is_empty();
					Me.apps_failed = V.is_empty();
					Me.apps = Arc::new(V);
					Me.rows = Rows;
				}
				if let Some(P) = Pins {
					Me.pins = P;
					Me.pins_loaded = true;
				}
				Me.rebuild_pin_cells();
				Cx.notify();
				if Newer && Me.open() {
					Me.load_data(Cx);
				}
			});
		})
		.detach();

	}

	fn load_user(&mut self, Cx: &mut Context<Self>) {

		let WantUser = self.user.is_empty();
		let AvatarPx = home::avatar_px(Cx.global::<Env>().scale);
		let WantAvatar = self.avatar_px != AvatarPx;
		if self.loading_user || !(WantUser || WantAvatar) {
			return;
		}
		self.loading_user = true;
		Cx.spawn(async move |This, Cx| {
			let Work = Cx.background_executor().spawn(async move {
				let User = WantUser.then(fw_win::dock::power::display_name);
				let Avatar = WantAvatar.then(|| fw_win::dock::startuser::account_picture(AvatarPx));
				(User, Avatar)
			});
			let (User, Avatar) = Work.await;
			let _ = This.update(Cx, |Me, Cx| {
				Me.loading_user = false;
				if let Some(U) = User {
					Me.user = U;
				}
				if let Some(Picture) = Avatar {
					Me.avatar_px = AvatarPx;
					let Old = std::mem::replace(&mut Me.avatar, Picture.and_then(icons::to_image));
					super::tray_strip::retire(Old.into_iter().collect(), Cx);
				}
				Cx.notify();
			});
		})
		.detach();

	}

	fn rebuild_pin_cells(&mut self) {

		let Shown = fw_win::dock::startdrag::shown_in(&self.pins, &self.apps);
		let AppOf: std::collections::HashMap<usize, usize> = Shown.iter().copied().zip(self.pins.resolve(&self.apps).into_iter().map(|(I, _)| I)).collect();
		self.pin_places = fw_win::dock::startdrag::tiles(&self.pins.pins, &Shown);
		self.pin_cells.clear();
		self.pin_folders.clear();
		for Tile in &self.pin_places {
			let Apps: Vec<usize> = Tile.iter().filter_map(|P| AppOf.get(P).copied()).collect();
			self.pin_cells.push(Apps.first().copied().unwrap_or(0));
			let Name = self.pins.pins.get(Tile[0]).and_then(|P| P.folder.clone());
			self.pin_folders.push(Name.filter(|_| Apps.len() > 1).map(|Name| folder::PinFolder { name: Name, apps: Apps }));
		}
		if self.folder.as_ref().is_some_and(|F| self.pin_folders.get(F.tile).and_then(Option::as_ref).is_none_or(|G| G.name != F.name)) {
			self.folder = None;
		}
		if let Some(Spot::Pin(I)) = self.spot
			&& I >= self.pin_cells.len()
		{
			self.spot = None;
		}
		self.grid_page = page::clamp_page(self.grid_page, self.layout.pages);

	}

	fn on_query_changed(&mut self, Cx: &mut Context<Self>) {

		let Q = self.input.read(Cx).value().to_string();
		if Q == self.query {
			return;
		}
		self.query = Q.clone();
		self.alphabet = None;
		self.best_is_file = quick_search::best_is_a_file(&Q);
		super::panel::set_typed(&Q, Cx);
		self.cursor = None;
		self.spot = None;
		self.generation += 1;
		self.selection = Selection::First;
		self.sel_ix = 0;
		self.pending = None;
		self.app_menu = None;
		if !search::wants_files(&Q) {
			self._search = None;
			self._files = None;
			self.local.clear();
			self.files.clear();
			self.files_state = Files::Idle;
			self.entries.clear();
			Cx.notify();
			return;
		}
		self.reveal_results = true;
		self.run_local(Cx);
		self.request_files(Cx);
		Cx.notify();

	}

	fn run_local(&mut self, Cx: &mut Context<Self>) {

		let Generation = self.generation;
		let Query = self.query.clone();
		let S = Cx.global::<Settings>();
		let (Engine, Bookmarks) = (S.web_search, S.quick_search_bookmarks);
		let Work = Cx.background_spawn(async move { quick_search::search_local(&Query, Engine, Bookmarks) });
		self._search = Some(Cx.spawn(async move |This, Cx| {
			let Local = Work.await;
			let _ = This.update(Cx, |Me, Cx| {
				if Me.generation != Generation {
					return;
				}
				Me.local = Local;
				Me.local_for = Generation;
				Me.rebuild_entries();
				Me.reveal_results = true;
				Cx.notify();
				Me.run_pending(Cx);
			});
		}));

	}

	fn request_files(&mut self, Cx: &mut Context<Self>) {

		let Id = search_pipe::next_id();
		self.files_req = Id;
		if self.files_state != Files::Starting {
			self.files_state = Files::Pending;
		}
		let Req = search_pipe::Request { id: Id, query: self.query.clone() };
		let Ask = Cx.background_spawn(async move { search_pipe::ask(&Req) });
		self._files = Some(Cx.spawn(async move |This, Cx| {
			let Sent = Ask.await;
			let Waiting = This.update(Cx, |Me, Cx| {
				if Me.files_req != Id {
					return false;
				}
				if Sent {
					Me.files_state = Files::Pending;
					return true;
				}
				if Me.files_state != Files::Starting {
					let Now = Instant::now();
					if auto_start_due(Me.auto_started, Now) {
						Me.auto_started = Some(Now);
						Me.start_main(Cx);
						return false;
					}
					Me.files_state = Files::NoMain;
				}
				Me.rebuild_entries();
				Cx.notify();
				Me.run_pending(Cx);
				false
			});
			if !matches!(Waiting, Ok(true)) {
				return;
			}
			Cx.background_executor().timer(FILES_PATIENCE).await;
			let _ = This.update(Cx, |Me, Cx| {
				if Me.files_req == Id && Me.files_state == Files::Pending {
					Me.files_state = Files::Silent;
					Me.rebuild_entries();
					Cx.notify();
					Me.run_pending(Cx);
				}
			});
		}));

	}

	pub fn files_arrived(&mut self, Reply: Reply, Cx: &mut Context<Self>) {

		if Reply.id != self.files_req || !self.shown {
			return;
		}
		self.files = Reply.hits.iter().map(search::item_of).collect();
		self.files_state = Files::Done(Reply.index);
		self.rebuild_entries();
		Cx.notify();
		self.run_pending(Cx);

	}

	fn rebuild_entries(&mut self) {

		self.entries = search::entries(&self.query, &self.local, &self.files, self.files_state);
		self.sel_ix = self.selection.index(&self.entries);

	}

	fn run_pending(&mut self, Cx: &mut Context<Self>) {
		if self.pending.is_some() && !self.must_wait() {
			let How = self.pending.take().unwrap_or(How::Open);
			self.activate(How, Cx);
		}
	}

	fn must_wait(&self) -> bool {
		self.local_for != self.generation || search::enter_must_wait(&self.selection, &self.entries, self.files_state, self.best_is_file)
	}

	fn move_selection(&mut self, Up: bool) {

		let N = self.entries.len();
		if N == 0 {
			return;
		}
		let Ix = startkeys::results_step(self.sel_ix, Up, N);
		self.selection = Selection::at(&self.entries, Ix);
		self.sel_ix = Ix;
		self.reveal_results = true;

	}

	fn finish(&mut self, Cx: &mut Context<Self>) {

		self.closing = true;
		Cx.defer(|Cx| super::panel::close(CloseCause::Chosen, Cx));

	}

	fn quiet(&mut self) {
		self.quiet_until = Instant::now() + QUIET;
	}

	fn let_it_come_forward() {
		fw_win::look::win::allow_any_foreground();
	}

	fn run_then_close(&mut self, Failure: impl FnOnce(&anyhow::Error) -> String + 'static, Job: impl FnOnce() -> anyhow::Result<()> + Send + 'static, Cx: &mut Context<Self>) {

		Self::let_it_come_forward();
		self.closing = true;
		self.notice = None;
		let Work = Cx.background_spawn(async move { Job() });
		let Timer = Cx.background_executor().timer(OUTCOME_WAIT);
		Cx.spawn(async move |This, Cx| {
			let Result = match select(Work, Timer).await {
				Either::Left((Result, _)) => Some(Result),
				Either::Right((_, Work)) => {
					Work.detach();
					None
				}
			};
			let _ = This.update(Cx, |Me, Cx| match Result {
				Some(Err(E)) if !startapps::is_cancelled(&E) => {
					let Text = Failure(&E);
					log::warn!("start: {Text}: {E:#}");
					Me.closing = false;
					Me.say(Text, Cx);
				}
				Some(Err(_)) => {
					Me.closing = false;
					Cx.notify();
				}
				_ => Me.finish(Cx),
			});
		})
		.detach();
		Cx.notify();

	}

	fn launch_app(&mut self, App: AppEntry, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		quick_search::remember(&Item { target: Target::App { id: App.id.clone(), name: App.name.clone() }, title: App.name.clone(), detail: String::new(), section: Section::Apps, score: 0 });
		self.run_then_close(crate::shellless::start_failure_text, move || startapps::launch(&App), Cx);

	}

	fn launch_app_as_admin(&mut self, App: AppEntry, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		self.run_then_close(crate::shellless::start_failure_text, move || startapps::launch_as_admin(&App), Cx);

	}

	fn desktop_shortcut(App: AppEntry) {
		std::thread::spawn(move || {
			let Made = fw_win::sta::call(Duration::from_secs(15), move || {
				let Link = fw_win::dock::startdrag::link_for(&App, &app_link_cache())?;
				let Desktop = fw_win::desktop::items::user_desktop_dir()?;
				let To = free_link_path(&Desktop, &fw_win::dock::startdrag::link_file_name(&App.name, &App.id));
				std::fs::copy(&Link, &To).ok().map(|_| To)
			});
			if Made.flatten().is_none() {
				log::warn!("start: no desktop shortcut could be made for an app");
			}
		});
	}

	fn show_app_location(&mut self, Path: PathBuf, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		Self::let_it_come_forward();
		super::actions::run_foldwick(super::actions::show_in_folder_args(&Path));
		self.finish(Cx);

	}

	fn open_in_shell(Path: PathBuf) {

		Self::let_it_come_forward();
		std::thread::spawn(move || {
			super::panel_parts::open_now("start: a file or folder could not be opened", move || fw_win::openrules::open(&Path));
		});

	}

	fn toggle_pin(&mut self, App: &AppEntry, Cx: &mut Context<Self>) {

		if !self.live() || !self.pins_loaded {
			return;
		}
		if self.pins.unpin(&App.id) {
			fw_win::dock::startdrag::tidy_folders(&mut self.pins.pins);
		} else {
			self.pins.pin(App);
		}
		self.rebuild_pin_cells();
		save_pins(self.pins.clone());
		Cx.notify();

	}

	fn open_menu(&mut self, App: AppEntry, At: Point<Pixels>, Cx: &mut Context<Self>) {
		self.open_menu_with(App, At, false, Cx);
	}

	fn open_menu_in_folder(&mut self, App: AppEntry, At: Point<Pixels>, Cx: &mut Context<Self>) {
		self.open_menu_with(App, At, true, Cx);
	}

	fn open_menu_with(&mut self, App: AppEntry, At: Point<Pixels>, InFolder: bool, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		self.power = PowerMenu::Closed;
		self.app_hi = 0;
		let Id = App.id.clone();
		let A = App.clone();
		let PinnedDock = self.detail.loaded
			&& matches!(
				self.entries.get(self.sel_ix),
				Some(Entry::Item(Item { target: Target::App { id: sel, .. }, .. })) if sel.eq_ignore_ascii_case(&Id)
			)
			&& self.detail.pinned_dock;
		self.app_menu = Some(AppMenu { app: App, at: At, location: None, can_pin_dock: true, pinned_dock: PinnedDock, in_folder: InFolder });
		Cx.spawn(async move |This, Cx| {
			let (Loc, (CanPinDock, PinnedDock)) = Cx
				.background_executor()
				.spawn(async move { (startapps::location(&A), crate::dock::own_pins::start_app_dock_state(&A)) })
				.await;
			let _ = This.update(Cx, |Me, Cx| {
				if let Some(M) = Me.app_menu.as_mut()
					&& M.app.id == Id
				{
					M.location = Loc;
					M.can_pin_dock = CanPinDock;
					M.pinned_dock = PinnedDock;
					Cx.notify();
				}
			});
		})
		.detach();
		Cx.notify();

	}

	fn app_menu_do(&mut self, item: AppMenuItem, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		let Some(M) = self.app_menu.take() else { return };
		match item {
			AppMenuItem::Pin => self.toggle_pin(&M.app, Cx),
			AppMenuItem::PinDock if M.pinned_dock => {
				if let Some(Entry::Item(Item { target: Target::App { id: Id, .. }, .. })) = self.entries.get(self.sel_ix)
					&& Id.eq_ignore_ascii_case(&M.app.id)
				{
					self.detail.pinned_dock = false;
				}
				crate::dock::own_pins::unpin_start_app(M.app, Cx);
			}
			AppMenuItem::PinDock => {
				let Id = M.app.id.clone();
				let This = Cx.entity().downgrade();
				crate::dock::own_pins::pin_start_app_then(M.app, Cx, move |Pinned, Cx| {
					if !Pinned {
						return;
					}
					let _ = This.update(Cx, |Me, Cx| {
						if let Some(Entry::Item(Item { target: Target::App { id: Sel, .. }, .. })) = Me.entries.get(Me.sel_ix)
							&& Sel.eq_ignore_ascii_case(&Id)
						{
							Me.detail.pinned_dock = true;
						}
						Me.say(t!("Dock'a sabitlendi"), Cx);
						Cx.notify();
					});
				});
			}
			AppMenuItem::Admin => self.launch_app_as_admin(M.app, Cx),
			AppMenuItem::OutOfFolder => self.take_out_of_folder(&M.app, Cx),
			AppMenuItem::Location => {
				if let Some(P) = M.location {
					self.show_app_location(P, Cx);
				}
			}
			AppMenuItem::DesktopShortcut => Self::desktop_shortcut(M.app),
		}
		self.quiet();
		Cx.notify();

	}

	fn keyboard_menu_target(&self) -> Option<(AppEntry, Point<Pixels>)> {

		if !self.query.trim().is_empty() {
			return match self.entries.get(self.sel_ix) {
				Some(Entry::Item(Item { target: Target::App { id: Id, name: Name }, .. })) => {
					Some((AppEntry { id: Id.clone(), name: Name.clone() }, point(px(PAD + 60.0), px(RESULTS_TOP + 24.0 + self.sel_ix.min(8) as f32 * 46.0f32))))
				}
				_ => None,
			};
		}
		match (self.page, self.spot, self.cursor) {
			(Page::Home, Some(Spot::Pin(I)), _) => {
				if self.folder_at(I).is_some() {
					return None;
				}
				let App = self.pin_cells.get(I).and_then(|&A| self.apps.get(A)).cloned()?;
				let (Col, row) = (I % self.dims.cols, (I % self.layout.per_page.max(1)) / self.dims.cols);
				let Top = RESULTS_TOP + page::HEAD_H;
				Some((App, point(px(PAD + Col as f32 * self.dims.cell + self.dims.cell / 2.0), px(Top + row as f32 * page::TILE_H + page::TILE_H / 2.0))))
			}
			(_, _, Some(Cursor::App(J))) => {
				let App = self.apps.get(J).cloned()?;
				Some((App, point(px(PAD + 80.0), px(RESULTS_TOP + page::HEAD_H + PANEL_H / 4.0))))
			}
			_ => None,
		}

	}

	fn activate(&mut self, How: How, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		if self.query.trim().is_empty() {
			let App = match (self.page, self.spot, self.cursor) {
				(Page::Home, Some(Spot::Pin(I)), _) if self.folder_at(I).is_some() => {
					self.open_folder(I, Cx);
					None
				}
				(Page::Home, Some(Spot::Pin(I)), _) => self.pin_cells.get(I).and_then(|&A| self.apps.get(A)).cloned(),
				(Page::Home, Some(Spot::Rec(J)), _) => {
					self.activate_rec(J, How, Cx);
					None
				}
				(_, _, Some(Cursor::App(J))) => self.apps.get(J).cloned(),
				_ => None,
			};
			if let Some(App) = App {
				self.activate_app(App, How, Cx);
			}
			return;
		}
		if self.must_wait() {
			self.pending = Some(How);
			return;
		}
		let Some(entry) = self.entries.get(self.sel_ix).cloned() else { return };
		match entry {
			Entry::StartMain => self.start_main(Cx),
			Entry::Item(item) => {
				let Engine = Cx.global::<Settings>().web_search;
				match (&item.target, How) {
					(Target::App { id: Id, name: Name }, How) => {
						if matches!(How, How::Open) {
							quick_search::remember_pick(&self.query, &item.target);
						}
						self.activate_app(AppEntry { id: Id.clone(), name: Name.clone() }, How, Cx);
						return;
					}
					(Target::Path { path: Path, .. }, How::ShowInFolder) => self.show_app_location(Path.clone(), Cx),
					(Target::Path { path: Path, dir: true }, How::Open) => {
						Self::let_it_come_forward();
						super::actions::run_foldwick(vec![Path.display().to_string()]);
						self.finish(Cx);
					}
					(Target::Path { path: Path, dir: false }, How::Open) => {
						Self::open_in_shell(Path.clone());
						self.finish(Cx);
					}
					(Target::Url { url: Url }, _) => {
						Self::open_in_shell(PathBuf::from(Url));
						self.finish(Cx);
					}
					(Target::Web { query: Query }, _) => {
						Self::open_in_shell(PathBuf::from(quick_search::web_url(Engine, Query)));
						self.finish(Cx);
					}
					(Target::Setting { launch: Launch, .. }, _) => {
						let Launch = Launch.clone();
						Self::let_it_come_forward();
						std::thread::spawn(move || {
							super::panel_parts::open_now("start: a settings page could not be opened", move || crate::settings_rows::open(&Launch));
						});
						self.finish(Cx);
					}
					(Target::Calc { result: Result }, _) => {
						Cx.write_to_clipboard(ClipboardItem::new_string(Result.clone()));
						self.finish(Cx);
					}
					(Target::RecycleBin, _) => {
						Self::let_it_come_forward();
						super::actions::run_foldwick(vec!["shell:RecycleBinFolder".to_string()]);
						self.finish(Cx);
					}
				}
				quick_search::remember_for(&self.query, &item);
			}
		}

	}

	fn activate_app(&mut self, App: AppEntry, How: How, Cx: &mut Context<Self>) {
		match How {
			How::Open => self.launch_app(App, Cx),
			How::ShowInFolder => {
				Cx.spawn(async move |This, Cx| {
					let A = App.clone();
					let Loc = Cx.background_executor().spawn(async move { startapps::location(&A) }).await;
					let _ = This.update(Cx, |Me, Cx| match Loc {
						Some(P) => Me.show_app_location(P, Cx),
						None => Me.say(t!("Bu uygulamanın klasörü yok"), Cx),
					});
				})
				.detach();
			}
		}
	}

	fn start_main(&mut self, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		super::actions::start_main_in_background();
		self.files_state = Files::Starting;
		self.rebuild_entries();
		self._starter = Some(Cx.spawn(async move |This, Cx| {
			for _ in 0..16usize {
				Cx.background_executor().timer(Duration::from_millis(1500)).await;
				let Up = Cx.background_executor().spawn(async { search_pipe::main_is_running() }).await;
				if Up {
					let _ = This.update(Cx, |Me, Cx| {
						if Me.shown && !Me.query.trim().is_empty() {
							Me.request_files(Cx);
							Cx.notify();
						}
					});
					return;
				}
			}
			let _ = This.update(Cx, |Me, Cx| {
				if Me.files_state == Files::Starting {
					Me.files_state = Files::NoMain;
					Me.rebuild_entries();
					Cx.notify();
				}
			});
		}));
		Cx.notify();

	}

	fn set_power(&mut self, Menu: PowerMenu, Cx: &mut Context<Self>) {

		let Before = self.power;
		self.power = Menu;
		if Menu == PowerMenu::Open && Before == PowerMenu::Closed {
			self.power_items = power::items(power::hibernate_offered(), power::switch_user_offered());
		}
		if matches!(Menu, PowerMenu::Confirming(_)) {
			if Before != Menu {
				self.power_since = Some(Instant::now());
				self.confirm_yes = false;
				self._grace = Some(Cx.spawn(async move |This, Cx| {
					Cx.background_executor().timer(Duration::from_millis(power::CONFIRM_GRACE_MS + 20)).await;
					let _ = This.update(Cx, |_, Cx| Cx.notify());
				}));
			}
		} else {
			self.power_since = None;
			self._grace = None;
		}
		Cx.notify();

	}

	fn yes_counts(&self) -> bool {
		self.power_since.is_some_and(|T| power::yes_counts(T.elapsed().as_millis() as u64))
	}

	fn choose_power(&mut self, action: PowerAction, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		let (Menu, Step) = self.power.choose(action, super::skip_power_confirmation(Cx));
		self.quiet();
		self.set_power(Menu, Cx);
		self.run_power(Step, Cx);

	}

	fn answer_power(&mut self, Yes: bool, Cx: &mut Context<Self>) {

		if !self.live() || (Yes && !self.yes_counts()) {
			return;
		}
		let (Menu, Step) = self.power.answer(Yes);
		self.quiet();
		self.set_power(Menu, Cx);
		self.run_power(Step, Cx);

	}

	fn run_power(&mut self, Step: PowerStep, Cx: &mut Context<Self>) {

		if let PowerStep::Run(action) = Step {
			self.run_then_close(|_| t!("Bu işlem yapılamadı. Yeniden deneyin.").to_string(), move || power::perform(action), Cx);
		}
		Cx.notify();

	}

	fn tab(&mut self, Back: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		use page::TabStop;
		let field_at = field_at(Cx);
		let At = if self.page_focus.is_focused(Window) {
			TabStop::PageButton
		} else if self.settings_focus.is_focused(Window) {
			TabStop::Gear
		} else if self.power_focus.is_focused(Window) {
			TabStop::Power
		} else {
			TabStop::Field
		};
		match startkeys::tab_stop(field_at, At, Back, self.page_button_drawn) {
			TabStop::Field => self.focus_field(Window, Cx),
			TabStop::PageButton => Window.focus(&self.page_focus, Cx),
			TabStop::Gear => Window.focus(&self.settings_focus, Cx),
			TabStop::Power => Window.focus(&self.power_focus, Cx),
		}
		Cx.notify();

	}

	fn on_key(&mut self, Ev: &KeyDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		let Key = Ev.keystroke.key.as_str();
		if !self.open() {
			Cx.stop_propagation();
			return;
		}
		let M = Ev.keystroke.modifiers;
		if Ev.is_held && Key == "enter" {
			Cx.stop_propagation();
			return;
		}
		if self.drag_active() {
			if Key == "escape" {
				self.cancel_drag(Cx);
			}
			Cx.stop_propagation();
			return;
		}
		self.notice = None;
		let Footer = self.page_focus.is_focused(Window) || self.settings_focus.is_focused(Window) || self.power_focus.is_focused(Window);

		if self.power != PowerMenu::Closed {
			match (self.power, Key) {
				(_, "escape") => {
					let (Menu, _) = self.power.escape();
					self.set_power(Menu, Cx);
					Cx.stop_propagation();
				}
				(PowerMenu::Open, "up" | "down") => {
					self.power_hi = startlist::step_results(self.power_hi, Key == "up", self.power_items.len());
					Cx.stop_propagation();
					Cx.notify();
				}
				(PowerMenu::Open, "enter") => {
					Cx.stop_propagation();
					if let Some(&action) = self.power_items.get(self.power_hi).or(self.power_items.last()) {
						self.choose_power(action, Cx);
					}
				}
				(PowerMenu::Confirming(_), "left" | "right" | "tab") => {
					self.confirm_yes = !self.confirm_yes;
					Cx.stop_propagation();
					Cx.notify();
				}
				(PowerMenu::Confirming(_), "enter") => {
					Cx.stop_propagation();
					self.answer_power(self.confirm_yes, Cx);
				}
				_ => {}
			}
			return;
		}
		if let Some(Menu) = &self.app_menu {
			let Items = Menu.items();
			let N = Items.len();
			match Key {
				"escape" => {
					self.app_menu = None;
					Cx.stop_propagation();
					Cx.notify();
				}
				"up" | "down" => {
					self.app_hi = startlist::step_results(self.app_hi.min(N - 1), Key == "up", N);
					Cx.stop_propagation();
					Cx.notify();
				}
				"enter" => {
					Cx.stop_propagation();
					let item = Items[self.app_hi.min(N - 1)];
					self.app_menu_do(item, Cx);
				}
				_ => {}
			}
			return;
		}
		if let Some(F) = &self.folder {
			let Naming = F.input.as_ref().is_some_and(|I| I.read(Cx).focus_handle(Cx).is_focused(Window));
			if Key == "escape" {
				Cx.stop_propagation();
				self.close_folder(Cx);
				if Naming {
					self.focus_field(Window, Cx);
				}
				return;
			}
			if Naming {
				return;
			}
			self.close_folder(Cx);
		}
		if !self.query.trim().is_empty() && !self.entries.is_empty() && self.pane_key(Key, M, !Footer, Cx) {
			Cx.stop_propagation();
			return;
		}
		if self.alphabet.is_some() && self.alphabet_key(Key, M.shift, Window, Cx) {
			Cx.stop_propagation();
			return;
		}
		if !M.control && !M.alt && !M.platform && Key == "f4" && self.query.trim().is_empty() && page::letters_offered(self.page, self.overview) && self.apps_ready {
			self.open_alphabet(Window, Cx);
			Cx.stop_propagation();
			return;
		}
		if Key == "tab" {
			Cx.stop_propagation();
			self.tab(M.shift, Window, Cx);
			return;
		}
		if Footer && Ev.keystroke.key_char.is_some() && !M.control && !M.alt && !M.platform && Key != "space" && Key != "enter" {
			self.focus_field(Window, Cx);
		}
		let Searching = !self.query.trim().is_empty();
		match Key {
			"escape" => {
				Cx.stop_propagation();
				match page::escape(self.page, self.query.is_empty()) {
					page::Escape::ClearQuery => {
						self.reset_query(Window, Cx);
						Cx.notify();
					}
					page::Escape::Back => self.set_page(Page::Home, Window, Cx),
					page::Escape::Close => Cx.defer(|Cx| super::panel::close(CloseCause::Escape, Cx)),
				}
			}
			"backspace" if !Ev.is_held && page::backspace_goes_back(self.page, self.query.is_empty()) => {
				Cx.stop_propagation();
				self.set_page(Page::Home, Window, Cx);
			}
			"menu" | "f10" if Key == "menu" || M.shift => {
				Cx.stop_propagation();
				if let Some((App, At)) = self.keyboard_menu_target() {
					self.open_menu(App, At, Cx);
				}
			}
			"down" | "up" => {
				Cx.stop_propagation();
				if Searching {
					self.move_selection(Key == "up");
				} else {
					self.move_cursor(if Key == "up" { Move::Up } else { Move::Down }, field_at(Cx));
				}
				Cx.notify();
			}
			"pagedown" | "pageup" if !Searching => {
				Cx.stop_propagation();
				self.move_cursor(if Key == "pageup" { Move::PageUp } else { Move::PageDown }, field_at(Cx));
				Cx.notify();
			}
			"left" | "right" if !Searching && self.page == Page::Home && self.spot.is_some() => {
				Cx.stop_propagation();
				self.move_cursor(if Key == "left" { Move::Left } else { Move::Right }, field_at(Cx));
				Cx.notify();
			}
			"enter" if !Footer => {
				Cx.stop_propagation();
				self.activate(if M.control { How::ShowInFolder } else { How::Open }, Cx);
			}
			_ => {}
		}

	}

	fn move_cursor(&mut self, Mv: Move, Field: FieldAt) {

		if self.overview && self.page == Page::Home {
			if self.cursor == Some(Cursor::App(0)) && Mv == Move::Up && !self.pin_cells.is_empty() {
				let End = page::page_range(self.grid_page, self.layout.per_page, self.pin_cells.len()).end;
				self.spot = End.checked_sub(1).map(|J| Spot::Pin(J / self.dims.cols * self.dims.cols));
				self.cursor = None;
				return;
			}
			let LastPinRow = match self.spot {
				Some(Spot::Pin(I)) => I / self.dims.cols + 1 >= page::page_range(self.grid_page, self.layout.per_page, self.pin_cells.len()).end.div_ceil(self.dims.cols),
				_ => false,
			};
			let FromLowerField = Field == FieldAt::Bottom && self.spot.is_none() && matches!(Mv, Move::Up | Move::PageUp);
			if self.cursor.is_some() || self.pin_cells.is_empty() || (LastPinRow && Mv == Move::Down) || FromLowerField {
				self.spot = None;
				self.move_list_cursor(Mv, if LastPinRow { FieldAt::Top } else { Field });
				return;
			}
		}
		match self.page {
			Page::Home => {
				let (Per, Shown) = (self.layout.per_page, self.rec_shown());
				self.spot = startkeys::home_step_in(self.dims.cols, Field, self.spot, Mv, self.grid_page, Per, self.pin_cells.len(), Shown);
				if let Some(Spot::Pin(I)) = self.spot {
					self.grid_page = page::page_of(I, Per);
				}
			}
			Page::All => self.move_list_cursor(Mv, Field),
		}

	}

	fn move_list_cursor(&mut self, Mv: Move, Field: FieldAt) {

		self.cursor = startkeys::list_step(Field, self.cursor, Mv, self.apps.len(), self.nearest_app_to_field());
		if let Some(Cursor::App(J)) = self.cursor
			&& let Some(row) = startlist::row_of_app(&self.rows, J)
		{
			self.list_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
		}

	}

	fn nearest_app_to_field(&self) -> Option<usize> {

		let State = self.list_scroll.0.borrow();
		let Viewport = State.last_item_size?.item.height;
		startlist::last_visible_app(&self.rows, -f32::from(State.base_handle.offset().y), f32::from(Viewport), ROW_H)

	}

	fn set_page(&mut self, To: Page, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		self.page = To;
		self.alphabet = None;
		self.spot = None;
		self.cursor = None;
		self.app_menu = None;
		self.folder = None;
		if To == Page::All {
			self.list_scroll.scroll_to_item(0, ScrollStrategy::Top);
		}
		self.focus_field(Window, Cx);
		Cx.notify();

	}

	fn open_alphabet(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		if !page::letters_offered(self.page, self.overview) || !self.live() || !self.apps_ready {
			return;
		}
		let Cells = startlist::jump_index(&self.rows, self.turkish);
		self.alphabet = Some(Cells.iter().position(|(_, row)| row.is_some()).unwrap_or(0));
		self.focus_field(Window, Cx);
		Cx.notify();

	}

	fn close_alphabet(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.alphabet = None;
		self.focus_field(Window, Cx);
		Cx.notify();

	}

	fn jump_to_header(&mut self, row: usize, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.live() || !matches!(self.rows.get(row), Some(Row::Header(_))) {
			return;
		}
		self.spot = None;
		self.cursor = match self.rows.get(row + 1) { Some(Row::App(I)) => Some(Cursor::App(*I)), _ => None };
		self.close_alphabet(Window, Cx);
		self.list_scroll.scroll_to_item_strict(row, ScrollStrategy::Top);

	}

	fn alphabet_key(&mut self, Key: &str, Shift: bool, Window: &mut Window, Cx: &mut Context<Self>) -> bool {

		let Some(At) = self.alphabet else { return false };
		let Cells = startlist::jump_index(&self.rows, self.turkish);
		let Step = match Key {
			"escape" | "backspace" | "f4" => {
				self.close_alphabet(Window, Cx);
				return true;
			}
			"enter" | "space" => {
				if let Some((_, Some(row))) = Cells.get(At) {
					self.jump_to_header(*row, Window, Cx);
				}
				return true;
			}
			"tab" if Shift => -1,
			"tab" | "right" => 1,
			"left" => -1,
			"down" => INDEX_COLS as isize,
			"up" => -(INDEX_COLS as isize),
			_ => return false,
		};
		let Len = Cells.len() as isize;
		let NextIn = |Delta: isize| (1..=Len).map(|I| (At as isize + I * Delta).rem_euclid(Len) as usize)
			.find(|&I| I != At && Cells[I].1.is_some());
		self.alphabet = NextIn(Step).or_else(|| NextIn(Step.signum())).or(Some(At));
		Cx.notify();
		true

	}

	fn icon_px(&self, Logical: f32) -> u32 {
		(Logical * self.icon_scale.max(1.0)).ceil() as u32
	}

	fn picture(&mut self, Key: String, Src: IconSource, Name: &str, Logical: f32, Pal: Palette, Cx: &mut Context<Self>) -> AnyElement {

		let PxSize = self.icon_px(Logical);
		let Key = format!("{Key}@{PxSize}");
		if let Some(Img) = self.icons.get(&Key) {
			return gpui::img(Img).size(px(Logical)).into_any_element();
		}
		if self.icons.start_loading(&Key, Instant::now()) {
			let K = Key.clone();
			Cx.spawn(async move |This, Cx| {
				let Srcs = vec![Src];
				let Bgra = Cx.background_executor().spawn(async move { icons::load_bgra(&Srcs, PxSize) }).await;
				let Retry = This.update(Cx, |Me, Cx| {
					let Retry = Me.icons.finish(&K, Bgra.and_then(icons::to_image), Instant::now());
					Cx.notify();
					Retry
				});
				if matches!(Retry, Ok(true)) {
					Cx.background_executor().timer(icons::RETRY_AFTER).await;
					let _ = This.update(Cx, |_, Cx| Cx.notify());
				}
			})
			.detach();
		}
		div()
			.size(px(Logical))
			.rounded(px(Logical * 0.24))
			.bg(Pal.placeholder_fill().hsla())
			.flex()
			.items_center()
			.justify_center()
			.text_size(px(Logical * 0.45))
			.child(super::plan::initial(Name))
			.into_any_element()

	}

	fn app_picture(&mut self, App: &AppEntry, Logical: f32, Pal: Palette, Cx: &mut Context<Self>) -> AnyElement {
		self.picture(format!("app:{}", App.id), IconSource::Packaged(App.id.clone()), &App.name, Logical, Pal, Cx)
	}
}

pub fn on_files_reply(Line: &str, Cx: &mut App) {

	let Some(Reply) = search_pipe::decode_reply(Line) else { return };
	if let Some(View) = super::panel::view(Cx) {
		View.update(Cx, |V, Cx| V.files_arrived(Reply, Cx));
	}

}

impl Render for StartView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown {
			return div().size_full().into_any_element();
		}
		let Scale = Cx.global::<Env>().scale;
		if (Scale - self.icon_scale).abs() > 0.001 {
			self.icon_scale = Scale;
			let Evicted = self.icons.clear_returning();
			super::tray_strip::retire(Evicted, Cx);
		}
		let Pal = super::panel::palette(Cx);
		let Dark = Pal.mix < 0.5;
		let Grown = super::grow_host::view_frame(PanelId::START, Window, Cx);
		let Plain = Grown.map_or_else(|| self.popup.as_ref().is_none_or(|G| G.fallback()), |G| G.plain);
		let Fill = glass_watch::dock_panel_fill(Dark, Plain);
		let Frame = match (self.anim, Grown) {
			(_, Some(_)) => geo::Frame { opacity: 1.0, drop_px: 0.0, done: true },
			(Some((T, Opening)), None) => geo::frame(T.elapsed().as_millis() as u32, Opening, crate::settings::animations()),
			(None, None) => geo::Frame { opacity: 1.0, drop_px: 0.0, done: true },
		};
		if !Frame.done || Grown.is_some_and(|G| G.moving) {
			Window.request_animation_frame();
		}
		let Searching = !self.query.trim().is_empty();
		let Theme = theme_of(Pal);
		self.page_button_drawn = page::page_button_shown(Searching, self.apps_ready);

		let Body = if Searching {
			self.render_results(Pal, Theme, Cx)
		} else if self.alphabet.is_some() {
			self.render_alphabet(Pal, Theme, Cx)
		} else if self.page == Page::Home {
			self.render_home(Pal, Theme, Window, Cx)
		} else {
			self.render_all(Pal, Theme, Cx)
		};
		let Notice = self.notice.clone();
		let GrownHead = Grown.and_then(|G| G.layout.map(|L| (L, G)));
		let Top = match GrownHead {
			Some((L, G)) => self.render_grown_head(L.head, G.content, Pal, Theme, Cx),
			None => self.render_search_field(Pal, crate::seasonal::on_dock(Cx), Cx).into_any_element(),
		};
		let OwnRow = GrownHead.is_none().then(|| (div().h(px(page::DIVIDER_H)).w_full().bg(Pal.separator().hsla()), self.render_footer(Pal, Theme, Cx)));
		let Rest = v_flex()
			.flex_1()
			.min_h_0()
			.when_some(Grown, |D, G| D.opacity(G.content))
			.child(div().flex_1().min_h_0().when(GrownHead.is_none(), |D| D.mt(px(page::SECTION_GAP))).child(Body))
			.when_some(Notice, |D, N| D.child(div().h(px(page::NOTICE_H)).flex_shrink_0().px(px(PAD)).flex().items_center().text_xs().text_color(Pal.text_secondary().hsla()).truncate().child(N)))
			.when_some(OwnRow, |D, (Line, Footer)| D.child(Line).child(Footer));
		let RowField = GrownHead.map(|(L, G)| self.render_row_field(L, G.field_alpha, G.grow, Pal, Cx));
		let RowLine = Grown.and_then(|G| super::grow_view::hairline(&G, Pal));
		let Content = match GrownHead {
			Some((L, _)) => {
				let [X, Y, W, H] = L.content;
				div().size_full().relative().child(Top).child(Rest.absolute().left(px(X)).top(px(Y)).w(px(W)).h(px(H))).into_any_element()
			}
			None => v_flex().size_full().when(Grown.is_none(), |D| D.opacity(Frame.opacity).mt(px(Frame.drop_px))).child(Top).child(Rest).into_any_element(),
		};
		let Wash = Grown.map(|G| div().absolute().left(px(G.wash[0])).top(px(G.wash[1])).w(px(G.wash[2])).h(px(G.wash[3])).rounded(px(G.wash_radius)).bg(Fill.opacity(G.wash_alpha)));
		let Extra = Grown.map_or(0.0, |G| G.extra_bottom);
		self.ensure_folder_field(Window, Cx);
		let Overlays = self.render_overlays(Pal, Window, Cx);
		let Ghost = self.render_ghost(Pal, Cx);
		let DragListeners = self.drag_listeners(Cx);

		div()
			.id("start-panel")
			.relative()
			.size_full()
			.when(Grown.is_none(), |D| D.bg(Fill))
			.text_color(Pal.text().hsla())
			.text_size(px(13.))
			.capture_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| This.on_key(Ev, Window, Cx)))
			.on_mouse_down(MouseButton::Left, Cx.listener(|This, _, Window, Cx| This.focus_field(Window, Cx)))
			.children(Wash)
			.child(div().absolute().top_0().left_0().right_0().bottom(px(Extra)).child(Content))
			.children(RowLine)
			.children(RowField)
			.child(div().absolute().inset_0().children(Overlays))
			.child(DragListeners)
			.children(Ghost)
			.into_any_element()

	}
}

fn field_at(Cx: &App) -> FieldAt {
	startkeys::field_at(super::grow_host::field_in_row(Cx))
}

fn placeholder_for(Field: FieldAt) -> &'static str {
	match Field {
		FieldAt::Top => t!("Uygulama, dosya ya da web'de ara"),
		FieldAt::Bottom => t!("Ara"),
	}
}

fn theme_of(Pal: Palette) -> ThemePalette {

	let Dark = Pal.mix < 0.5;
	if super::look::follows_app_theme() {
		super::look::app_theme(Dark)
	} else if Dark {
		ThemePalette::dark()
	} else {
		ThemePalette::light()
	}

}

impl StartView {
	fn render_results(&mut self, Pal: Palette, Theme: ThemePalette, Cx: &mut Context<Self>) -> AnyElement {

		let (Hover, SelFill) = (Pal.hover_fill().hsla(), Theme.selection);
		let (Secondary, Tertiary) = (Pal.text_secondary().hsla(), Pal.text_secondary().hsla());
		let Entries = self.entries.clone();
		let mut List = v_flex().pl(px(PAD - 10.0)).pr(px(8.)).pb(px(8.));
		let mut Last: Option<Section> = None;
		let (mut Child, mut SelectedChild) = (0usize, 0usize);
		for (Ix, entry) in Entries.iter().enumerate() {
			let Section = match entry {
				Entry::Item(I) => I.section,
				Entry::StartMain => Section::Files,
			};
			if Section == Section::Calc {
				List = List.pt(px(8.));
			} else if Last != Some(Section) {
				Last = Some(Section);
				List = List.child(div().px(px(10.)).pt(px(10.)).pb(px(4.)).text_xs().text_color(Tertiary).child(quick_search::section_title(Section)));
				Child += 1;
			}
			if Ix == self.sel_ix {
				SelectedChild = Child;
			}
			Child += 1;
			let Sel = Ix == self.sel_ix;
			let (Title, Detail, icon): (SharedString, String, AnyElement) = match entry {
				Entry::StartMain => (
					t!("Dosyaları aramak için foldwick'i arka planda başlat").into(),
					t!("Dosya dizini ana uygulamada tutulur; 10 dakika aranmazsa kendiliğinden kapanır").to_string(),
					Icon::new(L::HardDrive).size(icon::XL).text_color(Secondary).into_any_element(),
				),
				Entry::Item(item) => {
					let Title: SharedString = match &item.target {
						Target::Web { query: Query } => format!("\u{201c}{Query}\u{201d} {}", t!("için webde ara")).into(),
						_ => item.title.clone().into(),
					};
					let icon = match &item.target {
						Target::App { id: Id, name: Name } => self.app_picture(&AppEntry { id: Id.clone(), name: Name.clone() }, 28.0, Pal, Cx),
						Target::Path { path: Path, .. } => self.picture(format!("file:{}", Path.to_string_lossy().to_lowercase()), IconSource::File(Path.clone()), &item.title, 28.0, Pal, Cx),
						Target::Url { .. } => Icon::new(L::Globe).size(icon::XL).text_color(Secondary).into_any_element(),
						Target::Web { .. } => Icon::new(L::Search).size(icon::XL).text_color(Secondary).into_any_element(),
						Target::Setting { .. } => Icon::new(L::Settings).size(icon::XL).text_color(Secondary).into_any_element(),
						Target::Calc { .. } => Icon::new(L::Copy).size(icon::XL).text_color(Secondary).into_any_element(),
						Target::RecycleBin => Icon::new(L::Trash).size(icon::XL).text_color(Secondary).into_any_element(),
					};
					(Title, item.detail.clone(), icon)
				}
			};
			let AppForMenu = match entry {
				Entry::Item(Item { target: Target::App { id: Id, name: Name }, .. }) => Some(AppEntry { id: Id.clone(), name: Name.clone() }),
				_ => None,
			};
			let mut row = h_flex()
				.id(("start-result", Ix))
				.group("start-result")
				.relative()
				.h(px(46.0f32))
				.px(px(10.))
				.gap_3()
				.items_center()
				.rounded(px(8.))
				.cursor_pointer()
				.when(Sel, |D| D.bg(SelFill).child(theme::selection_pill(&Theme)))
				.when(!Sel, |D| D.hover(move |S| S.bg(Hover)))
				.child(div().size(px(28.)).flex_shrink_0().flex().items_center().justify_center().child(icon))
				.child(
					v_flex()
						.flex_1()
						.min_w_0()
						.child(div().text_sm().truncate().child(Title))
						.when(!Detail.is_empty(), |D| D.child(div().text_xs().text_color(Tertiary).truncate().child(Detail))),
				)
				.child(
					div()
						.id(("start-result-more", Ix))
						.size(px(24.))
						.flex_shrink_0()
						.flex()
						.items_center()
						.justify_center()
						.rounded(px(6.))
						.opacity(if Sel { 1.0 } else { 0.0 })
						.group_hover("start-result", |S| S.opacity(1.0))
						.when(!Sel, |D| D.hover(move |S| S.bg(Hover)))
						.child(Icon::new(L::ChevronRight).size(icon::SM).text_color(Tertiary))
						.on_click(Cx.listener(move |This, _: &ClickEvent, _, Cx| {
							Cx.stop_propagation();
							This.selection = Selection::at(&This.entries, Ix);
							This.sel_ix = Ix;
							This.pending = None;
							Cx.notify();
						})),
				)
				.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| {
					This.selection = Selection::at(&This.entries, Ix);
					This.sel_ix = Ix;
					This.pending = None;
					This.activate(if Ev.modifiers().control { How::ShowInFolder } else { How::Open }, Cx);
				}));
			if let Some(App) = AppForMenu {
				row = row.on_mouse_down(MouseButton::Right, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| This.open_menu(App.clone(), Ev.position, Cx)));
			}
			List = List.child(row);
		}
		if std::mem::take(&mut self.reveal_results) {
			self.results_scroll.scroll_to_item(SelectedChild);
		}
		let CanShow = matches!(self.entries.get(self.sel_ix), Some(Entry::Item(Item { target: Target::Path { .. } | Target::App { .. }, .. })));
		let note = search::note(self.files_state).map(|N| match N {
			Note::IndexBuilding => t!("Dosya dizini hazırlanıyor: bazı dosyalar henüz çıkmayabilir"),
			Note::IndexOff => t!("Dosya araması kapalı: Ayarlar'da ad dizinini açın"),
			Note::MainStarting => t!("Ana uygulama başlatılıyor: dosyalar birazdan gelir"),
		});
		let Pane = (!Entries.is_empty()).then(|| self.render_pane(Pal, Theme, Cx));
		let HasPane = Pane.is_some();
		v_flex()
			.size_full()
			.when_some(note, |D, N| D.child(div().px(px(PAD)).pt(px(8.)).text_xs().text_color(Tertiary).child(N)))
			.child(
				h_flex()
					.flex_1()
					.min_h_0()
					.items_start()
					.child(
						div()
							.id("start-results")
							.h_full()
							.when(HasPane, |D| D.w(px(fw_win::dock::startpane::LIST_W)).flex_shrink_0())
							.when(!HasPane, |D| D.flex_1())
							.min_h_0()
							.overflow_y_scroll()
							.track_scroll(&self.results_scroll)
							.child(List),
					)
					.when_some(Pane, |D, Pane| D.child(div().h_full().flex_1().min_w_0().border_l_1().border_color(Pal.separator().hsla()).child(Pane))),
			)
			.when(!Entries.is_empty(), |D| {
				D.child(
					h_flex()
						.h(px(30.))
						.px(px(PAD))
						.gap_4()
						.items_center()
						.border_t_1()
						.border_color(Pal.separator().hsla())
						.text_xs()
						.text_color(Tertiary)
						.child(t!("Enter: aç"))
						.child(t!("Tab: eylemler"))
						.when(CanShow, |D| D.child(t!("Ctrl+Enter: klasörde göster")))
						.child(t!("Esc: temizle")),
				)
			})
			.into_any_element()

	}

	fn render_overlays(&mut self, Pal: Palette, Window: &mut Window, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let mut Out = Vec::new();
		let Dark = Pal.mix < 0.5;
		let MenuFill = glass_watch::dock_panel_fill(Dark, true);
		let (Hover, Pressed) = (Pal.hover_fill().hsla(), Pal.pressed_fill().hsla());
		let Text = Pal.text().hsla();
		let Border = Pal.separator().hsla();
		let Size = Window.viewport_size();
		let ExtraBottom = super::grow_host::extra_bottom(Cx);
		let (ViewW, ViewH) = (f32::from(Size.width), f32::from(Size.height) - ExtraBottom);
		let Head = super::grow_host::head_layout(Cx).map(|L| L.head);
		let PowerRight = Head.map_or(PAD, |H| H.side);
		let item = move |Id: (&'static str, usize), icon: L, Label: &'static str, Hot: bool| {
			h_flex()
				.id(Id)
				.h(px(34.0f32))
				.px(px(10.))
				.gap_3()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.cursor_pointer()
				.text_sm()
				.when(Hot, |D| D.bg(Pressed))
				.when(!Hot, |D| D.hover(move |S| S.bg(Hover)))
				.child(Icon::new(icon).size(icon::MD).text_color(Text))
				.child(Label)
		};
		let Dismiss = dismiss_listener;
		let Backdrop = backdrop_of;
		Out.extend(self.render_folder(Pal, ViewW, ViewH, Window, Cx));

		let (RowPx, RowStyle) = (rems(0.875).to_pixels(Window.rem_size()), Window.text_style());
		let FitW = |Labels: &[&str], AtLeast: f32| -> f32 {
			let Widest = Labels
				.iter()
				.map(|L| f32::from(Window.text_system().layout_line(*L, RowPx, &[RowStyle.to_run(L.len())], None).width))
				.fold(0.0f32, f32::max);
			(Widest + 2.0 * 6.0 + 2.0 * 10.0 + 16.0 + 12.0 + 2.0).max(AtLeast).min((ViewW - 16.0).max(AtLeast))
		};

		if let Some(M) = &self.app_menu {
			let Pinned = self.pins.is_pinned(&M.app.id);
			let DockPinned = M.pinned_dock;
			let Items = M.items();
			let LabelOf = |It: AppMenuItem| match It {
				AppMenuItem::Pin if Pinned => (L::PinOff, t!("Sabitlemeyi kaldır")),
				AppMenuItem::Pin => (L::Pin, t!("Başlat'a sabitle")),
				AppMenuItem::PinDock if DockPinned => (L::PinOff, t!("Dock'tan kaldır")),
				AppMenuItem::PinDock => (L::Pin, t!("Dock'a sabitle")),
				AppMenuItem::Admin => (L::ShieldCheck, t!("Yönetici olarak çalıştır")),
				AppMenuItem::Location => (L::FolderOpen, t!("Dosya konumunu aç")),
				AppMenuItem::OutOfFolder => (L::LogOut, t!("Klasörden çıkar")),
				AppMenuItem::DesktopShortcut => (L::Link, t!("Masaüstünde kısayol oluştur")),
			};
			let MenuW = FitW(&Items.iter().map(|&It| LabelOf(It).1).collect::<Vec<_>>(), 236.0f32);
			let H = Items.len() as f32 * 34.0f32 + 12.0;
			let X = f32::from(M.at.x).min(ViewW - MenuW - 8.0).max(8.0);
			let Y = f32::from(M.at.y).min(ViewH - H - 8.0).max(8.0);
			let Hi = self.app_hi.min(Items.len().saturating_sub(1));
			Out.push(Backdrop(Cx).into_any_element());
			let mut Col = v_flex()
				.id("start-app-menu")
				.absolute()
				.left(px(X))
				.top(px(Y))
				.w(px(MenuW))
				.p(px(6.))
				.rounded(theme::RADIUS)
				.bg(MenuFill)
				.border_1()
				.border_color(Border)
				.shadow_lg()
				.occlude();
			for (I, It) in Items.into_iter().enumerate() {
				let (icon, Label) = LabelOf(It);
				Col = Col.child(item(("m", I), icon, Label, I == Hi).on_click(Cx.listener(move |This, _, _, Cx| This.app_menu_do(It, Cx))));
			}
			Out.push(Col.into_any_element());
		}

		match self.power {
			PowerMenu::Closed => {}
			PowerMenu::Confirming(action) => {
				let Counts = self.yes_counts();
				let YesOn = self.confirm_yes;
				let Field = Pal.field_fill().hsla();
				let Answer = |Id: &'static str, Label: &'static str, Yes: bool, Hot: bool, Faint: bool, Cx: &mut Context<Self>| {
					div()
						.id(Id)
						.flex_1()
						.h(px(34.))
						.flex()
						.items_center()
						.justify_center()
						.rounded(theme::RADIUS_SM)
						.bg(if Hot { Pressed } else { Field })
						.when(Faint, |D| D.opacity(0.45))
						.when(!Faint, |D| D.cursor_pointer().hover(move |S| S.bg(Pressed)))
						.child(Label)
						.on_click(Cx.listener(move |This, _, _, Cx| This.answer_power(Yes, Cx)))
				};
				let NoButton = Answer("power-no", t!("Hayır"), false, !YesOn, false, Cx);
				let YesButton = Answer("power-yes", t!("Evet"), true, YesOn, !Counts, Cx);
				Out.push(
					div()
						.id("start-power-confirm")
						.absolute()
						.inset_0()
						.bottom(px(ExtraBottom))
						.flex()
						.items_center()
						.justify_center()
						.on_mouse_down(MouseButton::Left, Dismiss(Cx))
						.on_mouse_down(MouseButton::Right, Dismiss(Cx))
						.child(
							v_flex()
								.id("start-power-menu")
								.w(px(236.0f32 + 24.0))
								.p(px(14.))
								.gap_2()
								.rounded(theme::RADIUS)
								.bg(MenuFill)
								.border_1()
								.border_color(Border)
								.shadow_lg()
								.occlude()
								.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(power_label(action)))
								.child(div().text_sm().child(t!("Emin misiniz?")))
								.child(h_flex().gap_2().mt(px(4.)).child(NoButton).child(YesButton)),
						)
						.into_any_element(),
				);
			}
			PowerMenu::Open => {
				Out.push(Backdrop(Cx).into_any_element());
				let mut Col = v_flex()
					.id("start-power-menu")
					.absolute()
					.right(px(PowerRight))
					.map(|D| match Head {
						Some(H) => D.top(px(H.power_menu_top())),
						None => D.bottom(px(BOTTOM_H + 6.0)),
					})
					.w(px(FitW(&self.power_items.iter().map(|&A| power_label(A)).collect::<Vec<_>>(), 236.0f32)))
					.p(px(6.))
					.rounded(theme::RADIUS)
					.bg(MenuFill)
					.border_1()
					.border_color(Border)
					.shadow_lg()
					.occlude();
				for (I, action) in self.power_items.clone().into_iter().enumerate() {
					Col = Col.child(item(("p", I), power_icon(action), power_label(action), I == self.power_hi).on_click(Cx.listener(move |This, _, _, Cx| This.choose_power(action, Cx))));
				}
				Out.push(Col.into_any_element());
			}
		}
		Out

	}
}

fn dismiss_listener(Cx: &mut Context<StartView>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
	Cx.listener(|This: &mut StartView, _: &MouseDownEvent, _, Cx| {
		This.app_menu = None;
		This.quiet();
		This.set_power(PowerMenu::Closed, Cx);
		Cx.stop_propagation();
		Cx.notify();
	})
}

fn backdrop_of(Cx: &mut Context<StartView>) -> Stateful<Div> {
	div().id("start-overlay-backdrop").absolute().inset_0().on_mouse_down(MouseButton::Left, dismiss_listener(Cx)).on_mouse_down(MouseButton::Right, dismiss_listener(Cx))
}

pub(super) fn power_label(A: PowerAction) -> &'static str {
	match A {
		PowerAction::Lock => t!("Kilitle"),
		PowerAction::Sleep => t!("Uyku"),
		PowerAction::Hibernate => t!("Hazırda beklet"),
		PowerAction::SwitchUser => t!("Kullanıcı değiştir"),
		PowerAction::SignOut => t!("Oturumu kapat"),
		PowerAction::Restart => t!("Yeniden başlat"),
		PowerAction::Shutdown => t!("Bilgisayarı kapat"),
	}
}

pub(super) fn power_icon(A: PowerAction) -> L {
	match A {
		PowerAction::Lock => L::Lock,
		PowerAction::Sleep => L::Moon,
		PowerAction::Hibernate => L::Snowflake,
		PowerAction::SwitchUser => L::Users,
		PowerAction::SignOut => L::LogOut,
		PowerAction::Restart => L::RotateCw,
		PowerAction::Shutdown => L::Power,
	}
}

#[cfg(test)]
mod tests {
	use super::{AppMenu, AppMenuItem, AUTO_START_EVERY, CELL_W, FieldAt, PAD, PANEL_H, PANEL_W, PowerAction, QUIET, acts, auto_start_due, pins_path, placeholder_for, power_icon, power_label, startpins};
	use crate::t;
	use std::time::{Duration, Instant};

	#[test]
	fn the_dock_starts_foldwick_for_the_files_at_once_and_then_at_most_once_a_minute() {

		let Now = Instant::now();
		assert!(auto_start_due(None, Now));
		assert!(!auto_start_due(Some(Now), Now + Duration::from_secs(5)));
		assert!(auto_start_due(Some(Now), Now + AUTO_START_EVERY));

	}

	fn menu(Location: Option<&str>) -> AppMenu {
		AppMenu { app: fw_win::apps::App { name: "Paint".into(), id: "p!App".into() }, at: gpui::point(gpui::px(0.), gpui::px(0.)), location: Location.map(Into::into), can_pin_dock: true, pinned_dock: false, in_folder: false }
	}

	#[test]
	fn the_field_in_the_islands_row_has_the_islands_word_and_the_one_at_the_top_its_sentence() {

		assert_eq!(placeholder_for(FieldAt::Bottom), t!("Ara"));
		assert_eq!(placeholder_for(FieldAt::Top), t!("Uygulama, dosya ya da web'de ara"));
		let Room = crate::dock::plan::SEARCH_TEXT_ROOM;
		assert!(placeholder_for(FieldAt::Bottom).chars().count() as f32 * 14.0 <= Room);
		assert!(t!("Uygulama, dosya ya da web'de ara").chars().count() as f32 * 7.0 > Room, "the sentence needs more than the room even at 7 units a letter");

	}

	#[test]
	fn the_app_menu_offers_the_folder_only_when_the_shell_found_a_program() {

		assert_eq!(menu(None).items(), [AppMenuItem::Pin, AppMenuItem::PinDock, AppMenuItem::Admin, AppMenuItem::DesktopShortcut]);
		assert_eq!(menu(Some(r"C:\Windows\mspaint.exe")).items(), [AppMenuItem::Pin, AppMenuItem::PinDock, AppMenuItem::Admin, AppMenuItem::Location, AppMenuItem::DesktopShortcut]);
		let mut M = menu(None);
		M.in_folder = true;
		assert_eq!(M.items(), [AppMenuItem::Pin, AppMenuItem::PinDock, AppMenuItem::OutOfFolder, AppMenuItem::Admin, AppMenuItem::DesktopShortcut], "an app in a folder can be taken out");
		let mut Unpinnable = menu(None);
		Unpinnable.can_pin_dock = false;
		assert_eq!(Unpinnable.items(), [AppMenuItem::Pin, AppMenuItem::Admin, AppMenuItem::DesktopShortcut], "an app that cannot be pinned hides PinDock");

	}

	#[test]
	fn a_panel_on_its_way_out_or_just_after_a_menu_click_does_nothing_on_a_second_click() {

		let Now = Instant::now();
		assert!(acts(true, false, Now, Now));
		assert!(!acts(false, false, Now, Now));
		assert!(!acts(true, true, Now, Now));
		let Quiet = Now + QUIET;
		assert!(!acts(true, false, Now, Quiet));
		assert!(!acts(true, false, Now + QUIET - Duration::from_millis(1), Quiet));
		assert!(acts(true, false, Quiet, Quiet));

	}

	#[test]
	fn every_power_item_has_its_own_label_and_picture() {

		let Labels: std::collections::HashSet<_> = PowerAction::ALL.iter().map(|A| power_label(*A)).collect();
		assert_eq!(Labels.len(), PowerAction::ALL.len());
		let Icons: std::collections::HashSet<_> = PowerAction::ALL.iter().map(|A| format!("{:?}", power_icon(*A))).collect();
		assert_eq!(Icons.len(), PowerAction::ALL.len());

	}

	#[test]
	fn the_pin_file_lives_in_the_config_folder() {

		let P = pins_path().unwrap();
		assert_eq!(P.file_name().unwrap(), startpins::FILE);

	}

	#[test]
	fn the_panels_size_is_the_design_size() {

		assert_eq!((PANEL_W, PANEL_H), (642.0, 720.0));
		assert!((CELL_W * 6.0 + 2.0 * PAD - PANEL_W).abs() < 0.001);
		assert_eq!(PAD, 28.0);

	}
}

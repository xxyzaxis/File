use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::layout::Rect;
use fw_win::dock::panel::{self as geo, CloseCause};
use fw_win::dock::preview as place;
use fw_win::dock::status_order::{self, Status};

use super::backdrop::IslandGlass;
use super::host::{self, MonId};
use super::popup_win;
use crate::glass_watch::{self, PopupGlass};
use crate::settings::DockMagnify;
use crate::t;

pub const WIDTH: f32 = 268.0;
const ROW_H: f32 = 32.0;

const SEPARATOR_H: f32 = 9.0;
const PAD: f32 = 6.0;

const WATCH_EVERY: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
	Glass,
	Status(Status),
	Clock,
	Bell,
	RecycleBin,
	Downloads,
	TaskManager,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
	Language,
	Network,
	Sound,
	VolumeMixer,
	Power,
	Security,
	DateTime,
	Notifications,
}

impl Page {
	pub fn uri(self) -> &'static str {
		match self {
			Page::Language => "ms-settings:regionlanguage",
			Page::Network => "ms-settings:network",
			Page::Sound => "ms-settings:sound",
			Page::VolumeMixer => "ms-settings:apps-volume",
			Page::Power => "ms-settings:powersleep",
			Page::Security => "windowsdefender:",
			Page::DateTime => "ms-settings:dateandtime",
			Page::Notifications => "ms-settings:notifications",
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
	TaskManager,
	ShowDesktop,
	Shown(Status),
	DesktopStrip,
	TrayCompact,
	TrayTwoRows,
	TrayAllIcons,
	AutoHide,
	LockIcons,
	Labels,
	Magnify(DockMagnify),
	DockSettings,
	Quit,
	Page(Page),
	Hide(Status),
	OpenBin,
	RestoreLastDeleted,
	EmptyBin,
	OpenDownloads,
	HidePlace(fw_win::dock::Place),
	ImeMode(fw_win::inputlang::ImeMode),
	ImeSettings(u8),
	ImeSwitch(u8),
	MoreKeyboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
	Row(Row),
	Header(Head),
	Separator,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Head {
	Dock,
	Magnify,
	Symbols,
	Methods,
}

pub fn page_of(s: Status) -> Option<Page> {
	match s {
		Status::Language | Status::ImeMode => Some(Page::Language),
		Status::Network => Some(Page::Network),
		Status::Volume => Some(Page::Sound),
		Status::Battery => Some(Page::Power),
		Status::Security => Some(Page::Security),
		Status::Eject => None,
	}
}

pub fn offered(Languages: bool, Battery: bool) -> Vec<Status> {
	Status::ALL.into_iter().filter(|s| match s {
		Status::Language => Languages,
		Status::Battery => Battery,
		_ => true,
	}).collect()
}

pub fn items(Spot: Spot, Right: bool, Home: bool, Offered: &[Status], Tray: bool) -> Vec<Item> {

	let mut V = Vec::new();
	match Spot {
		Spot::Status(s) => {
			if s == Status::Volume {
				V.extend([Row::Page(Page::Sound), Row::Page(Page::VolumeMixer)].map(Item::Row));
			} else if let Some(P) = page_of(s) {
				V.push(Item::Row(Row::Page(P)));
			}
			V.push(Item::Row(Row::Hide(if s == Status::ImeMode { Status::Language } else { s })));
		}
		Spot::Clock => V.push(Item::Row(Row::Page(Page::DateTime))),
		Spot::Bell => V.push(Item::Row(Row::Page(Page::Notifications))),
		Spot::RecycleBin => {
			V.push(Item::Row(Row::OpenBin));
			V.push(Item::Separator);
			V.push(Item::Row(Row::RestoreLastDeleted));
			V.push(Item::Row(Row::EmptyBin));
			V.push(Item::Separator);
			V.push(Item::Row(Row::HidePlace(fw_win::dock::Place::RecycleBin)));
		}
		Spot::Downloads => {
			V.push(Item::Row(Row::OpenDownloads));
			V.push(Item::Separator);
			V.push(Item::Row(Row::HidePlace(fw_win::dock::Place::Downloads)));
		}
		Spot::TaskManager => {
			V.push(Item::Row(Row::TaskManager));
			V.push(Item::Separator);
			V.push(Item::Row(Row::HidePlace(fw_win::dock::Place::TaskManager)));
		}
		Spot::Glass => {
			V.push(Item::Row(Row::TaskManager));
			V.push(Item::Row(Row::ShowDesktop));
			V.push(Item::Separator);
			V.push(Item::Header(Head::Dock));
			V.extend([Row::AutoHide, Row::LockIcons, Row::Labels].map(Item::Row));
			V.push(Item::Separator);
			V.push(Item::Header(Head::Magnify));
			V.extend([DockMagnify::Off, DockMagnify::Highlight, DockMagnify::Subtle, DockMagnify::Full].map(|M| Item::Row(Row::Magnify(M))));
			if Right && Home && !Offered.is_empty() {
				V.push(Item::Separator);
				V.push(Item::Header(Head::Symbols));
				V.extend(Offered.iter().map(|s| Item::Row(Row::Shown(*s))));
			}
			if Right && Home {
				V.push(Item::Separator);
				V.push(Item::Row(Row::DesktopStrip));
				if Tray {
					V.push(Item::Row(Row::TrayCompact));
					V.push(Item::Row(Row::TrayTwoRows));
					V.push(Item::Row(Row::TrayAllIcons));
				}
			}
		}
	}
	V.push(Item::Separator);
	V.push(Item::Row(Row::DockSettings));
	V

}

pub fn height(Items: &[Item]) -> f32 {
	2.0 * PAD
		+ Items
			.iter()
			.map(|I| match I {
				Item::Row(Row::ImeSwitch(_)) => 52.0f32,
				Item::Row(_) => ROW_H,
				Item::Header(Head::Methods) => 40.0f32,
				Item::Header(_) => 26.0f32,
				Item::Separator => SEPARATOR_H,
			})
			.sum::<f32>()
}

pub fn width(Items: &[Item]) -> f32 {
	if Items.iter().any(|I| matches!(I, Item::Row(Row::ImeSwitch(_)))) { 300.0f32 } else { WIDTH }
}

pub fn step(Items: &[Item], Now: Option<Row>, By: i32) -> Option<Row> {

	let Rows: Vec<Row> = Items.iter().filter_map(|I| if let Item::Row(R) = I { Some(*R) } else { None }).collect();
	if Rows.is_empty() {
		return None;
	}
	let N = Rows.len() as i32;
	let At = Now.and_then(|R| Rows.iter().position(|X| *X == R)).map(|I| I as i32);
	let Next = match At {
		Some(I) => (I + By).rem_euclid(N),
		None if By >= 0 => 0,
		None => N - 1,
	};
	Some(Rows[Next as usize])

}

#[derive(Clone, Debug, Default)]
pub struct ImeMenu {
	pub target: Option<(isize, fw_win::inputlang::ImeMode)>,
	pub tools: Vec<fw_win::inputlang::ImeTool>,
	pub active: Option<usize>,
	pub switch: bool,
	pub only: bool,
	pub icons: Vec<Option<std::sync::Arc<gpui::RenderImage>>>,
	pub langs: Vec<String>,
	pub codes: Vec<String>,
}

pub fn ime_items(Modes: bool, Tools: usize, Switch: bool) -> Vec<Item> {

	let mut V = Vec::new();
	if Modes {
		V.extend(fw_win::inputlang::ImeMode::ALL.map(|M| Item::Row(Row::ImeMode(M))));
	}
	if Tools > 0 {
		if Modes {
			V.push(Item::Separator);
		}
		V.extend((0..Tools.min(usize::from(u8::MAX))).map(|I| Item::Row(if Switch { Row::ImeSwitch(I as u8) } else { Row::ImeSettings(I as u8) })));
	}
	if !V.is_empty() {
		V.push(Item::Separator);
	}
	V

}

pub struct MenuRequest {
	pub kind: host::Kind,
	pub spot: Spot,
	pub mon: MonId,
	pub offered: Vec<Status>,
	pub tray: bool,
	pub anchor_x: f32,
	pub glass: Rc<RefCell<IslandGlass>>,
	pub ime: Option<ImeMenu>,
}

struct Made {
	handle: WindowHandle<MenuView>,
	hwnd: isize,
	window: WindowId,
}

#[derive(Default)]
struct MenuHost {
	made: Option<Made>,
	open: bool,
	serial: u64,
	rect: Rect,
	basis: Option<(f32, Rect, i32)>,
	mon: Option<MonId>,
	kind: Option<host::Kind>,
	opened_at: Option<Instant>,
	been_front: bool,
	mouse_was_down: bool,
	watcher: Option<Task<()>>,
}

impl Global for MenuHost {}

fn host_g(Cx: &mut App) -> &mut MenuHost {

	if !Cx.has_global::<MenuHost>() {
		Cx.set_global(MenuHost::default());
	}
	Cx.global_mut::<MenuHost>()

}

pub fn is_open(Cx: &App) -> bool {
	Cx.try_global::<MenuHost>().is_some_and(|H| H.open)
}

pub fn is_open_on(Kind: host::Kind, Cx: &App) -> bool {
	Cx.try_global::<MenuHost>().is_some_and(|H| H.open && H.kind == Some(Kind))
}

pub fn window_ids(Cx: &App) -> Vec<WindowId> {
	Cx.try_global::<MenuHost>().and_then(|H| H.made.as_ref().map(|M| M.window)).into_iter().collect()
}

pub fn shutdown(Cx: &mut App) {

	if !Cx.has_global::<MenuHost>() {
		return;
	}
	let Host = Cx.remove_global::<MenuHost>();
	if let Some(M) = Host.made {
		let _ = M.handle.update(Cx, |V, Window, Cx| {
			V.on_hidden(Cx);
			Window.remove_window();
		});
	}

}

pub fn open(Req: MenuRequest, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		Cx.update(|Cx| open_now(Req, Cx));
	})
	.detach();
}

fn basis_of(Mon: MonId, Kind: host::Kind, Cx: &App) -> Option<(f32, Rect, i32)> {

	let (Scale, Work) = host::monitor_work(Cx)?;
	let Glass = if Kind == host::Kind::Middle { host::popup_glass_rect_on(Mon, Cx)? } else { host::current_glass_rect_on(Mon, Kind, Cx)? };
	Some((Scale, Work, if host::vertical(Cx) { Glass.left } else { Glass.top }))

}

fn on_window_close(Cx: &mut App) {
	close(CloseCause::WindowClose, Cx);
}

fn open_now(Req: MenuRequest, Cx: &mut App) {

	if host::is_fullscreen(Cx) {
		return;
	}
	host::set_active(Req.mon, Cx);
	let Some((Scale, Work, GlassTop)) = basis_of(Req.mon, Req.kind, Cx) else { return };
	let Made = Cx.try_global::<MenuHost>().and_then(|H| H.made.as_ref().map(|M| (M.handle, M.hwnd)));
	let (Handle, Hwnd) = match Made {
		Some(M) => M,
		None => {
			let Some((_, _, Near)) = popup_win::anchor_basis(Cx) else { return };
			let Display = Cx.primary_display().map(|D| D.id());
			let Isl = Req.glass.clone();
			let Some(Handle) = popup_win::open_hidden((WIDTH, 200.0), Display, Near, Scale, on_window_close, move |Window, Cx| MenuView::new(Isl, Window, Cx), Cx) else {
				log::warn!("dock: cannot make the right island's menu window");
				return;
			};
			let Some(Hwnd) = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).ok().filter(|H| *H != 0) else { return };
			host_g(Cx).made = Some(Made { handle: Handle, hwnd: Hwnd, window: Handle.window_id() });
			(Handle, Hwnd)
		}
	};
	let Dark = Req.glass.borrow().dark();
	let Serial = {
		let P = host_g(Cx);
		P.serial += 1;
		P.open = true;
		P.opened_at = Some(Instant::now());
		P.been_front = false;
		P.mouse_was_down = geo::any_button_down();
		P.basis = Some((Scale, Work, GlassTop));
		P.mon = Some(Req.mon);
		P.kind = Some(Req.kind);
		P.serial
	};
	let mut items = items(Req.spot, Req.kind == host::Kind::Right, Req.mon.is_home(), &Req.offered, Req.tray);
	if Req.spot == Spot::Glass && fw_win::engine_guard::shell_present() {
		items.push(Item::Row(Row::Quit));
	}
	if let Some(Ime) = &Req.ime {
		let mut Rows = ime_items(Ime.target.is_some(), Ime.tools.len(), Ime.switch);
		if Ime.only {
			Rows.pop_if(|I| *I == Item::Separator);
			Rows.insert(0, Item::Header(Head::Methods));
			Rows.extend([Item::Separator, Item::Row(Row::MoreKeyboard)]);
			items = Rows;
		} else {
			items.splice(0..0, Rows);
		}
	}
	let (W, H) = (width(&items), height(&items));
	let Ime = Req.ime.clone();
	let _ = Handle.update(Cx, |V, _, Cx| V.on_open(items, Ime, Req.glass.clone(), Cx));
	let K = if Req.kind == host::Kind::Middle { host::size_on(Req.mon, Cx) } else { host::side_size_on(Req.mon, Cx) };
	let AtPointer = (Req.spot == Spot::Glass && !host::vertical(Cx)).then(geo::cursor).flatten();
	let rect = if let Some(C) = AtPointer {
		place::at_pointer(C, (W, H), Scale, Work)
	} else if host::vertical(Cx) {
		let Y = geo::cursor().map_or(Req.anchor_x.round() as i32, |(_, Y)| Y);
		place::beside_icon(Y, GlassTop, (W, H), Scale, K, Work)
	} else {
		place::above_icon(Req.anchor_x.round() as i32, GlassTop, (W, H), Scale, K, Work)
	};
	host_g(Cx).rect = rect;
	Cx.spawn(async move |Cx| {
		fw_win::window::set_dark_mode(Hwnd, Dark);
		geo::show_at(Hwnd, rect);
		fw_win::window::bring_to_front_quietly(Hwnd);
		Cx.update(|Cx| {
			let _ = Handle.update(Cx, |V, Window, Cx| V.on_shown(Dark, Window, Cx));
		});
	})
	.detach();
	let Watcher = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(WATCH_EVERY).await;
			if !Cx.update(|Cx| watch_once(Serial, Cx)) {
				break;
			}
		}
	});
	host_g(Cx).watcher = Some(Watcher);

}

fn watch_once(Serial: u64, Cx: &mut App) -> bool {

	let Some(H) = Cx.try_global::<MenuHost>() else { return false };
	let (Some(Made), true) = (H.made.as_ref(), H.open && H.serial == Serial) else { return false };
	if crate::snip::active(Cx) {
		Cx.global_mut::<MenuHost>().mouse_was_down = geo::any_button_down();
		return true;
	}
	let Hwnd = Made.hwnd;
	let (rect, OpenedAt, BeenFront, WasDown, Then, Mon, Kind) = (H.rect, H.opened_at, H.been_front, H.mouse_was_down, H.basis, H.mon, H.kind);
	if host::is_fullscreen(Cx) {
		close(CloseCause::FullScreen, Cx);
		return false;
	}
	if Then.is_some() && Mon.zip(Kind).and_then(|(M, K)| basis_of(M, K, Cx)) != Then {
		close(CloseCause::LayoutChanged, Cx);
		return false;
	}
	let Fg = fw_win::dock::foreground_root();
	let Front = Fg == Hwnd;
	let Down = geo::any_button_down();
	let Outside = geo::cursor().is_some_and(|C| geo::outside_click(WasDown, Down, C, rect, Rect::default()));
	{
		let H = Cx.global_mut::<MenuHost>();
		H.been_front |= Front;
		H.mouse_was_down = Down;
	}
	if Fg != 0 && Fg != Hwnd && fw_win::dock::fullscreen::is_capture_overlay(Fg) {
		return true;
	}
	if Outside {
		close(CloseCause::ClickOutside, Cx);
		return false;
	}
	let Since = OpenedAt.map_or(0, |T| T.elapsed().as_millis() as u64);
	if geo::lost_foreground(Hwnd, Fg, BeenFront || Front, Since) {
		close(CloseCause::ForegroundLost, Cx);
		return false;
	}
	true

}

pub fn close(Cause: CloseCause, Cx: &mut App) {

	let Some(H) = Cx.try_global::<MenuHost>() else { return };
	let (true, Some(Made)) = (H.open, H.made.as_ref()) else { return };
	let (Hwnd, Handle) = (Made.hwnd, Made.handle);
	let Animate = crate::settings::animations();
	{
		let H = Cx.global_mut::<MenuHost>();
		H.open = false;
		H.serial += 1;
		H.watcher = None;
	}
	let _ = Handle.update(Cx, |V, _, Cx| V.on_close(Cx));
	let _ = Cause;
	Cx.spawn(async move |Cx| {
		if Animate {
			Cx.background_executor().timer(Duration::from_millis(u64::from(geo::ANIM_MS) + 20)).await;
		}
		if Cx.update(|Cx| is_open(Cx)) {
			return;
		}
		geo::hide(Hwnd);
		Cx.update(|Cx| {
			let _ = Handle.update(Cx, |V, _, Cx| V.on_hidden(Cx));
		});
	})
	.detach();

}

pub struct MenuView {
	island: Rc<RefCell<IslandGlass>>,
	hwnd: isize,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	shown: bool,
	closing: bool,
	anim: Option<(Instant, bool)>,
	focus: FocusHandle,
	items: Vec<Item>,
	hot: Option<Row>,
	ime: Option<ImeMenu>,
}

impl MenuView {
	fn new(Island: Rc<RefCell<IslandGlass>>, Window: &mut Window, Cx: &mut Context<Self>) -> Self {
		MenuView {
			island: Island,
			hwnd: crate::look::window::hwnd_of(Window),
			popup: None,
			_watch: None,
			shown: false,
			closing: false,
			anim: None,
			focus: Cx.focus_handle(),
			items: Vec::new(),
			hot: None,
			ime: None,
		}
	}

	fn on_open(&mut self, Items: Vec<Item>, Ime: Option<ImeMenu>, Island: Rc<RefCell<IslandGlass>>, Cx: &mut Context<Self>) {

		self.retire_ime(Cx);
		self.items = Items;
		self.ime = Ime;
		self.island = Island;
		self.hot = None;
		self.shown = true;
		self.closing = false;
		self.anim = Some((Instant::now(), true));
		Cx.notify();

	}

	fn on_shown(&mut self, Dark: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.popup.is_none() && self.shown {
			self.popup = Some(PopupGlass::start_dock_panel(self.hwnd, Dark));
			self._watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.popup.as_mut()));
		}
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	fn on_close(&mut self, Cx: &mut Context<Self>) {

		self.closing = true;
		self.anim = Some((Instant::now(), false));
		Cx.notify();

	}

	fn on_hidden(&mut self, Cx: &mut Context<Self>) {

		self.shown = false;
		self.closing = false;
		self.anim = None;
		self.popup = None;
		self._watch = None;
		self.items.clear();
		self.retire_ime(Cx);
		self.hot = None;
		Cx.notify();

	}

	fn retire_ime(&mut self, Cx: &mut Context<Self>) {
		if let Some(Ime) = self.ime.take() {
			let Images: Vec<std::sync::Arc<RenderImage>> = Ime.icons.into_iter().flatten().collect();
			super::tray_strip::retire(Images, Cx);
		}
	}

	fn live(&self) -> bool {
		self.shown && !self.closing
	}

	fn hover(&mut self, row: Row, On: bool, Cx: &mut Context<Self>) {

		if On {
			self.hot = Some(row);
		} else if self.hot == Some(row) {
			self.hot = None;
		} else {
			return;
		}
		Cx.notify();

	}

	fn choose(&mut self, row: Row, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		let Before = super::control::MenuSettings::of(Cx.global::<crate::settings::Settings>());
		match row {
			Row::TaskManager => {
				if crate::settings::other_task_manager() {
					Cx.spawn(async move |_, Cx| {
						Cx.background_executor().timer(Duration::from_millis(u64::from(geo::ANIM_MS) + 60)).await;
						super::actions::open_task_manager();
					}).detach();
				} else {
					super::actions::open_task_manager();
				}
			}
			Row::ShowDesktop => {
				Cx.spawn(async move |_, Cx| {
					Cx.background_executor().timer(Duration::from_millis(u64::from(geo::ANIM_MS) + 60)).await;
					crate::shell::keylayer::toggle_show_desktop();
				})
				.detach();
			}
			Row::Shown(s) => {
				let Show = !shown(s, Cx);
				crate::settings::update(Cx, move |St| St.dock_status_hidden = status_order::with_hidden(&St.dock_status_hidden, s, Show));
			}
			Row::Hide(s) => crate::settings::update(Cx, move |St| St.dock_status_hidden = status_order::with_hidden(&St.dock_status_hidden, s, false)),
			Row::DesktopStrip => crate::settings::update(Cx, |St| St.dock_show_desktop = !St.dock_show_desktop),
			Row::TrayCompact => crate::settings::update(Cx, |St| St.dock_tray_compact = !St.dock_tray_compact),
			Row::TrayTwoRows => crate::settings::update(Cx, |St| St.dock_tray_two_rows = !St.dock_tray_two_rows),
			Row::TrayAllIcons => crate::settings::update(Cx, |St| St.dock_tray_all_icons = !St.dock_tray_all_icons),
			Row::AutoHide => crate::settings::update(Cx, |St| St.dock_autohide = !St.dock_autohide),
			Row::LockIcons => crate::settings::update(Cx, |St| St.dock_lock_icons = !St.dock_lock_icons),
			Row::Labels => crate::settings::update(Cx, |St| St.dock_labels = !St.dock_labels),
			Row::Magnify(M) => crate::settings::update(Cx, move |St| St.dock_magnify = M),
			Row::DockSettings => {
				fw_win::look::win::allow_any_foreground();
				super::actions::run_foldwick(vec!["--settings=dock/dock".to_string()]);
			}
			Row::Page(P) => super::panel_parts::open_uri(P.uri()),
			Row::MoreKeyboard => super::panel_parts::open_uri(Page::Language.uri()),
			Row::OpenBin => {
				fw_win::look::win::allow_any_foreground();
				super::actions::open_place(fw_win::dock::Place::RecycleBin);
			}
			Row::RestoreLastDeleted => super::actions::restore_last_deleted(),
			Row::EmptyBin => {
				fw_win::look::win::allow_any_foreground();
				super::actions::empty_bin();
			}
			Row::OpenDownloads => {
				fw_win::look::win::allow_any_foreground();
				super::actions::open_place(fw_win::dock::Place::Downloads);
			}
			Row::HidePlace(P) => {
				crate::settings::update(Cx, move |St| match P {
					fw_win::dock::Place::RecycleBin => St.dock_hide_recycle_bin = true,
					fw_win::dock::Place::Downloads => St.dock_hide_downloads = true,
					fw_win::dock::Place::TaskManager => St.dock_show_task_manager = false,
				});
				if P == fw_win::dock::Place::RecycleBin {
					super::bin_feed::on_settings(Cx);
				}
			}
			Row::ImeMode(M) => {
				if let Some((Target, _)) = self.ime.as_ref().and_then(|I| I.target) {
					Cx.background_executor()
						.spawn(async move {
							if !fw_win::inputlang::set_ime_mode(Target, M) {
								log::info!("dock: the IME did not take the mode {M:?}");
							}
						})
						.detach();
				}
			}
			Row::ImeSwitch(I) => {
				if let Some(Tool) = self.ime.as_ref().and_then(|Ime| Ime.tools.get(usize::from(I))).cloned() {
					Cx.spawn(async move |_, Cx| {
						Cx.background_executor().timer(Duration::from_millis(u64::from(geo::ANIM_MS) + 60)).await;
						Cx.background_executor().spawn(async move { fw_win::inputlang::activate_tool(&Tool); }).await;
					})
					.detach();
				}
			}
			Row::ImeSettings(I) => {
				if let Some(Tool) = self.ime.as_ref().and_then(|Ime| Ime.tools.get(usize::from(I))) {
					fw_win::look::win::allow_any_foreground();
					super::actions::run_foldwick(fw_win::inputlang::settings_args(Tool));
				}
			}
			Row::Quit => {
				std::thread::spawn(|| {
					if !crate::search_pipe::ask_quit() {
						super::control::stop_now();
					}
				});
			}
		}
		let s = Cx.global::<crate::settings::Settings>();
		if super::control::MenuSettings::of(s) != Before {
			super::control::tell_main_app(s);
		}
		self.closing = true;
		Cx.defer(|Cx| close(CloseCause::Chosen, Cx));

	}

	fn key(&mut self, Key: &str, Shift: bool, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		match Key {
			"escape" => {
				self.closing = true;
				Cx.defer(|Cx| close(CloseCause::Escape, Cx));
				return;
			}
			"enter" | "space" => {
				if let Some(R) = self.hot {
					self.choose(R, Cx);
				}
				return;
			}
			"down" => self.hot = step(&self.items, self.hot, 1),
			"up" => self.hot = step(&self.items, self.hot, -1),
			"tab" => self.hot = step(&self.items, self.hot, if Shift { -1 } else { 1 }),
			"home" => self.hot = step(&self.items, None, 1),
			"end" => self.hot = step(&self.items, None, -1),
			_ => return,
		}
		Cx.notify();

	}
}

pub fn mode_name(M: fw_win::inputlang::ImeMode) -> &'static str {

	use fw_win::inputlang::ImeMode as M;
	match M {
		M::Hiragana => t!("Hiragana"),
		M::FullKatakana => t!("Tam genişlikte Katakana"),
		M::FullAlpha => t!("Tam genişlikte alfanümerik"),
		M::HalfKatakana => t!("Yarım genişlikte Katakana"),
		M::HalfAlpha => t!("Yarım genişlikte alfanümerik"),
		M::Direct => t!("Doğrudan giriş"),
	}

}

fn shown(s: Status, Cx: &App) -> bool {
	Cx.try_global::<crate::settings::Settings>().is_none_or(|St| !status_order::is_hidden(&St.dock_status_hidden, s))
}

fn ticked(row: Row, Cx: &App) -> Option<bool> {

	let St = Cx.try_global::<crate::settings::Settings>();
	match row {
		Row::Shown(s) => Some(shown(s, Cx)),
		Row::DesktopStrip => Some(St.is_some_and(|s| s.dock_show_desktop)),
		Row::TrayCompact => Some(St.is_some_and(|s| s.dock_tray_compact)),
		Row::TrayTwoRows => Some(St.is_some_and(|s| s.dock_tray_two_rows)),
		Row::TrayAllIcons => Some(St.is_some_and(|s| s.dock_tray_all_icons)),
		Row::AutoHide => Some(St.is_some_and(|s| s.dock_autohide)),
		Row::LockIcons => Some(St.is_some_and(|s| s.dock_lock_icons)),
		Row::Labels => Some(St.is_some_and(|s| s.dock_labels)),
		Row::Magnify(M) => Some(St.is_some_and(|s| s.dock_magnify == M)),
		_ => None,
	}

}

fn label(row: Row) -> (Option<L>, String, Option<&'static str>) {
	match row {
		Row::TaskManager => (Some(L::Activity), t!("Görev Yöneticisi").to_string(), None),
		Row::ShowDesktop => (Some(L::Monitor), t!("Masaüstünü göster").to_string(), Some(t!("Çift tık"))),
		Row::Shown(s) => (None, super::status_card::name(s).to_string(), None),
		Row::DesktopStrip => (None, t!("Masaüstünü göster şeridi").to_string(), None),
		Row::TrayCompact => (None, t!("Tepsi simgeleri sık dursun").to_string(), None),
		Row::TrayTwoRows => (None, t!("Tepsi iki satırda").to_string(), None),
		Row::TrayAllIcons => (None, t!("Tüm tepsi simgeleri adada (^ paneli olmadan)").to_string(), None),
		Row::AutoHide => (None, t!("Dock'u otomatik gizle").to_string(), None),
		Row::LockIcons => (None, t!("Simgeleri kilitle").to_string(), None),
		Row::Labels => (None, t!("İkonların altında adlar").to_string(), None),
		Row::Magnify(DockMagnify::Off) => (None, t!("Kapalı").to_string(), None),
		Row::Magnify(DockMagnify::Highlight) => (None, t!("Yalnızca vurgu").to_string(), None),
		Row::Magnify(DockMagnify::Subtle) => (None, t!("Hafif").to_string(), None),
		Row::Magnify(DockMagnify::Full) => (None, t!("Tam").to_string(), None),
		Row::DockSettings => (Some(L::Settings), t!("Dock ayarları").to_string(), None),
		Row::Page(Page::Language) => (Some(L::Languages), t!("Dil ve klavye ayarları").to_string(), None),
		Row::Page(Page::Network) => (Some(L::Network), t!("Ağ ve İnternet ayarları").to_string(), None),
		Row::Page(Page::Sound) => (Some(L::Volume2), t!("Ses ayarları").to_string(), None),
		Row::Page(Page::VolumeMixer) => (Some(L::SlidersHorizontal), t!("Ses düzeyi karıştırıcısı").to_string(), None),
		Row::Page(Page::Power) => (Some(L::BatteryFull), t!("Güç ve pil ayarları").to_string(), None),
		Row::Page(Page::Security) => (Some(L::ShieldCheck), t!("Windows Güvenliği'ni aç").to_string(), None),
		Row::Page(Page::DateTime) => (Some(L::Clock), t!("Tarih ve saat ayarları").to_string(), None),
		Row::Page(Page::Notifications) => (Some(L::Bell), t!("Bildirim ayarları").to_string(), None),
		Row::Hide(_) => (Some(L::EyeOff), t!("Bu simgeyi gizle").to_string(), None),
		Row::Quit => (Some(L::LogOut), t!("Çıkış").to_string(), None),
		Row::OpenBin => (Some(L::SquareArrowOutUpRight), t!("Aç").to_string(), None),
		Row::RestoreLastDeleted => (Some(L::Undo2), t!("Son silineni geri yükle").to_string(), None),
		Row::EmptyBin => (Some(L::Trash), t!("Geri Dönüşüm Kutusunu boşalt").to_string(), None),
		Row::OpenDownloads => (Some(L::SquareArrowOutUpRight), t!("Aç").to_string(), None),
		Row::HidePlace(_) => (Some(L::EyeOff), t!("Bu simgeyi gizle").to_string(), None),
		Row::ImeMode(M) => (None, mode_name(M).to_string(), None),
		Row::ImeSettings(_) => (Some(L::Settings), t!("{ime} ayarları").to_string(), None),
		Row::ImeSwitch(_) => (None, String::new(), None),
		Row::MoreKeyboard => (None, t!("Diğer klavye ayarları").to_string(), None),
	}
}

impl Render for MenuView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown || self.items.is_empty() {
			return div().size_full().into_any_element();
		}
		let (Pal, _) = host::frame_palette(&self.island, Window);
		let Dark = Pal.mix < 0.5;
		let Fill = glass_watch::dock_panel_fill(Dark, self.popup.as_ref().is_none_or(|G| G.fallback()));
		let Frame = match self.anim {
			Some((T, Opening)) => geo::frame(T.elapsed().as_millis() as u32, Opening, crate::settings::animations()),
			None => geo::Frame { opacity: 1.0, drop_px: 0.0, done: true },
		};
		if !Frame.done {
			Window.request_animation_frame();
		}
		let (Hover, Text, Secondary, Line) = (Pal.hover_fill().hsla(), Pal.text().hsla(), Pal.text_secondary().hsla(), Pal.separator().hsla());
		let Accent: Hsla = gpui::rgb(Cx.try_global::<super::look::Env>().map_or(0x0078D4, |E| E.accent)).into();
		let mut Column = v_flex().size_full().p(px(PAD)).opacity(Frame.opacity).mt(px(Frame.drop_px));
		for item in self.items.clone() {
			Column = Column.child(match item {
				Item::Row(row @ Row::ImeSwitch(I)) => {
					let (Ix, Ime) = (usize::from(I), self.ime.as_ref());
					let Active = Ime.and_then(|M| M.active) == Some(Ix);
					let Name = Ime.and_then(|M| M.tools.get(Ix)).map_or(String::new(), |T| T.name.clone());
					let Lang = Ime.and_then(|M| M.langs.get(Ix)).cloned().unwrap_or_default();
					let Code = Ime.and_then(|M| M.codes.get(Ix)).cloned().unwrap_or_default();
					let Lead: AnyElement = match Ime.and_then(|M| M.icons.get(Ix).cloned().flatten()) {
						Some(icon) => gpui::img(icon).size(px(20.)).into_any_element(),
						None if !Code.is_empty() => div().text_size(px(12.)).font_weight(gpui::FontWeight::SEMIBOLD).child(Code).into_any_element(),
						None => Icon::new(L::Keyboard).size(icon::LG).text_color(Text).into_any_element(),
					};
					h_flex()
						.id(SharedString::from(format!("island-menu-{row:?}")))
						.relative()
						.h(px(52.0f32))
						.flex_shrink_0()
						.px(px(12.))
						.gap(px(12.))
						.items_center()
						.rounded(px(6.))
						.cursor_pointer()
						.when(Active || self.hot == Some(row), move |D| D.bg(Hover))
						.when(Active, move |D| D.child(div().absolute().left(px(0.)).top(px((52.0f32 - 18.) / 2.)).w(px(3.)).h(px(18.)).rounded(px(2.)).bg(Accent)))
						.child(div().w(px(32.)).flex_shrink_0().flex().items_center().justify_center().child(Lead))
						.child(v_flex().flex_1().min_w_0().child(div().truncate().child(Lang)).child(div().truncate().text_size(px(12.)).text_color(Secondary).child(Name)))
						.on_hover(Cx.listener(move |This, On: &bool, _, Cx| This.hover(row, *On, Cx)))
						.on_click(Cx.listener(move |This, _, _, Cx| This.choose(row, Cx)))
						.into_any_element()
				}
				Item::Row(row @ Row::MoreKeyboard) => h_flex()
					.id(SharedString::from(format!("island-menu-{row:?}")))
					.h(px(ROW_H))
					.flex_shrink_0()
					.px(px(12.))
					.items_center()
					.rounded(px(6.))
					.cursor_pointer()
					.text_size(px(12.))
					.when(self.hot == Some(row), move |D| D.bg(Hover))
					.child(label(row).1)
					.on_hover(Cx.listener(move |This, On: &bool, _, Cx| This.hover(row, *On, Cx)))
					.on_click(Cx.listener(move |This, _, _, Cx| This.choose(row, Cx)))
					.into_any_element(),
				Item::Header(Head::Methods) => h_flex()
					.h(px(40.0f32))
					.flex_shrink_0()
					.px(px(12.))
					.gap(px(10.))
					.items_center()
					.child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(t!("Klavye düzeni")))
					.child(div().px(px(6.)).py(px(1.)).rounded(px(4.)).border_1().border_color(Line).text_size(px(11.)).text_color(Secondary).child(t!("Windows + Boşluk")))
					.into_any_element(),
				Item::Row(row) => {
					let (Glyph, mut TextOf, Hint) = label(row);
					let Tick = match row {
						Row::ImeMode(M) => Some(self.ime.as_ref().and_then(|I| I.target).is_some_and(|(_, Now)| Now == M)),
						_ => ticked(row, Cx),
					};
					if let Row::ImeSettings(I) = row {
						let Name = self.ime.as_ref().and_then(|Ime| Ime.tools.get(usize::from(I))).map_or("IME", |T| T.name.as_str());
						TextOf = TextOf.replace("{ime}", Name);
					}
					let Lead: AnyElement = match (Tick, Glyph) {
						(Some(true), _) => Icon::new(L::Check).size(icon::MD).text_color(Text).into_any_element(),
						(Some(false), _) | (None, None) => div().size(px(16.)).into_any_element(),
						(None, Some(G)) => Icon::new(G).size(icon::MD).text_color(Text).into_any_element(),
					};
					h_flex()
						.id(SharedString::from(format!("island-menu-{row:?}")))
						.h(px(ROW_H))
						.flex_shrink_0()
						.px(px(10.))
						.gap(px(10.))
						.items_center()
						.rounded(px(8.))
						.cursor_pointer()
						.when(self.hot == Some(row), move |D| D.bg(Hover))
						.child(div().size(px(18.)).flex_shrink_0().flex().items_center().justify_center().child(Lead))
						.child(div().flex_1().min_w_0().truncate().child(TextOf))
						.when_some(Hint, move |D, H| D.child(div().flex_shrink_0().text_xs().text_color(Secondary).child(H)))
						.on_hover(Cx.listener(move |This, On: &bool, _, Cx| This.hover(row, *On, Cx)))
						.on_click(Cx.listener(move |This, _, _, Cx| This.choose(row, Cx)))
						.into_any_element()
				}
				Item::Header(Head) => div()
					.h(px(26.0f32))
					.flex_shrink_0()
					.px(px(10.))
					.flex()
					.items_end()
					.pb(px(3.))
					.text_xs()
					.text_color(Secondary)
					.child(match Head {
						Head::Dock => t!("Dock"),
						Head::Magnify => t!("Simge büyütme"),
						Head::Symbols => t!("Gösterilen simgeler"),
						Head::Methods => t!("Klavye düzeni"),
					})
					.into_any_element(),
				Item::Separator => div()
					.h(px(SEPARATOR_H))
					.flex_shrink_0()
					.flex()
					.items_center()
					.px(px(6.))
					.child(div().h(px(1.)).w_full().bg(Line))
					.into_any_element(),
			});
		}
		div()
			.id("island-menu")
			.relative()
			.size_full()
			.bg(Fill)
			.text_color(Text)
			.text_size(px(13.))
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| {
				let Key = Ev.keystroke.key.as_str();
				if matches!(Key, "escape" | "enter" | "space" | "down" | "up" | "tab" | "home" | "end") {
					Cx.stop_propagation();
					This.key(Key, Ev.keystroke.modifiers.shift, Cx);
				}
			}))
			.child(Column)
			.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::{DockMagnify, Item, PAD, Page, ROW_H, Row, SEPARATOR_H, Spot, Status, height, items, offered, step};

	fn rows(Items: &[Item]) -> Vec<Row> {
		Items.iter().filter_map(|I| if let Item::Row(R) = I { Some(*R) } else { None }).collect()
	}

	#[test]
	fn the_ime_rows_come_first_with_modes_only_for_a_window_that_types() {

		use fw_win::inputlang::ImeMode;
		let All = super::ime_items(true, 2, false);
		let Modes: Vec<Row> = ImeMode::ALL.map(Row::ImeMode).into();
		assert_eq!(rows(&All), [Modes.clone(), vec![Row::ImeSettings(0), Row::ImeSettings(1)]].concat());
		assert_eq!(All.iter().filter(|i| **i == Item::Separator).count(), 2, "between the modes and the settings, and after");
		assert_eq!(rows(&super::ime_items(false, 1, false)), [Row::ImeSettings(0)], "no window types through the IME: no modes to set");
		assert_eq!(rows(&super::ime_items(true, 0, false)), Modes);
		assert_eq!(rows(&super::ime_items(false, 2, true)), [Row::ImeSwitch(0), Row::ImeSwitch(1)], "the input language's list: the input methods to switch to");
		assert!(super::ime_items(false, 0, false).is_empty(), "nothing to add: the menu is as before");

	}

	#[test]
	fn a_symbol_offers_its_settings_page_and_to_hide_it() {

		let M = items(Spot::Status(Status::Language), true, true, &[], true);
		assert_eq!(rows(&M), [Row::Page(Page::Language), Row::Hide(Status::Language), Row::DockSettings]);
		assert_eq!(rows(&items(Spot::Status(Status::Eject), true, true, &[], true)), [Row::Hide(Status::Eject), Row::DockSettings], "safe removal has no page");
		assert_eq!(
			rows(&items(Spot::Status(Status::Volume), true, true, &[], true)),
			[Row::Page(Page::Sound), Row::Page(Page::VolumeMixer), Row::Hide(Status::Volume), Row::DockSettings],
			"the volume symbol: the sound settings, the mixer, and to hide it"
		);
		assert_eq!(rows(&items(Spot::Clock, true, false, &[], false)), [Row::Page(Page::DateTime), Row::DockSettings]);
		assert_eq!(rows(&items(Spot::Bell, true, false, &[], false)), [Row::Page(Page::Notifications), Row::DockSettings]);
		assert_eq!(rows(&items(Spot::RecycleBin, false, true, &[], false)), [Row::OpenBin, Row::RestoreLastDeleted, Row::EmptyBin, Row::HidePlace(fw_win::dock::Place::RecycleBin), Row::DockSettings]);
		assert_eq!(rows(&items(Spot::Downloads, false, true, &[], false)), [Row::OpenDownloads, Row::HidePlace(fw_win::dock::Place::Downloads), Row::DockSettings]);
		assert_eq!(rows(&items(Spot::TaskManager, false, true, &[], false)), [Row::TaskManager, Row::HidePlace(fw_win::dock::Place::TaskManager), Row::DockSettings]);

	}

	#[test]
	fn the_empty_glass_offers_the_symbols_ticks_and_brings_a_hidden_one_back() {

		let offered = offered(true, false);
		assert_eq!(offered, [Status::Eject, Status::Security, Status::Language, Status::Network, Status::Volume], "no battery on this PC");
		let M = rows(&items(Spot::Glass, true, true, &offered, true));
		assert_eq!(&M[..2], [Row::TaskManager, Row::ShowDesktop]);
		assert!(M.contains(&Row::Shown(Status::Language)));
		assert!(M.contains(&Row::TrayCompact) && M.contains(&Row::DesktopStrip) && M.contains(&Row::TrayAllIcons));
		assert_eq!(M.last(), Some(&Row::DockSettings));
		assert!(!super::offered(false, true).contains(&Status::Language), "one keyboard layout: no language symbol to offer");
		let Quick = [Row::AutoHide, Row::LockIcons, Row::Labels, Row::Magnify(DockMagnify::Off), Row::Magnify(DockMagnify::Highlight), Row::Magnify(DockMagnify::Subtle), Row::Magnify(DockMagnify::Full)];
		let Plain: Vec<Row> = [Row::TaskManager, Row::ShowDesktop].into_iter().chain(Quick).chain([Row::DockSettings]).collect();
		assert_eq!(rows(&items(Spot::Glass, true, false, &offered, true)), Plain);
		assert!(!rows(&items(Spot::Glass, true, true, &offered, false)).contains(&Row::TrayCompact), "no tray strip: no tray rows");
		assert!(!rows(&items(Spot::Glass, true, true, &offered, false)).contains(&Row::TrayAllIcons), "no tray strip: no tray rows");
		assert_eq!(rows(&items(Spot::Glass, false, true, &offered, true)), Plain);

	}

	#[test]
	fn the_keys_walk_the_rows_and_skip_the_rest() {

		let M = items(Spot::Glass, true, true, &[Status::Network], false);
		assert_eq!(step(&M, None, 1), Some(Row::TaskManager));
		assert_eq!(step(&M, None, -1), Some(Row::DockSettings));
		assert_eq!(step(&M, Some(Row::ShowDesktop), 1), Some(Row::AutoHide), "over the separator and the title");
		assert_eq!(step(&M, Some(Row::Magnify(DockMagnify::Full)), 1), Some(Row::Shown(Status::Network)));
		assert_eq!(step(&M, Some(Row::DockSettings), 1), Some(Row::TaskManager), "round");
		assert_eq!(height(&[Item::Row(Row::TaskManager), Item::Separator]), 2.0 * PAD + ROW_H + SEPARATOR_H);

	}
}

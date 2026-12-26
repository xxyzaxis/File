use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::appmenu::{self as model, Fixed, Item, Menu, RowId, Shape};
use fw_win::dock::layout::Rect;
use fw_win::dock::panel::{self as geo, CloseCause};
use fw_win::dock::preview as place;
use fw_win::dock::winops::{self, WinRef};
use fw_win::dock::{DockApp, ownpins};

use super::backdrop::IslandGlass;
use super::host;
use super::jump_source::{self, JumpApp, Section};
use super::look::Palette;
use super::popup_win;
use super::{icons, plan};
use crate::glass_watch::{self, PopupGlass};
use crate::t;

const WATCH_EVERY: Duration = Duration::from_millis(50);

pub struct MenuRequest {
	pub app: DockApp,
	pub icon: Option<Arc<RenderImage>>,
	pub anchor_x: f32,
	pub glass: Rc<RefCell<IslandGlass>>,
}

pub fn open(Req: MenuRequest, Cx: &mut App) {

	let Started = Instant::now();
	Cx.spawn(async move |Cx| {
		Cx.update(|Cx| open_now(Req, Started, Cx));
	})
	.detach();

}

pub fn is_open(Cx: &App) -> bool {
	Cx.try_global::<MenuHost>().is_some_and(|H| H.open)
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
			V.on_hidden(Window, Cx);
			Window.remove_window();
		});
	}

}

struct Made {
	handle: WindowHandle<MenuView>,
	hwnd: isize,
	window: WindowId,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Basis {
	scale: f32,
	work: Rect,
	glass_top: i32,
}

#[derive(Default)]
struct MenuHost {
	made: Option<Made>,
	open: bool,
	serial: u64,
	rect: Rect,
	basis: Option<Basis>,
	anchor_x: i32,
	previous: isize,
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

fn on_window_close(Cx: &mut App) {
	close(CloseCause::WindowClose, Cx);
}

fn ensure_window(Island: &Rc<RefCell<IslandGlass>>, Cx: &mut App) -> Option<(WindowHandle<MenuView>, isize, bool)> {

	if let Some(M) = Cx.try_global::<MenuHost>().and_then(|H| H.made.as_ref()) {
		return Some((M.handle, M.hwnd, false));
	}
	let (Scale, _, Glass) = popup_win::anchor_basis(Cx)?;
	let Display = Cx.primary_display().map(|D| D.id());
	let Isl = Island.clone();
	let Handle = popup_win::open_hidden((model::WIDTH, 160.0), Display, Glass, Scale, on_window_close, move |Window, Cx| MenuView::new(Isl, Window, Cx), Cx)?;
	let Hwnd = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).ok().filter(|H| *H != 0)?;
	host_g(Cx).made = Some(Made { handle: Handle, hwnd: Hwnd, window: Handle.window_id() });
	Some((Handle, Hwnd, true))

}

fn open_now(Req: MenuRequest, Started: Instant, Cx: &mut App) {

	if host::is_fullscreen(Cx) {
		return;
	}
	let Some((Scale, Work, Glass)) = popup_win::anchor_basis(Cx) else { return };
	let Some((Handle, Hwnd, MadeNow)) = ensure_window(&Req.glass, Cx) else {
		log::warn!("dock: cannot make the app menu's window");
		return;
	};
	let Dark = Req.glass.borrow().dark();
	let Vertical = host::vertical(Cx);
	let AnchorX = Req.anchor_x.round() as i32;
	let Serial = {
		let WasOpen = Cx.try_global::<MenuHost>().is_some_and(|H| H.open);
		let Front = fw_win::dock::foreground_root();
		let P = host_g(Cx);
		P.serial += 1;
		if !WasOpen && P.made.as_ref().is_none_or(|M| M.hwnd != Front) {
			P.previous = Front;
		}
		P.open = true;
		P.opened_at = Some(Instant::now());
		P.been_front = false;
		P.mouse_was_down = geo::any_button_down();
		P.basis = Some(Basis { scale: Scale, work: Work, glass_top: if Vertical { Glass.left } else { Glass.top } });
		P.anchor_x = AnchorX;
		P.serial
	};
	super::hover_preview::block(true, Cx);
	let Jump = JumpApp::of(&Req.app);
	let Size = Handle
		.update(Cx, |V, Window, Cx| {
			V.on_open(Req.app, Req.icon, Jump.clone(), Serial, Window, Cx);
			(model::WIDTH, V.height())
		})
		.unwrap_or((model::WIDTH, 160.0));
	let rect = if Vertical { place::beside_icon(AnchorX, Glass.left, Size, Scale, host::size_on(host::active(Cx), Cx), Work) } else { place::above_icon(AnchorX, Glass.top, Size, Scale, host::size_on(host::active(Cx), Cx), Work) };
	host_g(Cx).rect = rect;
	Cx.spawn(async move |Cx| {
		fw_win::window::set_dark_mode(Hwnd, Dark);
		geo::show_at(Hwnd, rect);
		fw_win::window::bring_to_front_quietly(Hwnd);
		Cx.update(|Cx| {
			let _ = Handle.update(Cx, |V, Window, Cx| V.on_shown(Dark, Window, Cx));
			log::info!("dock: app menu shown in {:?} from the click at x={AnchorX}{}", Started.elapsed(), if MadeNow { " (window made for it)" } else { "" });
		});
	})
	.detach();
	let Named = Jump.clone();
	Cx.spawn(async move |Cx| {
		let Sections = Cx.background_executor().spawn(async move { jump_source::sections(&Jump) }).await;
		Cx.update(|Cx| sections_arrived(Serial, Sections, Cx));
	})
	.detach();
	if !Named.pinned {
		Cx.spawn(async move |Cx| {
			let Name = Cx.background_executor().spawn(async move { jump_source::display_name(&Named) }).await;
			if let Some(Name) = Name {
				Cx.update(|Cx| name_arrived(Serial, Name, Cx));
			}
		})
		.detach();
	}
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

fn sections_arrived(Serial: u64, Sections: Vec<Section>, Cx: &mut App) {

	let Some(H) = Cx.try_global::<MenuHost>() else { return };
	let (Some(Made), true) = (H.made.as_ref(), H.open && H.serial == Serial) else { return };
	let (Handle, Hwnd) = (Made.handle, Made.hwnd);
	let (Basis, AnchorX) = (H.basis, H.anchor_x);
	let Some(Basis) = Basis else { return };
	let Room = if host::vertical(Cx) { Basis.work.height() as f32 / Basis.scale } else { place::room_above(Basis.glass_top, Basis.scale, host::size_on(host::active(Cx), Cx), Basis.work) };
	let Ok(Height) = Handle.update(Cx, |V, _, Cx| {
		V.set_sections(Sections, Room, Cx);
		V.height()
	}) else {
		return;
	};
	let rect = if host::vertical(Cx) { place::beside_icon(AnchorX, Basis.glass_top, (model::WIDTH, Height), Basis.scale, host::size_on(host::active(Cx), Cx), Basis.work) } else { place::above_icon(AnchorX, Basis.glass_top, (model::WIDTH, Height), Basis.scale, host::size_on(host::active(Cx), Cx), Basis.work) };
	if Cx.global::<MenuHost>().rect == rect {
		return;
	}
	Cx.global_mut::<MenuHost>().rect = rect;
	Cx.spawn(async move |_| {
		geo::show_at(Hwnd, rect);
	})
	.detach();

}

fn name_arrived(Serial: u64, Name: String, Cx: &mut App) {

	let Some(H) = Cx.try_global::<MenuHost>() else { return };
	let (Some(Made), true) = (H.made.as_ref(), H.open && H.serial == Serial) else { return };
	let Handle = Made.handle;
	let _ = Handle.update(Cx, |V, _, Cx| V.set_display_name(Name, Cx));

}

fn basis_changed(Then: &Basis, Now: Option<Basis>) -> bool {
	Now.is_none_or(|N| N != *Then)
}

fn watch_once(Serial: u64, Cx: &mut App) -> bool {

	let Some(H) = Cx.try_global::<MenuHost>() else { return false };
	let (Some(Made), true) = (H.made.as_ref(), H.open && H.serial == Serial) else { return false };
	if crate::snip::active(Cx) {
		Cx.global_mut::<MenuHost>().mouse_was_down = geo::any_button_down();
		return true;
	}
	let Hwnd = Made.hwnd;
	let (rect, OpenedAt, BeenFront, WasDown, Then) = (H.rect, H.opened_at, H.been_front, H.mouse_was_down, H.basis);
	if host::is_fullscreen(Cx) {
		close(CloseCause::FullScreen, Cx);
		return false;
	}
	let Now = popup_win::anchor_basis(Cx).map(|(Scale, Work, Glass)| Basis { scale: Scale, work: Work, glass_top: if host::vertical(Cx) { Glass.left } else { Glass.top } });
	if Then.is_some_and(|T| basis_changed(&T, Now)) {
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
	let (Hwnd, Handle, Previous) = (Made.hwnd, Made.handle, H.previous);
	let Animate = crate::settings::animations();
	{
		let H = Cx.global_mut::<MenuHost>();
		H.open = false;
		H.serial += 1;
		H.watcher = None;
	}
	let _ = Handle.update(Cx, |V, Window, Cx| V.on_close(Window, Cx));
	let Restore = Cause.restores_foreground();
	Cx.spawn(async move |Cx| {
		if Animate {
			Cx.background_executor().timer(Duration::from_millis(u64::from(geo::ANIM_MS) + 20)).await;
		}
		if Cx.update(|Cx| is_open(Cx)) {
			return;
		}
		let Fg = fw_win::dock::foreground_root();
		geo::hide(Hwnd);
		Cx.update(|Cx| {
			let _ = Handle.update(Cx, |V, Window, Cx| V.on_hidden(Window, Cx));
			super::hover_preview::block(false, Cx);
		});
		if Restore && let Some(Target) = geo::restore_to(Previous, Fg, Hwnd, geo::exists(Previous)) {
			geo::give_back(Target);
		}
	})
	.detach();

}

struct Active {
	app: DockApp,
	mon: host::MonId,
	windows: Vec<WinRef>,
	jump: JumpApp,
	icon: Option<Arc<RenderImage>>,
	display_name: Option<String>,
	menu: Menu,
	sections: Vec<Section>,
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
	active: Option<Active>,
	entry_icons: HashMap<String, Arc<RenderImage>>,
	failed: HashSet<String>,
	asked: HashSet<String>,
	_tasks: Vec<Task<()>>,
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
			active: None,
			entry_icons: HashMap::new(),
			failed: HashSet::new(),
			asked: HashSet::new(),
			_tasks: Vec::new(),
		}
	}

	fn on_open(&mut self, App: DockApp, icon: Option<Arc<RenderImage>>, Jump: JumpApp, _serial: u64, _window: &mut Window, Cx: &mut Context<Self>) {

		let Windows = winops::refs(&App.windows);
		let CanEnd = !winops::end_task_processes(&Windows).is_empty();
		let OnDisk = App.launch.as_ref().is_some_and(|L| L.file().is_some());
		let fixed = model::fixed_rows(App.launch.is_some(), OnDisk, ownpins::pin_from_app(&App).is_some(), App.pinned, App.windows.len(), CanEnd);
		let Monitors = match Windows.first() {
			Some(W) => fw_win::dock::winmove::targets(&fw_win::dock::winmove::screens(), fw_win::dock::monitors::monitor_of_window(W.hwnd)),
			None if OnDisk => fw_win::dock::winmove::targets(&fw_win::dock::winmove::screens(), None),
			None => Vec::new(),
		};
		let fixed = model::with_start_row(fixed, super::start::dock_pin_state(&App, Cx));
		let Mon = host::active(Cx);
		let fixed = model::with_screen_row(fixed, host::middle_island_on(Mon, Cx).and_then(|M| M.read(Cx).pin_screen(&App, Cx)));
		let fixed = model::with_window_rows(fixed, &Monitors);
		let fixed = model::without_hidden(fixed, &Cx.global::<crate::settings::Settings>().dock_app_menu_hidden);
		self.active = Some(Active { app: App, mon: Mon, windows: Windows, jump: Jump, icon, display_name: None, menu: Menu::new(fixed), sections: Vec::new() });
		self.shown = true;
		self.closing = false;
		self.anim = Some((Instant::now(), true));
		self._tasks.clear();
		self.asked.clear();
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

	fn on_close(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.closing = true;
		self.anim = Some((Instant::now(), false));
		Cx.notify();

	}

	fn on_hidden(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = false;
		self.closing = false;
		self.anim = None;
		self.popup = None;
		self._watch = None;
		self.active = None;
		self._tasks.clear();
		self.asked.clear();
		super::tray_strip::retire(self.entry_icons.drain().map(|(_, I)| I).collect(), Cx);
		self.failed.clear();
		Cx.notify();

	}

	fn set_display_name(&mut self, Name: String, Cx: &mut Context<Self>) {

		let Some(A) = self.active.as_mut() else { return };
		A.display_name = Some(Name);
		Cx.notify();

	}

	fn height(&self) -> f32 {
		self.active.as_ref().map_or(2.0 * model::PAD, |A| A.menu.height())
	}

	fn set_sections(&mut self, Sections: Vec<Section>, Room: f32, Cx: &mut Context<Self>) {

		let Some(A) = self.active.as_mut() else { return };
		let mut Sections: Vec<Section> = Sections.into_iter().filter(|S| !S.entries.is_empty()).collect();
		let Shape = |S: &Section| Shape { titled: S.title.as_deref().is_some_and(|T| !T.trim().is_empty()), entries: S.entries.len() };
		let Shapes: Vec<Shape> = Sections.iter().map(Shape).collect();
		for (S, N) in Sections.iter_mut().zip(model::fit_entries(&Shapes, A.menu.fixed(), Room)) {
			S.entries.truncate(N);
		}
		Sections.retain(|S| !S.entries.is_empty());
		A.menu.set_sections(Sections.iter().map(Shape).collect());
		A.sections = Sections;
		self.load_entry_icons(Cx);
		Cx.notify();

	}

	fn load_entry_icons(&mut self, Cx: &mut Context<Self>) {

		let Some(A) = self.active.as_ref() else { return };
		let Px = (16.0 * host::env_on(host::active(Cx), Cx).scale).ceil() as u32;
		let Wanted: Vec<(String, fw_win::dock::IconSource)> = A
			.sections
			.iter()
			.flat_map(|S| &S.entries)
			.filter_map(|E| E.icon.clone())
			.map(|Src| (plan::icon_key(&Src), Src))
			.filter(|(Key, _)| !self.asked.contains(Key))
			.collect();
		for (Key, Src) in Wanted {
			if !self.asked.insert(Key.clone()) {
				continue;
			}
			let Task = Cx.spawn(async move |This, Cx| {
				let Bgra = Cx.background_executor().spawn(async move { icons::load_bgra(&[Src], Px) }).await;
				let Img = Bgra.and_then(icons::to_image);
				let _ = This.update(Cx, |Me, Cx| {
					match Img {
						Some(Img) => {
							Me.entry_icons.insert(Key, Img);
						}
						None => {
							Me.failed.insert(Key);
						}
					}
					Cx.notify();
				});
			});
			self._tasks.push(Task);
		}

	}

	fn live(&self) -> bool {
		self.shown && !self.closing
	}

	fn hover(&mut self, Id: RowId, On: bool, Cx: &mut Context<Self>) {

		let Some(A) = self.active.as_mut() else { return };
		if On {
			A.menu.hover(Some(Id));
		} else if A.menu.highlighted() == Some(Id) {
			A.menu.hover(None);
		} else {
			return;
		}
		Cx.notify();

	}

	fn choose(&mut self, Id: RowId, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		let Some(A) = self.active.as_ref() else { return };
		match Id {
			RowId::Entry(S, E) => {
				if let Some(Entry) = A.sections.get(S).and_then(|X| X.entries.get(E)) {
					let (Jump, Action) = (A.jump.clone(), Entry.action.clone());
					std::thread::spawn(move || {
						if let Err(Failure) = jump_source::run(&Jump, &Action) {
							log::warn!("dock: a jump-list entry failed: {Failure:#}");
						}
					});
				}
			}
			RowId::Fixed(Fixed::Open) => super::actions::middle_click_app(&A.app, super::open_here::wish(A.mon, &A.app, Cx)),
			RowId::Fixed(Fixed::RunAsAdmin) => {
				if let Some(File) = A.app.launch.as_ref().and_then(|L| L.file()).map(|P| P.to_path_buf()) {
					std::thread::spawn(move || {
						if let Err(E) = fw_win::dock::startapps::launch_file_as_admin(&File)
							&& !fw_win::dock::startapps::is_cancelled(&E)
						{
							log::warn!("dock: starting as administrator failed: {E:#}");
						}
					});
				}
			}
			RowId::Fixed(Fixed::OpenLocation) => {
				if let Some(File) = A.app.launch.as_ref().and_then(|L| L.file()).map(|P| P.to_path_buf()) {
					std::thread::spawn(move || super::actions::run_foldwick(super::actions::show_in_folder_args(&location_of(&File))));
				}
			}
			RowId::Fixed(Fixed::Properties) => {
				if let Some(File) = A.app.launch.as_ref().and_then(|L| L.file()).map(|P| P.to_path_buf()) {
					fw_win::sta::run(move |_| {
						if let Err(E) = fw_win::shell::properties(&File) {
							log::warn!("dock: the properties could not be opened: {E:#}");
						}
					});
				}
			}
			RowId::Fixed(Fixed::Pin) => super::own_pins::set_pinned(A.app.clone(), true, Cx),
			RowId::Fixed(Fixed::Unpin) => super::own_pins::set_pinned(A.app.clone(), false, Cx),
			RowId::Fixed(Fixed::PinHere) => {
				let Dock = host::monitor_name_on(A.mon, Cx);
				if A.mon.is_home() || Dock.is_some() {
					super::own_pins::pin_to_screen(A.app.clone(), Dock, Cx);
				}
			}
			RowId::Fixed(Fixed::PinEverywhere) => super::own_pins::set_pinned(A.app.clone(), true, Cx),
			RowId::Fixed(Fixed::PinStart) => super::start::pin_dock_app(A.app.clone(), true, Cx),
			RowId::Fixed(Fixed::UnpinStart) => super::start::pin_dock_app(A.app.clone(), false, Cx),
			RowId::Fixed(Fixed::MoveToMonitor(Number)) => {
				if let Some(W) = A.windows.first().copied() {
					std::thread::spawn(move || {
						if fw_win::dock::winmove::move_to_screen(W, Number) {
							fw_win::dock::launch::activate(W.hwnd);
						} else {
							log::info!("dock: the window was not moved to monitor {Number} (it is gone, or Windows refused)");
						}
					});
				} else if let Some(Launch) = A.app.launch.clone() {
					std::thread::spawn(move || {
						use fw_win::dock::winmove;
						let Program = winmove::program_of(&Launch);
						let Known = winmove::known_windows();
						if let Err(E) = fw_win::dock::launch::start(&Launch) {
							log::warn!("dock: starting the app for monitor {Number} failed: {E:#}");
							return;
						}
						let Found = Program.and_then(|P| winmove::wait_for_new_window(&P, &Known, std::time::Duration::from_secs(20)));
						match Found {
							Some(W) if winmove::move_to_screen(W, Number) => fw_win::dock::launch::activate(W.hwnd),
							Some(_) => log::info!("dock: the new window was not moved to monitor {Number} (Windows refused)"),
							None => log::info!("dock: no new window of the started program was seen; it stays where it opened"),
						}
					});
				}
			}
			RowId::Fixed(Fixed::FitToScreen) => {
				if let Some(W) = A.windows.first().copied() {
					std::thread::spawn(move || {
						if fw_win::dock::winmove::fit_to_screen(W) {
							fw_win::dock::launch::activate(W.hwnd);
						}
					});
				}
			}
			RowId::Fixed(Fixed::CloseWindow) => {
				if let Some(W) = A.windows.first() {
					winops::close_window(*W);
				}
			}
			RowId::Fixed(Fixed::CloseAll(_)) => {
				for W in &A.windows {
					winops::close_window(*W);
				}
			}
			RowId::Fixed(Fixed::EndTask) => {
				super::actions::end_task_app(A.windows.clone(), A.app.name.clone());
			}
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
				if let Some(Id) = self.active.as_ref().and_then(|A| A.menu.highlighted()) {
					self.choose(Id, Cx);
				}
				return;
			}
			_ => {}
		}
		let Some(A) = self.active.as_mut() else { return };
		match Key {
			"down" => A.menu.step(1),
			"up" => A.menu.step(-1),
			"tab" => A.menu.step(if Shift { -1 } else { 1 }),
			"home" => A.menu.home(),
			"end" => A.menu.end(),
			_ => return,
		}
		Cx.notify();

	}

	fn row_content(&self, Id: RowId) -> (Option<Arc<RenderImage>>, Option<L>, SharedString) {

		let Some(A) = self.active.as_ref() else { return (None, None, SharedString::default()) };
		match Id {
			RowId::Entry(S, E) => {
				let Entry = A.sections.get(S).and_then(|X| X.entries.get(E));
				let Own = Entry.and_then(|En| En.icon.as_ref()).map(plan::icon_key);
				let Loaded = Own.as_ref().and_then(|K| self.entry_icons.get(K)).cloned();
				let Failed = Own.as_ref().is_some_and(|K| self.failed.contains(K));
				let icon = match entry_picture(Own.is_some(), Loaded.is_some(), Failed) {
					EntryPicture::Own => Loaded,
					EntryPicture::App => A.icon.clone(),
					EntryPicture::Waiting => None,
				};
				(icon, None, Entry.map(|En| En.title.clone()).unwrap_or_default().into())
			}
			RowId::Fixed(F) => {
				let (Glyph, Label) = fixed_label(F, A.display_name.as_deref().unwrap_or(&A.app.name));
				if F == Fixed::Open { (A.icon.clone(), Some(L::Play), Label.into()) } else { (None, Glyph, Label.into()) }
			}
		}

	}

	fn render_row(&self, Id: RowId, Hot: bool, Pal: Palette, Cx: &mut Context<Self>) -> AnyElement {

		let (Hover, Text) = (Pal.hover_fill().hsla(), Pal.text().hsla());
		let (Image, Glyph, Label) = self.row_content(Id);
		let NameRow = Id == RowId::Fixed(Fixed::Open);
		let Lead: AnyElement = match (Image, Glyph) {
			(Some(Img), _) => gpui::img(Img).size(px(18.)).into_any_element(),
			(None, Some(G)) => Icon::new(G).size(icon::MD).text_color(Text).into_any_element(),
			(None, None) => div().size(px(16.)).into_any_element(),
		};
		h_flex()
			.id(match Id {
				RowId::Entry(S, E) => ElementId::from(("menu-entry", S * 1000 + E)),
				RowId::Fixed(_) => ElementId::from(SharedString::from(format!("menu-fixed-{Id:?}"))),
			})
			.h(px(model::ROW_H))
			.flex_shrink_0()
			.px(px(10.))
			.gap(px(10.))
			.items_center()
			.rounded(px(8.))
			.cursor_pointer()
			.text_size(px(13.))
			.when(NameRow, |D| D.font_weight(FontWeight::SEMIBOLD))
			.when(Hot, move |D| D.bg(Hover))
			.child(div().size(px(18.)).flex_shrink_0().flex().items_center().justify_center().child(Lead))
			.child(div().flex_1().min_w_0().truncate().child(Label))
			.on_hover(Cx.listener(move |This, On: &bool, _, Cx| This.hover(Id, *On, Cx)))
			.on_click(Cx.listener(move |This, _, _, Cx| This.choose(Id, Cx)))
			.into_any_element()

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntryPicture {
	Own,
	App,
	Waiting,
}

fn entry_picture(Declared: bool, Loaded: bool, Failed: bool) -> EntryPicture {
	match (Declared, Loaded, Failed) {
		(false, _, _) | (true, false, true) => EntryPicture::App,
		(true, true, _) => EntryPicture::Own,
		(true, false, false) => EntryPicture::Waiting,
	}
}

pub(super) fn fixed_label(F: Fixed, AppName: &str) -> (Option<L>, String) {
	match F {
		Fixed::Open if AppName.trim().is_empty() => (Some(L::Play), t!("Uygulamayı başlat").to_string()),
		Fixed::Open => (Some(L::Play), AppName.to_string()),
		Fixed::RunAsAdmin => (Some(L::ShieldCheck), t!("Yönetici olarak çalıştır").to_string()),
		Fixed::OpenLocation => (Some(L::FolderOpen), t!("Dosya konumunu aç").to_string()),
		Fixed::Properties => (Some(L::Wrench), t!("Özellikler").to_string()),
		Fixed::MoveToMonitor(N) => (Some(L::Monitor), format!("{}: {N}", t!("Monitörde aç"))),
		Fixed::FitToScreen => (Some(L::Maximize2), t!("Ekrana sığdır").to_string()),
		Fixed::Pin => (Some(L::Pin), t!("Dock'a sabitle").to_string()),
		Fixed::Unpin => (Some(L::PinOff), t!("Dock'tan kaldır").to_string()),
		Fixed::PinHere => (Some(L::Pin), t!("Yalnızca bu ekrana sabitle").to_string()),
		Fixed::PinEverywhere => (Some(L::Pin), t!("Her ekrana sabitle").to_string()),
		Fixed::PinStart => (Some(L::Pin), t!("Başlat'a sabitle").to_string()),
		Fixed::UnpinStart => (Some(L::PinOff), t!("Başlat'tan kaldır").to_string()),
		Fixed::CloseWindow => (Some(L::X), t!("Pencereyi kapat").to_string()),
		Fixed::CloseAll(N) => (Some(L::X), format!("{} ({N})", t!("Tüm pencereleri kapat"))),
		Fixed::EndTask => (Some(L::CircleSlash), t!("Görevi sonlandır").to_string()),
	}
}

impl Render for MenuView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown || self.active.is_none() {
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
		let (Items, Hi, Titles): (Vec<Item>, Option<RowId>, Vec<SharedString>) = match self.active.as_ref() {
			Some(A) => (A.menu.items(), A.menu.highlighted(), A.sections.iter().map(|S| S.title.clone().unwrap_or_default().into()).collect()),
			None => (Vec::new(), None, Vec::new()),
		};
		let Secondary = Pal.text_secondary().hsla();
		let Line = Pal.separator().hsla();
		let mut Column = v_flex().size_full().p(px(model::PAD)).opacity(Frame.opacity).mt(px(Frame.drop_px));
		for item in Items {
			Column = Column.child(match item {
				Item::Row(Id) => self.render_row(Id, Hi == Some(Id), Pal, Cx),
				Item::Header(S) => div()
					.h(px(model::HEADER_H))
					.flex_shrink_0()
					.px(px(10.))
					.flex()
					.items_end()
					.pb(px(3.))
					.text_xs()
					.text_color(Secondary)
					.child(Titles.get(S).cloned().unwrap_or_default())
					.into_any_element(),
				Item::Separator => div()
					.h(px(model::SEPARATOR_H))
					.flex_shrink_0()
					.flex()
					.items_center()
					.px(px(6.))
					.child(div().h(px(1.)).w_full().bg(Line))
					.into_any_element(),
			});
		}
		div()
			.id("app-menu")
			.relative()
			.size_full()
			.bg(Fill)
			.text_color(Pal.text().hsla())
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

fn location_of(File: &std::path::Path) -> std::path::PathBuf {

	let IsLink = File.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk"));
	let Target = IsLink.then(|| fw_win::shortcut::resolve(File).ok()).flatten().map(|S| S.target).filter(|T| !T.as_os_str().is_empty() && T.exists());
	Target.unwrap_or_else(|| File.to_path_buf())

}

#[cfg(test)]
mod tests {
	use super::{Basis, EntryPicture, Fixed, basis_changed, entry_picture, fixed_label};
	use fw_win::dock::layout::Rect;

	#[test]
	fn a_line_wears_its_own_icon_the_apps_when_it_has_none_or_it_cannot_be_drawn_and_nothing_while_it_loads() {

		assert_eq!(entry_picture(true, true, false), EntryPicture::Own);
		assert_eq!(entry_picture(true, false, false), EntryPicture::Waiting);
		assert_eq!(entry_picture(true, false, true), EntryPicture::App, "the reader gave nothing");
		assert_eq!(entry_picture(false, false, false), EntryPicture::App, "a task of a packaged app names no icon");
		assert_eq!(entry_picture(true, true, true), EntryPicture::Own, "a picture that arrived after a first failure is used");

	}

	#[test]
	fn the_menu_is_on_by_default_and_a_file_from_before_it_reads_as_on() {

		assert!(crate::settings::Settings::default().dock_app_menu);
		assert!(crate::settings::Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap().dock_app_menu);
		let Off = crate::settings::Settings { dock_app_menu: false, ..Default::default() };
		let Back = crate::settings::Settings::parse_lenient_pub(&toml::to_string_pretty(&Off).unwrap()).unwrap();
		assert!(!Back.dock_app_menu);
		assert!(crate::settings::Settings::parse_lenient_pub("dock_app_menu = 3\n").unwrap().dock_app_menu, "a wrong value falls back to the default");

	}

	#[test]
	fn no_row_is_hidden_by_default_nor_by_a_file_from_before_the_list() {

		use crate::settings::Settings;
		assert!(Settings::default().dock_app_menu_hidden.is_empty());
		assert!(Settings::parse_lenient_pub("dock_app_menu = true\n").unwrap().dock_app_menu_hidden.is_empty());
		let some = Settings { dock_app_menu_hidden: vec!["admin".into(), "fit".into()], ..Default::default() };
		let Back = Settings::parse_lenient_pub(&toml::to_string_pretty(&some).unwrap()).unwrap();
		assert_eq!(Back.dock_app_menu_hidden, ["admin", "fit"]);
		assert!(Settings::parse_lenient_pub("dock_app_menu_hidden = 3\n").unwrap().dock_app_menu_hidden.is_empty(), "a wrong value falls back to the default");

	}

	#[test]
	fn the_fixed_rows_read_in_turkish_and_the_count_is_in_brackets() {

		assert_eq!(fixed_label(Fixed::Pin, "x").1, "Dock'a sabitle");
		assert_eq!(fixed_label(Fixed::Unpin, "x").1, "Dock'tan kaldır");
		assert_eq!(fixed_label(Fixed::PinHere, "x").1, "Yalnızca bu ekrana sabitle");
		assert_eq!(fixed_label(Fixed::PinEverywhere, "x").1, "Her ekrana sabitle");
		assert_eq!(fixed_label(Fixed::CloseWindow, "x").1, "Pencereyi kapat");
		assert_eq!(fixed_label(Fixed::CloseAll(3), "x").1, "Tüm pencereleri kapat (3)");
		assert_eq!(fixed_label(Fixed::EndTask, "x").1, "Görevi sonlandır");

	}

	#[test]
	fn the_name_row_is_the_apps_name_or_a_plain_word_when_it_has_none() {

		assert_eq!(fixed_label(Fixed::Open, "Notepad").1, "Notepad");
		assert_eq!(fixed_label(Fixed::Open, "  ").1, "Uygulamayı başlat");

	}

	#[test]
	fn an_open_menu_is_left_behind_only_when_what_it_was_placed_from_changed() {

		let B = Basis { scale: 1.0, work: Rect::new(0, 0, 2560, 1392), glass_top: 1334 };
		assert!(!basis_changed(&B, Some(B)));
		assert!(basis_changed(&B, Some(Basis { glass_top: 1300, ..B })));
		assert!(basis_changed(&B, Some(Basis { scale: 1.25, ..B })));
		assert!(basis_changed(&B, Some(Basis { work: Rect::new(0, 0, 1920, 1032), ..B })));
		assert!(basis_changed(&B, None), "the dock has no layout any more");

	}
}

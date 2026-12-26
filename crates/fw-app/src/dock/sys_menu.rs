use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::layout::{DockEdge, Rect};
use fw_win::dock::panel::{self as geo, CloseCause};
use fw_win::dock::power::{self, Action as PowerAction, Menu as PowerMenu, Step as PowerStep};
use fw_win::dock::startpage::room_above;

use super::backdrop::IslandGlass;
use super::host::{self, Kind, MonId};
use super::popup_win;
use super::start::{power_icon, power_label};
use crate::glass_watch::{self, PopupGlass};
use crate::t;
use crate::theme;

const ROW_H: f32 = 32.0;
const PAD: f32 = 6.0;
const WATCH_EVERY: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
	Uri(&'static str),
	Open(&'static str),
	Terminal,
	TerminalAdmin,
	TaskManager,
	OwnSettings,
	Files,
	Power,
}

#[derive(Clone, Copy, Debug)]
pub struct Row {
	pub label: &'static str,
	pub icon: L,
	pub act: Act,
	pub group: u8,
}

fn terminal_home() -> PathBuf {
	dirs::home_dir().unwrap_or_else(|| PathBuf::from(r"C:\"))
}

pub fn rows() -> Vec<Row> {

	let R = |Label, icon, act, Group| Row { label: Label, icon, act, group: Group };
	vec![
		R(t!("Yüklü uygulamalar"), L::AppWindow, Act::Uri("ms-settings:appsfeatures"), 0),
		R(t!("Güç seçenekleri"), L::Zap, Act::Uri("ms-settings:powersleep"), 0),
		R(t!("Sistem"), L::Monitor, Act::Uri("ms-settings:about"), 0),
		R(t!("Aygıt Yöneticisi"), L::Cpu, Act::Open("devmgmt.msc"), 0),
		R(t!("Ağ bağlantıları"), L::Network, Act::Open("ncpa.cpl"), 0),
		R(t!("Disk Yönetimi"), L::HardDrive, Act::Open("diskmgmt.msc"), 0),
		R(t!("Bilgisayar Yönetimi"), L::Server, Act::Open("compmgmt.msc"), 0),
		R(t!("Olay Görüntüleyicisi"), L::ScrollText, Act::Open("eventvwr.msc"), 0),
		R(t!("Hizmetler"), L::Cog, Act::Open("services.msc"), 0),
		R(t!("Terminal"), L::Terminal, Act::Terminal, 1),
		R(t!("Terminal (Yönetici)"), L::ShieldCheck, Act::TerminalAdmin, 1),
		R(t!("Görev Yöneticisi"), L::Activity, Act::TaskManager, 1),
		R(t!("Denetim Masası"), L::SlidersHorizontal, Act::Open("control.exe"), 1),
		R(t!("Windows Ayarları"), L::Settings, Act::Uri("ms-settings:"), 1),
		R(t!("foldwick ayarları"), L::Settings2, Act::OwnSettings, 1),
		R(t!("Dosya yöneticisi"), L::Folder, Act::Files, 2),
		R(t!("Çalıştır"), L::Play, Act::Open("shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"), 2),
		R(t!("Güç"), L::Power, Act::Power, 3),
	]

}

fn letter_act(Key: &str) -> Option<Act> {
	Some(match Key {
		"f" => Act::Uri("ms-settings:appsfeatures"),
		"o" => Act::Uri("ms-settings:powersleep"),
		"y" => Act::Uri("ms-settings:about"),
		"m" => Act::Open("devmgmt.msc"),
		"w" => Act::Open("ncpa.cpl"),
		"k" => Act::Open("diskmgmt.msc"),
		"g" => Act::Open("compmgmt.msc"),
		"v" => Act::Open("eventvwr.msc"),
		"i" => Act::Terminal,
		"a" => Act::TerminalAdmin,
		"t" => Act::TaskManager,
		"n" => Act::Uri("ms-settings:"),
		"e" => Act::Files,
		"r" => Act::Open("shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"),
		"u" => Act::Power,
		_ => return None,
	})
}

fn letter_power(Key: &str) -> Option<PowerAction> {
	Some(match Key {
		"i" => PowerAction::SignOut,
		"s" => PowerAction::Sleep,
		"h" => PowerAction::Hibernate,
		"u" => PowerAction::Shutdown,
		"r" => PowerAction::Restart,
		_ => return None,
	})
}

pub fn height(Rows: &[Row], RowH: f32) -> f32 {

	let Groups = Rows.windows(2).filter(|W| W[0].group != W[1].group).count();
	Rows.len() as f32 * RowH + Groups as f32 * SEPARATOR_H + 2.0 * PAD

}

pub const SEPARATOR_H: f32 = 9.0;

fn step_index(Now: usize, By: i32, Count: usize) -> usize {

	if Count == 0 {
		return 0;
	}
	(Now as i32 + By).rem_euclid(Count as i32) as usize

}

fn scroll_child_index(Rows: &[Row], RowIx: usize) -> usize {

	let Seps = Rows[..=RowIx.min(Rows.len().saturating_sub(1))]
		.windows(2)
		.filter(|W| W[0].group != W[1].group)
		.count();
	RowIx + Seps

}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Basis {
	scale: f32,
	work: Rect,
	glass: Rect,
	edge: DockEdge,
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
	basis: Option<Basis>,
	mon: Option<MonId>,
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
			V.on_hidden(Cx);
			Window.remove_window();
		});
	}

}

pub fn open(Mon: MonId, Glass: Rc<RefCell<IslandGlass>>, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		Cx.update(|Cx| open_now(Mon, Glass, Cx));
	})
	.detach();
}

fn basis_of(Mon: MonId, Cx: &App) -> Option<Basis> {

	let (Scale, Work) = host::monitor_work(Cx)?;
	let Glass = host::visible_glass_rect_on(Mon, Kind::Left, Cx)?;
	Some(Basis { scale: Scale, work: Work, glass: Glass, edge: host::dock_edge(Cx) })

}

fn room_of(Basis: Basis) -> f32 {
	match Basis.edge {
		DockEdge::Bottom => room_above(Basis.glass.top, Basis.work.top, Basis.scale, geo::GAP),
		DockEdge::Right => Basis.work.height() as f32 / Basis.scale.max(0.01),
	}
}

fn place_rect(Basis: Basis, Size: (f32, f32)) -> Rect {
	geo::place_on_edge(Basis.glass, Size, Basis.scale, geo::Side::Left, Basis.work, Basis.edge)
}

fn on_window_close(Cx: &mut App) {
	close(CloseCause::WindowClose, Cx);
}

fn open_now(Mon: MonId, Glass: Rc<RefCell<IslandGlass>>, Cx: &mut App) {

	if host::is_fullscreen(Cx) {
		return;
	}
	let Front = fw_win::dock::foreground_root();
	let PreviousCandidate = if super::panel::is_panel_window(Front, Cx) {
		super::panel::previous_window(Cx).unwrap_or(0)
	} else if host::is_island_window(Front, Cx) {
		0
	} else {
		Front
	};
	super::panel::close(CloseCause::Chosen, Cx);
	super::island_menu::close(CloseCause::ForegroundLost, Cx);
	super::app_menu::close(CloseCause::ForegroundLost, Cx);

	host::set_active(Mon, Cx);
	let Some(Basis) = basis_of(Mon, Cx) else { return };
	let Made = Cx.try_global::<MenuHost>().and_then(|H| H.made.as_ref().map(|M| (M.handle, M.hwnd)));
	let (Handle, Hwnd) = match Made {
		Some(M) => M,
		None => {
			let Some((_, _, Near)) = popup_win::anchor_basis(Cx) else { return };
			let Display = Cx.primary_display().map(|D| D.id());
			let Isl = Glass.clone();
			let Some(Handle) = popup_win::open_hidden((236.0f32, 300.0), Display, Near, Basis.scale, on_window_close, move |Window, Cx| MenuView::new(Isl, Window, Cx), Cx) else {
				log::warn!("dock: cannot make the Start menu's pop-up window");
				return;
			};
			let Some(Hwnd) = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).ok().filter(|H| *H != 0) else { return };
			host_g(Cx).made = Some(Made { handle: Handle, hwnd: Hwnd, window: Handle.window_id() });
			(Handle, Hwnd)
		}
	};
	let Dark = Glass.borrow().dark();
	let Serial = {
		let WasOpen = Cx.try_global::<MenuHost>().is_some_and(|H| H.open);
		let P = host_g(Cx);
		P.serial += 1;
		if !WasOpen && P.made.as_ref().is_none_or(|M| M.hwnd != PreviousCandidate) {
			P.previous = PreviousCandidate;
		}
		P.open = true;
		P.opened_at = Some(Instant::now());
		P.been_front = false;
		P.mouse_was_down = geo::any_button_down();
		P.basis = Some(Basis);
		P.mon = Some(Mon);
		P.serial
	};
	let Room = room_of(Basis);
	let MaxW = (Basis.work.width() as f32 / Basis.scale.max(0.01) - 16.0).max(236.0f32);
	let Size = Handle
		.update(Cx, |V, Window, Cx| {
			V.on_open(Glass.clone(), Cx);
			V.desired_size(Room, MaxW, Window)
		})
		.unwrap_or((236.0f32, 300.0));
	let rect = place_rect(Basis, Size);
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

fn reposition_to(Size: (f32, f32), Cx: &mut App) {

	let Some(H) = Cx.try_global::<MenuHost>() else { return };
	let (Some(Made), true, Some(Basis)) = (H.made.as_ref(), H.open, H.basis) else { return };
	let Hwnd = Made.hwnd;
	let rect = place_rect(Basis, Size);
	if Cx.global::<MenuHost>().rect == rect {
		return;
	}
	Cx.global_mut::<MenuHost>().rect = rect;
	Cx.spawn(async move |_| {
		geo::show_at(Hwnd, rect);
	})
	.detach();

}

fn watch_once(Serial: u64, Cx: &mut App) -> bool {

	let Some(H) = Cx.try_global::<MenuHost>() else { return false };
	let (Some(Made), true) = (H.made.as_ref(), H.open && H.serial == Serial) else { return false };
	let Hwnd = Made.hwnd;
	let (rect, OpenedAt, BeenFront, WasDown, Then, Mon) = (H.rect, H.opened_at, H.been_front, H.mouse_was_down, H.basis, H.mon);
	if host::is_fullscreen(Cx) {
		close(CloseCause::FullScreen, Cx);
		return false;
	}
	if Then.is_some() && Mon.and_then(|M| basis_of(M, Cx)) != Then {
		close(CloseCause::LayoutChanged, Cx);
		return false;
	}
	let Fg = fw_win::dock::foreground_root();
	let Front = Fg == Hwnd;
	let Down = geo::any_button_down();
	let Outside = geo::cursor().is_some_and(|c| geo::outside_click(WasDown, Down, c, rect, Rect::default()));
	{
		let H = Cx.global_mut::<MenuHost>();
		H.been_front |= Front;
		H.mouse_was_down = Down;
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
	let _ = Handle.update(Cx, |V, _, Cx| V.on_close(Cx));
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
			let _ = Handle.update(Cx, |V, _, Cx| V.on_hidden(Cx));
		});
		if Restore && let Some(Target) = geo::restore_to(Previous, Fg, Hwnd, geo::exists(Previous)) {
			geo::give_back(Target);
		}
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
	scroll: ScrollHandle,
	rows: Vec<Row>,
	hot: usize,
	power: PowerMenu,
	power_items: Vec<PowerAction>,
	power_hi: usize,
	power_since: Option<Instant>,
	confirm_yes: bool,
	_grace: Option<Task<()>>,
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
			scroll: ScrollHandle::new(),
			rows: rows(),
			hot: 0,
			power: PowerMenu::Closed,
			power_items: Vec::new(),
			power_hi: 0,
			power_since: None,
			confirm_yes: false,
			_grace: None,
		}
	}

	fn on_open(&mut self, Island: Rc<RefCell<IslandGlass>>, Cx: &mut Context<Self>) {

		self.island = Island;
		self.rows = rows();
		self.hot = 0;
		self.power = PowerMenu::Closed;
		self.power_items.clear();
		self.power_hi = 0;
		self.power_since = None;
		self.confirm_yes = false;
		self._grace = None;
		self.shown = true;
		self.closing = false;
		self.anim = Some((Instant::now(), true));
		self.scroll.scroll_to_item(0);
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
		self._grace = None;
		Cx.notify();

	}

	fn on_hidden(&mut self, Cx: &mut Context<Self>) {

		self.shown = false;
		self.closing = false;
		self.anim = None;
		self.popup = None;
		self._watch = None;
		self.power = PowerMenu::Closed;
		self.power_since = None;
		self._grace = None;
		Cx.notify();

	}

	fn live(&self) -> bool {
		self.shown && !self.closing
	}

	fn fit_w(Labels: &[&str], AtLeast: f32, MaxW: f32, Window: &Window) -> f32 {

		let mut Style = Window.text_style();
		Style.font_size = px(13.).into();
		let RowPx = px(13.);
		let Widest = Labels
			.iter()
			.map(|L| f32::from(Window.text_system().layout_line(*L, RowPx, &[Style.to_run(L.len())], None).width))
			.fold(0.0f32, f32::max);
		(Widest + 2.0 * PAD + 2.0 * 10.0 + 18.0 + 10.0 + 4.0).max(AtLeast).min(MaxW.max(AtLeast))

	}

	fn desired_size(&self, Room: f32, MaxW: f32, Window: &Window) -> (f32, f32) {
		match self.power {
			PowerMenu::Closed => {
				let Labels: Vec<&str> = self.rows.iter().map(|R| R.label).collect();
				let W = Self::fit_w(&Labels, 236.0f32, MaxW, Window);
				let H = (height(&self.rows, ROW_H) + 3.0f32).min(Room.max(ROW_H * 3.0));
				(W, H)
			}
			PowerMenu::Open => {
				let mut Labels = vec![t!("Geri")];
				Labels.extend(self.power_items.iter().map(|&A| power_label(A)));
				let W = Self::fit_w(&Labels, 236.0f32, MaxW, Window);
				let H = ((1 + self.power_items.len()) as f32 * ROW_H + SEPARATOR_H + 2.0 * PAD + 3.0f32).min(Room.max(ROW_H * 3.0));
				(W, H)
			}
			PowerMenu::Confirming(action) => {
				let W = Self::fit_w(&[power_label(action), t!("Emin misiniz?")], 260.0f32, MaxW, Window);
				(W, 132.0f32.min(Room.max(132.0f32)))
			}
		}
	}

	fn set_power(&mut self, Menu: PowerMenu, Window: &Window, Cx: &mut Context<Self>) {

		let Before = self.power;
		self.power = Menu;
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
		if let Some(Basis) = Cx.try_global::<MenuHost>().and_then(|H| H.basis) {
			let Room = room_of(Basis);
			let MaxW = (Basis.work.width() as f32 / Basis.scale.max(0.01) - 16.0).max(236.0f32);
			let Size = self.desired_size(Room, MaxW, Window);
			Cx.defer(move |Cx| reposition_to(Size, Cx));
		}
		Cx.notify();

	}

	fn yes_counts(&self) -> bool {
		self.power_since.is_some_and(|T| power::yes_counts(T.elapsed().as_millis() as u64))
	}

	fn open_in_shell(Path: PathBuf) {

		fw_win::look::win::allow_any_foreground();
		std::thread::spawn(move || {
			super::panel_parts::open_now("dock: a system tool could not be opened", move || fw_win::openrules::open(&Path));
		});

	}

	fn finish_chosen(&mut self, Cx: &mut Context<Self>) {

		self.closing = true;
		Cx.defer(|Cx| close(CloseCause::Chosen, Cx));
		Cx.notify();

	}

	fn choose_main(&mut self, act: Act, Window: &Window, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		match act {
			Act::Uri(Uri) => {
				super::panel_parts::open_uri(Uri);
				self.finish_chosen(Cx);
			}
			Act::Open(File) => {
				Self::open_in_shell(PathBuf::from(File));
				self.finish_chosen(Cx);
			}
			Act::Terminal => {
				fw_win::look::win::allow_any_foreground();
				crate::ctx_menu::open_terminal(terminal_home());
				self.finish_chosen(Cx);
			}
			Act::TerminalAdmin => {
				fw_win::look::win::allow_any_foreground();
				crate::ctx_menu::open_terminal_admin(terminal_home());
				self.finish_chosen(Cx);
			}
			Act::TaskManager => {
				if crate::settings::other_task_manager() {
					Cx.spawn(async move |_, Cx| {
						Cx.background_executor().timer(Duration::from_millis(u64::from(geo::ANIM_MS) + 60)).await;
						super::actions::open_task_manager();
					}).detach();
				} else {
					super::actions::open_task_manager();
				}
				self.finish_chosen(Cx);
			}
			Act::OwnSettings => {
				fw_win::look::win::allow_any_foreground();
				super::actions::run_foldwick(super::actions::settings_args());
				self.finish_chosen(Cx);
			}
			Act::Files => {
				fw_win::look::win::allow_any_foreground();
				super::actions::run_foldwick(Vec::new());
				self.finish_chosen(Cx);
			}
			Act::Power => {
				self.power_items = power::items(power::hibernate_offered(), power::switch_user_offered());
				self.power_hi = 1;
				self.set_power(PowerMenu::Open, Window, Cx);
			}
		}

	}

	fn choose_power(&mut self, action: PowerAction, Window: &Window, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		let (Menu, Step) = self.power.choose(action, super::skip_power_confirmation(Cx));
		self.set_power(Menu, Window, Cx);
		self.run_power(Step, Cx);

	}

	fn answer_power(&mut self, Yes: bool, Window: &Window, Cx: &mut Context<Self>) {

		if !self.live() || (Yes && !self.yes_counts()) {
			return;
		}
		let (Menu, Step) = self.power.answer(Yes);
		self.set_power(Menu, Window, Cx);
		self.run_power(Step, Cx);

	}

	fn run_power(&mut self, Step: PowerStep, Cx: &mut Context<Self>) {
		if let PowerStep::Run(action) = Step {
			fw_win::look::win::allow_any_foreground();
			Cx.background_spawn(async move {
				if let Err(E) = power::perform(action) {
					log::warn!("dock: power action failed: {E:#}");
				}
			})
			.detach();
			self.finish_chosen(Cx);
		}
	}

	fn letter(&mut self, Key: &str, Window: &Window, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		match self.power {
			PowerMenu::Closed => {
				if let Some(act) = letter_act(Key).filter(|A| self.rows.iter().any(|R| R.act == *A)) {
					self.choose_main(act, Window, Cx);
				}
			}
			PowerMenu::Open => {
				if let Some(action) = letter_power(Key).filter(|A| self.power_items.contains(A)) {
					self.choose_power(action, Window, Cx);
				}
			}
			PowerMenu::Confirming(_) => {}
		}

	}

	fn key(&mut self, Key: &str, Shift: bool, Window: &Window, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		match self.power {
			PowerMenu::Closed => {
				let N = self.rows.len();
				match Key {
					"escape" => {
						self.closing = true;
						Cx.defer(|Cx| close(CloseCause::Escape, Cx));
						Cx.notify();
					}
					"enter" | "space" => {
						if let Some(Row) = self.rows.get(self.hot) {
							self.choose_main(Row.act, Window, Cx);
						}
					}
					"down" => {
						self.hot = step_index(self.hot, 1, N);
						self.scroll.scroll_to_item(scroll_child_index(&self.rows, self.hot));
						Cx.notify();
					}
					"up" => {
						self.hot = step_index(self.hot, -1, N);
						self.scroll.scroll_to_item(scroll_child_index(&self.rows, self.hot));
						Cx.notify();
					}
					"tab" => {
						self.hot = step_index(self.hot, if Shift { -1 } else { 1 }, N);
						self.scroll.scroll_to_item(scroll_child_index(&self.rows, self.hot));
						Cx.notify();
					}
					"home" => {
						self.hot = 0;
						self.scroll.scroll_to_item(0);
						Cx.notify();
					}
					"end" => {
						self.hot = N.saturating_sub(1);
						self.scroll.scroll_to_item(scroll_child_index(&self.rows, self.hot));
						Cx.notify();
					}
					_ => {}
				}
			}
			PowerMenu::Open => {
				let Total = 1 + self.power_items.len();
				match Key {
					"escape" | "left" | "backspace" => self.set_power(PowerMenu::Closed, Window, Cx),
					"down" => {
						self.power_hi = step_index(self.power_hi, 1, Total);
						Cx.notify();
					}
					"up" => {
						self.power_hi = step_index(self.power_hi, -1, Total);
						Cx.notify();
					}
					"tab" => {
						self.power_hi = step_index(self.power_hi, if Shift { -1 } else { 1 }, Total);
						Cx.notify();
					}
					"home" => {
						self.power_hi = 0;
						Cx.notify();
					}
					"end" => {
						self.power_hi = Total - 1;
						Cx.notify();
					}
					"enter" | "space" => {
						if self.power_hi == 0 {
							self.set_power(PowerMenu::Closed, Window, Cx);
						} else if let Some(&action) = self.power_items.get(self.power_hi - 1) {
							self.choose_power(action, Window, Cx);
						}
					}
					_ => {}
				}
			}
			PowerMenu::Confirming(_) => match Key {
				"escape" => self.set_power(PowerMenu::Open, Window, Cx),
				"left" | "right" | "up" | "down" | "tab" => {
					self.confirm_yes = !self.confirm_yes;
					Cx.notify();
				}
				"enter" | "space" => self.answer_power(self.confirm_yes, Window, Cx),
				_ => {}
			},
		}

	}
}

impl Render for MenuView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown {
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
		let (Hover, Pressed, Text, Line) = (Pal.hover_fill().hsla(), Pal.pressed_fill().hsla(), Pal.text().hsla(), Pal.separator().hsla());
		let Field = Pal.field_fill().hsla();

		let Body: AnyElement = match self.power {
			PowerMenu::Closed => {
				let mut Col = v_flex().id("sys-menu-list").w_full().flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll);
				for (I, Row) in self.rows.iter().enumerate() {
					if I > 0 && self.rows[I - 1].group != Row.group {
						Col = Col.child(div().h(px(SEPARATOR_H)).flex_shrink_0().flex().items_center().px(px(6.)).child(div().h(px(1.)).w_full().bg(Line)));
					}
					let act = Row.act;
					Col = Col.child(
						h_flex()
							.id(("sys", I))
							.h(px(ROW_H))
							.flex_shrink_0()
							.px(px(10.))
							.gap(px(10.))
							.items_center()
							.rounded(px(8.))
							.cursor_pointer()
							.when(self.hot == I, move |D| D.bg(Hover))
							.child(div().size(px(18.)).flex_shrink_0().flex().items_center().justify_center().child(Icon::new(Row.icon).size(icon::MD).text_color(Text)))
							.child(div().flex_1().min_w_0().truncate().child(Row.label))
							.on_hover(Cx.listener(move |This, On: &bool, _, Cx| {
								if *On && This.hot != I {
									This.hot = I;
									Cx.notify();
								}
							}))
							.on_click(Cx.listener(move |This, _, Window, Cx| This.choose_main(act, Window, Cx))),
					);
				}
				v_flex().size_full().p(px(PAD)).opacity(Frame.opacity).mt(px(Frame.drop_px)).child(Col).into_any_element()
			}
			PowerMenu::Open => {
				let mut Col = v_flex().id("sys-power-list").w_full().flex_1().min_h_0().overflow_y_scroll();
				Col = Col.child(
					h_flex()
						.id("sys-power-back")
						.h(px(ROW_H))
						.flex_shrink_0()
						.px(px(10.))
						.gap(px(10.))
						.items_center()
						.rounded(px(8.))
						.cursor_pointer()
						.when(self.power_hi == 0, move |D| D.bg(Hover))
						.child(div().size(px(18.)).flex_shrink_0().flex().items_center().justify_center().child(Icon::new(L::ArrowLeft).size(icon::MD).text_color(Text)))
						.child(div().flex_1().min_w_0().truncate().child(t!("Geri")))
						.on_hover(Cx.listener(|This, On: &bool, _, Cx| {
							if *On && This.power_hi != 0 {
								This.power_hi = 0;
								Cx.notify();
							}
						}))
						.on_click(Cx.listener(|This, _, Window, Cx| This.set_power(PowerMenu::Closed, Window, Cx))),
				);
				Col = Col.child(div().h(px(SEPARATOR_H)).flex_shrink_0().flex().items_center().px(px(6.)).child(div().h(px(1.)).w_full().bg(Line)));
				for (I, &action) in self.power_items.iter().enumerate() {
					let HiIx = I + 1;
					Col = Col.child(
						h_flex()
							.id(("sys-power", I))
							.h(px(ROW_H))
							.flex_shrink_0()
							.px(px(10.))
							.gap(px(10.))
							.items_center()
							.rounded(px(8.))
							.cursor_pointer()
							.when(self.power_hi == HiIx, move |D| D.bg(Hover))
							.child(div().size(px(18.)).flex_shrink_0().flex().items_center().justify_center().child(Icon::new(power_icon(action)).size(icon::MD).text_color(Text)))
							.child(div().flex_1().min_w_0().truncate().child(power_label(action)))
							.on_hover(Cx.listener(move |This, On: &bool, _, Cx| {
								if *On && This.power_hi != HiIx {
									This.power_hi = HiIx;
									Cx.notify();
								}
							}))
							.on_click(Cx.listener(move |This, _, Window, Cx| This.choose_power(action, Window, Cx))),
					);
				}
				v_flex().size_full().p(px(PAD)).opacity(Frame.opacity).mt(px(Frame.drop_px)).child(Col).into_any_element()
			}
			PowerMenu::Confirming(action) => {
				let Counts = self.yes_counts();
				let YesOn = self.confirm_yes;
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
						.on_click(Cx.listener(move |This, _, Window, Cx| This.answer_power(Yes, Window, Cx)))
				};
				let NoButton = Answer("sys-power-no", t!("Hayır"), false, !YesOn, false, Cx);
				let YesButton = Answer("sys-power-yes", t!("Evet"), true, YesOn, !Counts, Cx);
				v_flex()
					.size_full()
					.p(px(14.))
					.gap_2()
					.justify_center()
					.opacity(Frame.opacity)
					.mt(px(Frame.drop_px))
					.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(power_label(action)))
					.child(div().text_sm().child(t!("Emin misiniz?")))
					.child(h_flex().gap_2().mt(px(4.)).child(NoButton).child(YesButton))
					.into_any_element()
			}
		};

		div()
			.id("sys-menu")
			.relative()
			.size_full()
			.bg(Fill)
			.text_color(Text)
			.text_size(px(13.))
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| {
				let Key = Ev.keystroke.key.as_str();
				if matches!(Key, "escape" | "enter" | "space" | "down" | "up" | "left" | "right" | "backspace" | "tab" | "home" | "end") {
					Cx.stop_propagation();
					This.key(Key, Ev.keystroke.modifiers.shift, Window, Cx);
				} else if !Ev.keystroke.modifiers.control && !Ev.keystroke.modifiers.alt && !Ev.keystroke.modifiers.platform {
					Cx.stop_propagation();
					This.letter(Key, Window, Cx);
				}
			}))
			.child(Body)
			.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::{Act, PAD, SEPARATOR_H, height, letter_act, letter_power, rows, scroll_child_index, step_index};
	use fw_win::dock::power::Action as PowerAction;

	#[test]
	fn windows_access_keys_reach_their_rows_and_u_u_shuts_down() {

		let Acts: Vec<Act> = rows().iter().map(|R| R.act).collect();
		let Letters = "fymwkgvianteru";
		for K in Letters.chars() {
			let act = letter_act(&K.to_string()).unwrap_or_else(|| panic!("{K} has no row"));
			assert!(Acts.contains(&act), "{K}: {act:?} is not in the menu");
		}
		let All: Vec<Act> = Letters.chars().filter_map(|K| letter_act(&K.to_string())).collect();
		for (I, A) in All.iter().enumerate() {
			assert!(!All[..I].contains(A), "{A:?} twice");
		}
		assert_eq!(letter_act("u"), Some(Act::Power));
		assert_eq!(letter_power("u"), Some(PowerAction::Shutdown));
		assert_eq!(letter_power("r"), Some(PowerAction::Restart));
		assert_eq!(letter_act("x"), None);

	}

	#[test]
	fn the_menu_has_windows_own_tools_and_ours_in_groups_and_no_row_twice() {

		let rows = rows();
		let Acts: Vec<Act> = rows.iter().map(|R| R.act).collect();
		for Want in [Act::Open("devmgmt.msc"), Act::Open("diskmgmt.msc"), Act::Open("compmgmt.msc"), Act::Open("eventvwr.msc"), Act::Open("ncpa.cpl"), Act::Uri("ms-settings:appsfeatures"), Act::Uri("ms-settings:"), Act::TaskManager, Act::Terminal, Act::TerminalAdmin, Act::OwnSettings, Act::Files, Act::Power] {
			assert!(Acts.contains(&Want), "{Want:?}");
		}
		for (I, A) in Acts.iter().enumerate() {
			assert!(!Acts[..I].contains(A), "{A:?} twice");
		}
		assert!(rows.windows(2).all(|w| w[0].group <= w[1].group));
		assert_eq!(rows.last().map(|R| (R.act, R.group)), Some((Act::Power, 3)));
		assert_eq!(rows.iter().filter(|R| R.group == 3).count(), 1);
		assert!(rows.iter().all(|R| !R.label.is_empty()));

	}

	#[test]
	fn the_height_counts_the_rows_the_groups_and_the_padding() {

		let rows = rows();
		assert_eq!(height(&rows, 34.0), rows.len() as f32 * 34.0 + 3.0 * SEPARATOR_H + 2.0 * PAD);
		assert_eq!(height(&rows[..2], 34.0), 2.0 * 34.0 + 2.0 * PAD);

	}

	#[test]
	fn step_and_scroll_index_wrap_and_account_for_separators() {

		let rows = rows();
		assert_eq!(step_index(0, -1, rows.len()), rows.len() - 1);
		assert_eq!(step_index(rows.len() - 1, 1, rows.len()), 0);
		assert_eq!(scroll_child_index(&rows, 0), 0);
		assert_eq!(scroll_child_index(&rows, 9), 10);
		assert_eq!(scroll_child_index(&rows, rows.len() - 1), rows.len() - 1 + 3);

	}
}

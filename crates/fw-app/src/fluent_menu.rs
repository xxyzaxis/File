#[cfg(target_os = "linux")]
use crate::gpui_platform_windows;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fw_ui::scrollbar::{Scrollbar, ScrollbarMode};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::look::Popup;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::glass_watch::{self, PopupGlass};
use crate::liquid::{self, Glide, Metrics};
use crate::theme::{self, Palette};

pub type Run = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub enum MenuIcon {
	None,
	Lucide(L),
	Tinted(L, Hsla),
	Image(Arc<RenderImage>),
	Mask(Arc<fw_win::ctxmenu::ShellIcon>),
	Dot(Hsla),
}

#[derive(Clone)]
pub enum Sub {
	Items(Rc<Vec<Item>>),
	Pending { key: &'static str, fallback: Option<Rc<Vec<Item>>> },
}

#[derive(Clone)]
pub struct Side {
	pub icon: L,
	pub tip: SharedString,
	pub keys: Option<SharedString>,
	pub magic: bool,
	pub run: Run,
}

#[derive(Clone)]
pub enum Item {
	Action {
		label: SharedString,
		icon: MenuIcon,
		hint: Option<SharedString>,
		mnemonic: Option<char>,
		enabled: bool,
		checked: bool,
		run: Run,
		side: Option<Side>,
	},
	Sub {
		hint: Option<SharedString>,
		mnemonic: Option<char>,
		label: SharedString,
		icon: MenuIcon,
		items: Sub,
		click: Option<Run>,
	},
	Separator,
	Pair {
		left: Half,
		right: Half,
	},
}

#[derive(Clone)]
pub struct Half {
	pub label: SharedString,
	pub icon: L,
	pub run: Run,
}

impl Half {
	pub fn new(Label: impl Into<SharedString>, icon: L, Run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
		Half { label: Label.into(), icon, run: Rc::new(Run) }
	}
}

impl Item {
	pub fn action(Label: impl Into<SharedString>, icon: MenuIcon, Run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
		Item::Action { label: Label.into(), icon, hint: None, mnemonic: None, enabled: true, checked: false, run: Rc::new(Run), side: None }
	}
	pub fn side(mut self, icon: L, Tip: impl Into<SharedString>, Magic: bool, Run: impl Fn(&mut Window, &mut App) + 'static) -> Self {

		if let Item::Action { side: Side, .. } = &mut self {
			*Side = Some(Side { icon, tip: Tip.into(), keys: None, magic: Magic, run: Rc::new(Run) });
		}
		self

	}

	pub fn side_keys(mut self, Keys: impl Into<SharedString>) -> Self {

		if let Item::Action { side: Some(s), .. } = &mut self {
			s.keys = Some(Keys.into());
		}
		self

	}
	pub fn sub(Label: impl Into<SharedString>, icon: MenuIcon, Items: Vec<Item>) -> Self {
		Item::Sub { hint: None, mnemonic: None, label: Label.into(), icon, items: Sub::Items(Rc::new(Items)), click: None }
	}
	pub fn sub_click(Label: impl Into<SharedString>, icon: MenuIcon, Items: Vec<Item>, Run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
		Item::Sub { hint: None, mnemonic: None, label: Label.into(), icon, items: Sub::Items(Rc::new(Items)), click: Some(Rc::new(Run)) }
	}
	pub fn hint(mut self, H: impl Into<SharedString>) -> Self {

		if let Item::Action { hint: Hint, .. } = &mut self {
			*Hint = Some(H.into());
		}
		self

	}
	pub fn mnemonic(mut self, Key: Option<char>) -> Self {

		match &mut self {
			Item::Action { mnemonic: Mnemonic, .. } | Item::Sub { mnemonic: Mnemonic, .. } => *Mnemonic = Key,
			Item::Separator | Item::Pair { .. } => {}
		}
		self

	}
	pub(crate) fn mnemonic_char(&self) -> Option<char> {
		match self {
			Item::Action { enabled: true, mnemonic: Mnemonic, .. } | Item::Sub { mnemonic: Mnemonic, .. } => *Mnemonic,
			_ => None,
		}
	}
	pub fn enabled(mut self, On: bool) -> Self {

		if let Item::Action { enabled: Enabled, .. } = &mut self {
			*Enabled = On;
		}
		self

	}
	pub fn checked(mut self, On: bool) -> Self {

		if let Item::Action { checked: Checked, .. } = &mut self {
			*Checked = On;
		}
		self

	}
	fn height(&self, M: &Metrics) -> f32 {
		match self {
			Item::Separator => M.sep_h,
			_ => M.row_h,
		}
	}
	fn selectable(&self) -> bool {
		match self {
			Item::Separator => false,
			Item::Action { enabled: Enabled, .. } => *Enabled,
			Item::Sub { .. } => true,
			Item::Pair { .. } => true,
		}
	}
}

pub struct Quick {
	pub icon: L,
	pub tip: SharedString,
	pub enabled: bool,
	pub run: Run,
	pub key: Option<char>,
}

impl Quick {
	pub fn new(icon: L, Tip: impl Into<SharedString>, Enabled: bool, Run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
		Self { icon, tip: Tip.into(), enabled: Enabled, run: Rc::new(Run), key: None }
	}

	pub fn key(mut self, Key: char) -> Self {

		self.key = Some(Key);
		self

	}
}

fn split_tip(Tip: &str) -> (String, Option<String>) {
	match Tip.split_once("  (") {
		Some((Name, Key)) if Key.ends_with(')') => (Name.to_string(), Some(Key.trim_end_matches(')').to_string())),
		_ => (Tip.to_string(), None),
	}
}

fn quick_into_rows(menu: Menu) -> Menu {

	if menu.quick.is_empty() {
		return menu;
	}
	let mut Items: Vec<Item> = menu
		.quick
		.into_iter()
		.map(|Q| {
			let (Name, Key) = split_tip(&Q.tip);
			let Run = Q.run.clone();
			let Row = Item::action(Name, MenuIcon::Lucide(Q.icon), move |W, Cx| Run(W, Cx)).enabled(Q.enabled).mnemonic(Q.key);
			match Key {
				Some(K) => Row.hint(K),
				None => Row,
			}
		})
		.collect();
	if !menu.items.is_empty() {
		Items.push(Item::Separator);
	}
	Items.extend(menu.items);
	Menu { quick: Vec::new(), items: Items }

}

#[derive(Default)]
pub struct Menu {
	pub quick: Vec<Quick>,
	pub items: Vec<Item>,
}

pub enum Pending {
	Ready(Rc<Vec<Item>>),
	Failed,
}

const PENDING_WAIT: Duration = Duration::from_secs(5);

fn pending_expired(Since: Option<Instant>, Now: Instant) -> bool {
	Since.is_some_and(|t| Now.saturating_duration_since(t) > PENDING_WAIT)
}

fn menu_w() -> f32 {
	sized(if crate::settings::compact_menus() { 280. } else { 300. })
}
fn quick_row_h() -> f32 {
	sized(if crate::settings::compact_menus() { 36. } else { 44. })
}
fn quick_sep_bottom(M: &Metrics) -> f32 {
	((M.sep_h - 1.) / 2.).max(0.)
}
fn quick_h(M: &Metrics) -> f32 {
	quick_row_h() + 1. + quick_sep_bottom(M)
}
fn sized(V: f32) -> f32 {
	(V * crate::settings::text_scale()).round()
}
fn icon_size() -> Pixels {
	px(sized(16.))
}
fn compact_text() -> Pixels {
	px(12. * crate::settings::text_scale())
}

const HOVER_DELAY: Duration = Duration::from_millis(220);

pub struct MenuView {
	pub(crate) back_on_left: bool,
	quick: Vec<Quick>,
	root: Rc<Vec<Item>>,
	root_gen: u64,
	pos: Point<Pixels>,
	open: Vec<usize>,
	hl: Option<(usize, usize)>,
	pending: std::collections::HashMap<&'static str, Pending>,
	pending_since: std::collections::HashMap<&'static str, Instant>,
	held: std::collections::HashMap<&'static str, Item>,
	hover_gen: u64,
	focus: FocusHandle,
	popup: Option<PopupState>,
	surface: Popup,
	dark: bool,
	explorer_context: bool,
	windows_icons: bool,
	original_icons: bool,
	min_w: f32,
	glides: RefCell<BTreeMap<Vec<usize>, Glide>>,
	scrolls: RefCell<Vec<ScrollHandle>>,
	fits: RefCell<Vec<bool>>,
}

struct PopupState {
	anchor: Point<Pixels>,
	area: Bounds<Pixels>,
	display: Option<DisplayId>,
	wins: Wins,
}

#[derive(Clone, PartialEq)]
struct LevelKey {
	root_gen: u64,
	path: Vec<usize>,
	bounds: Bounds<Pixels>,
}

type Wins = Rc<std::cell::RefCell<Vec<(AnyWindowHandle, LevelKey)>>>;

const ORPHAN_LOOK: Duration = Duration::from_millis(120);

#[derive(Clone)]
struct HostState {
	main: AnyWindowHandle,
	view: Entity<MenuView>,
	restore: Option<FocusHandle>,
	popup: bool,
	passive: bool,
	wins: Wins,
	on_dismiss: Rc<RefCell<Option<Box<dyn FnOnce(&mut App)>>>>,
}

struct Host(Option<HostState>);
impl Global for Host {}

fn host(Cx: &App) -> Option<HostState> {
	Cx.try_global::<Host>().and_then(|H| H.0.clone())
}

pub fn show(menu: Menu, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut App) -> Entity<MenuView> {
	show_ex(menu, Pos, None, false, false, None, 0., false, Window, Cx)
}

pub fn show_context(menu: Menu, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut App) -> Entity<MenuView> {

	let ExplorerContext = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
	show_ex(menu, Pos, None, ExplorerContext, false, None, 0., false, Window, Cx)

}

pub fn show_context_holding(menu: Menu, Pos: Point<Pixels>, Hold: &'static str, Window: &mut Window, Cx: &mut App) -> Entity<MenuView> {

	let ExplorerContext = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
	show_ex(menu, Pos, None, ExplorerContext, false, Some(Hold), 0., false, Window, Cx)

}

pub fn show_context_original_icons(menu: Menu, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut App) -> Entity<MenuView> {

	let ExplorerContext = Cx.global::<crate::settings::Settings>().windows_file_explorer_theme;
	show_ex(menu, Pos, None, ExplorerContext, true, None, 0., false, Window, Cx)

}

#[cfg(windows)]
pub fn show_on_desktop(menu: Menu, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut App) -> Entity<MenuView> {

	use crate::dock::look;
	let Glass = desktop_glass(crate::settings::glass_available(), look::plain(), look::popup_no_glass());
	show_ex(menu, Pos, Some(Glass), false, false, None, 0., false, Window, Cx)

}

#[cfg(windows)]
fn desktop_glass(Available: bool, Plain: bool, PopupNoGlass: bool) -> bool {
	Available && !Plain && !PopupNoGlass
}

#[cfg(windows)]
pub fn show_on_glass(menu: Menu, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut App) -> Entity<MenuView> {
	show_ex(menu, Pos, Some(crate::settings::glass_available()), false, false, None, 0., false, Window, Cx)
}

#[cfg(windows)]
pub fn show_on_glass_passive(menu: Menu, Pos: Point<Pixels>, Window: &mut Window, Cx: &mut App) -> Entity<MenuView> {
	show_ex(menu, Pos, Some(crate::settings::glass_available()), false, false, None, 0., true, Window, Cx)
}

pub fn show_wide(menu: Menu, Pos: Point<Pixels>, Width: f32, Window: &mut Window, Cx: &mut App) -> Entity<MenuView> {
	show_ex(menu, Pos, None, false, false, None, Width, false, Window, Cx)
}

#[allow(clippy::too_many_arguments)]
fn show_ex(
	menu: Menu,
	Pos: Point<Pixels>,
	AutoLiquid: Option<bool>,
	ExplorerContext: bool,
	OriginalIcons: bool,
	Hold: Option<&'static str>,
	MinW: f32,
	Passive: bool,
	Window: &mut Window,
	Cx: &mut App,
) -> Entity<MenuView> {

	if host(Cx).is_some() {
		close(Window, Cx);
	}
	let Palette = Palette::for_window(Window);
	let Surface = theme::popup(Cx, AutoLiquid.unwrap_or(Palette.liquid), ExplorerContext);
	let Restore = Window.focused(Cx);
	let Main = Window.window_handle();
	let menu = if Cx.global::<crate::settings::Settings>().menu.quick_as_rows { quick_into_rows(menu) } else { menu };
	let View = Cx.new(|Cx| MenuView {
		back_on_left: false,
		quick: menu.quick,
		root: Rc::new(without_stray_separators(menu.items)),
		root_gen: 0,
		pos: Pos,
		open: Vec::new(),
		hl: None,
		pending: Default::default(),
		pending_since: Default::default(),
		held: Default::default(),
		hover_gen: 0,
		focus: Cx.focus_handle(),
		popup: None,
		surface: Surface,
		dark: Palette.dark,
		explorer_context: ExplorerContext,
		windows_icons: ExplorerContext || Cx.global::<crate::settings::Settings>().menu_windows_icons,
		original_icons: OriginalIcons,
		min_w: MinW,
		glides: RefCell::new(BTreeMap::new()),
		scrolls: RefCell::new(Vec::new()),
		fits: RefCell::new(Vec::new()),
	});
	if let Some(Key) = Hold {
		View.update(Cx, |M, _| M.hold_back(Key));
	}
	if !Cx.global::<crate::settings::Settings>().menu_side_buttons {
		View.update(Cx, |M, _| M.root = Rc::new(expand_sides((*M.root).clone())));
	}

	if !in_window_menus() {
		let Anchor = Window.bounds().origin + Pos;
		let Area = Window.display(Cx).map(|D| D.bounds()).unwrap_or_else(|| Window.bounds());
		let Display = crate::theme::popup_display(Window, Cx);
		let Wins: Wins = Default::default();
		View.update(Cx, |M, _| M.popup = Some(PopupState { anchor: Anchor, area: Area, display: Display, wins: Wins.clone() }));
		Cx.set_global(Host(Some(HostState { main: Main, view: View.clone(), restore: Restore.clone(), popup: true, passive: Passive, wins: Wins, on_dismiss: Default::default() })));
		gpui_platform_windows::KEEP_ACTIVE_LOOK.store(true, std::sync::atomic::Ordering::Relaxed);
		if sync_popups(&View, Cx) {
			Cx.observe(&View, |View, Cx| {
				if host(Cx).is_some_and(|H| H.view == View) {
					sync_popups(&View, Cx);
				}
			})
			.detach();
			watch_orphan(View.clone(), Cx);
			return View;
		}
		log::warn!("menu: popup window failed, drawing in-window");
		gpui_platform_windows::KEEP_ACTIVE_LOOK.store(false, std::sync::atomic::Ordering::Relaxed);
		View.update(Cx, |M, _| M.popup = None);
	}
	Cx.set_global(Host(Some(HostState { main: Main, view: View.clone(), restore: Restore, popup: false, passive: Passive, wins: Default::default(), on_dismiss: Default::default() })));
	if !Passive {
		Window.focus(&View.read(Cx).focus.clone(), Cx);
	}
	Window.refresh();
	View

}

pub fn in_window_menus() -> bool {
	cfg!(target_os = "linux") || std::env::var_os("FW_INWINDOW_MENU").is_some()
}

pub fn is_open(Cx: &App) -> bool {
	host(Cx).is_some()
}

pub fn is_showing(View: &Entity<MenuView>, Cx: &App) -> bool {
	host(Cx).is_some_and(|H| H.view == *View)
}

pub fn is_open_for(Window: WindowId, Cx: &App) -> bool {
	host(Cx).is_some_and(|H| H.main.window_id() == Window)
}

pub fn on_dismiss_for(Window: WindowId, F: impl FnOnce(&mut App) + 'static, Cx: &mut App) {
	if let Some(H) = host(Cx).filter(|H| H.main.window_id() == Window) {
		*H.on_dismiss.borrow_mut() = Some(Box::new(F));
	}
}

pub fn highlight(View: &Entity<MenuView>, Ix: usize, Cx: &mut App) {
	View.update(Cx, |M, Cx| {
		if Ix < M.root.len() {
			M.hl = Some((0, Ix));
			Cx.notify();
		}
	});
}

pub fn current(Window: &Window, Cx: &App) -> Option<Entity<MenuView>> {

	let H = host(Cx)?;
	(!H.popup && H.main == Window.window_handle()).then_some(H.view)

}

#[cfg(windows)]
fn screen_rect(W: AnyWindowHandle, Cx: &mut App) -> Option<fw_win::dock::layout::Rect> {

	let Hwnd = W.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).ok()?;
	let mut R = windows::Win32::Foundation::RECT::default();
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(windows::Win32::Foundation::HWND(Hwnd as *mut _), &mut R).ok()? };
	Some(fw_win::dock::layout::Rect { left: R.left, top: R.top, right: R.right, bottom: R.bottom })

}

#[cfg(not(windows))]
fn screen_rect(_w: AnyWindowHandle, _cx: &mut App) -> Option<fw_win::dock::layout::Rect> {
	None
}

#[cfg(windows)]
fn front_is_ours() -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
	unsafe {
		let Fg = GetForegroundWindow();
		if Fg.0.is_null() {
			return true;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Fg, Some(&mut Pid));
		Pid == windows::Win32::System::Threading::GetCurrentProcessId()
	}

}

pub(crate) fn capture_in_front() -> bool {

	let Fg = fw_win::dock::foreground_root();
	Fg != 0 && fw_win::dock::fullscreen::is_capture_overlay(Fg)

}

pub(crate) fn observe_lost<T: 'static>(Window: &mut Window, Cx: &mut Context<T>, Lost: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static) -> Subscription {

	let Lost = Rc::new(Lost);
	Cx.observe_window_activation(Window, move |This, Window, Cx| {
		if Window.is_window_active() {
			return;
		}
		if fw_win::dock::foreground_root() != 0 && !capture_in_front() {
			Lost(This, Window, Cx);
			return;
		}
		let Lost = Lost.clone();
		Cx.spawn_in(Window, async move |This, Cx| {
			loop {
				Cx.background_executor().timer(ORPHAN_LOOK).await;
				if This.upgrade().is_none() {
					return;
				}
				if capture_in_front() {
					continue;
				}
				let _ = This.update_in(Cx, |This, Window, Cx| {
					if !Window.is_window_active() {
						Lost(This, Window, Cx);
					}
				});
				return;
			}
		})
		.detach();
	})

}

#[cfg(not(windows))]
fn front_is_ours() -> bool {
	true
}

fn menu_put_away(Passive: bool, Outside: bool, FrontIsOurs: bool, OpenMs: u64) -> bool {
	if Passive {
		Outside
	} else {
		fw_win::dock::panel::menu_orphaned(Outside, FrontIsOurs, OpenMs)
	}
}

fn watch_orphan(View: Entity<MenuView>, Cx: &mut App) {

	use fw_win::dock::panel as geo;
	let opened = Instant::now();
	Cx.spawn(async move |Cx| {
		let mut WasDown = geo::any_button_down();
		loop {
			Cx.background_executor().timer(ORPHAN_LOOK).await;
			let GoOn = Cx.update(|Cx| {
				let Some(H) = host(Cx).filter(|H| H.view == View && H.popup) else { return false };
				if crate::snip::active(Cx) {
					WasDown = geo::any_button_down();
					return true;
				}
				let Down = geo::any_button_down();
				let Pressed = Down && !std::mem::replace(&mut WasDown, Down);
				WasDown = Down;
				let Wins: Vec<AnyWindowHandle> = H.wins.borrow().iter().map(|W| W.0).collect();
				let Outside = Pressed
					&& geo::cursor().is_some_and(|c| {
						let Rects: Vec<_> = Wins.iter().filter_map(|W| screen_rect(*W, Cx)).collect();
						Rects.len() == Wins.len() && !Rects.iter().any(|R| R.contains(c.0, c.1))
					});
				if menu_put_away(H.passive, Outside, front_is_ours(), opened.elapsed().as_millis() as u64) && !capture_in_front() {
					log::info!("menu: put away by its watch (it was not the window in front)");
					let _ = H.main.update(Cx, |_, Window, Cx| close_inner(false, Window, Cx));
					return false;
				}
				true
			});
			if !GoOn {
				break;
			}
		}
	})
	.detach();

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AfterClose {
	Restore,
	RefreshMain,
	DismissOwner,
}

fn after_close(RestoreWindow: bool, MainIsActive: bool) -> AfterClose {
	if RestoreWindow {
		AfterClose::Restore
	} else if MainIsActive {
		AfterClose::RefreshMain
	} else {
		AfterClose::DismissOwner
	}
}

pub fn close(Window: &mut Window, Cx: &mut App) {
	close_inner(true, Window, Cx);
}

fn close_inner(RestoreWindow: bool, Window: &mut Window, Cx: &mut App) {

	let Some(H) = host(Cx) else { return };
	Cx.set_global(Host(None));
	if !H.popup {
		if !H.passive {
			if let Some(F) = H.restore {
				Window.focus(&F, Cx);
			}
		}
		Window.refresh();
		return;
	}
	gpui_platform_windows::KEEP_ACTIVE_LOOK.store(false, std::sync::atomic::Ordering::Relaxed);
	let Wins: Vec<AnyWindowHandle> = H.wins.borrow().iter().map(|W| W.0).collect();
	Cx.defer(move |Cx| {
		for W in Wins {
			let _ = W.update(Cx, |_, Window, _| Window.remove_window());
		}
		if host(Cx).is_some() {
			return;
		}
		let Passive = H.passive;
		match after_close(RestoreWindow, Cx.active_window() == Some(H.main)) {
			AfterClose::Restore if !Passive => {
				let Hwnd = H.main
					.update(Cx, |_, Window, Cx| {
						if let Some(F) = &H.restore {
							Window.focus(F, Cx);
						}
						Window.refresh();
						crate::look::window::hwnd_of(Window)
					})
					.unwrap_or(0);
				if Hwnd != 0 {
					Cx.spawn(async move |_| fw_win::window::bring_to_front_quietly(Hwnd)).detach();
				}
			}
			AfterClose::Restore | AfterClose::RefreshMain => {
				let _ = H.main.update(Cx, |_, Window, _| Window.refresh());
			}
			AfterClose::DismissOwner => {
				if let Some(Cb) = H.on_dismiss.borrow_mut().take() {
					Cb(Cx);
				}
			}
		}
	});

}

fn should_reactivate_menu_owner<T: PartialEq>(MenuReopened: bool, Before: &[T], Now: &[T], Passive: bool) -> bool {
	!Passive && !MenuReopened && !Now.iter().any(|Id| !Before.contains(Id))
}

fn run_in_main(Run: Run, Window: &mut Window, Cx: &mut App) {

	let Some(H) = host(Cx) else {
		Run(Window, Cx);
		return;
	};
	if !H.popup {
		close(Window, Cx);
		Run(Window, Cx);
		return;
	}
	let Before: Vec<WindowId> = Cx.windows().into_iter().map(|W| W.window_id()).collect();
	let Passive = H.passive;
	Cx.set_global(Host(None));
	gpui_platform_windows::KEEP_ACTIVE_LOOK.store(false, std::sync::atomic::Ordering::Relaxed);
	let Wins: Vec<AnyWindowHandle> = H.wins.borrow().iter().map(|W| W.0).collect();
	let Main = H.main;
	let Restore = H.restore;
	Cx.defer(move |Cx| {
		for W in Wins {
			let _ = W.update(Cx, |_, Window, _| Window.remove_window());
		}
		let _ = Main.update(Cx, |_, Window, Cx| {
			if !Passive {
				if let Some(F) = &Restore {
					Window.focus(F, Cx);
				}
			}
			Window.refresh();
			Run(Window, Cx);
		});
		Cx.defer(move |Cx| {
			Cx.defer(move |Cx| {
				let Now: Vec<WindowId> = Cx.windows().into_iter().map(|W| W.window_id()).collect();
				if should_reactivate_menu_owner(host(Cx).is_some(), &Before, &Now, Passive) {
					let Hwnd = Main.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).unwrap_or(0);
					if Hwnd != 0 {
						Cx.spawn(async move |_| fw_win::window::bring_to_front_quietly(Hwnd)).detach();
					}
				}
			});
		});
	});

}

fn sync_popups(View: &Entity<MenuView>, Cx: &mut App) -> bool {

	let (Wanted, Have, Dark, Display, Surface) = {
		let M = View.read(Cx);
		let Some(Pp) = &M.popup else { return false };
		let Display = Pp.display;
		let Rects = M.layout(Pp.area, Pp.anchor);
		let Wanted: Vec<LevelKey> = Rects
			.iter()
			.enumerate()
			.map(|(Lv, R)| LevelKey { root_gen: M.root_gen, path: M.open[..Lv].to_vec(), bounds: *R })
			.collect();
		let Have: Vec<(AnyWindowHandle, LevelKey)> = Pp.wins.borrow().clone();
		(Wanted, Have, M.dark, Display, M.surface)
	};
	let Keep = Have.iter().zip(&Wanted).take_while(|(H, W)| H.1 == **W).count();
	let mut Wins: Vec<(AnyWindowHandle, LevelKey)> = Have[..Keep].to_vec();
	let Passive = host(Cx).map(|H| H.passive).unwrap_or(false);
	for (Lv, Key) in Wanted.iter().enumerate().skip(Keep) {
		let Replaces = Lv < Have.len() && Have[Lv].1.root_gen == Key.root_gen && Have[Lv].1.path == Key.path;
		match open_level(View.clone(), Lv, Key.bounds, Lv == 0 && !Passive, Replaces, Dark, Display, Surface, Passive, Cx) {
			Some(H) => Wins.push((H, Key.clone())),
			None if Lv == 0 => return false,
			None => break,
		}
	}
	let Stale: Vec<AnyWindowHandle> = Have[Keep..].iter().map(|H| H.0).collect();
	if let Some(Pp) = &View.read(Cx).popup {
		*Pp.wins.borrow_mut() = Wins;
	}
	if !Stale.is_empty() {
		Cx.defer(move |Cx| {
			for W in Stale {
				let _ = W.update(Cx, |_, Window, _| Window.remove_window());
			}
		});
	}
	true

}

#[allow(clippy::too_many_arguments)]
fn open_level(
	View: Entity<MenuView>,
	Level: usize,
	Bounds: Bounds<Pixels>,
	Focus: bool,
	Replaces: bool,
	Dark: bool,
	Display: Option<DisplayId>,
	Surface: Popup,
	Passive: bool,
	Cx: &mut App,
) -> Option<AnyWindowHandle> {

	let Liquid = Surface.glass();
	let OsCorners = crate::settings::solid_cleartype() && fw_win::osver::build() >= 22000;
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds)),
		display_id: Display,
		titlebar: None,
		focus: Focus,
		show: true,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: Surface.background(!OsCorners),
		inactive_frame_interval: None,
		..Default::default()
	};
	let R = Cx.open_window_sync(Opts, move |W, Cx| {
		let Hwnd = theme::style_popup(W, Cx, Dark, Liquid);
		if Replaces {
			fw_win::window::set_no_transitions(Hwnd);
		}
		if Surface == Popup::Card && OsCorners {
			fw_win::window::set_rounded_no_border(Hwnd);
		}
		if Passive {
			fw_win::window::answer_no_activate(Hwnd);
		}
		crate::glass::keep_out_of_capture(Hwnd);
		if !Focus {
			fw_win::window::look_active(Hwnd);
		}
		Cx.new(|Cx| LevelView::new(View, Level, Surface, Dark, Passive, W, Cx))
	});
	match R {
		Ok(H) => Some(H.into()),
		Err(E) => {
			log::warn!("menu popup: {E:#}");
			None
		}
	}

}

struct LevelView {
	menu: Entity<MenuView>,
	level: usize,
	surface: Popup,
	passive: bool,
	focus: FocusHandle,
	glass: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	_subs: Vec<Subscription>,
}

impl LevelView {
	fn new(
		menu: Entity<MenuView>,
		Level: usize,
		Surface: Popup,
		Dark: bool,
		Passive: bool,
		Window: &mut Window,
		Cx: &mut Context<Self>,
	) -> Self {

		Window.set_rem_size(px(crate::settings::text_rem()));
		let Subs = vec![
			Cx.observe(&menu, |_, _, Cx| Cx.notify()),
			observe_lost(Window, Cx, |This: &mut Self, _, Cx| {
				if This.passive {
					return;
				}
				let menu = This.menu.clone();
				Cx.defer(move |Cx| {
					let Some(h) = host(Cx).filter(|h| h.view == menu) else { return };
					let ours: Vec<AnyWindowHandle> = h.wins.borrow().iter().map(|w| w.0).collect();
					let active = Cx.active_window();
					if active.is_none_or(|a| !ours.contains(&a)) {
						let _ = h.main.update(Cx, |_, Window, Cx| close_inner(false, Window, Cx));
					}
				});
			}),
		];
		let Focus = Cx.focus_handle();
		if Level == 0 && !Passive {
			Window.focus(&Focus, Cx);
		}
		let Glass = Surface.glass().then(|| PopupGlass::start(crate::look::window::hwnd_of(Window), Dark));
		let Watch = Glass.is_some().then(|| glass_watch::watch(Cx, |This: &mut Self| This.glass.as_mut()));
		Self { menu, level: Level, surface: Surface, passive: Passive, focus: Focus, glass: Glass, _watch: Watch, _subs: Subs }

	}
}

impl Render for LevelView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Level = self.level;
		let Vh = f32::from(Window.viewport_size().height);
		let Panel = self.menu.update(Cx, |M, Cx| {
			let Levels = M.levels();
			Levels.get(Level).cloned().map(|Items| M.render_level(Level, &Items, &P, Some(Vh), Cx))
		});
		if self.menu.read(Cx).glide_busy(Level) {
			Window.request_animation_frame();
		}
		self.surface.panel(div(), P.border)
			.size_full()
			.bg(P.popup_fill(self.surface, self.glass.as_ref()))
			.track_focus(&self.focus)
			.font_family(Cx.global::<fw_ui::Theme>().font_family.clone())
			.text_color(P.text)
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| {
				This.menu.update(Cx, |M, Cx| M.on_key(Ev, Window, Cx));
			}))
			.children(Panel)

	}
}

#[derive(Default)]
struct IconCache(std::collections::HashMap<u64, Arc<RenderImage>>);
impl Global for IconCache {}

fn cached_bgra_image(
	Key: u64,
	Width: u32,
	Height: u32,
	MakeBgra: impl FnOnce() -> Vec<u8>,
	Cx: &mut App,
) -> Option<Arc<RenderImage>> {

	if !Cx.has_global::<IconCache>() {
		Cx.set_global(IconCache::default());
	}
	if let Some(Img) = Cx.global::<IconCache>().0.get(&Key) {
		return Some(Img.clone());
	}
	let Buf = image::RgbaImage::from_raw(Width, Height, MakeBgra())?;
	let Img = Arc::new(RenderImage::new(vec![image::Frame::new(Buf)]));
	let Cache = &mut Cx.global_mut::<IconCache>().0;
	if Cache.len() >= 256 {
		let Old: Vec<Arc<RenderImage>> = Cache.drain().map(|(_, V)| V).collect();
		Cx.defer(move |Cx| {
			for Img in Old {
				Cx.drop_image(Img, None);
			}
		});
	}
	Cx.global_mut::<IconCache>().0.insert(Key, Img.clone());
	Some(Img)

}

pub fn shell_icon(icon: &fw_win::ctxmenu::ShellIcon, Cx: &mut App) -> Option<Arc<RenderImage>> {

	use std::hash::{Hash, Hasher};
	let mut H = std::collections::hash_map::DefaultHasher::new();
	(icon.width, icon.height, false).hash(&mut H);
	icon.bgra.hash(&mut H);
	cached_bgra_image(H.finish(), icon.width, icon.height, || icon.bgra.clone(), Cx)

}

pub fn shell_menu_icon(icon: &fw_win::ctxmenu::ShellIcon, Cx: &mut App) -> MenuIcon {
	if icon.monochrome {
		MenuIcon::Mask(Arc::new(icon.clone()))
	} else {
		shell_icon(icon, Cx).map(MenuIcon::Image).unwrap_or(MenuIcon::None)
	}
}

fn tint_monochrome_bgra(MaskBgra: &[u8], Color: Hsla) -> Vec<u8> {

	let c: gpui::Rgba = Color.into();
	let Ch = |V: f32| (V.clamp(0.0, 1.0) * 255.0).round() as u8;
	let (R, G, B, A) = (Ch(c.r), Ch(c.g), Ch(c.b), Ch(c.a));
	let mut Out = Vec::with_capacity(MaskBgra.len());
	for Px in MaskBgra.chunks_exact(4) {
		let Alpha = ((Px[3] as u16 * A as u16 + 127) / 255) as u8;
		if Alpha == 0 {
			Out.extend_from_slice(&[0, 0, 0, 0]);
		} else {
			Out.extend_from_slice(&[B, G, R, Alpha]);
		}
	}
	Out

}

fn shell_mask_image(icon: &fw_win::ctxmenu::ShellIcon, Color: Hsla, Cx: &mut App) -> Option<Arc<RenderImage>> {

	use std::hash::{Hash, Hasher};
	let c: gpui::Rgba = Color.into();
	let Ch = |V: f32| (V.clamp(0.0, 1.0) * 255.0).round() as u8;
	let RgbaKey = (Ch(c.r), Ch(c.g), Ch(c.b), Ch(c.a));
	let mut H = std::collections::hash_map::DefaultHasher::new();
	(icon.width, icon.height, true, RgbaKey).hash(&mut H);
	icon.bgra.hash(&mut H);
	cached_bgra_image(H.finish(), icon.width, icon.height, || tint_monochrome_bgra(&icon.bgra, Color), Cx)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Capsule {
	Row(usize),
	Hidden,
	Gone,
}

fn capsule_target(Hl: Option<(usize, usize)>, Open: &[usize], Lv: usize, Items: &[Item]) -> Capsule {

	let OnLevel = Hl.filter(|&(L, Ix)| L == Lv && Ix < Items.len());
	if let Some((_, Ix)) = OnLevel.filter(|&(_, Ix)| Items[Ix].selectable() && !matches!(Items[Ix], Item::Pair { .. })) {
		return Capsule::Row(Ix);
	}
	if let Some(Ix) = Open.get(Lv).copied().filter(|&Ix| Ix < Items.len()) {
		return Capsule::Row(Ix);
	}
	if OnLevel.is_some() { Capsule::Hidden } else { Capsule::Gone }

}

pub(crate) fn without_stray_separators(Items: Vec<Item>) -> Vec<Item> {

	let mut Out: Vec<Item> = Vec::with_capacity(Items.len());
	for It in Items {
		if matches!(It, Item::Separator) && Out.last().is_none_or(|L| matches!(L, Item::Separator)) {
			continue;
		}
		Out.push(It);
	}
	while matches!(Out.last(), Some(Item::Separator)) {
		Out.pop();
	}
	Out

}

fn level_height(Items: &[Item], quick: bool, M: &Metrics) -> f32 {
	M.pad_y * 2. + if quick { quick_h(M) } else { 0. } + Items.iter().map(|I| I.height(M)).sum::<f32>()
}

fn popup_height(Items: &[Item], quick: bool, M: &Metrics, Opaque: bool) -> f32 {
	level_height(Items, quick, M) + if Opaque { 2. * f32::from(fw_ui::tokens::BORDER) } else { 0. }
}

fn menu_y(Ay: f32, Bottom: f32, Py: f32, H: f32) -> f32 {
	Py.clamp(Ay + 8.0f32, (Bottom - 8.0f32 - H).max(Ay + 8.0f32))
}

fn level_scrolls(Full: f32, Cap: Option<f32>, Fitted: Option<bool>) -> bool {
	Fitted != Some(true) && Cap.is_some_and(|Area| Full > Area + 1.0f32)
}

fn keep_open_before_inlined(Open: &[usize], InlinedAt: Option<usize>) -> bool {
	match (Open.first(), InlinedAt) {
		(Some(&OpenIx), Some(At)) => OpenIx < At,
		_ => false,
	}
}

impl MenuView {
	pub fn set_root(&mut self, Items: Vec<Item>, Cx: &mut Context<Self>) {

		self.root = Rc::new(without_stray_separators(Items));
		self.root_gen += 1;
		self.open.clear();
		self.hl = None;
		self.glides.borrow_mut().clear();
		Cx.notify();

	}

	pub fn inline_pending(&mut self, Key: &'static str, Cx: &mut Context<Self>) {

		let Some(Pending::Ready(Items)) = self.pending.get(Key) else { return };
		let Items = Items.clone();
		let mut At = None;
		let mut Root: Vec<Item> = Vec::with_capacity(self.root.len() + Items.len());
		for (I, It) in self.root.iter().enumerate() {
			match It {
				Item::Sub { items: Sub::Pending { key: K, .. }, .. } if *K == Key => {
					At.get_or_insert(I);
					Root.extend(Items.iter().cloned());
				}
				Other => Root.push(Other.clone()),
			}
		}
		self.root = Rc::new(without_stray_separators(Root));
		self.root_gen += 1;
		if !keep_open_before_inlined(&self.open, At) {
			self.open.clear();
		}
		if let Some((0, Hl)) = self.hl
			&& Hl >= self.root.len()
		{
			self.hl = None;
		}
		self.glides.borrow_mut().clear();
		Cx.notify();

	}

	pub fn hold_back(&mut self, Key: &'static str) {

		let Pos = self.root.iter().position(|It| matches!(It, Item::Sub { items: Sub::Pending { key: k, .. }, .. } if *k == Key));
		if let Some(Ix) = Pos {
			let mut Root: Vec<Item> = self.root.iter().cloned().collect();
			let item = Root.remove(Ix);
			self.root = Rc::new(without_stray_separators(Root));
			self.held.insert(Key, item);
		}

	}

	pub fn set_pending(&mut self, Key: &'static str, P: Pending, Cx: &mut Context<Self>) {

		self.pending_since.remove(Key);
		let empty = matches!(&P, Pending::Ready(v) if v.is_empty());
		if !empty && matches!(P, Pending::Ready(_)) && let Some(item) = self.held.remove(Key) {
			let mut Root: Vec<Item> = self.root.iter().cloned().collect();
			Root.push(Item::Separator);
			Root.push(item);
			self.root = Rc::new(without_stray_separators(Root));
			self.root_gen += 1;
			self.glides.borrow_mut().clear();
		}
		self.pending.insert(Key, P);
		if empty {
			let Pos = self.root.iter().position(|It| matches!(It, Item::Sub { items: Sub::Pending { key: k, fallback: None }, click: None, .. } if *k == Key));
			if let Some(Ix) = Pos {
				let mut Root: Vec<Item> = self.root.iter().cloned().collect();
				Root.remove(Ix);
				self.root = Rc::new(without_stray_separators(Root));
				self.root_gen += 1;
				self.open.clear();
				self.hl = None;
				self.glides.borrow_mut().clear();
			}
		}
		Cx.notify();

	}

	fn sub_items(&self, item: &Item) -> Option<Rc<Vec<Item>>> {
		match item {
			Item::Sub { items: Sub::Items(V), .. } => Some(V.clone()),
			Item::Sub { items: Sub::Pending { key: Key, fallback: Fallback }, .. } => Some(match (self.pending.get(Key), Fallback) {
				(Some(Pending::Ready(V)), _) if !V.is_empty() => V.clone(),
				(Some(Pending::Ready(_) | Pending::Failed), Some(F)) | (None, Some(F)) => F.clone(),
				(Some(Pending::Ready(_)), None) => Rc::new(vec![placeholder(crate::t!("Başka seçenek yok"))]),
				(None, None) => {
					if pending_expired(self.pending_since.get(Key).copied(), Instant::now()) {
						Rc::new(vec![placeholder(crate::t!("Seçenekler yüklenemedi"))])
					} else {
						Rc::new(vec![placeholder(crate::t!("Yükleniyor…"))])
					}
				}
				(Some(Pending::Failed), None) => Rc::new(vec![placeholder(crate::t!("Seçenekler yüklenemedi"))]),
			}),
			_ => None,
		}
	}

	fn note_pending_opened(&mut self, Key: &'static str) {
		if !self.pending.contains_key(Key) {
			self.pending_since.entry(Key).or_insert_with(Instant::now);
		}
	}

	fn wake_at_deadlines(&self, Cx: &mut Context<Self>) {

		let Some(Next) = self.pending_since.values().min().copied() else { return };
		let Wait = (PENDING_WAIT.saturating_sub(Next.elapsed())).max(Duration::from_millis(50));
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Wait).await;
			let _ = This.update(Cx, |_, Cx| Cx.notify());
		})
		.detach();

	}

	fn note_open_levels(&mut self) {

		let Levels = self.levels();
		let mut Lvl = 0usize;
		let mut Items = self.root.clone();
		while let Some(&Ix) = self.open.get(Lvl) {
			let Some(item) = Items.get(Ix).cloned() else { break };
			if let Item::Sub { items: Sub::Pending { key: Key, .. }, .. } = &item {
				self.note_pending_opened(Key);
			}
			let Some(Next) = Levels.get(Lvl + 1).cloned() else { break };
			Items = Next;
			Lvl += 1;
		}

	}

	fn levels(&self) -> Vec<Rc<Vec<Item>>> {

		let mut Out = vec![self.root.clone()];
		for &Ix in &self.open {
			let Some(item) = Out.last().and_then(|L| L.get(Ix)).cloned() else { break };
			match self.sub_items(&item) {
				Some(V) => Out.push(V),
				None => break,
			}
		}
		Out

	}

	fn activate(&mut self, Level: usize, Ix: usize, Window: &mut Window, Cx: &mut Context<Self>) {
		self.activate_as(Level, Ix, false, Window, Cx)
	}

	fn activate_as(&mut self, Level: usize, Ix: usize, OpenSub: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		let Levels = self.levels();
		let Some(item) = Levels.get(Level).and_then(|L| L.get(Ix)).cloned() else { return };
		match item {
			Item::Action { enabled: true, run: Run, .. } => run_in_main(Run, Window, Cx),
			Item::Pair { right: Right, .. } => run_in_main(Right.run, Window, Cx),
			Item::Sub { click: Some(Run), .. } if !OpenSub => run_in_main(Run, Window, Cx),
			Item::Sub { .. } => {
				self.open.truncate(Level);
				self.open.push(Ix);
				self.note_open_levels();
				self.wake_at_deadlines(Cx);
				self.hl = Some((Level + 1, usize::MAX));
				self.skip_to_selectable(1, Cx);
				Cx.notify();
			}
			_ => {}
		}

	}

	fn hover_row(&mut self, Level: usize, Ix: usize, IsSub: bool, Cx: &mut Context<Self>) {

		self.hl = Some((Level, Ix));
		self.hover_gen += 1;
		let Gen = self.hover_gen;
		if IsSub && self.open.len() == Level + 1 && self.open[Level] == Ix {
			Cx.notify();
			return;
		}
		if !IsSub && self.open.len() <= Level {
			Cx.notify();
			return;
		}
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(HOVER_DELAY).await;
			let _ = This.update(Cx, |M, Cx| {
				if M.hover_gen != Gen {
					return;
				}
				M.open.truncate(Level);
				if IsSub {
					M.open.push(Ix);
				}
				M.note_open_levels();
				M.wake_at_deadlines(Cx);
				Cx.notify();
			});
		})
		.detach();
		Cx.notify();

	}

	fn skip_to_selectable(&mut self, Dir: isize, _cx: &mut Context<Self>) {

		let Levels = self.levels();
		let (Lv, Start) = self.hl.unwrap_or((0, usize::MAX));
		let Some(Items) = Levels.get(Lv) else { return };
		let N = Items.len() as isize;
		if N == 0 {
			return;
		}
		let mut I = if Start == usize::MAX { if Dir > 0 { -1 } else { N } } else { Start as isize };
		for _ in 0..N {
			I = (I + Dir).rem_euclid(N);
			if Items[I as usize].selectable() {
				self.hl = Some((Lv, I as usize));
				return;
			}
		}

	}

	fn on_key(&mut self, Ev: &KeyDownEvent, Window: &mut Window, Cx: &mut Context<Self>) {

		let Key = Ev.keystroke.key.as_str();
		match Key {
			"escape" => close(Window, Cx),
			"down" | "up" => {
				if self.hl.is_none() {
					self.hl = Some((self.open.len(), usize::MAX));
				}
				self.skip_to_selectable(if Key == "down" { 1 } else { -1 }, Cx);
				if let Some((Lv, Ix)) = self.hl {
					self.scroll_of(Lv).scroll_to_item(Ix + usize::from(self.surface.glass()));
				}
				Cx.notify();
			}
			"right" => {
				if let Some((Lv, Ix)) = self.hl {
					let IsSub = self.levels().get(Lv).and_then(|L| L.get(Ix)).is_some_and(|I| matches!(I, Item::Sub { .. }));
					if IsSub {
						self.activate_as(Lv, Ix, true, Window, Cx);
					}
				}
			}
			"left" => {
				if let Some((Lv, _)) = self.hl.filter(|(Lv, _)| *Lv > 0) {
					let Parent = self.open[Lv - 1];
					self.open.truncate(Lv - 1);
					self.hl = Some((Lv - 1, Parent));
					Cx.notify();
				} else if self.back_on_left {
					close(Window, Cx);
				}
			}
			"enter" | "space" if Ev.keystroke.modifiers.shift => {
				if let Some((Lv, Ix)) = self.hl {
					let Second = self.levels().get(Lv).and_then(|L| L.get(Ix)).and_then(|I| match I {
						Item::Action { enabled: true, side: Some(s), .. } => Some(s.run.clone()),
						Item::Pair { left: Left, .. } => Some(Left.run.clone()),
						_ => None,
					});
					match Second {
						Some(Run) => run_in_main(Run, Window, Cx),
						None => self.activate(Lv, Ix, Window, Cx),
					}
				}
			}
			"enter" | "space" => {
				if let Some((Lv, Ix)) = self.hl {
					self.activate(Lv, Ix, Window, Cx);
				}
			}
			_ => {
				let M = Ev.keystroke.modifiers;
				let Candidates = mnemonic_candidates(Key, Ev.keystroke.key_char.as_deref(), M.control, M.platform);
				let Levels = self.levels();
				let Lv = Levels.len().saturating_sub(1);
				let Some(Items) = Levels.get(Lv) else { return };
				let Cur = self.hl.filter(|&(L, _)| L == Lv).map(|(_, Ix)| Ix);
				let Hit = Candidates
					.into_iter()
					.flatten()
					.map(|Ch| mnemonic_match(Items, Cur, Ch))
					.find(|R| *R != MnemonicMatch::None)
					.unwrap_or(MnemonicMatch::None);
				if Hit == MnemonicMatch::None && Lv == 0 {
					let quick = Candidates.into_iter().flatten().find_map(|Ch| self.quick.iter().find(|Q| Q.enabled && Q.key == Some(Ch)).map(|Q| Q.run.clone()));
					if let Some(Run) = quick {
						run_in_main(Run, Window, Cx);
						Cx.stop_propagation();
						return;
					}
				}
				match Hit {
					MnemonicMatch::None => return,
					MnemonicMatch::Activate(Ix) => self.activate_as(Lv, Ix, true, Window, Cx),
					MnemonicMatch::Highlight(Ix) => {
						self.hl = Some((Lv, Ix));
						Cx.notify();
					}
				}
			}
		}
		Cx.stop_propagation();

	}

	fn render_quick(&self, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let M = liquid::metrics(self.surface.glass());
		let ExplorerToolbar = self.explorer_context && self.quick.len() >= 4;
		let mut Row = h_flex().h(px(quick_row_h())).px_1().items_center();
		if ExplorerToolbar {
			Row = Row.w_full();
		} else {
			Row = Row.gap_1();
		}
		for (I, Q) in self.quick.iter().enumerate() {
			let Run = Q.run.clone();
			let Tip = Q.tip.clone();
			let icon = Q.icon;
			let Tint = (!self.original_icons && self.windows_icons).then(|| explorer_icon_color(icon, P.dark)).flatten();
			Row = Row.child(
				div()
					.id(("mq", I))
					.when(ExplorerToolbar, |D| D.flex_1())
					.when(!ExplorerToolbar, |D| D.w(px(sized(36.))))
					.h(px(sized(if crate::settings::compact_menus() { 28. } else { 32. })))
					.flex()
					.items_center()
					.justify_center()
					.rounded(px(4.))
					.tooltip(move |_, Cx| menu_tooltip(Tip.clone(), Cx))
					.text_color(if Q.enabled { P.text } else { P.text_tertiary })
					.when(Q.enabled, |D| {
						D.hover(|s| s.bg(P.menu_hover_fill()).text_color(P.menu_hover_ink()))
							.active(|s| s.bg(P.pressed))
							.on_click(Cx.listener(move |_, _, Window, Cx| run_in_main(Run.clone(), Window, Cx)))
					})
					.child(if self.original_icons {
						Icon::new(Q.icon).size(icon_size()).into_any_element()
					} else if self.windows_icons {
						lucide_menu_icon(icon, true, false, Tint)
					} else {
						Icon::new(Q.icon).size(icon_size()).into_any_element()
					}),
			);
			if ExplorerToolbar && I + 1 < self.quick.len() {
				Row = Row.child(div().w(px(1.)).h(px(sized(30.))).bg(P.divider));
			}
		}
		v_flex()
			.child(Row)
			.child(div().h(px(1.)).mx(px(-M.pad_x)).bg(P.divider))
			.child(div().h(px(quick_sep_bottom(&M))))
			.into_any_element()

	}

	fn capsule_row(&self, Lv: usize, Items: &[Item]) -> Capsule {
		capsule_target(self.hl, &self.open, Lv, Items)
	}

	fn capsule_top(&self, Lv: usize, Items: &[Item], M: &Metrics) -> Option<f32> {

		let Key = self.open.get(..Lv).unwrap_or(&self.open).to_vec();
		let Ix = match self.capsule_row(Lv, Items) {
			Capsule::Row(Ix) => Ix,
			Capsule::Hidden => return None,
			Capsule::Gone => {
				self.glides.borrow_mut().remove(&Key);
				return None;
			}
		};
		let RowTop: f32 = Items[..Ix].iter().map(|I| I.height(M)).sum();
		let To = liquid::highlight_top(RowTop, M);
		let mut All = self.glides.borrow_mut();
		let G = All.entry(Key).or_insert_with(|| Glide::at(To));
		Some(G.aim(To, Instant::now(), crate::settings::animations()))

	}

	fn glide_busy(&self, Lv: usize) -> bool {

		if !self.surface.glass() {
			return false;
		}
		let Key = self.open.get(..Lv).unwrap_or(&self.open).to_vec();
		self.glides.borrow().get(&Key).is_some_and(|G| G.running(Instant::now(), crate::settings::animations()))

	}

	fn any_glide_busy(&self) -> bool {
		(0..=self.open.len()).any(|Lv| self.glide_busy(Lv))
	}

	fn render_row(&self, Level: usize, Ix: usize, item: &Item, Column: bool, SideCol: bool, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let Highlighted = self.hl == Some((Level, Ix)) || self.open.get(Level) == Some(&Ix);
		let M = liquid::metrics(self.surface.glass());
		let mut Lit = *P;
		Lit.text = P.menu_hover_ink();
		let Ink = if Highlighted { &Lit } else { P };
		match item {
			Item::Separator => div()
				.h(px(M.sep_h))
				.flex_shrink_0()
				.flex()
				.items_center()
				.child(div().h(px(1.)).flex_1().mx(px(M.sep_inset)).bg(P.divider))
				.into_any_element(),
			Item::Action { label: Label, icon, hint: Hint, enabled: Enabled, checked: Checked, side: Side, .. } => {
				let Enabled = *Enabled;
				let Side = SideCol.then(|| Side.as_ref().filter(|_| Enabled).map(|s| side_button(Level, Ix, s, P, Cx)));
				let Content = if self.surface.glass() {
					row_content(
						Label.clone(),
						icon.clone(),
						Hint.clone(),
						false,
						Enabled,
						liquid::tick_slot(Column, *Checked),
						Side,
						Ink,
						self.windows_icons,
						self.original_icons,
						Cx,
					)
				} else {
					row_content(
						Label.clone(),
						if *Checked { MenuIcon::Lucide(L::Check) } else { icon.clone() },
						Hint.clone(),
						false,
						Enabled,
						liquid::TickSlot::None,
						Side,
						Ink,
						self.windows_icons,
						self.original_icons,
						Cx,
					)
				};
				div()
					.id(("mr", Level * 1000 + Ix))
					.h(px(M.row_h))
					.flex_shrink_0()
					.when(!self.surface.glass(), |D| D.rounded(px(4.)).when(Highlighted && Enabled, |D| D.bg(P.menu_hover_fill())).when(Enabled, |D| D.active(|s| s.bg(P.pressed))))
					.on_hover(Cx.listener(move |M, On: &bool, _, Cx| {
						if *On {
							M.hover_row(Level, Ix, false, Cx)
						}
					}))
					.when(Enabled, |D| D.on_click(Cx.listener(move |M, _, Window, Cx| M.activate(Level, Ix, Window, Cx))))
					.child(Content)
					.into_any_element()
			}
			Item::Pair { left: Left, right: Right } => {
				let Half = |K: usize, H: &Half, Cx: &mut Context<Self>| {
					let Run = H.run.clone();
					h_flex()
						.id(("mr-half", (Level * 1000 + Ix) * 2 + K))
						.flex_1()
						.min_w_0()
						.h(px(if M.hl_h > 0.0 { M.hl_h } else { M.row_h - 4.0 }))
						.px_2()
						.map(|D| if crate::settings::compact_menus() { D.gap_2() } else { D.gap_3() })
						.items_center()
						.rounded(px(if self.surface.glass() { M.hl_h / 2.0 } else { 4.0 }))
						.hover(|D| D.bg(P.menu_hover_fill()).text_color(P.menu_hover_ink()))
						.active(|D| D.bg(P.pressed))
						.map(|D| if crate::settings::compact_menus() { D.text_size(compact_text()) } else { D.text_sm() })
						.text_color(P.text)
						.child(div().w(icon_size()).flex_shrink_0().flex().items_center().justify_center().child(lucide_menu_icon(H.icon, self.windows_icons, self.original_icons, None)))
						.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(H.label.clone()))
						.on_click(Cx.listener(move |_, _, Window, Cx| run_in_main(Run.clone(), Window, Cx)))
				};
				let (L, R) = (Half(0, Left, Cx), Half(1, Right, Cx));
				h_flex()
					.id(("mr", Level * 1000 + Ix))
					.h(px(M.row_h))
					.flex_shrink_0()
					.px_1()
					.gap_1()
					.items_center()
					.on_hover(Cx.listener(move |M, On: &bool, _, Cx| {
						if *On {
							M.hover_row(Level, Ix, false, Cx)
						}
					}))
					.when((SideCol && !crate::settings::compact_menus()) || Column, |D| {
						D.child(div().w(px(if crate::settings::compact_menus() { liquid::TICK_COL - 6. } else { liquid::TICK_COL - 6. + crate::settings::text_rem() / 2. })).flex_shrink_0())
					})
					.child(L)
					.child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(P.divider))
					.child(R)
					.into_any_element()
			}
			Item::Sub { label: Label, icon, hint: Hint, .. } => div()
				.id(("mr", Level * 1000 + Ix))
				.h(px(M.row_h))
				.flex_shrink_0()
				.when(!self.surface.glass(), |D| D.rounded(px(4.)).when(Highlighted, |D| D.bg(P.menu_hover_fill())))
				.on_hover(Cx.listener(move |M, On: &bool, _, Cx| {
					if *On {
						M.hover_row(Level, Ix, true, Cx)
					}
				}))
				.on_click(Cx.listener(move |M, _, Window, Cx| M.activate(Level, Ix, Window, Cx)))
				.child(row_content(
					Label.clone(),
					icon.clone(),
					Hint.clone(),
					true,
					true,
					liquid::tick_slot(Column, false),
					SideCol.then_some(None),
					Ink,
					self.windows_icons,
					self.original_icons,
					Cx,
				))
				.into_any_element(),
		}

	}
}

fn explorer_icon_color(icon: L, Dark: bool) -> Option<Hsla> {

	let Color = match icon {
		L::Scissors | L::Copy | L::ClipboardCopy | L::ClipboardPaste | L::Share2 | L::Link | L::CirclePlus | L::SquareArrowOutUpRight
		| L::TextCursorInput | L::PencilLine => {
			if Dark { 0x60CDFF } else { 0x0067C0 }
		}
		L::Folder | L::FolderOpen | L::FolderDown | L::FolderInput | L::FolderOutput | L::FolderTree => {
			if Dark { 0xF0C75E } else { 0xE2B53A }
		}
		L::Trash | L::Wrench | L::Info | L::FileText => {
			if Dark { 0xC5C6C8 } else { 0x626262 }
		}
		_ => return None,
	};
	Some(rgb(Color).into())

}

fn placeholder(Text: &str) -> Item {
	Item::Action { label: Text.to_string().into(), icon: MenuIcon::None, hint: None, mnemonic: None, enabled: false, checked: false, run: Rc::new(|_, _| {}), side: None }
}

fn expand_sides(Items: Vec<Item>) -> Vec<Item> {

	let mut Out = Vec::with_capacity(Items.len() + 2);
	for item in Items {
		match item {
			Item::Action { label: Label, icon, hint: Hint, mnemonic: Mnemonic, enabled: Enabled, checked: Checked, run: Run, side: Some(s) } => {
				Out.push(Item::Action { label: Label, icon, hint: Hint, mnemonic: Mnemonic, enabled: Enabled, checked: Checked, run: Run, side: None });
				Out.push(Item::Action { label: s.tip, icon: MenuIcon::Lucide(s.icon), hint: s.keys, mnemonic: None, enabled: Enabled, checked: false, run: s.run, side: None });
			}
			Item::Pair { left: Left, right: Right } => {
				Out.push(Item::Action { label: Right.label, icon: MenuIcon::Lucide(Right.icon), hint: None, mnemonic: None, enabled: true, checked: false, run: Right.run, side: None });
				Out.push(Item::Action { label: Left.label, icon: MenuIcon::Lucide(Left.icon), hint: None, mnemonic: None, enabled: true, checked: false, run: Left.run, side: None });
			}
			Item::Sub { hint: Hint, mnemonic: Mnemonic, label: Label, icon, items: Sub::Items(Inner), click: Click } => {
				Out.push(Item::Sub { hint: Hint, mnemonic: Mnemonic, label: Label, icon, items: Sub::Items(Rc::new(expand_sides((*Inner).clone()))), click: Click })
			}
			Other => Out.push(Other),
		}
	}
	Out

}

fn side_button(Level: usize, Ix: usize, s: &Side, P: &Palette, Cx: &mut Context<MenuView>) -> AnyElement {

	let Run = s.run.clone();
	let Tip: SharedString = match &s.keys {
		Some(K) => format!("{} ({K})  (Shift+Enter)", s.tip),
		None => format!("{}  (Shift+Enter)", s.tip),
	}
	.into();
	let Accent = P.accent;
	let Moving = s.magic && crate::settings::animations();
	let Id = Level * 1000 + Ix;
	let Light = gpui::Hsla { l: (Accent.l + 0.28).min(0.95), s: (Accent.s * 0.7).min(1.0), ..Accent };
	let Cycle = Duration::from_millis(2400);
	let Shimmer: Option<AnyElement> = Moving.then(|| {
		let mut Layer = div().absolute().top_0().left_0().size(px(16.)).overflow_hidden();
		for (K, (Offset, Width, Strength)) in [(0.0f32, 4.0f32, 1.0f32), (-4.0, 4.0, 0.55), (4.0, 4.0, 0.55), (-8.0, 4.0, 0.25), (8.0, 4.0, 0.25)].into_iter().enumerate() {
			let At = move |t: f32| -> f32 {
				let Run = (t / 0.6).min(1.0);
				-14.0 + Run * 32.0 + Offset
			};
			let Window = div()
				.absolute()
				.top_0()
				.h(px(16.))
				.w(px(Width))
				.overflow_hidden()
				.opacity(Strength)
				.with_animation(("side-shine", Id * 10 + K), Animation::new(Cycle).repeat(), move |D, t| D.left(px(At(t))));
			let icon = div()
				.absolute()
				.top_0()
				.size(px(16.))
				.child(Icon::new(s.icon).size(icon::MD).text_color(Light))
				.with_animation(("side-shine-icon", Id * 10 + K), Animation::new(Cycle).repeat(), move |D, t| D.left(px(-At(t))));
			Layer = Layer.child(Window.child(icon));
		}
		Layer.into_any_element()
	});
	div()
		.id(("menu-side", Id))
		.relative()
		.size(px(22.))
		.rounded(px(6.))
		.flex()
		.items_center()
		.justify_center()
		.cursor_pointer()
		.hover(|D| D.bg(P.pressed))
		.child(div().relative().size(px(16.)).child(Icon::new(s.icon).size(icon::MD).text_color(Accent)).children(Shimmer))
		.tooltip(move |_, Cx| menu_tooltip(Tip.clone(), Cx))
		.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
		.on_click(Cx.listener(move |_, _, Window, Cx| {
			Cx.stop_propagation();
			run_in_main(Run.clone(), Window, Cx);
		}))
		.into_any_element()

}

#[allow(clippy::too_many_arguments)]
fn row_content(
	Label: SharedString,
	icon: MenuIcon,
	Hint: Option<SharedString>,
	Sub: bool,
	Enabled: bool,
	tick: liquid::TickSlot,
	Side: Option<Option<AnyElement>>,
	P: &Palette,
	ExplorerContext: bool,
	OriginalIcons: bool,
	Cx: &mut App,
) -> AnyElement {

	let IconEl: AnyElement = match icon {
		MenuIcon::None => div().into_any_element(),
		MenuIcon::Lucide(L) => {
			let Tint = (!OriginalIcons && ExplorerContext).then(|| explorer_icon_color(L, P.dark)).flatten();
			lucide_menu_icon(L, ExplorerContext, OriginalIcons, Tint)
		}
		MenuIcon::Tinted(L, c) => lucide_menu_icon(L, ExplorerContext, OriginalIcons, Some(c)),
		MenuIcon::Image(Img) => div()
			.when(!Enabled, |D| D.opacity(0.45))
			.child(gpui::img(Img).size(icon_size()))
			.into_any_element(),
		MenuIcon::Mask(Mask) => {
			let Color = if Enabled { P.text } else { P.text_tertiary };
			match shell_mask_image(&Mask, Color, Cx) {
				Some(Img) => div().child(gpui::img(Img).size(icon_size())).into_any_element(),
				None => div().into_any_element(),
			}
		}
		MenuIcon::Dot(c) => div().size(px(sized(10.))).rounded_full().bg(c).into_any_element(),
	};
	let Compact = crate::settings::compact_menus();
	let (LeadSide, EndSide) = if Compact { (None, Side.flatten()) } else { (Side, None) };
	let Lead = LeadSide.is_some() || tick != liquid::TickSlot::None;
	h_flex()
		.h_full()
		.map(|D| if Compact { D.px_2().gap_2().text_size(compact_text()) } else { D.px_3().gap_3().text_sm() })
		.items_center()
		.text_color(if Enabled { P.text } else { P.text_tertiary })
		.when(Lead, |D| {
			let Ticked = (tick == liquid::TickSlot::Tick)
				.then(|| Icon::new(L::Check).size(icon::SM).text_color(if Enabled { P.text } else { P.text_tertiary }).into_any_element());
			D.child(div().w(px(liquid::TICK_COL)).ml(px(-6.)).flex_shrink_0().flex().items_center().justify_center().children(LeadSide.flatten().or(Ticked)))
		})
		.child(div().w(icon_size()).flex_shrink_0().flex().items_center().justify_center().child(IconEl))
		.child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(Label))
		.children(EndSide.map(|B| div().flex_shrink_0().flex().items_center().justify_center().child(B)))
		.children(Hint.map(|H| div().flex_shrink_0().text_xs().text_color(P.text_secondary).child(H)))
		.when(Sub, |D| D.child(Icon::new(L::ChevronRight).size(px(sized(12.))).text_color(P.text_secondary)))
		.into_any_element()

}

fn menu_tooltip(Tip: SharedString, Cx: &mut App) -> AnyView {
	fw_ui::tooltip::menu(Tip, px(menu_w()), crate::settings::compact_menus(), Cx)
}

fn lucide_menu_icon(icon: L, ExplorerContext: bool, OriginalIcons: bool, Tint: Option<Hsla>) -> AnyElement {

	#[cfg(not(windows))]
	let _ = ExplorerContext;
	#[cfg(target_os = "windows")]
	if ExplorerContext && !OriginalIcons {
		if let Some(Glyph) = crate::icons::windows_theme_icon_glyph(icon) {
			return crate::icons::windows_theme_glyph(Glyph, icon_size());
		}
	}

	if OriginalIcons {
		return Icon::new(icon).size(icon_size()).into_any_element();
	}

	let icon = Icon::new(icon).size(icon_size());
	match Tint {
		Some(Color) => icon.text_color(Color).into_any_element(),
		None => icon.into_any_element(),
	}

}

impl MenuView {
	fn width(&self) -> f32 {
		menu_w().max(self.min_w)
	}

	fn bordered(&self) -> bool {
		self.surface == Popup::Card
	}

	fn layout(&self, Area: Bounds<Pixels>, Anchor: Point<Pixels>) -> Vec<Bounds<Pixels>> {

		let Levels = self.levels();
		let M = liquid::metrics(self.surface.glass());
		let (Ax, Ay) = (f32::from(Area.origin.x), f32::from(Area.origin.y));
		let (Right, Bottom) = (Ax + f32::from(Area.size.width), Ay + f32::from(Area.size.height));
		let MaxH = (Bottom - Ay - 2. * 8.0f32).max(M.row_h);
		let mut Out: Vec<Bounds<Pixels>> = Vec::new();
		for (Lv, Items) in Levels.iter().enumerate() {
			let quick = Lv == 0 && !self.quick.is_empty();
			let Bordered = self.bordered() && self.popup.is_some() && std::env::var_os("FW_INWINDOW_MENU").is_none();
			let Wanted = popup_height(Items, quick, &M, Bordered);
			let H = Wanted.min(MaxH);
			{
				let mut Fits = self.fits.borrow_mut();
				if Fits.len() <= Lv {
					Fits.resize(Lv + 1, false);
				}
				Fits[Lv] = Wanted <= MaxH;
			}
			let (X, Y) = match Out.last() {
				None => {
					let (Px, Py) = (f32::from(Anchor.x), f32::from(Anchor.y));
					let mut X = if Px + self.width() > Right - 8.0f32 { Px - self.width() } else { Px };
					X = X.clamp(Ax + 8.0f32, (Right - 8.0f32 - self.width()).max(Ax + 8.0f32));
					let Y = menu_y(Ay, Bottom, Py, H);
					(X, Y)
				}
				Some(Prev) => {
					let (Px0, Py0) = (f32::from(Prev.origin.x), f32::from(Prev.origin.y));
					let Parent = &Levels[Lv - 1];
					let Ix = self.open[Lv - 1];
					let ParentQuick = Lv == 1 && !self.quick.is_empty();
					let Scrolled = f32::from(self.scroll_of(Lv - 1).offset().y);
					let RowY = Py0 + M.pad_y + if ParentQuick { quick_h(&M) } else { 0. } + Parent[..Ix].iter().map(|I| I.height(&M)).sum::<f32>() + Scrolled;
					let mut X = Px0 + self.width() - 2.;
					if X + self.width() > Right - 8.0f32 {
						X = Px0 - self.width() + 2.;
					}
					X = X.max(Ax + 8.0f32);
					let mut Y = RowY - M.pad_y;
					if Y + H > Bottom - 8.0f32 {
						Y = (Bottom - 8.0f32 - H).max(Ay + 8.0f32);
					}
					Y = Y.max(Ay + 8.0f32);
					(X, Y)
				}
			};
			Out.push(Bounds::new(point(px(X), px(Y)), size(px(self.width()), px(H))));
		}
		Out

	}

	fn scroll_of(&self, Lv: usize) -> ScrollHandle {

		let mut V = self.scrolls.borrow_mut();
		while V.len() <= Lv {
			V.push(ScrollHandle::new());
		}
		V[Lv].clone()

	}

	fn render_level(&self, Lv: usize, Items: &Rc<Vec<Item>>, P: &Palette, MaxH: Option<f32>, Cx: &mut Context<Self>) -> AnyElement {

		let M = liquid::metrics(self.surface.glass());
		let quick = Lv == 0 && !self.quick.is_empty();
		let Full = level_height(Items, quick, &M);
		let Bordered = self.bordered() && self.popup.is_some() && std::env::var_os("FW_INWINDOW_MENU").is_none();
		let Cap = MaxH.map(|Mh| Mh - if Bordered { 2. } else { 0. });
		let Scroll = level_scrolls(Full, Cap, self.fits.borrow().get(Lv).copied());
		let ListMax = Cap.unwrap_or(Full) - 2. * M.pad_y - if quick { quick_h(&M) } else { 0. };
		let Handle = self.scroll_of(Lv);
		let mut List =
			v_flex().id(("menu-list", Lv)).relative().when(Scroll, |D| D.max_h(px(ListMax)).overflow_y_scroll().track_scroll(&Handle));
		let Column = liquid::has_tick_column(self.surface.glass(), Items.iter().any(|I| matches!(I, Item::Action { checked: true, .. })));
		let SideCol = Items.iter().any(|I| matches!(I, Item::Action { side: Some(_), enabled: true, .. }));
		if self.surface.glass() {
			if let Some(Top) = self.capsule_top(Lv, Items, &M) {
				List = List.child(liquid::highlight_capsule(Top, &M, P.dark, P.menu_hover_bg));
			}
		}
		for (Ix, item) in Items.iter().enumerate() {
			List = List.child(self.render_row(Lv, Ix, item, Column, SideCol, P, Cx));
		}
		let Body: AnyElement = if Scroll {
			div()
				.relative()
				.child(List)
				.child(Scrollbar::vertical(("menu-scrollbar", Lv), &Handle, ScrollbarMode::Always))
				.into_any_element()
		} else {
			List.into_any_element()
		};
		v_flex()
			.w_full()
			.px(px(M.pad_x))
			.py(px(M.pad_y))
			.when(quick, |D| D.child(self.render_quick(P, Cx)))
			.child(Body)
			.into_any_element()

	}
}

impl Render for MenuView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let Vp = Window.viewport_size();
		let Area = Bounds::new(point(px(0.), px(0.)), Vp);
		let Levels = self.levels();
		let Rects = self.layout(Area, self.pos);
		let mut Panels: Vec<AnyElement> = Vec::new();
		for (Lv, (Items, R)) in Levels.iter().zip(&Rects).enumerate() {
			let (X, Y) = (f32::from(R.origin.x), f32::from(R.origin.y));
			let Content = self.render_level(Lv, Items, &P, Some(f32::from(R.size.height)), Cx);
			Panels.push(
				Popup::Card.panel(div(), P.border)
					.id(("menu", Lv))
					.absolute()
					.left(px(X))
					.top(px(Y))
					.w(px(self.width()))
					.bg(P.popup_fill(Popup::Card, None))
					.text_color(P.text)
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.on_mouse_down(MouseButton::Right, |_, _, Cx| Cx.stop_propagation())
					.on_scroll(|_, _, Cx| Cx.stop_propagation())
					.child(Content)
					.with_animation(("menu-in", Lv), Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()), move |El, t| {
						El.opacity(t).top(px(Y - 6. * (1. - t)))
					})
					.into_any_element(),
			);
		}

		if self.any_glide_busy() {
			Window.request_animation_frame();
		}
		div()
			.id("menu-layer")
			.absolute()
			.inset_0()
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|M, Ev: &KeyDownEvent, Window, Cx| M.on_key(Ev, Window, Cx)))
			.on_mouse_down(MouseButton::Left, Cx.listener(|_, _, Window, Cx| close(Window, Cx)))
			.on_mouse_down(MouseButton::Right, Cx.listener(|_, _, Window, Cx| {
				let Me = Cx.entity_id();
				if host(Cx).is_some_and(|H| H.view.entity_id() == Me) {
					close(Window, Cx)
				}
			}))
			.on_scroll(Cx.listener(|_, _, Window, Cx| close(Window, Cx)))
			.children(Panels)

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MnemonicMatch {
	None,
	Activate(usize),
	Highlight(usize),
}

fn mnemonic_candidates(Key: &str, KeyChar: Option<&str>, Ctrl: bool, Platform: bool) -> [Option<char>; 2] {

	if Ctrl || Platform {
		return [None, None];
	}
	let Single = |s: &str| {
		let mut It = s.chars();
		let Ch = It.next()?;
		(It.next().is_none() && Ch.is_alphanumeric()).then(|| Ch.to_lowercase().next()).flatten()
	};
	let First = KeyChar.and_then(Single);
	let Second = Single(Key).filter(|c| Some(*c) != First);
	match (First, Second) {
		(Some(A), B) => [Some(A), B],
		(None, Some(B)) => [Some(B), None],
		(None, None) => [None, None],
	}

}

fn mnemonic_match(Items: &[Item], CurrentHl: Option<usize>, Ch: char) -> MnemonicMatch {

	let mut Matches = Vec::new();
	for (Ix, item) in Items.iter().enumerate() {
		if item.mnemonic_char() == Some(Ch) {
			Matches.push(Ix);
		}
	}
	match Matches.as_slice() {
		[] => MnemonicMatch::None,
		&[Only] => MnemonicMatch::Activate(Only),
		Many => {
			let Next = CurrentHl
				.and_then(|Cur| Many.iter().copied().find(|&Ix| Ix > Cur))
				.unwrap_or(Many[0]);
			MnemonicMatch::Highlight(Next)
		}
	}

}

#[cfg(test)]
mod tests {
	use super::{AfterClose, Capsule, Item, Menu, MenuIcon, Quick, quick_into_rows, split_tip, MnemonicMatch, after_close, capsule_target, expand_sides, level_height, level_scrolls, menu_put_away, mnemonic_candidates, mnemonic_match, popup_height, should_reactivate_menu_owner, without_stray_separators};

	#[cfg(windows)]
	#[test]
	fn desktop_menus_have_glass_only_while_the_dock_popups_do() {

		use super::desktop_glass;
		use fw_ui::look::{Material::Automatic, Popup};
		let Surface = |Plain, PopupNoGlass| Automatic.resolve(desktop_glass(true, Plain, PopupNoGlass), false, true, true);
		assert_eq!(Surface(false, false), Popup::Glass);
		assert_eq!(Surface(true, false), Popup::Acrylic, "a plain Dock");
		assert_eq!(Surface(false, true), Popup::Acrylic, "a Dock that follows a theme without glass");
		assert!(!desktop_glass(false, false, false));

	}

	#[test]
	fn a_side_button_made_a_row_shows_its_keys_where_rows_do() {

		let Row = Item::action("Copy item path", MenuIcon::None, |_, _| {}).side(fw_ui::IconName::Quote, "Copy in quotation marks", false, |_, _| {}).side_keys("Ctrl+Alt+C");
		let Rows = expand_sides(vec![Row]);
		let Shown: Vec<(String, Option<String>)> = Rows
			.iter()
			.map(|I| match I {
				Item::Action { label: Label, hint: Hint, .. } => (Label.to_string(), Hint.as_ref().map(|H| H.to_string())),
				_ => (String::new(), None),
			})
			.collect();
		assert_eq!(Shown, [("Copy item path".to_string(), None), ("Copy in quotation marks".to_string(), Some("Ctrl+Alt+C".to_string()))]);

	}

	#[test]
	fn after_close_restores_refreshes_or_dismisses() {

		assert_eq!(after_close(true, true), AfterClose::Restore);
		assert_eq!(after_close(true, false), AfterClose::Restore);
		assert_eq!(after_close(false, true), AfterClose::RefreshMain);
		assert_eq!(after_close(false, false), AfterClose::DismissOwner);

	}

	#[test]
	fn a_removed_row_leaves_no_stray_separators() {

		let A = || Item::action("a", MenuIcon::None, |_, _| {});
		let Kinds = |V: &[Item]| V.iter().map(|I| if matches!(I, Item::Separator) { '-' } else { 'a' }).collect::<String>();
		assert_eq!(Kinds(&without_stray_separators(vec![A(), Item::Separator, Item::Separator, A()])), "a-a");
		assert_eq!(Kinds(&without_stray_separators(vec![A(), Item::Separator])), "a");
		assert_eq!(Kinds(&without_stray_separators(vec![Item::Separator, A(), Item::Separator, A()])), "a-a");

	}
	use crate::liquid::metrics;

	fn rows(N: usize, Seps: usize) -> Vec<Item> {

		let mut V: Vec<Item> = (0..N).map(|I| Item::action(format!("row {I}"), MenuIcon::None, |_, _| {})).collect();
		V.extend((0..Seps).map(|_| Item::Separator));
		V

	}

	#[test]
	fn a_quick_buttons_tip_splits_into_the_rows_name_and_its_shortcut() {

		assert_eq!(split_tip("Cut  (Ctrl+X)"), ("Cut".to_string(), Some("Ctrl+X".to_string())));
		assert_eq!(split_tip("Özellikler  (Alt+Enter)"), ("Özellikler".to_string(), Some("Alt+Enter".to_string())));
		assert_eq!(split_tip("Share"), ("Share".to_string(), None));
		assert_eq!(split_tip("Copy (as path)"), ("Copy (as path)".to_string(), None));

	}

	#[test]
	fn the_quick_buttons_become_rows_above_a_separator() {

		let menu = Menu {
			quick: vec![Quick::new(super::L::Copy, "Copy  (Ctrl+C)", true, |_, _| {}).key('c'), Quick::new(super::L::Share2, "Share", false, |_, _| {})],
			items: rows(2, 0),
		};
		let Out = quick_into_rows(menu);
		assert!(Out.quick.is_empty());
		assert_eq!(Out.items.len(), 2 + 1 + 2);
		assert!(matches!(Out.items[2], Item::Separator));

	}

	#[test]
	fn the_classic_menu_keeps_its_measures() {

		let M = metrics(false);
		assert_eq!(level_height(&rows(5, 2), false, &M), 8.0 + 5.0 * 32.0 + 2.0 * 9.0);
		assert_eq!(level_height(&rows(1, 0), true, &M), 8.0 + 49.0 + 32.0);

	}

	#[test]
	fn the_capsule_follows_the_pointer_and_keeps_its_place_over_a_disabled_row() {

		let Items = vec![
			Item::action("a", MenuIcon::None, |_, _| {}),
			Item::action("b (disabled)", MenuIcon::None, |_, _| {}).enabled(false),
			Item::Separator,
			Item::action("c", MenuIcon::None, |_, _| {}),
			Item::sub("d", MenuIcon::None, vec![]),
		];
		assert_eq!(capsule_target(Some((0, 0)), &[], 0, &Items), Capsule::Row(0));
		assert_eq!(capsule_target(Some((0, 4)), &[], 0, &Items), Capsule::Row(4));
		assert_eq!(capsule_target(Some((0, 1)), &[], 0, &Items), Capsule::Hidden);
		assert_eq!(capsule_target(Some((0, 2)), &[], 0, &Items), Capsule::Hidden);
		assert_eq!(capsule_target(None, &[], 0, &Items), Capsule::Gone);
		assert_eq!(capsule_target(Some((1, 0)), &[], 0, &Items), Capsule::Gone);
		assert_eq!(capsule_target(Some((0, 9)), &[], 0, &Items), Capsule::Gone);
		assert_eq!(capsule_target(Some((1, 0)), &[4], 0, &Items), Capsule::Row(4));
		assert_eq!(capsule_target(Some((0, 1)), &[4], 0, &Items), Capsule::Row(4));
		assert_eq!(capsule_target(Some((0, 0)), &[4], 0, &Items), Capsule::Row(0));

	}

	#[test]
	fn the_liquid_menu_has_34_px_rows_and_6_px_above_and_below() {

		let M = metrics(true);
		assert_eq!(level_height(&rows(5, 2), false, &M), 12.0 + 5.0 * 34.0 + 2.0 * 9.0);
		assert_eq!(Item::Separator.height(&M), 9.0);
		assert_eq!(rows(1, 0)[0].height(&M), 34.0);

	}

	#[test]
	fn a_bordered_popup_opens_two_pixels_taller_than_its_content() {
		for Liquid in [false, true] {
			let M = metrics(Liquid);
			assert_eq!(popup_height(&rows(5, 2), false, &M, true), level_height(&rows(5, 2), false, &M) + 2.0);
			assert_eq!(popup_height(&rows(5, 2), false, &M, false), level_height(&rows(5, 2), false, &M));
			assert_eq!(popup_height(&rows(1, 0), true, &M, true), level_height(&rows(1, 0), true, &M) + 2.0);
		}
	}

	#[test]
	fn mnemonic_keys_activate_unique_matches_and_cycle_duplicates() {

		let Items = vec![
			Item::action("반디뷰로 보기(1)", MenuIcon::None, |_, _| {}).mnemonic(Some('1')),
			Item::Separator,
			Item::sub("반디집(G)", MenuIcon::None, vec![]).mnemonic(Some('g')),
			Item::action("Disabled(X)", MenuIcon::None, |_, _| {}).enabled(false).mnemonic(Some('x')),
			Item::action("Compress ZIP(Z)", MenuIcon::None, |_, _| {}).mnemonic(Some('z')),
			Item::action("Test archive(Z)", MenuIcon::None, |_, _| {}).mnemonic(Some('z')),
		];
		assert_eq!(mnemonic_match(&Items, None, '1'), MnemonicMatch::Activate(0));
		assert_eq!(mnemonic_match(&Items, None, 'g'), MnemonicMatch::Activate(2));
		assert_eq!(mnemonic_match(&Items, None, 'x'), MnemonicMatch::None, "disabled items are skipped");
		assert_eq!(mnemonic_match(&Items, None, 'l'), MnemonicMatch::None);
		assert_eq!(mnemonic_match(&Items, None, 'z'), MnemonicMatch::Highlight(4));
		assert_eq!(mnemonic_match(&Items, Some(4), 'z'), MnemonicMatch::Highlight(5));
		assert_eq!(mnemonic_match(&Items, Some(5), 'z'), MnemonicMatch::Highlight(4));

	}

	#[test]
	fn mnemonic_candidates_handle_ime_alt_and_ignore_ctrl() {

		assert_eq!(mnemonic_candidates("g", Some("g"), false, false), [Some('g'), None]);
		assert_eq!(mnemonic_candidates("g", Some("ㅎ"), false, false), [Some('ㅎ'), Some('g')]);
		assert_eq!(mnemonic_candidates("7", Some("7"), false, false), [Some('7'), None]);
		assert_eq!(mnemonic_candidates("g", None, false, false), [Some('g'), None]);
		assert_eq!(mnemonic_candidates("g", Some("g"), true, false), [None, None]);
		assert_eq!(mnemonic_candidates("g", Some("g"), false, true), [None, None]);
		assert_eq!(mnemonic_candidates("enter", None, false, false), [None, None]);

	}

	#[test]
	fn menu_owner_is_not_reactivated_when_command_opens_a_new_window() {

		assert!(should_reactivate_menu_owner(false, &[1u64, 2], &[1], false), "popup closed, no new window opened");
		assert!(should_reactivate_menu_owner(false, &[1u64], &[1], false));
		assert!(!should_reactivate_menu_owner(true, &[1u64], &[1], false), "another menu opened meanwhile");
		assert!(!should_reactivate_menu_owner(false, &[1u64, 2], &[1, 3], false), "new window opened: keep focus on it");
		assert!(!should_reactivate_menu_owner(false, &[1u64], &[1], true), "a passive menu's owner is never brought to the foreground, even when nothing changed");
		assert!(!should_reactivate_menu_owner(false, &[1u64, 2], &[1], true), "a passive menu's owner stays behind the program in front");

	}

	#[test]
	fn a_passive_menu_is_put_away_only_by_a_press_outside_it() {

		assert!(menu_put_away(true, true, true, 0), "a press outside a passive menu puts it away");
		assert!(menu_put_away(true, true, false, 5000), "a press outside a passive menu puts it away even with another program in front");
		assert!(!menu_put_away(true, false, false, 5000), "a passive menu is not put away just because another program (a full-screen game) is in front");
		assert!(!menu_put_away(true, false, true, 5000), "no press outside: a passive menu stays");
		assert!(menu_put_away(false, false, false, 5000), "a normal menu whose window never got the foreground is put away");
		assert!(!menu_put_away(false, false, true, 5000), "a normal menu in front stays");
		assert!(!menu_put_away(false, false, false, 100), "a normal menu still gets its grace period in front of another program");
		assert!(menu_put_away(false, true, true, 0), "a normal menu is put away by a press outside it");

	}

	#[test]
	fn monochrome_shell_mask_tints_foreground_and_keeps_background_transparent() {

		use super::tint_monochrome_bgra;
		use crate::theme::Palette;
		let Mask = [0, 0, 0, 0, 0, 0, 0, 255];

		let Dark = tint_monochrome_bgra(&Mask, Palette::dark().text);
		assert_eq!(&Dark[0..4], &[0, 0, 0, 0], "background stays transparent on dark menu");
		assert_eq!(&Dark[4..7], &[255, 255, 255], "foreground takes dark menu white text colour");
		assert!(Dark[7] > 200, "foreground stays visible");

		let Light = tint_monochrome_bgra(&Mask, Palette::light().text);
		assert_eq!(&Light[0..4], &[0, 0, 0, 0], "background stays transparent on light menu");
		assert_eq!(&Light[4..7], &[0, 0, 0], "foreground takes light menu dark text colour");
		assert!(Light[7] > 200, "foreground stays visible");

	}

	#[test]
	fn inlining_late_items_at_the_end_keeps_an_open_submenu_above_them() {

		use super::keep_open_before_inlined;
		assert!(keep_open_before_inlined(&[1], Some(5)));
		assert!(keep_open_before_inlined(&[2, 0], Some(5)));
		assert!(!keep_open_before_inlined(&[5], Some(5)));
		assert!(!keep_open_before_inlined(&[6], Some(5)));
		assert!(!keep_open_before_inlined(&[], Some(5)));
		assert!(!keep_open_before_inlined(&[1], None));

	}

	#[test]
	fn a_menu_opened_at_the_top_edge_stays_at_the_top() {

		use super::menu_y;
		let (Ay, Bottom, H) = (0., 1080., 600.);
		for Py in [0., 2., 7., 8.] {
			assert_eq!(menu_y(Ay, Bottom, Py, H), 8., "a click {Py} px from the top: the menu hangs from the top edge");
		}
		assert_eq!(menu_y(Ay, Bottom, 100., H), 100., "past the margin the menu is under the pointer");

	}

	#[test]
	fn a_menu_stays_inside_the_area_around_the_pointer() {

		use super::menu_y;
		let (Ay, Bottom) = (0., 1080.);
		assert_eq!(menu_y(Ay, Bottom, 1000., 600.), 472., "near the bottom its foot rests on the bottom edge");
		assert_eq!(menu_y(Ay, Bottom, 480., 600.), 472., "a little too low moves it up by that little only");
		assert_eq!(menu_y(Ay, Bottom, 500., 1064.), 8., "taller than the area: from the top edge, scrolling");
		assert_eq!(menu_y(Ay, Bottom, 20., 300.), 20., "room below: under the pointer");
		assert_eq!(menu_y(Ay, Bottom, -40., 600.), 8., "the pointer above the area: the top edge, not the bottom");
		assert_eq!(menu_y(Ay, Bottom, 1200., 300.), 772., "the pointer below the area: the bottom edge, above it");
		assert_eq!(menu_y(-1200., -120., -1190., 600.), -1190., "the pointer's own display is the area");

	}

	#[test]
	fn quick_bar_height_includes_separator_bottom_gap() {

		let M = super::liquid::metrics(false);
		assert_eq!(super::quick_sep_bottom(&M), (M.sep_h - 1.) / 2.);
		assert_eq!(super::quick_h(&M), super::quick_row_h() + 1. + (M.sep_h - 1.) / 2.);

	}

	#[test]
	fn a_pending_submenu_expires_after_the_wait() {

		use std::time::{Duration, Instant};
		let t = Instant::now();
		assert!(!super::pending_expired(None, t), "never opened: not expired");
		assert!(!super::pending_expired(Some(t), t), "just opened");
		assert!(!super::pending_expired(Some(t), t + Duration::from_secs(4)));
		assert!(super::pending_expired(Some(t), t + super::PENDING_WAIT + Duration::from_millis(1)), "past the wait");

	}
	#[test]
	fn a_level_that_lost_a_device_pixel_to_the_window_does_not_scroll() {

		for Scale in [1.0f32, 1.25, 1.5, 1.75, 2.0, 2.25, 3.0] {
			for Tenth in 0..40 {
				let Full = 480.0 + Tenth as f32 * 0.173;
				let Area = (Full * Scale).floor() / Scale;
				assert!(!level_scrolls(Full, Some(Area), None), "{Full} in {Area} at {Scale}");
			}
		}
		assert!(level_scrolls(700.0, Some(480.0), None), "a level taller than the screen leaves room for still scrolls");
		assert!(level_scrolls(482.0, Some(480.0), None));
		assert!(!level_scrolls(700.0, None, None), "no area given: laid out at its own height");
		assert!(!level_scrolls(482.0, Some(478.0), Some(true)));
		assert!(level_scrolls(700.0, Some(480.0), Some(false)));

	}
}

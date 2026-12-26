use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::*;
use fw_win::dock::grow::Corner;
use fw_win::dock::grow_panels;
use fw_win::dock::layout::Rect;
use fw_win::dock::panel::{self as geo, CloseCause, PanelId, Side};

use super::backdrop::IslandGlass;
use super::control_centre::CcView;
use super::grow_host;
use super::host::{self, Kind, MonId};
use super::left::LeftIsland;
use super::look::{Env, Palette};
use super::start::StartView;

#[path = "panel_more.rs"]
mod more;
pub use more::{CALENDAR, NOTIFICATIONS, init_extra, toggle_calendar_on, toggle_notifications_on};

#[path = "tray_panel.rs"]
mod tray_panel;
pub use tray_panel::{OVERFLOW, overflow_rect, toggle_overflow, toggle_overflow_from_keyboard};
#[path = "eject_panel.rs"]
mod eject_panel;
pub use eject_panel::{EJECT, toggle_eject};

pub const START_SIZE: (f32, f32) = (fw_win::dock::startpage::PANEL_W, fw_win::dock::startpage::PANEL_MAX_H);

const WATCH_EVERY: Duration = Duration::from_millis(50);

trait Hooks {
	fn on_open(&self, Dark: bool, Cx: &mut App);
	fn on_reopen(&self, Dark: bool, Cx: &mut App) {
		self.on_open(Dark, Cx);
	}
	fn on_shown(&self, Dark: bool, Cx: &mut App);
	fn on_close(&self, Cx: &mut App);
	fn on_hidden(&self, Cx: &mut App);
	fn size(&self, Cx: &App) -> (f32, f32);
	fn redraw(&self, _cx: &mut App) {}
	fn focus_field(&self, _cx: &mut App) {}
	fn field_context_menu(&self, _screen_pos: Point<Pixels>, _cx: &mut App) {}
	fn show_power_menu(&self, _cx: &mut App) {}
	fn remove(&self, Cx: &mut App);
}

struct Slot {
	id: PanelId,
	kind: Kind,
	side: Side,
	hwnd: isize,
	window: WindowId,
	island: Rc<RefCell<IslandGlass>>,
	hooks: Rc<dyn Hooks>,
}

struct PanelHost {
	slots: Vec<Slot>,
	left: Option<Entity<LeftIsland>>,
	start: Option<Entity<StartView>>,
	open: Option<PanelId>,
	serial: u64,
	rect: Rect,
	content: Rect,
	after: Option<PanelId>,
	close_seqs: grow_panels::CloseSeqs,
	previous: isize,
	previous_hint: Option<(isize, Instant)>,
	dark: bool,
	opened_at: Instant,
	been_front: bool,
	mouse_was_down: bool,
	menu_hold: Option<MenuHold>,
	watcher: Option<Task<()>>,
	typed: String,
	left_island: Option<Rc<RefCell<IslandGlass>>>,
	right_island: Option<Rc<RefCell<IslandGlass>>>,
	clicked_at: Option<Instant>,
	made_for_click: bool,
	want_mon: MonId,
}

impl Global for PanelHost {}

impl PanelHost {
	fn slot(&self, Id: PanelId) -> Option<&Slot> {
		self.slots.iter().find(|s| s.id == Id)
	}
}

fn host_global(Cx: &mut App) -> &mut PanelHost {

	if !Cx.has_global::<PanelHost>() {
		Cx.set_global(PanelHost {
			slots: Vec::new(),
			left: None,
			start: None,
			open: None,
			serial: 0,
			rect: Rect::default(),
			content: Rect::default(),
			after: None,
			close_seqs: grow_panels::CloseSeqs::default(),
			previous: 0,
			previous_hint: None,
			dark: true,
			opened_at: Instant::now(),
			been_front: false,
			mouse_was_down: false,
			menu_hold: None,
			watcher: None,
			typed: String::new(),
			left_island: None,
			right_island: None,
			clicked_at: None,
			made_for_click: false,
			want_mon: MonId::HOME,
		});
	}
	Cx.global_mut::<PanelHost>()

}

fn open_hidden<V: Render + 'static>(
	Initial: (f32, f32),
	Display: Option<DisplayId>,
	Near: Rect,
	Scale: f32,
	Build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
	Cx: &mut App,
) -> Option<WindowHandle<V>> {
	super::popup_win::open_hidden(Initial, Display, Near, Scale, |Cx| close(CloseCause::WindowClose, Cx), Build, Cx)
}

struct StartHooks {
	handle: WindowHandle<StartView>,
}

impl Hooks for StartHooks {
	fn on_open(&self, Dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_open(Dark, Window, Cx));
	}
	fn on_reopen(&self, _dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_reopen(Window, Cx));
	}
	fn on_shown(&self, Dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_shown(Dark, Window, Cx));
	}
	fn on_close(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_close(Window, Cx));
	}
	fn on_hidden(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_hidden(Window, Cx));
	}
	fn size(&self, Cx: &App) -> (f32, f32) {

		let Room = host::monitor_work(Cx)
			.zip(host::start_anchor(Cx))
			.map(|((Scale, Work), Glass)| if host::vertical(Cx) { Work.height() as f32 / Scale } else { fw_win::dock::startpage::room_above(Glass.top, Work.top, Scale, geo::GAP) });
		let D = super::start::dims(Cx);
		(D.w, Room.map_or(D.max_h, |Room| fw_win::dock::startpage::panel_height_in(D, Room)))

	}
	fn redraw(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| {
			v.sync_placeholder(Window, Cx);
			Window.refresh();
		});
	}
	fn focus_field(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.focus_search(Window, Cx));
	}
	fn field_context_menu(&self, ScreenPos: Point<Pixels>, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.open_field_menu(ScreenPos, Window, Cx));
	}
	fn show_power_menu(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, _, Cx| v.show_power_menu(Cx));
	}
	fn remove(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| {
			v.on_hidden(Window, Cx);
			Window.remove_window();
		});
	}
}

pub fn init(Island: Rc<RefCell<IslandGlass>>, Left: Entity<LeftIsland>, _display: Option<DisplayId>, _scale: f32, _near: Rect, Cx: &mut App) {

	let P = host_global(Cx);
	P.left = Some(Left);
	P.left_island = Some(Island);

}

fn create_start(Cx: &mut App) -> bool {

	if panel(Cx).is_some_and(|P| P.slot(PanelId::START).is_some()) {
		return true;
	}
	let Some((Scale, _)) = host::monitor_work(Cx) else { return false };
	let Some(Near) = host::start_anchor(Cx) else { return false };
	let Some(Island) = host::island_glass(host::leading_kind(Cx), Cx).or_else(|| panel(Cx).and_then(|P| P.left_island.clone())) else { return false };
	let Display = Cx.primary_display().map(|D| D.id());
	let D = super::start::dims(Cx);
	let Some(Handle) = open_hidden((D.w, D.max_h), Display, Near, Scale, StartView::new, Cx) else { return false };
	let Ok(Hwnd) = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)) else { return false };
	let Ok(View) = Handle.entity(Cx) else { return false };
	let Window = Handle.window_id();
	let P = host_global(Cx);
	P.start = Some(View);
	P.slots.push(Slot { id: PanelId::START, kind: Kind::Left, side: Side::Left, hwnd: Hwnd, window: Window, island: Island, hooks: Rc::new(StartHooks { handle: Handle }) });
	true

}

struct CcHooks {
	handle: WindowHandle<CcView>,
	view: Entity<CcView>,
}

impl Hooks for CcHooks {
	fn on_open(&self, Dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_open(Dark, Window, Cx));
	}
	fn on_reopen(&self, _dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_reopen(Window, Cx));
	}
	fn on_shown(&self, Dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_shown(Dark, Window, Cx));
	}
	fn on_close(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_close(Window, Cx));
	}
	fn on_hidden(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_hidden(Window, Cx));
	}
	fn size(&self, Cx: &App) -> (f32, f32) {
		(super::cc_model::WIDTH, self.view.read(Cx).height(Cx))
	}
	fn redraw(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |_, Window, _| Window.refresh());
	}
	fn remove(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| {
			v.on_hidden(Window, Cx);
			Window.remove_window();
		});
	}
}

pub fn init_control_centre(Island: Rc<RefCell<IslandGlass>>, _display: Option<DisplayId>, _scale: f32, _near: Rect, Cx: &mut App) {
	host_global(Cx).right_island = Some(Island);
}

fn create_control_centre(Cx: &mut App) -> bool {

	if panel(Cx).is_some_and(|P| P.slot(PanelId::CONTROL_CENTRE).is_some()) {
		return true;
	}
	let Some((Scale, _)) = host::monitor_work(Cx) else { return false };
	let Some(Near) = host::visible_glass_rect(Kind::Right, Cx) else { return false };
	let Some(Island) = panel(Cx).and_then(|P| P.right_island.clone()) else { return false };
	let Display = Cx.primary_display().map(|D| D.id());
	let Some(Handle) = open_hidden((super::cc_model::WIDTH, 300.0), Display, Near, Scale, CcView::new, Cx) else { return false };
	let Ok(Hwnd) = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)) else { return false };
	let Ok(View) = Handle.entity(Cx) else { return false };
	let Window = Handle.window_id();
	let P = host_global(Cx);
	P.slots.push(Slot { id: PanelId::CONTROL_CENTRE, kind: Kind::Right, side: Side::Right, hwnd: Hwnd, window: Window, island: Island, hooks: Rc::new(CcHooks { handle: Handle, view: View }) });
	true

}

fn panel(Cx: &App) -> Option<&PanelHost> {
	Cx.try_global::<PanelHost>()
}

pub fn is_open(Cx: &App) -> bool {
	panel(Cx).is_some_and(|P| P.open.is_some() || P.after.is_some())
}

pub(super) fn is_panel_window(Hwnd: isize, Cx: &App) -> bool {
	Hwnd != 0 && panel(Cx).is_some_and(|P| P.slots.iter().any(|s| s.hwnd == Hwnd))
}

pub(super) fn previous_window(Cx: &App) -> Option<isize> {
	panel(Cx).filter(|P| P.open.is_some()).map(|P| P.previous).filter(|&H| H != 0)
}

pub(super) fn shared_start_open(Cx: &App) -> bool {
	host::leading_kind(Cx) == Kind::Middle && panel(Cx).is_some_and(|P| P.open == Some(PanelId::START))
}

pub(super) fn leading_layout_changed(Cx: &mut App) {
	if panel(Cx).is_some_and(|P| P.open == Some(PanelId::START)) {
		close(CloseCause::LayoutChanged, Cx);
	} else if grow_host::active_for(PanelId::START, Cx) {
		grow_host::abort(Cx);
	}
}

pub fn view(Cx: &App) -> Option<Entity<StartView>> {
	panel(Cx).and_then(|P| P.start.clone())
}

pub fn left_view(Cx: &App) -> Option<Entity<LeftIsland>> {
	host::left_island_on(host::active(Cx), Cx).or_else(|| panel(Cx).and_then(|P| P.left.clone()))
}

pub fn typed_text(Cx: &App) -> Option<String> {
	panel(Cx).map(|P| P.typed.clone()).filter(|T| !T.is_empty())
}

pub fn set_typed(Text: &str, Cx: &mut App) {

	let Some(P) = Cx.try_global::<PanelHost>() else { return };
	if P.typed == Text {
		return;
	}
	Cx.global_mut::<PanelHost>().typed = Text.to_string();
	for Left in host::left_islands(Cx) {
		Left.update(Cx, |_, Cx| Cx.notify());
	}

}

pub fn focus_start_field(Cx: &mut App) {

	let Some(Hooks) = panel(Cx).and_then(|P| P.slot(PanelId::START)).map(|s| s.hooks.clone()) else { return };
	Hooks.focus_field(Cx);

}

pub fn start_field_context_menu(ScreenPos: Point<Pixels>, Cx: &mut App) {

	let Some(Hooks) = panel(Cx).and_then(|P| P.slot(PanelId::START)).map(|s| s.hooks.clone()) else { return };
	Hooks.field_context_menu(ScreenPos, Cx);

}

pub fn open_start_power_menu(Cx: &mut App) -> bool {

	let Open = panel(Cx).is_some_and(|P| P.open == Some(PanelId::START));
	if !Open && !toggle_start_reported(Cx) {
		return false;
	}
	let Some(Hooks) = panel(Cx).and_then(|P| P.slot(PanelId::START)).map(|s| s.hooks.clone()) else { return false };
	Hooks.show_power_menu(Cx);
	true

}

pub fn toggle_start_on(Mon: MonId, Cx: &mut App) {

	let Mon = if super::plan::start_main_only() { MonId::HOME } else { Mon };
	more::toggle_made(PanelId::START, Mon, Cx);

}

pub fn toggle_start_reported(Cx: &mut App) -> bool {

	let Seen = |Cx: &App| panel(Cx).map_or(grow_panels::Seen { open: None, waiting: None }, |P| grow_panels::Seen { open: P.open, waiting: P.after });
	let Before = Seen(Cx);
	let Pointer = host::monitor_at_pointer(Cx);
	let OpenOn = Before.open.is_some_and(|Id| Id == PanelId::START).then(|| host::active(Cx));
	toggle_start_on(fw_win::dock::monitors::key_target(OpenOn, Pointer), Cx);
	grow_panels::took_effect(Before, Seen(Cx), PanelId::START) || more::is_making(PanelId::START)

}

pub fn toggle_right_by_key(Id: PanelId, toggle: fn(MonId, &mut App), Cx: &mut App) -> bool {

	let Pointer = host::monitor_at_pointer(Cx);
	let OpenOn = panel(Cx).and_then(|P| P.open).is_some_and(|O| O == Id).then(|| host::active(Cx));
	let Mon = fw_win::dock::monitors::key_target(OpenOn, Pointer);
	if host::visible_glass_rect_on(Mon, Kind::Right, Cx).is_none() {
		return false;
	}
	toggle(Mon, Cx);
	true

}

pub const CONTROL_CENTRE_ID: PanelId = PanelId::CONTROL_CENTRE;

pub fn toggle_control_centre_on(Mon: MonId, Cx: &mut App) {
	more::toggle_made(PanelId::CONTROL_CENTRE, Mon, Cx);
}

pub fn show_output_devices_on(Mon: MonId, Cx: &mut App) {

	super::control_centre::ask_detail(super::cc_model::Detail::Outputs, Cx);
	if !panel(Cx).is_some_and(|P| P.open == Some(PanelId::CONTROL_CENTRE)) {
		more::toggle_made(PanelId::CONTROL_CENTRE, Mon, Cx);
	}

}

pub fn toggle_mixer_on(Mon: MonId, Cx: &mut App) {

	if !panel(Cx).is_some_and(|P| P.open == Some(PanelId::CONTROL_CENTRE)) {
		super::control_centre::ask_detail(super::cc_model::Detail::Mixer, Cx);
	}
	more::toggle_made(PanelId::CONTROL_CENTRE, Mon, Cx);

}

fn toggle(Id: PanelId, Mon: MonId, Cx: &mut App) {

	let (Open, Waiting) = panel(Cx).map_or((None, None), |P| (P.open, P.after));
	host_global(Cx).want_mon = Mon;
	let On = host::active(Cx);
	if fw_win::dock::monitors::panel_request(Open.as_ref().map(|O| (O, &On)), (&Id, &Mon)) == fw_win::dock::monitors::PanelAction::MoveTo {
		host_global(Cx).after = Some(Id);
		close(CloseCause::Button, Cx);
		if panel(Cx).is_some_and(|P| P.open.is_some()) {
			host_global(Cx).after = None;
			open_panel(Id, Cx);
		}
		return;
	}
	let State = grow_panels::PressState {
		open: Open,
		open_grown: Open.is_some_and(|O| grow_host::active_for(O, Cx)),
		leaving: grow_host::current_id(Cx).filter(|G| Some(*G) != Open),
		waiting: Waiting,
	};
	match grow_panels::press(&State, Id) {
		grow_panels::Press::OpenNow => {
			host_global(Cx).after = None;
			open_panel(Id, Cx);
		}
		grow_panels::Press::SwitchNow => {
			host_global(Cx).after = None;
			open_panel(Id, Cx);
		}
		grow_panels::Press::Close => close(CloseCause::Button, Cx),
		grow_panels::Press::CloseThenOpen => {
			host_global(Cx).after = Some(Id);
			close(CloseCause::Button, Cx);
			if panel(Cx).is_some_and(|P| P.open.is_some()) {
				host_global(Cx).after = None;
				open_panel(Id, Cx);
			}
		}
		grow_panels::Press::OpenWhenHome => host_global(Cx).after = Some(Id),
		grow_panels::Press::Withdraw => host_global(Cx).after = None,
	}

}

fn open_waiting(Cx: &mut App) {

	let Some(Id) = host_global(Cx).after.take() else { return };
	if panel(Cx).is_some_and(|P| P.open.is_none()) {
		open_panel(Id, Cx);
	}

}

fn centred_for_start(kind: Kind, rect: Rect, Work: Rect, Cx: &App) -> Rect {
	if kind == Kind::Left && host::start_in_middle(Cx) { geo::centred_in(rect, Work) } else { rect }
}

fn placed(kind: Kind, Glass: Rect, Size: (f32, f32), Scale: f32, Side: Side, Work: Rect, Grows: bool, Cx: &App) -> Rect {

	let Edge = host::dock_edge(Cx);
	let rect = centred_for_start(kind, geo::place_on_edge(Glass, Size, Scale, Side, Work, Edge), Work, Cx);
	if Grows {
		return rect;
	}
	let Others: Vec<Rect> = [Kind::Left, Kind::Middle, Kind::Right]
		.into_iter()
		.filter(|K| *K != kind)
		.filter_map(|K| host::visible_glass_rect(K, Cx))
		.collect();
	geo::clear_of_islands(rect, &Others, Scale, Work, Edge)

}

pub(super) fn grown_content(Id: PanelId, Window: Rect, Panel: Rect, Side: Side) -> Rect {
	if Side == Side::Right && Id != OVERFLOW {
		grow_panels::content_rect_full_width(Window, Panel)
	} else {
		grow_panels::content_rect_in(Window, Panel, Corner::from(Side), Id != OVERFLOW)
	}
}

fn content_of(Id: PanelId, Grown: Option<Rect>, PanelRect: Rect, Side: Side) -> Rect {
	Grown.map_or(PanelRect, |G| grown_content(Id, G, PanelRect, Side))
}

fn dark_now(Cx: &App) -> bool {
	Cx.try_global::<Env>().is_none_or(|E| E.dark)
}

pub fn palette(Cx: &App) -> Palette {
	Palette::of(panel(Cx).map_or_else(|| dark_now(Cx), |P| P.dark))
}

pub(crate) fn panel_theme(Cx: &App) -> Option<crate::theme::Palette> {
	panel(Cx).filter(|P| P.open.is_some()).map(|P| panel_palette(P.dark))
}

fn panel_palette(Dark: bool) -> crate::theme::Palette {
	if super::look::follows_app_theme() {
		let mut Palette = super::look::app_theme(Dark);
		Palette.dark = Dark;
		Palette
	} else if Dark {
		crate::theme::Palette::dark()
	} else {
		crate::theme::Palette::light()
	}
}

fn open_panel(Id: PanelId, Cx: &mut App) {

	super::sys_menu::close(CloseCause::ForegroundLost, Cx);
	let Want = panel(Cx).map_or(MonId::HOME, |P| P.want_mon);
	host::force_active(Want, Cx);
	super::hover_preview::panel_opening(Cx);
	if host::is_fullscreen(Cx) {
		if Id != PanelId::START {
			return;
		}
		host::peek_over_fullscreen(Cx);
	} else if Id == PanelId::START && host::is_peeking(Cx) {
		host::peek_over_fullscreen(Cx);
	}
	let Some((Scale, Work)) = host::monitor_work(Cx) else { return };
	let Some(P) = Cx.try_global::<PanelHost>() else { return };
	let Some(slot) = P.slot(Id) else { return };
	let (kind, Side, Hwnd, Hooks) = (slot.kind, slot.side, slot.hwnd, slot.hooks.clone());
	let (kind, Anchor) = panel_anchor(Id, kind, Cx);
	let Island = host::island_glass(kind, Cx).unwrap_or_else(|| slot.island.clone());
	let Other = P.open.filter(|O| *O != Id);
	let Some(Glass) = Anchor else { return };
	let Dark = dark_now(Cx);
	let Size = Hooks.size(Cx);
	let PanelRect = centred_for_start(kind, geo::place_on_edge(Glass, Size, Scale, Side, Work, host::dock_edge(Cx)), Work, Cx);
	let GrowCfg = grow_host::config(Id, kind, Cx).filter(|_| !host::vertical(Cx)).filter(|Cfg| grow_host::fits(*Cfg, Glass, PanelRect, Scale, Cx));
	let PanelRect = match GrowCfg {
		Some(Cfg) => placed(kind, Glass, grow_host::panel_size(Cfg, Size), Scale, Side, Work, true, Cx),
		None => placed(kind, Glass, Size, Scale, Side, Work, false, Cx),
	};
	let Reversal = GrowCfg.is_some() && grow_host::is_closing(Id, Cx);
	let Grown = GrowCfg.and_then(|Cfg| grow_host::prepare(grow_host::Prep { id: Id, cfg: Cfg, side: Side, island_glass: Glass, panel: PanelRect, hwnd: Hwnd, island: Island.clone(), dark: Dark, scale: Scale }, Cx));
	if GrowCfg.is_none() && grow_host::active_for(Id, Cx) {
		grow_host::abort(Cx);
	}
	let rect = Grown.unwrap_or(PanelRect);
	let Content = content_of(Id, Grown, PanelRect, Side);
	if let Some(O) = Other {
		put_away_now(O, Cx);
	}
	let Front = fw_win::dock::foreground_root();
	let FrontIsIsland = host::is_island_window(Front, Cx);
	let Serial = {
		let P = Cx.global_mut::<PanelHost>();
		P.serial += 1;
		let Hint = P.previous_hint.take().map(|(W, At)| (W, At.elapsed().as_millis() as u64));
		if P.open.is_none() {
			let Whose = if P.slots.iter().any(|s| s.hwnd == Front) {
				geo::FrontIs::PanelSlot
			} else if FrontIsIsland {
				geo::FrontIs::Island
			} else {
				geo::FrontIs::Other
			};
			if let Some(Prev) = geo::previous_on_open(Front, Whose, Hint) {
				P.previous = Prev;
			}
		}
		P.open = Some(Id);
		P.rect = rect;
		P.content = Content;
		P.dark = Dark;
		P.opened_at = Instant::now();
		P.been_front = false;
		P.mouse_was_down = geo::any_button_down();
		P.menu_hold = None;
		P.serial
	};
	start_state_changed(Id, true, Cx);
	let Palette = panel_palette(Dark);
	Palette.install(Cx.global::<fw_ui::Theme>().font_family.clone(), Cx);
	if Reversal {
		Hooks.on_reopen(Dark, Cx);
	} else {
		Hooks.on_open(Dark, Cx);
	}
	let Size = Hooks.size(Cx);
	let PanelRect = placed(kind, Glass, GrowCfg.map_or(Size, |Cfg| grow_host::panel_size(Cfg, Size)), Scale, Side, Work, GrowCfg.is_some(), Cx);
	let Grown = GrowCfg.and_then(|Cfg| grow_host::prepare(grow_host::Prep { id: Id, cfg: Cfg, side: Side, island_glass: Glass, panel: PanelRect, hwnd: Hwnd, island: Island.clone(), dark: Dark, scale: Scale }, Cx));
	let rect = Grown.unwrap_or(PanelRect);
	{
		let P = Cx.global_mut::<PanelHost>();
		P.rect = rect;
		P.content = content_of(Id, Grown, PanelRect, Side);
	}
	let H = Hooks.clone();
	let IsGrown = Grown.is_some();
	Cx.spawn(async move |Cx| {
		fw_win::window::set_dark_mode(Hwnd, Dark);
		geo::prepare_panel_window(Hwnd);
		geo::show_at(Hwnd, rect);
		if IsGrown {
			if let Some(PrepareWindow) = Cx.update(grow_host::before_show) {
				PrepareWindow();
			}
		}
		fw_win::window::bring_to_front_quietly(Hwnd);
		if IsGrown && let Some(Island) = Cx.update(|Cx| grow_host::island_to_raise(Cx)) {
			fw_win::dock::island::raise(Island);
		}
		Cx.update(|Cx| {
			H.on_shown(Dark, Cx);
			if IsGrown {
				grow_host::shown(Cx);
			}
			if let Some(P) = Cx.try_global::<PanelHost>()
				&& let Some(T) = P.clicked_at
			{
				log::info!("dock: panel {} shown in {:?} from the click{}", Id.0, T.elapsed(), if P.made_for_click { " (window made for it)" } else { "" });
			}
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
	Cx.global_mut::<PanelHost>().watcher = Some(Watcher);

}

pub fn relayout(Id: PanelId, Height: f32, Cx: &mut App) {
	relayout_sized(Id, (super::cc_model::WIDTH, Height), Cx);
}

pub fn relayout_sized(Id: PanelId, Size: (f32, f32), Cx: &mut App) {
	refit(Id, Some(Size), Cx);
}

pub fn layout_applied(Cx: &mut App) {

	let MergedStart = shared_start_open(Cx);
	let Some(Id) = grow_host::current_id(Cx).or(MergedStart.then_some(PanelId::START)) else { return };
	if panel(Cx).and_then(|P| P.open) != Some(Id) {
		return;
	}
	Cx.defer(move |Cx| refit(Id, None, Cx));

}

pub fn side_glass_moved(Mon: MonId, Cx: &mut App) {

	if host::active(Cx) != Mon {
		return;
	}
	let Some(Id) = panel(Cx).and_then(|P| P.open) else { return };
	Cx.defer(move |Cx| refit(Id, None, Cx));

}

pub fn place_again(Id: PanelId, Cx: &mut App) {
	refit(Id, None, Cx);
}

fn panel_anchor(Id: PanelId, kind: Kind, Cx: &App) -> (Kind, Option<Rect>) {
	if Id == PanelId::START {
		let kind = host::leading_kind(Cx);
		let rect = if kind == Kind::Middle { host::start_anchor(Cx) } else { host::current_glass_rect(kind, Cx) };
		(kind, rect)
	} else {
		(kind, host::current_glass_rect(kind, Cx))
	}
}

fn refit(Id: PanelId, Size: Option<(f32, f32)>, Cx: &mut App) {

	let Some(P) = Cx.try_global::<PanelHost>() else { return };
	if P.open != Some(Id) {
		return;
	}
	let Some(slot) = P.slot(Id) else { return };
	let (kind, Side, Hwnd, Hooks) = (slot.kind, slot.side, slot.hwnd, slot.hooks.clone());
	let (kind, Anchor) = panel_anchor(Id, kind, Cx);
	let Island = host::island_glass(kind, Cx).unwrap_or_else(|| slot.island.clone());
	let Some((Scale, Work)) = host::monitor_work(Cx) else { return };
	let Some(Glass) = Anchor else { return };
	let Size = Size.unwrap_or_else(|| Hooks.size(Cx));
	let GrowCfg = grow_host::cfg_of(Id, Cx);
	if let Some(Cfg) = GrowCfg
		&& !grow_host::fits(Cfg, Glass, centred_for_start(kind, geo::place_on_edge(Glass, Size, Scale, Side, Work, host::dock_edge(Cx)), Work, Cx), Scale, Cx)
	{
		Cx.defer(|Cx| close(CloseCause::LayoutChanged, Cx));
		return;
	}
	let PanelRect = placed(kind, Glass, GrowCfg.map_or(Size, |Cfg| grow_host::panel_size(Cfg, Size)), Scale, Side, Work, GrowCfg.is_some(), Cx);
	let Grown = GrowCfg.and_then(|Cfg| {
		let Dark = panel(Cx).is_none_or(|P| P.dark);
		grow_host::prepare(grow_host::Prep { id: Id, cfg: Cfg, side: Side, island_glass: Glass, panel: PanelRect, hwnd: Hwnd, island: Island, dark: Dark, scale: Scale }, Cx)
	});
	let rect = Grown.unwrap_or(PanelRect);
	let Content = content_of(Id, Grown, PanelRect, Side);
	let P = Cx.global::<PanelHost>();
	if P.rect == rect && P.content == Content {
		return;
	}
	let Moved = P.rect != rect;
	{
		let P = Cx.global_mut::<PanelHost>();
		P.rect = rect;
		P.content = Content;
	}
	if Moved {
		let Overflow = Id == OVERFLOW;
		let IslandAbove = if Overflow { None } else { Grown.and_then(|_| grow_host::island_to_raise(Cx)) };
		let Resend = Grown.and_then(|_| grow_host::after_move(Cx));
		Cx.spawn(async move |_| {
			if Overflow {
				geo::reposition(Hwnd, rect);
			} else {
				geo::show_at(Hwnd, rect);
				if let Some(Island) = IslandAbove {
					fw_win::dock::island::raise(Island);
				}
			}
			if let Some(Resend) = Resend {
				Resend();
			}
		})
		.detach();
	} else if let Some(Resend) = Grown.and_then(|_| grow_host::after_move(Cx)) {
		Cx.spawn(async move |_| Resend()).detach();
	}
	if Grown.is_some() {
		Cx.defer(move |Cx| redraw(Id, Cx));
	}

}

pub fn redraw(Id: PanelId, Cx: &mut App) {

	let Some(Hooks) = panel(Cx).and_then(|P| P.slot(Id)).map(|s| s.hooks.clone()) else { return };
	Hooks.redraw(Cx);

}

#[derive(Clone, Copy)]
struct MenuHold {
	since: Instant,
	held: isize,
	seen_menu: bool,
	own_menu: bool,
	menus_only: bool,
}

pub fn hold_for_menu(Cx: &mut App) {
	if let Some(P) = Cx.try_global::<PanelHost>()
		&& P.open.is_some()
	{
		Cx.global_mut::<PanelHost>().menu_hold = Some(MenuHold { since: Instant::now(), held: 0, seen_menu: false, own_menu: false, menus_only: false });
	}
}

const LEFT_MENU_WAIT_MS: u64 = 700;

pub fn hold_for_left_click(Cx: &mut App) {
	if let Some(P) = Cx.try_global::<PanelHost>()
		&& P.open.is_some()
	{
		Cx.global_mut::<PanelHost>().menu_hold = Some(MenuHold { since: Instant::now(), held: 0, seen_menu: false, own_menu: false, menus_only: true });
	}
}

fn watch_once(Serial: u64, Cx: &mut App) -> bool {

	let Some(P) = Cx.try_global::<PanelHost>() else { return false };
	let Some(Open) = P.open.filter(|_| P.serial == Serial) else { return false };
	let Some(slot) = P.slot(Open) else { return false };
	if crate::snip::active(Cx) {
		Cx.global_mut::<PanelHost>().mouse_was_down = geo::any_button_down();
		return true;
	}
	let (Hwnd, kind, SlotWindow) = (slot.hwnd, slot.kind, slot.window);
	let (rect, OpenedAt, BeenFront, WasDown) = (P.rect, P.opened_at, P.been_front, P.mouse_was_down);
	let rect = grow_host::visible_rect(Cx).unwrap_or(rect);
	grow_host::keep_island_above(Cx);
	let Keep = panel_anchor(Open, kind, Cx).1.unwrap_or_default();
	let Fg = fw_win::dock::foreground_root();
	let Front = Fg == Hwnd;
	let Down = geo::any_button_down();
	if geo::is_minimized(Hwnd) && fw_win::stayup::bring_back(Hwnd) {
		let P = Cx.global_mut::<PanelHost>();
		P.been_front |= Front;
		P.mouse_was_down = Down;
		return true;
	}
	if crate::fluent_menu::is_open_for(SlotWindow, Cx) {
		let P = Cx.global_mut::<PanelHost>();
		P.mouse_was_down = Down;
		P.opened_at = Instant::now()
			.checked_sub(Duration::from_millis(geo::FOREGROUND_GRACE_MS.saturating_sub(300)))
			.unwrap_or_else(Instant::now);
		P.been_front = false;
		return true;
	}
	let At = geo::cursor();
	let OnStartCorner = kind == Kind::Left && At.is_some_and(|(X, Y)| fw_win::dock::corners::hit(host::active(Cx).0, fw_win::dock::corners::Corner::Start, X, Y));
	let Outside = !OnStartCorner && At.is_some_and(|C| geo::outside_click(WasDown, Down, C, rect, Keep));
	{
		let P = Cx.global_mut::<PanelHost>();
		P.been_front |= Front;
		P.mouse_was_down = Down;
	}
	if Fg != 0 && Fg != Hwnd && fw_win::dock::fullscreen::is_capture_window(Fg) {
		return true;
	}
	if Outside {
		close(CloseCause::ClickOutside, Cx);
		return false;
	}
	if let Some(H) = Cx.try_global::<PanelHost>().and_then(|P| P.menu_hold) {
		let Candidate = if H.held != 0 { H.held } else { Fg };
		let InMenu = Candidate != 0 && Candidate != Hwnd && geo::in_menu_mode(Candidate);
		let MovedToMenu = H.held != 0 && Fg != 0 && Fg != Hwnd && Fg != H.held && geo::is_menu_like(Fg);
		match geo::menu_hold(Hwnd, Fg, H.held, H.since.elapsed().as_millis() as u64, H.seen_menu, InMenu, MovedToMenu) {
			geo::HoldStep::Waiting => return true,
			geo::HoldStep::Held(W)
				if H.menus_only
					&& !(H.seen_menu || InMenu || H.own_menu || geo::is_left_click_menu(W))
					&& H.since.elapsed() >= Duration::from_millis(LEFT_MENU_WAIT_MS) =>
			{
				log::warn!("tray panel: a left click's program took the foreground ({W:#x}) and showed no menu in {LEFT_MENU_WAIT_MS} ms");
				Cx.global_mut::<PanelHost>().menu_hold = None;
			}
			geo::HoldStep::Held(W) => {
				let MenuWindow = if H.menus_only { geo::is_left_click_menu(W) } else { geo::is_menu_like(W) };
				let OwnMenu = H.own_menu || MenuWindow;
				if H.menus_only && W != H.held {
					log::warn!("tray panel: a left click's hold follows {W:#x} (menu window {MenuWindow}, classic menu {InMenu})");
				}
				Cx.global_mut::<PanelHost>().menu_hold = Some(MenuHold { since: H.since, held: W, seen_menu: H.seen_menu || InMenu, own_menu: OwnMenu, menus_only: H.menus_only });
				return true;
			}
			geo::HoldStep::MenuDone => {
				close(CloseCause::Chosen, Cx);
				return false;
			}
			geo::HoldStep::Over if H.own_menu => {
				close(CloseCause::Chosen, Cx);
				return false;
			}
			geo::HoldStep::Over => Cx.global_mut::<PanelHost>().menu_hold = None,
		}
	}
	if geo::lost_foreground(Hwnd, Fg, BeenFront || Front, OpenedAt.elapsed().as_millis() as u64) {
		close(CloseCause::ForegroundLost, Cx);
		return false;
	}
	true

}

pub fn close(Cause: CloseCause, Cx: &mut App) {

	let Some(P) = Cx.try_global::<PanelHost>() else { return };
	let Some(Id) = P.open else { return };
	let Some(slot) = P.slot(Id) else { return };
	let (Hwnd, Hooks) = (slot.hwnd, slot.hooks.clone());
	let (Previous, Left) = (P.previous, host::left_island_on(host::active(Cx), Cx).or_else(|| P.left.clone()));
	let Forced = matches!(Cause, CloseCause::LayoutChanged | CloseCause::FullScreen);
	if Forced {
		host_global(Cx).after = None;
	}
	let Wait = if !grow_host::active_for(Id, Cx) {
		None
	} else if Forced {
		grow_host::abort(Cx);
		Some(0)
	} else {
		grow_host::begin_close(Cx)
	};
	let WasGrown = Wait.is_some();
	let Animate = crate::settings::animations() && !(Forced && WasGrown);
	{
		let P = Cx.global_mut::<PanelHost>();
		P.open = None;
		P.serial += 1;
		P.watcher = None;
		P.typed.clear();
	}
	let Mine = host_global(Cx).close_seqs.bump(Id);
	if let Some(Left) = Left {
		Left.update(Cx, |L, Cx| if Id == PanelId::START { L.panel_changed(false, Cx) } else { Cx.notify() });
	}
	Hooks.on_close(Cx);
	let Restore = Cause.restores_foreground();
	let WaitMs = match Wait {
		Some(Ms) => u64::from(Ms),
		None if Animate => u64::from(geo::ANIM_MS) + 20,
		None => 0,
	};
	Cx.spawn(async move |Cx| {
		if WaitMs > 0 {
			Cx.background_executor().timer(Duration::from_millis(WaitMs)).await;
		}
		let Stale = Cx.update(|Cx| panel(Cx).is_some_and(|P| P.open == Some(Id) || !P.close_seqs.is_latest(Id, Mine)));
		if Stale {
			return;
		}
		let Fg = fw_win::dock::foreground_root();
		geo::hide(Hwnd);
		let HandingOver = Cx.update(|Cx| {
			Hooks.on_hidden(Cx);
			if WasGrown {
				grow_host::finish(Id, Cx);
			}
			let Waiting = panel(Cx).is_some_and(|P| P.after.is_some());
			let Ours = Waiting && host_global(Cx).previous_hint.is_none();
			if Ours {
				host_global(Cx).previous_hint = Some((Previous, Instant::now()));
			}
			open_waiting(Cx);
			let opened = panel(Cx).is_some_and(|P| P.open.is_some());
			if Ours && !opened {
				host_global(Cx).previous_hint = None;
			}
			grow_panels::hands_keyboard_on(Waiting, opened)
		});
		if Restore && !HandingOver && let Some(Target) = geo::restore_to(Previous, Fg, Hwnd, geo::exists(Previous)) {
			geo::give_back(Target);
		}
	})
	.detach();

}

fn put_away_now(Id: PanelId, Cx: &mut App) {

	let Some(slot) = panel(Cx).and_then(|P| P.slot(Id)) else { return };
	let (Hwnd, Hooks) = (slot.hwnd, slot.hooks.clone());
	{
		let P = Cx.global_mut::<PanelHost>();
		P.open = None;
		P.watcher = None;
		P.typed.clear();
	}
	start_state_changed(Id, false, Cx);
	Hooks.on_close(Cx);
	if grow_host::active_for(Id, Cx) {
		grow_host::abort(Cx);
	}
	geo::hide(Hwnd);
	Hooks.on_hidden(Cx);

}

fn start_state_changed(Id: PanelId, Open: bool, Cx: &mut App) {

	if Id != PanelId::START {
		return;
	}
	let Some(Left) = host::left_island_on(host::active(Cx), Cx).or_else(|| panel(Cx).and_then(|P| P.left.clone())) else { return };
	Left.update(Cx, |L, Cx| L.panel_changed(Open, Cx));
	if host::leading_kind(Cx) == Kind::Middle {
		super::thin::task_changed();
	}

}

pub fn shutdown(Cx: &mut App) {

	super::app_menu::shutdown(Cx);
	super::island_menu::shutdown(Cx);
	super::sys_menu::shutdown(Cx);
	super::hover_preview::shutdown(Cx);
	super::tray_tip::shutdown(Cx);
	super::tray_strip::shutdown(Cx);
	if !Cx.has_global::<PanelHost>() {
		return;
	}
	let P = Cx.remove_global::<PanelHost>();
	for s in &P.slots {
		s.hooks.remove(Cx);
	}

}

#[cfg(test)]
mod expanded_panel_tests {
	use super::{CALENDAR, EJECT, NOTIFICATIONS, OVERFLOW, PanelId, Rect, Side, grown_content};

	#[test]
	fn expanded_right_panels_fill_each_monitor_and_tray_overflow_keeps_its_grid() {
		for (Left, GlassWidth, Scale) in [(0, 1116, 2.0_f32), (-700, 680, 1.25_f32)] {
			let Glass = Rect::from_xywh(Left, 120, GlassWidth, 540);
			for (panel_id, PreferredWidth) in [(CALENDAR, 340.0), (NOTIFICATIONS, 380.0), (PanelId::CONTROL_CENTRE, 360.0), (EJECT, 300.0)] {
				let Width = (PreferredWidth * Scale).round() as i32;
				let Panel = Rect::from_xywh(Glass.right - Width, 130, Width, 410);
				assert_eq!(grown_content(panel_id, Glass, Panel, Side::Right), Rect::from_xywh(Left, 130, GlassWidth, 410));
			}
			let OverflowWidth = (232.0 * Scale).round() as i32;
			let Overflow = Rect::from_xywh(Glass.right - OverflowWidth, 130, OverflowWidth, 180);
			assert_eq!(grown_content(OVERFLOW, Glass, Overflow, Side::Right), Overflow);
			let LeftPanel = Rect::from_xywh(Left, 130, OverflowWidth, 180);
			assert_eq!(grown_content(PanelId::START, Glass, LeftPanel, Side::Left), LeftPanel);
		}
	}
}

pub fn only_panels_left(Cx: &App) -> bool {

	let mut Mine: Vec<WindowId> = panel(Cx).map(|P| P.slots.iter().map(|s| s.window).collect()).unwrap_or_default();
	Mine.extend(super::app_menu::window_ids(Cx));
	Mine.extend(super::island_menu::window_ids(Cx));
	Mine.extend(super::sys_menu::window_ids(Cx));
	Mine.extend(super::hover_preview::window_ids(Cx));
	Mine.extend(super::tray_tip::window_ids(Cx));
	Mine.extend(super::lang_hint::window_ids(Cx));
	let Open: Vec<WindowId> = Cx.windows().iter().map(|W| W.window_id()).collect();
	crate::shell::cover::only_these_left(&Open, &Mine, &crate::shell::cover::window_ids(Cx))

}

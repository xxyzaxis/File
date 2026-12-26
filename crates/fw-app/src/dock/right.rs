use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::clock::{self, ClockLines};
use fw_win::dock::monitors::Content;
use fw_win::dock::panel as geo;
use fw_win::dock::status_order::{self, Status};
use fw_win::dock::tray_strip::{self as ts, PointerButton, Press, Step};
use fw_win::sysstatus::netspeed;
use fw_win::sysstatus::network::NetworkSnapshot;

use super::backdrop::IslandGlass;
use super::host::{Kind, MonId};
use super::look::Palette;
use super::net_speed;
use super::plan;

const DESKTOP_HOLD: Duration = Duration::from_millis(700);

pub struct RightIsland {
	glass: Rc<RefCell<IslandGlass>>,
	mon: MonId,
	content: Content,
	lines: ClockLines,
	seconds: bool,
	clock_task: Option<Task<()>>,
	reported: f32,
	tray_extra: f32,
	focus: Option<FocusHandle>,
	drives_read: bool,
	status_press: Option<StatusPress>,
	lang: fw_win::inputlang::Current,
	tip_on: Option<OwnTip>,
	desktop_hold: Option<Task<()>>,
	ime_icons: std::collections::HashMap<String, Option<std::sync::Arc<RenderImage>>>,
	vol_rest: f32,
	speed: Option<net_speed::Texts>,
	speed_task: Option<Task<()>>,
}

struct StatusPress {
	which: Status,
	press: Press,
	target: Option<usize>,
}

const STATUS_GLYPH: f32 = 18.0;
const BELL_BADGE_H: f32 = 14.0;

const BELL_BADGE_TEXT: f32 = 10.0;
const BELL_BADGE_TOP: f32 = 0.0;
const BELL_BADGE_RIGHT: f32 = 0.0;
const BELL_BADGE_MAX: usize = 99;

const STATUS_POLL: Duration = Duration::from_millis(16);

const DRIVES_EVERY: Duration = Duration::from_secs(3);

const LANG_EVERY: Duration = Duration::from_millis(350);
const LANG_IDLE: Duration = Duration::from_secs(5);
const LANG_ROUND: Duration = Duration::from_secs(10);

const SPEED_EVERY: Duration = Duration::from_secs(1);

impl RightIsland {
	pub fn new(Glass: Rc<RefCell<IslandGlass>>, Mon: MonId, Lines: ClockLines, Content: Content, Cx: &mut Context<Self>) -> Self {

		let Reported = if Mon.is_home() { plan::right_width(&Lines) } else { plan::right_width_secondary(plan::clock_width(&Lines), Content.bell) };
		if Mon.is_home() {
			Cx.spawn(async move |This, Cx| {
				loop {
					let Drives = Cx.background_executor().spawn(async { super::eject_view::read_drives() }).await;
					if This.update(Cx, |Me, Cx| Me.set_drives(Drives, Cx)).is_err() {
						break;
					}
					Cx.background_executor().timer(DRIVES_EVERY).await;
				}
			})
			.detach();
			Cx.spawn(async move |This, Cx| {
				let mut Last = fw_win::inputlang::Current::default();
				loop {
					let (Prev, Timers) = (Last.clone(), Cx.background_executor().clone());
					let Now = Cx
						.background_executor()
						.spawn(async move {
							let (Began, mut empty) = (std::time::Instant::now(), 0);
							loop {
								let mut Now = read_language();
								empty = if Now.no_window { empty + 1 } else { 0 };
								Now.no_window = empty >= 2;
								let Same = Now.no_window == Prev.no_window && Now.layouts == Prev.layouts && Now.methods == Prev.methods && Now.has_ime == Prev.has_ime && ((Now.code == Prev.code && Now.ime == Prev.ime && Now.mode == Prev.mode && Now.ime_layout == Prev.ime_layout && Now.tool == Prev.tool) || Now.code.is_empty());
								if !Same || Began.elapsed() >= LANG_ROUND {
									return Now;
								}
								Timers.timer(if Now.shown() { LANG_EVERY } else { LANG_IDLE }).await;
							}
						})
						.await;
					let Ok(Kept) = This.update(Cx, |Me, Cx| Me.set_language(Now, Cx)) else { break };
					Last = Kept;
				}
			})
			.detach();
		}
		let mut Island = RightIsland { glass: Glass, mon: Mon, content: Content, lines: Lines, seconds: clock_seconds_on(Cx), clock_task: None, reported: Reported, tray_extra: 0.0, focus: None, drives_read: false, status_press: None, lang: Default::default(), vol_rest: 0.0, tip_on: None, desktop_hold: None, ime_icons: Default::default(), speed: None, speed_task: None };
		Cx.observe_global::<super::sysstate::SysState>(|_, Cx| Cx.notify()).detach();
		Island.start_clock(Cx);
		Island.network_speed_changed(Cx);
		Island

	}

	fn start_clock(&mut self, Cx: &mut Context<Self>) {

		let Seconds = self.seconds;
		self.clock_task = Some(Cx.spawn(async move |This, Cx| {
			loop {
				let Now = clock::local_time();
				let Wait = if Seconds { super::cal_view::ms_to_next_second(Now.millisecond) + 5 } else { u64::from(clock::ms_until_next_minute(&Now)) + 50 };
				Cx.background_executor().timer(Duration::from_millis(Wait)).await;
				if This.update(Cx, |Me, Cx| Me.refresh_clock(Cx)).is_err() {
					break;
				}
			}
		}));

	}

	pub fn clock_setting_changed(&mut self, Cx: &mut Context<Self>) {

		let Seconds = clock_seconds_on(Cx);
		if Seconds != self.seconds {
			self.seconds = Seconds;
			self.start_clock(Cx);
		}
		self.refresh_clock(Cx);

	}

	pub fn network_speed_changed(&mut self, Cx: &mut Context<Self>) {

		let On = self.mon.is_home() && net_speed::on(Cx);
		if On == self.speed_task.is_some() {
			return;
		}
		self.speed_task = On.then(|| Self::follow_speed(Cx));
		if !On {
			self.set_speed(None, Cx);
		}

	}

	fn follow_speed(Cx: &mut Context<Self>) -> Task<()> {
		Cx.spawn(async move |This, Cx| {
			let mut Last = None;
			loop {
				let Seen = This.update(Cx, |Me, Cx| {
					let Hidden = Cx.try_global::<crate::settings::Settings>().is_some_and(|s| status_order::is_hidden(&s.dock_status_hidden, Status::Network));
					!Hidden && !super::host::dock_away_on(Me.mon, Cx)
				});
				let Ok(Seen) = Seen else { break };
				let Now = if Seen { Cx.background_executor().spawn(async { netspeed::read() }).await } else { None };
				let Rate = Last.as_ref().zip(Now.as_ref()).and_then(|(A, B)| netspeed::rate(A, B));
				if (Rate.is_some() || (Seen && Now.is_none())) && This.update(Cx, |Me, Cx| Me.set_speed(Rate, Cx)).is_err() {
					break;
				}
				Last = Now;
				Cx.background_executor().timer(SPEED_EVERY).await;
			}
		})
	}

	fn set_speed(&mut self, Rate: Option<netspeed::Rate>, Cx: &mut Context<Self>) {

		let Speed = Rate.map(net_speed::Texts::of);
		if Speed != self.speed {
			self.speed = Speed;
			self.drives_changed(Cx);
			self.refresh_tip(Status::Network, Cx);
		}

	}

	fn refresh_tip(&self, Which: Status, Cx: &mut Context<Self>) {
		if self.tip_on == Some(OwnTip::Status(Which))
			&& let Some(Anchor) = self.own_anchor(OwnTip::Status(Which), Cx)
			&& geo::cursor().is_some_and(|(X, Y)| Anchor.rect.contains(X, Y))
		{
			Cx.defer(move |Cx| super::tray_tip::update(Some(Anchor), Cx));
		}
	}

	fn set_language(&mut self, mut Now: fw_win::inputlang::Current, Cx: &mut Context<Self>) -> fw_win::inputlang::Current {

		if Now.code.is_empty() && Now.shown() {
			Now.code = self.lang.code.clone();
			Now.ime = self.lang.ime.clone();
			Now.mode = self.lang.mode;
			Now.ime_layout = self.lang.ime_layout;
			Now.tool = self.lang.tool.clone();
			Now.no_window |= self.lang.no_window;
			if Now.no_window && Now.ime_layout {
				(Now.ime, Now.mode) = (String::new(), None);
			}
		}
		if let Some(Tool) = Now.tool.clone()
			&& !self.ime_icons.contains_key(&Tool.clsid)
		{
			self.ime_icons.insert(Tool.clsid.clone(), None);
			Cx.spawn(async move |This, Cx| {
				let Bgra = Cx
					.background_executor()
					.spawn(async move {
						let (File, Index) = Tool.icon.clone()?;
						super::icons::load_bgra(&[fw_win::dock::IconSource::Resource { file: File, index: Index }], 32u32)
					})
					.await;
				let _ = This.update(Cx, |Me, Cx| {
					if let Some(Img) = Bgra.and_then(super::icons::to_image) {
						Me.ime_icons.insert(Tool.clsid.clone(), Some(Img));
						Cx.notify();
					}
				});
			})
			.detach();
		}
		if Now != self.lang {
			if !Now.code.is_empty() && !self.lang.code.is_empty() && Now.code != self.lang.code {
				let Code = Now.code.clone();
				Cx.defer(move |Cx| super::hyperisland::sources::push(fw_win::dock::hyperisland::Activity::Language { code: Code }, Cx));
			}
			self.lang = Now;
			self.drives_changed(Cx);
			self.refresh_tip(Status::ImeMode, Cx);
		}
		self.lang.clone()

	}

	fn toggle_ime(&mut self, Cx: &mut Context<Self>) {
		Cx.spawn(async move |This, Cx| {
			let Now = Cx.background_executor().spawn(async { (fw_win::inputlang::toggle_foreground_ime(), read_language()) }).await;
			if !Now.0 {
				log::info!("dock: the IME was not turned on or off (no window in front, no IME, or it did not answer)");
			}
			let _ = This.update(Cx, |Me, Cx| Me.set_language(Now.1, Cx));
		})
		.detach();
	}

	fn status_buttons(&self, Cx: &App) -> Vec<Status> {

		if !self.mon.is_home() {
			return Vec::new();
		}
		let (Removable, Languages, Mode) = (!super::eject_view::drives(Cx).is_empty(), self.lang.languages(), !self.lang.ime.is_empty() || self.ime_off());
		let List = match Cx.try_global::<crate::settings::Settings>() {
			Some(s) => status_order::drawn(&s.dock_status_order, &s.dock_status_hidden, Removable, Languages, Mode, super::sysstate::has_battery(Cx)),
			None => status_order::drawn(&[], &[], Removable, Languages, Mode, super::sysstate::has_battery(Cx)),
		};
		let Buttons = fw_win::trayhost::own_icons::OwnButtons {
			volume: List.contains(&Status::Volume),
			network: List.contains(&Status::Network),
			power: List.contains(&Status::Battery),
		};
		super::tray_feed::set_buttons_shown(Buttons, List.contains(&Status::Security));
		List

	}

	fn ime_off(&self) -> bool {
		self.lang.no_window && self.lang.ime_layout
	}

	fn lang_icon(&self) -> Option<std::sync::Arc<RenderImage>> {
		self.lang.tool.as_ref().and_then(|T| self.ime_icons.get(&T.clsid).cloned().flatten())
	}

	fn set_drives(&mut self, Drives: Vec<(char, String)>, Cx: &mut Context<Self>) {

		if self.drives_read {
			let Before: Vec<char> = super::eject_view::drives(Cx).iter().map(|(L, _)| *L).collect();
			for (Letter, _) in Drives.iter().filter(|(L, _)| !Before.contains(L)) {
				crate::shell::autoplay::arrived(*Letter);
			}
		}
		let Changed = super::eject_view::set_drives(Drives, Cx);
		if Changed || !self.drives_read {
			self.drives_read = true;
			self.drives_changed(Cx);
		}

	}

	fn status_geo(&self, Cx: &App) -> Option<(i32, i32, i32, fw_win::dock::layout::Rect)> {

		let Glass = fw_win::dock::layout::edge_axes(super::host::current_glass_rect_on(self.mon, Kind::Right, Cx)?, super::host::dock_edge(Cx));
		let Unit = super::host::side_unit_on(self.mon, Cx)?;
		let U = |V: f32| fw_win::dock::layout::px(V, Unit);
		Some((Glass.left + U(plan::SIDE_PAD + self.tray_extra), U(plan::BUTTON + plan::RIGHT_GAP), U(plan::BUTTON), Glass))

	}

	fn status_target(&self, Cursor: (i32, i32), Cx: &App) -> Option<usize> {

		let Cursor = if super::host::vertical(Cx) { (Cursor.1, Cursor.0) } else { Cursor };
		let (First, step, Button, Glass) = self.status_geo(Cx)?;
		let Near = Cursor.1 >= Glass.top - Glass.height() && Cursor.1 < Glass.bottom + Glass.height() && Cursor.0 >= Glass.left - step && Cursor.0 < Glass.right + step;
		let Unit = super::host::side_unit_on(self.mon, Cx)?;
		let Widths: Vec<i32> = self.status_widths(Cx).iter().map(|w| fw_win::dock::layout::px(*w, Unit)).collect();
		Near.then(|| status_order::drop_index(First, step - Button, &Widths, Cursor.0))

	}

	fn status_hit(&self, Which: Status, Cursor: (i32, i32), Cx: &App) -> bool {

		let Cursor = if super::host::vertical(Cx) { (Cursor.1, Cursor.0) } else { Cursor };
		let Some((First, step, Button, Glass)) = self.status_geo(Cx) else { return false };
		let Some(I) = self.status_buttons(Cx).iter().position(|s| *s == Which) else { return false };
		let Some(Unit) = super::host::side_unit_on(self.mon, Cx) else { return false };
		let Widths = self.status_widths(Cx);
		let Extra = |w: f32| fw_win::dock::layout::px(w - plan::BUTTON, Unit);
		let Left = First + I as i32 * step + Widths[..I].iter().map(|w| Extra(*w)).sum::<i32>();
		fw_win::dock::layout::Rect::from_xywh(Left, Glass.top + (Glass.height() - Button) / 2, Button + Extra(Widths[I]), Button).contains(Cursor.0, Cursor.1)

	}

	fn status_widths(&self, Cx: &App) -> Vec<f32> {

		let Block = battery_block_wide(Cx);
		let Speed = self.speed.is_some() && !super::host::vertical(Cx);
		self.status_buttons(Cx)
			.iter()
			.map(|s| match s {
				Status::Battery if Block => plan::BATTERY_BLOCK_BUTTON,
				Status::Network if Speed => net_speed::button_width(),
				_ => plan::BUTTON,
			})
			.collect()

	}

	fn status_down(&mut self, Which: Status, Count: usize, Cx: &mut Context<Self>) {

		if self.status_press.is_some() {
			return;
		}
		let Some(At) = geo::cursor() else { return };
		self.status_press = Some(StatusPress { which: Which, press: Press { button: PointerButton::Left, count: Count, at: At, dragging: false }, target: None });
		Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(STATUS_POLL).await;
				if !This.update(Cx, |Me, Cx| Me.status_poll(Cx)).unwrap_or(false) {
					break;
				}
			}
		})
		.detach();

	}

	fn status_poll(&mut self, Cx: &mut Context<Self>) -> bool {

		let Some(mut Sp) = self.status_press.take() else { return false };
		let Cursor = geo::cursor().unwrap_or(Sp.press.at);
		let Scale = super::host::home_work(Cx).map_or(1.0, |(s, _)| s);
		match ts::step(&mut Sp.press, Cursor, geo::any_button_down(), Scale) {
			Step::Idle => {
				self.status_press = Some(Sp);
				true
			}
			step @ (Step::DragBegan | Step::DragMove) => {
				let Target = self.status_target(Cursor, Cx);
				if step == Step::DragBegan || Target != Sp.target {
					Cx.notify();
				}
				Sp.target = Target;
				self.status_press = Some(Sp);
				true
			}
			Step::Released { dragged: Dragged } => {
				if Dragged {
					let New = self.status_target(Cursor, Cx).and_then(|Insert| {
						let Saved = Cx.try_global::<crate::settings::Settings>().map(|s| s.dock_status_order.clone()).unwrap_or_default();
						status_order::dropped(&Saved, &self.status_buttons(Cx), Sp.which, Insert)
					});
					if let Some(New) = New {
						crate::settings::update(Cx, move |s| s.dock_status_order = New);
					}
				} else if self.status_hit(Sp.which, Cursor, Cx) {
					if Sp.which == Status::Language {
						self.open_methods_menu(Cx);
					} else if Sp.which == Status::ImeMode {
						self.toggle_ime(Cx);
					} else {
						run_status(Sp.which, Cx);
					}
				}
				Cx.notify();
				false
			}
		}

	}

	pub fn drives_changed(&mut self, Cx: &mut Context<Self>) {

		let w = self.wanted_width(Cx);
		if (w - self.reported).abs() > 0.5 {
			self.reported = w;
			super::host::set_width(self.mon, Kind::Right, w, Cx);
		}
		Cx.notify();

	}

	fn wanted_width(&self, Cx: &App) -> f32 {

		if super::host::vertical(Cx) {
			let Buttons = self.status_buttons(Cx).len();
			let status = plan::status_block(Buttons);
			let Clock = plan::vertical_height(&self.lines, self.clock_room(Cx)).max(plan::CLOCK_H);
			return 2.0 * plan::SIDE_PAD + status + Clock + self.tray_extra + if self.content.bell { plan::RIGHT_GAP + plan::BUTTON } else { 0.0 } + if self.mon.is_home() && show_desktop_on(Cx) { plan::SHOW_DESKTOP_EXTRA } else { 0.0 };
		}
		if self.mon.is_home() {
			plan::right_width_with(&self.lines, &self.status_widths(Cx)) + self.tray_extra + if show_desktop_on(Cx) { plan::SHOW_DESKTOP_EXTRA } else { 0.0 }
		} else {
			plan::right_width_secondary(plan::clock_width(&self.lines), self.content.bell)
		}

	}

	fn clock_room(&self, Cx: &App) -> f32 {

		let h = if Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_unified && s.dock_thin_when_maximized) {
			fw_win::dock::thin::THIN_HEIGHT
		} else {
			super::host::side_height_on(self.mon, Cx)
		};
		plan::vertical_room(h)

	}

	fn vertical_clock_h(&self, Cx: &App) -> f32 {
		plan::vertical_height(&self.lines, self.clock_room(Cx)).max(plan::CLOCK_H)
	}

	fn sync_content(&mut self, Cx: &App) -> bool {

		let Content = super::host::content_on(self.mon, Cx);
		std::mem::replace(&mut self.content, Content) != Content

	}

	pub fn refresh_clock(&mut self, Cx: &mut Context<Self>) {

		let Lines = clock_lines(self.seconds, Cx);
		if Lines != self.lines {
			self.lines = Lines;
			let w = self.wanted_width(Cx);
			if (w - self.reported).abs() > 0.5 {
				self.reported = w;
				super::host::set_width(self.mon, Kind::Right, w, Cx);
			}
			Cx.notify();
		}

	}

	pub fn set_tray_extra(&mut self, Extra: f32, Cx: &mut Context<Self>) {

		if (Extra - self.tray_extra).abs() < 0.01 {
			return;
		}
		self.tray_extra = Extra;
		let w = self.wanted_width(Cx);
		if (w - self.reported).abs() > 0.5 {
			self.reported = w;
			super::host::set_width(self.mon, Kind::Right, w, Cx);
		}
		Cx.notify();

	}

	fn right_click(&mut self, At: Point<Pixels>, Shift: bool, Cx: &mut Context<Self>) {

		let Spot = if Shift {
			super::island_menu::Spot::Glass
		} else {
			let Some(Spot) = self.spot_at(At, true, Cx) else { return };
			if Spot == super::island_menu::Spot::Status(Status::Volume) && !volume_right_click_opens_menu(Cx) {
				return;
			}
			Spot
		};
		let Some((X, _)) = geo::cursor() else { return };
		let Offered = if self.mon.is_home() { super::island_menu::offered(self.lang.shown(), super::sysstate::has_battery(Cx)) } else { Vec::new() };
		let Tray = self.mon.is_home() && super::tray_strip::shape(Cx).is_some();
		let Req = super::island_menu::MenuRequest { kind: Kind::Right, spot: Spot, mon: self.mon, offered: Offered, tray: Tray, anchor_x: X as f32, glass: self.glass.clone(), ime: None };
		if Spot == super::island_menu::Spot::Status(Status::ImeMode) {
			Cx.spawn(async move |_, Cx| {
				let Ime = Cx
					.background_executor()
					.spawn(async {
						let Tools = fw_win::inputlang::ime_tools();
						let Active = fw_win::inputlang::active_tool(&Tools);
						let Tools = match Active {
							Some(I) => Tools.into_iter().skip(I).take(1).collect(),
							None => Tools,
						};
						super::island_menu::ImeMenu { target: fw_win::inputlang::japanese_ime_of_foreground(), tools: Tools, ..Default::default() }
					})
					.await;
				Cx.update(|Cx| super::island_menu::open(super::island_menu::MenuRequest { ime: Some(Ime), ..Req }, Cx));
			})
			.detach();
			return;
		}
		super::island_menu::open(Req, Cx);

	}

	fn open_methods_menu(&mut self, Cx: &mut Context<Self>) {

		let Some((X, _)) = geo::cursor() else { return };
		let Spot = super::island_menu::Spot::Status(Status::Language);
		let Offered = if self.mon.is_home() { super::island_menu::offered(self.lang.shown(), super::sysstate::has_battery(Cx)) } else { Vec::new() };
		let Tray = self.mon.is_home() && super::tray_strip::shape(Cx).is_some();
		let Req = super::island_menu::MenuRequest { kind: Kind::Right, spot: Spot, mon: self.mon, offered: Offered, tray: Tray, anchor_x: X as f32, glass: self.glass.clone(), ime: None };
		Cx.spawn(async move |_, Cx| {
			let Ime = Cx
				.background_executor()
				.spawn(async move {
					use fw_win::inputlang as il;
					let Tools = il::methods_of(&il::layouts(), &il::ime_tools(), il::layout_name);
					let Active = il::of_foreground().and_then(|(_, Layout)| il::active_method(&Tools, Layout));
					let Icons: Vec<_> = Tools
						.iter()
						.map(|T| T.icon.clone().and_then(|(File, Index)| super::icons::load_bgra(&[fw_win::dock::IconSource::Resource { file: File, index: Index }], 32u32)))
						.collect();
					let Langs = Tools.iter().map(|T| il::language_name(T.lang)).collect();
					let Codes = Tools.iter().map(|T| if T.layout != 0 { il::code(T.layout) } else { String::new() }).collect();
					let Only = !Tools.is_empty();
					(super::island_menu::ImeMenu { target: None, tools: Tools, active: Active, switch: true, only: Only, icons: Vec::new(), langs: Langs, codes: Codes }, Icons)
				})
				.await;
			let (mut Ime, Icons) = Ime;
			Ime.icons = Icons.into_iter().map(|B| B.and_then(super::icons::to_image)).collect();
			Cx.update(|Cx| super::island_menu::open(super::island_menu::MenuRequest { ime: Some(Ime), ..Req }, Cx));
		})
		.detach();

	}

	fn left_down(&mut self, At: Point<Pixels>, Clicks: usize, Cx: &mut Context<Self>) {
		if Clicks == 2 && self.spot_at(At, false, Cx) == Some(super::island_menu::Spot::Glass) {
			crate::shell::keylayer::toggle_show_desktop();
		}
	}

	fn spot_at(&self, At: Point<Pixels>, ForMenu: bool, Cx: &App) -> Option<super::island_menu::Spot> {

		use super::island_menu::Spot;
		let K = super::host::side_size_on(self.mon, Cx);
		let [Ml, Mt, ..] = super::host::insets_on(self.mon, Kind::Right, Cx).margins;
		let Point = ((f32::from(At.x) - Ml) / K, (f32::from(At.y) - Mt) / K);
		let Point = if super::host::vertical(Cx) { (Point.1, Point.0) } else { Point };
		let (Width, Height) = (self.wanted_width(Cx), super::host::side_height_on(self.mon, Cx));
		let Controls = self.controls(Cx);
		if super::empty::side_is_empty(Width, Height, &Controls, Point) {
			return Some(Spot::Glass);
		}
		let Down = (Height - fw_win::dock::layout::SIDE_HEIGHT) / 2.0;
		let Hit = Controls.iter().position(|B| Point.0 >= B[0] && Point.0 < B[0] + B[2] && Point.1 >= B[1] + Down && Point.1 < B[1] + Down + B[3])?;
		if !self.mon.is_home() {
			return Some(if Hit == 0 { Spot::Clock } else { Spot::Bell });
		}
		let Shape = super::tray_strip::shape(Cx);
		let Visible = Shape.map_or(0, |s| s.visible);
		let HasChevron = Shape.is_some_and(|s| s.chevron);
		let Buttons = self.status_buttons(Cx);
		classify_home_hit(Hit, Visible, HasChevron, &Buttons, ForMenu)

	}

	fn controls(&self, Cx: &App) -> Vec<[f32; 4]> {

		let ClockWidth = if super::host::vertical(Cx) { self.vertical_clock_h(Cx) } else { plan::clock_width(&self.lines) };
		if self.mon.is_home() {
			let mut C = super::empty::right_controls_with(ClockWidth, super::tray_strip::shape(Cx), self.tray_extra, &self.status_widths(Cx));
			if show_desktop_on(Cx)
				&& let Some(Bell) = C.last().copied()
			{
				C.push([Bell[0] + Bell[2] + plan::RIGHT_GAP, 0.0, plan::SHOW_DESKTOP_W + plan::SIDE_PAD, super::host::side_height_on(self.mon, Cx)]);
			}
			C
		} else {
			super::empty::right_controls_secondary(ClockWidth, self.content.bell)
		}

	}

	fn drag_over_strip(&mut self, Over: bool, Cx: &mut Context<Self>) {

		if !Over {
			self.desktop_hold = None;
			return;
		}
		if self.desktop_hold.is_some() {
			return;
		}
		self.desktop_hold = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(DESKTOP_HOLD).await;
			let _ = This.update(Cx, |_, Cx| {
				if Cx.has_active_drag() {
					crate::shell::keylayer::toggle_show_desktop();
				}
			});
		}));

	}

	fn own_hover(&mut self, Which: OwnTip, On: bool, Cx: &mut Context<Self>) {

		if !On {
			self.tip_on = self.tip_on.filter(|T| *T != Which);
			Cx.spawn(async move |This, Cx| {
				let Still = This.update(Cx, |Me, _| Me.tip_on.is_some()).unwrap_or(false);
				if !Still {
					let _ = Cx.update(|Cx| super::tray_tip::hover(None, Cx));
				}
			})
			.detach();
			return;
		}
		self.tip_on = Some(Which);
		let Anchor = self.own_anchor(Which, Cx);
		super::tray_tip::hover(Anchor, Cx);

	}

	fn own_anchor(&self, Which: OwnTip, Cx: &App) -> Option<super::tray_tip::Anchor> {

		let Glass = fw_win::dock::layout::edge_axes(super::host::current_glass_rect_on(self.mon, Kind::Right, Cx)?, super::host::dock_edge(Cx));
		let Unit = super::host::side_unit_on(self.mon, Cx)?;
		let ClockW = if super::host::vertical(Cx) { self.vertical_clock_h(Cx) } else { plan::clock_width(&self.lines) };
		let (Controls, FirstButton) = if self.mon.is_home() {
			let Shape = super::tray_strip::shape(Cx);
			let Cells = Shape.map_or(0, |s| s.visible + usize::from(s.chevron));
			(super::empty::right_controls_with(ClockW, Shape, self.tray_extra, &self.status_widths(Cx)), Cells)
		} else {
			(super::empty::right_controls_secondary(ClockW, self.content.bell), 0)
		};
		let Buttons = self.status_buttons(Cx);
		let ClockIx = if self.mon.is_home() { FirstButton + Buttons.len() } else { 0 };
		let (Ix, Text) = match Which {
			OwnTip::Status(s) => (
				FirstButton + Buttons.iter().position(|B| *B == s)?,
				match s {
					Status::Battery => super::sysstate::battery_tip(Cx),
					Status::Network => network_tip(super::sysstate::network(Cx), self.speed.as_ref()),
					Status::Volume => volume_tip(fw_win::sysstatus::audio::snapshot().filter(|A| A.available).map(|A| (A.volume, A.muted))),
					Status::ImeMode if self.ime_off() => crate::t!("IME devre dışı").to_string(),
					Status::ImeMode => self.lang.mode.map_or_else(|| self.lang.ime.clone(), |M| super::island_menu::mode_name(M).to_string()),
					Status::Language if self.lang.ime_layout => self.lang.tool.as_ref().map_or_else(|| super::status_card::name(s).to_string(), |T| T.name.clone()),
					_ => super::status_card::name(s).to_string(),
				},
			),
			OwnTip::Clock => (ClockIx, fw_win::dock::clock::long_date().unwrap_or_else(|| self.lines.date.clone())),
			OwnTip::Bell => (ClockIx + 1, crate::t!("Bildirimler").to_string()),
			OwnTip::ShowDesktop => (ClockIx + 2, crate::t!("Masaüstünü göster").to_string()),
		};
		let B = match (Which, Controls.get(Ix).copied()) {
			(_, Some(B)) => B,
			(OwnTip::ShowDesktop, None) => {
				let Bell = Controls.last().copied()?;
				[Bell[0] + Bell[2] + plan::RIGHT_GAP, 0.0, plan::SHOW_DESKTOP_W + plan::SIDE_PAD, super::host::side_height_on(self.mon, Cx)]
			}
			_ => return None,
		};
		let D = |V: f32| fw_win::dock::layout::px(V, Unit);
		let Edge = super::host::dock_edge(Cx);
		let Logical = fw_win::dock::layout::edge_axes(Glass, Edge);
		let Down = (super::host::side_height_on(self.mon, Cx) - fw_win::dock::layout::SIDE_HEIGHT) / 2.0;
		let Rect = fw_win::dock::layout::edge_axes(fw_win::dock::layout::Rect::from_xywh(Logical.left + D(B[0]), Logical.top + D(B[1] + if super::host::vertical(Cx) { Down } else { 0.0 }), D(B[2]), D(B[3])), Edge);
		Some(super::tray_tip::Anchor { key: Which.key(), text: Text, rect: Rect, clear_top: Glass.top.min(Rect.top) })

	}

	pub fn island_glass(&self) -> Rc<RefCell<IslandGlass>> {
		self.glass.clone()
	}

	pub fn focus_handle(&self) -> Option<FocusHandle> {
		self.focus.clone()
	}
}

fn run_status(Which: Status, Cx: &mut App) {
	match Which {
		Status::Eject => super::panel::toggle_eject(Cx),
		Status::Security => super::panel_parts::open_uri("windowsdefender:"),
		Status::Language | Status::ImeMode => {}
		Status::Volume => open_volume(Cx),
		Status::Network | Status::Battery => open_controls(Cx),
	}
}

fn icon_button(Id: &'static str, icon: L, Pal: Palette, K: f32) -> impl IntoElement {

	let (Hover, Pressed) = (Pal.hover_fill().hsla(), Pal.press_plate().hsla());
	div()
		.id(Id)
		.size(px(plan::BUTTON * K))
		.flex()
		.items_center()
		.justify_center()
		.rounded(px(8. * K))
		.cursor_pointer()
		.hover(move |s| s.bg(Hover))
		.active(move |s| s.bg(Pressed))
		.child(Icon::new(icon).size(px(STATUS_GLYPH * K)).text_color(Pal.text().hsla()))

}

fn network_button(icon: L, Speed: Option<&net_speed::Texts>, Pal: Palette, K: f32) -> gpui::AnyElement {

	let (Hover, Pressed) = (Pal.hover_fill().hsla(), Pal.press_plate().hsla());
	let Glyph = px(STATUS_GLYPH * K);
	let Weak = matches!(icon, L::WifiZero | L::WifiLow | L::WifiHigh);
	div()
		.id("dock-network")
		.w(px(Speed.map_or(plan::BUTTON, |_| net_speed::button_width()) * K))
		.h(px(plan::BUTTON * K))
		.px(px((plan::BUTTON - STATUS_GLYPH) / 2.0 * K))
		.gap(px(plan::SPEED_GAP * K))
		.flex()
		.items_center()
		.justify_center()
		.rounded(px(8. * K))
		.cursor_pointer()
		.hover(move |s| s.bg(Hover))
		.active(move |s| s.bg(Pressed))
		.child(
			div()
				.relative()
				.flex_shrink_0()
				.size(Glyph)
				.when(Weak, |D| D.child(Icon::new(L::Wifi).size(Glyph).text_color(Pal.text().hsla().opacity(0.3))))
				.child(div().absolute().top_0().left_0().child(Icon::new(icon).size(Glyph).text_color(Pal.text().hsla()))),
		)
		.children(Speed.map(|s| net_speed::lines(s, Pal, K)))
		.into_any_element()

}

fn battery_button(Cx: &App, Pal: Palette, K: f32) -> gpui::AnyElement {

	let icon = super::sysstate::battery_icon(Cx);
	let Level = Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_battery_level);
	let Snap = Cx.try_global::<super::sysstate::SysState>().map(|s| s.battery);
	let Block = Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_battery_block);
	if let Some(Snap) = Snap.filter(|_| Block) {
		let (Hover, Pressed) = (Pal.hover_fill().hsla(), Pal.press_plate().hsla());
		let Width = if battery_block_wide(Cx) { plan::BATTERY_BLOCK_BUTTON } else { plan::BUTTON };
		return div()
			.id("dock-battery")
			.w(px(Width * K))
			.h(px(plan::BUTTON * K))
			.flex()
			.items_center()
			.justify_center()
			.rounded(px(8. * K))
			.cursor_pointer()
			.hover(move |s| s.bg(Hover))
			.active(move |s| s.bg(Pressed))
			.child(battery_level_block(&super::cc_model::battery_block(&Snap), Pal, K))
			.into_any_element();
	}
	let Some(Snap) = Snap.filter(|_| Level) else { return icon_button("dock-battery", icon, Pal, K).into_any_element() };
	let Color: gpui::Hsla = match super::cc_model::battery_tone(&Snap) {
		super::cc_model::BatteryTone::Plain => Pal.text().hsla(),
		super::cc_model::BatteryTone::Charging => gpui::rgb(0x3fb950).into(),
		super::cc_model::BatteryTone::Low => gpui::rgb(0xf0a030).into(),
		super::cc_model::BatteryTone::Critical => gpui::rgb(0xf0504a).into(),
	};
	let (Hover, Pressed) = (Pal.hover_fill().hsla(), Pal.press_plate().hsla());
	let mut B = div()
		.id("dock-battery")
		.size(px(plan::BUTTON * K))
		.flex()
		.flex_col()
		.items_center()
		.justify_center()
		.rounded(px(8. * K))
		.cursor_pointer()
		.hover(move |s| s.bg(Hover))
		.active(move |s| s.bg(Pressed))
		.child(Icon::new(icon).size(px(14. * K)).text_color(Color));
	if let Some(P) = Snap.percent {
		B = B.child(
			div().text_size(px(9. * K)).line_height(px(10. * K)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(Color).child(SharedString::from(format!("{P}%"))),
		);
	}
	B.into_any_element()

}

fn battery_block_wide(Cx: &App) -> bool {
	!super::host::vertical(Cx)
		&& Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_battery_block)
		&& Cx.try_global::<super::sysstate::SysState>().is_some_and(|s| s.battery.present)
}

fn battery_level_block(B: &super::cc_model::BatteryBlock, Pal: Palette, K: f32) -> gpui::AnyElement {

	use super::cc_model::BatteryTone;

	let Fill: Hsla = match B.tone {
		BatteryTone::Plain => Pal.text().hsla(),
		BatteryTone::Charging => gpui::rgb(0x3fb950).into(),
		BatteryTone::Low => gpui::rgb(0xf0a030).into(),
		BatteryTone::Critical => gpui::rgb(0xf0504a).into(),
	};
	let mut Fill = Fill;
	Fill.s *= 0.55;
	let mut Track = Pal.text().hsla();
	Track.a *= 0.4;
	let Ink = super::look::Tint::mix(super::look::Tint::new(0x101010, 1.0), super::look::Tint::new(0xffffff, 1.0), Pal.mix).hsla();
	let Level = B.fill;
	let Bar = canvas(
		|_, _, _| {},
		move |Bounds, _, Window, _| {
			let (X, Y) = (f32::from(Bounds.origin.x), f32::from(Bounds.origin.y));
			let (w, h) = (f32::from(Bounds.size.width), f32::from(Bounds.size.height));
			let Outline = super::cc_model::battery_fill_outline(w, h, 5.0f32 * K, w * Level);
			if Outline.len() < 3 {
				return;
			}
			let Pts: Vec<Point<Pixels>> = Outline.iter().map(|&(A, B)| point(px(X + A), px(Y + B))).collect();
			let mut Path = PathBuilder::fill();
			Path.add_polygon(&Pts, true);
			if let Ok(Path) = Path.build() {
				Window.paint_path(Path, Fill);
			}
		},
	)
	.absolute()
	.left_0()
	.top_0()
	.size_full();
	let Glyph = B.glyph.map(|G| match G {
		L::Zap => filled_bolt(Ink, 11. * K),
		L::TriangleAlert => bold_exclamation(Ink, 11. * K),
		_ => Icon::new(G).size(px(11. * K)).text_color(Ink).into_any_element(),
	});
	let Content = h_flex()
		.absolute()
		.left_0()
		.top_0()
		.size_full()
		.items_center()
		.justify_center()
		.gap(px(1. * K))
		.children(Glyph)
		.child(div().text_size(px(11. * K)).line_height(px(16.0f32 * K)).font_weight(gpui::FontWeight::BOLD).text_color(Ink).child(SharedString::from(B.number.clone())));
	div().relative().w(px(32.0f32 * K)).h(px(16.0f32 * K)).rounded(px(5.0f32 * K)).bg(Track).child(Bar).child(Content).into_any_element()

}

fn bold_exclamation(Color: Hsla, Size: f32) -> gpui::AnyElement {
	canvas(
		|_, _, _| {},
		move |Bounds, _, Window, _| {
			const STROKE: [(f32, f32); 4] = [(2.5, 2.), (7.5, 2.), (6.5, 15.5), (3.5, 15.5)];
			const DOT: [(f32, f32); 4] = [(2.75, 18.), (7.25, 18.), (7.25, 22.), (2.75, 22.)];
			let s = f32::from(Bounds.size.height) / 24.;
			let (X, Y) = (f32::from(Bounds.origin.x), f32::from(Bounds.origin.y));
			for Part in [&STROKE, &DOT] {
				let Pts: Vec<Point<Pixels>> = Part.iter().map(|&(A, B)| point(px(X + A * s), px(Y + B * s))).collect();
				let mut B = PathBuilder::fill();
				B.add_polygon(&Pts, true);
				if let Ok(Path) = B.build() {
					Window.paint_path(Path, Color);
				}
			}
		},
	)
	.w(px(Size * 10. / 24.))
	.h(px(Size))
	.into_any_element()
}

fn filled_bolt(Color: Hsla, Size: f32) -> gpui::AnyElement {
	canvas(
		|_, _, _| {},
		move |Bounds, _, Window, _| {
			const BOLT: [(f32, f32); 6] = [(4., 14.), (14., 2.), (12., 10.), (20., 10.), (10., 22.), (12., 14.)];
			let s = f32::from(Bounds.size.width) / 24.;
			let (X, Y) = (f32::from(Bounds.origin.x), f32::from(Bounds.origin.y));
			let Pts: Vec<Point<Pixels>> = BOLT.iter().map(|&(A, B)| point(px(X + A * s), px(Y + B * s))).collect();
			let mut B = PathBuilder::fill();
			B.add_polygon(&Pts, true);
			if let Ok(Path) = B.build() {
				Window.paint_path(Path, Color);
			}
		},
	)
	.size(px(Size))
	.into_any_element()
}

fn read_language() -> fw_win::inputlang::Current {
	match std::env::var("FOLDWICK_DOCK_LANG") {
		Ok(Code) if !Code.trim().is_empty() => fw_win::inputlang::Current { layouts: 2, methods: 2, code: fw_win::inputlang::short_code(&Code, ""), ..Default::default() },
		_ => fw_win::inputlang::current(),
	}
}

fn lang_button(Id: &'static str, Code: &str, Pal: Palette, K: f32) -> gpui::AnyElement {

	if Code.is_empty() {
		return icon_button(Id, L::Languages, Pal, K).into_any_element();
	}
	let (Hover, Pressed) = (Pal.hover_fill().hsla(), Pal.press_plate().hsla());
	let (Size, Line) = if Code.chars().count() == 1 { (14., 18.) } else { (11., 14.) };
	div()
		.id(Id)
		.size(px(plan::BUTTON * K))
		.flex()
		.items_center()
		.justify_center()
		.rounded(px(8. * K))
		.cursor_pointer()
		.hover(move |s| s.bg(Hover))
		.active(move |s| s.bg(Pressed))
		.font_weight(gpui::FontWeight::SEMIBOLD)
		.text_color(Pal.text().hsla())
		.child(div().text_size(px(Size * K)).line_height(px(Line * K)).child(SharedString::from(Code.to_string())))
		.into_any_element()

}

fn ime_button(icon: Option<std::sync::Arc<RenderImage>>, Pal: Palette, K: f32) -> gpui::AnyElement {

	let Some(icon) = icon else { return icon_button("dock-ime", L::Keyboard, Pal, K).into_any_element() };
	let (Hover, Pressed) = (Pal.hover_fill().hsla(), Pal.press_plate().hsla());
	div()
		.id("dock-ime")
		.size(px(plan::BUTTON * K))
		.flex()
		.items_center()
		.justify_center()
		.rounded(px(8. * K))
		.cursor_pointer()
		.hover(move |s| s.bg(Hover))
		.active(move |s| s.bg(Pressed))
		.child(gpui::img(icon).size(px(20. * K)))
		.into_any_element()

}

fn own_control_centre(Cx: &App) -> bool {
	Cx.try_global::<crate::settings::Settings>().is_none_or(|s| s.dock_own_control_centre)
}

fn own_calendar(Cx: &App) -> bool {
	Cx.try_global::<crate::settings::Settings>().is_none_or(|s| s.dock_own_calendar)
}

fn own_notifications(Cx: &App) -> bool {
	Cx.try_global::<crate::settings::Settings>().is_none_or(|s| s.dock_own_notifications)
}

fn open_calendar(Mon: MonId, Cx: &mut App) {
	if own_calendar(Cx) {
		super::panel::toggle_calendar_on(Mon, Cx);
	} else {
		fw_win::dock::triggers::notification_center();
	}
}

fn open_notifications(Mon: MonId, Cx: &mut App) {
	if own_notifications(Cx) {
		super::panel::toggle_notifications_on(Mon, Cx);
	} else {
		fw_win::dock::triggers::notification_center();
	}
}

pub fn clock_seconds_on(Cx: &App) -> bool {
	Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_clock_seconds)
}

pub fn clock_lines(Seconds: bool, Cx: &App) -> ClockLines {

	let Lines = clock::system_lines(Seconds);
	let HideDate = Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_clock_hide_date);
	without_date(Lines, HideDate)

}

fn without_date(Lines: ClockLines, HideDate: bool) -> ClockLines {
	if HideDate { ClockLines { date: String::new(), ..Lines } } else { Lines }
}

pub(super) fn show_desktop_on(Cx: &App) -> bool {
	Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_show_desktop)
}

fn show_desktop_strip(Pal: Palette, K: f32, Vertical: bool) -> Stateful<Div> {
	div()
		.id("dock-show-desktop")
		.when(!Vertical, |D| D.ml(px(plan::RIGHT_GAP * K)).w(px((plan::SHOW_DESKTOP_W + plan::SIDE_PAD) * K)).mr(px(-plan::SIDE_PAD * K)).h(px(plan::BUTTON * K)))
		.when(Vertical, |D| D.mt(px(plan::RIGHT_GAP * K)).h(px((plan::SHOW_DESKTOP_W + plan::SIDE_PAD) * K)).mb(px(-plan::SIDE_PAD * K)).w(px(plan::BUTTON * K)))
		.flex_shrink_0()
		.rounded(px(3. * K))
		.when(!Vertical, |D| D.border_l_1())
		.when(Vertical, |D| D.border_t_1())
		.border_color(Pal.separator().hsla())
		.hover(move |s| s.bg(Pal.hover_fill().hsla()))
		.drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(Pal.hover_fill().hsla()))
		.on_click(|_, _, _| crate::shell::keylayer::toggle_show_desktop())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OwnTip {
	Status(Status),
	Clock,
	Bell,
	ShowDesktop,
}

impl OwnTip {
	fn key(self) -> super::tray_source::IconKey {

		let n = match self {
			OwnTip::Status(s) => 4 + s as u64,
			OwnTip::Clock => 1,
			OwnTip::Bell => 2,
			OwnTip::ShowDesktop => 3,
		};
		u64::MAX - 0x100 - n

	}
}

fn bell_button(Pal: Palette, Badge: Option<usize>, K: f32, OnClick: impl Fn(&mut App) + 'static) -> impl IntoElement {

	let (Hover, Pressed) = (Pal.hover_fill().hsla(), Pal.press_plate().hsla());
	let Look = super::panel_parts::Look::of(Pal);
	div()
		.id("dock-bell")
		.relative()
		.size(px(plan::BUTTON * K))
		.flex()
		.items_center()
		.justify_center()
		.rounded(px(8. * K))
		.cursor_pointer()
		.hover(move |s| s.bg(Hover))
		.active(move |s| s.bg(Pressed))
		.child(Icon::new(L::Bell).size(px(STATUS_GLYPH * K)).text_color(Pal.text().hsla()))
		.when_some(Badge, |D, Count| {
			D.child(
				div()
					.absolute()
					.top(px(BELL_BADGE_TOP * K))
					.right(px(BELL_BADGE_RIGHT * K))
					.h(px(BELL_BADGE_H * K))
					.min_w(px(BELL_BADGE_H * K))
					.px(px(3.5f32 * K))
					.flex()
					.items_center()
					.justify_center()
					.rounded_full()
					.bg(Look.accent)
					.text_color(Look.on_accent)
					.text_size(px(BELL_BADGE_TEXT * K))
					.line_height(px(BELL_BADGE_TEXT * 1.2 * K))
					.font_weight(gpui::FontWeight::SEMIBOLD)
					.child(badge_text(Count)),
			)
		})
		.on_click(move |_, _, Cx| OnClick(Cx))

}

fn badge_text(Count: usize) -> String {
	if Count > BELL_BADGE_MAX { format!("{BELL_BADGE_MAX}+") } else { Count.to_string() }
}

impl RightIsland {
	fn volume_scrolled(&mut self, Ev: &ScrollEvent, Cx: &mut Context<Self>) {

		let Lines = match Ev.delta {
			ScrollDelta::Lines(P) => if P.y != 0.0 { P.y } else { P.x },
			ScrollDelta::Pixels(P) => f32::from(P.y) / 16.0,
		};
		let Notches = fw_win::appvolume::take_notches(&mut self.vol_rest, fw_win::appvolume::notches_of_lines(Lines, fw_win::appvolume::wheel_lines()));
		if Notches == 0 {
			return;
		}
		let Some((After, Muted)) = turn_system_volume(Notches, wheel_step(Cx.try_global::<crate::settings::Settings>(), true)) else { return };
		Cx.stop_propagation();
		if self.tip_on == Some(OwnTip::Status(Status::Volume))
			&& let Some(mut Anchor) = self.own_anchor(OwnTip::Status(Status::Volume), Cx)
		{
			Anchor.text = volume_tip(Some((After, Muted)));
			Cx.defer(move |Cx| {
				super::tray_tip::update(Some(Anchor.clone()), Cx);
				super::tray_tip::hover(Some(Anchor), Cx);
			});
		}

	}
}

pub(super) fn turn_system_volume(Notches: i32, step: u8) -> Option<(f32, bool)> {

	let Now = fw_win::sysstatus::audio::snapshot().filter(|s| s.available)?;
	let After = volume_after_notches(Now.volume, Notches, step);
	let Unmute = wheel_unmutes(Now.muted, Notches, After);
	super::hyperisland::sources::note_user_change();
	fw_win::sysstatus::audio::set_volume(After);
	if Unmute {
		fw_win::sysstatus::audio::set_muted(false);
	}
	Some((After, Now.muted && !Unmute))

}

fn volume_tip(Level: Option<(f32, bool)>) -> String {

	let Name = super::status_card::name(Status::Volume);
	match Level {
		Some((_, true)) => format!("{Name}: {}", crate::t!("Sessiz")),
		Some((V, false)) => format!("{Name}: {} %", (V * 100.0).round() as u32),
		None => Name.to_string(),
	}

}

fn network_tip(Network: Option<NetworkSnapshot>, Speed: Option<&net_speed::Texts>) -> String {

	let Connection = match Network.filter(|n| n.available) {
		Some(n) => {
			let Text = super::cc_model::network_text(&n, super::cc_model::Words::current());
			format!("{}: {}", Text.title, Text.subtitle)
		}
		None => super::status_card::name(Status::Network).to_string(),
	};
	match Speed {
		Some(s) => format!("{Connection}\n{}", s.tip()),
		None => Connection,
	}

}

fn wheel_unmutes(Muted: bool, Notches: i32, After: f32) -> bool {
	Muted && Notches > 0 && After > 0.0
}

pub(super) fn wheel_step(settings: Option<&crate::settings::Settings>, System: bool) -> u8 {
	match settings.map_or(0, |s| s.dock_scroll_volume_step) {
		0 if System => 2,
		0 => fw_win::appvolume::STEP as u8,
		step => step.min(100),
	}
}

fn volume_after_notches(Volume: f32, Notches: i32, step: u8) -> f32 {

	let Steps = 100.0 / f32::from(step.max(1));
	((Volume * Steps).round() + Notches as f32).clamp(0.0, Steps) / Steps

}

fn open_controls(Cx: &mut App) {
	if own_control_centre(Cx) {
		super::panel::toggle_control_centre_on(MonId::HOME, Cx);
	} else {
		fw_win::dock::triggers::quick_settings();
	}
}

fn volume_opens_mixer(Cx: &App) -> bool {
	Cx.try_global::<crate::settings::Settings>().is_some_and(|s| s.dock_volume_mixer)
}

fn open_volume(Cx: &mut App) {
	if own_control_centre(Cx) && volume_opens_mixer(Cx) {
		super::panel::toggle_mixer_on(MonId::HOME, Cx);
	} else {
		open_controls(Cx);
	}
}

fn volume_right_click_opens_menu(Cx: &App) -> bool {
	volume_right_click_menu(Cx.try_global::<crate::settings::Settings>().map(|s| s.dock_volume_right_click_menu))
}

fn volume_right_click_menu(Setting: Option<bool>) -> bool {
	Setting.unwrap_or(false)
}

fn open_output_devices(Cx: &mut App) {
	if own_control_centre(Cx) {
		super::panel::show_output_devices_on(MonId::HOME, Cx);
	} else {
		super::panel_parts::open_uri("ms-settings:sound");
	}
}

impl Render for RightIsland {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		Window.keep_left_to_right(true);
		if self.desktop_hold.is_some() && !Cx.has_active_drag() {
			self.desktop_hold = None;
		}
		let (Pal, Fallback) = super::host::frame_palette(&self.glass, Window);
		let Grown = super::grow_host::island_fade(self.mon, Kind::Right, Cx);
		let Fallback = Fallback && Grown.is_none();
		let Pal = if Grown.is_some() { super::panel::palette(Cx) } else { Pal };
		let (Hover, Pressed) = (Pal.hover_fill().hsla(), Pal.press_plate().hsla());
		let K = super::host::side_size_on(self.mon, Cx);
		if self.sync_content(Cx) || (self.wanted_width(Cx) - self.reported).abs() > 0.5 {
			Cx.spawn(async move |This, Cx| {
				let _ = This.update(Cx, |Me, Cx| {
					let w = Me.wanted_width(Cx);
					if (w - Me.reported).abs() > 0.5 {
						Me.reported = w;
						super::host::set_width(Me.mon, Kind::Right, w, Cx);
					}
				});
			})
			.detach();
		}
		let (Mon, Home) = (self.mon, self.mon.is_home());
		let Vertical = super::host::vertical(Cx);

		let Badge = super::notif_state::badge(Cx);
		let (NetworkIcon, VolumeIcon) = (super::sysstate::network_icon(Cx), super::sysstate::volume_icon(Cx));

		let Buttons = self.status_buttons(Cx);
		let (ClockH, ClockLines): (f32, Vec<gpui::AnyElement>) = if Vertical {
			let Room = self.clock_room(Cx);
			let Scale = plan::vertical_scale(&self.lines, Room);
			let Lines = plan::vertical_lines(&self.lines, Room)
				.into_iter()
				.map(|L| {
					let (Size, Line, Color) = if L.time {
						(plan::CLOCK_TIME_SIZE * Scale, plan::CLOCK_TIME_LINE * Scale, Pal.text().hsla())
					} else {
						(plan::CLOCK_DATE_SIZE * Scale, plan::CLOCK_DATE_LINE * Scale, Pal.text_secondary().hsla())
					};
					div().text_size(px(Size * K)).line_height(px(Line * K)).text_color(Color).text_center().child(L.text).into_any_element()
				})
				.collect();
			(self.vertical_clock_h(Cx), Lines)
		} else {
			(plan::CLOCK_H, vec![])
		};
		let Clock = v_flex()
			.id("dock-clock")
			.when(!Vertical, |D| D.ml(px(if Buttons.is_empty() { 0.0 } else { plan::RIGHT_SEP_GAP } * K)).w(px(plan::clock_width(&self.lines) * K)))
			.when(Vertical, |D| D.mt(px(if Buttons.is_empty() { 0.0 } else { plan::RIGHT_SEP_GAP } * K)).w_full())
			.h(px(ClockH * K))
			.px(px(plan::CLOCK_PAD / 2.0 * K))
			.when(!Vertical, |D| D.items_end()).when(Vertical, |D| D.items_center())
			.justify_center()
			.rounded(px(8. * K))
			.cursor_pointer()
			.hover(move |s| s.bg(Hover))
			.active(move |s| s.bg(Pressed))
			.children(ClockLines)
			.when(!Vertical, |D| {
				D.child(div().text_size(px(plan::CLOCK_TIME_SIZE * K)).line_height(px(plan::CLOCK_TIME_LINE * K)).child(self.lines.time.clone()))
					.when(!self.lines.date.is_empty(), |D| {
						D.child(div().text_size(px(plan::CLOCK_DATE_SIZE * K)).line_height(px(plan::CLOCK_DATE_LINE * K)).text_color(Pal.text_secondary().hsla()).child(self.lines.date.clone()))
					})
			})
			.on_hover(Cx.listener(|Me, On: &bool, _, Cx| Me.own_hover(OwnTip::Clock, *On, Cx)))
			.on_mouse_down(MouseButton::Left, |_, _, Cx| super::tray_tip::press(Cx))
			.on_click(move |_, _, Cx| open_calendar(Mon, Cx));

		let Dragged = self.status_press.as_ref().filter(|P| P.press.dragging).map(|P| (P.which, P.target));
		let StatusRow = (!Buttons.is_empty()).then(|| {
			let mut Row = h_flex().relative().flex_shrink_0().items_center().when(Vertical, |D| D.flex_col());
			for (I, Which) in Buttons.iter().copied().enumerate() {
				let Button = match Which {
					Status::Eject => icon_button("dock-eject", L::Eject, Pal, K).into_any_element(),
					Status::Security => icon_button("dock-security", L::ShieldCheck, Pal, K).into_any_element(),
					Status::Language if self.lang.ime_layout => ime_button(self.lang_icon(), Pal, K),
					Status::Language => lang_button("dock-language", &self.lang.code, Pal, K),
					Status::ImeMode if self.ime_off() => icon_button("dock-ime-mode", L::X, Pal, K).into_any_element(),
					Status::ImeMode => lang_button("dock-ime-mode", &self.lang.ime, Pal, K),
					Status::Network => network_button(NetworkIcon, self.speed.as_ref().filter(|_| !Vertical), Pal, K),
					Status::Volume => icon_button("dock-volume", VolumeIcon, Pal, K).into_any_element(),
					Status::Battery => battery_button(Cx, Pal, K),
				};
				Row = Row.child(
					div()
						.when(!Vertical, |D| D.ml(px(if I == 0 { 0.0 } else { plan::RIGHT_GAP } * K))).when(Vertical, |D| D.mt(px(if I == 0 { 0.0 } else { plan::RIGHT_GAP } * K)))
						.when(Dragged.is_some_and(|(w, _)| w == Which), |D| D.opacity(0.35))
						.id(("dock-status", I))
						.on_hover(Cx.listener(move |Me, On: &bool, _, Cx| Me.own_hover(OwnTip::Status(Which), *On, Cx)))
						.on_mouse_down(MouseButton::Left, Cx.listener(move |Me, E: &MouseDownEvent, _, Cx| {
							super::tray_tip::press(Cx);
							Me.status_down(Which, E.click_count, Cx)
						}))
						.when(Which == Status::Volume, |D| {
							D.on_mouse_up(MouseButton::Right, |Ev: &MouseUpEvent, _, Cx| {
								if !Ev.modifiers.shift && !volume_right_click_opens_menu(Cx) {
									open_output_devices(Cx);
								}
							})
						})
						.when(Which == Status::Volume, |D| D.on_scroll(Cx.listener(|Me, Ev: &ScrollEvent, _, Cx| Me.volume_scrolled(Ev, Cx))))
						.child(Button),
				);
			}
			if let Some((Which, Some(Insert))) = Dragged
				&& let Some(At) = Buttons.iter().position(|B| *B == Which)
				&& status_order::drop_moves(At, Insert)
			{
				let X = self.status_widths(Cx).iter().take(Insert).map(|w| w + plan::RIGHT_GAP).sum::<f32>() - plan::RIGHT_GAP / 2.0;
				let Accent: Hsla = gpui::rgb(Cx.try_global::<super::look::Env>().map_or(0x0078D4, |E| E.accent)).into();
				Row = Row.child(div().absolute().when(!Vertical, |D| D.left(px(X * K - 1.0)).top(px(4. * K)).w(px(2.)).h(px((plan::BUTTON - 8.) * K))).when(Vertical, |D| D.top(px(X * K - 1.0)).left(px(4. * K)).h(px(2.)).w(px((plan::BUTTON - 8.) * K))).rounded_full().bg(Accent));
			}
			Row
		});

		let Tray = if Home { super::tray_strip::strip_element(Pal, Cx) } else { None };

		let Focus = Tray.is_some().then(|| self.focus.get_or_insert_with(|| Cx.focus_handle()).clone());
		let Snow = (Grown.is_none() && crate::seasonal::on_dock(Cx) && !self.glass.borrow().merged() && !super::snow_strip::covers(self.mon, Cx))
			.then(|| crate::seasonal::snow_cap(None, fw_win::dock::layout::radius() * K, Pal.mix < 0.5));
		let UnifiedSolid = super::host::unified_solid(Cx);
		let BoxEl = if UnifiedSolid {
			let r = px(fw_win::dock::layout::radius() * K);
			div()
				.size_full()
				.text_size(px(13. * K))
				.text_color(Pal.text().hsla())
				.when(Fallback, |D| {
					D.bg(Pal.fallback_fill().hsla())
						.when(!Vertical, |D| D.rounded_r(r))
						.when(Vertical, |D| D.rounded_b(r))
				})
		} else {
			super::host::island_box(Pal, Fallback, K)
		};
		BoxEl
			.children(Snow)
			.on_mouse_up(MouseButton::Right, Cx.listener(|Me, Ev: &MouseUpEvent, _, Cx| Me.right_click(Ev.position, Ev.modifiers.shift, Cx)))
			.on_mouse_down(MouseButton::Left, Cx.listener(|Me, Ev: &MouseDownEvent, _, Cx| Me.left_down(Ev.position, Ev.click_count, Cx)))
			.when_some(Focus, |D, Focus| {
				D.track_focus(&Focus).on_key_down(Cx.listener(|_, Ev: &KeyDownEvent, _, Cx| {
					if super::tray_strip::key_down(Ev, Cx) {
						Cx.stop_propagation();
					}
				}))
			})
			.child(
			h_flex()
				.size_full()
				.when(!Vertical, |D| D.px(px(plan::SIDE_PAD * K))).when(Vertical, |D| D.flex_col().py(px(plan::SIDE_PAD * K)))
				.items_center()
				.children(Tray)
				.children(StatusRow)
				.when(!Buttons.is_empty(), |D| {
					D.child(div().when(!Vertical, |D| D.ml(px(plan::RIGHT_SEP_GAP * K)).w(px(fw_win::dock::layout::SEPARATOR_WIDTH * K)).h(px(plan::RIGHT_SEP_HEIGHT * K))).when(Vertical, |D| D.mt(px(plan::RIGHT_SEP_GAP * K)).h(px(fw_win::dock::layout::SEPARATOR_WIDTH * K)).w(px(plan::RIGHT_SEP_HEIGHT * K))).bg(Pal.separator().hsla()))
				})
				.child(Clock)
				.when(self.content.bell, |D| {
					D.child(
						div()
							.id("dock-bell-tip")
							.when(!Vertical, |D| D.ml(px(plan::RIGHT_GAP * K))).when(Vertical, |D| D.mt(px(plan::RIGHT_GAP * K)))
							.on_hover(Cx.listener(|Me, On: &bool, _, Cx| Me.own_hover(OwnTip::Bell, *On, Cx)))
							.on_mouse_down(MouseButton::Left, |_, _, Cx| super::tray_tip::press(Cx))
							.child(bell_button(Pal, Badge, K, move |Cx| open_notifications(Mon, Cx))),
					)
				})
				.when(Home && show_desktop_on(Cx), |D| {
					D.child(
						div()
							.id("dock-show-desktop-tip")
							.on_hover(Cx.listener(|Me, On: &bool, _, Cx| Me.own_hover(OwnTip::ShowDesktop, *On, Cx)))
							.on_mouse_down(MouseButton::Left, |_, _, Cx| {
								super::tray_tip::press(Cx);
								Cx.stop_propagation();
							})
							.child(show_desktop_strip(Pal, K, Vertical).on_drag_move::<ExternalPaths>(Cx.listener(|Me, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| {
								Me.drag_over_strip(Ev.bounds.contains(&Ev.event.position), Cx)
							}))),
					)
				}),
		)

	}
}

fn classify_home_hit(Hit: usize, VisibleTray: usize, HasChevron: bool, Buttons: &[Status], ForMenu: bool) -> Option<super::island_menu::Spot> {

	use super::island_menu::Spot;
	let Cells = VisibleTray + usize::from(HasChevron);
	match Hit.checked_sub(Cells) {
		None => (ForMenu && HasChevron && Hit == VisibleTray).then_some(Spot::Glass),
		Some(I) if I < Buttons.len() => Some(Spot::Status(Buttons[I])),
		Some(I) if I == Buttons.len() => Some(Spot::Clock),
		Some(I) if I == Buttons.len() + 1 => Some(Spot::Bell),
		Some(_) => ForMenu.then_some(Spot::Glass),
	}

}

#[cfg(test)]
mod tests {
	#[test]
	fn a_wheel_notch_over_the_volume_symbol_is_two_percent() {

		assert_eq!(super::volume_after_notches(0.40, 1, 2), 0.42);
		assert_eq!(super::volume_after_notches(0.40, -3, 2), 0.34);
		assert_eq!(super::volume_after_notches(0.99, 2, 2), 1.0);
		assert_eq!(super::volume_after_notches(0.01, -1, 2), 0.0);
		assert_eq!(super::volume_after_notches(0.411, 1, 2), 0.44, "0.411 is taken as the step 0.42, one notch up");
		assert_eq!(super::volume_after_notches(0.40, 1, 1), 0.41);
		assert_eq!(super::volume_after_notches(0.40, -1, 5), 0.35);
		assert_eq!(super::volume_after_notches(0.97, 1, 10), 1.0);

	}

	#[test]
	fn the_wheel_step_is_each_volumes_own_unless_one_is_picked() {

		use crate::settings::Settings;
		let step = |V: u8| Settings { dock_scroll_volume_step: V, ..Default::default() };
		assert_eq!(super::wheel_step(None, true), 2, "no setting read yet: the default");
		assert_eq!(super::wheel_step(None, false), fw_win::appvolume::STEP as u8);
		assert_eq!(super::wheel_step(Some(&step(0)), true), 2);
		assert_eq!(super::wheel_step(Some(&step(0)), false), fw_win::appvolume::STEP as u8);
		assert_eq!(super::wheel_step(Some(&step(1)), true), 1);
		assert_eq!(super::wheel_step(Some(&step(1)), false), 1);
		assert_eq!(super::wheel_step(Some(&step(250)), true), 100, "a number written by hand above the whole is the whole");

	}

	#[test]
	fn the_network_tip_says_the_connection_and_the_speed_under_it() {

		use super::net_speed::Texts;
		use super::{NetworkSnapshot, network_tip};
		use fw_win::sysstatus::network::{Link, Reach};
		crate::dock_page::while_turkish(|| {
			let Cable = NetworkSnapshot { available: true, link: Link::Ethernet, reach: Reach::Internet, ..Default::default() };
			let Speed = Texts { down: "1,20 MB/sn".into(), up: "0 KB/sn".into() };
			assert_eq!(network_tip(Some(Cable.clone()), None), "Ethernet: Bağlı");
			assert_eq!(network_tip(Some(Cable), Some(&Speed)), "Ethernet: Bağlı\nİndirme 1,20 MB/sn, yükleme 0 KB/sn");
			assert_eq!(network_tip(Some(NetworkSnapshot { available: true, ..Default::default() }), None), "Ağ: Bağlı değil");
			assert_eq!(network_tip(None, None), "Ağ");
			assert_eq!(network_tip(Some(NetworkSnapshot::default()), None), "Ağ");
		});

	}

	#[test]
	fn the_volume_right_click_is_the_output_devices_unless_the_menu_is_asked_for() {

		assert!(!super::volume_right_click_menu(None), "no setting read yet: off, as the default is");
		assert!(!super::volume_right_click_menu(Some(false)), "switch off: today's right click");
		assert!(super::volume_right_click_menu(Some(true)), "switch on: the menu");

	}

	#[test]
	fn an_upward_wheel_turn_lifts_the_mute() {

		assert!(super::wheel_unmutes(true, 1, 0.42));
		assert!(!super::wheel_unmutes(true, -1, 0.38), "a downward turn leaves the mute as it is");
		assert!(!super::wheel_unmutes(true, 1, 0.0));
		assert!(!super::wheel_unmutes(false, 1, 0.42));

	}

	#[test]
	fn tray_chevron_opens_glass_menu_on_right_click_but_not_double_click_show_desktop() {

		use super::Status;
		use super::super::island_menu::Spot;
		let Buttons = [Status::Network, Status::Volume];
		assert_eq!(super::classify_home_hit(0, 2, true, &Buttons, true), None, "tray icon keeps its own app menu");
		assert_eq!(super::classify_home_hit(1, 2, true, &Buttons, true), None, "tray icon keeps its own app menu");
		assert_eq!(super::classify_home_hit(2, 2, true, &Buttons, true), Some(Spot::Glass), "chevron right-click opens full dock menu");
		assert_eq!(super::classify_home_hit(2, 2, true, &Buttons, false), None, "chevron double-click must not toggle show desktop");
		assert_eq!(super::classify_home_hit(3, 2, true, &Buttons, true), Some(Spot::Status(Status::Network)));
		assert_eq!(super::classify_home_hit(4, 2, true, &Buttons, true), Some(Spot::Status(Status::Volume)));
		assert_eq!(super::classify_home_hit(5, 2, true, &Buttons, true), Some(Spot::Clock));
		assert_eq!(super::classify_home_hit(6, 2, true, &Buttons, true), Some(Spot::Bell));
		assert_eq!(super::classify_home_hit(7, 2, true, &Buttons, true), Some(Spot::Glass), "show desktop strip");
		assert_eq!(super::classify_home_hit(7, 2, true, &Buttons, false), None, "the strip already toggles on click");

	}

	#[test]
	fn status_glyphs_fit_within_buttons_and_separator_height() {

		use super::{BELL_BADGE_H, BELL_BADGE_RIGHT, BELL_BADGE_TEXT, BELL_BADGE_TOP, STATUS_GLYPH, plan};
		use fw_win::dock::tray_strip as ts;

		assert!(STATUS_GLYPH >= ts::ICON);
		assert!(STATUS_GLYPH <= plan::RIGHT_SEP_HEIGHT, "status icons should not exceed the separator height");
		assert!(STATUS_GLYPH <= plan::BUTTON - 8.0, "status icons keep breathing room inside the 32-unit button");

		let GlyphLeft = (plan::BUTTON - STATUS_GLYPH) / 2.0;
		let BadgeRight = plan::BUTTON - BELL_BADGE_RIGHT;
		assert!(BadgeRight <= plan::BUTTON, "the badge stays inside the button");
		assert!(BELL_BADGE_TOP >= 0.0 && BELL_BADGE_TOP + BELL_BADGE_H <= plan::BUTTON, "the badge stays inside the button");
		assert!(BELL_BADGE_TOP + BELL_BADGE_H > GlyphLeft, "the badge reaches the bell's own corner");
		assert!(BadgeRight > GlyphLeft + STATUS_GLYPH / 2.0, "the badge sits over the glyph's right half, not beside it");
		assert!(BELL_BADGE_H > 8.0, "taller than the dot it replaces");
		assert!(BELL_BADGE_TEXT + 2.0 <= BELL_BADGE_H, "the digits have room inside the pill");

	}

	#[test]
	fn the_bell_badge_shows_the_count_and_99_plus_beyond_it() {

		assert_eq!(super::badge_text(0), "0");
		assert_eq!(super::badge_text(1), "1");
		assert_eq!(super::badge_text(42), "42");
		assert_eq!(super::badge_text(99), "99");
		assert_eq!(super::badge_text(100), "99+");
		assert_eq!(super::badge_text(4000), "99+");

	}
}

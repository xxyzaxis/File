use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::monitors::{Content, Search};
use fw_win::weather::{Observation, Outcome};
use fw_win::weather_location::LocatedWeather;

use super::backdrop::IslandGlass;
use super::host::{Kind, MonId};
use super::plan::{self, WeatherPicture};
use super::start_button::{self, StartButton};
use super::weather_text;
use crate::t;

pub struct LeftIsland {
	glass: Rc<RefCell<IslandGlass>>,
	mon: MonId,
	search: Search,
	city: String,
	location: bool,
	fahrenheit: bool,
	weather: Option<Observation>,
	condition_room: bool,
	weather_gen: u64,
	reported: f32,
	button: StartButton,
	t0: Instant,
	pins_n: usize,
	custom_icon_key: (String, u32),
	custom_icon_gen: u64,
	custom_icon: Option<start_button::CustomIcon>,
	icon_timer_armed: bool,
	carry: Option<Carry>,
	carry_watch: Option<gpui::Task<()>>,
	swallow_click: bool,
	shared_room: (f32, f32),
	shared_mag: Option<(f32, f32, fw_win::dock::magnify::Strength)>,
	shared_sq_icon: f32,
	shared_compact: bool,
	shared_baseline: f32,
}

struct Carry {
	app: fw_win::dock::DockApp,
	picture: Option<std::sync::Arc<RenderImage>>,
	from: (i32, i32),
	moving: bool,
	ghost: Option<fw_win::dock::ghost::Ghost>,
}

fn carry_begins(From: (i32, i32), At: (i32, i32)) -> bool {
	(At.0 - From.0).abs() > 6i32 || (At.1 - From.1).abs() > 6i32
}

pub(super) fn at_screen(At: Option<(i32, i32)>, Cx: &App) -> bool {
	island_at_screen(Kind::Left, At, Cx)
}

fn island_at_screen(kind: Kind, At: Option<(i32, i32)>, Cx: &App) -> bool {
	super::host::dock_monitors(Cx).into_iter().any(|(Mon, _)| {
		let Some((_, Hwnd)) = super::host::island_window_on(Mon, kind, Cx) else { return false };
		fw_win::dock::startdrag::dropped_on_island(At, super::host::visible_glass_rect_on(Mon, kind, Cx)) && !fw_win::window::other_window_at_cursor(Hwnd)
	})
}

const PIN: f32 = plan::BUTTON;

const PIN_START_GAP: f32 = plan::WEATHER_GAP;

pub(super) fn pins_extra(N: usize) -> f32 {
	if N == 0 { 0.0 } else { PIN_START_GAP + N as f32 * PIN + (N - 1) as f32 * 4.0f32 }
}

fn island_width(Base: f32, Pins: usize) -> f32 {
	Base + pins_extra(Pins)
}

fn pin_boxes_from(Base: f32, Pins: usize) -> Vec<[f32; 4]> {

	let X0 = Base - plan::SIDE_PAD + PIN_START_GAP;
	let Y = (fw_win::dock::layout::SIDE_HEIGHT - PIN) / 2.0;
	(0..Pins).map(|I| [X0 + I as f32 * (PIN + 4.0f32), Y, PIN, PIN]).collect()

}

impl LeftIsland {
	pub fn new(Glass: Rc<RefCell<IslandGlass>>, Mon: MonId, City: &str, Location: bool, Content: Content, Cx: &mut Context<Self>) -> Self {

		let mut Me = LeftIsland {
			glass: Glass,
			mon: Mon,
			search: Content.search,
			city: String::new(),
			location: false,
			fahrenheit: Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_weather_fahrenheit),
			weather: None,
			condition_room: true,
			weather_gen: 0,
			reported: if Mon.is_home() { plan::left_width(None) } else { plan::left_width_secondary(Content.search) },
			button: StartButton::new(),
			t0: Instant::now(),
			pins_n: 0,
			custom_icon_key: (String::new(), 0),
			custom_icon_gen: 0,
			custom_icon: None,
			icon_timer_armed: false,
			carry: None,
			carry_watch: None,
			swallow_click: false,
			shared_room: (0.0, 0.0),
			shared_mag: None,
			shared_sq_icon: 1.0,
			shared_compact: false,
			shared_baseline: 12.0,
		};
		Me.sync_hover_grow(Cx);
		Me.set_weather_source(City, Location, Cx);
		Me

	}

	pub fn width(&self) -> f32 {
		island_width(self.base_width(), self.pins_n)
	}

	pub(super) fn rehost(&mut self, Glass: Rc<RefCell<IslandGlass>>, Cx: &mut Context<Self>) {

		self.glass = Glass;
		Cx.notify();

	}

	pub(super) fn set_shared_room(&mut self, Length: f32, Height: f32) {
		self.shared_room = (Length, Height);
	}

	pub(super) fn set_shared_magnify(&mut self, Pointer: Option<f32>, Presence: f32, Strength: fw_win::dock::magnify::Strength, SqIcon: f32, Compact: bool, Baseline: f32) {

		self.shared_sq_icon = SqIcon.clamp(0.4, 1.0);
		self.shared_compact = Compact;
		self.shared_baseline = Baseline.max(0.0);
		self.shared_mag = Pointer
			.filter(|_| Presence > 0.001 && Strength != fw_win::dock::magnify::Strength::Off)
			.map(|P| (P, Presence, Strength));

	}

	fn merged_icon_size(SqIcon: f32) -> f32 {
		plan::MERGED_ICON * SqIcon.clamp(0.4, 1.0)
	}

	pub(super) fn leading_compact_removed(&self, SqIcon: f32, Cx: &App) -> f32 {

		let icon = Self::merged_icon_size(SqIcon);
		if icon >= plan::MERGED_ICON - 0.01 {
			return 0.0;
		}
		let Vertical = super::host::vertical(Cx);
		let Shown = plan::shown_search(self.search);
		let ShowLogo = Vertical || self.mon.is_home() || plan::secondary_logo(Shown);
		let Button = Vertical || Shown == Some(Search::Button);
		let Icons = usize::from(ShowLogo) + usize::from(Shown.is_some() && Button);
		Icons as f32 * (plan::MERGED_ICON - icon)

	}

	pub(super) fn leading_magnify_extra(&self, Pointer: f32, Presence: f32, Strength: fw_win::dock::magnify::Strength, SqIcon: f32, Compact: bool, Cx: &App) -> f32 {

		if Presence <= 0.001 || Strength == fw_win::dock::magnify::Strength::Off {
			return 0.0;
		}
		let Vertical = super::host::vertical(Cx);
		let Shown = plan::shown_search(self.search);
		let ShowLogo = Vertical || self.mon.is_home() || plan::secondary_logo(Shown);
		let Button = Vertical || Shown == Some(Search::Button);
		let BaseIcon = Self::merged_icon_size(SqIcon);
		let SlotW = if Compact { BaseIcon } else { plan::MERGED_ICON };
		let mut Cur = plan::MERGED_PAD;
		let mut Extra = 0.0f32;
		if ShowLogo {
			let F = fw_win::dock::magnify::factor(Pointer - (Cur + SlotW / 2.0), Strength, Presence);
			Extra += (F - 1.0) * BaseIcon;
			Cur += SlotW;
		}
		if Shown.is_some() {
			if ShowLogo {
				Cur += plan::merged_gap();
			}
			if Button {
				let F = fw_win::dock::magnify::factor(Pointer - (Cur + SlotW / 2.0), Strength, Presence);
				Extra += (F - 1.0) * BaseIcon;
			}
		}
		if self.pins_n > 0 {
			let Removed = if Compact { self.leading_compact_removed(SqIcon, Cx) } else { 0.0 };
			let mut Pcur = self.wanted_length(Cx) - Removed - pins_extra(self.pins_n) - plan::left_trailing_pad(true) + PIN_START_GAP;
			for I in 0..self.pins_n {
				if I > 0 {
					Pcur += 4.0f32;
				}
				let F = fw_win::dock::magnify::factor(Pointer - (Pcur + PIN / 2.0), Strength, Presence);
				Extra += (F - 1.0) * PIN;
				Pcur += PIN;
			}
		}
		Extra.max(0.0)

	}

	pub(super) fn pins(&self) -> usize {
		self.pins_n
	}

	fn base_width(&self) -> f32 {

		if !self.mon.is_home() {
			return plan::left_width_secondary(self.search);
		}
		let Temp = self.weather.map(|O| O.text_in(self.fahrenheit));
		plan::left_width_lines(Temp.as_deref(), self.condition_text())

	}

	fn launcher_hover(&mut self, On: bool, App: &fw_win::dock::DockApp, Picture: &Option<std::sync::Arc<RenderImage>>, Window: &Window, Cx: &mut Context<Self>) {

		if !On {
			super::hover_preview::icon_hover(None, Cx);
			return;
		}
		if !App.running() || self.carry.is_some() || super::panel::is_open(Cx) || !super::host::claim_active(self.mon, Cx) {
			return;
		}
		let Pointer = Window.mouse_position();
		let Origin = Window.bounds().origin;
		let Along = if super::host::vertical(Cx) { f32::from(Origin.y) + f32::from(Pointer.y) } else { f32::from(Origin.x) + f32::from(Pointer.x) };
		super::hover_preview::icon_hover(
			Some(super::hover_preview::IconInfo {
				app: App.clone(),
				icon: Picture.clone(),
				icon_small: Picture.clone(),
				anchor_x: Along * Window.scale_factor(),
				reach: 0.0,
				glass: self.glass.clone(),
			}),
			Cx,
		);

	}

	fn launcher_pressed(&mut self, App: fw_win::dock::DockApp, Picture: Option<std::sync::Arc<RenderImage>>, Cx: &mut Context<Self>) {

		self.swallow_click = false;
		if Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_lock_icons) {
			return;
		}
		let Some(From) = fw_win::dock::panel::cursor() else { return };
		self.carry = Some(Carry { app: App, picture: Picture, from: From, moving: false, ghost: None });
		self.carry_watch = Some(Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(Duration::from_millis(16)).await;
				if !matches!(This.update(Cx, |me, Cx| me.carry_tick(Cx)), Ok(true)) {
					break;
				}
			}
		}));

	}

	fn carry_tick(&mut self, Cx: &mut Context<Self>) -> bool {

		let Some(C) = self.carry.as_mut() else { return false };
		let At = fw_win::dock::panel::cursor();
		if fw_win::dock::dragkeys::escape_down() {
			self.end_carry(false, Cx);
			return false;
		}
		if !fw_win::dock::panel::any_button_down() {
			let drop = C.moving && island_at_screen(Kind::Middle, At, Cx);
			self.end_carry(drop, Cx);
			return false;
		}
		let Some(At) = At else { return true };
		if !C.moving {
			if !carry_begins(C.from, At) {
				return true;
			}
			C.moving = true;
			self.swallow_click = true;
			C.ghost = C.picture.as_ref().and_then(|Img| {
				let Size = Img.size(0);
				Img.as_bytes(0).and_then(|Px| fw_win::dock::ghost::Ghost::show(Px, Size.width.0 as u32, Size.height.0 as u32, At))
			});
		} else if let Some(G) = &C.ghost {
			G.move_to(At);
		}
		super::drop_hint::show(super::drop_hint::hint(true, island_at_screen(Kind::Middle, Some(At), Cx)), super::drop_hint::Hint::Off, Cx);
		true

	}

	fn end_carry(&mut self, drop: bool, Cx: &mut Context<Self>) {

		let Some(C) = self.carry.take() else { return };
		if C.moving {
			super::drop_hint::clear(Cx);
		}
		if drop {
			super::own_pins::unpin_left_to_middle(C.app, Cx);
		}

	}

	pub fn pins_changed(&mut self, N: usize, Cx: &mut Context<Self>) {

		if self.pins_n != N {
			self.pins_n = N;
			self.report_width(Cx);
		}
		Cx.notify();

	}

	fn pin_boxes(&self) -> Vec<[f32; 4]> {
		pin_boxes_from(self.base_width(), self.pins_n)
	}

	fn condition_text(&self) -> Option<&'static str> {
		self.weather.filter(|_| self.condition_room).and_then(|O| weather_text::code_label(O.code))
	}

	fn sync_room(&mut self, Cx: &App) -> bool {

		let Some(O) = self.weather else { return false };
		let Some(Label) = weather_text::code_label(O.code) else { return false };
		let Some((Display, Right, Middle)) = super::host::weather_room(Cx) else { return false };
		let Fits = plan::condition_line_fits(Display, Right, Middle, plan::left_width_lines(Some(&O.text_in(self.fahrenheit)), Some(Label)));
		std::mem::replace(&mut self.condition_room, Fits) != Fits

	}

	fn now_ms(&self) -> u64 {
		self.t0.elapsed().as_millis() as u64
	}

	fn sync_hover_grow(&mut self, Cx: &App) {

		self.button.set_speed(super::plan::animation_speed(Cx.try_global::<crate::settings::Settings>()));
		let Grow = Cx.try_global::<crate::settings::Settings>().is_none_or(|S| start_hover_grows(S.dock_hover()));
		self.button.set_hover_grow(!super::host::leading_is_merged(self.mon, Cx) && (Grow), self.now_ms(), crate::settings::animations());

	}

	fn logo_pointer(&mut self, Inside: bool, Cx: &mut Context<Self>) {

		self.sync_hover_grow(Cx);
		if Inside == self.button.is_hovered() {
			return;
		}
		let (Now, Animate) = (self.now_ms(), crate::settings::animations());
		if Inside {
			self.button.enter(Now, Animate);
		} else {
			self.button.leave(Now, Animate);
		}
		Cx.notify();

	}

	fn logo_press(&mut self, Cx: &mut Context<Self>) {

		let (Now, Animate) = (self.now_ms(), crate::settings::animations());
		self.button.press(Now, Animate);
		Cx.notify();

	}

	fn logo_release(&mut self, Inside: bool, Cx: &mut Context<Self>) {

		if !self.button.is_pressed() {
			return;
		}
		let (Now, Animate) = (self.now_ms(), crate::settings::animations());
		self.button.release(Now, Inside, Animate);
		Cx.notify();

	}

	pub fn panel_changed(&mut self, Open: bool, Cx: &mut Context<Self>) {

		let (Now, Animate) = (self.now_ms(), crate::settings::animations());
		self.button.set_speed(super::plan::animation_speed(Cx.try_global::<crate::settings::Settings>()));
		self.button.panel_changed(Open, Now, Animate);
		Cx.notify();

	}

	fn open_glass_menu(&self, Cx: &mut App) {

		let Some((X, Y)) = fw_win::dock::panel::cursor() else { return };
		let Merged = super::host::leading_is_merged(self.mon, Cx);
		super::island_menu::open(
			super::island_menu::MenuRequest {
				kind: if Merged { Kind::Middle } else { Kind::Left },
				spot: super::island_menu::Spot::Glass,
				mon: self.mon,
				offered: Vec::new(),
				tray: false,
				anchor_x: if Merged && super::host::vertical(Cx) { Y as f32 } else { X as f32 },
				glass: self.glass.clone(),
				ime: None,
			},
			Cx,
		);

	}

	fn right_click(&mut self, At: Point<Pixels>, Shift: bool, Cx: &mut Context<Self>) {

		if super::grow_host::island_fade(self.mon, Kind::Left, Cx).is_some() {
			return;
		}
		if Shift {
			self.open_glass_menu(Cx);
			return;
		}
		if self.on_glass(At, Cx) {
			self.open_glass_menu(Cx);
		}

	}

	fn left_down(&mut self, At: Point<Pixels>, Clicks: usize, Cx: &mut Context<Self>) {

		if super::grow_host::island_fade(self.mon, Kind::Left, Cx).is_some() {
			return;
		}
		if Clicks == 2 && self.on_glass(At, Cx) {
			crate::shell::keylayer::toggle_show_desktop();
		}

	}

	fn on_glass(&self, At: Point<Pixels>, Cx: &App) -> bool {

		let K = super::host::side_size_on(self.mon, Cx);
		let [Ml, Mt, ..] = super::host::insets_on(self.mon, Kind::Left, Cx).margins;
		let Point = ((f32::from(At.x) - Ml) / K, (f32::from(At.y) - Mt) / K);
		let Vertical = super::host::vertical(Cx);
		let Point = if Vertical { (Point.1, Point.0) } else { Point };
		let Controls = if Vertical {
			let mut C = super::empty::left_controls_secondary(Search::Button);
			let Start = self.wanted_length(Cx) - plan::SIDE_PAD - pins_extra(self.pins_n) + PIN_START_GAP;
			C.extend((0..self.pins_n).map(|I| [Start + I as f32 * (PIN + 4.0f32), (fw_win::dock::layout::SIDE_HEIGHT - PIN) / 2.0, PIN, PIN]));
			C
		} else {
			let mut C = if self.mon.is_home() { super::empty::left_controls() } else { super::empty::left_controls_secondary(self.search) };
			C.extend(self.pin_boxes());
			C
		};
		let Start = Vertical || self.mon.is_home() || plan::secondary_logo(plan::shown_search(self.search));
		if Start && Point.0 < plan::SIDE_PAD + plan::LOGO {
			return false;
		}
		super::empty::side_is_empty(self.wanted_length(Cx), super::host::side_height_on(self.mon, Cx), &Controls, Point)

	}

	pub fn search_setting_changed(&mut self, Cx: &mut Context<Self>) {

		self.report_width(Cx);
		Cx.notify();

	}

	fn wanted_length(&self, Cx: &App) -> f32 {

		let Temp = self.weather.map(|O| O.text_in(self.fahrenheit));
		plan::left_length(self.mon.is_home(), self.search, super::host::vertical(Cx), super::host::leading_is_merged(self.mon, Cx), Temp.as_deref(), self.condition_text())
			+ pins_extra(self.pins_n)

	}

	fn report_width(&mut self, Cx: &mut Context<Self>) {

		super::host::set_left_pins(self.mon, self.pins_n, Cx);
		self.sync_room(Cx);
		let Wanted = self.wanted_length(Cx);
		if let Some(W) = width_to_report(self.reported, Wanted) {
			let Taken = super::host::set_width(self.mon, Kind::Left, W, Cx);
			self.reported = plan::remembered_width(self.reported, W, Taken);
		}

	}

	fn sync_content(&mut self, Cx: &App) -> bool {

		let search = super::host::content_on(self.mon, Cx).search;
		std::mem::replace(&mut self.search, search) != search

	}

	pub fn set_weather_fahrenheit(&mut self, Fahrenheit: bool, Cx: &mut Context<Self>) {

		if self.fahrenheit == Fahrenheit {
			return;
		}
		self.fahrenheit = Fahrenheit;
		self.sync_room(Cx);
		self.report_width(Cx);
		Cx.notify();

	}

	pub fn set_weather_source(&mut self, City: &str, Location: bool, Cx: &mut Context<Self>) {

		let City = City.trim().to_string();
		if City == self.city && Location == self.location && self.weather_gen != 0 {
			return;
		}
		self.weather_gen += 1;
		self.city = City.clone();
		self.location = Location;
		self.weather = None;
		self.report_width(Cx);
		Cx.notify();
		if City.is_empty() && !Location {
			return;
		}
		let Generation = self.weather_gen;
		Cx.spawn(async move |This, Cx| {
			let mut Feed = LocatedWeather::new(&City, Location);
			let mut Failures = 0u32;
			let mut GoodAt: Option<Instant> = None;
			loop {
				if !matches!(This.update(Cx, |Me, _| Me.weather_gen == Generation), Ok(true)) {
					break;
				}
				let (Back, Outcome) = Cx
					.background_executor()
					.spawn(async move {
						let O = Feed.poll();
						(Feed, O)
					})
					.await;
				Feed = Back;
				Failures = if matches!(Outcome, Outcome::Failed) { Failures + 1 } else { 0 };
				let Observation = Outcome.observation();
				let Keep = plan::keeps_last_reading(Location, &Outcome, GoodAt.map(|T| T.elapsed()));
				if Observation.is_some() {
					GoodAt = Some(Instant::now());
				}
				let Alive = This.update(Cx, |Me, Cx| {
					if Me.weather_gen != Generation {
						return false;
					}
					if !Keep {
						Me.weather = Observation;
						Me.report_width(Cx);
						Cx.notify();
					}
					true
				});
				if !matches!(Alive, Ok(true)) {
					break;
				}
				Cx.background_executor().timer(plan::next_weather_refresh(&Outcome, Failures)).await;
			}
		})
		.detach();

	}
}

fn width_to_report(Reported: f32, Wanted: f32) -> Option<f32> {
	((Wanted - Reported).abs() > 0.5).then_some(Wanted)
}

fn picture_icon(P: WeatherPicture) -> L {
	match P {
		WeatherPicture::Sun => L::Sun,
		WeatherPicture::Moon => L::Moon,
		WeatherPicture::CloudSun => L::CloudSun,
		WeatherPicture::CloudMoon => L::CloudMoon,
		WeatherPicture::Cloud => L::Cloud,
		WeatherPicture::Fog => L::CloudFog,
		WeatherPicture::Drizzle => L::CloudDrizzle,
		WeatherPicture::Rain => L::CloudRain,
		WeatherPicture::Snow => L::CloudSnow,
		WeatherPicture::Thunder => L::CloudLightning,
		WeatherPicture::Hail => L::CloudHail,
	}
}

fn pointer_probe(Me: Entity<LeftIsland>, Bounds: Bounds<Pixels>, Window: &mut Window) {

	let Moved = Me.clone();
	Window.on_mouse_event(move |E: &MouseMoveEvent, Phase, _, Cx| {
		if Phase == DispatchPhase::Bubble {
			let Inside = Bounds.contains(&E.position);
			Moved.update(Cx, |L, Cx| L.logo_pointer(Inside, Cx));
		}
	});
	Window.on_mouse_event(move |_: &MouseExitEvent, Phase, _, Cx| {
		if Phase == DispatchPhase::Bubble {
			Me.update(Cx, |L, Cx| L.logo_pointer(false, Cx));
		}
	});

}

fn is_left_click(Ev: &ClickEvent) -> bool {
	match Ev {
		ClickEvent::Mouse(Click) => Click.down.button == MouseButton::Left && Click.up.button == MouseButton::Left,
		ClickEvent::Keyboard(_) => true,
		ClickEvent::Touch(Click) => !Click.long_press,
	}
}

pub(super) fn press_start(Mon: MonId, Cx: &mut App) {
	if own_start(Cx) {
		super::panel::toggle_start_on(Mon, Cx);
	} else {
		fw_win::dock::triggers::start_menu();
	}
}

fn own_start(Cx: &App) -> bool {
	Cx.try_global::<crate::settings::Settings>().is_none_or(|S| S.dock_own_start)
}

fn start_hover_grows(Magnify: crate::settings::DockMagnify) -> bool {
	Magnify.strength() != fw_win::dock::magnify::Strength::Off
}

fn text_14<E: Styled>(El: E, K: f32) -> E {
	if K == 1.0 { El.text_sm() } else { El.text_size(px(14. * K)) }
}

impl LeftIsland {
	fn sync_custom_icon(&mut self, Path: &str, PxSize: u32, Cx: &mut Context<Self>) {

		let Trimmed = Path.trim();
		let IsSvg = std::path::Path::new(Trimmed).extension().is_some_and(|E| E.eq_ignore_ascii_case("svg"));
		let KeyPx = if IsSvg { PxSize.clamp(24, 256) } else { 0 };
		if self.custom_icon_key.0 == Trimmed && self.custom_icon_key.1 == KeyPx {
			return;
		}
		let PathChanged = self.custom_icon_key.0 != Trimmed;
		self.custom_icon_key = (Trimmed.to_string(), KeyPx);
		self.custom_icon_gen = self.custom_icon_gen.wrapping_add(1);
		let Seq = self.custom_icon_gen;
		if Trimmed.is_empty() {
			self.custom_icon = None;
			return;
		}
		if PathChanged {
			self.custom_icon = None;
		}
		let PathOwned = Trimmed.to_string();
		let DecodePx = PxSize.clamp(24, 256);
		Cx.spawn(async move |This, Cx| {
			let Media = Cx.background_executor().spawn(async move { start_button::load_custom_icon_media(&PathOwned, DecodePx) }).await;
			let _ = This.update(Cx, |Me, Cx| {
				if Me.custom_icon_gen == Seq {
					Me.custom_icon = Media;
					Cx.notify();
				}
			});
		})
		.detach();

	}
}

impl Render for LeftIsland {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		Window.keep_left_to_right(true);
		let Typed = (super::host::active(Cx) == self.mon).then(|| super::panel::typed_text(Cx)).flatten();
		let (Pal, Fallback) = super::host::frame_palette(&self.glass, Window);
		let Pal = if super::grow_host::island_fade(self.mon, Kind::Left, Cx).is_some() { super::panel::palette(Cx) } else { Pal };
		let Pressed = Pal.pressed_fill().hsla();
		let Plate = Pal.press_plate().hsla();
		let DropFill = Pal.hover_fill().hsla();
		let Secondary = Pal.text_secondary().hsla();

		self.sync_hover_grow(Cx);
		let Now = self.now_ms();
		let Frames = self.button.frames(Now);
		if self.button.moving(Now) {
			Window.request_animation_frame();
		}
		if self.sync_room(Cx) | self.sync_content(Cx)
			|| super::host::left_width_on(self.mon, Cx).and_then(|W| width_to_report(W, self.wanted_length(Cx))).is_some() {
			Cx.spawn(async move |This, Cx| {
				let _ = This.update(Cx, |Me, Cx| Me.report_width(Cx));
			})
			.detach();
		}
		let ScaleFactor = Window.scale_factor();
		let Grown = super::grow_host::island_fade(self.mon, Kind::Left, Cx);
		let Fallback = Fallback && Grown.is_none();
		let FieldHidden = Grown.is_some_and(|G| G.field_hidden);
		let WeatherAlpha = Grown.map_or(1.0, |G| G.weather);
		if Grown.is_some_and(|G| G.moving) {
			Window.request_animation_frame();
		}
		let Merged = super::host::leading_is_merged(self.mon, Cx);
		let K = if Merged {
			let (Length, Height) = self.shared_room;
			super::host::size_on(self.mon, Cx)
				.min(Length / self.wanted_length(Cx).max(1.0))
				.min(Height / fw_win::dock::layout::SIDE_HEIGHT)
				.max(0.01)
		} else {
			super::host::side_size_on(self.mon, Cx)
		};
		let Me = Cx.entity();
		let Mon = self.mon;
		let LogoGlass = self.glass.clone();
		let Vertical = super::host::vertical(Cx);
		let Shown = plan::shown_search(self.search);
		let ShowLogo = Vertical || self.mon.is_home() || plan::secondary_logo(Shown);
		let Button = Vertical || Shown == Some(Search::Button);
		let CompactThin = Merged && self.shared_compact;
		let LeadPad = if Merged { plan::MERGED_PAD } else { plan::SIDE_PAD };
		let LeadGap = if Merged { plan::merged_gap() } else { plan::LOGO_GAP };
		let MergedBase = Self::merged_icon_size(self.shared_sq_icon);
		let LogoBase = if Merged { MergedBase } else { plan::LOGO };
		let SearchBtnBase = if Merged { MergedBase } else { plan::SEARCH_BUTTON };
		let SlotW = if Merged && !CompactThin { plan::MERGED_ICON } else { LogoBase };
		let NonCompactPad = if Merged && !CompactThin { (plan::MERGED_ICON - LogoBase).max(0.0) * 0.5 } else { 0.0 };
		let SharedMag = if Merged { self.shared_mag } else { None };
		let MagAt = |Center: f32| -> f32 {
			match SharedMag {
				Some((P, Presence, Strength)) => fw_win::dock::magnify::factor(P - Center, Strength, Presence),
				None => 1.0,
			}
		};
		let LogoMag = if ShowLogo { MagAt(plan::MERGED_PAD + SlotW / 2.0) } else { 1.0 };
		let SearchCenter = plan::MERGED_PAD + if ShowLogo { SlotW + plan::merged_gap() } else { 0.0 } + SlotW / 2.0;
		let SearchMag = if Shown.is_some() && Button { MagAt(SearchCenter) } else { 1.0 };
		let CompactRemoved = if CompactThin { self.leading_compact_removed(self.shared_sq_icon, Cx) } else { 0.0 };
		let PinsBase = if self.pins_n > 0 { self.wanted_length(Cx) - CompactRemoved - pins_extra(self.pins_n) - plan::left_trailing_pad(Merged) + PIN_START_GAP } else { 0.0 };
		let LogoSize = LogoBase * LogoMag;
		let LogoK = K * (LogoSize / plan::LOGO);
		let StartIconPath = Cx.try_global::<crate::settings::Settings>().map(|S| S.dock_start_icon.clone()).unwrap_or_default();
		let PeakMul = if Merged { (plan::MERGED_ICON / plan::LOGO) * fw_win::dock::magnify::MAX_PEAK } else { 1.0 };
		let IconPx = ((plan::LOGO * K * ScaleFactor * start_button::OVERSHOOT * PeakMul).ceil() as u32).clamp(24, 256);
		self.sync_custom_icon(&StartIconPath, IconPx, Cx);
		let LogoEl = if let Some(Media) = self.custom_icon.as_ref() {
			let (Img, NextMs) = if crate::settings::animations() {
				Media.frame_at(Now)
			} else {
				(&Media.frames[0].image, None)
			};
			if let Some(WaitMs) = NextMs
				&& !self.icon_timer_armed
			{
				self.icon_timer_armed = true;
				Cx.spawn(async move |This, Cx| {
					Cx.background_executor().timer(Duration::from_millis(WaitMs.clamp(16, 2000))).await;
					let _ = This.update(Cx, |Me, Cx| {
						Me.icon_timer_armed = false;
						Cx.notify();
					});
				})
				.detach();
			}
			start_button::custom_logo(Img.clone(), Frames, LogoK, ScaleFactor).into_any_element()
		} else {
			start_button::logo(Frames, LogoK, ScaleFactor, Pal.mix, crate::seasonal::on_dock(Cx), Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_start_logo_round)).into_any_element()
		};
		let Logo = div()
			.id("dock-logo")
			.relative()
			.when(!Merged && !Vertical, |D| D.h_full().ml(px(-plan::SIDE_PAD * K)).pl(px(plan::SIDE_PAD * K)))
			.when(!Merged && Vertical, |D| D.w_full().mt(px(-plan::SIDE_PAD * K)).pt(px(plan::SIDE_PAD * K)))
			.when(Merged, |D| D.size(px(LogoSize * K)))
			.flex_shrink_0()
			.when(NonCompactPad > 0.0 && !Vertical, |D| D.mx(px(NonCompactPad * K)))
			.when(NonCompactPad > 0.0 && Vertical, |D| D.my(px(NonCompactPad * K)))
			.flex()
			.items_center()
			.justify_center()
			.cursor_pointer()
			.child(div().relative().flex_shrink_0().size(px(LogoSize * K)).flex().items_center().justify_center().child(LogoEl))
			.child(canvas(|_, _, _| (), move |Bounds, _, Window, _| pointer_probe(Me, Bounds, Window)).absolute().top_0().left_0().size_full())
			.on_mouse_down(MouseButton::Left, Cx.listener(|Me, _, _, Cx| Me.logo_press(Cx)))
			.on_mouse_up(MouseButton::Right, move |Ev: &MouseUpEvent, _, Cx| {
				if Ev.modifiers.shift {
					return;
				}
				Cx.stop_propagation();
				super::sys_menu::open(Mon, LogoGlass.clone(), Cx);
			})
			.on_mouse_up(MouseButton::Left, Cx.listener(|Me, _, _, Cx| Me.logo_release(true, Cx)))
			.on_mouse_up_out(MouseButton::Left, Cx.listener(|Me, _, _, Cx| Me.logo_release(false, Cx)))
			.on_click(move |Ev, _, Cx| {
				if is_left_click(Ev) {
					press_start(Mon, Cx);
				}
			});

		let SearchBtnSize = SearchBtnBase * SearchMag;
		let SearchK = if Button { K * (SearchBtnSize / plan::SEARCH_BUTTON) } else { K };
		let FieldAlign = if Merged && !Button && !Vertical { ((LogoBase - plan::SEARCH_H) * 0.5).max(0.0) } else { 0.0 };
		let search = Shown.is_some().then(|| h_flex()
			.id("dock-search")
			.flex_shrink_0()
			.when(!Vertical && ShowLogo, |D| D.ml(px((LeadGap + if Button { NonCompactPad } else { 0.0 }) * K)))
			.when(Vertical && ShowLogo, |D| D.mt(px((LeadGap + if Button { NonCompactPad } else { 0.0 }) * K)))
			.when(Button && !ShowLogo && NonCompactPad > 0.0 && !Vertical, |D| D.ml(px(NonCompactPad * K)))
			.when(Button && !ShowLogo && NonCompactPad > 0.0 && Vertical, |D| D.mt(px(NonCompactPad * K)))
			.when(Button && NonCompactPad > 0.0 && !Vertical, |D| D.mr(px(NonCompactPad * K)))
			.when(Button && NonCompactPad > 0.0 && Vertical, |D| D.mb(px(NonCompactPad * K)))
			.when(FieldAlign > 0.0, |D| D.mb(px(FieldAlign * K)))
			.w(px(if Button { SearchBtnSize } else { plan::SEARCH_W } * K))
			.h(px(if Button { SearchBtnSize } else { plan::SEARCH_H } * K))
			.when(!Button, |D| D.px(px(plan::FIELD_PAD_X * K)).gap(px(plan::FIELD_GAP * K)))
			.items_center()
			.when(Button, |D| D.justify_center())
			.rounded_full()
			.bg(Pal.field_fill().hsla())
			.relative()
			.when(crate::seasonal::on_dock(Cx), |D| D.child(crate::seasonal::frost(if Button { SearchBtnSize } else { plan::SEARCH_H } * K / 2.0, Pal.mix < 0.5)))
			.when(FieldHidden, |D| {
				D.opacity(0.0)
					.cursor_text()
					.on_mouse_down(MouseButton::Left, |_, _, Cx| super::panel::focus_start_field(Cx))
					.on_mouse_down(MouseButton::Right, |Ev, Window, Cx| {
						Cx.stop_propagation();
						let Pos = Window.bounds().origin + Ev.position;
						Cx.defer(move |Cx| super::panel::start_field_context_menu(Pos, Cx));
					})
			})
			.when(!FieldHidden, |D| D.cursor_pointer().hover(move |S| S.bg(Pressed)).active(move |S| S.bg(Plate)))
			.child(Icon::new(L::Search).size(px(plan::FIELD_ICON * SearchK)).text_color(Secondary))
			.when(!Button, |D| {
				D.child(match Typed {
					Some(Text) => text_14(div().flex_1().min_w_0().truncate(), K).child(Text),
					None => text_14(div(), K).text_color(Secondary).child(t!("Ara")),
				})
			})
			.when(!FieldHidden, |D| {
				D.on_click(move |Ev, _, Cx| {
					if !is_left_click(Ev) {
						return;
					}
					if own_start(Cx) && !Cx.global::<crate::settings::Settings>().dock_search_hypersearch {
						super::panel::toggle_start_on(Mon, Cx);
					} else {
						super::actions::open_quick_search();
					}
				})
				.on_mouse_up(MouseButton::Right, Cx.listener(|Me, _, _, Cx| {
					Cx.stop_propagation();
					Me.open_glass_menu(Cx);
				}))
			}));

		let Words = if Vertical { None } else { self.condition_text() };
		let Weather = self.weather.map(|O| {
			let Temp = O.text_in(self.fahrenheit);
			let Column = px(plan::weather_text_width(&Temp, Words) * K);
			let Text = match Words {
				Some(Words) => v_flex()
					.w(Column)
					.flex_shrink_0()
					.overflow_hidden()
					.child(text_14(div(), K).line_height(px(17. * K)).child(Temp))
					.child(div().text_size(px(11. * K)).line_height(px(14. * K)).text_color(Secondary).truncate().child(Words))
					.into_any_element(),
				None => text_14(div(), K).child(Temp).into_any_element(),
			};
			h_flex()
				.when(!Vertical, |D| D.ml(px(plan::WEATHER_GAP * K)).gap(px(plan::WEATHER_TEXT_GAP * K)))
				.when(Vertical, |D| D.flex_col().mt(px(plan::WEATHER_GAP * K)).gap(px(2. * K)))
				.items_center()
				.opacity(WeatherAlpha)
				.when(FieldHidden, |D| {
					D.cursor_text()
						.on_mouse_down(MouseButton::Left, |_, _, Cx| super::panel::focus_start_field(Cx))
						.on_mouse_down(MouseButton::Right, |Ev, Window, Cx| {
							Cx.stop_propagation();
							let Pos = Window.bounds().origin + Ev.position;
							Cx.defer(move |Cx| super::panel::start_field_context_menu(Pos, Cx));
						})
				})
				.child(Icon::new(picture_icon(plan::weather_picture(O.code, O.is_day))).size(px(plan::WEATHER_ICON * K)).text_color(Pal.text().hsla()))
				.child(Text)
		});

		let Launchers = (self.pins_n > 0)
			.then(|| super::host::middle_island_on(self.mon, Cx).map(|M| M.read(Cx).left_pins(24.0 * K * ScaleFactor)))
			.flatten()
			.filter(|P| !P.is_empty())
			.map(|Pins| {
				let Hover = Pal.hover_fill().hsla();
				let mut Row = h_flex().when(!Vertical, |D| D.ml(px(PIN_START_GAP * K))).when(Vertical, |D| D.flex_col().mt(px(PIN_START_GAP * K))).gap(px(4.0f32 * K)).items_center();
				for (I, (App, Picture)) in Pins.into_iter().enumerate() {
					let Glass = self.glass.clone();
					let (ForClick, ForMenu, MenuPic) = (App.clone(), App.clone(), Picture.clone());
					let (ForCarry, CarryPic) = (App.clone(), Picture.clone());
					let (ForPreview, PreviewPic) = (App.clone(), Picture.clone());
					let Mon = self.mon;
					let (Running, InFront) = (App.running(), App.active);
					let (Dw, Dh) = super::look::running_dot_size(InFront);
					let Dot = Pal.running_dot(InFront).hsla();
					let PinMag = MagAt(PinsBase + I as f32 * (PIN + 4.0f32) + PIN / 2.0);
					let Pk = K * PinMag;
					let Face: AnyElement = match Picture {
						Some(Im) => gpui::img(Im).size(px(24. * Pk)).into_any_element(),
						None => text_14(div(), Pk).child(plan::initial(&App.name)).into_any_element(),
					};
					Row = Row.child(
						div()
							.id(("dock-left-pin", I))
							.size(px(PIN * Pk))
							.flex()
							.items_center()
							.justify_center()
							.rounded(px(8. * Pk))
							.cursor_pointer()
							.hover(move |S| S.bg(Hover))
							.active(move |S| S.bg(Plate))
							.relative()
							.child(Face)
							.when(Running, |D| {
								D.child(
									div()
										.absolute()
										.when(!Vertical, |D| D.bottom(px(1. * K)).left(px((PIN * PinMag - Dw) / 2. * K)).w(px(Dw * K)).h(px(Dh * K)))
										.when(Vertical, |D| D.right(px(1. * K)).top(px((PIN * PinMag - Dw) / 2. * K)).w(px(Dh * K)).h(px(Dw * K)))
										.rounded_full()
										.bg(Dot),
								)
							})
							.on_hover(Cx.listener(move |Me, On: &bool, Window, Cx| Me.launcher_hover(*On, &ForPreview, &PreviewPic, Window, Cx)))
							.on_mouse_down(MouseButton::Left, Cx.listener(move |Me, _: &MouseDownEvent, _, Cx| Me.launcher_pressed(ForCarry.clone(), CarryPic.clone(), Cx)))
							.on_click(Cx.listener(move |Me, _, _, Cx| {
								if std::mem::take(&mut Me.swallow_click) {
									return;
								}
								super::hover_preview::clicked(Cx);
								super::actions::click_app_reporting(&ForClick, fw_win::dock::foreground_root(), super::open_here::wish(Me.mon, &ForClick, Cx), |_| {})
							}))
							.on_mouse_up(MouseButton::Right, move |Ev: &MouseUpEvent, Window, Cx| {
								if Ev.modifiers.shift {
									return;
								}
								Cx.stop_propagation();
								if !super::host::claim_active(Mon, Cx) {
									super::panel::close(fw_win::dock::panel::CloseCause::ClickOutside, Cx);
									super::host::force_active(Mon, Cx);
								}
								let AnchorX = if super::host::vertical(Cx) { (f32::from(Window.bounds().origin.y) + f32::from(Ev.position.y)) * Window.scale_factor() } else { (f32::from(Window.bounds().origin.x) + f32::from(Ev.position.x)) * Window.scale_factor() };
								super::app_menu::open(super::app_menu::MenuRequest { app: ForMenu.clone(), icon: MenuPic.clone(), anchor_x: AnchorX, glass: Glass.clone() }, Cx);
							}),
					);
				}
				Row
			});

		let snow = (!Merged && Grown.is_none() && crate::seasonal::on_dock(Cx) && !self.glass.borrow().merged() && !super::snow_strip::covers(self.mon, Cx))
			.then(|| crate::seasonal::snow_cap(None, fw_win::dock::layout::radius() * K, Pal.mix < 0.5));
		let Hint = if Merged { None } else { super::drop_hint::overlay(super::drop_hint::left(Cx), Pal, None, px(fw_win::dock::layout::radius() * K), true) };
		(if Merged { div().size_full() } else { super::host::island_box(Pal, Fallback, K).children(snow) })
			.children(Hint)
			.when(!Merged, |D| D
				.on_mouse_up(MouseButton::Right, Cx.listener(|Me, Ev: &MouseUpEvent, _, Cx| Me.right_click(Ev.position, Ev.modifiers.shift, Cx)))
				.on_mouse_down(MouseButton::Left, Cx.listener(|Me, Ev: &MouseDownEvent, _, Cx| Me.left_down(Ev.position, Ev.click_count, Cx)))
				.drag_over::<ExternalPaths>(move |S, _, _, _| S.bg(DropFill).rounded(px(fw_win::dock::layout::radius() * K)))
				.on_drop(Cx.listener(|_, Paths: &ExternalPaths, _, Cx| super::own_pins::pin_left_paths(Paths.paths().to_vec(), Cx))))
			.child(h_flex().size_full()
				.when(!Vertical, |D| D.pl(px(LeadPad * K)).pr(px(plan::left_trailing_pad(Merged) * K)))
				.when(Vertical, |D| D.flex_col().pt(px(LeadPad * K)).pb(px(plan::left_trailing_pad(Merged) * K)))
				.when(!Merged, |D| D.items_center())
				.when(Merged, |D| {
					D.items_end()
						.when(!Vertical, |D| D.pb(px(self.shared_baseline * K)))
						.when(Vertical, |D| D.pr(px(self.shared_baseline * K)))
				}).when(ShowLogo, |D| D.child(Logo)).children(search).children(Weather).children(Launchers))

	}
}

#[cfg(test)]
mod tests {
	use super::{WeatherPicture, carry_begins, is_left_click, island_width, pin_boxes_from, picture_icon, start_hover_grows, width_to_report};

	#[test]
	fn a_pressed_launcher_is_in_the_hand_only_after_the_pointer_has_moved_away() {

		assert!(!carry_begins((100, 100), (100, 100)));
		assert!(!carry_begins((100, 100), (106, 94)), "a hand that trembles on a click is still a click");
		assert!(carry_begins((100, 100), (107, 100)));
		assert!(carry_begins((100, 100), (100, 90)));

	}

	#[test]
	fn start_logo_only_grows_when_magnification_grows_icons() {

		use crate::settings::DockMagnify;
		assert!(!start_hover_grows(DockMagnify::Off));
		assert!(!start_hover_grows(DockMagnify::Highlight));
		assert!(start_hover_grows(DockMagnify::Subtle));
		assert!(start_hover_grows(DockMagnify::Full));

	}

	#[test]
	fn only_primary_clicks_activate_start_and_search() {

		use gpui::{ClickEvent, KeyboardClickEvent, MouseButton, MouseClickEvent, MouseDownEvent, MouseUpEvent, TouchClickEvent};
		let Mouse = |Down, Up| {
			ClickEvent::Mouse(MouseClickEvent {
				down: MouseDownEvent { button: Down, ..Default::default() },
				up: MouseUpEvent { button: Up, ..Default::default() },
			})
		};
		assert!(is_left_click(&Mouse(MouseButton::Left, MouseButton::Left)));
		assert!(!is_left_click(&Mouse(MouseButton::Right, MouseButton::Right)));
		assert!(!is_left_click(&Mouse(MouseButton::Left, MouseButton::Right)));
		assert!(!is_left_click(&Mouse(MouseButton::Right, MouseButton::Left)));
		assert!(!is_left_click(&Mouse(MouseButton::Middle, MouseButton::Middle)));
		assert!(is_left_click(&ClickEvent::Keyboard(KeyboardClickEvent::default())));
		assert!(is_left_click(&ClickEvent::Touch(TouchClickEvent { long_press: false, ..Default::default() })));
		assert!(!is_left_click(&ClickEvent::Touch(TouchClickEvent { long_press: true, ..Default::default() })));

	}

	#[test]
	fn the_islands_width_is_told_when_it_changes_by_half_a_pixel_or_more() {

		assert_eq!(width_to_report(330.0, 372.0), Some(372.0));
		assert_eq!(width_to_report(330.0, 330.2), None, "a change below half a pixel is no change");
		assert_eq!(width_to_report(372.0, 330.0), Some(330.0));

	}

	#[test]
	fn a_secondary_island_holds_its_launchers_inside_its_width() {

		use fw_win::dock::monitors::Search;
		for search in [Search::Field, Search::Button] {
			let Base = super::plan::left_width_secondary(search);
			let Boxes = pin_boxes_from(Base, 2);
			assert_eq!(Boxes.len(), 2);
			assert!(Boxes[0][0] > Base - super::plan::SIDE_PAD, "{search:?}: the first launcher stands after the search");
			let Last = Boxes.last().unwrap();
			assert_eq!(Last[0] + Last[2] + super::plan::SIDE_PAD, island_width(Base, 2), "{search:?}: the last launcher ends one padding before the edge");
			assert_eq!(island_width(Base, 0), Base, "{search:?}: no launchers, no extra width");
		}

	}

	#[test]
	fn different_conditions_get_different_pictures() {

		use WeatherPicture::*;
		let All = [Sun, Moon, CloudSun, CloudMoon, Cloud, Fog, Drizzle, Rain, Snow, Thunder, Hail];
		let Icons: std::collections::HashSet<_> = All.iter().map(|P| format!("{:?}", picture_icon(*P))).collect();
		assert_eq!(Icons.len(), All.len(), "two conditions share a picture");

	}
}

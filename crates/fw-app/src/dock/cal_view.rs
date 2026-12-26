use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::dock::calendar::{self, CalendarLocale, Date, Grid, Key};
use fw_win::dock::clock;
use fw_win::dock::panel::{self as geo, CloseCause};

use super::cal_feed::FeedDay;
use super::panel_parts::{self, Look};
use crate::glass_watch::{self, PopupGlass};
use crate::t;

pub const WIDTH: f32 = 340.0;

const AGENDA_H: f32 = 3usize as f32 * 22.0f32 + 22.0f32;

fn marks(Days: &[FeedDay]) -> HashMap<Date, Vec<usize>> {

	let mut Out: HashMap<Date, Vec<usize>> = HashMap::new();
	for D in Days {
		let Day = &D.event.day;
		if let Some(date) = Date::new(chrono::Datelike::year(Day), chrono::Datelike::month(Day) as u8, chrono::Datelike::day(Day) as u8) {
			Out.entry(date).or_default().extend(&D.feeds);
		}
	}
	for Feeds in Out.values_mut() {
		Feeds.sort_unstable();
		Feeds.dedup();
	}
	Out

}

const FEED_COLOURS: [u32; 5] = [0xFF9F0A, 0x30D158, 0xBF5AF2, 0xFF453A, 0x0A84FF];

fn feed_colours(Chosen: &[Option<u32>], Accent: Hsla) -> Vec<Hsla> {

	let Alike = |A: Hsla, B: Hsla| {
		let Turn = (A.h - B.h).abs();
		A.s > 0.3 && B.s > 0.3 && Turn.min(1.0 - Turn) < 0.06
	};
	let Own = |C: u32| Hsla::from(rgb(C));
	let mut Free: Vec<Hsla> = FEED_COLOURS.into_iter().map(Own).collect();
	Free.retain(|C| !Alike(*C, Accent) && !Chosen.iter().flatten().any(|O| Alike(*C, Own(*O))));
	let mut Next = Free.iter().copied().cycle();
	Chosen
		.iter()
		.enumerate()
		.map(|(I, C)| match C {
			Some(C) => Own(*C),
			None if I == 0 => Accent,
			None => Next.next().unwrap_or(Accent),
		})
		.collect()

}

fn share_lines(Needed: &[usize], Room: usize) -> Vec<usize> {

	let mut Lines = vec![1; Needed.len()];
	for _ in Needed.len()..Room {
		let Short = Lines.iter_mut().zip(Needed).filter(|(Has, Needs)| **Has < **Needs).min_by_key(|(Has, _)| **Has);
		match Short {
			Some((Has, _)) => *Has += 1,
			None => break,
		}
	}
	Lines

}

fn lines_of(Text: &str, Width: f32, Window: &Window) -> usize {

	let Text: SharedString = Text.to_string().into();
	let Run = Window.text_style().to_run(Text.len());
	let Shaped = Window.text_system().shape_text(Text, px(13.0f32), &[Run], Some(px(Width)), None);
	Shaped.map_or(1, |Lines| Lines.iter().map(|L| L.wrap_boundaries().len() + 1).sum::<usize>().max(1))

}

fn dot(Colour: Hsla) -> Div {
	div().size(px(4.0f32)).flex_shrink_0().rounded_full().bg(Colour)
}

pub fn height() -> f32 {

	let Others = clock::other_clocks().len() as f32;
	let Agenda = if super::cal_feed::has_feed() { AGENDA_H + 8.0f32 } else { 0.0 };
	2.0 * 16.0f32 + 28.0f32 + 36.0f32 + 24.0f32 + 6.0 * 36.0f32 + 52.0f32 + 40.0f32 + 4.0 * 8.0f32 + Others * 22.0f32 + Agenda

}

pub fn size() -> (f32, f32) {
	(WIDTH, height())
}

fn calendar_lang(Lang: crate::i18n::Lang) -> CalendarLocale {
	match Lang {
		crate::i18n::Lang::System => CalendarLocale::System,
		crate::i18n::Lang::Tr => CalendarLocale::Turkish,
		crate::i18n::Lang::En => CalendarLocale::English,
		Tag @ crate::i18n::Lang::Other(_) => CalendarLocale::Named(Tag.code()),
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalModel {
	pub chosen: Date,
	pub today: Date,
}

impl CalModel {
	pub fn new(Today: Date) -> CalModel {
		CalModel { chosen: Today, today: Today }
	}

	pub fn key(&mut self, key: Key) {
		self.chosen = calendar::key_target(self.chosen, key, self.today);
	}

	pub fn step_month(&mut self, N: i32) {
		self.chosen = self.chosen.add_months(N);
	}

	pub fn can_step(&self, N: i32) -> bool {
		self.chosen.add_months(N).year != self.chosen.year || self.chosen.add_months(N).month != self.chosen.month
	}

	pub fn go_today(&mut self) {
		self.chosen = self.today;
	}

	pub fn pick(&mut self, D: Date) {
		self.chosen = D.clamped();
	}

	pub fn new_day(&mut self, Today: Date) {

		if self.chosen == self.today {
			self.chosen = Today;
		}
		self.today = Today;

	}

	pub fn grid(&self, FirstDow: u8) -> Grid {
		calendar::month_grid(self.chosen.year, self.chosen.month, FirstDow, Some(self.today))
	}
}

pub fn ms_to_next_second(Millisecond: u16) -> u64 {
	(1000 - u64::from(Millisecond.min(999))).max(1)
}

pub struct CalView {
	hwnd: isize,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	shown: bool,
	closing: bool,
	anim: Option<(Instant, bool)>,
	focus: FocusHandle,
	stops: RefCell<HashMap<(&'static str, usize), FocusHandle>>,
	model: CalModel,
	first_dow: u8,
	labels: calendar::LocalizedLabels,
	pattern: String,
	am: String,
	pm: String,
	other_clocks: Vec<clock::OtherClock>,
	_tick: Option<Task<()>>,
	hot_day: Option<usize>,
}

impl CalView {
	pub fn new(Window: &mut Window, Cx: &mut Context<Self>) -> Self {
		CalView {
			hwnd: crate::look::window::hwnd_of(Window),
			popup: None,
			_watch: None,
			shown: false,
			closing: false,
			anim: None,
			focus: Cx.focus_handle(),
			hot_day: None,
			stops: RefCell::new(HashMap::new()),
			model: CalModel::new(calendar::today()),
			first_dow: 0,
			labels: calendar::LocalizedLabels::default(),
			pattern: "HH:mm:ss".into(),
			am: "AM".into(),
			pm: "PM".into(),
			other_clocks: Vec::new(),
			_tick: None,
		}
	}

	fn stop(&self, key: &'static str, I: usize, Cx: &mut Context<Self>) -> FocusHandle {
		self.stops.borrow_mut().entry((key, I)).or_insert_with(|| Cx.focus_handle().tab_stop(true)).clone()
	}

	pub fn on_open(&mut self, _dark: bool, _window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.anim = Some((Instant::now(), true));
		self.model = CalModel::new(calendar::today());
		self.first_dow = calendar::first_day_of_week();
		self.labels = calendar::LocalizedLabels::default();
		self.pattern = calendar::long_time_pattern();
		let F = clock::system_formats();
		self.am = F.am;
		self.pm = F.pm;
		self.other_clocks = clock::other_clocks();
		self.start_ticker(Cx);
		Cx.notify();

	}

	pub fn on_reopen(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.anim = None;
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	pub fn on_shown(&mut self, Dark: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		if self.popup.is_none() && self.shown {
			self.popup = Some(match super::grow_host::shape_for_attach(super::panel::CALENDAR, Cx) {
				Some((Shape, Radius)) => PopupGlass::start_dock_panel_shaped(self.hwnd, Dark, Shape, Radius),
				None => PopupGlass::start_dock_panel(self.hwnd, Dark),
			});
			self._watch = Some(glass_watch::watch(Cx, |This: &mut Self| This.popup.as_mut()));
		}
		Window.focus(&self.focus, Cx);
		Cx.notify();

	}

	pub fn on_close(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.closing = true;
		self.anim = Some((Instant::now(), false));
		Cx.notify();

	}

	pub fn on_hidden(&mut self, _window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = false;
		self.anim = None;
		self.popup = None;
		self._watch = None;
		self._tick = None;
		self.hot_day = None;
		Cx.notify();

	}

	fn start_ticker(&mut self, Cx: &mut Context<Self>) {
		self._tick = Some(Cx.spawn(async move |This, Cx| {
			loop {
				let Wait = ms_to_next_second(clock::local_time().millisecond) + 5;
				Cx.background_executor().timer(Duration::from_millis(Wait)).await;
				let Alive = This.update(Cx, |Me, Cx| {
					if !Me.shown {
						return false;
					}
					Me.model.new_day(calendar::today());
					Cx.notify();
					true
				});
				if !matches!(Alive, Ok(true)) {
					break;
				}
			}
		}));
	}

	fn live(&self) -> bool {
		self.shown && !self.closing
	}

	fn open_settings(&mut self, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		self.closing = true;
		panel_parts::open_uri("ms-settings:dateandtime");
		Cx.defer(|Cx| super::panel::close(CloseCause::Chosen, Cx));

	}

	fn time_text(&self) -> String {
		clock::format_pattern(&self.pattern, &clock::local_time(), &self.am, &self.pm)
	}

	fn render_others(&self, look: &Look) -> Vec<AnyElement> {

		if self.other_clocks.is_empty() {
			return Vec::new();
		}
		let Today = clock::local_time();
		let Short = self.pattern.replace(":ss", "").replace(".ss", "");
		self.other_clocks
			.iter()
			.filter_map(|C| {
				let T = C.now()?;
				let mut When = clock::format_pattern(&Short, &T, &self.am, &self.pm);
				if (T.year, T.month, T.day) != (Today.year, Today.month, Today.day) {
					When = format!("{When}  {:02}.{:02}", T.day, T.month);
				}
				Some(
					h_flex()
						.h(px(22.0f32))
						.flex_shrink_0()
						.justify_between()
						.items_center()
						.px_2()
						.child(div().text_color(look.pal.text_secondary().hsla()).truncate().child(C.name.clone()))
						.child(div().child(When))
						.into_any_element(),
				)
			})
			.collect()

	}

	fn render_nav(&self, look: &Look, Labels: &calendar::LocalizedLabels, Cx: &mut Context<Self>) -> AnyElement {

		let (PrevOk, NextOk) = (self.model.can_step(-1), self.model.can_step(1));
		let (PrevFocus, TitleFocus, NextFocus) = (self.stop("cal-prev", 0, Cx), self.stop("cal-title", 0, Cx), self.stop("cal-next", 0, Cx));
		let (Hover, Pressed, Ring) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla(), look.accent);
		let Title = div()
			.id("cal-title")
			.flex_1()
			.min_w_0()
			.h(px(36.0f32 - 4.0))
			.px(px(8.))
			.flex()
			.items_center()
			.rounded(px(8.))
			.border_2()
			.border_color(transparent_black())
			.cursor_pointer()
			.text_size(px(14.))
			.font_weight(FontWeight::SEMIBOLD)
			.track_focus(&TitleFocus)
			.focus_visible(move |S| S.border_color(Ring))
			.hover(move |S| S.bg(Hover))
			.active(move |S| S.bg(Pressed))
			.tooltip(move |_, Cx| fw_ui::tooltip::label(t!("Bugüne dön"), Cx))
			.child(Labels.month_title().to_owned())
			.on_click(Cx.listener(|This, _, _, Cx| {
				This.model.go_today();
				Cx.notify();
			}));
		h_flex()
			.h(px(36.0f32))
			.flex_shrink_0()
			.items_center()
			.gap(px(4.))
			.child(Title)
			.child(
				panel_parts::round_button("cal-prev", L::ChevronLeft, 32.0, look, Some(&PrevFocus), Some(t!("Önceki ay")), PrevOk).on_click(Cx.listener(|This, _, _, Cx| {
					This.model.step_month(-1);
					Cx.notify();
				})),
			)
			.child(
				panel_parts::round_button("cal-next", L::ChevronRight, 32.0, look, Some(&NextFocus), Some(t!("Sonraki ay")), NextOk).on_click(Cx.listener(|This, _, _, Cx| {
					This.model.step_month(1);
					Cx.notify();
				})),
			)
			.into_any_element()

	}

	fn render_grid(&self, look: &Look, Labels: &calendar::LocalizedLabels, Cx: &mut Context<Self>) -> AnyElement {

		let Secondary = look.pal.text_secondary().hsla();
		let Hover = look.pal.hover_fill().hsla();
		let mut Heads = h_flex().w_full().h(px(24.0f32)).flex_shrink_0();
		let ShowWeeks = Cx.global::<crate::settings::Settings>().dock_calendar_weeks;
		let WeekLabel = |Text: String| {
			div().w(px(28.0f32)).flex_shrink_0().flex().items_center().justify_center()
				.text_size(px(11.)).text_color(Secondary).font_weight(FontWeight::SEMIBOLD).child(Text)
		};
		if ShowWeeks {
			Heads = Heads.child(WeekLabel("ISO".to_owned()));
		}
		for Wd in calendar::column_weekdays(self.first_dow) {
			Heads = Heads.child(div().flex_1().min_w_0().flex().items_center().justify_center().text_xs().text_color(Secondary).child(Labels.day_short(Wd).to_owned()));
		}
		let mut Rows = v_flex().w_full().flex_shrink_0().child(Heads);
		let grid = self.model.grid(self.first_dow);
		let Marked = match (grid.first().and_then(|R| R.first()), grid.last().and_then(|R| R.last())) {
			(Some(A), Some(B)) if super::cal_feed::has_feed() => marks(&super::cal_feed::events(A.date, B.date)),
			_ => Default::default(),
		};
		let Several = super::cal_feed::several();
		let Colours = feed_colours(&super::cal_feed::colours(), look.accent);
		for (R, Row) in grid.iter().enumerate() {
			let mut Line = h_flex().w_full().h(px(36.0f32)).flex_shrink_0();
			if ShowWeeks {
				Line = Line.child(WeekLabel(format!("{:02}", calendar::row_iso_week(Row))));
			}
			for (C, Cell) in Row.iter().enumerate() {
				let date = Cell.date;
				let Chosen = date == self.model.chosen && !Cell.today;
				let (Text, Fill) = if Cell.today {
					(look.on_accent, Some(look.accent))
				} else if Cell.in_month {
					(look.pal.text().hsla(), None)
				} else {
					(Secondary.opacity(0.55), None)
				};
				let Ring = look.accent;
				let Idx = R * 7 + C;
				let IsHot = self.hot_day == Some(Idx);
				Line = Line.child(
					div()
						.id(("cal-day", R * 7 + C))
						.flex_1()
						.min_w_0()
						.h(px(36.0f32))
						.flex()
						.items_center()
						.justify_center()
						.cursor_pointer()
						.child(
							div()
								.size(px(36.0f32 - 4.0))
								.flex()
								.items_center()
								.justify_center()
								.rounded_full()
								.border_2()
								.border_color(if Chosen { Ring } else { transparent_black() })
								.text_size(px(13.))
								.text_color(Text)
								.when_some(Fill, |D, F| D.bg(F).font_weight(FontWeight::SEMIBOLD))
								.when(IsHot && Fill.is_none(), move |D| D.bg(Hover))
								.when(IsHot, |D| D.shadow_md())
								.relative()
								.child(date.day.to_string())
								.when_some(Marked.get(&date), |D, Feeds| {
									let Plate = Cell.today && Several;
									let Dots = Feeds.iter().take(3usize).map(|F| {
										dot(if Cell.today && !Several { look.on_accent } else { Colours.get(*F).copied().unwrap_or(look.accent) })
									});
									let Dots = h_flex().gap(px(2.)).children(Dots).when(Plate, |D| D.p(px(1.)).rounded_full().bg(look.on_accent));
									D.child(h_flex().absolute().bottom(px(if Plate { 2. } else { 3. })).left_0().right_0().justify_center().child(Dots))
								}),
						)
						.on_hover(Cx.listener(move |This, On: &bool, _, Cx| {
							let Next = if *On { Some(Idx) } else if This.hot_day == Some(Idx) { None } else { This.hot_day };
							if This.hot_day != Next {
								This.hot_day = Next;
								Cx.notify();
							}
						}))
						.on_click(Cx.listener(move |This, _, _, Cx| {
							This.model.pick(date);
							Cx.notify();
						})),
				);
			}
			Rows = Rows.child(Line);
		}
		Rows.into_any_element()

	}

	fn render_agenda(&self, look: &Look, Window: &Window) -> Option<AnyElement> {

		if !super::cal_feed::has_feed() {
			return None;
		}
		let Secondary = look.pal.text_secondary().hsla();
		let Day = super::cal_feed::events(self.model.chosen, self.model.chosen);
		let mut Col = v_flex().h(px(AGENDA_H)).flex_shrink_0().overflow_hidden();
		if Day.is_empty() {
			Col = Col.child(div().h(px(22.0f32)).flex().items_center().text_color(Secondary).child(t!("Etkinlik yok")));
		}
		let Several = super::cal_feed::several();
		let Colours = feed_colours(&super::cal_feed::colours(), look.accent);
		let Needed: Vec<usize> = Day
			.iter()
			.take(3usize)
			.map(|D| {
				let Place = if D.event.location.is_empty() { 0.0 } else { 90.0f32 + 8.0f32 };
				let Title = WIDTH - 2.0 * 16.0f32 - 52.0f32 - 8.0f32 - Place - if Several { 4.0f32 + 8.0f32 } else { 0.0 };
				let PlaceLines = if D.event.location.is_empty() { 1 } else { lines_of(&D.event.location, 90.0f32, Window) };
				lines_of(&D.event.summary, Title, Window).max(PlaceLines)
			})
			.collect();
		let Room = if Day.len() > 3usize { 3usize } else { 3usize + 1 };
		for (FeedDay { feeds: Feeds, event: O }, Lines) in Day.iter().zip(share_lines(&Needed, Room)) {
			let When = O.time.map_or_else(|| t!("Tüm gün").to_string(), |T| T.format("%H:%M").to_string());
			Col = Col.child(
				h_flex()
					.items_start()
					.flex_shrink_0()
					.max_h(px(Lines as f32 * 22.0f32))
					.overflow_hidden()
					.line_height(px(22.0f32))
					.gap_2()
					.min_w_0()
					.when(Several, |D| {
						let Dots = Feeds.iter().take(3usize).map(|F| dot(Colours.get(*F).copied().unwrap_or(look.accent)));
						D.child(v_flex().h(px(22.0f32)).flex_shrink_0().justify_center().gap(px(2.)).children(Dots))
					})
					.child(div().w(px(52.0f32)).flex_shrink_0().text_color(Secondary).child(When))
					.child(div().flex_1().min_w_0().line_clamp(Lines).text_ellipsis().child(O.summary.clone()))
					.when(!O.location.is_empty(), |D| {
						D.child(div().max_w(px(90.0f32)).flex_shrink_0().line_clamp(Lines).text_ellipsis().text_color(Secondary).child(O.location.clone()))
					}),
			);
		}
		if Day.len() > 3usize {
			Col = Col.child(div().h(px(22.0f32)).flex().items_center().text_color(Secondary).child(t!("+{n} daha").replace("{n}", &(Day.len() - 3usize).to_string())));
		}
		Some(Col.into_any_element())

	}

	fn render_link(&self, look: &Look, Cx: &mut Context<Self>) -> AnyElement {

		let Focus = self.stop("cal-settings", 0, Cx);
		let (Hover, Pressed, Ring) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla(), look.accent);
		let Secondary = look.pal.text_secondary().hsla();
		h_flex()
			.id("cal-settings")
			.h(px(40.0f32))
			.flex_shrink_0()
			.px(px(10.))
			.gap(px(8.))
			.items_center()
			.rounded(px(10.))
			.border_2()
			.border_color(transparent_black())
			.bg(look.pal.field_fill().hsla())
			.cursor_pointer()
			.text_sm()
			.track_focus(&Focus)
			.focus_visible(move |S| S.border_color(Ring))
			.hover(move |S| S.bg(Hover))
			.active(move |S| S.bg(Pressed))
			.child(div().flex_1().min_w_0().truncate().child(t!("Tarih ve saat ayarları")))
			.child(Icon::new(L::ExternalLink).size(icon::SM).text_color(Secondary))
			.on_click(Cx.listener(|This, _, _, Cx| This.open_settings(Cx)))
			.into_any_element()

	}
}

impl Render for CalView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown {
			return div().size_full().into_any_element();
		}
		let Pal = super::panel::palette(Cx);
		let look = Look::of(Pal);
		let Lang = calendar_lang(Cx.global::<crate::settings::Settings>().language);
		self.labels.update(Lang, self.model.chosen.year, self.model.chosen.month, self.model.today);
		let Labels = &self.labels;
		let Grown = super::grow_host::view_frame(super::panel::CALENDAR, Window, Cx);
		let Fill = glass_watch::dock_panel_fill(look.dark, Grown.map_or_else(|| self.popup.as_ref().is_none_or(|G| G.fallback()), |G| G.plain));
		let Frame = match (self.anim, Grown) {
			(_, Some(_)) | (None, None) => geo::Frame { opacity: 1.0, drop_px: 0.0, done: true },
			(Some((T, Opening)), None) => geo::frame(T.elapsed().as_millis() as u32, Opening, crate::settings::animations()),
		};
		if !Frame.done || Grown.is_some_and(|G| G.moving) {
			Window.request_animation_frame();
		}

		let Body = v_flex()
			.size_full()
			.p(px(16.0f32))
			.gap(px(8.0f32))
			.opacity(Frame.opacity)
			.mt(px(Frame.drop_px))
			.child(div().h(px(28.0f32)).flex_shrink_0().flex().items_center().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(Labels.long_date().to_owned()))
			.child(self.render_nav(&look, Labels, Cx))
			.child(self.render_grid(&look, Labels, Cx))
			.children(self.render_agenda(&look, Window))
			.child(
				div()
					.h(px(52.0f32))
					.flex_shrink_0()
					.flex()
					.items_center()
					.justify_center()
					.text_size(px(30.))
					.font_weight(FontWeight::LIGHT)
					.text_color(look.pal.text().hsla())
					.child(self.time_text()),
			)
			.children(self.render_others(&look))
			.child(self.render_link(&look, Cx));
		div()
			.id("calendar-panel")
			.relative()
			.size_full()
			.when(Grown.is_none(), |D| D.bg(Fill))
			.children(Grown.map(|G| super::grow_view::wash(&G, Fill)))
			.children(Grown.and_then(|G| super::grow_view::hairline(&G, look.pal)))
			.text_color(look.pal.text().hsla())
			.text_size(px(13.0f32))
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, Window, Cx| {
				let key = Ev.keystroke.key.as_str();
				if key == "escape" {
					Cx.stop_propagation();
					Cx.defer(|Cx| super::panel::close(CloseCause::Escape, Cx));
				} else if key == "tab" {
					Cx.stop_propagation();
					if Ev.keystroke.modifiers.shift {
						Window.focus_prev(Cx);
					} else {
						Window.focus_next(Cx);
					}
				} else if let Some(K) = Key::from_name(key) {
					Cx.stop_propagation();
					This.model.key(K);
					Cx.notify();
				}
			}))
			.child(match Grown {
				Some(G) => super::grow_view::body(&G, Body).into_any_element(),
				None => Body.into_any_element(),
			})
			.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::{CalModel, FeedDay, calendar_lang, feed_colours, height, marks, ms_to_next_second, share_lines};
	use fw_win::dock::calendar::{CalendarLocale, Date, Key};

	fn d(Y: i32, M: u8, Day: u8) -> Date {
		Date::new(Y, M, Day).unwrap()
	}

	#[test]
	fn calendar_labels_use_the_selected_foldwick_language() {

		assert_eq!(calendar_lang(crate::i18n::Lang::System), CalendarLocale::System);
		assert_eq!(calendar_lang(crate::i18n::Lang::Tr), CalendarLocale::Turkish);
		assert_eq!(calendar_lang(crate::i18n::Lang::En), CalendarLocale::English);
		assert_eq!(calendar_lang(crate::i18n::Lang::from_code("ru-RU")), CalendarLocale::Named("ru-RU"));

	}

	#[test]
	fn a_day_is_marked_once_for_each_calendar_that_has_an_event_on_it() {

		let On = |Day: u32, Feeds: &[usize]| FeedDay {
			feeds: Feeds.to_vec(),
			event: fw_core::ical::Occurrence { day: chrono::NaiveDate::from_ymd_opt(2026, 10, Day).unwrap(), time: None, summary: String::new(), location: String::new() },
		};
		let M = marks(&[On(1, &[1]), On(1, &[0]), On(1, &[1]), On(9, &[1]), On(20, &[0, 2])]);
		assert_eq!(M.get(&d(2026, 10, 1)), Some(&vec![0, 1]), "both calendars, each once, in the setting's order");
		assert_eq!(M.get(&d(2026, 10, 9)), Some(&vec![1]));
		assert_eq!(M.get(&d(2026, 10, 20)), Some(&vec![0, 2]));
		assert_eq!(M.get(&d(2026, 10, 2)), None);

	}

	#[test]
	fn calendars_have_colours_of_their_own_and_the_first_keeps_the_accent() {
		for Accent in [0x0A84FF, 0xFF9F0A, 0x30D158, 0xFF453A, 0xBF5AF2, 0x8E8E93] {
			let Accent = gpui::Hsla::from(gpui::rgb(Accent));
			let Shown = feed_colours(&[None; 5], Accent);
			assert_eq!(Shown[0], Accent);
			for (I, A) in Shown.iter().enumerate() {
				for B in &Shown[I + 1..] {
					let Turn = (A.h - B.h).abs();
					assert!(Turn.min(1.0 - Turn) > 0.05 || (A.s - B.s).abs() > 0.3, "{A:?} and {B:?} look alike");
				}
			}
			assert_eq!(feed_colours(&[None; 100], Accent).len(), 100, "any number of addresses has a colour");
		}
	}

	#[test]
	fn a_colour_the_user_chose_is_kept_and_not_given_to_another_calendar() {

		let Accent = gpui::Hsla::from(gpui::rgb(0x0A84FF));
		let Hsla = |C: u32| gpui::Hsla::from(gpui::rgb(C));
		let Shown = feed_colours(&[None, None, Some(0xFF9F0A)], Accent);
		assert_eq!((Shown[0], Shown[2]), (Accent, Hsla(0xFF9F0A)));
		assert_ne!(Shown[1], Shown[2]);
		assert_eq!(feed_colours(&[Some(0x123456), Some(0x123456)], Accent), [Hsla(0x123456), Hsla(0x123456)], "the user's own word, the first one's too");

	}

	#[test]
	fn a_long_event_has_the_lines_the_day_leaves_free() {

		assert_eq!(share_lines(&[2, 1, 1], 4), [2, 1, 1], "three events: the free line goes to the long one");
		assert_eq!(share_lines(&[1, 3], 4), [1, 3]);
		assert_eq!(share_lines(&[4, 2], 4), [2, 2], "two long ones share");
		assert_eq!(share_lines(&[9], 4), [4]);
		assert_eq!(share_lines(&[2, 2, 2], 3), [1, 1, 1], "more events than shown: the last line says how many");
		assert_eq!(share_lines(&[1], 4), [1]);
		assert!(share_lines(&[], 4).is_empty());

	}

	#[test]
	fn the_panel_opens_on_today_and_home_and_the_title_come_back_to_it() {

		let mut M = CalModel::new(d(2026, 11, 12));
		assert_eq!(M.chosen, d(2026, 11, 12));
		M.key(Key::PageUp);
		M.key(Key::Left);
		assert_eq!(M.chosen, d(2026, 10, 11));
		M.key(Key::Home);
		assert_eq!(M.chosen, M.today);
		M.step_month(3);
		assert_eq!(M.chosen, d(2027, 2, 12));
		M.go_today();
		assert_eq!(M.chosen, M.today);

	}

	#[test]
	fn the_month_buttons_stop_at_the_ends_of_the_years() {

		let mut M = CalModel::new(d(1900, 1, 15));
		assert!(!M.can_step(-1));
		assert!(M.can_step(1));
		M.step_month(-1);
		assert_eq!(M.chosen, d(1900, 1, 1), "held inside the years");
		let mut M = CalModel::new(d(2100, 12, 15));
		assert!(!M.can_step(1));
		assert!(M.can_step(-1));
		M.step_month(1);
		assert_eq!(M.chosen.year, 2100);
		let M = CalModel::new(d(2026, 6, 15));
		assert!(M.can_step(-1) && M.can_step(1));

	}

	#[test]
	fn a_click_on_a_dimmed_day_moves_to_its_month() {

		let mut M = CalModel::new(d(2026, 11, 12));
		let grid = M.grid(0);
		let First = grid[0][0];
		assert!(!First.in_month, "26 October is in the grid of November");
		M.pick(First.date);
		assert_eq!(M.grid(0)[1][0].date.month, 10, "the grid is October's now");

	}

	#[test]
	fn a_panel_left_open_over_midnight_follows_the_day_only_if_it_was_on_today() {

		let mut M = CalModel::new(d(2026, 11, 12));
		M.new_day(d(2026, 11, 13));
		assert_eq!((M.chosen, M.today), (d(2026, 11, 13), d(2026, 11, 13)));
		let mut M = CalModel::new(d(2026, 11, 12));
		M.key(Key::Right);
		M.key(Key::Right);
		M.new_day(d(2026, 11, 13));
		assert_eq!(M.chosen, d(2026, 11, 14), "the user moved away: left where they put it");
		assert_eq!(M.today, d(2026, 11, 13));

	}

	#[test]
	fn the_seconds_tick_on_the_second() {

		assert_eq!(ms_to_next_second(0), 1000);
		assert_eq!(ms_to_next_second(250), 750);
		assert_eq!(ms_to_next_second(999), 1);
		assert_eq!(ms_to_next_second(5000), 1, "a bad reading still waits");

	}

	#[test]
	fn the_height_does_not_depend_on_the_month() {

		assert!(height() > 380.0 && height() < 520.0, "{}", height());
		assert_eq!(CalModel::new(d(2026, 2, 1)).grid(0).len(), 6);
		assert_eq!(CalModel::new(d(2026, 8, 1)).grid(0).len(), 6);

	}
}

use std::time::{SystemTime, UNIX_EPOCH};

use fw_ui::scrollbar::Scrollbar;
use fw_core::format::Relative;
use fw_win::dock::clock;
use fw_win::dock::startrecent::{self, Pick, Source, When};
use fw_win::toasts::{self, Ago};

use super::*;
use fw_ui::tokens::icon;
use crate::dock::cc_model::Words;

const AVATAR: f32 = 28.0;

#[derive(Clone)]
pub(super) struct RecEntry {
	pub pick: Pick,
	pub line: SharedString,
}

pub(super) fn rec_key(Path: &std::path::Path) -> String {
	format!("rec:{}", Path.to_string_lossy().to_lowercase())
}

pub(super) fn keep_icon_on_hide(Key: &str, NowRecommended: &std::collections::HashSet<String>) -> bool {
	Key.starts_with("app:") || NowRecommended.contains(Key)
}

pub(super) fn avatar_px(Scale: f32) -> u32 {
	(AVATAR * Scale.max(1.0)).ceil() as u32
}

pub(super) fn rec_line(When: When, Date: &str, W: Words) -> String {

	let Tr = W.tr;
	match When {
		When::Added => Tr("Son eklenen").to_string(),
		When::Ago(Ago::Now) => Tr("Az önce").to_string(),
		When::Ago(Ago::Minutes(N)) => fw_core::format::ago(Relative::Minute, i64::from(N)),
		When::Ago(Ago::Hours(N)) => fw_core::format::ago(Relative::Hour, i64::from(N)),
		When::Ago(Ago::Yesterday) => Tr("dün").to_string(),
		When::Ago(Ago::Date) => Date.to_string(),
	}

}

fn read_recs() -> Vec<(Pick, String)> {

	let NowMs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |D| D.as_millis() as i64);
	let Picks = startrecent::choose(startrecent::recent_candidates(), NowMs, startrecent::LIMIT, |Ms| toasts::local_day(Ms.div_euclid(1000)), startrecent::still_there);
	if Picks.is_empty() {
		return Vec::new();
	}
	let F = clock::system_formats();
	Picks
		.into_iter()
		.map(|P| {
			let Date = toasts::local_clock(P.at_ms.div_euclid(1000)).map(|T| clock::format_pattern(&F.date, &T, &F.am, &F.pm)).unwrap_or_default();
			(P, Date)
		})
		.collect()

}

fn heading(Text: &'static str, Color: Hsla) -> Div {
	div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(Color).child(Text)
}

impl StartView {

	pub(super) fn trim_icons_on_hide(&mut self, Cx: &mut Context<Self>) {

		let Now: std::collections::HashSet<String> = self.recs.iter().filter_map(|E| if let Source::File(P) = &E.pick.source { Some(rec_key(P)) } else { None }).collect();
		let Evicted = self.icons.retain_returning(|K| keep_icon_on_hide(K, &Now));
		super::super::tray_strip::retire(Evicted, Cx);

	}

	pub(super) fn load_recs(&mut self, Cx: &mut Context<Self>) {

		self.recs_wanted = !self.overview && Cx.global::<Settings>().dock_start_recommended;
		self.recs.clear();
		self._recs_task = None;
		if !self.recs_wanted {
			self.recs_loaded = true;
			return;
		}
		self.recs_loaded = false;
		let Work = Cx.background_spawn(async move { read_recs() });
		self._recs_task = Some(Cx.spawn(async move |This, Cx| {
			let Read = Work.await;
			let _ = This.update(Cx, |Me, Cx| {
				if !Me.shown {
					return;
				}
				let words = Words::current();
				Me.recs = Read.into_iter().map(|(pick, Date)| RecEntry { line: rec_line(pick.when, &Date, words).into(), pick }).collect();
				Me.recs_loaded = true;
				Cx.notify();
			});
		}));

	}

	pub(super) fn rec_shown(&self) -> usize {
		if self.recs_wanted { self.recs.len().min(self.layout.rec_rows * page::REC_COLS) } else { 0 }
	}

	pub(super) fn activate_rec(&mut self, J: usize, How: How, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		let Some(Entry) = self.recs.get(J).cloned() else { return };
		match (Entry.pick.source, How) {
			(Source::File(Path), How::Open) => {
				Self::open_in_shell(Path);
				self.finish(Cx);
			}
			(Source::File(Path), How::ShowInFolder) => self.show_app_location(Path, Cx),
			(Source::App(Id), How) => self.activate_app(AppEntry { id: Id, name: Entry.pick.name }, How, Cx),
		}

	}

	pub(super) fn render_search_field(&mut self, Pal: Palette, Frost: bool, Cx: &App) -> impl IntoElement {

		let Pill = h_flex()
			.h(px(page::SEARCH_H))
			.w_full()
			.px(px(14.))
			.gap_2()
			.items_center()
			.rounded(px(page::SEARCH_RADIUS))
			.bg(Pal.field_fill().hsla())
			.border_1()
			.border_color(Pal.separator().hsla())
			.relative()
			.children(Frost.then(|| crate::seasonal::frost(page::SEARCH_RADIUS, Pal.mix < 0.5)))
			.child(Icon::new(L::Search).size(icon::MD).text_color(Pal.text_secondary().hsla()))
			.child(div().flex_1().min_w_0().text_size(px(14.)).child(crate::text_menu::input(&self.input).appearance(false).font_family(fw_ui::theme::system_font(Cx))));
		div().flex_shrink_0().px(px(page::SIDE_PAD)).pt(px(page::TOP_PAD)).child(Pill)

	}

	fn page_button(&self, Id: &'static str, Label: &'static str, Back: bool, Pal: Palette, Theme: ThemePalette, Cx: &mut Context<Self>, Activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Stateful<Div> {

		let (Hover, Pressed, Ring) = (Pal.hover_fill().hsla(), Pal.pressed_fill().hsla(), Theme.accent);
		let Secondary = Pal.text_secondary().hsla();
		h_flex()
			.id(Id)
			.h(px(28.))
			.px(px(8.))
			.gap(px(4.))
			.items_center()
			.rounded(px(6.))
			.border_2()
			.border_color(transparent_black())
			.cursor_pointer()
			.track_focus(&self.page_focus)
			.focus_visible(move |S| S.border_color(Ring))
			.hover(move |S| S.bg(Hover))
			.active(move |S| S.bg(Pressed))
			.when(Back, |D| D.child(Icon::new(L::ChevronLeft).size(icon::XS).text_color(Secondary)))
			.child(div().text_size(px(12.)).child(Label))
			.when(!Back, |D| D.child(Icon::new(L::ChevronRight).size(icon::XS).text_color(Secondary)))
			.on_click(Cx.listener(move |This, _, Window, Cx| Activate(This, Window, Cx)))

	}

	fn pin_tile(&mut self, I: usize, App: &AppEntry, Pal: Palette, Theme: ThemePalette, Cx: &mut Context<Self>) -> Stateful<Div> {

		let (Hover, SelFill) = (Pal.hover_fill().hsla(), Theme.selection);
		let Selected = self.spot == Some(Spot::Pin(I));
		let Icon = self.app_picture(App, page::TILE_ICON, Pal, Cx);
		let (A1, A2, A3) = (App.clone(), App.clone(), App.clone());
		v_flex()
			.id(("pin", I))
			.relative()
			.w(px(self.dims.cell))
			.h(px(page::TILE_H))
			.flex_shrink_0()
			.items_center()
			.pt(px(12.))
			.gap(px(6.))
			.rounded(px(8.))
			.cursor_pointer()
			.when(Selected, |D| D.bg(SelFill).child(theme::selection_pill(&Theme)))
			.when(!Selected, |D| D.hover(move |S| S.bg(Hover)))
			.child(Icon)
			.child(div().w_full().h(px(30.)).px(px(6.)).text_size(px(12.)).line_height(px(15.)).text_center().line_clamp(2).child(App.name.clone()))
			.on_click(Cx.listener(move |This, _, _, Cx| {
				if This.click_allowed() {
					This.launch_app(A1.clone(), Cx)
				}
			}))
			.on_mouse_down(
				MouseButton::Left,
				Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
					let Origin = This.tile_origin(I);
					This.drag_press(drag::Picked::Pin { app: A3.clone(), slot: I }, Ev.position, Origin, Cx)
				}),
			)
			.on_mouse_down(MouseButton::Right, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| This.open_menu(A2.clone(), Ev.position, Cx)))

	}

	fn grid_tile(&mut self, I: usize, Pal: Palette, Theme: ThemePalette, Cx: &mut Context<Self>) -> Option<Stateful<Div>> {

		if let Some(F) = self.folder_at(I).cloned() {
			return Some(self.folder_tile(I, &F, Pal, Theme, Cx));
		}
		let App = self.pin_cells.get(I).and_then(|&A| self.apps.get(A)).cloned()?;
		Some(self.pin_tile(I, &App, Pal, Theme, Cx))

	}

	pub(super) fn render_home(&mut self, Pal: Palette, Theme: ThemePalette, Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		if !self.apps_ready {
			let Text = if self.apps_failed && !self.loading { t!("Uygulama listesi okunamadı. Yeniden denemek için paneli kapatıp açın.") } else { t!("Uygulamalar yükleniyor…") };
			return div().px(px(PAD)).text_color(Pal.text_secondary().hsla()).child(Text).into_any_element();
		}
		let Secondary = Pal.text_secondary().hsla();
		let Text = Pal.text().hsla();
		let (Hover, SelFill) = (Pal.hover_fill().hsla(), Theme.selection);

		let Pins = self.pin_cells.len();
		let ForLayout = if !self.recs_wanted {
			0
		} else if self.recs_loaded {
			self.recs.len()
		} else {
			page::REC_MAX
		};
		let PanelH = f32::from(Window.viewport_size().height) - crate::dock::grow_host::extra_bottom(Cx) + crate::dock::grow_host::own_row_given_up(Cx);
		let Room = page::page_room(PanelH, self.notice.is_some());
		self.dims = super::dims(Cx);
		let Layout = if self.overview { page::overview_layout_in(self.dims, Room, Pins) } else { page::home_layout_in(self.dims, Room, Pins, ForLayout) };
		self.layout = Layout;
		self.grid_page = page::clamp_page(self.grid_page, Layout.pages);
		if let Some(Spot::Rec(J)) = self.spot
			&& J >= self.rec_shown()
		{
			self.spot = None;
		}

		let Range = page::page_range(self.grid_page, Layout.per_page, Pins);
		let Shown: Vec<usize> = Range.collect();
		let mut Grid = v_flex().id("pins").relative().w_full().flex_shrink_0().h(px(Layout.rows as f32 * page::TILE_H)).on_scroll(Cx.listener(|This, Ev: &ScrollEvent, _, Cx| {
			if This.layout.pages < 2 || !This.live() || This.drag_active() {
				return;
			}
			let Dy = f32::from(Ev.delta.pixel_delta(px(20.)).y);
			let Turn = This.wheel.feed(Dy, crate::dock::backdrop::now_ms());
			if Turn != 0 {
				let To = page::turned(This.grid_page, This.layout.pages, Turn);
				if To != This.grid_page {
					This.grid_page = To;
					This.spot = page::spot_after_turn(This.spot);
					Cx.notify();
				}
			}
		}));
		if Pins == 0 && !self.overview {
			Grid = Grid.child(div().h(px(44.)).flex().items_center().text_color(Secondary).child(t!("Henüz sabitlenmiş uygulama yok. Bir uygulamaya sağ tıklayıp (ya da Menü tuşuna basıp) “Başlat'a sabitle”yi seçin.")));
		}
		Grid = Grid.child(self.grid_probe());
		if let Some(Held) = self.held_pin() {
			let Now = crate::dock::backdrop::now_ms();
			if self.sliding(Now) {
				Window.request_animation_frame();
			}
			if let Some((Col, Row)) = self.onto_cell() {
				Grid = Grid.child(div().absolute().left(px(Col * self.dims.cell + 6.0)).top(px(Row * page::TILE_H + 4.0)).w(px(self.dims.cell - 12.0)).h(px(page::TILE_H - 8.0)).rounded(px(10.)).border_2().border_color(Theme.accent).bg(Hover));
			} else if let Some((Col, Row)) = self.landing_cell() {
				Grid = Grid.child(div().absolute().left(px(Col * self.dims.cell)).top(px(Row * page::TILE_H)).w(px(self.dims.cell)).h(px(page::TILE_H)).rounded(px(8.)).bg(Hover));
			}
			for (Local, &I) in Shown.iter().enumerate() {
				if I == Held {
					continue;
				}
				let (Col, Row) = self.slide_cell(Local, Now);
				let Some(Tile) = self.grid_tile(I, Pal, Theme, Cx) else { continue };
				Grid = Grid.child(Tile.absolute().left(px(Col * self.dims.cell)).top(px(Row * page::TILE_H)));
			}
		} else {
			for Row in Shown.chunks(self.dims.cols) {
				let mut Line = h_flex().h(px(page::TILE_H)).flex_shrink_0();
				for &I in Row {
					let Some(Tile) = self.grid_tile(I, Pal, Theme, Cx) else { continue };
					Line = Line.child(Tile);
				}
				Grid = Grid.child(Line);
			}
		}
		if Layout.pages > 1 {
			let mut Dots = v_flex().absolute().right(px(-(page::SIDE_PAD - 4.0))).top_0().h_full().justify_center();
			for P in 0..Layout.pages {
				let On = P == self.grid_page;
				Dots = Dots.child(
					div()
						.id(("pins-page", P))
						.size(px(16.))
						.flex()
						.items_center()
						.justify_center()
						.cursor_pointer()
						.child(div().size(px(6.)).rounded_full().bg(if On { Text } else { Secondary.opacity(0.45) }))
						.on_click(Cx.listener(move |This, _, _, Cx| {
							if This.live() {
								This.grid_page = P;
								This.spot = page::spot_after_turn(This.spot);
								Cx.notify();
							}
						})),
				);
			}
			Grid = Grid.child(Dots);
		}

		let Recommended = (Layout.rec_rows > 0).then(|| {
			let Block = v_flex().w_full().mt(px(page::SECTION_GAP)).h(px(page::HEAD_H + Layout.rec_rows as f32 * page::REC_ROW_H)).flex_shrink_0();
			if !self.recs_loaded {
				return Block.into_any_element();
			}
			let ShownN = self.rec_shown();
			let Entries: Vec<RecEntry> = self.recs.iter().take(ShownN).cloned().collect();
			let mut Col = v_flex().w_full();
			for (R, Pair) in Entries.chunks(page::REC_COLS).enumerate() {
				let mut Line = h_flex().h(px(page::REC_ROW_H)).w_full();
				for (c, Entry) in Pair.iter().enumerate() {
					let J = R * page::REC_COLS + c;
					let Selected = self.spot == Some(Spot::Rec(J));
					let Icon = match &Entry.pick.source {
						Source::File(Path) => self.picture(rec_key(Path), IconSource::File(Path.clone()), &Entry.pick.name, 32.0, Pal, Cx),
						Source::App(Id) => self.app_picture(&AppEntry { id: Id.clone(), name: Entry.pick.name.clone() }, 32.0, Pal, Cx),
					};
					Line = Line.child(
						h_flex()
							.id(("rec", J))
							.relative()
							.flex_1()
							.min_w_0()
							.h(px(page::REC_ROW_H))
							.px(px(8.))
							.gap(px(12.))
							.items_center()
							.rounded(px(8.))
							.cursor_pointer()
							.when(Selected, |D| D.bg(SelFill).child(theme::selection_pill(&Theme)))
							.when(!Selected, |D| D.hover(move |S| S.bg(Hover)))
							.child(div().size(px(32.)).flex_shrink_0().flex().items_center().justify_center().child(Icon))
							.child(
								v_flex()
									.flex_1()
									.min_w_0()
									.child(div().text_size(px(13.)).truncate().child(Entry.pick.name.clone()))
									.child(div().text_size(px(12.)).text_color(Secondary).truncate().child(Entry.line.clone())),
							)
							.on_click(Cx.listener(move |This, Ev: &ClickEvent, _, Cx| {
								if This.click_allowed() {
									This.activate_rec(J, if Ev.modifiers().control { How::ShowInFolder } else { How::Open }, Cx)
								}
							}))
							.on_mouse_down(
								MouseButton::Left,
								Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| {
									if let Some(Source::File(Path)) = This.recs.get(J).map(|E| E.pick.source.clone()) {
										This.drag_press(drag::Picked::Rec { path: Path }, Ev.position, None, Cx);
									}
								}),
							),
					);
				}
				if Pair.len() < page::REC_COLS {
					Line = Line.child(div().flex_1());
				}
				Col = Col.child(Line);
			}
			Block.child(div().h(px(page::HEAD_H)).flex().items_center().child(heading(t!("Önerilenler"), Text))).child(Col).into_any_element()
		});

		let FolderOpen = self.folder.is_some();
		v_flex()
			.size_full()
			.px(px(PAD))
			.when(FolderOpen, |D| D.opacity(0.08))
			.when(!self.overview || Pins > 0, |D| D
				.child(h_flex().h(px(page::HEAD_H)).flex_shrink_0().items_center().justify_between().child(heading(t!("Sabitlenenler"), Text))
					.when(!self.overview, |H| H.child(self.page_button("start-all", t!("Tümü"), false, Pal, Theme, Cx, |This, Window, Cx| This.set_page(Page::All, Window, Cx)))))
				.child(Grid))
			.children(Recommended)
			.when(self.overview, |D| D.child(self.apps_section(Pal, Theme, true, Pins > 0, Cx)))
			.into_any_element()

	}

	pub(super) fn render_all(&mut self, Pal: Palette, Theme: ThemePalette, Cx: &mut Context<Self>) -> AnyElement {

		if !self.apps_ready {
			let Text = if self.apps_failed && !self.loading { t!("Uygulama listesi okunamadı. Yeniden denemek için paneli kapatıp açın.") } else { t!("Uygulamalar yükleniyor…") };
			return div().px(px(PAD)).text_color(Pal.text_secondary().hsla()).child(Text).into_any_element();
		}
		div().size_full().flex().flex_col().px(px(PAD)).child(self.apps_section(Pal, Theme, false, false, Cx)).into_any_element()

	}

	fn apps_section(&self, Pal: Palette, Theme: ThemePalette, Overview: bool, AfterPins: bool, Cx: &mut Context<Self>) -> impl IntoElement {

		let N = self.rows.len();
		let List = uniform_list(
			"start-all-apps",
			N,
			Cx.processor(move |This, Range: std::ops::Range<usize>, _window, Cx| {
				let Pal = super::super::panel::palette(Cx);
				let Theme = theme_of(Pal);
				let (Hover, SelFill) = (Pal.hover_fill().hsla(), Theme.selection);
				let Wanted: Vec<(usize, Row)> = Range.filter_map(|R| This.rows.get(R).cloned().map(|Row| (R, Row))).collect();
				Wanted
					.into_iter()
					.map(|(R, Row)| match Row {
						Row::Header(H) => div()
							.id(("start-header", R))
							.h(px(ROW_H))
							.flex()
							.items_center()
							.px(px(10.))
							.text_sm()
							.font_weight(FontWeight::SEMIBOLD)
							.text_color(Pal.text_secondary().hsla())
							.child(H)
							.rounded(px(6.))
							.hover(move |S| S.bg(Hover))
							.cursor_pointer()
							.on_click(Cx.listener(|This, _, window, Cx| This.open_alphabet(window, Cx)))
							.into_any_element(),
						Row::App(Ai) => {
							let Some(App) = This.apps.get(Ai).cloned() else { return div().h(px(ROW_H)).into_any_element() };
							let Selected = This.cursor == Some(Cursor::App(Ai));
							let Icon = This.app_picture(&App, 24.0, Pal, Cx);
							let (A1, A2, A3) = (App.clone(), App.clone(), App.clone());
							h_flex()
								.id(("start-app", R))
								.relative()
								.h(px(ROW_H))
								.px(px(10.))
								.gap_3()
								.items_center()
								.rounded(px(8.))
								.cursor_pointer()
								.when(Selected, |D| D.bg(SelFill).child(theme::selection_pill(&Theme)))
								.when(!Selected, |D| D.hover(move |S| S.bg(Hover)))
								.child(Icon)
								.child(div().flex_1().min_w_0().truncate().text_sm().child(App.name.clone()))
								.on_click(Cx.listener(move |This, _, _, Cx| {
									if This.click_allowed() {
										This.launch_app(A1.clone(), Cx)
									}
								}))
								.on_mouse_down(MouseButton::Left, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| This.drag_press(drag::Picked::Listed { app: A3.clone() }, Ev.position, None, Cx)))
								.on_mouse_down(MouseButton::Right, Cx.listener(move |This, Ev: &MouseDownEvent, _, Cx| This.open_menu(A2.clone(), Ev.position, Cx)))
								.into_any_element()
						}
					})
					.collect::<Vec<_>>()
			}),
		)
		.track_scroll(&self.list_scroll)
		.flex_1()
		.min_h_0();

		let Button = if Overview {
			self.page_button("start-index", "A–Z", false, Pal, Theme, Cx, |This, window, Cx| This.open_alphabet(window, Cx))
		} else {
			self.page_button("start-back", t!("Geri"), true, Pal, Theme, Cx, |This, window, Cx| This.set_page(Page::Home, window, Cx))
		};
		v_flex()
			.w_full()
			.flex_1()
			.min_h_0()
			.when(AfterPins, |D| D.mt(px(page::SECTION_GAP)))
			.child(h_flex().h(px(page::HEAD_H)).flex_shrink_0().items_center().justify_between().child(heading(t!("Tüm uygulamalar"), Pal.text().hsla())).child(Button))
			.child(div().h(px(8.)).flex_shrink_0())
			.child(v_flex().relative().flex_1().min_h_0()
				.child(List)
				.when(Cx.global::<crate::settings::Settings>().show_scrollbar, |D| {
					D.child(Scrollbar::list("start-apps-scrollbar", &self.list_scroll, crate::folder_view::scrollbar_mode()))
				}))
			.child(div().h(px(12.)).flex_shrink_0())

	}

	pub(super) fn render_alphabet(&self, Pal: Palette, Theme: ThemePalette, Cx: &mut Context<Self>) -> AnyElement {

		let (Hover, Text, Secondary) = (Pal.hover_fill().hsla(), Pal.text().hsla(), Pal.text_secondary().hsla());
		let Cells = startlist::jump_index(&self.rows, self.turkish);
		let mut Grid = v_flex().items_center().w_full().py(px(16.));
		for (Line, Items) in Cells.chunks(INDEX_COLS).enumerate() {
			let mut Row = h_flex().w(px(44. * INDEX_COLS as f32)).flex_shrink_0();
			for (Column, &(Label, Target)) in Items.iter().enumerate() {
				let I = Line * INDEX_COLS + Column;
				let Cell = div().id(("start-index-cell", I)).size(px(44.)).flex().items_center().justify_center().rounded(px(6.));
				Row = Row.child(if let Some(Target) = Target {
					Cell.text_color(Text).cursor_pointer().hover(move |S| S.bg(Hover))
						.when(self.alphabet == Some(I), |D| D.bg(Theme.selection))
						.child(Label.to_string())
						.on_click(Cx.listener(move |This, _, Window, Cx| This.jump_to_header(Target, Window, Cx)))
				} else {
					Cell.text_color(Secondary.opacity(0.55)).child(Label.to_string())
				});
			}
			Grid = Grid.child(Row);
		}
		v_flex().size_full().px(px(PAD))
			.child(h_flex().h(px(page::HEAD_H)).flex_shrink_0().items_center().justify_between().child(heading(t!("Tüm uygulamalar"), Text))
				.child(self.page_button("start-index-back", t!("Geri"), true, Pal, Theme, Cx, |This, Window, Cx| This.close_alphabet(Window, Cx))))
			.child(div().id("start-alphabet").flex_1().min_h_0().overflow_y_scroll().child(Grid))
			.into_any_element()

	}

	pub(super) fn render_footer(&mut self, Pal: Palette, Theme: ThemePalette, Cx: &mut Context<Self>) -> impl IntoElement {

		let (SettingsFocus, PowerFocus) = (self.settings_focus.clone(), self.power_focus.clone());
		let PowerOn = self.power != PowerMenu::Closed;
		let Gear = self.row_button("start-settings", L::Settings, false, &SettingsFocus, t!("Ayarlar"), 36.0, 18.0, 8.0, Pal, Theme).on_click(Cx.listener(|This, _, _, Cx| This.open_settings(Cx)));
		let Power = self.row_button("start-power", L::Power, PowerOn, &PowerFocus, t!("Güç"), 36.0, 18.0, 8.0, Pal, Theme).on_click(Cx.listener(|This, _, _, Cx| This.toggle_power(Cx)));
		h_flex().h(px(BOTTOM_H)).flex_shrink_0().px(px(PAD)).gap_2().items_center().child(self.account(AVATAR, 14.0, 12.0, Pal)).child(Gear).child(Power)

	}
}

#[cfg(test)]
mod tests {
	use super::{AVATAR, Words, avatar_px, keep_icon_on_hide, rec_key, rec_line};
	use fw_win::dock::startrecent::When;
	use fw_win::toasts::Ago;

	fn tr_tr(S: &'static str) -> &'static str {
		S
	}

	fn tr_en(S: &'static str) -> &'static str {
		crate::i18n_en::EN.iter().find(|(K, _)| *K == S).map(|(_, V)| *V).unwrap_or_else(|| panic!("no English pair for {S:?}"))
	}

	const TR: Words = Words { tr: tr_tr, pct: |p| format!("%{p}") };
	const EN: Words = Words { tr: tr_en, pct: |p| format!("{p}%") };

	#[test]
	fn the_second_line_of_a_recommended_entry_is_said_in_both_languages() {

		let Say = |W, Lang: Words| rec_line(W, "12.11.2026", Lang);
		assert_eq!(Say(When::Ago(Ago::Now), TR), "Az önce");
		assert_eq!(Say(When::Ago(Ago::Now), EN), "Just now");
		assert_eq!(Say(When::Ago(Ago::Yesterday), TR), "dün");
		assert_eq!(Say(When::Ago(Ago::Yesterday), EN), "yesterday");
		assert_eq!(Say(When::Ago(Ago::Date), TR), "12.11.2026");
		assert_eq!(Say(When::Ago(Ago::Date), EN), "12.11.2026", "the date is already in the user's own format");
		assert_eq!(Say(When::Added, TR), "Son eklenen");
		assert_eq!(Say(When::Added, EN), "Recently added");

	}

	#[test]
	fn a_counted_line_puts_the_number_where_the_language_does() {

		let mut Wrong = Vec::new();
		for (Code, ago, Want) in [
			("tr", Ago::Minutes(5), "5 dakika önce"),
			("tr", Ago::Hours(3), "3 saat önce"),
			("en", Ago::Minutes(5), "5 min ago"),
			("en", Ago::Hours(3), "3 h ago"),
			("ar", Ago::Minutes(1), "منذ دقيقة"),
			("ar", Ago::Minutes(5), "منذ 5 دقائق"),
			("ar", Ago::Hours(2), "منذ ساعتين"),
			("ar", Ago::Hours(15), "منذ 15 ساعة"),
			("de-DE", Ago::Minutes(5), "vor 5 Min."),
			("fr-FR", Ago::Hours(3), "il y a 3 h"),
			("he-IL", Ago::Minutes(5), "לפני 5 דק׳"),
			("ja-JP", Ago::Minutes(5), "5 分前"),
		] {
			crate::i18n::set(crate::i18n::Lang::from_code(Code));
			let Got = rec_line(When::Ago(ago), "12.11.2026", Words::current());
			if Got != Want {
				Wrong.push(format!("{Code} {ago:?}: {Got:?}, not {Want:?}"));
			}
		}
		crate::i18n::set(crate::i18n::Lang::Tr);
		assert!(Wrong.is_empty(), "the Start panel's counted lines:\n{}", Wrong.join("\n"));

	}

	#[test]
	fn the_panels_words_have_english_pairs() {
		for Key in ["Önerilenler", "Tümü", "Geri", "Sabitlenenler", "Tüm uygulamalar", "Son eklenen", "Az önce", "dk", "sa", "dün", "Başlat'ta önerilenler"] {
			assert!(crate::i18n_en::EN.iter().any(|(k, _)| *k == Key), "no English pair for {Key:?}");
		}
	}

	#[test]
	fn the_account_picture_is_asked_for_at_the_size_it_is_drawn() {

		assert_eq!(AVATAR, 28.0);
		assert_eq!(avatar_px(1.0), 28);
		assert_eq!(avatar_px(1.5), 42);
		assert_eq!(avatar_px(2.0), 56);
		assert_eq!(avatar_px(0.0), 28, "a scale that was not read is 100 %");

	}

	#[test]
	fn the_recommended_section_is_on_by_default_and_a_file_from_before_it_reads_as_on() {

		use crate::settings::Settings;
		assert!(Settings::default().dock_start_recommended);
		assert!(Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap().dock_start_recommended);
		let Off = Settings { dock_start_recommended: false, ..Default::default() };
		let Back = Settings::parse_lenient_pub(&toml::to_string_pretty(&Off).unwrap()).unwrap();
		assert!(!Back.dock_start_recommended, "off survives a save and a load");
		assert!(Settings::parse_lenient_pub("dock_start_recommended = 3\n").unwrap().dock_start_recommended, "a wrong value falls back to the default");

	}

	#[test]
	fn the_start_overview_is_opt_in() {

		use crate::settings::Settings;
		assert!(!Settings::default().dock_start_app_overview);
		assert!(!Settings::parse_lenient_pub("dock_start_recommended = true\n").unwrap().dock_start_app_overview);
		assert!(Settings::parse_lenient_pub("dock_start_app_overview = true\n").unwrap().dock_start_app_overview);
		assert_eq!(Settings::default().dock_start_size, 100);
		assert_eq!(Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap().dock_start_size, 100);
		assert_eq!(Settings::parse_lenient_pub("dock_start_size = 130\n").unwrap().dock_start_size, 130);

	}

	#[test]
	fn a_hidden_panel_keeps_the_apps_and_the_current_recommendations_pictures_only() {

		let Key = |P: &str| rec_key(std::path::Path::new(P));
		let Now: std::collections::HashSet<String> = [Key(r"C:\a\New.docx")].into_iter().collect();
		assert!(keep_icon_on_hide("app:x", &Now));
		assert!(keep_icon_on_hide(&Key(r"c:\A\new.DOCX"), &Now), "the key is case-insensitive like the path");
		assert!(!keep_icon_on_hide(&Key(r"C:\a\Old.docx"), &Now), "a document that is no longer recommended is let go");
		assert!(!keep_icon_on_hide(r"file:c:\found.txt", &Now), "a found file's picture is let go as before");

	}
}

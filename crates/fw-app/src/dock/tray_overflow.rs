use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::*;
use fw_ui::FluentBuilder as _;
use fw_win::dock::panel::{self as geo, CloseCause};
use fw_win::dock::tray_strip as ts;

use super::panel_parts::Look;
use super::tray_source;
use super::tray_strip::{self, Source, TrayState};
use crate::glass_watch::{self, PopupGlass};

pub struct OverflowView {
	hwnd: isize,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	shown: bool,
	closing: bool,
	anim: Option<(Instant, bool)>,
	focus: FocusHandle,
	cursor: Option<usize>,
	cursor_key: Option<tray_source::IconKey>,
	reported: (f32, f32),
	_obs: Subscription,
}

impl OverflowView {
	pub fn new(Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Obs = Cx.observe_global::<TrayState>(|This: &mut Self, Cx| {
			if This.shown {
				This.refit(Cx);
				Cx.notify();
			}
		});
		OverflowView {
			hwnd: crate::look::window::hwnd_of(Window),
			popup: None,
			_watch: None,
			shown: false,
			closing: false,
			anim: None,
			focus: Cx.focus_handle(),
			cursor: None,
			cursor_key: None,
			reported: tray_strip::overflow_size(Cx),
			_obs: Obs,
		}

	}

	pub fn size(&self, Cx: &App) -> (f32, f32) {
		tray_strip::overflow_size(Cx)
	}

	fn live(&self) -> bool {
		self.shown && !self.closing
	}

	fn refit(&mut self, Cx: &mut Context<Self>) {

		if !self.shown {
			return;
		}
		let Count = tray_strip::overflow_data(Cx).count;
		if let Some(C) = self.cursor {
			self.cursor = match self.cursor_key.and_then(|Key| tray_strip::overflow_position(Key, Cx)) {
				Some(K) => Some(K),
				None => (Count > 0).then(|| C.min(Count - 1)),
			};
			self.cursor_key = self.cursor.and_then(|K| tray_strip::overflow_key(K, Cx));
		}
		let Size = tray_strip::overflow_size(Cx);
		if Size != self.reported {
			self.reported = Size;
			super::panel::relayout_sized(super::panel::OVERFLOW, Size, Cx);
		}

	}

	pub fn on_open(&mut self, _dark: bool, _window: &mut Window, Cx: &mut Context<Self>) {

		self.shown = true;
		self.closing = false;
		self.anim = Some((Instant::now(), true));
		self.cursor = None;
		self.cursor_key = None;
		self.reported = self.size(Cx);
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
			self.popup = Some(match super::grow_host::shape_for_attach(super::panel::OVERFLOW, Cx) {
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
		self.cursor = None;
		self.cursor_key = None;
		Cx.notify();
		Cx.defer(super::tray_tip::dismiss);

	}

	fn key(&mut self, Ev: &KeyDownEvent, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		let M = Ev.keystroke.modifiers;
		let Some(Key) = ts::nav_key(&Ev.keystroke.key, M.shift, M.control, M.alt) else { return };
		Cx.stop_propagation();
		let (Count, Cols) = (tray_strip::overflow_data(Cx).count, tray_strip::overflow_cols(Cx));
		match ts::grid_nav(Key, self.cursor, Count, Cols) {
			ts::GridOutcome::Stay => {}
			ts::GridOutcome::Moved(C) => {
				self.cursor = Some(C);
				self.cursor_key = tray_strip::overflow_key(C, Cx);
				Cx.notify();
			}
			ts::GridOutcome::Click(Kind, K) => {
				let Some(Key) = self.cursor_key.or_else(|| tray_strip::overflow_key(K, Cx)) else { return };
				self.closing = true;
				Cx.defer(move |Cx| tray_strip::overflow_key_click(Key, Kind, Cx));
			}
			ts::GridOutcome::Close => Cx.defer(|Cx| super::panel::close(CloseCause::Escape, Cx)),
		}

	}
}

impl Render for OverflowView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if !self.shown {
			return div().size_full().into_any_element();
		}
		let Pal = super::panel::palette(Cx);
		let look = Look::of(Pal);
		let Grown = super::grow_host::view_frame(super::panel::OVERFLOW, Window, Cx);
		let Fill = glass_watch::dock_panel_fill(look.dark, Grown.map_or_else(|| self.popup.as_ref().is_none_or(|G| G.fallback()), |G| G.plain));
		let Frame = match (self.anim, Grown) {
			(_, Some(_)) | (None, None) => geo::Frame { opacity: 1.0, drop_px: 0.0, done: true },
			(Some((T, Opening)), None) => geo::frame(T.elapsed().as_millis() as u32, Opening, crate::settings::animations()),
		};
		if !Frame.done || Grown.is_some_and(|G| G.moving) {
			Window.request_animation_frame();
		}
		tray_strip::report_rects(Cx);
		let Data = tray_strip::overflow_data(Cx);
		let (Hover, Ring) = (look.pal.hover_fill().hsla(), look.accent);
		let PressBg = look.pal.press_plate().hsla();

		let mut Body = div().relative().size_full().opacity(Frame.opacity).mt(px(Frame.drop_px));
		if Data.count == 0 {
			let empty = tray_strip::empty_panel();
			let Line = |Text: &str, Size: f32, Height: f32, Color: Hsla| div().w_full().h(px(Height)).flex().justify_center().text_size(px(Size)).text_color(Color).whitespace_nowrap().child(Text.to_string());
			let (TitleColor, HintColor) = (look.pal.text().hsla(), look.pal.text_secondary().hsla());
			Body = Body.child(
				div()
					.size_full()
					.flex()
					.flex_col()
					.items_center()
					.justify_center()
					.px(px(ts::OVF_PAD))
					.children(empty.title.iter().map(|L| Line(L, ts::OVF_TITLE_PX, ts::OVF_TITLE_LINE, TitleColor)))
					.child(div().h(px(ts::OVF_EMPTY_GAP)))
					.children(empty.hint.iter().map(|L| Line(L, ts::OVF_HINT_PX, ts::OVF_HINT_LINE, HintColor))),
			);
		}
		for K in 0..Data.count {
			let [X, Y, W, _] = ts::ovf_cell_in(Data.total, K, Data.limits);
			let Cell = div()
				.id(("tray-ovf", K))
				.absolute()
				.left(px(X))
				.top(px(Y))
				.size(px(W))
				.flex()
				.items_center()
				.justify_center()
				.rounded(px(8.))
				.border_2()
				.border_color(if self.cursor == Some(K) { Ring } else { transparent_black() })
				.cursor_pointer()
				.when(Data.hover == Some(K), |D| D.bg(Hover))
				.when(Data.pressed == Some(K), |D| D.bg(PressBg))
				.when(Data.dragged == Some(K), |D| D.opacity(0.35))
				.child(tray_strip::overflow_picture(K, ts::OVF_ICON, Pal, Cx));
			Body = Body.child(tray_strip::wire(Cell, Source::Overflow(K)));
		}
		if let Some(Gap) = Data.drop_gap
			&& Data.count > 0
		{
			let [Mx, My] = if Gap < Data.count {
				let [CxCell, CyCell, _, _] = ts::ovf_cell_in(Data.total, Gap, Data.limits);
				[CxCell - 1.0, CyCell + 3.0]
			} else {
				let [CxCell, CyCell, CwCell, _] = ts::ovf_cell_in(Data.total, Data.count - 1, Data.limits);
				[CxCell + CwCell - 1.0, CyCell + 3.0]
			};
			Body = Body.child(div().absolute().left(px(Mx)).top(px(My)).w(px(2.)).h(px(ts::OVF_CELL - 6.0)).rounded_full().bg(Ring));
		}
		if Data.drop_into {
			let mut Edge = Ring;
			Edge.a = 0.8;
			Body = Body.child(div().absolute().inset_0().rounded(px(8.)).border_2().border_color(Edge));
		}
		div()
			.id("tray-overflow-panel")
			.relative()
			.size_full()
			.when(Grown.is_none(), |D| D.bg(Fill))
			.children(Grown.map(|G| super::grow_view::wash(&G, Fill)))
			.children(Grown.and_then(|G| super::grow_view::hairline(&G, look.pal)))
			.text_color(look.pal.text().hsla())
			.text_size(px(13.))
			.track_focus(&self.focus)
			.on_key_down(Cx.listener(|This, Ev: &KeyDownEvent, _, Cx| This.key(Ev, Cx)))
			.child(match Grown {
				Some(G) => super::grow_view::body(&G, Body).into_any_element(),
				None => Body.into_any_element(),
			})
			.into_any_element()

	}
}

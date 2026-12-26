use std::sync::Arc;

use fw_ui::input::{InputEvent, InputState};
use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::propcols::{self as pc, Category, ChooserRow, ChosenColumns};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::propcols::{Listing, PropInfo};

use crate::folder_view::prop_cols;
use crate::t;
use crate::theme::{self, Palette};

struct Host(Option<(AnyWindowHandle, Entity<ChooserView>, Option<FocusHandle>)>);
impl Global for Host {}

pub fn open_for(Target: Option<WeakEntity<crate::folder_view::FolderView>>, Window: &mut Window, Cx: &mut App) {

	if is_open(Window, Cx) {
		return;
	}
	crate::hover_tip::dismiss(Cx);
	let Restore = Window.focused(Cx);
	let View = Cx.new(|Cx| ChooserView::new(Target, Window, Cx));
	View.read(Cx).input.clone().update(Cx, |S, Cx| S.focus(Window, Cx));
	Cx.set_global(Host(Some((Window.window_handle(), View, Restore))));
	Window.refresh();

}

pub fn close(Window: &mut Window, Cx: &mut App) {

	let Some(Some((_, _, Restore))) = Cx.try_global::<Host>().map(|H| H.0.clone()) else { return };
	Cx.set_global(Host(None));
	if let Some(F) = Restore {
		Window.focus(&F, Cx);
	}
	Window.refresh();

}

pub fn overlay(Window: &Window, Cx: &App) -> Option<AnyElement> {

	let (Handle, View, _) = Cx.try_global::<Host>()?.0.as_ref()?;
	(*Handle == Window.window_handle()).then(|| View.clone().into_any_element())

}

pub fn is_open(Window: &Window, Cx: &App) -> bool {
	Cx.try_global::<Host>().and_then(|H| H.0.as_ref()).is_some_and(|(Handle, _, _)| *Handle == Window.window_handle())
}

struct ChooserView {
	input: Entity<InputState>,
	all: Arc<Vec<PropInfo>>,
	loaded: bool,
	rows: Vec<ChooserRow>,
	scroll: UniformListScrollHandle,
	focus: FocusHandle,
	note: Option<SharedString>,
	target: Option<WeakEntity<crate::folder_view::FolderView>>,
	_sub: Subscription,
}

fn category_name(C: Option<Category>) -> &'static str {
	match C {
		Some(Category::Pictures) => t!("Resimler"),
		Some(Category::Music) => t!("Müzik"),
		Some(Category::Video) => t!("Videolar"),
		Some(Category::Documents) => t!("Belgeler"),
		None => t!("Tüm özellikler"),
	}
}

impl ChooserView {
	fn new(Target: Option<WeakEntity<crate::folder_view::FolderView>>, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Input = Cx.new(|Cx| InputState::new(Window, Cx).placeholder(t!("Özellik ara…")));
		let Sub = Cx.subscribe_in(&Input, Window, |This, _, Ev: &InputEvent, _, Cx| {
			if let InputEvent::Change = Ev {
				This.refilter(Cx);
			}
		});
		let Known = prop_cols::property_list();
		let mut This = Self {
			input: Input,
			all: Known.clone().unwrap_or_default(),
			loaded: Known.is_some(),
			rows: Vec::new(),
			scroll: UniformListScrollHandle::new(),
			focus: Cx.focus_handle(),
			note: None,
			target: Target,
			_sub: Sub,
		};
		This.refilter(Cx);
		if Known.is_none() {
			Cx.spawn(async move |This, Cx| {
				let List = Cx.background_executor().spawn(async move { fw_win::propcols::list_properties(Listing::Viewable) }).await;
				let List = prop_cols::set_property_list(List);
				let _ = This.update(Cx, |V, Cx| {
					V.all = List;
					V.loaded = true;
					V.refilter(Cx);
				});
			})
			.detach();
		}
		This

	}

	fn refilter(&mut self, Cx: &mut Context<Self>) {

		let Pairs: Vec<(String, String)> = self.all.iter().map(|P| (P.canonical.clone(), P.display.clone())).collect();
		let Q = self.input.read(Cx).value().to_string();
		self.rows = pc::chooser_rows(&Pairs, &Q);
		self.scroll.scroll_to_item(0, ScrollStrategy::Top);
		Cx.notify();

	}

	fn toggle(&mut self, Ix: usize, Cx: &mut Context<Self>) {

		let Some(Info) = self.all.get(Ix) else { return };
		let (Name, Width) = (Info.canonical.clone(), Info.default_width);
		let mut Full = false;
		let mut Change = |Cols: &mut crate::settings::ColumnPrefs| {
			let mut C = ChosenColumns::from_setting(&Cols.properties);
			let Had = C.contains(&Name);
			C.toggle(&Name, Width);
			Full = !Had && !C.contains(&Name);
			Cols.properties = C.to_setting();
		};
		match self.target.as_ref().and_then(|T| T.upgrade()) {
			Some(View) => View.update(Cx, |V, Cx| V.update_cols(Cx, Change)),
			None => crate::settings::update(Cx, |S| Change(&mut S.columns)),
		}
		self.note = Full.then(|| format!("{} {}", t!("Bu kadar özellik sütunu seçilebilir:"), pc::MAX_COLUMNS).into());
		Cx.notify();

	}

	fn render_rows(&mut self, Range: std::ops::Range<usize>, Window: &mut Window, Cx: &mut Context<Self>) -> Vec<AnyElement> {

		let P = Palette::for_window(Window);
		let Chosen = match self.target.as_ref().and_then(|T| T.upgrade()) {
			Some(View) => ChosenColumns::from_setting(&View.read(Cx).col_prefs(Cx).properties),
			None => ChosenColumns::from_setting(&Cx.global::<crate::settings::Settings>().columns.properties),
		};
		let mut Out = Vec::with_capacity(Range.len());
		for R in Range {
			let Some(Row) = self.rows.get(R).copied() else { break };
			match Row {
				ChooserRow::Heading(C) => Out.push(
					div()
						.h(px(32.))
						.px_3()
						.pt_2()
						.flex()
						.items_center()
						.text_xs()
						.font_weight(FontWeight::SEMIBOLD)
						.text_color(P.text_secondary)
						.child(category_name(C))
						.into_any_element(),
				),
				ChooserRow::Item(I) => {
					let Some(Info) = self.all.get(I) else { continue };
					let On = Chosen.contains(&Info.canonical);
					Out.push(
						h_flex()
							.id(("pc-row", R))
							.h(px(32.))
							.px_3()
							.gap_3()
							.items_center()
							.rounded(theme::RADIUS_SM)
							.text_sm()
							.cursor_pointer()
							.hover(|S| S.bg(P.hover))
							.child(
								div()
									.size(px(16.))
									.flex_shrink_0()
									.flex()
									.items_center()
									.justify_center()
									.rounded(px(4.))
									.border_1()
									.when(On, |D| D.bg(P.accent).border_color(P.accent))
									.when(!On, |D| D.border_color(P.text_tertiary))
									.when(On, |D| D.child(Icon::new(L::Check).size(px(11.)).text_color(P.accent_text))),
							)
							.child(div().flex_1().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(Info.display.clone()))
							.child(div().text_xs().text_color(P.text_tertiary).whitespace_nowrap().child(Info.canonical.clone()))
							.on_click(Cx.listener(move |This, _, _, Cx| This.toggle(I, Cx)))
							.into_any_element(),
					);
				}
			}
		}
		Out

	}
}

impl Render for ChooserView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		let N = self.rows.len();
		let List = uniform_list("pc-list", N, Cx.processor(|This, Range, Window, Cx| This.render_rows(Range, Window, Cx)))
			.track_scroll(&self.scroll)
			.flex_1()
			.px_2();
		let empty = (N == 0).then(|| {
			let Msg = if self.loaded { t!("Eşleşen özellik yok") } else { t!("Özellikler yükleniyor…") };
			div().p_4().text_sm().text_color(P.text_secondary).child(Msg)
		});
		div()
			.id("prop-chooser-layer")
			.absolute()
			.inset_0()
			.flex()
			.items_center()
			.justify_center()
			.bg(hsla(0., 0., 0., 0.35))
			.occlude()
			.track_focus(&self.focus)
			.on_mouse_down(MouseButton::Left, Cx.listener(|_, _, Window, Cx| close(Window, Cx)))
			.capture_key_down(Cx.listener(|_, Ev: &KeyDownEvent, Window, Cx| {
				if Ev.keystroke.key == "escape" {
					Cx.stop_propagation();
					close(Window, Cx);
				}
			}))
			.child(
				v_flex()
					.id("prop-chooser")
					.w(px(560.))
					.h(px(520.))
					.max_h(relative(0.9))
					.rounded(theme::RADIUS)
					.bg(P.card_bg)
					.border_1()
					.border_color(P.border)
					.shadow_lg()
					.overflow_hidden()
					.text_color(P.text)
					.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
					.child(
						v_flex()
							.p_4()
							.gap_3()
							.child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(t!("Sütunları seç")))
							.child(
								crate::text_menu::input(&self.input).dialog(P.content_bg, P.accent)
									.prefix(Icon::new(L::Search).size(icon::SM).text_color(P.text_secondary)),
							),
					)
					.child(List)
					.children(empty)
					.child(
						h_flex()
							.px_4()
							.py_3()
							.gap_3()
							.items_center()
							.bg(P.hover)
							.border_t_1()
							.border_color(P.divider)
							.child(div().flex_1().text_xs().text_color(P.text_secondary).children(self.note.clone()))
							.child(
								div()
									.id("pc-done")
									.min_w(px(96.))
									.h(px(32.))
									.px_4()
									.flex()
									.items_center()
									.justify_center()
									.rounded(theme::RADIUS_SM)
									.text_sm()
									.bg(P.accent)
									.text_color(P.accent_text)
									.hover(|S| S.opacity(0.9))
									.child(t!("Bitti"))
									.on_click(Cx.listener(|_, _, Window, Cx| close(Window, Cx))),
							),
					),
			)

	}
}

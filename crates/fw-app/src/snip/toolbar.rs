use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex};
use fw_win::snip::model::Mode;

use super::State;
use crate::dock::look::Palette;
use crate::dock::panel_parts::Look;
use crate::glass_watch::{self, PopupGlass};
use crate::t;

fn modes() -> [(Mode, L, &'static str); 3] {
	[(Mode::Region, L::Crop, t!("Bölge")), (Mode::Window, L::AppWindow, t!("Pencere")), (Mode::Screen, L::Monitor, t!("Tam ekran"))]
}

pub struct ToolbarView {
	state: Entity<State>,
	hwnd: isize,
	dark: bool,
	popup: Option<PopupGlass>,
	_watch: Option<Task<()>>,
	_sub: Subscription,
}

impl ToolbarView {
	pub fn new(state: Entity<State>, Window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Sub = Cx.observe(&state, |_, _, Cx| Cx.notify());
		ToolbarView { state, hwnd: crate::look::window::hwnd_of(Window), dark: fw_win::accent::system_is_dark(), popup: None, _watch: None, _sub: Sub }

	}

	pub fn start_glass(&mut self, Cx: &mut Context<Self>) {

		if self.popup.is_some() || self.hwnd == 0 {
			return;
		}
		if !crate::dock::look::plain() {
			crate::glass::keep_out_of_capture(self.hwnd);
		}
		self.popup = Some(PopupGlass::start_dock_panel(self.hwnd, self.dark));
		self._watch = Some(glass_watch::watch(Cx, |T: &mut ToolbarView| T.popup.as_mut()));

	}

	pub fn release_glass(&mut self) {

		self._watch = None;
		if let Some(mut G) = self.popup.take() {
			G.release();
		}

	}

	fn set_mode(&mut self, Mode: Mode, Cx: &mut Context<Self>) {
		self.state.update(Cx, |S, Cx| {
			S.model.set_mode(Mode);
			Cx.notify();
		});
	}
}

impl Render for ToolbarView {
	fn render(&mut self, _window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let look = Look::of(Palette { mix: if self.dark { 0.0 } else { 1.0 } });
		let Fill = glass_watch::dock_panel_fill(self.dark, self.popup.as_ref().is_none_or(|G| G.fallback()));
		let Current = self.state.read(Cx).model.mode();
		let (Hover, Pressed) = (look.pal.hover_fill().hsla(), look.pal.pressed_fill().hsla());
		let mut Bar = h_flex().id("snip-toolbar").size_full().font_family(super::ui_font(Cx)).bg(Fill).px(px(8.)).gap(px(4.)).items_center().text_color(look.pal.text().hsla()).text_size(px(13.));
		for (I, (Mode, icon, Label)) in modes().into_iter().enumerate() {
			let On = Mode == Current;
			Bar = Bar.child(
				h_flex()
					.id(("snip-mode", I))
					.h(px(36.))
					.px(px(12.))
					.gap(px(7.))
					.items_center()
					.rounded(px(8.))
					.cursor_pointer()
					.when(On, |D| D.bg(look.accent).text_color(look.on_accent))
					.when(!On, |D| D.hover(move |S| S.bg(Hover)).active(move |S| S.bg(Pressed)))
					.child(Icon::new(icon).size(icon::MD))
					.child(Label)
					.on_click(Cx.listener(move |This, _, _, Cx| This.set_mode(Mode, Cx))),
			);
		}
		Bar.child(div().w(px(1.)).h(px(22.)).mx(px(4.)).flex_shrink_0().bg(look.pal.separator().hsla())).child(
			h_flex()
				.id("snip-close")
				.size(px(36.))
				.flex_shrink_0()
				.items_center()
				.justify_center()
				.rounded_full()
				.cursor_pointer()
				.hover(move |S| S.bg(Hover))
				.active(move |S| S.bg(Pressed))
				.tooltip(move |_, Cx| fw_ui::tooltip::label(t!("Kapat"), Cx))
				.child(Icon::new(L::X).size(icon::MD))
				.on_click(Cx.listener(|_, _, _, Cx| Cx.defer(super::cancel))),
		)

	}
}

#[cfg(test)]
mod tests {
	use super::{Mode, modes};

	#[test]
	fn the_buttons_are_the_three_modes_in_the_order_of_the_brief_and_the_region_one_is_the_default() {

		let M = modes();
		assert_eq!(M.map(|(mode, ..)| mode), [Mode::Region, Mode::Window, Mode::Screen]);
		assert_eq!(Mode::default(), Mode::Region);
		crate::dock_page::while_turkish(|| assert_eq!(modes().map(|(.., label)| label), ["Bölge", "Pencere", "Tam ekran"]));

	}
}

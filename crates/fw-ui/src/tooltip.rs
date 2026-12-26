use gpui::{AnyView, App, AppContext, Context, Div, InteractiveElement, IntoElement, ParentElement, Pixels,
	Render, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, px};

use crate::Theme;
use crate::tokens::{self, space, tooltip::INSET, typography};

pub fn label(label: &'static str, Cx: &mut App) -> AnyView {
	text(SharedString::new_static(label), Cx)
}

pub fn text(text: impl Into<SharedString>, Cx: &mut App) -> AnyView {

	let text = text.into();
	live(move |_| text.clone(), Cx)

}

pub fn live<E: IntoElement>(Content: impl FnMut(&App) -> E + 'static, Cx: &mut App) -> AnyView {
	Cx.new(|_| Tooltip { content: Content, menu: None }).into()
}

pub fn menu(Text: SharedString, Width: Pixels, Compact: bool, Cx: &mut App) -> AnyView {
	Cx.new(|_| Tooltip { content: move |_: &App| Text.clone(), menu: Some((Width, Compact)) }).into()
}

pub fn card(Cx: &App) -> Stateful<Div> {

	let theme = Cx.global::<Theme>();
	tokens::tooltip::card(div().id("fw-tooltip").role(Role::Tooltip))
		.font_family(theme.font_family.clone())
		.text_color(theme.text)
		.bg(theme.card)
		.border_color(theme.border)

}

struct Tooltip<F> {
	content: F,
	menu: Option<(Pixels, bool)>,
}

fn card_width(Viewport: Pixels, Panel: Option<Pixels>, Rem: Pixels) -> Pixels {

	let Width = Panel.map_or(Viewport, |W| W.min(Viewport));
	(Width - INSET.to_pixels(Rem) * 2. - space::XS.to_pixels(Rem)).max(px(0.))

}

impl<E: IntoElement, F: FnMut(&App) -> E + 'static> Render for Tooltip<F> {
	fn render(&mut self, window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		if cfg!(windows) && !window.is_window_hovered() {
			return div();
		}
		let Width = card_width(window.viewport_size().width, self.menu.map(|M| M.0), window.rem_size());
		let Style = if matches!(self.menu, Some((_, true))) { typography::CAPTION } else { typography::BODY };
		let card = Style.apply(card(Cx)).max_w(Width).child((self.content)(Cx));
		div().p(INSET).child(card)

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn long_hints_fit_the_smaller_of_menu_and_window() {

		let Rem = px(16.);
		assert_eq!(card_width(px(800.), Some(px(280.)), Rem), px(252.));
		assert_eq!(card_width(px(240.), Some(px(280.)), Rem), px(212.));
		assert_eq!(card_width(px(240.), None, Rem), px(212.));
		assert_eq!(card_width(px(10.), None, Rem), px(0.));

	}

	#[test]
	fn the_gap_scales_with_the_menu_text() {
		assert_eq!(card_width(px(375.), Some(px(350.)), px(20.)), px(315.));
	}
}

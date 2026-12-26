use super::*;
use crate::dock::grow_head::{Head, Layout};
use crate::dock::plan;

impl StartView {
	pub(super) fn account(&self, Size: f32, Text: f32, Gap: f32, Pal: Palette) -> Div {

		let Initial = self.user.chars().next().map(|C| C.to_uppercase().to_string()).unwrap_or_default();
		let Letter = Size * 13.0 / 28.0;
		let Picture = match &self.avatar {
			Some(Img) => div().size(px(Size)).flex_shrink_0().child(gpui::img(Img.clone()).size(px(Size)).rounded_full()).into_any_element(),
			None => div()
				.size(px(Size))
				.flex_shrink_0()
				.rounded_full()
				.bg(Pal.field_fill().hsla())
				.flex()
				.items_center()
				.justify_center()
				.text_size(px(Letter))
				.text_color(Pal.text_secondary().hsla())
				.child(div().relative().top(px(-Letter * 0.064)).child(Initial))
				.into_any_element(),
		};
		h_flex().flex_1().min_w_0().gap(px(Gap)).items_center().child(Picture).child(div().min_w_0().truncate().text_size(px(Text)).child(self.user.clone()))

	}

	pub(super) fn open_settings(&mut self, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		crate::dock::panel_parts::open_uri("ms-settings:");
		self.finish(Cx);

	}

	pub(super) fn toggle_power(&mut self, Cx: &mut Context<Self>) {

		if !self.live() {
			return;
		}
		self.app_menu = None;
		self.power_hi = 0;
		let Toggled = self.power.toggled();
		self.set_power(Toggled, Cx);

	}

	#[allow(clippy::too_many_arguments)]
	pub(super) fn row_button(&self, Id: &'static str, Icon: L, On: bool, Focus: &FocusHandle, Tip: &'static str, Side: f32, IconSize: f32, Radius: f32, Pal: Palette, Theme: ThemePalette) -> Stateful<Div> {

		let (Hover, Pressed) = (Pal.hover_fill().hsla(), Pal.pressed_fill().hsla());
		let Ring = Theme.accent;
		div()
			.id(Id)
			.size(px(Side))
			.flex()
			.items_center()
			.justify_center()
			.rounded(px(Radius))
			.border_2()
			.border_color(transparent_black())
			.cursor_pointer()
			.track_focus(Focus)
			.focus_visible(move |S| S.border_color(Ring))
			.when(On, |D| D.bg(Pressed))
			.when(!On, |D| D.hover(move |S| S.bg(Hover)))
			.active(move |S| S.bg(Pressed))
			.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx))
			.child(Icon::new(Icon).size(px(IconSize)).text_color(Pal.text().hsla()))

	}

	pub(super) fn render_grown_head(&mut self, head: Head, Opacity: f32, Pal: Palette, Theme: ThemePalette, Cx: &mut Context<Self>) -> AnyElement {

		let (SettingsFocus, PowerFocus) = (self.settings_focus.clone(), self.power_focus.clone());
		let PowerOn = self.power != PowerMenu::Closed;
		let Gear = self
			.row_button("start-settings", L::Settings, false, &SettingsFocus, t!("Ayarlar"), head.button, head.icon, head.button_radius, Pal, Theme)
			.on_click(Cx.listener(|This, _, _, Cx| This.open_settings(Cx)));
		let Power = self
			.row_button("start-power", L::Power, PowerOn, &PowerFocus, t!("Güç"), head.button, head.icon, head.button_radius, Pal, Theme)
			.on_click(Cx.listener(|This, _, _, Cx| This.toggle_power(Cx)));
		div()
			.id("start-head")
			.relative()
			.w_full()
			.h(px(head.height))
			.flex_shrink_0()
			.opacity(Opacity)
			.child(
				h_flex()
					.absolute()
					.top_0()
					.left(px(head.side))
					.right(px(head.side))
					.h(px(head.line_y))
					.gap(px(head.buttons_gap))
					.items_center()
					.child(self.account(head.avatar, head.name_text, head.name_gap, Pal))
					.child(Gear)
					.child(Power),
			)
			.child(div().absolute().left_0().right_0().top(px(head.line_y)).h(px(page::DIVIDER_H)).bg(Pal.separator().hsla()))
			.into_any_element()

	}

	pub(super) fn render_row_field(&mut self, layout: Layout, Alpha: f32, Grow: f32, Pal: Palette, Cx: &App) -> Div {

		let [X, Y, _, H] = layout.field;
		let W = layout.field_width(Grow);
		let K = layout.field_k;
		let Font = fw_ui::size::dock_text(K);
		let Secondary = Pal.text_secondary().hsla();
		let WordText = placeholder_for(FieldAt::Bottom);
		let Word = (self.input.read(Cx).value().is_empty() && search_word_fits(W / K, WordText)).then(|| {
			div().absolute().left_0().top_0().bottom_0().flex().items_center().text_size(Font).text_color(Secondary).child(WordText)
		});
		h_flex()
			.absolute()
			.left(px(X))
			.top(px(Y))
			.w(px(W))
			.h(px(H))
			.px(px(plan::FIELD_PAD_X * K))
			.gap(px(plan::FIELD_GAP * K))
			.items_center()
			.rounded_full()
			.overflow_hidden()
			.bg(Pal.field_fill().hsla())
			.opacity(Alpha)
			.child(Icon::new(L::Search).size(px(plan::FIELD_ICON * K)).text_color(Secondary))
			.child(
				div().relative().flex_1().min_w_0().h_full().flex().items_center().children(Word).child(
					fw_ui::size::dock_input(crate::text_menu::input(&self.input).appearance(false).font_family(fw_ui::theme::system_font(Cx)), Font).flex_1().min_w_0(),
				),
			)

	}
}

fn search_word_fits(FieldUnits: f32, Word: &str) -> bool {

	let Room = FieldUnits - 2.0 * plan::FIELD_PAD_X - plan::FIELD_ICON - plan::FIELD_GAP;
	Word.chars().count() as f32 * 14.0 <= Room

}

#[cfg(test)]
mod tests {
	use super::search_word_fits;
	use crate::dock::plan;

	#[test]
	fn the_search_word_stands_in_the_field_and_not_in_the_round_button() {

		assert!(!search_word_fits(plan::SEARCH_BUTTON, "Rechercher"), "the round button holds the picture alone");
		assert!(!search_word_fits(120.0, "Rechercher"), "a field still widening holds no word it cannot fit");
		assert!(search_word_fits(plan::SEARCH_W, "Rechercher"), "the full field holds the word");

	}
}

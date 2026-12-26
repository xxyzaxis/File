use super::{InputState, Menu, keys::word_at, layout::Text};
use crate::{FluentBuilder as _, Icon, IconName, Theme, h_flex, tokens::{BORDER, icon, input, radius, space, typography}};
use gpui::{AnyElement, App, Context, Div, Entity, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
	ParentElement, Pixels, Refineable, Render, RenderOnce, Stateful, StatefulInteractiveElement,
	StyleRefinement, Styled, Window, div};

enum Button {
	Clear(&'static str),
	Password { show: &'static str, hide: &'static str },
}

impl Button {
	fn presentation(&self, Empty: bool, Masked: bool) -> Option<(IconName, &'static str)> {
		match *self {
			Self::Clear(_) if Empty => None,
			Self::Clear(Label) => Some((IconName::CircleX, Label)),
			Self::Password { show: Show, .. } if Masked => Some((IconName::Eye, Show)),
			Self::Password { hide: Hide, .. } => Some((IconName::EyeOff, Hide)),
		}
	}
}

#[derive(IntoElement)]
pub struct Input {
	state: Entity<InputState>,
	style: StyleRefinement,
	prefix: Option<AnyElement>,
	suffix: Option<AnyElement>,
	frame: bool,
	button: Option<Button>,
	menu: Menu,
}

impl Styled for Input {
	fn style(&mut self) -> &mut StyleRefinement { &mut self.style }
}

impl Input {
	pub fn new(State: &Entity<InputState>, menu: Menu) -> Self {
		Self {
			state: State.clone(), style: StyleRefinement::default(), prefix: None, suffix: None,
			frame: true, button: None, menu,
		}
	}

	pub fn appearance(mut self, Frame: bool) -> Self {

		self.frame = Frame;
		self

	}

	pub fn form(self, Background: Hsla) -> Self {
		self.h(input::FORM_HEIGHT).py(input::PAD_Y).bg(Background)
	}

	pub fn filled(self, Height: Pixels, Background: Hsla) -> Self {
		self.appearance(false).h(Height).py(input::PAD_Y).rounded(radius::SMALL).bg(Background)
	}

	pub fn dialog(self, Background: Hsla, Border: Hsla) -> Self {
		self.filled(input::DIALOG_HEIGHT, Background).border(BORDER).border_color(Border)
	}

	pub fn prefix(mut self, Item: impl IntoElement) -> Self {

		self.prefix = Some(Item.into_any_element());
		self

	}

	pub fn suffix(mut self, Item: impl IntoElement) -> Self {

		self.suffix = Some(Item.into_any_element());
		self

	}

	pub fn clear_button(mut self, Label: &'static str) -> Self {

		self.button = Some(Button::Clear(Label));
		self

	}

	pub fn mask_toggle(mut self, Show: &'static str, Hide: &'static str) -> Self {

		self.button = Some(Button::Password { show: Show, hide: Hide });
		self

	}
}

impl RenderOnce for Input {
	fn render(self, window: &mut Window, Cx: &mut App) -> impl IntoElement {

		let State = self.state;
		let S = State.read(Cx);
		debug_assert!(S.rows.is_none());
		let Focused = S.focus.is_focused(window);
		let theme = Cx.global::<Theme>();
		let mut frame = frame(&State, self.menu, Cx)
			.gap(space::BADGE_X).px(input::FIELD_X).py(input::FIELD_Y).h(input::FIELD_HEIGHT)
			.when(self.frame, |D| D.rounded(radius::SMALL).bg(theme.card).border(BORDER)
				.border_color(if Focused { theme.accent } else { theme.border })
				.when(!Focused, |D| D.hover(|D| D.border_color(theme.text_secondary))))
			.children(self.prefix)
			.child(State.clone());
		frame.style().refine(&self.style);

		if let Some(Button) = self.button
			&& let Some((Name, Label)) = Button.presentation(S.value.text.is_empty(), S.masked) {
			let Clear = matches!(Button, Button::Clear(_));
			let Input = State.clone();
			let Hover = theme.text.opacity(input::HOVER);
			let Pressed = theme.text.opacity(input::PRESS);
			frame = frame.child(h_flex().id("field-button").role(gpui::Role::Button).aria_label(Label)
				.size(input::BUTTON).flex_shrink_0().justify_center().rounded(radius::SMALL).cursor_pointer()
				.hover(move |D| D.bg(Hover)).active(move |D| D.bg(Pressed))
				.on_mouse_down(MouseButton::Left, |_, window, Cx| {
					window.prevent_default();
					Cx.stop_propagation();
				})
				.on_click(move |_, window, Cx| {
					Input.update(Cx, |S, Cx| {
						S.focus(window, Cx);
						if Clear {
							S.edit(0..S.value.text.len(), "", false, window, Cx);
						} else {
							S.masked = !S.masked;
							S.changed(window, Cx);
						}
					});
					Cx.stop_propagation();
				})
				.child(Icon::new(Name).size(icon::SM).text_color(theme.text_secondary)));
		}
		frame.children(self.suffix)

	}
}

pub(super) fn frame(State: &Entity<InputState>, menu: Menu, Cx: &App) -> Stateful<Div> {

	let theme = Cx.global::<Theme>();
	let Mouse = State.clone();
	let MenuEnabled = State.read(Cx).menu_enabled;
	h_flex().id(("field", State.entity_id())).w_full().min_w_0()
		.line_height(input::LINE).text_size(typography::BODY.size)
		.font_family(theme.font_family.clone()).text_color(theme.text).cursor_text()
		.on_any_mouse_down(move |Ev, window, Cx| {
			if Ev.button == MouseButton::Left || (MenuEnabled && Ev.button == MouseButton::Right) {
				Mouse.update(Cx, |S, Cx| S.press(Ev, window, Cx));
				Cx.stop_propagation();
			}
		})
		.when(MenuEnabled, |D| {
			let State = State.clone();
			D.on_mouse_up(MouseButton::Right, move |Ev, window, Cx| {
				menu(&State, Ev.position, window, Cx);
				Cx.stop_propagation();
			})
		})

}

impl InputState {
	fn press(&mut self, Ev: &MouseDownEvent, window: &mut Window, Cx: &mut Context<Self>) {

		self.focus(window, Cx);
		if Ev.button == MouseButton::Right {
			if let Some(Layout) = &self.layout {
				let At = Layout.hit(Ev.position);
				if !self.selected_range().contains(&At) {
					self.move_head(At, Ev.position.y, false, window, Cx);
				}
			}
			return;
		}
		window.request_virtual_keyboard();
		self.thumb_grab = None;
		let Some(L) = &self.layout else { return };
		if let Some((Track, Thumb)) = L.thumb(self.scroll.y, self.rows)
			&& Track.contains(&Ev.position) {
			self.thumb_grab = Thumb.grab(Ev.position);
			self.dragging = self.thumb_grab.is_some();
			if !self.dragging {
				let Page = if Ev.position.y < Thumb.bounds(Track, crate::tokens::scroll::THUMB, true).top() {
					-Track.size.height
				} else { Track.size.height };
				self.scroll.y = (self.scroll.y + Page).clamp(Pixels::ZERO, L.scroll_limit());
				self.reveal = false;
			}
			Cx.notify();
			return;
		}
		let At = L.hit(Ev.position);
		if Ev.modifiers.alt && self.rows.is_some() {
			self.add_carets(Some(At), false, window, Cx);
			return;
		}
		match Ev.click_count {
			1 => self.move_head(At, Ev.position.y, Ev.modifiers.shift, window, Cx),
			2 => {
				let R = if self.masked { 0..self.value.text.len() } else { word_at(&self.value.text, At) };
				self.set_selected_range(R, Cx);
				window.notify_text_selection_changed(&self.focus);
			}
			_ if self.rows.is_some() => {
				self.set_selected_range(super::textarea::line_at(&self.value.text, At), Cx);
				window.notify_text_selection_changed(&self.focus);
			}
			_ => self.select_all(window, Cx),
		}
		self.dragging = true;

	}
}

impl Render for InputState {
	fn render(&mut self, window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let Field = div().id("editor").flex_1().min_w_0()
			.key_context("Input FwField").track_focus(&self.focus)
			.on_action(Cx.listener(Self::command))
			.child(Text(Cx.entity()));
		self.accessible(Field, window, Cx)

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn buttons_show_the_action_available_now() {

		let Clear = Button::Clear("clear");
		assert_eq!(Clear.presentation(true, false), None);
		assert_eq!(Clear.presentation(false, false), Some((IconName::CircleX, "clear")));
		let Eye = Button::Password { show: "show", hide: "hide" };
		assert_eq!(Eye.presentation(true, true), Some((IconName::Eye, "show")));
		assert_eq!(Eye.presentation(false, false), Some((IconName::EyeOff, "hide")));

	}
}

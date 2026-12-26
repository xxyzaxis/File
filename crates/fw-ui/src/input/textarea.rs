use super::{InputState, Menu, field::frame};
use crate::{Theme, size::RenameSize, tokens::{BORDER, input, radius, space, typography}};
use gpui::{App, Entity, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels, RenderOnce, Styled, Window};
use std::ops::Range;

#[derive(Clone, Copy)]
pub(super) enum Rows {
	List { min: usize, max: usize },
	Name { max: usize },
}

impl Rows {
	pub(super) fn limits(self) -> (usize, usize) {

		let (Min, Max) = match self {
			Self::List { min: Min, max: Max } => (Min.max(1), Max),
			Self::Name { max: Max } => (1, Max),
		};
		(Min, Max.max(Min))

	}
}

impl InputState {
	pub fn rows(self, Count: usize) -> Self { self.auto_grow(Count, Count) }

	pub fn auto_grow(mut self, Min: usize, Max: usize) -> Self {

		self.rows = Some(Rows::List { min: Min, max: Max });
		self

	}

	pub fn wrapped_name(mut self, Max: usize) -> Self {

		self.rows = Some(Rows::Name { max: Max });
		self

	}

	pub fn set_name_rows(&mut self, Max: usize, Cx: &mut gpui::Context<Self>) {

		self.rows = Some(Rows::Name { max: Max });
		Cx.notify();

	}
}

enum Surface {
	Dialog { background: Hsla, border: Option<Hsla> },
	Rename { size: RenameSize, tile_line: Option<Pixels>, lift: Pixels },
}

#[derive(IntoElement)]
pub struct Textarea {
	state: Entity<InputState>,
	menu: Menu,
	surface: Surface,
}

impl Textarea {
	pub fn dialog(State: &Entity<InputState>, menu: Menu, Background: Hsla, Border: Option<Hsla>) -> Self {
		Self { state: State.clone(), menu, surface: Surface::Dialog { background: Background, border: Border } }
	}

	pub fn rename(State: &Entity<InputState>, menu: Menu, Size: RenameSize, TileLine: Option<Pixels>, Lift: Pixels) -> Self {
		Self { state: State.clone(), menu, surface: Surface::Rename { size: Size, tile_line: TileLine, lift: Lift } }
	}
}

impl RenderOnce for Textarea {
	fn render(self, window: &mut Window, Cx: &mut App) -> impl IntoElement {

		let State = self.state;
		let S = State.read(Cx);
		debug_assert!(S.rows.is_some());
		let frame = frame(&State, self.menu, Cx).font_weight(typography::BODY.weight);
		let frame = match self.surface {
			Surface::Dialog { background: Background, border: Border } => {
				let theme = Cx.global::<Theme>();
				let frame = frame.rounded(radius::SMALL).bg(Background).border(BORDER)
					.px(input::FIELD_X).py(space::SM);
				if let Some(Border) = Border {
					frame.border_color(Border)
				} else if S.focus.is_focused(window) {
					frame.border_color(theme.accent)
				} else {
					frame.border_color(theme.border).hover(|D| D.border_color(theme.text_secondary))
				}
			}
			Surface::Rename { size: Size, tile_line: TileLine, lift: Lift } => Size.multiline(frame, TileLine, window.rem_size()).mt(-Lift),
		};
		frame.child(State.clone()).on_scroll(move |Ev, _, Cx| {
			State.update(Cx, |S, Cx| {
				let Some(L) = &S.layout else { return };
				let Delta = Ev.delta.pixel_delta(L.line_height()).y;
				let Y = (S.scroll.y - Delta).clamp(Pixels::ZERO, L.scroll_limit());
				if Y != S.scroll.y {
					S.scroll.y = Y;
					S.reveal = false;
					Cx.notify();
					Cx.stop_propagation();
				}
			});
		})

	}
}

pub(super) fn line_at(Text: &str, At: usize) -> Range<usize> {

	let Start = Text[..At].rfind('\n').map_or(0, |I| I + 1);
	let End = Text[At..].find('\n').map_or(Text.len(), |I| At + I);
	Start..End

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn growth_counts_visual_rows_and_keeps_fixed_lists_fixed() {

		let Rows = Rows::List { min: 2, max: 8 };
		let (Min, Max) = Rows.limits();
		assert_eq!([0usize, 1, 5, 8, 9].map(|n| n.clamp(Min, Max)), [2, 2, 5, 8, 8]);
		assert_eq!(Rows::List { min: 8, max: 8 }.limits(), (8, 8));
		assert_eq!(Rows::List { min: 3, max: 1 }.limits(), (3, 3));
		assert_eq!(Rows::Name { max: 4 }.limits(), (1, 4));
		assert_eq!(Rows::Name { max: 0 }.limits(), (1, 1));

	}

	#[test]
	fn triple_click_selects_one_name_even_on_an_empty_line() {

		let Names = "one\n猫 😀\n\nlast\n";
		assert_eq!(&Names[line_at(Names, 3)], "one");
		assert_eq!(&Names[line_at(Names, 8)], "猫 😀");
		assert_eq!(line_at(Names, 13), 13..13);
		assert_eq!(line_at(Names, Names.len()), Names.len()..Names.len());
		assert_eq!(line_at("", 0), 0..0);

	}
}

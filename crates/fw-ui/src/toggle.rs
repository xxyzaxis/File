use gpui::{AnyElement, App, ClickEvent, Div, Hsla, InteractiveElement, ParentElement, Pixels, Role,
	SharedString, Stateful, StatefulInteractiveElement, Styled, Toggled, Window, transparent_black};

use crate::{FluentBuilder as _, h_flex, tokens::{BORDER, radius, space, typography}};

pub struct Colors {
	pub idle: Hsla,
	pub disabled: Hsla,
	pub accent: Hsla,
	pub selection: Hsla,
	pub selection_border: Hsla,
	pub hover: Hsla,
	pub pressed: Hsla,
}

impl Colors {
	pub fn button(
		&self,
		Id: &'static str,
		Name: &'static str,
		On: bool,
		Enabled: bool,
		Icon: Option<AnyElement>,
		Click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
	) -> Stateful<Div> {

		let Ink = if !Enabled { self.disabled } else if On { self.accent } else { self.idle };
		h_flex()
			.id(Id)
			.role(Role::Button)
			.aria_label(SharedString::new_static(Name))
			.aria_toggled(if On { Toggled::True } else { Toggled::False })
			.aria_disabled(!Enabled)
			.justify_center()
			.rounded(radius::SMALL)
			.text_color(Ink)
			.border(BORDER)
			.border_color(if On { self.selection_border } else { transparent_black() })
			.when(On, |D| D.bg(self.selection))
			.when(Enabled, |D| {
				D.hover(|S| if On { S.border_color(self.accent) } else { S.bg(self.hover) })
					.active(|S| S.bg(self.pressed))
					.on_click(Click)
			})
			.children(Icon)

	}
}

pub fn labelled(Button: Stateful<Div>, Word: &'static str, Text: Hsla, Rem: Pixels) -> Stateful<Div> {
	Button.px(space::SM.to_pixels(Rem) - BORDER).gap(space::BADGE_X)
		.child(gpui::div().text_size(typography::BODY.size).text_color(Text).whitespace_nowrap().child(Word))
}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::{black, blue, px, white};

	fn colors() -> Colors {
		Colors { idle: black(), disabled: black().opacity(0.4), accent: blue(), selection: white().opacity(0.2),
			selection_border: blue().opacity(0.6), hover: white().opacity(0.1), pressed: white().opacity(0.3) }
	}

	#[test]
	fn selection_uses_the_window_fill_and_keeps_the_icon_in_place() {

		let P = colors();
		let mut Off = P.button("off", "Search", false, true, None, |_, _, _| {});
		let mut On = P.button("on", "Search", true, true, None, |_, _, _| {});
		assert_eq!(Off.text_style().color, Some(P.idle));
		assert_eq!(On.text_style().color, Some(P.accent));
		assert!(Off.style().background.is_none());
		assert_eq!(On.style().background, Some(P.selection.into()));
		assert_eq!(On.style().border_color, Some(P.selection_border));
		assert_eq!(Off.style().border_widths.left, On.style().border_widths.left);

	}

	#[test]
	fn disabled_wins_over_accent_icons() {

		let mut P = colors();
		P.idle = P.accent;
		let mut Filter = P.button("filter", "Filter", false, false, None, |_, _, _| {});
		assert_eq!(Filter.text_style().color, Some(P.disabled));

	}

	#[test]
	fn labelled_commands_keep_the_same_inset_at_each_text_size() {
		for (Rem, Pad) in [(px(16.), px(7.)), (px(20.), px(9.))] {
			let Button = colors().button("shelf", "Shelf", true, true, None, |_, _, _| {});
			let mut Button = labelled(Button, "Shelf", black(), Rem);
			assert_eq!(Button.style().padding.left, Some(Pad.into()));
			assert_eq!(Button.style().padding.right, Some(Pad.into()));
			assert_eq!(Button.style().border_widths.left, Some(BORDER.into()));
		}
	}
}

use fw_ui::{Icon, IconName as L, tokens::{icon, input as field}};
use fw_ui::input::{Input, InputState, Edit, Textarea};
use gpui::*;

use crate::fluent_menu::{Item, Menu, MenuIcon};
use crate::t;
use crate::theme::Palette;

pub fn input(State: &Entity<InputState>) -> Input {
	Input::new(State, show_at)
}

fn search_field(State: &Entity<InputState>, P: &Palette) -> Input {
	input(State)
		.prefix(Icon::new(L::Search).size(icon::SM).text_color(P.text_secondary))
		.clear_button(t!("Temizle"))
}

pub(crate) fn search(State: &Entity<InputState>, P: &Palette) -> Input {
	search_field(State, P).form(P.hover)
}

pub(crate) fn bin_search(State: &Entity<InputState>, P: &Palette) -> Input {
	search_field(State, P).filled(field::TOOLBAR_HEIGHT, P.hover).w(px(220.))
}

pub(crate) fn palette_input(State: &Entity<InputState>, P: &Palette, Symbol: L) -> Input {
	input(State).filled(field::PALETTE_HEIGHT, P.hover)
		.prefix(Icon::new(Symbol).size(icon::SM).text_color(P.text_secondary))
}

pub(crate) fn textarea(State: &Entity<InputState>, P: &Palette, Border: Option<Hsla>) -> Textarea {
	Textarea::dialog(State, show_at, P.content_bg, Border)
}

pub(crate) fn rename_area(Name: String, MaxRows: usize, Window: &mut Window, Cx: &mut Context<InputState>) -> InputState {
	InputState::new(Window, Cx)
		.wrapped_name(MaxRows)
		.default_value(Name)
}

fn offers(Editable: bool, Masked: bool, Selected: bool) -> (bool, bool, bool) {

	let Copy = Selected && !Masked;
	(Copy && Editable, Copy, Editable)

}

pub(crate) fn show_at(State: &Entity<InputState>, At: Point<Pixels>, Window: &mut Window, Cx: &mut App) {

	let S = State.read(Cx);
	let (Cut, Copy, Paste) = offers(true, S.is_masked(), !S.selected_range().is_empty());
	let Act = |Action: Edit| {
		let St = State.clone();
		move |Window: &mut Window, Cx: &mut App| {
			St.update(Cx, |S, Cx| S.focus(Window, Cx));
			Window.dispatch_action(Box::new(Action), Cx);
		}
	};
	let Items = vec![
		Item::action(t!("Kes"), MenuIcon::Lucide(L::Scissors), Act(Edit::Cut)).hint("Ctrl+X").enabled(Cut),
		Item::action(t!("Kopyala"), MenuIcon::Lucide(L::Copy), Act(Edit::Copy)).hint("Ctrl+C").enabled(Copy),
		Item::action(t!("Yapıştır"), MenuIcon::Lucide(L::ClipboardPaste), Act(Edit::Paste)).hint("Ctrl+V").enabled(Paste),
		Item::Separator,
		Item::action(t!("Tümünü seç"), MenuIcon::None, Act(Edit::SelectAll)).hint("Ctrl+A"),
	];
	crate::fluent_menu::show(Menu { quick: Vec::new(), items: Items }, At, Window, Cx);

}

#[cfg(test)]
mod tests {
	use super::offers;

	#[test]
	fn a_selection_is_cut_and_copied_where_the_box_allows_it() {

		assert_eq!(offers(true, false, true), (true, true, true));
		assert_eq!(offers(true, false, false), (false, false, true), "nothing selected: paste only");
		assert_eq!(offers(false, false, true), (false, true, false), "read-only: copy only");
		assert_eq!(offers(true, true, true), (false, false, true), "a hidden password is never copied out");

	}
}

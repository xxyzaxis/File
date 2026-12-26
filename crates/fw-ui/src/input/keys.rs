use super::{InputEvent, InputState, Rows, visual::{self, VisualDirection}};
use gpui::{ClipboardItem, Context, EntityInputHandler, KeyBinding, Window};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

gpui::actions!(fw_field, [NextField, PreviousField]);

#[derive(Clone, Copy, PartialEq, gpui::Action)]
#[action(namespace = fw_field, no_json)]
pub enum Edit {
	Copy, Cut, Paste, SelectAll, Undo, Redo, Escape, AddAbove, AddBelow,
	Delete { back: bool, word: bool },
	Enter { secondary: bool, shift: bool },
	Move { key: &'static str, extend: bool },
}

pub(crate) fn bindings() -> impl Iterator<Item = KeyBinding> {

	use Edit::*;
	let Field = Some("FwField");
	let Shortcuts = [
		KeyBinding::new("tab", NextField, Field),
		KeyBinding::new("shift-tab", PreviousField, Field),
		KeyBinding::new("enter", Enter { secondary: false, shift: false }, Field),
		KeyBinding::new("shift-enter", Enter { secondary: false, shift: true }, Field),
		KeyBinding::new("ctrl-enter", Enter { secondary: true, shift: false }, Field),
		KeyBinding::new("escape", Escape, Field),
		KeyBinding::new("ctrl-alt-up", AddAbove, Field),
		KeyBinding::new("ctrl-alt-down", AddBelow, Field),
		KeyBinding::new("shift-alt-left", Move { key: "left", extend: true }, Field),
		KeyBinding::new("shift-alt-right", Move { key: "right", extend: true }, Field),
		KeyBinding::new("ctrl-a", SelectAll, Field),
		KeyBinding::new("ctrl-c", Copy, Field),
		KeyBinding::new("ctrl-x", Cut, Field),
		KeyBinding::new("ctrl-v", Paste, Field),
		KeyBinding::new("ctrl-insert", Copy, Field),
		KeyBinding::new("shift-insert", Paste, Field),
		KeyBinding::new("ctrl-z", Undo, Field),
		KeyBinding::new("ctrl-y", Redo, Field),
		KeyBinding::new("ctrl-shift-z", Redo, Field),
	];
	let Deletions = [
		("backspace", "shift-backspace", "ctrl-backspace", true),
		("delete", "shift-delete", "ctrl-delete", false),
	].into_iter().flat_map(move |(Key, Shift, Ctrl, Back)| {
		[
			KeyBinding::new(Key, Delete { back: Back, word: false }, Field),
			KeyBinding::new(Shift, Delete { back: Back, word: false }, Field),
			KeyBinding::new(Ctrl, Delete { back: Back, word: true }, Field),
		]
	});
	let Movements = [
		("left", "shift-left"), ("right", "shift-right"), ("up", "shift-up"), ("down", "shift-down"),
		("pageup", "shift-pageup"), ("pagedown", "shift-pagedown"), ("home", "shift-home"), ("end", "shift-end"),
		("ctrl-home", "ctrl-shift-home"), ("ctrl-end", "ctrl-shift-end"),
		("ctrl-left", "ctrl-shift-left"), ("ctrl-right", "ctrl-shift-right"),
	].into_iter().flat_map(move |(Key, Shift)| {
		[
			KeyBinding::new(Key, Move { key: Key, extend: false }, Field),
			KeyBinding::new(Shift, Move { key: Key, extend: true }, Field),
		]
	});
	Shortcuts.into_iter().chain(Deletions).chain(Movements)

}

pub fn step(Text: &str, At: usize, Back: bool, Word: bool) -> usize {
	if Back {
		if Word {
			Text[..At].split_word_bound_indices().rev().find(|(_, S)| !S.trim().is_empty()).map_or(0, |(I, _)| I)
		} else {
			Text[..At].grapheme_indices(true).next_back().map_or(0, |(I, _)| I)
		}
	} else if Word {
		Text[At..].split_word_bound_indices().find(|(_, S)| !S.trim().is_empty()).map_or(Text.len(), |(I, S)| At + I + S.len())
	} else {
		At + Text[At..].graphemes(true).next().map_or(0, str::len)
	}
}

pub fn word_at(Text: &str, At: usize) -> Range<usize> {
	Text.split_word_bound_indices().find(|(I, S)| I + S.len() > At.min(Text.len().saturating_sub(1)))
		.map_or(0..0, |(I, S)| I..I + S.len())
}

fn newline(rows: Option<Rows>, Secondary: bool) -> bool {
	!Secondary && matches!(rows, Some(Rows::List { .. }))
}

impl InputState {
	pub(super) fn command(&mut self, Command: &Edit, window: &mut Window, Cx: &mut Context<Self>) {

		use Edit::*;
		let mut range = self.selected_range();
		match *Command {
			Escape => {
				if self.value.extra.take().is_some() {
					Cx.notify();
				} else if self.composition.is_some() {
					self.unmark_text(window, Cx);
				} else {
					Cx.propagate();
				}
			}
			AddAbove | AddBelow => {
				if self.rows.is_none() { Cx.propagate(); return; }
				self.add_carets(None, *Command == AddAbove, window, Cx);
			}
			Copy | Cut => {
				if self.masked { return; }
				if self.value.extra.is_some() {
					let Text = self.value.copied();
					if !Text.is_empty() {
						Cx.write_to_clipboard(ClipboardItem::new_string(Text));
						if *Command == Cut { self.batch("", false, None, window, Cx); }
					}
					return;
				}
				if range.is_empty() { return; }
				Cx.write_to_clipboard(ClipboardItem::new_string(self.value.text[range.clone()].to_string()));
				if *Command == Cut { self.edit(range, "", false, window, Cx); }
			}
			Paste => {
				if let Some(Item) = Cx.read_from_clipboard() { self.paste(Item, window, Cx); }
			}
			SelectAll => self.select_all(window, Cx),
			Undo | Redo => self.history(*Command == Redo, window, Cx),
			Delete { back: Back, word: Word } => {
				if self.value.extra.is_some() {
					self.batch("", false, Some((Back, Word)), window, Cx);
					return;
				}
				if range.is_empty() {
					let Other = step(&self.value.text, self.cursor(), Back, Word);
					range = Other.min(self.cursor())..Other.max(self.cursor());
				}
				if !range.is_empty() { self.edit(range, "", false, window, Cx); }
			}
			Enter { secondary: Secondary, shift: Shift } => {
				if self.composition.is_some() {
					self.unmark_text(window, Cx);
					return;
				}
				if newline(self.rows, Secondary) {
					if self.value.extra.is_some() {
						self.batch("\n", false, None, window, Cx);
					} else {
						self.edit(range, "\n", false, window, Cx);
					}
				} else {
					self.typing = None;
					Cx.propagate();
				}
				Cx.emit(InputEvent::PressEnter { secondary: Secondary, shift: Shift });
			}
			Move { key: Key, extend: Extend } => {
				if self.rows.is_none() && matches!(Key, "up" | "down" | "pageup" | "pagedown") {
					Cx.propagate();
					return;
				}
				let Extra = self.value.extra.as_ref().map(|Items| Items.iter().map(|&(A, B)| {
					let (A, B, _, _) = self.moved(A, B, Key, Extend, None);
					(A, B)
				}).collect());
				let (A, B, Goal, Upstream) = self.moved(self.value.anchor, self.cursor(), Key, Extend, self.goal_x);
				self.set_selected_range_with_direction(A.min(B)..A.max(B), B < A, Cx);
				if let Some(Extra) = Extra { self.value.set_extra(Extra); }
				self.goal_x = Goal;
				if Upstream && let Some(L) = &mut self.layout { L.set_upstream(Some(B)); }
				window.notify_text_selection_changed(&self.focus);
			}
		}

	}

	pub fn right_moves(&self) -> bool {
		moves_right(&self.value.text, self.path(), self.value.range(), self.cursor())
	}

	fn path(&self) -> &[usize] {

		if self.masked { return &[]; }
		self.layout.as_ref().and_then(|L| L.path())
			.unwrap_or_else(|| self.visual_path.get_or_init(|| visual::path(&self.value.text)))

	}

	fn moved(&self, Anchor: usize, Head: usize, Key: &str, Extend: bool, Goal: Option<gpui::Pixels>) -> (usize, usize, Option<gpui::Pixels>, bool) {

		let range = Anchor.min(Head)..Anchor.max(Head);
		let mut Column = None;
		let mut Upstream = Key == "end";
		let Next = match Key {
			"left" | "right" => {
				let Left = Key == "left";
				let Dir = if Left { VisualDirection::Left } else { VisualDirection::Right };
				let Path = self.path();
				if !Path.is_empty() {
					let Near = |At: usize| Path.iter().copied().min_by_key(|P| P.abs_diff(At)).unwrap_or(At);
					let (Anchor, Head) = (Near(Anchor), Near(Head));
					let range = Anchor.min(Head)..Anchor.max(Head);
					let (R, Reversed) = visual::move_on_path(Path, range, Head, Head < Anchor, Dir, Extend);
					return if Reversed { (R.end, R.start, None, false) } else { (R.start, R.end, None, false) };
				}
				if !Extend && !range.is_empty() {
					if Left { range.start } else { range.end }
				} else {
					step(&self.value.text, Head, Left, false)
				}
			}
			"ctrl-left" | "ctrl-right" => step(&self.value.text, Head, Key == "ctrl-left", true),
			"ctrl-home" => 0,
			"ctrl-end" => self.value.text.len(),
			"home" | "end" => self.layout.as_ref().map_or_else(
				|| if Key == "home" { 0 } else { self.value.text.len() },
				|L| L.edge(Head, Key == "home")),
			_ => {
				let Some(L) = self.layout.as_ref() else { return (Anchor, Head, Goal, false) };
				let (Index, X, AtEnd) = L.vertical(Head, Goal, Key);
				Upstream = AtEnd;
				Column = Some(X);
				Index
			}
		};
		(if Extend { Anchor } else { Next }, Next, Column, Upstream)

	}

	pub(super) fn move_head(&mut self, Next: usize, Y: gpui::Pixels, Extend: bool, window: &mut Window, Cx: &mut Context<Self>) {

		let Upstream = self.layout.as_ref().is_some_and(|L| L.at_row_end(Next, Y));
		let Anchor = if Extend { self.value.anchor } else { Next };
		self.set_selected_range_with_direction(Anchor.min(Next)..Anchor.max(Next), Next < Anchor, Cx);
		if Upstream && let Some(L) = &mut self.layout { L.set_upstream(Some(Next)); }
		window.notify_text_selection_changed(&self.focus);

	}
}

fn moves_right(Text: &str, Path: &[usize], range: std::ops::Range<usize>, Head: usize) -> bool {
	if !range.is_empty() {
		true
	} else if Path.is_empty() {
		Head < Text.len()
	} else {
		visual::move_on_path(Path, range, Head, false, VisualDirection::Right, false).0 != (Head..Head)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn right_is_free_only_where_the_caret_has_nowhere_to_go() {

		let Free = |Text: &str, range: std::ops::Range<usize>, Head| !super::moves_right(Text, &super::visual::path(Text), range, Head);
		assert!(Free("", 0..0, 0), "an empty box");
		assert!(Free("chrome", 6..6, 6), "after the last letter");
		assert!(!Free("chrome", 0..0, 0), "after Home");
		assert!(!Free("chrome", 5..5, 5), "after Left");
		assert!(!Free("chrome", 0..6, 6), "a selection is let go first");
		assert!(!Free("ابت", 6..6, 6));
		assert!(Free("ابت", 0..0, 0));

	}

	#[test]
	fn arrows_and_delete_step_over_whole_graphemes() {

		let S = "e\u{301}👩‍💻";
		assert_eq!(step(S, 0, false, false), 3);
		assert_eq!(step(S, S.len(), true, false), 3);
		assert_eq!(step("one  two", 5, true, true), 0);
		assert_eq!(step("one  two", 3, false, true), 8);
		assert_eq!(word_at("a 猫", 5), 2..5);

	}

	#[test]
	fn enter_submits_a_name_and_adds_a_row_to_a_list() {

		let Names = Some(Rows::List { min: 8, max: 8 });
		assert!(!newline(None, false));
		assert!(!newline(Some(Rows::Name { max: 3 }), false));
		assert!(newline(Names, false));
		assert!(!newline(Names, true));

	}
}

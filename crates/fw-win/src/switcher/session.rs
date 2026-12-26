use super::SwitchItem;
use super::chord::{Effect, Scope};
use super::layout::Layout;
use super::select::{Selection, keep_scope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
	Nothing,
	Redraw,
	Choose(isize),
	Cancel,
	Close(isize, u32),
}

#[derive(Clone, Debug)]
pub struct Session {
	items: Vec<SwitchItem>,
	selection: Selection,
	scope: Scope,
}

impl Session {
	pub fn open(All: Vec<SwitchItem>, Scope: Scope, Backwards: bool) -> Session {
		Session::open_from(All, Scope, Backwards, true)
	}

	pub fn open_from(All: Vec<SwitchItem>, Scope: Scope, Backwards: bool, FirstIsCurrent: bool) -> Session {

		let Items = keep_scope(All, Scope, |I| I.group.clone());
		let Selection = Selection::opened_from(Items.len(), 1, Backwards, FirstIsCurrent);
		Session { items: Items, selection: Selection, scope: Scope }

	}

	pub fn fit(&mut self, layout: &Layout) {

		let Selected = self.selection.index();
		self.items.truncate(layout.visible.max(1));
		self.selection = Selection::opened(self.items.len(), layout.cols, false);
		if let Some(I) = Selected {
			self.selection.set(I.min(self.items.len().saturating_sub(1)));
		}

	}

	pub fn items(&self) -> &[SwitchItem] {
		&self.items
	}

	pub fn scope(&self) -> Scope {
		self.scope
	}

	pub fn selected(&self) -> Option<usize> {
		self.selection.index()
	}

	pub fn is_empty(&self) -> bool {
		self.items.is_empty()
	}

	pub fn apply(&mut self, Effect: Effect) -> Step {

		let Before = self.selection.index();
		match Effect {
			Effect::Open { .. } => return Step::Nothing,
			Effect::Step { backwards: Backwards } => self.selection.step(Backwards),
			Effect::Move(dir) => self.selection.move_dir(dir),
			Effect::Choose => {
				return match self.selection.chosen() {
					Some(I) => Step::Choose(self.items[I].hwnd),
					None => Step::Cancel,
				};
			}
			Effect::Cancel => return Step::Cancel,
			Effect::Close => {
				return match self.selection.index().filter(|_| !self.items.is_empty()) {
					Some(I) => self.close_at(I),
					None => Step::Nothing,
				};
			}
		}
		if self.selection.index() != Before { Step::Redraw } else { Step::Nothing }

	}

	pub fn hover(&mut self, I: usize) -> Step {

		if self.selection.index() == Some(I) || I >= self.items.len() {
			return Step::Nothing;
		}
		self.selection.set(I);
		Step::Redraw

	}

	pub fn close_at(&mut self, I: usize) -> Step {

		if I >= self.items.len() {
			return Step::Nothing;
		}
		let Selected = self.selection.index().map(|S| if S > I { S - 1 } else { S });
		let Gone = self.items.remove(I);
		self.selection = Selection::opened(self.items.len(), 1, false);
		if let Some(S) = Selected.filter(|_| !self.items.is_empty()) {
			self.selection.set(S.min(self.items.len() - 1));
		}
		Step::Close(Gone.hwnd, Gone.pid)

	}

	pub fn click(&mut self, I: usize) -> Step {
		match self.items.get(I) {
			Some(Item) => Step::Choose(Item.hwnd),
			None => Step::Nothing,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::super::chord::Dir;
	use super::super::layout::plan;
	use super::*;
	use crate::dock::layout::Rect;

	fn item(Hwnd: isize, Group: &str) -> SwitchItem {
		SwitchItem {
			hwnd: Hwnd,
			title: format!("w{Hwnd}"),
			pid: 1,
			exe: None,
			app_id: None,
			group: Group.into(),
			minimized: false,
			suspended: false,
			other_desktop: false,
		}
	}

	fn four() -> Vec<SwitchItem> {
		vec![item(1, "a"), item(2, "b"), item(3, "a"), item(4, "c")]
	}

	#[test]
	fn it_opens_on_the_window_used_before_the_current_one() {

		let S = Session::open(four(), Scope::AllWindows, false);
		assert_eq!(S.selected(), Some(1));

	}

	#[test]
	fn an_open_effect_fed_to_an_open_session_does_not_step_again() {

		let mut S = Session::open(four(), Scope::AllWindows, false);
		assert_eq!(S.apply(Effect::Open { scope: Scope::AllWindows, backwards: false }), Step::Nothing);
		assert_eq!(S.selected(), Some(1));
		assert_eq!(S.apply(Effect::Choose), Step::Choose(2), "a quick release still chooses the window used before");
		let mut Back = Session::open(four(), Scope::AllWindows, true);
		assert_eq!(Back.apply(Effect::Open { scope: Scope::AllWindows, backwards: true }), Step::Nothing);
		assert_eq!(Back.selected(), Some(3));

	}

	#[test]
	fn with_the_foreground_not_in_the_list_the_first_tab_selects_the_first_window() {

		let S = Session::open_from(four(), Scope::AllWindows, false, false);
		assert_eq!(S.selected(), Some(0));
		let S = Session::open_from(four(), Scope::AllWindows, false, true);
		assert_eq!(S.selected(), Some(1));

	}

	#[test]
	fn tab_steps_and_enter_chooses_that_window() {

		let mut S = Session::open(four(), Scope::AllWindows, false);
		assert_eq!(S.apply(Effect::Step { backwards: false }), Step::Redraw);
		assert_eq!(S.selected(), Some(2));
		assert_eq!(S.apply(Effect::Choose), Step::Choose(3));

	}

	#[test]
	fn releasing_alt_straight_after_opening_chooses_the_previous_window() {

		let mut S = Session::open(four(), Scope::AllWindows, false);
		assert_eq!(S.apply(Effect::Choose), Step::Choose(2));

	}

	#[test]
	fn escape_cancels_and_chooses_nothing() {

		let mut S = Session::open(four(), Scope::AllWindows, false);
		assert_eq!(S.apply(Effect::Cancel), Step::Cancel);

	}

	#[test]
	fn this_app_opens_with_only_the_windows_of_the_app_in_front() {

		let S = Session::open(four(), Scope::ThisApp, false);
		let Hwnds: Vec<isize> = S.items().iter().map(|I| I.hwnd).collect();
		assert_eq!(Hwnds, vec![1, 3]);
		assert_eq!(S.selected(), Some(1), "the other window of the app");

	}

	#[test]
	fn shift_tab_opens_on_the_oldest() {

		let S = Session::open(four(), Scope::AllWindows, true);
		assert_eq!(S.selected(), Some(3));

	}

	#[test]
	fn an_empty_list_has_nothing_to_choose() {

		let mut S = Session::open(Vec::new(), Scope::AllWindows, false);
		assert!(S.is_empty());
		assert_eq!(S.apply(Effect::Choose), Step::Cancel);
		assert_eq!(S.apply(Effect::Step { backwards: false }), Step::Nothing);

	}

	#[test]
	fn a_move_that_changes_nothing_asks_for_no_redraw() {

		let mut S = Session::open(vec![item(1, "a")], Scope::AllWindows, false);
		assert_eq!(S.apply(Effect::Move(Dir::Down)), Step::Nothing);
		assert_eq!(S.apply(Effect::Step { backwards: false }), Step::Nothing, "one window: Tab stays on it");

	}

	#[test]
	fn the_pointer_selects_and_a_click_chooses() {

		let mut S = Session::open(four(), Scope::AllWindows, false);
		assert_eq!(S.hover(1), Step::Nothing, "already selected");
		assert_eq!(S.hover(3), Step::Redraw);
		assert_eq!(S.selected(), Some(3));
		assert_eq!(S.hover(99), Step::Nothing);
		assert_eq!(S.click(0), Step::Choose(1));
		assert_eq!(S.click(99), Step::Nothing);

	}

	#[test]
	fn fitting_to_the_layout_drops_what_did_not_fit_and_keeps_the_selection_inside() {

		let All: Vec<SwitchItem> = (1..=400).map(|I| item(I, "g")).collect();
		let mut S = Session::open(All, Scope::AllWindows, true);
		let layout = plan(400, Rect::new(0, 0, 1920, 1032), 1.0);
		assert!(layout.visible < 400);
		S.fit(&layout);
		assert_eq!(S.items().len(), layout.visible);
		assert_eq!(S.selected(), Some(layout.visible - 1));

	}

	#[test]
	fn after_fitting_the_arrows_use_the_layouts_columns() {

		let All: Vec<SwitchItem> = (1..=12).map(|I| item(I, "g")).collect();
		let mut S = Session::open(All, Scope::AllWindows, false);
		let layout = plan(12, Rect::new(0, 0, 1920, 1032), 1.0);
		assert_eq!(layout.cols, 6);
		S.fit(&layout);
		assert_eq!(S.selected(), Some(1));
		S.apply(Effect::Move(Dir::Down));
		assert_eq!(S.selected(), Some(7), "one row down is six cards on");

	}

	#[test]
	fn closing_a_card_takes_it_out_and_keeps_the_selections_place() {

		let mut S = Session::open(vec![item(1, "a"), item(2, "b"), item(3, "c")], Scope::AllWindows, false);
		assert_eq!(S.selected(), Some(1), "a first Tab selects the window used before");
		assert_eq!(S.apply(Effect::Close), Step::Close(2, 1));
		assert_eq!(S.items().iter().map(|i| i.hwnd).collect::<Vec<_>>(), vec![1, 3]);
		assert_eq!(S.selected(), Some(1), "the same place: the next window");
		assert_eq!(S.apply(Effect::Close), Step::Close(3, 1));
		assert_eq!(S.selected(), Some(0), "the last card went: the one before it");
		let mut M = Session::open(vec![item(1, "a"), item(2, "b"), item(3, "c")], Scope::AllWindows, true);
		assert_eq!(M.selected(), Some(2));
		assert_eq!(M.close_at(0), Step::Close(1, 1));
		assert_eq!((M.selected(), M.items()[1].hwnd), (Some(1), 3), "still on window 3");
		assert_eq!(M.close_at(9), Step::Nothing);
		assert_eq!(S.apply(Effect::Close), Step::Close(1, 1));
		assert!(S.is_empty());
		assert_eq!(S.apply(Effect::Close), Step::Nothing);

	}
}

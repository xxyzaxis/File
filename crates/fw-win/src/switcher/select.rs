use super::chord::Dir;
use super::chord::Scope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
	len: usize,
	cols: usize,
	index: usize,
}

impl Selection {
	pub fn opened(Len: usize, Cols: usize, Backwards: bool) -> Selection {
		Selection::opened_from(Len, Cols, Backwards, true)
	}

	pub fn opened_from(Len: usize, Cols: usize, Backwards: bool, FirstIsCurrent: bool) -> Selection {

		let Index = match (Len, Backwards) {
			(0 | 1, _) => 0,
			(N, true) => N - 1,
			(_, false) => usize::from(FirstIsCurrent),
		};
		Selection { len: Len, cols: Cols.max(1), index: Index }

	}

	pub fn index(&self) -> Option<usize> {
		(self.len > 0).then_some(self.index)
	}

	pub fn len(&self) -> usize {
		self.len
	}

	pub fn is_empty(&self) -> bool {
		self.len == 0
	}

	pub fn set_cols(&mut self, Cols: usize) {
		self.cols = Cols.max(1);
	}

	pub fn set(&mut self, Index: usize) {
		if Index < self.len {
			self.index = Index;
		}
	}

	pub fn step(&mut self, Backwards: bool) {

		if self.len == 0 {
			return;
		}
		self.index = if Backwards { (self.index + self.len - 1) % self.len } else { (self.index + 1) % self.len };

	}

	pub fn move_dir(&mut self, dir: Dir) {

		if self.len == 0 {
			return;
		}
		match dir {
			Dir::Left => self.step(true),
			Dir::Right => self.step(false),
			Dir::Down | Dir::Up => {
				let Cols = self.cols;
				let Rows = self.len.div_ceil(Cols);
				if Rows < 2 {
					return;
				}
				let (Row, Col) = (self.index / Cols, self.index % Cols);
				let ToRow = if dir == Dir::Down { (Row + 1) % Rows } else { (Row + Rows - 1) % Rows };
				self.index = (ToRow * Cols + Col).min(self.len - 1);
			}
		}

	}

	pub fn chosen(&self) -> Option<usize> {
		self.index()
	}
}

pub fn keep_scope<T>(Items: Vec<T>, Scope: Scope, GroupOf: impl Fn(&T) -> String) -> Vec<T> {
	match Scope {
		Scope::AllWindows => Items,
		Scope::ThisApp => {
			let Some(Front) = Items.first().map(&GroupOf) else { return Items };
			Items.into_iter().filter(|I| GroupOf(I) == Front).collect()
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn opening_forward_selects_the_window_used_before_this_one() {

		assert_eq!(Selection::opened(5, 5, false).index(), Some(1));
		assert_eq!(Selection::opened(2, 2, false).index(), Some(1));

	}

	#[test]
	fn when_the_first_card_is_not_the_window_in_front_the_first_tab_selects_it() {

		assert_eq!(Selection::opened_from(5, 5, false, false).index(), Some(0));
		assert_eq!(Selection::opened_from(5, 5, false, true).index(), Some(1));
		assert_eq!(Selection::opened_from(5, 5, true, false).index(), Some(4), "backwards is the oldest either way");

	}

	#[test]
	fn opening_backwards_selects_the_last() {
		assert_eq!(Selection::opened(5, 5, true).index(), Some(4));
	}

	#[test]
	fn one_window_selects_itself_and_none_selects_nothing() {

		assert_eq!(Selection::opened(1, 1, false).index(), Some(0));
		assert_eq!(Selection::opened(1, 1, true).index(), Some(0));
		let mut none = Selection::opened(0, 3, false);
		assert_eq!(none.index(), None);
		none.step(false);
		none.move_dir(Dir::Down);
		assert_eq!(none.chosen(), None);

	}

	#[test]
	fn tab_wraps_both_ways() {

		let mut S = Selection::opened(3, 3, false);
		S.step(false);
		assert_eq!(S.index(), Some(2));
		S.step(false);
		assert_eq!(S.index(), Some(0));
		S.step(true);
		assert_eq!(S.index(), Some(2));

	}

	#[test]
	fn left_and_right_run_through_the_rows() {

		let mut S = Selection::opened(7, 3, false);
		S.set(2);
		S.move_dir(Dir::Right);
		assert_eq!(S.index(), Some(3), "to the next row");
		S.move_dir(Dir::Left);
		assert_eq!(S.index(), Some(2));
		S.set(6);
		S.move_dir(Dir::Right);
		assert_eq!(S.index(), Some(0), "from the last card to the first");

	}

	#[test]
	fn up_and_down_keep_the_column_and_wrap() {

		let mut S = Selection::opened(7, 3, false);
		S.set(1);
		S.move_dir(Dir::Down);
		assert_eq!(S.index(), Some(4));
		S.move_dir(Dir::Down);
		assert_eq!(S.index(), Some(6), "the short last row has no column 1: its last card");
		S.move_dir(Dir::Down);
		assert_eq!(S.index(), Some(0), "from the last row to the first row, column 0 (6 % 3)");
		S.set(4);
		S.move_dir(Dir::Up);
		assert_eq!(S.index(), Some(1));
		S.move_dir(Dir::Up);
		assert_eq!(S.index(), Some(6), "from the first row to the last: column 1 is missing there");

	}

	#[test]
	fn with_one_row_up_and_down_do_nothing() {

		let mut S = Selection::opened(3, 5, false);
		S.move_dir(Dir::Down);
		assert_eq!(S.index(), Some(1));
		S.move_dir(Dir::Up);
		assert_eq!(S.index(), Some(1));

	}

	#[test]
	fn setting_a_card_that_is_not_there_is_ignored() {

		let mut S = Selection::opened(3, 3, false);
		S.set(9);
		assert_eq!(S.index(), Some(1));
		S.set(2);
		assert_eq!(S.index(), Some(2));

	}

	#[test]
	fn a_new_column_count_changes_the_vertical_moves() {

		let mut S = Selection::opened(6, 3, false);
		S.set(0);
		S.move_dir(Dir::Down);
		assert_eq!(S.index(), Some(3));
		S.set_cols(2);
		S.set(0);
		S.move_dir(Dir::Down);
		assert_eq!(S.index(), Some(2));

	}

	#[test]
	fn this_app_keeps_the_windows_of_the_app_in_front() {

		let Items = vec![("a", 1), ("b", 2), ("a", 3), ("c", 4), ("a", 5)];
		let Kept = keep_scope(Items.clone(), Scope::ThisApp, |I| I.0.to_string());
		assert_eq!(Kept, vec![("a", 1), ("a", 3), ("a", 5)]);
		assert_eq!(keep_scope(Items.clone(), Scope::AllWindows, |I| I.0.to_string()), Items);
		assert!(keep_scope(Vec::<(&str, i32)>::new(), Scope::ThisApp, |I| I.0.to_string()).is_empty());

	}
}

use super::startlist::{self, Cursor, Move};
use super::startpage::{self, COLS, REC_COLS, Spot, TabStop};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldAt {
	Top,
	Bottom,
}

pub fn field_at(InRow: bool) -> FieldAt {
	if InRow { FieldAt::Bottom } else { FieldAt::Top }
}

fn nearest_to_a_field_below(Cols: usize, Page: usize, PerPage: usize, Pins: usize, Recs: usize) -> Option<Spot> {

	let Cols = Cols.max(1);
	if Recs > 0 {
		return Some(Spot::Rec((Recs - 1) / REC_COLS * REC_COLS));
	}
	if Pins == 0 {
		return None;
	}
	let PerPage = PerPage.max(Cols);
	let Range = startpage::page_range(Page, PerPage, Pins);
	(!Range.is_empty()).then(|| Spot::Pin(Range.start + (Range.len() - 1) / Cols * Cols))

}

pub fn home_step(Field: FieldAt, Cur: Option<Spot>, Mv: Move, Page: usize, PerPage: usize, Pins: usize, Recs: usize) -> Option<Spot> {
	home_step_in(COLS, Field, Cur, Mv, Page, PerPage, Pins, Recs)
}

#[allow(clippy::too_many_arguments)]
pub fn home_step_in(Cols: usize, Field: FieldAt, Cur: Option<Spot>, Mv: Move, Page: usize, PerPage: usize, Pins: usize, Recs: usize) -> Option<Spot> {

	let Next = startpage::step_home_in(Cols, Cur, Mv, Page, PerPage, Pins, Recs);
	if Field == FieldAt::Top {
		return Next;
	}
	match (Cur, Mv) {
		(None, Move::Up | Move::PageUp) => nearest_to_a_field_below(Cols, Page, PerPage, Pins, Recs),
		(Some(C), Move::Down) if Next == Some(C) => None,
		_ => Next,
	}

}

pub fn list_step(Field: FieldAt, Cur: Option<Cursor>, Mv: Move, Apps: usize, Nearest: Option<usize>) -> Option<Cursor> {

	let Next = startlist::step(Cur, Mv, 0, Apps);
	match (Field, Cur, Mv) {
		(FieldAt::Bottom, Some(C), Move::Down) if Next == Some(C) => None,
		(FieldAt::Bottom, None, Move::Up | Move::PageUp) => Nearest.filter(|&J| J < Apps).map(Cursor::App),
		_ => Next,
	}

}

pub fn results_step(Selected: usize, Up: bool, N: usize) -> usize {
	startlist::step_results(Selected, Up, N)
}

pub fn tab_stop(Field: FieldAt, At: TabStop, Back: bool, PageButtonShown: bool) -> TabStop {

	if Field == FieldAt::Top {
		return startpage::next_tab_stop(At, Back, PageButtonShown);
	}
	let Stops: &[TabStop] = if PageButtonShown { &[TabStop::Gear, TabStop::Power, TabStop::PageButton, TabStop::Field] } else { &[TabStop::Gear, TabStop::Power, TabStop::Field] };
	let I = Stops.iter().position(|S| *S == At).unwrap_or(Stops.len() - 1);
	Stops[if Back { (I + Stops.len() - 1) % Stops.len() } else { (I + 1) % Stops.len() }]

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn with_the_field_on_top_nothing_changes() {

		let Spots = [None, Some(Spot::Pin(0)), Some(Spot::Pin(7)), Some(Spot::Pin(17)), Some(Spot::Rec(0)), Some(Spot::Rec(5))];
		for Cur in Spots {
			for Mv in [Move::Left, Move::Right, Move::Up, Move::Down, Move::PageUp, Move::PageDown] {
				assert_eq!(home_step(FieldAt::Top, Cur, Mv, 0, 18usize, 30, 6), startpage::step_home(Cur, Mv, 0, 18usize, 30, 6), "{Cur:?} {Mv:?}");
			}
		}
		for Cur in [None, Some(Cursor::App(0)), Some(Cursor::App(9))] {
			for Mv in [Move::Up, Move::Down, Move::PageUp, Move::PageDown] {
				assert_eq!(list_step(FieldAt::Top, Cur, Mv, 10, Some(4)), startlist::step(Cur, Mv, 0, 10));
			}
		}
		let mut At = TabStop::Field;
		let mut Seen = Vec::new();
		for _ in 0..4 {
			At = tab_stop(FieldAt::Top, At, false, true);
			Seen.push(At);
		}
		assert_eq!(Seen, [TabStop::PageButton, TabStop::Gear, TabStop::Power, TabStop::Field]);

	}

	#[test]
	fn up_from_a_field_below_lands_on_the_thing_nearest_to_it() {

		assert_eq!(home_step(FieldAt::Bottom, None, Move::Up, 0, 18usize, 30, 6), Some(Spot::Rec(4)));
		assert_eq!(home_step(FieldAt::Bottom, None, Move::PageUp, 0, 18usize, 30, 5), Some(Spot::Rec(4)), "five entries: the last row has one");
		assert_eq!(home_step(FieldAt::Bottom, None, Move::Up, 0, 18usize, 30, 1), Some(Spot::Rec(0)));
		assert_eq!(home_step(FieldAt::Bottom, None, Move::Up, 0, 18usize, 30, 0), Some(Spot::Pin(12)));
		assert_eq!(startpage::page_range(1, 18usize, 30), 18..30);
		assert_eq!(home_step(FieldAt::Bottom, None, Move::Up, 1, 18usize, 30, 0), Some(Spot::Pin(24)));
		assert_eq!(nearest_to_a_field_below(COLS, 1, 18usize, 20, 0), Some(Spot::Pin(18)));
		assert_eq!(nearest_to_a_field_below(COLS, 0, 18usize, 8, 0), Some(Spot::Pin(6)));
		assert_eq!(home_step(FieldAt::Bottom, None, Move::Up, 0, 18usize, 0, 0), None);
		assert_eq!(home_step(FieldAt::Bottom, None, Move::Left, 0, 18usize, 30, 6), None);

	}

	#[test]
	fn the_keys_that_used_to_enter_the_content_still_do() {
		for Mv in [Move::Down, Move::Right, Move::PageDown] {
			assert_eq!(home_step(FieldAt::Bottom, None, Mv, 0, 18usize, 30, 6), Some(Spot::Pin(0)), "{Mv:?}");
			assert_eq!(home_step(FieldAt::Bottom, None, Mv, 0, 18usize, 0, 6), Some(Spot::Rec(0)), "{Mv:?}");
		}
	}

	#[test]
	fn down_on_the_bottom_row_goes_back_to_the_field_and_anywhere_else_it_moves_on() {

		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Rec(4)), Move::Down, 0, 18usize, 30, 6), None);
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Rec(5)), Move::Down, 0, 18usize, 30, 6), None);
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Rec(2)), Move::Down, 0, 18usize, 30, 6), Some(Spot::Rec(4)));
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Pin(14)), Move::Down, 0, 18usize, 30, 6), Some(Spot::Rec(0)));
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Pin(16)), Move::Down, 0, 18usize, 30, 6), Some(Spot::Rec(1)));
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Pin(14)), Move::Down, 0, 18usize, 30, 0), None);
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Pin(2)), Move::Down, 0, 18usize, 30, 0), Some(Spot::Pin(8)));
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Pin(2)), Move::Down, 0, 18usize, 8, 0), Some(Spot::Pin(7)));
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Pin(7)), Move::Down, 0, 18usize, 8, 0), None);
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Pin(1)), Move::Up, 0, 18usize, 30, 6), Some(Spot::Pin(1)));
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Pin(1)), Move::PageDown, 0, 18usize, 30, 6), Some(Spot::Pin(19)));
		assert_eq!(home_step(FieldAt::Bottom, Some(Spot::Pin(1)), Move::Right, 0, 18usize, 30, 6), Some(Spot::Pin(2)));

	}

	#[test]
	fn the_all_apps_list_returns_to_the_field_from_its_last_app_and_up_enters_at_the_row_nearest_to_it() {

		assert_eq!(list_step(FieldAt::Bottom, None, Move::Down, 5, Some(3)), Some(Cursor::App(0)));
		assert_eq!(list_step(FieldAt::Bottom, None, Move::Up, 5, Some(3)), Some(Cursor::App(3)));
		assert_eq!(list_step(FieldAt::Bottom, None, Move::PageUp, 5, Some(3)), Some(Cursor::App(3)));
		assert_eq!(list_step(FieldAt::Bottom, None, Move::Up, 5, None), None);
		assert_eq!(list_step(FieldAt::Bottom, None, Move::Up, 3, Some(3)), None);
		assert_eq!(list_step(FieldAt::Top, None, Move::Up, 5, Some(3)), None);
		assert_eq!(list_step(FieldAt::Bottom, Some(Cursor::App(2)), Move::Down, 5, Some(3)), Some(Cursor::App(3)));
		assert_eq!(list_step(FieldAt::Bottom, Some(Cursor::App(4)), Move::Down, 5, Some(3)), None);
		assert_eq!(list_step(FieldAt::Bottom, Some(Cursor::App(0)), Move::Up, 5, Some(3)), Some(Cursor::App(0)));
		assert_eq!(list_step(FieldAt::Bottom, Some(Cursor::App(0)), Move::PageDown, 5, Some(3)), Some(Cursor::App(4)));
		assert_eq!(list_step(FieldAt::Bottom, None, Move::Down, 0, None), None);

	}

	#[test]
	fn the_field_is_below_exactly_when_it_stands_in_the_islands_row() {

		assert_eq!(field_at(true), FieldAt::Bottom);
		assert_eq!(field_at(false), FieldAt::Top);

	}

	#[test]
	fn the_results_selection_wraps_and_never_leaves_the_list() {

		assert_eq!(results_step(0, true, 5), 4);
		assert_eq!(results_step(4, false, 5), 0);
		assert_eq!(results_step(1, false, 5), 2);
		assert_eq!(results_step(0, false, 0), 0);

	}

	#[test]
	fn tab_follows_the_order_on_the_screen_when_the_field_is_below() {

		let Walk = |Start: TabStop, Back: bool, Button: bool, N: usize| {
			let mut At = Start;
			(0..N).map(|_| {
				At = tab_stop(FieldAt::Bottom, At, Back, Button);
				At
			}).collect::<Vec<_>>()
		};
		assert_eq!(Walk(TabStop::Field, false, true, 4), [TabStop::Gear, TabStop::Power, TabStop::PageButton, TabStop::Field]);
		assert_eq!(Walk(TabStop::Field, true, true, 4), [TabStop::PageButton, TabStop::Power, TabStop::Gear, TabStop::Field]);
		assert_eq!(Walk(TabStop::Field, false, false, 3), [TabStop::Gear, TabStop::Power, TabStop::Field]);
		assert_eq!(tab_stop(FieldAt::Bottom, TabStop::PageButton, false, false), TabStop::Gear);

	}
}

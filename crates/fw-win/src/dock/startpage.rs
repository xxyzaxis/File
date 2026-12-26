use super::startlist::Move;

pub const PANEL_W: f32 = 642.0;
pub const PANEL_MAX_H: f32 = 720.0;
pub const SIDE_PAD: f32 = 28.0;
pub const TOP_PAD: f32 = 24.0;
pub const SEARCH_H: f32 = 36.0;
pub const SEARCH_RADIUS: f32 = 18.0;
pub const SECTION_GAP: f32 = 24.0;
pub const HEAD_H: f32 = 28.0;
pub const TILE_H: f32 = 94.0;
pub const TILE_ICON: f32 = 36.0;
pub const REC_ROW_H: f32 = 52.0;
pub const FOOTER_H: f32 = 64.0;
pub const NOTICE_H: f32 = 28.0;
pub const DIVIDER_H: f32 = 1.0;

pub const COLS: usize = 6;
pub const REC_COLS: usize = 2;
pub const REC_MAX: usize = 6;
pub const ROWS: usize = 3;
pub const ROWS_ROOMY: usize = 5;

pub const CELL_W: f32 = (PANEL_W - 2.0 * SIDE_PAD) / COLS as f32;

pub const SIZE_CHOICES: [u8; 6] = [70, 85, 100, 115, 130, 145];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dims {
	pub cols: usize,
	pub cell: f32,
	pub w: f32,
	pub max_h: f32,
	pub extra_rows: usize,
}

pub const DIMS: Dims = Dims { cols: COLS, cell: CELL_W, w: PANEL_W, max_h: PANEL_MAX_H, extra_rows: 0 };

pub fn dims(Percent: u8) -> Dims {

	let (Lo, Hi) = (SIZE_CHOICES[0], SIZE_CHOICES[SIZE_CHOICES.len() - 1]);
	let P = f32::from(Percent.clamp(Lo, Hi)) / 100.0;
	let Cols = ((COLS as f32 * P).round() as usize).max(4);
	let MaxH = (PANEL_MAX_H * P).round();
	let ExtraRows = ((MaxH - PANEL_MAX_H) / TILE_H).floor().max(0.0) as usize;
	Dims { cols: Cols, cell: CELL_W, w: Cols as f32 * CELL_W + 2.0 * SIDE_PAD, max_h: MaxH, extra_rows: ExtraRows }

}

pub const MIN_CELL_W: f32 = 86.0;

pub fn narrowed(D: Dims, Room: f32) -> Dims {

	if Room.is_nan() || D.w <= Room {
		return D;
	}
	let Cell = ((Room - 2.0 * SIDE_PAD) / D.cols as f32).floor();
	if Cell < MIN_CELL_W { D } else { Dims { cell: Cell, w: D.cols as f32 * Cell + 2.0 * SIDE_PAD, ..D } }

}

const CHROME_H: f32 = TOP_PAD + SEARCH_H + SECTION_GAP + DIVIDER_H + FOOTER_H;

pub fn room_above(GlassTop: i32, WorkTop: i32, Scale: f32, Gap: f32) -> f32 {

	let Scale = if Scale > 0.0 { Scale } else { 1.0 };
	((GlassTop - WorkTop) as f32 / Scale - Gap).max(0.0)

}

pub fn panel_height(Room: f32) -> f32 {
	panel_height_in(DIMS, Room)
}

pub fn panel_height_in(D: Dims, Room: f32) -> f32 {
	if Room.is_nan() { D.max_h } else { Room.clamp(1.0, D.max_h) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Page {
	#[default]
	Home,
	All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Escape {
	ClearQuery,
	Back,
	Close,
}

pub fn escape(Page: Page, QueryEmpty: bool) -> Escape {
	match (QueryEmpty, Page) {
		(false, _) => Escape::ClearQuery,
		(true, Page::All) => Escape::Back,
		(true, Page::Home) => Escape::Close,
	}
}

pub fn backspace_goes_back(Page: Page, QueryEmpty: bool) -> bool {
	Page == Page::All && QueryEmpty
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabStop {
	Field,
	PageButton,
	Gear,
	Power,
}

pub fn next_tab_stop(At: TabStop, Back: bool, PageButtonShown: bool) -> TabStop {

	let Stops: &[TabStop] = if PageButtonShown { &[TabStop::Field, TabStop::PageButton, TabStop::Gear, TabStop::Power] } else { &[TabStop::Field, TabStop::Gear, TabStop::Power] };
	let I = Stops.iter().position(|s| *s == At).unwrap_or(0);
	Stops[if Back { (I + Stops.len() - 1) % Stops.len() } else { (I + 1) % Stops.len() }]

}

pub fn page_button_shown(Searching: bool, AppsReady: bool) -> bool {
	!Searching && AppsReady
}

pub fn letters_offered(Page: Page, Overview: bool) -> bool {
	Page == Page::All || Overview
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HomeLayout {
	pub rows: usize,
	pub per_page: usize,
	pub pages: usize,
	pub rec_rows: usize,
}

impl HomeLayout {
	pub fn height(self) -> f32 {
		CHROME_H + pinned_cost(self.rows) + rec_cost(self.rec_rows)
	}
}

fn pinned_cost(Rows: usize) -> f32 {
	HEAD_H + Rows as f32 * TILE_H
}

fn rec_cost(Rows: usize) -> f32 {
	if Rows == 0 { 0.0 } else { SECTION_GAP + HEAD_H + Rows as f32 * REC_ROW_H }
}

pub fn page_room(H: f32, Notice: bool) -> f32 {
	if Notice { (H - NOTICE_H).max(0.0) } else { H }
}

pub fn home_layout(H: f32, Pins: usize, Recs: usize) -> HomeLayout {
	home_layout_in(DIMS, H, Pins, Recs)
}

pub fn home_layout_in(D: Dims, H: f32, Pins: usize, Recs: usize) -> HomeLayout {

	let Body = (H - CHROME_H).max(0.0);
	let mut RecRows = Recs.min(REC_MAX).div_ceil(REC_COLS);
	let Most = if RecRows == 0 { ROWS_ROOMY } else { ROWS } + D.extra_rows;
	let mut Rows = Pins.div_ceil(D.cols).clamp(ROWS, Most);
	while pinned_cost(Rows) + rec_cost(RecRows) > Body {
		if Rows > 2 {
			Rows -= 1;
		} else if RecRows > 1 {
			RecRows -= 1;
		} else if Rows > 1 {
			Rows -= 1;
		} else if RecRows > 0 {
			RecRows = 0;
		} else {
			break;
		}
	}
	let PerPage = Rows * D.cols;
	HomeLayout { rows: Rows, per_page: PerPage, pages: Pins.div_ceil(PerPage).max(1), rec_rows: RecRows }

}

pub fn overview_layout(H: f32, Pins: usize) -> HomeLayout {
	overview_layout_in(DIMS, H, Pins)
}

pub fn overview_layout_in(D: Dims, H: f32, Pins: usize) -> HomeLayout {

	let MaxRows = ((H - CHROME_H - HEAD_H * 2.0 - SECTION_GAP - 126.0) / TILE_H).floor().clamp(0.0, 2.0 + D.extra_rows as f32) as usize;
	let Rows = Pins.div_ceil(D.cols).min(MaxRows.max(1));
	let PerPage = Rows.max(1) * D.cols;
	HomeLayout { rows: Rows, per_page: PerPage, pages: Pins.div_ceil(PerPage).max(1), rec_rows: 0 }

}

pub fn page_of(Pin: usize, PerPage: usize) -> usize {
	Pin / PerPage.max(1)
}

pub fn page_range(Page: usize, PerPage: usize, Pins: usize) -> std::ops::Range<usize> {

	let From = (Page * PerPage).min(Pins);
	From..(From + PerPage).min(Pins)

}

pub fn clamp_page(Page: usize, Pages: usize) -> usize {
	Page.min(Pages.max(1) - 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
	Pin(usize),
	Rec(usize),
}

pub fn step_home(Cur: Option<Spot>, Mv: Move, Page: usize, PerPage: usize, Pins: usize, Recs: usize) -> Option<Spot> {
	step_home_in(COLS, Cur, Mv, Page, PerPage, Pins, Recs)
}

#[allow(clippy::too_many_arguments)]
pub fn step_home_in(Cols: usize, Cur: Option<Spot>, Mv: Move, Page: usize, PerPage: usize, Pins: usize, Recs: usize) -> Option<Spot> {

	let Cols = Cols.max(1);
	let PerPage = PerPage.max(Cols);
	let First = || if Pins > 0 { Some(Spot::Pin(page_range(Page, PerPage, Pins).start)) } else if Recs > 0 { Some(Spot::Rec(0)) } else { None };
	let Some(Cur) = Cur else {
		return match Mv {
			Move::Down | Move::Right | Move::PageDown => First(),
			_ => None,
		};
	};
	match Cur {
		Spot::Pin(I) => {
			if Pins == 0 {
				return if Recs > 0 { Some(Spot::Rec(0)) } else { None };
			}
			let I = I.min(Pins - 1);
			let At = page_of(I, PerPage);
			let PageEnd = ((At + 1) * PerPage).min(Pins);
			Some(match Mv {
				Move::Left => Spot::Pin(I.saturating_sub(1)),
				Move::Right => Spot::Pin((I + 1).min(Pins - 1)),
				Move::Up => Spot::Pin(if I % PerPage >= Cols { I - Cols } else { I }),
				Move::Down => {
					if (I / Cols + 1) * Cols < PageEnd {
						Spot::Pin((I + Cols).min(PageEnd - 1))
					} else if Recs > 0 {
						Spot::Rec(if Recs > 1 && (I % Cols) >= Cols / 2 { 1 } else { 0 })
					} else {
						Spot::Pin(I)
					}
				}
				Move::PageDown => {
					if PageEnd < Pins { Spot::Pin((I + PerPage).min(Pins - 1)) } else { Spot::Pin(I) }
				}
				Move::PageUp => {
					if At > 0 { Spot::Pin(I - PerPage) } else { Spot::Pin(I) }
				}
			})
		}
		Spot::Rec(J) => {
			if Recs == 0 {
				return None;
			}
			let J = J.min(Recs - 1);
			Some(match Mv {
				Move::Left => Spot::Rec(if J % REC_COLS == 1 { J - 1 } else { J }),
				Move::Right => Spot::Rec(if J % REC_COLS == 0 && J + 1 < Recs { J + 1 } else { J }),
				Move::Down | Move::PageDown => {
					if (J / REC_COLS + 1) * REC_COLS < Recs {
						Spot::Rec((J + REC_COLS).min(Recs - 1))
					} else {
						Spot::Rec(J)
					}
				}
				Move::Up | Move::PageUp => {
					if J >= REC_COLS {
						Spot::Rec(J - REC_COLS)
					} else if Pins > 0 {
						let Start = page_range(Page, PerPage, Pins).start;
						let End = (Start + PerPage).min(Pins);
						let Bottom = Start + (PerPage / Cols - 1) * Cols;
						Spot::Pin((Bottom + (J % REC_COLS) * (Cols / 2) + Cols / 4).min(End - 1))
					} else {
						Spot::Rec(J)
					}
				}
			})
		}
	}

}

#[derive(Clone, Copy, Debug, Default)]
pub struct WheelPager {
	rolled: f32,
	quiet_until_ms: u64,
}

pub const WHEEL_TURN: f32 = 36.0;
pub const WHEEL_QUIET_MS: u64 = 320;

impl WheelPager {
	pub fn feed(&mut self, Dy: f32, NowMs: u64) -> i32 {

		if NowMs < self.quiet_until_ms {
			self.rolled = 0.0;
			return 0;
		}
		if self.rolled * Dy < 0.0 {
			self.rolled = 0.0;
		}
		self.rolled += Dy;
		if self.rolled.abs() < WHEEL_TURN {
			return 0;
		}
		let Turn = if self.rolled < 0.0 { 1 } else { -1 };
		self.rolled = 0.0;
		self.quiet_until_ms = NowMs + WHEEL_QUIET_MS;
		Turn

	}
}

pub fn spot_after_turn(Spot: Option<Spot>) -> Option<Spot> {
	match Spot {
		Some(Spot::Pin(_)) => None,
		Other => Other,
	}
}

pub fn turned(Page: usize, Pages: usize, Turn: i32) -> usize {

	let P = if Turn < 0 { Page.saturating_sub(1) } else if Turn > 0 { Page + 1 } else { Page };
	clamp_page(P, Pages)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn escape_steps_back_one_state_at_a_time_and_only_the_home_page_closes() {

		assert_eq!(escape(Page::Home, false), Escape::ClearQuery);
		assert_eq!(escape(Page::All, false), Escape::ClearQuery, "a query is emptied first, on either page");
		assert_eq!(escape(Page::All, true), Escape::Back);
		assert_eq!(escape(Page::Home, true), Escape::Close);

	}

	#[test]
	fn backspace_leads_back_only_from_the_all_apps_page_with_nothing_typed() {

		assert!(backspace_goes_back(Page::All, true));
		assert!(!backspace_goes_back(Page::All, false), "with text typed it deletes");
		assert!(!backspace_goes_back(Page::Home, true), "the home page has no page behind it");
		assert_eq!(Page::default(), Page::Home, "the panel opens on the home page");

	}

	#[test]
	fn the_letters_to_jump_to_are_offered_wherever_all_apps_are_listed() {

		assert!(letters_offered(Page::All, false));
		assert!(letters_offered(Page::All, true));
		assert!(letters_offered(Page::Home, true), "the home page lists all apps");
		assert!(!letters_offered(Page::Home, false), "only the pinned and the recommended ones are there");

	}

	#[test]
	fn the_panel_is_never_taller_than_the_room_above_the_island() {

		assert_eq!(panel_height(900.0), PANEL_MAX_H);
		assert_eq!(panel_height(720.0), 720.0);
		assert_eq!(panel_height(540.0), 540.0);
		assert_eq!(panel_height(0.0), 1.0);
		assert_eq!(panel_height(-30.0), 1.0);
		assert_eq!(panel_height(f32::NAN), PANEL_MAX_H);
		assert_eq!(room_above(974, 0, 1.0, 8.0), 966.0);
		assert_eq!(room_above(1461, 0, 1.5, 8.0), 966.0);
		assert_eq!(room_above(100, 60, 1.0, 8.0), 32.0);
		assert_eq!(room_above(50, 60, 1.0, 8.0), 0.0, "no room is no negative room");
		assert_eq!(room_above(500, 0, 0.0, 8.0), 492.0, "a scale that was not read is 100 %");

	}

	#[test]
	fn overview_pages_pins_to_keep_the_apps_visible() {

		assert_eq!(overview_layout(720.0, 0).rows, 0);
		let Normal = overview_layout(720.0, 23);
		assert_eq!((Normal.rows, Normal.per_page, Normal.pages, Normal.rec_rows), (2, 12, 2, 0));
		let Short = overview_layout(400.0, 23);
		assert_eq!((Short.rows, Short.per_page, Short.pages), (1, 6, 4));

	}

	#[test]
	fn at_full_height_there_are_three_rows_of_pins_and_three_of_recommended_and_it_all_fits() {

		let L = home_layout(PANEL_MAX_H, 13, 6);
		assert_eq!((L.rows, L.per_page, L.pages, L.rec_rows), (3, 18, 1, 3));
		assert!(L.height() <= PANEL_MAX_H, "{}", L.height());
		assert_eq!(home_layout(PANEL_MAX_H, 13, 5).rec_rows, 3);
		assert_eq!(home_layout(PANEL_MAX_H, 13, 4).rec_rows, 2);
		assert_eq!(home_layout(PANEL_MAX_H, 13, 1).rec_rows, 1);
		assert_eq!(home_layout(PANEL_MAX_H, 13, 40).rec_rows, 3, "six entries at most");

	}

	#[test]
	fn more_pins_than_a_page_holds_make_pages() {

		assert_eq!(home_layout(PANEL_MAX_H, 18, 6).pages, 1);
		assert_eq!(home_layout(PANEL_MAX_H, 19, 6).pages, 2);
		assert_eq!(home_layout(PANEL_MAX_H, 36, 6).pages, 2);
		assert_eq!(home_layout(PANEL_MAX_H, 37, 6).pages, 3);
		assert_eq!(home_layout(PANEL_MAX_H, 0, 6).pages, 1, "no pins is one empty page, not none");

	}

	#[test]
	fn with_nothing_recommended_the_grid_takes_the_room() {

		assert_eq!(home_layout(PANEL_MAX_H, 13, 0).rows, 3);
		assert_eq!(home_layout(PANEL_MAX_H, 19, 0).rows, 4);
		assert_eq!(home_layout(PANEL_MAX_H, 31, 0).rows, 5);
		assert_eq!(home_layout(PANEL_MAX_H, 200, 0).rows, 5);
		let L = home_layout(PANEL_MAX_H, 31, 0);
		assert_eq!((L.per_page, L.pages, L.rec_rows), (30, 2, 0));
		assert!(L.height() <= PANEL_MAX_H);

	}

	#[test]
	fn a_short_panel_gives_up_rows_in_order_and_keeps_the_pins() {

		let mut Last = home_layout(PANEL_MAX_H, 30, 6);
		let mut H = PANEL_MAX_H;
		while H > 200.0 {
			H -= 4.0;
			let L = home_layout(H, 30, 6);
			if L.height() > H {
				assert_eq!((L.rows, L.rec_rows), (1, 0), "overflow at {H} px with {L:?}");
			}
			assert!(L.rows <= Last.rows && L.rec_rows <= Last.rec_rows, "never grows as the panel shrinks: {H}");
			Last = L;
		}
		let At = |H| {
			let L = home_layout(H, 30, 6);
			(L.rows, L.rec_rows)
		};
		assert_eq!(At(720.0), (3, 3));
		assert_eq!(At(560.0), (2, 2));
		assert_eq!(At(480.0), (2, 1));
		assert_eq!(At(440.0), (1, 1));
		assert_eq!(At(300.0), (1, 0));

	}

	#[test]
	fn the_grid_does_not_grow_when_the_recommended_entries_arrive() {

		let Waiting = home_layout(PANEL_MAX_H, 13, REC_MAX);
		let Arrived = home_layout(PANEL_MAX_H, 13, 6);
		assert_eq!(Waiting, Arrived);

	}

	#[test]
	fn pages_hold_their_pins_and_a_page_number_is_held_to_the_pages() {

		assert_eq!(page_of(0, 18), 0);
		assert_eq!(page_of(17, 18), 0);
		assert_eq!(page_of(18, 18), 1);
		assert_eq!(page_range(0, 18, 30), 0..18);
		assert_eq!(page_range(1, 18, 30), 18..30);
		assert_eq!(page_range(5, 18, 30), 30..30, "a page past the end is empty");
		assert_eq!(clamp_page(4, 2), 1);
		assert_eq!(clamp_page(0, 0), 0);
		assert_eq!(turned(0, 3, 1), 1);
		assert_eq!(turned(2, 3, 1), 2, "no wrap");
		assert_eq!(turned(0, 3, -1), 0);
		assert_eq!(turned(1, 3, 0), 1);

	}

	#[test]
	fn down_from_nothing_lands_on_the_first_tile_of_the_shown_page_or_the_first_entry() {

		assert_eq!(step_home(None, Move::Down, 0, 18, 30, 6), Some(Spot::Pin(0)));
		assert_eq!(step_home(None, Move::Down, 1, 18, 30, 6), Some(Spot::Pin(18)), "the page on the screen");
		assert_eq!(step_home(None, Move::Down, 0, 18, 0, 6), Some(Spot::Rec(0)));
		assert_eq!(step_home(None, Move::Down, 0, 18, 0, 0), None);
		assert_eq!(step_home(None, Move::Up, 0, 18, 30, 6), None);

	}

	#[test]
	fn the_grid_moves_by_tiles_and_rows_and_a_partial_row_gives_its_last_tile() {

		let St = |C, Mv| step_home(Some(Spot::Pin(C)), Mv, 0, 18, 8, 0);
		assert_eq!(St(0, Move::Right), Some(Spot::Pin(1)));
		assert_eq!(St(7, Move::Right), Some(Spot::Pin(7)), "no wrap");
		assert_eq!(St(0, Move::Left), Some(Spot::Pin(0)));
		assert_eq!(St(2, Move::Down), Some(Spot::Pin(7)), "the partial row's last tile");
		assert_eq!(St(7, Move::Up), Some(Spot::Pin(1)));
		assert_eq!(St(3, Move::Up), Some(Spot::Pin(3)), "top row");
		assert_eq!(St(7, Move::Down), Some(Spot::Pin(7)), "nothing recommended and nothing below: it holds");

	}

	#[test]
	fn left_and_right_run_on_across_the_pages_and_page_keys_turn_them() {

		let St = |C, Mv| step_home(Some(Spot::Pin(C)), Mv, page_of(C, 18), 18, 40, 0);
		assert_eq!(St(17, Move::Right), Some(Spot::Pin(18)), "onto the next page");
		assert_eq!(St(18, Move::Left), Some(Spot::Pin(17)));
		assert_eq!(St(5, Move::PageDown), Some(Spot::Pin(23)), "the same place on the next page");
		assert_eq!(St(23, Move::PageUp), Some(Spot::Pin(5)));
		assert_eq!(St(5, Move::PageUp), Some(Spot::Pin(5)), "first page");
		assert_eq!(St(39, Move::PageDown), Some(Spot::Pin(39)), "last page");
		assert_eq!(St(35, Move::PageDown), Some(Spot::Pin(39)), "the next page is short: its last tile");
		assert_eq!(St(18, Move::Up), Some(Spot::Pin(18)));
		assert_eq!(St(24, Move::Up), Some(Spot::Pin(18)));

	}

	#[test]
	fn down_from_the_bottom_row_goes_to_the_recommended_entries_under_the_same_half() {

		let St = |C, Mv| step_home(Some(Spot::Pin(C)), Mv, 0, 18, 13, 6);
		assert_eq!(St(7, Move::Down), Some(Spot::Pin(12)), "the third row's only tile");
		assert_eq!(St(12, Move::Down), Some(Spot::Rec(0)));
		let Full = |C| step_home(Some(Spot::Pin(C)), Move::Down, 0, 18, 18, 6);
		assert_eq!(Full(12), Some(Spot::Rec(0)));
		assert_eq!(Full(14), Some(Spot::Rec(0)));
		assert_eq!(Full(15), Some(Spot::Rec(1)));
		assert_eq!(Full(17), Some(Spot::Rec(1)));
		assert_eq!(step_home(Some(Spot::Pin(17)), Move::Down, 0, 18, 18, 1), Some(Spot::Rec(0)));

	}

	#[test]
	fn the_recommended_entries_move_across_and_down_and_up_returns_to_the_grid() {

		let St = |C, Mv| step_home(Some(Spot::Rec(C)), Mv, 0, 18, 13, 5);
		assert_eq!(St(0, Move::Right), Some(Spot::Rec(1)));
		assert_eq!(St(1, Move::Right), Some(Spot::Rec(1)));
		assert_eq!(St(1, Move::Left), Some(Spot::Rec(0)));
		assert_eq!(St(0, Move::Left), Some(Spot::Rec(0)));
		assert_eq!(St(0, Move::Down), Some(Spot::Rec(2)));
		assert_eq!(St(3, Move::Down), Some(Spot::Rec(4)), "the last row has one entry: the right column falls to it");
		assert_eq!(St(4, Move::Down), Some(Spot::Rec(4)), "the end holds");
		assert_eq!(St(4, Move::Right), Some(Spot::Rec(4)), "no entry to its right");
		assert_eq!(St(3, Move::Up), Some(Spot::Rec(1)));
		assert_eq!(St(0, Move::Up), Some(Spot::Pin(12)));
		let Full = |C| step_home(Some(Spot::Rec(C)), Move::Up, 0, 18, 18, 6);
		assert_eq!(Full(0), Some(Spot::Pin(13)));
		assert_eq!(Full(1), Some(Spot::Pin(16)));
		assert_eq!(step_home(Some(Spot::Rec(0)), Move::Up, 0, 18, 0, 6), Some(Spot::Rec(0)));

	}

	#[test]
	fn a_cursor_beyond_what_shrank_is_pulled_back() {

		assert_eq!(step_home(Some(Spot::Pin(50)), Move::Left, 0, 18, 3, 0), Some(Spot::Pin(1)));
		assert_eq!(step_home(Some(Spot::Rec(9)), Move::Left, 0, 18, 3, 2), Some(Spot::Rec(0)));
		assert_eq!(step_home(Some(Spot::Rec(0)), Move::Down, 0, 18, 3, 0), None, "the entries are gone");
		assert_eq!(step_home(Some(Spot::Pin(0)), Move::Down, 0, 18, 0, 3), Some(Spot::Rec(0)), "the pins are gone");

	}

	#[test]
	fn a_page_turns_when_the_wheel_has_rolled_enough_and_the_rest_of_the_notch_is_ignored() {

		let mut W = WheelPager::default();
		let mut T = 1_000;
		let mut Turns = Vec::new();
		for _ in 0..10 {
			Turns.push(W.feed(-12.0, T));
			T += 12;
		}
		assert_eq!(Turns.iter().filter(|&&x| x == 1).count(), 1, "one notch, one page: {Turns:?}");
		assert_eq!(Turns.iter().filter(|&&x| x == -1).count(), 0);
		T += WHEEL_QUIET_MS;
		assert_eq!(W.feed(40.0, T), -1);

	}

	#[test]
	fn rolling_back_drops_what_was_rolled_and_a_small_roll_turns_nothing() {

		let mut W = WheelPager::default();
		assert_eq!(W.feed(-20.0, 0), 0);
		assert_eq!(W.feed(15.0, 10), 0, "the other way: starts again from this");
		assert_eq!(W.feed(15.0, 20), 0);
		assert_eq!(W.feed(15.0, 30), -1, "15 + 15 + 15 is enough");
		assert_eq!(W.feed(0.0, 40), 0);

	}

	#[test]
	fn a_page_turned_by_the_wheel_or_a_dot_leaves_no_cursor_on_the_page_that_went() {

		let Per: usize = 18;
		let Pins: usize = 40;
		let Cursor = Some(Spot::Pin(2));
		assert_eq!(page_of(2, Per), 0);
		let Shown = turned(0, Pins.div_ceil(Per), 1);
		assert_eq!(Shown, 1);
		assert!(page_range(Shown, Per, Pins).start > 2);
		assert_eq!(spot_after_turn(Cursor), None);
		assert_eq!(step_home(spot_after_turn(Cursor), Move::Down, Shown, Per, Pins, 0), Some(Spot::Pin(page_range(Shown, Per, Pins).start)));
		assert_eq!(spot_after_turn(Some(Spot::Rec(1))), Some(Spot::Rec(1)));
		assert_eq!(spot_after_turn(None), None);

	}

	#[test]
	fn tab_skips_the_page_button_when_it_is_not_drawn() {

		use TabStop::*;
		assert_eq!(next_tab_stop(Field, false, true), PageButton);
		assert_eq!(next_tab_stop(PageButton, false, true), Gear);
		assert_eq!(next_tab_stop(Power, false, true), Field);
		assert_eq!(next_tab_stop(Field, true, true), Power);
		assert_eq!(next_tab_stop(Field, false, false), Gear);
		assert_eq!(next_tab_stop(Gear, true, false), Field);
		assert_eq!(next_tab_stop(Power, false, false), Field);
		assert_eq!(next_tab_stop(Field, true, false), Power);
		assert_eq!(next_tab_stop(PageButton, false, false), Gear);
		assert!(page_button_shown(false, true));
		assert!(!page_button_shown(true, true), "over the results");
		assert!(!page_button_shown(false, false), "before the apps came");

	}

	#[test]
	fn a_notice_row_is_paid_for_before_the_page_is_fitted() {

		for H in [300.0f32, 420.0, 520.0, 600.0, 660.0, 700.0, 720.0] {
			for Recs in [0usize, 2, 6] {
				let L = home_layout(page_room(H, true), 30, Recs);
				if L.rows >= 1 && L.height() <= page_room(H, true) {
					assert!(L.height() + NOTICE_H <= H, "h {H} recs {Recs}: {} + notice", L.height());
				}
				let Whole = home_layout(H, 30, Recs);
				if Whole.height() > H - NOTICE_H && Whole.height() <= H {
					assert_ne!(Whole, L, "h {H} recs {Recs}: the notice must change the fit");
				}
			}
		}
		assert_eq!(page_room(720.0, false), 720.0);
		assert_eq!(page_room(720.0, true), 720.0 - NOTICE_H);
		assert_eq!(page_room(10.0, true), 0.0);
		let Whole = home_layout(680.0, 30, 6);
		assert_eq!(Whole.height(), 667.0);
		let WithNotice = home_layout(page_room(680.0, true), 30, 6);
		assert!(WithNotice.height() + NOTICE_H <= 680.0, "{WithNotice:?}");
		assert!(WithNotice.height() < Whole.height());
		assert_eq!(home_layout(page_room(720.0, true), 30, 6), home_layout(720.0, 30, 6));

	}

	#[test]
	fn a_panel_a_little_too_wide_narrows_its_tiles_and_keeps_its_columns() {
		for P in SIZE_CHOICES {
			let D = dims(P);
			assert_eq!(narrowed(D, D.w), D, "{P} %: it fits");
			assert_eq!(narrowed(D, f32::NAN), D);
			let N = narrowed(D, D.w - 20.0);
			assert!(N.w <= D.w - 20.0 && N.cell < D.cell && N.cell >= MIN_CELL_W, "{P} %: {N:?}");
			assert_eq!((N.cols, N.max_h, N.extra_rows), (D.cols, D.max_h, D.extra_rows));
			assert_eq!(N.w, N.cols as f32 * N.cell + 2.0 * SIDE_PAD);
			let Floor = D.cols as f32 * MIN_CELL_W + 2.0 * SIDE_PAD;
			assert_eq!(narrowed(D, Floor).cell, MIN_CELL_W);
			assert_eq!(narrowed(D, Floor - 1.0), D, "{P} %: too narrow for it, so it keeps its size");
		}
	}

	#[test]
	fn the_panel_at_another_size_goes_by_whole_columns_and_shows_more_rows() {

		assert_eq!(dims(100), DIMS);
		assert_eq!(SIZE_CHOICES.map(|P| dims(P).cols), [4, 5, 6, 7, 8, 9]);
		for P in SIZE_CHOICES {
			let D = dims(P);
			assert!((D.w / PANEL_W * 100.0 - f32::from(P)).abs() < 1.0, "{P} %: {} wide", D.w);
			assert_eq!(D.max_h, (PANEL_MAX_H * f32::from(P) / 100.0).round());
		}
		assert_eq!(dims(0), dims(70));
		assert_eq!(dims(255), dims(145));
		assert_eq!(dims(120).cols, 7);
		for (H, Pins, Recs) in [(720.0, 0, 6), (720.0, 40, 0), (500.0, 13, 4), (300.0, 2, 6)] {
			assert_eq!(home_layout_in(DIMS, H, Pins, Recs), home_layout(H, Pins, Recs));
			assert_eq!(overview_layout_in(DIMS, H, Pins), overview_layout(H, Pins));
		}
		let D = dims(130);
		assert_eq!((D.cols, D.max_h, D.extra_rows), (8, 936.0, 2));
		let Few = home_layout_in(D, D.max_h, 10, 6);
		assert_eq!((Few.rows, Few.per_page, Few.rec_rows), (3, 24, 3));
		let Many = home_layout_in(D, D.max_h, 60, 6);
		assert_eq!((Many.rows, Many.per_page, Many.pages, Many.rec_rows), (5, 40, 2, 3));
		assert!(Many.height() <= D.max_h);
		let D = dims(70);
		let Small = home_layout_in(D, D.max_h, 10, 6);
		assert_eq!((Small.rows, Small.per_page, Small.pages, Small.rec_rows), (2, 8, 2, 1));
		assert!(Small.height() <= D.max_h);
		assert_eq!(step_home_in(8, Some(Spot::Pin(1)), Move::Down, 0, 24, 30, 0), Some(Spot::Pin(9)));
		assert_eq!(step_home_in(4, Some(Spot::Pin(5)), Move::Up, 0, 12, 30, 0), Some(Spot::Pin(1)));
		assert_eq!(panel_height_in(dims(130), 2000.0), 936.0);
		assert_eq!(panel_height_in(dims(130), 800.0), 800.0);

	}
}

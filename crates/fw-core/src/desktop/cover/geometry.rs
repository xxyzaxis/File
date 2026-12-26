use crate::desktop::geom::Rect;

pub const TRIMMED_EDGE: &str = "bottom";

pub const TRIMMED_ROWS: i32 = 1;

pub fn cover_rect(Monitor: Rect) -> Rect {

	if Monitor.height() <= TRIMMED_ROWS || Monitor.width() <= 0 {
		return Monitor;
	}
	Rect::new(Monitor.left, Monitor.top, Monitor.right, Monitor.bottom - TRIMMED_ROWS)

}

pub fn outer_correction(Got: Rect, Limit: Rect) -> Option<Rect> {

	let Inside = Got.left >= Limit.left && Got.top >= Limit.top && Got.right <= Limit.right && Got.bottom <= Limit.bottom;
	if Inside || Limit.is_empty() { None } else { Some(Limit) }

}

pub const SWP_NOSIZE: u32 = 0x0001;
pub const SWP_NOMOVE: u32 = 0x0002;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pos {
	pub x: i32,
	pub y: i32,
	pub cx: i32,
	pub cy: i32,
	pub flags: u32,
}

pub fn pinned(Asked: Pos, Want: Option<Rect>) -> Pos {

	let Some(W) = Want.filter(|W| !W.is_empty()) else { return Asked };
	Pos { x: W.left, y: W.top, cx: W.width(), cy: W.height(), flags: Asked.flags & !(SWP_NOSIZE | SWP_NOMOVE) }

}

pub fn was_overruled(Asked: Pos, Kept: Pos) -> bool {
	(Asked.flags & SWP_NOMOVE == 0 && (Asked.x, Asked.y) != (Kept.x, Kept.y)) || (Asked.flags & SWP_NOSIZE == 0 && (Asked.cx, Asked.cy) != (Kept.cx, Kept.cy))
}

pub fn client_is_whole(Want: Rect, ClientW: i32, ClientH: i32) -> bool {
	(ClientW, ClientH) == (Want.width(), Want.height())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MinMax {
	pub max_size: (i32, i32),
	pub max_pos: (i32, i32),
	pub min_track: (i32, i32),
	pub max_track: (i32, i32),
}

pub fn min_max(Want: Rect, Monitor: Rect) -> MinMax {

	let Size = (Want.width().max(1), Want.height().max(1));
	MinMax { max_size: Size, max_pos: (Want.left - Monitor.left, Want.top - Monitor.top), min_track: Size, max_track: Size }

}

pub fn refused_command(Cmd: usize) -> bool {
	matches!(Cmd & 0xFFF0, 0xF000usize | 0xF010usize | 0xF020usize | 0xF030usize)
}

pub fn covers_monitor(Window: Rect, Monitor: Rect) -> bool {
	!Monitor.is_empty() && Window.left <= Monitor.left && Window.top <= Monitor.top && Window.right >= Monitor.right && Window.bottom >= Monitor.bottom
}

#[cfg(test)]
mod tests {
	use super::*;

	const PRIMARY: Rect = Rect::new(0, 0, 2560, 1440);
	const PORTRAIT: Rect = Rect::new(2560, -618, 4000, 1942);

	#[test]
	fn the_window_is_the_monitor_less_its_bottom_row() {

		assert_eq!(cover_rect(PRIMARY), Rect::new(0, 0, 2560, 1439));
		assert_eq!(cover_rect(PORTRAIT), Rect::new(2560, -618, 4000, 1941));
		assert_eq!(TRIMMED_EDGE, "bottom");

	}

	#[test]
	fn so_no_full_screen_test_takes_it_for_a_full_screen_window() {
		for M in [PRIMARY, PORTRAIT, Rect::new(-1440, -560, 0, 2000)] {
			assert!(!covers_monitor(cover_rect(M), M), "{M:?}");
			assert!(covers_monitor(M, M));
		}
	}

	#[test]
	fn it_stays_inside_its_own_monitor() {

		let W = cover_rect(PORTRAIT);
		assert_eq!((W.left, W.top, W.right), (PORTRAIT.left, PORTRAIT.top, PORTRAIT.right));
		assert!(W.intersect(&PRIMARY).is_empty(), "it does not reach into the monitor next to it");
		assert_eq!(W.width(), PORTRAIT.width());
		assert_eq!(W.height(), PORTRAIT.height() - TRIMMED_ROWS);

	}

	#[test]
	fn a_monitor_with_no_row_to_spare_is_left_alone() {

		assert_eq!(cover_rect(Rect::default()), Rect::default());
		assert_eq!(cover_rect(Rect::new(0, 0, 100, 1)), Rect::new(0, 0, 100, 1));
		assert_eq!(cover_rect(Rect::new(0, 0, 0, 100)), Rect::new(0, 0, 0, 100));
		assert!(!covers_monitor(Rect::new(0, 0, 10, 10), Rect::default()), "an empty monitor is covered by nothing");

	}

	#[test]
	fn a_placed_window_that_came_out_too_big_is_set_to_the_cover_rectangle() {

		let Want = cover_rect(PRIMARY);
		assert_eq!(outer_correction(Want, Want), None, "as asked: nothing to do");
		let Framed = Rect::new(Want.left - 8, Want.top, Want.right + 8, Want.bottom + 8);
		assert_eq!(outer_correction(Framed, Want), Some(Want));
		assert_eq!(outer_correction(PRIMARY, Want), Some(Want));
		assert!(!covers_monitor(outer_correction(Framed, Want).unwrap(), PRIMARY));
		assert_eq!(outer_correction(Rect::new(0, 0, 2559, 1438), Want), None);
		assert_eq!(outer_correction(Framed, Rect::default()), None, "no monitor, nothing to correct to");

	}

	#[test]
	fn a_window_a_few_pixels_bigger_than_the_monitor_still_counts_as_covering() {

		assert!(covers_monitor(Rect::new(-1, -1, 2561, 1441), PRIMARY));
		assert!(!covers_monitor(Rect::new(0, 0, 2560, 1439), PRIMARY));

	}

	#[test]
	fn a_cover_window_refuses_every_rectangle_but_its_own() {

		let Want = cover_rect(PRIMARY);
		let At = |X, Y, Cx, Cy, Flags| Pos { x: X, y: Y, cx: Cx, cy: Cy, flags: Flags };
		let Kept = pinned(At(-8, -4, 2576, 1447, 0), Some(Want));
		assert_eq!((Kept.x, Kept.y, Kept.cx, Kept.cy), (0, 0, 2560, 1439));
		assert!(was_overruled(At(-8, -4, 2576, 1447, 0), Kept));
		let Z = pinned(At(0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE), Some(Want));
		assert_eq!((Z.x, Z.y, Z.cx, Z.cy, Z.flags), (0, 0, 2560, 1439, 0));
		assert!(!was_overruled(At(0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE), Z), "a z-order call asked for no rectangle, so nothing was overruled");
		let Same = pinned(At(0, 0, 2560, 1439, 0x10), Some(Want));
		assert!(!was_overruled(At(0, 0, 2560, 1439, 0x10), Same));
		assert_eq!(Same.flags, 0x10, "other flags (no activate ...) stay");
		assert_eq!(pinned(At(5, 5, 5, 5, 0x10 | SWP_NOSIZE), Some(Want)).flags, 0x10);
		assert_eq!(pinned(At(1, 2, 3, 4, 0), None), At(1, 2, 3, 4, 0));
		assert_eq!(pinned(At(1, 2, 3, 4, 0), Some(Rect::default())), At(1, 2, 3, 4, 0));
		let P = cover_rect(PORTRAIT);
		let K = pinned(At(0, 0, 1, 1, 0), Some(P));
		assert_eq!((K.x, K.y, K.cx, K.cy), (2560, -618, 1440, 2559));

	}

	#[test]
	fn a_client_area_short_of_the_cover_rectangle_is_noticed() {

		let Want = cover_rect(PRIMARY);
		assert!(client_is_whole(Want, 2560, 1439));
		assert!(!client_is_whole(Want, 2544, 1431));
		assert!(!client_is_whole(Want, 2560, 1431));

	}

	#[test]
	fn maximizing_gives_the_cover_rectangle_and_nothing_larger() {

		let Want = cover_rect(PRIMARY);
		let M = min_max(Want, PRIMARY);
		assert_eq!((M.max_size, M.max_pos, M.min_track, M.max_track), ((2560, 1439), (0, 0), (2560, 1439), (2560, 1439)));
		assert!(M.max_size.1 < PRIMARY.height(), "never the whole monitor: that is a full-screen window to the dock");
		let M = min_max(cover_rect(PORTRAIT), PORTRAIT);
		assert_eq!((M.max_pos, M.max_size), ((0, 0), (1440, 2559)));
		assert_eq!(min_max(Rect::default(), Rect::default()).max_size, (1, 1));

	}

	#[test]
	fn the_system_commands_that_would_resize_move_or_minimize_the_desktop_are_refused() {

		for (Cmd, Name) in [(0xF000, "size"), (0xF010, "move"), (0xF020, "minimize"), (0xF030, "maximize")] {
			assert!(refused_command(Cmd), "{Name}");
			assert!(refused_command(Cmd | 0x2), "{Name}: the low four bits carry the mouse side");
		}
		for Cmd in [0xF120usize, 0xF060, 0xF100, 0xF130, 0xF140, 0xF170] {
			assert!(!refused_command(Cmd), "{Cmd:#x}");
		}

	}
}

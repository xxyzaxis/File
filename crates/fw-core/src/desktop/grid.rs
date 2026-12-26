use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::geom::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum IconSize {
	Small,
	Medium,
	Large,
}

impl IconSize {
	pub const ALL: [IconSize; 3] = [IconSize::Small, IconSize::Medium, IconSize::Large];

	pub const fn px(self) -> u32 {
		match self {
			IconSize::Small => 32,
			IconSize::Medium => 48,
			IconSize::Large => 96,
		}
	}
	pub fn from_px(Px: u32) -> IconSize {
		IconSize::ALL.into_iter().min_by_key(|S| ((S.px() as i64 - Px as i64).abs(), u32::MAX - S.px())).unwrap_or(IconSize::Medium)
	}
	pub fn larger(self) -> IconSize {
		match self {
			IconSize::Small => IconSize::Medium,
			_ => IconSize::Large,
		}
	}
	pub fn smaller(self) -> IconSize {
		match self {
			IconSize::Large => IconSize::Medium,
			_ => IconSize::Small,
		}
	}
	pub const fn pitch(self) -> u32 {

		let P = self.px() + 27;
		if P < 64 { 64 } else { P }

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spacing {
	pub icon: u32,
	pub x: u32,
	pub y: u32,
}

impl Spacing {
	pub const WINDOWS_11: Spacing = Spacing { icon: 48, x: 75, y: 99 };

	pub fn from_view(Spacing: (i32, i32), IconPx: i32, ScalePercent: u32) -> Option<Spacing> {

		let Pct = ScalePercent.max(50) as i64;
		let At100 = |V: i32| (V as i64 * 100 + Pct / 2).div_euclid(Pct);
		let (Icon, X, Y) = (IconPx as i64, At100(Spacing.0), At100(Spacing.1));
		let Fits = |V: i64| V >= Icon && V <= Icon + 200;
		((16..=256).contains(&Icon) && Fits(X) && Fits(Y)).then_some(Spacing { icon: Icon as u32, x: X as u32, y: Y as u32 })

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Room {
	Narrow,
	#[default]
	Normal,
	Wide,
	ExtraWide,
}

impl Room {
	pub const ALL: [Room; 4] = [Room::Narrow, Room::Normal, Room::Wide, Room::ExtraWide];

	pub(super) fn is_normal(&self) -> bool {
		*self == Room::Normal
	}

	const fn extra(self) -> (i32, i32) {
		match self {
			Room::Narrow => (-11, -9),
			Room::Normal => (0, 0),
			Room::Wide => (25, 20),
			Room::ExtraWide => (50, 40),
		}
	}

	pub fn of(self, Spacing: Option<Spacing>) -> Option<Spacing> {

		if self == Room::Normal {
			return Spacing;
		}
		let medium = IconSize::Medium;
		let Sp = Spacing.unwrap_or(Spacing { icon: medium.px(), x: medium.pitch(), y: medium.pitch() });
		let (X, Y) = self.extra();
		Some(Spacing { icon: Sp.icon, x: Sp.x.saturating_add_signed(X), y: Sp.y.saturating_add_signed(Y) })

	}
}

pub fn scaled(V: u32, Pct: u32) -> u32 {
	((V as u64 * Pct as u64 * 2 + 100) / 200) as u32
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridMetrics {
	pub icon_px: u32,
	pub pitch_x: u32,
	pub pitch_y: u32,
}

impl GridMetrics {
	pub fn icon_inset_x(&self) -> u32 {
		self.pitch_x.saturating_sub(self.icon_px) / 2
	}
}

pub fn metrics(Size: IconSize, ScalePercent: u32) -> GridMetrics {

	let Pct = ScalePercent.max(50);
	GridMetrics { icon_px: scaled(Size.px(), Pct), pitch_x: scaled(Size.pitch(), Pct), pitch_y: scaled(Size.pitch(), Pct) }

}

pub fn metrics_spaced(Size: IconSize, ScalePercent: u32, Spacing: Option<Spacing>) -> GridMetrics {

	let Some(Sp) = Spacing else { return metrics(Size, ScalePercent) };
	let Pct = ScalePercent.max(50);
	let Across = (Size.px() + Sp.x.saturating_sub(Sp.icon)).max(64);
	let Down = (Size.px() + Sp.y.saturating_sub(Sp.icon)).max(64);
	GridMetrics { icon_px: scaled(Size.px(), Pct), pitch_x: scaled(Across, Pct), pitch_y: scaled(Down, Pct) }

}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Cell {
	pub col: u32,
	pub row: u32,
}

impl Cell {
	pub const fn new(Col: u32, Row: u32) -> Self {
		Cell { col: Col, row: Row }
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
	pub origin: (i32, i32),
	pub metrics: GridMetrics,
	pub cols: u32,
	pub rows: u32,
	work_size: (u32, u32),
	extra_x: u32,
}

impl Grid {
	pub fn new(Work: Rect, Metrics: GridMetrics) -> Grid {

		let (W, H) = (Work.width().max(0) as u32, Work.height().max(0) as u32);
		let Cols = W.checked_div(Metrics.pitch_x).unwrap_or(0);
		let mut Rows = H.checked_div(Metrics.pitch_y).unwrap_or(0);
		if Metrics.pitch_y > 0 && Cols > 0 {
			let Rem = H % Metrics.pitch_y;
			let MinRowH = (Metrics.pitch_y * 4 / 5).max(Metrics.icon_px);
			if Rem >= MinRowH {
				Rows += 1;
			}
		}
		let ExtraX = if Cols > 0 && Metrics.pitch_x > 0 { W - Cols * Metrics.pitch_x } else { 0 };
		Grid {
			origin: (Work.left, Work.top),
			metrics: Metrics,
			cols: Cols,
			rows: Rows,
			work_size: (W, H),
			extra_x: ExtraX,
		}

	}
	pub fn len(&self) -> usize {
		self.cols as usize * self.rows as usize
	}
	pub fn is_empty(&self) -> bool {
		self.len() == 0
	}
	pub fn contains(&self, C: Cell) -> bool {
		C.col < self.cols && C.row < self.rows
	}
	fn col_left(&self, Col: u32) -> i32 {

		let Spread = if self.cols > 0 { Col as u64 * self.extra_x as u64 / self.cols as u64 } else { 0 };
		self.origin.0 + Col as i32 * self.metrics.pitch_x as i32 + Spread as i32

	}
	fn col_width(&self, Col: u32) -> u32 {
		(self.col_left(Col + 1) - self.col_left(Col)) as u32
	}
	pub fn cell_rect(&self, C: Cell) -> Rect {

		let Py = self.metrics.pitch_y as i32;
		Rect::from_size(self.col_left(C.col), self.origin.1 + C.row as i32 * Py, self.col_width(C.col), Py as u32)

	}
	fn index(&self, C: Cell) -> usize {
		C.col as usize * self.rows as usize + C.row as usize
	}
	fn at_index(&self, I: usize) -> Cell {
		Cell { col: (I / self.rows as usize) as u32, row: (I % self.rows as usize) as u32 }
	}
	pub fn first_free(&self, Occupied: &HashSet<Cell>) -> Option<Cell> {
		(0..self.len()).map(|I| self.at_index(I)).find(|C| !Occupied.contains(C))
	}
	pub fn next_free_after(&self, From: Cell, Occupied: &HashSet<Cell>) -> Option<Cell> {

		let N = self.len();
		if N == 0 {
			return None;
		}
		let Start = if self.contains(From) { self.index(From) } else { N - 1 };
		(1..=N).map(|K| self.at_index((Start + K) % N)).find(|C| !Occupied.contains(C))

	}
	pub fn nearest_free(&self, Target: Cell, Occupied: &HashSet<Cell>) -> Option<Cell> {

		let D = |C: Cell| {
			let (Dc, Dr) = (C.col as i64 - Target.col as i64, C.row as i64 - Target.row as i64);
			(Dc * self.metrics.pitch_x as i64).pow(2) + (Dr * self.metrics.pitch_y as i64).pow(2)
		};
		(0..self.len()).map(|I| self.at_index(I)).filter(|C| !Occupied.contains(C)).min_by_key(|C| (D(*C), *C))

	}
	pub fn snap(&self, X: i32, Y: i32, AlignToGrid: bool) -> Option<(Cell, i32, i32)> {

		if self.is_empty() {
			return None;
		}
		let Py = self.metrics.pitch_y as i32;
		let (Rx, Ry) = (X - self.origin.0, Y - self.origin.1);
		let Cx = if AlignToGrid {
			(0..self.cols).min_by_key(|&C| (X - self.col_left(C)).abs()).unwrap_or(0) as i32
		} else if Rx < 0 {
			-1
		} else {
			(0..self.cols).find(|&C| X < self.col_left(C) + self.col_width(C) as i32).unwrap_or(self.cols - 1) as i32
		};
		let Cy = if AlignToGrid { (Ry + Py / 2).div_euclid(Py) } else { Ry.div_euclid(Py) };
		let Col = Cx.clamp(0, self.cols as i32 - 1);
		let Row = Cy.clamp(0, self.rows as i32 - 1);
		let InWork = Rx >= 0 && Ry >= 0 && Rx < self.work_size.0 as i32 && Ry < self.work_size.1 as i32;
		let (Dx, Dy) = if AlignToGrid || !InWork { (0, 0) } else { (X - self.col_left(Col as u32), Ry - Row * Py) };
		Some((Cell { col: Col as u32, row: Row as u32 }, Dx, Dy))

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_grid_of_a_spacing_keeps_the_room_around_the_icon() {

		let W = Some(Spacing::WINDOWS_11);
		let M = metrics_spaced(IconSize::Medium, 100, W);
		assert_eq!((M.icon_px, M.pitch_x, M.pitch_y), (48, 75, 99));
		let S = metrics_spaced(IconSize::Small, 100, W);
		assert_eq!((S.icon_px, S.pitch_x, S.pitch_y), (32, 64, 83));
		let L = metrics_spaced(IconSize::Large, 100, W);
		assert_eq!((L.icon_px, L.pitch_x, L.pitch_y), (96, 123, 147));
		let M150 = metrics_spaced(IconSize::Medium, 150, W);
		assert_eq!((M150.icon_px, M150.pitch_x, M150.pitch_y), (72, 113, 149));
		assert_eq!(metrics_spaced(IconSize::Medium, 100, None), metrics(IconSize::Medium, 100));
		let Wide = Spacing::from_view((100, 120), 48, 100).unwrap();
		let Mw = metrics_spaced(IconSize::Medium, 100, Some(Wide));
		assert_eq!((Mw.pitch_x, Mw.pitch_y), (100, 120));

	}

	#[test]
	fn a_views_numbers_become_a_spacing_at_100_percent_or_are_refused() {

		assert_eq!(Spacing::from_view((75, 99), 48, 100), Some(Spacing::WINDOWS_11));
		assert_eq!(Spacing::from_view((113, 149), 48, 150), Some(Spacing { icon: 48, x: 75, y: 99 }));
		assert_eq!(Spacing::from_view((115, 147), 48, 150), Some(Spacing { icon: 48, x: 77, y: 98 }));
		assert_eq!(Spacing::from_view((75, 99), 0, 100), None);
		assert_eq!(Spacing::from_view((40, 99), 48, 100), None);
		assert_eq!(Spacing::from_view((75, 400), 48, 100), None);
		assert_eq!(Spacing::from_view((-75, -99), 48, 100), None);
		assert_eq!(Spacing::from_view((75, 99), 1000, 100), None);

	}

	#[test]
	fn icon_size_steps() {

		assert_eq!(IconSize::ALL.map(|s| s.px()), [32, 48, 96]);
		assert_eq!(IconSize::from_px(48), IconSize::Medium);
		assert_eq!(IconSize::from_px(40), IconSize::Medium);
		assert_eq!(IconSize::from_px(33), IconSize::Small);
		assert_eq!(IconSize::from_px(256), IconSize::Large);
		assert_eq!(IconSize::from_px(0), IconSize::Small);
		assert_eq!(IconSize::Small.larger(), IconSize::Medium);
		assert_eq!(IconSize::Large.larger(), IconSize::Large);
		assert_eq!(IconSize::Large.smaller(), IconSize::Medium);
		assert_eq!(IconSize::Small.smaller(), IconSize::Small);

	}

	#[test]
	fn metrics_at_every_scale() {

		let M = |S, P| {
			let G = metrics(S, P);
			(G.icon_px, G.pitch_x, G.pitch_y)
		};
		assert_eq!(M(IconSize::Medium, 100), (48, 75, 75));
		assert_eq!(M(IconSize::Medium, 125), (60, 94, 94));
		assert_eq!(M(IconSize::Medium, 150), (72, 113, 113));
		assert_eq!(M(IconSize::Medium, 200), (96, 150, 150));
		assert_eq!(M(IconSize::Small, 100), (32, 64, 64));
		assert_eq!(M(IconSize::Small, 125), (40, 80, 80));
		assert_eq!(M(IconSize::Small, 150), (48, 96, 96));
		assert_eq!(M(IconSize::Small, 200), (64, 128, 128));
		assert_eq!(M(IconSize::Large, 100), (96, 123, 123));
		assert_eq!(M(IconSize::Large, 125), (120, 154, 154));
		assert_eq!(M(IconSize::Large, 150), (144, 185, 185));
		assert_eq!(M(IconSize::Large, 200), (192, 246, 246));
		assert_eq!(metrics(IconSize::Medium, 100).icon_inset_x(), 13);

	}

	#[test]
	fn the_chosen_room_widens_or_narrows_the_grid() {

		let Steps = |Size, Base, Room: Room| {
			let G = metrics_spaced(Size, 100, Room.of(Base));
			(G.pitch_x, G.pitch_y)
		};
		let Win = Some(Spacing::WINDOWS_11);
		assert_eq!(Room::ALL.map(|r| Steps(IconSize::Medium, Win, r)), [(64, 90), (75, 99), (100, 119), (125, 139)]);
		assert_eq!(Room::ALL.map(|r| Steps(IconSize::Large, Win, r)), [(112, 138), (123, 147), (148, 167), (173, 187)]);
		assert_eq!(Room::ALL.map(|r| Steps(IconSize::Small, Win, r)), [(64, 74), (64, 83), (84, 103), (109, 123)]);
		assert!(Room::ALL.iter().all(|r| metrics_spaced(IconSize::Medium, 150, r.of(Win)).icon_px == 72));
		let Changed = Some(Spacing { icon: 48, x: 110, y: 130 });
		assert_eq!((Room::Normal.of(Changed), Room::Normal.of(None)), (Changed, None));
		assert_eq!(Steps(IconSize::Medium, Changed, Room::Wide), (135, 150));
		assert_eq!(Steps(IconSize::Medium, None, Room::Wide), (100, 95));
		assert_eq!(Steps(IconSize::Large, Some(Spacing { icon: 48, x: 50, y: 50 }), Room::Narrow), (96, 96));

	}

	#[test]
	fn a_grid_fits_whole_cells_into_the_work_area() {

		let Work = Rect::new(0, 0, 1920, 1080);
		let Dims = |P| {
			let G = Grid::new(Work, metrics(IconSize::Medium, P));
			(G.cols, G.rows)
		};
		assert_eq!(Dims(100), (25, 14));
		assert_eq!(Dims(125), (20, 11));
		assert_eq!(Dims(150), (16, 9));
		assert_eq!(Dims(200), (12, 7));
		let G = Grid::new(Rect::new(0, 0, 1920, 980), metrics(IconSize::Medium, 100));
		assert_eq!((G.cols, G.rows), (25, 13));
		let G = Grid::new(Rect::new(60, 0, 1920, 1080), metrics(IconSize::Medium, 100));
		assert_eq!(G.origin, (60, 0));
		assert_eq!(G.cell_rect(Cell::new(1, 2)), Rect::new(137, 150, 215, 225));
		let G = Grid::new(Rect::new(0, 0, 50, 50), metrics(IconSize::Medium, 100));
		assert!(G.is_empty() && G.first_free(&HashSet::new()).is_none() && G.snap(0, 0, true).is_none());
		assert!(Grid::new(Rect::default(), metrics(IconSize::Medium, 100)).is_empty());

	}

	fn grid() -> Grid {
		Grid::new(Rect::new(0, 0, 225, 150), metrics(IconSize::Medium, 100))
	}

	#[test]
	fn the_order_is_down_the_column_then_to_the_right() {

		let G = grid();
		let mut Occ = HashSet::new();
		let mut Got = Vec::new();
		while let Some(C) = G.first_free(&Occ) {
			Got.push((C.col, C.row));
			Occ.insert(C);
		}
		assert_eq!(Got, [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (2, 1)]);
		let mut Cells = vec![Cell::new(1, 0), Cell::new(0, 1), Cell::new(0, 0)];
		Cells.sort();
		assert_eq!(Cells, [Cell::new(0, 0), Cell::new(0, 1), Cell::new(1, 0)]);

	}

	#[test]
	fn free_cell_searches() {

		let G = grid();
		let Occ: HashSet<Cell> = [Cell::new(0, 0), Cell::new(1, 0)].into_iter().collect();
		assert_eq!(G.first_free(&Occ), Some(Cell::new(0, 1)));
		assert_eq!(G.next_free_after(Cell::new(1, 0), &Occ), Some(Cell::new(1, 1)));
		assert_eq!(G.next_free_after(Cell::new(2, 1), &Occ), Some(Cell::new(0, 1)));
		assert_eq!(G.next_free_after(Cell::new(9, 9), &Occ), Some(Cell::new(0, 1)));
		let Full: HashSet<Cell> = (0..3).flat_map(|C| (0..2).map(move |R| Cell::new(C, R))).collect();
		assert_eq!((G.first_free(&Full), G.next_free_after(Cell::new(0, 0), &Full), G.nearest_free(Cell::new(0, 0), &Full)), (None, None, None));
		let Occ2: HashSet<Cell> = [Cell::new(0, 0), Cell::new(1, 0)].into_iter().collect();
		assert_eq!(G.nearest_free(Cell::new(1, 0), &Occ2), Some(Cell::new(1, 1)));
		assert_eq!(G.nearest_free(Cell::new(0, 0), &Occ2), Some(Cell::new(0, 1)));

	}

	#[test]
	fn snapping_a_dropped_icon() {

		let G = grid();
		assert_eq!(G.snap(80, 10, true), Some((Cell::new(1, 0), 0, 0)));
		assert_eq!(G.snap(36, 36, true), Some((Cell::new(0, 0), 0, 0)));
		assert_eq!(G.snap(38, 38, true), Some((Cell::new(1, 1), 0, 0)));
		assert_eq!(G.snap(80, 10, false), Some((Cell::new(1, 0), 5, 10)));
		assert_eq!(G.snap(-500, -500, false), Some((Cell::new(0, 0), 0, 0)));
		assert_eq!(G.snap(5000, 5000, true), Some((Cell::new(2, 1), 0, 0)));
		assert_eq!(G.snap(5000, 10, false), Some((Cell::new(2, 0), 0, 0)));

	}

	#[test]
	fn the_leftover_strip_is_spread_over_the_columns() {

		let M = metrics_spaced(IconSize::Medium, 125, Some(Spacing { icon: 42, x: 76, y: 105 }));
		assert_eq!(M.pitch_x, 103);
		let G = Grid::new(Rect::new(0, 0, 1920, 1150), M);
		assert_eq!(G.cols, 18);
		assert_eq!(G.cell_rect(Cell::new(0, 0)).left, 0);
		assert_eq!(G.cell_rect(Cell::new(1, 0)).left, 106);
		let Last = G.cell_rect(Cell::new(17, 0));
		assert_eq!((Last.left, Last.right), (1813, 1920));
		assert_eq!(G.snap(1813, 0, true), Some((Cell::new(17, 0), 0, 0)));
		assert_eq!(G.snap(1900, 0, false), Some((Cell::new(17, 0), 87, 0)));
		assert_eq!(G.snap(106, 0, false), Some((Cell::new(1, 0), 0, 0)));

	}

	#[test]
	fn bottom_row_uses_leftover_work_area_that_fits_a_tile_and_free_drag_reaches_bottom() {

		let M = metrics_spaced(IconSize::Small, 100, Some(Spacing { icon: 46, x: 76, y: 88 }));
		assert_eq!(M.pitch_y, 74);
		let G = Grid::new(Rect::new(0, 0, 1920, 1027), M);
		assert_eq!(G.rows, 14, "leftover 65 px fits a 1-line small icon tile above the dock");

		let GFree = Grid::new(Rect::new(0, 0, 225, 175), metrics(IconSize::Medium, 100));
		assert_eq!(GFree.rows, 2);
		assert_eq!(GFree.snap(10, 160, false), Some((Cell::new(0, 1), 10, 85)));

	}
}

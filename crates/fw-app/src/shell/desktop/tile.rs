use fw_core::desktop::geom::Rect;
use fw_core::desktop::grid::{GridMetrics, scaled};

use super::label::NORMAL_LINES;

pub(super) struct TileBounds {
	pub rect: Rect,
	pub hit: Rect,
	pub icon_y: u32,
	pub label_y: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileLayout {
	pub margin: u32,
	pub tile_w: u32,
	pub icon: u32,
	pub top: u32,
	pub gap: u32,
	pub pad: u32,
	pub text_pad: u32,
	pub font: u32,
	pub line_h: u32,
	pub pitch_y: u32,
}

impl TileLayout {
	pub fn new(M: GridMetrics, ScalePercent: u32) -> TileLayout {

		let s = |V: u32| scaled(V, ScalePercent.max(50));
		let Margin = s(1);
		let Font = s(12);
		TileLayout {
			margin: Margin,
			tile_w: M.pitch_x.saturating_sub(2 * Margin),
			icon: M.icon_px,
			top: s(5),
			gap: s(3),
			pad: s(2),
			text_pad: s(1),
			font: Font,
			line_h: (Font * 6).div_ceil(5),
			pitch_y: M.pitch_y,
		}

	}

	pub fn icon_at(&self) -> (u32, u32) {
		(self.tile_w.saturating_sub(self.icon) / 2, self.top)
	}

	pub fn label_top(&self) -> u32 {
		self.top + self.icon + self.gap
	}

	pub fn text_w(&self) -> u32 {
		self.tile_w.saturating_sub(2 * self.text_pad)
	}

	pub fn height(&self, Lines: usize) -> u32 {
		self.top + self.icon + if Lines == 0 { self.pad } else { self.gap + Lines as u32 * self.line_h + self.pad }
	}

	pub fn rect(&self, CellLeft: i32, CellTop: i32, Lines: usize) -> Rect {
		Rect::from_size(CellLeft + self.margin as i32, CellTop + self.margin as i32, self.tile_w, self.height(Lines))
	}

	pub(super) fn bounds(&self, Cell: Rect, Lines: usize, Work: Rect) -> TileBounds {

		let rect = self.rect(Cell.left, Cell.top, Lines);
		let Rise = self.gap + self.line_h * Lines as u32;
		if Lines > NORMAL_LINES && rect.bottom > Work.bottom && rect.top - Rise as i32 >= Work.top {
			let Above = rect.offset(0, -(Rise as i32));
			return TileBounds { rect: Above, hit: Above, icon_y: self.top + Rise, label_y: self.top };
		}
		TileBounds { rect, hit: self.hit_for(Cell.left, Cell.top, Lines), icon_y: self.top, label_y: self.label_top() }

	}

	pub fn hit(&self, CellLeft: i32, CellTop: i32) -> Rect {
		self.hit_for(CellLeft, CellTop, NORMAL_LINES)
	}

	pub fn hit_for(&self, CellLeft: i32, CellTop: i32, Lines: usize) -> Rect {

		let mut R = self.rect(CellLeft, CellTop, Lines);
		let Limit = CellTop + self.pitch_y as i32 + self.margin as i32;
		if Lines <= NORMAL_LINES && self.pitch_y > 0 && R.bottom > Limit {
			R.bottom = Limit;
		}
		R

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_core::desktop::grid::{IconSize, metrics};

	#[test]
	fn the_medium_tile_at_100_percent() {

		let T = TileLayout::new(metrics(IconSize::Medium, 100), 100);
		assert_eq!((T.margin, T.tile_w, T.icon, T.top, T.gap, T.pad, T.text_pad, T.font, T.line_h), (1, 73, 48, 5, 3, 2, 1, 12, 15));
		assert_eq!(T.icon_at(), (12, 5), "the picture is centred in the tile, 6 pixels under the cell's top with the margin");
		assert_eq!(T.label_top(), 5 + 48 + 3);
		assert_eq!(T.text_w(), 71, "as wide as Explorer's labels in the 75 pixel cell");
		assert_eq!(T.height(1), 5 + 48 + 3 + 15 + 2);
		assert_eq!(T.height(2), 5 + 48 + 3 + 30 + 2);
		assert_eq!(T.height(0), 5 + 48 + 2);
		assert_eq!(T.rect(75, 150, 2), Rect::from_size(76, 151, 73, 88));

	}

	#[test]
	fn the_tile_scales_with_the_display() {

		let T150 = TileLayout::new(metrics(IconSize::Medium, 150), 150);
		assert_eq!((T150.icon, T150.margin, T150.font), (72, 2, 18));
		assert_eq!(T150.tile_w, 113 - 4);
		assert_eq!(T150.line_h, 22);
		let T200 = TileLayout::new(metrics(IconSize::Small, 200), 200);
		assert_eq!((T200.icon, T200.tile_w), (64, 128 - 4));

	}

	#[test]
	fn the_picture_never_leaves_the_tile_sideways_and_nothing_underflows() {

		for Size in IconSize::ALL {
			for Pct in [100, 125, 150, 175, 200, 250] {
				let T = TileLayout::new(metrics(Size, Pct), Pct);
				let (X, _) = T.icon_at();
				assert!(X + T.icon <= T.tile_w, "{Size:?} {Pct}");
				assert!(T.text_w() > 0);
			}
		}
		let Z = TileLayout::new(GridMetrics { icon_px: 0, pitch_x: 0, pitch_y: 0 }, 0);
		assert_eq!((Z.tile_w, Z.text_w()), (0, 0));

	}

	#[test]
	fn the_hit_rectangle_is_the_tile_cut_where_the_next_row_begins() {

		let T = TileLayout::new(metrics(IconSize::Medium, 100), 100);
		assert_eq!(T.hit(0, 0), Rect::from_size(1, 1, 73, 75));
		let W = TileLayout::new(fw_core::desktop::grid::metrics_spaced(IconSize::Medium, 100, Some(fw_core::desktop::grid::Spacing::WINDOWS_11)), 100);
		assert_eq!(W.hit(0, 0), W.rect(0, 0, 2));
		assert_eq!(T.hit_for(0, 0, 1), T.rect(0, 0, 1), "a one-line label's tile (73 tall from y = 1) fits in its cell: no cut");
		assert!(T.hit(0, 0).height() > T.hit_for(0, 0, 1).height());

	}

	#[test]
	fn the_expanded_name_takes_clicks_over_the_next_row_and_stays_clear_of_the_taskbar() {
		for Scale in [100, 125, 150] {
			let T = TileLayout::new(metrics(IconSize::Medium, Scale), Scale);
			let Cell = Rect::from_size(0, 700, T.tile_w, T.pitch_y);
			let Work = Rect::new(0, 0, 1920, 1080);
			let Normal = T.bounds(Cell, 2, Work);
			assert_eq!(Normal.hit, T.hit(Cell.left, Cell.top));
			let Below = T.bounds(Cell, 8, Work);
			let Above = T.bounds(Cell, 8, Rect { bottom: Normal.rect.bottom, ..Work });
			assert!(Below.label_y > Below.icon_y);
			assert!(Above.label_y < Above.icon_y);
			assert!(Above.rect.bottom <= Normal.rect.bottom);
			assert!(Above.hit.top < Normal.hit.top);
			assert!(Below.hit.bottom > Normal.hit.bottom);
			for B in [Above, Below] {
				assert_eq!(B.rect.top + B.icon_y as i32, Normal.rect.top + Normal.icon_y as i32);
				assert_eq!(B.rect.width(), Normal.rect.width());
				assert_eq!(B.rect, B.hit);
				let First = B.rect.top + B.label_y as i32;
				assert!(B.hit.contains(B.rect.left + 1, First));
				assert!(B.hit.contains(B.rect.left + 1, First + 8 * T.line_h as i32 - 1));
			}
		}
	}

	#[test]
	fn the_hit_rectangles_of_a_column_never_overlap_at_any_scale_or_size() {

		for Size in IconSize::ALL {
			for Pct in [100, 125, 150, 175, 200] {
				let M = metrics(Size, Pct);
				let T = TileLayout::new(M, Pct);
				for Lines in 0..=2 {
					let Upper = T.hit_for(0, 0, Lines);
					let Lower = T.hit_for(0, M.pitch_y as i32, 2);
					assert!(Upper.intersect(&Lower).is_empty(), "{Size:?} {Pct} {Lines}");
				}
			}
		}
		let Z = TileLayout::new(GridMetrics { icon_px: 0, pitch_x: 0, pitch_y: 0 }, 100);
		let _ = Z.hit_for(0, 0, 2);

	}
}

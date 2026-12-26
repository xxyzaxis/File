use super::geom::Rect;

pub fn black_in_row(Radius: i32, FromEdge: i32) -> i32 {

	if Radius <= 0 || FromEdge < 0 {
		return 0;
	}
	let R = f64::from(Radius);
	let Dy = R - (f64::from(FromEdge) + 0.5);
	if Dy <= 0.0 {
		return 0;
	}
	(R - (R * R - Dy * Dy).sqrt()).round() as i32

}

pub fn bottom_patches(Monitor: Rect, Radius: i32, Rows: i32) -> Vec<Rect> {

	let mut Out = Vec::new();
	for K in 0..Rows.max(0) {
		let W = black_in_row(Radius, K).min(Monitor.width() / 2);
		if W <= 0 || Monitor.height() <= K {
			continue;
		}
		let (Top, Bottom) = (Monitor.bottom - K - 1, Monitor.bottom - K);
		Out.push(Rect::new(Monitor.left, Top, Monitor.left + W, Bottom));
		Out.push(Rect::new(Monitor.right - W, Top, Monitor.right, Bottom));
	}
	Out

}

pub fn bottom_rows(Monitor: Rect, Rows: i32) -> Vec<Rect> {

	if Rows <= 0 || Monitor.width() <= 0 || Monitor.height() <= Rows {
		return Vec::new();
	}
	vec![Rect::new(Monitor.left, Monitor.bottom - Rows, Monitor.right, Monitor.bottom)]

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn with_no_desktop_under_it_the_whole_left_out_row_is_patched() {

		assert_eq!(bottom_rows(Rect::new(0, 0, 3840, 2160), 1), [Rect::new(0, 2159, 3840, 2160)]);
		assert_eq!(bottom_rows(Rect::new(-2160, -879, 0, 2961), 1), [Rect::new(-2160, 2960, 0, 2961)]);
		assert!(bottom_rows(Rect::new(0, 0, 100, 1), 1).is_empty(), "no row to spare: the cover is the whole monitor");
		assert!(bottom_rows(Rect::default(), 1).is_empty());
		assert!(bottom_rows(Rect::new(0, 0, 100, 100), 0).is_empty(), "no row left out, nothing to patch");

	}

	#[test]
	fn the_bottom_row_of_a_corner_is_black_for_most_of_the_radius() {

		assert_eq!(black_in_row(12, 0), 9);
		assert_eq!(black_in_row(8, 0), 5);
		assert_eq!(black_in_row(16, 0), 12);
		assert_eq!(black_in_row(24, 0), 19);
		assert_eq!(black_in_row(18, 0), 14);
		assert_eq!(black_in_row(0, 0), 0);
		assert_eq!(black_in_row(-4, 0), 0);
		assert_eq!(black_in_row(12, 12), 0);
		assert_eq!(black_in_row(12, 40), 0);
		assert_eq!(black_in_row(12, -1), 0);

	}

	#[test]
	fn the_corner_gets_narrower_row_by_row_away_from_the_edge() {

		let Widths: Vec<i32> = (0..12).map(|K| black_in_row(12, K)).collect();
		assert!(Widths.windows(2).all(|w| w[0] >= w[1]), "{Widths:?}");
		assert_eq!(Widths[11], 0, "the row at the arc's own height is whole");
		assert!(Widths[0] < 12, "never the whole radius: the arc ends on the edge");

	}

	#[test]
	fn the_patches_lie_in_the_rows_the_cover_window_leaves_out() {

		let Wide = Rect::new(0, 0, 2560, 1440);
		assert_eq!(bottom_patches(Wide, 12, 1), [Rect::new(0, 1439, 9, 1440), Rect::new(2551, 1439, 2560, 1440)]);
		let Tall = Rect::new(2560, -618, 4000, 1942);
		assert_eq!(bottom_patches(Tall, 12, 1), [Rect::new(2560, 1941, 2569, 1942), Rect::new(3991, 1941, 4000, 1942)]);
		let Two = bottom_patches(Wide, 12, 2);
		assert_eq!(Two.len(), 4);
		assert_eq!(Two[2], Rect::new(0, 1438, black_in_row(12, 1), 1439));
		assert!(Two[2].width() < Two[0].width());

	}

	#[test]
	fn square_corners_and_no_missing_row_need_no_patch() {

		let M = Rect::new(0, 0, 1920, 1080);
		assert!(bottom_patches(M, 0, 1).is_empty());
		assert!(bottom_patches(M, 12, 0).is_empty());
		assert!(bottom_patches(M, 12, -3).is_empty());
		assert!(bottom_patches(Rect::default(), 12, 1).is_empty(), "no monitor, nothing to patch");
		let Small = Rect::new(0, 0, 20, 20);
		let P = bottom_patches(Small, 500, 1);
		assert!(P.iter().all(|r| r.width() <= 10), "{P:?}");

	}
}

use crate::dock::layout::{Rect, px};

pub const CARD_W: f32 = 224.0;
pub const CARD_H: f32 = 176.0;
pub const INSET: f32 = 10.0;
pub const THUMB_H: f32 = 124.0;
pub const ROW_H: f32 = 24.0;
pub const GAP: f32 = 12.0;
pub const PAD: f32 = 24.0;
pub const MAX_WIDTH_SHARE: f32 = 0.92;
pub const MAX_HEIGHT_SHARE: f32 = 0.80;
pub const MIN_FACTOR: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
	pub window: Rect,
	pub cols: usize,
	pub rows: usize,
	pub visible: usize,
	pub factor: f32,
	pub scale: f32,
	card_w: i32,
	card_h: i32,
	gap: i32,
	pad: i32,
	inset: i32,
	thumb_h: i32,
	row_h: i32,
	last_row: usize,
}

fn columns_for(N: usize, AvailW: f32, CardW: f32) -> usize {

	let Fit = (((AvailW + GAP) / (CardW + GAP)).floor() as usize).clamp(1, N.max(1));
	let Rows = N.div_ceil(Fit).max(1);
	N.div_ceil(Rows).max(1)

}

pub fn plan(N: usize, Work: Rect, Scale: f32) -> Layout {

	let Scale = if Scale > 0.0 { Scale } else { 1.0 };
	let N = N.max(1);
	let (WorkW, WorkH) = (Work.width() as f32 / Scale, Work.height() as f32 / Scale);
	let (MaxW, MaxH) = (WorkW * MAX_WIDTH_SHARE, WorkH * MAX_HEIGHT_SHARE);
	let AvailW = MaxW - 2.0 * PAD;
	let mut Factor = 1.0f32;
	let (mut Cols, mut Rows);
	loop {
		let Cw = CARD_W * Factor;
		Cols = columns_for(N, AvailW, Cw);
		Rows = N.div_ceil(Cols);
		let Height = Rows as f32 * CARD_H * Factor + (Rows - 1) as f32 * GAP + 2.0 * PAD;
		let Width = Cols as f32 * Cw + (Cols - 1) as f32 * GAP + 2.0 * PAD;
		if (Height <= MaxH && Width <= MaxW) || Factor <= MIN_FACTOR + 1e-4 {
			break;
		}
		Factor = (Factor - 0.05f32).max(MIN_FACTOR);
	}
	let CardW = px(CARD_W * Factor, Scale);
	let CardH = px(CARD_H * Factor, Scale);
	let (Gap, Pad) = (px(GAP, Scale), px(PAD, Scale));
	let mut Visible = N;
	let HeightOf = |R: usize| R as f32 * CARD_H * Factor + (R.saturating_sub(1)) as f32 * GAP + 2.0 * PAD;
	if HeightOf(Rows) > MaxH {
		let mut R = Rows;
		while R > 1 && HeightOf(R) > MaxH {
			R -= 1;
		}
		Rows = R;
		Visible = (Rows * Cols).min(N);
	}
	let LastRow = Visible - (Rows - 1) * Cols;
	let W = Cols as i32 * CardW + (Cols as i32 - 1) * Gap + 2 * Pad;
	let H = Rows as i32 * CardH + (Rows as i32 - 1) * Gap + 2 * Pad;
	let Left = Work.left + (Work.width() - W) / 2;
	let Top = Work.top + (Work.height() - H) / 2;
	Layout {
		window: Rect::from_xywh(Left, Top, W, H),
		cols: Cols,
		rows: Rows,
		visible: Visible,
		factor: Factor,
		scale: Scale,
		card_w: CardW,
		card_h: CardH,
		gap: Gap,
		pad: Pad,
		inset: px(INSET * Factor, Scale),
		thumb_h: px(THUMB_H * Factor, Scale),
		row_h: px(ROW_H * Factor, Scale),
		last_row: LastRow,
	}

}

impl Layout {
	pub fn card(&self, I: usize) -> Rect {

		let (Row, Col) = (I / self.cols, I % self.cols);
		let InRow = if Row + 1 == self.rows { self.last_row } else { self.cols };
		let Shift = (self.cols - InRow) as i32 * (self.card_w + self.gap) / 2;
		let X = self.pad + Shift + Col as i32 * (self.card_w + self.gap);
		let Y = self.pad + Row as i32 * (self.card_h + self.gap);
		Rect::from_xywh(X, Y, self.card_w, self.card_h)

	}

	pub fn picture(&self, I: usize) -> Rect {

		let C = self.card(I);
		let Top = C.top + self.inset + self.row_h + px(6.0 * self.factor, self.scale);
		Rect::from_xywh(C.left + self.inset, Top, C.width() - 2 * self.inset, self.thumb_h)

	}

	pub fn label(&self, I: usize) -> Rect {

		let C = self.card(I);
		Rect::from_xywh(C.left + self.inset, C.top + self.inset, C.width() - 2 * self.inset, self.row_h)

	}

	pub fn small_icon(&self) -> i32 {
		px(20.0 * self.factor, self.scale)
	}

	pub fn large_icon(&self) -> i32 {
		px(64.0 * self.factor, self.scale)
	}

	pub fn card_at(&self, X: i32, Y: i32) -> Option<usize> {
		(0..self.visible).find(|&I| self.card(I).contains(X, Y))
	}

	pub fn window_logical(&self) -> (f32, f32) {
		(self.window.width() as f32 / self.scale, self.window.height() as f32 / self.scale)
	}
}

pub fn fit_picture(Src: (i32, i32), Boxr: Rect) -> Rect {

	if Src.0 <= 0 || Src.1 <= 0 {
		return Boxr;
	}
	let K = (Boxr.width() as f32 / Src.0 as f32).min(Boxr.height() as f32 / Src.1 as f32).min(1.0);
	let (W, H) = (((Src.0 as f32 * K).round() as i32).max(1), ((Src.1 as f32 * K).round() as i32).max(1));
	Rect::from_xywh(Boxr.left + (Boxr.width() - W) / 2, Boxr.top + (Boxr.height() - H) / 2, W, H)

}

#[cfg(test)]
mod tests {
	use super::*;

	const FHD: Rect = Rect::new(0, 0, 1920, 1032);
	const QHD: Rect = Rect::new(0, 0, 2560, 1392);

	#[test]
	fn a_few_windows_make_one_row_at_full_size() {

		let L = plan(4, FHD, 1.0);
		assert_eq!((L.cols, L.rows, L.visible), (4, 1, 4));
		assert_eq!(L.factor, 1.0);
		assert_eq!(L.card(0).width(), 224);
		assert_eq!(L.card(0).height(), 176);

	}

	#[test]
	fn twelve_windows_fit_at_full_size_on_an_ordinary_monitor() {
		for (Work, Scale) in [(FHD, 1.0), (QHD, 1.0), (Rect::new(0, 0, 2880, 1560), 1.5), (QHD, 1.25)] {
			let L = plan(12, Work, Scale);
			assert_eq!(L.factor, 1.0, "12 windows on {Work:?} at {Scale}");
			assert_eq!(L.visible, 12);
			assert!(Work.covers(&L.window), "{:?} in {Work:?}", L.window);
		}
	}

	#[test]
	fn rows_are_evened_out() {

		let L = plan(12, FHD, 1.0);
		assert_eq!((L.cols, L.rows), (6, 2));
		let L = plan(8, QHD, 1.0);
		assert_eq!((L.cols, L.rows), (8, 1));

	}

	#[test]
	fn more_windows_scale_the_cards_down() {

		let L = plan(40, FHD, 1.0);
		assert!(L.factor < 1.0 && L.factor >= MIN_FACTOR, "{}", L.factor);
		assert_eq!(L.visible, 40);
		assert!(L.window.width() as f32 <= 1920.0 * MAX_WIDTH_SHARE + 1.0);
		assert!(L.window.height() as f32 <= 1032.0 * MAX_HEIGHT_SHARE + 1.0);
		assert!(L.card(0).width() < 224);

	}

	#[test]
	fn beyond_half_size_the_oldest_are_not_shown() {

		let L = plan(400, FHD, 1.0);
		assert_eq!(L.factor, MIN_FACTOR);
		assert!(L.visible < 400 && L.visible > 12, "{}", L.visible);
		assert!(FHD.covers(&L.window));
		assert!(L.window.height() as f32 <= 1032.0 * MAX_HEIGHT_SHARE + 1.0);

	}

	#[test]
	fn a_small_screen_scales_down_for_twelve() {

		let L = plan(12, Rect::new(0, 0, 1280, 680), 1.0);
		assert!(L.factor < 1.0);
		assert_eq!(L.visible, 12);

	}

	#[test]
	fn the_panel_is_centred_in_the_work_area_including_a_negative_origin() {

		let Work = Rect::new(-1080, -300, 0, 1620);
		let L = plan(3, Work, 1.0);
		let (Cx, Cy) = ((L.window.left + L.window.right) / 2, (L.window.top + L.window.bottom) / 2);
		assert!((Cx - (Work.left + Work.right) / 2).abs() <= 1);
		assert!((Cy - (Work.top + Work.bottom) / 2).abs() <= 1);
		assert!(Work.covers(&L.window));

	}

	#[test]
	fn cards_do_not_overlap_and_stay_inside_the_panel() {
		for N in [1, 2, 5, 7, 12, 13, 30] {
			let L = plan(N, FHD, 1.0);
			let Client = Rect::new(0, 0, L.window.width(), L.window.height());
			for I in 0..L.visible {
				assert!(Client.covers(&L.card(I)), "card {I} of {N}");
				assert!(L.card(I).covers(&L.picture(I)) && L.card(I).covers(&L.label(I)), "card {I} of {N}");
				for J in I + 1..L.visible {
					let (A, B) = (L.card(I), L.card(J));
					let Apart = A.right <= B.left || B.right <= A.left || A.bottom <= B.top || B.bottom <= A.top;
					assert!(Apart, "cards {I} and {J} of {N} overlap: {A:?} {B:?}");
				}
			}
		}
	}

	#[test]
	fn the_picture_box_is_above_the_label_row() {

		let L = plan(6, FHD, 1.0);
		assert!(L.label(0).bottom <= L.picture(0).top, "the row is on top, the picture under it");

	}

	#[test]
	fn a_short_last_row_is_centred() {

		let Work = Rect::new(0, 0, 1100, 1000);
		let L = plan(7, Work, 1.0);
		assert_eq!(L.cols, 4);
		let FirstRowLeft = L.card(0).left;
		let LastRowLeft = L.card(4).left;
		assert!(LastRowLeft > FirstRowLeft, "{LastRowLeft} vs {FirstRowLeft}");
		let ClientW = L.window.width();
		let LeftSpace = L.card(4).left;
		let RightSpace = ClientW - L.card(6).right;
		assert!((LeftSpace - RightSpace).abs() <= 1, "{LeftSpace} vs {RightSpace}");

	}

	#[test]
	fn at_150_percent_the_numbers_scale_once() {

		let L = plan(3, Rect::new(0, 0, 2880, 1500), 1.5);
		assert_eq!(L.card(0).width(), 336);
		assert_eq!(L.card(0).height(), 264);
		assert_eq!(L.window_logical().0, L.window.width() as f32 / 1.5);

	}

	#[test]
	fn a_card_is_found_by_a_point_inside_it_and_not_by_the_gap() {

		let L = plan(4, FHD, 1.0);
		let C1 = L.card(1);
		assert_eq!(L.card_at(C1.left + 5, C1.top + 5), Some(1));
		let GapX = L.card(0).right + 2;
		assert_eq!(L.card_at(GapX, L.card(0).top + 10), None);
		assert_eq!(L.card_at(-5, -5), None);

	}

	#[test]
	fn zero_windows_and_a_bad_scale_do_not_panic() {

		let L = plan(0, FHD, 0.0);
		assert_eq!(L.visible, 1);
		assert!(L.window.width() > 0);

	}

	#[test]
	fn a_picture_keeps_its_proportions_and_never_grows_past_its_size() {

		let B = Rect::from_xywh(100, 100, 204, 124);
		let R = fit_picture((1920, 1080), B);
		assert_eq!(R.width(), 204);
		assert!((R.height() as f32 - 204.0 * 1080.0 / 1920.0).abs() <= 1.0);
		assert!(B.covers(&R));
		let R = fit_picture((600, 1200), B);
		assert_eq!(R.height(), 124);
		let R = fit_picture((100, 50), B);
		assert_eq!((R.width(), R.height()), (100, 50));
		assert_eq!((R.left + R.right) / 2, (B.left + B.right) / 2);
		assert_eq!(fit_picture((0, 0), B), B);

	}
}

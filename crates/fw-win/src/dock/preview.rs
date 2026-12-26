use super::layout::{Rect, px};

pub const DWELL_MS: u64 = 80;
pub const GRACE_MS: u64 = 300;
pub const SWAP_MS: u64 = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input<K> {
	Icon(Option<K>),
	Preview(bool),
	Click,
	Block(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Output<K> {
	Nothing,
	Open(K),
	Swap(K),
	Close,
}

#[derive(Clone, Debug)]
pub struct Machine<K> {
	shown: Option<K>,
	dwell: Option<(K, u64)>,
	on_icon: Option<K>,
	in_preview: bool,
	away_since: Option<u64>,
	blocked: bool,
	suppressed: Option<K>,
	swap: Option<(K, u64)>,
}

impl<K> Default for Machine<K> {
	fn default() -> Self {
		Machine { shown: None, dwell: None, on_icon: None, in_preview: false, away_since: None, blocked: false, suppressed: None, swap: None }
	}
}

impl<K: Clone + PartialEq> Machine<K> {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn shown(&self) -> Option<&K> {
		self.shown.as_ref()
	}

	pub fn is_blocked(&self) -> bool {
		self.blocked
	}

	fn close(&mut self) -> Output<K> {

		self.dwell = None;
		self.away_since = None;
		self.in_preview = false;
		self.swap = None;
		if self.shown.take().is_some() { Output::Close } else { Output::Nothing }

	}

	pub fn dismiss(&mut self) -> Output<K> {

		self.on_icon = None;
		self.close()

	}

	pub fn input(&mut self, NowMs: u64, Input: Input<K>) -> Output<K> {
		match Input {
			Input::Block(On) => {
				self.blocked = On;
				if On { self.close() } else { Output::Nothing }
			}
			Input::Click => {
				self.suppressed = self.on_icon.clone();
				self.close()
			}
			Input::Preview(Inside) => {
				self.in_preview = Inside;
				if self.shown.is_some() {
					if Inside {
						self.away_since = None;
						self.swap = None;
					} else if self.on_icon != self.shown && self.away_since.is_none() {
						self.away_since = Some(NowMs);
					}
				}
				Output::Nothing
			}
			Input::Icon(K) => {
				self.on_icon = K.clone();
				if self.suppressed.is_some() && self.suppressed != K {
					self.suppressed = None;
				}
				if self.blocked {
					return Output::Nothing;
				}
				match (self.shown.clone(), K) {
					(Some(Shown), Some(K)) => {
						self.away_since = None;
						self.dwell = None;
						if K == Shown {
							self.swap = None;
						} else if self.suppressed.as_ref() == Some(&K) {
							self.swap = None;
						} else if self.swap.as_ref().map(|(S, _)| S) != Some(&K) {
							self.swap = Some((K, NowMs));
						}
						Output::Nothing
					}
					(Some(_), None) => {
						self.swap = None;
						if !self.in_preview && self.away_since.is_none() {
							self.away_since = Some(NowMs);
						}
						Output::Nothing
					}
					(None, Some(K)) => {
						if self.suppressed.as_ref() == Some(&K) {
							self.dwell = None;
						} else if self.dwell.as_ref().map(|(D, _)| D) != Some(&K) {
							self.dwell = Some((K, NowMs));
						}
						Output::Nothing
					}
					(None, None) => {
						self.dwell = None;
						Output::Nothing
					}
				}
			}
		}
	}

	pub fn tick(&mut self, NowMs: u64) -> Output<K> {

		if let Some((K, Since)) = self.dwell.clone()
			&& !self.blocked
			&& NowMs.saturating_sub(Since) >= DWELL_MS
		{
			self.dwell = None;
			self.away_since = None;
			self.shown = Some(K.clone());
			return Output::Open(K);
		}
		if let Some((K, Since)) = self.swap.clone()
			&& !self.blocked
			&& self.shown.is_some()
			&& NowMs.saturating_sub(Since) >= SWAP_MS
		{
			self.swap = None;
			self.away_since = None;
			self.shown = Some(K.clone());
			return Output::Swap(K);
		}
		if let Some(Since) = self.away_since
			&& NowMs.saturating_sub(Since) >= GRACE_MS
		{
			return self.close();
		}
		Output::Nothing

	}

	pub fn deadline(&self) -> Option<u64> {

		let Dwell = self.dwell.as_ref().filter(|_| !self.blocked).map(|(_, Since)| Since + DWELL_MS);
		let Away = self.away_since.map(|Since| Since + GRACE_MS);
		let Swap = self.swap.as_ref().filter(|_| !self.blocked).map(|(_, Since)| Since + SWAP_MS);
		[Dwell, Away, Swap].into_iter().flatten().min()

	}
}

pub const ICON_GAP: f32 = 16.0;

pub const ICON_GROW: f32 = 8.0;

pub fn icon_gap(Dock: f32) -> f32 {
	icon_gap_with(Dock, f32::from_bits(MAGNIFY_PEAK.load(std::sync::atomic::Ordering::Relaxed)))
}

static MAGNIFY_PEAK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(super::magnify::MAX_PEAK.to_bits());

pub fn set_magnify_peak(Peak: f32) {
	MAGNIFY_PEAK.store(Peak.clamp(1.0, super::magnify::MAX_PEAK).to_bits(), std::sync::atomic::Ordering::Relaxed);
}

pub fn icon_gap_with(Dock: f32, Peak: f32) -> f32 {

	let Share = ((Peak - 1.0) / (super::magnify::MAX_PEAK - 1.0)).clamp(0.0, 1.0);
	ICON_GROW * Share * super::size::sane(Dock) + (ICON_GAP - ICON_GROW)

}

pub fn above_icon(IconCenter: i32, GlassTop: i32, Size: (f32, f32), Scale: f32, Dock: f32, Work: Rect) -> Rect {
	above_icon_with_gap(IconCenter, GlassTop, Size, Scale, icon_gap(Dock), Work)
}

pub const PREVIEW_GAP: f32 = 8.0;
pub const ICON_CLEAR: f32 = 2.0;

pub fn icon_reach(Peak: f32, Foot: f32) -> f32 {
	(Foot + super::layout::ICON_REST * Peak - super::layout::MIDDLE_HEIGHT).max(0.0)
}

pub fn preview_gap(Reach: f32, Dock: f32) -> f32 {
	PREVIEW_GAP.max(Reach.max(0.0) * super::size::sane(Dock) + ICON_CLEAR)
}

pub fn above_icon_with_gap(IconCenter: i32, GlassTop: i32, Size: (f32, f32), Scale: f32, Gap: f32, Work: Rect) -> Rect {

	let W = px(Size.0, Scale).clamp(1, Work.width().max(1));
	let Gap = px(Gap, Scale);
	let Room = (GlassTop - Gap - Work.top).max(1);
	let H = px(Size.1, Scale).clamp(1, Room);
	let Bottom = GlassTop - Gap;
	let Top = (Bottom - H).max(Work.top);
	let Left = (IconCenter - W / 2).clamp(Work.left, (Work.right - W).max(Work.left));
	Rect::from_xywh(Left, Top, W, H)

}

pub fn beside_icon(IconCenter: i32, GlassLeft: i32, Size: (f32, f32), Scale: f32, Dock: f32, Work: Rect) -> Rect {
	beside_icon_with_gap(IconCenter, GlassLeft, Size, Scale, icon_gap(Dock), Work)
}

pub fn beside_icon_with_gap(IconCenter: i32, GlassLeft: i32, Size: (f32, f32), Scale: f32, Gap: f32, Work: Rect) -> Rect {

	let Right = (GlassLeft - px(Gap, Scale)).min(Work.right).max(Work.left + 1);
	let W = px(Size.0, Scale).clamp(1, Right - Work.left);
	let H = px(Size.1, Scale).clamp(1, Work.height().max(1));
	let Top = (IconCenter - H / 2).clamp(Work.top, (Work.bottom - H).max(Work.top));
	Rect::from_xywh(Right - W, Top, W, H)

}

pub fn at_pointer(Cursor: (i32, i32), Size: (f32, f32), Scale: f32, Work: Rect) -> Rect {

	let W = px(Size.0, Scale).clamp(1, Work.width().max(1));
	let Bottom = Cursor.1.max(Work.top + 1);
	let H = px(Size.1, Scale).clamp(1, Bottom - Work.top);
	let Left = if Cursor.0 + W <= Work.right { Cursor.0 } else { Cursor.0 - W };
	let Left = Left.clamp(Work.left, (Work.right - W).max(Work.left));
	Rect::from_xywh(Left, Bottom - H, W, H)

}

pub fn room_above(GlassTop: i32, Scale: f32, Dock: f32, Work: Rect) -> f32 {
	room_above_with_gap(GlassTop, Scale, icon_gap(Dock), Work)
}

pub fn room_above_with_gap(GlassTop: i32, Scale: f32, Gap: f32, Work: Rect) -> f32 {

	let Room = (GlassTop - px(Gap, Scale) - Work.top).max(1);
	Room as f32 / Scale.max(0.01)

}

pub fn room_beside_with_gap(GlassLeft: i32, Scale: f32, Gap: f32, Work: Rect) -> f32 {

	let Room = (GlassLeft - px(Gap, Scale) - Work.left).max(1);
	Room as f32 / Scale.max(0.01)

}

pub fn pointer_away(Cursor: (i32, i32), Preview: Rect, Glasses: &[Rect], Scale: f32, Dock: f32) -> bool {

	let Grow = px(ICON_GROW * super::size::sane(Dock), Scale);
	!Preview.contains(Cursor.0, Cursor.1)
		&& !Glasses.iter().any(|Glass| Rect::new(Glass.left, Glass.top - Grow, Glass.right, Glass.bottom).contains(Cursor.0, Cursor.1))

}

pub const BASE_CARD_W: f32 = 196.0;

static SIZE_BITS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3F80_0000);

pub fn set_size(Factor: f32) {
	SIZE_BITS.store(Factor.clamp(0.6, 2.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
}

pub fn card_w() -> f32 {
	(BASE_CARD_W * f32::from_bits(SIZE_BITS.load(std::sync::atomic::Ordering::Relaxed))).round()
}
pub const CARD_PAD: f32 = 3.0;
pub const CARD_GAP: f32 = 4.0;
pub const OUTER_PAD: f32 = 4.0;
pub const TITLE_H: f32 = 28.0;
pub fn pic_w() -> f32 {
	card_w() - 2.0 * CARD_PAD
}
pub const MIN_PIC_RATIO: f32 = 1.0 / 3.0;
pub const MAX_PIC_RATIO: f32 = 1.1;
pub const UNKNOWN_PIC_RATIO: f32 = 0.625;
pub const MAX_COLS: usize = 6;
pub const MAX_ROWS: usize = 3;
pub const CLOSE_SIZE: f32 = 22.0;

pub fn pic_height(Source: Option<(i32, i32)>) -> f32 {

	let Ratio = match Source {
		Some((W, H)) if W > 0 && H > 0 => (H as f32 / W as f32).clamp(MIN_PIC_RATIO, MAX_PIC_RATIO),
		_ => UNKNOWN_PIC_RATIO,
	};
	(pic_w() * Ratio).round()

}

fn card_height(PicH: f32) -> f32 {
	CARD_PAD + PicH + TITLE_H + CARD_PAD
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
	pub cols: usize,
	pub rows: usize,
	pub shown: usize,
	pub hidden: usize,
}

pub fn grid(Windows: usize, RoomW: f32) -> Grid {

	let Fit = (((RoomW - 2.0 * OUTER_PAD + CARD_GAP) / (card_w() + CARD_GAP)).floor() as usize).clamp(1, MAX_COLS);
	let Capacity = Fit * MAX_ROWS;
	let Shown = Windows.min(Capacity);
	let Rows = Shown.div_ceil(Fit).max(1);
	let Cols = Shown.div_ceil(Rows).max(1);
	Grid { cols: Cols, rows: Rows, shown: Shown, hidden: Windows - Shown }

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CardBox {
	pub card: [f32; 4],
	pub picture: [f32; 4],
	pub title: [f32; 4],
	pub picture_in_card: [f32; 4],
	pub title_in_card: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
	grid: Grid,
	pic_h: Vec<f32>,
}

pub fn layout(Sources: &[Option<(i32, i32)>], RoomW: f32) -> Layout {
	layout_in(Sources, RoomW, f32::INFINITY)
}

pub fn layout_in(Sources: &[Option<(i32, i32)>], RoomW: f32, RoomH: f32) -> Layout {

	let mut L = layout_unbounded(Sources, RoomW);
	if L.size().1 > RoomH {
		let Floor = (pic_w() * MIN_PIC_RATIO).round();
		let mut Cap = L.pic_h.iter().copied().fold(Floor, f32::max);
		while Cap > Floor && window_height(L.pic_h.iter().map(|H| H.min(Cap))) > RoomH {
			Cap -= 1.0;
		}
		for H in &mut L.pic_h {
			*H = H.min(Cap);
		}
	}
	L

}

fn window_height(Rows: impl Iterator<Item = f32>) -> f32 {

	let (N, Sum) = Rows.fold((0usize, 0.0f32), |(N, Sum), H| (N + 1, Sum + card_height(H)));
	2.0 * OUTER_PAD + Sum + N.saturating_sub(1) as f32 * CARD_GAP

}

fn layout_unbounded(Sources: &[Option<(i32, i32)>], RoomW: f32) -> Layout {

	let G = grid(Sources.len(), RoomW);
	let PicH = (0..G.rows)
		.map(|R| {
			let Row = &Sources[(R * G.cols).min(G.shown)..((R + 1) * G.cols).min(G.shown)];
			Row.iter().map(|S| pic_height(*S)).fold(None::<f32>, |a, H| Some(a.map_or(H, |a| a.max(H)))).unwrap_or_else(|| pic_height(None))
		})
		.collect();
	Layout { grid: G, pic_h: PicH }

}

impl Layout {
	pub fn grid(&self) -> &Grid {
		&self.grid
	}

	pub fn row_pic_height(&self, Row: usize) -> f32 {
		self.pic_h.get(Row).copied().unwrap_or_else(|| pic_height(None))
	}

	pub fn size(&self) -> (f32, f32) {

		let G = &self.grid;
		let W = 2.0 * OUTER_PAD + G.cols as f32 * card_w() + (G.cols.saturating_sub(1)) as f32 * CARD_GAP;
		(W, window_height((0..G.rows).map(|R| self.row_pic_height(R))))

	}

	pub fn card(&self, I: usize) -> CardBox {

		let G = &self.grid;
		let (Row, Col) = (I / G.cols, I % G.cols);
		let InRow = if Row + 1 == G.rows { G.shown - Row * G.cols } else { G.cols };
		let Full = G.cols as f32 * card_w() + (G.cols.saturating_sub(1)) as f32 * CARD_GAP;
		let This = InRow as f32 * card_w() + (InRow.saturating_sub(1)) as f32 * CARD_GAP;
		let X = OUTER_PAD + (Full - This) / 2.0 + Col as f32 * (card_w() + CARD_GAP);
		let Y = OUTER_PAD + (0..Row).map(|R| card_height(self.row_pic_height(R)) + CARD_GAP).sum::<f32>();
		let PicH = self.row_pic_height(Row);
		CardBox {
			card: [X, Y, card_w(), card_height(PicH)],
			picture: [X + CARD_PAD, Y + CARD_PAD + TITLE_H, pic_w(), PicH],
			title: [X + CARD_PAD, Y + CARD_PAD, pic_w(), TITLE_H],
			picture_in_card: [CARD_PAD, CARD_PAD + TITLE_H, pic_w(), PicH],
			title_in_card: [CARD_PAD, CARD_PAD, pic_w(), TITLE_H],
		}

	}

	pub fn card_at(&self, Point: (f32, f32)) -> Option<usize> {
		(0..self.grid.shown).find(|&I| {
			let [X, Y, W, H] = self.card(I).card;
			Point.0 >= X && Point.0 < X + W && Point.1 >= Y && Point.1 < Y + H
		})
	}
}

pub fn keep_order(Remembered: &mut Vec<isize>, Now: &[isize]) -> Vec<isize> {

	Remembered.retain(|H| Now.contains(H));
	for H in Now {
		if !Remembered.contains(H) {
			Remembered.push(*H);
		}
	}
	Remembered.clone()

}

pub fn to_device(R: [f32; 4], Scale: f32) -> Rect {

	let (L, T) = (px(R[0], Scale), px(R[1], Scale));
	Rect::new(L, T, px(R[0] + R[2], Scale), px(R[1] + R[3], Scale))

}

#[cfg(test)]
mod tests {

	#[test]
	fn the_room_above_the_dock_follows_how_far_its_icons_grow() {

		let Full = super::icon_gap_with(1.0, 1.55);
		assert_eq!(Full, super::ICON_GAP, "full growth keeps the room it always had");
		let Subtle = super::icon_gap_with(1.0, 1.25);
		assert!(Subtle > super::ICON_GAP - super::ICON_GROW && Subtle < Full, "{Subtle}");
		assert_eq!(super::icon_gap_with(1.0, 1.0), super::ICON_GAP - super::ICON_GROW, "no growth: only the pop-up's own distance");
		assert_eq!(super::icon_gap_with(1.0, 3.0), Full, "clamped");

	}

	use super::*;

	type M = Machine<&'static str>;

	fn on(m: &mut M, T: u64, K: &'static str) -> Output<&'static str> {
		m.input(T, Input::Icon(Some(K)))
	}
	fn off(m: &mut M, T: u64) -> Output<&'static str> {
		m.input(T, Input::Icon(None))
	}

	#[test]
	fn resting_on_a_running_icon_opens_the_preview_after_the_dwell_and_not_before() {

		let mut m = M::new();
		assert_eq!(on(&mut m, 1_000, "a"), Output::Nothing);
		assert_eq!(m.deadline(), Some(1_000 + DWELL_MS));
		assert_eq!(m.tick(1_000 + DWELL_MS - 1), Output::Nothing);
		assert_eq!(m.tick(1_000 + DWELL_MS), Output::Open("a"));
		assert_eq!(m.shown(), Some(&"a"));
		assert_eq!(m.deadline(), None, "nothing waits while the pointer stays");

	}

	#[test]
	fn a_pointer_that_leaves_before_the_dwell_is_over_opens_nothing() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		off(&mut m, 200);
		assert_eq!(m.deadline(), None);
		assert_eq!(m.tick(900), Output::Nothing);
		assert_eq!(m.shown(), None);

	}

	#[test]
	fn moving_to_another_icon_before_the_dwell_restarts_it() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		on(&mut m, DWELL_MS - 20, "b");
		assert_eq!(m.tick(DWELL_MS), Output::Nothing, "a's wait is not b's");
		assert_eq!(m.tick(2 * DWELL_MS - 20), Output::Open("b"));
		let mut m = M::new();
		on(&mut m, 0, "a");
		on(&mut m, DWELL_MS - 20, "a");
		assert_eq!(m.tick(DWELL_MS), Output::Open("a"));

	}

	#[test]
	fn resting_on_a_neighbouring_running_icon_swaps_the_open_preview() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		assert_eq!(on(&mut m, 450, "b"), Output::Nothing, "not at once");
		assert_eq!(m.shown(), Some(&"a"), "a's preview stays meanwhile");
		assert_eq!(m.deadline(), Some(450 + SWAP_MS));
		assert_eq!(m.tick(450 + SWAP_MS - 1), Output::Nothing);
		assert_eq!(m.tick(450 + SWAP_MS), Output::Swap("b"));
		assert_eq!(m.shown(), Some(&"b"));
		assert_eq!(m.deadline(), None);
		assert_eq!(on(&mut m, 1_000, "a"), Output::Nothing);
		assert_eq!(m.tick(1_000 + SWAP_MS), Output::Swap("a"));
		on(&mut m, 2_000, "b");
		on(&mut m, 2_000 + SWAP_MS - 10, "b");
		assert_eq!(m.tick(2_000 + SWAP_MS), Output::Swap("b"));

	}

	#[test]
	fn crossing_neighbouring_icons_on_the_way_to_a_card_at_the_side_keeps_the_preview() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		assert_eq!(on(&mut m, 500, "b"), Output::Nothing);
		assert_eq!(on(&mut m, 560, "c"), Output::Nothing);
		assert_eq!(off(&mut m, 620), Output::Nothing, "above the icons, not yet in the preview");
		assert_eq!(m.input(660, Input::Preview(true)), Output::Nothing);
		assert_eq!(m.shown(), Some(&"a"));
		assert_eq!(m.deadline(), None, "nothing waits: no swap, no closing");
		assert_eq!(m.tick(5_000), Output::Nothing);
		assert_eq!(m.shown(), Some(&"a"));
		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		on(&mut m, 500, "b");
		m.input(550, Input::Preview(true));
		assert_eq!(m.tick(500 + SWAP_MS), Output::Nothing);
		assert_eq!(m.shown(), Some(&"a"));

	}

	#[test]
	fn going_back_to_the_previews_own_icon_or_clicking_ends_a_waiting_swap() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		on(&mut m, 500, "b");
		on(&mut m, 550, "a");
		assert_eq!(m.tick(500 + SWAP_MS), Output::Nothing);
		assert_eq!(m.shown(), Some(&"a"));
		on(&mut m, 1_000, "b");
		assert_eq!(m.input(1_050, Input::Click), Output::Close);
		assert_eq!(m.tick(1_000 + SWAP_MS), Output::Nothing, "a click is an answer: nothing opens under it");
		assert_eq!(m.shown(), None);

	}

	#[test]
	fn crossing_the_gap_between_two_icons_swaps_and_does_not_close() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		assert_eq!(off(&mut m, 500), Output::Nothing);
		assert_eq!(m.deadline(), Some(500 + GRACE_MS));
		assert_eq!(on(&mut m, 540, "b"), Output::Nothing);
		assert_eq!(m.deadline(), Some(540 + SWAP_MS), "the grace was cancelled by the icon; the swap waits for the pointer to rest");
		assert_eq!(m.tick(540 + SWAP_MS), Output::Swap("b"));
		assert_eq!(m.tick(5_000), Output::Nothing);

	}

	#[test]
	fn leaving_the_icon_and_the_preview_closes_after_the_grace() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		off(&mut m, 1_000);
		assert_eq!(m.tick(1_000 + GRACE_MS - 1), Output::Nothing);
		assert_eq!(m.tick(1_000 + GRACE_MS), Output::Close);
		assert_eq!(m.shown(), None);
		assert_eq!(m.tick(9_000), Output::Nothing, "closed once");

	}

	#[test]
	fn moving_from_the_icon_into_the_preview_keeps_it_open() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		off(&mut m, 1_000);
		assert_eq!(m.input(1_050, Input::Preview(true)), Output::Nothing);
		assert_eq!(m.deadline(), None);
		assert_eq!(m.tick(3_000), Output::Nothing, "open for as long as the pointer is in it");
		assert_eq!(m.shown(), Some(&"a"));
		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		m.input(1_000, Input::Preview(true));
		off(&mut m, 1_001);
		assert_eq!(m.deadline(), None);

	}

	#[test]
	fn leaving_the_preview_starts_the_grace_unless_the_pointer_went_back_to_the_icon() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		off(&mut m, 500);
		m.input(520, Input::Preview(true));
		m.input(2_000, Input::Preview(false));
		assert_eq!(m.deadline(), Some(2_000 + GRACE_MS));
		assert_eq!(m.tick(2_000 + GRACE_MS), Output::Close);
		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		off(&mut m, 500);
		m.input(520, Input::Preview(true));
		on(&mut m, 2_000, "a");
		m.input(2_001, Input::Preview(false));
		assert_eq!(m.deadline(), None, "the pointer is on the icon");

	}

	#[test]
	fn coming_back_inside_the_grace_cancels_the_closing() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		off(&mut m, 1_000);
		on(&mut m, 1_000 + GRACE_MS - 10, "a");
		assert_eq!(m.deadline(), None);
		assert_eq!(m.tick(1_000 + 2 * GRACE_MS), Output::Nothing);
		assert_eq!(m.shown(), Some(&"a"));

	}

	#[test]
	fn a_click_closes_the_preview_and_it_stays_away_until_the_pointer_has_left_the_icon() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		assert_eq!(m.input(600, Input::Click), Output::Close);
		on(&mut m, 700, "a");
		assert_eq!(m.deadline(), None);
		assert_eq!(m.tick(5_000), Output::Nothing);
		off(&mut m, 5_100);
		on(&mut m, 6_000, "a");
		assert_eq!(m.tick(6_000 + DWELL_MS), Output::Open("a"));

	}

	#[test]
	fn a_click_before_the_preview_opened_cancels_the_dwell() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		assert_eq!(m.input(100, Input::Click), Output::Nothing, "nothing was open");
		assert_eq!(m.deadline(), None);
		assert_eq!(m.tick(1_000), Output::Nothing);

	}

	#[test]
	fn a_block_closes_at_once_and_keeps_it_from_opening() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		assert_eq!(m.input(500, Input::Block(true)), Output::Close);
		assert_eq!(on(&mut m, 600, "b"), Output::Nothing);
		assert_eq!(m.deadline(), None);
		assert_eq!(m.tick(5_000), Output::Nothing);
		assert!(m.is_blocked());
		assert_eq!(m.input(6_000, Input::Block(false)), Output::Nothing);
		assert_eq!(m.tick(9_000), Output::Nothing);
		on(&mut m, 9_100, "c");
		assert_eq!(m.tick(9_100 + DWELL_MS), Output::Open("c"));

	}

	#[test]
	fn a_block_while_dwelling_cancels_the_dwell() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.input(100, Input::Block(true));
		assert_eq!(m.deadline(), None);
		assert_eq!(m.tick(1_000), Output::Nothing);

	}

	#[test]
	fn a_not_running_icon_never_opens_one_and_ends_the_dwell() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		off(&mut m, 100);
		assert_eq!(m.tick(500), Output::Nothing);
		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		off(&mut m, 600);
		assert_eq!(m.tick(600 + GRACE_MS), Output::Close);

	}

	#[test]
	fn dismissing_closes_at_once_and_leaves_a_block_alone() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		m.input(450, Input::Preview(true));
		assert_eq!(m.dismiss(), Output::Close);
		assert_eq!(m.shown(), None);
		assert_eq!(m.deadline(), None);
		assert_eq!(m.dismiss(), Output::Nothing, "nothing left to close");
		on(&mut m, 1_000, "b");
		assert_eq!(m.tick(1_000 + DWELL_MS), Output::Open("b"));
		let mut m = M::new();
		m.input(0, Input::Block(true));
		m.dismiss();
		assert!(m.is_blocked());

	}

	#[test]
	fn a_stationary_machine_has_no_deadline() {

		let m = M::new();
		assert_eq!(m.deadline(), None);
		assert_eq!(m.shown(), None);

	}

	const WORK: Rect = Rect::new(0, 0, 2560, 1392);

	#[test]
	fn a_popup_is_centred_over_its_icon_and_sits_above_the_glass() {

		let R = above_icon(1_000, 1_334, (200.0, 140.0), 1.0, 1.0, WORK);
		assert_eq!((R.width(), R.height()), (200, 140));
		assert_eq!(R.left, 900);
		assert_eq!(R.bottom, 1_334 - 16, "16 px above the glass");
		assert!(WORK.covers(&R));

	}

	#[test]
	fn a_popup_over_an_icon_near_the_edge_is_kept_on_the_screen() {

		let R = above_icon(40, 1_334, (300.0, 140.0), 1.0, 1.0, WORK);
		assert_eq!(R.left, 0);
		let R = above_icon(2_550, 1_334, (300.0, 140.0), 1.0, 1.0, WORK);
		assert_eq!(R.right, 2_560);
		assert!(WORK.covers(&R));

	}

	#[test]
	fn a_popup_on_a_monitor_with_a_negative_origin_stays_on_that_monitor() {

		let Work = Rect::new(-1_440, -400, 0, 2_100);
		let R = above_icon(-1_400, 2_050, (300.0, 200.0), 1.0, 1.0, Work);
		assert_eq!(R.left, -1_440);
		assert!(Work.covers(&R), "{R:?}");
		assert_eq!(R.bottom, 2_050 - 16);

	}

	#[test]
	fn a_tall_popup_is_cut_to_the_room_above_the_dock_and_scaled_with_the_monitor() {

		let R = above_icon(500, 200, (200.0, 900.0), 1.0, 1.0, Rect::new(0, 0, 1_000, 1_000));
		assert_eq!(R.top, 0);
		assert_eq!(R.bottom, 184);
		let R = above_icon(900, 1_500, (200.0, 100.0), 1.5, 1.0, Rect::new(0, 0, 2_880, 1_548));
		assert_eq!((R.width(), R.height()), (300, 150));
		assert_eq!(R.bottom, 1_500 - 24, "16 px at 150 %");

	}

	#[test]
	fn a_menu_on_the_empty_glass_opens_at_the_pointer() {

		let R = at_pointer((1_000, 1_420), (268.0, 400.0), 1.25, WORK);
		assert_eq!((R.width(), R.height()), (335, 500));
		assert_eq!((R.left, R.bottom), (1_000, 1_420));
		let R = at_pointer((2_500, 1_420), (268.0, 400.0), 1.0, WORK);
		assert_eq!((R.right, R.bottom), (2_500, 1_420));
		let Work = Rect::new(-1_440, -400, 0, 2_100);
		let R = at_pointer((-1_400, -100), (300.0, 900.0), 1.0, Work);
		assert_eq!((R.top, R.bottom), (-400, -100));
		assert!(Work.covers(&R), "{R:?}");

	}

	#[test]
	fn a_pointer_that_is_on_neither_the_preview_nor_the_dock_is_away_and_the_edges_count_as_inside() {

		let Preview = Rect::new(1000, 900, 1400, 1100);
		let Glass = Rect::new(900, 1134, 1500, 1206);
		assert!(!pointer_away((1200, 1000), Preview, &[Glass], 1.0, 1.0));
		assert!(!pointer_away((1200, 1170), Preview, &[Glass], 1.0, 1.0));
		assert!(!pointer_away((1200, 1127), Preview, &[Glass], 1.0, 1.0), "the grown icon is the dock");
		assert!(pointer_away((1200, 1115), Preview, &[Glass], 1.0, 1.0), "the gap is neither");
		assert!(pointer_away((1450, 1000), Preview, &[Glass], 1.0, 1.0));
		assert!(pointer_away((1200, 850), Preview, &[Glass], 1.0, 1.0));
		assert!(pointer_away((300, 1170), Preview, &[Glass], 1.0, 1.0));
		let Left = Rect::new(100, 1134, 500, 1206);
		assert!(!pointer_away((300, 1170), Preview, &[Left, Glass], 1.0, 1.0), "the left island is the dock");
		assert!(!pointer_away((300, 1127), Preview, &[Left, Glass], 1.0, 1.0), "the grown icon is the dock");
		assert!(pointer_away((700, 1170), Preview, &[Left, Glass], 1.0, 1.0), "between the islands is away");
		assert!(pointer_away((1400, 1000), Preview, &[Glass], 1.0, 1.0));
		assert!(!pointer_away((1200, 1123), Preview, &[Glass], 1.5, 1.0));
		assert!(pointer_away((1200, 1123), Preview, &[Glass], 1.0, 1.0));

	}

	#[test]
	fn the_room_above_the_dock_is_what_a_tall_popup_is_cut_to() {

		let Work = Rect::new(0, 0, 2560, 1392);
		assert_eq!(room_above(1334, 1.0, 1.0, Work), 1318.0);
		assert_eq!(room_above(1334, 2.0, 1.0, Work), (1334 - 32) as f32 / 2.0);
		assert!(room_above(10, 1.0, 1.0, Work) > 0.0);
		let R = above_icon(1000, 1334, (272.0, 5000.0), 1.0, 1.0, Work);
		assert_eq!(R.height() as f32, room_above(1334, 1.0, 1.0, Work));

	}

	#[test]
	fn few_windows_make_one_row_and_many_wrap_into_even_rows() {

		let G = grid(3, 1_900.0);
		assert_eq!((G.cols, G.rows, G.shown, G.hidden), (3, 1, 3, 0));
		let G = grid(7, 1_900.0);
		assert_eq!((G.cols, G.rows), (4, 2), "4 and 3, not 6 and 1");
		let G = grid(6, 1_900.0);
		assert_eq!((G.cols, G.rows), (6, 1));
		let G = grid(1, 1_900.0);
		assert_eq!((G.cols, G.rows, G.shown), (1, 1, 1));
		let G = grid(0, 1_900.0);
		assert_eq!((G.cols, G.rows, G.shown), (1, 1, 0));

	}

	#[test]
	fn windows_beyond_what_fits_are_counted_not_drawn() {

		let G = grid(40, 1_900.0);
		assert_eq!((G.shown, G.hidden), (MAX_COLS * MAX_ROWS, 40 - MAX_COLS * MAX_ROWS));
		assert!(G.rows <= MAX_ROWS && G.cols <= MAX_COLS);

	}

	#[test]
	fn a_narrow_room_means_fewer_columns() {

		let G = grid(5, 2.0 * OUTER_PAD + 2.0 * card_w() + CARD_GAP);
		assert_eq!(G.cols, 2);
		assert_eq!(G.rows, 3);
		let G = grid(5, 50.0);
		assert_eq!(G.cols, 1, "never fewer than one");

	}

	const SRC_169: Option<(i32, i32)> = Some((1920, 1080));

	#[test]
	fn the_box_follows_the_windows_shape_between_a_third_and_one_and_a_tenth_of_its_width() {

		assert_eq!(pic_w(), 190.0);
		assert_eq!(pic_height(SRC_169), (190.0f32 * 9.0 / 16.0).round(), "16:9");
		assert_eq!(pic_height(Some((1000, 1000))), 190.0, "square");
		assert_eq!(pic_height(Some((1600, 1000))), 119.0, "16:10 as measured");
		let Low = (190.0f32 / 3.0).round();
		assert_eq!(pic_height(Some((3440, 600))), Low);
		assert_eq!(pic_height(Some((1000, 100))), Low);
		let High = (190.0f32 * 1.1).round();
		assert_eq!(pic_height(Some((500, 2000))), High);
		assert_eq!(pic_height(Some((100, 5000))), High);
		assert_eq!(pic_height(Some((300, 100))), Low);
		assert_eq!(pic_height(Some((1000, 1100))), High);
		assert_eq!(pic_height(None), 119.0);
		assert_eq!(pic_height(Some((0, 0))), 119.0);
		assert_eq!(pic_height(Some((-5, 100))), 119.0);
		let mut Last = 0.0;
		for H in (100..=1100).step_by(25) {
			let V = pic_height(Some((1000, H)));
			assert!(V >= Last && V >= Low && V <= High, "{H}: {V}");
			Last = V;
		}

	}

	#[test]
	fn the_cards_of_one_row_share_the_tallest_box_and_each_row_has_its_own_height() {

		let L = layout(&[Some((2560, 1080)), Some((800, 1000)), SRC_169], 1_900.0);
		assert_eq!((L.grid().cols, L.grid().rows), (3, 1));
		let Tall = pic_height(Some((800, 1000)));
		for I in 0..3 {
			let C = L.card(I);
			assert_eq!(C.picture[3], Tall, "card {I}");
			assert_eq!(C.card[3], CARD_PAD + Tall + TITLE_H + CARD_PAD);
			assert_eq!(C.card[1], OUTER_PAD, "one row: every card starts at the same y");
		}
		let mut Src = vec![Some((3000, 600)); 4];
		Src.extend([Some((500, 900)), SRC_169, SRC_169]);
		let L = layout(&Src, 1_900.0);
		assert_eq!((L.grid().cols, L.grid().rows), (4, 2));
		assert_eq!(L.row_pic_height(0), pic_height(Some((3000, 600))));
		assert_eq!(L.row_pic_height(1), pic_height(Some((500, 900))), "the row of 3 is as tall as its tallest");
		let (a, B) = (L.card(0), L.card(4));
		assert_eq!(B.card[1], a.card[1] + a.card[3] + CARD_GAP);
		assert_eq!(a.picture[3], L.row_pic_height(0));
		assert_eq!(B.picture[3], L.row_pic_height(1));

	}

	#[test]
	fn windows_that_are_not_shown_do_not_make_a_row_taller() {

		let mut Src = vec![SRC_169; MAX_COLS * MAX_ROWS];
		Src.push(Some((100, 1000)));
		let L = layout(&Src, 1_900.0);
		assert_eq!(L.grid().hidden, 1);
		assert_eq!(L.row_pic_height(L.grid().rows - 1), pic_height(SRC_169));

	}

	#[test]
	fn a_source_that_is_not_known_yet_is_sixteen_to_ten() {

		let L = layout(&[None, None], 1_900.0);
		assert_eq!(L.card(0).picture[3], pic_height(None));
		assert!((L.card(0).picture[2] / L.card(0).picture[3] - 1.6).abs() < 0.02, "16:10");
		let L = layout(&[None, Some((800, 1000))], 1_900.0);
		assert_eq!(L.card(0).picture[3], pic_height(Some((800, 1000))));

	}

	#[test]
	fn the_window_is_exactly_as_big_as_its_cards() {

		for Src in [vec![SRC_169; 3], vec![Some((600, 900)), None, Some((2560, 700))], vec![SRC_169; 9], vec![Some((500, 900)); 1]] {
			let L = layout(&Src, 1_900.0);
			let (W, H) = L.size();
			let G = *L.grid();
			let Last = L.card(G.shown - 1);
			assert_eq!(Last.card[1] + Last.card[3] + OUTER_PAD, H, "the last row ends one padding before the bottom edge");
			let First = L.card(0);
			assert_eq!(First.card[0].min(L.card(G.cols - 1).card[0]), OUTER_PAD, "{Src:?}");
			let Right = (0..G.shown).map(|I| L.card(I).card[0] + L.card(I).card[2]).fold(0.0, f32::max);
			assert_eq!(Right + OUTER_PAD, W);
		}
		let L = layout(&[SRC_169; 3], 1_900.0);
		let (W, H) = L.size();
		assert_eq!(W, 2.0 * OUTER_PAD + 3.0 * card_w() + 2.0 * CARD_GAP);
		assert_eq!(H, 2.0 * OUTER_PAD + CARD_PAD + pic_height(SRC_169) + TITLE_H + CARD_PAD);

	}

	#[test]
	fn the_edges_are_thin() {

		assert_eq!(OUTER_PAD, 4.0);
		assert_eq!(CARD_PAD, 3.0);
		let C = layout(&[SRC_169], 1_900.0).card(0);
		assert_eq!(C.card[0], OUTER_PAD);
		assert_eq!(C.picture[0] - C.card[0], CARD_PAD);
		assert_eq!(C.title[1] - C.card[1], CARD_PAD, "the title row is the card's top");
		assert_eq!(C.picture[1] - C.card[1], CARD_PAD + TITLE_H);
		assert_eq!(C.card[0] + C.card[2] - (C.picture[0] + C.picture[2]), CARD_PAD, "the same on the right");

	}

	#[test]
	fn the_last_row_is_centred_and_everything_lies_inside_its_card_and_no_two_cards_overlap() {

		let mut Src = vec![SRC_169; 5];
		Src.extend([Some((500, 900)), Some((2000, 500)), None, SRC_169]);
		let L = layout(&Src, 1_900.0);
		let G = *L.grid();
		assert_eq!((G.cols, G.rows), (5, 2), "5 and 4");
		let (W, _) = L.size();
		let a = L.card(5).card;
		let B = L.card(8).card;
		let LeftGap = a[0];
		let RightGap = W - (B[0] + B[2]);
		assert!((LeftGap - RightGap).abs() < 0.01, "{LeftGap} vs {RightGap}");
		for I in 0..9 {
			let C = L.card(I);
			let Inside = |P: [f32; 4]| P[0] >= C.card[0] && P[1] >= C.card[1] && P[0] + P[2] <= C.card[0] + C.card[2] && P[1] + P[3] <= C.card[1] + C.card[3];
			assert!(Inside(C.picture) && Inside(C.title), "card {I}");
			assert!(C.title[1] + C.title[3] <= C.picture[1], "the title row is above the box");
		}
		for I in 0..9 {
			for J in (I + 1)..9 {
				let (a, B) = (L.card(I).card, L.card(J).card);
				let Apart = a[0] + a[2] <= B[0] || B[0] + B[2] <= a[0] || a[1] + a[3] <= B[1] || B[1] + B[3] <= a[1];
				assert!(Apart, "{I} and {J} overlap");
			}
		}

	}

	#[test]
	fn three_tall_rows_are_capped_to_the_room_above_the_dock_and_never_below_the_lowest_box() {

		let Src = vec![Some((900, 1000)); MAX_COLS * MAX_ROWS];
		let Free = layout(&Src, 1_900.0);
		assert_eq!(Free.grid().rows, 3);
		assert_eq!(Free.size().1, 745.0, "what the old code asked of a short screen");
		for Room in [640.0f32, 560.0, 450.0] {
			let L = layout_in(&Src, 1_900.0, Room);
			assert!(L.size().1 <= Room, "room {Room}: {}", L.size().1);
			let H = L.size().1;
			for I in 0..L.grid().shown {
				let C = L.card(I).card;
				assert!(C[1] + C[3] + OUTER_PAD <= H + 0.001, "card {I} at room {Room}");
			}
			let OneMore = L.row_pic_height(0) + 1.0;
			assert!(window_height((0..3).map(|_| OneMore)) > Room || OneMore > Free.row_pic_height(0));
		}
		assert_eq!(layout_in(&Src, 1_900.0, 745.0), Free);
		assert_eq!(layout_in(&Src, 1_900.0, 5_000.0), Free);
		let Tiny = layout_in(&Src, 1_900.0, 100.0);
		assert_eq!(Tiny.row_pic_height(0), (pic_w() * MIN_PIC_RATIO).round());
		let mut Mixed = vec![Some((3000, 600)); MAX_COLS];
		Mixed.extend(vec![Some((900, 1000)); MAX_COLS * 2]);
		let L = layout_in(&Mixed, 1_900.0, 480.0);
		assert!(L.size().1 <= 480.0);
		assert_eq!(L.row_pic_height(0), pic_height(Some((3000, 600))), "the low row keeps its shape");
		assert!(L.row_pic_height(1) < pic_height(Some((900, 1000))));

	}

	#[test]
	fn what_the_toolkit_places_inside_a_card_is_the_same_place_as_what_dwm_is_given() {

		let Src = [Some((2560, 1392)), Some((900, 1400)), None, Some((3440, 600)), SRC_169, SRC_169, None];
		let L = layout(&Src, 1_900.0);
		for I in 0..L.grid().shown {
			let C = L.card(I);
			assert_eq!([C.card[0] + C.picture_in_card[0], C.card[1] + C.picture_in_card[1]], [C.picture[0], C.picture[1]], "{I}");
			assert_eq!([C.card[0] + C.title_in_card[0], C.card[1] + C.title_in_card[1]], [C.title[0], C.title[1]], "{I}");
			assert_eq!(C.picture_in_card[2..], C.picture[2..], "{I}: same size");
			assert_eq!(C.title_in_card[2..], C.title[2..], "{I}: same size");
		}

	}

	#[test]
	fn the_box_the_toolkit_paints_and_the_one_dwm_draws_in_are_the_same_rectangle() {

		let Src = [Some((2560, 1392)), Some((900, 1400)), None, Some((3440, 600))];
		let L = layout(&Src, 1_900.0);
		for Scale in [1.0f32, 1.25, 1.5, 2.0] {
			for (I, Source) in Src.iter().enumerate() {
				let Painted = L.card(I).picture;
				let Dev = to_device(Painted, Scale);
				assert_eq!(Dev.left, px(Painted[0], Scale));
				assert_eq!(Dev.top, px(Painted[1], Scale));
				assert_eq!(Dev.right, px(Painted[0] + Painted[2], Scale));
				assert_eq!(Dev.bottom, px(Painted[1] + Painted[3], Scale));
				let Fitted = crate::switcher::layout::fit_picture(Source.unwrap_or((1600, 1000)), Dev);
				assert!(Dev.covers(&Fitted), "{I} at {Scale}: {Fitted:?} not inside {Dev:?}");
			}
		}

	}

	#[test]
	fn a_picture_box_in_device_pixels_follows_the_scale() {

		let L = layout(&[None], 1_900.0);
		let P = L.card(0).picture;
		let R = to_device(P, 1.0);
		assert_eq!((R.width(), R.height()), (190, 119));
		let R = to_device(P, 1.5);
		assert_eq!((R.width(), R.height()), (285, 178));

	}

	#[test]
	fn the_windows_of_an_app_keep_the_order_they_were_first_seen_in() {

		let mut Order = Vec::new();
		assert_eq!(keep_order(&mut Order, &[30, 10, 20]), [30, 10, 20], "the first look gives the order");
		assert_eq!(keep_order(&mut Order, &[10, 20, 30]), [30, 10, 20]);
		assert_eq!(keep_order(&mut Order, &[20, 30, 10]), [30, 10, 20]);
		assert_eq!(keep_order(&mut Order, &[40, 20, 30, 10]), [30, 10, 20, 40]);
		assert_eq!(keep_order(&mut Order, &[40, 20, 30]), [30, 20, 40]);
		assert_eq!(keep_order(&mut Order, &[]), Vec::<isize>::new());
		assert!(Order.is_empty());

	}

	#[test]
	fn the_card_under_a_point_is_found_and_the_gaps_belong_to_no_card() {

		let L = layout(&[SRC_169, SRC_169, SRC_169], 1_900.0);
		for I in 0..3 {
			let [X, Y, W, H] = L.card(I).card;
			assert_eq!(L.card_at((X + W / 2.0, Y + H / 2.0)), Some(I));
			assert_eq!(L.card_at((X, Y)), Some(I), "its own corner");
		}
		let a = L.card(0).card;
		assert_eq!(L.card_at((a[0] + a[2] + CARD_GAP / 2.0, a[1] + 5.0)), None, "between two cards");
		assert_eq!(L.card_at((1.0, 1.0)), None, "the window's own padding");
		assert_eq!(L.card_at((-5.0, 10.0)), None);

	}
	#[test]
	fn a_near_preview_stands_a_small_step_over_the_glass_and_clear_of_the_grown_icon() {

		use super::super::magnify::Strength;
		let Foot = 14.0;
		for S in [Strength::Off, Strength::Subtle] {
			assert_eq!(icon_reach(S.peak(), Foot), 0.0, "{S:?}");
			assert_eq!(preview_gap(icon_reach(S.peak(), Foot), 1.0), PREVIEW_GAP);
		}
		let Full = icon_reach(Strength::Full.peak(), Foot);
		assert!((Full - 10.2).abs() < 1e-3, "{Full}");
		assert!((preview_gap(Full, 1.0) - 12.2).abs() < 1e-3);
		let Named = icon_reach(Strength::Full.peak(), Foot + 13.0);
		assert!(Named > icon_gap(1.0), "with labels the grown icon stands higher than the pop-up gap");
		assert!(preview_gap(Named, 1.0) >= Named + ICON_CLEAR - 1e-3);
		assert!((preview_gap(Full, 1.5) - (10.2 * 1.5 + 2.0)).abs() < 1e-3);
		assert_eq!(preview_gap(-5.0, 1.0), PREVIEW_GAP);
		assert_eq!(preview_gap(Full, f32::NAN), preview_gap(Full, 1.0));

		let Normal = above_icon(1_000, 1_334, (200.0, 140.0), 1.0, 1.0, WORK);
		assert_eq!(Normal.bottom, 1_334 - px(icon_gap(1.0), 1.0));
		let Near = above_icon_with_gap(1_000, 1_334, (200.0, 140.0), 1.0, preview_gap(0.0, 1.0), WORK);
		assert_eq!(Near.bottom, 1_334 - 8);
		assert!((room_above_with_gap(1_334, 1.0, preview_gap(0.0, 1.0), WORK) - 1_326.0).abs() < 1e-3);

		let Wk = Rect::new(0, 0, 2_560, 1_440);
		let SideNormal = beside_icon(700, 2_500, (300.0, 140.0), 1.0, 1.0, Wk);
		let SideNear = beside_icon_with_gap(700, 2_500, (300.0, 140.0), 1.0, preview_gap(0.0, 1.0), Wk);
		assert_eq!(SideNear.right, 2_500 - 8);
		assert!(SideNear.right > SideNormal.right, "the near preview is closer to a vertical dock than the default one");
		assert!((room_beside_with_gap(2_500, 1.0, preview_gap(0.0, 1.0), Wk) - 2_492.0).abs() < 1e-3);

	}

}

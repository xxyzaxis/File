use super::layout::{Rect, px};

pub const DWELL_MS: u64 = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TipInput<K> {
	Icon(Option<K>),
	Press,
	Block(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TipOutput<K> {
	Nothing,
	Show(K),
	Swap(K),
	Hide,
}

#[derive(Clone, Debug)]
pub struct TipMachine<K> {
	shown: Option<K>,
	dwell: Option<(K, u64)>,
	on_icon: Option<K>,
	blocked: bool,
	suppressed: Option<K>,
}

impl<K> Default for TipMachine<K> {
	fn default() -> Self {
		TipMachine { shown: None, dwell: None, on_icon: None, blocked: false, suppressed: None }
	}
}

impl<K: Clone + PartialEq> TipMachine<K> {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn shown(&self) -> Option<&K> {
		self.shown.as_ref()
	}

	fn hide(&mut self) -> TipOutput<K> {

		self.dwell = None;
		if self.shown.take().is_some() { TipOutput::Hide } else { TipOutput::Nothing }

	}

	pub fn dismiss(&mut self) -> TipOutput<K> {

		self.on_icon = None;
		self.hide()

	}

	pub fn input(&mut self, NowMs: u64, Input: TipInput<K>) -> TipOutput<K> {
		match Input {
			TipInput::Block(On) => {
				self.blocked = On;
				if On { self.hide() } else { TipOutput::Nothing }
			}
			TipInput::Press => {
				self.suppressed = self.on_icon.clone();
				self.hide()
			}
			TipInput::Icon(K) => {
				self.on_icon = K.clone();
				if self.suppressed.is_some() && self.suppressed != K {
					self.suppressed = None;
				}
				if self.blocked {
					return TipOutput::Nothing;
				}
				match (self.shown.clone(), K) {
					(Some(Shown), Some(K)) => {
						if K == Shown {
							TipOutput::Nothing
						} else if self.suppressed.as_ref() == Some(&K) {
							self.hide()
						} else {
							self.shown = Some(K.clone());
							TipOutput::Swap(K)
						}
					}
					(Some(_), None) => self.hide(),
					(None, Some(K)) => {
						if self.suppressed.as_ref() == Some(&K) {
							self.dwell = None;
						} else if self.dwell.as_ref().map(|(D, _)| D) != Some(&K) {
							self.dwell = Some((K, NowMs));
						}
						TipOutput::Nothing
					}
					(None, None) => {
						self.dwell = None;
						TipOutput::Nothing
					}
				}
			}
		}
	}

	pub fn tick(&mut self, NowMs: u64) -> TipOutput<K> {

		if let Some((K, Since)) = self.dwell.clone()
			&& !self.blocked
			&& NowMs.saturating_sub(Since) >= DWELL_MS
		{
			self.dwell = None;
			self.shown = Some(K.clone());
			return TipOutput::Show(K);
		}
		TipOutput::Nothing

	}

	pub fn deadline(&self) -> Option<u64> {
		self.dwell.as_ref().filter(|_| !self.blocked).map(|(_, Since)| Since + DWELL_MS)
	}
}

pub const MAX_CHARS: usize = 200;
pub const MAX_W: f32 = 320.0;
pub const MIN_W: f32 = 48.0;
pub const PAD_X: f32 = 10.0;
pub const PAD_Y: f32 = 6.0;
pub const LINE_H: f32 = 16.0;
pub const GAP: f32 = 8.0;

pub fn clean(Raw: &str) -> String {

	let mut Out = String::with_capacity(Raw.len().min(MAX_CHARS * 2));
	let mut LastBlank = true;
	for C in Raw.replace("\r\n", "\n").replace('\r', "\n").chars() {
		let C = if C == '\n' { C } else if C.is_control() || C.is_whitespace() { ' ' } else { C };
		if C == ' ' {
			if !LastBlank {
				Out.push(' ');
			}
			LastBlank = true;
		} else {
			if C == '\n' && Out.ends_with(' ') {
				Out.pop();
			}
			Out.push(C);
			LastBlank = C == '\n';
		}
	}
	let T: String = Out.trim().chars().take(MAX_CHARS).collect();
	T.trim_end().to_string()

}

pub const MAX_TEXT_W: f32 = MAX_W - 2.0 * PAD_X;

pub fn size(TextW: f32, Lines: usize) -> (f32, f32) {

	let W = (TextW.ceil() + 1.0 + 2.0 * PAD_X).clamp(MIN_W, MAX_W);
	(W, 2.0 * PAD_Y + Lines.max(1) as f32 * LINE_H)

}

pub fn lines_in_height(Height: f32) -> usize {
	((Height + 0.5 - 2.0 * PAD_Y) / LINE_H).floor().max(1.0) as usize
}

pub fn rect(AnchorCenterX: i32, AnchorTop: i32, AnchorBottom: i32, Size: (f32, f32), Scale: f32, Work: Rect) -> Rect {

	let W = px(Size.0, Scale).clamp(1, Work.width().max(1));
	let H = px(Size.1, Scale).clamp(1, Work.height().max(1));
	let Gap = px(GAP, Scale);
	let Above = AnchorTop - Gap - H;
	let Top = if Above >= Work.top { Above } else { (AnchorBottom + Gap).min((Work.bottom - H).max(Work.top)) };
	let Left = (AnchorCenterX - W / 2).clamp(Work.left, (Work.right - W).max(Work.left));
	Rect::from_xywh(Left, Top, W, H)

}

pub fn pointer_off(Cursor: (i32, i32), Icon: Rect) -> bool {
	!Icon.contains(Cursor.0, Cursor.1)
}

#[cfg(test)]
mod tests {
	use super::*;

	type M = TipMachine<&'static str>;

	fn on(m: &mut M, T: u64, K: &'static str) -> TipOutput<&'static str> {
		m.input(T, TipInput::Icon(Some(K)))
	}
	fn off(m: &mut M, T: u64) -> TipOutput<&'static str> {
		m.input(T, TipInput::Icon(None))
	}

	#[test]
	fn resting_on_an_icon_opens_its_tip_after_400_ms_and_not_before() {

		let mut m = M::new();
		assert_eq!(on(&mut m, 1_000, "a"), TipOutput::Nothing);
		assert_eq!(m.deadline(), Some(1_400));
		assert_eq!(m.tick(1_399), TipOutput::Nothing);
		assert_eq!(m.tick(1_400), TipOutput::Show("a"));
		assert_eq!(m.shown(), Some(&"a"));
		assert_eq!(m.deadline(), None, "nothing waits while the pointer stays");
		assert_eq!(on(&mut m, 2_000, "a"), TipOutput::Nothing);

	}

	#[test]
	fn moving_on_before_the_dwell_starts_the_wait_again() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		assert_eq!(on(&mut m, 300, "b"), TipOutput::Nothing);
		assert_eq!(m.deadline(), Some(700), "the wait for b starts at 300");
		assert_eq!(m.tick(500), TipOutput::Nothing);
		assert_eq!(m.tick(700), TipOutput::Show("b"));
		let mut N = M::new();
		on(&mut N, 0, "a");
		off(&mut N, 100);
		assert_eq!(N.deadline(), None);
		assert_eq!(N.tick(1_000), TipOutput::Nothing);

	}

	#[test]
	fn an_open_tip_swaps_at_once_and_closes_at_once() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		assert_eq!(on(&mut m, 500, "b"), TipOutput::Swap("b"));
		assert_eq!(m.shown(), Some(&"b"));
		assert_eq!(off(&mut m, 600), TipOutput::Hide);
		assert_eq!(m.shown(), None);
		assert_eq!(on(&mut m, 700, "b"), TipOutput::Nothing);
		assert_eq!(m.deadline(), Some(1_100));

	}

	#[test]
	fn a_press_closes_the_tip_and_it_does_not_come_back_until_the_pointer_has_left_the_icon() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		assert_eq!(m.input(500, TipInput::Press), TipOutput::Hide);
		assert_eq!(on(&mut m, 600, "a"), TipOutput::Nothing);
		assert_eq!(m.deadline(), None);
		assert_eq!(m.tick(5_000), TipOutput::Nothing);
		off(&mut m, 700);
		on(&mut m, 800, "a");
		assert_eq!(m.deadline(), Some(1_200));

	}

	#[test]
	fn a_block_closes_it_and_keeps_it_from_opening() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		assert_eq!(m.input(500, TipInput::Block(true)), TipOutput::Hide);
		assert_eq!(on(&mut m, 600, "b"), TipOutput::Nothing);
		assert_eq!(m.deadline(), None, "blocked: no wait");
		assert_eq!(m.tick(9_000), TipOutput::Nothing);
		assert_eq!(m.input(1_000, TipInput::Block(false)), TipOutput::Nothing);
		on(&mut m, 1_100, "b");
		assert_eq!(m.deadline(), Some(1_500));

	}

	#[test]
	fn dismiss_closes_whatever_the_pointer_does() {

		let mut m = M::new();
		on(&mut m, 0, "a");
		m.tick(400);
		assert_eq!(m.dismiss(), TipOutput::Hide);
		assert_eq!(m.dismiss(), TipOutput::Nothing);
		assert_eq!(on(&mut m, 1_000, "a"), TipOutput::Nothing);
		assert_eq!(m.deadline(), Some(1_400));

	}

	#[test]
	fn a_tip_is_cleaned_before_it_is_shown() {

		assert_eq!(clean("  Posta \t  3 yeni ileti  "), "Posta 3 yeni ileti");
		assert_eq!(clean("a\r\nb\rc"), "a\nb\nc");
		assert_eq!(clean("a \n b"), "a\nb");
		assert_eq!(clean("a\u{7}b"), "a b", "a control character is a blank");
		assert_eq!(clean(""), "");
		assert_eq!(clean(" \n \t "), "");
		assert_eq!(clean(&"x".repeat(500)).chars().count(), MAX_CHARS);
		assert_eq!(clean("İstanbul ğ"), "İstanbul ğ");

	}

	#[test]
	fn the_window_is_as_wide_as_the_text_up_to_a_limit_and_as_tall_as_its_lines() {

		let (W, H) = size(70.4, 1);
		assert_eq!(W, 71.0 + 1.0 + 20.0, "the measured width, rounded up, a pixel more and the padding");
		assert_eq!(H, 12.0 + 16.0);
		let (W, H) = size(MAX_TEXT_W, 3);
		assert_eq!(W, MAX_W);
		assert_eq!(H, 12.0 + 16.0 * 3.0);
		assert_eq!(size(10.0, 6).1, 12.0 + 16.0 * 6.0);
		assert_eq!(size(0.0, 0), (MIN_W, 12.0 + 16.0));

	}

	#[test]
	fn the_tip_uses_the_lines_that_fit_after_placement() {

		let size = size(70.0, 6);
		assert_eq!(lines_in_height(size.1 - 0.4), 6);
		let Work = Rect::new(0, 0, 800, 112);
		let Placed = rect(400, 90, 108, size, 1.5, Work);
		assert_eq!(Placed.height(), Work.height());
		assert_eq!(lines_in_height(Placed.height() as f32 / 1.5), 3);

	}

	#[test]
	fn a_tip_over_the_strip_stays_clear_of_the_islands_top_edge() {

		let Work = Rect::new(0, 0, 2560, 1400);
		let FromCell = rect(2212, 1346, 1370, (100.0, 28.0), 1.0, Work);
		assert_eq!(FromCell.bottom, 1346 - 8);
		assert!(FromCell.bottom > 1334, "(this overlapped the island's top edge)");
		let FromIsland = rect(2212, 1334, 1370, (100.0, 28.0), 1.0, Work);
		assert_eq!(FromIsland.bottom, 1334 - 8, "measured from the island's top");

	}

	#[test]
	fn the_tip_sits_above_the_icon_centred_and_inside_the_screen() {

		let Work = Rect::new(0, 0, 2560, 1392);
		let R = rect(2212, 1346, 1370, (100.0, 28.0), 1.0, Work);
		assert_eq!((R.width(), R.height()), (100, 28));
		assert_eq!(R.bottom, 1346 - 8, "8 px above the icon");
		assert_eq!(R.left, 2212 - 50);
		let R = rect(2555, 1346, 1370, (100.0, 28.0), 1.0, Work);
		assert_eq!(R.right, 2560);
		let R = rect(3000, 2000, 2036, (100.0, 28.0), 1.5, Rect::new(0, 0, 3840, 2100));
		assert_eq!((R.width(), R.height(), R.bottom), (150, 42, 2000 - 12));

	}

	#[test]
	fn an_icon_at_the_top_of_the_screen_gets_its_tip_below_it() {

		let Work = Rect::new(0, 0, 800, 600);
		let R = rect(100, 4, 28, (100.0, 28.0), 1.0, Work);
		assert_eq!(R.top, 28 + 8);
		assert!(Work.covers(&R));
		let R = rect(100, 590, 600, (100.0, 28.0), 1.0, Rect::new(0, 0, 800, 600));
		assert!(Rect::new(0, 0, 800, 600).covers(&R), "{R:?}");

	}

	#[test]
	fn the_pointer_is_off_an_icon_outside_its_rectangle() {

		let Icon = Rect::new(2200, 1346, 2224, 1370);
		assert!(!pointer_off((2210, 1350), Icon));
		assert!(pointer_off((2224, 1350), Icon));
		assert!(pointer_off((2210, 1380), Icon));

	}
}

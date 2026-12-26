use super::layout::{Rect, px};
use super::tray_order::Dest;

pub const ICON: f32 = 16.0;
pub const CELL: f32 = 24.0;
pub const CELL_COMPACT: f32 = 18.0;

static COMPACT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub const fn cell_width_for(Compact: bool) -> f32 {
	if Compact { CELL_COMPACT } else { CELL }
}

pub fn set_compact(On: bool) -> bool {
	COMPACT.swap(On, std::sync::atomic::Ordering::Relaxed) != On
}

pub fn cell_w() -> f32 {
	cell_width_for(COMPACT.load(std::sync::atomic::Ordering::Relaxed))
}

pub const CELL_H2: f32 = 20.0;
static TWO_ROWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_two_rows(On: bool) -> bool {
	TWO_ROWS.swap(On, std::sync::atomic::Ordering::Relaxed) != On
}

pub fn rows() -> usize {
	if TWO_ROWS.load(std::sync::atomic::Ordering::Relaxed) { 2 } else { 1 }
}

pub const fn cell_height_for(Rows: usize) -> f32 {
	if Rows >= 2 { CELL_H2 } else { CELL }
}

pub const fn strip_height_for(Rows: usize) -> f32 {
	if Rows >= 2 { 2.0 * CELL_H2 } else { CELL }
}

pub fn strip_h() -> f32 {
	strip_height_for(rows())
}

pub const fn cols_for(N: usize, Rows: usize) -> usize {

	let R = if Rows == 0 { 1 } else { Rows };
	N.div_ceil(R)

}

pub fn cell_box_for(J: usize, Rows: usize, CellW: f32) -> [f32; 4] {

	let R = Rows.max(1);
	let H = cell_height_for(R);
	[(J / R) as f32 * CellW, (J % R) as f32 * H, CellW, H]

}

pub fn cell_box(J: usize) -> [f32; 4] {
	cell_box_for(J, rows(), cell_w())
}

pub fn chevron_x(Visible: usize) -> f32 {
	cols_for(Visible, rows()) as f32 * cell_w()
}
pub const CHEVRON_W: f32 = 24.0;
pub const MAX_STRIP_W: f32 = 240.0;
pub const SIDE_PAD: f32 = 8.0;
pub const SEP_GAP: f32 = 8.0;
pub const SEP_W: f32 = 1.0;

pub fn strip_limit(WorkWidth: f32) -> f32 {
	MAX_STRIP_W.min(WorkWidth * 0.25).max(CHEVRON_W)
}

pub const UNCAPPED: f32 = f32::INFINITY;

pub fn capacity(Limit: f32) -> usize {

	if Limit.is_infinite() {
		return usize::MAX;
	}
	((Limit - CHEVRON_W) / cell_w()).floor().max(0.0) as usize * rows()

}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
	pub visible: Vec<usize>,
	pub overflow: Vec<usize>,
	pub chevron: bool,
}

impl Layout {
	pub fn block_width(&self) -> f32 {
		cols_for(self.visible.len(), rows()) as f32 * cell_w() + if self.chevron { CHEVRON_W } else { 0.0 }
	}

	pub fn extra_width(&self) -> f32 {
		if self.chevron || !self.visible.is_empty() { self.block_width() + 2.0 * SEP_GAP + SEP_W } else { 0.0 }
	}
}

pub fn layout(All: &[usize], Hidden: &[bool], Limit: f32) -> Layout {

	if All.is_empty() {
		return Layout::default();
	}
	let IsHidden = |I: usize| Hidden.get(I).copied().unwrap_or(false);
	let Cap = capacity(Limit);
	let ShowAll = Limit.is_infinite();
	let Visible: Vec<usize> = All.iter().copied().filter(|&I| ShowAll || !IsHidden(I)).take(Cap).collect();
	let Overflow: Vec<usize> = if ShowAll {
		Vec::new()
	} else {
		All.iter().copied().filter(|&I| IsHidden(I) || !Visible.contains(&I)).collect()
	};
	let Chevron = !Overflow.is_empty();
	Layout { visible: Visible, overflow: Overflow, chevron: Chevron }

}

pub fn cell_rect(Glass: Rect, Scale: f32, J: usize) -> Rect {

	let R = rows();
	let (w, H) = (px(cell_w(), Scale), px(cell_height_for(R), Scale));
	let BlockTop = Glass.top + (Glass.height() - R as i32 * H) / 2;
	Rect::from_xywh(Glass.left + px(SIDE_PAD, Scale) + (J / R) as i32 * w, BlockTop + (J % R) as i32 * H, w, H)

}

pub fn chevron_rect(Glass: Rect, Scale: f32, Visible: usize) -> Rect {

	let H = px(CELL, Scale);
	let Left = Glass.left + px(SIDE_PAD, Scale) + cols_for(Visible, rows()) as i32 * px(cell_w(), Scale);
	Rect::from_xywh(Left, Glass.top + (Glass.height() - H) / 2, px(CHEVRON_W, Scale), H)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
	Strip(usize),
	Chevron,
	Island,
	Overflow,
	OverflowAt(usize),
	Nowhere,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
	pub glass: Rect,
	pub scale: f32,
	pub visible: usize,
	pub chevron: bool,
	pub overflow: Option<Rect>,
}

pub fn drop_target(G: &Geometry, Cursor: (i32, i32)) -> DropTarget {

	let (X, Y) = Cursor;
	if G.overflow.is_some_and(|R| R.contains(X, Y)) {
		return DropTarget::Overflow;
	}
	if Y < G.glass.top || Y >= G.glass.bottom {
		return DropTarget::Nowhere;
	}
	let Cell = px(cell_w(), G.scale).max(1);
	let Origin = G.glass.left + px(SIDE_PAD, G.scale);
	let rows = rows();
	let End = Origin + cols_for(G.visible, rows) as i32 * Cell;
	if X >= G.glass.left && X < End {
		let Raw = if rows == 1 {
			((X - Origin) as f32 / Cell as f32 + 0.5).floor().max(0.0) as usize
		} else {
			let BlockTop = G.glass.top + (G.glass.height() - px(strip_h(), G.scale)) / 2;
			let Col = ((X - Origin).max(0) / Cell) as usize;
			let Row = usize::from(Y >= BlockTop + px(CELL_H2, G.scale));
			let After = (X - Origin).max(0) % Cell > Cell / 2;
			Col * rows + Row + usize::from(After)
		};
		return DropTarget::Strip(Raw.min(G.visible));
	}
	if G.chevron && X >= End && X < End + px(CHEVRON_W, G.scale) {
		return DropTarget::Chevron;
	}
	if X >= G.glass.left && X < G.glass.right {
		return DropTarget::Island;
	}
	DropTarget::Nowhere

}

pub fn reorder_index(Src: Option<usize>, Raw: usize) -> usize {
	match Src {
		Some(S) if S < Raw => Raw - 1,
		_ => Raw,
	}
}

pub fn drop_move(Visible: &[usize], Icon: usize, InOverflow: bool, Target: DropTarget, Cap: usize) -> Option<(Dest, usize)> {
	match Target {
		DropTarget::Strip(Raw) => {
			let Src = Visible.iter().position(|&V| V == Icon);
			let At = reorder_index(Src, Raw);
			let At = if Src.is_none() && Cap > 0 { At.min(Cap - 1) } else { At };
			Some((Dest::Strip, At))
		}
		DropTarget::Overflow if InOverflow => None,
		DropTarget::Chevron | DropTarget::Island if InOverflow => {
			let At = Visible.len();
			Some((Dest::Strip, if Cap > 0 { At.min(Cap - 1) } else { At }))
		}
		DropTarget::Chevron | DropTarget::Overflow => Some((Dest::Hidden, usize::MAX)),
		DropTarget::OverflowAt(_) | DropTarget::Island | DropTarget::Nowhere => None,
	}
}

pub fn drop_move_in(Visible: &[usize], Overflow: &[usize], Icon: usize, Target: DropTarget, Cap: usize) -> Option<(Dest, usize)> {

	if let DropTarget::OverflowAt(Raw) = Target {
		return match Overflow.iter().position(|&O| O == Icon) {
			Some(Src) => {
				let At = reorder_index(Some(Src), Raw);
				(At != Src).then_some((Dest::Hidden, At))
			}
			None => Some((Dest::Hidden, Raw)),
		};
	}
	drop_move(Visible, Icon, Overflow.contains(&Icon), Target, Cap)

}

pub const OVF_CELL: f32 = 32.0;
pub const OVF_ICON: f32 = 20.0;
pub const OVF_PAD: f32 = 8.0;
pub const OVF_COLS: usize = 6;
pub const OVF_EMPTY_W: f32 = 232.0;
pub const OVF_EMPTY_H: f32 = 48.0;

pub fn picture_size(Wanted: f32, OwnPx: u32, Scale: f32) -> f32 {

	let Own = OwnPx as f32 / if Scale > 0.0 { Scale } else { 1.0 };
	if OwnPx > 0 && Own >= Wanted * 0.8 && Own <= Wanted * 1.25 { Own } else { Wanted }

}

#[cfg(test)]
mod picture_size_tests {
	use super::{ClickKind, PointerButton, asks_for_menu, keeps_panel_open, picture_size, pointer_click};

	#[test]
	fn a_compact_cell_is_narrower_and_still_holds_the_picture() {

		assert_eq!((super::cell_width_for(false), super::cell_width_for(true)), (super::CELL, super::CELL_COMPACT));
		assert!(super::CELL_COMPACT >= super::ICON + 2.0 && super::CELL_COMPACT < super::CELL);
		let Room = 240.0 - super::CHEVRON_W;
		assert_eq!(((Room / super::CELL) as usize, (Room / super::CELL_COMPACT) as usize), (9, 12));

	}

	#[test]
	fn only_the_right_button_asks_for_the_programs_menu() {

		assert!(asks_for_menu(ClickKind::Right));
		for Kind in [ClickKind::Left, ClickKind::LeftDouble, ClickKind::Middle, ClickKind::KeySelect, ClickKind::KeyContext] {
			assert!(!asks_for_menu(Kind), "{Kind:?} puts the panel away");
		}
		assert!(asks_for_menu(pointer_click(PointerButton::Right, 1)) && asks_for_menu(pointer_click(PointerButton::Right, 2)));

	}

	#[test]
	fn only_a_single_left_click_keeps_the_panel_up() {

		assert!(keeps_panel_open(pointer_click(PointerButton::Left, 1)));
		assert!(!keeps_panel_open(pointer_click(PointerButton::Left, 2)), "the double click is the choice");
		for Kind in [ClickKind::LeftDouble, ClickKind::Middle, ClickKind::KeySelect, ClickKind::KeyContext, ClickKind::Right] {
			assert!(!keeps_panel_open(Kind), "{Kind:?}");
		}

	}

	#[test]
	fn a_picture_close_to_its_place_is_drawn_at_its_own_pixels() {

		assert_eq!(picture_size(13.6, 16, 1.0), 16.0);
		assert_eq!(picture_size(16.0, 16, 1.0), 16.0);
		assert_eq!(picture_size(16.0, 24, 1.5), 16.0);
		assert_eq!(picture_size(13.6, 32, 1.0), 13.6);
		assert_eq!(picture_size(24.0, 16, 1.0), 24.0);
		assert_eq!(picture_size(16.0, 0, 1.0), 16.0);
		assert_eq!(picture_size(16.0, 16, 0.0), 16.0);

	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OvfLimits {
	pub max_w: f32,
	pub max_h: f32,
	pub min_w: f32,
}

impl OvfLimits {
	pub const UNBOUNDED: OvfLimits = OvfLimits { max_w: f32::MAX, max_h: f32::MAX, min_w: 0.0 };

	pub fn at_least(self, w: f32) -> OvfLimits {
		OvfLimits { min_w: if w.is_finite() { w.clamp(0.0, self.max_w) } else { 0.0 }, ..self }
	}

	fn slot(self, Cols: usize) -> f32 {
		OVF_CELL.max((self.min_w - 2.0 * OVF_PAD) / Cols.max(1) as f32)
	}

	pub fn for_work(WorkW: f32, WorkH: f32) -> OvfLimits {
		OvfLimits { max_w: (WorkW * 0.9).max(OVF_CELL + 2.0 * OVF_PAD), max_h: (WorkH * 0.75).max(OVF_CELL + 2.0 * OVF_PAD), min_w: 0.0 }
	}

	fn max_cols(self) -> usize {
		(((self.max_w - 2.0 * OVF_PAD) / OVF_CELL).floor().max(1.0)) as usize
	}

	fn fixed_cols(self) -> usize {
		if self.min_w <= 0.0 { 0 } else { ((((self.min_w - 2.0 * OVF_PAD) / OVF_CELL).floor().max(1.0)) as usize).min(self.max_cols()) }
	}

	fn max_rows(self) -> usize {
		(((self.max_h - 2.0 * OVF_PAD) / OVF_CELL).floor().max(1.0)) as usize
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OvfGrid {
	pub cols: usize,
	pub rows: usize,
	pub shown: usize,
}

pub fn ovf_grid(Count: usize, Limits: OvfLimits) -> OvfGrid {

	if Count == 0 {
		return OvfGrid { cols: 0, rows: 0, shown: 0 };
	}
	let (MaxCols, MaxRows) = (Limits.max_cols(), Limits.max_rows());
	let Fixed = Limits.fixed_cols();
	let (BaseRows, BaseCols) = if Fixed > 0 {
		(Count.div_ceil(Fixed), Fixed)
	} else {
		let Rows = Count.div_ceil(OVF_COLS);
		(Rows, Count.div_ceil(Rows))
	};
	if BaseRows <= MaxRows && BaseCols <= MaxCols {
		return OvfGrid { cols: BaseCols, rows: BaseRows, shown: Count };
	}
	let mut Cols = BaseCols.min(MaxCols);
	while Count.div_ceil(Cols) > MaxRows && Cols < MaxCols {
		Cols += 1;
	}
	let Rows = Count.div_ceil(Cols).min(MaxRows);
	OvfGrid { cols: Cols, rows: Rows, shown: (Cols * Rows).min(Count) }

}

pub fn ovf_dims(Count: usize) -> (usize, usize) {

	let G = ovf_grid(Count, OvfLimits::UNBOUNDED);
	(G.cols, G.rows)

}

pub fn ovf_size(Count: usize) -> (f32, f32) {
	ovf_size_in(Count, OvfLimits::UNBOUNDED)
}

pub fn ovf_size_in(Count: usize, Limits: OvfLimits) -> (f32, f32) {

	if Count == 0 {
		return (OVF_EMPTY_W.max(Limits.min_w), OVF_EMPTY_H + 2.0 * OVF_PAD);
	}
	let G = ovf_grid(Count, Limits);
	(2.0 * OVF_PAD + G.cols as f32 * Limits.slot(G.cols), 2.0 * OVF_PAD + G.rows as f32 * OVF_CELL)

}

pub fn ovf_cell(Count: usize, I: usize) -> [f32; 4] {
	ovf_cell_in(Count, I, OvfLimits::UNBOUNDED)
}

pub fn ovf_cell_in(Count: usize, I: usize, Limits: OvfLimits) -> [f32; 4] {

	let Cols = ovf_grid(Count, Limits).cols.max(1);
	let Slot = Limits.slot(Cols);
	[OVF_PAD + (I % Cols) as f32 * Slot + (Slot - OVF_CELL) / 2.0, OVF_PAD + (I / Cols) as f32 * OVF_CELL, OVF_CELL, OVF_CELL]

}

pub fn ovf_drop_slot(rect: Rect, Scale: f32, Total: usize, Limits: OvfLimits, Cursor: (i32, i32)) -> usize {

	let G = ovf_grid(Total, Limits);
	if G.shown == 0 || G.cols == 0 || G.rows == 0 {
		return 0;
	}
	let S = Scale.max(0.5);
	let Lx = (Cursor.0 - rect.left) as f32 / S;
	let Ly = (Cursor.1 - rect.top) as f32 / S;
	let Slot = Limits.slot(G.cols).max(1.0);
	let Col = ((Lx - OVF_PAD) / Slot).floor().clamp(0.0, (G.cols - 1) as f32) as usize;
	let Row = ((Ly - OVF_PAD) / OVF_CELL).floor().clamp(0.0, (G.rows - 1) as f32) as usize;
	let InCol = (Lx - OVF_PAD) - Col as f32 * Slot;
	let After = usize::from(InCol > Slot * 0.5);
	(Row * G.cols + Col + After).min(G.shown)

}

#[cfg(test)]
mod ovf_width_tests {
	use super::*;

	#[test]
	fn a_panel_as_wide_as_its_island_has_fixed_columns_and_grows_in_height() {

		let Limits = OvfLimits::for_work(2560.0, 1392.0).at_least(226.0);
		let Cols = 6;
		let mut LastH = 0.0;
		for Count in [1usize, 2, 3, 5, 6, 8, 11, 30] {
			let (w, H) = ovf_size_in(Count, Limits);
			let G = ovf_grid(Count, Limits);
			assert_eq!((G.cols, G.rows, G.shown), (Cols, Count.div_ceil(Cols), Count), "{Count}");
			assert!((w - 226.0).abs() < 0.01, "{Count}: the width is the island's, {w}");
			assert_eq!(H, 2.0 * OVF_PAD + G.rows as f32 * OVF_CELL);
			assert!(H >= LastH, "more icons never make it lower");
			LastH = H;
			for I in 0..Count {
				let [X, Y, Cw, Ch] = ovf_cell_in(Count, I, Limits);
				assert_eq!((Cw, Ch), (OVF_CELL, OVF_CELL), "a cell keeps its size");
				assert_eq!([X, Y, Cw, Ch], ovf_cell_in(30, I, Limits), "{Count}: cell {I}");
				assert!(X >= OVF_PAD - 0.01 && X + Cw <= w - OVF_PAD + 0.01 && Y >= OVF_PAD && Y + Ch <= H - OVF_PAD + 0.01, "{Count}: cell {I}");
			}
		}
		let (First, Last) = (ovf_cell_in(8, 0, Limits), ovf_cell_in(8, Cols - 1, Limits));
		assert!((First[0] - (226.0 - (Last[0] + Last[2]))).abs() < 0.01);
		let Free = OvfLimits::for_work(2560.0, 1392.0);
		assert_eq!((ovf_grid(8, Free).cols, ovf_grid(8, Free).rows), (4, 2));
		assert_eq!(ovf_cell_in(8, 5, Free), [OVF_PAD + OVF_CELL, OVF_PAD + OVF_CELL, OVF_CELL, OVF_CELL]);
		assert_eq!(ovf_grid(3, Free.at_least(30.0)).cols, 1);
		assert_eq!(ovf_size_in(0, Limits).0, OVF_EMPTY_W.max(226.0));
		assert_eq!(ovf_size_in(0, OvfLimits::UNBOUNDED).0, OVF_EMPTY_W);
		assert_eq!(OvfLimits::for_work(800.0, 600.0).at_least(f32::NAN).min_w, 0.0);

	}
}

pub fn ovf_hit(Count: usize, X: f32, Y: f32) -> Option<usize> {
	(0..Count).find(|&I| {
		let [Cx, Cy, w, H] = ovf_cell(Count, I);
		X >= Cx && X < Cx + w && Y >= Cy && Y < Cy + H
	})
}

pub const OVF_TITLE_PX: f32 = 13.0;
pub const OVF_HINT_PX: f32 = 12.0;
pub const OVF_TITLE_LINE: f32 = 18.0;
pub const OVF_HINT_LINE: f32 = 16.0;
pub const OVF_EMPTY_VPAD: f32 = 12.0;
pub const OVF_EMPTY_GAP: f32 = 2.0;

pub fn text_width(Text: &str, Px: f32) -> f32 {
	Text.chars()
		.map(|c| {
			let Em = match c {
				' ' => 0.30,
				'i' | 'ı' | 'l' | 'j' | 'I' | '\'' | '.' | ',' | ';' | ':' | '!' | '|' | '(' | ')' | '[' | ']' | 't' | 'f' | 'r' | '1' => 0.40,
				'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.95,
				'0'..='9' => 0.58,
				c if c.is_uppercase() => 0.70,
				c if (c as u32) >= 0x2E80 => 1.05,
				_ => 0.58,
			};
			Em * Px
		})
		.sum()
}

pub fn wrap_text(Text: &str, Px: f32, MaxW: f32) -> Vec<String> {

	let mut Lines: Vec<String> = Vec::new();
	let mut Line = String::new();
	for Word in Text.split_whitespace() {
		let Candidate = if Line.is_empty() { Word.to_string() } else { format!("{Line} {Word}") };
		if text_width(&Candidate, Px) <= MaxW {
			Line = Candidate;
			continue;
		}
		if !Line.is_empty() {
			Lines.push(std::mem::take(&mut Line));
		}
		let mut Piece = String::new();
		for Ch in Word.chars() {
			let mut Next = Piece.clone();
			Next.push(Ch);
			if !Piece.is_empty() && text_width(&Next, Px) > MaxW {
				Lines.push(std::mem::take(&mut Piece));
			}
			Piece.push(Ch);
		}
		Line = Piece;
	}
	if !Line.is_empty() || Lines.is_empty() {
		Lines.push(Line);
	}
	Lines

}

#[derive(Clone, Debug, PartialEq)]
pub struct EmptyPanel {
	pub title: Vec<String>,
	pub hint: Vec<String>,
	pub size: (f32, f32),
}

pub fn ovf_empty(Title: &str, Hint: &str) -> EmptyPanel {

	let Inner = OVF_EMPTY_W - 2.0 * OVF_PAD;
	let Title = wrap_text(Title, OVF_TITLE_PX, Inner);
	let Hint = wrap_text(Hint, OVF_HINT_PX, Inner);
	let H = 2.0 * OVF_EMPTY_VPAD + Title.len() as f32 * OVF_TITLE_LINE + OVF_EMPTY_GAP + Hint.len() as f32 * OVF_HINT_LINE;
	EmptyPanel { title: Title, hint: Hint, size: (OVF_EMPTY_W, H) }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
	Left,
	Right,
	Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickKind {
	Left,
	LeftDouble,
	Right,
	Middle,
	KeySelect,
	KeyContext,
	HoverIn,
	HoverMove,
	HoverOut,
}

pub fn pointer_click(Button: PointerButton, ClickCount: usize) -> ClickKind {
	match Button {
		PointerButton::Left if ClickCount >= 2 && ClickCount.is_multiple_of(2) => ClickKind::LeftDouble,
		PointerButton::Left => ClickKind::Left,
		PointerButton::Right => ClickKind::Right,
		PointerButton::Middle => ClickKind::Middle,
	}
}

pub fn asks_for_menu(Kind: ClickKind) -> bool {
	Kind == ClickKind::Right
}

pub fn keeps_panel_open(Kind: ClickKind) -> bool {
	Kind == ClickKind::Left
}

pub const DRAG_START: f32 = 4.0;

pub fn moved_enough(From: (i32, i32), To: (i32, i32), Scale: f32) -> bool {

	let Limit = px(DRAG_START, Scale).max(1);
	(To.0 - From.0).abs() >= Limit || (To.1 - From.1).abs() >= Limit

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Press {
	pub button: PointerButton,
	pub count: usize,
	pub at: (i32, i32),
	pub dragging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
	Idle,
	DragBegan,
	DragMove,
	Released { dragged: bool },
}

pub fn step(P: &mut Press, Cursor: (i32, i32), Down: bool, Scale: f32) -> Step {

	if !Down {
		return Step::Released { dragged: P.dragging };
	}
	if P.dragging {
		return Step::DragMove;
	}
	if P.button == PointerButton::Left && moved_enough(P.at, Cursor, Scale) {
		P.dragging = true;
		return Step::DragBegan;
	}
	Step::Idle

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
	Left,
	Right,
	Up,
	Down,
	Home,
	End,
	Tab,
	ShiftTab,
	Activate,
	Menu,
	Escape,
}

pub fn nav_key(Key: &str, Shift: bool, Ctrl: bool, Alt: bool) -> Option<NavKey> {

	if Ctrl || Alt {
		return None;
	}
	Some(match Key {
		"left" => NavKey::Left,
		"right" => NavKey::Right,
		"up" => NavKey::Up,
		"down" => NavKey::Down,
		"home" => NavKey::Home,
		"end" => NavKey::End,
		"tab" if Shift => NavKey::ShiftTab,
		"tab" => NavKey::Tab,
		"enter" | "space" => NavKey::Activate,
		"menu" => NavKey::Menu,
		"f10" if Shift => NavKey::Menu,
		"escape" => NavKey::Escape,
		_ => return None,
	})

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripOutcome {
	Stay,
	Moved(usize),
	Click(ClickKind, usize),
	ToggleOverflow,
	Leave,
}

pub fn stops(Visible: usize, Chevron: bool) -> usize {
	Visible + usize::from(Chevron)
}

pub fn strip_nav(Key: NavKey, Cursor: usize, Visible: usize, Chevron: bool) -> StripOutcome {

	let N = stops(Visible, Chevron);
	if N == 0 {
		return if Key == NavKey::Escape || Key == NavKey::Tab || Key == NavKey::ShiftTab { StripOutcome::Leave } else { StripOutcome::Stay };
	}
	let Cursor = Cursor.min(N - 1);
	let OnIcon = Cursor < Visible;
	match Key {
		NavKey::Left if Cursor > 0 => StripOutcome::Moved(Cursor - 1),
		NavKey::Right if Cursor + 1 < N => StripOutcome::Moved(Cursor + 1),
		NavKey::Home if Cursor > 0 => StripOutcome::Moved(0),
		NavKey::End if Cursor + 1 < N => StripOutcome::Moved(N - 1),
		NavKey::Tab if Cursor + 1 < N => StripOutcome::Moved(Cursor + 1),
		NavKey::ShiftTab if Cursor > 0 => StripOutcome::Moved(Cursor - 1),
		NavKey::Tab | NavKey::ShiftTab | NavKey::Escape => StripOutcome::Leave,
		NavKey::Activate if OnIcon => StripOutcome::Click(ClickKind::KeySelect, Cursor),
		NavKey::Menu if OnIcon => StripOutcome::Click(ClickKind::KeyContext, Cursor),
		NavKey::Activate | NavKey::Menu => StripOutcome::ToggleOverflow,
		_ => StripOutcome::Stay,
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridOutcome {
	Stay,
	Moved(usize),
	Click(ClickKind, usize),
	Close,
}

pub fn grid_nav(Key: NavKey, Cursor: Option<usize>, Count: usize, Cols: usize) -> GridOutcome {

	if Key == NavKey::Escape {
		return GridOutcome::Close;
	}
	if Count == 0 {
		return GridOutcome::Stay;
	}
	let Cols = Cols.max(1);
	let Some(c) = Cursor.map(|c| c.min(Count - 1)) else {
		return match Key {
			NavKey::End | NavKey::ShiftTab => GridOutcome::Moved(Count - 1),
			NavKey::Left | NavKey::Right | NavKey::Up | NavKey::Down | NavKey::Home | NavKey::Tab => GridOutcome::Moved(0),
			_ => GridOutcome::Stay,
		};
	};
	match Key {
		NavKey::Left if c > 0 => GridOutcome::Moved(c - 1),
		NavKey::Right if c + 1 < Count => GridOutcome::Moved(c + 1),
		NavKey::Up if c >= Cols => GridOutcome::Moved(c - Cols),
		NavKey::Down if c + Cols < Count => GridOutcome::Moved(c + Cols),
		NavKey::Down if c / Cols + 1 < Count.div_ceil(Cols) => GridOutcome::Moved(Count - 1),
		NavKey::Home => GridOutcome::Moved(0),
		NavKey::End => GridOutcome::Moved(Count - 1),
		NavKey::Tab => GridOutcome::Moved((c + 1) % Count),
		NavKey::ShiftTab => GridOutcome::Moved((c + Count - 1) % Count),
		NavKey::Activate => GridOutcome::Click(ClickKind::KeySelect, c),
		NavKey::Menu => GridOutcome::Click(ClickKind::KeyContext, c),
		_ => GridOutcome::Stay,
	}

}

pub fn rgba_to_bgra(Rgba: &[u8]) -> Vec<u8> {

	let mut Out = Vec::with_capacity(Rgba.len() - Rgba.len() % 4);
	for P in Rgba.as_chunks::<4>().0 {
		Out.extend_from_slice(&[P[2], P[1], P[0], P[3]]);
	}
	Out

}

pub fn take_keyboard(Hwnd: isize) -> bool {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};
	if Hwnd == 0 {
		return false;
	}
	let H = HWND(Hwnd as *mut _);
	unsafe {
		let _ = SetForegroundWindow(H);
		GetForegroundWindow() == H
	}

}

#[cfg(test)]
mod tests {

	#[test]
	fn two_rows_fill_column_by_column_and_take_half_the_width() {

		assert_eq!(super::cols_for(5, 2), 3);
		assert_eq!(super::cols_for(5, 1), 5);
		assert_eq!(super::cell_box_for(0, 2, 24.0), [0.0, 0.0, 24.0, super::CELL_H2]);
		assert_eq!(super::cell_box_for(1, 2, 24.0), [0.0, super::CELL_H2, 24.0, super::CELL_H2], "the second icon under the first");
		assert_eq!(super::cell_box_for(2, 2, 24.0), [24.0, 0.0, 24.0, super::CELL_H2]);
		assert_eq!(super::cell_box_for(3, 1, 18.0), [54.0, 0.0, 18.0, super::CELL]);
		assert!(super::strip_height_for(2) <= crate::dock::layout::SIDE_HEIGHT, "two rows fit the island");
		assert!(super::CELL_H2 >= super::ICON + 2.0);

	}

	use super::*;

	fn ids(N: usize) -> Vec<usize> {
		(0..N).collect()
	}

	#[test]
	fn no_icons_no_strip() {

		let L = layout(&[], &[], 240.0);
		assert_eq!(L, Layout::default());
		assert_eq!(L.extra_width(), 0.0);
		assert_eq!(L.block_width(), 0.0);

	}

	#[test]
	fn a_few_icons_all_fit_and_nothing_waits_behind_a_chevron() {

		let L = layout(&ids(3), &[false; 3], 240.0);
		assert_eq!(L.visible, vec![0, 1, 2]);
		assert!(L.overflow.is_empty());
		assert!(!L.chevron, "the panel holds nothing: there is no chevron");
		assert_eq!(L.block_width(), 3.0 * 24.0);
		assert_eq!(L.extra_width(), 72.0 + 8.0 + 1.0 + 8.0);

	}

	#[test]
	fn what_does_not_fit_goes_to_the_overflow_from_the_end() {

		let L = layout(&ids(12), &[false; 12], 240.0);
		assert_eq!(L.visible, (0..9).collect::<Vec<_>>());
		assert_eq!(L.overflow, vec![9, 10, 11]);
		assert!(L.block_width() <= 240.0);
		assert_eq!(layout(&ids(9), &[false; 9], 240.0).overflow, Vec::<usize>::new());
		assert_eq!(layout(&ids(10), &[false; 10], 240.0).overflow, vec![9]);

	}

	#[test]
	fn the_icons_the_user_hid_are_in_the_overflow_in_the_users_order() {

		let mut Hidden = vec![false; 5];
		Hidden[1] = true;
		Hidden[3] = true;
		let All = vec![4, 3, 2, 1, 0];
		let L = layout(&All, &Hidden, 240.0);
		assert_eq!(L.visible, vec![4, 2, 0]);
		assert_eq!(L.overflow, vec![3, 1]);

	}

	#[test]
	fn hidden_and_too_many_together() {

		let mut Hidden = vec![false; 14];
		Hidden[0] = true;
		let L = layout(&ids(14), &Hidden, 240.0);
		assert_eq!(L.visible, (1..10).collect::<Vec<_>>());
		assert_eq!(L.overflow, vec![0, 10, 11, 12, 13], "in the user's order, hidden and cut alike");

	}

	#[test]
	fn a_narrow_limit_leaves_the_chevron_alone() {

		let L = layout(&ids(4), &[false; 4], 24.0);
		assert!(L.visible.is_empty());
		assert_eq!(L.overflow, vec![0, 1, 2, 3]);
		assert!(L.chevron);
		assert_eq!(L.block_width(), 24.0);
		assert!(layout(&ids(2), &[false; 2], 5.0).visible.is_empty());

	}

	#[test]
	fn the_limit_is_a_quarter_of_the_screen_but_never_more_than_the_cap() {

		assert_eq!(strip_limit(2560.0), MAX_STRIP_W);
		assert_eq!(strip_limit(1280.0), 240.0);
		assert_eq!(strip_limit(800.0), 200.0);
		assert_eq!(strip_limit(40.0), CHEVRON_W, "never below the chevron");

	}

	#[test]
	fn the_uncapped_limit_holds_every_icon_and_nothing_goes_to_the_overflow() {

		assert_eq!(capacity(MAX_STRIP_W), 9);
		assert_eq!(layout(&ids(12), &[false; 12], MAX_STRIP_W).overflow, vec![9, 10, 11]);
		let L = layout(&ids(12), &[false; 12], UNCAPPED);
		assert_eq!(L.visible, ids(12));
		assert!(L.overflow.is_empty());
		assert!(!L.chevron);
		assert_eq!(L.block_width(), 12.0 * CELL);
		assert_eq!(L.extra_width(), 12.0 * CELL + 2.0 * SEP_GAP + SEP_W);
		let mut Hidden = vec![false; 12];
		Hidden[3] = true;
		let L = layout(&ids(12), &Hidden, UNCAPPED);
		assert_eq!(L.visible, ids(12));
		assert!(L.overflow.is_empty());
		assert!(!L.chevron);
		assert_eq!(layout(&[], &[], UNCAPPED), Layout::default());

	}

	fn glass() -> Rect {
		Rect::new(2148, 1334, 2548, 1382)
	}

	#[test]
	fn cells_stand_after_the_islands_padding_centred_in_its_height() {

		let R = cell_rect(glass(), 1.0, 0);
		assert_eq!(R, Rect::new(2156, 1346, 2180, 1370));
		assert_eq!(cell_rect(glass(), 1.0, 3).left, 2156 + 72);
		let c = chevron_rect(glass(), 1.0, 3);
		assert_eq!((c.left, c.width(), c.height()), (2156 + 72, 24, 24));
		let G = Rect::new(3000, 2000, 3600, 2072);
		let R = cell_rect(G, 1.5, 2);
		assert_eq!((R.left, R.top, R.width()), (3000 + 12 + 72, 2000 + 18, 36));

	}

	fn geometry(Visible: usize, Overflow: Option<Rect>) -> Geometry {
		Geometry { glass: glass(), scale: 1.0, visible: Visible, chevron: true, overflow: Overflow }
	}

	#[test]
	fn a_drop_in_the_strip_goes_to_the_nearer_gap() {

		let G = geometry(4, None);
		let Origin = 2156;
		assert_eq!(drop_target(&G, (Origin, 1350)), DropTarget::Strip(0));
		assert_eq!(drop_target(&G, (Origin + 11, 1350)), DropTarget::Strip(0), "left half of the first cell");
		assert_eq!(drop_target(&G, (Origin + 12, 1350)), DropTarget::Strip(1), "right half of the first cell");
		assert_eq!(drop_target(&G, (Origin + 60, 1350)), DropTarget::Strip(3));
		assert_eq!(drop_target(&G, (Origin + 95, 1350)), DropTarget::Strip(4), "the right half of the last cell: the end");
		assert_eq!(drop_target(&G, (2150, 1350)), DropTarget::Strip(0));

	}

	#[test]
	fn the_chevron_and_the_rest_of_the_island_take_a_drop() {

		let G = geometry(4, None);
		let End = 2156 + 96;
		assert_eq!(drop_target(&G, (End, 1350)), DropTarget::Chevron);
		assert_eq!(drop_target(&G, (End + 23, 1350)), DropTarget::Chevron);
		assert_eq!(drop_target(&G, (End + 24, 1350)), DropTarget::Island, "the separator and the symbols");
		assert_eq!(drop_target(&G, (End + 200, 1350)), DropTarget::Island);
		assert_eq!(drop_target(&G, (G.glass.right - 1, 1350)), DropTarget::Island, "the clock");
		assert_eq!(drop_target(&G, (G.glass.right, 1350)), DropTarget::Nowhere, "right of the island");
		assert_eq!(drop_target(&G, (2160, 1300)), DropTarget::Nowhere);
		assert_eq!(drop_target(&G, (2160, 1382)), DropTarget::Nowhere);
		assert_eq!(drop_target(&G, (2100, 1350)), DropTarget::Nowhere);

	}

	#[test]
	fn with_no_chevron_the_place_after_the_strip_is_the_island() {

		let G = Geometry { chevron: false, ..geometry(2, None) };
		assert_eq!(drop_target(&G, (2156 + 48, 1350)), DropTarget::Island);

	}

	#[test]
	fn the_open_overflow_panel_takes_a_drop_into_the_overflow() {

		let Panel = Rect::new(2300, 1100, 2548, 1326);
		let G = geometry(3, Some(Panel));
		assert_eq!(drop_target(&G, (2400, 1200)), DropTarget::Overflow);
		assert_eq!(drop_target(&G, (2299, 1200)), DropTarget::Nowhere);
		assert_eq!(drop_target(&G, (2160, 1350)), DropTarget::Strip(0));

	}

	#[test]
	fn dragging_an_icon_to_another_gap_is_a_move_of_the_right_size() {

		assert_eq!(reorder_index(Some(0), 2), 1);
		assert_eq!(reorder_index(Some(3), 1), 1);
		assert_eq!(reorder_index(Some(1), 1), 1);
		assert_eq!(reorder_index(Some(1), 2), 1);
		assert_eq!(reorder_index(None, 2), 2);
		assert_eq!(reorder_index(Some(0), 4), 3);

	}

	#[test]
	fn a_drop_says_where_the_icon_goes() {

		assert_eq!(drop_move(&[5, 7, 9], 5, false, DropTarget::Strip(2), 9), Some((Dest::Strip, 1)));
		assert_eq!(drop_move(&[5, 7, 9], 9, false, DropTarget::Strip(0), 9), Some((Dest::Strip, 0)));
		assert_eq!(drop_move(&[5, 7, 9], 2, true, DropTarget::Strip(1), 9), Some((Dest::Strip, 1)));
		assert_eq!(drop_move(&[5, 7, 9], 7, false, DropTarget::Chevron, 9), Some((Dest::Hidden, usize::MAX)));
		assert_eq!(drop_move(&[5, 7, 9], 7, false, DropTarget::Overflow, 9), Some((Dest::Hidden, usize::MAX)));
		assert_eq!(drop_move(&[5, 7, 9], 7, false, DropTarget::Nowhere, 9), None);
		assert_eq!(drop_move(&[5, 7, 9], 2, true, DropTarget::Overflow, 9), None);
		assert_eq!(drop_move(&[5, 7, 9], 2, true, DropTarget::Chevron, 9), Some((Dest::Strip, 3)));
		assert_eq!(drop_move(&[], 4, true, DropTarget::Chevron, 6), Some((Dest::Strip, 0)));
		assert_eq!(drop_move(&[1, 2, 3], 4, true, DropTarget::Chevron, 3), Some((Dest::Strip, 2)), "a full strip: the last place");
		assert_eq!(drop_move(&[5, 7, 9], 2, true, DropTarget::Island, 9), Some((Dest::Strip, 3)));
		assert_eq!(drop_move(&[], 4, true, DropTarget::Island, 6), Some((Dest::Strip, 0)));
		assert_eq!(drop_move(&[1, 2, 3], 4, true, DropTarget::Island, 3), Some((Dest::Strip, 2)));
		assert_eq!(drop_move(&[5, 7, 9], 7, false, DropTarget::Island, 9), None);

	}

	#[test]
	fn overflow_icons_can_be_reordered_and_strip_icons_insert_at_the_chosen_gap() {

		let Vis = [0, 1];
		let Ovf = [2, 3, 4, 5];
		assert_eq!(drop_move_in(&Vis, &Ovf, 2, DropTarget::OverflowAt(3), 9), Some((Dest::Hidden, 2)));
		assert_eq!(drop_move_in(&Vis, &Ovf, 5, DropTarget::OverflowAt(0), 9), Some((Dest::Hidden, 0)));
		assert_eq!(drop_move_in(&Vis, &Ovf, 3, DropTarget::OverflowAt(1), 9), None);
		assert_eq!(drop_move_in(&Vis, &Ovf, 3, DropTarget::OverflowAt(2), 9), None);
		assert_eq!(drop_move_in(&Vis, &Ovf, 0, DropTarget::OverflowAt(1), 9), Some((Dest::Hidden, 1)));

		let Limits = OvfLimits::UNBOUNDED;
		let (w, H) = ovf_size_in(8, Limits);
		let rect = Rect::new(100, 200, 100 + w as i32, 200 + H as i32);
		assert_eq!(ovf_drop_slot(rect, 1.0, 8, Limits, (100 + 10, 200 + 16)), 0);
		assert_eq!(ovf_drop_slot(rect, 1.0, 8, Limits, (100 + 30, 200 + 16)), 1);
		assert_eq!(ovf_drop_slot(rect, 1.0, 8, Limits, (100 + w as i32 - 10, 200 + H as i32 - 12)), 8);
		assert_eq!(ovf_drop_slot(rect, 1.0, 0, Limits, (120, 220)), 0);

	}

	#[test]
	fn an_icon_let_go_on_the_end_gap_of_a_full_strip_becomes_its_last_cell() {

		let Cap = capacity(MAX_STRIP_W);
		assert_eq!(Cap, 9);
		let Shown: Vec<usize> = (0..9).collect();
		assert_eq!(drop_move(&Shown, 10, true, DropTarget::Strip(9), Cap), Some((Dest::Strip, 8)));
		assert_eq!(drop_move(&Shown, 10, true, DropTarget::Strip(9), usize::MAX), Some((Dest::Strip, 9)));
		assert_eq!(drop_move(&Shown[..4], 10, true, DropTarget::Strip(4), Cap), Some((Dest::Strip, 4)));
		assert_eq!(drop_move(&Shown, 2, false, DropTarget::Strip(9), Cap), Some((Dest::Strip, 8)));
		assert_eq!(drop_move(&[], 3, true, DropTarget::Strip(0), 0), Some((Dest::Strip, 0)));

	}

	#[test]
	fn the_panel_wraps_into_even_rows() {

		assert_eq!(ovf_dims(0), (0, 0));
		assert_eq!(ovf_dims(1), (1, 1));
		assert_eq!(ovf_dims(6), (6, 1));
		assert_eq!(ovf_dims(7), (4, 2), "4 and 3, not 6 and 1");
		assert_eq!(ovf_dims(12), (6, 2));
		assert_eq!(ovf_dims(13), (5, 3));
		for N in 1..60 {
			let (c, R) = ovf_dims(N);
			assert!(c <= OVF_COLS && c * R >= N && (R - 1) * c < N, "{N}: {c} x {R}");
		}

	}

	#[test]
	fn the_panels_size_follows_its_cells() {

		assert_eq!(ovf_size(1), (2.0 * 8.0 + OVF_CELL, 2.0 * 8.0 + OVF_CELL));
		assert_eq!(ovf_size(7), (16.0 + 4.0 * OVF_CELL, 16.0 + 2.0 * OVF_CELL));
		let (w, H) = ovf_size(0);
		assert!(w > 100.0 && H > 40.0, "room for the one line that explains");

	}

	#[test]
	fn a_cell_of_the_panel_is_found_by_its_place() {

		assert_eq!(ovf_cell(7, 0), [8.0, 8.0, OVF_CELL, OVF_CELL]);
		assert_eq!(ovf_cell(7, 4), [8.0, 8.0 + OVF_CELL, OVF_CELL, OVF_CELL], "the second row starts again at the left");
		assert_eq!(ovf_hit(7, 10.0, 10.0), Some(0));
		assert_eq!(ovf_hit(7, 8.0 + 3.0 * OVF_CELL + 5.0, 10.0), Some(3));
		assert_eq!(ovf_hit(7, 10.0, 8.0 + OVF_CELL + 7.0), Some(4));
		assert_eq!(ovf_hit(7, 8.0 + 3.0 * OVF_CELL + 5.0, 8.0 + OVF_CELL + 7.0), None, "the last row has three cells; this is past the 7th");
		assert_eq!(ovf_hit(7, 2.0, 2.0), None, "the panel's padding");
		assert_eq!(ovf_hit(0, 10.0, 10.0), None);

	}

	#[test]
	fn one_nine_and_thirty_icons_in_the_panel() {

		let Big = OvfLimits::for_work(2560.0, 1392.0);
		let G1 = ovf_grid(1, Big);
		assert_eq!((G1.cols, G1.rows, G1.shown), (1, 1, 1));
		assert_eq!(ovf_size_in(1, Big), (16.0 + OVF_CELL, 16.0 + OVF_CELL));
		let G9 = ovf_grid(9, Big);
		assert_eq!((G9.cols, G9.rows, G9.shown), (5, 2, 9), "5 and 4, not 6 and 3");
		assert_eq!(ovf_size_in(9, Big), (16.0 + 5.0 * OVF_CELL, 16.0 + 2.0 * OVF_CELL));
		let G30 = ovf_grid(30, Big);
		assert_eq!((G30.cols, G30.rows, G30.shown), (6, 5, 30));
		assert_eq!(ovf_size_in(30, Big), (16.0 + 6.0 * OVF_CELL, 16.0 + 5.0 * OVF_CELL));
		let (w, H) = ovf_size_in(30, Big);
		for I in 0..30 {
			let [X, Y, Cw, Ch] = ovf_cell_in(30, I, Big);
			assert!(X >= OVF_PAD && Y >= OVF_PAD && X + Cw <= w - OVF_PAD && Y + Ch <= H - OVF_PAD, "cell {I}");
		}
		assert_eq!(ovf_cell_in(30, 29, Big), [8.0 + 5.0 * OVF_CELL, 8.0 + 4.0 * OVF_CELL, OVF_CELL, OVF_CELL]);

	}

	#[test]
	fn a_small_screen_gets_a_wider_panel_not_a_taller_one() {

		let Lim = OvfLimits::for_work(1366.0, 728.0);
		let G = ovf_grid(30, Lim);
		assert_eq!((G.cols, G.rows, G.shown), (6, 5, 30), "30 still fit in five rows");
		let Lim125 = OvfLimits::for_work(1536.0, 854.0);
		assert_eq!(Lim125.max_rows(), 19);
		let Tall = OvfLimits::for_work(1000.0, 400.0);
		let G = ovf_grid(40, Tall);
		assert_eq!(G.rows, 7);
		assert_eq!(G.cols, 6, "6 columns x 7 rows hold 40");
		assert_eq!(G.shown, 40);
		let G = ovf_grid(100, Tall);
		assert_eq!((G.rows, G.cols, G.shown), (8, 13, 100));

	}

	#[test]
	fn the_panel_never_leaves_the_screen_for_any_number_of_icons() {

		for (w, H) in [(1100.0, 660.0), (1280.0, 720.0), (1366.0, 728.0), (1536.0, 854.0), (1920.0, 1032.0), (2560.0, 1392.0), (3840.0, 2072.0)] {
			let Lim = OvfLimits::for_work(w, H);
			for Count in 1..=256usize {
				let G = ovf_grid(Count, Lim);
				let (Pw, Ph) = ovf_size_in(Count, Lim);
				assert!(Pw <= Lim.max_w + 0.01 && Ph <= Lim.max_h + 0.01, "{w}x{H}, {Count}: {Pw} x {Ph}");
				assert!(G.cols * G.rows >= G.shown && G.shown <= Count && G.shown >= 1, "{w}x{H}, {Count}");
				assert_eq!(G.shown, Count, "{w}x{H}: all {Count} icons have a cell");
				let [X, Y, Cw, Ch] = ovf_cell_in(Count, Count - 1, Lim);
				assert!(X + Cw <= Pw && Y + Ch <= Ph, "{w}x{H}, {Count}: the last cell is inside");
			}
		}
		let Tiny = OvfLimits::for_work(400.0, 300.0);
		let G = ovf_grid(256, Tiny);
		assert!(G.shown < 256 && G.shown == G.cols * G.rows);
		let (Pw, Ph) = ovf_size_in(256, Tiny);
		assert!(Pw <= Tiny.max_w && Ph <= Tiny.max_h);

	}

	#[test]
	fn the_unbounded_plain_functions_are_the_old_ones() {

		for N in 0..80 {
			assert_eq!(ovf_grid(N, OvfLimits::UNBOUNDED).shown, N);
			assert_eq!(ovf_size(N), ovf_size_in(N, OvfLimits::UNBOUNDED));
		}
		assert_eq!(ovf_dims(30), (6, 5));

	}

	#[test]
	fn the_empty_panel_says_two_lines_and_fits_them() {

		let P = ovf_empty("Gizli simge yok", "Gizlemek için simgeleri buraya sürükleyin");
		assert_eq!(P.title, vec!["Gizli simge yok".to_string()]);
		assert!(P.hint.len() >= 2, "the hint is longer than one line of the panel: {:?}", P.hint);
		let Inner = OVF_EMPTY_W - 2.0 * OVF_PAD;
		for L in &P.title {
			assert!(text_width(L, OVF_TITLE_PX) <= Inner, "{L}");
		}
		for L in &P.hint {
			assert!(text_width(L, OVF_HINT_PX) <= Inner, "{L}");
		}
		assert_eq!(P.hint.join(" "), "Gizlemek için simgeleri buraya sürükleyin");
		let Want = 2.0 * OVF_EMPTY_VPAD + P.title.len() as f32 * OVF_TITLE_LINE + OVF_EMPTY_GAP + P.hint.len() as f32 * OVF_HINT_LINE;
		assert_eq!(P.size, (OVF_EMPTY_W, Want));

	}

	#[test]
	fn the_english_pair_fits_too() {

		let P = ovf_empty("No hidden icons", "Drag icons here to hide them");
		assert_eq!(P.title.len(), 1);
		assert!(!P.hint.is_empty() && P.hint.len() <= 2);
		assert_eq!(P.hint.join(" "), "Drag icons here to hide them");
		assert!(P.size.1 >= 2.0 * OVF_EMPTY_VPAD + OVF_TITLE_LINE + OVF_EMPTY_GAP + OVF_HINT_LINE);

	}

	#[test]
	fn wrapping_is_by_words_then_by_letters_and_never_loses_text() {

		assert_eq!(wrap_text("", 12.0, 100.0), vec![String::new()]);
		assert_eq!(wrap_text("abc", 12.0, 100.0), vec!["abc".to_string()]);
		let Lines = wrap_text("alpha beta gamma", 12.0, 50.0);
		assert!(Lines.len() >= 3, "{Lines:?}");
		assert_eq!(Lines.join(" "), "alpha beta gamma");
		let Long = "Windows-Hakkındaki-Cok-Uzun-Bir-Kelime-Ki-Satira-Sigmaz";
		let Lines = wrap_text(Long, 12.0, 100.0);
		assert!(Lines.len() > 1);
		assert_eq!(Lines.concat(), Long);
		for L in &Lines {
			assert!(text_width(L, 12.0) <= 100.0 + 12.0 * 1.05, "{L}: at most one letter over");
		}
		let Lines = wrap_text("abc", 12.0, 1.0);
		assert_eq!(Lines, vec!["a".to_string(), "b".to_string(), "c".to_string()]);

	}

	#[test]
	fn at_any_width_the_text_fits_the_height_it_asks_for() {
		for (Title, Hint) in [("Gizli simge yok", "Gizlemek için simgeleri buraya sürükleyin"), ("No hidden icons", "Drag icons here to hide them")] {
			for Inner in (60..=400).step_by(10) {
				let Inner = Inner as f32;
				let (T, H) = (wrap_text(Title, OVF_TITLE_PX, Inner), wrap_text(Hint, OVF_HINT_PX, Inner));
				assert!(T.iter().all(|l| text_width(l, OVF_TITLE_PX) <= Inner + OVF_TITLE_PX * 1.05), "{Inner}: {T:?}");
				assert!(H.iter().all(|l| text_width(l, OVF_HINT_PX) <= Inner + OVF_HINT_PX * 1.05), "{Inner}: {H:?}");
				assert_eq!(H.concat().replace(' ', ""), Hint.replace(' ', ""), "{Inner}: no letter lost");
			}
		}
	}

	#[test]
	fn the_pointers_buttons_are_the_programs_clicks() {

		assert_eq!(pointer_click(PointerButton::Left, 1), ClickKind::Left);
		assert_eq!(pointer_click(PointerButton::Left, 2), ClickKind::LeftDouble);
		assert_eq!(pointer_click(PointerButton::Left, 3), ClickKind::Left, "the third press starts a new click");
		assert_eq!(pointer_click(PointerButton::Left, 4), ClickKind::LeftDouble);
		assert_eq!(pointer_click(PointerButton::Left, 0), ClickKind::Left);
		assert_eq!(pointer_click(PointerButton::Right, 1), ClickKind::Right);
		assert_eq!(pointer_click(PointerButton::Right, 2), ClickKind::Right, "no double click for the other buttons");
		assert_eq!(pointer_click(PointerButton::Middle, 1), ClickKind::Middle);

	}

	#[test]
	fn a_press_becomes_a_drag_only_when_the_pointer_moves_far_enough_with_the_left_button() {

		let mut P = Press { button: PointerButton::Left, count: 1, at: (100, 100), dragging: false };
		assert_eq!(step(&mut P, (102, 101), true, 1.0), Step::Idle);
		assert_eq!(step(&mut P, (103, 100), true, 1.0), Step::Idle);
		assert_eq!(step(&mut P, (104, 100), true, 1.0), Step::DragBegan);
		assert!(P.dragging);
		assert_eq!(step(&mut P, (100, 100), true, 1.0), Step::DragMove);
		assert_eq!(step(&mut P, (300, 90), false, 1.0), Step::Released { dragged: true });
		let mut Q = Press { button: PointerButton::Left, count: 1, at: (100, 100), dragging: false };
		assert_eq!(step(&mut Q, (100, 100), true, 1.0), Step::Idle);
		assert_eq!(step(&mut Q, (101, 100), false, 1.0), Step::Released { dragged: false });
		let mut R = Press { button: PointerButton::Right, count: 1, at: (100, 100), dragging: false };
		assert_eq!(step(&mut R, (200, 200), true, 1.0), Step::Idle);
		assert_eq!(step(&mut R, (200, 200), false, 1.0), Step::Released { dragged: false });
		let mut S = Press { button: PointerButton::Left, count: 1, at: (0, 0), dragging: false };
		assert_eq!(step(&mut S, (7, 0), true, 2.0), Step::Idle);
		assert_eq!(step(&mut S, (8, 0), true, 2.0), Step::DragBegan);

	}

	#[test]
	fn the_keys_the_strip_uses() {

		let K = |Key, Shift| nav_key(Key, Shift, false, false);
		assert_eq!(K("left", false), Some(NavKey::Left));
		assert_eq!(K("tab", false), Some(NavKey::Tab));
		assert_eq!(K("tab", true), Some(NavKey::ShiftTab));
		assert_eq!(K("enter", false), Some(NavKey::Activate));
		assert_eq!(K("space", false), Some(NavKey::Activate));
		assert_eq!(K("menu", false), Some(NavKey::Menu));
		assert_eq!(K("f10", true), Some(NavKey::Menu), "Shift+F10");
		assert_eq!(K("f10", false), None, "F10 alone is not the menu key");
		assert_eq!(K("escape", false), Some(NavKey::Escape));
		assert_eq!(K("a", false), None);
		assert_eq!(nav_key("left", false, true, false), None);
		assert_eq!(nav_key("enter", false, false, true), None);

	}

	#[test]
	fn the_cursor_walks_the_cells_and_the_chevron() {

		assert_eq!(stops(3, true), 4);
		assert_eq!(strip_nav(NavKey::Right, 0, 3, true), StripOutcome::Moved(1));
		assert_eq!(strip_nav(NavKey::Right, 2, 3, true), StripOutcome::Moved(3), "onto the chevron");
		assert_eq!(strip_nav(NavKey::Right, 3, 3, true), StripOutcome::Stay, "no wrap");
		assert_eq!(strip_nav(NavKey::Left, 0, 3, true), StripOutcome::Stay);
		assert_eq!(strip_nav(NavKey::Left, 3, 3, true), StripOutcome::Moved(2));
		assert_eq!(strip_nav(NavKey::Home, 2, 3, true), StripOutcome::Moved(0));
		assert_eq!(strip_nav(NavKey::End, 0, 3, true), StripOutcome::Moved(3));
		assert_eq!(strip_nav(NavKey::Home, 0, 3, true), StripOutcome::Stay);

	}

	#[test]
	fn tab_walks_on_and_leaves_at_either_end() {

		assert_eq!(strip_nav(NavKey::Tab, 0, 3, true), StripOutcome::Moved(1));
		assert_eq!(strip_nav(NavKey::Tab, 3, 3, true), StripOutcome::Leave);
		assert_eq!(strip_nav(NavKey::ShiftTab, 2, 3, true), StripOutcome::Moved(1));
		assert_eq!(strip_nav(NavKey::ShiftTab, 0, 3, true), StripOutcome::Leave);
		assert_eq!(strip_nav(NavKey::Escape, 1, 3, true), StripOutcome::Leave);

	}

	#[test]
	fn enter_is_a_left_click_and_the_menu_key_a_right_click_on_an_icon_and_either_opens_the_panel_on_the_chevron() {

		assert_eq!(strip_nav(NavKey::Activate, 1, 3, true), StripOutcome::Click(ClickKind::KeySelect, 1));
		assert_eq!(strip_nav(NavKey::Menu, 2, 3, true), StripOutcome::Click(ClickKind::KeyContext, 2));
		assert_eq!(strip_nav(NavKey::Activate, 3, 3, true), StripOutcome::ToggleOverflow);
		assert_eq!(strip_nav(NavKey::Menu, 3, 3, true), StripOutcome::ToggleOverflow);
		assert_eq!(strip_nav(NavKey::Activate, 9, 3, true), StripOutcome::ToggleOverflow);

	}

	#[test]
	fn an_empty_strip_has_nothing_to_walk() {

		assert_eq!(strip_nav(NavKey::Right, 0, 0, false), StripOutcome::Stay);
		assert_eq!(strip_nav(NavKey::Activate, 0, 0, false), StripOutcome::Stay);
		assert_eq!(strip_nav(NavKey::Escape, 0, 0, false), StripOutcome::Leave);
		assert_eq!(strip_nav(NavKey::Activate, 0, 0, true), StripOutcome::ToggleOverflow);

	}

	#[test]
	fn the_panels_grid_is_walked_by_arrows() {

		let (N, Cols) = (7, 4);
		assert_eq!(grid_nav(NavKey::Right, Some(0), N, Cols), GridOutcome::Moved(1));
		assert_eq!(grid_nav(NavKey::Right, Some(6), N, Cols), GridOutcome::Stay);
		assert_eq!(grid_nav(NavKey::Left, Some(0), N, Cols), GridOutcome::Stay);
		assert_eq!(grid_nav(NavKey::Down, Some(1), N, Cols), GridOutcome::Moved(5));
		assert_eq!(grid_nav(NavKey::Down, Some(3), N, Cols), GridOutcome::Moved(6), "into a shorter row: its last cell");
		assert_eq!(grid_nav(NavKey::Down, Some(5), N, Cols), GridOutcome::Stay, "already on the last row");
		assert_eq!(grid_nav(NavKey::Up, Some(5), N, Cols), GridOutcome::Moved(1));
		assert_eq!(grid_nav(NavKey::Up, Some(2), N, Cols), GridOutcome::Stay);
		assert_eq!(grid_nav(NavKey::Home, Some(5), N, Cols), GridOutcome::Moved(0));
		assert_eq!(grid_nav(NavKey::End, Some(0), N, Cols), GridOutcome::Moved(6));

	}

	#[test]
	fn tab_wraps_in_the_panel_and_the_first_key_starts_the_walk() {

		assert_eq!(grid_nav(NavKey::Tab, Some(6), 7, 4), GridOutcome::Moved(0));
		assert_eq!(grid_nav(NavKey::ShiftTab, Some(0), 7, 4), GridOutcome::Moved(6));
		assert_eq!(grid_nav(NavKey::Down, None, 7, 4), GridOutcome::Moved(0));
		assert_eq!(grid_nav(NavKey::Tab, None, 7, 4), GridOutcome::Moved(0));
		assert_eq!(grid_nav(NavKey::ShiftTab, None, 7, 4), GridOutcome::Moved(6));
		assert_eq!(grid_nav(NavKey::Activate, None, 7, 4), GridOutcome::Stay, "nothing under the cursor yet");

	}

	#[test]
	fn enter_and_the_menu_key_click_the_cell_in_the_panel_and_escape_closes_it() {

		assert_eq!(grid_nav(NavKey::Activate, Some(2), 7, 4), GridOutcome::Click(ClickKind::KeySelect, 2));
		assert_eq!(grid_nav(NavKey::Menu, Some(2), 7, 4), GridOutcome::Click(ClickKind::KeyContext, 2));
		assert_eq!(grid_nav(NavKey::Escape, Some(2), 7, 4), GridOutcome::Close);
		assert_eq!(grid_nav(NavKey::Escape, None, 0, 1), GridOutcome::Close);
		assert_eq!(grid_nav(NavKey::Down, None, 0, 1), GridOutcome::Stay);
		assert_eq!(grid_nav(NavKey::Activate, Some(9), 3, 3), GridOutcome::Click(ClickKind::KeySelect, 2));

	}

	#[test]
	fn red_and_blue_change_places_and_alpha_stays() {

		assert_eq!(rgba_to_bgra(&[1, 2, 3, 4, 10, 20, 30, 40]), vec![3, 2, 1, 4, 30, 20, 10, 40]);
		assert_eq!(rgba_to_bgra(&[1, 2, 3, 4, 9, 9]), vec![3, 2, 1, 4], "a part of a pixel is cut");
		assert!(rgba_to_bgra(&[]).is_empty());

	}

	#[test]
	fn asking_for_no_window_gives_no_keyboard() {
		assert!(!take_keyboard(0));
	}
}

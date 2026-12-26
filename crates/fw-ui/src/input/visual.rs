use std::ops::Range;
use gpui::Pixels;
use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy)]
pub(super) enum VisualDirection {
	Left,
	Right,
}

pub fn first_strong_is_rtl(Text: &str) -> bool {
	Text.chars()
		.find_map(|C| match bidi_class(C) {
			BidiClass::R | BidiClass::AL => Some(true),
			BidiClass::L => Some(false),
			_ => None,
		})
		.unwrap_or(false)
}

pub fn has_rtl(Text: &str) -> bool {
	Text.chars()
		.any(|C| matches!(bidi_class(C), BidiClass::R | BidiClass::AL))
}

fn visual_boundaries(Text: &str) -> Vec<usize> {

	let BaseLevel = if first_strong_is_rtl(Text) {
		Level::rtl()
	} else {
		Level::ltr()
	};
	let Bidi = BidiInfo::new(Text, Some(BaseLevel));
	if Bidi.paragraphs.is_empty() {
		return vec![0];
	}
	let mut Boundaries = Vec::with_capacity(Text.len() + 1);
	for Paragraph in &Bidi.paragraphs {
		let mut LineEnd = Paragraph.range.end;
		while LineEnd > Paragraph.range.start {
			let Some(Ch) = Text[Paragraph.range.start..LineEnd].chars().next_back() else {
				break;
			};
			if bidi_class(Ch) == BidiClass::B {
				LineEnd -= Ch.len_utf8();
			} else {
				break;
			}
		}
		let LineRange = Paragraph.range.start..LineEnd;
		if LineRange.is_empty() {
			if Boundaries.last() != Some(&LineRange.start) {
				Boundaries.push(LineRange.start);
			}
			continue;
		}
		let Levels = Bidi.reordered_levels(Paragraph, LineRange.clone());
		let ParaText = &Text[LineRange.clone()];
		let Graphemes: Vec<(usize, usize, Level)> = ParaText
			.grapheme_indices(true)
			.map(|(RelStart, Grapheme)| {
				let Start = LineRange.start + RelStart;
				(Start, Start + Grapheme.len(), Levels[Start])
			})
			.collect();
		let GLevels: Vec<Level> = Graphemes.iter().map(|(_, _, level)| *level).collect();
		let Order = BidiInfo::reorder_visual(&GLevels);

		for Index in Order {
			let (Start, End, level) = Graphemes[Index];
			let Pair = if level.is_rtl() {
				[End, Start]
			} else {
				[Start, End]
			};
			for Boundary in Pair {
				if Boundaries.last() != Some(&Boundary) {
					Boundaries.push(Boundary);
				}
			}
		}
	}
	if Boundaries.is_empty() {
		Boundaries.push(0);
	}
	Boundaries

}

#[cfg(test)]
fn move_selection(
	Text: &str,
	range: Range<usize>,
	Cursor: usize,
	Reversed: bool,
	Direction: VisualDirection,
	Extend: bool,
) -> Option<(Range<usize>, bool)> {

	if !has_rtl(Text) {
		return None;
	}

	Some(move_on_path(&visual_boundaries(Text), range, Cursor, Reversed, Direction, Extend))

}

pub(super) fn path(Text: &str) -> Vec<usize> {

	if Text.is_ascii() || !has_rtl(Text) { return Vec::new(); }
	visual_boundaries(Text)

}

pub(super) fn move_on_path(
	Boundaries: &[usize], range: Range<usize>, Cursor: usize, Reversed: bool, Direction: VisualDirection, Extend: bool,
) -> (Range<usize>, bool) {

	let Step = match Direction {
		VisualDirection::Left => -1isize,
		VisualDirection::Right => 1,
	};

	if !Extend && !range.is_empty() {
		let Edge = Boundaries
			.iter()
			.enumerate()
			.filter(|(_, Offset)| range.start <= **Offset && **Offset <= range.end)
			.map(|(Position, Offset)| (Position, *Offset));
		let Edge = match Step {
			-1 => Edge.min_by_key(|(Position, _)| *Position),
			_ => Edge.max_by_key(|(Position, _)| *Position),
		}
		.map(|(_, Offset)| Offset)
		.unwrap_or(Cursor);
		return (Edge..Edge, false);
	}

	let mut Positions = Boundaries.iter().enumerate().filter_map(|(I, &At)| (At == Cursor).then_some(I));
	let Position = if Step < 0 {
		Positions.rev().find(|I| *I > 0)
	} else {
		Positions.find(|I| *I + 1 < Boundaries.len())
	};
	let Next = Position
		.and_then(|I| I.checked_add_signed(Step))
		.map(|I| Boundaries[I])
		.unwrap_or(Cursor);

	let Anchor = if Extend {
		if range.is_empty() {
			Cursor
		} else if Reversed {
			range.end
		} else {
			range.start
		}
	} else {
		Next
	};
	let (Start, End) = if Extend {
		(Anchor.min(Next), Anchor.max(Next))
	} else {
		(Next, Next)
	};
	(Start..End, Extend && Next < Anchor)

}

fn is_mark(C: char) -> bool {
	matches!(C, '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

struct Cell {
	range: Range<usize>,
	left: Pixels,
	right: Pixels,
	rtl: bool,
}

pub(super) fn caret_stops(Text: &str, Rows: &[(Vec<(usize, Pixels)>, Pixels)]) -> Vec<Vec<(usize, Pixels)>> {

	let MarkAt = |I: usize| Text.get(I..).and_then(|S| S.chars().next()).is_none_or(is_mark);
	let mut Starts: Vec<usize> = Rows.iter().flat_map(|(Glyphs, _)| Glyphs.iter().map(|G| G.0)).filter(|&I| !MarkAt(I)).collect();
	Starts.sort_unstable();
	Starts.dedup();
	Rows.iter().map(|(Glyphs, Width)| {
		let mut Glyphs: Vec<_> = Glyphs.iter().copied().filter(|G| !MarkAt(G.0)).collect();
		Glyphs.sort_unstable();
		Glyphs.dedup_by_key(|G| G.0);
		Glyphs.sort_unstable_by_key(|G| (G.1, std::cmp::Reverse(G.0)));
		let mut Cells = Vec::with_capacity(Glyphs.len());
		for (N, &(From, Left)) in Glyphs.iter().enumerate() {
			let Right = Glyphs.get(N + 1).map_or(*Width, |G| G.1);
			let To = Starts.get(Starts.partition_point(|&I| I <= From)).copied().unwrap_or(Text.len());
			let Rtl = match Text[From..].chars().next().map(bidi_class) {
				Some(BidiClass::R | BidiClass::AL) => true,
				Some(BidiClass::L | BidiClass::EN | BidiClass::AN) => false,
				_ => match (Glyphs.get(N + 1), N.checked_sub(1).map(|N| Glyphs[N])) {
					(Some(Next), _) => Next.0 < From,
					(None, Some(Before)) => Before.0 > From,
					(None, None) => false,
				},
			};
			let Letters: Vec<_> = Text[From..To].grapheme_indices(true).filter(|(_, G)| !G.chars().all(is_mark)).collect();
			let Step = (Right - Left) / Letters.len().max(1) as f32;
			for (K, (At, G)) in Letters.iter().enumerate() {
				let K = if Rtl { Letters.len() - 1 - K } else { K } as f32;
				Cells.push(Cell { range: From + At..From + At + G.len(), left: Left + Step * K, right: Left + Step * (K + 1.), rtl: Rtl });
			}
		}
		Cells.sort_unstable_by_key(|C| C.range.start);
		let mut Stops: Vec<(usize, Pixels)> = Vec::with_capacity(Cells.len() + 1);
		for Cell in Cells {
			let (Before, After) = if Cell.rtl { (Cell.right, Cell.left) } else { (Cell.left, Cell.right) };
			if Stops.is_empty() {
				let Marks = Text[..Cell.range.start].chars().rev().take_while(|&C| is_mark(C)).map(char::len_utf8).sum::<usize>();
				if Marks == Cell.range.start {
					Stops.extend(Text[..Marks].char_indices().map(|(I, _)| (I, Before)));
				}
				Stops.push((Cell.range.start, Before));
			}
			Stops.push((Cell.range.end, After));
			let mut At = Cell.range.end;
			for C in Text[At..].chars().take_while(|&C| is_mark(C)) {
				At += C.len_utf8();
				Stops.push((At, After));
			}
		}
		Stops
	}).collect()

}

pub(super) fn is_place(Text: &str, At: usize) -> bool {
	!Text[At..].starts_with(['\u{2066}', '\u{2067}', '\u{2068}']) && !Text[..At].ends_with('\u{2069}')
}

pub struct Edges {
	glyphs: Vec<(usize, Pixels)>,
	width: Pixels,
}

impl Edges {
	pub fn new(Glyphs: impl Iterator<Item = (usize, Pixels)>, Width: Pixels) -> Self {

		let mut Glyphs: Vec<_> = Glyphs.collect();
		Glyphs.sort_unstable_by_key(|G| G.1);
		Self { glyphs: Glyphs, width: Width }

	}

	pub fn spans(&self, range: Range<usize>, mut Emit: impl FnMut(Range<Pixels>)) {

		let mut Rest = self.glyphs.as_slice();
		let mut Start = None;
		while let Some(&(_, X)) = Rest.first() {
			let N = Rest.partition_point(|G| G.1 == X);
			let Selected = Rest[..N].iter().any(|G| range.contains(&G.0));
			if Selected {
				Start.get_or_insert(X);
			} else if let Some(Left) = Start.take() {
				Emit(Left..X);
			}
			Rest = &Rest[N..];
		}
		if let Some(Left) = Start && Left < self.width { Emit(Left..self.width); }

	}
}

#[cfg(test)]
fn selection_spans(Glyphs: impl Iterator<Item = (usize, Pixels)>, Width: Pixels, range: Range<usize>) -> Vec<Range<Pixels>> {

	let mut Spans = Vec::new();
	Edges::new(Glyphs, Width).spans(range, |Span| Spans.push(Span));
	Spans

}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::px;

	fn line(Order: &[usize]) -> Vec<(usize, Pixels)> {
		Order.iter().enumerate().map(|(I, Ix)| (*Ix, px(10. * I as f32))).collect()
	}

	#[test]
	fn a_right_to_left_name_is_lit_where_its_letters_are_drawn() {

		let Glyphs = vec![(0, px(20.)), (2, px(10.)), (4, px(0.)), (6, px(30.)), (7, px(40.)), (8, px(50.)), (9, px(60.))];
		assert_eq!(selection_spans(Glyphs.clone().into_iter(), px(70.), 0..6), vec![px(0.)..px(30.)]);
		assert_eq!(selection_spans(Glyphs.clone().into_iter(), px(70.), 2..4), vec![px(10.)..px(20.)]);
		assert_eq!(selection_spans(Glyphs.into_iter(), px(70.), 4..10), vec![px(0.)..px(10.), px(30.)..px(70.)]);

	}

	#[test]
	fn a_left_to_right_name_keeps_one_band_from_start_to_end() {

		let Glyphs = line(&[0, 1, 2, 3, 4, 5]);
		assert_eq!(selection_spans(Glyphs.clone().into_iter(), px(60.), 0..3), vec![px(0.)..px(30.)]);
		assert_eq!(selection_spans(Glyphs.into_iter(), px(60.), 4..6), vec![px(40.)..px(60.)]);

	}

	#[test]
	fn a_selection_split_by_the_screen_order_gives_two_bands() {

		let Glyphs = vec![(0, px(0.)), (1, px(10.)), (2, px(20.)), (3, px(40.)), (5, px(30.))];
		assert_eq!(selection_spans(Glyphs.into_iter(), px(50.), 1..5), vec![px(10.)..px(30.), px(40.)..px(50.)]);

	}

	#[test]
	fn horizontal_caret_moves_in_visual_order_for_rtl_and_mixed_text() {

		let Arabic = "ابت";
		assert_eq!(visual_boundaries(Arabic), vec![Arabic.len(), 4, 2, 0]);
		assert_eq!(
			move_selection(
				Arabic,
				Arabic.len()..Arabic.len(),
				Arabic.len(),
				false,
				VisualDirection::Right,
				false
			),
			Some((4..4, false))
		);

		let Mixed = "a אב";
		let Boundaries = visual_boundaries(Mixed);
		assert_eq!(Boundaries.first(), Some(&0));
		assert!(
			Boundaries
				.iter()
				.all(|offset| Mixed.is_char_boundary(*offset))
		);
		assert!(move_selection(Mixed, 0..0, 0, false, VisualDirection::Right, false).is_some());

		let Combining = "שָ";
		assert_eq!(visual_boundaries(Combining), vec![Combining.len(), 0]);

		let Multiline = "ابت\nجحخ";
		assert_eq!(visual_boundaries(Multiline), vec![6, 4, 2, 0, 13, 11, 9, 7]);

	}

	#[test]
	fn shift_and_selection_keep_the_active_caret_endpoint() {

		let Text = "אב";
		let (range, Reversed) =
			move_selection(Text, 0..0, 0, false, VisualDirection::Left, true).unwrap();
		assert_eq!(range, 0..2);
		assert!(!Reversed);

		let (Collapsed, Reversed) =
			move_selection(Text, 0..2, 2, false, VisualDirection::Left, false).unwrap();
		assert_eq!(Collapsed, 2..2);
		assert!(!Reversed);

	}
	#[test]
	fn rename_selection_collapses_to_visual_edges() {

		let (Text, Start) = (String::from("\u{2067}اختبار.txt\u{2069}"), 3);
		let End = Start + "اختبار".len();
		let range = Start..End;
		let (Left, _) = move_selection(&Text, range.clone(), End, false, VisualDirection::Left, false).unwrap();
		assert_eq!(Left, End..End);
		let (Right, _) = move_selection(&Text, range, End, false, VisualDirection::Right, false).unwrap();
		assert_eq!(Right, Start..Start);

	}
}

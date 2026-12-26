use std::ops::Range;

use gpui::{HighlightStyle, Hsla};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
	pub line: usize,
	pub off: usize,
}

pub const END: usize = usize::MAX;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
	pub anchor: Pos,
	pub cursor: Pos,
}

impl Selection {
	pub fn at(P: Pos) -> Selection {
		Selection { anchor: P, cursor: P }
	}

	pub fn all() -> Selection {
		Selection { anchor: Pos::default(), cursor: Pos { line: END, off: END } }
	}

	pub fn ordered(&self) -> (Pos, Pos) {
		if self.anchor <= self.cursor { (self.anchor, self.cursor) } else { (self.cursor, self.anchor) }
	}

	pub fn is_empty(&self) -> bool {
		self.anchor == self.cursor
	}

	pub fn on_line(&self, Line: usize, Len: usize) -> Option<Range<usize>> {

		let (Start, End) = self.ordered();
		if Line < Start.line || Line > End.line {
			return None;
		}
		let S = if Line == Start.line { Start.off.min(Len) } else { 0 };
		let E = if Line == End.line { End.off.min(Len) } else { Len };
		(S < E).then_some(S..E)

	}
}

pub fn drawn_to_raw(Raw: &str, Off: usize) -> usize {

	let mut Drawn = 0;
	for (I, c) in Raw.char_indices() {
		if Off <= Drawn {
			return I;
		}
		let W = if c == '\t' { 4 } else { c.len_utf8() };
		if Off < Drawn + W {
			return if Off - Drawn < W.div_ceil(2) { I } else { I + c.len_utf8() };
		}
		Drawn += W;
	}
	Raw.len()

}

pub fn word_at(Line: &str, Off: usize) -> Range<usize> {

	let mut Off = Off.min(Line.len());
	while !Line.is_char_boundary(Off) {
		Off -= 1;
	}
	let IsWord = |c: char| c.is_alphanumeric() || c == '_';
	let Some(Here) = Line[Off..].chars().next() else {
		return match Line.chars().next_back() {
			Some(c) if IsWord(c) => word_at(Line, Line.len() - c.len_utf8()),
			_ => Off..Off,
		};
	};
	if !IsWord(Here) {
		return Off..Off + Here.len_utf8();
	}
	let Start = Line[..Off].char_indices().rev().take_while(|(_, c)| IsWord(*c)).last().map_or(Off, |(I, _)| I);
	let End = Line[Off..].char_indices().find(|(_, c)| !IsWord(*c)).map_or(Line.len(), |(I, _)| Off + I);
	Start..End

}

pub fn with_selection(Highlights: Vec<(Range<usize>, HighlightStyle)>, Sel: Range<usize>, Bg: Hsla) -> Vec<(Range<usize>, HighlightStyle)> {

	if Sel.is_empty() {
		return Highlights;
	}
	let mut Cuts: Vec<usize> = Highlights.iter().flat_map(|(R, _)| [R.start, R.end]).chain([Sel.start, Sel.end]).collect();
	Cuts.sort_unstable();
	Cuts.dedup();
	let mut Out = Vec::new();
	for W in Cuts.windows(2) {
		let Piece = W[0]..W[1];
		let Style = Highlights.iter().find(|(R, _)| R.start <= Piece.start && Piece.end <= R.end).map(|(_, S)| *S);
		let Selected = Sel.start <= Piece.start && Piece.end <= Sel.end;
		match (Style, Selected) {
			(Some(S), false) => Out.push((Piece, S)),
			(S, true) => Out.push((Piece, HighlightStyle { background_color: Some(Bg), ..S.unwrap_or_default() })),
			(None, false) => {}
		}
	}
	Out

}

pub fn copy_text(Line: impl Fn(usize) -> Option<String>, Sel: &Selection, Limit: usize) -> Option<String> {

	let (Start, End) = Sel.ordered();
	let mut Out = String::new();
	let mut I = Start.line;
	while I <= End.line {
		let Some(Raw) = Line(I) else { break };
		if I > Start.line {
			Out.push_str("\r\n");
		}
		let A = if I == Start.line { drawn_to_raw(&Raw, Start.off) } else { 0 };
		let B = if I == End.line { drawn_to_raw(&Raw, End.off) } else { Raw.len() };
		Out.push_str(&Raw[A..B.max(A)]);
		if Out.len() > Limit {
			return None;
		}
		if I == usize::MAX {
			break;
		}
		I += 1;
	}
	Some(Out)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn pos(Line: usize, Off: usize) -> Pos {
		Pos { line: Line, off: Off }
	}

	#[test]
	fn a_selection_covers_its_lines_in_reading_order() {

		let S = Selection { anchor: pos(3, 2), cursor: pos(1, 4) };
		assert_eq!(S.on_line(0, 10), None);
		assert_eq!(S.on_line(1, 10), Some(4..10));
		assert_eq!(S.on_line(2, 7), Some(0..7));
		assert_eq!(S.on_line(3, 10), Some(0..2));
		assert_eq!(S.on_line(4, 10), None);
		assert_eq!(Selection { anchor: pos(5, 6), cursor: pos(5, 1) }.on_line(5, 9), Some(1..6));
		assert_eq!(Selection::at(pos(5, 3)).on_line(5, 9), None);
		assert_eq!(Selection { anchor: pos(0, 2), cursor: pos(0, END) }.on_line(0, 5), Some(2..5));
		assert_eq!(Selection::all().on_line(123_456, 3), Some(0..3));

	}

	#[test]
	fn drawn_offsets_go_back_to_the_files_tabs() {

		assert_eq!(drawn_to_raw("\tx", 0), 0);
		assert_eq!(drawn_to_raw("\tx", 1), 0, "in the first half of the tab: before it");
		assert_eq!(drawn_to_raw("\tx", 3), 1, "in the second half: after it");
		assert_eq!(drawn_to_raw("\tx", 4), 1);
		assert_eq!(drawn_to_raw("\tx", 5), 2);
		assert_eq!(drawn_to_raw("\tx", END), 2);
		assert_eq!(drawn_to_raw("ağ\tb", 3), 3, "after the two bytes of ğ");
		assert_eq!(drawn_to_raw("ağ\tb", 7), 4);
		assert_eq!(drawn_to_raw("", 7), 0);

	}

	#[test]
	fn a_double_click_takes_the_word() {

		let L = "let ağaç_2 = foo(x);";
		assert_eq!(&L[word_at(L, 5)], "ağaç_2");
		assert_eq!(&L[word_at(L, 4)], "ağaç_2");
		assert_eq!(&L[word_at(L, 3)], " ");
		assert_eq!(&L[word_at(L, 16)], "foo");
		assert_eq!(&L[word_at(L, 18)], "(");
		assert_eq!(&L[word_at(L, END)], "", "past the end after ';': nothing");
		assert_eq!(&"abc def"[word_at("abc def", END)], "def");
		assert_eq!(word_at("", 0), 0..0);
		assert_eq!(&L[word_at(L, 6)], "ağaç_2");

	}

	#[test]
	fn the_selection_splits_the_colours_under_it() {

		let Red = HighlightStyle { color: Some(gpui::rgb(0xff0000).into()), ..Default::default() };
		let Blue = HighlightStyle { color: Some(gpui::rgb(0x0000ff).into()), ..Default::default() };
		let Bg: Hsla = gpui::rgb(0x00ff00).into();
		let Sel = |S: HighlightStyle| HighlightStyle { background_color: Some(Bg), ..S };
		let Out = with_selection(vec![(0..4, Red), (6..10, Blue)], 2..8, Bg);
		assert_eq!(Out, vec![(0..2, Red), (2..4, Sel(Red)), (4..6, Sel(HighlightStyle::default())), (6..8, Sel(Blue)), (8..10, Blue)]);
		assert_eq!(with_selection(vec![(0..4, Red)], 3..3, Bg), vec![(0..4, Red)]);
		assert_eq!(with_selection(vec![], 1..3, Bg), vec![(1..3, Sel(HighlightStyle::default()))]);

	}

	#[test]
	fn a_copy_reads_the_files_lines() {

		let Lines = ["first\tline", "second", "", "fourth"];
		let Line = |I: usize| Lines.get(I).map(|S| S.to_string());
		let S = Selection { anchor: pos(3, 3), cursor: pos(0, 8) };
		assert_eq!(copy_text(Line, &S, 1000).as_deref(), Some("line\r\nsecond\r\n\r\nfou"));
		assert_eq!(copy_text(Line, &Selection::all(), 1000).as_deref(), Some("first\tline\r\nsecond\r\n\r\nfourth"));
		assert_eq!(copy_text(Line, &Selection { anchor: pos(1, 1), cursor: pos(1, 4) }, 1000).as_deref(), Some("eco"));
		assert_eq!(copy_text(Line, &Selection::all(), 10), None, "over the limit: nothing");

	}
}

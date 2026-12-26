use std::ops::Range;

use fw_ui::input::{grapheme_stop, step, word_at};
use fw_win::winkey::ClipKey;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(super) struct Query {
	pub text: String,
	pub anchor: usize,
	pub head: usize,
	pub accent: Option<char>,
	pub revision: u64,
	pub running: bool,
	pub waiting: Vec<ClipKey>,
}

fn fit_graphemes(S: &str, MaxBytes: usize) -> &str {

	if S.len() <= MaxBytes { return S; }
	let mut End = 0;
	for (I, G) in S.grapheme_indices(true) {
		if I + G.len() > MaxBytes { break; }
		End = I + G.len();
	}
	&S[..End]

}

fn sanitize_paste(Raw: &str) -> String {

	let Limit = 256usize + 64;
	let mut Out = String::with_capacity(Raw.len().min(256usize));
	let mut Chars = Raw.chars().peekable();
	while let Some(C) = Chars.next() {
		match C {
			'\r' => {
				if Chars.peek() == Some(&'\n') { Chars.next(); }
				Out.push(' ');
			}
			'\n' => Out.push(' '),
			'\t' => {}
			C if C.is_control() => {}
			C => Out.push(C),
		}
		if Out.len() >= Limit {
			break;
		}
	}
	Out

}

impl Query {
	pub fn range(&self) -> Range<usize> {
		self.anchor.min(self.head)..self.anchor.max(self.head)
	}

	pub fn has_selection(&self) -> bool {
		self.anchor != self.head
	}

	pub fn selected(&self) -> &str {
		&self.text[self.range()]
	}

	pub fn clear(&mut self) {

		self.text.clear();
		self.anchor = 0;
		self.head = 0;
		self.accent = None;

	}

	fn replace_selection(&mut self, Input: &str) -> bool {

		let R = self.range();
		let Room = 256usize.saturating_sub(self.text.len() - R.len());
		let Add = fit_graphemes(Input, Room);
		if R.is_empty() && Add.is_empty() {
			return false;
		}
		self.text.replace_range(R.clone(), Add);
		self.head = R.start + Add.len();
		self.anchor = self.head;
		true

	}

	pub fn dead(&mut self, Accent: char) -> bool {

		let mut Changed = false;
		if self.has_selection() {
			let R = self.range();
			self.text.replace_range(R.clone(), "");
			self.anchor = R.start;
			self.head = R.start;
			Changed = true;
		}
		if let Some(Previous) = self.accent.replace(Accent) {
			let mut Buf = [0u8; 4];
			if self.replace_selection(Previous.encode_utf8(&mut Buf)) {
				Changed = true;
			}
		}
		Changed

	}

	pub fn append(&mut self, Text: &str) -> bool {
		if let Some(Accent) = self.accent.take() {
			let Composed = fw_core::emoji::compose(Accent, Text);
			self.replace_selection(&Composed)
		} else {
			self.replace_selection(Text)
		}
	}

	pub fn paste(&mut self, Raw: &str) -> bool {

		let Clean = sanitize_paste(Raw);
		if Clean.is_empty() {
			return false;
		}
		self.accent = None;
		self.replace_selection(&Clean)

	}

	pub fn backspace(&mut self, Word: bool) -> bool {

		if self.accent.take().is_some() {
			return false;
		}
		if self.has_selection() {
			let R = self.range();
			self.text.replace_range(R.clone(), "");
			self.anchor = R.start;
			self.head = R.start;
			return true;
		}
		if self.head == 0 {
			return false;
		}
		let Prev = step(&self.text, self.head, true, Word);
		self.text.replace_range(Prev..self.head, "");
		self.anchor = Prev;
		self.head = Prev;
		true

	}

	pub fn delete(&mut self, Word: bool) -> bool {

		self.accent = None;
		if self.has_selection() {
			let R = self.range();
			self.text.replace_range(R.clone(), "");
			self.anchor = R.start;
			self.head = R.start;
			return true;
		}
		if self.head >= self.text.len() {
			return false;
		}
		let Next = step(&self.text, self.head, false, Word);
		self.text.replace_range(self.head..Next, "");
		self.anchor = self.head;
		true

	}

	pub fn cut(&mut self) -> Option<String> {

		if !self.has_selection() {
			return None;
		}
		self.accent = None;
		let R = self.range();
		let Text = self.text[R.clone()].to_owned();
		self.text.replace_range(R.clone(), "");
		self.anchor = R.start;
		self.head = R.start;
		Some(Text)

	}

	pub fn select_all(&mut self) -> bool {

		self.accent = None;
		let Changed = self.anchor != 0 || self.head != self.text.len();
		self.anchor = 0;
		self.head = self.text.len();
		Changed

	}

	pub fn move_horizontal(&mut self, Left: bool, Word: bool, Extend: bool, Rtl: bool) -> bool {

		self.accent = None;
		let Back = Left != Rtl;
		if !Extend && self.has_selection() {
			let R = self.range();
			let Target = if Back { R.start } else { R.end };
			self.anchor = Target;
			self.head = Target;
			return true;
		}
		let Next = step(&self.text, self.head, Back, Word);
		let Changed = Next != self.head || (!Extend && self.anchor != Next);
		self.head = Next;
		if !Extend { self.anchor = Next; }
		Changed

	}

	pub fn move_edge(&mut self, Start: bool, Extend: bool) -> bool {

		self.accent = None;
		let Target = if Start { 0 } else { self.text.len() };
		let Changed = Target != self.head || (!Extend && self.anchor != Target);
		self.head = Target;
		if !Extend { self.anchor = Target; }
		Changed

	}

	pub fn set_caret(&mut self, Byte: usize, Extend: bool) {

		let At = grapheme_stop(&self.text, Byte);
		self.accent = None;
		self.head = At;
		if !Extend { self.anchor = At; }

	}

	pub fn select_word_at(&mut self, Byte: usize) {

		let At = grapheme_stop(&self.text, Byte);
		self.accent = None;
		let R = word_at(&self.text, At);
		self.anchor = R.start;
		self.head = R.end;

	}

	pub fn display(&self) -> (String, usize, Range<usize>, Option<Range<usize>>) {

		let Some(Accent) = self.accent else {
			return (self.text.clone(), self.head, self.range(), None);
		};
		let mut S = String::with_capacity(self.text.len() + Accent.len_utf8());
		S.push_str(&self.text[..self.head]);
		S.push(Accent);
		let End = S.len();
		S.push_str(&self.text[self.head..]);
		(S, End, End..End, Some(self.head..End))

	}

	pub fn display_to_text(&self, DisplayByte: usize) -> usize {

		let Some(Accent) = self.accent else {
			return grapheme_stop(&self.text, DisplayByte);
		};
		let Len = Accent.len_utf8();
		let Raw = if DisplayByte <= self.head {
			DisplayByte
		} else if DisplayByte <= self.head + Len {
			self.head
		} else {
			DisplayByte - Len
		};
		grapheme_stop(&self.text, Raw)

	}

	pub fn edited(&mut self) {

		self.revision += 1;
		self.waiting.clear();

	}

	pub fn accepts(&self, Revision: u64) -> bool {
		self.revision == Revision && !self.text.is_empty()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_old_enter_and_an_old_scan_cannot_choose_after_an_edit() {

		let mut Q = Query::default();
		Q.append("he");
		Q.edited();
		let First = Q.revision;
		Q.waiting.push(ClipKey::Enter);
		Q.append("a");
		Q.edited();
		assert!(!Q.accepts(First));
		assert!(Q.waiting.is_empty());
		assert!(Q.accepts(Q.revision));

	}

	#[test]
	fn backspace_cancels_a_dead_key_then_removes_a_whole_grapheme() {

		let mut Q = Query::default();
		Q.append("ae\u{301}");
		Q.accent = Some('^');
		assert!(!Q.backspace(false));
		assert!(Q.backspace(false));
		assert_eq!(Q.text, "a");
		Q.accent = Some('´');
		Q.append("e");
		assert_eq!(Q.text, "aé");

	}

	#[test]
	fn selection_cut_paste_and_word_edits_keep_utf8_boundaries() {

		let mut Q = Query::default();
		assert!(Q.append("red heart"));
		assert!(Q.select_all());
		assert_eq!(Q.selected(), "red heart");
		assert_eq!(Q.cut().as_deref(), Some("red heart"));
		assert!(Q.text.is_empty());
		assert_eq!(Q.cut(), None);

		assert!(Q.paste("kırmızı\r\nkalp\t\u{0007}"));
		assert_eq!(Q.text, "kırmızı kalp");
		assert!(Q.move_horizontal(true, true, true, false));
		assert_eq!(Q.selected(), "kalp");
		assert!(Q.paste("yüz"));
		assert_eq!(Q.text, "kırmızı yüz");

		assert!(Q.backspace(true));
		assert_eq!(Q.text, "kırmızı ");
		assert!(Q.move_edge(true, false));
		assert!(Q.delete(true));
		assert_eq!(Q.text, " ");
		assert!(Q.delete(false));
		assert!(Q.text.is_empty());

	}

	#[test]
	fn shift_selection_and_collapse_respect_ltr_and_rtl() {

		let mut Q = Query::default();
		Q.append("heart");
		assert!(Q.move_horizontal(true, false, true, false));
		assert!(Q.move_horizontal(true, false, true, false));
		assert_eq!(Q.selected(), "rt");
		assert!(Q.move_horizontal(true, false, false, false));
		assert!(!Q.has_selection());
		assert_eq!(Q.head, 3);
		Q.append("X");
		assert_eq!(Q.text, "heaXrt");

		let mut Ar = Query::default();
		Ar.append("قلب");
		assert!(Ar.move_edge(true, false));
		assert!(Ar.move_horizontal(true, false, true, true));
		assert_eq!(Ar.selected(), "ق");
		assert!(Ar.move_horizontal(false, false, false, true));
		assert_eq!(Ar.head, 0);

	}

	#[test]
	fn paste_is_capped_on_grapheme_boundaries_and_empty_paste_keeps_selection() {

		let mut Q = Query::default();
		Q.append("keep");
		Q.select_all();
		assert!(!Q.paste("\t\u{0000}"));
		assert_eq!(Q.selected(), "keep");

		Q.clear();
		let Big = "👩‍💻".repeat(40);
		assert!(Q.paste(&Big));
		assert!(Q.text.len() <= 256usize);
		assert_eq!(Q.text.len() % "👩‍💻".len(), 0);

	}

	#[test]
	fn mouse_click_word_select_and_dead_key_display_mapping() {

		let mut Q = Query::default();
		Q.append("happy face");
		Q.select_word_at(2);
		assert_eq!(Q.selected(), "happy");
		assert!(Q.dead('^'));
		assert_eq!(Q.text, " face");
		let (Shown, Caret, Sel, Accent) = Q.display();
		assert_eq!(Shown, "^ face");
		assert_eq!(Caret, 1);
		assert!(Sel.is_empty());
		assert_eq!(Accent, Some(0..1));
		assert_eq!(Q.display_to_text(0), 0);
		assert_eq!(Q.display_to_text(1), 0);
		assert_eq!(Q.display_to_text(2), 1);

	}
}

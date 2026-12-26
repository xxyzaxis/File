use super::*;
use crate::{Theme, tokens::input};
use gpui::{Bounds, ClipboardItem, Context, EntityInputHandler, Point, UTF16Selection, Window};
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation as _;

pub(super) fn plain(Text: &str, Rows: Option<Rows>, Paste: bool) -> Cow<'_, str> {

	if matches!(Rows, Some(Rows::Name { .. })) {
		if Text.contains(['\r', '\n']) { return Text.replace(['\r', '\n'], "").into(); }
	} else if Rows.is_some() {
		return list_text(Text);
	} else if Text.contains(['\n', '\r', '\t']) {
		if Paste {
			return Text.replace("\r\n", " ").replace(['\r', '\n'], " ").replace('\t', "").into();
		}
		return Text.replace(['\r', '\n', '\t'], "").into();
	}
	Cow::Borrowed(Text)

}

fn list_text(Text: &str) -> Cow<'_, str> {
	if Text.contains('\r') {
		Text.replace("\r\n", "\n").replace('\r', "\n").into()
	} else {
		Cow::Borrowed(Text)
	}
}

fn clip(Text: &str, R: Range<usize>) -> Range<usize> {

	let A = Text.floor_char_boundary(R.start.min(Text.len()));
	A..if R.end <= R.start { A } else { Text.ceil_char_boundary(R.end.min(Text.len())) }

}

fn utf16(Text: &str, Byte: usize) -> usize {
	if Text.is_ascii() { Byte.min(Text.len()) } else { Text[..Text.floor_char_boundary(Byte)].encode_utf16().count() }
}

fn bytes(Text: &str, Range: Range<usize>) -> Range<usize> {

	if Text.is_ascii() { return clip(Text, Range); }
	let mut Units = 0;
	let mut Start = None;
	for (I, C) in Text.char_indices() {
		if Start.is_none() && Units + C.len_utf16() > Range.start {
			if Range.is_empty() { return I..I; }
			Start = Some(I);
		}
		if Units >= Range.end { break; }
		Units += C.len_utf16();
		if Units >= Range.end {
			let End = I + C.len_utf8();
			return Start.unwrap_or(End)..End;
		}
	}
	Start.unwrap_or(Text.len())..Text.len()

}

impl Value {
	pub(super) fn range(&self) -> Range<usize> {
		self.anchor.min(self.head)..self.anchor.max(self.head)
	}

	fn select(&mut self, Range: Range<usize>, Reversed: bool) {

		self.extra = None;
		let R = clip(&self.text, Range);
		(self.anchor, self.head) = if Reversed { (R.end, R.start) } else { (R.start, R.end) };

	}

	fn preedit(&mut self, Target: Range<usize>, Text: &str, Selection: Option<Range<usize>>) -> Range<usize> {

		let Start = Target.start;
		self.replace(Target, Text);
		if let Some(Selection) = Selection {
			let R = bytes(Text, Selection);
			self.select(Start + R.start..Start + R.end, false);
		}
		Start..Start + Text.len()

	}

	fn replace(&mut self, Range: Range<usize>, Input: &str) {

		self.extra = None;
		let R = clip(&self.text, Range);
		let mut Result = String::with_capacity(self.text.len() - R.len() + Input.len());
		Result.push_str(&self.text[..R.start]);
		Result.push_str(Input);
		self.head = Result.len();
		self.anchor = self.head;
		Result.push_str(&self.text[R.end..]);
		self.text = Result.into();

	}
}

impl InputState {
	pub fn new(window: &mut Window, Cx: &mut Context<Self>) -> Self {

		let Focus = Cx.focus_handle().tab_stop(true);
		let Enter = Cx.on_focus(&Focus, window, |S, _, Cx| {
			S.reset_blink(Cx);
			Cx.emit(InputEvent::Focus);
			Cx.notify();
		});
		let Leave = Cx.on_blur(&Focus, window, |S, window, Cx| {
			S.unmark_text(window, Cx);
			S.dragging = false;
			S.thumb_grab = None;
			S.typing = None;
			S.blink = None;
			Cx.emit(InputEvent::Blur);
			Cx.notify();
		});
		let Activation = Cx.observe_window_activation(window, |S, window, Cx| {
			if S.focus.is_focused(window) {
				if window.is_window_active() { S.reset_blink(Cx); } else { S.blink = None; }
				Cx.notify();
			}
		});
		Self {
			focus: Focus, _listeners: [Enter, Leave, Activation], value: Value::default(), placeholder: SharedString::default(),
			rows: None, masked: false, menu_enabled: true, composition: None,
			undo: Vec::new(), redo: Vec::new(), replaced: None, typing: None, layout: None, visual_path: Default::default(), scroll: Point::default(),
			reveal: false, goal_x: None, dragging: false, thumb_grab: None, blink: None, caret_visible: true,
		}

	}

	fn reset_blink(&mut self, Cx: &mut Context<Self>) {

		self.caret_visible = true;
		self.blink = None;
		if Cx.reduce_motion() || !(Cx.global::<Theme>().animations)() { return; }
		self.blink = Some(Cx.spawn(async move |This, Cx| {
			loop {
				Cx.background_executor().timer(input::BLINK).await;
				let Ok(true) = This.update(Cx, |S, Cx| {
					let Active = !Cx.reduce_motion() && (Cx.global::<Theme>().animations)();
					if !Active || S.value.carets().any(|(A, B)| A == B) {
						S.caret_visible = !Active || !S.caret_visible;
						Cx.notify();
					}
					Active
				}) else { break };
			}
		}));

	}

	pub fn focus(&self, window: &mut Window, Cx: &mut Context<Self>) {
		self.focus.focus(window, Cx);
	}

	pub fn placeholder(mut self, Text: impl Into<SharedString>) -> Self {

		self.placeholder = Text.into();
		self

	}

	pub fn set_placeholder(&mut self, Text: impl Into<SharedString>, _: &mut Window, Cx: &mut Context<Self>) {

		self.placeholder = Text.into();
		if self.value.text.is_empty() { self.layout = None; }
		Cx.notify();

	}

	pub fn masked(mut self, Masked: bool) -> Self {

		self.masked = Masked;
		self

	}

	pub fn is_masked(&self) -> bool { self.masked }

	pub fn set_context_menu_enabled(&mut self, Enabled: bool) { self.menu_enabled = Enabled; }

	pub fn default_value(mut self, Text: impl Into<SharedString>) -> Self {

		self.value.text = self.normalized(Text.into());
		self

	}

	fn normalized(&self, Text: SharedString) -> SharedString {
		match plain(&Text, self.rows, false) {
			Cow::Borrowed(_) => Text,
			Cow::Owned(S) => S.into(),
		}
	}

	pub fn value(&self) -> SharedString { self.value.text.clone() }
	pub fn selected_range(&self) -> Range<usize> { self.value.range() }
	pub fn cursor(&self) -> usize { self.value.head }
	pub fn replaced(&self) -> Option<SharedString> { self.replaced.clone() }
	pub fn is_selection_reversed(&self) -> bool { self.value.head < self.value.anchor }

	pub fn set_value(&mut self, Text: impl Into<SharedString>, window: &mut Window, Cx: &mut Context<Self>) {

		let Text = self.normalized(Text.into());
		let Head = if self.rows.is_some() { 0 } else { Text.len() };
		self.value = Value { text: Text, anchor: Head, head: Head, extra: None };
		self.undo.clear();
		self.redo.clear();
		self.composition = None;
		self.typing = None;
		self.scroll = Point::default();
		self.changed(window, Cx);
		self.reveal = false;

	}

	pub fn set_selected_range(&mut self, Range: Range<usize>, Cx: &mut Context<Self>) {
		self.set_selected_range_with_direction(Range, false, Cx);
	}

	pub fn set_selected_range_with_direction(&mut self, Range: Range<usize>, Reversed: bool, Cx: &mut Context<Self>) {

		self.value.select(Range, Reversed);
		if let Some(L) = &mut self.layout { L.set_upstream(None); }
		self.typing = None;
		self.goal_x = None;
		self.reveal = true;
		if self.blink.is_some() { self.reset_blink(Cx); }
		Cx.notify();

	}

	pub fn select_all(&mut self, window: &mut Window, Cx: &mut Context<Self>) {

		self.set_selected_range(0..self.value.text.len(), Cx);
		window.notify_text_selection_changed(&self.focus);

	}

	pub fn insert(&mut self, Text: String, window: &mut Window, Cx: &mut Context<Self>) {
		self.edit(self.cursor()..self.cursor(), &Text, false, window, Cx);
	}

	pub(super) fn changed(&mut self, window: &mut Window, Cx: &mut Context<Self>) {

		self.layout = None;
		self.visual_path.take();
		self.reveal = true;
		self.goal_x = None;
		if self.focus.is_focused(window) { self.reset_blink(Cx); }
		window.notify_text_input_changed(&self.focus);
		Cx.notify();

	}

	pub(super) fn commit(&mut self, Before: Value, Typing: bool, window: &mut Window, Cx: &mut Context<Self>) {

		if Before.text != self.value.text {
			let Join = Typing && self.typing.is_some_and(|T| T.elapsed().as_millis() < 1000);
			self.typing = Typing.then(Instant::now);
			if !Join {
				let Limit = (4 * 1024 * 1024 / Before.text.len().max(1)).clamp(1, 128);
				if self.undo.len() >= Limit { self.undo.drain(..=self.undo.len() - Limit); }
				self.undo.push(Before);
			}
			self.redo.clear();
			Cx.emit(InputEvent::Change);
		}
		self.changed(window, Cx);

	}

	pub(super) fn edit(&mut self, Range: Range<usize>, Text: &str, Typing: bool, window: &mut Window, Cx: &mut Context<Self>) {

		let Text = plain(Text, self.rows, false);
		self.apply_edit(Range, &Text, Typing, window, Cx);

	}

	fn apply_edit(&mut self, Range: Range<usize>, Text: &str, Typing: bool, window: &mut Window, Cx: &mut Context<Self>) {

		let Composition = self.composition.take();
		let Join = Typing && Composition.is_none() && Range.is_empty() && Range.start == self.cursor();
		self.replaced = Some(match &Composition {
			Some(C) => C.before.text[C.before.range()].to_owned().into(),
			None => self.value.text[clip(&self.value.text, Range.clone())].to_owned().into(),
		});
		let Before = Composition.map_or_else(|| self.value.clone(), |C| C.before);
		self.value.replace(Range, Text);
		self.commit(Before, Join, window, Cx);

	}

	pub(super) fn history(&mut self, Redo: bool, window: &mut Window, Cx: &mut Context<Self>) {

		self.unmark_text(window, Cx);
		let (From, To) = if Redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
		if let Some(Value) = From.pop() {
			To.push(std::mem::replace(&mut self.value, Value));
			self.typing = None;
			self.replaced = None;
			self.changed(window, Cx);
			Cx.emit(InputEvent::Change);
		}

	}

	fn target(&self, Range: Option<Range<usize>>) -> Range<usize> {
		Range.map(|R| bytes(&self.value.text, R))
			.or_else(|| self.composition.as_ref().map(|C| C.marked.clone()))
			.unwrap_or_else(|| self.selected_range())
	}

	fn units(&self, R: Range<usize>) -> Range<usize> {
		utf16(&self.value.text, R.start)..utf16(&self.value.text, R.end)
	}
}

impl EntityInputHandler for InputState {
	fn text_for_range(&mut self, Range: Range<usize>, Adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {

		let R = bytes(&self.value.text, Range);
		*Adjusted = Some(self.units(R.clone()));
		Some(self.value.text[R].to_owned())

	}

	fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
		Some(self.value.text.encode_utf16().count())
	}

	fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
		Some(UTF16Selection { range: self.units(self.selected_range()), reversed: self.is_selection_reversed() })
	}

	fn set_selected_text_range(&mut self, Range: Range<usize>, _: &mut Window, Cx: &mut Context<Self>) {
		self.set_selected_range(bytes(&self.value.text, Range), Cx);
	}

	fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
		self.composition.as_ref().map(|C| self.units(C.marked.clone()))
	}

	fn unmark_text(&mut self, window: &mut Window, Cx: &mut Context<Self>) {
		if let Some(C) = self.composition.take() {
			self.replaced = Some(C.before.text[C.before.range()].to_owned().into());
			self.commit(C.before, false, window, Cx);
		}
	}

	fn paste(&mut self, Item: ClipboardItem, window: &mut Window, Cx: &mut Context<Self>) {
		if let Some(Text) = Item.text().filter(|S| !S.is_empty()) {
			if self.value.extra.is_some() {
				let Text = list_text(&Text);
				self.batch(&Text, true, None, window, Cx);
			} else {
				let Text = plain(&Text, self.rows, true);
				self.apply_edit(self.target(None), &Text, false, window, Cx);
			}
		}
	}

	fn replace_text_in_range(&mut self, Range: Option<Range<usize>>, Text: &str, window: &mut Window, Cx: &mut Context<Self>) {
		if Range.is_none() && self.value.extra.is_some() {
			self.batch(Text, false, None, window, Cx);
		} else {
			self.edit(self.target(Range), Text, Text.graphemes(true).take(2).count() == 1, window, Cx);
		}
	}

	fn replace_and_mark_text_in_range(&mut self, Range: Option<Range<usize>>, Text: &str, Selection: Option<Range<usize>>, window: &mut Window, Cx: &mut Context<Self>) {

		let Target = self.target(Range);
		let Before = self.composition.take().map_or_else(|| self.value.clone(), |C| C.before);
		let Marked = self.value.preedit(Target, &plain(Text, self.rows, false), Selection);
		self.composition = Some(Composition { before: Before, marked: Marked });
		self.changed(window, Cx);

	}

	fn bounds_for_range(&mut self, Range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {

		let R = bytes(&self.value.text, Range);
		Some(self.layout.as_ref()?.bounds(R))

	}

	fn selection_bounds_for_range(&mut self, Range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Vec<Bounds<Pixels>> {

		let mut Bands = Vec::new();
		if let Some(Layout) = &self.layout {
			Layout.bands(bytes(&self.value.text, Range), |B| Bands.push(B));
		}
		Bands

	}

	fn character_index_for_point(&mut self, At: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
		Some(utf16(&self.value.text, self.layout.as_ref()?.hit(At)))
	}

	fn text_input_configuration(&mut self, _: &mut Window, _: &mut Context<Self>) -> gpui::TextInputConfiguration {

		use gpui::TextInputAction::*;
		gpui::TextInputConfiguration {
			input_action: if matches!(self.rows, Some(Rows::List { .. })) { Enter } else { Done },
			autocorrect: false, suggestions: false, ..Default::default()
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn pasted_windows_lines_remain_separate_words() {

		assert_eq!(plain("a\r\nb\tc\nd", None, true), "a bc d");
		assert_eq!(plain("a\r\nb\tc\nd", None, false), "abcd");
		assert_eq!(plain("a\r\nb\tc\nd", Some(Rows::List { min: 2, max: 8 }), true), "a\nb\tc\nd");

	}

	#[test]
	fn wrapped_names_keep_the_caret_before_the_extension_after_paste() {

		let Rows = Some(Rows::Name { max: 3 });
		let mut V = Value { text: "old.txt".into(), ..Default::default() };
		V.replace(0..3, &plain("a\r\n猫\n", Rows, true));
		assert_eq!(V.text.as_str(), "a猫.txt");
		assert_eq!(V.range(), 4..4);
		assert_eq!(plain("a\rb\nc", Rows, false), "abc");
		assert!(matches!(plain("file.txt", Rows, true), Cow::Borrowed(_)));

	}

	#[test]
	fn platform_offsets_never_cut_through_a_surrogate_or_scalar() {

		let S = "a😀ب";
		assert_eq!(bytes(S, 2..2), 1..1);
		assert_eq!(bytes(S, 2..4), 1..7);
		assert_eq!(bytes(S, 1..2), 1..5);
		assert_eq!(bytes(S, 3..99), 5..7);
		for I in [0, 1, 5, 7] { assert_eq!(bytes(S, utf16(S, I)..utf16(S, I)), I..I); }

	}

	#[test]
	fn preedit_offsets_are_relative_to_the_mark_and_commit_replaces_only_that_mark() {

		let mut V = Value { text: "猫.txt".into(), ..Default::default() };
		let Mark = V.preedit(3..3, "😀a", Some(2..3));
		assert_eq!(Mark, 3..8);
		assert_eq!(V.range(), 7..8);
		let Mark = V.preedit(Mark, "に", None);
		assert_eq!(V.range(), 6..6);
		V.replace(Mark, "日");
		assert_eq!(V.text.as_str(), "猫日.txt");

	}

	#[test]
	fn replacing_reversed_selection_preserves_the_original_for_undo() {

		let mut V = Value { text: "a😀b".into(), ..Value::default() };
		V.select(2..4, true);
		assert_eq!((V.anchor, V.head), (5, 1));
		let Original = V.clone();
		V.replace(V.range(), "文");
		assert_eq!(V.text.as_str(), "a文b");
		assert_eq!(V.range(), 4..4);
		assert_eq!(Original.range(), 1..5);

	}
}

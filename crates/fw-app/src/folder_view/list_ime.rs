use std::ops::Range;

use super::*;

#[derive(Default)]
pub(super) struct Composition {
	text: String,
	goes_on: bool,
}

impl Composition {
	pub(super) fn is_open(&self) -> bool {
		!self.text.is_empty()
	}
}

fn writes_with_input_method(Id: &str) -> bool {

	let Language = Id.get(Id.len().saturating_sub(4)..).and_then(|L| u16::from_str_radix(L, 16).ok());
	Id.len() == 8 && matches!(Language.map(|L| L & 0x3ff), Some(0x04 | 0x11 | 0x12))

}

fn from_input_method(Composing: bool, Text: &str) -> bool {

	let Wide = |C: char| matches!(C, '\u{1100}'..='\u{11FF}' | '\u{2E80}'..='\u{A4CF}' | '\u{AC00}'..='\u{D7FF}' | '\u{F900}'..='\u{FAFF}' | '\u{FE30}'..='\u{FE4F}' | '\u{FF00}'..='\u{FFEF}' | '\u{20000}'..='\u{3FFFF}');
	!Text.is_empty() && !Text.chars().any(char::is_control) && (Composing || Text.chars().any(Wide))

}

impl FolderView {
	fn takes_input_method(&self, Cx: &App) -> bool {
		self.renaming.is_none()
			&& !matches!(self.location(), Location::Settings | Location::DiskUsage(_) | Location::Downloads | Location::WhatsNew | Location::RecycleBin)
			&& crate::keymap_editor::capturing(Cx).is_none()
			&& writes_with_input_method(Cx.keyboard_layout().id())
	}

	pub(super) fn input_method_layer(&mut self, p: &Palette, Window: &mut Window, Cx: &mut Context<Self>) -> Option<AnyElement> {

		if !self.focus.is_focused(Window) || !self.takes_input_method(Cx) {
			self.composition = Composition::default();
			return None;
		}
		let (View, Focus) = (Cx.entity(), self.focus.clone());
		let Takes = canvas(|_, _, _| (), move |Bounds, _, Window, Cx| Window.handle_input(&Focus, ElementInputHandler::new(Bounds, View), Cx));
		let Shown = self.composition.is_open().then(|| {
			div()
				.absolute()
				.left(px(8.0f32))
				.top(px(8.0f32))
				.h(px(30.0f32))
				.px_3()
				.flex()
				.items_center()
				.rounded(theme::RADIUS_SM)
				.bg(p.card_bg)
				.border_1()
				.border_color(p.border)
				.shadow_md()
				.text_sm()
				.child(self.composition.text.clone())
		});
		Some(div().absolute().inset_0().child(Takes.absolute().inset_0()).children(Shown).into_any_element())

	}
}

impl EntityInputHandler for FolderView {
	fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
		None
	}

	fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {

		let End = self.composition.text.encode_utf16().count();
		Some(UTF16Selection { range: End..End, reversed: false })

	}

	fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
		self.composition.is_open().then(|| 0..self.composition.text.encode_utf16().count())
	}

	fn unmark_text(&mut self, _: &mut Window, Cx: &mut Context<Self>) {

		self.composition = Composition::default();
		Cx.notify();

	}

	fn replace_text_in_range(&mut self, _: Option<Range<usize>>, Text: &str, _: &mut Window, Cx: &mut Context<Self>) {

		let Composition = std::mem::take(&mut self.composition);
		if Composition.is_open() {
			Cx.notify();
		}
		if from_input_method(Composition.is_open(), Text) {
			let Now = Instant::now();
			if Composition.goes_on {
				self.typeahead.1 = Now;
			}
			self.typed_text(Text, Now, Cx);
		}

	}

	fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, Text: &str, _: Option<Range<usize>>, _: &mut Window, Cx: &mut Context<Self>) {

		if !self.composition.is_open() {
			self.composition.goes_on = !self.typeahead.0.is_empty() && self.typeahead.1.elapsed() <= TYPEAHEAD_PAUSE;
		}
		self.composition.text = Text.to_string();
		Cx.notify();

	}

	fn paste(&mut self, _: ClipboardItem, _: &mut Window, _: &mut Context<Self>) {}

	fn bounds_for_range(&mut self, _: Range<usize>, List: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
		Some(Bounds::new(List.origin + point(px(8.0f32), px(8.0f32 + 30.0f32 / 2.)), size(px(1.), px(30.0f32))))
	}

	fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
		None
	}

	fn accepts_text_input(&self, _: &mut Window, Cx: &mut Context<Self>) -> bool {
		self.takes_input_method(Cx)
	}
}

#[cfg(test)]
mod tests {
	use super::{from_input_method, writes_with_input_method};

	#[test]
	fn only_the_keyboards_of_languages_written_with_an_input_method_turn_it_on() {

		for Id in ["00000804", "00000404", "00000C04", "E0200804", "00000411", "00000412"] {
			assert!(writes_with_input_method(Id), "{Id}");
		}
		for Id in ["00000409", "0000041F", "00000415", "00000407", "unknown", "", "com.apple.keylayout.US", "拼音"] {
			assert!(!writes_with_input_method(Id), "{Id}");
		}

	}

	#[test]
	fn a_key_the_list_has_handled_does_not_count_again() {
		for Typed in ["p", "P", "ş", "é", " ", "\r", "\u{8}", ""] {
			assert!(!from_input_method(false, Typed), "{Typed:?}");
		}
	}

	#[test]
	fn what_an_input_method_writes_is_taken() {

		for Chosen in ["苹果", "りんご", "사과", "【", "，"] {
			assert!(from_input_method(false, Chosen), "{Chosen}");
		}
		assert!(from_input_method(true, "ping"), "Enter leaves the letters as they are");
		assert!(!from_input_method(true, ""), "Escape: nothing was chosen");

	}
}

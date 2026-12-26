use super::InputState;
use gpui::{A11ySubtreeBuilder, Context, Div, Role, Stateful, StatefulInteractiveElement, Window, accesskit};
use unicode_segmentation::UnicodeSegmentation;

impl InputState {
	pub(super) fn accessible(&self, Field: Stateful<Div>, window: &Window, Cx: &Context<Self>) -> Stateful<Div> {

		let Role = if self.masked { Role::PasswordInput }
			else if self.rows.is_some() { Role::MultilineTextInput } else { Role::TextInput };
		let Field = Field.role(Role);
		if !window.is_a11y_active() { return Field; }
		let Focus = self.focus.clone();
		let mut Field = Field.on_a11y_action(accesskit::Action::Focus, move |_, window, Cx| {
			Focus.focus(window, Cx);
		});
		if !self.placeholder.is_empty() {
			Field = Field.aria_label(self.placeholder.clone()).aria_placeholder(self.placeholder.clone());
		}
		let Full = self.rows.is_none() || self.value.text.len() <= 1024 * 1024;
		if Full {
			let Entity = Cx.entity();
			Field = Field.on_a11y_action(accesskit::Action::SetValue, move |Data, window, Cx| {
				if let Some(accesskit::ActionData::Value(text)) = Data {
					Entity.update(Cx, |S, Cx| S.edit(0..S.value.text.len(), text, false, window, Cx));
				}
			});
		}
		if self.masked { return Field; }
		if Full { Field = Field.aria_value(self.value()); }
		let Value = self.value.clone();
		let Scale = window.scale_factor();
		let Geometry = self.layout.as_ref().filter(|_| self.rows.is_none()).map(|L| {
			Value.text.grapheme_indices(true).map(|(I, G)| {
				let B = L.bounds(I..I + G.len());
				accesskit::Rect {
					x0: (f32::from(B.left()) * Scale) as f64, x1: (f32::from(B.right()) * Scale) as f64,
					y0: (f32::from(B.top()) * Scale) as f64, y1: (f32::from(B.bottom()) * Scale) as f64,
				}
			}).collect::<Vec<_>>()
		});
		Field.a11y_synthetic_children(move |Builder| text_runs(Builder, &Value.text, Value.anchor, Value.head, Full, Geometry.as_deref()))

	}
}

pub(crate) fn text_runs(Builder: &mut A11ySubtreeBuilder, text: &str, From: usize, To: usize, Full: bool, Geometry: Option<&[accesskit::Rect]>) {

	let mut Start = if Full { 0 } else { text.floor_char_boundary(To.saturating_sub(2048)) };
	let End = if Full { text.len() } else { text.ceil_char_boundary((To + 2048).min(text.len())) };
	let mut Anchor = None;
	let mut Focus = None;
	let mut Run = 0usize;
	let mut Chars = 0;
	let mut Continued = false;
	loop {
		let Id = Builder.synthetic_node_id(("field-text", Run));
		let mut Lengths = Vec::new();
		let mut Bytes = 0;
		for G in text[Start..End].graphemes(true).take(255) {
			let Ok(Len) = u8::try_from(G.len()) else { return };
			Lengths.push(Len);
			Bytes += G.len();
			if G == "\n" { break; }
		}
		let Chunk = &text[Start..Start + Bytes];
		let Position = |Offset| {
			if Offset < Start || Offset > Start + Bytes { return None; }
			Some(accesskit::TextPosition {
				node: Id, character_index: Chunk.grapheme_indices(true).take_while(|(I, _)| Start + I < Offset).count(),
			})
		};
		Anchor = Position(From).or(Anchor);
		Focus = Position(To).or(Focus);
		let mut Node = accesskit::Node::new(Role::TextRun);
		Node.set_value(Chunk);
		Node.set_character_lengths(Lengths.as_slice());
		let mut Words = Chunk.unicode_word_indices().peekable();
		let mut Starts = Vec::new();
		for (N, (I, _)) in Chunk.grapheme_indices(true).enumerate() {
			if Words.next_if(|(At, _)| *At == I).is_some() { Starts.push(N as u8); }
		}
		Node.set_word_starts(Starts.as_slice());
		Node.set_text_direction(if super::first_strong_is_rtl(Chunk) {
			accesskit::TextDirection::RightToLeft
		} else { accesskit::TextDirection::LeftToRight });
		if let Some(Rects) = Geometry.and_then(|All| All.get(Chars..Chars + Lengths.len()))
			&& let Some(First) = Rects.first() {
			let Bounds = Rects.iter().fold(*First, |All, R| All.union(*R));
			Node.set_bounds(Bounds);
			let X: Vec<f32> = Rects.iter().map(|R| (R.x0 - Bounds.x0) as f32).collect();
			let Widths: Vec<f32> = Rects.iter().map(|R| (R.x1 - R.x0) as f32).collect();
			Node.set_character_positions(X.as_slice());
			Node.set_character_widths(Widths.as_slice());
		}
		Chars += Lengths.len();
		if Continued { Node.set_previous_on_line(Builder.synthetic_node_id(("field-text", Run - 1))); }
		Start += Bytes;
		Continued = Start < End && !Chunk.ends_with('\n');
		if Continued { Node.set_next_on_line(Builder.synthetic_node_id(("field-text", Run + 1))); }
		Builder.push_child(Id, Node);
		if Start == End && !Chunk.ends_with('\n') { break; }
		Run += 1;
	}
	if let (Some(Anchor), Some(Focus)) = (Anchor, Focus) {
		Builder.parent_node().set_text_selection(accesskit::TextSelection { anchor: Anchor, focus: Focus });
	}

}

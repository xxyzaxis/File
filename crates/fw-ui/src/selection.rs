use crate::{Theme, input, tokens};
use gpui::*;
use std::{any::TypeId, cell::RefCell, ops::Range, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

gpui::actions!(fw_selection, [CopyText, SelectText]);

pub(crate) fn bindings() -> [KeyBinding; 3] {

	let Context = Some("FwSelection");
	[
		KeyBinding::new("ctrl-c", CopyText, Context),
		KeyBinding::new("ctrl-insert", CopyText, Context),
		KeyBinding::new("ctrl-a", SelectText, Context),
	]

}

pub trait TextBlock {
	fn text(&self) -> &str;
	fn separator(&self) -> &'static str { "\n" }
	fn contains(&self, Position: Point<Pixels>) -> bool;
	fn caret(&self, Position: Point<Pixels>) -> usize;
	fn unit(&self, At: usize, Clicks: usize) -> Range<usize>;
}

#[derive(Clone)]
enum Content {
	Plain(SharedString, TextLayout),
	Custom(Rc<dyn TextBlock>),
}

impl Content {
	fn text(&self) -> &str {
		match self {
			Self::Plain(Text, _) => Text,
			Self::Custom(Block) => Block.text(),
		}
	}

	fn separator(&self) -> &'static str {
		match self {
			Self::Plain(..) => "\n",
			Self::Custom(Block) => Block.separator(),
		}
	}

	fn same_text(&self, Other: &Self) -> bool {
		match (self, Other) {
			(Self::Plain(A, _), Self::Plain(B, _)) => A == B,
			(Self::Custom(A), Self::Custom(B)) => Rc::ptr_eq(A, B) || A.text() == B.text(),
			_ => false,
		}
	}

	fn contains(&self, P: Point<Pixels>) -> bool {
		match self {
			Self::Plain(_, Layout) => Layout.index_for_position(P).is_ok(),
			Self::Custom(Block) => Block.contains(P),
		}
	}

	fn unit(&self, P: Point<Pixels>, Clicks: usize) -> Range<usize> {

		let Text = self.text();
		let At = match self {
			Self::Custom(Block) => Block.caret(P),
			Self::Plain(_, Layout) => {
				match Layout.index_for_position(P) {
					Ok(At) if Clicks == 1 => nearest(Text, Layout, At, P),
					Ok(At) | Err(At) => At,
				}
			}
		};
		let At = Text.floor_char_boundary(At.min(Text.len()));
		if Clicks == 1 { return At..At; }
		match self {
			Self::Custom(Block) => Block.unit(At, Clicks),
			Self::Plain(..) => plain_unit(Text, At, Clicks),
		}

	}
}

fn nearest(Text: &str, Layout: &TextLayout, At: usize, P: Point<Pixels>) -> usize {

	let Some(Rest) = Text.get(At..) else { return At };
	let Some(G) = Rest.graphemes(true).next() else { return At };
	if G.contains('\n') { return At; }
	let After = At + G.len();
	let (Some(Left), Some(Right)) = (Layout.position_for_index(At), Layout.position_for_index(After)) else { return At };
	if P.y < Right.y || P.y >= Right.y + Layout.line_height() { return At; }
	let X = if Left.y == Right.y { Left.x } else { Layout.bounds().left() };
	if (P.x - Right.x).abs() < (P.x - X).abs() { After } else { At }

}

fn plain_unit(Text: &str, At: usize, Clicks: usize) -> Range<usize> {

	let Start = Text[..At].rfind('\n').map_or(0, |I| I + 1);
	let end = Text[At..].find('\n').map_or(Text.len(), |I| At + I);
	if Clicks >= 3 || Start == end { return Start..end; }
	let Hit = At.min(end - 1);
	Text[Start..end].split_word_bound_indices().find_map(|(I, Word)| {
		let range = Start + I..Start + I + Word.len();
		range.contains(&Hit).then_some(range)
	}).unwrap_or(At..At)

}

struct Block {
	id: GlobalElementId,
	hit: Hitbox,
	content: Content,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct End {
	block: usize,
	bytes: Range<usize>,
}

#[derive(Clone, PartialEq, Eq)]
struct Span {
	anchor: End,
	head: End,
	clicks: usize,
}

impl Span {
	fn all(First: usize, Last: usize, Len: usize) -> Self {

		let Anchor = End { block: First, bytes: 0..0 };
		let Head = End { block: Last, bytes: Len..Len };
		Self { anchor: Anchor, head: Head, clicks: 1 }

	}

	fn range(&self, Block: usize, Len: usize) -> Option<Range<usize>> {

		let (A, B) = (&self.anchor, &self.head);
		let (Start, end) = if A.block == B.block {
			if Block != A.block { return None; }
			(A.bytes.start.min(B.bytes.start), A.bytes.end.max(B.bytes.end))
		} else {
			let (Lo, Hi) = if A.block < B.block { (A, B) } else { (B, A) };
			if Block < Lo.block || Block > Hi.block { return None; }
			(if Block == Lo.block { Lo.bytes.start } else { 0 }, if Block == Hi.block { Hi.bytes.end } else { Len })
		};
		(Start < end && end <= Len).then_some(Start..end)

	}

	fn copy<'a>(&self, Blocks: impl Iterator<Item = (&'a str, &'static str)>) -> String {

		let mut Text = String::new();
		let First = self.anchor.block.min(self.head.block);
		let Last = self.anchor.block.max(self.head.block);
		let mut Started = false;
		for (I, (Source, Separator)) in Blocks.enumerate().take(Last + 1).skip(First) {
			let Part = self.range(I, Source.len()).and_then(|R| Source.get(R));
			if Part.is_none() && !Source.is_empty() { continue; }
			if Started { Text.push_str(Separator); }
			Text.push_str(Part.unwrap_or_default());
			Started = true;
		}
		Text

	}
}

#[derive(Default)]
struct State {
	blocks: Vec<Block>,
	span: Option<Span>,
	dragging: bool,
	scroll_pending: bool,
	pointer: Point<Pixels>,
	scrolled: bool,
}

impl State {
	fn clear(&mut self) -> bool {

		self.dragging = false;
		self.scrolled = false;
		self.span.take().is_some()

	}

	fn hit(&self, P: Point<Pixels>, Window: &Window) -> Option<usize> {
		self.blocks.iter().rposition(|B| B.hit.bounds.contains(&P) && B.hit.is_hovered(Window) && B.content.contains(P))
	}

	fn press(&mut self, Block: usize, P: Point<Pixels>, Clicks: usize, Shift: bool) {

		let Extend = Shift && Clicks == 1;
		let Clicks = self.span.as_ref().filter(|_| Extend).map_or(Clicks.max(1), |S| S.clicks);
		let Head = End { block: Block, bytes: self.blocks[Block].content.unit(P, Clicks) };
		let Anchor = self.span.as_ref().filter(|_| Extend).map_or_else(|| Head.clone(), |S| S.anchor.clone());
		self.span = Some(Span { anchor: Anchor, head: Head, clicks: Clicks });
		self.pointer = P;
		self.dragging = true;

	}

	fn drag(&mut self, P: Point<Pixels>) -> bool {

		if !self.dragging { return false; }
		self.pointer = P;
		let Some(span) = self.span.as_mut() else { return false };
		let Some((Block, B, _)) = self.blocks.iter().enumerate().filter_map(|(I, B)| {
			let R = B.hit.bounds.intersect(&B.hit.content_mask.bounds);
			(R.size.width > px(0.) && R.size.height > px(0.)).then_some((I, B, distance(R, P)))
		}).min_by_key(|(_, _, distance)| *distance) else { return false };
		let Head = End { block: Block, bytes: B.content.unit(P, span.clicks) };
		if Head == span.head { return false; }
		span.head = Head;
		true

	}
}

fn distance(R: Bounds<Pixels>, P: Point<Pixels>) -> (Pixels, Pixels) {
	((R.top() - P.y).max(P.y - R.bottom()).max(px(0.)), (R.left() - P.x).max(P.x - R.right()).max(px(0.)))
}

#[derive(Clone)]
pub struct Selection {
	state: Rc<RefCell<State>>,
	focus: FocusHandle,
	viewer: bool,
}

impl Selection {
	pub fn for_window(Window: &mut Window, Cx: &mut App) -> Self {

		thread_local! { static ROOT: GlobalElementId = GlobalElementId::default(); }
		ROOT.with(|Id| Window.with_element_state_mut(Id, |Slot: &mut Option<Self>, _| {
			Slot.get_or_insert_with(|| Self { state: Rc::default(), focus: Cx.focus_handle(), viewer: false }).clone()
		}))

	}

	pub fn viewer(mut self) -> Self {

		self.viewer = true;
		self

	}

	pub fn is_selectable_at(&self, P: Point<Pixels>, Window: &Window) -> bool {
		self.state.borrow().hit(P, Window).is_some()
	}

	pub(crate) fn block_bounds(&self, Id: &ElementId) -> Option<Bounds<Pixels>> {
		self.state.borrow().blocks.iter().find(|B| B.id.contains(Id)).map(|B| B.hit.bounds)
	}

	pub fn copy(&self, Cx: &mut App) -> bool {

		let State = self.state.borrow();
		let Some(span) = &State.span else { return false };
		let Text = span.copy(State.blocks.iter().map(|B| (B.content.text(), B.content.separator())));
		drop(State);
		if Text.is_empty() { return false; }
		Cx.write_to_clipboard(ClipboardItem::new_string(Text));
		true

	}

	pub fn clear(&self, Window: &mut Window) {
		if self.state.borrow_mut().clear() { Window.refresh(); }
	}

	pub fn select_document(&self, Id: ElementId, Window: &mut Window) -> bool {

		let mut State = self.state.borrow_mut();
		let Inside = |B: &Block| B.id.contains(&Id);
		let Some(First) = State.blocks.iter().position(Inside) else { return false };
		let Last = State.blocks.iter().rposition(Inside).unwrap();
		let Len = State.blocks[Last].content.text().len();
		State.span = Some(Span::all(First, Last, Len));
		State.dragging = false;
		Window.refresh();
		true

	}

	fn select_all(&self, Window: &mut Window) -> bool {

		let mut State = self.state.borrow_mut();
		let Some(span) = &State.span else { return false };
		let Block = span.anchor.block;
		let Document = ElementId::from(crate::text::DOCUMENT);
		if State.blocks[Block].id.contains(&Document) {
			drop(State);
			return self.select_document(Document, Window);
		}
		let Len = State.blocks[Block].content.text().len();
		State.span = Some(Span::all(Block, Block, Len));
		State.dragging = false;
		Window.refresh();
		true

	}

	fn register(&self, Id: &GlobalElementId, Hit: Hitbox, Content: Content) -> Registration {

		let mut State = self.state.borrow_mut();
		let Index = State.blocks.len();
		State.blocks.push(Block { id: Id.clone(), hit: Hit, content: Content });
		Registration { state: self.state.clone(), index: Index }

	}

	pub fn register_block(&self, Id: &GlobalElementId, Hit: Hitbox, Block: Rc<dyn TextBlock>) -> Registration {
		self.register(Id, Hit, Content::Custom(Block))
	}

	fn begin(&self, Block: usize, P: Point<Pixels>, Clicks: usize, Shift: bool, Window: &mut Window) {

		self.state.borrow_mut().press(Block, P, Clicks, Shift);
		Window.refresh();

	}

	fn listeners(&self, Window: &mut Window) {

		let Selection = self.clone();
		Window.on_mouse_event(move |E: &MouseDownEvent, Phase, Window, Cx| {
			if E.button != MouseButton::Left || !Bounds::new(Point::default(), Window.viewport_size()).contains(&E.position) { return; }
			if Phase.capture() {
				if !E.modifiers.shift || !Selection.is_selectable_at(E.position, Window) { Selection.clear(Window); }
				return;
			}
			let Hit = Selection.state.borrow().hit(E.position, Window);
			if let Some(Block) = Hit {
				Selection.begin(Block, E.position, E.click_count, E.modifiers.shift, Window);
				Window.focus(&Selection.focus, Cx);
				Cx.stop_propagation();
			}
		});
		let Selection = self.clone();
		Window.on_mouse_event(move |E: &LongPressEvent, Phase, Window, Cx| {
			if !Phase.bubble() || E.phase != TouchPhase::Started { return; }
			let Hit = Selection.state.borrow().blocks.iter().rposition(|B| {
				B.hit.bounds.contains(&E.position) && B.hit.is_hovered_at(E.position, Window) && B.content.contains(E.position)
			});
			if let Some(Block) = Hit {
				Selection.begin(Block, E.position, 2, false, Window);
				Window.focus(&Selection.focus, Cx);
				Selection.state.borrow_mut().dragging = false;
				Cx.stop_propagation();
			}
		});
		let Selection = self.clone();
		Window.on_mouse_event(move |E: &MouseMoveEvent, Phase, Window, _| {
			if !Phase.capture() { return; }
			let mut State = Selection.state.borrow_mut();
			if !State.dragging { return; }
			if E.pressed_button != Some(MouseButton::Left) {
				State.dragging = false;
			} else {
				if State.drag(E.position) { Window.refresh(); }
				drop(State);
				Selection.scroll(E.position, Window);
			}
		});
		let State = self.state.clone();
		Window.on_mouse_event(move |_: &ScrollEvent, Phase, _, _| {
			let mut State = State.borrow_mut();
			if !State.dragging { return; }
			if Phase.capture() { State.scrolled = true; }
		});
		let State = self.state.clone();
		Window.on_mouse_event(move |_: &MouseUpEvent, Phase, _, _| {
			if Phase.capture() { State.borrow_mut().dragging = false; }
		});
		let State = self.state.clone();
		Window.on_mouse_event(move |_: &MouseExitEvent, Phase, _, _| {
			if Phase.capture() { State.borrow_mut().dragging = false; }
		});

	}

	fn scroll(&self, P: Point<Pixels>, Window: &mut Window) {

		let mut State = self.state.borrow_mut();
		if State.scroll_pending || !State.dragging { return; }
		let Some(span) = &State.span else { return };
		let Hit = &State.blocks[span.head.block].hit;
		let View = Hit.content_mask.bounds;
		let Edge = tokens::selection::SCROLL_EDGE;
		let Inset = tokens::BORDER;
		if View.size.height <= Edge * 2. || View.size.width <= Inset * 2. { return; }
		let Dy = scroll_delta(P.y, View.top(), View.bottom(), Edge);
		if Dy == px(0.) { return; }
		let Pos = point(P.x.clamp(View.left() + Inset, View.right() - Inset), P.y.clamp(View.top() + Inset, View.bottom() - Inset));
		let Before = Hit.bounds.origin;
		let Block = span.head.block;
		State.scroll_pending = true;
		let Selection = self.clone();
		Window.on_next_frame(move |Window, Cx| {
			let Current = Selection.state.borrow().pointer;
			if !Selection.state.borrow().dragging || Current != P {
				Selection.state.borrow_mut().scroll_pending = false;
				Selection.scroll(Current, Window);
				return;
			}
			Window.dispatch_event(ScrollEvent { position: Pos, delta: ScrollDelta::Pixels(point(px(0.), Dy)), ..Default::default() }.to_platform_input(), Cx);
			Window.on_next_frame(move |Window, _| {
				let mut State = Selection.state.borrow_mut();
				State.scroll_pending = false;
				let Current = State.pointer;
				if !State.dragging || (Current == P && State.blocks.get(Block).is_none_or(|B| B.hit.bounds.origin == Before)) { return; }
				drop(State);
				Selection.scroll(Current, Window);
			});
		});

	}
}

fn scroll_delta(Y: Pixels, Top: Pixels, Bottom: Pixels, Edge: Pixels) -> Pixels {
	(Top + Edge - Y).clamp(px(0.), Edge) - (Y - Bottom + Edge).clamp(px(0.), Edge)
}

pub struct Registration {
	state: Rc<RefCell<State>>,
	index: usize,
}

impl Registration {
	pub fn accessible(&self, Builder: &mut A11ySubtreeBuilder) {

		let range = self.range().unwrap_or_default();
		let State = self.state.borrow();
		let Text = State.blocks[self.index].content.text();
		input::text_runs(Builder, Text, range.start, range.end, Text.len() <= 1024 * 1024, None);

	}

	pub fn range(&self) -> Option<Range<usize>> {

		let State = self.state.borrow();
		let Text = State.blocks.get(self.index)?.content.text();
		let range = State.span.as_ref()?.range(self.index, Text.len())?;
		Text.get(range.clone()).map(|_| range)

	}
}

pub struct Previous([(GlobalElementId, Content); 2]);

impl Element for Selection {
	type RequestLayoutState = ();
	type PrepaintState = Option<Previous>;

	fn id(&self) -> Option<ElementId> { None }
	fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

	fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Window: &mut Window, Cx: &mut App) -> (LayoutId, ()) {

		let mut Style = Style::default();
		Style.position = Position::Absolute;
		(Window.request_layout(Style, None, Cx), ())

	}

	fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), Window: &mut Window, Cx: &mut App) -> Option<Previous> {

		Window.set_focus_handle(&self.focus, Cx);
		let mut State = self.state.borrow_mut();
		let previous = State.span.as_ref().map(|S| Previous([&S.anchor, &S.head].map(|end| {
			let B = &State.blocks[end.block];
			(B.id.clone(), B.content.clone())
		})));
		State.blocks.clear();
		previous

	}

	fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), previous: &mut Option<Previous>, Window: &mut Window, _: &mut App) {

		let mut State = self.state.borrow_mut();
		if let Some(Previous(Old)) = previous.take() {
			let [Anchor, Head] = Old.map(|(Id, Content)| {
				State.blocks.iter().position(|B| B.id == Id && B.content.same_text(&Content))
			});
			if let (Some(A), Some(B), Some(S)) = (Anchor, Head, State.span.as_mut()) {
				S.anchor.block = A;
				S.head.block = B;
			} else {
				State.clear();
			}
		}
		if State.blocks.is_empty() { return; }
		if std::mem::take(&mut State.scrolled) {
			let P = State.pointer;
			State.drag(P);
		}
		drop(State);
		self.listeners(Window);
		if self.viewer || !self.focus.is_focused(Window) { return; }
		Window.set_key_context(KeyContext::parse("FwSelection").unwrap());
		let Selection = self.clone();
		Window.on_action(TypeId::of::<CopyText>(), move |_, Phase, _, Cx| {
			if Phase.bubble() && !Selection.copy(Cx) { Cx.propagate(); }
		});
		let Selection = self.clone();
		Window.on_action(TypeId::of::<SelectText>(), move |_, Phase, Window, Cx| {
			if Phase.bubble() && !Selection.select_all(Window) { Cx.propagate(); }
		});

	}
}

pub struct SelectableText {
	id: ElementId,
	text: SharedString,
	styled: StyledText,
	link: Option<usize>,
}

impl SelectableText {
	pub fn new(Id: impl Into<ElementId>, Text: impl Into<SharedString>) -> Self {

		let Text = Text.into();
		Self { id: Id.into(), styled: StyledText::new(Text.clone()), text: Text, link: None }

	}

	pub fn link_from(mut self, Start: usize, Color: Hsla) -> Self {

		if Start < self.text.len() && self.text.is_char_boundary(Start) {
			self.link = Some(Start);
			self.styled = self.styled.with_highlights([(Start..self.text.len(), HighlightStyle {
				color: Some(Color),
				underline: Some(UnderlineStyle { color: Some(Color), thickness: tokens::BORDER, wavy: false }),
				..Default::default()
			})]);
		}
		self

	}
}

impl Element for SelectableText {
	type RequestLayoutState = ();
	type PrepaintState = Registration;

	fn id(&self) -> Option<ElementId> { Some(self.id.clone()) }
	fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
	fn a11y_role(&self) -> Option<Role> { Some(Role::Document) }

	fn a11y_synthetic_children(&mut self, Registration: &mut Registration, Builder: &mut A11ySubtreeBuilder) {
		Registration.accessible(Builder);
	}

	fn request_layout(&mut self, Id: Option<&GlobalElementId>, Inspector: Option<&InspectorElementId>, Window: &mut Window, Cx: &mut App) -> (LayoutId, ()) {
		self.styled.request_layout(Id, Inspector, Window, Cx)
	}

	fn prepaint(&mut self, Id: Option<&GlobalElementId>, Inspector: Option<&InspectorElementId>, Bounds: Bounds<Pixels>, Layout: &mut (), Window: &mut Window, Cx: &mut App) -> Registration {

		self.styled.prepaint(Id, Inspector, Bounds, Layout, Window, Cx);
		let Hit = Window.insert_hitbox(Bounds, HitboxBehavior::Normal);
		Selection::for_window(Window, Cx).register(Id.unwrap(), Hit, Content::Plain(self.text.clone(), self.styled.layout().clone()))

	}

	fn paint(&mut self, Id: Option<&GlobalElementId>, Inspector: Option<&InspectorElementId>, Bounds: Bounds<Pixels>, Layout: &mut (), Registration: &mut Registration, Window: &mut Window, Cx: &mut App) {

		let Shaped = self.styled.layout();
		let State = Registration.state.borrow();
		let Hit = &State.blocks[Registration.index].hit;
		if Hit.is_hovered(Window) && let Ok(Byte) = Shaped.index_for_position(Window.mouse_position()) {
			let Link = self.link.is_some_and(|Start| Byte >= Start);
			Window.set_cursor_style(if Link { CursorStyle::PointingHand } else { CursorStyle::IBeam }, Hit);
		}
		if let Some(range) = Registration.range() {
			paint_range(Shaped, &self.text, range, Cx.global::<Theme>().selection(), Window);
		}
		self.styled.paint(Id, Inspector, Bounds, Layout, &mut (), Window, Cx);

	}
}

fn paint_range(Layout: &TextLayout, Text: &str, range: Range<usize>, Color: Hsla, Window: &mut Window) {

	let Bounds = Layout.bounds();
	let Clip = Window.content_mask().bounds;
	let H = Layout.line_height();
	let Align = Window.text_style().text_align;
	let Align = if Window.is_layout_rtl() { mirrored_text_align(Align) } else { Align };
	let mut Y = Bounds.top();
	let mut Start = 0;
	for Line in Layout.line_layouts() {
		if Start >= range.end || Y >= Clip.bottom() { break; }
		let Bottom = Y + H * Line.row_count();
		let end = Start + Line.len();
		if end >= range.start && Bottom > Clip.top() {
			let A = range.start.saturating_sub(Start);
			let B = range.end.min(end) - Start;
			let Rtl = Text.get(Start..end).is_some_and(|S| !S.is_ascii() && input::has_rtl(S));
			let Placed = Line.placed(H, Align, Bounds.size.width);
			if Rtl {
				for (I, Row) in Line.rows().enumerate() {
					let Glyphs = Row.runs().flat_map(|(_, G)| G.iter()).map(|G| (G.index, G.position.x - Row.start_x()));
					let Left = Bounds.left() + match Align {
						TextAlign::Right => Bounds.size.width - Row.width(),
						TextAlign::Center => (Bounds.size.width - Row.width()) / 2.,
						_ => px(0.),
					};
					input::Edges::new(Glyphs, Row.width()).spans(A..B, |X| {
						Window.paint_quad(fill(Bounds::new(point(Left + X.start, Y + H * I), size(X.end - X.start, H)), Color));
					});
				}
			} else {
				let mut From = A;
				for To in Line.wrap_boundaries().iter().map(|W| Line.runs()[W.run_ix].glyphs[W.glyph_ix].index)
					.filter(|&At| A < At && At < B).chain([B]) {
					if let (Some(Left), Some(Right)) = (Placed.position_for_index(From, WrapAffinity::Downstream), Placed.position_for_index(To, WrapAffinity::Upstream)) {
						let Rect = Bounds::new(point(Bounds.left(), Y) + Left, size((Right.x - Left.x).max(tokens::BORDER), H));
						Window.paint_quad(fill(Rect, Color));
					}
					From = To;
				}
			}
		}
		Start = end + 1;
		Y = Bottom;
	}

}

#[cfg(test)]
mod tests {
	use super::{Bounds, End, Span, distance, plain_unit, point, px, scroll_delta, tokens};

	#[test]
	fn a_drag_copies_in_reading_order_even_when_it_goes_backwards() {

		let A = End { block: 1, bytes: 2..2 };
		let B = End { block: 3, bytes: 4..4 };
		for (Anchor, Head) in [(A.clone(), B.clone()), (B, A)] {
			let S = Span { anchor: Anchor, head: Head, clicks: 1 };
			assert_eq!(S.range(0, 5), None);
			assert_eq!(S.range(1, 5), Some(2..5));
			assert_eq!(S.range(2, 5), Some(0..5));
			assert_eq!(S.range(3, 5), Some(0..4));
			assert_eq!(S.range(4, 5), None);
		}

	}

	#[test]
	fn clipboard_uses_source_bytes_and_separates_blocks_once() {

		let S = Span { anchor: End { block: 2, bytes: 4..4 }, head: End { block: 0, bytes: 2..2 }, clicks: 1 };
		let Blocks = ["a Şule", r"C:\one * two", "שלום", "ignored"];
		assert_eq!(S.copy(Blocks.into_iter().map(|S| (S, "\n"))), "Şule\nC:\\one * two\nשל");
		assert_eq!(S.copy(["x", "y", "z"].into_iter().map(|S| (S, "\n"))), "y");

	}

	#[test]
	fn choose_the_nearest_cell_on_the_pointer_row() {

		let Rect = |X, Y| Bounds::from_corners(point(px(X), px(Y)), point(px(X + 10.), px(Y + 10.)));
		let P = point(px(12.), px(5.));
		assert!(distance(Rect(14., 0.), P) < distance(Rect(10., 12.), P));
		assert!(distance(Rect(14., 0.), P) < distance(Rect(22., 0.), P));
		assert!(!tokens::selection::dragged(point(px(-3.), px(3.))));
		assert!(tokens::selection::dragged(point(px(0.), px(-4.))));

	}

	#[test]
	fn a_picture_stays_in_its_sentence_and_cells_paste_in_columns() {

		let Blocks = [("See ", "\n"), ("logo", ""), (" here", ""), ("رأس", "\n"), ("Price", "\t")];
		assert_eq!(Span::all(0, 4, 5).copy(Blocks.into_iter()), "See logo here\nرأس\tPrice");

	}

	#[test]
	fn empty_table_cells_occupy_columns_even_in_reverse() {

		let Cells = [("", "\n"), ("b", "\t"), ("", "\t"), ("d", "\t"), ("", "\t")];
		let mut span = Span::all(0, 4, 0);
		std::mem::swap(&mut span.anchor, &mut span.head);
		assert_eq!(span.copy(Cells.into_iter()), "\tb\t\td\t");

	}

	#[test]
	fn shift_after_select_all_moves_only_the_far_end() {

		let mut span = Span::all(1, 1, 9);
		assert_eq!(span.range(1, 9), Some(0..9));
		span.head.bytes = 4..4;
		assert_eq!(span.range(1, 9), Some(0..4));
		assert_eq!(Span::all(1, 2, 2).copy(["skip", "one", "two"].into_iter().map(|s| (s, "\n"))), "one\ntw");

	}

	#[test]
	fn word_drag_keeps_the_anchor_and_never_slices_a_shorter_replacement() {

		let mut S = Span { anchor: End { block: 0, bytes: 3..7 }, head: End { block: 0, bytes: 0..2 }, clicks: 2 };
		assert_eq!(S.range(0, 12), Some(0..7));
		S.head.bytes = 8..12;
		assert_eq!(S.range(0, 12), Some(3..12));
		assert_eq!(S.range(0, 8), None);
		S.anchor.bytes = 2..2;
		S.head.bytes = 2..2;
		assert_eq!(S.range(0, 12), None);

	}

	#[test]
	fn clicks_respect_unicode_and_hard_breaks() {

		let Text = "Şule\nשלום e\u{301}";
		assert_eq!(&Text[plain_unit(Text, 2, 2)], "Şule");
		assert_eq!(&Text[plain_unit(Text, 8, 2)], "שלום");
		assert_eq!(&Text[plain_unit(Text, Text.len(), 2)], "e\u{301}");
		assert_eq!(&Text[plain_unit(Text, 8, 3)], "שלום e\u{301}");
		assert_eq!(plain_unit("", 0, 2), 0..0);
		assert_eq!(plain_unit("a\n\nb", 2, 3), 2..2);

	}

	#[test]
	fn only_the_edges_scroll_and_the_speed_is_bounded() {

		let Delta = |Y| scroll_delta(px(Y), px(10.), px(110.), px(20.));
		assert_eq!(Delta(24.), px(6.));
		assert_eq!(Delta(32.), px(0.));
		assert_eq!(Delta(97.), px(-7.));
		assert_eq!(Delta(200.), px(-20.));

	}
}

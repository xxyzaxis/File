use std::ops::Range;
use std::sync::Arc;

use gpui::{App, Bounds, ContentMask, DecorationRun, Element, ElementId, Entity, GlobalElementId, Hsla, InspectorElementId, LayoutId, LineLayout, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Style, TextAlign, TextRun, Window, fill, point, px, relative, size};
use fw_ui::input::{Edges, first_strong_is_rtl, grapheme_stop, has_rtl, inset, reveal};
use fw_ui::tokens::{BORDER, input};
use unicode_segmentation::UnicodeSegmentation;

use super::Panel;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Drag {
	#[default]
	None,
	Caret,
	Hold,
}

#[derive(Default)]
pub(super) struct FieldState {
	pub scroll_x: Pixels,
	pub drag: Drag,
	pub layout: Option<FieldLayout>,
}

pub(super) struct FieldLayout {
	line: Arc<LineLayout>,
	text: SharedString,
	origin: Point<Pixels>,
	line_height: Pixels,
	width: Pixels,
	rtl: bool,
	empty: bool,
}

fn glyph_spans(Line: &LineLayout, Width: Pixels) -> Vec<(usize, Pixels, Pixels)> {

	let mut Raw: Vec<(usize, Pixels)> = Line.runs.iter()
		.flat_map(|R| R.glyphs.iter().map(|G| (G.index, G.position.x)))
		.collect();
	Raw.sort_unstable_by_key(|G| G.1);
	let mut Spans = Vec::with_capacity(Raw.len());
	let mut Rest = Raw.as_slice();
	while let Some(&(Index, Lo)) = Rest.first() {
		let N = Rest.partition_point(|G| G.1 == Lo);
		let Hi = Rest.get(N).map_or(Width, |G| G.1);
		Spans.push((Index, Lo, Hi));
		Rest = &Rest[N..];
	}
	Spans

}

fn glyph_is_rtl(Text: &str, Index: usize, FallbackRtl: bool) -> bool {

	let G = Text.get(Index..).and_then(|S| S.graphemes(true).next()).unwrap_or("");
	if has_rtl(G) {
		true
	} else if G.chars().any(|C| C.is_ascii_alphanumeric() || C.is_alphabetic()) {
		false
	} else {
		FallbackRtl
	}

}

fn next_grapheme(Text: &str, Index: usize) -> usize {
	Text.get(Index..).and_then(|S| S.graphemes(true).next()).map_or(Text.len(), |G| Index + G.len())
}

fn caret_local_x(Line: &LineLayout, Text: &str, Index: usize, Width: Pixels, Rtl: bool) -> Pixels {

	let At = Index.min(Text.len());
	if !has_rtl(Text) {
		return Line.x_for_index(At);
	}
	let Spans = glyph_spans(Line, Width);
	if let Some(&(I, Lo, Hi)) = Spans.iter().find(|&&(I, _, _)| I == At) {
		return if glyph_is_rtl(Text, I, Rtl) { Hi } else { Lo };
	}
	if let Some(&(I, Lo, Hi)) = Spans.iter().filter(|&&(I, _, _)| I < At).max_by_key(|&&(I, _, _)| I) {
		return if glyph_is_rtl(Text, I, Rtl) { Lo } else { Hi };
	}
	if Rtl { Width } else { Pixels::ZERO }

}

fn selection_spans(Line: &LineLayout, Text: &str, Width: Pixels, range: Range<usize>) -> Vec<Range<Pixels>> {

	if range.is_empty() || Text.is_empty() {
		return Vec::new();
	}
	let Start = range.start.min(Text.len());
	let End = range.end.min(Text.len());
	if Start >= End {
		return Vec::new();
	}
	if !has_rtl(Text) {
		let A = Line.x_for_index(Start);
		let B = Line.x_for_index(End);
		return vec![A.min(B)..A.max(B)];
	}
	let mut Out = Vec::new();
	Edges::new(Line.runs.iter().flat_map(|R| R.glyphs.iter().map(|G| (G.index, G.position.x))), Width)
		.spans(Start..End, |Span| Out.push(Span));
	Out

}

impl FieldLayout {
	pub(super) fn hit(&self, At: Point<Pixels>) -> usize {

		if self.empty { return 0; }
		let X = At.x - self.origin.x;
		if !has_rtl(&self.text) {
			let I = if X < Pixels::ZERO {
				0
			} else if X >= self.width {
				self.text.len()
			} else {
				self.line.closest_index_for_x(X)
			};
			return grapheme_stop(&self.text, I);
		}
		let Spans = glyph_spans(&self.line, self.width);
		let Some(&(FirstI, _, _)) = Spans.first() else { return 0 };
		let Some(&(LastI, _, _)) = Spans.last() else { return 0 };
		if X < Pixels::ZERO {
			return if glyph_is_rtl(&self.text, FirstI, self.rtl) { next_grapheme(&self.text, FirstI) } else { FirstI };
		}
		if X >= self.width {
			return if glyph_is_rtl(&self.text, LastI, self.rtl) { LastI } else { next_grapheme(&self.text, LastI) };
		}
		let &(Index, Lo, Hi) = Spans.iter().find(|&&(_, Lo, Hi)| X < Hi || Lo == Hi).unwrap_or(&Spans[Spans.len() - 1]);
		let LeftHalf = X < Lo + (Hi - Lo) / 2.;
		let IsRtl = glyph_is_rtl(&self.text, Index, self.rtl);
		if LeftHalf == IsRtl { next_grapheme(&self.text, Index) } else { Index }

	}

	fn caret_x(&self, Index: usize) -> Pixels {
		if self.empty {
			self.origin.x
		} else {
			self.origin.x + caret_local_x(&self.line, &self.text, Index, self.width, self.rtl)
		}
	}
}

pub(super) struct SearchText {
	panel: Entity<Panel>,
	text: SharedString,
	placeholder: SharedString,
	caret: usize,
	selection: Range<usize>,
	accent: Option<Range<usize>>,
	typing: bool,
	text_color: Hsla,
	placeholder_color: Hsla,
	caret_color: Hsla,
}

impl SearchText {
	#[allow(clippy::too_many_arguments)]
	pub(super) fn new(
		panel: Entity<Panel>,
		Text: SharedString,
		Placeholder: SharedString,
		Caret: usize,
		Selection: Range<usize>,
		Accent: Option<Range<usize>>,
		Typing: bool,
		TextColor: Hsla,
		PlaceholderColor: Hsla,
		CaretColor: Hsla,
	) -> Self {
		Self { panel, text: Text, placeholder: Placeholder, caret: Caret, selection: Selection, accent: Accent, typing: Typing, text_color: TextColor, placeholder_color: PlaceholderColor, caret_color: CaretColor }
	}
}

impl Element for SearchText {
	type RequestLayoutState = ();
	type PrepaintState = ();

	fn id(&self) -> Option<ElementId> { None }
	fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }

	fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, Cx: &mut App) -> (LayoutId, ()) {

		let mut Style = Style::default();
		Style.size.width = relative(1.).into();
		Style.size.height = relative(1.).into();
		(window.request_layout(Style, [], Cx), ())

	}

	fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, Cx: &mut App) {

		let Style = window.text_style();
		let Em = Style.font_size.to_pixels(window.rem_size());
		let LineHeight = window.line_height();
		let Empty = self.text.is_empty();
		let Shown = if Empty { self.placeholder.clone() } else { self.text.clone() };
		let Color = if Empty { self.placeholder_color } else { self.text_color };
		let Run = TextRun { len: Shown.len(), font: Style.font(), color: Color, background_color: None, underline: None, strikethrough: None };
		let Line = window.text_system().layout_line(&Shown, Em, &[Run], None);
		let Width = Line.width;
		let Rtl = if Empty { window.is_layout_rtl() } else { first_strong_is_rtl(&Shown) };
		let Align = if !Empty && Width > Bounds.size.width {
			TextAlign::Left
		} else if Rtl {
			TextAlign::Right
		} else {
			TextAlign::Left
		};
		let CaretLocal = if Empty {
			if Rtl { Bounds.size.width } else { Pixels::ZERO }
		} else {
			caret_local_x(&Line, &Shown, self.caret, Width, Rtl)
		};
		self.panel.update(Cx, |panel, _| {
			let Some(C) = &mut panel.content else { return };
			if Empty || Width + input::CARET_ROOM <= Bounds.size.width {
				C.field.scroll_x = Pixels::ZERO;
			} else {
				C.field.scroll_x = reveal(C.field.scroll_x, CaretLocal, Width, Bounds.size.width, input::CARET_ROOM);
			}
			let XInset = if Empty && Rtl {
				Bounds.size.width - Width
			} else {
				inset(Align, Bounds.size.width, Width)
			};
			let Origin = point(
				Bounds.origin.x + XInset - C.field.scroll_x,
				Bounds.origin.y + (Bounds.size.height - LineHeight) / 2.,
			);
			C.field.layout = Some(FieldLayout { line: Line, text: Shown, origin: Origin, line_height: LineHeight, width: Width, rtl: Rtl, empty: Empty });
		});

	}

	fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, Cx: &mut App) {

		let Dragging = self.panel.read(Cx).dragging();
		if Dragging {
			let panel = self.panel.clone();
			window.on_mouse_event(move |Ev: &MouseMoveEvent, Phase, _, Cx| {
				if Phase.capture() && Ev.dragging() {
					panel.update(Cx, |V, Cx| V.drag_field(Ev.position, Cx));
				}
			});
			let panel = self.panel.clone();
			window.on_mouse_event(move |Ev: &MouseUpEvent, Phase, _, Cx| {
				if Phase.capture() && Ev.button == MouseButton::Left {
					panel.update(Cx, |V, Cx| V.end_drag(Cx));
				}
			});
		}
		let SelectionBg = Cx.global::<fw_ui::Theme>().selection();
		let (Caret, Selection, Accent, Typing, TextColor, PlaceholderColor, CaretColor) = (
			self.caret, self.selection.clone(), self.accent.clone(), self.typing,
			self.text_color, self.placeholder_color, self.caret_color,
		);
		let Snapshot = {
			let panel = self.panel.read(Cx);
			panel.content.as_ref().and_then(|C| C.field.layout.as_ref()).map(|L| {
				(L.line.clone(), L.text.clone(), L.origin, L.line_height, L.width, L.empty, L.caret_x(Caret))
			})
		};
		let Some((Line, Text, Origin, H, Width, Empty, CaretX)) = Snapshot else { return };
		window.with_content_mask(Some(ContentMask { bounds: Bounds }), |window| {
			let Top = Origin.y;
			let HasSelection = !Selection.is_empty();
			if !Empty && HasSelection {
				for Span in selection_spans(&Line, &Text, Width, Selection) {
					let Band = Bounds::new(point(Origin.x + Span.start, Top), size(Span.end - Span.start, H));
					window.paint_quad(fill(Band, SelectionBg));
				}
			}
			if !Empty && let Some(range) = Accent {
				for Span in selection_spans(&Line, &Text, Width, range) {
					let Bar = Bounds::new(point(Origin.x + Span.start, Top + H - BORDER), size(Span.end - Span.start, BORDER));
					window.paint_quad(fill(Bar, TextColor));
				}
			}
			let Ink = DecorationRun {
				len: Line.len as u32,
				color: if Empty { PlaceholderColor } else { TextColor },
				background_color: None,
				underline: None,
				strikethrough: None,
			};
			let _ = Line.paint(Origin, H, TextAlign::Left, None, &[Ink], window, Cx);
			if Typing && (Empty || !HasSelection) {
				let X = if Empty {
					if window.is_layout_rtl() { Bounds.right() - BORDER } else { Bounds.origin.x }
				} else {
					CaretX.min(Bounds.right() - BORDER).max(Bounds.origin.x)
				};
				let CaretH = px(16.).min(Bounds.size.height);
				let CaretY = Bounds.origin.y + (Bounds.size.height - CaretH) / 2.;
				window.paint_quad(fill(Bounds::new(point(X, CaretY), size(BORDER, CaretH)), CaretColor));
			}
		});

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::{FontId, GlyphId, ShapedGlyph, ShapedRun};

	fn shaped(Text: &'static str, Stops: &[usize]) -> FieldLayout {

		let Width = px(10. * Stops.len() as f32);
		let Glyphs = Stops.iter().enumerate().map(|(I, &Index)| ShapedGlyph {
			id: GlyphId(0), index: Index, position: point(px(I as f32 * 10.), px(0.)), is_emoji: false,
		}).collect();
		let Line = Arc::new(LineLayout {
			width: Width, len: Text.len(), runs: vec![ShapedRun { font_id: FontId(0), glyphs: Glyphs }], ..Default::default()
		});
		let Origin = point(px(20.), px(10.));
		FieldLayout {
			line: Line, text: Text.into(), origin: Origin,
			line_height: px(20.), width: Width, rtl: first_strong_is_rtl(Text), empty: false,
		}

	}

	#[test]
	fn hit_clamps_to_edges_and_reveal_keeps_caret_in_view() {

		let L = shaped("heart", &[0, 1, 2, 3, 4]);
		assert_eq!(L.hit(point(px(0.), px(15.))), 0);
		assert_eq!(L.hit(point(px(200.), px(15.))), 5);
		assert_eq!(L.hit(point(px(41.), px(15.))), 2);
		assert_eq!(reveal(px(0.), px(90.), px(120.), px(50.), px(2.)), px(42.));
		assert_eq!(reveal(px(42.), px(10.), px(120.), px(50.), px(2.)), px(10.));

	}

	#[test]
	fn rtl_partial_selection_caret_and_hit_match_visual_order() {

		let Ltr = shaped("heart", &[0, 1, 2, 3, 4]);
		assert_eq!(selection_spans(&Ltr.line, &Ltr.text, Ltr.width, 1..4), vec![px(10.)..px(40.)]);

		let Rtl = shaped("اب", &[2, 0]);
		assert_eq!(selection_spans(&Rtl.line, &Rtl.text, Rtl.width, 0..2), vec![px(10.)..px(20.)]);
		assert_eq!(selection_spans(&Rtl.line, &Rtl.text, Rtl.width, 2..4), vec![px(0.)..px(10.)]);
		assert_eq!(selection_spans(&Rtl.line, &Rtl.text, Rtl.width, 0..4), vec![px(0.)..px(20.)]);

		assert_eq!(Rtl.caret_x(0), px(40.));
		assert_eq!(Rtl.caret_x(2), px(30.));
		assert_eq!(Rtl.caret_x(4), px(20.));

		assert_eq!(Rtl.hit(point(px(5.), px(15.))), 4);
		assert_eq!(Rtl.hit(point(px(22.), px(15.))), 4);
		assert_eq!(Rtl.hit(point(px(28.), px(15.))), 2);
		assert_eq!(Rtl.hit(point(px(32.), px(15.))), 2);
		assert_eq!(Rtl.hit(point(px(38.), px(15.))), 0);
		assert_eq!(Rtl.hit(point(px(55.), px(15.))), 0);

	}
}

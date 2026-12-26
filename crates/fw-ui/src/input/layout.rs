use super::{InputState, Rows, visual};
use crate::{Theme, scrollbar::Thumb, tokens::{BORDER, input, scroll}};
use gpui::{App, AvailableSpace, Bounds, ContentMask, DecorationRun, Element, ElementId, ElementInputHandler, Entity, Font, LineLayout,
	GlobalElementId, Hsla, InspectorElementId, LayoutId, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Style, TextAlign,
	TextRun, Window, WrapAffinity, WrappedLine, fill, point, relative, size};
use std::cell::OnceCell;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

pub(super) struct Text(pub Entity<InputState>);

#[derive(Clone, PartialEq)]
struct Metrics {
	font: Font,
	em: Pixels,
	line: Pixels,
	color: Hsla,
	align: TextAlign,
	scale: f32,
}

impl Metrics {
	fn read(window: &Window, Cx: &App, Empty: bool) -> Self {

		let Style = window.text_style();
		Self {
			font: Style.font(), em: Style.font_size.to_pixels(window.rem_size()), line: window.line_height(),
			color: if Empty { Cx.global::<Theme>().text_secondary } else { Style.color },
			align: if window.is_layout_rtl() { gpui::mirrored_text_align(Style.text_align) } else { Style.text_align },
			scale: window.scale_factor(),
		}

	}

	fn same_glyphs(&self, Other: &Self) -> bool {
		self.scale == Other.scale && self.em == Other.em && self.font == Other.font
	}
}

struct Paragraph {
	line: WrappedLine,
	start: usize,
	y: Pixels,
	rtl: OnceCell<Option<Box<[visual::Edges]>>>,
}

struct CaretRow {
	y: Pixels,
	width: Pixels,
	stops: Vec<(usize, Pixels)>,
}

struct Carets {
	rows: Vec<CaretRow>,
	path: Vec<usize>,
}

enum Lines {
	Single {
		line: Arc<LineLayout>,
		text: SharedString,
		rtl: OnceCell<Option<Box<visual::Edges>>>,
	},
	Wrapped {
		lines: Vec<Paragraph>,
		upstream: Option<usize>,
	},
}

pub(super) struct Layout {
	metrics: Metrics,
	wrap: Option<Pixels>,
	lines: Lines,
	carets: OnceCell<Option<Box<Carets>>>,
	mask: Vec<usize>,
	empty: bool,
	rows: usize,
	width: Pixels,
	view: Bounds<Pixels>,
	origin: Point<Pixels>,
}

fn mask(text: &str) -> (SharedString, Vec<usize>) {

	let Offsets: Vec<_> = text.grapheme_indices(true).map(|(I, _)| I).chain([text.len()]).collect();
	("•".repeat(Offsets.len() - 1).into(), Offsets)

}

pub fn reveal(Offset: Pixels, At: Pixels, Extent: Pixels, Viewport: Pixels, Room: Pixels) -> Pixels {

	let End = (Viewport - Room).max(Pixels::ZERO);
	Offset.min(At).max(At - End).min((Extent - End).max(Pixels::ZERO)).max(Pixels::ZERO)

}

pub fn inset(Align: TextAlign, Available: Pixels, Width: Pixels) -> Pixels {

	let Spare = (Available - Width).max(Pixels::ZERO);
	match Align {
		TextAlign::Left => Pixels::ZERO,
		TextAlign::Center => Spare / 2.,
		TextAlign::Right => Spare,
	}

}

pub fn grapheme_stop(text: &str, Byte: usize) -> usize {

	if Byte >= text.len() { return text.len(); }
	if Byte == 0 || text.is_ascii() { return Byte; }
	text.grapheme_indices(true).map(|(I, _)| I).find(|&I| I >= Byte).unwrap_or(text.len())

}

impl InputState {
	fn shape(&mut self, Metrics: &Metrics, Width: Pixels, window: &Window) -> &mut Layout {

		let Wrap = self.rows.map(|_| Width.max(BORDER));
		if let Some(L) = &mut self.layout
			&& Wrap.is_none() && L.wrap.is_none() && L.metrics.same_glyphs(Metrics) {
			L.metrics.color = Metrics.color;
			L.metrics.align = Metrics.align;
			L.metrics.line = Metrics.line;
		} else if !self.layout.as_ref().is_some_and(|L| &L.metrics == Metrics && L.wrap == Wrap) {
			let Empty = self.value.text.is_empty();
			let (text, mask) = if Empty { (self.placeholder.clone(), Vec::new()) }
				else if self.masked { mask(&self.value.text) } else { (self.value(), Vec::new()) };
			let Run = TextRun { len: text.len(), font: Metrics.font.clone(), color: Metrics.color,
				background_color: None, underline: None, strikethrough: None };
			let (Lines, rows, Widest) = if Wrap.is_none() {
				let Line = window.text_system().layout_line(&text, Metrics.em, &[Run], None);
				let Width = Line.width;
				(Lines::Single { line: Line, text, rtl: OnceCell::new() }, 1, Width)
			} else {
				let Shaped = window.text_system().shape_text(text, Metrics.em, &[Run], Wrap, None).unwrap_or_default();
				let mut Lines = Vec::with_capacity(Shaped.len());
				let mut Start = 0;
				let mut rows = 0usize;
				let mut Widest = Pixels::ZERO;
				for Line in Shaped {
					let Y = Metrics.line * rows;
					rows += Line.row_count();
					Widest = Widest.max(Line.content_width());
					let Len = Line.len();
					Lines.push(Paragraph { line: Line, start: Start, y: Y, rtl: OnceCell::new() });
					Start += Len + 1;
				}
				(Lines::Wrapped { lines: Lines, upstream: None }, rows, Widest)
			};
			let View = self.layout.as_ref().map_or_else(Bounds::default, |L| L.view);
			self.layout = Some(Layout {
				metrics: Metrics.clone(), wrap: Wrap, lines: Lines, carets: OnceCell::new(), mask, empty: Empty, rows, width: Widest,
				view: View, origin: Point::default(),
			});
		}
		self.layout.as_mut().unwrap()

	}

	fn place(&mut self, Bounds: Bounds<Pixels>, Metrics: &Metrics, window: &Window) {

		self.shape(Metrics, Bounds.size.width, window);
		let L = self.layout.as_mut().unwrap();
		let Resized = L.view.size.width > Pixels::ZERO && L.view.size != Bounds.size;
		L.view = Bounds;
		L.origin = Point::default();
		let H = Metrics.line;
		let Height = H * L.rows;
		if self.reveal || (Resized && self.focus.is_focused(window)) {
			let P = L.position(self.value.head);
			self.scroll.x = reveal(self.scroll.x, P.x, L.width, Bounds.size.width, input::CARET_ROOM);
			self.scroll.y = reveal(self.scroll.y, P.y, Height - H, Bounds.size.height, H);
			self.reveal = false;
		}
		self.scroll.y = self.scroll.y.min((Height - Bounds.size.height).max(Pixels::ZERO));
		if L.empty || (self.rows.is_some() && L.width <= Bounds.size.width) || L.width + input::CARET_ROOM <= Bounds.size.width {
			self.scroll.x = Pixels::ZERO;
		} else if Resized {
			self.scroll.x = self.scroll.x.min(L.width + input::CARET_ROOM - Bounds.size.width);
		}
		L.origin = Bounds.origin - self.scroll;
		if self.rows.is_none() { L.origin.y += (Bounds.size.height - H) / 2.; }

	}
}

impl Layout {
	fn display(&self, Byte: usize) -> usize {

		if self.empty { return 0; }
		if self.mask.is_empty() { Byte } else { self.mask.partition_point(|&I| I < Byte) * "•".len() }

	}

	fn source(&self, Byte: usize) -> usize {

		if self.empty { return 0; }
		if self.mask.is_empty() { Byte } else { self.mask[Byte / "•".len()] }

	}

	fn align(&self) -> TextAlign {
		if self.width > self.view.size.width { TextAlign::Left } else { self.metrics.align }
	}

	fn line_origin(&self) -> Point<Pixels> {
		self.origin + point(inset(self.align(), self.view.size.width, self.width), Pixels::ZERO)
	}

	fn carets(&self) -> Option<&Carets> {
		self.carets.get_or_init(|| {
			let Rtl = |text: &str| !text.is_ascii() && visual::has_rtl(text);
			let mut Out = Carets { rows: Vec::new(), path: Vec::new() };
			let mut Seen = HashSet::new();
			let mut Add = |text: &str, Start: usize, Y: Pixels, rows: Vec<(Vec<(usize, Pixels)>, Pixels)>| {
				for (N, (mut Stops, (_, Width))) in visual::caret_stops(text, &rows).into_iter().zip(&rows).enumerate() {
					if text.is_empty() { Stops.push((0, Pixels::ZERO)); }
					let mut Places: Vec<_> = Stops.iter().copied().filter(|S| visual::is_place(text, S.0)).collect();
					Places.sort_by_key(|S| S.1);
					Out.path.extend(Places.iter().map(|S| Start + S.0).filter(|&At| Seen.insert(At)));
					for S in &mut Stops { S.0 += Start; }
					Out.rows.push(CaretRow { y: Y + self.metrics.line * N, width: *Width, stops: Stops });
				}
			};
			match &self.lines {
				_ if self.empty => return None,
				Lines::Single { line: Line, text, .. } => {
					if !Rtl(text) { return None; }
					let Glyphs = Line.runs.iter().flat_map(|R| R.glyphs.iter()).map(|G| (G.index, G.position.x)).collect();
					Add(text, 0, Pixels::ZERO, vec![(Glyphs, self.width)]);
				}
				Lines::Wrapped { lines: Lines, .. } => {
					if !Lines.iter().any(|P| Rtl(&P.line.text)) { return None; }
					for P in Lines {
						Add(&P.line.text, P.start, P.y, P.line.rows().map(|Row| {
							let Glyphs = Row.runs().flat_map(|(_, Glyphs)| Glyphs.iter());
							(Glyphs.map(|G| (G.index, G.position.x - Row.start_x())).collect(), Row.width())
						}).collect());
					}
				}
			}
			Some(Box::new(Out))
		}).as_deref()
	}

	pub(super) fn path(&self) -> Option<&[usize]> {
		self.carets().map(|C| C.path.as_slice())
	}

	fn row_x(&self, Row: &CaretRow) -> Pixels {
		inset(self.align(), self.view.size.width, Row.width)
	}

	fn is_place(&self, At: usize) -> bool {
		match &self.lines {
			Lines::Single { text, .. } => visual::is_place(text, At),
			Lines::Wrapped { lines: Lines, .. } => Lines.get(Lines.partition_point(|L| L.start <= At).saturating_sub(1))
				.is_none_or(|P| visual::is_place(&P.line.text, At - P.start)),
		}
	}

	pub(super) fn set_upstream(&mut self, Byte: Option<usize>) {
		if let Lines::Wrapped { upstream: Upstream, .. } = &mut self.lines { *Upstream = Byte; }
	}

	fn position(&self, Byte: usize) -> Point<Pixels> {

		let AtEnd = matches!(&self.lines, Lines::Wrapped { upstream: Some(i), .. } if *i == Byte);
		self.position_on_row(Byte, if AtEnd { WrapAffinity::Upstream } else { WrapAffinity::Downstream })

	}

	fn position_on_row(&self, Byte: usize, Affinity: WrapAffinity) -> Point<Pixels> {

		let I = self.display(Byte);
		if let Some(Carets) = self.carets() {
			let mut Found = Carets.rows.iter().filter_map(|Row| Row.stops.iter().find(|S| S.0 == I).map(|S| (Row, S.1)));
			let At = if Affinity == WrapAffinity::Upstream { Found.next() } else { Found.last() };
			if let Some((Row, X)) = At { return self.origin + point(self.row_x(Row) + X, Row.y); }
		}
		let Lines = match &self.lines {
			Lines::Single { line: Line, .. } => {
				if self.empty && self.metrics.align == TextAlign::Right {
					return self.origin + point(self.view.size.width, Pixels::ZERO);
				}
				return self.line_origin() + point(Line.x_for_index(I), Pixels::ZERO);
			}
			Lines::Wrapped { lines: Lines, .. } => Lines,
		};
		let Ix = Lines.partition_point(|L| L.start <= I).saturating_sub(1);
		let Some(P) = Lines.get(Ix) else { return self.origin };
		let Placed = P.line.placed(self.metrics.line, self.align(), self.view.size.width);
		let mut Pos = Placed.position_for_index(I - P.start, Affinity).unwrap_or_default();
		if self.empty && self.metrics.align == TextAlign::Right { Pos.x = self.view.size.width; }
		Pos.y += P.y;
		self.origin + Pos

	}

	pub(super) fn bounds(&self, R: Range<usize>) -> Bounds<Pixels> {

		let (A, B) = if R.is_empty() {
			let Caret = self.position(R.start);
			(Caret, Caret)
		} else {
			(self.position_on_row(R.start, WrapAffinity::Downstream), self.position_on_row(R.end, WrapAffinity::Upstream))
		};
		Bounds::new(point(A.x.min(B.x), A.y), size((A.x - B.x).abs().max(BORDER), self.metrics.line))

	}

	pub(super) fn hit(&self, At: Point<Pixels>) -> usize {

		if self.empty { return 0; }
		if let Some(Carets) = self.carets() {
			let Local = At - self.origin;
			let Some(Row) = Carets.rows.get(Carets.rows.partition_point(|R| R.y <= Local.y).saturating_sub(1)) else { return 0 };
			let X = Local.x - self.row_x(Row);
			return Row.stops.iter().filter(|S| self.is_place(S.0)).min_by_key(|S| (S.1 - X).abs()).map_or(0, |S| S.0);
		}
		let Lines = match &self.lines {
			Lines::Single { line: Line, text, .. } => {
				let X = At.x - self.line_origin().x;
				let I = if X < Pixels::ZERO {
					Line.runs.iter().find_map(|R| R.glyphs.first()).map_or(0, |G| G.index)
				} else if X >= self.width { text.len() } else { Line.closest_index_for_x(X) };
				return self.source(grapheme_stop(text, I));
			}
			Lines::Wrapped { lines: Lines, .. } => Lines,
		};
		let mut Local = At - self.origin;
		let Ix = Lines.partition_point(|L| L.y <= Local.y).saturating_sub(1);
		let Some(P) = Lines.get(Ix) else { return 0 };
		Local.y = (Local.y - P.y).clamp(Pixels::ZERO, (self.metrics.line * P.line.row_count() - BORDER).max(Pixels::ZERO));
		let Placed = P.line.placed(self.metrics.line, self.align(), self.view.size.width);
		let I = Placed.closest_index_for_position(Local).unwrap_or_else(|I| I).min(P.line.len());
		self.source(P.start + grapheme_stop(&P.line.text, I))

	}

	pub(super) fn at_row_end(&self, Byte: usize, Y: Pixels) -> bool {
		self.wrap.is_some() && self.position_on_row(Byte, WrapAffinity::Downstream).y > Y
			&& self.position_on_row(Byte, WrapAffinity::Upstream).y <= Y
	}

	pub(super) fn edge(&self, Head: usize, Start: bool) -> usize {

		let mut P = self.position(Head);
		if let Some(Row) = self.carets().and_then(|C| C.rows.iter().rev().find(|R| self.origin.y + R.y <= P.y)) {
			let Places = Row.stops.iter().map(|S| S.0).filter(|&At| self.is_place(At));
			return if Start { Places.min() } else { Places.max() }.unwrap_or(Head);
		}
		P.x = self.origin.x + if Start { Pixels::ZERO } else { self.width.max(self.view.size.width) };
		self.hit(P)

	}

	pub(super) fn vertical(&self, Head: usize, Goal: Option<Pixels>, Key: &str) -> (usize, Pixels, bool) {

		let mut At = self.position(Head);
		let X = Goal.unwrap_or(At.x - self.origin.x);
		At.x = self.origin.x + X;
		let Step = if Key.starts_with("page") { self.view.size.height } else { self.metrics.line };
		At.y += if Key.ends_with("up") { -Step } else { Step };
		let Next = self.hit(At);
		(Next, X, self.at_row_end(Next, At.y))

	}

	pub(super) fn thumb(&self, Y: Pixels, rows: Option<Rows>) -> Option<(Bounds<Pixels>, Thumb)> {

		let Gutter = match rows? {
			Rows::Name { .. } => input::NAME_PAD_X,
			Rows::List { .. } => input::PAD_X,
		};
		let Track = Bounds::new(point(self.view.right(), self.view.top()), size(Gutter, self.view.size.height));
		let Min = scroll::MIN_LENGTH.min(Track.size.height / 2.);
		let Thumb = Thumb::with_minimum(Track, gpui::Axis::Vertical, self.view.size.height, self.scroll_limit(), -Y, BORDER, Min)?;
		Some((Track, Thumb))

	}

	pub(super) fn line_height(&self) -> Pixels { self.metrics.line }

	pub(super) fn scroll_limit(&self) -> Pixels {
		(self.metrics.line * self.rows - self.view.size.height).max(Pixels::ZERO)
	}

	fn visible(&self, Lines: &[Paragraph]) -> Range<usize> {

		let Top = self.view.top() - self.origin.y;
		let Start = Lines.partition_point(|P| P.y <= Top).saturating_sub(1);
		let End = Lines.partition_point(|P| P.y < Top + self.view.size.height);
		Start.min(End)..End

	}

	pub(super) fn bands(&self, range: Range<usize>, Draw: impl FnMut(Bounds<Pixels>)) {
		self.selection(range, false, Draw);
	}

	fn selection(&self, range: Range<usize>, VisibleOnly: bool, mut Draw: impl FnMut(Bounds<Pixels>)) {

		if range.is_empty() || self.empty { return; }
		let range = self.display(range.start)..self.display(range.end);
		let H = self.metrics.line;
		let Lines = match &self.lines {
			Lines::Single { line: Line, text, rtl: Rtl } => {
				let Base = self.line_origin();
				let Edges = Rtl.get_or_init(|| {
					if text.is_ascii() || !visual::has_rtl(text) { return None; }
					let Glyphs = Line.runs.iter().flat_map(|Run| Run.glyphs.iter()).map(|G| (G.index, G.position.x));
					Some(Box::new(visual::Edges::new(Glyphs, self.width)))
				});
				if let Some(Edges) = Edges {
					Edges.spans(range, |Span| {
						Draw(Bounds::new(Base + point(Span.start, Pixels::ZERO), size(Span.end - Span.start, H)));
					});
				} else {
					let Left = Line.x_for_index(range.start);
					let Right = Line.x_for_index(range.end);
					Draw(Bounds::new(Base + point(Left, Pixels::ZERO), size((Right - Left).max(BORDER), H)));
				}
				return;
			}
			Lines::Wrapped { lines: Lines, .. } => Lines,
		};
		let Lines = if VisibleOnly { &Lines[self.visible(Lines)] } else { Lines };
		let First = Lines.partition_point(|P| P.start <= range.start).saturating_sub(1);
		for P in &Lines[First..] {
			if P.start >= range.end { break; }
			if P.start + P.line.len() < range.start { continue; }
			let A = range.start.saturating_sub(P.start);
			let B = (range.end - P.start).min(P.line.len());
			let Placed = P.line.placed(H, self.align(), self.view.size.width);
			let Base = self.origin + point(Pixels::ZERO, P.y);
			let Edges = P.rtl.get_or_init(|| {
				if P.line.text.is_ascii() || !visual::has_rtl(&P.line.text) { return None; }
				Some(P.line.rows().map(|Row| {
					let Glyphs = Row.runs().flat_map(|(_, Glyphs)| Glyphs.iter())
						.map(|G| (G.index, G.position.x - Row.start_x()));
					visual::Edges::new(Glyphs, Row.width())
				}).collect())
			});
			if let Some(Edges) = Edges {
				for (Row, (Line, Edges)) in P.line.rows().zip(Edges.iter()).enumerate() {
					let X = inset(self.align(), self.view.size.width, Line.width());
					Edges.spans(A..B, |Span| {
						Draw(Bounds::new(Base + point(X + Span.start, H * Row), size(Span.end - Span.start, H)));
					});
				}
			} else {
				let mut From = A;
				for To in P.line.wrap_boundaries().iter().map(|W| P.line.runs()[W.run_ix].glyphs[W.glyph_ix].index)
					.filter(|&I| I > A && I < B).chain([B]) {
					let Left = Placed.position_for_index(From, WrapAffinity::Downstream).unwrap_or_default();
					let Right = Placed.position_for_index(To, WrapAffinity::Upstream).unwrap_or_default();
					Draw(Bounds::new(Base + Left, size((Right.x - Left.x).max(BORDER), H)));
					From = To;
				}
			}
		}

	}
}

impl Element for Text {
	type RequestLayoutState = ();
	type PrepaintState = ();

	fn id(&self) -> Option<ElementId> { None }
	fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }

	fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, Cx: &mut App) -> (LayoutId, ()) {

		let mut Style = Style::default();
		Style.size.width = relative(1.).into();
		let State = self.0.read(Cx);
		let (Min, Max) = State.rows.map_or((1, 1), Rows::limits);
		if Min == Max {
			Style.size.height = (window.line_height() * Min).into();
			return (window.request_layout(Style, None, Cx), ());
		}
		let Metrics = Metrics::read(window, Cx, State.value.text.is_empty());
		let Entity = self.0.clone();
		let Id = window.request_measured_layout(Style, move |Known, Available, window, Cx| {
			let Width = Known.width.unwrap_or_else(|| match Available.width {
				AvailableSpace::Definite(W) => W,
				_ => Pixels::ZERO,
			});
			let Count = if Width <= Pixels::ZERO { Min } else {
				Entity.update(Cx, |S, _| S.shape(&Metrics, Width, window).rows.clamp(Min, Max))
			};
			size(Width, Metrics.line * Count)
		});
		(Id, ())

	}

	fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, Cx: &mut App) {

		let Metrics = Metrics::read(window, Cx, self.0.read(Cx).value.text.is_empty());
		self.0.update(Cx, |S, _| S.place(Bounds, &Metrics, window));

	}

	fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, Cx: &mut App) {

		let S = self.0.read(Cx);
		window.handle_input(&S.focus, ElementInputHandler::new(Bounds, self.0.clone()), Cx);
		let Active = S.focus.is_focused(window) && window.is_window_active();
		if let Some((Track, Thumb)) = S.layout.as_ref().and_then(|L| L.thumb(S.scroll.y, S.rows)) {
			let Held = S.thumb_grab.is_some();
			let Width = (if Held { scroll::ACTIVE } else { scroll::THUMB }).min(Track.size.width);
			let Ink = Cx.global::<Theme>().text_secondary.opacity(if Held { 1. } else { scroll::REST_OPACITY });
			window.paint_quad(fill(Thumb.bounds(Track, Width, true), Ink).corner_radii(Width / 2.));
		}
		if S.dragging {
			let Drag = self.0.clone();
			window.on_mouse_event(move |Ev: &MouseMoveEvent, Phase, window, Cx| {
				if Phase.capture() && Ev.dragging() {
					Drag.update(Cx, |S, Cx| {
						if let Some(Layout) = &S.layout {
							if let Some(Grab) = S.thumb_grab {
								if let Some((_, Thumb)) = Layout.thumb(S.scroll.y, S.rows)
									&& let Some(Y) = Thumb.offset(Ev.position, Grab) {
									S.scroll.y = -Y;
									S.reveal = false;
									Cx.notify();
								}
							} else {
								S.move_head(Layout.hit(Ev.position), Ev.position.y, true, window, Cx);
							}
						}
					});
				}
			});
			let Drag = self.0.clone();
			window.on_mouse_event(move |Ev: &MouseUpEvent, Phase, _, Cx| {
				if Phase.capture() && Ev.button == MouseButton::Left {
					Drag.update(Cx, |S, Cx| {
						S.dragging = false;
						S.thumb_grab = None;
						Cx.notify();
					});
				}
			});
		}
		let Selection = Cx.global::<Theme>().selection();
		window.with_content_mask(Some(ContentMask { bounds: Bounds }), |window| {
			self.0.update(Cx, |S, Cx| {
				let Some(L) = &S.layout else { return };
				if Active {
					for (A, B) in S.value.carets() {
						if A == B {
							if S.caret_visible {
								let mut Caret = L.bounds(B..B);
								if Caret.origin.x > Bounds.right() { continue; }
								Caret.origin.x = Caret.origin.x.min(Bounds.right() - BORDER);
								window.paint_quad(fill(Caret, window.text_style().color));
							}
						} else {
							L.selection(A.min(B)..A.max(B), true, |Band| window.paint_quad(fill(Band, Selection)));
						}
					}
					if let Some(C) = &S.composition {
						L.selection(C.marked.clone(), true, |B| {
							let Bar = Bounds::new(point(B.left(), B.bottom() - BORDER), size(B.size.width, BORDER));
							window.paint_quad(fill(Bar, L.metrics.color));
						});
					}
				}
				let Lines = match &L.lines {
					Lines::Single { line: Line, .. } => {
						let Ink = DecorationRun { len: Line.len as u32, color: L.metrics.color,
							background_color: None, underline: None, strikethrough: None };
						let _ = Line.paint(L.line_origin(), L.metrics.line, TextAlign::Left, None, &[Ink], window, Cx);
						return;
					}
					Lines::Wrapped { lines: Lines, .. } => Lines,
				};
				for P in &Lines[L.visible(Lines)] {
					let Origin = L.origin + point(Pixels::ZERO, P.y);
					let _ = P.line.paint(Origin, L.metrics.line, L.align(), Some(Bounds), window, Cx);
				}
			});
		});

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::{FontId, GlyphId, ShapedGlyph, ShapedRun, px};

	fn single(text: &'static str, Stops: &[usize], Align: TextAlign) -> Layout {

		let Width = px(10. * Stops.len() as f32);
		let Glyphs = Stops.iter().enumerate().map(|(I, &Index)| ShapedGlyph {
			id: GlyphId(0), index: Index, position: point(px(I as f32 * 10.), px(0.)), is_emoji: false,
		}).collect();
		let Line = Arc::new(LineLayout {
			width: Width, len: text.len(), runs: vec![ShapedRun { font_id: FontId(0), glyphs: Glyphs }], ..Default::default()
		});
		let Origin = point(px(5.), px(7.));
		Layout {
			metrics: Metrics { font: Font::default(), em: px(14.), line: px(20.), color: gpui::black(), align: Align, scale: 1. },
			lines: Lines::Single { line: Line, text: text.into(), rtl: OnceCell::new() },
			carets: OnceCell::new(), width: Width, rows: 1, wrap: None, mask: Vec::new(), empty: false, origin: Origin,
			view: Bounds::new(Origin, size(px(80.), px(20.))),
		}

	}

	fn paragraph(text: &'static str, Stops: &[usize], Wrap: Option<usize>, Start: usize, Y: f32) -> Paragraph {

		let Lines::Single { line: UnwrappedLayout, text, .. } = single(text, Stops, TextAlign::Left).lines else { panic!() };
		let mut Layout = gpui::WrappedLineLayout { unwrapped_layout: UnwrappedLayout, ..Default::default() };
		if let Some(GlyphIx) = Wrap {
			Layout.wrap_boundaries.push(gpui::WrapBoundary { run_ix: 0, glyph_ix: GlyphIx });
		}
		let mut Line = WrappedLine::default();
		*Line = Arc::new(Layout);
		Line.text = text;
		Paragraph { line: Line, start: Start, y: px(Y), rtl: OnceCell::new() }

	}

	fn wrapped() -> Layout {

		let mut L = single("", &[], TextAlign::Left);
		let Lines = vec![
			paragraph("abcdef", &[0, 1, 2, 3, 4, 5], Some(3), 0, 0.),
			paragraph("xy", &[0, 1], None, 7, 40.),
			paragraph("", &[], None, 10, 60.),
		];
		L.lines = Lines::Wrapped { lines: Lines, upstream: None };
		L.rows = 4;
		L.width = px(30.);
		L.wrap = Some(L.width);
		L.view.size = size(L.width, px(40.));
		L

	}

	#[test]
	fn end_and_clicks_can_land_on_either_side_of_a_wrap() {

		let mut L = wrapped();
		let End = L.edge(1, false);
		assert_eq!(End, 3);
		assert_eq!(L.hit(point(px(36.), px(12.))), End);
		assert!(L.at_row_end(End, px(12.)));
		assert!(!L.at_row_end(End, px(27.)));
		L.set_upstream(Some(End));
		assert_eq!(L.bounds(End..End).origin, point(px(35.), px(7.)));
		assert_eq!(L.edge(End, true), 0);
		assert_eq!(L.vertical(End, None, "down"), (6, px(30.), false));
		L.set_upstream(None);
		assert_eq!(L.position(End), point(px(5.), px(27.)));
		assert_eq!(L.edge(End, true), End);
		assert_eq!(L.vertical(6, None, "up"), (3, px(30.), true));
		assert_eq!(L.vertical(4, None, "pagedown"), (10, px(10.), false));
		assert_eq!(L.hit(point(px(20.), px(76.))), 10);

	}

	#[test]
	fn paint_skips_hidden_entries_but_ime_can_query_all_rows() {

		let mut L = wrapped();
		assert_eq!(L.scroll_limit(), px(40.));
		L.origin.y -= L.scroll_limit();
		assert_eq!(L.hit(point(px(15.), px(10.))), 8);
		let mut Drawn = Vec::new();
		L.selection(1..10, true, |B| Drawn.push(B));
		assert_eq!(Drawn, [Bounds::new(L.view.origin, size(px(20.), px(20.)))]);
		let Lines::Wrapped { lines: Lines, .. } = &L.lines else { panic!() };
		assert!(Lines[0].rtl.get().is_none());
		assert!(Lines[1].rtl.get().is_some());
		let mut All = Vec::new();
		L.bands(1..10, |B| All.push(B));
		assert_eq!(All.len(), 3);
		assert_eq!(All[0].size.width, px(20.));
		assert_eq!(All[1].size.width, px(30.));
		assert_eq!(All[2], Drawn[0]);
		L.view.size.height = px(80.);
		assert_eq!(L.scroll_limit(), px(0.));

	}

	#[test]
	fn short_rename_tracks_leave_room_to_drag_without_covering_the_name() {

		let L = wrapped();
		let (Track, Thumb) = L.thumb(px(0.), Some(Rows::Name { max: 2 })).unwrap();
		assert_eq!(Track.left(), L.view.right());
		assert_eq!(Track.size.width, input::NAME_PAD_X);
		assert_eq!(Thumb.offset(point(Track.left(), Track.bottom()), px(1.)), Some(-L.scroll_limit()));

	}

	#[test]
	fn rtl_selection_uses_the_scrolled_row_and_its_alignment() {

		let mut L = wrapped();
		L.metrics.align = TextAlign::Right;
		L.origin.y -= px(40.);
		let Lines::Wrapped { lines: Lines, .. } = &mut L.lines else { panic!() };
		Lines[1] = paragraph("אב", &[2, 0], None, 7, 40.);
		Lines[2].start = 12;
		assert!(Lines[1].rtl.get().is_none());
		let mut Spans = Vec::new();
		L.bands(7..9, |B| Spans.push(B));
		assert_eq!(Spans, [Bounds::new(point(px(25.), px(7.)), size(px(10.), px(20.)))]);

	}

	#[test]
	fn clicks_caret_and_highlight_share_the_aligned_origin() {
		for (Align, Left) in [(TextAlign::Left, 5.), (TextAlign::Center, 30.), (TextAlign::Right, 55.)] {
			let L = single("abc", &[0, 1, 2], Align);
			assert_eq!(L.position(1), point(px(Left + 10.), px(7.)));
			assert_eq!(L.hit(point(px(Left + 16.), px(9.))), 2);
			assert_eq!(L.hit(point(px(Left - 2.), px(9.))), 0);
			assert_eq!(L.hit(point(px(Left + 32.), px(9.))), 3);
			let mut Bands = Vec::new();
			L.bands(1..3, |B| Bands.push(B));
			assert_eq!(Bands, [Bounds::new(point(px(Left + 10.), px(7.)), size(px(20.), px(20.)))]);
			assert_eq!(L.bounds(1..3), Bands[0]);
		}
	}

	#[test]
	fn a_right_to_left_name_has_its_caret_where_the_next_letter_goes() {

		let L = single("\u{2067}אבג.png\u{2069}", &[7, 5, 3, 9, 10, 11, 12], TextAlign::Left);
		let X = |I| f32::from((L.position(I) - L.origin).x);
		assert_eq!([3, 5, 7, 9].map(X), [30., 20., 10., 0.], "each letter is left of the caret before it");
		assert_eq!([10, 13].map(X), [40., 70.]);
		assert_eq!([0, 16].map(X), [30., 70.], "the marks take no room");
		assert_eq!(L.path().unwrap(), [9, 7, 5, 3, 10, 11, 12, 13]);
		assert_eq!((L.edge(7, true), L.edge(7, false)), (3, 13));
		for At in [9, 7, 5, 3, 10, 13] { assert_eq!(L.hit(L.position(At)), At); }

	}

	#[test]
	fn a_wrapped_right_to_left_name_has_a_caret_on_both_rows() {

		let mut L = wrapped();
		let Lines::Wrapped { lines: Lines, .. } = &mut L.lines else { panic!() };
		*Lines = vec![paragraph("אב גד", &[2, 0, 7, 5, 4], Some(2), 0, 0.)];
		L.rows = 2;
		assert_eq!(L.position(0), L.origin + point(px(20.), px(0.)));
		assert_eq!(L.position(2), L.origin + point(px(10.), px(0.)));
		assert_eq!(L.position_on_row(4, WrapAffinity::Upstream), L.origin);
		assert_eq!(L.position_on_row(4, WrapAffinity::Downstream), L.origin + point(px(30.), px(20.)));
		assert_eq!(L.position(9), L.origin + point(px(0.), px(20.)));
		assert_eq!((L.edge(7, true), L.edge(7, false)), (4, 9));

	}

	#[test]
	fn a_name_wrapped_in_screen_order_keeps_the_caret_at_its_last_letter() {

		let mut L = wrapped();
		let Lines::Wrapped { lines: Lines, .. } = &mut L.lines else { panic!() };
		*Lines = vec![paragraph("אב גד.t", &[7, 5, 2, 0, 9, 10], Some(2), 0, 0.)];
		L.rows = 2;
		assert_eq!(L.position(9), L.origin);
		assert_eq!(L.position(10), L.origin + point(px(30.), px(20.)));

	}

	#[test]
	fn a_scrolled_line_does_not_apply_alignment_twice() {

		let mut L = single("abcd", &[0, 1, 2, 3], TextAlign::Right);
		L.view.size.width = px(22.);
		L.origin.x -= px(20.);
		assert_eq!(L.hit(L.view.origin), 2);
		assert_eq!(L.position(4).x, px(25.));
		assert_eq!(L.edge(2, true), 0);
		assert_eq!(L.edge(2, false), 4);

	}

	#[test]
	fn selection_uses_physical_glyphs_only_when_needed() {

		let L = single("aאב", &[0, 3, 1], TextAlign::Right);
		let Lines::Single { rtl: Cache, .. } = &L.lines else { panic!() };
		L.bands(0..0, |_| panic!());
		assert!(Cache.get().is_none());
		let mut Spans = Vec::new();
		L.bands(0..3, |B| Spans.push(B.left()..B.right()));
		assert_eq!(Spans, [px(55.)..px(65.), px(75.)..px(85.)]);
		assert!(matches!(Cache.get(), Some(Some(_))));

	}

	#[test]
	fn password_hits_and_ime_bounds_refer_to_the_original_graphemes() {

		let mut L = single("•••", &[0, 3, 6], TextAlign::Left);
		L.mask = mask("a👩‍💻b").1;
		assert_eq!(L.hit(point(px(24.), px(10.))), 12);
		assert_eq!(L.bounds(1..12).size.width, px(10.));
		assert_eq!(grapheme_stop("e\u{301}b", 1), 3);
		assert_eq!(grapheme_stop("👩‍💻b", 4), 11);

	}

	#[test]
	fn colour_and_alignment_do_not_change_the_glyph_cache_key() {

		let L = single("a", &[0], TextAlign::Left);
		let mut M = L.metrics.clone();
		M.color = gpui::white();
		M.align = TextAlign::Right;
		assert!(L.metrics.same_glyphs(&M));
		M.em = px(16.);
		assert!(!L.metrics.same_glyphs(&M));
		M.em = L.metrics.em;
		M.scale = 1.5;
		assert!(!L.metrics.same_glyphs(&M));

	}

	#[test]
	fn mask_offsets_follow_graphemes() {

		let (text, Indices) = mask("a👩‍💻e\u{301}");
		assert_eq!(text.as_str(), "•••");
		assert_eq!(Indices, [0, 1, 12, 15]);

	}

	#[test]
	fn reveal_moves_only_far_enough_to_fit_the_caret() {

		assert_eq!(reveal(px(5.), px(12.), px(50.), px(20.), px(2.)), px(5.));
		assert_eq!(reveal(px(5.), px(50.), px(50.), px(20.), px(2.)), px(32.));
		assert_eq!(reveal(px(32.), px(2.), px(50.), px(20.), px(2.)), px(2.));

	}
}

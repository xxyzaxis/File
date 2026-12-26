use std::cell::Cell;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fw_ui::{Icon, IconName as L, tokens::icon};
use gpui::*;
use fw_core::filediff::{self, LineDiff, RowKind};
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use crate::look::config::LookSettings;
use crate::look::viewer::{Prepared, Probe, Viewer, looks_like_text};
use crate::t;
use crate::theme::{self, Palette};

const TEXT_MAX: u64 = 16 << 20;
const LINE_CUT: usize = 4000;

pub struct CompareViewer {
	left: PathBuf,
	right: PathBuf,
	view: Option<Entity<CompareView>>,
}

pub(crate) fn open(Left: &Path, Right: &Path, Cx: &mut App) -> (Box<dyn Viewer>, Prepared) {

	let mut V = CompareViewer { left: Left.to_path_buf(), right: Right.to_path_buf(), view: None };
	let Prepared = V.prepare_pair(Cx);
	(Box::new(V), Prepared)

}

impl CompareViewer {
	fn prepare_pair(&mut self, Cx: &mut App) -> Prepared {

		self.cleanup();
		let (Left, Right) = (self.left.clone(), self.right.clone());
		let Title = format!("{}  ↔  {}", super::file_name(&Left), super::file_name(&Right));
		self.view = Some(Cx.new(|Cx| CompareView::new(Left, Right, Cx)));
		let mut P = Prepared::new((1200.0, 760.0), Title);
		P.fit_ratio = 0.9;
		P.drag_by_body = false;
		P

	}
}

impl Viewer for CompareViewer {
	fn name(&self) -> &'static str {
		"compare"
	}
	fn priority(&self) -> i32 {
		i32::MIN
	}
	fn can_handle(&self, _f: &Probe) -> bool {
		false
	}
	fn prepare(&mut self, _f: &Probe, Cx: &mut App) -> Prepared {
		self.prepare_pair(Cx)
	}
	fn render(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
		self.view.as_ref().map_or_else(|| div().into_any_element(), |V| V.clone().into_any_element())
	}
	fn on_key(&mut self, Key: &str, Mods: &Modifiers, _window: &mut Window, Cx: &mut App) -> bool {

		if Mods.control || Mods.alt || Mods.shift || Mods.platform {
			return false;
		}
		self.view.as_ref().is_some_and(|V| V.update(Cx, |V, Cx| V.key(Key, Cx)))

	}
	fn cleanup(&mut self) {
		self.view = None;
	}
}

struct Side {
	text: String,
	lines: Vec<Range<usize>>,
	encoding: &'static str,
}

impl Side {
	fn read(path: &Path) -> std::io::Result<Side> {

		let Bytes = std::fs::read(path)?;
		let (Text, Encoding) = fw_core::textload::detect_and_decode(&Bytes);
		let Base = Text.as_ptr() as usize;
		let Lines = filediff::split_lines(&Text)
			.iter()
			.map(|L| {
				let Start = L.as_ptr() as usize - Base;
				Start..Start + L.len()
			})
			.collect();
		Ok(Side { text: Text, lines: Lines, encoding: Encoding })

	}

	fn all(&self) -> Vec<&str> {
		self.lines.iter().map(|R| &self.text[R.clone()]).collect()
	}

	fn line(&self, I: u32) -> &str {
		self.lines.get(I as usize).map_or("", |R| &self.text[R.clone()])
	}
}

struct Texts {
	left: Side,
	right: Side,
	diff: LineDiff,
	identical: bool,
	cols: usize,
}

struct Bytes {
	sizes: (u64, u64),
	at: Option<u64>,
	start: u64,
	left: Vec<u8>,
	right: Vec<u8>,
	busy: bool,
	last: bool,
}

enum State {
	Loading,
	Failed(String),
	Text(Box<Texts>),
	Bytes(Box<Bytes>),
}

enum Loaded {
	Failed(String),
	Text(Box<Texts>),
	Bytes(Box<Bytes>),
}

pub struct CompareView {
	left: PathBuf,
	right: PathBuf,
	state: State,
	cancelled: Arc<AtomicBool>,
	_task: Option<Task<()>>,
	scroll: UniformListScrollHandle,
	byte_scroll: UniformListScrollHandle,
	hunk: Option<usize>,
	hoff: f32,
	view_w: Rc<Cell<f32>>,
	settings: Option<LookSettings>,
}

impl CompareView {
	pub(crate) fn new(Left: PathBuf, Right: PathBuf, Cx: &mut Context<Self>) -> Self {

		let Cancelled = Arc::new(AtomicBool::new(false));
		Cx.on_release(|V: &mut Self, _| V.cancelled.store(true, Ordering::Relaxed)).detach();
		let (L, R, C) = (Left.clone(), Right.clone(), Cancelled.clone());
		let Work = Cx.background_spawn(async move { load(&L, &R, &C) });
		let Task = Cx.spawn(async move |This, Cx| {
			let Loaded = Work.await;
			let _ = This.update(Cx, |V, Cx| V.loaded(Loaded, Cx));
		});
		Self {
			left: Left,
			right: Right,
			state: State::Loading,
			cancelled: Cancelled,
			_task: Some(Task),
			scroll: UniformListScrollHandle::new(),
			byte_scroll: UniformListScrollHandle::new(),
			hunk: None,
			hoff: 0.0,
			view_w: Rc::new(Cell::new(0.0)),
			settings: Cx.try_global::<LookSettings>().is_none().then(LookSettings::load),
		}

	}

	fn loaded(&mut self, Loaded: Option<Loaded>, Cx: &mut Context<Self>) {

		let Some(Loaded) = Loaded else { return };
		self.state = match Loaded {
			Loaded::Failed(E) => State::Failed(E),
			Loaded::Text(T) => {
				if let Some(&Row) = T.diff.hunks.first() {
					self.hunk = Some(0);
					self.scroll.scroll_to_item(Row, ScrollStrategy::Center);
				}
				State::Text(T)
			}
			Loaded::Bytes(B) => State::Bytes(B),
		};
		Cx.notify();

	}

	fn key(&mut self, Key: &str, Cx: &mut Context<Self>) -> bool {

		if !matches!(Key, "up" | "down" | "left" | "right") {
			return false;
		}
		if let State::Text(T) = &self.state {
			let N = T.diff.hunks.len();
			if N > 0 {
				let Next = match (self.hunk, Key) {
					(None, _) => 0,
					(Some(H), "down") => (H + 1).min(N - 1),
					(Some(H), "up") => H.saturating_sub(1),
					(Some(H), _) => H,
				};
				self.hunk = Some(Next);
				self.scroll.scroll_to_item(T.diff.hunks[Next], ScrollStrategy::Center);
			}
		} else if matches!(self.state, State::Bytes(_)) {
			match Key {
				"down" => self.next_difference(Cx),
				"up" => self.first_difference(Cx),
				_ => {}
			}
		}
		Cx.notify();
		true

	}

	fn next_difference(&mut self, Cx: &mut Context<Self>) {

		let State::Bytes(B) = &mut self.state else { return };
		let Some(At) = B.at else { return };
		if B.busy || B.last {
			return;
		}
		B.busy = true;
		let (L, R, C) = (self.left.clone(), self.right.clone(), self.cancelled.clone());
		let Work = Cx.background_spawn(async move { next_window(&L, &R, At, &C) });
		self._task = Some(Cx.spawn(async move |This, Cx| {
			let R = Work.await;
			let _ = This.update(Cx, |V, Cx| {
				if let State::Bytes(B) = &mut V.state {
					B.busy = false;
					match R {
						Ok(Some((Start, Left, Right, At))) => {
							(B.start, B.left, B.right, B.at) = (Start, Left, Right, Some(At));
							V.byte_scroll.scroll_to_item(0, ScrollStrategy::Top);
						}
						Ok(None) => B.last = true,
						Err(E) => log::warn!("look compare: next difference: {E}"),
					}
					Cx.notify();
				}
			});
		}));
		Cx.notify();

	}

	fn first_difference(&mut self, Cx: &mut Context<Self>) {

		let State::Bytes(B) = &mut self.state else { return };
		if B.busy || B.at.is_none() {
			return;
		}
		B.busy = true;
		let (L, R, C) = (self.left.clone(), self.right.clone(), self.cancelled.clone());
		let Work = Cx.background_spawn(async move { load_bytes(&L, &R, &C) });
		self._task = Some(Cx.spawn(async move |This, Cx| {
			let Loaded = Work.await;
			let _ = This.update(Cx, |V, Cx| {
				if let Some(Loaded::Bytes(B)) = Loaded {
					V.state = State::Bytes(B);
					V.byte_scroll.scroll_to_item(0, ScrollStrategy::Top);
				} else if let State::Bytes(B) = &mut V.state {
					B.busy = false;
				}
				Cx.notify();
			});
		}));
		Cx.notify();

	}

}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
	Text,
	Bytes,
}

fn kind_of(probe: &Probe) -> Kind {

	let Size = std::fs::metadata(&probe.path).map_or(u64::MAX, |M| M.len());
	if Size <= TEXT_MAX && looks_like_text(&probe.head) { Kind::Text } else { Kind::Bytes }

}

fn load(Left: &Path, Right: &Path, Cancelled: &AtomicBool) -> Option<Loaded> {

	let (Pl, Pr) = (Probe::read(Left), Probe::read(Right));
	if Pl.is_dir || Pr.is_dir {
		return Some(Loaded::Failed(t!("Klasörler burada karşılaştırılmaz").into()));
	}
	for P in [&Pl, &Pr] {
		if !P.exists {
			return Some(Loaded::Failed(format!("{}: {}", super::file_name(&P.path), t!("dosya yok"))));
		}
	}
	let R = match (kind_of(&Pl), kind_of(&Pr)) {
		(Kind::Text, Kind::Text) => load_text(Left, Right, Cancelled),
		_ => load_bytes(Left, Right, Cancelled),
	};
	if Cancelled.load(Ordering::Relaxed) { None } else { R }

}

fn failed(E: impl std::fmt::Display) -> Loaded {
	Loaded::Failed(format!("{}: {E}", t!("Bu dosyalar karşılaştırılamadı")))
}

fn load_text(Left: &Path, Right: &Path, Cancelled: &AtomicBool) -> Option<Loaded> {

	let (L, R) = match (Side::read(Left), Side::read(Right)) {
		(Ok(L), Ok(R)) => (L, R),
		(Err(E), _) | (_, Err(E)) => return Some(failed(E)),
	};
	let Diff = filediff::diff_lines(&L.all(), &R.all(), &|| Cancelled.load(Ordering::Relaxed))?;
	let Identical = Diff.is_same() && same_bytes(Left, Right, Cancelled).unwrap_or(false);
	let Width = |S: &Side| S.lines.iter().map(|R| S.text[R.clone()].chars().count()).max().unwrap_or(0);
	let Cols = Width(&L).max(Width(&R)).min(LINE_CUT);
	Some(Loaded::Text(Box::new(Texts { left: L, right: R, diff: Diff, identical: Identical, cols: Cols })))

}

fn same_bytes(Left: &Path, Right: &Path, Cancelled: &AtomicBool) -> std::io::Result<bool> {

	if std::fs::metadata(Left)?.len() != std::fs::metadata(Right)?.len() {
		return Ok(false);
	}
	let First = filediff::first_difference(&mut File::open(Left)?, &mut File::open(Right)?, &|| Cancelled.load(Ordering::Relaxed))?;
	Ok(First.is_none())

}

type ByteWindow = (u64, Vec<u8>, Vec<u8>, u64);

fn next_window(Left: &Path, Right: &Path, At: u64, Cancelled: &AtomicBool) -> std::io::Result<Option<ByteWindow>> {

	let Next = filediff::next_difference(&mut File::open(Left)?, &mut File::open(Right)?, At, &|| Cancelled.load(Ordering::Relaxed))?;
	Next.map(|N| window_at(Left, Right, N)).transpose()

}

fn window_at(Left: &Path, Right: &Path, At: u64) -> std::io::Result<ByteWindow> {

	let Start = (At / 16usize as u64).saturating_sub(4u64) * 16usize as u64;
	let read = |P: &Path| -> std::io::Result<Vec<u8>> {
		let mut F = File::open(P)?;
		F.seek(SeekFrom::Start(Start))?;
		let mut Buf = Vec::new();
		F.take(64u64 * 16usize as u64).read_to_end(&mut Buf)?;
		Ok(Buf)
	};
	Ok((Start, read(Left)?, read(Right)?, At))

}

fn load_bytes(Left: &Path, Right: &Path, Cancelled: &AtomicBool) -> Option<Loaded> {

	let Work = || -> std::io::Result<Loaded> {
		let Sizes = (std::fs::metadata(Left)?.len(), std::fs::metadata(Right)?.len());
		let First = filediff::first_difference(&mut File::open(Left)?, &mut File::open(Right)?, &|| Cancelled.load(Ordering::Relaxed))?;
		let (Start, L, R) = match First {
			Some(At) => {
				let (S, L, R, _) = window_at(Left, Right, At)?;
				(S, L, R)
			}
			None => (0, Vec::new(), Vec::new()),
		};
		Ok(Loaded::Bytes(Box::new(Bytes { sizes: Sizes, at: First, start: Start, left: L, right: R, busy: false, last: false })))
	};
	match Work() {
		Ok(L) => Some(L),
		Err(E) if E.kind() == std::io::ErrorKind::Interrupted => None,
		Err(E) => Some(failed(E)),
	}

}

pub(crate) fn hex_row(Bytes: &[u8], Other: &[u8]) -> (String, Vec<Range<usize>>, String, Vec<Range<usize>>) {

	let mut Hex = String::with_capacity(16usize * 3 + 1);
	let (mut HexMarks, mut TextMarks) = (Vec::new(), Vec::new());
	let mut Text = String::with_capacity(16usize * 2);
	for I in 0..16usize {
		if I == 8 {
			Hex.push(' ');
		}
		let Some(&B) = Bytes.get(I) else {
			Hex.push_str("   ");
			continue;
		};
		let Differs = Other.get(I) != Some(&B);
		let At = Hex.len();
		Hex.push_str(&format!("{B:02X} "));
		let T = Text.len();
		Text.push(if (0x20..0x7f).contains(&B) { B as char } else { '·' });
		if Differs {
			HexMarks.push(At..At + 2);
			TextMarks.push(T..Text.len());
		}
	}
	let Trimmed = Hex.trim_end().len();
	Hex.truncate(Trimmed);
	(Hex, HexMarks, Text, TextMarks)

}

fn mark(Color: Hsla) -> HighlightStyle {
	HighlightStyle { background_color: Some(Color), ..Default::default() }
}

#[derive(Clone, Copy)]
struct Washes {
	removed: Hsla,
	added: Hsla,
	removed_strong: Hsla,
	added_strong: Hsla,
	empty: Hsla,
}

impl Washes {
	fn of(P: &Palette) -> Washes {

		let A = if P.dark { 0.22 } else { 0.16 };
		Washes {
			removed: hsla(0.0, 0.75, 0.55, A),
			added: hsla(0.36, 0.6, 0.45, A),
			removed_strong: hsla(0.0, 0.85, 0.55, A * 2.4),
			added_strong: hsla(0.36, 0.7, 0.45, A * 2.4),
			empty: P.hover,
		}

	}
}

fn shown_line(Line: &str, Span: Option<Range<usize>>) -> (String, Option<Range<usize>>) {

	let mut Line = Line;
	if Line.chars().count() > LINE_CUT {
		let Cut = Line.char_indices().nth(LINE_CUT).map_or(Line.len(), |(I, _)| I);
		Line = &Line[..Cut];
	}
	let Span = Span.map(|R| R.start.min(Line.len())..R.end.min(Line.len()));
	let (Text, Spans) = super::text::expand_tabs(Line, &Span.into_iter().map(|R| (R, 0)).collect::<Vec<_>>());
	(Text, Spans.into_iter().next().map(|(R, _)| R))

}

fn tool_button(Id: &'static str, icon: L, Tip: SharedString, Enabled: bool, P: &Palette) -> Stateful<Div> {
	div()
		.id(Id)
		.size(px(28.))
		.flex()
		.items_center()
		.justify_center()
		.rounded(theme::RADIUS_SM)
		.when(Enabled, |D| D.hover(|S| S.bg(P.hover)).active(|S| S.bg(P.pressed)))
		.when(!Enabled, |D| D.opacity(0.4))
		.child(Icon::new(icon).size(px(15.)))
		.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
}

fn bar(P: &Palette) -> Div {
	h_flex().px_3().h(px(38.)).flex_shrink_0().gap_3().items_center().border_b_1().border_color(P.divider).text_sm()
}

impl CompareView {
	fn render_text(&mut self, P: &Palette, cx: &mut Context<Self>) -> AnyElement {

		let State::Text(T) = &self.state else { return div().into_any_element() };
		let Some(S) = self.settings.as_ref().or_else(|| cx.try_global::<LookSettings>()) else { return div().into_any_element() };
		let FontSize = S.look_text_font_size.clamp(6.0, 72.0);
		let Font: SharedString = if S.look_text_font.trim().is_empty() { "Cascadia Mono".into() } else { S.look_text_font.clone().into() };
		crate::ui_font::prepare(&Font, cx);
		let RowH = px((FontSize * 1.45).round());
		let Lines = T.left.lines.len().max(T.right.lines.len()).max(1);
		let Digits = (Lines as f64).log10().floor() as usize + 1;
		let Gutter = FontSize * 0.62 * Digits.max(3) as f32 + 14.0;
		let CharW = FontSize * 0.6;
		let HalfW = (self.view_w.get() - 1.0) / 2.0;
		let MaxOff = (T.cols as f32 * CharW + Gutter + 24.0 - HalfW).max(0.0);
		self.hoff = self.hoff.clamp(0.0, MaxOff);
		let Hunks = T.diff.hunks.len();
		let Summary = if T.identical {
			t!("Dosyalar aynı").to_string()
		} else if T.diff.is_same() {
			t!("Metin aynı; dosyalar yalnız satır sonlarında ya da kodlamada ayrılıyor").to_string()
		} else {
			t!("{n} değişiklik · +{added} −{removed} satır")
				.replace("{n}", &Hunks.to_string())
				.replace("{added}", &T.diff.added.to_string())
				.replace("{removed}", &T.diff.removed.to_string())
		};
		let At = self.hunk.map(|H| format!("{} / {Hunks}", H + 1));
		let Coarse = T.diff.coarse;
		let Names = |path: &Path, Side: &Side| {
			h_flex()
				.flex_1()
				.min_w_0()
				.gap_2()
				.px_3()
				.child(div().min_w_0().truncate().child(super::file_name(path)))
				.child(div().flex_shrink_0().text_color(P.text_tertiary).child(Side.encoding))
		};
		let Head = h_flex()
			.h(px(28.))
			.flex_shrink_0()
			.items_center()
			.border_b_1()
			.border_color(P.divider)
			.text_xs()
			.text_color(P.text_secondary)
			.child(Names(&self.left, &T.left))
			.child(div().w(px(1.)).h_full().bg(P.divider))
			.child(Names(&self.right, &T.right));
		let Top = bar(P)
			.child(div().flex_1().min_w_0().truncate().text_color(P.text_secondary).child(Summary))
			.when(Coarse, |D| {
				D.child(
					div()
						.flex_shrink_0()
						.text_xs()
						.text_color(P.text_tertiary)
						.child(t!("Çok fazla fark var: ortadaki bölüm satır satır eşlenmedi")),
				)
			})
			.when_some(At, |D, At| D.child(div().flex_shrink_0().text_xs().text_color(P.text_tertiary).child(At)))
			.child(tool_button("cmp-prev", L::ChevronUp, t!("Önceki değişiklik (↑)").into(), Hunks > 0, P).on_click(cx.listener(|V, _, _, cx| {
				V.key("up", cx);
			})))
			.child(tool_button("cmp-next", L::ChevronDown, t!("Sonraki değişiklik (↓)").into(), Hunks > 0, P).on_click(cx.listener(|V, _, _, cx| {
				V.key("down", cx);
			})));
		let Rows = T.diff.rows.len();
		let W = Washes::of(P);
		let (TextC, NumC, Accent) = (P.text, P.text_tertiary, P.accent);
		let Vw = self.view_w.clone();
		let Hoff = self.hoff;
		let List = uniform_list("compare-rows", Rows, cx.processor(move |This, range: Range<usize>, _window, _cx| {
			let State::Text(T) = &This.state else { return Vec::new() };
			let Current = This.hunk.and_then(|H| {
				let Start = *T.diff.hunks.get(H)?;
				let End = T.diff.rows[Start..].iter().position(|R| R.kind == RowKind::Same).map_or(T.diff.rows.len(), |N| Start + N);
				Some(Start..End)
			});
			range
				.map(|I| {
					let Row = T.diff.rows[I];
					let (Lt, Rt) = (Row.left.map(|N| T.left.line(N)), Row.right.map(|N| T.right.line(N)));
					let Spans = match (Row.kind, Lt, Rt) {
						(RowKind::Changed, Some(A), Some(B)) => {
							let (X, Y) = filediff::changed_span(A, B);
							(Some(X), Some(Y))
						}
						_ => (None, None),
					};
					let (BgL, BgR, StrongL, StrongR) = match Row.kind {
						RowKind::Same => (None, None, None, None),
						RowKind::Changed => (Some(W.removed), Some(W.added), Some(W.removed_strong), Some(W.added_strong)),
						RowKind::Removed => (Some(W.removed), Some(W.empty), None, None),
						RowKind::Added => (Some(W.empty), Some(W.added), None, None),
					};
					let Half = |Number: Option<u32>, Line: Option<&str>, Span: Option<Range<usize>>, Bg: Option<Hsla>, Strong: Option<Hsla>| {
						let (Text, Span) = shown_line(Line.unwrap_or(""), Span);
						let Highlights: Vec<(Range<usize>, HighlightStyle)> = match (Span, Strong) {
							(Some(R), Some(C)) if !R.is_empty() => vec![(R, mark(C))],
							_ => Vec::new(),
						};
						h_flex()
							.flex_1()
							.min_w_0()
							.h_full()
							.overflow_hidden()
							.when_some(Bg, |D, Bg| D.bg(Bg))
							.child(
								div()
									.w(px(Gutter))
									.flex_shrink_0()
									.pr_3()
									.text_right()
									.text_color(NumC)
									.child(Number.map(|N| (N + 1).to_string()).unwrap_or_default()),
							)
							.child(
								div()
									.flex_1()
									.min_w_0()
									.overflow_hidden()
									.text_color(TextC)
									.child(div().whitespace_nowrap().ml(px(-Hoff)).child(StyledText::new(Text).with_highlights(Highlights))),
							)
					};
					let Marked = Current.as_ref().is_some_and(|R| R.contains(&I));
					h_flex()
						.w_full()
						.h(RowH)
						.child(div().w(px(3.)).h_full().flex_shrink_0().when(Marked, |D| D.bg(Accent)))
						.child(Half(Row.left, Lt, Spans.0, BgL, StrongL))
						.child(div().w(px(1.)).h_full().flex_shrink_0().bg(NumC).opacity(0.35))
						.child(Half(Row.right, Rt, Spans.1, BgR, StrongR))
						.into_any_element()
				})
				.collect()
		}))
		.track_scroll(&self.scroll)
		.flex_1();
		v_flex()
			.size_full()
			.bg(P.content_bg)
			.child(Top)
			.child(Head)
			.child(
				div()
					.flex_1()
					.min_h_0()
					.relative()
					.font_family(Font)
					.text_size(px(FontSize))
					.line_height(RowH)
					.on_scroll(cx.listener(move |This, Ev: &ScrollEvent, _, cx| {
						let D = Ev.delta.pixel_delta(RowH);
						let Sideways = if Ev.modifiers.shift { f32::from(D.y) } else { f32::from(D.x) };
						if Sideways != 0.0 {
							This.hoff = (This.hoff - Sideways).clamp(0.0, MaxOff);
							cx.notify();
							cx.stop_propagation();
						}
					}))
					.child(canvas(move |B, _, _| Vw.set(f32::from(B.size.width)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
					.child(v_flex().size_full().child(List)),
			)
			.into_any_element()

	}

	fn render_bytes(&mut self, P: &Palette, cx: &mut Context<Self>) -> AnyElement {

		let State::Bytes(B) = &self.state else { return div().into_any_element() };
		let Sizes = format!("{}  ↔  {}", fw_core::format::size(B.sizes.0), fw_core::format::size(B.sizes.1));
		let Status = match B.at {
			None => format!("{} · {}", t!("Dosyalar aynı"), fw_core::format::size(B.sizes.0)),
			Some(At) => format!("{} · {Sizes}", t!("Fark: {at}. bayt (0x{hex})").replace("{at}", &At.to_string()).replace("{hex}", &format!("{At:X}"))),
		};
		let Has = B.at.is_some();
		let Top = bar(P)
			.child(div().flex_1().min_w_0().truncate().text_color(P.text_secondary).child(Status))
			.when(B.busy, |D| D.child(Icon::new(L::LoaderCircle).size(icon::SM).text_color(P.text_tertiary)))
			.when(B.last, |D| D.child(div().flex_shrink_0().text_xs().text_color(P.text_tertiary).child(t!("Başka fark yok"))))
			.child(tool_button("cmp-first", L::ChevronsUp, t!("İlk fark (↑)").into(), Has, P).on_click(cx.listener(|V, _, _, cx| V.first_difference(cx))))
			.child(
				tool_button("cmp-next-byte", L::ChevronDown, t!("Sonraki fark (↓)").into(), Has && !B.last, P)
					.on_click(cx.listener(|V, _, _, cx| V.next_difference(cx))),
			);
		let Mono = || div().font_family("Cascadia Mono").text_size(px(13.));
		let (TextC, DimC, FaintC) = (P.text, P.text_secondary, P.text_tertiary);
		let W = Washes::of(P);
		let Names = h_flex()
			.px_4()
			.h(px(28.))
			.flex_shrink_0()
			.gap_6()
			.items_center()
			.border_b_1()
			.border_color(P.divider)
			.text_xs()
			.text_color(DimC)
			.child(Mono().w(px(76.)).text_color(FaintC).child(t!("Ofset")))
			.child(div().w(px(540.)).truncate().child(super::file_name(&self.left)))
			.child(div().flex_1().min_w_0().truncate().child(super::file_name(&self.right)));
		let Rows = B.left.len().max(B.right.len()).div_ceil(16usize);
		let List = uniform_list("compare-bytes", Rows, cx.processor(move |This, range: Range<usize>, _window, _cx| {
			let State::Bytes(B) = &This.state else { return Vec::new() };
			range
				.map(|R| {
					let Slice = |V: &[u8]| V[(R * 16usize).min(V.len())..((R + 1) * 16usize).min(V.len())].to_vec();
					let (L, Rr) = (Slice(&B.left), Slice(&B.right));
					let Side = |Mine: &[u8], Other: &[u8], Wash: Hsla| {
						let (Hex, Hm, Text, Tm) = hex_row(Mine, Other);
						let Hl = Hm.into_iter().map(|R| (R, mark(Wash))).collect::<Vec<_>>();
						let Tl = Tm.into_iter().map(|R| (R, mark(Wash))).collect::<Vec<_>>();
						h_flex()
							.gap_4()
							.child(Mono().w(px(400.)).text_color(TextC).child(StyledText::new(Hex).with_highlights(Hl)))
							.child(Mono().w(px(124.)).text_color(DimC).child(StyledText::new(Text).with_highlights(Tl)))
					};
					h_flex()
						.px_4()
						.h(px(22.))
						.gap_6()
						.items_center()
						.child(Mono().w(px(76.)).text_color(FaintC).child(format!("{:08X}", B.start + (R * 16usize) as u64)))
						.child(Side(&L, &Rr, W.removed_strong))
						.child(Side(&Rr, &L, W.added_strong))
						.into_any_element()
				})
				.collect()
		}))
		.track_scroll(&self.byte_scroll)
		.flex_1();
		v_flex().size_full().bg(P.content_bg).child(Top).when(Has, |D| D.child(Names).child(List)).into_any_element()

	}
}

impl Render for CompareView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let P = Palette::for_window(Window);
		match &self.state {
			State::Loading => v_flex()
				.size_full()
				.items_center()
				.justify_center()
				.gap_2()
				.bg(P.content_bg)
				.child(Icon::new(L::LoaderCircle).size(icon::XL).text_color(P.text_secondary))
				.child(div().text_sm().text_color(P.text_secondary).child(t!("Karşılaştırılıyor…")))
				.into_any_element(),
			State::Failed(E) => div().size_full().p_4().bg(P.content_bg).text_color(P.danger).child(E.clone()).into_any_element(),
			State::Text(_) => self.render_text(&P, Cx),
			State::Bytes(_) => self.render_bytes(&P, Cx),
		}

	}
}

#[cfg(test)]
mod tests {
	use super::{hex_row, shown_line};

	#[test]
	fn hex_rows_mark_the_bytes_that_differ() {

		let (Hex, Marks, Text, TextMarks) = hex_row(b"abcdefghij", b"abXdefghiJ");
		assert_eq!(Hex, "61 62 63 64 65 66 67 68  69 6A");
		assert_eq!(Marks.iter().map(|r| &Hex[r.clone()]).collect::<Vec<_>>(), ["63", "6A"]);
		assert_eq!(Text, "abcdefghij");
		assert_eq!(TextMarks.iter().map(|r| &Text[r.clone()]).collect::<Vec<_>>(), ["c", "j"]);
		let (Hex, Marks, Text, _) = hex_row(&[0x41, 0x00], &[0x41]);
		assert_eq!(Hex, "41 00");
		assert_eq!(Marks, [3..5]);
		assert_eq!(Text, "A·");
		assert!(hex_row(&[], &[1, 2]).1.is_empty());

	}

	#[test]
	fn a_shown_line_keeps_its_changed_part_after_tabs() {

		let (Line, Span) = shown_line("\tx = 1", Some(5..6));
		assert_eq!(Line, "    x = 1");
		assert_eq!(&Line[Span.unwrap()], "1");
		let Long = "é".repeat(super::LINE_CUT + 10);
		let (Line, Span) = shown_line(&Long, Some(0..Long.len()));
		assert_eq!(Line.chars().count(), super::LINE_CUT);
		assert_eq!(Span.unwrap(), 0..Line.len());

	}
}

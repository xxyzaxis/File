use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex};
use parking_lot::RwLock;
use fw_core::textload::TextFile;

use crate::look::viewer::{Prepared, Probe, Viewer, looks_like_text};
use crate::look::config::LookSettings;
use super::text_select::{self, Pos, Selection};

pub const EXTENSIONS: &[&str] = &[
	"txt", "md", "markdown", "log", "ini", "cfg", "conf", "toml", "yaml", "yml", "json", "jsonc", "json5", "xml", "csv", "tsv", "rs", "c",
	"h", "cpp", "hpp", "cc", "cs", "java", "kt", "go", "py", "rb", "php", "js", "mjs", "cjs", "ts", "tsx", "jsx", "css", "scss", "less",
	"html", "htm", "vue", "svelte", "sh", "bash", "zsh", "ps1", "psm1", "bat", "cmd", "sql", "lua", "pl", "r", "swift", "dart", "gradle",
	"cmake", "make", "mk", "dockerfile", "gitignore", "gitattributes", "editorconfig", "env", "srt", "vtt", "ass", "nfo", "reg", "inf",
	"properties", "lock", "diff", "patch", "tex", "rst", "adoc", "asm", "s", "hlsl", "glsl", "wgsl", "zig", "nim", "ex", "exs", "erl",
	"hs", "ml", "fs", "clj", "scala", "groovy", "vb", "vbs", "tcl", "awk", "sed", "csproj", "sln", "props", "targets", "xaml", "plist",
];

const SNIFF_MAX: u64 = 64 << 20;
const HIGHLIGHT_MAX: u64 = 2 << 20;

const COPY_MAX: usize = 128 << 20;

#[derive(Default)]
pub struct TextViewer {
	view: Option<Entity<TextView>>,
}

impl Viewer for TextViewer {
	fn name(&self) -> &'static str {
		"text"
	}
	fn priority(&self) -> i32 {
		-5
	}
	fn can_handle(&self, F: &Probe) -> bool {

		if !F.is_file() {
			return false;
		}
		if EXTENSIONS.contains(&F.ext.as_str()) {
			return true;
		}
		if ["cer", "crt", "der", "pem"].contains(&F.ext.as_str()) {
			return false;
		}
		let Small = std::fs::metadata(&F.path).map_or(true, |M| M.len() <= SNIFF_MAX);
		Small && !F.head.is_empty() && looks_like_text(&F.head)

	}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared {

		let Name = super::file_name(&F.path);
		let path = F.path.clone();
		self.view = Some(Cx.new(|Cx| TextView::new(&path, Cx)));
		Prepared::new((900.0, 700.0), Name)

	}
	fn render(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
		self.view.as_ref().map_or_else(|| div().into_any_element(), |V| V.clone().into_any_element())
	}
	fn on_key(&mut self, Key: &str, Mods: &Modifiers, _window: &mut Window, Cx: &mut App) -> bool {

		if Mods.control && !Mods.alt && !Mods.shift && !Mods.platform {
			let Some(V) = &self.view else { return false };
			return match Key {
				"a" => {
					V.update(Cx, |V, Cx| V.select_all(Cx));
					true
				}
				"c" => V.update(Cx, |V, Cx| V.copy(Cx)),
				_ => false,
			};
		}
		if !Mods.alt || Mods.control || Mods.shift {
			return false;
		}
		let Toggle: fn(&mut LookSettings) = match Key {
			"l" => |S| S.look_text_line_numbers = !S.look_text_line_numbers,
			"z" => |S| S.look_text_wrap = !S.look_text_wrap,
			_ => return false,
		};
		crate::look::config::update(Cx, |S| Toggle(S));
		if let Some(V) = &self.view {
			V.update(Cx, |V, Cx| V.relayout(Cx));
		}
		true

	}
	fn cleanup(&mut self) {
		self.view = None;
	}
}

pub(crate) type Spans = Vec<Vec<(Range<usize>, u32)>>;

pub struct TextView {
	file: Option<Arc<TextFile>>,
	error: Option<String>,
	list: ListState,
	spans: Arc<RwLock<Option<Spans>>>,
	_tasks: Vec<Task<()>>,
	hoff: f32,
	cols: std::rc::Rc<std::cell::Cell<usize>>,
	view_w: std::rc::Rc<std::cell::Cell<f32>>,
	sel: Option<Selection>,
	dragging: bool,
	copying: Option<Task<()>>,
}

pub(crate) fn syntax_highlight(path: &Path, Text: &str, Dark: bool) -> Option<Spans> {

	use syntect::easy::HighlightLines;
	use syntect::highlighting::ThemeSet;
	use std::sync::OnceLock;
	static TS: OnceLock<ThemeSet> = OnceLock::new();
	let Ts = TS.get_or_init(ThemeSet::load_defaults);
	let (Ss, Syntax) = super::code_syntax::find(path, Text.lines().next().unwrap_or(""))?;
	let Theme = &Ts.themes[if Dark { "base16-ocean.dark" } else { "InspiredGitHub" }];
	let mut H = HighlightLines::new(Syntax, Theme);
	let mut Out = Vec::new();
	for Line in syntect::util::LinesWithEndings::from(Text) {
		let Regions = H.highlight_line(Line, Ss).ok()?;
		let mut Pos = 0;
		let mut Spans = Vec::new();
		for (Style, Piece) in Regions {
			let c = Style.foreground;
			let End = Pos + Piece.trim_end_matches(['\n', '\r']).len();
			if End > Pos {
				Spans.push((Pos..End, (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32));
			}
			Pos += Piece.len();
		}
		Out.push(Spans);
	}
	Some(Out)

}

impl TextView {
	fn new(path: &Path, Cx: &mut Context<Self>) -> Self {

		let List = ListState::new(0, ListAlignment::Top, px(400.));
		let mut V = Self { file: None, error: None, list: List, spans: Default::default(), _tasks: Vec::new(), hoff: 0., cols: Default::default(), view_w: Default::default(), sel: None, dragging: false, copying: None };
		match TextFile::open(path) {
			Ok(F) => {
				let F = Arc::new(F);
				V.file = Some(F.clone());
				V.index(F.clone(), Cx);
				if F.len() <= HIGHLIGHT_MAX {
					V.highlight(path, Cx);
				}
			}
			Err(E) => V.error = Some(E.to_string()),
		}
		V

	}

	fn index(&mut self, F: Arc<TextFile>, Cx: &mut Context<Self>) {

		let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
		let Worker = F.clone();
		std::thread::Builder::new()
			.name("look-textindex".into())
			.spawn(move || {
				let mut Last = std::time::Instant::now();
				let mut First = true;
				while Worker.index_chunk() {
					if First || Last.elapsed() > Duration::from_millis(120) {
						First = false;
						Last = std::time::Instant::now();
						if Tx.unbounded_send(()).is_err() {
							return;
						}
					}
				}
				let _ = Tx.unbounded_send(());
			})
			.ok();
		self.sync_count();
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			use futures::StreamExt;
			while Rx.next().await.is_some() {
				if This
					.update(Cx, |V, Cx| {
						V.sync_count();
						Cx.notify();
					})
					.is_err()
				{
					break;
				}
			}
		}));

	}

	fn sync_count(&mut self) {

		let Some(F) = &self.file else { return };
		let N = F.line_count();
		let Old = self.list.item_count();
		if N > Old {
			self.list.splice(Old..Old, N - Old);
		}

	}

	fn highlight(&mut self, path: &Path, Cx: &mut Context<Self>) {

		let path = path.to_path_buf();
		let Spans = self.spans.clone();
		let Dark = Cx.window_appearance_dark();
		let Task = Cx.background_spawn(async move {
			let Bytes = std::fs::read(&path).ok()?;
			let (Text, _) = fw_core::textload::detect_and_decode(&Bytes);
			syntax_highlight(&path, &Text, Dark)
		});
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			if let Some(S) = Task.await {
				*Spans.write() = Some(S);
				let _ = This.update(Cx, |V, Cx| {
					V.list.remeasure();
					Cx.notify();
				});
			}
		}));

	}

	fn relayout(&mut self, Cx: &mut Context<Self>) {

		self.list.remeasure();
		Cx.notify();

	}

	fn press(&mut self, Pos: Pos, Drawn: &str, Clicks: usize, Shift: bool, Cx: &mut Context<Self>) {

		let Line = |A: usize, B: usize| Selection { anchor: Pos { line: Pos.line, off: A }, cursor: Pos { line: Pos.line, off: B } };
		self.sel = Some(match (Clicks, self.sel) {
			(1, Some(S)) if Shift => Selection { anchor: S.anchor, cursor: Pos },
			(2, _) => {
				let W = text_select::word_at(Drawn, Pos.off);
				Line(W.start, W.end)
			}
			(N, _) if N >= 3 => Line(0, text_select::END),
			_ => Selection::at(Pos),
		});
		self.dragging = Clicks == 1;
		Cx.notify();

	}

	fn drag_to(&mut self, Pos: Pos, Held: bool, Cx: &mut Context<Self>) {

		if !self.dragging {
			return;
		}
		if !Held {
			self.dragging = false;
			return;
		}
		if let Some(S) = &mut self.sel
			&& S.cursor != Pos
		{
			S.cursor = Pos;
			Cx.notify();
		}

	}

	fn select_all(&mut self, Cx: &mut Context<Self>) {

		self.sel = Some(Selection::all());
		Cx.notify();

	}

	fn copy(&mut self, Cx: &mut Context<Self>) -> bool {

		let (Some(File), Some(Sel)) = (self.file.clone(), self.sel) else { return false };
		if Sel.is_empty() {
			return false;
		}
		let Ex = Cx.background_executor().clone();
		let Task = Cx.background_spawn(async move {
			while Sel.ordered().1.line == text_select::END && !File.is_indexed() {
				Ex.timer(Duration::from_millis(20)).await;
			}
			text_select::copy_text(|I| File.line(I), &Sel, COPY_MAX)
		});
		self.copying = Some(Cx.spawn(async move |_, Cx| match Task.await {
			Some(Text) => {
				let _ = Cx.update(|Cx| Cx.write_to_clipboard(ClipboardItem::new_string(Text)));
			}
			None => log::warn!("look: the selection is over {} MB: not copied", COPY_MAX >> 20),
		}));
		true

	}
}

fn offset_at(Layout: &TextLayout, At: Point<Pixels>, Len: usize) -> usize {

	let I = Layout.index_for_position(At).unwrap_or_else(|I| I);
	if I >= Len { text_select::END } else { I }

}

fn links(Line: &str) -> Vec<Range<usize>> {

	let mut Out = Vec::new();
	let Lower = Line.to_ascii_lowercase();
	let mut At = 0;
	while At < Line.len() {
		let Next = ["https://", "http://", "www."].iter().filter_map(|M| Lower[At..].find(M).map(|I| (At + I, M.len()))).min_by_key(|(I, _)| *I);
		let Some((Start, Prefix)) = Next else { break };
		if Prefix == 4 && Line[..Start].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '/' || c == '.') {
			At = Start + Prefix;
			continue;
		}
		let mut End = Line[Start..].find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`')).map_or(Line.len(), |I| Start + I);
		loop {
			let Tail = Line[Start..End].chars().next_back();
			let Opened = Line[Start..End].matches('(').count();
			let Closed = Line[Start..End].matches(')').count();
			match Tail {
				Some('.' | ',' | ';' | ':' | '!' | '?') => End -= 1,
				Some(')') if Closed > Opened => End -= 1,
				Some(']' | '}') => End -= 1,
				_ => break,
			}
		}
		if End > Start + Prefix {
			Out.push(Start..End);
		}
		At = End.max(Start + Prefix);
	}
	Out

}

fn link_target(Text: &str) -> String {
	if Text.len() >= 4 && Text[..4].eq_ignore_ascii_case("www.") { format!("https://{Text}") } else { Text.to_string() }
}

fn line_text(Id: ElementId, Styled: StyledText, Found: Vec<Range<usize>>, Targets: Vec<String>) -> AnyElement {

	if Targets.is_empty() {
		return Styled.into_any_element();
	}
	InteractiveText::new(Id, Styled)
		.on_click(Found, move |K, _, _| {
			let Some(Url) = Targets.get(K).cloned() else { return };
			std::thread::spawn(move || {
				if let Err(E) = fw_win::shell::open(Path::new(&Url)) {
					log::warn!("look: open link: {E:#}");
				}
			});
		})
		.into_any_element()

}

const RLE: &str = "\u{202B}";
const PDF: &str = "\u{202C}";

fn row_offset(Layout: &TextLayout) -> Pixels {

	let Width = Layout.line_layouts().first().map(|L| L.width()).unwrap_or_default();
	let Bounds = Layout.bounds();
	let Left = (0..=Layout.len()).filter_map(|K| Layout.position_for_index(K).map(|P| P.x)).min_by(|A, B| A.partial_cmp(B).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(Bounds.origin.x);
	Bounds.origin.x + (Bounds.size.width - Width).max(px(0.)) - Left

}

fn rtl_index_at(Layout: &TextLayout, X: Pixels, IsPlace: impl Fn(usize) -> bool) -> usize {

	let Len = Layout.len();
	let Places: Vec<(usize, Pixels)> = (0..=Len).filter(|&K| IsPlace(K)).filter_map(|K| Layout.position_for_index(K).map(|P| (K, P.x))).collect();
	let Some(&(K, Kx)) = Places.iter().min_by(|A, B| (A.1 - X).abs().partial_cmp(&(B.1 - X).abs()).unwrap_or(std::cmp::Ordering::Equal)) else { return 0 };
	let Next = Places.iter().find(|(J, _)| *J > K);
	match Next {
		Some(&(J, Jx)) if Jx < Kx => if X >= Kx { K } else { J },
		Some(&(J, _)) => if X < Kx { K } else { J },
		None => K,
	}

}

fn rows_between(Line: &str, Starts: &[usize]) -> Vec<Range<usize>> {

	let mut Rows = Vec::with_capacity(Starts.len() + 1);
	let mut From = 0;
	for &Next in Starts.iter().chain(std::iter::once(&Line.len())) {
		if Next <= From || Next > Line.len() || !Line.is_char_boundary(Next) {
			continue;
		}
		Rows.push(From..From + Line[From..Next].trim_end().len());
		From = Next;
	}
	if Rows.is_empty() {
		Rows.push(0..Line.len());
	}
	Rows

}

fn rtl_row(
	Line: &str,
	Row: Range<usize>,
	Highlights: &[(Range<usize>, HighlightStyle)],
	Links: &[Range<usize>],
) -> (String, Vec<(Range<usize>, HighlightStyle)>, Vec<(usize, Range<usize>)>) {

	let Inside = |R: &Range<usize>| {
		let (Start, End) = (R.start.max(Row.start), R.end.min(Row.end));
		(Start < End).then(|| Start - Row.start + RLE.len()..End - Row.start + RLE.len())
	};
	let Text = format!("{RLE}{}{PDF}", &Line[Row.clone()]);
	let Highlights = Highlights.iter().filter_map(|(R, H)| Inside(R).map(|R| (R, *H))).collect();
	let Links = Links.iter().enumerate().filter_map(|(K, R)| Inside(R).map(|R| (K, R))).collect();
	(Text, Highlights, Links)

}

pub(crate) fn expand_tabs(Line: &str, Spans: &[(Range<usize>, u32)]) -> (String, Vec<(Range<usize>, u32)>) {

	if !Line.contains('\t') {
		return (Line.to_string(), Spans.to_vec());
	}
	let Shift = |Pos: usize| Pos + 3 * Line.as_bytes()[..Pos.min(Line.len())].iter().filter(|B| **B == b'\t').count();
	let Spans = Spans.iter().map(|(R, c)| (Shift(R.start)..Shift(R.end), *c)).collect();
	(Line.replace('\t', "    "), Spans)

}

trait DarkAppearance {
	fn window_appearance_dark(&self) -> bool;
}

impl DarkAppearance for App {
	fn window_appearance_dark(&self) -> bool {
		matches!(self.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark)
	}
}

impl Render for TextView {
	fn render(&mut self, Window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {

		let P = crate::theme::Palette::for_window(Window);
		let S = cx.global::<LookSettings>();
		let (Numbers, Wrap) = (S.look_text_line_numbers, S.look_text_wrap);
		let FontSize = S.look_text_font_size.clamp(6.0, 72.0);
		let Font: SharedString = if S.look_text_font.trim().is_empty() { "Cascadia Mono".into() } else { S.look_text_font.clone().into() };
		crate::ui_font::prepare(&Font, cx);
		let Some(File) = self.file.clone() else {
			return div().size_full().p_4().text_color(P.danger).child(self.error.clone().unwrap_or_default()).into_any_element();
		};
		let Digits = (File.line_count().max(1) as f64).log10().floor() as usize + 1;
		let Gutter = px(FontSize * 0.62 * Digits.max(3) as f32 + 16.0);
		let Spans = self.spans.clone();
		let (TextC, NumC, LinkC) = (P.text, P.text_tertiary, P.accent);
		let CharW = FontSize * 0.6;
		let TotalW = self.cols.get() as f32 * CharW + f32::from(Gutter) + 32.0;
		let ViewW = self.view_w.get();
		let MaxOff = if Wrap { 0.0 } else { (TotalW - ViewW).max(0.0) };
		self.hoff = self.hoff.clamp(0.0, MaxOff);
		let Hoff = self.hoff;
		let Cols = self.cols.clone();
		let Vw = self.view_w.clone();
		let Family = Font.clone();
		let (This, Sel, SelBg) = (cx.entity().downgrade(), self.sel, P.selection);
		div()
			.size_full()
			.relative()
			.bg(P.content_bg)
			.on_scroll(cx.listener(move |This, Ev: &ScrollEvent, _, cx| {
				if Wrap {
					return;
				}
				let D = Ev.delta.pixel_delta(px(FontSize * 1.45));
				let Sideways = if Ev.modifiers.shift { f32::from(D.y) } else { f32::from(D.x) };
				if Sideways != 0.0 {
					This.hoff = (This.hoff - Sideways).clamp(0.0, MaxOff);
					cx.notify();
					cx.stop_propagation();
				}
			}))
			.child(canvas(move |B, _, _| Vw.set(f32::from(B.size.width)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
			.font_family(Font)
			.text_size(px(FontSize))
			.line_height(px(FontSize * 1.45))
			.child(
				list(self.list.clone(), move |I, Window, _cx| {
					let mut Line = File.line(I).unwrap_or_default();
					if Line.len() > 20_000usize {
						let mut Cut = 20_000usize;
						while !Line.is_char_boundary(Cut) {
							Cut -= 1;
						}
						Line.truncate(Cut);
						Line.push('…');
					}
					let Raw: Vec<(Range<usize>, u32)> = Spans.read().as_ref().and_then(|S| S.get(I)).cloned().unwrap_or_default();
					let (Line, Raw) = expand_tabs(&Line, &Raw);
					let Found = links(&Line);
					let mut Highlights: Vec<(Range<usize>, HighlightStyle)> = Raw
						.into_iter()
						.filter(|(R, _)| R.end <= Line.len() && Line.is_char_boundary(R.start) && Line.is_char_boundary(R.end))
						.filter(|(R, _)| !Found.iter().any(|L| R.start < L.end && L.start < R.end))
						.map(|(R, c)| (R, HighlightStyle { color: Some(rgb(c).into()), ..Default::default() }))
						.collect();
					let Underline = UnderlineStyle { thickness: px(1.), color: Some(LinkC), wavy: false };
					Highlights.extend(Found.iter().map(|R| (R.clone(), HighlightStyle { color: Some(LinkC), underline: Some(Underline), ..Default::default() })));
					Highlights.sort_by_key(|(R, _)| R.start);
					let SelRange = Sel.and_then(|S| S.on_line(I, Line.len())).filter(|R| Line.is_char_boundary(R.start) && Line.is_char_boundary(R.end));
					if let Some(R) = SelRange.clone() {
						Highlights = text_select::with_selection(Highlights, R, SelBg);
					}
					if !Wrap && Line.len() > Cols.get() {
						Cols.set(Line.chars().count());
					}
					let Targets: Vec<String> = Found.iter().map(|R| link_target(&Line[R.clone()])).collect();
					let Rtl = crate::rtl::first_strong_is_rtl(&Line);
					let Drawn = SharedString::from(Line);
					let Line: &str = Drawn.as_ref();
					let mut Layout = None;
					let Text = if !Rtl {
						let Styled = StyledText::new(Drawn.clone()).with_highlights(Highlights);
						Layout = Some(Styled.layout().clone());
						line_text(("look-text-line", I).into(), Styled, Found, Targets)
					} else {
						let Room = ViewW - 16.0 - if Numbers { f32::from(Gutter) } else { 0.0 } - FontSize;
						let Rows = if Wrap && Room > FontSize * 4.0 {
							let mut Wrapper = Window.text_system().line_wrapper(gpui::font(Family.clone()), px(FontSize));
							let Ends: Vec<usize> = Wrapper.wrap_line(&[LineFragment::text(&Line)], px(Room), IndentAdjustment::NoIndent).map(|B| B.ix).collect();
							rows_between(&Line, &Ends)
						} else {
							vec![0..Line.len()]
						};
						div()
							.flex()
							.flex_col()
							.w_full()
							.children(Rows.into_iter().enumerate().map(|(R, Row)| {
								let (Piece, mut RowHighlights, RowLinks) = rtl_row(&Line, Row.clone(), &Highlights, &Found);
								RowHighlights.iter_mut().for_each(|(_, H)| {
									H.underline = None;
									H.background_color = None;
								});
								let RowSel = SelRange.clone().map(|S| S.start.max(Row.start)..S.end.min(Row.end)).filter(|S| S.start < S.end);
								let RowTargets = RowLinks.iter().map(|(K, _)| Targets[*K].clone()).collect();
								let RowLinks = RowLinks.into_iter().map(|(_, L)| L).collect();
								let Styled = StyledText::new(Piece).with_highlights(RowHighlights);
								let RowLayout = Styled.layout().clone();
								let Text = line_text(("look-text-line", I).into(), Styled, RowLinks, RowTargets);
								let AtRow = {
									let (Row, Len) = (Row.clone(), Line.len());
									let PieceText: SharedString = format!("{RLE}{}{PDF}", &Line[Row.clone()]).into();
									move |Layout: &TextLayout, At: Point<Pixels>| {
										let K = rtl_index_at(Layout, At.x - row_offset(Layout), |K| K >= RLE.len() && PieceText.is_char_boundary(K)).saturating_sub(RLE.len());
										let Off = (Row.start + K).min(Row.end);
										if Off >= Len { text_select::END } else { Off }
									}
								};
								div()
									.id(R)
									.w_full()
									.text_right()
									.whitespace_nowrap()
									.when(!Wrap, |D| D.ml(px(Hoff)).mr(px(-Hoff)))
									.on_mouse_down(MouseButton::Left, {
										let (This, Layout, Drawn, AtRow) = (This.clone(), RowLayout.clone(), Drawn.clone(), AtRow.clone());
										move |Ev: &MouseDownEvent, _, cx| {
											let Pos = Pos { line: I, off: AtRow(&Layout, Ev.position) };
											let _ = This.update(cx, |V, cx| V.press(Pos, &Drawn, Ev.click_count, Ev.modifiers.shift, cx));
											cx.stop_propagation();
										}
									})
									.on_mouse_move({
										let (This, Layout) = (This.clone(), RowLayout.clone());
										move |Ev: &MouseMoveEvent, _, cx| {
											let Pos = Pos { line: I, off: AtRow(&Layout, Ev.position) };
											let _ = This.update(cx, |V, cx| V.drag_to(Pos, Ev.pressed_button == Some(MouseButton::Left), cx));
										}
									})
									.when_some(RowSel, |D, S| {
										let (Layout, PieceStart, FontW) = (RowLayout.clone(), Row.start, FontSize * 0.6);
										let Chars: Vec<usize> = Line[S.clone()].char_indices().map(|(K, _)| S.start + K).collect();
										D.relative().child(
											canvas(|_, _, _| {}, move |_, _, Window, _| {
												let Shift = row_offset(&Layout);
												let Xs: Vec<Pixels> = Chars.iter().filter_map(|&K| Layout.position_for_index(K - PieceStart + RLE.len()).map(|P| P.x + Shift)).collect();
												let (Some(&Lo), Some(&Hi)) = (Xs.iter().min_by(|A, B| A.partial_cmp(B).unwrap_or(std::cmp::Ordering::Equal)), Xs.iter().max_by(|A, B| A.partial_cmp(B).unwrap_or(std::cmp::Ordering::Equal))) else { return };
												let Top = Layout.bounds().origin.y;
												Window.paint_quad(fill(Bounds::new(point(Lo, Top), size(Hi - Lo + px(FontW), Layout.line_height())), SelBg));
											})
											.absolute()
											.top_0()
											.left_0()
											.size_full(),
										)
									})
									.child(Text)
							}))
							.into_any_element()
					};
					h_flex()
						.w_full()
						.items_start()
						.px_2()
						.cursor_text()
						.when_some(Layout, |D, Layout| {
							D.on_mouse_down(MouseButton::Left, {
								let (This, Layout, Drawn) = (This.clone(), Layout.clone(), Drawn.clone());
								move |Ev: &MouseDownEvent, _, cx| {
									let Pos = Pos { line: I, off: offset_at(&Layout, Ev.position, Drawn.len()) };
									let _ = This.update(cx, |V, cx| V.press(Pos, &Drawn, Ev.click_count, Ev.modifiers.shift, cx));
									cx.stop_propagation();
								}
							})
							.on_mouse_move({
								let (This, Len) = (This.clone(), Drawn.len());
								move |Ev: &MouseMoveEvent, _, cx| {
									let Pos = Pos { line: I, off: offset_at(&Layout, Ev.position, Len) };
									let _ = This.update(cx, |V, cx| V.drag_to(Pos, Ev.pressed_button == Some(MouseButton::Left), cx));
								}
							})
						})
						.on_mouse_up(MouseButton::Left, {
							let This = This.clone();
							move |_, _, cx| {
								let _ = This.update(cx, |V, _| V.dragging = false);
							}
						})
						.when(Numbers, |D| {
							D.child(div().w(Gutter).flex_shrink_0().pr_3().text_right().text_color(NumC).child((I + 1).to_string()))
						})
						.child(
							div()
								.flex_1()
								.min_w_0()
								.text_color(TextC)
								.map(|D| if Rtl { D.overflow_hidden().child(Text) } else if Wrap { D.whitespace_normal().child(Text) } else { D.overflow_hidden().child(div().whitespace_nowrap().ml(px(-Hoff)).child(Text)) }),
						)
						.into_any_element()
				})
				.size_full(),
			)
			.when(!Wrap && MaxOff > 0.0 && ViewW > 0.0, |D| {
				let Thumb = (ViewW * ViewW / TotalW).max(24.0);
				let Left = (ViewW - Thumb) * (Hoff / MaxOff);
				D.child(div().absolute().bottom(px(2.)).left(px(Left)).w(px(Thumb)).h(px(4.)).rounded_full().bg(NumC).opacity(0.7))
			})
			.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	use super::{PDF, RLE, expand_tabs, link_target, links, rows_between, rtl_row};
	use gpui::HighlightStyle;

	#[test]
	fn web_links_are_found_without_the_punctuation_around_them() {

		let Pick = |L: &str| links(L).into_iter().map(|R| L[R].to_string()).collect::<Vec<_>>();
		assert_eq!(Pick("see https://example.com/a?b=1."), ["https://example.com/a?b=1"]);
		assert_eq!(Pick("(docs at http://x.org/wiki/Foo_(bar)) and www.rust-lang.org, ok"), ["http://x.org/wiki/Foo_(bar)", "www.rust-lang.org"]);
		assert_eq!(Pick("<a href=\"https://e.com/x\">"), ["https://e.com/x"]);
		assert_eq!(Pick("HTTPS://UPPER.CASE/Path"), ["HTTPS://UPPER.CASE/Path"]);
		assert!(Pick("file:///C:/Windows/notepad.exe awww.x https:// ftp://a.b").is_empty());
		assert_eq!(Pick("ğüş https://ü.example/ş — next"), ["https://ü.example/ş"]);
		assert_eq!(link_target("www.a.b"), "https://www.a.b");
		assert_eq!(link_target("http://a.b"), "http://a.b");

	}

	#[test]
	fn spans_follow_expanded_tabs() {

		let (Line, Spans) = expand_tabs("\tx = 1", &[(1..2, 0xff0000), (5..6, 0x00ff00)]);
		assert_eq!(Line, "    x = 1");
		assert_eq!(Spans, vec![(4..5, 0xff0000), (8..9, 0x00ff00)]);
		assert_eq!(&Line[Spans[0].0.clone()], "x");
		assert_eq!(&Line[Spans[1].0.clone()], "1");

	}

	#[test]
	fn a_wrapped_right_to_left_line_keeps_its_reading_order() {

		let Line = "שלום עולם ומה שלומך";
		let A = "שלום ".len();
		let B = A + "עולם ".len();
		let Rows = rows_between(Line, &[A, B]);
		assert_eq!(Rows.iter().map(|r| &Line[r.clone()]).collect::<Vec<_>>(), ["שלום", "עולם", "ומה שלומך"]);
		assert_eq!(rows_between(Line, &[]), vec![0..Line.len()]);
		assert_eq!(rows_between("", &[]), vec![0..0]);

	}

	#[test]
	fn highlights_and_links_follow_a_row_into_its_embedding() {

		let Line = "ראו https://a.b/c כאן";
		let Link = Line.find("https").unwrap()..Line.find(" כאן").unwrap();
		let H = HighlightStyle::default();
		let Row = 0..Link.start + "https://".len();
		let (Text, Highlights, Links) = rtl_row(Line, Row.clone(), &[(Link.clone(), H)], &[Link.clone()]);
		assert!(Text.starts_with(RLE) && Text.ends_with(PDF));
		assert_eq!(&Text[RLE.len()..Text.len() - PDF.len()], &Line[Row]);
		let (K, Piece) = Links[0].clone();
		assert_eq!((K, &Text[Piece.clone()]), (0, "https://"));
		assert_eq!(Highlights[0].0, Piece);
		let Rest = Line.find(" כאן").unwrap() + 1..Line.len();
		let (Text, Highlights, Links) = rtl_row(Line, Rest, &[(Link.clone(), H)], &[Link]);
		assert_eq!(&Text[RLE.len()..Text.len() - PDF.len()], "כאן");
		assert!(Highlights.is_empty() && Links.is_empty());

	}
}

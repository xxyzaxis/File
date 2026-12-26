use std::cell::{Cell, OnceCell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use markdown::mdast as md;
use gpui::*;
use crate::selection::{Registration, Selection, TextBlock};
use crate::FluentBuilder as _;
use crate::tokens::{self, document, radius, space, typography};

use unicode_bidi::{BidiClass, bidi_class};
use unicode_segmentation::UnicodeSegmentation;

const RLE: &str = "\u{202B}";
const PDF: &str = "\u{202C}";
const BULLETS: [&str; 5] = ["•", "◦", "▪", "‣", "⁃"];

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Marks {
	bold: bool,
	italic: bool,
	strike: bool,
	code: bool,
	link: Option<usize>,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Rich {
	text: String,
	spans: Vec<(Range<usize>, Marks)>,
	links: Vec<Link>,
	direction: Option<bool>,
	at: usize,
}

impl Rich {
	pub fn literal(&self) -> &str { &self.text }

	fn push(&mut self, S: &str, Marks: Marks) {

		if S.is_empty() {
			return;
		}
		if self.direction.is_none() {
			self.direction = S.chars().find_map(char_rtl_strong);
		}
		let Start = self.text.len();
		self.text.push_str(S);
		match self.spans.last_mut() {
			Some((R, M)) if *M == Marks && R.end == Start => R.end = self.text.len(),
			_ => self.spans.push((Start..self.text.len(), Marks)),
		}

	}

	fn spans_in(&self, range: &Range<usize>) -> &[(Range<usize>, Marks)] {

		if range.is_empty() { return &[]; }
		let First = self.spans.partition_point(|(R, _)| R.end <= range.start);
		let Rest = &self.spans[First..];
		&Rest[..Rest.partition_point(|(R, _)| R.start < range.end)]

	}

	fn is_rtl(&self) -> bool {
		self.direction == Some(true)
	}
}

#[derive(Clone, Debug, PartialEq)]
enum Link {
	Url(SharedString),
	Paragraph(usize),
}

type OpenLink = fn(&str, &mut Window, &mut App);
pub const DOCUMENT: &str = "fw-markdown";

#[derive(Clone)]
pub struct Markdown {
	footnotes: bool,
	blocks: Arc<[Block]>,
	open: OpenLink,
}

impl Markdown {
	pub fn parse(Source: &str, Open: OpenLink) -> Self {

		let Parsed = std::panic::catch_unwind(|| markdown::to_mdast(Source, &markdown::ParseOptions::gfm()));
		let mut Parser = Parser::default();
		let Blocks = match &Parsed {
			Ok(Ok(md::Node::Root(root))) => {
				Parser.definitions(&root.children);
				Parser.document(&root.children)
			}
			_ => {
				let mut text = Rich::default();
				text.push(Source, Marks::default());
				vec![Block::Para(Flow::Text(Arc::new(text)))]
			}
		};
		Self { blocks: Blocks.into(), open: Open, footnotes: !Parser.notes.is_empty() }

	}

	pub fn in_pane(&self, Pane: Stateful<Div>, Window: &mut Window) -> Stateful<Div> {

		let Scroll = self.footnotes.then(|| Window.with_global_id("fw-notes".into(), |Id, Window| {
			Window.with_element_state_mut::<ScrollHandle, _>(Id, |Slot, _| Slot.get_or_insert_default().clone())
		}));
		Pane.when_some(Scroll.as_ref(), |Pane, Handle| Pane.track_scroll(Handle))
			.child(Page { doc: self.clone(), scroll: Scroll })

	}
}

#[derive(IntoElement)]
struct Page {
	doc: Markdown,
	scroll: Option<ScrollHandle>,
}

impl RenderOnce for Page {
	fn render(self, Window: &mut Window, Cx: &mut App) -> impl IntoElement {

		let Colors = Colors::of(Window, Cx);
		div().id(DOCUMENT).w_full().min_w_0().flex().flex_col().gap(space::MD)
			.children(self.doc.blocks.iter().map(|B| render_block(B, Colors, None, &self, Window, Cx)))

	}
}

enum Block {
	Para(Flow),
	Heading { level: u8, text: Flow, first: bool },
	List { rtl: bool, items: Vec<Item> },
	Quote(Vec<Block>),
	Table(Table),
	Code { text: Arc<Rich>, lang: Option<SharedString> },
	Rule,
}

struct Item {
	checked: Option<bool>,
	marker: SharedString,
	blocks: Vec<Block>,
}

struct Table {
	rows: Vec<Vec<Flow>>,
	weights: Vec<f32>,
	align: Vec<md::AlignKind>,
	rtl: bool,
}

enum Flow {
	Text(Arc<Rich>),
	Mixed(Vec<Piece>),
}

enum Piece {
	Text(Arc<Rich>),
	Image(Arc<Picture>),
}

struct Picture {
	at: usize,
	alt: SharedString,
	link: Option<SharedString>,
	source: PictureSource,
}

enum PictureSource {
	Uri(SharedUri),
	Embedded(Arc<Image>),
}

impl PictureSource {
	fn new(Url: &str) -> Self {

		if let Ok(Data) = data_url::DataUrl::process(Url) {
			let Mime = Data.mime_type();
			let Kind = format!("{}/{}", Mime.type_, Mime.subtype);
			if let Some(Format) = ImageFormat::from_mime_type(&Kind)
				&& let Ok((Bytes, _)) = Data.decode_to_vec() {
				return Self::Embedded(Arc::new(Image::from_bytes(Format, Bytes)));
			}
		}
		Self::Uri(Url.into())

	}
}

impl Flow {
	fn direction(&self) -> Option<bool> {
		match self {
			Self::Text(R) => R.direction,
			Self::Mixed(Parts) => Parts.iter().find_map(|P| match P {
				Piece::Text(R) => R.direction,
				Piece::Image(I) => I.alt.chars().find_map(char_rtl_strong),
			}),
		}
	}

	fn width_hint(&self) -> usize {
		match self {
			Self::Text(R) => R.text.chars().take(60).count(),
			Self::Mixed(Parts) => Parts.iter().map(|P| match P {
				Piece::Text(R) => R.text.chars().take(60).count(),
				Piece::Image(_) => 12,
			}).sum::<usize>().min(60),
		}
	}
}

struct Note<'a> {
	at: usize,
	definition: &'a md::FootnoteDefinition,
	from: Vec<usize>,
}

#[derive(Default)]
struct Parser<'a> {
	notes: Vec<Note<'a>>,
	numbers: std::collections::HashMap<&'a str, usize>,
	references: std::collections::HashMap<&'a str, &'a str>,
	next: usize,
}

impl<'a> Parser<'a> {
	fn definitions(&mut self, Nodes: &'a [md::Node]) {
		for Node in Nodes {
			if let md::Node::Definition(D) = Node {
				self.references.entry(&D.identifier).or_insert(&D.url);
			} else if let md::Node::FootnoteDefinition(F) = Node {
				let At = self.id();
				self.numbers.insert(&F.identifier, self.notes.len());
				self.notes.push(Note { at: At, definition: F, from: Vec::new() });
				self.definitions(&F.children);
			} else if let Some(Children) = Node.children() {
				self.definitions(Children);
			}
		}
	}

	fn id(&mut self) -> usize {

		self.next += 1;
		self.next

	}

	fn document(&mut self, Nodes: &[md::Node]) -> Vec<Block> {

		let mut Blocks = self.blocks(Nodes, 0);
		if self.notes.is_empty() { return Blocks; }
		let mut Bodies = Vec::with_capacity(self.notes.len());
		for I in 0..self.notes.len() {
			let Definition = self.notes[I].definition;
			Bodies.push(self.blocks(&Definition.children, 0));
		}
		Blocks.push(Block::Rule);
		for (I, (Note, Body)) in self.notes.iter().zip(Bodies).enumerate() {
			let mut Label = Rich { at: Note.at, ..Default::default() };
			Label.push(&format!("[{}]", I + 1), Marks { bold: true, ..Default::default() });
			for &From in &Note.from {
				let link = Some(Label.links.len());
				Label.links.push(Link::Paragraph(From));
				Label.push(" ↩", Marks { link, ..Default::default() });
			}
			Blocks.push(Block::Para(Flow::Text(Arc::new(Label))));
			Blocks.extend(Body);
		}
		Blocks

	}

	fn blocks(&mut self, Nodes: &[md::Node], Depth: usize) -> Vec<Block> {

		let mut Blocks = Vec::with_capacity(Nodes.len());
		for Node in Nodes {
			let block = match Node {
				md::Node::Paragraph(P) => Block::Para(self.flow(&P.children)),
				md::Node::Heading(H) => Block::Heading {
					text: self.flow(&H.children), level: H.depth, first: Blocks.is_empty(),
				},
				md::Node::Blockquote(Q) => Block::Quote(self.blocks(&Q.children, Depth)),
				md::Node::ThematicBreak(_) => Block::Rule,
				md::Node::List(L) => {
					let mut Items = Vec::with_capacity(L.children.len());
					let mut Rtl = false;
					for Child in &L.children {
						let md::Node::ListItem(Item) = Child else { continue };
						let Blocks = self.blocks(&Item.children, Depth + 1);
						if Items.is_empty() {
							Rtl = match Blocks.first() {
								Some(Block::Para(P) | Block::Heading { text: P, .. }) => P.direction() == Some(true),
								Some(Block::List { rtl: Rtl, .. }) => *Rtl,
								_ => false,
							};
						}
						let marker = marker(L, Items.len(), Item.checked, Depth, Rtl);
						Items.push(Item { marker, checked: Item.checked, blocks: Blocks });
					}
					Block::List { rtl: Rtl, items: Items }
				}
				md::Node::Table(T) => {
					let mut Rows = Vec::with_capacity(T.children.len());
					let mut Weights = Vec::<f32>::new();
					let mut Direction = None;
					for Row in &T.children {
						let md::Node::TableRow(Row) = Row else { continue };
						let mut Cells = Vec::with_capacity(Row.children.len());
						for cell in &Row.children {
							let md::Node::TableCell(cell) = cell else { continue };
							let Flow = self.flow(&cell.children);
							Direction = Direction.or_else(|| Flow.direction());
							let C = Cells.len();
							if C == Weights.len() { Weights.push(0.); }
							Weights[C] = Weights[C].max(Flow.width_hint() as f32 + 4.);
							Cells.push(Flow);
						}
						Rows.push(Cells);
					}
					Block::Table(Table { rows: Rows, weights: Weights, align: T.align.clone(), rtl: Direction.unwrap_or(false) })
				}
				md::Node::Code(C) => {
					let mut Rich = Rich { at: self.id(), ..Default::default() };
					Rich.push(&C.value.replace('\t', "    "), Marks::default());
					let Lang = C.lang.as_deref().filter(|S| !S.is_empty()).map(SharedString::from);
					Block::Code { text: Arc::new(Rich), lang: Lang }
				}
				md::Node::Html(H) => {
					let mut Rich = Rich { at: self.id(), ..Default::default() };
					Rich.push(&H.value, Marks::default());
					Block::Para(Flow::Text(Arc::new(Rich)))
				}
				_ => continue,
			};
			Blocks.push(block);
		}
		Blocks

	}

	fn flow(&mut self, Nodes: &[md::Node]) -> Flow {

		let mut Rich = Rich { at: self.id(), ..Default::default() };
		let mut Parts = Vec::new();
		self.walk(Nodes, Marks::default(), &mut Rich, &mut Parts);
		let End = Rich.text.trim_end().len();
		Rich.text.truncate(End);
		Rich.spans.retain_mut(|(range, _)| {
			range.end = range.end.min(End);
			range.start < range.end
		});
		if Parts.is_empty() { return Flow::Text(Arc::new(Rich)); }
		if !Rich.text.is_empty() { Parts.push(Piece::Text(Arc::new(Rich))); }
		Flow::Mixed(Parts)

	}

	fn walk(&mut self, Nodes: &[md::Node], Marks: Marks, Rich: &mut Rich, Parts: &mut Vec<Piece>) {

		let mut Marks = Marks;
		for Node in Nodes {
			let At = Rich.at;
			let mut Next = Marks;
			match Node {
				md::Node::Text(T) => {
					if T.value.contains(['\r', '\n']) {
						Rich.push(&T.value.replace("\r\n", " ").replace(['\r', '\n'], " "), Marks);
					} else {
						Rich.push(&T.value, Marks);
					}
				}
				md::Node::Strong(_) => Next.bold = true,
				md::Node::Emphasis(_) => Next.italic = true,
				md::Node::Delete(_) => Next.strike = true,
				md::Node::InlineCode(C) => Rich.push(&C.value, Marks { code: true, ..Marks }),
				md::Node::Link(L) => {
					Next.link = Some(Rich.links.len());
					Rich.links.push(Link::Url(L.url.as_str().into()));
				}
				md::Node::LinkReference(L) => if let Some(Url) = self.references.get(L.identifier.as_str()) {
					Next.link = Some(Rich.links.len());
					Rich.links.push(Link::Url((*Url).into()));
				},
				md::Node::Image(I) => self.image(&I.alt, &I.url, Marks, Rich, Parts),
				md::Node::ImageReference(I) => {
					if let Some(&Url) = self.references.get(I.identifier.as_str()) {
						self.image(&I.alt, Url, Marks, Rich, Parts);
					} else { Rich.push(&I.alt, Marks); }
				}
				md::Node::Break(_) => Rich.push("\n", Marks),
				md::Node::FootnoteReference(F) => {
					if let Some(&I) = self.numbers.get(F.identifier.as_str()) {
						let Note = &mut self.notes[I];
						Note.from.push(Rich.at);
						let link = Some(Rich.links.len());
						Rich.links.push(Link::Paragraph(Note.at));
						Rich.push(&format!("[{}]", I + 1), Marks { link, ..Marks });
					} else {
						Rich.push(&format!("[^{}]", F.identifier), Marks);
					}
				}
				md::Node::Html(H) if matches!(H.value.to_ascii_lowercase().as_str(), "<br>" | "<br/>" | "<br />") => Rich.push("\n", Marks),
				_ => {}
			}
			if let Some(Children) = Node.children() {
				self.walk(Children, Next, Rich, Parts);
			}
			if Marks.link.is_some() && Rich.at != At { Marks.link = Some(0); }
		}

	}

	fn image(&mut self, Alt: &str, Url: &str, Marks: Marks, Rich: &mut Rich, Parts: &mut Vec<Piece>) {

		let link = Marks.link.and_then(|I| match &Rich.links[I] {
			Link::Url(Url) => Some(Url.clone()),
			Link::Paragraph(_) => None,
		});
		let Picture = Picture {
			at: self.id(), alt: if Alt.is_empty() { "\u{fffc}" } else { Alt }.into(),
			link, source: PictureSource::new(Url),
		};
		let mut Tail = Rich { at: self.id(), ..Default::default() };
		if let Some(K) = Marks.link {
			Tail.links.push(Rich.links[K].clone());
		}
		let Before = std::mem::replace(Rich, Tail);
		if !Before.text.is_empty() { Parts.push(Piece::Text(Arc::new(Before))); }
		Parts.push(Piece::Image(Arc::new(Picture)));

	}
}

fn char_rtl_strong(C: char) -> Option<bool> {
	match bidi_class(C) {
		BidiClass::R | BidiClass::AL => Some(true),
		BidiClass::L => Some(false),
		_ => None,
	}
}

fn marker(List: &md::List, Ix: usize, Checked: Option<bool>, Depth: usize, Rtl: bool) -> SharedString {

	if let Some(Checked) = Checked {
		return if Checked { "☑" } else { "☐" }.into();
	}
	if !List.ordered {
		return BULLETS[Depth.min(BULLETS.len() - 1)].into();
	}
	let N = List.start.unwrap_or(1).saturating_add(Ix as u32);
	let Label = if Depth == 0 || List.start == Some(0) {
		N.to_string()
	} else {
		let First = if Depth == 1 { b'A' } else { b'a' };
		let (mut Rest, mut Letters) = (N, Vec::new());
		while Rest > 0 {
			Rest -= 1;
			Letters.push((First + (Rest % 26) as u8) as char);
			Rest /= 26;
		}
		Letters.into_iter().rev().collect()
	};
	if Rtl { format!("{RLE}{Label}.{PDF}").into() } else { format!("{Label}.").into() }

}

#[derive(Clone, Copy, PartialEq)]
struct Colors {
	text: Hsla,
	link: Hsla,
	muted: Hsla,
	code_bg: Hsla,
}

impl Colors {
	fn of(Window: &Window, Cx: &App) -> Self {

		let Doc = Cx.global::<crate::Theme>().document();
		Colors { text: Window.text_style().color, link: Doc.ink, muted: Doc.muted, code_bg: Doc.code }

	}
}

pub fn mail_paragraphs(text: &str) -> Vec<Arc<Rich>> {

	let mut Paragraphs = Vec::new();
	let mut Rich = Rich::default();
	for (I, Line) in text.lines().enumerate() {
		if I > 0 {
			if Rich.text.ends_with('\n') && !Line.trim().is_empty() {
				Paragraphs.push(Arc::new(Rich));
				Rich = Rich { at: I, ..Default::default() };
			} else {
				Rich.push("\n", Marks::default());
			}
		}
		Rich.push(Line, Marks::default());
	}
	Paragraphs.push(Arc::new(Rich));
	Paragraphs

}

pub fn mail_body(Paragraphs: &[Arc<Rich>], Window: &Window, Cx: &App) -> AnyElement {

	let Colors = Colors::of(Window, Cx);
	div().w_full().flex().flex_col()
		.children(Paragraphs.iter().map(|P| RichText::new(P.clone(), Colors).right(P.is_rtl())))
		.into_any_element()

}

pub fn plain_text(text: &SharedString, Window: &Window, Cx: &App) -> AnyElement {

	if !crate::input::has_rtl(text) {
		return text.clone().into_any_element();
	}
	let Colors = Colors::of(Window, Cx);
	div()
		.w_full()
		.flex()
		.flex_col()
		.children(text.lines().map(|Line| {
			if crate::input::first_strong_is_rtl(Line) {
				let At = Line.as_ptr() as usize - text.as_ptr() as usize;
				let Line = Line.trim_end().replace('\t', "    ");
				let Rich = Rich { spans: vec![(0..Line.len(), Marks::default())], text: Line, direction: Some(true), at: At, ..Rich::default() };
				RichText::new(Arc::new(Rich), Colors).into_any_element()
			} else {
				div().child(if Line.is_empty() { " ".to_string() } else { Line.to_string() }).into_any_element()
			}
		}))
		.into_any_element()

}

fn alignment(Rtl: bool) -> TextAlign {
	if Rtl { TextAlign::Right } else { TextAlign::Left }
}

fn column_alignment(Align: Option<&md::AlignKind>, Rtl: bool) -> TextAlign {
	match Align {
		Some(md::AlignKind::Center) => TextAlign::Center,
		Some(md::AlignKind::Left) => TextAlign::Left,
		Some(md::AlignKind::Right) => TextAlign::Right,
		_ => alignment(Rtl),
	}
}

impl Flow {
	fn draw(&self, Colors: Colors, Align: TextAlign, Separator: &'static str, Page: &Page) -> AnyElement {

		let text = |Rich: &Arc<Rich>, Separator, Inline| {
			let mut Element = RichText::new(Rich.clone(), Colors);
			Element.align = Align;
			Element.separator = Separator;
			if !Rich.links.is_empty() {
				Element.open = Some(Page.doc.open);
				Element.scroll = Page.scroll.clone();
			}
			Element.inline = Inline;
			Element
		};
		match self {
			Self::Text(R) => text(R, Separator, false).into_any_element(),
			Self::Mixed(Parts) => div().flex().flex_wrap().items_center().w_full()
				.when(Align == TextAlign::Right, |D| D.flex_row_reverse())
				.when(Align == TextAlign::Center, |D| D.justify_center())
				.children(Parts.iter().enumerate().map(|(I, Part)| {
					let Before = if I == 0 { Separator } else { "" };
					match Part {
						Piece::Text(R) => text(R, Before, true).into_any_element(),
						Piece::Image(Picture) => PictureElement::new(Picture.clone(), Before, Page.doc.open).into_any_element(),
					}
				})).into_any_element(),
		}

	}
}

struct PictureHit {
	picture: Arc<Picture>,
	bounds: Bounds<Pixels>,
	separator: &'static str,
}

impl TextBlock for PictureHit {
	fn text(&self) -> &str { &self.picture.alt }
	fn separator(&self) -> &'static str { self.separator }
	fn contains(&self, Pos: Point<Pixels>) -> bool { self.bounds.contains(&Pos) }
	fn caret(&self, Pos: Point<Pixels>) -> usize {
		if Pos.y < self.bounds.top() || (Pos.y <= self.bounds.bottom() && Pos.x < self.bounds.center().x) {
			0
		} else {
			self.text().len()
		}
	}
	fn unit(&self, _: usize, _: usize) -> Range<usize> { 0..self.text().len() }
}

struct PictureElement {
	picture: Arc<Picture>,
	separator: &'static str,
	image: AnyElement,
}

fn opens(Event: &ClickEvent) -> bool {
	match Event {
		ClickEvent::Mouse(M) => matches!(M.up.button, MouseButton::Left | MouseButton::Middle)
			&& M.up.click_count == 1 && !M.down.modifiers.shift
			&& !tokens::selection::dragged(M.up.position - M.down.position),
		ClickEvent::Keyboard(_) => true,
		ClickEvent::Touch(T) => !T.long_press,
	}
}

impl PictureElement {
	fn new(Picture: Arc<Picture>, Separator: &'static str, Open: OpenLink) -> Self {

		let Source = match &Picture.source {
			PictureSource::Uri(Uri) => ImageSource::from(Uri.clone()),
			PictureSource::Embedded(Image) => ImageSource::from(Image.clone()),
		};
		let Alt = Picture.alt.clone();
		let Image = img(Source).id("picture").object_fit(ObjectFit::Contain).max_w(relative(1.))
			.with_fallback(move || Alt.clone().into_any_element())
			.when_some(Picture.link.clone(), |img, Url| {
				let Click = move |Event: &ClickEvent, Window: &mut Window, Cx: &mut App| {
					if opens(Event) {
						Cx.stop_propagation();
						Open(&Url, Window, Cx);
					}
				};
				img.cursor_pointer().focusable().tab_stop(true).role(Role::Link)
					.aria_label(Picture.alt.clone()).on_click(Click.clone()).on_aux_click(Click)
			});
		Self { picture: Picture, separator: Separator, image: Image.into_any_element() }

	}
}

impl Element for PictureElement {
	type RequestLayoutState = ();
	type PrepaintState = Registration;

	fn id(&self) -> Option<ElementId> { Some(("fw-picture", self.picture.at).into()) }
	fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
	fn a11y_role(&self) -> Option<Role> { self.picture.link.is_none().then_some(Role::Image) }

	fn write_a11y_info(&self, Node: &mut accesskit::Node) {
		Node.set_label(self.picture.alt.as_str());
	}

	fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Window: &mut Window, Cx: &mut App) -> (LayoutId, ()) {
		(self.image.request_layout(Window, Cx), ())
	}

	fn prepaint(&mut self, Id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Bounds: Bounds<Pixels>, _: &mut (), Window: &mut Window, Cx: &mut App) -> Registration {

		self.image.prepaint(Window, Cx);
		let Hit = Window.insert_hitbox(Bounds, HitboxBehavior::Normal);
		let block = PictureHit { picture: self.picture.clone(), bounds: Bounds, separator: self.separator };
		Selection::for_window(Window, Cx).register_block(Id.unwrap(), Hit, Rc::new(block))

	}

	fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Bounds: Bounds<Pixels>, _: &mut (), Registration: &mut Registration, Window: &mut Window, Cx: &mut App) {

		self.image.paint(Window, Cx);
		if Registration.range().is_some() {
			Window.paint_quad(fill(Bounds, Cx.global::<crate::Theme>().selection()));
		}

	}
}

fn render_block(block: &Block, Colors: Colors, Inside: Option<bool>, Page: &Page, Window: &Window, Cx: &App) -> AnyElement {

	let Body = Window.text_style().font_size.to_pixels(Window.rem_size());
	let Theme = Cx.global::<crate::Theme>();
	let Border = Theme.document().rule;
	match block {
		Block::Para(R) => R.draw(Colors, alignment(Inside.unwrap_or_else(|| R.direction() == Some(true))), "\n", Page),
		Block::Heading { level: Level, text, first: First } => {
			let (Scale, LineHeight, Gap) = document::heading(*Level);
			let Size = Body * Scale;
			let Top = if *First { px(0.) } else { (Size * Gap - space::MD.to_pixels(Window.rem_size())).max(px(0.)) };
			div().w_full().pt(Top).text_size(Size).line_height(relative(LineHeight))
				.font_weight(typography::TITLE.weight)
				.when(*Level >= 6, |D| D.text_color(Colors.muted))
				.child(text.draw(Colors, alignment(text.direction() == Some(true)), "\n", Page))
				.into_any_element()
		}
		Block::Rule => div().w_full().h(tokens::BORDER).bg(Border).into_any_element(),
		Block::Quote(Children) => div().w_full().flex().flex_col().gap(space::SM)
			.border_l(document::RULE).border_color(Border).pl(space::MD).text_color(Colors.muted)
			.children(Children.iter().map(|B| render_block(B, Colors, Inside, Page, Window, Cx)))
			.into_any_element(),
		Block::List { rtl: Rtl, items: Items } => {
			div().w_full().flex().flex_col().gap(Body * document::ITEM_GAP)
				.children(Items.iter().map(|Item| {
					div().w_full().flex().when(*Rtl, |D| D.flex_row_reverse()).items_start()
						.child(div().flex_none().min_w(Body * document::INDENT)
							.when(*Rtl, |D| D.pl(Body * document::MARKER_GAP))
							.when(!*Rtl, |D| D.pr(Body * document::MARKER_GAP))
							.text_color(Colors.muted).child(Item.marker.clone()))
						.child(div().flex_1().min_w_0().flex().flex_col()
							.when(Item.checked == Some(true), |D| D.text_color(Colors.muted))
							.children(Item.blocks.iter().map(|B| render_block(B, Colors, Some(*Rtl), Page, Window, Cx))))
				})).into_any_element()
		}
		Block::Table(Table) => {
			let Rtl = Table.rtl;
			div().w_full().text_size(Body * document::TABLE_SCALE).bg(Theme.card)
				.border(tokens::BORDER).border_color(Border).rounded(radius::SMALL).overflow_hidden()
				.children(Table.rows.iter().enumerate().map(|(R, Row)| {
					div().w_full().flex().when(Rtl, |D| D.flex_row_reverse())
						.when(R + 1 < Table.rows.len(), |D| D.border_b(tokens::BORDER)).border_color(Border)
						.when(R == 0, |D| D.bg(Colors.code_bg).font_weight(typography::LABEL.weight))
						.children(Table.weights.iter().enumerate().map(|(C, &Weight)| {
							let More = C + 1 < Table.weights.len();
							div().flex_basis(px(0.)).flex_grow(Weight).min_w_0().px(space::MD).py(document::CELL_Y)
								.when(More && Rtl, |D| D.border_l(tokens::BORDER))
								.when(More && !Rtl, |D| D.border_r(tokens::BORDER))
								.border_color(Border)
								.when_some(Row.get(C), |D, cell| {
									let Align = column_alignment(Table.align.get(C), Rtl);
									D.child(cell.draw(Colors, Align, if C == 0 { "\n" } else { "\t" }, Page))
								})
						}))
				})).into_any_element()
		}
		Block::Code { text, lang: Lang } => {
			let PadX = space::LG.to_pixels(Window.rem_size());
			div()
				.w_full()
				.min_w_0()
				.relative()
				.px(PadX)
				.pt(document::CODE_Y * if Lang.is_some() { 2. } else { 1. })
				.pb(document::CODE_Y)
				.bg(Colors.code_bg)
				.border(tokens::BORDER)
				.border_color(Theme.document().rule)
				.rounded(radius::SMALL)
				.font_family(crate::theme::mono_font(Cx))
				.text_size(typography::CODE)
				.line_height(relative(document::CODE_LINE))
				.child(RichText::new(text.clone(), Colors).right(false).embed(false))
				.when_some(Lang.clone(), |D, Lang| {
					D.child(
						div()
							.absolute()
							.top(document::CELL_Y)
							.right(space::MD)
							.font_family(Theme.font_family.clone())
							.text_size(typography::CODE_LABEL)
							.line_height(typography::CODE_LABEL_HEIGHT)
							.text_color(Colors.muted)
							.child(Lang),
					)
				})
				.into_any_element()
		}
	}

}

fn fit_graphemes(Ends: &[usize], Start: usize, Max: f32, Hint: usize, Width: &impl Fn(Range<usize>) -> f32) -> Result<usize, f32> {

	let Last = Ends.len() - 1;
	let (Lo, Hi) = if Hint == 0 {
		let (mut Lo, mut Step) = (0, 1);
		let Hi = loop {
			let Probe = Lo + Step;
			if Probe >= Last { break Last; }
			if Width(Start..Ends[Probe]) <= Max {
				Lo = Probe;
				Step *= 2;
			} else {
				break Probe;
			}
		};
		(Lo, Hi)
	} else {
		let P = Hint.min(Last);
		let Pw = Width(Start..Ends[P]);
		if Pw <= Max {
			if P == Last { return Err(Pw); }
			let (mut Lo, mut Step) = (P, 1);
			let Hi = loop {
				let Probe = (Lo + Step).min(Last);
				let W = Width(Start..Ends[Probe]);
				if W <= Max {
					if Probe == Last { return Err(W); }
					Lo = Probe;
					Step *= 2;
				} else {
					break Probe;
				}
			};
			(Lo, Hi)
		} else if P <= 1 {
			(0, 1)
		} else {
			let (mut Hi, mut Step) = (P, 1);
			let Lo = loop {
				if Step >= Hi { break 0; }
				let Probe = Hi - Step;
				if Width(Start..Ends[Probe]) <= Max { break Probe; }
				Hi = Probe;
				Step *= 2;
			};
			(Lo, Hi)
		}
	};
	Ok(Lo + 1 + Ends[Lo + 1..Hi].partition_point(|&E| Width(Start..E) <= Max))

}

fn cut_rows(text: &str, Max: f32, Width: impl Fn(Range<usize>) -> f32) -> Vec<Range<usize>> {

	let mut Rows = Vec::new();
	let Trim = |R: Range<usize>| R.start..R.start + text[R].trim_end().len();
	let mut LineStart = 0;
	for Line in text.split('\n') {
		let LineEnd = LineStart + Line.len();
		let mut PrevSpace = false;
		let Ends = Line.char_indices().filter_map(|(K, C)| {
			let Space = C.is_whitespace();
			let Boundary = PrevSpace && !Space;
			PrevSpace = Space;
			Boundary.then_some(LineStart + K)
		});
		let (mut RowStart, mut Used) = (LineStart, 0.0f32);
		let mut Start = LineStart;
		for End in Ends.chain(std::iter::once(LineEnd)) {
			let Word = Start..End;
			Start = End;
			let Bare = Trim(Word.clone());
			let BareW = Width(Bare.clone());
			if Used > 0.0 && Used + BareW > Max {
				Rows.push(Trim(RowStart..Word.start));
				(RowStart, Used) = (Word.start, 0.0);
			}
			if Used == 0.0 && BareW > Max {
				let Ends: Vec<usize> = text[Bare.clone()]
					.grapheme_indices(true)
					.map(|(K, G)| Bare.start + K + G.len())
					.collect();
				let mut PieceStart = Word.start;
				let mut I = 0;
				let mut Hint = 0;
				let mut TailW = None;
				while I + 1 < Ends.len() {
					match fit_graphemes(&Ends[I..], PieceStart, Max, Hint, &Width) {
						Ok(Take) => {
							let Cut = Ends[I + Take - 1];
							Rows.push(PieceStart..Cut);
							PieceStart = Cut;
							I += Take;
							Hint = Take;
						}
						Err(W) => {
							TailW = Some(W);
							break;
						}
					}
				}
				RowStart = PieceStart;
				Used = match TailW {
					Some(W) if Word == Bare => W,
					_ => Width(PieceStart..Word.end),
				}.max(f32::MIN_POSITIVE);
				continue;
			}
			Used += (if Word == Bare { BareW } else { Width(Word) }).max(f32::MIN_POSITIVE);
		}
		Rows.push(Trim(RowStart..LineEnd));
		LineStart = LineEnd + 1;
	}
	Rows

}

fn runs(Rich: &Rich, range: Range<usize>, Base: &TextRun, Colors: Colors, Embed: bool, Mono: impl Fn() -> SharedString) -> Vec<TextRun> {

	let mut Out: Vec<TextRun> = Vec::new();
	for (R, M) in Rich.spans_in(&range) {
		let (Start, End) = (R.start.max(range.start), R.end.min(range.end));
		if Start >= End {
			continue;
		}
		let mut Font = Base.font.clone();
		if M.code { Font.family = Mono(); }
		if M.bold {
			Font.weight = document::STRONG;
		}
		if M.italic {
			Font.style = FontStyle::Italic;
		}
		Out.push(TextRun {
			len: End - Start,
			font: Font,
			color: if M.link.is_some() { Colors.link } else { Base.color },
			background_color: None,
			underline: None,
			strikethrough: None,
		});
	}
	if Out.is_empty() {
		Out.push(TextRun { len: 0, ..Base.clone() });
	}
	if Embed {
		Out[0].len += RLE.len();
		if let Some(Last) = Out.last_mut() {
			Last.len += PDF.len();
		}
	}
	Out

}

thread_local! {
	static PRESSED: Cell<Option<(usize, usize, MouseButton, Point<Pixels>)>> = const { Cell::new(None) };
}

fn char_rtl(C: char) -> Option<bool> {
	match bidi_class(C) {
		BidiClass::R | BidiClass::AL => Some(true),
		BidiClass::L | BidiClass::EN | BidiClass::AN => Some(false),
		_ => None,
	}
}

fn row_caret(Glyphs: &[(usize, f32)], Width: f32, X: f32, Rtl: bool, Start: usize, End: usize, Dir: impl Fn(usize) -> Option<bool>) -> usize {

	let (LeftEnd, RightEnd) = if Rtl { (End, Start) } else { (Start, End) };
	let Some(First) = Glyphs.first() else { return LeftEnd };
	if X < First.1 {
		return LeftEnd;
	}
	if X >= Width {
		return RightEnd;
	}
	let K = Glyphs.partition_point(|G| G.1 <= X).saturating_sub(1);
	let (Index, Left) = Glyphs[K];
	let Right = Glyphs.get(K + 1).map_or(Width, |G| G.1);
	let After = Glyphs.iter().map(|G| G.0).filter(|&I| I > Index).min().unwrap_or(End);
	let GlyphRtl = Dir(Index).unwrap_or_else(|| match (K.checked_sub(1).map(|J| Glyphs[J].0), Glyphs.get(K + 1).map(|G| G.0)) {
		(_, Some(Next)) if Next != Index => Next < Index,
		(Some(Prev), _) if Prev != Index => Prev > Index,
		_ => Rtl,
	});
	let InRightHalf = X >= (Left + Right) / 2.;
	(if GlyphRtl == InRightHalf { Index } else { After }).clamp(Start, End)

}

fn caret(Rich: &Rich, Laid: &Laid, Bounds: Bounds<Pixels>, Pos: Point<Pixels>) -> usize {

	if Laid.rows.is_empty() || Laid.line_height <= px(0.) || Pos.y < Bounds.top() {
		return 0;
	}
	let Some(Row) = Laid.rows.get(((Pos.y - Bounds.top()) / Laid.line_height).floor() as usize) else { return Rich.text.len() };
	let X = f32::from(Pos.x - Laid.left(Bounds, Row));
	let (Start, End) = (Row.shift, Row.shift + Row.range.len());
	let Dir = |I: usize| {
		let At = (Row.range.start + I).checked_sub(Row.shift)?;
		Rich.text.get(At..)?.chars().next().and_then(char_rtl)
	};
	let I = row_caret(Row.glyphs(), f32::from(Row.line.width()), X, Row.shift > 0, Start, End, Dir);
	Row.range.start + I - Row.shift

}

fn unit_at(text: &str, At: usize, Clicks: usize) -> Range<usize> {

	if Clicks >= 3 {
		return 0..text.len();
	}
	text.split_word_bound_indices()
		.map(|(I, W)| I..I + W.len())
		.find(|R| R.contains(&At))
		.or_else(|| text.split_word_bound_indices().last().map(|(I, W)| I..I + W.len()))
		.unwrap_or(0..0)

}

struct Row {
	range: Range<usize>,
	line: ShapedLine,
	shift: usize,
	edges: OnceCell<Vec<(usize, f32)>>,
	marks: OnceCell<Vec<(Marks, Range<f32>)>>,
}

impl Row {
	fn glyphs(&self) -> &[(usize, f32)] {
		self.edges.get_or_init(|| {
			let mut G: Vec<_> = self.line.runs.iter().flat_map(|R| &R.glyphs).map(|G| (G.index, f32::from(G.position.x))).collect();
			if !G.is_sorted_by(|A, B| A.1 <= B.1) { G.sort_by(|A, B| A.1.total_cmp(&B.1)); }
			G
		})
	}

	fn marked(&self, Rich: &Rich) -> &[(Marks, Range<f32>)] {
		self.marks.get_or_init(|| {
			let mut Pieces = Vec::new();
			for (R, M) in Rich.spans_in(&self.range) {
				if !M.code && !M.strike && M.link.is_none() { continue; }
				let (A, B) = (R.start.max(self.range.start), R.end.min(self.range.end));
				if A < B {
					let Shaped = A - self.range.start + self.shift..B - self.range.start + self.shift;
					visit_pieces(self.glyphs(), f32::from(self.line.width()), Shaped, |X| Pieces.push((*M, X)));
				}
			}
			Pieces
		})
	}
}

fn visit_pieces(Glyphs: &[(usize, f32)], RowWidth: f32, range: Range<usize>, mut Emit: impl FnMut(Range<f32>)) {

	let mut Left = None;
	for &(Index, X) in Glyphs {
		if range.contains(&Index) {
			Left.get_or_insert(X);
		} else if let Some(Start) = Left.take() {
			Emit(Start..X);
		}
	}
	if let Some(Start) = Left { Emit(Start..RowWidth); }

}

#[cfg(test)]
fn pieces_x(Glyphs: &[(usize, f32)], RowWidth: f32, range: Range<usize>) -> Vec<Range<f32>> {

	let mut Pieces = Vec::new();
	visit_pieces(Glyphs, RowWidth, range, |X| Pieces.push(X));
	Pieces

}

#[derive(Default)]
struct Laid {
	width: Option<Pixels>,
	rows: Vec<Row>,
	line_height: Pixels,
	align: TextAlign,
}

struct Paragraph {
	rich: Arc<Rich>,
	colors: Colors,
	base: TextRun,
	size: Pixels,
	height: Pixels,
	direction: (bool, TextAlign),
	separator: &'static str,
	bounds: Cell<Bounds<Pixels>>,
	laid: RefCell<Laid>,
}

struct MeasureKey(Rc<Paragraph>, bool);

impl PartialEq for MeasureKey {
	fn eq(&self, Other: &Self) -> bool {
		self.1 == Other.1 && Rc::ptr_eq(&self.0, &Other.0)
	}
}

impl Paragraph {
	fn matches(
		&self,
		Rich: &Arc<Rich>,
		Base: &TextRun,
		Colors: Colors,
		Size: Pixels,
		Height: Pixels,
		Direction: (bool, TextAlign),
		Separator: &'static str,
	) -> bool {
		(Arc::ptr_eq(&self.rich, Rich) || *self.rich == **Rich)
			&& self.base == *Base
			&& self.colors == Colors
			&& self.size == Size
			&& self.height == Height
			&& self.direction == Direction
			&& self.separator == Separator
	}

	fn measure(&self, Width: Option<Pixels>, Window: &Window, Cx: &App) {
		if self.laid.borrow().as_ref_if(Width).is_none() {
			*self.laid.borrow_mut() = lay_out(&self.rich, &self.base, self.colors, self.size, self.height, Width, self.direction, Window, Cx);
		}
	}
}

impl TextBlock for Paragraph {
	fn text(&self) -> &str { &self.rich.text }
	fn separator(&self) -> &'static str { self.separator }

	fn contains(&self, Pos: Point<Pixels>) -> bool {

		let Bounds = self.bounds.get();
		let Laid = self.laid.borrow();
		if !Bounds.contains(&Pos) || Laid.line_height <= px(0.) { return false; }
		let Some(Row) = Laid.rows.get(((Pos.y - Bounds.top()) / Laid.line_height).floor() as usize) else { return false };
		let X = Pos.x - Laid.left(Bounds, Row);
		X >= px(0.) && X < Row.line.width()

	}

	fn caret(&self, Pos: Point<Pixels>) -> usize {
		caret(&self.rich, &self.laid.borrow(), self.bounds.get(), Pos)
	}

	fn unit(&self, At: usize, Clicks: usize) -> Range<usize> { unit_at(self.text(), At, Clicks) }
}

struct RichText {
	rich: Arc<Rich>,
	colors: Colors,
	hitbox: Option<Hitbox>,
	open: Option<OpenLink>,
	scroll: Option<ScrollHandle>,
	inline: bool,
	separator: &'static str,
	align: TextAlign,
	embed: bool,
}

impl RichText {
	fn new(Rich: Arc<Rich>, Colors: Colors) -> Self {
		Self { embed: Rich.is_rtl(), rich: Rich, colors: Colors, hitbox: None, open: None, scroll: None, inline: false, separator: "\n", align: TextAlign::Right }
	}

	fn right(mut self, Right: bool) -> Self {

		self.align = alignment(Right);
		self

	}

	fn embed(mut self, Embed: bool) -> Self {

		self.embed = Embed;
		self

	}
}

fn lay_out(Rich: &Rich, Base: &TextRun, Colors: Colors, FontSize: Pixels, LineHeight: Pixels, Width: Option<Pixels>, (Embed, Align): (bool, TextAlign), Window: &Window, Cx: &App) -> Laid {

	let TextSystem = Window.text_system().clone();
	let Shape = |range: Range<usize>, Embed: bool| {
		let Piece = if Embed { format!("{RLE}{}{PDF}", &Rich.text[range.clone()]) } else { Rich.text[range.clone()].to_string() };
		TextSystem.shape_line(Piece.into(), FontSize, &runs(Rich, range, Base, Colors, Embed, || crate::theme::mono_font(Cx)), None)
	};
	let mut Rows = Vec::new();
	let Max = Width.map_or(f32::MAX, f32::from);
	let Shift = if Embed { RLE.len() } else { 0 };
	let Row = |range, Line| Row { line: Line, range, shift: Shift, edges: OnceCell::new(), marks: OnceCell::new() };
	let mut Start = 0;
	for text in Rich.text.split('\n') {
		let End = Start + text.len();
		let Line = Shape(Start..End, Embed);
		if f32::from(Line.width()) <= Max {
			Rows.push(Row(Start..End, Line));
		} else if !Embed && (text.is_ascii() || !crate::input::has_rtl(text))
			&& Line.runs.iter().flat_map(|R| &R.glyphs).map(|G| G.index).is_sorted() {
			let Ranges = cut_rows(text, Max, |R| f32::from(Line.x_for_index(R.end) - Line.x_for_index(R.start)));
			let mut Cursor = Line.cursor();
			let mut Last = 0;
			for R in Ranges {
				if Last < R.start { Cursor.take_until(R.start); }
				Rows.push(Row(Start + R.start..Start + R.end, Cursor.take_until(R.end)));
				Last = R.end;
			}
		} else {
			let Ranges = cut_rows(text, Max, |R| f32::from(Shape(Start + R.start..Start + R.end, false).width()));
			for R in Ranges {
				let range = Start + R.start..Start + R.end;
				Rows.push(Row(range.clone(), Shape(range, Embed)));
			}
		}
		Start = End + 1;
	}
	Laid { width: Width, rows: Rows, line_height: LineHeight, align: Align }

}

fn link_at(Rich: &Rich, Laid: &Laid, Bounds: Bounds<Pixels>, Pos: Point<Pixels>) -> Option<usize> {

	if !Bounds.contains(&Pos) || Laid.line_height <= px(0.) {
		return None;
	}
	let Row = Laid.rows.get(((Pos.y - Bounds.top()) / Laid.line_height).floor() as usize)?;
	let Left = Laid.left(Bounds, Row);
	let X = Pos.x - Left;
	if X < px(0.) || X > Row.line.width() {
		return None;
	}
	let Edges = Row.glyphs();
	let I = Edges.partition_point(|G| G.1 <= f32::from(X)).checked_sub(1)?;
	let At = (Row.range.start + Edges[I].0).checked_sub(Row.shift)?;
	let Span = Rich.spans.partition_point(|(R, _)| R.end <= At);
	Rich.spans.get(Span).filter(|(R, _)| R.contains(&At)).and_then(|(_, M)| M.link)

}

impl Element for RichText {
	type RequestLayoutState = Rc<Paragraph>;
	type PrepaintState = Registration;

	fn id(&self) -> Option<ElementId> {
		Some(("fw-paragraph", self.rich.at).into())
	}

	fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
		None
	}

	fn a11y_role(&self) -> Option<Role> { Some(Role::Document) }

	fn a11y_synthetic_children(&mut self, Registration: &mut Registration, Builder: &mut A11ySubtreeBuilder) {
		Registration.accessible(Builder);
	}

	fn request_layout(&mut self, Id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Window: &mut Window, _: &mut App) -> (LayoutId, Rc<Paragraph>) {

		let Style = Window.text_style();
		let SizePx = Style.font_size.to_pixels(Window.rem_size());
		let Height = Window.pixel_snap(Style.line_height.to_pixels(SizePx.into(), Window.rem_size()));
		let Base = Style.to_run(0);
		let Direction = (self.embed, self.align);
		let Paragraph = Window.with_element_state_mut(Id.unwrap(), |Slot: &mut Option<Rc<Paragraph>>, _| {
			if let Some(P) = Slot && P.matches(&self.rich, &Base, self.colors, SizePx, Height, Direction, self.separator) {
				return P.clone();
			}
			Slot.insert(Rc::new(Paragraph {
				rich: self.rich.clone(), colors: self.colors, base: Base, size: SizePx, height: Height, direction: Direction, separator: self.separator,
				bounds: Cell::default(), laid: RefCell::default(),
			})).clone()
		});
		let P = Paragraph.clone();
		let mut LayoutStyle = Style::default();
		let Inline = self.inline;
		if !Inline { LayoutStyle.size.width = relative(1.).into(); }
		let Key = MeasureKey(Paragraph.clone(), Inline);
		let Id = Window.request_keyed_measured_layout(LayoutStyle, Key, move |Known, Available, Window, Cx| {
			let Width = Known.width.or(match Available.width {
				AvailableSpace::Definite(W) => Some(W),
				_ => None,
			});
			P.measure(Width, Window, Cx);
			let L = P.laid.borrow();
			size(if Inline && Known.width.is_none() { L.widest() } else { Width.unwrap_or_else(|| L.widest()) }, Height * L.rows.len().max(1) as f32)
		});
		(Id, Paragraph)

	}

	fn prepaint(&mut self, Id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Bounds: Bounds<Pixels>, Paragraph: &mut Rc<Paragraph>, Window: &mut Window, Cx: &mut App) -> Registration {

		Paragraph.measure(Some(Bounds.size.width), Window, Cx);
		Paragraph.bounds.set(Bounds);
		let Hitbox = Window.insert_hitbox(Bounds, HitboxBehavior::Normal);
		self.hitbox = Some(Hitbox.clone());
		Selection::for_window(Window, Cx).register_block(Id.unwrap(), Hitbox, Paragraph.clone())

	}

	fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Bounds: Bounds<Pixels>, Paragraph: &mut Rc<Paragraph>, Registration: &mut Registration, Window: &mut Window, Cx: &mut App) {

		let Clip = Window.content_mask().bounds;
		if !Bounds.intersects(&Clip) {
			return;
		}
		let Selected = Registration.range();
		let Selection = Cx.global::<crate::Theme>().selection();
		let Laid = Paragraph.laid.borrow();
		let Lh = Laid.line_height;
		if Lh <= px(0.) { return; }
		let First = ((Clip.top() - Bounds.top()).max(px(0.)) / Lh).floor() as usize;
		for (I, Row) in Laid.rows.iter().enumerate().skip(First) {
			let Origin = point(Bounds.left(), Bounds.top() + Lh * I as f32);
			if Origin.y >= Clip.bottom() { break; }
			if Origin.y + Lh <= Clip.top() { continue; }
			let Left = Laid.left(Bounds, Row);
			let Marked = Row.marked(&self.rich);
			for (_, X) in Marked.iter().filter(|(M, _)| M.code) {
				let Pad = tokens::BORDER * 2.;
				let B = Bounds::new(point(Left + px(X.start) - Pad, Origin.y + Lh * 0.08), size(px(X.end - X.start) + Pad * 2., Lh * 0.84));
				Window.paint_quad(fill(B, self.colors.code_bg).corner_radii(radius::SMALL / 2.));
			}
			if let Some(Sel) = &Selected {
				let (Start, End) = (Sel.start.max(Row.range.start), Sel.end.min(Row.range.end));
				if Start < End {
					let Shaped = Start - Row.range.start + Row.shift..End - Row.range.start + Row.shift;
					visit_pieces(Row.glyphs(), f32::from(Row.line.width()), Shaped, |X| {
						Window.paint_quad(fill(Bounds::new(point(Left + px(X.start), Origin.y), size(px(X.end - X.start), Lh)), Selection));
					});
				}
			}
			let Align = Laid.align;
			let _ = Row.line.paint(Origin, Lh, Align, Some(Bounds.size.width), Window, Cx);
			let (Ascent, Descent) = (Row.line.ascent, Row.line.descent);
			for (M, X) in Marked {
				let At = |Y: Pixels| point(Left + px(X.start), Origin.y + Y);
				let W = px(X.end - X.start);
				if M.link.is_some() {
					let Style = UnderlineStyle { thickness: tokens::BORDER, color: Some(self.colors.link), wavy: false };
					Window.paint_underline(At(underline_y_offset(Lh, Ascent, Descent)), W, &Style);
				}
				if M.strike {
					let Baseline = (Lh - Ascent - Descent) / 2. + Ascent;
					Window.paint_strikethrough(At(Baseline - Ascent * 0.3), W, &StrikethroughStyle { thickness: tokens::BORDER, color: Some(self.colors.text) });
				}
			}
		}
		drop(Laid);
		let Some(Hitbox) = self.hitbox.clone() else { return };
		if Hitbox.is_hovered(Window) && Paragraph.contains(Window.mouse_position()) {
			Window.set_cursor_style(CursorStyle::IBeam, &Hitbox);
		}
		if self.rich.links.is_empty() {
			return;
		}
		let Some(Open) = self.open else { return };
		let Key = Arc::as_ptr(&Paragraph.rich) as usize;
		if Hitbox.is_hovered(Window) && link_at(&self.rich, &Paragraph.laid.borrow(), Bounds, Window.mouse_position()).is_some() {
			Window.set_cursor_style(CursorStyle::PointingHand, &Hitbox);
		}
		Window.on_mouse_event({
			let (Rich, Paragraph, Hitbox) = (self.rich.clone(), Paragraph.clone(), Hitbox.clone());
			move |Ev: &MouseDownEvent, Phase, Window, _| {
				if Phase == DispatchPhase::Bubble && matches!(Ev.button, MouseButton::Left | MouseButton::Middle) && Hitbox.is_hovered(Window) {
					let link = link_at(&Rich, &Paragraph.laid.borrow(), Bounds, Ev.position);
					PRESSED.set(link.filter(|_| Ev.click_count == 1 && !Ev.modifiers.shift).map(|K| (Key, K, Ev.button, Ev.position)));
				}
			}
		});
		Window.on_mouse_event({
			let (Rich, Paragraph, Scroll) = (self.rich.clone(), Paragraph.clone(), self.scroll.clone());
			move |Ev: &MouseUpEvent, Phase, Window, Cx| {
				if Phase != DispatchPhase::Bubble || !matches!(Ev.button, MouseButton::Left | MouseButton::Middle) || !Hitbox.is_hovered(Window) {
					return;
				}
				let K = link_at(&Rich, &Paragraph.laid.borrow(), Bounds, Ev.position);
				if let Some((Owner, link, Button, Down)) = PRESSED.take()
					&& Button == Ev.button && Owner == Key && K == Some(link) && !tokens::selection::dragged(Ev.position - Down) {
					Cx.stop_propagation();
					match &Rich.links[link] {
						Link::Url(Url) => Open(Url, Window, Cx),
						Link::Paragraph(At) => {
							let Id = ("fw-paragraph", *At).into();
							if let Some(Scroll) = &Scroll
								&& let Some(Bounds) = Selection::for_window(Window, Cx).block_bounds(&Id) {
								let Offset = Scroll.offset();
								let Y = Offset.y + Scroll.bounds().top() - Bounds.top();
								Scroll.set_offset(point(Offset.x, Y.clamp(-Scroll.max_offset().y, px(0.))));
								Window.refresh();
							}
						}
					}
				}
			}
		});

	}
}

impl Laid {
	fn as_ref_if(&self, Width: Option<Pixels>) -> Option<&Self> {
		(!self.rows.is_empty() && self.width == Width).then_some(self)
	}

	fn left(&self, Bounds: Bounds<Pixels>, Row: &Row) -> Pixels {
		match self.align {
			TextAlign::Left => Bounds.left(),
			TextAlign::Center => Bounds.left() + (Bounds.size.width - Row.line.width()) / 2.,
			TextAlign::Right => Bounds.right() - Row.line.width(),
		}
	}

	fn widest(&self) -> Pixels {
		self.rows.iter().map(|R| R.line.width()).fold(px(0.), Pixels::max)
	}
}

#[cfg(test)]
mod tests {
	use super::{Block, Colors, Flow, Link, Markdown, Marks, PDF, Piece, PictureSource, RLE, Rich, column_alignment, cut_rows, md, pieces_x, row_caret, runs, unit_at};
	use gpui::{FontWeight, Hsla, TextAlign, TextRun, font};
	use std::ops::Range;

	fn parse(text: &str) -> Markdown {
		Markdown::parse(text, |_, _, _| unreachable!())
	}

	#[test]
	fn parsing_runs_on_the_reader_and_clones_share_the_result() {

		fn send<T: Send + Sync>() {}
		send::<Markdown>();
		let Doc = parse("# כותרת\n\n123 مرحبا\n\nHello שלום\n\n## Next");
		let [Block::Heading { level: 1, first: true, text }, Block::Para(Ar), Block::Para(En),
			Block::Heading { first: false, .. }] = Doc.blocks.as_ref() else { panic!("missing headings") };
		assert_eq!(text.direction(), Some(true));
		assert_eq!(Ar.direction(), Some(true));
		assert_eq!(En.direction(), Some(false));
		assert!(std::sync::Arc::ptr_eq(&Doc.blocks, &Doc.clone().blocks));

	}

	#[test]
	fn marks_links_and_breaks_become_spans_in_source_order() {

		let Doc = parse("ראו\nאת **חזק** ו[קישור][ref]  \nסוף  \n\n[ref]: https://e.com");
		let [Block::Para(Flow::Text(R))] = Doc.blocks.as_ref() else { panic!("missing paragraph") };
		assert_eq!(R.text, "ראו את חזק וקישור\nסוף");
		let Piece = |M: fn(&Marks) -> bool| R.spans.iter().filter(|(_, K)| M(K)).map(|(X, _)| &R.text[X.clone()]).collect::<Vec<_>>();
		assert_eq!(Piece(|M| M.bold), ["חזק"]);
		assert_eq!(Piece(|M| M.link == Some(0)), ["קישור"]);
		assert_eq!(R.links, [Link::Url("https://e.com".into())]);
		assert_eq!(R.spans.first().unwrap().0.start, 0);
		assert_eq!(R.spans.last().unwrap().0.end, R.text.len());
		assert!(R.spans.windows(2).all(|w| w[0].0.end == w[1].0.start));

	}

	#[test]
	fn a_link_after_an_image_does_not_inherit_an_earlier_url() {

		let Doc = parse("[one](first) [two ![logo](image) **more**](second) [three](third)");
		let [Block::Para(Flow::Mixed(Parts))] = Doc.blocks.as_ref() else { panic!("missing picture") };
		let Piece::Text(Tail) = &Parts[2] else { panic!("missing tail") };
		assert_eq!(Tail.links, [Link::Url("second".into()), Link::Url("third".into())]);
		assert!(Tail.spans.iter().any(|(_, m)| m.bold && m.link == Some(0)));
		assert_eq!(Tail.spans.last().unwrap().1.link, Some(1));

	}

	#[test]
	fn footnote_jumps_and_returns_never_go_to_the_shell() {

		let Doc = parse("first[^a]\n\nsecond[^a]\n\n[^a]: note");
		let [Block::Para(Flow::Text(First)), Block::Para(Flow::Text(Second)), Block::Rule,
			Block::Para(Flow::Text(Label)), Block::Para(_)] = Doc.blocks.as_ref() else { panic!("missing note") };
		assert_eq!(First.links, [Link::Paragraph(Label.at)]);
		assert_eq!(Label.links, [Link::Paragraph(First.at), Link::Paragraph(Second.at)]);
		assert!(Doc.footnotes);

	}

	#[test]
	fn lists_keep_their_direction_numbering_and_nested_blocks() {

		let Doc = parse("3. פריט\n   1. תת\n4. English\n\n- [x] Done\n- [ ] Later\n\n> Quote\n\n---");
		let [Block::List { rtl: true, items: Items }, Block::List { items: Tasks, .. }, Block::Quote(Quote), Block::Rule] =
			Doc.blocks.as_ref() else { panic!("missing list or quote") };
		assert_eq!(Items[1].marker.as_str(), format!("{RLE}4.{PDF}"));
		let Block::List { items: Sub, .. } = &Items[0].blocks[1] else { panic!("missing nested list") };
		assert_eq!(Sub[0].marker.as_str(), format!("{RLE}A.{PDF}"));
		assert_eq!(Tasks[0].marker.as_str(), "☑");
		assert_eq!(Tasks[1].marker.as_str(), "☐");
		assert!(matches!(&Quote[..], [Block::Para(_)]));

	}

	#[test]
	fn table_widths_and_alignment_are_resolved_before_drawing() {

		let Doc = parse("|רכיב|דגם|\n|---|:---:|\n|CPU|Intel|\n\n~~~text\na\tb\nשלום\n~~~");
		let [Block::Table(Table), Block::Code { text, lang: Lang }] = Doc.blocks.as_ref() else { panic!("missing table or code") };
		assert!(Table.rtl);
		assert_eq!(Table.weights, [8., 9.]);
		assert_eq!(column_alignment(Table.align.first(), Table.rtl), TextAlign::Right);
		assert_eq!(column_alignment(Table.align.get(1), Table.rtl), TextAlign::Center);
		assert_eq!(Lang.as_ref().unwrap().as_str(), "text");
		assert_eq!(text.literal(), "a    b\nשלום");

	}

	#[test]
	fn pictures_and_surrounding_links_have_distinct_selection_ids() {

		let Doc = parse("[before ![logo][pic] after](file:///x)\n\n[pic]: data:image/png;base64,iVBORw0KGgo=");
		let [Block::Para(Flow::Mixed(Parts))] = Doc.blocks.as_ref() else { panic!("missing image") };
		let [Piece::Text(Left), Piece::Image(Pic), Piece::Text(Right)] = &Parts[..] else { panic!("lost text") };
		assert!(Left.at < Pic.at && Pic.at < Right.at);
		assert_eq!(Pic.alt.as_str(), "logo");
		assert!(matches!(&Pic.source, PictureSource::Embedded(_)));
		assert_eq!(Pic.link.as_ref().unwrap().as_str(), "file:///x");
		for R in [Left, Right] {
			assert_eq!(R.links[R.spans[0].1.link.unwrap()], Link::Url("file:///x".into()));
		}
		for Url in ["file:///x", "c.png", "data:text/plain,hi", "data:image/png;base64,!"] {
			assert!(matches!(PictureSource::new(Url), PictureSource::Uri(_)));
		}

	}

	fn letters(text: &str) -> impl Fn(Range<usize>) -> f32 + '_ {
		move |R| text[R].chars().count() as f32
	}

	#[test]
	fn rows_are_cut_in_reading_order_between_words() {

		let T = "שלום עולם ומה שלומך";
		let Rows = cut_rows(T, 10.0, letters(T));
		assert_eq!(Rows.iter().map(|r| &T[r.clone()]).collect::<Vec<_>>(), ["שלום עולם", "ומה שלומך"]);
		assert_eq!(cut_rows(T, 100.0, letters(T)), vec![0..T.len()]);
		let T2 = "אב גד\nהו";
		assert_eq!(cut_rows(T2, 100.0, letters(T2)).iter().map(|r| &T2[r.clone()]).collect::<Vec<_>>(), ["אב גד", "הו"]);
		assert_eq!(cut_rows("", 10.0, letters("")), vec![0..0]);

	}

	#[test]
	fn a_word_wider_than_the_row_is_cut_between_letters() {

		let T = "קישור https://example.com/a/b סוף";
		let Rows = cut_rows(T, 8.0, letters(T));
		let Got: Vec<&str> = Rows.iter().map(|R| &T[R.clone()]).collect();
		assert_eq!(Got, ["קישור", "https://", "example.", "com/a/b", "סוף"]);
		assert!(Rows.iter().all(|R| T.is_char_boundary(R.start) && T.is_char_boundary(R.end)));
		assert_eq!(Got.concat().replace(' ', ""), T.replace(' ', ""));

	}

	#[test]
	fn even_a_zero_width_cell_breaks_only_at_whole_graphemes() {

		let S = "a\u{301}🇹🇷b";
		let Rows = cut_rows(S, 0., letters(S));
		assert_eq!(Rows.iter().map(|r| &S[r.clone()]).collect::<Vec<_>>(), ["a\u{301}", "🇹🇷", "b"]);

	}

	#[test]
	fn runs_cover_a_row_and_its_direction_marks() {

		let R = Rich {
			text: "אב גד הו".into(),
			spans: vec![(0..5, Marks::default()), (5..9, Marks { bold: true, ..Default::default() }),
				(9..14, Marks { code: true, ..Default::default() })],
			..Rich::default()
		};
		assert_eq!(R.spans_in(&(5..9)).len(), 1);
		assert!(R.spans_in(&(14..14)).is_empty());
		let Base = TextRun { len: 0, font: font("x"), color: Hsla::default(), background_color: None, underline: None, strikethrough: None };
		let C = Colors { text: Hsla::default(), link: Hsla::default(), muted: Hsla::default(), code_bg: Hsla::default() };
		let Row = 2..R.text.len();
		let Got = runs(&R, Row.clone(), &Base, C, true, || "mono".into());
		assert_eq!(Got[2].font.family.as_str(), "mono");
		assert_eq!(Got.iter().map(|x| x.len).sum::<usize>(), RLE.len() + Row.len() + PDF.len());
		assert_eq!(Got.iter().map(|x| x.font.weight).collect::<Vec<_>>(), [FontWeight::default(), FontWeight::BOLD, FontWeight::default()]);
		assert_eq!(runs(&R, Row.clone(), &Base, C, false, || "mono".into()).iter().map(|x| x.len).sum::<usize>(), Row.len());

	}

	#[test]
	fn a_marked_piece_is_found_where_it_stands_in_a_right_to_left_row() {

		let Glyphs = [(10, 0.0), (8, 10.0), (7, 20.0), (5, 25.0), (3, 35.0)];
		let (W, Rle) = (45.0, RLE.len());
		assert_eq!(pieces_x(&Glyphs, W, Rle + 5..Rle + 9), vec![0.0..20.0]);
		assert_eq!(pieces_x(&Glyphs, W, Rle..Rle + 2), vec![35.0..45.0]);
		assert!(pieces_x(&Glyphs, W, 100..120).is_empty());
		let Mixed = [(0, 0.0), (5, 10.0), (1, 20.0)];
		assert_eq!(pieces_x(&Mixed, 30.0, 0..2), vec![0.0..10.0, 20.0..30.0]);

	}

	#[test]
	fn a_point_in_a_right_to_left_row_finds_the_gap_between_letters_it_is_nearest() {

		let G = [(4, 0.0), (2, 10.0), (0, 20.0)];
		let Rtl = |_: usize| Some(true);
		assert_eq!(row_caret(&G, 30., 25., true, 0, 6, Rtl), 0, "the right half of the first letter is before it");
		assert_eq!(row_caret(&G, 30., 22., true, 0, 6, Rtl), 2, "its left half after it");
		assert_eq!(row_caret(&G, 30., 3., true, 0, 6, Rtl), 6);
		assert_eq!(row_caret(&G, 30., -5., true, 0, 6, Rtl), 6, "left of the letters is the row's end");
		assert_eq!(row_caret(&G, 30., 35., true, 0, 6, Rtl), 0, "right of them its start");
		let G = [(0, 0.0), (1, 10.0)];
		let Ltr = |_: usize| Some(false);
		assert_eq!(row_caret(&G, 20., 4., false, 0, 2, Ltr), 0);
		assert_eq!(row_caret(&G, 20., 6., false, 0, 2, Ltr), 1);
		assert_eq!(row_caret(&G, 20., 25., false, 0, 2, Ltr), 2);

	}

	#[test]
	fn a_double_click_takes_the_word_and_a_triple_click_the_paragraph() {

		let text = "שלום עולם.";
		assert_eq!(&text[unit_at(text, 2, 2)], "שלום");
		assert_eq!(&text[unit_at(text, 9, 2)], "עולם");
		assert_eq!(unit_at(text, 2, 3), 0..text.len());

	}

	#[test]
	fn overflowing_words_wrap_identically_to_a_linear_scan_with_logarithmic_probes() {

		use std::cell::Cell;
		use unicode_segmentation::UnicodeSegmentation;

		fn linear_cut_rows(text: &str, Max: f32, Width: impl Fn(Range<usize>) -> f32) -> Vec<Range<usize>> {

			let mut Rows = Vec::new();
			let Trim = |R: Range<usize>| R.start..R.start + text[R].trim_end().len();
			let mut LineStart = 0;
			for Line in text.split('\n') {
				let LineEnd = LineStart + Line.len();
				let mut PrevSpace = false;
				let Ends = Line.char_indices().filter_map(|(K, C)| {
					let Space = C.is_whitespace();
					let Boundary = PrevSpace && !Space;
					PrevSpace = Space;
					Boundary.then_some(LineStart + K)
				});
				let (mut RowStart, mut Used) = (LineStart, 0.0f32);
				let mut Start = LineStart;
				for End in Ends.chain(std::iter::once(LineEnd)) {
					let Word = Start..End;
					Start = End;
					let Bare = Trim(Word.clone());
					let BareW = Width(Bare.clone());
					if Used > 0.0 && Used + BareW > Max {
						Rows.push(Trim(RowStart..Word.start));
						(RowStart, Used) = (Word.start, 0.0);
					}
					if Used == 0.0 && BareW > Max {
						let mut PieceStart = Word.start;
						let mut LastFit = PieceStart;
						for (K, G) in text[Bare.clone()].grapheme_indices(true) {
							let End = Bare.start + K + G.len();
							if Width(PieceStart..End) > Max && LastFit > PieceStart {
								Rows.push(PieceStart..LastFit);
								PieceStart = LastFit;
							}
							LastFit = End;
						}
						RowStart = PieceStart;
						Used = Width(PieceStart..Word.end).max(f32::MIN_POSITIVE);
						continue;
					}
					Used += (if Word == Bare { BareW } else { Width(Word) }).max(f32::MIN_POSITIVE);
				}
				Rows.push(Trim(RowStart..LineEnd));
				LineStart = LineEnd + 1;
			}
			Rows

		}

		let Prop = |S: &str, R: Range<usize>| -> f32 {
			S[R].chars().map(|C| match C {
				'.' | '/' | ':' | '?' | '&' | '=' | '-' | 'i' | 'l' => 0.65,
				C if C.is_ascii() => 1.0,
				_ => 1.15,
			}).sum()
		};

		let Url200 = format!(
			"انظر الرابط التالي https://example.com/archive/2026/12/24/{} نهاية الفقرة",
			"segment-abcdef0123456789/".repeat(7)
		);
		let Tok1000 = format!("البيانات {} انتهى", "abcdefghij0123456789".repeat(50));
		let Cases = [
			"",
			"short ascii line",
			"שלום עולם ומה שלומך",
			"مَرْحَبًا بِكُمْ a\u{301}🇹🇷b\nسطر ثاني https://example.com/a/b/c/d/e/f",
			Url200.as_str(),
			Tok1000.as_str(),
		];
		for text in Cases {
			for Max in [0.0f32, 1.0, 3.0, 8.0, 17.5, 50.0, 500.0] {
				let Got = cut_rows(text, Max, |R| Prop(text, R));
				let Want = linear_cut_rows(text, Max, |R| Prop(text, R));
				assert_eq!(Got, Want, "wrap mismatch at max={Max} for {text:?}");
				assert!(Got.iter().all(|R| text.is_char_boundary(R.start) && text.is_char_boundary(R.end)));
			}
		}

		let Calls = Cell::new(0usize);
		let _ = cut_rows(&Url200, 50.0, |R| { Calls.set(Calls.get() + 1); Prop(&Url200, R) });
		assert!(Calls.get() <= 50, "expected <=50 probes for 200-char URL, got {}", Calls.get());

		Calls.set(0);
		let _ = cut_rows(&Tok1000, 50.0, |R| { Calls.set(Calls.get() + 1); Prop(&Tok1000, R) });
		assert!(Calls.get() <= 120, "expected <=120 probes for 1000-char token, got {}", Calls.get());

	}

	#[test]
	fn paragraph_cache_reuses_identical_plain_text_and_invalidates_on_any_change() {

		use std::cell::{Cell, RefCell};
		use std::sync::Arc;

		let Rich = Arc::new(Rich {
			text: "مرحبا بالعالم".into(),
			spans: vec![(0.."مرحبا بالعالم".len(), Marks::default())],
			links: vec![Link::Url("https://example.com".into())],
			direction: Some(true),
			at: 42,
		});
		let Base = TextRun { len: 0, font: font("Segoe UI"), color: Hsla::default(), background_color: None, underline: None, strikethrough: None };
		let Colors = Colors { text: Hsla::default(), link: Hsla::default(), muted: Hsla::default(), code_bg: Hsla::default() };
		let Size = gpui::px(14.);
		let Height = gpui::px(20.);
		let Direction = (true, TextAlign::Right);
		let P = super::Paragraph {
			rich: Rich.clone(), colors: Colors, base: Base.clone(), size: Size, height: Height, direction: Direction, separator: "\n",
			bounds: Cell::default(), laid: RefCell::default(),
		};

		assert!(P.matches(&Rich, &Base, Colors, Size, Height, Direction, "\n"));
		let FreshSame = Arc::new((*Rich).clone());
		assert!(!Arc::ptr_eq(&Rich, &FreshSame));
		assert!(P.matches(&FreshSame, &Base, Colors, Size, Height, Direction, "\n"));

		let mut DiffText = (*Rich).clone();
		DiffText.text.push('!');
		assert!(!P.matches(&Arc::new(DiffText), &Base, Colors, Size, Height, Direction, "\n"));

		let mut DiffMarks = (*Rich).clone();
		DiffMarks.spans[0].1.bold = true;
		assert!(!P.matches(&Arc::new(DiffMarks), &Base, Colors, Size, Height, Direction, "\n"));

		let mut DiffLink = (*Rich).clone();
		DiffLink.links[0] = Link::Url("https://other.example".into());
		assert!(!P.matches(&Arc::new(DiffLink), &Base, Colors, Size, Height, Direction, "\n"));

		let mut DiffFont = Base.clone();
		DiffFont.font = font("Consolas");
		assert!(!P.matches(&Rich, &DiffFont, Colors, Size, Height, Direction, "\n"));

		let DiffColor = Colors { link: gpui::hsla(0.5, 0.5, 0.5, 1.0), ..Colors };
		assert!(!P.matches(&Rich, &Base, DiffColor, Size, Height, Direction, "\n"));
		assert!(!P.matches(&Rich, &Base, Colors, gpui::px(16.), Height, Direction, "\n"));
		assert!(!P.matches(&Rich, &Base, Colors, Size, gpui::px(22.), Direction, "\n"));
		assert!(!P.matches(&Rich, &Base, Colors, Size, Height, (false, TextAlign::Right), "\n"));
		assert!(!P.matches(&Rich, &Base, Colors, Size, Height, (true, TextAlign::Left), "\n"));
		assert!(!P.matches(&Rich, &Base, Colors, Size, Height, Direction, "\t"));

	}

}

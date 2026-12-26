use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};

use crate::doc::{Block, Document, Image, Span};
use crate::text::decode_entities;

const MAX_ENTRY: u64 = 256 * 1024 * 1024;

#[derive(Default)]
struct Lost {
	pictures: usize,
	remote_pictures: usize,
	footnotes: bool,
	other: Vec<String>,
}

impl Lost {
	fn into_notes(self) -> Vec<String> {

		let mut V = Vec::new();
		if self.pictures > 0 {
			V.push(format!("{} picture(s) could not be read and were left out", self.pictures));
		}
		if self.remote_pictures > 0 {
			V.push(format!("{} picture(s) that live on the web were not downloaded", self.remote_pictures));
		}
		if self.footnotes {
			V.push("footnotes and endnotes are not carried".to_string());
		}
		for O in self.other {
			if !V.contains(&O) {
				V.push(O);
			}
		}
		V

	}

	fn other(&mut self, S: &str) {
		if !self.other.iter().any(|O| O == S) {
			self.other.push(S.to_string());
		}
	}
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn base64_encode(Data: &[u8]) -> String {

	let mut Out = String::with_capacity(Data.len().div_ceil(3) * 4);
	for Chunk in Data.chunks(3) {
		let N = (Chunk[0] as u32) << 16 | (*Chunk.get(1).unwrap_or(&0) as u32) << 8 | *Chunk.get(2).unwrap_or(&0) as u32;
		Out.push(B64[(N >> 18) as usize & 63] as char);
		Out.push(B64[(N >> 12) as usize & 63] as char);
		Out.push(if Chunk.len() > 1 { B64[(N >> 6) as usize & 63] as char } else { '=' });
		Out.push(if Chunk.len() > 2 { B64[N as usize & 63] as char } else { '=' });
	}
	Out

}

fn base64_decode(S: &str) -> Option<Vec<u8>> {

	let mut Out = Vec::with_capacity(S.len() / 4 * 3);
	let (mut Acc, mut Bits) = (0u32, 0);
	for C in S.bytes() {
		let V = match C {
			b'A'..=b'Z' => C - b'A',
			b'a'..=b'z' => C - b'a' + 26,
			b'0'..=b'9' => C - b'0' + 52,
			b'+' | b'-' => 62,
			b'/' | b'_' => 63,
			b'=' | b'\r' | b'\n' | b' ' => continue,
			_ => return None,
		};
		Acc = Acc << 6 | V as u32;
		Bits += 6;
		if Bits >= 8 {
			Bits -= 8;
			Out.push((Acc >> Bits) as u8);
		}
	}
	Some(Out)

}

pub(crate) fn jpeg_info(D: &[u8]) -> Option<(u32, u32, u8)> {

	if D.len() < 4 || D[0] != 0xFF || D[1] != 0xD8 {
		return None;
	}
	let mut I = 2;
	while I + 4 <= D.len() {
		if D[I] != 0xFF {
			I += 1;
			continue;
		}
		let Marker = D[I + 1];
		if Marker == 0xFF {
			I += 1;
			continue;
		}
		if Marker == 0xD8 || (0xD0..=0xD7).contains(&Marker) || Marker == 0x01 || Marker == 0x00 {
			I += 2;
			continue;
		}
		let Len = u16::from_be_bytes([D[I + 2], D[I + 3]]) as usize;
		if matches!(Marker, 0xC0..=0xCF) && !matches!(Marker, 0xC4 | 0xC8 | 0xCC) {
			let F = D.get(I + 4..I + 4 + 6)?;
			let (H, W, Comps) = (u16::from_be_bytes([F[1], F[2]]) as u32, u16::from_be_bytes([F[3], F[4]]) as u32, F[5]);
			return Some((W, H, Comps));
		}
		I += 2 + Len;
	}
	None

}

pub(crate) fn image_from_bytes(Bytes: Vec<u8>, Alt: &str) -> Option<Image> {

	if let Some((W, H, Comps)) = jpeg_info(&Bytes) {
		if (Comps == 1 || Comps == 3) && W > 0 && H > 0 && (W as u64) * (H as u64) <= 60_000_000u64 {
			return Some(Image { data: Bytes, ext: "jpg", width: W, height: H, alt: Alt.to_string() });
		}
	}
	let Reader = image::ImageReader::new(Cursor::new(&Bytes)).with_guessed_format().ok()?;
	let IsPng = Reader.format() == Some(image::ImageFormat::Png);
	let (W, H) = Reader.into_dimensions().ok()?;
	if W == 0 || H == 0 || (W as u64) * (H as u64) > 60_000_000u64 {
		return None;
	}
	if IsPng {
		return Some(Image { data: Bytes, ext: "png", width: W, height: H, alt: Alt.to_string() });
	}
	let Img = image::load_from_memory(&Bytes).ok()?;
	let mut Png = Cursor::new(Vec::new());
	Img.write_to(&mut Png, image::ImageFormat::Png).ok()?;
	Some(Image { data: Png.into_inner(), ext: "png", width: W, height: H, alt: Alt.to_string() })

}

fn merge_spans(Spans: Vec<Span>) -> Vec<Span> {

	let mut Out: Vec<Span> = Vec::with_capacity(Spans.len());
	for S in Spans {
		if S.text.is_empty() {
			continue;
		}
		match Out.last_mut() {
			Some(L) if L.bold == S.bold && L.italic == S.italic && L.code == S.code && L.link == S.link && L.text != "\n" && S.text != "\n" => L.text.push_str(&S.text),
			_ => Out.push(S),
		}
	}
	Out

}

fn tidy_spans(Spans: Vec<Span>) -> Vec<Span> {

	let mut Out: Vec<Span> = Vec::with_capacity(Spans.len());
	for mut S in Spans {
		if S.text == "\n" {
			if let Some(L) = Out.last_mut() {
				let T = L.text.trim_end().to_string();
				L.text = T;
			}
			Out.push(S);
			continue;
		}
		let PrevSpace = Out.last().is_none_or(|L| L.text.ends_with(' ') || L.text == "\n");
		if PrevSpace {
			S.text = S.text.trim_start().to_string();
		}
		Out.push(S);
	}
	if let Some(L) = Out.last_mut() {
		L.text = L.text.trim_end().to_string();
	}
	let mut Out = merge_spans(Out);
	while Out.last().is_some_and(|S| S.text == "\n") {
		Out.pop();
	}
	while Out.first().is_some_and(|S| S.text == "\n") {
		Out.remove(0);
	}
	Out

}

fn spans_blank(Spans: &[Span]) -> bool {
	Spans.iter().all(|S| S.text.trim().is_empty())
}

fn collapse_ws(Text: &str) -> String {

	let mut Out = String::with_capacity(Text.len());
	let mut Space = false;
	for C in Text.chars() {
		if C.is_whitespace() && C != '\u{a0}' {
			if !Space {
				Out.push(' ');
			}
			Space = true;
		} else {
			Out.push(C);
			Space = false;
		}
	}
	Out

}

type Zip = zip::ZipArchive<Cursor<Vec<u8>>>;

fn zip_read(Zip: &mut Zip, Name: &str) -> Option<Vec<u8>> {

	let F = Zip.by_name(Name).ok()?;
	let mut V = Vec::new();
	F.take(MAX_ENTRY).read_to_end(&mut V).ok()?;
	Some(V)

}

fn zip_text(Zip: &mut Zip, Name: &str) -> Option<String> {
	zip_read(Zip, Name).map(|B| String::from_utf8_lossy(&B).into_owned())
}

fn open_zip(Bytes: &[u8]) -> anyhow::Result<Zip> {
	zip::ZipArchive::new(Cursor::new(Bytes.to_vec())).map_err(|_| anyhow::anyhow!("the file is not a valid container (it may be damaged or protected)"))
}

fn xml(Text: &str) -> anyhow::Result<roxmltree::Document<'_>> {

	let Options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
	roxmltree::Document::parse_with_options(Text, Options).map_err(|E| anyhow::anyhow!("the file's XML is damaged: {E}"))

}

fn attr<'a>(N: roxmltree::Node<'a, '_>, Name: &str) -> Option<&'a str> {
	N.attributes().find(|A| A.name() == Name).map(|A| A.value())
}

fn is_el(N: roxmltree::Node<'_, '_>, Name: &str) -> bool {
	N.is_element() && N.tag_name().name() == Name
}

fn resolve_in_zip(FromFile: &str, Rel: &str) -> String {

	let Rel = Rel.split('#').next().unwrap_or("");
	let Rel = percent_decode(Rel);
	let mut Parts: Vec<&str> = if Rel.starts_with('/') { Vec::new() } else { FromFile.split('/').collect() };
	if !Rel.starts_with('/') {
		Parts.pop();
	}
	for P in Rel.split('/') {
		match P {
			"" | "." => {}
			".." => {
				Parts.pop();
			}
			P => Parts.push(P),
		}
	}
	Parts.join("/")

}

fn percent_decode(S: &str) -> String {

	if !S.contains('%') {
		return S.to_string();
	}
	let B = S.as_bytes();
	let mut Out = Vec::with_capacity(B.len());
	let mut I = 0;
	while I < B.len() {
		if B[I] == b'%' && I + 2 < B.len() && S.is_char_boundary(I + 1) && S.is_char_boundary(I + 3) {
			if let Ok(V) = u8::from_str_radix(&S[I + 1..I + 3], 16) {
				Out.push(V);
				I += 3;
				continue;
			}
		}
		Out.push(B[I]);
		I += 1;
	}
	String::from_utf8_lossy(&Out).into_owned()

}

pub fn plain(Text: &str) -> Document {

	let Text = Text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
	let mut Blocks = Vec::new();
	for Para in Text.split("\n\n") {
		let mut Lines: Vec<&str> = Para.split('\n').collect();
		while Lines.first().is_some_and(|X| X.trim().is_empty()) {
			Lines.remove(0);
		}
		while Lines.last().is_some_and(|X| X.trim().is_empty()) {
			Lines.pop();
		}
		if Lines.is_empty() {
			continue;
		}
		let mut Spans = Vec::new();
		for (I, Line) in Lines.iter().enumerate() {
			if I > 0 {
				Spans.push(Span::line_break());
			}
			Spans.push(Span::plain(Line.trim_end()));
		}
		Blocks.push(Block::Para(Spans));
	}
	Document { blocks: Blocks, ..Document::default() }

}

struct MdCx<'a> {
	base: Option<&'a Path>,
	lost: Lost,
	depth: usize,
}

const MAX_DEPTH: usize = 64;

pub fn markdown(Text: &str, Base: Option<&Path>) -> Document {

	use markdown::mdast::Node;
	let Text = Text.replace("\r\n", "\n");
	let mut Options = markdown::ParseOptions::gfm();
	Options.constructs.frontmatter = true;
	let Tree = markdown::to_mdast(&Text, &Options).unwrap_or_else(|_| Node::Root(markdown::mdast::Root { children: Vec::new(), position: None }));
	let mut Cx = MdCx { base: Base, lost: Lost::default(), depth: 0 };
	let mut Blocks = Vec::new();
	md_blocks(Tree.children().map(|C| C.as_slice()).unwrap_or(&[]), &mut Blocks, &mut Cx);
	Document { blocks: Blocks, notes: Cx.lost.into_notes(), ..Document::default() }

}

fn md_blocks(Nodes: &[markdown::mdast::Node], Out: &mut Vec<Block>, Cx: &mut MdCx) {

	if Cx.depth >= MAX_DEPTH {
		Cx.lost.other(&format!("nesting deeper than {MAX_DEPTH} levels was left out"));
		return;
	}
	Cx.depth += 1;
	md_blocks_in(Nodes, Out, Cx);
	Cx.depth -= 1;

}

fn md_blocks_in(Nodes: &[markdown::mdast::Node], Out: &mut Vec<Block>, Cx: &mut MdCx) {

	use markdown::mdast::Node;
	for node in Nodes {
		match node {
			Node::Heading(H) => {
				let Spans = md_inline(&H.children, &mut Style::default(), Cx);
				Out.push(Block::Heading(H.depth.clamp(1, 6), tidy_spans(Spans)));
			}
			Node::Paragraph(P) => {
				let mut Style = Style::default();
				let mut Spans: Vec<Span> = Vec::new();
				for C in &P.children {
					if let Node::Image(I) = C {
						let Before = tidy_spans(std::mem::take(&mut Spans));
						if !spans_blank(&Before) {
							Out.push(Block::Para(Before));
						}
						match load_picture(&I.url, &I.alt, Cx.base, &mut Cx.lost) {
							Some(Img) => Out.push(Block::Image(Img)),
							None if !I.alt.is_empty() => Spans.push(Span::plain(format!("[{}]", I.alt))),
							None => {}
						}
					} else {
						Spans.extend(md_inline(std::slice::from_ref(C), &mut Style, Cx));
					}
				}
				let Spans = tidy_spans(Spans);
				if !spans_blank(&Spans) {
					Out.push(Block::Para(Spans));
				}
			}
			Node::Code(C) => Out.push(Block::Code(C.value.clone())),
			Node::Blockquote(B) => {
				let mut Inner = Vec::new();
				md_blocks(&B.children, &mut Inner, Cx);
				Out.push(Block::Quote(Inner));
			}
			Node::List(L) => {
				let mut Items = Vec::new();
				for Item in &L.children {
					let Node::ListItem(Li) = Item else { continue };
					let mut Inner = Vec::new();
					md_blocks(&Li.children, &mut Inner, Cx);
					if let Some(Done) = Li.checked {
						let Mark = Span::plain(if Done { "[x] " } else { "[ ] " });
						match Inner.first_mut() {
							Some(Block::Para(Spans)) => Spans.insert(0, Mark),
							_ => Inner.insert(0, Block::Para(vec![Mark])),
						}
					}
					Items.push(Inner);
				}
				Out.push(Block::List { ordered: L.ordered, start: L.start.unwrap_or(1), items: Items });
			}
			Node::Table(T) => {
				let mut Rows = Vec::new();
				for Row in &T.children {
					let Node::TableRow(R) = Row else { continue };
					let Cells = R
						.children
						.iter()
						.map(|C| tidy_spans(md_inline(C.children().map(|K| K.as_slice()).unwrap_or(&[]), &mut Style::default(), Cx)))
						.collect();
					Rows.push(Cells);
				}
				Out.push(Block::Table { rows: Rows, header: true });
			}
			Node::ThematicBreak(_) => Out.push(Block::Rule),
			Node::Html(H) => {
				let Doc = html_inner(&H.value, Cx.base);
				Cx.lost.other.extend(Doc.notes);
				Out.extend(Doc.blocks);
			}
			Node::FootnoteDefinition(F) => {
				let mut Inner = Vec::new();
				md_blocks(&F.children, &mut Inner, Cx);
				if let Some(Block::Para(Spans)) = Inner.first_mut() {
					Spans.insert(0, Span::plain(format!("[{}] ", F.identifier)));
				}
				Out.extend(Inner);
			}
			Node::Definition(_) | Node::Yaml(_) | Node::Toml(_) => {}
			Other => {
				if let Some(Kids) = Other.children() {
					md_blocks(Kids, Out, Cx);
				}
			}
		}
	}

}

#[derive(Clone, Default)]
struct Style {
	bold: bool,
	italic: bool,
	code: bool,
	link: Option<String>,
}

impl Style {
	fn span(&self, Text: &str) -> Span {
		Span { text: Text.to_string(), bold: self.bold, italic: self.italic, code: self.code, link: self.link.clone() }
	}
}

fn md_inline(Nodes: &[markdown::mdast::Node], Style: &mut Style, Cx: &mut MdCx) -> Vec<Span> {

	use markdown::mdast::Node;
	let mut Out = Vec::new();
	for node in Nodes {
		match node {
			Node::Text(T) => Out.push(Style.span(&collapse_ws(&T.value))),
			Node::InlineCode(C) => Out.push(Style { code: true, ..Style.clone() }.span(&C.value)),
			Node::InlineMath(M) => Out.push(Style { code: true, ..Style.clone() }.span(&M.value)),
			Node::Break(_) => Out.push(Span::line_break()),
			Node::Emphasis(E) => Out.extend(md_inline(&E.children, &mut Style { italic: true, ..Style.clone() }, Cx)),
			Node::Strong(S) => Out.extend(md_inline(&S.children, &mut Style { bold: true, ..Style.clone() }, Cx)),
			Node::Delete(D) => Out.extend(md_inline(&D.children, &mut Style.clone(), Cx)),
			Node::Link(L) => {
				let Link = (!L.url.is_empty()).then(|| L.url.clone());
				Out.extend(md_inline(&L.children, &mut Style { link: Link, ..Style.clone() }, Cx));
			}
			Node::LinkReference(L) => Out.extend(md_inline(&L.children, &mut Style.clone(), Cx)),
			Node::Image(I) => {
				if !I.alt.is_empty() {
					Out.push(Style.span(&format!("[{}]", I.alt)));
				}
			}
			Node::ImageReference(I) => {
				if !I.alt.is_empty() {
					Out.push(Style.span(&format!("[{}]", I.alt)));
				}
			}
			Node::FootnoteReference(F) => Out.push(Style.span(&format!("[{}]", F.identifier))),
			Node::Html(H) => {
				let V = H.value.trim().to_ascii_lowercase();
				let Name: String = V.trim_start_matches('<').trim_start_matches('/').chars().take_while(|C| C.is_ascii_alphanumeric()).collect();
				let Closing = V.starts_with("</");
				match Name.as_str() {
					"br" => Out.push(Span::line_break()),
					"b" | "strong" => Style.bold = !Closing,
					"i" | "em" => Style.italic = !Closing,
					"code" | "kbd" | "tt" => Style.code = !Closing,
					_ => {}
				}
			}
			Other => {
				if let Some(Kids) = Other.children() {
					Out.extend(md_inline(Kids, Style, Cx));
				}
			}
		}
	}
	Out

}

fn load_picture(Src: &str, Alt: &str, Base: Option<&Path>, Lost: &mut Lost) -> Option<Image> {

	let Src = Src.trim();
	let Lower = Src.to_ascii_lowercase();
	if let Some(Rest) = Lower.strip_prefix("data:") {
		let Comma = Rest.find(',')?;
		let Payload = &Src[5 + Comma + 1..];
		let Bytes = if Rest[..Comma].contains("base64") { base64_decode(Payload) } else { None };
		let Img = Bytes.and_then(|B| image_from_bytes(B, Alt));
		if Img.is_none() {
			Lost.pictures += 1;
		}
		return Img;
	}
	if Lower.starts_with("http:") || Lower.starts_with("https:") || Lower.starts_with("//") {
		Lost.remote_pictures += 1;
		return None;
	}
	let Some(Base) = Base else {
		Lost.pictures += 1;
		return None;
	};
	let Rel = percent_decode(Src.split(['#', '?']).next().unwrap_or(""));
	let Rel = Rel.trim_start_matches("file:///");
	if Rel.starts_with(['/', '\\']) && Rel[1..].starts_with(['/', '\\']) {
		Lost.remote_pictures += 1;
		return None;
	}
	let path: PathBuf = if Path::new(Rel).is_absolute() { PathBuf::from(Rel) } else { Base.join(Rel) };
	let IsOk = std::fs::metadata(&path).map(|M| M.is_file() && M.len() <= 64 * 1024 * 1024).unwrap_or(false);
	let Img = if IsOk { std::fs::read(&path).ok().and_then(|B| image_from_bytes(B, Alt)) } else { None };
	if Img.is_none() {
		Lost.pictures += 1;
	}
	Img

}

enum Node {
	Text(String),
	El(El),
}

struct El {
	name: String,
	attrs: Vec<(String, String)>,
	kids: Vec<Node>,
}

impl El {
	fn attr(&self, Name: &str) -> Option<&str> {
		self.attrs.iter().find(|(K, _)| K == Name).map(|(_, V)| V.as_str())
	}
}

const VOID: &[&str] = &["br", "hr", "img", "meta", "link", "input", "col", "wbr", "source", "area", "base", "embed", "param", "track"];

fn parse_html(Html: &str) -> Vec<Node> {

	let mut Stack: Vec<El> = Vec::new();
	let mut Root: Vec<Node> = Vec::new();
	fn push(Stack: &mut [El], Root: &mut Vec<Node>, N: Node) {
		match Stack.last_mut() {
			Some(E) => E.kids.push(N),
			None => Root.push(N),
		}
	}
	fn close_top(Stack: &mut Vec<El>, Root: &mut Vec<Node>) {
		if let Some(E) = Stack.pop() {
			push(Stack, Root, Node::El(E));
		}
	}
	let mut Rest = Html;
	while !Rest.is_empty() {
		let Some(Lt) = Rest.find('<') else {
			push(&mut Stack, &mut Root, Node::Text(decode_entities(Rest)));
			break;
		};
		if Lt > 0 {
			push(&mut Stack, &mut Root, Node::Text(decode_entities(&Rest[..Lt])));
		}
		Rest = &Rest[Lt..];
		if let Some(After) = Rest.strip_prefix("<!--") {
			Rest = After.find("-->").map_or("", |E| &After[E + 3..]);
			continue;
		}
		if let Some(After) = Rest.strip_prefix("<![CDATA[") {
			let End = After.find("]]>").unwrap_or(After.len());
			push(&mut Stack, &mut Root, Node::Text(After[..End].to_string()));
			Rest = After.get(End + 3..).unwrap_or("");
			continue;
		}
		if Rest.starts_with("<!") || Rest.starts_with("<?") {
			Rest = Rest.find('>').map_or("", |E| &Rest[E + 1..]);
			continue;
		}
		let Next = Rest[1..].chars().next();
		if !Next.is_some_and(|C| C.is_ascii_alphabetic() || C == '/') {
			push(&mut Stack, &mut Root, Node::Text("<".to_string()));
			Rest = &Rest[1..];
			continue;
		}
		let Bytes = Rest.as_bytes();
		let (mut I, mut Quote) = (1, 0u8);
		while I < Bytes.len() {
			let B = Bytes[I];
			if Quote != 0 {
				if B == Quote {
					Quote = 0;
				}
			} else if B == b'"' || B == b'\'' {
				Quote = B;
			} else if B == b'>' {
				break;
			}
			I += 1;
		}
		let Tag = &Rest[1..I.min(Rest.len())];
		Rest = Rest.get(I + 1..).unwrap_or("");
		let Closing = Tag.starts_with('/');
		let Body = Tag.trim_start_matches('/').trim_end_matches('/');
		let NameEnd = Body.find(|C: char| C.is_whitespace()).unwrap_or(Body.len());
		let Name = Body[..NameEnd].to_ascii_lowercase();
		let Name = Name.rsplit(':').next().unwrap_or("").to_string();
		if Closing {
			if let Some(Pos) = Stack.iter().rposition(|E| E.name == Name) {
				while Stack.len() > Pos {
					close_top(&mut Stack, &mut Root);
				}
			}
			continue;
		}
		let SelfClosing = Tag.ends_with('/');
		let Attrs = parse_attrs(&Body[NameEnd..]);
		match Name.as_str() {
			"li" => {
				if let Some(Pos) = Stack.iter().rposition(|E| matches!(E.name.as_str(), "li" | "ul" | "ol")) {
					if Stack[Pos].name == "li" {
						while Stack.len() > Pos {
							close_top(&mut Stack, &mut Root);
						}
					}
				}
			}
			"td" | "th" => {
				if let Some(Pos) = Stack.iter().rposition(|E| matches!(E.name.as_str(), "td" | "th" | "tr" | "table")) {
					if matches!(Stack[Pos].name.as_str(), "td" | "th") {
						while Stack.len() > Pos {
							close_top(&mut Stack, &mut Root);
						}
					}
				}
			}
			"tr" => {
				if let Some(Pos) = Stack.iter().rposition(|E| matches!(E.name.as_str(), "tr" | "table")) {
					if Stack[Pos].name == "tr" {
						while Stack.len() > Pos {
							close_top(&mut Stack, &mut Root);
						}
					}
				}
			}
			"p" | "div" | "ul" | "ol" | "table" | "pre" | "blockquote" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "hr" | "dl" | "section" | "article" => {
				if Stack.last().is_some_and(|E| E.name == "p") {
					close_top(&mut Stack, &mut Root);
				}
			}
			_ => {}
		}
		let El = El { name: Name.clone(), attrs: Attrs, kids: Vec::new() };
		if VOID.contains(&Name.as_str()) || SelfClosing {
			push(&mut Stack, &mut Root, Node::El(El));
			continue;
		}
		if matches!(Name.as_str(), "script" | "style") {
			let Lower = Rest.to_ascii_lowercase();
			let End = Lower.find(&format!("</{Name}")).unwrap_or(Rest.len());
			Rest = Rest[End..].find('>').map_or("", |E| &Rest[End + E + 1..]);
			push(&mut Stack, &mut Root, Node::El(El));
			continue;
		}
		if Stack.len() >= MAX_DEPTH * 4 {
			continue;
		}
		Stack.push(El);
	}
	while !Stack.is_empty() {
		close_top(&mut Stack, &mut Root);
	}
	Root

}

fn parse_attrs(S: &str) -> Vec<(String, String)> {

	let mut Out = Vec::new();
	let B = S.as_bytes();
	let mut I = 0;
	while I < B.len() {
		while I < B.len() && (B[I].is_ascii_whitespace() || B[I] == b'/') {
			I += 1;
		}
		let Start = I;
		while I < B.len() && !B[I].is_ascii_whitespace() && B[I] != b'=' && B[I] != b'/' {
			I += 1;
		}
		if Start == I {
			I += 1;
			continue;
		}
		let Name = S[Start..I].to_ascii_lowercase();
		while I < B.len() && B[I].is_ascii_whitespace() {
			I += 1;
		}
		let mut Value = String::new();
		if I < B.len() && B[I] == b'=' {
			I += 1;
			while I < B.len() && B[I].is_ascii_whitespace() {
				I += 1;
			}
			if I < B.len() && (B[I] == b'"' || B[I] == b'\'') {
				let Q = B[I];
				I += 1;
				let Vs = I;
				while I < B.len() && B[I] != Q {
					I += 1;
				}
				Value = decode_entities(&S[Vs..I]);
				I += 1;
			} else {
				let Vs = I;
				while I < B.len() && !B[I].is_ascii_whitespace() {
					I += 1;
				}
				Value = decode_entities(&S[Vs..I]);
			}
		}
		Out.push((Name.rsplit(':').next().unwrap_or("").to_string(), Value));
	}
	Out

}

enum Pictures<'a> {
	Folder(Option<&'a Path>),
	Zip { zip: &'a mut Zip, file: String },
}

struct HtmlCx<'a> {
	pictures: Pictures<'a>,
	lost: Lost,
}

impl HtmlCx<'_> {
	fn picture(&mut self, Src: &str, Alt: &str) -> Option<Image> {
		match &mut self.pictures {
			Pictures::Folder(Base) => load_picture(Src, Alt, *Base, &mut self.lost),
			Pictures::Zip { zip: Zip, file: File } => {
				let Low = Src.trim().to_ascii_lowercase();
				if Low.starts_with("data:") {
					return load_picture(Src, Alt, None, &mut self.lost);
				}
				if Low.starts_with("http:") || Low.starts_with("https:") {
					self.lost.remote_pictures += 1;
					return None;
				}
				let path = resolve_in_zip(File, Src);
				let Img = zip_read(Zip, &path).and_then(|B| image_from_bytes(B, Alt));
				if Img.is_none() {
					self.lost.pictures += 1;
				}
				Img
			}
		}
	}
}

pub fn html(Text: &str, Base: Option<&Path>) -> Document {
	html_inner(Text, Base)
}

fn html_inner(Text: &str, Base: Option<&Path>) -> Document {

	let Tree = parse_html(Text);
	let mut Cx = HtmlCx { pictures: Pictures::Folder(Base), lost: Lost::default() };
	let mut Blocks = Vec::new();
	html_blocks(&Tree, &mut Blocks, &Style::default(), false, &mut Cx);
	let Title = find_title(&Tree).unwrap_or_default();
	Document { title: Title, blocks: Blocks, notes: Cx.lost.into_notes(), ..Document::default() }

}

fn find_title(Nodes: &[Node]) -> Option<String> {

	for N in Nodes {
		if let Node::El(E) = N {
			if E.name == "title" {
				let mut T = String::new();
				html_text(&E.kids, &mut T);
				let T = collapse_ws(T.trim());
				return (!T.is_empty()).then_some(T);
			}
			if let Some(T) = find_title(&E.kids) {
				return Some(T);
			}
		}
	}
	None

}

fn html_text(Nodes: &[Node], Out: &mut String) {
	for N in Nodes {
		match N {
			Node::Text(T) => Out.push_str(T),
			Node::El(E) => {
				if E.name == "br" {
					Out.push('\n');
				} else {
					html_text(&E.kids, Out);
				}
			}
		}
	}
}

const SKIP: &[&str] = &["script", "style", "head", "noscript", "template", "svg", "title", "meta", "link", "nav", "button", "select", "textarea", "iframe", "object", "canvas", "audio", "video"];
const INLINE: &[&str] = &[
	"a", "b", "strong", "i", "em", "u", "span", "code", "kbd", "samp", "tt", "small", "big", "font", "sub", "sup", "mark", "abbr", "cite", "q", "s", "strike", "del", "ins", "label", "time", "var", "bdi", "bdo", "data", "dfn",
];

fn flush(Cur: &mut Vec<Span>, Out: &mut Vec<Block>) {

	let Spans = tidy_spans(std::mem::take(Cur));
	if !spans_blank(&Spans) {
		Out.push(Block::Para(Spans));
	}

}

fn flatten(Blocks: Vec<Block>) -> Vec<Span> {

	let mut Out: Vec<Span> = Vec::new();
	for B in Blocks {
		let Spans = match B {
			Block::Para(S) | Block::Heading(_, S) => S,
			Block::Code(C) => vec![Span { text: C, code: true, ..Span::default() }],
			Block::Quote(Inner) => flatten(Inner),
			Block::List { items: Items, .. } => {
				let mut V = Vec::new();
				for Item in Items {
					if !V.is_empty() {
						V.push(Span::line_break());
					}
					V.push(Span::plain("- "));
					V.extend(flatten(Item));
				}
				V
			}
			Block::Table { rows: Rows, .. } => {
				let mut V = Vec::new();
				for Row in Rows {
					if !V.is_empty() {
						V.push(Span::line_break());
					}
					for (I, Cell) in Row.into_iter().enumerate() {
						if I > 0 {
							V.push(Span::plain(" | "));
						}
						V.extend(Cell);
					}
				}
				V
			}
			Block::Rule | Block::Image(_) => Vec::new(),
		};
		if Spans.is_empty() {
			continue;
		}
		if !Out.is_empty() {
			Out.push(Span::line_break());
		}
		Out.extend(Spans);
	}
	Out

}

fn html_blocks(Nodes: &[Node], Out: &mut Vec<Block>, Style: &Style, Pre: bool, Cx: &mut HtmlCx) {

	let mut Cur: Vec<Span> = Vec::new();
	html_run(Nodes, Out, &mut Cur, Style, Pre, Cx);
	flush(&mut Cur, Out);

}

fn html_run(Nodes: &[Node], Out: &mut Vec<Block>, Cur: &mut Vec<Span>, Style: &Style, Pre: bool, Cx: &mut HtmlCx) {
	for node in Nodes {
		let E = match node {
			Node::Text(T) => {
				if Pre {
					Cur.push(Style.span(T));
				} else {
					Cur.push(Style.span(&collapse_ws(T)));
				}
				continue;
			}
			Node::El(E) => E,
		};
		let Name = E.name.as_str();
		if SKIP.contains(&Name) {
			continue;
		}
		if INLINE.contains(&Name) {
			let mut S = Style.clone();
			match Name {
				"b" | "strong" => S.bold = true,
				"i" | "em" | "cite" | "var" | "dfn" => S.italic = true,
				"code" | "kbd" | "samp" | "tt" => S.code = true,
				"a" => {
					if let Some(H) = E.attr("href").filter(|H| !H.is_empty() && !H.starts_with('#') && !H.to_ascii_lowercase().starts_with("javascript:")) {
						S.link = Some(H.to_string());
					}
				}
				_ => {}
			}
			html_run(&E.kids, Out, Cur, &S, Pre, Cx);
			continue;
		}
		match Name {
			"br" => Cur.push(Span::line_break()),
			"img" => {
				flush(Cur, Out);
				let Alt = E.attr("alt").unwrap_or("");
				match E.attr("src").and_then(|Src| Cx.picture(Src, Alt)) {
					Some(Img) => Out.push(Block::Image(Img)),
					None if !Alt.is_empty() => Cur.push(Style.span(&format!("[{Alt}]"))),
					None => {}
				}
			}
			"h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
				flush(Cur, Out);
				let Level = Name[1..].parse::<u8>().unwrap_or(1);
				let mut Inner = Vec::new();
				html_blocks(&E.kids, &mut Inner, Style, false, Cx);
				let Spans = tidy_spans(flatten(Inner));
				if !spans_blank(&Spans) {
					Out.push(Block::Heading(Level, Spans));
				}
			}
			"p" | "div" | "section" | "article" | "main" | "header" | "footer" | "aside" | "figure" | "figcaption" | "center" | "form" | "fieldset" | "details" | "summary" | "address" | "body" | "html" | "dd" | "dt" | "tbody" | "thead" | "tfoot" => {
				flush(Cur, Out);
				let S = if Name == "dt" { Style { bold: true, ..Style.clone() } } else { Style.clone() };
				html_blocks(&E.kids, Out, &S, Pre, Cx);
			}
			"dl" => {
				flush(Cur, Out);
				html_blocks(&E.kids, Out, Style, Pre, Cx);
			}
			"ul" | "ol" => {
				flush(Cur, Out);
				let mut Items = Vec::new();
				for K in &E.kids {
					if let Node::El(Li) = K {
						if Li.name == "li" {
							let mut Inner = Vec::new();
							html_blocks(&Li.kids, &mut Inner, Style, Pre, Cx);
							Items.push(Inner);
						} else {
							let mut Inner = Vec::new();
							html_blocks(std::slice::from_ref(K), &mut Inner, Style, Pre, Cx);
							match Items.last_mut() {
								Some(Last) => Last.extend(Inner),
								None => Items.push(Inner),
							}
						}
					}
				}
				if !Items.is_empty() {
					let Start = E.attr("start").and_then(|S| S.trim().parse().ok()).unwrap_or(1);
					Out.push(Block::List { ordered: Name == "ol", start: Start, items: Items });
				}
			}
			"pre" => {
				flush(Cur, Out);
				let mut Text = String::new();
				html_text(&E.kids, &mut Text);
				let Text = Text.trim_matches('\n').trim_end().to_string();
				if !Text.trim().is_empty() {
					Out.push(Block::Code(Text));
				}
			}
			"blockquote" => {
				flush(Cur, Out);
				let mut Inner = Vec::new();
				html_blocks(&E.kids, &mut Inner, Style, Pre, Cx);
				if !Inner.is_empty() {
					Out.push(Block::Quote(Inner));
				}
			}
			"hr" => {
				flush(Cur, Out);
				Out.push(Block::Rule);
			}
			"table" => {
				flush(Cur, Out);
				if let Some(T) = html_table(E, Style, Cx) {
					Out.push(T);
				}
			}
			"li" | "tr" | "td" | "th" | "caption" => {
				flush(Cur, Out);
				html_blocks(&E.kids, Out, Style, Pre, Cx);
			}
			_ => html_run(&E.kids, Out, Cur, Style, Pre, Cx),
		}
	}
}

fn html_table(Table: &El, Style: &Style, Cx: &mut HtmlCx) -> Option<Block> {

	fn rows_of<'a>(El: &'a El, Out: &mut Vec<&'a El>, InHead: &mut bool, HeadRows: &mut usize) {
		for K in &El.kids {
			if let Node::El(C) = K {
				match C.name.as_str() {
					"tr" => Out.push(C),
					"thead" => {
						let Before = Out.len();
						rows_of(C, Out, InHead, HeadRows);
						*HeadRows += Out.len() - Before;
					}
					"tbody" | "tfoot" => rows_of(C, Out, InHead, HeadRows),
					_ => {}
				}
			}
		}
	}
	let (mut RowsEl, mut InHead, mut HeadRows) = (Vec::new(), false, 0usize);
	rows_of(Table, &mut RowsEl, &mut InHead, &mut HeadRows);
	let mut Rows = Vec::new();
	let mut FirstAllTh = false;
	for (I, Tr) in RowsEl.iter().enumerate() {
		let mut Cells = Vec::new();
		let mut AllTh = true;
		for K in &Tr.kids {
			if let Node::El(C) = K {
				if C.name == "td" || C.name == "th" {
					AllTh &= C.name == "th";
					if C.attr("colspan").is_some_and(|V| V.trim() != "1") || C.attr("rowspan").is_some_and(|V| V.trim() != "1") {
						Cx.lost.other("merged table cells are shown as single cells");
					}
					let mut Inner = Vec::new();
					html_blocks(&C.kids, &mut Inner, Style, false, Cx);
					Cells.push(tidy_spans(flatten(Inner)));
				}
			}
		}
		if I == 0 {
			FirstAllTh = AllTh && !Cells.is_empty();
		}
		if !Cells.is_empty() {
			Rows.push(Cells);
		}
	}
	if Rows.is_empty() {
		return None;
	}
	Some(Block::Table { rows: Rows, header: HeadRows > 0 || FirstAllTh })

}

struct DocxCx {
	zip: Zip,
	rels: HashMap<String, (String, bool)>,
	styles: HashMap<String, String>,
	style_nums: HashMap<String, (String, u32)>,
	nums: HashMap<String, String>,
	levels: HashMap<(String, u32), (String, u32)>,
	lost: Lost,
}

pub fn docx(Bytes: &[u8]) -> anyhow::Result<Document> {

	let Zip = open_zip(Bytes)?;
	let mut Cx = DocxCx { zip: Zip, rels: HashMap::new(), styles: HashMap::new(), style_nums: HashMap::new(), nums: HashMap::new(), levels: HashMap::new(), lost: Lost::default() };
	if zip_read(&mut Cx.zip, "EncryptedPackage").is_some() || zip_read(&mut Cx.zip, "\u{6}DataSpaces/DataSpaceMap").is_some() {
		bail!("the document is protected with a password");
	}
	let Main = zip_text(&mut Cx.zip, "word/document.xml").context("this is not a Word document (word/document.xml is missing)")?;
	if let Some(R) = zip_text(&mut Cx.zip, "word/_rels/document.xml.rels") {
		if let Ok(D) = xml(&R) {
			for N in D.descendants().filter(|N| is_el(*N, "Relationship")) {
				if let (Some(Id), Some(Target)) = (attr(N, "Id"), attr(N, "Target")) {
					Cx.rels.insert(Id.to_string(), (Target.to_string(), attr(N, "TargetMode") == Some("External")));
				}
			}
		}
	}
	if let Some(S) = zip_text(&mut Cx.zip, "word/styles.xml") {
		if let Ok(D) = xml(&S) {
			for St in D.descendants().filter(|N| is_el(*N, "style")) {
				let Id = attr(St, "styleId").unwrap_or("");
				let Name = St.children().find(|C| is_el(*C, "name")).and_then(|C| attr(C, "val")).unwrap_or("");
				Cx.styles.insert(Id.to_string(), Name.to_ascii_lowercase());
				if let Some(Np) = St.children().find(|C| is_el(*C, "pPr")).and_then(|P| P.children().find(|C| is_el(*C, "numPr"))) {
					if let Some(Num) = Np.children().find(|C| is_el(*C, "numId")).and_then(|C| attr(C, "val")) {
						let Lvl = Np.children().find(|C| is_el(*C, "ilvl")).and_then(|C| attr(C, "val")).and_then(|V| V.parse().ok()).unwrap_or(0);
						Cx.style_nums.insert(Id.to_string(), (Num.to_string(), Lvl));
					}
				}
			}
		}
	}
	if let Some(S) = zip_text(&mut Cx.zip, "word/numbering.xml") {
		if let Ok(D) = xml(&S) {
			for A in D.descendants().filter(|N| is_el(*N, "abstractNum")) {
				let Aid = attr(A, "abstractNumId").unwrap_or("").to_string();
				for L in A.children().filter(|C| is_el(*C, "lvl")) {
					let Ilvl = attr(L, "ilvl").and_then(|V| V.parse().ok()).unwrap_or(0);
					let Fmt = L.children().find(|C| is_el(*C, "numFmt")).and_then(|C| attr(C, "val")).unwrap_or("decimal").to_string();
					let Start = L.children().find(|C| is_el(*C, "start")).and_then(|C| attr(C, "val")).and_then(|V| V.parse().ok()).unwrap_or(1);
					Cx.levels.insert((Aid.clone(), Ilvl), (Fmt, Start));
				}
			}
			for N in D.descendants().filter(|N| is_el(*N, "num")) {
				let Id = attr(N, "numId").unwrap_or("").to_string();
				if let Some(A) = N.children().find(|C| is_el(*C, "abstractNumId")).and_then(|C| attr(C, "val")) {
					Cx.nums.insert(Id, A.to_string());
				}
			}
		}
	}
	let Doc = xml(&Main)?;
	let Body = Doc.descendants().find(|N| is_el(*N, "body")).context("the document has no body")?;
	let mut Blocks = Vec::new();
	docx_body(Body, &mut Blocks, &mut Cx);
	if let Some(F) = zip_text(&mut Cx.zip, "word/footnotes.xml") {
		if let Ok(D) = xml(&F) {
			let Real = D.descendants().any(|N| is_el(N, "footnote") && attr(N, "type").is_none() && N.descendants().any(|T| is_el(T, "t") && T.text().is_some_and(|X| !X.trim().is_empty())));
			Cx.lost.footnotes |= Real;
		}
	}
	if let Some(F) = zip_text(&mut Cx.zip, "word/endnotes.xml") {
		if let Ok(D) = xml(&F) {
			let Real = D.descendants().any(|N| is_el(N, "endnote") && attr(N, "type").is_none() && N.descendants().any(|T| is_el(T, "t") && T.text().is_some_and(|X| !X.trim().is_empty())));
			Cx.lost.footnotes |= Real;
		}
	}
	let Names: Vec<String> = (0..Cx.zip.len()).filter_map(|I| Cx.zip.name_for_index(I).and_then(Result::ok).map(|C| C.into_owned())).collect();
	let mut Hf = false;
	for N in Names.iter().filter(|N| N.starts_with("word/header") || N.starts_with("word/footer")) {
		if let Some(T) = zip_text(&mut Cx.zip, N) {
			if let Ok(D) = xml(&T) {
				Hf |= D.descendants().any(|X| is_el(X, "t") && X.text().is_some_and(|V| !V.trim().is_empty()));
			}
		}
	}
	if Hf {
		Cx.lost.other("headers and footers are not carried");
	}
	if zip_text(&mut Cx.zip, "word/comments.xml").is_some_and(|T| T.contains("<w:comment ")) {
		Cx.lost.other("comments are not carried");
	}
	let Landscape = Doc.descendants().filter(|N| is_el(*N, "pgSz")).last().is_some_and(|Pg| {
		let W = attr(Pg, "w").and_then(|V| V.parse::<u64>().ok());
		let H = attr(Pg, "h").and_then(|V| V.parse::<u64>().ok());
		attr(Pg, "orient") == Some("landscape") || matches!((W, H), (Some(W), Some(H)) if W > H)
	});
	let Title = zip_text(&mut Cx.zip, "docProps/core.xml")
		.and_then(|T| xml(&T).ok().and_then(|D| D.descendants().find(|N| is_el(*N, "title")).and_then(|N| N.text().map(|S| S.trim().to_string()))))
		.unwrap_or_default();
	Ok(Document { title: Title, blocks: Blocks, landscape: Landscape, notes: Cx.lost.into_notes() })

}

struct ListBuild {
	level: u32,
	ordered: bool,
	start: u32,
	items: Vec<Vec<Block>>,
}

fn close_lists(Stack: &mut Vec<ListBuild>, DownTo: usize, Out: &mut Vec<Block>) {
	while Stack.len() > DownTo {
		let L = Stack.pop().unwrap();
		let block = Block::List { ordered: L.ordered, start: L.start, items: L.items };
		match Stack.last_mut() {
			Some(Parent) => match Parent.items.last_mut() {
				Some(Item) => Item.push(block),
				None => Parent.items.push(vec![block]),
			},
			None => Out.push(block),
		}
	}
}

fn docx_body(Body: roxmltree::Node<'_, '_>, Out: &mut Vec<Block>, Cx: &mut DocxCx) {

	let mut Lists: Vec<ListBuild> = Vec::new();
	docx_children(Body, Out, &mut Lists, Cx);
	close_lists(&mut Lists, 0, Out);

}

fn docx_children(Parent: roxmltree::Node<'_, '_>, Out: &mut Vec<Block>, Lists: &mut Vec<ListBuild>, Cx: &mut DocxCx) {
	for N in Parent.children().filter(|N| N.is_element()) {
		match N.tag_name().name() {
			"p" => docx_paragraph(N, Out, Lists, Cx),
			"tbl" => {
				close_lists(Lists, 0, Out);
				if let Some(T) = docx_table(N, Cx) {
					Out.push(T);
				}
			}
			"sdt" => {
				if let Some(C) = N.children().find(|C| is_el(*C, "sdtContent")) {
					docx_children(C, Out, Lists, Cx);
				}
			}
			"customXml" | "ins" | "smartTag" => docx_children(N, Out, Lists, Cx),
			_ => {}
		}
	}
}

fn docx_paragraph(P: roxmltree::Node<'_, '_>, Out: &mut Vec<Block>, Lists: &mut Vec<ListBuild>, Cx: &mut DocxCx) {

	let Ppr = P.children().find(|C| is_el(*C, "pPr"));
	let StyleId = Ppr.and_then(|X| X.children().find(|C| is_el(*C, "pStyle"))).and_then(|C| attr(C, "val")).unwrap_or("");
	let StyleName = Cx.styles.get(StyleId).cloned().unwrap_or_default();
	let Sid = StyleId.to_ascii_lowercase();
	let Outline = Ppr.and_then(|X| X.children().find(|C| is_el(*C, "outlineLvl"))).and_then(|C| attr(C, "val")).and_then(|V| V.parse::<u8>().ok());
	let Heading = heading_level(&Sid, &StyleName).or(Outline.filter(|L| *L < 9).map(|L| L + 1));
	let CodeStyle = ["code", "source", "preformatted", "html preformatted", "macro", "plain text"].iter().any(|K| StyleName.contains(K)) && !StyleName.contains("heading");
	let QuoteStyle = StyleName == "quote" || StyleName == "intense quote" || Sid == "quote" || Sid == "blocktext";
	let Num = Ppr.and_then(|X| X.children().find(|C| is_el(*C, "numPr")));
	let StyleNum = Cx.style_nums.get(StyleId).cloned();
	let (NumId, Ilvl) = match Num {
		Some(Np) => (
			Np.children().find(|C| is_el(*C, "numId")).and_then(|C| attr(C, "val")).map(String::from),
			Np.children().find(|C| is_el(*C, "ilvl")).and_then(|C| attr(C, "val")).and_then(|V| V.parse::<u32>().ok()).unwrap_or(0),
		),
		None => match StyleNum {
			Some((Id, Lvl)) => (Some(Id), Lvl),
			None => (None, 0),
		},
	};
	let mut Spans = Vec::new();
	let mut Images = Vec::new();
	docx_runs(P, &Style::default(), &mut Spans, &mut Images, Cx);
	let Spans = tidy_spans(merge_spans(Spans));
	let ListInfo = NumId.filter(|Id| Id != "0").map(|Id| {
		let Aid = Cx.nums.get(&Id).cloned().unwrap_or_default();
		let (Fmt, Start) = Cx.levels.get(&(Aid, Ilvl)).cloned().unwrap_or(("bullet".to_string(), 1));
		(!matches!(Fmt.as_str(), "bullet" | "none"), Start)
	});
	if let (Some((Ordered, Start)), None) = (ListInfo, Heading) {
		if spans_blank(&Spans) && Images.is_empty() {
			return;
		}
		while Lists.last().is_some_and(|L| L.level > Ilvl) {
			let N = Lists.len() - 1;
			close_lists(Lists, N, Out);
		}
		if Lists.last().is_some_and(|L| L.level == Ilvl && L.ordered != Ordered) {
			let N = Lists.len() - 1;
			close_lists(Lists, N, Out);
		}
		if Lists.last().is_none_or(|L| L.level < Ilvl) {
			Lists.push(ListBuild { level: Ilvl, ordered: Ordered, start: Start, items: Vec::new() });
		}
		let mut Item = Vec::new();
		if !spans_blank(&Spans) {
			Item.push(Block::Para(Spans));
		}
		Item.extend(Images.into_iter().map(Block::Image));
		Lists.last_mut().unwrap().items.push(Item);
		return;
	}
	close_lists(Lists, 0, Out);
	if spans_blank(&Spans) {
		Out.extend(Images.into_iter().map(Block::Image));
		return;
	}
	if let Some(Level) = Heading {
		Out.push(Block::Heading(Level.clamp(1, 6), Spans));
	} else if CodeStyle {
		let Text: String = Spans.iter().map(|S| S.text.as_str()).collect();
		match Out.last_mut() {
			Some(Block::Code(Prev)) => {
				Prev.push('\n');
				Prev.push_str(&Text);
			}
			_ => Out.push(Block::Code(Text)),
		}
	} else if QuoteStyle {
		Out.push(Block::Quote(vec![Block::Para(Spans)]));
	} else {
		Out.push(Block::Para(Spans));
	}
	Out.extend(Images.into_iter().map(Block::Image));

}

fn heading_level(StyleIdLower: &str, NameLower: &str) -> Option<u8> {

	for S in [NameLower, StyleIdLower] {
		if S == "title" {
			return Some(1);
		}
		let Digits = S.strip_prefix("heading").map(|R| R.trim());
		if let Some(D) = Digits.and_then(|D| D.parse::<u8>().ok()) {
			return Some(D.clamp(1, 6));
		}
	}
	None

}

fn docx_runs(Parent: roxmltree::Node<'_, '_>, Style: &Style, Spans: &mut Vec<Span>, Images: &mut Vec<Image>, Cx: &mut DocxCx) {

	let mut Instr = String::new();
	let mut InInstr = false;
	let mut FieldLink: Option<String> = None;
	for N in Parent.children().filter(|N| N.is_element()) {
		match N.tag_name().name() {
			"r" => {
				let mut S = Style.clone();
				if FieldLink.is_some() {
					S.link = FieldLink.clone();
				}
				if let Some(Rpr) = N.children().find(|C| is_el(*C, "rPr")) {
					let On = |Name: &str| Rpr.children().find(|C| is_el(*C, Name)).is_some_and(|C| !matches!(attr(C, "val"), Some("0" | "false" | "off")));
					S.bold |= On("b");
					S.italic |= On("i");
					if let Some(F) = Rpr.children().find(|C| is_el(*C, "rFonts")) {
						let Font = attr(F, "ascii").unwrap_or("").to_ascii_lowercase();
						if Font.contains("consolas") || Font.contains("courier") || Font.contains("mono") {
							S.code = true;
						}
					}
				}
				for C in N.children().filter(|C| C.is_element()) {
					match C.tag_name().name() {
						"t" => {
							if let Some(T) = C.text() {
								Spans.push(S.span(T));
							}
						}
						"tab" => Spans.push(S.span("    ")),
						"br" | "cr" => {
							if attr(C, "type") != Some("page") {
								Spans.push(Span::line_break());
							}
						}
						"noBreakHyphen" => Spans.push(S.span("-")),
						"instrText" => {
							if let Some(T) = C.text() {
								Instr.push_str(T);
							}
						}
						"fldChar" => match attr(C, "fldCharType") {
							Some("begin") => {
								Instr.clear();
								InInstr = true;
							}
							Some("separate") => {
								InInstr = false;
								let T = Instr.trim();
								if T.get(..9).is_some_and(|F| F.eq_ignore_ascii_case("HYPERLINK")) {
									let Url = T[9..].trim().trim_matches('"').trim().to_string();
									let Url = Url.split('"').next().unwrap_or("").to_string();
									if !Url.is_empty() && !T.contains("\\l ") {
										FieldLink = Some(Url);
									}
								}
							}
							Some("end") => {
								InInstr = false;
								FieldLink = None;
							}
							_ => {}
						},
						"drawing" | "pict" | "object" => docx_picture(C, Images, Cx),
						_ => {}
					}
				}
				let _ = InInstr;
			}
			"hyperlink" => {
				let mut S = Style.clone();
				if let Some((Target, true)) = attr(N, "id").and_then(|Id| Cx.rels.get(Id)).cloned() {
					S.link = Some(Target);
				} else if let Some(A) = attr(N, "anchor") {
					let _ = A;
				}
				docx_runs(N, &S, Spans, Images, Cx);
			}
			"ins" | "smartTag" | "sdt" | "fldSimple" | "customXml" => {
				let mut Target = N;
				if N.tag_name().name() == "sdt" {
					if let Some(C) = N.children().find(|C| is_el(*C, "sdtContent")) {
						Target = C;
					}
				}
				docx_runs(Target, Style, Spans, Images, Cx);
			}
			_ => {}
		}
	}

}

fn docx_picture(Drawing: roxmltree::Node<'_, '_>, Images: &mut Vec<Image>, Cx: &mut DocxCx) {

	let mut Found = false;
	for D in Drawing.descendants().filter(|D| D.is_element()) {
		let Name = D.tag_name().name();
		let Rid = match Name {
			"blip" => attr(D, "embed"),
			"imagedata" => attr(D, "id"),
			_ => None,
		};
		if let Some(Rid) = Rid {
			Found = true;
			let Alt = Drawing.descendants().find(|X| is_el(*X, "docPr")).and_then(|X| attr(X, "descr")).unwrap_or("");
			let Some((Target, External)) = Cx.rels.get(Rid).cloned() else {
				Cx.lost.pictures += 1;
				continue;
			};
			if External {
				Cx.lost.remote_pictures += 1;
				continue;
			}
			let path = resolve_in_zip("word/document.xml", &Target);
			match zip_read(&mut Cx.zip, &path).and_then(|B| image_from_bytes(B, Alt)) {
				Some(Img) => Images.push(Img),
				None => Cx.lost.pictures += 1,
			}
		}
		if Name == "txbxContent" {
			Cx.lost.other("the text of text boxes is not carried");
		}
	}
	if !Found && Drawing.descendants().any(|D| is_el(D, "sp") || is_el(D, "wsp") || is_el(D, "chart") || is_el(D, "shape")) {
		Cx.lost.other("drawings, shapes and charts that are not pictures are not carried");
	}

}

fn docx_table(Tbl: roxmltree::Node<'_, '_>, Cx: &mut DocxCx) -> Option<Block> {

	let mut Rows = Vec::new();
	let mut Header = false;
	for (I, Tr) in Tbl.children().filter(|C| is_el(*C, "tr")).enumerate() {
		if I == 0 {
			Header = Tr.children().find(|C| is_el(*C, "trPr")).is_some_and(|P| P.children().any(|C| is_el(C, "tblHeader")));
		}
		let mut Cells = Vec::new();
		for Tc in Tr.children().filter(|C| is_el(*C, "tc")) {
			if Tc.children().find(|C| is_el(*C, "tcPr")).is_some_and(|P| P.children().any(|C| is_el(C, "vMerge") || (is_el(C, "gridSpan") && attr(C, "val") != Some("1")))) {
				Cx.lost.other("merged table cells are shown as single cells");
			}
			let mut Blocks = Vec::new();
			let mut Lists = Vec::new();
			docx_children(Tc, &mut Blocks, &mut Lists, Cx);
			close_lists(&mut Lists, 0, &mut Blocks);
			Cells.push(tidy_spans(flatten(Blocks)));
		}
		if !Cells.is_empty() {
			Rows.push(Cells);
		}
	}
	(!Rows.is_empty()).then_some(Block::Table { rows: Rows, header: Header })

}

pub fn epub(Bytes: &[u8]) -> anyhow::Result<Document> {

	let mut Zip = open_zip(Bytes)?;
	if let Some(Enc) = zip_text(&mut Zip, "META-INF/encryption.xml") {
		let D = xml(&Enc)?;
		let Protected = D.descendants().filter(|N| is_el(*N, "EncryptionMethod")).any(|N| {
			let A = attr(N, "Algorithm").unwrap_or("");
			!(A.contains("idpf.org/2008/embedding") || A.contains("ns.adobe.com/pdf/enc#RC"))
		});
		if Protected {
			bail!("the book is protected (DRM) and cannot be read");
		}
	}
	let Container = zip_text(&mut Zip, "META-INF/container.xml").context("this is not an EPUB book (META-INF/container.xml is missing)")?;
	let OpfPath = {
		let D = xml(&Container)?;
		D.descendants().find(|N| is_el(*N, "rootfile")).and_then(|N| attr(N, "full-path")).map(String::from).context("the book names no package file")?
	};
	let Opf = zip_text(&mut Zip, &OpfPath).context("the book's package file is missing")?;
	let D = xml(&Opf)?;
	let Title = D.descendants().find(|N| is_el(*N, "title")).and_then(|N| N.text()).map(|S| S.trim().to_string()).unwrap_or_default();
	let mut Manifest: HashMap<String, (String, String)> = HashMap::new();
	for It in D.descendants().filter(|N| is_el(*N, "item")) {
		if let (Some(Id), Some(Href)) = (attr(It, "id"), attr(It, "href")) {
			Manifest.insert(Id.to_string(), (Href.to_string(), attr(It, "media-type").unwrap_or("").to_string()));
		}
	}
	let mut Chapters: Vec<String> = Vec::new();
	for R in D.descendants().filter(|N| is_el(*N, "itemref")) {
		if attr(R, "linear") == Some("no") {
			continue;
		}
		if let Some((Href, Mt)) = attr(R, "idref").and_then(|Id| Manifest.get(Id)) {
			if Mt.contains("html") || Mt.contains("xml") {
				Chapters.push(resolve_in_zip(&OpfPath, Href));
			}
		}
	}
	if Chapters.is_empty() {
		bail!("the book has no chapters");
	}
	let mut Blocks = Vec::new();
	let mut Lost = Lost::default();
	for Ch in &Chapters {
		let Some(Bytes) = zip_read(&mut Zip, Ch) else { continue };
		let Text = crate::text::decode_text(&Bytes);
		let Tree = parse_html(&Text);
		let mut Cx = HtmlCx { pictures: Pictures::Zip { zip: &mut Zip, file: Ch.clone() }, lost: Lost::default() };
		let mut Chunk = Vec::new();
		html_blocks(&Tree, &mut Chunk, &Style::default(), false, &mut Cx);
		let L = Cx.lost;
		Lost.pictures += L.pictures;
		Lost.remote_pictures += L.remote_pictures;
		Lost.footnotes |= L.footnotes;
		Lost.other.extend(L.other);
		Blocks.extend(Chunk);
	}
	Ok(Document { title: Title, blocks: Blocks, notes: Lost.into_notes(), ..Document::default() })

}

struct OdtCx {
	zip: Zip,
	text_styles: HashMap<String, (bool, bool, bool)>,
	code_styles: Vec<String>,
	list_styles: HashMap<String, bool>,
	lost: Lost,
}

pub fn odt(Bytes: &[u8]) -> anyhow::Result<Document> {

	let Zip = open_zip(Bytes)?;
	let mut Cx = OdtCx { zip: Zip, text_styles: HashMap::new(), code_styles: Vec::new(), list_styles: HashMap::new(), lost: Lost::default() };
	let Content = zip_text(&mut Cx.zip, "content.xml").context("this is not an OpenDocument text (content.xml is missing)")?;
	if zip_text(&mut Cx.zip, "META-INF/manifest.xml").is_some_and(|M| M.contains("manifest:encryption-data")) {
		bail!("the document is protected with a password");
	}
	let Doc = xml(&Content)?;
	let mut StyleDocs = vec![Content.clone()];
	if let Some(S) = zip_text(&mut Cx.zip, "styles.xml") {
		StyleDocs.push(S);
	}
	for Text in &StyleDocs {
		let Ok(D) = xml(Text) else { continue };
		for St in D.descendants().filter(|N| is_el(*N, "style")) {
			let Name = attr(St, "name").unwrap_or("").to_string();
			let Props = St.children().find(|C| is_el(*C, "text-properties"));
			let Bold = Props.and_then(|P| attr(P, "font-weight")).is_some_and(|V| V == "bold" || V.parse::<u32>().is_ok_and(|W| W >= 600));
			let Italic = Props.and_then(|P| attr(P, "font-style")).is_some_and(|V| V == "italic" || V == "oblique");
			let Font = Props.and_then(|P| attr(P, "font-name")).unwrap_or("").to_ascii_lowercase();
			let Code = Font.contains("mono") || Font.contains("courier") || Font.contains("consolas");
			let Lname = Name.to_ascii_lowercase();
			if attr(St, "family") == Some("paragraph") && (Code || Lname.contains("preformatted") || Lname.contains("source")) {
				Cx.code_styles.push(Name.clone());
			}
			Cx.text_styles.insert(Name, (Bold, Italic, Code));
		}
		for Ls in D.descendants().filter(|N| is_el(*N, "list-style")) {
			let Name = attr(Ls, "name").unwrap_or("").to_string();
			let Ordered = Ls.children().find(|C| C.is_element()).is_some_and(|C| C.tag_name().name() == "list-level-style-number");
			Cx.list_styles.insert(Name, Ordered);
		}
	}
	let Landscape = StyleDocs.iter().any(|Text| {
		xml(Text).is_ok_and(|D| {
			D.descendants().filter(|N| is_el(*N, "page-layout-properties")).any(|P| {
				let Side = |Name: &str| attr(P, Name).and_then(|V| V.trim().trim_end_matches(|C: char| C.is_ascii_alphabetic()).parse::<f64>().ok());
				attr(P, "print-orientation") == Some("landscape") || matches!((Side("page-width"), Side("page-height")), (Some(W), Some(h)) if W > h)
			})
		})
	});
	let Body = Doc.descendants().find(|N| is_el(*N, "text")).context("the document has no text")?;
	let mut Blocks = Vec::new();
	odt_blocks(Body, &mut Blocks, None, &mut Cx);
	let Title = zip_text(&mut Cx.zip, "meta.xml").and_then(|T| xml(&T).ok().and_then(|D| D.descendants().find(|N| is_el(*N, "title")).and_then(|N| N.text().map(|S| S.trim().to_string())))).unwrap_or_default();
	Ok(Document { title: Title, blocks: Blocks, landscape: Landscape, notes: Cx.lost.into_notes() })

}

fn odt_blocks(Parent: roxmltree::Node<'_, '_>, Out: &mut Vec<Block>, ListStyle: Option<&str>, Cx: &mut OdtCx) {
	for N in Parent.children().filter(|N| N.is_element()) {
		match N.tag_name().name() {
			"h" => {
				let Level = attr(N, "outline-level").and_then(|V| V.parse::<u8>().ok()).unwrap_or(1).clamp(1, 6);
				let mut Spans = Vec::new();
				let mut Images = Vec::new();
				odt_inline(N, &Style::default(), &mut Spans, &mut Images, Cx);
				let Spans = tidy_spans(Spans);
				if !spans_blank(&Spans) {
					Out.push(Block::Heading(Level, Spans));
				}
			}
			"p" => {
				let mut Spans = Vec::new();
				let mut Images = Vec::new();
				odt_inline(N, &Style::default(), &mut Spans, &mut Images, Cx);
				let Spans = tidy_spans(Spans);
				let Code = attr(N, "style-name").is_some_and(|S| Cx.code_styles.iter().any(|C| C == S));
				if !spans_blank(&Spans) {
					if Code {
						let Text: String = Spans.iter().map(|S| S.text.as_str()).collect();
						match Out.last_mut() {
							Some(Block::Code(Prev)) => {
								Prev.push('\n');
								Prev.push_str(&Text);
							}
							_ => Out.push(Block::Code(Text)),
						}
					} else {
						Out.push(Block::Para(Spans));
					}
				}
				Out.extend(Images.into_iter().map(Block::Image));
			}
			"list" => {
				let Style = attr(N, "style-name").or(ListStyle);
				let Ordered = Style.and_then(|S| Cx.list_styles.get(S)).copied().unwrap_or(false);
				let mut Items = Vec::new();
				for Li in N.children().filter(|C| is_el(*C, "list-item") || is_el(*C, "list-header")) {
					let mut Inner = Vec::new();
					odt_blocks(Li, &mut Inner, Style, Cx);
					Items.push(Inner);
				}
				if !Items.is_empty() {
					Out.push(Block::List { ordered: Ordered, start: 1, items: Items });
				}
			}
			"table" => {
				let mut Rows = Vec::new();
				for Tr in N.descendants().filter(|C| is_el(*C, "table-row")) {
					if Tr.ancestors().filter(|A| is_el(*A, "table")).count() > 1 {
						continue;
					}
					let mut Cells = Vec::new();
					for Tc in Tr.children().filter(|C| is_el(*C, "table-cell")) {
						let mut Inner = Vec::new();
						odt_blocks(Tc, &mut Inner, None, Cx);
						Cells.push(tidy_spans(flatten(Inner)));
					}
					if !Cells.is_empty() {
						Rows.push(Cells);
					}
				}
				let Header = N.children().any(|C| is_el(C, "table-header-rows"));
				if !Rows.is_empty() {
					Out.push(Block::Table { rows: Rows, header: Header });
				}
			}
			"section" | "table-of-content" | "index-body" | "table-header-rows" | "table-rows" | "frame" => odt_blocks(N, Out, ListStyle, Cx),
			_ => {}
		}
	}
}

fn odt_inline(Parent: roxmltree::Node<'_, '_>, Style: &Style, Spans: &mut Vec<Span>, Images: &mut Vec<Image>, Cx: &mut OdtCx) {
	for N in Parent.children() {
		if N.is_text() {
			if let Some(T) = N.text() {
				Spans.push(Style.span(&collapse_ws(T)));
			}
			continue;
		}
		if !N.is_element() {
			continue;
		}
		match N.tag_name().name() {
			"span" => {
				let mut S = Style.clone();
				if let Some(&(B, I, C)) = attr(N, "style-name").and_then(|Name| Cx.text_styles.get(Name)) {
					S.bold |= B;
					S.italic |= I;
					S.code |= C;
				}
				odt_inline(N, &S, Spans, Images, Cx);
			}
			"a" => {
				let mut S = Style.clone();
				S.link = attr(N, "href").filter(|H| !H.starts_with('#')).map(String::from);
				odt_inline(N, &S, Spans, Images, Cx);
			}
			"s" => Spans.push(Style.span(&" ".repeat(attr(N, "c").and_then(|C| C.parse().ok()).unwrap_or(1).min(1000)))),
			"tab" => Spans.push(Style.span("    ")),
			"line-break" => Spans.push(Span::line_break()),
			"note" => Cx.lost.footnotes = true,
			"image" => {
				if let Some(Href) = attr(N, "href") {
					let Alt = Parent.parent().and_then(|F| F.children().find(|C| is_el(*C, "desc"))).and_then(|D| D.text()).unwrap_or("");
					match zip_read(&mut Cx.zip, Href.trim_start_matches("./")).and_then(|B| image_from_bytes(B, Alt)) {
						Some(Img) => Images.push(Img),
						None => Cx.lost.pictures += 1,
					}
				}
			}
			"frame" | "custom-shape" | "text-box" => {
				if N.tag_name().name() == "text-box" || N.tag_name().name() == "custom-shape" {
					Cx.lost.other("the text of text boxes and shapes is not carried");
				}
				odt_inline(N, Style, Spans, Images, Cx);
			}
			"bookmark" | "bookmark-start" | "bookmark-end" | "annotation" | "annotation-end" | "soft-page-break" | "tracked-changes" => {}
			_ => odt_inline(N, Style, Spans, Images, Cx),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::doc::spans_text;

	#[test]
	fn a_picture_on_a_server_is_not_fetched() {
		for Src in ["\\\\server\\share\\a.png", "file:///\\\\server\\share\\a.png", "/\\server/share/a.png", "%5C%5Cserver%5Cshare%5Ca.png", "file://///server/share/a.png"] {
			let mut Lost = Lost::default();
			assert!(load_picture(Src, "", Some(Path::new("C:/none")), &mut Lost).is_none());
			assert_eq!((Lost.remote_pictures, Lost.pictures), (1, 0), "{Src}");
		}
	}

	#[test]
	fn plain_text_keeps_lines_and_paragraphs() {

		let D = plain("one\ntwo\n\n\nthree\t4\r\n");
		assert_eq!(D.blocks.len(), 2);
		let Block::Para(P) = &D.blocks[0] else { panic!() };
		assert_eq!(spans_text(P), "one\n\ntwo".replace("\n\n", "\n"));
		let Block::Para(P) = &D.blocks[1] else { panic!() };
		assert_eq!(spans_text(P), "three    4");

	}

	#[test]
	fn markdown_is_read_into_blocks() {

		let D = markdown("# Title\n\nSome **bold** and *it* and `code` [link](http://x.y).\n\n- a\n- b\n  1. deep\n\n```\nfn x() {}\n```\n\n> quote\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n", None);
		assert!(matches!(&D.blocks[0], Block::Heading(1, s) if spans_text(s) == "Title"));
		let Block::Para(P) = &D.blocks[1] else { panic!("{:?}", D.blocks) };
		assert!(P.iter().any(|s| s.bold && s.text == "bold"));
		assert!(P.iter().any(|s| s.italic && s.text == "it"));
		assert!(P.iter().any(|s| s.code && s.text == "code"));
		assert!(P.iter().any(|s| s.link.as_deref() == Some("http://x.y") && s.text == "link"));
		let Block::List { ordered: false, items: Items, .. } = &D.blocks[2] else { panic!() };
		assert_eq!(Items.len(), 2);
		assert!(matches!(Items[1].last(), Some(Block::List { ordered: true, .. })), "a nested list");
		assert!(matches!(&D.blocks[3], Block::Code(c) if c == "fn x() {}"));
		assert!(matches!(&D.blocks[4], Block::Quote(_)));
		assert!(matches!(&D.blocks[5], Block::Table { rows, header: true } if rows.len() == 2 && rows[1].len() == 2));
		assert!(matches!(&D.blocks[6], Block::Rule));

	}

	#[test]
	fn html_is_read_leniently() {

		let D = html("<html><head><title>T</title><style>p{}</style></head><body><h2>Head &amp; Co</h2><p>one <b>two</b><br>three<p>next<ul><li>a<li>b<ul><li>c</ul></ul><pre>x  y\n z</pre><table><tr><th>h<th>i<tr><td>1<td>2</table><script>alert(1)</script></body></html>", None);
		assert!(matches!(&D.blocks[0], Block::Heading(2, s) if spans_text(s) == "Head & Co"));
		let Block::Para(P) = &D.blocks[1] else { panic!("{:?}", D.blocks) };
		assert_eq!(spans_text(P), "one two\nthree");
		assert!(matches!(&D.blocks[2], Block::Para(s) if spans_text(s) == "next"));
		let Block::List { items: Items, .. } = &D.blocks[3] else { panic!("{:?}", D.blocks) };
		assert_eq!(Items.len(), 2, "li without end tags");
		assert!(matches!(Items[1].last(), Some(Block::List { .. })));
		assert!(matches!(&D.blocks[4], Block::Code(c) if c == "x  y\n z"));
		assert!(matches!(&D.blocks[5], Block::Table { rows, header: true } if rows.len() == 2));
		assert_eq!(D.blocks.len(), 6, "no script text");

	}

	#[test]
	fn base64_round_trips_and_resolves_paths() {

		for S in [&b""[..], b"a", b"ab", b"abc", b"abcd", &[0, 255, 128, 7]] {
			assert_eq!(base64_decode(&base64_encode(S)).unwrap(), S);
		}
		assert_eq!(resolve_in_zip("OEBPS/text/c1.xhtml", "../img/a%20b.png#x"), "OEBPS/img/a b.png");
		assert_eq!(resolve_in_zip("content.opf", "x/y.html"), "x/y.html");

	}

	#[test]
	fn a_docx_with_styled_lists_footnotes_and_headers_says_what_it_leaves_out() {

		use std::io::Write;
		let W = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
		let mut Z = zip::ZipWriter::new(Cursor::new(Vec::new()));
		let O = zip::write::SimpleFileOptions::default();
		let mut Put = |N: &str, D: String| {
			Z.start_file(N, O).unwrap();
			Z.write_all(D.as_bytes()).unwrap();
		};
		Put("word/document.xml", format!("<w:document {W}><w:body><w:p><w:pPr><w:pStyle w:val=\"ListBullet\"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val=\"ListBullet\"/></w:pPr><w:r><w:t>two</w:t></w:r></w:p><w:p><w:r><w:t>plain</w:t></w:r></w:p></w:body></w:document>"));
		Put("word/styles.xml", format!("<w:styles {W}><w:style w:type=\"paragraph\" w:styleId=\"ListBullet\"><w:name w:val=\"List Bullet\"/><w:pPr><w:numPr><w:numId w:val=\"3\"/></w:numPr></w:pPr></w:style></w:styles>"));
		Put("word/numbering.xml", format!("<w:numbering {W}><w:abstractNum w:abstractNumId=\"7\"><w:lvl w:ilvl=\"0\"><w:numFmt w:val=\"bullet\"/></w:lvl></w:abstractNum><w:num w:numId=\"3\"><w:abstractNumId w:val=\"7\"/></w:num></w:numbering>"));
		Put("word/footnotes.xml", format!("<w:footnotes {W}><w:footnote w:type=\"separator\" w:id=\"-1\"><w:p/></w:footnote><w:footnote w:id=\"1\"><w:p><w:r><w:t>a note</w:t></w:r></w:p></w:footnote></w:footnotes>"));
		Put("word/header1.xml", format!("<w:hdr {W}><w:p><w:r><w:t>Company</w:t></w:r></w:p></w:hdr>"));
		let D = docx(&Z.finish().unwrap().into_inner()).unwrap();
		assert!(matches!(&D.blocks[0], Block::List { ordered: false, items, .. } if items.len() == 2));
		assert!(matches!(&D.blocks[1], Block::Para(_)));
		assert_eq!(D.notes, ["footnotes and endnotes are not carried", "headers and footers are not carried"]);

	}
}

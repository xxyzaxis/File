use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{Cursor, Read as _, Write as _};

use crate::doc::{Block, Document, Image, Span};
use crate::doc_read::base64_encode;
use crate::text::{escape_html, page};

fn noun(N: usize) -> String {
	if N == 1 { "1 picture is".to_string() } else { format!("{N} pictures are") }
}

fn plain_spans(Spans: &[Span]) -> String {

	let mut Out = String::new();
	for S in Spans {
		Out.push_str(&S.text);
		if let Some(Url) = &S.link {
			let Bare = Url.trim_start_matches("mailto:");
			if S.text.trim() != Bare && !Url.starts_with('#') {
				let _ = write!(Out, " ({Url})");
			}
		}
	}
	Out

}

pub fn txt(Doc: &Document, Notes: &mut Vec<String>) -> String {

	let mut Pictures = 0;
	let Lines = txt_lines(&Doc.blocks, &mut Pictures, false);
	if Pictures > 0 {
		Notes.push(format!("{} not carried into plain text", noun(Pictures)));
	}
	let mut Out = Lines.join("\n");
	Out.push('\n');
	Out

}

fn txt_lines(Blocks: &[Block], Pictures: &mut usize, Tight: bool) -> Vec<String> {

	let mut Out: Vec<String> = Vec::new();
	for B in Blocks {
		let Lines: Vec<String> = match B {
			Block::Heading(_, S) | Block::Para(S) => plain_spans(S).split('\n').map(String::from).collect(),
			Block::Code(C) => C.split('\n').map(|L| format!("    {L}")).collect(),
			Block::Quote(Inner) => txt_lines(Inner, Pictures, false).into_iter().map(|L| format!("> {L}")).collect(),
			Block::Rule => vec!["----------".to_string()],
			Block::Image(Img) => {
				*Pictures += 1;
				if Img.alt.is_empty() { Vec::new() } else { vec![format!("[{}]", Img.alt)] }
			}
			Block::Table { rows: Rows, .. } => Rows.iter().map(|R| R.iter().map(|C| plain_spans(C).replace('\n', " ")).collect::<Vec<_>>().join("\t")).collect(),
			Block::List { ordered: Ordered, start: Start, items: Items } => {
				let mut V = Vec::new();
				for (N, Item) in Items.iter().enumerate() {
					let Marker = if *Ordered { format!("{}. ", *Start as usize + N) } else { "- ".to_string() };
					let Inner = txt_lines(Item, Pictures, true);
					for (J, L) in Inner.into_iter().enumerate() {
						V.push(if J == 0 { format!("{Marker}{L}") } else if L.is_empty() { L } else { format!("{}{L}", " ".repeat(Marker.len())) });
					}
					if Item.is_empty() {
						V.push(Marker.trim_end().to_string());
					}
				}
				V
			}
		};
		if Lines.is_empty() {
			continue;
		}
		if !Out.is_empty() && !(Tight && matches!(B, Block::List { .. })) {
			Out.push(String::new());
		}
		Out.extend(Lines);
	}
	Out

}

fn md_escape(Text: &str) -> String {

	let mut Out = String::with_capacity(Text.len() + 8);
	for C in Text.chars() {
		if matches!(C, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '~') {
			Out.push('\\');
		}
		Out.push(C);
	}
	Out

}

fn md_escape_start(Line: &str) -> String {

	let Lead = Line.len() - Line.trim_start().len();
	let (Pad, Rest) = Line.split_at(Lead);
	let Digits = Rest.chars().take_while(char::is_ascii_digit).count();
	let Rest = if Rest.starts_with(['#', '-', '+', '=']) {
		format!("\\{Rest}")
	} else if Digits > 0 && Rest[Digits..].starts_with(['.', ')']) {
		format!("{}\\{}", &Rest[..Digits], &Rest[Digits..])
	} else {
		Rest.to_string()
	};
	let Pad = if Lead >= 4 { Pad.replace(' ', "&#32;") } else { Pad.to_string() };
	format!("{Pad}{Rest}")

}

fn md_span(S: &Span) -> String {

	if S.text == "\n" {
		return "\\\n".to_string();
	}
	let (Lead, Core, Trail) = {
		let T = S.text.trim_matches(|C: char| C == ' ' || C == '\t');
		let Lead = &S.text[..S.text.len() - S.text.trim_start_matches([' ', '\t']).len()];
		let Trail = &S.text[S.text.trim_end_matches([' ', '\t']).len()..];
		(Lead.to_string(), T.to_string(), if T.is_empty() { String::new() } else { Trail.to_string() })
	};
	if Core.is_empty() {
		return S.text.clone();
	}
	let mut Body = if S.code {
		let Longest = Core.split(|C| C != '`').map(str::len).max().unwrap_or(0);
		let Fence = "`".repeat(Longest + 1);
		let Pad = if Core.starts_with('`') || Core.ends_with('`') { " " } else { "" };
		format!("{Fence}{Pad}{}{Pad}{Fence}", Core.replace('\n', " "))
	} else {
		md_escape(&Core).replace('\n', "\\\n")
	};
	if S.bold && S.italic {
		Body = format!("***{Body}***");
	} else if S.bold {
		Body = format!("**{Body}**");
	} else if S.italic {
		Body = format!("*{Body}*");
	}
	if let Some(Url) = &S.link {
		let Url = if Url.contains([' ', '(', ')']) { format!("<{}>", Url.replace('>', "%3E")) } else { Url.clone() };
		Body = format!("[{Body}]({Url})");
	}
	format!("{Lead}{Body}{Trail}")

}

fn md_spans(Spans: &[Span]) -> String {
	Spans.iter().map(md_span).collect()
}

pub fn markdown(Doc: &Document, Notes: &mut Vec<String>) -> String {

	let mut Pictures = 0;
	let Lines = md_lines(&Doc.blocks, &mut Pictures, false);
	if Pictures > 0 {
		Notes.push(format!("{} not carried into Markdown", noun(Pictures)));
	}
	let mut Out = Lines.join("\n");
	Out.push('\n');
	Out

}

fn md_lines(Blocks: &[Block], Pictures: &mut usize, Tight: bool) -> Vec<String> {

	let mut Out: Vec<String> = Vec::new();
	for B in Blocks {
		let Lines: Vec<String> = match B {
			Block::Heading(Level, S) => vec![format!("{} {}", "#".repeat((*Level).clamp(1, 6) as usize), md_spans(S).replace("\\\n", " ").replace('\n', " "))],
			Block::Para(S) => md_spans(S).split('\n').enumerate().map(|(I, L)| if I == 0 || L.is_empty() { md_escape_start(L) } else { md_escape_start(L) }).collect(),
			Block::Code(C) => {
				let Longest = C.lines().map(|L| L.chars().take_while(|&Ch| Ch == '`').count()).max().unwrap_or(0);
				let Fence = "`".repeat(Longest.max(2) + 1);
				let mut V = vec![Fence.clone()];
				V.extend(C.split('\n').map(String::from));
				V.push(Fence);
				V
			}
			Block::Quote(Inner) => md_lines(Inner, Pictures, false).into_iter().map(|L| if L.is_empty() { ">".to_string() } else { format!("> {L}") }).collect(),
			Block::Rule => vec!["---".to_string()],
			Block::Image(Img) => {
				*Pictures += 1;
				if Img.alt.is_empty() { Vec::new() } else { vec![format!("*[{}]*", md_escape(&Img.alt))] }
			}
			Block::Table { rows: Rows, .. } => {
				let Cols = Rows.iter().map(Vec::len).max().unwrap_or(0);
				let Cell = |R: &Vec<Vec<Span>>, I: usize| R.get(I).map(|C| md_spans(C).replace("\\\n", "<br>").replace('\n', "<br>")).unwrap_or_default();
				let mut V = Vec::new();
				for (Ri, R) in Rows.iter().enumerate() {
					V.push(format!("| {} |", (0..Cols).map(|I| Cell(R, I)).collect::<Vec<_>>().join(" | ")));
					if Ri == 0 {
						V.push(format!("|{}|", vec![" --- "; Cols].join("|")));
					}
				}
				V
			}
			Block::List { ordered: Ordered, start: Start, items: Items } => {
				let mut V = Vec::new();
				for (N, Item) in Items.iter().enumerate() {
					let Marker = if *Ordered { format!("{}. ", *Start as usize + N) } else { "- ".to_string() };
					let mut Inner = md_lines(Item, Pictures, true);
					if Inner.is_empty() {
						Inner.push(String::new());
					}
					for (J, L) in Inner.into_iter().enumerate() {
						V.push(if J == 0 { format!("{Marker}{L}") } else if L.is_empty() { L } else { format!("{}{L}", " ".repeat(Marker.len())) });
					}
				}
				V
			}
		};
		if Lines.is_empty() {
			continue;
		}
		if !Out.is_empty() && !(Tight && matches!(B, Block::List { .. })) {
			Out.push(String::new());
		}
		Out.extend(Lines);
	}
	Out

}

fn safe_href(Url: &str) -> bool {

	let Low = Url.trim().to_ascii_lowercase();
	!Low.starts_with("javascript:") && !Low.starts_with("data:") && !Low.starts_with("vbscript:")

}

fn html_spans(Spans: &[Span]) -> String {

	let mut Out = String::new();
	for S in Spans {
		if S.text == "\n" {
			Out.push_str("<br>\n");
			continue;
		}
		let mut T = escape_html(&S.text).replace('\n', "<br>\n");
		if S.code {
			T = format!("<code>{T}</code>");
		}
		if S.italic {
			T = format!("<em>{T}</em>");
		}
		if S.bold {
			T = format!("<strong>{T}</strong>");
		}
		if let Some(Url) = S.link.as_ref().filter(|U| safe_href(U)) {
			T = format!("<a href=\"{}\">{T}</a>", escape_html(Url));
		}
		Out.push_str(&T);
	}
	Out

}

fn html_blocks(Blocks: &[Block], Out: &mut String) {
	for B in Blocks {
		match B {
			Block::Heading(L, S) => {
				let L = (*L).clamp(1, 6);
				let _ = writeln!(Out, "<h{L}>{}</h{L}>", html_spans(S));
			}
			Block::Para(S) => {
				let _ = writeln!(Out, "<p>{}</p>", html_spans(S));
			}
			Block::Code(C) => {
				let _ = writeln!(Out, "<pre><code>{}</code></pre>", escape_html(C));
			}
			Block::Quote(Inner) => {
				Out.push_str("<blockquote>\n");
				html_blocks(Inner, Out);
				Out.push_str("</blockquote>\n");
			}
			Block::Rule => Out.push_str("<hr>\n"),
			Block::Image(Img) => {
				let _ = writeln!(
					Out,
					"<p><img src=\"data:image/{};base64,{}\" alt=\"{}\" width=\"{}\" height=\"{}\"></p>",
					if Img.ext == "jpg" { "jpeg" } else { "png" },
					base64_encode(&Img.data),
					escape_html(&Img.alt),
					Img.width,
					Img.height
				);
			}
			Block::Table { rows: Rows, header: Header } => {
				Out.push_str("<table>\n");
				for (I, R) in Rows.iter().enumerate() {
					let Th = *Header && I == 0;
					if Th {
						Out.push_str("<thead>\n");
					} else if I == usize::from(*Header) {
						Out.push_str("<tbody>\n");
					}
					Out.push_str("<tr>");
					for C in R {
						let Tag = if Th { "th" } else { "td" };
						let _ = write!(Out, "<{Tag}>{}</{Tag}>", html_spans(C));
					}
					Out.push_str("</tr>\n");
					if Th {
						Out.push_str("</thead>\n");
					}
				}
				if Rows.len() > usize::from(*Header) {
					Out.push_str("</tbody>\n");
				}
				Out.push_str("</table>\n");
			}
			Block::List { ordered: Ordered, start: Start, items: Items } => {
				let Tag = if *Ordered { "ol" } else { "ul" };
				if *Ordered && *Start != 1 {
					let _ = writeln!(Out, "<ol start=\"{Start}\">");
				} else {
					let _ = writeln!(Out, "<{Tag}>");
				}
				for Item in Items {
					Out.push_str("<li>");
					match Item.as_slice() {
						[Block::Para(S)] => Out.push_str(&html_spans(S)),
						_ => {
							Out.push('\n');
							html_blocks(Item, Out);
						}
					}
					Out.push_str("</li>\n");
				}
				let _ = writeln!(Out, "</{Tag}>");
			}
		}
	}
}

pub fn html(Doc: &Document) -> String {

	let mut Body = String::new();
	html_blocks(&Doc.blocks, &mut Body);
	page(&Doc.title, &Body)

}

fn xml_esc(S: &str) -> String {

	let mut Out = String::with_capacity(S.len());
	for C in S.chars() {
		match C {
			'&' => Out.push_str("&amp;"),
			'<' => Out.push_str("&lt;"),
			'>' => Out.push_str("&gt;"),
			'"' => Out.push_str("&quot;"),
			C if (C as u32) < 0x20 && !matches!(C, '\t' | '\n' | '\r') => {}
			C if matches!(C as u32, 0xFFFE | 0xFFFF) => {}
			C => Out.push(C),
		}
	}
	Out

}

struct DocxOut {
	rels: Vec<(String, String, bool)>,
	media: Vec<(String, Vec<u8>)>,
	nums: Vec<(u32, u32, u32)>,
	next_rel: u32,
	next_num: u32,
	next_doc_pr: u32,
}

impl DocxOut {
	fn rel(&mut self, Target: String, External: bool) -> String {

		if let Some((Id, ..)) = self.rels.iter().find(|(_, T, E)| *T == Target && *E == External) {
			return Id.clone();
		}
		let Id = format!("rId{}", self.next_rel + 10);
		self.next_rel += 1;
		self.rels.push((Id.clone(), Target, External));
		Id

	}

	fn run(&mut self, S: &Span, ExtraBold: bool, Out: &mut String) {

		if S.text == "\n" {
			Out.push_str("<w:r><w:br/></w:r>");
			return;
		}
		let mut Props = String::new();
		if S.link.is_some() {
			Props.push_str("<w:rStyle w:val=\"Hyperlink\"/>");
		}
		if S.code {
			Props.push_str("<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\" w:cs=\"Consolas\"/>");
		}
		if S.bold || ExtraBold {
			Props.push_str("<w:b/>");
		}
		if S.italic {
			Props.push_str("<w:i/>");
		}
		if S.code {
			Props.push_str("<w:sz w:val=\"20\"/>");
		}
		let Rpr = if Props.is_empty() { String::new() } else { format!("<w:rPr>{Props}</w:rPr>") };
		let mut Run = String::new();
		for (I, Line) in S.text.split('\n').enumerate() {
			if I > 0 {
				Run.push_str("<w:br/>");
			}
			let _ = write!(Run, "<w:t xml:space=\"preserve\">{}</w:t>", xml_esc(Line));
		}
		let Run = format!("<w:r>{Rpr}{Run}</w:r>");
		match S.link.as_ref().filter(|U| safe_href(U) && !U.starts_with('#')) {
			Some(Url) => {
				let Id = self.rel(Url.clone(), true);
				let _ = write!(Out, "<w:hyperlink r:id=\"{Id}\">{Run}</w:hyperlink>");
			}
			None => Out.push_str(&Run),
		}

	}

	fn para(&mut self, Spans: &[Span], Ppr: &str, Bold: bool, Out: &mut String) {

		Out.push_str("<w:p>");
		if !Ppr.is_empty() {
			let _ = write!(Out, "<w:pPr>{Ppr}</w:pPr>");
		}
		for S in Spans {
			self.run(S, Bold, Out);
		}
		Out.push_str("</w:p>");

	}

	fn image(&mut self, Img: &Image, Indent: u32, Out: &mut String) {

		let N = self.media.len() + 1;
		let Name = format!("media/image{N}.{}", Img.ext);
		let Id = self.rel(Name.clone(), false);
		self.media.push((format!("word/{Name}"), Img.data.clone()));
		let MaxW = 5_760_000u64;
		let (mut W, mut H) = (Img.width as u64 * 9525, Img.height as u64 * 9525);
		if W > MaxW {
			H = H * MaxW / W;
			W = MaxW;
		}
		let (W, H) = (W.max(9525), H.max(9525));
		self.next_doc_pr += 1;
		let Pid = self.next_doc_pr;
		let Ind = if Indent > 0 { format!("<w:pPr><w:ind w:left=\"{Indent}\"/></w:pPr>") } else { String::new() };
		let _ = write!(
			Out,
			"<w:p>{Ind}<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{W}\" cy=\"{H}\"/><wp:docPr id=\"{Pid}\" name=\"Picture {Pid}\" descr=\"{}\"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect=\"1\"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"{Pid}\" name=\"image{N}.{}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"{Id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{W}\" cy=\"{H}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>",
			xml_esc(&Img.alt),
			Img.ext
		);

	}

	fn blocks(&mut self, Blocks: &[Block], Indent: u32, Quote: bool, Num: Option<(u32, u32)>, Out: &mut String) {

		let Ind = |Extra: u32| if Indent + Extra > 0 { format!("<w:ind w:left=\"{}\"/>", Indent + Extra) } else { String::new() };
		for B in Blocks {
			match B {
				Block::Heading(L, S) => {
					let L = (*L).clamp(1, 6);
					self.para(S, &format!("<w:pStyle w:val=\"Heading{L}\"/>{}", Ind(0)), false, Out);
				}
				Block::Para(S) => {
					let Style = if Quote { "<w:pStyle w:val=\"Quote\"/>" } else { "" };
					self.para(S, &format!("{Style}{}", Ind(0)), false, Out);
				}
				Block::Code(C) => {
					for Line in C.split('\n') {
						let span = Span { text: Line.to_string(), code: true, ..Span::default() };
						self.para(std::slice::from_ref(&span), &format!("<w:pStyle w:val=\"Code\"/>{}", Ind(0)), false, Out);
					}
				}
				Block::Quote(Inner) => self.blocks(Inner, Indent + 540, true, Num, Out),
				Block::Rule => Out.push_str("<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"A6A6A6\"/></w:pBdr></w:pPr></w:p>"),
				Block::Image(Img) => self.image(Img, Indent, Out),
				Block::Table { rows: Rows, header: Header } => self.table(Rows, *Header, Out),
				Block::List { ordered: Ordered, start: Start, items: Items } => {
					let Depth = Num.map_or(0, |(_, D)| D + 1);
					let NumId = if *Ordered {
						match Num {
							Some((Id, _)) if Id != 1 => Id,
							_ => {
								self.next_num += 1;
								let Id = self.next_num + 1;
								self.nums.push((Id, *Start, Depth.min(8)));
								Id
							}
						}
					} else {
						1
					};
					for Item in Items {
						let mut First = true;
						if Item.is_empty() {
							self.para(&[], &format!("<w:pStyle w:val=\"ListParagraph\"/><w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{NumId}\"/></w:numPr>", Depth.min(8)), false, Out);
						}
						for Blk in Item {
							match Blk {
								Block::Para(S) if First => {
									self.para(S, &format!("<w:pStyle w:val=\"ListParagraph\"/><w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{NumId}\"/></w:numPr>", Depth.min(8)), false, Out);
								}
								Block::List { .. } => self.blocks(std::slice::from_ref(Blk), Indent, Quote, Some((NumId, Depth)), Out),
								Other => {
									let Under = Indent + 360 * (Depth + 1) + 360;
									self.blocks(std::slice::from_ref(Other), Under, Quote, Num, Out);
								}
							}
							First = false;
						}
					}
				}
			}
		}

	}

	fn table(&mut self, Rows: &[Vec<Vec<Span>>], Header: bool, Out: &mut String) {

		let Cols = Rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
		Out.push_str("<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"0\" w:type=\"auto\"/><w:tblLook w:val=\"04A0\"/></w:tblPr><w:tblGrid>");
		for _ in 0..Cols {
			Out.push_str("<w:gridCol w:w=\"2000\"/>");
		}
		Out.push_str("</w:tblGrid>");
		for (Ri, Row) in Rows.iter().enumerate() {
			let Head = Header && Ri == 0;
			Out.push_str("<w:tr>");
			if Head {
				Out.push_str("<w:trPr><w:tblHeader/></w:trPr>");
			}
			for Ci in 0..Cols {
				let Shade = if Head { "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"E7E6E6\"/>" } else { "" };
				let _ = write!(Out, "<w:tc><w:tcPr><w:tcW w:w=\"0\" w:type=\"auto\"/>{Shade}</w:tcPr>");
				let Empty = Vec::new();
				let Cell = Row.get(Ci).unwrap_or(&Empty);
				self.para(Cell, "<w:spacing w:before=\"40\" w:after=\"40\"/>", Head, Out);
				Out.push_str("</w:tc>");
			}
			Out.push_str("</w:tr>");
		}
		Out.push_str("</w:tbl><w:p/>");

	}
}

fn docx_numbering(Nums: &[(u32, u32, u32)]) -> String {

	let mut S = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:numbering xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">");
	S.push_str("<w:abstractNum w:abstractNumId=\"0\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
	for L in 0..9u32 {
		let Marker = ["\u{2022}", "\u{25E6}", "\u{25AA}"][L as usize % 3];
		let _ = write!(
			S,
			"<w:lvl w:ilvl=\"{L}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"{Marker}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
			720 + 360 * L
		);
	}
	S.push_str("</w:abstractNum><w:abstractNum w:abstractNumId=\"1\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
	for L in 0..9u32 {
		let Fmt = ["decimal", "lowerLetter", "lowerRoman"][L as usize % 3];
		let _ = write!(
			S,
			"<w:lvl w:ilvl=\"{L}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{Fmt}\"/><w:lvlText w:val=\"%{}.\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
			L + 1,
			720 + 360 * L
		);
	}
	S.push_str("</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>");
	for (Id, Start, Level) in Nums {
		let _ = write!(S, "<w:num w:numId=\"{Id}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"{Level}\"><w:startOverride w:val=\"{Start}\"/></w:lvlOverride></w:num>");
	}
	S.push_str("</w:numbering>");
	S

}

struct DocxTemplate {
	styles: String,
	theme: Option<Vec<u8>>,
	font_table: Option<Vec<u8>>,
	page: HashMap<String, String>,
}

const MAX_TEMPLATE_PART: u64 = 64 * 1024 * 1024;

impl DocxTemplate {
	fn read(Bytes: &[u8]) -> anyhow::Result<Self> {

		let mut Zip = zip::ZipArchive::new(Cursor::new(Bytes.to_vec())).map_err(|_| anyhow::anyhow!("the DOCX template is not a valid .docx file"))?;
		let mut Part = |Name: &str| -> Option<Vec<u8>> {
			let File = Zip.by_name(Name).ok()?;
			let mut Out = Vec::new();
			File.take(MAX_TEMPLATE_PART).read_to_end(&mut Out).ok()?;
			Some(Out)
		};
		let Styles = Part("word/styles.xml").ok_or_else(|| anyhow::anyhow!("the DOCX template has no word/styles.xml"))?;
		let Styles = String::from_utf8(Styles).map_err(|_| anyhow::anyhow!("the DOCX template's styles.xml is not UTF-8"))?;
		let Styles = docx_template_styles(&Styles)?;
		let Theme = Part("word/theme/theme1.xml");
		let FontTable = Part("word/fontTable.xml");
		let mut Page = HashMap::new();
		if let Some(Bytes) = Part("word/document.xml") {
			if let Ok(Xml) = String::from_utf8(Bytes) {
				if let Ok(Doc) = roxmltree::Document::parse(&Xml) {
					let Sect = Doc
						.descendants()
						.find(|N| N.is_element() && N.tag_name().name() == "body")
						.and_then(|B| B.children().find(|N| N.is_element() && N.tag_name().name() == "sectPr"))
						.or_else(|| Doc.descendants().filter(|N| N.is_element() && N.tag_name().name() == "sectPr").last());
					if let Some(Sect) = Sect {
						for Child in Sect.children().filter(|N| N.is_element()) {
							let Name = Child.tag_name().name();
							if matches!(Name, "pgSz" | "pgMar" | "cols" | "docGrid") {
								if let Some(Raw) = Xml.get(Child.range()) {
									Page.insert(Name.to_string(), Raw.to_string());
								}
							}
						}
					}
				}
			}
		}
		Ok(DocxTemplate { styles: Styles, theme: Theme, font_table: FontTable, page: Page })

	}
}

fn docx_template_styles(Template: &str) -> anyhow::Result<String> {

	let Parsed = roxmltree::Document::parse(Template).map_err(|E| anyhow::anyhow!("the DOCX template's styles are damaged: {E}"))?;
	anyhow::ensure!(Parsed.root_element().tag_name().name() == "styles", "the DOCX template's word/styles.xml has no styles root");
	let End = Template.rfind("</w:styles>").ok_or_else(|| anyhow::anyhow!("the DOCX template's word/styles.xml has no closing styles tag"))?;
	let mut Out = String::with_capacity(Template.len() + r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>
<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="360" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="40"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="300" w:after="100"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="200" w:after="60"/><w:outlineLvl w:val="3"/></w:pPr><w:rPr><w:b/><w:sz w:val="24"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading5"><w:name w:val="heading 5"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="160" w:after="40"/><w:outlineLvl w:val="4"/></w:pPr><w:rPr><w:b/><w:sz w:val="22"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading6"><w:name w:val="heading 6"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="160" w:after="40"/><w:outlineLvl w:val="5"/></w:pPr><w:rPr><w:b/><w:i/><w:sz w:val="22"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Code"><w:name w:val="Code"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="F2F2F2"/><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:sz w:val="20"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val="single" w:sz="18" w:space="8" w:color="BFBFBF"/></w:pBdr></w:pPr><w:rPr><w:i/><w:color w:val="595959"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="60"/><w:contextualSpacing/></w:pPr></w:style>
<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>
<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:semiHidden/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>
<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:basedOn w:val="TableNormal"/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders></w:tblPr></w:style>
</w:styles>"#.len());
	let Head = &Template[..End];
	let mut InsertedDefaults = false;
	if !Template.contains("<w:docDefaults") {
		if let (Some(Line), Some(Root)) = (r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>
<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="360" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="40"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="300" w:after="100"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="200" w:after="60"/><w:outlineLvl w:val="3"/></w:pPr><w:rPr><w:b/><w:sz w:val="24"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading5"><w:name w:val="heading 5"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="160" w:after="40"/><w:outlineLvl w:val="4"/></w:pPr><w:rPr><w:b/><w:sz w:val="22"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading6"><w:name w:val="heading 6"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="160" w:after="40"/><w:outlineLvl w:val="5"/></w:pPr><w:rPr><w:b/><w:i/><w:sz w:val="22"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Code"><w:name w:val="Code"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="F2F2F2"/><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:sz w:val="20"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val="single" w:sz="18" w:space="8" w:color="BFBFBF"/></w:pBdr></w:pPr><w:rPr><w:i/><w:color w:val="595959"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="60"/><w:contextualSpacing/></w:pPr></w:style>
<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>
<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:semiHidden/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>
<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:basedOn w:val="TableNormal"/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders></w:tblPr></w:style>
</w:styles>"#.lines().find(|L| L.starts_with("<w:docDefaults")), Template.find("<w:styles")) {
			if let Some(Gt) = Template[Root..].find('>') {
				let At = Root + Gt + 1;
				Out.push_str(&Template[..At]);
				Out.push('\n');
				Out.push_str(Line);
				Out.push('\n');
				Out.push_str(&Template[At..End]);
				InsertedDefaults = true;
			}
		}
	}
	if !InsertedDefaults {
		Out.push_str(Head);
	}
	let DefaultTable = Parsed.descendants().any(|N| {
		N.is_element() && N.tag_name().name() == "style" && N.attribute("type") == Some("table") && N.attribute("default") == Some("1")
	});
	for Line in r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>
<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="360" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="40"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="300" w:after="100"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="200" w:after="60"/><w:outlineLvl w:val="3"/></w:pPr><w:rPr><w:b/><w:sz w:val="24"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading5"><w:name w:val="heading 5"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="160" w:after="40"/><w:outlineLvl w:val="4"/></w:pPr><w:rPr><w:b/><w:sz w:val="22"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading6"><w:name w:val="heading 6"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="160" w:after="40"/><w:outlineLvl w:val="5"/></w:pPr><w:rPr><w:b/><w:i/><w:sz w:val="22"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Code"><w:name w:val="Code"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="F2F2F2"/><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:sz w:val="20"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val="single" w:sz="18" w:space="8" w:color="BFBFBF"/></w:pBdr></w:pPr><w:rPr><w:i/><w:color w:val="595959"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="60"/><w:contextualSpacing/></w:pPr></w:style>
<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>
<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:semiHidden/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>
<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:basedOn w:val="TableNormal"/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders></w:tblPr></w:style>
</w:styles>"#.lines().filter(|L| L.starts_with("<w:style ")) {
		let Some(Id) = Line.split("w:styleId=\"").nth(1).and_then(|Rest| Rest.split('"').next()) else { continue };
		if !Template.contains(&format!("w:styleId=\"{Id}\"")) {
			if Id == "TableNormal" && DefaultTable {
				Out.push_str(&Line.replacen(" w:default=\"1\"", "", 1));
			} else {
				Out.push_str(Line);
			}
			Out.push('\n');
		}
	}
	Out.push_str(&Template[End..]);
	Ok(Out)

}

pub fn docx(Doc: &Document, Notes: &mut Vec<String>) -> anyhow::Result<Vec<u8>> {
	docx_with_template(Doc, None, Notes)
}

pub fn docx_with_template(Doc: &Document, Template: Option<&[u8]>, _notes: &mut Vec<String>) -> anyhow::Result<Vec<u8>> {

	let Template = Template.map(DocxTemplate::read).transpose()?;
	let mut O = DocxOut { rels: Vec::new(), media: Vec::new(), nums: Vec::new(), next_rel: 0, next_num: 1, next_doc_pr: 0 };
	let mut Body = String::new();
	O.blocks(&Doc.blocks, 0, false, None, &mut Body);
	let DefaultPgSz = if Doc.landscape { "<w:pgSz w:w=\"16838\" w:h=\"11906\" w:orient=\"landscape\"/>" } else { "<w:pgSz w:w=\"11906\" w:h=\"16838\"/>" };
	let PgSz = match &Template {
		Some(T) if !Doc.landscape => T.page.get("pgSz").map_or(DefaultPgSz, String::as_str),
		_ => DefaultPgSz,
	};
	let PgMar = match &Template {
		Some(T) => T.page.get("pgMar").map_or("<w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/>", String::as_str),
		None => "<w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/>",
	};
	let mut Sect = format!("<w:sectPr>{PgSz}{PgMar}");
	if let Some(T) = &Template {
		for Name in ["cols", "docGrid"] {
			if let Some(Raw) = T.page.get(Name) {
				Sect.push_str(Raw);
			}
		}
	}
	Sect.push_str("</w:sectPr>");
	let document = format!(
		"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><w:body>{Body}{Sect}</w:body></w:document>"
	);
	let mut Rels = String::from(
		"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering\" Target=\"numbering.xml\"/>",
	);
	if Template.as_ref().is_some_and(|T| T.theme.is_some()) {
		Rels.push_str("<Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"theme/theme1.xml\"/>");
	}
	if Template.as_ref().is_some_and(|T| T.font_table.is_some()) {
		Rels.push_str("<Relationship Id=\"rId4\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/fontTable\" Target=\"fontTable.xml\"/>");
	}
	for (Id, Target, External) in &O.rels {
		let Kind = if *External { "hyperlink" } else { "image" };
		let Mode = if *External { " TargetMode=\"External\"" } else { "" };
		let _ = write!(Rels, "<Relationship Id=\"{Id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{Kind}\" Target=\"{}\"{Mode}/>", xml_esc(Target));
	}
	Rels.push_str("</Relationships>");
	let Title = xml_esc(&Doc.title);
	let Core = format!(
		"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"><dc:title>{Title}</dc:title><dc:creator>foldwick</dc:creator></cp:coreProperties>"
	);
	let mut ContentTypes = String::from(
		"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpg\" ContentType=\"image/jpeg\"/><Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/><Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>",
	);
	if Template.as_ref().is_some_and(|T| T.theme.is_some()) {
		ContentTypes.push_str("<Override PartName=\"/word/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>");
	}
	if Template.as_ref().is_some_and(|T| T.font_table.is_some()) {
		ContentTypes.push_str("<Override PartName=\"/word/fontTable.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml\"/>");
	}
	ContentTypes.push_str("</Types>");
	let RootRels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>";
	let Styles = Template.as_ref().map_or(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Calibri" w:cs="Calibri"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="ar-SA"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>
<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/><w:uiPriority w:val="1"/><w:semiHidden/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="360" w:after="120"/><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:sz w:val="40"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="300" w:after="100"/><w:outlineLvl w:val="1"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="240" w:after="80"/><w:outlineLvl w:val="2"/></w:pPr><w:rPr><w:b/><w:sz w:val="28"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading4"><w:name w:val="heading 4"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="200" w:after="60"/><w:outlineLvl w:val="3"/></w:pPr><w:rPr><w:b/><w:sz w:val="24"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading5"><w:name w:val="heading 5"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="160" w:after="40"/><w:outlineLvl w:val="4"/></w:pPr><w:rPr><w:b/><w:sz w:val="22"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Heading6"><w:name w:val="heading 6"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:qFormat/><w:pPr><w:keepNext/><w:spacing w:before="160" w:after="40"/><w:outlineLvl w:val="5"/></w:pPr><w:rPr><w:b/><w:i/><w:sz w:val="22"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Code"><w:name w:val="Code"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:shd w:val="clear" w:color="auto" w:fill="F2F2F2"/><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas" w:cs="Consolas"/><w:sz w:val="20"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:pBdr><w:left w:val="single" w:sz="18" w:space="8" w:color="BFBFBF"/></w:pBdr></w:pPr><w:rPr><w:i/><w:color w:val="595959"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr><w:spacing w:after="60"/><w:contextualSpacing/></w:pPr></w:style>
<w:style w:type="character" w:styleId="Hyperlink"><w:name w:val="Hyperlink"/><w:rPr><w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr></w:style>
<w:style w:type="table" w:default="1" w:styleId="TableNormal"><w:name w:val="Normal Table"/><w:semiHidden/><w:tblPr><w:tblInd w:w="0" w:type="dxa"/><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:left w:w="108" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/><w:right w:w="108" w:type="dxa"/></w:tblCellMar></w:tblPr></w:style>
<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:basedOn w:val="TableNormal"/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders></w:tblPr></w:style>
</w:styles>"#, |T| T.styles.as_str());

	let mut Zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
	let Deflated = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
	let Stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
	let mut Put = |Name: &str, Data: &[u8], Opts: zip::write::SimpleFileOptions| -> anyhow::Result<()> {
		Zip.start_file(Name, Opts)?;
		Zip.write_all(Data)?;
		Ok(())
	};
	Put("[Content_Types].xml", ContentTypes.as_bytes(), Deflated)?;
	Put("_rels/.rels", RootRels.as_bytes(), Deflated)?;
	Put("word/document.xml", document.as_bytes(), Deflated)?;
	Put("word/_rels/document.xml.rels", Rels.as_bytes(), Deflated)?;
	Put("word/styles.xml", Styles.as_bytes(), Deflated)?;
	Put("word/numbering.xml", docx_numbering(&O.nums).as_bytes(), Deflated)?;
	Put("docProps/core.xml", Core.as_bytes(), Deflated)?;
	if let Some(T) = &Template {
		if let Some(Theme) = &T.theme {
			Put("word/theme/theme1.xml", Theme, Deflated)?;
		}
		if let Some(Fonts) = &T.font_table {
			Put("word/fontTable.xml", Fonts, Deflated)?;
		}
	}
	for (Name, Data) in &O.media {
		Put(Name, Data, Stored)?;
	}
	Ok(Zip.finish()?.into_inner())

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::doc::spans_text;
	use crate::doc_read;

	fn sample() -> Document {
		doc_read::markdown(
			"# Başlık İğş\n\nBir **kalın**, *eğik* ve `kod` ile [bağlantı](https://example.com/a).\nİkinci satır.\n\n- bir\n- iki\n  1. alt bir\n  2. alt iki\n\n3. üç\n4. dört\n\n```\nlet x = 1;\n```\n\n> alıntı\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n---\n",
			None,
		)
	}

	fn texts(Doc: &Document) -> Vec<String> {

		fn walk(B: &Block, Out: &mut Vec<String>) {
			match B {
				Block::Heading(_, S) | Block::Para(S) => Out.push(spans_text(S)),
				Block::Code(C) => Out.push(C.clone()),
				Block::Quote(I) => I.iter().for_each(|B| walk(B, Out)),
				Block::List { items: Items, .. } => Items.iter().flatten().for_each(|B| walk(B, Out)),
				Block::Table { rows: Rows, .. } => Rows.iter().flatten().for_each(|C| Out.push(spans_text(C))),
				_ => {}
			}
		}
		let mut V = Vec::new();
		Doc.blocks.iter().for_each(|B| walk(B, &mut V));
		V

	}

	#[test]
	fn docx_written_by_us_is_read_back_by_us() {

		let D = sample();
		let mut Notes = Vec::new();
		let Bytes = docx(&D, &mut Notes).unwrap();
		let Back = doc_read::docx(&Bytes).unwrap();
		assert_eq!(texts(&D), texts(&Back), "the same text, in the same order");
		assert!(matches!(&Back.blocks[0], Block::Heading(1, _)));
		let Block::Para(P) = &Back.blocks[1] else { panic!("{:?}", Back.blocks[1]) };
		assert!(P.iter().any(|s| s.bold && s.text == "kalın"));
		assert!(P.iter().any(|s| s.italic && s.text == "eğik"));
		assert!(P.iter().any(|s| s.code && s.text == "kod"));
		assert!(P.iter().any(|s| s.link.as_deref() == Some("https://example.com/a")));
		assert!(Back.blocks.iter().any(|B| matches!(B, Block::Table { rows, .. } if rows.len() == 2)));
		let Lists: Vec<_> = Back.blocks.iter().filter(|B| matches!(B, Block::List { .. })).collect();
		assert_eq!(Lists.len(), 2, "a bulleted list and a numbered one");
		let Block::List { ordered: false, items: Items, .. } = Lists[0] else { panic!() };
		assert!(matches!(Items[1].last(), Some(Block::List { ordered: true, items: Items, .. }) if Items.len() == 2), "the nested numbered list");

	}

	#[test]
	fn markdown_written_by_us_reads_back_the_same() {

		let D = sample();
		let Md = markdown(&D, &mut Vec::new());
		let Back = doc_read::markdown(&Md, None);
		assert_eq!(texts(&D), texts(&Back), "{Md}");

	}

	#[test]
	fn markdown_escapes_what_would_be_read_as_markdown() {

		let D = Document { blocks: vec![Block::Para(vec![Span::plain("1. not a list *nor* [this](x) # no")]), Block::Para(vec![Span::plain("- dash first")])], ..Document::default() };
		let Md = markdown(&D, &mut Vec::new());
		let Back = doc_read::markdown(&Md, None);
		assert_eq!(texts(&D), texts(&Back), "{Md}");
		assert_eq!(Back.blocks.len(), 2);
		assert!(Back.blocks.iter().all(|b| matches!(b, Block::Para(_))));

	}

	#[test]
	fn html_and_txt_carry_the_words() {

		let D = sample();
		let H = html(&D);
		assert!(H.contains("<h1>Başlık İğş</h1>") && H.contains("<strong>kalın</strong>") && H.contains("<a href=\"https://example.com/a\">"));
		let Back = doc_read::html(&H, None);
		assert_eq!(texts(&D), texts(&Back));
		let T = txt(&D, &mut Vec::new());
		assert!(T.starts_with("Başlık İğş\n\nBir kalın, eğik ve kod ile bağlantı (https://example.com/a). İkinci satır.\n"), "{T}");
		assert!(T.contains("- iki\n  1. alt bir\n  2. alt iki\n"), "{T}");

	}

	#[test]
	fn a_picture_travels_to_docx_and_html_and_is_counted_for_text() {

		let mut Png = std::io::Cursor::new(Vec::new());
		image::RgbaImage::from_pixel(2, 2, image::Rgba([200, 30, 30, 255])).write_to(&mut Png, image::ImageFormat::Png).unwrap();
		let Img = doc_read::image_from_bytes(Png.into_inner(), "red").unwrap();
		let D = Document { blocks: vec![Block::Para(vec![Span::plain("before")]), Block::Image(Img.clone())], ..Document::default() };
		let Back = doc_read::docx(&docx(&D, &mut Vec::new()).unwrap()).unwrap();
		assert!(matches!(Back.blocks.last(), Some(Block::Image(i)) if i.width == 2 && i.height == 2));
		assert!(html(&D).contains("data:image/png;base64,"));
		let mut Notes = Vec::new();
		let T = txt(&D, &mut Notes);
		assert!(T.contains("[red]"));
		assert_eq!(Notes, ["1 picture is not carried into plain text"]);

	}
}

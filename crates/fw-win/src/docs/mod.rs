pub mod binary;
mod kindle;

use std::io::Read;
use std::path::Path;

use anyhow::{Context, Result, bail};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doc {
	Markdown(String),
	Html(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
	Docx,
	Xlsx,
	Pptx,
	Epub,
	Kindle,
	Odf,
	Udf,
	Rtf,
	Html,
	Sqlite,
	Minidump,
	Prefetch,
}

pub type Tr<'a> = &'a dyn Fn(&'static str) -> String;

pub fn kind_of(Ext: &str, Head: &[u8]) -> Option<Kind> {

	let Zip = Head.starts_with(b"PK\x03\x04");
	match Ext {
		"docx" | "docm" | "dotx" if Zip => Some(Kind::Docx),
		"xlsx" | "xlsm" | "xltx" if Zip => Some(Kind::Xlsx),
		"pptx" | "pptm" | "ppsx" | "potx" if Zip => Some(Kind::Pptx),
		"epub" if Zip => Some(Kind::Epub),
		"mobi" | "azw" | "azw3" | "prc" if kindle::has_signature(Head) => Some(Kind::Kindle),
		"odt" | "ods" | "odp" | "ott" if Zip => Some(Kind::Odf),
		"udf" if Zip => Some(Kind::Udf),
		"rtf" if Head.starts_with(b"{\\rtf") => Some(Kind::Rtf),
		"html" | "htm" | "xhtml" | "mht" | "mhtml" => Some(Kind::Html),
		"pf" if Head.starts_with(b"MAM") || Head.get(4..8) == Some(b"SCCA") => Some(Kind::Prefetch),
		_ if Head.starts_with(b"SQLite format 3\0") => Some(Kind::Sqlite),
		_ if Head.starts_with(b"MDMP") => Some(Kind::Minidump),
		_ => None,
	}

}

pub fn read(path: &Path, Kind: Kind, Tr: Tr) -> Result<Doc> {
	Ok(match Kind {
		Kind::Docx => Doc::Markdown(docx(path)?),
		Kind::Xlsx => Doc::Markdown(xlsx(path)?),
		Kind::Pptx => Doc::Markdown(pptx(path)?),
		Kind::Epub => Doc::Markdown(epub(path)?),
		Kind::Kindle => {
			let (Text, Shortened) = kindle::read(std::fs::File::open(path)?)?;
			let mut html = clean_html(Text);
			if Shortened {
				html.push_str("<p>…</p>");
			}
			Doc::Html(html)
		}
		Kind::Odf => Doc::Markdown(odf(path)?),
		Kind::Udf => Doc::Markdown(udf(path)?),
		Kind::Rtf => Doc::Markdown(rtf(&read_limited(path, 16 << 20)?)),
		Kind::Html => Doc::Html(html(&read_limited(path, 4 << 20)?)),
		Kind::Sqlite => Doc::Markdown(binary::sqlite(path, Tr)?),
		Kind::Minidump => Doc::Markdown(binary::minidump(path, Tr)?),
		Kind::Prefetch => Doc::Markdown(binary::prefetch(path, Tr)?),
	})
}

const OUT_MAX: usize = 1 << 20;

fn read_limited(path: &Path, Max: u64) -> Result<Vec<u8>> {

	let mut Buf = Vec::new();
	std::fs::File::open(path)?.take(Max).read_to_end(&mut Buf)?;
	Ok(Buf)

}

fn epub(path: &Path) -> Result<String> {

	let mut Notes = Vec::new();
	let Doc = fw_convert::read_document(path)?;
	Ok(String::from_utf8(fw_convert::write_document(&Doc, fw_convert::DocFormat::Md, &mut Notes)?)?)

}

fn zip_text(Zip: &mut zip::ZipArchive<std::fs::File>, Name: &str) -> Option<String> {

	let mut F = Zip.by_name(Name).ok()?;
	if F.size() > 64 << 20 {
		return None;
	}
	let mut S = String::new();
	F.read_to_string(&mut S).ok()?;
	Some(S)

}

fn open_zip(path: &Path) -> Result<zip::ZipArchive<std::fs::File>> {
	zip::ZipArchive::new(std::fs::File::open(path)?).context(crate::tr::tr("Belge açılamadı (zip değil)"))
}

pub(crate) fn esc(S: &str) -> String {

	let mut Out = String::with_capacity(S.len() + 8);
	for c in S.chars() {
		if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '|' | '#' | '~') {
			Out.push('\\');
		}
		Out.push(c);
	}
	Out

}

pub(crate) fn cell(S: &str) -> String {
	esc(S.trim()).replace(['\r', '\n'], " ")
}

#[derive(Default)]
struct Para {
	out: String,
	run: String,
	style: (bool, bool, bool),
}

impl Para {
	fn text(&mut self, T: &str, Bold: bool, Italic: bool) {
		self.styled(T, Bold, Italic, false);
	}

	fn styled(&mut self, T: &str, Bold: bool, Italic: bool, Strike: bool) {

		if (Bold, Italic, Strike) != self.style {
			self.flush();
			self.style = (Bold, Italic, Strike);
		}
		self.run.push_str(T);

	}

	fn flush(&mut self) {

		if self.run.is_empty() {
			return;
		}
		let Run = std::mem::take(&mut self.run);
		let Core = Run.trim();
		if Core.is_empty() {
			self.out.push_str(&Run);
			return;
		}
		let Lead = &Run[..Run.len() - Run.trim_start().len()];
		let Trail = &Run[Run.trim_end().len()..];
		let Mark = match (self.style.0, self.style.1) {
			(true, true) => "***",
			(true, false) => "**",
			(false, true) => "*",
			_ => "",
		};
		let Strike = if self.style.2 { "~~" } else { "" };
		self.out.push_str(Lead);
		self.out.push_str(Strike);
		self.out.push_str(Mark);
		self.out.push_str(&esc(Core).replace('\n', "  \n"));
		self.out.push_str(Mark);
		self.out.push_str(Strike);
		self.out.push_str(Trail);

	}

	fn finish(mut self) -> String {

		self.flush();
		self.out

	}
}

fn push_block(Out: &mut String, Block: &str) -> bool {

	if Out.len() > OUT_MAX {
		return false;
	}
	if !Block.trim().is_empty() {
		Out.push_str(Block.trim_end_matches('\n'));
		Out.push_str("\n\n");
	}
	true

}

fn end(mut Out: String) -> String {

	if Out.len() > OUT_MAX {
		Out.push_str("\n\n*…*\n");
	}
	Out

}

pub(crate) fn table(Rows: &[Vec<String>]) -> String {

	let Cols = Rows.iter().map(Vec::len).max().unwrap_or(0);
	if Cols == 0 {
		return String::new();
	}
	let mut Out = String::new();
	for (I, R) in Rows.iter().enumerate() {
		Out.push('|');
		for c in 0..Cols {
			Out.push(' ');
			Out.push_str(&R.get(c).map(|S| cell(S)).unwrap_or_default());
			Out.push_str(" |");
		}
		Out.push('\n');
		if I == 0 {
			Out.push('|');
			Out.push_str(&" --- |".repeat(Cols));
			Out.push('\n');
		}
	}
	Out

}

fn attr<'a>(N: roxmltree::Node<'a, '_>, Name: &str) -> Option<&'a str> {
	N.attributes().find(|a| a.name() == Name).map(|a| a.value())
}

fn child<'a, 'i>(N: roxmltree::Node<'a, 'i>, Name: &str) -> Option<roxmltree::Node<'a, 'i>> {
	N.children().find(|c| c.tag_name().name() == Name)
}

fn on(Props: Option<roxmltree::Node>, Name: &str) -> bool {
	Props.and_then(|P| child(P, Name)).is_some_and(|b| !matches!(attr(b, "val"), Some("0" | "false" | "none")))
}

fn heading_level(Style: &str) -> Option<usize> {

	let S = Style.to_ascii_lowercase();
	if S == "title" || S == "konubal" {
		return Some(1);
	}
	if S == "subtitle" || S == "altyaz" {
		return Some(2);
	}
	let Digits = S.strip_prefix("heading").or_else(|| S.strip_prefix("balk"))?;
	Digits.parse::<usize>().ok().filter(|N| (1..=6).contains(N))

}

fn docx_para(P: roxmltree::Node) -> (String, Option<usize>, bool) {

	let Props = child(P, "pPr");
	let Level = Props.and_then(|Pp| child(Pp, "pStyle")).and_then(|S| attr(S, "val")).and_then(heading_level);
	let Listed = Props.is_some_and(|Pp| child(Pp, "numPr").is_some());
	let mut para = Para::default();
	for R in P.descendants().filter(|N| N.tag_name().name() == "r") {
		let Rp = child(R, "rPr");
		let (Bold, Italic) = (on(Rp, "b"), on(Rp, "i"));
		for c in R.children() {
			match c.tag_name().name() {
				"t" => para.text(c.text().unwrap_or(""), Bold, Italic),
				"tab" => para.text("\t", Bold, Italic),
				"br" | "cr" => para.text("\n", Bold, Italic),
				_ => {}
			}
		}
	}
	(para.finish(), Level, Listed)

}

fn docx_blocks(Parent: roxmltree::Node, Out: &mut String) -> bool {

	for N in Parent.children() {
		let IsOk = match N.tag_name().name() {
			"p" => {
				let (Text, Level, Listed) = docx_para(N);
				match (Level, Listed) {
					(Some(L), _) => push_block(Out, &format!("{} {}", "#".repeat(L), Text.replace("**", "").trim())),
					(None, true) => push_block(Out, &format!("- {}", Text.trim())),
					_ => push_block(Out, &Text),
				}
			}
			"tbl" => {
				let Rows: Vec<Vec<String>> = N
					.children()
					.filter(|R| R.tag_name().name() == "tr")
					.map(|R| {
						R.children()
							.filter(|c| c.tag_name().name() == "tc")
							.map(|c| c.descendants().filter(|T| T.tag_name().name() == "t").filter_map(|T| T.text()).collect::<Vec<_>>().join(" "))
							.collect()
					})
					.collect();
				push_block(Out, &table(&Rows))
			}
			"sdt" | "sdtContent" | "customXml" | "smartTag" => docx_blocks(N, Out),
			_ => true,
		};
		if !IsOk {
			return false;
		}
	}
	true

}

fn docx(path: &Path) -> Result<String> {

	let mut Zip = open_zip(path)?;
	let Xml = zip_text(&mut Zip, "word/document.xml").context(crate::tr::tr("Belgede metin bulunamadı"))?;
	let Doc = roxmltree::Document::parse(&Xml).context(crate::tr::tr("Belge okunamadı"))?;
	let Some(Body) = Doc.descendants().find(|N| N.tag_name().name() == "body") else { bail!(crate::tr::tr("Belgede metin bulunamadı")) };
	let mut Out = String::new();
	docx_blocks(Body, &mut Out);
	Ok(end(Out))

}

fn udf(path: &Path) -> Result<String> {

	let mut Zip = open_zip(path)?;
	let Xml = zip_text(&mut Zip, "content.xml").context(crate::tr::tr("Belgede metin bulunamadı"))?;
	let mut Out = udf_content(&Xml)?;
	if let Some(Notes) = zip_text(&mut Zip, "comments.xml").map(|X| udf_notes(&X)).filter(|N| !N.is_empty()) {
		push_block(&mut Out, &format!("### {}", crate::tr::tr("Notlar")));
		for Note in Notes {
			push_block(&mut Out, &Note);
		}
	}
	if Zip.by_name("sign.sgn").is_ok() {
		push_block(&mut Out, &format!("*{}*", crate::tr::tr("Belgede bir imza var (doğrulanmadı)")));
	}
	Ok(end(Out))

}

fn udf_slice(N: roxmltree::Node, Units: &[u16]) -> String {

	let At = |Name: &str| attr(N, Name).and_then(|V| V.parse::<usize>().ok()).unwrap_or(0);
	let Start = At("startOffset").min(Units.len());
	let End = Start.saturating_add(At("length")).min(Units.len());
	String::from_utf16_lossy(&Units[Start..End])

}

fn udf_parts<'a, 'i>(Doc: &'a roxmltree::Document<'i>) -> Option<(Vec<u16>, roxmltree::Node<'a, 'i>)> {

	let Template = Doc.root_element();
	let Text: String = child(Template, "content")?.children().filter_map(|T| T.text()).collect();
	Some((Text.encode_utf16().collect(), child(Template, "elements")?))

}

fn udf_para(P: roxmltree::Node, Units: &[u16]) -> String {

	let mut para = Para::default();
	for c in P.children().filter(|c| c.is_element()) {
		let Flag = |Name: &str| attr(c, Name) == Some("true");
		match c.tag_name().name() {
			"content" => {
				let Text = udf_slice(c, Units).replace(['\n', '\r', '\u{200b}'], "");
				para.styled(&Text, Flag("bold"), Flag("italic"), Flag("strikethrough"));
			}
			"tab" => para.styled("\t", false, false, false),
			_ => {}
		}
	}
	para.finish()

}

#[derive(Default)]
struct UdfLists {
	counts: std::collections::HashMap<(String, usize), usize>,
	last_level: usize,
}

impl UdfLists {
	fn next(&mut self, List: &str, Level: usize) -> usize {

		self.counts.retain(|(Id, L), _| Id != List || *L <= Level);
		let N = self.counts.entry((List.to_string(), Level)).or_insert(0);
		*N += 1;
		*N

	}
}

fn udf_blocks(Parent: roxmltree::Node, Units: &[u16], Lists: &mut UdfLists, Out: &mut String) -> bool {

	for N in Parent.children().filter(|N| N.is_element()) {
		let IsOk = match N.tag_name().name() {
			"paragraph" => {
				let Text = udf_para(N, Units);
				let Text = Text.trim();
				let (Numbered, Bulleted) = (attr(N, "Numbered") == Some("true"), attr(N, "Bulleted") == Some("true"));
				let Asked = attr(N, "ListLevel").and_then(|V| V.parse::<usize>().ok()).unwrap_or(1).clamp(1, 6);
				let Level = Asked.min(Lists.last_level + 1);
				let Indent = "   ".repeat(Level - 1);
				if Text.is_empty() {
					true
				} else if Numbered {
					let Number = Lists.next(attr(N, "ListId").unwrap_or(""), Asked);
					Lists.last_level = Level;
					push_block(Out, &format!("{Indent}{Number}. {Text}"))
				} else if Bulleted {
					Lists.last_level = Level;
					push_block(Out, &format!("{Indent}- {Text}"))
				} else {
					Lists.last_level = 0;
					push_block(Out, Text)
				}
			}
			"table" => {
				Lists.last_level = 0;
				let Rows: Vec<Vec<String>> = N
					.children()
					.filter(|R| R.tag_name().name() == "row")
					.map(|R| {
						R.children()
							.filter(|c| c.tag_name().name() == "cell")
							.map(|c| c.children().filter(|P| P.tag_name().name() == "paragraph").map(|P| udf_para(P, Units)).collect::<Vec<_>>().join(" "))
							.collect()
					})
					.collect();
				let Cols = Rows.iter().map(Vec::len).max().unwrap_or(0);
				let mut T = String::new();
				for (I, R) in Rows.iter().enumerate() {
					T.push('|');
					for c in 0..Cols {
						T.push(' ');
						T.push_str(R.get(c).map(|S| S.trim().replace('|', "\\|")).unwrap_or_default().as_str());
						T.push_str(" |");
					}
					T.push('\n');
					if I == 0 {
						T.push('|');
						T.push_str(&" --- |".repeat(Cols));
						T.push('\n');
					}
				}
				Cols == 0 || push_block(Out, &T)
			}
			"page-break" => {
				Lists.last_level = 0;
				push_block(Out, "---") && udf_blocks(N, Units, Lists, Out)
			}
			"header" | "footer" => {
				Lists.last_level = 0;
				udf_blocks(N, Units, Lists, Out)
			}
			_ => true,
		};
		if !IsOk {
			return false;
		}
	}
	true

}

fn udf_content(Xml: &str) -> Result<String> {

	let Doc = roxmltree::Document::parse(Xml).context(crate::tr::tr("Belge okunamadı"))?;
	let Some((Units, Elements)) = udf_parts(&Doc) else { bail!(crate::tr::tr("Belgede metin bulunamadı")) };
	let mut Out = String::new();
	udf_blocks(Elements, &Units, &mut UdfLists::default(), &mut Out);
	Ok(Out)

}

fn udf_notes(Xml: &str) -> Vec<String> {

	let Ok(Doc) = roxmltree::Document::parse(Xml) else { return Vec::new() };
	let Some((Units, Elements)) = udf_parts(&Doc) else { return Vec::new() };
	Elements
		.children()
		.filter(|c| c.tag_name().name() == "comment")
		.filter_map(|c| {
			let Text = c.children().filter(|P| P.tag_name().name() == "paragraph").map(|P| udf_para(P, &Units)).collect::<Vec<_>>().join(" ");
			let Text = Text.trim();
			(!Text.is_empty()).then(|| match attr(c, "usr").map(str::trim).filter(|U| !U.is_empty()) {
				Some(Who) => format!("- **{}:** {Text}", esc(Who)),
				None => format!("- {Text}"),
			})
		})
		.collect()

}

fn column_of(CellRef: &str) -> usize {
	CellRef.bytes().take_while(u8::is_ascii_alphabetic).fold(0usize, |N, b| N * 26 + (b.to_ascii_uppercase() - b'A') as usize + 1).saturating_sub(1)
}

fn xlsx_sheet(Xml: &str, Shared: &[String]) -> Result<(Vec<Vec<String>>, bool)> {

	let Doc = roxmltree::Document::parse(Xml).context(crate::tr::tr("Sayfa okunamadı"))?;
	let mut Rows: Vec<Vec<String>> = Vec::new();
	let mut Cut = false;
	for Row in Doc.descendants().filter(|N| N.tag_name().name() == "row") {
		if Rows.len() >= 500usize {
			Cut = true;
			break;
		}
		let mut Cells: Vec<String> = Vec::new();
		for c in Row.children().filter(|N| N.tag_name().name() == "c") {
			let Col = attr(c, "r").map_or(Cells.len(), column_of);
			if Col >= 40usize {
				Cut = true;
				continue;
			}
			let Raw = child(c, "v").and_then(|V| V.text()).unwrap_or("");
			let Value = match attr(c, "t") {
				Some("s") => Raw.parse::<usize>().ok().and_then(|I| Shared.get(I)).cloned().unwrap_or_default(),
				Some("inlineStr") => c.descendants().filter(|T| T.tag_name().name() == "t").filter_map(|T| T.text()).collect(),
				Some("b") => if Raw == "1" { "TRUE" } else { "FALSE" }.to_string(),
				_ => Raw.to_string(),
			};
			if Cells.len() <= Col {
				Cells.resize(Col + 1, String::new());
			}
			Cells[Col] = Value;
		}
		if Cells.iter().any(|c| !c.is_empty()) {
			Rows.push(Cells);
		}
	}
	Ok((Rows, Cut))

}

fn xlsx(path: &Path) -> Result<String> {

	let mut Zip = open_zip(path)?;
	let Shared: Vec<String> = match zip_text(&mut Zip, "xl/sharedStrings.xml") {
		Some(Xml) => {
			let Doc = roxmltree::Document::parse(&Xml).context(crate::tr::tr("Çalışma kitabı okunamadı"))?;
			Doc.descendants()
				.filter(|N| N.tag_name().name() == "si")
				.map(|Si| {
					Si.descendants().filter(|T| T.tag_name().name() == "t" && !T.ancestors().any(|a| a.tag_name().name() == "rPh")).filter_map(|T| T.text()).collect()
				})
				.collect()
		}
		None => Vec::new(),
	};
	let Names: Vec<String> = zip_text(&mut Zip, "xl/workbook.xml")
		.and_then(|Xml| {
			let Doc = roxmltree::Document::parse(&Xml).ok()?;
			Some(Doc.descendants().filter(|N| N.tag_name().name() == "sheet").filter_map(|S| attr(S, "name").map(str::to_string)).collect())
		})
		.unwrap_or_default();
	let mut Out = String::new();
	for I in 1..=16usize {
		let Some(Xml) = zip_text(&mut Zip, &format!("xl/worksheets/sheet{I}.xml")) else { break };
		let (Rows, Cut) = xlsx_sheet(&Xml, &Shared)?;
		let Name = Names.get(I - 1).cloned().unwrap_or_else(|| format!("{I}"));
		if !push_block(&mut Out, &format!("## {}", esc(&Name))) {
			break;
		}
		push_block(&mut Out, &table(&Rows));
		if Cut {
			push_block(&mut Out, "*…*");
		}
	}
	if Out.is_empty() {
		bail!(crate::tr::tr("Çalışma kitabında sayfa bulunamadı"));
	}
	Ok(end(Out))

}

fn pptx(path: &Path) -> Result<String> {

	let mut Zip = open_zip(path)?;
	let mut Out = String::new();
	for I in 1..=2000usize {
		let Some(Xml) = zip_text(&mut Zip, &format!("ppt/slides/slide{I}.xml")) else { break };
		let Doc = roxmltree::Document::parse(&Xml).context(crate::tr::tr("Slayt okunamadı"))?;
		let mut Lines: Vec<String> = Vec::new();
		for P in Doc.descendants().filter(|N| N.tag_name().name() == "p") {
			let Text: String = P.descendants().filter(|T| T.tag_name().name() == "t").filter_map(|T| T.text()).collect();
			if !Text.trim().is_empty() {
				Lines.push(Text.trim().to_string());
			}
		}
		let Title = Lines.first().cloned().unwrap_or_default();
		if !push_block(&mut Out, &format!("## {I}. {}", esc(&Title))) {
			break;
		}
		let Rest: Vec<String> = Lines.iter().skip(1).map(|L| format!("- {}", esc(L))).collect();
		push_block(&mut Out, &Rest.join("\n"));
	}
	if Out.is_empty() {
		bail!(crate::tr::tr("Sunuda slayt bulunamadı"));
	}
	Ok(end(Out))

}

fn odf(path: &Path) -> Result<String> {

	let mut Zip = open_zip(path)?;
	let Xml = zip_text(&mut Zip, "content.xml").context(crate::tr::tr("Belgede metin bulunamadı"))?;
	let Doc = roxmltree::Document::parse(&Xml).context(crate::tr::tr("Belge okunamadı"))?;
	let mut Out = String::new();
	for N in Doc.descendants() {
		let Name = N.tag_name().name();
		if Name != "h" && Name != "p" {
			continue;
		}
		let Text: String = N.descendants().filter(|T| T.is_text()).filter_map(|T| T.text()).collect();
		let Block = if Name == "h" {
			let Level = attr(N, "outline-level").and_then(|L| L.parse::<usize>().ok()).unwrap_or(1).clamp(1, 6);
			format!("{} {}", "#".repeat(Level), esc(Text.trim()))
		} else {
			esc(Text.trim())
		};
		if !push_block(&mut Out, &Block) {
			break;
		}
	}
	Ok(end(Out))

}

fn ansi_char(Byte: u8, Codepage: u32) -> char {

	let Label = format!("windows-{Codepage}");
	let Enc = encoding_rs::Encoding::for_label(Label.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252);
	Enc.decode_without_bom_handling(&[Byte]).0.chars().next().unwrap_or('?')

}

const RTF_SKIP: &[&str] = &[
	"fonttbl", "colortbl", "stylesheet", "info", "pict", "object", "header", "footer", "headerl", "headerr", "footerl", "footerr", "footnote", "themedata", "colorschememapping",
	"latentstyles", "datastore", "listtable", "listoverridetable", "rsidtbl", "generator", "xmlnstbl", "mmathPr", "fldinst", "revtbl", "bkmkstart", "bkmkend",
];

fn rtf(Bytes: &[u8]) -> String {

	#[derive(Clone, Copy)]
	struct State {
		bold: bool,
		italic: bool,
		skip: bool,
		uc: usize,
	}
	let mut Stack: Vec<State> = Vec::new();
	let mut st = State { bold: false, italic: false, skip: false, uc: 1 };
	let mut Codepage = 1252u32;
	let mut Out = String::new();
	let mut para = Para::default();
	let mut pending_skip = 0usize;
	let mut I = 0;
	let N = Bytes.len();
	macro_rules! put {
		($s:expr) => {
			if !st.skip {
				if pending_skip > 0 {
					pending_skip -= 1;
				} else {
					para.text($s, st.bold, st.italic);
				}
			}
		};
	}
	while I < N && Out.len() <= OUT_MAX {
		match Bytes[I] {
			b'{' => {
				Stack.push(st);
				I += 1;
			}
			b'}' => {
				st = Stack.pop().unwrap_or(st);
				I += 1;
			}
			b'\\' => {
				I += 1;
				if I >= N {
					break;
				}
				let c = Bytes[I];
				if c.is_ascii_alphabetic() {
					let Start = I;
					while I < N && Bytes[I].is_ascii_alphabetic() {
						I += 1;
					}
					let Word = std::str::from_utf8(&Bytes[Start..I]).unwrap_or("");
					let NumStart = I;
					if I < N && (Bytes[I] == b'-' || Bytes[I].is_ascii_digit()) {
						I += 1;
						while I < N && Bytes[I].is_ascii_digit() {
							I += 1;
						}
					}
					let Num: Option<i32> = std::str::from_utf8(&Bytes[NumStart..I]).ok().and_then(|S| S.parse().ok());
					if I < N && Bytes[I] == b' ' {
						I += 1;
					}
					match Word {
						"par" | "sect" | "page" | "row" => {
							if !st.skip {
								let Done = std::mem::take(&mut para).finish();
								push_block(&mut Out, &Done);
							}
						}
						"line" => put!("\n"),
						"tab" | "cell" => put!("\t"),
						"b" => st.bold = Num != Some(0),
						"i" => st.italic = Num != Some(0),
						"plain" => (st.bold, st.italic) = (false, false),
						"ansicpg" => Codepage = Num.unwrap_or(1252).max(0) as u32,
						"uc" => st.uc = Num.unwrap_or(1).max(0) as usize,
						"u" => {
							if let Some(V) = Num {
								let Code = if V < 0 { (V + 65536) as u32 } else { V as u32 };
								if let Some(Ch) = char::from_u32(Code) {
									let mut b = [0u8; 4];
									put!(Ch.encode_utf8(&mut b));
								}
								if !st.skip {
									pending_skip = st.uc;
								}
							}
						}
						"emdash" => put!("—"),
						"endash" => put!("–"),
						"bullet" => put!("•"),
						"lquote" => put!("‘"),
						"rquote" => put!("’"),
						"ldblquote" => put!("“"),
						"rdblquote" => put!("”"),
						W if RTF_SKIP.contains(&W) => st.skip = true,
						_ => {}
					}
				} else {
					I += 1;
					match c {
						b'\'' => {
							let Hex = Bytes.get(I..I + 2).and_then(|H| std::str::from_utf8(H).ok()).and_then(|H| u8::from_str_radix(H, 16).ok());
							I = (I + 2).min(N);
							if let Some(b) = Hex {
								let mut Buf = [0u8; 4];
								put!(ansi_char(b, Codepage).encode_utf8(&mut Buf));
							}
						}
						b'*' => st.skip = true,
						b'~' => put!("\u{a0}"),
						b'\\' | b'{' | b'}' => {
							let S = [c];
							put!(std::str::from_utf8(&S).unwrap_or(""));
						}
						b'\r' | b'\n' => {
							if !st.skip {
								let Done = std::mem::take(&mut para).finish();
								push_block(&mut Out, &Done);
							}
						}
						_ => {}
					}
				}
			}
			b'\r' | b'\n' => I += 1,
			_ => {
				let Start = I;
				while I < N && !matches!(Bytes[I], b'{' | b'}' | b'\\' | b'\r' | b'\n') {
					I += 1;
				}
				if !st.skip {
					for &b in &Bytes[Start..I] {
						let mut Buf = [0u8; 4];
						let Ch = if b < 0x80 { b as char } else { ansi_char(b, Codepage) };
						put!(Ch.encode_utf8(&mut Buf));
					}
				}
			}
		}
	}
	push_block(&mut Out, &para.finish());
	end(Out)

}

fn strip_blocks(Html: &str, Tag: &str) -> String {

	let Lower = Html.to_ascii_lowercase();
	let (Open, Close) = (format!("<{Tag}"), format!("</{Tag}"));
	let mut Out = String::with_capacity(Html.len());
	let mut At = 0;
	while let Some(I) = Lower[At..].find(&Open) {
		let Start = At + I;
		let After = Lower.as_bytes().get(Start + Open.len()).copied().unwrap_or(b'>');
		if After.is_ascii_alphanumeric() {
			Out.push_str(&Html[At..Start + Open.len()]);
			At = Start + Open.len();
			continue;
		}
		Out.push_str(&Html[At..Start]);
		match Lower[Start..].find(&Close) {
			Some(J) => {
				let End = Start + J;
				At = Lower[End..].find('>').map_or(Html.len(), |K| End + K + 1);
			}
			None => {
				At = Html.len();
			}
		}
	}
	Out.push_str(&Html[At..]);
	Out

}

fn html(Bytes: &[u8]) -> String {

	let Head = String::from_utf8_lossy(&Bytes[..Bytes.len().min(4096)]).to_ascii_lowercase();
	let Named = Head.find("charset=").map(|I| {
		let Rest = Head[I + 8..].trim_start_matches(['"', '\'', ' ']);
		Rest.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).next().unwrap_or("").to_string()
	});
	let Enc = encoding_rs::Encoding::for_bom(Bytes)
		.map(|(E, _)| E)
		.or_else(|| Named.and_then(|L| encoding_rs::Encoding::for_label(L.as_bytes())))
		.unwrap_or(encoding_rs::UTF_8);
	clean_html(Enc.decode(Bytes).0.into_owned())

}

fn clean_html(mut Out: String) -> String {

	for Tag in ["script", "style", "noscript", "template", "svg", "head"] {
		Out = strip_blocks(&Out, Tag);
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Write;

	fn zip_of(path: &Path, Files: &[(&str, &str)]) {

		let mut Z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
		for (Name, Text) in Files {
			Z.start_file(*Name, zip::write::SimpleFileOptions::default()).unwrap();
			Z.write_all(Text.as_bytes()).unwrap();
		}
		Z.finish().unwrap();

	}

	fn tmp(Name: &str) -> std::path::PathBuf {

		let D = std::env::temp_dir().join(format!("fw-docs-{}", std::process::id()));
		std::fs::create_dir_all(&D).unwrap();
		D.join(Name)

	}

	#[test]
	fn word_document_becomes_markdown() {

		let P = tmp("a.docx");
		let Xml = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Rapor</w:t></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">Bu </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>önemli</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve"> bir </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>not</w:t></w:r><w:r><w:t>: 2*3</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr><w:r><w:t>madde</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Ad</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Tutar</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:p><w:r><w:t>a|b</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>5</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
</w:body></w:document>"#;
		zip_of(&P, &[("word/document.xml", Xml)]);
		assert_eq!(kind_of("docx", b"PK\x03\x04"), Some(Kind::Docx));
		let Doc::Markdown(Md) = read(&P, Kind::Docx, &|S| S.to_string()).unwrap() else { panic!() };
		assert!(Md.starts_with("# Rapor\n\n"), "{Md}");
		assert!(Md.contains("Bu **önemli bir** *not*: 2\\*3\n\n"), "{Md}");
		assert!(Md.contains("- madde\n\n"), "{Md}");
		assert!(Md.contains("| Ad | Tutar |\n| --- | --- |\n| a\\|b | 5 |\n"), "{Md}");

	}

	#[test]
	fn epub_is_a_document() {

		assert_eq!(kind_of("epub", b"PK\x03\x04"), Some(Kind::Epub));
		assert_eq!(kind_of("epub", b"not a zip"), None);

	}

	#[test]
	fn workbook_and_slides_become_markdown() {

		let P = tmp("a.xlsx");
		zip_of(
			&P,
			&[
				("xl/sharedStrings.xml", r#"<sst xmlns="x"><si><t>Ürün</t></si><si><r><t>Fi</t></r><r><t>yat</t></r></si><si><t>Elma</t></si></sst>"#),
				("xl/workbook.xml", r#"<workbook xmlns="x"><sheets><sheet name="Satış" sheetId="1"/></sheets></workbook>"#),
				(
					"xl/worksheets/sheet1.xml",
					r#"<worksheet xmlns="x"><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c></row><row r="2"><c r="A2" t="s"><v>2</v></c><c r="C2"><v>12.5</v></c></row></sheetData></worksheet>"#,
				),
			],
		);
		let Doc::Markdown(Md) = read(&P, Kind::Xlsx, &|S| S.to_string()).unwrap() else { panic!() };
		assert_eq!(Md, "## Satış\n\n| Ürün | Fiyat |  |\n| --- | --- | --- |\n| Elma |  | 12.5 |\n\n");
		assert_eq!(column_of("A1"), 0);
		assert_eq!(column_of("AB7"), 27);

		let P = tmp("a.pptx");
		let Slide = |T: &str, b: &str| format!(r#"<p:sld xmlns:p="p" xmlns:a="a"><p:sp><p:txBody><a:p><a:r><a:t>{T}</a:t></a:r></a:p></p:txBody></p:sp><p:sp><p:txBody><a:p><a:r><a:t>{b}</a:t></a:r></a:p><a:p/></p:txBody></p:sp></p:sld>"#);
		zip_of(&P, &[("ppt/slides/slide1.xml", &Slide("Giriş", "ilk madde")), ("ppt/slides/slide2.xml", &Slide("Sonuç", "son"))]);
		let Doc::Markdown(Md) = read(&P, Kind::Pptx, &|S| S.to_string()).unwrap() else { panic!() };
		assert_eq!(Md, "## 1. Giriş\n\n- ilk madde\n\n## 2. Sonuç\n\n- son\n\n");

	}

	#[test]
	fn a_uyap_document_becomes_markdown() {

		let Text = "Esas No: 2026/1\nderin\nBAŞLIK\nDAVACI\t: Ali 😀 Veli\nSilinen söz kalır\nbir\naçıklama\niki\nalt\nmadde\n\u{200b}\nA\nB\nC\n\u{200b}\nİkinci sayfa\n";
		let Off = |Needle: &str| Text[..Text.find(Needle).unwrap()].encode_utf16().count();
		let Len = |S: &str| S.encode_utf16().count();
		let Run = |S: &str, More: &str| format!(r#"<content resolver="hvl-default" {More} startOffset="{}" length="{}"/>"#, Off(S), Len(S));
		let Content = format!(
			r#"<?xml version="1.0" encoding="UTF-8" ?>

<template format_id="1.8" >
<content><![CDATA[{Text}]]></content><properties><pageFormat mediaSizeName="1"/></properties>
<elements resolver="hvl-default" >
<header startPage="2"><paragraph>{}</paragraph></header>
<paragraph Numbered="true" ListLevel="3" ListId="4">{}</paragraph>
<paragraph Alignment="1">{}</paragraph>
<paragraph>{}<tab resolver="hvl-default" startOffset="{}" length="1"/>{}</paragraph>
<paragraph>{}{}</paragraph>
<paragraph Numbered="true" NumberType="NUMBER_TYPE_NUMBER_TRE" ListLevel="1" ListId="7">{}</paragraph>
<paragraph>{}</paragraph>
<paragraph Numbered="true" NumberType="NUMBER_TYPE_NUMBER_TRE" ListLevel="1" ListId="7">{}</paragraph>
<paragraph Numbered="true" NumberType="NUMBER_TYPE_NUMBER_TRE" ListLevel="2" ListId="7">{}</paragraph>
<paragraph Bulleted="true" BulletType="BULLET_TYPE_ELLIPSE" ListLevel="1" ListId="9">{}</paragraph>
<table tableName="Sabit" columnCount="2" columnSpans="170,100"><row rowType="dataRow"><cell><paragraph>{}</paragraph></cell><cell><paragraph>{}</paragraph></cell></row><row columnSpans="270"><cell><paragraph>{}</paragraph></cell></row></table>
<page-break><paragraph></paragraph></page-break>
<paragraph>{}</paragraph>
<footer pageNumber-spec="x"><paragraph></paragraph></footer>
</elements>
<styles><style name="default" family="Dialog" size="12" /></styles>
</template>"#,
			Run("Esas No: 2026/1", ""),
			Run("derin", ""),
			Run("BAŞLIK", r#"bold="true""#),
			Run("DAVACI", r#"bold="true" underline="true""#),
			Off("\t"),
			Run(": Ali 😀 Veli", ""),
			Run("Silinen söz", r#"strikethrough="true""#),
			Run(" kalır", r#"italic="true""#),
			Run("bir", ""),
			Run("açıklama", ""),
			Run("iki", ""),
			Run("alt", ""),
			Run("madde", ""),
			Run("A", ""),
			Run("B", r#"bold="true""#),
			Run("C", ""),
			Run("İkinci sayfa", ""),
		);
		let Notes = r#"<?xml version="1.0" encoding="UTF-8" ?>
<template format_id="1.8" ><content><![CDATA[Bu kısım önemli
]]></content>
<elements resolver="hvl-default" ><comment type="1" strtOffs="3" endOffs="9" indx="0" time="1" usr="Deneme Büro"><paragraph><content startOffset="0" length="16"/></paragraph></comment></elements>
</template>"#;
		let P = tmp("a.udf");
		zip_of(&P, &[("content.xml", &Content), ("comments.xml", Notes), ("sign.sgn", "x")]);
		assert_eq!(kind_of("udf", b"PK\x03\x04"), Some(Kind::Udf));
		assert_eq!(kind_of("udf", b"not a zip"), None);
		let Doc::Markdown(Md) = read(&P, Kind::Udf, &|S| S.to_string()).unwrap() else { panic!() };
		assert_eq!(
			Md,
			"Esas No: 2026/1\n\n1. derin\n\n**BAŞLIK**\n\n**DAVACI**\t: Ali 😀 Veli\n\n~~Silinen söz~~ *kalır*\n\n1. bir\n\naçıklama\n\n2. iki\n\n   1. alt\n\n- madde\n\n| A | **B** |\n| --- | --- |\n| C |  |\n\n---\n\nİkinci sayfa\n\n### Notlar\n\n- **Deneme Büro:** Bu kısım önemli\n\n*Belgede bir imza var (doğrulanmadı)*\n\n"
		);
		let P = tmp("b.udf");
		zip_of(&P, &[("content.xml", &Content)]);
		let Doc::Markdown(Md) = read(&P, Kind::Udf, &|S| S.to_string()).unwrap() else { panic!() };
		assert!(Md.ends_with("İkinci sayfa\n\n"), "{Md}");
		let P = tmp("c.udf");
		zip_of(&P, &[("content.xml", "<template><elements/></template>"), ("other.xml", "<a/>")]);
		assert!(read(&P, Kind::Udf, &|S| S.to_string()).is_err());
		let P = tmp("d.udf");
		zip_of(&P, &[("content.xml", r#"<template><content><![CDATA[kısa]]></content><elements><paragraph><content startOffset="2" length="900"/></paragraph><paragraph><content startOffset="900" length="5"/></paragraph></elements></template>"#)]);
		let Doc::Markdown(Md) = read(&P, Kind::Udf, &|S| S.to_string()).unwrap() else { panic!() };
		assert_eq!(Md, "sa\n\n");

	}

	#[test]
	fn rtf_becomes_markdown() {

		let Src = br"{\rtf1\ansi\ansicpg1254\deff0{\fonttbl{\f0 Arial;}}{\colortbl;\red0\green0\blue0;}{\*\generator Riched20;}\pard Merhaba {\b kal\'fdn} ve {\i e\u287?ik}\par \'dd\'fe \u8364?5 \{tamam\}\line ikinci sat\u305?r\par}";
		let Md = rtf(Src);
		assert_eq!(Md, "Merhaba **kalın** ve *eğik*\n\nİş €5 {tamam}  \nikinci satır\n\n");
		assert_eq!(kind_of("rtf", br"{\rtf1\ansi"), Some(Kind::Rtf));

	}

	#[test]
	fn html_loses_scripts_and_keeps_its_encoding() {

		let Page = b"<html><head><meta charset=\"windows-1254\"><style>p{color:red}</style></head><body><SCRIPT>alert(1)</SCRIPT><p>\xdd\xfe <styles>x</styles></p></body></html>";
		let Out = html(Page);
		assert!(!Out.to_lowercase().contains("alert") && !Out.contains("color:red"), "{Out}");
		assert!(Out.contains("<p>İş <styles>x</styles></p>"), "{Out}");
		assert!(html("<p>çğ</p>".as_bytes()).contains("çğ"));

	}
}

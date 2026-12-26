use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextFormat {
	Txt,
	Md,
	Html,
}

pub const MAX_TEXT_BYTES: u64 = 64 * 1024 * 1024;

impl TextFormat {
	pub const ALL: [TextFormat; 3] = [TextFormat::Txt, TextFormat::Md, TextFormat::Html];

	pub fn of_ext(Ext: &str) -> Option<TextFormat> {
		match Ext {
			"txt" | "text" => Some(TextFormat::Txt),
			"md" | "markdown" => Some(TextFormat::Md),
			"html" | "htm" => Some(TextFormat::Html),
			_ => None,
		}
	}

	pub fn ext(self) -> &'static str {
		match self {
			TextFormat::Txt => "txt",
			TextFormat::Md => "md",
			TextFormat::Html => "html",
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			TextFormat::Txt => "TXT",
			TextFormat::Md => "Markdown",
			TextFormat::Html => "HTML",
		}
	}

	fn targets(self) -> &'static [TextFormat] {
		match self {
			TextFormat::Txt => &[TextFormat::Md, TextFormat::Html],
			TextFormat::Md => &[TextFormat::Html, TextFormat::Txt],
			TextFormat::Html => &[TextFormat::Txt],
		}
	}
}

pub fn text_targets<'a>(Exts: impl IntoIterator<Item = &'a str>) -> Vec<TextFormat> {

	let mut Common: Option<Vec<TextFormat>> = None;
	for Ext in Exts {
		let Some(F) = TextFormat::of_ext(Ext) else { return Vec::new() };
		Common = Some(match Common {
			None => F.targets().to_vec(),
			Some(SoFar) => SoFar.into_iter().filter(|T| F.targets().contains(T)).collect(),
		});
	}
	Common.unwrap_or_default()

}

pub fn decode_text(Bytes: &[u8]) -> String {

	if let Some(Rest) = Bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
		return String::from_utf8_lossy(Rest).into_owned();
	}
	let Utf16 = |Rest: &[u8], Le: bool| {
		let Units: Vec<u16> = Rest.chunks_exact(2).map(|C| if Le { u16::from_le_bytes([C[0], C[1]]) } else { u16::from_be_bytes([C[0], C[1]]) }).collect();
		String::from_utf16_lossy(&Units)
	};
	if let Some(Rest) = Bytes.strip_prefix(&[0xFF, 0xFE]) {
		return Utf16(Rest, true);
	}
	if let Some(Rest) = Bytes.strip_prefix(&[0xFE, 0xFF]) {
		return Utf16(Rest, false);
	}
	let Bad = match std::str::from_utf8(Bytes) {
		Ok(Text) => return Text.to_string(),
		Err(Bad) => Bad,
	};
	if Bad.error_len().is_none() || !Bytes[..Bad.valid_up_to()].is_ascii() {
		return String::from_utf8_lossy(Bytes).into_owned();
	}
	const HIGH: [char; 32] = [
		'\u{20AC}', '\u{81}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}',
		'\u{2039}', '\u{0152}', '\u{8D}', '\u{8E}', '\u{8F}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}',
		'\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{9D}', '\u{9E}', '\u{0178}',
	];
	Bytes
		.iter()
		.map(|&B| match B {
			0x80..=0x9F => HIGH[usize::from(B - 0x80)],
			0xD0 => 'Ğ',
			0xDD => 'İ',
			0xDE => 'Ş',
			0xF0 => 'ğ',
			0xFD => 'ı',
			0xFE => 'ş',
			B => B as char,
		})
		.collect()

}

pub fn convert_text(Text: &str, From: TextFormat, To: TextFormat, Title: &str) -> anyhow::Result<String> {

	let Text = Text.replace("\r\n", "\n");
	Ok(match (From, To) {
		(TextFormat::Txt, TextFormat::Md) => plain_to_markdown(&Text),
		(TextFormat::Txt, TextFormat::Html) => page(Title, &plain_to_html_body(&Text)),
		(TextFormat::Md, TextFormat::Html) => {
			let mut Options = markdown::Options::gfm();
			Options.compile.allow_dangerous_html = true;
			let Body = markdown::to_html_with_options(&Text, &Options).map_err(|M| anyhow::anyhow!("{M}"))?;
			page(Title, &Body)
		}
		(TextFormat::Md, TextFormat::Txt) => {
			let Tree = markdown::to_mdast(&Text, &markdown::ParseOptions::gfm()).map_err(|M| anyhow::anyhow!("{M}"))?;
			let mut Out = String::new();
			md_plain(&Tree, &mut Out, 0);
			tidy_lines(&Out)
		}
		(TextFormat::Html, TextFormat::Txt) => html_to_plain(&Text),
		(A, B) => anyhow::bail!("{} cannot be turned into {}", A.label(), B.label()),
	})

}

pub fn convert_text_file(Source: &Path, To: TextFormat) -> anyhow::Result<PathBuf> {

	let From = TextFormat::of_ext(&crate::ext_of(Source)).ok_or_else(|| anyhow::anyhow!("{} is no text file the converter takes", Source.display()))?;
	let Size = std::fs::metadata(Source)?.len();
	anyhow::ensure!(Size <= MAX_TEXT_BYTES, "the file is larger than {} MB", MAX_TEXT_BYTES / 1024 / 1024);
	let Text = decode_text(&std::fs::read(Source)?);
	let Title = Source.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_default();
	let Out = convert_text(&Text, From, To, &Title)?;
	let Dir = Source.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", Source.display()))?;
	Ok(crate::write_new(Dir, &crate::target_name(Source, To.ext()), Out.as_bytes())?)

}

fn plain_to_markdown(Text: &str) -> String {

	let Lines: Vec<&str> = Text.split('\n').collect();
	let mut Out = String::with_capacity(Text.len() + Text.len() / 8);
	for (I, Line) in Lines.iter().enumerate() {
		let mut Esc = String::with_capacity(Line.len());
		for C in Line.chars() {
			if matches!(C, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '~') {
				Esc.push('\\');
			}
			Esc.push(C);
		}
		let Lead = Esc.len() - Esc.trim_start().len();
		let (Pad, Rest) = Esc.split_at(Lead);
		let Digits = Rest.chars().take_while(char::is_ascii_digit).count();
		let Rest = if Rest.starts_with(['#', '-', '+', '=']) {
			format!("\\{Rest}")
		} else if Digits > 0 && Rest[Digits..].starts_with(['.', ')']) {
			format!("{}\\{}", &Rest[..Digits], &Rest[Digits..])
		} else {
			Rest.to_string()
		};
		let Pad = if Lead >= 4 { Pad.replace(' ', "&#32;") } else { Pad.to_string() };
		Out.push_str(&Pad);
		Out.push_str(&Rest);
		let NextBlank = Lines.get(I + 1).is_none_or(|L| L.trim().is_empty());
		if I + 1 < Lines.len() {
			if !Line.trim().is_empty() && !NextBlank {
				Out.push('\\');
			}
			Out.push('\n');
		}
	}
	Out

}

fn plain_to_html_body(Text: &str) -> String {

	let mut Out = String::new();
	for Para in Text.split("\n\n").map(|P| P.trim_matches('\n')).filter(|P| !P.trim().is_empty()) {
		Out.push_str("<p>");
		Out.push_str(&escape_html(Para).replace('\n', "<br>\n"));
		Out.push_str("</p>\n");
	}
	Out

}

pub(crate) fn escape_html(S: &str) -> String {

	let mut Out = String::with_capacity(S.len());
	for C in S.chars() {
		match C {
			'&' => Out.push_str("&amp;"),
			'<' => Out.push_str("&lt;"),
			'>' => Out.push_str("&gt;"),
			'"' => Out.push_str("&quot;"),
			C => Out.push(C),
		}
	}
	Out

}

pub(crate) fn page(Title: &str, Body: &str) -> String {
	format!(
		"<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none'; object-src 'none'; frame-src 'none'; base-uri 'none'\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<style>\nbody {{ font-family: system-ui, sans-serif; max-width: 46em; margin: 2em auto; padding: 0 1em; line-height: 1.55; }}\npre, code {{ font-family: ui-monospace, Consolas, monospace; }}\npre {{ overflow-x: auto; padding: .8em; background: #f4f4f4; }}\ntable {{ border-collapse: collapse; }}\nth, td {{ border: 1px solid #ccc; padding: .3em .6em; }}\nimg {{ max-width: 100%; }}\n</style>\n</head>\n<body>\n{}</body>\n</html>\n",
		escape_html(Title),
		Body
	)
}

fn md_plain(node: &markdown::mdast::Node, Out: &mut String, Depth: usize) {

	use markdown::mdast::Node;
	let Kids = |Out: &mut String, Depth: usize| {
		for C in node.children().into_iter().flatten() {
			md_plain(C, Out, Depth);
		}
	};
	let BlockEnd = |Out: &mut String| {
		if !Out.ends_with("\n\n") {
			Out.push_str(if Out.ends_with('\n') { "\n" } else { "\n\n" });
		}
	};
	match node {
		Node::Text(T) => Out.push_str(&T.value),
		Node::InlineCode(C) => Out.push_str(&C.value),
		Node::InlineMath(M) => Out.push_str(&M.value),
		Node::Break(_) => Out.push('\n'),
		Node::Code(C) => {
			Out.push_str(&C.value);
			BlockEnd(Out);
		}
		Node::Math(M) => {
			Out.push_str(&M.value);
			BlockEnd(Out);
		}
		Node::Html(H) => {
			let V = H.value.trim();
			if V.eq_ignore_ascii_case("<br>") || V.eq_ignore_ascii_case("<br/>") || V.eq_ignore_ascii_case("<br />") {
				Out.push('\n');
			} else {
				let Words = html_to_plain(V);
				Out.push_str(Words.trim_end());
				if H.value.contains('\n') && !Words.trim().is_empty() {
					BlockEnd(Out);
				}
			}
		}
		Node::Yaml(_) | Node::Toml(_) | Node::Definition(_) => {}
		Node::Image(I) => Out.push_str(&I.alt),
		Node::ImageReference(I) => Out.push_str(&I.alt),
		Node::Link(L) => {
			let At = Out.len();
			Kids(Out, Depth);
			let Words = Out[At..].to_string();
			let Bare = L.url.trim_start_matches("mailto:");
			if !L.url.is_empty() && Words.trim() != Bare && !L.url.starts_with('#') {
				let _ = write!(Out, " ({})", L.url);
			}
		}
		Node::ThematicBreak(_) => {
			Out.push_str("----------");
			BlockEnd(Out);
		}
		Node::List(List) => {
			let mut N = List.start.unwrap_or(1);
			for Item in &List.children {
				Out.push_str(&"  ".repeat(Depth));
				if List.ordered {
					let _ = write!(Out, "{N}. ");
					N += 1;
				} else {
					Out.push_str("- ");
				}
				if let Node::ListItem(Li) = Item {
					if let Some(Done) = Li.checked {
						Out.push_str(if Done { "[x] " } else { "[ ] " });
					}
					let mut Inner = String::new();
					for C in &Li.children {
						md_plain(C, &mut Inner, Depth + 1);
					}
					let Inner = Inner.replace("\n\n", "\n");
					Out.push_str(Inner.trim_end_matches('\n'));
					Out.push('\n');
				} else {
					md_plain(Item, Out, Depth + 1);
				}
			}
			if Depth == 0 {
				BlockEnd(Out);
			}
		}
		Node::TableRow(_) => {
			let Cells: Vec<String> = node
				.children()
				.into_iter()
				.flatten()
				.map(|C| {
					let mut S = String::new();
					md_plain(C, &mut S, Depth);
					S.trim().to_string()
				})
				.collect();
			Out.push_str(&Cells.join("\t"));
			Out.push('\n');
		}
		Node::Table(_) => {
			Kids(Out, Depth);
			BlockEnd(Out);
		}
		Node::Paragraph(_) | Node::Heading(_) | Node::Blockquote(_) | Node::FootnoteDefinition(_) => {
			Kids(Out, Depth);
			BlockEnd(Out);
		}
		_ => Kids(Out, Depth),
	}

}

fn tidy_lines(S: &str) -> String {

	let mut Out = String::with_capacity(S.len());
	let mut Blank = 0;
	for Line in S.split('\n') {
		let Line = Line.trim_end();
		if Line.is_empty() {
			Blank += 1;
			if Blank > 1 || Out.is_empty() {
				continue;
			}
		} else {
			Blank = 0;
		}
		Out.push_str(Line);
		Out.push('\n');
	}
	while Out.ends_with("\n\n") {
		Out.pop();
	}
	Out

}

fn html_to_plain(Html: &str) -> String {

	const BLOCKS: &[&str] = &[
		"p", "div", "br", "hr", "h1", "h2", "h3", "h4", "h5", "h6", "li", "ul", "ol", "tr", "table", "blockquote", "pre", "section", "article",
		"header", "footer", "nav", "aside", "main", "figure", "figcaption", "dl", "dt", "dd", "address", "form", "fieldset", "details", "summary",
	];
	const SKIP: &[&str] = &["script", "style", "head", "noscript", "template", "svg", "title"];
	let mut Out = String::with_capacity(Html.len() / 2);
	let mut Rest = Html;
	let mut Pre = 0usize;
	let mut Skip: Option<String> = None;
	let PushText = |Out: &mut String, Text: &str, Pre: bool| {
		let Text = decode_entities(Text);
		if Pre {
			Out.push_str(&Text);
			return;
		}
		for (I, Word) in Text.split_whitespace().enumerate() {
			let StartsSpace = I > 0 || Text.starts_with(char::is_whitespace);
			if StartsSpace && !Out.is_empty() && !Out.ends_with([' ', '\n', '\t']) {
				Out.push(' ');
			}
			Out.push_str(Word);
		}
		if Text.ends_with(char::is_whitespace) && !Text.trim().is_empty() {
			Out.push(' ');
		}
	};
	while !Rest.is_empty() {
		let Some(Lt) = Rest.find('<') else {
			if Skip.is_none() {
				PushText(&mut Out, Rest, Pre > 0);
			}
			break;
		};
		if Skip.is_none() {
			PushText(&mut Out, &Rest[..Lt], Pre > 0);
		}
		Rest = &Rest[Lt..];
		if let Some(After) = Rest.strip_prefix("<!--") {
			Rest = After.find("-->").map_or("", |E| &After[E + 3..]);
			continue;
		}
		let Some(Gt) = Rest.find('>') else { break };
		let Tag = &Rest[1..Gt];
		Rest = &Rest[Gt + 1..];
		let Closing = Tag.starts_with('/');
		let Name: String = Tag.trim_start_matches('/').chars().take_while(|C| C.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
		if let Some(S) = &Skip {
			if Closing && Name == *S {
				Skip = None;
			}
			continue;
		}
		if !Closing && SKIP.contains(&Name.as_str()) && !Tag.ends_with('/') {
			Skip = Some(Name);
			continue;
		}
		if Name == "pre" {
			Pre = if Closing { Pre.saturating_sub(1) } else { Pre + 1 };
		}
		if Name == "td" || Name == "th" {
			if Closing {
				Out.push('\t');
			}
			continue;
		}
		if Name == "li" && !Closing {
			if !Out.ends_with('\n') && !Out.is_empty() {
				Out.push('\n');
			}
			Out.push_str("- ");
			continue;
		}
		if BLOCKS.contains(&Name.as_str()) {
			while Out.ends_with([' ', '\t']) {
				Out.pop();
			}
			if !Out.is_empty() && !Out.ends_with('\n') {
				Out.push('\n');
			}
			if Closing && matches!(Name.as_str(), "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "table" | "blockquote" | "pre" | "ul" | "ol") {
				Out.push('\n');
			}
		}
	}
	tidy_lines(&Out)

}

pub(crate) fn decode_entities(S: &str) -> String {

	if !S.contains('&') {
		return S.to_string();
	}
	let mut Out = String::with_capacity(S.len());
	let mut Rest = S;
	while let Some(Amp) = Rest.find('&') {
		Out.push_str(&Rest[..Amp]);
		Rest = &Rest[Amp..];
		let End = Rest[1..].find(';').map(|E| E + 1).filter(|&E| E <= 12);
		let Some(End) = End else {
			Out.push('&');
			Rest = &Rest[1..];
			continue;
		};
		let Name = &Rest[1..End];
		let Ch = match Name {
			"amp" => Some('&'),
			"lt" => Some('<'),
			"gt" => Some('>'),
			"quot" => Some('"'),
			"apos" => Some('\''),
			"nbsp" => Some('\u{a0}'),
			"mdash" => Some('—'),
			"ndash" => Some('–'),
			"hellip" => Some('…'),
			"laquo" => Some('«'),
			"raquo" => Some('»'),
			"ldquo" => Some('“'),
			"rdquo" => Some('”'),
			"lsquo" => Some('‘'),
			"rsquo" => Some('’'),
			"copy" => Some('©'),
			"reg" => Some('®'),
			"euro" => Some('€'),
			N if N.starts_with("#x") || N.starts_with("#X") => u32::from_str_radix(&N[2..], 16).ok().and_then(char::from_u32),
			N if N.starts_with('#') => N[1..].parse::<u32>().ok().and_then(char::from_u32),
			_ => None,
		};
		if Name == "shy" {
			Rest = &Rest[End + 1..];
			continue;
		}
		match Ch {
			Some(C) => {
				Out.push(C);
				Rest = &Rest[End + 1..];
			}
			None => {
				Out.push('&');
				Rest = &Rest[1..];
			}
		}
	}
	Out.push_str(Rest);
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_selection_gets_the_targets_every_file_has() {

		assert_eq!(text_targets(["txt"]), [TextFormat::Md, TextFormat::Html]);
		assert_eq!(text_targets(["md", "markdown"]), [TextFormat::Html, TextFormat::Txt]);
		assert_eq!(text_targets(["txt", "md"]), [TextFormat::Html], "the one both have");
		assert_eq!(text_targets(["htm"]), [TextFormat::Txt]);
		assert!(text_targets(["txt", "png"]).is_empty());
		assert!(text_targets([]).is_empty());

	}

	#[test]
	fn text_bytes_are_read_with_or_without_a_mark() {

		assert_eq!(decode_text(b"\xEF\xBB\xBF\xC3\xA7ay"), "çay");
		assert_eq!(decode_text("çay".as_bytes()), "çay");
		assert_eq!(decode_text(&[0xFF, 0xFE, b'a', 0, 0xE7, 0]), "aç");
		assert_eq!(decode_text(&[0xFE, 0xFF, 0, b'a']), "a");

	}

	#[test]
	fn a_turkish_ansi_text_file_keeps_its_letters() {

		let Ansi = [0xDE, b'i', b'r', b'k', b'e', b't', b' ', 0xFD, 0xF0, 0xFC, 0xFE, 0xF6, 0xE7, b' ', 0x80, b'5'];
		assert_eq!(decode_text(&Ansi), "Şirket ığüşöç €5");

	}

	#[test]
	fn a_utf8_text_file_with_a_bad_byte_stays_utf8() {

		let mut Cut = "kardeş ve ş".as_bytes().to_vec();
		Cut.pop();
		assert_eq!(decode_text(&Cut), "kardeş ve \u{FFFD}");
		assert_eq!(decode_text(b"\xC5\x9Fey \xFE"), "şey \u{FFFD}");

	}

	#[test]
	fn plain_text_as_markdown_reads_back_the_same() {

		let Text = "# not a heading\n- not a list\n1. not numbered\nsome *stars* and _under_ [box] <tag>\nnext line\n\nnew paragraph\n    indented";
		let Md = convert_text(Text, TextFormat::Txt, TextFormat::Md, "t").unwrap();
		let Back = convert_text(&Md, TextFormat::Md, TextFormat::Txt, "t").unwrap();
		let Want = "# not a heading\n- not a list\n1. not numbered\nsome *stars* and _under_ [box] <tag>\nnext line\n\nnew paragraph\n    indented\n";
		assert_eq!(Back, Want, "{Md}");

	}

	#[test]
	fn markdown_becomes_a_page_and_its_words() {

		let Md = "# Title\n\nSome **bold** and a [link](https://example.com).\n\n- one\n- [x] two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n<script>alert(1)</script>\n";
		let Html = convert_text(Md, TextFormat::Md, TextFormat::Html, "My <notes>").unwrap();
		assert!(Html.starts_with("<!DOCTYPE html>") && Html.contains("<meta charset=\"utf-8\">"));
		assert!(Html.contains("<title>My &lt;notes&gt;</title>"));
		assert!(Html.contains("<h1>Title</h1>") && Html.contains("<strong>bold</strong>") && Html.contains("<table>"));
		assert!(Html.contains("<meta http-equiv=\"Content-Security-Policy\" content=\"script-src 'none';"), "no script of the Markdown runs");
		let Txt = convert_text(Md, TextFormat::Md, TextFormat::Txt, "").unwrap();
		assert_eq!(Txt, "Title\n\nSome bold and a link (https://example.com).\n\n- one\n- [x] two\n\na\tb\n1\t2\n");
		let Readme = "<p align=\"center\">\n  <b>A file manager.</b><br>\n  Written in Rust.\n</p>\n\nText.\n";
		assert_eq!(convert_text(Readme, TextFormat::Md, TextFormat::Txt, "").unwrap(), "A file manager.\nWritten in Rust.\n\nText.\n");

	}

	#[test]
	fn plain_text_as_a_page_keeps_its_paragraphs_and_lines() {

		let Html = convert_text("a < b\nnext\r\n\r\nsecond", TextFormat::Txt, TextFormat::Html, "x").unwrap();
		assert!(Html.contains("<p>a &lt; b<br>\nnext</p>\n<p>second</p>"), "{Html}");

	}

	#[test]
	fn a_page_becomes_its_words() {

		let Html = "<html><head><title>T</title><style>p{color:red}</style></head><body>\n<h1>Head&shy;ing</h1><p>One   two\n three &amp; four&nbsp;five &#8364; &#x41;</p>\
            <!-- gone --><script>var x = '<p>';</script><ul><li>a</li><li>b <b>bold</b></li></ul><table><tr><td>1</td><td>2</td></tr></table>\
            <pre>  keep\n    this</pre>after<br>line</body></html>";
		assert_eq!(
			html_to_plain(Html),
			"Heading\n\nOne two three & four five € A\n\n- a\n- b bold\n\n1\t2\n\n  keep\n    this\n\nafter\nline\n"
		);

	}

	#[test]
	fn a_pair_that_is_not_offered_is_an_error() {

		assert!(convert_text("x", TextFormat::Html, TextFormat::Md, "").is_err());
		assert!(convert_text("x", TextFormat::Txt, TextFormat::Txt, "").is_err());

	}

	#[test]
	fn a_text_file_is_written_beside_itself_and_never_over_another() {

		let Dir = std::env::temp_dir().join(format!("fw-text-convert-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Src = Dir.join("notes.md");
		std::fs::write(&Src, "# Hi\n").unwrap();
		std::fs::write(Dir.join("notes.html"), "taken").unwrap();
		let Made = convert_text_file(&Src, TextFormat::Html).unwrap();
		assert_eq!(Made, Dir.join("notes (2).html"));
		assert!(std::fs::read_to_string(&Made).unwrap().contains("<h1>Hi</h1>"));
		assert_eq!(std::fs::read_to_string(Dir.join("notes.html")).unwrap(), "taken");
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

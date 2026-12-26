use gpui::*;
use fw_ui::text::Markdown;
use super::document::DocView;

use crate::look::viewer::{Prepared, Probe, Viewer};
use crate::t;

const EXTENSIONS: &[&str] = &["md", "markdown", "mdx", "mdown", "mkd", "mkdn", "rmd", "qmd", "ipynb"];
const READ_MAX: usize = 2 << 20;

#[derive(Default)]
pub struct MarkdownViewer {
	view: Option<Entity<DocView>>,
}

pub(crate) fn parse(Source: &str) -> Markdown {
	Markdown::parse(&html_blocks_as_text(&github_alerts(Source)), open_link)
}

pub(super) fn open_link(Url: &str, Window: &mut Window, Cx: &mut App) {

	if is_web_link(Url) {
		Cx.open_url(Url);
		return;
	}
	let Target = Url.to_string();
	crate::prompt::show(
		crate::t!("Bu bağlantı açılsın mı?"),
		Some(format!("{}\n\n{Url}", crate::t!("Bu bağlantı bir web sayfası değil. Açılınca bir program başlayabilir ya da başka bir bilgisayardaki bir klasöre bağlanılabilir:"))),
		None,
		vec![
			crate::prompt::Button::new(crate::t!("Aç"), crate::prompt::Kind::Danger, move |_, _, Cx| {
				Cx.open_url(&Target);
				Ok(())
			}),
			crate::prompt::Button::cancel(),
		],
		Window,
		Cx,
	);

}

fn is_web_link(Url: &str) -> bool {

	let Url = Url.trim_start();
	Url.split_once(':').is_some_and(|(Scheme, _)| ["http", "https", "mailto"].iter().any(|S| Scheme.eq_ignore_ascii_case(S)))

}

fn read(Path: &std::path::Path) -> std::io::Result<String> {

	use std::io::Read;
	let mut Buf = Vec::new();
	std::fs::File::open(Path)?.take(READ_MAX as u64).read_to_end(&mut Buf)?;
	let S = String::from_utf8_lossy(&Buf).into_owned();
	Ok(S.trim_start_matches('\u{feff}').to_string())

}

pub(crate) fn github_alerts(Md: &str) -> String {

	const KINDS: [(&str, &str); 5] = [("NOTE", "Note"), ("TIP", "Tip"), ("IMPORTANT", "Important"), ("WARNING", "Warning"), ("CAUTION", "Caution")];
	let mut Out = String::with_capacity(Md.len() + 64);
	let mut Fence: Option<&str> = None;
	for Line in Md.lines() {
		let T = Line.trim_start();
		if let Some(F) = Fence {
			if T.starts_with(F) {
				Fence = None;
			}
		} else if T.starts_with("```") || T.starts_with("~~~") {
			Fence = Some(&T[..3]);
		} else if let Some(Rest) = T.strip_prefix('>')
			&& let Some(Inner) = Rest.trim_start().strip_prefix("[!")
			&& let Some((Kind, After)) = Inner.split_once(']')
			&& let Some((_, Title)) = KINDS.iter().find(|(K, _)| K.eq_ignore_ascii_case(Kind))
		{
			let Indent = &Line[..Line.len() - T.len()];
			let After = After.trim();
			Out.push_str(Indent);
			Out.push_str("> **");
			Out.push_str(Title);
			Out.push_str("**");
			if !After.is_empty() {
				Out.push(' ');
				Out.push_str(After);
			}
			Out.push_str("
");
			Out.push_str(Indent);
			Out.push_str(">
");
			continue;
		}
		Out.push_str(Line);
		Out.push('\n');
	}
	Out

}

pub(crate) fn html_blocks_as_text(Md: &str) -> String {

	let mut Out = String::with_capacity(Md.len());
	let (mut Fence, mut InBlock, mut InComment, mut PrevBlank) = (None::<&str>, false, false, true);
	for Line in Md.lines() {
		let T = Line.trim_start();
		let Lead = Line.len() - T.len();
		if let Some(F) = Fence {
			if T.starts_with(F) {
				Fence = None;
			}
		} else if !InBlock && !InComment && Lead < 4 && (T.starts_with("```") || T.starts_with("~~~")) {
			Fence = Some(&T[..3]);
		} else if T.is_empty() && !InComment {
			InBlock = false;
		} else if InBlock || InComment || (Lead < 4 && starts_html_block(T, PrevBlank)) {
			InBlock = true;
			let Text = strip_tags(Line, &mut InComment);
			let Text = Text.trim();
			if !Text.is_empty() {
				Out.push_str(Text);
				Out.push('\n');
			}
			PrevBlank = false;
			continue;
		}
		PrevBlank = T.is_empty();
		Out.push_str(Line);
		Out.push('\n');
	}
	if !Md.ends_with('\n') {
		Out.pop();
	}
	Out

}

pub(crate) fn html_page_as_text(Html: &str) -> String {

	const BREAK_BEFORE: &[&str] = &[
		"p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "tr", "br", "table", "ul", "ol", "blockquote", "section", "article", "pre",
		"hr", "header", "footer", "nav", "main", "aside", "figure", "figcaption", "dt", "dd", "details", "summary",
	];
	let mut Spaced = String::with_capacity(Html.len() + Html.len() / 16);
	let mut Rest = Html;
	while let Some(I) = Rest.find('<') {
		Spaced.push_str(&Rest[..I]);
		let After = &Rest[I + 1..];
		let After = After.strip_prefix('/').unwrap_or(After);
		let Name: String = After.chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
		if BREAK_BEFORE.contains(&Name.as_str()) {
			Spaced.push_str("\n\n");
		}
		Spaced.push('<');
		Rest = &Rest[I + 1..];
	}
	Spaced.push_str(Rest);
	let mut Out = String::with_capacity(Spaced.len());
	let mut InComment = false;
	let mut Blank = true;
	for Line in Spaced.lines() {
		let Text = strip_tags(Line, &mut InComment);
		let Text = Text.trim();
		if Text.is_empty() {
			if !Blank {
				Out.push('\n');
				Blank = true;
			}
			continue;
		}
		Out.push_str(Text);
		Out.push('\n');
		Blank = false;
	}
	Out

}

fn starts_html_block(T: &str, PrevBlank: bool) -> bool {

	if T.starts_with("<!--") {
		return true;
	}
	let Some(Rest) = T.strip_prefix('<') else { return false };
	let Rest = Rest.strip_prefix('/').unwrap_or(Rest);
	let Name: String = Rest.chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
	if Name.is_empty() || !Name.starts_with(|c: char| c.is_ascii_alphabetic()) {
		return false;
	}
	const BLOCK: &[&str] = &[
		"p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "table", "thead", "tbody", "tr", "td", "th", "ul", "ol", "li", "details", "summary",
		"center", "blockquote", "section", "header", "footer", "nav", "hr", "pre", "dl", "dt", "dd", "figure", "figcaption",
	];
	BLOCK.contains(&Name.as_str()) || PrevBlank

}

fn strip_tags(Line: &str, InComment: &mut bool) -> String {

	let mut Out = String::new();
	let mut Link: Option<(usize, String)> = None;
	let mut S = Line;
	loop {
		if *InComment {
			match S.find("-->") {
				Some(I) => {
					*InComment = false;
					S = &S[I + 3..];
				}
				None => break,
			}
		}
		let Some(I) = S.find('<') else {
			Out.push_str(S);
			break;
		};
		Out.push_str(&S[..I]);
		S = &S[I..];
		if S.starts_with("<!--") {
			*InComment = true;
			S = &S[4..];
			continue;
		}
		let Some(End) = S.find('>') else {
			Out.push_str(S);
			break;
		};
		let Tag = &S[1..End];
		S = &S[End + 1..];
		let Closing = Tag.starts_with('/');
		let Name: String = Tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
		match (Name.as_str(), Closing) {
			("a", false) => Link = attr(Tag, "href").map(|H| (Out.len(), H)),
			("a", true) => {
				if let Some((At, Href)) = Link.take()
					&& let Some(Text) = Out.get(At..).map(|T| T.trim().to_string())
				{
					Out.truncate(At);
					if !Text.is_empty() {
						Out.push_str(&format!("[{Text}]({Href})"));
					}
				}
			}
			("b" | "strong", _) => Out.push_str("**"),
			("i" | "em", _) => Out.push('*'),
			("img", _) => Out.push_str(&attr(Tag, "alt").unwrap_or_default()),
			(H, false) if H.len() == 2 && H.starts_with('h') && H.as_bytes()[1].is_ascii_digit() && Out.trim().is_empty() => {
				Out.clear();
				Link = None;
				Out.push_str(&"#".repeat(usize::from(H.as_bytes()[1] - b'0')));
				Out.push(' ');
			}
			_ => Out.push(' '),
		}
	}
	let mut Tidy = String::with_capacity(Out.len());
	for c in Out.chars() {
		if !(c == ' ' && Tidy.ends_with(' ')) {
			Tidy.push(c);
		}
	}
	Tidy

}

fn attr(Tag: &str, Name: &str) -> Option<String> {

	let Lower = Tag.to_ascii_lowercase();
	let mut From = 0;
	while let Some(I) = Lower[From..].find(Name).map(|I| I + From) {
		let BeforeOk = I == 0 || Lower.as_bytes()[I - 1].is_ascii_whitespace();
		let Rest = Tag[I + Name.len()..].trim_start();
		if BeforeOk && let Some(Rest) = Rest.strip_prefix('=') {
			let Rest = Rest.trim_start();
			let Q = Rest.chars().next()?;
			if Q == '"' || Q == '\'' {
				return Rest[1..].find(Q).map(|E| Rest[1..1 + E].to_string());
			}
			return Some(Rest.split_whitespace().next().unwrap_or("").to_string());
		}
		From = I + Name.len();
	}
	None

}

fn notebook(Bytes: &[u8]) -> Result<String, String> {

	let Nb: serde_json::Value = serde_json::from_slice(Bytes).map_err(|_| t!("Jupyter defteri okunamadı").to_string())?;
	let Text = |V: &serde_json::Value| match V {
		serde_json::Value::Array(A) => A.iter().filter_map(|L| L.as_str()).collect::<String>(),
		V => V.as_str().unwrap_or_default().to_string(),
	};
	let Fence = |Out: &mut String, Lang: &str, Body: &str| {
		let Ticks = "`".repeat(Body.split(|c| c != '`').map(str::len).max().unwrap_or(0).max(2) + 1);
		Out.push_str(&format!("{Ticks}{Lang}\n{}\n{Ticks}\n\n", Body.trim_end_matches('\n')));
	};
	let Meta = &Nb["metadata"];
	let Lang = Meta["kernelspec"]["language"].as_str().or(Meta["language_info"]["name"].as_str()).unwrap_or("");
	let Some(Cells) = Nb["cells"].as_array() else { return Err(t!("Jupyter defteri okunamadı").to_string()) };
	let mut Out = String::new();
	for Cell in Cells {
		let Src = Text(&Cell["source"]);
		match Cell["cell_type"].as_str() {
			Some("markdown") => Out.push_str(&format!("{}\n\n", Src.trim_end())),
			Some("code") => {
				Fence(&mut Out, Lang, &Src);
				for O in Cell["outputs"].as_array().into_iter().flatten() {
					let T = if O["output_type"] == "stream" { Text(&O["text"]) } else { Text(&O["data"]["text/plain"]) };
					if !T.trim().is_empty() {
						Fence(&mut Out, "", &T);
					}
				}
			}
			_ => Fence(&mut Out, "", &Src),
		}
	}
	Ok(Out)

}

impl Viewer for MarkdownViewer {
	fn name(&self) -> &'static str {
		"markdown"
	}
	fn priority(&self) -> i32 {
		-4
	}
	fn can_handle(&self, F: &Probe) -> bool {
		F.is_file() && EXTENSIONS.contains(&F.ext.as_str())
	}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared {

		let Path = F.path.clone();
		let IsNotebook = F.ext == "ipynb";
		self.view = Some(DocView::load(Cx, move || {
			let Source = if IsNotebook {
				notebook(&std::fs::read(&Path).map_err(|E| E.to_string())?)?
			} else {
				read(&Path).map_err(|E| E.to_string())?
			};
			Ok(parse(&Source))
		}));
		Prepared::new((900.0, 760.0), super::file_name(&F.path))

	}
	fn render(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
		match &self.view {
			Some(V) => V.clone().into_any_element(),
			None => div().into_any_element(),
		}
	}
	fn cleanup(&mut self) {
		self.view = None;
	}
}

#[cfg(test)]
mod tests {
	use super::html_blocks_as_text as tame;

	#[test]
	fn only_web_and_mail_links_open_without_asking() {

		for Url in ["https://foldwick.example", "HTTP://x.y/a", "mailto:a@b.c", " https://x"] {
			assert!(super::is_web_link(Url), "{Url}");
		}
		for Url in ["C:\\Windows\\System32\\notepad.exe", "file:///C:/x.exe", "\\\\host\\share\\a", "ms-settings:", "steam://run/1", "javascript:x", "relative/readme.md", ""] {
			assert!(!super::is_web_link(Url), "{Url}");
		}

	}

	#[test]
	fn github_alerts_become_a_titled_quote() {

		let Md = "> [!NOTE]
> Useful.

> [!warning] Mind this
> More.

```
> [!TIP]
```
> plain quote
";
		assert_eq!(
			super::github_alerts(Md),
			"> **Note**
>
> Useful.

> **Warning** Mind this
>
> More.

```
> [!TIP]
```
> plain quote
"
		);
		assert_eq!(super::github_alerts("> [!UNKNOWN]
"), "> [!UNKNOWN]
", "only GitHub's five kinds");

	}

	#[test]
	fn a_notebook_becomes_markdown() {

		let Nb = r##"{"metadata":{"kernelspec":{"language":"python"}},"nbformat":4,"cells":[
            {"cell_type":"markdown","source":["# Analiz\n","giriş"]},
            {"cell_type":"code","source":"print(1)","outputs":[{"output_type":"stream","text":["1\n"]},{"output_type":"display_data","data":{"image/png":"AAAA"}}]},
            {"cell_type":"code","source":"x = '```'","outputs":[{"output_type":"execute_result","data":{"text/plain":"'```'"}}]}]}"##;
		assert_eq!(
			super::notebook(Nb.as_bytes()).unwrap(),
			"# Analiz\ngiriş\n\n```python\nprint(1)\n```\n\n```\n1\n```\n\n````python\nx = '```'\n````\n\n````\n'```'\n````\n\n"
		);
		assert!(super::notebook(b"{}").is_err() && super::notebook(b"not json").is_err());

	}

	#[test]
	fn a_web_page_becomes_markdown_with_no_tag_left() {

		let Html = "<html><body>\n<!-- saved by SingleFile -->\n<div class=\"x\"><h2>Title</h2><p>First <b>bold</b> line,\n    with an <a href=\"https://e.com/a\">anchor</a>.</p><p>Second</p>\n<ul><li>one</li><li>two</li></ul>\n<img alt=\"Chart\" src=\"data:image/png;base64,AAAA\"></div></body></html>";
		let Got = super::html_page_as_text(Html);
		assert!(Got.contains("## Title"), "{Got}");
		assert!(Got.contains("**bold**"), "{Got}");
		assert!(Got.contains("[anchor](https://e.com/a)"), "{Got}");
		assert!(Got.contains("Second") && Got.contains("one") && Got.contains("two") && Got.contains("Chart"), "{Got}");
		assert!(!Got.contains('<') && !Got.contains("SingleFile"), "no tag and no comment is left: {Got}");
		assert!(!Got.lines().any(|l| l.starts_with("    ")), "no line reads as a code block: {Got}");

	}

	#[test]
	fn html_blocks_become_markdown_and_the_rest_stays_as_it_is() {

		let Md = "<p align=\"center\">\n  <a href=\"README.md\">English</a> ·\n  <b>Русский</b> ·\n</p>\n\n<h1 align=\"center\">foldwick</h1>\n\n<img alt=\"Cover\" src=\"c.png\" width=\"100%\">\n\n# Title\n\nText with <sub>inline</sub> HTML.\n";
		let Got = tame(Md);
		assert_eq!(Got, "[English](README.md) ·\n**Русский** ·\n\n# foldwick\n\nCover\n\n# Title\n\nText with <sub>inline</sub> HTML.\n");
		assert!(!Got.lines().any(|l| l.trim_start().starts_with('<')), "no HTML block is left");

	}

	#[test]
	fn code_blocks_comments_and_plain_text_are_kept() {

		let Md = "```html\n<p>kept</p>\n```\n\n<!-- a\nnote -->\nAfter\n\n    <div>indented: code</div>\n\na < b and c > d";
		assert_eq!(tame(Md), "```html\n<p>kept</p>\n```\n\nAfter\n\n    <div>indented: code</div>\n\na < b and c > d");

	}

	#[test]
	fn a_heading_inside_a_link_does_not_cut_a_letter_in_two() {

		assert_eq!(tame("<p>   <a href=\"x\"><h1>Я</h1></a></p>
"), "# Я
");
		assert_eq!(tame("<div><a href=\"x\"> <h2>t</h2></a></div>
"), "## t
");

	}

	#[test]
	fn a_tag_under_a_paragraph_line_is_part_of_the_paragraph_unless_it_is_a_block_tag() {

		assert_eq!(tame("line\n<a href=\"x\">y</a>\n"), "line\n<a href=\"x\">y</a>\n");
		assert_eq!(tame("line\n<div>y</div>\n"), "line\ny\n");

	}

	#[test]
	fn reads_with_or_without_bom() {

		let Dir = std::env::temp_dir().join(format!("fw-md-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let F = Dir.join("a.md");
		std::fs::write(&F, "\u{feff}# Başlık\n\n- bir").unwrap();
		assert_eq!(super::read(&F).unwrap(), "# Başlık\n\n- bir");
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

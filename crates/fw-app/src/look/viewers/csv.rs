use gpui::*;
use fw_ui::FluentBuilder as _;

use crate::look::viewer::{Prepared, Probe, Viewer};

const EXTENSIONS: &[&str] = &["csv", "tsv", "tab", "psv"];

const READ_MAX: u64 = 16 << 20;

#[derive(Default)]
pub struct CsvViewer {
	table: Option<std::rc::Rc<Table>>,
	error: Option<String>,
}

struct Table {
	rows: Vec<Vec<String>>,
	widths: Vec<usize>,
	more: usize,
}

pub(crate) fn detect(Sample: &str) -> char {

	let Lines: Vec<&str> = Sample.lines().take(20).filter(|L| !L.trim().is_empty()).collect();
	let mut Best = (',', 0usize);
	for Sep in ['\t', ';', ',', '|'] {
		let Counts: Vec<usize> = Lines.iter().map(|L| L.matches(Sep).count()).collect();
		let First = Counts.first().copied().unwrap_or(0);
		if First > 0 && Counts.iter().all(|&C| C == First) && First > Best.1 {
			Best = (Sep, First);
		}
	}
	if Best.1 > 0 {
		return Best.0;
	}
	['\t', ';', ','].into_iter().max_by_key(|S| Sample.matches(*S).count()).unwrap_or(',')

}

pub(crate) fn parse(Text: &str, Sep: char, MaxRows: usize) -> (Vec<Vec<String>>, usize) {

	let mut Rows = Vec::new();
	let mut Row = Vec::new();
	let mut Field = String::new();
	let mut Quoted = false;
	let mut Chars = Text.chars().peekable();
	let mut Extra = 0usize;
	while let Some(C) = Chars.next() {
		if Quoted {
			match C {
				'"' if Chars.peek() == Some(&'"') => {
					Field.push('"');
					Chars.next();
				}
				'"' => Quoted = false,
				_ => Field.push(C),
			}
			continue;
		}
		match C {
			'"' if Field.is_empty() => Quoted = true,
			C if C == Sep => Row.push(std::mem::take(&mut Field)),
			'\r' => {}
			'\n' => {
				Row.push(std::mem::take(&mut Field));
				if Rows.len() < MaxRows {
					Rows.push(std::mem::take(&mut Row));
				} else {
					Row.clear();
					Extra += 1;
				}
			}
			_ => Field.push(C),
		}
	}
	if !Field.is_empty() || !Row.is_empty() {
		Row.push(Field);
		if Rows.len() < MaxRows {
			Rows.push(Row);
		} else {
			Extra += 1;
		}
	}
	(Rows, Extra)

}

fn load(Path: &std::path::Path) -> std::io::Result<Table> {

	use std::io::Read;
	let mut Buf = Vec::new();
	std::fs::File::open(Path)?.take(READ_MAX).read_to_end(&mut Buf)?;
	let Text = String::from_utf8_lossy(&Buf).into_owned();
	let Text = Text.trim_start_matches('\u{feff}');
	let Sep = if Path.extension().is_some_and(|E| E.eq_ignore_ascii_case("tsv")) { '\t' } else {
		let mut Cut = Text.len().min(64 << 10);
		while !Text.is_char_boundary(Cut) {
			Cut -= 1;
		}
		detect(&Text[..Cut])
	};
	let (Rows, More) = parse(Text, Sep, 2000usize);
	let Cols = Rows.iter().map(Vec::len).max().unwrap_or(0);
	let mut Widths = vec![3usize; Cols];
	for R in Rows.iter().take(500) {
		for (I, F) in R.iter().enumerate() {
			Widths[I] = Widths[I].max(F.chars().count().min(40));
		}
	}
	Ok(Table { rows: Rows, widths: Widths, more: More })

}

impl Viewer for CsvViewer {
	fn name(&self) -> &'static str {
		"csv"
	}
	fn priority(&self) -> i32 {
		-4
	}
	fn can_handle(&self, F: &Probe) -> bool {
		F.is_file() && EXTENSIONS.contains(&F.ext.as_str())
	}
	fn prepare(&mut self, F: &Probe, _cx: &mut App) -> Prepared {

		match load(&F.path) {
			Ok(T) => self.table = Some(std::rc::Rc::new(T)),
			Err(E) => self.error = Some(E.to_string()),
		}
		Prepared::new((1000.0, 700.0), super::file_name(&F.path))

	}
	fn render(&mut self, window: &mut Window, _cx: &mut App) -> AnyElement {

		let P = crate::theme::Palette::for_window(window);
		let Some(T) = &self.table else {
			return div().size_full().p_4().text_color(P.danger).child(self.error.clone().unwrap_or_default()).into_any_element();
		};
		let CharW = 8.6;
		let ColW: std::rc::Rc<Vec<f32>> = std::rc::Rc::new(T.widths.iter().map(|&W| W as f32 * CharW + 24.0).collect());
		let Total: f32 = ColW.iter().sum::<f32>() + 48.0;
		let Row = move |Ri: usize, R: &[String], ColW: &[f32]| -> AnyElement {
			let Header = Ri == 0;
			let mut Line = div()
				.flex()
				.flex_row()
				.h(px(26.))
				.items_center()
				.when(Header, |D| D.bg(P.hover).font_weight(FontWeight::SEMIBOLD))
				.when(!Header && Ri % 2 == 0, |D| D.bg(P.tile_bg))
				.child(div().w(px(48.)).flex_shrink_0().px_2().text_right().text_color(P.text_tertiary).child(if Header { String::new() } else { Ri.to_string() }));
			for (Ci, W) in ColW.iter().enumerate() {
				let V = R.get(Ci).cloned().unwrap_or_default();
				Line = Line.child(
					div()
						.w(px(*W))
						.flex_shrink_0()
						.px_2()
						.overflow_hidden()
						.whitespace_nowrap()
						.text_ellipsis()
						.border_l_1()
						.border_color(P.divider)
						.child(V),
				);
			}
			Line.into_any_element()
		};
		let Header = T.rows.first().map(|R| Row(0, R, &ColW));
		let BodyRows = T.rows.len().saturating_sub(1);
		let N = BodyRows + usize::from(T.more > 0);
		let (Table, Widths) = (T.clone(), ColW.clone());
		let List = uniform_list("dl-csv-rows", N, move |Range, _window, _cx| {
			Range
				.map(|I| {
					if I < BodyRows {
						Row(I + 1, &Table.rows[I + 1], &Widths)
					} else {
						div().h(px(26.)).px_3().flex().items_center().text_xs().text_color(P.text_secondary).child(format!("+{} {}", Table.more, crate::t!("satır daha"))).into_any_element()
					}
				})
				.collect()
		})
		.w(px(Total))
		.flex_1()
		.map(|mut L| {
			L.style().restrict_scroll_to_axis = Some(true);
			L
		});
		div()
			.id("dl-csv")
			.size_full()
			.overflow_scroll()
			.bg(P.content_bg)
			.text_color(P.text)
			.text_sm()
			.font_family("Cascadia Mono")
			.child(div().flex().flex_col().w(px(Total)).h_full().children(Header).child(List))
			.into_any_element()

	}
	fn cleanup(&mut self) {

		self.table = None;
		self.error = None;

	}
}

#[cfg(test)]
mod tests {
	use super::{detect, parse};

	#[test]
	fn separators_and_quotes() {

		assert_eq!(detect("ad;soyad;yaş\nAli;Veli;3\n"), ';');
		assert_eq!(detect("a,b,c\n1,2,3\n"), ',');
		assert_eq!(detect("a\tb\n1\t2\n"), '\t');
		let (Rows, More) = parse("ad,not\n\"Yılmaz, Ali\",\"satır\nkırık \"\"tırnak\"\"\"\nx,y\n", ',', 10);
		assert_eq!(More, 0);
		assert_eq!(Rows[1], vec!["Yılmaz, Ali".to_string(), "satır\nkırık \"tırnak\"".to_string()]);
		assert_eq!(Rows[2], vec!["x".to_string(), "y".to_string()]);
		let (Rows, More) = parse("1\n2\n3\n4\n", ',', 2);
		assert_eq!((Rows.len(), More), (2, 2));

	}
}

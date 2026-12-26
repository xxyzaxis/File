use anyhow::{Result, bail};

use crate::table::{Cell, Sheet, Workbook};

pub fn csv(Sheet: &Sheet, Sep: char) -> Vec<u8> {

	let Width = Sheet.width();
	let mut Out = String::from('\u{feff}');
	for Row in &Sheet.rows {
		for I in 0..Width {
			if I > 0 {
				Out.push(Sep);
			}
			let Some(cell) = Row.get(I) else { continue };
			let Text = cell.text();
			let LooksTyped = matches!(cell, Cell::Text(t) if !matches!(Cell::infer(t, false), Cell::Text(_)) || !matches!(Cell::infer(t, true), Cell::Text(_)));
			if LooksTyped || Text.contains([Sep, '"', '\r', '\n']) || Text.starts_with(' ') || Text.ends_with(' ') {
				Out.push('"');
				Out.push_str(&Text.replace('"', "\"\""));
				Out.push('"');
			} else {
				Out.push_str(&Text);
			}
		}
		Out.push_str("\r\n");
	}
	Out.into_bytes()

}

pub fn json(Sheet: &Sheet, Compact: bool) -> Vec<u8> {

	let Width = Sheet.width();
	let mut Keys: Vec<String> = Vec::with_capacity(Width);
	let mut Used = std::collections::HashSet::new();
	for I in 0..Width {
		let mut Key = Sheet.rows.first().and_then(|R| R.get(I)).map(Cell::text).unwrap_or_default();
		if Key.is_empty() {
			Key = format!("column {}", I + 1);
		}
		let Base = Key.clone();
		let mut N = 2;
		while !Used.insert(Key.clone()) {
			Key = format!("{Base} ({N})");
			N += 1;
		}
		Keys.push(Key);
	}
	let Value = |C: &Cell| -> String {
		match C {
			Cell::Empty => "null".into(),
			Cell::Text(S) => serde_json::to_string(S).unwrap_or_default(),
			Cell::Int(I) => I.to_string(),
			Cell::Number(N) => serde_json::Number::from_f64(*N).map(|N| N.to_string()).unwrap_or_else(|| "null".into()),
			Cell::Bool(B) => B.to_string(),
			Cell::Date(D) => format!("\"{}\"", D.iso('T')),
		}
	};
	let QuotedKeys: Vec<String> = Keys.iter().map(|K| serde_json::to_string(K).unwrap_or_default()).collect();
	let Rows = Sheet.rows.iter().skip(1);
	let mut Out = String::new();
	let (Nl, Ind1, Ind2) = if Compact { ("", "", "") } else { ("\n", "  ", "    ") };
	Out.push('[');
	Out.push_str(Nl);
	let mut First = true;
	for Row in Rows {
		if !First {
			Out.push(',');
			Out.push_str(Nl);
		}
		First = false;
		Out.push_str(Ind1);
		Out.push('{');
		Out.push_str(Nl);
		for (I, Key) in QuotedKeys.iter().enumerate() {
			if I > 0 {
				Out.push(',');
				Out.push_str(Nl);
			}
			Out.push_str(Ind2);
			Out.push_str(Key);
			Out.push_str(if Compact { ":" } else { ": " });
			Out.push_str(&Row.get(I).map(&Value).unwrap_or_else(|| "null".into()));
		}
		Out.push_str(Nl);
		Out.push_str(Ind1);
		Out.push('}');
	}
	Out.push_str(Nl);
	Out.push(']');
	Out.push_str(Nl);
	Out.into_bytes()

}

fn html_escape(S: &str) -> String {

	let mut Out = String::with_capacity(S.len());
	for C in S.chars() {
		match C {
			'&' => Out.push_str("&amp;"),
			'<' => Out.push_str("&lt;"),
			'>' => Out.push_str("&gt;"),
			'"' => Out.push_str("&quot;"),
			'\r' => {}
			'\n' => Out.push_str("<br>"),
			C => Out.push(C),
		}
	}
	Out

}

pub fn html(Sheet: &Sheet, Title: &str) -> Vec<u8> {

	let Width = Sheet.width();
	let mut Out = String::new();
	Out.push_str("<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n");
	Out.push_str(&format!("<title>{}</title>\n", html_escape(Title)));
	Out.push_str("<style>\nbody { font-family: system-ui, sans-serif; margin: 2rem; }\ntable { border-collapse: collapse; }\nth, td { border: 1px solid #ccc; padding: 4px 10px; text-align: left; vertical-align: top; }\nth { background: #f3f3f3; }\ntd.num { text-align: right; }\n</style>\n</head>\n<body>\n<table>\n");
	for (R, Row) in Sheet.rows.iter().enumerate() {
		if R == 0 {
			Out.push_str("<thead>\n");
		} else if R == 1 {
			Out.push_str("<tbody>\n");
		}
		Out.push_str("<tr>");
		for I in 0..Width {
			let cell = Row.get(I).unwrap_or(&Cell::Empty);
			let Text = html_escape(&cell.text());
			if R == 0 {
				Out.push_str(&format!("<th>{Text}</th>"));
			} else if cell.is_number() {
				Out.push_str(&format!("<td class=\"num\">{Text}</td>"));
			} else {
				Out.push_str(&format!("<td>{Text}</td>"));
			}
		}
		Out.push_str("</tr>\n");
		if R == 0 {
			Out.push_str("</thead>\n");
		}
	}
	if Sheet.rows.len() > 1 {
		Out.push_str("</tbody>\n");
	}
	Out.push_str("</table>\n</body>\n</html>\n");
	Out.into_bytes()

}

pub fn markdown(Sheet: &Sheet) -> Vec<u8> {

	let Width = Sheet.width().max(1);
	let cell = |C: &Cell| -> String {
		let mut S = String::new();
		for Ch in C.text().chars() {
			match Ch {
				'\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '~' | '&' => {
					S.push('\\');
					S.push(Ch);
				}
				'\r' => {}
				'\n' => S.push_str("<br>"),
				Ch => S.push(Ch),
			}
		}
		S
	};
	let Line = |Row: &[Cell]| -> String {
		let Cells: Vec<String> = (0..Width).map(|I| Row.get(I).map(&cell).unwrap_or_default()).collect();
		format!("| {} |\n", Cells.join(" | "))
	};
	let mut Out = String::new();
	let Empty: Vec<Cell> = Vec::new();
	Out.push_str(&Line(Sheet.rows.first().unwrap_or(&Empty)));
	let Aligns: Vec<&str> = (0..Width)
		.map(|I| {
			let Body: Vec<&Cell> = Sheet.rows.iter().skip(1).filter_map(|R| R.get(I)).filter(|C| !C.is_empty()).collect();
			if !Body.is_empty() && Body.iter().all(|C| C.is_number()) { "---:" } else { "---" }
		})
		.collect();
	Out.push_str(&format!("| {} |\n", Aligns.join(" | ")));
	for Row in Sheet.rows.iter().skip(1) {
		Out.push_str(&Line(Row));
	}
	Out.into_bytes()

}

fn sheet_names(Sheets: &[Sheet]) -> Vec<String> {

	let mut Used: std::collections::HashSet<String> = std::collections::HashSet::new();
	Sheets
		.iter()
		.enumerate()
		.map(|(I, S)| {
			let Clean: String = S.name.chars().map(|C| if "[]:*?/\\".contains(C) || C.is_control() { '_' } else { C }).collect();
			let Clean = Clean.trim_matches('\'').trim();
			let Base: String = if Clean.is_empty() || Clean.eq_ignore_ascii_case("history") { format!("Sheet{}", I + 1) } else { Clean.chars().take(31).collect() };
			let mut Name = Base.clone();
			let mut N = 2;
			while !Used.insert(Name.to_lowercase()) {
				let Tail = format!(" ({N})");
				Name = format!("{}{Tail}", Base.chars().take(31 - Tail.chars().count()).collect::<String>());
				N += 1;
			}
			Name
		})
		.collect()

}

pub fn xlsx(Workbook: &Workbook) -> Result<Vec<u8>> {

	use rust_xlsxwriter::{ExcelDateTime, Format, Workbook as Book};
	let mut Book = Book::new();
	let Date = Format::new().set_num_format("yyyy-mm-dd");
	let DateTime = Format::new().set_num_format("yyyy-mm-dd hh:mm:ss");
	let Names = sheet_names(Workbook);
	for (Sheet, Name) in Workbook.iter().zip(&Names) {
		anyhow::ensure!(Sheet.rows.len() <= 1_048_576 && Sheet.width() <= 16_384, "{Name}: more rows or columns than an Excel sheet holds");
		let Ws = Book.add_worksheet();
		Ws.set_name(Name)?;
		for (R, Row) in Sheet.rows.iter().enumerate() {
			for (C, cell) in Row.iter().enumerate() {
				let (R, C) = (R as u32, C as u16);
				match cell {
					Cell::Empty => {}
					Cell::Text(S) => {
						anyhow::ensure!(S.chars().count() <= 32_767, "{Name}: a cell is longer than Excel allows (32767 characters)");
						Ws.write_string(R, C, S)?;
					}
					Cell::Int(I) if I.unsigned_abs() > 999_999_999_999_999 => {
						Ws.write_string(R, C, I.to_string())?;
					}
					Cell::Int(I) => {
						Ws.write_number(R, C, *I as f64)?;
					}
					Cell::Number(N) => {
						Ws.write_number(R, C, *N)?;
					}
					Cell::Bool(B) => {
						Ws.write_boolean(R, C, *B)?;
					}
					Cell::Date(D) => {
						let Made = ExcelDateTime::from_ymd(D.year, D.month, D.day).and_then(|X| if D.time { X.and_hms(D.hour as u16, D.minute, D.second) } else { Ok(X) });
						match Made {
							Ok(X) => {
								Ws.write_datetime_with_format(R, C, &X, if D.time { &DateTime } else { &Date })?;
							}
							Err(_) => {
								Ws.write_string(R, C, D.iso(' '))?;
							}
						}
					}
				}
			}
		}
		if Sheet.rows.len() * Sheet.width().max(1) <= 200_000 {
			Ws.set_autofit_max_width(60).autofit();
		}
	}
	if Workbook.is_empty() {
		bail!("no sheet to write");
	}
	Ok(Book.save_to_buffer()?)

}

fn xml_escape(S: &str) -> String {

	let mut Out = String::with_capacity(S.len());
	for C in S.chars() {
		match C {
			'&' => Out.push_str("&amp;"),
			'<' => Out.push_str("&lt;"),
			'>' => Out.push_str("&gt;"),
			'"' => Out.push_str("&quot;"),
			C if (C as u32) < 0x20 && !matches!(C, '\t' | '\n' | '\r') => {}
			C => Out.push(C),
		}
	}
	Out

}

fn ods_text(Line: &str) -> String {

	let mut Out = String::with_capacity(Line.len());
	let Chars: Vec<char> = Line.chars().collect();
	let mut I = 0;
	while I < Chars.len() {
		match Chars[I] {
			'\t' => {
				Out.push_str("<text:tab/>");
				I += 1;
			}
			' ' => {
				let Run = Chars[I..].iter().take_while(|&&C| C == ' ').count();
				if Run == 1 && I > 0 {
					Out.push(' ');
				} else {
					Out.push_str(&format!("<text:s text:c=\"{Run}\"/>"));
				}
				I += Run;
			}
			C => {
				Out.push_str(&xml_escape(&C.to_string()));
				I += 1;
			}
		}
	}
	Out

}

fn ods_cell(cell: &Cell, Out: &mut String) {

	let Paragraphs = |Text: &str| -> String { Text.split('\n').map(|L| format!("<text:p>{}</text:p>", ods_text(L.trim_end_matches('\r')))).collect() };
	match cell {
		Cell::Empty => Out.push_str("<table:table-cell/>"),
		Cell::Text(S) => Out.push_str(&format!("<table:table-cell office:value-type=\"string\" calcext:value-type=\"string\">{}</table:table-cell>", Paragraphs(S))),
		Cell::Int(_) | Cell::Number(_) => {
			let V = cell.text();
			Out.push_str(&format!("<table:table-cell office:value-type=\"float\" office:value=\"{V}\" calcext:value-type=\"float\"><text:p>{V}</text:p></table:table-cell>"));
		}
		Cell::Bool(B) => {
			Out.push_str(&format!("<table:table-cell office:value-type=\"boolean\" office:boolean-value=\"{B}\" calcext:value-type=\"boolean\"><text:p>{}</text:p></table:table-cell>", if *B { "TRUE" } else { "FALSE" }));
		}
		Cell::Date(D) => {
			let Style = if D.time { "ce-datetime" } else { "ce-date" };
			Out.push_str(&format!(
				"<table:table-cell table:style-name=\"{Style}\" office:value-type=\"date\" office:date-value=\"{}\" calcext:value-type=\"date\"><text:p>{}</text:p></table:table-cell>",
				D.iso('T'),
				D.iso(' ')
			));
		}
	}

}

const ODS_NS: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:number=\"urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0\" xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" xmlns:calcext=\"urn:org:documentfoundation:names:experimental:calc:xmlns:calcext:1.0\"";

pub fn ods(Workbook: &Workbook) -> Result<Vec<u8>> {

	use std::io::Write;
	use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};
	if Workbook.is_empty() {
		bail!("no sheet to write");
	}
	let Names = sheet_names(Workbook);
	let mut Content = String::new();
	Content.push_str(&format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-content {ODS_NS} office:version=\"1.3\">\n"));
	Content.push_str("<office:automatic-styles>\n");
	Content.push_str("<number:date-style style:name=\"N-date\"><number:year number:style=\"long\"/><number:text>-</number:text><number:month number:style=\"long\"/><number:text>-</number:text><number:day number:style=\"long\"/></number:date-style>\n");
	Content.push_str("<number:date-style style:name=\"N-datetime\"><number:year number:style=\"long\"/><number:text>-</number:text><number:month number:style=\"long\"/><number:text>-</number:text><number:day number:style=\"long\"/><number:text> </number:text><number:hours number:style=\"long\"/><number:text>:</number:text><number:minutes number:style=\"long\"/><number:text>:</number:text><number:seconds number:style=\"long\"/></number:date-style>\n");
	Content.push_str("<style:style style:name=\"ce-date\" style:family=\"table-cell\" style:data-style-name=\"N-date\"/>\n");
	Content.push_str("<style:style style:name=\"ce-datetime\" style:family=\"table-cell\" style:data-style-name=\"N-datetime\"/>\n");
	Content.push_str("</office:automatic-styles>\n<office:body><office:spreadsheet>\n");
	for (Sheet, Name) in Workbook.iter().zip(&Names) {
		let Width = Sheet.width().max(1);
		Content.push_str(&format!("<table:table table:name=\"{}\"><table:table-column table:number-columns-repeated=\"{Width}\"/>\n", xml_escape(Name)));
		if Sheet.rows.is_empty() {
			Content.push_str("<table:table-row><table:table-cell/></table:table-row>\n");
		}
		for Row in &Sheet.rows {
			Content.push_str("<table:table-row>");
			for I in 0..Width {
				ods_cell(Row.get(I).unwrap_or(&Cell::Empty), &mut Content);
			}
			Content.push_str("</table:table-row>\n");
		}
		Content.push_str("</table:table>\n");
	}
	Content.push_str("</office:spreadsheet></office:body></office:document-content>\n");
	let Manifest = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\">\n<manifest:file-entry manifest:full-path=\"/\" manifest:version=\"1.3\" manifest:media-type=\"application/vnd.oasis.opendocument.spreadsheet\"/>\n<manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\n</manifest:manifest>\n";
	let mut Zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
	Zip.start_file("mimetype", SimpleFileOptions::default().compression_method(CompressionMethod::Stored))?;
	Zip.write_all(b"application/vnd.oasis.opendocument.spreadsheet")?;
	let Deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
	Zip.start_file("META-INF/manifest.xml", Deflated)?;
	Zip.write_all(Manifest.as_bytes())?;
	Zip.start_file("content.xml", Deflated)?;
	Zip.write_all(Content.as_bytes())?;
	Ok(Zip.finish()?.into_inner())

}

#[cfg(test)]
mod tests {
	use super::*;

	fn sheet(Rows: Vec<Vec<Cell>>) -> Sheet {
		Sheet { name: "S".into(), rows: Rows }
	}

	fn t(S: &str) -> Cell {
		Cell::Text(S.into())
	}

	#[test]
	fn csv_quotes_what_it_must() {

		let S = sheet(vec![vec![t("a,b"), t("007"), t("say \"x\""), t("ç"), Cell::Number(2.5)], vec![Cell::Empty, t("plain")]]);
		let Out = String::from_utf8(csv(&S, ',')).unwrap();
		assert_eq!(Out, "\u{feff}\"a,b\",007,\"say \"\"x\"\"\",ç,2.5\r\n,plain,,,\r\n");
		assert!(csv(&S, '\t').starts_with(&[0xEF, 0xBB, 0xBF]));
		let Typed = sheet(vec![vec![t("123"), t("2024-01-01"), t("true")]]);
		assert_eq!(String::from_utf8(csv(&Typed, ',')).unwrap(), "\u{feff}\"123\",\"2024-01-01\",\"true\"\r\n");

	}

	#[test]
	fn json_is_a_list_of_objects() {

		let S = sheet(vec![
			vec![t("name"), t(""), t("name")],
			vec![t("a"), Cell::Int(1), Cell::Bool(true)],
			vec![Cell::Empty, Cell::Number(1.5)],
		]);
		let V: serde_json::Value = serde_json::from_slice(&json(&S, false)).unwrap();
		assert_eq!(V, serde_json::json!([{"name": "a", "column 2": 1, "name (2)": true}, {"name": null, "column 2": 1.5, "name (2)": null}]));
		assert_eq!(json(&S, true).iter().filter(|&&b| b == b'\n').count(), 0, "compact: one line");

	}

	#[test]
	fn html_and_markdown_tables_escape_their_cells() {

		let S = sheet(vec![vec![t("Name"), t("Qty")], vec![t("a|b <i>\nnext"), Cell::Int(3)], vec![t("x"), Cell::Int(4)]]);
		let H = String::from_utf8(html(&S, "T & co")).unwrap();
		assert!(H.contains("<title>T &amp; co</title>"));
		assert!(H.contains("<th>Name</th><th>Qty</th>"));
		assert!(H.contains("<td>a|b &lt;i&gt;<br>next</td><td class=\"num\">3</td>"));
		let M = String::from_utf8(markdown(&S)).unwrap();
		assert_eq!(M, "| Name | Qty |\n| --- | ---: |\n| a\\|b \\<i\\><br>next | 3 |\n| x | 4 |\n");

	}

	#[test]
	fn sheet_names_are_ones_excel_takes() {

		let Named = |N: &str| Sheet { name: N.into(), rows: vec![] };
		let Got = sheet_names(&[Named("a/b"), Named("A_B"), Named(""), Named("History"), Named(&"x".repeat(40)), Named("'q'")]);
		assert_eq!(Got[0], "a_b");
		assert_eq!(Got[1], "A_B (2)");
		assert_eq!(Got[2], "Sheet3");
		assert_eq!(Got[3], "Sheet4");
		assert_eq!(Got[4].chars().count(), 31);
		assert_eq!(Got[5], "q");

	}

	#[test]
	fn ods_text_keeps_spaces_and_escapes() {

		assert_eq!(ods_text("a  b <c>"), "a<text:s text:c=\"2\"/>b &lt;c&gt;");
		assert_eq!(ods_text(" x"), "<text:s text:c=\"1\"/>x");
		assert_eq!(ods_text("a\tb"), "a<text:tab/>b");

	}
}

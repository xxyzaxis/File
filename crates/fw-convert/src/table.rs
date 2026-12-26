use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::table_out;

pub const MAX_TABLE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamp {
	pub year: u16,
	pub month: u8,
	pub day: u8,
	pub hour: u8,
	pub minute: u8,
	pub second: u8,
	pub time: bool,
}

impl Stamp {
	pub fn iso(&self, Sep: char) -> String {
		if self.time {
			format!("{:04}-{:02}-{:02}{Sep}{:02}:{:02}:{:02}", self.year, self.month, self.day, self.hour, self.minute, self.second)
		} else {
			format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
		}
	}

	pub fn parse(S: &str) -> Option<Stamp> {

		let B = S.as_bytes();
		let Digits = |R: std::ops::Range<usize>| -> Option<u32> {
			let Part = B.get(R)?;
			Part.iter().all(u8::is_ascii_digit).then(|| Part.iter().fold(0u32, |A, D| A * 10 + (D - b'0') as u32))
		};
		if B.len() < 10 || B[4] != b'-' || B[7] != b'-' {
			return None;
		}
		let (Year, Month, Day) = (Digits(0..4)?, Digits(5..7)?, Digits(8..10)?);
		let Leap = Year % 4 == 0 && (Year % 100 != 0 || Year % 400 == 0);
		let Longest = match Month {
			1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
			4 | 6 | 9 | 11 => 30,
			2 if Leap => 29,
			2 => 28,
			_ => return None,
		};
		if Year < 1900 || Day < 1 || Day > Longest {
			return None;
		}
		let mut Stamp = Stamp { year: Year as u16, month: Month as u8, day: Day as u8, hour: 0, minute: 0, second: 0, time: false };
		if B.len() == 10 {
			return Some(Stamp);
		}
		if !matches!(B[10], b' ' | b'T') || B.len() < 16 || B[13] != b':' {
			return None;
		}
		let (H, M) = (Digits(11..13)?, Digits(14..16)?);
		let S = match B.len() {
			16 => 0,
			19 if B[16] == b':' => Digits(17..19)?,
			_ => return None,
		};
		if H > 23 || M > 59 || S > 59 {
			return None;
		}
		Stamp.hour = H as u8;
		Stamp.minute = M as u8;
		Stamp.second = S as u8;
		Stamp.time = true;
		Some(Stamp)

	}
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
	Empty,
	Text(String),
	Int(i64),
	Number(f64),
	Bool(bool),
	Date(Stamp),
}

pub fn number_text(N: f64) -> String {
	if N.fract() == 0.0 && N.abs() < 1e15 { format!("{}", N as i64) } else { format!("{N}") }
}

impl Cell {
	pub fn text(&self) -> String {
		match self {
			Cell::Empty => String::new(),
			Cell::Text(S) => S.clone(),
			Cell::Int(I) => I.to_string(),
			Cell::Number(N) => number_text(*N),
			Cell::Bool(B) => if *B { "TRUE" } else { "FALSE" }.into(),
			Cell::Date(D) => D.iso(' '),
		}
	}

	pub fn is_empty(&self) -> bool {
		matches!(self, Cell::Empty)
	}

	pub fn is_number(&self) -> bool {
		matches!(self, Cell::Int(_) | Cell::Number(_))
	}

	pub fn infer(Field: &str, CommaDecimal: bool) -> Cell {

		if Field.is_empty() {
			return Cell::Empty;
		}
		if Field.eq_ignore_ascii_case("true") {
			return Cell::Bool(true);
		}
		if Field.eq_ignore_ascii_case("false") {
			return Cell::Bool(false);
		}
		if let Some(D) = Stamp::parse(Field) {
			return Cell::Date(D);
		}
		let Dotted;
		let S = if CommaDecimal && Field.matches(',').count() == 1 && !Field.contains('.') {
			Dotted = Field.replace(',', ".");
			Dotted.as_str()
		} else {
			Field
		};
		let Unsigned = S.strip_prefix('-').unwrap_or(S);
		let (Whole, Frac) = match Unsigned.split_once('.') {
			Some((W, F)) => (W, Some(F)),
			None => (Unsigned, None),
		};
		let AllDigits = |X: &str| !X.is_empty() && X.bytes().all(|C| C.is_ascii_digit());
		if !AllDigits(Whole) || Frac.is_some_and(|F| !AllDigits(F)) || (Whole.len() > 1 && Whole.starts_with('0')) || Whole.len() + Frac.map_or(0, str::len) > 15 {
			return Cell::Text(Field.to_string());
		}
		if Frac.is_none() && !S.starts_with("-0") {
			if let Ok(I) = S.parse::<i64>() {
				return Cell::Int(I);
			}
		}
		match S.parse::<f64>() {
			Ok(N) if N != 0.0 || !S.starts_with('-') => Cell::Number(N),
			_ => Cell::Text(Field.to_string()),
		}

	}
}

#[derive(Clone, Debug, Default)]
pub struct Sheet {
	pub name: String,
	pub rows: Vec<Vec<Cell>>,
}

impl Sheet {
	pub fn width(&self) -> usize {
		self.rows.iter().map(Vec::len).max().unwrap_or(0)
	}

	pub fn is_empty(&self) -> bool {
		self.rows.iter().all(|R| R.iter().all(Cell::is_empty))
	}
}

pub type Workbook = Vec<Sheet>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableFormat {
	Csv,
	Tsv,
	Xlsx,
	Ods,
	Json,
	Html,
	Markdown,
}

impl TableFormat {
	pub const ALL: [TableFormat; 7] = [TableFormat::Csv, TableFormat::Tsv, TableFormat::Xlsx, TableFormat::Ods, TableFormat::Json, TableFormat::Html, TableFormat::Markdown];

	pub fn of_ext(Ext: &str) -> Option<TableFormat> {
		match Ext {
			"csv" => Some(TableFormat::Csv),
			"tsv" | "tab" => Some(TableFormat::Tsv),
			"xlsx" | "xlsm" => Some(TableFormat::Xlsx),
			"ods" => Some(TableFormat::Ods),
			"json" => Some(TableFormat::Json),
			_ => None,
		}
	}

	pub fn reads(Ext: &str) -> bool {
		Self::of_ext(Ext).is_some() || matches!(Ext, "xls" | "xlsb")
	}

	pub fn of_target_name(Name: &str) -> Option<TableFormat> {
		match Name {
			"md" | "markdown" => Some(TableFormat::Markdown),
			"html" | "htm" => Some(TableFormat::Html),
			Other => Self::of_ext(Other),
		}
	}

	pub fn ext(self) -> &'static str {
		match self {
			TableFormat::Csv => "csv",
			TableFormat::Tsv => "tsv",
			TableFormat::Xlsx => "xlsx",
			TableFormat::Ods => "ods",
			TableFormat::Json => "json",
			TableFormat::Html => "html",
			TableFormat::Markdown => "md",
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			TableFormat::Csv => "CSV",
			TableFormat::Tsv => "TSV",
			TableFormat::Xlsx => "XLSX",
			TableFormat::Ods => "ODS",
			TableFormat::Json => "JSON",
			TableFormat::Html => "HTML",
			TableFormat::Markdown => "Markdown",
		}
	}

	pub fn holds_sheets(self) -> bool {
		matches!(self, TableFormat::Xlsx | TableFormat::Ods)
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableOptions {
	pub semicolon: bool,
	pub compact_json: bool,
}

impl Default for TableOptions {
	fn default() -> Self {
		TableOptions { semicolon: false, compact_json: false }
	}
}

pub fn table_targets<'a>(Exts: impl IntoIterator<Item = &'a str>) -> Vec<TableFormat> {

	let mut Any = false;
	let mut AllAre: Option<Option<TableFormat>> = None;
	for Ext in Exts {
		if !TableFormat::reads(Ext) {
			return Vec::new();
		}
		Any = true;
		let F = TableFormat::of_ext(Ext);
		AllAre = Some(match AllAre {
			None => F,
			Some(Prev) if Prev == F => Prev,
			Some(_) => None,
		});
	}
	if !Any {
		return Vec::new();
	}
	let Same = AllAre.flatten();
	TableFormat::ALL.into_iter().filter(|&F| Some(F) != Same).collect()

}

pub fn read_table(Source: &Path) -> Result<Workbook> {

	let Size = std::fs::metadata(Source).with_context(|| format!("{} cannot be read", Source.display()))?.len();
	anyhow::ensure!(Size <= MAX_TABLE_BYTES, "the file is larger than {} MB", MAX_TABLE_BYTES / 1024 / 1024);
	let Ext = crate::ext_of(Source);
	let Stem = Source.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_default();
	match Ext.as_str() {
		"csv" => Ok(vec![Sheet { name: Stem, rows: parse_csv(&std::fs::read(Source)?, None)? }]),
		"tsv" | "tab" => Ok(vec![Sheet { name: Stem, rows: parse_csv(&std::fs::read(Source)?, Some('\t'))? }]),
		"json" => parse_json(&std::fs::read(Source)?, &Stem),
		"xlsx" | "xlsm" | "xlsb" | "xls" | "ods" => read_workbook(Source),
		_ => bail!("{} is no table file the converter takes", Source.display()),
	}

}

fn read_workbook(Source: &Path) -> Result<Workbook> {

	use calamine::{Data, Reader};
	let mut Wb = calamine::open_workbook_auto(Source).map_err(|E| anyhow::anyhow!("not a workbook foldwick can read: {E}"))?;
	let mut Sheets = Vec::new();
	for Name in Wb.sheet_names() {
		let Ok(Range) = Wb.worksheet_range(&Name) else { continue };
		let Rows = Range
			.rows()
			.map(|Row| {
				Row.iter()
					.map(|D| match D {
						Data::Empty => Cell::Empty,
						Data::String(S) if S.is_empty() => Cell::Empty,
						Data::String(S) => Cell::Text(S.clone()),
						Data::Int(I) => Cell::Int(*I),
						Data::Float(F) if F.is_finite() && F.fract() == 0.0 && F.abs() < 1e15 => Cell::Int(*F as i64),
						Data::Float(F) if F.is_finite() => Cell::Number(*F),
						Data::Float(F) => Cell::Text(F.to_string()),
						Data::Bool(B) => Cell::Bool(*B),
						Data::DateTime(Dt) => excel_date(Dt),
						Data::DateTimeIso(S) => Stamp::parse(S.trim_end_matches('Z')).map(Cell::Date).unwrap_or_else(|| Cell::Text(S.clone())),
						Data::DurationIso(S) => Cell::Text(S.clone()),
						Data::Error(E) => Cell::Text(E.to_string()),
					})
					.collect::<Vec<_>>()
			})
			.collect();
		Sheets.push(Sheet { name: Name, rows: Rows });
	}
	anyhow::ensure!(!Sheets.is_empty(), "the workbook has no sheet with cells");
	Ok(Sheets)

}

fn excel_date(Dt: &calamine::ExcelDateTime) -> Cell {

	let v = Dt.as_f64();
	if Dt.is_duration() || (0.0..1.0).contains(&v) {
		let Secs = (v * 86400.0).round() as i64;
		return Cell::Text(format!("{:02}:{:02}:{:02}", Secs / 3600, Secs / 60 % 60, Secs % 60));
	}
	let (Year, Month, Day, Hour, Minute, Second, _) = Dt.to_ymd_hms_milli();
	let Time = v.fract() != 0.0 && (Hour, Minute, Second) != (0, 0, 0);
	Cell::Date(Stamp { year: Year, month: Month, day: Day, hour: Hour, minute: Minute, second: Second, time: Time })

}

pub fn parse_csv(Bytes: &[u8], Forced: Option<char>) -> Result<Vec<Vec<Cell>>> {

	let Text = crate::text::decode_text(Bytes);
	let mut Text = Text.as_str();
	let mut Sep = Forced;
	if let Some(Rest) = Text.strip_prefix("sep=") {
		let mut Chars = Rest.chars();
		if let (Some(C), Some('\r' | '\n')) = (Chars.next(), Chars.next()) {
			Sep = Sep.or(Some(C));
			Text = Text[4 + C.len_utf8()..].trim_start_matches(['\r', '\n']);
		}
	}
	let Sep = Sep.unwrap_or_else(|| guess_separator(Text));
	let CommaDecimal = Sep == ';';
	let mut Rows: Vec<Vec<Cell>> = Vec::new();
	for Fields in split_csv(Text, Sep) {
		Rows.push(Fields.iter().map(|(F, Quoted)| if *Quoted { quoted_cell(F) } else { Cell::infer(F, CommaDecimal) }).collect());
	}
	while Rows.last().is_some_and(|R| R.iter().all(Cell::is_empty)) {
		Rows.pop();
	}
	Ok(Rows)

}

fn quoted_cell(F: &str) -> Cell {
	if F.is_empty() { Cell::Empty } else { Cell::Text(F.to_string()) }
}

fn guess_separator(Text: &str) -> char {

	let mut Best = (',', 0usize);
	for Sep in [',', ';', '\t', '|'] {
		let Counts: Vec<usize> = split_csv(Text.get(..Text.len().min(64 * 1024)).unwrap_or(Text), Sep).into_iter().take(20).map(|R| R.len()).collect();
		let First = Counts.first().copied().unwrap_or(1);
		let Even = Counts.iter().filter(|&&C| C == First).count();
		let Score = if First > 1 { Even * First } else { 0 };
		if Score > Best.1 {
			Best = (Sep, Score);
		}
	}
	Best.0

}

fn split_csv(Text: &str, Sep: char) -> Vec<Vec<(String, bool)>> {

	let mut Rows = Vec::new();
	let mut Row: Vec<(String, bool)> = Vec::new();
	let mut Field = String::new();
	let mut Quoted = false;
	let mut InQuotes = false;
	let mut Chars = Text.chars().peekable();
	while let Some(C) = Chars.next() {
		if InQuotes {
			if C == '"' {
				if Chars.peek() == Some(&'"') {
					Chars.next();
					Field.push('"');
				} else {
					InQuotes = false;
				}
			} else {
				Field.push(C);
			}
			continue;
		}
		match C {
			'"' if Field.is_empty() && !Quoted => {
				InQuotes = true;
				Quoted = true;
			}
			C if C == Sep => {
				Row.push((std::mem::take(&mut Field), Quoted));
				Quoted = false;
			}
			'\r' | '\n' => {
				if C == '\r' && Chars.peek() == Some(&'\n') {
					Chars.next();
				}
				Row.push((std::mem::take(&mut Field), Quoted));
				Quoted = false;
				Rows.push(std::mem::take(&mut Row));
			}
			C => Field.push(C),
		}
	}
	if !Field.is_empty() || Quoted || !Row.is_empty() {
		Row.push((Field, Quoted));
		Rows.push(Row);
	}
	Rows

}

#[derive(Debug)]
enum Node {
	Null,
	Bool(bool),
	Int(i64),
	Number(f64),
	Big(String),
	Str(String),
	Array(Vec<Node>),
	Object(Vec<(String, Node)>),
}

impl<'de> serde::Deserialize<'de> for Node {
	fn deserialize<D: serde::Deserializer<'de>>(D: D) -> std::result::Result<Node, D::Error> {

		struct V;
		impl<'de> serde::de::Visitor<'de> for V {
			type Value = Node;
			fn expecting(&self, F: &mut std::fmt::Formatter) -> std::fmt::Result {
				F.write_str("any JSON value")
			}
			fn visit_unit<E>(self) -> std::result::Result<Node, E> {
				Ok(Node::Null)
			}
			fn visit_bool<E>(self, v: bool) -> std::result::Result<Node, E> {
				Ok(Node::Bool(v))
			}
			fn visit_i64<E>(self, v: i64) -> std::result::Result<Node, E> {
				Ok(Node::Int(v))
			}
			fn visit_u64<E>(self, v: u64) -> std::result::Result<Node, E> {
				Ok(i64::try_from(v).map(Node::Int).unwrap_or_else(|_| Node::Big(v.to_string())))
			}
			fn visit_f64<E>(self, v: f64) -> std::result::Result<Node, E> {
				Ok(Node::Number(v))
			}
			fn visit_str<E>(self, v: &str) -> std::result::Result<Node, E> {
				Ok(Node::Str(v.to_string()))
			}
			fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut A: A) -> std::result::Result<Node, A::Error> {

				let mut v = Vec::new();
				while let Some(N) = A.next_element()? {
					v.push(N);
				}
				Ok(Node::Array(v))

			}
			fn visit_map<A: serde::de::MapAccess<'de>>(self, mut A: A) -> std::result::Result<Node, A::Error> {

				let mut v = Vec::new();
				while let Some((K, N)) = A.next_entry::<String, Node>()? {
					v.push((K, N));
				}
				Ok(Node::Object(v))

			}
		}
		D.deserialize_any(V)

	}
}

impl Node {
	fn json(&self) -> String {
		match self {
			Node::Null => "null".into(),
			Node::Bool(B) => B.to_string(),
			Node::Int(I) => I.to_string(),
			Node::Number(N) => serde_json::Number::from_f64(*N).map(|N| N.to_string()).unwrap_or_else(|| "null".into()),
			Node::Big(S) => S.clone(),
			Node::Str(S) => serde_json::to_string(S).unwrap_or_default(),
			Node::Array(v) => format!("[{}]", v.iter().map(Node::json).collect::<Vec<_>>().join(",")),
			Node::Object(v) => {
				format!("{{{}}}", v.iter().map(|(k, N)| format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), N.json())).collect::<Vec<_>>().join(","))
			}
		}
	}

	fn cell(&self) -> Cell {
		match self {
			Node::Null => Cell::Empty,
			Node::Bool(B) => Cell::Bool(*B),
			Node::Int(I) => Cell::Int(*I),
			Node::Number(N) if N.is_finite() => Cell::Number(*N),
			Node::Number(N) => Cell::Text(N.to_string()),
			Node::Big(S) => Cell::Text(S.clone()),
			Node::Str(S) if Stamp::parse(S).is_some() => Stamp::parse(S).map(Cell::Date).unwrap_or(Cell::Empty),
			Node::Str(S) if S.is_empty() => Cell::Empty,
			Node::Str(S) => Cell::Text(S.clone()),
			Nested => Cell::Text(Nested.json()),
		}
	}
}

pub fn parse_json(Bytes: &[u8], Stem: &str) -> Result<Workbook> {

	let Text = crate::text::decode_text(Bytes);
	let Root: Node = serde_json::from_str(Text.trim_start_matches('\u{feff}')).map_err(|E| anyhow::anyhow!("not JSON: {E}"))?;
	match Root {
		Node::Object(Entries) if !Entries.is_empty() && Entries.iter().all(|(_, N)| matches!(N, Node::Array(_))) => Entries
			.into_iter()
			.map(|(Name, N)| Ok(Sheet { name: Name, rows: rows_of(N)? }))
			.collect(),
		Other => Ok(vec![Sheet { name: Stem.to_string(), rows: rows_of(Other)? }]),
	}

}

fn rows_of(Node: Node) -> Result<Vec<Vec<Cell>>> {

	let Items = match Node {
		Node::Array(Items) => Items,
		One @ Node::Object(_) => vec![One],
		_ => bail!("the JSON is no table: it is not a list of rows"),
	};
	if Items.iter().all(|N| matches!(N, Node::Array(_))) {
		return Ok(Items.into_iter().map(|N| if let Node::Array(v) = N { v.iter().map(Node::cell).collect() } else { Vec::new() }).collect());
	}
	if Items.iter().all(|N| matches!(N, Node::Object(_))) {
		let mut Keys: Vec<String> = Vec::new();
		let mut Seen = std::collections::HashSet::new();
		for N in &Items {
			if let Node::Object(Fields) = N {
				for (K, _) in Fields {
					if Seen.insert(K.clone()) {
						Keys.push(K.clone());
					}
				}
			}
		}
		let Index: std::collections::HashMap<&str, usize> = Keys.iter().enumerate().map(|(I, K)| (K.as_str(), I)).collect();
		let mut Rows = vec![Keys.iter().map(|K| Cell::Text(K.clone())).collect::<Vec<_>>()];
		for N in &Items {
			let mut Row = vec![Cell::Empty; Keys.len()];
			if let Node::Object(Fields) = N {
				for (K, v) in Fields {
					Row[Index[K.as_str()]] = v.cell();
				}
			}
			Rows.push(Row);
		}
		return Ok(Rows);
	}
	if Items.iter().any(|N| matches!(N, Node::Array(_) | Node::Object(_))) {
		bail!("the JSON list mixes rows of different kinds (objects, lists and plain values)");
	}
	let mut Rows = vec![vec![Cell::Text("value".into())]];
	Rows.extend(Items.iter().map(|N| vec![N.cell()]));
	Ok(Rows)

}

fn safe_part(Name: &str) -> String {

	let S: String = Name.chars().map(|C| if C.is_control() || "\\/:*?\"<>|".contains(C) { '_' } else { C }).collect();
	let S = S.trim().trim_end_matches('.').trim();
	if S.is_empty() { "sheet".into() } else { S.chars().take(80).collect() }

}

pub fn convert_table_file(Source: &Path, To: TableFormat, Options: &TableOptions) -> Result<Vec<PathBuf>> {

	let Workbook = read_table(Source)?;
	let Dir = Source.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", Source.display()))?;
	let Stem = Source.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_default();
	if To.holds_sheets() {
		let Bytes = if To == TableFormat::Xlsx { table_out::xlsx(&Workbook)? } else { table_out::ods(&Workbook)? };
		return Ok(vec![crate::write_new(Dir, &crate::target_name(Source, To.ext()), &Bytes)?]);
	}
	let Sheets: Vec<&Sheet> = Workbook.iter().filter(|S| !S.is_empty()).collect();
	anyhow::ensure!(!Sheets.is_empty(), "the file holds no data");
	let Many = Sheets.len() > 1;
	let mut Made = Vec::new();
	for Sheet in Sheets {
		let Title = if Sheet.name.is_empty() { Stem.as_str() } else { Sheet.name.as_str() };
		let Bytes = match To {
			TableFormat::Csv => table_out::csv(Sheet, if Options.semicolon { ';' } else { ',' }),
			TableFormat::Tsv => table_out::csv(Sheet, '\t'),
			TableFormat::Json => table_out::json(Sheet, Options.compact_json),
			TableFormat::Html => table_out::html(Sheet, Title),
			TableFormat::Markdown => table_out::markdown(Sheet),
			TableFormat::Xlsx | TableFormat::Ods => unreachable!("handled above"),
		};
		let Name = if Many { format!("{Stem} - {}.{}", safe_part(&Sheet.name), To.ext()) } else { crate::target_name(Source, To.ext()) };
		match crate::write_new(Dir, &Name, &Bytes) {
			Ok(path) => Made.push(path),
			Err(E) => {
				return Err(anyhow::Error::from(E).context(format!("{Name} could not be written")));
			}
		}
	}
	Ok(Made)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn tmp(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-table-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn text_rows(Rows: &[Vec<Cell>]) -> Vec<Vec<String>> {
		Rows.iter().map(|R| R.iter().map(Cell::text).collect()).collect()
	}

	#[test]
	fn what_a_field_stands_for() {

		assert_eq!(Cell::infer("42", false), Cell::Int(42));
		assert_eq!(Cell::infer("-3.5", false), Cell::Number(-3.5));
		assert_eq!(Cell::infer("3,5", true), Cell::Number(3.5));
		assert_eq!(Cell::infer("3,5", false), Cell::Text("3,5".into()));
		assert_eq!(Cell::infer("TRUE", false), Cell::Bool(true));
		assert_eq!(Cell::infer("", false), Cell::Empty);
		for Id in ["007", "+905321234567", "1e5", "1234567890123456", "1.2.3", "0x10", "-0", " 5"] {
			assert_eq!(Cell::infer(Id, false), Cell::Text(Id.into()), "{Id}");
		}
		assert_eq!(Cell::infer("0.5", false), Cell::Number(0.5));
		assert_eq!(Cell::infer("0", false), Cell::Int(0));
		match Cell::infer("2024-02-29 13:05:09", false) {
			Cell::Date(D) => assert_eq!((D.year, D.month, D.day, D.hour, D.minute, D.second, D.time), (2024, 2, 29, 13, 5, 9, true)),
			Other => panic!("{Other:?}"),
		}
		assert_eq!(Cell::infer("2023-02-29", false), Cell::Text("2023-02-29".into()), "a day that does not exist");
		assert_eq!(Cell::infer("2024-05-01", false).text(), "2024-05-01");

	}

	#[test]
	fn the_targets_of_a_selection() {

		use TableFormat::*;
		assert_eq!(table_targets(["csv"]), [Tsv, Xlsx, Ods, Json, Html, Markdown]);
		assert_eq!(table_targets(["xls"]), TableFormat::ALL, "an XLS is no format we write");
		assert_eq!(table_targets(["csv", "csv"]), [Tsv, Xlsx, Ods, Json, Html, Markdown]);
		assert_eq!(table_targets(["csv", "xlsx"]), TableFormat::ALL, "a mixed selection");
		assert!(table_targets(["csv", "png"]).is_empty());
		assert!(table_targets(["md"]).is_empty(), "Markdown is a text file here");
		assert!(table_targets([]).is_empty());
		assert_eq!(TableFormat::of_target_name("md"), Some(Markdown));

	}

	#[test]
	fn csv_is_read_whatever_its_separator_and_quoting() {

		let Rows = parse_csv("a;b;c\r\n1;\"x;y\";3,5\r\n\"he said \"\"hi\"\"\";;\r\n\r\n".as_bytes(), None).unwrap();
		assert_eq!(text_rows(&Rows), [["a", "b", "c"], ["1", "x;y", "3.5"], ["he said \"hi\"", "", ""]]);
		assert_eq!(Rows[1][2], Cell::Number(3.5), "a decimal comma in a ; file");
		let Rows = parse_csv(b"sep=|\nname|n\nx|1\n", None).unwrap();
		assert_eq!(text_rows(&Rows), [["name", "n"], ["x", "1"]]);
		let Rows = parse_csv("\u{feff}a,b\n\"multi\nline\",2".as_bytes(), None).unwrap();
		assert_eq!(text_rows(&Rows), [["a", "b"], ["multi\nline", "2"]]);
		let Rows = parse_csv(b"a\tb\n1,5\t2\n", None).unwrap();
		assert_eq!(Rows[1][0], Cell::Text("1,5".into()), "a tab file keeps its commas");
		let Rows = parse_csv(&[0xDD, b';', 0xFE, b'\n', 0xF0, b';', 0xFD], None).unwrap();
		assert_eq!(text_rows(&Rows), [["İ", "ş"], ["ğ", "ı"]]);

	}

	#[test]
	fn a_windows_1254_csv_keeps_its_euro_sign_and_curly_quotes() {

		let Rows = parse_csv(&[0x80, b'5', b';', 0x93, b'a', 0x94, b'\n', 0x96, b';', 0x92, b's', b'\n'], None).unwrap();
		assert_eq!(text_rows(&Rows), [["\u{20ac}5", "\u{201c}a\u{201d}"], ["\u{2013}", "\u{2019}s"]]);

	}

	#[test]
	fn json_tables_keep_their_column_order() {

		let Wb = parse_json(br#"[{"z":1,"a":"x","n":null},{"a":"y","extra":true,"z":2.5}]"#, "f").unwrap();
		assert_eq!(text_rows(&Wb[0].rows), [vec!["z", "a", "n", "extra"], vec!["1", "x", "", ""], vec!["2.5", "y", "", "TRUE"]]);
		assert_eq!(Wb[0].rows[1][0], Cell::Int(1));
		let Wb = parse_json(br#"{"One":[[1,2]],"Two":[{"k":"007"}]}"#, "f").unwrap();
		assert_eq!(Wb.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
		assert_eq!(Wb[1].rows[1][0], Cell::Text("007".into()));
		let Wb = parse_json(br#"[{"o":{"b":1,"a":[1,2]}}]"#, "f").unwrap();
		assert_eq!(Wb[0].rows[1][0], Cell::Text(r#"{"b":1,"a":[1,2]}"#.into()), "a nested value keeps its shape and order");
		assert!(parse_json(b"[{\"a\":1}, 5]", "f").is_err());
		assert!(parse_json(b"12", "f").is_err());
		assert!(parse_json(b"{not json", "f").is_err());
		let Wb = parse_json(b"[3,4]", "f").unwrap();
		assert_eq!(text_rows(&Wb[0].rows), [["value"], ["3"], ["4"]]);

	}

	#[test]
	fn every_pair_keeps_the_cells() {

		let Dir = tmp("pairs");
		let Src = Dir.join("data.csv");
		std::fs::write(&Src, "name,qty,price,ok,day,note\nçay,3,2.5,true,2024-05-01,\"a, \"\"b\"\"\"\nkahve,10,0.75,false,2024-05-02 08:30:00,007\n").unwrap();
		let Expect = read_table(&Src).unwrap();
		for Via in [TableFormat::Xlsx, TableFormat::Ods, TableFormat::Json, TableFormat::Tsv] {
			let Mid = convert_table_file(&Src, Via, &TableOptions::default()).unwrap();
			assert_eq!(Mid.len(), 1);
			let Back = read_table(&Mid[0]).unwrap();
			assert_eq!(Back.len(), 1, "{Via:?}");
			assert_eq!(text_rows(&Back[0].rows), text_rows(&Expect[0].rows), "{Via:?}");
			assert_eq!(Back[0].rows[1][1], Cell::Int(3), "{Via:?}: a number stays one");
			assert_eq!(Back[0].rows[1][3], Cell::Bool(true), "{Via:?}: a truth value stays one");
			assert!(matches!(Back[0].rows[1][4], Cell::Date(_)), "{Via:?}: a date stays one");
			assert_eq!(Back[0].rows[2][5], Cell::Text("007".into()), "{Via:?}: an ID stays text");
		}
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn sheets_become_files_and_nothing_is_replaced() {

		let Dir = tmp("sheets");
		let Wb = vec![
			Sheet { name: "Sales".into(), rows: vec![vec![Cell::Text("a".into())], vec![Cell::Int(1)]] },
			Sheet { name: "Empty".into(), rows: vec![] },
			Sheet { name: "Q1/Q2".into(), rows: vec![vec![Cell::Text("b".into())], vec![Cell::Number(2.5)]] },
		];
		let Book = Dir.join("book.xlsx");
		std::fs::write(&Book, table_out::xlsx(&Wb).unwrap()).unwrap();
		std::fs::write(Dir.join("book - Sales.csv"), "taken").unwrap();
		let Made = convert_table_file(&Book, TableFormat::Csv, &TableOptions::default()).unwrap();
		let Names: Vec<String> = Made.iter().map(|P| P.file_name().unwrap().to_string_lossy().into_owned()).collect();
		assert_eq!(Names, ["book - Sales (2).csv", "book - Q1_Q2.csv"]);
		assert_eq!(std::fs::read_to_string(Dir.join("book - Sales.csv")).unwrap(), "taken");
		let Bytes = std::fs::read(&Made[1]).unwrap();
		assert!(Bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "UTF-8 with its mark, for Excel");
		let ods = convert_table_file(&Book, TableFormat::Ods, &TableOptions::default()).unwrap();
		let Back = read_table(&ods[0]).unwrap();
		assert_eq!(Back.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Sales", "Empty", "Q1/Q2"].map(|n| n.replace('/', "_")));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_file_that_is_no_table_is_an_error_not_a_crash() {

		let Dir = tmp("bad");
		for (Name, Body) in [("a.xlsx", &b"PK\x03\x04 not really"[..]), ("b.ods", b"nope"), ("c.xls", b"\xD0\xCF\x11\xE0 broken"), ("d.json", b"[1,"), ("e.csv", b"")] {
			let P = Dir.join(Name);
			std::fs::write(&P, Body).unwrap();
			assert!(convert_table_file(&P, TableFormat::Json, &TableOptions::default()).is_err(), "{Name}");
		}
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

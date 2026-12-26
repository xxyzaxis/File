use std::cmp::Ordering;
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::entry::Entry;
use crate::sort::{SortDir, SortSpec, lower, natural_cmp};

pub const MAX_COLUMNS: usize = 20;
pub const DEFAULT_WIDTH: u16 = 130;
pub const MIN_WIDTH: u16 = 70;
pub const MAX_WIDTH: u16 = 600;

pub fn is_canonical_name(S: &str) -> bool {
	(3..=160).contains(&S.len())
		&& S.starts_with(|C: char| C.is_ascii_alphabetic())
		&& !S.ends_with('.')
		&& !S.contains("..")
		&& S.contains('.')
		&& S.chars().all(|C| C.is_ascii_alphanumeric() || matches!(C, '.' | '_' | '-'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChosenColumn {
	pub name: String,
	pub width: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChosenColumns {
	cols: Vec<ChosenColumn>,
}

impl ChosenColumns {
	pub fn from_setting(Items: &[String]) -> Self {

		let mut Cols: Vec<ChosenColumn> = Vec::new();
		for Item in Items {
			let (Name, Width) = match Item.rsplit_once(':') {
				Some((N, W)) => (N, W.trim().parse::<u16>().unwrap_or(DEFAULT_WIDTH)),
				None => (Item.as_str(), DEFAULT_WIDTH),
			};
			let Name = Name.trim();
			if !is_canonical_name(Name) || Cols.iter().any(|C| C.name == Name) || Cols.len() >= MAX_COLUMNS {
				continue;
			}
			Cols.push(ChosenColumn { name: Name.to_string(), width: Width.clamp(MIN_WIDTH, MAX_WIDTH) });
		}
		Self { cols: Cols }

	}

	pub fn to_setting(&self) -> Vec<String> {
		self.cols.iter().map(|C| format!("{}:{}", C.name, C.width)).collect()
	}

	pub fn is_empty(&self) -> bool {
		self.cols.is_empty()
	}

	pub fn len(&self) -> usize {
		self.cols.len()
	}

	pub fn iter(&self) -> impl Iterator<Item = &ChosenColumn> {
		self.cols.iter()
	}

	pub fn get(&self, Ix: usize) -> Option<&ChosenColumn> {
		self.cols.get(Ix)
	}

	pub fn contains(&self, Name: &str) -> bool {
		self.cols.iter().any(|C| C.name == Name)
	}

	pub fn position(&self, Name: &str) -> Option<usize> {
		self.cols.iter().position(|C| C.name == Name)
	}

	pub fn names(&self) -> Vec<Arc<str>> {
		self.cols.iter().map(|C| Arc::from(C.name.as_str())).collect()
	}

	pub fn toggle(&mut self, Name: &str, Width: u16) -> bool {

		if let Some(I) = self.position(Name) {
			self.cols.remove(I);
			return false;
		}
		if self.cols.len() >= MAX_COLUMNS || !is_canonical_name(Name) {
			return false;
		}
		self.cols.push(ChosenColumn { name: Name.to_string(), width: Width.clamp(MIN_WIDTH, MAX_WIDTH) });
		true

	}

	pub fn set_width(&mut self, Ix: usize, Width: u16) {
		if let Some(C) = self.cols.get_mut(Ix) {
			C.width = Width.clamp(MIN_WIDTH, MAX_WIDTH);
		}
	}
}

pub fn fit_count(Widths: impl IntoIterator<Item = u16>, Room: f32) -> usize {

	let mut Left = Room;
	let mut N = 0;
	for W in Widths {
		if f32::from(W) > Left {
			break;
		}
		Left -= f32::from(W);
		N += 1;
	}
	N

}

pub fn fallback_label(Canonical: &str) -> String {

	let Last = Canonical.rsplit('.').next().unwrap_or(Canonical);
	let mut Out = String::with_capacity(Last.len() + 4);
	let mut PrevLower = false;
	for C in Last.chars() {
		if C.is_ascii_uppercase() && PrevLower {
			Out.push(' ');
		}
		PrevLower = C.is_ascii_lowercase() || C.is_ascii_digit();
		Out.push(C);
	}
	Out

}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PropKind {
	#[default]
	Text,
	Number,
	DateTime,
	Bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum PropValue {
	#[default]
	Empty,
	Int(i64),
	Float(f64),
	Text(Arc<str>),
}

impl PropValue {
	pub fn float(F: f64) -> Self {
		if F.is_nan() { PropValue::Empty } else { PropValue::Float(F) }
	}

	pub fn text(S: &str) -> Self {
		if S.is_empty() { PropValue::Empty } else { PropValue::Text(S.into()) }
	}

	pub fn is_empty(&self) -> bool {
		matches!(self, PropValue::Empty)
	}

	fn as_f64(&self) -> Option<f64> {
		match self {
			PropValue::Int(I) => Some(*I as f64),
			PropValue::Float(F) => Some(*F),
			_ => None,
		}
	}

	pub fn cmp_present(&self, Other: &Self) -> Ordering {
		match (self, Other) {
			(PropValue::Int(A), PropValue::Int(b)) => A.cmp(b),
			(PropValue::Text(A), PropValue::Text(b)) => natural_cmp(A, b),
			(PropValue::Empty, PropValue::Empty) => Ordering::Equal,
			_ => match (self.as_f64(), Other.as_f64()) {
				(Some(A), Some(b)) => A.partial_cmp(&b).unwrap_or(Ordering::Equal),
				(Some(_), None) => Ordering::Less,
				(None, Some(_)) => Ordering::Greater,
				(None, None) => Ordering::Equal,
			},
		}
	}
}

pub fn compare_values(A: &PropValue, b: &PropValue, Dir: SortDir) -> Ordering {
	match (A.is_empty(), b.is_empty()) {
		(true, true) => Ordering::Equal,
		(true, false) => Ordering::Greater,
		(false, true) => Ordering::Less,
		(false, false) => {
			let O = A.cmp_present(b);
			if Dir == SortDir::Desc { O.reverse() } else { O }
		}
	}
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PropCell {
	pub text: Arc<str>,
	pub value: PropValue,
}

impl PropCell {
	pub fn empty() -> Self {
		Self { text: Arc::from(""), value: PropValue::Empty }
	}

	pub fn new(Text: &str, Value: PropValue) -> Self {
		Self { text: Arc::from(Text), value: Value }
	}
}

pub fn rating_stars(Value: u64) -> u8 {
	match Value {
		0 => 0,
		1..=12 => 1,
		13..=37 => 2,
		38..=62 => 3,
		63..=87 => 4,
		_ => 5,
	}
}

pub fn rating_stars_text(Stars: u8) -> &'static str {
	match Stars {
		1 => "★☆☆☆☆",
		2 => "★★☆☆☆",
		3 => "★★★☆☆",
		4 => "★★★★☆",
		5 => "★★★★★",
		_ => "",
	}
}

pub fn rating_cell_stars(Cell: &PropCell) -> Option<u8> {

	let Raw = match &Cell.value {
		PropValue::Int(V) if *V > 0 => *V as u64,
		PropValue::Float(V) if *V > 0.0 => *V as u64,
		_ => return None,
	};
	let Stars = rating_stars(Raw);
	(Stars > 0).then_some(Stars)

}

pub fn sort_order(Entries: &[Entry], Values: &[PropValue], Spec: &SortSpec) -> Vec<u32> {

	let empty = PropValue::Empty;
	let mut Idx: Vec<u32> = (0..Entries.len() as u32).collect();
	let Mixed = crate::sort::folders_first_by_name_only();
	Idx.sort_unstable_by(|&X, &Y| {
		let (A, b) = (&Entries[X as usize], &Entries[Y as usize]);
		if Spec.dirs_first && !Mixed && A.is_dir() != b.is_dir() {
			return if A.is_dir() { Ordering::Less } else { Ordering::Greater };
		}
		if Spec.files_first && !Mixed && A.is_dir() != b.is_dir() {
			return if A.is_dir() { Ordering::Greater } else { Ordering::Less };
		}
		let (Va, Vb) = (Values.get(X as usize).unwrap_or(&empty), Values.get(Y as usize).unwrap_or(&empty));
		compare_values(Va, Vb, Spec.dir).then_with(|| {
			let O = natural_cmp(A.shown(), b.shown());
			if Spec.dir == SortDir::Desc { O.reverse() } else { O }
		})
	});
	Idx

}

pub const UNSPECIFIED: &str = "Belirtilmemiş";

pub fn group_keys(Cells: &[PropCell], Kind: PropKind, MonthName: &dyn Fn(u32) -> String) -> Vec<(u32, String)> {

	let none = (u32::MAX, UNSPECIFIED.to_string());
	if Kind == PropKind::DateTime {
		use chrono::{Datelike, TimeZone};
		return Cells
			.iter()
			.map(|C| match &C.value {
				PropValue::Int(Ms) if *Ms != 0 => match chrono::Local.timestamp_millis_opt(*Ms).single() {
					Some(t) => {
						let (Y, M) = (t.year().clamp(0, 9999) as u32, t.month());
						((10_000 - Y) * 12 + (12 - M), format!("{} {Y}", MonthName(M)))
					}
					None => none.clone(),
				},
				_ => none.clone(),
			})
			.collect();
	}
	let mut Present: Vec<usize> = (0..Cells.len()).filter(|&I| !Cells[I].value.is_empty()).collect();
	Present.sort_by(|&A, &b| Cells[A].value.cmp_present(&Cells[b].value));
	let mut RankOf = vec![u32::MAX; Cells.len()];
	let mut Rank = 0u32;
	let mut Distinct: Vec<usize> = Vec::new();
	for (K, &I) in Present.iter().enumerate() {
		if K > 0 && Cells[Present[K - 1]].value.cmp_present(&Cells[I].value) != Ordering::Equal {
			Rank += 1;
		}
		if K == 0 || Rank as usize == Distinct.len() {
			Distinct.push(I);
		}
		RankOf[I] = Rank;
	}
	let Numeric = Cells.iter().any(|C| matches!(C.value, PropValue::Int(_) | PropValue::Float(_)));
	let mut Out = vec![none; Cells.len()];
	if Numeric && Distinct.len() > 30usize {
		let N = Present.len();
		let Step = N.div_ceil(10).max(1);
		let mut Groups: Vec<std::ops::Range<usize>> = Vec::new();
		let mut Start = 0;
		for K in 1..=N {
			let Boundary = K == N || (K - Start >= Step && RankOf[Present[K]] != RankOf[Present[K - 1]]);
			if Boundary {
				Groups.push(Start..K);
				Start = K;
			}
		}
		for (b, G) in Groups.into_iter().enumerate() {
			let Chunk = &Present[G];
			let (Lo, Hi) = (&Cells[Chunk[0]].text, &Cells[Chunk[Chunk.len() - 1]].text);
			let Label = if Lo == Hi { Lo.to_string() } else { format!("{Lo} – {Hi}") };
			for &I in Chunk {
				Out[I] = (b as u32, Label.clone());
			}
		}
	} else if !Numeric && Distinct.len() > 200usize {
		for &I in &Present {
			let First = Cells[I].text.chars().next().unwrap_or(' ');
			let Label = if First.is_ascii_digit() { "0–9".to_string() } else { crate::sort::upper(&First.to_string()) };
			let Order = if First.is_ascii_digit() { 0 } else { 1 + Label.chars().next().map_or(0, |C| C as u32) };
			Out[I] = (Order, Label);
		}
	} else {
		for &I in &Present {
			Out[I] = (RankOf[I], Cells[I].text.to_string());
		}
	}
	Out

}

pub const CACHE_CAP: usize = 150_000;

#[derive(Debug)]
struct Record {
	size: u64,
	modified_ms: i64,
	cells: Vec<(Arc<str>, PropCell)>,
}

#[derive(Debug)]
pub struct PropCache {
	files: HashMap<PathBuf, Record>,
	cap: usize,
}

impl Default for PropCache {
	fn default() -> Self {
		Self::with_cap(CACHE_CAP)
	}
}

impl PropCache {
	pub fn with_cap(Cap: usize) -> Self {
		Self { files: HashMap::new(), cap: Cap.max(1) }
	}

	pub fn get(&self, path: &Path, Size: u64, ModifiedMs: i64, Name: &str) -> Option<&PropCell> {

		let R = self.files.get(path)?;
		if R.size != Size || R.modified_ms != ModifiedMs {
			return None;
		}
		R.cells.iter().find(|(N, _)| &**N == Name).map(|(_, C)| C)

	}

	pub fn has_all(&self, path: &Path, Size: u64, ModifiedMs: i64, Names: &[Arc<str>]) -> bool {
		match self.files.get(path) {
			Some(R) if R.size == Size && R.modified_ms == ModifiedMs => Names.iter().all(|N| R.cells.iter().any(|(M, _)| M == N)),
			_ => false,
		}
	}

	pub fn put(&mut self, path: PathBuf, Size: u64, ModifiedMs: i64, Cells: Vec<(Arc<str>, PropCell)>) {

		if self.files.len() >= self.cap && !self.files.contains_key(&path) {
			let mut DropN = (self.cap / 8).max(1);
			self.files.retain(|_, _| {
				if DropN > 0 {
					DropN -= 1;
					false
				} else {
					true
				}
			});
		}
		let R = self.files.entry(path).or_insert_with(|| Record { size: Size, modified_ms: ModifiedMs, cells: Vec::new() });
		if R.size != Size || R.modified_ms != ModifiedMs {
			*R = Record { size: Size, modified_ms: ModifiedMs, cells: Vec::new() };
		}
		for (Name, Cell) in Cells {
			match R.cells.iter_mut().find(|(N, _)| *N == Name) {
				Some(Slot) => Slot.1 = Cell,
				None => R.cells.push((Name, Cell)),
			}
		}

	}

	pub fn len(&self) -> usize {
		self.files.len()
	}

	pub fn is_empty(&self) -> bool {
		self.files.is_empty()
	}

	pub fn clear(&mut self) {
		self.files.clear();
	}
}

pub fn plan(Visible: Range<usize>, Margin: usize, Len: usize, mut Done: impl FnMut(usize) -> bool, Limit: usize) -> Vec<usize> {

	let Start = Visible.start.min(Len);
	let End = Visible.end.min(Len);
	let AfterEnd = (End + Margin).min(Len);
	let BeforeStart = Start.saturating_sub(Margin);
	let mut Out = Vec::new();
	let Order = (Start..End).chain(End..AfterEnd).chain((BeforeStart..Start).rev());
	for I in Order {
		if Out.len() >= Limit {
			break;
		}
		if !Done(I) {
			Out.push(I);
		}
	}
	Out

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
	pub done: usize,
	pub total: usize,
}

impl Progress {
	pub fn percent(self) -> u32 {
		if self.total == 0 { 100 } else { ((self.done.min(self.total) as u64 * 100) / self.total as u64) as u32 }
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
	Pictures,
	Music,
	Video,
	Documents,
}

pub const COMMON: &[(Category, &[&str])] = &[
	(
		Category::Pictures,
		&["System.Image.Dimensions", "System.Photo.DateTaken", "System.Photo.CameraModel", "System.Photo.CameraManufacturer", "System.Image.BitDepth"],
	),
	(
		Category::Music,
		&[
			"System.Music.Artist",
			"System.Music.AlbumTitle",
			"System.Title",
			"System.Music.TrackNumber",
			"System.Media.Duration",
			"System.Audio.EncodingBitrate",
			"System.Music.Genre",
			"System.Media.Year",
		],
	),
	(
		Category::Video,
		&["System.Media.Duration", "System.Video.FrameWidth", "System.Video.FrameHeight", "System.Video.FrameRate", "System.Video.TotalBitrate"],
	),
	(Category::Documents, &["System.Author", "System.Title", "System.Document.PageCount", "System.Document.WordCount"]),
];

pub fn category_of_ext(Ext: &str) -> Option<Category> {

	let E = Ext.to_ascii_lowercase();
	let Is = |List: &[&str]| List.contains(&E.as_str());
	if Is(&["jpg", "jpeg", "jpe", "png", "heic", "heif", "webp", "avif", "jxl", "tif", "tiff", "gif", "bmp", "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "srw", "pef"]) {
		Some(Category::Pictures)
	} else if Is(&["mp3", "flac", "m4a", "aac", "ogg", "oga", "opus", "wav", "wma", "aiff", "aif", "ape", "alac"]) {
		Some(Category::Music)
	} else if Is(&["mp4", "m4v", "mkv", "mov", "avi", "wmv", "webm", "ts", "mts", "m2ts", "mpg", "mpeg", "3gp", "flv", "mxf", "m2v", "vob"]) {
		Some(Category::Video)
	} else if Is(&["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf"]) {
		Some(Category::Documents)
	} else {
		None
	}

}

pub fn dominant_category<'a>(Exts: impl IntoIterator<Item = Option<&'a str>>) -> Option<Category> {

	let mut Counts = [0usize; 4];
	let mut Total = 0usize;
	for E in Exts {
		Total += 1;
		if let Some(C) = E.and_then(category_of_ext) {
			Counts[C as usize] += 1;
		}
	}
	let (I, N) = Counts.iter().copied().enumerate().max_by_key(|(_, N)| *N)?;
	(N > 0 && N * 2 > Total).then(|| [Category::Pictures, Category::Music, Category::Video, Category::Documents][I])

}

pub fn common_of(C: Category) -> &'static [&'static str] {
	COMMON.iter().find(|(K, _)| *K == C).map_or(&[], |(_, List)| List)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChooserRow {
	Heading(Option<Category>),
	Item(usize),
}

pub fn chooser_rows(All: &[(String, String)], Query: &str) -> Vec<ChooserRow> {

	let Q = lower(Query.trim());
	let Find = |Name: &str| All.iter().position(|(C, _)| C == Name);
	if Q.is_empty() {
		let mut Rows = Vec::new();
		let mut CommonSeen = std::collections::HashSet::new();
		for (Cat, Names) in COMMON {
			let Items: Vec<usize> = Names.iter().filter_map(|N| Find(N)).collect();
			if Items.is_empty() {
				continue;
			}
			Rows.push(ChooserRow::Heading(Some(*Cat)));
			for I in Items {
				CommonSeen.insert(I);
				Rows.push(ChooserRow::Item(I));
			}
		}
		Rows.push(ChooserRow::Heading(None));
		Rows.extend((0..All.len()).filter(|I| !CommonSeen.contains(I)).map(ChooserRow::Item));
		return Rows;
	}
	let Matches = |I: usize| lower(&All[I].1).contains(&Q) || lower(&All[I].0).contains(&Q);
	let mut Rows = Vec::new();
	let mut Seen = std::collections::HashSet::new();
	for (_, Names) in COMMON {
		for N in *Names {
			if let Some(I) = Find(N)
				&& Matches(I)
				&& Seen.insert(I)
			{
				Rows.push(ChooserRow::Item(I));
			}
		}
	}
	Rows.extend((0..All.len()).filter(|&I| Matches(I) && !Seen.contains(&I)).map(ChooserRow::Item));
	Rows

}

#[cfg(test)]
mod tests {
	use super::{Category, category_of_ext, common_of, dominant_category};

	#[test]
	fn a_folder_is_of_the_kind_most_of_its_files_are() {

		assert_eq!(category_of_ext("JPG"), Some(Category::Pictures));
		assert_eq!(category_of_ext("ts"), Some(Category::Video));
		assert_eq!(category_of_ext("mxf"), Some(Category::Video));
		assert_eq!(category_of_ext("M2V"), Some(Category::Video));
		assert_eq!(category_of_ext("vob"), Some(Category::Video));
		assert_eq!(category_of_ext("txt"), None);
		let Photos = [Some("jpg"), Some("jpg"), Some("png"), None, Some("txt")];
		assert_eq!(dominant_category(Photos), Some(Category::Pictures));
		let Mixed = [Some("jpg"), Some("mp3"), Some("mp4"), Some("pdf")];
		assert_eq!(dominant_category(Mixed), None);
		assert_eq!(dominant_category([Some("mp3"), Some("flac")]), Some(Category::Music));
		assert_eq!(dominant_category(std::iter::empty::<Option<&str>>()), None);
		assert!(common_of(Category::Pictures).contains(&"System.Photo.DateTaken"));

	}

	use super::*;
	use crate::entry::EntryKind;

	fn s(Items: &[&str]) -> Vec<String> {
		Items.iter().map(|X| X.to_string()).collect()
	}

	#[test]
	fn settings_form_round_trips_and_drops_garbage() {

		let C = ChosenColumns::from_setting(&s(&[
			"System.Media.Duration:140",
			"System.Music.Artist",
			"System.Media.Duration:200",
			"not a name",
			"System.Author:5000",
			"System.Title:abc",
			"..:5",
		]));
		assert_eq!(C.len(), 4);
		assert_eq!(C.to_setting(), s(&["System.Media.Duration:140", "System.Music.Artist:130", "System.Author:600", "System.Title:130"]));
		let Again = ChosenColumns::from_setting(&C.to_setting());
		assert_eq!(Again, C);
		assert!(ChosenColumns::from_setting(&[]).is_empty());

	}

	#[test]
	fn columns_are_capped_and_toggled() {

		let mut C = ChosenColumns::default();
		for I in 0..MAX_COLUMNS + 3 {
			C.toggle(&format!("System.Test.P{I}"), 100);
		}
		assert_eq!(C.len(), MAX_COLUMNS);
		assert!(!C.toggle("System.Test.P0", 100), "toggling a chosen column removes it");
		assert_eq!(C.len(), MAX_COLUMNS - 1);
		assert!(C.toggle("System.Test.New", 5), "room again");
		assert_eq!(C.get(C.len() - 1).unwrap().width, MIN_WIDTH, "a width is kept in range");
		C.set_width(0, 5000);
		assert_eq!(C.get(0).unwrap().width, MAX_WIDTH);
		assert!(!C.toggle("bad name", 100));

	}

	#[test]
	fn fitting_takes_whole_columns_in_order() {

		assert_eq!(fit_count([100, 100, 100], 250.), 2);
		assert_eq!(fit_count([100, 300, 50], 250.), 1, "a column that does not fit stops the rest");
		assert_eq!(fit_count([], 250.), 0);
		assert_eq!(fit_count([100], 99.), 0);

	}

	#[test]
	fn a_label_is_made_from_the_canonical_name() {

		assert_eq!(fallback_label("System.Photo.DateTaken"), "Date Taken");
		assert_eq!(fallback_label("System.Title"), "Title");
		assert_eq!(fallback_label("System.Video.FrameRate"), "Frame Rate");

	}

	#[test]
	fn numbers_order_as_numbers_text_naturally_and_empty_values_come_last_both_ways() {

		let Vals = [PropValue::Int(10), PropValue::Int(9), PropValue::Float(9.5), PropValue::Empty, PropValue::text("b2"), PropValue::text("b10"), PropValue::Empty];
		let mut Asc: Vec<usize> = (0..Vals.len()).collect();
		Asc.sort_by(|&A, &b| compare_values(&Vals[A], &Vals[b], SortDir::Asc));
		assert_eq!(Asc, vec![1, 2, 0, 4, 5, 3, 6]);
		let mut Desc: Vec<usize> = (0..Vals.len()).collect();
		Desc.sort_by(|&A, &b| compare_values(&Vals[A], &Vals[b], SortDir::Desc));
		assert_eq!(&Desc[..5], &[5, 4, 0, 2, 1]);
		assert!(Vals[Desc[5]].is_empty() && Vals[Desc[6]].is_empty(), "empty values stay last when descending");
		assert_eq!(PropValue::float(f64::NAN), PropValue::Empty);
		assert_eq!(PropValue::text(""), PropValue::Empty);
		assert_eq!(PropValue::Int(100).cmp_present(&PropValue::Int(20)), Ordering::Greater);

	}

	fn file(Name: &str) -> Entry {
		Entry::new(Name, EntryKind::File, 1, 1, 1, 0)
	}
	fn dir(Name: &str) -> Entry {
		Entry::new(Name, EntryKind::Dir, 0, 1, 1, 0x10)
	}

	#[test]
	fn a_sort_keeps_folders_first_puts_empty_last_and_breaks_ties_by_name() {

		let Entries = vec![file("c.mp3"), dir("album"), file("a.mp3"), file("b.mp3"), file("d.mp3")];
		let Values = vec![PropValue::Int(200), PropValue::Empty, PropValue::Int(200), PropValue::Int(100), PropValue::Empty];
		let mut Spec = SortSpec { dir: SortDir::Asc, ..SortSpec::default() };
		assert_eq!(sort_order(&Entries, &Values, &Spec), vec![1, 3, 2, 0, 4]);
		Spec.dir = SortDir::Desc;
		assert_eq!(sort_order(&Entries, &Values, &Spec), vec![1, 0, 2, 3, 4]);
		Spec.dirs_first = false;
		Spec.files_first = true;
		assert_eq!(*sort_order(&Entries, &Values, &Spec).last().unwrap(), 1, "files first puts the folder last");
		assert_eq!(sort_order(&Entries, &Values[..2], &SortSpec::default()).len(), 5);

	}

	fn cell(Text: &str, V: PropValue) -> PropCell {
		PropCell::new(Text, V)
	}

	#[test]
	fn groups_by_value_with_files_without_a_value_in_their_own_last_group() {

		let Cells = vec![cell("Rock", PropValue::text("Rock")), cell("", PropValue::Empty), cell("Jazz", PropValue::text("Jazz")), cell("Rock", PropValue::text("Rock"))];
		let G = group_keys(&Cells, PropKind::Text, &|M| M.to_string());
		assert_eq!(G[0], G[3]);
		assert!(G[2].0 < G[0].0, "Jazz sorts before Rock");
		assert_eq!(G[1], (u32::MAX, UNSPECIFIED.to_string()));

	}

	#[test]
	fn many_numbers_are_cut_into_ten_groups_and_many_texts_group_by_first_letter() {

		let Nums: Vec<PropCell> = (0..100).map(|I| cell(&format!("{I} s"), PropValue::Int(I))).collect();
		let G = group_keys(&Nums, PropKind::Number, &|M| M.to_string());
		let mut Labels: Vec<_> = G.iter().map(|X| X.1.clone()).collect();
		Labels.dedup();
		assert_eq!(Labels.len(), 10);
		assert_eq!(G[0].1, "0 s – 9 s");
		assert!(G.windows(2).all(|w| w[0].0 <= w[1].0), "the groups follow the values");
		let Texts: Vec<PropCell> = (0..300).map(|I| cell(&format!("{}{I}", if I % 2 == 0 { "alfa" } else { "Beta" }), PropValue::text(&format!("{}{I}", if I % 2 == 0 { "alfa" } else { "Beta" })))).collect();
		let G = group_keys(&Texts, PropKind::Text, &|M| M.to_string());
		let mut Labels: Vec<_> = G.iter().map(|X| X.1.clone()).collect();
		Labels.sort();
		Labels.dedup();
		assert_eq!(Labels, vec!["A".to_string(), "B".to_string()]);

	}

	#[test]
	fn dates_group_by_month_newest_first() {

		use chrono::TimeZone;
		let Ms = |Y, M, D| chrono::Local.with_ymd_and_hms(Y, M, D, 12, 0, 0).unwrap().timestamp_millis();
		let Cells = vec![
			cell("a", PropValue::Int(Ms(2024, 3, 5))),
			cell("b", PropValue::Int(Ms(2026, 1, 9))),
			cell("c", PropValue::Int(Ms(2024, 3, 28))),
			cell("", PropValue::Empty),
			cell("d", PropValue::Int(Ms(1965, 6, 15))),
			cell("e", PropValue::Int(0)),
		];
		let G = group_keys(&Cells, PropKind::DateTime, &|M| format!("M{M}"));
		assert_eq!(G[0], G[2]);
		assert_eq!(G[0].1, "M3 2024");
		assert!(G[1].0 < G[0].0, "2026 before 2024");
		assert_eq!(G[3].0, u32::MAX);
		assert_eq!(G[4].1, "M6 1965");
		assert!(G[4].0 > G[0].0, "1965 after 2024, newest first");
		assert_eq!(G[5].0, u32::MAX, "0 is still no date");

	}

	#[test]
	fn the_cache_forgets_a_file_that_changed() {

		let mut C = PropCache::default();
		let P = PathBuf::from("a.mp3");
		let Names: Vec<Arc<str>> = vec![Arc::from("System.Title"), Arc::from("System.Music.Artist")];
		C.put(P.clone(), 10, 5, vec![(Names[0].clone(), cell("T", PropValue::text("T")))]);
		assert_eq!(C.get(&P, 10, 5, "System.Title").unwrap().text.as_ref(), "T");
		assert!(!C.has_all(&P, 10, 5, &Names), "the artist was never read");
		C.put(P.clone(), 10, 5, vec![(Names[1].clone(), PropCell::empty())]);
		assert!(C.has_all(&P, 10, 5, &Names), "an empty answer counts as read");
		assert!(C.get(&P, 11, 5, "System.Title").is_none(), "another size");
		assert!(C.get(&P, 10, 6, "System.Title").is_none(), "another time");
		C.put(P.clone(), 11, 5, vec![(Names[0].clone(), cell("U", PropValue::text("U")))]);
		assert!(C.get(&P, 10, 5, "System.Music.Artist").is_none(), "a changed file starts over");
		assert_eq!(C.get(&P, 11, 5, "System.Title").unwrap().text.as_ref(), "U");
		assert_eq!(C.len(), 1);
		C.clear();
		assert!(C.is_empty());

	}

	#[test]
	fn the_cache_drops_an_eighth_at_its_cap_not_everything() {

		let mut C = PropCache::with_cap(80);
		for I in 0..80 {
			C.put(PathBuf::from(format!("f{I}")), 1, 1, Vec::new());
		}
		assert_eq!(C.len(), 80);
		C.put(PathBuf::from("one more"), 1, 1, Vec::new());
		assert_eq!(C.len(), 80 - 10 + 1, "ten went, the new one is in");
		let some = C.files.keys().next().unwrap().clone();
		C.put(some, 1, 1, Vec::new());
		assert_eq!(C.len(), 71);
		assert_eq!(PropCache::default().cap, CACHE_CAP);

	}

	#[test]
	fn files_with_the_same_value_are_never_split_over_two_number_groups() {

		let mut Vals: Vec<i64> = (0..45).collect();
		Vals.extend(std::iter::repeat_n(20, 11));
		let Cells: Vec<PropCell> = Vals.iter().map(|V| cell(&format!("{V} s"), PropValue::Int(*V))).collect();
		let G = group_keys(&Cells, PropKind::Number, &|M| M.to_string());
		let Of20: std::collections::HashSet<&(u32, String)> = Vals.iter().zip(&G).filter(|(V, _)| **V == 20).map(|(_, K)| K).collect();
		assert_eq!(Of20.len(), 1, "every file with the value 20 is in one group");
		let mut Labels: Vec<&String> = G.iter().map(|X| &X.1).collect();
		Labels.dedup();
		assert!(Labels.len() <= 10 && Labels.len() >= 5, "{} groups", Labels.len());
		let mut ByValue: Vec<usize> = (0..Vals.len()).collect();
		ByValue.sort_by_key(|&I| Vals[I]);
		assert!(ByValue.windows(2).all(|w| G[w[0]].0 <= G[w[1]].0), "the groups follow the values");

	}

	#[test]
	fn a_plan_reads_what_is_visible_first_then_ahead_then_behind_and_skips_what_is_done() {

		let P = plan(40..45, 3, 100, |_| false, 100);
		assert_eq!(P, vec![40, 41, 42, 43, 44, 45, 46, 47, 39, 38, 37]);
		let P = plan(40..45, 3, 100, |I| I % 2 == 0, 100);
		assert_eq!(P, vec![41, 43, 45, 47, 39, 37]);
		assert_eq!(plan(40..45, 3, 100, |_| false, 4), vec![40, 41, 42, 43]);
		assert_eq!(plan(0..2, 2, 3, |_| false, 100), vec![0, 1, 2]);
		assert_eq!(plan(98..120, 5, 100, |_| false, 100), vec![98, 99, 97, 96, 95, 94, 93]);
		assert!(plan(0..0, 5, 0, |_| false, 10).is_empty());

	}

	#[test]
	fn progress_is_a_percentage_that_never_passes_a_hundred() {

		assert_eq!(Progress { done: 0, total: 0 }.percent(), 100);
		assert_eq!(Progress { done: 1, total: 4 }.percent(), 25);
		assert_eq!(Progress { done: 9, total: 4 }.percent(), 100);

	}

	fn props() -> Vec<(String, String)> {
		[
			("System.Author", "Yazarlar"),
			("System.Music.Artist", "Katkıda bulunan sanatçılar"),
			("System.Photo.DateTaken", "Çekim tarihi"),
			("System.Media.Duration", "Uzunluk"),
			("System.Zeta.Other", "Başka bir şey"),
			("System.Title", "Başlık"),
		]
		.iter()
		.map(|(A, b)| (A.to_string(), b.to_string()))
		.collect()
	}

	#[test]
	fn the_chooser_lists_the_common_ones_first_under_their_kind_then_the_rest() {

		let All = props();
		let Rows = chooser_rows(&All, "");
		assert_eq!(Rows[0], ChooserRow::Heading(Some(Category::Pictures)));
		assert_eq!(Rows[1], ChooserRow::Item(2));
		let At = Rows.iter().position(|R| *R == ChooserRow::Heading(None)).unwrap();
		assert_eq!(&Rows[At + 1..], &[ChooserRow::Item(4)]);
		assert_eq!(Rows.iter().filter(|R| **R == ChooserRow::Item(3)).count(), 2);

	}

	#[test]
	fn the_chooser_search_matches_either_name_in_any_case_and_keeps_common_ones_first() {

		let All = props();
		assert_eq!(chooser_rows(&All, "BAŞ"), vec![ChooserRow::Item(5), ChooserRow::Item(4)], "Title is common, the other is not");
		assert_eq!(chooser_rows(&All, "system.zeta"), vec![ChooserRow::Item(4)]);
		assert_eq!(chooser_rows(&All, "  "), chooser_rows(&All, ""));
		assert!(chooser_rows(&All, "yok böyle").is_empty());

	}

	#[test]
	fn rating_values_map_to_windows_star_tiers() {

		assert_eq!(rating_stars(0), 0);
		assert_eq!(rating_stars(1), 1);
		assert_eq!(rating_stars(12), 1);
		assert_eq!(rating_stars(13), 2);
		assert_eq!(rating_stars(25), 2);
		assert_eq!(rating_stars(37), 2);
		assert_eq!(rating_stars(38), 3);
		assert_eq!(rating_stars(50), 3);
		assert_eq!(rating_stars(62), 3);
		assert_eq!(rating_stars(63), 4);
		assert_eq!(rating_stars(75), 4);
		assert_eq!(rating_stars(87), 4);
		assert_eq!(rating_stars(88), 5);
		assert_eq!(rating_stars(99), 5);
		assert_eq!(rating_stars_text(0), "");
		assert_eq!(rating_stars_text(4), "★★★★☆");
		assert_eq!(rating_cell_stars(&PropCell::new("75", PropValue::Int(75))), Some(4));
		assert_eq!(rating_cell_stars(&PropCell::new("0", PropValue::Int(0))), None);

	}
}

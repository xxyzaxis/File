use std::collections::{HashMap, HashSet};

use regex::RegexBuilder;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameItem {
	pub name: String,
	pub is_dir: bool,
	pub modified_ms: i64,
	pub created_ms: i64,
}

impl RenameItem {
	pub fn new(Name: impl Into<String>, IsDir: bool, ModifiedMs: i64) -> Self {
		Self { name: Name.into(), is_dir: IsDir, modified_ms: ModifiedMs, created_ms: 0 }
	}

	pub fn with_created(mut self, CreatedMs: i64) -> Self {

		self.created_ms = CreatedMs;
		self

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseKind {
	Lower,
	Upper,
	Title,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
	FindReplace { find: String, replace: String, case_insensitive: bool, regex: bool },
	Pattern { pattern: String, start: i64, step: i64 },
	Case(CaseKind),
	PrefixSuffix { prefix: String, suffix: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameSpec {
	pub mode: Mode,
	pub include_ext: bool,
	pub existing: Vec<String>,
}

impl RenameSpec {
	pub fn new(Mode: Mode) -> Self {
		Self { mode: Mode, include_ext: false, existing: Vec::new() }
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RenameError {
	Empty,
	InvalidChars,
	TrailingDotSpace,
	Reserved,
	TooLong,
	Duplicate,
	Exists,
	BadRegex(String),
}

impl std::fmt::Display for RenameError {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {

		use crate::tr::tr;
		match self {
			RenameError::Empty => F.write_str(tr("Ad boş olamaz")),
			RenameError::InvalidChars => F.write_str(tr("Geçersiz karakter: < > : \" / \\ | ? * veya denetim karakteri")),
			RenameError::TrailingDotSpace => F.write_str(tr("Ad nokta veya boşlukla bitemez")),
			RenameError::Reserved => F.write_str(tr("Ayrılmış Windows adı")),
			RenameError::TooLong => F.write_str(tr("Ad çok uzun")),
			RenameError::Duplicate => F.write_str(tr("Aynı ada çıkan başka bir öğe var")),
			RenameError::Exists => F.write_str(tr("Klasörde bu ada sahip başka bir öğe var")),
			RenameError::BadRegex(E) => F.write_str(&tr("Geçersiz düzenli ifade: {error}").replace("{error}", E)),
		}

	}
}

impl std::error::Error for RenameError {}

pub fn split_ext(Name: &str, IsDir: bool) -> (&str, &str) {

	if IsDir {
		return (Name, "");
	}
	match Name.rfind('.') {
		Some(I) if I > 0 => (&Name[..I], &Name[I..]),
		_ => (Name, ""),
	}

}

pub const SHORTCUT_EXTENSIONS: [&str; 4] = ["lnk", "url", "pif", "appref-ms"];

pub fn is_shortcut_ext(Ext: &str) -> bool {

	let Ext = Ext.strip_prefix('.').unwrap_or(Ext);
	SHORTCUT_EXTENSIONS.iter().any(|S| Ext.eq_ignore_ascii_case(S))

}

pub fn has_shortcut_ext(Name: &str) -> bool {

	let (_, Ext) = split_ext(Name, false);
	is_shortcut_ext(Ext)

}

fn title_case(S: &str) -> String {
	crate::sort::title(S)
}

fn format_date(Ms: i64) -> String {

	use chrono::{DateTime, Local};
	if Ms == 0 {
		return String::new();
	}
	DateTime::from_timestamp_millis(Ms)
		.map(|D| D.with_timezone(&Local).format("%Y-%m-%d").to_string())
		.unwrap_or_default()

}

pub fn expand_template(Pattern: &str, mut Lookup: impl FnMut(&str) -> Option<String>) -> String {

	let mut Out = String::new();
	let mut Rest = Pattern;
	while let Some(Open) = Rest.find('{') {
		Out.push_str(&Rest[..Open]);
		let After = &Rest[Open + 1..];
		let Some(Close) = After.find('}') else {
			Out.push_str(&Rest[Open..]);
			return Out;
		};
		let Tok = &After[..Close];
		match Lookup(Tok) {
			Some(Text) => Out.push_str(&Text),
			None => {
				Out.push('{');
				Out.push_str(Tok);
				Out.push('}');
			}
		}
		Rest = &After[Close + 1..];
	}
	Out.push_str(Rest);
	Out

}

struct Dates {
	modified: String,
	created: String,
	today: String,
}

fn expand_pattern(Pattern: &str, N: i64, Stem: &str, Ext: &str, Dates: &Dates) -> String {
	expand_template(Pattern, |Tok| match Tok {
		"name" => Some(Stem.to_string()),
		"ext" => Some(Ext.trim_start_matches('.').to_string()),
		"date" => Some(Dates.modified.clone()),
		"created" => Some(Dates.created.clone()),
		"today" => Some(Dates.today.clone()),
		"n" => Some(N.to_string()),
		t if t.starts_with("n:") => t[2..].parse::<usize>().ok().map(|W| format!("{N:0w$}", w = W.min(32))),
		_ => None,
	})
}

const RESERVED: [&str; 30] = [
	"CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
	"COM9", "COM¹", "COM²", "COM³", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "LPT¹",
	"LPT²", "LPT³",
];

pub fn is_device_name(Name: &str) -> bool {

	let Base = Name.split('.').next().unwrap_or("").trim_end().to_uppercase();
	RESERVED.contains(&Base.as_str())

}

pub fn number_same_names(Names: &[String], Number: impl Fn(u32) -> String, Taken: impl Fn(&str) -> bool) -> Option<Vec<String>> {

	if Names.len() < 2 || Names[0].is_empty() || Names.iter().any(|N| N.to_lowercase() != Names[0].to_lowercase()) {
		return None;
	}
	let (Stem, Ext) = match Names[0].rfind('.') {
		Some(I) if I > 0 => (&Names[0][..I], &Names[0][I..]),
		_ => (Names[0].as_str(), ""),
	};
	let mut Out = Vec::with_capacity(Names.len());
	let mut N = 1u32;
	while Out.len() < Names.len() {
		let Candidate = format!("{Stem}{}{Ext}", Number(N));
		N += 1;
		if !Taken(&Candidate) {
			Out.push(Candidate);
		}
	}
	Some(Out)

}

pub fn validate(Name: &str) -> Result<(), RenameError> {

	if Name.trim().is_empty() {
		return Err(RenameError::Empty);
	}
	if Name.chars().any(|C| matches!(C, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (C as u32) < 32) {
		return Err(RenameError::InvalidChars);
	}
	if Name.ends_with('.') || Name.ends_with(' ') {
		return Err(RenameError::TrailingDotSpace);
	}
	if is_device_name(Name) {
		return Err(RenameError::Reserved);
	}
	if Name.encode_utf16().count() > 255 {
		return Err(RenameError::TooLong);
	}
	Ok(())

}

fn find_regex(Spec: &RenameSpec) -> Option<Result<regex::Regex, RenameError>> {

	let Mode::FindReplace { find: Find, case_insensitive: CaseInsensitive, regex: Regex, .. } = &Spec.mode else { return None };
	if Find.is_empty() {
		return None;
	}
	let Pat = if *Regex { Find.clone() } else { regex::escape(Find) };
	Some(RegexBuilder::new(&Pat).case_insensitive(*CaseInsensitive).build().map_err(|E| RenameError::BadRegex(E.to_string().lines().last().unwrap_or("").trim().to_string())))

}

fn numbered_groups(Replace: &str, Groups: usize) -> String {

	let mut Out = String::with_capacity(Replace.len() + 8);
	let mut Rest = Replace;
	while let Some(At) = Rest.find('$') {
		Out.push_str(&Rest[..At]);
		Rest = &Rest[At + 1..];
		let Digits = Rest.bytes().take_while(u8::is_ascii_digit).count();
		if Digits == 0 {
			let Whole = match Rest.as_bytes().first() {
				Some(b'$') => 1,
				Some(b'{') => Rest.find('}').map_or(0, |End| End + 1),
				_ => 0,
			};
			Out.push_str(if Whole == 0 && Rest.starts_with('{') { "$$" } else { "$" });
			Out.push_str(&Rest[..Whole]);
			Rest = &Rest[Whole..];
		} else if let Some(N) = (1..=Digits).rev().find(|&N| Rest[..N].parse::<usize>().is_ok_and(|G| G < Groups)) {
			Out.push_str("${");
			Out.push_str(&Rest[..N]);
			Out.push('}');
			Rest = &Rest[N..];
		} else {
			Out.push_str("$$");
		}
	}
	Out.push_str(Rest);
	Out

}

fn transform(Item: &RenameItem, Idx: usize, Spec: &RenameSpec, Re: Option<&Result<regex::Regex, RenameError>>) -> Result<String, RenameError> {

	let (Stem, Ext) = split_ext(&Item.name, Item.is_dir);
	let (Target, Tail): (&str, &str) = if Spec.include_ext { (&Item.name, "") } else { (Stem, Ext) };
	let Body = match &Spec.mode {
		Mode::FindReplace { replace: Replace, regex: Regex, .. } => {
			if let Some(Re) = Re {
				let Re = Re.as_ref().map_err(Clone::clone)?;
				if *Regex {
					Re.replace_all(Target, numbered_groups(Replace, Re.captures_len()).as_str()).into_owned()
				} else {
					Re.replace_all(Target, regex::NoExpand(Replace.as_str())).into_owned()
				}
			} else {
				Target.to_string()
			}
		}
		Mode::Pattern { pattern: Pattern, start: Start, step: Step } => {
			let N = Start.saturating_add(Step.saturating_mul(Idx as i64));
			let NameTok = if Spec.include_ext { Item.name.as_str() } else { Stem };
			let When = |Tok: &str, Ms: i64| if Pattern.contains(Tok) { format_date(Ms) } else { String::new() };
			let Dates = Dates {
				modified: When("{date", Item.modified_ms),
				created: When("{created", Item.created_ms),
				today: When("{today", chrono::Local::now().timestamp_millis()),
			};
			expand_pattern(Pattern, N, NameTok, Ext, &Dates)
		}
		Mode::Case(K) => {
			let (Words, ExtPart) = if Spec.include_ext { split_ext(Target, Item.is_dir) } else { (Target, "") };
			let Words = match K {
				CaseKind::Lower => crate::sort::lower(Words),
				CaseKind::Upper => crate::sort::upper(Words),
				CaseKind::Title => title_case(Words),
			};
			let ExtPart = match K {
				CaseKind::Upper => ExtPart.to_ascii_uppercase(),
				_ => ExtPart.to_ascii_lowercase(),
			};
			format!("{Words}{ExtPart}")
		}
		Mode::PrefixSuffix { prefix: Prefix, suffix: Suffix } => format!("{Prefix}{Target}{Suffix}"),
	};
	Ok(format!("{Body}{Tail}"))

}

pub fn compute(Items: &[RenameItem], Spec: &RenameSpec) -> Vec<Result<String, RenameError>> {

	let Re = find_regex(Spec);
	let mut Out: Vec<Result<String, RenameError>> = Items
		.iter()
		.enumerate()
		.map(|(I, It)| {
			let N = transform(It, I, Spec, Re.as_ref())?;
			validate(&N)?;
			Ok(N)
		})
		.collect();

	let mut Count: HashMap<String, usize> = HashMap::new();
	for N in Out.iter().flatten() {
		*Count.entry(N.to_lowercase()).or_default() += 1;
	}
	let Existing: HashSet<String> = Spec.existing.iter().map(|S| S.to_lowercase()).collect();
	for r in Out.iter_mut() {
		if let Ok(N) = r {
			let K = N.to_lowercase();
			if Count.get(&K).copied().unwrap_or(0) > 1 {
				*r = Err(RenameError::Duplicate);
			} else if Existing.contains(&K) {
				*r = Err(RenameError::Exists);
			}
		}
	}
	Out

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
	pub from: String,
	pub to: String,
}

pub fn plan(Pairs: &[(String, String)], Tmp: impl Fn(usize) -> String) -> Vec<Step> {

	let Changed: Vec<(usize, &(String, String))> = Pairs.iter().enumerate().filter(|(_, (A, b))| A != b).collect();
	let Olds: HashSet<String> = Changed.iter().map(|(_, (A, _))| A.to_lowercase()).collect();
	let (mut Out, mut Direct, mut Back) = (Vec::new(), Vec::new(), Vec::new());
	for (I, (Old, New)) in Changed {
		let CaseOnly = Old.to_lowercase() == New.to_lowercase();
		if !CaseOnly && Olds.contains(&New.to_lowercase()) {
			let t = Tmp(I);
			Out.push(Step { from: Old.clone(), to: t.clone() });
			Back.push(Step { from: t, to: New.clone() });
		} else {
			Direct.push(Step { from: Old.clone(), to: New.clone() });
		}
	}
	Out.extend(Direct);
	Out.extend(Back);
	Out

}

pub fn tidy_name(Name: &str) -> String {

	let mut Out = String::with_capacity(Name.len() + 8);
	for C in Name.chars() {
		match C {
			':' => Out.push_str(if Out.ends_with(' ') { "- " } else { " - " }),
			'/' | '\\' | '|' => Out.push('-'),
			'"' => Out.push('\''),
			'*' | '?' | '<' | '>' => {}
			C if (C as u32) < 0x20 => {}
			C => Out.push(C),
		}
	}
	let mut Single = String::with_capacity(Out.len());
	for C in Out.chars() {
		if !(C == ' ' && Single.ends_with(' ')) {
			Single.push(C);
		}
	}
	let Name = Single.trim_start().trim_end_matches([' ', '.']);
	match Name.rfind('.') {
		Some(Dot) if Name[..Dot].ends_with(' ') && !Name[..Dot].trim_end().is_empty() => format!("{}{}", Name[..Dot].trim_end(), &Name[Dot..]),
		_ => Name.to_string(),
	}

}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
	pub front: usize,
	pub back: usize,
	pub removed: usize,
	pub inserted: String,
	pub head: String,
	pub tail: String,
}

pub fn edit_between(Before: &str, After: &str) -> Edit {

	let A: Vec<char> = Before.chars().collect();
	let b: Vec<char> = After.chars().collect();
	let Front = A.iter().zip(&b).take_while(|(X, Y)| X == Y).count();
	let Back = A[Front..].iter().rev().zip(b[Front..].iter().rev()).take_while(|(X, Y)| X == Y).count();
	Edit {
		front: Front,
		back: Back,
		removed: A.len() - Front - Back,
		inserted: b[Front..b.len() - Back].iter().collect(),
		head: A[..Front].iter().collect(),
		tail: A[A.len() - Back..].iter().collect(),
	}

}

pub fn apply_edit(Name: &str, Edit: &Edit) -> String {

	let C: Vec<char> = Name.chars().collect();
	if Edit.front == 0 && Edit.back == 0 {
		return Edit.inserted.clone();
	}
	let Len = C.len();
	let (HeadOk, TailOk) = (Name.starts_with(&Edit.head), Name.ends_with(&Edit.tail));
	let FromStart = match (HeadOk, TailOk) {
		(true, false) => true,
		(false, true) => false,
		_ => Edit.front <= Edit.back,
	};
	let (Start, End) = if FromStart {
		let Start = Edit.front.min(Len);
		(Start, (Start + Edit.removed).min(Len))
	} else {
		let End = Len.saturating_sub(Edit.back);
		(End.saturating_sub(Edit.removed), End)
	};
	let mut Out: String = C[..Start].iter().collect();
	Out.push_str(&Edit.inserted);
	Out.extend(&C[End..]);
	Out

}

fn shown_ext_len(Text: &str, Original: &str) -> usize {
	if Original.is_empty() {
		0
	} else if Text.ends_with(Original) {
		Original.len()
	} else {
		Text.rfind('.').filter(|Dot| *Dot > 0).map_or(0, |Dot| Text.len() - Dot)
	}
}

pub fn carry_edit(Name: &str, NameExt: &str, Before: &str, After: &str, LeadExt: &str, Replaced: Option<&str>) -> String {

	let (Stem, Ext) = Before.split_at(Before.len() - shown_ext_len(Before, LeadExt));
	let All = !Before.is_empty() && Replaced == Some(Before);
	let Some(AfterStem) = After.strip_suffix(Ext) else {
		if All {
			return After.to_string();
		}
		return apply_edit(Name, &edit_between(Before, After));
	};
	let (Own, Keep) = Name.split_at(Name.len() - shown_ext_len(Name, NameExt));
	if All || (!Stem.is_empty() && Replaced == Some(Stem)) {
		return format!("{AfterStem}{Keep}");
	}
	apply_edit(Own, &edit_between(Stem, AfterStem)) + Keep

}

pub fn fill_tokens(Text: &str, N: i64, ModifiedMs: i64, CreatedMs: i64) -> String {

	let Dates = Dates { modified: format_date(ModifiedMs), created: format_date(CreatedMs), today: chrono::Local::now().format("%Y-%m-%d").to_string() };
	expand_template(Text, |Tok| match Tok {
		"date" => Some(Dates.modified.clone()),
		"created" => Some(Dates.created.clone()),
		"today" => Some(Dates.today.clone()),
		"n" => Some(N.to_string()),
		t if t.starts_with("n:") => t[2..].parse::<usize>().ok().map(|W| format!("{N:0w$}", w = W.min(32))),
		_ => None,
	})

}

#[cfg(test)]
mod tests {
	#[test]
	fn several_items_renamed_to_one_name_are_numbered() {

		let Explorer = |N: u32| format!(" ({N})");
		let Same = vec!["Holiday".to_string(); 3];
		assert_eq!(super::number_same_names(&Same, Explorer, |_| false).unwrap(), ["Holiday (1)", "Holiday (2)", "Holiday (3)"]);
		let WithExt = vec!["photo.jpg".to_string(), "PHOTO.jpg".to_string()];
		assert_eq!(super::number_same_names(&WithExt, Explorer, |_| false).unwrap(), ["photo (1).jpg", "photo (2).jpg"]);
		assert_eq!(super::number_same_names(&Same[..2], Explorer, |N| N == "Holiday (1)").unwrap(), ["Holiday (2)", "Holiday (3)"]);
		assert!(super::number_same_names(&["a".to_string(), "b".to_string()], Explorer, |_| false).is_none(), "different names stay");
		assert!(super::number_same_names(&["a".to_string()], Explorer, |_| false).is_none(), "one item stays");
		assert_eq!(super::number_same_names(&vec![".env".to_string(); 2], Explorer, |_| false).unwrap(), [".env (1)", ".env (2)"]);
		let LowLine = |N: u32| format!("_{N:02}");
		assert_eq!(super::number_same_names(&WithExt, LowLine, |N| N == "photo_01.jpg").unwrap(), ["photo_02.jpg", "photo_03.jpg"]);

	}

	#[test]
	fn a_name_with_characters_windows_refuses_is_tidied_as_written() {

		use super::tidy_name;
		assert_eq!(tidy_name("Report: draft 2026?.txt"), "Report - draft 2026.txt");
		assert_eq!(tidy_name("Notes: Q4 \"final\""), "Notes - Q4 'final'");
		assert_eq!(tidy_name("Episode 1: The Beginning"), "Episode 1 - The Beginning");
		assert_eq!(tidy_name("Episode 1 : The Beginning"), "Episode 1 - The Beginning", "no double spaces around the dash");
		assert_eq!(tidy_name("AC/DC 1\\2 | live"), "AC-DC 1-2 - live");
		assert_eq!(tidy_name("what? <why>*"), "what why");
		assert_eq!(tidy_name("trailing dots..  "), "trailing dots");
		assert_eq!(tidy_name("a\tb"), "ab", "control characters go");
		assert_eq!(tidy_name("fine name.txt"), "fine name.txt", "a good name is left as it is");
		assert_eq!(tidy_name("doc2   .docx"), "doc2.docx", "spaces before the extension go, as in File Explorer");
		assert_eq!(tidy_name("a .b.txt"), "a .b.txt", "only before the last dot");
		assert_eq!(tidy_name("photo 1 . jpg"), "photo 1. jpg");
		assert_eq!(tidy_name("???"), "", "nothing left: the caller says so");

	}

	use super::*;

	#[test]
	fn an_edit_in_one_name_happens_in_all_of_them() {

		let All = |Names: &[&str], Before: &str, After: &str| -> Vec<String> {
			let E = edit_between(Before, After);
			Names.iter().map(|N| apply_edit(N, &E)).collect()
		};
		assert_eq!(All(&["File1", "File2", "File33"], "File1", "ile1"), ["ile1", "ile2", "ile33"]);
		assert_eq!(All(&["a", "bbb"], "a", "Xa"), ["Xa", "Xbbb"]);
		assert_eq!(All(&["a", "bbb"], "a", "a_x"), ["a_x", "bbb_x"]);
		assert_eq!(All(&["File1", "File22"], "File1", "File"), ["File", "File2"]);
		assert_eq!(All(&["a.txt", "long name.txt"], "a.txt", "a 2.txt"), ["a 2.txt", "long name 2.txt"]);
		assert_eq!(All(&["one", "three"], "one", "P"), ["P", "P"]);
		assert_eq!(All(&["abcdef", "ab"], "abcdef", "abf"), ["abf", "ab"]);
		assert_eq!(All(&["Özet", "Çiçek"], "Özet", "zet"), ["zet", "içek"]);

	}

	#[test]
	fn an_edit_of_the_name_leaves_every_extension() {

		fn typed(Lead: &str, LeadExt: &str, Others: &[(&str, &str)], Steps: &[&str]) -> Vec<String> {

			let mut Before = Lead.to_string();
			let mut Names: Vec<String> = Others.iter().map(|(N, _)| N.to_string()).collect();
			for Now in Steps {
				for (N, (_, Ext)) in Names.iter_mut().zip(Others) {
					*N = carry_edit(N, Ext, &Before, Now, LeadExt, None);
				}
				Before = Now.to_string();
			}
			Names

		}
		let Others = [("Shot.png", ".png"), ("A much longer name.jpeg", ".jpeg")];
		assert_eq!(typed("Recording.mp4", ".mp4", &Others, &[".mp4"]), [".png", ".jpeg"]);
		assert_eq!(typed("Recording.mp4", ".mp4", &Others, &[".mp4", "4.mp4", "4..mp4", "4. .mp4", "4. M.mp4"]), ["4. M.png", "4. M.jpeg"]);
		let Back: Vec<String> = (0..9).rev().map(|N| format!("{}.mp4", &"Recording"[..N])).collect();
		assert_eq!(typed("Recording.mp4", ".mp4", &Others, &Back.iter().map(String::as_str).collect::<Vec<_>>()), [".png", ".jpeg"]);
		assert_eq!(typed("a.mp4", ".mp4", &Others, &["a..mp4", "a.2.mp4"]), ["Shot.2.png", "A much longer name.2.jpeg"]);
		assert_eq!(typed("Trip", "", &Others, &["P", "Pa"]), ["Pa.png", "Pa.jpeg"]);
		assert_eq!(typed("a.mp4", ".mp4", &[("v1.2", "")], &["a_x.mp4"]), ["v1.2_x"]);
		assert_eq!(typed("a.txt", ".txt", &[("bb.txt", ".txt")], &["a.tx", "a.t", "a.", "a.m", "a.md"]), ["bb.md"]);

	}

	#[test]
	fn a_whole_name_typed_over_is_the_new_name_of_all() {

		let Carry = |Name: &str, Ext: &str, Before: &str, After: &str, Lead: &str, Replaced: &str| carry_edit(Name, Ext, Before, After, Lead, Some(Replaced));
		assert_eq!(Carry("Shot.png", ".png", "Report.mp4", "R.mp4", ".mp4", "Report"), "R.png");
		assert_eq!(Carry("Shot.png", ".png", "Report.mp4", "t.mp4", ".mp4", "Report"), "t.png");
		assert_eq!(Carry("Holiday", "", "Trip", "T", "", "Trip"), "T");
		assert_eq!(Carry("Shot.png", ".png", "Report.mp4", "R", ".mp4", "Report.mp4"), "R");
		assert_eq!(Carry("Shot.png", ".png", "Report.mp4", "Rome.mp4", ".mp4", "Report.mp4"), "Rome.png");
		assert_eq!(Carry("Shot 1.png", ".png", "Report 1.mp4", "Report 2.mp4", ".mp4", "1"), "Shot 2.png");
		assert_eq!(Carry("Shot.png", ".png", "Report.mp4", "Repor.mp4", ".mp4", "t"), "Sho.png");

	}

	#[test]
	fn the_inserted_tokens_are_filled_for_each_item() {

		assert_eq!(fill_tokens("Trip_{n:02}", 7, 0, 0), "Trip_07");
		assert_eq!(fill_tokens("{n}-{weird}", 3, 0, 0), "3-{weird}");
		let Day = 1_700_000_000_000;
		assert!(fill_tokens("{date}", 1, Day, 0).starts_with("2023-11-1"));
		assert_eq!(fill_tokens("{today}", 1, 0, 0), chrono::Local::now().format("%Y-%m-%d").to_string());
		assert_eq!(fill_tokens("{created}_{date}_{n}", 1, 0, 0), "__1");

	}

	fn items(N: &[&str]) -> Vec<RenameItem> {
		N.iter().map(|S| RenameItem::new(*S, false, 0)).collect()
	}
	fn ok(V: Vec<Result<String, RenameError>>) -> Vec<String> {
		V.into_iter().map(|r| r.unwrap()).collect()
	}
	fn pat(P: &str, Start: i64, Step: i64) -> RenameSpec {
		RenameSpec::new(Mode::Pattern { pattern: P.into(), start: Start, step: Step })
	}
	fn fr(F: &str, r: &str, Ci: bool, Regex: bool) -> RenameSpec {
		RenameSpec::new(Mode::FindReplace { find: F.into(), replace: r.into(), case_insensitive: Ci, regex: Regex })
	}
	fn st(A: &str, b: &str) -> Step {
		Step { from: A.into(), to: b.into() }
	}

	#[test]
	fn counter_padding_and_step() {

		let r = ok(compute(&items(&["a.jpg", "b.jpg", "c.png"]), &pat("Tatil_{n:03}", 1, 1)));
		assert_eq!(r, ["Tatil_001.jpg", "Tatil_002.jpg", "Tatil_003.png"]);
		let r = ok(compute(&items(&["a.txt", "b.txt"]), &pat("{n:02}-{name}", 10, 5)));
		assert_eq!(r, ["10-a.txt", "15-b.txt"]);
		let r = ok(compute(&items(&["x.txt", "y.txt"]), &pat("f{n}", 99, 1)));
		assert_eq!(r, ["f99.txt", "f100.txt"]);

	}

	#[test]
	fn pattern_ext_and_unknown_tokens() {

		assert_eq!(ok(compute(&items(&["a.b"]), &pat("{ext}{foo}", 1, 1))), ["b{foo}.b"]);
		let mut S = pat("{name}.{ext}", 1, 1);
		S.include_ext = true;
		assert_eq!(ok(compute(&items(&["a.b"]), &S)), ["a.b.b"]);

	}

	#[test]
	fn created_and_today_tokens() {

		let It = vec![RenameItem::new("a.txt", false, 1_700_000_000_000).with_created(1_600_000_000_000)];
		let r = ok(compute(&It, &pat("{created}_{today}", 1, 1)));
		let Today = chrono::Local::now().format("%Y-%m-%d").to_string();
		assert!(r[0].starts_with("2020-09-1"), "{r:?}");
		assert!(r[0].contains(&format!("_{Today}")), "{r:?}");
		let It = vec![RenameItem::new("a.txt", false, 1_700_000_000_000)];
		assert_eq!(ok(compute(&It, &pat("{created}{name}", 1, 1))), ["a.txt"]);

	}

	#[test]
	fn date_token() {

		let It = vec![RenameItem::new("a.txt", false, 1_700_000_000_000)];
		let r = ok(compute(&It, &pat("{date}", 1, 1)));
		assert!(r[0].ends_with(".txt") && r[0].len() == "2023-11-14.txt".len(), "{r:?}");

	}

	#[test]
	fn find_replace_plain_and_case() {

		assert_eq!(ok(compute(&items(&["IMG_1.jpg", "img_2.jpg"]), &fr("img", "Foto", true, false))), ["Foto_1.jpg", "Foto_2.jpg"]);
		assert_eq!(ok(compute(&items(&["IMG_1.jpg", "img_2.jpg"]), &fr("img", "Foto", false, false))), ["IMG_1.jpg", "Foto_2.jpg"]);
		assert_eq!(ok(compute(&items(&["a.txt"]), &fr("a", "$1", false, false))), ["$1.txt"]);
		assert_eq!(ok(compute(&items(&["txt.txt"]), &fr("txt", "doc", false, false))), ["doc.txt"]);
		let mut S = fr("txt", "md", false, false);
		S.include_ext = true;
		assert_eq!(ok(compute(&items(&["txt.txt"]), &S)), ["md.md"]);

	}

	#[test]
	fn regex_groups() {

		let S = fr(r"(\d{4})-(\d{2})-(\d{2})", "$3.$2.$1", false, true);
		assert_eq!(ok(compute(&items(&["rapor 2024-03-15.pdf"]), &S)), ["rapor 15.03.2024.pdf"]);
		assert!(matches!(compute(&items(&["a"]), &fr("(", "", false, true))[0], Err(RenameError::BadRegex(_))));

	}

	#[test]
	fn a_group_number_ends_where_its_digits_end() {

		let One = |Find: &str, Replace: &str, Name: &str| ok(compute(&items(&[Name]), &fr(Find, Replace, false, true))).remove(0);
		assert_eq!(One(r"IMG_(\d+)", "Trip $1_edit", "IMG_001.jpg"), "Trip 001_edit.jpg");
		assert_eq!(One(r"(\w+)-(\w+)", "$2x$1y", "a-b.txt"), "bxay.txt");
		assert_eq!(One(r"v(\d)", "v$10", "v2.txt"), "v20.txt");
		assert_eq!(One("(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)", "$10$1", "abcdefghij.txt"), "ja.txt");
		assert_eq!(One("(a)", "$1 $5", "a.txt"), "a $5.txt");
		assert_eq!(One("(?<year>\\d+)", "$0 ${1}_ $year ${year}_ $$1", "24.txt"), "24 24_ 24 24_ $1.txt");
		assert_eq!(One("(a)", "${ $1_b", "a.txt"), "${ a_b.txt");
		assert_eq!(One("(a)", "[${x $1}]$1", "a.txt"), "[]a.txt");
		assert_eq!(One("(a)", "$99999999999999999999999 $", "a.txt"), "$99999999999999999999999 $.txt");

	}

	#[test]
	fn case_modes() {

		let C = |K| RenameSpec::new(Mode::Case(K));
		assert_eq!(ok(compute(&items(&["Hello World.TXT"]), &C(CaseKind::Upper))), ["HELLO WORLD.TXT"]);
		assert_eq!(ok(compute(&items(&["Hello World.TXT"]), &C(CaseKind::Lower))), ["hello world.TXT"]);
		assert_eq!(ok(compute(&items(&["hELLO wORLD-foo_bar.txt"]), &C(CaseKind::Title))), ["Hello World-Foo_Bar.txt"]);
		let mut S = C(CaseKind::Lower);
		S.include_ext = true;
		assert_eq!(ok(compute(&items(&["A.TXT"]), &S)), ["a.txt"]);

	}

	#[test]
	fn prefix_suffix() {

		let S = RenameSpec::new(Mode::PrefixSuffix { prefix: "yeni_".into(), suffix: "_v2".into() });
		assert_eq!(ok(compute(&items(&["a.txt", ".env"]), &S)), ["yeni_a_v2.txt", "yeni_.env_v2"]);

	}

	#[test]
	fn conflicts() {

		let r = compute(&items(&["a.txt", "b.txt"]), &pat("same", 1, 1));
		assert_eq!(r, vec![Err(RenameError::Duplicate), Err(RenameError::Duplicate)]);
		let r = compute(&items(&["a", "b"]), &fr("a", "B", false, false));
		assert_eq!(r[0], Err(RenameError::Duplicate));
		assert_eq!(compute(&items(&["a.txt"]), &pat("x:y", 1, 1))[0], Err(RenameError::InvalidChars));
		assert_eq!(compute(&items(&["a"]), &pat("con", 1, 1))[0], Err(RenameError::Reserved));
		assert_eq!(validate("NUL.txt"), Err(RenameError::Reserved));
		assert_eq!(validate("console"), Ok(()));
		assert_eq!(compute(&items(&["a"]), &pat("", 1, 1))[0], Err(RenameError::Empty));
		assert_eq!(validate("a."), Err(RenameError::TrailingDotSpace));
		let mut S = pat("keep", 1, 1);
		S.existing = vec!["KEEP".into()];
		assert_eq!(compute(&items(&["a"]), &S)[0], Err(RenameError::Exists));

	}

	#[test]
	fn reserved_device_names_beyond_the_usual_list_are_refused() {

		for Name in ["CONIN$", "conout$.txt", "COM¹", "lpt².log", "COM³.txt", "LPT¹"] {
			assert_eq!(validate(Name), Err(RenameError::Reserved), "{Name}");
		}
		for Name in ["COM10", "CONSOLE", "COM¹0"] {
			assert_eq!(validate(Name), Ok(()), "{Name}");
		}

	}

	#[test]
	fn a_name_too_long_in_utf16_units_is_refused() {

		assert_eq!(validate(&"a".repeat(255)), Ok(()));
		assert_eq!(validate(&"a".repeat(256)), Err(RenameError::TooLong));
		assert_eq!(validate(&"😀".repeat(127)), Ok(()));
		assert_eq!(validate(&"😀".repeat(128)), Err(RenameError::TooLong));

	}

	#[test]
	fn swap_names_are_valid() {

		let r = compute(&items(&["a", "b"]), &pat("{n}", 2, -1));
		assert_eq!(ok(r), ["2", "1"]);
		let Pairs = vec![("a".to_string(), "b".to_string()), ("b".to_string(), "a".to_string())];
		let Steps = plan(&Pairs, |I| format!("~tmp{I}"));
		assert_eq!(Steps, vec![st("a", "~tmp0"), st("b", "~tmp1"), st("~tmp0", "b"), st("~tmp1", "a")]);

	}

	#[test]
	fn plan_chain_and_simple() {

		let Pairs = vec![
			("a".to_string(), "b".to_string()),
			("b".to_string(), "c".to_string()),
			("x".into(), "y".into()),
			("same".into(), "same".into()),
		];
		let Steps = plan(&Pairs, |I| format!("~t{I}"));
		let mut Fs: HashSet<String> = ["a", "b", "x", "same"].iter().map(|S| S.to_string()).collect();
		for Step { from: From, to: To } in Steps {
			assert!(Fs.remove(&From), "missing {From}");
			assert!(Fs.insert(To.clone()), "overwrite {To}");
		}
		let Want: HashSet<String> = ["b", "c", "y", "same"].iter().map(|S| S.to_string()).collect();
		assert_eq!(Fs, Want);
		assert_eq!(plan(&[("a.txt".into(), "A.txt".into())], |I| format!("~t{I}")), vec![st("a.txt", "A.txt")]);

	}

	#[test]
	fn shortcut_extensions_match_case_insensitively() {

		for Ext in ["lnk", ".lnk", "LNK", ".URL", "pif", ".PIF", "appref-ms", ".AppRef-MS"] {
			assert!(is_shortcut_ext(Ext), "{Ext}");
		}
		for Ext in ["", ".", "txt", ".exe", "lnkx", "my-lnk"] {
			assert!(!is_shortcut_ext(Ext), "{Ext}");
		}
		assert!(has_shortcut_ext("4-Media.lnk"));
		assert!(has_shortcut_ext("Site.URL"));
		assert!(has_shortcut_ext("My.App.appref-ms"));
		assert!(!has_shortcut_ext(".lnk"));
		assert!(!has_shortcut_ext("report.pdf"));

	}
}

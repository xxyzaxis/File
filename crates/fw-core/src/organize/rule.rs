use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::entry::{contains_ignore_case, fold_case, matches_patterns};
use crate::rename;

pub const DAY_MS: i64 = 86_400_000;

pub const TEMPLATE_VARS: [&str; 6] = ["name", "ext", "kind", "year", "month", "day"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind {
	Image,
	Video,
	Audio,
	Document,
	Archive,
	Program,
	Other,
}

impl FileKind {
	pub const ALL: [FileKind; 7] = [FileKind::Image, FileKind::Video, FileKind::Audio, FileKind::Document, FileKind::Archive, FileKind::Program, FileKind::Other];

	pub fn index(self) -> usize {
		self as usize
	}

	pub fn english_label(self) -> &'static str {
		match self {
			FileKind::Image => "Images",
			FileKind::Video => "Videos",
			FileKind::Audio => "Audio",
			FileKind::Document => "Documents",
			FileKind::Archive => "Archives",
			FileKind::Program => "Programs",
			FileKind::Other => "Other",
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Join {
	#[default]
	All,
	Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NameOp {
	Contains,
	StartsWith,
	EndsWith,
	Wildcard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cmp {
	Greater,
	Less,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeField {
	Modified,
	Created,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Condition {
	Name { op: NameOp, text: String },
	Extension { list: Vec<String> },
	Kind { kinds: Vec<FileKind> },
	Size { cmp: Cmp, bytes: u64 },
	Age { field: TimeField, cmp: Cmp, days: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
	MoveTo { folder: PathBuf },
	MoveToTemplate { template: String },
	Rename { template: String },
	Recycle,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
	pub id: u32,
	pub name: String,
	pub enabled: bool,
	pub folder: PathBuf,
	pub subfolders: bool,
	pub join: Join,
	pub conditions: Vec<Condition>,
	pub action: Action,
	pub auto: bool,
}

impl Default for Rule {
	fn default() -> Self {
		Self {
			id: 0,
			name: String::new(),
			enabled: true,
			folder: PathBuf::new(),
			subfolders: false,
			join: Join::All,
			conditions: Vec::new(),
			action: Action::Recycle,
			auto: false,
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFact {
	pub path: PathBuf,
	pub name: String,
	pub size: u64,
	pub modified_ms: i64,
	pub created_ms: i64,
	pub kind: FileKind,
	pub hidden: bool,
	pub link_target: Option<PathBuf>,
}

impl FileFact {
	pub fn new(path: impl Into<PathBuf>, Size: u64, ModifiedMs: i64, CreatedMs: i64, Kind: FileKind) -> Self {

		let path = path.into();
		let Name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
		Self { path, name: Name, size: Size, modified_ms: ModifiedMs, created_ms: CreatedMs, kind: Kind, hidden: false, link_target: None }

	}
}

pub fn ext_of(Name: &str) -> &str {
	match Name.rfind('.') {
		Some(I) if I > 0 && I + 1 < Name.len() => &Name[I + 1..],
		_ => "",
	}
}

pub fn stem_of(Name: &str) -> &str {
	match Name.rfind('.') {
		Some(I) if I > 0 && I + 1 < Name.len() => &Name[..I],
		_ => Name,
	}
}

pub fn clean_ext(Raw: &str) -> String {
	fold_case(Raw.trim().trim_start_matches('*').trim_start_matches('.'))
}

pub fn parse_ext_list(Text: &str) -> Vec<String> {
	Text.split(|C: char| C == ',' || C == ';' || C.is_whitespace()).map(clean_ext).filter(|E| !E.is_empty()).collect()
}

impl Condition {
	pub fn is_empty(&self) -> bool {
		match self {
			Condition::Name { text: Text, .. } => Text.trim().is_empty(),
			Condition::Extension { list: List } => List.iter().all(|E| clean_ext(E).is_empty()),
			Condition::Kind { kinds: Kinds } => Kinds.is_empty(),
			Condition::Size { .. } | Condition::Age { .. } => false,
		}
	}

	pub fn matches(&self, F: &FileFact, NowMs: i64) -> bool {

		if self.is_empty() {
			return false;
		}
		match self {
			Condition::Name { op: Op, text: Text } => {
				let Text = Text.trim();
				match Op {
					NameOp::Contains => contains_ignore_case(&F.name, Text),
					NameOp::StartsWith => fold_case(&F.name).starts_with(&fold_case(Text)),
					NameOp::EndsWith => fold_case(&F.name).ends_with(&fold_case(Text)),
					NameOp::Wildcard => matches_patterns(Text, &F.name),
				}
			}
			Condition::Extension { list: List } => {
				let Ext = fold_case(ext_of(&F.name));
				!Ext.is_empty() && List.iter().any(|E| clean_ext(E) == Ext)
			}
			Condition::Kind { kinds: Kinds } => Kinds.contains(&F.kind),
			Condition::Size { cmp: Cmp, bytes: Bytes } => match Cmp {
				Cmp::Greater => F.size > *Bytes,
				Cmp::Less => F.size < *Bytes,
			},
			Condition::Age { field: Field, cmp: Cmp, days: Days } => {
				let t = match Field {
					TimeField::Modified => F.modified_ms,
					TimeField::Created => F.created_ms,
				};
				if t == 0 {
					return false;
				}
				let Age = NowMs - t;
				let Limit = *Days as i64 * DAY_MS;
				match Cmp {
					Cmp::Greater => Age > Limit,
					Cmp::Less => Age < Limit,
				}
			}
		}

	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleProblem {
	NoName,
	FolderNotAbsolute,
	EmptyCondition(usize),
	NoDestination,
	UnknownVariable(String),
	BadTemplate,
	RenameNeedsName,
	RecycleNeedsCondition,
}

impl RuleProblem {
	pub fn text(&self) -> &'static str {
		match self {
			RuleProblem::NoName => T!("Kurala bir ad verin"),
			RuleProblem::FolderNotAbsolute => T!("İzlenecek klasörü seçin"),
			RuleProblem::EmptyCondition(_) => T!("Boş bir koşul var: değerini yazın ya da koşulu kaldırın"),
			RuleProblem::NoDestination => T!("Hedefi belirtin"),
			RuleProblem::UnknownVariable(_) => T!("Bilinmeyen değişken"),
			RuleProblem::BadTemplate => T!("Hedef şablonu geçersiz: yasak karakter ya da \"..\" var"),
			RuleProblem::RenameNeedsName => T!("Yeni ad şablonu bir dosya adı olmalı: klasör ayracı içeremez"),
			RuleProblem::RecycleNeedsCondition => T!("Geri Dönüşüm Kutusu'na göndermek için en az bir koşul ekleyin"),
		}
	}
}

pub fn clean_value(S: &str) -> String {
	S.chars().map(|C| if matches!(C, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (C as u32) < 32 { '_' } else { C }).collect()
}

pub fn trim_name(S: &str) -> &str {
	S.trim_end_matches(['.', ' '])
}

pub fn check_template(Template: &str, path: bool) -> Result<(), RuleProblem> {

	let mut Unknown: Option<String> = None;
	let Out = rename::expand_template(Template, |Tok| {
		if TEMPLATE_VARS.contains(&Tok) {
			Some("x".to_string())
		} else {
			Unknown.get_or_insert_with(|| Tok.to_string());
			None
		}
	});
	if let Some(U) = Unknown {
		return Err(RuleProblem::UnknownVariable(U));
	}
	if Out.contains('{') || Out.contains('}') || Out.trim().is_empty() {
		return Err(RuleProblem::BadTemplate);
	}
	if !path {
		if Out.contains(['\\', '/']) {
			return Err(RuleProblem::RenameNeedsName);
		}
		return rename::validate(trim_name(&Out)).map_err(|_| RuleProblem::BadTemplate);
	}
	for C in Path::new(&Out).components() {
		match C {
			Component::ParentDir => return Err(RuleProblem::BadTemplate),
			Component::Normal(n) => {
				let n = n.to_string_lossy();
				if rename::validate(trim_name(&n)).is_err() {
					return Err(RuleProblem::BadTemplate);
				}
			}
			_ => {}
		}
	}
	Ok(())

}

impl Rule {
	pub fn matches(&self, F: &FileFact, NowMs: i64) -> bool {

		if self.conditions.is_empty() {
			return true;
		}
		match self.join {
			Join::All => self.conditions.iter().all(|C| C.matches(F, NowMs)),
			Join::Any => self.conditions.iter().any(|C| C.matches(F, NowMs)),
		}

	}

	pub fn needs_manual_run(&self) -> bool {
		self.conditions.iter().any(|C| matches!(C, Condition::Age { cmp: Cmp::Greater, .. }))
	}

	pub fn validate(&self) -> Result<(), RuleProblem> {

		if self.name.trim().is_empty() {
			return Err(RuleProblem::NoName);
		}
		if !self.folder.is_absolute() {
			return Err(RuleProblem::FolderNotAbsolute);
		}
		if let Some(I) = self.conditions.iter().position(Condition::is_empty) {
			return Err(RuleProblem::EmptyCondition(I));
		}
		match &self.action {
			Action::MoveTo { folder: Folder } => {
				if Folder.as_os_str().is_empty() {
					return Err(RuleProblem::NoDestination);
				}
				if Folder.components().any(|C| matches!(C, Component::ParentDir)) {
					return Err(RuleProblem::BadTemplate);
				}
			}
			Action::MoveToTemplate { template: Template } => {
				if Template.trim().is_empty() {
					return Err(RuleProblem::NoDestination);
				}
				check_template(Template, true)?;
			}
			Action::Rename { template: Template } => {
				if Template.trim().is_empty() {
					return Err(RuleProblem::NoDestination);
				}
				check_template(Template, false)?;
			}
			Action::Recycle => {
				if self.conditions.is_empty() {
					return Err(RuleProblem::RecycleNeedsCondition);
				}
			}
		}
		Ok(())

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn fact(Name: &str) -> FileFact {
		FileFact::new(PathBuf::from(r"C:\Downloads").join(Name), 1000, 0, 0, FileKind::Other)
	}
	fn name(Op: NameOp, Text: &str) -> Condition {
		Condition::Name { op: Op, text: Text.into() }
	}

	#[test]
	fn age_rules_that_look_back_do_not_run_by_themselves() {

		let Age = |Cmp| Condition::Age { field: TimeField::Modified, cmp: Cmp, days: 30 };
		let mut R = Rule { conditions: vec![Age(Cmp::Greater)], ..Rule::default() };
		assert!(R.needs_manual_run());
		R.conditions = vec![Age(Cmp::Less)];
		assert!(!R.needs_manual_run(), "files that are new are what a watcher sees");
		R.conditions = vec![name(NameOp::Contains, "x"), Age(Cmp::Greater)];
		assert!(R.needs_manual_run());
		R.conditions = vec![];
		assert!(!R.needs_manual_run());

	}

	#[test]
	fn extension_helpers() {

		assert_eq!(ext_of("a.JPG"), "JPG");
		assert_eq!(ext_of(".gitignore"), "");
		assert_eq!(ext_of("trailing."), "");
		assert_eq!(ext_of("a.tar.gz"), "gz");
		assert_eq!(stem_of("a.tar.gz"), "a.tar");
		assert_eq!(stem_of(".gitignore"), ".gitignore");
		assert_eq!(parse_ext_list("JPG, .png;*.gif  webp"), ["jpg", "png", "gif", "webp"]);

	}

	#[test]
	fn name_conditions_are_case_blind_with_turkish_letters() {

		assert!(name(NameOp::Contains, "istanbul").matches(&fact("İSTANBUL gezi.txt"), 0));
		assert!(name(NameOp::Contains, "ILIK").matches(&fact("ılık hava.txt"), 0));
		assert!(name(NameOp::Contains, "ılık").matches(&fact("ILIK.txt"), 0));
		assert!(name(NameOp::StartsWith, "ımg").matches(&fact("IMG_001.jpg"), 0));
		assert!(name(NameOp::StartsWith, "IMG").matches(&fact("img_001.jpg"), 0));
		assert!(!name(NameOp::StartsWith, "001").matches(&fact("img_001.jpg"), 0));
		assert!(name(NameOp::EndsWith, ".JPG").matches(&fact("a.jpg"), 0));
		assert!(name(NameOp::EndsWith, "şeker.txt").matches(&fact("TATLI ŞEKER.TXT"), 0));
		assert!(!name(NameOp::Contains, "seker").matches(&fact("ŞEKER.txt"), 0));
		assert!(name(NameOp::Wildcard, "rapor-??.pdf").matches(&fact("RAPOR-01.pdf"), 0));
		assert!(name(NameOp::Wildcard, "*.bak;*.old").matches(&fact("x.OLD"), 0));
		assert!(!name(NameOp::Wildcard, "*.bak").matches(&fact("x.baks"), 0));

	}

	#[test]
	fn empty_conditions_never_match() {

		assert!(!name(NameOp::Contains, "  ").matches(&fact("a"), 0));
		assert!(!Condition::Extension { list: vec![] }.matches(&fact("a.txt"), 0));
		assert!(!Condition::Extension { list: vec!["".into(), " . ".into()] }.matches(&fact("a.txt"), 0));
		assert!(!Condition::Kind { kinds: vec![] }.matches(&fact("a"), 0));

	}

	#[test]
	fn extension_condition() {

		let C = Condition::Extension { list: vec!["jpg".into(), ".PNG".into()] };
		assert!(C.matches(&fact("a.JPG"), 0));
		assert!(C.matches(&fact("a.png"), 0));
		assert!(!C.matches(&fact("a.gif"), 0));
		assert!(!C.matches(&fact("jpg"), 0));
		assert!(!C.matches(&fact(".jpg"), 0));

	}

	#[test]
	fn size_and_age() {

		let mut F = fact("a.bin");
		F.size = 5_000_000;
		F.modified_ms = 1_000_000_000_000;
		F.created_ms = 1_000_000_000_000 + 20 * DAY_MS;
		let Now = 1_000_000_000_000 + 40 * DAY_MS;
		assert!(Condition::Size { cmp: Cmp::Greater, bytes: 4_000_000 }.matches(&F, Now));
		assert!(!Condition::Size { cmp: Cmp::Greater, bytes: 5_000_000 }.matches(&F, Now));
		assert!(Condition::Size { cmp: Cmp::Less, bytes: 5_000_001 }.matches(&F, Now));
		assert!(Condition::Age { field: TimeField::Modified, cmp: Cmp::Greater, days: 30 }.matches(&F, Now));
		assert!(!Condition::Age { field: TimeField::Modified, cmp: Cmp::Less, days: 30 }.matches(&F, Now));
		assert!(Condition::Age { field: TimeField::Created, cmp: Cmp::Less, days: 30 }.matches(&F, Now));
		assert!(!Condition::Age { field: TimeField::Created, cmp: Cmp::Greater, days: 30 }.matches(&F, Now));
		assert!(!Condition::Age { field: TimeField::Modified, cmp: Cmp::Greater, days: 40 }.matches(&F, Now));
		assert!(!Condition::Age { field: TimeField::Modified, cmp: Cmp::Less, days: 40 }.matches(&F, Now));
		F.modified_ms = 0;
		assert!(!Condition::Age { field: TimeField::Modified, cmp: Cmp::Greater, days: 1 }.matches(&F, Now));
		assert!(!Condition::Age { field: TimeField::Modified, cmp: Cmp::Less, days: 1 }.matches(&F, Now));
		F.modified_ms = -143_467_200_000;
		assert!(Condition::Age { field: TimeField::Modified, cmp: Cmp::Greater, days: 30 }.matches(&F, Now));
		assert!(!Condition::Age { field: TimeField::Modified, cmp: Cmp::Less, days: 30 }.matches(&F, Now));

	}

	#[test]
	fn all_and_any() {

		let mut R = Rule {
			conditions: vec![name(NameOp::Contains, "rapor"), Condition::Extension { list: vec!["pdf".into()] }],
			..Rule::default()
		};
		assert!(R.matches(&fact("rapor.pdf"), 0));
		assert!(!R.matches(&fact("rapor.docx"), 0));
		R.join = Join::Any;
		assert!(R.matches(&fact("rapor.docx"), 0));
		assert!(R.matches(&fact("x.pdf"), 0));
		assert!(!R.matches(&fact("x.txt"), 0));
		R.conditions.clear();
		assert!(R.matches(&fact("x.txt"), 0));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn templates_are_checked() {

		assert!(check_template(r"C:\Users\ali\Pictures\{year}\{month}", true).is_ok());
		assert!(check_template(r"Sıralı\{kind}", true).is_ok());
		assert_eq!(check_template(r"C:\x\{yıl}", true), Err(RuleProblem::UnknownVariable("yıl".into())));
		assert_eq!(check_template(r"C:\x\..\y", true), Err(RuleProblem::BadTemplate));
		assert_eq!(check_template(r"C:\x\a|b", true), Err(RuleProblem::BadTemplate));
		assert_eq!(check_template(r"C:\x\{year", true), Err(RuleProblem::BadTemplate));
		assert_eq!(check_template(r"C:\x\con", true), Err(RuleProblem::BadTemplate));
		assert_eq!(check_template("{year}-{name}.{ext}", false), Ok(()));
		assert_eq!(check_template(r"a\{name}", false), Err(RuleProblem::RenameNeedsName));
		assert_eq!(check_template("a/{name}", false), Err(RuleProblem::RenameNeedsName));
		assert_eq!(check_template("", false), Err(RuleProblem::BadTemplate));
		assert_eq!(check_template("   ", false), Err(RuleProblem::BadTemplate));
		assert_eq!(check_template("nul", false), Err(RuleProblem::BadTemplate));
		assert_eq!(check_template("{name}.{ext}", false), Ok(()));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn rules_are_validated() {

		let IsOk = Rule {
			name: "Resimler".into(),
			folder: PathBuf::from(r"C:\Users\ali\Downloads"),
			conditions: vec![Condition::Extension { list: vec!["jpg".into()] }],
			action: Action::MoveTo { folder: PathBuf::from(r"C:\Users\ali\Pictures") },
			..Rule::default()
		};
		assert_eq!(IsOk.validate(), Ok(()));
		let mut R = IsOk.clone();
		R.name = "  ".into();
		assert_eq!(R.validate(), Err(RuleProblem::NoName));
		let mut R = IsOk.clone();
		R.folder = PathBuf::from("Downloads");
		assert_eq!(R.validate(), Err(RuleProblem::FolderNotAbsolute));
		let mut R = IsOk.clone();
		R.conditions.push(Condition::Kind { kinds: vec![] });
		assert_eq!(R.validate(), Err(RuleProblem::EmptyCondition(1)));
		let mut R = IsOk.clone();
		R.action = Action::Recycle;
		R.conditions.clear();
		assert_eq!(R.validate(), Err(RuleProblem::RecycleNeedsCondition));
		let mut R = IsOk.clone();
		R.action = Action::MoveTo { folder: PathBuf::new() };
		assert_eq!(R.validate(), Err(RuleProblem::NoDestination));
		let mut R = IsOk;
		R.action = Action::Rename { template: "{foo}".into() };
		assert_eq!(R.validate(), Err(RuleProblem::UnknownVariable("foo".into())));

	}
}

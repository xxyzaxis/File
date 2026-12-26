use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use chrono::{Datelike, FixedOffset, Local};

use super::rule::{Action, FileFact, FileKind, Rule, RuleProblem, clean_value, ext_of, stem_of, trim_name};
use super::safety::{ProtectedPaths, Refusal, is_inside, is_partial_download, norm};
use crate::rename;

pub const MAX_PATH_UNITS: usize = 32_767 - 8 - 1;
pub const MAX_NAME_UNITS: usize = 255;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dest {
	Move(PathBuf),
	Recycle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
	pub source: PathBuf,
	pub dest: Dest,
	pub rule_id: u32,
	pub rule_name: String,
	pub root: PathBuf,
	pub subfolders: bool,
	pub size: u64,
	pub modified_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
	InvalidName,
	PathTooLong,
	NoDate,
	TooManyClashes,
	ProtectedDest,
}

impl SkipReason {
	pub fn text(self) -> &'static str {
		match self {
			SkipReason::InvalidName => T!("Şablonun ürettiği ad geçerli bir Windows adı değil"),
			SkipReason::PathTooLong => T!("Yeni yol çok uzun"),
			SkipReason::NoDate => T!("Dosyanın tarihi bilinmiyor"),
			SkipReason::TooManyClashes => T!("Aynı adlı çok fazla dosya var"),
			SkipReason::ProtectedDest => T!("Hedef klasör korunuyor (Windows, Program Files, AppData ya da uygulamanın klasörü)"),
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
	pub source: PathBuf,
	pub rule_id: u32,
	pub rule_name: String,
	pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unusable {
	Problem(RuleProblem),
	Refused(Refusal),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
	pub steps: Vec<Step>,
	pub skipped: Vec<Skipped>,
	pub loops: Vec<(u32, String)>,
	pub unusable: Vec<(u32, String, Unusable)>,
	pub in_place: usize,
	pub ignored: usize,
}

pub struct PlanContext<'a> {
	pub now_ms: i64,
	pub offset_secs: Option<i32>,
	pub classify: fn(&str) -> FileKind,
	pub kind_labels: [String; 7],
	pub exists: &'a dyn Fn(&Path) -> bool,
	pub protected: &'a ProtectedPaths,
}

impl<'a> PlanContext<'a> {
	pub fn new(NowMs: i64, Classify: fn(&str) -> FileKind, Exists: &'a dyn Fn(&Path) -> bool, Protected: &'a ProtectedPaths) -> Self {
		Self { now_ms: NowMs, offset_secs: None, classify: Classify, kind_labels: FileKind::ALL.map(|K| K.english_label().to_string()), exists: Exists, protected: Protected }
	}
}

fn units(S: &str) -> usize {
	S.encode_utf16().count()
}

fn truncate_units(S: &str, Budget: usize) -> &str {

	let mut Used = 0;
	for (I, C) in S.char_indices() {
		Used += C.len_utf16();
		if Used > Budget {
			return &S[..I];
		}
	}
	S

}

pub fn numbered_name(Name: &str, N: u32) -> String {

	let (Stem, Ext) = (stem_of(Name), ext_of(Name));
	let Suffix = format!(" ({N})");
	let ExtPart = if Ext.is_empty() { String::new() } else { format!(".{Ext}") };
	let Budget = MAX_NAME_UNITS.saturating_sub(units(&Suffix) + units(&ExtPart));
	let Stem = trim_name(truncate_units(Stem, Budget));
	format!("{Stem}{Suffix}{ExtPart}")

}

fn ymd(Ms: i64, Offset: Option<i32>) -> Option<(i32, u32, u32)> {

	let Utc = chrono::DateTime::from_timestamp_millis(Ms)?;
	let D = match Offset {
		Some(S) => Utc.with_timezone(&FixedOffset::east_opt(S)?).date_naive(),
		None => Utc.with_timezone(&Local).date_naive(),
	};
	Some((D.year(), D.month(), D.day()))

}

struct Vars<'a> {
	stem: &'a str,
	ext: &'a str,
	kind: &'a str,
	ymd: Option<(i32, u32, u32)>,
}

impl Vars<'_> {
	fn get(&self, Tok: &str) -> Option<String> {
		match Tok {
			"name" => Some(clean_value(self.stem)),
			"ext" => Some(clean_value(self.ext)),
			"kind" => Some(clean_value(self.kind)),
			"year" => self.ymd.map(|(Y, _, _)| format!("{Y:04}")),
			"month" => self.ymd.map(|(_, M, _)| format!("{M:02}")),
			"day" => self.ymd.map(|(_, _, D)| format!("{D:02}")),
			_ => None,
		}
	}
}

fn uses_date(Template: &str) -> bool {

	let mut Used = false;
	rename::expand_template(Template, |Tok| {
		Used |= matches!(Tok, "year" | "month" | "day");
		None
	});
	Used

}

fn vars_for<'a>(F: &'a FileFact, Ctx: &'a PlanContext, Template: &str) -> Result<Vars<'a>, SkipReason> {

	let t = if F.modified_ms != 0 { F.modified_ms } else { F.created_ms };
	let Date = if t != 0 { ymd(t, Ctx.offset_secs) } else { None };
	if Date.is_none() && uses_date(Template) {
		return Err(SkipReason::NoDate);
	}
	Ok(Vars { stem: stem_of(&F.name), ext: ext_of(&F.name), kind: &Ctx.kind_labels[F.kind.index()], ymd: Date })

}

fn absolute(Folder: &Path, Base: &Path) -> PathBuf {
	if Folder.is_absolute() { Folder.to_path_buf() } else { Base.join(Folder) }
}

fn expand_dir(Template: &str, rule: &Rule, F: &FileFact, Ctx: &PlanContext) -> Result<PathBuf, SkipReason> {

	let Vars = vars_for(F, Ctx, Template)?;
	let mut Out = PathBuf::new();
	for C in Path::new(Template).components() {
		match C {
			Component::Normal(N) => {
				let Seg = rename::expand_template(&N.to_string_lossy(), |t| Vars.get(t));
				let Seg = trim_name(&Seg);
				if rename::validate(Seg).is_err() {
					return Err(SkipReason::InvalidName);
				}
				Out.push(Seg);
			}
			Component::ParentDir => return Err(SkipReason::InvalidName),
			Other => Out.push(Other.as_os_str()),
		}
	}
	Ok(absolute(&Out, &rule.folder))

}

fn expand_name(Template: &str, F: &FileFact, Ctx: &PlanContext) -> Result<String, SkipReason> {

	let Vars = vars_for(F, Ctx, Template)?;
	let Name = rename::expand_template(Template, |t| Vars.get(t));
	let Name = trim_name(&Name);
	if rename::validate(Name).is_err() || units(Name) > MAX_NAME_UNITS {
		return Err(SkipReason::InvalidName);
	}
	Ok(Name.to_string())

}

fn wanted(rule: &Rule, F: &FileFact, Ctx: &PlanContext) -> Result<Dest, SkipReason> {
	match &rule.action {
		Action::Recycle => Ok(Dest::Recycle),
		Action::MoveTo { folder: Folder } => Ok(Dest::Move(absolute(Folder, &rule.folder).join(&F.name))),
		Action::MoveToTemplate { template: Template } => Ok(Dest::Move(expand_dir(Template, rule, F, Ctx)?.join(&F.name))),
		Action::Rename { template: Template } => Ok(Dest::Move(F.path.with_file_name(expand_name(Template, F, Ctx)?))),
	}
}

pub fn preview_dest(rule: &Rule, F: &FileFact, Ctx: &PlanContext) -> Result<Dest, SkipReason> {

	let D = wanted(rule, F, Ctx)?;
	if let Dest::Move(P) = &D
		&& units(&P.to_string_lossy()) > MAX_PATH_UNITS
	{
		return Err(SkipReason::PathTooLong);
	}
	Ok(D)

}

fn dest_root(rule: &Rule) -> Option<PathBuf> {
	match &rule.action {
		Action::MoveTo { folder: Folder } => Some(absolute(Folder, &rule.folder)),
		Action::MoveToTemplate { template: Template } => {
			let mut Out = PathBuf::new();
			for C in Path::new(Template).components() {
				if matches!(C, Component::Normal(n) if n.to_string_lossy().contains('{')) {
					break;
				}
				Out.push(C.as_os_str());
			}
			(!Out.as_os_str().is_empty()).then(|| absolute(&Out, &rule.folder))
		}
		Action::Rename { .. } | Action::Recycle => None,
	}
}

struct Usable {
	idx: usize,
	root: String,
}

struct Cand {
	fact: usize,
	rule: usize,
	dest: Result<Dest, SkipReason>,
}

fn covers(U: &Usable, rule: &Rule, Parent: &str) -> bool {
	Parent == U.root || (rule.subfolders && is_inside(Parent, &U.root))
}

pub fn plan(Rules: &[Rule], Facts: &[FileFact], Ctx: &PlanContext) -> Plan {

	let mut Out = Plan::default();

	let mut Usable: Vec<Usable> = Vec::new();
	for (Idx, R) in Rules.iter().enumerate() {
		if !R.enabled {
			continue;
		}
		if let Err(P) = R.validate() {
			Out.unusable.push((R.id, R.name.clone(), Unusable::Problem(P)));
		} else if let Some(Why) = Ctx.protected.refuse(&R.folder, R.subfolders) {
			Out.unusable.push((R.id, R.name.clone(), Unusable::Refused(Why)));
		} else {
			Usable.push(Usable { idx: Idx, root: norm(&R.folder) });
		}
	}

	let mut Cands: Vec<Cand> = Vec::new();
	for (Fi, F) in Facts.iter().enumerate() {
		if F.hidden || is_partial_download(&F.name) || Ctx.protected.is_app_file(&F.path) {
			Out.ignored += 1;
			continue;
		}
		let Parent = F.path.parent().map(norm).unwrap_or_default();
		let Some(U) = Usable.iter().find(|U| covers(U, &Rules[U.idx], &Parent) && Rules[U.idx].matches(F, Ctx.now_ms)) else { continue };
		let rule = &Rules[U.idx];
		if let (Some(Target), Some(Root)) = (&F.link_target, dest_root(rule))
			&& is_inside(&norm(Target), &norm(&Root))
		{
			Out.ignored += 1;
			continue;
		}
		Cands.push(Cand { fact: Fi, rule: U.idx, dest: wanted(rule, F, Ctx) });
	}

	let mut Looping: HashSet<usize> = HashSet::new();
	for C in &Cands {
		let (rule, F) = (&Rules[C.rule], &Facts[C.fact]);
		let Ok(Dest::Move(Dest)) = &C.dest else { continue };
		if norm(Dest) == norm(&F.path) {
			continue;
		}
		let Root = norm(&rule.folder);
		let DestDir = Dest.parent().map(norm).unwrap_or_default();
		if !is_inside(&DestDir, &Root) {
			continue;
		}
		let mut Result = F.clone();
		Result.path = Dest.clone();
		Result.name = Dest.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		Result.kind = (Ctx.classify)(&ext_of(&Result.name).to_lowercase());
		let Again = Usable.iter().filter(|X| X.root == Root).any(|X| {
			let Xr = &Rules[X.idx];
			(Xr.subfolders || DestDir == Root) && Xr.matches(&Result, Ctx.now_ms)
		});
		if Again {
			Looping.insert(C.rule);
		}
	}
	let mut LoopingSorted: Vec<usize> = Looping.iter().copied().collect();
	LoopingSorted.sort_unstable();
	for I in LoopingSorted {
		Out.loops.push((Rules[I].id, Rules[I].name.clone()));
	}

	let mut Taken: HashSet<String> = HashSet::new();
	for C in Cands {
		if Looping.contains(&C.rule) {
			continue;
		}
		let (rule, F) = (&Rules[C.rule], &Facts[C.fact]);
		let Step = |Dest: Dest| Step { source: F.path.clone(), dest: Dest, rule_id: rule.id, rule_name: rule.name.clone(), root: rule.folder.clone(), subfolders: rule.subfolders, size: F.size, modified_ms: F.modified_ms };
		let Skip = |Reason: SkipReason| Skipped { source: F.path.clone(), rule_id: rule.id, rule_name: rule.name.clone(), reason: Reason };
		let Dest = match C.dest {
			Ok(D) => D,
			Err(Reason) => {
				Out.skipped.push(Skip(Reason));
				continue;
			}
		};
		let Base = match Dest {
			Dest::Recycle => {
				Out.steps.push(Step(Dest::Recycle));
				continue;
			}
			Dest::Move(P) => P,
		};
		if norm(&Base) == norm(&F.path) {
			Out.in_place += 1;
			continue;
		}
		let Dir = Base.parent().map(Path::to_path_buf).unwrap_or_default();
		if Ctx.protected.refuse_dest(&Dir).is_some() {
			Out.skipped.push(Skip(SkipReason::ProtectedDest));
			continue;
		}
		let Name = Base.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		let mut Dest = Base;
		let mut N = 1u32;
		let IsOk = loop {
			if !Taken.contains(&norm(&Dest)) && !(Ctx.exists)(&Dest) {
				break true;
			}
			N += 1;
			if N > 9999u32 {
				break false;
			}
			Dest = Dir.join(numbered_name(&Name, N));
		};
		if !IsOk {
			Out.skipped.push(Skip(SkipReason::TooManyClashes));
			continue;
		}
		if units(&Dest.to_string_lossy()) > MAX_PATH_UNITS {
			Out.skipped.push(Skip(SkipReason::PathTooLong));
			continue;
		}
		Taken.insert(norm(&Dest));
		Out.steps.push(Step(Dest::Move(Dest)));
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::organize::rule::{Cmp, Condition, DAY_MS, Join, NameOp};

	const DL: &str = r"C:\Users\Ali\Downloads";
	const PICS: &str = r"C:\Users\Ali\Pictures";

	fn classify(Ext: &str) -> FileKind {
		match Ext {
			"jpg" | "jpeg" | "png" => FileKind::Image,
			"mp4" | "mkv" => FileKind::Video,
			"pdf" | "docx" | "txt" => FileKind::Document,
			"zip" => FileKind::Archive,
			_ => FileKind::Other,
		}
	}

	fn prot() -> ProtectedPaths {
		ProtectedPaths {
			windows: Some(PathBuf::from(r"C:\Windows")),
			program_files: vec![PathBuf::from(r"C:\Program Files")],
			user_profile: Some(PathBuf::from(r"C:\Users\Ali")),
			app_data: vec![PathBuf::from(r"C:\Users\Ali\AppData")],
			app_dirs: vec![PathBuf::from(r"C:\Users\Ali\AppData\Roaming\foldwick")],
			app_files: vec![PathBuf::from(r"C:\Users\Ali\Downloads\foldwick.exe")],
		}
	}

	fn file(Dir: &str, Name: &str) -> FileFact {

		let mut F = FileFact::new(PathBuf::from(Dir).join(Name), 1000, 1_709_854_200_000i64, 1_709_854_200_000i64, classify(&ext_of(Name).to_lowercase()));
		F.link_target = None;
		F

	}

	fn rule(Id: u32, Name: &str, Conditions: Vec<Condition>, action: Action) -> Rule {
		Rule { id: Id, name: Name.into(), folder: PathBuf::from(DL), conditions: Conditions, action, ..Rule::default() }
	}

	fn ext(List: &[&str]) -> Condition {
		Condition::Extension { list: List.iter().map(|S| S.to_string()).collect() }
	}

	fn run_with(Rules: &[Rule], Facts: &[FileFact], Existing: &[&str], Offset: Option<i32>) -> Plan {

		let Existing: HashSet<String> = Existing.iter().map(|P| norm(Path::new(P))).collect();
		let Exists = move |P: &Path| Existing.contains(&norm(P));
		let Protected = prot();
		let mut Ctx = PlanContext::new(1_709_854_200_000i64 + 40 * DAY_MS, classify, &Exists, &Protected);
		Ctx.offset_secs = Offset.or(Some(0));
		plan(Rules, Facts, &Ctx)

	}

	fn run(Rules: &[Rule], Facts: &[FileFact], Existing: &[&str]) -> Plan {
		run_with(Rules, Facts, Existing, None)
	}

	fn moved(P: &Plan) -> Vec<(String, String)> {
		P.steps
			.iter()
			.map(|S| {
				(
					S.source.to_string_lossy().into_owned(),
					match &S.dest {
						Dest::Move(D) => D.to_string_lossy().into_owned(),
						Dest::Recycle => "<bin>".into(),
					},
				)
			})
			.collect()
	}

	fn to_pics() -> Action {
		Action::MoveTo { folder: PathBuf::from(PICS) }
	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn first_matching_enabled_rule_wins() {

		let mut Off = rule(1, "kapalı", vec![ext(&["jpg"])], Action::MoveTo { folder: PathBuf::from(r"D:\x") });
		Off.enabled = false;
		let Rules = [
			Off,
			rule(2, "resimler", vec![ext(&["jpg", "png"])], to_pics()),
			rule(3, "hepsi", vec![], Action::MoveTo { folder: PathBuf::from(r"D:\Hepsi") }),
		];
		let P = run(&Rules, &[file(DL, "a.JPG"), file(DL, "b.txt")], &[]);
		assert_eq!(
			moved(&P),
			[(format!(r"{DL}\a.JPG"), format!(r"{PICS}\a.JPG")), (format!(r"{DL}\b.txt"), r"D:\Hepsi\b.txt".to_string())]
		);
		assert_eq!(P.steps[0].rule_id, 2);
		assert_eq!(P.steps[1].rule_name, "hepsi");

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_relative_destination_is_taken_from_the_watched_folder() {

		let R = rule(1, "r", vec![ext(&["pdf"])], Action::MoveTo { folder: PathBuf::from("Belgeler") });
		let P = run(&[R], &[file(DL, "a.pdf")], &[]);
		assert_eq!(moved(&P), [(format!(r"{DL}\a.pdf"), format!(r"{DL}\Belgeler\a.pdf"))]);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn templates_use_the_modified_date_in_the_chosen_time_zone() {

		let R = rule(1, "r", vec![ext(&["jpg"])], Action::MoveToTemplate { template: format!(r"{PICS}\{{year}}\{{month}}\{{day}}") });
		let P = run_with(std::slice::from_ref(&R), &[file(DL, "a.jpg")], &[], Some(0));
		assert_eq!(moved(&P), [(format!(r"{DL}\a.jpg"), format!(r"{PICS}\2024\03\07\a.jpg"))]);
		let P = run_with(&[R], &[file(DL, "a.jpg")], &[], Some(3 * 3600));
		assert_eq!(moved(&P), [(format!(r"{DL}\a.jpg"), format!(r"{PICS}\2024\03\08\a.jpg"))]);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn template_kind_name_and_ext() {

		let mut R = rule(1, "r", vec![], Action::MoveToTemplate { template: r"D:\Arşiv\{kind}\{ext}\{name}".into() });
		R.conditions = vec![ext(&["jpg", "pdf"])];
		let P = run(&[R], &[file(DL, "tatil.jpg"), file(DL, "rapor.pdf")], &[]);
		assert_eq!(moved(&P), [(format!(r"{DL}\tatil.jpg"), r"D:\Arşiv\Images\jpg\tatil\tatil.jpg".to_string()), (format!(r"{DL}\rapor.pdf"), r"D:\Arşiv\Documents\pdf\rapor\rapor.pdf".to_string())]);
		let Existing: HashSet<String> = HashSet::new();
		let Exists = move |P: &Path| Existing.contains(&norm(P));
		let Protected = prot();
		let mut Ctx = PlanContext::new(0, classify, &Exists, &Protected);
		Ctx.offset_secs = Some(0);
		Ctx.kind_labels[FileKind::Image.index()] = "Resimler".into();
		let R = rule(1, "r", vec![], Action::MoveToTemplate { template: r"D:\{kind}".into() });
		let P = plan(&[R], &[file(DL, "a.jpg")], &Ctx);
		assert_eq!(moved(&P), [(format!(r"{DL}\a.jpg"), r"D:\Resimler\a.jpg".to_string())]);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn rename_by_template() {

		let Starts = |S: &str| Condition::Name { op: NameOp::StartsWith, text: S.into() };
		let R = rule(1, "r", vec![Starts("tatil")], Action::Rename { template: "{year}-{month}-{day} {name}.{ext}".into() });
		let P = run(&[R], &[file(DL, "tatil.JPG")], &[]);
		assert_eq!(moved(&P), [(format!(r"{DL}\tatil.JPG"), format!(r"{DL}\2024-03-07 tatil.JPG"))]);
		let mut R = rule(1, "r", vec![Starts("a")], Action::Rename { template: "{year}-{name}.{ext}".into() });
		R.subfolders = true;
		let Sub = format!(r"{DL}\tatil");
		let P = run(&[R], &[file(&Sub, "a.jpg")], &[]);
		assert_eq!(moved(&P), [(format!(r"{Sub}\a.jpg"), format!(r"{Sub}\2024-a.jpg"))]);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn recycle_is_a_step_without_a_name() {

		let R = rule(1, "eski", vec![Condition::Age { field: crate::organize::rule::TimeField::Modified, cmp: Cmp::Greater, days: 30 }], Action::Recycle);
		let P = run(&[R], &[file(DL, "a.tmpl")], &[]);
		assert_eq!(P.steps.len(), 1);
		assert_eq!(P.steps[0].dest, Dest::Recycle);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn names_are_made_unique_against_the_disk_and_the_plan() {

		let R = rule(1, "r", vec![ext(&["jpg"])], to_pics());
		let Facts = [file(DL, "a.jpg"), file(&format!(r"{DL}\eski"), "a.jpg"), file(DL, "b.jpg"), file(&format!(r"{DL}\eski"), "b.jpg"), file(DL, "c.jpg")];
		let mut R = R;
		R.subfolders = true;
		let Existing = [format!(r"{PICS}\a.jpg"), format!(r"{PICS}\a (2).jpg"), format!(r"{PICS}\c (2).jpg")];
		let Existing: Vec<&str> = Existing.iter().map(String::as_str).collect();
		let P = run(&[R], &Facts, &Existing);
		let Dest: Vec<String> = moved(&P).into_iter().map(|(_, D)| D).collect();
		assert_eq!(
			Dest,
			[
				format!(r"{PICS}\a (3).jpg"),
				format!(r"{PICS}\a (4).jpg"),
				format!(r"{PICS}\b.jpg"),
				format!(r"{PICS}\b (2).jpg"),
				format!(r"{PICS}\c.jpg"),
			]
		);

	}

	#[test]
	fn extensionless_and_dotted_names_are_numbered_sensibly() {

		assert_eq!(numbered_name("foto.jpg", 2), "foto (2).jpg");
		assert_eq!(numbered_name("LICENSE", 3), "LICENSE (3)");
		assert_eq!(numbered_name("a.tar.gz", 2), "a.tar (2).gz");
		assert_eq!(numbered_name(".gitignore", 2), ".gitignore (2)");
		assert_eq!(numbered_name("İlk Ödev.docx", 12), "İlk Ödev (12).docx");

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn turkish_letters_clash_like_the_file_system_does() {

		let R = rule(1, "r", vec![], Action::MoveTo { folder: PathBuf::from(r"D:\Hedef") });
		let Facts = [file(DL, "ILIK.txt"), file(DL, "ılık.TXT")];
		let P = run(&[R], &Facts, &[r"D:\Hedef\ilik.txt"]);
		let Dest: Vec<String> = moved(&P).into_iter().map(|(_, D)| D).collect();
		assert_eq!(Dest, [r"D:\Hedef\ILIK (2).txt".to_string(), r"D:\Hedef\ılık (3).TXT".to_string()]);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_file_already_in_place_makes_no_step() {

		let R = rule(1, "r", vec![ext(&["jpg"])], Action::MoveTo { folder: PathBuf::from(r"C:\Users\Ali\Downloads") });
		let P = run(&[R], &[file(DL, "a.jpg")], &[&format!(r"{DL}\a.jpg")]);
		assert!(P.steps.is_empty() && P.skipped.is_empty());
		assert_eq!(P.in_place, 1);
		let R = rule(1, "r", vec![ext(&["jpg"])], Action::MoveTo { folder: PathBuf::from("c:/users/ali/DOWNLOADS/") });
		let P = run(&[R], &[file(DL, "a.jpg")], &[&format!(r"{DL}\a.jpg")]);
		assert!(P.steps.is_empty());
		assert_eq!(P.in_place, 1);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn files_outside_the_folder_and_in_subfolders() {

		let R = rule(1, "r", vec![], to_pics());
		let Facts = [file(DL, "a.jpg"), file(&format!(r"{DL}\alt"), "b.jpg"), file(r"C:\Users\Ali\Documents", "c.jpg"), file(r"C:\Users\Ali\Downloads2", "d.jpg")];
		let P = run(std::slice::from_ref(&R), &Facts, &[]);
		assert_eq!(moved(&P).len(), 1, "{:?}", moved(&P));
		let mut Sub = R;
		Sub.subfolders = true;
		let P = run(&[Sub], &Facts, &[]);
		assert_eq!(moved(&P).len(), 2);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn hidden_partial_and_app_files_are_never_touched() {

		let R = rule(1, "hepsi", vec![], to_pics());
		let mut Hidden = file(DL, "desktop.ini");
		Hidden.hidden = true;
		let Facts = [Hidden, file(DL, "film.mp4.crdownload"), file(DL, "x.PART"), file(DL, "~$rapor.docx"), file(DL, "iyi.txt")];
		let P = run(&[R], &Facts, &[]);
		assert_eq!(moved(&P), [(format!(r"{DL}\iyi.txt"), format!(r"{PICS}\iyi.txt"))]);
		assert_eq!(P.ignored, 4);
		let mut R = rule(1, "hepsi", vec![], to_pics());
		R.folder = PathBuf::from(r"C:\Users\Ali\AppData\Roaming\foldwick");
		let P = run(&[R], &[file(r"C:\Users\Ali\AppData\Roaming\foldwick", "settings.toml")], &[]);
		assert!(P.steps.is_empty());
		assert!(matches!(P.unusable[0].2, Unusable::Refused(Refusal::AppData)));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn shortcuts_to_the_destination_stay() {

		let R = rule(1, "r", vec![], to_pics());
		let mut Link = file(DL, "Resimler.lnk");
		Link.link_target = Some(PathBuf::from(r"C:\Users\Ali\Pictures"));
		let mut Inner = file(DL, "Yıl.lnk");
		Inner.link_target = Some(PathBuf::from(r"c:\users\ali\pictures\2024"));
		let mut Other = file(DL, "Baska.lnk");
		Other.link_target = Some(PathBuf::from(r"C:\Users\Ali\Music"));
		let P = run(&[R], &[Link, Inner, Other], &[]);
		assert_eq!(moved(&P), [(format!(r"{DL}\Baska.lnk"), format!(r"{PICS}\Baska.lnk"))]);
		assert_eq!(P.ignored, 2);
		let R = rule(1, "r", vec![], Action::MoveToTemplate { template: format!(r"{PICS}\{{year}}") });
		let mut Link = file(DL, "Resimler.lnk");
		Link.link_target = Some(PathBuf::from(PICS));
		let P = run(&[R], &[Link], &[]);
		assert!(P.steps.is_empty());

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_rename_that_matches_its_own_rule_loops() {

		let R = rule(1, "önek", vec![Condition::Name { op: NameOp::Contains, text: "img".into() }], Action::Rename { template: "Foto_{name}.{ext}".into() });
		let P = run(&[R], &[file(DL, "IMG_1.jpg")], &[]);
		assert!(P.steps.is_empty());
		assert_eq!(P.loops, [(1, "önek".to_string())]);
		let R = rule(1, "önek", vec![Condition::Name { op: NameOp::StartsWith, text: "img".into() }], Action::Rename { template: "Foto_{name}.{ext}".into() });
		let P = run(&[R], &[file(DL, "IMG_1.jpg")], &[]);
		assert_eq!(P.steps.len(), 1);
		assert!(P.loops.is_empty());

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_destination_inside_the_folder_loops_only_when_it_would_be_seen_again() {

		let Inside = Action::MoveTo { folder: PathBuf::from("Resimler") };
		let R = rule(1, "r", vec![ext(&["jpg"])], Inside.clone());
		let P = run(&[R], &[file(DL, "a.jpg")], &[]);
		assert_eq!(P.steps.len(), 1);
		assert!(P.loops.is_empty());
		let mut R = rule(1, "r", vec![ext(&["jpg"])], Inside.clone());
		R.subfolders = true;
		let P = run(&[R], &[file(DL, "a.jpg"), file(DL, "b.jpg")], &[]);
		assert!(P.steps.is_empty());
		assert_eq!(P.loops.len(), 1);
		let mut R = rule(1, "r", vec![Condition::Name { op: NameOp::StartsWith, text: "a".into() }], Action::Rename { template: "b_{name}.{ext}".into() });
		R.subfolders = true;
		let mut Other = rule(2, "başka", vec![ext(&["zip"])], Action::Recycle);
		Other.subfolders = true;
		let P = run(&[R.clone(), Other], &[file(DL, "a.jpg")], &[]);
		assert_eq!(moved(&P), [(format!(r"{DL}\a.jpg"), format!(r"{DL}\b_a.jpg"))]);
		let mut Other = rule(2, "başka", vec![ext(&["jpg"])], Action::MoveTo { folder: PathBuf::from(r"D:\x") });
		Other.subfolders = true;
		let P = run(&[R, Other], &[file(DL, "a.jpg")], &[]);
		assert_eq!(P.loops, [(1, "r".to_string())]);
		assert!(P.steps.is_empty());
		let mut R = rule(1, "r", vec![ext(&["jpg"])], to_pics());
		R.subfolders = true;
		let P = run(&[R], &[file(DL, "a.jpg")], &[]);
		assert_eq!(P.steps.len(), 1);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_rule_in_another_folder_does_not_count_for_the_loop_check() {

		let R = rule(1, "r", vec![ext(&["jpg"])], to_pics());
		let mut Other = rule(2, "resim klasörü", vec![ext(&["jpg"])], Action::MoveTo { folder: PathBuf::from(r"D:\x") });
		Other.folder = PathBuf::from(PICS);
		Other.subfolders = true;
		let P = run(&[R, Other], &[file(DL, "a.jpg")], &[]);
		assert_eq!(P.steps.len(), 1);
		assert!(P.loops.is_empty());

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn very_long_names_keep_their_extension_when_numbered() {

		let Long = "ğ".repeat(250);
		let Name = format!("{Long}.jpg");
		let N2 = numbered_name(&Name, 2);
		assert!(N2.encode_utf16().count() <= MAX_NAME_UNITS, "{}", N2.encode_utf16().count());
		assert!(N2.ends_with(" (2).jpg"));
		assert!(N2.starts_with("ğğğ"));
		let Name = format!("{}.jpg", "ğ".repeat(240));
		let R = rule(1, "r", vec![], Action::MoveTo { folder: PathBuf::from(r"D:\H") });
		let DestExisting = format!(r"D:\H\{Name}");
		let P = run(&[R], &[file(DL, &Name)], &[&DestExisting]);
		let Dest::Move(D) = &P.steps[0].dest else { panic!() };
		let N = D.file_name().unwrap().to_string_lossy().into_owned();
		assert!(N.encode_utf16().count() <= MAX_NAME_UNITS && N.ends_with(" (2).jpg"), "{N}");
		let Emoji = format!("{}.txt", "😀".repeat(130));
		let N3 = numbered_name(&Emoji, 2);
		assert!(N3.encode_utf16().count() <= MAX_NAME_UNITS);
		assert!(N3.ends_with(" (2).txt"));

	}

	#[test]
	fn a_path_past_the_extended_limit_is_skipped_not_made() {

		let Root = if cfg!(windows) { r"C:\Users\Ali\Downloads" } else { "/data/Downloads" };
		let Deep = format!("{Root}/{}", "klasör/".repeat(5_000));
		assert!(units(&Deep) > MAX_PATH_UNITS, "the test path is past the limit");
		let R = Rule { folder: PathBuf::from(Root), ..rule(1, "r", vec![], Action::MoveTo { folder: PathBuf::from(Deep) }) };
		let P = run(&[R], &[file(Root, "a.jpg")], &[]);
		assert!(P.steps.is_empty());
		assert_eq!(P.skipped.len(), 1);
		assert_eq!(P.skipped[0].reason, SkipReason::PathTooLong);
		let OkDir = format!("{Root}/{}", "a".repeat(200));
		let R = Rule { folder: PathBuf::from(Root), ..rule(1, "r", vec![], Action::MoveTo { folder: PathBuf::from(OkDir) }) };
		assert_eq!(run(&[R], &[file(Root, "a.jpg")], &[]).steps.len(), 1);

	}

	#[test]
	fn a_long_destination_is_planned_not_skipped() {

		let Root = if cfg!(windows) { r"C:\Users\Ali\Downloads" } else { "/data/Downloads" };
		let Deep = format!("{Root}/{}", "uzun/".repeat(60));
		assert!(units(&Deep) > 259, "the test path is past Explorer's cap");
		let R = Rule { folder: PathBuf::from(Root), ..rule(1, "r", vec![], Action::MoveTo { folder: PathBuf::from(&Deep) }) };
		let P = run(&[R], &[file(Root, "a.jpg")], &[]);
		assert_eq!(P.steps.len(), 1, "{P:?}");

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn trailing_dots_and_spaces_from_templates_are_trimmed() {

		let R = rule(1, "r", vec![Condition::Name { op: NameOp::StartsWith, text: "read".into() }], Action::Rename { template: "yeni {name}.{ext}".into() });
		let P = run(&[R], &[file(DL, "README")], &[]);
		assert_eq!(moved(&P), [(format!(r"{DL}\README"), format!(r"{DL}\yeni README"))]);
		let R = rule(1, "r", vec![], Action::MoveToTemplate { template: r"D:\Arşiv\{name}. \x".into() });
		let P = run(&[R], &[file(DL, "tatil.jpg")], &[]);
		assert_eq!(moved(&P), [(format!(r"{DL}\tatil.jpg"), r"D:\Arşiv\tatil\x\tatil.jpg".to_string())]);
		let R = rule(1, "r", vec![], Action::MoveTo { folder: PathBuf::from(r"D:\H") });
		let P = run(&[R], &[file(DL, "garip.")], &[]);
		assert_eq!(moved(&P), [(format!(r"{DL}\garip."), r"D:\H\garip.".to_string())]);
		let R = rule(1, "r", vec![], Action::Rename { template: "{name}.{ext}".into() });
		assert_eq!(run(&[R], &[file(DL, "a.jpg")], &[]).in_place, 1);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn reserved_device_names_are_skipped() {

		let R = rule(1, "r", vec![], Action::MoveToTemplate { template: r"D:\{name}".into() });
		let P = run(&[R], &[file(DL, "nul.txt"), file(DL, "ok.txt"), file(DL, "COM1")], &[]);
		assert_eq!(moved(&P), [(format!(r"{DL}\ok.txt"), r"D:\ok\ok.txt".to_string())]);
		assert_eq!(P.skipped.len(), 2);
		assert!(P.skipped.iter().all(|s| s.reason == SkipReason::InvalidName));
		let R = rule(1, "r", vec![ext(&["txt"])], Action::Rename { template: "{ext}".into() });
		assert!(run(&[R], &[file(DL, "a.txt")], &[]).steps.len() == 1);
		let R = rule(1, "r", vec![], Action::Rename { template: "con".into() });
		let P = run(&[R], &[file(DL, "a.txt")], &[]);
		assert!(P.steps.is_empty());
		assert!(matches!(P.unusable[0].2, Unusable::Problem(RuleProblem::BadTemplate)));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_file_without_a_date_cannot_go_to_a_dated_folder() {

		let R = rule(1, "r", vec![], Action::MoveToTemplate { template: r"D:\{year}".into() });
		let mut F = file(DL, "a.jpg");
		F.modified_ms = 0;
		F.created_ms = 0;
		let P = run(std::slice::from_ref(&R), &[F.clone()], &[]);
		assert_eq!(P.skipped[0].reason, SkipReason::NoDate);
		F.created_ms = 1_709_854_200_000i64;
		assert_eq!(moved(&run(&[R.clone()], &[F.clone()], &[])), [(format!(r"{DL}\a.jpg"), r"D:\2024\a.jpg".to_string())]);
		F.modified_ms = -143_467_200_000;
		F.created_ms = 0;
		assert_eq!(moved(&run(&[R], &[F], &[])), [(format!(r"{DL}\a.jpg"), r"D:\1965\a.jpg".to_string())]);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn unusable_rules_are_reported_and_left_out() {

		let mut Bad = rule(1, "adsız dizin", vec![], Action::MoveTo { folder: PathBuf::new() });
		Bad.name = "kötü".into();
		let mut Root = rule(2, "kök", vec![], to_pics());
		Root.folder = PathBuf::from(r"C:\");
		let Good = rule(3, "iyi", vec![], to_pics());
		let P = run(&[Bad, Root, Good], &[file(DL, "a.jpg")], &[]);
		assert_eq!(P.steps.len(), 1);
		assert_eq!(P.steps[0].rule_id, 3);
		assert_eq!(P.unusable.len(), 2);
		assert!(matches!(P.unusable[0].2, Unusable::Problem(RuleProblem::NoDestination)));
		assert!(matches!(P.unusable[1].2, Unusable::Refused(Refusal::DriveRoot)));
		let mut Off = rule(4, "kapalı", vec![], Action::MoveTo { folder: PathBuf::new() });
		Off.enabled = false;
		assert!(run(&[Off], &[], &[]).unusable.is_empty());

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn any_join_and_kind_conditions() {

		let mut R = rule(1, "medya", vec![Condition::Kind { kinds: vec![FileKind::Image, FileKind::Video] }, Condition::Name { op: NameOp::EndsWith, text: ".zip".into() }], to_pics());
		R.join = Join::Any;
		let P = run(&[R], &[file(DL, "a.png"), file(DL, "b.mkv"), file(DL, "c.zip"), file(DL, "d.txt")], &[]);
		assert_eq!(P.steps.len(), 3);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn the_live_example_shows_the_destination_without_conditions_or_loops() {

		let Exists = |_: &Path| true;
		let Protected = prot();
		let mut Ctx = PlanContext::new(1_709_854_200_000i64, classify, &Exists, &Protected);
		Ctx.offset_secs = Some(0);
		let R = rule(1, "r", vec![ext(&["zip"])], Action::Rename { template: "{year}-{name}.{ext}".into() });
		assert_eq!(preview_dest(&R, &file(DL, "a.jpg"), &Ctx), Ok(Dest::Move(PathBuf::from(format!(r"{DL}\2024-a.jpg")))));
		let R = rule(1, "r", vec![], Action::MoveToTemplate { template: format!(r"{PICS}\{{year}}\{{month}}") });
		assert_eq!(preview_dest(&R, &file(DL, "a.jpg"), &Ctx), Ok(Dest::Move(PathBuf::from(format!(r"{PICS}\2024\03\a.jpg")))));
		let R = rule(1, "r", vec![], Action::Recycle);
		assert_eq!(preview_dest(&R, &file(DL, "a.jpg"), &Ctx), Ok(Dest::Recycle));
		let Deep = format!(r"D:\{}", "klasör\\".repeat(4700));
		let R = rule(1, "r", vec![], Action::MoveTo { folder: PathBuf::from(Deep) });
		assert_eq!(preview_dest(&R, &file(DL, "a.jpg"), &Ctx), Err(SkipReason::PathTooLong));
		let R = rule(1, "r", vec![], Action::MoveToTemplate { template: r"D:\{name}".into() });
		assert_eq!(preview_dest(&R, &file(DL, "nul.txt"), &Ctx), Err(SkipReason::InvalidName));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn files_are_not_sent_into_protected_places() {

		for Dest in [r"C:\Windows\Temp", r"C:\Program Files\Foo", r"C:\Users\Ali\AppData\Roaming\Foo", r"C:\Users\Ali\AppData\Roaming\foldwick\x"] {
			let R = rule(1, "r", vec![ext(&["jpg"])], Action::MoveTo { folder: PathBuf::from(Dest) });
			let P = run(&[R], &[file(DL, "a.jpg")], &[]);
			assert!(P.steps.is_empty(), "{Dest}");
			assert_eq!(P.skipped.len(), 1, "{Dest}");
			assert_eq!(P.skipped[0].reason, SkipReason::ProtectedDest);
		}
		let R = rule(1, "r", vec![], Action::MoveToTemplate { template: r"C:\Windows\{year}".into() });
		assert_eq!(run(&[R], &[file(DL, "a.jpg")], &[]).skipped[0].reason, SkipReason::ProtectedDest);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn a_step_remembers_how_the_file_looked() {

		let R = rule(1, "r", vec![], to_pics());
		let mut F = file(DL, "a.jpg");
		F.size = 4321;
		let P = run(&[R], &[F], &[]);
		assert_eq!((P.steps[0].size, P.steps[0].modified_ms), (4321, 1_709_854_200_000i64));

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn many_files_stay_cheap() {

		let R = rule(1, "r", vec![ext(&["jpg"])], Action::MoveToTemplate { template: format!(r"{PICS}\{{year}}\{{month}}") });
		let Facts: Vec<FileFact> = (0..20_000).map(|I| file(DL, &format!("foto {I}.jpg"))).collect();
		let t = std::time::Instant::now();
		let P = run(&[R], &Facts, &[]);
		assert_eq!(P.steps.len(), 20_000);
		assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());

	}
}

use super::{Problem, Source, blank_rule, classify, editor, from_outcome, kind_labels, make_plan, mark_undone, plural, refusal, result_title, rules_of_folder, starter_rule, was_undone};
use fw_core::organize::store::RulesFile;
use fw_core::organize::{Action, Condition, FileKind, ProtectedPaths};
use std::path::{Path, PathBuf};

#[test]
fn the_texts_of_the_lower_crates_have_english_pairs() {

	let Sources = [
		(include_str!("../../../fw-core/src/organize/rule.rs"), "T!(\""),
		(include_str!("../../../fw-core/src/organize/plan.rs"), "T!(\""),
		(include_str!("../../../fw-core/src/organize/safety.rs"), "T!(\""),
		(include_str!("../../../fw-core/src/organize/summary.rs"), "T!(\""),
		(include_str!("../../../fw-win/src/organize.rs"), "tx(\""),
	];
	let Have: std::collections::HashSet<&str> = crate::i18n_en::EN.iter().map(|(Tr, _)| *Tr).collect();
	let mut Checked = 0;
	for (Src, Marker) in Sources {
		let Code = Src.split("#[cfg(test)]").next().unwrap();
		let mut Rest = Code;
		while let Some(I) = Rest.find(Marker) {
			let After = &Rest[I + Marker.len()..];
			let mut End = 0;
			let B = After.as_bytes();
			while End < B.len() && B[End] != b'"' {
				End += if B[End] == b'\\' { 2 } else { 1 };
			}
			if After[End + 1..].starts_with(')') {
				let Key = After[..End].replace("\\\"", "\"").replace("\\\\", "\\");
				assert!(Have.contains(Key.as_str()), "no English pair for {Key:?}");
				Checked += 1;
			}
			Rest = &After[End..];
		}
	}
	assert!(Checked > 50, "only {Checked} texts found: the markers moved?");

}

#[test]
fn the_apps_file_categories_decide_the_kind() {

	assert_eq!(classify("jpg"), FileKind::Image);
	assert_eq!(classify("mkv"), FileKind::Video);
	assert_eq!(classify("flac"), FileKind::Audio);
	assert_eq!(classify("zip"), FileKind::Archive);
	assert_eq!(classify("exe"), FileKind::Program);
	assert_eq!(classify("pdf"), FileKind::Document);
	assert_eq!(classify("xlsx"), FileKind::Document);
	assert_eq!(classify("txt"), FileKind::Document);
	assert_eq!(classify("rs"), FileKind::Other);
	assert_eq!(classify(""), FileKind::Other);

}

#[test]
fn the_starter_is_the_downloads_to_pictures_example_and_is_not_saved() {

	let R = starter_rule();
	assert_eq!(R.id, 0, "not in the list until the user saves it");
	assert!(!R.auto && !R.subfolders && R.enabled);
	assert!(matches!(&R.conditions[..], [Condition::Kind { kinds }] if kinds == &[FileKind::Image]));
	let Action::MoveToTemplate { template: Template } = &R.action else { panic!("{:?}", R.action) };
	assert!(Template.ends_with(r"{year}\{month}"), "{Template}");
	let B = blank_rule(PathBuf::from(r"D:\x"));
	assert_eq!(B.folder, PathBuf::from(r"D:\x"));
	assert!(B.conditions.is_empty() && !B.auto);

}

#[test]
fn rules_are_grouped_by_folder_whatever_the_spelling() {

	let mut F = RulesFile::default();
	let mut A = blank_rule(PathBuf::from(r"C:\Users\Ali\Downloads"));
	A.name = "a".into();
	F.add(A.clone());
	A.folder = PathBuf::from(r"c:/users/ali/DOWNLOADS/");
	A.name = "b".into();
	F.add(A.clone());
	A.folder = PathBuf::from(r"C:\Users\Ali\Desktop");
	A.name = "c".into();
	F.add(A.clone());
	A.folder = PathBuf::from(r"C:\Users\Ali\Downloads");
	A.name = "kapalı".into();
	A.enabled = false;
	F.add(A);
	let Names: Vec<String> = rules_of_folder(&F, Path::new(r"C:\USERS\ali\downloads")).into_iter().map(|R| R.name).collect();
	assert_eq!(Names, ["a", "b"], "same place spelled differently, switched-off rules left out");
	assert!(rules_of_folder(&F, Path::new(r"C:\Users\Ali\Documents")).is_empty());

}

#[test]
fn the_plan_of_a_real_folder_uses_the_apps_kinds_and_labels() {

	struct Cleanup(PathBuf);
	impl Drop for Cleanup {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}
	let Dir = std::env::temp_dir().join(format!("fw-organizer-app-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&Dir);
	std::fs::create_dir_all(&Dir).unwrap();
	let _cleanup = Cleanup(Dir.clone());
	std::fs::write(Dir.join("a.jpg"), "1").unwrap();
	std::fs::write(Dir.join("b.txt"), "2").unwrap();
	std::fs::write(Dir.join("c.crdownload"), "3").unwrap();
	let mut R = blank_rule(Dir.clone());
	R.name = "tür".into();
	R.conditions = vec![Condition::Kind { kinds: vec![FileKind::Image, FileKind::Document] }];
	R.action = Action::MoveToTemplate { template: format!(r"{}\{{kind}}", Dir.display()) };
	let Plan = make_plan(&[R], &Source::Scan { root: Dir.clone(), subfolders: false }, &Default::default(), &ProtectedPaths::default(), &|| false);
	let mut Dests: Vec<String> = Plan
		.steps
		.iter()
		.map(|S| match &S.dest {
			fw_core::organize::Dest::Move(D) => D.strip_prefix(&Dir).unwrap().to_string_lossy().into_owned(),
			fw_core::organize::Dest::Recycle => "<bin>".into(),
		})
		.collect();
	Dests.sort();
	assert_eq!(Dests.len(), 2, "{Dests:?}");
	let Split: Vec<(&str, &str)> = Dests.iter().filter_map(|D| D.split_once('\\')).collect();
	assert_eq!(Split.len(), 2, "{Dests:?}");
	assert_ne!(Split[0].0, Split[1].0, "{Dests:?}");
	let mut Files: Vec<&str> = Split.iter().map(|S| S.1).collect();
	Files.sort();
	assert_eq!(Files, ["a.jpg", "b.txt"]);
	assert!(kind_labels().iter().all(|l| !l.is_empty()));
	assert_eq!(Plan.ignored, 1, "the partial download is left alone");
	let Plan = make_plan(&[], &Source::Paths(vec![Dir.join("a.jpg"), Dir.join("yok.jpg")]), &Default::default(), &ProtectedPaths::default(), &|| false);
	assert!(Plan.steps.is_empty());
	let _ = std::fs::remove_dir_all(&Dir);

}

#[test]
fn the_result_line_says_what_happened() {

	use fw_win::organize::{Report, Skip, Why};
	let mut Rep = Report::default();
	Rep.record.moves = vec![(PathBuf::from("a"), PathBuf::from("b")); 3];
	Rep.record.recycled = vec![(PathBuf::from("c"), PathBuf::from("d"))];
	Rep.skipped = vec![Skip { path: "x".into(), why: Why::Hidden }, Skip { path: "y".into(), why: Why::TooYoung }];
	Rep.deferred_by_cap = 20;
	let Line = result_title(&Rep);
	let Parts: Vec<&str> = Line.split(" · ").collect();
	assert_eq!(Parts.len(), 3, "{Line}");
	assert!(Parts[0].contains('4') && Parts[1].contains('1') && Parts[2].contains("21"), "{Line}");
	assert!(!result_title(&Report::default()).contains(" · "));

}

#[test]
fn problems_are_told_in_words() {

	use fw_core::organize::RuleProblem;
	assert!(!editor::problem_text(&RuleProblem::NoName).is_empty());
	assert!(editor::problem_text(&RuleProblem::UnknownVariable("yıl".into())).ends_with(": {yıl}"));
	assert!(editor::problem_text(&RuleProblem::EmptyCondition(1)).starts_with("2. "));

}

#[test]
fn a_rules_file_that_could_not_be_set_aside_blocks_saving() {

	use fw_core::organize::store::LoadOutcome;
	let (Rules, problem, Blocked) = from_outcome(Some(LoadOutcome::Corrupt { moved_to: None, reason: "locked".into() }));
	assert!(Blocked, "saving over a damaged file that is still in place loses what could be recovered");
	assert!(Rules.rules.is_empty() && matches!(problem, Some(Problem::Corrupt { moved_to: None, .. })));
	let (_, problem, Blocked) = from_outcome(Some(LoadOutcome::Corrupt { moved_to: Some(PathBuf::from(r"C:\x\organizer.json.bozuk-1")), reason: "bad".into() }));
	assert!(!Blocked && problem.is_some());
	let (_, problem, Blocked) = from_outcome(Some(LoadOutcome::Unreadable { reason: "denied".into() }));
	assert!(Blocked && matches!(problem, Some(Problem::Unreadable(_))));
	let (_, problem, Blocked) = from_outcome(Some(LoadOutcome::Missing));
	assert!(!Blocked && problem.is_none());
	let (_, problem, Blocked) = from_outcome(None);
	assert!(!Blocked && problem.is_none());

}

#[test]
fn counted_texts_say_one_file_and_n_files() {

	assert_eq!(plural(1, "1 file organized", "{n} files organized"), "1 file organized");
	assert_eq!(plural(2, "1 file organized", "{n} files organized"), "2 files organized");
	assert_eq!(plural(0, "1 file organized", "{n} files organized"), "0 files organized");

}

#[test]
fn a_run_is_undone_once_whoever_asks() {

	let Token = 0xfeed_0001_u64;
	assert!(!was_undone(Token));
	assert!(mark_undone(Token));
	assert!(was_undone(Token));
	assert!(!mark_undone(Token), "a second undo does not start");

}

#[test]
fn a_run_comes_off_the_ctrl_z_stack_by_its_token_only_once() {

	use crate::undo::{UndoOp, forget_organized, push};
	let Rec = |Token| fw_win::organize::Record { token: Token, moves: vec![(PathBuf::from("a"), PathBuf::from("b"))], ..Default::default() };
	push(UndoOp::Organized { rec: Rec(0xfeed_0002) });
	push(UndoOp::Organized { rec: Rec(0xfeed_0003) });
	assert!(forget_organized(0xfeed_0002), "found in the middle of the stack");
	assert!(!forget_organized(0xfeed_0002), "only once");
	assert!(!forget_organized(0xfeed_0099), "a run that ran by itself was never on it");
	assert!(forget_organized(0xfeed_0003));

}

#[test]
fn a_junction_to_a_protected_place_is_refused_like_the_place_itself() {

	struct Cleanup(PathBuf, PathBuf);
	impl Drop for Cleanup {
		fn drop(&mut self) {

			let _ = std::fs::remove_dir(&self.1);
			let _ = std::fs::remove_dir_all(&self.0);

		}
	}
	let Base = std::env::temp_dir().join(format!("fw-organizer-junction-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&Base);
	let Real = Base.join("gercek");
	std::fs::create_dir_all(&Real).unwrap();
	std::fs::write(Real.join("a.jpg"), "x").unwrap();
	let Link = Base.join("kisayol");
	let _cleanup = Cleanup(Base.clone(), Link.clone());
	let IsOk = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&Link).arg(&Real).stdout(std::process::Stdio::null()).status().is_ok_and(|S| S.success());
	assert!(IsOk, "mklink /J failed");
	let mut Protected = ProtectedPaths::default();
	Protected.app_dirs.push(Real.clone());
	assert!(Protected.refuse(&Link, false).is_none());
	assert_eq!(refusal(&Protected, &Link, false), Some(fw_core::organize::Refusal::AppOwn));
	let mut R = blank_rule(Link.clone());
	R.name = "r".into();
	R.action = Action::MoveTo { folder: Base.join("hedef") };
	let Plan = make_plan(&[R], &Source::Scan { root: Link.clone(), subfolders: false }, &Default::default(), &Protected, &|| false);
	assert!(Plan.steps.is_empty(), "nothing is planned in a protected place");
	assert_eq!(Plan.unusable.len(), 1);
	assert!(Real.join("a.jpg").exists());

}

#[test]
fn skipped_files_are_named_by_reason() {

	use fw_win::organize::{Skip, Why};
	let skip = |N: &str, Why| Skip { path: PathBuf::from(format!(r"C:\x\{N}")), why: Why };
	let Lines = super::skipped_lines(&[skip("a.zip", Why::InUse), skip("b.zip", Why::InUse), skip("c.txt", Why::Hidden), skip("d.zip", Why::InUse), skip("e.zip", Why::InUse), skip("f.zip", Why::InUse)]);
	assert_eq!(Lines.len(), 2, "one line per reason: {Lines:?}");
	assert!(Lines[0].contains("a.zip, b.zip, d.zip +2"), "{Lines:?}");
	assert!(Lines[1].contains("c.txt"), "{Lines:?}");
	assert!(super::skipped_lines(&[]).is_empty());

}

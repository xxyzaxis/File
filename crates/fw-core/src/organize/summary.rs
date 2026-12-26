use std::path::Path;

use super::rule::{Action, Cmp, Condition, FileKind, Join, NameOp, Rule, TimeField, clean_ext};
use super::safety::{is_inside, norm};
use crate::entry::fold_case;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeUnit {
	B,
	Kb,
	Mb,
	Gb,
}

impl SizeUnit {
	pub const ALL: [SizeUnit; 4] = [SizeUnit::B, SizeUnit::Kb, SizeUnit::Mb, SizeUnit::Gb];

	pub fn bytes(self) -> u64 {
		match self {
			SizeUnit::B => 1,
			SizeUnit::Kb => 1024,
			SizeUnit::Mb => 1024 * 1024,
			SizeUnit::Gb => 1024 * 1024 * 1024,
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			SizeUnit::B => "B",
			SizeUnit::Kb => "KB",
			SizeUnit::Mb => "MB",
			SizeUnit::Gb => "GB",
		}
	}

	pub fn split(Bytes: u64) -> (u64, SizeUnit) {

		for U in [SizeUnit::Gb, SizeUnit::Mb, SizeUnit::Kb] {
			if Bytes >= U.bytes() && Bytes.is_multiple_of(U.bytes()) {
				return (Bytes / U.bytes(), U);
			}
		}
		(Bytes, SizeUnit::B)

	}
}

pub fn size_text(Bytes: u64) -> String {

	let (N, U) = SizeUnit::split(Bytes);
	format!("{N} {}", U.label())

}

pub fn kind_word(K: FileKind, Tr: &dyn Fn(&'static str) -> String) -> String {
	match K {
		FileKind::Image => Tr(T!("resim")),
		FileKind::Video => Tr(T!("video")),
		FileKind::Audio => Tr(T!("ses")),
		FileKind::Document => Tr(T!("belge")),
		FileKind::Archive => Tr(T!("arşiv")),
		FileKind::Program => Tr(T!("program")),
		FileKind::Other => Tr(T!("diğer")),
	}
}

pub fn show_path(P: &Path, Home: Option<&Path>) -> String {

	if let Some(H) = Home
		&& norm(P) != norm(H)
		&& is_inside(&norm(P), &norm(H))
	{
		let mut Rest = P.components();
		let Same = H.components().all(|Hc| Rest.next().is_some_and(|Pc| fold_case(&Pc.as_os_str().to_string_lossy()) == fold_case(&Hc.as_os_str().to_string_lossy())));
		if Same {
			return Rest.as_path().to_string_lossy().into_owned();
		}
	}
	P.to_string_lossy().into_owned()

}

fn condition_words(C: &Condition, Tr: &dyn Fn(&'static str) -> String) -> String {

	let With = |Key: String, X: String| Key.replace("{x}", &X);
	match C {
		Condition::Name { op: Op, text: Text } => {
			let Key = match Op {
				NameOp::Contains => Tr(T!("adında “{x}” geçen")),
				NameOp::StartsWith => Tr(T!("adı “{x}” ile başlayan")),
				NameOp::EndsWith => Tr(T!("adı “{x}” ile biten")),
				NameOp::Wildcard => Tr(T!("adı “{x}” desenine uyan")),
			};
			With(Key, Text.trim().to_string())
		}
		Condition::Extension { list: List } => {
			let Exts: Vec<String> = List.iter().map(|E| clean_ext(E)).filter(|E| !E.is_empty()).collect();
			With(Tr(T!("uzantısı {x} olan")), Exts.join(", "))
		}
		Condition::Kind { kinds: Kinds } => {
			let Words: Vec<String> = Kinds.iter().map(|K| kind_word(*K, Tr)).collect();
			With(Tr(T!("türü {x} olan")), Words.join(", "))
		}
		Condition::Size { cmp: Cmp, bytes: Bytes } => {
			let Key = match Cmp {
				Cmp::Greater => Tr(T!("boyutu {x}'den büyük olan")),
				Cmp::Less => Tr(T!("boyutu {x}'den küçük olan")),
			};
			With(Key, size_text(*Bytes))
		}
		Condition::Age { field: Field, cmp: Cmp, days: Days } => {
			let Key = match (Field, Cmp) {
				(TimeField::Modified, Cmp::Greater) => Tr(T!("değiştirilme tarihi {x} günden eski olan")),
				(TimeField::Modified, Cmp::Less) => Tr(T!("değiştirilme tarihi {x} günden yeni olan")),
				(TimeField::Created, Cmp::Greater) => Tr(T!("oluşturulma tarihi {x} günden eski olan")),
				(TimeField::Created, Cmp::Less) => Tr(T!("oluşturulma tarihi {x} günden yeni olan")),
			};
			With(Key, Days.to_string())
		}
	}

}

pub fn action_words(A: &Action, Tr: &dyn Fn(&'static str) -> String, Home: Option<&Path>) -> String {
	match A {
		Action::MoveTo { folder: Folder } => show_path(Folder, Home),
		Action::MoveToTemplate { template: Template } => show_path(Path::new(Template), Home),
		Action::Rename { template: Template } => Tr(T!("yeniden adlandır: {x}")).replace("{x}", Template),
		Action::Recycle => Tr(T!("Geri Dönüşüm Kutusu'na gönder")),
	}
}

pub fn summary(rule: &Rule, Tr: &dyn Fn(&'static str) -> String, Home: Option<&Path>) -> String {

	let Who = if rule.conditions.is_empty() {
		Tr(T!("tüm dosyalar"))
	} else {
		let Joiner = match rule.join {
			Join::All => Tr(T!("ve")),
			Join::Any => Tr(T!("veya")),
		};
		let Parts: Vec<String> = rule.conditions.iter().map(|C| condition_words(C, Tr)).collect();
		Tr(T!("{c} dosyalar")).replace("{c}", &Parts.join(&format!(" {Joiner} ")))
	};
	format!("{Who} → {}", action_words(&rule.action, Tr, Home))

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::path::PathBuf;

	fn id(S: &'static str) -> String {
		S.to_string()
	}

	fn rule(Conditions: Vec<Condition>, action: Action) -> Rule {
		Rule { conditions: Conditions, action, ..Rule::default() }
	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn the_starter_rule_reads_like_the_example() {

		let R = rule(
			vec![Condition::Extension { list: vec!["jpg".into(), ".PNG".into()] }],
			Action::MoveToTemplate { template: r"C:\Users\Ali\Pictures\{year}\{month}".into() },
		);
		let Home = PathBuf::from(r"C:\Users\Ali");
		assert_eq!(summary(&R, &id, Some(&Home)), r"uzantısı jpg, png olan dosyalar → Pictures\{year}\{month}");
		assert_eq!(summary(&R, &id, None), r"uzantısı jpg, png olan dosyalar → C:\Users\Ali\Pictures\{year}\{month}");

	}

	#[test]
	fn conditions_are_joined_by_the_rules_join() {

		let mut R = rule(
			vec![
				Condition::Name { op: NameOp::StartsWith, text: " IMG ".into() },
				Condition::Size { cmp: Cmp::Greater, bytes: 5 * 1024 * 1024 },
				Condition::Age { field: TimeField::Modified, cmp: Cmp::Greater, days: 30 },
			],
			Action::Recycle,
		);
		assert_eq!(
			summary(&R, &id, None),
			"adı “IMG” ile başlayan ve boyutu 5 MB'den büyük olan ve değiştirilme tarihi 30 günden eski olan dosyalar → Geri Dönüşüm Kutusu'na gönder"
		);
		R.join = Join::Any;
		assert!(summary(&R, &id, None).contains(" veya "));

	}

	#[test]
	fn every_condition_and_action_has_words() {

		let R = rule(
			vec![
				Condition::Name { op: NameOp::Contains, text: "rapor".into() },
				Condition::Name { op: NameOp::EndsWith, text: ".bak".into() },
				Condition::Name { op: NameOp::Wildcard, text: "*.tmp".into() },
				Condition::Kind { kinds: vec![FileKind::Image, FileKind::Video] },
				Condition::Size { cmp: Cmp::Less, bytes: 1536 },
				Condition::Age { field: TimeField::Created, cmp: Cmp::Less, days: 7 },
			],
			Action::Rename { template: "{year}-{name}.{ext}".into() },
		);
		assert_eq!(
			summary(&R, &id, None),
			"adında “rapor” geçen ve adı “.bak” ile biten ve adı “*.tmp” desenine uyan ve türü resim, video olan ve boyutu 1536 B'den küçük olan ve oluşturulma tarihi 7 günden yeni olan dosyalar → yeniden adlandır: {year}-{name}.{ext}"
		);
		assert_eq!(summary(&rule(vec![], Action::MoveTo { folder: PathBuf::from(r"D:\Arşiv") }), &id, None), r"tüm dosyalar → D:\Arşiv");

	}

	#[test]
	fn sizes_use_the_biggest_even_unit() {

		assert_eq!(size_text(5 * 1024 * 1024), "5 MB");
		assert_eq!(size_text(1536 * 1024), "1536 KB");
		assert_eq!(size_text(3 * 1024 * 1024 * 1024), "3 GB");
		assert_eq!(size_text(700), "700 B");
		assert_eq!(size_text(0), "0 B");
		assert_eq!(SizeUnit::split(1024), (1, SizeUnit::Kb));
		assert_eq!(SizeUnit::split(1025), (1025, SizeUnit::B));

	}

	#[test]
	fn a_translator_is_used_for_every_text() {

		let Marked = |S: &'static str| format!("[{S}]");
		let R = rule(vec![Condition::Kind { kinds: vec![FileKind::Audio] }], Action::Recycle);
		assert_eq!(summary(&R, &Marked, None), "[[türü [ses] olan] dosyalar] → [Geri Dönüşüm Kutusu'na gönder]");

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn paths_outside_the_home_are_shown_whole() {

		let Home = PathBuf::from(r"C:\Users\Ali");
		assert_eq!(show_path(Path::new(r"D:\x"), Some(&Home)), r"D:\x");
		assert_eq!(show_path(Path::new(r"C:\Users\Ali"), Some(&Home)), r"C:\Users\Ali");
		assert_eq!(show_path(Path::new(r"C:\Users\Alice\x"), Some(&Home)), r"C:\Users\Alice\x");
		assert_eq!(show_path(Path::new(r"c:\users\ali\Belgeler"), Some(&Home)), r"Belgeler");

	}
}

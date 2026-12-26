use fw_core::rename::{RenameError, split_ext, validate};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
	Empty,
	Characters,
	Reserved,
	TooLong,
	Taken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
	Unchanged,
	Rename(String),
	Refuse(Problem),
}

pub fn edit_text(Name: &str, IsDir: bool, ExtensionsShown: bool) -> (String, usize) {

	let (Stem, Ext) = split_ext(Name, IsDir);
	if ExtensionsShown || Ext.is_empty() {
		(Name.to_string(), Stem.len())
	} else {
		(Stem.to_string(), Stem.len())
	}

}

pub fn hidden_extension(Name: &str, IsDir: bool, ExtensionsShown: bool) -> Option<String> {

	let (_, Ext) = split_ext(Name, IsDir);
	(!ExtensionsShown && !Ext.is_empty()).then(|| Ext.to_string())

}

pub fn check(Old: &str, Typed: &str, HiddenExt: Option<&str>, Siblings: &[&str]) -> Check {

	let Typed = Typed.trim();
	if Typed.is_empty() {
		return Check::Unchanged;
	}
	let NewName = match HiddenExt {
		Some(Ext) => format!("{Typed}{Ext}"),
		None => Typed.to_string(),
	};
	if NewName == Old {
		return Check::Unchanged;
	}
	if let Err(E) = validate(&NewName) {
		return Check::Refuse(match E {
			RenameError::Empty => Problem::Empty,
			RenameError::Reserved => Problem::Reserved,
			RenameError::TooLong => Problem::TooLong,
			_ => Problem::Characters,
		});
	}
	let CaseOnly = NewName.to_lowercase() == Old.to_lowercase();
	if !CaseOnly && Siblings.iter().any(|S| S.to_lowercase() == NewName.to_lowercase()) {
		return Check::Refuse(Problem::Taken);
	}
	Check::Rename(NewName)

}

pub fn changes_extension(Old: &str, New: &str, IsDir: bool) -> bool {

	if IsDir {
		return false;
	}
	let Ext = |N: &str| split_ext(N, false).1.to_lowercase();
	!Ext(Old).is_empty() && Ext(Old) != Ext(New)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn what_the_box_starts_with() {

		assert_eq!(edit_text("report.docx", false, true), ("report.docx".into(), 6), "extension shown: the stem is selected");
		assert_eq!(edit_text("report.docx", false, false), ("report".into(), 6), "extension hidden: only the stem is in the box");
		assert_eq!(edit_text("Photos", true, true), ("Photos".into(), 6), "a folder is selected whole");
		assert_eq!(edit_text("v1.2", true, true), ("v1.2".into(), 4), "a folder's dot is not an extension");
		assert_eq!(edit_text(".gitignore", false, false), (".gitignore".into(), 10));
		assert_eq!(hidden_extension("a.txt", false, false).as_deref(), Some(".txt"));
		assert_eq!(hidden_extension("a.txt", false, true), None);
		assert_eq!(hidden_extension("dir.d", true, false), None);

	}

	#[test]
	fn an_unchanged_or_emptied_name_does_nothing() {

		assert_eq!(check("a.txt", "a.txt", None, &[]), Check::Unchanged);
		assert_eq!(check("a.txt", "  ", None, &[]), Check::Unchanged);
		assert_eq!(check("a.txt", "a", Some(".txt"), &[]), Check::Unchanged, "the hidden extension is put back before comparing");

	}

	#[test]
	fn a_good_new_name_is_renamed_with_its_hidden_extension() {

		assert_eq!(check("a.txt", "b", Some(".txt"), &["c.txt"]), Check::Rename("b.txt".into()));
		assert_eq!(check("a.txt", "  b.md  ", None, &[]), Check::Rename("b.md".into()));
		assert_eq!(check("Dir", "Dir 2", None, &["other"]), Check::Rename("Dir 2".into()));

	}

	#[test]
	fn explorers_rules_are_kept() {

		for Bad in ["a/b", "a\\b", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b", "ends.", "tab\tin"] {
			assert_eq!(check("x", Bad, None, &[]), Check::Refuse(Problem::Characters), "{Bad:?}");
		}
		assert_eq!(check("x", "trailing ", Some(""), &[]), Check::Rename("trailing".into()), "typed text is trimmed first");
		assert_eq!(check("x", "CON", None, &[]), Check::Refuse(Problem::Reserved));
		assert_eq!(check("x", "nul.txt", None, &[]), Check::Refuse(Problem::Reserved));
		assert_eq!(check("x", &"a".repeat(256), None, &[]), Check::Refuse(Problem::TooLong));

	}

	#[test]
	fn another_items_name_is_refused_but_a_change_of_case_is_fine() {

		assert_eq!(check("a.txt", "B.TXT", None, &["b.txt"]), Check::Refuse(Problem::Taken), "names compare without case");
		assert_eq!(check("a.txt", "A.txt", None, &["b.txt"]), Check::Rename("A.txt".into()));
		assert_eq!(check("a.txt", "A.txt", None, &["a.txt"]), Check::Rename("A.txt".into()), "its own entry in the list is no clash");

	}

	#[test]
	fn extension_changes_are_noticed() {

		assert!(changes_extension("a.txt", "a.md", false));
		assert!(changes_extension("a.txt", "a", false));
		assert!(!changes_extension("a.txt", "b.TXT", false));
		assert!(!changes_extension("a", "a.md", false), "a name without an extension has nothing to lose");
		assert!(!changes_extension("a.d", "b", true));

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
	Created,
	Pasted,
}

pub fn base_name(ItemName: &str, Style: Style, WordShortcut: &str) -> String {
	match Style {
		Style::Created => format!("{ItemName} - {WordShortcut}"),
		Style::Pasted => ItemName.to_string(),
	}
}

pub fn unique(Base: &str, Taken: impl Fn(&str) -> bool) -> String {

	let First = format!("{Base}.lnk");
	if !Taken(&First) {
		return First;
	}
	(2..10_000).map(|N| format!("{Base} ({N}).lnk")).find(|C| !Taken(C)).unwrap_or_else(|| format!("{Base} (10000).lnk"))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_created_shortcut_is_named_after_its_item_and_the_word_for_shortcut() {

		assert_eq!(base_name("Notes.txt", Style::Created, "Kısayol"), "Notes.txt - Kısayol");
		assert_eq!(base_name("Notes.txt", Style::Created, "Shortcut"), "Notes.txt - Shortcut");
		assert_eq!(base_name("Projects", Style::Pasted, "Kısayol"), "Projects", "a pasted shortcut keeps the name");

	}

	#[test]
	fn a_name_in_use_gets_a_number_and_the_numbering_skips_taken_ones() {

		let none = |_: &str| false;
		assert_eq!(unique("A - Shortcut", none), "A - Shortcut.lnk");
		let Taken = |N: &str| ["a.lnk", "a (2).lnk", "a (3).lnk"].contains(&N);
		assert_eq!(unique("a", Taken), "a (4).lnk");
		let FirstOnly = |N: &str| N == "a.lnk";
		assert_eq!(unique("a", FirstOnly), "a (2).lnk");

	}

	#[test]
	fn the_search_ends_even_when_everything_is_taken() {
		assert_eq!(unique("a", |_| true), "a (10000).lnk");
	}
}

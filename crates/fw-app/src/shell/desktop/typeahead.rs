use fw_core::entry::fold_case;

pub const WINDOW_MS: u64 = 900;

#[derive(Debug, Clone, Default)]
pub struct TypeSelect {
	text: String,
	last_ms: Option<u64>,
}

impl TypeSelect {
	pub fn key<T: PartialEq + Clone>(&mut self, Ch: &str, NowMs: u64, Items: &[(T, String)], Cursor: Option<&T>) -> Option<T> {

		if Ch.is_empty() || Ch.chars().any(char::is_control) || Items.is_empty() {
			return None;
		}
		let Fresh = self.last_ms.is_none_or(|t| NowMs.saturating_sub(t) > WINDOW_MS);
		if Fresh {
			self.text.clear();
		}
		self.text.push_str(&fold_case(Ch));
		self.last_ms = Some(NowMs);
		let First = self.text.chars().next()?;
		let SingleRepeat = self.text.chars().count() > 1 && self.text.chars().all(|C| C == First);
		let Needle = if SingleRepeat { First.to_string() } else { self.text.clone() };
		let At = Cursor.and_then(|C| Items.iter().position(|(Id, _)| Id == C));
		let N = Items.len();
		let Start = match At {
			Some(C) if Fresh || SingleRepeat => C + 1,
			Some(C) => C,
			None => 0,
		};
		(0..N).map(|K| &Items[(Start + K) % N]).find(|(_, Name)| fold_case(Name).starts_with(&Needle)).map(|(Id, _)| Id.clone())

	}

	pub fn typing(&self, NowMs: u64) -> bool {
		!self.text.is_empty() && self.last_ms.is_some_and(|t| NowMs.saturating_sub(t) <= WINDOW_MS)
	}

	pub fn reset(&mut self) {

		self.text.clear();
		self.last_ms = None;

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_core::desktop::items::ItemId;

	fn items(Names: &[&str]) -> Vec<(ItemId, String)> {
		Names.iter().map(|N| (ItemId::user(N), N.to_string())).collect()
	}

	#[test]
	fn typing_finds_the_first_name_that_starts_with_the_text_and_keeps_extending() {

		let It = items(&["Alpha", "Beta", "Bravo", "Brave new.txt"]);
		let mut t = TypeSelect::default();
		assert_eq!(t.key("b", 0, &It, None), Some(ItemId::user("Beta")));
		assert_eq!(t.key("r", 300, &It, Some(&ItemId::user("Beta"))), Some(ItemId::user("Bravo")));
		assert_eq!(t.key("a", 500, &It, Some(&ItemId::user("Bravo"))), Some(ItemId::user("Bravo")), "\"bra\" still matches the cursor item");
		assert_eq!(t.key("v", 600, &It, Some(&ItemId::user("Bravo"))), Some(ItemId::user("Bravo")));
		assert_eq!(t.key("e", 700, &It, Some(&ItemId::user("Bravo"))), Some(ItemId::user("Brave new.txt")));
		assert_eq!(t.key("z", 800, &It, Some(&ItemId::user("Brave new.txt"))), None);

	}

	#[test]
	fn a_pause_starts_a_new_text_and_the_search_begins_after_the_cursor() {

		let It = items(&["apple", "avocado", "banana"]);
		let mut t = TypeSelect::default();
		assert_eq!(t.key("a", 0, &It, Some(&ItemId::user("apple"))), Some(ItemId::user("avocado")), "fresh: after the cursor");
		assert_eq!(t.key("a", 1500, &It, Some(&ItemId::user("avocado"))), Some(ItemId::user("apple")));
		assert!(t.typing(1600));
		assert!(!t.typing(1500 + WINDOW_MS + 1));

	}

	#[test]
	fn one_letter_repeated_cycles_through_the_items_that_start_with_it() {

		let It = items(&["car", "cat", "cow", "dog"]);
		let mut t = TypeSelect::default();
		let mut Cur: Option<ItemId> = None;
		let mut Seen = Vec::new();
		for I in 0..4 {
			Cur = t.key("c", I * 100, &It, Cur.as_ref());
			Seen.push(Cur.clone().unwrap().as_str().to_string());
		}
		assert_eq!(Seen, ["u:car", "u:cat", "u:cow", "u:car"]);

	}

	#[test]
	fn turkish_dotted_and_dotless_i_meet_and_control_characters_are_ignored() {

		let It = items(&["Işık", "ilke", "İnek"]);
		let mut t = TypeSelect::default();
		assert_eq!(t.key("i", 0, &It, None), Some(ItemId::user("Işık")), "ı and i fold together");
		t.reset();
		assert_eq!(t.key("\u{8}", 10, &It, None), None);
		assert_eq!(t.key("", 20, &It, None), None);
		assert_eq!(t.key::<ItemId>("x", 30, &[], None), None);
		assert!(!t.typing(31), "nothing was typed");

	}
}

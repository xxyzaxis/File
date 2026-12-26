use fw_core::emoji::fold;
use super::data::{Index, Words};

struct Terms {
	name: String,
	keywords: String,
}

impl Terms {
	fn new(words: Words<'_>) -> Self {
		Self { name: fold(words.name), keywords: fold(&words.keywords().collect::<Vec<_>>().join(" ")) }
	}

	fn tier(&self, Word: &str) -> u8 {
		if self.name.split(' ').any(|W| W.starts_with(Word)) {
			1
		} else if self.keywords.split(' ').any(|W| W.starts_with(Word)) {
			2
		} else if self.name.contains(Word) || self.keywords.contains(Word) {
			3
		} else {
			4
		}
	}
}

type Rank = (u8, bool, bool);

fn rank([Local, En]: &[Terms; 2], Query: &str, words: &[&str]) -> Option<Rank> {

	if Local.name == Query || En.name == Query {
		return Some((0, false, Local.name != Query));
	}
	let (mut Tier, mut LocalTier) = (1, 1);
	for &Word in words {
		let Here = Local.tier(Word);
		LocalTier = LocalTier.max(Here);
		Tier = Tier.max(Here.min(En.tier(Word)));
		if Tier == 4 {
			return None;
		}
	}
	let Phrase = Local.name.starts_with(Query) || En.name.starts_with(Query);
	Some((Tier, !Phrase, LocalTier > Tier))

}

pub(super) struct Search(Vec<[Terms; 2]>);

pub(super) fn find(index: &Index, Input: &str) -> Vec<usize> {

	let Entries = index.entries();
	let Literal = Input.trim().replace('\u{fe0f}', "");
	if let Some(Id) = Entries.iter().position(|E| E.sequence.chars().filter(|C| *C != '\u{fe0f}').eq(Literal.chars())) {
		return if Entries[Id].supported { vec![Id] } else { Vec::new() };
	}
	let Query = fold(Input);
	if Query.is_empty() {
		return Vec::new();
	}
	let words: Vec<_> = Query.split(' ').collect();
	let search = index.search.get_or_init(|| Search((0..Entries.len()).map(|Id| {
		let (Local, En) = index.words(Id).unwrap();
		[Terms::new(Local), Terms::new(En)]
	}).collect()));
	let mut Best = vec![None; Entries.len()];
	for (Id, Terms) in search.0.iter().enumerate() {
		if !Entries[Id].supported { continue; }
		let Family = Entries[Id].family;
		if Id != Family && !Terms.iter().any(|T| T.name == Query) {
			if Best[Family].is_some_and(|(_, _, Choice)| Choice == Family)
				|| words.len() < 2
				|| !words.iter().any(|W| search.0[Family].iter().any(|T| T.tier(W) <= 2)) {
				continue;
			}
		}
		if let Some(Score) = rank(Terms, &Query, &words) {
			let Hit = (Score, Family, Id);
			if Best[Family].is_none_or(|Old| Hit < Old) {
				Best[Family] = Some(Hit);
			}
		}
	}
	let mut Hits: Vec<_> = Best.into_iter().flatten().collect();
	Hits.sort_unstable();
	Hits.into_iter().map(|(_, _, Id)| Id).collect()

}

#[cfg(test)]
mod tests {
	use super::*;
	use super::super::data::cached;

	#[test]
	fn hidden_entries_are_absent_from_literal_and_word_matches() {

		let index = super::super::data::emoji_13();
		for Q in ["🫠", "melting face", "😵‍💫", "🤝🏿"] {
			assert!(find(&index, Q).is_empty(), "{Q}");
		}
		assert_eq!(find(&index, "🤝")[0], find(&index, "handshake")[0]);

	}

	#[test]
	fn either_language_and_mixed_prefixes_find_the_same_local_choice() {

		let Tr = cached("tr").unwrap();
		for Q in ["kalp", "heart", "KIRMIZI", "kır kal", "kır hea", "red kal", "❤"] {
			let Hits = find(&Tr, Q);
			assert!(Hits.iter().any(|&id| Tr.words(id).unwrap().0.name == "kırmızı kalp"), "{Q}");
		}
		assert!(find(&Tr, "heart zzzzzzz").is_empty());
		assert!(find(&Tr, "...").is_empty());
		for Q in ["a", "light", "hand"] {
			assert!(find(&Tr, Q).iter().all(|&id| Tr.entries()[id].family == id));
		}
		let Wave = find(&Tr, "waving hand: light skin tone")[0];
		assert_eq!(&*Tr.entries()[Wave].sequence, "👋🏻");
		let Family = Tr.entries()[Wave].family;
		assert_eq!(find(&Tr, "waving hand").into_iter().filter(|&i| Tr.entries()[i].family == Family).collect::<Vec<_>>(), [Family]);

	}

	#[test]
	fn a_better_english_tier_wins_then_phrase_then_language() {

		let Terms = |Name: &str, Keywords: &str| Terms { name: Name.into(), keywords: Keywords.into() };
		let Score = |Local, En, Kw| rank(&[Terms(Local, Kw), Terms(En, "")], "red", &["red"]).unwrap();
		let Ordered = [
			Score("red", "", ""), Score("red fox", "red", ""), Score("red fox", "", ""),
			Score("fox red", "", ""), Score("", "fox red", ""),
			Score("", "", "fox red"), Score("tired", "", ""),
		];
		assert!(Ordered.windows(2).all(|w| w[0] < w[1]), "{Ordered:?}");

	}
}

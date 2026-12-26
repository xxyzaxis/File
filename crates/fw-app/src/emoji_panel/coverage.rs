use std::collections::{BTreeMap, HashSet};
use super::data::Emoji;

fn characters(Sequence: &str) -> impl Iterator<Item = char> + '_ {
	Sequence.chars().filter(|&C| !matches!(C, '\u{200d}' | '\u{fe0f}'))
}

fn cutoff(Samples: impl Iterator<Item = (u8, bool)>) -> u8 {

	let mut Versions = BTreeMap::new();
	for (Version, Mapped) in Samples {
		*Versions.entry(Version).or_insert(true) &= Mapped;
	}
	Versions.into_iter().rev().find(|&(_, Complete)| Complete).map_or(0, |(V, _)| V)

}

pub(super) fn filter(Entries: &mut [Emoji], Mapped: &HashSet<char>) {

	let Limit = cutoff(Entries.iter().filter_map(|Entry| {
		let mut Chars = characters(&Entry.sequence);
		let First = Chars.next()?;
		Chars.next().is_none().then(|| (Entry.version, Mapped.contains(&First)))
	}));
	for Entry in Entries {
		let Flag = Entry.sequence.starts_with(|C| ('\u{1f1e6}'..='\u{1f1ff}').contains(&C));
		Entry.supported = !Flag && Entry.version <= Limit && characters(&Entry.sequence).all(|C| Mapped.contains(&C));
	}

}

pub(super) fn detect(Entries: &mut [Emoji]) {

	#[cfg(windows)]
	let Mapped = fw_win::emoji::mapped(Entries.iter().flat_map(|E| characters(&E.sequence)));
	#[cfg(not(windows))]
	let Mapped = None;
	if let Some(Mapped) = Mapped {
		filter(Entries, &Mapped);
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn newest_complete_release_wins_even_when_the_list_is_out_of_order() {

		let Samples = [(150, true), (6, false), (140, true), (150, false), (140, true)];
		assert_eq!(cutoff(Samples.into_iter()), 140);
		assert_eq!(cutoff(Samples.into_iter().rev()), 140);
		assert_eq!(cutoff([(6, false)].into_iter()), 0);

	}

	#[test]
	fn a_sequence_needs_both_its_release_and_its_components() {

		let mut Entries = [
			("❤️", 6), ("🔥", 6), ("❤️‍🔥", 131), ("🫠", 140),
			("👋", 6), ("👋🏻", 10), ("😀", 10), ("🇹🇷", 6),
		].map(|(Sequence, Version)| Emoji {
			sequence: Sequence.into(), version: Version, supported: true, group: 0, subgroup: 0, family: 0,
		});
		let mut Mapped = "❤🔥👋😀🇹".chars().collect();
		filter(&mut Entries, &Mapped);
		assert_eq!(Entries.each_ref().map(|e| e.supported), [true, true, false, false, true, false, true, false], "a flag is two letters in Windows' font");
		Mapped.extend("🫠🏻🇷".chars());
		filter(&mut Entries, &Mapped);
		assert!(Entries.iter().all(|e| e.supported == (&*e.sequence != "🇹🇷")));

	}
}

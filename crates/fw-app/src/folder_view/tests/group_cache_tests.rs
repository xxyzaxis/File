use super::{Filter, GroupBy, Row, SortSpec, SortThen, compute_view, name_initial, view_from_sorted};
use crate::t;
use fw_core::entry::{Entry, EntryKind};
use std::collections::HashSet;
use std::sync::Arc;

fn file(Name: &str) -> Entry {
	Entry::new(Name, EntryKind::File, 1, 1, 0, 0)
}

fn dir(Name: &str) -> Entry {
	Entry::new(Name, EntryKind::Dir, 0, 1, 0, 0)
}

fn shown_filter() -> Filter {
	Filter { show_hidden: true, show_system: true, ..Filter::default() }
}

fn headers(V: &super::View) -> Vec<(String, usize)> {
	V.rows
		.iter()
		.filter_map(|R| match R {
			Row::Header(Label, N) => Some((Label.to_string(), *N)),
			Row::Item(_) => None,
		})
		.collect()
}

fn check_rows_match_headers(V: &super::View, Entries: &[Entry], ExpectedLabel: impl Fn(&Entry) -> String) {

	let mut Label = None;
	let mut SeenInGroup = 0usize;
	let mut Counts = std::collections::HashMap::new();
	for row in &V.rows {
		match row {
			Row::Header(L, N) => {
				if let Some(Old) = Label.replace(L.to_string()) {
					assert_eq!(SeenInGroup, Counts[&Old] as usize);
				}
				assert!(Counts.insert(L.to_string(), *N).is_none(), "duplicate header {L}");
				SeenInGroup = 0;
			}
			Row::Item(Vi) => {
				let E = &Entries[V.visible[*Vi] as usize];
				let Want = ExpectedLabel(E);
				assert_eq!(Label.as_deref(), Some(Want.as_str()));
				SeenInGroup += 1;
			}
		}
	}
	if let Some(Old) = Label {
		assert_eq!(SeenInGroup, Counts[&Old] as usize);
	}
	assert_eq!(Counts.values().map(|&N| N).sum::<usize>(), Entries.len());
	assert!(Counts.values().all(|&N| N > 0));

}

#[test]
fn grouping_by_type_keeps_one_header_per_type() {

	let Entries = vec![
		dir("folder"),
		file("a.txt"),
		file("B.TXT"),
		file("c.rs"),
		file("D.RS"),
		file("e.zip"),
		file("f.ZIP"),
		file("g.zip.001"),
		file("h.zip.002"),
		file("i.rar.001"),
		file("noext"),
	];
	let V = compute_view(&Entries, &shown_filter(), SortSpec::default(), SortThen::NONE, GroupBy::Type, None);
	check_rows_match_headers(&V, &Entries, |E| {
		if E.is_dir() { t!("Klasörler").to_string() } else { crate::icons::type_label(E) }
	});
	let Hs = headers(&V);
	assert_eq!(Hs.len(), 7, "folder, txt, rs, zip, zip part, rar part, no extension: {Hs:?}");
	assert_ne!(crate::icons::type_label(&Entries[5]), crate::icons::type_label(&Entries[7]));

}

#[test]
fn grouping_by_name_keeps_one_header_per_letter() {

	let Entries = vec![
		file("alpha.txt"),
		file("Apple.txt"),
		file("banana.txt"),
		file("BANANA2.txt"),
		file("zebra.txt"),
		file("Zebra2.txt"),
		file("0zero.txt"),
		file("_under.txt"),
		file("istanbul.txt"),
		file("Istanbul.txt"),
		file("\u{130}zmir.txt"),
	];
	let V = compute_view(&Entries, &shown_filter(), SortSpec::default(), SortThen::NONE, GroupBy::Name, None);
	check_rows_match_headers(&V, &Entries, |E| {
		let c = E.name.chars().next().unwrap_or('#');
		if c.is_alphabetic() { name_initial(c, crate::i18n::is_tr()) } else { "#".into() }
	});
	let LabelOf = |Name: &str| {
		let I = Entries.iter().position(|E| &*E.name == Name).unwrap();
		let Vi = V.visible.iter().position(|&X| X as usize == I).unwrap();
		let mut Label = None;
		for row in &V.rows {
			match row {
				Row::Header(L, _) => Label = Some(L.to_string()),
				Row::Item(At) if *At as usize == Vi => return Label.expect("header above item"),
				Row::Item(_) => {}
			}
		}
		panic!("no row for {Name}");
	};
	assert_eq!(LabelOf("alpha.txt"), LabelOf("Apple.txt"));
	assert_eq!(LabelOf("banana.txt"), LabelOf("BANANA2.txt"));
	assert_eq!(LabelOf("zebra.txt"), LabelOf("Zebra2.txt"));
	assert_eq!(LabelOf("0zero.txt"), LabelOf("_under.txt"));
	assert_eq!(LabelOf("istanbul.txt"), name_initial('i', crate::i18n::is_tr()));
	assert_eq!(LabelOf("Istanbul.txt"), name_initial('I', crate::i18n::is_tr()));

}

#[test]
fn grouping_by_folder_keeps_every_parent_together() {

	let Entries: Vec<Entry> = (0..300).map(|I| file(&format!("file-{I}.txt"))).collect();
	let All: Arc<Vec<u32>> = Arc::new((0..Entries.len() as u32).collect());
	let Parents: Vec<String> = (0..Entries.len()).map(|I| format!("C:\\folder{}", (I * 37) % 120)).collect();
	let mut Expected = std::collections::HashMap::<String, usize>::new();
	for P in &Parents {
		*Expected.entry(P.clone()).or_default() += 1;
	}
	let Extra = |I: u32| -> (u32, String) { (0, Parents[I as usize].clone()) };
	let V = view_from_sorted(&Entries, All, &shown_filter(), SortSpec::default(), SortThen::NONE, GroupBy::Folder, Some(&Extra));
	let Hs = headers(&V);
	let mut Want: Vec<(String, usize)> = Expected.into_iter().collect();
	Want.sort();
	assert_eq!(Hs, Want);
	assert!(Hs.windows(2).all(|w| w[0].0 < w[1].0));
	assert_eq!(Hs.iter().map(|(_, n)| *n).sum::<usize>(), Entries.len());
	assert_eq!(Hs.iter().map(|(l, _)| l.as_str()).collect::<HashSet<_>>().len(), 120);

}

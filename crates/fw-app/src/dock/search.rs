use crate::quick_search::{Item, Section, Target, merge};
use crate::search_pipe::Index;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
	Idle,
	Pending,
	Done(Index),
	NoMain,
	Starting,
	Silent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
	Item(Item),
	StartMain,
}

impl Entry {
	pub fn key(&self) -> String {
		match self {
			Entry::Item(I) => I.target.key(),
			Entry::StartMain => "start-main".to_string(),
		}
	}

	pub fn is_app(&self) -> bool {
		matches!(self, Entry::Item(Item { target: Target::App { .. }, .. }))
	}

	fn is_answer(&self) -> bool {
		matches!(self, Entry::Item(Item { target: Target::Calc { .. }, .. }))
	}
}

pub fn entries(Query: &str, Local: &[Item], Files: &[Item], State: Files) -> Vec<Entry> {

	let Answer = crate::calc::answer(Query);
	let Files = if Answer.is_some() && Query.contains('*') { &[] } else { Files };
	let Merged = merge(Query, Local.to_vec(), Files.to_vec());
	let mut Out: Vec<Entry> = Answer.map(crate::quick_search::calc_item).into_iter().chain(Merged).map(Entry::Item).collect();
	if State == Files::NoMain {
		let At = Out.iter().position(|E| matches!(E, Entry::Item(i) if i.section > Section::Files)).unwrap_or(Out.len());
		Out.insert(At, Entry::StartMain);
	}
	Out

}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Selection {
	#[default]
	First,
	Row(String),
}

impl Selection {
	pub fn index(&self, Rows: &[Entry]) -> usize {

		let Default = Rows.iter().position(|E| !matches!(E, Entry::StartMain)).unwrap_or(0);
		match self {
			Selection::First => Default,
			Selection::Row(K) => Rows.iter().position(|E| E.key() == *K).unwrap_or(Default),
		}

	}

	pub fn at(Rows: &[Entry], Ix: usize) -> Selection {
		Rows.get(Ix).map_or(Selection::First, |E| Selection::Row(E.key()))
	}
}

pub fn enter_must_wait(Sel: &Selection, Rows: &[Entry], Files: Files, BestIsFile: bool) -> bool {

	let First = Rows.get(Sel.index(Rows));
	*Sel == Selection::First && Files == Files::Pending && !First.is_some_and(Entry::is_answer) && (BestIsFile || !First.is_some_and(Entry::is_app))

}

pub fn item_of(H: &crate::search_pipe::Hit) -> Item {
	Item {
		target: Target::Path { path: H.path.clone(), dir: H.dir },
		title: crate::quick_search::file_name(&H.path),
		detail: H.path.parent().map(|D| D.display().to_string()).unwrap_or_default(),
		section: Section::Files,
		score: H.score,
	}
}

pub fn wants_files(Query: &str) -> bool {
	!Query.trim().is_empty()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
	IndexBuilding,
	IndexOff,
	MainStarting,
}

pub fn note(Files: Files) -> Option<Note> {
	match Files {
		Files::Done(Index::Building) => Some(Note::IndexBuilding),
		Files::Done(Index::Off) => Some(Note::IndexOff),
		Files::Starting => Some(Note::MainStarting),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn item(Section: Section, Target: Target, Title: &str) -> Item {
		Item { target: Target, title: Title.into(), detail: String::new(), section: Section, score: 0 }
	}

	fn app(Name: &str) -> Item {
		item(Section::Apps, Target::App { id: format!("id-{Name}"), name: Name.into() }, Name)
	}

	fn file(Path: &str) -> Item {
		item(Section::Files, Target::Path { path: Path.into(), dir: false }, Path)
	}

	fn web(Q: &str) -> Item {
		item(Section::Web, Target::Web { query: Q.into() }, Q)
	}

	fn mark(Url: &str) -> Item {
		item(Section::Bookmarks, Target::Url { url: Url.into() }, Url)
	}

	fn titles(Rows: &[Entry]) -> Vec<String> {
		Rows.iter().map(|E| match E {
			Entry::Item(I) => I.title.clone(),
			Entry::StartMain => "<start main>".into(),
		}).collect()
	}

	#[test]
	fn local_rows_come_at_once_and_the_files_slot_in_between_apps_and_the_rest() {

		let Local = vec![app("Notepad"), mark("https://a.example/"), web("not")];
		assert_eq!(titles(&entries("", &Local, &[], Files::Pending)), ["Notepad", "https://a.example/", "not"]);
		let Got = entries("", &Local, &[file("C:\\notes.txt"), file("C:\\notebook.md")], Files::Done(Index::Ready));
		assert_eq!(titles(&Got), ["Notepad", "C:\\notes.txt", "C:\\notebook.md", "https://a.example/", "not"]);

	}

	#[test]
	fn a_typed_sum_is_answered_above_everything_and_enter_does_not_wait() {

		let Rows = entries("12*8", &[app("Notepad"), web("12*8")], &[file("C:\\12x8.txt")], Files::Pending);
		assert_eq!(titles(&Rows), ["96", "Notepad", "12*8"], "the files a \"*\" matched are noise");
		assert_eq!(Selection::First.index(&Rows), 0);
		assert!(!enter_must_wait(&Selection::First, &Rows, Files::Pending, true));
		assert_eq!(titles(&entries("2026", &[web("2026")], &[], Files::NoMain)), ["<start main>", "2026"], "a number is not a sum");

	}

	#[test]
	fn with_no_main_app_one_row_offers_to_start_it_where_the_files_would_be() {

		let Local = vec![app("Notepad"), web("not")];
		assert_eq!(titles(&entries("", &Local, &[], Files::NoMain)), ["Notepad", "<start main>", "not"]);
		assert_eq!(titles(&entries("", &[app("A")], &[], Files::NoMain)), ["A", "<start main>"]);
		for S in [Files::Idle, Files::Pending, Files::Silent, Files::Starting, Files::Done(Index::Building), Files::Done(Index::Off), Files::Done(Index::Ready)] {
			assert!(!entries("", &Local, &[], S).contains(&Entry::StartMain), "{S:?}");
		}

	}

	#[test]
	fn the_offer_to_start_the_main_app_is_never_the_default_row() {

		let Rows = entries("", &[web("rapor")], &[], Files::NoMain);
		assert_eq!(titles(&Rows), ["<start main>", "rapor"]);
		assert_eq!(Selection::First.index(&Rows), 1);
		let Chosen = Selection::at(&Rows, 0);
		assert_eq!(Chosen.index(&Rows), 0);
		assert!(!enter_must_wait(&Selection::First, &Rows, Files::NoMain, false));
		assert_eq!(Selection::First.index(&[Entry::StartMain]), 0);

	}

	#[test]
	fn the_selection_stays_on_the_first_row_until_the_user_moves_it() {

		let A = entries("", &[app("A"), web("q")], &[], Files::Pending);
		let Sel = Selection::First;
		assert_eq!(Sel.index(&A), 0);
		let B = entries("", &[app("A"), web("q")], &[file("C:\\q.txt")], Files::Done(Index::Ready));
		assert_eq!(Sel.index(&B), 0);

	}

	#[test]
	fn files_arriving_do_not_move_the_selection_from_the_row_the_user_chose() {

		let Local = vec![app("A"), mark("https://b/"), web("q")];
		let Before = entries("", &Local, &[], Files::Pending);
		let Chosen = Selection::at(&Before, 2);
		assert_eq!(titles(&Before)[Chosen.index(&Before)], "q");
		let After = entries("", &Local, &[file("C:\\q.txt"), file("C:\\q2.txt")], Files::Done(Index::Ready));
		assert_eq!(Chosen.index(&After), 4);
		assert_eq!(titles(&After)[Chosen.index(&After)], "q");
		let Gone = entries("", &[app("Z")], &[], Files::Pending);
		assert_eq!(Chosen.index(&Gone), 0);
		assert_eq!(Selection::at(&[], 3), Selection::First);

	}

	#[test]
	fn a_selected_file_stays_selected_when_a_better_file_arrives_before_it() {

		let Local = vec![web("q")];
		let First = entries("", &Local, &[file("C:\\b.txt")], Files::Done(Index::Ready));
		let Chosen = Selection::at(&First, 0);
		let Second = entries("", &Local, &[file("C:\\a.txt"), file("C:\\b.txt")], Files::Done(Index::Ready));
		assert_eq!(titles(&Second)[Chosen.index(&Second)], "C:\\b.txt");

	}

	#[test]
	fn enter_waits_for_the_files_only_when_the_best_row_could_still_change() {

		let AppsFirst = entries("", &[app("Notepad"), web("note")], &[], Files::Pending);
		let WebFirst = entries("", &[web("rapor.docx")], &[], Files::Pending);
		assert!(!enter_must_wait(&Selection::First, &AppsFirst, Files::Pending, false));
		assert!(enter_must_wait(&Selection::First, &WebFirst, Files::Pending, false));
		assert!(!enter_must_wait(&Selection::at(&WebFirst, 0), &WebFirst, Files::Pending, false));
		for S in [Files::Done(Index::Ready), Files::NoMain, Files::Silent, Files::Idle, Files::Starting] {
			assert!(!enter_must_wait(&Selection::First, &WebFirst, S, false), "{S:?}");
		}
		assert!(enter_must_wait(&Selection::First, &[], Files::Pending, false), "no rows at all yet");

	}

	#[test]
	fn enter_waits_for_the_files_when_the_best_match_for_these_letters_is_a_file() {

		let Rows = entries("", &[app("Rapor Aracı"), web("rap")], &[], Files::Pending);
		assert!(!enter_must_wait(&Selection::First, &Rows, Files::Pending, false));
		assert!(enter_must_wait(&Selection::First, &Rows, Files::Pending, true));
		assert!(!enter_must_wait(&Selection::First, &Rows, Files::Done(Index::Ready), true));
		assert!(!enter_must_wait(&Selection::at(&Rows, 0), &Rows, Files::Pending, true));

	}

	#[test]
	fn a_piped_hit_becomes_a_file_row_with_its_folder_under_the_name() {

		let H = crate::search_pipe::Hit { score: 640, dir: true, path: r"C:\Users\Özgür\Belgeler\Çalışma".into() };
		let I = item_of(&H);
		assert_eq!(I.title, "Çalışma");
		assert_eq!(I.detail, r"C:\Users\Özgür\Belgeler");
		assert_eq!((I.section, I.score), (Section::Files, 640));
		assert_eq!(I.target, Target::Path { path: H.path.clone(), dir: true });
		let Rows = entries("", &[web("x"), app("A")], &[I], Files::Done(Index::Ready));
		assert_eq!(titles(&Rows), ["A", "Çalışma", "x"]);

	}

	#[test]
	fn a_blank_query_asks_for_no_files() {

		assert!(!wants_files(""));
		assert!(!wants_files("   "));
		assert!(wants_files(" a"));

	}

	#[test]
	fn the_index_gives_a_note_when_it_is_not_ready() {

		assert_eq!(note(Files::Done(Index::Building)), Some(Note::IndexBuilding));
		assert_eq!(note(Files::Done(Index::Off)), Some(Note::IndexOff));
		assert_eq!(note(Files::Done(Index::Ready)), None);
		assert_eq!(note(Files::Pending), None);
		assert_eq!(note(Files::NoMain), None, "the offer row says it");
		assert_eq!(note(Files::Starting), Some(Note::MainStarting));

	}

	#[test]
	#[ignore]
	fn query_cost() {

		crate::background::DOCK_PROCESS.store(true, std::sync::atomic::Ordering::Relaxed);
		let T = std::time::Instant::now();
		let N = crate::quick_search::apps().len();
		eprintln!("apps list (first ask): {N} apps, {} ms", T.elapsed().as_millis());
		let T = std::time::Instant::now();
		let _ = crate::quick_search::apps();
		eprintln!("apps list (cached): {} us", T.elapsed().as_micros());
		for Q in ["c", "ch", "chr", "chrome", "not", "vsc", "xyzq", "hesap"] {
			let Runs = 20;
			let T = std::time::Instant::now();
			let mut Rows = 0;
			for _ in 0..Runs {
				Rows = crate::quick_search::search_local(Q, crate::settings::WebSearch::Google, true).len();
			}
			eprintln!("search_local({Q:?}) with bookmarks: {} rows, {} us each", Rows, T.elapsed().as_micros() / Runs as u128);
		}
		let T = std::time::Instant::now();
		let Rows = crate::quick_search::search_local("not", crate::settings::WebSearch::Google, false);
		let Merged = entries("", &Rows, &[], Files::Pending);
		eprintln!("entries: {} rows ({} us, first call incl. nothing cached)", Merged.len(), T.elapsed().as_micros());

	}
}

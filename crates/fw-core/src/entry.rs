use std::sync::Arc;

pub mod attrs {
	pub const READONLY: u32 = 0x1;
	pub const HIDDEN: u32 = 0x2;
	pub const SYSTEM: u32 = 0x4;
	pub const DIRECTORY: u32 = 0x10;
	pub const ARCHIVE: u32 = 0x20;
	pub const REPARSE_POINT: u32 = 0x400;
	pub const COMPRESSED: u32 = 0x800;
	pub const OFFLINE: u32 = 0x1000;
	pub const ENCRYPTED: u32 = 0x4000;
	pub const RECALL_ON_OPEN: u32 = 0x40000;
	pub const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryKind {
	Dir,
	File,
}

#[derive(Debug, Clone)]
pub struct Entry {
	pub name: Arc<str>,
	pub ext: Arc<str>,
	pub kind: EntryKind,
	pub size: u64,
	pub modified_ms: i64,
	pub created_ms: i64,
	pub attrs: u32,
	pub label: Option<Arc<str>>,
	pub link: bool,
	pub cloud: bool,
}

impl Entry {
	pub fn new(Name: &str, Kind: EntryKind, Size: u64, ModifiedMs: i64, CreatedMs: i64, Attrs: u32) -> Self {

		let Ext = match Name.rfind('.') {
			Some(I) if Kind == EntryKind::File && I > 0 && I + 1 < Name.len() => shared_ext(&Name[I + 1..]),
			_ => shared_ext(""),
		};
		Self { name: Name.into(), ext: Ext, kind: Kind, size: Size, modified_ms: ModifiedMs, created_ms: CreatedMs, attrs: Attrs, label: None, link: false, cloud: false }

	}

	pub fn shown(&self) -> &str {
		self.label.as_deref().unwrap_or(&self.name)
	}

	pub fn is_dir(&self) -> bool {
		self.kind == EntryKind::Dir
	}
	pub fn is_hidden(&self) -> bool {
		self.attrs & attrs::HIDDEN != 0
	}
	pub fn is_system(&self) -> bool {
		self.attrs & attrs::SYSTEM != 0
	}
	pub fn is_symlink(&self) -> bool {
		self.attrs & attrs::REPARSE_POINT != 0
	}
	pub fn is_cloud_placeholder(&self) -> bool {
		self.attrs & (attrs::OFFLINE | attrs::RECALL_ON_OPEN | attrs::RECALL_ON_DATA_ACCESS) != 0
	}
	pub fn stem_len(&self) -> usize {

		if self.ext.is_empty() {
			return self.name.len();
		}
		match self.name.rfind('.') {
			Some(I) if I > 0 => I,
			_ => self.name.len(),
		}

	}
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picks {
	pub exts: std::collections::BTreeSet<String>,
	pub since_ms: Option<i64>,
	pub sizes: Option<(u64, u64)>,
	pub tagged: Option<Tagged>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tagged {
	Names(std::sync::Arc<std::collections::HashSet<String>>),
	Paths(std::sync::Arc<std::collections::HashSet<String>>),
}

impl Picks {
	pub fn is_empty(&self) -> bool {
		*self == Picks::default()
	}

	pub fn tagged_paths(&self) -> Option<&std::collections::HashSet<String>> {
		match &self.tagged {
			Some(Tagged::Paths(Paths)) => Some(Paths),
			_ => None,
		}
	}

	fn keeps(&self, E: &Entry) -> bool {
		E.is_dir()
			|| ((self.exts.is_empty() || self.exts.contains(&*E.ext))
				&& self.since_ms.is_none_or(|Since| E.modified_ms >= Since)
				&& self.sizes.is_none_or(|(Least, Most)| (Least..=Most).contains(&E.size))
				&& match &self.tagged {
					Some(Tagged::Names(Names)) => Names.contains(&E.name.to_lowercase()),
					Some(Tagged::Paths(_)) | None => true,
				})
	}
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
	pub show_hidden: bool,
	pub show_system: bool,
	pub dot_hidden: bool,
	pub hide_names: Vec<String>,
	pub query: String,
	pub patterns: String,
	pub folders_only: bool,
	pub picks: Picks,
}

impl Filter {
	pub fn prepare(&self) -> PreparedFilter<'_> {

		let Query = (!self.query.is_empty()).then(|| Query::new(&self.query));
		let Patterns = if self.patterns.is_empty() {
			Vec::new()
		} else {
			self.patterns.split(';').map(|P| fold_case(P.trim())).filter(|P| !P.is_empty()).collect()
		};
		PreparedFilter { filter: self, query: Query, patterns: Patterns }

	}

	pub fn filter_indices(&self, Entries: &[Entry], Sorted: &[u32]) -> Vec<u32> {

		let Plan = self.prepare();
		let Expensive = !self.query.is_empty() || !self.patterns.is_empty() || !self.hide_names.is_empty();
		if Expensive && Sorted.len() >= 20_000usize && rayon::current_num_threads() > 1 {
			use rayon::prelude::*;
			Sorted.par_iter().copied().filter(|&I| Plan.accepts(&Entries[I as usize])).collect()
		} else {
			Sorted.iter().copied().filter(|&I| Plan.accepts(&Entries[I as usize])).collect()
		}

	}

	pub fn accepts(&self, E: &Entry) -> bool {

		if !self.show_hidden && (E.is_hidden() || (self.dot_hidden && E.name.starts_with('.'))) {
			return false;
		}
		if !self.show_system && E.is_system() && E.is_hidden() {
			return false;
		}
		if self.hides_by_name(E) {
			return false;
		}
		let Shortcut = &*E.ext == "lnk";
		if !E.is_dir() && (self.folders_only || (!self.patterns.is_empty() && !Shortcut && !matches_patterns(&self.patterns, &E.name))) {
			return false;
		}
		if !self.picks.keeps(E) {
			return false;
		}
		if !self.query.is_empty() {
			let Kept = with_query(&self.query, |Q| {
				let Found = |Name: &str| Q.finds(Name);
				!(Q.by_ext.as_ref().is_some_and(|F| !F.ext_ok(&E.name)) || (!Found(&E.name) && !E.label.as_deref().is_some_and(Found)))
			});
			if !Kept {
				return false;
			}
		}
		true

	}

	fn hides_by_name(&self, E: &Entry) -> bool {
		!self.hide_names.is_empty() && !E.is_dir() && matches_folded(&self.hide_names, &E.name)
	}
}

pub struct PreparedFilter<'a> {
	filter: &'a Filter,
	query: Option<Query>,
	patterns: Vec<String>,
}

impl PreparedFilter<'_> {
	pub fn accepts(&self, E: &Entry) -> bool {

		let Filter = self.filter;
		if !Filter.show_hidden && (E.is_hidden() || (Filter.dot_hidden && E.name.starts_with('.'))) {
			return false;
		}
		if !Filter.show_system && E.is_system() && E.is_hidden() {
			return false;
		}
		if Filter.hides_by_name(E) {
			return false;
		}
		if !E.is_dir() {
			let Shortcut = &*E.ext == "lnk";
			if Filter.folders_only || (!Filter.patterns.is_empty() && !Shortcut && !matches_folded(&self.patterns, &E.name)) {
				return false;
			}
		}
		if !Filter.picks.keeps(E) {
			return false;
		}
		if let Some(Q) = &self.query {
			let Found = |Name: &str| Q.finds(Name);
			if Q.by_ext.as_ref().is_some_and(|F| !F.ext_ok(&E.name)) {
				return false;
			}
			if !Found(&E.name) && !E.label.as_deref().is_some_and(Found) {
				return false;
			}
		}
		true

	}
}

struct Query {
	query: String,
	by_ext: Option<crate::namefilter::NameFilter>,
	conds: Vec<Cond>,
}

enum Cond {
	Regex(regex::Regex),
	Patterns(Vec<String>),
	Text(String),
}

impl Query {
	fn new(Query: &str) -> Self {

		let ByExt = crate::namefilter::has_ext_word(Query).then(|| crate::namefilter::parse(Query));
		let Text = ByExt.as_ref().map_or(Query, |F| F.name.as_str());
		let HasRegex = Text.split(';').any(|P| P.trim_start().get(..3).is_some_and(|Q| Q.eq_ignore_ascii_case("re:")));
		let Cond = |P: &str| match regex_query(P) {
			Some(Re) => Cond::Regex(Re),
			None if P.contains(['*', '?']) => Cond::Patterns(P.split(';').map(|P| fold_case(P.trim())).filter(|P| !P.is_empty()).collect()),
			None => Cond::Text(fold_case(P)),
		};
		let Conds = if Text.is_empty() {
			Vec::new()
		} else if HasRegex {
			Text.split(';').map(str::trim).filter(|P| !P.is_empty()).map(Cond).collect()
		} else {
			vec![Cond(Text)]
		};
		Query { query: Query.to_string(), by_ext: ByExt, conds: Conds }

	}

	fn finds(&self, Name: &str) -> bool {

		let Matches = |C: &Cond| match C {
			Cond::Regex(Re) => Re.is_match(Name),
			Cond::Patterns(P) => matches_folded(P, Name),
			Cond::Text(T) => contains_folded(Name, T),
		};
		match self.conds.as_slice() {
			[] => true,
			[One] => Matches(One),
			Conds => Conds.iter().any(Matches),
		}

	}
}

fn with_query<R>(Query: &str, F: impl FnOnce(&Query) -> R) -> R {

	thread_local! {
		static LAST: std::cell::RefCell<Option<Query>> = const { std::cell::RefCell::new(None) };
	}
	LAST.with(|Last| {
		let mut Last = Last.borrow_mut();
		if Last.as_ref().is_none_or(|Q| Q.query != Query) {
			*Last = Some(Query::new(Query));
		}
		F(Last.as_ref().unwrap())
	})

}

pub fn name_patterns(Spec: &str) -> Vec<String> {
	Spec.split(';').map(|P| fold_case(P.trim())).filter(|P| P.chars().any(|C| !matches!(C, '*' | '?' | '.'))).collect()
}

fn matches_folded(Patterns: &[String], Name: &str) -> bool {

	if Patterns.iter().any(|P| P == "*" || P == "*.*") {
		return true;
	}
	if Name.is_ascii() && Patterns.iter().all(|P| P.is_ascii()) {
		return Patterns.iter().any(|P| glob_ascii(P.as_bytes(), Name.as_bytes()));
	}
	let Name: Vec<char> = fold_case(Name).chars().collect();
	Patterns.iter().any(|P| glob(&P.chars().collect::<Vec<_>>(), &Name))

}

fn glob_ascii(P: &[u8], S: &[u8]) -> bool {

	let (mut Pi, mut Si, mut Star, mut Mark) = (0, 0, None, 0);
	while Si < S.len() {
		if Pi < P.len() && (P[Pi] == b'?' || P[Pi] == S[Si].to_ascii_lowercase()) {
			Pi += 1;
			Si += 1;
		} else if Pi < P.len() && P[Pi] == b'*' {
			Star = Some(Pi);
			Mark = Si;
			Pi += 1;
		} else if let Some(St) = Star {
			Pi = St + 1;
			Mark += 1;
			Si = Mark;
		} else {
			return false;
		}
	}
	while Pi < P.len() && P[Pi] == b'*' {
		Pi += 1;
	}
	Pi == P.len()

}

pub fn matches_patterns(Spec: &str, Name: &str) -> bool {

	let Name: Vec<char> = fold_case(Name).chars().collect();
	Spec.split(';').map(|P| fold_case(P.trim())).filter(|P| !P.is_empty()).any(|P| P == "*" || P == "*.*" || glob(&P.chars().collect::<Vec<_>>(), &Name))

}

fn glob(P: &[char], S: &[char]) -> bool {

	let (mut Pi, mut Si, mut Star, mut Mark) = (0, 0, None, 0);
	while Si < S.len() {
		if Pi < P.len() && (P[Pi] == '?' || P[Pi] == S[Si]) {
			Pi += 1;
			Si += 1;
		} else if Pi < P.len() && P[Pi] == '*' {
			Star = Some(Pi);
			Mark = Si;
			Pi += 1;
		} else if let Some(St) = Star {
			Pi = St + 1;
			Mark += 1;
			Si = Mark;
		} else {
			return false;
		}
	}
	while Pi < P.len() && P[Pi] == '*' {
		Pi += 1;
	}
	Pi == P.len()

}

pub fn contains_ignore_case(Haystack: &str, Needle: &str) -> bool {
	if Needle.is_ascii() && Haystack.is_ascii() {
		let n = Needle.as_bytes();
		Haystack.as_bytes().windows(n.len()).any(|W| W.eq_ignore_ascii_case(n))
	} else {
		fold_case(Haystack).contains(&fold_case(Needle))
	}
}

pub fn contains_folded(Haystack: &str, FoldedNeedle: &str) -> bool {

	if FoldedNeedle.is_empty() {
		return true;
	}
	if FoldedNeedle.is_ascii() && Haystack.is_ascii() {
		let n = FoldedNeedle.as_bytes();
		return Haystack.as_bytes().windows(n.len()).any(|W| W.eq_ignore_ascii_case(n));
	}
	thread_local! {
		static NAME: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
	}
	NAME.with(|Buf| {
		let mut Buf = Buf.borrow_mut();
		fold_case_into(Haystack, &mut Buf);
		Buf.contains(FoldedNeedle)
	})

}

pub fn fold_case(S: &str) -> String {

	let mut Out = String::new();
	fold_case_into(S, &mut Out);
	Out

}

pub fn fold_case_into(S: &str, Out: &mut String) {

	use unicode_normalization::{IsNormalized, UnicodeNormalization as _, is_nfc_quick};
	Out.clear();
	if S.is_ascii() {
		Out.push_str(S);
		Out.make_ascii_lowercase();
		return;
	}
	let Composed: std::borrow::Cow<str> = if is_nfc_quick(S.chars()) == IsNormalized::Yes { S.into() } else { S.nfc().collect::<String>().into() };
	Out.extend(
		Composed
			.chars()
			.flat_map(char::to_lowercase)
			.filter(|&C| {
				C != '\u{307}'
					&& C != '\u{0640}'
					&& !('\u{064B}'..='\u{065F}').contains(&C)
					&& C != '\u{0670}'
			})
			.map(|C| match C {
				'ı' => 'i',
				'\u{0671}' => 'ا',
				_ => C,
			}),
	);

}

pub fn fold_search(S: &str) -> String {

	if S.is_ascii() {
		return S.to_ascii_lowercase();
	}
	fold_case(S).chars().filter(|C| !unseen_mark(*C)).map(plain_letter).collect()

}

pub fn fold_search_chars(S: &str) -> Vec<char> {

	if S.is_ascii() {
		return S.bytes().map(|B| B.to_ascii_lowercase() as char).collect();
	}
	fold_case(S).chars().filter(|C| !unseen_mark(*C)).map(plain_letter).collect()

}

fn unseen_mark(C: char) -> bool {
	matches!(C, '\u{200C}'..='\u{200F}')
}

fn plain_letter(C: char) -> char {
	match C {
		'ş' => 's',
		'ğ' => 'g',
		'ü' | 'û' => 'u',
		'ö' => 'o',
		'ç' => 'c',
		'î' => 'i',
		'â' | 'á' | 'à' | 'ä' => 'a',
		'é' | 'è' | 'ê' | 'ë' => 'e',
		'أ' | 'إ' | 'آ' => 'ا',
		'ؤ' => 'و',
		'ة' => 'ه',
		'ى' | 'ئ' | '\u{06CC}' => 'ي',
		'\u{06A9}' => 'ك',
		'\u{0660}'..='\u{0669}' => char::from(b'0' + (C as u32 - 0x0660) as u8),
		'\u{06F0}'..='\u{06F9}' => char::from(b'0' + (C as u32 - 0x06F0) as u8),
		C => C,
	}
}

pub fn typeahead_row(Names: &[impl AsRef<str>], Typed: &str, From: usize) -> Option<usize> {

	let Needle = fold_case(Typed);
	let n = Names.len();
	if Needle.is_empty() || n == 0 {
		return None;
	}
	let Start = From % n;
	(0..n).map(|K| (Start + K) % n).find(|&I| fold_case(Names[I].as_ref()).starts_with(&Needle))

}

fn regex_query(Text: &str) -> Option<regex::Regex> {

	let Pattern = Text.get(..3).filter(|P| P.eq_ignore_ascii_case("re:")).map(|_| Text[3..].trim_start())?;
	if Pattern.is_empty() {
		return None;
	}
	regex::RegexBuilder::new(Pattern).case_insensitive(true).build().ok()

}

#[cfg(test)]
mod fold_tests {
	use super::*;

	#[test]
	fn turkish_matching() {

		assert!(contains_ignore_case("İşlem raporu.txt", "işlem"));
		assert!(contains_ignore_case("ılık.txt", "ilik"));
		assert!(contains_ignore_case("IMG_001.jpg", "ımg"));
		assert!(contains_ignore_case("Şeker.txt", "şek"));
		assert!(!contains_ignore_case("Şeker.txt", "sek"));

	}

	#[test]
	fn nfd_and_arabic_tashkeel_matching() {

		assert!(contains_ignore_case("cafe\u{0301}.pdf", "café"));
		assert!(contains_ignore_case("go\u{0308}ru\u{0308}ntu\u{0308}.jpg", "görüntü"));
		assert!(contains_ignore_case("ت\u{0627}\u{0654}مين_المشروع.pdf", "تأمين"));
		assert!(contains_ignore_case("بِسْمِ_اللَّهِ.pdf", "بسم الله".split_whitespace().next().unwrap()));
		assert!(contains_ignore_case("مُشْرُوعـنا.docx", "مشروعنا"));
		assert!(contains_ignore_case("ٱلْكِتَاب.pdf", "الكتاب"));

	}

	#[test]
	fn search_folding_matches_the_filter_and_plain_spellings() {

		assert!(fold_search("ٱلْكِتَاب.pdf").contains(&fold_search("الكتاب")));
		assert!(fold_search("مُشْرُوعـنا.docx").contains(&fold_search("مشروعنا")));
		assert!(fold_search("cafe\u{0301}.pdf").contains(&fold_search("cafe")));
		assert!(fold_search("Şarkı.mp3").contains(&fold_search("sarki")));
		assert!(fold_search("IŞIK.txt").contains(&fold_search("isik")));
		assert!(!contains_ignore_case("Şeker.txt", "sek"));
		for Name in ["Report (copy).DOCX", "Şarkı.mp3", "IŞIK.txt", "ٱلْكِتَاب.pdf", "cafe\u{0301}.pdf", ""] {
			assert_eq!(fold_search_chars(Name).into_iter().collect::<String>(), fold_search(Name), "{Name:?}");
		}

	}

	#[test]
	fn search_does_not_need_the_marks_nobody_sees() {

		for (Typed, Name) in [
			("میخواهم", "می\u{200C}خواهم.txt"),
			("می\u{200C}خواهم", "میخواهم.txt"),
			("کتابها", "کتاب\u{200C}ها"),
			("report 2026", "\u{200F}report\u{200E} 2026.pdf"),
		] {
			assert!(fold_search(Name).contains(&fold_search(Typed)), "{Typed} -> {Name}");
			assert_eq!(fold_search_chars(Name).into_iter().collect::<String>(), fold_search(Name), "{Name:?}");
		}
		assert_ne!(fold_case("می\u{200C}خواهم"), fold_case("میخواهم"));

	}

	#[test]
	fn search_finds_arabic_names_as_people_type_them() {

		for (Typed, Name) in [
			("احمد", "أحمد.pdf"),
			("أحمد", "احمد.pdf"),
			("ايصال الايجار", "إيصال الإيجار.pdf"),
			("اخر", "آخر تقرير.docx"),
			("مومن", "مؤمن.pdf"),
			("سوال", "سؤال.docx"),
			("رييس", "رئيس القسم.pdf"),
			("مومن", "مو\u{0654}من.pdf"),
			("فاتوره", "فاتورة.pdf"),
			("مستشفي", "مستشفى.pdf"),
			("2026", "تقرير ٢٠٢٦.pdf"),
			("٢٠٢٦", "report 2026.pdf"),
			("1405", "گزارش ۱۴۰۵.pdf"),
			("كتابي", "\u{06A9}تاب\u{06CC}.pdf"),
		] {
			assert!(fold_search(Name).contains(&fold_search(Typed)), "{Typed} -> {Name}");
		}
		assert!(!fold_search("سعد.txt").contains(&fold_search("سعيد")));
		assert!(!contains_ignore_case("أحمد.pdf", "احمد"));
		assert!(!contains_ignore_case("مؤمن.pdf", "مومن"));
		assert!(!matches_patterns("فاتوره*", "فاتورة.pdf"));

	}

	#[test]
	fn typeahead_finds_the_next_match() {

		let Names = [".orbstack", "OrbStack", "ote.txt", "Pictures"];
		assert_eq!(typeahead_row(&Names, "o", 0), Some(1));
		assert_eq!(typeahead_row(&Names, "O", 0), Some(1));
		assert_eq!(typeahead_row(&Names, "o", 2), Some(2));
		assert_eq!(typeahead_row(&Names, "o", 3), Some(1));
		assert_eq!(typeahead_row(&Names, "orb", 1), Some(1));
		assert_eq!(typeahead_row(&Names, "orbsta", 1), Some(1));
		assert_eq!(typeahead_row(&Names, "orbsz", 1), None);
		assert_eq!(typeahead_row(&Names, ".o", 0), Some(0));
		assert_eq!(typeahead_row(&Names, "z", 0), None);
		assert_eq!(typeahead_row(&Names, "", 0), None);
		assert_eq!(typeahead_row(&[] as &[&str], "o", 0), None);

	}

	#[test]
	fn typeahead_folds_case_and_script() {

		let Names = ["İşlem.txt", "ilik.txt", "cafe\u{0301}.pdf"];
		assert_eq!(typeahead_row(&Names, "iş", 0), Some(0));
		assert_eq!(typeahead_row(&Names, "ıl", 0), Some(1));
		assert_eq!(typeahead_row(&Names, "café", 0), Some(2));

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ext_parsing() {

		assert_eq!(&*Entry::new("a.TXT", EntryKind::File, 0, 0, 0, 0).ext, "txt");
		assert_eq!(&*Entry::new(".gitignore", EntryKind::File, 0, 0, 0, 0).ext, "");
		assert_eq!(&*Entry::new("noext", EntryKind::File, 0, 0, 0, 0).ext, "");
		assert_eq!(&*Entry::new("trailing.", EntryKind::File, 0, 0, 0, 0).ext, "");
		assert_eq!(&*Entry::new("dir.d", EntryKind::Dir, 0, 0, 0, 0).ext, "");
		assert_eq!(Entry::new("photo.jpeg", EntryKind::File, 0, 0, 0, 0).stem_len(), 5);
		let E = Entry::new("x.İİİ", EntryKind::File, 0, 0, 0, 0);
		assert_eq!(&E.name[..E.stem_len()], "x");
		let K = Entry::new("a.\u{212A}", EntryKind::File, 0, 0, 0, 0);
		assert_eq!(&K.name[..K.stem_len()], "a");

	}

	#[test]
	fn a_dialog_type_filter_keeps_shortcuts() {

		let Link = Entry::new("Projeler.lnk", EntryKind::File, 0, 0, 0, 0);
		let Other = Entry::new("a.rs", EntryKind::File, 0, 0, 0, 0);
		let F = Filter { patterns: "*.txt".into(), ..Default::default() };
		assert!(F.accepts(&Link));
		assert!(!F.accepts(&Other));
		let Folders = Filter { folders_only: true, ..Default::default() };
		assert!(!Folders.accepts(&Link));

	}

	#[test]
	fn filter_hidden_and_query() {

		let Hidden = Entry::new("h", EntryKind::File, 0, 0, 0, attrs::HIDDEN);
		let Normal = Entry::new("Rapor.pdf", EntryKind::File, 0, 0, 0, 0);
		let F = Filter::default();
		assert!(!F.accepts(&Hidden));
		assert!(F.accepts(&Normal));
		assert!(matches_patterns("*.txt;*.MD", "Notlar.md") && !matches_patterns("*.txt", "a.rs") && matches_patterns("*.*", "README"));
		assert!(matches_patterns("rapor-??.pdf", "RAPOR-01.pdf") && !matches_patterns("rapor-??.pdf", "rapor-1.pdf"));
		let F = Filter { query: "rap".into(), show_hidden: true, ..Default::default() };
		assert!(F.accepts(&Normal));
		assert!(!F.accepts(&Hidden));
		assert!(contains_ignore_case("Çalışma", "çalış"));
		for (H, n) in [
			("İşlem raporu.txt", "işlem"), ("ılık.txt", "ilik"), ("IMG_001.jpg", "ımg"), ("Şeker.txt", "şek"), ("Şeker.txt", "sek"),
			("cafe\u{0301}.pdf", "café"), ("مُشْرُوعـنا.docx", "مشروعنا"), ("Report.PDF", "port"), ("Report.PDF", "PORT"), ("Çalışma", "A"),
			("ılık", "I"), ("abc", "\u{307}"), ("abc", "x"), ("", "a"), ("Rapor Şubat.PDF", "ş"), ("Rapor Şubat.PDF", "S"),
		] {
			assert_eq!(contains_folded(H, &fold_case(n)), contains_ignore_case(H, n), "{H:?} / {n:?}");
		}
		assert!(contains_folded("abc", ""), "an empty needle finds everything");
		let mut Buf = String::from("old");
		fold_case_into("ÇALIŞ", &mut Buf);
		assert_eq!(Buf, fold_case("ÇALIŞ"));

	}

	#[test]
	fn files_named_in_the_list_are_left_out_and_folders_never() {

		let F = Filter { show_hidden: true, show_system: true, hide_names: name_patterns(" ZZZZZ*.doc ;!!!!!*;; *; *.*;??"), ..Default::default() };
		assert_eq!(F.hide_names, ["zzzzz*.doc", "!!!!!*"], "a pattern for every name would empty the folder");
		let file = |n: &str| Entry::new(n, EntryKind::File, 0, 0, 0, 0);
		assert!(!F.accepts(&file("zzzzz1757762254.DOC")) && !F.accepts(&file("!!!!!776999041.doc")));
		assert!(F.accepts(&file("ZZZZZ.txt")) && F.accepts(&file("plan.doc")));
		assert!(F.accepts(&Entry::new("!!!!!folder", EntryKind::Dir, 0, 0, 0, 0)), "what is in a folder stays within reach");

	}

	#[test]
	fn a_prepared_filter_matches_accepts_for_every_kind_of_filter() {

		let mut Labeled = Entry::new("Down", EntryKind::Dir, 0, 0, 0, 0);
		Labeled.label = Some("İndirilenler".into());
		let Entries = [
			Entry::new("Rapor Şubat.PDF", EntryKind::File, 0, 0, 0, 0),
			Entry::new("notes-1.txt", EntryKind::File, 0, 0, 0, 0),
			Entry::new("Çalışma.docx", EntryKind::File, 0, 0, 0, 0),
			Entry::new("IMG_000123.JPG", EntryKind::File, 0, 0, 0, 0),
			Entry::new("Projeler.lnk", EntryKind::File, 0, 0, 0, 0),
			Entry::new("hidden.txt", EntryKind::File, 0, 0, 0, attrs::HIDDEN),
			Entry::new("system.dat", EntryKind::File, 0, 0, 0, attrs::SYSTEM | attrs::HIDDEN),
			Entry::new(".dotfile", EntryKind::File, 0, 0, 0, 0),
			Entry::new("folder", EntryKind::Dir, 0, 0, 0, 0),
			Labeled,
		];
		let Filters = [
			Filter::default(),
			Filter { show_hidden: true, show_system: true, dot_hidden: true, ..Default::default() },
			Filter { show_hidden: true, ..Default::default() },
			Filter { show_system: true, ..Default::default() },
			Filter { hide_names: name_patterns("rapor*;*.TXT"), ..Default::default() },
			Filter { query: "rapor".into(), ..Default::default() },
			Filter { query: "ŞUBAT".into(), ..Default::default() },
			Filter { query: "çalış".into(), ..Default::default() },
			Filter { query: "indir".into(), ..Default::default() },
			Filter { query: "İndir".into(), ..Default::default() },
			Filter { query: "*.pdf".into(), ..Default::default() },
			Filter { query: "rap?r*".into(), ..Default::default() },
			Filter { query: "ext:pdf".into(), ..Default::default() },
			Filter { query: "notes ext:txt".into(), ..Default::default() },
			Filter { query: r"re:^rapor-\d+\.pdf$".into(), ..Default::default() },
			Filter { query: r"re:^rapor.*;*.docx".into(), ..Default::default() },
			Filter { patterns: "*.txt;*.MD".into(), ..Default::default() },
			Filter { patterns: "*".into(), ..Default::default() },
			Filter { patterns: ";".into(), ..Default::default() },
			Filter { patterns: "*.txt".into(), folders_only: true, ..Default::default() },
			Filter { folders_only: true, ..Default::default() },
			Filter { picks: Picks { exts: ["pdf".to_string(), "jpg".into()].into(), ..Default::default() }, ..Default::default() },
			Filter { picks: Picks { since_ms: Some(1), ..Default::default() }, ..Default::default() },
			Filter { picks: Picks { sizes: Some((1, 10)), ..Default::default() }, ..Default::default() },
			Filter { picks: Picks { tagged: Some(Tagged::Names(std::sync::Arc::new(["notes-1.txt".to_string()].into()))), ..Default::default() }, ..Default::default() },
		];
		for F in &Filters {
			let Plan = F.prepare();
			for E in &Entries {
				assert_eq!(Plan.accepts(E), F.accepts(E), "filter {F:?} entry {:?}", E.name);
			}
		}

	}

	#[test]
	fn the_strips_choices_narrow_the_list_itself() {

		let Entries = [
			Entry::new("old.wav", EntryKind::File, 5, 10, 0, 0),
			Entry::new("new.wav", EntryKind::File, 500, 90, 0, 0),
			Entry::new("new.png", EntryKind::File, 5, 90, 0, 0),
			Entry::new("folder", EntryKind::Dir, 0, 0, 0, 0),
		];
		let Kept = |Picks: Picks| Filter { picks: Picks, ..Default::default() }.filter_indices(&Entries, &[0, 1, 2, 3]);
		assert_eq!(Kept(Picks::default()), [0, 1, 2, 3]);
		assert_eq!(Kept(Picks { exts: ["wav".to_string()].into(), ..Default::default() }), [0, 1, 3]);
		assert_eq!(Kept(Picks { since_ms: Some(50), ..Default::default() }), [1, 2, 3]);
		assert_eq!(Kept(Picks { sizes: Some((0, 100)), ..Default::default() }), [0, 2, 3]);
		let Tagged = Some(Tagged::Names(std::sync::Arc::new(["new.png".to_string()].into())));
		assert_eq!(Kept(Picks { tagged: Tagged, ..Default::default() }), [2, 3]);

	}

	#[test]
	fn filtering_indices_keeps_the_order_and_matches_accepts() {

		let mut Entries = Vec::with_capacity(15_000);
		for I in 0..15_000 {
			let Name = match I % 5 {
				0 => format!("Rapor Şubat {I}.PDF"),
				1 => format!("IMG_{I:06}.JPG"),
				2 => format!("notes-{}-{I}.txt", I * 7 % 997),
				3 => format!("Çalışma_{I}.docx"),
				_ => format!("Photo {I}.png"),
			};
			Entries.push(Entry::new(&Name, EntryKind::File, 0, 0, 0, 0));
		}
		let All: Vec<u32> = (0..Entries.len() as u32).collect();
		let Base = Filter { show_hidden: true, show_system: true, ..Filter::default() };
		for Query in ["ş", "rapor", "çalış", "IMG_00", "ext:pdf", "*.png", ""] {
			let F = Filter { query: Query.into(), ..Base.clone() };
			let Fast = F.filter_indices(&Entries, &All);
			let Expected: Vec<u32> = All.iter().copied().filter(|&I| F.accepts(&Entries[I as usize])).collect();
			assert_eq!(Fast, Expected, "query {Query:?}");
		}
		let Dialog = Filter { patterns: "*.pdf;*.png".into(), show_hidden: true, ..Filter::default() };
		let Fast = Dialog.filter_indices(&Entries, &All);
		let Expected: Vec<u32> = All.iter().copied().filter(|&I| Dialog.accepts(&Entries[I as usize])).collect();
		assert_eq!(Fast, Expected);

	}

	#[test]
	fn a_query_with_a_star_is_a_pattern() {

		let Pdf = Entry::new("Rapor.PDF", EntryKind::File, 0, 0, 0, 0);
		let Txt = Entry::new("pdf notes.txt", EntryKind::File, 0, 0, 0, 0);
		let F = Filter { query: "*.pdf".into(), ..Default::default() };
		assert!(F.accepts(&Pdf) && !F.accepts(&Txt));
		let F = Filter { query: "rap?r*".into(), ..Default::default() };
		assert!(F.accepts(&Pdf) && !F.accepts(&Txt));
		let F = Filter { query: "pdf".into(), ..Default::default() };
		assert!(F.accepts(&Pdf) && F.accepts(&Txt));
		let F = Filter { query: "ext:pdf".into(), ..Default::default() };
		assert!(F.accepts(&Pdf) && !F.accepts(&Txt));
		let F = Filter { query: "notes ext:txt,md".into(), ..Default::default() };
		assert!(F.accepts(&Txt) && !F.accepts(&Pdf));
		let F = Filter { query: "rapor ext:txt".into(), ..Default::default() };
		assert!(!F.accepts(&Txt) && !F.accepts(&Pdf));

	}

	#[test]
	#[ignore]
	fn view_cost_filter_of_100000_entries() {

		let Names: Vec<String> = (0..100_000)
			.map(|I| match I % 5 {
				0 => format!("Rapor Şubat {I}.PDF"),
				1 => format!("IMG_{I:06}.JPG"),
				2 => format!("notes-{}-{I}.txt", I * 7 % 997),
				3 => format!("Çalışma_{I}.docx"),
				_ => format!("Photo {I}.png"),
			})
			.collect();
		let Entries: Vec<Entry> = Names.iter().map(|n| Entry::new(n, EntryKind::File, 0, 0, 0, 0)).collect();
		let All: Vec<u32> = (0..Entries.len() as u32).collect();
		let Base = Filter { show_hidden: true, show_system: true, ..Filter::default() };
		for Q in ["ş", "rapor", "çalış", "IMG_00"] {
			let F = Filter { query: Q.into(), ..Base.clone() };
			let T = std::time::Instant::now();
			let Kept: Vec<u32> = All.iter().copied().filter(|&I| F.accepts(&Entries[I as usize])).collect();
			println!("filter {Q:?} with accepts: {:?} ({} kept)", T.elapsed(), Kept.len());
			let T = std::time::Instant::now();
			let Kept = F.filter_indices(&Entries, &All);
			println!("filter {Q:?} with filter_indices: {:?} ({} kept)", T.elapsed(), Kept.len());
		}

	}
}

#[cfg(test)]
mod regex_filter_tests {
	use super::*;

	fn file(Name: &str) -> Entry {
		Entry::new(Name, EntryKind::File, 0, 0, 0, 0)
	}

	#[test]
	fn a_regex_after_re_is_matched_as_one() {

		let F = Filter { query: r"re:^rapor-\d+\.pdf$".into(), ..Default::default() };
		assert!(F.accepts(&file("rapor-12.pdf")));
		assert!(!F.accepts(&file("xrapor-12.pdf")), "the ^ is an anchor, not a character to find");
		assert!(!F.accepts(&file("rapor-x.pdf")));
		assert!(Filter { query: "RE:^readme".into(), ..Default::default() }.accepts(&file("README.md")));
		let G = Filter { query: "re:^a ext:pdf".into(), ..Default::default() };
		assert!(G.accepts(&file("a.pdf")) && !G.accepts(&file("a.txt")) && !G.accepts(&file("b.pdf")));

	}

	#[test]
	fn a_regex_and_a_pattern_can_be_asked_for_together() {

		let F = Filter { query: r"re:^rapor-\d+\.pdf$;*.md".into(), ..Default::default() };
		assert!(F.accepts(&file("rapor-12.pdf")), "the regex condition");
		assert!(F.accepts(&file("notes.md")), "the pattern beside it");
		assert!(!F.accepts(&file("notes.txt")));

	}

	#[test]
	fn an_empty_or_broken_expression_stays_plain_text() {

		assert!(Filter { query: "re:[".into(), ..Default::default() }.accepts(&file("re:[ notes.txt")));
		assert!(Filter { query: "re:".into(), ..Default::default() }.accepts(&file("re: notes.txt")));
		assert!(Filter { query: "notes".into(), ..Default::default() }.accepts(&file("my notes.txt")));

	}

	#[test]
	fn each_new_filter_text_is_matched_as_itself() {

		for I in 0..100 {
			let F = Filter { query: format!("re:^n{I}$"), ..Default::default() };
			assert!(F.accepts(&file(&format!("N{I}"))) && !F.accepts(&file(&format!("n{I}x"))), "{I}");
		}
		let Names = ["Rapor-12.PDF", "notes.md", "işlem.txt", "a;b.txt"];
		let Kept = |Q: &str| Names.iter().map(|n| Filter { query: Q.into(), ..Default::default() }.accepts(&file(n))).collect::<Vec<_>>();
		assert_eq!(Kept("*.pdf"), [true, false, false, false]);
		assert_eq!(Kept("r?por*"), [true, false, false, false]);
		assert_eq!(Kept("İŞ*.TXT"), [false, false, true, false]);
		assert_eq!(Kept("*.md;*.txt"), [false, true, true, true]);
		assert_eq!(Kept("a;b"), [false, false, false, true]);
		assert_eq!(Kept("re:^n;*.pdf"), [true, true, false, false]);
		assert_eq!(Kept("*.pdf"), [true, false, false, false]);
		assert_eq!(Kept("ext:txt"), [false, false, true, true]);
		assert_eq!(Kept("*"), [true, true, true, true]);

	}
}

fn shared_ext(Raw: &str) -> Arc<str> {

	use std::cell::RefCell;
	use std::collections::HashMap;
	thread_local! {
		static EXTS: RefCell<HashMap<Box<str>, Arc<str>>> = RefCell::new(HashMap::new());
	}
	let Lower;
	let Key: &str = if Raw.bytes().any(|B| B.is_ascii_uppercase()) || !Raw.is_ascii() {
		Lower = Raw.to_lowercase();
		&Lower
	} else {
		Raw
	};
	EXTS.with(|M| {
		let mut M = M.borrow_mut();
		if let Some(A) = M.get(Key) {
			return A.clone();
		}
		let A: Arc<str> = Key.into();
		if M.len() < 4096 {
			M.insert(Key.into(), A.clone());
		}
		A
	})

}

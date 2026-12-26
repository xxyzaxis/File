pub(crate) fn fold(S: &str) -> Vec<char> {
	fw_core::entry::fold_search_chars(S)
}

pub enum Matcher {
	All,
	Substr {
		chars: Vec<char>,
		ascii: Option<Vec<u8>>,
	},
	Glob {
		chars: Vec<char>,
		ascii: Option<Vec<u8>>,
	},
	Ext(Box<Matcher>, fw_core::namefilter::NameFilter),
}

impl Matcher {
	pub fn new(Pattern: &str) -> Self {

		if fw_core::namefilter::has_ext_word(Pattern) {
			let F = fw_core::namefilter::parse(Pattern);
			return Matcher::Ext(Box::new(Matcher::new(&F.name)), F);
		}
		let Chars = fold(Pattern.trim());
		if Chars.is_empty() {
			Matcher::All
		} else {
			let Ascii = Chars.iter().all(|C| C.is_ascii()).then(|| Chars.iter().map(|&C| C as u8).collect());
			if Chars.iter().any(|&C| C == '*' || C == '?') {
				Matcher::Glob { chars: Chars, ascii: Ascii }
			} else {
				Matcher::Substr { chars: Chars, ascii: Ascii }
			}
		}

	}

	pub fn is_match(&self, Name: &str) -> bool {
		match self {
			Matcher::All => true,
			Matcher::Substr { chars: Chars, ascii: Ascii } => {
				if Name.is_ascii() {
					return match Ascii {
						Some(P) => contains_ascii_lower(Name.as_bytes(), P),
						None => false,
					};
				}
				let N = fold(Name);
				N.len() >= Chars.len() && N.windows(Chars.len()).any(|W| W == Chars.as_slice())
			}
			Matcher::Glob { chars: Chars, ascii: Ascii } => {
				if Name.is_ascii() {
					return match Ascii {
						Some(P) => glob_match_ascii(P, Name.as_bytes()),
						None => false,
					};
				}
				glob_match(Chars, &fold(Name))
			}
			Matcher::Ext(M, F) => F.ext_ok(Name) && M.is_match(Name),
		}
	}
}

fn contains_ascii_lower(Haystack: &[u8], Needle: &[u8]) -> bool {

	let Some((&First, Rest)) = Needle.split_first() else {
		return true;
	};
	if Haystack.len() < Needle.len() {
		return false;
	}
	let FirstUpper = First.to_ascii_uppercase();
	let End = Haystack.len() - Rest.len();
	for I in 0..End {
		let B = Haystack[I];
		if (B == First || B == FirstUpper) && Haystack[I + 1..I + 1 + Rest.len()].eq_ignore_ascii_case(Rest) {
			return true;
		}
	}
	false

}

fn glob_match_ascii(P: &[u8], N: &[u8]) -> bool {

	let (mut Pi, mut Ni) = (0, 0);
	let (mut Star, mut Mark) = (usize::MAX, 0);
	while Ni < N.len() {
		if Pi < P.len() && P[Pi] == b'*' {
			Star = Pi;
			Mark = Ni;
			Pi += 1;
		} else if Pi < P.len() && (P[Pi] == b'?' || P[Pi] == N[Ni].to_ascii_lowercase()) {
			Pi += 1;
			Ni += 1;
		} else if Star != usize::MAX {
			Pi = Star + 1;
			Mark += 1;
			Ni = Mark;
		} else {
			return false;
		}
	}
	while Pi < P.len() && P[Pi] == b'*' {
		Pi += 1;
	}
	Pi == P.len()

}

pub(crate) fn glob_match(P: &[char], N: &[char]) -> bool {

	let (mut Pi, mut Ni) = (0, 0);
	let (mut Star, mut Mark) = (usize::MAX, 0);
	while Ni < N.len() {
		if Pi < P.len() && P[Pi] == '*' {
			Star = Pi;
			Mark = Ni;
			Pi += 1;
		} else if Pi < P.len() && (P[Pi] == '?' || P[Pi] == N[Ni]) {
			Pi += 1;
			Ni += 1;
		} else if Star != usize::MAX {
			Pi = Star + 1;
			Mark += 1;
			Ni = Mark;
		} else {
			return false;
		}
	}
	while Pi < P.len() && P[Pi] == '*' {
		Pi += 1;
	}
	Pi == P.len()

}

#[cfg(test)]
mod tests {
	use super::*;

	fn reference_is_match(Pattern: &str, Name: &str) -> bool {

		if fw_core::namefilter::has_ext_word(Pattern) {
			let F = fw_core::namefilter::parse(Pattern);
			return F.ext_ok(Name) && reference_is_match(&F.name, Name);
		}
		let P = fold(Pattern.trim());
		if P.is_empty() {
			return true;
		}
		let N = fold(Name);
		if P.iter().any(|&C| C == '*' || C == '?') {
			glob_match(&P, &N)
		} else {
			N.len() >= P.len() && N.windows(P.len()).any(|W| W == P.as_slice())
		}

	}

	#[test]
	fn fast_ascii_path_matches_unicode_reference_across_all_scripts() {

		let Patterns = [
			"",
			"   ",
			"\u{200C}",
			"r",
			"report",
			"REPORT",
			"quarterly-report-0999",
			"[draft]",
			"*.txt",
			"*report*.pdf",
			"report?.txt",
			"a*b*c",
			"*",
			"?",
			"???",
			"istanbul",
			"İSTANBUL",
			"sarki",
			"ÖĞRENCİ",
			"*cocuk*",
			"IŞIK",
			"ılık",
			"احمد",
			"أحمد",
			"تقرير 2026",
			"اح*.txt",
			"الكتاب",
			"مومن",
			"فاتوره",
			"میخواهم",
			"می\u{200C}خواهم",
			"می*م.txt",
			"کتابها",
			"report 2026",
			"cafe",
			"café",
			"ext:pdf",
			"-ext:lnk",
			"report ext:pdf,docx",
			"*.pdf ext:pdf",
			"sarki ext:mp3",
			"میخواهم ext:txt",
			"احمد ext:pdf,txt",
		];
		let Names = [
			"",
			"x",
			"abc",
			"aXXbYYc",
			"aXXbYY",
			"Report.TXT",
			"report2.txt",
			"invoice-quarterly-report-099900.pdf",
			"[DRAFT]_notes.docx",
			"{draft}_notes.docx",
			"Chrome.LNK",
			"İstanbul.txt",
			"Şarkı listesi.mp3",
			"ogrenci.xlsx",
			"Çocuk.jpg",
			"saray.txt",
			"isik.txt",
			"IŞIK.txt",
			"ILIK.txt",
			"أحمد.txt",
			"احمد.pdf",
			"تقرير ٢٠٢٦.txt",
			"ٱلْكِتَاب.pdf",
			"مؤمن.pdf",
			"فاتورة.pdf",
			"می\u{200C}خواهم.txt",
			"میخواهم.txt",
			"کتاب\u{200C}ها",
			"\u{200F}report\u{200E} 2026.pdf",
			"cafe\u{0301}.pdf",
		];
		for Pat in Patterns {
			let M = Matcher::new(Pat);
			for Name in Names {
				assert_eq!(
					M.is_match(Name),
					reference_is_match(Pat, Name),
					"mismatch for pattern={Pat:?} name={Name:?}",
				);
			}
		}

	}
}

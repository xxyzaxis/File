pub const NORMAL_LINES: usize = 2;
pub const FOCUSED_LINES: usize = 8;

const ELLIPSIS: char = '…';

fn breaks_after(C: char) -> bool {
	matches!(C, ' ' | '-' | '_' | '.' | '(' | '[' | ',' | '+' | '&')
}

fn longest_prefix(S: &str, MaxW: f32, Measure: &dyn Fn(&str) -> f32) -> usize {

	let Ends: Vec<usize> = S.char_indices().map(|(I, C)| I + C.len_utf8()).collect();
	let (mut Lo, mut Hi) = (1usize, Ends.len());
	if Hi == 0 {
		return 0;
	}
	if Measure(&S[..Ends[0]]) > MaxW {
		return Ends[0];
	}
	while Lo < Hi {
		let Mid = (Lo + Hi).div_ceil(2);
		if Measure(&S[..Ends[Mid - 1]]) <= MaxW {
			Lo = Mid;
		} else {
			Hi = Mid - 1;
		}
	}
	Ends[Lo - 1]

}

pub fn middle_ellipsis(Text: &str, MaxW: f32, Measure: &dyn Fn(&str) -> f32) -> String {

	if Measure(Text) <= MaxW {
		return Text.to_string();
	}
	let Chars: Vec<(usize, char)> = Text.char_indices().collect();
	let N = Chars.len();
	let TailChars = match Text.rfind('.') {
		Some(Dot) if Dot > 0 && Text[Dot..].chars().count() <= 9 => Text[Dot..].chars().count() + 3,
		_ => 4,
	};
	let mut TailN = TailChars.min(N.saturating_sub(1)).max(1);
	loop {
		let Tail = &Text[Chars[N - TailN].0..];
		let Fits = |HeadN: usize| {
			let Head = &Text[..if HeadN == 0 { 0 } else { Chars[HeadN - 1].0 + Chars[HeadN - 1].1.len_utf8() }];
			Measure(&format!("{Head}{ELLIPSIS}{Tail}")) <= MaxW
		};
		if Fits(1) || TailN == 1 {
			let MaxHead = N - TailN;
			let (mut Lo, mut Hi) = (0usize, MaxHead);
			while Lo < Hi {
				let Mid = (Lo + Hi).div_ceil(2);
				if Fits(Mid) {
					Lo = Mid;
				} else {
					Hi = Mid - 1;
				}
			}
			let HeadEnd = if Lo == 0 { 0 } else { Chars[Lo - 1].0 + Chars[Lo - 1].1.len_utf8() };
			let Head = Text[..HeadEnd].trim_end();
			return format!("{Head}{ELLIPSIS}{Tail}");
		}
		TailN -= 1;
	}

}

fn line_end(Text: &str, MaxW: f32, Measure: &dyn Fn(&str) -> f32) -> usize {

	let Fit = longest_prefix(Text, MaxW, Measure);
	let Allowed = |P: usize| {
		Text.is_char_boundary(P) && P > 0 && P < Text.len() && (Text[..P].chars().next_back().is_some_and(breaks_after) || Text[P..].starts_with(' '))
	};
	(1..=Fit).rev().find(|&P| Allowed(P)).filter(|&P| Measure(Text[..P].trim_end()) * 3.0 >= MaxW).unwrap_or(Fit)

}

fn avoid_orphan(Rest: &str, Cut: usize, MaxW: f32, Measure: &dyn Fn(&str) -> f32) -> usize {

	let Tail = Rest[Cut..].trim_start();
	let N = Tail.chars().count();
	if N == 0 || N > 3usize {
		return Cut;
	}
	let Allowed = |P: usize| {
		Rest.is_char_boundary(P) && P > 0 && P < Cut && (Rest[..P].chars().next_back().is_some_and(breaks_after) || Rest[P..].starts_with(' '))
	};
	if let Some(P) = (1..Cut).rev().find(|&P| Allowed(P) && !Rest[..P].trim().is_empty() && Measure(Rest[P..].trim()) <= MaxW) {
		return P;
	}
	let Ends: Vec<usize> = Rest.char_indices().map(|(I, _)| I).collect();
	let Total = Ends.len();
	let Keep = Total.saturating_sub(3usize + 1);
	if Keep > 3usize { Ends[Keep] } else { Cut }

}

pub fn wrap_with_slack(Text: &str, MaxW: f32, OneLineW: f32, Limit: usize, Measure: &dyn Fn(&str) -> f32) -> Vec<String> {

	let T = Text.trim();
	if Measure(T) <= OneLineW.max(MaxW) {
		return vec![T.to_string()];
	}
	wrap(Text, MaxW, Limit, Measure)

}

pub fn wrap(Text: &str, MaxW: f32, Limit: usize, Measure: &dyn Fn(&str) -> f32) -> Vec<String> {

	let mut Rest = Text.trim();
	let mut Lines = Vec::new();
	for Line in 1..=Limit {
		if Line == Limit {
			Lines.push(middle_ellipsis(Rest, MaxW, Measure));
			break;
		}
		if Rest.is_empty() || Measure(Rest) <= MaxW {
			Lines.push(Rest.to_string());
			break;
		}
		let Cut = avoid_orphan(Rest, line_end(Rest, MaxW, Measure), MaxW, Measure);
		Lines.push(Rest[..Cut].trim_end().to_string());
		Rest = Rest[Cut..].trim_start();
		if Rest.is_empty() {
			break;
		}
	}
	Lines

}

#[cfg(test)]
mod tests {
	use super::*;

	fn unit(S: &str) -> f32 {
		S.chars().count() as f32
	}
	fn varied(S: &str) -> f32 {
		S.chars().map(|C| if "il. ".contains(C) { 0.5 } else if "WM".contains(C) { 1.5 } else { 1.0 }).sum()
	}

	#[test]
	fn a_no_break_space_is_not_a_place_to_break() {

		let L = wrap("Geri\u{a0}Dönüşüm Kutusu", 11.0, NORMAL_LINES, &unit);
		assert_eq!(L, ["Geri\u{a0}Dönüşü", "m Kutusu"]);
		let L = wrap("Geri Dönüşüm Kutusu", 11.0, NORMAL_LINES, &unit);
		assert_eq!(L[0], "Geri");
		assert!(L[1].contains('…') && unit(&L[1]) <= 11.0, "{L:?}");
		let L = wrap("Ultimate Vocal Remover", 11.0, NORMAL_LINES, &unit);
		assert_eq!(L[0], "Ultimate");
		let L = wrap("Google Chrome", 11.0, NORMAL_LINES, &unit);
		assert_eq!(L, ["Google", "Chrome"]);

	}

	#[test]
	fn three_characters_or_fewer_never_go_down_alone() {

		assert_eq!(wrap("Bu bilgisayar", 12.0, NORMAL_LINES, &unit), ["Bu", "bilgisayar"]);
		assert_eq!(wrap("abcdefghijklm", 12.0, NORMAL_LINES, &unit), ["abcdefghi", "jklm"]);
		assert_eq!(wrap("abcdefghijklmn", 12.0, NORMAL_LINES, &unit), ["abcdefghij", "klmn"]);
		assert_eq!(wrap("abcdefghijklmnop", 12.0, NORMAL_LINES, &unit), ["abcdefghijkl", "mnop"]);
		for Name in ["Bu bilgisayar", "abcdefghijklm", "Belgeler ve dosyalar.txt"] {
			let Lines = wrap(Name, 12.0, FOCUSED_LINES, &unit);
			assert!(Lines.len() == 1 || Lines.last().unwrap().chars().count() > 3, "{Lines:?}");
		}

	}

	#[test]
	fn a_name_a_little_too_wide_keeps_one_line_within_the_slack() {

		assert_eq!(wrap_with_slack("Bu bilgisayar", 12.0, 14.0, NORMAL_LINES, &unit), ["Bu bilgisayar"]);
		assert_eq!(wrap_with_slack("Bu bilgisayar", 12.0, 12.5, NORMAL_LINES, &unit), ["Bu", "bilgisayar"]);
		assert_eq!(wrap_with_slack("Notes.txt", 12.0, 12.0, NORMAL_LINES, &unit), ["Notes.txt"]);

	}

	#[test]
	fn a_short_name_is_one_line() {
		for Limit in [NORMAL_LINES, FOCUSED_LINES] {
			assert_eq!(wrap("Notes.txt", 10.0, Limit, &unit), ["Notes.txt"]);
			assert_eq!(wrap("  padded  ", 10.0, Limit, &unit), ["padded"]);
			assert_eq!(wrap("", 10.0, Limit, &unit), [""]);
		}
	}

	#[test]
	fn focus_reveals_the_rest_at_the_same_width() {

		let Name = "Quarterly report final version.txt";
		assert!(wrap(Name, 12.0, NORMAL_LINES, &unit)[1].contains('…'));
		assert_eq!(wrap(Name, 12.0, FOCUSED_LINES, &unit), ["Quarterly", "report final", "version.txt"]);
		let Run = "ğüşiöç".repeat(FOCUSED_LINES);
		let Lines = wrap(&Run, 6.0, FOCUSED_LINES, &unit);
		assert_eq!(Lines.len(), FOCUSED_LINES);
		assert_eq!(Lines.concat(), Run);

	}

	#[test]
	fn only_the_last_allowed_line_loses_its_middle() {

		let Name = format!("{}.txt", "x".repeat(100));
		for Limit in [1, NORMAL_LINES, 4, FOCUSED_LINES] {
			let Lines = wrap(&Name, 10.0, Limit, &unit);
			assert_eq!(Lines.len(), Limit);
			assert!(Lines[..Limit - 1].iter().all(|s| s == "xxxxxxxxxx"));
			let Last = &Lines[Limit - 1];
			assert!(Last.contains('…') && Last.ends_with(".txt") && unit(Last) <= 10.0);
		}

	}

	#[test]
	fn a_long_name_breaks_at_a_space_and_the_second_line_is_the_rest() {

		let L = wrap("Quarterly report final", 12.0, NORMAL_LINES, &unit);
		assert_eq!(L, ["Quarterly", "report final"]);
		let L = wrap("aaaaaaaaaa bbbbbbbbbb", 10.0, NORMAL_LINES, &unit);
		assert_eq!(L, ["aaaaaaaaaa", "bbbbbbbbbb"]);

	}

	#[test]
	fn a_name_without_a_break_is_cut_where_it_stops_fitting() {

		let L = wrap("abcdefghijklmnopqrstuvwxyz", 10.0, NORMAL_LINES, &unit);
		assert_eq!(L[0], "abcdefghij");
		let Second = &L[1];
		assert!(unit(Second) <= 10.0, "{Second}");
		assert!(Second.contains('…') && Second.ends_with("wxyz"), "{Second}");
		assert!(Second.starts_with('k'), "{Second}");

	}

	#[test]
	fn the_extension_and_a_few_characters_before_it_stay_visible() {

		let L = wrap("2026-11-12 holiday photos from the coast (final edit v3).jpeg", 20.0, NORMAL_LINES, &unit);
		let Second = &L[1];
		assert!(unit(Second) <= 20.0, "{Second}");
		assert!(Second.ends_with("v3).jpeg") || Second.ends_with("3).jpeg"), "{Second}");
		assert!(Second.contains('…'));
		assert!(unit(&L[0]) <= 20.0, "{}", L[0]);

	}

	#[test]
	fn a_very_narrow_label_still_gives_something_that_fits() {
		for w in [1.0f32, 2.0, 3.0, 5.0] {
			let L = wrap("some_long_file_name.final.tar.gz", w, NORMAL_LINES, &unit);
			assert!(unit(&L[0]) <= w.max(1.0), "{w}: {}", L[0]);
			if let Some(S) = L.get(1) {
				assert!(unit(S) <= w.max(1.0) + 1.0, "{w}: {S}");
			}
		}
	}

	#[test]
	fn it_works_with_characters_of_different_widths_and_multibyte_text() {

		let L = wrap("WWWWWWWWWW iiiiiiiiii", 8.0, NORMAL_LINES, &varied);
		assert!(varied(&L[0]) <= 8.0, "{}", L[0]);
		let L = wrap("Çok uzun bir Türkçe dosya adı örneği.docx", 12.0, NORMAL_LINES, &unit);
		assert!(unit(&L[0]) <= 12.0);
		let Second = &L[1];
		assert!(unit(Second) <= 12.0 && Second.ends_with(".docx"), "{Second}");
		let L = wrap("ğüşiöçĞÜŞİÖÇğüşiöçĞÜŞİÖÇ", 7.0, NORMAL_LINES, &unit);
		assert_eq!(L[0].chars().count(), 7);

	}

	#[test]
	fn the_middle_ellipsis_alone() {

		assert_eq!(middle_ellipsis("short.txt", 20.0, &unit), "short.txt");
		let M = middle_ellipsis("abcdefghijklmnopqrstuvwxyz.txt", 12.0, &unit);
		assert!(unit(&M) <= 12.0 && M.ends_with("xyz.txt") && M.starts_with("abc"), "{M}");
		let M = middle_ellipsis("abcdefghijklmnopqrstuvwxyz", 9.0, &unit);
		assert_eq!(unit(&M), 9.0);
		assert!(M.ends_with("wxyz"), "{M}");

	}
}

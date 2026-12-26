use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub fn fold(Text: &str) -> String {

	let mut Out = String::with_capacity(Text.len());
	let mut Boundary = false;
	for C in Text.nfkd().flat_map(char::to_lowercase) {
		match C {
			'\u{300}'..='\u{36f}' | '\u{591}'..='\u{5bd}' | '\u{64b}'..='\u{65f}' | '\u{fe0f}' => continue,
			'\u{200c}' | '\u{200d}' => {}
			_ if C.is_alphanumeric() || is_combining_mark(C) => {}
			_ => {
				Boundary = !Out.is_empty();
				continue;
			}
		}
		if Boundary {
			Out.push(' ');
			Boundary = false;
		}
		match C {
			'ß' => Out.push_str("ss"),
			'ı' => Out.push('i'),
			'ς' => Out.push('σ'),
			'ł' => Out.push('l'),
			'ø' => Out.push('o'),
			'đ' => Out.push('d'),
			'æ' => Out.push_str("ae"),
			'œ' => Out.push_str("oe"),
			_ => Out.push(C),
		}
	}
	Out

}

pub fn compose(Accent: char, Next: &str) -> String {

	if Next == " " {
		return Accent.to_string();
	}
	let Mark = match Accent {
		'\u{60}' => '\u{300}',
		'´' | '\'' => '\u{301}',
		'^' => '\u{302}',
		'~' => '\u{303}',
		'¯' => '\u{304}',
		'˘' => '\u{306}',
		'˙' => '\u{307}',
		'¨' | '"' => '\u{308}',
		'˚' => '\u{30a}',
		'˝' => '\u{30b}',
		'ˇ' => '\u{30c}',
		'¸' => '\u{327}',
		'˛' => '\u{328}',
		C => C,
	};
	let mut Chars = Next.chars();
	if let Some(First) = Chars.next()
		&& let Some(Joined) = unicode_normalization::char::compose(First, Mark) {
		return format!("{Joined}{}", Chars.as_str());
	}
	format!("{Accent}{Next}")

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn words_share_a_spelling_across_layouts() {

		assert_eq!(fold(" KIRMIZI: İıiI… GÜNEŞ "), "kirmizi iiii gunes");
		assert_eq!(fold("Straße ẞ CAFÉ cafe\u{301} coração Ａ"), "strasse ss cafe cafe coracao a");
		assert_eq!(fold("हिन्दी"), "हिन्दी");
		assert_ne!(fold("が"), fold("か"));

	}

	#[test]
	fn a_spacing_accent_can_also_be_typed_literally() {

		assert_eq!(compose('´', "e"), "é");
		assert_eq!(compose('^', " "), "^");
		assert_eq!(compose('^', "x"), "^x");

	}
}

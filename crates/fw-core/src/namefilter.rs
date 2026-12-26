#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NameFilter {
	pub name: String,
	pub exts: Vec<String>,
	pub not_exts: Vec<String>,
}

pub fn has_ext_word(Text: &str) -> bool {
	Text.split_whitespace().any(|W| ext_list(W).is_some())
}

fn ext_list(Word: &str) -> Option<(bool, &str)> {

	let (Out, Word) = match Word.strip_prefix('-') {
		Some(Rest) => (true, Rest),
		None => (false, Word),
	};
	let Head = Word.get(..4)?;
	let Rest = &Word[4..];
	(Head.eq_ignore_ascii_case("ext:") && !Rest.trim_matches(['.', ',', ';', '=']).is_empty()).then_some((Out, Rest))

}

pub fn parse(Text: &str) -> NameFilter {

	let (mut Exts, mut NotExts): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
	let mut Name: Vec<&str> = Vec::new();
	for Word in Text.split_whitespace() {
		match ext_list(Word) {
			Some((Out, List)) => {
				let Exts = if Out { &mut NotExts } else { &mut Exts };
				for E in List.trim_start_matches('=').split([',', ';']) {
					use unicode_normalization::UnicodeNormalization as _;
					let E: String = E.trim().trim_start_matches(['*', '.']).nfc().flat_map(char::to_lowercase).collect();
					if !E.is_empty() && !Exts.contains(&E) {
						Exts.push(E);
					}
				}
			}
			None => Name.push(Word),
		}
	}
	NameFilter { name: Name.join(" "), exts: Exts, not_exts: NotExts }

}

impl NameFilter {
	pub fn ext_ok(&self, Name: &str) -> bool {

		if self.exts.is_empty() && self.not_exts.is_empty() {
			return true;
		}
		let Ext = match Name.rsplit_once('.') {
			Some((Stem, Ext)) if !Stem.is_empty() => Ext,
			_ => return self.exts.is_empty(),
		};
		let Lower = (!Ext.is_ascii()).then(|| {
			use unicode_normalization::UnicodeNormalization as _;
			Ext.nfc().flat_map(char::to_lowercase).collect::<String>()
		});
		let OneOf = |List: &[String]| match &Lower {
			None => List.iter().any(|E| E.eq_ignore_ascii_case(Ext)),
			Some(L) => List.iter().any(|E| E == L),
		};
		!OneOf(&self.not_exts) && (self.exts.is_empty() || OneOf(&self.exts))

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn ext_words_are_taken_out_of_the_text() {

		assert_eq!(parse("rapor ext:pdf"), NameFilter { name: "rapor".into(), exts: vec!["pdf".into()], not_exts: vec![] });
		assert_eq!(parse("ext:.JPG,png;*.gif  yaz tatili"), NameFilter { name: "yaz tatili".into(), exts: vec!["jpg".into(), "png".into(), "gif".into()], not_exts: vec![] });
		assert_eq!(parse("EXT:=mp4 ext:mov ext:mp4").exts, ["mp4", "mov"], "several words add up, each extension once");
		assert_eq!(parse("  my text.txt "), NameFilter { name: "my text.txt".into(), exts: vec![], not_exts: vec![] });
		assert_eq!(parse("ext:"), NameFilter { name: "ext:".into(), exts: vec![], not_exts: vec![] }, "still being typed: a name");
		assert_eq!(parse("next:pdf").exts, Vec::<String>::new());
		assert!(has_ext_word("a ext:pdf") && !has_ext_word("a.ext b") && !has_ext_word("ext:") && !has_ext_word("ext:."));

	}

	#[test]
	fn the_extension_of_a_name_is_compared_without_case() {

		let F = parse("ext:pdf,jpeg");
		assert!(F.ext_ok("Rapor.PDF") && F.ext_ok("a.b.Jpeg"));
		assert!(!F.ext_ok("rapor.pdf.txt") && !F.ext_ok("pdf") && !F.ext_ok(".pdf") && !F.ext_ok("rapor.pd"));
		assert!(parse("rapor").ext_ok("anything"), "no extension asked for: any");
		let Tr = parse("ext:İŞ");
		assert!(Tr.ext_ok("a.i̇ş"));

	}

	#[test]
	fn a_minus_ext_word_leaves_those_extensions_out() {

		let F = parse("-ext:lnk,url");
		assert_eq!(F, NameFilter { name: String::new(), exts: vec![], not_exts: vec!["lnk".into(), "url".into()] });
		assert!(has_ext_word("-ext:lnk") && !has_ext_word("-ext:") && !has_ext_word("-lnk"));
		assert!(!F.ext_ok("Chrome.LNK") && !F.ext_ok("site.url"));
		assert!(F.ext_ok("rapor.pdf") && F.ext_ok("README") && F.ext_ok(".lnk"), "anything else stays, a name with no extension too");
		let G = parse("rapor ext:pdf,docx -ext:docx");
		assert_eq!(G.name, "rapor");
		assert!(G.ext_ok("a.pdf") && !G.ext_ok("a.docx") && !G.ext_ok("a.txt"));

	}
}

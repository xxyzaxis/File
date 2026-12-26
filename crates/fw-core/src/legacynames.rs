use encoding_rs::{BIG5, EUC_KR, Encoding, GBK, SHIFT_JIS};

pub type Decoder = Box<dyn Fn(&[u8]) -> Option<String> + Send + Sync>;

pub fn guess(Names: &[&[u8]]) -> Option<Decoder> {

	let mut D = chardetng::EncodingDetector::new();
	for N in Names {
		D.feed(N, false);
		D.feed(b"\n", false);
	}
	D.feed(b"", true);
	let Enc = D.guess(None, false);
	if ![GBK, BIG5, SHIFT_JIS, EUC_KR].contains(&Enc) {
		return None;
	}
	let mut Chars = std::collections::HashSet::new();
	for N in Names {
		Chars.extend(decode(Enc, N)?.chars().filter(|C| !C.is_ascii() && !is_punctuation(*C)));
	}
	let Common = Chars.iter().filter(|C| is_common(Enc, **C)).count();
	(Chars.len() >= 4usize && Common * 10 >= Chars.len() * 9).then(|| Box::new(move |N: &[u8]| decode(Enc, N)) as Decoder)

}

fn decode(Enc: &'static Encoding, Name: &[u8]) -> Option<String> {
	Enc.decode_without_bom_handling_and_without_replacement(Name).map(|S| S.into_owned())
}

fn is_punctuation(C: char) -> bool {
	matches!(C, '\u{2010}'..='\u{203f}' | '\u{3000}'..='\u{303f}' | '\u{ff00}'..='\u{ff60}')
}

fn is_common(Enc: &'static Encoding, C: char) -> bool {

	if Enc == SHIFT_JIS && matches!(C, '\u{3040}'..='\u{30ff}') {
		return true;
	}
	let mut Buf = [0; 4];
	let (Bytes, _, _) = Enc.encode(C.encode_utf8(&mut Buf));
	let [Lead, Trail] = Bytes[..] else { return false };
	if Enc == GBK {
		(0xB0..=0xD7).contains(&Lead) && Trail >= 0xA1
	} else if Enc == BIG5 {
		(0xA4..=0xC6).contains(&Lead)
	} else if Enc == SHIFT_JIS {
		(0x88..=0x98).contains(&Lead)
	} else {
		(0xB0..=0xC8).contains(&Lead) && Trail >= 0xA1
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn read(Raw: &[Vec<u8>]) -> Option<Vec<String>> {

		let Names: Vec<&[u8]> = Raw.iter().map(Vec::as_slice).collect();
		let D = guess(&Names)?;
		Names.iter().map(|N| D(N)).collect()

	}

	#[test]
	fn finds_chinese_japanese_and_korean() {
		for (Enc, Names) in [
			(GBK, ["迁移/", "迁移/会议记录（2024）.docx", "迁移/plan.txt"]),
			(BIG5, ["新增資料夾/", "新增資料夾/會議記錄.docx", "照片.zip"]),
			(SHIFT_JIS, ["新しいフォルダー/", "会議資料.docx", "テスト.txt"]),
			(EUC_KR, ["새폴더/", "새폴더/회의록.docx", "사진.jpg"]),
		] {
			let Raw: Vec<Vec<u8>> = Names.iter().map(|N| Enc.encode(N).0.into_owned()).collect();
			assert_eq!(read(&Raw).expect(Enc.name()), Names, "{}", Enc.name());
		}
	}

	#[test]
	fn leaves_other_languages_and_too_little_text_alone() {

		let French: [&[u8]; 3] = [b"\x90l\x8Aves.xls", b"Mod\x8Ale.doc", b"Cong\x82s.xls"];
		let Turkish: [&[u8]; 3] = [b"\x9Eirket", b"\x99zge\x87mi\x9F.doc", b"B\x81t\x87e"];
		let Russian: [&[u8]; 2] = [b"\x8E\xE2\xE7\xA5\xE2.docx", b"\x84\xAE\xA3\xAE\xA2\xAE\xE0.pdf"];
		assert!(guess(&French).is_none());
		assert!(guess(&Turkish).is_none());
		assert!(guess(&Russian).is_none());
		let One = GBK.encode("照片").0.into_owned();
		assert!(guess(&[&One, &One, &One]).is_none());
		assert!(guess(&[]).is_none());

	}
}

fn main() {
	locales();
}

fn locales() {

	use std::collections::BTreeMap;
	use std::io::Write as _;

	let Dir = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR")).join("../fw-app/locales");
	println!("cargo:rerun-if-changed={}", Dir.display());
	let Entries = std::fs::read_dir(&Dir).unwrap_or_else(|E| panic!("cannot read the locale folder {}: {E}", Dir.display()));
	let mut Found: Vec<(String, std::path::PathBuf)> = Entries
		.map(|E| E.unwrap_or_else(|E| panic!("cannot read the locale folder {}: {E}", Dir.display())).path())
		.filter(|P| P.extension().is_some_and(|X| X == "json"))
		.filter_map(|P| {
			let Code = P.file_stem()?.to_str()?.to_string();
			(!Code.starts_with('_')).then_some((Code, P))
		})
		.collect();
	Found.sort();
	assert!(Found.len() > 10, "only {} locale files in {}: the translations would be missing from the program", Found.len(), Dir.display());
	for (_, Path) in &Found {
		println!("cargo:rerun-if-changed={}", Path.display());
	}
	let OutDir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
	let mut Codes = String::from("const LOCALE_CODES: &[&str] = &[\n");
	let mut Offsets = vec![0u32];
	let mut Blob = Vec::new();
	for (Code, Path) in &Found {
		let Json = std::fs::read_to_string(Path).unwrap_or_else(|E| panic!("read {}: {E}", Path.display()));
		let Map: BTreeMap<u32, String> = parse_locale_json(&Json, Path);
		let TextLen: usize = Map.values().map(String::len).sum();
		let mut Raw = Vec::with_capacity(8 + Map.len() * 6 + TextLen);
		Raw.extend_from_slice(&(u32::try_from(Map.len()).expect("locale entry count fits u32")).to_le_bytes());
		Raw.extend_from_slice(&(u32::try_from(TextLen).expect("locale text length fits u32")).to_le_bytes());
		for (&Id, Val) in &Map {
			let Len = u16::try_from(Val.len()).unwrap_or_else(|_| panic!("{Code}: text too long ({} bytes)", Val.len()));
			Raw.extend_from_slice(&Id.to_le_bytes());
			Raw.extend_from_slice(&Len.to_le_bytes());
		}
		for Val in Map.values() {
			Raw.extend_from_slice(Val.as_bytes());
		}
		let mut Enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
		Enc.write_all(&Raw).expect("deflate a locale file");
		let Packed = Enc.finish().expect("deflate a locale file");
		Blob.extend_from_slice(&Packed);
		Offsets.push(u32::try_from(Blob.len()).expect("locales.bin fits u32"));
		Codes += &format!("    {Code:?},\n");
	}
	Codes += "];\n";

	let DataPath = OutDir.join("locales.bin");
	std::fs::write(&DataPath, &Blob).expect("write locales.bin");

	let mut Out = Codes;
	Out += "const LOCALE_OFFSETS: &[u32] = &[";
	for (I, Off) in Offsets.iter().enumerate() {
		if I > 0 {
			Out += ", ";
		}
		Out += &Off.to_string();
	}
	Out += "];\n";
	Out += &format!("static LOCALE_DATA: &[u8] = include_bytes!({:?});\n", DataPath.display().to_string());
	let Dest = OutDir.join("locales.rs");
	std::fs::write(Dest, Out).expect("write locales.rs");

}

fn parse_locale_json(Text: &str, Path: &std::path::Path) -> std::collections::BTreeMap<u32, String> {

	let Bytes = Text.strip_prefix('\u{feff}').unwrap_or(Text).as_bytes();
	let mut I = 0usize;
	let SkipWs = |I: &mut usize| {
		while *I < Bytes.len() && matches!(Bytes[*I], b' ' | b'\t' | b'\r' | b'\n') {
			*I += 1;
		}
	};
	let Expect = |I: &mut usize, Ch: u8| {
		SkipWs(I);
		assert!(*I < Bytes.len() && Bytes[*I] == Ch, "{}: expected '{}' at byte {}", Path.display(), Ch as char, *I);
		*I += 1;
	};
	let mut Map = std::collections::BTreeMap::new();
	Expect(&mut I, b'{');
	SkipWs(&mut I);
	if I < Bytes.len() && Bytes[I] == b'}' {
		return Map;
	}
	loop {
		SkipWs(&mut I);
		let Key = parse_json_string(Bytes, &mut I, Path);
		Expect(&mut I, b':');
		SkipWs(&mut I);
		let Val = parse_json_string(Bytes, &mut I, Path);
		if let Ok(Id) = u32::from_str_radix(&Key, 16) {
			Map.insert(Id, Val);
		}
		SkipWs(&mut I);
		assert!(I < Bytes.len(), "{}: unexpected end of file", Path.display());
		match Bytes[I] {
			b',' => I += 1,
			b'}' => {
				I += 1;
				break;
			}
			B => panic!("{}: unexpected byte '{}' at {}", Path.display(), B as char, I),
		}
	}
	SkipWs(&mut I);
	assert_eq!(I, Bytes.len(), "{}: trailing data after JSON object at byte {I}", Path.display());
	Map

}

fn parse_hex4(Bytes: &[u8], I: &mut usize, Path: &std::path::Path) -> u16 {

	assert!(*I + 4 <= Bytes.len(), "{}: truncated \\u escape at byte {}", Path.display(), *I);
	let S = std::str::from_utf8(&Bytes[*I..*I + 4]).unwrap_or_else(|_| panic!("{}: invalid \\u escape at byte {}", Path.display(), *I));
	let V = u16::from_str_radix(S, 16).unwrap_or_else(|_| panic!("{}: invalid hex {S:?} at byte {}", Path.display(), *I));
	*I += 4;
	V

}

fn parse_json_string(Bytes: &[u8], I: &mut usize, Path: &std::path::Path) -> String {

	assert!(*I < Bytes.len() && Bytes[*I] == b'"', "{}: expected '\"' at byte {}", Path.display(), *I);
	*I += 1;
	let mut Out = Vec::new();
	while *I < Bytes.len() {
		let Start = *I;
		while *I < Bytes.len() && Bytes[*I] != b'"' && Bytes[*I] != b'\\' {
			*I += 1;
		}
		Out.extend_from_slice(&Bytes[Start..*I]);
		assert!(*I < Bytes.len(), "{}: unterminated string", Path.display());
		if Bytes[*I] == b'"' {
			*I += 1;
			return String::from_utf8(Out).unwrap_or_else(|E| panic!("{}: invalid UTF-8: {E}", Path.display()));
		}
		*I += 1;
		assert!(*I < Bytes.len(), "{}: truncated escape", Path.display());
		let Esc = Bytes[*I];
		*I += 1;
		match Esc {
			b'"' => Out.push(b'"'),
			b'\\' => Out.push(b'\\'),
			b'/' => Out.push(b'/'),
			b'b' => Out.push(0x08),
			b'f' => Out.push(0x0C),
			b'n' => Out.push(b'\n'),
			b'r' => Out.push(b'\r'),
			b't' => Out.push(b'\t'),
			b'u' => {
				let Code = parse_hex4(Bytes, I, Path);
				let Ch = if (0xD800..=0xDBFF).contains(&Code) {
					assert!(*I + 2 <= Bytes.len() && Bytes[*I] == b'\\' && Bytes[*I + 1] == b'u', "{}: lone high surrogate at byte {}", Path.display(), *I);
					*I += 2;
					let Low = parse_hex4(Bytes, I, Path);
					assert!((0xDC00..=0xDFFF).contains(&Low), "{}: invalid low surrogate {Low:#x}", Path.display());
					let Cp = 0x10000 + (((Code as u32) - 0xD800) << 10) + ((Low as u32) - 0xDC00);
					char::from_u32(Cp).expect("valid surrogate pair")
				} else {
					char::from_u32(Code as u32).unwrap_or_else(|| panic!("{}: invalid unicode scalar {Code:#x}", Path.display()))
				};
				let mut Buf = [0u8; 4];
				Out.extend_from_slice(Ch.encode_utf8(&mut Buf).as_bytes());
			}
			B => panic!("{}: unknown escape '\\{}' at byte {}", Path.display(), B as char, *I),
		}
	}
	panic!("{}: unterminated string", Path.display());

}

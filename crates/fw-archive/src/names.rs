use std::borrow::Cow;
use std::sync::OnceLock;

#[cfg(windows)]
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IDEFAULTCODEPAGE, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
#[cfg(windows)]
use windows::core::PCWSTR;

#[cfg(windows)]
pub fn legacy_oem_codepage() -> u32 {

	static CP: OnceLock<u32> = OnceLock::new();
	*CP.get_or_init(|| {
		let mut Buf = [0u16; 8];
		let N = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IDEFAULTCODEPAGE, Some(&mut Buf)) };
		let Cp = if N > 1 { String::from_utf16_lossy(&Buf[..N as usize - 1]).trim().parse().unwrap_or(437) } else { 437 };
		if Cp == 0 || Cp == 65001 { 437 } else { Cp }
	})

}

#[cfg(windows)]
fn decode_codepage(Raw: &[u8], Cp: u32) -> Option<String> {

	let N = unsafe { MultiByteToWideChar(Cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), Raw, None) };
	if N <= 0 {
		return None;
	}
	let mut Out = vec![0u16; N as usize];
	let N = unsafe { MultiByteToWideChar(Cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), Raw, Some(&mut Out)) };
	(N > 0).then(|| String::from_utf16_lossy(&Out[..N as usize]))

}

#[cfg(not(windows))]
pub fn legacy_oem_codepage() -> u32 {

	static CP: OnceLock<u32> = OnceLock::new();
	*CP.get_or_init(|| {
		let Lang = ["LC_ALL", "LC_CTYPE", "LANG"]
			.iter()
			.filter_map(|V| std::env::var(V).ok())
			.find(|V| !V.is_empty() && V != "C" && V != "POSIX")
			.or_else(apple_language)
			.unwrap_or_default()
			.to_ascii_lowercase();
		oem_codepage_for_language(Lang.get(..2).unwrap_or(""))
	})

}

#[cfg(not(windows))]
fn apple_language() -> Option<String> {

	let Out = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output().ok()?;
	let Text = String::from_utf8(Out.stdout).ok()?;
	Text.split('"').nth(1).map(str::to_string)

}

#[cfg(not(windows))]
fn oem_codepage_for_language(Lang: &str) -> u32 {
	match Lang {
		"tr" => 857,
		"ru" | "uk" | "be" | "bg" | "sr" | "mk" | "kk" | "ky" | "tt" => 866,
		"el" => 737,
		"pl" | "cs" | "sk" | "hu" | "hr" | "sl" | "ro" | "bs" | "sq" => 852,
		"lt" | "lv" | "et" => 775,
		"he" => 862,
		"ar" | "fa" | "ur" => 720,
		"pt" => 850,
		"de" | "fr" | "es" | "it" | "nl" | "da" | "nb" | "nn" | "no" | "sv" | "fi" | "is" | "ca" | "eu" | "gl" => 850,
		"th" => 874,
		"ja" => 932,
		"zh" => 936,
		"ko" => 949,
		"vi" => 1258,
		_ => 437,
	}
}

#[cfg(not(windows))]
fn decode_codepage(Raw: &[u8], Cp: u32) -> Option<String> {

	let Table = oem_cp::code_table::DECODING_TABLE_CP_MAP.get(&(Cp as u16))?;
	Some(Table.decode_string_lossy(Raw))

}

pub type Decoder = Box<dyn Fn(&[u8]) -> Option<String> + Send + Sync>;

static GUESS: OnceLock<fn(&[&[u8]]) -> Option<Decoder>> = OnceLock::new();

pub fn set_name_guess(F: fn(&[&[u8]]) -> Option<Decoder>) {
	let _ = GUESS.set(F);
}

const GUESS_BYTES: usize = 64 * 1024;

#[derive(Default)]
pub(crate) struct Names(Option<Decoder>);

impl Names {
	pub(crate) fn of(A: &rarchive::Archive) -> Names {
		Names::find(A.entries().iter().filter(|E| in_codepage(&E.raw_name, &E.name)).map(|E| E.raw_name.as_slice()))
	}

	pub(crate) fn of_zip<R: std::io::Read + std::io::Seek>(Za: &mut zip::ZipArchive<R>) -> Names {

		let mut Raw = Vec::new();
		for I in 0..Za.len() {
			let Ok(F) = Za.by_index_raw(I) else { continue };
			if F.name().is_ok_and(|N| in_codepage(F.name_raw(), &N)) {
				Raw.push(F.name_raw().to_vec());
			}
		}
		Names::find(Raw.iter().map(Vec::as_slice))

	}

	fn find<'a>(Raw: impl Iterator<Item = &'a [u8]>) -> Names {

		let Some(Guess) = GUESS.get().filter(|_| !matches!(legacy_oem_codepage(), 932 | 936 | 949 | 950)) else {
			return Names::default();
		};
		let mut Left = GUESS_BYTES;
		let Sample: Vec<&[u8]> = Raw
			.take_while(|N| {
				let More = Left > 0;
				Left = Left.saturating_sub(N.len());
				More
			})
			.collect();
		Names(if Sample.is_empty() { None } else { Guess(&Sample) })

	}

	pub(crate) fn name<'a>(&self, Raw: &[u8], Fallback: Cow<'a, str>) -> Cow<'a, str> {
		match &self.0 {
			Some(D) if in_codepage(Raw, &Fallback) => match D(Raw) {
				Some(S) => Cow::Owned(slashes(&S)),
				None => entry_name(Raw, Fallback),
			},
			_ => entry_name(Raw, Fallback),
		}
	}

	pub(crate) fn of_entry(&self, E: &rarchive::Entry) -> String {
		self.name(&E.raw_name, Cow::Borrowed(&E.name)).into_owned()
	}

	pub(crate) fn guessed(&self, Raw: &[u8], Fallback: &str) -> bool {
		self.0.as_ref().is_some_and(|D| in_codepage(Raw, Fallback) && D(Raw).is_some())
	}
}

fn in_codepage(Raw: &[u8], Fallback: &str) -> bool {

	if std::str::from_utf8(Raw).is_ok() {
		return false;
	}
	let Plain = decode_codepage(Raw, 437).map(|S| slashes(&S));
	Plain.as_deref().map(|S| S.trim_end_matches('/')) == Some(slashes(Fallback).trim_end_matches('/'))

}

fn slashes(Name: &str) -> String {
	Name.replace('\\', "/")
}

fn entry_name<'a>(Raw: &[u8], Fallback: Cow<'a, str>) -> Cow<'a, str> {

	if Raw.is_ascii() {
		return Fallback;
	}
	if let Ok(S) = std::str::from_utf8(Raw) {
		return Cow::Owned(S.to_string());
	}
	if !in_codepage(Raw, &Fallback) {
		return Fallback;
	}
	match decode_codepage(Raw, legacy_oem_codepage()) {
		Some(S) => Cow::Owned(slashes(&S)),
		None => Fallback,
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn cp857_names() {

		let Raw = [0x9E, b'i', b'r', b'k', b'e', b't', b' ', 0x8D, 0xA7, 0x81, 0x9F, 0x94, 0x87];
		assert_eq!(decode_codepage(&Raw, 857).as_deref(), Some("Şirket ığüşöç"));
		if legacy_oem_codepage() == 857 {
			assert_eq!(entry_name(&Raw, Cow::Borrowed("₧irket ìºüƒöç")), "Şirket ığüşöç");
		}
		assert_eq!(entry_name("Şirket".as_bytes(), Cow::Borrowed("?")), "Şirket");
		assert_eq!(entry_name(b"plain.txt", Cow::Borrowed("plain.txt")), "plain.txt");

	}

	#[test]
	fn unicode_path_name_is_kept() {

		let Raw = [0x83, 0x65, 0x83, 0x58, 0x83, 0x67];
		assert_eq!(entry_name(&Raw, Cow::Borrowed("テスト")), "テスト");

	}

	#[test]
	fn a_backslash_byte_is_a_letters_half_or_a_separator() {

		assert!(in_codepage(b"\x95\x5C.txt", "ò/.txt"));
		assert!(in_codepage(b"\x95\x5C.txt", "ò\\.txt"));
		assert!(!in_codepage(b"\x95\x5C.txt", "表.txt"));
		let names = Names(Some(Box::new(|N| decode_codepage(N, 857))));
		assert_eq!(names.name(b"dir\\\x9F.txt", Cow::Borrowed("dir/ƒ.txt")), "dir/ş.txt");

	}

	#[test]
	fn folder_entries_decode_like_files() {

		let Raw = [0xD2, 0xC7, 0xB1, 0xED, 0xB5, 0xE7, 0xC6, 0xF8, 0xB2, 0xBF, b'/'];
		let Fallback = Cow::Borrowed("╥╟▒φ╡τ╞°▓┐");
		if legacy_oem_codepage() == 936 {
			assert_eq!(entry_name(&Raw, Fallback), "仪表电气部/");
		}
		if legacy_oem_codepage() == 857 {
			let Raw = [0x9E, b'i', b'r', b'k', b'e', b't', b'/'];
			let Fallback = Cow::Borrowed("₧irket");
			assert_eq!(entry_name(&Raw, Fallback), "Şirket/");
		}

	}
}

#[cfg(test)]
mod live {
	#[test]
	fn lists_cp857_zip() {

		let Ok(P) = std::env::var("FW_ZIP857") else { return };
		let names: Vec<String> = crate::list(std::path::Path::new(&P)).unwrap().into_iter().map(|E| E.path).collect();
		eprintln!("{names:?}");
		assert!(names.iter().any(|n| n == "Şirket raporu.txt"), "{names:?}");

	}
}

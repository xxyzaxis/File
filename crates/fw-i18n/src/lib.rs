use std::collections::HashMap;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{LazyLock, OnceLock};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

#[path = "../../fw-app/src/i18n_en.rs"]
pub mod i18n_en;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Lang {
	#[default]
	System,
	Tr,
	En,
	Other(u16),
}

impl Lang {
	pub fn code(self) -> &'static str {
		match self {
			Lang::System => "system",
			Lang::Tr => "tr",
			Lang::En => "en",
			Lang::Other(I) => LOCALE_CODES.get(I as usize).copied().unwrap_or("en"),
		}
	}

	pub fn from_code(Code: &str) -> Lang {
		match Code {
			"system" => Lang::System,
			"tr" | "tr-TR" => Lang::Tr,
			"en" | "en-US" => Lang::En,
			C => LOCALE_CODES.iter().position(|Code| Code.eq_ignore_ascii_case(C)).map_or(Lang::System, |I| Lang::Other(I as u16)),
		}
	}

	pub fn resolve(self) -> Lang {
		match self {
			Lang::System => system_lang(),
			Other => Other,
		}
	}

	pub fn native_name(self) -> &'static str {
		match self {
			Lang::System => "",
			Lang::Tr => "Türkçe",
			Lang::En => "English",
			Lang::Other(_) => {
				let Code = self.code();
				NATIVE.iter().find(|N| N.0 == Code).map_or(Code, |N| N.1)
			}
		}
	}

	pub fn all() -> Vec<Lang> {

		let mut V = vec![Lang::Tr, Lang::En];
		let mut Others: Vec<Lang> = (0..LOCALE_CODES.len() as u16).map(Lang::Other).collect();
		Others.sort_by_key(|L| L.native_name().to_lowercase());
		V.extend(Others);
		V

	}
}

impl Lang {
	pub fn is_rtl(self) -> bool {
		RTL.contains(&self.code())
	}
}

const RTL: &[&str] = &["ar", "he-IL", "fa-IR"];

impl Serialize for Lang {
	fn serialize<S: Serializer>(&self, S: S) -> Result<S::Ok, S::Error> {
		S.serialize_str(self.code())
	}
}

impl<'de> Deserialize<'de> for Lang {
	fn deserialize<D: Deserializer<'de>>(D: D) -> Result<Self, D::Error> {
		Ok(Lang::from_code(&String::deserialize(D)?))
	}
}

const NATIVE: &[(&str, &str)] = &[
	("af", "Afrikaans"),
	("ar", "العربية"),
	("be-BY", "Беларуская"),
	("bg", "Български"),
	("ca", "Català"),
	("cs-CZ", "Čeština"),
	("da", "Dansk"),
	("de-DE", "Deutsch"),
	("el", "Ελληνικά"),
	("en-GB", "English (United Kingdom)"),
	("es-419", "Español (Latinoamérica)"),
	("es-ES", "Español (España)"),
	("fa-IR", "فارسی"),
	("fi-FI", "Suomi"),
	("fil-PH", "Filipino"),
	("fr-FR", "Français"),
	("he-IL", "עברית"),
	("hi-IN", "हिन्दी"),
	("hr-HR", "Hrvatski"),
	("hu-HU", "Magyar"),
	("hy-AM", "Հայերեն"),
	("id-ID", "Bahasa Indonesia"),
	("it-IT", "Italiano"),
	("ja-JP", "日本語"),
	("ka", "ქართული"),
	("km-KH", "ខ្មែរ"),
	("ko-KR", "한국어"),
	("lt-LT", "Lietuvių"),
	("lv-LV", "Latviešu"),
	("ms-MY", "Bahasa Melayu"),
	("nb-NO", "Norsk bokmål"),
	("nl-NL", "Nederlands"),
	("pl-PL", "Polski"),
	("pt-BR", "Português (Brasil)"),
	("pt-PT", "Português (Portugal)"),
	("ro-RO", "Română"),
	("ru-RU", "Русский"),
	("sk-SK", "Slovenčina"),
	("sq-AL", "Shqip"),
	("sr-Cyrl", "Српски"),
	("sv-SE", "Svenska"),
	("ta", "தமிழ்"),
	("th-TH", "ไทย"),
	("uk-UA", "Українська"),
	("vi", "Tiếng Việt"),
	("zh-Hans", "简体中文"),
	("zh-Hant", "繁體中文"),
];

fn match_tag(Tag: &str) -> Lang {

	let Tag = Tag.trim();
	let Lower = Tag.to_ascii_lowercase();
	let Lang = Lower.split('-').next().unwrap_or("");
	match Lang {
		"tr" => return Lang::Tr,
		"en" if Lower != "en-gb" => return Lang::En,
		"ar" | "he" | "iw" | "fa" => return Lang::En,
		_ => {}
	}
	let Pick = |Code: &str| LOCALE_CODES.iter().position(|C| C.eq_ignore_ascii_case(Code)).map(|I| Lang::Other(I as u16));
	if let Some(L) = Pick(Tag) {
		return L;
	}
	let Special = match Lang {
		"zh" => Some(if ["-tw", "-hk", "-mo", "-hant"].iter().any(|S| Lower.contains(S)) { "zh-Hant" } else { "zh-Hans" }),
		"sr" => Some("sr-Cyrl"),
		"no" | "nb" | "nn" => Some("nb-NO"),
		"es" => Some(if Lower == "es-es" { "es-ES" } else { "es-419" }),
		"pt" => Some(if Lower == "pt-br" { "pt-BR" } else { "pt-PT" }),
		"en" => Some("en-GB"),
		_ => None,
	};
	if let Some(L) = Special.and_then(Pick) {
		return L;
	}
	LOCALE_CODES
		.iter()
		.position(|C| C.split('-').next().is_some_and(|X| X.eq_ignore_ascii_case(Lang)))
		.map_or(Lang::En, |I| Lang::Other(I as u16))

}

#[cfg(windows)]
fn system_lang() -> Lang {

	use windows::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
	let mut Buf = [0u16; 85];
	let N = unsafe { LCIDToLocaleName(GetUserDefaultUILanguage() as u32, Some(&mut Buf), 0) };
	if N <= 1 {
		return Lang::En;
	}
	match_tag(&String::from_utf16_lossy(&Buf[..N as usize - 1]))

}

#[cfg(not(windows))]
fn system_lang() -> Lang {

	for Var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
		if let Ok(Val) = std::env::var(Var) {
			let Tag = Val.split('.').next().unwrap_or("").split('@').next().unwrap_or("").replace('_', "-");
			if !Tag.is_empty() && !Tag.eq_ignore_ascii_case("C") && !Tag.eq_ignore_ascii_case("POSIX") {
				return match_tag(&Tag);
			}
		}
	}
	Lang::En

}

static ACTIVE: AtomicU16 = AtomicU16::new(0);

#[cfg(any(test, feature = "test-threads"))]
thread_local! {
	static TEST_ACTIVE: std::cell::Cell<Option<u16>> = const { std::cell::Cell::new(None) };
}

pub fn set(Lang: Lang) {

	fw_core::tr::set_translator(t);
	let L = Lang.resolve();
	let Code = match L {
		Lang::Tr | Lang::System => 0,
		Lang::En => 1,
		Lang::Other(I) => 2 + I,
	};
	#[cfg(any(test, feature = "test-threads"))]
	TEST_ACTIVE.set(Some(Code));
	#[cfg(not(any(test, feature = "test-threads")))]
	ACTIVE.store(Code, Ordering::Relaxed);
	fw_core::format::set_english(L != Lang::Tr);
	fw_core::format::set_relative_words(relative_words);
	fw_core::format::set_units(match L {
		Lang::Other(_) => fw_core::format::units_for(L.code()),
		_ => None,
	});

}

fn relative_words(Kind: fw_core::format::Relative, N: i64) -> &'static str {

	use fw_core::format::Relative;
	if active().code() == "ar"
		&& let Some(Words) = arabic_ago(Kind, N)
	{
		return Words;
	}
	match Kind {
		Relative::Now => t("Az önce"),
		Relative::Minute => ago_template("@ago_minute", "{n} dakika önce", "{n} min ago"),
		Relative::Hour => ago_template("@ago_hour", "{n} saat önce", "{n} h ago"),
		Relative::Day => ago_template("@ago_day", "{n} gün önce", "{n} d ago"),
	}

}

fn arabic_ago(Kind: fw_core::format::Relative, N: i64) -> Option<&'static str> {

	use fw_core::format::Relative;
	let (One, Two, Few) = match Kind {
		Relative::Now => return None,
		Relative::Minute => ("منذ دقيقة", "منذ دقيقتين", "منذ {n} دقائق"),
		Relative::Hour => ("منذ ساعة", "منذ ساعتين", "منذ {n} ساعات"),
		Relative::Day => ("منذ يوم", "منذ يومين", "منذ {n} أيام"),
	};
	match N {
		1 => Some(One),
		2 => Some(Two),
		_ if (3..=10).contains(&(N % 100)) => Some(Few),
		_ => None,
	}

}

fn ago_template(Key: &str, Tr: &'static str, En: &'static str) -> &'static str {

	if is_tr() {
		return Tr;
	}
	template(Key).unwrap_or(En)

}

pub fn active() -> Lang {

	#[cfg(any(test, feature = "test-threads"))]
	let Code = TEST_ACTIVE.get().unwrap_or_else(|| ACTIVE.load(Ordering::Relaxed));
	#[cfg(not(any(test, feature = "test-threads")))]
	let Code = ACTIVE.load(Ordering::Relaxed);
	match Code {
		0 => Lang::Tr,
		1 => Lang::En,
		N => Lang::Other(N - 2),
	}

}

pub fn is_tr() -> bool {
	active() == Lang::Tr
}

static EN: LazyLock<HashMap<&'static str, &'static str>> =
	LazyLock::new(|| crate::i18n_en::EN.iter().copied().collect());

struct LocaleTable {
	text: &'static str,
	entries: Box<[(u32, u32, u16)]>,
}

impl LocaleTable {
	fn empty() -> Self {
		Self { text: "", entries: Box::new([]) }
	}

	fn get(&self, Id: u32) -> Option<&'static str> {

		let Idx = self.entries.binary_search_by_key(&Id, |E| E.0).ok()?;
		let (_, Off, Len) = self.entries[Idx];
		Some(&self.text[Off as usize..Off as usize + Len as usize])

	}

	#[cfg(test)]
	fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	#[cfg(test)]
	fn len(&self) -> usize {
		self.entries.len()
	}
}

static TABLES: LazyLock<Vec<OnceLock<LocaleTable>>> = LazyLock::new(|| LOCALE_CODES.iter().map(|_| OnceLock::new()).collect());

fn locale_blob(I: usize) -> Option<&'static [u8]> {

	let Start = *LOCALE_OFFSETS.get(I)? as usize;
	let End = *LOCALE_OFFSETS.get(I + 1)? as usize;
	LOCALE_DATA.get(Start..End)

}

fn unpack(Code: &str, Packed: &[u8]) -> LocaleTable {

	use std::io::Read as _;
	let mut Raw = Vec::new();
	if let Err(E) = flate2::read::DeflateDecoder::new(Packed).read_to_end(&mut Raw) {
		log::warn!("i18n: {Code} could not be unpacked: {E}");
		return LocaleTable::empty();
	}
	if Raw.len() < 8 {
		log::warn!("i18n: {Code} truncated header");
		return LocaleTable::empty();
	}
	let Count = u32::from_le_bytes(Raw[0..4].try_into().unwrap()) as usize;
	let TextLen = u32::from_le_bytes(Raw[4..8].try_into().unwrap()) as usize;
	let IndexEnd = match Count.checked_mul(6).and_then(|N| N.checked_add(8)) {
		Some(End) if End.checked_add(TextLen) == Some(Raw.len()) => End,
		_ => {
			log::warn!("i18n: {Code} invalid table length");
			return LocaleTable::empty();
		}
	};
	let Text = match std::str::from_utf8(&Raw[IndexEnd..]) {
		Ok(S) => S,
		Err(E) => {
			log::warn!("i18n: {Code} invalid UTF-8: {E}");
			return LocaleTable::empty();
		}
	};
	let mut Entries = Vec::with_capacity(Count);
	let mut Off = 0u32;
	for Chunk in Raw[8..IndexEnd].chunks_exact(6) {
		let Id = u32::from_le_bytes(Chunk[0..4].try_into().unwrap());
		let Len = u16::from_le_bytes(Chunk[4..6].try_into().unwrap());
		let End = Off as usize + Len as usize;
		if !Text.is_char_boundary(Off as usize) || End > Text.len() || !Text.is_char_boundary(End) {
			log::warn!("i18n: {Code} invalid text slice");
			return LocaleTable::empty();
		}
		Entries.push((Id, Off, Len));
		Off = End as u32;
	}
	let Leaked: &'static str = Box::leak(Text.to_owned().into_boxed_str());
	LocaleTable { text: Leaked, entries: Entries.into_boxed_slice() }

}

fn table(I: u16) -> Option<&'static LocaleTable> {

	let Idx = I as usize;
	let Cell = TABLES.get(Idx)?;
	Some(Cell.get_or_init(|| match locale_blob(Idx) {
		Some(Packed) => unpack(LOCALE_CODES[Idx], Packed),
		None => LocaleTable::empty(),
	}))

}

pub fn english_of(Shown: &str) -> Option<&'static str> {

	static MAPS: LazyLock<parking_lot::Mutex<HashMap<u16, &'static HashMap<&'static str, &'static str>>>> =
		LazyLock::new(|| parking_lot::Mutex::new(HashMap::new()));
	let (Lang, I) = match active() {
		Lang::En => return None,
		Lang::Tr | Lang::System => (u16::MAX, None),
		Lang::Other(I) => (I, Some(I)),
	};
	let Map = *MAPS.lock().entry(Lang).or_insert_with(|| {
		let mut M: HashMap<&'static str, &'static str> = HashMap::with_capacity(EN.len());
		for (&Tr, &En) in EN.iter() {
			let Local = match I {
				None => Tr,
				Some(I) => table(I).and_then(|T| T.get(key_id(Tr))).unwrap_or(En),
			};
			M.entry(Local).or_insert(En);
		}
		Box::leak(Box::new(M))
	});
	Map.get(Shown).copied().filter(|En| *En != Shown)

}

pub fn key_id(Key: &str) -> u32 {
	Key.bytes().fold(0x811C_9DC5u32, |H, B| (H ^ B as u32).wrapping_mul(0x0100_0193))
}

fn lookup(Key: &str) -> Option<&'static str> {
	match active() {
		Lang::Tr | Lang::System => None,
		Lang::En => EN.get(Key).copied(),
		Lang::Other(I) => table(I).and_then(|T| T.get(key_id(Key))).or_else(|| EN.get(Key).copied()),
	}
}

pub fn t(Tr: &'static str) -> &'static str {

	if is_tr() {
		return Tr;
	}
	match lookup(Tr) {
		Some(S) => S,
		None => {
			log::debug!("i18n: missing text for {Tr:?}");
			Tr
		}
	}

}

pub fn t_tip(Tr: &'static str) -> String {

	if is_tr() {
		return Tr.to_string();
	}
	if let Some(S) = lookup(Tr) {
		return S.to_string();
	}
	match Tr.split_once("  (") {
		Some((Words, Key)) => format!("{}  ({Key}", t(Words)),
		None => t(Tr).to_string(),
	}

}

pub fn tx(Tr: &'static str, En: &'static str) -> &'static str {
	match active() {
		Lang::Tr | Lang::System => Tr,
		Lang::En => En,
		Lang::Other(I) => table(I).and_then(|T| T.get(key_id(&format!("en:{En}")))).unwrap_or(En),
	}
}

fn coded(S: &str) -> Option<(&str, &str)> {

	let (Head, Code) = S.strip_suffix(')')?.rsplit_once(" (kod ")?;
	(!Head.is_empty() && !Code.is_empty() && Code.chars().all(|C| C.is_ascii_digit() || C == '-')).then_some((Head, Code))

}

pub fn td(S: &str) -> String {

	if is_tr() {
		return S.to_string();
	}
	if let Some(T) = lookup(S) {
		return T.to_string();
	}
	if let Some((Head, Code)) = coded(S) {
		return format!("{} ({} {Code})", lookup(Head).unwrap_or(Head), lookup("kod").unwrap_or("code"));
	}
	if S.contains(": ") {
		let Parts: Vec<&str> = S.split(": ").collect();
		if Parts.iter().any(|P| lookup(P).is_some()) {
			return Parts.iter().map(|P| lookup(P).unwrap_or(P)).collect::<Vec<_>>().join(": ");
		}
	}
	S.to_string()

}

fn template(Key: &str) -> Option<&'static str> {
	match active() {
		Lang::Other(I) => table(I).and_then(|T| T.get(key_id(Key))),
		_ => None,
	}
}

pub fn pct(V: f32) -> String {

	let V = format!("{V:.0}");
	match active() {
		Lang::Tr | Lang::System => format!("%{V}"),
		_ => template("@percent").unwrap_or("{v}%").replace("{v}", &V),
	}

}

fn takes_singular(Code: &str, N: usize) -> bool {
	match Code {
		"ar" => !(3..=10).contains(&(N % 100)),
		"ru-RU" | "uk-UA" | "be-BY" | "hr-HR" | "sr-Cyrl" | "lt-LT" | "lv-LV" => N % 10 == 1 && N % 100 != 11,
		"fr-FR" => N < 2,
		_ => N == 1,
	}
}

fn counted(N: usize, Tr: &str, One: &str, Other: &str, EnOne: &str, EnOther: &str) -> String {
	match active() {
		Lang::Tr | Lang::System => Tr.replace("{n}", &N.to_string()),
		Lang => {
			let Fallback = if N == 1 { EnOne } else { EnOther };
			template(if takes_singular(Lang.code(), N) { One } else { Other }).unwrap_or(Fallback).replace("{n}", &N.to_string())
		}
	}
}

pub fn items(N: usize) -> String {
	counted(N, "{n} öğe", "@items_one", "@items_other", "{n} item", "{n} items")
}

pub fn items_selected(N: usize) -> String {
	counted(N, "{n} öğe seçildi", "@selected_one", "@selected_other", "{n} item selected", "{n} items selected")
}

#[macro_export]
macro_rules! t {
	($s:literal) => {
		$crate::t($s)
	};
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_stored_locale_unpacks_into_its_texts() {

		assert!(LOCALE_CODES.len() > 40, "the locale files are embedded");
		let Dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fw-app/locales");
		for (I, &Code) in LOCALE_CODES.iter().enumerate() {
			let Packed = locale_blob(I).unwrap_or_else(|| panic!("{Code}: missing blob"));
			assert!(!Packed.is_empty(), "{Code}");
			let Unpacked = table(I as u16).expect("locale table");
			assert!(Unpacked.len() > 100, "{Code} has its texts");
			let Json = std::fs::read_to_string(Dir.join(format!("{Code}.json"))).unwrap();
			let Expected: HashMap<String, String> = serde_json::from_str(&Json).unwrap();
			let mut Valid = 0usize;
			for (K, V) in &Expected {
				if let Ok(Id) = u32::from_str_radix(K, 16) {
					Valid += 1;
					assert_eq!(Unpacked.get(Id), Some(V.as_str()), "{Code} key {K}");
				}
			}
			assert_eq!(Unpacked.len(), Valid, "{Code} entry count");
		}

	}

	#[test]
	fn en_keys_unique_and_nonempty() {

		let mut Seen = std::collections::HashSet::new();
		for (Tr, En) in crate::i18n_en::EN {
			assert!(Seen.insert(*Tr), "duplicate key {Tr:?}");
			assert!(!En.is_empty(), "empty English for {Tr:?}");
		}
		assert_eq!(EN.len(), crate::i18n_en::EN.len());

	}

	#[test]
	fn ids_match_the_tools() {
		assert_eq!(format!("{:08x}", key_id("Aranacak metin")), "29b4f21c");
	}

	#[test]
	fn codes_round_trip_and_windows_tags_match() {

		assert_eq!(Lang::from_code("tr"), Lang::Tr);
		assert_eq!(Lang::from_code("en"), Lang::En);
		assert_eq!(Lang::from_code("system"), Lang::System);
		assert_eq!(Lang::from_code("xx-YY"), Lang::System);
		assert_eq!(match_tag("tr-TR"), Lang::Tr);
		assert_eq!(match_tag("en-US"), Lang::En);
		let All = Lang::all();
		for &L in &All {
			assert_eq!(Lang::from_code(L.code()), L);
			assert!(!L.native_name().is_empty());
		}
		for &Code in RTL {
			let L = Lang::from_code(Code);
			assert!(L.is_rtl(), "{Code} should be marked RTL");
			assert!(All.contains(&L), "{Code} should be offered in Lang::all()");
		}
		assert_eq!(match_tag("ar-SA"), Lang::En);
		assert_eq!(match_tag("he-IL"), Lang::En);
		assert_eq!(match_tag("fa-IR"), Lang::En);
		if let Some(I) = LOCALE_CODES.iter().position(|&C| C == "de-DE") {
			assert_eq!(match_tag("de-AT"), Lang::Other(I as u16));
		}
		if let Some(I) = LOCALE_CODES.iter().position(|&C| C == "zh-Hant") {
			assert_eq!(match_tag("zh-TW"), Lang::Other(I as u16));
		}
		if let Some(I) = LOCALE_CODES.iter().position(|&C| C == "es-419") {
			assert_eq!(match_tag("es-MX"), Lang::Other(I as u16));
		}

	}

	#[test]
	fn arabic_relative_times_follow_the_number() {

		use fw_core::format::Relative::{Day, Hour, Minute, Now};
		assert_eq!(arabic_ago(Minute, 1), Some("منذ دقيقة"));
		assert_eq!(arabic_ago(Hour, 2), Some("منذ ساعتين"));
		for N in [3, 10, 103, 110] {
			assert_eq!(arabic_ago(Day, N), Some("منذ {n} أيام"), "{N}");
		}
		for N in [0, 11, 59, 99, 100, 101, 102, 111] {
			assert_eq!(arabic_ago(Minute, N), None, "{N}");
		}
		assert_eq!(arabic_ago(Now, 0), None);

	}

	#[test]
	fn turkish_is_identity_and_english_translates() {

		set(Lang::Tr);
		for (Tr, _) in crate::i18n_en::EN {
			assert_eq!(t(Tr), *Tr);
		}
		assert_eq!(items(1), "1 öğe");
		assert_eq!(pct(53.), "%53");
		set(Lang::En);
		assert_eq!(t("Yeni klasör"), "New folder");
		assert_eq!(items(1), "1 item");
		assert_eq!(items(3), "3 items");
		assert_eq!(items_selected(2), "2 items selected");
		assert_eq!(pct(53.), "53%");
		assert_eq!(td("Klasör bulunamadı: C:/x"), "Folder not found: C:/x");
		assert_eq!(td("Listeleme hatası (kod 87)"), "Listing error (code 87)");
		assert_eq!(td("FTP bağlantısı: zaman aşımı"), "FTP connection: timed out");
		assert_eq!(td("InternetConnect: zaman aşımı"), "InternetConnect: timed out");
		assert_eq!(td("FTP listeleme: bağlantı kesildi"), "FTP listing: the connection was lost");
		assert_eq!(td("Listeleme hatası (kod -5)"), "Listing error (code -5)");
		assert_eq!(td("bilinmeyen bir metin (kod 3)"), "bilinmeyen bir metin (code 3)", "a text nobody listed keeps its words");
		assert_eq!(td("rapor (kod yok).txt"), "rapor (kod yok).txt", "a file's name that only looks like it is left alone");
		assert_eq!(coded("Listeleme hatası (kod 87)"), Some(("Listeleme hatası", "87")));
		assert_eq!(coded("(kod 87)"), None);
		assert_eq!(coded("Listeleme hatası (kod )"), None);
		assert_eq!(td("kullanıcı dosyası.txt"), "kullanıcı dosyası.txt");
		assert_eq!(fw_core::format::size(1536), "1.50 KB");
		assert_eq!(relative_words(fw_core::format::Relative::Now, 0), "Just now");
		assert_eq!(
			relative_words(fw_core::format::Relative::Minute, 5),
			"{n} min ago"
		);
		assert_eq!(relative_words(fw_core::format::Relative::Day, 5), "{n} d ago");
		for I in 0..LOCALE_CODES.len() as u16 {
			set(Lang::Other(I));
			assert!(!table(I).unwrap().is_empty(), "{} is empty or unreadable", LOCALE_CODES[I as usize]);
			assert!(!t("Yeni klasör").is_empty());
			assert!(items(5).contains('5'));
			let Shown = t("Yeni klasör");
			assert!(Shown == "New folder" || english_of(Shown) == Some("New folder"), "{}: {Shown}", LOCALE_CODES[I as usize]);
			for Kind in [
				fw_core::format::Relative::Minute,
				fw_core::format::Relative::Hour,
				fw_core::format::Relative::Day,
			] {
				let Words = relative_words(Kind, 11);
				assert!(
					Words.contains("{n}"),
					"{}: {Words:?} has no number",
					LOCALE_CODES[I as usize]
				);
			}
		}
		let Ago = |Lang: Lang, Kind: fw_core::format::Relative, N: i64| {
			let Unit = match Kind {
				fw_core::format::Relative::Now => 0,
				fw_core::format::Relative::Minute => 60_000,
				fw_core::format::Relative::Hour => 3_600_000,
				fw_core::format::Relative::Day => 86_400_000,
			};
			let Show = move || {
				set(Lang);
				let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
				fw_core::format::datetime(now - N * Unit)
			};
			std::thread::spawn(Show).join().unwrap()
		};
		use fw_core::format::Relative::{Day, Hour, Minute, Now};
		let mut Wrong = Vec::new();
		for (Code, Kind, N, Want) in [
			("ar", Now, 0, "الآن"),
			("ar", Minute, 1, "منذ دقيقة"),
			("ar", Minute, 2, "منذ دقيقتين"),
			("ar", Minute, 3, "منذ 3 دقائق"),
			("ar", Minute, 10, "منذ 10 دقائق"),
			("ar", Minute, 11, "منذ 11 دقيقة"),
			("ar", Minute, 59, "منذ 59 دقيقة"),
			("ar", Hour, 1, "منذ ساعة"),
			("ar", Hour, 2, "منذ ساعتين"),
			("ar", Hour, 5, "منذ 5 ساعات"),
			("ar", Hour, 11, "منذ 11 ساعة"),
			("ar", Hour, 23, "منذ 23 ساعة"),
			("ar", Day, 1, "منذ يوم"),
			("ar", Day, 2, "منذ يومين"),
			("ar", Day, 5, "منذ 5 أيام"),
			("de-DE", Minute, 1, "vor 1 Min."),
			("de-DE", Minute, 5, "vor 5 Min."),
			("de-DE", Hour, 2, "vor 2 Std."),
			("de-DE", Day, 5, "vor 5 Tagen"),
			("ru-RU", Minute, 1, "1 мин назад"),
			("ru-RU", Minute, 5, "5 мин назад"),
			("ru-RU", Hour, 2, "2 ч назад"),
			("ru-RU", Day, 5, "5 дн. назад"),
			("en", Minute, 1, "1 min ago"),
			("en", Minute, 5, "5 min ago"),
			("en", Hour, 2, "2 h ago"),
			("en", Day, 5, "5 d ago"),
			("tr", Minute, 1, "1 dakika önce"),
			("tr", Minute, 5, "5 dakika önce"),
			("tr", Hour, 2, "2 saat önce"),
			("tr", Day, 5, "5 gün önce"),
		] {
			let Got = Ago(Lang::from_code(Code), Kind, N);
			if Got != Want {
				Wrong.push(format!("{Code}: {Got:?}, not {Want:?}"));
			}
		}
		assert!(Wrong.is_empty(), "relative times:\n{}", Wrong.join("\n"));
		if let Some(I) = LOCALE_CODES.iter().position(|&C| C == "zh-Hans") {
			set(Lang::Other(I as u16));
			assert_eq!(
				relative_words(fw_core::format::Relative::Minute, 5),
				"{n} 分钟前"
			);
			assert_eq!(
				relative_words(fw_core::format::Relative::Hour, 5),
				"{n} 小时前"
			);
			assert_eq!(relative_words(fw_core::format::Relative::Day, 5), "{n} 天前");
		}
		for (Code, N, Shown) in [
			("ar", 0, "0 عنصر"),
			("ar", 1, "1 عنصر"),
			("ar", 3, "3 عناصر"),
			("ar", 10, "10 عناصر"),
			("ar", 11, "11 عنصر"),
			("ar", 25, "25 عنصر"),
			("ar", 100, "100 عنصر"),
			("ar", 103, "103 عناصر"),
			("ru-RU", 5, "5 элементов"),
			("ru-RU", 11, "11 элементов"),
			("ru-RU", 21, "21 элемент"),
			("ru-RU", 111, "111 элементов"),
			("fr-FR", 0, "0 élément"),
			("fr-FR", 2, "2 éléments"),
			("de-DE", 21, "21 Elemente"),
			("pl-PL", 21, "21 elementów"),
		] {
			set(Lang::from_code(Code));
			assert_eq!(items(N), Shown, "{Code}");
		}
		set(Lang::from_code("ar"));
		assert_eq!(items_selected(25), "تم تحديد 25 عنصر");
		assert_eq!(items_selected(4), "تم تحديد 4 عناصر");
		for I in 0..LOCALE_CODES.len() as u16 {
			set(Lang::Other(I));
			for Key in ["@items_one", "@selected_one"] {
				assert!(template(Key).is_none_or(|s| s.contains("{n}")), "{} {Key}", LOCALE_CODES[I as usize]);
			}
		}
		set(Lang::Tr);
		assert_eq!(td("Listeleme hatası (kod 87)"), "Listeleme hatası (kod 87)", "Turkish is the text itself");
		assert_eq!(english_of("Yeni klasör"), Some("New folder"));
		assert_eq!(english_of("bambaşka bir metin"), None);
		assert_eq!(fw_core::format::size(1536), "1,50 KB");
		assert_eq!(relative_words(fw_core::format::Relative::Now, 0), "Az önce");
		assert_eq!(
			relative_words(fw_core::format::Relative::Minute, 5),
			"{n} dakika önce"
		);

	}
}

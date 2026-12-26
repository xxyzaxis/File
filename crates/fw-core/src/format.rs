use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use chrono::{Datelike, Local, TimeZone, Timelike};

static ENGLISH: AtomicBool = AtomicBool::new(false);
static DECIMAL: AtomicBool = AtomicBool::new(false);
static IEC: AtomicBool = AtomicBool::new(false);
static DATE_STYLE: AtomicU8 = AtomicU8::new(0);
static SYSTEM_FORMAT: std::sync::OnceLock<fn(&chrono::DateTime<Local>) -> Option<String>> = std::sync::OnceLock::new();
static SYSTEM_DATE: std::sync::OnceLock<fn(&chrono::DateTime<Local>) -> Option<String>> = std::sync::OnceLock::new();

pub fn set_system_format(F: fn(&chrono::DateTime<Local>) -> Option<String>) {
	let _ = SYSTEM_FORMAT.set(F);
}

pub fn set_system_date(F: fn(&chrono::DateTime<Local>) -> Option<String>) {
	let _ = SYSTEM_DATE.set(F);
}

fn local(Dt: &chrono::DateTime<Local>) -> String {
	SYSTEM_FORMAT.get().and_then(|F| F(Dt)).unwrap_or_else(|| Dt.format("%d.%m.%Y %H:%M").to_string())
}

fn local_date(Dt: &chrono::DateTime<Local>) -> String {
	SYSTEM_DATE.get().and_then(|F| F(Dt)).unwrap_or_else(|| Dt.format("%d.%m.%Y").to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateStyle {
	Relative,
	Local,
	Universal,
}

pub fn set_date_style(S: DateStyle) {
	DATE_STYLE.store(S as u8, Ordering::Relaxed);
}

fn date_style() -> DateStyle {
	match DATE_STYLE.load(Ordering::Relaxed) {
		0 => DateStyle::Relative,
		1 => DateStyle::Local,
		_ => DateStyle::Universal,
	}
}

pub fn set_decimal_sizes(On: bool) {
	DECIMAL.store(On, Ordering::Relaxed);
}

pub fn set_binary_prefixes(On: bool) {
	IEC.store(On, Ordering::Relaxed);
}

pub fn set_english(On: bool) {
	ENGLISH.store(On, Ordering::Relaxed);
}

#[derive(Clone, Debug, PartialEq)]
pub struct Units {
	pub bytes: &'static str,
	pub units: [&'static str; 5],
	pub iec: [&'static str; 5],
	pub mark: char,
}

static UNITS: std::sync::RwLock<Option<Units>> = std::sync::RwLock::new(None);

pub fn set_units(U: Option<Units>) {
	if let Ok(mut G) = UNITS.write() {
		*G = U;
	}
}

pub fn units_for(Code: &str) -> Option<Units> {

	const LATIN: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
	const LATIN_IEC: [&str; 5] = ["KiB", "MiB", "GiB", "TiB", "PiB"];
	const CYR: [&str; 5] = ["КБ", "МБ", "ГБ", "ТБ", "ПБ"];
	const CYR_IEC: [&str; 5] = ["КиБ", "МиБ", "ГиБ", "ТиБ", "ПиБ"];
	const ARABIC: [&str; 5] = ["كيلوبايت", "ميغابايت", "غيغابايت", "تيرابايت", "بيتابايت"];
	let (Bytes, Units, Iec, Mark) = match Code {
		"ru-RU" | "ru" | "uk-UA" | "uk" | "be-BY" | "be" => ("байт", CYR, CYR_IEC, ','),
		"bg" => ("байта", CYR, CYR_IEC, ','),
		"sr-Cyrl" | "sr" => ("бајтова", CYR, CYR_IEC, ','),
		"pl-PL" | "pl" => ("B", LATIN, LATIN_IEC, ','),
		"ar" => ("بايت", ARABIC, LATIN_IEC, '.'),
		_ => return None,
	};
	Some(Units { bytes: Bytes, units: Units, iec: Iec, mark: Mark })

}

pub type RelativeWords = fn(Relative, i64) -> &'static str;

static RELATIVE_WORDS: std::sync::OnceLock<RelativeWords> = std::sync::OnceLock::new();

pub fn set_relative_words(F: RelativeWords) {
	let _ = RELATIVE_WORDS.set(F);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relative {
	Now,
	Minute,
	Hour,
	Day,
}

fn english_relative(Kind: Relative) -> &'static str {
	match Kind {
		Relative::Now => "just now",
		Relative::Minute => "{n} min ago",
		Relative::Hour => "{n} h ago",
		Relative::Day => "{n} d ago",
	}
}

fn turkish_relative(Kind: Relative) -> &'static str {
	match Kind {
		Relative::Now => "az önce",
		Relative::Minute => "{n} dakika önce",
		Relative::Hour => "{n} saat önce",
		Relative::Day => "{n} gün önce",
	}
}

fn relative(Kind: Relative, N: i64, En: bool) -> String {

	let Template = match RELATIVE_WORDS.get() {
		Some(F) => F(Kind, N),
		None if En => english_relative(Kind),
		None => turkish_relative(Kind),
	};
	Template.replace("{n}", &N.to_string())

}

pub fn ago(Kind: Relative, N: i64) -> String {
	relative(Kind, N, ENGLISH.load(Ordering::Relaxed))
}

pub fn decimal_mark() -> char {
	match UNITS.read().ok().and_then(|G| G.as_ref().map(|U| U.mark)) {
		Some(M) => M,
		None if ENGLISH.load(Ordering::Relaxed) => '.',
		None => ',',
	}
}

pub fn size(Bytes: u64) -> String {

	let Decimal = DECIMAL.load(Ordering::Relaxed);
	size_with(Bytes, ENGLISH.load(Ordering::Relaxed), Decimal, !Decimal && IEC.load(Ordering::Relaxed))

}

pub fn size_in_step(Bytes: u64, Step: Option<usize>) -> String {

	let Some(Step) = Step else { return size(Bytes) };
	let Decimal = DECIMAL.load(Ordering::Relaxed);
	let Own = UNITS.read().ok().and_then(|G| G.clone());
	fixed_in(Bytes, Step, ENGLISH.load(Ordering::Relaxed), Decimal, !Decimal && IEC.load(Ordering::Relaxed), Own.as_ref())

}

fn fixed_in(Bytes: u64, Step: usize, En: bool, Decimal: bool, Iec: bool, Own: Option<&Units>) -> String {

	let Step = Step.min(5);
	let Unit = if Step == 0 && Bytes == 1 && En && Own.is_none() { "byte" } else { unit_names(En, Iec, Own)[Step] };
	let Mark = Own.map_or(if En { '.' } else { ',' }, |O| O.mark);
	let Group = if Mark == '.' { ',' } else if Own.is_some() { '\u{a0}' } else { '.' };
	let Parts: u128 = if Step < 2 { 1 } else { 100 };
	let Base: u128 = if Decimal { 1000 } else { 1024 };
	let N = (u128::from(Bytes) * Parts).div_ceil(Base.pow(Step as u32));
	let Digits = (N / Parts).to_string();
	let mut S = String::new();
	for (I, C) in Digits.chars().enumerate() {
		if I > 0 && (Digits.len() - I) % 3 == 0 {
			S.push(Group);
		}
		S.push(C);
	}
	if Parts > 1 {
		S.push_str(&format!("{Mark}{:02}", N % Parts));
	}
	format!("{S} {Unit}")

}

fn unit_names(En: bool, Iec: bool, Own: Option<&Units>) -> [&'static str; 6] {

	if let Some(O) = Own {
		let Names = if Iec { &O.iec } else { &O.units };
		return [O.bytes, Names[0], Names[1], Names[2], Names[3], Names[4]];
	}
	let Bytes = if En { "bytes" } else { "bayt" };
	if Iec { [Bytes, "KiB", "MiB", "GiB", "TiB", "PiB"] } else { [Bytes, "KB", "MB", "GB", "TB", "PB"] }

}

fn size_with(Bytes: u64, En: bool, Decimal: bool, Iec: bool) -> String {

	let Own = UNITS.read().ok().and_then(|G| G.clone());
	size_in(Bytes, En, Decimal, Iec, Own.as_ref())

}

fn size_in(Bytes: u64, En: bool, Decimal: bool, Iec: bool, Own: Option<&Units>) -> String {

	let Base: f64 = if Decimal { 1000.0 } else { 1024.0 };
	let Units = unit_names(En, Iec, Own);
	if (Bytes as f64) < Base {
		let Word = if Bytes == 1 && Units[0] == "bytes" { "byte" } else { Units[0] };
		return format!("{Bytes} {Word}");
	}
	let mut V = Bytes as f64;
	let mut U = 0;
	while V >= Base && U < Units.len() - 1 {
		V /= Base;
		U += 1;
	}
	while U < Units.len() - 1 && V >= 100.0 && (V + 0.5).floor() >= Base {
		V /= Base;
		U += 1;
	}
	let V = if V >= 100.0 {
		V
	} else if V >= 10.0 {
		(V * 10.0).round() / 10.0
	} else {
		(V * 100.0).round() / 100.0
	};
	let S = if V >= 100.0 {
		format!("{V:.0}")
	} else if V >= 10.0 {
		format!("{V:.1}")
	} else {
		format!("{V:.2}")
	};
	let S = match Own {
		Some(O) if O.mark != '.' => S.replace('.', &O.mark.to_string()),
		Some(_) => S,
		None if En => S,
		None => S.replace('.', ","),
	};
	format!("{S} {}", Units[U])

}

#[cfg(test)]
mod units_tests {
	use super::{fixed_in, size_in, units_for};

	#[test]
	fn a_size_in_a_fixed_unit_keeps_it_and_is_never_shown_as_nothing() {

		let Shown = |Bytes: u64, Step: usize| fixed_in(Bytes, Step, true, false, false, None);
		assert_eq!([Shown(0, 0), Shown(1, 0), Shown(1_234_567, 0)], ["0 bytes", "1 byte", "1,234,567 bytes"]);
		assert_eq!([Shown(0, 1), Shown(1, 1), Shown(1024, 1), Shown(1025, 1)], ["0 KB", "1 KB", "1 KB", "2 KB"]);
		assert_eq!([Shown(1, 2), Shown(1536 << 10, 2), Shown(5 << 40, 2)], ["0.01 MB", "1.50 MB", "5,242,880.00 MB"]);
		assert_eq!([Shown(0, 3), Shown(5 << 20, 3), Shown(1536 << 20, 3)], ["0.00 GB", "0.01 GB", "1.50 GB"]);
		assert!(Shown(u64::MAX, 3).ends_with(" GB"));
		assert_eq!(fixed_in(1_500_000, 1, true, true, false, None), "1,500 KB");
		assert_eq!(fixed_in(1536 << 20, 2, false, false, true, None), "1.536,00 MiB");
		assert_eq!(fixed_in(1536 << 20, 2, true, false, false, units_for("ru-RU").as_ref()), "1\u{a0}536,00 МБ");

	}

	#[test]
	fn a_cyrillic_language_has_its_own_size_names_and_comma() {

		let Ru = units_for("ru-RU").unwrap();
		assert_eq!(size_in(1536 * 1024, true, false, false, Some(&Ru)), "1,50 МБ");
		assert_eq!(size_in(14, true, false, false, Some(&Ru)), "14 байт");
		assert_eq!(size_in(1536, true, false, true, Some(&Ru)), "1,50 КиБ");
		assert!(units_for("de-DE").is_none(), "the others keep KB, MB");
		assert_eq!(size_in(1536, true, false, false, None), "1.50 KB");

	}

	#[test]
	fn polish_writes_a_decimal_comma_and_b_and_the_mac_codes_count() {

		let Pl = units_for("pl-PL").unwrap();
		assert_eq!(size_in(1536 * 1024, true, false, false, Some(&Pl)), "1,50 MB");
		assert_eq!(size_in(0, true, false, false, Some(&Pl)), "0 B");
		assert_eq!(size_in(1536, true, false, true, Some(&Pl)), "1,50 KiB");
		assert_eq!(units_for("pl"), Some(Pl));
		assert_eq!(units_for("ru"), units_for("ru-RU"));
		assert_eq!(units_for("sr"), units_for("sr-Cyrl"));
		assert!(units_for("zh-Hans").is_none());
		assert!(units_for("sr-Latn").is_none(), "Latin-script Serbian keeps KB, MB");

	}

	#[test]
	fn arabic_has_its_own_size_names_and_keeps_the_decimal_point() {

		let Ar = units_for("ar").expect("Arabic has its own size names");
		let Shown = |Bytes: u64| size_in(Bytes, true, false, false, Some(&Ar));
		assert_eq!(Shown(0), "0 بايت");
		assert_eq!(Shown(1), "1 بايت");
		assert_eq!(Shown(1023), "1023 بايت");
		assert_eq!(Shown(340 << 10), "340 كيلوبايت");
		assert_eq!(Shown(1536 << 10), "1.50 ميغابايت");
		assert_eq!(Shown(2_254_857_830), "2.10 غيغابايت");
		assert_eq!(Shown(1536 << 30), "1.50 تيرابايت");
		assert_eq!(Shown(1536 << 40), "1.50 بيتابايت");
		assert_eq!(size_in(1_500_000, true, true, false, Some(&Ar)), "1.50 ميغابايت", "powers of 1000 have the same names");
		assert_eq!(size_in(1536, true, false, true, Some(&Ar)), "1.50 KiB", "the IEC names stay Latin");
		assert_eq!(units_for("ru-RU").unwrap().mark, ',');
		assert_eq!(units_for("pl-PL").unwrap().mark, ',');
		assert!(units_for("fa-IR").is_none() && units_for("he-IL").is_none(), "Persian and Hebrew keep KB, MB");

	}

	#[test]
	fn a_size_that_rounds_up_to_the_base_moves_to_the_next_unit() {

		assert_eq!(size_in((1 << 20) - 1, true, false, false, None), "1.00 MB");
		assert_eq!(size_in(1 << 20, true, false, false, None), "1.00 MB");
		assert_eq!(size_in(999_960, true, true, false, None), "1.00 MB");
		assert_eq!(size_in(1000 * 1024, true, false, false, None), "1000 KB");
		assert_eq!(size_in(102_359, true, false, false, None), "100 KB");
		assert_eq!(size_in(10_236, true, false, false, None), "10.0 KB");
		assert_eq!(size_in(99_960, true, true, false, None), "100 KB");
		assert_eq!(size_in(9_996, true, true, false, None), "10.0 KB");

	}
}

pub fn datetime(Ms: i64) -> String {

	let Now = chrono::Utc::now().timestamp_millis();
	let (Style, En) = (date_style(), ENGLISH.load(Ordering::Relaxed));
	thread_local! {
		static KEPT: std::cell::RefCell<Vec<Option<(i64, u8, bool, i64, String)>>> = const { std::cell::RefCell::new(Vec::new()) };
	}
	let Stamp = Now.div_euclid(1000);
	let Slot = (((Ms as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)) >> 54) as usize;
	KEPT.with(|K| {
		let mut K = K.borrow_mut();
		if K.is_empty() {
			K.resize(1024, None);
		}
		if let Some((M, S, E, St, Text)) = &K[Slot]
			&& *M == Ms
			&& *S == Style as u8
			&& *E == En
			&& *St == Stamp
		{
			return Text.clone();
		}
		let Text = datetime_with(Ms, Style, Now, En);
		K[Slot] = Some((Ms, Style as u8, En, Stamp, Text.clone()));
		Text
	})

}

pub fn datetime_full(Ms: i64) -> String {
	datetime_with(Ms, DateStyle::Local, 0, false)
}

fn is_dos_epoch(Dt: &chrono::DateTime<Local>) -> bool {
	Dt.year() == 1980 && Dt.month() == 1 && Dt.day() == 1 && Dt.hour() == 0 && Dt.minute() == 0 && Dt.second() == 0 && Dt.timestamp_subsec_millis() == 0
}

pub fn date(Ms: i64) -> String {

	if Ms == 0 {
		return String::new();
	}
	let chrono::LocalResult::Single(Dt) = Local.timestamp_millis_opt(Ms) else { return String::new() };
	if is_dos_epoch(&Dt) {
		return String::new();
	}
	local_date(&Dt)

}

fn datetime_with(Ms: i64, Style: DateStyle, Now: i64, En: bool) -> String {

	if Ms == 0 {
		return String::new();
	}
	let chrono::LocalResult::Single(Dt) = Local.timestamp_millis_opt(Ms) else { return String::new() };
	if is_dos_epoch(&Dt) {
		return String::new();
	}
	match Style {
		DateStyle::Universal => Dt.format("%Y-%m-%d %H:%M").to_string(),
		DateStyle::Local => local(&Dt),
		DateStyle::Relative => {
			let Secs = (Now - Ms) / 1000;
			let (Kind, N) = match Secs {
				S if S < 0 => return local(&Dt),
				S if S < 45 => return relative(Relative::Now, 0, En),
				S if S < 3600 => match ((S + 30) / 60).max(1) {
					60 => (Relative::Hour, 1),
					N => (Relative::Minute, N),
				},
				S if S < 86_400 => (Relative::Hour, S / 3600),
				S if S < 7 * 86_400 => (Relative::Day, S / 86_400),
				_ => return local(&Dt),
			};
			relative(Kind, N, En)
		}
	}

}

pub fn filetime_to_unix_ms(Ft: u64) -> i64 {

	if Ft == 0 {
		return 0;
	}
	(Ft / 10_000) as i64 - 11_644_473_600_000

}

pub fn duration(Secs: u64) -> String {
	if Secs >= 3600 {
		format!("{}:{:02}:{:02}", Secs / 3600, Secs / 60 % 60, Secs % 60)
	} else {
		format!("{}:{:02}", Secs / 60, Secs % 60)
	}
}

pub fn duration_secs_from_100ns(Ticks: u64) -> Option<u64> {

	if Ticks == 0 {
		return None;
	}
	Some((Ticks.saturating_add(5_000_000) / 10_000_000).max(1))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn sizes() {

		assert_eq!(size(0), "0 bayt");
		assert_eq!(size(1023), "1023 bayt");
		assert_eq!(size(1024), "1,00 KB");
		assert_eq!(size(1536), "1,50 KB");
		assert_eq!(size(10 * 1024 * 1024 + 1), "10,0 MB");
		assert_eq!(size(500 * 1024 * 1024 * 1024), "500 GB");

	}

	#[test]
	fn relative_and_formats() {

		let Now = 1_800_000_000_000i64;
		assert_eq!(datetime_with(Now - 10_000, DateStyle::Relative, Now, false), "az önce");
		assert_eq!(datetime_with(Now - 5 * 60_000, DateStyle::Relative, Now, false), "5 dakika önce");
		assert_eq!(datetime_with(Now - 3 * 3_600_000, DateStyle::Relative, Now, true), "3 h ago");
		assert_eq!(datetime_with(Now - 3_569_000, DateStyle::Relative, Now, true), "59 min ago");
		assert_eq!(datetime_with(Now - 3_570_000, DateStyle::Relative, Now, true), "1 h ago");
		assert_eq!(datetime_with(Now - 3_599_000, DateStyle::Relative, Now, true), "1 h ago");
		assert_eq!(datetime_with(Now - 2 * 86_400_000, DateStyle::Relative, Now, false), "2 gün önce");
		assert!(datetime_with(Now - 30 * 86_400_000, DateStyle::Relative, Now, false).contains('.'));
		assert_eq!(datetime_with(Now, DateStyle::Universal, Now, false).len(), 16);
		fn german(Kind: Relative, N: i64) -> &'static str {
			match Kind {
				Relative::Day if N == 1 => "gestern",
				Relative::Now => "gerade eben",
				Relative::Minute => "vor {n} Min.",
				Relative::Hour => "vor {n} Std.",
				Relative::Day => "vor {n} Tagen",
			}
		}
		set_relative_words(german);
		for En in [false, true] {
			assert_eq!(datetime_with(Now - 10_000, DateStyle::Relative, Now, En), "gerade eben");
			assert_eq!(datetime_with(Now - 5 * 60_000, DateStyle::Relative, Now, En), "vor 5 Min.");
			assert_eq!(datetime_with(Now - 3 * 3_600_000, DateStyle::Relative, Now, En), "vor 3 Std.");
			assert_eq!(datetime_with(Now - 2 * 86_400_000, DateStyle::Relative, Now, En), "vor 2 Tagen");
			assert_eq!(datetime_with(Now - 86_400_000, DateStyle::Relative, Now, En), "gestern");
		}
		assert_eq!(size_with(1500, false, true, false), "1,50 KB");
		assert_eq!(size_with(1500, false, false, false), "1,46 KB");
		assert_eq!(size_with(1500, true, false, true), "1.46 KiB");
		assert_eq!(size_with(3 * 1024 * 1024 * 1024, true, false, true), "3.00 GiB");
		assert_eq!(size_with(512, true, false, true), "512 bytes");

	}

	#[test]
	fn filetime() {

		assert_eq!(filetime_to_unix_ms(125_911_584_000_000_000), 946_684_800_000);
		assert_eq!(filetime_to_unix_ms(0), 0);

	}

	#[test]
	fn a_date_has_no_time() {

		let Ms = 1_800_000_000_000i64;
		let Day = date(Ms);
		assert!(!Day.is_empty());
		assert!(!Day.contains(':'), "no time: {Day}");
		assert!(Day.contains("2027") || Day.contains("27"), "the year is there: {Day}");
		assert_eq!(date(0), "");
		let Oldest = datetime_with(-11_644_473_600_000, DateStyle::Universal, 0, false);
		assert!(Oldest.starts_with("1601-01-01") || Oldest.starts_with("1600-12-31"), "{Oldest}");
		assert!(!date(-1_000_000_000_000).is_empty(), "a 1938 date is shown");

	}

	#[test]
	fn a_date_asked_for_twice_is_the_same_text_and_a_neighbour_does_not_get_it() {

		let Ms = chrono::Utc::now().timestamp_millis() - 40 * 86_400_000;
		let First = datetime(Ms);
		assert_eq!(First, datetime(Ms));
		let Other = Ms - 123 * 86_400_000;
		assert_ne!(datetime(Other), First);
		assert_eq!(datetime(Ms), First, "the other date did not spoil this one");
		assert_eq!(datetime(0), "", "no time stays empty");

	}

	#[test]
	fn the_dos_epoch_is_no_date() {

		let Epoch = Local.with_ymd_and_hms(1980, 1, 1, 0, 0, 0).earliest().expect("local midnight on 1 January 1980").timestamp_millis();
		for Style in [DateStyle::Relative, DateStyle::Local, DateStyle::Universal] {
			assert_eq!(datetime_with(Epoch, Style, 0, true), "", "the epoch is blank in {Style:?}");
		}
		assert_eq!(date(Epoch), "", "the epoch day is blank");
		assert!(!datetime_with(Epoch + 30_000, DateStyle::Universal, 0, true).is_empty(), "a real time that morning still shows");
		assert!(!date(Epoch + 86_400_000).is_empty(), "the next day still shows");

	}

	#[test]
	fn duration_formats_minutes_hours_and_multi_day_totals() {

		assert_eq!(duration(0), "0:00");
		assert_eq!(duration(7), "0:07");
		assert_eq!(duration(59), "0:59");
		assert_eq!(duration(60), "1:00");
		assert_eq!(duration(205), "3:25");
		assert_eq!(duration(3599), "59:59");
		assert_eq!(duration(3600), "1:00:00");
		assert_eq!(duration(3765), "1:02:45");
		assert_eq!(duration(94_205), "26:10:05");

	}

	#[test]
	fn duration_secs_from_100ns_rounds_and_clamps_subsecond() {

		assert_eq!(duration_secs_from_100ns(0), None);
		assert_eq!(duration_secs_from_100ns(1), Some(1));
		assert_eq!(duration_secs_from_100ns(4_000_000), Some(1));
		assert_eq!(duration_secs_from_100ns(14_999_999), Some(1));
		assert_eq!(duration_secs_from_100ns(15_000_000), Some(2));
		assert_eq!(duration_secs_from_100ns(50 * 16_000_000), Some(80));
		assert_eq!(duration_secs_from_100ns(u64::MAX), Some(u64::MAX / 10_000_000));

	}
}

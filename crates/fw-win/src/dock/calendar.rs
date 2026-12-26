pub const MIN_YEAR: i32 = 1900;
pub const MAX_YEAR: i32 = 2100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
	Tr,
	En,
	Es,
	Locale(&'static str),
}

struct LocaleNames {
	months: [&'static str; 12],
	days: [&'static str; 7],
	short: [&'static str; 7],
}

fn locale_names(Locale: &'static str) -> Option<&'static LocaleNames> {

	use std::collections::HashMap;
	use std::sync::{Mutex, OnceLock};
	static KEPT: OnceLock<Mutex<HashMap<&'static str, Option<&'static LocaleNames>>>> = OnceLock::new();
	let mut Kept = KEPT.get_or_init(Default::default).lock().unwrap_or_else(|E| E.into_inner());
	*Kept.entry(Locale).or_insert_with(|| read_locale_names(Locale).map(|N| &*Box::leak(Box::new(N))))

}

fn read_locale_names(Locale: &str) -> Option<LocaleNames> {

	use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SABBREVDAYNAME1, LOCALE_SDAYNAME1, LOCALE_SMONTHNAME1, LOCALE_SSHORTESTDAYNAME1};
	let Name: Vec<u16> = Locale.encode_utf16().chain(std::iter::once(0)).collect();
	let Read = |What: u32| -> Option<&'static str> {
		let mut Buf = [0u16; 80];
		let N = unsafe { GetLocaleInfoEx(windows::core::PCWSTR(Name.as_ptr()), What, Some(&mut Buf)) };
		let Text = String::from_utf16_lossy(&Buf[..(N.max(1) as usize - 1).min(Buf.len())]);
		(N > 1).then(|| &*Box::leak(capital(&Text).into_boxed_str()))
	};
	let Months: Vec<&'static str> = (0..12).map(|I| Read(LOCALE_SMONTHNAME1 + I)).collect::<Option<_>>()?;
	let Days: Vec<&'static str> = (0..7).map(|I| Read(LOCALE_SDAYNAME1 + I)).collect::<Option<_>>()?;
	let Short: Vec<&'static str> = (0..7).map(|I| Read(LOCALE_SSHORTESTDAYNAME1 + I).or_else(|| Read(LOCALE_SABBREVDAYNAME1 + I))).collect::<Option<_>>()?;
	Some(LocaleNames { months: Months.try_into().ok()?, days: Days.try_into().ok()?, short: Short.try_into().ok()? })

}

fn capital(Word: &str) -> String {

	let mut C = Word.chars();
	C.next().map(|F| F.to_uppercase().chain(C).collect()).unwrap_or_default()

}

fn locale_long_date(D: Date, Locale: &str) -> Option<String> {

	use windows::Win32::Foundation::SYSTEMTIME;
	use windows::Win32::Globalization::{ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx};
	let Name: Vec<u16> = Locale.encode_utf16().chain(std::iter::once(0)).collect();
	let Format: Vec<u16> = "dddd, d MMMM yyyy".encode_utf16().chain(std::iter::once(0)).collect();
	let St = SYSTEMTIME { wYear: u16::try_from(D.year).ok()?, wMonth: u16::from(D.month), wDay: u16::from(D.day), ..Default::default() };
	let mut Buf = [0u16; 128];
	let N = unsafe {
		GetDateFormatEx(windows::core::PCWSTR(Name.as_ptr()), ENUM_DATE_FORMATS_FLAGS(0), Some(&St), windows::core::PCWSTR(Format.as_ptr()), Some(&mut Buf), windows::core::PCWSTR::null())
	};
	(N > 1).then(|| capital(&String::from_utf16_lossy(&Buf[..N as usize - 1])))

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalendarLocale {
	Turkish,
	English,
	System,
	Named(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
	pub year: i32,
	pub month: u8,
	pub day: u8,
}

pub fn is_leap(Year: i32) -> bool {
	(Year % 4 == 0 && Year % 100 != 0) || Year % 400 == 0
}

pub fn days_in_month(Year: i32, Month: u8) -> u8 {
	match Month {
		1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
		4 | 6 | 9 | 11 => 30,
		2 if is_leap(Year) => 29,
		2 => 28,
		_ => 0,
	}
}

pub fn days_from_civil(Year: i32, Month: u8, Day: u8) -> i64 {

	let Y = i64::from(Year) - i64::from(Month <= 2);
	let Era = Y.div_euclid(400);
	let Yoe = Y.rem_euclid(400);
	let M = i64::from(Month);
	let Doy = (153 * (if M > 2 { M - 3 } else { M + 9 }) + 2) / 5 + i64::from(Day) - 1;
	let Doe = Yoe * 365 + Yoe / 4 - Yoe / 100 + Doy;
	Era * 146_097 + Doe - 719_468

}

pub fn civil_from_days(Days: i64) -> (i32, u8, u8) {

	let Z = Days + 719_468;
	let Era = Z.div_euclid(146_097);
	let Doe = Z.rem_euclid(146_097);
	let Yoe = (Doe - Doe / 1_460 + Doe / 36_524 - Doe / 146_096) / 365;
	let Doy = Doe - (365 * Yoe + Yoe / 4 - Yoe / 100);
	let Mp = (5 * Doy + 2) / 153;
	let Day = (Doy - (153 * Mp + 2) / 5 + 1) as u8;
	let Month = (if Mp < 10 { Mp + 3 } else { Mp - 9 }) as u8;
	let Year = (Yoe + Era * 400 + i64::from(Month <= 2)) as i32;
	(Year, Month, Day)

}

impl Date {
	pub fn new(Year: i32, Month: u8, Day: u8) -> Option<Date> {
		((1..=12).contains(&Month) && Day >= 1 && Day <= days_in_month(Year, Month)).then_some(Date { year: Year, month: Month, day: Day })
	}

	pub fn first() -> Date {
		Date { year: MIN_YEAR, month: 1, day: 1 }
	}

	pub fn last() -> Date {
		Date { year: MAX_YEAR, month: 12, day: 31 }
	}

	pub fn days(self) -> i64 {
		days_from_civil(self.year, self.month, self.day)
	}

	pub fn from_days(Days: i64) -> Date {

		let (Year, Month, Day) = civil_from_days(Days);
		Date { year: Year, month: Month, day: Day }

	}

	pub fn weekday(self) -> u8 {
		(self.days() + 3).rem_euclid(7) as u8
	}

	pub fn add_days(self, N: i64) -> Date {
		Date::from_days(self.days() + N).clamped()
	}

	pub fn add_months(self, N: i32) -> Date {

		let Index = self.year * 12 + i32::from(self.month) - 1 + N;
		let (Year, Month) = (Index.div_euclid(12), (Index.rem_euclid(12) + 1) as u8);
		let Day = self.day.min(days_in_month(Year, Month));
		Date { year: Year, month: Month, day: Day }.clamped()

	}

	pub fn clamped(self) -> Date {
		if self < Date::first() {
			Date::first()
		} else if self > Date::last() {
			Date::last()
		} else {
			self
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
	pub date: Date,
	pub in_month: bool,
	pub today: bool,
}

pub type Grid = [[Cell; 7]; 6];

pub fn row_iso_week(Row: &[Cell; 7]) -> u8 {

	let Thursday = Row[usize::from((3 + 7 - Row[0].date.weekday()) % 7)].date;
	let SinceJanuary = Thursday.days() - days_from_civil(Thursday.year, 1, 1);
	(SinceJanuary / 7 + 1) as u8

}

pub fn month_grid(Year: i32, Month: u8, FirstDow: u8, Today: Option<Date>) -> Grid {

	let Month = Month.clamp(1, 12);
	let First = Date { year: Year, month: Month, day: 1 };
	let Back = i64::from((First.weekday() + 7 - FirstDow % 7) % 7);
	let Start = First.days() - Back;
	std::array::from_fn(|Row| {
		std::array::from_fn(|Col| {
			let Date = Date::from_days(Start + (Row * 7 + Col) as i64);
			Cell { date: Date, in_month: Date.year == Year && Date.month == Month, today: Today == Some(Date) }
		})
	})

}

pub fn parse_first_dow(Text: &str) -> u8 {
	Text.trim().parse::<u8>().ok().filter(|N| *N <= 6).unwrap_or(0)
}

pub fn column_weekdays(FirstDow: u8) -> [u8; 7] {
	std::array::from_fn(|I| (FirstDow % 7 + I as u8) % 7)
}

const MONTHS_TR: [&str; 12] = ["Ocak", "Şubat", "Mart", "Nisan", "Mayıs", "Haziran", "Temmuz", "Ağustos", "Eylül", "Ekim", "Kasım", "Aralık"];
const MONTHS_EN: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS_TR: [&str; 7] = ["Pazartesi", "Salı", "Çarşamba", "Perşembe", "Cuma", "Cumartesi", "Pazar"];
const DAYS_EN: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const DAYS_SHORT_TR: [&str; 7] = ["Pt", "Sa", "Ça", "Pe", "Cu", "Ct", "Pz"];
const DAYS_SHORT_EN: [&str; 7] = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"];
const MONTHS_ES: [&str; 12] = ["Enero", "Febrero", "Marzo", "Abril", "Mayo", "Junio", "Julio", "Agosto", "Septiembre", "Octubre", "Noviembre", "Diciembre"];
const DAYS_ES: [&str; 7] = ["Lunes", "Martes", "Miércoles", "Jueves", "Viernes", "Sábado", "Domingo"];
const DAYS_SHORT_ES: [&str; 7] = ["Lu", "Ma", "Mi", "Ju", "Vi", "Sá", "Do"];

pub fn month_name(Month: u8, Lang: Lang) -> &'static str {

	let Table = match Lang {
		Lang::Tr => &MONTHS_TR,
		Lang::Es => &MONTHS_ES,
		Lang::En => &MONTHS_EN,
		Lang::Locale(L) => locale_names(L).map_or(&MONTHS_EN, |N| &N.months),
	};
	Table.get(usize::from(Month).wrapping_sub(1)).copied().unwrap_or("")

}

pub fn day_name(Weekday: u8, Lang: Lang) -> &'static str {

	let Table = match Lang {
		Lang::Tr => &DAYS_TR,
		Lang::Es => &DAYS_ES,
		Lang::En => &DAYS_EN,
		Lang::Locale(L) => locale_names(L).map_or(&DAYS_EN, |N| &N.days),
	};
	Table.get(usize::from(Weekday)).copied().unwrap_or("")

}

pub fn day_short(Weekday: u8, Lang: Lang) -> &'static str {

	let Table = match Lang {
		Lang::Tr => &DAYS_SHORT_TR,
		Lang::Es => &DAYS_SHORT_ES,
		Lang::En => &DAYS_SHORT_EN,
		Lang::Locale(L) => locale_names(L).map_or(&DAYS_SHORT_EN, |N| &N.short),
	};
	Table.get(usize::from(Weekday)).copied().unwrap_or("")

}

pub fn month_title(Year: i32, Month: u8, Lang: Lang) -> String {
	format!("{} {}", month_name(Month, Lang), Year)
}

pub fn long_date(D: Date, Lang: Lang) -> String {
	match Lang {
		Lang::Tr => format!("{} {} {} {}", D.day, month_name(D.month, Lang), D.year, day_name(D.weekday(), Lang)),
		Lang::En => format!("{}, {} {}, {}", day_name(D.weekday(), Lang), month_name(D.month, Lang), D.day, D.year),
		Lang::Es => format!("{}, {} de {} de {}", day_name(D.weekday(), Lang), D.day, month_name(D.month, Lang).to_lowercase(), D.year),
		Lang::Locale(L) => locale_long_date(D, L).unwrap_or_else(|| long_date(D, Lang::En)),
	}
}

#[derive(Default)]
pub struct LocalizedLabels {
	lang: Option<CalendarLocale>,
	month_key: Option<(i32, u8)>,
	date_key: Option<Date>,
	month_title: String,
	long_date: String,
	weekdays: [String; 7],
}

impl LocalizedLabels {
	pub fn update(&mut self, Lang: CalendarLocale, Year: i32, Month: u8, Today: Date) {

		if self.lang != Some(Lang) {
			self.weekdays = std::array::from_fn(|Weekday| {
				windows_weekday_short(Lang, Weekday as u8)
					.unwrap_or_else(|| day_short(Weekday as u8, fallback_lang(Lang)).to_owned())
			});
			self.lang = Some(Lang);
			self.month_key = None;
			self.date_key = None;
		}
		if self.month_key != Some((Year, Month)) {
			self.month_title = windows_month_title(Year, Month, Lang)
				.unwrap_or_else(|| month_title(Year, Month, fallback_lang(Lang)));
			self.month_key = Some((Year, Month));
		}
		if self.date_key != Some(Today) {
			self.long_date = windows_long_date(Today, Lang).unwrap_or_else(|| long_date(Today, fallback_lang(Lang)));
			self.date_key = Some(Today);
		}

	}

	pub fn month_title(&self) -> &str {
		&self.month_title
	}

	pub fn long_date(&self) -> &str {
		&self.long_date
	}

	pub fn day_short(&self, Weekday: u8) -> &str {
		self.weekdays.get(usize::from(Weekday)).map_or("", String::as_str)
	}
}

fn fallback_lang(Lang: CalendarLocale) -> Lang {
	match Lang {
		CalendarLocale::Turkish => Lang::Tr,
		CalendarLocale::English | CalendarLocale::System | CalendarLocale::Named(_) => Lang::En,
	}
}

fn windows_locale_name(Lang: CalendarLocale) -> (Vec<u16>, bool) {

	let Name = match Lang {
		CalendarLocale::Turkish => "tr-TR",
		CalendarLocale::English => "en-US",
		CalendarLocale::Named(Name) => Name,
		CalendarLocale::System => return (Vec::new(), true),
	};
	(Name.encode_utf16().chain(std::iter::once(0)).collect(), false)

}

fn windows_date(
	Date: Date,
	Lang: CalendarLocale,
	Flags: windows::Win32::Globalization::ENUM_DATE_FORMATS_FLAGS,
	Pattern: Option<&str>,
) -> Option<String> {

	use windows::Win32::Foundation::SYSTEMTIME;
	use windows::Win32::Globalization::GetDateFormatEx;
	use windows::core::PCWSTR;
	let (LocaleName, UseUserLocale) = windows_locale_name(Lang);
	let Locale = if UseUserLocale { PCWSTR::null() } else { PCWSTR(LocaleName.as_ptr()) };
	let Date = SYSTEMTIME { wYear: Date.year as u16, wMonth: u16::from(Date.month), wDay: u16::from(Date.day), ..Default::default() };
	let PatternWide: Vec<u16> = Pattern.map(|Value| Value.encode_utf16().chain(std::iter::once(0)).collect()).unwrap_or_default();
	let Pattern = if PatternWide.is_empty() { PCWSTR::null() } else { PCWSTR(PatternWide.as_ptr()) };
	let Required = unsafe { GetDateFormatEx(Locale, Flags, Some(&Date), Pattern, None, PCWSTR::null()) };
	if Required <= 1 {
		return None;
	}
	let mut Buffer = vec![0u16; Required as usize];
	let Written = unsafe { GetDateFormatEx(Locale, Flags, Some(&Date), Pattern, Some(&mut Buffer), PCWSTR::null()) };
	(Written > 1).then(|| String::from_utf16_lossy(&Buffer[..Written as usize - 1]))

}

fn windows_month_title(Year: i32, Month: u8, Lang: CalendarLocale) -> Option<String> {

	use windows::Win32::Globalization::{ENUM_DATE_FORMATS_FLAGS, LOCALE_SYEARMONTH};
	let Pattern = windows_locale_text(Lang, LOCALE_SYEARMONTH)?;
	windows_date(Date { year: Year, month: Month, day: 1 }, Lang, ENUM_DATE_FORMATS_FLAGS(0), Some(&Pattern))

}

fn windows_long_date(Date: Date, Lang: CalendarLocale) -> Option<String> {

	use windows::Win32::Globalization::DATE_LONGDATE;
	windows_date(Date, Lang, DATE_LONGDATE, None)

}

fn windows_weekday_short(Lang: CalendarLocale, Weekday: u8) -> Option<String> {

	use windows::Win32::Globalization::{LOCALE_SABBREVDAYNAME1, LOCALE_SSHORTESTDAYNAME1};
	let Offset = u32::from(Weekday % 7);
	for Kind in [LOCALE_SSHORTESTDAYNAME1 + Offset, LOCALE_SABBREVDAYNAME1 + Offset] {
		if let Some(Value) = windows_locale_text(Lang, Kind).filter(|Value| !Value.is_empty()) {
			return Some(Value);
		}
	}
	None

}

fn windows_locale_text(Lang: CalendarLocale, Kind: u32) -> Option<String> {

	use windows::Win32::Globalization::GetLocaleInfoEx;
	use windows::core::PCWSTR;
	let (LocaleName, UseUserLocale) = windows_locale_name(Lang);
	let Locale = if UseUserLocale { PCWSTR::null() } else { PCWSTR(LocaleName.as_ptr()) };
	let mut Buffer = [0u16; 128];
	let Length = unsafe { GetLocaleInfoEx(Locale, Kind, Some(&mut Buffer)) };
	(Length > 1).then(|| String::from_utf16_lossy(&Buffer[..Length as usize - 1]))

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
	Left,
	Right,
	Up,
	Down,
	PageUp,
	PageDown,
	Home,
}

impl Key {
	pub fn from_name(Name: &str) -> Option<Key> {
		Some(match Name {
			"left" => Key::Left,
			"right" => Key::Right,
			"up" => Key::Up,
			"down" => Key::Down,
			"pageup" => Key::PageUp,
			"pagedown" => Key::PageDown,
			"home" => Key::Home,
			_ => return None,
		})
	}
}

pub fn key_target(Chosen: Date, Key: Key, Today: Date) -> Date {
	match Key {
		Key::Left => Chosen.add_days(-1),
		Key::Right => Chosen.add_days(1),
		Key::Up => Chosen.add_days(-7),
		Key::Down => Chosen.add_days(7),
		Key::PageUp => Chosen.add_months(-1),
		Key::PageDown => Chosen.add_months(1),
		Key::Home => Today.clamped(),
	}
}

pub fn first_day_of_week() -> u8 {

	use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IFIRSTDAYOFWEEK};
	use windows::core::PCWSTR;
	let mut Buf = [0u16; 8];
	let N = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut Buf)) };
	if N > 1 { parse_first_dow(&crate::wide::from_wide(&Buf)) } else { 0 }

}

pub fn with_seconds(Pattern: &str) -> String {

	if Pattern.contains('s') {
		return Pattern.to_string();
	}
	let Some(At) = Pattern.find("mm") else { return "HH:mm:ss".to_string() };
	let Sep: String = Pattern[..At].chars().rev().take_while(|C| !C.is_alphabetic()).collect::<Vec<_>>().into_iter().rev().collect();
	let Sep = if Sep.is_empty() { ":" } else { Sep.as_str() };
	let End = At + 2;
	format!("{}{Sep}ss{}", &Pattern[..End], &Pattern[End..])

}

fn locale_text(Lctype: u32) -> String {
	windows_locale_text(CalendarLocale::System, Lctype).unwrap_or_default()
}

pub fn long_time_pattern() -> String {

	use windows::Win32::Globalization::{LOCALE_SSHORTTIME, LOCALE_STIMEFORMAT};
	let Long = locale_text(LOCALE_STIMEFORMAT);
	if Long.contains('s') { Long } else { with_seconds(&locale_text(LOCALE_SSHORTTIME)) }

}

pub fn today() -> Date {

	let T = super::clock::local_time();
	Date { year: i32::from(T.year), month: T.month, day: T.day }.clamped()

}

#[cfg(test)]
mod tests {
	use super::*;

	fn d(Y: i32, M: u8, Day: u8) -> Date {
		Date::new(Y, M, Day).unwrap()
	}

	#[test]
	fn leap_years_follow_the_gregorian_rule() {

		for (Y, Leap) in [(1900, false), (1904, true), (2000, true), (2024, true), (2026, false), (2028, true), (2100, false)] {
			assert_eq!(is_leap(Y), Leap, "{Y}");
			assert_eq!(days_in_month(Y, 2), if Leap { 29 } else { 28 }, "{Y}");
		}
		assert_eq!([1, 3, 4, 6, 11, 12].map(|m| days_in_month(2026, m)), [31, 31, 30, 30, 30, 31]);
		assert_eq!(days_in_month(2026, 0), 0);
		assert_eq!(days_in_month(2026, 13), 0);

	}

	#[test]
	fn dates_that_do_not_exist_are_refused() {

		assert!(Date::new(2024, 2, 29).is_some());
		assert!(Date::new(2026, 2, 29).is_none());
		assert!(Date::new(1900, 2, 29).is_none());
		assert!(Date::new(2026, 4, 31).is_none());
		assert!(Date::new(2026, 0, 1).is_none());
		assert!(Date::new(2026, 12, 0).is_none());

	}

	#[test]
	fn the_day_count_and_the_weekday_are_exact_across_the_whole_range() {

		assert_eq!(days_from_civil(1970, 1, 1), 0);
		assert_eq!(d(1970, 1, 1).weekday(), 3, "a Thursday");
		assert_eq!(d(1900, 1, 1).weekday(), 0);
		assert_eq!(d(2000, 1, 1).weekday(), 5);
		assert_eq!(d(2026, 11, 12).weekday(), 3);
		assert_eq!(d(2100, 12, 31).weekday(), 4);
		assert_eq!(d(2024, 2, 29).weekday(), 3);
		let (mut Day, mut Wd) = (Date::first().days(), Date::first().weekday());
		let End = Date::last().days();
		while Day <= End {
			let Date = Date::from_days(Day);
			assert_eq!(Date.days(), Day);
			assert_eq!(Date.weekday(), Wd);
			assert_eq!(Date::new(Date.year, Date.month, Date.day), Some(Date));
			Day += 1;
			Wd = (Wd + 1) % 7;
		}

	}

	#[test]
	fn days_and_months_are_added_and_held_inside_the_panels_years() {

		assert_eq!(d(2026, 11, 30).add_days(1), d(2026, 12, 1));
		assert_eq!(d(2026, 1, 1).add_days(-1), d(2025, 12, 31));
		assert_eq!(d(2024, 2, 28).add_days(1), d(2024, 2, 29));
		assert_eq!(d(2026, 2, 28).add_days(1), d(2026, 3, 1));
		assert_eq!(d(2026, 3, 31).add_months(1), d(2026, 4, 30), "a day the month does not have becomes its last");
		assert_eq!(d(2024, 1, 31).add_months(1), d(2024, 2, 29));
		assert_eq!(d(2026, 12, 15).add_months(1), d(2027, 1, 15));
		assert_eq!(d(2026, 1, 15).add_months(-1), d(2025, 12, 15));
		assert_eq!(d(2026, 11, 12).add_months(-23), d(2024, 12, 12));
		assert_eq!(d(1900, 1, 1).add_days(-1), d(1900, 1, 1));
		assert_eq!(d(1900, 1, 20).add_months(-1), d(1900, 1, 1), "clamped to the first day of the first year");
		assert_eq!(d(2100, 12, 31).add_days(1), d(2100, 12, 31));
		assert_eq!(d(2100, 12, 5).add_months(1), d(2100, 12, 31));

	}

	#[test]
	fn a_grid_is_six_rows_of_seven_starting_on_the_first_day_of_the_week() {

		let G = month_grid(2026, 11, 0, None);
		assert_eq!(G[0][0].date, d(2026, 10, 26));
		assert!(!G[0][0].in_month);
		assert_eq!(G[0][6].date, d(2026, 11, 1));
		assert!(G[0][6].in_month);
		let G = month_grid(2026, 11, 6, None);
		assert_eq!(G[0][0].date, d(2026, 11, 1));
		assert!(G[0][0].in_month);
		assert_eq!(G[5][6].date, d(2026, 12, 12));
		for First in 0..7 {
			let G = month_grid(2026, 2, First, None);
			let Flat: Vec<Date> = G.iter().flatten().map(|C| C.date).collect();
			assert_eq!(Flat.len(), 42);
			assert!(Flat.windows(2).all(|w| w[1].days() == w[0].days() + 1), "first day {First}");
			for (I, Wd) in column_weekdays(First).into_iter().enumerate() {
				assert_eq!(G[0][I].date.weekday(), Wd, "first day {First}, column {I}");
			}
			assert_eq!(G.iter().flatten().filter(|C| C.in_month).count(), 28, "February 2026");
		}

	}

	#[test]
	fn leap_february_and_the_month_lengths_show_in_the_grid() {

		let InMonth = |Y, M| month_grid(Y, M, 0, None).iter().flatten().filter(|C| C.in_month).count();
		assert_eq!(InMonth(2024, 2), 29);
		assert_eq!(InMonth(2023, 2), 28);
		assert_eq!(InMonth(1900, 2), 28, "1900 is not a leap year");
		assert_eq!(InMonth(2000, 2), 29);
		assert_eq!(InMonth(2100, 2), 28);
		for M in 1..=12 {
			assert_eq!(InMonth(2026, M), usize::from(days_in_month(2026, M)), "month {M}");
		}

	}

	#[test]
	fn iso_weeks_follow_the_rows_thursday_across_new_year() {

		let Weeks = |Y, M, Start| month_grid(Y, M, Start, None).each_ref().map(row_iso_week);
		assert_eq!(Weeks(2026, 12, 0), [49, 50, 51, 52, 53, 1]);
		assert_eq!(Weeks(2027, 1, 6), [53, 1, 2, 3, 4, 5]);
		assert_eq!(Weeks(2024, 12, 0), [48, 49, 50, 51, 52, 1]);
		for Start in 0..7 {
			let Grid = month_grid(2021, 1, Start, None);
			let Row = Grid.iter().find(|Row| Row.iter().any(|C| C.date == d(2021, 1, 7))).unwrap();
			assert_eq!(row_iso_week(Row), 1, "first day {Start}");
		}

	}

	#[test]
	fn the_grid_marks_today_once_and_only_in_its_own_cell() {

		let Today = d(2026, 11, 12);
		let G = month_grid(2026, 11, 0, Some(Today));
		let Marked: Vec<&Cell> = G.iter().flatten().filter(|C| C.today).collect();
		assert_eq!(Marked.len(), 1);
		assert_eq!(Marked[0].date, Today);
		assert!(Marked[0].in_month);
		let G = month_grid(2026, 10, 0, Some(d(2026, 11, 3)));
		assert_eq!(G.iter().flatten().filter(|C| C.today).count(), 1);
		assert!(!G.iter().flatten().find(|C| C.today).unwrap().in_month);
		assert_eq!(month_grid(2025, 3, 0, Some(Today)).iter().flatten().filter(|C| C.today).count(), 0);
		assert_eq!(month_grid(2026, 11, 0, None).iter().flatten().filter(|C| C.today).count(), 0);

	}

	#[test]
	fn the_ends_of_the_range_make_a_grid_with_dimmed_days_outside_the_years() {

		let G = month_grid(1900, 1, 0, None);
		assert_eq!(G[0][0].date, d(1900, 1, 1));
		let G = month_grid(1900, 1, 6, None);
		assert_eq!(G[0][0].date, d(1899, 12, 31), "Sunday first: the week of the 1st starts in 1899");
		assert!(!G[0][0].in_month);
		let G = month_grid(2100, 12, 0, None);
		assert_eq!(G.iter().flatten().filter(|c| c.in_month).count(), 31);
		assert_eq!(G[5][6].date.year, 2101, "the last row runs into 2101");
		assert_eq!(month_grid(2026, 0, 0, None)[1][0].date.year, 2026);

	}

	#[test]
	fn the_first_day_of_the_week_is_read_as_windows_writes_it() {

		assert_eq!(parse_first_dow("0"), 0);
		assert_eq!(parse_first_dow("6"), 6);
		assert_eq!(parse_first_dow(" 3 "), 3);
		assert_eq!(parse_first_dow("7"), 0);
		assert_eq!(parse_first_dow(""), 0);
		assert_eq!(parse_first_dow("x"), 0);
		for First in 0..7 {
			let Heads = column_weekdays(First);
			assert_eq!(Heads[0], First);
			let mut Sorted = Heads;
			Sorted.sort_unstable();
			assert_eq!(Sorted, [0, 1, 2, 3, 4, 5, 6]);
		}
		assert_eq!(column_weekdays(0), [0, 1, 2, 3, 4, 5, 6]);
		assert_eq!(column_weekdays(6), [6, 0, 1, 2, 3, 4, 5]);

	}

	#[test]
	fn the_names_are_turkish_or_english() {

		assert_eq!(month_name(11, Lang::Tr), "Kasım");
		assert_eq!(month_name(11, Lang::En), "November");
		assert_eq!(month_name(1, Lang::Tr), "Ocak");
		assert_eq!(month_name(8, Lang::Tr), "Ağustos");
		assert_eq!(month_name(0, Lang::En), "");
		assert_eq!(month_name(13, Lang::Tr), "");
		assert_eq!(day_name(0, Lang::Tr), "Pazartesi");
		assert_eq!(day_name(6, Lang::Tr), "Pazar");
		assert_eq!(day_name(3, Lang::En), "Thursday");
		assert_eq!(day_name(7, Lang::En), "");
		assert_eq!(day_short(0, Lang::Tr), "Pt");
		assert_eq!(day_short(2, Lang::Tr), "Ça");
		assert_eq!(day_short(6, Lang::En), "Su");
		for Lang in [Lang::Tr, Lang::En, Lang::Es] {
			for M in 1..=12 {
				assert!(!month_name(M, Lang).is_empty());
			}
			for W in 0..7 {
				assert!(!day_name(W, Lang).is_empty() && !day_short(W, Lang).is_empty());
			}
		}
		assert_eq!(month_title(2026, 11, Lang::Tr), "Kasım 2026");
		assert_eq!(month_title(2026, 11, Lang::En), "November 2026");
		assert_eq!(long_date(d(2026, 11, 12), Lang::Tr), "12 Kasım 2026 Perşembe");
		assert_eq!(long_date(d(2026, 11, 12), Lang::En), "Thursday, November 12, 2026");
		let Ru = Lang::Locale("ru");
		assert_eq!(month_name(12, Ru), "Декабрь");
		assert_eq!(day_name(0, Ru), "Понедельник");
		assert_eq!(day_short(6, Ru), "Вс");
		assert_eq!(month_title(2026, 12, Ru), "Декабрь 2026");
		assert_eq!(long_date(d(2026, 12, 13), Ru), "Воскресенье, 13 декабря 2026");
		assert_eq!(month_name(12, Lang::Locale("zz-nowhere")), "December");
		assert_eq!(long_date(d(2024, 2, 29), Lang::En), "Thursday, February 29, 2024");
		assert_eq!(long_date(d(2026, 12, 6), Lang::Es), "Domingo, 6 de diciembre de 2026");
		assert_eq!(month_title(2026, 12, Lang::Es), "Diciembre 2026");
		assert_eq!(day_short(6, Lang::Es), "Do");

	}

	#[test]
	fn localized_labels_follow_windows_grammar_and_refresh_for_the_selected_month() {

		let mut Labels = LocalizedLabels::default();
		Labels.update(CalendarLocale::Named("ru-RU"), 2026, 11, d(2026, 11, 12));
		assert!(Labels.month_title().to_lowercase().contains("ноябр"), "{}", Labels.month_title());
		assert!(Labels.long_date().to_lowercase().contains("ноября"), "{}", Labels.long_date());
		assert_eq!(Labels.day_short(0).to_lowercase(), "пн");
		let November = Labels.month_title().to_owned();
		Labels.update(CalendarLocale::Named("ru-RU"), 2026, 12, d(2026, 11, 12));
		assert_ne!(Labels.month_title(), November);
		assert!(Labels.month_title().to_lowercase().contains("декабр"), "{}", Labels.month_title());
		let RussianLongDate = Labels.long_date().to_owned();
		Labels.update(CalendarLocale::Named("en-US"), 2026, 11, d(2026, 11, 12));
		assert_eq!(Labels.month_title(), "November 2026");
		assert!(Labels.long_date().contains("November") && Labels.long_date().contains("12") && Labels.long_date().contains("2026"), "{}", Labels.long_date());
		assert_eq!(Labels.day_short(0), "Mo");
		assert_ne!(Labels.long_date(), RussianLongDate);

	}

	#[test]
	fn the_keys_move_a_day_a_week_a_month_or_to_today() {

		let Today = d(2026, 11, 12);
		let At = |From, Key| key_target(From, Key, Today);
		let C = d(2026, 3, 31);
		assert_eq!(At(C, Key::Left), d(2026, 3, 30));
		assert_eq!(At(C, Key::Right), d(2026, 4, 1));
		assert_eq!(At(C, Key::Up), d(2026, 3, 24));
		assert_eq!(At(C, Key::Down), d(2026, 4, 7));
		assert_eq!(At(C, Key::PageDown), d(2026, 4, 30));
		assert_eq!(At(C, Key::PageUp), d(2026, 2, 28));
		assert_eq!(At(C, Key::Home), Today);
		assert_eq!(At(d(1900, 1, 1), Key::Left), d(1900, 1, 1));
		assert_eq!(At(d(2100, 12, 31), Key::Right), d(2100, 12, 31));
		assert_eq!(At(d(2100, 12, 31), Key::PageDown), d(2100, 12, 31));
		assert_eq!(Key::from_name("pagedown"), Some(Key::PageDown));
		assert_eq!(Key::from_name("home"), Some(Key::Home));
		assert_eq!(Key::from_name("enter"), None);

	}

	#[test]
	fn seconds_are_added_to_a_short_pattern_keeping_its_clock() {

		assert_eq!(with_seconds("H:mm"), "H:mm:ss");
		assert_eq!(with_seconds("HH:mm"), "HH:mm:ss");
		assert_eq!(with_seconds("h:mm tt"), "h:mm:ss tt", "a 12-hour clock stays one");
		assert_eq!(with_seconds("tt h:mm"), "tt h:mm:ss");
		assert_eq!(with_seconds("HH.mm"), "HH.mm.ss", "the separator between hours and minutes is reused");
		assert_eq!(with_seconds("HH:mm:ss"), "HH:mm:ss", "already has seconds");
		assert_eq!(with_seconds("h:mm:ss tt"), "h:mm:ss tt");
		assert_eq!(with_seconds(""), "HH:mm:ss");
		assert_eq!(with_seconds("H"), "HH:mm:ss", "no minutes: the fixed pattern");

	}

	#[test]
	fn the_machines_own_week_and_time_pattern_are_sane() {

		assert!(first_day_of_week() <= 6);
		let P = long_time_pattern();
		assert!(P.contains('s'), "{P:?}");
		let T = today();
		assert!((MIN_YEAR..=MAX_YEAR).contains(&T.year));
		assert!(Date::new(T.year, T.month, T.day).is_some());

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockTime {
	pub year: u16,
	pub month: u8,
	pub day: u8,
	pub hour: u8,
	pub minute: u8,
	pub second: u8,
	pub millisecond: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockLines {
	pub time: String,
	pub date: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockFormats {
	pub time: String,
	pub date: String,
	pub am: String,
	pub pm: String,
}

impl Default for ClockFormats {
	fn default() -> Self {
		ClockFormats { time: "HH:mm".into(), date: "dd.MM.yyyy".into(), am: "AM".into(), pm: "PM".into() }
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleNames {
	pub days_full: [String; 7],
	pub days_short: [String; 7],
	pub months_full: [String; 12],
	pub months_short: [String; 12],
}

impl Default for LocaleNames {
	fn default() -> Self {
		Self {
			days_full: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"].map(String::from),
			days_short: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].map(String::from),
			months_full: ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"].map(String::from),
			months_short: ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].map(String::from),
		}
	}
}

pub fn weekday_mon0(Year: u16, Month: u8, Day: u8) -> usize {

	const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
	let m = (Month as usize).clamp(1, 12);
	let D = i32::from(Day.clamp(1, 31));
	let mut Y = i32::from(Year);
	if m < 3 {
		Y -= 1;
	}
	let Sun0 = (Y + Y / 4 - Y / 100 + Y / 400 + T[m - 1] + D).rem_euclid(7) as usize;
	(Sun0 + 6) % 7

}

pub fn format_pattern(Pattern: &str, t: &ClockTime, Am: &str, Pm: &str) -> String {
	format_pattern_named(Pattern, t, Am, Pm, None)
}

pub fn format_pattern_named(Pattern: &str, t: &ClockTime, Am: &str, Pm: &str, Names: Option<&LocaleNames>) -> String {

	let Chars: Vec<char> = Pattern.chars().collect();
	let mut Out = String::new();
	let mut I = 0;
	while I < Chars.len() {
		let C = Chars[I];
		if C == '\'' {
			I += 1;
			while I < Chars.len() {
				if Chars[I] == '\'' {
					if Chars.get(I + 1) == Some(&'\'') {
						Out.push('\'');
						I += 2;
						continue;
					}
					I += 1;
					break;
				}
				Out.push(Chars[I]);
				I += 1;
			}
			continue;
		}
		if !matches!(C, 'd' | 'M' | 'y' | 'h' | 'H' | 'm' | 's' | 't') {
			Out.push(C);
			I += 1;
			continue;
		}
		let mut N = 1;
		while Chars.get(I + N) == Some(&C) {
			N += 1;
		}
		let Hour12 = if t.hour.is_multiple_of(12) { 12 } else { t.hour % 12 };
		let Two = |V: u32| format!("{V:02}");
		match C {
			'd' => match (N, Names) {
				(1, _) => Out.push_str(&t.day.to_string()),
				(3, Some(Ln)) => Out.push_str(&Ln.days_short[weekday_mon0(t.year, t.month, t.day)]),
				(4.., Some(Ln)) => Out.push_str(&Ln.days_full[weekday_mon0(t.year, t.month, t.day)]),
				_ => Out.push_str(&Two(t.day as u32)),
			},
			'M' => match (N, Names) {
				(1, _) => Out.push_str(&t.month.to_string()),
				(3, Some(Ln)) => Out.push_str(&Ln.months_short[(t.month as usize).clamp(1, 12) - 1]),
				(4.., Some(Ln)) => Out.push_str(&Ln.months_full[(t.month as usize).clamp(1, 12) - 1]),
				_ => Out.push_str(&Two(t.month as u32)),
			},
			'y' => match N {
				1 => Out.push_str(&(t.year % 100).to_string()),
				2 => Out.push_str(&Two((t.year % 100) as u32)),
				_ => Out.push_str(&format!("{:04}", t.year)),
			},
			'h' => Out.push_str(&if N == 1 { Hour12.to_string() } else { Two(Hour12 as u32) }),
			'H' => Out.push_str(&if N == 1 { t.hour.to_string() } else { Two(t.hour as u32) }),
			'm' => Out.push_str(&if N == 1 { t.minute.to_string() } else { Two(t.minute as u32) }),
			's' => Out.push_str(&if N == 1 { t.second.to_string() } else { Two(t.second as u32) }),
			't' => {
				let Word = if t.hour < 12 { Am } else { Pm };
				if N == 1 {
					Out.extend(Word.chars().next());
				} else {
					Out.push_str(Word);
				}
			}
			_ => {}
		}
		I += N;
	}
	Out

}

pub fn lines(t: &ClockTime, F: &ClockFormats) -> ClockLines {
	ClockLines { time: format_pattern(&F.time, t, &F.am, &F.pm), date: format_pattern(&F.date, t, &F.am, &F.pm) }
}

pub fn ms_until_next_minute(t: &ClockTime) -> u32 {

	let Into = t.second as u32 * 1000 + t.millisecond as u32;
	(60_000 - Into.min(59_999)).max(1)

}

#[derive(Clone)]
pub struct OtherClock {
	pub name: String,
	zone: windows::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION,
}

pub fn other_clocks() -> Vec<OtherClock> {

	let Ok(Root) = windows_registry::CURRENT_USER.open(r"Control Panel\TimeDate\AdditionalClocks") else { return Vec::new() };
	["1", "2"]
		.iter()
		.filter_map(|K| {
			let Key = Root.open(K).ok()?;
			if Key.get_u32("Enable").ok()? == 0 {
				return None;
			}
			let Name = Key.get_string("DisplayName").unwrap_or_default();
			let Zone = zone_named(&Key.get_string("TzRegKeyName").ok()?)?;
			Some(OtherClock { name: Name, zone: Zone })
		})
		.collect()

}

fn time_zones() -> &'static std::collections::HashMap<String, windows::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION> {

	use std::collections::HashMap;
	use std::sync::OnceLock;
	use windows::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, EnumDynamicTimeZoneInformation};

	static ZONES: OnceLock<HashMap<String, DYNAMIC_TIME_ZONE_INFORMATION>> = OnceLock::new();
	ZONES.get_or_init(|| {
		let mut Map = HashMap::with_capacity(160);
		for I in 0..1000u32 {
			let mut Z = DYNAMIC_TIME_ZONE_INFORMATION::default();
			if unsafe { EnumDynamicTimeZoneInformation(I, &mut Z) } != 0 {
				break;
			}
			let Key = crate::wide::from_wide(&Z.TimeZoneKeyName).to_ascii_lowercase();
			if !Key.is_empty() {
				Map.entry(Key).or_insert(Z);
			}
		}
		Map
	})

}

fn zone_named(Key: &str) -> Option<windows::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION> {

	if Key.is_empty() {
		return None;
	}
	time_zones().get(&Key.to_ascii_lowercase()).copied()

}

impl OtherClock {
	pub fn now(&self) -> Option<ClockTime> {

		use windows::Win32::System::SystemInformation::GetSystemTime;
		use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTimeEx;
		let Utc = unsafe { GetSystemTime() };
		let mut S = Default::default();
		unsafe { SystemTimeToTzSpecificLocalTimeEx(Some(&self.zone), &Utc, &mut S) }.ok()?;
		Some(ClockTime {
			year: S.wYear,
			month: S.wMonth as u8,
			day: S.wDay as u8,
			hour: S.wHour as u8,
			minute: S.wMinute as u8,
			second: S.wSecond as u8,
			millisecond: S.wMilliseconds,
		})

	}
}

pub fn local_time() -> ClockTime {

	use windows::Win32::System::SystemInformation::GetLocalTime;
	let S = unsafe { GetLocalTime() };
	ClockTime {
		year: S.wYear,
		month: S.wMonth as u8,
		day: S.wDay as u8,
		hour: S.wHour as u8,
		minute: S.wMinute as u8,
		second: S.wSecond as u8,
		millisecond: S.wMilliseconds,
	}

}

fn locale_string(Kind: u32) -> Option<String> {

	use windows::Win32::Globalization::GetLocaleInfoEx;
	use windows::core::PCWSTR;
	let mut Buf = [0u16; 80];
	let N = unsafe { GetLocaleInfoEx(PCWSTR::null(), Kind, Some(&mut Buf)) };
	(N > 1).then(|| crate::wide::from_wide(&Buf)).filter(|S| !S.is_empty())

}

pub fn system_formats() -> ClockFormats {

	use windows::Win32::Globalization::{LOCALE_S1159, LOCALE_S2359, LOCALE_SSHORTDATE, LOCALE_SSHORTTIME};
	let D = ClockFormats::default();
	ClockFormats {
		time: locale_string(LOCALE_SSHORTTIME).unwrap_or(D.time),
		date: locale_string(LOCALE_SSHORTDATE).unwrap_or(D.date),
		am: locale_string(LOCALE_S1159).unwrap_or(D.am),
		pm: locale_string(LOCALE_S2359).unwrap_or(D.pm),
	}

}

pub fn long_date() -> Option<String> {

	use windows::Win32::Globalization::{DATE_LONGDATE, GetDateFormatEx};
	let mut Buf = [0u16; 128];
	let N = unsafe { GetDateFormatEx(windows::core::PCWSTR::null(), DATE_LONGDATE, None, windows::core::PCWSTR::null(), Some(&mut Buf), windows::core::PCWSTR::null()) };
	(N > 1).then(|| crate::wide::from_wide(&Buf)).filter(|S| !S.is_empty())

}

pub fn locale_names() -> LocaleNames {

	use windows::Win32::Globalization::{LOCALE_SABBREVDAYNAME1, LOCALE_SABBREVMONTHNAME1, LOCALE_SDAYNAME1, LOCALE_SMONTHNAME1};
	let D = LocaleNames::default();
	LocaleNames {
		days_full: std::array::from_fn(|I| locale_string(LOCALE_SDAYNAME1 + I as u32).unwrap_or_else(|| D.days_full[I].clone())),
		days_short: std::array::from_fn(|I| locale_string(LOCALE_SABBREVDAYNAME1 + I as u32).unwrap_or_else(|| D.days_short[I].clone())),
		months_full: std::array::from_fn(|I| locale_string(LOCALE_SMONTHNAME1 + I as u32).unwrap_or_else(|| D.months_full[I].clone())),
		months_short: std::array::from_fn(|I| locale_string(LOCALE_SABBREVMONTHNAME1 + I as u32).unwrap_or_else(|| D.months_short[I].clone())),
	}

}

pub fn system_lines(Seconds: bool) -> ClockLines {

	let mut F = system_formats();
	if Seconds {
		F.time = super::calendar::with_seconds(&F.time);
	}
	let t = local_time();
	if F.date.contains("ddd") || F.date.contains("MMM") {
		let Names = locale_names();
		ClockLines {
			time: format_pattern_named(&F.time, &t, &F.am, &F.pm, Some(&Names)),
			date: format_pattern_named(&F.date, &t, &F.am, &F.pm, Some(&Names)),
		}
	} else {
		lines(&t, &F)
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn at(h: u8, m: u8) -> ClockTime {
		ClockTime { year: 2026, month: 11, day: 12, hour: h, minute: m, second: 7, millisecond: 250 }
	}

	fn tr() -> ClockFormats {
		ClockFormats { time: "HH:mm".into(), date: "dd.MM.yyyy".into(), am: "ÖÖ".into(), pm: "ÖS".into() }
	}

	fn us() -> ClockFormats {
		ClockFormats { time: "h:mm tt".into(), date: "M/d/yyyy".into(), am: "AM".into(), pm: "PM".into() }
	}

	#[test]
	fn a_12_hour_clock_keeps_its_am_pm_with_the_seconds() {

		let t = ClockTime { year: 2026, month: 11, day: 12, hour: 14, minute: 5, second: 7, millisecond: 0 };
		let F = ClockFormats { time: super::super::calendar::with_seconds(&us().time), ..us() };
		assert_eq!(lines(&t, &F).time, "2:05:07 PM");

	}

	#[test]
	fn turkish_formats() {

		let L = lines(&at(14, 5), &tr());
		assert_eq!(L.time, "14:05");
		assert_eq!(L.date, "12.11.2026");
		assert_eq!(lines(&at(0, 9), &tr()).time, "00:09");

	}

	#[test]
	fn us_formats_use_the_12_hour_clock() {

		assert_eq!(lines(&at(14, 5), &us()).time, "2:05 PM");
		assert_eq!(lines(&at(14, 5), &us()).date, "11/12/2026");
		assert_eq!(lines(&at(0, 30), &us()).time, "12:30 AM", "midnight is 12, not 0");
		assert_eq!(lines(&at(12, 0), &us()).time, "12:00 PM");
		assert_eq!(lines(&at(9, 0), &us()).time, "9:00 AM");

	}

	#[test]
	fn other_patterns() {

		let t = at(7, 3);
		assert_eq!(format_pattern("yyyy-MM-dd", &t, "AM", "PM"), "2026-11-12");
		assert_eq!(format_pattern("d.M.yy", &t, "AM", "PM"), "12.11.26");
		assert_eq!(format_pattern("hh:mm t", &t, "AM", "PM"), "07:03 A");
		assert_eq!(format_pattern("H.mm.ss", &t, "AM", "PM"), "7.03.07");
		assert_eq!(format_pattern("HH 'saat' mm 'dk'", &t, "AM", "PM"), "07 saat 03 dk");
		assert_eq!(format_pattern("'it''s' H", &t, "AM", "PM"), "it's 7");
		assert_eq!(format_pattern("d MMM yyyy", &t, "AM", "PM"), "12 11 2026");
		assert_eq!(format_pattern("", &t, "AM", "PM"), "");
		assert_eq!(format_pattern("dd/MM/yyyy", &ClockTime { year: 987, ..t }, "AM", "PM"), "12/11/0987");

	}

	#[test]
	fn next_change_is_at_the_next_minute() {

		assert_eq!(ms_until_next_minute(&at(1, 1)), 60_000 - 7_250);
		let End = ClockTime { second: 59, millisecond: 999, ..at(1, 1) };
		assert_eq!(ms_until_next_minute(&End), 1);
		let Start = ClockTime { second: 0, millisecond: 0, ..at(1, 1) };
		assert_eq!(ms_until_next_minute(&Start), 60_000);

	}

	#[test]
	fn the_defaults_are_sane() {

		let L = lines(&at(8, 8), &ClockFormats::default());
		assert_eq!((L.time.as_str(), L.date.as_str()), ("08:08", "12.11.2026"));

	}

	#[test]
	fn named_patterns_resolve_weekday_and_month_names() {

		let Names = LocaleNames::default();
		let t = at(14, 5);
		assert_eq!(weekday_mon0(2026, 11, 12), 3);
		assert_eq!(weekday_mon0(2026, 12, 9), 2);
		assert_eq!(weekday_mon0(2024, 2, 29), 3);
		let Dec9 = ClockTime { year: 2026, month: 12, day: 9, ..t };
		assert_eq!(format_pattern_named("ddd, MMMM d, yyyy", &Dec9, "AM", "PM", Some(&Names)), "Wed, December 9, 2026");
		assert_eq!(format_pattern_named("ddd, d MMM yyyy", &t, "AM", "PM", Some(&Names)), "Thu, 12 Nov 2026");
		assert_eq!(format_pattern_named("dddd, MMMM dd", &t, "AM", "PM", Some(&Names)), "Thursday, November 12");
		assert_eq!(format_pattern_named("'ddd' MMM", &t, "AM", "PM", Some(&Names)), "ddd Nov");

	}

	#[test]
	fn system_locale_names_are_all_nonempty() {

		let Names = locale_names();
		assert!(Names.days_full.iter().all(|s| !s.is_empty()));
		assert!(Names.days_short.iter().all(|s| !s.is_empty()));
		assert!(Names.months_full.iter().all(|s| !s.is_empty()));
		assert!(Names.months_short.iter().all(|s| !s.is_empty()));

	}

	#[test]
	fn system_clock_has_two_lines() {
		for Seconds in [false, true] {
			let L = system_lines(Seconds);
			assert!(!L.time.is_empty() && !L.date.is_empty(), "{L:?}");
			assert!(L.time.contains(':') || L.time.contains('.'), "{L:?}");
		}
	}
}

#[cfg(test)]
mod other_clock_tests {
	#[test]
	fn a_known_zone_is_found_and_tells_the_time() {

		let Z = super::zone_named("utc").expect("UTC is known");
		let C = super::OtherClock { name: "UTC".into(), zone: Z };
		let t = C.now().expect("a time");
		assert!(t.year >= 2024 && t.hour < 24 && t.minute < 60);
		assert!(super::zone_named("No Such Standard Time").is_none());

	}

	#[test]
	fn the_users_list_is_read() {
		for C in super::other_clocks() {
			assert!(C.now().is_some(), "{}", C.name);
		}
	}

	#[test]
	fn zone_cache_handles_multiple_zones_and_misses() {

		let UtcLo = super::zone_named("utc").expect("utc");
		let UtcHi = super::zone_named("UTC").expect("UTC");
		assert_eq!(UtcLo.Bias, UtcHi.Bias);
		let Pst = super::zone_named("Pacific Standard Time").expect("Pacific Standard Time");
		assert_eq!(Pst.Bias, 480);
		assert!(super::zone_named("").is_none());
		assert!(super::zone_named("No Such Standard Time").is_none());
		assert!(super::time_zones().len() >= 50);

	}
}

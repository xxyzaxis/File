use chrono::{DateTime, Datelike, Local, Timelike};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{DATE_SHORTDATE, ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, LOCALE_SSHORTDATE, TIME_NOSECONDS};
use windows::core::PCWSTR;

fn user_short_date_pattern() -> Option<Vec<u16>> {

	let mut Buf = [0u16; 80];
	let N = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SSHORTDATE, Some(&mut Buf)) };
	if N <= 1 {
		return None;
	}
	Some(Buf[..N as usize].to_vec())

}

fn date_with_pattern(St: &SYSTEMTIME, Pattern: Option<&[u16]>) -> Option<String> {

	let mut D = [0u16; 80];
	if let Some(P) = Pattern {
		let Dn = unsafe { GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(St), PCWSTR(P.as_ptr()), Some(&mut D), PCWSTR::null()) };
		if Dn > 1 {
			return Some(String::from_utf16_lossy(&D[..Dn as usize - 1]));
		}
	}
	let Dn = unsafe { GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, Some(St), PCWSTR::null(), Some(&mut D), PCWSTR::null()) };
	if Dn <= 1 {
		return None;
	}
	Some(String::from_utf16_lossy(&D[..Dn as usize - 1]))

}

pub fn short_date_time(Dt: &DateTime<Local>) -> Option<String> {

	let St = system_time(Dt);
	let mut T = [0u16; 80];
	let Date = date_with_pattern(&St, user_short_date_pattern().as_deref())?;
	let Tn = unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(&St), PCWSTR::null(), Some(&mut T)) };
	if Tn <= 1 {
		return None;
	}
	let Time = String::from_utf16_lossy(&T[..Tn as usize - 1]);
	Some(format!("{Date} {Time}"))

}

pub fn short_date(Dt: &DateTime<Local>) -> Option<String> {

	let St = system_time(Dt);
	date_with_pattern(&St, user_short_date_pattern().as_deref())

}

fn system_time(Dt: &DateTime<Local>) -> SYSTEMTIME {
	SYSTEMTIME {
		wYear: Dt.year() as u16,
		wMonth: Dt.month() as u16,
		wDayOfWeek: Dt.weekday().num_days_from_sunday() as u16,
		wDay: Dt.day() as u16,
		wHour: Dt.hour() as u16,
		wMinute: Dt.minute() as u16,
		wSecond: 0,
		wMilliseconds: 0,
	}
}

#[cfg(test)]
mod tests {
	use chrono::TimeZone;

	#[test]
	fn windows_writes_a_date_with_its_year_and_minutes() {

		let Dt = chrono::Local.with_ymd_and_hms(2026, 11, 17, 9, 30, 0).unwrap();
		let S = super::short_date_time(&Dt).expect("Windows writes a short date and time");
		assert!(S.contains("2026") || S.contains("26"), "the year is there: {S}");
		assert!(S.contains("30"), "the minutes are there: {S}");

	}

	#[test]
	fn a_chosen_pattern_keeps_the_month_name() {

		let Dt = chrono::Local.with_ymd_and_hms(2026, 11, 17, 9, 30, 0).unwrap();
		let St = super::system_time(&Dt);
		let Pattern: Vec<u16> = "dd-MMM-yy".encode_utf16().chain(std::iter::once(0)).collect();
		let S = super::date_with_pattern(&St, Some(&Pattern)).expect("Windows writes the chosen pattern");
		assert!(S.starts_with("17-"), "the day first: {S}");
		assert!(S.ends_with("-26"), "the short year last: {S}");
		assert!(S.chars().any(|c| c.is_alphabetic()), "the month is a name and not a number: {S}");

	}

	#[test]
	fn windows_writes_a_date_with_no_time() {

		let Dt = chrono::Local.with_ymd_and_hms(2026, 11, 17, 9, 30, 0).unwrap();
		let Day = super::short_date(&Dt).expect("Windows writes a short date");
		assert!(Day.contains("2026") || Day.contains("26"), "the year is there: {Day}");
		assert!(!Day.contains('9') || !Day.contains(':'), "no time in it: {Day}");
		let Full = super::short_date_time(&Dt).expect("Windows writes a short date and time");
		assert!(Full.starts_with(&Day), "the full text begins with the day: {Full:?} vs {Day:?}");

	}
}

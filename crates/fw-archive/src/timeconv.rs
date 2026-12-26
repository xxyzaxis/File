use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn unix_ms(T: SystemTime) -> i64 {
	match T.duration_since(UNIX_EPOCH) {
		Ok(D) => D.as_millis() as i64,
		Err(E) => -(E.duration().as_millis() as i64),
	}
}

pub fn from_unix_secs(Secs: i64) -> Option<SystemTime> {

	let Away = Secs.unsigned_abs();
	if Away > 253_402_300_799u64 {
		return None;
	}
	let Away = Duration::from_secs(Away);
	if Secs < 0 { UNIX_EPOCH.checked_sub(Away) } else { UNIX_EPOCH.checked_add(Away) }

}

#[cfg(windows)]
pub use win::*;
#[cfg(not(windows))]
pub use portable::*;

#[cfg(windows)]
mod win {
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use std::os::windows::io::AsRawHandle;

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::Time::{
	FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime,
};

pub fn systemtime_to_filetime(T: SystemTime) -> Option<FILETIME> {

	let D = T.duration_since(UNIX_EPOCH).ok()?;
	let Ticks = 116_444_736_000_000_000u64 + (D.as_nanos() / 100) as u64;
	Some(FILETIME { dwLowDateTime: Ticks as u32, dwHighDateTime: (Ticks >> 32) as u32 })

}

#[link(name = "kernel32")]
unsafe extern "system" {
	fn SetFileTime(handle: isize, creation: *const FILETIME, access: *const FILETIME, write: *const FILETIME) -> i32;
}

pub fn set_created(File: &std::fs::File, T: SystemTime) {

	let Some(Ft) = systemtime_to_filetime(T) else { return };
	unsafe { SetFileTime(File.as_raw_handle() as isize, &Ft, std::ptr::null(), std::ptr::null()); }

}

pub fn filetime_to_systemtime(Ft: FILETIME) -> Option<SystemTime> {

	let Ticks = ((Ft.dwHighDateTime as u64) << 32) | Ft.dwLowDateTime as u64;
	let Since = Ticks.checked_sub(116_444_736_000_000_000u64)?;
	Some(UNIX_EPOCH + Duration::from_nanos(Since.checked_mul(100)?))

}

pub fn dos_local_to_systemtime(Y: u16, Mo: u8, D: u8, H: u8, Mi: u8, S: u8) -> Option<SystemTime> {

	let local = SYSTEMTIME {
		wYear: Y,
		wMonth: Mo as u16,
		wDayOfWeek: 0,
		wDay: D as u16,
		wHour: H as u16,
		wMinute: Mi as u16,
		wSecond: S as u16,
		wMilliseconds: 0,
	};
	let mut Utc = SYSTEMTIME::default();
	unsafe {
		TzSpecificLocalTimeToSystemTime(None, &local, &mut Utc).ok()?;
		let mut Ft = FILETIME::default();
		SystemTimeToFileTime(&Utc, &mut Ft).ok()?;
		filetime_to_systemtime(Ft)
	}

}

pub fn systemtime_to_local_fields(T: SystemTime) -> Option<(u16, u8, u8, u8, u8, u8)> {

	let Ft = systemtime_to_filetime(T)?;
	let mut Utc = SYSTEMTIME::default();
	let mut local = SYSTEMTIME::default();
	unsafe {
		FileTimeToSystemTime(&Ft, &mut Utc).ok()?;
		SystemTimeToTzSpecificLocalTime(None, &Utc, &mut local).ok()?;
	}
	Some((local.wYear, local.wMonth as u8, local.wDay as u8, local.wHour as u8, local.wMinute as u8, local.wSecond as u8))

}
}

#[cfg(not(windows))]
mod portable {
	use std::time::SystemTime;

	use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Timelike};

	pub fn dos_local_to_systemtime(Y: u16, Mo: u8, D: u8, H: u8, Mi: u8, S: u8) -> Option<SystemTime> {

		let Naive = NaiveDate::from_ymd_opt(Y as i32, Mo as u32, D as u32)?.and_hms_opt(H as u32, Mi as u32, S as u32)?;
		let local = Local.from_local_datetime(&Naive).earliest()?;
		Some(local.into())

	}

	pub fn set_created(_file: &std::fs::File, _t: SystemTime) {}

	pub fn systemtime_to_local_fields(T: SystemTime) -> Option<(u16, u8, u8, u8, u8, u8)> {

		let L: DateTime<Local> = T.into();
		let Y = u16::try_from(L.year()).ok()?;
		Some((Y, L.month() as u8, L.day() as u8, L.hour() as u8, L.minute() as u8, L.second() as u8))

	}
}

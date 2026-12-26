use std::io::Write as _;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
	pub year: u16,
	pub month: u16,
	pub day: u16,
	pub hour: u16,
	pub minute: u16,
	pub second: u16,
}

pub fn file_name(Stem: &str, t: &LocalTime) -> String {
	format!("{Stem} {:04}-{:02}-{:02} {:02}{:02}{:02}.png", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

pub fn numbered(Name: &str, N: u32) -> String {

	if N <= 1 {
		return Name.to_string();
	}
	match Name.rsplit_once('.') {
		Some((Stem, Ext)) => format!("{Stem} ({N}).{Ext}"),
		None => format!("{Name} ({N})"),
	}

}

pub fn save_png(Dir: &Path, Png: &[u8], Stem: &str, t: &LocalTime) -> std::io::Result<PathBuf> {

	if Png.is_empty() {
		return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "no picture"));
	}
	std::fs::create_dir_all(Dir)?;
	let Base = file_name(Stem, t);
	for N in 1..=200u32 {
		let path = Dir.join(numbered(&Base, N));
		match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
			Ok(mut F) => {
				if let Err(E) = F.write_all(Png).and_then(|()| F.flush()) {
					drop(F);
					let _ = std::fs::remove_file(&path);
					return Err(E);
				}
				return Ok(path);
			}
			Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => continue,
			Err(E) => return Err(E),
		}
	}
	Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free name"))

}

pub fn screenshots_dir() -> Option<PathBuf> {
	crate::known::screenshots_folder().or_else(|| crate::known::KnownFolder::Pictures.path().map(|P| P.join("Screenshots")))
}

pub fn local_time() -> LocalTime {

	let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
	LocalTime { year: t.wYear, month: t.wMonth, day: t.wDay, hour: t.wHour, minute: t.wMinute, second: t.wSecond }

}

#[cfg(test)]
mod tests {
	use super::*;

	const T: LocalTime = LocalTime { year: 2026, month: 11, day: 13, hour: 2, minute: 15, second: 30 };

	struct Scratch(PathBuf);
	impl Scratch {
		fn new(Tag: &str) -> Scratch {

			let P = std::env::temp_dir().join(format!("fw-snip-{Tag}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&P);
			Scratch(P)

		}
	}
	impl Drop for Scratch {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	#[test]
	fn the_name_is_ekran_alintisi_then_the_date_and_the_time_without_separators() {

		assert_eq!(file_name("Ekran alıntısı", &T), "Ekran alıntısı 2026-11-13 021530.png");
		let Late = LocalTime { year: 2027, month: 1, day: 2, hour: 23, minute: 5, second: 9 };
		assert_eq!(file_name("Ekran alıntısı", &Late), "Ekran alıntısı 2027-01-02 230509.png");
		let Midnight = LocalTime { year: 2026, month: 12, day: 31, hour: 0, minute: 0, second: 0 };
		assert_eq!(file_name("Ekran alıntısı", &Midnight), "Ekran alıntısı 2026-12-31 000000.png");

	}

	#[test]
	fn a_second_try_is_numbered_before_the_extension() {

		let N = file_name("Ekran alıntısı", &T);
		assert_eq!(numbered(&N, 1), N);
		assert_eq!(numbered(&N, 2), "Ekran alıntısı 2026-11-13 021530 (2).png");
		assert_eq!(numbered(&N, 10), "Ekran alıntısı 2026-11-13 021530 (10).png");
		assert_eq!(numbered("noext", 3), "noext (3)");

	}

	#[test]
	fn the_file_is_written_into_a_folder_that_is_made_when_missing() {

		let S = Scratch::new("write");
		let Dir = S.0.join("Pictures").join("Screenshots");
		assert!(!Dir.exists());
		let P = save_png(&Dir, b"\x89PNG-bytes", "Ekran alıntısı", &T).unwrap();
		assert_eq!(P, Dir.join("Ekran alıntısı 2026-11-13 021530.png"));
		assert_eq!(std::fs::read(&P).unwrap(), b"\x89PNG-bytes");

	}

	#[test]
	fn two_snips_in_the_same_second_are_two_files_and_the_first_is_never_overwritten() {

		let S = Scratch::new("twice");
		let a = save_png(&S.0, b"first", "Ekran alıntısı", &T).unwrap();
		let B = save_png(&S.0, b"second", "Ekran alıntısı", &T).unwrap();
		let C = save_png(&S.0, b"third", "Ekran alıntısı", &T).unwrap();
		assert_ne!(a, B);
		assert_eq!(B.file_name().unwrap().to_string_lossy(), "Ekran alıntısı 2026-11-13 021530 (2).png");
		assert_eq!(C.file_name().unwrap().to_string_lossy(), "Ekran alıntısı 2026-11-13 021530 (3).png");
		assert_eq!(std::fs::read(&a).unwrap(), b"first");
		assert_eq!(std::fs::read(&B).unwrap(), b"second");
		assert_eq!(std::fs::read(&C).unwrap(), b"third");

	}

	#[test]
	fn nothing_is_written_for_an_empty_picture() {

		let S = Scratch::new("empty");
		assert!(save_png(&S.0, b"", "Ekran alıntısı", &T).is_err());
		assert!(!S.0.exists(), "not even the folder");

	}

	#[test]
	fn a_folder_that_cannot_be_made_is_an_error_and_not_a_panic() {

		let S = Scratch::new("blocked");
		std::fs::create_dir_all(&S.0).unwrap();
		let File = S.0.join("Screenshots");
		std::fs::write(&File, b"x").unwrap();
		assert!(save_png(&File, b"png", "Ekran alıntısı", &T).is_err());
		assert_eq!(std::fs::read(&File).unwrap(), b"x", "the file in the way is untouched");

	}

	#[test]
	fn the_local_time_is_a_real_date() {

		let t = local_time();
		assert!((2024..2200).contains(&t.year) && (1..=12).contains(&t.month) && (1..=31).contains(&t.day));
		assert!(t.hour < 24 && t.minute < 60 && t.second < 62);

	}
}

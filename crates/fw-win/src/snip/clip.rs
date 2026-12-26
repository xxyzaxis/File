use std::time::Duration;

use super::encode::Formats;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
	Png,
	DibV5,
	Dib,
}

pub trait ClipApi {
	fn open(&mut self) -> Result<(), String>;
	fn empty(&mut self) -> Result<(), String>;
	fn set(&mut self, Format: Format, Bytes: &[u8]) -> Result<(), String>;
	fn close(&mut self);
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Written {
	All,
	Partly(Vec<Format>),
}

pub fn write(Api: &mut dyn ClipApi, F: &Formats) -> Result<Written, String> {

	if !F.is_complete() {
		return Err("the picture could not be encoded".to_string());
	}
	Api.open().map_err(|E| format!("the clipboard could not be opened: {E}"))?;
	let Result = (|| {
		Api.empty().map_err(|E| format!("the clipboard could not be emptied: {E}"))?;
		let mut Failed = Vec::new();
		for (Format, Bytes) in [(Format::Png, &F.png), (Format::DibV5, &F.dibv5), (Format::Dib, &F.dib)] {
			if let Err(E) = Api.set(Format, Bytes) {
				log::warn!("snip: {Format:?} was not put on the clipboard: {E}");
				Failed.push(Format);
			}
		}
		match Failed.len() {
			0 => Ok(Written::All),
			3 => Err("no format could be put on the clipboard".to_string()),
			_ => Ok(Written::Partly(Failed)),
		}
	})();
	Api.close();
	Result

}

const OPEN_PAUSE: Duration = Duration::from_millis(25);

pub struct SystemClipboard {
	owner: windows::Win32::Foundation::HWND,
	png: u32,
	opened: bool,
}

impl SystemClipboard {
	pub fn new() -> Result<SystemClipboard, String> {

		use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
		use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE, WINDOW_EX_STYLE, WS_POPUP};
		use windows::core::w;
		let Owner = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("foldwick-snip-clipboard"), WS_POPUP, 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) }
			.map_err(|E| format!("no owner window for the clipboard: {E}"))?;
		let Png = unsafe { RegisterClipboardFormatW(w!("PNG")) };
		if Png == 0 {
			unsafe {
				let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(Owner);
			}
			return Err("the PNG clipboard format could not be registered".to_string());
		}
		Ok(SystemClipboard { owner: Owner, png: Png, opened: false })

	}
}

impl Drop for SystemClipboard {
	fn drop(&mut self) {

		self.close();
		unsafe {
			let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(self.owner);
		}

	}
}

impl ClipApi for SystemClipboard {
	fn open(&mut self) -> Result<(), String> {

		use windows::Win32::System::DataExchange::OpenClipboard;
		let mut Last = String::new();
		for _ in 0..20u32 {
			match unsafe { OpenClipboard(Some(self.owner)) } {
				Ok(()) => {
					self.opened = true;
					return Ok(());
				}
				Err(E) => Last = E.to_string(),
			}
			std::thread::sleep(OPEN_PAUSE);
		}
		Err(Last)

	}

	fn empty(&mut self) -> Result<(), String> {
		unsafe { windows::Win32::System::DataExchange::EmptyClipboard() }.map_err(|E| E.to_string())
	}

	fn set(&mut self, Format: Format, Bytes: &[u8]) -> Result<(), String> {

		use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
		use windows::Win32::System::DataExchange::SetClipboardData;
		use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};

		let Id = match Format {
			Format::Png => self.png,
			Format::DibV5 => 17u32,
			Format::Dib => 8u32,
		};
		unsafe {
			let H: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, Bytes.len()).map_err(|E| E.to_string())?;
			let P = GlobalLock(H) as *mut u8;
			if P.is_null() {
				let _ = GlobalFree(Some(H));
				return Err("GlobalLock".to_string());
			}
			std::ptr::copy_nonoverlapping(Bytes.as_ptr(), P, Bytes.len());
			let _ = GlobalUnlock(H);
			match SetClipboardData(Id, Some(HANDLE(H.0))) {
				Ok(_) => Ok(()),
				Err(E) => {
					let _ = GlobalFree(Some(H));
					Err(E.to_string())
				}
			}
		}

	}

	fn close(&mut self) {
		if self.opened {
			self.opened = false;
			unsafe {
				let _ = windows::Win32::System::DataExchange::CloseClipboard();
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::snip::encode::Formats;
	use crate::snip::frame::Frame;

	#[derive(Default)]
	struct Fake {
		calls: Vec<String>,
		fail_open: bool,
		fail_empty: bool,
		fail: Vec<Format>,
		stored: Vec<(Format, Vec<u8>)>,
		is_open: bool,
	}

	impl ClipApi for Fake {
		fn open(&mut self) -> Result<(), String> {

			self.calls.push("open".into());
			if self.fail_open {
				return Err("busy".into());
			}
			self.is_open = true;
			Ok(())

		}
		fn empty(&mut self) -> Result<(), String> {

			self.calls.push("empty".into());
			if self.fail_empty { Err("denied".into()) } else { Ok(()) }

		}
		fn set(&mut self, Format: Format, Bytes: &[u8]) -> Result<(), String> {

			self.calls.push(format!("set {Format:?}"));
			assert!(self.is_open, "a format was set on a closed clipboard");
			if self.fail.contains(&Format) {
				return Err("refused".into());
			}
			self.stored.push((Format, Bytes.to_vec()));
			Ok(())

		}
		fn close(&mut self) {

			self.calls.push("close".into());
			self.is_open = false;

		}
	}

	fn formats() -> Formats {

		let F = Frame { width: 2, height: 2, bgra: (0..16).map(|I| I as u8 * 10).collect() };
		Formats::of(&F)

	}

	#[test]
	fn the_calls_are_open_empty_png_dibv5_dib_close_in_that_order() {

		let mut Api = Fake::default();
		let Fm = formats();
		assert_eq!(write(&mut Api, &Fm), Ok(Written::All));
		assert_eq!(Api.calls, ["open", "empty", "set Png", "set DibV5", "set Dib", "close"]);
		assert_eq!(Api.stored[0], (Format::Png, Fm.png.clone()));
		assert_eq!(Api.stored[1], (Format::DibV5, Fm.dibv5.clone()));
		assert_eq!(Api.stored[2], (Format::Dib, Fm.dib.clone()));

	}

	#[test]
	fn a_clipboard_that_cannot_be_opened_is_an_error_before_anything_is_emptied() {

		let mut Api = Fake { fail_open: true, ..Default::default() };
		let E = write(&mut Api, &formats()).unwrap_err();
		assert!(E.contains("could not be opened") && E.contains("busy"), "{E}");
		assert_eq!(Api.calls, ["open"], "the old content was not touched, and there is nothing to close");

	}

	#[test]
	fn a_clipboard_that_cannot_be_emptied_is_closed_again() {

		let mut Api = Fake { fail_empty: true, ..Default::default() };
		assert!(write(&mut Api, &formats()).is_err());
		assert_eq!(Api.calls, ["open", "empty", "close"]);

	}

	#[test]
	fn one_refused_format_leaves_the_others_and_says_which() {

		let mut Api = Fake { fail: vec![Format::Png], ..Default::default() };
		assert_eq!(write(&mut Api, &formats()), Ok(Written::Partly(vec![Format::Png])));
		assert_eq!(Api.stored.len(), 2);
		assert_eq!(Api.calls.last().map(String::as_str), Some("close"));

	}

	#[test]
	fn when_every_format_is_refused_it_is_an_error_and_the_clipboard_is_closed() {

		let mut Api = Fake { fail: vec![Format::Png, Format::DibV5, Format::Dib], ..Default::default() };
		assert!(write(&mut Api, &formats()).is_err());
		assert_eq!(Api.calls.last().map(String::as_str), Some("close"));
		assert!(!Api.is_open);

	}

	#[test]
	fn nothing_is_opened_for_a_picture_that_was_not_made() {

		let mut Api = Fake::default();
		assert!(write(&mut Api, &Formats::default()).is_err());
		assert!(Api.calls.is_empty(), "the clipboard is not touched for nothing");

	}

	#[test]
	fn the_real_clipboard_is_never_opened_by_a_test_in_this_file() {

		let Src = include_str!("clip.rs");
		let Tests = Src.split("#[cfg(test)]").nth(1).unwrap_or_default();
		assert!(!Tests.contains(&["System", "Clipboard"].concat()), "a test uses the real clipboard");

	}
}

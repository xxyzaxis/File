use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW};
use windows::core::PCWSTR;

use super::wide;
use crate::machine::Message;
use crate::messages::{self, Lang};
use crate::sys::Ui;

pub struct RealUi;

fn lang() -> Lang {

	let Id = unsafe { GetUserDefaultUILanguage() };
	if Id & 0x3ff == 0x1f { Lang::Tr } else { Lang::En }

}

impl Ui for RealUi {
	fn message(&mut self, M: Message) {

		let Body = messages::body(M, lang());
		if Body.is_empty() {
			return;
		}
		let (Text, Title) = (wide(&Body), wide(messages::TITLE));
		unsafe {
			MessageBoxW(None, PCWSTR(Text.as_ptr()), PCWSTR(Title.as_ptr()), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND);
		}

	}
}

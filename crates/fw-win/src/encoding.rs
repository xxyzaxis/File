use std::sync::OnceLock;

use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IDEFAULTANSICODEPAGE, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
use windows::core::PCWSTR;

pub fn legacy_ansi_codepage() -> u32 {

	static CP: OnceLock<u32> = OnceLock::new();
	*CP.get_or_init(|| {
		let mut Buf = [0u16; 8];
		let N = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IDEFAULTANSICODEPAGE, Some(&mut Buf)) };
		let Cp = if N > 1 { String::from_utf16_lossy(&Buf[..N as usize - 1]).trim().parse().unwrap_or(1252) } else { 1252 };
		if Cp == 0 || Cp == 65001 { 1252 } else { Cp }
	})

}

fn decode(Raw: &[u8], Cp: u32) -> Option<String> {

	if Raw.is_empty() {
		return Some(String::new());
	}
	let N = unsafe { MultiByteToWideChar(Cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), Raw, None) };
	if N <= 0 {
		return None;
	}
	let mut Out = vec![0u16; N as usize];
	let N = unsafe { MultiByteToWideChar(Cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), Raw, Some(&mut Out)) };
	(N > 0).then(|| String::from_utf16_lossy(&Out[..N as usize]))

}

pub(crate) fn decode_ini_ansi(Raw: &[u8], Cp: u32) -> String {
	std::str::from_utf8(Raw).map(str::to_owned)
		.unwrap_or_else(|_| decode(Raw, Cp).unwrap_or_else(|| String::from_utf8_lossy(Raw).into_owned()))
}

pub fn decode_text(Raw: &[u8]) -> String {
	match std::str::from_utf8(Raw) {
		Ok(S) => S.to_string(),
		Err(E) if E.error_len().is_none() => String::from_utf8_lossy(&Raw[..E.valid_up_to()]).into_owned(),
		Err(_) => decode(Raw, legacy_ansi_codepage()).unwrap_or_else(|| String::from_utf8_lossy(Raw).into_owned()),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn windows_1254_and_utf8() {

		let Raw = [0xDE, b'i', b'r', b'k', b'e', b't', b' ', 0xFD, 0xF0, 0xFC, 0xFE, 0xF6, 0xE7];
		assert_eq!(decode(&Raw, 1254).as_deref(), Some("Şirket ığüşöç"));
		if legacy_ansi_codepage() == 1254 {
			assert_eq!(decode_text(&Raw), "Şirket ığüşöç");
		}
		assert_eq!(decode_text("Şirket".as_bytes()), "Şirket");
		let mut Cut = "abcş".as_bytes().to_vec();
		Cut.pop();
		assert_eq!(decode_text(&Cut), "abc");

	}
}

pub fn user_locale_is_turkish() -> bool {

	use windows::Win32::Globalization::GetUserDefaultLocaleName;
	let mut Buf = [0u16; 85];
	let N = unsafe { GetUserDefaultLocaleName(&mut Buf) };
	N > 1 && String::from_utf16_lossy(&Buf[..N as usize - 1]).to_ascii_lowercase().starts_with("tr")

}

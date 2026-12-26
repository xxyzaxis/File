use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::Ime::ImmIsIME;
use windows::Win32::UI::Input::KeyboardAndMouse::{HKL, ToUnicodeEx};

use crate::winkey::{ClipKey, EmojiEdit, EmojiKey};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Layout {
	focus: isize,
	hkl: isize,
	pub ime: bool,
}

fn direct(Ime: bool, Open: Option<usize>) -> bool {
	!Ime || Open == Some(0)
}

pub fn layout(Target: isize) -> Option<Layout> {

	let (Focus, Hkl) = super::of_foreground()?;
	let Ime = super::is_ime_language(Hkl) || unsafe { ImmIsIME(HKL(Hkl as *mut _)).as_bool() };
	let Open = if Ime { super::ime_ask(HWND(Focus as *mut _), super::IMC_GETOPENSTATUS, 0) } else { None };
	(direct(Ime, Open) && crate::window::foreground() == Target).then_some(Layout { focus: Focus, hkl: Hkl, ime: Ime })

}

#[derive(Debug, PartialEq)]
pub enum Stroke {
	Nav(ClipKey),
	BackTab,
	Backspace,
	Edit(EmojiEdit),
	Dead(char),
	Text(String),
	Ignore,
}

fn decode(N: i32, Units: &[u16]) -> Stroke {

	if N < 0 {
		return Units.first().and_then(|&U| char::from_u32(U.into())).filter(|C| !C.is_control())
			.map_or(Stroke::Ignore, Stroke::Dead);
	}
	match Units.get(..N as usize).and_then(|U| String::from_utf16(U).ok()) {
		Some(S) if !S.is_empty() && !S.chars().any(char::is_control) => Stroke::Text(S),
		_ => Stroke::Ignore,
	}

}

pub fn translate(Target: isize, Key: EmojiKey) -> Option<(Layout, Stroke)> {

	let layout = layout(Target)?;
	let Stroke = match Key {
		EmojiKey::Nav(Key) => Stroke::Nav(Key),
		EmojiKey::BackTab => Stroke::BackTab,
		EmojiKey::Backspace => Stroke::Backspace,
		EmojiKey::Edit(E) => Stroke::Edit(E),
		EmojiKey::Text { vk: Vk, scan: Scan, extended: Extended, shift: Shift, altgr: Altgr, caps: Caps, num: Num } => {
			let mut State = [0u8; 256];
			State[Vk as usize] = 0x80;
			State[0x14] = Caps as u8;
			State[0x90] = Num as u8;
			if Shift {
				State[0x10] = 0x80;
				State[0xa0] = 0x80;
			}
			if Altgr {
				for I in [0x11, 0xa2, 0x12, 0xa5] {
					State[I] = 0x80;
				}
			}
			let mut Units = [0; 16];
			let Scan = u32::from(Scan & 0xff) | ((Extended as u32) << 8);
			let N = unsafe { ToUnicodeEx(Vk.into(), Scan, &State, &mut Units, 4, Some(HKL(layout.hkl as *mut _))) };
			decode(N, &Units)
		}
	};
	Some((layout, Stroke))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn direct_input_needs_a_known_closed_ime() {

		assert!(direct(false, None));
		assert!(direct(true, Some(0)));
		assert!(!direct(true, None));
		assert!(!direct(true, Some(1)));

	}

	#[test]
	fn only_returned_valid_printable_units_are_text() {

		assert_eq!(decode(-1, &[0xb4]), Stroke::Dead('´'));
		assert_eq!(decode(2, &[0xd83d, 0xde00, 0]), Stroke::Text("😀".into()));
		for (N, Unit) in [(0, 65), (1, 13), (1, 0xd800), (2, 65)] {
			assert_eq!(decode(N, &[Unit]), Stroke::Ignore);
		}

	}
}

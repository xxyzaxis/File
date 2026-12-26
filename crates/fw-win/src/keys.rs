use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MAPVK_VK_TO_VSC, MapVirtualKeyW, ToUnicode, VK_SHIFT};

pub fn left_button_down() -> bool {

	use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
	(unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000) != 0

}

pub fn shifted_char(Vk: u16) -> Option<String> {

	let Scan = unsafe { MapVirtualKeyW(Vk as u32, MAPVK_VK_TO_VSC) };
	let mut State = [0u8; 256];
	State[VK_SHIFT.0 as usize] = 0x80;
	let mut Buf = [0u16; 8];
	let N = unsafe { ToUnicode(Vk as u32, Scan, Some(&State), &mut Buf, 0x5) };
	let Len = N.unsigned_abs() as usize;
	if Len == 0 || Len > Buf.len() {
		return None;
	}
	let S = String::from_utf16(&Buf[..Len]).ok()?;
	let C = S.chars().next()?;
	(!C.is_control() && !C.is_whitespace()).then(|| S.to_lowercase())

}

pub fn unshifted_char(Vk: u16) -> Option<String> {

	let Data = unsafe { MapVirtualKeyW(Vk as u32, MAPVK_VK_TO_CHAR) };
	let C = char::from_u32(Data & 0xFFFF).filter(|C| *C != '\0' && !C.is_control() && !C.is_whitespace())?;
	Some(C.to_ascii_lowercase().to_string())

}

#[cfg(test)]
mod tests {
	#[test]
	fn digits_have_shifted_chars() {

		let C = super::shifted_char(0x32).expect("shift+2");
		assert_eq!(C.chars().count(), 1, "{C:?}");

	}
}

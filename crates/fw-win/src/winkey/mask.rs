pub const MASK_VK: u16 = 0xE8;

pub const MASK_TAG: usize = 0x5246_4B59;

pub trait MaskSender: Send + Sync {
	fn send(&self) -> bool;
}

pub struct SendInputMask;

impl MaskSender for SendInputMask {
	fn send(&self) -> bool {

		use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY};
		let Key = |Flags: KEYBD_EVENT_FLAGS| INPUT {
			r#type: INPUT_KEYBOARD,
			Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(MASK_VK), wScan: 0, dwFlags: Flags, time: 0, dwExtraInfo: MASK_TAG } },
		};
		let Inputs = [Key(KEYBD_EVENT_FLAGS(0)), Key(KEYEVENTF_KEYUP)];
		unsafe { SendInput(&Inputs, std::mem::size_of::<INPUT>() as i32) as usize == Inputs.len() }

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_mask_key_is_the_one_no_keyboard_has() {

		assert_eq!(MASK_VK, 0xE8);
		for Used in [0x09u16, 0x0D, 0x10, 0x11, 0x12, 0x1B, 0x25, 0x26, 0x27, 0x28, 0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5] {
			assert_ne!(MASK_VK, Used);
		}

	}

	#[test]
	fn the_real_sender_is_a_unit_value_that_does_nothing_until_it_is_asked() {

		let _ = SendInputMask;
		fn is_sync<T: Send + Sync>() {}
		is_sync::<SendInputMask>();

	}
}

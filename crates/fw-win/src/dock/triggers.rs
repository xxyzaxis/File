#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyStep {
	pub vk: u16,
	pub up: bool,
}

pub const VK_LWIN: u16 = 0x5B;
pub const VK_A: u16 = 0x41;
pub const VK_N: u16 = 0x4E;

pub fn win_chord(Key: Option<u16>) -> Vec<KeyStep> {

	let mut V = vec![KeyStep { vk: VK_LWIN, up: false }];
	if let Some(K) = Key {
		V.push(KeyStep { vk: K, up: false });
		V.push(KeyStep { vk: K, up: true });
	}
	V.push(KeyStep { vk: VK_LWIN, up: true });
	V

}

pub fn is_balanced(Steps: &[KeyStep]) -> bool {

	let mut Held: Vec<u16> = Vec::new();
	for S in Steps {
		if S.up {
			match Held.iter().rposition(|&K| K == S.vk) {
				Some(I) => {
					Held.remove(I);
				}
				None => return false,
			}
		} else {
			Held.push(S.vk);
		}
	}
	Held.is_empty()

}

pub fn start_menu_steps() -> Vec<KeyStep> {
	win_chord(None)
}

pub fn quick_settings_steps() -> Vec<KeyStep> {
	win_chord(Some(VK_A))
}

pub fn notification_center_steps() -> Vec<KeyStep> {
	notification_center_steps_for_build(crate::osver::build())
}

pub fn notification_center_steps_for_build(Build: u32) -> Vec<KeyStep> {
	if Build >= crate::osver::WIN11_BUILD {
		win_chord(Some(VK_N))
	} else {
		win_chord(Some(VK_A))
	}
}

pub fn send(Steps: &[KeyStep]) -> bool {

	use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY};
	if Steps.is_empty() || !is_balanced(Steps) {
		return false;
	}
	let Inputs: Vec<INPUT> = Steps
		.iter()
		.map(|S| {
			let mut Flags = if S.vk == VK_LWIN { KEYEVENTF_EXTENDEDKEY.0 } else { 0 };
			if S.up {
				Flags |= KEYEVENTF_KEYUP.0;
			}
			INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(S.vk), wScan: 0, dwFlags: KEYBD_EVENT_FLAGS(Flags), time: 0, dwExtraInfo: 0 } } }
		})
		.collect();
	unsafe { SendInput(&Inputs, size_of::<INPUT>() as i32) as usize == Inputs.len() }

}

pub fn start_menu() -> bool {
	send(&start_menu_steps())
}

pub fn power_user_menu() -> bool {
	send(&win_chord(Some(0x58)))
}

pub fn quick_settings() -> bool {
	send(&quick_settings_steps())
}

pub fn notification_center() -> bool {
	send(&notification_center_steps())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn k(Vk: u16, Up: bool) -> KeyStep {
		KeyStep { vk: Vk, up: Up }
	}

	#[test]
	fn the_start_menu_is_a_tap_of_the_windows_key() {
		assert_eq!(start_menu_steps(), vec![k(VK_LWIN, false), k(VK_LWIN, true)]);
	}

	#[test]
	fn quick_settings_and_notifications_are_win_chords_released_in_reverse() {

		assert_eq!(quick_settings_steps(), vec![k(VK_LWIN, false), k(VK_A, false), k(VK_A, true), k(VK_LWIN, true)]);
		assert_eq!(notification_center_steps_for_build(22631), vec![k(VK_LWIN, false), k(VK_N, false), k(VK_N, true), k(VK_LWIN, true)]);

	}

	#[test]
	fn windows_10_gets_win_a_for_notifications_because_win_n_does_not_exist_there() {

		let WinA = vec![k(VK_LWIN, false), k(VK_A, false), k(VK_A, true), k(VK_LWIN, true)];
		let WinN = vec![k(VK_LWIN, false), k(VK_N, false), k(VK_N, true), k(VK_LWIN, true)];
		assert_eq!(notification_center_steps_for_build(19045), WinA);
		assert_eq!(notification_center_steps_for_build(21999), WinA);
		assert_eq!(notification_center_steps_for_build(0), WinA);
		assert_eq!(notification_center_steps_for_build(22000), WinN);

	}

	#[test]
	fn every_sequence_leaves_nothing_held() {
		for S in [start_menu_steps(), quick_settings_steps(), notification_center_steps(), win_chord(Some(0x41))] {
			assert!(is_balanced(&S), "{S:?}");
		}
	}

	#[test]
	fn unbalanced_sequences_are_recognised_and_never_sent() {

		assert!(!is_balanced(&[k(VK_LWIN, false)]));
		assert!(!is_balanced(&[k(VK_LWIN, true)]));
		assert!(!is_balanced(&[k(VK_LWIN, false), k(VK_A, false), k(VK_LWIN, true)]));
		assert!(!send(&[]));
		assert!(!send(&[k(VK_LWIN, false)]));

	}
}

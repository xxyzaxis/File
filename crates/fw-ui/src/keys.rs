use gpui::KeyBinding;
use crate::input::{NextField, PreviousField};

pub(crate) const CONTEXT: &str = "FwDialog";

pub(crate) fn bindings() -> [KeyBinding; 2] {
	[
		KeyBinding::new("tab", NextField, Some(CONTEXT)),
		KeyBinding::new("shift-tab", PreviousField, Some(CONTEXT)),
	]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
	Cancel,
	Submit,
}

pub(crate) fn answer(Key: &str, Modified: bool, Held: bool, Default: bool) -> Option<Answer> {
	match Key {
		"escape" if !Modified => Some(Answer::Cancel),
		"enter" if Default && !Modified && !Held => Some(Answer::Submit),
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_a_fresh_plain_enter_in_a_field_submits() {

		assert_eq!(answer("enter", false, false, true), Some(Answer::Submit));
		assert_eq!(answer("enter", true, false, true), None);
		assert_eq!(answer("enter", false, true, true), None);
		for Key in ["space", "left", "right", "up", "down"] {
			assert_eq!(answer(Key, false, false, true), None);
		}

	}

	#[test]
	fn buttons_keep_their_own_activation_and_escape_cancels_from_anywhere() {

		for Key in ["enter", "space"] {
			assert_eq!(answer(Key, false, false, false), None);
		}
		for Field in [true, false] {
			assert_eq!(answer("escape", false, false, Field), Some(Answer::Cancel));
		}

	}
}

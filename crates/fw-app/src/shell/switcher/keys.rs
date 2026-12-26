use fw_win::switcher::chord::{Key, KeyInput};

pub fn key_of(Name: &str) -> Key {
	match Name {
		"tab" => Key::Tab,
		"`" => Key::Grave,
		"left" => Key::Left,
		"right" => Key::Right,
		"up" => Key::Up,
		"down" => Key::Down,
		"enter" => Key::Enter,
		"escape" => Key::Escape,
		"w" | "delete" => Key::Close,
		"alt" => Key::Alt,
		_ => Key::Other,
	}
}

pub fn key_down(Name: &str, Shift: bool, Alt: bool) -> KeyInput {
	KeyInput { key: key_of(Name), down: true, shift: Shift, alt: Alt, injected: false }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_names_gpui_gives_map_to_the_chords_keys() {

		assert_eq!(key_of("tab"), Key::Tab);
		assert_eq!(key_of("escape"), Key::Escape);
		assert_eq!(key_of("enter"), Key::Enter);
		assert_eq!(key_of("`"), Key::Grave);
		for (N, K) in [("left", Key::Left), ("right", Key::Right), ("up", Key::Up), ("down", Key::Down)] {
			assert_eq!(key_of(N), K);
		}
		assert_eq!((key_of("w"), key_of("delete")), (Key::Close, Key::Close));
		assert_eq!(key_of("a"), Key::Other);
		assert_eq!(key_of(""), Key::Other);

	}

	#[test]
	fn a_press_carries_the_modifiers() {

		let K = key_down("tab", true, true);
		assert!(K.down && K.shift && K.alt && !K.injected);
		assert_eq!(K.key, Key::Tab);

	}
}

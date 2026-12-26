use fw_core::desktop::grid::IconSize;

use super::menu_plan::SIZE_KEYS;

const DIGIT_KEYS: [(IconSize, u16); 3] = [(IconSize::Large, 0x32), (IconSize::Medium, 0x33), (IconSize::Small, 0x34)];

pub fn plain_keys() -> [(&'static str, IconSize); 3] {
	SIZE_KEYS.map(|(Size, Keys)| (Keys, Size))
}

pub fn layout_keys(Shifted: impl Fn(u16) -> Option<String>) -> Vec<(String, IconSize)> {
	DIGIT_KEYS
		.iter()
		.filter_map(|&(Size, Vk)| {
			let Ch = Shifted(Vk)?;
			if Ch.chars().any(|C| C.is_alphanumeric()) {
				return None;
			}
			Some((format!("ctrl-{Ch}"), Size))
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	fn layout<'a>(Pairs: &'a [(u16, &'a str)]) -> impl Fn(u16) -> Option<String> + 'a {
		move |Vk| Pairs.iter().find(|(K, _)| *K == Vk).map(|(_, C)| C.to_string())
	}

	#[test]
	fn the_plain_chords_are_explorers_three() {
		assert_eq!(plain_keys(), [("ctrl-shift-2", IconSize::Large), ("ctrl-shift-3", IconSize::Medium), ("ctrl-shift-4", IconSize::Small)]);
	}

	#[test]
	fn on_turkish_q_all_three_sizes_have_a_key_and_the_third_is_ctrl_plus() {

		let Tr = layout(&[(0x32, "\""), (0x33, "^"), (0x34, "+")]);
		assert_eq!(layout_keys(Tr), vec![("ctrl-\"".to_string(), IconSize::Large), ("ctrl-^".to_string(), IconSize::Medium), ("ctrl-+".to_string(), IconSize::Small)]);

	}

	#[test]
	fn on_us_layout_the_symbols_are_bound() {

		let Us = layout(&[(0x32, "@"), (0x33, "#"), (0x34, "$")]);
		let K = layout_keys(Us);
		assert_eq!(K.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(), ["ctrl-@", "ctrl-#", "ctrl-$"]);

	}

	#[test]
	fn on_azerty_a_digit_is_never_bound_as_a_chord() {

		let Az = layout(&[(0x32, "2"), (0x33, "3"), (0x34, "4")]);
		assert!(layout_keys(Az).is_empty());

	}

	#[test]
	fn every_form_is_a_keystroke_the_toolkit_can_parse() {

		let Tr = layout(&[(0x32, "\""), (0x33, "^"), (0x34, "+")]);
		let All = plain_keys().map(|(K, _)| K.to_string()).into_iter().chain(layout_keys(Tr).into_iter().map(|(K, _)| K));
		for K in All {
			let IsOk = gpui::Keystroke::parse_with_os(K.as_str(), gpui::OperatingSystem::Windows).is_ok();
			assert!(IsOk, "{K}");
		}

	}

	#[test]
	fn a_key_the_layout_does_not_type_is_left_out() {

		let Partial = layout(&[(0x34, "+")]);
		assert_eq!(layout_keys(Partial), vec![("ctrl-+".to_string(), IconSize::Small)]);

	}
}

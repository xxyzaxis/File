#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccentPalette {
	pub shades: [u32; 7],
}

impl AccentPalette {
	pub fn light2(&self) -> u32 {
		self.shades[1]
	}
	pub fn dark1(&self) -> u32 {
		self.shades[4]
	}
	pub fn base(&self) -> u32 {
		self.shades[3]
	}
}

pub fn parse_palette(Raw: &[u8]) -> Option<AccentPalette> {

	if Raw.len() < 28 {
		return None;
	}
	let mut Shades = [0u32; 7];
	for (I, S) in Shades.iter_mut().enumerate() {
		let C = &Raw[I * 4..I * 4 + 4];
		*S = (C[0] as u32) << 16 | (C[1] as u32) << 8 | C[2] as u32;
	}
	Some(AccentPalette { shades: Shades })

}

pub fn system_palette() -> Option<AccentPalette> {

	let Key = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent").ok()?;
	let Raw = Key.get_value("AccentPalette").ok()?;
	parse_palette(&Raw)

}

static OVERRIDE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(NO_OVERRIDE);
const NO_OVERRIDE: u32 = u32::MAX;

pub fn set_override(Color: Option<u32>) {
	OVERRIDE.store(Color.map_or(NO_OVERRIDE, |C| C & 0xFF_FFFF), std::sync::atomic::Ordering::Relaxed);
}

pub fn override_color() -> Option<u32> {

	let C = OVERRIDE.load(std::sync::atomic::Ordering::Relaxed);
	(C != NO_OVERRIDE).then_some(C)

}

pub fn palette() -> Option<AccentPalette> {
	match override_color() {
		Some(C) => Some(from_color(C)),
		None => system_palette(),
	}
}

fn mix(a: u32, B: u32, T: f32) -> u32 {

	let Ch = |Shift: u32| {
		let (X, Y) = (((a >> Shift) & 0xFF) as f32, ((B >> Shift) & 0xFF) as f32);
		((X + (Y - X) * T).round() as u32).min(255) << Shift
	};
	Ch(16) | Ch(8) | Ch(0)

}

pub fn from_color(Base: u32) -> AccentPalette {

	let Base = Base & 0xFF_FFFF;
	AccentPalette {
		shades: [mix(Base, 0xFF_FFFF, 0.54), mix(Base, 0xFF_FFFF, 0.36), mix(Base, 0xFF_FFFF, 0.18), Base, mix(Base, 0, 0.15), mix(Base, 0, 0.30), mix(Base, 0, 0.45)],
	}

}

pub fn parse_hex(Text: &str) -> Option<u32> {

	let T = Text.trim().trim_start_matches('#');
	if !T.chars().all(|C| C.is_ascii_hexdigit()) {
		return None;
	}
	match T.len() {
		6 => u32::from_str_radix(T, 16).ok(),
		3 => {
			let D: Vec<u32> = T.chars().filter_map(|C| C.to_digit(16)).collect();
			Some((D[0] * 17) << 16 | (D[1] * 17) << 8 | D[2] * 17)
		}
		_ => None,
	}

}

pub fn to_hex(Color: u32) -> String {
	format!("#{:06X}", Color & 0xFF_FFFF)
}

pub const DEFAULT_ACCENT: u32 = 0x0078D4;

pub fn color() -> u32 {
	palette().map_or(DEFAULT_ACCENT, |P| P.base())
}

pub fn dark_from_value(LightTheme: Option<u32>) -> bool {
	LightTheme == Some(0)
}

fn theme_value(Name: &str) -> Option<u32> {

	let Key = windows_registry::CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").ok()?;
	Key.get_u32(Name).ok()

}

pub fn system_is_dark() -> bool {
	dark_from_value(theme_value("SystemUsesLightTheme"))
}

pub fn apps_use_dark() -> bool {
	dark_from_value(theme_value("AppsUseLightTheme"))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_colour_is_read_as_the_user_writes_it() {

		assert_eq!(parse_hex("#1A2B3C"), Some(0x1A2B3C));
		assert_eq!(parse_hex("  1a2b3c "), Some(0x1A2B3C));
		assert_eq!(parse_hex("#abc"), Some(0xAABBCC));
		assert_eq!(parse_hex("#000000"), Some(0));
		for Bad in ["", "#", "#12345", "#1234567", "turuncu", "#GGGGGG", "12 34 56"] {
			assert_eq!(parse_hex(Bad), None, "{Bad:?}");
		}
		assert_eq!(to_hex(0x1A2B3C), "#1A2B3C");
		assert_eq!(to_hex(0xFF_0000_0A), "#00000A", "only the colour's three bytes");
		assert_eq!(parse_hex(&to_hex(0xF7630C)), Some(0xF7630C));

	}

	#[test]
	fn a_palette_made_from_one_colour_has_it_in_the_middle_lighter_before_and_darker_after() {

		let P = from_color(0xF7630C);
		assert_eq!(P.base(), 0xF7630C);
		let Light = |C: u32| ((C >> 16) & 0xFF) + ((C >> 8) & 0xFF) + (C & 0xFF);
		for W in P.shades.windows(2) {
			assert!(Light(W[0]) > Light(W[1]), "{:06X} is not lighter than {:06X}", W[0], W[1]);
		}
		assert!(P.shades[0] != 0xFF_FFFF && P.shades[6] != 0);
		assert_eq!(from_color(0xFF_FFFF).light2(), 0xFF_FFFF);
		assert_eq!(from_color(0).dark1(), 0);

	}

	#[test]
	fn the_users_own_colour_takes_the_place_of_windows_accent_until_it_is_cleared() {

		set_override(Some(0x107C10));
		assert_eq!(override_color(), Some(0x107C10));
		assert_eq!(color(), 0x107C10);
		assert_eq!(palette(), Some(from_color(0x107C10)));
		set_override(None);
		assert_eq!(override_color(), None);
		assert_eq!(palette(), system_palette());

	}

	#[test]
	fn the_theme_value_means_dark_only_when_it_is_zero() {

		assert!(dark_from_value(Some(0)));
		assert!(!dark_from_value(Some(1)));
		assert!(!dark_from_value(None), "no value: the light default");

	}

	#[test]
	fn the_live_values_are_readable() {

		let _ = (system_is_dark(), apps_use_dark());
		assert!(color() <= 0xFFFFFF);

	}

	#[test]
	fn parses_shades() {

		let Raw = [
			0xF0, 0xC0, 0xF4, 0, 0xDB, 0x9E, 0xE5, 0, 0xB7, 0x63, 0xCB, 0, 0xA9, 0x4D, 0xC1, 0, 0x8E, 0x3A, 0xA7, 0, 0x69, 0x27, 0x82, 0, 0x40, 0x0E,
			0x59, 0, 0x88, 0x17, 0x98, 0,
		];
		let P = parse_palette(&Raw).unwrap();
		assert_eq!(P.light2(), 0xDB9EE5);
		assert_eq!(P.dark1(), 0x8E3AA7);
		assert!(parse_palette(&Raw[..20]).is_none());

	}
}

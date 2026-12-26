pub const SHIFT: u8 = 0x01;
pub const CTRL: u8 = 0x02;
pub const ALT: u8 = 0x04;
pub const EXT: u8 = 0x08;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
	pub ctrl: bool,
	pub alt: bool,
	pub shift: bool,
	pub win: bool,
}

impl Held {
	fn flags(self) -> u8 {
		(if self.ctrl { CTRL } else { 0 }) | (if self.alt { ALT } else { 0 }) | (if self.shift { SHIFT } else { 0 })
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
	OnlyModifier,
	WinKey,
	KeyNotAllowed,
	Reserved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
	Clear,
	Set(u16),
	Refused(Refusal),
}

pub fn word(Vk: u8, Mods: u8) -> u16 {
	((Mods as u16) << 8) | Vk as u16
}

fn is_extended(Vk: u8) -> bool {
	matches!(Vk, 0x21..=0x28 | 0x2d | 0x2e | 0x6f)
}

fn allowed_key(Vk: u8) -> bool {
	matches!(Vk, b'0'..=b'9' | b'A'..=b'Z' | 0x70..=0x87 | 0x60..=0x6b | 0x6d..=0x6f | 0x20u8 | 0x21..=0x28 | 0x2d | 0x2eu8)
}

pub fn decide(Vk: u8, Held: Held) -> Decision {

	if matches!(Vk, 0x10 | 0x11 | 0x12 | 0x5b | 0x5c | 0xa0..=0xa5) {
		return Decision::Refused(Refusal::OnlyModifier);
	}
	if Held.win {
		return Decision::Refused(Refusal::WinKey);
	}
	let Mods = Held.flags();
	if Mods == 0 && (Vk == 0x08u8 || Vk == 0x2eu8) {
		return Decision::Clear;
	}
	if !allowed_key(Vk) {
		return Decision::Refused(Refusal::KeyNotAllowed);
	}
	let Mods = if Mods & (CTRL | ALT) == 0 { CTRL | ALT } else { Mods };
	let Reserved = (Mods & ALT != 0 && Mods & CTRL == 0 && (Vk == 0x73u8 || Vk == 0x20u8)) || (Mods & (CTRL | ALT) == (CTRL | ALT) && Vk == 0x2eu8);
	if Reserved {
		return Decision::Refused(Refusal::Reserved);
	}
	Decision::Set(word(Vk, Mods | if is_extended(Vk) { EXT } else { 0 }))

}

pub fn vk_from_key_name(Key: &str) -> Option<u8> {

	let b = Key.as_bytes();
	if b.len() == 1 {
		return match b[0] {
			C @ b'a'..=b'z' => Some(C.to_ascii_uppercase()),
			C @ b'0'..=b'9' => Some(C),
			_ => None,
		};
	}
	if let Some(N) = Key.strip_prefix('f').and_then(|N| N.parse::<u8>().ok()).filter(|N| (1..=24).contains(N)) {
		return Some(0x6f + N);
	}
	Some(match Key {
		"backspace" => 0x08u8,
		"delete" => 0x2eu8,
		"space" => 0x20u8,
		"pageup" => 0x21,
		"pagedown" => 0x22,
		"end" => 0x23,
		"home" => 0x24,
		"left" => 0x25,
		"up" => 0x26,
		"right" => 0x27,
		"down" => 0x28,
		"insert" => 0x2d,
		"escape" => 0x1b,
		"tab" => 0x09,
		"enter" => 0x0d,
		"control" => 0x11,
		"alt" => 0x12,
		"shift" => 0x10,
		"platform" => 0x5b,
		_ => return None,
	})

}

fn key_text(Vk: u8) -> String {
	match Vk {
		b'0'..=b'9' | b'A'..=b'Z' => (Vk as char).to_string(),
		0x70..=0x87 => format!("F{}", Vk - 0x6f),
		0x60..=0x69 => format!("Num {}", Vk - 0x60),
		0x6a => "Num *".into(),
		0x6b => "Num +".into(),
		0x6d => "Num -".into(),
		0x6e => "Num .".into(),
		0x6f => "Num /".into(),
		0x08 => "Backspace".into(),
		0x09 => "Tab".into(),
		0x0d => "Enter".into(),
		0x1b => "Esc".into(),
		0x20 => "Space".into(),
		0x21 => "Page Up".into(),
		0x22 => "Page Down".into(),
		0x23 => "End".into(),
		0x24 => "Home".into(),
		0x25 => "Left".into(),
		0x26 => "Up".into(),
		0x27 => "Right".into(),
		0x28 => "Down".into(),
		0x2d => "Insert".into(),
		0x2e => "Delete".into(),
		_ => format!("0x{Vk:02X}"),
	}
}

pub fn text(Word: u16) -> String {

	let Vk = (Word & 0xff) as u8;
	if Vk == 0 {
		return String::new();
	}
	let Mods = (Word >> 8) as u8;
	let mut Parts: Vec<String> = Vec::new();
	if Mods & CTRL != 0 {
		Parts.push("Ctrl".into());
	}
	if Mods & SHIFT != 0 {
		Parts.push("Shift".into());
	}
	if Mods & ALT != 0 {
		Parts.push("Alt".into());
	}
	Parts.push(key_text(Vk));
	Parts.join(" + ")

}

pub fn parse(S: &str) -> Option<u16> {

	let mut Mods = 0u8;
	let mut Vk = None;
	let Norm = S.trim().replace("Num +", "Num\u{1}plus").replace("Num -", "Num\u{1}minus").replace("Num *", "Num\u{1}star").replace("Num /", "Num\u{1}slash").replace("Num .", "Num\u{1}dot");
	for Part in Norm.split('+') {
		let Part = Part.trim().replace('\u{1}', " ");
		if Part.is_empty() {
			return None;
		}
		match Part.to_ascii_lowercase().as_str() {
			"ctrl" | "control" => Mods |= CTRL,
			"shift" => Mods |= SHIFT,
			"alt" => Mods |= ALT,
			Name => {
				if Vk.is_some() {
					return None;
				}
				Vk = Some(vk_from_text(Name)?);
			}
		}
	}
	let Vk = Vk?;
	Some(word(Vk, Mods | if is_extended(Vk) { EXT } else { 0 }))

}

fn vk_from_text(Name: &str) -> Option<u8> {

	let b = Name.as_bytes();
	if b.len() == 1 {
		return match b[0] {
			C @ b'a'..=b'z' => Some(C.to_ascii_uppercase()),
			C @ b'0'..=b'9' => Some(C),
			_ => None,
		};
	}
	if let Some(N) = Name.strip_prefix('f').and_then(|N| N.parse::<u8>().ok()).filter(|N| (1..=24).contains(N)) {
		return Some(0x6f + N);
	}
	if let Some(N) = Name.strip_prefix("num ") {
		return match N {
			"+" | "plus" => Some(0x6b),
			"-" | "minus" => Some(0x6d),
			"*" | "star" => Some(0x6a),
			"/" | "slash" => Some(0x6f),
			"." | "dot" => Some(0x6e),
			D if D.len() == 1 && D.as_bytes()[0].is_ascii_digit() => Some(0x60 + (D.as_bytes()[0] - b'0')),
			_ => None,
		};
	}
	Some(match Name {
		"backspace" => 0x08,
		"tab" => 0x09,
		"enter" => 0x0d,
		"esc" => 0x1b,
		"space" => 0x20,
		"page up" => 0x21,
		"page down" => 0x22,
		"end" => 0x23,
		"home" => 0x24,
		"left" => 0x25,
		"up" => 0x26,
		"right" => 0x27,
		"down" => 0x28,
		"insert" => 0x2d,
		"delete" => 0x2e,
		_ => {
			let Hex = Name.strip_prefix("0x")?;
			u8::from_str_radix(Hex, 16).ok().filter(|&V| V != 0)?
		}
	})

}

#[cfg(test)]
mod tests {
	use super::*;

	const fn held(Ctrl: bool, Alt: bool, Shift: bool) -> Held {
		Held { ctrl: Ctrl, alt: Alt, shift: Shift, win: false }
	}

	#[test]
	fn a_letter_alone_or_with_shift_is_completed_to_ctrl_alt() {

		assert_eq!(decide(b'K', held(false, false, false)), Decision::Set(word(b'K', CTRL | ALT)));
		assert_eq!(decide(b'K', held(false, false, true)), Decision::Set(word(b'K', CTRL | ALT)));
		assert_eq!(text(word(b'K', CTRL | ALT)), "Ctrl + Alt + K");

	}

	#[test]
	fn modifiers_that_are_given_are_kept() {

		assert_eq!(decide(b'K', held(true, true, false)), Decision::Set(word(b'K', CTRL | ALT)));
		assert_eq!(decide(b'K', held(true, false, true)), Decision::Set(word(b'K', CTRL | SHIFT)));
		assert_eq!(decide(b'7', held(false, true, false)), Decision::Set(word(b'7', ALT)));
		assert_eq!(decide(0x74, held(false, false, false)), Decision::Set(word(0x74, CTRL | ALT)));
		assert_eq!(decide(0x74, held(true, false, true)), Decision::Set(word(0x74, CTRL | SHIFT)));
		assert_eq!(text(word(0x74, CTRL | SHIFT)), "Ctrl + Shift + F5");
		assert_eq!(text(word(0x87, ALT)), "Alt + F24");

	}

	#[test]
	fn extended_keys_carry_the_ext_flag() {

		let Decision::Set(W) = decide(0x25, held(true, true, false)) else { panic!() };
		assert_eq!(W, word(0x25, CTRL | ALT | EXT));
		assert_eq!(text(W), "Ctrl + Alt + Left");

	}

	#[test]
	fn backspace_and_delete_clear_only_when_no_modifier_is_held() {

		assert_eq!(decide(0x08u8, held(false, false, false)), Decision::Clear);
		assert_eq!(decide(0x2eu8, held(false, false, false)), Decision::Clear);
		assert_eq!(decide(0x2eu8, held(true, false, false)), Decision::Set(word(0x2eu8, CTRL | EXT)));
		assert_eq!(decide(0x2eu8, held(true, true, false)), Decision::Refused(Refusal::Reserved));
		assert_eq!(decide(0x08u8, held(true, false, false)), Decision::Refused(Refusal::KeyNotAllowed));

	}

	#[test]
	fn refused_combinations() {

		for Vk in [0x1b, 0x09, 0x0d, 0x2c, 0x13, 0x14, 0xba] {
			assert_eq!(decide(Vk, held(true, true, false)), Decision::Refused(Refusal::KeyNotAllowed), "vk {Vk:#x}");
		}
		assert_eq!(decide(0x11, held(true, false, false)), Decision::Refused(Refusal::OnlyModifier));
		assert_eq!(decide(b'A', Held { win: true, ..held(true, false, false) }), Decision::Refused(Refusal::WinKey));
		assert_eq!(decide(0x73u8, held(false, true, false)), Decision::Refused(Refusal::Reserved));
		assert_eq!(decide(0x20u8, held(false, true, false)), Decision::Refused(Refusal::Reserved));
		assert_eq!(decide(0x73u8, held(true, true, false)), Decision::Set(word(0x73u8, CTRL | ALT)));
		assert_eq!(decide(0x73u8, held(true, false, false)), Decision::Set(word(0x73u8, CTRL)));

	}

	#[test]
	fn gpui_key_names_map_to_virtual_keys() {

		assert_eq!(vk_from_key_name("k"), Some(b'K'));
		assert_eq!(vk_from_key_name("5"), Some(b'5'));
		assert_eq!(vk_from_key_name("f1"), Some(0x70));
		assert_eq!(vk_from_key_name("f24"), Some(0x87));
		assert_eq!(vk_from_key_name("f25"), None);
		assert_eq!(vk_from_key_name("pageup"), Some(0x21));
		assert_eq!(vk_from_key_name("backspace"), Some(0x08));
		assert_eq!(vk_from_key_name("escape"), Some(0x1b));
		assert_eq!(vk_from_key_name("ç"), None);
		assert_eq!(vk_from_key_name("-"), None);
		assert_eq!(vk_from_key_name(""), None);

	}

	#[test]
	fn text_and_word_go_both_ways() {

		for Vk in (b'A'..=b'Z').chain(b'0'..=b'9').chain(0x70..=0x87).chain(0x60..=0x69).chain([0x6a, 0x6b, 0x6d, 0x6e, 0x6f]).chain(0x20..=0x28).chain([0x2d, 0x2e]) {
			for Mods in [0, CTRL, ALT, CTRL | ALT, CTRL | SHIFT, CTRL | ALT | SHIFT, SHIFT] {
				let Mods = Mods | if is_extended(Vk) { EXT } else { 0 };
				let W = word(Vk, Mods);
				assert_eq!(parse(&text(W)), Some(W), "{}", text(W));
			}
		}
		assert_eq!(parse("ctrl+alt+k"), Some(word(b'K', CTRL | ALT)));
		assert_eq!(parse("  Alt + Ctrl + Num +  "), Some(word(0x6b, CTRL | ALT)));
		assert_eq!(parse("Ctrl + Alt + Page Up"), Some(word(0x21, CTRL | ALT | EXT)));
		assert_eq!(parse(""), None);
		assert_eq!(parse("Ctrl + Alt"), None);
		assert_eq!(parse("Ctrl + A + B"), None);
		assert_eq!(parse("Ctrl + + A"), None);
		assert_eq!(parse("Ctrl + F25"), None);
		assert_eq!(text(0), "");
		assert_eq!(text(word(0xba, CTRL)), "Ctrl + 0xBA");
		assert_eq!(parse("Ctrl + 0xBA"), Some(word(0xba, CTRL)));

	}
}

use std::path::PathBuf;
use std::sync::Mutex;

use gpui::{App, Hsla, Rgba};
use serde_json::{Value, json};

pub const VERSION: u32 = 1;

pub fn path() -> Option<PathBuf> {
	crate::addons::root().map(|R| R.join("look.json"))
}

pub fn hex(C: Hsla) -> String {

	let C: Rgba = C.into();
	let Byte = |V: f32| (V.clamp(0., 1.) * 255.).round() as u8;
	let (R, G, B, A) = (Byte(C.r), Byte(C.g), Byte(C.b), Byte(C.a));
	if A == 255 { format!("#{R:02X}{G:02X}{B:02X}") } else { format!("#{R:02X}{G:02X}{B:02X}{A:02X}") }

}

fn material_name(M: crate::settings::BackdropPref) -> &'static str {

	use crate::settings::BackdropPref::*;
	match M {
		Mica => "mica",
		MicaAlt => "mica_alt",
		Acrylic => "acrylic",
		Solid => "solid",
		Glass => "glass",
	}

}

pub fn describe(S: &crate::settings::Settings, P: &crate::theme::Palette, Font: &str) -> Value {

	use crate::settings::ThemePref;
	let Theme = if S.theme == ThemePref::Black { "black" } else if P.dark { "dark" } else { "light" };
	let Material = if S.theme == ThemePref::Black { crate::settings::BackdropPref::Solid } else { S.backdrop_in_use() };
	let glass = (Material == crate::settings::BackdropPref::Glass).then(|| {
		json!({
			"frost": S.hg_frost.min(100),
			"tint": S.hg_tint.min(100),
			"refraction": S.hg_refraction.min(100),
			"saturation": S.hg_saturation.min(100),
			"surface": S.hg_surface.min(100),
		})
	});
	json!({
		"version": VERSION,
		"theme": Theme,
		"theme_setting": S.theme.code(),
		"language": S.language.resolve().code(),
		"accent": hex(P.accent),
		"font": Font,
		"text_percent": S.text_percent,
		"material": material_name(Material),
		"glass": glass,
		"colors": {
			"window": hex(P.window_bg),
			"sidebar": hex(P.sidebar_bg),
			"content": hex(P.content_bg),
			"card": hex(P.card_bg),
			"text": hex(P.text),
			"text_secondary": hex(P.text_secondary),
			"text_tertiary": hex(P.text_tertiary),
			"border": hex(P.border),
			"divider": hex(P.divider),
			"accent": hex(P.accent),
			"accent_text": hex(P.accent_text),
			"hover": hex(P.hover),
			"pressed": hex(P.pressed),
			"selection": hex(P.selection),
			"danger": hex(P.danger),
		},
	})

}

static WRITTEN: Mutex<String> = Mutex::new(String::new());

pub fn refresh(Cx: &App) {

	if crate::background::side_process() || crate::background::one_shot() {
		return;
	}
	let Some(File) = path() else { return };
	let S = Cx.global::<crate::settings::Settings>();
	let mut P = crate::theme::Palette::for_appearance(S.theme, || Cx.window_appearance());
	crate::themes::apply(&mut P);
	let Font = Cx.try_global::<crate::settings::InterfaceFont>().map(|F| F.0.to_string()).unwrap_or_default();
	let Ok(Text) = serde_json::to_string_pretty(&describe(S, &P, &Font)) else { return };
	{
		let mut Last = WRITTEN.lock().unwrap();
		if *Last == Text {
			return;
		}
		*Last = Text.clone();
	}
	std::thread::spawn(move || {
		let Some(Dir) = File.parent() else { return };
		let _ = std::fs::create_dir_all(Dir);
		let Tmp = File.with_extension("json.tmp");
		if std::fs::write(&Tmp, Text.as_bytes()).is_ok() && std::fs::rename(&Tmp, &File).is_err() {
			let _ = std::fs::remove_file(&Tmp);
		}
	});

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn colours_are_written_as_hex_with_their_alpha_only_when_they_have_one() {

		assert_eq!(hex(gpui::rgb(0x0067C0).into()), "#0067C0");
		let Clear = Hsla { a: 0.5, ..gpui::rgb(0xFFFFFF).into() };
		assert_eq!(hex(Clear), "#FFFFFF80");

	}

	#[test]
	fn the_file_names_the_theme_the_material_and_the_glass_only_with_glass() {

		use crate::settings::{BackdropPref, Settings, ThemePref};
		let mut S = Settings::default();
		S.theme = ThemePref::Dark;
		S.backdrop = BackdropPref::Acrylic;
		let V = describe(&S, &crate::theme::Palette::dark(), "Segoe UI Variable");
		assert_eq!(V["version"], VERSION);
		assert_eq!(V["theme"], "dark");
		assert_eq!(V["theme_setting"], "dark");
		assert_eq!(V["font"], "Segoe UI Variable");
		assert_eq!(V["text_percent"], 100);
		assert!(V["glass"].is_null());
		assert!(V["colors"]["text"].as_str().unwrap().starts_with('#'));
		assert_eq!(V["accent"], V["colors"]["accent"]);
		S.theme = ThemePref::Black;
		let V = describe(&S, &crate::theme::Palette::black(), "Segoe UI Variable");
		assert_eq!((V["theme"].as_str(), V["material"].as_str()), (Some("black"), Some("solid")), "Black is opaque whatever the material");

	}
}

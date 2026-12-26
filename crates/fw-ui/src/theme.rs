use gpui::{App, Global, Hsla, SharedString, WindowAppearance, font};

use crate::look::Material;
use crate::tokens::window;

pub struct Theme {
	pub dark: bool,
	pub material: Material,
	pub card: Hsla,
	pub text: Hsla,
	pub text_secondary: Hsla,
	pub border: Hsla,
	pub accent: Hsla,
	pub font_family: SharedString,
	pub animations: fn() -> bool,
}

impl Global for Theme {}

impl Theme {
	pub fn same_appearance(&self, Other: &Self) -> bool {
		self.dark == Other.dark && self.material == Other.material && self.card == Other.card
			&& self.text == Other.text && self.text_secondary == Other.text_secondary
			&& self.border == Other.border && self.accent == Other.accent && self.font_family == Other.font_family
	}

	pub fn document(&self) -> window::Document {
		if self.dark { window::DARK } else { window::LIGHT }
	}

	pub fn selection(&self) -> Hsla {
		Hsla { a: if self.dark { window::SELECTION_DARK } else { window::SELECTION_LIGHT }, ..self.accent }
	}
}

pub fn dark(Appearance: WindowAppearance) -> bool {
	matches!(Appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

fn installed(Cx: &App, Choices: &[&'static str]) -> SharedString {

	let System = Cx.text_system();
	for &Name in Choices {
		let Id = System.resolve_font(&font(Name));
		if System.get_font_for_id(Id).is_some_and(|Face| Face.family.as_str() == Name) {
			return Name.into();
		}
	}
	".SystemUIFont".into()

}

pub fn system_font(Cx: &App) -> SharedString {

	static FAMILY: std::sync::OnceLock<SharedString> = std::sync::OnceLock::new();
	FAMILY.get_or_init(|| {
		if cfg!(windows) { installed(Cx, &["Segoe UI Variable Text"]) } else { ".SystemUIFont".into() }
	}).clone()

}

pub fn mono_font(Cx: &App) -> SharedString {

	static FAMILY: std::sync::OnceLock<SharedString> = std::sync::OnceLock::new();
	FAMILY.get_or_init(|| {
		let Choices: &[&str] = if cfg!(windows) {
			&["Consolas", "Cascadia Mono", "Courier New"]
		} else if cfg!(target_os = "macos") {
			&["Menlo", "Monaco", "Courier New"]
		} else {
			&["DejaVu Sans Mono", "Noto Sans Mono", "Liberation Mono", "Ubuntu Mono"]
		};
		installed(Cx, Choices)
	}).clone()

}

#[cfg(test)]
mod tests {
	use super::*;

	fn theme(Dark: bool) -> Theme {
		Theme {
			dark: Dark, material: Material::Automatic, card: gpui::white(), text: gpui::black(),
			text_secondary: gpui::black(), border: gpui::black(), accent: gpui::rgb(0x167CAE).into(),
			font_family: ".SystemUIFont".into(), animations: || true,
		}
	}

	#[test]
	fn vibrant_windows_follow_the_same_tone() {

		use WindowAppearance::*;
		assert!(dark(Dark) && dark(VibrantDark));
		assert!(!dark(Light) && !dark(VibrantLight));

	}

	#[test]
	fn text_selection_keeps_the_accent_and_sets_its_own_opacity() {
		for (Dark, A) in [(false, 0.32), (true, 0.45)] {
			let mut T = theme(Dark);
			T.accent.a = 0.1;
			assert_eq!(T.selection(), Hsla { a: A, ..T.accent });
			let Doc = T.document();
			assert_eq!(Doc.ink.l > Doc.paper.l, Dark);
			assert_eq!(Doc.ink.l > Doc.code.l, Dark);
		}
	}

	#[test]
	fn only_changes_to_window_styles_need_a_new_theme() {

		let T = theme(false);
		assert!(T.same_appearance(&theme(false)));
		assert!(!T.same_appearance(&theme(true)));
		assert!(!T.same_appearance(&Theme { font_family: "Inal Sans".into(), ..theme(false) }));
		assert!(!T.same_appearance(&Theme { accent: gpui::white(), ..theme(false) }));
		assert!(!T.same_appearance(&Theme { material: Material::Glass, ..theme(false) }));
		assert!(!T.same_appearance(&Theme { card: gpui::black(), ..theme(false) }));

	}
}

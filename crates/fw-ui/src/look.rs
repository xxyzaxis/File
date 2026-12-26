use gpui::{Hsla, Styled, WindowBackgroundAppearance};

use crate::tokens::popup;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Material {
	Automatic,
	Solid,
	Mica,
	MicaAlt,
	Acrylic,
	Glass,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Popup {
	Card,
	Plain,
	Mica,
	MicaAlt,
	Acrylic,
	Glass,
}

impl Material {
	pub fn resolve(self, OwnerGlass: bool, Explorer: bool, Materials: bool, Glass: bool) -> Popup {
		match self {
			Self::Automatic if Explorer => Popup::Card,
			Self::Automatic if OwnerGlass && Glass => Popup::Glass,
			Self::Automatic if Materials => Popup::Acrylic,
			Self::Automatic => Popup::Plain,
			Self::Glass if Glass => Popup::Glass,
			Self::Mica if Materials => Popup::Mica,
			Self::MicaAlt if Materials => Popup::MicaAlt,
			Self::Acrylic if Materials => Popup::Acrylic,
			_ => Popup::Card,
		}
	}
}

impl Popup {
	pub fn glass(self) -> bool {
		self == Self::Glass
	}

	pub fn panel<T: Styled>(self, Panel: T, Border: Hsla) -> T {
		if self == Self::Card { crate::tokens::raised(Panel).border_color(Border) } else { Panel }
	}

	pub fn background(self, ClearCorners: bool) -> WindowBackgroundAppearance {

		use WindowBackgroundAppearance::*;
		match self {
			Self::Card if ClearCorners => Transparent,
			Self::Card | Self::Plain => Opaque,
			Self::Mica => MicaBackdrop,
			Self::MicaAlt => MicaAltBackdrop,
			Self::Acrylic => Blurred,
			Self::Glass => Transparent,
		}

	}
}

#[derive(Clone, Copy)]
pub struct Look {
	pub dark: bool,
	pub card: Hsla,
	pub tint_glass: bool,
	pub black_ground: Option<Hsla>,
}

impl Look {
	pub fn fill(self, Surface: Popup, Fallback: bool) -> Hsla {

		if Surface == Popup::Glass {
			return crate::glass::panel_fill(self.dark, Fallback, true, self.tint_glass.then_some(self.card));
		}
		if Surface != Popup::Card && let Some(Ground) = self.black_ground {
			return Hsla { a: 1., ..Ground };
		}
		let A = if matches!(Surface, Popup::Card | Popup::Plain) { 1. } else { popup::WASH };
		Hsla { a: A, ..self.card }

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::rgb;
	use WindowBackgroundAppearance::*;

	#[test]
	fn automatic_follows_the_owner_except_for_explorer_cards() {

		use Material::Automatic;
		assert_eq!(Automatic.resolve(false, false, true, true), Popup::Acrylic);
		assert_eq!(Automatic.resolve(true, false, false, true), Popup::Glass);
		assert_eq!(Automatic.resolve(true, true, true, true), Popup::Card);
		assert_eq!(Automatic.resolve(false, true, false, true), Popup::Card);
		assert_eq!(Automatic.resolve(true, false, true, false), Popup::Acrylic);
		assert_eq!(Automatic.resolve(false, false, false, true), Popup::Plain);
		assert_eq!(Popup::Plain.background(true), Opaque);
		assert_eq!(Popup::Card.background(true), Transparent);
		assert_eq!(Popup::Card.background(false), Opaque);

	}

	#[test]
	fn chosen_materials_override_the_owner_and_fall_back_to_cards() {

		for (Choice, Bg) in [(Material::Mica, MicaBackdrop), (Material::MicaAlt, MicaAltBackdrop),
			(Material::Acrylic, Blurred), (Material::Solid, Opaque), (Material::Glass, Transparent)] {
			assert_eq!(Choice.resolve(true, true, true, true).background(false), Bg);
			assert_eq!(Choice.resolve(true, false, false, false), Popup::Card);
		}
		assert_eq!(Material::Glass.resolve(false, true, false, true), Popup::Glass);
		assert_eq!(Material::Glass.resolve(false, false, true, false), Popup::Card);

	}

	#[test]
	fn stock_glass_keeps_its_neutral_wash() {
		for (Dark, Card, Ground, Colour) in [(false, popup::LIGHT, None, 1.), (true, popup::DARK, None, 0.),
			(true, popup::BLACK, Some(gpui::black()), 0.)] {
			let Look = Look { dark: Dark, card: Card, tint_glass: false, black_ground: Ground };
			let Wash = Look.fill(Popup::Glass, false);
			assert_eq!(Wash, gpui::hsla(0., 0., Colour, if Dark { 0.28 } else { 0.45 }));
			assert!(Look.fill(Popup::Glass, true).a > Wash.a);
		}
	}

	#[test]
	fn the_material_controls_opacity_and_the_palette_controls_colour() {

		let Card = Hsla { a: 0.13, ..rgb(0x754445).into() };
		let Look = Look { dark: true, card: Card, tint_glass: true, black_ground: None };
		for (Surface, A) in [(Popup::Plain, 1.), (Popup::Card, 1.), (Popup::Mica, 0.8),
			(Popup::MicaAlt, 0.8), (Popup::Acrylic, 0.8), (Popup::Glass, 0.28)] {
			assert_eq!(Look.fill(Surface, false), Hsla { a: A, ..Card });
		}
		assert_eq!(Look.fill(Popup::Glass, true), Hsla { a: 0.82, ..Card });
		let Black = Look { black_ground: Some(rgb(0).into()), ..Look };
		assert_eq!(Black.fill(Popup::Acrylic, false), Hsla::from(rgb(0)));

	}
}

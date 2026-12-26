use gpui::{Global, Hsla, rgb};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tint {
	pub rgb: u32,
	pub alpha: f32,
}

impl Tint {
	pub const fn new(Rgb: u32, Alpha: f32) -> Tint {
		Tint { rgb: Rgb, alpha: Alpha }
	}

	pub fn hsla(self) -> Hsla {

		let mut H: Hsla = rgb(self.rgb).into();
		H.a = self.alpha;
		H

	}

	pub fn mix(A: Tint, B: Tint, T: f32) -> Tint {

		let T = T.clamp(0.0, 1.0);
		let Ch = |Shift: u32| {
			let (X, Y) = (((A.rgb >> Shift) & 0xFF) as f32, ((B.rgb >> Shift) & 0xFF) as f32);
			(X + (Y - X) * T).round() as u32
		};
		Tint { rgb: Ch(16) << 16 | Ch(8) << 8 | Ch(0), alpha: A.alpha + (B.alpha - A.alpha) * T }

	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
	pub mix: f32,
}

impl Palette {
	pub fn of(Dark: bool) -> Palette {
		Palette { mix: if Dark { 0.0 } else { 1.0 } }
	}

	fn pick(self, F: impl Fn(bool) -> Tint) -> Tint {
		Tint::mix(F(true), F(false), self.mix)
	}

	pub fn fallback_fill(self) -> Tint {
		self.pick(fallback_fill)
	}

	pub fn text(self) -> Tint {
		self.pick(text)
	}

	pub fn text_secondary(self) -> Tint {
		self.pick(text_secondary)
	}

	pub fn field_fill(self) -> Tint {
		self.pick(field_fill)
	}

	pub fn hover_fill(self) -> Tint {
		self.pick(hover_fill)
	}

	pub fn pressed_fill(self) -> Tint {
		self.pick(pressed_fill)
	}

	pub fn press_plate(self) -> Tint {
		self.pick(press_plate)
	}

	pub fn separator(self) -> Tint {
		self.pick(separator)
	}

	pub fn running_dot(self, InFront: bool) -> Tint {
		self.pick(|D| running_dot(D, InFront))
	}

	pub fn placeholder_fill(self) -> Tint {
		self.pick(placeholder_fill)
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Env {
	pub dark: bool,
	pub accent: u32,
	pub scale: f32,
	pub size: f32,
}

impl Global for Env {}

impl Env {
	#[cfg(test)]
	pub fn read(Scale: f32) -> Env {
		Env::read_sized(Scale, 1.0)
	}

	pub fn read_sized(Scale: f32, Size: f32) -> Env {
		Env {
			dark: fw_win::accent::system_is_dark(),
			accent: fw_win::accent::color(),
			scale: if Scale > 0.0 { Scale } else { 1.0 },
			size: fw_win::dock::size::sane(Size),
		}
	}

	pub fn unit(&self) -> f32 {
		fw_win::dock::size::unit(self.scale, self.size)
	}
}

static PLAIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static APP_THEME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static POPUP_NO_GLASS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn plain() -> bool {
	PLAIN.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_plain(On: bool) {
	PLAIN.store(On, std::sync::atomic::Ordering::Relaxed);
}

const OPACITY_UNSET: u8 = u8::MAX;
static OPACITY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(OPACITY_UNSET);

pub fn opacity() -> Option<u8> {

	let V = OPACITY.load(std::sync::atomic::Ordering::Relaxed);
	(V != OPACITY_UNSET).then_some(V.min(100))

}

pub fn set_opacity(V: Option<u8>) {

	let Raw = V.map_or(OPACITY_UNSET, |N| N.min(100));
	OPACITY.store(Raw, std::sync::atomic::Ordering::Relaxed);

}

const TEXT_UNSET: u32 = u32::MAX;
static TEXT_COLOR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(TEXT_UNSET);

pub fn text_color() -> Option<u32> {

	let V = TEXT_COLOR.load(std::sync::atomic::Ordering::Relaxed);
	(V != TEXT_UNSET).then_some(V & 0xFF_FFFF)

}

pub fn set_text_color(C: Option<u32>) {
	TEXT_COLOR.store(C.map_or(TEXT_UNSET, |C| C & 0xFF_FFFF), std::sync::atomic::Ordering::Relaxed);
}

fn chosen_or(Chosen: Option<u32>, Own: impl FnOnce() -> Tint) -> Tint {
	Chosen.map_or_else(Own, |Rgb| Tint::new(Rgb, 1.0))
}

pub fn follows_app_theme() -> bool {
	APP_THEME.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_follows_app_theme(On: bool) {
	APP_THEME.store(On, std::sync::atomic::Ordering::Relaxed);
}

pub fn popup_no_glass() -> bool {
	POPUP_NO_GLASS.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_popup_no_glass(On: bool) {
	POPUP_NO_GLASS.store(On, std::sync::atomic::Ordering::Relaxed);
}

fn tint_of(C: Hsla) -> Tint {

	let R = C.to_rgb();
	let Rgb = ((R.r.clamp(0.0, 1.0) * 255.0).round() as u32) << 16
		| ((R.g.clamp(0.0, 1.0) * 255.0).round() as u32) << 8
		| ((R.b.clamp(0.0, 1.0) * 255.0).round() as u32);
	Tint::new(Rgb, R.a.clamp(0.0, 1.0))

}

fn fallback_fill_for(Dark: bool, GlassAvailable: bool, Plain: bool, Opacity: Option<u8>) -> Tint {

	let Rgb = if Dark { 0x1C1C1E } else { 0xF5F5F7 };
	if Plain {
		let Alpha = Opacity.map_or(1.0, |V| f32::from(V.min(100)) / 100.0);
		return Tint::new(Rgb, Alpha);
	}
	let Alpha = if !GlassAvailable { 1.0 } else if Dark { 0.72 } else { 0.78 };
	Tint::new(Rgb, Alpha)

}

pub fn fallback_fill(Dark: bool) -> Tint {

	if follows_app_theme() {
		let plain = !crate::settings::glass_available() || plain();
		let P = app_theme(Dark);
		let (Rgb, _) = solid_bar_rgb(&P);
		let Alpha = if plain { opacity().map_or(1.0, |V| f32::from(V.min(100)) / 100.0) } else { 0.82 };
		return Tint::new(Rgb, Alpha);
	}
	fallback_fill_for(Dark, crate::settings::glass_available(), plain(), opacity())

}

pub fn text(Dark: bool) -> Tint {
	chosen_or(text_color(), || {
		if follows_app_theme() {
			return tint_of(app_theme(Dark).text);
		}
		if Dark { Tint::new(0xFFFFFF, 0.94) } else { Tint::new(0x1A1A1A, 0.92) }
	})
}

pub fn text_secondary(Dark: bool) -> Tint {
	chosen_or(text_color(), || {
		if follows_app_theme() {
			return tint_of(app_theme(Dark).text_secondary);
		}
		if Dark { Tint::new(0xFFFFFF, 0.70) } else { Tint::new(0x000000, 0.62) }
	})
}

pub fn field_fill(Dark: bool) -> Tint {

	if follows_app_theme() {
		let T = tint_of(app_theme(Dark).tile_bg);
		if T.alpha > 0.01 {
			return T;
		}
	}
	if Dark { Tint::new(0xFFFFFF, 0.10) } else { Tint::new(0x000000, 0.07) }

}

pub fn hover_fill(Dark: bool) -> Tint {

	if follows_app_theme() {
		return tint_of(app_theme(Dark).hover);
	}
	if Dark { Tint::new(0xFFFFFF, 0.10) } else { Tint::new(0x000000, 0.08) }

}

pub fn pressed_fill(Dark: bool) -> Tint {

	if follows_app_theme() {
		return tint_of(app_theme(Dark).pressed);
	}
	if Dark { Tint::new(0xFFFFFF, 0.16) } else { Tint::new(0x000000, 0.13) }

}

pub fn press_plate(Dark: bool) -> Tint {
	if Dark { Tint::new(0xFFFFFF, 0.24) } else { Tint::new(0x000000, 0.19) }
}

pub fn separator(Dark: bool) -> Tint {
	if Dark { Tint::new(0xFFFFFF, 0.22) } else { Tint::new(0x000000, 0.20) }
}

pub fn running_dot(Dark: bool, InFront: bool) -> Tint {
	match (Dark, InFront) {
		(true, false) => Tint::new(0xFFFFFF, 0.60),
		(true, true) => Tint::new(0xFFFFFF, 0.95),
		(false, false) => Tint::new(0x000000, 0.50),
		(false, true) => Tint::new(0x000000, 0.85),
	}
}

pub fn failed_dot() -> Tint {
	Tint::new(0xE5484D, 0.95)
}

pub fn attention_dot() -> Tint {
	Tint::new(0xE5484D, 1.0)
}

pub fn running_dot_size(InFront: bool) -> (f32, f32) {
	if InFront { (14.0, 4.0) } else { (4.0, 4.0) }
}

pub fn placeholder_fill(Dark: bool) -> Tint {
	if Dark { Tint::new(0xFFFFFF, 0.14) } else { Tint::new(0x000000, 0.10) }
}

pub fn app_theme(SystemDark: bool) -> crate::theme::Palette {

	let mut P = match crate::settings::theme_override() {
		crate::settings::ThemePref::Light => crate::theme::Palette::light(),
		crate::settings::ThemePref::Dark => crate::theme::Palette::dark(),
		crate::settings::ThemePref::Black => crate::theme::Palette::black(),
		crate::settings::ThemePref::System => {
			if SystemDark { crate::theme::Palette::dark() } else { crate::theme::Palette::light() }
		}
	};
	crate::themes::apply(&mut P);
	P

}

pub fn hsla_to_rgb_over(C: Hsla, BaseRgb: u32) -> u32 {

	let Rgba = C.to_rgb();
	let A = Rgba.a.clamp(0.0, 1.0);
	let Mix = |Fg: f32, Shift: u32| -> u32 {
		let Bg = ((BaseRgb >> Shift) & 0xFF) as f32 / 255.0;
		((Fg * A + Bg * (1.0 - A)).clamp(0.0, 1.0) * 255.0).round() as u32
	};
	(Mix(Rgba.r, 16) << 16) | (Mix(Rgba.g, 8) << 8) | Mix(Rgba.b, 0)

}

pub fn solid_bar_rgb(P: &crate::theme::Palette) -> (u32, u32) {

	let Base = if P.dark { 0x1C1C1E } else { 0xF3F3F3 };
	let Fill = if crate::settings::theme_override() == crate::settings::ThemePref::Black {
		0x000000
	} else {
		hsla_to_rgb_over(P.card_bg, Base)
	};
	let Border = hsla_to_rgb_over(P.border, Fill);
	(Fill, Border)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_chosen_text_colour_wins_and_is_opaque() {

		let Own = Tint::new(0xFFFFFF, 0.70);
		assert_eq!(chosen_or(Some(0xFFFFFF), || Own), Tint::new(0xFFFFFF, 1.0));
		assert_eq!(chosen_or(Some(0x0078D4), || Own), Tint::new(0x0078D4, 1.0));
		assert_eq!(chosen_or(None, || Own), Own);

	}

	#[test]
	fn the_fallback_fill_is_the_one_the_design_names() {

		assert_eq!(fallback_fill(true), Tint::new(0x1C1C1E, 0.72));
		assert_eq!(fallback_fill(false), Tint::new(0xF5F5F7, 0.78));

	}

	#[test]
	fn solid_background_stays_opaque_until_opacity_is_set() {

		assert_eq!(fallback_fill_for(true, true, true, None), Tint::new(0x1C1C1E, 1.0));
		assert_eq!(fallback_fill_for(false, true, true, None), Tint::new(0xF5F5F7, 1.0));
		assert_eq!(fallback_fill_for(true, true, true, Some(40)), Tint::new(0x1C1C1E, 0.40));
		assert_eq!(fallback_fill_for(false, true, true, Some(0)), Tint::new(0xF5F5F7, 0.0));
		assert_eq!(fallback_fill_for(true, false, false, None), Tint::new(0x1C1C1E, 1.0));

	}

	#[test]
	fn dark_and_light_differ_everywhere() {

		let Pairs = [
			(text(true), text(false)),
			(text_secondary(true), text_secondary(false)),
			(field_fill(true), field_fill(false)),
			(hover_fill(true), hover_fill(false)),
			(pressed_fill(true), pressed_fill(false)),
			(press_plate(true), press_plate(false)),
			(separator(true), separator(false)),
			(running_dot(true, true), running_dot(false, true)),
			(placeholder_fill(true), placeholder_fill(false)),
		];
		for (D, L) in Pairs {
			assert_ne!(D, L);
		}

	}

	#[test]
	fn text_is_light_on_dark_and_dark_on_light() {

		assert_eq!(text(true).rgb, 0xFFFFFF);
		assert!(text(false).rgb < 0x404040);

	}

	#[test]
	fn the_search_field_is_white_at_ten_percent_on_the_dark_glass() {
		assert_eq!(field_fill(true), Tint::new(0xFFFFFF, 0.10));
	}

	#[test]
	fn pressing_is_stronger_than_hovering() {
		for Dark in [true, false] {
			assert!(pressed_fill(Dark).alpha > hover_fill(Dark).alpha);
		}
	}

	#[test]
	fn the_press_plate_is_stronger_than_the_hover_plate_and_the_pressed_fill() {

		for Dark in [true, false] {
			assert!(press_plate(Dark).alpha > pressed_fill(Dark).alpha);
			assert!(press_plate(Dark).alpha > hover_fill(Dark).alpha);
		}
		assert_eq!(Palette::of(true).press_plate(), press_plate(true));

	}

	#[test]
	fn the_app_in_front_has_a_wider_mark() {

		let (W0, H0) = running_dot_size(false);
		let (W1, H1) = running_dot_size(true);
		assert!(W1 > W0);
		assert_eq!(H0, H1);
		assert!(running_dot(true, true).alpha > running_dot(true, false).alpha);

	}

	#[test]
	fn a_tint_becomes_a_colour_with_its_opacity() {

		let H = Tint::new(0x1C1C1E, 0.72).hsla();
		assert!((H.a - 0.72).abs() < 1e-6);

	}

	#[test]
	fn a_palette_at_rest_is_the_plain_look_and_between_it_is_a_mix() {

		assert_eq!(Palette::of(true).text(), text(true));
		assert_eq!(Palette::of(false).text(), text(false));
		assert_eq!(Palette::of(true).fallback_fill(), fallback_fill(true));
		assert_eq!(Palette::of(false).running_dot(true), running_dot(false, true));
		let Mid = Palette { mix: 0.5 }.text();
		let (D, L) = (text(true), text(false));
		assert!(Mid.rgb > L.rgb && Mid.rgb < D.rgb, "between the dark text colour and the light one: {:06x}", Mid.rgb);
		assert!(Mid.alpha > L.alpha.min(D.alpha) - 1e-6 && Mid.alpha < D.alpha.max(L.alpha) + 1e-6);

	}

	#[test]
	fn mixing_tints_stays_inside_their_range() {

		let (A, B) = (Tint::new(0x000000, 0.0), Tint::new(0xFFFFFF, 1.0));
		assert_eq!(Tint::mix(A, B, 0.0), A);
		assert_eq!(Tint::mix(A, B, 1.0), B);
		assert_eq!(Tint::mix(A, B, 7.0), B, "beyond the ends is the end");
		assert_eq!(Tint::mix(A, B, -1.0), A);
		let M = Tint::mix(A, B, 0.5);
		assert_eq!(M.rgb, 0x808080);
		assert!((M.alpha - 0.5).abs() < 1e-6);

	}

	#[test]
	fn a_broken_scale_reads_as_one() {

		assert_eq!(Env::read(0.0).scale, 1.0);
		assert_eq!(Env::read(1.5).scale, 1.5);

	}

	#[test]
	fn the_dock_unit_is_the_scale_times_the_size_and_the_default_size_changes_nothing() {

		assert_eq!(Env::read(1.5).size, 1.0);
		assert_eq!(Env::read(1.5).unit(), 1.5);
		assert_eq!(Env::read_sized(1.0, 1.4).unit(), 1.4);
		assert!((Env::read_sized(1.5, 0.85).unit() - 1.275).abs() < 1e-6);
		assert_eq!(Env::read_sized(1.0, f32::NAN).size, 1.0, "a broken size reads as the default");

	}
}

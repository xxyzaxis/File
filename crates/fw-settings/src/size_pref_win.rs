use std::fmt;

use fw_win::dock::size_live as live;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DockSizePref(u16);

pub const START: u16 = 850;

impl Default for DockSizePref {
	fn default() -> Self {
		DockSizePref(START)
	}
}

impl DockSizePref {
	pub fn from_permille(Permille: u16) -> DockSizePref {
		DockSizePref(live::clamp(Permille))
	}

	pub fn from_number(V: f64) -> DockSizePref {

		if V.is_nan() {
			return DockSizePref::default();
		}
		DockSizePref(live::from_number(V))

	}

	pub fn permille(self) -> u16 {
		self.0
	}

	pub fn factor(self) -> f32 {
		live::factor(self.0)
	}

	pub fn position(self) -> u8 {
		live::position_of(self.0)
	}

	pub fn at_position(Position: u8) -> DockSizePref {
		DockSizePref(live::at_position(Position))
	}

	pub fn percent_text(self, Turkish: bool) -> String {
		live::percent_text(self.0, Turkish)
	}
}

pub fn side_permille(Same: bool, SideSize: u8, DockSize: DockSizePref) -> u16 {
	if Same || SideSize == 0 { DockSize.permille() } else { live::clamp(u16::from(SideSize) * 10) }
}

pub fn monitor_size(DockSize: DockSizePref, OtherSame: bool, OtherSize: u8, Home: bool) -> DockSizePref {
	if Home || OtherSame || OtherSize == 0 { DockSize } else { DockSizePref::from_permille(u16::from(OtherSize) * 10) }
}

pub fn band_thickness_for(Unit: f32, SideUnit: f32, Vertical: bool, Thin: bool) -> i32 {

	let Middle = fw_win::dock::thin::reserved_thickness(Unit, Thin);
	let SideH = if Vertical { fw_win::dock::layout::MIDDLE_HEIGHT } else { fw_win::dock::layout::SIDE_HEIGHT };
	let Side = fw_win::dock::layout::px(SideH, SideUnit) + 2 * fw_win::dock::layout::px(fw_win::dock::layout::margin_bottom(), Unit);
	Middle.max(Side)

}

impl Serialize for DockSizePref {
	fn serialize<S: Serializer>(&self, S: S) -> Result<S::Ok, S::Error> {
		match live::legacy_name(self.0) {
			Some(Name) => S.serialize_str(Name),
			None => S.serialize_f64(f64::from(self.0) / 1000.0),
		}
	}
}

struct SizeVisitor;

impl Visitor<'_> for SizeVisitor {
	type Value = DockSizePref;

	fn expecting(&self, F: &mut fmt::Formatter) -> fmt::Result {
		F.write_str("a number from 0.5 to 1.5, or small, medium, large or xlarge")
	}

	fn visit_str<E: de::Error>(self, V: &str) -> Result<DockSizePref, E> {
		Ok(live::from_legacy_name(V).map_or_else(DockSizePref::default, DockSizePref))
	}

	fn visit_f64<E: de::Error>(self, V: f64) -> Result<DockSizePref, E> {
		Ok(DockSizePref::from_number(V))
	}

	fn visit_i64<E: de::Error>(self, V: i64) -> Result<DockSizePref, E> {
		Ok(DockSizePref::from_number(V as f64))
	}

	fn visit_u64<E: de::Error>(self, V: u64) -> Result<DockSizePref, E> {
		Ok(DockSizePref::from_number(V as f64))
	}

}

impl<'de> Deserialize<'de> for DockSizePref {
	fn deserialize<D: Deserializer<'de>>(D: D) -> Result<Self, D::Error> {
		D.deserialize_any(SizeVisitor)
	}
}

#[cfg(test)]
mod tests {
	use super::DockSizePref;
	use crate::Settings;

	fn read(Line: &str) -> Settings {
		Settings::parse_lenient_pub(Line).unwrap()
	}

	#[test]
	fn the_dock_starts_at_85_percent_and_a_file_from_before_has_no_size() {

		assert_eq!(Settings::default().dock_size, DockSizePref::default());
		assert_eq!(read("theme = \"dark\"\n").dock_size.permille(), 850);
		assert_eq!(DockSizePref::default().factor(), 0.85, "the old Small");

	}

	#[test]
	fn the_four_old_names_load_as_the_factor_they_meant_and_round_trip_as_names() {

		for (Name, Factor) in [("small", 0.85f32), ("medium", 1.0), ("large", 1.2), ("xlarge", 1.4)] {
			let S = read(&format!("dock_size = \"{Name}\"\n"));
			assert_eq!(S.dock_size.factor(), Factor, "{Name}");
			let Text = toml::to_string_pretty(&S).unwrap();
			assert!(Text.contains(&format!("dock_size = \"{Name}\"")), "{Text}");
			assert_eq!(read(&Text).dock_size, S.dock_size);
		}
		let Text = toml::to_string_pretty(&Settings::default()).unwrap();
		assert!(Text.contains("dock_size = \"small\""), "{Text}");

	}

	#[test]
	fn a_number_loads_as_a_number_and_is_saved_as_one() {

		for (Text, Permille) in [("1.25", 1250), ("0.5", 500), ("0.75", 750), ("1.5", 1500), ("1.23", 1230), ("1.05", 1050), ("1.0", 1000), ("1", 1000)] {
			let S = read(&format!("dock_size = {Text}\n"));
			assert_eq!(S.dock_size.permille(), Permille, "{Text}");
		}
		for Permille in (500..=1500).step_by(5) {
			let S = Settings { dock_size: DockSizePref::from_permille(Permille), ..Default::default() };
			let Text = toml::to_string_pretty(&S).unwrap();
			assert_eq!(read(&Text).dock_size.permille(), Permille, "{Text}");
			let Named = matches!(Permille, 850 | 1000 | 1200 | 1400);
			assert_eq!(Text.contains("dock_size = \""), Named, "{Text}");
		}
		let Text = toml::to_string_pretty(&Settings { dock_size: DockSizePref::from_permille(1230), ..Default::default() }).unwrap();
		assert!(Text.contains("dock_size = 1.23\n"), "{Text}");

	}

	#[test]
	fn a_number_outside_the_range_is_cut_to_it() {
		for (Text, Permille) in [("0", 500), ("0.0", 500), ("-2", 500), ("-0.5", 500), ("0.1", 500), ("1.51", 1500), ("2", 1500), ("100", 1500), ("1e300", 1500), ("inf", 1500), ("-inf", 500)] {
			assert_eq!(read(&format!("dock_size = {Text}\n")).dock_size.permille(), Permille, "{Text}");
		}
	}

	#[test]
	fn nan_and_anything_that_is_not_a_size_load_as_the_default_and_cost_nothing_else() {
		for Text in ["nan", "+nan", "-nan", "\"gigantic\"", "\"\"", "\"1.25\"", "true", "[1.2]", "{ a = 1 }"] {
			let S = read(&format!("dock_size = {Text}\nshow_hidden = true\n"));
			assert_eq!(S.dock_size.permille(), 850, "{Text}");
			assert!(S.show_hidden, "{Text}");
		}
	}

	#[test]
	fn the_value_at_a_slider_position_and_back() {

		for P in 0..=20u8 {
			let V = DockSizePref::at_position(P);
			assert_eq!(V.position(), P);
			assert_eq!(V.permille(), 500 + 50 * u16::from(P));
		}
		assert_eq!(DockSizePref::at_position(7), DockSizePref::default());
		assert_eq!(DockSizePref::from_permille(1230).position(), 15);

	}

	#[test]
	fn the_percent_text_follows_the_value_in_both_languages() {

		let V = DockSizePref::default();
		assert_eq!(V.percent_text(true), "%85");
		assert_eq!(V.percent_text(false), "85%");
		assert_eq!(DockSizePref::from_permille(1250).percent_text(true), "%125");

	}

	#[test]
	fn side_permille_follows_dock_size_when_same_and_clamps_otherwise() {

		let Dock = DockSizePref::from_permille(850);
		assert_eq!(super::side_permille(true, 125, Dock), 850);
		assert_eq!(super::side_permille(false, 0, Dock), 850);
		assert_eq!(super::side_permille(false, 125, Dock), 1250);
		assert_eq!(super::side_permille(false, 10, Dock), 500);
		assert_eq!(super::side_permille(false, 250, Dock), 1500);
		assert!(Settings::default().dock_side_same);
		assert_eq!(Settings::default().dock_side_size, 100);
		assert_eq!(read("dock_side_same = false\ndock_side_size = 125\n").dock_side_size, 125);

	}

	#[test]
	fn the_other_monitors_have_their_own_size_only_when_asked() {

		let Dock = DockSizePref::from_permille(850);
		let Size = |Same, Other, Home| super::monitor_size(Dock, Same, Other, Home).permille();
		assert_eq!(Size(true, 125, false), 850);
		assert_eq!(Size(false, 125, true), 850, "the main monitor keeps dock_size");
		assert_eq!(Size(false, 125, false), 1250);
		assert_eq!(Size(false, 0, false), 850);
		assert_eq!(Size(false, 10, false), 500);
		assert_eq!(Size(false, 250, false), 1500);
		let Other = super::monitor_size(Dock, false, 70, false);
		assert_eq!(super::side_permille(true, 125, Other), 700);
		assert_eq!(super::side_permille(false, 125, Other), 1250);
		assert!(Settings::default().dock_other_same);
		assert_eq!(Settings::default().dock_other_size, 100);
		let S = read("dock_other_same = false\ndock_other_size = 70\n");
		assert!(!S.dock_other_same);
		assert_eq!(S.dock_other_size, 70);

	}
}

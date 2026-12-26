use crate::settings::{BackdropPref, MenuMaterial, Settings};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Preset {
	Everywhere,
	DockOnly,
	None,
}

impl Preset {
	pub(crate) const ALL: [Preset; 3] = [Preset::Everywhere, Preset::DockOnly, Preset::None];
}

fn glass_at(S: &Settings) -> [bool; 5] {

	let Window = S.backdrop == BackdropPref::Glass;
	let Menus = S.menu_material == MenuMaterial::Glass || (S.menu_material == MenuMaterial::Automatic && Window);
	let Picker = Window && S.picker_see_through;
	[Window, Menus, !S.dock_opaque, S.dock_switcher_glass, Picker]

}

pub(crate) fn of(S: &Settings) -> Option<Preset> {
	match glass_at(S) {
		[true, true, true, true, true] => Some(Preset::Everywhere),
		[false, false, true, true, false] => Some(Preset::DockOnly),
		[false, false, false, false, false] => Some(Preset::None),
		_ => None,
	}
}

pub(crate) fn apply(S: &mut Settings, Preset: Preset) {

	let D = Settings::default();
	let Glass = Preset == Preset::Everywhere;
	if Glass {
		S.backdrop = BackdropPref::Glass;
		if S.menu_material != MenuMaterial::Glass {
			S.menu_material = MenuMaterial::Automatic;
		}
	} else {
		if S.backdrop == BackdropPref::Glass {
			S.backdrop = D.backdrop;
		}
		if S.menu_material == MenuMaterial::Glass {
			S.menu_material = D.menu_material;
		}
	}
	S.picker_see_through = Glass;
	S.dock_opaque = Preset == Preset::None;
	S.dock_switcher_glass = Preset != Preset::None;

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn each_preset_round_trips_and_the_defaults_are_glass_on_the_dock_only() {

		assert_eq!(of(&Settings::default()), Some(Preset::DockOnly));
		for From in Preset::ALL {
			for To in Preset::ALL {
				let mut S = Settings::default();
				apply(&mut S, From);
				apply(&mut S, To);
				assert_eq!(of(&S), Some(To), "{From:?} then {To:?}");
			}
		}
		let mut S = Settings::default();
		S.dock_opaque = true;
		assert_eq!(of(&S), None, "a solid Dock with glass behind Alt+Tab is none of the three");
		let mut S = Settings::default();
		apply(&mut S, Preset::Everywhere);
		S.menu_material = MenuMaterial::Solid;
		assert_eq!(of(&S), None);

	}

	#[test]
	fn a_material_chosen_by_hand_stays_when_glass_leaves() {

		let mut S = Settings { backdrop: BackdropPref::Acrylic, menu_material: MenuMaterial::Mica, ..Settings::default() };
		apply(&mut S, Preset::None);
		assert_eq!((S.backdrop, S.menu_material), (BackdropPref::Acrylic, MenuMaterial::Mica));
		apply(&mut S, Preset::Everywhere);
		assert_eq!((S.backdrop, S.menu_material), (BackdropPref::Glass, MenuMaterial::Automatic));
		apply(&mut S, Preset::DockOnly);
		assert_eq!(S.backdrop, Settings::default().backdrop);
		assert_eq!(of(&S), Some(Preset::DockOnly));

	}

	#[test]
	fn a_preset_writes_only_its_five_settings() {

		let Fields = ["backdrop", "menu_material", "dock_opaque", "dock_switcher_glass", "picker_see_through"];
		for Preset in Preset::ALL {
			let mut S = Settings::default();
			apply(&mut S, Preset);
			let Before = toml::Value::try_from(Settings::default()).unwrap();
			let After = toml::Value::try_from(&S).unwrap();
			let (Before, After) = (Before.as_table().unwrap(), After.as_table().unwrap());
			for (Key, Value) in After {
				if Before.get(Key) != Some(Value) {
					assert!(Fields.contains(&Key.as_str()), "{Preset:?} changed {Key}");
				}
			}
		}

	}
}

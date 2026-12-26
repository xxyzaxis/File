use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{BackdropPref, MenuMaterial, Settings};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
	pub background_image: Option<PathBuf>,
	pub background_opacity: Option<f32>,
	pub backdrop: Option<BackdropPref>,
	pub menu_material: Option<MenuMaterial>,
	pub accent_active_tab: Option<bool>,
	pub accent_address_bar: Option<bool>,
}

impl Appearance {
	pub fn apply(self, S: &mut Settings) -> Self {
		Self {
			background_image: std::mem::replace(&mut S.background_image, self.background_image),
			background_opacity: self.background_opacity.map(|V| std::mem::replace(&mut S.background_opacity, V)),
			backdrop: self.backdrop.map(|V| std::mem::replace(&mut S.backdrop, V)),
			menu_material: self.menu_material.map(|V| std::mem::replace(&mut S.menu_material, V)),
			accent_active_tab: self.accent_active_tab.map(|V| std::mem::replace(&mut S.accent_active_tab, V)),
			accent_address_bar: self.accent_address_bar.map(|V| std::mem::replace(&mut S.accent_address_bar, V)),
		}
	}
}

use crate::t;
use std::path::{Path, PathBuf};

use gpui::{App, Global};
use serde::{Deserialize, Serialize};

use crate::settings::{LookBackdrop, LookImageTheme};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LookSettings {
	pub look_system_wide: bool,
	pub look_ignore_quicklook: bool,
	pub look_tray_icon: bool,
	pub look_backdrop: LookBackdrop,
	pub look_backdrop_color: Option<u32>,
	pub look_topmost: bool,
	pub look_topmost_settled: bool,
	pub look_show_in_taskbar: bool,
	pub look_hold_to_close: bool,
	pub look_close_on_lost_focus: bool,
	pub look_show_reload: bool,
	pub look_auto_reload: bool,
	pub look_fit_each_file: bool,
	pub look_focus_on_open: bool,
	pub look_transition: bool,
	pub look_software_render: bool,
	pub look_ext_allow_mode: bool,
	pub look_ext_allowlist: String,
	pub look_ext_blocklist: String,
	pub look_image_theme: LookImageTheme,
	pub look_pdf_borderless: bool,
	pub look_svg_web: bool,
	pub look_loop: bool,
	pub look_muted: bool,
	pub look_volume: f32,
	pub look_text_line_numbers: bool,
	pub look_text_wrap: bool,
	pub look_text_detect_format: bool,
	pub look_text_font: String,
	pub look_text_font_size: f32,
}

impl Default for LookSettings {
	fn default() -> Self {
		Self {
			look_system_wide: false,
			look_ignore_quicklook: false,
			look_tray_icon: true,
			look_backdrop: LookBackdrop::Mica,
			look_backdrop_color: None,
			look_topmost: false,
			look_topmost_settled: true,
			look_show_in_taskbar: false,
			look_hold_to_close: true,
			look_close_on_lost_focus: false,
			look_show_reload: false,
			look_auto_reload: false,
			look_fit_each_file: false,
			look_focus_on_open: false,
			look_transition: true,
			look_software_render: false,
			look_ext_allow_mode: false,
			look_ext_allowlist: String::new(),
			look_ext_blocklist: ".insv".into(),
			look_image_theme: LookImageTheme::Dark,
			look_pdf_borderless: false,
			look_svg_web: true,
			look_loop: false,
			look_muted: false,
			look_volume: 1.0,
			look_text_line_numbers: true,
			look_text_wrap: true,
			look_text_detect_format: true,
			look_text_font: String::new(),
			look_text_font_size: 14.0,
		}
	}
}

impl Global for LookSettings {}

pub fn path() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("directlook.toml"))
}

impl LookSettings {
	pub fn stays_alone(&self) -> bool {
		self.look_system_wide
	}

	pub fn load() -> LookSettings {

		let Some(P) = path() else { return LookSettings::default() };
		let mut S = LookSettings::load_from(&P);
		if !S.look_topmost_settled {
			S.look_topmost = false;
			S.look_topmost_settled = true;
			if P.exists() {
				let _ = S.save_to(&P);
			}
		}
		S

	}

	pub fn load_from(P: &Path) -> LookSettings {
		match fw_core::read_config(P) {
			Ok(Text) => toml::from_str(&Text).unwrap_or_else(|E| {
				log::warn!("directlook.toml: {E}");
				LookSettings::default()
			}),
			Err(_) => LookSettings::default(),
		}
	}

	pub fn save(&self) {
		if let Some(P) = path() {
			let _ = self.save_to(&P);
		}
	}

	pub fn save_to(&self, P: &Path) -> std::io::Result<()> {

		static LOCK: parking_lot::Mutex<u64> = parking_lot::Mutex::new(0);
		let mut N = LOCK.lock();
		*N += 1;
		let Text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
		let Tmp = P.with_extension(format!("toml.{}.{}.tmp", std::process::id(), *N));
		let R = (|| {
			if let Some(Dir) = P.parent() {
				std::fs::create_dir_all(Dir)?;
			}
			std::fs::write(&Tmp, Text)?;
			std::fs::rename(&Tmp, P).inspect_err(|_| {
				let _ = std::fs::remove_file(&Tmp);
			})
		})();
		if let Err(E) = &R {
			log::warn!("directlook settings: cannot write {}: {E}", P.display());
		}
		R

	}
}

pub fn update(Cx: &mut App, F: impl FnOnce(&mut LookSettings)) {

	let mut S = LookSettings::load();
	F(&mut S);
	let Failed = path().and_then(|P| S.save_to(&P).err().map(|E| (P, E)));
	Cx.set_global(S);
	Cx.refresh_windows();
	if let Some((P, E)) = Failed {
		let Text = format!("{}\n\n{}: {E}", t!("DirectLook ayarları kaydedilemedi. Taşınabilir sürüm, yazılabilir bir klasörde olmalı (Program Files'ın dışında)."), P.display());
		if let Some(W) = Cx.active_window() {
			let _ = W.update(Cx, |_, Window, Cx| crate::prompt::notice(t!("DirectLook"), Text, Window, Cx));
		}
	}

}

pub fn get(Cx: &mut App) -> &LookSettings {

	if Cx.try_global::<LookSettings>().is_none() {
		Cx.set_global(LookSettings::load());
	}
	Cx.global::<LookSettings>()

}

#[cfg(test)]
mod tests {
	use super::LookSettings;

	#[test]
	fn defaults_follow_quicklook() {

		let S = LookSettings::default();
		assert!(!S.look_topmost && !S.look_system_wide && !S.look_fit_each_file && S.look_hold_to_close && S.look_transition && !S.look_focus_on_open);
		assert_eq!(S.look_ext_blocklist, ".insv");
		assert_eq!(S.look_volume, 1.0);
		assert!(!S.look_muted);

	}

	#[test]
	fn round_trip_and_unknown_or_missing_keys() {

		let Dir = std::env::temp_dir().join(format!("fw-lookcfg-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join("directlook.toml");
		let mut S = LookSettings::default();
		S.look_topmost = false;
		S.look_volume = 0.5;
		S.save_to(&P).unwrap();
		assert_eq!(LookSettings::load_from(&P), S);
		std::fs::write(&P, "look_topmost = false\nbilinmeyen = 3\n").unwrap();
		let L = LookSettings::load_from(&P);
		assert!(!L.look_topmost && L.look_transition);
		assert_eq!(LookSettings::load_from(&Dir.join("yok.toml")), LookSettings::default());
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

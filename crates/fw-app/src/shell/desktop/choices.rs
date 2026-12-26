use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::RwLock;
use fw_core::desktop::virtuals::{Choices, IconChoice, VirtualKind};

use crate::settings::Settings;

static SETTINGS: RwLock<Choices> = RwLock::new(Choices { kinds: [IconChoice::Follow; 5], show_icons: IconChoice::Follow });
static MENU_HIDDEN: AtomicBool = AtomicBool::new(false);
static HIDE_NAMES: RwLock<Vec<String>> = RwLock::new(Vec::new());

pub fn from_settings(S: &Settings) -> Choices {

	let mut C = Choices { show_icons: S.desktop_show_icons, ..Default::default() };
	C.set(VirtualKind::ThisPc, S.desktop_icon_this_pc);
	C.set(VirtualKind::UserFiles, S.desktop_icon_user_files);
	C.set(VirtualKind::Network, S.desktop_icon_network);
	C.set(VirtualKind::RecycleBin, S.desktop_icon_recycle_bin);
	C.set(VirtualKind::ControlPanel, S.desktop_icon_control_panel);
	C

}

pub fn get(S: &Settings, K: VirtualKind) -> IconChoice {
	from_settings(S).of(K)
}

pub fn set(S: &mut Settings, K: VirtualKind, C: IconChoice) {
	match K {
		VirtualKind::ThisPc => S.desktop_icon_this_pc = C,
		VirtualKind::UserFiles => S.desktop_icon_user_files = C,
		VirtualKind::Network => S.desktop_icon_network = C,
		VirtualKind::RecycleBin => S.desktop_icon_recycle_bin = C,
		VirtualKind::ControlPanel => S.desktop_icon_control_panel = C,
	}
}

pub fn effective(settings: Choices, MenuHidden: bool) -> Choices {
	if MenuHidden { Choices { show_icons: IconChoice::Hide, ..settings } } else { settings }
}

pub fn current() -> Choices {
	effective(*SETTINGS.read(), MENU_HIDDEN.load(Ordering::Relaxed))
}

pub fn source() -> Arc<dyn Fn() -> Choices + Send + Sync> {
	Arc::new(current)
}

pub fn update_from_settings(S: &Settings) -> bool {

	let (New, Names) = (from_settings(S), crate::settings::hide_names(S));
	let (mut Cur, mut CurNames) = (SETTINGS.write(), HIDE_NAMES.write());
	if *Cur == New && *CurNames == Names {
		return false;
	}
	(*Cur, *CurNames) = (New, Names);
	true

}

pub fn hide_names() -> Vec<String> {
	HIDE_NAMES.read().clone()
}

pub fn set_menu_hidden(Hidden: bool) -> bool {
	MENU_HIDDEN.swap(Hidden, Ordering::Relaxed) != Hidden
}

pub fn menu_hidden() -> bool {
	MENU_HIDDEN.load(Ordering::Relaxed)
}

pub fn hidden_by_settings() -> bool {
	SETTINGS.read().show_icons == IconChoice::Hide
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_defaults_follow_windows_everywhere() {

		let C = from_settings(&Settings::default());
		assert!(C.is_default(), "an untouched profile changes nothing about the desktop");

	}

	#[test]
	fn each_setting_reaches_its_own_kind() {

		for K in VirtualKind::ALL {
			let mut S = Settings::default();
			set(&mut S, K, IconChoice::Show);
			let C = from_settings(&S);
			for Other in VirtualKind::ALL {
				assert_eq!(C.of(Other), if Other == K { IconChoice::Show } else { IconChoice::Follow }, "{K:?} changed {Other:?}");
			}
			assert_eq!(get(&S, K), IconChoice::Show);
			assert_eq!(C.show_icons, IconChoice::Follow);
		}
		let S = Settings { desktop_show_icons: IconChoice::Hide, ..Default::default() };
		assert_eq!(from_settings(&S).show_icons, IconChoice::Hide);

	}

	#[test]
	fn the_menu_can_hide_the_icons_but_never_show_what_the_settings_hide() {

		let Hide = Choices { show_icons: IconChoice::Hide, ..Default::default() };
		let Show = Choices { show_icons: IconChoice::Show, ..Default::default() };
		let Follow = Choices::default();
		assert_eq!(effective(Follow, false), Follow);
		assert_eq!(effective(Show, false), Show);
		assert_eq!(effective(Follow, true).show_icons, IconChoice::Hide);
		assert_eq!(effective(Show, true).show_icons, IconChoice::Hide, "hidden from the menu stays hidden even when the setting says show");
		assert_eq!(effective(Hide, false).show_icons, IconChoice::Hide);
		let mut C = Choices::default();
		C.set(VirtualKind::ThisPc, IconChoice::Show);
		assert_eq!(effective(C, true).of(VirtualKind::ThisPc), IconChoice::Show);

	}

	#[test]
	fn the_settings_are_carried_over_once_and_a_second_identical_update_is_no_change() {

		let Before = *SETTINGS.read();
		let mut S = Settings::default();
		set(&mut S, VirtualKind::Network, IconChoice::Show);
		update_from_settings(&S);
		assert!(!update_from_settings(&S), "nothing changed the second time");
		assert_eq!(current().of(VirtualKind::Network), IconChoice::Show);
		(S.hide_names, S.hide_name_list) = (true, "ZZZZZ*; *".into());
		assert!(update_from_settings(&S), "a name to hide is a change");
		assert_eq!(hide_names(), ["zzzzz*"], "a pattern for every file is no pattern");
		S.hide_names = false;
		assert!(update_from_settings(&S) && hide_names().is_empty(), "the list is kept, but off");
		*SETTINGS.write() = Before;

	}
}

use gpui::*;

#[derive(Default)]
pub struct KeyCapture(pub Option<(String, std::time::Instant)>);
impl Global for KeyCapture {}

const MODIFIER_KEYS: [&str; 6] = ["control", "shift", "alt", "platform", "function", ""];

fn keys_of(K: &Keystroke) -> Option<String> {

	if MODIFIER_KEYS.contains(&K.key.as_str()) {
		return None;
	}
	let M = &K.modifiers;
	let mut s = String::new();
	if M.control {
		s.push_str("ctrl-");
	}
	if M.alt {
		s.push_str("alt-");
	}
	if M.shift {
		s.push_str("shift-");
	}
	if M.platform {
		s.push_str("win-");
	}
	s.push_str(&K.key);
	Some(s)

}

const CLEARED: &str = "none:";

pub(crate) fn cleared_key(Action: &str) -> String {
	format!("{CLEARED}{Action}")
}

pub(crate) fn is_cleared(Keys: &str) -> bool {
	Keys.starts_with(CLEARED)
}

pub fn pretty(Keys: &str) -> String {

	if is_cleared(Keys) {
		return "—".into();
	}
	if let Some(Mods) = Keys.strip_suffix("--") {
		let Head = pretty(Mods);
		return if Head.is_empty() { "-".into() } else { format!("{Head}+-") };
	}
	Keys.split('-')
		.map(|p| match p {
			"ctrl" => "Ctrl".to_string(),
			"alt" => "Alt".to_string(),
			"shift" => "Shift".to_string(),
			"win" => "Win".to_string(),
			K if K.chars().count() == 1 => K.to_uppercase(),
			K => {
				let mut c = K.chars();
				c.next().map(|F| F.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
			}
		})
		.collect::<Vec<_>>()
		.join("+")

}

pub fn init(Cx: &mut App) {

	Cx.set_global(KeyCapture::default());
	Cx.intercept_keystrokes(|Ev, Window, Cx| {
		let Some((Action, Started)) = Cx.global::<KeyCapture>().0.clone() else { return };
		let QuickSearch = Action == crate::quick_search::CAPTURE_ACTION;
		let UsbStop = Action == crate::usb_hotkey::CAPTURE_ACTION;
		if Started.elapsed() > std::time::Duration::from_secs(15) {
			cancel(Cx);
			return;
		}
		Cx.stop_propagation();
		if Ev.keystroke.key == "escape" && !Ev.keystroke.modifiers.modified() {
			cancel(Cx);
			Window.refresh();
			return;
		}
		let Own = Cx.global::<crate::settings::Settings>().keybindings.keys_of(&Action).is_some();
		if Ev.keystroke.key == "delete" && !Ev.keystroke.modifiers.modified() && del_comes_back(&Action, Own) {
			Cx.global_mut::<KeyCapture>().0 = None;
			reset(&Action, Cx);
			Window.refresh();
			return;
		}
		let none = has_no_keys(&Action, Cx.global::<crate::settings::Settings>().keybindings.keys_of(&Action));
		let Clear = !QuickSearch && !UsbStop && !none && matches!(Ev.keystroke.key.as_str(), "delete" | "backspace") && !Ev.keystroke.modifiers.modified();
		let Some(Keys) = (if Clear { Some(cleared_key(&Action)) } else { keys_of(&Ev.keystroke) }) else { return };
		Cx.global_mut::<KeyCapture>().0 = None;
		if QuickSearch {
			crate::settings::update(Cx, |s| s.quick_search_keys = Keys.clone());
			crate::quick_search::resync(Cx);
			Window.refresh();
			return;
		}
		if UsbStop {
			crate::settings::update(Cx, |s| s.usb_stop_hotkey_keys = Keys.clone());
			crate::usb_hotkey::resync(Cx);
			Window.refresh();
			return;
		}
		crate::settings::update(Cx, |s| {
			s.keybindings.record(&Keys, &Action);
		});
		crate::actions::rebind(Cx);
		Window.refresh();
	})
	.detach();

}

fn del_comes_back(Action: &str, Own: bool) -> bool {
	Own && crate::command_palette::shortcut_entries().iter().any(|(_, BuiltIn, A)| A == Action && *BuiltIn == "Del")
}

pub(crate) fn has_no_keys(Action: &str, Own: Option<&str>) -> bool {
	match Own {
		Some(Keys) => is_cleared(Keys),
		None => crate::command_palette::shortcut_entries().iter().any(|(_, BuiltIn, A)| A == Action && BuiltIn.is_empty()),
	}
}

pub fn clear(Action: &str, Cx: &mut App) {

	cancel(Cx);
	let Action = Action.to_string();
	crate::settings::update(Cx, |s| s.keybindings.record(&cleared_key(&Action), &Action));
	crate::actions::rebind(Cx);

}

pub fn start(Action: String, Cx: &mut App) {

	let QuickSearch = Action == crate::quick_search::CAPTURE_ACTION;
	let UsbStop = Action == crate::usb_hotkey::CAPTURE_ACTION;
	if !QuickSearch && capturing(Cx).as_deref() == Some(crate::quick_search::CAPTURE_ACTION) {
		crate::quick_search::resync(Cx);
	}
	if !UsbStop && capturing(Cx).as_deref() == Some(crate::usb_hotkey::CAPTURE_ACTION) {
		crate::usb_hotkey::resync(Cx);
	}
	let Started = std::time::Instant::now();
	if QuickSearch || UsbStop {
		if QuickSearch {
			crate::quick_search::release_for_capture();
		} else {
			crate::usb_hotkey::release_for_capture();
		}
		let Wanted = Action.clone();
		Cx.spawn(async move |Cx| {
			Cx.background_executor().timer(std::time::Duration::from_secs(16)).await;
			Cx.update(|Cx| {
				let Still = Cx.global::<KeyCapture>().0.as_ref().is_some_and(|(A, t)| *A == Wanted && *t == Started);
				if Still {
					Cx.global_mut::<KeyCapture>().0 = None;
					if QuickSearch {
						crate::quick_search::resync(Cx);
					} else {
						crate::usb_hotkey::resync(Cx);
					}
					Cx.refresh_windows();
				}
			});
		})
		.detach();
	}
	Cx.global_mut::<KeyCapture>().0 = Some((Action, Started));

}

pub fn cancel(Cx: &mut App) {

	let Some(Action) = capturing(Cx) else { return };
	Cx.global_mut::<KeyCapture>().0 = None;
	if Action == crate::quick_search::CAPTURE_ACTION {
		crate::quick_search::resync(Cx);
	}
	if Action == crate::usb_hotkey::CAPTURE_ACTION {
		crate::usb_hotkey::resync(Cx);
	}

}

pub fn capturing(Cx: &App) -> Option<String> {
	Cx.try_global::<KeyCapture>().and_then(|c| c.0.as_ref().map(|(A, _)| A.clone()))
}

pub fn custom_keys(Action: &str, Cx: &App) -> Option<String> {
	Cx.global::<crate::settings::Settings>()
		.keybindings
		.keys_of(Action)
		.map(str::to_string)
}

const MENU_KEYS: &[(&str, &str)] = &[
	("Enter", "OpenSelected"),
	("Ctrl+V", "PasteItems"),
	("Ctrl+Shift+C", "CopyPath"),
	("Ctrl+Alt+D", "DuplicateItems"),
	("Shift+Del", "DeletePermanently"),
	("Ctrl+Shift+S", "AddToShelf"),
	("F2", "RenameItem"),
	("Shift+F5", "CopyToOtherPane"),
	("Ctrl+Shift+`", "OpenTerminal"),
	("Alt+Enter", "Properties"),
	("Shift+Enter", "OpenSelectedInNewTab"),
	("Ctrl+R", "Refresh"),
	("Ctrl+Z", "Undo"),
	("Ctrl+Y", "Redo"),
	("Ctrl+H", "ToggleHidden"),
	("Ctrl+A", "SelectAll"),
	("Ctrl+,", "GoSettings"),
	("Ctrl+Shift+1", "ViewDetails"),
	("Ctrl+Shift+2", "ViewGrid"),
	("Ctrl+Shift+3", "ViewColumns"),
	("Ctrl+Shift+4", "ViewCards"),
	("Ctrl+Shift+5", "ViewList"),
	("Ctrl+Shift+6", "ViewPhotos"),
];

const UNLISTED_KEYS: &[(&str, &str, &str)] = &[
	("Komut paleti", "F1", "ToggleCommandPalette"),
	("Komut paleti", "Ctrl+Shift+P", "ToggleCommandPalette"),
	("Aç", "Enter", "OpenSelected"),
	("DirectLook'ta aç", "Ctrl+Enter", "OpenInDirectLook"),
	("Yinele", "Ctrl+Y", "Redo"),
	("Tırnak içinde kopyala", "Ctrl+Alt+C", "CopyPathQuoted"),
	("Sonraki alana geç", "Tab", "FocusNextPane"),
	("Önceki alana geç", "Shift+Tab", "FocusPrevPane"),
	("Numaralı sekmeye geç", "Ctrl+1", "SelectTab1"),
	("Numaralı sekmeye geç", "Ctrl+2", "SelectTab2"),
	("Numaralı sekmeye geç", "Ctrl+3", "SelectTab3"),
	("Numaralı sekmeye geç", "Ctrl+4", "SelectTab4"),
	("Numaralı sekmeye geç", "Ctrl+5", "SelectTab5"),
	("Numaralı sekmeye geç", "Ctrl+6", "SelectTab6"),
	("Numaralı sekmeye geç", "Ctrl+7", "SelectTab7"),
	("Numaralı sekmeye geç", "Ctrl+8", "SelectTab8"),
	("Numaralı sekmeye geç", "Ctrl+9", "SelectTab9"),
	("Listede gezinme", "↓", "SelectNext"),
	("Listede gezinme", "↑", "SelectPrev"),
	("Listede gezinme", "←", "SelectLeft"),
	("Listede gezinme", "→", "SelectRight"),
	("Listede gezinme", "Home", "SelectFirst"),
	("Listede gezinme", "End", "SelectLast"),
	("Listede gezinme", "PageUp", "PageUp"),
	("Listede gezinme", "PageDown", "PageDown"),
	("Seçimi genişletme", "Shift+↓", "ExtendNext"),
	("Seçimi genişletme", "Shift+↑", "ExtendPrev"),
	("Seçimi genişletme", "Shift+←", "ExtendLeft"),
	("Seçimi genişletme", "Shift+→", "ExtendRight"),
	("Seçimi genişletme", "Shift+Home", "ExtendFirst"),
	("Seçimi genişletme", "Shift+End", "ExtendLast"),
	("Seçimi genişletme", "Shift+PageUp", "ExtendPageUp"),
	("Seçimi genişletme", "Shift+PageDown", "ExtendPageDown"),
];

pub fn menu_keys(BuiltIn: &'static str, Cx: &App) -> SharedString {
	MENU_KEYS
		.iter()
		.find(|(K, _)| *K == BuiltIn)
		.and_then(|(_, Action)| custom_keys(Action, Cx))
		.map(|Keys| pretty(&Keys).into())
		.unwrap_or_else(|| BuiltIn.into())
}

pub fn canon(Shown: &str) -> String {
	Shown
		.to_lowercase()
		.split('+')
		.map(|K| match K.trim() {
			"←" => "left",
			"→" => "right",
			"↑" => "up",
			"↓" => "down",
			"del" => "delete",
			K => K,
		})
		.collect::<Vec<_>>()
		.join("+")
}

pub fn conflicts(Entries: &[(&'static str, &'static str, String)], Custom: &dyn Fn(&str) -> Option<String>) -> std::collections::HashMap<String, &'static str> {

	let mut All = Entries.to_vec();
	let Unlisted = UNLISTED_KEYS.iter().filter(|(_, _, A)| !Custom(A).is_some_and(|K| is_cleared(&K)));
	All.extend(Unlisted.map(|&(Label, Keys, Action)| (crate::i18n::t(Label), Keys, Action.to_string())));
	conflicts_on(&All, Custom, &|Digit| fw_win::keys::shifted_char(0x30 + Digit as u16))

}

fn typed_form(Canon: &str, Shifted: &dyn Fn(u8) -> Option<String>) -> String {

	let Parts: Vec<&str> = Canon.split('+').collect();
	let (Some(Last), true) = (Parts.last(), Parts.contains(&"shift")) else { return Canon.to_string() };
	let Some(Digit) = (Last.len() == 1).then(|| Last.as_bytes()[0]).filter(u8::is_ascii_digit) else { return Canon.to_string() };
	match Shifted(Digit - b'0') {
		Some(Ch) if !Ch.chars().any(|c| c.is_alphanumeric()) && !matches!(Ch.as_str(), "+" | "-" | "=") => {
			let Mods: Vec<&str> = Parts[..Parts.len() - 1].iter().copied().filter(|p| *p != "shift").collect();
			if Mods.is_empty() { Ch } else { format!("{}+{Ch}", Mods.join("+")) }
		}
		_ => Canon.to_string(),
	}

}

pub fn typed_names(Shown: &str) -> String {
	typed_names_on(Shown, &|Digit| fw_win::keys::shifted_char(0x30 + Digit as u16))
}

fn typed_names_on(Shown: &str, Shifted: &dyn Fn(u8) -> Option<String>) -> String {

	let Keys = canon(Shown);
	let (Mods, Last) = Keys.rsplit_once('+').map_or(("", Keys.as_str()), |(Mods, Last)| (Mods, Last));
	if Last.chars().count() != 1 || Last.chars().any(char::is_alphanumeric) {
		return Keys;
	}
	let Mods = if Mods.is_empty() { String::new() } else { format!("{Mods}+") };
	match (0..=9).map(|D| format!("{Mods}shift+{D}")).find(|Pressed| typed_form(Pressed, Shifted) == Keys) {
		Some(Pressed) => format!("{Keys} {Pressed}"),
		None => Keys,
	}

}

fn conflicts_on(Entries: &[(&'static str, &'static str, String)], Custom: &dyn Fn(&str) -> Option<String>, Shifted: &dyn Fn(u8) -> Option<String>) -> std::collections::HashMap<String, &'static str> {

	let Keys: Vec<Option<String>> = Entries
		.iter()
		.map(|(_, BuiltIn, Action)| match Custom(Action) {
			Some(K) if is_cleared(&K) => None,
			Some(K) => Some(typed_form(&canon(&pretty(&K)), Shifted)),
			None if BuiltIn.is_empty() => None,
			None => Some(typed_form(&canon(BuiltIn), Shifted)),
		})
		.collect();
	let mut Out = std::collections::HashMap::new();
	for (I, K) in Keys.iter().enumerate() {
		let Some(K) = K else { continue };
		if let Some(J) = (0..Keys.len()).find(|&J| Entries[J].2 != Entries[I].2 && Keys[J].as_ref() == Some(K) && (Custom(&Entries[I].2).is_some() || Custom(&Entries[J].2).is_some())) {
			Out.insert(Entries[I].2.clone(), Entries[J].0);
		}
	}
	Out

}

pub fn reset(Action: &str, Cx: &mut App) {

	let Action = Action.to_string();
	crate::settings::update(Cx, |s| s.keybindings.remove(&Action));
	crate::actions::rebind(Cx);

}

#[cfg(test)]
mod tests {
	use super::pretty;

	#[test]
	fn a_cleared_shortcut_shows_as_a_dash_and_binds_nothing() {

		let Keys = super::cleared_key("EditFiles");
		assert_eq!(pretty(&Keys), "—");
		assert!(super::is_cleared(&Keys));
		assert!(!super::is_cleared("f4"));

	}

	#[test]
	fn the_commands_whose_keys_menus_show_are_commands_settings_lists() {

		let Entries = crate::command_palette::shortcut_entries();
		for (_, Action) in super::MENU_KEYS {
			assert!(Entries.iter().any(|(_, _, a)| a == Action) || ["OpenSelected", "Redo"].contains(Action), "{Action}");
		}

	}

	#[test]
	fn a_custom_shortcut_on_another_commands_keys_is_reported() {

		let Entries = [("Yeni sekme", "Ctrl+T", "NewTab".to_string()), ("Geri", "Alt+←", "GoBack".to_string()), ("Rafı göster/gizle", "", "ToggleShelf".to_string())];
		let none = |_: &str| None;
		assert!(super::conflicts(&Entries, &none).is_empty());
		let Shelf = |A: &str| (A == "ToggleShelf").then(|| "ctrl-t".to_string());
		let c = super::conflicts(&Entries, &Shelf);
		assert_eq!(c.get("ToggleShelf"), Some(&"Yeni sekme"));
		assert_eq!(c.get("NewTab"), Some(&"Rafı göster/gizle"));
		assert_eq!(c.len(), 2);
		let Back = |A: &str| (A == "ToggleShelf").then(|| "alt-left".to_string());
		assert_eq!(super::conflicts(&Entries, &Back).get("GoBack"), Some(&"Rafı göster/gizle"));
		let Moved = |A: &str| match A {
			"NewTab" => Some("ctrl-alt-n".to_string()),
			"ToggleShelf" => Some("ctrl-t".to_string()),
			_ => None,
		};
		assert!(super::conflicts(&Entries, &Moved).is_empty());

	}

	#[test]
	fn commands_without_a_shortcut_do_not_clash() {

		let Entries = [("Yeni sekme", "Ctrl+T", "NewTab".to_string()), ("Yeni pencere", "Ctrl+N", "NewWindow".to_string())];
		let Cleared = |A: &str| Some(super::cleared_key(A));
		assert!(super::conflicts(&Entries, &Cleared).is_empty());

	}

	#[test]
	fn del_can_be_given_back_to_the_command_that_has_it() {

		assert!(super::del_comes_back("DeleteItems", true));
		assert!(!super::del_comes_back("DeleteItems", false), "unchanged: Delete takes it away");
		assert!(!super::del_comes_back("NewTab", true));

	}

	#[test]
	fn a_command_has_no_keys_when_cleared_or_without_a_built_in_shortcut() {

		assert!(super::has_no_keys("NewTab", Some(&super::cleared_key("NewTab"))));
		assert!(!super::has_no_keys("NewTab", None), "its built-in Ctrl+T");
		assert!(!super::has_no_keys("NewTab", Some("f9")));
		let Bare = crate::command_palette::shortcut_entries().into_iter().find(|(_, BuiltIn, _)| BuiltIn.is_empty());
		if let Some((_, _, Action)) = Bare {
			assert!(super::has_no_keys(&Action, None), "{Action}");
		}

	}

	#[test]
	fn a_recorded_shift_digit_is_the_same_keys_as_the_built_in_shortcut_written_with_shift() {

		let Us = |D: u8| [")", "!", "@", "#", "$", "%", "^", "&", "*", "("].get(D as usize).map(|s| s.to_string());
		assert_eq!(super::typed_form("ctrl+shift+2", &Us), "ctrl+@");
		assert_eq!(super::typed_form("ctrl+@", &Us), "ctrl+@");
		assert_eq!(super::typed_form("ctrl+2", &Us), "ctrl+2", "no Shift: the digit itself");
		assert_eq!(super::typed_form("ctrl+shift+k", &Us), "ctrl+shift+k");
		let Tr = |D: u8| (D == 4).then(|| "+".to_string());
		assert_eq!(super::typed_form("ctrl+shift+4", &Tr), "ctrl+shift+4");
		let Entries = [("Kart görünümü", "Ctrl+Shift+2", "ViewGrid".to_string()), ("Oturumu kaydet", "", "SaveSession".to_string())];
		let Recorded = |A: &str| (A == "SaveSession").then(|| "ctrl-@".to_string());
		let c = super::conflicts_on(&Entries, &Recorded, &Us);
		assert_eq!(c.get("SaveSession"), Some(&"Kart görünümü"));
		assert_eq!(c.get("ViewGrid"), Some(&"Oturumu kaydet"));

	}

	#[test]
	fn two_commands_recorded_on_the_same_keys_are_both_reported() {

		let Entries = crate::command_palette::shortcut_entries();
		let mut Bindings = crate::settings::keybindings::Keybindings::default();
		Bindings.record("f8", "CloseOtherTabs");
		Bindings.record("f8", "CloseAllTabs");
		let Custom = |A: &str| Bindings.keys_of(A).map(str::to_string);
		let c = super::conflicts(&Entries, &Custom);
		assert!(c.contains_key("CloseOtherTabs") && c.contains_key("CloseAllTabs"), "{c:?}");

	}

	#[test]
	fn a_recorded_shift_digit_is_found_by_the_keys_pressed() {

		let Us = |D: u8| [")", "!", "@", "#", "$", "%", "^", "&", "*", "("].get(D as usize).map(|s| s.to_string());
		assert_eq!(super::typed_names_on("Ctrl+@", &Us), "ctrl+@ ctrl+shift+2");
		assert_eq!(super::typed_names_on("Ctrl+Alt+@", &Us), "ctrl+alt+@ ctrl+alt+shift+2");
		for Keys in ["Ctrl+2", "Ctrl+Shift+K", "Ctrl+,", "Ctrl+-", "Alt+←", "—", ""] {
			assert_eq!(super::typed_names_on(Keys, &Us), super::canon(Keys));
		}

	}

	#[test]
	fn a_custom_shortcut_on_an_unlisted_commands_keys_is_reported() {

		let Entries = crate::command_palette::shortcut_entries();
		assert!(super::conflicts(&Entries, &|_: &str| None).is_empty());
		let F1 = |A: &str| (A == "NewTab").then(|| "f1".to_string());
		let Palette = crate::i18n::t("Komut paleti");
		assert_eq!(super::conflicts(&Entries, &F1).get("NewTab"), Some(&Palette));
		let Moved = |A: &str| match A {
			"NewTab" => Some("f1".to_string()),
			"ToggleCommandPalette" => Some("ctrl-alt-k".to_string()),
			_ => None,
		};
		assert!(super::conflicts(&Entries, &Moved).is_empty());
		let Gone = |A: &str| match A {
			"NewTab" => Some("f1".to_string()),
			"ToggleCommandPalette" => Some(super::cleared_key(A)),
			_ => None,
		};
		assert!(super::conflicts(&Entries, &Gone).is_empty());

	}

	#[test]
	fn the_unlisted_commands_have_those_built_in_keys_and_are_not_listed() {

		let Actions = include_str!("actions.rs");
		let Listed = crate::command_palette::shortcut_entries();
		for (_, Keys, Action) in super::UNLISTED_KEYS {
			let Bound = format!("KeyBinding::new(\"{}\", {Action},", super::canon(Keys).replace('+', "-"));
			assert!(Actions.contains(&Bound), "{Bound}");
			assert!(Listed.iter().all(|(_, _, a)| a != Action), "{Action} is on Settings' list");
		}

	}

	#[test]
	fn pretty_keys() {

		assert_eq!(pretty("ctrl-shift-k"), "Ctrl+Shift+K");
		assert_eq!(pretty("alt-f4"), "Alt+F4");
		assert_eq!(pretty("ctrl-pageup"), "Ctrl+Pageup");
		assert_eq!(pretty("ctrl--"), "Ctrl+-");

	}
}

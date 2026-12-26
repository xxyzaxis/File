use crate::{input, keys, root, selection};
use gpui::{App, KeyBinding};

#[derive(Clone, Copy)]
pub enum Interface {
	Workspace,
	Viewer,
}

pub fn init(Cx: &mut App, interface: Interface) {

	Cx.bind_keys(bindings(interface));
	if let Interface::Workspace = interface {
		root::observe_tab(Cx);
	}

}

fn bindings(interface: Interface) -> impl Iterator<Item = KeyBinding> {

	let Window = matches!(interface, Interface::Workspace).then(|| {
		root::bindings().into_iter().chain(keys::bindings()).chain(selection::bindings())
	});
	Window.into_iter().flatten().chain(input::bindings())

}

#[cfg(test)]
mod tests {
	use super::{Interface, bindings};
	use gpui::{KeyContext, Keymap, Keystroke, OperatingSystem};

	fn action(Map: &Keymap, Key: &str, Contexts: &[&str]) -> Option<&'static str> {

		let Key = Keystroke::parse_with_os(Key, OperatingSystem::Windows).unwrap();
		let Stack: Vec<_> = Contexts.iter().map(|S| KeyContext::parse(S).unwrap()).collect();
		Map.bindings_for_input(&[Key], &Stack).0.first().map(|B| B.action().name())

	}

	#[test]
	fn the_nearest_control_handles_navigation_and_copy() {

		let Map = Keymap::new(bindings(Interface::Workspace).collect());
		assert_eq!(action(&Map, "tab", &["FwRoot"]), Some("fw_root::NextStop"));
		assert_eq!(action(&Map, "shift-tab", &["FwRoot", "FwDialog"]), Some("fw_field::PreviousField"));
		assert_eq!(action(&Map, "ctrl-c", &["FwRoot", "FwSelection"]), Some("fw_selection::CopyText"));
		assert_eq!(action(&Map, "ctrl-c", &["FwRoot", "FwSelection", "Input FwField"]), Some("fw_field::Edit"));

	}

	#[test]
	fn the_viewer_keeps_its_own_document_keys() {

		let Map = Keymap::new(bindings(Interface::Viewer).collect());
		assert_eq!(action(&Map, "ctrl-a", &["FwSelection"]), None);
		assert_eq!(action(&Map, "tab", &["FwRoot"]), None);
		assert_eq!(action(&Map, "ctrl-a", &["Input FwField"]), Some("fw_field::Edit"));
		assert_eq!(action(&Map, "tab", &["Input FwField"]), Some("fw_field::NextField"));

	}
}

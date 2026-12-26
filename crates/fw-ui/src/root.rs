use gpui::{
	AnyView, AnyWindowHandle, App, AppContext, Context, Div, Entity, InteractiveElement, IntoElement,
	KeyBinding, KeyContext, Keystroke, ParentElement, Render, Styled, Window, WindowOptions, div,
};
use crate::Theme;

#[cfg(any(target_os = "linux", test))]
mod frame;

gpui::actions!(fw_root, [NextStop, PreviousStop]);

pub(crate) fn bindings() -> [KeyBinding; 2] {
	[
		KeyBinding::new("tab", NextStop, Some("FwRoot")),
		KeyBinding::new("shift-tab", PreviousStop, Some("FwRoot")),
	]
}

pub(crate) fn observe_tab(Cx: &mut App) {
	Cx.observe_keystrokes(|Event, window, Cx| {
		if Event.action.is_some() || !is_tab(&Event.keystroke) || window.focused(Cx).is_some()
			|| window.root::<Root>().flatten().is_none() {
			return;
		}
		if Event.keystroke.modifiers.shift { window.focus_prev(Cx); } else { window.focus_next(Cx); }
	}).detach();
}

fn is_tab(Key: &Keystroke) -> bool {

	let M = Key.modifiers;
	Key.key == "tab" && !M.control && !M.alt && !M.platform && !M.function

}

struct Root(AnyView);

pub fn open<V: Render>(
	Options: WindowOptions,
	Cx: &mut App,
	Build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> gpui::Result<(AnyWindowHandle, Entity<V>)> {

	let mut Content = None;
	let Handle = Cx.open_window_sync(Options, |window, Cx| {
		let View = Build(window, Cx);
		Content = Some(View.clone());
		Cx.new(|_| Root(View.into()))
	})?;
	Ok((Handle.into(), Content.expect("a successfully opened window has content")))

}

fn surface(theme: &Theme) -> Div {

	let mut Keys = KeyContext::default();
	Keys.add("FwRoot");
	div().key_context(Keys)
		.on_action(|_: &NextStop, window, Cx| window.focus_next(Cx))
		.on_action(|_: &PreviousStop, window, Cx| window.focus_prev(Cx))
		.font_family(theme.font_family.clone()).text_color(theme.text)

}

impl Render for Root {
	fn render(&mut self, _window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let theme = Cx.global::<Theme>();
		let surface = surface(theme).child(self.0.clone());
		#[cfg(any(target_os = "linux", test))]
		if let gpui::Decorations::Client { tiling: Tiling } = _window.window_decorations() {
			return frame::client(surface, Tiling, theme.card.blend(theme.border), _window);
		}
		surface.relative().size_full()

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_window_keeps_its_material_text_size_and_direction() {

		let theme = Theme {
			dark: true, material: crate::look::Material::Mica, card: gpui::black(),
			text: gpui::white(), text_secondary: gpui::white(), border: gpui::black(),
			accent: gpui::blue(), font_family: "Inal Sans".into(), animations: || false,
		};
		let mut root = surface(&theme);
		assert!(root.style().background.is_none());
		let Text = root.text_style();
		assert_eq!(Text.font_family.as_ref(), Some(&theme.font_family));
		assert_eq!(Text.color, Some(theme.text));
		assert!(Text.font_size.is_none() && Text.text_align.is_none());

	}

	#[test]
	fn unfocused_navigation_leaves_tab_shortcuts_and_typing_alone() {

		for Key in ["tab", "shift-tab"] {
			assert!(is_tab(&Keystroke::parse(Key).unwrap()));
		}
		for Key in ["ctrl-tab", "ctrl-shift-tab", "alt-tab", "cmd-tab", "fn-tab", "a", "enter"] {
			assert!(!is_tab(&Keystroke::parse(Key).unwrap()));
		}

	}
}

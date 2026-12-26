use std::path::Path;
use std::time::Duration;

use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_ui::FluentBuilder as _;

use super::look::Palette;
use crate::theme::Palette as ThemePalette;

pub struct Look {
	pub pal: Palette,
	pub dark: bool,
	pub accent: Hsla,
	pub on_accent: Hsla,
}

impl Look {
	pub fn of(Pal: Palette) -> Look {

		let Dark = Pal.mix < 0.5;
		let Theme = if super::look::follows_app_theme() {
			super::look::app_theme(Dark)
		} else if Dark {
			ThemePalette::dark()
		} else {
			ThemePalette::light()
		};
		Look { pal: Pal, dark: Dark, accent: Theme.accent, on_accent: Theme.accent_text }

	}
}

pub fn round_button(Id: impl Into<ElementId>, icon: L, Size: f32, Look: &Look, Focus: Option<&FocusHandle>, Tip: Option<&'static str>, Enabled: bool) -> Stateful<Div> {

	let (Hover, Pressed) = (Look.pal.hover_fill().hsla(), Look.pal.pressed_fill().hsla());
	let Ring = Look.accent;
	let Glyph = if Enabled { Look.pal.text().hsla() } else { Look.pal.text_secondary().hsla().opacity(0.4) };
	div()
		.id(Id)
		.size(px(Size))
		.flex_shrink_0()
		.flex()
		.items_center()
		.justify_center()
		.rounded_full()
		.border_2()
		.border_color(transparent_black())
		.when(Enabled, |D| {
			D.cursor_pointer()
				.hover(move |S| S.bg(Hover))
				.active(move |S| S.bg(Pressed))
				.when_some(Focus, |D, F| D.track_focus(F).focus_visible(move |S| S.border_color(Ring)))
				.when_some(Tip, |D, Tip| D.tooltip(move |_, Cx| fw_ui::tooltip::label(Tip, Cx)))
		})
		.child(Icon::new(icon).size(px(Size * 0.5)).text_color(Glyph))

}

pub fn open_uri(Uri: &'static str) {

	fw_win::look::win::allow_any_foreground();
	std::thread::spawn(move || {
		open_now(&format!("dock panel: cannot open {Uri}"), move || fw_win::shell::open(Path::new(Uri)));
	});

}

pub fn open_now<R: Send + 'static>(Failed: &str, F: impl FnOnce() -> anyhow::Result<R> + Send + 'static) {

	const LIMIT: Duration = Duration::from_secs(15);
	match fw_win::sta::call_first(LIMIT, F) {
		Some(Ok(_)) => {}
		Some(Err(E)) => log::warn!("{Failed}: {E:#}"),
		None => log::warn!("{Failed}: the shell did not answer in {LIMIT:?}"),
	}

}

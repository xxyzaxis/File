use gpui::{AnyElement, App, Div, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels,
	RenderOnce, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, TitlebarOptions,
	Window, WindowButton, WindowButtonLayout, WindowControlArea, WindowControls, WindowDecorations,
	WindowOptions, point, rgb, transparent_black};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use gpui::MouseButton;

use crate::{Icon, IconName, h_flex, tokens::{BORDER, caption, space, window as colors}};

pub fn window_options() -> WindowOptions {
	WindowOptions {
		titlebar: Some(TitlebarOptions {
			appears_transparent: true,
			traffic_light_position: Some(point(caption::LIGHT_OFFSET, caption::LIGHT_OFFSET)),
			title: None,
		}),
		app_owns_titlebar_drag: true,
		window_decorations: Some(WindowDecorations::Client),
		..Default::default()
	}
}

#[derive(Clone, Copy)]
pub struct Labels {
	pub minimize: &'static str,
	pub maximize: &'static str,
	pub restore: &'static str,
	pub close: &'static str,
}

#[derive(Clone, Copy)]
pub enum Surface {
	Window { background: Hsla, text: Hsla, hover: Hsla, pressed: Hsla },
	Overlay,
}

#[derive(IntoElement)]
pub struct TitleBar {
	pub surface: Surface,
	pub labels: Labels,
	pub height: Pixels,
	pub content: AnyElement,
}

const STANDARD: WindowButtonLayout = WindowButtonLayout {
	left: [None; gpui::MAX_BUTTONS_PER_SIDE],
	right: [Some(WindowButton::Minimize), Some(WindowButton::Maximize), Some(WindowButton::Close)],
};

fn layout(window: &Window, Cx: &App) -> Option<WindowButtonLayout> {
	if cfg!(target_os = "macos") {
		None
	} else if cfg!(target_os = "linux") {
		matches!(window.window_decorations(), gpui::Decorations::Client { .. })
			.then(|| Cx.button_layout().unwrap_or(STANDARD))
	} else {
		Some(STANDARD)
	}
}

fn visible(Group: [Option<WindowButton>; gpui::MAX_BUTTONS_PER_SIDE], Controls: WindowControls)
	-> impl Iterator<Item = WindowButton>
{
	Group.into_iter().flatten().filter(move |Button| match Button {
		WindowButton::Minimize => Controls.minimize,
		WindowButton::Maximize => Controls.maximize,
		WindowButton::Close => true,
	})
}

impl Labels {
	fn control(self, Button: WindowButton, Maximized: bool) -> (WindowControlArea, IconName, &'static str) {

		use WindowButton::*;
		match Button {
			Minimize => (WindowControlArea::Min, IconName::WindowMinimize, self.minimize),
			Maximize if Maximized => (WindowControlArea::Max, IconName::WindowRestore, self.restore),
			Maximize => (WindowControlArea::Max, IconName::WindowMaximize, self.maximize),
			Close => (WindowControlArea::Close, IconName::WindowClose, self.close),
		}

	}
}

impl Surface {
	fn drag_inset(self, Start: Pixels, Fullscreen: bool, Rem: Pixels) -> Pixels {
		if Fullscreen && matches!(self, Self::Window { .. }) { Start + space::MD.to_pixels(Rem) } else { Start }
	}

	fn button(self, Button: WindowButton, Labels: Labels, Maximized: bool, Side: Pixels) -> Stateful<Div> {

		let (Area, icon, Name) = Labels.control(Button, Maximized);
		let Control = h_flex().id(Button.id()).role(Role::Button)
			.aria_label(SharedString::new_static(Name))
			.w(caption::BUTTON).h_full().flex_shrink_0().justify_center()
			.window_control_area(Area);
		let icon = Icon::new(icon).size(Side);
		let Control = if Button == WindowButton::Close {
			use std::sync::LazyLock;
			static CLOSE: LazyLock<(Hsla, Hsla)> = LazyLock::new(|| {
				(rgb(colors::CLOSE_HOVER).into(), rgb(colors::CLOSE_PRESSED).into())
			});
			let (Hover, Pressed) = *CLOSE;
			Control.hover(|S| S.bg(Hover).text_color(colors::CLOSE_ICON))
				.active(|S| S.bg(Pressed).text_color(colors::CLOSE_ICON))
				.child(icon)
		} else {
			let (Hover, Pressed, Ink) = match self {
				Self::Window { text: Text, hover: Hover, pressed: Pressed, .. } => (Hover, Pressed, Text),
				Self::Overlay => (caption::OVERLAY_HOVER, caption::OVERLAY_PRESSED, gpui::white()),
			};
			Control.hover(|S| S.bg(Hover)).active(|S| S.bg(Pressed)).child(icon.text_color(Ink))
		};
		#[cfg(target_os = "linux")]
		let Control = Control
			.on_mouse_down(MouseButton::Left, |_, window, Cx| {
				window.prevent_default();
				Cx.stop_propagation();
			})
			.on_click(move |_, window, Cx| {
				Cx.stop_propagation();
				match Button {
					WindowButton::Minimize => window.minimize_window(),
					WindowButton::Maximize => window.zoom_window(),
					WindowButton::Close => window.remove_window(),
				}
			});
		Control

	}
}

impl RenderOnce for TitleBar {
	fn render(self, window: &mut Window, Cx: &mut App) -> impl IntoElement {

		let Rem = window.rem_size();
		let (Background, Text, Side) = match self.surface {
			Surface::Window { background: Background, text: Text, .. } => (Background, Text, caption::ICON.to_pixels(Rem)),
			Surface::Overlay => (caption::OVERLAY, gpui::white(), caption::OVERLAY_ICON),
		};
		let layout = layout(window, Cx);
		let mut Controls = window.window_controls();
		Controls.minimize &= window.is_minimizable();
		Controls.maximize &= window.is_resizable();
		let Maximized = window.is_maximized();
		let Buttons = |Group| {
			visible(Group, Controls).map(move |B| self.surface.button(B, self.labels, Maximized, Side))
		};
		let mut Bar = h_flex().id("title-bar").w_full().flex_shrink_0().h(self.height)
			.bg(Background).text_color(Text);
		if matches!(self.surface, Surface::Window { .. }) {
			Bar = Bar.border_b(BORDER).border_color(transparent_black());
		}
		let mut Start = caption::START;
		if cfg!(target_os = "macos") {
			Bar = if window.is_layout_rtl() { Bar.pr(caption::TRAFFIC_LIGHTS) } else { Bar.pl(caption::TRAFFIC_LIGHTS) };
			Start = Pixels::ZERO;
		} else if cfg!(target_os = "linux") {
			Bar = Bar.pl(Start);
			Start = Pixels::ZERO;
		}
		let Drag = h_flex().id("bar").h_full().flex_1().min_w_0()
			.pl(self.surface.drag_inset(Start, window.is_fullscreen(), Rem))
			.window_control_area(WindowControlArea::Drag);
		if let Some(layout) = layout {
			Bar = Bar.children(Buttons(layout.left));
		}
		#[cfg(target_os = "linux")]
		let Drag = if layout.is_some() && Controls.window_menu {
			Drag.on_mouse_down(MouseButton::Right, |Event, window, _| window.show_window_menu(Event.position))
		} else {
			Drag
		};
		#[cfg(any(target_os = "linux", target_os = "macos"))]
		let mut Bar = movable(Bar, window, Cx);
		Bar = Bar.child(Drag.child(self.content));
		if let Some(layout) = layout {
			Bar = Bar.children(Buttons(layout.right));
		}
		Bar

	}
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn movable(Drag: Stateful<Div>, window: &mut Window, Cx: &mut App) -> Stateful<Div> {

	struct Press {
		armed: bool,
		#[cfg(target_os = "linux")]
		_layout: gpui::Subscription,
	}
	let Press = window.use_state(Cx, |_window, _| Press {
		armed: false,
		#[cfg(target_os = "linux")]
		_layout: _window.observe_button_layout_changed(|window, _| window.refresh()),
	});
	Drag.on_mouse_down_out(window.listener_for(&Press, |Press, _, _, _| Press.armed = false))
		.on_mouse_down(MouseButton::Left, window.listener_for(&Press, |Press, _, window, _| {
			Press.armed = !window.default_prevented();
		}))
		.on_mouse_up(MouseButton::Left, window.listener_for(&Press, |Press, _, _, _| Press.armed = false))
		.on_mouse_move(window.listener_for(&Press, |Press, Event: &gpui::MouseMoveEvent, window, Cx| {
			if std::mem::take(&mut Press.armed) && Event.pressed_button == Some(MouseButton::Left) {
				Cx.stop_active_drag(window);
				window.start_window_move();
			}
		}))
		.on_click(|Event, window, _| {
			if Event.click_count() == 2 {
				#[cfg(target_os = "linux")]
				window.zoom_window();
				#[cfg(target_os = "macos")]
				window.titlebar_double_click();
			}
		})

}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::{WindowButton::*, px};

	#[test]
	fn the_platform_still_owns_the_frame() {

		let Options = window_options();
		assert!(Options.app_owns_titlebar_drag);
		assert_eq!(Options.window_decorations, Some(WindowDecorations::Client));
		let Title = Options.titlebar.unwrap();
		assert!(Title.appears_transparent);
		assert_eq!(Title.traffic_light_position, Some(point(px(9.), px(9.))));

	}

	#[test]
	fn unsupported_buttons_leave_no_holes_or_change_of_order() {

		let mut Controls = WindowControls::default();
		assert!(visible(STANDARD.left, Controls).next().is_none());
		assert!(visible(STANDARD.right, Controls).eq([Minimize, Maximize, Close]));
		Controls.maximize = false;
		assert!(visible([Some(Close), Some(Maximize), Some(Minimize)], Controls).eq([Close, Minimize]));
		Controls.minimize = false;
		assert!(visible(STANDARD.right, Controls).eq([Close]));

	}

	#[test]
	fn restore_changes_the_name_and_glyph_but_keeps_the_snap_target() {

		let Names = Labels { minimize: "min", maximize: "max", restore: "restore", close: "close" };
		use WindowControlArea as Area;
		assert_eq!(Names.control(Maximize, false), (Area::Max, IconName::WindowMaximize, "max"));
		assert_eq!(Names.control(Maximize, true), (Area::Max, IconName::WindowRestore, "restore"));
		assert_eq!(Names.control(Minimize, true), (Area::Min, IconName::WindowMinimize, "min"));
		assert_eq!(Names.control(Close, false), (Area::Close, IconName::WindowClose, "close"));

	}

	#[test]
	fn fullscreen_inset_follows_text_size_and_leaves_media_in_place() {

		let Clear = transparent_black();
		let Surface = Surface::Window { background: Clear, text: Clear, hover: Clear, pressed: Clear };
		assert_eq!(Surface.drag_inset(caption::START, false, px(16.)), px(12.));
		assert_eq!(Surface.drag_inset(caption::START, true, px(16.)), px(24.));
		assert_eq!(Surface.drag_inset(Pixels::ZERO, true, px(20.)), px(15.));
		assert_eq!(Surface::Overlay.drag_inset(caption::START, true, px(20.)), px(12.));

	}
}

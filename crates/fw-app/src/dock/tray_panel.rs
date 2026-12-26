use std::rc::Rc;

use gpui::*;
use fw_win::dock::layout::Rect;

use super::{Hooks, PanelId, Side, Slot, host, host_global, open_hidden, panel};
use crate::dock::host::Kind;
use crate::dock::tray_overflow::OverflowView;

pub const OVERFLOW: PanelId = PanelId("tray-overflow");

struct OverflowHooks {
	handle: WindowHandle<OverflowView>,
	view: Entity<OverflowView>,
}

impl Hooks for OverflowHooks {
	fn on_open(&self, Dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |V, Window, Cx| V.on_open(Dark, Window, Cx));
	}
	fn on_reopen(&self, _dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |V, Window, Cx| V.on_reopen(Window, Cx));
	}
	fn redraw(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |_, Window, _| Window.refresh());
	}
	fn on_shown(&self, Dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |V, Window, Cx| V.on_shown(Dark, Window, Cx));
	}
	fn on_close(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |V, Window, Cx| V.on_close(Window, Cx));
	}
	fn on_hidden(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |V, Window, Cx| V.on_hidden(Window, Cx));
	}
	fn size(&self, Cx: &App) -> (f32, f32) {
		self.view.read(Cx).size(Cx)
	}
	fn remove(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |V, Window, Cx| {
			V.on_hidden(Window, Cx);
			Window.remove_window();
		});
	}
}

pub(super) fn create(Cx: &mut App) -> bool {

	if panel(Cx).is_some_and(|P| P.slot(OVERFLOW).is_some()) {
		return true;
	}
	let Some((Scale, _)) = host::monitor_work(Cx) else { return false };
	let Some(Near) = host::visible_glass_rect(Kind::Right, Cx) else { return false };
	let Some(Island) = panel(Cx).and_then(|P| P.right_island.clone()) else { return false };
	let Display = Cx.primary_display().map(|D| D.id());
	let Size = crate::dock::tray_strip::overflow_size(Cx);
	let Some(Handle) = open_hidden(Size, Display, Near, Scale, OverflowView::new, Cx) else { return false };
	let Ok(View) = Handle.entity(Cx) else { return false };
	let Hwnd = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).unwrap_or(0);
	if Hwnd == 0 {
		return false;
	}
	let Window = Handle.window_id();
	host_global(Cx).slots.push(Slot { id: OVERFLOW, kind: Kind::Right, side: Side::Right, hwnd: Hwnd, window: Window, island: Island, hooks: Rc::new(OverflowHooks { handle: Handle, view: View }) });
	true

}

pub fn toggle_overflow(Cx: &mut App) {
	super::more::toggle_made(OVERFLOW, crate::dock::host::MonId::HOME, Cx);
}

pub fn toggle_overflow_from_keyboard(Previous: isize, Cx: &mut App) {

	if panel(Cx).and_then(|P| P.open) != Some(OVERFLOW) {
		host_global(Cx).previous_hint = Some((Previous, std::time::Instant::now()));
	}
	toggle_overflow(Cx);

}

pub fn overflow_rect(Cx: &App) -> Option<Rect> {

	let P = panel(Cx)?;
	(P.open == Some(OVERFLOW)).then_some(P.content)

}

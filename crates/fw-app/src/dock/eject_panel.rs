use std::rc::Rc;

use gpui::*;

use super::{Hooks, PanelId, Side, Slot, host, host_global, open_hidden, panel};
use crate::dock::eject_view::EjectView;
use crate::dock::host::Kind;

pub const EJECT: PanelId = PanelId("eject");

struct EjectHooks {
	handle: WindowHandle<EjectView>,
	view: Entity<EjectView>,
}

impl Hooks for EjectHooks {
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

	if panel(Cx).is_some_and(|P| P.slot(EJECT).is_some()) {
		return true;
	}
	let Some((Scale, _)) = host::monitor_work(Cx) else { return false };
	let Some(Near) = host::visible_glass_rect(Kind::Right, Cx) else { return false };
	let Some(Island) = panel(Cx).and_then(|P| P.right_island.clone()) else { return false };
	let Display = Cx.primary_display().map(|D| D.id());
	let Size = crate::dock::eject_view::size_for(crate::dock::eject_view::drives(Cx).len());
	let Some(Handle) = open_hidden(Size, Display, Near, Scale, EjectView::new, Cx) else { return false };
	let Ok(View) = Handle.entity(Cx) else { return false };
	let Hwnd = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).unwrap_or(0);
	if Hwnd == 0 {
		return false;
	}
	let Window = Handle.window_id();
	host_global(Cx).slots.push(Slot { id: EJECT, kind: Kind::Right, side: Side::Right, hwnd: Hwnd, window: Window, island: Island, hooks: Rc::new(EjectHooks { handle: Handle, view: View }) });
	true

}

pub fn toggle_eject(Cx: &mut App) {
	super::more::toggle_made(EJECT, crate::dock::host::MonId::HOME, Cx);
}

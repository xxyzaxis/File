use std::cell::RefCell;
use std::rc::Rc;

use super::{Hooks, PanelId, Side, Slot, host, host_global, open_hidden, panel};
use std::time::Instant;
use crate::dock::backdrop::IslandGlass;
use crate::dock::cal_view::{self, CalView};
use crate::dock::host::{Kind, MonId};
use crate::dock::notif_view::{self, NotifView};
use gpui::*;

pub const CALENDAR: PanelId = PanelId("calendar");
pub const NOTIFICATIONS: PanelId = PanelId("notifications");

struct CalHooks {
	handle: WindowHandle<CalView>,
}

impl Hooks for CalHooks {
	fn on_open(&self, Dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_open(Dark, Window, Cx));
	}
	fn on_reopen(&self, _dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_reopen(Window, Cx));
	}
	fn on_shown(&self, Dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_shown(Dark, Window, Cx));
	}
	fn on_close(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_close(Window, Cx));
	}
	fn on_hidden(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_hidden(Window, Cx));
	}
	fn size(&self, _cx: &App) -> (f32, f32) {
		cal_view::size()
	}
	fn redraw(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |_, Window, _| Window.refresh());
	}
	fn remove(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| {
			v.on_hidden(Window, Cx);
			Window.remove_window();
		});
	}
}

struct NotifHooks {
	handle: WindowHandle<NotifView>,
	view: Entity<NotifView>,
}

impl Hooks for NotifHooks {
	fn on_open(&self, Dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_open(Dark, Window, Cx));
	}
	fn on_reopen(&self, _dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_reopen(Window, Cx));
	}
	fn on_shown(&self, Dark: bool, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_shown(Dark, Window, Cx));
	}
	fn on_close(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_close(Window, Cx));
	}
	fn on_hidden(&self, Cx: &mut App) {

		let _ = self.handle.update(Cx, |v, Window, Cx| v.on_hidden(Window, Cx));
		scrub(&self.handle, Cx);

	}
	fn size(&self, Cx: &App) -> (f32, f32) {
		(notif_view::WIDTH, self.view.read(Cx).height(Cx))
	}
	fn redraw(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |_, Window, _| Window.refresh());
	}
	fn remove(&self, Cx: &mut App) {
		let _ = self.handle.update(Cx, |v, Window, Cx| {
			v.on_hidden(Window, Cx);
			Window.remove_window();
		});
	}
}

fn scrub(Handle: &WindowHandle<NotifView>, Cx: &mut App) {
	for _ in 0..2 {
		let _ = Cx.update_window((*Handle).into(),|_, Window, Cx| Window.draw(Cx).clear(Cx));
	}
}

fn has_slot(Id: PanelId, Cx: &App) -> bool {
	panel(Cx).is_some_and(|P| P.slot(Id).is_some())
}

fn create(Id: PanelId, Cx: &mut App) -> bool {

	if has_slot(Id, Cx) {
		return true;
	}
	if Id == PanelId::START {
		return super::create_start(Cx);
	}
	if Id == PanelId::CONTROL_CENTRE {
		return super::create_control_centre(Cx);
	}
	if Id == super::tray_panel::OVERFLOW {
		return super::tray_panel::create(Cx);
	}
	if Id == super::eject_panel::EJECT {
		return super::eject_panel::create(Cx);
	}
	let Some((Scale, _)) = host::monitor_work(Cx) else { return false };
	let Some(Near) = host::visible_glass_rect(Kind::Right, Cx) else { return false };
	let Some(Island) = panel(Cx).and_then(|P| P.right_island.clone()) else { return false };
	let Display = Cx.primary_display().map(|D| D.id());
	if Id == CALENDAR {
		let Some(Handle) = open_hidden(cal_view::size(), Display, Near, Scale, CalView::new, Cx) else { return false };
		return register(Id, Island, Handle.window_id(), hwnd_of(&Handle, Cx), Rc::new(CalHooks { handle: Handle }), Cx);
	}
	let Some(Handle) = open_hidden((notif_view::WIDTH, 300.0), Display, Near, Scale, NotifView::new, Cx) else { return false };
	let Ok(View) = Handle.entity(Cx) else { return false };
	register(Id, Island, Handle.window_id(), hwnd_of(&Handle, Cx), Rc::new(NotifHooks { handle: Handle, view: View }), Cx)

}

fn hwnd_of<V: Render + 'static>(Handle: &WindowHandle<V>, Cx: &mut App) -> isize {
	Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).unwrap_or(0)
}

fn register(Id: PanelId, Island: Rc<RefCell<IslandGlass>>, Window: WindowId, Hwnd: isize, Hooks: Rc<dyn Hooks>, Cx: &mut App) -> bool {

	if Hwnd == 0 {
		return false;
	}
	host_global(Cx).slots.push(Slot { id: Id, kind: Kind::Right, side: Side::Right, hwnd: Hwnd, window: Window, island: Island, hooks: Hooks });
	true

}

pub fn init_extra(_cx: &mut App) {}

pub fn toggle_calendar_on(Mon: MonId, Cx: &mut App) {
	toggle_made(CALENDAR, Mon, Cx);
}

pub fn toggle_notifications_on(Mon: MonId, Cx: &mut App) {
	toggle_made(NOTIFICATIONS, Mon, Cx);
}

#[derive(Default)]
struct Making(Vec<&'static str>);

impl Making {
	fn begin(&mut self, Id: &'static str) -> bool {

		if self.0.contains(&Id) {
			return false;
		}
		self.0.push(Id);
		true

	}

	fn end(&mut self, Id: &'static str) {
		self.0.retain(|I| *I != Id);
	}

	fn has(&self, Id: &'static str) -> bool {
		self.0.contains(&Id)
	}
}

pub(super) fn is_making(Id: PanelId) -> bool {
	MAKING.with(|M| M.borrow().has(Id.0))
}

thread_local! {
	static MAKING: RefCell<Making> = RefCell::new(Making::default());
}

pub(super) fn toggle_made(Id: PanelId, Mon: MonId, Cx: &mut App) {

	let Clicked = Instant::now();
	{
		let P = host_global(Cx);
		P.clicked_at = Some(Clicked);
		P.made_for_click = false;
	}
	if has_slot(Id, Cx) {
		super::toggle(Id, Mon, Cx);
		return;
	}
	if !MAKING.with(|M| M.borrow_mut().begin(Id.0)) {
		return;
	}
	Cx.spawn(async move |Cx| {
		Cx.update(|Cx| {
			if create(Id, Cx) {
				let P = host_global(Cx);
				P.clicked_at = Some(Clicked);
				P.made_for_click = true;
				log::info!("dock: panel {} window made in {:?} from the click", Id.0, Clicked.elapsed());
				super::toggle(Id, Mon, Cx);
			} else {
				log::warn!("dock: cannot make the {} panel", Id.0);
			}
		});
		MAKING.with(|M| M.borrow_mut().end(Id.0));
	})
	.detach();

}

#[cfg(test)]
mod tests {
	use super::Making;

	#[test]
	fn a_second_click_before_the_window_is_made_does_not_start_a_second_making() {

		let mut M = Making::default();
		assert!(M.begin("notifications"), "the first click makes it");
		assert!(!M.begin("notifications"), "the second finds it being made: it must not toggle the panel shut");
		assert!(M.begin("calendar"), "the other panel is independent");
		M.end("notifications");
		assert!(M.begin("notifications"), "once made (or failed), a later click may try again");

	}
}

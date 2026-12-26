use std::rc::Rc;
use std::sync::{Condvar, Mutex, Once};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::*;
use fw_ui::h_flex;
use fw_win::dock::size_live::{self as live, Msg, Outbox};

use super::size_pref::DockSizePref;
use crate::settings::{self, Settings};
use crate::settings_view::{SliderSpec, button, hg_focus, slider_dragged, slider_for};
use crate::t;
use crate::theme::Palette;

pub(crate) const SLIDER_ID: usize = 5;

pub(crate) fn control(P: &Palette, S: &Settings, Cx: &mut App) -> AnyElement {

	let Value = S.dock_size;
	let Focus = hg_focus(Cx, SLIDER_ID);
	let Dragging = slider_dragged(Cx, SLIDER_ID);
	let Slider = slider_for(spec(), P, Value.position(), Focus, Dragging);
	h_flex()
		.gap_3()
		.items_center()
		.child(Slider)
		.child(div().w(px(44.)).flex_shrink_0().text_right().text_sm().text_color(P.text_secondary).child(Value.percent_text(crate::i18n::is_tr())))
		.child(button("dock-size-reset", P, t!("Sıfırla"), |_, Cx| reset(Cx)))
		.into_any_element()

}

fn spec() -> SliderSpec {
	SliderSpec {
		id: SLIDER_ID,
		max: live::POSITIONS,
		big: 4,
		get: Rc::new(|Cx| Cx.global::<Settings>().dock_size.position()),
		apply: Rc::new(|Position, Cx| step(DockSizePref::at_position(Position), Cx)),
		release: Some(Rc::new(released)),
	}
}

fn step(Size: DockSizePref, Cx: &mut App) {

	if Cx.global::<Settings>().dock_size == Size {
		return;
	}
	settings::update_live(Cx, |S| S.dock_size = Size);
	send(Size.permille(), false, Cx);

}

fn released(Cx: &mut App) {

	let Size = Cx.global::<Settings>().dock_size;
	send(Size.permille(), true, Cx);

}

fn reset(Cx: &mut App) {

	if !reset_does_anything(Cx.global::<Settings>().dock_size) {
		return;
	}
	step(DockSizePref::default(), Cx);
	released(Cx);

}

fn reset_does_anything(Current: DockSizePref) -> bool {
	Current != DockSizePref::default()
}

fn send(Permille: u16, Released: bool, Cx: &App) {

	if !Cx.global::<Settings>().dock_enabled || !super::control::may_send_size() {
		return;
	}
	enqueue(Msg { stamp: next_stamp(), permille: Permille, released: Released });

}

fn next_stamp() -> u64 {

	static LAST: Mutex<u64> = Mutex::new(0);
	let Now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |D| D.as_millis() as u64);
	let mut Last = LAST.lock().unwrap_or_else(|P| P.into_inner());
	*Last = Now.max(*Last + 1);
	*Last

}

static OUTBOX: (Mutex<Outbox>, Condvar) = (Mutex::new(Outbox::new()), Condvar::new());
static WORKER: Once = Once::new();

fn enqueue(M: Msg) {

	WORKER.call_once(|| {
		let _ = std::thread::Builder::new().name("fw-dock-size".into()).spawn(worker);
	});
	OUTBOX.0.lock().unwrap_or_else(|P| P.into_inner()).push(M);
	OUTBOX.1.notify_one();

}

fn worker() {
	loop {
		let M = {
			let mut Queue = OUTBOX.0.lock().unwrap_or_else(|P| P.into_inner());
			loop {
				if let Some(M) = Queue.pop() {
					break M;
				}
				Queue = OUTBOX.1.wait(Queue).unwrap_or_else(|P| P.into_inner());
			}
		};
		deliver(M);
	}
}

fn deliver(M: Msg) {

	let Line = live::message(M);
	let Attempts = if M.released { 6 } else { 1 };
	for Attempt in 0..Attempts {
		if fw_win::single_instance::send_to(super::control::APP, &Line) {
			return;
		}
		if Attempt + 1 < Attempts {
			std::thread::sleep(Duration::from_millis(15));
		}
	}

}

#[cfg(test)]
mod tests {
	use super::{DockSizePref, SLIDER_ID, next_stamp, reset_does_anything, spec};

	#[test]
	fn a_reset_at_the_default_sends_nothing() {

		assert!(!reset_does_anything(DockSizePref::default()));
		assert!(reset_does_anything(DockSizePref::from_permille(1050)));
		assert!(reset_does_anything(DockSizePref::at_position(0)));

	}

	#[test]
	fn stamps_only_grow() {

		let mut Last = next_stamp();
		for _ in 0..10_000 {
			let Now = next_stamp();
			assert!(Now > Last);
			Last = Now;
		}

	}

	#[test]
	fn the_slider_covers_the_whole_range_in_steps_of_five_percent() {

		let spec = spec();
		assert_eq!(spec.max, 20);
		assert_eq!(DockSizePref::at_position(0).permille(), 500);
		assert_eq!(DockSizePref::at_position(spec.max).permille(), 1500);
		assert_eq!(DockSizePref::at_position(7), DockSizePref::default());
		assert!(spec.release.is_some(), "the end of a drag is what the dock waits for");
		assert!(spec.big > 0 && spec.big <= spec.max);
		assert!(SLIDER_ID > 4, "the HyperGlass sliders are 0..=4");

	}
}

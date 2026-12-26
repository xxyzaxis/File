use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt;
use gpui::*;

use super::host::{self, MonId};

static ON: AtomicBool = AtomicBool::new(false);

const BUTTONS_EVERY: Duration = Duration::from_millis(50);

struct Watch {
	_clicks: Task<()>,
	_buttons: Task<()>,
}

impl Global for Watch {}

fn step(Want: bool, Running: bool) -> Option<bool> {
	(Want != Running).then_some(Want)
}

pub(super) fn on_settings(Cx: &mut App) {

	let Want = Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_gap_menu);
	match step(Want, Cx.has_global::<Watch>()) {
		Some(true) => start(Cx),
		Some(false) => stop(Cx),
		None => {}
	}

}

fn start(Cx: &mut App) {

	let (Tx, mut Clicks) = futures::channel::mpsc::unbounded::<(u32, i32, i32)>();
	fw_win::dock::gaps::on_right_click(move |Mon, X, Y| {
		let _ = Tx.unbounded_send((Mon, X, Y));
	});
	let Heard = Cx.spawn(async move |Cx| {
		while let Some((Mon, X, Y)) = Clicks.next().await {
			Cx.update(|Cx| host::open_backdrop_menu(MonId(Mon), X, Y, Cx));
		}
	});
	let Buttons = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(BUTTONS_EVERY).await;
			fw_win::dock::gaps::follow_buttons();
		}
	});
	ON.store(true, Ordering::Relaxed);
	Cx.set_global(Watch { _clicks: Heard, _buttons: Buttons });
	refresh(Cx);

}

pub(super) fn refresh(Cx: &mut App) {

	if !Cx.has_global::<Watch>() {
		return;
	}
	let Want = host::gaps(Cx);
	host::on_message_loop(Cx, move || {
		if ON.load(Ordering::Relaxed) {
			fw_win::dock::gaps::sync(&Want);
		}
	});

}

pub(super) fn stop(Cx: &mut App) {

	ON.store(false, Ordering::Relaxed);
	if !Cx.has_global::<Watch>() {
		return;
	}
	drop(Cx.remove_global::<Watch>());
	fw_win::dock::gaps::clear_right_click();
	fw_win::dock::gaps::clear();

}

#[cfg(test)]
mod tests {
	use super::step;

	#[test]
	fn the_gaps_start_and_stop_with_the_setting_and_are_left_alone_otherwise() {

		assert_eq!(step(true, false), Some(true));
		assert_eq!(step(false, true), Some(false));
		assert_eq!(step(true, true), None);
		assert_eq!(step(false, false), None);

	}
}

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt;
use gpui::*;
use fw_win::dock::corners::Corner;

use super::host::{self, MonId};

const WATCH_EVERY: Duration = Duration::from_secs(2);

static ON: AtomicBool = AtomicBool::new(false);

struct Watch {
	_clicks: Task<()>,
	_slow: Task<()>,
}

impl Global for Watch {}

pub(super) fn start(Cx: &mut App) {

	let (Tx, mut Clicks) = futures::channel::mpsc::unbounded::<(u32, Corner)>();
	fw_win::dock::corners::on_click(move |Mon, Corner| {
		let _ = Tx.unbounded_send((Mon, Corner));
	});
	let Heard = Cx.spawn(async move |Cx| {
		while let Some((Mon, Corner)) = Clicks.next().await {
			Cx.update(|Cx| act(MonId(Mon), Corner, Cx));
		}
	});
	let Slow = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(WATCH_EVERY).await;
			Cx.update(refresh);
		}
	});
	ON.store(true, Ordering::Relaxed);
	Cx.set_global(Watch { _clicks: Heard, _slow: Slow });
	refresh(Cx);

}

pub(super) fn refresh(Cx: &mut App) {

	if !Cx.has_global::<Watch>() {
		return;
	}
	let Want = host::corner_monitors(Cx);
	host::on_message_loop(Cx, move || {
		if ON.load(Ordering::Relaxed) {
			fw_win::dock::corners::sync(&Want);
		}
	});

}

fn act(Mon: MonId, Corner: Corner, Cx: &mut App) {
	match Corner {
		Corner::Start => {
			host::bring_up(Mon, Cx);
			super::left::press_start(Mon, Cx);
		}
		Corner::Desktop => crate::shell::keylayer::toggle_show_desktop(),
	}
}

pub(super) fn stop(Cx: &mut App) {

	ON.store(false, Ordering::Relaxed);
	if Cx.has_global::<Watch>() {
		drop(Cx.remove_global::<Watch>());
	}
	fw_win::dock::corners::clear();

}

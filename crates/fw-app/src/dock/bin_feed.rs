use std::path::PathBuf;
use std::time::Duration;

use futures::StreamExt;
use gpui::*;
use fw_win::dock::Place;

use super::plan;

const RECHECK_EVERY: Duration = Duration::from_secs(30);

pub(super) struct BinState {
	pub full: Option<bool>,
	_feed: Task<()>,
	_tick: Task<()>,
}

impl Global for BinState {}

pub(super) fn icon_key() -> String {
	plan::icon_key(&Place::RecycleBin.icon_source())
}

pub(super) fn start(Cx: &mut App) {

	if Cx.has_global::<BinState>() {
		return;
	}
	let (Tx, mut Pokes) = futures::channel::mpsc::unbounded::<()>();
	let Slow = Tx.clone();
	let Tick = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(RECHECK_EVERY).await;
			if Slow.unbounded_send(()).is_err() {
				return;
			}
		}
	});
	let Feed = Cx.spawn(async move |Cx| {
		let mut Watches: Vec<(PathBuf, fw_win::watch::DirWatch)> = Vec::new();
		loop {
			let (Dirs, Full) = Cx
				.background_executor()
				.spawn(async move {
					let Dirs = fw_win::desktop::binwatch::existing_bin_dirs();
					let Full = fw_win::recycle::is_full();
					(Dirs, Full)
				})
				.await;
			for Dir in Dirs {
				if Watches.iter().any(|(D, _)| *D == Dir) {
					continue;
				}
				let Poke = Tx.clone();
				match fw_win::watch::watch_dir(&Dir, Duration::from_millis(300), move || {
					let _ = Poke.unbounded_send(());
				}) {
					Ok(W) => Watches.push((Dir, W)),
					Err(E) => log::warn!("dock: recycle bin folder not watched: {E}"),
				}
			}
			Cx.update(|Cx| {
				if let Some(Full) = Full && Cx.try_global::<BinState>().is_some_and(|S| S.full != Some(Full)) {
					log::info!("dock: the recycle bin is {} now", if Full { "full" } else { "empty" });
					super::icons::forget_shared(&icon_key());
					Cx.update_global::<BinState, _>(|S, _| S.full = Some(Full));
				}
			});
			if Pokes.next().await.is_none() {
				return;
			}
			while Pokes.try_recv().is_ok() {}
		}
	});
	Cx.set_global(BinState { full: None, _feed: Feed, _tick: Tick });

}

pub(super) fn stop(Cx: &mut App) {
	if Cx.has_global::<BinState>() {
		drop(Cx.remove_global::<BinState>());
	}
}

pub(super) fn on_settings(Cx: &mut App) {
	if Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_hide_recycle_bin) {
		stop(Cx);
	} else {
		start(Cx);
	}
}

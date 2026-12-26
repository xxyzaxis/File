use futures::StreamExt;
use gpui::*;
use fw_win::toasts::hint::{Dot, DotCount};
use fw_win::toasts::{self, Access};

use super::right::RightIsland;

pub struct NotifState {
	pub access: Access,
	pub count: usize,
	dot: Option<Dot>,
	panel_open: bool,
	right: Entity<RightIsland>,
	tx: futures::channel::mpsc::UnboundedSender<DotCount>,
}

impl Global for NotifState {}

pub fn init(Right: Entity<RightIsland>, Cx: &mut App) {

	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<DotCount>();
	Cx.set_global(NotifState { access: Access::NotAsked, count: 0, dot: None, panel_open: false, right: Right, tx: Tx });
	Cx.spawn(async move |Cx| {
		while let Some(C) = Rx.next().await {
			Cx.update(|Cx| apply(C, Cx));
		}
	})
	.detach();
	sync(Cx);

}

fn apply(C: DotCount, Cx: &mut App) {

	if !Cx.has_global::<NotifState>() {
		return;
	}
	let Right = {
		let S = Cx.global_mut::<NotifState>();
		if S.dot.is_none() || (S.access == C.access && S.count == C.count) {
			return;
		}
		S.access = C.access;
		S.count = C.count;
		S.right.clone()
	};
	redraw_bells(Right, Cx);

}

fn redraw_bells(Home: Entity<RightIsland>, Cx: &mut App) {

	let Id = Home.entity_id();
	Home.update(Cx, |_, Cx| Cx.notify());
	for Other in super::host::right_islands(Cx) {
		if Other.entity_id() != Id {
			Other.update(Cx, |_, Cx| Cx.notify());
		}
	}

}

pub fn sync(Cx: &mut App) {

	if !Cx.has_global::<NotifState>() {
		return;
	}
	let On = Cx.try_global::<crate::settings::Settings>().is_none_or(|S| S.dock_own_notifications);
	let Running = Cx.global::<NotifState>().dot.is_some();
	if On == Running {
		return;
	}
	if On {
		let Tx = Cx.global::<NotifState>().tx.clone();
		let dot = toasts::hint::start(move |C| {
			let _ = Tx.unbounded_send(C);
		});
		log::debug!("notifications: the badge's count is followed (the folder is watched: {})", dot.hinted());
		let S = Cx.global_mut::<NotifState>();
		dot.pause(S.panel_open);
		S.dot = Some(dot);
	} else {
		let Right = {
			let S = Cx.global_mut::<NotifState>();
			S.dot = None;
			S.count = 0;
			S.right.clone()
		};
		redraw_bells(Right, Cx);
	}

}

pub fn panel_open(Open: bool, Cx: &mut App) {

	if !Cx.has_global::<NotifState>() {
		return;
	}
	let S = Cx.global_mut::<NotifState>();
	S.panel_open = Open;
	if let Some(dot) = S.dot.as_ref() {
		dot.pause(Open);
	}

}

pub fn badge(Cx: &App) -> Option<usize> {
	Cx.try_global::<NotifState>().filter(|S| S.dot.is_some() && toasts::dot_visible(S.access, S.count)).map(|S| S.count)
}

pub fn told_by_panel(Access: Access, Count: usize, Cx: &mut App) {

	if !Cx.has_global::<NotifState>() {
		return;
	}
	let C = DotCount { access: Access, count: Count };
	if let Some(dot) = Cx.global::<NotifState>().dot.as_ref() {
		dot.set(C);
	}
	apply(C, Cx);

}

pub fn last_count(Cx: &App) -> usize {
	Cx.try_global::<NotifState>().map_or(0, |S| S.count)
}

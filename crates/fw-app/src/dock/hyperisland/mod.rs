pub(crate) mod open;
pub(crate) mod sources;
mod view;

use std::time::Duration;

use gpui::*;
use fw_win::dock::hyperisland::{self as rules, Activity, Form, Island};
use fw_win::dock::hyperisland::notice::{Action, Notice};
use fw_win::dock::layout::Rect;
use fw_win::dock::panel as geo;

use super::backdrop;
use super::host::{self, Kind};

pub use view::HyperView;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
	Push(Activity),
	Update(Activity),
	Cycle,
	Expand,
	Collapse,
	Cover,
	Refresh(Activity),
}

struct Hyper {
	window: WindowHandle<HyperView>,
	hwnd: isize,
	model: Island,
	notice_id: usize,
	shown: bool,
	closing: bool,
	timer: Option<Task<()>>,
	hide: Option<Task<()>>,
	_sources: Option<sources::Sources>,
	frame: Rect,
	motion: Motion,
	scale: f32,
	mon: Option<host::MonId>,
}

impl Global for Hyper {}

fn hyper_mut(Cx: &mut App) -> Option<&mut Hyper> {
	if Cx.has_global::<Hyper>() { Some(Cx.global_mut::<Hyper>()) } else { None }
}

pub(crate) fn on_settings(Cx: &mut App) {

	let Want = Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_hyperisland);
	sources::set_lock_keys(Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_hyperisland_lock_keys));
	match (Want, Cx.has_global::<Hyper>()) {
		(true, false) => start(Cx),
		(false, true) => stop(Cx),
		_ => {}
	}

}

fn frame_size() -> (f32, f32) {

	let W = (rules::MAX_W + rules::GAP + rules::MINIMAL_D).max(rules::EXPANDED_W) + 8.0;
	let H = rules::expanded_height(rules::Kind::Music).max(rules::expanded_height(rules::Kind::Headset)) + 8.0;
	(W, H)

}

fn start(Cx: &mut App) {

	if Cx.has_global::<Hyper>() {
		return;
	}
	let Some((Scale, _)) = host::monitor_work(Cx) else { return };
	let Near = host::visible_glass_rect(Kind::Middle, Cx).unwrap_or(Rect::new(0, 0, 1, 1));
	let Some(Window) = super::popup_win::open_hidden(frame_size(), None, Near, Scale, |Cx| apply(Event::Collapse, Cx), |Window, Cx| HyperView::new(Window, Cx), Cx) else {
		return;
	};
	let Hwnd = Window.read_with(Cx, |V, _| V.hwnd()).unwrap_or(0);
	let none = Rect::new(0, 0, 0, 0);
	Cx.set_global(Hyper {
		window: Window,
		hwnd: Hwnd,
		model: Island::new(),
		notice_id: 0,
		shown: false,
		closing: false,
		timer: None,
		hide: None,
		_sources: None,
		frame: none,
		motion: Motion::instant(none, none),
		scale: Scale,
		mon: None,
	});
	let Started = sources::start(Cx);
	if let Some(H) = hyper_mut(Cx) {
		H._sources = Some(Started);
	}
	log::info!("hyperisland: started");

}

pub(super) fn stop(Cx: &mut App) {

	if !Cx.has_global::<Hyper>() {
		return;
	}
	let H = Cx.remove_global::<Hyper>();
	let _ = H.window.update(Cx, |_, Window, _| Window.remove_window());
	log::info!("hyperisland: stopped");

}

pub(crate) fn transport(T: fw_win::sysstatus::media::Transport, Cx: &App) {
	if let Some(S) = Cx.try_global::<Hyper>().and_then(|H| H._sources.as_ref()) {
		S.transport(T);
	}
}

pub(crate) fn next_source(Cx: &App) {
	if let Some(S) = Cx.try_global::<Hyper>().and_then(|H| H._sources.as_ref()) {
		S.next_source();
	}
}

pub(crate) fn seek(Ms: u64, Cx: &App) {
	if let Some(S) = Cx.try_global::<Hyper>().and_then(|H| H._sources.as_ref()) {
		S.seek(Ms);
	}
}

pub(crate) fn takes_double_click(Cx: &App) -> bool {
	Cx.try_global::<Hyper>().is_some_and(|H| H.model.has_live())
}

pub(crate) fn model(Cx: &App) -> Option<&Island> {
	Cx.try_global::<Hyper>().map(|H| &H.model)
}

pub(crate) fn capsule_now(Cx: &App) -> Option<([f32; 4], bool, f32)> {

	let H = Cx.try_global::<Hyper>().filter(|H| H.shown)?;
	let Now = backdrop::now_ms();
	let R = H.motion.at(Now);
	let S = H.scale.max(0.1);
	let X = (R.left - H.frame.left) as f32 / S;
	let Y = (R.top - H.frame.top) as f32 / S;
	Some(([X, Y, R.width() as f32 / S, R.height() as f32 / S], !H.motion.done(Now), S))

}

fn target_is_fullscreen(Cx: &App) -> bool {

	let Docks: Vec<(host::MonId, Rect)> = host::dock_monitors(Cx).into_iter().map(|(M, Info)| (M, Info.rect)).collect();
	let Rects: Vec<Rect> = Docks.iter().map(|(_, R)| *R).collect();
	let Primary = Docks.iter().find(|(M, _)| M.is_home()).or(Docks.first()).map(|(_, R)| *R).unwrap_or(Rect::new(0, 0, 1, 1));
	let TargetMon = rules::target_monitor(fw_win::dock::fullscreen::foreground().map(|F| F.rect), &Rects, Primary);
	let Mon = Docks.iter().find(|(_, R)| *R == TargetMon).map_or_else(|| host::active(Cx), |(M, _)| *M);
	host::is_fullscreen_on(Mon, Cx)

}

pub fn apply(Event: Event, Cx: &mut App) {

	if let Event::Push(ref A) = Event {
		let HideMusic = Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_hyperisland_hide_music_fullscreen);
		if HideMusic && A.kind() == rules::Kind::Music && rules::suppress_in_fullscreen(A.kind(), target_is_fullscreen(Cx), HideMusic) {
			return;
		}
	}
	let Now = backdrop::now_ms();
	let Some(H) = hyper_mut(Cx) else { return };
	match Event {
		Event::Push(A) => H.model.push(A, Now),
		Event::Update(A) => H.model.update(A, Now),
		Event::Cycle => H.model.cycle(Now),
		Event::Expand => H.model.expand(),
		Event::Collapse => H.model.collapse(Now),
		Event::Cover => {}
		Event::Refresh(A) => {
			if !H.model.refresh(A) {
				redraw(Cx);
				return;
			}
		}
	}
	refresh(Cx);

}

fn seed_of(Target: Rect, Scale: f32) -> Rect {

	let W = (44.0 * Scale).round() as i32;
	let Cx = (Target.left + Target.right) / 2;
	Rect::new(Cx - W / 2, Target.bottom, Cx - W / 2 + W, Target.bottom)

}

fn refresh(Cx: &mut App) {
	refresh_with_notice(None, Cx);
}

fn show_notice(mut Notice: Notice, Now: u64, Cx: &mut App) {

	use std::sync::atomic::{AtomicUsize, Ordering};
	static NEXT: AtomicUsize = AtomicUsize::new(1);
	let Id = NEXT.fetch_add(1, Ordering::Relaxed);
	let Actions = std::mem::take(&mut Notice.actions);
	let App = Notice.app.clone();
	let Some(H) = hyper_mut(Cx) else { return };
	H.notice_id = Id;
	H.model.tick(Now);
	H.model.push(Activity::AddOn(Notice), Now);

	for (Index, action) in Actions.into_iter().enumerate() {
		let App = App.clone();
		Cx.spawn(async move |Cx| {
			let Checked = Cx.background_executor().spawn(async move {
				open::available(&App, &action).then_some(action)
			}).await;
			let Some(action) = Checked else { return };
			Cx.update(|Cx| {
				let Some(H) = hyper_mut(Cx) else { return };
				if H.notice_id != Id || !H.model.add_notice_action(Index, action) {
					return;
				}
				if let Some(Activity::AddOn(N)) = H.model.compact() && H.model.form() != Form::Hidden {
					if N.actions.len() == 1 { refresh(Cx) } else { redraw(Cx) }
				}
			});
		}).detach();
	}

}

fn hover_notice(Id: usize, Over: bool, Cx: &mut App) {
	if let Some(H) = hyper_mut(Cx) && H.notice_id == Id {
		H.model.hover_notice(Over, backdrop::now_ms());
		schedule(Cx);
	}
}

fn press_notice(Id: usize, action: Action, Cx: &mut App) {

	let Some(H) = hyper_mut(Cx) else { return };
	let Some(Activity::AddOn(N)) = H.model.compact() else { return };
	if H.notice_id != Id || H.model.form() == Form::Hidden || !N.actions.contains(&action) {
		return;
	}
	let Notice = N.clone();
	H.model.dismiss_notice(backdrop::now_ms());
	Cx.background_executor().spawn(async move { open::follow(Notice, Some(action)) }).detach();
	refresh(Cx);

}

fn refresh_with_notice(Request: Option<rules::pipe::Request>, Cx: &mut App) {

	let Now = backdrop::now_ms();
	let Some(H) = hyper_mut(Cx) else { return };
	let (Hwnd, Shown, Closing) = (H.hwnd, H.shown, H.closing);
	if Request.is_some() {
		if Hwnd == 0 || H.model.form() == Form::Expanded {
			return;
		}
	} else {
		H.model.tick(Now);
		if H.model.form() == Form::Hidden {
			if Shown && !Closing {
				close(Cx);
			}
			return;
		}
	}
	let Docks: Vec<(host::MonId, Rect)> = host::dock_monitors(Cx).into_iter().map(|(M, Info)| (M, Info.rect)).collect();
	let Rects: Vec<Rect> = Docks.iter().map(|(_, R)| *R).collect();
	let Primary = Docks.iter().find(|(M, _)| M.is_home()).or(Docks.first()).map(|(_, R)| *R).unwrap_or(Rect::new(0, 0, 1, 1));
	let TargetMon = rules::target_monitor(fw_win::dock::fullscreen::foreground().map(|F| F.rect), &Rects, Primary);
	if let Some((Mon, _)) = Docks.iter().find(|(_, R)| *R == TargetMon) {
		host::claim_active(*Mon, Cx);
	}
	let Mon = host::active(Cx);
	let FullScreen = host::is_fullscreen_on(Mon, Cx);
	if FullScreen && fw_win::dock::fullscreen::exclusive_full_screen() {
		schedule(Cx);
		return;
	}
	let Some((Scale, _)) = host::monitor_work(Cx) else { return };
	let Anchor = if FullScreen {
		Docks.iter().find(|(M, _)| *M == Mon).map_or(TargetMon, |(_, R)| *R)
	} else {
		let Some(Glass) = host::visible_glass_rect(Kind::Middle, Cx) else { return };
		Glass
	};
	if let Some(Request) = Request {
		if host::island_glass(Kind::Middle, Cx).is_none() {
			return;
		}
		let Some(Notice) = Request.accept() else { return };
		show_notice(Notice, Now, Cx);
	}
	let Some(model) = model(Cx) else { return };
	let Some(A) = model.compact() else { return };
	let Size = if matches!(A, Activity::AddOn(n) if !n.actions.is_empty()) { Form::Expanded } else { model.form() };
	let Target = rules::rect_sized(Size, A.kind(), rules::content_width(A), Anchor, Scale, FullScreen);
	let (Fw, Fh) = frame_size();
	let (Fw, Fh) = ((Fw * Scale).round() as i32, (Fh * Scale).round() as i32);
	let Mid = (Target.left + Target.right) / 2;
	let Frame = Rect::new(Mid - Fw / 2, Target.bottom - Fh, Mid - Fw / 2 + Fw, Target.bottom);
	let Animate = crate::settings::animations();
	let Some(H) = hyper_mut(Cx) else { return };
	let Moved = H.mon.is_some_and(|M| M != Mon);
	let Rising = !Shown || Moved || Closing;
	let From = if Rising && !(Closing && !Moved) { seed_of(Target, Scale) } else { H.motion.at(Now) };
	H.motion = if Animate { Motion::new(From, Target, Now) } else { Motion::instant(From, Target) };
	let Place = H.frame != Frame || !Shown || Moved;
	H.frame = Frame;
	H.scale = Scale;
	H.mon = Some(Mon);
	H.closing = false;
	H.hide = None;
	H.shown = true;
	let Window = H.window;
	if Place {
		let First = !Shown || Moved;
		let Dark = host::island_glass(Kind::Middle, Cx).is_some_and(|I| I.borrow().dark());
		Cx.spawn(async move |Cx| {
			if First {
				fw_win::window::set_dark_mode(Hwnd, Dark);
				fw_win::dock::grow::set_frameless(Hwnd, true);
			}
			geo::show_at(Hwnd, Frame);
			if First {
				Cx.update(|Cx| {
					let _ = Window.update(Cx, |V, Window, Cx| V.on_shown(Dark, Window, Cx));
				});
			}
		})
		.detach();
	}
	redraw(Cx);
	schedule(Cx);

}

fn close(Cx: &mut App) {

	let Now = backdrop::now_ms();
	let Animate = crate::settings::animations();
	let Some(H) = hyper_mut(Cx) else { return };
	let From = H.motion.at(Now);
	let Seed = seed_of(From, H.scale);
	H.motion = if Animate { Motion::new(From, Seed, Now) } else { Motion::instant(From, Seed) };
	H.closing = true;
	H.timer = None;
	let Wait = H.motion.duration_ms();
	let Task = Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_millis(Wait + 20)).await;
		Cx.update(hide_now);
	});
	if let Some(H) = hyper_mut(Cx) {
		H.hide = Some(Task);
	}
	redraw(Cx);

}

fn hide_now(Cx: &mut App) {

	let Some(H) = hyper_mut(Cx) else { return };
	if !H.closing {
		return;
	}
	H.shown = false;
	H.closing = false;
	H.hide = None;
	H.mon = None;
	let (Hwnd, Window) = (H.hwnd, H.window);
	Cx.spawn(async move |_| geo::hide(Hwnd)).detach();
	let _ = Window.update(Cx, |V, Window, Cx| V.on_hidden(Window, Cx));

}

fn release_unheld_hover(Cx: &mut App) {

	let Now = backdrop::now_ms();
	let Some(H) = hyper_mut(Cx) else { return };
	if !H.model.notice_hovered() {
		return;
	}
	let Cap = H.motion.at(Now);
	let Over = fw_win::dock::panel::cursor().is_some_and(|(X, Y)| X >= Cap.left && X < Cap.right && Y >= Cap.top && Y < Cap.bottom);
	if !Over {
		H.model.hover_notice(false, Now);
	}

}

fn schedule(Cx: &mut App) {

	let Some(H) = Cx.try_global::<Hyper>() else { return };
	let Some(At) = H.model.next_deadline() else {
		if let Some(H) = hyper_mut(Cx) {
			H.timer = None;
		}
		return;
	};
	let mut Wait = At.saturating_sub(backdrop::now_ms()) + 5;
	let Held = H.model.notice_hovered();
	if Held {
		Wait = Wait.min(400u64);
	}
	let Task = Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_millis(Wait)).await;
		Cx.update(|Cx| {
			if Held {
				release_unheld_hover(Cx);
			}
			refresh(Cx);
		});
	});
	if let Some(H) = hyper_mut(Cx) {
		H.timer = Some(Task);
	}

}

fn redraw(Cx: &mut App) {
	if let Some(Window) = Cx.try_global::<Hyper>().map(|H| H.window) {
		let _ = Window.update(Cx, |_, _, Cx| Cx.notify());
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
	from: Rect,
	to: Rect,
	start_ms: u64,
	instant: bool,
}

impl Motion {
	pub fn new(From: Rect, To: Rect, StartMs: u64) -> Motion {
		Motion { from: From, to: To, start_ms: StartMs, instant: false }
	}

	pub fn instant(From: Rect, To: Rect) -> Motion {
		Motion { from: From, to: To, start_ms: 0, instant: true }
	}

	pub fn duration_ms(&self) -> u64 {
		if self.instant { 0 } else { (fw_win::dock::grow::RESIZE_MS * 1.5) as u64 }
	}

	pub fn done(&self, NowMs: u64) -> bool {
		NowMs.saturating_sub(self.start_ms) >= self.duration_ms()
	}

	pub fn at(&self, NowMs: u64) -> Rect {

		let T = NowMs.saturating_sub(self.start_ms);
		if self.instant || T >= self.duration_ms() {
			return self.to;
		}
		let Spring = fw_win::dock::spring::Spring::new(fw_win::dock::grow::RESIZE_MS, fw_win::dock::grow::RESIZE_BOUNCE);
		let (Left, _) = Spring.at(1.0, 0.0, T as f32);
		let S = 1.0 - Left;
		let Mix = |A: i32, B: i32| (A as f32 + (B - A) as f32 * S).round() as i32;
		Rect::new(Mix(self.from.left, self.to.left), Mix(self.from.top, self.to.top), Mix(self.from.right, self.to.right), Mix(self.from.bottom, self.to.bottom))

	}
}

#[cfg(test)]
mod tests {
	use super::Motion;
	use fw_win::dock::layout::Rect;

	#[test]
	fn the_full_screen_form_moves_on_the_spring_and_lands_exactly() {

		let (From, To) = (Rect::new(1170, 1410, 1390, 1410), Rect::new(1170, 1374, 1390, 1410));
		let M = Motion::new(From, To, 0);
		assert_eq!(M.at(0), From);
		assert_eq!(M.at(M.duration_ms() + 1000), To);
		let Mid = M.at(M.duration_ms() / 2);
		assert!(Mid.top < From.top && Mid.top >= To.top - 12, "on its way, a little past at most: {Mid:?}");

	}

	#[test]
	fn with_animations_off_the_motion_is_one_step() {

		let M = Motion::instant(Rect::new(0, 0, 0, 0), Rect::new(0, 0, 220, 36));
		assert_eq!(M.at(0), Rect::new(0, 0, 220, 36));

	}
}

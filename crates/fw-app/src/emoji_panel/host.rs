use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::{StreamExt as _, channel::mpsc};
use gpui::*;
use fw_win::inputlang::search as keyboard;
use fw_win::cliphist::{caret, paste};
use fw_win::dock::panel;
use fw_win::shellhost::input_panel::{self, View};
use fw_win::winkey::{EmojiEdit, EmojiKey, Shared};

use super::data;
use super::grid::{Grid, Layout};
use super::history::worker::History;
use super::view::Panel;
use super::tabs::Tab;
use crate::clip_panel;
use crate::settings::Settings;
use crate::shell::keylayer;

static GENERATION: AtomicU64 = AtomicU64::new(0);

struct Session {
	generation: u64,
	target: isize,
	shared: Arc<Shared>,
	shown: Option<Layout>,
	origin: View,
	tab: Tab,
	route: u16,
	emoji_ready: bool,
	waiting_for_emoji: bool,
	input: mpsc::Sender<(u16, EmojiKey)>,
	pending_edits: usize,
	language: &'static str,
}

impl Global for Session {}

struct Popup {
	handle: WindowHandle<Panel>,
	hwnd: isize,
	surface: fw_ui::look::Popup,
}

impl Global for Popup {}

fn token(Generation: u64) -> u16 {
	(Generation % u64::from(u16::MAX)) as u16 + 1
}

fn request_windows(Generation: u64, Latest: u64, Target: isize, Front: isize) -> bool {
	Generation == Latest && (Target == 0 || Target == Front)
}

fn current(Generation: u64, Cx: &App) -> bool {
	Cx.try_global::<Session>().is_some_and(|S| S.generation == Generation)
}

fn valid(S: &Session, Cx: &App) -> bool {

	let Enabled = match S.origin {
		View::Emoji => keylayer::emoji_enabled(Cx) && S.shared.emoji_on(),
		View::Clipboard => clip_panel::status(Cx) == clip_panel::Status::Ready,
	};
	Enabled && S.language == fw_i18n::active().code() && !S.shared.standing_down()
		&& fw_win::window::foreground() == S.target
		&& (S.shown.is_none() || S.shared.emoji_session() == S.route)

}

#[derive(Debug, PartialEq)]
enum Press { Close, Switch, Open, Windows }

fn press(tab: Option<Tab>, view: View, Ours: bool) -> Press {
	if !Ours { Press::Windows }
	else if tab == Some(Tab::shortcut(view)) { Press::Close }
	else if tab.is_some() { Press::Switch }
	else { Press::Open }
}

fn next_route() -> u16 {

	static ROUTE: AtomicU64 = AtomicU64::new(0);
	token(ROUTE.fetch_add(1, Ordering::Relaxed))

}

pub(super) type Ready = (Arc<data::Index>, Grid, u8, keyboard::Layout);

pub(crate) fn toggle(view: View, Ours: bool, shared: Arc<Shared>, Cx: &mut App) {

	let tab = Tab::shortcut(view);
	let session = Cx.try_global::<Session>();
	let Active = session.map(|S| if S.waiting_for_emoji { Tab::Emoji } else { S.tab });
	match press(Active, view, Ours) {
		Press::Close => {
			let S = Cx.global::<Session>();
			if S.shown.is_some() { dismiss(S.generation, Cx); } else { cancel(Cx); }
			return;
		}
		Press::Switch => {
			let S = Cx.global::<Session>();
			if S.shown.is_some() && valid(S, Cx) {
				if tab == Tab::Emoji && !S.emoji_ready {
					let Handle = Cx.global::<Popup>().handle;
					if Handle.update(Cx, |v, _, _| v.loading()).unwrap_or(false) {
						Cx.global_mut::<Session>().waiting_for_emoji = true;
						return;
					}
				}
				let Handle = Cx.global::<Popup>().handle;
				Cx.global_mut::<Session>().origin = view;
				if Handle.update(Cx, |v, _, Cx| v.select(tab, false, Cx)).unwrap_or(false) {
					return;
				}
			}
		}
		Press::Windows => {
			cancel(Cx);
			windows(view, GENERATION.load(Ordering::Acquire), fw_win::window::foreground(), shared, Cx);
			return;
		}
		Press::Open => {}
	}
	cancel(Cx);
	let Generation = GENERATION.load(Ordering::Acquire);
	let Target = fw_win::window::foreground();
	let (Input, mut Keys) = mpsc::channel(fw_win::winkey::queue::CAPACITY);
	Cx.set_global(Session { generation: Generation, target: Target, shared, shown: None, input: Input, pending_edits: 0,
		origin: view, tab, route: next_route(), emoji_ready: false, waiting_for_emoji: false, language: fw_i18n::active().code() });
	if Target == 0 {
		fallback(Generation, Target, Cx);
		return;
	}
	let Names = data::load(Cx);
	let history = History::start(Cx);
	let Placement = Cx.background_executor().spawn(async move { Layout::monitor(caret::find_anchor(Target)) });
	let Keyboard = Cx.background_executor().spawn(async move { keyboard::layout(Target) });
	Cx.spawn(async move |Cx| {
		let Some(layout) = Placement.await else {
			Cx.update(|Cx| fallback(Generation, Target, Cx));
			return;
		};
		if view == View::Clipboard && !Cx.update(|Cx| open(layout, None, Generation, Target, Cx)) {
			return;
		}
		let Index = Names.await;
		let Keyboard = Keyboard.await;
		let Executor = Cx.background_executor().clone();
		let Ready = Cx.background_executor().spawn(async move {
			let Index = Index?;
			let Read = history.open(Index.entries());
			let timeout = Executor.timer(Duration::from_millis(150));
			futures::pin_mut!(Read, timeout);
			let Prefs = match futures::future::select(Read, timeout).await {
				futures::future::Either::Left((Prefs, _)) => Prefs,
				futures::future::Either::Right(_) => Default::default(),
			};
			let grid = Grid::browse(layout, Prefs.recent, &Index)?;
			Some((Index, grid, Prefs.tone, Keyboard?))
		}).await;
		Cx.update(|Cx| {
			if !current(Generation, Cx) { return; }
			if view == View::Emoji {
				open(layout, Ready, Generation, Target, Cx);
			} else {
				let Waiting = Cx.global::<Session>().waiting_for_emoji;
				let Available = Ready.is_some();
				Cx.global_mut::<Session>().emoji_ready = Available;
				let Handle = Cx.global::<Popup>().handle;
				let Loaded = Handle.update(Cx, |v, _, Cx| v.loaded(Ready, Cx)).is_ok();
				if Waiting && valid(Cx.global::<Session>(), Cx) {
					let Ours = Available && Loaded && keylayer::emoji_enabled(Cx);
					let shared = Cx.global::<Session>().shared.clone();
					Cx.global_mut::<Session>().waiting_for_emoji = false;
					toggle(View::Emoji, Ours, shared, Cx);
				}
			}
		});
	}).detach();

	Cx.spawn(async move |Cx| {
		while let Some((Route, Key)) = Keys.next().await {
			if GENERATION.load(Ordering::Acquire) != Generation { break; }
			let Stroke = match Key {
				EmojiKey::Nav(K) => Some((None, keyboard::Stroke::Nav(K))),
				EmojiKey::BackTab => Some((None, keyboard::Stroke::BackTab)),
				_ => Cx.background_executor().spawn(async move { keyboard::translate(Target, Key) }).await
					.map(|(layout, Stroke)| (Some(layout), Stroke)),
			};
			if !Cx.update(|Cx| {
				if !current(Generation, Cx) { return false; }
				let S = Cx.global::<Session>();
				if Route != S.route { return true; }
				if let Some((layout, Stroke)) = Stroke && valid(S, Cx) {
					if edits(Key) {
						Cx.global_mut::<Session>().pending_edits -= 1;
					}
					let Handle = Cx.global::<Popup>().handle;
					if Handle.update(Cx, |v, _, Cx| v.input(layout, Stroke, Cx)).is_ok() {
						return true;
					}
				}
				cancel(Cx);
				false
			}) { break; }
		}
	}).detach();

}

fn open(layout: Layout, Ready: Option<Ready>, Generation: u64, Target: isize, Cx: &mut App) -> bool {

	if !current(Generation, Cx) { return false; }
	if Target != fw_win::window::foreground() {
		cancel(Cx);
		return false;
	}
	if (Ready.is_some() || Cx.global::<Session>().origin == View::Clipboard)
		&& show(layout, Ready, Generation, Cx) {
		return true;
	}
	fallback(Generation, Target, Cx);
	false

}

pub(super) fn switch(Generation: u64, tab: Tab, Keyboard: bool, Cx: &mut App) -> bool {

	if !current(Generation, Cx) { return false; }
	let S = Cx.global::<Session>();
	if !valid(S, Cx) || (tab == Tab::Emoji && !S.emoji_ready) { return false; }
	let Route = if Keyboard { S.route } else { next_route() };
	if !S.shared.switch_panel(S.route, Route, tab.mode()) { return false; }
	let S = Cx.global_mut::<Session>();
	if !Keyboard { S.pending_edits = 0; }
	S.waiting_for_emoji = false;
	S.route = Route;
	S.tab = tab;
	true

}

fn fallback(Generation: u64, Target: isize, Cx: &mut App) {

	if !current(Generation, Cx) { return; }
	let S = Cx.remove_global::<Session>();
	windows(S.origin, Generation, Target, S.shared, Cx);

}

fn windows(view: View, Generation: u64, Target: isize, shared: Arc<Shared>, Cx: &mut App) {
	Cx.background_executor().spawn(async move {
		let CurrentTarget = || request_windows(Generation, GENERATION.load(Ordering::Acquire), Target, fw_win::window::foreground());
		if CurrentTarget() && let Err(E) = input_panel::show_after_capture(view, CurrentTarget) && CurrentTarget() {
			shared.panel_failed(view);
			log::warn!("{}: Windows could not open its input panel: {E}", view.shortcut());
		}
	}).detach();
}

fn window_for(layout: Layout, Cx: &mut App) -> Option<(WindowHandle<Panel>, isize)> {

	let S = Cx.global::<Settings>();
	let Surface = crate::theme::popup(Cx, S.backdrop_in_use() == crate::settings::BackdropPref::Glass, false);
	if let Some(W) = Cx.try_global::<Popup>() {
		if W.surface == Surface && panel::exists(W.hwnd) {
			return Some((W.handle, W.hwnd));
		}
		let Old = Cx.remove_global::<Popup>();
		let _ = Old.handle.update(Cx, |_, Window, _| Window.remove_window());
	}

	let R = layout.rect;
	let Origin = point(px(R.left as f32 / layout.scale), px(R.top as f32 / layout.scale));
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(Origin, size(px(layout.width), px(layout.height))))),
		titlebar: None,
		focus: false,
		show: false,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		inactive_frame_interval: None,
		window_background: Surface.background(false),
		..Default::default()
	};
	let Handle = Cx.open_window_sync(Opts, move |Window, Cx| {
		Window.on_window_should_close(Cx, |_, Cx| {
			Cx.defer(cancel);
			false
		});
		Cx.new(|_| Panel::new(Surface))
	}).ok()?;
	let Hwnd = Handle.update(Cx, |_, Window, Cx| {
		crate::theme::style_popup(Window, Cx, crate::theme::Palette::for_window(Window).dark, false)
	}).ok()?;
	if Hwnd == 0 || !fw_win::cliphist::make_no_activate(Hwnd) {
		let _ = Handle.update(Cx, |_, Window, _| Window.remove_window());
		return None;
	}
	Cx.set_global(Popup { handle: Handle, hwnd: Hwnd, surface: Surface });
	Some((Handle, Hwnd))

}

fn show(layout: Layout, Ready: Option<Ready>, Generation: u64, Cx: &mut App) -> bool {

	let tab = Cx.global::<Session>().tab;
	let EmojiReady = Ready.is_some();
	let Some((Handle, Hwnd)) = window_for(layout, Cx) else { return false };
	if !valid(Cx.global::<Session>(), Cx) || !panel::show_at(Hwnd, layout.rect) {
		return false;
	}
	if !fw_win::cliphist::panel_visible(Hwnd) || fw_win::window::foreground() != Cx.global::<Session>().target {
		panel::hide(Hwnd);
		return false;
	}
	if Handle.update(Cx, |v, Window, Cx| v.show(layout, tab, Ready, Generation, Hwnd, Window, Cx)).is_err() {
		panel::hide(Hwnd);
		return false;
	}
	let S = Cx.global_mut::<Session>();
	S.shown = Some(layout);
	S.emoji_ready = EmojiReady;
	S.shared.set_panel_session(S.route, tab.mode());
	Cx.spawn(async move |Cx| {
		let mut layout = layout;
		let mut Ticks = 0;
		loop {
			Cx.background_executor().timer(Duration::from_millis(50)).await;
			Ticks += 1;
			let Next = if Ticks == 10 {
				Ticks = 0;
				Cx.background_executor().spawn(async move { Layout::monitor(layout.anchor) }).await
			} else {
				Some(layout)
			};
			if !Cx.update(|Cx| {
				if !current(Generation, Cx) {
					return false;
				}
				let ButtonDown = panel::any_button_down();
				let Dragging = Handle.update(Cx, |v, _, Cx| {
					if !ButtonDown && v.dragging() {
						v.end_drag(Cx);
					}
					v.dragging()
				}).unwrap_or(false);
				let S = Cx.global::<Session>();
				let Outside = !Dragging && ButtonDown && panel::cursor().is_some_and(|(X, Y)| !layout.rect.contains(X, Y));
				if Outside || !valid(S, Cx) || !fw_win::cliphist::panel_visible(Hwnd) {
					cancel(Cx);
					return false;
				}
				let Some(Next) = Next else {
					cancel(Cx);
					return false;
				};
				if !S.shared.renew_emoji(S.route) {
					cancel(Cx);
					return false;
				}
				if S.tab == Tab::Clipboard {
					let _ = Handle.update(Cx, |v, _, Cx| v.refresh_clipboard(Cx));
				}
				if Next != layout {
					if !panel::reposition(Hwnd, Next.rect) || Handle.update(Cx, |v, _, Cx| v.resize(Next, Cx)).is_err() {
						cancel(Cx);
						return false;
					}
					layout = Next;
					Cx.global_mut::<Session>().shown = Some(Next);
				}
				true
			}) {
				break;
			}
		}
	}).detach();
	true

}

pub(crate) fn settings_changed(Cx: &mut App) {
	if let Some(S) = Cx.try_global::<Session>() {
		if !valid(S, Cx) {
			cancel(Cx);
		} else if S.waiting_for_emoji && !keylayer::emoji_enabled(Cx) {
			Cx.global_mut::<Session>().waiting_for_emoji = false;
		}
	}
}

pub(crate) fn cancel(Cx: &mut App) {

	GENERATION.fetch_add(1, Ordering::AcqRel);
	if Cx.has_global::<Session>() {
		let S = Cx.remove_global::<Session>();
		if S.shown.is_some() {
			S.shared.set_emoji_session(0);
		}
	}
	hide(Cx);

}

fn hide(Cx: &mut App) {

	let Some(W) = Cx.try_global::<Popup>() else { return };
	let (Hwnd, Handle) = (W.hwnd, W.handle);
	if fw_win::cliphist::panel_visible(Hwnd) {
		panel::hide(Hwnd);
	}
	let _ = Handle.update(Cx, |v, _, Cx| v.hide(Cx));

}

pub(super) fn dismiss(Generation: u64, Cx: &mut App) {

	if !current(Generation, Cx) {
		return;
	}
	let S = Cx.remove_global::<Session>();
	S.shared.set_emoji_session(0);
	if !crate::settings::animations() {
		hide(Cx);
		return;
	}
	let Handle = Cx.global::<Popup>().handle;
	let _ = Handle.update(Cx, |v, _, Cx| v.closing(Cx));
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_millis(u64::from(panel::ANIM_MS))).await;
		Cx.update(|Cx| {
			if GENERATION.load(Ordering::Acquire) == Generation {
				hide(Cx);
			}
		});
	}).detach();

}

fn edits(Key: EmojiKey) -> bool {
	matches!(Key, EmojiKey::Text { .. } | EmojiKey::Backspace
		| EmojiKey::Edit(EmojiEdit::Cut | EmojiEdit::Paste | EmojiEdit::WordBackspace | EmojiEdit::Delete | EmojiEdit::WordDelete))
}

pub(crate) fn key(key: EmojiKey, session: u16, Cx: &mut App) {

	let Some(S) = Cx.try_global::<Session>() else { return };
	if S.shown.is_none() || S.route != session {
		return;
	}
	if !valid(S, Cx) {
		cancel(Cx);
		return;
	}
	let S = Cx.global_mut::<Session>();
	S.waiting_for_emoji = false;
	if S.input.try_send((session, key)).is_err() {
		cancel(Cx);
	} else if edits(key) {
		S.pending_edits += 1;
	}

}

pub(super) enum Choice {
	Text(String, Option<usize>),
	Clipboard(u64),
}

const PASTE_SETTLE: Duration = Duration::from_millis(50);

struct PasteJob {
	generation: u64,
	layout: Layout,
	target: isize,
	owner: isize,
	choice: Choice,
	history: Option<History>,
}

struct PasteQueue(mpsc::UnboundedSender<PasteJob>);

impl Global for PasteQueue {}

fn should_dismiss_after_choice(StayOpen: bool, choice: &Choice) -> bool {
	!StayOpen || !matches!(choice, Choice::Text(..))
}

fn paste_queue(Cx: &mut App) -> mpsc::UnboundedSender<PasteJob> {

	if let Some(Q) = Cx.try_global::<PasteQueue>() {
		return Q.0.clone();
	}
	let (Tx, mut Rx) = mpsc::unbounded::<PasteJob>();
	Cx.set_global(PasteQueue(Tx.clone()));
	Cx.spawn(async move |Cx| {
		let mut LastPaste: Option<Instant> = None;
		let mut RefusedGeneration: Option<u64> = None;
		while let Some(Job) = Rx.next().await {
			if RefusedGeneration == Some(Job.generation) {
				continue;
			}
			if let Some(Prev) = LastPaste
				&& let Some(Wait) = PASTE_SETTLE.checked_sub(Prev.elapsed())
			{
				Cx.background_executor().timer(Wait).await;
				if RefusedGeneration == Some(Job.generation) {
					continue;
				}
			}
			let Task = Cx.update(|Cx| match Job.choice {
				Choice::Clipboard(Id) => clip_panel::paste_entry(Id, Job.target, Cx),
				Choice::Text(Text, Id) => {
					let Listener = clip_panel::listener(Cx);
					let (Target, Owner, history) = (Job.target, Job.owner, Job.history);
					Some(Cx.background_executor().spawn(async move {
						paste::paste_text_with(Text, Target, Owner, Listener.as_deref(), || {
							if let Some(Id) = Id && let Some(history) = history { history.pick(Id); }
						})
					}))
				}
			});
			let Some(Task) = Task else { continue };
			let Result = Task.await;
			LastPaste = Some(Instant::now());
			if let Some(Note) = clip_panel::note_for(Result) {
				RefusedGeneration = Some(Job.generation);
				Cx.update(|Cx| show_paste_note(Job.generation, Job.layout, Note, Cx));
			}
		}
	}).detach();
	Tx

}

fn show_paste_note(Generation: u64, layout: Layout, Note: &'static str, Cx: &mut App) {

	if GENERATION.load(Ordering::Acquire) != Generation { return; }
	cancel(Cx);
	let Generation = GENERATION.load(Ordering::Acquire);
	let Some((Handle, Hwnd)) = window_for(layout, Cx) else { return };
	let mut Rect = layout.rect;
	Rect.bottom = Rect.top + (72. * layout.scale).round() as i32;
	if !panel::show_at(Hwnd, Rect) { return; }
	let _ = Handle.update(Cx, |v, Window, Cx| v.note(Note, Hwnd, Window, Cx));
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_secs(3)).await;
		Cx.update(|Cx| {
			if GENERATION.load(Ordering::Acquire) == Generation { hide(Cx); }
		});
	}).detach();

}

pub(super) fn choose(Generation: u64, tab: Tab, choice: Choice, Cx: &mut App) {

	if !current(Generation, Cx) { return; }
	let S = Cx.global::<Session>();
	let Some(layout) = S.shown else { return };
	if S.pending_edits != 0 || S.tab != tab { return; }
	if !valid(S, Cx) {
		cancel(Cx);
		return;
	}
	let (Target, Owner) = (S.target, Cx.global::<Popup>().hwnd);
	let StayOpen = Cx.global::<Settings>().emoji_panel_stay_open;
	if should_dismiss_after_choice(StayOpen, &choice) {
		dismiss(Generation, Cx);
	}
	let history = matches!(choice, Choice::Text(..)).then(|| Cx.global::<History>().clone());
	let _ = paste_queue(Cx).unbounded_send(PasteJob { generation: Generation, layout, target: Target, owner: Owner, choice, history });

}

pub(super) fn settings(Generation: u64, Cx: &mut App) {
	if current(Generation, Cx) && Cx.global::<Session>().tab == Tab::Clipboard {
		let Page = if clip_panel::status(Cx) == clip_panel::Status::Unavailable { "dock/start" } else { "input/shortcuts" };
		cancel(Cx);
		crate::dock::actions::run_foldwick(vec![format!("--settings={Page}")]);
	}
}

#[cfg(test)]
mod tests {
	use super::{Choice, Press, Tab, View, press, request_windows, should_dismiss_after_choice, token};

	#[test]
	fn text_picks_stay_open_only_when_enabled_and_clipboard_always_closes() {

		let Emoji = Choice::Text("😀".into(), Some(1));
		let Symbol = Choice::Text("→".into(), None);
		let Clip = Choice::Clipboard(42);
		assert!(should_dismiss_after_choice(false, &Emoji));
		assert!(should_dismiss_after_choice(false, &Symbol));
		assert!(should_dismiss_after_choice(false, &Clip));
		assert!(!should_dismiss_after_choice(true, &Emoji));
		assert!(!should_dismiss_after_choice(true, &Symbol));
		assert!(should_dismiss_after_choice(true, &Clip));

	}

	#[test]
	fn shortcuts_toggle_the_visible_tab_only_when_owned() {
		for (view, tab, Other) in [(View::Emoji, Tab::Emoji, Tab::Clipboard), (View::Clipboard, Tab::Clipboard, Tab::Emoji)] {
			assert_eq!(press(None, view, true), Press::Open);
			assert_eq!(press(Some(tab), view, true), Press::Close);
			for Active in [Other, Tab::Symbols, Tab::Kaomoji] {
				assert_eq!(press(Some(Active), view, true), Press::Switch);
				assert_eq!(press(Some(Active), view, false), Press::Windows);
			}
		}
	}

	#[test]
	fn a_failed_open_falls_back_only_for_the_same_request_and_target() {

		assert!(request_windows(7, 7, 10, 10));
		assert!(request_windows(7, 7, 0, 0));
		assert!(!request_windows(7, 8, 10, 10));
		assert!(!request_windows(7, 7, 10, 11));
		assert!(!request_windows(7, 8, 0, 0));
		assert_ne!(token(65535), 0);
		assert_ne!(token(65535), token(65536));

	}
}

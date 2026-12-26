use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui::*;
use fw_win::dock::lang_hint::{self as rules, Anchor, SwitchWatch};
use fw_win::dock::layout::Rect;
use fw_win::dock::panel as geo;

use super::host;
use super::look::{self, Tint};
use super::popup_win;

const LOOK_EVERY: Duration = Duration::from_millis(100);
const LOOK_IDLE: Duration = Duration::from_secs(5);
const ROUND: Duration = Duration::from_secs(10);
const FRAME: Duration = Duration::from_millis(16);

struct Made {
	handle: WindowHandle<HintView>,
	hwnd: isize,
}

struct HintHost {
	on: bool,
	looking: Arc<AtomicU64>,
	made: Option<Made>,
	shown: u64,
}

impl Global for HintHost {}

pub fn start(Cx: &mut App) {

	if !Cx.has_global::<HintHost>() {
		Cx.set_global(HintHost { on: false, looking: Arc::new(AtomicU64::new(0)), made: None, shown: 0 });
	}
	on_settings(Cx);

}

pub fn on_settings(Cx: &mut App) {

	let Want = Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_language_hint);
	let Some(H) = Cx.try_global::<HintHost>() else { return };
	if H.on == Want {
		return;
	}
	let H = Cx.global_mut::<HintHost>();
	H.on = Want;
	let Looking = H.looking.fetch_add(1, Ordering::AcqRel) + 1;
	let Live = H.looking.clone();
	if Want {
		watch(Looking, Live, Cx);
	} else {
		hide(Cx);
	}

}

pub fn window_ids(Cx: &App) -> Vec<WindowId> {
	Cx.try_global::<HintHost>().and_then(|H| H.made.as_ref().map(|M| M.handle.window_id())).into_iter().collect()
}

pub fn shutdown(Cx: &mut App) {

	if !Cx.has_global::<HintHost>() {
		return;
	}
	let Host = Cx.remove_global::<HintHost>();
	Host.looking.fetch_add(1, Ordering::AcqRel);
	if let Some(M) = Host.made {
		let _ = M.handle.update(Cx, |_, Window, _| Window.remove_window());
	}

}

fn still_looking(Looking: u64, Cx: &App) -> bool {
	Cx.try_global::<HintHost>().is_some_and(|H| H.on && H.looking.load(Ordering::Acquire) == Looking)
}

struct Seen {
	code: String,
	anchor: Anchor,
	monitor: fw_win::dock::MonitorInfo,
}

fn watch(Looking: u64, Live: Arc<AtomicU64>, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		let T0 = Instant::now();
		let mut Switches = SwitchWatch::new();
		loop {
			let (Timers, Live) = (Cx.background_executor().clone(), Live.clone());
			let (Back, Seen) = Cx
				.background_executor()
				.spawn(async move {
					let Began = Instant::now();
					loop {
						if Live.load(Ordering::Acquire) != Looking {
							return (Switches, None);
						}
						let Layouts = fw_win::inputlang::layouts().len();
						let Reading = if Layouts >= 2 { rules::read() } else { None };
						if let Some(Layout) = Switches.see(T0.elapsed().as_millis() as u64, Layouts, Reading) {
							let Seen = Reading.and_then(|R| locate(R.window, fw_win::inputlang::code(Layout)));
							return (Switches, Seen);
						}
						if Began.elapsed() >= ROUND {
							return (Switches, None);
						}
						Timers.timer(if Layouts >= 2 { LOOK_EVERY } else { LOOK_IDLE }).await;
					}
				})
				.await;
			Switches = Back;
			let GoOn = Cx.update(|Cx| {
				if !still_looking(Looking, Cx) {
					return false;
				}
				if let Some(Seen) = Seen {
					show(Seen, Cx);
				}
				true
			});
			if !GoOn {
				break;
			}
		}
	})
	.detach();
}

fn locate(Window: isize, Code: String) -> Option<Seen> {

	if Code.is_empty() {
		return None;
	}
	let Anchor = rules::caret(Window).map(Anchor::Caret).or_else(|| geo::cursor().map(|(X, Y)| Anchor::Pointer(X, Y)))?;
	let (X, Y) = Anchor.point();
	let Monitor = rules::monitor_at(X, Y)?;
	Some(Seen { code: Code, anchor: Anchor, monitor: Monitor })

}

fn ensure_window(Near: Rect, Scale: f32, Cx: &mut App) -> Option<(WindowHandle<HintView>, isize)> {

	if let Some(M) = Cx.try_global::<HintHost>().and_then(|H| H.made.as_ref()) {
		return Some((M.handle, M.hwnd));
	}
	let Display = Cx.primary_display().map(|D| D.id());
	let Handle = popup_win::open_hidden(rules::size("ENG"), Display, Near, Scale, hide, |_, _| HintView::default(), Cx)?;
	let Hwnd = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).ok().filter(|H| *H != 0)?;
	if let Err(E) = fw_win::dock::island::make_click_through(Hwnd) {
		log::warn!("dock: the language sign's window could not be styled: {E:#}");
	}
	Cx.global_mut::<HintHost>().made = Some(Made { handle: Handle, hwnd: Hwnd });
	Some((Handle, Hwnd))

}

fn show(Seen: Seen, Cx: &mut App) {

	if host::any_fullscreen(Cx) {
		return;
	}
	let Scale = Seen.monitor.scale();
	let rect = rules::place(Seen.anchor, rules::size(&Seen.code), Scale, Seen.monitor.work);
	let Some((Handle, Hwnd)) = ensure_window(rect, Scale, Cx) else { return };
	let Dark = Cx.try_global::<look::Env>().is_none_or(|E| E.dark);
	let _ = Handle.update(Cx, |V, _, Cx| V.set(Seen.code, Dark, Cx));
	let Shown = {
		let H = Cx.global_mut::<HintHost>();
		H.shown += 1;
		H.shown
	};
	let Animate = crate::settings::animations();
	Cx.spawn(async move |Cx| {
		let _ = Handle.update(Cx, |_, Window, _| Window.refresh());
		Cx.background_executor().timer(FRAME).await;
		if !Cx.update(|Cx| is_showing(Shown, Cx)) {
			return;
		}
		geo::show_at(Hwnd, rect);
		if fw_win::dock::island::rect(Hwnd) != Some(rect) {
			geo::show_at(Hwnd, rect);
		}
		let Began = Instant::now();
		Cx.background_executor().timer(Duration::from_millis(rules::HOLD_MS)).await;
		loop {
			let Opacity = rules::opacity_at(Began.elapsed().as_millis() as u64, Animate);
			let Going = Cx.update(|Cx| {
				if !is_showing(Shown, Cx) {
					return false;
				}
				match Opacity {
					Some(O) => {
						let _ = Handle.update(Cx, |V, _, Cx| V.fade(O, Cx));
						true
					}
					None => false,
				}
			});
			if !Going {
				break;
			}
			Cx.background_executor().timer(FRAME).await;
		}
		if Cx.update(|Cx| is_showing(Shown, Cx)) {
			geo::hide(Hwnd);
			Cx.update(|Cx| {
				let _ = Handle.update(Cx, |V, _, Cx| V.clear(Cx));
			});
		}
	})
	.detach();

}

fn is_showing(Shown: u64, Cx: &App) -> bool {
	Cx.try_global::<HintHost>().is_some_and(|H| H.on && H.shown == Shown)
}

fn hide(Cx: &mut App) {

	let Some(H) = Cx.try_global::<HintHost>() else { return };
	let Some(M) = H.made.as_ref() else { return };
	let (Handle, Hwnd) = (M.handle, M.hwnd);
	Cx.global_mut::<HintHost>().shown += 1;
	Cx.spawn(async move |Cx| {
		geo::hide(Hwnd);
		Cx.update(|Cx| {
			let _ = Handle.update(Cx, |V, _, Cx| V.clear(Cx));
		});
	})
	.detach();

}

fn plate(Dark: bool) -> Tint {
	if Dark { Tint::new(0x1C1C1E, 0.94) } else { Tint::new(0xF5F5F7, 0.96) }
}

#[derive(Default)]
pub struct HintView {
	code: SharedString,
	dark: bool,
	opacity: f32,
}

impl HintView {
	fn set(&mut self, Code: String, Dark: bool, Cx: &mut Context<Self>) {

		self.code = Code.into();
		self.dark = Dark;
		self.opacity = 1.0;
		Cx.notify();

	}

	fn fade(&mut self, Opacity: f32, Cx: &mut Context<Self>) {

		self.opacity = Opacity;
		Cx.notify();

	}

	fn clear(&mut self, Cx: &mut Context<Self>) {

		self.code = SharedString::default();
		Cx.notify();

	}
}

impl Render for HintView {
	fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {

		if self.code.is_empty() {
			return div().size_full().into_any_element();
		}
		div()
			.size_full()
			.opacity(self.opacity)
			.flex()
			.items_center()
			.justify_center()
			.rounded(px(7.))
			.border_1()
			.border_color(look::separator(self.dark).hsla())
			.bg(plate(self.dark).hsla())
			.text_color(look::text(self.dark).hsla())
			.text_size(px(rules::TEXT))
			.font_weight(gpui::FontWeight::SEMIBOLD)
			.child(self.code.clone())
			.into_any_element()

	}
}

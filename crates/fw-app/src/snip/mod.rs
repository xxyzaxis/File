mod finish;
mod notice;
mod overlay;
pub mod plan;
mod toolbar;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gpui::*;
use fw_core::desktop::geom::Rect;
use fw_win::desktop::monitors::MonitorInfo;
use fw_win::snip::capture::Captured;
use fw_win::snip::escape::EscapeGrab;
use fw_win::snip::geom::Monitor;
use fw_win::snip::model::Model;

use crate::settings::Settings;
use crate::t;
use finish::Source;
use notice::NoticeView;
use overlay::OverlayView;
use toolbar::ToolbarView;

pub const ARG: &str = "--snip";

pub fn is_arg(First: Option<&str>) -> bool {
	First == Some(ARG)
}

static CAPTURING: AtomicBool = AtomicBool::new(false);
static WORKING: AtomicUsize = AtomicUsize::new(0);
static STANDALONE: AtomicBool = AtomicBool::new(false);

pub struct State {
	pub model: Model,
	pub sources: Vec<Source>,
}

struct Session {
	state: Entity<State>,
	overlays: Vec<WindowHandle<OverlayView>>,
	toolbar: Option<WindowHandle<ToolbarView>>,
	_tasks: Vec<Task<()>>,
	_escape: Option<EscapeGrab>,
}

impl Global for Session {}

struct NoticeHost {
	handle: WindowHandle<NoticeView>,
}

impl Global for NoticeHost {}

pub fn going_on(Cx: &App) -> bool {
	!plan::nothing_left(CAPTURING.load(Ordering::Relaxed), WORKING.load(Ordering::Relaxed), Cx.has_global::<Session>(), Cx.has_global::<NoticeHost>())
}

fn ended(Cx: &mut App) {
	if STANDALONE.load(Ordering::Relaxed) && !going_on(Cx) {
		Cx.quit();
	}
}

fn work_begin() {
	WORKING.fetch_add(1, Ordering::Relaxed);
}

fn work_end(Cx: &mut App) {

	WORKING.fetch_sub(1, Ordering::Relaxed);
	ended(Cx);

}

pub fn hand_over() -> bool {

	if std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_some() {
		return false;
	}
	use fw_win::single_instance::{instance_name, send_to};
	send_to(crate::dock::control::APP, ARG) || send_to(&instance_name(), ARG)

}

pub fn run_standalone(Cx: &mut App) {

	STANDALONE.store(true, Ordering::Relaxed);
	if Cx.try_global::<Settings>().is_some_and(|s| s.hypersnip_snip) && hand_to_hypersnip() {
		Cx.quit();
		return;
	}
	start_own(Cx);
	ended(Cx);

}

pub fn set_backup_hotkey(On: bool, Cx: &mut App) {

	static WANT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
	let Want = if On { 2 } else { 1 };
	if WANT.swap(Want, std::sync::atomic::Ordering::Relaxed) == Want {
		return;
	}
	if On {
		static ROUTED: std::sync::Once = std::sync::Once::new();
		ROUTED.call_once(|| {
			let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
			fw_win::hotkey::set_third_handler(move || {
				let _ = Tx.unbounded_send(());
			});
			Cx.spawn(async move |Cx| {
				use futures::StreamExt;
				while Rx.next().await.is_some() {
					log::info!("win+shift+s: the registered hotkey answered (the keyboard hook did not see the chord)");
					Cx.update(start);
				}
			})
			.detach();
		});
	}
	let _ = std::thread::Builder::new().name("snip-hotkey".into()).spawn(move || {
		if let Err(E) = fw_win::hotkey::set_third(On.then_some("win-shift-s")) {
			log::warn!("win+shift+s could not be registered as a hotkey: {E:?}");
		}
	});

}

pub fn start_after(Wait: Duration, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Wait).await;
		Cx.update(start);
	})
	.detach();
}

static HANDING: AtomicBool = AtomicBool::new(false);

pub const HYPERSNIP_ADDON: &str = "hypersnip";

pub fn start(Cx: &mut App) {

	let Wanted = Cx.try_global::<Settings>().is_some_and(|s| s.hypersnip_snip);
	if !Wanted {
		return start_own(Cx);
	}
	if HANDING.swap(true, Ordering::Relaxed) {
		return;
	}
	Cx.spawn(async move |Cx| {
		let Handed = Cx.background_executor().spawn(async { hand_to_hypersnip() }).await;
		Cx.update(|Cx| {
			HANDING.store(false, Ordering::Relaxed);
			if !Handed {
				start_own(Cx);
			}
		});
	})
	.detach();

}

fn hand_to_hypersnip() -> bool {

	let Some(Exe) = crate::addons::program(HYPERSNIP_ADDON) else {
		log::warn!("snip: HyperSnip is not installed where foldwick looks ({:?}), the built-in snip runs", crate::addons::root());
		return false;
	};
	match std::process::Command::new(&Exe).arg("--snip").spawn() {
		Ok(_) => {
			log::info!("snip: handed to HyperSnip");
			true
		}
		Err(E) => {
			log::warn!("snip: HyperSnip did not start ({E}), the built-in snip runs");
			false
		}
	}

}

fn start_own(Cx: &mut App) {

	let HadSession = close_session(Cx).is_some();
	if busy_for_start(Cx) {
		log::info!("snip: one is already going on");
		return;
	}
	let Settle = Cx.has_global::<NoticeHost>() || HadSession;
	close_notice_window(Cx);
	CAPTURING.store(true, Ordering::Relaxed);
	let (Tx, Rx) = futures::channel::oneshot::channel();
	let Spawned = std::thread::Builder::new().name("fw-snip-capture".into()).spawn(move || {
		if Settle {
			std::thread::sleep(Duration::from_millis(90));
		}
		let _ = Tx.send(fw_win::snip::capture::capture_all());
	});
	if let Err(E) = Spawned {
		CAPTURING.store(false, Ordering::Relaxed);
		return fail(&format!("the capture thread could not be started: {E}"), &[], Cx);
	}
	Cx.spawn(async move |Cx| {
		let Timer = Cx.background_executor().timer(Duration::from_millis(plan::CAPTURE_MAX_MS));
		let Res = match futures::future::select(Rx, Timer).await {
			futures::future::Either::Left((R, _)) => Some(R),
			futures::future::Either::Right(_) => None,
		};
		Cx.update(|Cx| {
			CAPTURING.store(false, Ordering::Relaxed);
			match Res {
				Some(Ok(Ok(Captured))) => begin(Captured, Cx),
				Some(Ok(Err(E))) => fail(&format!("the screen could not be captured: {E}"), &[], Cx),
				Some(Err(_)) => fail("the capture thread ended without a picture", &[], Cx),
				None => fail("the capture did not finish in time", &[], Cx),
			}
		});
	})
	.detach();

}

fn fail(Why: &str, Monitors: &[Monitor], Cx: &mut App) {

	log::warn!("snip: {Why}");
	let Owned;
	let Monitors = if Monitors.is_empty() {
		Owned = fw_win::snip::capture::monitors();
		&Owned[..]
	} else {
		Monitors
	};
	if Monitors.is_empty() {
		return ended(Cx);
	}
	let On = plan::toolbar_monitor(fw_win::snip::place::cursor(), Monitors);
	open_notice(finish::Made::failed(Why), On, Monitors, Cx);

}

pub fn active(Cx: &App) -> bool {
	CAPTURING.load(Ordering::Relaxed) || Cx.has_global::<Session>()
}

fn busy_for_start(Cx: &App) -> bool {
	CAPTURING.load(Ordering::Relaxed) || WORKING.load(Ordering::Relaxed) > 0 || Cx.has_global::<Session>()
}

fn display_of(M: &Monitor, Infos: &[MonitorInfo], Cx: &App) -> Option<DisplayId> {

	let Info = Infos.iter().find(|I| I.rect == M.rect)?;
	Cx.displays()
		.into_iter()
		.find(|D| {
			let B = D.bounds();
			crate::shell::cover::is_same_display((f32::from(B.origin.x), f32::from(B.origin.y), f32::from(B.size.width), f32::from(B.size.height)), Info)
		})
		.map(|D| D.id())

}

fn hidden_popup(X: f32, Y: f32, W: f32, H: f32, Display: Option<DisplayId>, Background: WindowBackgroundAppearance) -> WindowOptions {
	WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(X), px(Y)), size(px(W), px(H))))),
		display_id: Display,
		titlebar: None,
		focus: false,
		show: false,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: Background,
		..Default::default()
	}
}

fn begin(Captured: Captured, Cx: &mut App) {

	let Captured { shot: Shot, monitors: Monitors, windows: Windows, took: Took } = Captured;
	log::info!("snip: {} monitor(s) captured in {} ms, {} window(s) listed", Monitors.len(), Took.as_millis(), Windows.len());
	let mut Sources = Vec::with_capacity(Shot.parts.len());
	for (rect, F) in Shot.parts {
		let Some(Source) = Source::from_frame(rect, F) else {
			return fail("a captured picture is not the size it says", &Monitors, Cx);
		};
		Sources.push(Source);
	}
	if Sources.len() != Monitors.len() {
		return fail(&format!("{} pictures for {} monitors", Sources.len(), Monitors.len()), &Monitors, Cx);
	}
	let Infos = fw_win::desktop::monitors::list();
	let Pointer = fw_win::snip::place::cursor();
	let On = plan::toolbar_monitor(Pointer, &Monitors);
	let State = Cx.new(|_| State { model: Model::new(Monitors.clone(), Windows), sources: Sources.clone() });

	let mut Overlays = Vec::new();
	let mut Placed: Vec<(isize, Rect)> = Vec::new();
	for (I, M) in Monitors.iter().enumerate() {
		let (X, Y, W, H) = crate::shell::cover::logical_bounds(M.rect, M.scale);
		let Opts = hidden_popup(X, Y, W, H, display_of(M, &Infos, Cx), WindowBackgroundAppearance::Opaque);
		let (St, Image) = (State.clone(), Sources[I].image.clone());
		match Cx.open_window_sync(Opts, move |_, Cx| Cx.new(|Cx| OverlayView::new(I, St, Image, Cx))) {
			Ok(H) => {
				if let Ok(Hwnd) = H.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)) {
					Placed.push((Hwnd, M.rect));
					Overlays.push(H);
				}
			}
			Err(E) => log::warn!("snip: a window for a monitor could not be made: {E:#}"),
		}
	}
	if Overlays.is_empty() {
		return fail("no overlay window could be made", &Monitors, Cx);
	}
	drop(Sources);

	let Bar = plan::toolbar_rect(&Monitors[On]);
	let (Bx, By, Bw, Bh) = crate::shell::cover::logical_bounds(Bar, Monitors[On].scale);
	let ToolbarHwndAndHandle = {
		let Opts = hidden_popup(Bx, By, Bw, Bh, display_of(&Monitors[On], &Infos, Cx), WindowBackgroundAppearance::Transparent);
		let St = State.clone();
		match Cx.open_window_sync(Opts, move |Window, Cx| Cx.new(|Cx| ToolbarView::new(St, Window, Cx))) {
			Ok(H) => H.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)).ok().map(|Hwnd| (Hwnd, H)),
			Err(E) => {
				log::warn!("snip: the toolbar could not be made: {E:#}");
				None
			}
		}
	};
	let Toolbar = ToolbarHwndAndHandle.as_ref().map(|(_, H)| *H);
	let ToolbarHwnd = ToolbarHwndAndHandle.map(|(Hwnd, _)| Hwnd);

	let Grab = EscapeGrab::start();
	if Grab.is_none() {
		log::warn!("snip: the Escape hook could not be installed; Escape cancels but also reaches the program underneath");
	}
	let Started = Instant::now();
	let Fg0 = fw_win::snip::place::foreground();
	let Fg0Ours = Fg0 != 0 && fw_win::snip::place::is_ours(Fg0);
	let mut Guard = plan::SessionWatch::new_with_ours(Fg0, Fg0Ours, fw_win::snip::place::screen_signature());
	let Esc = Cx.spawn(async move |Cx| {
		let mut Watch = plan::EscWatch::default();
		loop {
			Cx.background_executor().timer(Duration::from_millis(30)).await;
			let KeepGoing = Cx.update(|Cx| {
				if !Cx.has_global::<Session>() {
					return false;
				}
				let Pressed = if fw_win::snip::escape::active() { fw_win::snip::escape::take_pressed() } else { Watch.feed(fw_win::snip::place::escape_down()) };
				if Pressed {
					cancel(Cx);
					return false;
				}
				let Fg = fw_win::snip::place::foreground();
				let Ours = Fg != 0 && fw_win::snip::place::is_ours(Fg);
				let Dragging = Cx.try_global::<Session>().is_some_and(|s| s.state.read(Cx).model.dragging());
				if let Some(Why) = Guard.check_drag(Started.elapsed().as_millis() as u64, Fg, Ours, Dragging, fw_win::snip::place::screen_signature()) {
					log::info!("snip: ended by the watch: {Why:?}");
					cancel(Cx);
					return false;
				}
				true
			});
			if !KeepGoing {
				break;
			}
		}
	});
	Cx.set_global(Session { state: State, overlays: Overlays, toolbar: Toolbar, _tasks: vec![Esc], _escape: Grab });

	let BarHandle = Toolbar;
	Cx.spawn(async move |Cx| {
		let mut Shown = 0usize;
		for (Hwnd, rect) in Placed {
			if let Err(E) = fw_win::snip::place::prepare(Hwnd) {
				log::warn!("snip: {E:#}");
				continue;
			}
			if fw_win::snip::place::place(Hwnd, rect) {
				Shown += 1;
			} else {
				log::warn!("snip: Windows refused to place an overlay");
			}
		}
		if Shown == 0 {
			Cx.update(|Cx| {
				close_session(Cx);
				fail("no overlay window could be shown", &Monitors, Cx);
			});
			return;
		}
		if let (Some(Hwnd), Some(H)) = (ToolbarHwnd, BarHandle) {
			fw_win::snip::place::prepare_small(Hwnd);
			fw_win::snip::place::place_small(Hwnd, Bar);
			Cx.update(|Cx| {
				let _ = H.update(Cx, |V, _, Cx| V.start_glass(Cx));
			});
		}
	})
	.detach();

}

fn close_session(Cx: &mut App) -> Option<Session> {

	if !Cx.has_global::<Session>() {
		return None;
	}
	let s = Cx.remove_global::<Session>();
	for H in &s.overlays {
		let _ = H.update(Cx, |V, Window, _| {
			V.release_picture(Window);
			Window.remove_window();
		});
	}
	if let Some(H) = &s.toolbar {
		let _ = H.update(Cx, |V, Window, _| {
			V.release_glass();
			Window.remove_window();
		});
	}
	Some(s)

}

pub fn cancel(Cx: &mut App) {
	if close_session(Cx).is_some() {
		log::info!("snip: cancelled");
		ended(Cx);
	}
}

pub(crate) fn ui_font(Cx: &App) -> gpui::SharedString {
	Cx.global::<fw_ui::Theme>().font_family.clone()
}

fn take(Region: Rect, Cx: &mut App) {

	let Some(session) = close_session(Cx) else { return };
	let (Sources, Monitors) = {
		let St = session.state.read(Cx);
		(St.sources.clone(), St.model.monitors().to_vec())
	};
	drop(session);
	let On = plan::notice_monitor(&Region, &Monitors);
	let Autosave = Cx.try_global::<Settings>().is_some_and(|s| s.snip_autosave);
	if Cx.try_global::<Settings>().is_some_and(|s| s.snip_sound) {
		fw_win::sound::shutter();
	}
	work_begin();
	let (Tx, Rx) = futures::channel::oneshot::channel();
	let Spawned = std::thread::Builder::new().name("fw-snip-copy".into()).spawn(move || {
		let Made = finish::run(&Sources, Region, Autosave);
		drop(Sources);
		let _ = Tx.send(Made);
	});
	if let Err(E) = Spawned {
		fail(&format!("the copy thread could not be started: {E}"), &Monitors, Cx);
		return work_end(Cx);
	}
	Cx.spawn(async move |Cx| {
		let Made = Rx.await;
		Cx.update(|Cx| {
			WORKING.fetch_sub(1, Ordering::Relaxed);
			match Made {
				Ok(M) => open_notice(M, On, &Monitors, Cx),
				Err(_) => ended(Cx),
			}
		});
	})
	.detach();

}

fn open_notice(Made: finish::Made, On: usize, Monitors: &[Monitor], Cx: &mut App) {

	let Some(M) = Monitors.get(On) else { return ended(Cx) };
	let O: &plan::Outcome = &Made.outcome;
	log::info!("snip: copied {}, saved {}", O.copied.is_ok(), matches!(O.saved, Some(Ok(_))));
	let Infos = fw_win::desktop::monitors::list();
	let Work = Infos.iter().find(|I| I.rect == M.rect).map_or(M.rect, |I| I.work);
	let rect = plan::notice_rect(M, &Work);
	let (X, Y, W, H) = crate::shell::cover::logical_bounds(rect, M.scale);
	let Opts = hidden_popup(X, Y, W, H, display_of(M, &Infos, Cx), WindowBackgroundAppearance::Transparent);
	let Handle = match Cx.open_window_sync(Opts, move |Window, Cx| Cx.new(|Cx| NoticeView::new(Made, Window, Cx))) {
		Ok(H) => H,
		Err(E) => {
			log::warn!("snip: the notice could not be made: {E:#}");
			return ended(Cx);
		}
	};
	let Ok(Hwnd) = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)) else { return ended(Cx) };
	Cx.set_global(NoticeHost { handle: Handle });
	Cx.spawn(async move |Cx| {
		fw_win::snip::place::prepare_small(Hwnd);
		fw_win::snip::place::place_small(Hwnd, rect);
		Cx.update(|Cx| {
			if let Some(H) = Cx.try_global::<NoticeHost>().map(|N| N.handle) {
				let _ = H.update(Cx, |V, _, Cx| V.begin(Cx));
			}
		});
	})
	.detach();

}

fn close_notice_window(Cx: &mut App) {

	if !Cx.has_global::<NoticeHost>() {
		return;
	}
	let Host = Cx.remove_global::<NoticeHost>();
	let _ = Host.handle.update(Cx, |V, Window, _| {
		V.release_glass();
		Window.remove_window();
	});

}

fn close_notice(Cx: &mut App) {

	close_notice_window(Cx);
	ended(Cx);

}

pub fn settings_cards(P: &crate::theme::Palette, s: &Settings) -> Vec<AnyElement> {

	use fw_ui::IconName as L;
	vec![
		crate::settings_view::section(P, t!("Ekran alıntısı (foldwick'in kendi)")),
		crate::settings_spec::note_line(P, t!("Win+Shift+S onu yalnızca foldwick Windows kabuğuyken başlatır; öbür durumda denetim merkezindeki düğmeyi ya da foldwick.exe --snip'i kullanın."), false).into_any_element(),
		crate::settings_view::card(
			P,
			L::Scissors,
			t!("Her alıntıyı Resimler içindeki Ekran Görüntüleri klasörüne kaydet"),
			Some(t!("Kapalıyken alıntı yalnızca panoya kopyalanır; bildirimdeki Kaydet düğmesi onu elle kaydeder. Açıkken her alıntı ayrıca Ekran alıntısı YYYY-AA-GG SSddss.png adıyla kaydedilir.")),
			crate::settings_view::sw("snip-autosave", P, s.snip_autosave, |s, v| s.snip_autosave = v),
		),
		crate::settings_view::card(
			P,
			L::Camera,
			t!("Alıntı alınınca ses çal"),
			Some(t!("Bir alan seçip bırakınca kısa, yumuşak bir ses duyulur.")),
			crate::settings_view::sw("snip-sound", P, s.snip_sound, |s, v| s.snip_sound = v),
		),
	]

}

#[cfg(test)]
mod tests {
	use super::{Settings, WindowBackgroundAppearance, hidden_popup, is_arg};

	#[test]
	fn only_the_exact_argument_starts_the_standalone_snip() {

		assert!(is_arg(Some("--snip")));
		assert!(!is_arg(Some("--snip-x")));
		assert!(!is_arg(Some("C:\\snip")));
		assert!(!is_arg(None));

	}

	#[test]
	fn the_overlay_windows_are_made_hidden_and_never_take_the_focus() {

		let O = hidden_popup(1.0, 2.0, 300.0, 200.0, None, WindowBackgroundAppearance::Opaque);
		assert!(!O.show && !O.focus, "shown by `place` once placed, never focused");
		assert!(O.titlebar.is_none() && !O.is_movable && !O.is_resizable && !O.is_minimizable);

	}

	#[test]
	fn the_settings_card_is_off_by_default_and_changes_its_own_field() {

		let mut s = Settings::default();
		assert!(!s.snip_autosave, "nothing changes for a user who does not ask");
		assert!(s.snip_sound, "the snip sound is on until turned off");
		s.snip_autosave = true;
		let Json = serde_json::to_value(&s).unwrap();
		assert_eq!(Json["snip_autosave"], true);

	}
}

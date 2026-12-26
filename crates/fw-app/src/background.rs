use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui::*;

use crate::status_center::{OpPhase, Ops};
use crate::t;

static QUITTING: AtomicBool = AtomicBool::new(false);
static TRAY_ON: AtomicBool = AtomicBool::new(false);
static PROMOTABLE_PRIMARY: AtomicBool = AtomicBool::new(false);
static MAIN_SERVICES_ACTIVE: AtomicBool = AtomicBool::new(false);

const NOTIFY_AFTER: Duration = Duration::from_secs(10);

pub const START_ARG: &str = "--background";

pub fn quitting() -> bool {
	QUITTING.load(Ordering::Relaxed)
}

fn labels() -> fw_win::tray::Labels {
	fw_win::tray::Labels {
		tooltip: "foldwick".into(),
		open: t!("foldwick'i aç").into(),
		new_window: t!("Yeni pencere").into(),
		settings: t!("Ayarlar").into(),
		quit: t!("Çıkış").into(),
	}
}

pub static DIRECTLOOK_PROCESS: AtomicBool = AtomicBool::new(false);

pub static DOCK_PROCESS: AtomicBool = AtomicBool::new(false);

pub static ONE_SHOT_PROCESS: AtomicBool = AtomicBool::new(false);

pub fn side_process() -> bool {
	DIRECTLOOK_PROCESS.load(Ordering::Relaxed) || DOCK_PROCESS.load(Ordering::Relaxed)
}

pub fn one_shot() -> bool {
	ONE_SHOT_PROCESS.load(Ordering::Relaxed)
}

pub fn allow_main_services_promotion(Allow: bool) {
	PROMOTABLE_PRIMARY.store(Allow, Ordering::Relaxed);
}

pub fn try_activate_main_services() -> bool {
	PROMOTABLE_PRIMARY.load(Ordering::Relaxed) && !MAIN_SERVICES_ACTIVE.swap(true, Ordering::AcqRel)
}

pub(crate) fn explorer_catch_allowed(Side: bool, IsPick: bool, MainActive: bool) -> bool {
	!Side && (!IsPick || MainActive)
}

pub(crate) fn should_activate_main_services_at_start(IsPick: bool, QuickSearch: bool) -> bool {
	!IsPick && !QuickSearch
}

pub fn sync_explorer_catch(On: bool) {

	let IsPick = std::env::args().nth(1).as_deref() == Some("--pick");
	if !explorer_catch_allowed(side_process() || one_shot(), IsPick, MAIN_SERVICES_ACTIVE.load(Ordering::Relaxed)) {
		return;
	}
	fw_win::explorer_catch::set(On, |C| {
		if let Ok(Exe) = std::env::current_exe() {
			if let Err(E) = std::process::Command::new(Exe).args(fw_win::explorer_catch::args_for(&C)).spawn() {
				log::warn!("explorer catch: {E}");
			}
		}
	});

}

pub(crate) fn tray_icon_visible(RunInBackground: bool, HideTrayIcon: bool, Side: bool) -> bool {
	!Side && RunInBackground && !HideTrayIcon
}

pub fn sync_tray(RunInBackground: bool, HideTrayIcon: bool) {

	if side_process() || one_shot() {
		return;
	}
	let On = tray_icon_visible(RunInBackground, HideTrayIcon, false);
	if TRAY_ON.swap(On, Ordering::Relaxed) == On {
		return;
	}
	if On {
		fw_win::tray::show(labels());
	} else {
		fw_win::tray::hide();
	}
	thread_local! {
		static HERE: std::cell::RefCell<Option<fw_win::single_instance::Presence>> = const { std::cell::RefCell::new(None) };
	}
	HERE.with(|H| *H.borrow_mut() = On.then(|| fw_win::single_instance::announce(&tray_sign())).flatten());
	if On {
		std::thread::spawn(|| {
			let _ = fw_win::single_instance::send_to(&crate::look::ipc::app_name(), &crate::look::ipc::Msg::Reload.encode());
		});
	}

}

pub fn tray_sign() -> String {
	format!("{}-tray", fw_win::single_instance::instance_name())
}

pub fn init(Cx: &mut App) {

	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<fw_win::tray::TrayEvent>();
	fw_win::tray::set_handler(move |E| {
		let _ = Tx.unbounded_send(E);
	});
	Cx.spawn(async move |Cx| {
		use futures::StreamExt;
		while let Some(E) = Rx.next().await {
			Cx.update(|Cx| on_tray(E, Cx));
		}
	})
	.detach();

}

fn on_tray(E: fw_win::tray::TrayEvent, Cx: &mut App) {

	use fw_win::tray::TrayEvent;
	match E {
		TrayEvent::Open => {
			if !crate::workspace::bring_forward_open_window(Cx) {
				match crate::workspace::main_windows(Cx).into_iter().next() {
					Some(W) => {
						let _ = W.update(Cx, |_, Window, _| Window.activate_window());
					}
					None => crate::open_main_window(None, None, None, Cx),
				}
			}
		}
		TrayEvent::NewWindow => {
			let Start = crate::workspace::untargeted_launch_tab(Cx.global::<crate::settings::Settings>());
			crate::open_main_window(Some(Start), None, None, Cx);
		}
		TrayEvent::Settings => {
			crate::workspace::show_settings(Cx);
		}
		TrayEvent::Quit => quit_all(Cx),
	}

}

pub fn quit_all(Cx: &mut App) {

	#[cfg(windows)]
	if crate::hyperdrive::mount::defer(crate::hyperdrive::mount::End::Quit, Cx) { return; }
	QUITTING.store(true, Ordering::Relaxed);
	if fw_win::engine_guard::shell_present() {
		crate::dock::control::stop_now();
	}
	if !crate::look::config::LookSettings::load().stays_alone() {
		fw_win::single_instance::send_to(&crate::look::ipc::app_name(), &crate::look::ipc::Msg::Quit.encode());
	}
	crate::workspace::hide_all_windows(Cx);
	crate::workspace::save_all_sessions(Cx);
	let Windows = Cx.windows();
	if !crate::workspace::any_main_window(Cx) {
		crate::quit_when_idle(Cx);
	}
	for W in Windows {
		let _ = W.update(Cx, |_, Window, _| Window.remove_window());
	}

}

pub fn op_finished(Ops: &Entity<Ops>, Id: u64, Cx: &mut App) {

	let (Notify, Sound) = {
		let S = Cx.global::<crate::settings::Settings>();
		(S.notify_long_ops, S.sound_long_ops)
	};
	if !Notify && !Sound {
		return;
	}
	let Some((Title, Phase, Took)) = Ops.read(Cx).summary(Id) else { return };
	if Took < NOTIFY_AFTER {
		return;
	}
	let Toast = Notify && !fw_win::window::app_in_front();
	if Sound && !Toast {
		match Phase {
			OpPhase::Done => fw_win::sound::notify(),
			OpPhase::Failed(_) => fw_win::sound::error(),
			OpPhase::Cancelled | OpPhase::Running => {}
		}
	}
	if !Toast {
		return;
	}
	let (Head, Body) = match Phase {
		OpPhase::Done => (t!("İşlem tamamlandı"), Title),
		OpPhase::Failed(E) => (t!("İşlem başarısız oldu"), format!("{Title}\n{E}")),
		OpPhase::Cancelled | OpPhase::Running => return,
	};
	fw_win::tray::notify(Head, &Body);

}

#[cfg(test)]
mod tests {
	use super::{explorer_catch_allowed, should_activate_main_services_at_start, tray_icon_visible};

	#[test]
	fn tray_icon_visibility_respects_background_hide_setting_and_side_process() {

		assert!(tray_icon_visible(true, false, false));
		assert!(!tray_icon_visible(true, true, false));
		assert!(!tray_icon_visible(false, false, false));
		assert!(!tray_icon_visible(false, true, false));
		assert!(!tray_icon_visible(true, false, true));
		assert!(!tray_icon_visible(true, true, true));

	}

	#[test]
	fn explorer_catch_skips_side_and_unpromoted_pick_but_runs_when_promoted() {

		assert!(explorer_catch_allowed(false, false, false));
		assert!(explorer_catch_allowed(false, false, true));
		assert!(!explorer_catch_allowed(false, true, false));
		assert!(explorer_catch_allowed(false, true, true));
		assert!(!explorer_catch_allowed(true, false, true));
		assert!(!explorer_catch_allowed(true, true, true));

	}

	#[test]
	fn pick_and_quick_search_defer_services_even_when_the_tray_is_enabled() {

		assert!(should_activate_main_services_at_start(false, false));
		assert!(!should_activate_main_services_at_start(true, false));
		assert!(!should_activate_main_services_at_start(false, true));

	}
}

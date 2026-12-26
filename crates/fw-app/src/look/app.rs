use crate::settings::SettingsExt as _;
#[cfg(target_os = "linux")]
use crate::gpui_platform_windows;
use gpui::*;

use super::config::LookSettings;
use super::ipc::{Msg, ToApp, app_name};
use super::{LookManager, ShowOpts, ToggleAction};

pub fn parse_args(Args: &[&str]) -> Msg {
	match Args.first().copied() {
		Some("--msg") => Args.get(1).and_then(|M| Msg::decode(M)).unwrap_or(Msg::Wake),
		Some("--look") => match super::system::parse_look_args(Args) {
			Some((P, O)) => Msg::Show(P, O),
			None => Msg::Wake,
		},
		Some(P) if !P.starts_with("--") => Msg::Show(P.into(), ShowOpts::default()),
		_ => Msg::Wake,
	}
}

fn tray_labels() -> fw_win::tray::Labels {
	fw_win::tray::Labels {
		tooltip: "DirectLook".into(),
		open: crate::t!("DirectLook ayarları").into(),
		new_window: String::new(),
		settings: String::new(),
		quit: crate::t!("Çıkış").into(),
	}
}

pub(crate) fn step(Forward: bool) {
	std::thread::spawn(move || {
		let _ = fw_win::single_instance::send_to(&fw_win::single_instance::instance_name(), &ToApp::Step(Forward).encode());
	});
}

pub(crate) fn delete(Path: std::path::PathBuf, Permanently: bool) {

	fw_win::look::win::allow_any_foreground();
	std::thread::spawn(move || {
		let _ = fw_win::single_instance::send_to(&fw_win::single_instance::instance_name(), &ToApp::Delete(Path, Permanently).encode());
	});

}

fn open_settings() {
	std::thread::spawn(|| {
		if fw_win::single_instance::send_to(&fw_win::single_instance::instance_name(), &ToApp::OpenSettings.encode()) {
			return;
		}
		if let Ok(Me) = std::env::current_exe() {
			let _ = std::process::Command::new(Me.with_file_name("foldwick.exe")).arg("--settings=preview/directlook").spawn();
		}
	});
}

fn tray_wanted(OwnSetting: bool, AppHasIcon: bool) -> bool {
	OwnSetting && !AppHasIcon
}

static AGAIN: std::sync::OnceLock<futures::channel::mpsc::UnboundedSender<Msg>> = std::sync::OnceLock::new();

#[derive(Default)]
struct PngSaves {
	pending: usize,
	quit_requested: bool,
}

impl Global for PngSaves {}

impl PngSaves {
	fn request_quit(&mut self) -> bool {

		self.quit_requested = self.pending != 0;
		!self.quit_requested

	}

	fn finish(&mut self) -> bool {

		self.pending -= 1;
		self.pending == 0 && std::mem::take(&mut self.quit_requested)

	}
}

pub(super) fn png_save_started(Cx: &mut App) {
	Cx.default_global::<PngSaves>().pending += 1;
}

pub(super) fn png_save_finished(Cx: &mut App) {
	if Cx.default_global::<PngSaves>().finish() {
		quit(Cx);
	}
}

fn quit(Cx: &mut App) {

	fw_win::tray::hide();
	Cx.quit();

}

fn sync_tray(Cx: &App) {

	let Sign = crate::background::tray_sign();
	let AppHasIcon = fw_win::single_instance::is_announced(&Sign);
	if tray_wanted(Cx.global::<LookSettings>().look_tray_icon, AppHasIcon) {
		fw_win::tray::show(tray_labels());
	} else {
		fw_win::tray::hide();
	}
	if AppHasIcon {
		static WAITING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
		if !WAITING.swap(true, std::sync::atomic::Ordering::AcqRel) {
			std::thread::spawn(move || {
				fw_win::single_instance::wait_until_gone(&Sign);
				std::thread::sleep(std::time::Duration::from_millis(300));
				WAITING.store(false, std::sync::atomic::Ordering::Release);
				if let Some(Tx) = AGAIN.get() {
					let _ = Tx.unbounded_send(Msg::TrayAgain);
				}
			});
		}
	}

}

fn handle(Msg: Msg, Cx: &mut App) {
	match Msg {
		Msg::Show(P, O) => LookManager::show(P, O, Cx),
		Msg::Toggle(P) => match LookManager::toggle_action_for(Cx) {
			ToggleAction::Close => LookManager::close(Cx),
			ToggleAction::Open | ToggleAction::Raise => {
				super::system::app_source(Cx);
				super::system::show_filtered(P, ShowOpts::default(), Cx);
			}
		},
		Msg::Follow(P) => {
			if LookManager::is_visible(Cx) {
				super::system::follow(P, Cx);
			}
		}
		Msg::Compare(A, B) => {
			super::system::app_source(Cx);
			LookManager::compare(A, B, Cx);
		}
		Msg::Close => LookManager::close(Cx),
		Msg::AfterDelete(Some(P)) if super::system::allowed(&P, Cx) => LookManager::show_after_delete(P, Cx),
		Msg::AfterDelete(_) => LookManager::close(Cx),
		Msg::Reload => {
			Cx.set_global(LookSettings::load());
			let Settings = crate::settings::Settings::load();
			let Changed = crate::settings::window_theme_changed(Cx.global::<crate::settings::Settings>(), &Settings);
			Cx.set_global(Settings);
			if Changed {
				crate::settings::apply_window_theme(Cx);
				Cx.refresh_windows();
			}
			sync_tray(Cx);
		}
		Msg::Quit => {
			if Cx.default_global::<PngSaves>().request_quit() {
				quit(Cx);
			} else {
				log::debug!("look: waiting for pending PNG saves before quitting");
			}
		}
		Msg::Wake => {}
		Msg::TrayAgain => sync_tray(Cx),
		Msg::ParentGone => {
			if !Cx.global::<LookSettings>().stays_alone() && !LookManager::is_visible(Cx) {
				log::info!("look: the foldwick that started DirectLook has ended, and nothing else needs it: leaving");
				handle(Msg::Quit, Cx);
			}
		}
	}
}

fn watch_parent(Args: &[String], Tx: futures::channel::mpsc::UnboundedSender<Msg>) {

	let Some(Pid) = parent_of(Args) else { return };
	let _ = std::thread::Builder::new().name("look-parent".into()).spawn(move || {
		fw_win::single_instance::wait_for_process(Pid);
		let _ = Tx.unbounded_send(Msg::ParentGone);
	});

}

fn parent_of(Args: &[String]) -> Option<u32> {

	let At = Args.iter().position(|A| A == super::ipc::PARENT_ARG)?;
	Args.get(At + 1)?.parse().ok()

}

pub const DISPATCH_ARG: &str = "--directlook";

pub fn main() {

	fw_win::ownfolder::leave();
	crate::install_panic_log();
	fw_win::fp_guard::install();
	fw_win::shell::suppress_critical_error_dialogs();
	fw_win::thumbs::keep_gdiplus_alive();
	env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn"))
		.target(env_logger::Target::Pipe(Box::new(crate::logfile::Tee::new())))
		.format_timestamp_millis()
		.init();
	crate::background::DIRECTLOOK_PROCESS.store(true, std::sync::atomic::Ordering::Relaxed);

	fw_win::tray::set_icon_resource(2);
	let Raw: Vec<String> = std::env::args().skip(1).skip_while(|A| A == DISPATCH_ARG).collect();
	let First = parse_args(&Raw.iter().map(String::as_str).collect::<Vec<_>>());
	let _instance = match fw_win::single_instance::acquire_app(&app_name(), &First.encode()) {
		fw_win::single_instance::Role::Forwarded => return,
		fw_win::single_instance::Role::Primary(G) => G,
	};
	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<Msg>();
	let _ = AGAIN.set(Tx.clone());
	watch_parent(&Raw, Tx.clone());
	{
		let Tx = Tx.clone();
		fw_win::single_instance::serve_app(&app_name(), move |M| {
			if let Some(Msg) = Msg::decode(&M) {
				let _ = Tx.unbounded_send(Msg);
			}
		});
	}
	let (TrayTx, mut TrayRx) = futures::channel::mpsc::unbounded::<fw_win::tray::TrayEvent>();
	fw_win::tray::set_handler(move |E| {
		let _ = TrayTx.unbounded_send(E);
	});

	crate::fast_start::before_app(false);
	gpui_platform_windows::hybrid::set_mode(crate::settings::start_renderer_mode(false));
	crate::run_ui(fw_ui::Interface::Viewer, move |Cx| {
		Cx.set_global(crate::settings::Settings::load());
		if !fw_win::encoding::user_locale_is_turkish() {
			fw_core::textload::set_locale_hint(None);
		}
		crate::settings::apply_window_theme(Cx);
		crate::theme::follow_system_accent(Cx);
		Cx.set_global(LookSettings::load());
		sync_tray(Cx);
		Cx.set_quit_mode(QuitMode::Explicit);
		{
			let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<(char, std::sync::mpsc::Sender<()>)>();
			fw_win::removal::start(move |Letter, Ack| {
				let _ = Tx.unbounded_send((Letter, Ack));
			});
			Cx.spawn(async move |Cx| {
				use futures::StreamExt;
				while let Some((Letter, Ack)) = Rx.next().await {
					Cx.update(|Cx| LookManager::release_drive(Letter, Cx));
					let _ = Ack.send(());
				}
			})
			.detach();
		}
		Cx.on_window_closed(|Cx, _| {
			if !LookManager::is_visible(Cx) {
				let Stays = Cx.global::<LookSettings>().stays_alone();
				std::thread::spawn(move || {
					let Told = fw_win::single_instance::send_to(&fw_win::single_instance::instance_name(), &ToApp::LookClosed.encode());
					if !Told && !Stays && let Some(Tx) = AGAIN.get() {
						let _ = Tx.unbounded_send(Msg::Quit);
					}
				});
				Cx.spawn(async move |Cx| {
					Cx.background_executor().timer(std::time::Duration::from_secs(20)).await;
					if !Cx.update(LookManager::is_visible) {
						fw_win::memory::trim_working_set();
					}
				})
				.detach();
			}
		})
		.detach();
		super::system::sync(Cx);
		Cx.observe_global::<LookSettings>(|Cx| {
			super::system::sync(Cx);
			sync_tray(Cx);
		})
		.detach();
		handle(First.clone(), Cx);
		Cx.spawn(async move |Cx| {
			use futures::StreamExt;
			while let Some(M) = Rx.next().await {
				Cx.update(|Cx| handle(M, Cx));
			}
		})
		.detach();
		Cx.spawn(async move |Cx| {
			use futures::StreamExt;
			while let Some(E) = TrayRx.next().await {
				match E {
					fw_win::tray::TrayEvent::Quit => Cx.update(|Cx| handle(Msg::Quit, Cx)),
					_ => open_settings(),
				}
			}
		})
		.detach();
		drop(Tx);
	});

}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::{PngSaves, parent_of, parse_args};
	use crate::look::ShowOpts;
	use crate::look::ipc::Msg;

	#[test]
	fn the_parent_is_read_after_its_flag() {

		let Args = |V: &[&str]| V.iter().map(|S| S.to_string()).collect::<Vec<_>>();
		assert_eq!(parent_of(&Args(&["--background", "--parent", "4242"])), Some(4242));
		assert_eq!(parent_of(&Args(&["--msg", "x", "--parent", "7"])), Some(7));
		assert_eq!(parent_of(&Args(&["--background"])), None);
		assert_eq!(parent_of(&Args(&["--parent"])), None);
		assert_eq!(parse_args(&["--background", "--parent", "4242"]), Msg::Wake);

	}

	#[test]
	fn a_picker_quit_waits_for_every_pending_png_save() {

		let mut Saves = PngSaves { pending: 2, ..PngSaves::default() };
		assert!(!Saves.request_quit());
		assert!(!Saves.finish());
		assert!(Saves.finish());
		assert!(Saves.request_quit());

	}

	#[test]
	fn one_icon_in_the_notification_area_and_never_none() {

		use super::tray_wanted;
		assert!(tray_wanted(true, false), "foldwick has no icon (it quit, or background mode is off): ours is there");
		assert!(!tray_wanted(true, true), "foldwick's icon is there: not two");
		assert!(!tray_wanted(false, false) && !tray_wanted(false, true), "turned off in DirectLook's settings");

	}

	#[test]
	fn launch_arguments() {

		assert_eq!(parse_args(&["--background"]), Msg::Wake);
		assert_eq!(parse_args(&[]), Msg::Wake);
		let M = Msg::Toggle(PathBuf::from(r"C:\a.jpg"));
		assert_eq!(parse_args(&["--msg", &M.encode()]), M);
		assert_eq!(parse_args(&["--look", r"C:\x.mp4", "top"]), Msg::Show(PathBuf::from(r"C:\x.mp4"), ShowOpts { topmost: true, pin: false }));
		assert_eq!(parse_args(&[r"C:\y.png"]), Msg::Show(PathBuf::from(r"C:\y.png"), ShowOpts::default()));

	}
}

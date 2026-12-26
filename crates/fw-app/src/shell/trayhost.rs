use std::time::{Duration, Instant};

use crossbeam_channel::{RecvTimeoutError, Sender};
use gpui::*;
use fw_win::trayhost::{Counts, StallEvent, StallWatch, TrayHost, TrayHostConfig, TrayView};
use fw_win::tray_wire::rect::RectPacking;

use crate::dock::tray_feed::{self, Attachment};
use crate::settings::Settings;

pub const ENV_LOG_ONLY: &str = "FOLDWICK_TRAY_LOG_ONLY";
pub const ENV_RECT_PACKING: &str = "FOLDWICK_TRAY_RECT_PACKING";
pub const ENV_VISIBLE: &str = "FOLDWICK_TRAY_VISIBLE";
pub const ENV_NO_START_BROADCAST: &str = "FOLDWICK_TRAY_NO_START_BROADCAST";

const REPORT_EVERY: Duration = Duration::from_secs(30);
const REPORT_POLL: Duration = Duration::from_secs(5);

pub fn wanted(S: &Settings) -> bool {
	crate::dock::parts::runs(S, crate::dock::parts::Part::TrayHost)
}

pub fn log_only_from(Value: Option<&str>) -> bool {
	Value.map(str::trim) == Some("1")
}

pub fn visible_from(Value: Option<&str>) -> bool {
	Value.map(str::trim) == Some("1")
}

pub fn rect_packing_from(Value: Option<&str>) -> Option<RectPacking> {
	match Value.map(|V| V.trim().to_ascii_lowercase()).as_deref() {
		Some("axes") => Some(RectPacking::Axes),
		Some("corners") => Some(RectPacking::Corners),
		Some("off") => None,
		_ => Some(RectPacking::OriginSize),
	}
}

pub fn no_start_broadcast_from(Value: Option<&str>) -> bool {
	Value.map(str::trim) == Some("1")
}

pub fn config_from(LogOnly: Option<&str>, Packing: Option<&str>, Visible: Option<&str>, NoStartBroadcast: Option<&str>) -> TrayHostConfig {
	TrayHostConfig {
		log_only: log_only_from(LogOnly),
		rect_packing: rect_packing_from(Packing),
		visible: visible_from(Visible),
		broadcast_on_start: !no_start_broadcast_from(NoStartBroadcast),
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
	Start,
	Stop,
	Nothing,
}

pub fn decide(Want: bool, Running: bool) -> Action {
	match (Want, Running) {
		(true, false) => Action::Start,
		(false, true) => Action::Stop,
		_ => Action::Nothing,
	}
}

pub fn report_due(MessagesNow: u64, MessagesAtLastLine: u64, SinceLastLine: Duration) -> bool {
	MessagesNow != MessagesAtLastLine && SinceLastLine >= REPORT_EVERY
}

pub fn status_line(Counts: &Counts, Icons: usize, LogOnly: bool) -> String {
	format!("tray host: {}", counts_phrase(Counts, Icons, LogOnly))
}

fn counts_phrase(Counts: &Counts, Icons: usize, LogOnly: bool) -> String {
	format!("{} {}; {}", Icons, if LogOnly { "icons seen" } else { "icons held" }, Counts.summary())
}

struct TrayGlobal {
	feed: Attachment,
	host: TrayHost,
	view: TrayView,
	log_only: bool,
	quit: Sender<()>,
}

impl Global for TrayGlobal {}

pub fn on_settings(Cx: &mut App) {

	fw_win::dock::badges::set_enabled(Cx.try_global::<Settings>().is_some_and(|S| S.dock_app_badges));
	let Want = Cx.try_global::<Settings>().is_some_and(wanted);
	match decide(Want, Cx.has_global::<TrayGlobal>()) {
		Action::Start => start(Cx),
		Action::Stop => stop(Cx),
		Action::Nothing => {}
	}

}

pub fn stop(Cx: &mut App) {

	if !Cx.has_global::<TrayGlobal>() {
		return;
	}
	crate::dock::parts_status::note(crate::dock::parts::Part::TrayHost, None);
	let TrayGlobal { feed: Feed, host: mut Host, view: View, log_only: LogOnly, quit: Quit } = Cx.remove_global::<TrayGlobal>();
	drop(Quit);
	drop(Feed);
	let (Counts, Icons) = (View.counts(), View.icon_count());
	Host.stop();
	log::info!("tray host: stopped; {}", counts_phrase(&Counts, Icons, LogOnly));

}

pub fn view(Cx: &App) -> Option<TrayView> {
	Cx.try_global::<TrayGlobal>().map(|G| G.view.clone())
}

fn start(Cx: &mut App) {

	let Cfg = config_from(
		std::env::var(ENV_LOG_ONLY).ok().as_deref(),
		std::env::var(ENV_RECT_PACKING).ok().as_deref(),
		std::env::var(ENV_VISIBLE).ok().as_deref(),
		std::env::var(ENV_NO_START_BROADCAST).ok().as_deref(),
	);
	let LogOnly = Cfg.log_only;
	log::info!(
		"tray host: starting (log only: {}, rectangle answers: {}, window visible: {}, start broadcast: {})",
		if LogOnly { "yes" } else { "no" },
		if Cfg.rect_packing.is_some() { "ours" } else { "Explorer's" },
		if Cfg.visible { "yes" } else { "no" },
		if Cfg.broadcast_on_start { "yes" } else { "no" }
	);
	let Host = match TrayHost::start(Cfg) {
		Ok(H) => H,
		Err(E) => {
			log::warn!("tray host: could not start: {E}");
			crate::dock::parts_status::note(crate::dock::parts::Part::TrayHost, Some(crate::dock::parts::Why::NotStarted));
			return;
		}
	};
	crate::dock::parts_status::note(crate::dock::parts::Part::TrayHost, None);
	let View = Host.view();
	let Feed = tray_feed::attach(View.clone(), Host.events().clone());
	let (Quit, QuitRx) = crossbeam_channel::bounded::<()>(0);
	spawn_reporter(View.clone(), QuitRx, LogOnly);
	Cx.set_global(TrayGlobal { feed: Feed, host: Host, view: View, log_only: LogOnly, quit: Quit });

}

fn spawn_reporter(View: TrayView, Quit: crossbeam_channel::Receiver<()>, LogOnly: bool) {
	let _ = std::thread::Builder::new().name("fw-tray-report".into()).spawn(move || {
		let Began = Instant::now();
		let mut Watch = StallWatch::new(15u64);
		let mut LastLine = Instant::now();
		let mut MessagesThen = 0u64;
		while let Err(RecvTimeoutError::Timeout) = Quit.recv_timeout(REPORT_POLL) {
			match Watch.observe(View.heartbeat(), Began.elapsed().as_secs()) {
				Some(StallEvent::Stalled { secs: Secs }) => {
					log::error!("tray host: the host thread has not ticked for {Secs} s (stuck or very busy); its window can only go when it does or the process ends");
				}
				Some(StallEvent::Recovered { secs: Secs }) => {
					log::warn!("tray host: the host thread ticks again after {Secs} s");
				}
				None => {}
			}
			let Counts = View.counts();
			if report_due(Counts.messages, MessagesThen, LastLine.elapsed()) {
				log::info!("{}", status_line(&Counts, View.icon_count(), LogOnly));
				MessagesThen = Counts.messages;
				LastLine = Instant::now();
			}
		}
	});
}

#[cfg(test)]
mod tests {
	use super::{Action, REPORT_EVERY, Settings, config_from, decide, log_only_from, no_start_broadcast_from, rect_packing_from, report_due, status_line, visible_from, wanted};
	use fw_win::trayhost::Counts;
	use fw_win::tray_wire::rect::RectPacking;

	#[test]
	fn the_tray_host_comes_with_the_dock_switch_unless_its_own_value_holds_it_off() {

		assert!(!wanted(&Settings::default()), "the dock is off: no tray host");
		assert!(!wanted(&Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap()));
		let On = Settings { dock_enabled: true, ..Default::default() };
		let Text = toml::to_string(&On).unwrap();
		assert!(wanted(&Settings::parse_lenient_pub(&Text).unwrap()));
		assert!(!wanted(&Settings::parse_lenient_pub("dock_enabled = true\nshell_tray_host = false\n").unwrap()), "a false in the file holds it off");
		assert!(!wanted(&Settings::parse_lenient_pub("dock_enabled = true\nshell_tray_host = \"evet\"\n").unwrap()), "a wrong value holds the part off");

	}

	#[test]
	fn only_a_one_switches_the_log_only_and_visible_options_on() {
		for F in [log_only_from, visible_from, no_start_broadcast_from] {
			assert!(F(Some("1")));
			assert!(F(Some(" 1 ")));
			assert!(!F(Some("0")));
			assert!(!F(Some("true")));
			assert!(!F(Some("")));
			assert!(!F(None));
		}
	}

	#[test]
	fn the_packing_is_named_or_not_answered() {

		assert_eq!(rect_packing_from(Some("axes")), Some(RectPacking::Axes));
		assert_eq!(rect_packing_from(Some(" Corners ")), Some(RectPacking::Corners));
		assert_eq!(rect_packing_from(Some(" OFF ")), None);
		assert_eq!(rect_packing_from(Some("")), Some(RectPacking::OriginSize));
		assert_eq!(rect_packing_from(Some("1")), Some(RectPacking::OriginSize));
		assert_eq!(rect_packing_from(None), Some(RectPacking::OriginSize));

	}

	#[test]
	fn the_default_configuration_is_the_careful_one() {

		let C = config_from(None, None, None, None);
		assert!(!C.log_only && !C.visible);
		assert_eq!(C.rect_packing, Some(RectPacking::OriginSize));
		assert!(C.broadcast_on_start, "the default asks programs to add their icons again, as the model needs");
		let C = config_from(Some("1"), Some("axes"), None, Some("1"));
		assert!(C.log_only);
		assert_eq!(C.rect_packing, Some(RectPacking::Axes));
		assert!(!C.broadcast_on_start, "the first careful run can leave the start broadcast out");

	}

	#[test]
	fn with_the_setting_off_a_reload_never_starts_anything() {

		assert_eq!(decide(false, false), Action::Nothing);
		assert_eq!(decide(false, true), Action::Stop);
		assert_eq!(decide(true, false), Action::Start);
		assert_eq!(decide(true, true), Action::Nothing);
		assert!(!wanted(&Settings::default()));

	}

	#[test]
	fn a_status_line_is_due_only_for_new_messages_and_not_more_often_than_every_30_seconds() {

		assert!(!report_due(5, 5, REPORT_EVERY * 10), "nothing came");
		assert!(!report_due(6, 5, REPORT_EVERY / 2), "too soon");
		assert!(report_due(6, 5, REPORT_EVERY));
		assert!(!report_due(0, 0, REPORT_EVERY), "an idle host writes no line at all");

	}

	#[test]
	fn the_status_line_has_counts_and_nothing_else() {

		let C = Counts { adds: 3, forwarded: 5, ..Default::default() };
		assert_eq!(status_line(&C, 3, false), "tray host: 3 icons held; adds 3, forwarded 5");
		assert_eq!(status_line(&Counts::default(), 0, true), "tray host: 0 icons seen; nothing yet");

	}

	fn code() -> String {

		let Src = include_str!("trayhost.rs");
		Src.split("#[cfg(test)]").next().unwrap_or(Src).lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")

	}

	#[test]
	fn no_log_line_prints_a_tip_a_title_a_name_or_a_path() {

		let code = code();
		for Stmt in code.split("log::").skip(1) {
			let Line = Stmt.split(");").next().unwrap_or("");
			for Banned in ["tip", "title", "name", "path", "exe", "text", "snapshot", "icons.", "{e:?}"] {
				assert!(!Line.contains(Banned), "a log line mentions `{Banned}`: {Line}");
			}
		}

	}

	#[test]
	fn the_app_side_calls_no_window_function_of_its_own() {

		let code = code();
		for Banned in ["SetWindowsHookEx", "SendInput", "RegisterHotKey", "SetWindowPos", "ShowWindow", "PostMessage", "SendMessage", "CreateWindow", "windows::", "Shell_TrayWnd"] {
			assert!(!code.contains(Banned), "{Banned}");
		}

	}

	#[test]
	fn no_test_starts_the_host() {

		let Src = include_str!("trayhost.rs");
		let Tests = Src.split("#[cfg(test)]").nth(1).unwrap_or_default();
		let Tests: String = Tests.lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
		for Needle in [concat!("TrayHost::", "start("), concat!("fn ", "start("), concat!("on_", "settings(")] {
			assert!(!Tests.contains(Needle), "a test mentions {Needle}");
		}

	}
}

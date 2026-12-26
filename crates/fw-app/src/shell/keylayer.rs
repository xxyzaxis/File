use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures::StreamExt as _;
use gpui::*;
use fw_win::shellhost::ShellMode;
use fw_win::shellhost::input_panel::{self, View};
use fw_win::switcher::chord::{Effect, Scope};
use fw_win::winkey::{Beat, ClipKey, Combo, Deliver, EmojiKey, HEARTBEAT_EVERY_MS, KeyService, Posted, Shared};

use super::switcher::{self, Closing, OpenRequest};
use crate::dock::parts::Part;
use crate::settings::Settings;

pub const ENV_LOG_ONLY: &str = "FOLDWICK_KEYS_LOG_ONLY";

pub fn log_only_from(Value: Option<&str>) -> bool {
	Value.map(str::trim) == Some("1")
}

pub fn wanted(s: &Settings) -> (bool, bool) {
	(crate::dock::parts::runs(s, Part::WinKey) && s.dock_own_start, crate::dock::parts::runs(s, Part::Switcher))
}

pub fn search_tap_wanted(Role: Role, s: &Settings, DockEnabled: bool) -> bool {
	tap_opens_search(s) && (Role == Role::Dock || !DockEnabled)
}

fn tap_opens_search(s: &Settings) -> bool {
	s.quick_search && s.quick_search_win_key
}

pub fn digits_wanted(Role: Role, WinKey: bool, DockEnabled: bool, Leave: bool) -> bool {
	Role == Role::Dock && WinKey && DockEnabled && !Leave
}

pub fn combos_wanted(WinKey: bool, Mode: Option<ShellMode>) -> bool {
	WinKey && Mode == Some(ShellMode::Shell)
}

fn windows_switcher_takes_full_screen(ExclusiveFullscreen: bool, Mode: Option<ShellMode>) -> bool {
	ExclusiveFullscreen && Mode != Some(ShellMode::Shell)
}

pub fn clip_panel_takes(view: View, SwitchOn: bool, WinKey: bool, Mode: Option<ShellMode>) -> bool {
	view == View::Clipboard && SwitchOn && (Mode == Some(ShellMode::Beside) || combos_wanted(WinKey, Mode))
}

pub fn keys_left(s: &Settings, Combos: bool, History: bool) -> (bool, bool) {
	(Combos && s.dock_leave_win_shift_s, Combos && s.dock_leave_win_v && !History)
}

pub fn ready_line(WinKey: bool, OwnSwitcher: bool, Combos: bool, LogOnly: bool) -> String {

	let mut Parts: Vec<&str> = Vec::new();
	if WinKey {
		Parts.push("a tap of the Windows key opens our Start panel");
		Parts.push(if Combos {
			"Win+E opens a file window, Win+D shows the desktop, Win+R opens Run, Win+Shift+S starts the screen snip, and Win+. and Win+V ask for the Windows input panel"
		} else {
			"Win+E, Win+D, Win+R, Win+Shift+S, Win+. and Win+V are left to Explorer"
		});
	}
	if OwnSwitcher {
		Parts.push("Alt+Tab opens our switcher");
	}
	let Tail = if LogOnly { " (log only: nothing is swallowed, sent or opened)" } else { "" };
	format!("keys: ready - {}{}", Parts.join("; "), Tail)

}

pub trait Actions {
	fn toggle_start(&mut self) -> bool;
	fn windows_start(&mut self);
	fn open_switcher(&mut self, Scope: Scope, Backwards: bool, Seq: u16) -> bool;
	fn open_files_window(&mut self);
	fn show_desktop(&mut self);
	fn open_run_dialog(&mut self) -> bool;
	fn open_quick_search(&mut self);
	fn open_windows_settings(&mut self);
	fn open_system_menu(&mut self) -> bool;
	fn open_task_view(&mut self) -> bool;
	fn start_snip(&mut self);
	fn show_input_panel(&mut self, view: View);
	fn clip_key(&mut self, Key: ClipKey);
	fn emoji_key(&mut self, Key: EmojiKey, Session: u16);
	fn next_layout(&mut self);
	fn dock_app(&mut self, n: u8);
	fn open_search(&mut self) -> bool;
	fn toggle_control_centre(&mut self) -> bool;
	fn toggle_notifications(&mut self) -> bool;
	fn open_task_manager(&mut self);
	fn apply(&mut self, Effect: Effect);
	fn close_switcher(&mut self) -> bool;
	fn log(&mut self, Line: &str);
}

pub fn handle(P: Posted, LogOnly: bool, shared: &Shared, A: &mut dyn Actions) {
	match P {
		Posted::StartTap => {
			if LogOnly {
				A.log("start: would toggle (log only)");
			} else if A.toggle_start() {
				A.log("start: toggled");
			} else {
				A.windows_start();
				A.log("start: our panel could not be opened; Windows' Start was asked for");
			}
		}
		Posted::Chord { effect: Effect::Open { scope: Scope, backwards: Backwards }, seq: Seq } => {
			if LogOnly {
				A.log("switcher: would open (log only)");
			} else if A.open_switcher(Scope, Backwards, Seq) {
				A.log("switcher: opened");
			} else {
				shared.give_up(Seq);
				A.log("switcher: could not be opened; the chord was given up");
			}
		}
		Posted::Chord { effect: Effect, .. } => {
			let What = match Effect {
				Effect::Choose => Some(("choose", "chose")),
				Effect::Cancel => Some(("cancel", "cancelled")),
				_ => None,
			};
			if LogOnly {
				if let Some((Would, _)) = What {
					A.log(&format!("switcher: would {Would} (log only)"));
				}
				return;
			}
			A.apply(Effect);
			if let Some((_, Done)) = What {
				A.log(&format!("switcher: {Done}"));
			}
		}
		Posted::WinCombo(Combo::Explorer) => {
			if LogOnly {
				A.log("win+e: would open a file window (log only)");
			} else {
				A.open_files_window();
				A.log("win+e: opened a file window");
			}
		}
		Posted::WinCombo(Combo::Desktop) => {
			if LogOnly {
				A.log("win+d: would show the desktop (log only)");
			} else {
				A.show_desktop();
				A.log("win+d: show desktop toggled");
			}
		}
		Posted::WinCombo(Combo::Run) => {
			if LogOnly {
				A.log("win+r: would open the Run dialog (log only)");
			} else if A.open_run_dialog() {
				A.log("win+r: opened the Run dialog");
			} else {
				A.open_quick_search();
				A.log("win+r: Windows' Run dialog could not be opened; quick search was opened");
			}
		}
		Posted::WinCombo(Combo::Settings) => {
			if LogOnly {
				A.log("win+i: would open Windows Settings (log only)");
			} else {
				A.open_windows_settings();
				A.log("win+i: opened Windows Settings");
			}
		}
		Posted::WinCombo(Combo::App(n)) => {
			if LogOnly {
				A.log(&format!("win+{}: would open the dock's app (log only)", n + 1));
			} else {
				A.dock_app(n);
				A.log(&format!("win+{}: the dock's app", n + 1));
			}
		}
		Posted::WinCombo(Combo::SystemMenu) => {
			if LogOnly {
				A.log("win+x: would open the system tools menu (log only)");
			} else if A.open_system_menu() {
				A.log("win+x: the system tools menu");
			} else {
				A.log("win+x: no Dock to open the system tools menu on");
			}
		}
		Posted::WinCombo(Combo::TaskView) => {
			if LogOnly {
				A.log("win+tab: would open the window switcher (log only)");
			} else if A.open_task_view() {
				A.log("win+tab: the window switcher");
			} else {
				A.log("win+tab: the window switcher could not be opened");
			}
		}
		Posted::WinCombo(Combo::Search) => {
			if LogOnly {
				A.log("win+s: would open the dock's search (log only)");
			} else if A.open_search() {
				A.log("win+s: the dock's search");
			} else {
				A.log("win+s: the dock's search could not be opened");
			}
		}
		Posted::WinCombo(Combo::ControlCentre) => {
			if LogOnly {
				A.log("win+a: would open the dock's control centre (log only)");
			} else if A.toggle_control_centre() {
				A.log("win+a: the dock's control centre");
			} else {
				A.log("win+a: the dock's control centre could not be opened");
			}
		}
		Posted::WinCombo(Combo::Notifications) => {
			if LogOnly {
				A.log("win+n: would open the dock's notifications (log only)");
			} else if A.toggle_notifications() {
				A.log("win+n: the dock's notifications");
			} else {
				A.log("win+n: the dock's notifications could not be opened");
			}
		}
		Posted::WinCombo(Combo::Snip) => {
			if LogOnly {
				A.log("win+shift+s: would start the screen snip (log only)");
			} else {
				A.start_snip();
				A.log("win+shift+s: screen snip started");
			}
		}
		Posted::WinCombo(Combo::InputPanel(view)) => {
			if LogOnly {
				A.log(&format!("{}: would ask for the Windows input panel (log only)", view.shortcut()));
			} else {
				A.show_input_panel(view);
			}
		}
		Posted::WinCombo(Combo::NextLayout) => {
			if LogOnly {
				A.log("win+space: would switch to the next keyboard layout (log only)");
			} else {
				A.next_layout();
			}
		}
		Posted::EmojiKey { key: Key, session: Session } => {
			if !LogOnly && Session != 0 && Session == shared.emoji_session() {
				A.emoji_key(Key, Session);
			}
		}
		Posted::ClipKey(Key) => {
			if LogOnly {
				A.log("clipboard panel: would take a key (log only)");
			} else {
				A.clip_key(Key);
			}
		}
		Posted::TaskManager => {
			if LogOnly {
				A.log("ctrl+shift+esc: would open the task manager (log only)");
			} else {
				A.open_task_manager();
				A.log("ctrl+shift+esc: the task manager");
			}
		}
		Posted::Lost => {
			if !LogOnly && A.close_switcher() {
				A.log("switcher: closed (the keyboard layer lost track of the chord)");
			}
		}
	}
}

const AFTER_TAP_MS: u64 = 700;

pub fn is_windows_start(Described: &str) -> bool {

	let D = Described.to_ascii_lowercase();
	D.contains("startmenuexperiencehost.exe") || D.contains("searchhost.exe")

}

struct GpuiActions<'a> {
	cx: &'a mut App,
	shared: Arc<Shared>,
}

impl Actions for GpuiActions<'_> {
	fn toggle_start(&mut self) -> bool {

		let Done = if self.cx.try_global::<Settings>().is_some_and(tap_opens_search) {
			if fw_win::dock::fullscreen::foreground_is_fullscreen() {
				return false;
			}
			self.open_quick_search();
			true
		} else {
			crate::dock::toggle_start(self.cx)
		};
		self.cx
			.spawn(async move |Cx| {
				Cx.background_executor().timer(std::time::Duration::from_millis(AFTER_TAP_MS)).await;
				let Front = fw_win::window::describe(fw_win::window::foreground());
				if is_windows_start(&Front) {
					log::warn!("start: Windows' own Start is in front {AFTER_TAP_MS} ms after the tap ({Front}): the mask key did not keep it shut");
				} else {
					log::info!("start: Windows' own Start is not in front {AFTER_TAP_MS} ms after the tap");
				}
			})
			.detach();
		Done

	}

	fn windows_start(&mut self) {
		fw_win::dock::triggers::start_menu();
	}

	fn open_switcher(&mut self, Scope: Scope, Backwards: bool, Seq: u16) -> bool {

		let shared = self.shared.clone();
		let Req = OpenRequest {
			scope: Scope,
			backwards: Backwards,
			hooked: true,
			on_closed: Some(Rc::new(move |_how: Closing, _cx: &mut App| shared.chord_closed(Seq))),
		};
		switcher::open(Req, self.cx)

	}

	fn open_files_window(&mut self) {

		if ROLE.get() == Some(&Role::Main) {
			let Prefs = self.cx.global::<crate::settings::Settings>();
			if !Prefs.launch_in_new_window || (crate::workspace::can_restore_win_e_session(Prefs) && !crate::workspace::has_browser_window(self.cx)) {
				crate::workspace::route_ipc_shown(crate::workspace::WIN_E_ARG.to_string(), self.cx);
				return;
			}
			if let Some(fw_win::switcher::activate::Outcome::Flashed) = crate::open_main_window_in_front(None, self.cx) {
				log::info!("win+e: Windows would not let the new window come to the front; its taskbar button flashes");
			}
			return;
		}
		crate::dock::actions::run_foldwick(vec![crate::workspace::WIN_E_ARG.to_string()]);

	}

	fn show_desktop(&mut self) {
		toggle_show_desktop();
	}

	fn open_run_dialog(&mut self) -> bool {
		fw_win::shell::open_run_dialog()
	}

	fn open_quick_search(&mut self) {

		if ROLE.get() == Some(&Role::Main) {
			crate::quick_search::toggle(self.cx);
			return;
		}
		crate::dock::actions::run_foldwick(vec![crate::quick_search::LAUNCH_ARG.to_string()]);

	}

	fn open_system_menu(&mut self) -> bool {
		crate::dock::open_system_menu(self.cx)
	}

	fn open_task_view(&mut self) -> bool {
		crate::shell::switcher::open_task_view(self.cx)
	}

	fn open_windows_settings(&mut self) {
		crate::dock::panel_parts::open_uri("ms-settings:");
	}

	fn start_snip(&mut self) {
		crate::snip::start(self.cx);
	}

	fn show_input_panel(&mut self, view: View) {

		let Ours = match view {
			View::Emoji => emoji_enabled(self.cx),
			View::Clipboard => crate::clip_panel::status(self.cx) == crate::clip_panel::Status::Ready,
		};
		crate::emoji_panel::toggle(view, Ours, self.shared.clone(), self.cx);

	}
	fn clip_key(&mut self, Key: ClipKey) {
		self.emoji_key(EmojiKey::Nav(Key), self.shared.emoji_session());
	}
	fn emoji_key(&mut self, Key: EmojiKey, Session: u16) {
		crate::emoji_panel::key(Key, Session, self.cx);
	}
	fn next_layout(&mut self) {
		self.cx.background_executor().spawn(async move {
			if !input_panel::next_keyboard_layout() {
				log::info!("win+space: no window in front to switch the keyboard layout of");
			}
		}).detach();
	}

	fn dock_app(&mut self, n: u8) {
		crate::dock::open_app_number(usize::from(n), self.cx);
	}

	fn open_search(&mut self) -> bool {
		crate::dock::open_search(self.cx)
	}

	fn toggle_control_centre(&mut self) -> bool {
		crate::dock::toggle_control_centre(self.cx)
	}

	fn toggle_notifications(&mut self) -> bool {
		crate::dock::toggle_notifications(self.cx)
	}

	fn open_task_manager(&mut self) {
		crate::dock::actions::open_task_manager_using(None, true);
	}

	fn apply(&mut self, Effect: Effect) {
		switcher::apply_effect(Effect, self.cx);
	}

	fn close_switcher(&mut self) -> bool {

		if !switcher::is_open(self.cx) {
			return false;
		}
		switcher::close(Closing::Cancelled, self.cx);
		true

	}

	fn log(&mut self, Line: &str) {
		log::info!("{Line}");
	}
}

pub(crate) fn toggle_show_desktop() {

	use fw_win::desktop::showdesktop::{Driver, SystemOps};
	static QUEUE: OnceLock<Option<std::sync::mpsc::Sender<()>>> = OnceLock::new();
	let Queue = QUEUE.get_or_init(|| {
		let (Tx, Rx) = std::sync::mpsc::channel();
		let Spawned = std::thread::Builder::new().name("fw-show-desktop".into()).spawn(move || {
			let mut Driver = Driver::new(SystemOps);
			while Rx.recv().is_ok() {
				toggle_show_desktop_once(&mut Driver);
			}
		});
		match Spawned {
			Ok(_) => Some(Tx),
			Err(E) => {
				log::warn!("win+d: the worker did not start: {E}");
				None
			}
		}
	});
	if Queue.as_ref().is_some_and(|Tx| Tx.send(()).is_err()) {
		log::warn!("win+d: the worker stopped before handling the request");
	}

}

fn toggle_show_desktop_once(Driver: &mut fw_win::desktop::showdesktop::Driver<fw_win::desktop::showdesktop::SystemOps>) {

	let DriverBusy = Driver.showing();
	if !DriverBusy && !fw_win::desktop::cover::has_covers() && fw_win::desktop::showdesktop::explorer_running() {
		match fw_win::desktop::showdesktop::explorer_toggle_desktop() {
			Ok(()) => return,
			Err(E) => log::info!("show desktop: Explorer's did not answer ({E}), ours instead"),
		}
	}
	Driver.toggle_show_desktop();

}

struct KeysHost {
	shared: Option<Arc<Shared>>,
	installed: bool,
	log_only: bool,
	last_ready: String,
	_beat: Task<()>,
	_posts: Task<()>,
}

impl Global for KeysHost {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
	Dock,
	Main,
}

static ROLE: std::sync::OnceLock<Role> = std::sync::OnceLock::new();

pub fn win_e_wanted(Role: Role, DefaultFm: bool, DockEnabled: bool) -> bool {
	DefaultFm && (Role == Role::Dock || !DockEnabled)
}

pub fn task_manager_wanted(Role: Role, Setting: bool, Installed: bool, DockEnabled: bool) -> bool {
	Setting && Installed && (Role == Role::Dock || !DockEnabled)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Probes {
	default_fm: bool,
	hypertask: bool,
	dock_answers: bool,
	mode: Option<ShellMode>,
}
impl Global for Probes {}

struct PanelOwner { _claim: fw_win::single_instance::InstanceGuard }
impl Global for PanelOwner {}

fn dock_in_charge(Role: Role, DockEnabled: bool, DockAnswers: bool) -> bool {
	DockEnabled && (Role == Role::Dock || DockAnswers)
}

fn should_probe_hypertask(HypertaskKey: bool) -> bool {
	HypertaskKey
}

fn should_probe_dock(
	Role: Role,
	DockEnabled: bool,
	DefaultFm: bool,
	HypertaskReady: bool,
	EmojiPanel: bool,
	ShellClipPanel: bool,
) -> bool {
	Role == Role::Main && DockEnabled && (DefaultFm || HypertaskReady || EmojiPanel || ShellClipPanel)
}

fn should_probe_mode(Role: Role, DockInCharge: bool, EmojiPanel: bool, ShellClipPanel: bool) -> bool {
	Role == Role::Main && !DockInCharge && (EmojiPanel || ShellClipPanel)
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct ProbeFlags {
	dock_enabled: bool,
	hypertask_key: bool,
	emoji_panel: bool,
	shell_clip_panel: bool,
}

impl ProbeFlags {
	fn from_settings(s: &Settings) -> Self {
		Self {
			dock_enabled: s.dock_enabled,
			hypertask_key: s.hypertask_key,
			emoji_panel: s.emoji_panel,
			shell_clip_panel: s.shell_clip_panel,
		}
	}
}

pub fn on_settings(Cx: &mut App) {

	apply(Cx, Role::Dock);
	wake_watch_if_needed(Cx);

}

struct Watch {
	_poll: Task<()>,
	_settings: Option<Subscription>,
	wake: futures::channel::mpsc::UnboundedSender<()>,
	last_flags: ProbeFlags,
}
impl Global for Watch {}

fn wake_watch_if_needed(Cx: &mut App) {

	let Some(Flags) = Cx.try_global::<Settings>().map(ProbeFlags::from_settings) else { return };
	if Cx.has_global::<Watch>() {
		let W = Cx.global_mut::<Watch>();
		if W.last_flags != Flags {
			W.last_flags = Flags;
			let _ = W.wake.unbounded_send(());
		}
	}

}

pub fn watch_main(Cx: &mut App) {

	watch(Cx, Role::Main);
	Cx.on_app_quit(|Cx| {
		stop(Cx);
		std::future::ready(())
	}).detach();

}

pub fn watch(Cx: &mut App, Role: Role) {

	let (Wake, mut Wakes) = futures::channel::mpsc::unbounded::<()>();
	let LastFlags = Cx.try_global::<Settings>().map(ProbeFlags::from_settings).unwrap_or_default();
	let settings = (Role == Role::Main).then(|| {
		Cx.observe_global::<Settings>(|Cx| {
			apply(Cx, Role::Main);
			wake_watch_if_needed(Cx);
		})
	});
	let Poll = Cx.spawn(async move |Cx| {
		loop {
			let Flags = Cx.update(|Cx| Cx.try_global::<Settings>().map(ProbeFlags::from_settings).unwrap_or_default());
			let Now = Cx.background_executor().spawn(async move {
				let DefaultFm = fw_win::default_fm::is_enabled(fw_win::default_fm::CLASSES);
				let Hypertask = should_probe_hypertask(Flags.hypertask_key) && crate::addons::program("hypertask").is_some();
				let DockAnswers = !should_probe_dock(
					Role,
					Flags.dock_enabled,
					DefaultFm,
					Hypertask,
					Flags.emoji_panel,
					Flags.shell_clip_panel,
				) || crate::dock::control::is_running();
				let Mode = should_probe_mode(
					Role,
					dock_in_charge(Role, Flags.dock_enabled, DockAnswers),
					Flags.emoji_panel,
					Flags.shell_clip_panel,
				)
				.then(fw_win::shellhost::mode::detect);
				Probes { default_fm: DefaultFm, hypertask: Hypertask, dock_answers: DockAnswers, mode: Mode }
			}).await;
			Cx.update(|Cx| {
				let Changed = Cx.try_global::<Probes>() != Some(&Now);
				Cx.set_global(Now);
				if Changed || (!Cx.has_global::<PanelOwner>() && Cx.try_global::<Settings>().is_some_and(|s| s.emoji_panel || s.shell_clip_panel)) {
					apply(Cx, Role);
				}
			});
			let Timer = std::pin::pin!(Cx.background_executor().timer(Duration::from_secs(4)));
			match futures::future::select(Timer, Wakes.next()).await {
				futures::future::Either::Left(_) => {}
				futures::future::Either::Right((None, _)) => break,
				futures::future::Either::Right((Some(()), _)) => {
					while Wakes.try_recv().is_ok() {}
				}
			}
		}
	});
	Cx.set_global(Watch { _poll: Poll, _settings: settings, wake: Wake, last_flags: LastFlags });

}

fn eligible(Role: Role, Dock: bool, Mode: Option<ShellMode>) -> bool {
	match Role {
		Role::Dock => Mode.is_some(),
		Role::Main => !Dock && Mode == Some(ShellMode::Beside),
	}
}

fn panel_live(Cx: &App) -> bool {
	Cx.has_global::<PanelOwner>() && Cx.try_global::<KeysHost>().is_some_and(|H|
		H.installed && !H.log_only && H.shared.as_ref().is_some_and(|s| s.delivery_available()))
}

pub(crate) fn emoji_enabled(Cx: &App) -> bool {
	panel_live(Cx) && Cx.global::<Settings>().emoji_panel
}

pub(crate) fn history_enabled(Cx: &App) -> bool {

	if !panel_live(Cx) { return false; }
	let s = Cx.global::<Settings>();
	let Mode = if ROLE.get() == Some(&Role::Dock) { super::live::current() } else { Some(ShellMode::Beside) };
	clip_panel_takes(View::Clipboard, s.shell_clip_panel, wanted(s).0, Mode)

}

pub(crate) fn history_changed(Cx: &App) {
	if let Some(shared) = Cx.try_global::<KeysHost>().and_then(|H| H.shared.as_ref()) {
		shared.set_history(crate::clip_panel::status(Cx) == crate::clip_panel::Status::Ready);
	}
}

fn release_panel(Cx: &mut App) {

	if !Cx.has_global::<PanelOwner>() { return; }
	if let Some(shared) = Cx.try_global::<KeysHost>().and_then(|H| H.shared.as_ref()) {
		shared.set_emoji(false);
		shared.set_history(false);
	}
	crate::emoji_panel::cancel(Cx);
	let Claim = Cx.remove_global::<PanelOwner>();
	crate::clip_panel::sync(Cx);
	drop(Claim);

}

fn apply(Cx: &mut App, Role: Role) {

	let _ = ROLE.set(Role);
	let Some(s) = Cx.try_global::<Settings>() else { return };
	let Probes = Cx.try_global::<Probes>().copied().unwrap_or_default();
	let (Win, Alt) = if Role == Role::Dock { wanted(s) } else { (false, false) };
	let Mode = if Role == Role::Dock { super::live::current() } else { Probes.mode };
	let DockEnabled = dock_in_charge(Role, s.dock_enabled, Probes.dock_answers);
	let WinE = win_e_wanted(Role, Probes.default_fm, DockEnabled);
	let TaskManager = task_manager_wanted(Role, s.hypertask_key, Probes.hypertask, DockEnabled);
	let SearchTap = search_tap_wanted(Role, s, DockEnabled);
	let Combos = Role == Role::Dock && combos_wanted(Win, Mode);
	let Emoji = s.emoji_panel;
	let History = clip_panel_takes(View::Clipboard, s.shell_clip_panel, Win, Mode);
	if !eligible(Role, DockEnabled, Mode) || !(Emoji || History) {
		release_panel(Cx);
	} else if !Cx.has_global::<PanelOwner>() && let Some(Claim) = input_panel::try_claim() {
		Cx.set_global(PanelOwner { _claim: Claim });
	}
	let Owner = Cx.has_global::<PanelOwner>();
	if !Win && !Alt && !WinE && !TaskManager && !SearchTap && !Owner {
		stop_because(Cx, "no shortcuts wanted");
		if Role == Role::Dock { note_hook(Win, Alt, true); }
		return;
	}
	if !Cx.has_global::<KeysHost>() {
		start(Cx, Role);
	}
	let (Emoji, History) = (Owner && Emoji, Owner && History);
	let WinSearch = Cx.try_global::<Settings>().is_some_and(|s| s.dock_win_search);
	let (SnipLeft, WinVLeft) = Cx.try_global::<Settings>().map_or((false, false), |s| keys_left(s, Combos, History));
	crate::snip::set_backup_hotkey(Combos && !SnipLeft, Cx);
	let GraveLeft = Cx.try_global::<Settings>().is_some_and(|s| s.dock_switcher_leave_grave);
	let (OwnCc, OwnNotes) = Cx.try_global::<Settings>().map_or((false, false), |s| (s.dock_own_control_centre, s.dock_own_notifications));
	let LeaveDigits = Cx.try_global::<Settings>().is_some_and(|s| s.dock_leave_digits);
	let Host = Cx.global_mut::<KeysHost>();
	let Some(shared) = &Host.shared else { return };
	shared.set_combos(Combos);
	shared.set_win_e(WinE && Host.installed);
	shared.set_emoji(Emoji && Host.installed);
	if !History || !Host.installed { shared.set_history(false); }
	shared.set_task_manager(TaskManager && Host.installed);
	shared.set_grave_left(GraveLeft);
	shared.set_chords_left(SnipLeft, WinVLeft);
	let DockKeys = Role == Role::Dock && Win && DockEnabled;
	shared.set_digits(digits_wanted(Role, Win, DockEnabled, LeaveDigits));
	shared.set_search(DockKeys && WinSearch);
	shared.set_panels(DockKeys && OwnCc, DockKeys && OwnNotes);
	shared.set_wanted((Win || SearchTap) && Host.installed, Alt && Host.installed);
	if Host.installed {
		let mut Line = ready_line(Win, Alt, Combos, Host.log_only);
		if WinE && !Combos {
			Line = Line.replace("Win+E, Win+D", "Win+D");
			Line = if Win || Alt { format!("{Line}; Win+E opens foldwick (the default file manager)") } else { "keys: ready - Win+E opens foldwick (the default file manager)".to_string() };
		}
		if TaskManager {
			Line = if Win || Alt || WinE { format!("{Line}; Ctrl+Shift+Esc opens HyperTask") } else { "keys: ready - Ctrl+Shift+Esc opens HyperTask".to_string() };
		}
		if Emoji || History {
			let Routes = match (Emoji, History) {
				(true, true) => "Win+. and Win+V open our input panel when ready",
				(false, true) => "Win+. asks Windows and Win+V opens our clipboard history when ready",
				_ => "Win+. opens our emoji panel and Win+V asks Windows",
			};
			if Combos {
				Line = Line.replace("Win+. and Win+V ask for the Windows input panel", Routes);
			} else {
				Line = Line.replace(", Win+Shift+S, Win+. and Win+V are left to Explorer", " and Win+Shift+S are left to Explorer");
				if Win || Alt || WinE || TaskManager { Line.push_str("; "); }
				Line.push_str(Routes);
			}
		}
		if SearchTap {
			Line = if Win {
				Line.replace("a tap of the Windows key opens our Start panel", "a tap of the Windows key opens HyperSearch")
			} else if Alt || WinE || TaskManager || Emoji || History {
				format!("{Line}; a tap of the Windows key opens HyperSearch")
			} else {
				"keys: ready - a tap of the Windows key opens HyperSearch".to_string()
			};
		}
		if Combos {
			if SnipLeft { Line.push_str("; Win+Shift+S is left to other programs"); }
			if WinVLeft && !History { Line.push_str("; Win+V is left to other programs"); }
		}
		if Line != Host.last_ready {
			log::info!("{Line}");
			Host.last_ready = Line;
		}
		if Role == Role::Dock {
			note_hook(Win, Alt, true);
		}
	} else if Role == Role::Dock {
		note_hook(Win, Alt, false);
	}
	crate::emoji_panel::settings_changed(Cx);
	crate::clip_panel::sync(Cx);
	history_changed(Cx);

}

fn note_hook(Win: bool, Alt: bool, IsOk: bool) {

	use crate::dock::parts::Why;
	for (Part, Wanted) in [(Part::WinKey, Win), (Part::Switcher, Alt)] {
		crate::dock::parts_status::note(Part, (Wanted && !IsOk).then_some(Why::HookRefused));
	}

}

pub fn shell_changed(Cx: &mut App) {
	if ROLE.get() == Some(&Role::Dock) {
		on_settings(Cx);
	}
}

pub fn stop(Cx: &mut App) {

	if Cx.has_global::<Watch>() { Cx.remove_global::<Watch>(); }
	release_panel(Cx);
	stop_because(Cx, "the host is ending");

}

fn stop_because(Cx: &mut App, Why: &str) {

	if !Cx.has_global::<KeysHost>() {
		return;
	}
	crate::emoji_panel::cancel(Cx);
	let Host = Cx.remove_global::<KeysHost>();
	if let Some(shared) = &Host.shared {
		shared.set_wanted(false, false);
		shared.set_win_e(false);
		shared.set_task_manager(false);
	}
	drop(Host);
	log::info!("keys: stopping the layer ({Why})");
	crate::snip::set_backup_hotkey(false, Cx);
	crate::clip_panel::sync(Cx);

}

fn start(Cx: &mut App, Role: Role) {

	let LogOnly = log_only_from(std::env::var(ENV_LOG_ONLY).ok().as_deref());
	if LogOnly {
		log::info!("keys: log-only mode ({ENV_LOG_ONLY}): decisions are logged, no key is swallowed or sent, nothing is opened");
	}
	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<Posted>();
	let Deliver: Deliver = Arc::new(move |P| {
		let _ = Tx.unbounded_send(P);
	});
	let Posts = Cx.spawn(async move |Cx| {
		while let Some(P) = Rx.next().await {
			Cx.update(|Cx| on_posted(P, Cx));
		}
	});
	let (Tick, mut Ticks) = futures::channel::mpsc::unbounded::<()>();
	let (Report, mut Reports) = futures::channel::mpsc::unbounded::<(Arc<Shared>, bool, bool, Beat)>();
	Cx.background_executor().spawn(async move {
		let mut Service = KeyService::system(Deliver, LogOnly);
		if let Err(E) = Service.start_disarmed() {
			log::warn!("keys: the keyboard layer could not start: {E:#}");
		}
		let Some(shared) = Service.shared() else { return };
		let mut Result = Beat::Idle;
		loop {
			shared.set_remote(fw_win::winkey::remote::foreground_is_remote_client());
			let Full = fw_win::dock::fullscreen::exclusive_d3d();
			let Live = Service.installed() && shared.delivery_available();
			if Report.unbounded_send((shared.clone(), Live, Full, Result)).is_err() || Ticks.next().await.is_none() {
				break;
			}
			Result = Service.check_hook();
		}
	}).detach();
	let Beat = Cx.spawn(async move |Cx| {
		while let Some((shared, Live, Full, Result)) = Reports.next().await {
			Cx.update(|Cx| {
				shared.beat(windows_switcher_takes_full_screen(Full, super::live::current()));
				let Host = Cx.global_mut::<KeysHost>();
				let Changed = Host.shared.is_none() || Host.installed != Live;
				Host.shared = Some(shared);
				Host.installed = Live;
				if Changed || matches!(Result, Beat::Reinstalled(_)) {
					apply(Cx, Role);
				}
			});
			Cx.background_executor().timer(Duration::from_millis(HEARTBEAT_EVERY_MS)).await;
			if Tick.unbounded_send(()).is_err() { break; }
		}
	});
	Cx.set_global(KeysHost { shared: None, installed: false, log_only: LogOnly, last_ready: String::new(), _beat: Beat, _posts: Posts });

}

fn on_posted(P: Posted, Cx: &mut App) {

	let Some((LogOnly, shared)) = Cx.try_global::<KeysHost>().and_then(|H| H.shared.clone().map(|s| (H.log_only, s))) else { return };
	if P == Posted::Lost && !LogOnly {
		crate::emoji_panel::cancel(Cx);
	}
	let mut actions = GpuiActions { cx: Cx, shared: shared.clone() };
	handle(P, LogOnly, &shared, &mut actions);

}

#[cfg(test)]
mod win_e_tests {
	use super::{Role, Settings, search_tap_wanted, win_e_wanted};

	#[test]
	fn hypersearch_takes_the_tap_only_when_asked_and_in_one_process() {

		let Off = Settings { quick_search: true, ..Default::default() };
		assert!(!search_tap_wanted(Role::Main, &Off, false) && !search_tap_wanted(Role::Dock, &Off, true), "off by default");
		let On = Settings { quick_search_win_key: true, ..Off };
		assert!(search_tap_wanted(Role::Main, &On, false), "no Dock: the file manager's process");
		assert!(search_tap_wanted(Role::Dock, &On, true) && !search_tap_wanted(Role::Main, &On, true), "with the Dock: the Dock's");
		assert!(!search_tap_wanted(Role::Main, &Settings { quick_search: false, ..On }, false), "HyperSearch itself is off");

	}

	#[test]
	fn win_e_is_taken_by_one_process_only_and_only_for_the_default_file_manager() {

		assert!(!win_e_wanted(Role::Dock, false, true) && !win_e_wanted(Role::Main, false, false), "not the default file manager: never");
		assert!(win_e_wanted(Role::Dock, true, true), "the dock runs: the dock takes it");
		assert!(!win_e_wanted(Role::Main, true, true), "... and the file manager leaves it to the dock");
		assert!(win_e_wanted(Role::Main, true, false), "no dock: the file manager takes it");
		assert!(!super::dock_in_charge(Role::Main, true, false) && super::dock_in_charge(Role::Main, true, true));
		assert!(super::dock_in_charge(Role::Dock, true, false), "the dock itself never waits for itself");
		assert!(!super::dock_in_charge(Role::Main, false, true));

	}

	#[test]
	fn idle_probes_are_gated_to_features_that_need_them() {

		use super::{should_probe_dock, should_probe_hypertask, should_probe_mode};

		assert!(!should_probe_hypertask(false));
		assert!(should_probe_hypertask(true));

		assert!(!should_probe_dock(Role::Dock, true, true, true, true, true));
		assert!(!should_probe_dock(Role::Main, false, true, true, true, true));

		assert!(!should_probe_dock(Role::Main, true, false, false, false, false), "all fallback features off: skip pipe ping");
		assert!(should_probe_dock(Role::Main, true, true, false, false, false), "default_fm needs Win+E failover");
		assert!(should_probe_dock(Role::Main, true, false, true, false, false), "installed HyperTask needs Ctrl+Shift+Esc failover");
		assert!(should_probe_dock(Role::Main, true, false, false, true, false), "emoji_panel needs Win+. failover");
		assert!(should_probe_dock(Role::Main, true, false, false, false, true), "shell_clip_panel needs Win+V failover");

		assert!(!should_probe_mode(Role::Dock, false, true, true));
		assert!(!should_probe_mode(Role::Main, false, false, false));
		assert!(!should_probe_mode(Role::Main, true, true, true), "dock in charge: Main is not eligible for the panel");
		assert!(should_probe_mode(Role::Main, false, true, false));
		assert!(should_probe_mode(Role::Main, false, false, true));

	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn the_dock_takes_win_and_a_digit_unless_they_are_left_to_others() {

		use super::{Role, digits_wanted};
		assert!(digits_wanted(Role::Dock, true, true, false));
		assert!(!digits_wanted(Role::Dock, true, true, true), "left to other programs");
		assert!(!digits_wanted(Role::Dock, false, true, false));
		assert!(!digits_wanted(Role::Dock, true, false, false));

	}

	use super::{Actions, Settings, clip_panel_takes, combos_wanted, handle, is_windows_start, keys_left, log_only_from, ready_line, wanted, windows_switcher_takes_full_screen};
	use fw_win::shellhost::input_panel::View;
	use fw_win::switcher::chord::{Effect, Scope};
	use fw_win::winkey::fakes::FakeCanary;
	use fw_win::winkey::{ClipKey, Combo, Deliver, EmojiKey, KeyService, Posted, Shared};
	use std::sync::Arc;
	use std::time::Duration;
	use fw_win::switcher::chord::Dir;
	use fw_win::switcher::hook::{FakeFeed, LLKHF_ALTDOWN, VK_LMENU, VK_TAB};
	use fw_win::winkey::fakes::{FakeMask, FakeProbe};
	use fw_win::winkey::{Clock, KeyProbe};

	#[derive(Default)]
	struct Fake {
		started: u32,
		windows_started: u32,
		start_works: bool,
		opened: Vec<(Scope, bool, u16)>,
		applied: Vec<Effect>,
		closed: u32,
		lines: Vec<String>,
		can_open: bool,
		switcher_up: bool,
		files: u32,
		desktops: u32,
		runs: u32,
		settings: u32,
		run_works: bool,
		quick_searches: u32,
		task_views: u32,
		snips: u32,
		input_panels: Vec<View>,
		clip_keys: Vec<ClipKey>,
		task_managers: u32,
		layouts: u32,
		apps: Vec<u8>,
		searches: u32,
	}

	impl Actions for Fake {
		fn toggle_start(&mut self) -> bool {

			self.started += 1;
			self.start_works

		}
		fn windows_start(&mut self) {
			self.windows_started += 1;
		}
		fn open_switcher(&mut self, Scope: Scope, Backwards: bool, Seq: u16) -> bool {

			self.opened.push((Scope, Backwards, Seq));
			self.switcher_up = self.can_open;
			self.can_open

		}
		fn open_files_window(&mut self) {
			self.files += 1;
		}
		fn show_desktop(&mut self) {
			self.desktops += 1;
		}
		fn open_run_dialog(&mut self) -> bool {

			self.runs += 1;
			self.run_works

		}
		fn open_quick_search(&mut self) {
			self.quick_searches += 1;
		}
		fn open_system_menu(&mut self) -> bool {
			true
		}
		fn open_task_view(&mut self) -> bool {

			self.task_views += 1;
			true

		}

		fn open_windows_settings(&mut self) {
			self.settings += 1;
		}
		fn dock_app(&mut self, n: u8) {
			self.apps.push(n);
		}
		fn start_snip(&mut self) {
			self.snips += 1;
		}
		fn emoji_key(&mut self, Key: EmojiKey, _: u16) {
			if let EmojiKey::Nav(Key) = Key { self.clip_key(Key); }
		}
		fn show_input_panel(&mut self, view: View) {
			self.input_panels.push(view);
		}
		fn clip_key(&mut self, Key: ClipKey) {
			self.clip_keys.push(Key);
		}
		fn next_layout(&mut self) {
			self.layouts += 1;
		}
		fn open_search(&mut self) -> bool {

			self.searches += 1;
			true

		}
		fn toggle_control_centre(&mut self) -> bool {
			true
		}
		fn toggle_notifications(&mut self) -> bool {
			true
		}
		fn open_task_manager(&mut self) {
			self.task_managers += 1;
		}
		fn apply(&mut self, Effect: Effect) {
			self.applied.push(Effect);
		}
		fn close_switcher(&mut self) -> bool {

			self.closed += 1;
			std::mem::take(&mut self.switcher_up)

		}
		fn log(&mut self, Line: &str) {
			self.lines.push(Line.to_string());
		}
	}

	fn shared() -> Shared {
		Shared::new(Arc::new(Clock::manual()), false)
	}

	#[test]
	fn one_host_applies_for_the_panel_across_dock_and_explorer_changes() {

		use super::{Role, eligible, dock_in_charge};
		use fw_win::shellhost::ShellMode::{Beside, Shell};
		let Main = |Enabled, Answers, Mode| eligible(Role::Main, dock_in_charge(Role::Main, Enabled, Answers), Mode);
		assert!(Main(false, false, Some(Beside)));
		assert!(Main(true, false, Some(Beside)));
		assert!(!Main(true, true, Some(Beside)));
		assert!(!Main(false, false, Some(Shell)));
		assert!(!Main(false, false, None));
		assert!(eligible(Role::Dock, true, Some(Shell)));
		assert!(eligible(Role::Dock, true, Some(Beside)));
		assert!(!eligible(Role::Dock, true, None));

	}

	#[test]
	fn history_beside_explorer_needs_no_start_switch() {

		use fw_win::shellhost::ShellMode;
		assert!(clip_panel_takes(View::Clipboard, true, true, Some(ShellMode::Shell)));
		assert!(!clip_panel_takes(View::Emoji, true, true, Some(ShellMode::Shell)), "Win+. stays Windows'");
		assert!(!clip_panel_takes(View::Clipboard, false, true, Some(ShellMode::Shell)));
		assert!(!clip_panel_takes(View::Clipboard, true, false, Some(ShellMode::Shell)));
		assert!(!clip_panel_takes(View::Clipboard, true, true, None));
		for Win in [false, true] {
			assert!(clip_panel_takes(View::Clipboard, true, Win, Some(ShellMode::Beside)));
			assert!(!clip_panel_takes(View::Clipboard, false, Win, Some(ShellMode::Beside)));
			assert!(!clip_panel_takes(View::Emoji, true, Win, Some(ShellMode::Beside)));
		}

	}

	#[test]
	fn a_stale_emoji_choice_never_reaches_the_next_grid() {

		let mut actions = Fake::default();
		let shared = shared();
		shared.set_emoji(true);
		shared.set_emoji_session(2);
		let Choose = |Session| Posted::EmojiKey { key: EmojiKey::Nav(ClipKey::Enter), session: Session };
		handle(Choose(1), false, &shared, &mut actions);
		handle(Choose(2), true, &shared, &mut actions);
		assert!(actions.clip_keys.is_empty());
		handle(Choose(2), false, &shared, &mut actions);
		assert_eq!(actions.clip_keys, vec![ClipKey::Enter]);

	}

	#[test]
	fn a_clip_key_post_reaches_the_panel_and_respects_log_only() {

		let mut actions = Fake::default();
		let shared = shared();
		handle(Posted::ClipKey(ClipKey::Down), true, &shared, &mut actions);
		assert!(actions.clip_keys.is_empty(), "log only opens and moves nothing");
		handle(Posted::ClipKey(ClipKey::Down), false, &shared, &mut actions);
		handle(Posted::ClipKey(ClipKey::Enter), false, &shared, &mut actions);
		assert_eq!(actions.clip_keys, vec![ClipKey::Down, ClipKey::Enter]);

	}

	#[test]
	fn input_panel_posts_keep_the_requested_view_and_respect_log_only() {

		let mut actions = Fake::default();
		let shared = shared();
		for view in [View::Emoji, View::Clipboard] {
			let Post = Posted::WinCombo(Combo::InputPanel(view));
			handle(Post, true, &shared, &mut actions);
			assert!(actions.lines.last().unwrap().starts_with(view.shortcut()));
		}
		assert!(actions.input_panels.is_empty());

		for view in [View::Emoji, View::Clipboard] {
			handle(Posted::WinCombo(Combo::InputPanel(view)), false, &shared, &mut actions);
		}
		assert_eq!(actions.input_panels, [View::Emoji, View::Clipboard]);

	}

	#[test]
	fn the_keys_left_to_other_programs_follow_the_shell_and_the_switches() {

		use fw_win::shellhost::ShellMode;
		let On = Settings { dock_enabled: true, dock_leave_win_shift_s: true, dock_leave_win_v: true, ..Default::default() };
		let Win = wanted(&On).0;
		for (Mode, shell) in [(None, false), (Some(ShellMode::Beside), false), (Some(ShellMode::Shell), true)] {
			let Combos = combos_wanted(Win, Mode);
			assert_eq!(Combos, shell);
			let History = clip_panel_takes(View::Clipboard, On.shell_clip_panel, Win, Mode);
			assert_eq!(keys_left(&On, Combos, History), (shell, shell), "{Mode:?}");
		}
		let D = Settings { dock_enabled: true, ..Default::default() };
		assert_eq!(keys_left(&D, true, false), (false, false));
		let Mine = Settings { shell_clip_panel: true, ..On.clone() };
		let History = clip_panel_takes(View::Clipboard, Mine.shell_clip_panel, true, Some(ShellMode::Shell));
		assert!(History);
		assert_eq!(keys_left(&Mine, true, History), (true, false));

	}

	#[test]
	fn both_layers_come_with_the_dock_switch_unless_their_own_values_hold_them_off() {

		let D = Settings::default();
		assert_eq!(wanted(&D), (false, false), "the dock is off: no hook");
		assert_eq!(wanted(&Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap()), (false, false));
		let On = Settings { dock_enabled: true, ..Default::default() };
		assert_eq!(wanted(&On), (true, true));
		let Text = toml::to_string(&On).unwrap();
		let Back = Settings::parse_lenient_pub(&Text).unwrap();
		assert_eq!(wanted(&Back), (true, true));
		assert_eq!(wanted(&Settings::parse_lenient_pub("dock_enabled = true\nshell_win_key = \"evet\"\nshell_own_switcher = 3\n").unwrap()), (false, false));
		let OwnOff = Settings { dock_enabled: true, shell_win_key: true, dock_own_start: false, ..Default::default() };
		assert!(!wanted(&OwnOff).0, "our Start off: the Windows key is Windows' own (issue 155)");
		let One = Settings { dock_enabled: true, shell_win_key: false, ..Default::default() };
		assert_eq!(wanted(&One), (false, true));
		let Old = Settings::parse_lenient_pub("dock_enabled = true\nshell_win_key = false\nshell_own_switcher = false\n").unwrap();
		assert_eq!(wanted(&Old), (false, false));

	}

	#[test]
	fn only_a_one_switches_log_only_mode_on() {

		assert!(log_only_from(Some("1")));
		assert!(log_only_from(Some(" 1 ")));
		assert!(!log_only_from(Some("0")));
		assert!(!log_only_from(Some("true")));
		assert!(!log_only_from(Some("")));
		assert!(!log_only_from(None));

	}

	#[test]
	fn windows_own_start_is_told_from_any_other_window_in_front() {

		assert!(is_windows_start("0x1a2b StartMenuExperienceHost.exe[4120] Windows.UI.Core.CoreWindow 'Başlat'"));
		assert!(is_windows_start("0x77 SearchHost.exe[991] Windows.UI.Core.CoreWindow 'Ara'"));
		assert!(!is_windows_start("0x5 foldwick.exe[10] Zed::Window ''"));
		assert!(!is_windows_start("0x9 chrome.exe[7] Chrome_WidgetWin_1 'start menu experience host - Google'"), "a title does not make it Start");
		assert!(!is_windows_start("none"));

	}

	#[test]
	fn a_tap_toggles_the_start_panel_and_says_so() {

		let mut F = Fake { start_works: true, ..Default::default() };
		handle(Posted::StartTap, false, &shared(), &mut F);
		assert_eq!((F.started, F.windows_started), (1, 0));
		assert_eq!(F.lines, vec!["start: toggled"]);

	}

	#[test]
	fn a_tap_whose_panel_could_not_open_asks_windows_for_its_start_and_does_not_say_toggled() {

		let mut F = Fake { start_works: false, ..Default::default() };
		handle(Posted::StartTap, false, &shared(), &mut F);
		assert_eq!((F.started, F.windows_started), (1, 1));
		assert_eq!(F.lines, vec!["start: our panel could not be opened; Windows' Start was asked for"]);

	}

	#[test]
	fn in_log_only_mode_nothing_is_done_and_the_lines_say_would() {

		let mut F = Fake::default();
		let s = shared();
		handle(Posted::StartTap, true, &s, &mut F);
		handle(Posted::Chord { effect: Effect::Open { scope: Scope::AllWindows, backwards: false }, seq: 1 }, true, &s, &mut F);
		handle(Posted::Chord { effect: Effect::Step { backwards: false }, seq: 1 }, true, &s, &mut F);
		handle(Posted::Chord { effect: Effect::Choose, seq: 1 }, true, &s, &mut F);
		handle(Posted::Chord { effect: Effect::Cancel, seq: 1 }, true, &s, &mut F);
		handle(Posted::Lost, true, &s, &mut F);
		assert_eq!((F.started, F.windows_started, F.opened.len(), F.applied.len(), F.closed), (0, 0, 0, 0, 0), "log-only opens, toggles and applies nothing");
		assert!(F.lines.iter().all(|l| l.contains("would")), "{:?}", F.lines);
		assert_eq!(F.lines.len(), 4);
		assert_eq!(s.take_reset(), None, "and gives nothing up");

	}

	#[test]
	fn the_chord_opens_the_switcher_then_drives_it() {

		let mut F = Fake { can_open: true, ..Default::default() };
		let s = shared();
		handle(Posted::Chord { effect: Effect::Open { scope: Scope::ThisApp, backwards: true }, seq: 4 }, false, &s, &mut F);
		assert_eq!(F.opened, vec![(Scope::ThisApp, true, 4)]);
		handle(Posted::Chord { effect: Effect::Step { backwards: false }, seq: 4 }, false, &s, &mut F);
		handle(Posted::Chord { effect: Effect::Move(Dir::Left), seq: 4 }, false, &s, &mut F);
		handle(Posted::Chord { effect: Effect::Choose, seq: 4 }, false, &s, &mut F);
		assert_eq!(F.applied, vec![Effect::Step { backwards: false }, Effect::Move(Dir::Left), Effect::Choose]);
		assert_eq!(F.lines, vec!["switcher: opened", "switcher: chose"]);
		assert_eq!(s.take_reset(), None);

	}

	#[test]
	fn a_switcher_that_could_not_be_opened_gives_the_chord_up_at_once() {

		let mut F = Fake { can_open: false, ..Default::default() };
		let s = shared();
		handle(Posted::Chord { effect: Effect::Open { scope: Scope::AllWindows, backwards: false }, seq: 9 }, false, &s, &mut F);
		assert_eq!(s.take_reset(), Some(fw_win::winkey::shared::Reset { seq: 9, give_up: true }));
		assert_eq!(F.lines, vec!["switcher: could not be opened; the chord was given up"]);

	}

	#[test]
	fn a_layer_that_lost_track_closes_the_switcher_only_if_one_is_open() {

		let mut F = Fake { switcher_up: true, ..Default::default() };
		let s = shared();
		handle(Posted::Lost, false, &s, &mut F);
		assert_eq!(F.lines, vec!["switcher: closed (the keyboard layer lost track of the chord)"]);
		handle(Posted::Lost, false, &s, &mut F);
		assert_eq!(F.closed, 2);
		assert_eq!(F.lines.len(), 1, "no switcher was open the second time: nothing to say");

	}

	#[test]
	fn no_log_line_names_a_key() {

		let Src = include_str!("keylayer.rs");
		let Code: String = Src.split("#[cfg(test)]").next().unwrap_or(Src).lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
		for Stmt in Code.split("A.log(").skip(1).chain(Code.split("log::").skip(1)) {
			let Line = Stmt.split(';').next().unwrap_or("");
			for Banned in ["vk", "scan", "flags", "Key::", "RawKey", "KeyInput", "{p", "{effect", "{:?}"] {
				assert!(!Line.contains(Banned), "a log line mentions `{Banned}`: {Line}");
			}
		}

	}

	struct SharedProbe(Arc<FakeProbe>);
	impl KeyProbe for SharedProbe {
		fn down(&self, Vk: u32) -> bool {
			self.0.down(Vk)
		}
	}

	#[test]
	fn alt_tab_through_the_service_the_dispatcher_and_the_handler_opens_chooses_and_masks() {

		let Got: Arc<parking_lot::Mutex<Vec<Posted>>> = Default::default();
		let G = Got.clone();
		let Deliver: Deliver = Arc::new(move |P| G.lock().push(P));
		let clock = Arc::new(Clock::manual());
		clock.set(50);
		let Mask = Arc::new(FakeMask::default());
		let mut Svc = KeyService::new(FakeFeed::default(), Mask.clone(), Box::new(SharedProbe(Arc::new(FakeProbe::default()))), Box::new(FakeCanary::default()), Deliver, clock, false);
		Svc.set_wanted(false, true).unwrap();
		let shared = Svc.shared().unwrap();
		let F = Svc.feed_mut();
		F.push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		assert!(F.push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true));
		F.push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, false);
		F.push_raw(VK_LMENU, 0x38, 0, false);
		for _ in 0..400 {
			if Got.lock().len() >= 2 {
				break;
			}
			std::thread::sleep(Duration::from_millis(5));
		}
		let Posts = Got.lock().clone();
		let mut Fake = Fake { can_open: true, ..Default::default() };
		for P in Posts {
			handle(P, false, &shared, &mut Fake);
		}
		assert_eq!(Fake.opened.len(), 1);
		assert_eq!(Fake.applied, vec![Effect::Choose]);
		assert_eq!(Mask.sent(), 1, "the Alt release was masked");

	}

	#[test]
	fn when_the_switcher_cannot_open_the_next_tab_goes_to_windows_through_the_whole_path() {

		let Got: Arc<parking_lot::Mutex<Vec<Posted>>> = Default::default();
		let G = Got.clone();
		let Deliver: Deliver = Arc::new(move |P| G.lock().push(P));
		let clock = Arc::new(Clock::manual());
		clock.set(50);
		let mut Svc = KeyService::new(FakeFeed::default(), Arc::new(FakeMask::default()), Box::new(SharedProbe(Arc::new(FakeProbe::default()))), Box::new(FakeCanary::default()), Deliver, clock, false);
		Svc.set_wanted(true, true).unwrap();
		let shared = Svc.shared().unwrap();
		Svc.feed_mut().push_raw(VK_LMENU, 0x38, LLKHF_ALTDOWN, true);
		assert!(Svc.feed_mut().push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true), "swallowed first");
		for _ in 0..400 {
			if !Got.lock().is_empty() {
				break;
			}
			std::thread::sleep(Duration::from_millis(5));
		}
		let First = Got.lock()[0];
		let mut Fake = Fake { can_open: false, ..Default::default() };
		handle(First, false, &shared, &mut Fake);
		Svc.feed_mut().push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, false);
		assert!(!Svc.feed_mut().push_raw(VK_TAB, 0x0F, LLKHF_ALTDOWN, true), "given up: the next Tab is Windows'");

	}

	#[test]
	fn the_keyboard_layer_calls_no_window_function_of_its_own() {

		let Src = include_str!("keylayer.rs");
		let Code: String = Src.split("#[cfg(test)]").next().unwrap_or(Src).lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
		for Banned in ["SetWindowsHookEx", "SendInput", "RegisterHotKey", "SetWindowPos", "ShowWindow", "PostMessage", "SendMessage"] {
			assert!(!Code.contains(Banned), "{Banned}");
		}

	}

	#[test]
	fn win_e_opens_a_file_window_and_win_d_shows_the_desktop_and_each_says_so() {

		let mut F = Fake::default();
		handle(Posted::WinCombo(fw_win::winkey::Combo::Explorer), false, &shared(), &mut F);
		handle(Posted::WinCombo(fw_win::winkey::Combo::Desktop), false, &shared(), &mut F);
		assert_eq!((F.files, F.desktops), (1, 1));
		assert_eq!(F.lines, vec!["win+e: opened a file window", "win+d: show desktop toggled"]);

	}

	#[test]
	fn win_space_switches_the_layout_and_nothing_in_log_only_mode() {

		let mut F = Fake::default();
		handle(Posted::WinCombo(fw_win::winkey::Combo::NextLayout), true, &shared(), &mut F);
		assert_eq!(F.layouts, 0);
		assert!(F.lines.last().unwrap().contains("would"));
		handle(Posted::WinCombo(fw_win::winkey::Combo::NextLayout), false, &shared(), &mut F);
		assert_eq!(F.layouts, 1);

	}

	#[test]
	fn win_shift_s_starts_the_screen_snip_and_says_so() {

		let mut F = Fake::default();
		handle(Posted::WinCombo(fw_win::winkey::Combo::Snip), false, &shared(), &mut F);
		assert_eq!((F.snips, F.files, F.desktops), (1, 0, 0));
		assert_eq!(F.lines, vec!["win+shift+s: screen snip started"]);

	}

	#[test]
	fn win_r_opens_the_run_dialog_or_falls_back_to_quick_search() {

		let mut IsOk = Fake { run_works: true, ..Default::default() };
		handle(Posted::WinCombo(fw_win::winkey::Combo::Run), false, &shared(), &mut IsOk);
		assert_eq!((IsOk.runs, IsOk.quick_searches), (1, 0));
		assert_eq!(IsOk.lines, vec!["win+r: opened the Run dialog"]);

		let mut Fb = Fake { run_works: false, ..Default::default() };
		handle(Posted::WinCombo(fw_win::winkey::Combo::Run), false, &shared(), &mut Fb);
		assert_eq!((Fb.runs, Fb.quick_searches), (1, 1));
		assert_eq!(Fb.lines, vec!["win+r: Windows' Run dialog could not be opened; quick search was opened"]);

	}

	#[test]
	fn win_i_opens_windows_settings_and_nothing_in_log_only_mode() {

		let mut F = Fake::default();
		handle(Posted::WinCombo(fw_win::winkey::Combo::Settings), true, &shared(), &mut F);
		assert_eq!(F.settings, 0);
		assert!(F.lines.last().unwrap().contains("would"));
		handle(Posted::WinCombo(fw_win::winkey::Combo::Settings), false, &shared(), &mut F);
		assert_eq!(F.settings, 1);
		assert_eq!(F.lines.last().unwrap(), "win+i: opened Windows Settings");

	}

	#[test]
	fn ctrl_shift_esc_opens_the_task_manager_and_says_so() {

		let mut F = Fake::default();
		handle(Posted::TaskManager, false, &shared(), &mut F);
		assert_eq!(F.task_managers, 1);
		assert_eq!(F.lines, vec!["ctrl+shift+esc: the task manager"]);
		let mut F = Fake::default();
		handle(Posted::TaskManager, true, &shared(), &mut F);
		assert_eq!(F.task_managers, 0, "log only: nothing opens");

	}

	#[test]
	fn ctrl_shift_esc_is_taken_by_one_process_only_and_only_with_the_add_on() {

		use super::{Role, task_manager_wanted};
		assert!(!task_manager_wanted(Role::Dock, false, true, true), "the setting is off: never");
		assert!(!task_manager_wanted(Role::Dock, true, false, true) && !task_manager_wanted(Role::Main, true, false, false), "no add-on: Windows keeps the key");
		assert!(task_manager_wanted(Role::Dock, true, true, true), "the dock runs: the dock takes it");
		assert!(!task_manager_wanted(Role::Main, true, true, true), "... and the file manager leaves it to the dock");
		assert!(task_manager_wanted(Role::Main, true, true, false), "no dock: the file manager takes it");

	}

	#[test]
	fn win_s_opens_the_docks_search_and_says_so() {

		let mut F = Fake::default();
		handle(Posted::WinCombo(fw_win::winkey::Combo::Search), false, &shared(), &mut F);
		assert_eq!((F.searches, F.snips), (1, 0));
		assert_eq!(F.lines, vec!["win+s: the dock's search"]);
		let mut F = Fake::default();
		handle(Posted::WinCombo(fw_win::winkey::Combo::Search), true, &shared(), &mut F);
		assert_eq!(F.searches, 0, "log only: nothing opens");

	}

	#[test]
	fn win_a_and_win_n_open_the_docks_panels_and_say_so() {

		let mut F = Fake::default();
		handle(Posted::WinCombo(fw_win::winkey::Combo::ControlCentre), false, &shared(), &mut F);
		handle(Posted::WinCombo(fw_win::winkey::Combo::Notifications), false, &shared(), &mut F);
		assert_eq!(F.lines, vec!["win+a: the dock's control centre", "win+n: the dock's notifications"]);
		let mut F = Fake::default();
		handle(Posted::WinCombo(fw_win::winkey::Combo::ControlCentre), true, &shared(), &mut F);
		handle(Posted::WinCombo(fw_win::winkey::Combo::Notifications), true, &shared(), &mut F);
		assert_eq!(F.lines, vec!["win+a: would open the dock's control centre (log only)", "win+n: would open the dock's notifications (log only)"]);

	}

	#[test]
	fn in_log_only_mode_the_chords_open_and_toggle_nothing() {

		let mut F = Fake::default();
		handle(Posted::WinCombo(fw_win::winkey::Combo::Explorer), true, &shared(), &mut F);
		handle(Posted::WinCombo(fw_win::winkey::Combo::Desktop), true, &shared(), &mut F);
		handle(Posted::WinCombo(fw_win::winkey::Combo::Run), true, &shared(), &mut F);
		handle(Posted::WinCombo(fw_win::winkey::Combo::Snip), true, &shared(), &mut F);
		assert_eq!((F.files, F.desktops, F.runs, F.quick_searches, F.snips), (0, 0, 0, 0, 0));
		assert!(F.lines.iter().all(|l| l.contains("would")), "{:?}", F.lines);

	}

	#[test]
	fn the_chords_are_ours_only_with_the_switch_on_and_no_explorer_as_the_shell() {

		use fw_win::shellhost::ShellMode::{Beside, Shell};
		assert!(combos_wanted(true, Some(Shell)));
		assert!(!combos_wanted(true, Some(Beside)), "Explorer answers them itself");
		assert!(!combos_wanted(true, None), "the host has not looked yet: left to Windows");
		assert!(!combos_wanted(false, Some(Shell)), "the switch is off");

	}

	#[test]
	fn an_exclusive_full_screen_program_keeps_alt_tab_for_windows_only_while_explorer_is_there() {

		use fw_win::shellhost::ShellMode::{Beside, Shell};
		assert!(windows_switcher_takes_full_screen(true, Some(Beside)), "Explorer's switcher takes an exclusive full-screen program out of full screen");
		assert!(windows_switcher_takes_full_screen(true, None), "the host has not looked yet: left to Windows, as before");
		assert!(!windows_switcher_takes_full_screen(true, Some(Shell)), "as the shell nothing else answers Alt+Tab: ours opens");
		assert!(!windows_switcher_takes_full_screen(false, Some(Beside)) && !windows_switcher_takes_full_screen(false, Some(Shell)), "a borderless full-screen window (not exclusive) never takes Alt+Tab for Windows");

	}

	#[test]
	fn the_ready_line_says_what_each_key_does_and_names_no_key_code() {

		assert_eq!(ready_line(true, false, true, false), "keys: ready - a tap of the Windows key opens our Start panel; Win+E opens a file window, Win+D shows the desktop, Win+R opens Run, Win+Shift+S starts the screen snip, and Win+. and Win+V ask for the Windows input panel");
		assert_eq!(ready_line(true, true, false, false), "keys: ready - a tap of the Windows key opens our Start panel; Win+E, Win+D, Win+R, Win+Shift+S, Win+. and Win+V are left to Explorer; Alt+Tab opens our switcher");
		assert_eq!(ready_line(false, true, false, true), "keys: ready - Alt+Tab opens our switcher (log only: nothing is swallowed, sent or opened)");

	}
}

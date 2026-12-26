use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use gpui::App;
use fw_win::dock::layout::Rect;
use fw_win::shellhost::ShellMode;
use fw_win::shellhost::appcmd::{Shell, shell_now};
use fw_win::shellhost::minimized::{self, MetricsApi, MinimizedKeeper, SystemMetrics};
use fw_win::shellhost::shellhook::ShellHook;
use fw_win::shellhost::workarea::{Done, ShellState, SystemSetter, SystemShell, WorkAreaKeeper};

use crate::settings::Settings;

pub const ENV_WORK_AREA: &str = "FOLDWICK_SET_WORKAREA";

pub fn work_area_wanted(Value: Option<&str>) -> bool {
	Value.is_none_or(|V| V.trim() != "0")
}

static CURRENT: AtomicU8 = AtomicU8::new(255u8);

fn code(M: ShellMode) -> u8 {
	match M {
		ShellMode::Beside => 0,
		ShellMode::Shell => 1,
	}
}

pub fn current() -> Option<ShellMode> {
	match CURRENT.load(Ordering::Relaxed) {
		0 => Some(ShellMode::Beside),
		1 => Some(ShellMode::Shell),
		_ => None,
	}
}

pub fn init(Mode: ShellMode) {
	CURRENT.store(code(Mode), Ordering::Relaxed);
}

pub fn change_line(Before: Option<ShellMode>, Now: ShellMode) -> Option<String> {
	match Before {
		Some(B) if B == Now => None,
		Some(B) => Some(format!("shell host: mode {} -> {}", B.name(), Now.name())),
		None => Some(format!("shell host: mode {}", Now.name())),
	}
}

static HOOK: Mutex<Option<ShellHook>> = Mutex::new(None);
static WORK: Mutex<Vec<(String, WorkAreaKeeper)>> = Mutex::new(Vec::new());
static HOLDS: AtomicBool = AtomicBool::new(false);

pub fn holds_edges() -> bool {
	HOLDS.load(Ordering::Relaxed)
}
static MINIMIZED: Mutex<Option<MinimizedKeeper>> = Mutex::new(None);

pub fn start(Cx: &mut App) {

	sync_keys(Cx);
	sync_minimized();
	sync_work_area(Cx);

}

pub fn on_shell_changed(Mode: ShellMode, Cx: &mut App) {

	if let Some(L) = change_line(current(), Mode) {
		log::info!("{L}");
	}
	CURRENT.store(code(Mode), Ordering::Relaxed);
	super::cover::shell_changed(Cx);
	super::keylayer::shell_changed(Cx);
	sync_keys(Cx);
	sync_minimized();
	sync_work_area(Cx);

}

pub fn layout_changed(Cx: &mut App) {
	sync_work_area(Cx);
}

const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

fn run_waiting(Name: &str, Wait: std::time::Duration, Job: impl FnOnce() + Send + 'static) -> bool {

	let (Tx, Rx) = std::sync::mpsc::channel::<()>();
	let Spawned = std::thread::Builder::new().name(Name.into()).spawn(move || {
		Job();
		let _ = Tx.send(());
	});
	Spawned.is_ok() && Rx.recv_timeout(Wait).is_ok()

}

pub fn stop(Cx: &mut App) {

	let _ = Cx;
	let done = run_waiting("fw-live-stop", STOP_WAIT, || {
		*HOOK.lock().unwrap_or_else(|P| P.into_inner()) = None;
		if let Some(Line) = minimized_stop(&mut MINIMIZED.lock().unwrap_or_else(|P| P.into_inner()), &SystemShell, &mut SystemMetrics) {
			log::info!("{Line}");
		}
		let mut G = WORK.lock().unwrap_or_else(|P| P.into_inner());
		if G.iter().any(|(_, K)| K.active()) {
			let Displays = fw_win::dock::monitors::displays();
			for (Name, K) in G.iter_mut().filter(|(_, K)| K.active()) {
				if let Some(D) = Displays.iter().find(|D| D.name == *Name) {
					let done = K.apply(&SystemShell, &mut SystemSetter, None, D.info.rect, D.info.work);
					log::info!("work area of {Name}: on stop {done:?}");
				}
			}
		}
		G.clear();
		HOLDS.store(false, Ordering::Relaxed);
	});
	if !done {
		log::warn!("shell host: the hook and the work area were still being given back after {} s; the host goes on", STOP_WAIT.as_secs());
	}
	fw_win::dock::system::set_own_band(None);

}

fn keys_wanted(PartOn: bool, shell: Shell) -> bool {
	PartOn && shell == Shell::Nobody
}

fn sync_keys(Cx: &mut App) {

	let PartOn = Cx.try_global::<Settings>().is_some_and(|S| crate::dock::parts::runs(S, crate::dock::parts::Part::VolumeKeys));
	let Spawned = std::thread::Builder::new().name("fw-keys-sync".into()).spawn(move || {
		let Want = keys_wanted(PartOn, shell_now());
		let mut G = HOOK.lock().unwrap_or_else(|P| P.into_inner());
		match (Want, G.is_some()) {
			(true, false) => match ShellHook::start() {
				Ok(H) => {
					*G = Some(H);
					log::info!("shell host: no shell window - the media and volume keys are taken");
				}
				Err(E) => log::warn!("shell host: the media keys could not be taken: {E:#}"),
			},
			(false, true) => {
				*G = None;
				log::info!("shell host: a shell window is there - the media and volume keys are left to it");
			}
			_ => {}
		}
	});
	if let Err(E) = Spawned {
		log::warn!("shell host: the key watcher thread did not start: {E}");
	}

}

fn sync_minimized() {

	if minimized::left_alone(std::env::var(minimized::ENV_KEEP).ok().as_deref()) {
		return;
	}
	let Spawned = std::thread::Builder::new().name("fw-minimized-sync".into()).spawn(|| {
		let mut G = MINIMIZED.lock().unwrap_or_else(|P| P.into_inner());
		if let Some(Line) = minimized_sync(&mut G, &SystemShell, &mut SystemMetrics) {
			log::info!("{Line}");
		}
		let Moved = minimized::park_shown_bars();
		if Moved > 0 {
			log::info!("shell host: {Moved} minimized window(s) still shown as title bars were hidden");
		}
	});
	if let Err(E) = Spawned {
		log::warn!("shell host: the minimized-windows thread did not start: {E}");
	}

}

fn minimized_sync(Slot: &mut Option<MinimizedKeeper>, State: &dyn ShellState, Api: &mut dyn MetricsApi) -> Option<&'static str> {

	let K = Slot.get_or_insert_with(MinimizedKeeper::new);
	let Was = K.active();
	match K.apply(State, Api, true) {
		minimized::Done::Hidden => Some("shell host: no shell window - minimized windows are hidden, as a shell does"),
		minimized::Done::Restored => Some("shell host: another shell is there - the minimized windows setting is back as it was"),
		minimized::Done::Nothing if Was && !K.active() => Some("shell host: a shell window is there - minimized windows are left to it"),
		minimized::Done::Nothing => None,
	}

}

fn minimized_stop(Slot: &mut Option<MinimizedKeeper>, State: &dyn ShellState, Api: &mut dyn MetricsApi) -> Option<String> {

	let K = Slot.as_mut().filter(|K| K.active())?;
	Some(format!("minimized windows: on stop {:?}", K.apply(State, Api, false)))

}

fn band_thickness(Cx: &App) -> Option<i32> {

	let S = Cx.try_global::<Settings>()?;
	if !S.dock_reserve {
		return None;
	}
	let M = fw_win::dock::primary_monitor()?;
	let Unit = fw_win::dock::size::unit(M.scale(), S.dock_size.factor());
	let SideFactor = fw_win::dock::size_live::factor(crate::dock::size_pref::side_permille(S.dock_side_same, S.dock_side_size, S.dock_size));
	let SideUnit = fw_win::dock::size::unit(M.scale(), SideFactor);
	Some(crate::dock::size_pref::band_thickness_for(Unit, SideUnit, S.dock_position == crate::settings::DockPosition::Right, false))

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkWant {
	pub name: String,
	pub primary: bool,
	pub monitor: Rect,
	pub work: Rect,
	pub band: i32,
}

pub fn work_plan(Displays: &[fw_win::dock::monitors::Display], Home: Option<i32>, Others: &[(String, i32)], Docked: &[String]) -> Vec<WorkWant> {
	Displays
		.iter()
		.filter_map(|D| {
			let Band = if D.primary {
				Some(Home.unwrap_or(0))
			} else if let Some((_, B)) = Others.iter().find(|(N, _)| *N == D.name) {
				Some(*B)
			} else if Docked.iter().any(|N| *N == D.name) {
				Some(0)
			} else {
				None
			}?;
			Some(WorkWant { name: D.name.clone(), primary: D.primary, monitor: D.info.rect, work: D.info.work, band: Band })
		})
		.collect()
}

fn sync_work_area(Cx: &App) {

	if !work_area_wanted(std::env::var(ENV_WORK_AREA).ok().as_deref()) {
		return;
	}
	if current() != Some(ShellMode::Shell) && !holds_edges() {
		return;
	}
	let Home = super::taskbar_hide::current_band().unwrap_or_else(|| band_thickness(Cx));
	let Others = super::taskbar_hide::other_bands();
	let Docked = crate::dock::secondary_dock_monitors(Cx);
	let Edge = crate::dock::dock_edge(Cx);
	let Spawned = std::thread::Builder::new().name("fw-workarea-sync".into()).spawn(move || {
		let mut G = WORK.lock().unwrap_or_else(|P| P.into_inner());
		let Displays = fw_win::dock::monitors::displays();
		if !fw_win::dock::monitors::usable(&Displays) {
			return;
		}
		if shell_now() != Shell::Nobody {
			for (Name, K) in G.iter_mut() {
				if let Some(D) = Displays.iter().find(|D| D.name == *Name) {
					let _ = K.apply(&SystemShell, &mut SystemSetter, None, D.info.rect, D.info.work);
				}
			}
			G.clear();
			HOLDS.store(false, Ordering::Relaxed);
			fw_win::dock::system::set_own_band(None);
			return;
		}
		let Plan = work_plan(&Displays, Home, &Others, &Docked);
		for (Name, K) in G.iter_mut() {
			if K.active()
				&& !Plan.iter().any(|W| W.name == *Name)
				&& let Some(D) = Displays.iter().find(|D| D.name == *Name)
			{
				let done = K.apply(&SystemShell, &mut SystemSetter, None, D.info.rect, D.info.work);
				log::info!("work area of {Name}: {done:?}");
			}
		}
		G.retain(|(Name, _)| Plan.iter().any(|W| W.name == *Name));
		if let Some(W) = Plan.iter().find(|W| W.primary) {
			let M = fw_win::dock::layout::edge_axes(W.monitor, Edge);
			fw_win::dock::system::set_own_band(Some(fw_win::dock::layout::edge_axes(Rect { top: M.bottom - W.band.max(1), ..M }, Edge)));
		}
		HOLDS.store(!Plan.is_empty(), Ordering::Relaxed);
		for W in &Plan {
			if !G.iter().any(|(N, _)| *N == W.name) {
				G.push((W.name.clone(), WorkAreaKeeper::new()));
			}
			let Some((_, K)) = G.iter_mut().find(|(N, _)| *N == W.name) else { continue };
			match K.apply_on(&SystemShell, &mut SystemSetter, Some(W.band), W.monitor, W.work, Edge) {
				Done::Nothing => {}
				done => log::info!("work area of {}: {done:?}", W.name),
			}
		}
		HOLDS.store(G.iter().any(|(_, K)| K.active()), Ordering::Relaxed);
		let HomeHeld = Plan.iter().find(|W| W.primary).is_some_and(|W| G.iter().any(|(N, K)| *N == W.name && K.active()));
		if !HomeHeld {
			fw_win::dock::system::set_own_band(None);
		}
	});
	if let Err(E) = Spawned {
		log::warn!("work area: the thread did not start: {E}");
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_work_area_is_kept_unless_a_zero_forbids_it() {

		assert!(work_area_wanted(None));
		assert!(work_area_wanted(Some("")));
		assert!(work_area_wanted(Some("1")));
		assert!(work_area_wanted(Some("true")));
		assert!(!work_area_wanted(Some("0")));
		assert!(!work_area_wanted(Some(" 0 ")));

	}

	fn display(Name: &str, Primary: bool, rect: Rect, Work: Rect) -> fw_win::dock::monitors::Display {
		fw_win::dock::monitors::Display { name: Name.into(), info: fw_win::dock::MonitorInfo { handle: 1, rect, work: Work, dpi: 96 }, primary: Primary }
	}

	#[test]
	fn every_monitor_with_a_dock_band_is_kept_and_the_primary_always() {

		let (M1, M2) = (Rect::new(0, 0, 2560, 1440), Rect::new(2560, -618, 4000, 1942));
		let D = [display("A", true, M1, Rect { bottom: 1392, ..M1 }), display("B", false, M2, Rect { bottom: 1894, ..M2 })];
		let Plan = work_plan(&D, Some(78), &[("B".into(), 78)], &[]);
		assert_eq!(Plan.len(), 2);
		assert_eq!((Plan[0].name.as_str(), Plan[0].primary, Plan[0].band, Plan[0].work.bottom), ("A", true, 78, 1392));
		assert_eq!((Plan[1].name.as_str(), Plan[1].primary, Plan[1].band), ("B", false, 78));
		let Plan = work_plan(&D, Some(78), &[], &["B".into()]);
		assert_eq!(Plan.iter().map(|w| (w.name.as_str(), w.band)).collect::<Vec<_>>(), [("A", 78), ("B", 0)]);
		assert_eq!(Plan[1].work.bottom, 1894, "the monitor's own old work area is kept as the before value");
		assert_eq!(work_plan(&D, Some(78), &[], &[]).iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["A"]);
		assert_eq!(work_plan(&D, None, &[], &[]).iter().map(|w| (w.name.as_str(), w.band)).collect::<Vec<_>>(), [("A", 0)]);

	}

	#[test]
	fn the_volume_keys_are_taken_only_with_the_part_on_and_no_shell() {

		assert!(keys_wanted(true, Shell::Nobody));
		assert!(!keys_wanted(true, Shell::Explorer), "Explorer answers beside itself");
		assert!(!keys_wanted(true, Shell::Foreign), "another shell answers beside itself");
		assert!(!keys_wanted(false, Shell::Nobody), "held off: the keys stay dead, as the override intends");

	}

	#[test]
	fn a_change_of_the_mode_is_said_once_and_the_same_mode_is_silent() {

		assert_eq!(change_line(None, ShellMode::Beside).as_deref(), Some("shell host: mode beside"));
		assert_eq!(change_line(Some(ShellMode::Beside), ShellMode::Shell).as_deref(), Some("shell host: mode beside -> shell"));
		assert_eq!(change_line(Some(ShellMode::Shell), ShellMode::Beside).as_deref(), Some("shell host: mode shell -> beside"));
		assert_eq!(change_line(Some(ShellMode::Shell), ShellMode::Shell), None);

	}

	#[test]
	fn a_stop_job_that_hangs_does_not_hold_the_caller_for_longer_than_the_wait() {

		let T0 = std::time::Instant::now();
		let Finished = run_waiting("t-hang", std::time::Duration::from_millis(100), || std::thread::sleep(std::time::Duration::from_secs(3)));
		assert!(!Finished, "a job that outlasts the wait is reported as unfinished");
		assert!(T0.elapsed() < std::time::Duration::from_secs(2), "the caller was held for {:?}", T0.elapsed());
		assert!(run_waiting("t-quick", std::time::Duration::from_secs(5), || {}), "a job that is done in time is reported as done");

	}

	struct FakeState(std::cell::Cell<fw_win::shellhost::appcmd::Shell>);
	impl ShellState for FakeState {
		fn shell(&self) -> fw_win::shellhost::appcmd::Shell {
			self.0.get()
		}
	}
	struct FakeMetrics {
		now: minimized::Metrics,
		writes: u32,
	}
	impl MetricsApi for FakeMetrics {
		fn get(&mut self) -> Option<minimized::Metrics> {
			Some(self.now)
		}
		fn set(&mut self, M: minimized::Metrics, _why: minimized::Write) -> bool {

			self.now = M;
			self.writes += 1;
			true

		}
	}

	#[test]
	fn the_hosts_minimized_windows_wiring_hides_with_no_shell_leaves_a_shell_alone_and_puts_the_old_value_back_on_stop() {

		use fw_win::shellhost::appcmd::Shell;
		let Before = minimized::Metrics { width: 160, horz_gap: 4, vert_gap: 4, arrange: 0 };
		let State = FakeState(std::cell::Cell::new(Shell::Nobody));
		let mut Api = FakeMetrics { now: Before, writes: 0 };
		let mut Slot: Option<MinimizedKeeper> = None;
		State.0.set(Shell::Explorer);
		assert_eq!(minimized_sync(&mut Slot, &State, &mut Api), None);
		assert_eq!(Api.writes, 0);
		State.0.set(Shell::Nobody);
		assert!(minimized_sync(&mut Slot, &State, &mut Api).unwrap().contains("hidden"));
		assert!(Api.now.hidden() && Api.writes == 1);
		assert_eq!(minimized_sync(&mut Slot, &State, &mut Api), None, "asked again, nothing more is written");
		assert_eq!(Api.writes, 1);
		State.0.set(Shell::Explorer);
		assert!(minimized_sync(&mut Slot, &State, &mut Api).unwrap().contains("left to it"));
		assert_eq!(Api.writes, 1);
		assert_eq!(minimized_stop(&mut Slot, &State, &mut Api), None, "nothing is held any more, so nothing is put back");
		Api.now = Before;
		State.0.set(Shell::Nobody);
		assert!(minimized_sync(&mut Slot, &State, &mut Api).is_some());
		assert!(Api.now.hidden());
		let Line = minimized_stop(&mut Slot, &State, &mut Api).expect("the stop puts them back");
		assert!(Line.contains("Restored"), "{Line}");
		assert_eq!(Api.now, Before);

	}

	#[test]
	fn the_real_minimized_metrics_writer_is_reached_only_from_here_and_off_the_interface_thread() {

		let Here = include_str!("live.rs");
		let Code = &Here[..Here.find("#[cfg(test)]").unwrap()];
		assert_eq!(Code.matches("SystemMetrics").count(), 3, "the import and the two uses, in stop and in sync_minimized");
		let Sync = &Code[Code.find("fn sync_minimized").unwrap()..];
		assert!(Sync[..1200].contains("thread::Builder"), "a worker thread");
		for Other in [include_str!("mod.rs"), include_str!("cover.rs"), include_str!("../dock/host.rs"), include_str!("../lib.rs")] {
			assert!(!Other.contains("SystemMetrics"), "another file reaches the real writer");
		}

	}

	#[test]
	fn the_current_mode_follows_what_it_is_told() {

		init(ShellMode::Beside);
		assert_eq!(current(), Some(ShellMode::Beside));
		init(ShellMode::Shell);
		assert_eq!(current(), Some(ShellMode::Shell));
		init(ShellMode::Beside);

	}

	#[test]
	fn the_real_work_area_setter_is_reached_only_from_here_and_only_with_no_shell() {

		let Here = include_str!("live.rs");
		let Code = &Here[..Here.find("#[cfg(test)]").unwrap()];
		assert_eq!(Code.matches("SystemSetter").count(), 5, "the import, the use in stop and the three in sync_work_area");
		let Sync = &Code[Code.find("fn sync_work_area").unwrap()..];
		assert!(Sync[..200].contains("work_area_wanted"), "the variable is checked first");
		let (Mode, Thread) = (Sync.find("current() != Some(ShellMode::Shell)").unwrap(), Sync.find("thread::Builder").unwrap());
		assert!(Mode < Thread, "beside Explorer nothing starts");
		for Other in [include_str!("mod.rs"), include_str!("cover.rs"), include_str!("../dock/host.rs"), include_str!("../lib.rs")] {
			assert!(!Other.contains("SystemSetter"), "another file reaches the real setter");
		}

	}
}

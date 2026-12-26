use super::traits::{Broadcast, TrayWindow};

pub const TICK_MS: u32 = 250;
pub const MIRROR_EVERY: u32 = 16;
pub const SWEEP_EVERY: u32 = 20;
pub const EXPLORER_WAIT_MAX_POLLS: u32 = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplorerWait {
	Found(isize),
	Cancelled,
	TimedOut,
}

pub fn should_wait_for_explorer(ShellMode: bool, ExplorerTray: Option<isize>) -> bool {
	!ShellMode && ExplorerTray.is_none()
}

pub fn wait_for_explorer(
	MaxPolls: u32,
	mut Probe: impl FnMut() -> Option<isize>,
	mut OnPoll: impl FnMut(),
	mut WaitCancel: impl FnMut() -> bool,
) -> ExplorerWait {

	for _ in 0..MaxPolls {
		OnPoll();
		if let Some(Hwnd) = Probe() {
			return ExplorerWait::Found(Hwnd);
		}
		if WaitCancel() {
			return ExplorerWait::Cancelled;
		}
	}
	OnPoll();
	match Probe() {
		Some(Hwnd) => ExplorerWait::Found(Hwnd),
		None => ExplorerWait::TimedOut,
	}

}

pub fn should_mirror_prop(Name: &str) -> bool {
	matches!(Name, "TaskbandHWND" | "TaskbarMonitor" | "TaskbarVisible" | "IsAutoHideEnabled" | "LastAutoHideBarStuckMonitor") || Name.starts_with("TaskbarDPI_")
}

pub fn props_to_remove(Ours: &[Vec<u16>], Explorer: &[Vec<u16>]) -> Vec<Vec<u16>> {

	if Explorer.is_empty() {
		return Vec::new();
	}
	Ours.iter().filter(|O| !Explorer.contains(O)).cloned().collect()

}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickWork {
	pub raised: bool,
	pub mirrored: bool,
	pub sweep: bool,
}

pub struct Lifecycle<W: TrayWindow, B: Broadcast> {
	window: W,
	broadcast: B,
	started: bool,
	ticks: u32,
	broadcast_on_start: bool,
}

impl<W: TrayWindow, B: Broadcast> Lifecycle<W, B> {
	pub fn new(Window: W, Broadcast: B, BroadcastOnStart: bool) -> Lifecycle<W, B> {
		Lifecycle { window: Window, broadcast: Broadcast, started: false, ticks: 0, broadcast_on_start: BroadcastOnStart }
	}

	pub fn start(&mut self, ExplorerTray: Option<isize>) -> Result<(), String> {

		if self.started {
			return Ok(());
		}
		self.window.create()?;
		self.started = true;
		self.window.mirror(ExplorerTray);
		if self.broadcast_on_start {
			self.broadcast.taskbar_created();
		}
		Ok(())

	}

	pub fn stop(&mut self) {

		if !self.started {
			self.window.destroy();
			return;
		}
		self.started = false;
		self.window.destroy();
		self.broadcast.taskbar_created();

	}

	pub fn is_started(&self) -> bool {
		self.started
	}

	pub fn window(&self) -> &W {
		&self.window
	}

	pub fn window_mut(&mut self) -> &mut W {
		&mut self.window
	}

	pub fn next_tick_mirrors(&self) -> bool {
		self.started && self.ticks.wrapping_add(1).is_multiple_of(MIRROR_EVERY)
	}

	pub fn tick(&mut self, ExplorerTray: Option<isize>) -> TickWork {

		if !self.started {
			return TickWork::default();
		}
		self.ticks = self.ticks.wrapping_add(1);
		let mut Work = TickWork { raised: self.keep_first(), ..TickWork::default() };
		if self.ticks.is_multiple_of(MIRROR_EVERY) {
			self.window.mirror(ExplorerTray);
			Work.mirrored = true;
		}
		Work.sweep = self.ticks.is_multiple_of(SWEEP_EVERY);
		Work

	}

	pub fn keep_first(&mut self) -> bool {

		if !self.started || self.window.is_first() {
			return false;
		}
		self.window.raise();
		true

	}

	pub fn on_taskbar_created(&mut self, ExplorerTray: Option<isize>) {

		if !self.started {
			return;
		}
		if !self.window.is_first() {
			self.window.raise();
		}
		self.window.mirror(ExplorerTray);

	}
}

impl<W: TrayWindow, B: Broadcast> Drop for Lifecycle<W, B> {
	fn drop(&mut self) {
		self.stop();
	}
}

#[cfg(test)]
mod tests {
	use super::super::fakes::{CallLog, FakeBroadcast, FakeWindow, new_log};
	use super::*;

	fn make(Log: &CallLog, BroadcastOnStart: bool) -> (Lifecycle<FakeWindow, FakeBroadcast>, FakeWindow) {

		let w = FakeWindow::new(Log.clone());
		(Lifecycle::new(w.clone(), FakeBroadcast { log: Log.clone() }, BroadcastOnStart), w)

	}

	#[test]
	fn only_facts_about_the_taskbar_are_copied() {

		let All = [
			"LastAutoHideBarStuckMonitor",
			"AllowConsentToStealFocus",
			"TaskbarDPI_NotificationArea",
			"TaskbarDPI_Deskband",
			"TaskbarDPI_AllTaskbars",
			"TaskbarMonitor",
			"TaskbarVisible",
			"IsAutoHideEnabled",
			"MSAA_*FCFFFFFF00000000",
			"TaskbandHWND",
			"SysSetRedraw",
			"OleEndPointID",
			"OleDropTargetInterface",
			"WindowOnEdge:03300e5f:3",
			"WindowOnEdge:306b21a5:0",
		];
		let Copied: Vec<&str> = All.iter().copied().filter(|N| should_mirror_prop(N)).collect();
		assert_eq!(
			Copied,
			vec!["LastAutoHideBarStuckMonitor", "TaskbarDPI_NotificationArea", "TaskbarDPI_Deskband", "TaskbarDPI_AllTaskbars", "TaskbarMonitor", "TaskbarVisible", "IsAutoHideEnabled", "TaskbandHWND"]
		);
		assert!(should_mirror_prop("TaskbandHWND"), "the one that matters most");
		assert!(!should_mirror_prop("taskbandhwnd"), "names compare exactly");
		assert!(!should_mirror_prop(""));

	}

	#[test]
	fn a_property_explorer_withdrew_is_removed_from_ours() {

		let N = |T: &str| -> Vec<u16> { T.encode_utf16().chain([0]).collect() };
		let Ours = vec![N("TaskbandHWND"), N("TaskbarVisible")];
		assert_eq!(props_to_remove(&Ours, &[N("TaskbandHWND"), N("SysSetRedraw")]), vec![N("TaskbarVisible")]);
		assert!(props_to_remove(&Ours, &[N("TaskbarVisible"), N("TaskbandHWND")]).is_empty());
		assert!(props_to_remove(&Ours, &[]).is_empty(), "an empty list is a failed enumeration, not a withdrawal of everything");
		assert!(props_to_remove(&[], &[N("TaskbandHWND")]).is_empty());

	}

	#[test]
	fn start_makes_the_window_then_asks_for_the_icons() {

		let Log = new_log();
		let (mut L, _w) = make(&Log, true);
		L.start(Some(5)).unwrap();
		assert_eq!(*Log.lock(), vec!["window created", "window mirrored Some(5)", "broadcast TaskbarCreated"]);
		assert!(L.is_started());

	}

	#[test]
	fn stop_destroys_the_window_before_it_broadcasts() {

		let Log = new_log();
		let (mut L, w) = make(&Log, true);
		L.start(None).unwrap();
		Log.lock().clear();
		L.stop();
		assert_eq!(*Log.lock(), vec!["window destroyed", "broadcast TaskbarCreated"], "the order is the point");
		assert!(!w.exists());
		Log.lock().clear();
		L.stop();
		assert!(Log.lock().is_empty());

	}

	#[test]
	fn drop_is_a_stop() {

		let Log = new_log();
		let (mut L, w) = make(&Log, false);
		L.start(None).unwrap();
		Log.lock().clear();
		drop(L);
		assert_eq!(*Log.lock(), vec!["window destroyed", "broadcast TaskbarCreated"]);
		assert!(!w.exists());

	}

	#[test]
	fn a_window_that_cannot_be_made_broadcasts_nothing_then_or_later() {

		let Log = new_log();
		let (mut L, w) = make(&Log, true);
		w.fail_create();
		assert!(L.start(None).is_err());
		assert!(!L.is_started());
		L.stop();
		drop(L);
		assert!(Log.lock().is_empty(), "no window, no broadcast: {:?}", Log.lock());

	}

	#[test]
	fn the_start_broadcast_can_be_left_out_but_the_stop_one_cannot() {

		let Log = new_log();
		let (mut L, _w) = make(&Log, false);
		L.start(None).unwrap();
		assert!(!Log.lock().iter().any(|e| e.starts_with("broadcast")));
		L.stop();
		assert!(Log.lock().iter().any(|e| e.starts_with("broadcast")));

	}

	#[test]
	fn start_twice_is_one_start() {

		let Log = new_log();
		let (mut L, _w) = make(&Log, true);
		L.start(None).unwrap();
		L.start(None).unwrap();
		assert_eq!(Log.lock().iter().filter(|e| e.as_str() == "window created").count(), 1);
		assert_eq!(Log.lock().iter().filter(|e| e.starts_with("broadcast")).count(), 1);

	}

	#[test]
	fn the_tick_raises_only_when_ours_is_not_first() {

		let Log = new_log();
		let (mut L, w) = make(&Log, false);
		L.start(None).unwrap();
		Log.lock().clear();
		assert_eq!(L.tick(None), TickWork::default());
		assert!(Log.lock().is_empty());
		w.set_first(false);
		let T = L.tick(None);
		assert!(T.raised);
		assert_eq!(*Log.lock(), vec!["window raised"]);
		assert!(L.tick(None) == TickWork::default(), "raised once, first now");

	}

	#[test]
	fn keeping_first_raises_only_a_started_window_that_lost_the_place() {

		let Log = new_log();
		let (mut L, w) = make(&Log, false);
		w.set_first(false);
		assert!(!L.keep_first(), "not started: nothing to keep in front");
		L.start(None).unwrap();
		Log.lock().clear();
		w.set_first(true);
		assert!(!L.keep_first());
		assert!(Log.lock().is_empty());
		w.set_first(false);
		assert!(L.keep_first());
		assert_eq!(*Log.lock(), vec!["window raised"]);
		assert!(!L.keep_first(), "first again after the raise");

	}

	#[test]
	fn mirror_and_sweep_follow_their_counts() {

		let Log = new_log();
		let (mut L, _w) = make(&Log, false);
		L.start(None).unwrap();
		let mut Mirrors = vec![];
		let mut Sweeps = vec![];
		for N in 1..=80u32 {
			let T = L.tick(Some(9));
			if T.mirrored {
				Mirrors.push(N);
			}
			if T.sweep {
				Sweeps.push(N);
			}
		}
		assert_eq!(Mirrors, vec![16, 32, 48, 64, 80]);
		assert_eq!(Sweeps, vec![20, 40, 60, 80]);

	}

	#[test]
	fn next_tick_mirrors_matches_tick_schedule_across_cycles_and_resets() {

		let Log = new_log();
		let (mut L, _w) = make(&Log, false);
		assert!(!L.next_tick_mirrors(), "stopped lifecycle never mirrors");
		assert!(!L.tick(Some(9)).mirrored);

		L.start(None).unwrap();
		Log.lock().clear();
		for _ in 1..=80u32 {
			let Expected = L.next_tick_mirrors();
			let T = L.tick(Expected.then_some(9));
			assert_eq!(T.mirrored, Expected);
			let MirroredNow = Log.lock().iter().any(|E| E == "window mirrored Some(9)");
			assert_eq!(MirroredNow, Expected);
			Log.lock().clear();
		}

		L.ticks = u32::MAX;
		assert!(L.next_tick_mirrors());
		assert!(L.tick(Some(9)).mirrored);

		L.stop();
		assert!(!L.next_tick_mirrors());
		assert!(!L.tick(Some(9)).mirrored);

		L.start(None).unwrap();
		Log.lock().clear();
		for _ in 1..=(MIRROR_EVERY * 2) {
			let Expected = L.next_tick_mirrors();
			let T = L.tick(Expected.then_some(9));
			assert_eq!(T.mirrored, Expected);
		}

	}

	#[test]
	fn a_stopped_lifecycle_ticks_into_nothing() {

		let Log = new_log();
		let (mut L, _w) = make(&Log, false);
		assert_eq!(L.tick(None), TickWork::default());
		L.on_taskbar_created(None);
		assert!(Log.lock().is_empty());

	}

	#[test]
	fn taskbar_created_raises_if_needed_and_mirrors() {

		let Log = new_log();
		let (mut L, w) = make(&Log, false);
		L.start(None).unwrap();
		Log.lock().clear();
		w.set_first(false);
		L.on_taskbar_created(Some(3));
		assert_eq!(*Log.lock(), vec!["window raised", "window mirrored Some(3)"]);

	}

	#[test]
	fn beside_mode_waits_only_when_explorer_tray_is_absent() {

		assert!(should_wait_for_explorer(false, None));
		assert!(!should_wait_for_explorer(false, Some(0x100)));
		assert!(!should_wait_for_explorer(true, None), "shell mode never waits for Explorer");
		assert!(!should_wait_for_explorer(true, Some(0x100)));

	}

	#[test]
	fn wait_for_explorer_returns_found_once_explorer_appears() {

		let Polls = std::cell::Cell::new(0u32);
		let Sleeps = std::cell::Cell::new(0u32);
		let Res = wait_for_explorer(
			10,
			|| if Polls.get() >= 3 { Some(0x55) } else { None },
			|| Polls.set(Polls.get() + 1),
			|| {
				Sleeps.set(Sleeps.get() + 1);
				false
			},
		);
		assert_eq!(Res, ExplorerWait::Found(0x55));
		assert_eq!(Polls.get(), 3);
		assert_eq!(Sleeps.get(), 2);

	}

	#[test]
	fn wait_for_explorer_stops_when_cancelled() {

		let Polls = std::cell::Cell::new(0u32);
		let Res = wait_for_explorer(10, || None, || Polls.set(Polls.get() + 1), || Polls.get() >= 2);
		assert_eq!(Res, ExplorerWait::Cancelled);
		assert_eq!(Polls.get(), 2);

	}

	#[test]
	fn wait_for_explorer_times_out_after_limit_while_beating() {

		let mut Polls = 0u32;
		let mut Sleeps = 0u32;
		let Res = wait_for_explorer(4, || None, || Polls += 1, || {
			Sleeps += 1;
			false
		});
		assert_eq!(Res, ExplorerWait::TimedOut);
		assert_eq!(Sleeps, 4);
		assert_eq!(Polls, 5, "one final check after the last wait");

	}
}

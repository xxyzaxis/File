use std::cell::RefCell;
use std::rc::Rc;

use crate::statefile::ShellStateFile;
use crate::tbctl::HideWorld;
use crate::tbmodel::{LiveWindow, MonitorGeom, PRIMARY, SECONDARY, Target};

pub type Desktop = Rc<RefCell<Vec<LiveWindow>>>;

pub const EXPLORER_PID: u32 = 8800;
pub const EXPLORER_START: u64 = 133_699_000_000_000_001;

pub fn window(Handle: isize, Class: &str, Rect: [i32; 4]) -> LiveWindow {
	LiveWindow { handle: Handle, class: Class.into(), pid: EXPLORER_PID, start: EXPLORER_START, explorer: true, visible: true, rect: Rect }
}

pub fn two_monitor_desktop() -> Desktop {
	Rc::new(RefCell::new(vec![window(0x1001, PRIMARY, [0, 1392, 2560, 1440]), window(0x1002, SECONDARY, [-1440, 2311, 0, 2359])]))
}

pub fn visible_handles(D: &Desktop) -> Vec<isize> {
	D.borrow().iter().filter(|W| W.visible).map(|W| W.handle).collect()
}

pub fn set_visible(D: &Desktop, T: &Target, Visible: bool) -> Result<(), String> {

	let mut D = D.borrow_mut();
	match D.iter_mut().find(|W| W.handle == T.handle) {
		Some(W) if W.class == T.class && W.pid == T.pid => {
			W.visible = Visible;
			Ok(())
		}
		Some(_) => Err("not the same window any more".into()),
		None => Err("no such window".into()),
	}

}

pub struct FakeWorld {
	pub desktop: Desktop,
	pub now: u64,
	pub explorer_shell: bool,
	pub fullscreen_active: bool,
	pub fullscreen_on: Vec<String>,
	pub list_fails: bool,
	pub hide_fails: Vec<isize>,
	pub show_fails: Vec<isize>,
	pub show_lost: Vec<isize>,
	pub show_late: Vec<isize>,
	queued_shows: Vec<Target>,
	pub hide_lost: Vec<isize>,
	pub hide_late: Vec<isize>,
	queued_hides: Vec<Target>,
	pub hide_after_wait: Vec<isize>,
	queued_after_wait: Vec<Target>,
	pub dock_edge: Option<[i32; 4]>,
	pub dock_release_after: u32,
	pub dock_stuck: bool,
	pub explorer_keeps_band: bool,
	dock_looks: u32,
	pub autohides: bool,
	pub dock_band: Option<i32>,
	pub dock_wants_band: Option<i32>,
	pub monitors: Vec<MonitorGeom>,
	pub work_sets: Vec<[i32; 4]>,
	pub work_fails: bool,
	pub state: ShellStateFile,
	pub save_fails: bool,
	pub save_fails_after: Option<usize>,
	saves_done: usize,
	pub guard_exists: bool,
	pub guard_start_ok: bool,
	pub guard_ready_ok: bool,
	pub guard_running: bool,
	pub guard_starts: usize,
	pub guard_done: bool,
	pub guard_killed: bool,
	pub calls: Vec<String>,
	pub lines: Vec<String>,
}

impl FakeWorld {
	pub fn new(Desktop: Desktop) -> FakeWorld {
		FakeWorld {
			desktop: Desktop,
			now: 1_000_000,
			explorer_shell: true,
			fullscreen_active: false,
			fullscreen_on: vec![],
			list_fails: false,
			hide_fails: vec![],
			show_fails: vec![],
			show_lost: vec![],
			show_late: vec![],
			queued_shows: vec![],
			hide_lost: vec![],
			hide_late: vec![],
			hide_after_wait: vec![],
			queued_after_wait: vec![],
			queued_hides: vec![],
			dock_edge: None,
			dock_release_after: 0,
			dock_stuck: false,
			explorer_keeps_band: false,
			dock_looks: 0,
			autohides: false,
			dock_band: None,
			dock_wants_band: None,
			monitors: vec![],
			work_sets: vec![],
			work_fails: false,
			state: ShellStateFile::empty(),
			save_fails: false,
			save_fails_after: None,
			saves_done: 0,
			guard_exists: true,
			guard_start_ok: true,
			guard_ready_ok: true,
			guard_running: false,
			guard_starts: 0,
			guard_done: false,
			guard_killed: false,
			calls: vec![],
			lines: vec![],
		}
	}

	pub fn count(&self, Prefix: &str) -> usize {
		self.calls.iter().filter(|C| C.starts_with(Prefix)).count()
	}

	pub fn explorer_recomputes(&mut self, Band: Option<i32>) {

		let Bar = self.desktop.borrow().iter().find(|W| W.class == PRIMARY).map(|W| W.rect);
		if let (Some(Bar), Some(M)) = (Bar, self.monitors.iter_mut().find(|M| M.primary)) {
			let Strip = crate::tbwork::without_strip(M.rect, Bar);
			M.work = Band.map_or(Strip, |T| crate::tbwork::monitor_less_band(Strip, T));
		}

	}

	pub fn pos(&self, Prefix: &str) -> Option<usize> {
		self.calls.iter().position(|C| C.starts_with(Prefix))
	}
}

impl HideWorld for FakeWorld {
	fn any_fullscreen(&mut self) -> bool { self.fullscreen_active }

	fn fullscreen_rects(&mut self) -> Vec<[i32; 4]> {

		if !self.fullscreen_active {
			return Vec::new();
		}
		self.monitors.iter().filter(|M| self.fullscreen_on.is_empty() || self.fullscreen_on.contains(&M.id)).map(|M| M.rect).collect()

	}

	fn explorer_keeps_bands(&mut self) -> bool {
		self.autohides
	}

	fn dock_other_bands(&mut self, Bands: &[(String, i32)]) {

		let List: Vec<String> = Bands.iter().map(|(Id, T)| format!("{Id}={T}")).collect();
		self.calls.push(format!("dock.others:{}", List.join(",")));

	}

	fn now_ms(&mut self) -> u64 {
		self.now
	}
	fn log(&mut self, Msg: &str) {
		self.lines.push(Msg.to_string());
	}
	fn explorer_owns_shell(&mut self) -> bool {
		self.explorer_shell
	}
	fn list_taskbars(&mut self) -> Result<Vec<LiveWindow>, String> {

		self.calls.push("list".into());
		for T in std::mem::take(&mut self.queued_after_wait) {
			let _ = set_visible(&self.desktop, &T, false);
		}
		if self.list_fails { Err("cannot list".into()) } else { Ok(self.desktop.borrow().clone()) }

	}
	fn hide(&mut self, T: &Target) -> Result<(), String> {

		self.calls.push(format!("hide:{:x}", T.handle));
		if self.hide_fails.contains(&T.handle) {
			return Err("refused".into());
		}
		if self.hide_lost.contains(&T.handle) {
			return Ok(());
		}
		if self.hide_after_wait.contains(&T.handle) {
			self.queued_after_wait.push(T.clone());
			return Ok(());
		}
		if self.hide_late.contains(&T.handle) {
			self.queued_hides.push(T.clone());
			return Ok(());
		}
		set_visible(&self.desktop, T, false)

	}
	fn show(&mut self, T: &Target) -> Result<(), String> {

		self.calls.push(format!("show:{:x}", T.handle));
		if self.show_fails.contains(&T.handle) {
			return Err("refused".into());
		}
		if self.show_lost.contains(&T.handle) {
			return Ok(());
		}
		if self.show_late.contains(&T.handle) {
			self.queued_shows.push(T.clone());
			return Ok(());
		}
		set_visible(&self.desktop, T, true)

	}
	fn wait_visible(&mut self, Targets: &[Target]) -> usize {

		self.calls.push("wait_visible".into());
		for T in std::mem::take(&mut self.queued_shows) {
			let _ = set_visible(&self.desktop, &T, true);
		}
		let D = self.desktop.borrow();
		Targets.iter().filter(|T| D.iter().any(|W| W.handle == T.handle && !W.visible)).count()

	}
	fn wait_hidden(&mut self, Targets: &[Target]) -> Vec<Target> {

		self.calls.push("wait_hidden".into());
		for T in std::mem::take(&mut self.queued_hides) {
			let _ = set_visible(&self.desktop, &T, false);
		}
		let D = self.desktop.borrow();
		Targets.iter().filter(|T| D.iter().any(|W| W.handle == T.handle && W.visible)).cloned().collect()

	}
	fn monitors(&mut self) -> Vec<MonitorGeom> {
		self.monitors.clone()
	}
	fn set_work_area(&mut self, Rect: [i32; 4]) -> Result<(), String> {

		self.calls.push(format!("work:{},{},{},{}", Rect[0], Rect[1], Rect[2], Rect[3]));
		self.work_sets.push(Rect);
		if self.work_fails {
			return Err("busy".into());
		}
		let (Cx, Cy) = ((Rect[0] + Rect[2]) / 2, (Rect[1] + Rect[3]) / 2);
		if let Some(M) = self.monitors.iter_mut().find(|M| Cx >= M.rect[0] && Cx < M.rect[2] && Cy >= M.rect[1] && Cy < M.rect[3]) {
			M.work = Rect;
		}
		Ok(())

	}
	fn dock_take_edge(&mut self, Edge: [i32; 4]) {

		self.calls.push(format!("dock.take:{},{},{},{}", Edge[0], Edge[1], Edge[2], Edge[3]));
		if self.dock_edge.is_none() {
			self.dock_looks = 0;
		}
		self.dock_edge = Some(Edge);

	}
	fn dock_edge_ready(&mut self) -> bool {

		self.calls.push("dock.ready?".into());
		self.dock_looks += 1;
		let Ready = !self.dock_stuck && self.dock_looks > self.dock_release_after;
		if Ready && !self.explorer_keeps_band && self.dock_band.take().is_some() {
			self.explorer_recomputes(None);
		}
		Ready

	}
	fn dock_give_back_edge(&mut self) {

		self.calls.push("dock.give".into());
		self.dock_edge = None;
		self.dock_band = self.dock_wants_band;
		self.explorer_recomputes(self.dock_band);

	}
	fn load_state(&mut self) -> ShellStateFile {
		self.state.clone()
	}
	fn save_state(&mut self, F: &ShellStateFile) -> Result<(), String> {

		self.calls.push("save".into());
		if self.save_fails || self.save_fails_after.is_some_and(|N| self.saves_done >= N) {
			return Err("disk full".into());
		}
		self.saves_done += 1;
		self.state = F.clone();
		Ok(())

	}
	fn guard_exists(&mut self) -> bool {
		self.guard_exists
	}
	fn start_guard(&mut self) -> Result<(), String> {

		self.calls.push("guard.start".into());
		self.guard_starts += 1;
		if self.guard_start_ok {
			self.guard_running = true;
			Ok(())
		} else {
			Err("cannot start".into())
		}

	}
	fn guard_ready(&mut self, _wait_ms: u64) -> bool {

		self.calls.push("guard.ready".into());
		self.guard_ready_ok && self.guard_running

	}
	fn guard_alive(&mut self) -> bool {
		self.guard_running
	}
	fn tell_guard_done(&mut self) {

		self.calls.push("guard.done".into());
		self.guard_done = true;
		self.guard_running = false;

	}
	fn kill_guard(&mut self) {

		self.calls.push("guard.kill".into());
		self.guard_killed = true;
		self.guard_running = false;

	}
}

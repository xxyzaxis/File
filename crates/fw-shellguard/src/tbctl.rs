use crate::statefile::ShellStateFile;
use crate::tbmodel::{self, Gate, GuardStatus, HideRecord, LiveWindow, MonitorGeom, Refusal, Target, Backoff};
use crate::tbwork::{self, Verdict};

pub const CONFIRM_WAIT_MS: u64 = 3_000;
pub const RESPAWN_BACKOFF_MS: [u64; 3] = [5_000, 15_000, 60_000];
pub const GUARD_STABLE_MS: u64 = 120_000;
pub const RESTORE_RETRY_BASE_MS: u64 = 1_000;
pub const RESTORE_RETRY_MAX_MS: u64 = 30_000;
pub const RESTORE_RETRY_LIMIT: u32 = 12;

pub const FIGHT_MOST: u32 = 12;
pub const FIGHT_WINDOW_MS: u64 = 30_000;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Fight {
	since: u64,
	count: u32,
}

impl Fight {
	fn may(&mut self, Now: u64) -> bool {

		if self.count == 0 || Now.saturating_sub(self.since) >= FIGHT_WINDOW_MS {
			*self = Fight { since: Now, count: 0 };
		}
		if self.count >= FIGHT_MOST {
			return false;
		}
		self.count += 1;
		true

	}
}

pub const EDGE_DOCK_WAIT_MS: u64 = 3_000;
pub const EDGE_RETRY_MS: [u64; 3] = [5_000, 15_000, 60_000];

pub trait HideWorld {
	fn now_ms(&mut self) -> u64;
	fn log(&mut self, Msg: &str);
	fn warn(&mut self, Msg: &str) {
		self.log(Msg);
	}
	fn explorer_owns_shell(&mut self) -> bool;
	fn list_taskbars(&mut self) -> Result<Vec<LiveWindow>, String>;
	fn hide(&mut self, T: &Target) -> Result<(), String>;
	fn show(&mut self, T: &Target) -> Result<(), String>;
	fn wait_visible(&mut self, Targets: &[Target]) -> usize;
	fn wait_hidden(&mut self, Targets: &[Target]) -> Vec<Target>;
	fn monitors(&mut self) -> Vec<MonitorGeom>;
	fn any_fullscreen(&mut self) -> bool { false }
	fn fullscreen_rects(&mut self) -> Vec<[i32; 4]> {
		if self.any_fullscreen() { self.monitors().into_iter().map(|M| M.rect).collect() } else { Vec::new() }
	}
	fn explorer_keeps_bands(&mut self) -> bool { false }
	fn taskbar_autohides(&mut self) -> Option<bool> { None }
	fn dock_other_bands(&mut self, Bands: &[(String, i32)]) {
		let _ = Bands;
	}
	fn set_work_area(&mut self, Rect: [i32; 4]) -> Result<(), String>;
	fn hold_work_area(&mut self, From: [i32; 4], To: [i32; 4]) -> Result<(), String> {

		let _ = From;
		self.set_work_area(To)

	}
	fn dock_take_edge(&mut self, Edge: [i32; 4]);
	fn dock_edge_ready(&mut self) -> bool;
	fn dock_give_back_edge(&mut self);
	fn load_state(&mut self) -> ShellStateFile;
	fn save_state(&mut self, F: &ShellStateFile) -> Result<(), String>;
	fn guard_exists(&mut self) -> bool;
	fn start_guard(&mut self) -> Result<(), String>;
	fn guard_ready(&mut self, WaitMs: u64) -> bool;
	fn guard_alive(&mut self) -> bool;
	fn tell_guard_done(&mut self);
	fn kill_guard(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
	Off,
	Hidden(usize),
	Waiting(Refusal),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
	Free,
	Releasing { since_ms: u64 },
	Ours,
}

pub struct Controller {
	host_pid: u32,
	host_start: u64,
	want: bool,
	guard: GuardStatus,
	hidden: Vec<Target>,
	bars: Vec<[i32; 4]>,
	late: Vec<(Target, [i32; 4])>,
	refusal: Option<Refusal>,
	guard_failures: usize,
	next_guard_try_ms: u64,
	guard_fault: Option<Refusal>,
	guard_confirmed_ms: u64,
	throttle: Backoff,
	held: Vec<(String, [i32; 4])>,
	throttle_said: bool,
	band_owed: bool,
	band_px: Option<i32>,
	position: tbwork::DockEdge,
	other_bands: Vec<(String, i32)>,
	band_known: bool,
	edge: Edge,
	dock_edge: Option<[i32; 4]>,
	edge_failures: usize,
	next_edge_try_ms: u64,
	foreign_said: bool,
	others_told: Vec<(String, i32)>,
	restore_pending: bool,
	restore_attempts: u32,
	next_restore_ms: u64,
	fights: Vec<(isize, Fight)>,
	given_up: Vec<isize>,
}

impl Controller {
	pub fn new(HostPid: u32, HostStart: u64) -> Controller {
		Controller {
			host_pid: HostPid,
			host_start: HostStart,
			want: false,
			guard: GuardStatus::Absent,
			hidden: Vec::new(),
			bars: Vec::new(),
			late: Vec::new(),
			refusal: None,
			guard_failures: 0,
			next_guard_try_ms: 0,
			guard_fault: None,
			guard_confirmed_ms: 0,
			throttle: Backoff::new(2_000, 60_000),
			held: Vec::new(),
			throttle_said: false,
			band_owed: false,
			band_px: None,
			position: tbwork::DockEdge::Bottom,
			other_bands: Vec::new(),
			band_known: false,
			edge: Edge::Free,
			dock_edge: None,
			edge_failures: 0,
			next_edge_try_ms: 0,
			foreign_said: false,
			others_told: Vec::new(),
			restore_pending: false,
			restore_attempts: 0,
			next_restore_ms: 0,
			fights: Vec::new(),
			given_up: Vec::new(),
		}
	}

	pub fn status(&self) -> Status {
		if !self.want {
			Status::Off
		} else if !self.hidden.is_empty() {
			Status::Hidden(self.hidden.len())
		} else {
			Status::Waiting(self.refusal.unwrap_or(Refusal::NothingToHide))
		}
	}

	pub fn guard_status(&self) -> GuardStatus {
		self.guard
	}

	pub fn edge(&self) -> Edge {
		self.edge
	}

	pub fn edge_waiting(&self) -> bool {
		self.want && !self.hidden.is_empty() && matches!(self.edge, Edge::Releasing { .. })
	}

	pub fn edge_tick(&mut self, W: &mut dyn HideWorld) {
		if self.edge_waiting() {
			self.drive_edge(W);
		}
	}

	pub fn with_band(self, BandPx: Option<i32>) -> Controller {
		self.with_band_on(BandPx, tbwork::DockEdge::Bottom)
	}

	pub fn with_band_on(mut self, BandPx: Option<i32>, Position: tbwork::DockEdge) -> Controller {

		self.position = Position;
		self.band_px = BandPx;
		self.band_known = true;
		self.band_owed = true;
		self

	}

	pub fn restore_pending(&self) -> bool {
		self.restore_pending
	}

	pub fn holds_windows(&self) -> bool {
		!self.hidden.is_empty() || self.restore_pending
	}

	pub fn startup(&mut self, W: &mut dyn HideWorld) {

		let St = W.load_state();
		let Stale = match St.hidden_taskbar() {
			Some(Rec) => tbmodel::is_stale(&Rec, self.host_pid, Some(self.host_start)),
			None => St.has_hidden_taskbar_key(),
		};
		if Stale {
			W.warn("taskbar: a record of hidden windows from an earlier run was found; showing them first");
			if let Err(E) = self.restore(W) {
				W.warn(&format!("taskbar: the earlier run's windows could not all be shown: {E}"));
			}
		}

	}

	pub fn set_wanted(&mut self, W: &mut dyn HideWorld, On: bool) {

		if On == self.want {
			if On {
				self.reconcile(W);
			}
			return;
		}
		self.want = On;
		if On {
			self.guard_failures = 0;
			self.next_guard_try_ms = 0;
			self.guard_fault = None;
			self.refusal = None;
			self.fights.clear();
			self.given_up.clear();
			self.reconcile(W);
		} else {
			self.leave(W);
		}

	}

	pub fn quit(&mut self, W: &mut dyn HideWorld) {

		self.want = false;
		self.leave(W);

	}

	pub fn explorer_restarted(&mut self, W: &mut dyn HideWorld) {

		self.fights.clear();
		self.given_up.clear();
		if self.want
			&& !self.hidden.is_empty()
			&& let Ok(Live) = W.list_taskbars()
		{
			self.hidden.retain(|T| tbmodel::judge(T, &Live) == tbmodel::Verdict::Valid);
			self.refresh_bars(&Live);
		}
		self.reconcile(W);

	}

	pub fn set_band(&mut self, W: &mut dyn HideWorld, BandPx: Option<i32>) {
		self.set_band_on(W, BandPx, tbwork::DockEdge::Bottom);
	}

	pub fn set_band_on(&mut self, W: &mut dyn HideWorld, BandPx: Option<i32>, Position: tbwork::DockEdge) {

		if BandPx == self.band_px && Position == self.position && self.band_known {
			return;
		}
		self.position = Position;
		self.band_px = BandPx;
		self.band_known = true;
		self.band_owed = true;
		if self.want && !self.hidden.is_empty() {
			self.drive_edge(W);
		}

	}

	pub fn set_other_bands(&mut self, W: &mut dyn HideWorld, Bands: Vec<(String, i32)>) {

		if Bands == self.other_bands {
			return;
		}
		self.other_bands = Bands;
		self.band_owed = true;
		if self.want && !self.hidden.is_empty() {
			self.drive_edge(W);
		}

	}

	pub fn screens_changed(&mut self, W: &mut dyn HideWorld) {

		self.fights.clear();
		self.given_up.clear();
		self.throttle.reset();
		self.displays_changed(W);

	}

	pub fn displays_changed(&mut self, W: &mut dyn HideWorld) {
		self.reconcile(W);
	}

	pub fn work_area_changed(&mut self, W: &mut dyn HideWorld) {
		if self.want && !self.hidden.is_empty() {
			self.drive_edge(W);
		}
	}

	pub fn tick(&mut self, W: &mut dyn HideWorld) {
		self.reconcile(W);
	}

	fn retry_restore(&mut self, W: &mut dyn HideWorld) {

		if !self.restore_pending {
			return;
		}
		let Now = W.now_ms();
		if Now < self.next_restore_ms {
			return;
		}
		match self.restore(W) {
			Ok(_) => {
				W.log("taskbar: the restore that was owed is done");
				self.after_restore(W);
			}
			Err(E) => {
				if self.restore_pending {
					W.warn(&format!("taskbar: the restore is still not complete: {E}"));
				} else {
					W.warn("taskbar: giving up on the restore; the guard stays to do it");
				}
			}
		}

	}

	fn after_restore(&mut self, W: &mut dyn HideWorld) {
		if !self.want && self.guard == GuardStatus::Confirmed {
			W.tell_guard_done();
			self.guard = GuardStatus::Absent;
		}
	}

	pub fn reconcile(&mut self, W: &mut dyn HideWorld) {

		self.retry_restore(W);
		if !self.want {
			return;
		}
		if self.guard == GuardStatus::Confirmed && !W.guard_alive() {
			W.warn("taskbar: the guard ended; showing the taskbar again");
			self.guard = GuardStatus::Lost;
			if let Err(E) = self.restore(W) {
				W.warn(&format!("taskbar: not everything could be shown: {E}"));
			}
			W.kill_guard();
			let Now = W.now_ms();
			self.note_guard_failure(Now);
			self.guard_fault = Some(Refusal::GuardLost);
			self.refusal = Some(Refusal::GuardLost);
		}
		if self.guard == GuardStatus::Confirmed && self.guard_failures > 0 {
			let Now = W.now_ms();
			if Now.saturating_sub(self.guard_confirmed_ms) >= GUARD_STABLE_MS {
				self.guard_failures = 0;
			}
		}
		if W.any_fullscreen() {
			if matches!(self.edge, Edge::Releasing { .. }) {
				self.edge = Edge::Releasing { since_ms: W.now_ms() };
			}
			self.rehide_beside_fullscreen(W);
			return;
		}
		if !W.explorer_owns_shell() {
			self.refusal = Some(Refusal::NoExplorerShell);
			return;
		}
		if self.guard != GuardStatus::Confirmed
			&& let Err(R) = self.ensure_guard(W)
		{
			self.refusal = Some(R);
			return;
		}
		let Live = match W.list_taskbars() {
			Ok(L) => L,
			Err(E) => {
				W.warn(&format!("taskbar: could not list the windows: {E}"));
				return;
			}
		};
		self.refresh_bars(&Live);
		self.adopt_late_hides(W, &Live);
		let ToHide = tbmodel::windows_to_hide(&Live);
		let ToHide = self.cap_fights(W, &Live, ToHide);
		if ToHide.is_empty() {
			if self.hidden.is_empty() {
				self.refusal = Some(Refusal::NothingToHide);
				self.release_unheld_edge(W);
			} else {
				self.drive_edge(W);
			}
			return;
		}
		self.hide_pass(W, &Live, ToHide);
		self.release_unheld_edge(W);

	}

	fn rehide_beside_fullscreen(&mut self, W: &mut dyn HideWorld) {

		if self.hidden.is_empty() || self.guard != GuardStatus::Confirmed {
			return;
		}
		let Fs = W.fullscreen_rects();
		if Fs.is_empty() {
			return;
		}
		let Ok(Live) = W.list_taskbars() else { return };
		let Mons: Vec<[i32; 4]> = W.monitors().into_iter().map(|M| M.rect).collect();
		let ToHide: Vec<Target> = tbmodel::windows_to_hide(&Live)
			.into_iter()
			.filter(|T| Live.iter().find(|L| L.handle == T.handle).is_some_and(|L| !tbmodel::on_monitor_of(L.rect, &Mons, &Fs)))
			.collect();
		let ToHide = self.cap_fights(W, &Live, ToHide);
		if !ToHide.is_empty() {
			self.hide_pass(W, &Live, ToHide);
		}

	}

	fn release_unheld_edge(&mut self, W: &mut dyn HideWorld) {

		if self.hidden.is_empty() {
			self.take_back_other_bands(W);
		}
		if !self.hidden.is_empty() || self.edge == Edge::Free {
			return;
		}
		W.warn("taskbar: no taskbar of ours is hidden any more; the dock gets its band back");
		W.dock_give_back_edge();
		self.dock_edge = None;
		self.edge = Edge::Free;
		self.held.clear();
		self.edge_failures = 0;
		self.next_edge_try_ms = 0;

	}

	fn refresh_bars(&mut self, Live: &[LiveWindow]) {
		self.bars = self.hidden.iter().filter_map(|T| Live.iter().find(|L| L.handle == T.handle).map(|L| L.rect)).collect();
	}

	fn ensure_guard(&mut self, W: &mut dyn HideWorld) -> Result<(), Refusal> {

		let Now = W.now_ms();
		if Now < self.next_guard_try_ms {
			return Err(self.guard_fault.unwrap_or(Refusal::GuardLost));
		}
		if !W.guard_exists() {
			self.note_guard_failure(Now);
			self.guard_fault = Some(Refusal::GuardMissing);
			W.warn("taskbar: foldwick-shellguard.exe was not found; the taskbar stays");
			return Err(Refusal::GuardMissing);
		}
		if let Err(E) = W.start_guard() {
			self.note_guard_failure(Now);
			self.guard_fault = Some(Refusal::GuardNotConfirmed);
			W.warn(&format!("taskbar: the guard did not start: {E}"));
			return Err(Refusal::GuardNotConfirmed);
		}
		if !W.guard_ready(CONFIRM_WAIT_MS) {
			W.kill_guard();
			self.note_guard_failure(Now);
			self.guard_fault = Some(Refusal::GuardNotConfirmed);
			W.warn("taskbar: the guard did not confirm; the taskbar stays");
			return Err(Refusal::GuardNotConfirmed);
		}
		self.guard_fault = None;
		self.guard = GuardStatus::Confirmed;
		self.guard_confirmed_ms = W.now_ms();
		Ok(())

	}

	fn note_guard_failure(&mut self, Now: u64) {

		let I = self.guard_failures.min(RESPAWN_BACKOFF_MS.len() - 1);
		self.next_guard_try_ms = Now + RESPAWN_BACKOFF_MS[I];
		self.guard_failures += 1;

	}

	fn adopt_late_hides(&mut self, W: &mut dyn HideWorld, Live: &[LiveWindow]) {

		if self.late.is_empty() {
			return;
		}
		let mut Adopted = 0;
		for (T, Rect) in std::mem::take(&mut self.late) {
			match Live.iter().find(|L| L.handle == T.handle && L.pid == T.pid && L.start == T.start) {
				Some(L) if !L.visible => {
					if !self.hidden.iter().any(|H| H.handle == T.handle) {
						self.hidden.push(T.clone());
					}
					if !self.bars.contains(&Rect) {
						self.bars.push(Rect);
					}
					Adopted += 1;
				}
				Some(_) => self.late.push((T, Rect)),
				None => {}
			}
		}
		if Adopted > 0 {
			self.refusal = None;
			W.log(&format!("taskbar: {Adopted} taskbar window(s) hidden a moment late are taken on as ours"));
		}

	}

	fn cap_fights(&mut self, W: &mut dyn HideWorld, Live: &[LiveWindow], ToHide: Vec<Target>) -> Vec<Target> {

		let Now = W.now_ms();
		let mut Kept = Vec::with_capacity(ToHide.len());
		for T in ToHide {
			if self.given_up.contains(&T.handle) {
				continue;
			}
			let Ours = self.hidden.iter().any(|H| H.handle == T.handle) || self.late.iter().any(|(X, _)| X.handle == T.handle);
			if !Ours {
				Kept.push(T);
				continue;
			}
			let Ix = match self.fights.iter().position(|(H, _)| *H == T.handle) {
				Some(I) => I,
				None => {
					self.fights.push((T.handle, Fight::default()));
					self.fights.len() - 1
				}
			};
			if self.fights[Ix].1.may(Now) {
				Kept.push(T);
				continue;
			}
			W.warn("taskbar: a taskbar window keeps coming back although it is hidden; it is left visible");
			self.hidden.retain(|H| H.handle != T.handle);
			self.late.retain(|(X, _)| X.handle != T.handle);
			self.fights.retain(|(H, _)| *H != T.handle);
			self.given_up.push(T.handle);
			self.refresh_bars(Live);
			let mut St = W.load_state();
			if let Some(mut Rec) = St.hidden_taskbar() {
				let Before = Rec.windows.len();
				Rec.windows.retain(|X| X.handle != T.handle);
				if Rec.windows.len() != Before {
					St.set_hidden_taskbar(&Rec);
					if let Err(E) = W.save_state(&St) {
						W.warn(&format!("taskbar: the record could not be updated: {E}"));
					}
				}
			}
		}
		Kept

	}

	fn hide_pass(&mut self, W: &mut dyn HideWorld, Live: &[LiveWindow], ToHide: Vec<Target>) {

		let Now = W.now_ms();
		let mut St = W.load_state();
		let Rec: HideRecord = tbmodel::merge_record(St.hidden_taskbar().as_ref(), &ToHide, self.host_pid, self.host_start, Now);
		St.set_hidden_taskbar(&Rec);
		St.set_pending_restore(true);
		let Saved = match W.save_state(&St) {
			Ok(()) => true,
			Err(E) => {
				W.warn(&format!("taskbar: the state file could not be written: {E}"));
				false
			}
		};
		let Gate = Gate { setting_on: self.want, explorer_shell: true, guard: self.guard, record_saved: Saved };
		if let Err(R) = tbmodel::may_hide(&Gate) {
			self.refusal = Some(R);
			return;
		}
		let mut Asked: Vec<Target> = Vec::new();
		for T in &ToHide {
			match W.hide(T) {
				Ok(()) => Asked.push(T.clone()),
				Err(E) => W.warn(&format!("taskbar: a window could not be hidden: {E}")),
			}
		}
		let StillVisible = if Asked.is_empty() { Vec::new() } else { W.wait_hidden(&Asked) };
		let mut Done = 0;
		for T in &Asked {
			if StillVisible.iter().any(|V| V.handle == T.handle) {
				continue;
			}
			Done += 1;
			if !self.hidden.iter().any(|H| H.handle == T.handle) {
				self.hidden.push(T.clone());
			}
			if let Some(L) = Live.iter().find(|L| L.handle == T.handle)
				&& !self.bars.contains(&L.rect)
			{
				self.bars.push(L.rect);
			}
		}
		if !StillVisible.is_empty() {
			W.warn(&format!("taskbar: {} window(s) were asked to hide but are still visible; nothing else is changed for them", StillVisible.len()));
			for T in &StillVisible {
				if let Some(L) = Live.iter().find(|L| L.handle == T.handle) {
					self.late.retain(|(X, _)| X.handle != T.handle);
					self.late.push((T.clone(), L.rect));
				}
			}
		}
		if Done > 0 {
			self.refusal = None;
			W.log(&format!("taskbar: {Done} Explorer taskbar window(s) hidden"));
		}
		if !self.hidden.is_empty() {
			self.drive_edge(W);
		}

	}

	fn drive_edge(&mut self, W: &mut dyn HideWorld) {

		if !self.want || self.hidden.is_empty() {
			return;
		}
		let Now = W.now_ms();
		if W.any_fullscreen() {
			if matches!(self.edge, Edge::Releasing { .. }) {
				self.edge = Edge::Releasing { since_ms: Now };
			}
			return;
		}
		if W.explorer_keeps_bands() {
			self.leave_edges_to_explorer(W);
			return;
		}
		self.take_back_other_bands(W);
		match self.edge {
			Edge::Free => {
				if !self.band_known || Now < self.next_edge_try_ms {
					return;
				}
				let Mons = W.monitors();
				let Plan = self.plan(&Mons);
				if !self.foreign_said && Plan.monitors.iter().any(|M| M.verdict == Verdict::Foreign) {
					self.foreign_said = true;
					W.warn("taskbar: another toolbar reserves room on a monitor (or the taskbar edge is ambiguous); its work area is left alone and the taskbar's strip stays there");
				}
				if !Plan.any_ours() {
					return;
				}
				if !self.write_down_originals(W, &Plan) {
					self.fail_edge(Now);
					return;
				}
				if Plan.primary_ours()
					&& let Some(Edge) = Plan.dock_edge_on(self.band_px, self.position)
				{
					W.dock_take_edge(Edge);
					self.dock_edge = Some(Edge);
					self.edge = Edge::Releasing { since_ms: Now };
					W.log("taskbar: the dock takes the bottom edge; waiting for it to let go of its own band");
					self.continue_release(W, Now);
				} else {
					self.edge = Edge::Ours;
					self.set_areas(W, Now);
				}
			}
			Edge::Releasing { .. } => self.continue_release(W, Now),
			Edge::Ours => self.hold_edge(W, Now),
		}

	}

	fn leave_edges_to_explorer(&mut self, W: &mut dyn HideWorld) {

		if self.edge != Edge::Free {
			W.log("taskbar: Explorer's taskbar hides itself; the dock's band is Explorer's to keep and the edge is given back");
			W.dock_give_back_edge();
			self.dock_edge = None;
			self.edge = Edge::Free;
			self.held.clear();
			self.edge_failures = 0;
			self.next_edge_try_ms = 0;
			let mut St = W.load_state();
			if !St.original_work_areas().is_empty() {
				St.set_original_work_areas(&[]);
				if let Err(E) = W.save_state(&St) {
					W.warn(&format!("taskbar: the written-down work areas could not be removed from the state file: {E}"));
				}
			}
		}
		self.band_owed = false;
		if self.others_told != self.other_bands {
			W.dock_other_bands(&self.other_bands);
			self.others_told.clone_from(&self.other_bands);
		}

	}

	fn take_back_other_bands(&mut self, W: &mut dyn HideWorld) {
		if !self.others_told.is_empty() {
			W.dock_other_bands(&[]);
			self.others_told.clear();
		}
	}

	fn continue_release(&mut self, W: &mut dyn HideWorld, Now: u64) {

		let Edge::Releasing { since_ms: SinceMs } = self.edge else { return };
		if W.dock_edge_ready() && self.explorer_dropped_band(W) {
			self.edge = Edge::Ours;
			self.edge_failures = 0;
			self.set_areas(W, Now);
		} else if Now.saturating_sub(SinceMs) >= EDGE_DOCK_WAIT_MS {
			W.warn("taskbar: the dock did not let go of its band in time (or Explorer still holds it); it gets it back and the edge is tried again later");
			W.dock_give_back_edge();
			self.dock_edge = None;
			self.edge = Edge::Free;
		self.held.clear();
			self.fail_edge(Now);
		}

	}

	fn explorer_dropped_band(&mut self, W: &mut dyn HideWorld) -> bool {

		let Plan = tbwork::plan_edge_bands_on(&W.monitors(), &self.bars, self.band_px, &[], &[], self.position);
		!Plan.primary().is_some_and(|M| M.band_held)

	}

	fn fail_edge(&mut self, Now: u64) {

		let I = self.edge_failures.min(EDGE_RETRY_MS.len() - 1);
		self.next_edge_try_ms = Now + EDGE_RETRY_MS[I];
		self.edge_failures += 1;

	}

	fn hold_edge(&mut self, W: &mut dyn HideWorld, Now: u64) {

		let Mons = W.monitors();
		let Plan = self.plan(&Mons);
		if Plan.primary_ours()
			&& let Some(Edge) = Plan.dock_edge_on(self.band_px, self.position)
			&& self.dock_edge != Some(Edge)
		{
			W.dock_take_edge(Edge);
			self.dock_edge = Some(Edge);
		}
		self.set_changes(W, Now, &Plan);

	}

	fn set_areas(&mut self, W: &mut dyn HideWorld, Now: u64) {

		let Mons = W.monitors();
		let Plan = self.plan(&Mons);
		self.set_changes(W, Now, &Plan);

	}

	fn plan(&self, Mons: &[MonitorGeom]) -> tbwork::EdgePlan {
		tbwork::plan_edge_bands_on(Mons, &self.bars, self.band_px, &self.held_rects(), &self.other_bands, self.position)
	}

	fn write_down_originals(&mut self, W: &mut dyn HideWorld, Plan: &tbwork::EdgePlan) -> bool {

		let mut St = W.load_state();
		let Have = St.original_work_areas();
		let Originals = tbmodel::originals_to_save(&Have, &Plan.originals());
		if Originals == Have && St.pending_restore() {
			return true;
		}
		St.set_original_work_areas(&Originals);
		St.set_pending_restore(true);
		match W.save_state(&St) {
			Ok(()) => true,
			Err(E) => {
				W.warn(&format!("taskbar: the state file could not be written; the work area is left alone: {E}"));
				false
			}
		}

	}

	fn held_rects(&self) -> Vec<[i32; 4]> {
		self.held.iter().map(|(_, R)| *R).collect()
	}

	fn set_changes(&mut self, W: &mut dyn HideWorld, Now: u64, Plan: &tbwork::EdgePlan) {

		if W.any_fullscreen() {
			return;
		}
		let Changes = Plan.changes();
		if Changes.is_empty() {
			self.band_owed = false;
			return;
		}
		if !self.write_down_originals(W, Plan) {
			return;
		}
		let BandChanged = std::mem::take(&mut self.band_owed);
		let ExplorerReset = Changes.iter().any(|C| self.held.iter().any(|(Id, Rect)| *Id == C.id && *Rect != C.from));
		if !(BandChanged && !ExplorerReset) && !self.throttle.allow(Now) {
			if !self.throttle_said {
				self.throttle_said = true;
				W.warn("taskbar: the work area was set too often lately; left alone");
			}
			return;
		}
		self.throttle_said = false;
		for C in &Changes {
			match W.hold_work_area(C.from, C.to) {
				Ok(()) => {
					self.held.retain(|(Id, _)| *Id != C.id);
					self.held.push((C.id.clone(), C.to));
				}
				Err(E) => W.warn(&format!("taskbar: a work area could not be set: {E}")),
			}
		}

	}

	fn restore(&mut self, W: &mut dyn HideWorld) -> Result<usize, String> {
		match self.restore_once(W) {
			Ok(N) => {
				self.restore_pending = false;
				self.restore_attempts = 0;
				Ok(N)
			}
			Err(E) => {
				if self.restore_attempts >= RESTORE_RETRY_LIMIT {
					self.restore_pending = false;
				} else {
					let Pause = (RESTORE_RETRY_BASE_MS << self.restore_attempts.min(8)).min(RESTORE_RETRY_MAX_MS);
					self.next_restore_ms = W.now_ms() + Pause;
					self.restore_attempts += 1;
					self.restore_pending = true;
				}
				Err(E)
			}
		}
	}

	fn restore_once(&mut self, W: &mut dyn HideWorld) -> Result<usize, String> {

		let St = W.load_state();
		let Rec = St.hidden_taskbar();
		let Due = Rec.is_some() || St.has_hidden_taskbar_key() || !self.hidden.is_empty();
		if !Due {
			return Ok(0);
		}
		let Live = W.list_taskbars()?;
		let mut Shown = 0usize;
		let mut Failed = 0usize;
		let mut Asked: Vec<Target> = Vec::new();
		match &Rec {
			Some(Rec) => {
				let Plan = tbmodel::plan_restore(Rec, &Live);
				for T in &Plan.show {
					match W.show(T) {
						Ok(()) => {
							Shown += 1;
							Asked.push(T.clone());
						}
						Err(E) => {
							Failed += 1;
							W.warn(&format!("taskbar: a window could not be shown: {E}"));
						}
					}
				}
				Shown += Plan.visible.len();
				if !Plan.foreign.is_empty() {
					W.warn(&format!("taskbar: {} recorded window(s) are not the ones that were hidden any more; left alone", Plan.foreign.len()));
				}
			}
			None => {
				for T in tbmodel::plan_sweep(&Live) {
					match W.show(&T) {
						Ok(()) => {
							Shown += 1;
							Asked.push(T.clone());
						}
						Err(E) => {
							Failed += 1;
							W.warn(&format!("taskbar: a window could not be shown: {E}"));
						}
					}
				}
			}
		}
		if !Asked.is_empty() {
			let StillHidden = W.wait_visible(&Asked);
			if StillHidden > 0 {
				Shown = Shown.saturating_sub(StillHidden);
				Failed += StillHidden;
			}
		}
		if Failed > 0 {
			return Err(format!("{Failed} window(s) could not be shown"));
		}
		let Originals = St.original_work_areas();
		if St.pending_restore() {
			let Bars: Vec<[i32; 4]> = W.list_taskbars().unwrap_or_else(|_| Live.clone()).iter().filter(|B| B.explorer && B.visible).map(|B| B.rect).collect();
			let Back = tbwork::work_restore(&Originals, &W.monitors(), &Bars, W.taskbar_autohides());
			if Back.refreshed > 0 || Back.dropped > 0 {
				W.warn(&format!("taskbar: the screen changed while the taskbar was hidden; {} work area(s) worked out again, {} left to Explorer", Back.refreshed, Back.dropped));
			}
			let mut Bad = 0;
			for Rect in &Back.put {
				if W.set_work_area(*Rect).is_err() {
					Bad += 1;
				}
			}
			if Bad > 0 {
				return Err(format!("{Bad} work area(s) could not be put back"));
			}
		}
		self.take_back_other_bands(W);
		if self.edge != Edge::Free {
			if self.dock_edge.take().is_some() {
				W.dock_give_back_edge();
			}
			self.edge = Edge::Free;
		self.held.clear();
			self.edge_failures = 0;
			self.next_edge_try_ms = 0;
		}
		let mut St = W.load_state();
		St.clear_hidden_taskbar();
		St.set_pending_restore(false);
		St.set_original_work_areas(&[]);
		self.held.clear();
		if let Err(E) = W.save_state(&St) {
			W.warn(&format!("taskbar: the record could not be removed (the windows are shown): {E}"));
		}
		self.hidden.clear();
		self.bars.clear();
		Ok(Shown)

	}

	fn leave(&mut self, W: &mut dyn HideWorld) {

		self.refusal = None;
		let HadGuard = self.guard == GuardStatus::Confirmed;
		match self.restore(W) {
			Ok(_) => {
				if HadGuard {
					W.tell_guard_done();
				}
				self.guard = GuardStatus::Absent;
			}
			Err(E) => {
				W.warn(&format!("taskbar: not restored ({E}); it is tried again, and the guard stays to do it"));
			}
		}

	}
}

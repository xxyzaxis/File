use crate::statefile::WorkAreaRec;

pub const PRIMARY: &str = "Shell_TrayWnd";
pub const SECONDARY: &str = "Shell_SecondaryTrayWnd";

pub fn is_taskbar_class(Class: &str) -> bool {
	Class == PRIMARY || Class == SECONDARY
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveWindow {
	pub handle: isize,
	pub class: String,
	pub pid: u32,
	pub start: u64,
	pub explorer: bool,
	pub visible: bool,
	pub rect: [i32; 4],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
	pub handle: isize,
	pub class: String,
	pub pid: u32,
	pub start: u64,
}

impl Target {
	pub fn of(W: &LiveWindow) -> Target {
		Target { handle: W.handle, class: W.class.clone(), pid: W.pid, start: W.start }
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HideRecord {
	pub host_pid: u32,
	pub host_start: u64,
	pub at_ms: u64,
	pub windows: Vec<Target>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
	OtherClass,
	OtherOwner,
	OtherStart,
	NotExplorer,
	Unproven,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
	Valid,
	Gone,
	Foreign(Why),
}

pub fn judge(T: &Target, Live: &[LiveWindow]) -> Verdict {

	let Some(W) = Live.iter().find(|W| W.handle == T.handle) else { return Verdict::Gone };
	if W.class != T.class {
		return Verdict::Foreign(Why::OtherClass);
	}
	if W.pid != T.pid {
		return Verdict::Foreign(Why::OtherOwner);
	}
	if T.start == 0 || W.start == 0 {
		return Verdict::Foreign(Why::Unproven);
	}
	if W.start != T.start {
		return Verdict::Foreign(Why::OtherStart);
	}
	if !W.explorer {
		return Verdict::Foreign(Why::NotExplorer);
	}
	Verdict::Valid

}

pub fn on_monitor_of(Rect: [i32; 4], Monitors: &[[i32; 4]], Wanted: &[[i32; 4]]) -> bool {

	let Overlap = |M: &[i32; 4]| -> i64 {
		let W = (Rect[2].min(M[2]) - Rect[0].max(M[0])).max(0) as i64;
		let H = (Rect[3].min(M[3]) - Rect[1].max(M[1])).max(0) as i64;
		W * H
	};
	let Dist = |M: &[i32; 4]| -> i64 {
		let Dx = ((Rect[0] + Rect[2]) / 2 - (M[0] + M[2]) / 2) as i64;
		let Dy = ((Rect[1] + Rect[3]) / 2 - (M[1] + M[3]) / 2) as i64;
		Dx * Dx + Dy * Dy
	};
	let Owner = Monitors.iter().max_by_key(|M| (Overlap(M), -Dist(M)));
	Owner.is_some_and(|O| Wanted.contains(O))

}

pub fn windows_to_hide(Live: &[LiveWindow]) -> Vec<Target> {
	Live.iter().filter(|W| is_taskbar_class(&W.class) && W.explorer && W.visible && W.pid != 0 && W.start != 0).map(Target::of).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestorePlan {
	pub show: Vec<Target>,
	pub visible: Vec<Target>,
	pub gone: Vec<Target>,
	pub foreign: Vec<(Target, Why)>,
}

impl RestorePlan {
	pub fn restored_count(&self) -> usize {
		self.show.len() + self.visible.len()
	}
}

pub fn plan_restore(Rec: &HideRecord, Live: &[LiveWindow]) -> RestorePlan {

	let mut P = RestorePlan { show: vec![], visible: vec![], gone: vec![], foreign: vec![] };
	for T in &Rec.windows {
		match judge(T, Live) {
			Verdict::Valid => {
				if Live.iter().any(|W| W.handle == T.handle && W.visible) {
					P.visible.push(T.clone());
				} else {
					P.show.push(T.clone());
				}
			}
			Verdict::Gone => P.gone.push(T.clone()),
			Verdict::Foreign(Why) => P.foreign.push((T.clone(), Why)),
		}
	}
	P

}

pub fn plan_sweep(Live: &[LiveWindow]) -> Vec<Target> {
	Live.iter().filter(|W| is_taskbar_class(&W.class) && W.explorer && !W.visible && W.pid != 0 && W.start != 0).map(Target::of).collect()
}

pub fn merge_record(Existing: Option<&HideRecord>, New: &[Target], HostPid: u32, HostStart: u64, NowMs: u64) -> HideRecord {

	let mut Windows: Vec<Target> = Existing.map(|R| R.windows.clone()).unwrap_or_default();
	for T in New {
		Windows.retain(|O| O.handle != T.handle);
		Windows.push(T.clone());
	}
	HideRecord { host_pid: HostPid, host_start: HostStart, at_ms: NowMs, windows: Windows }

}

pub fn is_stale(Rec: &HideRecord, CurrentPid: u32, CurrentStart: Option<u64>) -> bool {

	if Rec.host_pid != CurrentPid {
		return true;
	}
	match CurrentStart {
		Some(S) if S != 0 && Rec.host_start != 0 => S != Rec.host_start,
		_ => false,
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardStatus {
	Absent,
	Confirmed,
	Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
	SettingOff,
	NoExplorerShell,
	GuardMissing,
	GuardNotConfirmed,
	GuardLost,
	RecordNotSaved,
	NothingToHide,
}

impl Refusal {
	pub fn describe(self) -> &'static str {
		match self {
			Refusal::SettingOff => "the setting is off",
			Refusal::NoExplorerShell => "Explorer does not own the shell window, so there is no Windows taskbar to hide",
			Refusal::GuardMissing => "foldwick-shellguard.exe was not found next to the program",
			Refusal::GuardNotConfirmed => "the guard did not confirm that it is running",
			Refusal::GuardLost => "the guard stopped, so the taskbar is shown again",
			Refusal::RecordNotSaved => "the state file could not be written, so nothing may be hidden",
			Refusal::NothingToHide => "Explorer has no visible taskbar window right now",
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate {
	pub setting_on: bool,
	pub explorer_shell: bool,
	pub guard: GuardStatus,
	pub record_saved: bool,
}

pub fn may_hide(G: &Gate) -> Result<(), Refusal> {

	if !G.setting_on {
		return Err(Refusal::SettingOff);
	}
	if !G.explorer_shell {
		return Err(Refusal::NoExplorerShell);
	}
	match G.guard {
		GuardStatus::Confirmed => {}
		GuardStatus::Absent => return Err(Refusal::GuardNotConfirmed),
		GuardStatus::Lost => return Err(Refusal::GuardLost),
	}
	if !G.record_saved {
		return Err(Refusal::RecordNotSaved);
	}
	Ok(())

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorGeom {
	pub id: String,
	pub rect: [i32; 4],
	pub work: [i32; 4],
	pub primary: bool,
}

pub fn refit_maximized(Win: [i32; 4], Monitor: [i32; 4], From: [i32; 4], To: [i32; 4]) -> Option<[i32; 4]> {

	const FRAME: std::ops::RangeInclusive<i32> = 0..=32;
	if Win == Monitor {
		return None;
	}
	let Over = [From[0] - Win[0], From[1] - Win[1], Win[2] - From[2], Win[3] - From[3]];
	let New = if Over.iter().all(|O| FRAME.contains(O)) {
		[To[0] - Over[0], To[1] - Over[1], To[2] + Over[2], To[3] + Over[3]]
	} else {
		let (Ox, Oy) = (To[0] - Win[0], To[1] - Win[1]);
		if !FRAME.contains(&Ox) || !FRAME.contains(&Oy) {
			return None;
		}
		[Win[0], Win[1], To[2] + Ox, To[3] + Oy]
	};
	(New != Win && New[2] > New[0] && New[3] > New[1]).then_some(New)

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkChange {
	pub id: String,
	pub from: [i32; 4],
	pub to: [i32; 4],
}

pub fn originals_to_save(Already: &[WorkAreaRec], Changes: &[WorkChange]) -> Vec<WorkAreaRec> {

	let mut Out = Already.to_vec();
	for C in Changes {
		if !Out.iter().any(|O| O.monitor == C.id) {
			Out.push(WorkAreaRec { monitor: C.id.clone(), rect: C.from });
		}
	}
	Out

}

#[derive(Clone, Debug)]
pub struct Backoff {
	first_gap_ms: u64,
	max_gap_ms: u64,
	last_allowed: Option<(u64, u64)>,
	last_asked: u64,
	asked_since_allow: bool,
}

pub const HELD_MS: u64 = 5_000;

impl Backoff {
	pub fn new(FirstGapMs: u64, MaxGapMs: u64) -> Backoff {
		Backoff { first_gap_ms: FirstGapMs, max_gap_ms: MaxGapMs, last_allowed: None, last_asked: 0, asked_since_allow: false }
	}

	pub fn allow(&mut self, NowMs: u64) -> bool {

		let Held = !self.asked_since_allow && self.last_allowed.is_some_and(|(At, _)| NowMs.saturating_sub(At) >= HELD_MS);
		self.asked_since_allow = true;
		let Quiet = Held || NowMs.saturating_sub(self.last_asked) >= self.max_gap_ms;
		self.last_asked = NowMs;
		let Gap = match self.last_allowed {
			Some((At, Gap)) if !Quiet => {
				if NowMs.saturating_sub(At) < Gap {
					return false;
				}
				(Gap * 2).min(self.max_gap_ms)
			}
			_ => self.first_gap_ms,
		};
		self.last_allowed = Some((NowMs, Gap));
		self.asked_since_allow = false;
		true

	}

	pub fn reset(&mut self) {
		self.last_allowed = None;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_maximized_window_follows_its_work_area_and_a_full_screen_one_is_left_alone() {

		let Mon = [0, 0, 2560, 1440];
		let (Old, New) = ([0, 0, 2560, 1392], [0, 0, 2560, 1362]);
		assert_eq!(refit_maximized([-8, -8, 2568, 1400], Mon, Old, New), Some([-8, -8, 2568, 1370]));
		assert_eq!(refit_maximized([0, 0, 2560, 1392], Mon, Old, New), Some([0, 0, 2560, 1362]));
		let Side = [2560, -618, 4000, 1942];
		let SideOld = [2560, -618, 4000, 1894];
		assert_eq!(refit_maximized([2552, -626, 4008, 1902], Side, SideOld, Side), Some([2552, -626, 4008, 1950]));
		assert_eq!(refit_maximized([2552, -626, 4008, 1950], Side, Side, SideOld), Some([2552, -626, 4008, 1902]));
		assert_eq!(refit_maximized([-8, -8, 2568, 1448], Mon, Old, New), Some([-8, -8, 2568, 1370]));
		assert_eq!(refit_maximized(Mon, Mon, Old, New), None);
		assert_eq!(refit_maximized([-8, -8, 2568, 1370], Mon, New, New), None);
		assert_eq!(refit_maximized([300, 200, 1500, 900], Mon, Old, New), None);

	}

	fn live(Handle: isize, Class: &str, Pid: u32, Start: u64, Visible: bool) -> LiveWindow {
		LiveWindow { handle: Handle, class: Class.into(), pid: Pid, start: Start, explorer: true, visible: Visible, rect: [0, 1392, 2560, 1440] }
	}

	fn t(Handle: isize, Class: &str, Pid: u32, Start: u64) -> Target {
		Target { handle: Handle, class: Class.into(), pid: Pid, start: Start }
	}

	#[test]
	fn only_visible_explorer_taskbars_with_a_provable_owner_are_hidden() {

		let mut Other = live(5, PRIMARY, 100, 7, true);
		Other.explorer = false;
		let List = vec![
			live(1, PRIMARY, 100, 7, true),
			live(2, SECONDARY, 100, 7, true),
			live(3, SECONDARY, 100, 7, false),
			live(4, "Other_Class", 100, 7, true),
			Other,
			live(6, PRIMARY, 100, 0, true),
		];
		let Got: Vec<isize> = windows_to_hide(&List).iter().map(|T| T.handle).collect();
		assert_eq!(Got, vec![1, 2]);

	}

	#[test]
	fn a_recorded_window_is_acted_on_only_if_it_is_still_the_same_window() {

		let Rec = t(1, SECONDARY, 100, 7);
		assert_eq!(judge(&Rec, &[live(1, SECONDARY, 100, 7, false)]), Verdict::Valid);
		assert_eq!(judge(&Rec, &[]), Verdict::Gone);
		assert_eq!(judge(&Rec, &[live(2, SECONDARY, 100, 7, false)]), Verdict::Gone);
		assert_eq!(judge(&Rec, &[live(1, PRIMARY, 100, 7, false)]), Verdict::Foreign(Why::OtherClass));
		assert_eq!(judge(&Rec, &[live(1, SECONDARY, 101, 7, false)]), Verdict::Foreign(Why::OtherOwner));
		assert_eq!(judge(&Rec, &[live(1, SECONDARY, 100, 8, false)]), Verdict::Foreign(Why::OtherStart));
		let mut Not = live(1, SECONDARY, 100, 7, false);
		Not.explorer = false;
		assert_eq!(judge(&Rec, &[Not]), Verdict::Foreign(Why::NotExplorer));
		assert_eq!(judge(&t(1, SECONDARY, 100, 0), &[live(1, SECONDARY, 100, 7, false)]), Verdict::Foreign(Why::Unproven));

	}

	#[test]
	fn a_restore_plan_shows_the_hidden_counts_the_visible_and_leaves_foreign_windows_alone() {

		let Rec = HideRecord { host_pid: 9, host_start: 1, at_ms: 5, windows: vec![t(1, PRIMARY, 100, 7), t(2, SECONDARY, 100, 7), t(3, SECONDARY, 100, 7), t(4, SECONDARY, 55, 7)] };
		let List = vec![live(1, PRIMARY, 100, 7, false), live(2, SECONDARY, 100, 7, true), live(4, SECONDARY, 66, 7, false)];
		let P = plan_restore(&Rec, &List);
		assert_eq!(P.show, vec![t(1, PRIMARY, 100, 7)]);
		assert_eq!(P.visible, vec![t(2, SECONDARY, 100, 7)]);
		assert_eq!(P.gone, vec![t(3, SECONDARY, 100, 7)]);
		assert_eq!(P.foreign, vec![(t(4, SECONDARY, 55, 7), Why::OtherOwner)]);
		assert_eq!(P.restored_count(), 2);

	}

	#[test]
	fn the_sweep_shows_only_hidden_taskbars_of_explorer() {

		let mut Other = live(3, SECONDARY, 100, 7, false);
		Other.explorer = false;
		let Got = plan_sweep(&[live(1, PRIMARY, 100, 7, false), live(2, SECONDARY, 100, 7, true), Other, live(4, "X", 1, 1, false)]);
		assert_eq!(Got, vec![t(1, PRIMARY, 100, 7)]);

	}

	#[test]
	fn merging_keeps_old_entries_and_replaces_a_reused_handle() {

		let Old = HideRecord { host_pid: 9, host_start: 1, at_ms: 5, windows: vec![t(1, PRIMARY, 100, 7), t(2, SECONDARY, 100, 7)] };
		let R = merge_record(Some(&Old), &[t(2, SECONDARY, 200, 9), t(3, SECONDARY, 200, 9)], 9, 1, 50);
		assert_eq!(R.windows, vec![t(1, PRIMARY, 100, 7), t(2, SECONDARY, 200, 9), t(3, SECONDARY, 200, 9)]);
		assert_eq!(R.at_ms, 50);
		assert_eq!(merge_record(None, &[], 9, 1, 3).windows, vec![]);

	}

	#[test]
	fn a_record_of_another_host_or_of_a_reused_process_id_is_stale() {

		let Rec = HideRecord { host_pid: 9, host_start: 100, at_ms: 5, windows: vec![] };
		assert!(!is_stale(&Rec, 9, Some(100)));
		assert!(is_stale(&Rec, 10, Some(100)));
		assert!(is_stale(&Rec, 9, Some(101)), "same id, different start: the id was reused");
		assert!(!is_stale(&Rec, 9, None), "the id matches and the start could not be read");

	}

	#[test]
	fn the_gate_refuses_in_order_and_opens_only_when_everything_holds() {

		let IsOk = Gate { setting_on: true, explorer_shell: true, guard: GuardStatus::Confirmed, record_saved: true };
		assert_eq!(may_hide(&IsOk), Ok(()));
		assert_eq!(may_hide(&Gate { setting_on: false, ..IsOk }), Err(Refusal::SettingOff));
		assert_eq!(may_hide(&Gate { explorer_shell: false, ..IsOk }), Err(Refusal::NoExplorerShell));
		assert_eq!(may_hide(&Gate { guard: GuardStatus::Absent, ..IsOk }), Err(Refusal::GuardNotConfirmed));
		assert_eq!(may_hide(&Gate { guard: GuardStatus::Lost, ..IsOk }), Err(Refusal::GuardLost));
		assert_eq!(may_hide(&Gate { record_saved: false, ..IsOk }), Err(Refusal::RecordNotSaved));

	}

	#[test]
	fn saved_originals_keep_the_first_rectangle_of_an_unfinished_run() {

		let Already = vec![WorkAreaRec { monitor: "A".into(), rect: [0, 0, 2560, 1392] }];
		let Ch = vec![
			WorkChange { id: "A".into(), from: [0, 0, 2560, 1440], to: [0, 0, 2560, 1440] },
			WorkChange { id: "B".into(), from: [1, 2, 3, 4], to: [1, 2, 3, 5] },
		];
		let Got = originals_to_save(&Already, &Ch);
		assert_eq!(Got, vec![WorkAreaRec { monitor: "A".into(), rect: [0, 0, 2560, 1392] }, WorkAreaRec { monitor: "B".into(), rect: [1, 2, 3, 4] }]);

	}

	#[test]
	fn the_backoff_answers_at_once_then_with_growing_pauses_and_starts_over_after_quiet() {

		let mut b = Backoff::new(2_000, 60_000);
		assert!(b.allow(0), "the first answer is at once");
		assert!(!b.allow(1_000));
		assert!(b.allow(2_000), "after the first pause");
		assert!(!b.allow(5_000));
		assert!(b.allow(6_000), "after a pause twice as long");
		let Allowed: Vec<u64> = (7..600).map(|S| S * 1_000).filter(|&T| b.allow(T)).collect();
		assert_eq!(Allowed[..4], [14_000, 30_000, 62_000, 122_000]);
		assert!(Allowed[2..].windows(2).all(|w| w[1] - w[0] >= 60_000), "{Allowed:?}");
		assert!(b.allow(700_000));
		assert!(b.allow(702_000));

	}

	#[test]
	fn a_work_area_that_held_a_while_is_set_again_at_once_a_fight_still_backs_off() {

		let mut b = Backoff::new(2_000, 60_000);
		assert!(b.allow(0));
		let mut Fight = Vec::new();
		let mut T = 1_000;
		while Fight.len() < 3 {
			if b.allow(T) {
				Fight.push(T);
			}
			T += 1_000;
		}
		assert_eq!(Fight, [2_000, 6_000, 14_000], "the pauses grow");
		let Last = 14_000;
		for K in 1..6 {
			let T = Last + K * 30_000;
			assert!(b.allow(T), "taken back 30 s after it was set: answered at once");
			assert!(!b.allow(T + 500), "taken back half a second later: that is a fight again");
		}

	}

	#[test]
	fn a_reset_backoff_answers_at_once() {

		let mut b = Backoff::new(2_000, 60_000);
		assert!(b.allow(0) && b.allow(2_000) && !b.allow(3_000));
		b.reset();
		assert!(b.allow(3_100));

	}
}

#[cfg(test)]
mod on_monitor_tests {
	use super::on_monitor_of;

	const A: [i32; 4] = [0, 0, 2560, 1440];
	const B: [i32; 4] = [-1440, -200, 0, 2359];

	#[test]
	fn a_window_belongs_to_the_monitor_it_overlaps_most_or_is_nearest_to() {

		let All = [A, B];
		assert!(on_monitor_of([0, 1392, 2560, 1440], &All, &[A]));
		assert!(!on_monitor_of([0, 1392, 2560, 1440], &All, &[B]));
		assert!(on_monitor_of([-1440, 2357, 0, 2405], &All, &[B]));
		assert!(on_monitor_of([-1440, 2400, 0, 2448], &All, &[B]));
		assert!(!on_monitor_of([-1440, 2400, 0, 2448], &All, &[A]));
		assert!(!on_monitor_of([0, 0, 10, 10], &[], &[A]));

	}
}

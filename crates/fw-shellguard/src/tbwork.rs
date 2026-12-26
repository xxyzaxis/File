use crate::statefile::WorkAreaRec;
use crate::tbmodel::{MonitorGeom, WorkChange};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockEdge {
	#[default]
	Bottom,
	Right,
}

pub fn monitor_less_band_on(Monitor: [i32; 4], Thickness: i32, Edge: DockEdge) -> [i32; 4] {

	let [Left, Top, Right, Bottom] = Monitor;
	let Thickness = Thickness.max(1);
	match Edge {
		DockEdge::Bottom => [Left, Top, Right, (Bottom - Thickness).max(Top + 1)],
		DockEdge::Right => [Left, Top, (Right - Thickness).max(Left + 1), Bottom],
	}

}

pub fn monitor_less_band(Monitor: [i32; 4], Thickness: i32) -> [i32; 4] {
	monitor_less_band_on(Monitor, Thickness, DockEdge::Bottom)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
	Left,
	Top,
	Right,
	Bottom,
}

fn near(a: i32, b: i32) -> bool {
	(a - b).abs() <= 1
}

fn same(a: [i32; 4], b: [i32; 4]) -> bool {
	a.iter().zip(b.iter()).all(|(X, Y)| near(*X, *Y))
}

fn area(a: [i32; 4], b: [i32; 4]) -> i64 {

	let W = (a[2].min(b[2]) - a[0].max(b[0])).max(0) as i64;
	let H = (a[3].min(b[3]) - a[1].max(b[1])).max(0) as i64;
	W * H

}

fn owner_of(Monitors: &[MonitorGeom], Bar: &[i32; 4]) -> Option<usize> {
	Monitors.iter().enumerate().filter(|(_, M)| area(M.rect, *Bar) > 0).max_by_key(|(_, M)| area(M.rect, *Bar)).map(|(I, _)| I)
}

fn inside(Inner: [i32; 4], Outer: [i32; 4]) -> bool {
	Inner[2] > Inner[0] && Inner[3] > Inner[1] && Inner[0] >= Outer[0] && Inner[1] >= Outer[1] && Inner[2] <= Outer[2] && Inner[3] <= Outer[3]
}

pub fn side_of(Monitor: [i32; 4], Bar: [i32; 4]) -> Option<Side> {

	let (Mw, Mh) = (Monitor[2] - Monitor[0], Monitor[3] - Monitor[1]);
	let (Bw, Bh) = (Bar[2] - Bar[0], Bar[3] - Bar[1]);
	if Mw <= 0 || Mh <= 0 || Bw <= 0 || Bh <= 0 {
		return None;
	}
	let Wide = i64::from(Bw) * 10 >= i64::from(Mw) * 9;
	let Tall = i64::from(Bh) * 10 >= i64::from(Mh) * 9;
	if Wide && near(Bar[3], Monitor[3]) && Bar[1] > Monitor[1] + Mh / 2 {
		Some(Side::Bottom)
	} else if Wide && near(Bar[1], Monitor[1]) && Bar[3] < Monitor[1] + Mh / 2 {
		Some(Side::Top)
	} else if Tall && near(Bar[0], Monitor[0]) && Bar[2] < Monitor[0] + Mw / 2 {
		Some(Side::Left)
	} else if Tall && near(Bar[2], Monitor[2]) && Bar[0] > Monitor[0] + Mw / 2 {
		Some(Side::Right)
	} else {
		None
	}

}

pub fn without_strip(Monitor: [i32; 4], Bar: [i32; 4]) -> [i32; 4] {

	let [L, T, R, b] = Monitor;
	match side_of(Monitor, Bar) {
		Some(Side::Left) => [Bar[2], T, R, b],
		Some(Side::Top) => [L, Bar[3], R, b],
		Some(Side::Right) => [L, T, Bar[0], b],
		Some(Side::Bottom) => [L, T, R, Bar[1]],
		None => Monitor,
	}

}

pub fn target_for(Monitor: [i32; 4], Primary: bool, Band: Option<i32>) -> [i32; 4] {
	match (Primary, Band) {
		(true, Some(T)) => monitor_less_band(Monitor, T),
		_ => Monitor,
	}
}

pub fn target_for_monitor(Monitor: [i32; 4], Primary: bool, Band: Option<i32>, Other: Option<i32>) -> [i32; 4] {
	target_for_monitor_on(Monitor, Primary, Band, Other, DockEdge::Bottom)
}

pub fn target_for_monitor_on(Monitor: [i32; 4], Primary: bool, Band: Option<i32>, Other: Option<i32>, Edge: DockEdge) -> [i32; 4] {

	let Thickness = if Primary { Band } else { Other };
	Thickness.map_or(Monitor, |T| monitor_less_band_on(Monitor, T, Edge))

}

fn band_cut(Work: [i32; 4], StripOnly: [i32; 4]) -> bool {
	near(Work[0], StripOnly[0]) && near(Work[1], StripOnly[1]) && near(Work[2], StripOnly[2]) && Work[3] < StripOnly[3] - 1 && Work[3] > StripOnly[1] + (StripOnly[3] - StripOnly[1]) / 2
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
	NotOurs,
	Foreign,
	AsWanted,
	Set,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorPlan {
	pub id: String,
	pub primary: bool,
	pub rect: [i32; 4],
	pub work_now: [i32; 4],
	pub target: [i32; 4],
	pub user_work: [i32; 4],
	pub band_held: bool,
	pub verdict: Verdict,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EdgePlan {
	pub monitors: Vec<MonitorPlan>,
}

impl EdgePlan {
	pub fn changes(&self) -> Vec<WorkChange> {
		self.monitors.iter().filter(|M| M.verdict == Verdict::Set).map(|M| WorkChange { id: M.id.clone(), from: M.work_now, to: M.target }).collect()
	}

	pub fn originals(&self) -> Vec<WorkChange> {
		self.monitors.iter().filter(|M| matches!(M.verdict, Verdict::Set | Verdict::AsWanted)).map(|M| WorkChange { id: M.id.clone(), from: M.user_work, to: M.target }).collect()
	}

	pub fn any_ours(&self) -> bool {
		self.monitors.iter().any(|M| matches!(M.verdict, Verdict::Set | Verdict::AsWanted))
	}

	pub fn primary(&self) -> Option<&MonitorPlan> {
		self.monitors.iter().find(|M| M.primary)
	}

	pub fn primary_ours(&self) -> bool {
		self.primary().is_some_and(|M| matches!(M.verdict, Verdict::Set | Verdict::AsWanted))
	}

	pub fn dock_edge(&self, Band: Option<i32>) -> Option<[i32; 4]> {
		self.dock_edge_on(Band, DockEdge::Bottom)
	}

	pub fn dock_edge_on(&self, Band: Option<i32>, Edge: DockEdge) -> Option<[i32; 4]> {

		let M = self.primary()?;
		let [L, T, R, b] = M.rect;
		let Target = Band.map_or(M.rect, |Thickness| monitor_less_band_on(M.rect, Thickness, Edge));
		Some(match Edge {
			DockEdge::Bottom => [L, Target[3], R, b],
			DockEdge::Right => [Target[2], T, R, b],
		})

	}
}

pub fn plan_edge(Monitors: &[MonitorGeom], Bars: &[[i32; 4]], Band: Option<i32>) -> EdgePlan {
	plan_edge_held(Monitors, Bars, Band, &[])
}

pub fn plan_edge_held(Monitors: &[MonitorGeom], Bars: &[[i32; 4]], Band: Option<i32>, Held: &[[i32; 4]]) -> EdgePlan {
	plan_edge_bands(Monitors, Bars, Band, Held, &[])
}

pub fn plan_edge_bands(Monitors: &[MonitorGeom], Bars: &[[i32; 4]], Band: Option<i32>, Held: &[[i32; 4]], OtherBands: &[(String, i32)]) -> EdgePlan {
	plan_edge_bands_on(Monitors, Bars, Band, Held, OtherBands, DockEdge::Bottom)
}

pub fn plan_edge_bands_on(Monitors: &[MonitorGeom], Bars: &[[i32; 4]], Band: Option<i32>, Held: &[[i32; 4]], OtherBands: &[(String, i32)], DockEdge: DockEdge) -> EdgePlan {

	let mut Out = Vec::with_capacity(Monitors.len());
	for (I, M) in Monitors.iter().enumerate() {
		let Bar = Bars.iter().find(|b| owner_of(Monitors, b) == Some(I));
		let Other = OtherBands.iter().find(|(Id, _)| *Id == M.id).map(|(_, T)| *T);
		let Target = target_for_monitor_on(M.rect, M.primary, Band, Other, DockEdge);
		let mut Plan = MonitorPlan { id: M.id.clone(), primary: M.primary, rect: M.rect, work_now: M.work, target: Target, user_work: M.rect, band_held: false, verdict: Verdict::NotOurs };
		if let Some(Bar) = Bar {
			Plan.verdict = Verdict::Foreign;
			let Parked = M.primary
				&& near(Bar[0], M.rect[0]) && near(Bar[2], M.rect[2])
				&& (1..=8).contains(&(M.rect[3] - Bar[1]))
				&& Bar[3] > M.rect[3] + 1 && Bar[3] - Bar[1] < (M.rect[3] - M.rect[1]) / 2;
			if Parked {
				if same(M.work, Target) {
					Plan.verdict = Verdict::AsWanted;
				} else if same(M.work, M.rect) || Held.iter().any(|H| same(M.work, *H)) {
					Plan.verdict = Verdict::Set;
				}
				Out.push(Plan);
				continue;
			}
			if let Some(Side) = side_of(M.rect, *Bar) {
				let StripOnly = without_strip(M.rect, *Bar);
				Plan.user_work = if same(M.work, M.rect) { M.rect } else { StripOnly };
				let OwnBand = if Side == Side::Bottom && DockEdge == DockEdge::Bottom {
					band_cut(M.work, StripOnly)
				} else {
					Band.is_some_and(|T| same(M.work, monitor_less_band_on(StripOnly, T, DockEdge)))
				};
				Plan.band_held = M.primary && !same(M.work, Target) && OwnBand;
				if same(M.work, Target) {
					Plan.verdict = Verdict::AsWanted;
				} else if same(M.work, StripOnly) || same(M.work, M.rect) || Plan.band_held || Held.iter().any(|H| same(M.work, *H)) {
					Plan.verdict = Verdict::Set;
				}
			}
		}
		Out.push(Plan);
	}
	EdgePlan { monitors: Out }

}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkRestore {
	pub put: Vec<[i32; 4]>,
	pub refreshed: usize,
	pub dropped: usize,
}

pub fn work_restore(Originals: &[WorkAreaRec], Monitors: &[MonitorGeom], Bars: &[[i32; 4]], Autohide: Option<bool>) -> WorkRestore {

	let mut Out = WorkRestore::default();
	for O in Originals {
		if Monitors.is_empty() {
			if O.rect[2] > O.rect[0] && O.rect[3] > O.rect[1] {
				Out.put.push(O.rect);
			} else {
				Out.dropped += 1;
			}
			continue;
		}
		let Some((I, M)) = Monitors.iter().enumerate().find(|(_, M)| M.id == O.monitor) else {
			Out.dropped += 1;
			continue;
		};
		let Fresh = Bars.iter().find(|b| owner_of(Monitors, b) == Some(I) && side_of(M.rect, **b).is_some()).map(|b| without_strip(M.rect, *b));
		match Fresh {
			Some(F) if same(O.rect, F) || (same(O.rect, M.rect) && Autohide != Some(false)) => Out.put.push(O.rect),
			Some(F) => {
				Out.put.push(F);
				Out.refreshed += 1;
			}
			None if inside(O.rect, M.rect) => Out.put.push(O.rect),
			None => Out.dropped += 1,
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	const A: [i32; 4] = [0, 0, 2560, 1440];
	const BAR: [i32; 4] = [0, 1392, 2560, 1440];

	fn mon(Id: &str, Rect: [i32; 4], Work: [i32; 4], Primary: bool) -> MonitorGeom {
		MonitorGeom { id: Id.into(), rect: Rect, work: Work, primary: Primary }
	}

	fn verdicts(P: &EdgePlan) -> Vec<Verdict> {
		P.monitors.iter().map(|M| M.verdict).collect()
	}

	#[test]
	fn the_band_is_cut_from_the_bottom_and_never_empties_the_monitor() {

		assert_eq!(monitor_less_band(A, 78), [0, 0, 2560, 1362]);
		assert_eq!(monitor_less_band(A, 0), [0, 0, 2560, 1439], "a band is at least one pixel");
		assert_eq!(monitor_less_band([0, 0, 100, 50], 500), [0, 0, 100, 1], "never an empty or inverted work area");
		assert_eq!(monitor_less_band([-1440, -200, 0, 2359], 78), [-1440, -200, 0, 2281], "a negative origin works the same");

	}

	#[test]
	fn right_dock_band_is_independent_of_the_native_taskbar_edge() {

		let Rect = [-1920, 100, 0, 1180];
		let Right = [-72, 100, 0, 1180];
		let Expected = [-1920, 100, -72, 1180];
		assert_eq!(monitor_less_band_on(Rect, 72, DockEdge::Right), Expected);
		assert_eq!(monitor_less_band_on(Rect, 5000, DockEdge::Right), [-1920, 100, -1919, 1180]);
		for Bar in [
			[-1920, 1132, 0, 1180],
			[-1920, 100, -1872, 1180],
			[-48, 100, 0, 1180],
			[-1920, 100, 0, 148],
		] {
			let Strip = without_strip(Rect, Bar);
			let Registered = monitor_less_band_on(Strip, 72, DockEdge::Right);
			let P = plan_edge_bands_on(
				&[mon("A", Rect, Registered, true)],
				&[Bar],
				Some(72),
				&[],
				&[],
				DockEdge::Right,
			);
			assert_eq!(P.changes()[0].to, Expected);
			assert_eq!(P.originals()[0].from, Strip);
			assert_eq!(P.dock_edge_on(Some(72), DockEdge::Right), Some(Right));
			assert_eq!(P.dock_edge_on(None, DockEdge::Right), Some([0, 100, 0, 1180]));
		}

	}

	#[test]
	fn the_target_keeps_a_band_on_the_primary_monitor_only_and_only_when_the_dock_reserves() {

		assert_eq!(target_for(A, true, Some(78)), [0, 0, 2560, 1362]);
		assert_eq!(target_for(A, true, None), A);
		assert_eq!(target_for([-1440, -200, 0, 2359], false, Some(78)), [-1440, -200, 0, 2359]);
		assert_eq!(target_for([-1440, -200, 0, 2359], false, None), [-1440, -200, 0, 2359]);

	}

	#[test]
	fn a_monitor_that_is_not_the_primary_one_keeps_the_band_of_the_dock_on_it() {

		let b = [-1440, -200, 0, 2359];
		assert_eq!(target_for_monitor(b, false, Some(78), Some(80)), [-1440, -200, 0, 2279]);
		assert_eq!(target_for_monitor(b, false, Some(78), None), b);
		assert_eq!(target_for_monitor(A, true, Some(78), Some(80)), [0, 0, 2560, 1362]);
		assert_eq!(target_for_monitor(A, true, None, Some(80)), A);
		assert_eq!(target_for_monitor(A, true, Some(78), None), target_for(A, true, Some(78)));

	}

	#[test]
	fn with_no_band_for_the_other_monitors_the_plan_is_the_one_of_before() {

		let Ms = [mon("A", A, [0, 0, 2560, 1314], true), mon("B", [-1440, -200, 0, 2359], [-1440, -200, 0, 2311], false)];
		let Bars = [BAR, [-1440, 2311, 0, 2359]];
		assert_eq!(plan_edge_bands(&Ms, &Bars, Some(78), &[], &[]), plan_edge_held(&Ms, &Bars, Some(78), &[]));
		assert_eq!(plan_edge_bands(&Ms, &Bars, Some(78), &[], &[("C".into(), 80)]), plan_edge_held(&Ms, &Bars, Some(78), &[]));

	}

	#[test]
	fn a_secondary_monitor_with_a_dock_is_set_to_the_monitor_less_the_docks_band_and_a_changed_band_is_ours_to_change() {

		let b = [-1440, -200, 0, 2359];
		let Strip = [-1440, 2311, 0, 2359];
		let Bars = [BAR, Strip];
		let Bands = [("B".to_string(), 80)];
		let Ms = [mon("A", A, [0, 0, 2560, 1362], true), mon("B", b, [-1440, -200, 0, 2311], false)];
		let P = plan_edge_bands(&Ms, &Bars, Some(78), &[], &Bands);
		assert_eq!((P.monitors[1].verdict, P.monitors[1].target), (Verdict::Set, [-1440, -200, 0, 2279]));
		assert_eq!(P.monitors[1].user_work, [-1440, -200, 0, 2311], "what the user has without the dock: the monitor less the taskbar's strip");
		let Ms = [mon("A", A, [0, 0, 2560, 1362], true), mon("B", b, [-1440, -200, 0, 2279], false)];
		assert_eq!(plan_edge_bands(&Ms, &Bars, Some(78), &[], &Bands).monitors[1].verdict, Verdict::AsWanted);
		let Thin = [("B".to_string(), 56)];
		let Held = [[-1440, -200, 0, 2279]];
		let P = plan_edge_bands(&Ms, &Bars, Some(78), &Held, &Thin);
		assert_eq!((P.monitors[1].verdict, P.monitors[1].target), (Verdict::Set, [-1440, -200, 0, 2303]));
		let P = plan_edge_bands(&Ms, &Bars, Some(78), &Held, &[]);
		assert_eq!((P.monitors[1].verdict, P.monitors[1].target), (Verdict::Set, b));
		let Foreign = [mon("A", A, [0, 0, 2560, 1362], true), mon("B", b, [-1300, -200, 0, 2311], false)];
		assert_eq!(plan_edge_bands(&Foreign, &Bars, Some(78), &[], &Bands).monitors[1].verdict, Verdict::Foreign);

	}

	#[test]
	fn the_numbers_of_the_users_pc_give_the_dock_the_bottom_edge() {

		let M = mon("A", A, [0, 0, 2560, 1314], true);
		let P = plan_edge(std::slice::from_ref(&M), &[BAR], Some(78));
		assert_eq!(verdicts(&P), vec![Verdict::Set]);
		assert_eq!(P.monitors[0].target, [0, 0, 2560, 1362], "the work area ends where the band begins; no 48 px of strip under it");
		assert_eq!(P.monitors[0].user_work, [0, 0, 2560, 1392], "what the user has without the dock's band: the monitor less the taskbar");
		assert_eq!(P.dock_edge(Some(78)), Some([0, 1362, 2560, 1440]), "the dock's band is the bottom strip of the monitor");
		let M = mon("A", A, [0, 0, 2560, 1392], true);
		let P = plan_edge(std::slice::from_ref(&M), &[BAR], Some(78));
		assert_eq!((verdicts(&P), P.monitors[0].user_work), (vec![Verdict::Set], [0, 0, 2560, 1392]));
		let P = plan_edge(&[M], &[BAR], None);
		assert_eq!(P.monitors[0].target, A);
		assert_eq!(P.dock_edge(None), Some([0, 1440, 2560, 1440]), "an empty strip at the bottom: the islands are still placed from the edge");

	}

	#[test]
	fn a_work_area_that_is_the_target_already_is_as_wanted_and_remembers_the_users_own() {

		let M = mon("A", A, [0, 0, 2560, 1362], true);
		let P = plan_edge(&[M], &[BAR], Some(78));
		assert_eq!(verdicts(&P), vec![Verdict::AsWanted]);
		assert_eq!(P.originals(), vec![WorkChange { id: "A".into(), from: [0, 0, 2560, 1392], to: [0, 0, 2560, 1362] }]);
		assert!(P.changes().is_empty() && P.primary_ours());

	}

	#[test]
	fn a_strip_that_explorer_does_not_reserve_is_set_too_and_the_whole_monitor_is_what_the_user_has() {

		let M = mon("A", A, A, true);
		let P = plan_edge(&[M], &[BAR], Some(78));
		assert_eq!(verdicts(&P), vec![Verdict::Set]);
		assert_eq!(P.monitors[0].user_work, A, "what is read is what is written down");
		assert_eq!(P.originals(), vec![WorkChange { id: "A".into(), from: A, to: [0, 0, 2560, 1362] }]);

	}

	#[test]
	fn the_work_area_read_as_the_target_already_keeps_the_whole_monitor_when_that_is_what_it_is() {

		let M = mon("A", A, A, true);
		let P = plan_edge(&[M], &[BAR], None);
		assert_eq!((verdicts(&P), P.monitors[0].user_work), (vec![Verdict::AsWanted], A));

	}

	#[test]
	fn another_toolbar_means_the_monitor_is_left_alone() {

		let M = mon("A", A, [0, 30, 2560, 1392], true);
		let P = plan_edge(&[M], &[BAR], Some(78));
		assert_eq!(verdicts(&P), vec![Verdict::Foreign]);
		assert!(P.changes().is_empty() && P.originals().is_empty() && !P.any_ours() && !P.primary_ours());
		let M = mon("A", A, [0, 0, 2560, 400], true);
		assert_eq!(verdicts(&plan_edge(&[M], &[BAR], Some(78))), vec![Verdict::Foreign]);
		let M = mon("B", A, [0, 0, 2560, 1314], false);
		assert_eq!(verdicts(&plan_edge(&[M], &[BAR], Some(78))), vec![Verdict::Foreign]);

	}

	#[test]
	fn a_taskbar_that_is_not_on_an_edge_or_a_monitor_without_ours_is_not_touched() {

		let M = mon("A", A, [0, 0, 2560, 1392], true);
		assert_eq!(verdicts(&plan_edge(std::slice::from_ref(&M), &[[100, 1392, 900, 1440]], Some(78))), vec![Verdict::Foreign], "a bar that does not span the monitor");
		assert_eq!(verdicts(&plan_edge(std::slice::from_ref(&M), &[[0, 600, 2560, 648]], Some(78))), vec![Verdict::Foreign], "not touching an edge");
		assert_eq!(verdicts(&plan_edge(std::slice::from_ref(&M), &[[5000, 1392, 7560, 1440]], Some(78))), vec![Verdict::NotOurs], "no monitor under it");
		assert_eq!(verdicts(&plan_edge(std::slice::from_ref(&M), &[], Some(78))), vec![Verdict::NotOurs], "no taskbar of ours at all");
		assert!(plan_edge(&[], &[BAR], Some(78)).monitors.is_empty());

	}

	#[test]
	fn two_monitors_are_decided_one_by_one_and_the_second_is_given_whole() {

		let a = mon("A", A, [0, 0, 2560, 1314], true);
		let b = mon("B", [-1440, -200, 0, 2359], [-1440, -200, 0, 2311], false);
		let Bars = [BAR, [-1440, 2311, 0, 2359]];
		let P = plan_edge(&[a, b], &Bars, Some(78));
		assert_eq!(verdicts(&P), vec![Verdict::Set, Verdict::Set]);
		let Ch = P.changes();
		assert_eq!(Ch[0].to, [0, 0, 2560, 1362]);
		assert_eq!(Ch[1].to, [-1440, -200, 0, 2359], "the other monitor: the whole monitor, no band of ours");
		assert_eq!(P.originals()[1].from, [-1440, -200, 0, 2311]);
		let a = mon("A", A, [0, 0, 2560, 1314], true);
		let b = mon("B", [-1440, -200, 0, 2359], [-1440, -200, 0, 2311], false);
		let P = plan_edge(&[a, b], &[[-1440, 2311, 0, 2359]], Some(78));
		assert_eq!(verdicts(&P), vec![Verdict::NotOurs, Verdict::Set]);
		assert!(!P.primary_ours(), "the primary monitor is not ours: the dock keeps its own registration there");
		assert!(P.any_ours());

	}

	#[test]
	fn a_taskbar_on_any_edge_releases_its_strip_and_restores_it_on_exit() {

		let Rect = [0, 0, 1920, 1080];
		for (Bar, Strip) in [
			([0, 0, 48, 1080], [48, 0, 1920, 1080]),
			([1872, 0, 1920, 1080], [0, 0, 1872, 1080]),
			([0, 0, 1920, 48], [0, 48, 1920, 1080]),
			([0, 1032, 1920, 1080], [0, 0, 1920, 1032]),
		] {
			let Registered = monitor_less_band(Strip, 78);
			let M = mon("A", Rect, Registered, true);
			let P = plan_edge(&[M], &[Bar], Some(78));
			assert_eq!(verdicts(&P), vec![Verdict::Set], "{Bar:?}");
			assert!(P.monitors[0].band_held && P.primary_ours());
			assert_eq!(P.originals()[0].from, Strip);
			assert_eq!(P.changes()[0].to, [0, 0, 1920, 1002]);
			let P = plan_edge(&[mon("A", Rect, Strip, true)], &[Bar], None);
			assert!(!P.monitors[0].band_held);
			assert_eq!(P.changes()[0].to, Rect);
			let Restored = work_restore(&[rec("A", Strip)], &[mon("A", Rect, Rect, true)], &[Bar], None);
			assert_eq!(Restored.put, vec![Strip]);
		}

	}

	#[test]
	fn a_side_taskbar_does_not_erase_an_unrelated_reservation() {

		let Rect = [0, 0, 1920, 1080];
		let Bar = [1872, 0, 1920, 1080];
		for Work in [[0, 30, 1872, 1080], [0, 0, 1872, 900], [20, 0, 1872, 1002]] {
			let P = plan_edge(&[mon("A", Rect, Work, true)], &[Bar], Some(78));
			assert_eq!(verdicts(&P), vec![Verdict::Foreign]);
			assert!(P.changes().is_empty());
		}

	}

	#[test]
	fn a_moved_side_taskbar_is_restored_using_its_current_edge() {

		let Rect = [0, 0, 1920, 1080];
		let Restored = work_restore(
			&[rec("A", [0, 0, 1872, 1080])],
			&[mon("A", Rect, Rect, true)],
			&[[0, 0, 48, 1080]],
			None,
		);
		assert_eq!(Restored.put, vec![[48, 0, 1920, 1080]]);
		assert_eq!(Restored.refreshed, 1);

	}

	#[test]
	fn a_band_still_held_by_explorer_is_told_apart_from_the_target_that_looks_like_one() {

		let Thin = [0, 0, 2560, 1440 - 40];
		assert_eq!(plan_edge(&[mon("A", A, Thin, true)], &[BAR], Some(78)).monitors[0].verdict, Verdict::Foreign);
		let P = plan_edge_held(&[mon("A", A, Thin, true)], &[BAR], Some(78), &[Thin]);
		assert_eq!(P.monitors[0].verdict, Verdict::Set);
		assert_eq!(P.monitors[0].user_work, [0, 0, 2560, 1392], "the user's own rectangle is still the monitor less the strip");
		assert_eq!(plan_edge_held(&[mon("A", A, Thin, true)], &[BAR], Some(78), &[[0, 0, 2560, 1300]]).monitors[0].verdict, Verdict::Foreign, "another rectangle is not this one");
		let P = plan_edge(&[mon("A", A, [0, 0, 2560, 1314], true)], &[BAR], Some(78));
		assert!(P.monitors[0].band_held);
		let P = plan_edge(&[mon("A", A, [0, 0, 2560, 1392], true)], &[BAR], Some(78));
		assert!(!P.monitors[0].band_held);
		let P = plan_edge(&[mon("A", A, [0, 0, 2560, 1362], true)], &[BAR], Some(78));
		assert!(!P.monitors[0].band_held && P.monitors[0].verdict == Verdict::AsWanted);
		let P = plan_edge(&[mon("B", A, [0, 0, 2560, 1314], false)], &[BAR], Some(78));
		assert!(!P.monitors[0].band_held);

	}

	fn rec(Id: &str, Rect: [i32; 4]) -> WorkAreaRec {
		WorkAreaRec { monitor: Id.into(), rect: Rect }
	}

	#[test]
	fn work_areas_that_still_fit_their_monitors_are_put_back_as_written() {

		let a = mon("A", A, [0, 0, 2560, 1362], true);
		let b = mon("B", [-1440, -200, 0, 2359], [-1440, -200, 0, 2359], false);
		let Bars = [BAR, [-1440, 2311, 0, 2359]];
		let R = work_restore(&[rec("A", [0, 0, 2560, 1392]), rec("B", [-1440, -200, 0, 2311])], &[a, b], &Bars, None);
		assert_eq!(R, WorkRestore { put: vec![[0, 0, 2560, 1392], [-1440, -200, 0, 2311]], refreshed: 0, dropped: 0 });

	}

	#[test]
	fn a_whole_monitor_that_was_written_down_for_an_auto_hiding_taskbar_stays_the_whole_monitor() {

		let a = mon("A", A, [0, 0, 2560, 1362], true);
		let R = work_restore(&[rec("A", A)], &[a], &[BAR], None);
		assert_eq!(R, WorkRestore { put: vec![A], refreshed: 0, dropped: 0 });

	}

	#[test]
	fn a_whole_monitor_written_down_is_cut_by_a_taskbar_that_keeps_its_strip() {

		let a = mon("A", A, A, true);
		let R = work_restore(&[rec("A", A)], &[a], &[BAR], Some(false));
		assert_eq!(R, WorkRestore { put: vec![[0, 0, 2560, 1392]], refreshed: 1, dropped: 0 });
		let a = mon("A", A, A, true);
		assert_eq!(work_restore(&[rec("A", A)], &[a], &[BAR], Some(true)).put, vec![A]);

	}

	#[test]
	fn a_monitor_that_changed_resolution_gets_a_work_area_worked_out_from_its_taskbar_not_the_old_rectangle() {

		let a = mon("A", [0, 0, 1920, 1080], [0, 0, 1920, 1080], true);
		let R = work_restore(&[rec("A", [0, 0, 2560, 1392])], &[a], &[[0, 1032, 1920, 1080]], None);
		assert_eq!(R, WorkRestore { put: vec![[0, 0, 1920, 1032]], refreshed: 1, dropped: 0 });
		let a = mon("A", A, A, true);
		let R = work_restore(&[rec("A", [0, 0, 1920, 1032])], &[a], &[BAR], None);
		assert_eq!(R, WorkRestore { put: vec![[0, 0, 2560, 1392]], refreshed: 1, dropped: 0 });
		let a = mon("A", A, A, true);
		let R = work_restore(&[rec("A", [0, 0, 2560, 1392])], &[a], &[[0, 1368, 2560, 1440]], None);
		assert_eq!(R.put, vec![[0, 0, 2560, 1368]]);

	}

	#[test]
	fn a_monitor_that_is_gone_gets_nothing_and_nothing_is_set_on_another_monitor_in_its_place() {

		let a = mon("A", A, [0, 0, 2560, 1362], true);
		let R = work_restore(&[rec("A", [0, 0, 2560, 1392]), rec("B", [-1440, -200, 0, 2311])], &[a], &[BAR], None);
		assert_eq!(R, WorkRestore { put: vec![[0, 0, 2560, 1392]], refreshed: 0, dropped: 1 });

	}

	#[test]
	fn without_a_taskbar_to_measure_a_rectangle_is_kept_only_when_it_can_belong_to_its_monitor() {

		let a = mon("A", A, A, true);
		assert_eq!(work_restore(&[rec("A", [0, 0, 2560, 1392])], std::slice::from_ref(&a), &[], None).put, vec![[0, 0, 2560, 1392]]);
		let R = work_restore(&[rec("A", [0, 0, 3840, 2100]), rec("A", [0, 10, 5, 10])], &[a], &[], None);
		assert_eq!((R.put.len(), R.dropped), (0, 2), "bigger than the monitor, and an empty one");

	}

	#[test]
	fn with_no_monitor_known_the_written_down_rectangles_are_put_back_as_they_are() {

		let R = work_restore(&[rec("A", [0, 0, 2560, 1392])], &[], &[BAR], None);
		assert_eq!(R, WorkRestore { put: vec![[0, 0, 2560, 1392]], refreshed: 0, dropped: 0 });

	}

	#[test]
	fn a_band_whose_thickness_changed_since_it_was_registered_is_still_the_dock_s_own() {

		let M = mon("A", A, [0, 0, 2560, 1300], true);
		let P = plan_edge(&[M], &[BAR], Some(78));
		assert_eq!(P.monitors[0].verdict, Verdict::Set);
		assert_eq!(P.monitors[0].user_work, [0, 0, 2560, 1392]);

	}

	#[test]
	fn the_four_combinations_of_reserve_and_monitor_in_one_table() {
		for (Primary, Band, Want) in [(true, Some(78), [0, 0, 2560, 1362]), (true, None, A), (false, Some(78), A), (false, None, A)] {
			let M = mon("X", A, [0, 0, 2560, 1392], Primary);
			let P = plan_edge(&[M], &[BAR], Band);
			assert_eq!(P.monitors[0].target, Want, "primary {Primary}, band {Band:?}");
			assert_eq!(P.changes().len(), 1);
		}
	}
}

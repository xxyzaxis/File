use super::geom::{Rect, virtual_screen};
use super::grid::{Cell, Grid, GridMetrics, IconSize, metrics};
use super::items::ItemId;
use super::layout::MonitorSpec;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawView {
	pub positions: Vec<RawPosition>,
	pub spacing: Option<(i32, i32)>,
	pub icon_px: Option<i32>,
}

impl From<Vec<RawPosition>> for RawView {
	fn from(Positions: Vec<RawPosition>) -> Self {
		RawView { positions: Positions, spacing: None, icon_px: None }
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawPosition {
	pub id: ItemId,
	pub x: i32,
	pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assumption {
	pub scale_percent: u32,
}

impl Default for Assumption {
	fn default() -> Self {
		Assumption { scale_percent: 100 }
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportFailure {
	NoExplorerDesktop,
	Com(String),
	TimedOut,
	NoItems,
	UnitsDoubtful { fit: usize, total: usize },
}

impl std::fmt::Display for ImportFailure {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			ImportFailure::NoExplorerDesktop => write!(F, "no Explorer desktop view to read"),
			ImportFailure::Com(S) => write!(F, "{S}"),
			ImportFailure::TimedOut => write!(F, "the shell thread did not answer"),
			ImportFailure::NoItems => write!(F, "the desktop view has no items"),
			ImportFailure::UnitsDoubtful { fit: Fit, total: Total } => write!(F, "{Fit} of {Total} positions fit the monitors; the units are not trusted"),
		}
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
	pub assignments: Vec<(ItemId, usize, Cell)>,
	pub fit: usize,
	pub total: usize,
}

fn locate(X: i32, Y: i32, Vs: Rect, Monitors: &[MonitorSpec], Grids: &[Grid], A: Assumption) -> Option<(usize, Cell)> {

	let Px = (X as i64 * A.scale_percent as i64 + 50).div_euclid(100) as i32 + Vs.left;
	let Py = (Y as i64 * A.scale_percent as i64 + 50).div_euclid(100) as i32 + Vs.top;
	Monitors.iter().enumerate().find_map(|(I, M)| {
		let G = &Grids[I];
		let Slack = (G.metrics.pitch_x / 2) as i32;
		let Hit = Rect::new(M.rect.left - Slack, M.rect.top - Slack, M.rect.right + Slack, M.rect.bottom + Slack);
		if !Hit.contains(Px, Py) {
			return None;
		}
		let Half = G.metrics.icon_px as i32 / 2;
		let (Lx, Ly) = (Px - M.rect.left - G.origin.0 + Half, Py - M.rect.top - G.origin.1 + Half);
		let (Pw, Ph) = (G.metrics.pitch_x as i32, G.metrics.pitch_y as i32);
		let (Cx, Cy) = (Lx.div_euclid(Pw), Ly.div_euclid(Ph));
		(Cx >= 0 && Cy >= 0 && G.contains(Cell::new(Cx as u32, Cy as u32))).then(|| (I, Cell::new(Cx as u32, Cy as u32)))
	})

}

fn grids(Monitors: &[MonitorSpec], MetricsAt: &dyn Fn(u32) -> GridMetrics) -> Vec<Grid> {
	Monitors.iter().map(|M| Grid::new(M.work, MetricsAt(M.scale_percent))).collect()
}

pub fn convert(Raw: &[RawPosition], Monitors: &[MonitorSpec], size: IconSize, A: Assumption) -> Result<Converted, ImportFailure> {
	convert_with(Raw, Monitors, &|Pct| metrics(size, Pct), A)
}

pub fn convert_with(Raw: &[RawPosition], Monitors: &[MonitorSpec], MetricsAt: &dyn Fn(u32) -> GridMetrics, A: Assumption) -> Result<Converted, ImportFailure> {

	if Raw.is_empty() {
		return Err(ImportFailure::NoItems);
	}
	let Vs = virtual_screen(&Monitors.iter().map(|M| M.rect).collect::<Vec<_>>());
	let Gs = grids(Monitors, MetricsAt);
	let Assignments: Vec<(ItemId, usize, Cell)> = Raw.iter().filter_map(|R| locate(R.x, R.y, Vs, Monitors, &Gs, A).map(|(M, C)| (R.id.clone(), M, C))).collect();
	let (Fit, Total) = (Assignments.len(), Raw.len());
	if Fit * 10 < Total * 9 {
		return Err(ImportFailure::UnitsDoubtful { fit: Fit, total: Total });
	}
	Ok(Converted { assignments: Assignments, fit: Fit, total: Total })

}

pub fn observed_pitch(Raw: &[RawPosition]) -> Option<(u32, u32)> {

	fn step(mut V: Vec<i32>) -> Option<u32> {

		V.sort_unstable();
		V.dedup();
		let mut Count: std::collections::BTreeMap<i32, usize> = std::collections::BTreeMap::new();
		for W in V.windows(2) {
			*Count.entry(W[1] - W[0]).or_default() += 1;
		}
		Count.into_iter().max_by_key(|&(D, N)| (N, -D)).map(|(D, _)| D as u32)

	}
	Some((step(Raw.iter().map(|R| R.x).collect())?, step(Raw.iter().map(|R| R.y).collect())?))

}

pub fn diagnose(Raw: &[RawPosition], Monitors: &[MonitorSpec], size: IconSize) -> Vec<(u32, usize)> {

	let Vs = virtual_screen(&Monitors.iter().map(|M| M.rect).collect::<Vec<_>>());
	let Gs = grids(Monitors, &|Pct| metrics(size, Pct));
	[100u32, 125, 150, 175, 200].into_iter().map(|P| (P, Raw.iter().filter(|R| locate(R.x, R.y, Vs, Monitors, &Gs, Assumption { scale_percent: P }).is_some()).count())).collect()

}

pub fn coordinate_range(Raw: &[RawPosition]) -> Option<((i32, i32), (i32, i32))> {

	let (First, Rest) = Raw.split_first()?;
	let mut R = ((First.x, First.x), (First.y, First.y));
	for P in Rest {
		R = ((R.0.0.min(P.x), R.0.1.max(P.x)), (R.1.0.min(P.y), R.1.1.max(P.y)));
	}
	Some(R)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_pitch_is_read_off_the_positions_themselves() {

		let At = |X: i32, Y: i32| RawPosition { id: ItemId::user(&format!("{X}-{Y}")), x: X, y: Y };
		let Pts: Vec<RawPosition> = [(13, 2), (13, 101), (13, 200), (13, 398), (88, 2), (88, 101), (163, 2)].into_iter().map(|(X, Y)| At(X, Y)).collect();
		assert_eq!(observed_pitch(&Pts), Some((75, 99)));
		assert_eq!(observed_pitch(&[At(13, 2), At(13, 101)]), None);
		assert_eq!(observed_pitch(&[]), None);

	}
	use crate::desktop::geom::Size;
	use crate::desktop::store::Store;

	fn land() -> MonitorSpec {
		MonitorSpec { device: "L".into(), size: Size::new(1920, 1080), scale_percent: 100, work: Rect::new(0, 0, 1920, 1080), primary: true, rect: Rect::new(0, 0, 1920, 1080) }
	}
	fn port() -> MonitorSpec {
		MonitorSpec { device: "P".into(), size: Size::new(1440, 2560), scale_percent: 100, work: Rect::new(0, 0, 1440, 2560), primary: false, rect: Rect::new(-1440, -560, 0, 2000) }
	}
	fn raw(Name: &str, X: i32, Y: i32) -> RawPosition {
		RawPosition { id: ItemId::user(Name), x: X, y: Y }
	}

	#[test]
	fn points_become_cells_on_the_right_monitor_with_a_negative_origin() {

		let M = [land(), port()];
		let Pts = [raw("a", 1440 + 75, 560 + 150), raw("b", 0, 0), raw("c", 78, 3 + 75), raw("d", 1440, 560)];
		let C = convert(&Pts, &M, IconSize::Medium, Assumption::default()).unwrap();
		assert_eq!((C.fit, C.total), (4, 4));
		let At = |N: &str| C.assignments.iter().find(|(Id, _, _)| *Id == ItemId::user(N)).map(|(_, M, C)| (*M, C.col, C.row));
		assert_eq!(At("a"), Some((0, 1, 2)), "landscape monitor, cell (1,2)");
		assert_eq!(At("b"), Some((1, 0, 0)), "portrait monitor's corner");
		assert_eq!(At("c"), Some((1, 1, 1)), "a few pixels off the corner of cell (1,1) still lands in it");
		assert_eq!(At("d"), Some((0, 0, 0)));

	}

	#[test]
	fn a_scale_assumption_is_applied_to_the_raw_numbers() {

		let M = [land()];
		let Pts = [raw("a", 50, 100)];
		let C = convert(&Pts, &M, IconSize::Medium, Assumption { scale_percent: 150 }).unwrap();
		assert_eq!((C.assignments[0].2.col, C.assignments[0].2.row), (1, 2));
		let C = convert(&Pts, &M, IconSize::Medium, Assumption::default()).unwrap();
		assert_eq!((C.assignments[0].2.col, C.assignments[0].2.row), (0, 1), "100 %: the icon at (50,100) has its centre at (74,124), inside cell (0,1)");

	}

	#[test]
	fn positions_that_do_not_fit_are_refused_not_guessed() {

		let M = [land()];
		let Far: Vec<_> = (0..10).map(|I| raw(&format!("f{I}"), 50_000 + I, 50_000)).collect();
		assert_eq!(convert(&Far, &M, IconSize::Medium, Assumption::default()), Err(ImportFailure::UnitsDoubtful { fit: 0, total: 10 }));
		let mut Mixed: Vec<_> = (0..8).map(|I| raw(&format!("g{I}"), 75 * I, 0)).collect();
		Mixed.extend([raw("x", 90_000, 0), raw("y", 0, 90_000)]);
		assert_eq!(convert(&Mixed, &M, IconSize::Medium, Assumption::default()), Err(ImportFailure::UnitsDoubtful { fit: 8, total: 10 }));
		Mixed.pop();
		Mixed.push(raw("z", 75 * 8, 0));
		let C = convert(&Mixed, &M, IconSize::Medium, Assumption::default()).unwrap();
		assert_eq!((C.fit, C.total), (9, 10));
		assert_eq!(convert(&[], &M, IconSize::Medium, Assumption::default()), Err(ImportFailure::NoItems));

	}

	#[test]
	fn the_diagnosis_shows_which_scale_fits() {

		let M = [land()];
		let Pts: Vec<_> = (0..14).map(|I| raw(&format!("p{I}"), 1100 + 75 * (I % 2), 500 + 75 * (I / 2))).collect();
		let D = diagnose(&Pts, &M, IconSize::Medium);
		assert_eq!(D.iter().map(|(P, _)| *P).collect::<Vec<_>>(), [100, 125, 150, 175, 200]);
		let Fit = |P: u32| D.iter().find(|(Q, _)| *Q == P).unwrap().1;
		assert_eq!(Fit(100), 14, "all inside at face value");
		assert!(Fit(200) < Fit(100), "doubling the numbers pushes many off the monitor: {D:?}");
		assert_eq!(coordinate_range(&Pts), Some(((1100, 1175), (500, 950))));
		assert_eq!(coordinate_range(&[]), None);

	}

	#[test]
	fn imported_cells_go_into_the_store_and_new_items_find_the_free_cells() {

		let M = [land()];
		let Pts = [raw("a", 0, 0), raw("b", 0, 75), raw("c", 150, 0)];
		let C = convert(&Pts, &M, IconSize::Medium, Assumption::default()).unwrap();
		let mut S = Store::default();
		assert!(S.import_positions(&M, &C.assignments, false));
		let Items = [ItemId::user("a"), ItemId::user("b"), ItemId::user("c"), ItemId::user("n")];
		let R = S.resolve(&M, crate::desktop::layout::Listing::complete(&Items), 0);
		assert_eq!(R.placed[&ItemId::user("c")].cell, Cell::new(2, 0));
		assert_eq!(R.placed[&ItemId::user("n")].cell, Cell::new(0, 2), "the first free cell after the imported ones");

	}
}

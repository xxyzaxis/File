use std::collections::HashSet;

use super::grid::{Cell, Grid};
use super::items::ItemId;
use super::layout::{MonitorSpec, Placement, Resolved};
use super::store::Store;

pub fn place_near(store: &mut Store, Monitors: &[MonitorSpec], resolved: &mut Resolved, Ids: &[ItemId], Monitor: usize, At: (i32, i32)) -> Vec<(ItemId, Placement)> {

	let Some(M) = Monitors.get(Monitor) else { return Vec::new() };
	if store.auto_arrange || Ids.is_empty() {
		return Vec::new();
	}
	let grid = Grid::new(M.work, store.metrics_at(M.scale_percent));
	if grid.is_empty() {
		return Vec::new();
	}
	let (W, H) = (grid.metrics.pitch_x as i32, grid.metrics.pitch_y as i32);
	let Old: Vec<(ItemId, Placement)> = Ids.iter().filter_map(|I| resolved.placed.remove(I).map(|P| (I.clone(), P))).collect();
	let mut Out: Vec<(ItemId, Placement)> = Vec::with_capacity(Ids.len());
	let mut Prev: Option<Cell> = None;
	for Id in Ids {
		let Placed = match Prev {
			None => store.drop_item(Monitors, resolved, Id, Monitor, At.0 - W / 2, At.1 - H / 2),
			Some(P) => {
				let Taken: HashSet<Cell> = resolved.placed.values().filter(|X| X.monitor == Monitor).map(|X| X.cell).collect();
				grid.next_free_after(P, &Taken).and_then(|Next| {
					let R = grid.cell_rect(Next);
					store.drop_item(Monitors, resolved, Id, Monitor, R.left, R.top)
				})
			}
		};
		match Placed {
			Some(P) => {
				Prev = Some(P.cell);
				Out.push((Id.clone(), P));
			}
			None => {
				if let Some((_, P)) = Old.iter().find(|(K, _)| K == Id) {
					resolved.placed.insert(Id.clone(), *P);
				}
			}
		}
	}
	Out

}

pub fn monitor_under(Monitors: &[MonitorSpec], From: usize, P: (i32, i32)) -> Option<(usize, (i32, i32))> {

	let Src = Monitors.get(From)?;
	let (Vx, Vy) = (Src.rect.left + P.0, Src.rect.top + P.1);
	let To = Monitors.iter().position(|M| M.rect.contains(Vx, Vy))?;
	(To != From).then(|| (To, (Vx - Monitors[To].rect.left, Vy - Monitors[To].rect.top)))

}

pub fn move_across(store: &mut Store, Monitors: &[MonitorSpec], resolved: &mut Resolved, Items: &[(ItemId, (i32, i32))], From: usize, Delta: (i32, i32), To: usize) -> Vec<(ItemId, Placement)> {

	let (Some(Src), Some(Dst)) = (Monitors.get(From), Monitors.get(To)) else { return Vec::new() };
	if store.auto_arrange || From == To {
		return Vec::new();
	}
	let Old: Vec<(ItemId, Placement)> = Items.iter().filter_map(|(I, _)| resolved.placed.remove(I).map(|P| (I.clone(), P))).collect();
	let mut Out = Vec::new();
	for (Id, Corner) in Items {
		let (X, Y) = (Src.rect.left + Corner.0 + Delta.0 - Dst.rect.left, Src.rect.top + Corner.1 + Delta.1 - Dst.rect.top);
		match store.drop_item(Monitors, resolved, Id, To, X, Y) {
			Some(P) => Out.push((Id.clone(), P)),
			None => {
				if let Some((_, P)) = Old.iter().find(|(K, _)| K == Id) {
					resolved.placed.insert(Id.clone(), *P);
				}
			}
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::desktop::geom::{Rect, Size};

	fn screen() -> MonitorSpec {
		MonitorSpec { device: "A".into(), size: Size::new(300, 225), scale_percent: 100, work: Rect::new(0, 0, 300, 225), primary: true, rect: Rect::from_size(0, 0, 300, 225) }
	}
	fn ids(Names: &[&str]) -> Vec<ItemId> {
		Names.iter().map(|N| ItemId::user(N)).collect()
	}
	fn at(R: &Resolved, N: &str) -> (u32, u32, i32, i32) {

		let P = R.placed[&ItemId::user(N)];
		(P.cell.col, P.cell.row, P.dx, P.dy)

	}

	fn desktop() -> (Store, Vec<MonitorSpec>, Resolved) {

		let mut S = Store::default();
		let M = vec![screen()];
		S.resolve(&M, &ids(&["a", "b", "c"]), 0);
		let R = S.resolve(&M, &ids(&["a", "b", "c", "new"]), 1);
		assert_eq!(at(&R, "new"), (1, 0, 0, 0), "the first free cell, where a file made by another program stays");
		(S, M, R)

	}

	#[test]
	fn a_new_item_goes_to_the_cell_under_the_pointer() {

		let (mut S, M, mut R) = desktop();
		let Moved = place_near(&mut S, &M, &mut R, &ids(&["new"]), 0, (262, 187));
		assert_eq!(at(&R, "new"), (3, 2, 0, 0));
		assert_eq!(Moved.len(), 1);
		assert_eq!(at(&R, "a"), (0, 0, 0, 0));
		let Again = S.resolve(&M, &ids(&["a", "b", "c", "new"]), 2);
		assert_eq!(at(&Again, "new"), (3, 2, 0, 0));

	}

	#[test]
	fn a_taken_cell_sends_it_to_the_nearest_free_one() {

		let (mut S, M, mut R) = desktop();
		place_near(&mut S, &M, &mut R, &ids(&["new"]), 0, (37, 112));
		assert_eq!(at(&R, "new"), (1, 1, 0, 0), "the free cell beside b, not on top of it and not across the screen");
		assert_eq!(at(&R, "b"), (0, 1, 0, 0));

	}

	#[test]
	fn with_align_off_it_stands_exactly_where_the_pointer_put_it() {

		let (mut S, M, _) = desktop();
		S.set_align_to_grid(false);
		let mut R = S.resolve(&M, &ids(&["a", "b", "c", "new"]), 3);
		place_near(&mut S, &M, &mut R, &ids(&["new"]), 0, (200, 100));
		assert_eq!(at(&R, "new"), (2, 0, 13, 63));

	}

	#[test]
	fn auto_arrange_decides_and_nothing_is_moved() {

		let (mut S, M, _) = desktop();
		S.set_auto_arrange(true);
		let mut R = S.resolve(&M, &ids(&["a", "b", "c", "new"]), 4);
		let Before = R.clone();
		let Stored = S.clone();
		assert!(place_near(&mut S, &M, &mut R, &ids(&["new"]), 0, (262, 187)).is_empty());
		assert_eq!(R, Before);
		assert_eq!(S, Stored, "the store is not touched either");

	}

	#[test]
	fn several_arrivals_follow_each_other_down_the_column_and_then_across() {

		let mut S = Store::default();
		let M = vec![screen()];
		S.resolve(&M, &ids(&["old"]), 0);
		let mut R = S.resolve(&M, &ids(&["old", "n1", "n2", "n3", "n4"]), 1);
		let Moved = place_near(&mut S, &M, &mut R, &ids(&["n1", "n2", "n3", "n4"]), 0, (112, 112));
		assert_eq!(Moved.len(), 4);
		assert_eq!(at(&R, "n1"), (1, 1, 0, 0));
		assert_eq!(at(&R, "n2"), (1, 2, 0, 0));
		assert_eq!(at(&R, "n3"), (2, 0, 0, 0));
		assert_eq!(at(&R, "n4"), (2, 1, 0, 0));
		assert_eq!(at(&R, "old"), (0, 0, 0, 0));
		let Cells: HashSet<(u32, u32)> = ["old", "n1", "n2", "n3", "n4"].iter().map(|N| (at(&R, N).0, at(&R, N).1)).collect();
		assert_eq!(Cells.len(), 5, "no two on one cell");

	}

	#[test]
	fn nothing_to_move_or_no_such_monitor_changes_nothing() {

		let (mut S, M, mut R) = desktop();
		let Before = R.clone();
		assert!(place_near(&mut S, &M, &mut R, &[], 0, (10, 10)).is_empty());
		assert!(place_near(&mut S, &M, &mut R, &ids(&["new"]), 5, (10, 10)).is_empty());
		assert_eq!(R, Before);

	}

	fn two() -> Vec<MonitorSpec> {

		let A = screen();
		let b = MonitorSpec { device: "B".into(), size: Size::new(225, 150), scale_percent: 100, work: Rect::new(0, 0, 225, 150), primary: false, rect: Rect::from_size(300, 0, 225, 150) };
		vec![A, b]

	}

	#[test]
	fn a_point_past_the_edge_of_one_monitor_is_found_on_the_next_in_its_own_pixels() {

		let M = two();
		assert_eq!(monitor_under(&M, 0, (310, 20)), Some((1, (10, 20))));
		assert_eq!(monitor_under(&M, 0, (100, 100)), None, "still on the same monitor");
		assert_eq!(monitor_under(&M, 0, (310, 200)), None, "below B: on no monitor");
		assert_eq!(monitor_under(&M, 0, (-5, 10)), None, "left of the virtual screen");
		assert_eq!(monitor_under(&M, 1, (-20, 30)), Some((0, (280, 30))), "and back again");
		assert_eq!(monitor_under(&M, 5, (0, 0)), None);

	}

	#[test]
	fn icons_of_any_kind_move_to_the_other_monitor_by_their_own_corner() {

		let M = two();
		let mut S = Store::default();
		let Ids = vec![ItemId::user("doc"), ItemId::public("shared.lnk"), ItemId::virtual_item(crate::desktop::virtuals::VirtualKind::ThisPc)];
		let mut R = S.resolve(&M, &Ids, 0);
		assert!(Ids.iter().all(|I| R.placed[I].monitor == 0));
		let Corners: Vec<(ItemId, (i32, i32))> = Ids.iter().map(|I| (I.clone(), (R.placed[I].cell.col as i32 * 75, R.placed[I].cell.row as i32 * 75))).collect();
		let Moved = move_across(&mut S, &M, &mut R, &Corners, 0, (330, 10), 1);
		assert_eq!(Moved.len(), 3);
		for I in &Ids {
			assert_eq!(R.placed[I].monitor, 1, "{I:?} is on the second monitor");
		}
		let Cells: HashSet<Cell> = Ids.iter().map(|I| R.placed[I].cell).collect();
		assert_eq!(Cells.len(), 3);
		let Again = S.resolve(&M, &Ids, 1);
		assert!(Ids.iter().all(|I| Again.placed[I].monitor == 1));

	}

	#[test]
	fn nothing_crosses_with_auto_arrange_on_or_to_the_same_or_a_missing_monitor() {

		let M = two();
		let mut S = Store::default();
		let ids = ids(&["a"]);
		let mut R = S.resolve(&M, &ids, 0);
		let Before = R.clone();
		assert!(move_across(&mut S, &M, &mut R, &[(ids[0].clone(), (0, 0))], 0, (330, 0), 0).is_empty());
		assert!(move_across(&mut S, &M, &mut R, &[(ids[0].clone(), (0, 0))], 0, (330, 0), 9).is_empty());
		S.set_auto_arrange(true);
		let mut Ra = S.resolve(&M, &ids, 1);
		let BeforeAuto = Ra.clone();
		assert!(move_across(&mut S, &M, &mut Ra, &[(ids[0].clone(), (0, 0))], 0, (330, 0), 1).is_empty());
		assert_eq!(Ra, BeforeAuto);
		assert_eq!(R, Before);

	}

	#[test]
	fn a_pointer_outside_the_work_area_lands_on_the_nearest_edge_cell() {

		let (mut S, M, mut R) = desktop();
		place_near(&mut S, &M, &mut R, &ids(&["new"]), 0, (9000, 9000));
		assert_eq!(at(&R, "new"), (3, 2, 0, 0));

	}
}

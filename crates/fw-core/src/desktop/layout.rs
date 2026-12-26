use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::geom::{Rect, Size};
use super::grid::{Cell, Grid, GridMetrics, IconSize, Room, metrics_spaced};
use super::items::ItemId;
use super::store::{MonitorLayout, Removed, Slot, Store};

pub const REMOVED_GRACE_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy)]
pub struct Listing<'a> {
	pub shown: &'a [ItemId],
	pub kept: &'a [ItemId],
	pub complete: bool,
}

impl<'a> Listing<'a> {
	pub fn complete(Shown: &'a [ItemId]) -> Self {
		Listing { shown: Shown, kept: &[], complete: true }
	}
	pub fn incomplete(Shown: &'a [ItemId]) -> Self {
		Listing { shown: Shown, kept: &[], complete: false }
	}
	pub fn with_kept(mut self, Kept: &'a [ItemId]) -> Self {

		self.kept = Kept;
		self

	}
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnedListing {
	pub shown: Vec<ItemId>,
	pub kept: Vec<ItemId>,
	pub complete: bool,
}

impl OwnedListing {
	pub fn as_listing(&self) -> Listing<'_> {
		Listing { shown: &self.shown, kept: &self.kept, complete: self.complete }
	}
}

impl<'a> From<&'a OwnedListing> for Listing<'a> {
	fn from(L: &'a OwnedListing) -> Self {
		L.as_listing()
	}
}

#[cfg(test)]
impl<'a> From<&'a Vec<ItemId>> for Listing<'a> {
	fn from(V: &'a Vec<ItemId>) -> Self {
		Listing::complete(V)
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorSpec {
	pub device: String,
	pub size: Size,
	pub scale_percent: u32,
	pub work: Rect,
	pub primary: bool,
	pub rect: Rect,
}

impl MonitorSpec {
	pub fn layout_key(&self) -> String {
		layout_key(self.size.w, self.size.h, self.scale_percent)
	}
}

pub fn layout_key(W: u32, H: u32, ScalePercent: u32) -> String {
	format!("{W}x{H}@{ScalePercent}")
}

pub fn parse_layout_key(K: &str) -> Option<(u32, u32, u32)> {

	let (Res, Pct) = K.split_once('@')?;
	let (W, H) = Res.split_once('x')?;
	Some((W.parse().ok()?, H.parse().ok()?, Pct.parse().ok()?))

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
	pub monitor: usize,
	pub cell: Cell,
	pub dx: i32,
	pub dy: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolved {
	pub placed: BTreeMap<ItemId, Placement>,
	pub unplaced: Vec<ItemId>,
	pub fresh: Vec<ItemId>,
	pub inherited: Vec<usize>,
}

fn monitor_order(Monitors: &[MonitorSpec]) -> Vec<usize> {

	let mut O: Vec<usize> = (0..Monitors.len()).collect();
	O.sort_by_key(|&I| (!Monitors[I].primary, Monitors[I].rect.left, Monitors[I].rect.top, I));
	O

}

struct Board<'a> {
	grids: Vec<Grid>,
	order: Vec<usize>,
	taken: Vec<HashSet<Cell>>,
	exact: Vec<HashSet<(Cell, i32, i32)>>,
	align: bool,
	placed: &'a mut BTreeMap<ItemId, Placement>,
}

impl Board<'_> {
	fn free_for_claim(&self, M: usize, C: Cell, Dx: i32, Dy: i32) -> bool {
		if self.align { !self.taken[M].contains(&C) } else { !self.exact[M].contains(&(C, Dx, Dy)) }
	}
	fn put(&mut self, Id: &ItemId, M: usize, C: Cell, Dx: i32, Dy: i32) {

		let (Dx, Dy) = if self.align { (0, 0) } else { (Dx, Dy) };
		self.taken[M].insert(C);
		self.exact[M].insert((C, Dx, Dy));
		self.placed.insert(Id.clone(), Placement { monitor: M, cell: C, dx: Dx, dy: Dy });

	}
	fn put_first_free(&mut self, Id: &ItemId, Prefer: Option<usize>) -> bool {

		let mut Tries: Vec<usize> = Prefer.into_iter().collect();
		Tries.extend(self.order.iter().copied().filter(|M| Some(*M) != Prefer));
		for M in Tries {
			if let Some(C) = self.grids[M].first_free(&self.taken[M]) {
				self.put(Id, M, C, 0, 0);
				return true;
			}
		}
		false

	}
}

struct Claim {
	id: ItemId,
	monitor: usize,
	slot: Slot,
}

struct Displaced {
	id: ItemId,
	at: u64,
	monitor: Option<usize>,
	wanted: Option<Cell>,
}

fn recent(NowMs: i64, GoneMs: i64) -> bool {
	NowMs.saturating_sub(GoneMs) <= REMOVED_GRACE_MS
}

impl Store {
	fn source_layout(&self, M: &MonitorSpec) -> Option<(MonitorLayout, bool)> {

		let ByKey = self.layouts.get(&M.device)?;
		let Key = M.layout_key();
		if let Some(L) = ByKey.get(&Key) {
			return Some((L.clone(), false));
		}
		let Area = M.size.w as i64 * M.size.h as i64;
		ByKey
			.iter()
			.filter_map(|(K, L)| parse_layout_key(K).map(|(W, H, P)| ((W as i64 * H as i64 - Area).abs(), (P as i64 - M.scale_percent as i64).abs(), K, L)))
			.min_by(|A, b| (A.0, A.1, A.2).cmp(&(b.0, b.1, b.2)))
			.map(|(_, _, _, L)| (L.clone(), true))

	}

	pub fn resolve<'a>(&mut self, Monitors: &[MonitorSpec], Listing: impl Into<Listing<'a>>, NowMs: i64) -> Resolved {

		let Listing: Listing<'a> = Listing.into();
		let Items = Listing.shown;
		let mut Out = Resolved::default();
		if Monitors.is_empty() {
			Out.unplaced = Items.to_vec();
			return Out;
		}
		let Grids: Vec<Grid> = Monitors.iter().map(|M| Grid::new(M.work, self.metrics_at(M.scale_percent))).collect();
		let Order = monitor_order(Monitors);
		let N = Monitors.len();
		let Align = self.align_to_grid;
		let mut Placed = BTreeMap::new();
		let mut Board = Board { grids: Grids, order: Order.clone(), taken: vec![HashSet::new(); N], exact: vec![HashSet::new(); N], align: Align, placed: &mut Placed };

		if self.auto_arrange {
			for Id in Items {
				if !Board.put_first_free(Id, None) {
					Out.unplaced.push(Id.clone());
				}
			}
			drop(Board);
			Out.placed = Placed;
			return Out;
		}

		let Shown: HashSet<&str> = Items.iter().map(|I| I.as_str()).collect();
		let Kept: HashSet<&str> = Shown.iter().copied().chain(Listing.kept.iter().map(|I| I.as_str())).collect();

		let Sources: Vec<Option<(MonitorLayout, bool)>> = Monitors.iter().map(|M| self.source_layout(M)).collect();
		for (I, S) in Sources.iter().enumerate() {
			if matches!(S, Some((_, true))) {
				Out.inherited.push(I);
			}
		}

		let mut Best: HashMap<&str, Claim> = HashMap::new();
		for &Mi in &Order {
			let Some((Layout, _)) = &Sources[Mi] else { continue };
			for (Key, Slot) in &Layout.items {
				let Some(&Id) = Shown.get(Key.as_str()) else { continue };
				if Best.get(Id).is_none_or(|C| Slot.at > C.slot.at) {
					Best.insert(Id, Claim { id: ItemId::from_stored(Id), monitor: Mi, slot: *Slot });
				}
			}
		}
		let Winner: HashMap<String, usize> = Best.iter().map(|(K, C)| ((*K).to_string(), C.monitor)).collect();

		let mut ByMonitor: Vec<Vec<Claim>> = (0..N).map(|_| Vec::new()).collect();
		for (_, C) in Best {
			ByMonitor[C.monitor].push(C);
		}
		let mut Displaced: Vec<Displaced> = Vec::new();
		for &Mi in &Order {
			let Claims = &mut ByMonitor[Mi];
			Claims.sort_by(|A, b| (A.slot.at, A.id.as_str()).cmp(&(b.slot.at, b.id.as_str())));
			for C in Claims.drain(..) {
				let cell = Cell::new(C.slot.col, C.slot.row);
				if !Board.grids[Mi].contains(cell) {
					Displaced.push(Displaced { id: C.id, at: C.slot.at, monitor: Some(Mi), wanted: None });
				} else if Board.free_for_claim(Mi, cell, C.slot.dx, C.slot.dy) {
					Board.put(&C.id, Mi, cell, C.slot.dx, C.slot.dy);
				} else {
					Displaced.push(Displaced { id: C.id, at: C.slot.at, monitor: Some(Mi), wanted: Some(cell) });
				}
			}
		}

		let Claimed: HashSet<&str> = Winner.keys().map(|K| K.as_str()).collect();
		let mut Newcomers: Vec<&ItemId> = Items.iter().filter(|I| !Claimed.contains(I.as_str())).collect();
		let mut NewReal: BTreeSet<ItemId> = BTreeSet::new();
		let mut Restored: Vec<(&ItemId, usize, Removed)> = Vec::new();
		for &Id in &Newcomers {
			let mut BestR: Option<(usize, Removed)> = None;
			for &Mi in &Order {
				let Some((Layout, _)) = &Sources[Mi] else { continue };
				if let Some(R) = Layout.removed.get(Id.as_str())
					&& recent(NowMs, R.gone_ms)
					&& BestR.is_none_or(|(_, b)| R.at > b.at)
				{
					BestR = Some((Mi, *R));
				}
			}
			if let Some((Mi, R)) = BestR {
				Restored.push((Id, Mi, R));
			}
		}
		Restored.sort_by(|A, b| (A.2.at, A.0).cmp(&(b.2.at, b.0)));
		let mut RestoredIds: HashSet<ItemId> = HashSet::new();
		for (Id, Mi, R) in Restored {
			let cell = Cell::new(R.col, R.row);
			if Board.grids[Mi].contains(cell) && Board.free_for_claim(Mi, cell, R.dx, R.dy) {
				Board.put(Id, Mi, cell, R.dx, R.dy);
				RestoredIds.insert(Id.clone());
				NewReal.insert(Id.clone());
			}
		}
		Newcomers.retain(|I| !RestoredIds.contains(*I));

		let Connected: HashSet<&str> = Monitors.iter().map(|M| M.device.as_str()).collect();
		let Away: HashSet<&str> = self
			.layouts
			.iter()
			.filter(|(Device, _)| !Connected.contains(Device.as_str()))
			.flat_map(|(_, ByKey)| ByKey.values())
			.flat_map(|L| L.items.keys().map(|K| K.as_str()))
			.collect();
		let mut FreshIds: Vec<&ItemId> = Vec::new();
		for Id in Newcomers {
			if Away.contains(Id.as_str()) {
				Displaced.push(Displaced { id: Id.clone(), at: 0, monitor: None, wanted: None });
			} else {
				FreshIds.push(Id);
			}
		}

		Displaced.sort_by(|A, b| (A.at, A.id.as_str()).cmp(&(b.at, b.id.as_str())));
		let mut ProvisionalOut: Vec<BTreeMap<String, Slot>> = (0..N).map(|_| BTreeMap::new()).collect();
		for D in Displaced {
			let mut Done = false;
			let mut Tries: Vec<usize> = D.monitor.into_iter().collect();
			Tries.extend(Order.iter().copied().filter(|M| Some(*M) != D.monitor));
			for Lm in Tries {
				let Some((Layout, false)) = &Sources[Lm] else { continue };
				let Some(S) = Layout.provisional.get(D.id.as_str()) else { continue };
				let cell = Cell::new(S.col, S.row);
				if Board.grids[Lm].contains(cell) && Board.free_for_claim(Lm, cell, S.dx, S.dy) {
					Board.put(&D.id, Lm, cell, S.dx, S.dy);
					Done = true;
					break;
				}
			}
			if !Done {
				Done = match (D.wanted, D.monitor) {
					(Some(cell), Some(Mi)) => match Board.grids[Mi].next_free_after(cell, &Board.taken[Mi]) {
						Some(Free) => {
							Board.put(&D.id, Mi, Free, 0, 0);
							true
						}
						None => Board.put_first_free(&D.id, Some(Mi)),
					},
					_ => Board.put_first_free(&D.id, D.monitor),
				};
				if Done {
					Out.fresh.push(D.id.clone());
				}
			}
			let At = Board.placed.get(&D.id).copied().filter(|_| Done);
			match At {
				Some(P) => {
					ProvisionalOut[P.monitor].insert(D.id.as_str().to_string(), Slot { col: P.cell.col, row: P.cell.row, dx: P.dx, dy: P.dy, at: 0 });
				}
				None => Out.unplaced.push(D.id),
			}
		}

		for Id in FreshIds {
			if Board.put_first_free(Id, None) {
				Out.fresh.push(Id.clone());
				NewReal.insert(Id.clone());
			} else {
				Out.unplaced.push(Id.clone());
			}
		}
		for Id in &RestoredIds {
			Out.fresh.push(Id.clone());
		}
		drop(Board);
		Out.placed = Placed;

		let mut Changed = false;
		for (Mi, M) in Monitors.iter().enumerate() {
			let Key = M.layout_key();
			let Old = self.layouts.get(&M.device).and_then(|K| K.get(&Key)).cloned();
			let (SrcLayout, Inherited) = Sources[Mi].clone().unwrap_or_default();
			let mut Layout = MonitorLayout::default();
			for (K, S) in &SrcLayout.items {
				if Shown.contains(K.as_str()) {
					if Winner.get(K) == Some(&Mi) {
						Layout.items.insert(K.clone(), *S);
					}
				} else if !Listing.complete || Kept.contains(K.as_str()) {
					Layout.items.insert(K.clone(), *S);
				} else if !Inherited {
					Layout.removed.insert(K.clone(), Removed { col: S.col, row: S.row, dx: S.dx, dy: S.dy, at: S.at, gone_ms: NowMs });
				}
			}
			for Id in &NewReal {
				if let Some(P) = Out.placed.get(Id).filter(|P| P.monitor == Mi) {
					let At = self.tick();
					Layout.items.insert(Id.as_str().to_string(), Slot { col: P.cell.col, row: P.cell.row, dx: P.dx, dy: P.dy, at: At });
				}
			}
			for (K, R) in &SrcLayout.removed {
				if recent(NowMs, R.gone_ms) && !Kept.contains(K.as_str()) && !Layout.removed.contains_key(K) {
					Layout.removed.insert(K.clone(), Removed { gone_ms: R.gone_ms.min(NowMs), ..*R });
				}
			}
			Layout.provisional = std::mem::take(&mut ProvisionalOut[Mi]);
			if Old.is_none() && Layout == MonitorLayout::default() {
				continue;
			}
			if Old.as_ref() != Some(&Layout) {
				Changed = true;
				self.layouts.entry(M.device.clone()).or_default().insert(Key, Layout);
			}
		}
		if Changed {
			self.mark();
		}
		Out

	}

	pub fn drop_item(&mut self, Monitors: &[MonitorSpec], Resolved: &mut Resolved, Id: &ItemId, To: usize, X: i32, Y: i32) -> Option<Placement> {

		let M = Monitors.get(To)?;
		let grid = Grid::new(M.work, self.metrics_at(M.scale_percent));
		let (cell, Dx, Dy) = grid.snap(X, Y, self.align_to_grid)?;
		let Taken: HashSet<Cell> = Resolved.placed.iter().filter(|(K, P)| *K != Id && P.monitor == To).map(|(_, P)| P.cell).collect();
		let (cell, Dx, Dy) = if self.align_to_grid && Taken.contains(&cell) { (grid.nearest_free(cell, &Taken)?, 0, 0) } else { (cell, Dx, Dy) };
		let Placement = Placement { monitor: To, cell, dx: Dx, dy: Dy };
		let At = self.tick();
		for (Mi, Other) in Monitors.iter().enumerate() {
			if Mi != To
				&& let Some(L) = self.layouts.get_mut(&Other.device).and_then(|K| K.get_mut(&Other.layout_key()))
			{
				L.items.remove(Id.as_str());
			}
		}
		for L in self.layouts.values_mut().flat_map(|ByKey| ByKey.values_mut()) {
			L.provisional.remove(Id.as_str());
		}
		let Layout = self.layouts.entry(M.device.clone()).or_default().entry(M.layout_key()).or_default();
		Layout.items.insert(Id.as_str().to_string(), Slot { col: cell.col, row: cell.row, dx: Dx, dy: Dy, at: At });
		Layout.removed.remove(Id.as_str());
		Resolved.placed.insert(Id.clone(), Placement);
		Some(Placement)

	}

	pub fn rename(&mut self, From: &ItemId, To: &ItemId) {

		if From == To {
			return;
		}
		let (F, T) = (From.as_str(), To.as_str());
		for ByKey in self.layouts.values_mut() {
			for L in ByKey.values_mut() {
				if let Some(S) = L.items.remove(F) {
					L.items.insert(T.to_string(), S);
					self.dirty = true;
				}
				if let Some(S) = L.provisional.remove(F) {
					L.provisional.insert(T.to_string(), S);
					self.dirty = true;
				}
				if let Some(R) = L.removed.remove(F) {
					L.removed.insert(T.to_string(), R);
					self.dirty = true;
				}
			}
		}

	}

	pub fn remove(&mut self, Id: &ItemId, NowMs: i64) {

		let K = Id.as_str();
		for ByKey in self.layouts.values_mut() {
			for L in ByKey.values_mut() {
				if L.provisional.remove(K).is_some() {
					self.dirty = true;
				}
				if let Some(S) = L.items.remove(K) {
					L.removed.insert(K.to_string(), Removed { col: S.col, row: S.row, dx: S.dx, dy: S.dy, at: S.at, gone_ms: NowMs });
					self.dirty = true;
				}
			}
		}

	}

	pub fn set_icon_size(&mut self, size: IconSize) {

		let Old = self.icon_size_step();
		if Old == size && self.icon_size == size.px() {
			return;
		}
		let Spacing = self.room.of(self.spacing);
		self.keep_free_places(&|Pct| metrics_spaced(Old, Pct, Spacing), &|Pct| metrics_spaced(size, Pct, Spacing));
		self.icon_size = size.px();
		self.mark();

	}

	pub fn set_room(&mut self, Room: Room) {

		if self.room == Room {
			return;
		}
		let (size, Before, After) = (self.icon_size_step(), self.room.of(self.spacing), Room.of(self.spacing));
		self.keep_free_places(&|Pct| metrics_spaced(size, Pct, Before), &|Pct| metrics_spaced(size, Pct, After));
		self.room = Room;
		self.mark();

	}

	fn keep_free_places(&mut self, Old: &dyn Fn(u32) -> GridMetrics, New: &dyn Fn(u32) -> GridMetrics) {

		if self.align_to_grid {
			return;
		}
		for ByKey in self.layouts.values_mut() {
			for (Key, L) in ByKey.iter_mut() {
				let Pct = parse_layout_key(Key).map_or(100, |(_, _, P)| P);
				let (A, b) = (Old(Pct), New(Pct));
				let Remap = |C: u32, O: u32, N: u32| ((C as u64 * O as u64 + O as u64 / 2) / N.max(1) as u64) as u32;
				let Off = |D: i32, O: u32, N: u32| (D as i64 * N as i64 / O.max(1) as i64) as i32;
				for S in L.items.values_mut().chain(L.provisional.values_mut()) {
					*S = Slot { col: Remap(S.col, A.pitch_x, b.pitch_x), row: Remap(S.row, A.pitch_y, b.pitch_y), dx: Off(S.dx, A.pitch_x, b.pitch_x), dy: Off(S.dy, A.pitch_y, b.pitch_y), at: S.at };
				}
				for R in L.removed.values_mut() {
					R.col = Remap(R.col, A.pitch_x, b.pitch_x);
					R.row = Remap(R.row, A.pitch_y, b.pitch_y);
				}
			}
		}

	}

	pub fn freeze(&mut self, Monitors: &[MonitorSpec], Resolved: &Resolved) {

		let Items: Vec<(ItemId, Placement)> = Resolved.placed.iter().map(|(K, V)| (K.clone(), *V)).collect();
		for (Id, P) in Items {
			let Some(M) = Monitors.get(P.monitor) else { continue };
			let At = self.tick();
			let L = self.layouts.entry(M.device.clone()).or_default().entry(M.layout_key()).or_default();
			L.items.insert(Id.as_str().to_string(), Slot { col: P.cell.col, row: P.cell.row, dx: P.dx, dy: P.dy, at: At });
			L.provisional.remove(Id.as_str());
		}
		self.auto_arrange = false;
		self.mark();

	}

	pub fn import_positions(&mut self, Monitors: &[MonitorSpec], Assignments: &[(ItemId, usize, Cell)], Force: bool) -> bool {

		if self.imported_from_explorer && !Force {
			return false;
		}
		for (Id, Mi, cell) in Assignments {
			let Some(M) = Monitors.get(*Mi) else { continue };
			let At = self.tick();
			let L = self.layouts.entry(M.device.clone()).or_default().entry(M.layout_key()).or_default();
			L.items.insert(Id.as_str().to_string(), Slot { col: cell.col, row: cell.row, dx: 0, dy: 0, at: At });
			L.provisional.remove(Id.as_str());
		}
		self.imported_from_explorer = true;
		self.mark();
		true

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::desktop::grid::IconSize;

	fn mon(Device: &str, W: u32, H: u32, Pct: u32, Primary: bool, Left: i32) -> MonitorSpec {
		MonitorSpec {
			device: Device.into(),
			size: Size::new(W, H),
			scale_percent: Pct,
			work: Rect::new(0, 0, W as i32, H as i32),
			primary: Primary,
			rect: Rect::from_size(Left, 0, W, H),
		}
	}
	fn tiny() -> MonitorSpec {
		mon("A", 225, 150, 100, true, 0)
	}
	fn ids(Names: &[&str]) -> Vec<ItemId> {
		Names.iter().map(|N| ItemId::user(N)).collect()
	}
	fn ids_of(V: &[ItemId]) -> Vec<ItemId> {
		V.to_vec()
	}
	fn cell(R: &Resolved, Name: &str) -> (usize, u32, u32) {

		let P = R.placed[&ItemId::user(Name)];
		(P.monitor, P.cell.col, P.cell.row)

	}

	#[test]
	fn layout_keys() {

		assert_eq!(layout_key(2560, 1440, 125), "2560x1440@125");
		assert_eq!(parse_layout_key("2560x1440@125"), Some((2560, 1440, 125)));
		assert_eq!(parse_layout_key("2560x1440"), None);
		assert_eq!(parse_layout_key("axb@c"), None);

	}

	#[test]
	fn a_new_item_takes_the_first_free_cell_down_the_first_column() {

		let mut S = Store::default();
		let M = [tiny()];
		let R = S.resolve(&M, &ids(&["a", "b", "c", "d"]), 0);
		assert_eq!(cell(&R, "a"), (0, 0, 0));
		assert_eq!(cell(&R, "b"), (0, 0, 1));
		assert_eq!(cell(&R, "c"), (0, 1, 0));
		assert_eq!(cell(&R, "d"), (0, 1, 1));
		assert_eq!(R.fresh.len(), 4);
		assert!(S.is_dirty());
		let R2 = S.resolve(&M, &ids(&["a", "b", "c", "d", "e"]), 1);
		assert_eq!(cell(&R2, "e"), (0, 2, 0));
		for N in ["a", "b", "c", "d"] {
			assert_eq!(cell(&R2, N), cell(&R, N));
		}
		assert_eq!(R2.fresh, ids(&["e"]));

	}

	#[test]
	fn positions_survive_a_restart_through_the_file_format() {

		let mut S = Store::default();
		let M = [tiny()];
		let First = S.resolve(&M, &ids(&["a", "b", "c"]), 0);
		let Json = serde_json::to_string(&S).unwrap();
		let mut Back: Store = serde_json::from_str(&Json).unwrap();
		let Again = Back.resolve(&M, &ids(&["c", "b", "a"]), 5);
		assert_eq!(Again.placed, First.placed);
		assert!(Again.fresh.is_empty());

	}

	#[test]
	fn a_dropped_icon_moves_and_frees_its_old_cell() {

		let mut S = Store::default();
		let M = [tiny()];
		let mut R = S.resolve(&M, &ids(&["a", "b"]), 0);
		let P = S.drop_item(&M, &mut R, &ItemId::user("a"), 0, 150, 75).unwrap();
		assert_eq!((P.cell.col, P.cell.row), (2, 1));
		let R2 = S.resolve(&M, &ids(&["a", "b", "z"]), 1);
		assert_eq!(cell(&R2, "a"), (0, 2, 1));
		assert_eq!(cell(&R2, "z"), (0, 0, 0));
		let mut R3 = R2.clone();
		let P = S.drop_item(&M, &mut R3, &ItemId::user("z"), 0, 0, 75).unwrap();
		assert_ne!((P.cell.col, P.cell.row), (0, 1));
		assert_eq!((P.cell.col, P.cell.row), (0, 0), "its own cell is free again, and it is as near as it gets");

	}

	#[test]
	fn two_items_claiming_one_cell_the_later_one_moves() {

		let mut S = Store::default();
		let M = [tiny()];
		let mut L = MonitorLayout::default();
		L.items.insert("u:old".into(), Slot { col: 1, row: 0, dx: 0, dy: 0, at: 1 });
		L.items.insert("u:new".into(), Slot { col: 1, row: 0, dx: 0, dy: 0, at: 2 });
		S.layouts.entry("A".into()).or_default().insert("225x150@100".into(), L);
		let R = S.resolve(&M, &ids(&["new", "old"]), 0);
		assert_eq!(cell(&R, "old"), (0, 1, 0), "the earlier placement keeps the cell");
		assert_eq!(cell(&R, "new"), (0, 1, 1), "the later one goes to the next free cell after it");
		assert_eq!(R.fresh, ids(&["new"]));
		let R2 = S.resolve(&M, &ids(&["new", "old"]), 1);
		assert_eq!(R2.placed, R.placed);
		assert!(R2.fresh.is_empty());

	}

	#[test]
	fn a_collision_at_the_end_wraps_to_the_start() {

		let mut S = Store::default();
		let M = [tiny()];
		let mut L = MonitorLayout::default();
		L.items.insert("u:p".into(), Slot { col: 2, row: 1, dx: 0, dy: 0, at: 1 });
		L.items.insert("u:q".into(), Slot { col: 2, row: 1, dx: 0, dy: 0, at: 2 });
		S.layouts.entry("A".into()).or_default().insert("225x150@100".into(), L);
		let R = S.resolve(&M, &ids(&["p", "q"]), 0);
		assert_eq!(cell(&R, "q"), (0, 0, 0));

	}

	#[test]
	fn with_align_off_the_same_cell_is_fine_at_different_offsets() {

		let mut S = Store { align_to_grid: false, ..Store::default() };
		let M = [tiny()];
		let mut L = MonitorLayout::default();
		L.items.insert("u:p".into(), Slot { col: 1, row: 0, dx: 5, dy: 5, at: 1 });
		L.items.insert("u:q".into(), Slot { col: 1, row: 0, dx: 30, dy: 5, at: 2 });
		L.items.insert("u:r".into(), Slot { col: 1, row: 0, dx: 30, dy: 5, at: 3 });
		S.layouts.entry("A".into()).or_default().insert("225x150@100".into(), L);
		let R = S.resolve(&M, &ids(&["p", "q", "r"]), 0);
		assert_eq!((R.placed[&ItemId::user("p")].dx, R.placed[&ItemId::user("q")].dx), (5, 30));
		assert_eq!(cell(&R, "q"), (0, 1, 0));
		assert_ne!(cell(&R, "r"), (0, 1, 0), "the same cell AND offset is a collision");

	}

	#[test]
	fn delete_frees_the_cell_and_a_restore_returns_to_it() {

		let mut S = Store::default();
		let M = [tiny()];
		S.resolve(&M, &ids(&["a", "b", "c"]), 0);
		S.remove(&ItemId::user("b"), 1000);
		let R = S.resolve(&M, &ids(&["a", "c", "d"]), 1000);
		assert_eq!(cell(&R, "d"), (0, 0, 1));
		let R2 = S.resolve(&M, &ids(&["a", "b", "c", "d"]), 2000);
		assert_eq!(cell(&R2, "b"), (0, 1, 1));
		let mut S = Store::default();
		S.resolve(&M, &ids(&["a", "b", "c"]), 0);
		S.remove(&ItemId::user("b"), 1000);
		let R = S.resolve(&M, &ids(&["a", "c"]), 1000);
		assert!(!R.placed.contains_key(&ItemId::user("b")));
		let R2 = S.resolve(&M, &ids(&["a", "b", "c"]), 5000);
		assert_eq!(cell(&R2, "b"), (0, 0, 1), "back where it was");
		let mut S = Store::default();
		S.resolve(&M, &ids(&["a", "b", "c", "d"]), 0);
		S.remove(&ItemId::user("a"), 1000);
		S.remove(&ItemId::user("d"), 1000);
		S.resolve(&M, &ids(&["b", "c"]), 1000);
		let Within = S.clone().resolve(&M, &ids(&["b", "c", "d"]), 2000);
		assert_eq!(cell(&Within, "d"), (0, 1, 1));
		let After = S.resolve(&M, &ids(&["b", "c", "d"]), 1000 + REMOVED_GRACE_MS + 1);
		assert_eq!(cell(&After, "d"), (0, 0, 0), "forgotten: the first free cell");

	}

	#[test]
	fn items_that_vanish_without_an_event_are_forgotten_into_the_memory() {

		let mut S = Store::default();
		let M = [tiny()];
		S.resolve(&M, &ids(&["a", "b"]), 0);
		S.resolve(&M, &ids(&["a"]), 10);
		let L = &S.layouts["A"]["225x150@100"];
		assert!(L.items.contains_key("u:a") && !L.items.contains_key("u:b"));
		assert_eq!(L.removed["u:b"].gone_ms, 10);
		S.resolve(&M, &ids(&["a"]), 10 + REMOVED_GRACE_MS + 1);
		assert!(S.layouts["A"]["225x150@100"].removed.is_empty());

	}

	#[test]
	fn a_rename_keeps_the_cell() {

		let mut S = Store::default();
		let M = [tiny()];
		S.resolve(&M, &ids(&["a", "b", "c"]), 0);
		S.rename(&ItemId::user("b"), &ItemId::user("b renamed"));
		let R = S.resolve(&M, &ids(&["a", "b renamed", "c"]), 1);
		assert_eq!(cell(&R, "b renamed"), (0, 0, 1));
		assert!(R.fresh.is_empty());
		let R2 = S.resolve(&M, &ids_of(&[ItemId::user("a"), ItemId::public("b renamed"), ItemId::user("c")]), 2);
		assert_eq!(R2.placed[&ItemId::public("b renamed")].cell, Cell::new(0, 1), "first free cell: the old one was just freed");

	}

	#[test]
	fn a_rename_also_moves_the_memory_of_removed_items() {

		let mut S = Store::default();
		let M = [tiny()];
		S.resolve(&M, &ids(&["a", "b"]), 0);
		S.remove(&ItemId::user("b"), 5);
		S.rename(&ItemId::user("b"), &ItemId::user("bb"));
		let R = S.resolve(&M, &ids(&["a", "bb"]), 6);
		assert_eq!(cell(&R, "bb"), (0, 0, 1));

	}

	#[test]
	fn a_resolution_change_keeps_what_fits_places_the_rest_and_keeps_the_old_layout() {

		let mut S = Store::default();
		let Big = [mon("A", 1920, 1080, 100, true, 0)];
		let mut L = MonitorLayout::default();
		L.items.insert("u:fits".into(), Slot { col: 3, row: 2, dx: 0, dy: 0, at: 1 });
		L.items.insert("u:far-right".into(), Slot { col: 24, row: 0, dx: 0, dy: 0, at: 2 });
		L.items.insert("u:far-down".into(), Slot { col: 0, row: 13, dx: 0, dy: 0, at: 3 });
		S.layouts.entry("A".into()).or_default().insert("1920x1080@100".into(), L.clone());
		let Names = ids(&["fits", "far-right", "far-down", "fresh"]);
		let R = S.resolve(&Big, &Names, 0);
		assert!(R.inherited.is_empty());
		assert_eq!(cell(&R, "far-right"), (0, 24, 0));
		let Small = [mon("A", 1280, 720, 100, true, 0)];
		let R2 = S.resolve(&Small, &Names, 1);
		assert_eq!(R2.inherited, vec![0]);
		assert_eq!(cell(&R2, "fits"), (0, 3, 2), "kept");
		assert!(R2.fresh.contains(&ItemId::user("far-right")) && R2.fresh.contains(&ItemId::user("far-down")));
		for N in ["far-right", "far-down"] {
			let P = R2.placed[&ItemId::user(N)];
			assert!(P.cell.col < 17 && P.cell.row < 9, "{N} is placed inside the new grid");
		}
		assert_eq!(S.layouts["A"]["1920x1080@100"].items.get("u:far-right").map(|x| (x.col, x.row)), Some((24, 0)));
		let R3 = S.resolve(&Big, &Names, 2);
		assert_eq!(cell(&R3, "far-right"), (0, 24, 0));
		assert_eq!(cell(&R3, "far-down"), (0, 0, 13));
		assert_eq!(cell(&R3, "fits"), (0, 3, 2));
		assert!(R3.inherited.is_empty());

	}

	#[test]
	fn the_nearest_resolution_is_the_starting_point() {

		let mut S = Store::default();
		for (Key, Col) in [("1280x720@100", 1), ("3840x2160@100", 2), ("1920x1080@125", 3)] {
			let mut L = MonitorLayout::default();
			L.items.insert("u:x".into(), Slot { col: Col, row: 0, dx: 0, dy: 0, at: 1 });
			S.layouts.entry("A".into()).or_default().insert(Key.into(), L);
		}
		let R = S.resolve(&[mon("A", 1600, 900, 100, true, 0)], &ids(&["x"]), 0);
		assert_eq!(cell(&R, "x"), (0, 1, 0));
		let R = S.resolve(&[mon("A", 1920, 1080, 100, true, 0)], &ids(&["x"]), 0);
		assert_eq!(cell(&R, "x"), (0, 3, 0));
		let R = S.resolve(&[mon("B", 1920, 1080, 100, true, 0)], &ids(&["x"]), 0);
		assert!(R.inherited.is_empty());
		assert_eq!(cell(&R, "x"), (0, 0, 0));

	}

	#[test]
	fn a_scale_change_is_a_resolution_change() {

		let mut S = Store::default();
		let At100 = [mon("A", 1920, 1080, 100, true, 0)];
		let At125 = [mon("A", 1920, 1080, 125, true, 0)];
		let mut L = MonitorLayout::default();
		L.items.insert("u:edge".into(), Slot { col: 22, row: 0, dx: 0, dy: 0, at: 1 });
		S.layouts.entry("A".into()).or_default().insert("1920x1080@100".into(), L);
		let R = S.resolve(&At125, &ids(&["edge"]), 0);
		assert_eq!(R.inherited, vec![0]);
		assert_eq!(cell(&R, "edge"), (0, 0, 0), "column 22 does not exist at 125 %");
		assert!(S.layouts["A"].contains_key("1920x1080@125") && S.layouts["A"].contains_key("1920x1080@100"));
		assert_eq!(S.resolve(&At100, &ids(&["edge"]), 1).placed[&ItemId::user("edge")].cell, Cell::new(22, 0));

	}

	#[test]
	fn two_monitors_primary_first_then_spill_to_the_next() {

		let mut S = Store::default();
		let M = [mon("LEFT", 225, 150, 100, false, -225), tiny()];
		let R = S.resolve(&M, &ids(&["a", "b", "c", "d", "e", "f", "g"]), 0);
		for (I, N) in ["a", "b", "c", "d", "e", "f"].iter().enumerate() {
			assert_eq!(R.placed[&ItemId::user(N)].monitor, 1, "{N}");
			assert_eq!(R.placed[&ItemId::user(N)].cell, Cell::new((I / 2) as u32, (I % 2) as u32));
		}
		assert_eq!(cell(&R, "g"), (0, 0, 0));

	}

	#[test]
	fn an_unplugged_monitors_layout_is_remembered_and_its_icons_return_when_it_is_back() {

		let mut S = Store::default();
		let A = tiny();
		let b = mon("B", 225, 150, 100, false, 225);
		let mut L = MonitorLayout::default();
		L.items.insert("u:x".into(), Slot { col: 2, row: 1, dx: 0, dy: 0, at: 1 });
		S.layouts.entry("B".into()).or_default().insert("225x150@100".into(), L);
		let R = S.resolve(&[A.clone(), b.clone()], &ids(&["x", "y"]), 0);
		assert_eq!(cell(&R, "x"), (1, 2, 1));
		let BBefore = S.layouts["B"]["225x150@100"].clone();
		let R = S.resolve(std::slice::from_ref(&A), &ids(&["x", "y"]), 1);
		assert_eq!(cell(&R, "x").0, 0);
		assert_eq!(S.layouts["B"]["225x150@100"], BBefore);
		assert!(!S.layouts["A"]["225x150@100"].items.contains_key("u:x"), "what was made up for the screen is not a claim");
		assert!(S.layouts["A"]["225x150@100"].provisional.contains_key("u:x"));
		let Again = S.resolve(std::slice::from_ref(&A), &ids(&["x", "y"]), 2);
		assert_eq!(Again.placed, R.placed);
		assert!(Again.fresh.is_empty());
		let R = S.resolve(&[A.clone(), b.clone()], &ids(&["x", "y"]), 3);
		assert_eq!(cell(&R, "x"), (1, 2, 1));
		assert_eq!(S.layouts["B"]["225x150@100"].items, BBefore.items);
		assert!(S.layouts["A"]["225x150@100"].provisional.is_empty());

	}

	#[test]
	fn a_placement_the_user_makes_while_a_monitor_is_away_beats_its_old_claim() {

		let mut S = Store::default();
		let A = tiny();
		let b = mon("B", 225, 150, 100, false, 225);
		let mut L = MonitorLayout::default();
		L.items.insert("u:x".into(), Slot { col: 2, row: 1, dx: 0, dy: 0, at: 1 });
		S.layouts.entry("B".into()).or_default().insert("225x150@100".into(), L);
		let mut R = S.resolve(std::slice::from_ref(&A), &ids(&["x"]), 0);
		S.drop_item(std::slice::from_ref(&A), &mut R, &ItemId::user("x"), 0, 150, 75).unwrap();
		assert!(S.layouts["A"]["225x150@100"].provisional.is_empty());
		let R = S.resolve(&[A, b], &ids(&["x"]), 1);
		assert_eq!(cell(&R, "x"), (0, 2, 1), "the later claim, the user's, wins over the one on the returning monitor");
		assert!(!S.layouts["B"]["225x150@100"].items.contains_key("u:x"));

	}

	#[test]
	fn items_that_are_not_drawn_keep_their_cells_for_good() {

		let mut S = Store::default();
		let M = [tiny()];
		let All = ids(&["a", "b", "c", "d"]);
		let Before = S.resolve(&M, &All, 0);
		let Day = REMOVED_GRACE_MS;
		let none: Vec<ItemId> = Vec::new();
		let R = S.resolve(&M, Listing::complete(&none).with_kept(&All), 1000);
		assert!(R.placed.is_empty());
		let R = S.resolve(&M, Listing::complete(&none).with_kept(&All), 1000 + 3 * Day);
		assert!(R.placed.is_empty());
		let L = &S.layouts["A"]["225x150@100"];
		assert_eq!(L.items.len(), 4, "every cell is still in the layout");
		assert!(L.removed.is_empty(), "nothing was forgotten");
		let R = S.resolve(&M, &All, 1000 + 4 * Day);
		assert_eq!(R.placed, Before.placed);
		assert!(R.fresh.is_empty());
		let Drawn = ids(&["a", "b", "d"]);
		let Hidden = ids(&["c"]);
		S.resolve(&M, Listing::complete(&Drawn).with_kept(&Hidden), 1000 + 5 * Day);
		S.resolve(&M, Listing::complete(&Drawn).with_kept(&Hidden), 1000 + 9 * Day);
		let R = S.resolve(&M, &All, 1000 + 10 * Day);
		assert_eq!(R.placed, Before.placed);

	}

	#[test]
	fn an_incomplete_listing_forgets_nothing() {

		let mut S = Store::default();
		let M = [tiny()];
		let All = ids(&["a", "b", "c"]);
		let Before = S.resolve(&M, &All, 0);
		let none: Vec<ItemId> = Vec::new();
		for K in 1..=3 {
			let R = S.resolve(&M, Listing::incomplete(&none), K * REMOVED_GRACE_MS);
			assert!(R.placed.is_empty() && R.unplaced.is_empty());
		}
		let L = &S.layouts["A"]["225x150@100"];
		assert_eq!((L.items.len(), L.removed.len()), (3, 0));
		let R = S.resolve(&M, &All, 4 * REMOVED_GRACE_MS);
		assert_eq!(R.placed, Before.placed);
		assert!(R.fresh.is_empty());
		let Part = ids(&["a", "z"]);
		let R = S.resolve(&M, Listing::incomplete(&Part), 5 * REMOVED_GRACE_MS);
		assert_eq!(cell(&R, "a"), (0, 0, 0));
		assert_eq!(S.layouts["A"]["225x150@100"].items.len(), 4, "a b c and the new z");
		assert!(S.layouts["A"]["225x150@100"].items.contains_key("u:b"));

	}

	#[test]
	fn a_work_area_that_shrinks_does_not_rewrite_what_it_covers() {

		let mut S = Store::default();
		let Full = mon("A", 1920, 1080, 100, true, 0);
		let mut Docked = Full.clone();
		Docked.work = Rect::new(0, 0, 1920, 980);
		let mut L = MonitorLayout::default();
		for (N, Col, Row, At) in [("i0", 0, 0, 1), ("i1", 5, 5, 2), ("i2", 0, 13, 3)] {
			L.items.insert(format!("u:{N}"), Slot { col: Col, row: Row, dx: 0, dy: 0, at: At });
		}
		S.layouts.entry("A".into()).or_default().insert("1920x1080@100".into(), L.clone());
		let Names = ids(&["i0", "i1", "i2"]);
		assert_eq!(cell(&S.resolve(std::slice::from_ref(&Full), &Names, 0), "i2"), (0, 0, 13));

		let R = S.resolve(std::slice::from_ref(&Docked), &Names, 1);
		let P = R.placed[&ItemId::user("i2")];
		assert!(P.cell.row < 13, "shown inside the smaller grid");
		assert_eq!(R.fresh, ids(&["i2"]));
		assert_eq!(S.layouts["A"]["1920x1080@100"].items, L.items, "the claims are exactly as they were");
		let R2 = S.resolve(std::slice::from_ref(&Docked), &Names, 2);
		assert_eq!(R2.placed, R.placed);
		assert!(R2.fresh.is_empty());
		let R3 = S.resolve(std::slice::from_ref(&Full), &Names, 3);
		assert_eq!(cell(&R3, "i2"), (0, 0, 13));
		assert!(S.layouts["A"]["1920x1080@100"].provisional.is_empty());
		assert_eq!(S.layouts["A"]["1920x1080@100"].items, L.items);

	}

	#[test]
	fn items_that_do_not_fit_keep_their_cells() {

		let mut S = Store::default();
		let Full = tiny();
		let mut Narrow = Full.clone();
		Narrow.work = Rect::new(0, 0, 75, 150);
		let mut Empty = Full.clone();
		Empty.work = Rect::new(0, 0, 0, 0);
		let Names = ids(&["a", "b", "c", "d", "e", "f"]);
		let Before = S.resolve(std::slice::from_ref(&Full), &Names, 0);
		let Stored = S.layouts["A"]["225x150@100"].items.clone();
		assert_eq!(Stored.len(), 6);

		let R = S.resolve(std::slice::from_ref(&Narrow), &Names, 1);
		assert_eq!((R.placed.len(), R.unplaced.len()), (2, 4));
		assert_eq!(S.layouts["A"]["225x150@100"].items, Stored, "the four that do not fit are still in the layout, at their cells");

		let R = S.resolve(std::slice::from_ref(&Empty), &Names, 2);
		assert_eq!((R.placed.len(), R.unplaced.len()), (0, 6));
		assert_eq!(S.layouts["A"]["225x150@100"].items, Stored, "an empty grid wipes nothing");

		let R = S.resolve(std::slice::from_ref(&Full), &Names, 3);
		assert_eq!(R.placed, Before.placed, "everything is back where it was");
		assert!(R.fresh.is_empty());

	}

	#[test]
	fn a_displaced_icon_that_the_user_drags_gets_a_real_cell() {

		let mut S = Store::default();
		let Full = mon("A", 1920, 1080, 100, true, 0);
		let mut Docked = Full.clone();
		Docked.work = Rect::new(0, 0, 1920, 980);
		let mut L = MonitorLayout::default();
		L.items.insert("u:i".into(), Slot { col: 0, row: 13, dx: 0, dy: 0, at: 1 });
		S.layouts.entry("A".into()).or_default().insert("1920x1080@100".into(), L);
		let Names = ids(&["i"]);
		let mut R = S.resolve(std::slice::from_ref(&Docked), &Names, 0);
		S.drop_item(std::slice::from_ref(&Docked), &mut R, &ItemId::user("i"), 0, 300, 300).unwrap();
		let L = &S.layouts["A"]["1920x1080@100"];
		assert!(L.provisional.is_empty());
		assert_eq!((L.items["u:i"].col, L.items["u:i"].row), (4, 4));
		assert_eq!(cell(&S.resolve(std::slice::from_ref(&Full), &Names, 1), "i"), (0, 4, 4));

	}

	#[test]
	fn a_collision_is_shown_apart_but_the_claims_stay_and_the_loser_returns_when_the_cell_frees() {

		let mut S = Store::default();
		let M = [tiny()];
		let mut L = MonitorLayout::default();
		L.items.insert("u:old".into(), Slot { col: 1, row: 0, dx: 0, dy: 0, at: 1 });
		L.items.insert("u:new".into(), Slot { col: 1, row: 0, dx: 0, dy: 0, at: 2 });
		S.layouts.entry("A".into()).or_default().insert("225x150@100".into(), L);
		let R = S.resolve(&M, &ids(&["new", "old"]), 0);
		assert_eq!(cell(&R, "new"), (0, 1, 1));
		assert!(S.layouts["A"]["225x150@100"].items.contains_key("u:new") && S.layouts["A"]["225x150@100"].provisional.contains_key("u:new"));
		S.remove(&ItemId::user("old"), 5);
		let R = S.resolve(&M, &ids(&["new"]), 6);
		assert_eq!(cell(&R, "new"), (0, 1, 0));
		assert!(S.layouts["A"]["225x150@100"].provisional.is_empty());

	}

	#[test]
	fn rename_delete_and_icon_size_follow_the_provisional_places_too() {

		let mut S = Store::default();
		let mut L = MonitorLayout::default();
		L.provisional.insert("u:old".into(), Slot { col: 1, row: 1, dx: 0, dy: 0, at: 0 });
		S.layouts.entry("A".into()).or_default().insert("225x150@100".into(), L);
		S.rename(&ItemId::user("old"), &ItemId::user("new"));
		assert!(S.layouts["A"]["225x150@100"].provisional.contains_key("u:new"));
		S.set_icon_size(IconSize::Small);
		let P = S.layouts["A"]["225x150@100"].provisional["u:new"];
		assert_eq!((P.col, P.row), (1, 1));
		S.remove(&ItemId::user("new"), 5);
		assert!(S.layouts["A"]["225x150@100"].provisional.is_empty());

	}

	#[test]
	fn a_memory_dated_in_the_future_expires_like_any_other() {

		let mut S = Store::default();
		let M = [tiny()];
		S.resolve(&M, &ids(&["a", "b"]), 0);
		let mut L = S.layouts["A"]["225x150@100"].clone();
		L.removed.insert("u:ghost".into(), Removed { col: 2, row: 1, dx: 0, dy: 0, at: 1, gone_ms: i64::MAX });
		S.layouts.get_mut("A").unwrap().insert("225x150@100".into(), L);
		let Now = 1_000_000;
		S.resolve(&M, &ids(&["a", "b"]), Now);
		assert_eq!(S.layouts["A"]["225x150@100"].removed["u:ghost"].gone_ms, Now, "counted from now");
		S.resolve(&M, &ids(&["a", "b"]), Now + REMOVED_GRACE_MS + 1);
		assert!(S.layouts["A"]["225x150@100"].removed.is_empty());
		let mut L = S.layouts["A"]["225x150@100"].clone();
		L.removed.insert("u:old".into(), Removed { col: 0, row: 0, dx: 0, dy: 0, at: 1, gone_ms: i64::MIN });
		S.layouts.get_mut("A").unwrap().insert("225x150@100".into(), L);
		S.resolve(&M, &ids(&["a", "b", "old"]), i64::MAX);

	}

	#[test]
	fn the_counter_saturates_instead_of_wrapping() {

		let mut S = Store { clock: u64::MAX - 1, ..Store::default() };
		let M = [tiny()];
		let R = S.resolve(&M, &ids(&["a", "b", "c"]), 0);
		assert_eq!(R.placed.len(), 3);
		assert_eq!(S.clock, u64::MAX);
		assert_eq!(S.tick(), u64::MAX);

	}

	#[test]
	fn the_import_is_one_time_unless_forced() {

		let mut S = Store::default();
		let M = [tiny()];
		assert!(S.import_positions(&M, &[(ItemId::user("a"), 0, Cell::new(2, 1))], false));
		let mut R = S.resolve(&M, &ids(&["a"]), 0);
		S.drop_item(&M, &mut R, &ItemId::user("a"), 0, 0, 0).unwrap();
		let Mine = S.clone();
		assert!(!S.import_positions(&M, &[(ItemId::user("a"), 0, Cell::new(2, 1))], false));
		assert_eq!(S, Mine);
		assert_eq!(cell(&S.resolve(&M, &ids(&["a"]), 1), "a"), (0, 0, 0));
		assert!(S.import_positions(&M, &[(ItemId::user("a"), 0, Cell::new(2, 1))], true));
		assert_eq!(cell(&S.resolve(&M, &ids(&["a"]), 2), "a"), (0, 2, 1));

	}

	#[test]
	fn auto_arrange_lays_out_in_the_given_order_and_leaves_the_store_alone() {

		let mut S = Store::default();
		let M = [tiny()];
		S.resolve(&M, &ids(&["a", "b", "c"]), 0);
		let Before = S.layouts.clone();
		S.set_auto_arrange(true);
		let R = S.resolve(&M, &ids(&["c", "a", "b"]), 1);
		assert_eq!((cell(&R, "c"), cell(&R, "a"), cell(&R, "b")), ((0, 0, 0), (0, 0, 1), (0, 1, 0)));
		assert_eq!(S.layouts, Before, "stored positions are not touched");
		S.freeze(&M, &R);
		assert!(!S.auto_arrange);
		let R2 = S.resolve(&M, &ids(&["c", "a", "b"]), 2);
		assert_eq!(R2.placed, R.placed);

	}

	#[test]
	fn more_items_than_cells_leave_the_rest_unplaced() {

		let mut S = Store::default();
		let R = S.resolve(&[tiny()], &ids(&["1", "2", "3", "4", "5", "6", "7", "8"]), 0);
		assert_eq!(R.placed.len(), 6);
		assert_eq!(R.unplaced, ids(&["7", "8"]));
		assert!(S.resolve(&[], &ids(&["1"]), 0).unplaced.len() == 1, "no monitor, no cells");

	}

	#[test]
	fn the_icon_size_keeps_the_cells_of_icons_aligned_to_the_grid() {

		let mut S = Store::default();
		assert!(S.align_to_grid);
		let M = [mon("A", 1920, 1080, 100, true, 0)];
		let mut L = MonitorLayout::default();
		for (I, Name) in ["u:a", "u:b", "u:c"].into_iter().enumerate() {
			L.items.insert(Name.into(), Slot { col: I as u32, row: 0, dx: 0, dy: 0, at: I as u64 + 1 });
		}
		L.items.insert("u:low".into(), Slot { col: 0, row: 13, dx: 0, dy: 0, at: 9 });
		S.layouts.entry("A".into()).or_default().insert("1920x1080@100".into(), L);
		let All = ids(&["a", "b", "c", "low"]);
		let Before = S.resolve(&M, &All, 0);
		assert_eq!(cell(&Before, "low"), (0, 0, 13));

		S.set_icon_size(IconSize::Small);
		let R = S.resolve(&M, &All, 0);
		assert_eq!([cell(&R, "a"), cell(&R, "b"), cell(&R, "c")], [(0, 0, 0), (0, 1, 0), (0, 2, 0)], "side by side, no gaps");

		S.set_icon_size(IconSize::Large);
		let R = S.resolve(&M, &All, 0);
		assert_eq!([cell(&R, "a"), cell(&R, "b"), cell(&R, "c")], [(0, 0, 0), (0, 1, 0), (0, 2, 0)], "no two in one cell");
		assert_ne!(cell(&R, "low"), (0, 0, 13), "the larger grid has no row 13: shown elsewhere meanwhile");

		S.set_icon_size(IconSize::Medium);
		let R = S.resolve(&M, &All, 0);
		assert_eq!(R.placed, Before.placed, "back at the old size everything is where it was");

	}

	#[test]
	fn the_icon_size_remaps_cells_to_where_their_centres_are() {

		let mut S = Store { align_to_grid: false, ..Store::default() };
		let M = [mon("A", 1920, 1080, 100, true, 0)];
		let mut L = MonitorLayout::default();
		L.items.insert("u:p".into(), Slot { col: 0, row: 0, dx: 0, dy: 0, at: 1 });
		L.items.insert("u:q".into(), Slot { col: 10, row: 4, dx: 0, dy: 0, at: 2 });
		S.layouts.entry("A".into()).or_default().insert("1920x1080@100".into(), L);
		S.set_icon_size(IconSize::Large);
		assert_eq!(S.icon_size, 96);
		let L = &S.layouts["A"]["1920x1080@100"];
		assert_eq!((L.items["u:p"].col, L.items["u:p"].row), (0, 0));
		assert_eq!((L.items["u:q"].col, L.items["u:q"].row), (6, 2));
		let R = S.resolve(&M, &ids(&["p", "q"]), 0);
		assert_eq!(cell(&R, "q"), (0, 6, 2));
		let Before = S.clone();
		S.set_icon_size(IconSize::Large);
		assert_eq!(S, Before, "same size: nothing changes");

	}

	#[test]
	fn more_room_keeps_the_cells_or_with_free_places_where_the_icons_stand() {

		let M = [mon("A", 1920, 1080, 100, true, 0)];
		let Start = |Align| {
			let mut S = Store { align_to_grid: Align, spacing: Some(crate::desktop::grid::Spacing::WINDOWS_11), ..Store::default() };
			let mut L = MonitorLayout::default();
			L.items.insert("u:a".into(), Slot { col: 0, row: 0, dx: 0, dy: 0, at: 1 });
			L.items.insert("u:b".into(), Slot { col: 8, row: 6, dx: 0, dy: 0, at: 2 });
			L.items.insert("u:last".into(), Slot { col: 24, row: 0, dx: 0, dy: 0, at: 3 });
			S.layouts.entry("A".into()).or_default().insert("1920x1080@100".into(), L);
			S
		};
		let All = ids(&["a", "b", "last"]);

		let mut S = Start(true);
		let Before = S.resolve(&M, &All, 0);
		S.set_room(Room::Wide);
		assert!(S.is_dirty());
		let R = S.resolve(&M, &All, 0);
		assert_eq!([cell(&R, "a"), cell(&R, "b")], [(0, 0, 0), (0, 8, 6)], "aligned: the same cells, further apart");
		assert_ne!(cell(&R, "last"), (0, 24, 0), "19 columns now: shown elsewhere meanwhile");
		S.set_room(Room::Normal);
		assert_eq!(S.resolve(&M, &All, 0).placed, Before.placed, "back at the old room everything is where it was");

		let mut S = Start(false);
		S.set_room(Room::Wide);
		let L = &S.layouts["A"]["1920x1080@100"];
		assert_eq!((L.items["u:a"].col, L.items["u:a"].row), (0, 0));
		assert_eq!((L.items["u:b"].col, L.items["u:b"].row), (6, 5));
		let Before = S.clone();
		S.set_room(Room::Wide);
		assert_eq!(S, Before, "the same room: nothing changes");
		S.set_icon_size(IconSize::Large);
		assert_eq!((S.metrics_at(100).pitch_x, S.metrics_at(100).pitch_y), (148, 167));

	}

	#[test]
	fn the_import_writes_into_the_exact_layout_and_marks_it_done() {

		let mut S = Store::default();
		let M = [tiny()];
		assert!(S.import_positions(&M, &[(ItemId::user("a"), 0, Cell::new(2, 1)), (ItemId::user("b"), 0, Cell::new(0, 0))], false));
		assert!(S.imported_from_explorer && S.is_dirty());
		let R = S.resolve(&M, &ids(&["a", "b", "c"]), 0);
		assert_eq!((cell(&R, "a"), cell(&R, "b"), cell(&R, "c")), ((0, 2, 1), (0, 0, 0), (0, 0, 1)));

	}
}

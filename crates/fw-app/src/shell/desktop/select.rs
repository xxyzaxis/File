use std::collections::BTreeSet;

use fw_core::desktop::geom::Rect;
use fw_core::desktop::grid::Cell;
use fw_core::desktop::items::ItemId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
	pub id: ItemId,
	pub cell: Cell,
	pub hit: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
	Up,
	Down,
	Left,
	Right,
	Home,
	End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
	pub ctrl: bool,
	pub shift: bool,
}

pub fn neighbour(Items: &[Placed], From: Option<&ItemId>, Dir: Dir) -> Option<ItemId> {

	let First = || Items.iter().min_by_key(|P| (P.cell.col, P.cell.row)).map(|P| P.id.clone());
	let Last = || Items.iter().max_by_key(|P| (P.cell.col, P.cell.row)).map(|P| P.id.clone());
	match Dir {
		Dir::Home => return First(),
		Dir::End => return Last(),
		_ => {}
	}
	let Some(Cur) = From.and_then(|Id| Items.iter().find(|P| &P.id == Id)) else {
		return First();
	};
	let C = Cur.cell;
	let Pick = match Dir {
		Dir::Down => Items.iter().filter(|P| P.cell.col == C.col && P.cell.row > C.row).min_by_key(|P| P.cell.row),
		Dir::Up => Items.iter().filter(|P| P.cell.col == C.col && P.cell.row < C.row).max_by_key(|P| P.cell.row),
		Dir::Right => {
			let Col = Items.iter().filter(|P| P.cell.col > C.col).map(|P| P.cell.col).min()?;
			nearest_row(Items, Col, C.row)
		}
		Dir::Left => {
			let Col = Items.iter().filter(|P| P.cell.col < C.col).map(|P| P.cell.col).max()?;
			nearest_row(Items, Col, C.row)
		}
		Dir::Home | Dir::End => None,
	};
	Pick.map(|P| P.id.clone())

}

fn nearest_row(Items: &[Placed], Col: u32, Row: u32) -> Option<&Placed> {
	Items.iter().filter(|P| P.cell.col == Col).min_by_key(|P| ((P.cell.row as i64 - Row as i64).abs(), P.cell.row))
}

pub fn cells_between(Items: &[Placed], A: Cell, B: Cell) -> BTreeSet<ItemId> {

	let (C0, C1) = (A.col.min(B.col), A.col.max(B.col));
	let (R0, R1) = (A.row.min(B.row), A.row.max(B.row));
	Items.iter().filter(|P| (C0..=C1).contains(&P.cell.col) && (R0..=R1).contains(&P.cell.row)).map(|P| P.id.clone()).collect()

}

pub fn band_hits(Items: &[Placed], Band: Rect) -> BTreeSet<ItemId> {

	if Band.is_empty() {
		return BTreeSet::new();
	}
	Items.iter().filter(|P| !P.hit.intersect(&Band).is_empty()).map(|P| P.id.clone()).collect()

}

pub fn item_at<'a>(Items: &'a [Placed], Pt: (i32, i32), Front: Option<&ItemId>, Exclude: &[ItemId]) -> Option<&'a ItemId> {
	Items.iter()
		.filter(|P| P.hit.contains(Pt.0, Pt.1) && !Exclude.contains(&P.id))
		.max_by_key(|P| Some(&P.id) == Front)
		.map(|P| &P.id)
}

pub fn rect_of(A: (i32, i32), B: (i32, i32)) -> Rect {
	Rect::new(A.0.min(B.0), A.1.min(B.1), A.0.max(B.0) + 1, A.1.max(B.1) + 1)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
	pub selected: BTreeSet<ItemId>,
	pub cursor: Option<ItemId>,
	pub anchor: Option<ItemId>,
	pending_narrow: Option<ItemId>,
	pending_toggle: Option<ItemId>,
}

fn cell_of(Items: &[Placed], Id: &ItemId) -> Option<Cell> {
	Items.iter().find(|P| &P.id == Id).map(|P| P.cell)
}

impl Selection {
	pub fn focused_selection(&self) -> Option<&ItemId> {
		self.cursor.as_ref().filter(|Id| self.is_selected(Id))
	}

	pub fn is_selected(&self, Id: &ItemId) -> bool {
		self.selected.contains(Id)
	}
	pub fn clear(&mut self) {

		self.selected.clear();
		self.pending_narrow = None;
		self.pending_toggle = None;

	}
	pub fn only(&mut self, Id: &ItemId) {

		self.selected.clear();
		self.selected.insert(Id.clone());
		self.cursor = Some(Id.clone());
		self.anchor = Some(Id.clone());
		self.pending_narrow = None;
		self.pending_toggle = None;

	}
	pub fn select_all(&mut self, Items: &[Placed]) {

		self.selected = Items.iter().map(|P| P.id.clone()).collect();
		self.pending_narrow = None;
		self.pending_toggle = None;
		if self.cursor.is_none() {
			self.cursor = neighbour(Items, None, Dir::Home);
			self.anchor = self.cursor.clone();
		}

	}

	pub fn press(&mut self, Id: &ItemId, M: Mods, Items: &[Placed]) {

		self.pending_narrow = None;
		self.pending_toggle = None;
		if M.shift {
			let Anchor = self.anchor.clone().filter(|A| cell_of(Items, A).is_some()).unwrap_or_else(|| Id.clone());
			let (Some(A), Some(B)) = (cell_of(Items, &Anchor), cell_of(Items, Id)) else { return self.only(Id) };
			let Range = cells_between(Items, A, B);
			if M.ctrl {
				self.selected.extend(Range);
			} else {
				self.selected = Range;
			}
			self.anchor = Some(Anchor);
			self.cursor = Some(Id.clone());
		} else if M.ctrl {
			if self.selected.contains(Id) {
				self.pending_toggle = Some(Id.clone());
			} else {
				self.selected.insert(Id.clone());
			}
			self.cursor = Some(Id.clone());
			self.anchor = Some(Id.clone());
		} else if self.selected.contains(Id) {
			if self.selected.len() > 1 {
				self.pending_narrow = Some(Id.clone());
			}
			self.cursor = Some(Id.clone());
			self.anchor = Some(Id.clone());
		} else {
			self.only(Id);
		}

	}

	pub fn release(&mut self) {

		if let Some(Id) = self.pending_narrow.take() {
			self.only(&Id);
		}
		if let Some(Id) = self.pending_toggle.take() {
			self.selected.remove(&Id);
		}

	}

	pub fn drag_began(&mut self) {

		self.pending_narrow = None;
		self.pending_toggle = None;

	}

	pub fn rubber_band(&mut self, Base: &BTreeSet<ItemId>, Band: Rect, Items: &[Placed], Additive: bool) {

		let mut Next = if Additive { Base.clone() } else { BTreeSet::new() };
		Next.extend(band_hits(Items, Band));
		self.selected = Next;
		self.pending_narrow = None;
		self.pending_toggle = None;

	}

	pub fn move_cursor(&mut self, Dir: Dir, Extend: bool, Items: &[Placed]) {

		let Some(To) = neighbour(Items, self.cursor.as_ref(), Dir) else {
			if self.selected.is_empty()
				&& let Some(C) = self.cursor.clone().filter(|C| cell_of(Items, C).is_some())
			{
				self.only(&C);
			}
			return;
		};
		if Extend {
			let Anchor = self.anchor.clone().filter(|A| cell_of(Items, A).is_some()).or_else(|| self.cursor.clone()).unwrap_or_else(|| To.clone());
			if let (Some(A), Some(B)) = (cell_of(Items, &Anchor), cell_of(Items, &To)) {
				self.selected = cells_between(Items, A, B);
			}
			self.anchor = Some(Anchor);
			self.cursor = Some(To);
			self.pending_narrow = None;
			self.pending_toggle = None;
		} else {
			self.only(&To);
		}

	}

	pub fn retain_existing(&mut self, Items: &[Placed]) {

		let There: BTreeSet<&ItemId> = Items.iter().map(|P| &P.id).collect();
		self.selected.retain(|I| There.contains(I));
		if self.cursor.as_ref().is_some_and(|C| !There.contains(C)) {
			self.cursor = None;
		}
		if self.anchor.as_ref().is_some_and(|C| !There.contains(C)) {
			self.anchor = None;
		}
		if self.pending_narrow.as_ref().is_some_and(|C| !There.contains(C)) {
			self.pending_narrow = None;
		}
		if self.pending_toggle.as_ref().is_some_and(|C| !There.contains(C)) {
			self.pending_toggle = None;
		}

	}

	pub fn renamed(&mut self, From: &ItemId, To: &ItemId) {

		if self.selected.remove(From) {
			self.selected.insert(To.clone());
		}
		for Slot in [&mut self.cursor, &mut self.anchor, &mut self.pending_narrow, &mut self.pending_toggle] {
			if Slot.as_ref() == Some(From) {
				*Slot = Some(To.clone());
			}
		}

	}

	pub fn drag_ids(&self, Pressed: &ItemId, Items: &[Placed]) -> Vec<ItemId> {

		if !self.is_selected(Pressed) {
			return vec![Pressed.clone()];
		}
		let mut Out: Vec<ItemId> = Items.iter().filter(|P| self.selected.contains(&P.id)).map(|P| P.id.clone()).collect();
		if Out.len() < self.selected.len() {
			let Shown: BTreeSet<&ItemId> = Items.iter().map(|P| &P.id).collect();
			Out.extend(self.selected.iter().filter(|Id| !Shown.contains(Id)).cloned());
		}
		Out

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn id(N: &str) -> ItemId {
		ItemId::user(N)
	}
	fn grid(Spec: &[(&str, u32, u32)]) -> Vec<Placed> {
		Spec.iter()
			.map(|(N, C, R)| Placed { id: id(N), cell: Cell::new(*C, *R), hit: Rect::from_size(*C as i32 * 75 + 5, *R as i32 * 75 + 5, 65, 65) })
			.collect()
	}
	fn names(S: &BTreeSet<ItemId>) -> Vec<String> {
		S.iter().map(|I| I.as_str().trim_start_matches("u:").to_string()).collect()
	}

	fn sparse() -> Vec<Placed> {
		grid(&[("a", 0, 0), ("b", 0, 1), ("c", 0, 3), ("d", 1, 1), ("e", 2, 0), ("f", 2, 2), ("g", 3, 2)])
	}

	#[test]
	fn only_the_selected_cursor_has_a_name_in_front_of_the_other_icons() {

		let mut Items = grid(&[("a", 0, 0), ("b", 0, 1)]);
		Items[0].hit.bottom = 120;
		let Pt = (20, 100);
		let mut S = Selection::default();
		S.only(&id("b"));
		S.press(&id("a"), Mods { ctrl: true, shift: false }, &Items);
		assert_eq!(S.selected.len(), 2);
		assert_eq!(S.focused_selection(), Some(&id("a")));
		assert_eq!(item_at(&Items, Pt, S.focused_selection(), &[]), Some(&id("a")));
		assert_eq!(item_at(&Items, Pt, S.focused_selection(), &[id("a")]), Some(&id("b")));
		S.move_cursor(Dir::Down, true, &Items);
		assert_eq!(S.focused_selection(), Some(&id("b")));
		S.clear();
		assert_eq!(S.focused_selection(), None);
		assert_eq!(item_at(&Items, Pt, None, &[]), Some(&id("b")));

	}

	#[test]
	fn down_and_up_stay_in_the_column_and_skip_empty_cells() {

		let It = sparse();
		assert_eq!(neighbour(&It, Some(&id("b")), Dir::Down), Some(id("c")), "the empty cell (0,2) is skipped");
		assert_eq!(neighbour(&It, Some(&id("c")), Dir::Up), Some(id("b")));
		assert_eq!(neighbour(&It, Some(&id("c")), Dir::Down), None, "the end of the column is the end: no jump to the next column");
		assert_eq!(neighbour(&It, Some(&id("a")), Dir::Up), None);
		assert_eq!(neighbour(&It, Some(&id("d")), Dir::Down), None, "d is alone in its column");

	}

	#[test]
	fn right_and_left_take_the_nearest_column_and_the_nearest_row_in_it() {

		let It = sparse();
		assert_eq!(neighbour(&It, Some(&id("b")), Dir::Right), Some(id("d")));
		assert_eq!(neighbour(&It, Some(&id("d")), Dir::Right), Some(id("e")));
		assert_eq!(neighbour(&It, Some(&id("c")), Dir::Right), Some(id("d")));
		assert_eq!(neighbour(&It, Some(&id("g")), Dir::Left), Some(id("f")));
		assert_eq!(neighbour(&It, Some(&id("f")), Dir::Left), Some(id("d")));
		assert_eq!(neighbour(&It, Some(&id("a")), Dir::Left), None);
		assert_eq!(neighbour(&It, Some(&id("g")), Dir::Right), None);

	}

	#[test]
	fn home_and_end_follow_column_major_order_and_nothing_selected_starts_at_the_first() {

		let It = sparse();
		assert_eq!(neighbour(&It, Some(&id("f")), Dir::Home), Some(id("a")));
		assert_eq!(neighbour(&It, Some(&id("a")), Dir::End), Some(id("g")));
		for D in [Dir::Up, Dir::Down, Dir::Left, Dir::Right] {
			assert_eq!(neighbour(&It, None, D), Some(id("a")), "{D:?}");
		}
		assert_eq!(neighbour(&It, Some(&id("gone")), Dir::Down), Some(id("a")));
		assert_eq!(neighbour(&[], None, Dir::Home), None);

	}

	#[test]
	fn a_plain_click_selects_one_ctrl_toggles_shift_selects_the_rectangle() {

		let It = sparse();
		let mut S = Selection::default();
		S.press(&id("a"), Mods::default(), &It);
		assert_eq!(names(&S.selected), ["a"]);
		S.press(&id("e"), Mods { ctrl: true, shift: false }, &It);
		assert_eq!(names(&S.selected), ["a", "e"], "an unselected item is added at once");
		S.press(&id("a"), Mods { ctrl: true, shift: false }, &It);
		assert_eq!(names(&S.selected), ["a", "e"], "a selected one stays until the button comes up");
		S.release();
		assert_eq!(names(&S.selected), ["e"], "ctrl toggles off on release");
		S.only(&id("e"));
		S.press(&id("f"), Mods { ctrl: false, shift: true }, &It);
		assert_eq!(names(&S.selected), ["e", "f"]);
		S.press(&id("d"), Mods { ctrl: false, shift: true }, &It);
		assert_eq!(names(&S.selected), ["d", "e"]);
		assert_eq!(S.cursor, Some(id("d")));
		assert_eq!(S.anchor, Some(id("e")), "the anchor does not move");
		S.press(&id("a"), Mods { ctrl: true, shift: false }, &It);
		S.release();
		S.press(&id("c"), Mods { ctrl: true, shift: true }, &It);
		assert!(names(&S.selected).contains(&"d".to_string()) && names(&S.selected).contains(&"c".to_string()));

	}

	#[test]
	fn a_press_inside_a_selection_keeps_it_for_a_drag_and_narrows_on_a_plain_release() {

		let It = sparse();
		let mut S = Selection::default();
		S.select_all(&It);
		S.press(&id("d"), Mods::default(), &It);
		assert_eq!(S.selected.len(), 7, "kept: it may be dragged");
		S.release();
		assert_eq!(names(&S.selected), ["d"]);
		S.select_all(&It);
		S.press(&id("d"), Mods::default(), &It);
		S.drag_began();
		S.release();
		assert_eq!(S.selected.len(), 7);
		S.release();
		assert_eq!(S.selected.len(), 7);
		S.only(&id("a"));
		S.press(&id("a"), Mods::default(), &It);
		S.release();
		assert_eq!(names(&S.selected), ["a"]);

	}

	#[test]
	fn ctrl_dragging_a_selected_item_moves_the_whole_group() {

		let It = sparse();
		let mut S = Selection::default();
		S.select_all(&It);
		S.press(&id("d"), Mods { ctrl: true, shift: false }, &It);
		S.drag_began();
		S.release();
		assert_eq!(S.selected.len(), 7, "the drag keeps every item selected");
		S.only(&id("a"));
		S.press(&id("b"), Mods { ctrl: true, shift: false }, &It);
		S.drag_began();
		S.release();
		assert_eq!(names(&S.selected), ["a", "b"]);
		S.press(&id("a"), Mods { ctrl: true, shift: false }, &It);
		let Fewer: Vec<Placed> = It.iter().filter(|P| P.id != id("a")).cloned().collect();
		S.retain_existing(&Fewer);
		S.release();
		assert_eq!(names(&S.selected), ["b"]);

	}

	#[test]
	fn shift_home_and_shift_end_extend_to_the_first_and_last_item() {

		let It = sparse();
		let mut S = Selection::default();
		S.only(&id("d"));
		S.move_cursor(Dir::Home, true, &It);
		assert_eq!(names(&S.selected), ["a", "b", "d"]);
		assert_eq!(S.anchor, Some(id("d")));
		S.only(&id("d"));
		S.move_cursor(Dir::End, true, &It);
		assert_eq!(names(&S.selected), ["d", "f", "g"]);

	}

	#[test]
	fn the_rubber_band_selects_what_it_touches_and_adds_with_a_modifier() {

		let It = sparse();
		let mut S = Selection::default();
		let Band = rect_of((30, 30), (110, 110));
		S.rubber_band(&BTreeSet::new(), Band, &It, false);
		assert_eq!(names(&S.selected), ["a", "b", "d"]);
		S.rubber_band(&BTreeSet::new(), rect_of((30, 30), (40, 40)), &It, false);
		assert_eq!(names(&S.selected), ["a"]);
		let Base: BTreeSet<ItemId> = [id("g")].into_iter().collect();
		S.rubber_band(&Base, rect_of((30, 30), (40, 40)), &It, true);
		assert_eq!(names(&S.selected), ["a", "g"]);
		S.rubber_band(&BTreeSet::new(), rect_of((70, 70), (79, 79)), &It, false);
		assert!(S.selected.is_empty());
		assert!(band_hits(&It, Rect::default()).is_empty());
		assert_eq!(rect_of((110, 110), (30, 30)), rect_of((30, 30), (110, 110)));

	}

	#[test]
	fn arrows_move_the_selection_and_shift_arrows_extend_it() {

		let It = sparse();
		let mut S = Selection::default();
		S.move_cursor(Dir::Down, false, &It);
		assert_eq!(names(&S.selected), ["a"]);
		S.move_cursor(Dir::Down, false, &It);
		assert_eq!(names(&S.selected), ["b"]);
		S.move_cursor(Dir::Right, false, &It);
		assert_eq!(names(&S.selected), ["d"]);
		S.move_cursor(Dir::Right, true, &It);
		assert_eq!(names(&S.selected), ["d", "e"]);
		assert_eq!(S.anchor, Some(id("d")));
		S.only(&id("g"));
		S.move_cursor(Dir::Right, false, &It);
		assert_eq!(names(&S.selected), ["g"]);
		S.clear();
		S.move_cursor(Dir::Right, false, &It);
		assert_eq!(names(&S.selected), ["g"]);

	}

	#[test]
	fn items_that_vanish_leave_and_renamed_items_stay() {

		let It = sparse();
		let mut S = Selection::default();
		S.select_all(&It);
		S.cursor = Some(id("c"));
		let Fewer: Vec<Placed> = It.iter().filter(|P| P.id != id("c")).cloned().collect();
		S.retain_existing(&Fewer);
		assert_eq!(S.selected.len(), 6);
		assert_eq!(S.cursor, None);
		S.only(&id("a"));
		S.renamed(&id("a"), &id("a2"));
		assert_eq!(names(&S.selected), ["a2"]);
		assert_eq!((S.cursor, S.anchor), (Some(id("a2")), Some(id("a2"))));

	}

	#[test]
	fn numbered_items_drag_in_placed_order_and_rotate_from_grabbed() {

		let It = grid(&[("1.txt", 0, 0), ("2.txt", 0, 1), ("3.txt", 0, 2), ("10.txt", 0, 3), ("11.txt", 0, 4)]);
		let mut S = Selection::default();
		S.select_all(&It);
		assert_eq!(names(&S.selected), ["1.txt", "10.txt", "11.txt", "2.txt", "3.txt"]);

		let Base = S.drag_ids(&id("1.txt"), &It);
		assert_eq!(Base, vec![id("1.txt"), id("2.txt"), id("3.txt"), id("10.txt"), id("11.txt")]);

		let Rotated = crate::ops::from_grabbed(S.drag_ids(&id("3.txt"), &It), Some(&id("3.txt")));
		assert_eq!(Rotated, vec![id("3.txt"), id("10.txt"), id("11.txt"), id("1.txt"), id("2.txt")]);

		S.only(&id("2.txt"));
		assert_eq!(S.drag_ids(&id("10.txt"), &It), vec![id("10.txt")]);

		S.select_all(&It);
		S.selected.insert(id("99.txt"));
		assert_eq!(
			S.drag_ids(&id("1.txt"), &It),
			vec![id("1.txt"), id("2.txt"), id("3.txt"), id("10.txt"), id("11.txt"), id("99.txt")]
		);

	}
}

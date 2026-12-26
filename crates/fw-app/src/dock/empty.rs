use fw_win::dock::empty_spot::{self, Box4};
use fw_win::dock::layout::{radius, SIDE_HEIGHT};
use fw_win::dock::tray_strip as ts;

use super::plan;

pub fn left_controls() -> Vec<Box4> {
	left_controls_secondary(fw_win::dock::monitors::Search::Field)
}

pub fn left_controls_secondary(search: fw_win::dock::monitors::Search) -> Vec<Box4> {

	use fw_win::dock::monitors::Search;
	let Y = |H: f32| (SIDE_HEIGHT - H) / 2.0;
	let Logo = [plan::SIDE_PAD, Y(plan::LOGO), plan::LOGO, plan::LOGO];
	let (W, H) = match plan::shown_search(search) {
		Some(Search::Field) => (plan::SEARCH_W, plan::SEARCH_H),
		Some(Search::Button) => (plan::SEARCH_BUTTON, plan::SEARCH_BUTTON),
		None => return vec![Logo],
	};
	vec![Logo, [plan::SIDE_PAD + plan::LOGO + plan::LOGO_GAP, Y(H), W, H]]

}

pub fn right_controls_secondary(ClockWidth: f32, Bell: bool) -> Vec<Box4> {

	let Y = |H: f32| (SIDE_HEIGHT - H) / 2.0;
	let mut Out = vec![[plan::SIDE_PAD, Y(plan::CLOCK_H), ClockWidth, plan::CLOCK_H]];
	if Bell {
		Out.push([plan::SIDE_PAD + ClockWidth + plan::RIGHT_GAP, Y(plan::BUTTON), plan::BUTTON, plan::BUTTON]);
	}
	Out

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrayShape {
	pub visible: usize,
	pub chevron: bool,
}

pub fn right_controls(ClockWidth: f32, Tray: Option<TrayShape>, TrayExtra: f32, Buttons: usize) -> Vec<Box4> {
	right_controls_with(ClockWidth, Tray, TrayExtra, &vec![plan::BUTTON; Buttons])
}

pub fn right_controls_with(ClockWidth: f32, Tray: Option<TrayShape>, TrayExtra: f32, Widths: &[f32]) -> Vec<Box4> {

	let Y = |H: f32| (SIDE_HEIGHT - H) / 2.0;
	let mut Out = Vec::new();
	let mut X = plan::SIDE_PAD;
	if let Some(T) = Tray {
		for J in 0..T.visible {
			let [Bx, By, Bw, Bh] = ts::cell_box(J);
			Out.push([X + Bx, Y(ts::strip_h()) + By, Bw, Bh]);
		}
		if T.chevron {
			Out.push([X + ts::chevron_x(T.visible), Y(ts::CELL), ts::CHEVRON_W, ts::CELL]);
		}
		X += TrayExtra;
	}
	let mut At = X;
	for W in Widths {
		Out.push([At, Y(plan::BUTTON), *W, plan::BUTTON]);
		At += W + plan::RIGHT_GAP;
	}
	let Clock = X + plan::status_block_of(Widths);
	let Bell = Clock + ClockWidth + plan::RIGHT_GAP;
	Out.push([Clock, Y(plan::CLOCK_H), ClockWidth, plan::CLOCK_H]);
	Out.push([Bell, Y(plan::BUTTON), plan::BUTTON, plan::BUTTON]);
	Out

}

pub fn side_is_empty(Width: f32, Height: f32, Controls: &[Box4], Point: (f32, f32)) -> bool {

	let Down = (Height - SIDE_HEIGHT) / 2.0;
	let Moved: Vec<Box4> = Controls.iter().map(|B| [B[0], B[1] + Down, B[2], B[3]]).collect();
	empty_spot::is_empty([0.0, 0.0, Width, Height], radius(), &Moved, Point)

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconBox {
	pub ix: usize,
	pub icon: Box4,
	pub mark: Box4,
}

impl IconBox {
	pub fn whole(&self) -> Box4 {
		[self.icon[0], self.icon[1], self.icon[2], self.icon[3] + self.mark[3]]
	}
}

pub fn middle_is_empty(Glass: Box4, Icons: &[IconBox], Point: (f32, f32)) -> bool {

	let Wholes: Vec<Box4> = Icons.iter().map(IconBox::whole).collect();
	empty_spot::is_empty(Glass, radius(), &Wholes, Point)

}

pub fn edge_boxes(Icons: &[IconBox], Edge: f32) -> Vec<Box4> {
	Icons
		.iter()
		.filter_map(|B| {
			let Bottom = B.icon[1] + B.icon[3];
			let Height = Edge - Bottom;
			(Height.is_finite() && Height > 0.0).then_some([B.icon[0], Bottom, B.icon[2], Height])
		})
		.collect()
}

pub fn cell_owner(Icons: &[IconBox], Point: (f32, f32), Top: f32, Edge: f32) -> Option<usize> {

	let Side = fw_win::dock::layout::icon_gap() / 2.0;
	Icons
		.iter()
		.find(|B| empty_spot::contains([B.icon[0] - Side, Top, B.icon[2] + 2.0 * Side, Edge - Top], Point))
		.filter(|B| !empty_spot::contains(B.icon, Point))
		.map(|B| B.ix)

}

pub fn in_gap(Glass: Box4, Icons: &[IconBox], Point: (f32, f32)) -> bool {
	middle_is_empty(Glass, Icons, Point) && !Icons.iter().any(|B| Point.0 >= B.icon[0] && Point.0 < B.icon[0] + B.icon[2])
}

pub fn item_at(Icons: &[IconBox], Point: (f32, f32), Top: f32, Edge: f32) -> Option<usize> {
	Icons.iter().find(|B| empty_spot::contains(B.icon, Point)).map(|B| B.ix).or_else(|| cell_owner(Icons, Point, Top, Edge))
}

pub fn middle_icon_boxes<'a>(
	Slots: &'a [fw_win::dock::hover::Slot],
	Pic: &'a plan::DockPicture,
	MarginTop: f32,
	Baseline: f32,
	MarkDrop: f32,
) -> impl Iterator<Item = IconBox> + 'a {

	let Bottom = MarginTop + fw_win::dock::layout::MIDDLE_HEIGHT - Baseline;
	Slots
		.iter()
		.zip(&Pic.items)
		.enumerate()
		.filter(|(_, (S, _))| **S == fw_win::dock::hover::Slot::Icon)
		.map(move |(Ix, (_, &(X, W)))| IconBox { ix: Ix, icon: [X, Bottom - W, W, W], mark: [X, Bottom, W, MarkDrop] })

}

pub fn task_icon_boxes<'a>(Slots: &'a [fw_win::dock::hover::Slot], Pic: &'a plan::DockPicture) -> impl Iterator<Item = IconBox> + 'a {

	let Y = Pic.glass[1] + (Pic.glass[3] - plan::TASK_BTN_H) / 2.0;
	Slots
		.iter()
		.zip(&Pic.items)
		.enumerate()
		.filter(|(_, (S, _))| **S == fw_win::dock::hover::Slot::Icon)
		.map(move |(Ix, (_, &(X, W)))| IconBox { ix: Ix, icon: [X, Y, W, plan::TASK_BTN_H], mark: [X, Y + plan::TASK_BTN_H, W, 0.0] })

}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_win::dock::clock::ClockLines;

	#[test]
	fn a_secondary_islands_controls_end_where_their_widths_do() {

		use fw_win::dock::monitors::Search;
		let Lines = ClockLines { time: "14:05".into(), date: "12.11.2026".into() };
		let Cw = plan::clock_width(&Lines);
		for search in [Search::Field, Search::Button] {
			let C = left_controls_secondary(search);
			let Last = C.last().unwrap();
			assert_eq!(Last[0] + Last[2] + plan::SIDE_PAD, plan::left_width_secondary(search), "{search:?}");
		}
		for Bell in [true, false] {
			let C = right_controls_secondary(Cw, Bell);
			let Last = C.last().unwrap();
			assert_eq!(Last[0] + Last[2] + if Bell { plan::SIDE_PAD } else { plan::SIDE_PAD }, plan::right_width_secondary(Cw, Bell), "bell {Bell}");
		}
		assert_eq!(left_controls_secondary(Search::Field), left_controls());
		let W = plan::right_width_secondary(Cw, true);
		let C = right_controls_secondary(Cw, true);
		assert!(!side_is_empty(W, SIDE_HEIGHT, &C, (plan::SIDE_PAD + 10.0, 24.0)));
		assert!(side_is_empty(W, SIDE_HEIGHT, &C, (plan::SIDE_PAD + Cw + 1.0, 24.0)), "the gap between the clock and the bell");
		assert!(!side_is_empty(W, SIDE_HEIGHT, &C, (plan::SIDE_PAD + Cw + plan::RIGHT_GAP + 10.0, 24.0)), "the bell");

	}

	#[test]
	fn the_left_island_has_two_controls_and_the_rest_is_empty_glass() {

		let W = plan::left_width(Some("12°"));
		let C = left_controls();
		assert_eq!(C.len(), 2);
		for P in [(24.0, 24.0), (50.0, 24.0), (265.0, 24.0)] {
			assert!(!side_is_empty(W, SIDE_HEIGHT, &C, P), "{P:?}");
		}
		for P in [(44.0, 24.0), (150.0, 4.0), (150.0, 44.0), (W - 30.0, 24.0), (W - 5.0, 24.0)] {
			assert!(side_is_empty(W, SIDE_HEIGHT, &C, P), "{P:?}");
		}

	}

	#[test]
	fn the_controls_are_where_the_view_puts_them() {

		let C = left_controls();
		assert_eq!(C[0], [8.0, 8.0, 32.0, 32.0]);
		assert_eq!(C[1], [48.0, 8.0, 220.0, 32.0]);
		assert_eq!(C[1][0] + C[1][2] + plan::SIDE_PAD, plan::left_width(None));

	}

	#[test]
	fn the_right_island_without_a_strip() {

		let Lines = ClockLines { time: "14:05".into(), date: "12.11.2026".into() };
		let Cw = plan::clock_width(&Lines);
		let C = right_controls(Cw, None, 0.0, 2);
		assert_eq!(C.len(), 4);
		let W = plan::right_width(&Lines);
		let Bell = C[3];
		assert_eq!(Bell[0] + Bell[2] + plan::SIDE_PAD, W);
		assert!(!side_is_empty(W, SIDE_HEIGHT, &C, (8.0 + 16.0, 24.0)));
		assert!(!side_is_empty(W, SIDE_HEIGHT, &C, (C[2][0] + 3.0, 24.0)));
		assert!(!side_is_empty(W, SIDE_HEIGHT, &C, (Bell[0] + 16.0, 24.0)));
		let Sep = C[1][0] + C[1][2] + plan::RIGHT_SEP_GAP;
		assert!(side_is_empty(W, SIDE_HEIGHT, &C, (Sep + 0.5, 24.0)), "the separator is not a control");
		assert!(side_is_empty(W, SIDE_HEIGHT, &C, (C[0][0] + C[0][2] + 1.0, 24.0)), "the gap between the two symbols");
		assert!(side_is_empty(W, SIDE_HEIGHT, &C, (C[2][0] + 3.0, 2.0)), "above the clock's block");

	}

	#[test]
	fn the_tray_strip_cells_and_the_chevron_are_controls_and_push_the_symbols_right() {

		let Lines = ClockLines { time: "14:05".into(), date: "12.11.2026".into() };
		let Cw = plan::clock_width(&Lines);
		let Shape = TrayShape { visible: 3, chevron: true };
		let Extra = ts::Layout { visible: vec![0, 1, 2], overflow: vec![], chevron: true }.extra_width();
		let C = right_controls(Cw, Some(Shape), Extra, 2);
		assert_eq!(C.len(), 3 + 1 + 4);
		let W = plan::right_width(&Lines) + Extra;
		for J in 0..3 {
			assert!(!side_is_empty(W, SIDE_HEIGHT, &C, (8.0 + J as f32 * ts::CELL + 12.0, 24.0)), "cell {J}");
		}
		assert!(!side_is_empty(W, SIDE_HEIGHT, &C, (8.0 + 3.0 * ts::CELL + 12.0, 24.0)), "the chevron");
		assert!(side_is_empty(W, SIDE_HEIGHT, &C, (8.0 + 3.0 * ts::CELL + ts::CHEVRON_W + 2.0, 24.0)));
		assert_eq!(C[4][0], 8.0 + Extra);
		let Bell = C.last().unwrap();
		assert_eq!(Bell[0] + Bell[2] + plan::SIDE_PAD, W);
		let Only = right_controls(Cw, Some(TrayShape { visible: 0, chevron: true }), ts::Layout { visible: vec![], overflow: vec![0], chevron: true }.extra_width(), 2);
		assert_eq!(Only.len(), 1 + 4);

	}

	#[test]
	fn the_middle_island_is_empty_between_the_icons_and_not_on_them() {

		use fw_win::dock::hover::Slot;
		let Slots = [Slot::Icon, Slot::Icon, Slot::Separator, Slot::Icon];
		let Width = plan::middle_width_at_rest(3, 1);
		let Rest = plan::rest_layout(&Slots, Width);
		let Margins = [44.0, 12.0, 44.0, 4.0];
		let Frame = fw_win::dock::magnify::Frame::at_rest(&Rest, Width);
		let Pic = plan::picture(&Frame, &Slots, Margins, 12.0);
		let Boxes: Vec<IconBox> = middle_icon_boxes(&Slots, &Pic, Margins[1], 12.0, 7.0).collect();
		assert_eq!(Boxes.len(), 3);
		assert_eq!(Boxes.iter().map(|B| B.ix).collect::<Vec<_>>(), vec![0, 1, 3], "the separator's slot is not an icon, the item indices run on");
		assert_eq!(Boxes[0].icon, [44.0 + 12.0, 12.0 + 72.0 - 12.0 - 44.0, 44.0, 44.0]);
		let Glass = Pic.glass;
		let CentreOf = |B: Box4| (B[0] + B[2] / 2.0, B[1] + B[3] / 2.0);
		for B in &Boxes {
			assert!(!middle_is_empty(Glass, &Boxes, CentreOf(B.icon)));
		}
		let First = Boxes[0].icon;
		let GapX = First[0] + First[2] + 5.0;
		assert!(middle_is_empty(Glass, &Boxes, (GapX, First[1] + 20.0)));
		assert!(middle_is_empty(Glass, &Boxes, (Glass[0] + 8.0, Glass[1] + 36.0)));
		let Bottom = First[1] + First[3];
		for Dy in [0.5, 3.0, 6.9] {
			let P = (First[0] + 20.0, Bottom + Dy);
			assert!(!middle_is_empty(Glass, &Boxes, P), "the mark under the icon is the icon's, +{Dy}");
			assert_eq!(cell_owner(&Boxes, P, Glass[1], 200.0), Some(0));
		}
		assert!(middle_is_empty(Glass, &Boxes, (First[0] + 20.0, Bottom + 7.5)), "under the mark");
		let Owner = |P| cell_owner(&Boxes, P, Glass[1], 200.0);
		assert_eq!(Owner((First[0] + 20.0, Bottom + 7.5)), Some(0), "under the mark is the icon's room too");
		assert_eq!(Owner(CentreOf(First)), None, "the icon's own square has its own click");
		assert_eq!(Owner((Boxes[2].icon[0] + 1.0, Bottom + 1.0)), Some(3), "the third icon is item 3");
		let Sep = Pic.items[2];
		assert!(middle_is_empty(Glass, &Boxes, (Sep.0 + 0.5, Glass[1] + 36.0)), "the separator");
		assert!(!middle_is_empty(Glass, &Boxes, (GapX, 2.0)));

	}

	#[test]
	fn an_icon_takes_clicks_in_the_whole_room_round_it() {

		let Icon = |Ix, X| IconBox { ix: Ix, icon: [X, 30.0, 20.0, 20.0], mark: [X, 50.0, 20.0, 4.0] };
		let Icons = [Icon(0, 10.0), Icon(1, 40.0), Icon(3, 81.0)];
		let Owner = |X, Y| cell_owner(&Icons, (X, Y), 20.0, 100.0);
		assert_eq!(Owner(20.0, 21.0), Some(0), "above the icon");
		assert_eq!(Owner(20.0, 99.0), Some(0), "below it, to the window edge");
		assert_eq!((Owner(34.9, 40.0), Owner(35.0, 40.0)), (Some(0), Some(1)), "the gap is shared, with nothing left between");
		assert_eq!(Owner(20.0, 40.0), None, "the icon's own square has its own click");
		assert_eq!((Owner(4.9, 40.0), Owner(70.0, 40.0)), (None, None), "the row's end and the separator are the glass's");
		assert_eq!((Owner(20.0, 19.9), Owner(20.0, 100.0)), (None, None), "off the glass and past the edge");
		let Gap = |X, Y| in_gap([0.0, 20.0, 120.0, 40.0], &Icons, (X, Y));
		assert!(Gap(32.0, 40.0) && Gap(38.0, 40.0) && Gap(70.0, 40.0), "between the icons and round the separator");
		assert!(!Gap(20.0, 22.0) && !Gap(20.0, 40.0) && !Gap(20.0, 58.0), "above, on and below an icon");
		assert!(!Gap(35.0, 70.0), "under the glass");
		assert_eq!(item_at(&Icons, (20.0, 40.0), 20.0, 100.0), Some(0));
		assert_eq!(item_at(&Icons, (32.0, 40.0), 20.0, 100.0), Some(0));

	}

	#[test]
	fn the_screen_edge_strip_belongs_only_to_the_item_above_it() {

		let Icons = [
			IconBox { ix: 2, icon: [10.0, 30.0, 20.0, 20.0], mark: [10.0, 50.0, 20.0, 4.0] },
			IconBox { ix: 5, icon: [40.0, 30.0, 20.0, 20.0], mark: [40.0, 50.0, 20.0, 4.0] },
		];
		assert_eq!(cell_owner(&Icons, (15.0, 52.0), 20.0, 100.0), Some(2), "the running-mark strip belongs to its item");
		let Edge = edge_boxes(&Icons, 100.0);
		assert_eq!(Edge, [[10.0, 50.0, 20.0, 50.0], [40.0, 50.0, 20.0, 50.0]]);
		let Region = fw_win::dock::hit::parts([0.0; 4], 0.0, &Edge, 100, 100);
		assert!(fw_win::dock::hit::takes_pointer(&Region, 15, 80));
		assert!(!fw_win::dock::hit::takes_pointer(&Region, 35, 80), "the gap stays click-through");

	}

	#[test]
	fn an_icon_grown_out_of_the_glass_keeps_its_box_while_the_pointer_is_on_it() {

		use fw_win::dock::hover::Slot;
		let Slots = vec![Slot::Icon; 5];
		let Width = plan::middle_width_at_rest(5, 0);
		let Rest = plan::rest_layout(&Slots, Width);
		let Centre = Rest[2].0 + Rest[2].1 / 2.0;
		let Margins = [44.0, 12.0, 44.0, 4.0];
		let Frame = fw_win::dock::magnify::frame(&Slots, &Rest, Width, Centre, 1.0, fw_win::dock::magnify::Strength::Full, Width + 80.0);
		let Pic = plan::picture(&Frame, &Slots, Margins, 12.0);
		let Boxes: Vec<IconBox> = middle_icon_boxes(&Slots, &Pic, Margins[1], 12.0, 7.0).collect();
		let Big = Boxes.iter().map(|B| B.icon).fold([0.0, 0.0, 0.0, 0.0], |A, B| if B[3] > A[3] { B } else { A });
		assert!(Big[1] < Pic.glass[1], "it stands out of the glass: {Big:?}");
		assert!(!middle_is_empty(Pic.glass, &Boxes, (Big[0] + Big[2] / 2.0, Big[1] + 1.0)));

	}

	#[test]
	fn the_islands_own_buttons_stand_before_the_clock_however_many_there_are() {

		let Lines = ClockLines { time: "14:05".into(), date: "12.11.2026".into() };
		let Cw = plan::clock_width(&Lines);
		let Step = plan::BUTTON + plan::RIGHT_GAP;
		for N in 0..=4usize {
			let C = right_controls(Cw, None, 0.0, N);
			assert_eq!(C.len(), N + 2, "{N} buttons, the clock, the bell");
			for (I, B) in C[..N].iter().enumerate() {
				assert_eq!(*B, [plan::SIDE_PAD + I as f32 * Step, (SIDE_HEIGHT - plan::BUTTON) / 2.0, plan::BUTTON, plan::BUTTON]);
			}
			let (Clock, Bell) = (C[N], C[N + 1]);
			assert_eq!(Clock[0], plan::SIDE_PAD + plan::status_block(N));
			assert_eq!(Bell[0], Clock[0] + Cw + plan::RIGHT_GAP);
			assert_eq!(Bell[0] + Bell[2] + plan::SIDE_PAD, plan::right_width_for(&Lines, N));
		}
		assert_eq!(plan::status_block(0), 0.0, "no button: no separator either");
		assert_eq!(plan::status_block(3) - plan::status_block(2), Step);
		assert_eq!(plan::right_width(&Lines), plan::right_width_for(&Lines, 2), "the usual two");

	}

	#[test]
	fn a_wider_battery_button_moves_what_comes_after_it() {

		let Lines = ClockLines { time: "14:05".into(), date: "12.11.2026".into() };
		let Cw = plan::clock_width(&Lines);
		let Extra = plan::BATTERY_BLOCK_BUTTON - plan::BUTTON;
		let Plain = right_controls(Cw, None, 0.0, 3);
		let Wide = right_controls_with(Cw, None, 0.0, &[plan::BUTTON, plan::BATTERY_BLOCK_BUTTON, plan::BUTTON]);
		assert_eq!(Wide[0], Plain[0]);
		assert_eq!((Wide[1][0], Wide[1][2]), (Plain[1][0], plan::BATTERY_BLOCK_BUTTON));
		for I in 2..5 {
			assert_eq!(Wide[I][0], Plain[I][0] + Extra, "box {I}");
		}
		assert_eq!(plan::right_width_with(&Lines, &[plan::BUTTON, plan::BATTERY_BLOCK_BUTTON, plan::BUTTON]), plan::right_width_for(&Lines, 3) + Extra);

	}

	#[test]
	fn in_a_taller_glass_the_controls_stand_lower_by_half_the_difference() {

		let Lines = ClockLines { time: "14:05".into(), date: "12.11.2026".into() };
		let C = right_controls(plan::clock_width(&Lines), None, 0.0, 2);
		let W = plan::right_width(&Lines);
		let Tall = fw_win::dock::layout::MIDDLE_HEIGHT;
		let X = plan::SIDE_PAD + 16.0;
		assert!(!side_is_empty(W, SIDE_HEIGHT, &C, (X, 24.0)));
		assert!(!side_is_empty(W, Tall, &C, (X, 36.0)), "the middle of the tall glass");
		assert!(side_is_empty(W, Tall, &C, (X, 12.0)), "above the button in the tall glass");
		assert!(side_is_empty(W, Tall, &C, (X, 62.0)), "below it");
		assert!(!side_is_empty(W, Tall, &C, (X, 80.0)), "outside the glass is not its empty glass");

	}
}

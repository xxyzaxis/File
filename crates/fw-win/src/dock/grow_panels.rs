use super::grow::{Corner, grown_rect, reaches_other_island};
use super::layout::Rect;
use super::panel::PanelId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PressState {
	pub open: Option<PanelId>,
	pub open_grown: bool,
	pub leaving: Option<PanelId>,
	pub waiting: Option<PanelId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
	OpenNow,
	Close,
	SwitchNow,
	CloseThenOpen,
	OpenWhenHome,
	Withdraw,
}

pub fn press(S: &PressState, Asked: PanelId) -> Press {

	if S.waiting == Some(Asked) {
		return Press::Withdraw;
	}
	match S.open {
		Some(O) if O == Asked => Press::Close,
		Some(_) if S.open_grown => Press::CloseThenOpen,
		Some(_) => Press::SwitchNow,
		None => match S.leaving {
			Some(L) if L != Asked => Press::OpenWhenHome,
			_ => Press::OpenNow,
		},
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
	CornerMoves,
	ReachesIsland(usize),
}

pub fn grown_if_clear(Island: Rect, Panel: Rect, Corner: Corner, Others: &[Rect], Margin: i32) -> Result<Rect, Blocked> {

	let Grown = grown_rect(Island, Panel);
	let Fixed = match Corner {
		Corner::BottomLeft => Grown.left == Island.left,
		Corner::BottomRight => Grown.right == Island.right,
	} && Grown.bottom == Island.bottom;
	if !Fixed {
		return Err(Blocked::CornerMoves);
	}
	match Others.iter().position(|O| reaches_other_island(Grown, *O, Margin)) {
		Some(I) => Err(Blocked::ReachesIsland(I)),
		None => Ok(Grown),
	}

}

pub fn content_rect(Grown: Rect, Panel: Rect, Corner: Corner) -> Rect {

	let Left = match Corner {
		Corner::BottomLeft => Grown.left,
		Corner::BottomRight => (Grown.right - Panel.width()).max(Grown.left),
	};
	Rect::from_xywh(Left, Panel.top, Panel.width(), Panel.height())

}

pub fn content_rect_full_width(Grown: Rect, Panel: Rect) -> Rect {
	Rect::from_xywh(Grown.left, Panel.top, Grown.width(), Panel.height())
}

pub fn content_rect_in(Grown: Rect, Panel: Rect, Corner: Corner, Fills: bool) -> Rect {

	let Spare = Grown.width() - Panel.width();
	if Fills && Spare > 0 && Spare * 4 <= Panel.width() {
		return content_rect_full_width(Grown, Panel);
	}
	content_rect(Grown, Panel, Corner)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
	pub open: Option<PanelId>,
	pub waiting: Option<PanelId>,
}

pub fn took_effect(Before: Seen, After: Seen, Asked: PanelId) -> bool {
	Before.open == Some(Asked) || Before.waiting == Some(Asked) || After.open == Some(Asked) || After.waiting == Some(Asked)
}

pub fn hands_keyboard_on(Waiting: bool, Opened: bool) -> bool {
	Waiting && Opened
}

#[derive(Clone, Debug, Default)]
pub struct CloseSeqs(Vec<(PanelId, u64)>);

impl CloseSeqs {
	pub fn bump(&mut self, Id: PanelId) -> u64 {
		match self.0.iter_mut().find(|E| E.0 == Id) {
			Some(E) => {
				E.1 += 1;
				E.1
			}
			None => {
				self.0.push((Id, 1));
				1
			}
		}
	}

	pub fn is_latest(&self, Id: PanelId, Mine: u64) -> bool {
		self.0.iter().find(|E| E.0 == Id).is_some_and(|E| E.1 == Mine)
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn a_glass_a_little_wider_than_the_panel_gives_the_panel_its_whole_width() {

		let Grown = Rect::from_xywh(2160, 900, 400, 540);
		let Panel = Rect::from_xywh(2200, 900, 360, 470);
		assert_eq!(content_rect_in(Grown, Panel, Corner::BottomRight, true), Rect::from_xywh(2160, 900, 400, 470));
		assert_eq!(content_rect_in(Rect::from_xywh(0, 0, 450, 500), Rect::from_xywh(90, 0, 360, 400), Corner::BottomRight, true).width(), 450);
		assert_eq!(content_rect_in(Rect::from_xywh(0, 0, 360, 500), Rect::from_xywh(0, 0, 360, 400), Corner::BottomRight, true), Rect::from_xywh(0, 0, 360, 400));
		assert_eq!(content_rect_in(Rect::from_xywh(0, 0, 272, 300), Rect::from_xywh(40, 0, 232, 230), Corner::BottomRight, false), Rect::from_xywh(40, 0, 232, 230));
		assert_eq!(content_rect_in(Rect::from_xywh(2160, 900, 400, 300), Rect::from_xywh(2400, 900, 160, 230), Corner::BottomRight, true), Rect::from_xywh(2400, 900, 160, 230));
		assert_eq!(content_rect_in(Rect::from_xywh(0, 900, 400, 300), Rect::from_xywh(0, 900, 160, 230), Corner::BottomLeft, true), Rect::from_xywh(0, 900, 160, 230));

	}

	#[test]
	fn the_control_centre_fills_its_grown_glass_at_each_monitor_scale() {

		let Cases = [(680, 1.25), (820, 1.25), (1088, 2.0), (1312, 2.0)];
		for (GlassWidth, Scale) in Cases {
			let PanelWidth = (360.0 * Scale) as i32;
			let Grown = Rect::from_xywh(1000, 700, GlassWidth, 600);
			let Panel = Rect::from_xywh(Grown.right - PanelWidth, 700, PanelWidth, 500);
			let Content = content_rect_full_width(Grown, Panel);
			assert_eq!(Content, Rect::from_xywh(Grown.left, Panel.top, GlassWidth, Panel.height()));
		}

	}

	use super::*;
	use crate::dock::grow::Spec;
	use crate::dock::layout::{self, Widths};
	use crate::dock::panel::{self, GAP, Side};
	use crate::dock::size::{self, DockSize};
	use crate::dock::tray_strip;

	const CC: PanelId = PanelId::CONTROL_CENTRE;
	const CAL: PanelId = PanelId("calendar");
	const NOTIF: PanelId = PanelId("notifications");
	const OVF: PanelId = PanelId("tray-overflow");

	fn st(open: Option<PanelId>, OpenGrown: bool, Leaving: Option<PanelId>, Waiting: Option<PanelId>) -> PressState {
		PressState { open, open_grown: OpenGrown, leaving: Leaving, waiting: Waiting }
	}

	#[test]
	fn a_press_on_the_open_panels_button_closes_it_whether_it_is_grown_or_not() {

		assert_eq!(press(&st(Some(CC), true, None, None), CC), Press::Close);
		assert_eq!(press(&st(Some(CC), false, None, None), CC), Press::Close);

	}

	#[test]
	fn a_press_on_another_button_hands_over_to_that_panel() {

		assert_eq!(press(&st(Some(CC), true, None, None), CAL), Press::CloseThenOpen);
		assert_eq!(press(&st(Some(OVF), true, None, None), NOTIF), Press::CloseThenOpen);
		assert_eq!(press(&st(Some(CC), false, None, None), CAL), Press::SwitchNow);

	}

	#[test]
	fn with_nothing_open_a_press_opens() {

		assert_eq!(press(&st(None, false, None, None), CC), Press::OpenNow);
		assert_eq!(press(&st(None, false, None, None), OVF), Press::OpenNow);

	}

	#[test]
	fn a_press_while_a_panel_shrinks_waits_for_it_or_turns_it_round() {

		assert_eq!(press(&st(None, false, Some(CC), None), CAL), Press::OpenWhenHome);
		assert_eq!(press(&st(None, false, Some(CC), None), CC), Press::OpenNow);
		assert_eq!(press(&st(None, false, Some(CC), Some(CAL)), NOTIF), Press::OpenWhenHome);
		assert_eq!(press(&st(None, false, Some(CC), Some(CAL)), CAL), Press::Withdraw);
		assert_eq!(press(&st(None, false, Some(CC), Some(CAL)), CC), Press::OpenNow);

	}

	#[test]
	fn a_hand_over_in_progress_withdraws_with_one_more_press_on_the_same_button() {

		let First = press(&st(Some(CC), true, None, None), CAL);
		assert_eq!(First, Press::CloseThenOpen);
		assert_eq!(press(&st(None, false, Some(CC), Some(CAL)), CAL), Press::Withdraw);

	}

	fn screen(Width: i32, Height: i32, Dpi: f32, Factor: f32, RightW: f32) -> (Rect, layout::Islands, f32) {

		let Work = Rect::new(0, 0, Width, Height - (48.0 * Dpi).round() as i32);
		let Unit = size::unit(Dpi, Factor);
		(Work, layout::islands(Work, Unit, Widths { left: 330.0, middle: 600.0, right: RightW }), Unit)

	}

	fn panel_sizes() -> Vec<(&'static str, (f32, f32))> {

		let mut V = vec![];
		for H in [120.0, 480.0, 900.0] {
			V.push(("control centre", (360.0, H)));
			V.push(("calendar", (340.0, H)));
			V.push(("notifications", (380.0, H)));
		}
		for N in [0, 1, 3, 6, 14] {
			V.push(("overflow", tray_strip::ovf_size(N)));
		}
		V

	}

	const RIGHT_WIDTHS: [f32; 4] = [207.0, 250.0, 320.0, 420.0];

	#[test]
	fn the_grown_rectangle_of_each_panel_holds_the_island_and_the_content_and_keeps_the_bottom_right_corner() {
		for Dpi in [1.0, 1.25, 1.5] {
			for F in DockSize::ALL.map(DockSize::factor) {
				for Rw in RIGHT_WIDTHS {
					let (Work, Isl, Unit) = screen(2560, 1440, Dpi, F, Rw);
					for (Name, Size) in panel_sizes() {
						let PanelRect = panel::place(Isl.right, Size, Dpi, Side::Right, Work);
						let Ctx = format!("{Name} {Size:?} at {Dpi} {F} {Rw}");
						let Grown = match grown_if_clear(Isl.right, PanelRect, Corner::BottomRight, &[Isl.left, Isl.middle], layout::px(GAP, Dpi)) {
							Ok(G) => G,
							Err(Blocked::ReachesIsland(_)) => continue,
							Err(E) => panic!("{Ctx}: {E:?}"),
						};
						assert!(Grown.covers(&Isl.right) && Grown.covers(&PanelRect), "{Ctx}");
						assert_eq!(Grown.right, Isl.right.right, "{Ctx}: the right edge is the island's");
						assert_eq!(Grown.bottom, Isl.right.bottom, "{Ctx}: the bottom edge is the island's");
						assert_eq!(Grown.top, PanelRect.top, "{Ctx}");
						assert_eq!(Grown.width(), PanelRect.width().max(Isl.right.width()), "{Ctx}");
						assert_eq!(Grown.height(), PanelRect.height() + layout::px(GAP, Dpi) + Isl.right.height(), "{Ctx}: the gap is inside the glass");
						let Spec = Spec::new(Isl.right, PanelRect, Corner::BottomRight, layout::radius() * Unit, 8.0 * Dpi);
						assert!(Spec.corner_is_fixed(), "{Ctx}");
						assert_eq!(Spec.grown, Grown, "{Ctx}");
						assert!(!reaches_other_island(Grown, Isl.left, layout::px(GAP, Dpi)) && !reaches_other_island(Grown, Isl.middle, layout::px(GAP, Dpi)), "{Ctx}");
						let C = content_rect(Grown, PanelRect, Corner::BottomRight);
						assert!(Grown.covers(&C) && C.bottom <= Isl.right.top - layout::px(GAP, Dpi), "{Ctx}");
						assert_eq!((C.width(), C.height(), C.top), (PanelRect.width(), PanelRect.height(), PanelRect.top), "{Ctx}");
						assert_eq!(C.right, Grown.right, "{Ctx}: lined up with the island's right edge, where the ordinary panel stands");
						assert_eq!(C, PanelRect, "{Ctx}: the same place as with the setting off");
						if PanelRect.width() >= Isl.right.width() {
							assert_eq!(C, PanelRect, "{Ctx}: a panel as wide as the glass is where it always was");
						}
					}
				}
			}
		}
	}

	#[test]
	fn a_growth_that_would_reach_the_middle_island_does_not_happen_and_never_falls_through() {

		let mut GrownCount = 0;
		let mut BlockedCount = 0;
		for (W, H) in [(1366, 768), (1600, 900), (1920, 1080), (2560, 1440), (3440, 1440), (3840, 2160)] {
			for Dpi in [1.0, 1.25, 1.5] {
				for F in DockSize::ALL.map(DockSize::factor) {
					for Rw in RIGHT_WIDTHS {
						let (Work, Isl, _) = screen(W, H, Dpi, F, Rw);
						let Margin = layout::px(GAP, Dpi);
						for (Name, Size) in panel_sizes() {
							let PanelRect = panel::place(Isl.right, Size, Dpi, Side::Right, Work);
							match grown_if_clear(Isl.right, PanelRect, Corner::BottomRight, &[Isl.left, Isl.middle], Margin) {
								Ok(Grown) => {
									GrownCount += 1;
									for O in [Isl.left, Isl.middle] {
										assert!(!reaches_other_island(Grown, O, Margin), "{Name} {W}x{H} at {Dpi} {F} {Rw}");
									}
								}
								Err(Blocked::ReachesIsland(I)) => {
									BlockedCount += 1;
									let Other = [Isl.left, Isl.middle][I];
									let Grown = grown_rect(Isl.right, PanelRect);
									assert!(reaches_other_island(Grown, Other, Margin), "{Name} {W}x{H} at {Dpi} {F} {Rw}");
								}
								Err(Blocked::CornerMoves) => {
									BlockedCount += 1;
									assert!(PanelRect.right != Isl.right.right || PanelRect.bottom > Isl.right.top, "{Name} {W}x{H}: the corner moved for no reason");
								}
							}
						}
					}
				}
			}
		}
		assert!(GrownCount > 0 && BlockedCount > 0, "both verdicts happen across these screens: {GrownCount} grow, {BlockedCount} do not");

	}

	#[test]
	fn on_the_users_screen_every_panel_grows_at_100_percent_at_every_dock_size_and_tray_width() {

		for F in DockSize::ALL.map(DockSize::factor) {
			for Rw in RIGHT_WIDTHS {
				let (Work, Isl, _) = screen(2560, 1440, 1.0, F, Rw);
				for (Name, Size) in panel_sizes() {
					let PanelRect = panel::place(Isl.right, Size, 1.0, Side::Right, Work);
					assert!(grown_if_clear(Isl.right, PanelRect, Corner::BottomRight, &[Isl.left, Isl.middle], layout::px(GAP, 1.0)).is_ok(), "{Name} {Size:?} {F} {Rw}");
				}
			}
		}
		for Dpi in [1.25, 1.5] {
			for F in [0.85, 1.0] {
				let (Work, Isl, _) = screen(2560, 1440, Dpi, F, 207.0);
				for (Name, Size) in panel_sizes() {
					let PanelRect = panel::place(Isl.right, Size, Dpi, Side::Right, Work);
					assert!(grown_if_clear(Isl.right, PanelRect, Corner::BottomRight, &[Isl.left, Isl.middle], layout::px(GAP, Dpi)).is_ok(), "{Name} {Size:?} {Dpi} {F}");
				}
			}
		}

	}

	#[test]
	fn the_numbers_of_the_control_centre_at_100_percent_on_the_users_screen() {

		let (Work, Isl, _) = screen(2560, 1440, 1.0, 1.0, 330.0);
		assert_eq!(Isl.right, Rect::new(2218, 1340, 2548, 1388));
		let PanelRect = panel::place(Isl.right, (360.0, 400.0), 1.0, Side::Right, Work);
		assert_eq!(PanelRect, Rect::new(2188, 932, 2548, 1332));
		let Grown = grown_if_clear(Isl.right, PanelRect, Corner::BottomRight, &[Isl.left, Isl.middle], 8).unwrap();
		assert_eq!(Grown, Rect::new(2188, 932, 2548, 1388), "the panel's top to the island's bottom; the island's 330 wide row stands in its bottom right");
		let Spec = Spec::new(Isl.right, PanelRect, Corner::BottomRight, 24.0, 8.0);
		assert_eq!(Spec.at(0.0).rect, [2218.0, 1340.0, 330.0, 48.0]);
		assert_eq!(Spec.at(1.0).rect, [2188.0, 932.0, 360.0, 456.0]);
		for I in 0..=100 {
			let [X, Y, W, H] = Spec.at(I as f32 / 100.0).rect;
			assert_eq!((X + W, Y + H), (2548.0, 1388.0));
		}

	}

	#[test]
	#[ignore]
	fn probe_the_grown_rectangles_on_a_2560_by_1440_monitor() {
		for Dpi in [1.0, 1.25, 1.5] {
			for (Dname, F) in [("Kucuk", 0.85), ("Orta", 1.0), ("Buyuk", 1.2), ("CokBuyuk", 1.4)] {
				let (Work, Isl, _) = screen(2560, 1440, Dpi, F, 207.0);
				let Margin = layout::px(GAP, Dpi);
				println!("-- {}% {Dname}: right island {:?} (w {}), middle {:?}", (Dpi * 100.0) as i32, Isl.right, Isl.right.width(), Isl.middle);
				for (Name, Size) in [("control centre", (360.0, 420.0)), ("calendar", (340.0, 440.0)), ("notifications", (380.0, 600.0)), ("overflow x3", tray_strip::ovf_size(3))] {
					let PanelRect = panel::place(Isl.right, Size, Dpi, Side::Right, Work);
					match grown_if_clear(Isl.right, PanelRect, Corner::BottomRight, &[Isl.left, Isl.middle], Margin) {
						Ok(G) => {
							let C = content_rect(G, PanelRect, Corner::BottomRight);
							println!("   {Name:15} grows: glass {:?} ({}x{}), content {:?}, gap to the middle island {}", G, G.width(), G.height(), C, G.left - Isl.middle.right);
						}
						Err(E) => println!("   {Name:15} opens the ordinary way: {E:?}"),
					}
				}
			}
		}
	}

	#[test]
	fn a_panel_pushed_off_the_islands_edge_does_not_grow() {

		let Island = Rect::new(60, 700, 300, 748);
		let PanelRect = Rect::new(0, 300, 360, 692);
		assert_eq!(grown_if_clear(Island, PanelRect, Corner::BottomRight, &[], 8), Err(Blocked::CornerMoves));
		let Lined = Rect::new(-60, 300, 300, 692);
		assert!(grown_if_clear(Island, Lined, Corner::BottomRight, &[], 8).is_ok());
		assert!(grown_if_clear(Island, Lined, Corner::BottomRight, &[Rect::default()], 8).is_ok());

	}

	#[test]
	fn the_narrow_overflow_panel_stays_where_it_stands_with_the_setting_off() {

		let Grown = Rect::new(2218, 900, 2548, 1382);
		let PanelRect = Rect::new(2412, 900, 2548, 1326);
		assert_eq!(content_rect(Grown, PanelRect, Corner::BottomRight), PanelRect);
		assert_eq!(content_rect(Grown, Rect::new(2218, 900, 2548, 1326), Corner::BottomRight), Rect::new(2218, 900, 2548, 1326));
		let Left = Rect::new(12, 900, 342, 1382);
		assert_eq!(content_rect(Left, Rect::new(12, 900, 148, 1326), Corner::BottomLeft), Rect::new(12, 900, 148, 1326));

	}

	const START: PanelId = PanelId::START;

	fn seen(open: Option<PanelId>, Waiting: Option<PanelId>) -> Seen {
		Seen { open, waiting: Waiting }
	}

	fn apply(S: &PressState, Asked: PanelId, Opens: bool) -> Seen {
		match press(S, Asked) {
			Press::OpenNow | Press::SwitchNow => seen(Opens.then_some(Asked), None),
			Press::Close => seen(None, None),
			Press::CloseThenOpen | Press::OpenWhenHome => seen(None, Some(Asked)),
			Press::Withdraw => seen(S.open, None),
		}
	}

	#[test]
	fn a_press_that_only_queues_or_takes_back_a_queued_panel_counts_as_taking_effect() {

		let S = st(Some(CC), true, None, None);
		assert!(took_effect(seen(Some(CC), None), apply(&S, START, true), START));
		let S = st(None, false, Some(CC), None);
		assert!(took_effect(seen(None, None), apply(&S, START, true), START));
		let S = st(None, false, Some(CC), Some(START));
		assert!(took_effect(seen(None, Some(START)), apply(&S, START, true), START));
		let S = st(Some(START), true, None, None);
		assert!(took_effect(seen(Some(START), None), apply(&S, START, true), START));
		let S = st(None, false, None, None);
		assert!(took_effect(seen(None, None), apply(&S, START, true), START));
		assert!(!took_effect(seen(None, None), apply(&S, START, false), START));
		assert!(!took_effect(seen(Some(CC), None), seen(Some(CC), None), START));

	}

	#[test]
	fn the_keyboard_is_handed_on_only_to_a_panel_that_really_opened() {

		assert!(hands_keyboard_on(true, true));
		assert!(!hands_keyboard_on(true, false), "the waiting panel could not open: the closing one gives the keyboard back");
		assert!(!hands_keyboard_on(false, false));
		assert!(!hands_keyboard_on(false, true));

	}

	#[test]
	fn an_earlier_closing_task_leaves_the_hiding_to_a_later_close_of_the_same_panel() {

		let mut C = CloseSeqs::default();
		let First = C.bump(CC);
		assert!(C.is_latest(CC, First));
		let Second = C.bump(CC);
		assert!(!C.is_latest(CC, First));
		assert!(C.is_latest(CC, Second));
		let Other = C.bump(CAL);
		assert!(C.is_latest(CC, Second) && C.is_latest(CAL, Other));
		assert!(!CloseSeqs::default().is_latest(OVF, 1));

	}

	#[test]
	fn a_middle_island_that_widens_while_the_panel_is_open_blocks_the_glass_on_the_next_check() {

		let (Work, Narrow, _) = screen(1920, 1080, 1.0, 1.0, 207.0);
		let PanelRect = panel::place(Narrow.right, (340.0, 440.0), 1.0, Side::Right, Work);
		let Margin = layout::px(GAP, 1.0);
		assert!(grown_if_clear(Narrow.right, PanelRect, Corner::BottomRight, &[Narrow.left, Narrow.middle], Margin).is_ok());
		let Wide = layout::islands(Work, size::unit(1.0, 1.0), Widths { left: 330.0, middle: 1300.0, right: 207.0 });
		assert!(matches!(grown_if_clear(Wide.right, PanelRect, Corner::BottomRight, &[Wide.left, Wide.middle], Margin), Err(Blocked::ReachesIsland(1))));

	}
}

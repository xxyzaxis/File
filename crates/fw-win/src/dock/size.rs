#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DockSize {
	Small,
	#[default]
	Medium,
	Large,
	XLarge,
}

impl DockSize {
	pub const ALL: [DockSize; 4] = [DockSize::Small, DockSize::Medium, DockSize::Large, DockSize::XLarge];

	pub const fn factor(self) -> f32 {
		match self {
			DockSize::Small => 0.85,
			DockSize::Medium => 1.0,
			DockSize::Large => 1.2,
			DockSize::XLarge => 1.4,
		}
	}
}

pub fn sane(Factor: f32) -> f32 {
	if Factor.is_finite() && Factor > 0.0 { Factor.clamp(0.5, 3.0) } else { 1.0 }
}

pub fn unit(DpiScale: f32, Factor: f32) -> f32 {

	let Dpi = if DpiScale.is_finite() && DpiScale > 0.0 { DpiScale } else { 1.0 };
	Dpi * sane(Factor)

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dock::hover::{Slot, slot_spans};
	use crate::dock::layout::{self, ICON_GAP, ICON_REST, MIDDLE_HEIGHT, MIN_GAP, Rect, SIDE_HEIGHT, Widths, px};
	use crate::dock::{magnify, tray_strip};

	const SIZES: [(DockSize, f32); 4] = [(DockSize::Small, 0.85), (DockSize::Medium, 1.0), (DockSize::Large, 1.2), (DockSize::XLarge, 1.4)];
	const W: Widths = Widths { left: 330.0, middle: 600.0, right: 280.0 };

	#[test]
	fn the_four_sizes_and_the_default() {

		for (Size, Factor) in SIZES {
			assert_eq!(Size.factor(), Factor);
		}
		assert_eq!(DockSize::default(), DockSize::Medium);
		assert_eq!(DockSize::ALL.map(DockSize::factor), [0.85, 1.0, 1.2, 1.4]);

	}

	#[test]
	fn the_default_size_leaves_the_monitors_scale_exactly_as_it_is() {
		for Dpi in [1.0f32, 1.25, 1.5, 1.75, 2.0, 3.0] {
			assert_eq!(unit(Dpi, DockSize::Medium.factor()), Dpi);
		}
	}

	#[test]
	fn nonsense_reads_as_the_default() {

		assert_eq!(sane(f32::NAN), 1.0);
		assert_eq!(sane(0.0), 1.0);
		assert_eq!(sane(-2.0), 1.0);
		assert_eq!(sane(f32::INFINITY), 1.0);
		assert_eq!(sane(0.1), 0.5);
		assert_eq!(sane(9.0), 3.0);
		assert_eq!(unit(0.0, 1.2), 1.2);
		assert_eq!(unit(f32::NAN, 1.0), 1.0);

	}

	#[test]
	fn the_islands_are_as_high_as_their_size_says_at_every_monitor_scale() {

		for Dpi in [1.0f32, 1.5, 2.0] {
			for (Size, Factor) in SIZES {
				let U = unit(Dpi, Factor);
				let I = layout::islands(Rect::new(0, 0, 6000, 1392), U, W);
				assert_eq!(I.middle.height(), px(MIDDLE_HEIGHT, U), "{Size:?} at {Dpi}");
				assert_eq!(I.left.height(), px(SIDE_HEIGHT, U));
				assert_eq!(I.right.height(), I.left.height());
				let Bottom = 1392 - px(layout::MARGIN_BOTTOM, U);
				assert_eq!((I.left.bottom, I.middle.bottom, I.right.bottom), (Bottom, Bottom, Bottom));
				assert_eq!((I.left.width(), I.right.width(), I.middle.width()), (px(330.0, U), px(280.0, U), px(600.0, U)));
			}
		}
		let Heights: Vec<(i32, i32)> = SIZES
			.iter()
			.map(|&(_, F)| {
				let I = layout::islands(Rect::new(0, 0, 1920, 1032), unit(1.0, F), W);
				(I.middle.height(), I.left.height())
			})
			.collect();
		assert_eq!(Heights, vec![(61, 41), (72, 48), (86, 58), (101, 67)]);

	}

	#[test]
	fn the_default_size_is_the_dock_as_it_was() {

		let Work = Rect::new(0, 0, 1920, 1032);
		let I = layout::islands(Work, unit(1.0, 1.0), W);
		assert_eq!(I.left, Rect::new(12, 1032 - 4 - 48, 12 + 330, 1032 - 4));
		assert_eq!(I.middle, Rect::new(660, 1032 - 4 - 72, 1260, 1032 - 4));
		assert_eq!(layout::reserved_thickness(unit(1.0, 1.0)), 80);
		let P = layout::placements(&I, Rect::new(0, 0, 1920, 1080), unit(1.0, 1.0), false);
		assert_eq!(P.middle.margins(), [44, 34, 44, 4]);
		assert_eq!(layout::growth_room(&I, unit(1.0, 1.0)), 40);

	}

	#[test]
	fn the_cell_pitch_and_the_rest_centre_of_each_icon_follow_the_size() {

		let Slots = [Slot::Icon, Slot::Icon, Slot::Separator, Slot::Icon, Slot::Icon, Slot::Icon];
		let Sizes = [ICON_REST; 5];
		let Spans = slot_spans(&Slots, &Sizes);
		for (Size, Factor) in SIZES {
			let U = unit(1.0, Factor);
			let GlassLeft = 500;
			let Pitch = (Spans[1].0 - Spans[0].0) * U;
			assert!((Pitch - (ICON_REST + ICON_GAP) * Factor).abs() < 1e-3, "{Size:?}: {Pitch}");
			let Centres: Vec<f32> = Spans.iter().map(|&(X, w)| GlassLeft as f32 + (X + w / 2.0) * U).collect();
			let (First, Fourth, PitchPx) = match Size {
				DockSize::Small => (528.9, 630.05, 45.9),
				DockSize::Medium => (534.0, 653.0, 54.0),
				DockSize::Large => (540.8, 683.6, 64.8),
				DockSize::XLarge => (547.6, 714.2, 75.6),
			};
			assert!((Centres[0] - First).abs() < 0.01, "{Size:?}: {}", Centres[0]);
			assert!((Centres[3] - Fourth).abs() < 0.01, "{Size:?}: {}", Centres[3]);
			assert!((Pitch - PitchPx).abs() < 0.01, "{Size:?}: {Pitch}");
			assert!((magnify::REACH - 2.5 * 54.0).abs() < 1e-3);
		}

	}

	#[test]
	fn the_growth_room_and_the_windows_follow_the_size() {
		for (Size, Factor) in SIZES {
			let U = unit(1.0, Factor);
			let I = layout::islands(Rect::new(0, 0, 3000, 1032), U, W);
			let (Room, Margins) = match Size {
				DockSize::Small => (34, [37, 29, 37, 3]),
				DockSize::Medium => (40, [44, 34, 44, 4]),
				DockSize::Large => (48, [53, 41, 53, 5]),
				DockSize::XLarge => (56, [62, 48, 62, 6]),
			};
			assert_eq!(layout::growth_room(&I, U), Room, "{Size:?}: plenty of room is what the window reserves");
			let P = layout::placements(&I, Rect::new(0, 0, 3000, 1080), U, false);
			assert_eq!(P.middle.margins(), Margins, "{Size:?}");
			let Five = vec![Slot::Icon; 5];
			let Rest5 = slot_spans(&Five, &[ICON_REST; 5]);
			let W5 = magnify::natural_width(&Five, &[ICON_REST; 5]);
			let F5 = magnify::frame(&Five, &Rest5, W5, Rest5[2].0 + Rest5[2].1 / 2.0, 1.0, magnify::Strength::Full, W5 + 1000.0);
			let Biggest = F5.spans.iter().map(|S| S.1).fold(0.0f32, f32::max);
			assert!(Biggest > ICON_REST * 1.5, "the bell really grows the middle icon: {Biggest}");
			let OverPx = (12.0 + Biggest - MIDDLE_HEIGHT) * U;
			assert!(OverPx > 0.0 && OverPx <= px(layout::HEADROOM, U) as f32 + 1.0, "{Size:?}: {OverPx} px over the glass, the headroom is {}", Margins[1]);
			let Slots = vec![Slot::Icon; 30];
			let Rest = slot_spans(&Slots, &[ICON_REST; 30]);
			let RestW = magnify::natural_width(&Slots, &[ICON_REST; 30]);
			let mut Worst: f32 = 0.0;
			let mut Pointer = 0.0;
			while Pointer < RestW {
				let F = magnify::frame(&Slots, &Rest, RestW, Pointer, 1.0, magnify::Strength::Full, RestW + 1000.0);
				Worst = Worst.max(F.width - RestW);
				Pointer += 3.1;
			}
			assert!(Worst * U / 2.0 <= px(layout::MIDDLE_RESERVE, U) as f32 + 1.0, "{Size:?}: each side needs {} device px, the window keeps {}", Worst * U / 2.0, px(layout::MIDDLE_RESERVE, U));
			assert_eq!(layout::reserved_thickness(U), px(layout::reserved_height(), U));
		}
	}

	#[test]
	fn the_island_widths_for_a_count_of_icons() {

		for (_, Factor) in SIZES {
			let U = unit(1.0, Factor);
			for Icons in [0usize, 1, 5, 12] {
				let Units = layout::middle_width(&vec![ICON_REST; Icons], 1);
				let I = layout::islands(Rect::new(0, 0, 3840, 2100), U, Widths { left: 330.0, middle: Units, right: 280.0 });
				assert_eq!(I.middle.width(), px(Units, U), "{Icons} icons at {Factor}");
			}
		}
		assert_eq!(layout::middle_width(&[44.0; 12], 1), 24.0 + 528.0 + 1.0 + 12.0 * 10.0);

	}

	#[test]
	fn nothing_overlaps_on_a_1366_screen_at_any_size() {

		let Work = Rect::new(0, 0, 1366, 720);
		let WidestRight = 280.0 + tray_strip::MAX_STRIP_W.min(1366.0 * 0.25) + 2.0 * tray_strip::SEP_GAP + tray_strip::SEP_W;
		for (Size, Factor) in SIZES {
			let U = unit(1.0, Factor);
			for Middle in [layout::middle_width(&[44.0; 4], 1), layout::middle_width(&[44.0; 14], 1)] {
				for Right in [280.0, WidestRight] {
					let I = layout::islands(Work, U, Widths { left: 330.0 + 58.0, middle: Middle, right: Right });
					assert!(I.left.right + px(MIN_GAP, U) <= I.middle.left || I.middle.width() == 0, "{Size:?}: left {I:?}");
					assert!(I.middle.right + px(MIN_GAP, U) <= I.right.left || I.middle.width() == 0, "{Size:?}: right {I:?}");
					assert!(I.left.right <= I.right.left, "{Size:?}: the side islands meet: {I:?}");
					assert!(Work.covers(&I.left) && Work.covers(&I.right) && Work.covers(&I.middle), "{Size:?}: inside the screen");
					let Room = layout::growth_room(&I, U);
					assert!(I.middle.left - Room >= I.left.right + px(MIN_GAP, U) || Room == 0, "{Size:?}");
					assert!(I.middle.right + Room <= I.right.left - px(MIN_GAP, U) || Room == 0, "{Size:?}");
				}
			}
		}
		let U = unit(1.0, DockSize::Small.factor());
		let I = layout::islands(Work, U, Widths { left: 388.0, middle: layout::middle_width(&[44.0; 14], 1), right: WidestRight });
		assert!(I.middle.width() > 0, "{I:?}");

	}

	#[test]
	fn the_tray_strip_cells_are_the_size_too() {

		let Glass = Rect::new(1000, 900, 1300, 1000);
		for (Size, Factor) in SIZES {
			let U = unit(1.0, Factor);
			let Cell = tray_strip::cell_rect(Glass, U, 2);
			assert_eq!(Cell.width(), px(tray_strip::CELL, U), "{Size:?}");
			assert_eq!(Cell.left, Glass.left + px(tray_strip::SIDE_PAD, U) + 2 * px(tray_strip::CELL, U));
			assert_eq!(Cell.top, Glass.top + (Glass.height() - Cell.height()) / 2);
		}

	}
}

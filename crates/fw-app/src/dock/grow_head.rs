use fw_win::dock::layout::Rect;
use fw_win::dock::startpage as page;

use super::plan;

pub const HEAD_H: f32 = page::TOP_PAD + page::SEARCH_H;
pub const AVATAR: f32 = 28.0;
pub const NAME_TEXT: f32 = 14.0;
pub const NAME_GAP: f32 = 12.0;
pub const BUTTON: f32 = 36.0;
pub const ICON: f32 = 18.0;
pub const BUTTON_RADIUS: f32 = 8.0;
pub const BUTTONS_GAP: f32 = 8.0;
pub const MENU_GAP: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Head {
	pub width: f32,
	pub height: f32,
	pub line_y: f32,
	pub centre: f32,
	pub side: f32,
	pub avatar: f32,
	pub name_gap: f32,
	pub name_text: f32,
	pub button: f32,
	pub icon: f32,
	pub button_radius: f32,
	pub buttons_gap: f32,
	pub menu_gap: f32,
}

impl Head {
	pub fn power_menu_top(&self) -> f32 {
		self.centre + self.button / 2.0 + self.menu_gap
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
	pub head: Head,
	pub content: [f32; 4],
	pub row_top: f32,
	pub row_height: f32,
	pub field: [f32; 4],
	pub field_k: f32,
	pub field_wide: f32,
}

impl Layout {
	pub fn field_width(&self, U: f32) -> f32 {
		self.field[2] + (self.field_wide - self.field[2]) * U.clamp(0.0, 1.0)
	}
}

pub fn weather_alpha(U: f32) -> f32 {
	(1.0 - U / 0.2).clamp(0.0, 1.0)
}

pub fn layout(Island: Rect, Panel: Rect, Grown: Rect, Unit: f32, Scale: f32, PinsRoom: f32) -> Layout {
	layout_with_field(Island, Panel, Grown, Unit, Scale, PinsRoom, plan::SEARCH_W)
}

pub fn layout_with_field(Island: Rect, Panel: Rect, Grown: Rect, Unit: f32, Scale: f32, PinsRoom: f32, FieldUnits: f32) -> Layout {

	let S = if Scale > 0.0 { Scale } else { 1.0 };
	let K = Unit / S;
	let Width = Grown.width() as f32 / S;
	let RowTop = (Island.top - Grown.top) as f32 / S;
	let RowHeight = Island.height() as f32 / S;
	let ContentTop = HEAD_H + page::SECTION_GAP;
	let ContentBottom = ((Panel.bottom - Grown.top) as f32 / S).max(ContentTop);
	let FieldH = plan::SEARCH_H * K;
	let FieldX = (Island.left - Grown.left) as f32 / S + plan::SEARCH_LEFT * K;
	let FieldW = FieldUnits * K;
	let RowRight = if PinsRoom > 0.0 {
		(Island.left - Grown.left) as f32 / S + Island.width() as f32 / S - (plan::SIDE_PAD + PinsRoom) * K
	} else {
		Width - plan::SIDE_PAD * K
	};
	let (FieldX, FieldW, FieldWide) = if PinsRoom > 0.0 && RowRight - FieldX < FieldW {
		let AfterX = (Island.right - Grown.left) as f32 / S;
		let AfterW = (Width - plan::SIDE_PAD * K - AfterX).max(0.0);
		if AfterW >= 80.0 * K {
			(AfterX, AfterW.min(FieldW), AfterW)
		} else {
			(FieldX, FieldW, (RowRight - FieldX).max(FieldW))
		}
	} else {
		(FieldX, FieldW, (RowRight - FieldX).max(FieldW))
	};
	Layout {
		head: Head {
			width: Width,
			height: HEAD_H,
			line_y: HEAD_H - page::DIVIDER_H,
			centre: (HEAD_H - page::DIVIDER_H) / 2.0,
			side: page::SIDE_PAD,
			avatar: AVATAR,
			name_gap: NAME_GAP,
			name_text: NAME_TEXT,
			button: BUTTON,
			icon: ICON,
			button_radius: BUTTON_RADIUS,
			buttons_gap: BUTTONS_GAP,
			menu_gap: MENU_GAP,
		},
		content: [0.0, ContentTop, Width, ContentBottom - ContentTop],
		row_top: RowTop,
		row_height: RowHeight,
		field: [FieldX, RowTop + (RowHeight - FieldH) / 2.0, FieldW, FieldH],
		field_k: K,
		field_wide: FieldWide,
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_field_widens_with_the_glass_and_the_weather_makes_room() {

		for (Dpi, Factor) in [(1.0, 1.0), (1.0, 0.75), (1.5, 1.0), (1.0, 1.5)] {
			let (Island, PanelRect, Grown, Unit) = setup(Dpi, Factor, 330.0);
			let L = layout(Island, PanelRect, Grown, Unit, Dpi, 0.0);
			let K = L.field_k;
			assert_eq!(L.field_width(0.0), L.field[2], "closed: the island's own field");
			assert!((L.field_width(1.0) - L.field_wide).abs() < 0.01);
			assert!((L.field[0] + L.field_wide + plan::SIDE_PAD * K - Grown.width() as f32 / Dpi).abs() < 0.01, "open: up to the row's padding");
			assert!(L.field_wide > L.field[2] + 100.0, "the panel is much wider than the island's field");
			let Mid = L.field_width(0.5);
			assert!(Mid > L.field[2] && Mid < L.field_wide);
			assert_eq!(L.field_width(7.0), L.field_wide);
			assert_eq!(L.field_width(-1.0), L.field[2]);
		}
		assert_eq!(weather_alpha(0.0), 1.0);
		assert_eq!(weather_alpha(0.2), 0.0);
		assert_eq!(weather_alpha(1.0), 0.0);
		assert!(weather_alpha(0.1) > 0.4 && weather_alpha(0.1) < 0.6);

	}

	#[test]
	fn the_field_stops_before_the_launchers_when_the_island_has_them() {

		let (Island, PanelRect, Grown, Unit) = setup(1.0, 1.0, 500.0);
		let Open = layout(Island, PanelRect, Grown, Unit, 1.0, 0.0);
		let PinsRoom = 96.0;
		let L = layout(Island, PanelRect, Grown, Unit, 1.0, PinsRoom);
		let K = L.field_k;
		let LaunchersLeft = (Island.left - Grown.left) as f32 + Island.width() as f32 - (plan::SIDE_PAD + PinsRoom) * K;
		assert!((L.field[0] + L.field_wide - LaunchersLeft).abs() < 0.01);
		assert!(L.field_wide < Open.field_wide, "the field stops before the launchers");
		assert!(L.field_wide >= L.field[2], "never narrower than the island's own field");
		assert_eq!(L.field_width(0.0), L.field[2]);
		assert_eq!(L.field_width(1.0), L.field_wide);

	}
	#[test]
	fn a_button_search_widens_only_up_to_the_launchers() {

		let (Island, PanelRect, Grown, Unit) = setup(1.0, 1.0, plan::SEARCH_LEFT + plan::SEARCH_BUTTON + 70.0 + 96.0 + plan::SIDE_PAD);
		let PinsRoom = 96.0;
		let L = layout_with_field(Island, PanelRect, Grown, Unit, 1.0, PinsRoom, plan::SEARCH_BUTTON);
		let K = L.field_k;
		let LaunchersLeft = (Island.left - Grown.left) as f32 + Island.width() as f32 - (plan::SIDE_PAD + PinsRoom) * K;
		assert!((L.field[2] - plan::SEARCH_BUTTON * K).abs() < 0.01, "closed: the button's own size");
		assert!(L.field[0] + L.field_wide <= LaunchersLeft + 0.01, "open: stops before the launchers");
		assert!(L.field_wide > L.field[2], "it still widens over the weather");

	}

	#[test]
	fn narrow_left_island_with_pins_places_search_field_after_island() {

		let (Island, PanelRect, Grown, Unit) = setup(1.0, 1.0, 220.0);
		let PinsRoom = 156.0;
		let L = layout(Island, PanelRect, Grown, Unit, 1.0, PinsRoom);
		let IslandRight = (Island.right - Grown.left) as f32;
		assert!(
			L.field[0] >= IslandRight - 0.01,
			"narrow island search field {} must start at or after island right {}",
			L.field[0],
			IslandRight
		);
		assert!(L.field_wide > L.field[2] || (L.field[0] + L.field_wide + plan::SIDE_PAD * L.field_k - Grown.width() as f32).abs() < 0.01);

	}

	use fw_win::dock::grow::{self, Corner, Spec};
	use fw_win::dock::layout::{self, Widths};
	use fw_win::dock::panel::{self, Side};
	use fw_win::dock::size::{self, DockSize};

	fn setup(Dpi: f32, Factor: f32, LeftWidth: f32) -> (Rect, Rect, Rect, f32) {

		let Work = Rect::new(0, 0, 2560, 1440 - (48.0 * Dpi).round() as i32);
		let Unit = size::unit(Dpi, Factor);
		let Isl = layout::islands(Work, Unit, Widths { left: LeftWidth, middle: 600.0, right: 280.0 });
		let H = grow::height_without_own_row(page::PANEL_MAX_H);
		let PanelRect = panel::place(Isl.left, (page::PANEL_W, H), Dpi, Side::Left, Work);
		let Spec = Spec::new(Isl.left, PanelRect, Corner::BottomLeft, 24.0 * Unit, 8.0 * Dpi);
		(Isl.left, PanelRect, Spec.grown, Unit)

	}

	const DPIS: [f32; 3] = [1.0, 1.25, 1.5];

	#[test]
	fn on_the_users_screen_at_100_percent_the_header_the_content_and_the_row_stand_so() {

		let (Island, PanelRect, Grown, Unit) = setup(1.0, 1.0, 330.0);
		assert_eq!(Island, Rect::new(12, 1340, 342, 1388));
		assert_eq!(Grown, Rect::new(12, 677, 654, 1388));
		assert_eq!(PanelRect, Rect::new(12, 677, 654, 1332));
		let L = layout(Island, PanelRect, Grown, Unit, 1.0, 0.0);
		assert_eq!(L.head.width, 642.0);
		assert_eq!((L.head.height, L.head.line_y, L.head.centre), (60.0, 59.0, 29.5));
		assert_eq!(L.content, [0.0, 84.0, 642.0, 655.0 - 84.0]);
		assert_eq!((L.row_top, L.row_height), (663.0, 48.0));
		assert_eq!(L.row_top + L.row_height, 711.0);
		assert_eq!(L.field, [48.0, 663.0 + 8.0, 220.0, 32.0]);
		assert_eq!(L.field_k, 1.0);
		assert_eq!(L.head.power_menu_top(), 29.5 + 18.0 + 6.0);

	}

	#[test]
	fn the_rows_rectangles_are_the_islands_own_at_every_size() {
		for Dpi in DPIS {
			for F in DockSize::ALL.map(DockSize::factor) {
				let (Island, PanelRect, Grown, Unit) = setup(Dpi, F, 330.0);
				let L = layout(Island, PanelRect, Grown, Unit, Dpi, 0.0);
				assert!((L.row_top * Dpi + Grown.top as f32 - Island.top as f32).abs() < 1e-3, "{Dpi} {F}");
				assert!(((L.row_top + L.row_height) * Dpi - Grown.height() as f32).abs() < 1e-3, "the row ends where the glass does: {Dpi} {F}");
				assert!((L.row_height * Dpi - Island.height() as f32).abs() < 1e-3);
				let [Fx, Fy, Fw, Fh] = L.field.map(|V| V * Dpi);
				let (WantX, WantW, WantH) = (Island.left as f32 + plan::SEARCH_LEFT * Unit, plan::SEARCH_W * Unit, plan::SEARCH_H * Unit);
				assert!((Fx + Grown.left as f32 - WantX).abs() < 1e-3, "x {Dpi} {F}");
				assert!((Fw - WantW).abs() < 1e-3 && (Fh - WantH).abs() < 1e-3, "size {Dpi} {F}");
				let WantY = Island.top as f32 + (Island.height() as f32 - WantH) / 2.0;
				assert!((Fy + Grown.top as f32 - WantY).abs() < 1e-3, "y {Dpi} {F}");
				assert!(Fy > L.row_top * Dpi && Fy + Fh < (L.row_top + L.row_height) * Dpi);
			}
		}
	}

	#[test]
	fn the_field_ends_where_the_islands_own_width_says_it_does() {
		for Dpi in DPIS {
			for F in DockSize::ALL.map(DockSize::factor) {
				let (Island, PanelRect, Grown, Unit) = setup(Dpi, F, plan::left_width(None));
				let L = layout(Island, PanelRect, Grown, Unit, Dpi, 0.0);
				let RightEdge = (Island.right - Grown.left) as f32 / Dpi;
				let FieldEnd = L.field[0] + L.field[2];
				assert!((FieldEnd + plan::SIDE_PAD * L.field_k - RightEdge).abs() < 1.0, "{Dpi} {F}: field ends {FieldEnd}, island ends {RightEdge}");
			}
		}
	}

	#[test]
	fn the_field_stands_on_the_logos_centre_line_in_the_islands_view() {

		let Monitor = Rect::new(0, 0, 2560, 1440);
		for Dpi in DPIS {
			for F in DockSize::ALL.map(DockSize::factor) {
				for Shadow in [true, false] {
					let (Island, PanelRect, Grown, Unit) = setup(Dpi, F, 330.0);
					let Work = Rect::new(0, 0, 2560, 1440 - (48.0 * Dpi).round() as i32);
					let Isl = layout::islands(Work, Unit, Widths { left: 330.0, middle: 600.0, right: 280.0 });
					let Pl = layout::placements(&Isl, Monitor, Unit, Shadow).left;
					assert_eq!(Pl.glass, Island);
					let [_, Mt, _, Mb] = Pl.margins();
					let (BoxTop, BoxH) = (Pl.window.top + Mt, Pl.window.height() - Mt - Mb);
					let LogoCentre = BoxTop as f32 + BoxH as f32 / 2.0;
					let L = layout(Island, PanelRect, Grown, Unit, Dpi, 0.0);
					let FieldCentre = (L.field[1] + L.field[3] / 2.0) * Dpi + Grown.top as f32;
					assert!((FieldCentre - LogoCentre).abs() < 1e-3, "{Dpi} {F} shadow {Shadow}");
				}
			}
		}

	}

	#[test]
	fn the_content_keeps_the_height_it_had() {
		for Dpi in DPIS {
			let (Island, PanelRect, Grown, Unit) = setup(Dpi, 1.0, 330.0);
			let L = layout(Island, PanelRect, Grown, Unit, Dpi, 0.0);
			let PanelH = PanelRect.height() as f32 / Dpi;
			let Old = grow::height_with_own_row(PanelH) - (page::TOP_PAD + page::SEARCH_H) - page::SECTION_GAP - (page::DIVIDER_H + page::FOOTER_H);
			assert!((L.content[3] - Old).abs() < 0.51, "{Dpi}: {} against {Old}", L.content[3]);
			assert!((grow::height_with_own_row(PanelH) - 720.0).abs() < 0.51);
			assert_eq!(L.content[1], 84.0, "the content starts 24 under the header whatever the scale: the lengths are the panel's own");
		}
	}

	#[test]
	fn the_headers_things_fit_it_at_every_size() {
		for Dpi in DPIS {
			for F in DockSize::ALL.map(DockSize::factor) {
				let (Island, PanelRect, Grown, Unit) = setup(Dpi, F, 330.0);
				let H = layout(Island, PanelRect, Grown, Unit, Dpi, 0.0).head;
				assert_eq!(H.line_y + page::DIVIDER_H, H.height);
				assert!(H.avatar < H.line_y && H.button < H.line_y, "{Dpi} {F}");
				assert!(H.icon < H.button && H.avatar <= H.button);
				assert_eq!(H.side, page::SIDE_PAD);
				assert!(H.power_menu_top() > H.centre + H.button / 2.0);
			}
		}
	}

	#[test]
	fn the_header_does_not_depend_on_the_island_so_a_wide_weather_text_cannot_cover_it() {

		let (Island, PanelRect, Grown, Unit) = setup(1.0, 1.0, 330.0);
		let Wide = Rect::new(Island.left, Island.top, Island.left + 600, Island.bottom);
		let A = layout(Island, PanelRect, Grown, Unit, 1.0, 0.0);
		let B = layout(Wide, PanelRect, Grown, Unit, 1.0, 0.0);
		assert_eq!(A.head, B.head);
		assert_eq!(A.field, B.field);

	}

	#[test]
	#[ignore = "prints the numbers for a look"]
	fn print_the_numbers_for_three_screens() {
		for (Dpi, F) in [(1.0, 1.0), (1.25, 1.0), (1.5, 1.4)] {
			let (Island, PanelRect, Grown, Unit) = setup(Dpi, F, 330.0);
			let L = layout(Island, PanelRect, Grown, Unit, Dpi, 0.0);
			println!("dpi {Dpi} dock size {F} (unit {Unit}): island {Island:?}, panel {PanelRect:?}, grown glass {Grown:?}");
			println!("  header {}x{} (hairline at y {}), centre {}, sides {}", L.head.width, L.head.height, L.head.line_y, L.head.centre, L.head.side);
			println!("  content x {} y {} w {} h {}", L.content[0], L.content[1], L.content[2], L.content[3]);
			println!("  island row y {} h {} (ends at {}), field x {} y {} w {} h {} (dock size {})", L.row_top, L.row_height, L.row_top + L.row_height, L.field[0], L.field[1], L.field[2], L.field[3], L.field_k);
		}
	}

	#[test]
	fn a_broken_scale_reads_as_100_percent() {

		let (Island, PanelRect, Grown, Unit) = setup(1.0, 1.0, 330.0);
		assert_eq!(layout(Island, PanelRect, Grown, Unit, 0.0, 0.0), layout(Island, PanelRect, Grown, Unit, 1.0, 0.0));

	}
}

use fw_core::desktop::geom::Rect;

pub const DRAG_MIN_PX: i32 = 4;

pub type Pt = (i32, i32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
	pub rect: Rect,
	pub scale: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Win {
	pub hwnd: isize,
	pub rect: Rect,
}

pub fn to_screen(M: &Monitor, Local: (f32, f32)) -> Pt {

	let S = if M.scale.is_finite() && M.scale > 0.0 { M.scale } else { 1.0 };
	(M.rect.left + (Local.0 * S).round() as i32, M.rect.top + (Local.1 * S).round() as i32)

}

pub fn to_local(M: &Monitor, R: Rect) -> (f32, f32, f32, f32) {

	let S = if M.scale.is_finite() && M.scale > 0.0 { M.scale } else { 1.0 };
	((R.left - M.rect.left) as f32 / S, (R.top - M.rect.top) as f32 / S, R.width() as f32 / S, R.height() as f32 / S)

}

pub fn is_drag(a: Pt, B: Pt) -> bool {
	(B.0 - a.0).abs() >= DRAG_MIN_PX || (B.1 - a.1).abs() >= DRAG_MIN_PX
}

pub fn region(a: Pt, B: Pt, Limit: &Rect) -> Option<Rect> {

	let R = Rect::new(a.0.min(B.0), a.1.min(B.1), a.0.max(B.0), a.1.max(B.1)).intersect(Limit);
	(!R.is_empty()).then_some(R)

}

pub fn region_of_drag(a: Pt, B: Pt, Limit: &Rect) -> Option<Rect> {

	if !is_drag(a, B) {
		return None;
	}
	region(a, B, Limit)

}

pub fn monitor_at(P: Pt, Monitors: &[Monitor]) -> Option<usize> {
	Monitors.iter().position(|M| M.rect.contains(P.0, P.1))
}

pub fn nearest_monitor(P: Pt, Monitors: &[Monitor]) -> Option<usize> {

	if let Some(I) = monitor_at(P, Monitors) {
		return Some(I);
	}
	let Dist = |R: &Rect| {
		let Dx = (R.left - P.0).max(0).max(P.0 - (R.right - 1)) as i64;
		let Dy = (R.top - P.1).max(0).max(P.1 - (R.bottom - 1)) as i64;
		Dx * Dx + Dy * Dy
	};
	Monitors.iter().enumerate().min_by_key(|(_, M)| Dist(&M.rect)).map(|(I, _)| I)

}

pub fn virtual_screen(Monitors: &[Monitor]) -> Rect {
	Monitors.iter().fold(Rect::default(), |Acc, M| Acc.union(&M.rect))
}

pub fn window_at(P: Pt, Windows: &[Win], Limit: &Rect) -> Option<usize> {
	Windows.iter().position(|W| W.rect.intersect(Limit).contains(P.0, P.1))
}

pub fn window_region(W: &Win, Limit: &Rect) -> Option<Rect> {

	let R = W.rect.intersect(Limit);
	(!R.is_empty()).then_some(R)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn two() -> Vec<Monitor> {
		vec![Monitor { rect: Rect::new(0, 0, 1920, 1080), scale: 1.0 }, Monitor { rect: Rect::new(-1440, -560, 0, 2000), scale: 1.5 }]
	}

	#[test]
	fn a_pointer_position_in_a_windows_logical_pixels_is_a_point_of_the_virtual_screen() {

		let M = two();
		assert_eq!(to_screen(&M[0], (100.0, 50.0)), (100, 50));
		assert_eq!(to_screen(&M[1], (200.0, 100.0)), (-1140, -410));
		assert_eq!(to_screen(&M[1], (0.0, 0.0)), (-1440, -560));
		assert_eq!(to_screen(&M[1], (0.5, 0.5)), (-1439, -559));

	}

	#[test]
	fn a_pointer_outside_the_window_it_was_pressed_in_is_still_a_right_point() {

		let M = two();
		assert_eq!(to_screen(&M[1], (1000.0, 200.0)), (60, -260));
		assert_eq!(to_screen(&M[0], (-300.0, 10.0)), (-300, 10));

	}

	#[test]
	fn a_nonsense_scale_is_taken_as_one() {

		let Bad = Monitor { rect: Rect::new(10, 20, 110, 120), scale: 0.0 };
		assert_eq!(to_screen(&Bad, (5.0, 5.0)), (15, 25));
		let Nan = Monitor { rect: Rect::new(10, 20, 110, 120), scale: f32::NAN };
		assert_eq!(to_screen(&Nan, (5.0, 5.0)), (15, 25));

	}

	#[test]
	fn to_local_undoes_to_screen() {

		let M = two();
		for Mon in &M {
			let P = to_screen(Mon, (124.0, 46.0));
			let R = Rect::new(P.0, P.1, P.0 + (30.0 * Mon.scale) as i32, P.1 + (20.0 * Mon.scale) as i32);
			let (X, Y, W, H) = to_local(Mon, R);
			assert!((X - 124.0).abs() < 0.01 && (Y - 46.0).abs() < 0.01 && (W - 30.0).abs() < 0.01 && (H - 20.0).abs() < 0.01, "{X} {Y} {W} {H}");
		}

	}

	#[test]
	fn a_click_is_not_a_drag_and_a_short_wobble_neither() {

		assert!(!is_drag((50, 50), (50, 50)));
		assert!(!is_drag((50, 50), (53, 52)));
		assert!(!is_drag((50, 50), (47, 47)));
		assert!(is_drag((50, 50), (54, 50)), "four pixels on one axis is a drag");
		assert!(is_drag((50, 50), (50, 46)));
		let Limit = Rect::new(0, 0, 100, 100);
		assert_eq!(region_of_drag((50, 50), (52, 51), &Limit), None);
		assert_eq!(region_of_drag((50, 50), (50, 50), &Limit), None);

	}

	#[test]
	fn a_drag_makes_the_rectangle_between_its_corners_whichever_way_it_went() {

		let Limit = Rect::new(0, 0, 1920, 1080);
		let Want = Some(Rect::new(10, 10, 110, 60));
		assert_eq!(region_of_drag((10, 10), (110, 60), &Limit), Want, "down and right");
		assert_eq!(region_of_drag((110, 60), (10, 10), &Limit), Want, "up and left");
		assert_eq!(region_of_drag((110, 10), (10, 60), &Limit), Want, "down and left");
		assert_eq!(region_of_drag((10, 60), (110, 10), &Limit), Want, "up and right");
		let R = Want.unwrap();
		assert_eq!((R.width(), R.height()), (100, 50), "the size printed beside the rectangle");

	}

	#[test]
	fn a_drag_is_cut_to_the_virtual_screen_and_a_drag_wholly_outside_it_takes_nothing() {

		let Limit = virtual_screen(&two());
		assert_eq!(Limit, Rect::new(-1440, -560, 1920, 2000));
		assert_eq!(region_of_drag((1800, 900), (2500, 1500), &Limit), Some(Rect::new(1800, 900, 1920, 1500)));
		assert_eq!(region_of_drag((-1600, -700), (-1300, -400), &Limit), Some(Rect::new(-1440, -560, -1300, -400)));
		assert_eq!(region_of_drag((2000, 100), (2400, 300), &Limit), None);
		assert_eq!(region_of_drag((1919, 100), (2400, 300), &Limit), Some(Rect::new(1919, 100, 1920, 300)));

	}

	#[test]
	fn a_drag_across_two_monitors_of_different_scales_is_measured_in_device_pixels() {

		let M = two();
		let Limit = virtual_screen(&M);
		let a = to_screen(&M[1], (900.0, 300.0));
		let B = to_screen(&M[0], (400.0, 200.0));
		assert_eq!((a, B), ((-90, -110), (400, 200)));
		let R = region_of_drag(a, B, &Limit).unwrap();
		assert_eq!(R, Rect::new(-90, -110, 400, 200));
		assert_eq!((R.width(), R.height()), (490, 310));

	}

	#[test]
	fn the_monitor_under_a_point_and_the_nearest_one_for_a_point_in_a_gap() {

		let M = two();
		assert_eq!(monitor_at((10, 10), &M), Some(0));
		assert_eq!(monitor_at((-10, 10), &M), Some(1));
		assert_eq!(monitor_at((-10, -600), &M), None, "above both");
		assert_eq!(monitor_at((500, 1500), &M), None);
		assert_eq!(nearest_monitor((500, 1500), &M), Some(0));
		assert_eq!(nearest_monitor((-10, -600), &M), Some(1));
		assert_eq!(nearest_monitor((-5000, 0), &M), Some(1));
		assert_eq!(nearest_monitor((5, 5), &[]), None);
		assert_eq!(monitor_at((1919, 1079), &M), Some(0));
		assert_eq!(monitor_at((1920, 1079), &M), None);
		assert_eq!(monitor_at((0, 0), &M), Some(0));

	}

	fn win(Hwnd: isize, L: i32, T: i32, R: i32, B: i32) -> Win {
		Win { hwnd: Hwnd, rect: Rect::new(L, T, R, B) }
	}

	#[test]
	fn the_window_under_a_point_is_the_topmost_one_that_holds_it() {

		let Limit = Rect::new(0, 0, 1920, 1080);
		let Ws = [win(1, 600, 300, 900, 500), win(2, 100, 100, 1500, 900), win(3, 0, 0, 1920, 1080)];
		assert_eq!(window_at((700, 400), &Ws, &Limit), Some(0));
		assert_eq!(window_at((200, 200), &Ws, &Limit), Some(1));
		assert_eq!(window_at((1700, 1000), &Ws, &Limit), Some(2));
		assert_eq!(window_at((2000, 1000), &Ws, &Limit), None, "off the screen");
		assert_eq!(window_at((5, 5), &[], &Limit), None);
		assert_eq!(window_at((900, 400), &Ws, &Limit), Some(1));
		assert_eq!(window_at((899, 499), &Ws, &Limit), Some(0));

	}

	#[test]
	fn a_window_dragged_half_off_the_screen_is_taken_as_far_as_it_is_on_it() {

		let Limit = Rect::new(-1440, -560, 1920, 2000);
		let W = win(7, 1500, 900, 2300, 1400);
		assert_eq!(window_region(&W, &Limit), Some(Rect::new(1500, 900, 1920, 1400)));
		assert_eq!(window_at((1800, 1000), &[W], &Limit), Some(0));
		assert_eq!(window_at((2100, 1000), &[W], &Limit), None, "the part beyond the screen is nobody's");
		assert_eq!(window_region(&win(8, 3000, 0, 3500, 100), &Limit), None);
		let Left = win(9, -1400, -500, -400, 500);
		assert_eq!(window_region(&Left, &Limit), Some(Left.rect));

	}
}

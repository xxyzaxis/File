pub type Box4 = [f32; 4];

pub fn contains(R: Box4, Point: (f32, f32)) -> bool {
	Point.0 >= R[0] && Point.0 < R[0] + R[2] && Point.1 >= R[1] && Point.1 < R[1] + R[3]
}

pub fn in_glass(Glass: Box4, Radius: f32, Point: (f32, f32)) -> bool {

	if !contains(Glass, Point) {
		return false;
	}
	let R = if Radius.is_finite() { Radius.clamp(0.0, Glass[2].min(Glass[3]) / 2.0) } else { 0.0 };
	let (Cx, Cy) = (Point.0.clamp(Glass[0] + R, Glass[0] + Glass[2] - R), Point.1.clamp(Glass[1] + R, Glass[1] + Glass[3] - R));
	let (Dx, Dy) = (Point.0 - Cx, Point.1 - Cy);
	Dx * Dx + Dy * Dy <= R * R

}

pub fn is_empty(Glass: Box4, Radius: f32, Controls: &[Box4], Point: (f32, f32)) -> bool {
	in_glass(Glass, Radius, Point) && !Controls.iter().any(|&C| contains(C, Point))
}

#[cfg(test)]
mod tests {
	use super::*;

	const GLASS: Box4 = [0.0, 0.0, 330.0, 48.0];
	const LOGO: Box4 = [8.0, 8.0, 32.0, 32.0];
	const SEARCH: Box4 = [48.0, 8.0, 220.0, 32.0];

	#[test]
	fn a_point_on_a_control_is_not_empty() {
		for P in [(8.0, 8.0), (24.0, 24.0), (39.9, 39.9), (48.0, 8.0), (150.0, 24.0), (267.9, 39.9)] {
			assert!(!is_empty(GLASS, 24.0, &[LOGO, SEARCH], P), "{P:?} is on a control");
		}
	}

	#[test]
	fn the_glass_between_and_around_the_controls_is_empty() {

		for P in [(44.0, 24.0), (300.0, 24.0), (100.0, 3.0), (100.0, 45.0), (3.0, 24.0), (24.0, 44.0)] {
			assert!(is_empty(GLASS, 24.0, &[LOGO, SEARCH], P), "{P:?} is empty glass");
		}
		assert!(is_empty(GLASS, 24.0, &[LOGO], (40.0, 24.0)));
		assert!(is_empty(GLASS, 24.0, &[LOGO], (24.0, 40.0)));

	}

	#[test]
	fn outside_the_glass_is_never_empty_glass() {

		for P in [(-1.0, 24.0), (330.0, 24.0), (100.0, -0.5), (100.0, 48.0), (f32::NAN, 5.0)] {
			assert!(!is_empty(GLASS, 24.0, &[], P), "{P:?} is not on the glass");
		}
		assert!(!is_empty(GLASS, 24.0, &[], (1.0, 1.0)));
		assert!(!is_empty(GLASS, 24.0, &[], (329.0, 47.0)));
		assert!(is_empty(GLASS, 24.0, &[], (24.0, 1.0)));
		assert!(is_empty(GLASS, 24.0, &[], (306.0, 24.0)));

	}

	#[test]
	fn a_radius_that_is_not_a_number_is_a_square_and_a_huge_one_a_capsule() {

		assert!(is_empty(GLASS, f32::NAN, &[], (0.5, 0.5)));
		assert!(!is_empty(GLASS, 1000.0, &[], (1.0, 1.0)));
		assert!(is_empty(GLASS, 1000.0, &[], (165.0, 24.0)));

	}

	#[test]
	fn no_controls_means_all_of_the_glass_is_empty() {
		assert!(is_empty(GLASS, 24.0, &[], (165.0, 24.0)));
	}

	#[test]
	fn an_icon_that_has_grown_out_of_the_glass_is_a_control_over_the_glass_too() {

		let Glass: Box4 = [0.0, 10.0, 600.0, 72.0];
		let Grown: Box4 = [100.0, 2.0, 68.2, 68.2];
		assert!(!is_empty(Glass, 24.0, &[Grown], (130.0, 5.0)), "over the glass, on the icon: not on the glass at all and not empty");
		assert!(!is_empty(Glass, 24.0, &[Grown], (130.0, 40.0)), "on the glass but under the icon");
		assert!(is_empty(Glass, 24.0, &[Grown], (180.0, 40.0)), "beside it");
		assert!(!is_empty(Glass, 24.0, &[], (130.0, 5.0)), "above the glass, nothing is the island's");

	}
}

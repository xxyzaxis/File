pub const MIN: f32 = 0.1;
pub const MAX: f32 = 3.0;

pub fn step(Zoom: f32, Fit: f32, Notches: f32) -> f32 {

	let Up = Notches > 0.0;
	let Next = Zoom * 1.1f32.powf(Notches);
	let (Lo, Hi) = if Up { (Zoom, Next) } else { (Next, Zoom) };
	let mut Snaps = [Fit, 1.0];
	Snaps.sort_by(|A, B| if Up { A.total_cmp(B) } else { B.total_cmp(A) });
	let Target = Snaps.into_iter().find(|S| *S > Lo + 1e-6 && *S < Hi - 1e-6).unwrap_or(Next);
	Target.clamp(MIN.min(Fit), MAX)

}

pub fn fit_zoom(Image: (f32, f32), Area: (f32, f32)) -> f32 {
	(Area.0 / Image.0.max(1.0)).min(Area.1 / Image.1.max(1.0)).min(1.0)
}

pub fn zoom_offset(Offset: (f32, f32), Cursor: (f32, f32), Old: f32, New: f32) -> (f32, f32) {

	let K = New / Old;
	(Cursor.0 - (Cursor.0 - Offset.0) * K, Cursor.1 - (Cursor.1 - Offset.1) * K)

}

pub fn clamp_offset(Offset: (f32, f32), Shown: (f32, f32), Area: (f32, f32)) -> (f32, f32) {

	let Axis = |O: f32, S: f32, A: f32| if S <= A { ((A - S) / 2.0).round() } else { O.clamp(A - S, 0.0) };
	(Axis(Offset.0, Shown.0, Area.0), Axis(Offset.1, Shown.1, Area.1))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn wheel_steps_ten_percent() {

		assert!((step(1.0, 0.5, 1.0) - 1.1).abs() < 1e-6);
		assert!((step(1.0, 0.5, -1.0) - 1.0 / 1.1).abs() < 1e-6);

	}

	#[test]
	fn partial_notches_zoom_proportionally() {

		let Z = step(step(step(1.2, 0.5, 1.0 / 3.0), 0.5, 1.0 / 3.0), 0.5, 1.0 / 3.0);
		assert!((Z - 1.2 * 1.1).abs() < 1e-4, "{Z}");

	}

	#[test]
	fn snaps_to_fit_and_actual_size() {

		assert_eq!(step(0.95, 0.5, 1.0), 1.0);
		assert_eq!(step(1.05, 0.5, -1.0), 1.0);
		assert_eq!(step(0.48, 0.5, 1.0), 0.5);
		assert_eq!(step(0.52, 0.5, -1.0), 0.5);

	}

	#[test]
	fn limits() {

		assert_eq!(step(2.9, 0.5, 1.0), MAX);
		assert_eq!(step(0.105, 0.5, -1.0), MIN);
		assert_eq!(step(0.042, 0.04, -1.0), 0.04);

	}

	#[test]
	fn fit_never_upscales() {

		assert_eq!(fit_zoom((100.0, 50.0), (800.0, 600.0)), 1.0);
		assert!((fit_zoom((4000.0, 2000.0), (800.0, 600.0)) - 0.2).abs() < 1e-6);

	}

	#[test]
	fn zoom_keeps_point_under_cursor() {

		let O = zoom_offset((0.0, 0.0), (100.0, 100.0), 1.0, 2.0);
		assert_eq!(O, (-100.0, -100.0));

	}

	#[test]
	fn small_image_is_centered_and_large_is_clamped() {

		assert_eq!(clamp_offset((5.0, 5.0), (200.0, 100.0), (800.0, 600.0)), (300.0, 250.0));
		assert_eq!(clamp_offset((50.0, -5000.0), (1600.0, 1200.0), (800.0, 600.0)), (0.0, -600.0));

	}
}

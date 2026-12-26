use fw_core::desktop::geom::{Rect, Size};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mapping {
	pub canvas: Size,
	pub shown: f32,
	pub window_scale: f32,
}

impl Mapping {
	pub fn new(Canvas: Size, Window: (f32, f32), WindowScale: f32) -> Mapping {

		let Sf = if WindowScale.is_finite() && WindowScale > 0.0 { WindowScale } else { 1.0 };
		let (Ww, Wh) = (Window.0 * Sf, Window.1 * Sf);
		let Shown = if Canvas.is_empty() || !(Ww > 0.0 && Wh > 0.0) {
			1.0
		} else {
			(Ww / Canvas.w as f32).min(Wh / Canvas.h as f32).min(1.0)
		};
		Mapping { canvas: Canvas, shown: Shown, window_scale: Sf }

	}

	pub fn full(Canvas: Size, WindowScale: f32) -> Mapping {

		let Sf = if WindowScale.is_finite() && WindowScale > 0.0 { WindowScale } else { 1.0 };
		Mapping { canvas: Canvas, shown: 1.0, window_scale: Sf }

	}

	pub fn unit(&self) -> f32 {
		self.shown / self.window_scale
	}

	pub fn scaled_down(&self) -> bool {
		self.shown < 0.9995
	}

	pub fn percent(&self) -> u32 {
		(self.shown * 100.0).round() as u32
	}

	pub fn to_canvas(&self, X: f32, Y: f32) -> (i32, i32) {

		let U = self.unit();
		((X / U).floor() as i32, (Y / U).floor() as i32)

	}

	pub fn to_window(&self, Cx: i32, Cy: i32) -> (f32, f32) {

		let U = self.unit();
		(Cx as f32 * U, Cy as f32 * U)

	}

	pub fn len(&self, CanvasPx: f32) -> f32 {
		CanvasPx * self.unit()
	}

	pub fn picture_px(&self, Icon: u32) -> u32 {
		(Icon as f32 * self.shown).round().max(1.0) as u32
	}

	pub fn rect(&self, R: Rect) -> (f32, f32, f32, f32) {

		let (X, Y) = self.to_window(R.left, R.top);
		(X, Y, self.len(R.width() as f32), self.len(R.height() as f32))

	}

	pub fn shown_size(&self) -> (f32, f32) {
		(self.len(self.canvas.w as f32), self.len(self.canvas.h as f32))
	}

	pub fn clamp_to_canvas(&self, P: (i32, i32)) -> (i32, i32) {
		(P.0.clamp(0, self.canvas.w as i32 - 1), P.1.clamp(0, self.canvas.h as i32 - 1))
	}

	pub fn contains(&self, P: (i32, i32)) -> bool {
		P.0 >= 0 && P.1 >= 0 && (P.0 as u32) < self.canvas.w && (P.1 as u32) < self.canvas.h
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const FHD: Size = Size::new(1920, 1080);

	#[test]
	fn pictures_use_the_screen_pixels_of_the_tile() {

		use fw_core::desktop::grid::{IconSize, metrics};
		for (Pct, Expected) in [(100, [32, 48, 96]), (125, [40, 60, 120]), (150, [48, 72, 144])] {
			let M = Mapping::full(FHD, Pct as f32 / 100.0);
			for (size, Px) in IconSize::ALL.into_iter().zip(Expected) {
				assert_eq!(M.picture_px(metrics(size, Pct).icon_px), Px);
			}
		}
		let Preview = Mapping::new(FHD, (1000.0, 600.0), 1.5);
		assert_eq!(Preview.picture_px(72), 56);
		assert_eq!(Mapping::new(FHD, (1.0, 1.0), 1.0).picture_px(32), 1);

	}

	#[test]
	fn a_window_as_large_as_the_canvas_shows_it_whole_at_100_percent() {

		let M = Mapping::new(FHD, (1920.0, 1080.0), 1.0);
		assert_eq!((M.shown, M.percent(), M.scaled_down()), (1.0, 100, false));
		assert_eq!(M.to_canvas(100.0, 200.0), (100, 200));
		assert_eq!(M.to_window(100, 200), (100.0, 200.0));
		assert_eq!(M.rect(Rect::new(75, 150, 150, 225)), (75.0, 150.0, 75.0, 75.0));

	}

	#[test]
	fn a_cover_window_one_row_short_of_its_monitor_still_shows_the_canvas_whole_size() {

		let Canvas = Size::new(2560, 1440);
		assert!(Mapping::new(Canvas, (2560.0, 1439.0), 1.0).scaled_down());
		let M = Mapping::full(Canvas, 1.0);
		assert_eq!((M.shown, M.scaled_down(), M.percent()), (1.0, false, 100));
		assert_eq!(M.to_canvas(100.0, 200.0), (100, 200));
		let M = Mapping::full(Canvas, 1.5);
		assert_eq!(M.to_window(150, 150), (100.0, 100.0));
		assert_eq!(Mapping::full(Canvas, f32::NAN).window_scale, 1.0);

	}

	#[test]
	fn at_150_percent_a_logical_pixel_is_one_and_a_half_physical_ones() {

		let Canvas = Size::new(2880, 1620);
		let M = Mapping::new(Canvas, (1920.0, 1080.0), 1.5);
		assert_eq!((M.shown, M.scaled_down()), (1.0, false));
		assert_eq!(M.to_canvas(100.0, 100.0), (150, 150));
		assert_eq!(M.to_window(150, 150), (100.0, 100.0));
		let M = Mapping::new(FHD, (1920.0, 1080.0), 1.5);
		assert_eq!(M.shown, 1.0);
		assert_eq!(M.shown_size(), (1280.0, 720.0));

	}

	#[test]
	fn a_window_smaller_than_the_canvas_scales_it_down_to_fit_by_the_tighter_side() {

		let M = Mapping::new(FHD, (960.0, 800.0), 1.0);
		assert_eq!(M.shown, 0.5);
		assert!(M.scaled_down());
		assert_eq!(M.percent(), 50);
		assert_eq!(M.to_canvas(480.0, 270.0), (960, 540));
		assert_eq!(M.to_window(1920, 1080), (960.0, 540.0));
		let M = Mapping::new(FHD, (1920.0, 540.0), 1.0);
		assert_eq!(M.shown, 0.5);
		let M = Mapping::new(FHD, (1000.0, 600.0), 1.5);
		assert!((M.shown - 1500.0 / 1920.0).abs() < 1e-6, "{}", M.shown);
		let Back = M.to_window(M.to_canvas(500.0, 300.0).0, M.to_canvas(500.0, 300.0).1);
		assert!((Back.0 - 500.0).abs() < 2.0 && (Back.1 - 300.0).abs() < 2.0, "{Back:?}");

	}

	#[test]
	fn a_larger_window_does_not_enlarge_the_canvas() {

		let M = Mapping::new(FHD, (4000.0, 3000.0), 1.0);
		assert_eq!((M.shown, M.scaled_down()), (1.0, false));
		assert!(!M.contains(M.to_canvas(3000.0, 100.0)), "beyond the canvas is outside it");

	}

	#[test]
	fn degenerate_inputs_do_not_divide_by_zero() {
		for M in [
			Mapping::new(Size::new(0, 0), (100.0, 100.0), 1.0),
			Mapping::new(FHD, (0.0, 0.0), 1.0),
			Mapping::new(FHD, (100.0, 100.0), 0.0),
			Mapping::new(FHD, (f32::NAN, 100.0), f32::NAN),
		] {
			assert!(M.shown > 0.0 && M.unit().is_finite() && M.unit() > 0.0, "{M:?}");
		}
	}

	#[test]
	fn clamping_and_containment() {

		let M = Mapping::new(FHD, (1920.0, 1080.0), 1.0);
		assert_eq!(M.clamp_to_canvas((-50, 5000)), (0, 1079));
		assert!(M.contains((0, 0)) && M.contains((1919, 1079)) && !M.contains((1920, 0)) && !M.contains((-1, 0)));

	}
}

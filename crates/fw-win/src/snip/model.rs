use fw_core::desktop::geom::Rect;

use super::geom::{self, Monitor, Pt, Win};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
	#[default]
	Region,
	Window,
	Screen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
	Pending,
	Cancel,
	Take(Rect),
}

#[derive(Clone, Debug)]
pub struct Model {
	mode: Mode,
	monitors: Vec<Monitor>,
	windows: Vec<Win>,
	limit: Rect,
	pointer: Option<Pt>,
	drag_from: Option<Pt>,
}

impl Model {
	pub fn new(Monitors: Vec<Monitor>, Windows: Vec<Win>) -> Model {

		let Limit = geom::virtual_screen(&Monitors);
		Model { mode: Mode::Region, monitors: Monitors, windows: Windows, limit: Limit, pointer: None, drag_from: None }

	}

	pub fn mode(&self) -> Mode {
		self.mode
	}

	pub fn monitors(&self) -> &[Monitor] {
		&self.monitors
	}

	pub fn limit(&self) -> Rect {
		self.limit
	}

	pub fn pointer(&self) -> Option<Pt> {
		self.pointer
	}

	pub fn set_mode(&mut self, Mode: Mode) {

		self.mode = Mode;
		self.drag_from = None;

	}

	pub fn pointer_moved(&mut self, P: Pt) {
		self.pointer = Some(P);
	}

	pub fn press(&mut self, P: Pt) {

		self.pointer = Some(P);
		if self.mode == Mode::Region {
			self.drag_from = Some(P);
		}

	}

	pub fn release(&mut self, P: Pt) -> Outcome {

		self.pointer = Some(P);
		match self.mode {
			Mode::Region => match self.drag_from.take() {
				Some(From) => geom::region_of_drag(From, P, &self.limit).map_or(Outcome::Pending, Outcome::Take),
				None => Outcome::Pending,
			},
			Mode::Window => self.window_under(P).map_or(Outcome::Pending, Outcome::Take),
			Mode::Screen => self.screen_under(P).map_or(Outcome::Pending, Outcome::Take),
		}

	}

	pub fn cancel(&mut self) -> Outcome {

		self.drag_from = None;
		Outcome::Cancel

	}

	pub fn dragging(&self) -> bool {
		self.drag_from.is_some()
	}

	fn window_under(&self, P: Pt) -> Option<Rect> {

		let I = geom::window_at(P, &self.windows, &self.limit)?;
		geom::window_region(&self.windows[I], &self.limit)

	}

	fn screen_under(&self, P: Pt) -> Option<Rect> {
		geom::nearest_monitor(P, &self.monitors).map(|I| self.monitors[I].rect)
	}

	pub fn highlight(&self) -> Option<Rect> {

		let P = self.pointer?;
		match self.mode {
			Mode::Region => {
				let From = self.drag_from?;
				geom::region_of_drag(From, P, &self.limit)
			}
			Mode::Window => self.window_under(P),
			Mode::Screen => self.screen_under(P),
		}

	}

	pub fn size_label(&self) -> Option<(i32, i32)> {
		self.highlight().map(|R| (R.width(), R.height()))
	}
}

pub fn label_place(Target: Rect, Label: (i32, i32), Limit: &Rect) -> Pt {

	let (W, H) = Label;
	let X = Target.left.min(Limit.right - W).max(Limit.left);
	let Below = Target.bottom + 8i32;
	let Above = Target.top - 8i32 - H;
	let Y = if Below + H <= Limit.bottom {
		Below
	} else if Above >= Limit.top {
		Above
	} else {
		(Target.bottom - 8i32 - H).max(Limit.top)
	};
	(X, Y)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn monitors() -> Vec<Monitor> {
		vec![Monitor { rect: Rect::new(0, 0, 1920, 1080), scale: 1.0 }, Monitor { rect: Rect::new(-1440, -560, 0, 2000), scale: 1.5 }]
	}

	fn windows() -> Vec<Win> {
		vec![Win { hwnd: 11, rect: Rect::new(600, 300, 900, 500) }, Win { hwnd: 22, rect: Rect::new(100, 100, 1500, 900) }]
	}

	fn model() -> Model {
		Model::new(monitors(), windows())
	}

	#[test]
	fn the_region_mode_is_the_default() {

		assert_eq!(model().mode(), Mode::Region);
		assert_eq!(model().highlight(), None);

	}

	#[test]
	fn a_drag_shows_its_rectangle_while_it_goes_and_a_release_takes_it() {

		let mut M = model();
		M.pointer_moved((10, 10));
		assert_eq!(M.highlight(), None, "no button yet: only the cross");
		M.press((10, 10));
		assert!(M.dragging());
		assert_eq!(M.highlight(), None, "still a click");
		M.pointer_moved((50, 40));
		assert_eq!(M.highlight(), Some(Rect::new(10, 10, 50, 40)));
		assert_eq!(M.size_label(), Some((40, 30)));
		M.pointer_moved((110, 60));
		assert_eq!(M.release((110, 60)), Outcome::Take(Rect::new(10, 10, 110, 60)));
		assert!(!M.dragging());

	}

	#[test]
	fn a_click_without_a_drag_takes_nothing_and_the_overlay_stays() {

		let mut M = model();
		M.press((300, 300));
		assert_eq!(M.release((301, 302)), Outcome::Pending);
		assert_eq!(M.highlight(), None);
		M.press((310, 310));
		assert_eq!(M.release((410, 360)), Outcome::Take(Rect::new(310, 310, 410, 360)));

	}

	#[test]
	fn a_release_without_a_press_in_this_overlay_is_nothing() {

		let mut M = model();
		assert_eq!(M.release((100, 100)), Outcome::Pending);

	}

	#[test]
	fn a_drag_from_one_monitor_to_another_is_one_region_in_device_pixels() {

		let mut M = model();
		let a = geom::to_screen(&M.monitors()[1].clone(), (900.0, 300.0));
		let B = geom::to_screen(&M.monitors()[0].clone(), (400.0, 200.0));
		M.press(a);
		M.pointer_moved(B);
		assert_eq!(M.size_label(), Some((490, 310)));
		assert_eq!(M.release(B), Outcome::Take(Rect::new(-90, -110, 400, 200)));

	}

	#[test]
	fn a_drag_that_runs_off_the_screen_is_cut_to_it() {

		let mut M = model();
		M.press((1800, 900));
		assert_eq!(M.release((2500, 1500)), Outcome::Take(Rect::new(1800, 900, 1920, 1500)));

	}

	#[test]
	fn escape_and_the_right_click_cancel_also_in_the_middle_of_a_drag() {

		let mut M = model();
		M.press((10, 10));
		M.pointer_moved((200, 200));
		assert_eq!(M.cancel(), Outcome::Cancel);
		assert!(!M.dragging());
		assert_eq!(M.highlight(), None);

	}

	#[test]
	fn the_window_mode_outlines_the_window_under_the_pointer_and_a_click_takes_it() {

		let mut M = model();
		M.set_mode(Mode::Window);
		M.pointer_moved((700, 400));
		assert_eq!(M.highlight(), Some(Rect::new(600, 300, 900, 500)), "the dialog is over the editor");
		M.pointer_moved((200, 200));
		assert_eq!(M.highlight(), Some(Rect::new(100, 100, 1500, 900)));
		M.press((200, 200));
		assert!(!M.dragging(), "no drag in the window mode");
		assert_eq!(M.release((200, 200)), Outcome::Take(Rect::new(100, 100, 1500, 900)));
		M.pointer_moved((1700, 1000));
		assert_eq!(M.highlight(), None);
		assert_eq!(M.release((1700, 1000)), Outcome::Pending);

	}

	#[test]
	fn the_whole_screen_mode_takes_the_monitor_under_the_pointer() {

		let mut M = model();
		M.set_mode(Mode::Screen);
		M.pointer_moved((-300, 100));
		assert_eq!(M.highlight(), Some(Rect::new(-1440, -560, 0, 2000)));
		assert_eq!(M.size_label(), Some((1440, 2560)));
		M.pointer_moved((1000, 500));
		assert_eq!(M.release((1000, 500)), Outcome::Take(Rect::new(0, 0, 1920, 1080)));
		assert_eq!(M.release((500, 1500)), Outcome::Take(Rect::new(0, 0, 1920, 1080)));

	}

	#[test]
	fn changing_the_mode_drops_the_drag_that_was_going() {

		let mut M = model();
		M.press((10, 10));
		M.pointer_moved((300, 300));
		assert!(M.highlight().is_some());
		M.set_mode(Mode::Window);
		assert!(!M.dragging());
		M.set_mode(Mode::Region);
		assert_eq!(M.highlight(), None);
		assert_eq!(M.release((300, 300)), Outcome::Pending);

	}

	#[test]
	fn the_size_label_goes_below_the_rectangle_else_above_else_inside() {

		let Limit = Rect::new(0, 0, 1920, 1080);
		assert_eq!(label_place(Rect::new(100, 100, 300, 200), (80, 24), &Limit), (100, 208));
		assert_eq!(label_place(Rect::new(100, 900, 300, 1070), (80, 24), &Limit), (100, 868));
		assert_eq!(label_place(Limit, (80, 24), &Limit), (0, 1048));
		assert_eq!(label_place(Rect::new(1900, 100, 1920, 200), (80, 24), &Limit), (1840, 208));
		let Neg = Rect::new(-1440, -560, 1920, 2000);
		assert_eq!(label_place(Rect::new(-1440, -560, -1240, -400), (80, 24), &Neg), (-1440, -392));

	}
}

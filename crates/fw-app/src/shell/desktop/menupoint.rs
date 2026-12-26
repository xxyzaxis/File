use std::time::{Duration, Instant};

pub const FRESH: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
	Menu,
	Keyboard,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct MenuPoint(Option<((i32, i32), Instant)>);

impl MenuPoint {
	pub fn set(&mut self, P: (i32, i32), Now: Instant) {
		self.0 = Some((P, Now));
	}

	pub fn clear(&mut self) {
		self.0 = None;
	}

	pub fn take(&mut self, Via: Via, Now: Instant) -> Option<(i32, i32)> {

		let Held = self.0.take();
		match Via {
			Via::Keyboard => None,
			Via::Menu => Held.filter(|(_, At)| Now.saturating_duration_since(*At) < FRESH).map(|(P, _)| P),
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_menu_command_gets_the_point_once() {

		let T0 = Instant::now();
		let mut M = MenuPoint::default();
		M.set((10, 20), T0);
		assert_eq!(M.take(Via::Menu, T0 + Duration::from_secs(3)), Some((10, 20)));
		assert_eq!(M.take(Via::Menu, T0 + Duration::from_secs(4)), None, "spent");

	}

	#[test]
	fn a_key_never_gets_the_point_and_spends_it() {

		let T0 = Instant::now();
		let mut M = MenuPoint::default();
		M.set((10, 20), T0);
		assert_eq!(M.take(Via::Keyboard, T0), None, "Ctrl+V after a right click goes to the first free cell");
		assert_eq!(M.take(Via::Menu, T0), None, "and the old point is not kept for a later menu command either");

	}

	#[test]
	fn a_dismissed_menu_does_not_leave_a_point_for_the_next_command() {

		let T0 = Instant::now();
		let mut M = MenuPoint::default();
		M.set((1, 2), T0);
		M.clear();
		assert_eq!(M.take(Via::Menu, T0), None);

	}

	#[test]
	fn a_point_older_than_a_minute_is_stale() {

		let T0 = Instant::now();
		let mut M = MenuPoint::default();
		M.set((5, 5), T0);
		assert_eq!(M.take(Via::Menu, T0 + FRESH), None);
		M.set((5, 5), T0);
		assert_eq!(M.take(Via::Menu, T0 + FRESH - Duration::from_millis(1)), Some((5, 5)));

	}

	#[test]
	fn a_newer_right_click_replaces_the_older_point() {

		let T0 = Instant::now();
		let mut M = MenuPoint::default();
		M.set((1, 1), T0);
		M.set((2, 2), T0 + Duration::from_secs(1));
		assert_eq!(M.take(Via::Menu, T0 + Duration::from_secs(2)), Some((2, 2)));

	}
}

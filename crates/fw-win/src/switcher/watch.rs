use crate::dock::Rect;
use crate::dock::panel;

#[derive(Clone, Copy, Debug)]
pub struct Look {
	pub hwnd: isize,
	pub foreground: isize,
	pub been_front: bool,
	pub since_open_ms: u64,
	pub was_down: bool,
	pub down: bool,
	pub cursor: Option<(i32, i32)>,
	pub rect: Rect,
}

pub fn should_dismiss(Look: &Look, Hooked: bool) -> bool {
	should_dismiss_for(Look, Hooked, false)
}

pub fn should_dismiss_for(Look: &Look, Hooked: bool, HeldByMenu: bool) -> bool {

	if HeldByMenu {
		return false;
	}
	let Outside = Look.cursor.is_some_and(|C| panel::outside_click(Look.was_down, Look.down, C, Look.rect, Rect::default()));
	Outside || (!Hooked && panel::lost_foreground(Look.hwnd, Look.foreground, Look.been_front, Look.since_open_ms))

}

#[cfg(test)]
mod tests {
	use super::*;

	fn look() -> Look {
		Look {
			hwnd: 10isize,
			foreground: 10isize,
			been_front: true,
			since_open_ms: 100,
			was_down: false,
			down: false,
			cursor: Some((500, 500)),
			rect: Rect::new(100, 100, 900, 700),
		}
	}

	#[test]
	fn a_switcher_in_front_with_the_mouse_still_stays() {

		assert!(!should_dismiss(&look(), false));
		assert!(!should_dismiss(&look(), true));

	}

	#[test]
	fn a_window_that_never_got_the_foreground_goes_after_the_grace() {

		let Refused = Look { foreground: 20isize, been_front: false, ..look() };
		let Early = Look { since_open_ms: panel::FOREGROUND_GRACE_MS - 1, ..Refused };
		assert!(!should_dismiss(&Early, false), "Windows hands the foreground over; the old window is in front for a moment");
		let Late = Look { since_open_ms: panel::FOREGROUND_GRACE_MS, ..Refused };
		assert!(should_dismiss(&Late, false));

	}

	#[test]
	fn losing_the_foreground_after_having_it_closes_at_once() {

		let Lost = Look { foreground: 20isize, been_front: true, since_open_ms: 50, ..look() };
		assert!(should_dismiss(&Lost, false));

	}

	#[test]
	fn between_two_windows_nothing_is_in_front_and_nothing_closes() {

		let none = Look { foreground: 0, been_front: false, since_open_ms: 10_000, ..look() };
		assert!(!should_dismiss(&none, false));

	}

	#[test]
	fn a_click_outside_closes_in_both_modes_a_click_on_it_does_not() {

		let Outside = Look { down: true, cursor: Some((50, 50)), ..look() };
		assert!(should_dismiss(&Outside, false));
		assert!(should_dismiss(&Outside, true), "also when the host's hook feeds the keys");
		let Inside = Look { down: true, cursor: Some((500, 500)), ..look() };
		assert!(!should_dismiss(&Inside, false));
		let Held = Look { was_down: true, down: true, cursor: Some((50, 50)), ..look() };
		assert!(!should_dismiss(&Held, false));
		assert!(!should_dismiss(&Look { cursor: None, down: true, ..look() }, false));

	}

	#[test]
	fn with_the_hooks_keys_the_foreground_is_not_the_switchers_business() {

		let Elsewhere = Look { foreground: 20isize, been_front: false, since_open_ms: 60_000, ..look() };
		assert!(!should_dismiss(&Elsewhere, true));

	}

	#[test]
	fn an_open_context_menu_holds_the_switcher_open() {

		let Outside = Look { down: true, cursor: Some((50, 50)), foreground: 20isize, ..look() };
		assert!(!should_dismiss_for(&Outside, false, true));
		assert!(!should_dismiss_for(&Outside, true, true));
		assert!(should_dismiss_for(&Outside, false, false));
		assert!(should_dismiss_for(&Outside, true, false));

	}
}

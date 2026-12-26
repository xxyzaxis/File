use crate::desktop::geom::Rect;

pub const MA_ACTIVATE: isize = 1;
pub const MA_NOACTIVATE: isize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
	Activate,
	NoActivate,
}

impl Activation {
	pub fn reply(self) -> isize {
		match self {
			Activation::Activate => MA_ACTIVATE,
			Activation::NoActivate => MA_NOACTIVATE,
		}
	}
}

pub fn on_mouse_activate(Cursor: (i32, i32), Hot: &[Rect], Known: bool) -> Activation {
	if !Known || Hot.iter().any(|R| R.contains(Cursor.0, Cursor.1)) { Activation::Activate } else { Activation::NoActivate }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_press_on_an_icon_activates() {

		let Hot = [Rect::new(10, 10, 90, 100), Rect::new(10, 110, 90, 200)];
		assert_eq!(on_mouse_activate((50, 50), &Hot, true), Activation::Activate);
		assert_eq!(on_mouse_activate((50, 150), &Hot, true), Activation::Activate);
		assert_eq!(on_mouse_activate((10, 10), &Hot, true), Activation::Activate, "the top-left pixel is inside");

	}

	#[test]
	fn a_press_on_empty_space_does_not() {

		let Hot = [Rect::new(10, 10, 90, 100)];
		assert_eq!(on_mouse_activate((500, 500), &Hot, true), Activation::NoActivate);
		assert_eq!(on_mouse_activate((90, 50), &Hot, true), Activation::NoActivate, "the right edge is outside");
		assert_eq!(on_mouse_activate((50, 100), &Hot, true), Activation::NoActivate, "the bottom edge is outside");

	}

	#[test]
	fn a_desktop_with_no_icons_known_to_be_empty_never_activates() {
		assert_eq!(on_mouse_activate((5, 5), &[], true), Activation::NoActivate);
	}

	#[test]
	fn before_the_view_has_said_where_its_icons_are_every_press_activates() {
		assert_eq!(on_mouse_activate((5, 5), &[], false), Activation::Activate);
	}

	#[test]
	fn the_replies_are_the_win32_values() {

		assert_eq!(Activation::Activate.reply(), 1);
		assert_eq!(Activation::NoActivate.reply(), 3);

	}
}

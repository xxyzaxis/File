#[derive(Debug, PartialEq)]
pub(super) enum Action {
	Scroll,
	Consume,
	Back,
	Forward,
}

#[derive(Default)]
pub(super) enum Swipe {
	#[default]
	Idle,
	Tracking { x: f32, vertical: f32 },
	Handled,
}

impl Swipe {
	pub(super) fn update(&mut self, Started: bool, Dx: f32, Dy: f32) -> Action {

		if Started {
			*self = Self::Tracking { x: 0., vertical: 0. };
		}
		let (X, Vertical) = match self {
			Self::Idle => return Action::Scroll,
			Self::Handled => return Action::Consume,
			Self::Tracking { x: X, vertical: Vertical } => (X, Vertical),
		};
		*X += Dx;
		*Vertical += Dy.abs();
		if *Vertical >= 12. && X.abs() < 2. * *Vertical {
			*self = Self::Idle;
			return Action::Scroll;
		}
		if X.abs() >= 96. {
			let back = *X > 0.;
			*self = Self::Handled;
			return if back { Action::Back } else { Action::Forward };
		}
		if X.abs() >= 12. && X.abs() >= 2. * *Vertical { Action::Consume } else { Action::Scroll }

	}
}

#[cfg(test)]
mod tests {
	use super::{Action::*, Swipe};

	#[test]
	fn one_step_including_inertia_then_a_new_swipe() {

		let mut Swipe = Swipe::Idle;
		assert_eq!(Swipe.update(true, 45., 1.), Consume);
		assert_eq!(Swipe.update(false, 60., -2.), Back);
		assert_eq!(Swipe.update(false, 200., 0.), Consume);
		assert_eq!(Swipe.update(false, -140., 0.), Consume);
		assert_eq!(Swipe.update(true, -100., 0.), Forward);

	}

	#[test]
	fn vertical_and_diagonal_scrolls_stay_scrolls() {

		let mut Swipe = Swipe::Idle;
		assert_eq!(Swipe.update(true, 3., 15.), Scroll);
		assert_eq!(Swipe.update(false, 120., 0.), Scroll);
		assert_eq!(Swipe.update(true, -110., -90.), Scroll);

	}

	#[test]
	fn no_start_no_navigation_and_short_swipes_do_not_add_up() {

		let mut Swipe = Swipe::Idle;
		assert_eq!(Swipe.update(false, 160., 0.), Scroll);
		assert_eq!(Swipe.update(true, 65., 0.), Consume);
		assert_eq!(Swipe.update(true, 65., 0.), Consume);
		assert_eq!(Swipe.update(false, -65., 0.), Scroll);

	}
}

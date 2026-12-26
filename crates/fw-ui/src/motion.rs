use std::time::Duration;

use crate::tokens::motion::REVEAL;

#[inline]
pub fn fade(From: f32, To: f32, Elapsed: Duration, duration: Duration, Animate: bool) -> f32 {

	if !Animate || Elapsed >= duration {
		return To;
	}
	let T = Elapsed.as_secs_f32() / duration.as_secs_f32();
	From + (To - From) * (1.0 - (1.0 - T).powi(3))

}

#[inline]
pub fn reveal_remaining(Seconds: f32, Animate: bool) -> f32 {

	if !Animate || Seconds >= REVEAL.as_secs_f32() {
		return 0.;
	}
	let T = Seconds.max(0.) / REVEAL.as_secs_f32();
	(1. + 5.6 * T) * (-7. * T).exp()

}

#[cfg(test)]
mod tests {
	use super::{fade, reveal_remaining};
	use crate::tokens::motion::{QUICK, REVEAL};
	use std::time::Duration;

	#[test]
	fn fades_finish_exactly_even_when_disabled_or_instant() {

		assert_eq!(fade(1., 0., QUICK / 2, QUICK, true), 0.125);
		assert_eq!(fade(0., 1., QUICK, QUICK, true), 1.);
		assert_eq!(fade(0., 1., Duration::ZERO, QUICK, false), 1.);
		assert_eq!(fade(1., 0., Duration::ZERO, Duration::ZERO, true), 0.);

	}

	#[test]
	fn reveal_settles_without_bouncing() {

		let End = REVEAL.as_secs_f32();
		assert_eq!(reveal_remaining(0., false), 0.);
		assert_eq!(reveal_remaining(0., true), 1.);
		let mut Previous = 1.;
		for I in 1..=100 {
			let Remaining = reveal_remaining(End * (I as f32 / 100.), true);
			assert!((0.0..=Previous).contains(&Remaining));
			Previous = Remaining;
		}
		assert_eq!(Previous, 0.);

	}
}

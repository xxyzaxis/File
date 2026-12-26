use std::f32::consts::TAU;

pub const MAX_BOUNCE: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
	omega: f32,
	zeta: f32,
}

impl Spring {
	pub fn new(DurationMs: f32, Bounce: f32) -> Spring {

		let D = if DurationMs.is_finite() { DurationMs.max(1.0) } else { 1.0 };
		let B = if Bounce.is_finite() { Bounce.clamp(0.0, MAX_BOUNCE) } else { 0.0 };
		Spring { omega: TAU / D, zeta: 1.0 - B }

	}

	pub fn smooth(DurationMs: f32) -> Spring {
		Spring::new(DurationMs, 0.0)
	}

	pub fn at(&self, E0: f32, V0: f32, TMs: f32) -> (f32, f32) {

		let T = if TMs.is_finite() { TMs.max(0.0) } else { 0.0 };
		let (W, Z) = (self.omega, self.zeta);
		if Z >= 1.0 {
			let C = V0 + W * E0;
			let Decay = (-W * T).exp();
			return ((E0 + C * T) * Decay, (V0 - W * C * T) * Decay);
		}
		let Wd = W * (1.0 - Z * Z).sqrt();
		let Decay = (-Z * W * T).exp();
		let (S, C) = (Wd * T).sin_cos();
		let B = (V0 + Z * W * E0) / Wd;
		(Decay * (E0 * C + B * S), Decay * (V0 * C - (W * W * E0 + Z * W * V0) / Wd * S))

	}

	pub fn settle_ms(&self, E0: f32, V0: f32, Eps: f32) -> f32 {

		let Eps = Eps.abs().max(1e-6);
		let (W, Z) = (self.omega, self.zeta);
		if Z >= 1.0 {
			let C = (V0 + W * E0).abs();
			let a = E0.abs();
			if a < Eps && C * (1.0 / W) * (-1.0f32).exp() < Eps {
				return 0.0;
			}
			let Step = 0.2 / W;
			let mut T = 0.0f32;
			for _ in 0..400 {
				T += Step;
				if T * W >= 1.0 && (a + C * T) * (-W * T).exp() < Eps {
					break;
				}
			}
			return T;
		}
		let Wd = W * (1.0 - Z * Z).sqrt();
		let Amp = (E0 * E0 + ((V0 + Z * W * E0) / Wd).powi(2)).sqrt();
		if Amp <= Eps { 0.0 } else { (Amp / Eps).ln() / (Z * W) }

	}
}

pub const CURVE_REACH: f32 = 7.854;

pub fn curve_with(X: f32, Bounce: f32) -> f32 {

	if !X.is_finite() || X <= 0.0 {
		return 0.0;
	}
	if X >= 1.0 {
		return 1.0;
	}
	let S = Spring::new(1.0, Bounce);
	let Reach = CURVE_REACH / S.omega;
	let At = |X: f32| 1.0 + S.at(-1.0, 0.0, Reach * X).0;
	At(X) / At(1.0)

}

pub fn curve(X: f32) -> f32 {
	curve_with(X, 0.0)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_spring_without_bounce_arrives_without_swinging_past_and_is_nearly_there_after_its_duration() {

		let S = Spring::smooth(240.0);
		let mut Last = 1.0f32;
		for T in 0..=1000 {
			let (E, _) = S.at(1.0, 0.0, T as f32);
			assert!(E <= Last + 1e-6 && E >= 0.0, "at {T}: {E}");
			Last = E;
		}
		assert_eq!(S.at(1.0, 0.0, 0.0), (1.0, 0.0));
		let (Half, _) = S.at(1.0, 0.0, 64.0);
		assert!((Half - 0.5).abs() < 0.02, "half way after about a quarter of the duration: {Half}");
		assert!(S.at(1.0, 0.0, 240.0).0 < 0.015, "within 1.4 % after the duration");
		assert!(S.at(1.0, 0.0, 360.0).0 < 0.001, "within 0.1 % after one and a half");
		assert!(S.at(1.0, 0.0, 24.0).0 > 0.8);

	}

	#[test]
	fn the_closed_form_is_the_same_whatever_the_steps_are() {
		for Bounce in [0.0f32, 0.15, 0.3] {
			let S = Spring::new(240.0, Bounce);
			let Whole = S.at(1.0, 0.0, 300.0);
			let (mut E, mut V) = (1.0f32, 0.0f32);
			for _ in 0..300 {
				(E, V) = S.at(E, V, 1.0);
			}
			assert!((E - Whole.0).abs() < 2e-4 && (V - Whole.1).abs() < 2e-5, "bounce {Bounce}: {E} {V} vs {Whole:?}");
		}
	}

	#[test]
	fn a_spring_turned_around_in_mid_flight_keeps_its_speed_and_does_not_jump() {

		let S = Spring::smooth(240.0);
		let (E, V) = S.at(-1.0, 0.0, 60.0);
		let X = 1.0 + E;
		assert!(V > 0.0 && X > 0.3 && X < 0.7);
		let (X1, V1) = S.at(X, V, 1.0);
		assert!((X1 - X).abs() < 0.02, "no jump");
		assert!(V1 > 0.0 && V1 < V, "still going up, already slowing");
		let Peak = (0..200).map(|T| S.at(X, V, T as f32).0).fold(X, f32::max);
		assert!(Peak > X && Peak < 1.0, "it turns before it would have arrived: {Peak}");
		assert!(S.at(X, V, 600.0).0.abs() < 1e-3);
		assert!((0..800).all(|T| S.at(X, V, T as f32).0 > -1e-6));

	}

	#[test]
	fn bounce_swings_past_the_target_by_what_the_damping_says_and_settles() {

		for (Bounce, Past) in [(0.15f32, 0.0063f32), (0.3, 0.046)] {
			let S = Spring::new(300.0, Bounce);
			let Lowest = (0..2000).map(|T| S.at(1.0, 0.0, T as f32).0).fold(1.0, f32::min);
			assert!((-Lowest - Past).abs() < 0.003, "bounce {Bounce}: {Lowest}");
			assert!(S.at(1.0, 0.0, 2000.0).0.abs() < 1e-4);
		}
		assert_eq!(Spring::new(300.0, 5.0), Spring::new(300.0, MAX_BOUNCE));
		assert_eq!(Spring::new(300.0, -1.0), Spring::smooth(300.0));
		assert_eq!(Spring::new(f32::NAN, f32::NAN), Spring::smooth(1.0));

	}

	#[test]
	fn the_settle_time_is_never_too_early() {

		for Bounce in [0.0f32, 0.15, 0.4] {
			let S = Spring::new(240.0, Bounce);
			for (E0, V0) in [(1.0f32, 0.0f32), (-1.0, 0.0), (0.5, 0.004), (0.2, -0.01), (0.0, 0.01), (-0.7, 0.008)] {
				let T = S.settle_ms(E0, V0, 0.001);
				assert!(T.is_finite() && T >= 0.0 && T < 2_000.0, "{T}");
				for Later in [0.0f32, 1.0, 10.0, 50.0, 200.0, 1_000.0] {
					assert!(S.at(E0, V0, T + Later).0.abs() <= 0.001 + 1e-6, "bounce {Bounce}, from {E0} at {V0}: {} at +{Later}", S.at(E0, V0, T + Later).0);
				}
			}
			assert_eq!(S.settle_ms(0.0, 0.0, 0.001), 0.0, "at rest on the target: nothing to wait for");
		}
		assert!(Spring::smooth(240.0).settle_ms(1.0, 0.0, 0.001) < 400.0);

	}

	#[test]
	fn the_curve_goes_from_0_to_exactly_1_and_without_bounce_never_falls_or_passes_1() {

		assert_eq!((curve(0.0), curve(1.0)), (0.0, 1.0));
		assert_eq!((curve(-3.0), curve(7.0), curve(f32::NAN)), (0.0, 1.0, 0.0));
		let mut Last = 0.0;
		for I in 0..=1000 {
			let U = curve(I as f32 / 1000.0);
			assert!(U >= Last - 1e-6 && (0.0..=1.0).contains(&U), "{I}: {U}");
			Last = U;
		}
		assert!(curve(0.5) > 0.88 && curve(0.25) > 0.55);
		assert!(curve(0.05) < 0.07);
		assert!(1.0 - (1.0f32 - 0.05).powi(3) > 0.14, "(the cubic ease-out leaves at full speed)");
		assert!(1.0 - curve(0.999) < 1e-3);

	}

	#[test]
	fn a_curve_with_bounce_swings_past_1_and_ends_on_it() {

		let Top = (0..=1000).map(|I| curve_with(I as f32 / 1000.0, 0.3)).fold(0.0, f32::max);
		assert!(Top > 1.02 && Top < 1.08, "{Top}");
		assert_eq!(curve_with(1.0, 0.3), 1.0);
		assert!((curve_with(0.999, 0.3) - 1.0).abs() < 0.01);

	}
}

pub(crate) const FIND_PULSES: u32 = 3;
pub(crate) const FIND_PULSE_MS: u64 = 650;
pub(crate) const FIND_STEADY_MS: u64 = 1500;
pub(crate) const FIND_PEAK: f32 = 0.30;

pub(crate) fn find_mark_for(Animated: bool) -> std::time::Duration {
	std::time::Duration::from_millis(if Animated { FIND_PULSE_MS * FIND_PULSES as u64 + 50 } else { FIND_STEADY_MS })
}

pub(crate) fn pulse_opacity(T: f32) -> f32 {

	if !(0.0..1.0).contains(&T) {
		return 0.0;
	}
	let Phase = (T * FIND_PULSES as f32).fract();
	FIND_PEAK * (std::f32::consts::PI * Phase).sin().powi(2)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_wash_is_off_at_both_ends_and_peaks_three_times() {

		assert_eq!(pulse_opacity(0.0), 0.0);
		assert_eq!(pulse_opacity(-0.1), 0.0);
		assert_eq!(pulse_opacity(1.0), 0.0, "ended: nothing is left");
		assert_eq!(pulse_opacity(7.0), 0.0);
		for K in 0..FIND_PULSES {
			let Top = (K as f32 + 0.5) / FIND_PULSES as f32;
			assert!((pulse_opacity(Top) - FIND_PEAK).abs() < 1e-4, "pulse {K}");
			let Bottom = (K as f32 + 1.0) / FIND_PULSES as f32;
			assert!(pulse_opacity(Bottom - 1e-4) < 0.001, "between pulses {K}");
		}
		let Samples: Vec<f32> = (0..300).map(|I| pulse_opacity(I as f32 / 300.0)).collect();
		let Peaks = Samples.windows(3).filter(|W| W[1] > W[0] && W[1] >= W[2] && W[1] > FIND_PEAK * 0.9).count();
		assert_eq!(Peaks, FIND_PULSES as usize);
		assert!(Samples.iter().all(|o| (0.0..=FIND_PEAK + 1e-6).contains(o)));

	}

	#[test]
	fn the_fade_is_smooth() {

		let mut Last = pulse_opacity(0.0);
		for I in 1..=1000 {
			let O = pulse_opacity(I as f32 / 1000.0);
			assert!((O - Last).abs() < 0.01, "a jump at {I}: {Last} -> {O}");
			Last = O;
		}

	}

	#[test]
	fn the_mark_lasts_for_the_pulses_or_one_steady_moment() {

		let Animated = find_mark_for(true);
		assert!(Animated >= std::time::Duration::from_millis(FIND_PULSE_MS * FIND_PULSES as u64), "the timer must not cut the last pulse");
		assert!(Animated <= std::time::Duration::from_millis(2100));
		assert_eq!(find_mark_for(false), std::time::Duration::from_millis(1500));

	}
}

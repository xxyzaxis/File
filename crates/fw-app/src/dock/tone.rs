pub const TO_DARK_TEXT_ABOVE: f32 = 0.58;
pub const TO_LIGHT_TEXT_BELOW: f32 = 0.46;
pub const EASE_MS: u64 = 300;

pub fn wants_light_glass(NowLight: bool, Luma: f32) -> bool {
	if NowLight {
		Luma >= TO_LIGHT_TEXT_BELOW
	} else {
		Luma > TO_DARK_TEXT_ABOVE
	}
}

pub fn ease(ElapsedMs: u64) -> f32 {

	let T = (ElapsedMs as f32 / EASE_MS as f32).clamp(0.0, 1.0);
	T * T * (3.0 - 2.0 * T)

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
	system_dark: bool,
	light: bool,
	from: f32,
	to: f32,
	since_ms: u64,
}

impl Tone {
	pub fn new(SystemDark: bool) -> Tone {

		let To = if SystemDark { 0.0 } else { 1.0 };
		Tone { system_dark: SystemDark, light: !SystemDark, from: To, to: To, since_ms: 0 }

	}

	pub fn glass_dark(&self) -> bool {
		!self.light
	}

	#[cfg(test)]
	pub fn wants_light(&self) -> bool {
		self.light
	}

	pub fn mix(&self, NowMs: u64) -> f32 {

		if self.from == self.to {
			return self.to;
		}
		self.from + (self.to - self.from) * ease(NowMs.saturating_sub(self.since_ms))

	}

	pub fn settled(&self, NowMs: u64) -> bool {
		self.from == self.to || NowMs.saturating_sub(self.since_ms) >= EASE_MS
	}

	fn retarget(&mut self, Light: bool, NowMs: u64) {

		if Light == self.light {
			return;
		}
		self.from = self.mix(NowMs);
		self.to = if Light { 1.0 } else { 0.0 };
		self.since_ms = NowMs;
		self.light = Light;

	}

	pub fn set_system(&mut self, Dark: bool, BackdropKnown: bool, NowMs: u64) -> bool {

		self.system_dark = Dark;
		if BackdropKnown {
			return false;
		}
		let Before = self.light;
		self.retarget(!Dark, NowMs);
		Before != self.light

	}

	pub fn set_forced(&mut self, Dark: bool, NowMs: u64) -> bool {

		let Before = self.light;
		self.retarget(!Dark, NowMs);
		Before != self.light

	}

	pub fn feed(&mut self, Luma: Option<f32>, NowMs: u64) -> bool {

		let Before = self.light;
		let Want = match Luma {
			Some(L) if L.is_finite() => wants_light_glass(self.light, L),
			_ => !self.system_dark,
		};
		self.retarget(Want, NowMs);
		Before != self.light

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn it_starts_from_the_system_theme() {

		assert!(!Tone::new(true).wants_light(), "a dark system: dark glass, light text");
		assert!(Tone::new(true).glass_dark());
		assert!(Tone::new(false).wants_light());
		assert!(!Tone::new(false).glass_dark());
		assert_eq!(Tone::new(true).mix(0), 0.0);
		assert_eq!(Tone::new(false).mix(12_345), 1.0);
		assert!(Tone::new(true).settled(0));

	}

	#[test]
	fn the_thresholds_are_the_agreed_ones() {

		assert_eq!(TO_DARK_TEXT_ABOVE, 0.58);
		assert_eq!(TO_LIGHT_TEXT_BELOW, 0.46);
		assert_eq!(EASE_MS, 300);

	}

	#[test]
	fn a_bright_page_turns_the_text_dark_only_above_the_upper_line() {

		assert!(!wants_light_glass(false, 0.58), "exactly on the line is not above it");
		assert!(wants_light_glass(false, 0.5801));
		assert!(!wants_light_glass(false, 0.0));
		assert!(wants_light_glass(false, 1.0));

	}

	#[test]
	fn it_turns_back_only_below_the_lower_line() {

		assert!(wants_light_glass(true, 0.46), "exactly on the line is not below it");
		assert!(!wants_light_glass(true, 0.4599));
		assert!(wants_light_glass(true, 1.0));

	}

	#[test]
	fn between_the_lines_it_stays_as_it_is() {
		for L in [0.47, 0.5, 0.52, 0.57] {
			assert!(!wants_light_glass(false, L), "dark text is not wanted at {L} when it was light text");
			assert!(wants_light_glass(true, L), "light text is not wanted at {L} when it was dark text");
		}
	}

	#[test]
	fn a_value_wandering_across_the_band_changes_it_twice_not_many_times() {

		let mut T = Tone::new(true);
		let mut Changes = 0;
		for (I, L) in [0.30, 0.50, 0.56, 0.52, 0.59, 0.55, 0.50, 0.47, 0.57, 0.50, 0.45, 0.50, 0.55].into_iter().enumerate() {
			Changes += usize::from(T.feed(Some(L), I as u64 * 250));
		}
		assert_eq!(Changes, 2, "to dark text at 0.59, back at 0.45");
		assert!(!T.wants_light());

	}

	#[test]
	fn a_nan_changes_nothing_but_falls_back_to_the_system() {

		let mut T = Tone::new(true);
		T.feed(Some(0.9), 0);
		assert!(T.wants_light());
		assert!(T.feed(Some(f32::NAN), 1000));
		assert!(!T.wants_light());

	}

	#[test]
	fn the_system_decides_while_nothing_is_known_and_again_when_the_glass_goes() {

		let mut T = Tone::new(false);
		assert!(T.wants_light(), "light system");
		assert!(!T.feed(None, 100), "nothing known: still the system's");
		assert!(T.feed(Some(0.1), 200));
		assert!(!T.wants_light());
		assert!(T.feed(None, 5_000));
		assert!(T.wants_light());

	}

	#[test]
	fn a_new_system_theme_matters_only_while_the_backdrop_is_not_known() {

		let mut T = Tone::new(true);
		assert!(T.set_system(false, false, 10), "no glass: the island follows the theme");
		assert!(T.wants_light());
		let mut T = Tone::new(true);
		T.feed(Some(0.9), 0);
		assert!(!T.set_system(false, true, 10));
		assert!(T.wants_light(), "the bright page still decides");
		assert!(T.feed(Some(0.1), 20));
		assert!(!T.wants_light());
		assert!(T.feed(None, 30), "and without a brightness the new theme (light) decides");
		assert!(T.wants_light());

	}

	#[test]
	fn the_change_is_eased_over_300_ms() {

		let mut T = Tone::new(true);
		T.feed(Some(0.9), 1_000);
		assert_eq!(T.mix(1_000), 0.0, "it starts where it was");
		let Mid = T.mix(1_150);
		assert!((Mid - 0.5).abs() < 1e-6, "half way at half the time: {Mid}");
		assert!(T.mix(1_075) < 0.25 && T.mix(1_225) > 0.75, "slow at both ends");
		assert_eq!(T.mix(1_300), 1.0);
		assert_eq!(T.mix(9_999), 1.0);
		assert!(!T.settled(1_000) && !T.settled(1_299));
		assert!(T.settled(1_300));
		let mut Last = 0.0;
		for Ms in (1_000..1_400).step_by(10) {
			let M = T.mix(Ms);
			assert!((0.0..=1.0).contains(&M) && M >= Last);
			Last = M;
		}

	}

	#[test]
	fn a_change_that_arrives_mid_ease_starts_from_where_the_mix_is() {

		let mut T = Tone::new(true);
		T.feed(Some(0.9), 0);
		let At = T.mix(150);
		assert!((At - 0.5).abs() < 1e-6);
		assert!(T.feed(Some(0.1), 150));
		assert!((T.mix(150) - At).abs() < 1e-6, "no jump");
		assert!(T.mix(300) < At, "on its way back");
		assert_eq!(T.mix(450), 0.0);

	}

	#[test]
	fn feeding_the_same_value_again_changes_nothing_and_costs_no_redraw() {

		let mut T = Tone::new(true);
		T.feed(Some(0.9), 0);
		let Copy = T;
		for I in 1..10 {
			assert!(!T.feed(Some(0.9), I * 250));
		}
		assert_eq!(T, Copy, "not even the easing is restarted");

	}

	#[test]
	fn set_forced_eases_preserves_system_and_is_idempotent() {

		let mut T = Tone::new(true);
		assert!(T.glass_dark());
		let Copy = T;
		assert!(!T.set_forced(true, 100));
		assert_eq!(T, Copy);
		assert!(T.set_forced(false, 1_000));
		assert!(T.wants_light());
		assert!(!T.glass_dark());
		assert_eq!(T.mix(1_000), 0.0);
		assert!((T.mix(1_000 + EASE_MS / 2) - 0.5).abs() < 1e-6);
		assert!(!T.settled(1_000 + EASE_MS - 1));
		assert_eq!(T.mix(1_000 + EASE_MS), 1.0);
		assert!(T.settled(1_000 + EASE_MS));
		let Settled = T;
		assert!(!T.set_forced(false, 2_000));
		assert_eq!(T, Settled);
		assert!(T.feed(None, 3_000));
		assert!(!T.wants_light());
		assert!(T.glass_dark());
		assert!((T.mix(3_000 + EASE_MS / 2) - 0.5).abs() < 1e-6);
		assert_eq!(T.mix(3_000 + EASE_MS), 0.0);

	}
}

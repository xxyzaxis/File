use super::spring::{MAX_STEP, RectSpring};
use super::{LensSpec, MAX_LENSES};
use super::gpu::{LensDraw, LensList};

pub(super) const FADE_SECS: f32 = 0.12;

struct Slot {
	key: u64,
	rect: RectSpring,
	clip: [f32; 4],
	radius: f32,
	fade: f32,
	fade_to: f32,
	grow: f32,
}

pub(super) struct LensSet {
	slots: [Option<Slot>; MAX_LENSES],
}

fn smooth(X: f32) -> f32 {

	let X = X.clamp(0.0, 1.0);
	X * X * (3.0 - 2.0 * X)

}

fn usable(S: &LensSpec) -> bool {
	S.rect.iter().chain(&S.clip).chain([&S.radius]).all(|V| V.is_finite()) && S.rect[2] > 0.0 && S.rect[3] > 0.0 && S.radius >= 0.0
}

impl LensSet {
	pub(super) fn new() -> LensSet {
		LensSet { slots: std::array::from_fn(|_| None) }
	}

	#[cfg(test)]
	pub(super) fn is_empty(&self) -> bool {
		self.slots.iter().all(Option::is_none)
	}

	pub(super) fn set(&mut self, Slot: usize, Lens: Option<LensSpec>, Animate: bool) {

		let Some(Place) = self.slots.get_mut(Slot) else { return };
		match (Place.as_mut(), Lens.filter(usable)) {
			(None, Some(S)) => {
				let V = if Animate { 0.0 } else { 1.0 };
				*Place = Some(Slot { key: S.key, rect: RectSpring::at(S.rect), clip: S.clip, radius: S.radius, fade: V, fade_to: 1.0, grow: V });
			}
			(Some(Sl), Some(S)) => {
				Sl.clip = S.clip;
				Sl.radius = S.radius;
				Sl.fade_to = 1.0;
				if !Animate {
					Sl.fade = 1.0;
					Sl.grow = 1.0;
				}
				if S.key == Sl.key {
					if Sl.rect.settled() {
						Sl.rect.snap(S.rect);
					} else {
						Sl.rect.follow(S.rect);
					}
				} else {
					Sl.key = S.key;
					if Animate {
						Sl.rect.slide_to(S.rect);
					} else {
						Sl.rect.snap(S.rect);
					}
				}
			}
			(Some(Sl), None) => {
				if Animate {
					Sl.fade_to = 0.0;
				} else {
					*Place = None;
				}
			}
			(None, None) => {}
		}

	}

	pub(super) fn occupied(&self) -> bool {
		self.slots.iter().any(Option::is_some)
	}

	pub(super) fn animating(&self) -> bool {
		self.slots.iter().flatten().any(|S| !S.rect.settled() || S.fade != S.fade_to || S.grow < 1.0)
	}

	pub(super) fn advance(&mut self, Dt: f32) {

		let Dt = if Dt.is_finite() { Dt.clamp(0.0, MAX_STEP) } else { 0.0 };
		let D = Dt / FADE_SECS;
		for Place in &mut self.slots {
			let Some(S) = Place else { continue };
			S.rect.step(Dt);
			S.fade = if S.fade < S.fade_to { (S.fade + D).min(S.fade_to) } else { (S.fade - D).max(S.fade_to) };
			S.grow = (S.grow + D).min(1.0);
			if S.fade_to == 0.0 && S.fade <= 0.0 {
				*Place = None;
			}
		}

	}

	pub(super) fn draw_list(&self) -> LensList {
		LensList::from_draws(self.slots.iter().flatten().map(|S| {
			let [X, Y, W, H] = S.rect.rect();
			let K = 0.92f32 + (1.0 - 0.92f32) * smooth(S.grow);
			let (Nw, Nh) = (W * K, H * K);
			LensDraw { rect: [X + (W - Nw) * 0.5, Y + (H - Nh) * 0.5, Nw, Nh], clip: S.clip, radius: S.radius * K, opacity: smooth(S.fade) }
		}))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn spec(Key: u64, Y: f32) -> LensSpec {
		LensSpec { key: Key, rect: [16.0, Y, 220.0, 36.0], clip: [0.0, 0.0, 260.0, 600.0], radius: 18.0 }
	}

	fn settle(L: &mut LensSet) -> usize {

		let mut N = 0;
		while L.animating() && N < 1000 {
			L.advance(1.0 / 120.0);
			N += 1;
		}
		N

	}

	#[test]
	fn a_new_lens_fades_in_and_grows_and_then_rests() {

		let mut L = LensSet::new();
		L.set(1, Some(spec(1, 100.0)), true);
		assert!(L.animating());
		let First = L.draw_list();
		assert_eq!(First.n, 0, "at opacity 0 nothing is drawn yet");
		L.advance(1.0 / 120.0);
		L.advance(1.0 / 120.0);
		let Early = L.draw_list();
		assert_eq!(Early.n, 1);
		assert!(Early.l[0].opacity > 0.0 && Early.l[0].opacity < 0.2);
		assert!(Early.l[0].rect[2] < 220.0 && Early.l[0].rect[2] > 220.0 * 0.92f32 - 0.01, "it grows from 92 % of its size");
		let Steps = settle(&mut L);
		assert!((12..=16).contains(&Steps), "about 120 ms at 120 Hz, took {Steps} steps");
		let Done = L.draw_list();
		assert_eq!(Done.l[0], LensDraw { rect: [16.0, 100.0, 220.0, 36.0], clip: [0.0, 0.0, 260.0, 600.0], radius: 18.0, opacity: 1.0 });
		assert!(!L.animating(), "a lens at rest asks for no redraw");

	}

	#[test]
	fn without_animation_it_is_simply_there_and_gone() {

		let mut L = LensSet::new();
		L.set(0, Some(spec(7, 50.0)), false);
		assert!(!L.animating());
		assert_eq!(L.draw_list().l[0].opacity, 1.0);
		L.set(0, Some(spec(8, 300.0)), false);
		assert!(!L.animating(), "another key without animation jumps");
		assert_eq!(L.draw_list().l[0].rect[1], 300.0);
		L.set(0, None, false);
		assert!(L.is_empty());
		assert_eq!(L.draw_list().n, 0);

	}

	#[test]
	fn another_key_slides_and_the_same_key_follows() {

		let mut L = LensSet::new();
		L.set(0, Some(spec(1, 120.0)), false);
		L.set(0, Some(spec(2, 264.0)), true);
		assert!(L.animating());
		L.advance(1.0 / 60.0);
		L.advance(1.0 / 60.0);
		let Mid = L.draw_list().l[0].rect;
		assert!(Mid[1] > 120.0 && Mid[1] < 264.0, "on its way");
		L.set(0, Some(spec(2, 300.0)), true);
		assert_eq!(L.draw_list().l[0].rect, Mid);
		settle(&mut L);
		assert_eq!(L.draw_list().l[0].rect, [16.0, 300.0, 220.0, 36.0]);
		L.set(0, Some(spec(2, 280.0)), true);
		assert!(!L.animating());
		assert_eq!(L.draw_list().l[0].rect, [16.0, 280.0, 220.0, 36.0]);

	}

	#[test]
	fn none_fades_out_and_a_fading_lens_can_come_back() {

		let mut L = LensSet::new();
		L.set(2, Some(spec(1, 100.0)), false);
		L.set(2, None, true);
		L.advance(0.06);
		let Half = L.draw_list().l[0].opacity;
		assert!(Half > 0.3 && Half < 0.7, "half way out: {Half}");
		L.set(2, Some(spec(1, 100.0)), true);
		settle(&mut L);
		assert_eq!(L.draw_list().l[0].opacity, 1.0);
		L.set(2, None, true);
		settle(&mut L);
		assert!(L.is_empty() && !L.animating());

	}

	#[test]
	fn slots_are_independent_and_bad_input_is_ignored() {

		let mut L = LensSet::new();
		L.set(3, Some(spec(1, 10.0)), false);
		L.set(0, Some(spec(2, 60.0)), false);
		L.set(MAX_LENSES, Some(spec(3, 60.0)), false);
		L.set(1, Some(LensSpec { rect: [f32::NAN, 0.0, 10.0, 10.0], ..spec(4, 0.0) }), false);
		L.set(1, Some(LensSpec { rect: [0.0, 0.0, 0.0, 10.0], ..spec(5, 0.0) }), false);
		let D = L.draw_list();
		assert_eq!(D.n, 2);
		assert_eq!((D.l[0].rect[1], D.l[1].rect[1]), (60.0, 10.0), "in slot order");
		L.set(0, None, false);
		assert_eq!(L.draw_list().n, 1);
		L.set(3, Some(spec(9, 500.0)), true);
		L.advance(f32::NAN);
		L.advance(1e9);
		assert!(L.draw_list().l[0].rect.iter().all(|v| v.is_finite()));

	}

	#[test]
	fn an_unusable_spec_for_an_occupied_slot_takes_the_lens_off() {

		let mut L = LensSet::new();
		L.set(0, Some(spec(1, 40.0)), false);
		assert!(L.occupied());
		L.set(0, Some(LensSpec { rect: [16.0, 40.0, 0.0, 36.0], ..spec(1, 40.0) }), true);
		settle(&mut L);
		assert!(L.is_empty() && !L.occupied());
		L.set(0, Some(spec(1, 40.0)), false);
		L.set(0, Some(LensSpec { radius: f32::NAN, ..spec(1, 40.0) }), false);
		assert!(L.is_empty(), "without animation it is gone at once");

	}
}

pub(super) const OMEGA_LEAD: f32 = 22.0;
pub(super) const OMEGA_TRAIL: f32 = 15.0;
pub(super) const ZETA: f32 = 0.82;
pub(super) const MAX_STEP: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spring {
	pub pos: f32,
	pub vel: f32,
	pub target: f32,
	pub omega: f32,
}

impl Spring {
	pub(super) fn at(X: f32) -> Spring {
		Spring { pos: X, vel: 0.0, target: X, omega: OMEGA_LEAD }
	}

	pub(super) fn step(&mut self, Dt: f32) {

		let Dt = if Dt.is_finite() { Dt.clamp(0.0, MAX_STEP) } else { 0.0 };
		if Dt == 0.0 {
			return;
		}
		let (W, Z) = (self.omega, ZETA);
		let Wd = W * (1.0 - Z * Z).sqrt();
		let E0 = self.pos - self.target;
		let V0 = self.vel;
		let Decay = (-Z * W * Dt).exp();
		let (S, C) = (Wd * Dt).sin_cos();
		let B = (V0 + Z * W * E0) / Wd;
		self.pos = self.target + Decay * (E0 * C + B * S);
		self.vel = Decay * (V0 * C - (W * W * E0 + Z * W * V0) / Wd * S);

	}

	pub(super) fn rested(&self) -> bool {
		(self.pos - self.target).abs() < 0.25f32 && self.vel.abs() < 1.0f32
	}

	fn snap(&mut self, X: f32) {

		self.pos = X;
		self.vel = 0.0;
		self.target = X;

	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RectSpring {
	pub e: [Spring; 4],
}

fn edges(R: [f32; 4]) -> [f32; 4] {
	[R[0], R[1], R[0] + R[2], R[1] + R[3]]
}

impl RectSpring {
	pub(super) fn at(R: [f32; 4]) -> RectSpring {
		RectSpring { e: edges(R).map(Spring::at) }
	}

	pub(super) fn snap(&mut self, R: [f32; 4]) {
		for (S, X) in self.e.iter_mut().zip(edges(R)) {
			S.snap(X);
		}
	}

	pub(super) fn follow(&mut self, R: [f32; 4]) {
		for (S, X) in self.e.iter_mut().zip(edges(R)) {
			S.target = X;
		}
	}

	pub(super) fn slide_to(&mut self, R: [f32; 4]) {

		let Old = self.target_rect();
		let (Dx, Dy) = ((R[0] + R[2] * 0.5) - (Old[0] + Old[2] * 0.5), (R[1] + R[3] * 0.5) - (Old[1] + Old[3] * 0.5));
		let Lead = |D: f32| -> (f32, f32) {
			if D > 0.5f32 {
				(OMEGA_TRAIL, OMEGA_LEAD)
			} else if D < -0.5f32 {
				(OMEGA_LEAD, OMEGA_TRAIL)
			} else {
				(OMEGA_LEAD, OMEGA_LEAD)
			}
		};
		let (Lx, Rx) = Lead(Dx);
		let (Ty, By) = Lead(Dy);
		for ((S, X), W) in self.e.iter_mut().zip(edges(R)).zip([Lx, Ty, Rx, By]) {
			S.target = X;
			S.omega = W;
		}

	}

	pub(super) fn step(&mut self, Dt: f32) {

		for S in &mut self.e {
			S.step(Dt);
		}
		if self.rested() {
			let T = self.target_rect();
			self.snap(T);
		}

	}

	pub(super) fn rested(&self) -> bool {
		self.e.iter().all(Spring::rested)
	}

	pub(super) fn settled(&self) -> bool {
		self.e.iter().all(|S| S.pos == S.target && S.vel == 0.0)
	}

	pub(super) fn rect(&self) -> [f32; 4] {

		let [L, T, R, B] = self.e.map(|S| S.pos);
		[L, T, (R - L).max(0.0), (B - T).max(0.0)]

	}

	pub(super) fn target_rect(&self) -> [f32; 4] {

		let [L, T, R, B] = self.e.map(|S| S.target);
		[L, T, (R - L).max(0.0), (B - T).max(0.0)]

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const FROM: [f32; 4] = [16.0, 120.0, 220.0, 36.0];
	const DOWN: [f32; 4] = [16.0, 264.0, 220.0, 36.0];

	fn run(From: [f32; 4], To: [f32; 4], Hz: f32) -> (f32, f32, f32) {

		let mut S = RectSpring::at(From);
		S.slide_to(To);
		let Dt = 1.0 / Hz;
		let (mut Near, mut Over) = (f32::NAN, 0.0f32);
		for I in 1..(4.0 * Hz) as usize {
			S.step(Dt);
			let T = I as f32 * Dt;
			for (K, E) in S.e.iter().enumerate() {
				let Travel = edges(To)[K] - edges(From)[K];
				Over = Over.max((E.pos - E.target) * Travel.signum() * if Travel == 0.0 { 0.0 } else { 1.0 });
			}
			if Near.is_nan() && S.e.iter().all(|E| (E.pos - E.target).abs() < 0.25f32) {
				Near = T;
			}
			if S.rested() {
				return (Near, T, Over);
			}
		}
		(Near, f32::INFINITY, Over)

	}

	#[test]
	fn reaches_the_target_exactly() {
		for Hz in [60.0, 120.0, 240.0] {
			let mut S = RectSpring::at(FROM);
			S.slide_to(DOWN);
			for _ in 0..(3.0 * Hz) as usize {
				S.step(1.0 / Hz);
			}
			assert!(S.rested());
			assert_eq!(S.rect(), DOWN, "a lens at rest sits exactly on its target ({Hz} Hz)");
			let Before = S.rect();
			S.step(1.0 / Hz);
			assert_eq!(S.rect(), Before, "and does not move any more");
		}
	}

	#[test]
	fn leading_edge_is_ahead_of_the_trailing_edge() {

		for (From, To, Lead, Trail) in [(FROM, DOWN, 3usize, 1usize), (DOWN, FROM, 1, 3)] {
			let mut S = RectSpring::at(From);
			S.slide_to(To);
			let Dist = edges(To)[Lead] - edges(From)[Lead];
			let mut Checked = 0;
			for _ in 0..24 {
				S.step(1.0 / 120.0);
				let Done = |K: usize| (S.e[K].pos - edges(From)[K]) / Dist;
				if Done(Lead) < 0.9 {
					assert!(Done(Lead) > Done(Trail), "the leading edge must be ahead ({} vs {})", Done(Lead), Done(Trail));
					Checked += 1;
				}
			}
			assert!(Checked > 5);
		}
		let mut S = RectSpring::at(FROM);
		S.slide_to(DOWN);
		let mut Tallest = 0.0f32;
		for _ in 0..60 {
			S.step(1.0 / 120.0);
			Tallest = Tallest.max(S.rect()[3]);
		}
		assert!(Tallest > FROM[3] + 20.0, "the drop stretches (tallest {Tallest})");

	}

	#[test]
	fn small_overshoot_and_quick_settle_at_every_rate() {
		for Hz in [60.0, 120.0, 240.0] {
			for To in [DOWN, [16.0, 156.0, 220.0, 36.0], [16.0, 120.0 - 144.0, 220.0, 36.0], [100.0, 120.0, 220.0, 36.0], [16.0, 120.0, 180.0, 60.0]] {
				let Dist = To.iter().zip(FROM).map(|(A, B)| (A - B).abs()).fold(0.0f32, f32::max);
				let (Near, Rest, Over) = run(FROM, To, Hz);
				assert!(Over < 0.06 * Dist, "overshoot {Over} px of {Dist} px at {Hz} Hz");
				assert!(Near < 0.6, "within 0.25 px only after {Near} s at {Hz} Hz for {To:?}");
				assert!(Rest < 0.8, "at rest only after {Rest} s at {Hz} Hz for {To:?}");
			}
		}
	}

	#[test]
	fn never_not_a_number_whatever_the_steps() {

		let mut S = RectSpring::at(FROM);
		let mut X = 12345u32;
		for I in 0..5000 {
			X = X.wrapping_mul(1664525).wrapping_add(1013904223);
			let R = |K: u32| ((X >> K) & 0xff) as f32;
			if I % 7 == 0 {
				S.slide_to([R(0) * 3.0, R(8) * 3.0, 10.0 + R(16), 10.0 + R(24)]);
			}
			let Dt = [0.0, 1e-6, 0.004, 0.0083, 0.016, 0.5, 60.0][(X >> 5) as usize % 7];
			S.step(Dt);
			for E in S.e {
				assert!(E.pos.is_finite() && E.vel.is_finite());
			}
			let Rect = S.rect();
			assert!(Rect.iter().all(|v| v.is_finite()) && Rect[2] >= 0.0 && Rect[3] >= 0.0);
		}
		S.slide_to(DOWN);
		for Bad in [-1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
			let Before = S.e;
			S.step(Bad);
			assert!(S.rect().iter().all(|v| v.is_finite()), "step({Bad})");
			assert_eq!(S.e, Before, "a step that is not a time moves nothing (step({Bad}))");
		}

	}

	#[test]
	fn a_stall_does_not_jump_to_the_end() {

		let mut S = RectSpring::at(FROM);
		S.slide_to(DOWN);
		S.step(2.0);
		assert!(S.rect()[1] < DOWN[1] - 40.0, "one step is cut to {MAX_STEP} s, the slide goes on afterwards (top edge at {})", S.rect()[1]);

	}

	#[test]
	fn retarget_in_mid_flight_is_continuous() {

		let mut S = RectSpring::at(FROM);
		S.slide_to(DOWN);
		for _ in 0..14 {
			S.step(1.0 / 120.0);
		}
		let (Rect, Vel) = (S.rect(), S.e.map(|E| E.vel));
		assert!(Vel.iter().any(|v| v.abs() > 100.0), "the slide is under way");
		S.slide_to([16.0, 60.0, 220.0, 36.0]);
		assert_eq!(S.rect(), Rect, "position unchanged by a retarget");
		assert_eq!(S.e.map(|E| E.vel), Vel, "velocity unchanged by a retarget");
		S.step(1.0 / 120.0);
		for (K, E) in S.e.iter().enumerate() {
			let Before = [Rect[0], Rect[1], Rect[0] + Rect[2], Rect[1] + Rect[3]][K];
			assert!((E.pos - Before).abs() < 12.0, "edge {K} jumped by {} px in one step", (E.pos - Before).abs());
		}
		let mut F = RectSpring::at(FROM);
		F.slide_to(DOWN);
		for _ in 0..14 {
			F.step(1.0 / 120.0);
		}
		let (Rect, Vel) = (F.rect(), F.e.map(|E| E.vel));
		F.follow([16.0, 280.0, 220.0, 36.0]);
		assert_eq!((F.rect(), F.e.map(|E| E.vel)), (Rect, Vel));

	}

	#[test]
	fn size_change_without_travel_is_stiff_on_both_edges() {

		let mut S = RectSpring::at(FROM);
		S.slide_to([16.0, 108.0, 220.0, 60.0]);
		assert_eq!(S.e[1].omega, OMEGA_LEAD);
		assert_eq!(S.e[3].omega, OMEGA_LEAD);
		S.slide_to(DOWN);
		assert_eq!((S.e[3].omega, S.e[1].omega), (OMEGA_LEAD, OMEGA_TRAIL));
		S.snap(DOWN);
		S.slide_to(FROM);
		assert_eq!((S.e[3].omega, S.e[1].omega), (OMEGA_TRAIL, OMEGA_LEAD));

	}

	#[test]
	fn closed_form_matches_a_fine_numerical_integration() {

		let mut A = Spring::at(0.0);
		A.target = 100.0;
		A.omega = OMEGA_TRAIL;
		let mut B = A;
		for _ in 0..30 {
			A.step(1.0 / 60.0);
		}
		for _ in 0..500 {
			B.vel += (-2.0 * ZETA * B.omega * B.vel - B.omega * B.omega * (B.pos - B.target)) * 0.001;
			B.pos += B.vel * 0.001;
		}
		assert!((A.pos - B.pos).abs() < 0.5, "{} vs {}", A.pos, B.pos);
		assert!((A.vel - B.vel).abs() < 2.0, "{} vs {}", A.vel, B.vel);

	}
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
	pub x: f32,
	pub y: f32,
	pub w: f32,
	pub h: f32,
}

impl Rect {
	pub fn new(X: f32, Y: f32, W: f32, H: f32) -> Rect {
		Rect { x: X, y: Y, w: W, h: H }
	}

	pub fn area(&self) -> f32 {
		self.w * self.h
	}

	pub fn inset(&self, D: f32) -> Rect {

		let W = (self.w - 2.0 * D).max(0.0);
		let H = (self.h - 2.0 * D).max(0.0);
		Rect { x: self.x + (self.w - W) / 2.0, y: self.y + (self.h - H) / 2.0, w: W, h: H }

	}
}

fn worst(Row: &[f64], Sum: f64, Side: f64) -> f64 {

	if Sum <= 0.0 || Side <= 0.0 {
		return f64::MAX;
	}
	let (mut Min, mut Max) = (f64::MAX, 0.0f64);
	for &A in Row {
		Min = Min.min(A);
		Max = Max.max(A);
	}
	let S2 = Side * Side;
	((S2 * Max) / (Sum * Sum)).max((Sum * Sum) / (S2 * Min))

}

pub fn squarify(Weights: &[u64], Bounds: Rect) -> Vec<Rect> {

	let mut Out = vec![Rect::new(Bounds.x, Bounds.y, 0.0, 0.0); Weights.len()];
	let Total: f64 = Weights.iter().map(|&W| W as f64).sum();
	if Total <= 0.0 || Bounds.w <= 0.0 || Bounds.h <= 0.0 {
		return Out;
	}
	let Scale = Bounds.area() as f64 / Total;
	let (mut X, mut Y, mut W, mut H) = (Bounds.x as f64, Bounds.y as f64, Bounds.w as f64, Bounds.h as f64);
	let Areas: Vec<f64> = Weights.iter().map(|&V| V as f64 * Scale).collect();
	let N = Areas.iter().position(|&A| A <= 0.0).unwrap_or(Areas.len());
	let mut I = 0;
	while I < N {
		let Side = W.min(H);
		let mut J = I + 1;
		let mut Sum = Areas[I];
		while J < N {
			let Next = Sum + Areas[J];
			if worst(&Areas[I..=J], Next, Side) <= worst(&Areas[I..J], Sum, Side) {
				Sum = Next;
				J += 1;
			} else {
				break;
			}
		}
		let Last = J == N;
		if W >= H {
			let Cw = if Last { W } else { (Sum / H).min(W) };
			let mut Cy = Y;
			for K in I..J {
				let Ch = if K == J - 1 { Y + H - Cy } else { Areas[K] / Cw };
				Out[K] = Rect::new(X as f32, Cy as f32, Cw as f32, Ch as f32);
				Cy += Ch;
			}
			X += Cw;
			W -= Cw;
		} else {
			let Rh = if Last { H } else { (Sum / W).min(H) };
			let mut Cx = X;
			for K in I..J {
				let Cw = if K == J - 1 { X + W - Cx } else { Areas[K] / Rh };
				Out[K] = Rect::new(Cx as f32, Y as f32, Cw as f32, Rh as f32);
				Cx += Cw;
			}
			Y += Rh;
			H -= Rh;
		}
		I = J;
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	fn overlap(A: &Rect, B: &Rect) -> f32 {

		let W = (A.x + A.w).min(B.x + B.w) - A.x.max(B.x);
		let H = (A.y + A.h).min(B.y + B.h) - A.y.max(B.y);
		if W > 0.0 && H > 0.0 { W * H } else { 0.0 }

	}

	fn check(Weights: &[u64], Bounds: Rect) {

		let R = squarify(Weights, Bounds);
		assert_eq!(R.len(), Weights.len());
		let Total: u64 = Weights.iter().sum();
		let mut Sum = 0.0;
		for (I, (Rc, &W)) in R.iter().zip(Weights).enumerate() {
			let Want = Bounds.area() * (W as f32 / Total as f32);
			assert!((Rc.area() - Want).abs() <= Want * 0.001 + 0.05, "item {I}: area {} want {Want}", Rc.area());
			assert!(Rc.x >= Bounds.x - 0.01 && Rc.y >= Bounds.y - 0.01);
			assert!(Rc.x + Rc.w <= Bounds.x + Bounds.w + 0.01 && Rc.y + Rc.h <= Bounds.y + Bounds.h + 0.01);
			Sum += Rc.area();
		}
		assert!((Sum - Bounds.area()).abs() <= Bounds.area() * 0.001, "fill: {Sum} of {}", Bounds.area());
		for A in 0..R.len() {
			for B in A + 1..R.len() {
				assert!(overlap(&R[A], &R[B]) <= 0.5, "overlap {A}/{B}: {:?} {:?}", R[A], R[B]);
			}
		}

	}

	#[test]
	fn fills_the_area_without_overlap() {

		check(&[6, 6, 4, 3, 2, 2, 1], Rect::new(0.0, 0.0, 600.0, 400.0));
		check(&[100, 50, 25, 12, 6, 3, 1, 1, 1], Rect::new(10.0, 20.0, 300.0, 700.0));
		check(&[1], Rect::new(0.0, 0.0, 50.0, 80.0));
		let Many: Vec<u64> = (1..=500u64).rev().collect();
		check(&Many, Rect::new(0.0, 0.0, 1000.0, 600.0));

	}

	#[test]
	fn zero_weights_and_empty_bounds() {

		let R = squarify(&[10, 5, 0, 0], Rect::new(0.0, 0.0, 100.0, 100.0));
		assert_eq!(R[2].area(), 0.0);
		assert!((R[0].area() + R[1].area() - 10000.0).abs() < 1.0);
		assert!(squarify(&[], Rect::new(0.0, 0.0, 10.0, 10.0)).is_empty());
		assert!(squarify(&[1, 2], Rect::new(0.0, 0.0, 0.0, 10.0)).iter().all(|R| R.area() == 0.0));

	}

	#[test]
	fn shapes_stay_reasonable() {

		let R = squarify(&[6, 6, 4, 3, 2, 2, 1], Rect::new(0.0, 0.0, 600.0, 400.0));
		for Rc in &R {
			let Ar = (Rc.w / Rc.h).max(Rc.h / Rc.w);
			assert!(Ar < 4.0, "{Rc:?}");
		}

	}
}

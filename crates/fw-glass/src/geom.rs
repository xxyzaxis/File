#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rc {
	pub l: i32,
	pub t: i32,
	pub r: i32,
	pub b: i32,
}

impl Rc {
	pub(super) const fn new(L: i32, T: i32, R: i32, B: i32) -> Rc {
		Rc { l: L, t: T, r: R, b: B }
	}

	pub(super) fn xywh(X: i32, Y: i32, W: u32, H: u32) -> Rc {

		let End = |P: i32, N: u32| (P as i64 + N as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
		Rc { l: X, t: Y, r: End(X, W), b: End(Y, H) }

	}

	pub(super) fn is_empty(&self) -> bool {
		self.r <= self.l || self.b <= self.t
	}

	pub(super) fn intersect(&self, O: &Rc) -> Rc {
		Rc { l: self.l.max(O.l), t: self.t.max(O.t), r: self.r.min(O.r), b: self.b.min(O.b) }
	}

	pub(super) fn meets(&self, O: &Rc) -> bool {
		!self.intersect(O).is_empty()
	}
}

pub(super) fn minus(A: Rc, B: Rc) -> Vec<Rc> {

	if A.is_empty() {
		return Vec::new();
	}
	let I = A.intersect(&B);
	if I.is_empty() {
		return vec![A];
	}
	let mut Out = Vec::with_capacity(4);
	if I.t > A.t {
		Out.push(Rc::new(A.l, A.t, A.r, I.t));
	}
	if I.l > A.l {
		Out.push(Rc::new(A.l, I.t, I.l, I.b));
	}
	if I.r < A.r {
		Out.push(Rc::new(I.r, I.t, A.r, I.b));
	}
	if I.b < A.b {
		Out.push(Rc::new(A.l, I.b, A.r, A.b));
	}
	Out

}

pub(super) fn covered_by(Target: Rc, Covers: &[Rc]) -> bool {

	if Target.is_empty() {
		return true;
	}
	let mut Left = vec![Target];
	for C in Covers.iter().filter(|C| !C.is_empty() && C.meets(&Target)) {
		let mut Next = Vec::with_capacity(Left.len() + 3);
		for P in &Left {
			Next.extend(minus(*P, *C));
		}
		Left = Next;
		if Left.is_empty() {
			return true;
		}
		if Left.len() > 4 * 48usize {
			return false;
		}
	}
	Left.is_empty()

}

#[cfg(test)]
mod tests {
	use super::*;

	fn rc(L: i32, T: i32, R: i32, B: i32) -> Rc {
		Rc::new(L, T, R, B)
	}

	fn pixels(W: i32, H: i32, F: impl Fn(i32, i32) -> bool) -> Vec<bool> {
		(0..H).flat_map(|Y| (0..W).map(move |X| (X, Y))).map(|(X, Y)| F(X, Y)).collect()
	}

	fn inside(R: &Rc, X: i32, Y: i32) -> bool {
		X >= R.l && X < R.r && Y >= R.t && Y < R.b
	}

	#[test]
	fn minus_is_exact_and_disjoint() {

		let (W, H) = (14, 12);
		let Cases = [
			(rc(0, 0, 10, 10), rc(3, 3, 6, 6)),
			(rc(0, 0, 10, 10), rc(-5, -5, 20, 20)),
			(rc(0, 0, 10, 10), rc(10, 0, 12, 10)),
			(rc(2, 2, 9, 9), rc(0, 4, 5, 6)),
			(rc(2, 2, 9, 9), rc(5, 0, 7, 12)),
			(rc(2, 2, 9, 9), rc(0, 0, 0, 0)),
			(rc(5, 5, 5, 8), rc(0, 0, 9, 9)),
		];
		for (A, B) in Cases {
			let Parts = minus(A, B);
			assert!(Parts.len() <= 4);
			let Got = pixels(W, H, |X, Y| Parts.iter().any(|P| inside(P, X, Y)));
			let Want = pixels(W, H, |X, Y| !A.is_empty() && inside(&A, X, Y) && !(inside(&B, X, Y) && !B.is_empty()));
			assert_eq!(Got, Want, "{A:?} minus {B:?}");
			let Count = pixels(W, H, |X, Y| Parts.iter().filter(|P| inside(P, X, Y)).count() > 1);
			assert!(Count.iter().all(|c| !c), "the pieces of {A:?} minus {B:?} overlap");
		}

	}

	#[test]
	fn covered_by_is_the_union_test() {

		let T = rc(10, 10, 110, 90);
		assert!(covered_by(T, &[rc(0, 0, 200, 200)]), "one window over it");
		assert!(covered_by(T, &[rc(0, 0, 60, 200), rc(50, 0, 200, 200)]), "two windows that overlap and together cover it");
		assert!(!covered_by(T, &[rc(0, 0, 60, 200), rc(61, 0, 200, 200)]), "a one pixel column is left open");
		assert!(!covered_by(T, &[rc(0, 0, 200, 89)]), "the last row is open");
		assert!(covered_by(T, &[rc(0, 0, 200, 50), rc(0, 50, 200, 90), rc(0, 0, 5, 5)]), "stacked windows and one that does not touch");
		assert!(!covered_by(T, &[]), "nothing above it");
		assert!(covered_by(rc(5, 5, 5, 50), &[]), "no area to see");
		let T = rc(0, 0, 100, 100);
		assert!(!covered_by(T, &[rc(0, 0, 49, 49), rc(51, 0, 100, 49), rc(0, 51, 49, 100), rc(51, 51, 100, 100)]));
		assert!(covered_by(T, &[rc(0, 0, 51, 51), rc(49, 0, 100, 51), rc(0, 49, 51, 100), rc(49, 49, 100, 100)]));

	}

	#[test]
	fn covered_by_agrees_with_counting_pixels() {

		let mut Rng = Lcg(7);
		for _ in 0..400 {
			let T = rand_rect(&mut Rng, 30, 20);
			let Covers: Vec<Rc> = (0..Rng.below(5)).map(|_| rand_rect(&mut Rng, 30, 20)).collect();
			let Brute = (T.t..T.b).all(|Y| (T.l..T.r).all(|X| Covers.iter().any(|C| inside(C, X, Y))));
			assert_eq!(covered_by(T, &Covers), Brute || T.is_empty(), "{T:?} by {Covers:?}");
		}

	}

	struct Lcg(u64);
	impl Lcg {
		fn next(&mut self) -> u64 {

			self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
			self.0 >> 33

		}
		fn below(&mut self, N: u64) -> u64 {
			self.next() % N.max(1)
		}
	}

	fn rand_rect(Rng: &mut Lcg, W: i32, H: i32) -> Rc {

		let (X, Y) = (Rng.below(W as u64) as i32 - 3, Rng.below(H as u64) as i32 - 3);
		let (Rw, Rh) = (1 + Rng.below(W as u64 / 2) as i32, 1 + Rng.below(H as u64 / 2) as i32);
		rc(X, Y, X + Rw, Y + Rh)

	}

}

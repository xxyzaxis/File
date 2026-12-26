use crate::desktop::geom::Rect;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
	pub key: String,
	pub rect: Rect,
	pub scale_percent: u32,
	pub work: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Have {
	pub key: String,
	pub rect: Rect,
	pub scale_percent: u32,
	pub work: Rect,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
	Create(String),
	Remove(String),
	Place(String),
	Relayout(String),
}

pub fn reconcile(Have: &[Have], Want: &[Want]) -> Vec<Op> {

	let mut Ops = Vec::new();
	for H in Have {
		if !Want.iter().any(|W| W.key == H.key) {
			Ops.push(Op::Remove(H.key.clone()));
		}
	}
	for W in Want {
		match Have.iter().find(|H| H.key == W.key) {
			None => Ops.push(Op::Create(W.key.clone())),
			Some(H) if H.rect != W.rect || H.scale_percent != W.scale_percent => Ops.push(Op::Place(W.key.clone())),
			Some(H) if H.work != W.work => Ops.push(Op::Relayout(W.key.clone())),
			Some(_) => {}
		}
	}
	Ops

}

#[derive(Clone, Copy, Debug, Default)]
pub struct Debounce {
	quiet_ms: u64,
	max_ms: u64,
	first: Option<u64>,
	last: Option<u64>,
}

impl Debounce {
	pub const fn new(QuietMs: u64, MaxMs: u64) -> Debounce {
		Debounce { quiet_ms: QuietMs, max_ms: MaxMs, first: None, last: None }
	}

	pub fn poke(&mut self, NowMs: u64) {

		self.first.get_or_insert(NowMs);
		self.last = Some(NowMs);

	}

	pub fn pending(&self) -> bool {
		self.first.is_some()
	}

	pub fn due(&self, NowMs: u64) -> bool {
		match (self.first, self.last) {
			(Some(First), Some(Last)) => NowMs.saturating_sub(Last) >= self.quiet_ms || NowMs.saturating_sub(First) >= self.max_ms,
			_ => false,
		}
	}

	pub fn wait_ms(&self, NowMs: u64) -> Option<u64> {

		let (First, Last) = (self.first?, self.last?);
		let ByQuiet = (Last + self.quiet_ms).saturating_sub(NowMs);
		let ByMax = (First + self.max_ms).saturating_sub(NowMs);
		Some(ByQuiet.min(ByMax))

	}

	pub fn done(&mut self) {

		self.first = None;
		self.last = None;

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn want(Key: &str, L: i32, T: i32, W: i32, H: i32, Pct: u32) -> Want {
		Want { key: Key.into(), rect: Rect::new(L, T, L + W, T + H), scale_percent: Pct, work: Rect::new(0, 0, W, H - 48) }
	}
	fn have(W: &Want) -> Have {
		Have { key: W.key.clone(), rect: W.rect, scale_percent: W.scale_percent, work: W.work }
	}

	#[test]
	fn nothing_changed_nothing_to_do() {

		let A = want("A", 0, 0, 2560, 1440, 100);
		let b = want("B", 2560, -618, 1440, 2560, 100);
		assert_eq!(reconcile(&[have(&A), have(&b)], &[A, b]), []);

	}

	#[test]
	fn a_monitor_plugged_in_gets_a_window_and_one_unplugged_loses_it() {

		let A = want("A", 0, 0, 2560, 1440, 100);
		let b = want("B", 2560, -618, 1440, 2560, 100);
		assert_eq!(reconcile(&[have(&A)], &[A.clone(), b.clone()]), [Op::Create("B".into())]);
		assert_eq!(reconcile(&[have(&A), have(&b)], &[A]), [Op::Remove("B".into())]);
		assert_eq!(reconcile(&[], &[b]), [Op::Create("B".into())]);

	}

	#[test]
	fn a_monitor_that_changed_resolution_or_scale_or_place_is_placed_again_and_the_window_is_kept() {

		let A = want("A", 0, 0, 2560, 1440, 100);
		assert_eq!(reconcile(&[have(&A)], &[want("A", 0, 0, 1920, 1080, 100)]), [Op::Place("A".into())]);
		assert_eq!(reconcile(&[have(&A)], &[want("A", 0, 0, 2560, 1440, 125)]), [Op::Place("A".into())]);
		assert_eq!(reconcile(&[have(&A)], &[want("A", 1920, 0, 2560, 1440, 100)]), [Op::Place("A".into())]);

	}

	#[test]
	fn a_new_work_area_alone_does_not_move_the_window() {

		let A = want("A", 0, 0, 2560, 1440, 100);
		let mut Moved = A.clone();
		Moved.work = Rect::new(0, 0, 2560, 1380);
		assert_eq!(reconcile(&[have(&A)], &[Moved]), [Op::Relayout("A".into())]);

	}

	#[test]
	fn a_monitor_swapped_for_another_removes_first_then_creates() {

		let A = want("A", 0, 0, 2560, 1440, 100);
		let C = want("C", 0, 0, 1920, 1080, 100);
		assert_eq!(reconcile(&[have(&A)], &[C]), [Op::Remove("A".into()), Op::Create("C".into())]);

	}

	#[test]
	fn all_monitors_gone_removes_every_window() {

		let A = want("A", 0, 0, 100, 100, 100);
		let b = want("B", 100, 0, 100, 100, 100);
		assert_eq!(reconcile(&[have(&A), have(&b)], &[]), [Op::Remove("A".into()), Op::Remove("B".into())]);

	}

	#[test]
	fn the_debounce_waits_for_quiet() {

		let mut D = Debounce::new(400, 2000);
		assert!(!D.pending() && !D.due(10_000) && D.wait_ms(0).is_none());
		D.poke(1000);
		assert!(D.pending() && !D.due(1100));
		D.poke(1300);
		D.poke(1500);
		assert!(!D.due(1800), "300 ms after the last poke");
		assert_eq!(D.wait_ms(1800), Some(100));
		assert!(D.due(1900));
		D.done();
		assert!(!D.pending() && !D.due(5000));

	}

	#[test]
	fn a_steady_stream_cannot_hold_the_work_off_for_ever() {

		let mut D = Debounce::new(400, 2000);
		let mut T = 0;
		while T < 1900 {
			D.poke(T);
			T += 100;
		}
		assert!(!D.due(1900));
		D.poke(1950);
		assert!(!D.due(1990));
		assert!(D.due(2000), "the cap, although the last poke was 50 ms ago");
		assert_eq!(D.wait_ms(1990), Some(10));

	}

	#[test]
	fn a_clock_that_went_back_is_not_a_wait_for_ever() {

		let mut D = Debounce::new(400, 2000);
		D.poke(5000);
		assert!(!D.due(100), "no panic and no early run");
		assert!(D.wait_ms(100).is_some());

	}
}

use super::hover::Slot;
use super::layout::{DOCK_PADDING, ICON_GAP, ICON_REST, SEPARATOR_WIDTH, icon_gap};

pub const REACH_SLOTS: f32 = 2.5;
pub const REACH: f32 = REACH_SLOTS * (ICON_REST + ICON_GAP);
pub const FADE_MS: u32 = 160;
pub const MIN_GAP: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Strength {
	Off,
	Subtle,
	#[default]
	Full,
}

impl Strength {
	pub const fn peak(self) -> f32 {
		match self {
			Strength::Off => 1.0,
			Strength::Subtle => 1.25,
			Strength::Full => 1.55,
		}
	}
}

pub const MAX_PEAK: f32 = Strength::Full.peak();

pub fn bell(Distance: f32) -> f32 {

	let U = (Distance.abs() / REACH).min(1.0);
	0.5 * (1.0 + (std::f32::consts::PI * U).cos())

}

pub fn factor(Distance: f32, Strength: Strength, presence: f32) -> f32 {
	1.0 + (Strength.peak() - 1.0) * presence.clamp(0.0, 1.0) * bell(Distance)
}

pub fn natural_width(Slots: &[Slot], IconSizes: &[f32]) -> f32 {

	if Slots.is_empty() {
		return 2.0 * DOCK_PADDING;
	}
	let Seps = Slots.iter().filter(|S| **S == Slot::Separator).count();
	2.0 * DOCK_PADDING + IconSizes.iter().sum::<f32>() + Seps as f32 * SEPARATOR_WIDTH + (Slots.len() - 1) as f32 * icon_gap()

}

pub fn fit(Slots: &[Slot], IconSizes: &[f32], Width: f32) -> Vec<(f32, f32)> {

	if Slots.is_empty() {
		return Vec::new();
	}
	let Inner = (Width - 2.0 * DOCK_PADDING).max(0.0);
	let Separators = Slots.iter().filter(|S| **S == Slot::Separator).count();
	let IconTotal: f32 = IconSizes.iter().sum();
	let Gaps = Slots.len() - 1;
	let Fixed = IconTotal + Separators as f32 * SEPARATOR_WIDTH;
	let (Gap, K) = if Gaps == 0 {
		(0.0, if IconTotal > Inner && IconTotal > 0.0 { Inner / IconTotal } else { 1.0 })
	} else {
		let Gap = ((Inner - Fixed) / Gaps as f32).min(icon_gap());
		if Gap >= MIN_GAP {
			(Gap, 1.0)
		} else {
			let Room = Inner - Separators as f32 * SEPARATOR_WIDTH - Gaps as f32 * MIN_GAP;
			(MIN_GAP, if IconTotal > 0.0 { (Room / IconTotal).clamp(0.0, 1.0) } else { 1.0 })
		}
	};
	let mut X = DOCK_PADDING;
	let mut Icon = 0usize;
	let mut Out = Vec::with_capacity(Slots.len());
	for (I, S) in Slots.iter().enumerate() {
		if I > 0 {
			X += Gap;
		}
		let W = match S {
			Slot::Icon => {
				let W = IconSizes.get(Icon).copied().unwrap_or(ICON_REST) * K;
				Icon += 1;
				W
			}
			Slot::Separator => SEPARATOR_WIDTH,
		};
		Out.push((X, W));
		X += W;
	}
	Out

}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
	pub spans: Vec<(f32, f32)>,
	pub left: f32,
	pub width: f32,
}

impl Frame {
	pub fn at_rest(Rest: &[(f32, f32)], RestWidth: f32) -> Frame {
		Frame { spans: Rest.to_vec(), left: 0.0, width: RestWidth }
	}
}

pub fn frame(Slots: &[Slot], Rest: &[(f32, f32)], RestWidth: f32, PointerX: f32, presence: f32, Strength: Strength, MaxWidth: f32) -> Frame {

	if Slots.is_empty() || Rest.len() != Slots.len() {
		return Frame::at_rest(Rest, RestWidth);
	}
	let Sizes: Vec<f32> = Slots
		.iter()
		.zip(Rest)
		.filter(|(S, _)| **S == Slot::Icon)
		.map(|(_, &(X, W))| W * factor(PointerX - (X + W / 2.0), Strength, presence))
		.collect();
	frame_with_sizes(Slots, Rest, RestWidth, &Sizes, MaxWidth)

}

fn frame_with_sizes(Slots: &[Slot], Rest: &[(f32, f32)], RestWidth: f32, Sizes: &[f32], MaxWidth: f32) -> Frame {

	let MaxWidth = MaxWidth.max(RestWidth);
	let Grown: f32 = Slots.iter().zip(Rest).filter(|(S, _)| **S == Slot::Icon).map(|(_, &(_, W))| W).zip(Sizes).map(|(RestW, &Now)| Now - RestW).sum();
	let Width = (RestWidth + Grown.max(0.0)).clamp(RestWidth, MaxWidth);
	let Left = (RestWidth - Width) / 2.0;
	let Spans = fit(Slots, Sizes, Width).into_iter().map(|(X, W)| (X + Left, W)).collect();
	Frame { spans: Spans, left: Left, width: Width }

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presence {
	from: f32,
	vel: f32,
	to: f32,
	started_ms: u64,
	duration_ms: u32,
	bounce: f32,
	settle_ms: u32,
}

pub const PRESENCE_SPRING: f32 = 1.5;
pub const PRESENCE_EPS: f32 = 0.001;

pub fn ease_in_out(T: f32) -> f32 {

	let T = T.clamp(0.0, 1.0);
	T * T * (3.0 - 2.0 * T)

}

impl Presence {
	pub fn new(DurationMs: u32) -> Presence {
		Presence { from: 0.0, vel: 0.0, to: 0.0, started_ms: 0, duration_ms: DurationMs, bounce: 0.0, settle_ms: 0 }
	}

	pub fn set_duration(&mut self, DurationMs: u32) {
		if self.duration_ms != DurationMs {
			self.duration_ms = DurationMs;
			self.settle_ms = 0;
		}
	}

	pub fn set_bounce(&mut self, Bounce: f32, NowMs: u64) {

		if self.bounce == Bounce {
			return;
		}
		let (X, V) = self.state(NowMs);
		self.bounce = Bounce;
		(self.from, self.vel, self.started_ms) = (X, V, NowMs);
		self.settle_ms = if self.duration_ms == 0 { 0 } else { self.spring().settle_ms(X - self.to, V, PRESENCE_EPS).ceil().min(10_000.0) as u32 };

	}

	fn spring(&self) -> super::spring::Spring {

		let Bounce = if self.to >= 1.0 { self.bounce } else { 0.0 };
		super::spring::Spring::new(self.duration_ms as f32 * PRESENCE_SPRING, Bounce)

	}

	fn state(&self, NowMs: u64) -> (f32, f32) {

		let Elapsed = NowMs.saturating_sub(self.started_ms);
		if self.duration_ms == 0 || Elapsed >= u64::from(self.settle_ms) {
			return (self.to, 0.0);
		}
		let (E, V) = self.spring().at(self.from - self.to, self.vel, Elapsed as f32);
		(self.to + E, V)

	}

	pub fn value(&self, NowMs: u64) -> f32 {
		self.state(NowMs).0
	}

	fn go(&mut self, To: f32, NowMs: u64) {

		if self.to == To {
			return;
		}
		let (X, V) = self.state(NowMs);
		(self.from, self.vel, self.to, self.started_ms) = (X, V, To, NowMs);
		self.settle_ms = if self.duration_ms == 0 { 0 } else { self.spring().settle_ms(X - To, V, PRESENCE_EPS).ceil().min(10_000.0) as u32 };

	}

	pub fn enter(&mut self, NowMs: u64) {
		self.go(1.0, NowMs);
	}

	pub fn leave(&mut self, NowMs: u64) {
		self.go(0.0, NowMs);
	}

	pub fn is_in(&self) -> bool {
		self.to == 1.0
	}

	pub fn settled(&self, NowMs: u64) -> bool {
		self.duration_ms == 0 || NowMs.saturating_sub(self.started_ms) >= u64::from(self.settle_ms)
	}

	pub fn at_rest(&self, NowMs: u64) -> bool {
		self.to == 0.0 && self.settled(NowMs)
	}
}

pub fn widening_room(Reserve: f32, GapLeft: f32, GapRight: f32) -> f32 {
	2.0 * Reserve.min(GapLeft).min(GapRight).max(0.0)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::dock::hover::slot_spans;

	fn row(IconsBefore: usize, IconsAfter: usize) -> (Vec<Slot>, Vec<(f32, f32)>, f32) {

		let mut Slots = vec![Slot::Icon; IconsBefore];
		Slots.push(Slot::Separator);
		Slots.extend(vec![Slot::Icon; IconsAfter]);
		let Sizes = vec![ICON_REST; IconsBefore + IconsAfter];
		let Rest = slot_spans(&Slots, &Sizes);
		let Width = natural_width(&Slots, &Sizes);
		(Slots, Rest, Width)

	}

	fn icons_only(N: usize) -> (Vec<Slot>, Vec<(f32, f32)>, f32) {

		let Slots = vec![Slot::Icon; N];
		let Sizes = vec![ICON_REST; N];
		(Slots.clone(), slot_spans(&Slots, &Sizes), natural_width(&Slots, &Sizes))

	}

	#[test]
	fn the_bell_is_one_at_the_pointer_zero_at_the_reach_and_smooth() {

		assert_eq!(bell(0.0), 1.0);
		assert!(bell(REACH).abs() < 1e-6 && bell(REACH * 3.0) == 0.0);
		assert_eq!(bell(-40.0), bell(40.0), "symmetric");
		let mut Last = 1.0;
		for D in 0..=(REACH as i32) {
			let B = bell(D as f32);
			assert!(B <= Last + 1e-6, "falls monotonically");
			Last = B;
		}
		let Slot = ICON_REST + ICON_GAP;
		assert!((0.5..0.8).contains(&bell(Slot)), "{}", bell(Slot));
		assert!(bell(2.0 * Slot) < 0.15, "{}", bell(2.0 * Slot));

	}

	#[test]
	fn the_strengths_are_off_subtle_full() {

		assert_eq!(Strength::Off.peak(), 1.0);
		assert_eq!(Strength::Subtle.peak(), 1.25);
		assert_eq!(Strength::Full.peak(), 1.55);
		assert_eq!(Strength::default(), Strength::Full);
		assert_eq!(factor(0.0, Strength::Full, 1.0), 1.55);
		assert_eq!(factor(0.0, Strength::Full, 0.0), 1.0, "bell at height 0: rest");
		assert_eq!(factor(0.0, Strength::Off, 1.0), 1.0);
		assert!((factor(0.0, Strength::Subtle, 0.5) - 1.125).abs() < 1e-6);
		assert_eq!(factor(10.0, Strength::Full, 7.0), factor(10.0, Strength::Full, 1.0), "presence is cut to 0..1");

	}

	#[test]
	fn the_item_under_the_pointer_is_the_biggest_and_the_ones_beside_it_less() {

		let (Slots, Rest, W) = icons_only(9);
		let Centre = Rest[4].0 + Rest[4].1 / 2.0;
		let F = frame(&Slots, &Rest, W, Centre, 1.0, Strength::Full, W + 200.0);
		let Sizes: Vec<f32> = F.spans.iter().map(|S| S.1).collect();
		assert!((Sizes[4] - 44.0 * 1.55).abs() < 1e-3, "{}", Sizes[4]);
		assert!(Sizes[3] < Sizes[4] && Sizes[3] > Sizes[2] && Sizes[2] > Sizes[1] && Sizes[1] >= 44.0);
		assert_eq!(Sizes[0], 44.0, "four slots away: untouched");
		assert!(Sizes[3] > 44.0 * 1.3, "the neighbour is clearly grown: {}", Sizes[3]);

	}

	#[test]
	fn a_symmetric_dock_with_the_pointer_in_the_middle_is_symmetric() {

		let (Slots, Rest, W) = icons_only(9);
		let Centre = W / 2.0;
		let F = frame(&Slots, &Rest, W, Centre, 1.0, Strength::Full, W + 200.0);
		for I in 0..4 {
			let (a, B) = (F.spans[I], F.spans[8 - I]);
			assert!((a.1 - B.1).abs() < 1e-3, "sizes {I}: {a:?} {B:?}");
		}
		let Mid = F.left + F.width / 2.0;
		assert!((Mid - W / 2.0).abs() < 1e-3, "the glass widens around the rest island's centre: {Mid} vs {}", W / 2.0);
		for I in 0..4 {
			let (a, B) = (F.spans[I], F.spans[8 - I]);
			assert!(((a.0 + a.1 / 2.0 - Mid) + (B.0 + B.1 / 2.0 - Mid)).abs() < 1e-2, "item {I} and its mirror are not mirrored about the centre");
		}

	}

	#[test]
	fn mirrored_pointer_positions_give_mirrored_frames() {

		let (Slots, Rest, W) = icons_only(7);
		for P in [3.0f32, 40.0, 77.7, 130.0, 199.0] {
			let a = frame(&Slots, &Rest, W, P, 1.0, Strength::Full, W + 120.0);
			let B = frame(&Slots, &Rest, W, W - P, 1.0, Strength::Full, W + 120.0);
			assert!((a.width - B.width).abs() < 1e-3 && (a.left - B.left).abs() < 1e-3);
			for I in 0..7 {
				assert!((a.spans[I].1 - B.spans[6 - I].1).abs() < 1e-3, "pointer {P}, icon {I}");
				let MirroredX = W - (B.spans[6 - I].0 + B.spans[6 - I].1);
				assert!((a.spans[I].0 - MirroredX).abs() < 1e-2, "pointer {P}, icon {I}: {} vs {MirroredX}", a.spans[I].0);
			}
		}

	}

	#[test]
	fn nothing_overlaps_and_the_row_adds_up() {
		for (Slots, Rest, W) in [icons_only(1), icons_only(2), icons_only(12), row(5, 2), row(0, 2)] {
			let mut P = -80.0;
			while P < W + 80.0 {
				for Room in [0.0f32, 30.0, 80.0, 400.0] {
					let F = frame(&Slots, &Rest, W, P, 1.0, Strength::Full, W + Room);
					assert_eq!(F.spans.len(), Slots.len());
					assert!(F.width >= W - 1e-3 && F.width <= W + Room + 1e-3, "width {} (rest {W}, room {Room})", F.width);
					assert!((F.spans[0].0 - (F.left + DOCK_PADDING)).abs() < 1e-3);
					let (Lx, Lw) = *F.spans.last().unwrap();
					assert!(Lx + Lw <= F.left + F.width - DOCK_PADDING + 1e-3, "last item ends at {} of {}", Lx + Lw, F.left + F.width);
					for Pair in F.spans.windows(2) {
						assert!(Pair[1].0 - (Pair[0].0 + Pair[0].1) >= MIN_GAP - 1e-3, "overlap or too tight: {Pair:?}");
					}
					if Room >= 400.0 {
						let Sizes: Vec<f32> = F.spans.iter().zip(&Slots).filter(|(_, S)| **S == Slot::Icon).map(|(S, _)| S.1).collect();
						assert!((F.width - natural_width(&Slots, &Sizes)).abs() < 1e-2);
					}
				}
				P += 7.3;
			}
		}
	}

	#[test]
	fn the_pointer_moving_a_little_changes_everything_a_little() {

		let (Slots, Rest, W) = row(6, 3);
		let Room = 120.0;
		let mut Prev = frame(&Slots, &Rest, W, -20.0, 1.0, Strength::Full, W + Room);
		let mut P = -20.0f32;
		let Step = 0.5;
		while P < W + 20.0 {
			P += Step;
			let F = frame(&Slots, &Rest, W, P, 1.0, Strength::Full, W + Room);
			assert!((F.width - Prev.width).abs() <= 1.0 * Step + 1e-3, "width jumps at {P}: {} -> {}", Prev.width, F.width);
			for (a, B) in Prev.spans.iter().zip(&F.spans) {
				assert!((a.1 - B.1).abs() <= 0.4 * Step + 1e-3, "size jumps at {P}: {a:?} -> {B:?}");
				assert!((a.0 - B.0).abs() <= 1.5 * Step + 1e-3, "position jumps at {P}: {a:?} -> {B:?}");
			}
			Prev = F;
		}

	}

	#[test]
	fn at_rest_the_frame_is_the_rest_layout_exactly() {

		let (Slots, Rest, W) = row(4, 2);
		for P in [-50.0f32, 0.0, 100.0, 1000.0] {
			for F in [frame(&Slots, &Rest, W, P, 0.0, Strength::Full, W + 100.0), frame(&Slots, &Rest, W, P, 1.0, Strength::Off, W + 100.0)] {
				assert_eq!(F.left, 0.0);
				assert!((F.width - W).abs() < 1e-3);
				for (a, B) in F.spans.iter().zip(&Rest) {
					assert!((a.0 - B.0).abs() < 1e-3 && (a.1 - B.1).abs() < 1e-3, "{a:?} vs {B:?}");
				}
			}
		}

	}

	#[test]
	fn the_edges_of_the_island() {

		let (Slots, Rest, W) = icons_only(6);
		let OnFirst = frame(&Slots, &Rest, W, Rest[0].0 + 22.0, 1.0, Strength::Full, W + 100.0);
		assert!(OnFirst.spans[0].1 > 60.0);
		assert!(OnFirst.left < 0.0 && OnFirst.width > W);
		assert!(OnFirst.spans[0].0 >= OnFirst.left + DOCK_PADDING - 1e-3);
		let OnLast = frame(&Slots, &Rest, W, Rest[5].0 + 22.0, 1.0, Strength::Full, W + 100.0);
		assert!(OnLast.spans[5].1 > 60.0);
		let (X, Ww) = OnLast.spans[5];
		assert!(X + Ww <= OnLast.left + OnLast.width - DOCK_PADDING + 1e-3);
		let Before = frame(&Slots, &Rest, W, -30.0, 1.0, Strength::Full, W + 100.0);
		assert!(Before.spans[0].1 > 44.0 && Before.spans[5].1 == 44.0);
		let After = frame(&Slots, &Rest, W, W + 30.0, 1.0, Strength::Full, W + 100.0);
		assert!(After.spans[5].1 > 44.0 && After.spans[0].1 == 44.0);
		let Far = frame(&Slots, &Rest, W, 5000.0, 1.0, Strength::Full, W + 100.0);
		assert!(Far.spans.iter().all(|s| s.1 == 44.0) && Far.width == W);

	}

	#[test]
	fn no_items_and_one_item() {

		let F = frame(&[], &[], 24.0, 10.0, 1.0, Strength::Full, 200.0);
		assert!(F.spans.is_empty() && F.width == 24.0 && F.left == 0.0);
		let (Slots, Rest, W) = icons_only(1);
		let F = frame(&Slots, &Rest, W, 34.0, 1.0, Strength::Full, W + 60.0);
		assert_eq!(F.spans.len(), 1);
		assert!((F.spans[0].1 - 44.0 * 1.55).abs() < 1e-3);
		assert!((F.width - (2.0 * DOCK_PADDING + 44.0 * 1.55)).abs() < 1e-3);
		assert!((F.left + F.width / 2.0 - W / 2.0).abs() < 1e-3, "centred");
		let F = frame(&[Slot::Separator], &[(12.0, 1.0)], 25.0, 0.0, 1.0, Strength::Full, 100.0);
		assert_eq!(F.spans, vec![(12.0, 1.0)]);
		let F = frame(&[Slot::Icon, Slot::Icon], &[(12.0, 44.0)], 70.0, 0.0, 1.0, Strength::Full, 100.0);
		assert_eq!(F.spans.len(), 1);

	}

	#[test]
	fn a_dock_with_no_room_gives_way_through_the_gaps_and_then_the_icons() {

		let (Slots, Rest, W) = icons_only(8);
		let F = frame(&Slots, &Rest, W, W / 2.0, 1.0, Strength::Full, W);
		assert_eq!(F.width, W);
		assert_eq!(F.left, 0.0);
		let (X, Ww) = *F.spans.last().unwrap();
		assert!(X + Ww <= W - DOCK_PADDING + 1e-3);
		for Pair in F.spans.windows(2) {
			assert!(Pair[1].0 >= Pair[0].0 + Pair[0].1 + MIN_GAP - 1e-3);
		}
		let Sizes: Vec<f32> = F.spans.iter().map(|S| S.1).collect();
		let Max = Sizes.iter().cloned().fold(0.0, f32::max);
		assert!(Sizes[3] == Max || Sizes[4] == Max);

	}

	#[test]
	fn a_squeezed_rest_layout_widens_from_its_own_width_not_with_a_jump() {

		let Slots = vec![Slot::Icon; 14];
		let Usual = natural_width(&Slots, &[ICON_REST; 14]);
		let RestWidth = Usual - 100.0;
		let Rest = fit(&Slots, &[ICON_REST; 14], RestWidth);
		let Room = 60.0;
		let At0 = frame(&Slots, &Rest, RestWidth, RestWidth / 2.0, 0.0, Strength::Full, RestWidth + Room);
		assert_eq!((At0.width, At0.left), (RestWidth, 0.0));
		let mut Prev = At0.width;
		for Step in 1..=100 {
			let presence = Step as f32 / 100.0;
			let F = frame(&Slots, &Rest, RestWidth, RestWidth / 2.0, presence, Strength::Full, RestWidth + Room);
			assert!(F.width >= Prev - 1e-3 && F.width - Prev < 1.5, "the glass jumps at presence {presence}: {Prev} -> {}", F.width);
			Prev = F.width;
		}
		assert!(Prev > RestWidth + 20.0, "and it does widen: {Prev}");
		let F = frame(&Slots, &Rest, RestWidth, RestWidth / 2.0, 0.01, Strength::Full, RestWidth + Room);
		assert!(F.width - RestWidth < 1.0, "a hair of presence widens the glass by a hair: {}", F.width - RestWidth);

	}

	#[test]
	fn the_widening_is_bounded_by_the_least_room() {

		assert_eq!(widening_room(40.0, 100.0, 100.0), 80.0);
		assert_eq!(widening_room(40.0, 10.0, 100.0), 20.0);
		assert_eq!(widening_room(40.0, 100.0, 0.0), 0.0);
		assert_eq!(widening_room(40.0, -5.0, 100.0), 0.0, "never negative");

	}

	#[test]
	fn the_widest_the_glass_ever_gets_fits_the_reserve() {

		let (Slots, Rest, W) = icons_only(30);
		let mut Worst: f32 = 0.0;
		let mut P = 0.0;
		while P < W {
			let F = frame(&Slots, &Rest, W, P, 1.0, Strength::Full, W + 1000.0);
			Worst = Worst.max(F.width - W);
			P += 3.1;
		}
		assert!(Worst / 2.0 <= super::super::layout::MIDDLE_RESERVE, "each side needs {} px, the window keeps {}", Worst / 2.0, super::super::layout::MIDDLE_RESERVE);

	}

	#[test]
	fn a_lively_presence_swings_past_on_the_way_in_only_and_a_change_of_setting_never_jumps() {

		let mut P = Presence::new(FADE_MS);
		P.set_bounce(0.4, 0);
		P.enter(1000);
		let Peak = (1000..1600).map(|T| P.value(T)).fold(0.0f32, f32::max);
		assert!(Peak > 1.04, "it swings past the full height: {Peak}");
		let Settle = (1000..20_000).find(|T| P.settled(*T)).unwrap();
		assert_eq!(P.value(Settle), 1.0);
		P.leave(30_000);
		let Low = (30_000..31_000).map(|T| P.value(T)).fold(1.0f32, f32::min);
		assert!(Low >= 0.0, "never below rest on the way out: {Low}");
		let mut Q = Presence::new(FADE_MS);
		Q.enter(0);
		let Before = Q.value(60);
		Q.set_bounce(0.4, 60);
		assert!((Q.value(60) - Before).abs() < 1e-6);
		assert!((Q.value(61) - Before).abs() < 0.05);

	}

	#[test]
	fn presence_is_a_spring_that_arrives_and_never_jumps() {

		let mut P = Presence::new(FADE_MS);
		assert!(P.at_rest(0) && P.settled(0) && !P.is_in());
		assert_eq!(P.value(0), 0.0);
		P.enter(1000);
		assert!(P.is_in() && !P.settled(1050) && !P.at_rest(1050));
		assert_eq!(P.value(1000), 0.0);
		assert!(P.value(1016) < 0.1, "a gentle start: {}", P.value(1016));
		let Half = P.value(1064);
		assert!((Half - 0.5).abs() < 0.03, "{Half}");
		assert!(P.value(1150) > 0.88 && P.value(1240) > 0.98);
		assert!(!P.settled(1240) && P.settled(1400));
		assert_eq!(P.value(1400), 1.0);
		P.enter(1500);
		assert_eq!(P.value(1500), 1.0);
		P.leave(2000);
		let (Before, Mid) = (P.value(2059), P.value(2060));
		assert!(Mid < Before && Mid > 0.3 && Mid < 0.7);
		P.enter(2060);
		assert!((P.value(2060) - Mid).abs() < 1e-6, "no jump when the direction changes");
		let After = P.value(2061);
		assert!(After < Mid && Mid - After < Before - Mid + 1e-4, "it slows before it turns: {Before} {Mid} {After}");
		let Lowest = (2060..2200).map(|T| P.value(T)).fold(Mid, f32::min);
		assert!(Lowest < Mid && Lowest > 0.0, "and turns before it would have been away: {Lowest}");
		assert!(P.settled(2600) && P.value(2600) == 1.0);
		let mut Q = Presence::new(FADE_MS);
		Q.enter(0);
		let mut Last = 0.0;
		for T in 0..=500 {
			let V = Q.value(T);
			assert!((0.0..=1.0).contains(&V) && V >= Last, "at {T}: {V} after {Last}");
			Last = V;
		}
		assert_eq!(Last, 1.0);
		Q.leave(500);
		assert!(!Q.at_rest(700) && Q.value(700) < 0.1, "the last of the way is soft");
		assert!(Q.at_rest(1000) && Q.value(1000) == 0.0);

	}

	#[test]
	fn a_change_of_the_animations_setting_ends_a_motion_under_way_and_the_same_value_changes_nothing() {

		let mut P = Presence::new(FADE_MS);
		P.enter(0);
		let V = P.value(60);
		P.set_duration(FADE_MS);
		assert_eq!(P.value(60), V, "the same duration again: the motion goes on");
		P.set_duration(0);
		assert!(P.settled(60) && P.value(60) == 1.0, "animations off: it is where it was going");
		P.set_duration(FADE_MS);
		P.leave(100);
		assert!(P.value(100) == 1.0 && !P.settled(150), "and on again: the next change is a spring from where it stands");

	}

	#[test]
	fn with_animations_off_the_bell_jumps() {

		let mut P = Presence::new(0);
		P.enter(10);
		assert_eq!(P.value(10), 1.0);
		assert!(P.settled(10));
		P.leave(20);
		assert_eq!(P.value(20), 0.0);
		assert!(P.at_rest(20));

	}

	#[test]
	fn fit_at_rest_is_the_slot_spans() {

		let Slots = vec![Slot::Icon, Slot::Icon, Slot::Icon, Slot::Separator, Slot::Icon, Slot::Icon];
		let Sizes = vec![ICON_REST; 5];
		let W = natural_width(&Slots, &Sizes);
		let a = fit(&Slots, &Sizes, W);
		let B = slot_spans(&Slots, &Sizes);
		for (X, Y) in a.iter().zip(&B) {
			assert!((X.0 - Y.0).abs() < 1e-3 && (X.1 - Y.1).abs() < 1e-3);
		}
		assert!(fit(&[], &[], 100.0).is_empty());

	}
}

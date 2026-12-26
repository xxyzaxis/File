use std::collections::VecDeque;

pub const SPEED_WINDOW_SECS: f64 = 4.0;

const MAX_ETA_SECS: f64 = 100.0 * 3600.0;

#[derive(Debug, Clone, Default)]
pub struct SpeedMeter {
	samples: VecDeque<(f64, u64)>,
	last_done: u64,
	paused: bool,
	run_done: u64,
	run_secs: f64,
	stretch: Option<(f64, u64)>,
}

impl SpeedMeter {
	pub fn push(&mut self, T: f64, Done: u64) {

		if self.paused {
			return;
		}
		if let Some(&(Lt, Ld)) = self.samples.back() {
			if T < Lt {
				return;
			}
			if Done < Ld {
				self.samples.clear();
				(self.run_done, self.run_secs, self.stretch) = (0, 0.0, None);
			}
		}
		if self.stretch.is_none() {
			self.stretch = Some((T, Done));
		}
		self.last_done = Done;
		self.samples.push_back((T, Done));
		let Cutoff = T - SPEED_WINDOW_SECS;
		while self.samples.len() >= 2 && self.samples[1].0 <= Cutoff {
			self.samples.pop_front();
		}

	}

	pub fn pause(&mut self) {

		if !self.paused
			&& let (Some((T0, D0)), Some(&(T1, _))) = (self.stretch.take(), self.samples.back())
		{
			self.run_done += self.last_done.saturating_sub(D0);
			self.run_secs += (T1 - T0).max(0.0);
		}
		self.paused = true;

	}

	pub fn resume(&mut self, T: f64) {
		if self.paused {
			self.paused = false;
			self.samples.clear();
			self.samples.push_back((T, self.last_done));
			self.stretch = Some((T, self.last_done));
		}
	}

	pub fn average(&self, Now: f64) -> Option<f64> {

		if self.paused {
			return None;
		}
		let (T0, D0) = self.stretch?;
		let Secs = self.run_secs + (Now - T0).max(0.0);
		let Done = self.run_done + self.last_done.saturating_sub(D0);
		(Secs >= 2.0).then(|| Done as f64 / Secs)

	}

	pub fn is_paused(&self) -> bool {
		self.paused
	}

	pub fn rate(&self, Now: f64) -> Option<f64> {

		if self.paused {
			return None;
		}
		let &(EndT, EndD) = self.samples.back()?;
		let Cutoff = Now - SPEED_WINDOW_SECS;
		let At = self.samples.partition_point(|S| S.0 <= Cutoff);
		let (BaseT, BaseD) = if At == 0 {
			*self.samples.front()?
		} else {
			let (T0, D0) = self.samples[At - 1];
			let D = match self.samples.get(At) {
				Some(&(T1, D1)) if T1 - T0 <= 1.5f64 => D0 + (D1.saturating_sub(D0) as f64 * (Cutoff - T0) / (T1 - T0)) as u64,
				_ => D0,
			};
			(Cutoff, D)
		};
		if Now - EndT >= 1.5f64 {
			let Span = (Now - BaseT).max(0.75f64);
			return Some(if BaseT >= EndT { 0.0 } else { EndD.saturating_sub(BaseD) as f64 / Span });
		}
		let Span = Now.max(EndT) - BaseT;
		if EndT <= BaseT || Span < 0.75f64 {
			return None;
		}
		Some(EndD.saturating_sub(BaseD) as f64 / Span)

	}
}

pub fn eta_secs(Remaining: u64, Rate: Option<f64>) -> Option<f64> {

	let Rate = Rate?;
	if Remaining == 0 || Rate.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) || !Rate.is_finite() {
		return None;
	}
	let S = Remaining as f64 / Rate;
	(S.is_finite() && S <= MAX_ETA_SECS).then_some(S)

}

pub const HISTORY_BARS: usize = 30;

#[derive(Debug, Clone, Default)]
pub struct SpeedHistory {
	buckets: VecDeque<u64>,
	at: u64,
	last: Option<u64>,
}

impl SpeedHistory {
	pub fn push(&mut self, T: f64, Done: u64) {

		let Ix = (T.max(0.0) / 2.0f64) as u64;
		let Delta = match self.last {
			Some(L) if Done >= L => Done - L,
			_ => 0,
		};
		self.last = Some(Done);
		if self.buckets.is_empty() {
			self.buckets.push_back(0);
			self.at = Ix;
		}
		while self.at < Ix {
			self.buckets.push_back(0);
			self.at += 1;
			if self.buckets.len() > HISTORY_BARS {
				self.buckets.pop_front();
			}
		}
		if let Some(B) = self.buckets.back_mut() {
			*B += Delta;
		}

	}

	pub fn bars(&self, Now: f64) -> Vec<f64> {

		let N = self.buckets.len();
		self.buckets
			.iter()
			.enumerate()
			.map(|(I, &B)| {
				let Secs = if I + 1 == N { (Now - self.at as f64 * 2.0f64).clamp(0.5, 2.0f64) } else { 2.0f64 };
				B as f64 / Secs
			})
			.collect()

	}
}

pub fn normalized(Bars: &[f64]) -> Vec<f32> {

	let Peak = Bars.iter().copied().fold(0.0_f64, f64::max);
	if Peak <= 0.0 {
		return vec![0.0; Bars.len()];
	}
	Bars.iter().map(|&B| (B / Peak) as f32).collect()

}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pace {
	pub speed: Option<f64>,
	pub eta_secs: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct OpStats {
	meter: SpeedMeter,
	history: SpeedHistory,
	on_bytes: Option<bool>,
	reported_speed: Option<f64>,
}

impl OpStats {
	pub fn update(&mut self, T: f64, Units: (u32, u32), Bytes: (u64, u64)) {

		let UseBytes = Bytes.1 > 0;
		if self.on_bytes.is_some_and(|B| B != UseBytes) {
			self.meter = SpeedMeter { paused: self.meter.paused, ..Default::default() };
		}
		self.on_bytes = Some(UseBytes);
		if !UseBytes {
			self.reported_speed = None;
		}
		let Done = if UseBytes { Bytes.0 } else { u64::from(Units.0) };
		self.meter.push(T, Done);
		if UseBytes {
			self.history.push(T, Bytes.0);
		}

	}

	pub fn pause(&mut self) {
		self.meter.pause();
	}

	pub fn resume(&mut self, T: f64) {

		self.reported_speed = None;
		self.meter.resume(T);

	}

	pub fn report_speed(&mut self, Speed: Option<f64>) {
		self.reported_speed = Speed.filter(|V| V.is_finite() && *V >= 0.0);
	}

	pub fn pace(&self, Now: f64, Units: (u32, u32), Bytes: (u64, u64)) -> Pace {

		let UseBytes = self.on_bytes == Some(true);
		let Rate = self.meter.rate(Now);
		let Remaining = if UseBytes { Bytes.1.saturating_sub(Bytes.0) } else { u64::from(Units.1.saturating_sub(Units.0)) };
		let Known = if UseBytes { Bytes.1 > 0 } else { Units.1 > 0 };
		if UseBytes && let Some(Reported) = self.reported_speed.filter(|_| !self.meter.is_paused()) {
			return Pace { speed: Some(Reported), eta_secs: if Known { eta_secs(Remaining, Some(Reported)) } else { None } };
		}
		let Speed = if UseBytes { self.meter.average(Now).or(Rate) } else { None };
		Pace { speed: Speed, eta_secs: if Known { eta_secs(Remaining, Rate) } else { None } }

	}

	pub fn bars(&self, Now: f64) -> Vec<f32> {
		normalized(&self.history.bars(Now))
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brief {
	pub running: bool,
	pub noticed: bool,
	pub asking: bool,
	pub failed: bool,
	pub dismissed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Strip {
	Nothing,
	Running { index: usize, others: usize },
	Failed { index: usize },
}

pub fn strip_pick(Ops: &[Brief]) -> Strip {

	let Shown = |O: &Brief| O.running && (O.noticed || O.asking);
	let Running = Ops.iter().filter(|O| Shown(O)).count();
	let Pick = Ops.iter().rposition(|O| Shown(O) && O.asking).or_else(|| Ops.iter().rposition(Shown));
	if let Some(Index) = Pick {
		return Strip::Running { index: Index, others: Running - 1 };
	}
	match Ops.iter().rposition(|O| O.failed && !O.dismissed) {
		Some(Index) => Strip::Failed { index: Index },
		None => Strip::Nothing,
	}

}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StripFit {
	pub buttons: bool,
	pub chip: bool,
	pub text: bool,
	pub speed: bool,
	pub eta: bool,
}

const BASE_W: f32 = 96.0 + 8.0 + 36.0;

pub const SPEED_W: f32 = 72.0;
pub const ETA_W: f32 = 84.0;

pub fn strip_fit(Avail: f32, Others: usize) -> StripFit {

	let mut Used = BASE_W;
	let mut Take = |W: f32, Still: &mut bool| -> bool {
		if *Still && Used + 10.0f32 + W <= Avail {
			Used += 10.0f32 + W;
			true
		} else {
			*Still = false;
			false
		}
	};
	let mut Still = true;
	let Buttons = Take(56.0f32, &mut Still);
	let Chip = Others > 0 && Take(34.0f32, &mut Still);
	let Text = Take(150.0f32, &mut Still);
	let Speed = Take(SPEED_W, &mut Still);
	let Eta = Take(ETA_W, &mut Still);
	StripFit { buttons: Buttons, chip: Chip, text: Text, speed: Speed, eta: Eta }

}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BarContents {
	pub items: bool,
	pub selected: bool,
	pub duration: bool,
	pub busy: bool,
	pub git: bool,
	pub ide: bool,
	pub update: bool,
}

pub fn strip_room(BarW: f32, C: BarContents) -> f32 {

	let mut Used = 48.0f32;
	for (On, W) in [
		(C.items, 80.0),
		(C.selected, 170.0),
		(C.duration, 160.0),
		(C.busy, 90.0),
		(C.git, 250.0),
		(C.ide, 64.0),
		(C.update, 140.0),
	] {
		if On {
			Used += W + 10.0f32;
		}
	}
	(BarW - Used).max(0.0)

}

pub const CARD_APPEAR_MS: u64 = 600;
pub const CARD_DONE_MS: u64 = 4000;
pub const CARD_CANCELLED_MS: u64 = 2000;
pub const MAX_CARDS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
	Done,
	Cancelled,
	Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardIn {
	pub outcome: Option<Outcome>,
	pub ran_ms: u64,
	pub since_end_ms: u64,
	pub asking: bool,
	pub dismissed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
	Hidden,
	Running,
	Asking,
	Result(Outcome),
}

pub fn card_stage(C: &CardIn) -> Stage {

	if C.dismissed {
		return Stage::Hidden;
	}
	match C.outcome {
		None if C.asking => Stage::Asking,
		None if C.ran_ms >= CARD_APPEAR_MS => Stage::Running,
		None => Stage::Hidden,
		Some(Outcome::Failed) => Stage::Result(Outcome::Failed),
		Some(_) if C.ran_ms < CARD_APPEAR_MS => Stage::Hidden,
		Some(Outcome::Done) if C.since_end_ms < CARD_DONE_MS => Stage::Result(Outcome::Done),
		Some(Outcome::Cancelled) if C.since_end_ms < CARD_CANCELLED_MS => Stage::Result(Outcome::Cancelled),
		Some(_) => Stage::Hidden,
	}

}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stack {
	pub shown: Vec<u64>,
	pub more: usize,
}

pub fn stack(Cards: &[(u64, Stage)]) -> Stack {

	let Rank = |S: Stage| match S {
		Stage::Asking => 0,
		Stage::Result(Outcome::Failed) => 1,
		Stage::Running => 2,
		Stage::Result(_) => 3,
		Stage::Hidden => 4,
	};
	let mut Live: Vec<(usize, u64)> = Cards.iter().enumerate().filter(|(_, C)| C.1 != Stage::Hidden).map(|(I, C)| (I, C.0)).collect();
	Live.sort_by_key(|&(I, _)| (Rank(Cards[I].1), std::cmp::Reverse(I)));
	let More = Live.len().saturating_sub(MAX_CARDS);
	Live.truncate(MAX_CARDS);
	Live.sort_by_key(|&(I, _)| I);
	Stack { shown: Live.into_iter().map(|(_, Id)| Id).collect(), more: More }

}

pub fn middle_truncate(Name: &str, Max: usize) -> String {

	let Chars: Vec<char> = Name.chars().collect();
	if Chars.len() <= Max || Max < 3 {
		return if Max < 3 && Chars.len() > Max { Chars.into_iter().take(Max).collect() } else { Name.to_string() };
	}
	let Keep = Max - 1;
	let Ext = Name.rfind('.').map_or(0, |I| Name[I..].chars().count());
	let Tail = (Ext + 3).clamp(Keep * 2 / 5, Keep * 3 / 5).min(Keep - 1);
	let Head = Keep - Tail;
	let mut Out: String = Chars[..Head].iter().collect();
	Out.push('…');
	Out.extend(&Chars[Chars.len() - Tail..]);
	Out

}

pub const RING_STEPS: usize = 40;
pub const SPIN_SWEEP: usize = RING_STEPS / 4;
pub const SPIN_MS: u64 = 1200;
pub const SPIN_FPS: f32 = RING_STEPS as f32 * 1000.0 / SPIN_MS as f32;
pub const RING_FADE_MS: u64 = 700;
pub const PULSE_MS: u64 = 550;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ring {
	None,
	Track,
	Arc { steps: usize, alpha: f32 },
	Spin { start: usize },
}

pub fn ring(Running: bool, Fraction: Option<f32>, SinceEndMs: Option<u64>, Animations: bool, Ms: u64) -> Ring {

	if Running {
		return match Fraction {
			Some(F) => Ring::Arc { steps: arc_steps(F), alpha: 1.0 },
			None if Animations => Ring::Spin { start: ((Ms % SPIN_MS) * RING_STEPS as u64 / SPIN_MS) as usize },
			None => Ring::Track,
		};
	}
	match SinceEndMs {
		Some(E) if Animations && E < RING_FADE_MS => Ring::Arc { steps: RING_STEPS, alpha: 1.0 - E as f32 / RING_FADE_MS as f32 },
		_ => Ring::None,
	}

}

pub fn arc_steps(Fraction: f32) -> usize {

	let F = if Fraction.is_finite() { Fraction.clamp(0.0, 1.0) } else { 0.0 };
	let S = (F * RING_STEPS as f32).round() as usize;
	if F >= 1.0 { RING_STEPS } else { S.clamp(1, RING_STEPS - 1) }

}

pub fn pulse(Ms: u64) -> Option<(f32, f32)> {

	if Ms >= PULSE_MS {
		return None;
	}
	let T = Ms as f32 / PULSE_MS as f32;
	let Grow = 1.0 - (1.0 - T).powi(3);
	Some((Grow, 0.85 * (1.0 - T)))

}

pub fn pulse_at(T: f32) -> (f32, f32) {

	let T = if T.is_finite() { T.clamp(0.0, 1.0) } else { 1.0 };
	pulse((T * PULSE_MS as f32) as u64).unwrap_or((1.0, 0.0))

}

pub fn fade_alpha(T: f32) -> f32 {
	1.0 - if T.is_finite() { T.clamp(0.0, 1.0) } else { 1.0 }
}

pub fn ring_coverage(Size: usize, Margin: f32, Thickness: f32, Start: usize, Sweep: usize) -> Vec<u8> {

	let C = Size as f32 / 2.0;
	let ROut = C - Margin;
	let RIn = ROut - Thickness;
	let RMid = (ROut + RIn) / 2.0;
	let Full = Sweep >= RING_STEPS;
	let Step = std::f32::consts::TAU / RING_STEPS as f32;
	let A0 = (Start % RING_STEPS) as f32 * Step;
	let Span = Sweep.min(RING_STEPS) as f32 * Step;
	let Cap = |A: f32| (C + RMid * A.sin(), C - RMid * A.cos());
	let (C0, C1) = (Cap(A0), Cap(A0 + Span));
	let Half = Thickness / 2.0;
	let mut Out = vec![0u8; Size * Size];
	for Y in 0..Size {
		for X in 0..Size {
			let mut Hit = 0u32;
			for Sy in 0..4 {
				for Sx in 0..4 {
					let Px = X as f32 + (Sx as f32 + 0.5) / 4.0;
					let Py = Y as f32 + (Sy as f32 + 0.5) / 4.0;
					let (Dx, Dy) = (Px - C, Py - C);
					let R = (Dx * Dx + Dy * Dy).sqrt();
					let OnRing = R >= RIn && R <= ROut;
					let Inside = if Full || !OnRing {
						OnRing
					} else {
						let A = Dx.atan2(-Dy).rem_euclid(std::f32::consts::TAU);
						(A - A0).rem_euclid(std::f32::consts::TAU) <= Span
					};
					let InCap = !Full && Sweep > 0 && {
						let D = |P: (f32, f32)| ((Px - P.0).powi(2) + (Py - P.1).powi(2)).sqrt();
						D(C0) <= Half || D(C1) <= Half
					};
					if Inside || InCap {
						Hit += 1;
					}
				}
			}
			Out[Y * Size + X] = (Hit * 255 / 16) as u8;
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	fn steady(M: &mut SpeedMeter, From: f64, Secs: f64, Rate: f64, Base: u64) -> u64 {

		let mut T = From;
		let mut Done = Base;
		while T < From + Secs {
			T += 0.1;
			Done = Base + ((T - From) * Rate) as u64;
			M.push(T, Done);
		}
		Done

	}

	#[test]
	fn a_steady_copy_reads_its_speed() {

		let mut M = SpeedMeter::default();
		steady(&mut M, 0.0, 5.0, 1_000_000.0, 0);
		let R = M.rate(5.0).unwrap();
		assert!((R - 1_000_000.0).abs() < 30_000.0, "{R}");

	}

	#[test]
	fn too_little_data_gives_no_speed() {

		let mut M = SpeedMeter::default();
		assert_eq!(M.rate(1.0), None);
		M.push(0.1, 1000);
		assert_eq!(M.rate(0.1), None, "one report is not a rate");
		M.push(0.2, 2000);
		assert_eq!(M.rate(0.2), None, "a tenth of a second is not enough to tell");
		M.push(1.0, 10_000);
		assert!(M.rate(1.0).is_some());

	}

	#[test]
	fn a_burst_is_smoothed_and_leaves_the_window() {

		let mut M = SpeedMeter::default();
		let mut Done = steady(&mut M, 0.0, 6.0, 1_000_000.0, 0);
		Done = steady(&mut M, 6.0, 1.0, 50_000_000.0, Done);
		let During = M.rate(7.0).unwrap();
		assert!(During > 5_000_000.0 && During < 20_000_000.0, "the burst is averaged with the 4 s before it: {During}");
		steady(&mut M, 7.0, 6.0, 1_000_000.0, Done);
		let After = M.rate(13.0).unwrap();
		assert!((After - 1_000_000.0).abs() < 100_000.0, "ten seconds later the burst is forgotten: {After}");

	}

	#[test]
	fn a_stall_runs_the_speed_out_to_zero() {

		let mut M = SpeedMeter::default();
		let Done = steady(&mut M, 0.0, 5.0, 1_000_000.0, 0);
		assert!(M.rate(5.2).unwrap() > 500_000.0, "a short silence is not a stall");
		let Mid = M.rate(7.0).unwrap();
		assert!(Mid > 0.0 && Mid < 1_000_000.0, "falling: {Mid}");
		assert_eq!(M.rate(12.0), Some(0.0), "after the window has passed it is 0");
		steady(&mut M, 12.0, 3.0, 2_000_000.0, Done);
		assert!(M.rate(15.0).unwrap() > 1_000_000.0);

	}

	#[test]
	fn pausing_does_not_pull_the_average_down() {

		let mut M = SpeedMeter::default();
		let Done = steady(&mut M, 0.0, 5.0, 1_000_000.0, 0);
		M.pause();
		assert_eq!(M.rate(8.0), None, "no speed while paused");
		assert!(M.is_paused());
		M.push(9.0, Done);
		M.resume(3600.0);
		assert_eq!(M.rate(3600.0), None, "starting over");
		steady(&mut M, 3600.0, 3.0, 1_000_000.0, Done);
		let R = M.rate(3603.0).unwrap();
		assert!((R - 1_000_000.0).abs() < 50_000.0, "the hour away is not counted: {R}");

	}

	#[test]
	fn a_counter_that_restarts_starts_the_average_over() {

		let mut M = SpeedMeter::default();
		steady(&mut M, 0.0, 3.0, 1_000_000.0, 0);
		M.push(3.1, 0);
		M.push(4.0, 500);
		let R = M.rate(4.0).unwrap();
		assert!(R < 1000.0, "{R}");
		M.push(1.0, 999_999_999);
		assert!(M.rate(4.0).unwrap() < 1000.0);

	}

	#[test]
	fn the_time_left() {

		assert_eq!(eta_secs(1000, Some(100.0)), Some(10.0));
		assert_eq!(eta_secs(0, Some(100.0)), None, "nothing left");
		assert_eq!(eta_secs(1000, Some(0.0)), None, "a stalled copy has no end in sight");
		assert_eq!(eta_secs(1000, None), None);
		assert_eq!(eta_secs(1000, Some(f64::NAN)), None);
		assert_eq!(eta_secs(u64::MAX, Some(1.0)), None, "years are not an estimate");

	}

	#[test]
	fn stats_give_speed_in_bytes_and_eta_from_the_same_rate() {

		let mut S = OpStats::default();
		let Total = 100_000_000u64;
		let mut T = 0.0;
		while T < 5.0 {
			T += 0.1;
			let Done = (T * 10_000_000.0) as u64;
			S.update(T, ((Done * 1000 / Total) as u32, 1000), (Done, Total));
		}
		let Done = (T * 10_000_000.0) as u64;
		let Pace = S.pace(T, ((Done * 1000 / Total) as u32, 1000), (Done, Total));
		let Speed = Pace.speed.unwrap();
		assert!((Speed - 10_000_000.0).abs() < 400_000.0, "{Speed}");
		let Eta = Pace.eta_secs.unwrap();
		assert!((Eta - 5.0).abs() < 0.5, "{Eta}");
		assert_eq!(S.bars(T).len(), 3, "five seconds = three bars of two");

	}

	#[test]
	fn a_reported_speed_is_the_speed_and_time_left_on_the_card() {

		let mut S = OpStats::default();
		let Total = 28_300_000_000u64;
		let mut T = 0.0;
		while T < 10.0 {
			T += 0.5;
			let Done = (T * 5_000_000.0) as u64;
			S.update(T, (0, 1), (Done, Total));
		}
		let Done = (T * 5_000_000.0) as u64;
		S.report_speed(Some(12_000_000.0));
		let Pace = S.pace(T, (0, 1), (Done, Total));
		assert_eq!(Pace.speed, Some(12_000_000.0));
		let Eta = Pace.eta_secs.unwrap();
		assert!((Eta - (Total - Done) as f64 / 12_000_000.0).abs() < 0.01, "{Eta}");
		S.pause();
		assert_eq!(S.pace(T + 1.0, (0, 1), (Done, Total)), Pace::default());
		S.resume(T + 2.0);
		assert_ne!(S.pace(T + 2.0, (0, 1), (Done, Total)).speed, Some(12_000_000.0));

	}

	#[test]
	fn the_speed_shown_is_the_runs_average_and_a_pause_is_left_out() {

		let mut M = SpeedMeter::default();
		let mut T = 0.0;
		while T < 4.0 - 1e-9 {
			T += 0.1;
			M.push(T, (T * 10_000_000.0) as u64);
		}
		M.pause();
		assert_eq!(M.average(T + 3.0), None, "no speed while it waits");
		T += 6.0;
		M.resume(T);
		let (Start, Base) = (T, M.last_done);
		while T < Start + 4.0 - 1e-9 {
			T += 0.1;
			M.push(T, Base + ((T - Start) * 30_000_000.0) as u64);
		}
		let Avg = M.average(T).unwrap();
		assert!((Avg - 20_000_000.0).abs() < 1_000_000.0, "{Avg}");
		let Now = M.rate(T).unwrap();
		assert!((Now - 30_000_000.0).abs() < 1_500_000.0, "the time left still follows the last seconds: {Now}");

	}

	#[test]
	fn an_engine_without_bytes_gives_a_time_left_but_no_speed() {

		let mut S = OpStats::default();
		let mut T = 0.0;
		while T < 4.0 {
			T += 0.1;
			S.update(T, ((T * 100.0) as u32, 1000), (0, 0));
		}
		let Pace = S.pace(T, ((T * 100.0) as u32, 1000), (0, 0));
		assert_eq!(Pace.speed, None);
		let Eta = Pace.eta_secs.unwrap();
		assert!((Eta - 6.0).abs() < 0.6, "{Eta}");

	}

	#[test]
	fn when_the_byte_count_ends_the_units_carry_on_with_a_time_left() {

		let mut S = OpStats::default();
		let mut T = 0.0;
		while T < 4.0 {
			T += 0.1;
			S.update(T, (1000, 1000), ((T * 1_000_000.0) as u64, 8_000_000));
		}
		assert!(S.pace(T, (1000, 1000), ((T * 1_000_000.0) as u64, 8_000_000)).speed.is_some());
		let mut U = 0u32;
		while U < 400 {
			T += 0.1;
			U += 40;
			S.update(T, (U, 1000), (0, 0));
		}
		let Pace = S.pace(T, (U, 1000), (0, 0));
		assert_eq!(Pace.speed, None, "units are not bytes");
		let Eta = Pace.eta_secs.expect("a time left from the units");
		assert!((Eta - 1.5).abs() < 0.5, "{Eta}");

	}

	#[test]
	fn an_unknown_total_has_no_time_left() {

		let mut S = OpStats::default();
		for I in 1..40 {
			S.update(I as f64 * 0.1, (0, 0), (0, 0));
		}
		assert_eq!(S.pace(4.0, (0, 0), (0, 0)), Pace::default());
		let Fresh = OpStats::default();
		assert_eq!(Fresh.pace(0.0, (0, 0), (0, 0)), Pace::default());

	}

	#[test]
	fn a_pause_in_the_stats_hides_the_pace() {

		let mut S = OpStats::default();
		for I in 1..60 {
			let T = I as f64 * 0.1;
			S.update(T, (I * 10, 1000), ((I as u64) * 1_000_000, 100_000_000));
		}
		assert!(S.pace(6.0, (590, 1000), (59_000_000, 100_000_000)).speed.is_some());
		S.pause();
		assert_eq!(S.pace(7.0, (590, 1000), (59_000_000, 100_000_000)), Pace::default());
		S.resume(10.0);
		let Pace = S.pace(10.0, (590, 1000), (59_000_000, 100_000_000));
		assert!(Pace.speed.is_some_and(|v| (v - 10_000_000.0).abs() < 500_000.0), "{Pace:?}");
		assert_eq!(Pace.eta_secs, None);

	}

	#[test]
	fn the_history_is_bars_of_two_seconds_and_a_stall_is_a_hole() {

		let mut H = SpeedHistory::default();
		let mut Done = 0u64;
		for I in 1..40 {
			Done += 100_000;
			H.push(I as f64 * 0.1, Done);
		}
		Done += 100_000;
		H.push(8.1, Done);
		let Bars = H.bars(8.1);
		assert_eq!(Bars.len(), 5);
		assert!((Bars[0] - 1_000_000.0).abs() < 150_000.0 && (Bars[1] - 1_000_000.0).abs() < 150_000.0, "{Bars:?}");
		assert_eq!((Bars[2], Bars[3]), (0.0, 0.0), "{Bars:?}");
		let N = normalized(&Bars);
		assert!(N.iter().all(|&v| (0.0..=1.0).contains(&v)));
		assert!(N[0] > 0.85);
		assert_eq!(normalized(&[0.0, 0.0]), vec![0.0, 0.0]);
		assert!(normalized(&[]).is_empty());

	}

	#[test]
	fn the_history_keeps_the_last_minute() {

		let mut H = SpeedHistory::default();
		for I in 0..400 {
			H.push(I as f64, I as u64 * 1000);
		}
		assert_eq!(H.bars(400.0).len(), HISTORY_BARS);

	}

	fn run(Asking: bool) -> Brief {
		Brief { running: true, noticed: true, asking: Asking, failed: false, dismissed: false }
	}
	fn fresh() -> Brief {
		Brief { running: true, noticed: false, asking: false, failed: false, dismissed: false }
	}
	fn fail(Dismissed: bool) -> Brief {
		Brief { running: false, noticed: true, asking: false, failed: true, dismissed: Dismissed }
	}
	fn done() -> Brief {
		Brief { running: false, noticed: true, asking: false, failed: false, dismissed: false }
	}

	#[test]
	fn a_short_operation_never_flashes_the_strip() {

		assert_eq!(strip_pick(&[fresh()]), Strip::Nothing);
		assert_eq!(strip_pick(&[run(false), fresh()]), Strip::Running { index: 0, others: 0 });
		let Ask = Brief { asking: true, ..fresh() };
		assert_eq!(strip_pick(&[Ask]), Strip::Running { index: 0, others: 0 });
		assert_eq!(strip_pick(&[Brief { running: false, failed: true, ..fresh() }]), Strip::Failed { index: 0 });

	}

	#[test]
	fn the_strip_shows_the_newest_running_one_and_counts_the_rest() {

		assert_eq!(strip_pick(&[]), Strip::Nothing);
		assert_eq!(strip_pick(&[done(), fail(true)]), Strip::Nothing);
		assert_eq!(strip_pick(&[run(false)]), Strip::Running { index: 0, others: 0 });
		assert_eq!(strip_pick(&[run(false), done(), run(false), run(false)]), Strip::Running { index: 3, others: 2 });
		assert_eq!(strip_pick(&[run(false), done()]), Strip::Running { index: 0, others: 0 });

	}

	#[test]
	fn a_question_comes_before_a_newer_operation() {

		assert_eq!(strip_pick(&[run(true), run(false)]), Strip::Running { index: 0, others: 1 });
		assert_eq!(strip_pick(&[run(true), run(true), run(false)]), Strip::Running { index: 1, others: 2 });

	}

	#[test]
	fn a_failure_is_shown_until_it_is_looked_at_and_never_over_a_running_one() {

		assert_eq!(strip_pick(&[fail(false)]), Strip::Failed { index: 0 });
		assert_eq!(strip_pick(&[fail(false), fail(false), done()]), Strip::Failed { index: 1 });
		assert_eq!(strip_pick(&[fail(true)]), Strip::Nothing);
		assert_eq!(strip_pick(&[fail(false), run(false)]), Strip::Running { index: 1, others: 0 });

	}

	#[test]
	fn a_narrow_window_loses_the_time_then_the_speed_then_the_text() {

		let Full = strip_fit(2000.0, 2);
		assert_eq!(Full, StripFit { buttons: true, chip: true, text: true, speed: true, eta: true });
		let mut Order = Vec::new();
		let mut Prev = Full;
		let mut W = 1000.0;
		while W > 100.0 {
			let F = strip_fit(W, 2);
			for (Name, Was, Is) in [("eta", Prev.eta, F.eta), ("speed", Prev.speed, F.speed), ("text", Prev.text, F.text), ("chip", Prev.chip, F.chip), ("buttons", Prev.buttons, F.buttons)] {
				if Was && !Is {
					Order.push(Name);
				}
			}
			Prev = F;
			W -= 1.0;
		}
		assert_eq!(Order, ["eta", "speed", "text", "chip", "buttons"]);

	}

	#[test]
	fn the_strip_has_no_gap_in_the_middle() {

		for W in 0..1200 {
			let F = strip_fit(W as f32, 1);
			assert!(!F.chip || F.buttons, "{W}");
			assert!(!F.text || F.chip, "{W}");
			assert!(!F.speed || F.text, "{W}");
			assert!(!F.eta || F.speed, "{W}");
		}
		let F = strip_fit(1000.0, 0);
		assert!(!F.chip && F.buttons && F.text && F.speed && F.eta);
		assert_eq!(strip_fit(0.0, 0), StripFit { buttons: false, chip: false, text: false, speed: false, eta: false });

	}

	fn running(Ms: u64) -> CardIn {
		CardIn { outcome: None, ran_ms: Ms, since_end_ms: 0, asking: false, dismissed: false }
	}
	fn ended(O: Outcome, Ran: u64, Since: u64) -> CardIn {
		CardIn { outcome: Some(O), ran_ms: Ran, since_end_ms: Since, asking: false, dismissed: false }
	}

	#[test]
	fn a_card_waits_before_it_appears() {

		assert_eq!(card_stage(&running(0)), Stage::Hidden);
		assert_eq!(card_stage(&running(599)), Stage::Hidden);
		assert_eq!(card_stage(&running(600)), Stage::Running);
		assert_eq!(card_stage(&running(60_000)), Stage::Running);

	}

	#[test]
	fn a_short_operation_never_flashes_a_card_not_even_its_result() {

		assert_eq!(card_stage(&ended(Outcome::Done, 200, 10)), Stage::Hidden);
		assert_eq!(card_stage(&ended(Outcome::Cancelled, 599, 10)), Stage::Hidden);

	}

	#[test]
	fn a_result_stays_four_seconds() {

		assert_eq!(card_stage(&ended(Outcome::Done, 5000, 0)), Stage::Result(Outcome::Done));
		assert_eq!(card_stage(&ended(Outcome::Done, 5000, 3999)), Stage::Result(Outcome::Done));
		assert_eq!(card_stage(&ended(Outcome::Done, 5000, 4000)), Stage::Hidden);
		assert_eq!(card_stage(&ended(Outcome::Cancelled, 5000, 1999)), Stage::Result(Outcome::Cancelled));
		assert_eq!(card_stage(&ended(Outcome::Cancelled, 5000, 2000)), Stage::Hidden);

	}

	#[test]
	fn a_failure_stays_until_sent_away_even_after_a_short_run() {

		assert_eq!(card_stage(&ended(Outcome::Failed, 50, 0)), Stage::Result(Outcome::Failed));
		assert_eq!(card_stage(&ended(Outcome::Failed, 50, 3_600_000)), Stage::Result(Outcome::Failed));
		let mut C = ended(Outcome::Failed, 50, 10);
		C.dismissed = true;
		assert_eq!(card_stage(&C), Stage::Hidden);
		let mut R = running(10_000);
		R.dismissed = true;
		assert_eq!(card_stage(&R), Stage::Hidden);

	}

	#[test]
	fn a_question_shows_at_once() {

		let mut C = running(100);
		C.asking = true;
		assert_eq!(card_stage(&C), Stage::Asking);

	}

	#[test]
	fn at_most_three_cards_and_a_count_of_the_rest() {

		let Run = Stage::Running;
		let S = stack(&[(1, Run), (2, Run), (3, Run)]);
		assert_eq!((S.shown.as_slice(), S.more), (&[1, 2, 3][..], 0));
		let S = stack(&[(1, Run), (2, Run), (3, Run), (4, Run), (5, Run)]);
		assert_eq!(S.shown, vec![3, 4, 5], "the newest three, drawn oldest on top");
		assert_eq!(S.more, 2);
		assert_eq!(stack(&[(1, Stage::Hidden)]), Stack::default());
		assert_eq!(stack(&[]), Stack::default());

	}

	#[test]
	fn a_question_and_a_failure_beat_what_merely_runs() {

		let Run = Stage::Running;
		let S = stack(&[(1, Stage::Asking), (2, Run), (3, Run), (4, Run), (5, Stage::Result(Outcome::Failed)), (6, Stage::Result(Outcome::Done))]);
		assert_eq!(S.shown, vec![1, 4, 5], "the question, the failure and the newest runner");
		assert_eq!(S.more, 3);
		let S = stack(&[(1, Stage::Result(Outcome::Done)), (2, Run), (3, Run), (4, Run)]);
		assert_eq!(S.shown, vec![2, 3, 4]);
		assert_eq!(S.more, 1);

	}

	#[test]
	fn long_names_are_cut_in_the_middle_and_keep_their_ending() {

		assert_eq!(middle_truncate("kısa.txt", 20), "kısa.txt");
		assert_eq!(middle_truncate("tam yirmi karakter.", 19), "tam yirmi karakter.");
		let Cut = middle_truncate("yaz_tatili_2025_final_v3.mp4", 20);
		assert_eq!(Cut.chars().count(), 20, "{Cut}");
		assert!(Cut.starts_with("yaz_ta") && Cut.ends_with("v3.mp4") && Cut.contains('…'), "{Cut}");
		let Cut = middle_truncate("abcdefghijklmnopqrstuvwxyz", 11);
		assert_eq!(Cut.chars().count(), 11);
		assert!(Cut.starts_with("abc") && Cut.ends_with("xyz") && Cut.contains('…'), "{Cut}");
		let Cut = middle_truncate("a.verylongextensionhere", 10);
		assert_eq!(Cut.chars().count(), 10);
		assert!(Cut.starts_with("a.v"), "{Cut}");
		let Cut = middle_truncate("çğüşıöçğüşıö_çok_uzun_ad.pdf", 12);
		assert_eq!(Cut.chars().count(), 12);
		assert!(Cut.ends_with(".pdf"));
		assert_eq!(middle_truncate("abcdef", 0), "");
		assert_eq!(middle_truncate("abcdef", 2), "ab");
		assert_eq!(middle_truncate("", 5), "");

	}

	#[test]
	fn the_ring_follows_the_progress() {

		assert_eq!(arc_steps(0.0), 1, "a start is not an empty circle");
		assert_eq!(arc_steps(0.5), RING_STEPS / 2);
		assert_eq!(arc_steps(0.999), RING_STEPS - 1, "closed only at the end");
		assert_eq!(arc_steps(1.0), RING_STEPS);
		assert_eq!(arc_steps(7.0), RING_STEPS);
		assert_eq!(arc_steps(-1.0), 1);
		assert_eq!(arc_steps(f32::NAN), 1);
		let mut Last = 0;
		for I in 0..=100 {
			let S = arc_steps(I as f32 / 100.0);
			assert!(S >= Last, "never shrinks as the progress grows");
			Last = S;
		}

	}

	#[test]
	fn before_the_first_report_a_short_arc_goes_round() {

		assert_eq!(ring(true, None, None, true, 0), Ring::Spin { start: 0 });
		assert_eq!(ring(true, None, None, true, SPIN_MS / 2), Ring::Spin { start: RING_STEPS / 2 });
		assert_eq!(ring(true, None, None, true, SPIN_MS), Ring::Spin { start: 0 });
		let Starts: std::collections::BTreeSet<usize> = (0..SPIN_MS).step_by(10).map(|Ms| match ring(true, None, None, true, Ms) {
			Ring::Spin { start: Start } => Start,
			R => panic!("{R:?}"),
		}).collect();
		assert_eq!(Starts.len(), RING_STEPS, "it visits every position");
		assert!(Starts.iter().all(|&s| s < RING_STEPS));

	}

	#[test]
	fn with_animations_off_the_ring_only_shows_the_amount() {

		assert_eq!(ring(true, None, None, false, 500), Ring::Track, "nothing to show, nothing moves");
		assert_eq!(ring(true, Some(0.5), None, false, 500), Ring::Arc { steps: RING_STEPS / 2, alpha: 1.0 });
		assert_eq!(ring(false, None, Some(100), false, 0), Ring::None, "it just goes at the end");

	}

	#[test]
	fn a_finished_ring_closes_and_fades() {

		assert_eq!(ring(false, None, None, true, 0), Ring::None, "nothing animates when nothing runs");
		match ring(false, Some(1.0), Some(0), true, 0) {
			Ring::Arc { steps: Steps, alpha: Alpha } => assert_eq!((Steps, Alpha), (RING_STEPS, 1.0)),
			R => panic!("{R:?}"),
		}
		match ring(false, None, Some(RING_FADE_MS / 2), true, 0) {
			Ring::Arc { steps: Steps, alpha: Alpha } => assert!(Steps == RING_STEPS && (Alpha - 0.5).abs() < 0.01),
			R => panic!("{R:?}"),
		}
		assert_eq!(ring(false, None, Some(RING_FADE_MS), true, 0), Ring::None);
		assert_eq!(ring(false, None, Some(60_000), true, 0), Ring::None);

	}

	#[test]
	fn the_pulse_is_short_and_fades() {

		let (G0, A0) = pulse(0).unwrap();
		assert_eq!(G0, 0.0);
		assert!(A0 > 0.8);
		let (G1, A1) = pulse(PULSE_MS / 2).unwrap();
		assert!(G1 > 0.5 && A1 < A0);
		assert_eq!(pulse(PULSE_MS), None);
		assert_eq!(pulse(10_000), None);

	}

	#[test]
	fn the_pulse_and_the_fade_follow_their_own_fixed_clock() {

		for I in 0..=20 {
			let T = I as f32 / 20.0;
			let Want = pulse((T * PULSE_MS as f32) as u64).unwrap_or((1.0, 0.0));
			assert_eq!(pulse_at(T), Want, "{T}");
		}
		assert_eq!(pulse_at(0.0).0, 0.0);
		assert_eq!(pulse_at(1.0), (1.0, 0.0));
		let mut Last = (0.0, 1.0);
		for I in 0..=100 {
			let (G, A) = pulse_at(I as f32 / 100.0);
			assert!(G >= Last.0 && A <= Last.1 && (0.0..=1.0).contains(&G) && (0.0..=1.0).contains(&A));
			Last = (G, A);
		}
		assert_eq!(fade_alpha(0.0), 1.0);
		assert_eq!(fade_alpha(0.5), 0.5);
		assert_eq!(fade_alpha(1.0), 0.0);
		assert_eq!(fade_alpha(7.0), 0.0);
		assert_eq!(fade_alpha(f32::NAN), 0.0);

	}

	#[test]
	fn the_turning_arc_is_drawn_once_per_position_and_no_more() {

		let FrameMs = 1000.0 / SPIN_FPS;
		let StepMs = SPIN_MS as f32 / RING_STEPS as f32;
		assert!((FrameMs - StepMs).abs() < 0.01, "{FrameMs} vs {StepMs}");
		assert!(std::hint::black_box(SPIN_FPS) < 60.0, "{SPIN_FPS}");

	}

	#[test]
	fn the_strips_room_is_what_the_status_bar_leaves() {

		let Empty = BarContents::default();
		assert_eq!(strip_room(1000.0, Empty), 952.0);
		let Busy = BarContents { items: true, selected: true, git: true, ide: true, update: true, ..Empty };
		assert!(strip_room(1000.0, Busy) < strip_room(1000.0, BarContents { items: true, ..Empty }));
		assert_eq!(strip_room(100.0, Busy), 0.0);
		assert_eq!(strip_room(0.0, Empty), 0.0);
		let Compact = strip_room(420.0 - 10.0, BarContents { items: true, ..Empty });
		assert!(Compact >= 140.0 + 10.0 + 56.0, "{Compact}");
		let F = strip_fit(Compact, 0);
		assert!(F.buttons);
		let A = strip_room(900.0, BarContents { items: true, ..Empty });
		let B = strip_room(900.0, BarContents { items: true, git: true, ..Empty });
		assert!(B < A);

	}

	#[test]
	fn strip_room_accounts_for_selected_media_duration() {

		let Empty = BarContents::default();
		let Without = strip_room(1000.0, BarContents { items: true, selected: true, ..Empty });
		let WithDuration = strip_room(1000.0, BarContents { items: true, selected: true, duration: true, ..Empty });
		assert!(WithDuration < Without);
		assert_eq!(Without - WithDuration, 160.0 + 10.0f32);

	}

	fn at(Px: &[u8], Size: usize, X: usize, Y: usize) -> u8 {
		Px[Y * Size + X]
	}

	#[test]
	fn the_full_ring_is_a_ring() {

		let Size = 64;
		let Px = ring_coverage(Size, 3.0, 4.0, 0, RING_STEPS);
		assert_eq!(Px.len(), Size * Size);
		assert_eq!(at(&Px, Size, 32, 32 - 27), 255, "top of the band");
		assert_eq!(at(&Px, Size, 32 + 27, 32), 255, "right");
		assert_eq!(at(&Px, Size, 32, 32 + 27), 255, "bottom");
		assert_eq!(at(&Px, Size, 32 - 27, 32), 255, "left");
		assert_eq!(at(&Px, Size, 32, 32), 0);
		assert_eq!(at(&Px, Size, 1, 1), 0);
		assert!(Px.iter().any(|&v| v > 0 && v < 255));
		for Y in 0..Size {
			for X in 0..Size {
				let A = at(&Px, Size, X, Y) as i32;
				let B = at(&Px, Size, Size - 1 - X, Y) as i32;
				assert!((A - B).abs() <= 1, "{X},{Y}");
			}
		}

	}

	#[test]
	fn an_arc_starts_at_the_top_and_goes_clockwise() {

		let Size = 64;
		let Px = ring_coverage(Size, 3.0, 4.0, 0, RING_STEPS / 4);
		assert!(at(&Px, Size, 32 + 10, 32 - 27) > 200, "just right of the top is inside");
		assert!(at(&Px, Size, 32 + 27, 32) > 100, "the 3 o'clock end (a rounded cap)");
		assert_eq!(at(&Px, Size, 32 - 10, 32 - 27), 0, "just left of the top is outside");
		assert_eq!(at(&Px, Size, 32, 32 + 27), 0, "the bottom is outside");
		assert_eq!(at(&Px, Size, 32 - 27, 32), 0, "the left is outside");
		let Px = ring_coverage(Size, 3.0, 4.0, RING_STEPS / 2, RING_STEPS / 4);
		assert!(at(&Px, Size, 32 - 10, 32 + 25) > 200, "past 6 o'clock towards 9");
		assert_eq!(at(&Px, Size, 32 + 10, 32 - 27), 0);

	}

	#[test]
	fn more_steps_cover_more() {

		let Sum = |Steps| ring_coverage(64, 3.0, 4.0, 0, Steps).iter().map(|&V| u64::from(V)).sum::<u64>();
		let mut Last = 0;
		for S in 1..=RING_STEPS {
			let V = Sum(S);
			assert!(V > Last, "step {S}");
			Last = V;
		}
		let Full = Sum(RING_STEPS);
		let Half = Sum(RING_STEPS / 2);
		assert!(Half * 2 > Full && Half * 2 < Full + Full / 4, "half is about half (plus the caps): {Half} {Full}");

	}
}

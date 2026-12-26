use std::sync::LazyLock;
use std::time::Instant;

use fw_win::dock::layout::radius;
use fw_win::glass::{GlassEffects, GlassOptions, GlassState, Shadow};

use super::look::Palette;
use super::tone::Tone;

pub fn now_ms() -> u64 {

	static START: LazyLock<Instant> = LazyLock::new(Instant::now);
	START.elapsed().as_millis() as u64

}

pub use crate::glass_watch::{Act, Machine, Phase};

pub fn radius_px(Scale: f32) -> f32 {
	radius() * Scale.max(0.1)
}

pub fn options(Dark: bool, Scale: f32, Shape: [f32; 4]) -> GlassOptions {
	GlassOptions { dark: Dark, radius_px: Some(radius_px(Scale)), cut_corners: true, shape: Some(Shape), shadow: shadow_on().then_some(Shadow::SOFT), notch_ear: None }
}

fn shadow_on() -> bool {
	fw_win::dock::layout::shadow_on()
}

pub const NO_SHAPE: [f32; 4] = [0.0; 4];

pub struct IslandGlass {
	hwnd: isize,
	machine: Machine,
	tone: Tone,
	scale: f32,
	shape: [f32; 4],
	sent_dark: bool,
	sent_radius: f32,
	attached: bool,
	hidden: bool,
	plain: bool,
	opacity_zero: bool,
	merged: bool,
	effects: GlassEffects,
	backdrop_dark: Option<bool>,
}

static ADAPTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_adaptive(On: bool) {
	ADAPTIVE.store(On, std::sync::atomic::Ordering::Relaxed);
}

fn adaptive() -> bool {
	ADAPTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

impl IslandGlass {
	pub fn new() -> IslandGlass {
		IslandGlass { hwnd: 0, machine: Machine::default(), tone: Tone::new(true), scale: 1.0, shape: NO_SHAPE, sent_dark: true, sent_radius: fw_win::dock::layout::DEFAULT_RADIUS, attached: false, hidden: false, plain: super::look::plain(), opacity_zero: super::look::opacity() == Some(0), merged: false, effects: GlassEffects::default(), backdrop_dark: None }
	}

	pub fn set_hidden(&mut self, Hidden: bool) {

		if Hidden == self.hidden {
			return;
		}
		self.hidden = Hidden;
		if self.attached {
			fw_win::glass::set_options(self.hwnd, self.engine_options());
		}

	}

	pub fn set_plain(&mut self, Plain: bool) {

		if Plain == self.plain {
			return;
		}
		self.plain = Plain;
		if Plain {
			self.release();
		} else if self.hwnd != 0 && !self.attached {
			self.machine = Machine::default();
			self.attach(now_ms());
		} else if self.attached {
			fw_win::glass::set_options(self.hwnd, self.engine_options());
		}

	}

	pub fn plain(&self) -> bool {
		self.plain
	}

	pub fn set_opacity_zero(&mut self, Zero: bool) {

		if Zero == self.opacity_zero {
			return;
		}
		self.opacity_zero = Zero;
		if self.attached {
			fw_win::glass::set_options(self.hwnd, self.engine_options());
		}

	}

	pub fn opacity_zero(&self) -> bool {
		self.opacity_zero
	}

	pub fn set_merged(&mut self, Merged: bool) -> bool {

		if Merged == self.merged {
			return false;
		}
		self.merged = Merged;
		if self.attached {
			fw_win::glass::set_options(self.hwnd, self.engine_options());
		}
		true

	}

	pub fn merged(&self) -> bool {
		self.merged
	}

	pub fn set_effects(&mut self, Effects: GlassEffects) {

		if Effects == self.effects {
			return;
		}
		self.effects = Effects;
		if self.attached {
			fw_win::glass::set_effects(self.hwnd, Effects);
		}

	}

	pub fn set_backdrop_dark(&mut self, Dark: Option<bool>, NowMs: u64) -> bool {

		if Dark == self.backdrop_dark {
			return false;
		}
		self.backdrop_dark = Dark;
		match Dark {
			Some(D) => {
				let Changed = self.tone.set_forced(D, NowMs);
				if Changed {
					self.send_tint();
				}
				Changed
			}
			None => self.poll_tone(NowMs),
		}

	}

	pub fn hwnd(&self) -> isize {
		self.hwnd
	}

	fn engine_options(&self) -> GlassOptions {
		options(self.sent_dark, self.scale, if self.hidden || self.plain || self.merged || self.opacity_zero { NO_SHAPE } else { self.shape })
	}

	pub fn set_shape(&mut self, Shape: [f32; 4]) {

		if Shape == self.shape {
			return;
		}
		self.shape = Shape;
		if self.attached && !self.hidden && !self.plain && !self.merged && !self.opacity_zero {
			fw_win::glass::set_options(self.hwnd, self.engine_options());
		}

	}

	pub fn shape(&self) -> [f32; 4] {
		self.shape
	}

	pub fn fallback(&self) -> bool {
		self.machine.fallback()
	}

	pub fn settled(&self) -> bool {
		self.plain || self.opacity_zero || self.machine.settled()
	}

	pub fn palette(&self, NowMs: u64) -> Palette {
		Palette { mix: self.tone.mix(NowMs) }
	}

	pub fn dark(&self) -> bool {
		self.tone.glass_dark()
	}

	pub fn tone_settled(&self, NowMs: u64) -> bool {
		self.tone.settled(NowMs)
	}

	pub fn poll_tone(&mut self, NowMs: u64) -> bool {

		if let Some(Dark) = self.backdrop_dark {
			let Changed = self.tone.set_forced(Dark, NowMs);
			if Changed {
				self.send_tint();
			}
			return Changed;
		}
		if !adaptive() {
			let Changed = self.tone.feed(None, NowMs);
			if Changed {
				self.send_tint();
			}
			return Changed;
		}
		if self.hidden || self.merged {
			return false;
		}
		if self.opacity_zero {
			let Changed = self.tone.feed(None, NowMs);
			if Changed {
				self.send_tint();
			}
			return Changed;
		}
		let Luma = if self.attached && !self.machine.fallback() { fw_win::glass::backdrop_luma(self.hwnd) } else { None };
		let Changed = self.tone.feed(Luma, NowMs);
		if Changed {
			self.send_tint();
		}
		Changed

	}

	fn send_tint(&mut self) {

		let Dark = self.tone.glass_dark();
		if self.attached && Dark != self.sent_dark {
			fw_win::glass::set_dark(self.hwnd, Dark);
			self.sent_dark = Dark;
		}

	}

	pub fn start(&mut self, Hwnd: isize, Dark: bool, Scale: f32, NowMs: u64) {

		self.hwnd = Hwnd;
		self.tone = Tone::new(Dark);
		if let Some(Forced) = self.backdrop_dark {
			self.tone.set_forced(Forced, NowMs);
		}
		self.scale = Scale;
		self.machine = Machine::default();
		self.attach(NowMs);

	}

	fn attach(&mut self, NowMs: u64) {

		if self.plain {
			return;
		}
		if self.hwnd == 0 || !crate::settings::glass_available() {
			self.machine.attach_failed(NowMs);
			return;
		}
		let Dark = self.tone.glass_dark();
		if fw_win::glass::attach_with(self.hwnd, options(Dark, self.scale, if self.hidden || self.plain || self.merged || self.opacity_zero { NO_SHAPE } else { self.shape })) {
			self.sent_dark = Dark;
			self.sent_radius = fw_win::dock::layout::radius();
			self.attached = true;
			if self.effects != GlassEffects::default() {
				fw_win::glass::set_effects(self.hwnd, self.effects);
			}
		} else {
			let Why = match fw_win::glass::state(self.hwnd) {
				GlassState::Failed(Why) => Why,
				_ => "the glass engine did not accept the window".into(),
			};
			log::warn!("dock glass: {Why}");
			self.release();
			self.machine.attach_failed(NowMs);
		}

	}

	pub fn sync(&mut self, Dark: bool, Scale: f32, NowMs: u64) {

		let ScaleChanged = (Scale - self.scale).abs() > 0.001;
		self.scale = Scale;
		let Known = self.backdrop_dark.is_some()
			|| (adaptive() && self.attached && !self.machine.fallback() && fw_win::glass::backdrop_luma(self.hwnd).is_some());
		self.tone.set_system(Dark, Known, NowMs);
		if !self.attached {
			return;
		}
		let RadiusChanged = (fw_win::dock::layout::radius() - self.sent_radius).abs() > 0.01;
		if ScaleChanged || RadiusChanged {
			self.sent_dark = self.tone.glass_dark();
			self.sent_radius = fw_win::dock::layout::radius();
			fw_win::glass::set_options(self.hwnd, self.engine_options());
		} else {
			self.send_tint();
		}

	}

	pub fn tick(&mut self, NowMs: u64) -> bool {

		if self.plain {
			return false;
		}
		let Before = self.machine.fallback();
		let Engine = if self.attached { fw_win::glass::state(self.hwnd) } else { GlassState::Off };
		let act = if self.attached || matches!(self.machine.phase, Phase::Failed { .. }) { self.machine.observe(&Engine, NowMs) } else { Act::Nothing };
		match act {
			Act::Nothing => {}
			Act::GiveUp(Why) => {
				log::warn!("dock glass: giving up on this island for now, it paints its own fill: {Why}");
				crate::glass::note_failure(&Why);
				self.release();
			}
			Act::Retry => {
				log::info!("dock glass: trying again");
				self.attach(NowMs);
			}
		}
		Before != self.machine.fallback()

	}

	pub fn recover_after_wake(&mut self, NowMs: u64) -> bool {

		if self.plain || self.hwnd == 0 {
			return false;
		}
		if self.attached {
			let _ = self.tick(NowMs);
		}
		if self.machine.recover_after_wake() {
			log::info!("dock glass: display woke, trying glass again");
			self.attach(NowMs);
			return true;
		}
		false

	}

	pub fn release(&mut self) {
		if self.attached {
			fw_win::glass::detach(self.hwnd);
			self.attached = false;
		}
	}
}

impl Default for IslandGlass {
	fn default() -> Self {
		Self::new()
	}
}

impl Drop for IslandGlass {
	fn drop(&mut self) {
		self.release();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_island_uses_its_own_radius_and_cuts_its_own_corners() {

		let O = options(true, 1.5, [10.0, 10.0, 300.0, 72.0]);
		assert!(O.dark);
		assert_eq!(O.radius_px, Some(36.0));
		assert!(O.cut_corners);
		assert!(!options(false, 1.0, NO_SHAPE).dark);
		assert_eq!(O.shape, Some([10.0, 10.0, 300.0, 72.0]));
		assert_eq!(O.shadow, shadow_on().then_some(Shadow::SOFT), "no shadow unless the experiment is on (the region would clip it)");
		assert!(radius_px(0.0) > 0.0);
		assert!(radius_px(-3.0) > 0.0);

	}

	#[test]
	fn the_glass_starts_nowhere_and_remembers_where_it_is_told_to_be() {

		let mut G = IslandGlass::new();
		assert_eq!(G.engine_options().shape, Some([0.0; 4]));
		G.set_shape([12.0, 28.0, 330.0, 48.0]);
		assert_eq!(G.engine_options().shape, Some([12.0, 28.0, 330.0, 48.0]));
		G.set_shape([12.0, 28.0, 330.0, 48.0]);
		assert_eq!(G.shape(), [12.0, 28.0, 330.0, 48.0]);
		assert_eq!(G.hwnd(), 0);

	}

	#[test]
	fn the_tint_and_the_shape_do_not_undo_each_other() {

		let mut G = IslandGlass::new();
		G.set_shape([12.0, 28.0, 330.0, 48.0]);
		G.sent_dark = false;
		G.set_shape([8.0, 28.0, 340.0, 48.0]);
		let O = G.engine_options();
		assert!(!O.dark, "a new shape must not turn the tint back");
		assert_eq!(O.shape, Some([8.0, 28.0, 340.0, 48.0]));
		G.sent_dark = true;
		G.scale = 2.0;
		let O = G.engine_options();
		assert!(O.dark);
		assert_eq!(O.shape, Some([8.0, 28.0, 340.0, 48.0]));
		assert_eq!(O.radius_px, Some(radius_px(2.0)));
		let Before = G.engine_options();
		G.set_shape([0.0, 28.0, 360.0, 48.0]);
		let After = G.engine_options();
		assert!(Before.dark == After.dark && Before.radius_px == After.radius_px && Before.cut_corners == After.cut_corners && Before.shape != After.shape);

	}

	#[test]
	fn an_island_with_no_glass_has_the_systems_look_and_follows_its_theme() {

		let mut G = IslandGlass::new();
		G.start(0, true, 1.0, 0);
		assert_eq!(G.palette(0).mix, 0.0, "dark system: the dark look");
		assert!(G.tone_settled(0));
		assert!(!G.poll_tone(10), "nothing is measured without glass: no change, no redraw");
		assert!(!G.poll_tone(260));
		G.sync(false, 1.0, 1_000);
		assert!(!G.tone_settled(1_100));
		assert!(G.palette(1_150).mix > 0.4 && G.palette(1_150).mix < 0.6);
		assert_eq!(G.palette(1_300).mix, 1.0);
		assert!(G.tone_settled(1_300));
		G.start(0, false, 1.0, 0);
		assert_eq!(G.palette(0).mix, 1.0);

	}

	#[test]
	fn a_glass_put_away_draws_nothing_and_remembers_where_it_belongs() {

		let mut G = IslandGlass::new();
		G.set_shape([12.0, 28.0, 330.0, 48.0]);
		assert!(!G.hidden);
		G.set_hidden(true);
		assert_eq!(G.engine_options().shape, Some(NO_SHAPE), "nothing is drawn");
		G.set_shape([14.0, 28.0, 340.0, 48.0]);
		assert_eq!(G.shape(), [14.0, 28.0, 340.0, 48.0], "the layout is remembered");
		assert_eq!(G.engine_options().shape, Some(NO_SHAPE));
		assert!(!G.poll_tone(10_000), "no tone is measured meanwhile");
		G.set_hidden(true);
		G.set_hidden(false);
		assert_eq!(G.engine_options().shape, Some([14.0, 28.0, 340.0, 48.0]));
		G.set_hidden(true);
		G.sent_dark = false;
		let O = G.engine_options();
		assert!(!O.dark && O.shape == Some(NO_SHAPE));

	}

	#[test]
	fn the_clock_of_the_easing_only_goes_forward() {

		let A = now_ms();
		let B = now_ms();
		assert!(B >= A);

	}

	#[test]
	fn a_window_without_a_handle_is_a_fallback_not_a_crash() {

		let mut G = IslandGlass::new();
		G.start(0, true, 1.0, 0);
		assert!(G.fallback());
		assert!(!G.tick(10), "nothing changes");
		G.release();
		G.release();

	}

	#[test]
	fn backdrop_dark_locks_tone_across_poll_and_sync_then_eases_back_to_system() {

		let mut G = IslandGlass::new();
		G.start(0, true, 1.0, 0);
		assert!(G.dark());
		assert_eq!(G.palette(0).mix, 0.0);

		assert!(G.set_backdrop_dark(Some(false), 1_000));
		assert!(!G.dark());
		assert_eq!(G.palette(1_000).mix, 0.0);
		assert!(!G.tone_settled(1_150));
		assert!((G.palette(1_150).mix - 0.5).abs() < 1e-6);
		assert_eq!(G.palette(1_300).mix, 1.0);
		assert!(G.tone_settled(1_300));
		assert!(!G.set_backdrop_dark(Some(false), 1_400), "same override is a no-op");

		assert!(!G.poll_tone(1_500));
		assert!(!G.dark());
		assert_eq!(G.palette(1_500).mix, 1.0);

		assert!(G.set_backdrop_dark(Some(true), 2_000));
		assert!(G.dark());
		assert_eq!(G.palette(2_300).mix, 0.0);
		G.sync(false, 1.0, 2_500);
		assert!(G.dark(), "sync must not break an active backdrop_dark lock");
		assert_eq!(G.palette(2_500).mix, 0.0);
		assert!(G.tone_settled(2_500));
		assert!(!G.poll_tone(2_600));
		assert!(G.dark());

		assert!(G.set_backdrop_dark(None, 3_000));
		assert!(!G.dark());
		assert_eq!(G.palette(3_000).mix, 0.0);
		assert!(!G.tone_settled(3_150));
		assert!((G.palette(3_150).mix - 0.5).abs() < 1e-6);
		assert_eq!(G.palette(3_300).mix, 1.0);
		assert!(G.tone_settled(3_300));
		assert!(!G.set_backdrop_dark(None, 3_400));

		G.set_backdrop_dark(Some(false), 4_000);
		G.start(0, true, 1.0, 5_000);
		assert!(!G.dark());

	}

	#[test]
	fn recover_after_wake_skips_plain_unattached_zero_hwnd_and_healthy_islands() {

		let mut G = IslandGlass::new();
		G.start(0, true, 1.0, 0);
		assert!(!G.recover_after_wake(10_000));

		G.hwnd = 1;
		G.plain = true;
		G.machine.attach_failed(0);
		assert!(!G.recover_after_wake(10_000));
		assert!(matches!(G.machine.phase, Phase::Failed { .. }));

		G.plain = false;
		G.machine = Machine { phase: Phase::Running, retries: 0 };
		assert!(!G.recover_after_wake(10_000));
		assert_eq!(G.machine.phase, Phase::Running);

	}

	#[test]
	fn plain_island_is_settled_and_skips_engine_ticks_until_glass_is_re_enabled() {

		let mut G = IslandGlass::new();
		G.set_opacity_zero(false);
		G.set_plain(true);
		G.start(0, true, 1.0, 0);
		assert!(G.settled());
		assert!(!G.tick(10));

		G.set_plain(false);
		assert!(!G.settled());

		G.machine.attach_failed(0);
		assert!(!G.settled());
		G.set_plain(true);
		assert!(G.settled());
		assert!(!G.tick(10_000));
		assert_eq!(G.machine.retries, 0);
		assert!(matches!(G.machine.phase, Phase::Failed { .. }));

	}
}

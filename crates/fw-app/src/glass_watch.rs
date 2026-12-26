use std::time::Instant;

use gpui::{Context, Task, Window, WindowBackgroundAppearance};
use fw_ui::glass::{Phase as PopupPhase, poll_every};
use fw_win::glass::GlassState;

pub const RETRY_AFTER_MS: [u64; 3] = [5_000, 30_000, 120_000];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
	Starting,
	Running,
	Failed { at_ms: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
	Nothing,
	GiveUp(String),
	Retry,
}

#[derive(Clone, Debug)]
pub struct Machine {
	pub phase: Phase,
	pub retries: usize,
}

impl Default for Machine {
	fn default() -> Self {
		Machine { phase: Phase::Starting, retries: 0 }
	}
}

impl Machine {
	pub fn fallback(&self) -> bool {
		self.phase != Phase::Running
	}

	pub fn settled(&self) -> bool {
		matches!(self.phase, Phase::Running)
	}

	pub fn attach_failed(&mut self, NowMs: u64) {
		self.phase = Phase::Failed { at_ms: NowMs };
	}

	pub fn recover_after_wake(&mut self) -> bool {
		if matches!(self.phase, Phase::Failed { .. }) {
			self.retries = 0;
			self.phase = Phase::Starting;
			true
		} else {
			false
		}
	}

	pub fn observe(&mut self, Engine: &GlassState, NowMs: u64) -> Act {
		match self.phase {
			Phase::Failed { at_ms: AtMs } => match RETRY_AFTER_MS.get(self.retries) {
				Some(&Wait) if NowMs.saturating_sub(AtMs) >= Wait => {
					self.retries += 1;
					self.phase = Phase::Starting;
					Act::Retry
				}
				_ => Act::Nothing,
			},
			Phase::Starting | Phase::Running => match Engine {
				GlassState::Running => {
					self.phase = Phase::Running;
					Act::Nothing
				}
				GlassState::Starting => Act::Nothing,
				GlassState::Failed(Why) => {
					self.phase = Phase::Failed { at_ms: NowMs };
					Act::GiveUp(Why.clone())
				}
				GlassState::Off => {
					self.phase = Phase::Failed { at_ms: NowMs };
					Act::GiveUp("the engine no longer holds this window".into())
				}
			},
		}
	}
}

pub fn panel_fill(Dark: bool, Fallback: bool) -> gpui::Hsla {
	fw_ui::glass::panel_fill(Dark, Fallback, crate::settings::glass_available(), None)
}

pub fn dock_panel_fill(Dark: bool, Fallback: bool) -> gpui::Hsla {

	let Plain = crate::dock::look::plain();
	let Flat = Plain || crate::dock::look::popup_no_glass();
	if crate::dock::look::follows_app_theme() {
		if !Fallback {
			let ThemeDark = match crate::settings::theme_override() {
				crate::settings::ThemePref::Light => false,
				crate::settings::ThemePref::Dark | crate::settings::ThemePref::Black => true,
				crate::settings::ThemePref::System => Dark,
			};
			return fw_ui::glass::panel_fill(Dark, false, true, crate::themes::popup_card(ThemeDark));
		}
		let P = crate::dock::look::app_theme(Dark);
		let mut C = if !Flat && P.custom_card {
			P.card_bg
		} else {
			gpui::rgb(crate::dock::look::solid_bar_rgb(&P).0).into()
		};
		C.a = if Plain || !crate::settings::glass_available() { 1.0 } else { fw_ui::tokens::popup::DOCK_WASH };
		return C;
	}
	flat_panel_fill(Dark, Fallback, Flat)

}

fn flat_panel_fill(Dark: bool, Fallback: bool, Flat: bool) -> gpui::Hsla {

	let mut C = panel_fill(Dark, Fallback);
	if Fallback && Flat {
		C.a = 1.0;
	}
	C

}

pub struct PopupGlass {
	hwnd: isize,
	phase: PopupPhase,
	started: Instant,
}

impl PopupGlass {
	pub fn start(Hwnd: isize, Dark: bool) -> PopupGlass {
		Self::start_with(Hwnd, Dark, false)
	}

	pub fn start_panel(Hwnd: isize, Dark: bool) -> PopupGlass {
		Self::start_with(Hwnd, Dark, true)
	}

	pub fn start_panel_thin_rim(Hwnd: isize, Dark: bool, RimCap: f32) -> PopupGlass {

		fw_win::glass::set_rim_cap(Hwnd, Some(RimCap));
		Self::start_with(Hwnd, Dark, true)

	}

	pub fn start_panel_shaped(Hwnd: isize, Dark: bool, Shape: [f32; 4], RadiusPx: f32) -> PopupGlass {

		let Opts = fw_win::glass::GlassOptions { dark: Dark, radius_px: Some(RadiusPx), cut_corners: true, shape: Some(Shape), shadow: None, notch_ear: None };
		Self::start_with_options(Hwnd, Dark, true, Some(Opts))

	}

	pub fn start_dock_panel(Hwnd: isize, Dark: bool) -> PopupGlass {
		Self::flat_or(Hwnd, || Self::start_panel(Hwnd, Dark))
	}

	pub fn start_dock_panel_thin_rim(Hwnd: isize, Dark: bool, RimCap: f32) -> PopupGlass {
		Self::flat_or(Hwnd, || Self::start_panel_thin_rim(Hwnd, Dark, RimCap))
	}

	pub fn start_dock_panel_shaped(Hwnd: isize, Dark: bool, Shape: [f32; 4], RadiusPx: f32) -> PopupGlass {
		Self::flat_or(Hwnd, || Self::start_panel_shaped(Hwnd, Dark, Shape, RadiusPx))
	}

	fn flat_or(Hwnd: isize, Glassy: impl FnOnce() -> PopupGlass) -> PopupGlass {

		if crate::dock::look::plain() || crate::dock::look::popup_no_glass() {
			return Self::without_glass(Hwnd);
		}
		Glassy()

	}

	fn without_glass(Hwnd: isize) -> PopupGlass {

		if Hwnd != 0 && crate::dock::look::follows_app_theme() {
			fw_win::glass::detach(Hwnd);
			crate::glass::set_liquid_popup(Hwnd, false);
		}
		fw_win::glass::lift_leftover_exclusion(Hwnd);
		PopupGlass { hwnd: Hwnd, phase: PopupPhase::Failed, started: Instant::now() }

	}

	fn start_with(Hwnd: isize, Dark: bool, Round: bool) -> PopupGlass {
		Self::start_with_options(Hwnd, Dark, Round, None)
	}

	fn start_with_options(Hwnd: isize, Dark: bool, Round: bool, Shaped: Option<fw_win::glass::GlassOptions>) -> PopupGlass {

		let mut G = PopupGlass { hwnd: Hwnd, phase: PopupPhase::Failed, started: Instant::now() };
		if Hwnd == 0 || !crate::settings::glass_available() {
			return G;
		}
		crate::glass::set_liquid_popup(Hwnd, true);
		if Shaped.is_some() {
		} else if Round {
			fw_win::window::set_round_corners(Hwnd);
		} else {
			fw_win::window::set_small_corners(Hwnd);
		}
		let Attached = match Shaped {
			Some(Opts) => fw_win::glass::attach_with(Hwnd, Opts),
			None => fw_win::glass::attach(Hwnd, Dark),
		};
		if Attached {
			G.phase = PopupPhase::Starting;
		} else {
			let Why = match fw_win::glass::state(Hwnd) {
				GlassState::Failed(Why) => Why,
				_ => "the glass engine did not accept the window".into(),
			};
			log::warn!("popup glass: {Why}");
			crate::glass::note_failure(&Why);
			fw_win::glass::detach(Hwnd);
		}
		G

	}

	pub fn fallback(&self) -> bool {
		self.phase.fallback()
	}

	pub fn done(&self) -> bool {
		self.phase == PopupPhase::Failed
	}

	fn tick(&mut self) -> bool {

		if self.done() {
			return false;
		}
		let Report = match fw_win::glass::state(self.hwnd) {
			GlassState::Running => PopupPhase::Running,
			GlassState::Starting => PopupPhase::Starting,
			GlassState::Failed(Why) => {
				log::warn!("popup glass: {Why}");
				crate::glass::note_failure(&Why);
				PopupPhase::Failed
			}
			GlassState::Off => {
				log::warn!("popup glass: the engine no longer holds this window");
				PopupPhase::Failed
			}
		};
		if Report == PopupPhase::Failed {
			fw_win::glass::detach(self.hwnd);
		}
		self.phase.observe(Report, self.started.elapsed())

	}

	pub fn release(&mut self) {

		if !self.done() {
			fw_win::glass::detach(self.hwnd);
			self.phase = PopupPhase::Failed;
		}
		if self.hwnd != 0 {
			crate::glass::set_liquid_popup(self.hwnd, false);
			self.hwnd = 0;
		}

	}
}

impl Drop for PopupGlass {
	fn drop(&mut self) {
		self.release();
	}
}

#[derive(Default)]
pub struct WindowGlass {
	hwnd: isize,
	attached: bool,
	shown: bool,
	failed: bool,
	dark: bool,
	generation: u32,
	base: WindowBackgroundAppearance,
}

impl WindowGlass {
	pub fn notify_shown(&self) {
		if self.attached && self.hwnd != 0 {
			fw_win::glass::shown(self.hwnd);
		}
	}

	pub fn sync<T: 'static>(
		&mut self,
		Want: bool,
		Dark: bool,
		Base: WindowBackgroundAppearance,
		window: &mut Window,
		Cx: &mut Context<T>,
		Field: fn(&mut T) -> &mut WindowGlass,
	) {

		self.base = Base;
		if !Want {
			self.failed = false;
			if self.attached {
				self.stop(window);
			}
			return;
		}
		if self.failed {
			return;
		}
		if self.attached {
			if self.dark != Dark {
				self.dark = Dark;
				fw_win::glass::set_dark(self.hwnd, Dark);
			}
			return;
		}
		let Hwnd = crate::look::window::hwnd_of(window);
		self.generation = self.generation.wrapping_add(1);
		if Hwnd == 0 || !fw_win::glass::attach(Hwnd, Dark) {
			let Why = match fw_win::glass::state(Hwnd) {
				GlassState::Failed(Why) => Why,
				_ => "the window has no handle or the engine did not accept it".into(),
			};
			log::warn!("window glass: the window keeps its material: {Why}");
			if Hwnd != 0 {
				fw_win::glass::detach(Hwnd);
			}
			self.failed = true;
			return;
		}
		self.hwnd = Hwnd;
		self.attached = true;
		self.dark = Dark;
		fw_win::glass::set_freezable(Hwnd, true);
		let Generation = self.generation;
		Cx.spawn_in(window, async move |This, Cx| {
			loop {
				let Ok(Shown) = This.update_in(Cx, |t, _, _| Field(t).shown) else { break };
				Cx.background_executor().timer(poll_every(Shown)).await;
				let Ok(GoOn) = This.update_in(Cx, |t, window, Cx| Field(t).check(Generation, window, Cx)) else { break };
				if !GoOn {
					break;
				}
			}
		})
		.detach();

	}

	fn check<T: 'static>(&mut self, Generation: u32, window: &mut Window, Cx: &mut Context<T>) -> bool {

		if Generation != self.generation || !self.attached {
			return false;
		}
		match fw_win::glass::state(self.hwnd) {
			GlassState::Failed(Why) => {
				self.give_up(Why, window, Cx);
				false
			}
			GlassState::Off => {
				self.give_up("the engine no longer holds this window".into(), window, Cx);
				false
			}
			GlassState::Running => {
				if !self.shown {
					self.shown = true;
					crate::glass::forget_window(self.hwnd);
					crate::glass::set_shown(self.hwnd, true);
					window.set_background_appearance(WindowBackgroundAppearance::Transparent);
					Cx.notify();
				}
				true
			}
			GlassState::Starting => true,
		}

	}

	fn give_up<T: 'static>(&mut self, Why: String, window: &mut Window, Cx: &mut Context<T>) {

		log::warn!("window glass: giving up on this window, its own material is used: {Why}");
		crate::glass::note_failure(&Why);
		self.stop(window);
		self.failed = true;
		Cx.notify();

	}

	fn stop(&mut self, window: &mut Window) {

		self.generation = self.generation.wrapping_add(1);
		let WasShown = self.shown;
		self.release();
		if WasShown {
			window.set_background_appearance(WindowBackgroundAppearance::Opaque);
			window.set_background_appearance(self.base);
		}

	}

	fn release(&mut self) {

		if self.attached {
			fw_win::glass::detach(self.hwnd);
			crate::glass::set_shown(self.hwnd, false);
			crate::glass::forget_window(self.hwnd);
		}
		self.attached = false;
		self.shown = false;

	}
}

impl Drop for WindowGlass {
	fn drop(&mut self) {
		self.release();
	}
}

pub fn watch<T: 'static>(Cx: &mut Context<T>, Glass: fn(&mut T) -> Option<&mut PopupGlass>) -> Task<()> {
	fw_ui::glass::watch(Cx, move |View| {
		let G = Glass(View)?;
		let Changed = G.tick();
		Some((G.phase, Changed))
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn it_starts_with_the_fallback_fill_and_loses_it_when_the_glass_runs() {

		let mut M = Machine::default();
		assert!(M.fallback(), "while starting the surface paints its own fill");
		assert_eq!(M.observe(&GlassState::Starting, 10), Act::Nothing);
		assert!(M.fallback());
		assert_eq!(M.observe(&GlassState::Running, 60), Act::Nothing);
		assert!(!M.fallback());
		assert!(M.settled());

	}

	#[test]
	fn a_failure_brings_the_fill_back_and_says_why_once() {

		let mut M = Machine::default();
		M.observe(&GlassState::Running, 0);
		let Act = M.observe(&GlassState::Failed("lost the device".into()), 1_000);
		assert_eq!(Act, Act::GiveUp("lost the device".into()));
		assert!(M.fallback());
		assert_eq!(M.observe(&GlassState::Off, 1_500), Act::Nothing);
		assert_eq!(M.observe(&GlassState::Off, 2_000), Act::Nothing);

	}

	#[test]
	fn the_engine_letting_go_is_a_failure_too() {

		let mut M = Machine::default();
		M.observe(&GlassState::Running, 0);
		assert!(matches!(M.observe(&GlassState::Off, 10), Act::GiveUp(_)));
		assert!(M.fallback());

	}

	#[test]
	fn it_retries_after_the_waits_and_then_stops_trying() {

		let mut M = Machine::default();
		M.attach_failed(0);
		assert_eq!(M.observe(&GlassState::Off, 4_999), Act::Nothing);
		assert_eq!(M.observe(&GlassState::Off, 5_000), Act::Retry);
		assert!(M.fallback(), "still no glass until the engine says so");
		assert!(matches!(M.observe(&GlassState::Failed("x".into()), 5_100), Act::GiveUp(_)));
		assert_eq!(M.observe(&GlassState::Off, 5_100 + 29_999), Act::Nothing);
		assert_eq!(M.observe(&GlassState::Off, 5_100 + 30_000), Act::Retry);
		assert!(matches!(M.observe(&GlassState::Failed("y".into()), 40_000), Act::GiveUp(_)));
		assert_eq!(M.observe(&GlassState::Off, 40_000 + 120_000), Act::Retry);
		assert!(matches!(M.observe(&GlassState::Failed("z".into()), 170_000), Act::GiveUp(_)));
		assert_eq!(M.observe(&GlassState::Off, 10_000_000), Act::Nothing);
		assert!(M.fallback());
		assert_eq!(M.retries, 3);

	}

	#[test]
	fn a_retry_that_works_ends_the_fallback() {

		let mut M = Machine::default();
		M.attach_failed(0);
		assert_eq!(M.observe(&GlassState::Off, 6_000), Act::Retry);
		assert_eq!(M.observe(&GlassState::Starting, 6_050), Act::Nothing);
		assert_eq!(M.observe(&GlassState::Running, 6_100), Act::Nothing);
		assert!(!M.fallback());

	}

	#[test]
	fn wake_recovery_restarts_failed_or_exhausted_machine_without_touching_running() {

		let mut M = Machine::default();
		M.attach_failed(0);
		assert_eq!(M.observe(&GlassState::Off, 5_000), Act::Retry);
		assert!(matches!(M.observe(&GlassState::Failed("asleep".into()), 5_100), Act::GiveUp(_)));
		assert_eq!(M.observe(&GlassState::Off, 35_100), Act::Retry);
		assert!(matches!(M.observe(&GlassState::Failed("asleep".into()), 35_200), Act::GiveUp(_)));
		assert_eq!(M.observe(&GlassState::Off, 155_200), Act::Retry);
		assert!(matches!(M.observe(&GlassState::Failed("asleep".into()), 155_300), Act::GiveUp(_)));
		assert_eq!(M.retries, 3);
		assert_eq!(M.observe(&GlassState::Off, 10_000_000), Act::Nothing);

		assert!(M.recover_after_wake());
		assert_eq!(M.phase, Phase::Starting);
		assert_eq!(M.retries, 0);
		assert!(!M.recover_after_wake());
		assert_eq!(M.observe(&GlassState::Running, 10_000_100), Act::Nothing);
		assert!(!M.fallback());
		assert!(!M.recover_after_wake());

	}

	#[test]
	fn with_a_flat_dock_a_popup_without_glass_is_solid_and_one_over_glass_is_not_touched() {
		for Dark in [true, false] {
			assert_eq!(flat_panel_fill(Dark, true, true).a, 1.0);
			assert_eq!(flat_panel_fill(Dark, true, false), panel_fill(Dark, true));
			assert_eq!(flat_panel_fill(Dark, false, true), panel_fill(Dark, false));
		}
	}

	#[test]
	fn a_popup_window_without_a_handle_keeps_its_fill_and_does_not_crash() {

		let mut G = PopupGlass::start(0, true);
		assert!(G.fallback() && G.done());
		assert!(!G.tick(), "nothing changes");
		G.release();
		G.release();
		assert!(!crate::glass::liquid(0));

	}
}

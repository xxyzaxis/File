use super::mode::{self, ShellMode};

pub const MIN_LOOK_MS: u64 = 2_000;

pub trait ShellLook {
	fn shell_window(&self) -> Option<isize>;
	fn mode(&self) -> ShellMode;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
	Tick,
	Announced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
	Nothing,
	Changed { mode: ShellMode, mode_changed: bool },
}

#[derive(Debug)]
pub struct ModeWatch {
	mode: ShellMode,
	window: Option<isize>,
	last_look_ms: Option<u64>,
	owed: bool,
}

impl ModeWatch {
	pub fn new(Look: &dyn ShellLook) -> ModeWatch {
		ModeWatch { mode: Look.mode(), window: Look.shell_window(), last_look_ms: None, owed: false }
	}

	pub fn mode(&self) -> ShellMode {
		self.mode
	}

	pub fn check(&mut self, Look: &dyn ShellLook, NowMs: u64, Cause: Cause) -> Seen {

		let Window = Look.shell_window();
		if Cause == Cause::Tick && Window == self.window && !self.owed {
			return Seen::Nothing;
		}
		let Throttled = self.last_look_ms.is_some_and(|T| NowMs.saturating_sub(T) < MIN_LOOK_MS);
		if Throttled {
			self.owed |= Cause == Cause::Announced;
			return Seen::Nothing;
		}
		let Announced = Cause == Cause::Announced || self.owed;
		self.owed = false;
		let Mode = Look.mode();
		self.last_look_ms = Some(NowMs);
		let ChangedWindow = Window != self.window;
		self.window = Window;
		let ModeChanged = Mode != self.mode;
		self.mode = Mode;
		if ChangedWindow || ModeChanged || Announced {
			Seen::Changed { mode: Mode, mode_changed: ModeChanged }
		} else {
			Seen::Nothing
		}

	}
}

pub struct SystemLook;

impl ShellLook for SystemLook {
	fn shell_window(&self) -> Option<isize> {

		use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;
		let H = unsafe { GetShellWindow() };
		(!H.0.is_null()).then_some(H.0 as isize)

	}

	fn mode(&self) -> ShellMode {
		mode::detect()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::cell::Cell;

	struct Fake {
		window: Cell<Option<isize>>,
		mode: Cell<ShellMode>,
		full_looks: Cell<u32>,
		cheap: Cell<u32>,
	}

	impl Fake {
		fn explorer(Window: isize) -> Fake {
			Fake { window: Cell::new(Some(Window)), mode: Cell::new(ShellMode::Beside), full_looks: Cell::new(0), cheap: Cell::new(0) }
		}
		fn explorer_gone(&self) {

			self.window.set(None);
			self.mode.set(ShellMode::Shell);

		}
		fn explorer_back(&self, Window: isize) {

			self.window.set(Some(Window));
			self.mode.set(ShellMode::Beside);

		}
	}

	impl ShellLook for Fake {
		fn shell_window(&self) -> Option<isize> {

			self.cheap.set(self.cheap.get() + 1);
			self.window.get()

		}
		fn mode(&self) -> ShellMode {

			self.full_looks.set(self.full_looks.get() + 1);
			self.mode.get()

		}
	}

	#[test]
	fn nothing_changing_costs_one_cheap_read_per_tick_and_no_full_look() {

		let F = Fake::explorer(10);
		let mut W = ModeWatch::new(&F);
		let (Full0, Cheap0) = (F.full_looks.get(), F.cheap.get());
		for I in 0..100 {
			assert_eq!(W.check(&F, I * 2_000, Cause::Tick), Seen::Nothing);
		}
		assert_eq!(F.full_looks.get(), Full0, "no process is opened while nothing changes");
		assert_eq!(F.cheap.get() - Cheap0, 100);

	}

	#[test]
	fn explorer_going_away_and_coming_back_is_noticed_both_ways() {

		let F = Fake::explorer(10);
		let mut W = ModeWatch::new(&F);
		F.explorer_gone();
		assert_eq!(W.check(&F, 2_000, Cause::Tick), Seen::Changed { mode: ShellMode::Shell, mode_changed: true });
		assert_eq!(W.mode(), ShellMode::Shell);
		assert_eq!(W.check(&F, 4_000, Cause::Tick), Seen::Nothing);
		F.explorer_back(99);
		assert_eq!(W.check(&F, 4_000, Cause::Announced), Seen::Changed { mode: ShellMode::Beside, mode_changed: true });
		assert_eq!(W.mode(), ShellMode::Beside);
		assert_eq!(W.check(&F, 6_000, Cause::Tick), Seen::Nothing, "and the tick that follows finds the same window");

	}

	#[test]
	fn at_most_one_full_look_in_two_seconds_and_a_held_back_change_is_not_lost() {

		let F = Fake::explorer(10);
		let mut W = ModeWatch::new(&F);
		F.explorer_gone();
		assert!(matches!(W.check(&F, 10_000, Cause::Tick), Seen::Changed { .. }));
		let Looks = F.full_looks.get();
		F.explorer_back(11);
		assert_eq!(W.check(&F, 10_500, Cause::Tick), Seen::Nothing, "held back: the last look was 500 ms ago");
		assert_eq!(F.full_looks.get(), Looks, "no second look inside the two seconds");
		assert_eq!(W.check(&F, 12_000, Cause::Tick), Seen::Changed { mode: ShellMode::Beside, mode_changed: true }, "the next tick picks it up");

	}

	#[test]
	fn explorer_replaced_by_explorer_is_a_changed_window_but_not_a_changed_mode() {

		let F = Fake::explorer(10);
		let mut W = ModeWatch::new(&F);
		F.window.set(Some(20));
		assert_eq!(W.check(&F, 2_000, Cause::Tick), Seen::Changed { mode: ShellMode::Beside, mode_changed: false });

	}

	#[test]
	fn an_announcement_with_the_same_window_still_tells_the_parts() {

		let F = Fake::explorer(10);
		let mut W = ModeWatch::new(&F);
		assert_eq!(W.check(&F, 5_000, Cause::Announced), Seen::Changed { mode: ShellMode::Beside, mode_changed: false });

	}

	#[test]
	fn a_burst_of_announcements_costs_one_full_look_in_two_seconds_and_the_tick_answers_the_rest() {

		let F = Fake::explorer(10);
		let mut W = ModeWatch::new(&F);
		assert!(matches!(W.check(&F, 10_000, Cause::Announced), Seen::Changed { .. }), "the first one is looked at at once");
		let Looks = F.full_looks.get();
		for I in 1..200 {
			assert_eq!(W.check(&F, 10_000 + I * 5, Cause::Announced), Seen::Nothing, "held back inside the two seconds");
		}
		assert_eq!(F.full_looks.get(), Looks, "200 announcements, no further look");
		assert_eq!(W.check(&F, 11_000, Cause::Tick), Seen::Nothing, "still inside the two seconds");
		assert_eq!(W.check(&F, 12_000, Cause::Tick), Seen::Changed { mode: ShellMode::Beside, mode_changed: false });
		assert_eq!(F.full_looks.get(), Looks + 1);
		assert_eq!(W.check(&F, 14_000, Cause::Tick), Seen::Nothing, "and once is enough");

	}

	#[test]
	fn the_real_look_is_read_only_and_answers() {

		let L = SystemLook;
		let _ = L.shell_window();
		let _ = L.mode();

	}
}

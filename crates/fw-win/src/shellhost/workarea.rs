use super::appcmd::{Shell, shell_now};
use crate::dock::layout::{DockEdge, Rect};

pub trait ShellState {
	fn shell(&self) -> Shell;
}

pub struct SystemShell;

impl ShellState for SystemShell {
	fn shell(&self) -> Shell {
		shell_now()
	}
}

pub trait WorkAreaSetter {
	fn set(&mut self, Rc: Rect) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
	Nothing,
	Set(Rect),
	Restored(Rect),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
	ShellPresent(Shell),
	Refused,
	AsWanted,
}

#[derive(Default)]
pub struct WorkAreaKeeper {
	before: Option<Rect>,
	applied: Option<Rect>,
	last_held: Option<Held>,
}

pub fn target(Monitor: Rect, Thickness: i32) -> Rect {
	target_on(Monitor, Thickness, DockEdge::Bottom)
}

pub fn target_on(Monitor: Rect, Thickness: i32, Edge: DockEdge) -> Rect {

	let [Left, Top, Right, Bottom] = fw_shellguard::tbwork::monitor_less_band_on([Monitor.left, Monitor.top, Monitor.right, Monitor.bottom], Thickness, Edge);
	Rect { left: Left, top: Top, right: Right, bottom: Bottom }

}

impl WorkAreaKeeper {
	pub fn new() -> WorkAreaKeeper {
		WorkAreaKeeper::default()
	}

	pub fn held(&self) -> Option<Held> {
		self.last_held
	}

	pub fn active(&self) -> bool {
		self.applied.is_some()
	}

	pub fn apply(&mut self, state: &dyn ShellState, Setter: &mut dyn WorkAreaSetter, Thickness: Option<i32>, Monitor: Rect, Work: Rect) -> Done {
		self.apply_on(state, Setter, Thickness, Monitor, Work, DockEdge::Bottom)
	}

	pub fn apply_on(&mut self, state: &dyn ShellState, Setter: &mut dyn WorkAreaSetter, Thickness: Option<i32>, Monitor: Rect, Work: Rect, Edge: DockEdge) -> Done {

		let shell = state.shell();
		if shell != Shell::Nobody {
			self.before = None;
			self.applied = None;
			self.last_held = Some(Held::ShellPresent(shell));
			return Done::Nothing;
		}
		match Thickness {
			Some(T) => {
				let Want = target_on(Monitor, T, Edge);
				if Work == Want {
					if self.applied.is_none() {
						self.applied = Some(Want);
						if self.before.is_none() {
							self.before = Some(Monitor);
						}
					}
					self.last_held = Some(Held::AsWanted);
					return Done::Nothing;
				}
				if self.before.is_none() {
					self.before = Some(Work);
				}
				if Setter.set(Want) {
					self.applied = Some(Want);
					self.last_held = None;
					Done::Set(Want)
				} else {
					self.last_held = Some(Held::Refused);
					Done::Nothing
				}
			}
			None => {
				let Some(Back) = self.before.take() else { return Done::Nothing };
				self.applied = None;
				if Setter.set(Back) {
					self.last_held = None;
					Done::Restored(Back)
				} else {
					self.last_held = Some(Held::Refused);
					Done::Nothing
				}
			}
		}

	}
}

pub fn permitted(shell: Shell) -> bool {
	shell == Shell::Nobody
}

pub struct SystemSetter;

impl WorkAreaSetter for SystemSetter {
	fn set(&mut self, Rc: Rect) -> bool {

		if !permitted(shell_now()) {
			log::warn!("work area: refused, the shell window has an owner");
			return false;
		}
		use windows::Win32::Foundation::RECT;
		use windows::Win32::UI::WindowsAndMessaging::{SPI_SETWORKAREA, SPIF_SENDCHANGE, SystemParametersInfoW};
		let mut R = RECT { left: Rc.left, top: Rc.top, right: Rc.right, bottom: Rc.bottom };
		let IsOk = unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut R as *mut RECT as *mut _), SPIF_SENDCHANGE) }.is_ok();
		if !IsOk {
			log::warn!("work area: Windows did not take {Rc:?}");
		}
		IsOk

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::cell::Cell;

	const MON: Rect = Rect::new(0, 0, 2560, 1440);
	const FULL: Rect = MON;

	struct State(Cell<Shell>);
	impl ShellState for State {
		fn shell(&self) -> Shell {
			self.0.get()
		}
	}

	#[derive(Default)]
	struct Setter {
		calls: Vec<Rect>,
		refuse: bool,
	}
	impl WorkAreaSetter for Setter {
		fn set(&mut self, Rc: Rect) -> bool {

			self.calls.push(Rc);
			!self.refuse

		}
	}

	#[test]
	fn a_work_area_that_an_earlier_host_left_shrunk_is_adopted_as_ours() {

		let state = State(Cell::new(Shell::Nobody));
		let mut Set = Setter::default();
		let mut K = WorkAreaKeeper::new();
		let Want = target(MON, 78);
		assert_eq!(K.apply(&state, &mut Set, Some(78), MON, Want), Done::Nothing);
		assert!(Set.calls.is_empty());
		assert!(K.active(), "or the islands are placed above their own band");
		assert_eq!(K.apply(&state, &mut Set, None, MON, Want), Done::Restored(MON));
		assert_eq!(Set.calls, vec![MON]);
		assert!(!K.active());

	}

	#[test]
	fn the_target_is_the_monitor_less_the_band_at_the_bottom() {

		assert_eq!(target(MON, 78), Rect::new(0, 0, 2560, 1362));
		assert_eq!(target(MON, 0), Rect::new(0, 0, 2560, 1439), "a band is at least one pixel");
		assert_eq!(target(Rect::new(0, 0, 100, 50), 500), Rect::new(0, 0, 100, 1), "never an empty or inverted work area");

	}

	#[test]
	fn with_nobody_owning_the_shell_window_the_band_is_taken_and_given_back() {

		let (St, mut S, mut K) = (State(Cell::new(Shell::Nobody)), Setter::default(), WorkAreaKeeper::new());
		assert_eq!(K.apply(&St, &mut S, Some(78), MON, FULL), Done::Set(Rect::new(0, 0, 2560, 1362)));
		assert!(K.active());
		assert_eq!(K.apply(&St, &mut S, Some(78), MON, Rect::new(0, 0, 2560, 1362)), Done::Nothing);
		assert_eq!(K.held(), Some(Held::AsWanted));
		assert_eq!(S.calls.len(), 1);
		assert_eq!(K.apply(&St, &mut S, None, MON, Rect::new(0, 0, 2560, 1362)), Done::Restored(FULL));
		assert!(!K.active());
		assert_eq!(K.apply(&St, &mut S, None, MON, FULL), Done::Nothing, "only once");

	}

	#[test]
	fn it_cannot_be_reached_while_explorer_owns_the_shell_window() {
		for shell in [Shell::Explorer, Shell::Foreign] {
			let (St, mut S, mut K) = (State(Cell::new(shell)), Setter::default(), WorkAreaKeeper::new());
			for T in [Some(1), Some(78), Some(5000), None] {
				for Work in [FULL, Rect::new(0, 0, 2560, 1392), target(MON, 78)] {
					assert_eq!(K.apply(&St, &mut S, T, MON, Work), Done::Nothing);
				}
			}
			assert!(S.calls.is_empty(), "{shell:?}: the setter was called");
			assert_eq!(K.held(), Some(Held::ShellPresent(shell)));
		}
	}

	#[test]
	fn explorer_coming_back_stops_it_at_once_and_it_does_not_put_anything_back() {

		let (St, mut S, mut K) = (State(Cell::new(Shell::Nobody)), Setter::default(), WorkAreaKeeper::new());
		K.apply(&St, &mut S, Some(78), MON, FULL);
		St.0.set(Shell::Explorer);
		let Calls = S.calls.len();
		assert_eq!(K.apply(&St, &mut S, Some(78), MON, target(MON, 78)), Done::Nothing);
		assert_eq!(K.apply(&St, &mut S, None, MON, target(MON, 78)), Done::Nothing);
		assert_eq!(S.calls.len(), Calls, "Explorer sets the work area itself; we do not fight it");
		assert!(!K.active());

	}

	#[test]
	fn a_refusal_is_reported_and_leaves_nothing_to_put_back() {

		let (St, mut S, mut K) = (State(Cell::new(Shell::Nobody)), Setter { refuse: true, ..Default::default() }, WorkAreaKeeper::new());
		assert_eq!(K.apply(&St, &mut S, Some(78), MON, FULL), Done::Nothing);
		assert_eq!(K.held(), Some(Held::Refused));
		assert!(!K.active());

	}

	#[test]
	fn the_real_setter_only_goes_ahead_for_a_shell_window_with_no_owner() {

		assert!(permitted(Shell::Nobody));
		assert!(!permitted(Shell::Explorer));
		assert!(!permitted(Shell::Foreign));

	}
}

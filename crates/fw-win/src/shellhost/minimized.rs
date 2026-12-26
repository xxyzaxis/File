use super::appcmd::{Shell, shell_now};
use super::workarea::ShellState;

pub const ARW_HIDE: u32 = 0x0008;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Metrics {
	pub width: i32,
	pub horz_gap: i32,
	pub vert_gap: i32,
	pub arrange: u32,
}

impl Metrics {
	pub fn hidden(&self) -> bool {
		self.arrange & ARW_HIDE != 0
	}

	pub fn with_hide(&self) -> Metrics {
		Metrics { arrange: self.arrange | ARW_HIDE, ..*self }
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Write {
	Hide,
	Restore,
}

pub trait MetricsApi {
	fn get(&mut self) -> Option<Metrics>;
	fn set(&mut self, M: Metrics, Why: Write) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Done {
	Nothing,
	Hidden,
	Restored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
	ShellPresent(Shell),
	AlreadyHidden,
	Unreadable,
	Refused,
}

#[derive(Default)]
pub struct MinimizedKeeper {
	before: Option<Metrics>,
	applied: Option<Metrics>,
	last_held: Option<Held>,
}

pub fn permitted(shell: Shell, Why: Write) -> bool {
	match Why {
		Write::Hide => shell == Shell::Nobody,
		Write::Restore => matches!(shell, Shell::Nobody | Shell::Foreign),
	}
}

impl MinimizedKeeper {
	pub fn new() -> MinimizedKeeper {
		MinimizedKeeper::default()
	}

	pub fn held(&self) -> Option<Held> {
		self.last_held
	}

	pub fn active(&self) -> bool {
		self.applied.is_some()
	}

	pub fn apply(&mut self, state: &dyn ShellState, Api: &mut dyn MetricsApi, Hide: bool) -> Done {

		let shell = state.shell();
		if shell != Shell::Nobody {
			self.last_held = Some(Held::ShellPresent(shell));
			let Ours = self.applied.take();
			let Before = self.before.take();
			if shell == Shell::Foreign
				&& let (Some(Ours), Some(Before)) = (Ours, Before)
				&& Api.get() == Some(Ours)
				&& Api.set(Before, Write::Restore)
			{
				self.last_held = None;
				return Done::Restored;
			}
			return Done::Nothing;
		}
		if Hide {
			let Some(Cur) = Api.get() else {
				self.last_held = Some(Held::Unreadable);
				return Done::Nothing;
			};
			if self.applied == Some(Cur) {
				return Done::Nothing;
			}
			if Cur.hidden() {
				self.last_held = Some(Held::AlreadyHidden);
				return Done::Nothing;
			}
			if self.before.is_none() {
				self.before = Some(Cur);
			}
			let Want = Cur.with_hide();
			if Api.set(Want, Write::Hide) {
				self.applied = Some(Want);
				self.last_held = None;
				Done::Hidden
			} else {
				self.last_held = Some(Held::Refused);
				Done::Nothing
			}
		} else {
			let (Some(Ours), Some(Before)) = (self.applied.take(), self.before.take()) else { return Done::Nothing };
			if Api.get() != Some(Ours) {
				return Done::Nothing;
			}
			if Api.set(Before, Write::Restore) {
				self.last_held = None;
				Done::Restored
			} else {
				self.last_held = Some(Held::Refused);
				Done::Nothing
			}
		}

	}
}

pub const ENV_KEEP: &str = "FOLDWICK_KEEP_MINIMIZED";

pub fn left_alone(Value: Option<&str>) -> bool {
	Value.is_some_and(|V| V.trim() == "1")
}

pub const WRITE_FLAGS: u32 = 0;

pub struct SystemMetrics;

impl MetricsApi for SystemMetrics {
	fn get(&mut self) -> Option<Metrics> {

		use windows::Win32::UI::WindowsAndMessaging::{MINIMIZEDMETRICS, SPI_GETMINIMIZEDMETRICS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
		let mut M = MINIMIZEDMETRICS { cbSize: size_of::<MINIMIZEDMETRICS>() as u32, ..Default::default() };
		let IsOk = unsafe { SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, M.cbSize, Some(&mut M as *mut MINIMIZEDMETRICS as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(WRITE_FLAGS)) }.is_ok();
		IsOk.then_some(Metrics { width: M.iWidth, horz_gap: M.iHorzGap, vert_gap: M.iVertGap, arrange: M.iArrange.0 as u32 })

	}

	fn set(&mut self, V: Metrics, Why: Write) -> bool {

		if !permitted(shell_now(), Why) {
			log::warn!("minimized windows: refused, the shell window has an owner");
			return false;
		}
		use windows::Win32::UI::WindowsAndMessaging::{MINIMIZEDMETRICS, MINIMIZEDMETRICS_ARRANGE, SPI_SETMINIMIZEDMETRICS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
		let mut M = MINIMIZEDMETRICS { cbSize: size_of::<MINIMIZEDMETRICS>() as u32, iWidth: V.width, iHorzGap: V.horz_gap, iVertGap: V.vert_gap, iArrange: MINIMIZEDMETRICS_ARRANGE(V.arrange as i32) };
		let IsOk = unsafe { SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, M.cbSize, Some(&mut M as *mut MINIMIZEDMETRICS as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(WRITE_FLAGS)) }.is_ok();
		if !IsOk {
			log::warn!("minimized windows: Windows did not take the metrics");
		}
		IsOk

	}
}

pub fn is_shown_bar(Iconic: bool, Visible: bool, Left: i32, Top: i32) -> bool {
	Iconic && Visible && Left > -30000 && Top > -30000
}

pub fn park_shown_bars() -> usize {

	use windows::Win32::Foundation::{HWND, LPARAM, RECT};
	use windows::core::BOOL;
	use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowRect, IsHungAppWindow, IsIconic, IsWindowVisible, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos};
	if !permitted(shell_now(), Write::Hide) || !SystemMetrics.get().is_some_and(|M| M.hidden()) {
		return 0;
	}
	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		unsafe {
			let mut R = RECT::default();
			if GetWindowRect(H, &mut R).is_ok() && is_shown_bar(IsIconic(H).as_bool(), IsWindowVisible(H).as_bool(), R.left, R.top) && !IsHungAppWindow(H).as_bool() {
				(*(L.0 as *mut Vec<isize>)).push(H.0 as isize);
			}
		}
		BOOL(1)

	}
	let mut Bars: Vec<isize> = Vec::new();
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Bars as *mut Vec<isize> as isize));
	}
	let mut Moved = 0;
	for H in Bars {
		let H = HWND(H as *mut _);
		unsafe {
			if IsIconic(H).as_bool() && SetWindowPos(H, None, (-32000i32), (-32000i32), 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE).is_ok() {
				let mut R = RECT::default();
				if GetWindowRect(H, &mut R).is_ok() && !is_shown_bar(true, true, R.left, R.top) {
					Moved += 1;
				}
			}
		}
	}
	Moved

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::cell::Cell;

	#[test]
	fn only_a_minimized_window_whose_bar_is_on_the_desktop_is_a_shown_bar() {

		assert!(is_shown_bar(true, true, 0, 1400));
		assert!(is_shown_bar(true, true, 2560, -200), "on a monitor above or beside the primary one");
		assert!(!is_shown_bar(true, true, -32000, -32000), "already hidden");
		assert!(!is_shown_bar(false, true, 100, 100), "not minimized");
		assert!(!is_shown_bar(true, false, 100, 100), "not visible");

	}

	struct State(Cell<Shell>);
	impl ShellState for State {
		fn shell(&self) -> Shell {
			self.0.get()
		}
	}

	struct Fake {
		now: Option<Metrics>,
		writes: Vec<(Metrics, Write)>,
		refuse: bool,
	}
	impl Fake {
		fn with(M: Metrics) -> Fake {
			Fake { now: Some(M), writes: Vec::new(), refuse: false }
		}
	}
	impl MetricsApi for Fake {
		fn get(&mut self) -> Option<Metrics> {
			self.now
		}
		fn set(&mut self, M: Metrics, Why: Write) -> bool {

			self.writes.push((M, Why));
			if self.refuse {
				return false;
			}
			self.now = Some(M);
			true

		}
	}

	const DEFAULT: Metrics = Metrics { width: 160, horz_gap: 4, vert_gap: 4, arrange: 0 };

	#[test]
	fn with_no_shell_the_bars_are_hidden_and_what_was_there_is_remembered() {

		let St = State(Cell::new(Shell::Nobody));
		let mut Api = Fake::with(DEFAULT);
		let mut K = MinimizedKeeper::new();
		assert_eq!(K.apply(&St, &mut Api, true), Done::Hidden);
		assert!(Api.now.unwrap().hidden());
		assert_eq!(Api.now.unwrap(), DEFAULT.with_hide(), "only the hide bit is added, the sizes and gaps are the user's");
		assert!(K.active());
		assert_eq!(K.apply(&St, &mut Api, true), Done::Nothing);
		assert_eq!(Api.writes.len(), 1);

	}

	#[test]
	fn the_host_ending_puts_the_old_metrics_back_exactly() {

		let St = State(Cell::new(Shell::Nobody));
		let mut Api = Fake::with(Metrics { arrange: 3, ..DEFAULT });
		let mut K = MinimizedKeeper::new();
		K.apply(&St, &mut Api, true);
		assert_eq!(K.apply(&St, &mut Api, false), Done::Restored);
		assert_eq!(Api.now, Some(Metrics { arrange: 3, ..DEFAULT }));
		assert!(!K.active());
		assert_eq!(K.apply(&St, &mut Api, false), Done::Nothing);
		assert_eq!(Api.writes.len(), 2);

	}

	#[test]
	fn explorer_owning_the_shell_window_is_a_no_op_for_every_input() {
		for Hide in [true, false] {
			let St = State(Cell::new(Shell::Explorer));
			let mut Api = Fake::with(DEFAULT);
			let mut K = MinimizedKeeper::new();
			assert_eq!(K.apply(&St, &mut Api, Hide), Done::Nothing);
			assert!(Api.writes.is_empty(), "nothing is written beside Explorer (hide = {Hide})");
			assert_eq!(K.held(), Some(Held::ShellPresent(Shell::Explorer)));
		}
	}

	#[test]
	fn explorer_coming_back_is_not_overwritten_with_the_old_value() {

		let St = State(Cell::new(Shell::Nobody));
		let mut Api = Fake::with(DEFAULT);
		let mut K = MinimizedKeeper::new();
		K.apply(&St, &mut Api, true);
		St.0.set(Shell::Explorer);
		assert_eq!(K.apply(&St, &mut Api, false), Done::Nothing);
		assert_eq!(Api.now, Some(DEFAULT.with_hide()));
		assert_eq!(Api.writes.len(), 1, "no write after the first");
		assert!(!K.active(), "the keeper has let go of it");
		St.0.set(Shell::Nobody);
		Api.now = Some(DEFAULT);
		assert_eq!(K.apply(&St, &mut Api, true), Done::Hidden);

	}

	#[test]
	fn another_shell_gets_the_system_default_back_only_if_the_value_is_still_ours() {

		let St = State(Cell::new(Shell::Nobody));
		let mut Api = Fake::with(DEFAULT);
		let mut K = MinimizedKeeper::new();
		K.apply(&St, &mut Api, true);
		St.0.set(Shell::Foreign);
		assert_eq!(K.apply(&St, &mut Api, true), Done::Restored);
		assert_eq!(Api.now, Some(DEFAULT));
		let mut Api = Fake::with(DEFAULT);
		let mut K = MinimizedKeeper::new();
		St.0.set(Shell::Nobody);
		K.apply(&St, &mut Api, true);
		Api.now = Some(Metrics { width: 99, ..DEFAULT.with_hide() });
		St.0.set(Shell::Foreign);
		assert_eq!(K.apply(&St, &mut Api, true), Done::Nothing);
		assert_eq!(Api.now.unwrap().width, 99);

	}

	#[test]
	fn a_value_somebody_else_changed_is_not_undone_when_the_host_ends() {

		let St = State(Cell::new(Shell::Nobody));
		let mut Api = Fake::with(DEFAULT);
		let mut K = MinimizedKeeper::new();
		K.apply(&St, &mut Api, true);
		Api.now = Some(Metrics { horz_gap: 40, ..DEFAULT.with_hide() });
		assert_eq!(K.apply(&St, &mut Api, false), Done::Nothing);
		assert_eq!(Api.now.unwrap().horz_gap, 40);

	}

	#[test]
	fn metrics_that_already_hide_are_not_claimed() {

		let St = State(Cell::new(Shell::Nobody));
		let mut Api = Fake::with(DEFAULT.with_hide());
		let mut K = MinimizedKeeper::new();
		assert_eq!(K.apply(&St, &mut Api, true), Done::Nothing);
		assert_eq!(K.held(), Some(Held::AlreadyHidden));
		assert!(Api.writes.is_empty());
		assert!(!K.active());
		assert_eq!(K.apply(&St, &mut Api, false), Done::Nothing);
		assert!(Api.writes.is_empty());

	}

	#[test]
	fn unreadable_and_refused_are_said_and_change_nothing() {

		let St = State(Cell::new(Shell::Nobody));
		let mut Api = Fake { now: None, writes: Vec::new(), refuse: false };
		let mut K = MinimizedKeeper::new();
		assert_eq!(K.apply(&St, &mut Api, true), Done::Nothing);
		assert_eq!(K.held(), Some(Held::Unreadable));
		let mut Api = Fake::with(DEFAULT);
		Api.refuse = true;
		assert_eq!(K.apply(&St, &mut Api, true), Done::Nothing);
		assert_eq!(K.held(), Some(Held::Refused));
		assert!(!K.active());

	}

	#[test]
	fn the_real_writer_is_allowed_only_where_the_shell_state_permits() {

		assert!(permitted(Shell::Nobody, Write::Hide));
		assert!(!permitted(Shell::Explorer, Write::Hide));
		assert!(!permitted(Shell::Foreign, Write::Hide));
		assert!(permitted(Shell::Nobody, Write::Restore));
		assert!(permitted(Shell::Foreign, Write::Restore));
		assert!(!permitted(Shell::Explorer, Write::Restore), "Explorer sets the value itself");

	}

	#[test]
	fn the_calls_are_not_written_to_the_profile_and_not_broadcast() {

		use windows::Win32::UI::WindowsAndMessaging::{SPIF_SENDCHANGE, SPIF_UPDATEINIFILE};
		assert_eq!(WRITE_FLAGS, 0);
		assert_eq!(WRITE_FLAGS & (SPIF_UPDATEINIFILE.0 | SPIF_SENDCHANGE.0), 0);

	}

	#[test]
	fn the_opt_out_is_a_one_only() {

		assert!(!left_alone(None));
		assert!(!left_alone(Some("0")));
		assert!(!left_alone(Some("true")));
		assert!(left_alone(Some("1")));
		assert!(left_alone(Some(" 1 ")));

	}

	#[test]
	fn the_real_metrics_can_be_read() {

		let M = SystemMetrics.get();
		eprintln!("minimized metrics readable: {}", M.is_some());
		assert!(M.is_some());

	}
}

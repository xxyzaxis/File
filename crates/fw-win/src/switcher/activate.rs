pub trait ActivateOps {
	fn exists(&mut self, Hwnd: isize) -> bool;
	fn is_minimized(&mut self, Hwnd: isize) -> bool;
	fn is_cloaked(&mut self, Hwnd: isize) -> bool;
	fn restore(&mut self, Hwnd: isize) -> bool;
	fn switch_to(&mut self, Hwnd: isize);
	fn sleep_ms(&mut self, Ms: u64);
	fn set_foreground(&mut self, Hwnd: isize) -> bool;
	fn foreground_root(&mut self) -> isize;
	fn root_of(&mut self, Hwnd: isize) -> isize;
	fn raise_attached(&mut self, Hwnd: isize);
	fn flash(&mut self, Hwnd: isize);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
	Done,
	Gone,
	Flashed,
}

fn in_front(Ops: &mut dyn ActivateOps, Hwnd: isize) -> bool {

	let Want = Ops.root_of(Hwnd);
	let Front = Ops.foreground_root();
	if Front == 0 || (Front != Hwnd && Front != Want) {
		return false;
	}
	let mut Waited = 0;
	while Ops.is_cloaked(Hwnd) {
		if Waited >= 150u64 {
			return false;
		}
		Ops.sleep_ms(10u64);
		Waited += 10u64;
	}
	true

}

pub fn activate(Ops: &mut dyn ActivateOps, Hwnd: isize) -> Outcome {

	if !Ops.exists(Hwnd) {
		return Outcome::Gone;
	}
	if Ops.is_minimized(Hwnd) {
		if !Ops.restore(Hwnd) {
			Ops.switch_to(Hwnd);
		}
		let mut Waited = 0;
		while Ops.is_minimized(Hwnd) && Waited < 250u64 {
			Ops.sleep_ms(10u64);
			Waited += 10u64;
		}
	}
	Ops.set_foreground(Hwnd);
	if in_front(Ops, Hwnd) {
		return Outcome::Done;
	}
	Ops.raise_attached(Hwnd);
	if in_front(Ops, Hwnd) {
		return Outcome::Done;
	}
	Ops.flash(Hwnd);
	Outcome::Flashed

}

pub struct Win32Ops;

fn h(Hwnd: isize) -> windows::Win32::Foundation::HWND {
	windows::Win32::Foundation::HWND(Hwnd as *mut _)
}

fn raise(Target: windows::Win32::Foundation::HWND) {

	use windows::Win32::UI::WindowsAndMessaging::{HWND_TOP, SWP_ASYNCWINDOWPOS, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos};
	let _ = unsafe { SetWindowPos(Target, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS) };

}

impl ActivateOps for Win32Ops {
	fn exists(&mut self, Hwnd: isize) -> bool {
		crate::window::exists(Hwnd)
	}

	fn is_minimized(&mut self, Hwnd: isize) -> bool {
		crate::dock::launch::is_minimized_target(h(Hwnd))
	}

	fn restore(&mut self, Hwnd: isize) -> bool {
		crate::dock::launch::restore_target_async(h(Hwnd)).2
	}

	fn switch_to(&mut self, Hwnd: isize) {

		let Target = crate::dock::launch::restore_target(h(Hwnd));
		unsafe { windows::Win32::UI::WindowsAndMessaging::SwitchToThisWindow(Target, true) }

	}

	fn is_cloaked(&mut self, Hwnd: isize) -> bool {

		use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
		let mut V: u32 = 0;
		unsafe { DwmGetWindowAttribute(h(Hwnd), DWMWA_CLOAKED, &mut V as *mut u32 as *mut _, 4) }.is_ok() && V != 0

	}

	fn sleep_ms(&mut self, Ms: u64) {
		std::thread::sleep(std::time::Duration::from_millis(Ms));
	}

	fn set_foreground(&mut self, Hwnd: isize) -> bool {

		let Target = crate::dock::launch::focus_target(h(Hwnd));
		use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
		unsafe {
			let IsOk = SetForegroundWindow(Target).as_bool();
			if IsOk {
				raise(Target);
			}
			IsOk
		}

	}

	fn foreground_root(&mut self) -> isize {
		crate::dock::foreground_root()
	}

	fn root_of(&mut self, Hwnd: isize) -> isize {

		use windows::Win32::UI::WindowsAndMessaging::{GA_ROOTOWNER, GetAncestor};
		let R = unsafe { GetAncestor(h(Hwnd), GA_ROOTOWNER) };
		if R.0.is_null() { Hwnd } else { R.0 as isize }

	}

	fn raise_attached(&mut self, Hwnd: isize) {

		use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
		use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow};
		unsafe {
			let Front = GetForegroundWindow();
			let Theirs = GetWindowThreadProcessId(Front, None);
			let Mine = GetCurrentThreadId();
			let Attached = Theirs != 0 && Theirs != Mine && AttachThreadInput(Mine, Theirs, true).as_bool();
			let Target = crate::dock::launch::focus_target(h(Hwnd));
			raise(Target);
			let _ = SetForegroundWindow(Target);
			if Attached {
				let _ = AttachThreadInput(Mine, Theirs, false);
			}
		}

	}

	fn flash(&mut self, Hwnd: isize) {

		use windows::Win32::UI::WindowsAndMessaging::{FLASHW_ALL, FLASHW_TIMERNOFG, FLASHWINFO, FlashWindowEx};
		let Info = FLASHWINFO { cbSize: size_of::<FLASHWINFO>() as u32, hwnd: h(Hwnd), dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG, uCount: 3, dwTimeout: 0 };
		unsafe {
			let _ = FlashWindowEx(&Info);
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[derive(Default)]
	struct Fake {
		calls: Vec<String>,
		exists: bool,
		minimized_answers: usize,
		asked_min: usize,
		cloaked_answers: usize,
		asked_cloak: usize,
		plain_works: bool,
		attached_works: bool,
		restore_refused: bool,
		front: isize,
		root: isize,
	}

	impl ActivateOps for Fake {
		fn exists(&mut self, Hwnd: isize) -> bool {

			self.calls.push(format!("exists {Hwnd}"));
			self.exists

		}
		fn is_minimized(&mut self, _: isize) -> bool {

			self.asked_min += 1;
			let Yes = self.asked_min <= self.minimized_answers;
			self.calls.push(format!("minimized? {Yes}"));
			Yes

		}
		fn is_cloaked(&mut self, _: isize) -> bool {

			self.asked_cloak += 1;
			let Yes = self.asked_cloak <= self.cloaked_answers;
			self.calls.push(format!("cloaked? {Yes}"));
			Yes

		}
		fn restore(&mut self, Hwnd: isize) -> bool {

			self.calls.push(format!("restore {Hwnd}"));
			!self.restore_refused

		}
		fn switch_to(&mut self, Hwnd: isize) {

			self.calls.push(format!("switch_to {Hwnd}"));
			self.minimized_answers = 0;
			self.front = Hwnd;

		}
		fn sleep_ms(&mut self, Ms: u64) {
			self.calls.push(format!("sleep {Ms}"));
		}
		fn set_foreground(&mut self, Hwnd: isize) -> bool {

			self.calls.push(format!("set_foreground {Hwnd}"));
			if self.plain_works {
				self.front = Hwnd;
			}
			self.plain_works

		}
		fn foreground_root(&mut self) -> isize {

			self.calls.push("foreground".into());
			self.front

		}
		fn root_of(&mut self, Hwnd: isize) -> isize {

			self.calls.push(format!("root_of {Hwnd}"));
			if self.root != 0 { self.root } else { Hwnd }

		}
		fn raise_attached(&mut self, Hwnd: isize) {

			self.calls.push(format!("raise_attached {Hwnd}"));
			if self.attached_works {
				self.front = Hwnd;
			}

		}
		fn flash(&mut self, Hwnd: isize) {
			self.calls.push(format!("flash {Hwnd}"));
		}
	}

	fn calls(F: &Fake) -> Vec<&str> {
		F.calls.iter().map(String::as_str).collect()
	}

	#[test]
	fn a_minimised_window_whose_restore_is_refused_is_switched_to_as_alt_tab_does() {

		let mut F = Fake { exists: true, minimized_answers: usize::MAX, restore_refused: true, plain_works: true, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Done);
		let Restore = F.calls.iter().position(|C| C == "restore 7").expect("the restore is asked first");
		let Switch = F.calls.iter().position(|C| C == "switch_to 7").expect("then the Alt+Tab way");
		assert!(Restore < Switch);
		assert!(!F.calls.iter().any(|C| C.starts_with("sleep")), "it was restored at once: nothing was waited for");
		let mut G = Fake { exists: true, minimized_answers: 2, plain_works: true, ..Default::default() };
		assert_eq!(activate(&mut G, 7), Outcome::Done);
		assert!(!G.calls.iter().any(|C| C.starts_with("switch_to")));

	}

	#[test]
	fn an_ordinary_window_is_asked_to_the_front_once() {

		let mut F = Fake { exists: true, plain_works: true, front: 99, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Done);
		assert_eq!(calls(&F), vec!["exists 7", "minimized? false", "set_foreground 7", "root_of 7", "foreground", "cloaked? false"]);

	}

	#[test]
	fn a_window_that_is_gone_is_left_alone() {

		let mut F = Fake { exists: false, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Gone);
		assert_eq!(calls(&F), vec!["exists 7"]);

	}

	#[test]
	fn a_minimized_window_is_restored_first_then_waited_for_then_brought_forward() {

		let mut F = Fake { exists: true, minimized_answers: 2, plain_works: true, front: 99, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Done);
		assert_eq!(
			calls(&F),
			vec![
				"exists 7",
				"minimized? true",
				"restore 7",
				"minimized? true",
				"sleep 10",
				"minimized? false",
				"set_foreground 7",
				"root_of 7",
				"foreground",
				"cloaked? false"
			]
		);

	}

	#[test]
	fn a_restore_that_never_finishes_is_not_waited_for_for_ever() {

		let mut F = Fake { exists: true, minimized_answers: usize::MAX, plain_works: true, front: 99, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Done);
		let Sleeps = F.calls.iter().filter(|C| C.starts_with("sleep")).count();
		assert_eq!(Sleeps as u64, 250u64 / 10u64);
		assert!(F.calls.iter().any(|C| C == "set_foreground 7"));

	}

	#[test]
	fn a_refusal_is_tried_once_more_through_the_thread_input_route() {

		let mut F = Fake { exists: true, plain_works: false, attached_works: true, front: 99, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Done);
		assert_eq!(
			calls(&F),
			vec![
				"exists 7",
				"minimized? false",
				"set_foreground 7",
				"root_of 7",
				"foreground",
				"raise_attached 7",
				"root_of 7",
				"foreground",
				"cloaked? false"
			]
		);

	}

	#[test]
	fn a_window_that_is_in_front_but_stays_cloaked_is_not_done_it_is_flashed() {

		let mut F = Fake { exists: true, plain_works: true, cloaked_answers: usize::MAX, front: 99, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Flashed);
		assert_eq!(F.calls.last().map(String::as_str), Some("flash 7"));
		let Sleeps = F.calls.iter().filter(|C| C.starts_with("sleep")).count() as u64;
		assert_eq!(Sleeps, 2 * 150u64 / 10u64);

	}

	#[test]
	fn a_restored_suspended_app_that_uncloaks_a_moment_later_is_done() {

		let mut F = Fake { exists: true, minimized_answers: 1, plain_works: true, cloaked_answers: 3, front: 99, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Done);
		assert!(!F.calls.iter().any(|c| c.starts_with("flash") || c.starts_with("raise_attached")));

	}

	#[test]
	fn a_window_that_still_refuses_is_flashed_and_nothing_is_forced() {

		let mut F = Fake { exists: true, plain_works: false, attached_works: false, front: 99, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Flashed);
		assert_eq!(F.calls.last().map(String::as_str), Some("flash 7"));

	}

	#[test]
	fn the_root_owner_in_front_counts_as_the_window_in_front() {

		let mut F = Fake { exists: true, plain_works: false, attached_works: false, front: 50, root: 50, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Done);
		assert!(!F.calls.iter().any(|c| c.starts_with("raise_attached")));

	}

	#[test]
	fn nothing_in_front_is_not_success() {

		let mut F = Fake { exists: true, plain_works: false, attached_works: false, front: 0, ..Default::default() };
		assert_eq!(activate(&mut F, 7), Outcome::Flashed);

	}

	#[test]
	fn raising_a_window_does_not_wait_for_a_program_that_hangs() {

		use std::time::{Duration, Instant};
		use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
		let (Made, Window) = std::sync::mpsc::channel();
		let (Wake, Woken) = std::sync::mpsc::channel::<()>();
		let Program = std::thread::spawn(move || unsafe {
			let W = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, windows::core::w!("STATIC"), windows::core::w!("foldwick test"), WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap();
			Made.send(W.0 as isize).unwrap();
			let _ = Woken.recv_timeout(Duration::from_secs(10));
			let _ = DestroyWindow(W);
		});
		let W = Window.recv().unwrap();
		let Started = Instant::now();
		raise(h(W));
		assert!(Started.elapsed() < Duration::from_secs(5), "it waited for the program: {:?}", Started.elapsed());
		Wake.send(()).unwrap();
		Program.join().unwrap();

	}

	#[test]
	fn the_real_calls_do_nothing_to_a_window_that_does_not_exist() {
		assert_eq!(activate(&mut Win32Ops, 0), Outcome::Gone);
	}
}

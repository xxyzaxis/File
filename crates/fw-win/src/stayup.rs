use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNOACTIVATE, ShowWindowAsync};

pub const MOST: u32 = 12;
pub const WINDOW_MS: u64 = 10_000;

pub fn was_minimized(Msg: u32, Wp: usize) -> bool {
	Msg == 0x0005u32 && Wp == 1usize
}

pub fn is_minimize_command(Msg: u32, Wp: usize) -> bool {
	Msg == 0x0112u32 && (Wp & 0xFFF0) == 0xF020usize
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Budget {
	since: u64,
	count: u32,
}

impl Budget {
	pub fn allow(&mut self, Now: u64) -> bool {

		if Now.saturating_sub(self.since) >= WINDOW_MS {
			*self = Budget { since: Now, count: 0 };
		}
		if self.count >= MOST {
			return false;
		}
		self.count += 1;
		true

	}
}

static BUDGETS: Mutex<Option<(Instant, HashMap<isize, Budget>)>> = Mutex::new(None);

pub fn bring_back(Hwnd: isize) -> bool {

	let Allowed = {
		let mut G = BUDGETS.lock().unwrap_or_else(|P| P.into_inner());
		let (T0, Map) = G.get_or_insert_with(|| (Instant::now(), HashMap::new()));
		let Now = T0.elapsed().as_millis() as u64;
		Map.entry(Hwnd).or_default().allow(Now)
	};
	if !Allowed {
		log::warn!("window {Hwnd:#x} was minimized again and again; left minimized");
		return false;
	}
	log::info!("window {Hwnd:#x} was minimized by another program; showing it again");
	let _ = unsafe { ShowWindowAsync(HWND(Hwnd as *mut _), SW_SHOWNOACTIVATE) };
	true

}

pub fn forget(Hwnd: isize) {
	if let Some((_, Map)) = BUDGETS.lock().unwrap_or_else(|P| P.into_inner()).as_mut() {
		Map.remove(&Hwnd);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_a_minimize_is_a_minimize() {

		assert!(was_minimized(0x0005u32, 1));
		assert!(!was_minimized(0x0005u32, 0) && !was_minimized(0x0005u32, 2), "restored and maximized are not");
		assert!(!was_minimized(0x0112u32, 1));
		assert!(is_minimize_command(0x0112u32, 0xF020) && is_minimize_command(0x0112u32, 0xF022), "the low bits are the system's");
		assert!(!is_minimize_command(0x0112u32, 0xF030) && !is_minimize_command(0x0112u32, 0xF060) && !is_minimize_command(0x0005u32, 0xF020));

	}

	#[test]
	fn a_window_comes_back_a_bounded_number_of_times_in_a_stretch_and_again_in_the_next() {

		let mut B = Budget::default();
		for I in 0..MOST {
			assert!(B.allow(100 + I as u64 * 10), "return {I}");
		}
		assert!(!B.allow(500), "a program that keeps minimizing it wins");
		assert!(!B.allow(WINDOW_MS - 1), "still the same stretch (a new budget's stretch begins at 0)");
		assert!(B.allow(WINDOW_MS), "a new stretch");

	}
}

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_RWIN};
use windows::Win32::UI::WindowsAndMessaging::{
	CallNextHookEx, DispatchMessageW, GetMessageW, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
	UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Verdict {
	pub swallow: bool,
	pub press: bool,
}

const PASS: Verdict = Verdict { swallow: false, press: false };

#[derive(Clone, Copy, Debug)]
pub struct EscState {
	seen_up: bool,
	down_taken: bool,
}

impl EscState {
	pub fn new(DownNow: bool) -> EscState {
		EscState { seen_up: !DownNow, down_taken: false }
	}

	pub fn on_key(&mut self, Down: bool, Plain: bool) -> Verdict {

		if !Plain {
			return PASS;
		}
		if Down {
			if !self.seen_up {
				return PASS;
			}
			let First = !self.down_taken;
			self.down_taken = true;
			Verdict { swallow: true, press: First }
		} else {
			self.seen_up = true;
			let Ours = std::mem::take(&mut self.down_taken);
			Verdict { swallow: Ours, press: false }
		}

	}
}

static STATE: Mutex<Option<EscState>> = Mutex::new(None);
static PRESSED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn active() -> bool {
	ACTIVE.load(Ordering::Acquire)
}

pub fn take_pressed() -> bool {
	PRESSED.swap(false, Ordering::AcqRel)
}

fn handle(State: &mut EscState, Msg: u32, Vk: u32, Flags: u32, PlainMods: bool) -> Verdict {

	if Vk != u32::from(VK_ESCAPE.0) {
		return PASS;
	}
	let Down = match Msg {
		WM_KEYDOWN | WM_SYSKEYDOWN => true,
		WM_KEYUP | WM_SYSKEYUP => false,
		_ => return PASS,
	};
	let Plain = PlainMods && Flags & LLKHF_ALTDOWN.0 == 0;
	State.on_key(Down, Plain)

}

fn mod_down(Vk: u16) -> bool {

	let State = unsafe { GetAsyncKeyState(i32::from(Vk)) };
	State < 0

}

unsafe fn taken(Code: i32, Wp: WPARAM, Lp: LPARAM, PlainMods: impl FnOnce() -> bool) -> bool {

	if Code < 0 || Lp.0 == 0 {
		return false;
	}
	let Kb = unsafe { &*(Lp.0 as *const KBDLLHOOKSTRUCT) };
	if Kb.vkCode != u32::from(VK_ESCAPE.0) {
		return false;
	}
	let PlainMods = PlainMods();
	let Verdict = {
		let mut G = STATE.lock().unwrap_or_else(|P| P.into_inner());
		G.as_mut().map(|S| handle(S, Wp.0 as u32, Kb.vkCode, Kb.flags.0, PlainMods))
	};
	match Verdict {
		Some(V) => {
			if V.press {
				PRESSED.store(true, Ordering::Release);
			}
			V.swallow
		}
		None => false,
	}

}

unsafe extern "system" fn hook_proc(Code: i32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	if unsafe { taken(Code, Wp, Lp, || !(mod_down(VK_CONTROL.0) || mod_down(VK_LWIN.0) || mod_down(VK_RWIN.0))) } {
		return LRESULT(1);
	}
	unsafe { CallNextHookEx(None, Code, Wp, Lp) }

}

pub struct EscapeGrab {
	thread_id: u32,
	thread: Option<JoinHandle<()>>,
}

impl EscapeGrab {
	pub fn start() -> Option<EscapeGrab> {

		if ACTIVE.swap(true, Ordering::AcqRel) {
			return None;
		}
		*STATE.lock().unwrap_or_else(|P| P.into_inner()) = Some(EscState::new(mod_down(VK_ESCAPE.0)));
		PRESSED.store(false, Ordering::Release);
		let (Tx, Rx) = std::sync::mpsc::channel::<Option<u32>>();
		let Spawned = std::thread::Builder::new().name("fw-snip-esc".into()).spawn(move || {
			crate::switcher::hook::hook_thread_priority();
			let Hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), None, 0) };
			let Ok(Hook) = Hook else {
				let _ = Tx.send(None);
				return;
			};
			let mut Probe = MSG::default();
			unsafe {
				let _ = PeekMessageW(&mut Probe, None, 0, 0, PM_NOREMOVE);
			}
			let _ = Tx.send(Some(unsafe { GetCurrentThreadId() }));
			let mut Msg = MSG::default();
			while unsafe { GetMessageW(&mut Msg, None, 0, 0) }.0 > 0 {
				unsafe {
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
			}
			unsafe {
				let _ = UnhookWindowsHookEx(Hook);
			}
		});
		let Reset = || {
			*STATE.lock().unwrap_or_else(|P| P.into_inner()) = None;
			ACTIVE.store(false, Ordering::Release);
		};
		let Ok(Thread) = Spawned else {
			Reset();
			return None;
		};
		match Rx.recv_timeout(std::time::Duration::from_secs(2)) {
			Ok(Some(ThreadId)) => Some(EscapeGrab { thread_id: ThreadId, thread: Some(Thread) }),
			_ => {
				Reset();
				None
			}
		}

	}
}

impl Drop for EscapeGrab {
	fn drop(&mut self) {

		*STATE.lock().unwrap_or_else(|P| P.into_inner()) = None;
		unsafe {
			let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
		}
		if let Some(T) = self.thread.take() {
			let _ = T.join();
		}
		PRESSED.store(false, Ordering::Release);
		ACTIVE.store(false, Ordering::Release);

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_fresh_escape_is_reported_once_and_taken_with_its_repeats_and_its_release() {

		let mut S = EscState::new(false);
		assert_eq!(S.on_key(true, true), Verdict { swallow: true, press: true }, "taken: the program underneath must not see it");
		assert_eq!(S.on_key(true, true), Verdict { swallow: true, press: false }, "a repeat is taken and is not another press");
		assert_eq!(S.on_key(false, true), Verdict { swallow: true, press: false }, "its release is taken too, or the program sees an Escape up with no down");
		assert_eq!(S.on_key(true, true), Verdict { swallow: true, press: true }, "and the next press counts again");

	}

	#[test]
	fn an_escape_already_down_when_the_grab_begins_is_not_the_snips_and_goes_through() {

		let mut S = EscState::new(true);
		assert_eq!(S.on_key(true, true), PASS, "the repeats of the older press go to the program that has it down");
		assert_eq!(S.on_key(false, true), PASS, "its release goes through, or that program would never see it up");
		assert_eq!(S.on_key(true, true), Verdict { swallow: true, press: true }, "a press after that is ours");

	}

	#[test]
	fn escape_with_ctrl_alt_or_a_windows_key_is_the_systems() {

		let mut S = EscState::new(false);
		assert_eq!(S.on_key(true, false), PASS);
		assert_eq!(S.on_key(false, false), PASS);
		assert_eq!(S.on_key(true, true), Verdict { swallow: true, press: true });

	}

	#[test]
	fn a_release_whose_press_was_not_taken_is_not_taken() {

		let mut S = EscState::new(false);
		assert_eq!(S.on_key(true, false), PASS);
		assert_eq!(S.on_key(false, true), PASS);

	}

	#[test]
	fn the_hook_decides_only_for_the_escape_key_and_only_for_key_messages() {

		let Esc = u32::from(VK_ESCAPE.0);
		let mut S = EscState::new(false);
		for Vk in [0x41u32, 0x0D, 0x2E, 0x1B + 1] {
			assert_eq!(handle(&mut S, WM_KEYDOWN, Vk, 0, true), PASS, "vk {Vk:#x}");
			assert_eq!(handle(&mut S, WM_KEYUP, Vk, 0, true), PASS);
		}
		assert_eq!(handle(&mut S, 0x0200, Esc, 0, true), PASS);
		assert!(handle(&mut S, WM_KEYDOWN, Esc, 0, true).swallow);
		assert!(handle(&mut S, WM_KEYUP, Esc, 0, true).swallow);
		assert_eq!(handle(&mut S, WM_SYSKEYDOWN, Esc, LLKHF_ALTDOWN.0, true), PASS);
		assert_eq!(handle(&mut S, WM_KEYDOWN, Esc, 0, false), PASS);

	}

	#[test]
	fn the_hook_decision_takes_through_the_shared_state_and_lets_everything_pass_without_a_grab() {

		static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
		let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|P| P.into_inner());
		let Kb = KBDLLHOOKSTRUCT { vkCode: u32::from(VK_ESCAPE.0), ..Default::default() };
		let Lp = LPARAM(&Kb as *const KBDLLHOOKSTRUCT as isize);
		let Down = WPARAM(WM_KEYDOWN as usize);
		let Up = WPARAM(WM_KEYUP as usize);
		*STATE.lock().unwrap() = None;
		assert!(!unsafe { taken(0, Down, Lp, || true) });
		*STATE.lock().unwrap() = Some(EscState::new(false));
		PRESSED.store(false, Ordering::SeqCst);
		assert!(unsafe { taken(0, Down, Lp, || true) }, "swallowed");
		assert!(take_pressed());
		assert!(!take_pressed(), "reported once");
		assert!(unsafe { taken(0, Up, Lp, || true) });
		assert!(!unsafe { taken(-1, Down, Lp, || true) });
		assert!(!unsafe { taken(0, Down, LPARAM(0), || true) });
		let Other = KBDLLHOOKSTRUCT { vkCode: 0x41, ..Default::default() };
		assert!(!unsafe { taken(0, Down, LPARAM(&Other as *const KBDLLHOOKSTRUCT as isize), || true) });
		assert!(!unsafe { taken(0, Down, Lp, || false) });
		*STATE.lock().unwrap() = None;

	}
}

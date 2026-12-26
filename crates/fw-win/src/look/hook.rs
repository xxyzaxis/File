use std::cell::RefCell;
use std::sync::RwLock;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_RWIN, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
	CallNextHookEx, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, MSG,
	PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WINEVENT_OUTOFCONTEXT,
	WINEVENT_SKIPOWNPROCESS, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use super::keys::{KeyGate, LookAction, LookKey};
use super::target::{TargetKind, foreground_target, is_typing};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LookEvent {
	pub action: LookAction,
	pub target: TargetKind,
	pub hwnd: isize,
}

static OWN_WINDOWS: RwLock<Vec<isize>> = RwLock::new(Vec::new());

pub fn set_own_windows(Hwnds: Vec<isize>) {
	*OWN_WINDOWS.write().unwrap_or_else(|E| E.into_inner()) = Hwnds;
}

fn is_own(H: isize) -> bool {
	H != 0 && OWN_WINDOWS.read().unwrap_or_else(|E| E.into_inner()).contains(&H)
}

static POINTER_USED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn pointer_in_preview() {
	POINTER_USED.store(true, std::sync::atomic::Ordering::Relaxed);
}

struct HookState {
	gate: KeyGate,
	tx: Sender<LookEvent>,
	trace: Option<(u64, Duration)>,
}

thread_local! {
	static STATE: RefCell<Option<HookState>> = const { RefCell::new(None) };
}

fn modifiers_down(Info: &KBDLLHOOKSTRUCT) -> bool {

	let Down = |Vk: u16| unsafe { GetAsyncKeyState(Vk as i32) } < 0;
	(Info.flags.0 & LLKHF_ALTDOWN.0) != 0 || Down(VK_SHIFT.0) || Down(VK_CONTROL.0) || Down(VK_LWIN.0) || Down(VK_RWIN.0)

}

fn handle_key(St: &mut HookState, Msg: u32, Info: &KBDLLHOOKSTRUCT) {

	let Down = matches!(Msg, WM_KEYDOWN | WM_SYSKEYDOWN);
	if !Down && !matches!(Msg, WM_KEYUP | WM_SYSKEYUP) {
		return;
	}
	let Vk = Info.vkCode;
	let (Target, Hwnd, IsOk) = if LookKey::from_vk(Vk).is_some() {
		let (Kind, H) = foreground_target();
		let IsOk = (Kind != TargetKind::None || is_own(H)) && !is_typing(H);
		(Kind, H, IsOk)
	} else {
		(TargetKind::None, 0, false)
	};
	let Mods = LookKey::from_vk(Vk).is_some() && modifiers_down(Info);
	if Vk == super::keys::VK_SPACE {
		if Down && !St.gate.space_held() {
			POINTER_USED.store(false, std::sync::atomic::Ordering::Relaxed);
		} else if !Down && POINTER_USED.swap(false, std::sync::atomic::Ordering::Relaxed) {
			St.gate.pointer_used();
		}
	}
	if let Some(Action) = St.gate.on_key(Vk, Down, Mods, Info.time as u64, IsOk) {
		let _ = St.tx.send(LookEvent { action: Action, target: Target, hwnd: Hwnd });
	}

}

unsafe extern "system" fn keyboard_proc(Code: i32, Wparam: WPARAM, Lparam: LPARAM) -> LRESULT {

	if Code >= 0 {
		let Start = Instant::now();
		let Info = unsafe { &*(Lparam.0 as *const KBDLLHOOKSTRUCT) };
		STATE.with(|S| {
			if let Some(St) = S.borrow_mut().as_mut() {
				handle_key(St, Wparam.0 as u32, Info);
				if let Some((N, Max)) = St.trace.as_mut() {
					*N += 1;
					*Max = (*Max).max(Start.elapsed());
				}
			}
		});
	}
	unsafe { CallNextHookEx(None, Code, Wparam, Lparam) }

}

unsafe extern "system" fn foreground_proc(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
	STATE.with(|S| {
		if let Some(St) = S.borrow_mut().as_mut() {
			St.gate.foreground_changed();
		}
	});
}

pub struct HookHandle {
	thread_id: u32,
	hook: Option<JoinHandle<()>>,
	dispatch: Option<JoinHandle<()>>,
}

impl HookHandle {
	pub fn stop(mut self) {
		self.shutdown();
	}

	fn shutdown(&mut self) {

		if let Some(H) = self.hook.take() {
			unsafe {
				let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
			}
			let _ = H.join();
		}
		self.dispatch.take();

	}
}

impl Drop for HookHandle {
	fn drop(&mut self) {
		self.shutdown();
	}
}

pub fn start(OnEvent: impl Fn(LookEvent) + Send + 'static) -> HookHandle {

	let (Tx, Rx) = channel::<LookEvent>();
	let Dispatch = std::thread::Builder::new()
		.name("look-dispatch".into())
		.spawn(move || {
			for Ev in Rx {
				OnEvent(Ev);
			}
		})
		.expect("look dispatch thread");
	let (ReadyTx, ReadyRx) = channel::<u32>();
	let Hook = std::thread::Builder::new()
		.name("look-hook".into())
		.spawn(move || {
			let Trace = std::env::var_os("FOLDWICK_LOOK_TRACE").is_some().then_some((0u64, Duration::ZERO));
			STATE.with(|S| *S.borrow_mut() = Some(HookState { gate: KeyGate::new(), tx: Tx, trace: Trace }));
			let Kb: Option<HHOOK> = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), None, 0) }.ok();
			let Fg = unsafe {
				SetWinEventHook(
					EVENT_SYSTEM_FOREGROUND,
					EVENT_SYSTEM_FOREGROUND,
					None,
					Some(foreground_proc),
					0,
					0,
					WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
				)
			};
			let mut Probe = MSG::default();
			unsafe {
				let _ = windows::Win32::UI::WindowsAndMessaging::PeekMessageW(&mut Probe, None, 0, 0, windows::Win32::UI::WindowsAndMessaging::PM_NOREMOVE);
			}
			let _ = ReadyTx.send(unsafe { GetCurrentThreadId() });
			let mut Msg = MSG::default();
			while unsafe { GetMessageW(&mut Msg, None, 0, 0) }.0 > 0 {
				unsafe {
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
			}
			unsafe {
				if let Some(K) = Kb {
					let _ = UnhookWindowsHookEx(K);
				}
				if !Fg.is_invalid() {
					let _ = UnhookWinEvent(Fg);
				}
			}
			let St = STATE.with(|S| S.borrow_mut().take());
			if let Some((N, Max)) = St.and_then(|S| S.trace) {
				eprintln!("look-hook: {N} olay, en uzun {:?}", Max);
			}
		})
		.expect("look hook thread");
	let ThreadId = ReadyRx.recv().unwrap_or(0);
	HookHandle { thread_id: ThreadId, hook: Some(Hook), dispatch: Some(Dispatch) }

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn start_and_stop_quickly() {

		let T = std::time::Instant::now();
		let H = start(|_| {});
		H.stop();
		assert!(T.elapsed() < std::time::Duration::from_millis(500));

	}

	#[test]
	fn hook_work_under_one_ms() {

		let _quiet = crate::TEST_QUIET.lock().unwrap_or_else(|P| P.into_inner());
		let (Tx, _rx) = channel();
		let mut St = HookState { gate: KeyGate::new(), tx: Tx, trace: None };
		let mut Times = Vec::with_capacity(1000);
		for I in 0..1000u32 {
			let Info = KBDLLHOOKSTRUCT { vkCode: super::super::keys::VK_SPACE, time: I * 10, ..Default::default() };
			let T = Instant::now();
			handle_key(&mut St, if I % 2 == 0 { WM_KEYDOWN } else { WM_KEYUP }, &Info);
			Times.push(T.elapsed());
		}
		Times.sort();
		let P99 = Times[989];
		assert!(P99 < Duration::from_millis(1), "p99 {P99:?}, worst {:?}", Times[999]);

	}
}

use std::sync::Arc;

use super::chord::{Chord, Key, KeyInput, Reaction};

pub type OnKey = Box<dyn FnMut(KeyInput) -> bool + Send>;

pub type OnRaw = Box<dyn FnMut(&RawKey) -> bool + Send>;

pub trait KeyFeed {
	fn start(&mut self, mut OnKey: OnKey) -> anyhow::Result<()> {
		self.start_raw(Box::new(move |K| OnKey(translate(K.vk, K.scan, K.flags, K.down, K.mods))))
	}
	fn start_raw(&mut self, OnRaw: OnRaw) -> anyhow::Result<()>;
	fn stop(&mut self);
	fn running(&self) -> bool;
}

pub fn chord_callback(chord: Arc<parking_lot::Mutex<Chord>>, OnReaction: impl Fn(Reaction) + Send + 'static) -> OnKey {
	Box::new(move |K| {
		let R: Reaction = chord.lock().feed(K);
		if R.effect.is_some() || R.mask_alt {
			OnReaction(R);
		}
		R.swallow
	})
}

pub const VK_TAB: u32 = 0x09;
pub const VK_RETURN: u32 = 0x0D;
pub const VK_SHIFT: u32 = 0x10;
pub const VK_CONTROL: u32 = 0x11;
pub const VK_LSHIFT: u32 = 0xA0;
pub const VK_RSHIFT: u32 = 0xA1;
pub const VK_LCONTROL: u32 = 0xA2;
pub const VK_RCONTROL: u32 = 0xA3;
pub const VK_MENU: u32 = 0x12;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_DELETE: u32 = 0x2E;
pub const VK_W: u32 = 0x57;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_LMENU: u32 = 0xA4;
pub const VK_RMENU: u32 = 0xA5;
pub const SCAN_ABOVE_TAB: u32 = 0x29;
pub const LLKHF_ALTDOWN: u32 = 0x20;
pub const LLKHF_INJECTED: u32 = 0x10;

pub fn key_of(Vk: u32, Scan: u32) -> Key {
	match Vk {
		_ if Scan == SCAN_ABOVE_TAB && !is_modifier(Vk) => Key::Grave,
		VK_TAB => Key::Tab,
		VK_LEFT => Key::Left,
		VK_RIGHT => Key::Right,
		VK_UP => Key::Up,
		VK_DOWN => Key::Down,
		VK_RETURN => Key::Enter,
		VK_ESCAPE => Key::Escape,
		VK_DELETE | VK_W => Key::Close,
		VK_MENU | VK_LMENU | VK_RMENU => Key::Alt,
		_ => Key::Other,
	}
}

fn is_modifier(Vk: u32) -> bool {
	matches!(Vk, VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_MENU | VK_LMENU | VK_RMENU)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
	lshift: bool,
	rshift: bool,
	lctrl: bool,
	rctrl: bool,
}

impl Mods {
	pub fn seeded(Lshift: bool, Rshift: bool, Lctrl: bool, Rctrl: bool) -> Mods {
		Mods { lshift: Lshift, rshift: Rshift, lctrl: Lctrl, rctrl: Rctrl }
	}

	pub fn observe(&mut self, Vk: u32, Down: bool) {
		match Vk {
			VK_LSHIFT | VK_SHIFT => self.lshift = Down,
			VK_RSHIFT => self.rshift = Down,
			VK_LCONTROL | VK_CONTROL => self.lctrl = Down,
			VK_RCONTROL => self.rctrl = Down,
			_ => {}
		}
	}

	pub fn shift(&self) -> bool {
		self.lshift || self.rshift
	}

	pub fn ctrl(&self) -> bool {
		self.lctrl || self.rctrl
	}
}

pub fn translate(Vk: u32, Scan: u32, Flags: u32, Down: bool, Mods: Mods) -> KeyInput {

	let key = match key_of(Vk, Scan) {
		Key::Alt => Key::Alt,
		_ if Down && Mods.ctrl() => Key::Other,
		K => K,
	};
	KeyInput { key, down: Down, shift: Mods.shift(), alt: Flags & LLKHF_ALTDOWN != 0, injected: Flags & LLKHF_INJECTED != 0 }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawKey {
	pub vk: u32,
	pub scan: u32,
	pub flags: u32,
	pub down: bool,
	pub mods: Mods,
	pub late: bool,
}

impl RawKey {
	pub const fn injected(&self) -> bool {
		self.flags & LLKHF_INJECTED != 0
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RawTracker {
	mods: Mods,
}

impl RawTracker {
	pub const fn seeded(Mods: Mods) -> RawTracker {
		RawTracker { mods: Mods }
	}

	pub fn observe(&mut self, Vk: u32, Scan: u32, Flags: u32, Down: bool) -> RawKey {

		self.mods.observe(Vk, Down);
		RawKey { vk: Vk, scan: Scan, flags: Flags, down: Down, mods: self.mods, late: false }

	}
}

pub struct LowLevelHook {
	thread: Option<std::thread::JoinHandle<()>>,
	thread_id: u32,
}

#[derive(Default)]
struct Handshake {
	id: std::sync::atomic::AtomicU32,
	abandoned: std::sync::atomic::AtomicBool,
}

impl Handshake {
	fn publish(&self, Id: u32) -> bool {

		use std::sync::atomic::Ordering::SeqCst;
		self.id.store(Id, SeqCst);
		!self.abandoned.load(SeqCst)

	}

	fn abandon(&self) -> Option<u32> {

		use std::sync::atomic::Ordering::SeqCst;
		self.abandoned.store(true, SeqCst);
		let Id = self.id.load(SeqCst);
		(Id != 0).then_some(Id)

	}
}

fn post_quit(ThreadId: u32) {

	use windows::Win32::Foundation::{LPARAM, WPARAM};
	use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
	unsafe {
		let _ = PostThreadMessageW(ThreadId, WM_QUIT, WPARAM(0), LPARAM(0));
	}

}

impl LowLevelHook {
	pub fn new() -> LowLevelHook {
		LowLevelHook { thread: None, thread_id: 0 }
	}
}

impl Default for LowLevelHook {
	fn default() -> Self {
		LowLevelHook::new()
	}
}

thread_local! {
	static CALLBACK: std::cell::RefCell<Option<OnRaw>> = const { std::cell::RefCell::new(None) };
	static DEFERRED: std::cell::RefCell<Vec<RawKey>> = const { std::cell::RefCell::new(Vec::new()) };
	static TRACKER: std::cell::Cell<RawTracker> = const { std::cell::Cell::new(RawTracker { mods: Mods { lshift: false, rshift: false, lctrl: false, rctrl: false } }) };
}

fn async_down(Vk: u32) -> bool {

	use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
	(unsafe { GetAsyncKeyState(Vk as i32) } as u16 & 0x8000) != 0

}

pub(crate) fn is_tracked_late(Vk: u32, Flags: u32) -> bool {

	let OwnMask = Vk == 0xE8 && Flags & LLKHF_INJECTED != 0;
	!OwnMask && matches!(Vk, VK_LMENU | VK_RMENU | VK_MENU | 0x5B | 0x5C)

}

unsafe extern "system" fn hook_proc(Code: i32, Wp: windows::Win32::Foundation::WPARAM, Lp: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {

	use windows::Win32::Foundation::LRESULT;
	use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, KBDLLHOOKSTRUCT, WM_KEYDOWN, WM_SYSKEYDOWN};
	if Code >= 0 {
		let Info = unsafe { &*(Lp.0 as *const KBDLLHOOKSTRUCT) };
		let Down = matches!(Wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
		let Raw = TRACKER.with(|T| {
			let mut Tracker = T.get();
			let Raw = Tracker.observe(Info.vkCode, Info.scanCode, Info.flags.0, Down);
			T.set(Tracker);
			Raw
		});
		crate::sysstatus::hyperwatch::key_from_hook(Raw.vk, Raw.down);
		let Swallow = CALLBACK.with(|C| match C.try_borrow_mut() {
			Ok(mut Slot) => {
				let Swallow = Slot.as_mut().is_some_and(|F| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| F(&Raw))).unwrap_or(false));
				loop {
					let Late = DEFERRED.with(|D| {
						let mut D = D.borrow_mut();
						if D.is_empty() { None } else { Some(D.remove(0)) }
					});
					let Some(mut Late) = Late else { break };
					Late.late = true;
					if let Some(F) = Slot.as_mut() {
						let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| F(&Late)));
					}
				}
				Swallow
			}
			Err(_) => {
				if is_tracked_late(Raw.vk, Raw.flags) {
					DEFERRED.with(|D| D.borrow_mut().push(Raw));
				}
				false
			}
		});
		if Swallow {
			return LRESULT(1);
		}
	}
	unsafe { CallNextHookEx(None, Code, Wp, Lp) }

}

impl KeyFeed for LowLevelHook {
	fn start_raw(&mut self, OnRaw: OnRaw) -> anyhow::Result<()> {

		use windows::Win32::System::Threading::GetCurrentThreadId;
		use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL};
		if self.thread.is_some() {
			return Ok(());
		}
		let (Tx, Rx) = std::sync::mpsc::channel::<anyhow::Result<u32>>();
		let Handshake = Arc::new(Handshake::default());
		let ForThread = Handshake.clone();
		let Thread = std::thread::Builder::new().name("fw-keys-hook".into()).spawn(move || {
			CALLBACK.with(|C| *C.borrow_mut() = Some(OnRaw));
			TRACKER.with(|M| M.set(RawTracker::seeded(Mods::seeded(async_down(VK_LSHIFT), async_down(VK_RSHIFT), async_down(VK_LCONTROL), async_down(VK_RCONTROL)))));
			hook_thread_priority();
			let Hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), None, 0) };
			let Hook = match Hook {
				Ok(H) => H,
				Err(E) => {
					let _ = Tx.send(Err(E.into()));
					return;
				}
			};
			let _up = crate::sysstatus::hyperwatch::HookUp::new();
			let mut Probe = MSG::default();
			unsafe {
				let _ = PeekMessageW(&mut Probe, None, 0, 0, PM_NOREMOVE);
			}
			let Id = unsafe { GetCurrentThreadId() };
			let _ = Tx.send(Ok(Id));
			if !ForThread.publish(Id) {
				unsafe {
					let _ = UnhookWindowsHookEx(Hook);
				}
				CALLBACK.with(|C| *C.borrow_mut() = None);
				return;
			}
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
			CALLBACK.with(|C| *C.borrow_mut() = None);
		})?;
		match Rx.recv_timeout(std::time::Duration::from_secs(5)) {
			Ok(Ok(Id)) => {
				self.thread_id = Id;
				self.thread = Some(Thread);
				Ok(())
			}
			Ok(Err(E)) => Err(E),
			Err(E) => {
				if let Some(Id) = Handshake.abandon() {
					post_quit(Id);
				}
				Err(E.into())
			}
		}

	}

	fn stop(&mut self) {
		if let Some(T) = self.thread.take() {
			post_quit(self.thread_id);
			let _ = T.join();
			self.thread_id = 0;
		}
	}

	fn running(&self) -> bool {
		self.thread.as_ref().is_some_and(|T| !T.is_finished())
	}
}

impl Drop for LowLevelHook {
	fn drop(&mut self) {
		self.stop();
	}
}

pub struct CanaryHook {
	thread: Option<std::thread::JoinHandle<()>>,
	thread_id: u32,
	events: Arc<std::sync::atomic::AtomicU64>,
}

thread_local! {
	static CANARY_EVENTS: std::cell::RefCell<Option<Arc<std::sync::atomic::AtomicU64>>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn canary_proc(Code: i32, Wp: windows::Win32::Foundation::WPARAM, Lp: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {

	use windows::Win32::UI::WindowsAndMessaging::CallNextHookEx;
	if Code >= 0 {
		CANARY_EVENTS.with(|E| {
			if let Some(E) = E.borrow().as_ref() {
				E.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
			}
		});
	}
	unsafe { CallNextHookEx(None, Code, Wp, Lp) }

}

impl CanaryHook {
	pub fn new() -> CanaryHook {
		CanaryHook { thread: None, thread_id: 0, events: Arc::new(std::sync::atomic::AtomicU64::new(0)) }
	}
}

impl Default for CanaryHook {
	fn default() -> Self {
		CanaryHook::new()
	}
}

impl CanaryHook {
	pub fn start(&mut self) -> anyhow::Result<()> {

		use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL};
		if self.thread.is_some() {
			return Ok(());
		}
		let (Tx, Rx) = std::sync::mpsc::channel::<anyhow::Result<u32>>();
		let Handshake = Arc::new(Handshake::default());
		let ForThread = Handshake.clone();
		let Events = self.events.clone();
		let Thread = std::thread::Builder::new().name("fw-keys-canary".into()).spawn(move || {
			CANARY_EVENTS.with(|C| *C.borrow_mut() = Some(Events));
			hook_thread_priority();
			let Hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(canary_proc), None, 0) };
			let Hook = match Hook {
				Ok(H) => H,
				Err(E) => {
					let _ = Tx.send(Err(E.into()));
					return;
				}
			};
			let mut Probe = MSG::default();
			unsafe {
				let _ = PeekMessageW(&mut Probe, None, 0, 0, PM_NOREMOVE);
			}
			let Id = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
			let _ = Tx.send(Ok(Id));
			if !ForThread.publish(Id) {
				unsafe {
					let _ = UnhookWindowsHookEx(Hook);
				}
				CANARY_EVENTS.with(|C| *C.borrow_mut() = None);
				return;
			}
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
			CANARY_EVENTS.with(|C| *C.borrow_mut() = None);
		})?;
		match Rx.recv_timeout(std::time::Duration::from_secs(5)) {
			Ok(Ok(Id)) => {
				self.thread_id = Id;
				self.thread = Some(Thread);
				Ok(())
			}
			Ok(Err(E)) => Err(E),
			Err(E) => {
				if let Some(Id) = Handshake.abandon() {
					post_quit(Id);
				}
				Err(E.into())
			}
		}

	}

	pub fn stop(&mut self) {
		if let Some(T) = self.thread.take() {
			post_quit(self.thread_id);
			let _ = T.join();
			self.thread_id = 0;
		}
	}

	pub fn events(&self) -> u64 {
		self.events.load(std::sync::atomic::Ordering::Relaxed)
	}
}

impl crate::winkey::service::Canary for CanaryHook {
	fn start(&mut self) -> anyhow::Result<()> {
		CanaryHook::start(self)
	}
	fn stop(&mut self) {
		CanaryHook::stop(self)
	}
	fn events(&self) -> u64 {
		CanaryHook::events(self)
	}
}

impl Drop for CanaryHook {
	fn drop(&mut self) {
		self.stop();
	}
}

#[derive(Default)]
pub struct FakeFeed {
	on_key: Option<OnKey>,
	on_raw: Option<OnRaw>,
	tracker: RawTracker,
}

impl FakeFeed {
	pub fn push(&mut self, K: KeyInput) -> bool {
		self.on_key.as_mut().is_some_and(|F| F(K))
	}

	pub fn push_raw(&mut self, Vk: u32, Scan: u32, Flags: u32, Down: bool) -> bool {

		let Raw = self.tracker.observe(Vk, Scan, Flags, Down);
		self.on_raw.as_mut().is_some_and(|F| F(&Raw))

	}

	pub fn push_raw_late(&mut self, Vk: u32, Scan: u32, Flags: u32, Down: bool) -> bool {

		let mut Raw = self.tracker.observe(Vk, Scan, Flags, Down);
		Raw.late = true;
		self.on_raw.as_mut().is_some_and(|F| F(&Raw))

	}
}

impl KeyFeed for FakeFeed {
	fn start(&mut self, OnKey: OnKey) -> anyhow::Result<()> {

		self.on_key = Some(OnKey);
		Ok(())

	}
	fn start_raw(&mut self, OnRaw: OnRaw) -> anyhow::Result<()> {

		self.on_raw = Some(OnRaw);
		Ok(())

	}
	fn stop(&mut self) {

		self.on_key = None;
		self.on_raw = None;

	}
	fn running(&self) -> bool {
		self.on_key.is_some() || self.on_raw.is_some()
	}
}

#[cfg(test)]
mod tests {
	use super::super::chord::Effect;
	use super::*;
	use std::sync::Mutex;

	#[test]
	fn a_windows_key_or_alt_that_came_in_during_the_callback_is_kept_but_our_mask_key_is_not() {

		for Vk in [VK_LMENU, VK_RMENU, VK_MENU, 0x5B, 0x5C] {
			assert!(is_tracked_late(Vk, 0), "{Vk:#x}");
			assert!(is_tracked_late(Vk, LLKHF_INJECTED), "an injected Windows key or Alt counts too: {Vk:#x}");
		}
		assert!(!is_tracked_late(0xE8, LLKHF_INJECTED), "the mask key is ours");
		assert!(!is_tracked_late(VK_TAB, 0));

	}

	#[test]
	fn virtual_keys_map_to_the_chords_keys() {

		assert_eq!(key_of(VK_TAB, 0x0F), Key::Tab);
		assert_eq!(key_of(VK_LMENU, 0x38), Key::Alt);
		assert_eq!(key_of(VK_RMENU, 0x38), Key::Alt);
		assert_eq!(key_of(VK_MENU, 0x38), Key::Alt);
		assert_eq!(key_of(0x41, 0x1E), Key::Other);
		assert_eq!(key_of(VK_ESCAPE, 0x01), Key::Escape);
		assert_eq!((key_of(VK_W, 0x11), key_of(VK_DELETE, 0x53)), (Key::Close, Key::Close));
		assert_eq!(key_of(VK_RETURN, 0x1C), Key::Enter);
		for (Vk, K) in [(VK_LEFT, Key::Left), (VK_RIGHT, Key::Right), (VK_UP, Key::Up), (VK_DOWN, Key::Down)] {
			assert_eq!(key_of(Vk, 0x4B), K);
		}

	}

	#[test]
	fn the_same_app_key_is_the_key_above_tab_by_its_scan_code_on_any_layout() {

		assert_eq!(key_of(0xC0, SCAN_ABOVE_TAB), Key::Grave);
		assert_eq!(key_of(0xDC, SCAN_ABOVE_TAB), Key::Grave, "another layout's code for the same key");
		assert_eq!(key_of(0xC0, 0x27), Key::Other);
		assert_eq!(key_of(VK_LSHIFT, SCAN_ABOVE_TAB), Key::Other);

	}

	#[test]
	fn the_hook_flags_become_alt_and_injected() {

		let K = translate(VK_TAB, 0x0F, LLKHF_ALTDOWN, true, Mods::default());
		assert!(K.alt && !K.injected && K.down && !K.shift);
		let K = translate(VK_TAB, 0x0F, LLKHF_INJECTED, false, Mods::seeded(true, false, false, false));
		assert!(!K.alt && K.injected && !K.down && K.shift);

	}

	#[test]
	fn shift_is_known_from_the_hooks_own_events_so_shift_tab_is_not_a_plain_tab() {

		let mut Mods = Mods::default();
		assert!(!Mods.shift());
		Mods.observe(VK_LSHIFT, true);
		let K = translate(VK_TAB, 0x0F, LLKHF_ALTDOWN, true, Mods);
		assert!(K.shift, "Shift+Tab arrives as Shift+Tab");
		Mods.observe(VK_RSHIFT, true);
		Mods.observe(VK_LSHIFT, false);
		assert!(Mods.shift(), "the right Shift still holds it");
		Mods.observe(VK_RSHIFT, false);
		assert!(!Mods.shift());
		assert!(!translate(VK_TAB, 0x0F, LLKHF_ALTDOWN, true, Mods).shift);
		Mods.observe(VK_TAB, true);
		assert_eq!(Mods, Mods::default());
		assert!(Mods::seeded(true, false, false, false).shift());

	}

	#[test]
	fn altgr_with_a_letter_is_not_the_chord_and_is_not_swallowed() {

		let chord = Arc::new(parking_lot::Mutex::new(Chord::new()));
		let mut Feed = FakeFeed::default();
		Feed.start(chord_callback(chord.clone(), |_| {})).unwrap();
		let mut Mods = Mods::default();
		Mods.observe(VK_LCONTROL, true);
		assert!(!Feed.push(translate(VK_RMENU, 0x38, LLKHF_ALTDOWN, true, Mods)));
		assert!(!Feed.push(translate(0xC0, SCAN_ABOVE_TAB, LLKHF_ALTDOWN, true, Mods)), "AltGr + the key above Tab types its character");
		assert!(!Feed.push(translate(VK_TAB, 0x0F, LLKHF_ALTDOWN, true, Mods)), "Ctrl+Alt+Tab is Windows' own");
		assert!(!chord.lock().is_open());
		assert!(Feed.push(translate(0xC0, SCAN_ABOVE_TAB, LLKHF_ALTDOWN, true, Mods::default())));
		assert!(chord.lock().is_open());

	}

	#[test]
	fn a_fake_feed_drives_the_chord_and_reports_what_would_be_swallowed() {

		let chord = Arc::new(parking_lot::Mutex::new(Chord::new()));
		let Seen: Arc<Mutex<Vec<Reaction>>> = Default::default();
		let S2 = Seen.clone();
		let mut Feed = FakeFeed::default();
		assert!(!Feed.running());
		Feed.start(chord_callback(chord, move |R| S2.lock().unwrap().push(R))).unwrap();
		assert!(Feed.running());
		let none = Mods::default();
		assert!(Feed.push(translate(VK_TAB, 0x0F, LLKHF_ALTDOWN, true, none)), "the Tab is swallowed");
		assert!(Feed.push(translate(VK_TAB, 0x0F, LLKHF_ALTDOWN, true, none)));
		assert!(Feed.push(translate(VK_TAB, 0x0F, 0, false, none)), "its release too");
		assert!(!Feed.push(translate(VK_LMENU, 0x38, 0, false, none)), "the Alt release is not");
		let Reactions = Seen.lock().unwrap().clone();
		let Effects: Vec<Option<Effect>> = Reactions.iter().map(|R| R.effect).collect();
		assert_eq!(
			Effects,
			vec![
				Some(Effect::Open { scope: super::super::chord::Scope::AllWindows, backwards: false }),
				Some(Effect::Step { backwards: false }),
				Some(Effect::Choose)
			]
		);
		assert!(Reactions[2].mask_alt, "the host is told the Alt release needs the mask key");
		Feed.stop();
		assert!(!Feed.running());
		assert!(!Feed.push(translate(VK_TAB, 0x0F, LLKHF_ALTDOWN, true, none)), "a stopped feed swallows nothing");

	}

	#[test]
	fn a_raw_feed_sees_every_event_and_keeps_shift_and_ctrl_like_the_real_hook() {

		let Seen: Arc<Mutex<Vec<RawKey>>> = Default::default();
		let S2 = Seen.clone();
		let mut Feed = FakeFeed::default();
		Feed.start_raw(Box::new(move |K| {
			S2.lock().unwrap().push(*K);
			false
		}))
		.unwrap();
		assert!(Feed.running());
		Feed.push_raw(VK_LSHIFT, 0x2A, 0, true);
		Feed.push_raw(0x5B, 0x5B, 0, true);
		Feed.push_raw(VK_TAB, 0x0F, LLKHF_INJECTED, true);
		let Seen = Seen.lock().unwrap().clone();
		assert_eq!(Seen.len(), 3);
		assert!(Seen[0].mods.shift() && Seen[1].mods.shift(), "Shift is kept from the events");
		assert_eq!(Seen[1].vk, 0x5B);
		assert!(Seen[2].injected() && !Seen[1].injected());
		Feed.stop();
		assert!(!Feed.running());
		assert!(!Feed.push_raw(VK_TAB, 0x0F, 0, true));

	}

	#[test]
	fn the_chord_view_is_made_from_the_raw_view_by_the_default_start() {

		struct RawOnly(Option<OnRaw>);
		impl KeyFeed for RawOnly {
			fn start_raw(&mut self, OnRaw: OnRaw) -> anyhow::Result<()> {

				self.0 = Some(OnRaw);
				Ok(())

			}
			fn stop(&mut self) {
				self.0 = None;
			}
			fn running(&self) -> bool {
				self.0.is_some()
			}
		}
		let chord = Arc::new(parking_lot::Mutex::new(Chord::new()));
		let mut Feed = RawOnly(None);
		Feed.start(chord_callback(chord.clone(), |_| {})).unwrap();
		let mut Tracker = RawTracker::default();
		let Raw = Tracker.observe(VK_TAB, 0x0F, LLKHF_ALTDOWN, true);
		assert!((Feed.0.as_mut().unwrap())(&Raw), "Alt+Tab reaches the chord and is swallowed");
		assert!(chord.lock().is_open());

	}

	#[test]
	fn a_hook_thread_that_comes_up_after_the_starter_gave_up_ends_itself() {

		let H = Handshake::default();
		assert_eq!(H.abandon(), None, "the thread is not up yet: the starter has nobody to tell");
		assert!(!H.publish(77), "it comes up late, sees the flag, and must remove its hook and end");

	}

	#[test]
	fn a_hook_thread_that_is_already_up_when_the_starter_gives_up_is_told_to_quit() {

		let H = Handshake::default();
		assert!(H.publish(77), "published in time: it goes on");
		assert_eq!(H.abandon(), Some(77), "the starter gives up after all and quits it by its id");

	}

	#[test]
	fn the_real_hook_is_not_running_unless_started() {

		let H = LowLevelHook::new();
		assert!(!H.running());

	}
}

pub fn hook_thread_priority() {

	use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
	let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };

}

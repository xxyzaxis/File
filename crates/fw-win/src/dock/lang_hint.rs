use super::layout::{Rect, px};
use super::system::MonitorInfo;

pub const SETTLE_MS: u64 = 400;
pub const PICKUP_MS: u64 = 2_000;
pub const HOLD_MS: u64 = 900;
pub const FADE_MS: u64 = 250;

pub const TEXT: f32 = 13.0;
pub const PAD_X: f32 = 10.0;
pub const HEIGHT: f32 = 26.0;

pub const GAP: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
	pub window: isize,
	pub layout: isize,
	pub passing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
	window: isize,
	layout: isize,
	since: u64,
	before: Option<isize>,
}

#[derive(Clone, Debug, Default)]
pub struct SwitchWatch {
	last: Option<Held>,
	layouts: usize,
}

impl SwitchWatch {
	pub fn new() -> Self {
		Self::default()
	}

	pub fn see(&mut self, NowMs: u64, Layouts: usize, Reading: Option<Reading>) -> Option<isize> {

		let Reading = Reading.filter(|R| !R.passing && R.window != 0 && R.layout != 0);
		if Layouts != self.layouts {
			self.layouts = Layouts;
			self.last = Reading.map(|R| Held { window: R.window, layout: R.layout, since: NowMs, before: None });
			return None;
		}
		let R = Reading?;
		let Some(Last) = self.last.as_mut().filter(|L| L.window == R.window) else {
			let Before = self.last.map(|L| L.layout).filter(|L| *L != R.layout);
			self.last = Some(Held { window: R.window, layout: R.layout, since: NowMs, before: Before });
			return None;
		};
		if Last.layout == R.layout {
			return None;
		}
		let Waited = NowMs.saturating_sub(Last.since);
		let PickedUp = Last.before.take() == Some(R.layout) && Waited < PICKUP_MS;
		Last.layout = R.layout;
		(Layouts >= 2 && Waited >= SETTLE_MS && !PickedUp).then_some(R.layout)

	}
}

pub fn opacity_at(Ms: u64, Animate: bool) -> Option<f32> {

	if Ms < HOLD_MS {
		return Some(1.0);
	}
	if !Animate || Ms >= HOLD_MS + FADE_MS {
		return None;
	}
	let T = (Ms - HOLD_MS) as f32 / FADE_MS as f32;
	Some(1.0 - T * T)

}

pub fn size(Code: &str) -> (f32, f32) {

	let N = Code.chars().count().max(2) as f32;
	(N * 9.0f32 + 2.0 * PAD_X, HEIGHT)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
	Caret(Rect),
	Pointer(i32, i32),
}

impl Anchor {
	pub fn point(&self) -> (i32, i32) {
		match *self {
			Anchor::Caret(R) => (R.left, R.top + R.height() / 2),
			Anchor::Pointer(X, Y) => (X, Y),
		}
	}
}

pub fn place(Anchor: Anchor, Size: (f32, f32), Scale: f32, Work: Rect) -> Rect {

	let W = px(Size.0, Scale).clamp(1, Work.width().max(1));
	let H = px(Size.1, Scale).clamp(1, Work.height().max(1));
	let Gap = px(GAP, Scale);
	let (Left, Top) = match Anchor {
		Anchor::Caret(C) => {
			let Below = C.bottom + Gap;
			(C.left - px(PAD_X / 2.0, Scale), if Below + H <= Work.bottom { Below } else { C.top - Gap - H })
		}
		Anchor::Pointer(X, Y) => {
			let (Right, Under) = (X + px(14.0f32, Scale), Y + px(20.0f32, Scale));
			(if Right + W <= Work.right { Right } else { X - Gap - W }, if Under + H <= Work.bottom { Under } else { Y - Gap - H })
		}
	};
	let Left = Left.clamp(Work.left, (Work.right - W).max(Work.left));
	let Top = Top.clamp(Work.top, (Work.bottom - H).max(Work.top));
	Rect::from_xywh(Left, Top, W, H)

}

pub fn caret_believable(Caret: Rect, Window: Rect) -> bool {
	Caret.height() > 0 && Caret.right >= Caret.left && Window.width() > 0 && Window.contains(Caret.left, Caret.top + Caret.height() / 2)
}

pub fn passing_style(ExStyle: u32) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{WS_EX_TOOLWINDOW, WS_EX_TOPMOST};
	ExStyle & WS_EX_TOOLWINDOW.0 != 0 && ExStyle & WS_EX_TOPMOST.0 != 0

}

use windows::Win32::Foundation::{HWND, POINT, RECT};

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut _)
}

fn rect_of(R: RECT) -> Rect {
	Rect::new(R.left, R.top, R.right, R.bottom)
}

fn window_rect(Hwnd: HWND) -> Option<Rect> {

	use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
	let mut R = RECT::default();
	unsafe { GetWindowRect(Hwnd, &mut R) }.ok()?;
	Some(rect_of(R))

}

pub fn read() -> Option<Reading> {

	use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, GetWindowThreadProcessId};
	let (Window, Layout) = crate::inputlang::of_foreground()?;
	let Passing = unsafe {
		let Fg = GetForegroundWindow();
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Fg, Some(&mut Pid as *mut u32));
		Pid != std::process::id() && passing_style(GetWindowLongPtrW(Fg, GWL_EXSTYLE) as u32)
	};
	Some(Reading { window: Window, layout: Layout, passing: Passing })

}

pub fn caret(Window: isize) -> Option<Rect> {

	let _aware = super::system::aware_thread();
	win32_caret(Window).or_else(|| asks_magnifier_caret(Window).then(|| ask_magnifier_caret(Window)).flatten())

}

fn win32_caret(Window: isize) -> Option<Rect> {

	use windows::Win32::Graphics::Gdi::ClientToScreen;
	use windows::Win32::UI::HiDpi::{GetWindowDpiAwarenessContext, LogicalToPhysicalPointForPerMonitorDPI, SetThreadDpiAwarenessContext};
	use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId};
	let H = hwnd_of(Window);
	unsafe {
		let Tid = GetWindowThreadProcessId(H, None);
		if Tid == 0 {
			return None;
		}
		let Theirs = GetWindowDpiAwarenessContext(H);
		let Before = SetThreadDpiAwarenessContext(Theirs);
		let mut Info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
		let Got = GetGUIThreadInfo(Tid, &mut Info).is_ok() && !Info.hwndCaret.0.is_null();
		let (mut a, mut B) = (POINT { x: Info.rcCaret.left, y: Info.rcCaret.top }, POINT { x: Info.rcCaret.right, y: Info.rcCaret.bottom });
		let Screen = Got && ClientToScreen(Info.hwndCaret, &mut a).as_bool() && ClientToScreen(Info.hwndCaret, &mut B).as_bool();
		if !Before.0.is_null() {
			SetThreadDpiAwarenessContext(Before);
		}
		if !Screen {
			return None;
		}
		let _ = LogicalToPhysicalPointForPerMonitorDPI(Some(Info.hwndCaret), &mut a);
		let _ = LogicalToPhysicalPointForPerMonitorDPI(Some(Info.hwndCaret), &mut B);
		let Caret = Rect::new(a.x, a.y, B.x.max(a.x + 1), B.y);
		caret_believable(Caret, window_rect(Info.hwndCaret)?).then_some(Caret)
	}

}

pub fn wakes_accessibility(Class: &str) -> bool {
	Class.starts_with("Chrome_WidgetWin_")
		|| Class == "Chrome_RenderWidgetHostHWND"
		|| Class.starts_with("Mozilla")
		|| (Class.starts_with("Qt") && Class.contains("QWindow"))
		|| Class.starts_with("SunAwt")
}

fn asks_magnifier_caret(Window: isize) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetClassNameW, GetWindowThreadProcessId};
	let H = hwnd_of(Window);
	let ClassOf = |W: HWND| {
		let mut Buf = [0u16; 64];
		let N = unsafe { GetClassNameW(W, &mut Buf) };
		String::from_utf16_lossy(&Buf[..N.max(0) as usize])
	};
	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(H, Some(&mut Pid as *mut u32)) };
	Pid != 0 && Pid != std::process::id() && !wakes_accessibility(&ClassOf(H)) && !wakes_accessibility(&ClassOf(unsafe { GetAncestor(H, GA_ROOT) }))

}

pub const ASK_WAIT: std::time::Duration = std::time::Duration::from_millis(150);

type Ask = (isize, std::sync::mpsc::SyncSender<Option<Rect>>);

static ASKS: std::sync::OnceLock<Option<std::sync::Mutex<std::sync::mpsc::Sender<Ask>>>> = std::sync::OnceLock::new();
static ASKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn ask_magnifier_caret(Window: isize) -> Option<Rect> {

	use std::sync::atomic::Ordering;
	let Asks = ASKS
		.get_or_init(|| {
			let (Tx, Rx) = std::sync::mpsc::channel::<Ask>();
			let Started = std::thread::Builder::new().name("fw-caret".into()).spawn(move || {
				let _aware = super::system::aware_thread();
				unsafe {
					let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
				}
				while let Ok((Window, Answer)) = Rx.recv() {
					let Caret = magnifier_caret(Window);
					ASKING.store(false, Ordering::Release);
					let _ = Answer.try_send(Caret);
				}
			});
			Started.map_err(|e| log::warn!("dock: the caret thread did not start: {e}")).ok().map(|_| std::sync::Mutex::new(Tx))
		})
		.as_ref()?;
	if ASKING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
		return None;
	}
	let (Answer, Answered) = std::sync::mpsc::sync_channel(1);
	if Asks.lock().unwrap_or_else(|P| P.into_inner()).send((Window, Answer)).is_err() {
		ASKING.store(false, Ordering::Release);
		return None;
	}
	Answered.recv_timeout(ASK_WAIT).ok().flatten()

}

fn magnifier_caret(Window: isize) -> Option<Rect> {

	use windows::Win32::System::Variant::VARIANT;
	use windows::Win32::UI::Accessibility::{AccessibleObjectFromWindow, IAccessible};
	use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, OBJID_CARET};
	use windows::core::Interface;
	let H = hwnd_of(Window);
	unsafe {
		let mut Raw: *mut core::ffi::c_void = std::ptr::null_mut();
		AccessibleObjectFromWindow(H, OBJID_CARET.0 as u32, &IAccessible::IID, &mut Raw).ok()?;
		if Raw.is_null() {
			return None;
		}
		let Acc = IAccessible::from_raw(Raw);
		let (mut X, mut Y, mut W, mut Hh) = (0i32, 0i32, 0i32, 0i32);
		Acc.accLocation(&mut X, &mut Y, &mut W, &mut Hh, &VARIANT::from(0i32)).ok()?;
		let Caret = Rect::from_xywh(X, Y, W.max(1), Hh);
		caret_believable(Caret, window_rect(GetAncestor(H, GA_ROOT))?).then_some(Caret)
	}

}

pub fn monitor_at(X: i32, Y: i32) -> Option<MonitorInfo> {

	use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
	use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
	let _aware = super::system::aware_thread();
	unsafe {
		let Hmon = MonitorFromPoint(POINT { x: X, y: Y }, MONITOR_DEFAULTTONEAREST);
		if Hmon.is_invalid() {
			return None;
		}
		let mut Mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
		if !GetMonitorInfoW(Hmon, &mut Mi).as_bool() {
			return None;
		}
		let (mut Dx, mut Dy) = (0u32, 0u32);
		let Dpi = if GetDpiForMonitor(Hmon, MDT_EFFECTIVE_DPI, &mut Dx, &mut Dy).is_ok() && Dx > 0 { Dx } else { 96 };
		Some(MonitorInfo { handle: Hmon.0 as isize, rect: rect_of(Mi.rcMonitor), work: rect_of(Mi.rcWork), dpi: Dpi })
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn at(Window: isize, Layout: isize) -> Option<Reading> {
		Some(Reading { window: Window, layout: Layout, passing: false })
	}

	#[test]
	fn the_first_reading_only_learns_so_nothing_flashes_at_the_start() {

		let mut W = SwitchWatch::new();
		assert_eq!(W.see(0, 2, at(1, 0x0419_0419isize)), None);
		assert_eq!(W.see(5_000, 2, at(1, 0x0419_0419isize)), None, "nothing changed");
		assert_eq!(W.see(5_100, 2, at(1, 0x0409_0409isize)), Some(0x0409_0409isize), "the first real switch shows");

	}

	#[test]
	fn a_switch_in_the_same_window_shows_the_new_layout() {

		let mut W = SwitchWatch::new();
		W.see(0, 3, at(7, 0x0409_0409isize));
		assert_eq!(W.see(1_000, 3, at(7, 0x0419_0419isize)), Some(0x0419_0419isize));
		assert_eq!(W.see(1_100, 3, at(7, 0x0419_0419isize)), None, "shown once, not at every reading");
		assert_eq!(W.see(1_200, 3, at(7, 0x0422_0422isize)), Some(0x0422_0422isize), "the next switch at once");

	}

	#[test]
	fn the_keyboard_going_to_a_window_in_another_language_is_not_a_switch() {

		let mut W = SwitchWatch::new();
		W.see(0, 2, at(1, 0x0409_0409isize));
		assert_eq!(W.see(1_000, 2, at(2, 0x0419_0419isize)), None, "a focus change");
		assert_eq!(W.see(1_100, 2, at(1, 0x0409_0409isize)), None, "and back");

	}

	#[test]
	fn a_new_window_taking_up_the_layout_a_moment_late_is_still_the_focus_change() {

		let mut W = SwitchWatch::new();
		W.see(0, 2, at(1, 0x0419_0419isize));
		assert_eq!(W.see(1_000, 2, at(2, 0x0409_0409isize)), None);
		assert_eq!(W.see(1_000 + SETTLE_MS - 1, 2, at(2, 0x0419_0419isize)), None);
		assert_eq!(W.see(1_000 + SETTLE_MS + 500, 2, at(2, 0x0409_0409isize)), Some(0x0409_0409isize));

	}

	#[test]
	fn a_pick_up_after_600_ms_shows_nothing() {

		let mut W = SwitchWatch::new();
		W.see(0, 2, at(1, 0x0419_0419isize));
		assert_eq!(W.see(1_000, 2, at(2, 0x0409_0409isize)), None);
		assert_eq!(W.see(1_600, 2, at(2, 0x0419_0419isize)), None, "the layout of the window before: a late pick-up");
		assert_eq!(W.see(1_700, 2, at(2, 0x0409_0409isize)), Some(0x0409_0409isize));

	}

	#[test]
	fn only_the_first_change_to_the_layout_before_counts_as_a_pick_up_and_only_for_a_while() {

		let mut W = SwitchWatch::new();
		W.see(0, 3, at(1, 0x0419_0419isize));
		W.see(1_000, 3, at(2, 0x0409_0409isize));
		assert_eq!(W.see(1_600, 3, at(2, 0x0422_0422isize)), Some(0x0422_0422isize), "another layout than the window before had: a switch");
		assert_eq!(W.see(1_800, 3, at(2, 0x0419_0419isize)), Some(0x0419_0419isize), "the pick-up is only ever the first change");
		W.see(5_000, 3, at(3, 0x0409_0409isize));
		assert_eq!(W.see(5_000 + PICKUP_MS, 3, at(3, 0x0419_0419isize)), Some(0x0419_0419isize));

	}

	#[test]
	fn a_passing_window_or_none_in_front_does_not_break_the_comparison() {

		let mut W = SwitchWatch::new();
		W.see(0, 2, at(1, 0x0409_0409isize));
		assert_eq!(W.see(1_000, 2, Some(Reading { window: 9, layout: 0x0419_0419isize, passing: true })), None);
		assert_eq!(W.see(1_100, 2, None), None);
		assert_eq!(W.see(1_200, 2, at(1, 0x0419_0419isize)), Some(0x0419_0419isize));

	}

	#[test]
	fn a_layout_added_or_removed_is_learnt_and_one_layout_shows_nothing() {

		let mut W = SwitchWatch::new();
		W.see(0, 1, at(1, 0x0409_0409isize));
		assert_eq!(W.see(1_000, 2, at(1, 0x0419_0419isize)), None, "the second layout was just added");
		assert_eq!(W.see(2_000, 2, at(1, 0x0409_0409isize)), Some(0x0409_0409isize));
		assert_eq!(W.see(3_000, 1, at(1, 0x0419_0419isize)), None, "a layout was removed");
		assert_eq!(W.see(4_000, 1, at(1, 0x0409_0409isize)), None, "with one layout there is nothing to tell");

	}

	#[test]
	fn the_sign_holds_then_fades_and_goes_at_once_without_animations() {

		assert_eq!(opacity_at(0, true), Some(1.0));
		assert_eq!(opacity_at(HOLD_MS - 1, true), Some(1.0));
		let Mid = opacity_at(HOLD_MS + FADE_MS / 2, true).unwrap();
		assert!(Mid > 0.0 && Mid < 1.0, "{Mid}");
		assert!(opacity_at(HOLD_MS + FADE_MS - 10, true).unwrap() < Mid, "it keeps fading");
		assert_eq!(opacity_at(HOLD_MS + FADE_MS, true), None);
		assert_eq!(opacity_at(HOLD_MS - 1, false), Some(1.0));
		assert_eq!(opacity_at(HOLD_MS, false), None);

	}

	#[test]
	fn the_sign_is_as_wide_as_its_name_and_never_narrower_than_two_letters() {

		assert_eq!(size("ENG"), size("RUS"));
		assert!(size("ENG").0 > size("EN").0);
		assert_eq!(size("E"), size("EN"));
		assert_eq!(size("ENG").1, HEIGHT);

	}

	fn work() -> Rect {
		Rect::new(0, 0, 1920, 1008)
	}

	#[test]
	fn at_a_caret_the_sign_stands_under_it_or_above_it_near_the_bottom() {

		let Caret = Rect::from_xywh(400, 300, 2, 30);
		let R = place(Anchor::Caret(Caret), (47.0, HEIGHT), 1.5, work());
		assert_eq!((R.width(), R.height()), (71, 39));
		assert_eq!(R.top, 330 + 9, "under the caret with the gap");
		assert_eq!(R.left, 400 - 8, "from the caret's left edge, less half the padding: the letters start at the caret");
		let Low = Rect::from_xywh(400, 980, 2, 24);
		let R = place(Anchor::Caret(Low), (47.0, HEIGHT), 1.5, work());
		assert_eq!(R.bottom, 980 - 9, "above the caret when there is no room below");

	}

	#[test]
	fn the_sign_stays_inside_the_work_area() {

		let R = place(Anchor::Caret(Rect::from_xywh(1915, 10, 2, 20)), (47.0, HEIGHT), 1.0, work());
		assert_eq!(R.right, 1920);
		let R = place(Anchor::Caret(Rect::from_xywh(-50, 10, 2, 20)), (47.0, HEIGHT), 1.0, work());
		assert_eq!(R.left, 0);
		let R = place(Anchor::Pointer(5, 5), (47.0, HEIGHT), 1.0, Rect::new(0, 0, 30, 20));
		assert!(Rect::new(0, 0, 30, 20).covers(&R), "a work area smaller than the sign: the sign is cut to it");

	}

	#[test]
	fn at_the_pointer_the_sign_keeps_clear_of_the_arrow() {

		let R = place(Anchor::Pointer(800, 500), (47.0, HEIGHT), 1.0, work());
		assert_eq!((R.left, R.top), (814, 520));
		let R = place(Anchor::Pointer(1910, 1000), (47.0, HEIGHT), 1.0, work());
		assert_eq!(R.right, 1910 - 6, "to the left of the pointer at the right edge");
		assert_eq!(R.bottom, 1000 - 6, "above it at the bottom");

	}

	#[test]
	fn an_empty_caret_or_one_outside_its_window_is_not_believed() {

		let Win = Rect::new(100, 100, 900, 700);
		assert!(caret_believable(Rect::from_xywh(300, 300, 1, 18), Win));
		assert!(caret_believable(Rect::from_xywh(300, 300, 0, 18), Win), "a caret may be zero wide");
		assert!(!caret_believable(Rect::from_xywh(300, 300, 1, 0), Win), "no height");
		assert!(!caret_believable(Rect::from_xywh(0, 0, 1, 18), Win), "outside its window");
		assert!(!caret_believable(Rect::from_xywh(300, 300, 1, 18), Rect::new(0, 0, 0, 0)), "a window with no size");

	}

	#[test]
	fn toolkits_that_wake_accessibility_are_known_by_their_class() {

		assert!(wakes_accessibility("Chrome_WidgetWin_1"), "Chrome, Edge, an Electron program's frame");
		assert!(wakes_accessibility("Chrome_WidgetWin_0"));
		assert!(wakes_accessibility("Chrome_RenderWidgetHostHWND"), "the web content's own window");
		assert!(wakes_accessibility("MozillaWindowClass"), "Firefox, Thunderbird");
		assert!(wakes_accessibility("Qt5QWindowIcon"));
		assert!(wakes_accessibility("Qt6110QWindowIcon"));
		assert!(wakes_accessibility("SunAwtFrame"), "a Java program");
		assert!(!wakes_accessibility("Notepad"));
		assert!(!wakes_accessibility("Chrome_Something"));
		assert!(!wakes_accessibility("QtSomething"));
		assert!(!wakes_accessibility(""));

	}

	#[test]
	fn only_an_always_on_top_tool_window_is_passing() {

		use windows::Win32::UI::WindowsAndMessaging::{WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST};
		assert!(passing_style(WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0));
		assert!(passing_style(WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0));
		assert!(!passing_style(WS_EX_TOOLWINDOW.0), "a tool window that is not on top: a program's palette the user types in");
		assert!(!passing_style(WS_EX_TOPMOST.0 | WS_EX_APPWINDOW.0), "an always-on-top program window");
		assert!(!passing_style(0));

	}

	#[test]
	fn reading_the_keyboard_and_the_caret_does_not_fail() {

		if let Some(R) = read() {
			assert_ne!(R.window, 0);
			let _ = caret(R.window);
		}
		assert!(monitor_at(0, 0).is_some_and(|m| m.work.width() > 0 && m.dpi >= 96));

	}
}

#[cfg(test)]
mod manual {
	#[test]
	#[ignore]
	fn manual_read_the_caret_of_the_window_in_front() {

		std::thread::sleep(std::time::Duration::from_secs(3));
		let R = super::read();
		let Caret = R.and_then(|R| super::caret(R.window));
		println!("reading {R:x?}, code {:?}, caret {Caret:?}", R.map(|R| crate::inputlang::code(R.layout)));
		assert!(R.is_some());

	}
}

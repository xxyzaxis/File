use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};

use super::layout::Rect;
use super::thin::{WinFacts, counts_as_maximized, counts_as_open};

#[derive(Debug, Default)]
pub struct Stats {
	pub seen: AtomicU64,
	pub windows: AtomicU64,
	pub style_reads: AtomicU64,
	pub passed: AtomicU64,
	pub told: AtomicU64,
}

#[derive(Debug, Default)]
pub struct ZoomSet {
	zoomed: HashMap<isize, isize>,
}

impl ZoomSet {
	pub fn seed(&mut self, Windows: impl IntoIterator<Item = (isize, isize)>) {
		self.zoomed.extend(Windows);
	}

	pub fn moved(&mut self, Window: isize, Maximized: bool, Monitor: isize) -> bool {
		match (self.zoomed.get(&Window).copied(), Maximized) {
			(None, true) => {
				self.zoomed.insert(Window, Monitor);
				true
			}
			(Some(_), false) => {
				self.zoomed.remove(&Window);
				true
			}
			(Some(Was), true) if Was != Monitor => {
				self.zoomed.insert(Window, Monitor);
				true
			}
			_ => false,
		}
	}

	pub fn destroyed(&mut self, Window: isize) -> bool {
		self.zoomed.remove(&Window).is_some()
	}

	pub fn len(&self) -> usize {
		self.zoomed.len()
	}

	pub fn is_empty(&self) -> bool {
		self.zoomed.is_empty()
	}
}

struct HookState {
	tx: Sender<()>,
	zoomed: ZoomSet,
	stats: Arc<Stats>,
}

thread_local! {
	static STATE: RefCell<Option<HookState>> = const { RefCell::new(None) };
}

unsafe extern "system" fn on_event(
	_hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
	Event: u32,
	Hwnd: HWND,
	IdObject: i32,
	IdChild: i32,
	_thread: u32,
	_time: u32,
) {

	use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
	use windows::Win32::UI::WindowsAndMessaging::{EVENT_OBJECT_DESTROY, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_MOVESIZEEND, GWL_STYLE, GetWindowLongPtrW};
	STATE.with(|S| {
		let mut S = S.borrow_mut();
		let Some(St) = S.as_mut() else { return };
		St.stats.seen.fetch_add(1, Ordering::Relaxed);
		if IdObject != 0 || IdChild != 0 || Hwnd.is_invalid() {
			return;
		}
		St.stats.windows.fetch_add(1, Ordering::Relaxed);
		let H = Hwnd.0 as isize;
		let Pass = match Event {
			EVENT_SYSTEM_MOVESIZEEND => true,
			EVENT_OBJECT_DESTROY => St.zoomed.destroyed(H),
			EVENT_OBJECT_LOCATIONCHANGE => {
				St.stats.style_reads.fetch_add(1, Ordering::Relaxed);
				let Style = unsafe { GetWindowLongPtrW(Hwnd, GWL_STYLE) } as u32;
				if Style & 0x4000_0000u32 != 0 {
					false
				} else {
					let Maximized = Style & 0x0100_0000u32 != 0;
					let Monitor = if Maximized { unsafe { MonitorFromWindow(Hwnd, MONITOR_DEFAULTTONULL) }.0 as isize } else { 0 };
					St.zoomed.moved(H, Maximized, Monitor)
				}
			}
			_ => false,
		};
		if Pass {
			St.stats.passed.fetch_add(1, Ordering::Relaxed);
			let _ = St.tx.send(());
		}
	});

}

fn maximized_windows() -> Vec<(isize, isize)> {

	use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
	use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GWL_STYLE, GetWindowLongPtrW};
	use windows::core::BOOL;
	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		let out = unsafe { &mut *(L.0 as *mut Vec<(isize, isize)>) };
		let Style = unsafe { GetWindowLongPtrW(H, GWL_STYLE) } as u32;
		if Style & 0x0100_0000u32 != 0 {
			out.push((H.0 as isize, unsafe { MonitorFromWindow(H, MONITOR_DEFAULTTONULL) }.0 as isize));
		}
		BOOL(1)

	}
	let mut out = Vec::new();
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut Vec<(isize, isize)> as isize));
	}
	out

}

pub struct ZoomWatch {
	shared: Arc<Shared>,
	stats: Arc<Stats>,
}

#[derive(Default)]
struct Shared {
	thread: AtomicU32,
	stop: AtomicBool,
}

impl Shared {
	fn quit(&self) {

		use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
		let Id = self.thread.load(Ordering::SeqCst);
		if Id != 0 {
			unsafe {
				let _ = PostThreadMessageW(Id, WM_QUIT, WPARAM(0), LPARAM(0));
			}
		}

	}
}

impl ZoomWatch {
	pub fn start(OnChange: impl Fn() + Send + 'static) -> anyhow::Result<ZoomWatch> {

		use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
		use windows::Win32::UI::WindowsAndMessaging::{
			DispatchMessageW, EVENT_OBJECT_DESTROY, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_MOVESIZEEND, GetMessageW, MSG, TranslateMessage, WINEVENT_OUTOFCONTEXT,
		};
		let Stats = Arc::new(Stats::default());
		let shared = Arc::new(Shared::default());
		let (Tx, Rx): (Sender<()>, Receiver<()>) = std::sync::mpsc::channel();
		let HookStats = Stats.clone();
		let HookShared = shared.clone();
		std::thread::Builder::new().name("fw-zoomwatch".into()).spawn(move || {
			STATE.with(|S| *S.borrow_mut() = Some(HookState { tx: Tx, zoomed: ZoomSet::default(), stats: HookStats }));
			let Ranges = [
				(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
				(EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY),
				(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
			];
			let Hooks: Vec<_> = Ranges
				.iter()
				.map(|&(a, B)| unsafe { SetWinEventHook(a, B, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | windows::Win32::UI::WindowsAndMessaging::WINEVENT_SKIPOWNPROCESS) })
				.collect();
			if Hooks.iter().any(|H| H.is_invalid()) {
				log::warn!("dock: a window placement hook could not be set; a maximise may go unnoticed until the next change of the task list");
			}
			let Already = maximized_windows();
			STATE.with(|S| {
				if let Some(St) = S.borrow_mut().as_mut() {
					St.zoomed.seed(Already);
				}
			});
			let mut Probe = MSG::default();
			unsafe {
				let _ = windows::Win32::UI::WindowsAndMessaging::PeekMessageW(&mut Probe, None, 0, 0, windows::Win32::UI::WindowsAndMessaging::PM_NOREMOVE);
			}
			HookShared.thread.store(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() }, Ordering::SeqCst);
			if HookShared.stop.load(Ordering::SeqCst) {
				HookShared.quit();
			}
			let mut Msg = MSG::default();
			unsafe {
				while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
				for H in Hooks {
					let _ = UnhookWinEvent(H);
				}
			}
			STATE.with(|S| *S.borrow_mut() = None);
		})?;
		let Told = Stats.clone();
		std::thread::Builder::new().name("fw-zoomwatch-coalesce".into()).spawn(move || {
			while Rx.recv().is_ok() {
				let Until = std::time::Instant::now() + Duration::from_millis(30);
				loop {
					let Left = Until.saturating_duration_since(std::time::Instant::now());
					match Rx.recv_timeout(Left) {
						Ok(()) => {}
						Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
						Err(_) => return,
					}
				}
				Told.told.fetch_add(1, Ordering::Relaxed);
				OnChange();
			}
		})?;
		Ok(ZoomWatch { shared, stats: Stats })

	}

	pub fn stats(&self) -> Arc<Stats> {
		self.stats.clone()
	}
}

impl Drop for ZoomWatch {
	fn drop(&mut self) {

		self.shared.stop.store(true, Ordering::SeqCst);
		self.shared.quit();

	}
}

pub fn maximized_on(Monitor: isize) -> bool {
	stands_on_band(Monitor, None)
}

pub fn stands_on_band(Monitor: isize, Glass: Option<Rect>) -> bool {
	stands_on_edge(Monitor, Glass, super::layout::DockEdge::Bottom)
}

pub fn stands_on_edge(Monitor: isize, Glass: Option<Rect>, Position: super::layout::DockEdge) -> bool {
	band_on_edge(Monitor, Glass, Position).0
}

pub fn band_on_edge(Monitor: isize, Glass: Option<Rect>, Position: super::layout::DockEdge) -> (bool, bool) {

	let (Found, Zoomed, _) = band_on_edge_open(Monitor, Glass, Position, false);
	(Found, Zoomed)

}

pub fn band_on_edge_open(Monitor: isize, Glass: Option<Rect>, Position: super::layout::DockEdge, WantOpen: bool) -> (bool, bool, bool) {

	use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITORINFO};
	use windows::Win32::UI::WindowsAndMessaging::EnumWindows;
	use windows::core::BOOL;
	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		let Walk = unsafe { &mut *(L.0 as *mut Walk) };
		if let Some(Facts) = facts_of(H, Walk) {
			Walk.open |= Walk.want_open && counts_as_open(&Facts);
			if counts_as_maximized(&Facts) {
				Walk.found = true;
				if Walk.holder.is_none() || (Facts.zoomed && !Walk.zoomed) {
					Walk.holder = Some((H.0 as isize, Facts.zoomed));
				}
				Walk.zoomed |= Facts.zoomed;
			}
			if Walk.zoomed && (Walk.open || !Walk.want_open) {
				return BOOL(0);
			}
		}
		BOOL(1)

	}
	let Edge = Glass.and_then(|Glass| {
		let mut Mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
		unsafe { GetMonitorInfoW(HMONITOR(Monitor as *mut _), &mut Mi) }.as_bool().then_some(Edge { work_bottom: if Position == super::layout::DockEdge::Right { Mi.rcWork.right } else { Mi.rcWork.bottom }, glass: super::layout::edge_axes(Glass, Position), position: Position })
	});
	let mut Walk = Walk { monitor: Monitor, pid: std::process::id(), edge: Edge, found: false, zoomed: false, holder: None, want_open: WantOpen, open: false };
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Walk as *mut Walk as isize));
	}
	if let Some((H, Zoomed)) = Walk.holder {
		note_holder(H, Zoomed);
	}
	(Walk.found, Walk.zoomed, Walk.open)

}

fn note_holder(Hwnd: isize, Zoomed: bool) {

	use std::collections::HashSet;
	use std::sync::Mutex;
	use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowRect, GetWindowThreadProcessId};
	static SEEN: Mutex<Option<HashSet<String>>> = Mutex::new(None);
	let H = HWND(Hwnd as *mut _);
	let mut Class = [0u16; 128];
	let mut Pid = 0u32;
	let mut R = windows::Win32::Foundation::RECT::default();
	let (N, _, _) = unsafe { (GetClassNameW(H, &mut Class), GetWindowThreadProcessId(H, Some(&mut Pid)), GetWindowRect(H, &mut R)) };
	let Class = String::from_utf16_lossy(&Class[..N.max(0) as usize]);
	let Exe = crate::switcher::source::exe_of(Pid).and_then(|P| P.file_name().map(|F| F.to_string_lossy().into_owned())).unwrap_or_default();
	let Key = format!("{Exe}|{Class}|{Zoomed}");
	let mut Seen = SEEN.lock().unwrap_or_else(|E| E.into_inner());
	if Seen.get_or_insert_with(HashSet::new).insert(Key) {
		let How = if Zoomed { "a maximized" } else { "a docked" };
		log::warn!("thin dock: {How} window keeps the dock thin: class {Class:?} of {Exe:?} at [{}, {}, {}, {}]", R.left, R.top, R.right, R.bottom);
	}

}

#[derive(Clone, Copy)]
struct Edge {
	work_bottom: i32,
	glass: Rect,
	position: super::layout::DockEdge,
}

struct Walk {
	monitor: isize,
	pid: u32,
	edge: Option<Edge>,
	found: bool,
	zoomed: bool,
	holder: Option<(isize, bool)>,
	want_open: bool,
	open: bool,
}

fn is_docked(H: HWND, Style: u32, Edge: Option<Edge>) -> bool {

	use windows::Win32::Foundation::RECT;
	use windows::Win32::UI::HiDpi::GetDpiForWindow;
	use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
	const WS_VISIBLE: u32 = 0x1000_0000;
	const WS_MINIMIZE: u32 = 0x2000_0000;
	let Some(Edge) = Edge else { return false };
	if Style & WS_VISIBLE == 0 || Style & (0x4000_0000u32 | WS_MINIMIZE) != 0 {
		return false;
	}
	let mut R = RECT::default();
	if unsafe { GetWindowRect(H, &mut R) }.is_err() {
		return false;
	}
	let rect = super::layout::edge_axes(Rect::new(R.left, R.top, R.right, R.bottom), Edge.position);
	if rect.bottom < Edge.work_bottom - super::thin::DOCK_ABOVE { return false; }
	let Scale = match unsafe { GetDpiForWindow(H) } {
		0 => 1.0,
		Dpi => Dpi as f32 / 96.0,
	};
	super::thin::docked_under(rect, Edge.work_bottom, Edge.glass, super::thin::dock_below_px(Scale))

}

pub fn pointer() -> Option<(i32, i32, bool)> {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
	use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
	let mut P = POINT::default();
	unsafe {
		GetCursorPos(&mut P).ok()?;
		let Down = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|K| GetAsyncKeyState(K.0 as i32) < 0);
		Some((P.x, P.y, Down))
	}

}

fn see_through(H: HWND, ExStyle: u32) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GetLayeredWindowAttributes, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, WS_EX_LAYERED, WS_EX_TRANSPARENT};
	if ExStyle & WS_EX_LAYERED.0 == 0 {
		return false;
	}
	if ExStyle & WS_EX_TRANSPARENT.0 != 0 {
		return true;
	}
	let (mut Alpha, mut Flags) = (255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
	let IsOk = unsafe { GetLayeredWindowAttributes(H, None, Some(&mut Alpha), Some(&mut Flags)) }.is_ok();
	IsOk && Flags.0 & LWA_ALPHA.0 != 0 && Alpha == 0

}

fn facts_of(H: HWND, Walk: &Walk) -> Option<WinFacts> {

	use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
	use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
	use windows::Win32::UI::WindowsAndMessaging::{GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindowVisible};
	let (Monitor, OwnPid) = (Walk.monitor, Walk.pid);
	unsafe {
		let Style = GetWindowLongPtrW(H, GWL_STYLE) as u32;
		let Zoomed = Style & 0x0100_0000u32 != 0;
		let Docked = !Zoomed && is_docked(H, Style, Walk.edge);
		const WS_VISIBLE: u32 = 0x1000_0000;
		const WS_MINIMIZE: u32 = 0x2000_0000;
		if !Zoomed && !Docked && (!Walk.want_open || Style & WS_VISIBLE == 0 || Style & WS_MINIMIZE != 0) {
			return None;
		}
		let mut Cloaked: u32 = 0;
		let IsCloaked = DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut _, 4).is_ok() && Cloaked != 0;
		let mut Pid = 0u32;
		GetWindowThreadProcessId(H, Some(&mut Pid));
		let mut Class = [0u16; 128];
		let N = GetClassNameW(H, &mut Class);
		let Class = String::from_utf16_lossy(&Class[..N.max(0) as usize]);
		let ExStyle = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		Some(WinFacts {
			see_through: see_through(H, ExStyle),
			visible: IsWindowVisible(H).as_bool(),
			minimized: IsIconic(H).as_bool(),
			cloaked: IsCloaked,
			zoomed: Zoomed,
			docked: Docked,
			has_owner: GetWindow(H, GW_OWNER).is_ok_and(|O| !O.is_invalid()),
			ex_style: ExStyle,
			own: Pid == OwnPid,
			shell: super::fullscreen::is_shell_class(&Class),
			on_dock_monitor: MonitorFromWindow(H, MONITOR_DEFAULTTONULL).0 as isize == Monitor,
		})
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_read_finishes_and_a_monitor_that_is_not_there_has_none() {

		let _ = maximized_on(super::super::primary_monitor().map_or(0, |M| M.handle));
		assert!(!maximized_on(0x7fff_fff0));

	}

	#[test]
	fn the_read_for_open_windows_finishes_and_keeps_the_other_answers() {

		let Mon = super::super::primary_monitor().map_or(0, |M| M.handle);
		let Edge = super::super::layout::DockEdge::Bottom;
		let (Found, Zoomed, _open) = band_on_edge_open(Mon, None, Edge, true);
		assert_eq!((Found, Zoomed), band_on_edge(Mon, None, Edge));
		assert_eq!(band_on_edge_open(Mon, None, Edge, false).2, false, "not asked: no answer");
		assert_eq!(band_on_edge_open(0x7fff_fff0, None, Edge, true), (false, false, false));

	}

	#[test]
	fn the_watch_starts_without_waiting_and_stops_quickly() {

		let T = std::time::Instant::now();
		let W = ZoomWatch::start(|| {}).unwrap();
		assert!(T.elapsed() < Duration::from_millis(500), "{:?}", T.elapsed());
		let Stats = W.stats();
		drop(W);
		assert!(T.elapsed() < Duration::from_secs(2));
		assert!(Stats.seen.load(Ordering::Relaxed) >= Stats.windows.load(Ordering::Relaxed));

	}

	#[test]
	fn a_stop_before_the_thread_is_up_is_not_lost() {
		for _ in 0..20 {
			let W = ZoomWatch::start(|| {}).unwrap();
			let shared = W.shared.clone();
			drop(W);
			let T = std::time::Instant::now();
			while shared.thread.load(Ordering::SeqCst) == 0 && T.elapsed() < Duration::from_secs(5) {
				std::thread::sleep(Duration::from_millis(1));
			}
			let T = std::time::Instant::now();
			while Arc::strong_count(&shared) > 1 && T.elapsed() < Duration::from_secs(5) {
				std::thread::sleep(Duration::from_millis(1));
			}
			assert_eq!(Arc::strong_count(&shared), 1, "the hook thread is still running");
		}
	}

	#[test]
	fn a_maximise_and_a_restore_are_news_and_the_pixels_between_are_not() {

		let mut Z = ZoomSet::default();
		assert!(!Z.moved(1, false, 0), "a window that moves about is not news");
		assert!(Z.moved(1, true, 0x11isize), "maximised");
		assert!(!Z.moved(1, true, 0x11isize), "the steps of the animation, the work area's resize");
		assert!(Z.moved(1, false, 0), "restored");
		assert!(!Z.moved(1, false, 0));
		assert!(Z.is_empty());

	}

	#[test]
	fn a_window_that_was_maximised_when_the_watch_started_is_heard_when_it_is_restored() {

		let mut Z = ZoomSet::default();
		Z.seed([(7, 0x11isize), (8, 0x22isize)]);
		assert_eq!(Z.len(), 2);
		assert!(!Z.moved(7, true, 0x11isize), "still maximised: nothing new");
		assert!(Z.moved(7, false, 0), "the restore button: the dock must read again");
		assert!(Z.destroyed(8), "and a seeded window that goes away is heard, too");
		assert!(Z.is_empty());
		let mut Unseeded = ZoomSet::default();
		assert!(!Unseeded.moved(7, false, 0));

	}

	#[test]
	fn a_maximised_window_moved_to_another_monitor_is_news() {

		let mut Z = ZoomSet::default();
		Z.seed([(7, 0x22isize)]);
		assert!(Z.moved(7, true, 0x11isize), "it came to the dock's monitor");
		assert!(!Z.moved(7, true, 0x11isize));
		assert!(Z.moved(7, true, 0x22isize), "and went away from it");
		assert!(!Z.moved(7, true, 0x22isize));

	}

	#[test]
	fn a_handle_that_is_handed_out_again_starts_fresh() {

		let mut Z = ZoomSet::default();
		assert!(Z.moved(5, true, 0x11isize));
		assert!(Z.destroyed(5));
		assert!(!Z.destroyed(5), "a window that was not maximised is not news when it goes");
		assert!(Z.moved(5, true, 0x22isize), "the new window with the old handle");

	}
}

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use fw_core::desktop::cover::activation;
use fw_core::desktop::cover::geometry::{Pos, client_is_whole, cover_rect, min_max, outer_correction, pinned, refused_command, was_overruled};
use fw_core::desktop::cover::zorder::{self, Desktop, Foreground, Neighbour, PosChange, Verdict};
use fw_core::desktop::geom::Rect;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
	DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_CLOAKED, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
	DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::WindowsAndMessaging::{
	CallWindowProcW, DefWindowProcW, EnumWindows, GCL_STYLE, GWL_EXSTYLE, GWL_STYLE, GWLP_WNDPROC, GW_HWNDPREV, GetClassLongPtrW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetPropW, GetShellWindow, GetWindow, GetWindowLongPtrW, GetWindowRect,
	MINMAXINFO, SetPropW, WM_GETMINMAXINFO, WM_NCCALCSIZE,
	HWND_NOTOPMOST, HWND_TOP, IsIconic, IsWindowVisible, SC_CLOSE, SIZE_RESTORED, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetClassLongPtrW, SetWindowLongPtrW, SetWindowPos,
	WINDOWPOS, WM_CLOSE, WM_DPICHANGED, WM_MOUSEACTIVATE, WM_MOVE, WM_NCDESTROY, WM_SIZE, WM_SYSCOMMAND, WM_WINDOWPOSCHANGING, WNDPROC, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
	WS_POPUP,
};

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut _)
}

fn pack_move_lparam(X: i32, Y: i32) -> LPARAM {

	let Lo = (X.clamp(i16::MIN as i32, i16::MAX as i32) as i16 as u16) as usize;
	let Hi = (Y.clamp(i16::MIN as i32, i16::MAX as i32) as i16 as u16) as usize;
	LPARAM(((Hi << 16) | Lo) as isize)

}

fn pack_size_lparam(W: i32, H: i32) -> LPARAM {

	let Lo = (W.clamp(1, u16::MAX as i32) as u16) as usize;
	let Hi = (H.clamp(1, u16::MAX as i32) as u16) as usize;
	LPARAM(((Hi << 16) | Lo) as isize)

}

struct Cover {
	hwnd: isize,
	prev: isize,
	hot: Vec<Rect>,
	known: bool,
	want: Option<Rect>,
	monitor: Rect,
}

const MARK: windows::core::PCWSTR = windows::core::w!("foldwick.DesktopCover");

static OVERRULED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

static COVERS: Mutex<Vec<Cover>> = Mutex::new(Vec::new());

static RAISED: AtomicBool = AtomicBool::new(false);

static RAISED_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

fn covers() -> std::sync::MutexGuard<'static, Vec<Cover>> {
	COVERS.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn has_covers() -> bool {
	!covers().is_empty()
}

pub fn is_cover(Hwnd: isize) -> bool {
	covers().iter().any(|C| C.hwnd == Hwnd)
}

pub fn is_marked_cover(Hwnd: isize) -> bool {
	!unsafe { GetPropW(hwnd_of(Hwnd), MARK) }.is_invalid()
}

pub fn all() -> Vec<isize> {
	covers().iter().map(|C| C.hwnd).collect()
}

pub fn is_raised() -> bool {
	RAISED.load(Ordering::Relaxed)
}

pub fn set_raised(On: bool) {

	RAISED.store(On, Ordering::Relaxed);
	*RAISED_AT.lock().unwrap_or_else(|P| P.into_inner()) = On.then(std::time::Instant::now);

}

fn foreground() -> Option<Foreground> {

	let H = unsafe { GetForegroundWindow() };
	if H.0.is_null() {
		return None;
	}
	let Key = H.0 as isize;
	let mut Class = [0u16; 128];
	let N = unsafe { GetClassNameW(H, &mut Class) };
	let Class = String::from_utf16_lossy(&Class[..N.max(0) as usize]);
	Some(Foreground { ours: is_ours(Key) || is_cover(Key), shell: crate::dock::fullscreen::is_shell_class(&Class), minimized: unsafe { IsIconic(H) }.as_bool() })

}

pub fn set_hot_regions(Hwnd: isize, Rects: &[Rect]) {

	let mut Cs = covers();
	if let Some(C) = Cs.iter_mut().find(|C| C.hwnd == Hwnd)
		&& (!C.known || C.hot != Rects)
	{
		C.hot = Rects.to_vec();
		C.known = true;
	}

}

pub fn is_ours(Hwnd: isize) -> bool {

	use windows::Win32::System::Threading::GetCurrentProcessId;
	use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(hwnd_of(Hwnd), Some(&mut Pid)) };
	Pid != 0 && Pid == unsafe { GetCurrentProcessId() }

}

fn is_topmost(H: HWND) -> bool {
	unsafe { GetWindowLongPtrW(H, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}

fn desktop_anchor() -> Option<isize> {

	if let Some(Host) = super::wallhost::anchor_hwnd() {
		return Some(Host);
	}
	let Shell = unsafe { GetShellWindow() };
	if !Shell.0.is_null() {
		return Some(super::wallhost::explorer_desktop_anchor(Shell.0 as isize));
	}
	None

}

pub fn desktop_view() -> Desktop {

	let Some(Shell) = desktop_anchor() else {
		return Desktop { window: None, above: None };
	};
	let H = hwnd_of(Shell);
	let Above = unsafe { GetWindow(H, GW_HWNDPREV) }.ok().filter(|H| !H.0.is_null()).map(|H| Neighbour { hwnd: H.0 as isize, topmost: is_topmost(H) });
	Desktop { window: Some(Shell), above: Above }

}

unsafe extern "system" fn cover_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Key = Hwnd.0 as isize;
	let Prev = covers().iter().find(|C| C.hwnd == Key).map(|C| C.prev);
	let Some(Prev) = Prev else { return unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) } };
	if crate::stayup::was_minimized(Msg, Wp.0) {
		crate::stayup::bring_back(Key);
	}
	match Msg {
		WM_WINDOWPOSCHANGING => {
			let Pos = Lp.0 as *mut WINDOWPOS;
			if !Pos.is_null() {
				let Pos = unsafe { &mut *Pos };
				let Want = covers().iter().find(|C| C.hwnd == Key).and_then(|C| C.want);
				let Asked = Pos { x: Pos.x, y: Pos.y, cx: Pos.cx, cy: Pos.cy, flags: Pos.flags.0 };
				let Kept = pinned(Asked, Want);
				if Kept != Asked {
					if was_overruled(Asked, Kept) && OVERRULED.fetch_add(1, Ordering::Relaxed) < 12 {
						log::warn!("cover: {Key:#x} was asked to be {}x{} at {},{} (flags {:#x}); kept at {}x{} at {},{}", Asked.cx, Asked.cy, Asked.x, Asked.y, Asked.flags, Kept.cx, Kept.cy, Kept.x, Kept.y);
					}
					(Pos.x, Pos.y, Pos.cx, Pos.cy) = (Kept.x, Kept.y, Kept.cx, Kept.cy);
					Pos.flags = windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(Kept.flags);
				}
				let C = PosChange { me: Key, me_topmost: is_topmost(Hwnd), flags: Pos.flags.0, raised: RAISED.load(Ordering::Relaxed) };
				match zorder::on_pos_changing(&C, &desktop_view()) {
					Verdict::Keep => {}
					Verdict::KeepOrder => Pos.flags = windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(Pos.flags.0 | SWP_NOZORDER.0),
					Verdict::InsertAfter(After) => Pos.hwndInsertAfter = HWND(After as *mut _),
				}
			}
		}
		WM_GETMINMAXINFO => {
			let R = unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(Prev), Hwnd, Msg, Wp, Lp) };
			let Mm = covers().iter().find(|C| C.hwnd == Key).and_then(|C| C.want.map(|W| min_max(W, C.monitor)));
			let Info = Lp.0 as *mut MINMAXINFO;
			if let (Some(Mm), false) = (Mm, Info.is_null()) {
				let Info = unsafe { &mut *Info };
				(Info.ptMaxSize.x, Info.ptMaxSize.y) = Mm.max_size;
				(Info.ptMaxPosition.x, Info.ptMaxPosition.y) = Mm.max_pos;
				(Info.ptMinTrackSize.x, Info.ptMinTrackSize.y) = Mm.min_track;
				(Info.ptMaxTrackSize.x, Info.ptMaxTrackSize.y) = Mm.max_track;
				return LRESULT(0);
			}
			return R;
		}
		WM_NCCALCSIZE if Wp.0 != 0 => return LRESULT(0),
		WM_SYSCOMMAND if refused_command(Wp.0) => {
			log::debug!("cover: {Key:#x} refused system command {:#x}", Wp.0 & 0xFFF0);
			return LRESULT(0);
		}
		WM_MOUSEACTIVATE => {
			let (Hot, Known) = covers().iter().find(|C| C.hwnd == Key).map(|C| (C.hot.clone(), C.known)).unwrap_or_default();
			let mut P = POINT::default();
			let _ = unsafe { GetCursorPos(&mut P) };
			let _ = unsafe { ScreenToClient(Hwnd, &mut P) };
			return LRESULT(activation::on_mouse_activate((P.x, P.y), &Hot, Known).reply());
		}
		WM_DPICHANGED => {
			let PrevProc = unsafe { std::mem::transmute::<isize, WNDPROC>(Prev) };
			let R = unsafe { CallWindowProcW(PrevProc, Hwnd, Msg, Wp, Lp) };
			let Want = covers().iter().find(|C| C.hwnd == Key).and_then(|C| C.want);
			if let Some(Want) = Want {
				unsafe {
					let _ = CallWindowProcW(PrevProc, Hwnd, WM_MOVE, WPARAM(0), pack_move_lparam(Want.left, Want.top));
					let _ = CallWindowProcW(PrevProc, Hwnd, WM_SIZE, WPARAM(SIZE_RESTORED as usize), pack_size_lparam(Want.width(), Want.height()));
				}
			}
			return R;
		}
		WM_CLOSE => return LRESULT(0),
		WM_SYSCOMMAND if (Wp.0 & 0xFFF0) == SC_CLOSE as usize => return LRESULT(0),
		WM_NCDESTROY => {
			covers().retain(|C| C.hwnd != Key);
		}
		_ => {}
	}
	unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(Prev), Hwnd, Msg, Wp, Lp) }

}

pub const COVER_STYLE: u32 = WS_POPUP.0 | WS_CLIPSIBLINGS.0 | WS_CLIPCHILDREN.0;

pub fn cover_ex_style(Ex: u32) -> u32 {
	(Ex | WS_EX_TOOLWINDOW.0) & !WS_EX_APPWINDOW.0 & !WS_EX_NOACTIVATE.0
}

pub fn prepare(Hwnd: isize) -> anyhow::Result<()> {

	let H = hwnd_of(Hwnd);
	if !crate::window::exists(Hwnd) {
		anyhow::bail!("{Hwnd:#x} is not a window");
	}
	if !is_ours(Hwnd) {
		anyhow::bail!("{Hwnd:#x} is not a window of this process");
	}
	unsafe {
		SetWindowLongPtrW(H, GWL_STYLE, COVER_STYLE as isize);
		let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		SetWindowLongPtrW(H, GWL_EXSTYLE, cover_ex_style(Ex) as isize);
		let _ = SetWindowPos(H, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
		let ClassStyle = GetClassLongPtrW(H, GCL_STYLE);
		if ClassStyle & 0x0002_0000usize != 0 {
			SetClassLongPtrW(H, GCL_STYLE, (ClassStyle & !0x0002_0000usize) as isize);
		}
		let Set = |Attr, Value: u32| {
			if let Err(E) = DwmSetWindowAttribute(H, Attr, &Value as *const u32 as *const _, size_of::<u32>() as u32) {
				log::debug!("cover: DWM attribute {Attr:?} not set on {Hwnd:#x}: {E}");
			}
		};
		Set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
		Set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
		Set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0 as u32);
		crate::desktop_peek::track(H);
		if let Err(E) = SetPropW(H, MARK, Some(windows::Win32::Foundation::HANDLE(std::ptr::dangling_mut()))) {
			log::debug!("cover: the window mark was not set on {Hwnd:#x}: {E}");
		}
		if covers().iter().all(|C| C.hwnd != Hwnd) {
			let Old = SetWindowLongPtrW(H, GWLP_WNDPROC, cover_proc as *const () as usize as isize);
			if Old == 0 {
				anyhow::bail!("the window procedure of {Hwnd:#x} could not be replaced");
			}
			covers().push(Cover { hwnd: Hwnd, prev: Old, hot: Vec::new(), known: false, want: None, monitor: Rect::default() });
		}
	}
	Ok(())

}

pub fn place(Hwnd: isize, Monitor: Rect) -> bool {

	if !is_ours(Hwnd) {
		return false;
	}
	let Want = cover_rect(Monitor);
	if let Some(C) = covers().iter_mut().find(|C| C.hwnd == Hwnd) {
		C.want = Some(Want);
		C.monitor = Monitor;
	}
	let IsOk = unsafe { SetWindowPos(hwnd_of(Hwnd), Some(HWND_TOP), Want.left, Want.top, Want.width().max(1), Want.height().max(1), SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW | SWP_FRAMECHANGED).is_ok() };
	if IsOk {
		keep_inside(Hwnd, Want);
		check_client(Hwnd, Want);
	}
	IsOk

}

fn check_client(Hwnd: isize, Want: Rect) {

	use windows::Win32::Foundation::RECT;
	use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
	let mut R = RECT::default();
	if unsafe { GetClientRect(hwnd_of(Hwnd), &mut R) }.is_ok() && !client_is_whole(Want, R.right - R.left, R.bottom - R.top) {
		log::warn!("cover: {Hwnd:#x} has a client area of {}x{}, not {}x{}", R.right - R.left, R.bottom - R.top, Want.width(), Want.height());
	}

}

fn keep_inside(Hwnd: isize, Limit: Rect) {

	use windows::Win32::Foundation::RECT;
	let mut R = RECT::default();
	if unsafe { GetWindowRect(hwnd_of(Hwnd), &mut R) }.is_err() {
		return;
	}
	if let Some(Fix) = outer_correction(Rect::new(R.left, R.top, R.right, R.bottom), Limit) {
		log::warn!("cover: the window came out as {}x{} at {},{}; set to {}x{} so that it is not a full-screen window", R.right - R.left, R.bottom - R.top, R.left, R.top, Fix.width(), Fix.height());
		unsafe {
			let _ = SetWindowPos(hwnd_of(Hwnd), None, Fix.left, Fix.top, Fix.width().max(1), Fix.height().max(1), SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
		}
	}

}

pub fn outer_for_client(Client: Rect, Insets: [i32; 4]) -> Rect {
	Rect::new(Client.left - Insets[0], Client.top - Insets[1], Client.right + Insets[2], Client.bottom + Insets[3])
}

pub fn visible_order() -> Vec<isize> {

	unsafe extern "system" fn each(H: HWND, Lp: LPARAM) -> windows::core::BOOL {

		let Out = unsafe { &mut *(Lp.0 as *mut Vec<isize>) };
		if unsafe { IsWindowVisible(H) }.as_bool() {
			let mut Cloaked = 0u32;
			let Hr = unsafe { DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut _, size_of::<u32>() as u32) };
			if Hr.is_err() || Cloaked == 0 {
				Out.push(H.0 as isize);
			}
		}
		windows::core::BOOL(1)

	}
	let mut V: Vec<isize> = Vec::new();
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut V as *mut Vec<isize> as isize));
	}
	V

}

pub fn reinsert_if_needed() -> bool {

	let Mine = all();
	if Mine.is_empty() {
		return false;
	}
	if RAISED.load(Ordering::Relaxed) {
		let Since = RAISED_AT.lock().unwrap_or_else(|P| P.into_inner()).map_or(u64::MAX, |T| T.elapsed().as_millis() as u64);
		if zorder::raise_ends(foreground(), Since) {
			set_raised(false);
			reinsert_all();
			return true;
		}
		return false;
	}
	let D = desktop_anchor();
	let Order: Vec<isize> = visible_order().into_iter().filter(|H| !super::cornerpatch::is_patch(*H)).collect();
	if zorder::is_in_place(&Order, &Mine, D) {
		return false;
	}
	reinsert_all();
	true

}

pub fn reinsert_all() {

	let Raised = RAISED.load(Ordering::Relaxed);
	if !Raised {
		super::wallhost::sync_zorder(false, None);
	}
	let Mine = all();
	for &H in &Mine {
		unsafe {
			let _ = SetWindowPos(hwnd_of(H), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
		}
	}
	if Raised && !Mine.is_empty() {
		let Order = visible_order();
		let Lowest = Order.iter().rev().copied().find(|H| Mine.contains(H)).or_else(|| Mine.first().copied());
		super::wallhost::sync_zorder(true, Lowest);
	}

}

pub fn activate(Hwnd: isize) {

	if !is_ours(Hwnd) {
		return;
	}
	let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(hwnd_of(Hwnd)) };

}

pub fn make_not_topmost(Hwnd: isize) {

	if !is_ours(Hwnd) {
		return;
	}
	unsafe {
		let _ = SetWindowPos(hwnd_of(Hwnd), Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
	}

}

pub struct ZWatch {
	thread: u32,
}

thread_local! {
	static EVENTS: std::cell::RefCell<Option<std::sync::mpsc::Sender<()>>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn on_event(_: windows::Win32::UI::Accessibility::HWINEVENTHOOK, _event: u32, Hwnd: HWND, IdObject: i32, IdChild: i32, _thread: u32, _time: u32) {

	if IdObject != 0 || IdChild != 0 || Hwnd.is_invalid() {
		return;
	}
	EVENTS.with(|E| {
		if let Some(Tx) = E.borrow().as_ref() {
			let _ = Tx.send(());
		}
	});

}

impl ZWatch {
	pub fn start(OnEventCb: impl Fn() + Send + 'static) -> anyhow::Result<ZWatch> {

		use std::time::Duration;
		use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
		use windows::Win32::UI::WindowsAndMessaging::{
			DispatchMessageW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, GetMessageW, MSG, TranslateMessage, WINEVENT_OUTOFCONTEXT,
		};
		let (Tx, Rx) = std::sync::mpsc::channel::<()>();
		let (ReadyTx, ReadyRx) = std::sync::mpsc::channel::<u32>();
		std::thread::Builder::new().name("fw-cover-zwatch".into()).spawn(move || {
			EVENTS.with(|E| *E.borrow_mut() = Some(Tx));
			let Ranges = [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND)];
			let Hooks: Vec<_> = Ranges
				.iter()
				.map(|&(a, B)| unsafe { SetWinEventHook(a, B, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | windows::Win32::UI::WindowsAndMessaging::WINEVENT_SKIPOWNPROCESS) })
				.collect();
			let _ = ReadyTx.send(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() });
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
			EVENTS.with(|E| *E.borrow_mut() = None);
		})?;
		let Thread = ReadyRx.recv_timeout(Duration::from_secs(5))?;
		std::thread::Builder::new().name("fw-cover-zwatch-coalesce".into()).spawn(move || {
			while Rx.recv().is_ok() {
				let Until = std::time::Instant::now() + Duration::from_millis(40);
				loop {
					let Left = Until.saturating_duration_since(std::time::Instant::now());
					match Rx.recv_timeout(Left) {
						Ok(()) => {}
						Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
						Err(_) => return,
					}
				}
				OnEventCb();
			}
		})?;
		Ok(ZWatch { thread: Thread })

	}
}

impl Drop for ZWatch {
	fn drop(&mut self) {

		use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
		unsafe {
			let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_extended_style_is_a_tool_window_that_may_be_activated_and_has_no_taskbar_button() {

		let Ex = WS_EX_APPWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0 | 0x0020_0000 ;
		let New = cover_ex_style(Ex);
		assert_ne!(New & WS_EX_TOOLWINDOW.0, 0, "not in Alt+Tab, no taskbar button");
		assert_eq!(New & WS_EX_APPWINDOW.0, 0);
		assert_eq!(New & WS_EX_NOACTIVATE.0, 0, "the desktop takes the keyboard");
		assert_ne!(New & 0x0020_0000, 0, "the toolkit's composition style stays");
		assert_eq!(cover_ex_style(New), New, "idempotent");

	}

	#[test]
	fn the_style_is_a_plain_pop_up_with_no_frame_and_no_minimize_box() {

		assert_eq!(COVER_STYLE & 0x00C0_0000, 0, "no caption");
		assert_eq!(COVER_STYLE & 0x0004_0000, 0, "no sizing frame");
		assert_eq!(COVER_STYLE & 0x0002_0000, 0, "no minimize box: Show Desktop leaves it alone");
		assert_ne!(COVER_STYLE & WS_POPUP.0, 0);

	}

	#[test]
	fn a_window_with_the_mark_is_a_marked_cover_of_any_process_and_one_without_is_not() {

		use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE};
		let H = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), windows::core::w!("STATIC"), windows::core::w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) }.expect("a message-only window");
		let Key = H.0 as isize;
		assert!(!is_marked_cover(Key), "no mark yet");
		unsafe { SetPropW(H, MARK, Some(windows::Win32::Foundation::HANDLE(std::ptr::dangling_mut()))) }.expect("set the mark");
		assert!(is_marked_cover(Key), "the mark is what another process reads");
		assert!(!is_cover(Key), "and it is not one of this process's own covers");
		unsafe { DestroyWindow(H) }.expect("destroy the test window");

	}

	#[test]
	fn a_non_window_is_an_error_and_a_non_cover_is_not_known() {

		assert!(prepare(0).is_err());
		assert!(!is_ours(0), "no window is ours");
		assert!(!is_cover(0x1234));
		assert!(!place(0, Rect::new(0, 0, 100, 100)));
		assert!(!reinsert_if_needed());
		set_hot_regions(0x1234, &[Rect::new(0, 0, 1, 1)]);

	}

	#[test]
	fn this_layer_calls_nothing_that_could_change_or_message_a_foreign_window() {

		let Src = include_str!("cover.rs");
		let Code = &Src[..Src.find("#[cfg(test)]").expect("the tests follow the code")];
		for Forbidden in [
			"SendMessage", "PostMessage", "SendNotifyMessage", "ShowWindow", "DestroyWindow", "CloseWindow", "SetParent", "BringWindowToTop", "SetShellWindow", "SetTaskmanWindow",
			"RegisterShellHook", "RegisterHotKey", "SetWindowsHookEx", "TerminateProcess", "RegSetValue", "RegCreateKey", "RegDeleteValue", "SPI_SET", "SystemParametersInfo", "ABM_",
			"exclude_from_capture", "SetWindowDisplayAffinity", "WDA_EXCLUDEFROMCAPTURE",
		] {
			assert!(!Code.contains(Forbidden), "cover.rs must not call {Forbidden}");
		}
		let Acting = ["fn prepare(", "fn place(", "fn make_not_topmost(", "fn activate("];
		for F in Acting {
			let At = Code.find(F).unwrap_or_else(|| panic!("{F} exists"));
			let Body = &Code[At..];
			let FirstLines = &Body[..Body.len().min(600)];
			assert!(FirstLines.contains("is_ours(Hwnd)"), "{F} checks that the window is ours before it acts");
		}
		assert_eq!(Code.matches("SetForegroundWindow").count(), 1);

	}

	#[test]
	fn the_real_z_order_can_be_read() {

		let Order = visible_order();
		assert!(!Order.is_empty());
		let _ = desktop_view();

	}

	#[test]
	fn move_and_size_lparams_round_trip_signed_and_unsigned_coordinates() {

		for (X, Y) in [(0, 0), (2560, 0), (-1920, -720), (3840, -1080)] {
			let Lp = pack_move_lparam(X, Y);
			let GotX = (Lp.0 & 0xFFFF) as i16 as i32;
			let GotY = ((Lp.0 >> 16) & 0xFFFF) as i16 as i32;
			assert_eq!((GotX, GotY), (X, Y));
		}
		for (W, H) in [(1920, 1079), (3840, 2159), (0, -5)] {
			let Lp = pack_size_lparam(W, H);
			let GotW = (Lp.0 & 0xFFFF) as u16 as i32;
			let GotH = ((Lp.0 >> 16) & 0xFFFF) as u16 as i32;
			assert_eq!((GotW, GotH), (W.max(1), H.max(1)));
		}

	}
}

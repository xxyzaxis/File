use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU64, Ordering};
use std::time::Duration;

use fw_core::desktop::geom::Rect;
use windows::Win32::Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumChildWindows, FindWindowExW, GetClassNameW, GetMessageW,
	GetShellWindow, GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, GWL_EXSTYLE, HWND_BOTTOM,
	HWND_TOP, IsWindow, IsWindowVisible, MA_NOACTIVATE, MSG, PostMessageW, PostQuitMessage, RegisterClassExW,
	SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SMTO_ABORTIFHUNG, SMTO_BLOCK,
	SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageTimeoutW,
	SetWindowPos, TranslateMessage, UnregisterClassW, WINDOW_EX_STYLE, WINDOW_STYLE, WINDOWPOS, WM_APP, WM_CLOSE,
	WM_DISPLAYCHANGE, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_WINDOWPOSCHANGING, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN,
	WS_CLIPSIBLINGS, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{BOOL, PCWSTR, w};

pub const WIN11_24H2_BUILD: u32 = 26_100;

pub const WM_SPAWN_WORKER: u32 = 0x052C;

const WM_FW_SYNC_ZORDER: u32 = WM_APP + 1;
const WM_FW_SYNC_GEOM: u32 = WM_APP + 2;
const WM_FW_SHUTDOWN: u32 = WM_APP + 3;

const CLASS_PROGMAN: PCWSTR = w!("Progman");
const CLASS_WORKERW: PCWSTR = w!("WorkerW");
const CLASS_DEFVIEW: PCWSTR = w!("SHELLDLL_DefView");
const CLASS_LISTVIEW: PCWSTR = w!("SysListView32");
const TITLE_PROGMAN: PCWSTR = w!("Program Manager");
const TITLE_LISTVIEW: PCWSTR = w!("FolderView");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostLayout {
	ChildWorkerW,
	SiblingWorkerW,
}

impl HostLayout {
	fn code(self) -> u8 {
		match self {
			HostLayout::SiblingWorkerW => 0,
			HostLayout::ChildWorkerW => 1,
		}
	}

	fn from_code(C: u8) -> HostLayout {
		if C == 1 { HostLayout::ChildWorkerW } else { HostLayout::SiblingWorkerW }
	}
}

pub fn parse_build_number(Build: &str) -> Option<u32> {
	Build.trim().split('.').next()?.parse::<u32>().ok()
}

pub fn layout_for_build(Build: Option<u32>) -> HostLayout {
	match Build {
		Some(B) if B >= WIN11_24H2_BUILD => HostLayout::ChildWorkerW,
		_ => HostLayout::SiblingWorkerW,
	}
}

pub fn should_run(Enabled: bool, HasShellWindow: bool, ForeignProgman: bool) -> bool {
	Enabled && !HasShellWindow && !ForeignProgman
}

pub fn progman_ex_style() -> u32 {
	WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_NOREDIRECTIONBITMAP.0
}

pub fn worker_sibling_ex_style() -> u32 {
	WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0
}

pub fn worker_rect(Layout: HostLayout, VirtualScreen: Rect) -> Rect {
	match Layout {
		HostLayout::ChildWorkerW => Rect::new(0, 0, VirtualScreen.width(), VirtualScreen.height()),
		HostLayout::SiblingWorkerW => VirtualScreen,
	}
}

pub fn is_shell_app_runtime(Program: &str) -> bool {
	Program.eq_ignore_ascii_case("ShellAppRuntime.exe")
}

pub fn insert_above_floor(FloorPrev: Option<(isize, bool)>, Me: isize) -> Option<isize> {
	match FloorPrev {
		None => Some(HWND_TOP.0 as isize),
		Some((Prev, false)) if Prev == Me => None,
		Some((_, true)) => Some(HWND_TOP.0 as isize),
		Some((Prev, false)) => Some(Prev),
	}
}

pub fn z_target_progman(
	Raised: bool,
	LowestCover: Option<isize>,
	BelowExists: bool,
	BelowPrev: Option<(isize, bool)>,
	Me: isize,
) -> Option<isize> {

	if Raised && let Some(Cover) = LowestCover {
		return Some(Cover);
	}
	if BelowExists {
		return insert_above_floor(BelowPrev, Me);
	}
	Some(HWND_BOTTOM.0 as isize)

}

pub fn z_target_sibling_worker(
	Raised: bool,
	Progman: Option<isize>,
	FloorExists: bool,
	FloorPrev: Option<(isize, bool)>,
	Me: isize,
) -> Option<isize> {

	if Raised && let Some(P) = Progman {
		return Some(P);
	}
	if FloorExists {
		return insert_above_floor(FloorPrev, Me);
	}
	Some(HWND_BOTTOM.0 as isize)

}

pub fn z_target_icons(Raised: bool, LowestCover: Option<isize>, ProgmanPrev: Option<(isize, bool)>, Me: isize) -> Option<isize> {

	if Raised && let Some(Cover) = LowestCover {
		return Some(Cover);
	}
	insert_above_floor(ProgmanPrev, Me)

}

pub fn monitor_has_live_wallpaper(Monitor: Rect, ChildRects: &[Rect]) -> bool {

	let MonArea = i64::from(Monitor.width().max(0)) * i64::from(Monitor.height().max(0));
	if MonArea <= 0 {
		return false;
	}
	ChildRects.iter().any(|R| {
		let Il = Monitor.left.max(R.left);
		let It = Monitor.top.max(R.top);
		let Ir = Monitor.right.min(R.right);
		let Ib = Monitor.bottom.min(R.bottom);
		let Overlap = i64::from((Ir - Il).max(0)) * i64::from((Ib - It).max(0));
		Overlap * 2 >= MonArea
	})

}

static PROGMAN_HWND: AtomicIsize = AtomicIsize::new(0);
static WORKER_HWND: AtomicIsize = AtomicIsize::new(0);
static ICONS_HWND: AtomicIsize = AtomicIsize::new(0);
static DEFVIEW_HWND: AtomicIsize = AtomicIsize::new(0);
static SPAWN_EPOCH: AtomicU64 = AtomicU64::new(0);
static FLOOR_HWND: AtomicIsize = AtomicIsize::new(0);
static LAYOUT_CODE: AtomicU8 = AtomicU8::new(0);
static RAISED: AtomicBool = AtomicBool::new(false);
static RAISED_AFTER: AtomicIsize = AtomicIsize::new(0);

struct HostHandle {
	join: Option<std::thread::JoinHandle<()>>,
}

static HOST: Mutex<Option<HostHandle>> = Mutex::new(None);

fn host_lock() -> std::sync::MutexGuard<'static, Option<HostHandle>> {
	HOST.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn anchor_hwnd() -> Option<isize> {

	let H = PROGMAN_HWND.load(Ordering::Acquire);
	(H != 0).then_some(H)

}

pub fn is_running() -> bool {
	anchor_hwnd().is_some()
}

pub fn spawn_epoch() -> u64 {
	SPAWN_EPOCH.load(Ordering::Acquire)
}

pub fn active_wallpaper_rects() -> Vec<Rect> {

	if is_running() {
		let mut Out = Vec::new();
		let W = WORKER_HWND.load(Ordering::Acquire);
		if W != 0 {
			let Wh = HWND(W as *mut _);
			if unsafe { IsWindow(Some(Wh)) }.as_bool() {
				collect_visible_child_rects(Wh, &mut Out);
			}
		}
		let P = PROGMAN_HWND.load(Ordering::Acquire);
		if P != 0 && Out.is_empty() {
			let Ph = HWND(P as *mut _);
			if unsafe { IsWindow(Some(Ph)) }.as_bool() {
				collect_visible_child_rects(Ph, &mut Out);
			}
		}
		return Out;
	}
	let mut Out = Vec::new();
	if let Some(Worker) = explorer_worker_hwnd() {
		collect_visible_child_rects(Worker, &mut Out);
	}
	if Out.is_empty() {
		let Shell = unsafe { GetShellWindow() };
		if !Shell.0.is_null() && !is_shell_app_runtime(&crate::shellhost::mode::owner_of(Shell.0 as isize).program) {
			collect_visible_child_rects(Shell, &mut Out);
		}
	}
	Out

}

pub fn describe_attached() -> Vec<String> {

	use windows::Win32::UI::WindowsAndMessaging::{GA_PARENT, GWL_STYLE, GetAncestor};
	struct Ctx {
		my_pid: u32,
		seen: Vec<isize>,
		out: Vec<String>,
	}
	unsafe extern "system" fn each(H: HWND, Lp: LPARAM) -> BOOL {

		let ctx = unsafe { &mut *(Lp.0 as *mut Ctx) };
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
		if Pid == ctx.my_pid || ctx.seen.contains(&(H.0 as isize)) || ctx.out.len() >= 12 {
			return BOOL(1);
		}
		ctx.seen.push(H.0 as isize);
		let Own = crate::shellhost::mode::owner_of(H.0 as isize);
		let Parent = unsafe { GetAncestor(H, GA_PARENT) };
		let ParentClass = crate::shellhost::mode::owner_of(Parent.0 as isize).class;
		let mut R = RECT::default();
		let _ = unsafe { GetWindowRect(H, &mut R) };
		let Style = unsafe { GetWindowLongPtrW(H, GWL_STYLE) } as u32;
		let Ex = unsafe { GetWindowLongPtrW(H, GWL_EXSTYLE) } as u32;
		let Shown = unsafe { IsWindowVisible(H) }.as_bool();
		ctx.out.push(format!(
			"{} of {} in {ParentClass}: style {Style:#x} ex {Ex:#x}, {},{} {}x{}, {}",
			Own.class,
			Own.program,
			R.left,
			R.top,
			R.right - R.left,
			R.bottom - R.top,
			if Shown { "shown" } else { "hidden" }
		));
		BOOL(1)

	}
	let mut ctx = Ctx { my_pid: unsafe { GetCurrentProcessId() }, seen: Vec::new(), out: Vec::new() };
	let (Parents, Host) = if is_running() {
		let Layout = HostLayout::from_code(LAYOUT_CODE.load(Ordering::Acquire));
		(vec![PROGMAN_HWND.load(Ordering::Acquire), WORKER_HWND.load(Ordering::Acquire)], format!("our host ({Layout:?})"))
	} else {
		let Shell = unsafe { GetShellWindow() };
		(vec![Shell.0 as isize, explorer_worker_hwnd().map_or(0, |w| w.0 as isize)], "Explorer's desktop".to_string())
	};
	ctx.out.push(Host);
	for P in Parents {
		let Ph = HWND(P as *mut _);
		if P != 0 && unsafe { IsWindow(Some(Ph)) }.as_bool() {
			unsafe {
				let _ = EnumChildWindows(Some(Ph), Some(each), LPARAM(&mut ctx as *mut Ctx as isize));
			}
		}
	}
	ctx.out

}

fn explorer_worker_hwnd() -> Option<HWND> {

	let Shell = unsafe { GetShellWindow() };
	if Shell.0.is_null() {
		return None;
	}
	let Owner = crate::shellhost::mode::owner_of(Shell.0 as isize);
	if is_shell_app_runtime(&Owner.program) {
		return None;
	}
	if let Ok(ChildW) = unsafe { FindWindowExW(Some(Shell), None, CLASS_WORKERW, PCWSTR::null()) } && !ChildW.0.is_null() {
		return Some(ChildW);
	}
	let Anchor = HWND(explorer_desktop_anchor(Shell.0 as isize) as *mut _);
	unsafe { FindWindowExW(None, Some(Anchor), CLASS_WORKERW, PCWSTR::null()) }
		.ok()
		.filter(|H| !H.0.is_null())

}

fn collect_visible_child_rects(Parent: HWND, Out: &mut Vec<Rect>) {

	struct Ctx<'a> {
		my_pid: u32,
		parent_pid: u32,
		out: &'a mut Vec<Rect>,
	}
	unsafe extern "system" fn each(H: HWND, Lp: LPARAM) -> BOOL {

		let ctx = unsafe { &mut *(Lp.0 as *mut Ctx<'_>) };
		if !unsafe { IsWindowVisible(H) }.as_bool() {
			return BOOL(1);
		}
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
		if Pid == ctx.my_pid || (ctx.parent_pid != 0 && Pid == ctx.parent_pid) {
			return BOOL(1);
		}
		let mut Class = [0u16; 64];
		let N = unsafe { GetClassNameW(H, &mut Class) };
		let Cls = String::from_utf16_lossy(&Class[..N.max(0) as usize]);
		if Cls == "SHELLDLL_DefView" || Cls == "SysListView32" {
			return BOOL(1);
		}
		let mut R = RECT::default();
		if unsafe { GetWindowRect(H, &mut R) }.is_ok() && R.right > R.left && R.bottom > R.top {
			ctx.out.push(Rect::new(R.left, R.top, R.right, R.bottom));
		}
		BOOL(1)

	}
	let mut ParentPid = 0u32;
	unsafe { GetWindowThreadProcessId(Parent, Some(&mut ParentPid)) };
	let mut ctx = Ctx { my_pid: unsafe { GetCurrentProcessId() }, parent_pid: ParentPid, out: Out };
	unsafe {
		let _ = EnumChildWindows(Some(Parent), Some(each), LPARAM(&mut ctx as *mut Ctx<'_> as isize));
	}

}

pub fn explorer_desktop_anchor(ShellHwnd: isize) -> isize {

	let Shell = HWND(ShellHwnd as *mut _);
	if has_child_defview(Shell) {
		return ShellHwnd;
	}
	let mut After: Option<HWND> = None;
	for _ in 0..64 {
		let Ok(W) = (unsafe { FindWindowExW(None, After, CLASS_WORKERW, PCWSTR::null()) }) else {
			break;
		};
		if W.0.is_null() {
			break;
		}
		if unsafe { IsWindowVisible(W) }.as_bool() && has_child_defview(W) {
			return W.0 as isize;
		}
		After = Some(W);
	}
	ShellHwnd

}

fn has_child_defview(Parent: HWND) -> bool {
	unsafe { FindWindowExW(Some(Parent), None, CLASS_DEFVIEW, PCWSTR::null()) }.is_ok_and(|H| !H.0.is_null())
}

struct ProgmanScan {
	blocking: Option<(isize, u32, bool, String)>,
	shell_app_runtime: Option<isize>,
}

fn scan_other_progmans() -> ProgmanScan {

	let MyPid = unsafe { GetCurrentProcessId() };
	let mut After: Option<HWND> = None;
	let mut Out = ProgmanScan { blocking: None, shell_app_runtime: None };
	for _ in 0..32 {
		let Ok(W) = (unsafe { FindWindowExW(None, After, CLASS_PROGMAN, PCWSTR::null()) }) else {
			break;
		};
		if W.0.is_null() {
			break;
		}
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(W, Some(&mut Pid)) };
		if Pid != 0 && Pid != MyPid {
			let Owner = crate::shellhost::mode::owner_of(W.0 as isize);
			if is_shell_app_runtime(&Owner.program) {
				if Out.shell_app_runtime.is_none() {
					Out.shell_app_runtime = Some(W.0 as isize);
				}
			} else {
				let Visible = unsafe { IsWindowVisible(W) }.as_bool();
				Out.blocking = Some((W.0 as isize, Pid, Visible, Owner.program));
				break;
			}
		}
		After = Some(W);
	}
	Out

}

pub fn sync(Enabled: bool) -> bool {

	let HasShell = crate::shellhost::appcmd::shell_now() != crate::shellhost::appcmd::Shell::Nobody;
	let Scan = scan_other_progmans();
	let NewFloor = Scan.shell_app_runtime.unwrap_or(0);
	let PrevFloor = FLOOR_HWND.swap(NewFloor, Ordering::AcqRel);
	let Want = should_run(Enabled, HasShell, Scan.blocking.is_some());
	let Was = is_running();
	if Want {
		ensure_started();
		if Was && NewFloor != 0 && NewFloor != PrevFloor {
			let Raised = RAISED.load(Ordering::Acquire);
			let After = RAISED_AFTER.load(Ordering::Acquire);
			sync_zorder(Raised, (After != 0).then_some(After));
		}
	} else {
		if Enabled && !HasShell && let Some((Hwnd, Pid, Visible, Prog)) = Scan.blocking {
			log::warn!("wallhost: skipping shell-mode host: foreign Progman {Hwnd:#x} owned by {Prog} (pid {Pid}, visible={Visible})");
		}
		stop();
	}
	is_running() != Was

}

pub fn stop() {

	let Handle = host_lock().take();
	let H = PROGMAN_HWND.swap(0, Ordering::AcqRel);
	WORKER_HWND.store(0, Ordering::Release);
	FLOOR_HWND.store(0, Ordering::Release);
	RAISED.store(false, Ordering::Release);
	RAISED_AFTER.store(0, Ordering::Release);
	if H != 0 {
		let _ = unsafe { PostMessageW(Some(HWND(H as *mut _)), WM_FW_SHUTDOWN, WPARAM(0), LPARAM(0)) };
	}
	if let Some(mut Hh) = Handle && let Some(Join) = Hh.join.take() {
		let _ = Join.join();
	}

}

pub fn sync_zorder(Raised: bool, LowestCover: Option<isize>) {

	RAISED.store(Raised, Ordering::Release);
	RAISED_AFTER.store(LowestCover.unwrap_or(0), Ordering::Release);
	let H = PROGMAN_HWND.load(Ordering::Acquire);
	if H == 0 {
		return;
	}
	let Hwnd = HWND(H as *mut _);
	if !Raised {
		let _ = unsafe { SendMessageTimeoutW(Hwnd, WM_FW_SYNC_ZORDER, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 100, None) };
	} else {
		let _ = unsafe { PostMessageW(Some(Hwnd), WM_FW_SYNC_ZORDER, WPARAM(0), LPARAM(0)) };
	}

}

pub fn sync_geometry() {

	let H = PROGMAN_HWND.load(Ordering::Acquire);
	if H != 0 {
		let _ = unsafe { PostMessageW(Some(HWND(H as *mut _)), WM_FW_SYNC_GEOM, WPARAM(0), LPARAM(0)) };
	}

}

fn ensure_started() {

	let mut G = host_lock();
	if G.is_some() && is_running() {
		return;
	}
	if let Some(mut Stale) = G.take() && let Some(Join) = Stale.join.take() {
		let _ = Join.join();
	}
	let Build = fw_shellguard::winro::build().and_then(|S| parse_build_number(&S));
	let Layout = layout_for_build(Build);
	LAYOUT_CODE.store(Layout.code(), Ordering::Release);

	let (ReadyTx, ReadyRx) = std::sync::mpsc::channel::<Result<isize, String>>();
	let Spawned = std::thread::Builder::new().name("fw-wallhost".into()).spawn(move || {
		run_thread(Layout, ReadyTx);
	});
	match Spawned {
		Ok(Join) => match ReadyRx.recv_timeout(Duration::from_secs(2)) {
			Ok(Ok(Hwnd)) => {
				log::info!("wallhost: started ({Layout:?}, build {Build:?}, progman {Hwnd:#x})");
				*G = Some(HostHandle { join: Some(Join) });
			}
			Ok(Err(Why)) => {
				log::warn!("wallhost: could not start: {Why}");
				let _ = Join.join();
			}
			Err(E) => {
				log::warn!("wallhost: timed out waiting for startup: {E}");
				*G = Some(HostHandle { join: Some(Join) });
			}
		},
		Err(E) => {
			log::warn!("wallhost: could not spawn thread: {E}");
		}
	}

}

fn virtual_screen() -> Rect {
	unsafe {
		let X = GetSystemMetrics(SM_XVIRTUALSCREEN);
		let Y = GetSystemMetrics(SM_YVIRTUALSCREEN);
		let W = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1) as u32;
		let H = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) as u32;
		Rect::from_size(X, Y, W, H)
	}
}

unsafe extern "system" fn def_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
}

fn current_hinstance() -> HINSTANCE {
	unsafe { GetModuleHandleW(None).map(|M| HINSTANCE(M.0)).unwrap_or_default() }
}

unsafe fn register_class(Hinst: HINSTANCE, Name: PCWSTR, Proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) -> Result<(), String> {

	let Wc = WNDCLASSEXW {
		cbSize: size_of::<WNDCLASSEXW>() as u32,
		lpfnWndProc: Some(Proc),
		hInstance: Hinst,
		lpszClassName: Name,
		..Default::default()
	};
	let Atom = unsafe { RegisterClassExW(&Wc) };
	if Atom == 0 {
		let Failure = unsafe { GetLastError() };
		if Failure != ERROR_CLASS_ALREADY_EXISTS {
			return Err(format!("RegisterClassExW failed ({Failure:?})"));
		}
	}
	Ok(())

}

fn make_defview(Parent: HWND, Hinst: HINSTANCE) {

	let Defview = unsafe {
		CreateWindowExW(
			WINDOW_EX_STYLE(0),
			CLASS_DEFVIEW,
			PCWSTR::null(),
			WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
			0,
			0,
			0,
			0,
			Some(Parent),
			None,
			Some(Hinst),
			None,
		)
	};
	if let Ok(Dv) = Defview && !Dv.0.is_null() {
		DEFVIEW_HWND.store(Dv.0 as isize, Ordering::Release);
		let Lv = unsafe {
			CreateWindowExW(
				WINDOW_EX_STYLE(0),
				CLASS_LISTVIEW,
				TITLE_LISTVIEW,
				WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
				0,
				0,
				0,
				0,
				Some(Dv),
				None,
				Some(Hinst),
				None,
			)
		};
		if Lv.is_err() {
			let _ = unsafe { register_class(Hinst, CLASS_LISTVIEW, def_proc) };
			let _ = unsafe {
				CreateWindowExW(
					WINDOW_EX_STYLE(0),
					CLASS_LISTVIEW,
					TITLE_LISTVIEW,
					WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0),
					0,
					0,
					0,
					0,
					Some(Dv),
					None,
					Some(Hinst),
					None,
				)
			};
		}
	}

}

fn run_thread(Layout: HostLayout, ReadyTx: std::sync::mpsc::Sender<Result<isize, String>>) {

	unsafe {
		let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
	}
	let Hinst = current_hinstance();
	if let Err(E) = unsafe {
		register_class(Hinst, CLASS_PROGMAN, progman_proc)
			.and_then(|()| register_class(Hinst, CLASS_WORKERW, worker_proc))
			.and_then(|()| register_class(Hinst, CLASS_DEFVIEW, def_proc))
	} {
		let _ = ReadyTx.send(Err(E));
		return;
	}

	let Vs = virtual_screen();
	let Progman = unsafe {
		CreateWindowExW(
			WINDOW_EX_STYLE(progman_ex_style()),
			CLASS_PROGMAN,
			TITLE_PROGMAN,
			WINDOW_STYLE(WS_POPUP.0 | WS_CLIPSIBLINGS.0 | WS_CLIPCHILDREN.0),
			Vs.left,
			Vs.top,
			Vs.width().max(1),
			Vs.height().max(1),
			None,
			None,
			Some(Hinst),
			None,
		)
	};
	let Progman = match Progman {
		Ok(H) if !H.0.is_null() => H,
		Ok(_) => {
			let _ = ReadyTx.send(Err("CreateWindowExW(Progman) returned null".into()));
			return;
		}
		Err(E) => {
			let _ = ReadyTx.send(Err(format!("CreateWindowExW(Progman): {E}")));
			return;
		}
	};

	make_defview(Progman, Hinst);

	PROGMAN_HWND.store(Progman.0 as isize, Ordering::Release);
	unsafe {
		let _ = SetWindowPos(Progman, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
	}
	let _ = ReadyTx.send(Ok(Progman.0 as isize));
	#[cfg(not(test))]
	let _ = std::thread::Builder::new().name("fw-wallhost-announce".into()).spawn(announce_desktop_ready);

	let mut Msg = MSG::default();
	loop {
		let R = unsafe { GetMessageW(&mut Msg, None, 0, 0) };
		if R.0 <= 0 {
			break;
		}
		unsafe {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	}

	PROGMAN_HWND.store(0, Ordering::Release);
	let W = WORKER_HWND.swap(0, Ordering::AcqRel);
	destroy_icons();
	unsafe {
		if Layout == HostLayout::SiblingWorkerW && W != 0 && IsWindow(Some(HWND(W as *mut _))).as_bool() {
			let _ = DestroyWindow(HWND(W as *mut _));
		}
		if IsWindow(Some(Progman)).as_bool() {
			let _ = DestroyWindow(Progman);
		}
		let _ = UnregisterClassW(CLASS_DEFVIEW, Some(Hinst));
		let _ = UnregisterClassW(CLASS_WORKERW, Some(Hinst));
		let _ = UnregisterClassW(CLASS_PROGMAN, Some(Hinst));
	}
	log::info!("wallhost: stopped");

}

#[cfg(not(test))]
fn announce_desktop_ready() {

	use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, HWND_MESSAGE, RegisterWindowMessageW, SendNotifyMessageW};
	let Tc = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
	if Tc == 0 {
		return;
	}
	unsafe {
		let _ = SendNotifyMessageW(HWND_BROADCAST, Tc, WPARAM(0), LPARAM(0));
	}
	let MyPid = unsafe { GetCurrentProcessId() };
	let mut After: Option<HWND> = None;
	for _ in 0..4096 {
		let Ok(H) = (unsafe { FindWindowExW(Some(HWND_MESSAGE), After, PCWSTR::null(), PCWSTR::null()) }) else {
			break;
		};
		if H.0.is_null() {
			break;
		}
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
		if Pid != 0 && Pid != MyPid {
			let _ = unsafe { SendNotifyMessageW(H, Tc, WPARAM(0), LPARAM(0)) };
		}
		After = Some(H);
	}

}

fn ensure_worker(Progman: HWND, Layout: HostLayout) {

	SPAWN_EPOCH.fetch_add(1, Ordering::AcqRel);
	let Existing = WORKER_HWND.load(Ordering::Acquire);
	if Existing != 0 && unsafe { IsWindow(Some(HWND(Existing as *mut _))) }.as_bool() {
		ensure_icons(Progman, Layout);
		apply_geometry(Layout);
		apply_zorder(Layout);
		return;
	}
	let Hinst = current_hinstance();
	let Wr = worker_rect(Layout, virtual_screen());
	let Created = match Layout {
		HostLayout::ChildWorkerW => unsafe {
			CreateWindowExW(
				WINDOW_EX_STYLE(0),
				CLASS_WORKERW,
				PCWSTR::null(),
				WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_CLIPSIBLINGS.0 | WS_CLIPCHILDREN.0),
				Wr.left,
				Wr.top,
				Wr.width().max(1),
				Wr.height().max(1),
				Some(Progman),
				None,
				Some(Hinst),
				None,
			)
		},
		HostLayout::SiblingWorkerW => unsafe {
			CreateWindowExW(
				WINDOW_EX_STYLE(worker_sibling_ex_style()),
				CLASS_WORKERW,
				PCWSTR::null(),
				WINDOW_STYLE(WS_POPUP.0 | WS_CLIPSIBLINGS.0 | WS_CLIPCHILDREN.0),
				Wr.left,
				Wr.top,
				Wr.width().max(1),
				Wr.height().max(1),
				None,
				None,
				Some(Hinst),
				None,
			)
		},
	};
	let Ok(Worker) = Created else {
		log::warn!("wallhost: failed to create WorkerW ({Layout:?})");
		return;
	};
	if Worker.0.is_null() {
		return;
	}
	WORKER_HWND.store(Worker.0 as isize, Ordering::Release);
	match Layout {
		HostLayout::ChildWorkerW => unsafe {
			let _ = SetWindowPos(Worker, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
		},
		HostLayout::SiblingWorkerW => unsafe {
			let _ = SetWindowPos(Worker, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
			ensure_icons(Progman, Layout);
			apply_zorder(Layout);
		},
	}
	log::info!("wallhost: spawned WorkerW {:#x} ({Layout:?}, {}x{})", Worker.0 as isize, Wr.width(), Wr.height());

}

fn ensure_icons(Progman: HWND, Layout: HostLayout) {

	if Layout != HostLayout::SiblingWorkerW {
		return;
	}
	let Existing = ICONS_HWND.load(Ordering::Acquire);
	if Existing != 0 && unsafe { IsWindow(Some(HWND(Existing as *mut _))) }.as_bool() {
		return;
	}
	let Vs = virtual_screen();
	let Created = unsafe {
		CreateWindowExW(
			WINDOW_EX_STYLE(progman_ex_style()),
			CLASS_WORKERW,
			PCWSTR::null(),
			WINDOW_STYLE(WS_POPUP.0 | WS_CLIPSIBLINGS.0 | WS_CLIPCHILDREN.0),
			Vs.left,
			Vs.top,
			Vs.width().max(1),
			Vs.height().max(1),
			None,
			None,
			Some(current_hinstance()),
			None,
		)
	};
	let Ok(Icons) = Created else {
		log::warn!("wallhost: failed to create the WorkerW for SHELLDLL_DefView");
		return;
	};
	if Icons.0.is_null() {
		return;
	}
	ICONS_HWND.store(Icons.0 as isize, Ordering::Release);
	let Old = DEFVIEW_HWND.swap(0, Ordering::AcqRel);
	make_defview(Icons, current_hinstance());
	unsafe {
		if Old != 0 && IsWindow(Some(HWND(Old as *mut _))).as_bool() {
			let _ = DestroyWindow(HWND(Old as *mut _));
		}
		let _ = SetWindowPos(Icons, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
	}
	log::info!("wallhost: SHELLDLL_DefView is in WorkerW {:#x} now, above Progman {:#x}", Icons.0 as isize, Progman.0 as isize);

}

fn destroy_icons() {

	let I = ICONS_HWND.swap(0, Ordering::AcqRel);
	DEFVIEW_HWND.store(0, Ordering::Release);
	if I != 0 && unsafe { IsWindow(Some(HWND(I as *mut _))) }.as_bool() {
		unsafe {
			let _ = DestroyWindow(HWND(I as *mut _));
		}
	}

}

fn live_icons() -> Option<isize> {

	let I = ICONS_HWND.load(Ordering::Acquire);
	(I != 0 && unsafe { IsWindow(Some(HWND(I as *mut _))) }.as_bool()).then_some(I)

}

fn apply_geometry(Layout: HostLayout) {

	let Vs = virtual_screen();
	let P = PROGMAN_HWND.load(Ordering::Acquire);
	if P != 0 {
		unsafe {
			let _ = SetWindowPos(
				HWND(P as *mut _),
				None,
				Vs.left,
				Vs.top,
				Vs.width().max(1),
				Vs.height().max(1),
				SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
			);
		}
	}
	if let Some(I) = live_icons() {
		unsafe {
			let _ = SetWindowPos(HWND(I as *mut _), None, Vs.left, Vs.top, Vs.width().max(1), Vs.height().max(1), SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
		}
	}
	let W = WORKER_HWND.load(Ordering::Acquire);
	if W != 0 {
		let Wr = worker_rect(Layout, Vs);
		unsafe {
			let _ = SetWindowPos(
				HWND(W as *mut _),
				None,
				Wr.left,
				Wr.top,
				Wr.width().max(1),
				Wr.height().max(1),
				SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
			);
		}
	}

}

fn live_floor() -> Option<isize> {

	let F = FLOOR_HWND.load(Ordering::Acquire);
	(F != 0 && unsafe { IsWindow(Some(HWND(F as *mut _))) }.as_bool()).then_some(F)

}

fn prev_of(Target: isize) -> Option<(isize, bool)> {

	let Prev = unsafe { GetWindow(HWND(Target as *mut _), windows::Win32::UI::WindowsAndMessaging::GW_HWNDPREV) }
		.ok()
		.filter(|H| !H.0.is_null())?;
	let Topmost = unsafe { GetWindowLongPtrW(Prev, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 };
	Some((Prev.0 as isize, Topmost))

}

fn apply_zorder(Layout: HostLayout) {

	let P = PROGMAN_HWND.load(Ordering::Acquire);
	if P == 0 {
		return;
	}
	let Progman = HWND(P as *mut _);
	let Raised = RAISED.load(Ordering::Acquire);
	let W = WORKER_HWND.load(Ordering::Acquire);
	let Flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;

	if Raised {
		let After = RAISED_AFTER.load(Ordering::Acquire);
		if After != 0 {
			unsafe {
				if let Some(I) = live_icons() {
					let _ = SetWindowPos(HWND(I as *mut _), Some(HWND(After as *mut _)), 0, 0, 0, 0, Flags);
				}
				let _ = SetWindowPos(Progman, Some(HWND(After as *mut _)), 0, 0, 0, 0, Flags);
				if Layout == HostLayout::SiblingWorkerW && W != 0 {
					let _ = SetWindowPos(HWND(W as *mut _), Some(Progman), 0, 0, 0, 0, Flags);
				}
			}
		}
	} else if Layout == HostLayout::SiblingWorkerW && W != 0 {
		unsafe {
			let _ = SetWindowPos(HWND(W as *mut _), Some(HWND_TOP), 0, 0, 0, 0, Flags);
			let _ = SetWindowPos(Progman, Some(HWND_TOP), 0, 0, 0, 0, Flags);
			if let Some(I) = live_icons() {
				let _ = SetWindowPos(HWND(I as *mut _), Some(HWND_TOP), 0, 0, 0, 0, Flags);
			}
		}
	} else {
		unsafe {
			let _ = SetWindowPos(Progman, Some(HWND_TOP), 0, 0, 0, 0, Flags);
		}
	}

}

unsafe extern "system" fn progman_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Layout = HostLayout::from_code(LAYOUT_CODE.load(Ordering::Acquire));
	match Msg {
		WM_SPAWN_WORKER => {
			ensure_worker(Hwnd, Layout);
			return LRESULT(0);
		}
		WM_DISPLAYCHANGE | WM_FW_SYNC_GEOM => {
			apply_geometry(Layout);
			return LRESULT(0);
		}
		WM_FW_SYNC_ZORDER => {
			apply_zorder(Layout);
			return LRESULT(0);
		}
		WM_FW_SHUTDOWN => {
			PROGMAN_HWND.store(0, Ordering::Release);
			let W = WORKER_HWND.swap(0, Ordering::AcqRel);
			destroy_icons();
			unsafe {
				if Layout == HostLayout::SiblingWorkerW && W != 0 && IsWindow(Some(HWND(W as *mut _))).as_bool() {
					let _ = DestroyWindow(HWND(W as *mut _));
				}
				let _ = DestroyWindow(Hwnd);
				PostQuitMessage(0);
			}
			return LRESULT(0);
		}
		WM_WINDOWPOSCHANGING => {
			let Pos = Lp.0 as *mut WINDOWPOS;
			if !Pos.is_null() {
				let Pos = unsafe { &mut *Pos };
				if Pos.flags.0 & (SWP_NOZORDER.0 | SWP_HIDEWINDOW.0) == 0 {
					let Raised = RAISED.load(Ordering::Acquire);
					let After = RAISED_AFTER.load(Ordering::Acquire);
					let LowestCover = live_icons().filter(|_| After != 0).or((After != 0).then_some(After));
					let Below = if Layout == HostLayout::SiblingWorkerW {
						let W = WORKER_HWND.load(Ordering::Acquire);
						(W != 0 && unsafe { IsWindow(Some(HWND(W as *mut _))) }.as_bool()).then_some(W).or_else(live_floor)
					} else {
						live_floor()
					};
					let BelowPrev = Below.and_then(prev_of);
					match z_target_progman(Raised, LowestCover, Below.is_some(), BelowPrev, Hwnd.0 as isize) {
						None => Pos.flags = windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(Pos.flags.0 | SWP_NOZORDER.0),
						Some(Target) => Pos.hwndInsertAfter = HWND(Target as *mut _),
					}
				}
			}
		}
		WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
		WM_ERASEBKGND => return LRESULT(1),
		WM_CLOSE => return LRESULT(0),
		WM_NCDESTROY => {
			PROGMAN_HWND.compare_exchange(Hwnd.0 as isize, 0, Ordering::AcqRel, Ordering::Acquire).ok();
		}
		_ => {}
	}
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

}

unsafe extern "system" fn worker_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Layout = HostLayout::from_code(LAYOUT_CODE.load(Ordering::Acquire));
	match Msg {
		WM_WINDOWPOSCHANGING if Layout == HostLayout::SiblingWorkerW => {
			let Pos = Lp.0 as *mut WINDOWPOS;
			if !Pos.is_null() {
				let Pos = unsafe { &mut *Pos };
				if Pos.flags.0 & (SWP_NOZORDER.0 | SWP_HIDEWINDOW.0) == 0 && ICONS_HWND.load(Ordering::Acquire) == Hwnd.0 as isize {
					let After = RAISED_AFTER.load(Ordering::Acquire);
					let P = PROGMAN_HWND.load(Ordering::Acquire);
					let ProgmanPrev = if P != 0 { prev_of(P) } else { None };
					match z_target_icons(RAISED.load(Ordering::Acquire), (After != 0).then_some(After), ProgmanPrev, Hwnd.0 as isize) {
						None => Pos.flags = windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(Pos.flags.0 | SWP_NOZORDER.0),
						Some(Target) => Pos.hwndInsertAfter = HWND(Target as *mut _),
					}
				} else if Pos.flags.0 & (SWP_NOZORDER.0 | SWP_HIDEWINDOW.0) == 0 {
					let Raised = RAISED.load(Ordering::Acquire);
					let P = PROGMAN_HWND.load(Ordering::Acquire);
					let Floor = live_floor();
					let FloorPrev = Floor.and_then(prev_of);
					match z_target_sibling_worker(Raised, (P != 0).then_some(P), Floor.is_some(), FloorPrev, Hwnd.0 as isize) {
						None => Pos.flags = windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(Pos.flags.0 | SWP_NOZORDER.0),
						Some(Target) => Pos.hwndInsertAfter = HWND(Target as *mut _),
					}
				}
			}
		}
		WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
		WM_ERASEBKGND => return LRESULT(1),
		WM_CLOSE => return LRESULT(0),
		WM_NCDESTROY => {
			WORKER_HWND.compare_exchange(Hwnd.0 as isize, 0, Ordering::AcqRel, Ordering::Acquire).ok();
			ICONS_HWND.compare_exchange(Hwnd.0 as isize, 0, Ordering::AcqRel, Ordering::Acquire).ok();
		}
		_ => {}
	}
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

}

pub fn wallpaper_app_of(ExeName: &str) -> Option<&'static str> {

	let E = ExeName.to_ascii_lowercase();
	if E == "wallpaper32.exe" || E == "wallpaper64.exe" {
		Some("Wallpaper Engine")
	} else if E.starts_with("lively") && E.ends_with(".exe") {
		Some("Lively")
	} else if E.starts_with("welpeper") && E.ends_with(".exe") {
		Some("Welpeper Live")
	} else if E == "frame-rust.exe" || E == "frame-tools.exe" {
		Some("FrameRust")
	} else if E == "rustywallpaper.exe" || E == "rustywallpaper-engine.exe" {
		Some("RustyWallpaper")
	} else {
		None
	}

}

pub fn wallpaper_app_running() -> Option<&'static str> {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
	use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
	let Session = |Pid: u32| {
		let mut S = 0u32;
		unsafe { ProcessIdToSessionId(Pid, &mut S) }.is_ok().then_some(S)
	};
	let Ours = Session(unsafe { GetCurrentProcessId() })?;
	let mut Found = None;
	unsafe {
		let Snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut More = Process32FirstW(Snap, &mut E).is_ok();
		while More && Found.is_none() {
			let Len = E.szExeFile.iter().position(|C| *C == 0).unwrap_or(E.szExeFile.len());
			if let Some(App) = wallpaper_app_of(&String::from_utf16_lossy(&E.szExeFile[..Len]))
				&& Session(E.th32ProcessID) == Some(Ours)
			{
				Found = Some(App);
			}
			More = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
	}
	Found

}

#[cfg(test)]
mod tests {
	#[test]
	fn the_live_wallpaper_programs_are_known_by_their_files() {

		assert_eq!(super::wallpaper_app_of("wallpaper64.exe"), Some("Wallpaper Engine"));
		assert_eq!(super::wallpaper_app_of("Wallpaper32.EXE"), Some("Wallpaper Engine"));
		assert_eq!(super::wallpaper_app_of("Lively.exe"), Some("Lively"));
		assert_eq!(super::wallpaper_app_of("Lively.PlayerWebView2.exe"), Some("Lively"));
		assert_eq!(super::wallpaper_app_of("WelpeperLive.exe"), Some("Welpeper Live"));
		assert_eq!(super::wallpaper_app_of("welpeper-live.EXE"), Some("Welpeper Live"));
		assert_eq!(super::wallpaper_app_of("frame-rust.exe"), Some("FrameRust"));
		assert_eq!(super::wallpaper_app_of("Frame-Tools.EXE"), Some("FrameRust"));
		assert_eq!(super::wallpaper_app_of("rustywallpaper.exe"), Some("RustyWallpaper"));
		assert_eq!(super::wallpaper_app_of("RustyWallpaper-Engine.EXE"), Some("RustyWallpaper"));
		assert_eq!(super::wallpaper_app_of("wallpaperui.exe"), None);
		assert_eq!(super::wallpaper_app_of("wallpaper64.dll"), None);
		assert_eq!(super::wallpaper_app_of("frame-rust.dll"), None);
		assert_eq!(super::wallpaper_app_of("frame-other.exe"), None);
		assert_eq!(super::wallpaper_app_of("rustywallpaper.dll"), None);
		assert_eq!(super::wallpaper_app_of("explorer.exe"), None);

	}

	use super::*;

	#[test]
	fn build_number_selects_win11_24h2_child_workerw_or_classic_sibling() {

		assert_eq!(parse_build_number("26200.9974"), Some(26_200));
		assert_eq!(parse_build_number("26100"), Some(26_100));
		assert_eq!(parse_build_number("22631.4602"), Some(22_631));
		assert_eq!(parse_build_number("19045.5011"), Some(19_045));
		assert_eq!(parse_build_number("bad"), None);

		assert_eq!(layout_for_build(Some(26_200)), HostLayout::ChildWorkerW);
		assert_eq!(layout_for_build(Some(26_100)), HostLayout::ChildWorkerW);
		assert_eq!(layout_for_build(Some(26_099)), HostLayout::SiblingWorkerW);
		assert_eq!(layout_for_build(Some(22_631)), HostLayout::SiblingWorkerW);
		assert_eq!(layout_for_build(Some(19_045)), HostLayout::SiblingWorkerW);
		assert_eq!(layout_for_build(None), HostLayout::SiblingWorkerW);

	}

	#[test]
	fn host_runs_only_when_enabled_without_explorer_or_foreign_progman() {

		assert!(should_run(true, false, false));
		assert!(!should_run(false, false, false), "off by default");
		assert!(!should_run(true, true, false), "Explorer owns GetShellWindow()");
		assert!(!should_run(true, false, true), "another process owns Progman");
		assert!(!should_run(true, true, true));

	}

	#[test]
	fn worker_geometry_uses_client_coords_for_child_and_screen_coords_for_sibling() {

		let Vs = Rect::from_size(-5760, 0, 8320, 2160);
		assert_eq!(worker_rect(HostLayout::ChildWorkerW, Vs), Rect::new(0, 0, 8320, 2160));
		assert_eq!(worker_rect(HostLayout::SiblingWorkerW, Vs), Vs);

	}

	#[test]
	fn progman_and_sibling_worker_styles_never_activate_and_stay_out_of_alt_tab() {

		let P = progman_ex_style();
		assert_ne!(P & WS_EX_TOOLWINDOW.0, 0);
		assert_ne!(P & WS_EX_NOACTIVATE.0, 0);
		assert_ne!(P & WS_EX_NOREDIRECTIONBITMAP.0, 0);
		let W = worker_sibling_ex_style();
		assert_ne!(W & WS_EX_TOOLWINDOW.0, 0);
		assert_ne!(W & WS_EX_NOACTIVATE.0, 0);

	}

	#[test]
	fn zorder_rules_pin_bottom_normally_and_follow_covers_during_show_desktop() {

		let Bottom = HWND_BOTTOM.0 as isize;
		let Top = HWND_TOP.0 as isize;
		assert_eq!(z_target_progman(false, Some(99), false, None, 10), Some(Bottom));
		assert_eq!(z_target_progman(true, Some(99), false, None, 10), Some(99));
		assert_eq!(z_target_progman(true, None, false, None, 10), Some(Bottom));

		assert_eq!(z_target_progman(false, None, true, Some((10, false)), 10), None, "already right above floor");
		assert_eq!(z_target_progman(false, None, true, Some((50, false)), 10), Some(50));
		assert_eq!(z_target_progman(false, None, true, Some((50, true)), 10), Some(Top));
		assert_eq!(z_target_progman(false, None, true, None, 10), Some(Top));
		assert_eq!(z_target_progman(true, Some(99), true, Some((50, false)), 10), Some(99));

		assert_eq!(z_target_sibling_worker(false, Some(10), false, None, 20), Some(Bottom));
		assert_eq!(z_target_sibling_worker(false, Some(10), true, Some((20, false)), 20), None);
		assert_eq!(z_target_sibling_worker(false, Some(10), true, Some((10, false)), 20), Some(10));
		assert_eq!(z_target_sibling_worker(true, Some(10), true, Some((50, false)), 20), Some(10));
		assert_eq!(z_target_sibling_worker(true, None, false, None, 20), Some(Bottom));

		assert_eq!(z_target_icons(true, Some(99), Some((50, false)), 30), Some(99));
		assert_eq!(z_target_icons(false, Some(99), Some((30, false)), 30), None, "already right above Progman");
		assert_eq!(z_target_icons(false, None, Some((50, false)), 30), Some(50));
		assert_eq!(z_target_icons(true, None, Some((50, true)), 30), Some(Top), "no cover known: above Progman, under the topmost windows");
		assert_eq!(z_target_icons(false, None, None, 30), Some(Top));

		assert!(is_shell_app_runtime("ShellAppRuntime.exe"));
		assert!(is_shell_app_runtime("shellappruntime.exe"));
		assert!(!is_shell_app_runtime("explorer.exe"));

	}

	#[test]
	fn wallhost_never_calls_set_shell_window_or_modifies_foreign_windows() {

		let Src = include_str!("wallhost.rs");
		let Code: String = Src[..Src.find("#[cfg(test)]").expect("tests follow code")]
			.lines()
			.filter(|L| !L.trim_start().starts_with("//"))
			.collect::<Vec<_>>()
			.join("\n");
		for Forbidden in ["SetShellWindow", "SetTaskmanWindow", "SetParent", "RegSetValue", "SystemParametersInfo", "TerminateProcess"] {
			assert!(!Code.contains(Forbidden), "wallhost.rs must not call {Forbidden}");
		}

	}

	#[test]
	fn idle_by_default_and_stop_is_safe_when_not_running() {

		assert!(!is_running());
		assert_eq!(anchor_hwnd(), None);
		stop();
		assert!(!is_running());

	}

	#[test]
	fn monitor_coverage_requires_a_real_live_wallpaper_not_tiny_helpers() {

		let M0 = Rect::new(0, 0, 2560, 1440);
		let M1 = Rect::new(-1920, 0, 0, 1200);
		let M2 = Rect::new(-5760, 0, -1920, 2160);
		assert!(!monitor_has_live_wallpaper(M0, &[]), "no wallpaper child -> keep static wallpaper");
		assert!(!monitor_has_live_wallpaper(M0, &[Rect::new(0, 0, 0, 0)]), "0x0 helper ignored");
		assert!(!monitor_has_live_wallpaper(M0, &[Rect::new(0, 0, 300, 300)]), "small overlay ignored");
		let Children = [M0, M1];
		assert!(monitor_has_live_wallpaper(M0, &Children));
		assert!(monitor_has_live_wallpaper(M1, &Children));
		assert!(!monitor_has_live_wallpaper(M2, &Children));
		let Span = [Rect::new(-5760, 0, 2560, 2160)];
		assert!(monitor_has_live_wallpaper(M0, &Span));
		assert!(monitor_has_live_wallpaper(M1, &Span));
		assert!(monitor_has_live_wallpaper(M2, &Span));

	}

	#[test]
	#[ignore = "makes real desktop-layer windows; run alone"]
	fn sibling_host_look() {

		LAYOUT_CODE.store(HostLayout::SiblingWorkerW.code(), Ordering::Release);
		let (Tx, Rx) = std::sync::mpsc::channel();
		let Join = std::thread::spawn(move || run_thread(HostLayout::SiblingWorkerW, Tx));
		let Progman = HWND(Rx.recv_timeout(Duration::from_secs(3)).expect("the host answers").expect("the host starts") as *mut _);
		assert!(has_child_defview(Progman), "before 0x052C SHELLDLL_DefView is in Progman");
		let Spawn = || unsafe { SendMessageTimeoutW(Progman, WM_SPAWN_WORKER, WPARAM(0xD), LPARAM(0x1), SMTO_ABORTIFHUNG | SMTO_BLOCK, 2000, None) };
		let _ = Spawn();
		let (Worker, Icons) = (WORKER_HWND.load(Ordering::Acquire), ICONS_HWND.load(Ordering::Acquire));
		assert!(Worker != 0 && Icons != 0, "0x052C makes the wallpaper's WorkerW and the one for SHELLDLL_DefView");
		let IconsH = HWND(Icons as *mut _);
		assert!(!has_child_defview(Progman) && has_child_defview(IconsH), "SHELLDLL_DefView moved out of Progman");
		let Asked = |After: HWND| unsafe { FindWindowExW(None, Some(After), CLASS_WORKERW, PCWSTR::null()) }.map(|H| H.0 as isize).unwrap_or(0);
		println!("progman {:#x}, icons {Icons:#x}, worker {Worker:#x}; the next WorkerW under icons: {:#x}", Progman.0 as isize, Asked(IconsH));
		assert_eq!(Asked(IconsH), Worker, "the next WorkerW under the one with SHELLDLL_DefView is the wallpaper's");
		let _ = Spawn();
		assert_eq!((WORKER_HWND.load(Ordering::Acquire), ICONS_HWND.load(Ordering::Acquire)), (Worker, Icons));
		assert_eq!(Asked(IconsH), Worker);
		let Under = std::env::var("FW_WALLHOST_LOOK_AFTER").ok().and_then(|V| isize::from_str_radix(V.trim_start_matches("0x"), 16).ok());
		if let Some(Under) = Under {
			RAISED_AFTER.store(Under, Ordering::Release);
			RAISED.store(true, Ordering::Release);
			let _ = unsafe { SendMessageTimeoutW(Progman, WM_FW_SYNC_ZORDER, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 2000, None) };
			let Prev = |H: isize| prev_of(H).map(|(P, _)| P).unwrap_or(0);
			println!("raised under {Under:#x}: above icons {:#x}, above progman {:#x}, above worker {:#x}", Prev(Icons), Prev(Progman.0 as isize), Prev(Worker));
			assert_eq!((Prev(Icons), Prev(Progman.0 as isize), Prev(Worker)), (Under, Icons, Progman.0 as isize));
			assert_eq!(Asked(IconsH), Worker);
			let Secs = std::env::var("FW_WALLHOST_LOOK_SECS").ok().and_then(|V| V.parse::<u64>().ok()).unwrap_or(0);
			std::thread::sleep(Duration::from_secs(Secs));
			println!("after {Secs} s: 0x052C came {} times; attached: {:?}", spawn_epoch(), {
				let mut out = Vec::new();
				collect_visible_child_rects(HWND(Worker as *mut _), &mut out);
				out
			});
			RAISED.store(false, Ordering::Release);
			RAISED_AFTER.store(0, Ordering::Release);
		}
		let _ = unsafe { SendMessageTimeoutW(Progman, WM_FW_SHUTDOWN, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 2000, None) };
		Join.join().unwrap();
		assert_eq!((WORKER_HWND.load(Ordering::Acquire), ICONS_HWND.load(Ordering::Acquire)), (0, 0), "nothing is left behind");
		assert!(!unsafe { IsWindow(Some(IconsH)) }.as_bool());

	}

	#[test]
	fn sync_respects_shell_state_and_spawns_workerw_on_0x052c_when_shell_free() {

		let HasShell = crate::shellhost::appcmd::shell_now() != crate::shellhost::appcmd::Shell::Nobody;
		let Blocking = scan_other_progmans().blocking.is_some();
		if HasShell || Blocking {
			assert!(!sync(true));
			assert!(!is_running());
			return;
		}
		assert!(sync(true), "should start when no shell or foreign Progman exists");
		assert!(is_running());
		let Progman = anchor_hwnd().expect("Progman handle");
		let Ph = HWND(Progman as *mut _);
		assert!(has_child_defview(Ph), "SHELLDLL_DefView child created");
		let BeforeEpoch = spawn_epoch();
		let _ = unsafe { SendMessageTimeoutW(Ph, WM_SPAWN_WORKER, WPARAM(0xD), LPARAM(0x1), SMTO_ABORTIFHUNG | SMTO_BLOCK, 1000, None) };
		assert!(spawn_epoch() > BeforeEpoch, "0x052C bumps spawn_epoch");
		let Worker = WORKER_HWND.load(Ordering::Acquire);
		assert_ne!(Worker, 0, "WorkerW spawned on 0x052C");
		assert!(unsafe { IsWindow(Some(HWND(Worker as *mut _))) }.as_bool());
		assert!(active_wallpaper_rects().is_empty(), "empty WorkerW reports no live wallpaper yet");
		let PrevDpi = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
		let Popup = unsafe {
			CreateWindowExW(
				WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0),
				w!("STATIC"),
				PCWSTR::null(),
				WINDOW_STYLE(WS_POPUP.0 | WS_VISIBLE.0),
				0,
				0,
				800,
				600,
				None,
				None,
				None,
				None,
			)
		}
		.expect("test WS_POPUP window");
		let Sp = unsafe { windows::Win32::UI::WindowsAndMessaging::SetParent(Popup, Some(HWND(Worker as *mut _))) };
		assert!(Sp.is_ok(), "SetParent of WS_POPUP into WorkerW failed: {Sp:?}");
		let mut Rects = Vec::new();
		unsafe extern "system" fn collect_all(H: HWND, Lp: LPARAM) -> BOOL {

			let Out = unsafe { &mut *(Lp.0 as *mut Vec<Rect>) };
			if unsafe { IsWindowVisible(H) }.as_bool() {
				let mut R = RECT::default();
				if unsafe { GetWindowRect(H, &mut R) }.is_ok() && R.right > R.left && R.bottom > R.top {
					Out.push(Rect::new(R.left, R.top, R.right, R.bottom));
				}
			}
			BOOL(1)

		}
		let _ = unsafe { EnumChildWindows(Some(HWND(Worker as *mut _)), Some(collect_all), LPARAM(&mut Rects as *mut Vec<Rect> as isize)) };
		assert!(!Rects.is_empty(), "EnumChildWindows must see WS_POPUP reparented into WorkerW");
		let _ = unsafe { DestroyWindow(Popup) };
		unsafe {
			let _ = SetThreadDpiAwarenessContext(PrevDpi);
		}
		stop();
		assert!(!is_running());
		assert_eq!(anchor_hwnd(), None);
		assert!(!unsafe { IsWindow(Some(Ph)) }.as_bool(), "Progman destroyed on stop");

	}
}

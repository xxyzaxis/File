use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use super::appcmd::{self, Executor, SystemOutputs};

pub const HSHELL_APPCOMMAND: usize = 12;

const WM_ENSURE_TASKMAN: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

static HOOK_HWND: AtomicIsize = AtomicIsize::new(0);
static TASKMAN_RECLAIM_QUEUED: AtomicBool = AtomicBool::new(false);

const EXPLORER_GRACE: Duration = Duration::from_secs(120);

fn explorer_expected(UserShell: Option<&str>) -> bool {
	UserShell.is_none_or(|V| V.to_ascii_lowercase().contains("explorer.exe"))
}

fn waits_for_explorer(Expected: bool, WithoutShell: Duration) -> bool {
	Expected && WithoutShell < EXPLORER_GRACE
}

struct State {
	since: Instant,
	explorer_expected: bool,
	tx: Sender<u16>,
	message: u32,
	hinst: windows::Win32::Foundation::HINSTANCE,
	taskman: Option<windows::Win32::Foundation::HWND>,
	taskman_warned: bool,
}

pub const HSHELL_GETMINRECT: usize = 5;

#[repr(C)]
struct ShellHookMinRect {
	hwnd: windows::Win32::Foundation::HWND,
	rc: [i16; 4],
}

pub fn pack_small_rect(R: [i32; 4]) -> [i16; 4] {
	R.map(|V| V.clamp(i16::MIN as i32, i16::MAX as i32) as i16)
}

pub(crate) unsafe fn write_min_rect(Lp: isize, Rc: [i16; 4]) {

	if Lp == 0 {
		return;
	}
	unsafe {
		let Info = &mut *(Lp as *mut ShellHookMinRect);
		Info.rc = Rc;
	}

}

static MIN_TARGETS: std::sync::Mutex<Vec<(u32, Vec<(isize, [i32; 4])>)>> = std::sync::Mutex::new(Vec::new());

pub fn set_min_targets(Island: u32, Targets: Vec<(isize, [i32; 4])>) {

	let mut All = MIN_TARGETS.lock().unwrap_or_else(|P| P.into_inner());
	All.retain(|(I, _)| *I != Island);
	if !Targets.is_empty() {
		All.push((Island, Targets));
	}

}

pub fn min_target(All: &[(u32, Vec<(isize, [i32; 4])>)], Hwnd: isize, OnWindowsMonitor: &dyn Fn(&[i32; 4]) -> bool) -> Option<[i32; 4]> {

	let Found: Vec<[i32; 4]> = All.iter().filter_map(|(_, List)| List.iter().find(|(H, _)| *H == Hwnd).map(|(_, R)| *R)).collect();
	let Away = |R: &&[i32; 4]| **R == [0; 4];
	let Here = Found.iter().find(|R| !Away(R) && OnWindowsMonitor(R));
	Here.or_else(|| Found.iter().find(Away)).or_else(|| Found.first()).copied()

}

unsafe fn answer_min_rect(Lp: isize) -> bool {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MonitorFromWindow};
	if Lp == 0 {
		return false;
	}
	unsafe {
		let Info = &mut *(Lp as *mut ShellHookMinRect);
		let Mon = MonitorFromWindow(Info.hwnd, MONITOR_DEFAULTTONEAREST);
		let Same = |R: &[i32; 4]| MonitorFromPoint(POINT { x: (R[0] + R[2]) / 2, y: (R[1] + R[3]) / 2 }, MONITOR_DEFAULTTONEAREST) == Mon;
		let All = MIN_TARGETS.lock().unwrap_or_else(|P| P.into_inner());
		match min_target(&All, Info.hwnd.0 as isize, &Same) {
			Some(R) => {
				Info.rc = pack_small_rect(R);
				log::info!("shell hook: window {:#x} minimizes to {R:?}", Info.hwnd.0 as isize);
				true
			}
			None => false,
		}
	}

}

pub struct ShellHook {
	hwnd: isize,
	thread: Option<std::thread::JoinHandle<()>>,
}

fn shell_hook_message() -> u32 {

	static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
	*ID.get_or_init(|| unsafe { windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!("SHELLHOOK")) })

}

impl ShellHook {
	pub fn start() -> anyhow::Result<ShellHook> {

		let (CmdTx, CmdRx) = channel::<u16>();
		let (ReadyTx, ReadyRx) = channel::<Result<isize, String>>();
		let Thread = std::thread::Builder::new().name("fw-shellhook".into()).spawn(move || run(CmdTx, ReadyTx))?;
		let Hwnd = match ReadyRx.recv_timeout(Duration::from_secs(5)) {
			Ok(Ok(H)) => H,
			Ok(Err(E)) => anyhow::bail!(E),
			Err(E) => anyhow::bail!("the shell hook window did not start: {E}"),
		};
		let Hook = ShellHook { hwnd: Hwnd, thread: Some(Thread) };
		std::thread::Builder::new().name("fw-shellhook-keys".into()).spawn(move || {
			let mut Ex = Executor::new();
			let mut Out = SystemOutputs;
			while let Ok(Code) = CmdRx.recv() {
				let Shell = appcmd::shell_now();
				let D = appcmd::act(Code, Shell, &mut Ex, Instant::now(), &mut Out);
				log::debug!("shell hook: command {Code}, shell {Shell:?}: {D:?}");
			}
		})?;
		Ok(Hook)

	}
}

impl Drop for ShellHook {
	fn drop(&mut self) {

		use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
		use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
		unsafe {
			let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
		}
		if let Some(T) = self.thread.take()
			&& T.thread().id() != std::thread::current().id()
		{
			let _ = T.join();
		}

	}
}

fn run(Tx: Sender<u16>, Ready: Sender<Result<isize, String>>) {

	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::UI::WindowsAndMessaging::{
		CreateWindowExW, DispatchMessageW, GetMessageW, MSG, RegisterClassExW, RegisterShellHookWindow, TranslateMessage, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
	};
	use windows::core::w;
	unsafe {
		let Hinst = match GetModuleHandleW(None) {
			Ok(H) => H,
			Err(E) => {
				let _ = Ready.send(Err(format!("module handle: {E}")));
				return;
			}
		};
		let Class = w!("FoldwickShellHook");
		let Wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: Hinst.into(), lpszClassName: Class, ..Default::default() };
		RegisterClassExW(&Wc);
		let state = Box::into_raw(Box::new(State { since: Instant::now(), explorer_expected: explorer_expected(crate::shell_switch::current().as_deref()), tx: Tx, message: shell_hook_message(), hinst: Hinst.into(), taskman: None, taskman_warned: false }));
		let Hwnd = match CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, Class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(Hinst.into()), Some(state as *const _)) {
			Ok(H) => H,
			Err(E) => {
				drop(Box::from_raw(state));
				let _ = Ready.send(Err(format!("the shell hook window: {E}")));
				return;
			}
		};
		if !RegisterShellHookWindow(Hwnd).as_bool() {
			let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(Hwnd);
			let _ = Ready.send(Err("RegisterShellHookWindow failed".into()));
			return;
		}
		let Ptr = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(Hwnd, windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA) as *mut State;
		if !Ptr.is_null() {
			ensure_taskman(&mut *Ptr, false);
		}
		HOOK_HWND.store(Hwnd.0 as isize, Ordering::Release);
		if Ready.send(Ok(Hwnd.0 as isize)).is_err() {
			let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(Hwnd);
			return;
		}
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	}

}

type SetTaskman = unsafe extern "system" fn(windows::Win32::Foundation::HWND) -> windows::core::BOOL;
type GetTaskman = unsafe extern "system" fn() -> windows::Win32::Foundation::HWND;

fn taskman_calls() -> Option<(SetTaskman, GetTaskman)> {

	static CALLS: OnceLock<Option<(SetTaskman, GetTaskman)>> = OnceLock::new();
	*CALLS.get_or_init(|| {
		use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
		use windows::core::{s, w};
		unsafe {
			let User32 = GetModuleHandleW(w!("user32.dll")).ok()?;
			let Set = GetProcAddress(User32, s!("SetTaskmanWindow"))?;
			let Get = GetProcAddress(User32, s!("GetTaskmanWindow"))?;
			Some((std::mem::transmute::<unsafe extern "system" fn() -> isize, SetTaskman>(Set), std::mem::transmute::<unsafe extern "system" fn() -> isize, GetTaskman>(Get)))
		}
	})

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskmanAction {
	Keep,
	ReRegisterExisting,
	CreateAndRegister,
}

pub fn taskman_action(ShellMissing: bool, TaskmanMissing: bool, ExistingWindowValid: bool) -> TaskmanAction {

	if !ShellMissing || !TaskmanMissing {
		return TaskmanAction::Keep;
	}
	if ExistingWindowValid { TaskmanAction::ReRegisterExisting } else { TaskmanAction::CreateAndRegister }

}

pub fn should_reclaim_taskman(HookActive: bool, ShellMissing: bool, TaskmanMissing: bool) -> bool {
	HookActive && ShellMissing && TaskmanMissing
}

pub fn ensure_taskman_if_missing() {

	let Hook = HOOK_HWND.load(Ordering::Acquire);
	if Hook == 0 {
		return;
	}
	let Some((_, GetTaskman)) = taskman_calls() else { return };
	let ShellMissing = unsafe { windows::Win32::UI::WindowsAndMessaging::GetShellWindow().0.is_null() };
	let TaskmanMissing = unsafe { GetTaskman().0.is_null() };
	if should_reclaim_taskman(true, ShellMissing, TaskmanMissing) && !TASKMAN_RECLAIM_QUEUED.swap(true, Ordering::AcqRel) {
		use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
		use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
		if unsafe { PostMessageW(Some(HWND(Hook as *mut _)), WM_ENSURE_TASKMAN, WPARAM(0), LPARAM(0)) }.is_err() {
			TASKMAN_RECLAIM_QUEUED.store(false, Ordering::Release);
		}
	}

}

unsafe fn ensure_taskman(state: &mut State, Reclaim: bool) {

	use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, GetShellWindow, IsWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
	use windows::core::w;
	if waits_for_explorer(state.explorer_expected, state.since.elapsed()) {
		return;
	}
	let Some((SetTaskman, GetTaskman)) = taskman_calls() else { return };
	unsafe {
		let ShellMissing = GetShellWindow().0.is_null();
		let TaskmanMissing = GetTaskman().0.is_null();
		let ExistingValid = state.taskman.is_some_and(|H| IsWindow(Some(H)).as_bool());
		if !ExistingValid {
			state.taskman = None;
		}
		let (Hwnd, Created) = match taskman_action(ShellMissing, TaskmanMissing, ExistingValid) {
			TaskmanAction::Keep => return,
			TaskmanAction::ReRegisterExisting => (state.taskman.unwrap(), false),
			TaskmanAction::CreateAndRegister => {
				let Ok(H) = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(state.hinst), None) else {
					return;
				};
				(H, true)
			}
		};
		if SetTaskman(Hwnd).as_bool() {
			state.taskman = Some(Hwnd);
			state.taskman_warned = false;
			if Reclaim {
				log::info!("shell host: there was no task manager window any more, or Explorer did not come - ours is registered, so that minimized windows stay hidden");
				if !super::minimized::left_alone(std::env::var(super::minimized::ENV_KEEP).ok().as_deref()) {
					let _ = std::thread::Builder::new().name("fw-taskman-park".into()).spawn(|| {
						let Moved = super::minimized::park_shown_bars();
						if Moved > 0 {
							log::info!("shell host: {Moved} minimized window(s) still shown as title bars were hidden");
						}
					});
				}
			} else {
				log::info!("shell host: no task manager window - ours is registered, so that minimized windows are hidden");
			}
		} else {
			if !state.taskman_warned {
				state.taskman_warned = true;
				log::warn!("shell host: the task manager window could not be registered; minimized windows stay as title bars");
			}
			if Created {
				let _ = DestroyWindow(Hwnd);
			}
		}
	}

}

unsafe extern "system" fn wndproc(Hwnd: windows::Win32::Foundation::HWND, Msg: u32, Wp: windows::Win32::Foundation::WPARAM, Lp: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {

	use windows::Win32::Foundation::LRESULT;
	use windows::Win32::UI::WindowsAndMessaging::{
		CREATESTRUCTW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, PostQuitMessage, SetWindowLongPtrW, WM_CLOSE, WM_DESTROY, WM_NCCREATE,
	};
	unsafe {
		if Msg == WM_NCCREATE {
			let Cs = &*(Lp.0 as *const CREATESTRUCTW);
			SetWindowLongPtrW(Hwnd, GWLP_USERDATA, Cs.lpCreateParams as isize);
			return DefWindowProcW(Hwnd, Msg, Wp, Lp);
		}
		let Ptr = GetWindowLongPtrW(Hwnd, GWLP_USERDATA) as *mut State;
		if Ptr.is_null() {
			return DefWindowProcW(Hwnd, Msg, Wp, Lp);
		}
		match Msg {
			WM_ENSURE_TASKMAN => {
				TASKMAN_RECLAIM_QUEUED.store(false, Ordering::Release);
				ensure_taskman(&mut *Ptr, true);
				LRESULT(0)
			}
			WM_CLOSE => {
				let _ = DestroyWindow(Hwnd);
				LRESULT(0)
			}
			WM_DESTROY => {
				let _ = HOOK_HWND.compare_exchange(Hwnd.0 as isize, 0, Ordering::AcqRel, Ordering::Relaxed);
				TASKMAN_RECLAIM_QUEUED.store(false, Ordering::Release);
				let _ = DeregisterShellHookWindow(Hwnd);
				SetWindowLongPtrW(Hwnd, GWLP_USERDATA, 0);
				let mut state = Box::from_raw(Ptr);
				if let Some(T) = state.taskman.take() {
					let _ = DestroyWindow(T);
				}
				drop(state);
				PostQuitMessage(0);
				LRESULT(0)
			}
			M if M == (*Ptr).message => {
				if Wp.0 == HSHELL_APPCOMMAND {
					let _ = (*Ptr).tx.send(appcmd::command_of_lparam(Lp.0));
				}
				if Wp.0 == HSHELL_GETMINRECT && answer_min_rect(Lp.0) {
					return LRESULT(1);
				}
				LRESULT(0)
			}
			_ => DefWindowProcW(Hwnd, Msg, Wp, Lp),
		}
	}

}

#[cfg(test)]
mod taskman_tests {
	use super::{EXPLORER_GRACE, TaskmanAction, explorer_expected, should_reclaim_taskman, taskman_action, waits_for_explorer};
	use std::time::Duration;

	#[test]
	fn the_task_manager_window_is_left_to_an_explorer_that_is_on_its_way() {

		assert!(explorer_expected(None), "the machine's default shell");
		assert!(explorer_expected(Some(r"C:\Windows\Explorer.exe")));
		assert!(!explorer_expected(Some(r#""C:\Apps\foldwick\foldwick-shellguard.exe""#)));

		assert!(waits_for_explorer(true, Duration::ZERO));
		assert!(waits_for_explorer(true, Duration::from_secs(46)), "a slow sign-in");
		assert!(!waits_for_explorer(true, EXPLORER_GRACE), "Explorer was closed for good");
		assert!(!waits_for_explorer(false, Duration::ZERO), "foldwick is the shell: at once");

	}

	#[test]
	fn taskman_action_reclaims_only_when_no_shell_and_no_taskman() {

		assert_eq!(taskman_action(false, true, true), TaskmanAction::Keep);
		assert_eq!(taskman_action(false, true, false), TaskmanAction::Keep);
		assert_eq!(taskman_action(false, false, true), TaskmanAction::Keep);
		assert_eq!(taskman_action(true, false, true), TaskmanAction::Keep);
		assert_eq!(taskman_action(true, false, false), TaskmanAction::Keep);
		assert_eq!(taskman_action(true, true, true), TaskmanAction::ReRegisterExisting);
		assert_eq!(taskman_action(true, true, false), TaskmanAction::CreateAndRegister);

	}

	#[test]
	fn should_reclaim_taskman_requires_active_hook_no_shell_and_missing_taskman() {

		assert!(should_reclaim_taskman(true, true, true));
		assert!(!should_reclaim_taskman(false, true, true));
		assert!(!should_reclaim_taskman(true, false, true));
		assert!(!should_reclaim_taskman(true, true, false));
		assert!(!should_reclaim_taskman(false, false, false));

	}
}

#[cfg(test)]
mod min_target_tests {
	use super::{ShellHookMinRect, min_target, pack_small_rect, write_min_rect};

	#[test]
	fn a_window_minimizes_to_its_icon_on_its_own_monitor() {

		let Home = [900, 1366, 960, 1448];
		let Second = [2900, 1868, 2960, 1950];
		let All = vec![(0u32, vec![(11isize, Home), (12, [960, 1366, 1020, 1448])]), (1u32, vec![(11isize, Second)])];
		let OnSecond = |R: &[i32; 4]| R[0] >= 2560;
		let OnHome = |R: &[i32; 4]| R[0] < 2560;
		assert_eq!(min_target(&All, 11, &OnHome), Some(Home));
		assert_eq!(min_target(&All, 11, &OnSecond), Some(Second));
		assert_eq!(min_target(&All, 12, &OnSecond), Some([960, 1366, 1020, 1448]));
		assert_eq!(min_target(&All, 99, &OnHome), None);
		let Away = [0; 4];
		let OnHomeOrOrigin = |R: &[i32; 4]| *R == Home || *R == Away;
		let HiddenFirst = vec![(7, vec![(11isize, Away)]), (0, vec![(11isize, Home)])];
		assert_eq!(min_target(&HiddenFirst, 11, &OnHomeOrOrigin), Some(Home));
		let OwnHidden = vec![(0, vec![(11isize, Away)]), (7, vec![(11isize, Second)])];
		assert_eq!(min_target(&OwnHidden, 11, &OnHomeOrOrigin), Some(Away));
		assert_eq!(min_target(&[], 11, &OnHome), None);

	}

	#[test]
	fn small_rect_layout_matches_shellhookinfo_prefix() {

		use std::mem::{offset_of, size_of};
		use windows::Win32::Foundation::HWND;
		use windows::Win32::UI::WindowsAndMessaging::SHELLHOOKINFO;
		assert_eq!(offset_of!(ShellHookMinRect, hwnd), offset_of!(SHELLHOOKINFO, hwnd));
		assert_eq!(offset_of!(ShellHookMinRect, rc), offset_of!(SHELLHOOKINFO, rc));
		assert_eq!(size_of::<ShellHookMinRect>(), size_of::<HWND>() + 8);
		assert!(size_of::<ShellHookMinRect>() <= size_of::<SHELLHOOKINFO>());

	}

	#[test]
	fn pack_small_rect_keeps_signed_monitor_coordinates_and_clamps_extremes() {

		assert_eq!(pack_small_rect([1563, 1383, 1623, 1443]), [1563, 1383, 1623, 1443]);
		assert_eq!(pack_small_rect([-3274, 2046, -3214, 2106]), [-3274, 2046, -3214, 2106]);
		assert_eq!(pack_small_rect([-1920, -1080, -1860, -1020]), [-1920, -1080, -1860, -1020]);
		assert_eq!(pack_small_rect([i32::MIN, -40_000, 40_000, i32::MAX]), [i16::MIN, i16::MIN, i16::MAX, i16::MAX]);

	}

	#[test]
	fn write_min_rect_writes_four_i16_edges_without_touching_hwnd_or_tail() {

		use windows::Win32::Foundation::{HWND, RECT};
		use windows::Win32::UI::WindowsAndMessaging::SHELLHOOKINFO;
		let SentinelHwnd = HWND(0x1234usize as *mut _);
		let mut Info = SHELLHOOKINFO { hwnd: SentinelHwnd, rc: RECT { left: 0x1111_2222, top: 0x3333_4444, right: 0x5555_6666, bottom: 0x7777_8888 } };
		unsafe { write_min_rect((&raw mut Info) as isize, pack_small_rect([-3274, 2046, -3214, 2106])) };
		assert_eq!(Info.hwnd, SentinelHwnd);
		let View = unsafe { &*((&raw const Info) as *const ShellHookMinRect) };
		assert_eq!(View.rc, [-3274, 2046, -3214, 2106]);
		assert_eq!(Info.rc.right, 0x5555_6666);
		assert_eq!(Info.rc.bottom, 0x7777_8888);

		unsafe { write_min_rect((&raw mut Info) as isize, [0; 4]) };
		assert_eq!(Info.hwnd, SentinelHwnd);
		let View = unsafe { &*((&raw const Info) as *const ShellHookMinRect) };
		assert_eq!(View.rc, [0, 0, 0, 0]);
		assert_eq!(Info.rc.left, 0);
		assert_eq!(Info.rc.top, 0);

		unsafe { write_min_rect(0, [1, 2, 3, 4]) };

	}
}

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::band::{AppBarCalls, Applied, Band, MAX_REGISTER_TRIES, TrayId, announcement_is_restart};
use super::layout::{DockEdge, Rect, placement_area_on_edge};
use crate::shellhost::ShellMode;
use crate::shellhost::watch::{Cause, ModeWatch, Seen, SystemLook};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
	pub handle: isize,
	pub rect: Rect,
	pub work: Rect,
	pub dpi: u32,
}

impl MonitorInfo {
	pub fn scale(&self) -> f32 {
		self.dpi as f32 / 96.0
	}
}

struct Aware(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT);

impl Aware {
	fn enter() -> Aware {

		use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
		Aware(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })

	}
}

impl Drop for Aware {
	fn drop(&mut self) {

		use windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext;
		unsafe {
			SetThreadDpiAwarenessContext(self.0);
		}

	}
}

pub(super) fn aware_thread() -> impl Drop {
	Aware::enter()
}

fn rect_of(R: windows::Win32::Foundation::RECT) -> Rect {
	Rect::new(R.left, R.top, R.right, R.bottom)
}

pub fn primary_monitor() -> Option<MonitorInfo> {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
	use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
	let _aware = Aware::enter();
	unsafe {
		let Hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemEvent {
	LayoutChanged,
	ThemeChanged,
	Fullscreen(bool),
	FullscreenHint,
	WindowChangedMonitor,
	TimeChanged,
	ShellChanged(ShellMode),
	DisplayWake,
}

#[derive(Default)]
struct Shared {
	want: Option<i32>,
	edge: DockEdge,
	band: Option<Rect>,
}

pub struct DockSystem {
	hwnd: isize,
	shared: Arc<Mutex<Shared>>,
	fullscreen: Arc<AtomicBool>,
	thread: Option<std::thread::JoinHandle<()>>,
	ended: std::sync::mpsc::Receiver<()>,
}

const END_WAIT: Duration = Duration::from_secs(3);

static OWN_BAND: Mutex<Option<Rect>> = Mutex::new(None);

fn own_band() -> Option<Rect> {
	*OWN_BAND.lock().unwrap_or_else(|P| P.into_inner())
}

pub fn set_own_band(band: Option<Rect>) {

	let Changed = {
		let mut G = OWN_BAND.lock().unwrap_or_else(|P| P.into_inner());
		let Changed = *G != band;
		*G = band;
		Changed
	};
	if Changed {
		wake_system();
	}

}

static EDGE: Mutex<Option<Rect>> = Mutex::new(None);
static APPBAR_SUPPRESSED: AtomicBool = AtomicBool::new(false);
static APPBAR_HELD: AtomicBool = AtomicBool::new(false);
static WATCH_ALL: AtomicBool = AtomicBool::new(false);

pub fn watch_all_monitors(On: bool) {
	WATCH_ALL.store(On, Ordering::Relaxed);
}

static SYSTEM_WINDOW: AtomicIsize = AtomicIsize::new(0);
static FS_CHECK_QUEUED: AtomicBool = AtomicBool::new(false);

pub fn check_fullscreen_now() {
	request_fullscreen_check();
}

fn request_fullscreen_check() {

	use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
	use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
	let H = SYSTEM_WINDOW.load(Ordering::SeqCst);
	if H != 0 && !FS_CHECK_QUEUED.swap(true, Ordering::AcqRel) {
		if unsafe { PostMessageW(Some(HWND(H as *mut _)), WM_CHECK_FULLSCREEN, WPARAM(0), LPARAM(0)) }.is_err() {
			FS_CHECK_QUEUED.store(false, Ordering::Release);
		}
	}

}

fn edge_band() -> Option<Rect> {
	*EDGE.lock().unwrap_or_else(|P| P.into_inner())
}

fn wake_system() {

	use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
	use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
	let H = SYSTEM_WINDOW.load(Ordering::SeqCst);
	if H != 0 {
		unsafe {
			let _ = PostMessageW(Some(HWND(H as *mut _)), WM_RESERVE, WPARAM(0), LPARAM(0));
		}
	}

}

pub fn take_edge(band: Rect) {

	*EDGE.lock().unwrap_or_else(|P| P.into_inner()) = Some(band);
	APPBAR_SUPPRESSED.store(true, Ordering::SeqCst);
	wake_system();

}

pub fn give_back_edge() {

	let Was = APPBAR_SUPPRESSED.swap(false, Ordering::SeqCst);
	let Had = EDGE.lock().unwrap_or_else(|P| P.into_inner()).take().is_some();
	if Was || Had {
		wake_system();
	}

}

pub fn appbar_held() -> bool {
	APPBAR_HELD.load(Ordering::SeqCst)
}

static BAR_WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

static OTHER_WANT: Mutex<Vec<(String, i32)>> = Mutex::new(Vec::new());
static OTHER_BAR_WINDOWS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

pub fn set_other_bands(Bands: Vec<(String, i32)>) {

	let Changed = {
		let mut G = OTHER_WANT.lock().unwrap_or_else(|P| P.into_inner());
		let Changed = *G != Bands;
		*G = Bands;
		Changed
	};
	if Changed {
		wake_system();
	}

}

fn other_want() -> Vec<(String, i32)> {
	OTHER_WANT.lock().unwrap_or_else(|P| P.into_inner()).clone()
}

struct OtherBar {
	monitor: String,
	hwnd: isize,
	band: Band,
	recovery: BandRecovery,
}

#[derive(Default)]
struct BandRecovery {
	missing: bool,
	next: Duration,
}

impl BandRecovery {
	fn due(&mut self, Now: Duration, Missing: bool) -> bool {

		let Again = self.missing && Missing && Now >= self.next;
		self.missing = Missing;
		if Again {
			self.next = Now + Duration::from_secs(30);
		}
		Again

	}
}

fn band_missing(Info: MonitorInfo, Edge: DockEdge, Thickness: i32) -> bool {

	use super::layout::edge_axes;
	let Screen = edge_axes(Info.rect, Edge);
	let Work = edge_axes(Info.work, Edge);
	Thickness > 0 && Screen.bottom - Work.bottom < Thickness

}

fn renew_lost_bands(ctx: &mut Ctx, Displays: &[super::monitors::Display]) -> bool {

	if ctx.others.is_empty() || ctx.retry_armed || ctx.layout_pending || APPBAR_SUPPRESSED.load(Ordering::SeqCst) {
		return false;
	}
	let Edge = ctx.shared().edge;
	let Now = ctx.started.elapsed();
	let Want = other_want();
	let mut Renew = false;
	for O in &mut ctx.others {
		let Display = Displays.iter().find(|D| !D.primary && D.name == O.monitor);
		let Size = Want.iter().find(|(Name, _)| *Name == O.monitor);
		let Missing = match (Display, Size) {
			(Some(D), Some((_, Px))) => band_missing(D.info, Edge, *Px)
				&& !ctx.fullscreen.load(Ordering::Relaxed) && !super::fullscreen::on_monitor(D.info.rect),
			_ => false,
		};
		if O.recovery.due(Now, Missing) {
			log::warn!("dock: renewing missing appbar on {}", O.monitor);
			O.band.announced();
			Renew = true;
		}
	}
	Renew

}

fn other_bands_plan(Held: &[String], Want: &[(String, i32)], Present: &[String]) -> (Vec<String>, Vec<String>) {

	let Wanted = |M: &String| Want.iter().any(|(W, _)| W == M) && Present.contains(M);
	let Go: Vec<String> = Held.iter().filter(|M| !Wanted(M)).cloned().collect();
	let mut Come: Vec<String> = Vec::new();
	for (M, _) in Want {
		if Present.contains(M) && !Held.contains(M) && !Come.contains(M) {
			Come.push(M.clone());
		}
	}
	(Go, Come)

}

const WM_CHECK_FULLSCREEN: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 3;
const WM_RESERVE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;
const WM_BAR: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

const RETRY_DELAYS_MS: [u32; 5] = [1_000, 2_000, 4_000, 8_000, 16_000];

fn retry_delay_ms(Tries: u8) -> u32 {
	RETRY_DELAYS_MS[usize::from(Tries.saturating_sub(1)).min(RETRY_DELAYS_MS.len() - 1)]
}

struct Ctx {
	on_event: Box<dyn Fn(SystemEvent) + Send>,
	shared: Arc<Mutex<Shared>>,
	fullscreen: Arc<AtomicBool>,
	band: Band,
	register_tries: u8,
	other_register_tries: u8,
	retry_armed: bool,
	retry_round: bool,
	home_gave_up: bool,
	others_gave_up: bool,
	shell: ModeWatch,
	started: std::time::Instant,
	last_monitor: Option<MonitorInfo>,
	last_all: Vec<MonitorInfo>,
	ticks: u32,
	layout_pending: bool,
	tray_at_registration: Option<TrayId>,
	edge_seen: (bool, Option<Rect>, Option<Rect>),
	others: Vec<OtherBar>,
	shell_hooked: bool,
	display_off: bool,
	wake_pending: bool,
	band_deferred: bool,
}

impl Ctx {
	fn emit(&self, E: SystemEvent) {
		(self.on_event)(E);
	}

	fn shared(&self) -> std::sync::MutexGuard<'_, Shared> {
		self.shared.lock().unwrap_or_else(|P| P.into_inner())
	}
}

impl DockSystem {
	pub fn start(OnEvent: impl Fn(SystemEvent) + Send + 'static) -> anyhow::Result<DockSystem> {

		let shared = Arc::new(Mutex::new(Shared::default()));
		let Fullscreen = Arc::new(AtomicBool::new(false));
		let (Tx, Rx) = std::sync::mpsc::channel::<Result<isize, String>>();
		let (S2, F2) = (shared.clone(), Fullscreen.clone());
		let (EndTx, Ended) = std::sync::mpsc::channel::<()>();
		install_panic_cleanup();
		let Thread = std::thread::Builder::new().name("fw-dock-system".into()).spawn(move || {
			let ctx = Box::new(Ctx {
				on_event: Box::new(OnEvent),
				shared: S2,
				fullscreen: F2,
				band: Band::new(),
				register_tries: 0,
				other_register_tries: 0,
				retry_armed: false,
				retry_round: false,
				home_gave_up: false,
				others_gave_up: false,
				shell: ModeWatch::new(&SystemLook),
				started: std::time::Instant::now(),
				last_monitor: None,
				last_all: Vec::new(),
				ticks: 0,
				layout_pending: false,
				tray_at_registration: None,
				edge_seen: (false, None, None),
				others: Vec::new(),
				shell_hooked: false,
				display_off: false,
				wake_pending: false,
				band_deferred: false,
			});
			run(ctx, Tx);
			let _ = EndTx.send(());
		})?;
		match Rx.recv_timeout(Duration::from_secs(5)) {
			Ok(Ok(Hwnd)) => Ok(DockSystem { hwnd: Hwnd, shared, fullscreen: Fullscreen, thread: Some(Thread), ended: Ended }),
			Ok(Err(E)) => Err(anyhow::anyhow!(E)),
			Err(E) => Err(anyhow::anyhow!("the dock's system window did not start: {E}")),
		}

	}

	pub fn reserve(&self, ThicknessPx: i32) {
		self.reserve_on(Some(ThicknessPx), DockEdge::Bottom);
	}

	pub fn reserve_on(&self, ThicknessPx: Option<i32>, Edge: DockEdge) {

		{
			let mut shared = self.shared.lock().unwrap_or_else(|P| P.into_inner());
			shared.want = ThicknessPx.map(|T| T.max(1));
			shared.edge = Edge;
		}
		self.post_reserve();

	}

	pub fn release(&self) {

		self.shared.lock().unwrap_or_else(|P| P.into_inner()).want = None;
		self.post_reserve();

	}

	fn post_reserve(&self) {

		use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
		use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
		unsafe {
			let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_RESERVE, WPARAM(0), LPARAM(0));
		}

	}

	pub fn band(&self) -> Option<Rect> {
		self.shared.lock().unwrap_or_else(|P| P.into_inner()).band
	}

	pub fn placement_area(&self) -> Option<(MonitorInfo, Rect)> {

		let M = primary_monitor()?;
		let shared = self.shared.lock().unwrap_or_else(|P| P.into_inner());
		let band = edge_band().or(shared.band).or(own_band());
		let Edge = band.map_or(shared.edge, |b| if b.width() < b.height() { DockEdge::Right } else { DockEdge::Bottom });
		Some((M, placement_area_on_edge(M.work, band, M.rect, Edge)))

	}

	pub fn fullscreen(&self) -> bool {
		self.fullscreen.load(Ordering::Relaxed)
	}
}

impl Drop for DockSystem {
	fn drop(&mut self) {

		use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
		use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
		unsafe {
			let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
		}
		if let Some(T) = self.thread.take()
			&& T.thread().id() != std::thread::current().id()
		{
			if !matches!(self.ended.recv_timeout(END_WAIT), Err(std::sync::mpsc::RecvTimeoutError::Timeout)) {
				let _ = T.join();
			} else {
				log::warn!("dock: the system window did not end in {END_WAIT:?}; the toolbar band may stay until Explorer notices");
			}
		}

	}
}

fn install_panic_cleanup() {

	static ONCE: std::sync::Once = std::sync::Once::new();
	ONCE.call_once(|| {
		let Previous = std::panic::take_hook();
		std::panic::set_hook(Box::new(move |Info| {
			remove_registered_bar();
			Previous(Info);
		}));
	});

}

fn remove_registered_bar() {

	let H = BAR_WINDOW.swap(0, Ordering::SeqCst);
	if H != 0 {
		let mut D = bar_data(windows::Win32::Foundation::HWND(H as *mut _));
		unsafe { remove_bar_message(&mut D) };
	}
	let Others = OTHER_BAR_WINDOWS.try_lock().map(|mut G| std::mem::take(&mut *G)).unwrap_or_default();
	for H in Others {
		let mut D = bar_data(windows::Win32::Foundation::HWND(H as *mut _));
		unsafe { remove_bar_message(&mut D) };
	}

}

fn taskbar_created() -> u32 {

	static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
	*ID.get_or_init(|| unsafe { windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!("TaskbarCreated")) })

}

fn shellhook_msg() -> u32 {

	static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
	*ID.get_or_init(|| unsafe { windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!("SHELLHOOK")) })

}

thread_local! {
	static EXPLORER_TRAY: std::cell::Cell<Option<(isize, u32)>> = const { std::cell::Cell::new(None) };
	static PROBE_PAUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn probe_paused() -> bool {
	PROBE_PAUSED.with(std::cell::Cell::get)
}

fn set_probe_paused(Paused: bool) {
	PROBE_PAUSED.with(|c| c.set(Paused));
}

const BAR_SEND_MS: u32 = 4000;

fn explorer_tray() -> Option<(isize, u32)> {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
	if let Some((Hwnd, Pid)) = EXPLORER_TRAY.with(std::cell::Cell::get) {
		let mut Now = 0u32;
		if unsafe { GetWindowThreadProcessId(HWND(Hwnd as *mut _), Some(&mut Now)) } != 0 && Now == Pid {
			return Some((Hwnd, Pid));
		}
	}
	let Found = explorer_tray_id().map(|T| (T.hwnd, T.pid));
	EXPLORER_TRAY.with(|c| c.set(Found));
	Found

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SendOutcome {
	Answered(usize),
	TimedOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirectDecision {
	UseDirect,
	UseShell32,
	RetryLater,
}

static DIRECT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

fn decide_direct(Current: u8, Paused: bool, Probe: Option<(SendOutcome, bool)>) -> (u8, bool, DirectDecision) {
	match Current {
		1 => (1, false, DirectDecision::UseDirect),
		2 => (2, false, DirectDecision::UseShell32),
		_ if Paused => (0, true, DirectDecision::RetryLater),
		_ => match Probe {
			Some((SendOutcome::Answered(Ans), Sane)) if Ans != 0 && Sane => (1, false, DirectDecision::UseDirect),
			Some((SendOutcome::Answered(_), _)) => (2, false, DirectDecision::UseShell32),
			Some((SendOutcome::TimedOut, _)) | None => (0, true, DirectDecision::RetryLater),
		},
	}
}

fn removal_tries_direct(DirectState: u8, HasExplorerTray: bool) -> bool {
	DirectState == 1 && HasExplorerTray
}

fn sane_taskbar_rect(Rc: &windows::Win32::Foundation::RECT) -> bool {
	Rc.right > Rc.left && Rc.bottom > Rc.top
}

fn direct_decision(Tray: isize, Pid: u32, UsePause: bool) -> DirectDecision {

	let Cur = DIRECT.load(Ordering::Relaxed);
	let Paused = UsePause && probe_paused();
	if Cur == 1 || Cur == 2 || Paused {
		let (_, NextPaused, Decision) = decide_direct(Cur, Paused, None);
		if UsePause {
			set_probe_paused(NextPaused);
		}
		return Decision;
	}
	let mut D = windows::Win32::UI::Shell::APPBARDATA { cbSize: size_of::<windows::Win32::UI::Shell::APPBARDATA>() as u32, ..Default::default() };
	let Outcome = unsafe { send_to_explorer(Tray, Pid, windows::Win32::UI::Shell::ABM_GETTASKBARPOS, &mut D) };
	let (Next, NextPaused, Decision) = decide_direct(Cur, false, Some((Outcome, sane_taskbar_rect(&D.rc))));
	if Next != Cur {
		if Next == 2 {
			log::warn!("dock: Explorer did not answer a toolbar message sent to it directly on this Windows; shell32's own call is used");
		}
		DIRECT.store(Next, Ordering::Relaxed);
	}
	if UsePause {
		set_probe_paused(NextPaused);
	}
	Decision

}

unsafe fn bar_message(Msg: u32, D: &mut windows::Win32::UI::Shell::APPBARDATA) -> usize {
	match explorer_tray() {
		Some((Tray, Pid)) => match direct_decision(Tray, Pid, true) {
			DirectDecision::UseDirect => match unsafe { send_to_explorer(Tray, Pid, Msg, D) } {
				SendOutcome::Answered(V) => V,
				SendOutcome::TimedOut => 0,
			},
			DirectDecision::UseShell32 => unsafe { windows::Win32::UI::Shell::SHAppBarMessage(Msg, D) },
			DirectDecision::RetryLater => 0,
		},
		None => unsafe { windows::Win32::UI::Shell::SHAppBarMessage(Msg, D) },
	}
}

unsafe fn remove_bar_message(D: &mut windows::Win32::UI::Shell::APPBARDATA) {

	let Tray = explorer_tray();
	if removal_tries_direct(DIRECT.load(Ordering::Relaxed), Tray.is_some())
		&& let Some((Tray, Pid)) = Tray
		&& matches!(unsafe { send_to_explorer(Tray, Pid, windows::Win32::UI::Shell::ABM_REMOVE, D) }, SendOutcome::Answered(_))
	{
		return;
	}
	unsafe { windows::Win32::UI::Shell::SHAppBarMessage(windows::Win32::UI::Shell::ABM_REMOVE, D) };

}

pub(crate) fn explorer_state_message(Msg: u32, Lparam: isize) -> Option<usize> {

	let (Tray, Pid) = explorer_tray()?;
	let mut D = windows::Win32::UI::Shell::APPBARDATA {
		cbSize: size_of::<windows::Win32::UI::Shell::APPBARDATA>() as u32,
		hWnd: windows::Win32::Foundation::HWND(Tray as *mut _),
		lParam: windows::Win32::Foundation::LPARAM(Lparam),
		..Default::default()
	};
	match direct_decision(Tray, Pid, false) {
		DirectDecision::UseDirect => match unsafe { send_to_explorer(Tray, Pid, Msg, &mut D) } {
			SendOutcome::Answered(V) => Some(V),
			SendOutcome::TimedOut => None,
		},
		DirectDecision::UseShell32 => Some(unsafe { windows::Win32::UI::Shell::SHAppBarMessage(Msg, &mut D) }),
		DirectDecision::RetryLater => None,
	}

}

unsafe fn send_to_explorer(Tray: isize, Pid: u32, Msg: u32, D: &mut windows::Win32::UI::Shell::APPBARDATA) -> SendOutcome {

	use crate::tray_wire::appbar::{ABD_LEN, AbMessage, AppBarLayout, AppBarRequest, reply};
	use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
	use windows::Win32::System::DataExchange::COPYDATASTRUCT;
	use windows::Win32::UI::Shell::{ABM_GETTASKBARPOS, ABM_QUERYPOS, ABM_SETPOS, SHAllocShared, SHFreeShared, SHLockShared, SHUnlockShared};
	use windows::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COPYDATA};
	let mut Req = AppBarRequest {
		layout: AppBarLayout::V3,
		abd_cb_size: ABD_LEN as u32,
		hwnd: D.hWnd.0 as usize as u32,
		callback_message: D.uCallbackMessage,
		edge: D.uEdge,
		rect: crate::tray_wire::Rect { left: D.rc.left, top: D.rc.top, right: D.rc.right, bottom: D.rc.bottom },
		lparam: D.lParam.0 as i64,
		message: AbMessage::from_u32(Msg),
		shared_memory: 0,
		source_pid: Pid,
		trailing_len: 0,
	};
	let WantsAnswer = matches!(Msg, ABM_QUERYPOS | ABM_SETPOS | ABM_GETTASKBARPOS);
	let shared = if WantsAnswer {
		let Abd = Req.encode();
		let H = unsafe { SHAllocShared(Some(Abd.as_ptr() as *const _), ABD_LEN as u32, Pid) };
		if H.is_invalid() {
			return SendOutcome::TimedOut;
		}
		Req.shared_memory = H.0 as isize as i64;
		Some(H)
	} else {
		None
	};
	let Block = Req.encode();
	let Cds = COPYDATASTRUCT { dwData: crate::tray_wire::DW_APPBAR, cbData: Block.len() as u32, lpData: Block.as_ptr() as *mut _ };
	let mut Answer = 0usize;
	let Sent = unsafe { SendMessageTimeoutW(HWND(Tray as *mut _), WM_COPYDATA, WPARAM(D.hWnd.0 as usize), LPARAM(&Cds as *const _ as isize), SMTO_ABORTIFHUNG, BAR_SEND_MS, Some(&mut Answer)) };
	if let Some(H) = shared {
		if Sent.0 != 0 {
			unsafe {
				let P = SHLockShared(H, Pid);
				if P.is_null() {
					Answer = 0;
				} else {
					if let Some((Edge, Rc)) = reply(std::slice::from_raw_parts(P as *const u8, ABD_LEN)) {
						D.uEdge = Edge;
						D.rc = windows::Win32::Foundation::RECT { left: Rc.left, top: Rc.top, right: Rc.right, bottom: Rc.bottom };
					}
					let _ = SHUnlockShared(P);
				}
			}
		}
		unsafe {
			let _ = SHFreeShared(H, Pid);
		}
	}
	if Sent.0 == 0 {
		log::warn!("dock: Explorer did not take a toolbar message ({}) in {BAR_SEND_MS} ms", AbMessage::from_u32(Msg).name());
		EXPLORER_TRAY.with(|c| c.set(None));
		return SendOutcome::TimedOut;
	}
	SendOutcome::Answered(Answer)

}

fn bar_data(Hwnd: windows::Win32::Foundation::HWND) -> windows::Win32::UI::Shell::APPBARDATA {
	windows::Win32::UI::Shell::APPBARDATA { cbSize: size_of::<windows::Win32::UI::Shell::APPBARDATA>() as u32, hWnd: Hwnd, uCallbackMessage: WM_BAR, ..Default::default() }
}

fn secondary_taskbars() -> Vec<Rect> {

	use windows::Win32::Foundation::{HWND, RECT};
	use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetWindowRect};
	use windows::core::w;
	let mut Out = Vec::new();
	let mut After: Option<HWND> = None;
	for _ in 0..16 {
		let Ok(H) = (unsafe { FindWindowExW(None, After, w!("Shell_SecondaryTrayWnd"), None) }) else { break };
		if H.0.is_null() {
			break;
		}
		let mut R = RECT::default();
		if unsafe { GetWindowRect(H, &mut R) }.is_ok() {
			Out.push(Rect::new(R.left, R.top, R.right, R.bottom));
		}
		After = Some(H);
	}
	Out

}

fn untrim_autohidden(Asked: Rect, Got: Rect, Bars: &[Rect], Edge: DockEdge) -> Rect {

	let Across = |b: &Rect| match Edge {
		DockEdge::Bottom => b.left < Asked.right && b.right > Asked.left && b.right - b.left >= (Asked.right - Asked.left) / 2,
		DockEdge::Right => b.top < Asked.bottom && b.bottom > Asked.top && b.bottom - b.top >= (Asked.bottom - Asked.top) / 2,
	};
	let (Cut, Thick): (i32, fn(&Rect) -> i32) = match Edge {
		DockEdge::Bottom => (Asked.bottom - Got.bottom, |b| b.bottom - b.top),
		DockEdge::Right => (Asked.right - Got.right, |b| b.right - b.left),
	};
	if Cut <= 0 || !Bars.iter().any(|b| Across(b) && (Thick(b) - Cut).abs() <= 1) {
		return Got;
	}
	match Edge {
		DockEdge::Bottom => Rect::new(Got.left, Got.top, Got.right, Asked.bottom),
		DockEdge::Right => Rect::new(Got.left, Got.top, Asked.right, Got.bottom),
	}

}

struct RealBar {
	hwnd: windows::Win32::Foundation::HWND,
	edge: DockEdge,
	other: bool,
}

impl RealBar {
	fn home(Hwnd: windows::Win32::Foundation::HWND, Edge: DockEdge) -> RealBar {
		RealBar { hwnd: Hwnd, edge: Edge, other: false }
	}

	fn note(&self, Held: bool) {

		let H = self.hwnd.0 as isize;
		if self.other {
			let mut G = OTHER_BAR_WINDOWS.lock().unwrap_or_else(|P| P.into_inner());
			G.retain(|X| *X != H);
			if Held {
				G.push(H);
			}
		} else {
			BAR_WINDOW.store(if Held { H } else { 0 }, Ordering::SeqCst);
		}

	}
}

impl AppBarCalls for RealBar {
	fn register(&mut self) -> bool {

		let mut D = bar_data(self.hwnd);
		if unsafe { bar_message(windows::Win32::UI::Shell::ABM_NEW, &mut D) } == 0 {
			return false;
		}
		self.note(true);
		true

	}

	fn query(&mut self, Edge: Rect) -> Rect {

		let mut D = bar_data(self.hwnd);
		D.uEdge = match self.edge {
			DockEdge::Bottom => windows::Win32::UI::Shell::ABE_BOTTOM,
			DockEdge::Right => windows::Win32::UI::Shell::ABE_RIGHT,
		};
		D.rc = windows::Win32::Foundation::RECT { left: Edge.left, top: Edge.top, right: Edge.right, bottom: Edge.bottom };
		unsafe { bar_message(windows::Win32::UI::Shell::ABM_QUERYPOS, &mut D) };
		let Got = rect_of(D.rc);
		if self.other && crate::taskbar_autohide::get() == Some(true) {
			return untrim_autohidden(Edge, Got, &secondary_taskbars(), self.edge);
		}
		Got

	}

	fn set_pos(&mut self, Rc: Rect) {

		let mut D = bar_data(self.hwnd);
		D.uEdge = match self.edge {
			DockEdge::Bottom => windows::Win32::UI::Shell::ABE_BOTTOM,
			DockEdge::Right => windows::Win32::UI::Shell::ABE_RIGHT,
		};
		D.rc = windows::Win32::Foundation::RECT { left: Rc.left, top: Rc.top, right: Rc.right, bottom: Rc.bottom };
		unsafe { bar_message(windows::Win32::UI::Shell::ABM_SETPOS, &mut D) };

	}

	fn remove(&mut self) {

		let mut D = bar_data(self.hwnd);
		unsafe { bar_message(windows::Win32::UI::Shell::ABM_REMOVE, &mut D) };
		self.note(false);

	}
}

fn waits_for_fullscreen(Held: bool, Wanted: bool, Fullscreen: bool) -> bool {
	Held && Wanted && Fullscreen
}

unsafe fn apply_reservation(Hwnd: windows::Win32::Foundation::HWND, ctx: &mut Ctx) {

	use windows::Win32::UI::WindowsAndMessaging::SetTimer;
	let PausedBefore = probe_paused() && ctx.retry_armed;
	let HostOwns = own_band().is_some();
	let (Want, Edge) = {
		let shared = ctx.shared();
		(if APPBAR_SUPPRESSED.load(Ordering::SeqCst) || HostOwns { None } else { shared.want }, shared.edge)
	};
	if !ctx.retry_round {
		ctx.home_gave_up = false;
		ctx.others_gave_up = false;
	}
	if Want.is_none() {
		ctx.register_tries = 0;
	}
	ctx.band_deferred = waits_for_fullscreen(ctx.band.registered(), Want.is_some(), super::fullscreen::on_primary());
	if ctx.band_deferred {
		return;
	}
	let View = primary_monitor().map(|M| (M.rect, M.work));
	let Applied = ctx.band.apply_on(&mut RealBar::home(Hwnd, Edge), Want, View, Edge);
	APPBAR_HELD.store(ctx.band.registered(), Ordering::SeqCst);
	if !ctx.band.registered() {
		ctx.tray_at_registration = None;
		let Stale = ctx.shared().band.take().is_some();
		if Stale && Applied != Applied::Released {
			ctx.emit(SystemEvent::LayoutChanged);
		}
	}
	match Applied {
		Applied::Set(Granted) => {
			if ctx.register_tries > 0 {
				log::info!("dock: reserved {Granted:?} after {} retry(s)", ctx.register_tries);
			}
			ctx.register_tries = 0;
			if ctx.tray_at_registration.is_none() {
				ctx.tray_at_registration = explorer_tray_id();
			}
			ctx.shared().band = Some(Granted);
			log::debug!("dock: reserved {Granted:?}");
			ctx.emit(SystemEvent::LayoutChanged);
		}
		Applied::Released => {
			ctx.shared().band = None;
			ctx.emit(SystemEvent::LayoutChanged);
		}
		Applied::RegisterFailed => {
			if !PausedBefore && !(ctx.retry_round && ctx.home_gave_up) {
				ctx.register_tries += 1;
				if ctx.register_tries < MAX_REGISTER_TRIES {
					let Delay = retry_delay_ms(ctx.register_tries);
					log::debug!("dock: the desktop toolbar was refused (try {}), again in {Delay} ms", ctx.register_tries);
					if !ctx.retry_armed {
						unsafe { SetTimer(Some(Hwnd), 3usize, Delay, None) };
						ctx.retry_armed = true;
					}
				} else {
					log::warn!("dock: the desktop toolbar could not be registered ({} tries); it is tried again at the next change of the screen or of the taskbar", ctx.register_tries);
					ctx.register_tries = 0;
					ctx.home_gave_up = true;
				}
			}
		}
		Applied::Unchanged => {}
	}
	unsafe { apply_other_bands(Hwnd, ctx, Edge, PausedBefore) };
	if !ctx.retry_armed {
		set_probe_paused(false);
	}

}

unsafe fn apply_other_bands(System: windows::Win32::Foundation::HWND, ctx: &mut Ctx, Edge: DockEdge, PausedBefore: bool) {

	use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, SetTimer};
	let Want = if APPBAR_SUPPRESSED.load(Ordering::SeqCst) || own_band().is_some() { Vec::new() } else { other_want() };
	if Want.is_empty() {
		ctx.other_register_tries = 0;
	}
	if Want.is_empty() && ctx.others.is_empty() {
		return;
	}
	let Displays = super::monitors::displays();
	let Present: Vec<String> = Displays.iter().filter(|D| !D.primary).map(|D| D.name.clone()).collect();
	let Held: Vec<String> = ctx.others.iter().map(|O| O.monitor.clone()).collect();
	let (Go, Come) = other_bands_plan(&Held, &Want, &Present);
	let mut Changed = false;
	for M in &Go {
		if let Some(I) = ctx.others.iter().position(|O| O.monitor == *M) {
			let mut O = ctx.others.remove(I);
			let Hwnd = windows::Win32::Foundation::HWND(O.hwnd as *mut _);
			if O.band.apply(&mut RealBar { hwnd: Hwnd, edge: Edge, other: true }, None, None) == Applied::Released {
				Changed = true;
			}
			unsafe {
				let _ = DestroyWindow(Hwnd);
			}
			log::debug!("dock: the band on {M} is given back");
		}
	}
	for M in Come {
		match unsafe { other_bar_window(System) } {
			Some(Hwnd) => ctx.others.push(OtherBar { monitor: M, hwnd: Hwnd, band: Band::new(), recovery: BandRecovery::default() }),
			None => log::warn!("dock: no window for the band on {M}; that monitor's work area stays as it is"),
		}
	}
	let mut Refused = false;
	for O in ctx.others.iter_mut() {
		let Some(Thickness) = Want.iter().find(|(M, _)| *M == O.monitor).map(|(_, T)| (*T).max(1)) else { continue };
		let Some(D) = Displays.iter().find(|D| D.name == O.monitor) else { continue };
		let Hwnd = windows::Win32::Foundation::HWND(O.hwnd as *mut _);
		match O.band.apply_on(&mut RealBar { hwnd: Hwnd, edge: Edge, other: true }, Some(Thickness), Some((D.info.rect, D.info.work)), Edge) {
			Applied::Set(Granted) => {
				log::debug!("dock: reserved {Granted:?} on {}", O.monitor);
				Changed = true;
			}
			Applied::RegisterFailed => Refused = true,
			Applied::Released => Changed = true,
			Applied::Unchanged => {}
		}
	}
	if Changed {
		ctx.emit(SystemEvent::LayoutChanged);
	}
	if Refused {
		if !PausedBefore && !(ctx.retry_round && ctx.others_gave_up) {
			ctx.other_register_tries += 1;
			if ctx.other_register_tries < MAX_REGISTER_TRIES {
				let Delay = retry_delay_ms(ctx.other_register_tries);
				if !ctx.retry_armed {
					unsafe { SetTimer(Some(System), 3usize, Delay, None) };
					ctx.retry_armed = true;
				}
			} else {
				log::warn!("dock: a secondary monitor's toolbar could not be registered ({} tries); it is tried again at the next change of the screen or of the taskbar", ctx.other_register_tries);
				ctx.other_register_tries = 0;
				ctx.others_gave_up = true;
			}
		}
	} else {
		if ctx.other_register_tries > 0 && Changed {
			log::info!("dock: secondary monitor bands reserved after {} retry(s)", ctx.other_register_tries);
		}
		ctx.other_register_tries = 0;
	}

}

unsafe fn other_bar_window(System: windows::Win32::Foundation::HWND) -> Option<isize> {

	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, GWLP_USERDATA, RegisterClassExW, SetWindowLongPtrW, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
	use windows::core::w;
	unsafe {
		let Hinst = GetModuleHandleW(None).ok()?;
		let Class = w!("FoldwickDockBand");
		let Wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(other_bar_proc), hInstance: Hinst.into(), lpszClassName: Class, ..Default::default() };
		RegisterClassExW(&Wc);
		let Hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, Class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(Hinst.into()), None).ok()?;
		SetWindowLongPtrW(Hwnd, GWLP_USERDATA, System.0 as isize);
		Some(Hwnd.0 as isize)
	}

}

unsafe extern "system" fn other_bar_proc(Hwnd: windows::Win32::Foundation::HWND, Msg: u32, Wp: windows::Win32::Foundation::WPARAM, Lp: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {

	use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
	use windows::Win32::UI::WindowsAndMessaging::{DefWindowProcW, GWLP_USERDATA, GetWindowLongPtrW, PostMessageW};
	unsafe {
		if Msg == WM_BAR && Wp.0 <= 1 {
			let System = GetWindowLongPtrW(Hwnd, GWLP_USERDATA);
			if System != 0 {
				let _ = PostMessageW(Some(HWND(System as *mut _)), WM_RESERVE, WPARAM(0), LPARAM(0));
			}
			return LRESULT(0);
		}
		DefWindowProcW(Hwnd, Msg, Wp, Lp)
	}

}

fn explorer_tray_id() -> Option<TrayId> {

	let Live = fw_shellguard::win::tbwin::list_taskbar_windows().ok()?;
	Live.iter().find(|W| W.class == fw_shellguard::tbmodel::PRIMARY && W.explorer && W.start != 0).map(|W| TrayId { hwnd: W.handle, pid: W.pid, start: W.start })

}

fn watch_shell(ctx: &mut Ctx, Cause: Cause) {

	let Now = ctx.started.elapsed().as_millis() as u64;
	if let Seen::Changed { mode: Mode, mode_changed: ModeChanged } = ctx.shell.check(&SystemLook, Now, Cause) {
		log::info!("shell host: the shell window changed, mode {}{}", Mode.name(), if ModeChanged { " (the mode changed)" } else { "" });
		ctx.emit(SystemEvent::ShellChanged(Mode));
	}
	if ctx.shell.mode() == crate::shellhost::ShellMode::Shell {
		crate::shellhost::shellhook::ensure_taskman_if_missing();
	}

}

fn shellhook_may_toggle_fullscreen(Code: usize) -> bool {
	matches!(
		Code,
		2usize
			| 4usize
			| 0x8004usize
			| 0x0035usize
			| 0x0036usize
	)
}

unsafe extern "system" fn on_fullscreen_event(
	_hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
	Event: u32,
	Hwnd: windows::Win32::Foundation::HWND,
	IdObject: i32,
	IdChild: i32,
	_thread: u32,
	_time: u32,
) {

	if IdObject != 0 || IdChild != 0 || Hwnd.is_invalid() {
		return;
	}
	if Event == windows::Win32::UI::WindowsAndMessaging::EVENT_SYSTEM_FOREGROUND {
		crate::switcher::mru::used(Hwnd.0 as isize);
	}
	request_fullscreen_check();

}

fn display_power_state(Data: &[u8]) -> Option<u32> {

	let Bytes: [u8; 4] = Data.get(..4)?.try_into().ok()?;
	Some(u32::from_le_bytes(Bytes))

}

fn display_power_woke(WasOff: &mut bool, State: u32) -> bool {
	match State {
		0u32 => {
			*WasOff = true;
			false
		}
		1u32 => std::mem::replace(WasOff, false),
		_ => false,
	}
}

fn run(ctx: Box<Ctx>, Tx: std::sync::mpsc::Sender<Result<isize, String>>) {

	use windows::Win32::Foundation::HANDLE;
	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::System::Power::{RegisterPowerSettingNotification, UnregisterPowerSettingNotification};
	use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
	use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
	use windows::Win32::UI::WindowsAndMessaging::{
		CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DispatchMessageW, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
		EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, GetMessageW, MSG, RegisterClassExW, RegisterShellHookWindow, SetTimer,
		TranslateMessage, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
	};
	use windows::core::w;
	let _ = shellhook_msg();
	unsafe {
		let Hinst = match GetModuleHandleW(None) {
			Ok(H) => H,
			Err(E) => {
				let _ = Tx.send(Err(format!("module handle: {E}")));
				return;
			}
		};
		let Class = w!("FoldwickDockSystem");
		let Wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: Hinst.into(), lpszClassName: Class, ..Default::default() };
		RegisterClassExW(&Wc);
		let Raw = Box::into_raw(ctx);
		let Hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, Class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(Hinst.into()), Some(Raw as *const _));
		let Hwnd = match Hwnd {
			Ok(H) => H,
			Err(E) => {
				drop(Box::from_raw(Raw));
				let _ = Tx.send(Err(format!("the dock's system window: {E}")));
				return;
			}
		};
		if RegisterShellHookWindow(Hwnd).as_bool() {
			(&mut *Raw).shell_hooked = true;
		}
		let DisplayPower = RegisterPowerSettingNotification(HANDLE(Hwnd.0), &GUID_CONSOLE_DISPLAY_STATE, DEVICE_NOTIFY_WINDOW_HANDLE);
		SetTimer(Some(Hwnd), 1usize, 500u32, None);
		SYSTEM_WINDOW.store(Hwnd.0 as isize, Ordering::SeqCst);
		let FsRanges = [
			(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
			(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
			(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
		];
		let FsHooks: Vec<_> = FsRanges
			.iter()
			.map(|&(a, b)| SetWinEventHook(a, b, None, Some(on_fullscreen_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS))
			.collect();
		let _ = Tx.send(Ok(Hwnd.0 as isize));
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
		for H in FsHooks {
			if !H.is_invalid() {
				let _ = UnhookWinEvent(H);
			}
		}
		if let Ok(P) = DisplayPower {
			let _ = UnregisterPowerSettingNotification(P);
		}
	}

}

unsafe extern "system" fn wndproc(Hwnd: windows::Win32::Foundation::HWND, Msg: u32, Wp: windows::Win32::Foundation::WPARAM, Lp: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {

	use windows::Win32::Foundation::LRESULT;
	use windows::Win32::System::Power::POWERBROADCAST_SETTING;
	use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
	use windows::Win32::UI::WindowsAndMessaging::{
		CREATESTRUCTW, DefWindowProcW, DeregisterShellHookWindow, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, KillTimer,
		PBT_POWERSETTINGCHANGE, PostQuitMessage, SetTimer, SetWindowLongPtrW, WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION,
		WM_NCCREATE, WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_THEMECHANGED, WM_TIMECHANGE, WM_TIMER,
	};

	unsafe {
		if Msg == WM_NCCREATE {
			let Cs = &*(Lp.0 as *const CREATESTRUCTW);
			SetWindowLongPtrW(Hwnd, GWLP_USERDATA, Cs.lpCreateParams as isize);
			return DefWindowProcW(Hwnd, Msg, Wp, Lp);
		}
		let Ptr = GetWindowLongPtrW(Hwnd, GWLP_USERDATA) as *mut Ctx;
		if Ptr.is_null() {
			return DefWindowProcW(Hwnd, Msg, Wp, Lp);
		}
		if Msg == WM_DESTROY {
			let mut ctx = Box::from_raw(Ptr);
			SetWindowLongPtrW(Hwnd, GWLP_USERDATA, 0);
			SYSTEM_WINDOW.store(0, Ordering::SeqCst);
			FS_CHECK_QUEUED.store(false, Ordering::Release);
			if ctx.shell_hooked {
				let _ = DeregisterShellHookWindow(Hwnd);
			}
			ctx.band.apply(&mut RealBar::home(Hwnd, DockEdge::Bottom), None, None);
			for mut O in std::mem::take(&mut ctx.others) {
				let Other = windows::Win32::Foundation::HWND(O.hwnd as *mut _);
				O.band.apply(&mut RealBar { hwnd: Other, edge: DockEdge::Bottom, other: true }, None, None);
				let _ = DestroyWindow(Other);
			}
			APPBAR_HELD.store(false, Ordering::SeqCst);
			ctx.shared().band = None;
			drop(ctx);
			PostQuitMessage(0);
			return LRESULT(0);
		}
		let ctx = &mut *Ptr;
		let ScheduleLayout = |ctx: &mut Ctx| {
			if !ctx.layout_pending {
				ctx.layout_pending = true;
				SetTimer(Some(Hwnd), 2usize, 150u32, None);
			}
		};
		if Msg == taskbar_created() {
			let Registered = ctx.band.registered();
			let Restart = announcement_is_restart(Registered, ctx.tray_at_registration, if Registered { explorer_tray_id() } else { None });
			if Restart {
				ctx.band.announced();
				for O in ctx.others.iter_mut() {
					O.band.announced();
				}
				ctx.tray_at_registration = None;
				let _ = KillTimer(Some(Hwnd), 3usize);
				ctx.retry_armed = false;
				set_probe_paused(false);
				ctx.register_tries = 0;
				ctx.other_register_tries = 0;
				ctx.shared().band = None;
				apply_reservation(Hwnd, ctx);
				ScheduleLayout(ctx);
			} else {
				log::debug!("dock: TaskbarCreated from another program; Explorer's taskbar is the same one, the band stays");
			}
			watch_shell(ctx, Cause::Announced);
			return LRESULT(0);
		}
		let Sh = shellhook_msg();
		if Sh != 0 && Msg == Sh {
			if shellhook_may_toggle_fullscreen(Wp.0) {
				request_fullscreen_check();
			}
			if Wp.0 == 16usize {
				ctx.emit(SystemEvent::WindowChangedMonitor);
			}
			return LRESULT(0);
		}
		match Msg {
			WM_CHECK_FULLSCREEN => {
				FS_CHECK_QUEUED.store(false, Ordering::Release);
				if !check_fullscreen(ctx) && WATCH_ALL.load(Ordering::Relaxed) {
					ctx.emit(SystemEvent::FullscreenHint);
				}
				LRESULT(0)
			}
			WM_RESERVE => {
				apply_reservation(Hwnd, ctx);
				let Edge = (APPBAR_SUPPRESSED.load(Ordering::SeqCst), edge_band(), own_band());
				if Edge != ctx.edge_seen {
					ctx.edge_seen = Edge;
					ctx.emit(SystemEvent::LayoutChanged);
				}
				LRESULT(0)
			}
			WM_BAR => {
				match Wp.0 {
					0 | 1 => {
						apply_reservation(Hwnd, ctx);
						ScheduleLayout(ctx);
					}
					2 => {
						let _ = check_fullscreen(ctx);
					}
					_ => {}
				}
				LRESULT(0)
			}
			WM_DISPLAYCHANGE => {
				ctx.wake_pending = true;
				ScheduleLayout(ctx);
				LRESULT(0)
			}
			WM_SETTINGCHANGE => {
				if Wp.0 == 0x002Fusize {
					ScheduleLayout(ctx);
				} else if Wp.0 == 0 && Lp.0 != 0 {
					let Name = windows::core::PCWSTR(Lp.0 as *const u16).to_string().unwrap_or_default();
					match Name.as_str() {
						"ImmersiveColorSet" => ctx.emit(SystemEvent::ThemeChanged),
						"TraySettings" | "WindowMetrics" => ScheduleLayout(ctx),
						_ => {}
					}
				}
				DefWindowProcW(Hwnd, Msg, Wp, Lp)
			}
			WM_THEMECHANGED | 0x0320u32 => {
				ctx.emit(SystemEvent::ThemeChanged);
				DefWindowProcW(Hwnd, Msg, Wp, Lp)
			}
			WM_TIMECHANGE => {
				ctx.emit(SystemEvent::TimeChanged);
				LRESULT(0)
			}
			WM_POWERBROADCAST => {
				if Wp.0 == 0x0012usize {
					ctx.wake_pending = true;
					ctx.emit(SystemEvent::TimeChanged);
					ScheduleLayout(ctx);
				} else if Wp.0 as u32 == PBT_POWERSETTINGCHANGE && Lp.0 != 0 {
					let S = &*(Lp.0 as *const POWERBROADCAST_SETTING);
					if S.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
						let Data = std::slice::from_raw_parts(S.Data.as_ptr(), S.DataLength as usize);
						if display_power_state(Data).is_some_and(|St| display_power_woke(&mut ctx.display_off, St)) {
							ctx.wake_pending = true;
							ScheduleLayout(ctx);
						}
					}
				}
				LRESULT(1)
			}
			WM_TIMER => {
				match Wp.0 {
					2usize => {
						let _ = KillTimer(Some(Hwnd), 2usize);
						ctx.layout_pending = false;
						let Woke = std::mem::take(&mut ctx.wake_pending);
						apply_reservation(Hwnd, ctx);
						ctx.last_monitor = primary_monitor();
						ctx.emit(SystemEvent::LayoutChanged);
						if Woke {
							ctx.emit(SystemEvent::DisplayWake);
						}
					}
					3usize => {
						let _ = KillTimer(Some(Hwnd), 3usize);
						ctx.retry_armed = false;
						set_probe_paused(false);
						ctx.retry_round = true;
						apply_reservation(Hwnd, ctx);
						ctx.retry_round = false;
					}

					1usize => {
						let _ = check_fullscreen(ctx);
						if ctx.band_deferred && !ctx.fullscreen.load(Ordering::Relaxed) {
							apply_reservation(Hwnd, ctx);
							ScheduleLayout(ctx);
						}
						ctx.ticks = ctx.ticks.wrapping_add(1);
						if ctx.ticks.is_multiple_of(4) {
							watch_shell(ctx, Cause::Tick);
							let Now = primary_monitor();
							if Now != ctx.last_monitor && !ctx.layout_pending {
								ctx.last_monitor = Now;
								ScheduleLayout(ctx);
							}
							if WATCH_ALL.load(Ordering::Relaxed) {
								let Displays = super::monitors::displays();
								if renew_lost_bands(ctx, &Displays) {
									apply_reservation(Hwnd, ctx);
								}
								let All: Vec<MonitorInfo> = Displays.into_iter().map(|D| D.info).collect();
								if All != ctx.last_all {
									let First = ctx.last_all.is_empty();
									ctx.last_all = All;
									if !First && !ctx.layout_pending {
										ScheduleLayout(ctx);
									}
								}
							} else if !ctx.last_all.is_empty() {
								ctx.last_all.clear();
							}
						}
					}
					_ => {}
				}
				LRESULT(0)
			}
			WM_ENDSESSION => {
				if Wp.0 != 0 {
					log::warn!("shell host exits: the session is ending");
					ctx.band.apply(&mut RealBar::home(Hwnd, DockEdge::Bottom), None, None);
					for O in ctx.others.iter_mut() {
						let Other = windows::Win32::Foundation::HWND(O.hwnd as *mut _);
						O.band.apply(&mut RealBar { hwnd: Other, edge: DockEdge::Bottom, other: true }, None, None);
					}
				}
				LRESULT(0)
			}
			WM_CLOSE => {
				let _ = DestroyWindow(Hwnd);
				LRESULT(0)
			}
			_ => DefWindowProcW(Hwnd, Msg, Wp, Lp),
		}
	}

}

fn check_fullscreen(ctx: &mut Ctx) -> bool {

	let Now = super::fullscreen::on_primary();
	if ctx.fullscreen.swap(Now, Ordering::Relaxed) != Now {
		ctx.emit(SystemEvent::Fullscreen(Now));
		return true;
	}
	false

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn secondary_appbar_recovers_only_after_a_persistent_loss_and_backs_off() {

		let rect = Rect::new(2560, -361, 4480, 719);
		let mut M = MonitorInfo { handle: 1, rect, work: rect, dpi: 96 };
		assert!(band_missing(M, DockEdge::Bottom, 72));
		M.work.bottom = 647;
		assert!(!band_missing(M, DockEdge::Bottom, 72));
		assert!(band_missing(M, DockEdge::Right, 72));
		M.work.right -= 72;
		assert!(!band_missing(M, DockEdge::Right, 72));
		let mut R = BandRecovery::default();
		for (T, Missing, Due) in [(0,true,false),(2,false,false),(4,true,false),(6,true,true),
			(8,true,false),(34,true,false),(36,true,true),(70,false,false),(72,true,false)] {
			assert_eq!(R.due(Duration::from_secs(T), Missing), Due);
		}

	}

	#[test]
	fn only_a_held_band_waits_for_a_full_screen_program_to_leave() {

		assert!(waits_for_fullscreen(true, true, true));
		assert!(!waits_for_fullscreen(true, true, false));
		assert!(!waits_for_fullscreen(false, true, true), "the first registration goes through");
		assert!(!waits_for_fullscreen(true, false, true), "giving the band back goes through");

	}

	#[test]
	fn the_primary_monitor_is_readable() {

		let M = primary_monitor().expect("a primary monitor");
		assert!(M.rect.width() > 0 && M.rect.height() > 0);
		assert!(M.rect.covers(&M.work), "{M:?}");
		assert!(M.dpi >= 96 || M.dpi > 0);
		assert!(M.scale() > 0.5);

	}

	#[test]
	fn taking_the_edge_suppresses_the_registration_and_giving_it_back_registers_again_and_is_safe_twice() {

		assert!(!APPBAR_SUPPRESSED.load(Ordering::SeqCst) && edge_band().is_none() && !appbar_held(), "nothing is taken at the start");
		let Strip = Rect::new(0, 1362, 2560, 1440);
		take_edge(Strip);
		assert!(APPBAR_SUPPRESSED.load(Ordering::SeqCst), "the registration is not to be held");
		assert_eq!(edge_band(), Some(Strip), "the placement works from the monitor's bottom edge");
		let Thinner = Rect::new(0, 1348, 2560, 1440);
		take_edge(Thinner);
		assert_eq!(edge_band(), Some(Thinner));
		give_back_edge();
		assert!(!APPBAR_SUPPRESSED.load(Ordering::SeqCst) && edge_band().is_none());
		give_back_edge();
		assert!(!APPBAR_SUPPRESSED.load(Ordering::SeqCst) && edge_band().is_none(), "a second give-back changes nothing");
		assert!(!appbar_held());

	}

	#[test]
	fn a_direct_probe_timeout_keeps_the_state_unknown_and_only_a_bad_reply_falls_back() {

		assert_eq!(decide_direct(0, false, Some((SendOutcome::TimedOut, false))), (0, true, DirectDecision::RetryLater));
		assert_eq!(decide_direct(0, false, Some((SendOutcome::TimedOut, true))), (0, true, DirectDecision::RetryLater));
		assert_eq!(decide_direct(0, true, None), (0, true, DirectDecision::RetryLater));
		assert_eq!(decide_direct(0, false, Some((SendOutcome::Answered(1), true))), (1, false, DirectDecision::UseDirect));
		assert_eq!(decide_direct(1, true, None), (1, false, DirectDecision::UseDirect));
		assert_eq!(decide_direct(0, false, Some((SendOutcome::Answered(0), true))), (2, false, DirectDecision::UseShell32));
		assert_eq!(decide_direct(0, false, Some((SendOutcome::Answered(1), false))), (2, false, DirectDecision::UseShell32));
		assert_eq!(decide_direct(2, true, None), (2, false, DirectDecision::UseShell32));
		assert_eq!((1..=6).map(retry_delay_ms).collect::<Vec<_>>(), vec![1_000, 2_000, 4_000, 8_000, 16_000, 16_000]);

	}

	#[test]
	fn removal_uses_direct_only_when_confirmed_and_falls_back_otherwise() {

		assert!(removal_tries_direct(1, true));
		assert!(!removal_tries_direct(0, true));
		assert!(!removal_tries_direct(2, true));
		assert!(!removal_tries_direct(1, false));

	}

	#[test]
	fn only_a_rectangle_that_is_one_counts_as_the_taskbars_answer() {

		use windows::Win32::Foundation::RECT;
		assert!(sane_taskbar_rect(&RECT { left: 0, top: 1392, right: 2560, bottom: 1440 }));
		assert!(sane_taskbar_rect(&RECT { left: -1440, top: 2311, right: 0, bottom: 2359 }), "a monitor to the left");
		assert!(!sane_taskbar_rect(&RECT::default()), "what comes back when nothing was written");
		assert!(!sane_taskbar_rect(&RECT { left: 0, top: 1440, right: 2560, bottom: 1440 }));

	}

	#[test]
	fn a_secondary_taskbar_that_hides_itself_does_not_lift_the_band() {

		use super::untrim_autohidden;
		let Mon = Rect::new(-2560, 0, 0, 1440);
		let Offered = Rect::new(-2560, 0, 0, 1392);
		for Bar in [Rect::new(-2560, 1392, 0, 1440), Rect::new(-2560, 1438, 0, 1486)] {
			assert_eq!(untrim_autohidden(Mon, Offered, &[Bar], DockEdge::Bottom), Mon);
		}
		assert_eq!(untrim_autohidden(Mon, Rect::new(-2560, 0, 0, 1400), &[Rect::new(-2560, 1392, 0, 1440)], DockEdge::Bottom), Rect::new(-2560, 0, 0, 1400));
		assert_eq!(untrim_autohidden(Mon, Offered, &[Rect::new(0, 1392, 2560, 1440)], DockEdge::Bottom), Offered);
		assert_eq!(untrim_autohidden(Mon, Mon, &[Rect::new(-2560, 1392, 0, 1440)], DockEdge::Bottom), Mon);

	}

	#[test]
	fn the_bands_on_other_monitors_come_for_wanted_monitors_that_are_there_and_go_for_the_rest() {

		let N = |S: &str| S.to_string();
		let Want = vec![(N("B"), 48), (N("C"), 48)];
		assert_eq!(other_bands_plan(&[], &Want, &[N("B"), N("C")]), (vec![], vec![N("B"), N("C")]));
		assert_eq!(other_bands_plan(&[], &Want, &[N("B")]), (vec![], vec![N("B")]));
		assert_eq!(other_bands_plan(&[N("B"), N("C")], &Want, &[N("B"), N("C")]), (vec![], vec![]));
		assert_eq!(other_bands_plan(&[N("B"), N("C")], &Want, &[N("B")]), (vec![N("C")], vec![]));
		assert_eq!(other_bands_plan(&[N("B"), N("C")], &[(N("C"), 30)], &[N("B"), N("C")]), (vec![N("B")], vec![]));
		assert_eq!(other_bands_plan(&[N("B")], &[], &[N("B")]), (vec![N("B")], vec![]));
		assert_eq!(other_bands_plan(&[], &[(N("B"), 48), (N("B"), 30)], &[N("B")]), (vec![], vec![N("B")]));

	}

	#[test]
	fn events_are_comparable_and_small() {

		assert_eq!(SystemEvent::Fullscreen(true), SystemEvent::Fullscreen(true));
		assert_ne!(SystemEvent::Fullscreen(true), SystemEvent::Fullscreen(false));
		assert_eq!(SystemEvent::FullscreenHint, SystemEvent::FullscreenHint);
		assert_eq!(SystemEvent::DisplayWake, SystemEvent::DisplayWake);
		assert!(size_of::<SystemEvent>() <= 2);

	}

	#[test]
	fn display_power_wake_fires_only_after_the_display_was_off() {

		assert_eq!(display_power_state(&[]), None);
		assert_eq!(display_power_state(&[1, 0, 0]), None);
		assert_eq!(display_power_state(&0u32.to_le_bytes()), Some(0u32));
		assert_eq!(display_power_state(&1u32.to_le_bytes()), Some(1u32));
		assert_eq!(display_power_state(&2u32.to_le_bytes()), Some(2));

		let mut WasOff = false;
		assert!(!display_power_woke(&mut WasOff, 1u32));
		assert!(!display_power_woke(&mut WasOff, 2));
		assert!(!display_power_woke(&mut WasOff, 1u32));
		assert!(!display_power_woke(&mut WasOff, 0u32));
		assert!(display_power_woke(&mut WasOff, 1u32));
		assert!(!display_power_woke(&mut WasOff, 1u32));
		assert!(!display_power_woke(&mut WasOff, 0u32));
		assert!(!display_power_woke(&mut WasOff, 2));
		assert!(display_power_woke(&mut WasOff, 1u32));

	}

	#[test]
	fn shellhook_filter_wakes_only_on_fullscreen_and_activation_codes() {

		assert!(shellhook_may_toggle_fullscreen(0x0035usize));
		assert!(shellhook_may_toggle_fullscreen(0x0036usize));
		assert!(shellhook_may_toggle_fullscreen(0x8004usize));
		assert!(shellhook_may_toggle_fullscreen(4usize));
		assert!(shellhook_may_toggle_fullscreen(2usize));

		assert!(!shellhook_may_toggle_fullscreen(5));
		assert!(!shellhook_may_toggle_fullscreen(6));
		assert!(!shellhook_may_toggle_fullscreen(12));
		assert!(!shellhook_may_toggle_fullscreen(0x8006));

	}
}

use std::ffi::c_void;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fw_shellguard::statefile::{self, ShellStateFile};
use fw_shellguard::tbctl::{Controller, HideWorld, Status};
use fw_shellguard::tbwork::DockEdge;
use fw_shellguard::tbmodel::{LiveWindow, MonitorGeom, Refusal, Target};
use crate::dock::layout::Rect;
use fw_shellguard::win::tbwin;
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, RECT, SetLastError, WPARAM};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject};
use windows::core::{BOOL, PCWSTR};

pub const GUARD_FILE: &str = "foldwick-shellguard.exe";

fn guard_creation_flag_sets() -> [u32; 2] {
	[0x0800_0000u32 | 0x0100_0000u32, 0x0800_0000u32]
}

static GUARD_SEQ: AtomicU32 = AtomicU32::new(0);

fn next_guard_seq() -> u32 {
	GUARD_SEQ.fetch_add(1, Ordering::SeqCst) + 1
}

fn event_names(HostPid: u32, Seq: u32) -> (String, String) {
	(format!("Local\\foldwick-beside-ready-{HostPid}-{Seq}"), format!("Local\\foldwick-beside-done-{HostPid}-{Seq}"))
}

fn create_new_event(Name: &str) -> Result<isize, String> {

	let W = wide(Name);
	unsafe {
		SetLastError(ERROR_SUCCESS);
		let H = CreateEventW(None, true, false, PCWSTR(W.as_ptr())).map_err(|E| format!("event {Name}: {E}"))?;
		if GetLastError() == ERROR_ALREADY_EXISTS {
			let _ = CloseHandle(H);
			return Err(format!("event {Name} exists already"));
		}
		Ok(H.0 as isize)
	}

}

#[derive(Clone, Debug)]
pub struct Config {
	pub state_dir: PathBuf,
	pub guard_exe: PathBuf,
	pub band_px: Option<i32>,
	pub band_known: bool,
}

pub fn guard_next_to_exe() -> PathBuf {
	std::env::current_exe().ok().and_then(|P| P.parent().map(|D| D.join(GUARD_FILE))).unwrap_or_else(|| PathBuf::from(GUARD_FILE))
}

fn now_ms() -> u64 {
	SystemTime::now().duration_since(UNIX_EPOCH).map(|D| D.as_millis() as u64).unwrap_or(0)
}

fn wide(S: &str) -> Vec<u16> {
	S.encode_utf16().chain(std::iter::once(0)).collect()
}

struct RealWorld {
	cfg: Config,
	host_pid: u32,
	child: Option<Child>,
	ready: Option<isize>,
	done: Option<isize>,
	autohides: Option<(std::time::Instant, bool)>,
}

impl RealWorld {
	fn new(Cfg: Config) -> RealWorld {
		RealWorld { cfg: Cfg, host_pid: std::process::id(), child: None, ready: None, done: None, autohides: None }
	}

	fn state_path(&self) -> PathBuf {
		statefile::path_in(&self.cfg.state_dir)
	}

	fn close_events(&mut self) {
		for H in [self.ready.take(), self.done.take()].into_iter().flatten() {
			unsafe {
				let _ = CloseHandle(HANDLE(H as *mut c_void));
			}
		}
	}
}

unsafe extern "system" fn mon_cb(Hmon: HMONITOR, _dc: HDC, _r: *mut RECT, Lparam: LPARAM) -> BOOL {

	unsafe {
		let List = &mut *(Lparam.0 as *mut Vec<MonitorGeom>);
		let mut Mi = MONITORINFOEXW::default();
		Mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
		if GetMonitorInfoW(Hmon, &mut Mi.monitorInfo as *mut _ as *mut _).as_bool() {
			let Name = String::from_utf16_lossy(&Mi.szDevice).trim_end_matches('\0').to_string();
			let (r, W) = (Mi.monitorInfo.rcMonitor, Mi.monitorInfo.rcWork);
			List.push(MonitorGeom { id: Name, rect: [r.left, r.top, r.right, r.bottom], work: [W.left, W.top, W.right, W.bottom], primary: Mi.monitorInfo.dwFlags & 1 != 0 });
		}
	}
	BOOL(1)

}

fn cached_autohide(Prev: Option<bool>, Answer: Option<bool>, Noted: bool) -> bool {
	match Answer {
		Some(On) => On,
		None => Prev.unwrap_or(Noted),
	}
}

impl HideWorld for RealWorld {
	fn now_ms(&mut self) -> u64 {
		now_ms()
	}

	fn log(&mut self, Msg: &str) {
		log::info!("{Msg}");
	}

	fn warn(&mut self, Msg: &str) {
		log::warn!("{Msg}");
	}

	fn explorer_owns_shell(&mut self) -> bool {
		crate::shellhost::mode::detect() == crate::shellhost::ShellMode::Beside
	}

	fn list_taskbars(&mut self) -> Result<Vec<LiveWindow>, String> {
		tbwin::list_taskbar_windows()
	}

	fn hide(&mut self, T: &Target) -> Result<(), String> {
		tbwin::set_visible(T, false)
	}

	fn show(&mut self, T: &Target) -> Result<(), String> {
		tbwin::set_visible(T, true)
	}

	fn wait_visible(&mut self, Targets: &[Target]) -> usize {
		tbwin::wait_visible(Targets)
	}

	fn wait_hidden(&mut self, Targets: &[Target]) -> Vec<Target> {
		tbwin::wait_hidden(Targets)
	}

	fn dock_take_edge(&mut self, Edge: [i32; 4]) {
		crate::dock::system::take_edge(Rect::new(Edge[0], Edge[1], Edge[2], Edge[3]));
	}

	fn dock_edge_ready(&mut self) -> bool {
		!crate::dock::system::appbar_held()
	}

	fn dock_give_back_edge(&mut self) {
		crate::dock::system::give_back_edge();
	}

	fn taskbar_autohides(&mut self) -> Option<bool> {
		crate::taskbar_autohide::get()
	}

	fn explorer_keeps_bands(&mut self) -> bool {

		let Now = std::time::Instant::now();
		if let Some((At, On)) = self.autohides
			&& Now.duration_since(At) < Duration::from_millis(500)
		{
			return On;
		}
		let Prev = self.autohides.map(|(_, On)| On);
		let Noted = crate::taskbar_autohide::noted(&self.cfg.state_dir).is_some();
		let On = cached_autohide(Prev, crate::taskbar_autohide::get(), Noted);
		self.autohides = Some((Now, On));
		On

	}

	fn dock_other_bands(&mut self, Bands: &[(String, i32)]) {
		crate::dock::system::set_other_bands(Bands.to_vec());
	}

	fn any_fullscreen(&mut self) -> bool {
		self.monitors().into_iter().any(|M| {
			let [L, T, R, B] = M.rect;
			crate::dock::fullscreen::on_monitor(Rect::new(L, T, R, B))
		})
	}

	fn fullscreen_rects(&mut self) -> Vec<[i32; 4]> {
		self.monitors()
			.into_iter()
			.filter(|M| {
				let [L, T, R, B] = M.rect;
				crate::dock::fullscreen::on_monitor(Rect::new(L, T, R, B))
			})
			.map(|M| M.rect)
			.collect()
	}

	fn monitors(&mut self) -> Vec<MonitorGeom> {

		let mut V: Vec<MonitorGeom> = Vec::new();
		unsafe {
			let _ = EnumDisplayMonitors(None, None, Some(mon_cb), LPARAM(&mut V as *mut Vec<MonitorGeom> as isize));
		}
		V

	}

	fn set_work_area(&mut self, rect: [i32; 4]) -> Result<(), String> {
		fw_shellguard::win::workarea::set_work_area(rect)
	}

	fn hold_work_area(&mut self, From: [i32; 4], To: [i32; 4]) -> Result<(), String> {

		fw_shellguard::win::workarea::hold_work_area(To)?;
		crate::workfit::maximized_windows(From, To);
		Ok(())

	}

	fn load_state(&mut self) -> ShellStateFile {
		ShellStateFile::load(&self.state_path())
	}

	fn save_state(&mut self, F: &ShellStateFile) -> Result<(), String> {
		F.save(&self.state_path()).map_err(|E| E.to_string())
	}

	fn guard_exists(&mut self) -> bool {
		self.cfg.guard_exe.is_file()
	}

	fn start_guard(&mut self) -> Result<(), String> {

		self.kill_guard();
		let (ReadyName, DoneName) = event_names(self.host_pid, next_guard_seq());
		let mut Made: Vec<isize> = Vec::new();
		for Name in [&ReadyName, &DoneName] {
			match create_new_event(Name) {
				Ok(H) => Made.push(H),
				Err(E) => {
					self.ready = Made.first().copied();
					self.done = None;
					self.close_events();
					return Err(E);
				}
			}
		}
		self.ready = Some(Made[0]);
		self.done = Some(Made[1]);
		let mut Cmd = Command::new(&self.cfg.guard_exe);
		Cmd.arg("--beside-guard")
			.arg(self.host_pid.to_string())
			.arg("--ready-event")
			.arg(&ReadyName)
			.arg("--done-event")
			.arg(&DoneName)
			.arg("--state-dir")
			.arg(&self.cfg.state_dir)
			.stdin(Stdio::null())
			.stdout(Stdio::null())
			.stderr(Stdio::null());
		let mut LastErr = String::new();
		for Flags in guard_creation_flag_sets() {
			std::os::windows::process::CommandExt::creation_flags(&mut Cmd, Flags);
			match Cmd.spawn() {
				Ok(C) => {
					self.child = Some(C);
					return Ok(());
				}
				Err(E) => LastErr = E.to_string(),
			}
		}
		self.close_events();
		Err(LastErr)

	}

	fn guard_ready(&mut self, WaitMs: u64) -> bool {

		let Some(Ready) = self.ready else { return false };
		let Started = std::time::Instant::now();
		loop {
			let R = unsafe { WaitForSingleObject(HANDLE(Ready as *mut c_void), 50) };
			if R.0 == 0 {
				return true;
			}
			if self.child.as_mut().is_none_or(|C| !matches!(C.try_wait(), Ok(None))) {
				return false;
			}
			if Started.elapsed() >= Duration::from_millis(WaitMs) {
				return false;
			}
		}

	}

	fn guard_alive(&mut self) -> bool {
		self.child.as_mut().is_some_and(|C| matches!(C.try_wait(), Ok(None)))
	}

	fn tell_guard_done(&mut self) {

		if let Some(Done) = self.done {
			unsafe {
				let _ = SetEvent(HANDLE(Done as *mut c_void));
			}
		}
		self.close_events();
		self.child = None;

	}

	fn kill_guard(&mut self) {

		if let Some(mut C) = self.child.take() {
			let _ = C.kill();
			let _ = C.wait();
		}
		self.close_events();

	}
}

static HIDING: AtomicBool = AtomicBool::new(false);

pub fn install_panic_restore() {

	static ONCE: Once = Once::new();
	ONCE.call_once(|| {
		let Previous = std::panic::take_hook();
		std::panic::set_hook(Box::new(move |Info| {
			if HIDING.load(Ordering::SeqCst) {
				let _ = tbwin::sweep_show_all();
			}
			Previous(Info);
		}));
	});

}

enum Cmd {
	Wanted(bool),
	Band(Option<i32>, DockEdge),
	OtherBands(Vec<(String, i32)>),
	Stop,
	Finish,
}

struct Ctx {
	ctl: Controller,
	world: RealWorld,
	rx: Receiver<Cmd>,
	status: Arc<Mutex<Status>>,
	wanted: bool,
	dead: bool,
	follow_ups: u8,
	stopping: bool,
}

const WM_CMD: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

const FOLLOW_MS: [u32; 2] = [700, 2_500];

fn taskbar_created_message() -> u32 {

	static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
	*ID.get_or_init(|| unsafe { windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(windows::core::w!("TaskbarCreated")) })

}

impl Ctx {
	fn publish(&self) {

		if let Ok(mut S) = self.status.lock() {
			*S = self.ctl.status();
		}
		HIDING.store(self.wanted || (!self.dead && self.ctl.holds_windows()), Ordering::SeqCst);

	}

	fn timer_needed(&self) -> bool {
		!self.dead && (self.wanted || self.ctl.restore_pending())
	}

	fn guarded(&mut self, F: impl FnOnce(&mut Controller, &mut RealWorld)) {

		if self.dead {
			return;
		}
		let R = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| F(&mut self.ctl, &mut self.world)));
		if R.is_err() {
			log::error!("taskbar hiding: an internal error; the Windows taskbar is shown again and hiding stops");
			let _ = tbwin::sweep_show_all();
			self.dead = true;
			self.wanted = false;
		}
		self.publish();

	}
}

unsafe fn sync_timer(Hwnd: HWND, ctx: &Ctx) {

	use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
	unsafe {
		if ctx.timer_needed() {
			SetTimer(Some(Hwnd), 1usize, 1_000u32, None);
		} else {
			let _ = KillTimer(Some(Hwnd), 1usize);
		}
		if !ctx.dead && ctx.ctl.edge_waiting() {
			SetTimer(Some(Hwnd), 5usize, 100u32, None);
		} else {
			let _ = KillTimer(Some(Hwnd), 5usize);
		}
	}

}

unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	use windows::Win32::UI::WindowsAndMessaging::{
		CREATESTRUCTW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, KillTimer, PostQuitMessage, SetTimer, SetWindowLongPtrW, WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_NCCREATE,
		WM_SETTINGCHANGE, WM_TIMER,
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
			SetWindowLongPtrW(Hwnd, GWLP_USERDATA, 0);
			drop(Box::from_raw(Ptr));
			PostQuitMessage(0);
			return LRESULT(0);
		}
		if Msg == WM_SETTINGCHANGE {
			if (*Ptr).wanted && Wp.0 == 0x002Fusize {
				SetTimer(Some(Hwnd), 3usize, 300u32, None);
			}
			return DefWindowProcW(Hwnd, Msg, Wp, Lp);
		}
		let ctx = &mut *Ptr;
		if Msg == taskbar_created_message() {
			if ctx.wanted {
				ctx.guarded(|C, W| C.explorer_restarted(W));
				sync_timer(Hwnd, ctx);
				ctx.follow_ups = FOLLOW_MS.len() as u8;
				SetTimer(Some(Hwnd), 4usize, FOLLOW_MS[0], None);
			}
			return LRESULT(0);
		}
		match Msg {
			WM_CMD => {
				while let Ok(Cmd) = ctx.rx.try_recv() {
					match Cmd {
						Cmd::Wanted(On) => {
							if On {
								HIDING.store(true, Ordering::SeqCst);
							}
							ctx.wanted = On && !ctx.dead;
							ctx.guarded(|C, W| C.set_wanted(W, On));
							sync_timer(Hwnd, ctx);
						}
						Cmd::Band(Band, Edge) => {
							ctx.guarded(|C, W| C.set_band_on(W, Band, Edge));
							sync_timer(Hwnd, ctx);
						}
						Cmd::OtherBands(Bands) => {
							ctx.guarded(|C, W| C.set_other_bands(W, Bands));
							sync_timer(Hwnd, ctx);
						}
						Cmd::Stop | Cmd::Finish => {
							ctx.wanted = false;
							if matches!(Cmd, Cmd::Stop) {
								ctx.guarded(|C, W| C.quit(W));
							}
							if ctx.ctl.restore_pending() && !ctx.dead {
								ctx.stopping = true;
								sync_timer(Hwnd, ctx);
							} else {
								let _ = DestroyWindow(Hwnd);
								return LRESULT(0);
							}
						}
					}
				}
				LRESULT(0)
			}
			WM_TIMER => {
				match Wp.0 {
					1usize => {
						ctx.guarded(|C, W| C.tick(W));
						if ctx.stopping && !(ctx.ctl.restore_pending() && !ctx.dead) {
							let _ = DestroyWindow(Hwnd);
							return LRESULT(0);
						}
						sync_timer(Hwnd, ctx);
					}
					5usize => {
						ctx.guarded(|C, W| C.edge_tick(W));
						sync_timer(Hwnd, ctx);
					}
					2usize => {
						let _ = KillTimer(Some(Hwnd), 2usize);
						ctx.guarded(|C, W| C.screens_changed(W));
						sync_timer(Hwnd, ctx);
					}
					3usize => {
						let _ = KillTimer(Some(Hwnd), 3usize);
						ctx.guarded(|C, W| C.work_area_changed(W));
						sync_timer(Hwnd, ctx);
					}
					4usize => {
						let _ = KillTimer(Some(Hwnd), 4usize);
						ctx.guarded(|C, W| C.displays_changed(W));
						sync_timer(Hwnd, ctx);
						ctx.follow_ups = ctx.follow_ups.saturating_sub(1);
						if ctx.follow_ups > 0 {
							SetTimer(Some(Hwnd), 4usize, FOLLOW_MS[1], None);
						}
					}
					_ => {}
				}
				LRESULT(0)
			}
			WM_DISPLAYCHANGE => {
				if ctx.wanted {
					SetTimer(Some(Hwnd), 2usize, 400u32, None);
				}
				DefWindowProcW(Hwnd, Msg, Wp, Lp)
			}
			WM_ENDSESSION => {
				if Wp.0 != 0 {
					ctx.wanted = false;
					ctx.guarded(|C, W| C.quit(W));
				}
				LRESULT(0)
			}
			_ => DefWindowProcW(Hwnd, Msg, Wp, Lp),
		}
	}

}

fn run_thread(ctx: Box<Ctx>, Tx: Sender<Result<isize, String>>) {

	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
	use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DispatchMessageW, GetMessageW, MSG, RegisterClassExW, TranslateMessage, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
	use windows::core::w;
	unsafe {
		SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
		let Hinst = match GetModuleHandleW(None) {
			Ok(H) => H,
			Err(E) => {
				let _ = Tx.send(Err(format!("module handle: {E}")));
				return;
			}
		};
		let Class = w!("FoldwickTaskbarHideWatch");
		let Wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: Hinst.into(), lpszClassName: Class, ..Default::default() };
		RegisterClassExW(&Wc);
		let Raw = Box::into_raw(ctx);
		let Hwnd = match CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, Class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(Hinst.into()), Some(Raw as *const _)) {
			Ok(H) => H,
			Err(E) => {
				drop(Box::from_raw(Raw));
				let _ = Tx.send(Err(format!("the taskbar watch window: {E}")));
				return;
			}
		};
		let _ = Tx.send(Ok(Hwnd.0 as isize));
		(*Raw).guarded(|C, W| C.startup(W));
		sync_timer(Hwnd, &*Raw);
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
	GuardMissing,
	GuardNotConfirmed,
	GuardLost,
	RecordNotSaved,
}

pub fn fault_of(status: Status) -> Option<Fault> {
	match status {
		Status::Waiting(Refusal::GuardMissing) => Some(Fault::GuardMissing),
		Status::Waiting(Refusal::GuardNotConfirmed) => Some(Fault::GuardNotConfirmed),
		Status::Waiting(Refusal::GuardLost) => Some(Fault::GuardLost),
		Status::Waiting(Refusal::RecordNotSaved) => Some(Fault::RecordNotSaved),
		Status::Waiting(Refusal::SettingOff | Refusal::NoExplorerShell | Refusal::NothingToHide) | Status::Off | Status::Hidden(_) => None,
	}
}

pub struct TaskbarHider {
	tx: Sender<Cmd>,
	hwnd: isize,
	status: Arc<Mutex<Status>>,
	thread: Option<std::thread::JoinHandle<()>>,
	ended: Receiver<()>,
}

impl TaskbarHider {
	pub fn start(Cfg: Config) -> Result<TaskbarHider, String> {
		Self::start_on(Cfg, DockEdge::Bottom)
	}

	pub fn start_on(Cfg: Config, Edge: DockEdge) -> Result<TaskbarHider, String> {

		install_panic_restore();
		let HostPid = std::process::id();
		let HostStart = tbwin::process_start_time(HostPid).unwrap_or(0);
		let Ctl = Controller::new(HostPid, HostStart);
		let Ctl = if Cfg.band_known { Ctl.with_band_on(Cfg.band_px, Edge) } else { Ctl };
		let (Tx, Rx) = std::sync::mpsc::channel::<Cmd>();
		let status = Arc::new(Mutex::new(Status::Off));
		let ctx = Box::new(Ctx { ctl: Ctl, world: RealWorld::new(Cfg), rx: Rx, status: status.clone(), wanted: false, dead: false, follow_ups: 0, stopping: false });
		let (Wtx, Wrx) = std::sync::mpsc::channel();
		let (Etx, Ended) = std::sync::mpsc::channel::<()>();
		let Thread = std::thread::Builder::new()
			.name("taskbar-hide".into())
			.spawn(move || {
				run_thread(ctx, Wtx);
				let _ = Etx.send(());
			})
			.map_err(|E| E.to_string())?;
		let Hwnd = Wrx.recv_timeout(Duration::from_secs(5)).map_err(|E| E.to_string())??;
		Ok(TaskbarHider { tx: Tx, hwnd: Hwnd, status, thread: Some(Thread), ended: Ended })

	}

	fn post(&self, Cmd: Cmd) {

		use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
		if self.tx.send(Cmd).is_ok() {
			unsafe {
				let _ = PostMessageW(Some(HWND(self.hwnd as *mut c_void)), WM_CMD, WPARAM(0), LPARAM(0));
			}
		}

	}

	pub fn set_wanted(&self, On: bool) {
		self.post(Cmd::Wanted(On));
	}

	pub fn set_band(&self, BandPx: Option<i32>) {
		self.set_band_on(BandPx, DockEdge::Bottom);
	}

	pub fn set_band_on(&self, BandPx: Option<i32>, Edge: DockEdge) {
		self.post(Cmd::Band(BandPx, Edge));
	}

	pub fn set_other_bands(&self, Bands: Vec<(String, i32)>) {
		self.post(Cmd::OtherBands(Bands));
	}

	pub fn in_force(&self) -> bool {
		matches!(self.status(), Status::Hidden(_))
	}

	pub fn status(&self) -> Status {
		self.status.lock().map_or(Status::Off, |S| *S)
	}

	pub fn fault(&self) -> Option<Fault> {
		fault_of(self.status())
	}

	pub fn stop(mut self, Wait: Duration) {

		self.post(Cmd::Stop);
		self.wait_for_end(Wait);

	}

	pub fn finish(mut self, Wait: Duration) {

		self.post(Cmd::Finish);
		self.wait_for_end(Wait);

	}

	fn wait_for_end(&mut self, Wait: Duration) {
		if self.ended.recv_timeout(Wait).is_ok() {
			if let Some(T) = self.thread.take() {
				let _ = T.join();
			}
		} else {
			log::warn!("taskbar hiding: the thread did not finish in time; it goes on with an owed restore, and the guard finishes what it cannot");
		}
	}
}

impl Drop for TaskbarHider {
	fn drop(&mut self) {
		if self.thread.is_some() {
			self.post(Cmd::Stop);
		}
	}
}

pub fn stale_record_present(StateDir: &std::path::Path) -> bool {
	ShellStateFile::peek(&statefile::path_in(StateDir)).has_hidden_taskbar_key()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_guard_is_expected_next_to_the_program() {

		let P = guard_next_to_exe();
		assert_eq!(P.file_name().and_then(|n| n.to_str()), Some(GUARD_FILE));

	}

	#[test]
	fn this_file_calls_no_window_changing_api_itself() {

		let Text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/taskbar_hide.rs")).expect("own source");
		let Code: String = Text.lines().filter(|L| !L.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
		let Banned = [["Set", "WindowPos"].concat(), ["Show", "Window("].concat(), ["SHApp", "BarMessage"].concat(), ["ABM", "_SETSTATE"].concat(), ["System", "ParametersInfo"].concat(), ["Reg", "SetValue"].concat()];
		for B in &Banned {
			assert!(!Code.contains(B.as_str()), "taskbar_hide.rs names {B}");
		}
		let TestsAt = Code.find("#[cfg(test)]").expect("tests");
		let Tests = &Code[TestsAt..];
		assert!(!Tests.contains(&["TaskbarHider", "::start"].concat()));

	}

	#[test]
	fn the_guard_counter_belongs_to_the_process_so_a_new_world_never_reuses_a_name() {

		let a = next_guard_seq();
		let _world = RealWorld::new(Config { state_dir: PathBuf::new(), guard_exe: PathBuf::new(), band_px: None, band_known: false });
		let B = next_guard_seq();
		let _another = RealWorld::new(Config { state_dir: PathBuf::new(), guard_exe: PathBuf::new(), band_px: None, band_known: false });
		let C = next_guard_seq();
		assert!(a < B && B < C, "{a} {B} {C}");
		let (R1, D1) = event_names(4242, a);
		let (R2, D2) = event_names(4242, B);
		assert!(R1 != R2 && D1 != D2 && R1 != D1);
		assert!(R1.starts_with("Local\\") && D1.starts_with("Local\\"), "the session's own namespace");

	}

	#[test]
	fn an_event_name_that_is_in_use_is_refused_not_shared() {

		let Name = format!("Local\\foldwick-test-event-{}-{}", std::process::id(), next_guard_seq());
		let First = create_new_event(&Name).expect("a fresh name works");
		let Second = create_new_event(&Name);
		assert!(Second.is_err(), "the existing object must not be handed out again");
		unsafe {
			let _ = CloseHandle(HANDLE(First as *mut c_void));
		}
		let Third = create_new_event(&Name).expect("free again");
		unsafe {
			let _ = CloseHandle(HANDLE(Third as *mut c_void));
		}

	}

	#[test]
	fn the_guard_is_started_out_of_the_hosts_job_first_and_inside_it_as_the_fallback() {

		let [First, Second] = guard_creation_flag_sets();
		assert!(First & 0x0100_0000u32 != 0 && First & 0x0800_0000u32 != 0);
		assert!(Second & 0x0100_0000u32 == 0 && Second & 0x0800_0000u32 != 0);

	}

	#[test]
	fn a_record_in_the_state_file_is_seen_whether_or_not_it_can_be_read() {

		let Dir = std::env::temp_dir().join(format!("fw-win-tbhide-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).expect("temp folder");
		let P = statefile::path_in(&Dir);
		assert!(!stale_record_present(&Dir), "no file: nothing to undo");
		std::fs::write(&P, r#"{"version":1,"pending_restore":false}"#).expect("write");
		assert!(!stale_record_present(&Dir), "a file without the key");
		std::fs::write(&P, r#"{"version":1,"hidden_taskbar":{"host_pid":5,"windows":[]}}"#).expect("write");
		assert!(stale_record_present(&Dir), "a record that names nothing usable is still a reason to look");
		std::fs::write(&P, r#"{"version":1,"hidden_taskbar":"???"}"#).expect("write");
		assert!(stale_record_present(&Dir), "garbled but there");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn only_a_fault_is_a_fault() {

		assert_eq!(fault_of(Status::Waiting(Refusal::GuardMissing)), Some(Fault::GuardMissing));
		assert_eq!(fault_of(Status::Waiting(Refusal::GuardNotConfirmed)), Some(Fault::GuardNotConfirmed));
		assert_eq!(fault_of(Status::Waiting(Refusal::GuardLost)), Some(Fault::GuardLost));
		assert_eq!(fault_of(Status::Waiting(Refusal::RecordNotSaved)), Some(Fault::RecordNotSaved));
		for S in [Status::Off, Status::Hidden(2), Status::Waiting(Refusal::NoExplorerShell), Status::Waiting(Refusal::NothingToHide), Status::Waiting(Refusal::SettingOff)] {
			assert_eq!(fault_of(S), None, "{S:?}");
		}

	}

	#[test]
	fn the_wish_travels_as_a_command_and_the_status_starts_off() {

		let (Tx, Rx) = std::sync::mpsc::channel::<Cmd>();
		Tx.send(Cmd::Wanted(true)).expect("send");
		assert!(matches!(Rx.try_recv(), Ok(Cmd::Wanted(true))));
		assert_eq!(*Arc::new(Mutex::new(Status::Off)).lock().expect("lock"), Status::Off);
		assert_eq!(FOLLOW_MS.len(), 2);

	}

	#[test]
	fn autohide_timeout_keeps_previous_or_noted_state() {

		assert!(cached_autohide(None, Some(true), false));
		assert!(!cached_autohide(Some(true), Some(false), true));
		assert!(cached_autohide(Some(true), None, false));
		assert!(!cached_autohide(Some(false), None, true));
		assert!(cached_autohide(None, None, true));
		assert!(!cached_autohide(None, None, false));

	}
}

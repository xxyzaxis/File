use std::cell::RefCell;
use std::ffi::c_void;
use std::collections::HashSet;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use fw_win::tray_wire::dump::{LOG_HEADER, describe_block, existing_log_acceptable, hex_dump};
use fw_win::tray_wire::forward::{Action, Method, Outcome, PickPolicy, SelfIdentity, WindowInfo, decide, method_for, real_tray_present, reply_for, should_log_local, should_retry};
use fw_win::tray_wire::TRAY_CLASS;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_HIGHLIGHT, GetSysColorBrush};
use windows::Win32::System::DataExchange::{COPYDATASTRUCT, GetClipboardFormatNameW};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::{
	CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumWindows, GetClassNameW, GetMessageW, GetWindowRect,
	GWL_EXSTYLE, GetWindowLongPtrW, GetWindowThreadProcessId, HWND_BROADCAST, HWND_TOPMOST, IsWindow, KillTimer, MSG, PostMessageW, PostQuitMessage, RegisterClassExW,
	RegisterWindowMessageW, LWA_ALPHA, SMTO_ABORTIFHUNG, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SendMessageTimeoutW,
	SendNotifyMessageW, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW, WM_CLOSE, WM_COPYDATA, WM_DESTROY,
	WM_DISPLAYCHANGE, WM_ENDSESSION, WM_QUERYENDSESSION, WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_LAYERED,
	WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, PWSTR, w};

const LOG_BUFFER: usize = 256 * 1024;

struct Config {
	seconds: u64,
	out: PathBuf,
	stop_file: Option<PathBuf>,
	broadcast_start: bool,
	broadcast_exit: bool,
	show: bool,
	allow_no_target: bool,
	accept_other_hosts: bool,
	full_hex: bool,
}

#[derive(Default)]
struct Counts {
	messages: u64,
	by_kind: [u64; 4],
	other_kind: u64,
	unparsed: u64,
	forwarded: u64,
	refused: u64,
	timed_out: u64,
	target_gone: u64,
	passed_on_other: u64,
}

struct State {
	cfg: Config,
	start: Instant,
	log: std::io::BufWriter<std::fs::File>,
	me: SelfIdentity,
	policy: PickPolicy,
	taskbar_created: u32,
	counts: Counts,
	ticks: u32,
	deadline: Option<Instant>,
	local_seen: HashSet<u32>,
}

thread_local! {
	static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

static OUR_HWND: AtomicIsize = AtomicIsize::new(0);

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut c_void)
}

fn logln(Line: &str) {
	STATE.with(|S| {
		if let Ok(mut Guard) = S.try_borrow_mut()
			&& let Some(St) = Guard.as_mut()
		{
			let T = St.start.elapsed().as_secs_f64();
			let _ = writeln!(St.log, "[+{T:9.3}s] {Line}");
		}
	});
}

fn flush_log() {
	STATE.with(|S| {
		if let Ok(mut Guard) = S.try_borrow_mut()
			&& let Some(St) = Guard.as_mut()
		{
			let _ = St.log.flush();
		}
	});
}

fn exe_name_of(Pid: u32) -> Option<String> {
	unsafe {
		let H = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid).ok()?;
		let mut Buf = [0u16; 1024];
		let mut n = Buf.len() as u32;
		let R = QueryFullProcessImageNameW(H, PROCESS_NAME_WIN32, PWSTR(Buf.as_mut_ptr()), &mut n);
		let _ = CloseHandle(H);
		R.ok()?;
		let Full = String::from_utf16_lossy(&Buf[..n as usize]);
		Full.rsplit(['\\', '/']).next().map(str::to_string)
	}
}

fn tray_windows() -> Vec<WindowInfo> {

	unsafe extern "system" fn cb(H: HWND, L: LPARAM) -> BOOL {

		let Out = unsafe { &mut *(L.0 as *mut Vec<WindowInfo>) };
		let mut Buf = [0u16; 128];
		let n = unsafe { GetClassNameW(H, &mut Buf) };
		if n <= 0 {
			return BOOL(1);
		}
		let Class = String::from_utf16_lossy(&Buf[..n as usize]);
		if Class != TRAY_CLASS {
			return BOOL(1);
		}
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
		Out.push(WindowInfo { hwnd: H.0 as isize, class: Class, pid: Pid, exe: exe_name_of(Pid) });
		BOOL(1)

	}
	let mut Out: Vec<WindowInfo> = Vec::new();
	unsafe {
		let _ = EnumWindows(Some(cb), LPARAM(&mut Out as *mut _ as isize));
	}
	Out

}

fn identity() -> (SelfIdentity, PickPolicy) {
	STATE.with(|S| {
		let G = S.borrow();
		let St = G.as_ref().expect("state exists while the window does");
		(St.me.clone(), St.policy)
	})
}

fn current_action() -> (Action, Vec<WindowInfo>) {

	let (Me, Policy) = identity();
	let Cands = tray_windows();
	(decide(&Cands, &Me, Policy), Cands)

}

fn send_timeout(Target: isize, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> Outcome {

	let H = hwnd_of(Target);
	unsafe {
		if !IsWindow(Some(H)).as_bool() {
			return Outcome::TargetGone;
		}
		let mut Result = 0usize;
		let R = SendMessageTimeoutW(H, Msg, Wp, Lp, SMTO_ABORTIFHUNG, 4000u32, Some(&mut Result));
		if R.0 != 0 {
			Outcome::Delivered(Result as isize)
		} else if IsWindow(Some(H)).as_bool() {
			Outcome::TimedOut
		} else {
			Outcome::TargetGone
		}
	}

}

fn forward_with_retry(Msg: u32, Wp: WPARAM, Lp: LPARAM) -> (Action, Outcome) {

	let (action, _) = current_action();
	let Action::Forward { target: Target } = action else {
		return (action, Outcome::TargetGone);
	};
	let mut Outcome = send_timeout(Target, Msg, Wp, Lp);
	let mut Used = action;
	if should_retry(Outcome) {
		let (Again, _) = current_action();
		if let Action::Forward { target: T2 } = Again {
			Outcome = send_timeout(T2, Msg, Wp, Lp);
			Used = Again;
		}
	}
	(Used, Outcome)

}

fn count_outcome(action: Action, Outcome: Outcome) {
	STATE.with(|S| {
		if let Ok(mut G) = S.try_borrow_mut()
			&& let Some(St) = G.as_mut()
		{
			match (action, Outcome) {
				(Action::Refuse { .. }, _) => St.counts.refused += 1,
				(_, Outcome::Delivered(_) | Outcome::Posted) => St.counts.forwarded += 1,
				(_, Outcome::TimedOut) => St.counts.timed_out += 1,
				(_, Outcome::TargetGone) => St.counts.target_gone += 1,
			}
		}
	});
}

fn on_copydata(Sender: WPARAM, Lp: LPARAM) -> LRESULT {

	let Cds = Lp.0 as *const COPYDATASTRUCT;
	if Cds.is_null() {
		return LRESULT(0);
	}
	let (DwData, Cb, DataPtr) = unsafe { ((*Cds).dwData, (*Cds).cbData as usize, (*Cds).lpData as *const u8) };
	let Bytes: &[u8] = if Cb == 0 || DataPtr.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(DataPtr, Cb) } };

	let Seq = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| log_incoming(Sender, DwData, Bytes))).unwrap_or(0);

	let Started = Instant::now();
	let (action, Outcome) = forward_with_retry(WM_COPYDATA, Sender, Lp);
	let Reply = match action {
		Action::Forward { .. } => reply_for(Outcome),
		Action::Refuse { reply: Reply } => Reply,
	};
	count_outcome(action, Outcome);
	let How = match (action, Outcome) {
		(Action::Refuse { .. }, _) => "REFUSED (no real tray window) reply=0".to_string(),
		(Action::Forward { target: Target }, Outcome::Delivered(R)) => format!("forwarded to {Target:#x}, Explorer replied {R}"),
		(Action::Forward { target: Target }, Outcome::TimedOut) => format!("forward to {Target:#x} TIMED OUT, reply=0"),
		(Action::Forward { target: Target }, O) => format!("forward to {Target:#x}: {O:?}, reply=0"),
	};
	logln(&format!("#{Seq} -> {How} ({} ms)", Started.elapsed().as_millis()));
	flush_log();
	LRESULT(Reply)

}

fn log_incoming(Sender: WPARAM, DwData: usize, Bytes: &[u8]) -> u64 {

	let (Seq, FullHex) = STATE.with(|S| {
		let mut G = S.borrow_mut();
		let St = G.as_mut().expect("state exists while the window does");
		St.counts.messages += 1;
		match DwData {
			0..=3 => St.counts.by_kind[DwData] += 1,
			_ => St.counts.other_kind += 1,
		}
		(St.counts.messages, St.cfg.full_hex)
	});
	let Described = describe_block(DwData, Bytes);
	if Described.starts_with("UNPARSED") {
		STATE.with(|S| {
			if let Some(St) = S.borrow_mut().as_mut() {
				St.counts.unparsed += 1;
			}
		});
	}
	let SenderPid = {
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(hwnd_of(Sender.0 as isize), Some(&mut Pid)) };
		Pid
	};
	let SenderExe = exe_name_of(SenderPid).unwrap_or_else(|| "?".into());
	logln(&format!("#{Seq} COPYDATA from={:#x} ({SenderExe} pid {SenderPid}) dwData={DwData} cbData={}", Sender.0, Bytes.len()));
	logln(&format!("#{Seq}   {Described}"));
	let Cap = if FullHex { 64 * 1024 } else { 1024 };
	for Line in hex_dump(Bytes, Cap).lines() {
		logln(&format!("#{Seq}   {Line}"));
	}
	Seq

}

fn pass_on_other(Msg: u32, Wp: WPARAM, Lp: LPARAM, Method: Method) -> LRESULT {

	STATE.with(|S| {
		if let Some(St) = S.borrow_mut().as_mut() {
			St.counts.passed_on_other += 1;
		}
	});
	let (action, _) = current_action();
	let Action::Forward { target: Target } = action else {
		logln(&format!("msg {Msg:#06x} wParam={:#x} lParam={:#x}: REFUSED (no real tray window)", Wp.0, Lp.0));
		flush_log();
		return LRESULT(0);
	};
	match Method {
		Method::Post => {
			let IsOk = unsafe { PostMessageW(Some(hwnd_of(Target)), Msg, Wp, Lp) }.is_ok();
			logln(&format!("msg {Msg:#06x} wParam={:#x} lParam={:#x}: posted to {Target:#x} ok={IsOk}", Wp.0, Lp.0));
			flush_log();
			LRESULT(reply_for(Outcome::Posted))
		}
		_ => {
			let Outcome = send_timeout(Target, Msg, Wp, Lp);
			logln(&format!("msg {Msg:#06x} wParam={:#x} lParam={:#x}: sent to {Target:#x} -> {Outcome:?}", Wp.0, Lp.0));
			flush_log();
			LRESULT(reply_for(Outcome))
		}
	}

}

fn note_local(Msg: u32, TaskbarCreated: u32, Wp: WPARAM, Lp: LPARAM) {

	let First = STATE.with(|S| {
		S.try_borrow_mut().ok().and_then(|mut G| G.as_mut().map(|St| should_log_local(Msg, TaskbarCreated, &mut St.local_seen))).unwrap_or(false)
	});
	if !First {
		return;
	}
	let mut Buf = [0u16; 256];
	let n = unsafe { GetClipboardFormatNameW(Msg, &mut Buf) };
	let Name = if n > 0 { String::from_utf16_lossy(&Buf[..n as usize]) } else { "?".to_string() };
	logln(&format!(
		"not relayed: registered message {Msg:#06x} \"{Name}\" wParam={:#x} lParam={:#x} (first of this id; later ones are not logged)",
		Wp.0, Lp.0
	));
	flush_log();

}

fn keep_on_top(Hwnd: HWND) {

	let First = tray_windows().first().map(|W| W.hwnd);
	if First != Some(Hwnd.0 as isize) {
		unsafe {
			let _ = SetWindowPos(Hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
		}
	}

}

fn mirror_rect(Hwnd: HWND) {
	if let (Action::Forward { target: Target }, _) = current_action() {
		let mut R = RECT::default();
		unsafe {
			if GetWindowRect(hwnd_of(Target), &mut R).is_ok() {
				let _ = SetWindowPos(Hwnd, None, R.left, R.top, (R.right - R.left).max(1), (R.bottom - R.top).max(1), SWP_NOZORDER | SWP_NOACTIVATE);
			}
		}
	}
}

fn on_timer(Hwnd: HWND, Id: usize) {
	match Id {
		1usize => {
			flush_log();
			keep_on_top(Hwnd);
			let Tick = STATE.with(|S| {
				let mut G = S.borrow_mut();
				let St = G.as_mut().expect("state");
				St.ticks += 1;
				St.ticks
			});
			if Tick.is_multiple_of(16u32) {
				mirror_rect(Hwnd);
			}
		}
		2usize => {
			let (Due, File) = STATE.with(|S| {
				let G = S.borrow();
				let St = G.as_ref().expect("state");
				(St.deadline.is_some_and(|D| Instant::now() >= D), St.cfg.stop_file.clone())
			});
			if Due {
				logln("stopping: --seconds elapsed");
				unsafe {
					let _ = PostMessageW(Some(Hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
				}
			} else if File.is_some_and(|F| F.exists()) {
				logln("stopping: stop file found");
				unsafe {
					let _ = PostMessageW(Some(Hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
				}
			}
		}
		_ => {}
	}
}

unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Tc = STATE.with(|S| S.try_borrow().ok().and_then(|G| G.as_ref().map(|St| St.taskbar_created)).unwrap_or(0));
	match Msg {
		WM_COPYDATA => on_copydata(Wp, Lp),
		WM_TIMER => {
			on_timer(Hwnd, Wp.0);
			LRESULT(0)
		}
		WM_DISPLAYCHANGE => {
			mirror_rect(Hwnd);
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
		}
		WM_QUERYENDSESSION => LRESULT(1),
		WM_ENDSESSION => {
			if Wp.0 != 0 {
				unsafe {
					let _ = DestroyWindow(Hwnd);
				}
			}
			LRESULT(0)
		}
		WM_CLOSE => {
			unsafe {
				let _ = DestroyWindow(Hwnd);
			}
			LRESULT(0)
		}
		WM_DESTROY => {
			unsafe {
				let _ = KillTimer(Some(Hwnd), 1usize);
				let _ = KillTimer(Some(Hwnd), 2usize);
				PostQuitMessage(0);
			}
			LRESULT(0)
		}
		_ => match method_for(Msg, Tc) {
			Method::Local => {
				note_local(Msg, Tc, Wp, Lp);
				unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
			}
			M => pass_on_other(Msg, Wp, Lp, M),
		},
	}

}

#[link(name = "kernel32")]
unsafe extern "system" {
	fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
}

unsafe extern "system" fn ctrl_handler(_kind: u32) -> i32 {

	let H = OUR_HWND.load(Ordering::SeqCst);
	if H != 0 {
		unsafe {
			let _ = PostMessageW(Some(hwnd_of(H)), WM_CLOSE, WPARAM(0), LPARAM(0));
		}
		1
	} else {
		0
	}

}

fn parse_args() -> Option<Config> {

	let mut Args = std::env::args().skip(1);
	let mut Run = false;
	let mut Cfg = Config {
		seconds: 120,
		out: std::env::temp_dir().join("fw-tray-spy.log"),
		stop_file: None,
		broadcast_start: false,
		broadcast_exit: false,
		show: false,
		allow_no_target: false,
		accept_other_hosts: false,
		full_hex: false,
	};
	while let Some(a) = Args.next() {
		match a.as_str() {
			"--run" => Run = true,
			"--seconds" => Cfg.seconds = Args.next()?.parse().ok()?,
			"--out" => Cfg.out = PathBuf::from(Args.next()?),
			"--stop-file" => Cfg.stop_file = Some(PathBuf::from(Args.next()?)),
			"--broadcast-start" => Cfg.broadcast_start = true,
			"--broadcast-exit" => Cfg.broadcast_exit = true,
			"--show" => Cfg.show = true,
			"--allow-no-target" => Cfg.allow_no_target = true,
			"--accept-other-hosts" => Cfg.accept_other_hosts = true,
			"--full-hex" => Cfg.full_hex = true,
			_ => return None,
		}
	}
	Run.then_some(Cfg)

}

fn usage() {

	eprintln!("tray_spy: creates a window of class Shell_TrayWnd that logs and forwards the tray traffic (see the file header).");
	eprintln!("It does nothing without --run. Options: --run --seconds N --out FILE --stop-file FILE --broadcast-start --broadcast-exit");
	eprintln!("         --show --allow-no-target --accept-other-hosts --full-hex");

}

fn broadcast_taskbar_created(Tc: u32) {
	unsafe {
		let _ = SendNotifyMessageW(HWND_BROADCAST, Tc, WPARAM(0), LPARAM(0));
	}
}

fn main() {

	let Some(Cfg) = parse_args() else {
		usage();
		return;
	};
	unsafe {
		let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
	}
	let Exe = std::env::current_exe().ok().and_then(|P| P.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| "tray_spy.exe".into());
	let Policy = PickPolicy { accept_other_hosts: Cfg.accept_other_hosts };
	let Tc = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };

	let ProbeMe = SelfIdentity { hwnd: 0, pid: std::process::id(), exe: Exe.clone() };
	let Before = tray_windows();
	if !real_tray_present(&Before, &ProbeMe) && !Cfg.allow_no_target {
		eprintln!("tray_spy: no Shell_TrayWnd owned by explorer.exe was found, so there is nothing to forward to. Not starting (--allow-no-target overrides).");
		return;
	}
	if let Action::Forward { target: Target } = decide(&Before, &ProbeMe, Policy) {
		eprintln!("tray_spy: will forward to window {Target:#x}");
	}

	if Cfg.out.exists() {
		let mut Head = [0u8; 64];
		let n = std::fs::File::open(&Cfg.out).and_then(|mut F| F.read(&mut Head)).unwrap_or(usize::MAX);
		if n == usize::MAX || !existing_log_acceptable(&Head[..n]) {
			eprintln!("tray_spy: {} exists and is not a tray_spy log (or cannot be read). Not touching it; pick another --out.", Cfg.out.display());
			return;
		}
	}
	let mut File = match OpenOptions::new().create(true).append(true).open(&Cfg.out) {
		Ok(F) => F,
		Err(E) => {
			eprintln!("tray_spy: cannot open the log {}: {E}", Cfg.out.display());
			return;
		}
	};
	if File.metadata().map(|M| M.len() == 0).unwrap_or(true) {
		let _ = writeln!(File, "{LOG_HEADER}");
	}

	let Deadline = (Cfg.seconds > 0).then(|| Instant::now() + Duration::from_secs(Cfg.seconds));
	let (BroadcastStart, BroadcastExit, Show) = (Cfg.broadcast_start, Cfg.broadcast_exit, Cfg.show);
	let OutPath = Cfg.out.clone();
	STATE.with(|S| {
		*S.borrow_mut() = Some(State {
			cfg: Cfg,
			start: Instant::now(),
			log: std::io::BufWriter::with_capacity(LOG_BUFFER, File),
			me: SelfIdentity { hwnd: 0, pid: std::process::id(), exe: Exe },
			policy: Policy,
			taskbar_created: Tc,
			counts: Counts::default(),
			ticks: 0,
			deadline: Deadline,
			local_seen: HashSet::new(),
		});
	});

	unsafe {
		let Hinst = match GetModuleHandleW(None) {
			Ok(H) => H,
			Err(E) => {
				eprintln!("tray_spy: module handle: {E}");
				return;
			}
		};
		let Class = w!("Shell_TrayWnd");
		let Wc = WNDCLASSEXW {
			cbSize: size_of::<WNDCLASSEXW>() as u32,
			style: CS_DBLCLKS,
			lpfnWndProc: Some(wndproc),
			hbrBackground: GetSysColorBrush(COLOR_HIGHLIGHT),
			hInstance: Hinst.into(),
			lpszClassName: Class,
			..Default::default()
		};
		if RegisterClassExW(&Wc) == 0 {
			eprintln!("tray_spy: RegisterClassExW failed: {}", windows::core::Error::from_thread());
			return;
		}
		let Hwnd = match CreateWindowExW(
			WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
			Class,
			w!(""),
			WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
			0,
			0,
			1,
			1,
			None,
			None,
			Some(Hinst.into()),
			None,
		) {
			Ok(H) => H,
			Err(E) => {
				eprintln!("tray_spy: CreateWindowExW failed: {E}");
				let _ = UnregisterClassW(Class, Some(Hinst.into()));
				return;
			}
		};
		OUR_HWND.store(Hwnd.0 as isize, Ordering::SeqCst);
		STATE.with(|S| {
			if let Some(St) = S.borrow_mut().as_mut() {
				St.me.hwnd = Hwnd.0 as isize;
			}
		});
		let _ = SetConsoleCtrlHandler(Some(ctrl_handler), 1);

		logln(&format!(
			"tray_spy started: pid {}, window {:#x}, log {}, seconds {}, broadcast start/exit {}/{}, TaskbarCreated id {Tc}",
			std::process::id(),
			Hwnd.0 as isize,
			OutPath.display(),
			Deadline.map(|_| "limited").unwrap_or("unlimited"),
			BroadcastStart,
			BroadcastExit
		));
		for W in tray_windows() {
			logln(&format!("  tray window {:#x} class {} pid {} exe {:?}", W.hwnd, W.class, W.pid, W.exe));
		}
		eprintln!("tray_spy: running, window {:#x}, logging to {}", Hwnd.0 as isize, OutPath.display());

		mirror_rect(Hwnd);
		if Show {
			let Ex = GetWindowLongPtrW(Hwnd, GWL_EXSTYLE);
			SetWindowLongPtrW(Hwnd, GWL_EXSTYLE, Ex | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize);
			let _ = SetLayeredWindowAttributes(Hwnd, Default::default(), 40u8, LWA_ALPHA);
			let _ = ShowWindow(Hwnd, SW_SHOWNOACTIVATE);
		}
		keep_on_top(Hwnd);
		SetTimer(Some(Hwnd), 1usize, 250u32, None);
		SetTimer(Some(Hwnd), 2usize, 500u32, None);

		if BroadcastStart {
			logln("broadcasting TaskbarCreated (start)");
			broadcast_taskbar_created(Tc);
		}

		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}

		OUR_HWND.store(0, Ordering::SeqCst);
		let _ = SetConsoleCtrlHandler(Some(ctrl_handler), 0);
		let _ = UnregisterClassW(Class, Some(Hinst.into()));
	}

	if BroadcastExit {
		logln("broadcasting TaskbarCreated (exit)");
		broadcast_taskbar_created(Tc);
	}
	STATE.with(|S| {
		if let Some(St) = S.borrow_mut().as_mut() {
			let c = &St.counts;
			let Line = format!(
				"summary: {} COPYDATA (appbar {}, notify {}, service {}, rect {}, other kinds {}), {} not understood by the parser, {} forwarded, {} refused, {} timed out, {} target gone, {} other messages passed on",
				c.messages, c.by_kind[0], c.by_kind[1], c.by_kind[2], c.by_kind[3], c.other_kind, c.unparsed, c.forwarded, c.refused, c.timed_out, c.target_gone, c.passed_on_other
			);
			let T = St.start.elapsed().as_secs_f64();
			let _ = writeln!(St.log, "[+{T:9.3}s] {Line}");
			let _ = St.log.flush();
			eprintln!("tray_spy: {Line}");
		}
	});

}

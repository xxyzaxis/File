#![windows_subsystem = "windows"]

use std::io::Write;
use std::process::ExitCode;

use fw_shellguard::cli::{self, Mode};
use fw_shellguard::fakes::{MemRegistry, NoHotkey, NullTaskbar, NullWorkAreas, new_rec};
use fw_shellguard::runner::{RunConfig, run_guard};
use fw_shellguard::statefile::{self, FsStore, ShellStateFile};
use fw_shellguard::sys::{Clock, HostLaunch, HostLink, Hotkey, Registry, Sys, TaskbarVisibility, WorkAreas};
use fw_shellguard::win::hotkey::RealHotkey;
use fw_shellguard::win::link::RealLink;
use fw_shellguard::win::procs::RealProcesses;
use fw_shellguard::win::registry::RealRegistry;
use fw_shellguard::win::session::{Names, RealSession, install_end_session_handler};
use fw_shellguard::win::taskbar::RealTaskbar;
use fw_shellguard::win::ui::RealUi;
use fw_shellguard::win::workarea::RealWorkAreas;
use fw_shellguard::win::{SystemClock, console};
use fw_shellguard::{beside, dryrun, paths};

struct Log {
	file: Option<std::fs::File>,
}

impl Log {
	fn open(Dir: &std::path::Path) -> Log {

		let Path = Dir.join("shell-guard.log");
		let _ = std::fs::create_dir_all(Dir);
		if std::fs::metadata(&Path).map(|M| M.len() > 200 * 1024).unwrap_or(false) {
			let _ = std::fs::rename(&Path, Dir.join("shell-guard.log.old"));
		}
		Log { file: std::fs::OpenOptions::new().create(true).append(true).open(Path).ok() }

	}

	fn line(&mut self, Text: &str) {
		if let Some(F) = &mut self.file {
			let _ = writeln!(F, "{} [{}] {Text}", SystemClock.now_ms() / 1000, std::process::id());
		}
	}
}

fn main() -> ExitCode {

	let Args = match cli::parse(std::env::args_os().skip(1)) {
		Ok(a) => a,
		Err(E) => {
			let _ = writeln!(console::out(), "foldwick-shellguard: {E}");
			return ExitCode::from(2);
		}
	};

	if Args.mode == Mode::Check {
		let Dir = paths::state_dir(Args.state_dir.as_deref(), &|K| std::env::var_os(K));
		let State = ShellStateFile::peek(&statefile::path_in(&Dir));
		let _ = writeln!(console::out(), "foldwick-shellguard {} ok (state file: {:?})", env!("CARGO_PKG_VERSION"), State.status);
		return ExitCode::SUCCESS;
	}

	if Args.dry_run {
		let Inputs = dryrun::gather(&Args);
		let mut Out = console::out();
		for Line in dryrun::render(&Inputs, &Args, SystemClock.now_ms()) {
			let _ = writeln!(Out, "{Line}");
		}
		return ExitCode::SUCCESS;
	}

	let Dir = paths::choose_state_dir(Args.state_dir.as_deref(), Args.test_shell.is_some(), &|K| std::env::var_os(K), &std::env::temp_dir(), std::process::id());
	let mut Log = Log::open(&Dir);
	Log.line(&format!("start: {:?} panic={} test_shell={} ignored={:?}", Args.mode, Args.panic, Args.test_shell.is_some(), Args.ignored));
	let mut Logf = |S: &str| Log.line(S);
	let Code = match Args.mode {
		Mode::Beside(Pid) => run_beside(&Args, &Dir, Pid, &mut Logf),
		_ => run_shell(&Args, &Dir, &mut Logf),
	};
	Log.line(&format!("exit {Code}"));
	ExitCode::from(Code.clamp(0, 255) as u8)

}

fn run_beside(Args: &cli::Args, Dir: &std::path::Path, Pid: u32, Log: &mut dyn FnMut(&str)) -> i32 {

	let mut registry = RealRegistry;
	let mut Procs = RealProcesses::new(None);
	let mut Hotkey = NoHotkey;
	let mut session = RealSession::new(Names::real());
	let mut Workarea = RealWorkAreas;
	let mut Taskbar = RealTaskbar;
	let mut Store = FsStore { path: statefile::path_in(Dir) };
	let mut Ui = RealUi;
	install_end_session_handler();
	let mut Sys = Sys {
		clock: &SystemClock,
		registry: &mut registry,
		procs: &mut Procs,
		hotkey: &mut Hotkey,
		session: &mut session,
		workarea: &mut Workarea,
		taskbar: &mut Taskbar,
		store: &mut Store,
		ui: &mut Ui,
	};
	let mut Link = Args.link.as_ref().map(|(R, D)| RealLink::new(R, D));
	beside::run_beside_linked(&mut Sys, Link.as_mut().map(|L| L as &mut dyn HostLink), Pid, Log)

}

fn run_shell(Args: &cli::Args, Dir: &std::path::Path, Log: &mut dyn FnMut(&str)) -> i32 {

	let State = ShellStateFile::peek(&statefile::path_in(Dir));
	let Test = Args.test_shell.is_some();

	let mut real_registry = RealRegistry;
	let mut MemRegistry = MemRegistry::new(Some("test-shell"), new_rec());
	let registry: &mut dyn Registry = if Test { &mut MemRegistry } else { &mut real_registry };

	let mut Procs = RealProcesses::new(Args.test_explorer.clone());
	let mut RealHotkey = RealHotkey::new(if Test { "Local\\foldwick-test-shellguard-escape" } else { "Local\\foldwick-shellguard-escape" });
	let mut no_hotkey = NoHotkey;
	let Hotkey: &mut dyn Hotkey = if !Test || Args.test_hotkey { &mut RealHotkey } else { &mut no_hotkey };
	let mut session = RealSession::new(if Test { Names::test() } else { Names::real() });
	let mut RealWork = RealWorkAreas;
	let mut NullWork = NullWorkAreas::new(new_rec());
	let Workarea: &mut dyn WorkAreas = if Test { &mut NullWork } else { &mut RealWork };
	let mut real_taskbar = RealTaskbar;
	let mut NullTaskbar = NullTaskbar::new(new_rec());
	let Taskbar: &mut dyn TaskbarVisibility = if Test { &mut NullTaskbar } else { &mut real_taskbar };
	let mut Store = FsStore { path: statefile::path_in(Dir) };
	let mut Ui = RealUi;
	install_end_session_handler();

	let Exe = match &Args.test_shell {
		Some(P) => P.clone(),
		None => paths::host_exe(Args.host.as_deref(), &State, std::env::current_exe().ok().as_deref()),
	};
	let HostArgs = if Test { Vec::new() } else { vec!["--shell".to_string(), "--mode".to_string(), "shell".to_string()] };
	let Cfg = RunConfig { launch: HostLaunch { exe: Exe, args: HostArgs, ready_event: format!("Local\\foldwick-shell-ready-{}", std::process::id()) }, panic: Args.panic };
	use fw_shellguard::sys::Session;
	if !Test && !Args.panic && session.claim_guard_instance() {
		if fw_shellguard::win::procs::darken_desktop_colour(Dir) {
			Log("action: paint the bare desktop in the wallpaper's colour for this session (the solid Background colour showed before the desktop)");
		}
		if fw_shellguard::win::procs::mark_startup_run() {
			Log("action: mark this session's start-up programs as run, so that ShellAppRuntime leaves them to the host");
		} else {
			Log("warning: this session's start-up markers could not be written: ShellAppRuntime may start the start-up programs again, the ones switched off in Task Manager included");
		}
		match fw_shellguard::win::procs::start_shell_app_runtime() {
			Ok(true) => Log("action: start ShellAppRuntime (the Store apps' host Explorer would start)"),
			Ok(false) => {}
			Err(E) => Log(&format!("ShellAppRuntime was not started: {E}")),
		}
		if fw_shellguard::win::procs::hide_shell_app_runtime_desktop() {
			Log("action: hide ShellAppRuntime's desktop window (a solid colour over every monitor)");
		}
	}

	let mut Sys = Sys {
		clock: &SystemClock,
		registry,
		procs: &mut Procs,
		hotkey: Hotkey,
		session: &mut session,
		workarea: Workarea,
		taskbar: Taskbar,
		store: &mut Store,
		ui: &mut Ui,
	};
	run_guard(&mut Sys, &Cfg, Log).exit_code

}

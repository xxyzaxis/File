use std::collections::HashSet;

use image::ImageEncoder as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
	BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2};
use windows::Win32::System::Threading::{
	GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, TerminateProcess,
};
use windows::Win32::UI::WindowsAndMessaging::{
	EnumWindows, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible, MoveWindow, PostMessageW, WM_CLOSE,
};
use windows::core::BOOL;

pub const QUIET: Duration = Duration::from_millis(500);
pub const SIZE: (i32, i32) = (1200, 800);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum AppKind {
	Foldwick,
	Explorer,
	Files,
	FilePilot,
	Arke,
	ExplorerPlusPlus,
	DoubleCommander,
	Sigma,
}

impl AppKind {
	pub fn name(self) -> &'static str {
		match self {
			AppKind::Foldwick => "foldwick",
			AppKind::Explorer => "File Explorer",
			AppKind::Files => "Files",
			AppKind::FilePilot => "File Pilot",
			AppKind::Arke => "Arke",
			AppKind::ExplorerPlusPlus => "Explorer++",
			AppKind::DoubleCommander => "Double Commander",
			AppKind::Sigma => "Sigma File Manager",
		}
	}

	pub fn titles_its_folder(self) -> bool {
		!matches!(self, AppKind::DoubleCommander | AppKind::Sigma)
	}

	pub fn opens_a_folder(self) -> bool {
		self != AppKind::Sigma
	}
}

#[derive(Debug, Clone)]
pub struct App {
	pub kind: AppKind,
	pub exe: PathBuf,
	pub env: Vec<(String, String)>,
}

pub fn detect() -> Vec<App> {

	let mut Out = Vec::new();
	let Windir = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
	Out.push(App { kind: AppKind::Explorer, exe: Windir.join("explorer.exe"), env: Vec::new() });
	if let Some(Local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
		let Aliases = Local.join(r"Microsoft\WindowsApps");
		if let Some(Exe) = ["files.exe", "files-stable.exe", "files-preview.exe"].iter().map(|N| Aliases.join(N)).find(|P| P.exists()) {
			Out.push(App { kind: AppKind::Files, exe: Exe, env: Vec::new() });
		}
	}
	if let Some(Exe) = installed_exe(|Name| Name.contains("file pilot") || Name.contains("filepilot")) {
		Out.push(App { kind: AppKind::FilePilot, exe: Exe, env: Vec::new() });
	}
	if let Some(Exe) = arke() {
		Out.push(App { kind: AppKind::Arke, exe: Exe, env: Vec::new() });
	}
	let Others: [(AppKind, &str, fn(&str) -> bool, &str); 3] = [
		(AppKind::ExplorerPlusPlus, "FW_BENCH_EXPLORERPP", |N| N.contains("explorer++"), "explorer++.exe"),
		(AppKind::DoubleCommander, "FW_BENCH_DOUBLECMD", |N| N.contains("double commander"), "doublecmd.exe"),
		(AppKind::Sigma, "FW_BENCH_SIGMA", |N| N.contains("sigma file manager"), "sigma file manager.exe"),
	];
	for (Kind, Var, Installed, File) in Others {
		let Exe = std::env::var_os(Var)
			.map(PathBuf::from)
			.filter(|P| P.is_file())
			.or_else(|| installed_exe(Installed))
			.or_else(|| running_exe(|F| F.eq_ignore_ascii_case(File)));
		if let Some(Exe) = Exe {
			Out.push(App { kind: Kind, exe: Exe, env: Vec::new() });
		}
	}
	Out

}

fn arke() -> Option<PathBuf> {

	if let Some(Exe) = installed_exe(|Name| Name == "arke" || Name.starts_with("arke ")) {
		return Some(Exe);
	}
	let Scoop = std::env::var_os("SCOOP").map(PathBuf::from).or_else(|| std::env::var_os("USERPROFILE").map(|H| PathBuf::from(H).join("scoop")));
	if let Some(Exe) = Scoop.map(|S| S.join(r"apps\arke\current\arke.exe")).filter(|P| P.is_file()) {
		return Some(Exe);
	}
	running_exe(|File| is_arke_exe(File))

}

pub fn is_arke_exe(File: &str) -> bool {

	let F = File.to_ascii_lowercase();
	let Some(Stem) = F.strip_suffix(".exe") else { return false };
	Stem == "arke" || Stem.strip_prefix("arke-").is_some_and(|V| V.starts_with(|c: char| c.is_ascii_digit()) && !V.contains("setup"))

}

fn running_exe(Matches: impl Fn(&str) -> bool) -> Option<PathBuf> {

	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
	unsafe {
		let Snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut Found = None;
		let mut More = Process32FirstW(Snap, &mut E).is_ok();
		while More {
			let N = E.szExeFile.iter().position(|&c| c == 0).unwrap_or(E.szExeFile.len());
			if Matches(&String::from_utf16_lossy(&E.szExeFile[..N])) {
				Found = Proc::open(E.th32ProcessID).map(|P| PathBuf::from(P.image())).filter(|P| P.is_file());
				if Found.is_some() {
					break;
				}
			}
			More = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
		Found
	}

}

fn installed_exe(Matches: impl Fn(&str) -> bool) -> Option<PathBuf> {

	use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW};
	const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
	for Root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
		let W = crate::wide::wide(UNINSTALL);
		let mut Key = HKEY::default();
		if unsafe { RegOpenKeyExW(Root, windows::core::PCWSTR(W.as_ptr()), Some(0), KEY_READ, &mut Key) }.is_err() {
			continue;
		}
		let mut Found = None;
		for I in 0.. {
			let mut Name = [0u16; 256];
			let mut Len = Name.len() as u32;
			if unsafe { RegEnumKeyExW(Key, I, Some(windows::core::PWSTR(Name.as_mut_ptr())), &mut Len, None, None, None, None) }.is_err() {
				break;
			}
			let Sub = format!(r"{UNINSTALL}\{}", String::from_utf16_lossy(&Name[..Len as usize]));
			let Display = reg_string(Root, &Sub, "DisplayName").unwrap_or_default().to_lowercase();
			if !Matches(Display.trim()) {
				continue;
			}
			let Icon = reg_string(Root, &Sub, "DisplayIcon").unwrap_or_default();
			let Exe = PathBuf::from(Icon.split(',').next().unwrap_or("").trim_matches('"'));
			if Exe.extension().is_some_and(|E| E.eq_ignore_ascii_case("exe")) && Exe.exists() {
				Found = Some(Exe);
				break;
			}
			let Dir = reg_string(Root, &Sub, "InstallLocation").unwrap_or_default();
			if let Ok(Rd) = std::fs::read_dir(Dir.trim_matches('"')) {
				if let Some(E) = Rd.flatten().map(|E| E.path()).find(|P| P.extension().is_some_and(|E| E.eq_ignore_ascii_case("exe")) && !P.to_string_lossy().to_lowercase().contains("unins")) {
					Found = Some(E);
					break;
				}
			}
		}
		unsafe {
			let _ = RegCloseKey(Key);
		}
		if Found.is_some() {
			return Found;
		}
	}
	None

}

pub(crate) fn reg_string(Root: windows::Win32::System::Registry::HKEY, Key: &str, Value: &str) -> Option<String> {

	use windows::Win32::System::Registry::{RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
	let (K, V) = (crate::wide::wide(Key), crate::wide::wide(Value));
	let mut Buf = vec![0u16; 1024];
	let mut Len = (Buf.len() * 2) as u32;
	unsafe {
		RegGetValueW(
			Root,
			windows::core::PCWSTR(K.as_ptr()),
			windows::core::PCWSTR(V.as_ptr()),
			RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
			None,
			Some(Buf.as_mut_ptr() as *mut _),
			Some(&mut Len),
		)
	}
	.ok()
	.ok()?;
	let N = (Len as usize / 2).min(Buf.len());
	let S = String::from_utf16_lossy(&Buf[..N]);
	Some(S.trim_end_matches('\0').to_string())

}

#[derive(Debug, Clone)]
struct Win {
	hwnd: isize,
	pid: u32,
	title: String,
}

fn runs_exe(Pid: u32, Exe: &Path) -> bool {

	let Want = Exe.to_string_lossy().replace('/', "\\").to_lowercase();
	Proc::open(Pid).is_some_and(|P| P.image().replace('/', "\\").to_lowercase() == Want)

}

fn big_window(H: isize) -> bool {

	let mut R = RECT::default();
	unsafe { GetWindowRect(hwnd(H), &mut R) }.is_ok() && R.right - R.left >= 400 && R.bottom - R.top >= 300

}

fn windows() -> Vec<Win> {

	unsafe extern "system" fn cb(H: HWND, L: LPARAM) -> BOOL {

		let Out = unsafe { &mut *(L.0 as *mut Vec<Win>) };
		unsafe {
			if IsWindowVisible(H).as_bool() {
				let mut Pid = 0u32;
				GetWindowThreadProcessId(H, Some(&mut Pid));
				let mut Buf = [0u16; 512];
				let N = GetWindowTextW(H, &mut Buf);
				Out.push(Win { hwnd: H.0 as isize, pid: Pid, title: String::from_utf16_lossy(&Buf[..N.max(0) as usize]) });
			}
		}
		BOOL(1)

	}
	let mut Out: Vec<Win> = Vec::new();
	unsafe {
		let _ = EnumWindows(Some(cb), LPARAM(&mut Out as *mut _ as isize));
	}
	Out

}

fn hwnd(H: isize) -> HWND {
	HWND(H as *mut _)
}

struct Grabber {
	dc: windows::Win32::Graphics::Gdi::HDC,
	bmp: windows::Win32::Graphics::Gdi::HBITMAP,
	bits: *mut u8,
	len: usize,
}

impl Grabber {
	fn new(W: i32, H: i32) -> Option<Self> {

		if W <= 0 || H <= 0 {
			return None;
		}
		let Len = crate::thumbs::bgra_bytes(W as u32, H as u32)?;
		unsafe {
			let Screen = GetDC(None);
			let Dc = CreateCompatibleDC(Some(Screen));
			ReleaseDC(None, Screen);
			let Bi = BITMAPINFO {
				bmiHeader: BITMAPINFOHEADER {
					biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
					biWidth: W,
					biHeight: -H,
					biPlanes: 1,
					biBitCount: 32,
					biCompression: BI_RGB.0,
					..Default::default()
				},
				..Default::default()
			};
			let mut Bits: *mut core::ffi::c_void = std::ptr::null_mut();
			let Bmp = CreateDIBSection(Some(Dc), &Bi, DIB_RGB_COLORS, &mut Bits, None, 0).ok()?;
			SelectObject(Dc, Bmp.into());
			Some(Self { dc: Dc, bmp: Bmp, bits: Bits as *mut u8, len: Len })
		}

	}

	fn hash(&mut self, H: HWND) -> Option<u64> {
		unsafe {
			std::ptr::write_bytes(self.bits, 0, self.len);
			if !PrintWindow(H, self.dc, PRINT_WINDOW_FLAGS(2)).as_bool() {
				return None;
			}
			let Px = std::slice::from_raw_parts(self.bits as *const u64, self.len / 8);
			let mut X = 0xcbf2_9ce4_8422_2325u64;
			for V in Px.iter().step_by(2) {
				X = (X ^ V).wrapping_mul(0x0100_0000_01b3);
			}
			Some(X)
		}
	}
}

impl Drop for Grabber {
	fn drop(&mut self) {
		unsafe {
			let _ = DeleteObject(self.bmp.into());
			let _ = DeleteDC(self.dc);
		}
	}
}

struct Proc(HANDLE);

impl Proc {
	fn open(Pid: u32) -> Option<Self> {
		unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | windows::Win32::System::Threading::PROCESS_TERMINATE, false, Pid) }
			.or_else(|_| unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) })
			.ok()
			.map(Proc)
	}

	fn times(&self) -> Option<(u64, f64)> {

		let (mut c, mut E, mut K, mut U) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
		unsafe { GetProcessTimes(self.0, &mut c, &mut E, &mut K, &mut U) }.ok()?;
		let t = |F: FILETIME| ((F.dwHighDateTime as u64) << 32) | F.dwLowDateTime as u64;
		Some((t(c), (t(K) + t(U)) as f64 / 10_000.0))

	}

	fn memory(&self) -> Option<(u64, u64, u64, u64)> {

		let mut M = PROCESS_MEMORY_COUNTERS_EX2 { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
		unsafe { GetProcessMemoryInfo(self.0, &mut M as *mut _ as *mut PROCESS_MEMORY_COUNTERS, M.cb) }.ok()?;
		Some((M.WorkingSetSize as u64, M.PeakWorkingSetSize as u64, M.PrivateUsage as u64, M.PrivateWorkingSetSize as u64))

	}

	fn image(&self) -> String {

		let mut Buf = [0u16; 1024];
		let mut N = Buf.len() as u32;
		unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, windows::core::PWSTR(Buf.as_mut_ptr()), &mut N) }
			.map(|_| String::from_utf16_lossy(&Buf[..N as usize]))
			.unwrap_or_default()

	}
}

impl Drop for Proc {
	fn drop(&mut self) {
		unsafe {
			let _ = CloseHandle(self.0);
		}
	}
}

fn tree(Root: u32) -> Vec<u32> {

	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
	let mut Pairs = Vec::new();
	unsafe {
		let Ok(Snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return vec![Root] };
		let mut E = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
		let mut More = Process32FirstW(Snap, &mut E).is_ok();
		while More {
			Pairs.push((E.th32ProcessID, E.th32ParentProcessID));
			More = Process32NextW(Snap, &mut E).is_ok();
		}
		let _ = CloseHandle(Snap);
	}
	let Created = |Pid: u32| Proc::open(Pid).and_then(|P| P.times()).map(|t| t.0);
	let mut Out = vec![Root];
	let mut I = 0;
	while I < Out.len() {
		let Parent = Out[I];
		let ParentCreated = Created(Parent);
		for &(Pid, Ppid) in &Pairs {
			if Ppid == Parent && Pid != Parent && !Out.contains(&Pid) && Created(Pid).zip(ParentCreated).is_some_and(|(c, P)| c >= P) {
				Out.push(Pid);
			}
		}
		I += 1;
	}
	Out

}

fn cpu_of(Pids: &[u32]) -> std::collections::HashMap<u32, f64> {
	Pids.iter().filter_map(|&Pid| Proc::open(Pid).and_then(|P| P.times()).map(|t| (Pid, t.1))).collect()
}

fn now_filetime() -> u64 {

	let F = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
	((F.dwHighDateTime as u64) << 32) | F.dwLowDateTime as u64

}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct OpenResult {
	pub settled_ms: f64,
	pub window_ms: f64,
	pub cpu_ms: f64,
	pub ram: u64,
	pub peak_ram: u64,
	#[serde(default)]
	pub private: u64,
	#[serde(default)]
	pub private_ws: u64,
	pub shared: bool,
	pub timed_out: bool,
	pub changes: Vec<f64>,
	pub process: String,
	#[serde(default)]
	pub processes: u32,
	#[serde(default, skip_serializing)]
	pub pid: u32,
}

pub fn measure_open(App: &App, Folder: &Path, Timeout: Duration, Cancel: &AtomicBool) -> anyhow::Result<OpenResult> {

	let Leaf = Folder.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	anyhow::ensure!(!Leaf.is_empty(), "folder without a name");
	measure_launch(App, Folder.as_os_str(), &Leaf, QUIET, Timeout, Cancel)

}

pub fn measure_launch(App: &App, Arg: &std::ffi::OsStr, Title: &str, Quiet: Duration, Timeout: Duration, Cancel: &AtomicBool) -> anyhow::Result<OpenResult> {

	let Leaf = Title.to_string();
	let Before: HashSet<isize> = windows().into_iter().map(|W| W.hwnd).collect();
	let LaunchedAt = now_filetime();
	let T0 = Instant::now();
	let mut Cmd = Command::new(&App.exe);
	let Text = Arg.to_string_lossy();
	if Text.contains('&') {
		use std::os::windows::process::CommandExt;
		Cmd.raw_arg(format!("\"{Text}\""));
	} else {
		Cmd.arg(Arg);
	}
	for (K, V) in &App.env {
		Cmd.env(K, V);
	}
	if App.kind == AppKind::Explorer {
		crate::explorer_catch::quiet_for(Timeout + Duration::from_secs(2));
	}
	let mut Child = Cmd.spawn().map_err(|E| anyhow::anyhow!("{}: {E}", App.exe.display()))?;
	let ChildPid = Child.id();

	let Win = loop {
		if Cancel.load(Ordering::Relaxed) {
			anyhow::bail!("cancelled");
		}
		if T0.elapsed() > Timeout {
			anyhow::bail!("{}: no window within {:?}", App.kind.name(), Timeout);
		}
		let Found = windows().into_iter().find(|W| {
			!Before.contains(&W.hwnd)
				&& if App.kind.titles_its_folder() { W.title.contains(&Leaf) } else { (W.pid == ChildPid || runs_exe(W.pid, &App.exe)) && big_window(W.hwnd) }
				&& (App.kind != AppKind::Foldwick || !App.env.iter().any(|(K, _)| K == "FOLDWICK_MULTI_INSTANCE") || W.pid == ChildPid)
		});
		if let Some(W) = Found {
			break W;
		}
		std::thread::sleep(Duration::from_millis(5));
	};
	let WindowMs = T0.elapsed().as_secs_f64() * 1000.0;
	let H = hwnd(Win.hwnd);
	unsafe {
		let (X, Y) = origin();
		let _ = MoveWindow(H, X, Y, SIZE.0, SIZE.1, true);
		use windows::Win32::UI::WindowsAndMessaging::{HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos};
		let _ = SetWindowPos(H, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
	}
	let proc = Proc::open(Win.pid);
	let Shared = proc.as_ref().and_then(|P| P.times()).is_some_and(|(Created, _)| Created < LaunchedAt);
	let mut CpuAtWindow = cpu_of(&[Win.pid]);
	for (Pid, t) in cpu_of(&tree(Win.pid)) {
		CpuAtWindow.entry(Pid).or_insert(t);
	}

	let mut Rect = RECT::default();
	unsafe {
		let _ = GetWindowRect(H, &mut Rect);
	}
	let (W, Hgt) = ((Rect.right - Rect.left).max(SIZE.0), (Rect.bottom - Rect.top).max(SIZE.1));
	let mut Grab = Grabber::new(W, Hgt).ok_or_else(|| anyhow::anyhow!("capture buffer"))?;
	let mut LastHash = None;
	let mut LastChange = T0.elapsed();
	let mut Changes = Vec::new();
	let mut TimedOut = false;
	loop {
		if Cancel.load(Ordering::Relaxed) {
			close(Win.hwnd, &mut Child, App);
			anyhow::bail!("cancelled");
		}
		if !unsafe { IsWindow(Some(H)) }.as_bool() {
			anyhow::bail!("{}: the window closed by itself", App.kind.name());
		}
		let Now = T0.elapsed();
		if let Some(X) = Grab.hash(H) {
			if Some(X) != LastHash {
				LastHash = Some(X);
				LastChange = Now;
				Changes.push(Now.as_secs_f64() * 1000.0);
			}
		}
		if Now.saturating_sub(LastChange) >= Quiet && LastHash.is_some() {
			break;
		}
		if Now > Timeout {
			TimedOut = true;
			break;
		}
		std::thread::sleep(Duration::from_millis(25));
	}
	let (CpuMs, Ram, PeakRam, Private, PrivateWs, Process, Processes) = match &proc {
		Some(P) => {
			let Pids = tree(Win.pid);
			let Cpu: f64 = cpu_of(&Pids)
				.iter()
				.map(|(Pid, Now)| if Shared { (Now - CpuAtWindow.get(Pid).copied().unwrap_or(0.0)).max(0.0) } else { *Now })
				.sum();
			let (mut Ws, mut Private, mut PrivateWs) = (0, 0, 0);
			for &Pid in &Pids {
				if let Some((W, _, Pr, Pw)) = Proc::open(Pid).and_then(|Q| Q.memory()) {
					Ws += W;
					Private += Pr;
					PrivateWs += Pw;
				}
			}
			let Peak = P.memory().map_or(0, |M| M.1);
			(Cpu, Ws, if Shared { 0 } else { Peak }, Private, PrivateWs, P.image(), Pids.len() as u32)
		}
		None => (0.0, 0, 0, 0, 0, String::new(), 0),
	};
	close(Win.hwnd, &mut Child, App);
	Ok(OpenResult {
		settled_ms: LastChange.as_secs_f64() * 1000.0,
		window_ms: WindowMs,
		cpu_ms: CpuMs,
		ram: Ram,
		peak_ram: PeakRam,
		private: Private,
		private_ws: PrivateWs,
		shared: Shared,
		timed_out: TimedOut,
		changes: Changes,
		process: Process,
		processes: Processes,
		pid: Win.pid,
	})

}

pub fn end_process(Pid: u32, Exe: &Path) -> bool {

	if Pid == 0 || Pid == std::process::id() || !runs_exe(Pid, Exe) {
		return false;
	}
	Proc::open(Pid).is_some_and(|P| unsafe { TerminateProcess(P.0, 0) }.is_ok())

}

pub fn exe_version(Exe: &Path) -> Option<String> {

	let V = crate::pe::info(Exe)?.product_version?;
	let V = V.trim();
	(!V.is_empty()).then(|| V.to_string())

}

fn close(Win: isize, Child: &mut std::process::Child, App: &App) {

	let Kind = App.kind;
	let OwnInstance = App.env.iter().any(|(K, _)| K == "FOLDWICK_MULTI_INSTANCE");
	let H = hwnd(Win);
	unsafe {
		let _ = PostMessageW(Some(H), WM_CLOSE, WPARAM(0), LPARAM(0));
	}
	let t = Instant::now();
	while unsafe { IsWindow(Some(H)) }.as_bool() && t.elapsed() < Duration::from_secs(5) {
		std::thread::sleep(Duration::from_millis(30));
	}
	if Kind == AppKind::Foldwick && OwnInstance {
		if t.elapsed() >= Duration::from_secs(5) || matches!(Child.try_wait(), Ok(None)) {
			let Deadline = Instant::now() + Duration::from_secs(3);
			while matches!(Child.try_wait(), Ok(None)) && Instant::now() < Deadline {
				std::thread::sleep(Duration::from_millis(30));
			}
			if matches!(Child.try_wait(), Ok(None)) {
				if let Some(P) = Proc::open(Child.id()) {
					unsafe {
						let _ = TerminateProcess(P.0, 0);
					}
				}
			}
		}
	}
	let _ = Child.try_wait();

}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Machine {
	pub cpu: String,
	pub cores: u32,
	pub ram_gb: u32,
	pub windows: String,
	pub disk: String,
}

pub fn machine(TestDir: &Path) -> Machine {

	use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
	use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
	let Cpu = reg_string(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString")
		.unwrap_or_default()
		.trim()
		.to_string();
	let mut M = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
	let RamGb = if unsafe { GlobalMemoryStatusEx(&mut M) }.is_ok() { ((M.ullTotalPhys as f64) / (1u64 << 30) as f64).round() as u32 } else { 0 };
	let Product = reg_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "ProductName").unwrap_or_default();
	let Build = reg_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuild").unwrap_or_default();
	let Product = if Build.parse::<u32>().is_ok_and(|B| B >= 22000) { Product.replace("Windows 10", "Windows 11") } else { Product };
	let Disk = match crate::drives::seek_penalty(TestDir) {
		Some(true) => "HDD",
		Some(false) => "SSD",
		None => "",
	};
	Machine {
		cpu: Cpu,
		cores: std::thread::available_parallelism().map_or(0, |N| N.get() as u32),
		ram_gb: RamGb,
		windows: format!("{Product} ({Build})"),
		disk: Disk.into(),
	}

}

pub fn shell_copy_quiet(Sources: &[PathBuf], DestDir: &Path) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::{FOF_NO_UI, FOF_NOCONFIRMMKDIR};
	crate::fileops::shell_copy(Sources, DestDir, FOF_NO_UI.0 as u32 | FOF_NOCONFIRMMKDIR.0 as u32)

}

pub fn shell_delete_quiet(Paths: &[PathBuf], Recycle: bool) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {
	crate::fileops::shell_delete_quiet(Paths, Recycle)
}

pub fn shell_move_quiet(Sources: &[PathBuf], DestDir: &Path) -> anyhow::Result<()> {
	crate::fileops::shell_move_quiet(Sources, DestDir)
}

#[cfg(test)]
mod tests {
	#[test]
	fn the_test_never_closes_foldwick_own_windows() {

		use super::{Win, to_close};
		let W = |Hwnd, Pid, Title: &str| Win { hwnd: Hwnd, pid: Pid, title: Title.into() };
		let Wins = [W(1, 10, "fw-bench 100000 - File Explorer"), W(2, 20, "bench/fw-bench 100000 - foldwick"), W(3, 10, "Downloads")];
		assert_eq!(to_close(&Wins, 20), vec![1]);

	}

	#[test]
	fn an_apps_child_processes_are_part_of_it() {

		let mut Child = std::process::Command::new("cmd").args(["/c", "ping -n 30 127.0.0.1 >nul"]).spawn().unwrap();
		std::thread::sleep(std::time::Duration::from_millis(300));
		let Own = super::tree(std::process::id());
		let _ = Child.kill();
		let _ = Child.wait();
		assert_eq!(Own[0], std::process::id());
		assert!(Own.contains(&Child.id()), "{Own:?} lacks {}", Child.id());
		assert!(!Own.contains(&4));

	}

	#[test]
	fn only_test_folder_windows_count_as_left_over() {

		assert!(super::is_test_title("fw-bench empty - Files"));
		assert!(super::is_test_title("FW-BENCH 100000"));
		assert!(!super::is_test_title("Documents - File Explorer"));
		assert!(!super::is_test_title("bench notes.txt - Notepad"));

	}

	#[test]
	fn arke_is_known_by_its_file_name() {

		for Yes in ["arke.exe", "Arke.EXE", "arke-0.10.2.exe", "arke-0.10.2-arm64.exe"] {
			assert!(super::is_arke_exe(Yes), "{Yes}");
		}
		for No in ["arke-0.10.2-setup.exe", "arkenstone.exe", "arke", "arke-indexd.exe", "explorer.exe"] {
			assert!(!super::is_arke_exe(No), "{No}");
		}

	}

	#[test]
	fn task_manager_memory_is_read() {

		let P = super::Proc::open(std::process::id()).unwrap();
		let (Ws, _, Private, PrivateWs) = P.memory().unwrap();
		assert!(PrivateWs > 0 && PrivateWs <= Ws && Private > 0, "{Ws} {Private} {PrivateWs}");

	}

	#[test]
	fn explorer_is_always_found() {

		let Apps = super::detect();
		assert_eq!(Apps[0].kind, super::AppKind::Explorer);
		assert!(Apps[0].exe.exists());

	}

	#[test]
	fn machine_info() {

		let M = super::machine(&std::env::temp_dir());
		assert!(M.cores > 0 && M.ram_gb > 0, "{M:?}");
		assert!(M.windows.starts_with("Windows"), "{M:?}");

	}
}

pub struct Picture {
	pub width: u32,
	pub height: u32,
	pub rgba: Vec<u8>,
	pub png: Vec<u8>,
}

pub fn render_card(Svg: &str, Scale: f32, Fonts: &'static [&'static [u8]]) -> anyhow::Result<Picture> {

	use resvg::{tiny_skia, usvg};
	static FONTS: std::sync::OnceLock<std::sync::Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
	let Opt = usvg::Options {
		fontdb: FONTS
			.get_or_init(|| {
				let mut Db = usvg::fontdb::Database::new();
				Db.load_system_fonts();
				for F in Fonts {
					Db.load_font_data(F.to_vec());
				}
				std::sync::Arc::new(Db)
			})
			.clone(),
		font_family: "Segoe UI".into(),
		..Default::default()
	};
	let Tree = usvg::Tree::from_data(Svg.as_bytes(), &Opt)?;
	let Size = Tree.size();
	let (W, H) = ((Size.width() * Scale).ceil() as u32, (Size.height() * Scale).ceil() as u32);
	let mut Pix = tiny_skia::Pixmap::new(W.max(1), H.max(1)).ok_or_else(|| anyhow::anyhow!("card size"))?;
	resvg::render(&Tree, tiny_skia::Transform::from_scale(Scale, Scale), &mut Pix.as_mut());
	let mut Rgba = Pix.take();
	for Px in Rgba.chunks_exact_mut(4) {
		let a = Px[3] as u32;
		if a > 0 && a < 255 {
			for c in &mut Px[..3] {
				*c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
			}
		}
	}
	let mut Png = Vec::new();
	image::codecs::png::PngEncoder::new(&mut Png).write_image(&Rgba, W, H, image::ExtendedColorType::Rgba8)?;
	Ok(Picture { width: W, height: H, rgba: Rgba, png: Png })

}

pub fn measure_change(HwndRaw: isize, Trigger: impl FnOnce() -> anyhow::Result<()>, Quiet: Duration, Timeout: Duration) -> anyhow::Result<(f64, Vec<f64>)> {

	let H = hwnd(HwndRaw);
	let mut Rect = RECT::default();
	unsafe {
		let _ = GetWindowRect(H, &mut Rect);
	}
	let mut Grab = Grabber::new((Rect.right - Rect.left).max(1), (Rect.bottom - Rect.top).max(1)).ok_or_else(|| anyhow::anyhow!("capture buffer"))?;
	let StartHash = Grab.hash(H);
	let T0 = Instant::now();
	Trigger()?;
	let mut LastHash = StartHash;
	let mut LastChange: Option<Duration> = None;
	let mut Changes = Vec::new();
	loop {
		let Now = T0.elapsed();
		if let Some(X) = Grab.hash(H) {
			if Some(X) != LastHash {
				LastHash = Some(X);
				LastChange = Some(Now);
				Changes.push(Now.as_secs_f64() * 1000.0);
			}
		}
		if let Some(Lc) = LastChange {
			if Now.saturating_sub(Lc) >= Quiet {
				return Ok((Lc.as_secs_f64() * 1000.0, Changes));
			}
		}
		if Now > Timeout {
			anyhow::bail!("no settled picture within {Timeout:?}");
		}
		std::thread::sleep(Duration::from_millis(20));
	}

}

pub fn windows_of(Pid: u32) -> Vec<(isize, String)> {
	windows().into_iter().filter(|W| W.pid == Pid).map(|W| (W.hwnd, W.title)).collect()
}

fn origin() -> (i32, i32) {
	std::env::var("FW_BENCH_ORIGIN")
		.ok()
		.and_then(|V| {
			let (X, Y) = V.split_once(',')?;
			Some((X.trim().parse().ok()?, Y.trim().parse().ok()?))
		})
		.unwrap_or((80, 80))
}

pub fn place_on_top(HwndRaw: isize) {

	use windows::Win32::UI::WindowsAndMessaging::{HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos};
	unsafe {
		let (X, Y) = origin();
		let _ = SetWindowPos(hwnd(HwndRaw), Some(HWND_TOPMOST), X, Y, SIZE.0, SIZE.1, SWP_NOACTIVATE | SWP_SHOWWINDOW);
	}

}

pub fn process_memory(Pid: u32) -> Option<(u64, u64, u32)> {

	let P = Proc::open(Pid)?;
	let (Ws, _, Private, _) = P.memory()?;
	let mut Handles = 0u32;
	unsafe {
		let _ = windows::Win32::System::Threading::GetProcessHandleCount(P.0, &mut Handles);
	}
	Some((Ws, Private, Handles))

}

pub fn close_test_windows() -> usize {

	let Left = to_close(&windows(), std::process::id());
	for &H in &Left {
		post_close(H);
	}
	Left.len()

}

fn to_close(Wins: &[Win], OwnPid: u32) -> Vec<isize> {
	Wins.iter().filter(|W| W.pid != OwnPid && is_test_title(&W.title)).map(|W| W.hwnd).collect()
}

fn is_test_title(Title: &str) -> bool {
	Title.to_lowercase().contains("fw-bench")
}

pub fn post_close(HwndRaw: isize) {

	use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
	unsafe {
		let _ = PostMessageW(Some(hwnd(HwndRaw)), WM_CLOSE, WPARAM(0), LPARAM(0));
	}

}

#[derive(Debug, Clone, Copy)]
pub struct InProcess {
	pub ms: f64,
	pub cpu_ms: f64,
	pub extra_mb: f64,
}

pub fn measure_in_process<T>(F: impl FnOnce() -> T) -> (T, InProcess) {

	use std::sync::Arc;
	use std::sync::atomic::AtomicU64;
	let Me = Proc::open(std::process::id());
	let Private = |P: &Option<Proc>| P.as_ref().and_then(|P| P.memory()).map_or(0, |M| M.2);
	let StartMem = Private(&Me);
	let StartCpu = Me.as_ref().and_then(|P| P.times()).map_or(0.0, |t| t.1);
	let Done = Arc::new(AtomicBool::new(false));
	let Peak = Arc::new(AtomicU64::new(StartMem));
	let Sampler = {
		let (Done, Peak) = (Done.clone(), Peak.clone());
		std::thread::spawn(move || {
			let Me = Proc::open(std::process::id());
			while !Done.load(Ordering::Relaxed) {
				let M = Me.as_ref().and_then(|P| P.memory()).map_or(0, |M| M.2);
				Peak.fetch_max(M, Ordering::Relaxed);
				std::thread::sleep(Duration::from_millis(5));
			}
		})
	};
	let t = Instant::now();
	let Out = F();
	let Ms = t.elapsed().as_secs_f64() * 1000.0;
	Done.store(true, Ordering::Relaxed);
	let _ = Sampler.join();
	let EndCpu = Me.as_ref().and_then(|P| P.times()).map_or(0.0, |t| t.1);
	Peak.fetch_max(Private(&Me), Ordering::Relaxed);
	let Extra = Peak.load(Ordering::Relaxed).saturating_sub(StartMem);
	(Out, InProcess { ms: Ms, cpu_ms: (EndCpu - StartCpu).max(0.0), extra_mb: Extra as f64 / 1048576.0 })

}

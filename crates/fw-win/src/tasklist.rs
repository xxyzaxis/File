use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::WindowsAndMessaging::{
	EnumWindows, GA_PARENT, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetDesktopWindow, GetLayeredWindowAttributes, GetWindow, GetWindowLongPtrW,
	GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, LWA_ALPHA, WS_EX_APPWINDOW, WS_EX_LAYERED,
	WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};
use windows::core::{BOOL, PWSTR};

#[derive(Clone, Debug)]
pub struct Task {
	pub hwnd: isize,
	pub title: String,
	pub pid: u32,
	pub exe: Option<PathBuf>,
	pub app_id: Option<String>,
	pub minimized: bool,
	pub relaunch: Option<Relaunch>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relaunch {
	pub program: PathBuf,
	pub args: String,
	pub name: Option<String>,
	pub icon: Option<(PathBuf, i32)>,
}

pub fn icon_resource(Text: &str) -> Option<(PathBuf, i32)> {

	let T = Text.trim().trim_start_matches('@');
	let (File, Index) = match T.rsplit_once(',') {
		Some((F, I)) if I.trim().parse::<i32>().is_ok() => (F, I.trim().parse::<i32>().ok()?),
		_ => (T, 0),
	};
	let File = File.trim().trim_matches('"');
	(!File.is_empty()).then(|| (PathBuf::from(File), Index))

}

pub fn relaunch_of(Command: &str, Name: Option<String>) -> Option<Relaunch> {

	let Line = Command.trim();
	let End = Line.to_ascii_lowercase().find(".exe")? + 4;
	let Program = Line[..End].trim().trim_matches('"');
	if Program.is_empty() {
		return None;
	}
	let Args = Line[End..].trim_start_matches('"').trim().to_string();
	let Name = Name.map(|N| N.trim().to_string()).filter(|N| !N.is_empty() && !N.starts_with('@'));
	Some(Relaunch { program: PathBuf::from(Program), args: Args, name: Name, icon: None })

}

impl Task {
	pub fn group(&self) -> String {
		match (&self.app_id, &self.exe) {
			(Some(Id), _) => Id.to_lowercase(),
			(None, Some(Exe)) => Exe.to_string_lossy().to_lowercase(),
			(None, None) => format!("pid:{}", self.pid),
		}
	}
}

pub fn style_is_task(HasOwner: bool, ExStyle: u32) -> bool {

	let Tool = ExStyle & WS_EX_TOOLWINDOW.0 != 0;
	let NoActivate = ExStyle & WS_EX_NOACTIVATE.0 != 0;
	if Tool && NoActivate {
		return false;
	}
	if ExStyle & WS_EX_APPWINDOW.0 != 0 {
		return true;
	}
	!HasOwner && !Tool && !NoActivate

}

pub fn see_through(ExStyle: u32, AlphaFlags: u32, Alpha: u8) -> bool {
	ExStyle & WS_EX_LAYERED.0 != 0 && AlphaFlags & LWA_ALPHA.0 != 0 && Alpha == 0
}

fn fully_see_through(H: HWND, ExStyle: u32) -> bool {

	if ExStyle & WS_EX_LAYERED.0 == 0 {
		return false;
	}
	let mut Alpha: u8 = 255;
	let mut Flags = LWA_ALPHA;
	unsafe { GetLayeredWindowAttributes(H, None, Some(&mut Alpha), Some(&mut Flags)) }.is_ok() && see_through(ExStyle, Flags.0, Alpha)

}

pub fn is_helper(Title: &str, Width: i32, Height: i32, Minimized: bool, SeenReal: bool) -> bool {
	!Minimized && (crate::switcher::rules::is_speck(Width, Height) && !SeenReal || Title.is_empty() && (Width <= 0 || Height <= 0))
}

pub(crate) fn cloaked(H: HWND) -> bool {

	let mut V: u32 = 0;
	unsafe { DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut V as *mut u32 as *mut _, 4) }.is_ok() && V != 0

}

fn top_level(H: HWND) -> bool {

	let Parent = unsafe { GetAncestor(H, GA_PARENT) };
	Parent.is_invalid() || Parent == unsafe { GetDesktopWindow() }

}

fn title(H: HWND) -> String {

	let N = unsafe { GetWindowTextLengthW(H) };
	if N <= 0 {
		return String::new();
	}
	let mut Buf = vec![0u16; N as usize + 1];
	let Got = unsafe { GetWindowTextW(H, &mut Buf) };
	String::from_utf16_lossy(&Buf[..Got.max(0) as usize])

}

pub(crate) fn exe_of(Pid: u32) -> Option<PathBuf> {
	unsafe {
		let P = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid).ok()?;
		let mut Buf = [0u16; 1024];
		let mut Len = Buf.len() as u32;
		let R = QueryFullProcessImageNameW(P, PROCESS_NAME_WIN32, PWSTR(Buf.as_mut_ptr()), &mut Len);
		let _ = CloseHandle(P);
		R.ok()?;
		Some(PathBuf::from(String::from_utf16_lossy(&Buf[..Len as usize])))
	}
}

pub fn process_exe_path(Pid: u32) -> Option<PathBuf> {
	exe_of(Pid)
}

fn identity_of(H: HWND) -> (Option<String>, Option<Relaunch>) {

	use windows::Win32::Foundation::PROPERTYKEY;
	use windows::Win32::Storage::EnhancedStorage::{
		PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand, PKEY_AppUserModel_RelaunchDisplayNameResource, PKEY_AppUserModel_RelaunchIconResource,
	};
	use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
	use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
	unsafe {
		let Ok(Store) = SHGetPropertyStoreForWindow::<IPropertyStore>(H) else { return (None, None) };
		let Text = |Key: &PROPERTYKEY| -> Option<String> {
			let V = Store.GetValue(Key).ok()?;
			let P = PropVariantToStringAlloc(&V).ok()?;
			let S = P.to_string().ok();
			windows::Win32::System::Com::CoTaskMemFree(Some(P.0 as *const _));
			S.filter(|S| !S.is_empty())
		};
		let Id = Text(&PKEY_AppUserModel_ID);
		let Relaunch = Text(&PKEY_AppUserModel_RelaunchCommand)
			.and_then(|c| relaunch_of(&c, Text(&PKEY_AppUserModel_RelaunchDisplayNameResource)))
			.filter(|R| R.program.is_file())
			.map(|mut R| {
				R.icon = Text(&PKEY_AppUserModel_RelaunchIconResource).and_then(|T| icon_resource(&T)).filter(|(F, _)| F.is_file());
				R
			});
		(Id, Relaunch)
	}

}

fn task_surface(HasOwner: bool, Ex: u32, ShellOverlay: impl FnOnce() -> bool) -> bool {
	style_is_task(HasOwner, Ex) && (Ex & WS_EX_TOPMOST.0 == 0 || !ShellOverlay())
}

fn task_candidate(H: HWND, Elsewhere: &[isize]) -> bool {

	let Ex = unsafe { GetWindowLongPtrW(H, GWL_EXSTYLE) } as u32;
	let HasOwner = unsafe { GetWindow(H, GW_OWNER) }.is_ok_and(|O| !O.is_invalid());
	task_surface(HasOwner, Ex, || crate::dock::toastpos::is_shell_overlay(H, Ex)) && (!cloaked(H) || Elsewhere.contains(&(H.0 as isize))) && !fully_see_through(H, Ex)

}

fn on_other_desktops() -> Vec<isize> {

	use crate::switcher::rules::{CLOAKED_APP, Desktop};
	use crate::switcher::source::{ComRoute, cloak_bits, desktops};
	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		let Out = unsafe { &mut *(L.0 as *mut Vec<isize>) };
		let Cloak = cloak_bits(H);
		if Cloak != 0 && Cloak & CLOAKED_APP == 0 && unsafe { IsWindowVisible(H) }.as_bool() && unsafe { GetWindowTextLengthW(H) } > 0 {
			Out.push(H.0 as isize);
		}
		BOOL(1)

	}
	let mut Cloaked: Vec<isize> = Vec::new();
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Cloaked as *mut Vec<isize> as isize));
	}
	desktops(Cloaked, ComRoute::OwnThread).into_iter().filter(|(_, D)| *D == Desktop::Other).map(|(H, _)| H).collect()

}

fn task_of(H: HWND, Elsewhere: &[isize]) -> Option<Task> {
	unsafe {
		if !IsWindowVisible(H).as_bool() || !top_level(H) || !task_candidate(H, Elsewhere) {
			return None;
		}
		let mut R = RECT::default();
		let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(H, &mut R);
		let mut Pid = 0u32;
		GetWindowThreadProcessId(H, Some(&mut Pid));
		let title = title(H);
		let Minimized = IsIconic(H).as_bool();
		let SeenReal = crate::switcher::rules::seen_at_real_size(H.0 as isize, R.right - R.left, R.bottom - R.top);
		if is_helper(&title, R.right - R.left, R.bottom - R.top, Minimized, SeenReal) {
			return None;
		}
		let (AppId, Relaunch) = identity_of(H);
		Some(Task { hwnd: H.0 as isize, title, pid: Pid, exe: exe_of(Pid), app_id: AppId, minimized: Minimized, relaunch: Relaunch })
	}
}

pub fn processes_with_task_windows(Exe: &std::path::Path) -> Vec<u32> {

	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		let Out = unsafe { &mut *(L.0 as *mut Vec<u32>) };
		if let Some(Pid) = task_window_pid(H) && !Out.contains(&Pid) {
			Out.push(Pid);
		}
		BOOL(1)

	}
	let mut Pids: Vec<u32> = Vec::new();
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Pids as *mut Vec<u32> as isize));
	}
	let Want = Exe.to_string_lossy().to_lowercase();
	Pids.into_iter().filter(|&Pid| exe_of(Pid).is_some_and(|E| E.to_string_lossy().to_lowercase() == Want)).collect()

}

fn task_window_pid(H: HWND) -> Option<u32> {
	unsafe {
		if !IsWindowVisible(H).as_bool() || !task_candidate(H, &[]) {
			return None;
		}
		let mut R = RECT::default();
		let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(H, &mut R);
		if !IsIconic(H).as_bool() && (R.right - R.left <= 0 || R.bottom - R.top <= 0) {
			return None;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(H, Some(&mut Pid));
		(Pid != 0).then_some(Pid)
	}
}

pub(crate) fn normalize_exe_path(path: &std::path::Path) -> String {

	let S = path.to_string_lossy();
	let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
	S.replace('/', "\\").to_lowercase()

}

pub(crate) fn exe_match_rank(Found: &std::path::Path, Target: &std::path::Path) -> u8 {

	if normalize_exe_path(Found) == normalize_exe_path(Target) {
		return 2;
	}
	match (Found.file_name(), Target.file_name()) {
		(Some(a), Some(B)) if !a.is_empty() && a.to_string_lossy().eq_ignore_ascii_case(&B.to_string_lossy()) => 1,
		_ => 0,
	}

}

pub fn window_for_program(Exe: &std::path::Path) -> Option<isize> {

	struct Search {
		want: String,
		found: Option<isize>,
	}
	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		let Search = unsafe { &mut *(L.0 as *mut Search) };
		if task_window_pid(H).and_then(exe_of).is_some_and(|E| normalize_exe_path(&E) == Search.want) {
			Search.found = Some(H.0 as isize);
			return BOOL(0);
		}
		BOOL(1)

	}
	let mut Search = Search { want: normalize_exe_path(Exe), found: None };
	unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut Search as *mut Search as isize)); }
	Search.found

}

pub fn window_for_program_matching(Exe: &std::path::Path) -> Option<isize> {

	struct Search<'a> {
		target: &'a std::path::Path,
		exact: Option<isize>,
		by_name: Option<isize>,
	}
	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		let Search = unsafe { &mut *(L.0 as *mut Search<'_>) };
		if let Some(Found) = task_window_pid(H).and_then(exe_of) {
			match exe_match_rank(&Found, Search.target) {
				2 => {
					Search.exact = Some(H.0 as isize);
					return BOOL(0);
				}
				1 if Search.by_name.is_none() => {
					Search.by_name = Some(H.0 as isize);
				}
				_ => {}
			}
		}
		BOOL(1)

	}
	let mut Search = Search { target: Exe, exact: None, by_name: None };
	unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut Search as *mut Search<'_> as isize)); }
	Search.exact.or(Search.by_name)

}

pub(crate) fn hidden_main_window_for_program(Exe: &std::path::Path) -> Option<isize> {

	struct Search<'a> {
		target: &'a std::path::Path,
		best: Option<(u8, u64, isize)>,
	}
	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		let Search = unsafe { &mut *(L.0 as *mut Search<'_>) };
		let Some((Found, Area)) = hidden_main_window(H) else { return BOOL(1); };
		let Rank = exe_match_rank(&Found, Search.target);
		if Rank > 0 && Search.best.is_none_or(|(BestRank, BestArea, _)| (Rank, Area) > (BestRank, BestArea)) {
			Search.best = Some((Rank, Area, H.0 as isize));
		}
		BOOL(1)

	}
	let mut Search = Search { target: Exe, best: None };
	unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut Search as *mut Search<'_> as isize)); }
	Search.best.map(|(_, _, Hwnd)| Hwnd)

}

pub fn hidden_main_window_of(Exe: &std::path::Path) -> Option<isize> {
	hidden_main_window_for_program(Exe)
}

fn hidden_main_window(H: HWND) -> Option<(PathBuf, u64)> {
	unsafe {
		if IsWindowVisible(H).as_bool() || !top_level(H) || cloaked(H) {
			return None;
		}
		let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		let HasOwner = GetWindow(H, GW_OWNER).is_ok_and(|O| !O.is_invalid());
		if HasOwner || Ex & WS_EX_TOOLWINDOW.0 != 0 || Ex & WS_EX_NOACTIVATE.0 != 0 {
			return None;
		}
		let title = title(H);
		if title.is_empty() {
			return None;
		}
		let mut ClassBuf = [0u16; 128];
		let ClassLen = GetClassNameW(H, &mut ClassBuf);
		let Class = if ClassLen > 0 { String::from_utf16_lossy(&ClassBuf[..ClassLen as usize]) } else { String::new() };
		let mut Placement = windows::Win32::UI::WindowsAndMessaging::WINDOWPLACEMENT::default();
		Placement.length = size_of::<windows::Win32::UI::WindowsAndMessaging::WINDOWPLACEMENT>() as u32;
		let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowPlacement(H, &mut Placement);
		let Width = Placement.rcNormalPosition.right - Placement.rcNormalPosition.left;
		let Height = Placement.rcNormalPosition.bottom - Placement.rcNormalPosition.top;
		if !hidden_main_window_candidate(&Class, &title, Width, Height) {
			return None;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(H, Some(&mut Pid));
		let Program = (Pid != 0).then(|| exe_of(Pid)).flatten()?;
		Some((Program, (Width.max(0) as u64) * (Height.max(0) as u64)))
	}
}

pub(crate) fn hidden_main_window_candidate(Class: &str, Title: &str, Width: i32, Height: i32) -> bool {

	if Width < 400 || Height < 300 {
		return false;
	}
	let Class = Class.to_ascii_lowercase();
	let Title = Title.to_lowercase();
	if Title.is_empty() || Title == "program manager" {
		return false;
	}
	let Helper = ["trayicon", "notifyicon", "messagewindow", "powermessagewindow", "systemmessagewindow", "msctfime", "ime"];
	!Helper.iter().any(|Word| Class.contains(Word) || Title.contains(Word))

}

fn program_windows(Exe: &std::path::Path) -> Vec<HWND> {

	use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, HWND_MESSAGE};
	use windows::core::PCWSTR;

	struct Search<'a> {
		target: &'a std::path::Path,
		own_pid: u32,
		found: Vec<HWND>,
	}
	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		let Search = unsafe { &mut *(L.0 as *mut Search<'_>) };
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
		if Pid != 0 && Pid != Search.own_pid && exe_of(Pid).is_some_and(|E| exe_match_rank(&E, Search.target) > 0) {
			Search.found.push(H);
		}
		BOOL(1)

	}
	let OwnPid = std::process::id();
	let mut Search = Search { target: Exe, own_pid: OwnPid, found: Vec::new() };
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Search as *mut Search<'_> as isize));
	}
	let mut After = HWND::default();
	for _ in 0..4096 {
		let Ok(H) = (unsafe { FindWindowExW(Some(HWND_MESSAGE), Some(After), PCWSTR::null(), PCWSTR::null()) }) else { break };
		if H.0.is_null() {
			break;
		}
		After = H;
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
		if Pid != 0 && Pid != OwnPid && exe_of(Pid).is_some_and(|E| exe_match_rank(&E, Exe) > 0) {
			Search.found.push(H);
		}
	}
	Search.found

}

pub fn has_running_windows_for_program(Exe: &std::path::Path) -> bool {
	!program_windows(Exe).is_empty()
}

pub fn request_tray_reregister_for_program(Exe: &std::path::Path) -> usize {

	use windows::Win32::Foundation::WPARAM;
	use windows::Win32::UI::WindowsAndMessaging::{RegisterWindowMessageW, SendNotifyMessageW};
	use windows::core::w;

	static TASKBAR_CREATED: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
	let Tc = *TASKBAR_CREATED.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
	if Tc == 0 {
		return 0;
	}
	let mut Told = 0;
	for H in program_windows(Exe) {
		if unsafe { SendNotifyMessageW(H, Tc, WPARAM(0), LPARAM(0)) }.is_ok() {
			Told += 1;
		}
	}
	Told

}

pub fn tasks() -> Vec<Task> {
	tasks_on(false)
}

pub fn tasks_on(AllDesktops: bool) -> Vec<Task> {

	struct Walk {
		elsewhere: Vec<isize>,
		out: Vec<Task>,
	}
	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> BOOL {

		let Walk = unsafe { &mut *(L.0 as *mut Walk) };
		if let Some(T) = task_of(H, &Walk.elsewhere) {
			Walk.out.push(T);
		}
		BOOL(1)

	}
	let mut Walk = Walk { elsewhere: if AllDesktops { on_other_desktops() } else { Vec::new() }, out: Vec::new() };
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Walk as *mut Walk as isize));
	}
	let Walk { elsewhere: Elsewhere, out: Out } = Walk;
	let mut Known = KNOWN.lock().unwrap_or_else(|E| E.into_inner());
	let Front = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }.0 as isize;
	let mut Asked = Known.windows.clone();
	if Front != 0 {
		Asked.push(Front);
	}
	let mut Out = with_known(Out, &Asked, |H| task_of(HWND(H as *mut _), &Elsewhere));
	Known.windows.clear();
	Known.windows.extend(Out.iter().map(|T| T.hwnd));
	Known.read_marks();
	Out.retain(|T| Known.hidden.binary_search(&T.hwnd).is_err());
	Out

}

pub(crate) fn off_taskbar(Hwnd: isize) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::GetPropW;
	!unsafe { GetPropW(HWND(Hwnd as *mut _), windows::core::w!("ITaskList_Deleted")) }.0.is_null()

}

#[derive(Default)]
struct Known {
	windows: Vec<isize>,
	hidden: Vec<isize>,
	revision: u64,
}

static KNOWN: std::sync::LazyLock<std::sync::Mutex<Known>> = std::sync::LazyLock::new(Default::default);

impl Known {
	fn read_marks(&mut self) {

		let mut Hidden: Vec<_> = self.windows.iter().copied().filter(|&H| off_taskbar(H)).collect();
		Hidden.sort_unstable();
		if self.hidden != Hidden {
			self.hidden = Hidden;
			self.revision = self.revision.wrapping_add(1);
		}

	}

	fn changed_since(&mut self, Seen: &mut u64) -> bool {

		self.read_marks();
		std::mem::replace(Seen, self.revision) != self.revision

	}
}

fn with_known(mut Listed: Vec<Task>, Known: &[isize], Check: impl Fn(isize) -> Option<Task>) -> Vec<Task> {

	for &H in Known {
		if Listed.iter().any(|T| T.hwnd == H) {
			continue;
		}
		if let Some(T) = Check(H) {
			Listed.push(T);
		}
	}
	Listed

}

pub fn grouped(Tasks: Vec<Task>) -> Vec<(String, Vec<Task>)> {

	let mut Groups: Vec<(String, Vec<Task>)> = Vec::new();
	for T in Tasks {
		let K = T.group();
		match Groups.iter_mut().find(|G| G.0 == K) {
			Some(G) => G.1.push(T),
			None => Groups.push((K, vec![T])),
		}
	}
	Groups

}

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
	pub list: bool,
	pub titles: bool,
	pub active: bool,
}

thread_local! {
	static EVENTS: RefCell<Option<Sender<u32>>> = const { RefCell::new(None) };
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

	if IdObject != 0 || IdChild != 0 || Hwnd.is_invalid() {
		return;
	}
	EVENTS.with(|E| {
		if let Some(Tx) = E.borrow().as_ref() {
			let _ = Tx.send(Event);
		}
	});

}

pub struct TaskWatch {
	thread: u32,
}

impl Drop for TaskWatch {
	fn drop(&mut self) {

		use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
		unsafe {
			let _ = PostThreadMessageW(self.thread, WM_QUIT, windows::Win32::Foundation::WPARAM(0), LPARAM(0));
		}

	}
}

fn classify(Event: u32, c: &mut Changes) {

	use windows::Win32::UI::WindowsAndMessaging::{
		EVENT_OBJECT_CLOAKED, EVENT_OBJECT_CREATE, EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_PARENTCHANGE, EVENT_OBJECT_SHOW,
		EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART,
	};
	match Event {
		EVENT_OBJECT_CREATE | EVENT_OBJECT_DESTROY | EVENT_OBJECT_SHOW | EVENT_OBJECT_HIDE | EVENT_OBJECT_CLOAKED | EVENT_OBJECT_UNCLOAKED | EVENT_OBJECT_PARENTCHANGE => {
			c.list = true
		}
		EVENT_OBJECT_NAMECHANGE => c.titles = true,
		EVENT_SYSTEM_FOREGROUND | EVENT_SYSTEM_MINIMIZESTART | EVENT_SYSTEM_MINIMIZEEND => c.active = true,
		_ => {}
	}

}

pub fn watch(OnChange: impl Fn(Changes) + Send + 'static) -> anyhow::Result<TaskWatch> {

	use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
	use windows::Win32::UI::WindowsAndMessaging::{
		DispatchMessageW, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_PARENTCHANGE, EVENT_OBJECT_UNCLOAKED,
		EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, GetMessageW, MSG, TranslateMessage, WINEVENT_OUTOFCONTEXT,
	};
	let (Tx, Rx): (Sender<u32>, Receiver<u32>) = std::sync::mpsc::channel();
	let (ReadyTx, ReadyRx) = std::sync::mpsc::channel::<u32>();
	std::thread::Builder::new().name("fw-taskwatch".into()).spawn(move || {
		EVENTS.with(|E| *E.borrow_mut() = Some(Tx));
		let Ranges = [
			(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
			(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
			(EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
			(EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
			(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
			(EVENT_OBJECT_PARENTCHANGE, EVENT_OBJECT_PARENTCHANGE),
		];
		let Hooks: Vec<_> = Ranges.iter().map(|&(a, B)| unsafe { SetWinEventHook(a, B, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT) }).collect();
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
	std::thread::Builder::new().name("fw-taskwatch-coalesce".into()).spawn(move || {
		let Interval = Duration::from_secs(1);
		let mut Next = std::time::Instant::now() + Interval;
		let mut Seen = 0;
		loop {
			let mut c = Changes::default();
			match Rx.recv_timeout(Next.saturating_duration_since(std::time::Instant::now())) {
				Ok(First) => classify(First, &mut c),
				Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
				Err(_) => return,
			}
			if std::time::Instant::now() >= Next {
				Next = std::time::Instant::now() + Interval;
				c.list |= KNOWN.lock().unwrap_or_else(|E| E.into_inner()).changed_since(&mut Seen);
			}
			let Until = std::time::Instant::now() + Duration::from_millis(16);
			loop {
				let Left = Until.saturating_duration_since(std::time::Instant::now());
				match Rx.recv_timeout(Left) {
					Ok(E) => classify(E, &mut c),
					Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
					Err(_) => return,
				}
			}
			if c != Changes::default() {
				OnChange(c);
			}
		}
	})?;
	Ok(TaskWatch { thread: Thread })

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn style_rules_match_explorer() {

		let Tool = WS_EX_TOOLWINDOW.0;
		let App = WS_EX_APPWINDOW.0;
		assert!(style_is_task(false, 0), "a plain top-level window");
		assert!(!style_is_task(true, 0), "an owned dialog has no button");
		assert!(!style_is_task(false, Tool), "tool windows have none");
		assert!(style_is_task(true, App), "APPWINDOW forces a button, even owned");
		assert!(style_is_task(false, Tool | App), "APPWINDOW wins over TOOLWINDOW");
		assert!(!style_is_task(false, WS_EX_NOACTIVATE.0));
		assert!(!style_is_task(false, Tool | WS_EX_NOACTIVATE.0 | App), "a toast banner gets no button");

	}

	#[test]
	fn a_windows_11_banner_is_not_an_always_on_top_app() {

		let Ex = 0x0020_0008;
		assert!(style_is_task(false, Ex), "styles alone admit this banner");
		assert!(!task_surface(false, Ex, || true), "the shell overlay gets no button");
		assert!(task_surface(false, Ex, || false), "another app can have the same styles");
		assert!(task_surface(false, 0x0020_0000, || panic!("ordinary windows need no shell lookup")));

	}

	#[test]
	fn groups_by_app_id_then_program() {

		let T = |Pid, Exe: &str, Id: Option<&str>| Task { hwnd: Pid as isize, title: String::new(), pid: Pid, exe: Some(PathBuf::from(Exe)), app_id: Id.map(String::from), minimized: false, relaunch: None };
		let G = grouped(vec![
			T(1, r"C:\a\Chrome.exe", None),
			T(2, r"C:\b\code.exe", Some("Microsoft.VisualStudioCode")),
			T(3, r"C:\A\chrome.exe", None),
			T(4, r"C:\c\other.exe", Some("microsoft.visualstudiocode")),
		]);
		assert_eq!(G.len(), 2);
		assert_eq!(G[0].1.iter().map(|T| T.pid).collect::<Vec<_>>(), vec![1, 3]);
		assert_eq!(G[1].1.iter().map(|T| T.pid).collect::<Vec<_>>(), vec![2, 4]);

	}

	#[test]
	fn notices_a_new_window_quickly() {

		use std::sync::{Arc, Mutex};
		use windows::Win32::UI::WindowsAndMessaging::{
			CreateWindowExW, DestroyWindow, SW_SHOWNOACTIVATE, ShowWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
		};
		let Seen: Arc<Mutex<Vec<(std::time::Instant, Changes)>>> = Default::default();
		let S2 = Seen.clone();
		let _w = watch(move |c| S2.lock().unwrap().push((std::time::Instant::now(), c))).unwrap();
		std::thread::sleep(Duration::from_millis(200));
		Seen.lock().unwrap().clear();
		let Class = crate::wide::wide("STATIC");
		let Title = crate::wide::wide("rf tasklist test");
		let ShownAt;
		let H = unsafe {
			let H = CreateWindowExW(
				WINDOW_EX_STYLE(0),
				windows::core::PCWSTR(Class.as_ptr()),
				windows::core::PCWSTR(Title.as_ptr()),
				WS_OVERLAPPEDWINDOW,
				-4000,
				-4000,
				200,
				100,
				None,
				None,
				None,
				None,
			)
			.unwrap();
			ShownAt = std::time::Instant::now();
			let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
			H
		};
		let Deadline = std::time::Instant::now() + Duration::from_secs(2);
		let mut Latency = None;
		while std::time::Instant::now() < Deadline {
			if let Some((T, _)) = Seen.lock().unwrap().iter().find(|(_, c)| c.list) {
				Latency = Some(T.duration_since(ShownAt));
				break;
			}
			std::thread::sleep(Duration::from_millis(5));
		}
		let Listed = tasks().iter().any(|T| T.hwnd == H.0 as isize && T.title == "rf tasklist test");
		let Exe = exe_of(std::process::id()).expect("test process path");
		let Found = window_for_program(&Exe).is_some_and(|Hwnd| task_window_pid(HWND(Hwnd as *mut _)) == Some(std::process::id()));
		let WrongPath = Exe.with_file_name("fw-other-program.exe");
		let WrongFound = window_for_program(&WrongPath);
		unsafe {
			let _ = DestroyWindow(H);
		}
		let Latency = Latency.expect("the new window was reported");
		assert!(Listed, "and it is a task");
		assert!(Found, "the launch activation lookup finds a task window of this executable");
		assert_eq!(WrongFound, None, "the lookup does not select a different executable");
		assert!(Latency < Duration::from_millis(500), "reported after {Latency:?}");
		eprintln!("new window reported after {Latency:?}");

	}

	#[test]
	fn a_window_can_leave_the_taskbar_and_come_back_without_hiding() {

		use windows::Win32::Foundation::HANDLE;
		use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, RemovePropW, SW_SHOWNOACTIVATE, SetPropW, ShowWindow, WS_POPUP};
		use windows::core::w;
		unsafe {
			let H = CreateWindowExW(WS_EX_APPWINDOW, w!("STATIC"), w!("rf pet"), WS_POPUP, -4000, -4000, 100, 100, None, None, None, None).unwrap();
			let Id = H.0 as isize;
			let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
			let Listed = || tasks().iter().any(|T| T.hwnd == Id);
			let Switchable = || {
				use crate::switcher::{rules, source};
				let Facts = source::gather();
				let (Chosen, _) = rules::select(&Facts, &Default::default(), Default::default());
				Chosen.iter().any(|c| Facts[c.index].hwnd == Id)
			};
			assert!(Listed());
			assert!(Switchable());
			let mut Known = Known { windows: vec![Id], ..Default::default() };
			let mut Seen = 0;
			assert!(!Known.changed_since(&mut Seen));
			SetPropW(H, w!("ITaskList_Deleted"), Some(HANDLE(std::ptr::dangling_mut()))).unwrap();
			assert!(!Listed());
			assert!(!Switchable());
			Known.read_marks();
			assert!(Known.changed_since(&mut Seen), "another listing cannot consume DeleteTab");
			assert!(!Known.changed_since(&mut Seen));
			RemovePropW(H, w!("ITaskList_Deleted")).unwrap();
			assert!(Listed());
			assert!(Switchable());
			Known.read_marks();
			assert!(Known.changed_since(&mut Seen), "another listing cannot consume AddTab");
			assert!(!Known.changed_since(&mut Seen));
			let mut Slower = 0;
			assert!(Known.changed_since(&mut Slower));
			assert!(!Known.changed_since(&mut Slower));
			let _ = DestroyWindow(H);
			assert!(!off_taskbar(Id), "an unreadable mark is not a reason to hide a window");
		}

	}

	#[test]
	fn a_window_parented_into_another_is_not_a_task() {

		use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, SW_SHOWNOACTIVATE, SetParent, ShowWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW};
		let Class = crate::wide::wide("STATIC");
		let ParentTitle = crate::wide::wide("rf tasklist parent");
		let ChildTitle = crate::wide::wide("rf tasklist child");
		unsafe {
			let Make = |Title: &[u16]| {
				CreateWindowExW(
					WINDOW_EX_STYLE(0),
					windows::core::PCWSTR(Class.as_ptr()),
					windows::core::PCWSTR(Title.as_ptr()),
					WS_OVERLAPPEDWINDOW,
					-4000,
					-4000,
					200,
					100,
					None,
					None,
					None,
					None,
				)
				.unwrap()
			};
			let Parent = Make(&ParentTitle);
			let Child = Make(&ChildTitle);
			let _ = ShowWindow(Child, SW_SHOWNOACTIVATE);
			assert!(task_of(Child, &[]).is_some(), "a plain visible window is a task");
			let _ = SetParent(Child, Some(Parent));
			assert!(task_of(Child, &[]).is_none(), "the same window embedded into another is none");
			let _ = DestroyWindow(Child);
			let _ = DestroyWindow(Parent);
		}

	}

	#[test]
	fn lists_without_failing() {
		for T in tasks() {
			assert!(T.pid != 0);
		}
	}
}

#[cfg(test)]
mod helper_tests {
	use super::{is_helper, see_through};

	#[test]
	fn a_minimized_untitled_window_stays_a_task() {

		assert!(is_helper("", 0, 0, false, false), "an untitled window of no size: a helper");
		assert!(!is_helper("", 0, 0, true, false), "the same window minimized (an untitled game that lost focus): a task");
		assert!(!is_helper("", 800, 600, false, false) && !is_helper("Notes", 0, 0, false, false));

	}

	#[test]
	fn a_fully_see_through_window_is_no_task() {

		let Layered = super::WS_EX_LAYERED.0;
		let AlphaFlag = super::LWA_ALPHA.0;
		assert!(see_through(Layered, AlphaFlag, 0), "held at alpha zero: nothing of it can be seen");
		assert!(!see_through(Layered, AlphaFlag, 255), "given back at full alpha: a task again");
		assert!(!see_through(Layered, AlphaFlag, 1), "nearly clear is still shown");
		assert!(!see_through(0, AlphaFlag, 0), "not layered: the alpha is not held this way");
		assert!(!see_through(Layered, 0, 0), "no alpha flag: the alpha value means nothing");

	}

	#[test]
	fn a_shown_window_of_a_few_pixels_is_a_helper_even_with_a_title() {

		assert!(is_helper("Raycast", 2, 2, false, false), "Raycast's background window");
		assert!(!is_helper("Raycast", 750, 475, false, false), "its real window");
		assert!(!is_helper("Game", 2, 2, true, false), "a minimized window's size is not its own");
		assert!(!is_helper("League of Legends (TM) Client", 1, 1, false, true), "a real window that shrank stays a task");

	}

	#[test]
	fn a_hidden_main_window_is_real_sized_and_not_a_tray_helper() {

		use super::hidden_main_window_candidate;
		assert!(hidden_main_window_candidate("Chrome_WidgetWin_1", "QQ", 2582, 1622));
		assert!(hidden_main_window_candidate("Qt51514QWindowIcon", "微信", 1342, 971));
		assert!(!hidden_main_window_candidate("Qt51514WxTrayIconMessageWindowClass", "WxTrayIconMessageWindow", 1920, 1171));
		assert!(!hidden_main_window_candidate("Electron_NotifyIconHostWindow", "QQ", 800, 600));
		assert!(!hidden_main_window_candidate("Chrome_WidgetWin_1", "QQ", 48, 56));
		assert!(!hidden_main_window_candidate("Chrome_WidgetWin_1", "", 2582, 1622));
		assert!(!hidden_main_window_candidate("Chrome_WidgetWin_1", "Program Manager", 1920, 1080));

	}

	#[test]
	fn exe_match_rank_prefers_exact_path_and_falls_back_to_filename() {

		use super::exe_match_rank;
		use std::path::Path;
		let a = Path::new(r"\\?\C:\Program Files\Tencent\Weixin\Weixin.exe");
		let B = Path::new(r"c:/program files/tencent/weixin/weixin.exe");
		let c = Path::new(r"C:\Program Files\Tencent\Weixin\4.0.1\Weixin.exe");
		let D = Path::new(r"C:\Program Files\Tencent\QQNT\QQ.exe");
		assert_eq!(exe_match_rank(a, B), 2);
		assert_eq!(exe_match_rank(c, B), 1);
		assert_eq!(exe_match_rank(D, B), 0);

	}
}

#[cfg(test)]
mod known_tests {
	use std::path::PathBuf;

	use super::{Task, relaunch_of, with_known};

	#[test]
	fn a_relaunch_command_is_a_program_and_its_arguments() {

		let R = relaunch_of(r#""C:/Program Files (x86)/Steam/steam.exe" -foreground"#, Some("Steam".into())).unwrap();
		assert_eq!(R.program, PathBuf::from("C:/Program Files (x86)/Steam/steam.exe"));
		assert_eq!((R.args.as_str(), R.name.as_deref()), ("-foreground", Some("Steam")));
		let R = relaunch_of("C:/a/b.EXE", Some("@C:/a/b.exe,-101".into())).unwrap();
		assert_eq!((R.program, R.args.as_str(), R.name), (PathBuf::from("C:/a/b.EXE"), "", None), "a resource reference is no name");
		assert_eq!(relaunch_of("  ", None), None);
		assert_eq!(super::icon_resource(r"C:\Users\u\AppData\Local\Google\Chrome\User Data\Default\Web Applications\x\Gmail.ico"), Some((PathBuf::from(r"C:\Users\u\AppData\Local\Google\Chrome\User Data\Default\Web Applications\x\Gmail.ico"), 0)));
		assert_eq!(super::icon_resource(r"@C:\a\app.dll,-101"), Some((PathBuf::from(r"C:\a\app.dll"), -101)));
		assert_eq!(super::icon_resource(r"C:\a, b\x.ico"), Some((PathBuf::from(r"C:\a, b\x.ico"), 0)), "a comma in a folder name is no index");
		assert_eq!(super::icon_resource("  "), None);
		assert_eq!(relaunch_of("shell:AppsFolder/x", None), None, "no program named");

	}

	fn task(H: isize) -> Task {
		Task { hwnd: H, title: format!("w{H}"), pid: 1, exe: None, app_id: None, minimized: false, relaunch: None }
	}

	#[test]
	fn a_window_the_enumeration_misses_is_kept_while_it_is_still_a_task() {

		let Listed = vec![task(1), task(2)];
		let Out = with_known(Listed, &[2, 3, 4], |H| (H != 4).then(|| task(H)));
		assert_eq!(Out.iter().map(|t| t.hwnd).collect::<Vec<_>>(), vec![1, 2, 3]);

	}
}

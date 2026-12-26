use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::layout::Rect;
use super::model::Launch;
use super::monitors::{self, Display};
use super::winops::WinRef;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
	pub number: u32,
	pub handle: isize,
	pub rect: Rect,
	pub work: Rect,
	pub primary: bool,
}

pub fn display_number(Name: &str) -> Option<u32> {

	let Digits = Name.len() - Name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
	Name[Name.len() - Digits..].parse().ok().filter(|N| *N > 0)

}

pub fn numbered(Displays: &[Display]) -> Vec<Screen> {

	let mut V: Vec<&Display> = Displays.iter().collect();
	V.sort_by_key(|D| display_number(&D.name).map_or((true, 0), |N| (false, N)));
	V.into_iter()
		.enumerate()
		.map(|(I, D)| Screen {
			number: I as u32 + 1,
			handle: D.info.handle,
			rect: D.info.rect,
			work: D.info.work,
			primary: D.primary,
		})
		.collect()

}

pub fn screens() -> Vec<Screen> {
	numbered(&monitors::displays())
}

pub fn targets(Screens: &[Screen], On: Option<isize>) -> Vec<u32> {

	if Screens.len() < 2 {
		return Vec::new();
	}
	Screens.iter().filter(|S| Some(S.handle) != On).map(|S| S.number).collect()

}

fn carried(Pos: i32, Start: i32, FreeFrom: i32, FreeTo: i32) -> i32 {

	if FreeFrom <= 0 {
		return FreeTo.max(0) / 2;
	}
	let Share = (f64::from(Pos - Start) / f64::from(FreeFrom)).clamp(0.0, 1.0);
	(Share * f64::from(FreeTo.max(0))).round() as i32

}

pub fn moved_rect(Win: Rect, From: Rect, To: Rect) -> Rect {

	let (W, H) = (Win.width().min(To.width()), Win.height().min(To.height()));
	let X = To.left + carried(Win.left, From.left, From.width() - Win.width(), To.width() - W);
	let Y = To.top + carried(Win.top, From.top, From.height() - Win.height(), To.height() - H);
	Rect::new(X, Y, X + W, Y + H)

}

pub fn fitted_rect(Win: Rect, Work: Rect) -> Rect {

	let (W, H) = (Win.width().min(Work.width()), Win.height().min(Work.height()));
	let X = Win.left.clamp(Work.left, (Work.right - W).max(Work.left));
	let Y = Win.top.clamp(Work.top, (Work.bottom - H).max(Work.top));
	Rect::new(X, Y, X + W, Y + H)

}

pub fn program_of(launch: &Launch) -> Option<PathBuf> {

	let IsExe = |P: &Path| P.extension().is_some_and(|E| E.eq_ignore_ascii_case("exe"));
	match launch {
		Launch::Exe { path, .. } => IsExe(path).then(|| path.clone()),
		Launch::Link(Link) => crate::shortcut::resolve(Link).ok().map(|S| S.target).filter(|T| IsExe(T)),
		Launch::Packaged(_) => None,
	}

}

pub fn new_window_of(Tasks: &[(isize, u32, Option<PathBuf>)], Known: &HashSet<isize>, Program: &Path) -> Option<WinRef> {

	let Same = |P: &Path| P.as_os_str().to_string_lossy().eq_ignore_ascii_case(&Program.as_os_str().to_string_lossy());
	Tasks.iter().find(|(Hwnd, _, Exe)| !Known.contains(Hwnd) && Exe.as_deref().is_some_and(Same)).map(|(Hwnd, Pid, _)| WinRef { hwnd: *Hwnd, pid: *Pid })

}

fn tasks_now() -> Vec<(isize, u32, Option<PathBuf>)> {
	crate::tasklist::tasks().into_iter().map(|T| (T.hwnd, T.pid, T.exe)).collect()
}

pub fn known_windows() -> HashSet<isize> {
	tasks_now().into_iter().map(|T| T.0).collect()
}

pub fn wait_for_new_window(Program: &Path, Known: &HashSet<isize>, Limit: Duration) -> Option<WinRef> {

	let Start = Instant::now();
	loop {
		if let Some(W) = new_window_of(&tasks_now(), Known, Program) {
			return Some(W);
		}
		if Start.elapsed() >= Limit {
			return None;
		}
		std::thread::sleep(Duration::from_millis(200));
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
	Passing,
	Stay,
	Move(u32),
}

pub fn opened(Hwnd: isize, Wished: isize) -> Opened {

	let _aware = super::system::aware_thread();
	let Some(Info) = super::fullscreen::window_info(windows::Win32::Foundation::HWND(Hwnd as *mut _)) else { return Opened::Passing };
	let (All, On) = (screens(), monitors::monitor_of_window(Hwnd));
	if All.iter().any(|S| Some(S.handle) == On && super::fullscreen::is_fullscreen(Some(&Info), S.rect)) {
		Opened::Stay
	} else if !Info.caption && Info.borderless_popup {
		Opened::Passing
	} else {
		All.iter().find(|S| S.handle == Wished && On != Some(Wished)).map_or(Opened::Stay, |S| Opened::Move(S.number))
	}

}

pub fn windows_before_start() -> HashSet<isize> {

	use windows::Win32::Foundation::{HWND, LPARAM};
	use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};
	unsafe extern "system" fn each(H: HWND, L: LPARAM) -> windows::core::BOOL {

		if unsafe { IsWindowVisible(H) }.as_bool() {
			unsafe { &mut *(L.0 as *mut HashSet<isize>) }.insert(H.0 as isize);
		}
		true.into()

	}
	let mut Out = HashSet::new();
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Out as *mut HashSet<isize> as isize));
	}
	Out

}

pub fn workspace_to_screen(R: Rect, MonitorRect: Rect, MonitorWork: Rect) -> Rect {

	let Dx = MonitorWork.left - MonitorRect.left;
	let Dy = MonitorWork.top - MonitorRect.top;
	Rect::new(R.left + Dx, R.top + Dy, R.right + Dx, R.bottom + Dy)

}

pub fn screen_to_workspace(R: Rect, MonitorRect: Rect, MonitorWork: Rect) -> Rect {

	let Dx = MonitorWork.left - MonitorRect.left;
	let Dy = MonitorWork.top - MonitorRect.top;
	Rect::new(R.left - Dx, R.top - Dy, R.right - Dx, R.bottom - Dy)

}

pub fn moved_minimized_rect(NormalWp: Rect, FromRect: Rect, FromWork: Rect, ToRect: Rect, ToWork: Rect) -> Rect {

	let Screen = if NormalWp.width() > 0 && NormalWp.height() > 0 {
		moved_rect(workspace_to_screen(NormalWp, FromRect, FromWork), FromWork, ToWork)
	} else {
		let W = (ToWork.width() / 2).max(1);
		let H = (ToWork.height() / 2).max(1);
		let X = ToWork.left + (ToWork.width() - W) / 2;
		let Y = ToWork.top + (ToWork.height() - H) / 2;
		Rect::from_xywh(X, Y, W, H)
	};
	screen_to_workspace(Screen, ToRect, ToWork)

}

fn restored(Hwnd: isize) -> Option<(Rect, bool)> {

	use windows::Win32::Foundation::{HWND, RECT};
	use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsIconic, IsZoomed, SW_RESTORE, ShowWindow};
	let H = HWND(Hwnd as *mut _);
	unsafe {
		if IsIconic(H).as_bool() {
			let _ = ShowWindow(H, SW_RESTORE);
		}
		let WasMax = IsZoomed(H).as_bool();
		if WasMax {
			let _ = ShowWindow(H, SW_RESTORE);
		}
		let mut R = RECT::default();
		GetWindowRect(H, &mut R).ok()?;
		Some((Rect::new(R.left, R.top, R.right, R.bottom), WasMax))
	}

}

fn place(Hwnd: isize, R: Rect) -> bool {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
	unsafe { SetWindowPos(HWND(Hwnd as *mut _), None, R.left, R.top, R.width().max(1), R.height().max(1), SWP_NOZORDER | SWP_NOACTIVATE).is_ok() }

}

pub fn move_to_screen(W: WinRef, Number: u32) -> bool {

	use windows::Win32::Foundation::{HWND, RECT};
	use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, IsIconic, SW_MAXIMIZE, SetWindowPlacement, ShowWindow, WINDOWPLACEMENT};
	if !W.is_still() {
		return false;
	}
	let _aware = super::system::aware_thread();
	let All = screens();
	let Some(To) = All.iter().find(|S| S.number == Number) else { return false };
	let From = monitors::monitor_of_window(W.hwnd).and_then(|M| All.iter().find(|S| S.handle == M)).copied().unwrap_or(*To);
	let H = HWND(W.hwnd as *mut _);
	if unsafe { IsIconic(H).as_bool() } {
		let mut Wp = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
		if unsafe { GetWindowPlacement(H, &mut Wp) }.is_ok() {
			let Normal = Rect::new(Wp.rcNormalPosition.left, Wp.rcNormalPosition.top, Wp.rcNormalPosition.right, Wp.rcNormalPosition.bottom);
			let Moved = moved_minimized_rect(Normal, From.rect, From.work, To.rect, To.work);
			Wp.rcNormalPosition = RECT { left: Moved.left, top: Moved.top, right: Moved.right, bottom: Moved.bottom };
			return unsafe { SetWindowPlacement(H, &Wp) }.is_ok();
		}
	}
	let Some((Win, WasMax)) = restored(W.hwnd) else { return false };
	let IsOk = place(W.hwnd, moved_rect(Win, From.work, To.work));
	if WasMax {
		unsafe {
			let _ = ShowWindow(H, SW_MAXIMIZE);
		}
	}
	IsOk

}

pub fn fit_to_screen(W: WinRef) -> bool {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsZoomed, SW_RESTORE, ShowWindow};
	if !W.is_still() {
		return false;
	}
	let _aware = super::system::aware_thread();
	let H = HWND(W.hwnd as *mut _);
	unsafe {
		if IsIconic(H).as_bool() {
			let _ = ShowWindow(H, SW_RESTORE);
		}
		if IsZoomed(H).as_bool() {
			return true;
		}
	}
	let All = screens();
	let Some(Work) = monitors::monitor_of_window(W.hwnd).and_then(|M| All.iter().find(|S| S.handle == M)).map(|S| S.work) else { return false };
	let Some((Win, _)) = restored(W.hwnd) else { return false };
	let To = fitted_rect(Win, Work);
	To == Win || place(W.hwnd, To)

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_new_window_of_a_started_program_is_told_from_the_old_ones() {

		let Exe = |S: &str| Some(PathBuf::from(S));
		let Tasks = vec![(10, 1, Exe(r"C:\Apps\Notes.exe")), (11, 2, Exe(r"C:\Apps\Other.exe")), (12, 3, Exe(r"c:\apps\notes.EXE")), (13, 4, None)];
		let Known: HashSet<isize> = [10, 11].into_iter().collect();
		assert_eq!(new_window_of(&Tasks, &Known, Path::new(r"C:\Apps\Notes.exe")), Some(WinRef { hwnd: 12, pid: 3 }), "the one that was not there, whatever the case");
		assert_eq!(new_window_of(&Tasks, &Known, Path::new(r"C:\Apps\Other.exe")), None, "its window was there before");
		assert_eq!(new_window_of(&Tasks, &HashSet::new(), Path::new(r"C:\Apps\None.exe")), None);
		assert_eq!(program_of(&Launch::Exe { path: PathBuf::from(r"C:\Apps\Notes.exe"), args: String::new() }), Some(PathBuf::from(r"C:\Apps\Notes.exe")));
		assert_eq!(program_of(&Launch::Exe { path: PathBuf::from(r"C:\Docs\a.pdf"), args: String::new() }), None);
		assert_eq!(program_of(&Launch::Packaged("x!App".into())), None);

	}

	#[test]
	fn a_displays_device_number_is_read_from_its_name() {

		assert_eq!(display_number(r"\\.\DISPLAY1"), Some(1));
		assert_eq!(display_number(r"\\.\DISPLAY12"), Some(12));
		assert_eq!(display_number("DISPLAY"), None);
		assert_eq!(display_number(""), None);
		assert_eq!(display_number(r"\\.\DISPLAY0"), None, "Windows counts from 1");

	}

	#[test]
	fn a_window_can_be_sent_to_every_monitor_but_its_own() {

		let S = |Number, Handle| Screen { number: Number, handle: Handle, rect: Rect::new(0, 0, 100, 100), work: Rect::new(0, 0, 100, 100), primary: Number == 1 };
		assert!(targets(&[S(1, 10)], Some(10)).is_empty(), "one monitor: nowhere to send it");
		assert_eq!(targets(&[S(1, 10), S(2, 20), S(3, 30)], Some(20)), vec![1, 3]);
		assert_eq!(targets(&[S(1, 10), S(2, 20)], None), vec![1, 2], "a window on no known monitor can go to either");

	}

	#[test]
	fn a_moved_window_keeps_its_size_and_its_place_in_the_room() {

		let (a, b) = (Rect::new(0, 0, 2560, 1400), Rect::new(2560, -600, 4000, 1900));
		let Mid = moved_rect(Rect::new(780, 300, 1780, 1100), a, b);
		assert_eq!((Mid.width(), Mid.height()), (1000, 800));
		assert_eq!((Mid.left - b.left, b.right - Mid.right), (220, 220));
		assert_eq!((Mid.top - b.top, b.bottom - Mid.bottom), (850, 850));
		let Corner = moved_rect(Rect::new(1560, 600, 2560, 1400), a, b);
		assert_eq!((Corner.right, Corner.bottom), (b.right, b.bottom));
		let Wide = moved_rect(Rect::new(100, 100, 2400, 900), a, b);
		assert_eq!((Wide.left, Wide.right), (b.left, b.right));
		let Over = moved_rect(Rect::new(-300, -50, 700, 750), a, b);
		assert!(Over.left >= b.left && Over.top >= b.top && Over.right <= b.right && Over.bottom <= b.bottom);

	}

	#[test]
	fn fitting_brings_a_window_inside_and_leaves_one_that_is_inside_alone() {

		let Work = Rect::new(0, 0, 1920, 1040);
		let Inside = Rect::new(100, 100, 900, 700);
		assert_eq!(fitted_rect(Inside, Work), Inside);
		assert_eq!(fitted_rect(Rect::new(1500, 800, 2300, 1400), Work), Rect::new(1120, 440, 1920, 1040), "over the lower right edge");
		assert_eq!(fitted_rect(Rect::new(-5000, -3000, -4200, -2400), Work), Rect::new(0, 0, 800, 600), "beyond every edge");
		assert_eq!(fitted_rect(Rect::new(-200, -200, 3000, 2000), Work), Work, "larger than the work area");
		let Second = Rect::new(2560, -618, 4000, 1894);
		let F = fitted_rect(Rect::new(0, 0, 1000, 800), Second);
		assert_eq!((F.left, F.top, F.width(), F.height()), (2560, 0, 1000, 800));

	}

	#[test]
	fn displays_are_numbered_by_their_place_in_the_order_of_their_names() {

		use super::super::system::MonitorInfo;
		let D = |Name: &str, Handle, Primary| Display { name: Name.into(), info: MonitorInfo { handle: Handle, rect: Rect::new(0, 0, 10, 10), work: Rect::new(0, 0, 10, 9), dpi: 96 }, primary: Primary };
		let Got = |List: &[Display]| numbered(List).iter().map(|S| (S.number, S.handle, S.primary)).collect::<Vec<_>>();
		assert_eq!(Got(&[D(r"\\.\DISPLAY2", 20, false), D(r"\\.\DISPLAY1", 10, true)]), vec![(1, 10, true), (2, 20, false)]);
		assert_eq!(Got(&[D(r"\\.\DISPLAY1", 10, true), D(r"\\.\DISPLAY5", 50, false)]), vec![(1, 10, true), (2, 50, false)]);
		assert_eq!(Got(&[D(r"\\.\DISPLAY5", 50, false), D(r"\\.\DISPLAY1", 10, true)]), vec![(1, 10, true), (2, 50, false)]);
		assert_eq!(Got(&[D("B", 30, false), D("A", 40, false), D(r"\\.\DISPLAY5", 50, true)]), vec![(1, 50, true), (2, 30, false), (3, 40, false)]);

	}

	#[test]
	fn minimized_window_placement_respects_taskbar_offsets_and_stays_inside_target() {

		let FromRect = Rect::new(0, 0, 1920, 1080);
		let FromWork = Rect::new(0, 48, 1920, 1080);
		let ToRect = Rect::new(-1440, 0, 0, 900);
		let ToWork = Rect::new(-1380, 0, 0, 900);
		let Wp = Rect::new(100, 100, 900, 700);
		let Screen = workspace_to_screen(Wp, FromRect, FromWork);
		assert_eq!(Screen, Rect::new(100, 148, 900, 748));
		assert_eq!(screen_to_workspace(Screen, FromRect, FromWork), Wp);

		let MovedWp = moved_minimized_rect(Wp, FromRect, FromWork, ToRect, ToWork);
		let MovedScreen = workspace_to_screen(MovedWp, ToRect, ToWork);
		assert!(ToWork.covers(&MovedScreen), "{MovedScreen:?} outside {ToWork:?}");
		assert_eq!((MovedScreen.width(), MovedScreen.height()), (800, 600));

		let Empty = moved_minimized_rect(Rect::new(0, 0, 0, 0), FromRect, FromWork, ToRect, ToWork);
		let EmptyScreen = workspace_to_screen(Empty, ToRect, ToWork);
		assert!(ToWork.covers(&EmptyScreen), "{EmptyScreen:?} outside {ToWork:?}");
		assert!(EmptyScreen.width() > 0 && EmptyScreen.height() > 0);

	}
}

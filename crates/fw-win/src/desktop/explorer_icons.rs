use std::path::Path;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND};
use windows::Win32::System::Threading::{GetCurrentProcessId, GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{
	FindWindowExW, GetClassNameW, GetParent, GetShellWindow, GetWindowThreadProcessId, IsWindow, IsWindowVisible, SW_HIDE, SW_SHOWNA,
	ShowWindowAsync,
};
use windows::core::{PCWSTR, w};

pub const RECORD_FILE: &str = "explorer-icons-hidden.txt";

const HEADER: &str = "foldwick explorer-icons 1";

static HIDDEN: AtomicIsize = AtomicIsize::new(0);
static HIDDEN_PID: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
	pub hider_pid: u32,
	pub hider_created: u64,
	pub view: isize,
	pub explorer_pid: u32,
}

impl Record {
	pub fn to_text(&self) -> String {
		format!("{HEADER}\n{} {} {} {}\n", self.hider_pid, self.hider_created, self.view, self.explorer_pid)
	}

	pub fn parse(Text: &str) -> Option<Record> {

		let mut Lines = Text.lines();
		if Lines.next()?.trim() != HEADER {
			return None;
		}
		let mut F = Lines.next()?.split_whitespace();
		let Rec = Record { hider_pid: F.next()?.parse().ok()?, hider_created: F.next()?.parse().ok()?, view: F.next()?.parse().ok()?, explorer_pid: F.next()?.parse().ok()? };
		(F.next().is_none() && Rec.view != 0 && Rec.explorer_pid != 0).then_some(Rec)

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recovery {
	Leave,
	Clear { show: bool },
}

pub fn recovery(HiderRunning: bool, WindowIsIt: bool, Visible: bool, IconsOffInWindows: bool) -> Recovery {

	if HiderRunning {
		return Recovery::Leave;
	}
	Recovery::Clear { show: WindowIsIt && !Visible && !IconsOffInWindows }

}

fn hwnd(H: isize) -> HWND {
	HWND(H as *mut _)
}

fn owner_pid(H: HWND) -> u32 {

	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
	Pid

}

fn class_is(H: HWND, Want: &str) -> bool {

	let mut Buf = [0u16; 64];
	let N = unsafe { GetClassNameW(H, &mut Buf) };
	N > 0 && String::from_utf16_lossy(&Buf[..N as usize]) == Want

}

fn is_explorer_view(View: isize, ExplorerPid: u32) -> bool {

	let H = hwnd(View);
	unsafe {
		if !IsWindow(Some(H)).as_bool() || owner_pid(H) != ExplorerPid || !class_is(H, "SysListView32") {
			return false;
		}
		GetParent(H).is_ok_and(|P| !P.0.is_null() && class_is(P, "SHELLDLL_DefView"))
	}

}

fn explorer_view() -> Option<(isize, u32)> {

	let Shell = unsafe { GetShellWindow() };
	if Shell.0.is_null() {
		return None;
	}
	let Pid = owner_pid(Shell);
	if Pid == 0 || Pid == unsafe { GetCurrentProcessId() } {
		return None;
	}
	let Anchor = hwnd(super::wallhost::explorer_desktop_anchor(Shell.0 as isize));
	let Defview = unsafe { FindWindowExW(Some(Anchor), None, w!("SHELLDLL_DefView"), PCWSTR::null()) }.ok().filter(|H| !H.0.is_null())?;
	let View = unsafe { FindWindowExW(Some(Defview), None, w!("SysListView32"), PCWSTR::null()) }.ok().filter(|H| !H.0.is_null())?;
	(owner_pid(View) == Pid).then_some((View.0 as isize, Pid))

}

fn still_running(Pid: u32, Created: u64) -> bool {

	unsafe {
		let Ok(Handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) else { return false };
		let (mut Made, mut Ended, mut Kernel, mut User) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
		let Same = GetProcessTimes(Handle, &mut Made, &mut Ended, &mut Kernel, &mut User).is_ok() && (u64::from(Made.dwHighDateTime) << 32 | u64::from(Made.dwLowDateTime)) == Created;
		let mut Code = 0u32;
		let Alive = GetExitCodeProcess(Handle, &mut Code).is_ok() && Code == 259u32;
		let _ = CloseHandle(Handle);
		Created != 0 && Same && Alive
	}

}

fn icons_off_in_windows() -> bool {
	windows_registry::CURRENT_USER.open(fw_core::desktop::virtuals::KEY_ADVANCED).and_then(|K| K.get_u32("HideIcons")).is_ok_and(|V| V == 1)
}

pub fn hide(Record: Option<&Path>) {

	let Some((View, ExplorerPid)) = explorer_view() else { return };
	let H = hwnd(View);
	if !unsafe { IsWindowVisible(H) }.as_bool() {
		return;
	}
	if HIDDEN.load(Ordering::Acquire) == View {
		let _ = unsafe { ShowWindowAsync(H, SW_HIDE) };
		return;
	}
	if let Some(path) = Record {
		let Me = unsafe { GetCurrentProcessId() };
		let Rec = Record { hider_pid: Me, hider_created: crate::appvolume::created_at(Me), view: View, explorer_pid: ExplorerPid };
		if let Err(E) = std::fs::write(path, Rec.to_text()) {
			log::warn!("desktop: the record of Explorer's hidden icons could not be written to {}: {E}", path.display());
		}
	}
	HIDDEN_PID.store(ExplorerPid, Ordering::Release);
	HIDDEN.store(View, Ordering::Release);
	let _ = unsafe { ShowWindowAsync(H, SW_HIDE) };
	log::info!("desktop: Explorer's desktop icons hidden under the see-through desktop (issue 2782)");

}

pub fn show_back(Record: Option<&Path>) {

	if !show_back_now() {
		return;
	}
	if let Some(path) = Record
		&& let Err(E) = std::fs::remove_file(path)
		&& E.kind() != std::io::ErrorKind::NotFound
	{
		log::warn!("desktop: the record of Explorer's hidden icons could not be removed ({}): {E}", path.display());
	}
	log::info!("desktop: Explorer's desktop icons given back");

}

pub fn show_back_now() -> bool {

	let View = HIDDEN.swap(0, Ordering::AcqRel);
	let ExplorerPid = HIDDEN_PID.swap(0, Ordering::AcqRel);
	if View == 0 {
		return false;
	}
	if is_explorer_view(View, ExplorerPid) && !icons_off_in_windows() {
		let _ = unsafe { ShowWindowAsync(hwnd(View), SW_SHOWNA) };
	}
	true

}

pub fn recover(Record: &Path) {

	let Text = match std::fs::read_to_string(Record) {
		Ok(T) => T,
		Err(E) if E.kind() == std::io::ErrorKind::NotFound => return,
		Err(E) => {
			log::warn!("desktop: the record of Explorer's hidden icons could not be read ({}): {E}", Record.display());
			return;
		}
	};
	let Action = match Record::parse(&Text) {
		None => Recovery::Clear { show: false },
		Some(Rec) => {
			let Running = still_running(Rec.hider_pid, Rec.hider_created);
			let WindowIsIt = is_explorer_view(Rec.view, Rec.explorer_pid);
			let Visible = WindowIsIt && unsafe { IsWindowVisible(hwnd(Rec.view)) }.as_bool();
			let Action = recovery(Running, WindowIsIt, Visible, icons_off_in_windows());
			if Action == (Recovery::Clear { show: true }) {
				let _ = unsafe { ShowWindowAsync(hwnd(Rec.view), SW_SHOWNA) };
				log::info!("desktop: Explorer's desktop icons, left hidden by a process that is gone, shown again");
			}
			Action
		}
	};
	if matches!(Action, Recovery::Clear { .. }) {
		let _ = std::fs::remove_file(Record);
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_record_reads_back_as_written_and_anything_else_is_refused() {

		let Rec = Record { hider_pid: 4242, hider_created: 133_900_000_000_000_000, view: 0x0002_01a4, explorer_pid: 7 };
		assert_eq!(Record::parse(&Rec.to_text()), Some(Rec));
		for Bad in ["", "foldwick explorer-icons 1\n", "foldwick explorer-icons 2\n1 2 3 4\n", "x\n1 2 3 4\n", "foldwick explorer-icons 1\n1 2 3\n", "foldwick explorer-icons 1\n1 2 3 4 5\n", "foldwick explorer-icons 1\n1 2 0 4\n", "foldwick explorer-icons 1\n1 2 3 0\n", "foldwick explorer-icons 1\n-1 2 3 4\n"] {
			assert_eq!(Record::parse(Bad), None, "{Bad:?}");
		}

	}

	#[test]
	fn only_a_gone_hiders_window_is_shown_again_and_only_when_it_is_still_explorers_and_hidden() {

		assert_eq!(recovery(true, true, false, false), Recovery::Leave);
		assert_eq!(recovery(false, true, false, false), Recovery::Clear { show: true });
		assert_eq!(recovery(false, false, false, false), Recovery::Clear { show: false });
		assert_eq!(recovery(false, true, true, false), Recovery::Clear { show: false });
		assert_eq!(recovery(false, true, false, true), Recovery::Clear { show: false });

	}
}

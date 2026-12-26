use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::UI::WindowsAndMessaging::{
	FindWindowExW, GetClassNameW, GetShellWindow, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW, SC_CLOSE, WM_SYSCOMMAND,
};

fn h(Hwnd: isize) -> HWND {
	HWND(Hwnd as *mut _)
}

pub fn window_title(Hwnd: isize) -> String {

	if Hwnd == 0 {
		return String::new();
	}
	let mut Buf = [0u16; 512];
	let N = unsafe { GetWindowTextW(h(Hwnd), &mut Buf) };
	if N <= 0 { String::new() } else { String::from_utf16_lossy(&Buf[..N as usize]) }

}

pub fn is_minimized(Hwnd: isize) -> bool {
	Hwnd != 0 && unsafe { IsIconic(h(Hwnd)).as_bool() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WinRef {
	pub hwnd: isize,
	pub pid: u32,
}

pub trait WinApi {
	fn owner(&self, Hwnd: isize) -> Option<u32>;
	fn visible(&self, Hwnd: isize) -> bool;
	fn post_close(&self, Hwnd: isize) -> bool;
}

pub struct Win32;

impl WinApi for Win32 {
	fn owner(&self, Hwnd: isize) -> Option<u32> {

		if Hwnd == 0 || !unsafe { IsWindow(Some(h(Hwnd))).as_bool() } {
			return None;
		}
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(h(Hwnd), Some(&mut Pid)) };
		(Pid != 0).then_some(Pid)

	}

	fn visible(&self, Hwnd: isize) -> bool {
		Hwnd != 0 && unsafe { IsWindowVisible(h(Hwnd)).as_bool() }
	}

	fn post_close(&self, Hwnd: isize) -> bool {
		unsafe { PostMessageW(Some(h(Hwnd)), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0)).is_ok() }
	}
}

impl WinRef {
	pub fn of_with(Api: &dyn WinApi, Hwnd: isize) -> Option<WinRef> {
		Api.owner(Hwnd).map(|Pid| WinRef { hwnd: Hwnd, pid: Pid })
	}

	pub fn of(Hwnd: isize) -> Option<WinRef> {
		Self::of_with(&Win32, Hwnd)
	}

	pub fn is_still_with(&self, Api: &dyn WinApi) -> bool {
		Api.owner(self.hwnd) == Some(self.pid) && Api.visible(self.hwnd)
	}

	pub fn is_still(&self) -> bool {
		self.is_still_with(&Win32)
	}
}

pub fn refs(Hwnds: &[isize]) -> Vec<WinRef> {
	Hwnds.iter().filter_map(|&W| WinRef::of(W)).collect()
}

pub fn close_window_with(Api: &dyn WinApi, W: WinRef) -> bool {
	W.is_still_with(Api) && Api.post_close(W.hwnd)
}

pub fn close_window(W: WinRef) -> bool {
	close_window_with(&Win32, W)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskOwner {
	pub pid: u32,
	pub frame: bool,
	pub inner: Option<u32>,
}

impl TaskOwner {
	pub fn app_pid(&self) -> Option<u32> {
		if self.frame { self.inner.filter(|&P| P != self.pid) } else { Some(self.pid) }
	}
}

pub fn end_targets(Owners: &[TaskOwner], Own: u32, Shell: Option<u32>) -> Vec<u32> {

	let mut Out: Vec<u32> = Vec::new();
	for O in Owners {
		if let Some(Pid) = O.app_pid().filter(|&P| P > 4 && P != Own && Some(P) != Shell && !Out.contains(&P)) {
			Out.push(Pid);
		}
	}
	Out

}

fn class_of(Hwnd: isize) -> String {

	let mut Buf = [0u16; 128];
	let N = unsafe { GetClassNameW(h(Hwnd), &mut Buf) };
	if N <= 0 { String::new() } else { String::from_utf16_lossy(&Buf[..N as usize]) }

}

pub fn task_owner(W: WinRef) -> Option<TaskOwner> {

	if !W.is_still() {
		return None;
	}
	let Frame = class_of(W.hwnd) == "ApplicationFrameWindow";
	let Inner = Frame
		.then(|| {
			let Class = crate::wide::wide("Windows.UI.Core.CoreWindow");
			let Child = unsafe { FindWindowExW(Some(h(W.hwnd)), None, windows::core::PCWSTR(Class.as_ptr()), None) }.ok()?;
			let mut Pid = 0u32;
			unsafe { GetWindowThreadProcessId(Child, Some(&mut Pid)) };
			(Pid != 0).then_some(Pid)
		})
		.flatten();
	Some(TaskOwner { pid: W.pid, frame: Frame, inner: Inner })

}

pub fn shell_pid() -> Option<u32> {

	let Shell = unsafe { GetShellWindow() };
	if Shell.0.is_null() {
		return None;
	}
	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(Shell, Some(&mut Pid)) };
	(Pid != 0).then_some(Pid)

}

pub fn end_task_processes(Windows: &[WinRef]) -> Vec<u32> {

	let Owners: Vec<TaskOwner> = Windows.iter().filter_map(|W| task_owner(*W)).collect();
	end_targets(&Owners, unsafe { GetCurrentProcessId() }, shell_pid())

}

pub fn end_task(Windows: &[WinRef]) -> (usize, usize) {

	let (mut Ended, mut Refused) = (0, 0);
	for Pid in end_task_processes(Windows) {
		let IsOk = unsafe {
			match OpenProcess(PROCESS_TERMINATE, false, Pid) {
				Ok(Handle) => {
					let IsOk = TerminateProcess(Handle, 1).is_ok();
					let _ = CloseHandle(Handle);
					IsOk
				}
				Err(_) => false,
			}
		};
		if IsOk { Ended += 1 } else { Refused += 1 }
	}
	(Ended, Refused)

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::cell::RefCell;

	struct Fake {
		windows: Vec<(isize, u32, bool)>,
		posted: RefCell<Vec<isize>>,
	}

	impl WinApi for Fake {
		fn owner(&self, Hwnd: isize) -> Option<u32> {
			self.windows.iter().find(|W| W.0 == Hwnd).map(|W| W.1)
		}
		fn visible(&self, Hwnd: isize) -> bool {
			self.windows.iter().any(|W| W.0 == Hwnd && W.2)
		}
		fn post_close(&self, Hwnd: isize) -> bool {

			self.posted.borrow_mut().push(Hwnd);
			true

		}
	}

	fn fake(Windows: Vec<(isize, u32, bool)>) -> Fake {
		Fake { windows: Windows, posted: RefCell::new(Vec::new()) }
	}

	#[test]
	fn end_task_ends_the_apps_own_processes_and_never_the_shell_the_host_or_itself() {

		let Own = 500;
		let Shell = Some(600);
		let Plain = |Pid| TaskOwner { pid: Pid, frame: false, inner: None };
		assert_eq!(end_targets(&[Plain(10), Plain(10), Plain(11)], Own, Shell), [10, 11]);
		assert_eq!(end_targets(&[Plain(600), Plain(500), Plain(0), Plain(4), Plain(12)], Own, Shell), [12]);
		assert_eq!(end_targets(&[Plain(600)], Own, None), [600], "with no shell window there is nothing to protect");
		let Frame = |Inner| TaskOwner { pid: 77, frame: true, inner: Inner };
		assert_eq!(end_targets(&[Frame(Some(90))], Own, Shell), [90]);
		assert!(end_targets(&[Frame(None)], Own, Shell).is_empty(), "a suspended app has no window inside: nothing is ended");
		assert!(end_targets(&[Frame(Some(77))], Own, Shell).is_empty(), "the host named as its own inside is still the host");
		assert_eq!(end_targets(&[Frame(Some(90)), Frame(Some(91)), Plain(77)], Own, Shell), [90, 91, 77], "the host itself only when a plain window of it is asked for");
		assert!(end_targets(&[], Own, Shell).is_empty());

	}

	#[test]
	fn nothing_is_ended_for_a_handle_that_is_no_window() {

		assert_eq!(task_owner(WinRef { hwnd: 0x7FFF_FFF1, pid: 1 }), None);
		assert!(end_task_processes(&[WinRef { hwnd: 0x7FFF_FFF1, pid: 1 }, WinRef { hwnd: 0, pid: 2 }]).is_empty());
		assert_eq!(end_task(&[WinRef { hwnd: 0x7FFF_FFF1, pid: 1 }]), (0, 0));

	}

	#[test]
	fn a_window_that_is_not_there_has_no_title_is_not_minimised_and_is_not_seen() {

		assert_eq!(window_title(0), "");
		assert!(!is_minimized(0));
		assert_eq!(WinRef::of(0), None);
		assert_eq!(WinRef::of(0x7FFF_FFF1), None);
		assert!(!close_window(WinRef { hwnd: 0x7FFF_FFF1, pid: 1 }));
		assert!(!close_window(WinRef { hwnd: 0, pid: 1 }));
		assert_eq!(window_title(0x7FFF_FFF1), "");

	}

	#[test]
	fn a_window_that_is_still_the_one_seen_is_asked_to_close() {

		let Api = fake(vec![(10, 500, true)]);
		let W = WinRef::of_with(&Api, 10).unwrap();
		assert_eq!(W, WinRef { hwnd: 10, pid: 500 });
		assert!(close_window_with(&Api, W));
		assert_eq!(*Api.posted.borrow(), vec![10]);

	}

	#[test]
	fn a_handle_that_another_program_has_taken_over_is_never_sent_a_close() {

		let Seen = WinRef { hwnd: 10, pid: 500 };
		let Api = fake(vec![(10, 900, true)]);
		assert!(!Seen.is_still_with(&Api));
		assert!(!close_window_with(&Api, Seen));
		assert!(Api.posted.borrow().is_empty(), "nothing is posted to a window that is not the one that was seen");

	}

	#[test]
	fn a_window_that_is_gone_or_hidden_is_not_sent_a_close_either() {

		let Seen = WinRef { hwnd: 10, pid: 500 };
		let Gone = fake(vec![]);
		assert!(!close_window_with(&Gone, Seen));
		let Hidden = fake(vec![(10, 500, false)]);
		assert!(!close_window_with(&Hidden, Seen));
		assert!(Gone.posted.borrow().is_empty() && Hidden.posted.borrow().is_empty());

	}

	#[test]
	fn the_request_is_the_command_of_the_close_button_not_a_bare_close_message() {

		assert_eq!(SC_CLOSE, 0xF060);
		assert_eq!(WM_SYSCOMMAND, 0x0112);

	}
}

use fw_core::desktop::cover::Hwnd;
use fw_core::desktop::cover::showdesktop::{Action, Now, State, Win};

pub trait WindowOps {
	fn z_order(&self) -> Vec<Win>;
	fn now(&self, Windows: &[Hwnd]) -> Vec<Now>;
	fn wait_for(&self, Windows: &[Hwnd], Minimized: bool);
	fn minimize(&self, Hwnd: Hwnd);
	fn restore(&self, Hwnd: Hwnd);
	fn order(&self, TopToBottom: &[Hwnd]);
	fn raise_desktop(&self, Raised: bool);
}

pub struct Driver<O: WindowOps> {
	pub ops: O,
	state: State,
}

impl<O: WindowOps> Driver<O> {
	pub fn new(Ops: O) -> Driver<O> {
		Driver { ops: Ops, state: State::default() }
	}

	pub fn showing(&self) -> bool {
		self.state.showing()
	}

	fn run(&self, action: Action) {
		match action {
			Action::Minimize { windows: Windows, raise_desktop: RaiseDesktop } => {
				for &H in &Windows {
					self.ops.minimize(H);
				}
				self.ops.wait_for(&Windows, true);
				if RaiseDesktop {
					self.ops.raise_desktop(true);
				}
			}
			Action::Restore { windows: Windows, lower_desktop: LowerDesktop } => {
				if LowerDesktop {
					self.ops.raise_desktop(false);
				}
				for &H in &Windows {
					self.ops.restore(H);
				}
				self.ops.wait_for(&Windows, false);
				let TopToBottom: Vec<Hwnd> = Windows.iter().rev().copied().collect();
				if !TopToBottom.is_empty() {
					self.ops.order(&TopToBottom);
				}
			}
			Action::Nothing => {}
		}
	}

	pub fn toggle_show_desktop(&mut self) {

		let Z = self.ops.z_order();
		let now = self.ops.now(self.state.remembered());
		let action = self.state.toggle_show_desktop(&Z, &now);
		self.run(action);

	}

	pub fn minimize_all(&mut self) {

		let Z = self.ops.z_order();
		let action = self.state.minimize_all(&Z);
		self.run(action);

	}

	pub fn undo_minimize_all(&mut self) {

		let now = self.ops.now(self.state.remembered());
		let action = self.state.undo(&now);
		self.run(action);

	}
}

pub fn explorer_running() -> bool {

	use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
	use windows::core::w;
	unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.is_ok_and(|H| !H.0.is_null())

}

pub fn explorer_toggle_desktop() -> windows::core::Result<()> {

	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
	use windows::Win32::UI::Shell::{IShellDispatch4, Shell};
	unsafe {
		let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
		let shell: IShellDispatch4 = CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER)?;
		shell.ToggleDesktop()
	}

}

pub struct SystemOps;

impl WindowOps for SystemOps {
	fn z_order(&self) -> Vec<Win> {

		use windows::Win32::Foundation::HWND;
		use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
		use windows::Win32::System::Threading::GetCurrentProcessId;
		use windows::Win32::UI::WindowsAndMessaging::{
			GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_MINIMIZEBOX,
		};
		let OwnPid = unsafe { GetCurrentProcessId() };
		super::cover::visible_order()
			.into_iter()
			.map(|H| {
				let W = HWND(H as *mut _);
				let (Ex, Style) = unsafe { (GetWindowLongPtrW(W, GWL_EXSTYLE) as u32, GetWindowLongPtrW(W, GWL_STYLE) as u32) };
				let mut Cloaked = 0u32;
				let _ = unsafe { DwmGetWindowAttribute(W, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut _, size_of::<u32>() as u32) };
				let mut Pid = 0u32;
				unsafe { GetWindowThreadProcessId(W, Some(&mut Pid)) };
				let mut Class = [0u16; 128];
				let N = unsafe { GetClassNameW(W, &mut Class) };
				let Class = String::from_utf16_lossy(&Class[..N.max(0) as usize]);
				let Owned = unsafe { GetWindow(W, GW_OWNER) }.is_ok_and(|O| !O.0.is_null());
				let App = Ex & WS_EX_APPWINDOW.0 != 0;
				Win {
					hwnd: H,
					visible: unsafe { IsWindowVisible(W) }.as_bool(),
					cloaked: Cloaked != 0,
					tool_window: !App && (Ex & WS_EX_TOOLWINDOW.0 != 0 || Owned),
					minimizable: Style & WS_MINIMIZEBOX.0 != 0,
					minimized: unsafe { IsIconic(W) }.as_bool(),
					ours: Pid == OwnPid || super::cover::is_cover(H),
					shell: crate::dock::fullscreen::is_shell_class(&Class),
					speck: crate::window::rect(H).is_some_and(|(R, _)| crate::switcher::rules::is_speck(R[2] - R[0], R[3] - R[1])),
				}
			})
			.collect()

	}

	fn now(&self, Windows: &[Hwnd]) -> Vec<Now> {

		use windows::Win32::Foundation::HWND;
		use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow};
		Windows
			.iter()
			.map(|&H| {
				let W = HWND(H as *mut _);
				let Exists = unsafe { IsWindow(Some(W)) }.as_bool();
				Now { hwnd: H, exists: Exists, minimized: Exists && unsafe { IsIconic(W) }.as_bool() }
			})
			.collect()

	}

	fn wait_for(&self, Windows: &[Hwnd], Minimized: bool) {

		use windows::Win32::Foundation::HWND;
		use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindow};
		let Deadline = std::time::Instant::now() + std::time::Duration::from_millis(750);
		loop {
			let Settled = Windows.iter().all(|&H| {
				let W = HWND(H as *mut _);
				!unsafe { IsWindow(Some(W)) }.as_bool() || unsafe { IsIconic(W) }.as_bool() == Minimized
			});
			if Settled || std::time::Instant::now() >= Deadline {
				if !Settled {
					log::warn!("show desktop: some windows did not settle after the state change");
				}
				return;
			}
			std::thread::sleep(std::time::Duration::from_millis(10));
		}

	}

	fn minimize(&self, Hwnd: Hwnd) {

		use windows::Win32::Foundation::HWND;
		use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWMINNOACTIVE, ShowWindowAsync};
		let _ = unsafe { ShowWindowAsync(HWND(Hwnd as *mut _), SW_SHOWMINNOACTIVE) };

	}

	fn restore(&self, Hwnd: Hwnd) {

		use windows::Win32::Foundation::HWND;
		use windows::Win32::UI::WindowsAndMessaging::{SW_SHOWNOACTIVATE, ShowWindowAsync};
		let _ = unsafe { ShowWindowAsync(HWND(Hwnd as *mut _), SW_SHOWNOACTIVATE) };

	}

	fn order(&self, TopToBottom: &[Hwnd]) {
		order_now(TopToBottom);
	}

	fn raise_desktop(&self, Raised: bool) {

		super::cover::set_raised(Raised);
		super::cover::reinsert_all();

	}
}

pub fn order_now(TopToBottom: &[Hwnd]) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{
		HWND_TOP, IsWindow, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos,
	};
	let Hwnds: Vec<HWND> = TopToBottom.iter().map(|&H| HWND(H as *mut _)).filter(|&H| unsafe { IsWindow(Some(H)) }.as_bool()).collect();
	let Some(&Top) = Hwnds.first() else { return };
	let Flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
	unsafe {
		let _ = SetWindowPos(Top, Some(HWND_TOP), 0, 0, 0, 0, Flags);
		for Pair in Hwnds.windows(2) {
			let _ = SetWindowPos(Pair[1], Some(Pair[0]), 0, 0, 0, 0, Flags);
		}
		let _ = SetForegroundWindow(Top);
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::cell::RefCell;

	struct Fake {
		z: RefCell<Vec<Win>>,
		log: RefCell<Vec<String>>,
		settles: RefCell<Vec<(Vec<Hwnd>, bool)>>,
	}

	impl Fake {
		fn new(Handles: &[Hwnd]) -> Fake {

			let Z = Handles.iter().map(|&H| Win { hwnd: H, visible: true, cloaked: false, tool_window: false, minimizable: true, minimized: false, ours: false, shell: false, speck: false }).collect();
			Fake { z: RefCell::new(Z), log: RefCell::new(Vec::new()), settles: RefCell::new(Vec::new()) }

		}
		fn set(&self, H: Hwnd, F: impl FnOnce(&mut Win)) {
			if let Some(W) = self.z.borrow_mut().iter_mut().find(|W| W.hwnd == H) {
				F(W);
			}
		}
		fn log(&self) -> Vec<String> {
			self.log.borrow().clone()
		}
	}

	impl WindowOps for Fake {
		fn z_order(&self) -> Vec<Win> {
			self.z.borrow().clone()
		}
		fn now(&self, Windows: &[Hwnd]) -> Vec<Now> {

			let Z = self.z.borrow();
			Windows.iter().map(|&H| Z.iter().find(|W| W.hwnd == H).map_or(Now { hwnd: H, exists: false, minimized: false }, |W| Now { hwnd: H, exists: true, minimized: W.minimized })).collect()

		}
		fn wait_for(&self, Windows: &[Hwnd], Minimized: bool) {
			self.settles.borrow_mut().push((Windows.to_vec(), Minimized));
		}
		fn minimize(&self, Hwnd: Hwnd) {

			self.log.borrow_mut().push(format!("min {Hwnd}"));
			self.set(Hwnd, |W| W.minimized = true);

		}
		fn restore(&self, Hwnd: Hwnd) {

			self.log.borrow_mut().push(format!("restore {Hwnd}"));
			self.set(Hwnd, |W| W.minimized = false);

		}
		fn order(&self, TopToBottom: &[Hwnd]) {
			self.log.borrow_mut().push(format!("order {TopToBottom:?}"));
		}
		fn raise_desktop(&self, Raised: bool) {
			self.log.borrow_mut().push(format!("desktop {}", if Raised { "up" } else { "down" }));
		}
	}

	#[test]
	fn asynchronous_window_changes_settle_before_the_next_toggle() {

		let mut d = Driver::new(Fake::new(&[10, 20]));
		d.toggle_show_desktop();
		d.toggle_show_desktop();
		assert_eq!(*d.ops.settles.borrow(), [(vec![10, 20], true), (vec![20, 10], false)]);

	}

	#[test]
	fn show_desktop_then_show_desktop_again_puts_everything_back_in_reverse_order() {

		let mut d = Driver::new(Fake::new(&[10, 20, 30]));
		d.toggle_show_desktop();
		assert_eq!(d.ops.log(), ["min 10", "min 20", "min 30", "desktop up"]);
		assert!(d.showing());
		d.toggle_show_desktop();
		assert_eq!(d.ops.log()[4..], ["desktop down", "restore 30", "restore 20", "restore 10", "order [10, 20, 30]"]);
		assert!(!d.showing());
		assert!(d.ops.z_order().iter().all(|w| !w.minimized));

	}

	#[test]
	fn minimize_all_leaves_the_desktop_alone_and_its_undo_restores() {

		let mut d = Driver::new(Fake::new(&[1, 2]));
		d.minimize_all();
		assert_eq!(d.ops.log(), ["min 1", "min 2"]);
		d.undo_minimize_all();
		assert_eq!(d.ops.log()[2..], ["restore 2", "restore 1", "order [1, 2]"]);

	}

	#[test]
	fn a_window_that_was_restored_by_hand_or_closed_in_between_is_not_touched_again() {

		let mut d = Driver::new(Fake::new(&[1, 2, 3]));
		d.minimize_all();
		d.ops.set(2, |W| W.minimized = false);
		d.ops.z.borrow_mut().retain(|W| W.hwnd != 3);
		d.undo_minimize_all();
		assert_eq!(d.ops.log()[3..], ["restore 1", "order [1]"]);

	}

	#[test]
	fn windows_that_cannot_or_should_not_be_minimized_are_left_out() {

		let F = Fake::new(&[1, 2, 3, 4]);
		F.set(2, |W| W.minimizable = false);
		F.set(3, |W| W.ours = true);
		F.set(4, |W| W.shell = true);
		let mut d = Driver::new(F);
		d.minimize_all();
		assert_eq!(d.ops.log(), ["min 1"]);

	}

	#[test]
	fn the_real_system_can_be_asked_what_windows_there_are() {

		let Z = SystemOps.z_order();
		assert!(!Z.is_empty());
		let _ = SystemOps.now(&Z.iter().map(|W| W.hwnd).take(3).collect::<Vec<_>>());

	}
}

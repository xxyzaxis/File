#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
	Lock,
	Sleep,
	Hibernate,
	SwitchUser,
	SignOut,
	Restart,
	Shutdown,
}

impl Action {
	pub const ALL: [Action; 7] =
		[Action::Lock, Action::Sleep, Action::Hibernate, Action::SwitchUser, Action::SignOut, Action::Restart, Action::Shutdown];

	pub fn needs_confirmation(self) -> bool {
		matches!(self, Action::Restart | Action::Shutdown)
	}
}

pub fn items(Hibernate: bool, SwitchUser: bool) -> Vec<Action> {
	Action::ALL.into_iter().filter(|A| (Hibernate || *A != Action::Hibernate) && (SwitchUser || *A != Action::SwitchUser)).collect()
}

fn can_switch_user(HiddenByPolicy: bool, Remote: bool) -> bool {
	!HiddenByPolicy && !Remote
}

pub fn switch_user_offered() -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
	let Hidden = windows_registry::LOCAL_MACHINE
		.open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System")
		.and_then(|K| K.get_u32("HideFastUserSwitching"))
		.is_ok_and(|V| V == 1);
	can_switch_user(Hidden, unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0)

}

pub fn hibernate_offered() -> bool {

	use windows::Win32::System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES};
	let mut Caps = SYSTEM_POWER_CAPABILITIES::default();
	let Can = unsafe { GetPwrCapabilities(&mut Caps) } && Caps.SystemS4 && Caps.HiberFilePresent;
	let Shown = [windows_registry::LOCAL_MACHINE, windows_registry::CURRENT_USER].iter().any(|Hive| {
		Hive.open(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\FlyoutMenuSettings").and_then(|K| K.get_u32("ShowHibernateOption")).is_ok_and(|V| V == 1)
	});
	Can && Shown

}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Menu {
	#[default]
	Closed,
	Open,
	Confirming(Action),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
	Run(Action),
	Asking,
}

pub const CONFIRM_GRACE_MS: u64 = 600;

pub fn yes_counts(ShownForMs: u64) -> bool {
	ShownForMs >= CONFIRM_GRACE_MS
}

impl Menu {
	pub fn toggled(self) -> Menu {
		match self {
			Menu::Closed => Menu::Open,
			Menu::Open | Menu::Confirming(_) => Menu::Closed,
		}
	}

	pub fn choose(self, Action: Action, SkipConfirmation: bool) -> (Menu, Step) {

		let Ask = !SkipConfirmation && Action.needs_confirmation();
		match self {
			Menu::Closed => (Menu::Closed, Step::Asking),
			Menu::Open if Ask => (Menu::Confirming(Action), Step::Asking),
			Menu::Open => (Menu::Closed, Step::Run(Action)),
			Menu::Confirming(_) if Ask => (Menu::Confirming(Action), Step::Asking),
			Menu::Confirming(_) => (Menu::Closed, Step::Run(Action)),
		}

	}

	pub fn answer(self, Yes: bool) -> (Menu, Step) {
		match self {
			Menu::Confirming(A) if Yes => (Menu::Closed, Step::Run(A)),
			Menu::Confirming(_) => (Menu::Open, Step::Asking),
			Other => (Other, Step::Asking),
		}
	}

	pub fn escape(self) -> (Menu, bool) {
		match self {
			Menu::Closed => (Menu::Closed, false),
			Menu::Open => (Menu::Closed, true),
			Menu::Confirming(_) => (Menu::Open, true),
		}
	}
}

use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows::Win32::Security::{AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::w;

fn enable_shutdown_privilege() -> anyhow::Result<()> {

	unsafe {
		let mut Token = HANDLE::default();
		OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut Token)?;
		let mut Luid = LUID::default();
		let Looked = LookupPrivilegeValueW(None, w!("SeShutdownPrivilege"), &mut Luid);
		let Result = Looked.and_then(|_| {
			let Tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: Luid, Attributes: SE_PRIVILEGE_ENABLED }] };
			AdjustTokenPrivileges(Token, false, Some(&Tp), 0, None, None)
		});
		let _ = CloseHandle(Token);
		Result?;
	}
	Ok(())

}

fn sleeps_by_modern_standby(Aoac: bool, Classic: [bool; 3]) -> bool {
	Aoac && !Classic.contains(&true)
}

fn modern_standby_only() -> bool {

	use windows::Win32::System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES};
	let mut Caps = SYSTEM_POWER_CAPABILITIES::default();
	(unsafe { GetPwrCapabilities(&mut Caps) }) && sleeps_by_modern_standby(Caps.AoAc, [Caps.SystemS1, Caps.SystemS2, Caps.SystemS3])

}

fn enter_modern_standby() -> anyhow::Result<()> {

	use windows::Win32::Foundation::{LPARAM, WPARAM};
	use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, SC_MONITORPOWER, SendMessageW, WM_SYSCOMMAND, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP};
	std::thread::sleep(std::time::Duration::from_millis(300));
	unsafe {
		let Hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, None, None)?;
		SendMessageW(Hwnd, WM_SYSCOMMAND, Some(WPARAM(SC_MONITORPOWER as usize)), Some(LPARAM(2)));
		let _ = DestroyWindow(Hwnd);
	}
	Ok(())

}

pub fn perform(Action: Action) -> anyhow::Result<()> {

	use windows::Win32::System::Power::SetSuspendState;
	use windows::Win32::System::RemoteDesktop::{WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSDisconnectSession};
	use windows::Win32::System::Shutdown::{EWX_LOGOFF, EWX_REBOOT, EWX_SHUTDOWN, EXIT_WINDOWS_FLAGS, ExitWindowsEx, LockWorkStation, SHUTDOWN_REASON};
	let Planned = SHUTDOWN_REASON(0x8000_0000);
	match Action {
		Action::Lock => unsafe { LockWorkStation()? },
		Action::Sleep if modern_standby_only() => enter_modern_standby()?,
		Action::Sleep => {
			enable_shutdown_privilege()?;
			anyhow::ensure!(unsafe { SetSuspendState(false, false, false) }, "the system refused to sleep");
		}
		Action::Hibernate => {
			enable_shutdown_privilege()?;
			anyhow::ensure!(unsafe { SetSuspendState(true, false, false) }, "the system refused to hibernate");
		}
		Action::SwitchUser => unsafe { WTSDisconnectSession(Some(WTS_CURRENT_SERVER_HANDLE), WTS_CURRENT_SESSION, false)? },
		Action::SignOut => unsafe { ExitWindowsEx(EWX_LOGOFF, Planned)? },
		Action::Restart => {
			enable_shutdown_privilege()?;
			unsafe { ExitWindowsEx(EWX_REBOOT, Planned)? }
		}
		Action::Shutdown => {
			enable_shutdown_privilege()?;
			unsafe { ExitWindowsEx(EXIT_WINDOWS_FLAGS(EWX_SHUTDOWN.0 | 0x0040_0000), Planned)? }
		}
	}
	Ok(())

}

pub fn windows_shutdown_box() -> windows::core::Result<()> {

	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
	use windows::Win32::UI::Shell::{IShellDispatch, Shell};
	unsafe {
		let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
		let shell: IShellDispatch = CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER)?;
		shell.ShutdownWindows()
	}

}

pub fn display_name() -> String {

	use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
	let mut Buf = [0u16; 256];
	let mut N = Buf.len() as u32;
	let Got = unsafe { GetUserNameExW(NameDisplay, Some(windows::core::PWSTR(Buf.as_mut_ptr())), &mut N) };
	if Got && N > 0 {
		let S = String::from_utf16_lossy(&Buf[..N as usize]);
		if !S.trim().is_empty() {
			return S;
		}
	}
	std::env::var("USERNAME").unwrap_or_default()

}

#[cfg(test)]
mod tests {
	use super::*;

	fn run(M: Menu, A: Action) -> (Menu, Step) {
		M.choose(A, false)
	}

	#[test]
	fn lock_sleep_and_sign_out_run_at_once_restart_and_shutdown_ask_first() {

		for A in [Action::Lock, Action::Sleep, Action::SwitchUser, Action::SignOut] {
			assert!(!A.needs_confirmation());
			assert_eq!(run(Menu::Open, A), (Menu::Closed, Step::Run(A)));
		}
		for A in [Action::Restart, Action::Shutdown] {
			assert!(A.needs_confirmation());
			assert_eq!(run(Menu::Open, A), (Menu::Confirming(A), Step::Asking), "nothing runs before the answer");
		}

	}

	#[test]
	fn restart_and_shutdown_run_at_once_when_confirmation_is_skipped_and_other_actions_are_unaffected() {

		for Skip in [false, true] {
			for A in [Action::Lock, Action::Sleep, Action::Hibernate, Action::SwitchUser, Action::SignOut] {
				assert!(!A.needs_confirmation());
				assert_eq!(Menu::Open.choose(A, Skip), (Menu::Closed, Step::Run(A)));
				assert_eq!(Menu::Confirming(Action::Restart).choose(A, Skip), (Menu::Closed, Step::Run(A)));
				assert_eq!(Menu::Closed.choose(A, Skip), (Menu::Closed, Step::Asking));
			}
		}
		for A in [Action::Restart, Action::Shutdown] {
			assert!(A.needs_confirmation());
			assert_eq!(Menu::Open.choose(A, false), (Menu::Confirming(A), Step::Asking));
			assert_eq!(Menu::Confirming(Action::Shutdown).choose(A, false), (Menu::Confirming(A), Step::Asking));
			assert_eq!(Menu::Open.choose(A, true), (Menu::Closed, Step::Run(A)));
			assert_eq!(Menu::Confirming(Action::Shutdown).choose(A, true), (Menu::Closed, Step::Run(A)));
			assert_eq!(Menu::Closed.choose(A, true), (Menu::Closed, Step::Asking));
		}

	}

	#[test]
	fn the_question_runs_the_action_only_on_yes() {

		let Asking = Menu::Confirming(Action::Shutdown);
		assert_eq!(Asking.answer(true), (Menu::Closed, Step::Run(Action::Shutdown)));
		assert_eq!(Asking.answer(false), (Menu::Open, Step::Asking));
		assert_eq!(Menu::Open.answer(true), (Menu::Open, Step::Asking));
		assert_eq!(Menu::Closed.answer(true), (Menu::Closed, Step::Asking));

	}

	#[test]
	fn a_click_on_another_item_while_asking_asks_about_that_one_and_never_runs_the_old_one() {

		let Asking = Menu::Confirming(Action::Restart);
		assert_eq!(Asking.choose(Action::Shutdown, false), (Menu::Confirming(Action::Shutdown), Step::Asking));
		assert_eq!(Asking.choose(Action::Lock, false), (Menu::Closed, Step::Run(Action::Lock)));
		for A in Action::ALL {
			assert_eq!(Menu::Closed.choose(A, false).1, Step::Asking);
		}

	}

	#[test]
	fn a_yes_in_the_moment_after_the_question_appears_is_not_an_answer() {

		assert!(!yes_counts(0));
		assert!(!yes_counts(120));
		assert!(!yes_counts(CONFIRM_GRACE_MS - 1));
		assert!(yes_counts(CONFIRM_GRACE_MS));
		assert!(yes_counts(5_000));

	}

	#[test]
	fn escape_steps_back_one_level_and_leaves_the_panel_alone_until_the_menu_is_closed() {

		assert_eq!(Menu::Confirming(Action::Restart).escape(), (Menu::Open, true));
		assert_eq!(Menu::Open.escape(), (Menu::Closed, true));
		assert_eq!(Menu::Closed.escape(), (Menu::Closed, false));

	}

	#[test]
	fn the_button_opens_and_closes_the_menu() {

		assert_eq!(Menu::Closed.toggled(), Menu::Open);
		assert_eq!(Menu::Open.toggled(), Menu::Closed);
		assert_eq!(Menu::Confirming(Action::Restart).toggled(), Menu::Closed);

	}

	#[test]
	fn the_items_in_the_order_of_the_menu_hibernate_only_where_windows_offers_it() {

		assert_eq!(items(false, false), [Action::Lock, Action::Sleep, Action::SignOut, Action::Restart, Action::Shutdown]);
		assert_eq!(items(true, false), [Action::Lock, Action::Sleep, Action::Hibernate, Action::SignOut, Action::Restart, Action::Shutdown]);
		assert!(!Action::Hibernate.needs_confirmation(), "Windows' own Hibernate does not ask either");
		eprintln!("hibernate offered here: {}", hibernate_offered());

	}

	#[test]
	fn switch_user_is_there_only_where_windows_offers_it() {

		assert_eq!(items(false, true), [Action::Lock, Action::Sleep, Action::SwitchUser, Action::SignOut, Action::Restart, Action::Shutdown]);
		assert_eq!(items(true, true), Action::ALL);
		assert!(can_switch_user(false, false));
		assert!(!can_switch_user(true, false), "an administrator hid it");
		assert!(!can_switch_user(false, true), "it would only end the remote connection");
		eprintln!("switch user offered here: {}", switch_user_offered());

	}

	#[test]
	fn sleep_is_modern_standby_only_where_no_classic_state_is_there() {

		assert!(sleeps_by_modern_standby(true, [false, false, false]));
		assert!(!sleeps_by_modern_standby(true, [false, false, true]), "a classic state is there: SetSuspendState takes it");
		assert!(!sleeps_by_modern_standby(false, [false, false, true]));
		assert!(!sleeps_by_modern_standby(false, [false, false, false]), "no sleep at all: the refusal is shown");

	}

	#[test]
	fn the_user_has_a_display_name() {

		let N = display_name();
		eprintln!("display name: {} characters", N.chars().count());
		assert!(!N.trim().is_empty());

	}
}

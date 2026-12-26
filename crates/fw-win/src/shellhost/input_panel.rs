use std::sync::Mutex;

use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IServiceProvider};
use windows::core::{GUID, HRESULT, IUnknown_Vtbl, Interface, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
	Emoji = 1,
	Clipboard = 3,
}

impl View {
	pub const fn shortcut(self) -> &'static str {
		match self {
			Self::Emoji => "win+.",
			Self::Clipboard => "win+v",
		}
	}
}

const IMMERSIVE_SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);

windows_core::imp::define_interface!(ITouchKeyboardExperienceManager, ITouchKeyboardExperienceManager_Vtbl, 0x9516d866_ca0f_40ca_8997_efa618b50f99);

#[repr(C)]
pub struct ITouchKeyboardExperienceManager_Vtbl {
	base__: IUnknown_Vtbl,
	unused: usize,
	on_shell_hotkey: unsafe extern "system" fn(*mut std::ffi::c_void, i32) -> HRESULT,
}

pub fn try_claim() -> Option<crate::single_instance::InstanceGuard> {

	use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
	use windows::Win32::System::Threading::CreateMutexW;
	use windows::core::w;
	unsafe {
		let Handle = CreateMutexW(None, false, w!("Local\\foldwick-input-panel")).ok()?;
		let Exists = GetLastError() == ERROR_ALREADY_EXISTS;
		let Guard = crate::single_instance::InstanceGuard(Handle);
		(!Exists).then_some(Guard)
	}

}

pub fn show(View: View) -> Result<()> {
	show_if(View, || true)
}

pub fn show_if(View: View, StillWanted: impl FnOnce() -> bool) -> Result<()> {

	if super::mode::detect() != super::ShellMode::Shell {
		return Ok(());
	}
	show_after_capture(View, StillWanted)

}

pub fn show_after_capture(View: View, StillWanted: impl FnOnce() -> bool) -> Result<()> {

	static REQUEST: Mutex<()> = Mutex::new(());
	let _request = REQUEST.try_lock().map_err(|_| windows::core::Error::from_hresult(HRESULT::from_win32(windows::Win32::Foundation::ERROR_BUSY.0)))?;

	unsafe {
		CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
		let result = (|| {
			let Shell: IServiceProvider = CoCreateInstance(&IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER)?;
			let Manager: ITouchKeyboardExperienceManager = Shell.QueryService(&ITouchKeyboardExperienceManager::IID)?;
			if StillWanted() {
				(Manager.vtable().on_shell_hotkey)(Manager.as_raw(), View as i32).ok()?;
			}
			Ok(())
		})();
		CoUninitialize();
		result
	}

}

pub fn next_keyboard_layout() -> bool {

	use windows::Win32::Foundation::{LPARAM, WPARAM};
	use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, PostMessageW, WM_INPUTLANGCHANGEREQUEST};

	unsafe {
		let Front = GetForegroundWindow();
		if Front.0.is_null() {
			return false;
		}
		PostMessageW(Some(Front), WM_INPUTLANGCHANGEREQUEST, WPARAM(0x0002usize), LPARAM(1isize)).is_ok()
	}

}

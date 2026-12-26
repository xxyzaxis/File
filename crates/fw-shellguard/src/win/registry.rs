use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, RegCloseKey, RegDeleteValueW, RegOpenKeyExW};
use windows::core::w;

use crate::sys::Registry;
use crate::winro;

pub struct RealRegistry;

impl Registry for RealRegistry {
	fn read_shell_value(&mut self) -> Result<Option<String>, String> {
		winro::read_shell_value()
	}

	fn read_override_policy(&mut self) -> Result<Option<u32>, String> {
		winro::read_override_policy()
	}

	fn delete_shell_value(&mut self) -> Result<bool, String> {

		let mut Key = HKEY::default();
		let Opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon"), None, KEY_SET_VALUE, &mut Key) };
		if Opened == ERROR_FILE_NOT_FOUND {
			return Ok(false);
		}
		if Opened != ERROR_SUCCESS {
			return Err(format!("opening the Winlogon key failed ({})", Opened.0));
		}
		let Deleted = unsafe { RegDeleteValueW(Key, w!("Shell")) };
		unsafe {
			let _ = RegCloseKey(Key);
		}
		if Deleted == ERROR_SUCCESS {
			Ok(true)
		} else if Deleted == ERROR_FILE_NOT_FOUND {
			Ok(false)
		} else {
			Err(format!("deleting the Shell value failed ({})", Deleted.0))
		}

	}
}

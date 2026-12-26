use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, REG_DWORD, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW, RegQueryValueExW};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CLEANBOOT};
use windows::core::PCWSTR;

fn wide(S: &str) -> Vec<u16> {
	S.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_value(Root: HKEY, Sub: &str, Name: &str) -> Result<Option<(REG_VALUE_TYPE, Vec<u8>)>, String> {

	let SubW = wide(Sub);
	let NameW = wide(Name);
	let mut Key = HKEY::default();
	let Opened = unsafe { RegOpenKeyExW(Root, PCWSTR(SubW.as_ptr()), None, KEY_QUERY_VALUE, &mut Key) };
	if Opened == ERROR_FILE_NOT_FOUND {
		return Ok(None);
	}
	if Opened != ERROR_SUCCESS {
		return Err(format!("opening the key failed ({})", Opened.0));
	}
	let mut Ty = REG_VALUE_TYPE::default();
	let mut Size = 0u32;
	let Probe = unsafe { RegQueryValueExW(Key, PCWSTR(NameW.as_ptr()), None, Some(&mut Ty), None, Some(&mut Size)) };
	let Result = if Probe == ERROR_FILE_NOT_FOUND {
		Ok(None)
	} else if Probe != ERROR_SUCCESS {
		Err(format!("reading the value failed ({})", Probe.0))
	} else if Size > 64 * 1024 {
		Err("the value is unreasonably large".to_string())
	} else {
		let mut Buf = vec![0u8; Size as usize];
		let mut Got = Size;
		let R = unsafe { RegQueryValueExW(Key, PCWSTR(NameW.as_ptr()), None, Some(&mut Ty), Some(Buf.as_mut_ptr()), Some(&mut Got)) };
		if R != ERROR_SUCCESS {
			Err(format!("reading the value failed ({})", R.0))
		} else {
			Buf.truncate(Got as usize);
			Ok(Some((Ty, Buf)))
		}
	};
	unsafe {
		let _ = RegCloseKey(Key);
	}
	Result

}

fn as_string(Ty: REG_VALUE_TYPE, Bytes: &[u8]) -> Option<String> {

	if Ty != REG_SZ && Ty != REG_EXPAND_SZ {
		return None;
	}
	let (Pairs, _) = Bytes.as_chunks::<2>();
	let Units: Vec<u16> = Pairs.iter().map(|C| u16::from_le_bytes(*C)).collect();
	let End = Units.iter().position(|&U| U == 0).unwrap_or(Units.len());
	Some(String::from_utf16_lossy(&Units[..End]))

}

fn as_dword(Ty: REG_VALUE_TYPE, Bytes: &[u8]) -> Option<u32> {

	if Ty != REG_DWORD || Bytes.len() < 4 {
		return None;
	}
	Some(u32::from_le_bytes([Bytes[0], Bytes[1], Bytes[2], Bytes[3]]))

}

pub fn read_shell_value() -> Result<Option<String>, String> {
	Ok(read_value(HKEY_CURRENT_USER, r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon", "Shell")?.and_then(|(T, B)| as_string(T, &B)))
}

pub fn read_override_policy() -> Result<Option<u32>, String> {
	Ok(read_value(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\PolicyManager\current\device\WindowsLogon", "OverrideShellProgram")?.and_then(|(T, B)| as_dword(T, &B)))
}

pub fn build() -> Option<String> {

	let (T, B) = read_value(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").ok()??;
	let Number = as_string(T, &B)?;
	let Ubr = read_value(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "UBR").ok().flatten().and_then(|(T, B)| as_dword(T, &B));
	Some(match Ubr {
		Some(U) => format!("{Number}.{U}"),
		None => Number,
	})

}

pub fn safe_mode() -> bool {
	unsafe { GetSystemMetrics(SM_CLEANBOOT) != 0 }
}

pub fn shift_held() -> bool {
	unsafe { (GetAsyncKeyState(i32::from(VK_SHIFT.0)) as u16) & 0x8000 != 0 }
}

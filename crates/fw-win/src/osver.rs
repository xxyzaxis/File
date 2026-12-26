use std::sync::OnceLock;

pub const WIN11_BUILD: u32 = 22000;

pub const SYSTEM_BACKDROP_BUILD: u32 = 22621;

pub fn build() -> u32 {

	static BUILD: OnceLock<u32> = OnceLock::new();
	*BUILD.get_or_init(|| read_build().unwrap_or(0))

}

pub fn is_win11() -> bool {
	build() >= WIN11_BUILD
}

pub fn system_backdrops() -> bool {
	has_system_backdrops(build())
}

pub fn has_system_backdrops(Build: u32) -> bool {
	Build == 0 || Build >= SYSTEM_BACKDROP_BUILD
}

fn read_build() -> Option<u32> {

	use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
	let Key = crate::wide::wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
	let Value = crate::wide::wide("CurrentBuild");
	let mut Buf = [0u16; 32];
	let mut Len = (Buf.len() * 2) as u32;
	let IsOk = unsafe {
		RegGetValueW(
			HKEY_LOCAL_MACHINE,
			windows::core::PCWSTR(Key.as_ptr()),
			windows::core::PCWSTR(Value.as_ptr()),
			RRF_RT_REG_SZ,
			None,
			Some(Buf.as_mut_ptr().cast()),
			Some(&mut Len),
		)
	};
	if IsOk.is_err() {
		return None;
	}
	let End = Buf.iter().position(|C| *C == 0).unwrap_or(Buf.len());
	String::from_utf16_lossy(&Buf[..End]).trim().parse().ok()

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn materials_start_with_windows_11_22h2() {

		for Old in [17763, 19041, 19044, 19045, 22000] {
			assert!(!has_system_backdrops(Old), "{Old}");
		}
		for New in [22621, 22631, 26100, 26300] {
			assert!(has_system_backdrops(New), "{New}");
		}
		assert!(has_system_backdrops(0), "an unreadable build is taken for a Windows that has them");

	}

	#[test]
	fn this_pc_tells_its_build() {
		assert!(build() >= 10240, "a Windows 10 or later build number: {}", build());
	}
}

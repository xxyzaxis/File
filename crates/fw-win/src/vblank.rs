use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{HRESULT, s, w};

pub fn follow_real_rate() -> bool {

	type Disable = unsafe extern "system" fn() -> HRESULT;
	unsafe {
		let Ok(Dxgi) = LoadLibraryExW(w!("dxgi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return false };
		let Some(F) = GetProcAddress(Dxgi, s!("DXGIDisableVBlankVirtualization")) else { return false };
		let Disable: Disable = std::mem::transmute(F);
		let Done = Disable();
		if Done.is_err() {
			log::warn!("dxgi: the real refresh rate stays hidden: {Done:?}");
		}
		Done.is_ok()
	}

}

#[cfg(test)]
mod tests {
	#[test]
	fn windows_11_shows_its_real_refresh_rate() {

		let Done = super::follow_real_rate();
		if crate::osver::build() >= 22621 {
			assert!(Done);
		}

	}
}

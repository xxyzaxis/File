use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, PCWSTR, PWSTR, w};

const CLSID_QUIET_HOURS: GUID = GUID::from_u128(0xf53321fa_34f8_4b7f_b9a3_361877cb94cf);
const OFF: PCWSTR = w!("Microsoft.QuietHoursProfile.Unrestricted");
const ON: PCWSTR = w!("Microsoft.QuietHoursProfile.PriorityOnly");

#[windows::core::interface("6bff4732-81ec-4ffb-ae67-b6c1bc29631f")]
unsafe trait IQuietHoursSettings: IUnknown {
	unsafe fn get_profile(&self, Id: *mut PWSTR) -> HRESULT;
	unsafe fn set_profile(&self, Id: PCWSTR) -> HRESULT;
}

fn with_settings<T>(F: impl FnOnce(&IQuietHoursSettings) -> windows::core::Result<T>) -> windows::core::Result<T> {
	unsafe {
		let Init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
		let Result = CoCreateInstance::<_, IQuietHoursSettings>(&CLSID_QUIET_HOURS, None, CLSCTX_LOCAL_SERVER).and_then(|S| F(&S));
		if Init.is_ok() {
			CoUninitialize();
		}
		Result
	}
}

pub fn banners_enabled() -> bool {
	with_settings(|S| unsafe {
		let mut Id = PWSTR::null();
		S.get_profile(&mut Id).ok()?;
		let Off = !Id.is_null() && Id.as_wide() == OFF.as_wide();
		CoTaskMemFree(Some(Id.0 as *const _));
		Ok(Off)
	})
	.unwrap_or_else(|E| {
		log::warn!("toasts: cannot read Do not disturb: {E}");
		true
	})
}

pub fn set_banners_enabled(On: bool) -> bool {

	if let Err(E) = with_settings(|S| unsafe { S.set_profile(if On { OFF } else { ON }).ok() }) {
		log::warn!("toasts: cannot change Do not disturb: {E}");
		return false;
	}
	banners_enabled() == On

}

#[cfg(test)]
mod tests {
	#[test]
	#[ignore]
	fn the_switch_reads_back_what_was_written_and_the_users_value_is_put_back() {

		let Before = super::banners_enabled();
		assert!(super::set_banners_enabled(false));
		assert!(!super::banners_enabled());
		assert!(super::set_banners_enabled(true));
		assert!(super::banners_enabled());
		assert!(super::set_banners_enabled(Before));

	}
}

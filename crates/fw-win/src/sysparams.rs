use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SPI_GETSNAPTODEFBUTTON, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetCursorPos, SystemParametersInfoW};

pub fn client_area_animation() -> bool {

	let mut On: i32 = 1;
	unsafe {
		if SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut On as *mut i32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_err() {
			return true;
		}
	}
	On != 0

}

pub fn snap_to_default_button() -> bool {

	let mut On: i32 = 0;
	unsafe {
		if SystemParametersInfoW(SPI_GETSNAPTODEFBUTTON, 0, Some(&mut On as *mut i32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_err() {
			return false;
		}
	}
	On != 0

}

pub fn put_pointer_in(Hwnd: isize, X: i32, Y: i32) -> bool {

	let mut P = POINT { x: X, y: Y };
	unsafe { ClientToScreen(HWND(Hwnd as *mut _), &mut P).as_bool() && SetCursorPos(P.x, P.y).is_ok() }

}

#[cfg(test)]
mod tests {
	#[test]
	fn reads_animation_effects() {

		let _ = super::client_area_animation();
		let _ = super::snap_to_default_button();

	}
}

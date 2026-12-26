use windows::Win32::Foundation::{COLORREF, HWND, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
	AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
	HGDIOBJ, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DestroyWindow, HWND_TOPMOST, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WS_EX_LAYERED,
	WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

pub fn premultiplied(Bgra: &[u8], W: u32, H: u32) -> Option<Vec<u32>> {

	if W == 0 || H == 0 || Bgra.len() != (W as usize) * (H as usize) * 4 {
		return None;
	}
	Some(
		Bgra.chunks_exact(4)
			.map(|P| {
				let a = u32::from(P[3]);
				let Mul = |C: u8| (u32::from(C) * a + 127) / 255;
				(a << 24) | (Mul(P[2]) << 16) | (Mul(P[1]) << 8) | Mul(P[0])
			})
			.collect(),
	)

}

pub fn corner(At: (i32, i32), W: u32, H: u32) -> (i32, i32) {
	(At.0 - (W / 2) as i32, At.1 - (H / 2) as i32)
}

pub struct Ghost {
	win: isize,
	size: (u32, u32),
}

impl Ghost {
	pub fn show(Bgra: &[u8], W: u32, H: u32, At: (i32, i32)) -> Option<Ghost> {

		if W > 512u32 || H > 512u32 {
			return None;
		}
		let Pixels = premultiplied(Bgra, W, H)?;
		let (X, Y) = corner(At, W, H);
		unsafe {
			let Ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
			let Win = CreateWindowExW(Ex, w!("Static"), w!(""), WS_POPUP, X, Y, W as i32, H as i32, None, None, None, None).ok()?;
			let Ghost = Ghost { win: Win.0 as isize, size: (W, H) };
			let Dc = CreateCompatibleDC(None);
			if Dc.is_invalid() {
				return None;
			}
			let Bmi = BITMAPINFO {
				bmiHeader: BITMAPINFOHEADER {
					biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
					biWidth: W as i32,
					biHeight: -(H as i32),
					biPlanes: 1,
					biBitCount: 32,
					biCompression: BI_RGB.0,
					..Default::default()
				},
				..Default::default()
			};
			let mut Bits: *mut core::ffi::c_void = std::ptr::null_mut();
			let Ok(Bmp) = CreateDIBSection(Some(Dc), &Bmi, DIB_RGB_COLORS, &mut Bits, None, 0) else {
				let _ = DeleteDC(Dc);
				return None;
			};
			let mut IsOk = false;
			if !Bits.is_null() {
				std::ptr::copy_nonoverlapping(Pixels.as_ptr(), Bits.cast::<u32>(), Pixels.len());
				let Old = SelectObject(Dc, HGDIOBJ(Bmp.0));
				let Blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 224u8, AlphaFormat: AC_SRC_ALPHA as u8 };
				let (Dst, Size, Src) = (POINT { x: X, y: Y }, SIZE { cx: W as i32, cy: H as i32 }, POINT { x: 0, y: 0 });
				IsOk = UpdateLayeredWindow(Win, None, Some(&Dst), Some(&Size), Some(Dc), Some(&Src), COLORREF(0), Some(&Blend), ULW_ALPHA).is_ok();
				SelectObject(Dc, Old);
			}
			let _ = DeleteObject(HGDIOBJ(Bmp.0));
			let _ = DeleteDC(Dc);
			if !IsOk {
				return None;
			}
			let _ = ShowWindow(Win, SW_SHOWNOACTIVATE);
			Some(Ghost)
		}

	}

	pub fn move_to(&self, At: (i32, i32)) {

		let (X, Y) = corner(At, self.size.0, self.size.1);
		unsafe {
			let _ = SetWindowPos(HWND(self.win as *mut _), Some(HWND_TOPMOST), X, Y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
		}

	}
}

impl Drop for Ghost {
	fn drop(&mut self) {
		unsafe {
			let _ = DestroyWindow(HWND(self.win as *mut _));
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_colours_are_multiplied_by_their_alpha_and_a_wrong_size_is_refused() {

		let Bgra = [200u8, 100, 50, 255, 255, 255, 255, 128, 90, 90, 90, 0];
		let Px = premultiplied(&Bgra, 3, 1).unwrap();
		assert_eq!(Px[0], 0xFF_32_64_C8, "opaque: as it is (A R G B from B G R A)");
		assert_eq!(Px[1], 0x80_80_80_80, "half: every colour halved");
		assert_eq!(Px[2], 0, "transparent: nothing left of its colour");
		assert!(premultiplied(&Bgra, 2, 2).is_none());
		assert!(premultiplied(&[], 0, 0).is_none());

	}

	#[test]
	fn a_picture_gets_its_window_and_gives_it_back() {

		use windows::Win32::UI::WindowsAndMessaging::IsWindow;
		let Bgra = vec![255u8; 8 * 8 * 4];
		let Ghost = Ghost::show(&Bgra, 8, 8, (-30_000, -30_000)).expect("a window for the picture");
		let Hwnd = HWND(Ghost.win as *mut _);
		assert!(unsafe { IsWindow(Some(Hwnd)) }.as_bool());
		Ghost.move_to((-30_100, -30_100));
		drop(Ghost);
		assert!(!unsafe { IsWindow(Some(Hwnd)) }.as_bool(), "the window goes with the picture");
		assert!(Ghost::show(&vec![0u8; 4], 600, 600, (0, 0)).is_none());

	}

	#[test]
	fn the_picture_is_centred_on_the_pointer() {

		assert_eq!(corner((100, 200), 48, 48), (76, 176));
		assert_eq!(corner((10, 10), 64, 32), (-22, -6), "it may hang over the screen's edge");

	}
}

use std::ffi::c_void;
use std::time::{Duration, Instant};

use fw_core::desktop::geom::Rect;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
	BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HGDIOBJ, ReleaseDC, SRCCOPY,
	SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{InternalGetWindowText,
	EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

use super::frame::{Frame, Shot};
use super::geom::{Monitor, Win};

pub struct Captured {
	pub shot: Shot,
	pub monitors: Vec<Monitor>,
	pub windows: Vec<Win>,
	pub took: Duration,
}

pub fn monitors() -> Vec<Monitor> {
	crate::desktop::monitors::list().iter().map(|M| Monitor { rect: M.rect, scale: M.dpi.max(96) as f32 / 96.0 }).collect()
}

fn grab(Screen: windows::Win32::Graphics::Gdi::HDC, R: Rect) -> Result<Frame, String> {

	let (W, H) = (R.width(), R.height());
	if W <= 0 || H <= 0 {
		return Err("empty monitor".to_string());
	}
	unsafe {
		let Mem = CreateCompatibleDC(Some(Screen));
		if Mem.is_invalid() {
			return Err("CreateCompatibleDC".to_string());
		}
		let Bmi = BITMAPINFO {
			bmiHeader: BITMAPINFOHEADER {
				biSize: size_of::<BITMAPINFOHEADER>() as u32,
				biWidth: W,
				biHeight: -H,
				biPlanes: 1,
				biBitCount: 32,
				biCompression: BI_RGB.0,
				..Default::default()
			},
			..Default::default()
		};
		let mut Bits: *mut c_void = std::ptr::null_mut();
		let Dib = match CreateDIBSection(Some(Screen), &Bmi, DIB_RGB_COLORS, &mut Bits, None, 0) {
			Ok(B) if !Bits.is_null() => B,
			_ => {
				let _ = DeleteDC(Mem);
				return Err("CreateDIBSection".to_string());
			}
		};
		let Old = SelectObject(Mem, HGDIOBJ(Dib.0));
		let Blit = BitBlt(Mem, 0, 0, W, H, Some(Screen), R.left, R.top, SRCCOPY | CAPTUREBLT);
		let Out = if Blit.is_ok() {
			let N = W as usize * H as usize * 4;
			let mut V = std::slice::from_raw_parts(Bits as *const u8, N).to_vec();
			for Px in V.as_chunks_mut::<4>().0.iter_mut() {
				Px[3] = 255;
			}
			Ok(Frame { width: W as u32, height: H as u32, bgra: V })
		} else {
			Err(format!("BitBlt: {}", Blit.err().map(|e| e.to_string()).unwrap_or_default()))
		};
		SelectObject(Mem, Old);
		let _ = DeleteObject(HGDIOBJ(Dib.0));
		let _ = DeleteDC(Mem);
		Out
	}

}

pub fn capture_screen() -> Result<(Shot, Vec<Monitor>, Duration), String> {

	let Started = Instant::now();
	let Mons = monitors();
	if Mons.is_empty() {
		return Err("no monitor".to_string());
	}
	let _reveal = crate::glass::reveal_for_capture();
	let Screen = unsafe { GetDC(None) };
	if Screen.is_invalid() {
		return Err("GetDC".to_string());
	}
	let mut Shot = Shot::default();
	let mut Failure = None;
	for M in &Mons {
		match grab(Screen, M.rect) {
			Ok(F) => Shot.parts.push((M.rect, F)),
			Err(E) => {
				Failure = Some(E);
				break;
			}
		}
	}
	unsafe {
		ReleaseDC(None, Screen);
	}
	drop(_reveal);
	match Failure {
		Some(E) => Err(E),
		None => Ok((Shot, Mons, Started.elapsed())),
	}

}

pub fn capture_all() -> Result<Captured, String> {

	let (Shot, Monitors, Took) = capture_screen()?;
	let Windows = list_windows();
	Ok(Captured { shot: Shot, monitors: Monitors, windows: Windows, took: Took })

}

#[derive(Clone, Debug)]
pub struct Probe<'a> {
	pub visible: bool,
	pub minimized: bool,
	pub cloaked: bool,
	pub tool_window: bool,
	pub no_activate: bool,
	pub has_title: bool,
	pub class: &'a str,
	pub rect: Rect,
	pub is_cover: bool,
}

pub fn accept(P: &Probe) -> bool {

	if !P.visible || P.minimized || P.cloaked || P.is_cover {
		return false;
	}
	if matches!(P.class, "Progman" | "WorkerW") {
		return false;
	}
	if (P.tool_window || P.no_activate) && !P.has_title {
		return false;
	}
	P.rect.width() >= 8 && P.rect.height() >= 8

}

fn visible_bounds(Hwnd: HWND) -> Option<Rect> {
	unsafe {
		let mut R = RECT::default();
		if DwmGetWindowAttribute(Hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut R as *mut RECT as *mut c_void, size_of::<RECT>() as u32).is_err() && GetWindowRect(Hwnd, &mut R).is_err() {
			return None;
		}
		Some(Rect::new(R.left, R.top, R.right, R.bottom))
	}
}

unsafe extern "system" fn collect(Hwnd: HWND, Data: LPARAM) -> BOOL {

	let Out = unsafe { &mut *(Data.0 as *mut Vec<Win>) };
	unsafe {
		let mut Cloaked = 0u32;
		let _ = DwmGetWindowAttribute(Hwnd, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut c_void, size_of::<u32>() as u32);
		let mut Class = [0u16; 64];
		let N = GetClassNameW(Hwnd, &mut Class).max(0) as usize;
		let Class = String::from_utf16_lossy(&Class[..N]);
		let Ex = GetWindowLongW(Hwnd, GWL_EXSTYLE) as u32;
		let Some(rect) = visible_bounds(Hwnd) else { return BOOL(1) };
		let Probe = Probe {
			visible: IsWindowVisible(Hwnd).as_bool(),
			minimized: IsIconic(Hwnd).as_bool(),
			cloaked: Cloaked != 0,
			tool_window: Ex & WS_EX_TOOLWINDOW.0 != 0,
			no_activate: Ex & WS_EX_NOACTIVATE.0 != 0,
			has_title: { let mut T = [0u16; 2]; InternalGetWindowText(Hwnd, &mut T) > 0 },
			class: &Class,
			rect,
			is_cover: crate::desktop::cover::is_cover(Hwnd.0 as isize),
		};
		if accept(&Probe) {
			Out.push(Win { hwnd: Hwnd.0 as isize, rect });
		}
	}
	BOOL(1)

}

pub fn list_windows() -> Vec<Win> {

	let mut V: Vec<Win> = Vec::new();
	unsafe {
		let _ = EnumWindows(Some(collect), LPARAM(&mut V as *mut Vec<Win> as isize));
	}
	V

}

#[cfg(test)]
mod tests {
	use super::*;

	fn probe(Class: &str) -> Probe<'_> {
		Probe { visible: true, minimized: false, cloaked: false, tool_window: false, no_activate: false, has_title: true, class: Class, rect: Rect::new(0, 0, 800, 600), is_cover: false }
	}

	#[test]
	fn an_ordinary_window_is_picked() {
		assert!(accept(&probe("Notepad")));
	}

	#[test]
	fn hidden_minimized_cloaked_and_cover_windows_are_not() {

		let mut P = probe("Notepad");
		P.visible = false;
		assert!(!accept(&P));
		let mut P = probe("Notepad");
		P.minimized = true;
		assert!(!accept(&P));
		let mut P = probe("ApplicationFrameWindow");
		P.cloaked = true;
		assert!(!accept(&P), "a window on another virtual desktop");
		let mut P = probe("GPUI");
		P.is_cover = true;
		assert!(!accept(&P));

	}

	#[test]
	fn the_desktop_windows_are_not_picked() {

		assert!(!accept(&probe("Progman")));
		assert!(!accept(&probe("WorkerW")));

	}

	#[test]
	fn untitled_helper_windows_and_slivers_are_not_picked() {

		let mut P = probe("X");
		P.tool_window = true;
		P.has_title = false;
		assert!(!accept(&P));
		P.has_title = true;
		assert!(accept(&P), "a titled tool window is a real one (a palette)");
		let mut Q = probe("X");
		Q.no_activate = true;
		Q.has_title = false;
		assert!(!accept(&Q));
		let mut S = probe("X");
		S.rect = Rect::new(0, 0, 5, 600);
		assert!(!accept(&S));
		S.rect = Rect::new(0, 0, 8, 8);
		assert!(accept(&S));

	}

	#[test]
	fn the_monitors_have_a_scale_of_at_least_one() {
		for M in monitors() {
			assert!(M.scale >= 1.0 && !M.rect.is_empty());
		}
	}

	#[test]
	fn the_window_list_is_read_only_and_every_entry_is_a_real_rectangle() {
		for W in list_windows() {
			assert!(W.rect.width() >= 8 && W.rect.height() >= 8);
			assert_ne!(W.hwnd, 0);
		}
	}
}

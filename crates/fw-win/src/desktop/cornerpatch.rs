use std::sync::{Mutex, MutexGuard, Once};

use fw_core::desktop::geom::Rect;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DefWindowProcW, DestroyWindow, GW_HWNDPREV, GWL_EXSTYLE, GetClassNameW, GetWindow, GetWindowLongPtrW, HWND_TOP, IsWindowVisible, LWA_ALPHA, RegisterClassExW, SW_SHOWNOACTIVATE,
	SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, WINDOWPOS, WM_NCDESTROY, WM_SHOWWINDOW,
	WM_WINDOWPOSCHANGING, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("foldwick.CornerPatch");

#[derive(Clone, Copy)]
struct Patch {
	owner: isize,
	hwnd: isize,
	rect: Rect,
}

static PATCHES: Mutex<Vec<Patch>> = Mutex::new(Vec::new());

fn list() -> MutexGuard<'static, Vec<Patch>> {
	PATCHES.lock().unwrap_or_else(|P| P.into_inner())
}

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut _)
}

pub fn is_patch(Hwnd: isize) -> bool {
	list().iter().any(|P| P.hwnd == Hwnd)
}

pub fn of(Owner: isize) -> Vec<Rect> {
	list().iter().filter(|P| P.owner == Owner).map(|P| P.rect).collect()
}

unsafe extern "system" fn patch_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Key = Hwnd.0 as isize;
	match Msg {
		WM_NCDESTROY => list().retain(|P| P.hwnd != Key),
		WM_SHOWWINDOW => log::info!("corner patch: {Key:#x} {} (cause {})", if Wp.0 != 0 { "is shown" } else { "is hidden" }, Lp.0),
		WM_WINDOWPOSCHANGING => {
			let Pos = Lp.0 as *const WINDOWPOS;
			if let Some(Pos) = unsafe { Pos.as_ref() }
				&& Pos.flags.0 & SWP_HIDEWINDOW.0 != 0
			{
				log::info!("corner patch: {Key:#x} is being hidden by a position change (flags {:#x})", Pos.flags.0);
			}
		}
		_ => {}
	}
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

}

pub fn unchanged(Have: &[Rect], Want: &[Rect]) -> bool {
	Have == Want
}

pub fn set(Owner: isize, Rects: &[Rect]) {

	let Old: Vec<Patch> = list().iter().filter(|P| P.owner == Owner).copied().collect();
	let Shown = crate::window::exists(Owner) && super::cover::is_ours(Owner) && unsafe { IsWindowVisible(hwnd_of(Owner)) }.as_bool();
	let Want: &[Rect] = if Shown { Rects } else { &[] };
	if unchanged(&Old.iter().map(|P| P.rect).collect::<Vec<_>>(), Want) {
		return;
	}
	for P in &Old {
		let _ = unsafe { DestroyWindow(hwnd_of(P.hwnd)) };
	}
	for R in Want {
		if let Some(Hwnd) = create(Owner, *R) {
			list().push(Patch { owner: Owner, hwnd: Hwnd, rect: *R });
		}
	}
	log::debug!("corner patch: {Owner:#x} has {} patch(es)", of(Owner).len());

}

fn create(Owner: isize, R: Rect) -> Option<isize> {

	static CLASS_ONCE: Once = Once::new();
	unsafe {
		let Hinst = GetModuleHandleW(None).ok()?;
		CLASS_ONCE.call_once(|| {
			let Wc = WNDCLASSEXW {
				cbSize: size_of::<WNDCLASSEXW>() as u32,
				lpfnWndProc: Some(patch_proc),
				hInstance: Hinst.into(),
				lpszClassName: CLASS,
				hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
				..Default::default()
			};
			RegisterClassExW(&Wc);
		});
		let Ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
		let H = match CreateWindowExW(Ex, CLASS, w!(""), WS_POPUP, R.left, R.top, R.width().max(1), R.height().max(1), Some(hwnd_of(Owner)), None, Some(Hinst.into()), None) {
			Ok(H) => H,
			Err(E) => {
				log::warn!("corner patch: a patch for {Owner:#x} could not be made: {E}");
				return None;
			}
		};
		let _ = SetLayeredWindowAttributes(H, COLORREF(0), 255, LWA_ALPHA);
		crate::desktop_peek::track(H);
		let Above = GetWindow(hwnd_of(Owner), GW_HWNDPREV).ok().filter(|P| !P.0.is_null());
		let After = match Above {
			Some(P) if GetWindowLongPtrW(P, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 => P,
			_ => HWND_TOP,
		};
		let Key = H.0 as isize;
		if let Err(E) = SetWindowPos(H, Some(After), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER) {
			let mut Name = [0u16; 64];
			let N = GetClassNameW(After, &mut Name).max(0) as usize;
			log::warn!("corner patch: {Key:#x} could not be put under {:#x} ({}): {E}", After.0 as isize, String::from_utf16_lossy(&Name[..N]));
		}
		let _ = SetWindowPos(H, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
		if !IsWindowVisible(H).as_bool() {
			let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
			log::warn!("corner patch: {Key:#x} was not shown by its placement; asked again: {}", IsWindowVisible(H).as_bool());
		}
		Some(Key)
	}

}

#[cfg(test)]
mod tests {
	use super::{Rect, is_patch, of, unchanged};

	#[test]
	fn the_same_rectangles_in_the_same_order_are_left_alone() {

		let (a, B) = (Rect::new(0, 1439, 9, 1440), Rect::new(2551, 1439, 2560, 1440));
		assert!(unchanged(&[], &[]));
		assert!(unchanged(&[a, B], &[a, B]));
		assert!(!unchanged(&[a, B], &[a]), "a corner went (the radius is 0 now)");
		assert!(!unchanged(&[], &[a, B]), "the first time");
		assert!(!unchanged(&[a, B], &[a, Rect::new(2546, 1439, 2560, 1440)]), "another radius");

	}

	#[test]
	fn a_window_that_was_never_patched_is_no_patch_and_has_none() {

		assert!(!is_patch(0));
		assert!(!is_patch(0x1234));
		assert!(of(0x1234).is_empty());

	}
}

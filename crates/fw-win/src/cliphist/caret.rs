use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorKind {
	Caret,
	Field,
	Pointer,
	Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
	pub rect: (i32, i32, i32, i32),
	pub kind: AnchorKind,
}

pub fn place(Anchor: &Anchor, Size: (i32, i32), Work: (i32, i32, i32, i32)) -> (i32, i32) {

	let (Wl, Wt, Wr, Wb) = Work;
	let (W, H) = Size;
	let ClampX = |X: i32| X.min(Wr - W).max(Wl);
	if Anchor.kind == AnchorKind::Unknown {
		return (ClampX(Wl + (Wr - Wl - W) / 2), (Wt + (Wb - Wt - H) / 2).max(Wt));
	}
	let (L, T, _r, B) = Anchor.rect;
	let mut Y = B + 4i32;
	if Y + H > Wb {
		let Above = T - 4i32 - H;
		Y = if Above >= Wt { Above } else { Wb - H };
	}
	(ClampX(L), Y.max(Wt))

}

pub fn monitor_at(X: i32, Y: i32) -> Option<(f32, (i32, i32, i32, i32))> {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
	use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
	unsafe {
		let M = MonitorFromPoint(POINT { x: X, y: Y }, MONITOR_DEFAULTTONEAREST);
		let mut Mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
		if !GetMonitorInfoW(M, &mut Mi).as_bool() {
			return None;
		}
		let (mut Dx, mut Dy) = (96u32, 96u32);
		let Scale = if GetDpiForMonitor(M, MDT_EFFECTIVE_DPI, &mut Dx, &mut Dy).is_ok() && Dx > 0 { Dx as f32 / 96.0 } else { 1.0 };
		Some((Scale, (Mi.rcWork.left, Mi.rcWork.top, Mi.rcWork.right, Mi.rcWork.bottom)))
	}

}

pub fn find_anchor(Foreground: isize) -> Anchor {

	if let Some(Rect) = classic_caret(Foreground) {
		return Anchor { rect: Rect, kind: AnchorKind::Caret };
	}
	if let Some(Rect) = uia_field() {
		let ScreenSized = monitor_at((Rect.0 + Rect.2) / 2, (Rect.1 + Rect.3) / 2).is_some_and(|(_, Work)| covers_work_area(Rect, Work));
		if !ScreenSized {
			return Anchor { rect: Rect, kind: AnchorKind::Field };
		}
	}
	use windows::Win32::Foundation::POINT;
	let mut P = POINT::default();
	if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut P) }.is_ok() {
		return Anchor { rect: (P.x, P.y, P.x, P.y), kind: AnchorKind::Pointer };
	}
	Anchor { rect: (0, 0, 0, 0), kind: AnchorKind::Unknown }

}

fn covers_work_area(Rect: (i32, i32, i32, i32), Work: (i32, i32, i32, i32)) -> bool {

	let (W, H) = (i64::from(Rect.2 - Rect.0), i64::from(Rect.3 - Rect.1));
	let (Ww, Wh) = (i64::from(Work.2 - Work.0), i64::from(Work.3 - Work.1));
	Ww > 0 && Wh > 0 && W * 100 >= Ww * 98 && H * 100 >= Wh * 98

}

fn classic_caret(Foreground: isize) -> Option<(i32, i32, i32, i32)> {

	use windows::Win32::Foundation::{HWND, POINT};
	use windows::Win32::Graphics::Gdi::ClientToScreen;
	use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId};
	unsafe {
		let Tid = GetWindowThreadProcessId(HWND(Foreground as *mut _), None);
		if Tid == 0 {
			return None;
		}
		let mut Gti = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
		GetGUIThreadInfo(Tid, &mut Gti).ok()?;
		let R = Gti.rcCaret;
		if Gti.hwndCaret.0.is_null() || (R.right <= R.left && R.bottom <= R.top) {
			return None;
		}
		let mut Tl = POINT { x: R.left, y: R.top };
		let mut Br = POINT { x: R.right, y: R.bottom };
		if !ClientToScreen(Gti.hwndCaret, &mut Tl).as_bool() || !ClientToScreen(Gti.hwndCaret, &mut Br).as_bool() {
			return None;
		}
		Some((Tl.x, Tl.y, Br.x, Br.y))
	}

}

fn uia_field() -> Option<(i32, i32, i32, i32)> {

	let (Tx, Rx) = std::sync::mpsc::channel();
	std::thread::Builder::new()
		.name("fw-clipcaret".into())
		.spawn(move || {
			let _ = Tx.send(uia_focused_rect());
		})
		.ok()?;
	Rx.recv_timeout(Duration::from_millis(150u64)).ok().flatten()

}

fn uia_focused_rect() -> Option<(i32, i32, i32, i32)> {

	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
	use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation};
	unsafe {
		let Inited = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
		let Rect = (|| {
			let Auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
			let El = Auto.GetFocusedElement().ok()?;
			let R = El.CurrentBoundingRectangle().ok()?;
			(R.right > R.left && R.bottom > R.top).then_some((R.left, R.top, R.right, R.bottom))
		})();
		if Inited {
			CoUninitialize();
		}
		Rect
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	const WORK: (i32, i32, i32, i32) = (0, 0, 1920, 1040);
	const PANEL: (i32, i32) = (360, 480);

	fn caret(L: i32, T: i32, R: i32, B: i32) -> Anchor {
		Anchor { rect: (L, T, R, B), kind: AnchorKind::Caret }
	}

	#[test]
	fn below_the_caret_when_there_is_room() {
		assert_eq!(place(&caret(500, 300, 502, 320), PANEL, WORK), (500, 324));
	}

	#[test]
	fn flips_above_at_the_bottom() {
		assert_eq!(place(&caret(500, 980, 502, 1000), PANEL, WORK), (500, 980 - 4 - 480));
	}

	#[test]
	fn clamped_to_the_work_area_right_edge() {
		assert_eq!(place(&caret(1800, 300, 1802, 320), PANEL, WORK).0, 1920 - 360);
	}

	#[test]
	fn second_monitor_with_negative_origin() {

		let Work = (-1920, 0, 0, 1040);
		assert_eq!(place(&caret(-100, 300, -98, 320), PANEL, Work), (-360, 324));
		assert_eq!(place(&caret(-1900, 300, -1898, 320), PANEL, Work).0, -1900);
		assert_eq!(place(&caret(-2000, 300, -1998, 320), PANEL, Work).0, -1920, "an anchor left of the work area is pulled in");

	}

	#[test]
	fn a_screen_sized_focused_element_is_not_a_field() {

		assert!(covers_work_area((0, 0, 1920, 1080), WORK));
		assert!(covers_work_area((0, 0, 1920, 1040), WORK));
		assert!(!covers_work_area((300, 80, 1920, 1000), WORK));
		assert!(!covers_work_area((500, 300, 900, 330), WORK));
		assert!(covers_work_area((-1920, 0, 0, 1080), (-1920, 0, 0, 1040)));

	}

	#[test]
	fn pointer_fallback_centres_on_the_work_area_when_nothing_is_known() {

		let a = Anchor { rect: (0, 0, 0, 0), kind: AnchorKind::Unknown };
		assert_eq!(place(&a, PANEL, WORK), ((1920 - 360) / 2, (1040 - 480) / 2));

	}

	#[test]
	fn a_pointer_anchor_goes_just_under_the_pointer_and_never_off_the_top() {

		let a = Anchor { rect: (700, 500, 700, 500), kind: AnchorKind::Pointer };
		assert_eq!(place(&a, PANEL, WORK), (700, 504));
		let Tiny = (0, 0, 1920, 300);
		let B = Anchor { rect: (700, 100, 700, 100), kind: AnchorKind::Pointer };
		assert_eq!(place(&B, PANEL, Tiny).1, 0);

	}
}

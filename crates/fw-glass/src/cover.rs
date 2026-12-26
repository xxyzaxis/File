use std::collections::BTreeMap;
use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::GetWindowRgnBox;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
	EnumWindows, GWL_EXSTYLE, GWL_STYLE, GetForegroundWindow, GetLayeredWindowAttributes, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible,
	IsZoomed, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, WS_CAPTION, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
	WS_EX_TRANSPARENT,
};
use windows::core::BOOL;

use super::geom::{Rc, covered_by};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Look {
	pub style: u32,
	pub ex_style: u32,
	pub layered: Option<(u8, u32)>,
	pub has_region: bool,
	pub glass: bool,
}

fn is_app_window(L: &Look, Zoomed: bool) -> bool {

	let Captioned = L.style & WS_CAPTION.0 == WS_CAPTION.0;
	Zoomed || (Captioned && L.ex_style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0)

}

pub(super) fn is_solid(L: &Look, Zoomed: bool) -> bool {

	if L.has_region || L.glass || L.ex_style & WS_EX_TRANSPARENT.0 != 0 {
		return false;
	}
	if L.ex_style & WS_EX_LAYERED.0 != 0 {
		if !matches!(L.layered, Some((255, flags)) if flags == LWA_ALPHA.0) {
			return false;
		}
		if L.ex_style & WS_EX_NOREDIRECTIONBITMAP.0 != 0 {
			return is_app_window(L, Zoomed);
		}
		return true;
	}
	if L.ex_style & WS_EX_NOREDIRECTIONBITMAP.0 != 0 {
		return is_app_window(L, Zoomed);
	}
	true

}

pub(super) fn solid_parts(Frame: Rc, Square: bool, Radius: i32) -> Vec<Rc> {

	if Frame.is_empty() {
		return Vec::new();
	}
	if Square || Radius <= 0 || Frame.r - Frame.l <= 2 * Radius || Frame.b - Frame.t <= 2 * Radius {
		return vec![Frame];
	}
	vec![Rc::new(Frame.l + Radius, Frame.t, Frame.r - Radius, Frame.b), Rc::new(Frame.l, Frame.t + Radius, Frame.r, Frame.b - Radius)]

}

pub(super) fn corner_allowance(Dpi: u32) -> i32 {
	(8.0 * Dpi.max(96) as f32 / 96.0).ceil() as i32 + 1
}

fn rc_of(R: RECT) -> Rc {
	Rc::new(R.left, R.top, R.right, R.bottom)
}

unsafe fn is_cloaked(H: HWND) -> bool {

	let mut Cloaked = 0u32;
	DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut c_void, size_of::<u32>() as u32).is_ok() && Cloaked != 0

}

unsafe fn frame_of(H: HWND, WindowRect: RECT) -> Rc {

	let mut R = RECT::default();
	if DwmGetWindowAttribute(H, DWMWA_EXTENDED_FRAME_BOUNDS, &mut R as *mut RECT as *mut c_void, size_of::<RECT>() as u32).is_ok() {
		rc_of(R)
	} else {
		rc_of(WindowRect)
	}

}

unsafe fn look_of(H: HWND) -> Look {

	let ExStyle = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
	let Style = GetWindowLongPtrW(H, GWL_STYLE) as u32;
	let Layered = if ExStyle & WS_EX_LAYERED.0 != 0 {
		let (mut Alpha, mut Flags, mut Key) = (0u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0), windows::Win32::Foundation::COLORREF(0));
		GetLayeredWindowAttributes(H, Some(&mut Key), Some(&mut Alpha), Some(&mut Flags)).ok().map(|()| (Alpha, Flags.0))
	} else {
		None
	};
	let mut Rb = RECT::default();
	let HasRegion = GetWindowRgnBox(H, &mut Rb) != windows::Win32::Graphics::Gdi::GDI_REGION_TYPE(0);
	Look { style: Style, ex_style: ExStyle, layered: Layered, has_region: HasRegion, glass: super::crossproc::is_marked(H) }

}

struct Walk<'a> {
	mine: &'a [(isize, Rc)],
	above: Vec<Rc>,
	found: BTreeMap<isize, bool>,
}

unsafe extern "system" fn each(H: HWND, Lp: LPARAM) -> BOOL {

	let W = unsafe { &mut *(Lp.0 as *mut Walk) };
	let Key = H.0 as isize;
	if let Some((_, Target)) = W.mine.iter().find(|(K, _)| *K == Key) {
		W.found.insert(Key, covered_by(*Target, &W.above));
		return BOOL((W.found.len() < W.mine.len()) as i32);
	}
	unsafe {
		if !IsWindowVisible(H).as_bool() || IsIconic(H).as_bool() {
			return BOOL(1);
		}
		let mut Wr = RECT::default();
		if GetWindowRect(H, &mut Wr).is_err() {
			return BOOL(1);
		}
		let Outer = rc_of(Wr);
		if !W.mine.iter().any(|(_, T)| T.meets(&Outer)) {
			return BOOL(1);
		}
		let Zoomed = IsZoomed(H).as_bool();
		if is_cloaked(H) || !is_solid(&look_of(H), Zoomed) {
			return BOOL(1);
		}
		let Frame = frame_of(H, Wr);
		let Dpi = GetDpiForWindow(H);
		for Part in solid_parts(Frame, Zoomed, corner_allowance(Dpi)) {
			W.above.push(Part);
		}
	}
	BOOL(1)

}

pub(super) fn covered_windows(Mine: &[(isize, Rc)]) -> BTreeMap<isize, bool> {

	let mut Walk = Walk { mine: Mine, above: Vec::new(), found: BTreeMap::new() };
	if Mine.is_empty() {
		return Walk.found;
	}
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut Walk as *mut Walk as isize));
	}
	Walk.found

}

pub(super) struct Surveyed {
	pub class: String,
	pub pid: u32,
	pub style: u32,
	pub ex_style: u32,
	pub layered: Option<(u8, u32)>,
	pub has_region: bool,
	pub cloaked: bool,
	pub zoomed: bool,
	pub frame: Rc,
	pub counts: bool,
}

pub(super) fn survey(Target: Rc) -> Vec<Surveyed> {

	unsafe extern "system" fn each(H: HWND, Lp: LPARAM) -> BOOL {

		let (Target, Out) = unsafe { &mut *(Lp.0 as *mut (Rc, Vec<Surveyed>)) };
		unsafe {
			if !IsWindowVisible(H).as_bool() || IsIconic(H).as_bool() {
				return BOOL(1);
			}
			let mut Wr = RECT::default();
			if GetWindowRect(H, &mut Wr).is_err() || !Target.meets(&rc_of(Wr)) {
				return BOOL(1);
			}
			let mut Name = [0u16; 128];
			let N = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(H, &mut Name).max(0) as usize;
			let mut Pid = 0u32;
			windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(H, Some(&mut Pid));
			let Look = look_of(H);
			let Cloaked = is_cloaked(H);
			Out.push(Surveyed {
				class: String::from_utf16_lossy(&Name[..N]),
				pid: Pid,
				style: Look.style,
				ex_style: Look.ex_style,
				layered: Look.layered,
				has_region: Look.has_region,
				cloaked: Cloaked,
				zoomed: IsZoomed(H).as_bool(),
				frame: frame_of(H, Wr),
				counts: !Cloaked && is_solid(&Look, IsZoomed(H).as_bool()),
			});
		}
		BOOL(1)

	}
	let mut State = (Target, Vec::new());
	unsafe {
		let _ = EnumWindows(Some(each), LPARAM(&mut State as *mut (Rc, Vec<Surveyed>) as isize));
	}
	State.1

}

pub(super) fn window_rect(Hwnd: isize) -> Option<Rc> {

	if Hwnd == 0 {
		return None;
	}
	let mut R = RECT::default();
	unsafe { GetWindowRect(HWND(Hwnd as *mut c_void), &mut R) }.ok().map(|()| rc_of(R))

}

pub(super) fn foreground() -> isize {
	unsafe { GetForegroundWindow().0 as isize }
}

#[cfg(test)]
mod tests {
	use super::*;

	const PLAIN: Look = Look { style: 0, ex_style: 0, layered: None, has_region: false, glass: false };

	#[test]
	fn only_certainly_opaque_windows_count() {

		let Solid = |L: &Look| is_solid(L, false);
		assert!(Solid(&PLAIN), "an ordinary window");
		assert!(!Solid(&Look { has_region: true, ..PLAIN }), "a window with a region has holes");
		assert!(!Solid(&Look { ex_style: WS_EX_TRANSPARENT.0, ..PLAIN }), "click-through");
		assert!(!Solid(&Look { ex_style: WS_EX_NOREDIRECTIONBITMAP.0, ..PLAIN }), "drawn by DirectComposition: may be see-through anywhere");
		assert!(!Solid(&Look { ex_style: WS_EX_NOREDIRECTIONBITMAP.0 | WS_EX_LAYERED.0, layered: Some((0, LWA_ALPHA.0)), ..PLAIN }), "an invisible overlay");
		let Layered = |Layered| Look { ex_style: WS_EX_LAYERED.0, layered: Layered, ..PLAIN };
		assert!(Solid(&Layered(Some((255, LWA_ALPHA.0)))), "a layered window with alpha 255");
		assert!(!Solid(&Layered(Some((200, LWA_ALPHA.0)))), "a translucent one");
		assert!(!Solid(&Layered(Some((255, LWA_ALPHA.0 | 1)))), "one with a colour key");
		assert!(!Solid(&Layered(None)), "per-pixel alpha (UpdateLayeredWindow)");

	}

	#[test]
	fn a_layered_window_without_a_redirection_bitmap_counts_only_with_the_signs_of_an_application_window() {

		let Both = WS_EX_NOREDIRECTIONBITMAP.0 | WS_EX_LAYERED.0;
		let Ambiguous = |Style: u32, ExtraEx: u32| Look { style: Style, ex_style: Both | ExtraEx, layered: Some((255, LWA_ALPHA.0)), has_region: false, glass: false };
		let Caption = WS_CAPTION.0;
		assert!(is_solid(&Ambiguous(Caption, 0), false), "a browser, not maximised");
		assert!(is_solid(&Ambiguous(0, 0), true), "maximised counts whatever its styles say");
		assert!(!is_solid(&Ambiguous(0, 0), false), "no title bar, not maximised: an overlay");
		assert!(!is_solid(&Ambiguous(Caption, WS_EX_TOOLWINDOW.0), false), "a tool window");
		assert!(!is_solid(&Ambiguous(Caption, WS_EX_NOACTIVATE.0), false), "a window that never takes the focus");
		assert!(!is_solid(&Ambiguous(0x80000000, WS_EX_TOOLWINDOW.0), false), "a pop-up tool window");
		assert!(is_solid(&Look { style: 0, ex_style: WS_EX_LAYERED.0, layered: Some((255, LWA_ALPHA.0)), has_region: false, glass: false }, false));

	}

	#[test]
	fn an_application_window_without_a_redirection_bitmap_hides_what_is_under_it_and_an_overlay_does_not() {

		let Dcomp = |Style: u32, ExtraEx: u32| Look { style: Style, ex_style: WS_EX_NOREDIRECTIONBITMAP.0 | 0x100 | ExtraEx, layered: None, has_region: false, glass: false };
		assert!(is_solid(&Dcomp(0x17CF_0000, 0), true), "the maximised browser of the report");
		assert!(is_solid(&Dcomp(0x14CF_0000, 0), false), "a terminal or a browser window that is not maximised: it has a title bar");
		assert!(is_solid(&Dcomp(0x9400_0000, 0), true), "maximised counts whatever its styles say");
		assert!(!is_solid(&Dcomp(0x9400_0000, 0), false), "a full-screen pop-up with no title bar (an input host, an overlay)");
		assert!(!is_solid(&Dcomp(0x14CF_0000, WS_EX_TOOLWINDOW.0), false));
		assert!(!is_solid(&Dcomp(0x14CF_0000, WS_EX_NOACTIVATE.0), false));
		assert!(!is_solid(&Look { has_region: true, ..Dcomp(0x17CF_0000, 0) }, true));

	}

	#[test]
	fn a_glass_window_of_foldwick_never_hides_what_is_under_it() {

		let Glass = Look { style: 0x14CF_0000, ex_style: WS_EX_NOREDIRECTIONBITMAP.0 | 0x100, layered: None, has_region: false, glass: true };
		assert!(!is_solid(&Glass, false));
		assert!(!is_solid(&Glass, true), "maximised too");
		assert!(!is_solid(&Look { glass: true, ..PLAIN }, false));
		assert!(is_solid(&Look { glass: false, ..Glass }, false), "the same window without the mark is an application window");

	}

	#[test]
	fn rounded_corners_are_not_counted_as_covered() {

		let Frame = Rc::new(100, 100, 500, 400);
		let Parts = solid_parts(Frame, false, 9);
		assert!(!covered_by(Rc::new(100, 100, 500, 400), &Parts), "the corners are open");
		assert!(covered_by(Rc::new(110, 110, 490, 390), &Parts), "a glass inside, clear of the corners, is hidden");
		assert!(covered_by(Rc::new(100, 150, 120, 200), &Parts), "the left edge, away from the corners, is hidden");
		assert!(covered_by(Rc::new(100, 100, 500, 400), &solid_parts(Frame, true, 9)), "a maximised window is square");
		assert!(solid_parts(Rc::new(0, 0, 0, 10), false, 9).is_empty());
		assert_eq!(solid_parts(Rc::new(0, 0, 10, 10), false, 9), vec![Rc::new(0, 0, 10, 10)]);
		assert_eq!(corner_allowance(96), 9);
		assert_eq!(corner_allowance(192), 17);
		assert_eq!(corner_allowance(0), 9, "a DPI that is not known is 96");

	}

	#[test]
	fn the_usual_stacks() {

		let Glass = Rc::new(200, 100, 1000, 700);
		let Browser = solid_parts(Rc::new(0, 0, 2560, 1400), true, 9);
		assert!(covered_by(Glass, &Browser));
		let Small = solid_parts(Rc::new(0, 0, 900, 800), false, 9);
		assert!(!covered_by(Glass, &Small));
		let Left = solid_parts(Rc::new(0, 0, 640, 800), false, 9);
		let Right = solid_parts(Rc::new(640, 0, 1280, 800), false, 9);
		let Both: Vec<Rc> = Left.into_iter().chain(Right).collect();
		assert!(covered_by(Rc::new(200, 100, 1000, 700), &Both), "the seam between them is clear of both windows' corners");
		assert!(!covered_by(Rc::new(200, 0, 1000, 100), &Both), "at the top the rounded corners of the two windows leave a notch open");

	}

	#[test]
	fn a_handle_that_is_no_window_is_not_in_the_answer() {

		let A = covered_windows(&[(0x7fff_fff0, Rc::new(0, 0, 10, 10))]);
		assert!(A.is_empty());
		assert!(covered_windows(&[]).is_empty());
		let _ = foreground();

	}
}

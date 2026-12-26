use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, Once};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IsWindowVisible, LWA_ALPHA,
	LoadCursorW, RegisterClassExW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
	SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEACTIVATE, WM_NCDESTROY,
	WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
	WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::island;
use super::layout::{DockEdge, Rect, edge_axes};
use super::panel::{any_button_down, cursor};

const CLASS: PCWSTR = w!("foldwick.DockGap");

pub fn between(Glass: &[Rect], Edge: DockEdge) -> Vec<Rect> {

	let mut Along: Vec<Rect> = Glass.iter().map(|G| edge_axes(*G, Edge)).collect();
	Along.sort_by_key(|R| R.left);
	Along
		.windows(2)
		.map(|Pair| Rect::new(Pair[0].right, Pair[0].top.max(Pair[1].top), Pair[1].left, Pair[0].bottom.min(Pair[1].bottom)))
		.filter(|R| R.width() > 0 && R.height() > 0)
		.map(|R| edge_axes(R, Edge))
		.collect()

}

pub fn under(Glass: &[Rect], Area: Rect, Edge: DockEdge) -> Option<Rect> {

	let Along: Vec<Rect> = Glass.iter().map(|G| edge_axes(*G, Edge)).collect();
	let (First, Last) = (Along.iter().map(|R| R.left).min()?, Along.iter().map(|R| R.right).max()?);
	let Top = Along.iter().map(|R| R.bottom).min()?;
	let Strip = Rect::new(First, Top, Last, edge_axes(Area, Edge).bottom);
	(Strip.width() > 0 && Strip.height() > 0).then(|| edge_axes(Strip, Edge))

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
	pub mon: u32,
	pub slot: usize,
	pub rect: Rect,
	pub behind: isize,
}

#[derive(Clone, Copy)]
struct Win {
	hwnd: isize,
	gap: Gap,
}

static WINDOWS: Mutex<Vec<Win>> = Mutex::new(Vec::new());

type Handler = Box<dyn Fn(u32, i32, i32) + Send>;

static ON_RIGHT_CLICK: Mutex<Option<Handler>> = Mutex::new(None);

fn list() -> MutexGuard<'static, Vec<Win>> {
	WINDOWS.lock().unwrap_or_else(|P| P.into_inner())
}

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut _)
}

pub fn on_right_click(Handler: impl Fn(u32, i32, i32) + Send + 'static) {
	*ON_RIGHT_CLICK.lock().unwrap_or_else(|P| P.into_inner()) = Some(Box::new(Handler));
}

pub fn clear_right_click() {
	*ON_RIGHT_CLICK.lock().unwrap_or_else(|P| P.into_inner()) = None;
}

pub fn sync(Want: &[Gap]) {

	let Have: Vec<Win> = list().clone();
	for W in Have.iter().filter(|W| !Want.iter().any(|G| (G.mon, G.slot) == (W.gap.mon, W.gap.slot))) {
		let _ = unsafe { DestroyWindow(hwnd_of(W.hwnd)) };
	}
	for &Gap in Want {
		match Have.iter().find(|W| (W.gap.mon, W.gap.slot) == (Gap.mon, Gap.slot)) {
			Some(W) => {
				let Moved = W.gap.rect != Gap.rect;
				let InFront = Gap.behind != 0 && island::is_above(W.hwnd, Gap.behind);
				if Moved || InFront {
					place(W.hwnd, Gap, Moved, InFront);
				}
				if let Some(Kept) = list().iter_mut().find(|K| K.hwnd == W.hwnd) {
					Kept.gap = Gap;
				}
			}
			None => {
				if let Some(Hwnd) = create(Gap) {
					list().push(Win { hwnd: Hwnd, gap: Gap });
					log::info!("dock gaps: a window for gap {} of dock {}", Gap.slot, Gap.mon);
				}
			}
		}
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
	Free,
	Wait,
	Ours,
	Through,
}

pub fn hold_next(Was: Hold, Down: bool, PressedHere: bool, OverGap: bool) -> Hold {
	match Was {
		_ if !Down => Hold::Free,
		Hold::Through => Hold::Through,
		_ if PressedHere => Hold::Ours,
		Hold::Ours => Hold::Ours,
		Hold::Free if OverGap => Hold::Wait,
		Hold::Free | Hold::Wait => Hold::Through,
	}
}

static HOLD: Mutex<Hold> = Mutex::new(Hold::Free);

static PRESSED_HERE: AtomicBool = AtomicBool::new(false);

pub fn follow_buttons() {

	let Down = any_button_down();
	if !Down {
		PRESSED_HERE.store(false, Ordering::Relaxed);
	}
	let Was = *HOLD.lock().unwrap_or_else(|P| P.into_inner());
	if !Down && Was == Hold::Free {
		return;
	}
	let OverGap = Was == Hold::Free && cursor().is_some_and(|(X, Y)| list().iter().any(|W| W.gap.rect.contains(X, Y)));
	let Now = hold_next(Was, Down, PRESSED_HERE.load(Ordering::Relaxed), OverGap);
	*HOLD.lock().unwrap_or_else(|P| P.into_inner()) = Now;
	if (Now == Hold::Through) != (Was == Hold::Through) {
		let Have: Vec<Win> = list().clone();
		for W in Have {
			set_through(W.hwnd, Now == Hold::Through);
		}
	}

}

fn set_through(Hwnd: isize, through: bool) {

	let Bit = WS_EX_TRANSPARENT.0 as isize;
	unsafe {
		let Ex = GetWindowLongPtrW(hwnd_of(Hwnd), GWL_EXSTYLE);
		let Want = if through { Ex | Bit } else { Ex & !Bit };
		if Want != Ex {
			SetWindowLongPtrW(hwnd_of(Hwnd), GWL_EXSTYLE, Want);
		}
	}

}

pub fn clear() {
	sync(&[]);
}

fn place(Hwnd: isize, Gap: Gap, Moved: bool, Lower: bool) {

	let mut Flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
	if !Moved {
		Flags |= SWP_NOMOVE | SWP_NOSIZE;
	}
	if !Lower {
		Flags |= SWP_NOZORDER;
	}
	let After = if Gap.behind != 0 && crate::window::exists(Gap.behind) { hwnd_of(Gap.behind) } else { HWND_TOPMOST };
	let R = Gap.rect;
	let _ = unsafe { SetWindowPos(hwnd_of(Hwnd), Some(After), R.left, R.top, R.width(), R.height(), Flags) };

}

fn create(Gap: Gap) -> Option<isize> {

	static CLASS_ONCE: Once = Once::new();
	let R = Gap.rect;
	unsafe {
		let Hinst = GetModuleHandleW(None).ok()?;
		CLASS_ONCE.call_once(|| {
			let Wc = WNDCLASSEXW {
				cbSize: size_of::<WNDCLASSEXW>() as u32,
				lpfnWndProc: Some(gap_proc),
				hInstance: Hinst.into(),
				lpszClassName: CLASS,
				hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
				hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
				..Default::default()
			};
			RegisterClassExW(&Wc);
		});
		let Ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
		let H = match CreateWindowExW(Ex, CLASS, w!(""), WS_POPUP, R.left, R.top, R.width(), R.height(), None, None, Some(Hinst.into()), None) {
			Ok(H) => H,
			Err(E) => {
				log::warn!("dock gaps: a window could not be made: {E}");
				return None;
			}
		};
		let _ = SetLayeredWindowAttributes(H, COLORREF(0), 1u8, LWA_ALPHA);
		crate::desktop_peek::track(H);
		let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
		if !IsWindowVisible(H).as_bool() {
			log::warn!("dock gaps: a window was not shown");
		}
		place(H.0 as isize, Gap, false, true);
		if *HOLD.lock().unwrap_or_else(|P| P.into_inner()) == Hold::Through {
			set_through(H.0 as isize, true);
		}
		Some(H.0 as isize)
	}

}

fn screen_point(Lparam: isize, rect: Rect) -> (i32, i32) {

	let X = (Lparam & 0xFFFF) as u16 as i16 as i32;
	let Y = ((Lparam >> 16) & 0xFFFF) as u16 as i16 as i32;
	(rect.left + X, rect.top + Y)

}

unsafe extern "system" fn gap_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Key = Hwnd.0 as isize;
	match Msg {
		WM_MOUSEACTIVATE => return LRESULT(3isize),
		WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN => PRESSED_HERE.store(true, Ordering::Relaxed),
		WM_RBUTTONUP => {
			let Gap = list().iter().find(|W| W.hwnd == Key).map(|W| W.gap);
			if let Some(Gap) = Gap
				&& let Some(Handler) = ON_RIGHT_CLICK.lock().unwrap_or_else(|P| P.into_inner()).as_ref()
			{
				let (X, Y) = screen_point(Lp.0, Gap.rect);
				Handler(Gap.mon, X, Y);
			}
			return LRESULT(0);
		}
		WM_NCDESTROY => list().retain(|W| W.hwnd != Key),
		_ => {}
	}
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

}

#[cfg(test)]
mod tests {
	use super::super::layout::{MARGIN_BOTTOM, MIDDLE_HEIGHT, SIDE_HEIGHT, Widths, islands_with, px};
	use super::*;

	const FULL_HD: Rect = Rect::new(0, 0, 1920, 1080);

	#[test]
	fn a_gap_lies_between_two_neighbours_and_is_as_high_as_the_lower_one() {

		let Left = Rect::new(12, 1028, 342, 1076);
		let Middle = Rect::new(660, 1004, 1260, 1076);
		let Right = Rect::new(1628, 1028, 1908, 1076);
		let Gaps = between(&[Left, Middle, Right], DockEdge::Bottom);
		assert_eq!(Gaps, [Rect::new(342, 1028, 660, 1076), Rect::new(1260, 1028, 1628, 1076)]);
		assert_eq!(between(&[Right, Left, Middle], DockEdge::Bottom), Gaps);

	}

	#[test]
	fn a_tall_side_island_that_is_lowered_makes_its_gap_as_low() {

		let Left = Rect::new(12, 1028, 342, 1076);
		let Middle = Rect::new(660, 1004, 1260, 1076);
		assert_eq!(between(&[Left, Middle], DockEdge::Bottom), [Rect::new(342, 1028, 660, 1076)]);
		let Full = Rect::new(12, 1004, 342, 1076);
		assert_eq!(between(&[Full, Middle], DockEdge::Bottom), [Rect::new(342, 1004, 660, 1076)]);

	}

	#[test]
	fn islands_that_touch_or_stand_alone_have_no_gap() {

		let a = Rect::new(0, 1000, 500, 1076);
		assert!(between(&[], DockEdge::Bottom).is_empty());
		assert!(between(&[a], DockEdge::Bottom).is_empty());
		assert!(between(&[a, Rect::new(500, 1000, 900, 1076)], DockEdge::Bottom).is_empty(), "touching");
		assert!(between(&[a, Rect::new(480, 1000, 900, 1076)], DockEdge::Bottom).is_empty(), "overlapping");
		assert!(between(&[a, Rect::new(600, 900, 900, 1000)], DockEdge::Bottom).is_empty(), "nothing both cover");

	}

	#[test]
	fn on_the_right_edge_the_gaps_lie_between_the_islands_from_top_to_bottom() {

		let Top = Rect::new(1868, 12, 1916, 300);
		let Middle = Rect::new(1844, 400, 1916, 700);
		let Bottom = Rect::new(1868, 800, 1916, 1068);
		assert_eq!(
			between(&[Top, Middle, Bottom], DockEdge::Right),
			[Rect::new(1868, 300, 1916, 400), Rect::new(1868, 700, 1916, 800)]
		);

	}

	#[test]
	fn the_gaps_of_a_real_layout_touch_the_islands_and_cover_none_of_them() {

		let Widths = Widths { left: 330.0, middle: 600.0, right: 280.0 };
		for Unit in [0.85, 1.0, 1.25, 1.5, 2.0] {
			for Side in [SIDE_HEIGHT, MIDDLE_HEIGHT] {
				let I = islands_with(FULL_HD, Unit, Widths, Side);
				let Gaps = between(&[I.left, I.middle, I.right], DockEdge::Bottom);
				assert_eq!(Gaps.len(), 2, "{Unit} {Side}");
				assert_eq!((Gaps[0].left, Gaps[0].right), (I.left.right, I.middle.left), "{Unit} {Side}");
				assert_eq!((Gaps[1].left, Gaps[1].right), (I.middle.right, I.right.left), "{Unit} {Side}");
				for G in &Gaps {
					assert_eq!((G.top, G.bottom), (I.left.top.max(I.middle.top), I.left.bottom.min(I.middle.bottom)), "{Unit} {Side}");
				}
			}
		}

	}

	#[test]
	fn the_strip_under_the_dock_runs_from_the_first_glass_to_the_last_and_down_to_the_edge() {

		let Left = Rect::new(12, 1028, 342, 1076);
		let Middle = Rect::new(660, 1004, 1260, 1076);
		let Right = Rect::new(1628, 1028, 1908, 1076);
		assert_eq!(under(&[Left, Middle, Right], FULL_HD, DockEdge::Bottom), Some(Rect::new(12, 1076, 1908, 1080)));
		assert_eq!(under(&[Right, Left, Middle], FULL_HD, DockEdge::Bottom), Some(Rect::new(12, 1076, 1908, 1080)), "in any order");
		assert_eq!(under(&[Middle], FULL_HD, DockEdge::Bottom), Some(Rect::new(660, 1076, 1260, 1080)));
		let (Top, Mid, Bottom) = (Rect::new(1868, 12, 1916, 300), Rect::new(1844, 400, 1916, 700), Rect::new(1868, 800, 1916, 1068));
		assert_eq!(under(&[Top, Mid, Bottom], FULL_HD, DockEdge::Right), Some(Rect::new(1916, 12, 1920, 1068)));

	}

	#[test]
	fn the_strip_stops_at_the_taskbar_and_is_not_there_without_room() {

		let Work = Rect::new(0, 0, 1920, 1032);
		let (Left, Middle) = (Rect::new(12, 980, 342, 1028), Rect::new(660, 956, 1260, 1028));
		assert_eq!(under(&[Left, Middle], Work, DockEdge::Bottom), Some(Rect::new(12, 1028, 1260, 1032)));
		assert_eq!(under(&[], FULL_HD, DockEdge::Bottom), None);
		assert_eq!(under(&[Rect::new(12, 1032, 342, 1080)], FULL_HD, DockEdge::Bottom), None, "the glass reaches the edge");
		assert_eq!(under(&[Rect::new(12, 1040, 342, 1088)], FULL_HD, DockEdge::Bottom), None, "the glass is past the edge");

	}

	#[test]
	fn the_strip_of_a_real_layout_closes_the_room_under_the_islands_and_the_gaps() {

		let Widths = Widths { left: 330.0, middle: 600.0, right: 280.0 };
		for Unit in [0.85, 1.0, 1.25, 1.5, 2.0] {
			for Side in [SIDE_HEIGHT, MIDDLE_HEIGHT] {
				let I = islands_with(FULL_HD, Unit, Widths, Side);
				let Glass = [I.left, I.middle, I.right];
				let Strip = under(&Glass, FULL_HD, DockEdge::Bottom).expect("a strip");
				assert_eq!(Strip, Rect::new(I.left.left, I.middle.bottom, I.right.right, FULL_HD.bottom), "{Unit} {Side}");
				assert_eq!(Strip.height(), px(MARGIN_BOTTOM, Unit), "{Unit} {Side}");
				for G in between(&Glass, DockEdge::Bottom) {
					assert_eq!(G.bottom, Strip.top, "nothing is left open between a gap and the strip: {Unit} {Side}");
				}
			}
		}

	}

	#[test]
	fn a_button_held_from_elsewhere_lets_the_pointer_through_and_one_pressed_on_a_gap_does_not() {

		use Hold::*;
		assert_eq!(hold_next(Free, true, false, false), Through);
		assert_eq!(hold_next(Through, true, false, true), Through);
		assert_eq!(hold_next(Through, false, false, true), Free);
		assert_eq!(hold_next(Free, true, true, true), Ours);
		assert_eq!(hold_next(Ours, true, true, false), Ours);
		assert_eq!(hold_next(Ours, false, false, false), Free);
		assert_eq!(hold_next(Free, true, false, true), Wait);
		assert_eq!(hold_next(Wait, true, true, true), Ours);
		assert_eq!(hold_next(Wait, true, false, true), Through);
		assert_eq!(hold_next(Wait, false, false, true), Free);
		assert_eq!(hold_next(Free, false, false, true), Free);

	}

	#[test]
	fn a_click_is_told_in_screen_coordinates() {

		let rect = Rect::new(342, 1028, 660, 1076);
		let Lparam = |X: i16, Y: i16| ((Y as u16 as isize) << 16) | (X as u16 as isize);
		assert_eq!(screen_point(Lparam(0, 0), rect), (342, 1028));
		assert_eq!(screen_point(Lparam(100, 20), rect), (442, 1048));
		assert_eq!(screen_point(Lparam(5, 7), Rect::new(-2000, -300, -1800, -252)), (-1995, -293));
		assert_eq!(screen_point(Lparam(-3, -2), rect), (339, 1026));

	}

	#[test]
	#[ignore = "makes real windows near the top left corner of the screen it runs on; run by hand"]
	fn a_gap_window_takes_the_pointer_behind_its_island_and_tells_a_right_click() {

		use windows::Win32::Foundation::{POINT, RECT};
		use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindow, SendMessageW, WINDOW_STYLE, WS_VISIBLE, WindowFromPoint};

		static HEARD: Mutex<Option<(u32, i32, i32)>> = Mutex::new(None);
		let At = |X: i32, Y: i32| unsafe { WindowFromPoint(POINT { x: X, y: Y }) }.0 as isize;

		const SS_NOTIFY: WINDOW_STYLE = WINDOW_STYLE(0x0100);
		let Ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
		let Island = unsafe { CreateWindowExW(Ex, w!("STATIC"), w!(""), WS_POPUP | WS_VISIBLE | SS_NOTIFY, 140, 60, 100, 40, None, None, None, None) }.expect("the island").0 as isize;

		on_right_click(|Mon, X, Y| *HEARD.lock().unwrap() = Some((Mon, X, Y)));
		let rect = Rect::new(60, 60, 200, 100);
		sync(&[Gap { mon: 7, slot: 0, rect, behind: Island }]);
		let Hwnd = list().first().expect("a gap window").hwnd;
		assert_eq!(list().len(), 1);

		assert!(super::island::is_above(Island, Hwnd), "the gap stands behind the island");
		assert_eq!(At(80, 80), Hwnd, "the gap takes the pointer where nothing of ours is in front of it");
		assert_eq!(At(170, 80), Island, "the island takes it where it lies over the gap");

		unsafe { SendMessageW(hwnd_of(Hwnd), WM_RBUTTONUP, None, Some(LPARAM((5 << 16) | 10))) };
		assert_eq!(HEARD.lock().unwrap().take(), Some((7, 70, 65)));

		let Moved = Rect::new(60, 110, 200, 150);
		sync(&[Gap { mon: 7, slot: 0, rect: Moved, behind: Island }]);
		assert_eq!(list().first().map(|w| (w.hwnd, w.gap.rect)), Some((Hwnd, Moved)));
		let mut R = RECT::default();
		unsafe { GetWindowRect(hwnd_of(Hwnd), &mut R) }.expect("the window's place");
		assert_eq!((R.left, R.top, R.right, R.bottom), (60, 110, 200, 150));
		assert_eq!(At(80, 130), Hwnd);

		set_through(Hwnd, true);
		assert_ne!(At(80, 130), Hwnd, "a gap that lets the pointer through is not the window under it");
		set_through(Hwnd, false);
		assert_eq!(At(80, 130), Hwnd);

		clear();
		clear_right_click();
		assert!(list().is_empty());
		assert!(!unsafe { IsWindow(Some(hwnd_of(Hwnd))) }.as_bool());
		let _ = unsafe { DestroyWindow(hwnd_of(Island)) };

	}
}

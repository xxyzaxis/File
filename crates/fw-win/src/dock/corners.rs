use std::sync::{Mutex, MutexGuard, Once};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DefWindowProcW, DestroyWindow, IDC_ARROW, IsWindowVisible, LWA_ALPHA, LoadCursorW, RegisterClassExW, SW_SHOWNOACTIVATE,
	SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCDESTROY, WNDCLASSEXW, WS_EX_LAYERED,
	WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::layout::{DockEdge, Rect, edge_axes, px};

pub const ZONE: f32 = 6.0;

const CLASS: PCWSTR = w!("foldwick.DockCorner");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
	Start,
	Desktop,
}

pub fn wanted(TaskbarHidden: bool, Fullscreen: bool) -> bool {
	TaskbarHidden && !Fullscreen
}

pub fn zone(Monitor: Rect, Scale: f32, Corner: Corner) -> Rect {

	let S = px(ZONE, Scale).max(2);
	let X = match Corner {
		Corner::Start => Monitor.left,
		Corner::Desktop => Monitor.right - S,
	};
	Rect::from_xywh(X, Monitor.bottom - S, S, S)

}

pub fn beside_strip(Glass: Rect, Monitor: Rect, Edge: DockEdge) -> Option<Rect> {

	let (Glass, Monitor) = (edge_axes(Glass, Edge), edge_axes(Monitor, Edge));
	let Room = Rect::new(Glass.right, Glass.top, Monitor.right, Monitor.bottom);
	(Room.width() > 0 && Room.height() > 0).then(|| edge_axes(Room, Edge))

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Want {
	pub mon: u32,
	pub monitor: Rect,
	pub scale: f32,
	pub strip: Option<Rect>,
}

#[derive(Clone, Copy)]
struct Win {
	mon: u32,
	corner: Corner,
	hwnd: isize,
	rect: Rect,
	pressed: bool,
}

static WINDOWS: Mutex<Vec<Win>> = Mutex::new(Vec::new());

type Handler = Box<dyn Fn(u32, Corner) + Send>;

static ON_CLICK: Mutex<Option<Handler>> = Mutex::new(None);

fn list() -> MutexGuard<'static, Vec<Win>> {
	WINDOWS.lock().unwrap_or_else(|P| P.into_inner())
}

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut _)
}

pub fn on_click(Handler: impl Fn(u32, Corner) + Send + 'static) {
	*ON_CLICK.lock().unwrap_or_else(|P| P.into_inner()) = Some(Box::new(Handler));
}

pub fn hit(Mon: u32, Corner: Corner, X: i32, Y: i32) -> bool {
	list().iter().any(|W| W.mon == Mon && W.corner == Corner && W.rect.contains(X, Y))
}

pub fn sync(Want: &[Want]) {

	let Target: Vec<(u32, Corner, Rect)> = Want
		.iter()
		.flat_map(|W| {
			let Square = |C| zone(W.monitor, W.scale, C);
			[(W.mon, Corner::Start, Square(Corner::Start)), (W.mon, Corner::Desktop, W.strip.unwrap_or_else(|| Square(Corner::Desktop)))]
		})
		.collect();
	let Have: Vec<Win> = list().clone();
	for &(Mon, Corner, R) in &Target {
		if let Some(W) = Have.iter().find(|W| (W.mon, W.corner) == (Mon, Corner) && W.rect != R) {
			if unsafe { SetWindowPos(hwnd_of(W.hwnd), None, R.left, R.top, R.width(), R.height(), SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER) }.is_ok()
				&& let Some(Moved) = list().iter_mut().find(|M| M.hwnd == W.hwnd)
			{
				Moved.rect = R;
			}
		}
	}
	let Gone: Vec<Win> = Have.iter().filter(|W| !Target.iter().any(|T| (T.0, T.1) == (W.mon, W.corner))).copied().collect();
	let New: Vec<(u32, Corner, Rect)> = Target.iter().filter(|T| !Have.iter().any(|W| (W.mon, W.corner) == (T.0, T.1))).copied().collect();
	if Gone.is_empty() && New.is_empty() {
		return;
	}
	for W in &Gone {
		let _ = unsafe { DestroyWindow(hwnd_of(W.hwnd)) };
	}
	for (Mon, Corner, rect) in New {
		if let Some(Hwnd) = create(rect) {
			list().push(Win { mon: Mon, corner: Corner, hwnd: Hwnd, rect, pressed: false });
		}
	}
	log::info!("dock corners: {} window(s)", list().len());

}

pub fn stay_above(Band: isize) {

	use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDPREV, GetWindow, HWND_TOPMOST};
	let Corners: Vec<isize> = list().iter().map(|W| W.hwnd).collect();
	for Corner in Corners {
		if !super::island::is_above(Band, Corner) {
			continue;
		}
		unsafe {
			let After = GetWindow(hwnd_of(Band), GW_HWNDPREV).ok().filter(|H| !H.0.is_null()).unwrap_or(HWND_TOPMOST);
			let _ = SetWindowPos(hwnd_of(Corner), Some(After), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
		}
	}

}

pub fn clear() {
	sync(&[]);
}

fn create(R: Rect) -> Option<isize> {

	static CLASS_ONCE: Once = Once::new();
	unsafe {
		let Hinst = GetModuleHandleW(None).ok()?;
		CLASS_ONCE.call_once(|| {
			let Wc = WNDCLASSEXW {
				cbSize: size_of::<WNDCLASSEXW>() as u32,
				lpfnWndProc: Some(corner_proc),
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
				log::warn!("dock corners: a window could not be made: {E}");
				return None;
			}
		};
		let _ = SetLayeredWindowAttributes(H, COLORREF(0), 1u8, LWA_ALPHA);
		crate::desktop_peek::track(H);
		let _ = ShowWindow(H, SW_SHOWNOACTIVATE);
		if !IsWindowVisible(H).as_bool() {
			log::warn!("dock corners: a window was not shown");
		}
		Some(H.0 as isize)
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pointer {
	Down,
	Up,
	Left,
	Hover,
}

fn after(Pressed: bool, What: Pointer) -> (bool, bool) {
	match What {
		Pointer::Down => (true, false),
		Pointer::Up => (false, Pressed),
		Pointer::Left | Pointer::Hover => (false, false),
	}
}

fn pointer(Hwnd: isize, What: Pointer) -> Option<(Win, bool)> {
	list().iter_mut().find(|W| W.hwnd == Hwnd).map(|W| {
		let (Pressed, Click) = after(W.pressed, What);
		W.pressed = Pressed;
		(*W, Click)
	})
}

unsafe extern "system" fn corner_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Key = Hwnd.0 as isize;
	match Msg {
		WM_MOUSEACTIVATE => return LRESULT(3isize),
		WM_LBUTTONDOWN => {
			if let Some((W, _)) = pointer(Key, Pointer::Down) {
				log::info!("dock corners: pressed {:?} on monitor {}", W.corner, W.mon);
				let mut Leave = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: Hwnd, dwHoverTime: 0 };
				if let Err(E) = unsafe { TrackMouseEvent(&mut Leave) } {
					log::warn!("dock corners: the pointer's leaving is not told: {E}");
				}
			}
			return LRESULT(0);
		}
		WM_LBUTTONUP => {
			if let Some((W, true)) = pointer(Key, Pointer::Up)
				&& let Some(Handler) = ON_CLICK.lock().unwrap_or_else(|P| P.into_inner()).as_ref()
			{
				Handler(W.mon, W.corner);
			}
			return LRESULT(0);
		}
		WM_MOUSELEAVE => {
			pointer(Key, Pointer::Left);
			return LRESULT(0);
		}
		WM_MOUSEMOVE if Wp.0 & 0x0001usize == 0 => {
			pointer(Key, Pointer::Hover);
		}
		WM_NCDESTROY => list().retain(|W| W.hwnd != Key),
		_ => {}
	}
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

}

#[cfg(test)]
mod tests {
	use super::super::layout::{SIDE_HEIGHT, Widths, islands_with};
	use super::*;

	const FULL_HD: Rect = Rect::new(0, 0, 1920, 1080);

	#[test]
	fn corners_only_with_the_taskbar_hidden_and_nothing_full_screen() {

		assert!(wanted(true, false));
		assert!(!wanted(true, true));
		assert!(!wanted(false, false));
		assert!(!wanted(false, true));

	}

	#[test]
	fn each_square_lies_flush_in_its_corner() {

		assert_eq!(zone(FULL_HD, 1.0, Corner::Start), Rect::new(0, 1074, 6, 1080));
		assert_eq!(zone(FULL_HD, 1.0, Corner::Desktop), Rect::new(1914, 1074, 1920, 1080));
		assert_eq!(zone(FULL_HD, 1.5, Corner::Start), Rect::new(0, 1071, 9, 1080));
		assert_eq!(zone(FULL_HD, 1.5, Corner::Desktop), Rect::new(1911, 1071, 1920, 1080));
		let M = Rect::new(-2560, -360, 0, 1080);
		assert_eq!(zone(M, 2.0, Corner::Start), Rect::new(-2560, 1068, -2548, 1080));
		assert_eq!(zone(M, 2.0, Corner::Desktop), Rect::new(-12, 1068, 0, 1080));
		assert_eq!(zone(FULL_HD, 0.1, Corner::Start).width(), 2);
		assert!(zone(FULL_HD, 1.0, Corner::Start).contains(0, 1079));
		assert!(zone(FULL_HD, 1.0, Corner::Desktop).contains(1919, 1079));

	}

	#[test]
	fn the_squares_stay_clear_of_the_side_islands_at_every_dock_size() {

		let Widths = Widths { left: 330.0, middle: 600.0, right: 280.0 };
		for DpiScale in [1.0, 1.25, 1.5, 2.0] {
			for Size in [0.75, 1.0, 1.5] {
				let Islands = islands_with(FULL_HD, DpiScale * Size, Widths, SIDE_HEIGHT);
				assert!(zone(FULL_HD, DpiScale, Corner::Start).right <= Islands.left.left, "{DpiScale} {Size}");
				assert!(zone(FULL_HD, DpiScale, Corner::Desktop).left >= Islands.right.right, "{DpiScale} {Size}");
			}
		}

	}

	#[test]
	fn the_room_beside_the_show_desktop_strip_reaches_the_screens_corner() {

		let Widths = Widths { left: 330.0, middle: 600.0, right: 280.0 };
		for Scale in [1.0, 1.25, 1.5, 2.0] {
			let Glass = islands_with(FULL_HD, Scale, Widths, SIDE_HEIGHT).right;
			let Room = beside_strip(Glass, FULL_HD, DockEdge::Bottom).unwrap();
			assert_eq!(Room, Rect::new(Glass.right, Glass.top, 1920, 1080), "{Scale}");
			let Square = zone(FULL_HD, Scale, Corner::Desktop);
			assert!(Room.contains(Square.left, Square.top) && Room.contains(1919, 1079), "{Scale}");
		}
		let DownTheSide = Rect::new(1876, 700, 1916, 1068);
		assert_eq!(beside_strip(DownTheSide, FULL_HD, DockEdge::Right), Some(Rect::new(1876, 1068, 1920, 1080)));
		assert_eq!(beside_strip(Rect::new(1600, 1036, 1920, 1080), FULL_HD, DockEdge::Bottom), None, "the glass is at the edge");

	}

	fn clicks(What: &[Pointer]) -> bool {
		What.iter().fold((false, false), |(Pressed, _), &W| after(Pressed, W)).1
	}

	#[test]
	fn a_click_is_a_press_and_a_release_on_the_square() {

		use Pointer::{Down, Hover, Left, Up};
		assert!(clicks(&[Down, Up]));
		assert!(clicks(&[Hover, Down, Up]));
		assert!(!clicks(&[Up]), "a drag from elsewhere that ends here");
		assert!(!clicks(&[Down, Left, Up]), "pressed here, released elsewhere, then a drag back");
		assert!(!clicks(&[Down, Hover, Up]), "the release went unheard");
		assert!(!clicks(&[Down, Up, Up]));

	}

	#[test]
	fn with_no_window_no_point_is_a_corner() {
		assert!(!hit(7, Corner::Start, 0, 1079));
	}
}

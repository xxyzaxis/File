use super::layout::{DockEdge, Rect, px};

pub const GAP: f32 = 8.0;

pub const ANIM_MS: u32 = 120;
pub const RISE_PX: f32 = 6.0;

pub const FOREGROUND_GRACE_MS: u64 = 1_200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
	Left,
	Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PanelId(pub &'static str);

impl PanelId {
	pub const START: PanelId = PanelId("start");
	pub const CONTROL_CENTRE: PanelId = PanelId("control-centre");
}

pub fn place(Glass: Rect, Size: (f32, f32), Scale: f32, Side: Side, Work: Rect) -> Rect {

	let W = px(Size.0, Scale).clamp(1, Work.width().max(1));
	let Room = (Glass.top - px(GAP, Scale) - Work.top).max(1);
	let H = px(Size.1, Scale).clamp(1, Room);
	let Bottom = Glass.top - px(GAP, Scale);
	let Top = (Bottom - H).max(Work.top);
	let Wanted = match Side {
		Side::Left => Glass.left,
		Side::Right => Glass.right - W,
	};
	let Left = Wanted.clamp(Work.left, (Work.right - W).max(Work.left));
	Rect::from_xywh(Left, Top, W, H)

}

pub fn place_on_edge(Glass: Rect, Size: (f32, f32), Scale: f32, Side: Side, Work: Rect, Edge: DockEdge) -> Rect {
	match Edge {
		DockEdge::Bottom => place(Glass, Size, Scale, Side, Work),
		DockEdge::Right => {
			let Right = (Glass.left - px(GAP, Scale)).min(Work.right).max(Work.left + 1);
			let W = px(Size.0, Scale).clamp(1, Right - Work.left);
			let H = px(Size.1, Scale).clamp(1, Work.height().max(1));
			let Wanted = match Side {
				Side::Left => Glass.top,
				Side::Right => Glass.bottom - H,
			};
			let Top = Wanted.clamp(Work.top, (Work.bottom - H).max(Work.top));
			Rect::from_xywh(Right - W, Top, W, H)
		}
	}
}

pub fn centred_in(rect: Rect, Work: Rect) -> Rect {

	let W = rect.width();
	let Left = (Work.left + (Work.width() - W) / 2).clamp(Work.left, (Work.right - W).max(Work.left));
	Rect::from_xywh(Left, rect.top, W, rect.height())

}

pub fn clear_of_islands(Panel: Rect, Others: &[Rect], Scale: f32, Work: Rect, Edge: DockEdge) -> Rect {

	let Gap = px(GAP, Scale);
	match Edge {
		DockEdge::Bottom => {
			let Bottom = Others
				.iter()
				.filter(|O| O.width() > 0 && O.height() > 0 && O.left < Panel.right && O.right > Panel.left)
				.map(|O| O.top - Gap)
				.fold(Panel.bottom, i32::min)
				.max(Work.top + 1);
			let Top = (Bottom - Panel.height()).max(Work.top);
			Rect::from_xywh(Panel.left, Top, Panel.width(), (Bottom - Top).max(1))
		}
		DockEdge::Right => {
			let Right = Others
				.iter()
				.filter(|O| O.width() > 0 && O.height() > 0 && O.top < Panel.bottom && O.bottom > Panel.top)
				.map(|O| O.left - Gap)
				.fold(Panel.right, i32::min)
				.max(Work.left + 1);
			let Left = (Right - Panel.width()).max(Work.left);
			Rect::from_xywh(Left, Panel.top, (Right - Left).max(1), Panel.height())
		}
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
	Open,
	Close,
	Switch,
}

pub fn toggle(open: Option<PanelId>, Asked: PanelId) -> Toggle {
	match open {
		None => Toggle::Open,
		Some(O) if O == Asked => Toggle::Close,
		Some(_) => Toggle::Switch,
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseCause {
	Escape,
	ClickOutside,
	ForegroundLost,
	FullScreen,
	Button,
	Chosen,
	LayoutChanged,
	WindowClose,
}

impl CloseCause {
	pub fn restores_foreground(self) -> bool {
		matches!(self, CloseCause::Escape | CloseCause::Button | CloseCause::WindowClose)
	}
}

pub fn lost_foreground(Panel: isize, Foreground: isize, BeenFront: bool, SinceOpenMs: u64) -> bool {

	if Foreground == 0 || Foreground == Panel {
		return false;
	}
	BeenFront || SinceOpenMs >= FOREGROUND_GRACE_MS

}

pub const MENU_FRONT_GRACE_MS: u64 = 700;

pub fn menu_orphaned(Outside: bool, FrontIsOurs: bool, OpenMs: u64) -> bool {
	Outside || (!FrontIsOurs && OpenMs >= MENU_FRONT_GRACE_MS)
}

pub const MENU_WAIT_MS: u64 = 1_500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldStep {
	Waiting,
	Held(isize),
	MenuDone,
	Over,
}

pub fn menu_hold(Panel: isize, Foreground: isize, Held: isize, WaitedMs: u64, SeenMenu: bool, InMenu: bool, MovedToMenu: bool) -> HoldStep {

	if Held == 0 {
		if Foreground == 0 || Foreground == Panel {
			return if WaitedMs < MENU_WAIT_MS { HoldStep::Waiting } else { HoldStep::Over };
		}
		return HoldStep::Held(Foreground);
	}
	if Foreground == 0 {
		return HoldStep::Held(Held);
	}
	if Foreground != Held {
		return if MovedToMenu && Foreground != Panel { HoldStep::Held(Foreground) } else { HoldStep::Over };
	}
	if SeenMenu && !InMenu { HoldStep::MenuDone } else { HoldStep::Held(Held) }

}

pub fn menu_like_styles(Style: u32, ExStyle: u32) -> bool {

	const WS_CAPTION: u32 = 0x00C0_0000;

	const WS_EX_APPWINDOW: u32 = 0x0004_0000;
	Style & WS_CAPTION != WS_CAPTION && (Style & 0x8000_0000u32 != 0 || ExStyle & 0x0000_0080u32 != 0) && ExStyle & WS_EX_APPWINDOW == 0

}

pub fn is_menu_like(Hwnd: isize) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, IsWindowVisible};
	if Hwnd == 0 {
		return false;
	}
	let H = windows::Win32::Foundation::HWND(Hwnd as *mut _);
	unsafe { IsWindowVisible(H).as_bool() && menu_like_styles(GetWindowLongPtrW(H, GWL_STYLE) as u32, GetWindowLongPtrW(H, GWL_EXSTYLE) as u32) }

}

pub fn is_left_click_menu(Hwnd: isize) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, GetWindowTextLengthW, IsWindow};
	const WS_EX_APPWINDOW: u32 = 0x0004_0000;
	if Hwnd == 0 {
		return false;
	}
	let H = windows::Win32::Foundation::HWND(Hwnd as *mut _);
	unsafe {
		if !IsWindow(Some(H)).as_bool() {
			return false;
		}
		let (Style, Ex) = (GetWindowLongPtrW(H, GWL_STYLE) as u32, GetWindowLongPtrW(H, GWL_EXSTYLE) as u32);
		menu_like_styles(Style, Ex) || (GetWindowTextLengthW(H) == 0 && Ex & WS_EX_APPWINDOW == 0)
	}

}

pub fn in_menu_mode(Hwnd: isize) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GUI_INMENUMODE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE, GUITHREADINFO, GetGUIThreadInfo, GetWindowThreadProcessId};
	if Hwnd == 0 {
		return false;
	}
	unsafe {
		let Thread = GetWindowThreadProcessId(windows::Win32::Foundation::HWND(Hwnd as *mut _), None);
		if Thread == 0 {
			return false;
		}
		let mut Info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
		GetGUIThreadInfo(Thread, &mut Info).is_ok() && (Info.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE)).0 != 0
	}

}

pub fn outside_click(WasDown: bool, Down: bool, Cursor: (i32, i32), Panel: Rect, Keep: Rect) -> bool {
	Down && !WasDown && !Panel.contains(Cursor.0, Cursor.1) && !Keep.contains(Cursor.0, Cursor.1)
}

pub fn is_minimized(Panel: isize) -> bool {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::IsIconic;
	unsafe { IsIconic(HWND(Panel as *mut _)) }.as_bool()

}

pub fn restore_to(Previous: isize, ForegroundNow: isize, Panel: isize, PreviousExists: bool) -> Option<isize> {

	if Previous == 0 || Previous == Panel || !PreviousExists {
		return None;
	}
	(ForegroundNow == Panel || ForegroundNow == 0).then_some(Previous)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrontIs {
	Other,
	PanelSlot,
	Island,
}

pub const PREVIOUS_HINT_MS: u64 = 2_000;

pub fn previous_on_open(Front: isize, Whose: FrontIs, Hint: Option<(isize, u64)>) -> Option<isize> {

	if let Some((Window, AgeMs)) = Hint
		&& AgeMs <= PREVIOUS_HINT_MS
	{
		return Some(Window);
	}
	match Whose {
		FrontIs::Other => Some(Front),
		FrontIs::PanelSlot => None,
		FrontIs::Island => Some(0),
	}

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
	pub opacity: f32,
	pub drop_px: f32,
	pub done: bool,
}

pub fn frame(ElapsedMs: u32, Opening: bool, Animate: bool) -> Frame {

	if !Animate || ElapsedMs >= ANIM_MS {
		return Frame { opacity: if Opening { 1.0 } else { 0.0 }, drop_px: if Opening { 0.0 } else { RISE_PX }, done: true };
	}
	let E = super::spring::curve(ElapsedMs as f32 / ANIM_MS as f32);
	if Opening { Frame { opacity: E, drop_px: RISE_PX * (1.0 - E), done: false } } else { Frame { opacity: 1.0 - E, drop_px: RISE_PX * E, done: false } }

}

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMNCRP_DISABLED, DWMWA_EXCLUDED_FROM_PEEK, DWMWA_NCRENDERING_POLICY, DwmSetWindowAttribute};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
	CallWindowProcW, DefWindowProcW, GCL_STYLE, GWLP_WNDPROC, GetClassLongPtrW, GetCursorPos, HWND_TOPMOST, IsWindow,
	SET_WINDOW_POS_FLAGS, SW_HIDE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
	SetClassLongPtrW, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_NCCALCSIZE, WM_NCDESTROY, WNDPROC,
};

pub fn any_button_down() -> bool {
	unsafe { [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].into_iter().any(|K| (GetAsyncKeyState(K.0 as i32) as u16 & 0x8000) != 0) }
}

pub fn cursor() -> Option<(i32, i32)> {

	let mut P = POINT::default();
	unsafe { GetCursorPos(&mut P).ok()? };
	Some((P.x, P.y))

}

pub fn exists(Hwnd: isize) -> bool {
	Hwnd != 0 && unsafe { IsWindow(Some(HWND(Hwnd as *mut _))).as_bool() }
}

pub fn insets_from(Window: Rect, ClientOrigin: (i32, i32), ClientSize: (i32, i32)) -> [i32; 4] {
	[
		(ClientOrigin.0 - Window.left).max(0),
		(ClientOrigin.1 - Window.top).max(0),
		(Window.right - (ClientOrigin.0 + ClientSize.0)).max(0),
		(Window.bottom - (ClientOrigin.1 + ClientSize.1)).max(0),
	]
}

pub fn outer_for_client(Client: Rect, Insets: [i32; 4]) -> Rect {
	Rect::new(Client.left - Insets[0], Client.top - Insets[1], Client.right + Insets[2], Client.bottom + Insets[3])
}

pub fn frame_insets(Hwnd: isize) -> [i32; 4] {

	use windows::Win32::Foundation::RECT;
	use windows::Win32::Graphics::Gdi::ClientToScreen;
	use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};
	let H = HWND(Hwnd as *mut _);
	let (mut Window, mut Client, mut Origin) = (RECT::default(), RECT::default(), POINT::default());
	unsafe {
		if GetWindowRect(H, &mut Window).is_err() || GetClientRect(H, &mut Client).is_err() || !ClientToScreen(H, &mut Origin).as_bool() {
			return [0; 4];
		}
	}
	let Size = (Client.right - Client.left, Client.bottom - Client.top);
	if Size.0 <= 0 || Size.1 <= 0 {
		return [0; 4];
	}
	insets_from(Rect::new(Window.left, Window.top, Window.right, Window.bottom), (Origin.x, Origin.y), Size)

}

pub fn client_origin_in_window(Hwnd: isize) -> (i32, i32) {

	let I = frame_insets(Hwnd);
	(I[0], I[1])

}

pub fn show_at(Hwnd: isize, R: Rect) -> bool {
	place_at(Hwnd, R, Some(HWND_TOPMOST), SWP_NOACTIVATE | SWP_SHOWWINDOW)
}

pub fn reposition(Hwnd: isize, R: Rect) -> bool {
	place_at(Hwnd, R, None, SWP_NOACTIVATE | SWP_NOZORDER)
}

fn place_at(Hwnd: isize, R: Rect, After: Option<HWND>, Flags: SET_WINDOW_POS_FLAGS) -> bool {

	super::island::remember(Hwnd, R);
	let H = HWND(Hwnd as *mut _);
	let Set = |Outer: Rect| unsafe { SetWindowPos(H, After, Outer.left, Outer.top, Outer.width().max(1), Outer.height().max(1), Flags).is_ok() };
	let Placed = Set(outer_for_client(R, frame_insets(Hwnd)));
	if !Placed {
		return false;
	}
	Set(outer_for_client(R, frame_insets(Hwnd)));
	const WM_GPUI_REPLAY_BOUNDS: u32 = 0x0400 + 11;
	unsafe {
		let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(H), WM_GPUI_REPLAY_BOUNDS, windows::Win32::Foundation::WPARAM(0), windows::Win32::Foundation::LPARAM(0));
	}
	Placed

}

static PREVIOUS_PROCS: std::sync::Mutex<Vec<(isize, isize)>> = std::sync::Mutex::new(Vec::new());

fn previous_proc(Hwnd: isize) -> Option<isize> {
	PREVIOUS_PROCS.lock().unwrap_or_else(|P| P.into_inner()).iter().find(|(H, _)| *H == Hwnd).map(|(_, P)| *P)
}

unsafe extern "system" fn panel_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	if Msg == WM_NCCALCSIZE {
		return LRESULT(0);
	}
	let Key = Hwnd.0 as isize;
	let Some(Prev) = previous_proc(Key) else {
		return unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) };
	};
	if Msg == WM_NCDESTROY {
		PREVIOUS_PROCS.lock().unwrap_or_else(|P| P.into_inner()).retain(|(H, _)| *H != Key);
	}
	unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(Prev), Hwnd, Msg, Wp, Lp) }

}

pub fn prepare_panel_window(Hwnd: isize) {

	if Hwnd == 0 || !exists(Hwnd) {
		return;
	}
	let H = HWND(Hwnd as *mut _);
	unsafe {
		let ClassStyle = GetClassLongPtrW(H, GCL_STYLE);
		if ClassStyle & 0x0002_0000usize != 0 {
			SetClassLongPtrW(H, GCL_STYLE, (ClassStyle & !0x0002_0000usize) as isize);
		}
		let First = previous_proc(Hwnd).is_none();
		if First {
			let Old = SetWindowLongPtrW(H, GWLP_WNDPROC, panel_proc as *const () as usize as isize);
			if Old != 0 {
				PREVIOUS_PROCS.lock().unwrap_or_else(|P| P.into_inner()).push((Hwnd, Old));
			} else {
				log::warn!("dock: cannot install frameless panel procedure on {Hwnd:#x}");
			}
		}
		let Peek: u32 = 1;
		let _ = DwmSetWindowAttribute(H, DWMWA_EXCLUDED_FROM_PEEK, &Peek as *const u32 as *const _, size_of::<u32>() as u32);
		if !crate::osver::system_backdrops() {
			let Policy = DWMNCRP_DISABLED.0 as u32;
			let _ = DwmSetWindowAttribute(H, DWMWA_NCRENDERING_POLICY, &Policy as *const u32 as *const _, size_of::<u32>() as u32);
		}
		if First {
			let _ = SetWindowPos(H, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
		}
	}

}

pub fn give_back(Hwnd: isize) {

	use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
	if exists(Hwnd) {
		unsafe {
			let _ = SetForegroundWindow(HWND(Hwnd as *mut _));
		}
	}

}

pub fn hide(Hwnd: isize) {
	unsafe {
		let _ = ShowWindow(HWND(Hwnd as *mut _), SW_HIDE);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn left_glass() -> Rect {
		Rect::from_xywh(12, 1032 - 10 - 48, 330, 48)
	}

	#[test]
	fn a_centred_panel_stands_in_the_middle_of_the_work_area_and_never_leaves_it() {

		let Work = Rect::from_xywh(0, 0, 1920, 1040);
		let AtTheLeft = Rect::from_xywh(200, 300, 642, 600);
		let C = centred_in(AtTheLeft, Work);
		assert_eq!((C.left, C.top, C.width(), C.height()), ((1920 - 642) / 2, 300, 642, 600));
		let Second = Rect::from_xywh(1920, 0, 1280, 1000);
		assert_eq!(centred_in(Rect::from_xywh(1930, 100, 642, 500), Second).left, 1920 + (1280 - 642) / 2);
		assert_eq!(centred_in(Rect::from_xywh(5, 0, 700, 100), Rect::from_xywh(0, 0, 600, 500)).left, 0);

	}

	#[test]
	fn a_menu_that_never_got_the_foreground_is_put_away_by_its_watch() {

		assert!(!menu_orphaned(false, true, 0));
		assert!(!menu_orphaned(false, true, 60_000), "a menu the user is reading stays as long as they like");
		assert!(menu_orphaned(true, true, 100));
		assert!(menu_orphaned(true, false, 100));
		assert!(!menu_orphaned(false, false, 0));
		assert!(!menu_orphaned(false, false, MENU_FRONT_GRACE_MS - 1));
		assert!(menu_orphaned(false, false, MENU_FRONT_GRACE_MS));
		assert!(menu_orphaned(false, false, 3_600_000));

	}

	#[test]
	fn a_panel_holds_for_a_programs_menu_and_goes_with_it() {

		let (Panel, Menu, Other) = (10, 20, 30);
		assert_eq!(menu_hold(Panel, Panel, 0, 0, false, false, false), HoldStep::Waiting);
		assert_eq!(menu_hold(Panel, 0, 0, 400, false, false, false), HoldStep::Waiting);
		assert_eq!(menu_hold(Panel, Panel, 0, MENU_WAIT_MS - 1, false, false, false), HoldStep::Waiting);
		assert_eq!(menu_hold(Panel, Panel, 0, MENU_WAIT_MS, false, false, false), HoldStep::Over);
		assert_eq!(menu_hold(Panel, Menu, 0, 80, false, false, false), HoldStep::Held(Menu));
		assert_eq!(menu_hold(Panel, Menu, Menu, 9_000, false, true, false), HoldStep::Held(Menu));
		assert_eq!(menu_hold(Panel, Menu, Menu, 9_000, true, true, false), HoldStep::Held(Menu));
		assert_eq!(menu_hold(Panel, 0, Menu, 200, true, true, false), HoldStep::Held(Menu), "between two windows nothing is decided");
		assert_eq!(menu_hold(Panel, Menu, Menu, 3_000, true, false, false), HoldStep::MenuDone);
		assert_eq!(menu_hold(Panel, Menu, Menu, 3_000, false, false, false), HoldStep::Held(Menu));
		assert_eq!(menu_hold(Panel, Panel, Menu, 3_000, true, false, false), HoldStep::Over);
		assert_eq!(menu_hold(Panel, Other, Menu, 3_000, false, false, false), HoldStep::Over);
		let OwnMenu = 0x77;
		assert_eq!(menu_hold(Panel, OwnMenu, Menu, 300, false, false, true), HoldStep::Held(OwnMenu));
		assert_eq!(menu_hold(Panel, OwnMenu, OwnMenu, 2_000, false, false, false), HoldStep::Held(OwnMenu));
		assert_eq!(menu_hold(Panel, Other, OwnMenu, 2_500, false, false, false), HoldStep::Over);
		assert_eq!(menu_hold(Panel, Panel, Menu, 300, false, false, true), HoldStep::Over, "the panel itself is no menu of a program");
		let (Popup, Caption, Tool, App) = (0x8000_0000u32, 0x00C0_0000u32, 0x80u32, 0x0004_0000u32);
		assert!(menu_like_styles(Popup, 0) && menu_like_styles(Popup, Tool) && menu_like_styles(0, Tool));
		assert!(!menu_like_styles(Popup | Caption, 0), "a title bar: a window, not a menu");
		assert!(!menu_like_styles(0, 0), "an ordinary overlapped window");
		assert!(!menu_like_styles(Popup, App), "it asks for a taskbar button");
		assert!(!in_menu_mode(0) && !in_menu_mode(0x7FFF_FFF1));

	}

	#[test]
	fn a_panel_sits_eight_pixels_above_the_glass_lined_up_with_its_left_edge() {

		let Work = Rect::new(0, 0, 1920, 1032);
		let R = place(left_glass(), (620.0, 680.0), 1.0, Side::Left, Work);
		assert_eq!((R.width(), R.height()), (620, 680));
		assert_eq!(R.left, 12, "the island's left edge");
		assert_eq!(R.bottom, left_glass().top - 8, "8 px above the glass");
		assert!(Work.covers(&R));

	}

	#[test]
	fn a_panel_of_the_right_island_lines_up_with_its_right_edge() {

		let Work = Rect::new(0, 0, 1920, 1032);
		let Glass = Rect::from_xywh(1920 - 12 - 280, 974, 280, 48);
		let R = place(Glass, (400.0, 500.0), 1.0, Side::Right, Work);
		assert_eq!(R.right, Glass.right);
		assert_eq!(R.bottom, Glass.top - 8);
		assert!(Work.covers(&R));

	}

	#[test]
	fn right_edge_panels_open_inward_and_stay_upright() {

		let Work = Rect::new(-1920, 0, -80, 1080);
		let Top = Rect::new(-70, 12, -12, 180);
		let Bottom = Rect::new(-70, 890, -12, 1068);
		let Start = place_on_edge(Top, (620.0, 680.0), 1.25, Side::Left, Work, DockEdge::Right);
		let Status = place_on_edge(Bottom, (360.0, 400.0), 1.25, Side::Right, Work, DockEdge::Right);
		assert_eq!(Start, Rect::new(-855, 12, -80, 862));
		assert_eq!(Status, Rect::new(-530, 568, -80, 1068));
		assert!(Work.covers(&Start));
		assert!(Work.covers(&Status));

	}

	#[test]
	fn a_wide_panel_stands_clear_of_the_taller_middle_island() {

		let Work = Rect::new(0, 0, 1920, 1032);
		let Left = Rect::from_xywh(12, 974, 330, 48);
		let Middle = Rect::from_xywh(620, 950, 680, 72);
		let Placed = place(Left, (642.0, 720.0), 1.0, Side::Left, Work);
		assert!(Placed.right > Middle.left && Placed.bottom > Middle.top, "the overlap the issue shows");
		let Clear = clear_of_islands(Placed, &[Middle], 1.0, Work, DockEdge::Bottom);
		assert_eq!(Clear.bottom, Middle.top - 8, "the same gap above the middle island");
		assert_eq!(Clear.height(), Placed.height(), "it moves up whole");
		assert!(Work.covers(&Clear));
		let Narrow = place(Left, (400.0, 500.0), 1.0, Side::Left, Work);
		assert_eq!(clear_of_islands(Narrow, &[Middle], 1.0, Work, DockEdge::Bottom), Narrow);
		let Tall = place(Left, (642.0, 1000.0), 1.0, Side::Left, Work);
		let Clear = clear_of_islands(Tall, &[Middle], 1.0, Work, DockEdge::Bottom);
		assert_eq!((Clear.top, Clear.bottom), (Work.top, Middle.top - 8));
		let Work = Rect::new(0, 0, 1840, 1080);
		let Top = Rect::from_xywh(1780, 12, 48, 180);
		let Middle = Rect::from_xywh(1756, 300, 72, 480);
		let Placed = place_on_edge(Top, (642.0, 720.0), 1.0, Side::Left, Work, DockEdge::Right);
		assert!(Placed.bottom > Middle.top && Placed.right > Middle.left, "the overlap turned");
		let Clear = clear_of_islands(Placed, &[Middle], 1.0, Work, DockEdge::Right);
		assert_eq!(Clear.right, Middle.left - 8);
		assert_eq!(Clear.width(), Placed.width(), "it moves in whole");
		assert!(Work.covers(&Clear));

	}

	#[test]
	fn at_150_percent_the_numbers_scale_and_round_once_each() {

		let Work = Rect::new(0, 0, 2880, 1548);
		let Glass = Rect::from_xywh(18, 1548 - 15 - 72, 495, 72);
		let R = place(Glass, (620.0, 680.0), 1.5, Side::Left, Work);
		assert_eq!((R.width(), R.height()), (930, 1020));
		assert_eq!(R.left, 18);
		assert_eq!(R.bottom, Glass.top - 12, "8 px * 1.5");
		assert!(Work.covers(&R));

	}

	#[test]
	fn on_a_monitor_with_a_negative_origin_the_panel_stays_on_that_monitor() {

		let Work = Rect::new(-2560, -200, 0, 1240);
		let Glass = Rect::from_xywh(-2560 + 12, 1240 - 10 - 48, 330, 48);
		let R = place(Glass, (620.0, 680.0), 1.0, Side::Left, Work);
		assert_eq!(R.left, -2560 + 12);
		assert_eq!(R.bottom, Glass.top - 8);
		assert!(Work.covers(&R), "{R:?}");
		let Right = Rect::from_xywh(-12 - 280, 1240 - 10 - 48, 280, 48);
		let R = place(Right, (400.0, 500.0), 1.0, Side::Right, Work);
		assert_eq!(R.right, Right.right);
		assert!(Work.covers(&R), "{R:?}");

	}

	#[test]
	fn a_panel_never_leaves_the_work_area_nor_covers_the_island() {

		let Work = Rect::new(0, 0, 800, 600);
		let R = place(Rect::from_xywh(12, 520, 300, 48), (1000.0, 300.0), 1.0, Side::Left, Work);
		assert_eq!((R.left, R.width()), (0, 800));
		let R = place(Rect::from_xywh(600, 520, 190, 48), (400.0, 300.0), 1.0, Side::Left, Work);
		assert_eq!(R.right, 800);
		let R = place(Rect::from_xywh(12, 520, 300, 48), (400.0, 900.0), 1.0, Side::Left, Work);
		assert_eq!(R.top, 0);
		assert_eq!(R.bottom, 512);
		let R = place(Rect::from_xywh(12, 2, 300, 48), (400.0, 300.0), 1.0, Side::Left, Work);
		assert!(R.width() >= 1 && R.height() >= 1);

	}

	#[test]
	fn the_button_is_a_toggle_and_only_one_panel_is_open() {

		let Other = PanelId::CONTROL_CENTRE;
		assert_eq!(toggle(None, PanelId::START), Toggle::Open);
		assert_eq!(toggle(Some(PanelId::START), PanelId::START), Toggle::Close);
		assert_eq!(toggle(Some(Other), PanelId::START), Toggle::Switch);
		assert_eq!(toggle(Some(PanelId::START), Other), Toggle::Switch);

	}

	#[test]
	fn a_panel_closes_when_another_window_takes_the_foreground_but_not_while_it_is_getting_it() {

		let (Panel, Other) = (0x100, 0x200);
		assert!(!lost_foreground(Panel, Other, false, 100));
		assert!(lost_foreground(Panel, Other, false, FOREGROUND_GRACE_MS));
		assert!(lost_foreground(Panel, Other, true, 10));
		assert!(!lost_foreground(Panel, Panel, true, 5_000));
		assert!(!lost_foreground(Panel, 0, true, 5_000));

	}

	#[test]
	fn a_click_outside_is_a_button_going_down_away_from_the_panel_and_its_own_island() {

		let Panel = Rect::new(0, 100, 600, 700);
		let Island = Rect::new(0, 800, 330, 848);
		let Outside = (900, 400);
		assert!(outside_click(false, true, Outside, Panel, Island));
		assert!(!outside_click(true, true, Outside, Panel, Island));
		assert!(!outside_click(false, false, Outside, Panel, Island));
		assert!(!outside_click(false, true, (300, 400), Panel, Island));
		assert!(!outside_click(false, true, (100, 820), Panel, Island));
		assert!(outside_click(false, true, (1000, 820), Panel, Island));

	}

	#[test]
	fn the_keyboard_goes_back_only_after_the_user_simply_put_the_panel_away() {

		assert!(CloseCause::Escape.restores_foreground());
		assert!(CloseCause::Button.restores_foreground());
		assert!(CloseCause::WindowClose.restores_foreground());
		for C in [CloseCause::ClickOutside, CloseCause::ForegroundLost, CloseCause::FullScreen, CloseCause::Chosen, CloseCause::LayoutChanged] {
			assert!(!C.restores_foreground(), "{C:?}");
		}

	}

	#[test]
	fn an_island_in_front_is_never_the_window_to_go_back_to() {

		let (Prog, Island) = (0x10, 0x30);
		assert_eq!(previous_on_open(Prog, FrontIs::Other, None), Some(Prog), "the user's program is remembered");
		assert_eq!(previous_on_open(0x20, FrontIs::PanelSlot, None), None, "a panel easing out leaves what was remembered");
		assert_eq!(previous_on_open(Island, FrontIs::Island, None), Some(0));
		assert_eq!(restore_to(0, Island, 0x20, true), None, "nothing to go back to is nothing");

	}

	#[test]
	fn a_handed_over_window_wins_while_it_is_fresh() {

		let (Prog, Island) = (0x10, 0x30);
		assert_eq!(previous_on_open(Island, FrontIs::Island, Some((Prog, 5))), Some(Prog));
		assert_eq!(previous_on_open(Island, FrontIs::Island, Some((Prog, PREVIOUS_HINT_MS))), Some(Prog));
		assert_eq!(previous_on_open(Island, FrontIs::Island, Some((Prog, PREVIOUS_HINT_MS + 1))), Some(0), "a stale hint is ignored");
		assert_eq!(previous_on_open(Prog, FrontIs::Other, Some((0, 1))), Some(0), "a hint of 'none' is also an answer");

	}

	#[test]
	fn the_keyboard_goes_back_only_when_nobody_else_took_it() {

		let (Prev, Panel) = (0x10, 0x20);
		assert_eq!(restore_to(Prev, Panel, Panel, true), Some(Prev), "the panel still has it: give it back");
		assert_eq!(restore_to(Prev, 0, Panel, true), Some(Prev), "nobody has it");
		assert_eq!(restore_to(Prev, 0x30, Panel, true), None, "the user clicked another window");
		assert_eq!(restore_to(Prev, Panel, Panel, false), None, "the old window is gone");
		assert_eq!(restore_to(0, Panel, Panel, true), None, "there was none");
		assert_eq!(restore_to(Panel, Panel, Panel, true), None, "never to itself");

	}

	#[test]
	fn opening_and_closing_ease_over_120_ms_and_end_on_the_resting_state() {

		let Start = frame(0, true, true);
		assert_eq!((Start.opacity, Start.drop_px, Start.done), (0.0, RISE_PX, false));
		let Mid = frame(60, true, true);
		assert!(Mid.opacity > 0.5 && Mid.opacity < 1.0, "ease-out is ahead of linear: {Mid:?}");
		assert!(Mid.drop_px < RISE_PX / 2.0);
		let End = frame(ANIM_MS, true, true);
		assert_eq!((End.opacity, End.drop_px, End.done), (1.0, 0.0, true));
		let C0 = frame(0, false, true);
		assert_eq!((C0.opacity, C0.drop_px, C0.done), (1.0, 0.0, false));
		let C1 = frame(ANIM_MS + 50, false, true);
		assert_eq!((C1.opacity, C1.drop_px, C1.done), (0.0, RISE_PX, true));
		let mut Last = 0.0;
		for T in 0..=ANIM_MS {
			let F = frame(T, true, true);
			assert!(F.opacity >= Last);
			Last = F.opacity;
		}

	}

	#[test]
	fn with_animations_off_it_is_over_at_once() {

		assert_eq!(frame(0, true, false), Frame { opacity: 1.0, drop_px: 0.0, done: true });
		assert_eq!(frame(0, false, false), Frame { opacity: 0.0, drop_px: RISE_PX, done: true });

	}

	#[test]
	fn a_frame_is_taken_off_the_window_and_put_back_around_the_client_area() {

		let Window = Rect::new(100, 200, 740, 900);
		let Insets = insets_from(Window, (108, 200), (624, 692));
		assert_eq!(Insets, [8, 0, 8, 8]);
		let Want = Rect::new(12, 286, 632, 966);
		let Outer = outer_for_client(Want, Insets);
		assert_eq!(Outer, Rect::new(4, 286, 640, 974));
		assert_eq!(insets_from(Outer, (Want.left, Want.top), (Want.width(), Want.height())), Insets);
		assert_eq!(insets_from(Window, (100, 200), (640, 700)), [0; 4]);
		assert_eq!(outer_for_client(Want, [0; 4]), Want);
		assert_eq!(insets_from(Window, (90, 190), (700, 800)), [0; 4]);

	}

	#[test]
	fn a_panel_moved_to_a_display_of_another_scale_keeps_the_rectangle_it_was_asked_for() {

		use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
		use windows::Win32::UI::WindowsAndMessaging::{
			CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_WNDPROC, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowLongPtrW, WINDOW_EX_STYLE, WM_DPICHANGED, WS_CAPTION,
			WS_CLIPCHILDREN,
		};
		use windows::core::w;

		unsafe extern "system" fn takes_the_suggestion(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

			if Msg == WM_DPICHANGED {
				let Suggested = unsafe { *(Lp.0 as *const RECT) };
				unsafe { SetWindowPos(Hwnd, None, Suggested.left, Suggested.top, Suggested.right - Suggested.left, Suggested.bottom - Suggested.top, SWP_NOZORDER | SWP_NOACTIVATE) }
					.expect("taken");
				return LRESULT(0);
			}
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

		}

		let H = unsafe { CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WS_CAPTION | WS_CLIPCHILDREN, 300, 200, 425, 730, None, None, None, None) }.expect("a hidden window");
		let Key = H.0 as isize;
		let Before = unsafe { SetWindowLongPtrW(H, GWLP_WNDPROC, takes_the_suggestion as *const () as isize) };
		assert_ne!(Before, 0, "the window had a procedure of its own to ask");
		crate::dock::island::make_popup(Key).expect("the window exists");
		let OnPrimary = Rect::from_xywh(1800, 700, 425, 730);
		assert!(show_at(Key, OnPrimary), "the window was shown where it was asked");
		assert_eq!(crate::dock::island::rect(Key), Some(OnPrimary));
		let OnSecondary = Rect::from_xywh(3000, 400, 340, 584);
		assert!(show_at(Key, OnSecondary), "the window was shown where it was asked");
		assert_eq!(crate::dock::island::rect(Key), Some(OnSecondary), "the panel keeps the rectangle its columns were laid out for");
		unsafe { DestroyWindow(H) }.expect("destroyed");

	}

	#[test]
	fn a_window_that_is_not_there_is_left_alone() {

		assert_eq!(frame_insets(0), [0; 4]);
		assert!(!exists(0));
		assert!(!show_at(0, Rect::from_xywh(0, 0, 10, 10)));
		prepare_panel_window(0);
		hide(0);
		give_back(0);

	}
}

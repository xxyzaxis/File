use std::time::{Duration, Instant};

use fw_win::dock::layout::Rect;
use fw_win::dock::{island, panel};
use fw_win::switcher::thumbs::{Dwm, ThumbSet};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, NCCALCSIZE_PARAMS, PM_REMOVE, PeekMessageW, RegisterClassExW, WM_NCCALCSIZE, WNDCLASSEXW, WS_CAPTION, WS_CLIPCHILDREN,
	WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOPMOST,
};
use windows::core::w;

unsafe extern "system" fn proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	if Msg == WM_NCCALCSIZE && Wp.0 != 0 {
		let P = unsafe { &mut *(Lp.0 as *mut NCCALCSIZE_PARAMS) };
		P.rgrc[0].left += 8;
		P.rgrc[0].right -= 8;
		P.rgrc[0].bottom -= 8;
		return LRESULT(0);
	}
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

}

fn main() {

	let Args: Vec<String> = std::env::args().collect();
	let Frameless = match Args.get(1).map(String::as_str) {
		Some("framed") => false,
		Some("frameless") => true,
		_ => {
			eprintln!("popup_frame_probe framed|frameless <source window, hex> [x y] [ms]");
			return;
		}
	};
	let Source = Args.get(2).and_then(|S| isize::from_str_radix(S.trim_start_matches("0x"), 16).ok()).unwrap_or(0);
	let Num = |I: usize, D: i32| Args.get(I).and_then(|S| S.parse().ok()).unwrap_or(D);
	let Client = Rect::from_xywh(Num(3, 100), Num(4, 100), 204, 164);
	let Ms = Num(5, 2500).max(0) as u64;
	unsafe {
		let Hinst = GetModuleHandleW(None).expect("the module");
		let Wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: Hinst.into(), lpszClassName: w!("foldwick.PopupFrameProbe"), ..Default::default() };
		RegisterClassExW(&Wc);
		let H = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST, Wc.lpszClassName, w!(""), WS_CAPTION | WS_CLIPCHILDREN, Client.left, Client.top, 220, 172, None, None, Some(Hinst.into()), None)
			.expect("the window");
		let Key = H.0 as isize;
		let Made = if Frameless { island::make_popup(Key) } else { island::make_island(Key) };
		Made.expect("styled");
		fw_win::window::set_round_corners(Key);
		panel::show_at(Key, Client);
		let Origin = panel::client_origin_in_window(Key);
		let mut Set = ThumbSet::new(Dwm, Key).with_origin(Origin);
		let Pictures = Set.show(&[(Source, false, Rect::from_xywh(0, 0, Client.width(), Client.height()))]);
		let mut F = RECT::default();
		let _ = DwmGetWindowAttribute(H, DWMWA_EXTENDED_FRAME_BOUNDS, &mut F as *mut RECT as *mut _, size_of::<RECT>() as u32);
		println!("asked for the client area {Client:?}");
		println!("window {:?}, frame insets {:?}, client area starts at {Origin:?} in the window", island::rect(Key), panel::frame_insets(Key));
		println!("DWM's frame ({}, {})-({}, {}); the picture: {Pictures:?}", F.left, F.top, F.right, F.bottom);
		let Until = Instant::now() + Duration::from_millis(Ms);
		let mut Msg = MSG::default();
		while Instant::now() < Until {
			while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
				DispatchMessageW(&Msg);
			}
			std::thread::sleep(Duration::from_millis(15));
		}
		drop(Set);
		let _ = DestroyWindow(H);
	}

}

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
	GWL_EXSTYLE, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
	WS_EX_TOPMOST,
};

pub fn set_topmost(Hwnd: isize, On: bool) -> windows::core::Result<()> {

	let After = if On { HWND_TOPMOST } else { HWND_NOTOPMOST };
	unsafe { SetWindowPos(HWND(Hwnd as *mut _), Some(After), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) }

}

pub fn is_topmost(Hwnd: isize) -> bool {

	let Ex = unsafe { GetWindowLongPtrW(HWND(Hwnd as *mut _), GWL_EXSTYLE) };
	Ex as u32 & WS_EX_TOPMOST.0 != 0

}

pub fn app_in_front() -> bool {

	use windows::Win32::System::Threading::GetCurrentProcessId;
	use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
	unsafe {
		let Fg = GetForegroundWindow();
		if Fg.0.is_null() {
			return false;
		}
		let mut Pid = 0u32;
		GetWindowThreadProcessId(Fg, Some(&mut Pid));
		Pid == GetCurrentProcessId()
	}

}

pub fn rect(Hwnd: isize) -> Option<([i32; 4], bool)> {

	use windows::Win32::Foundation::RECT;
	use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsZoomed};
	let H = HWND(Hwnd as *mut _);
	let mut R = RECT::default();
	unsafe { GetWindowRect(H, &mut R).ok()? };
	Some(([R.left, R.top, R.right, R.bottom], unsafe { IsZoomed(H).as_bool() }))

}

pub fn place(Hwnd: isize, R: [i32; 4]) {

	use windows::Win32::UI::WindowsAndMessaging::{SW_RESTORE, SWP_NOZORDER, ShowWindow};
	let H = HWND(Hwnd as *mut _);
	unsafe {
		let _ = ShowWindow(H, SW_RESTORE);
		let _ = SetWindowPos(H, None, R[0], R[1], R[2] - R[0], R[3] - R[1], SWP_NOZORDER | SWP_NOACTIVATE);
	}

}

pub fn place_quietly(Hwnd: isize, R: [i32; 4]) {

	use windows::Win32::UI::WindowsAndMessaging::{SWP_NOOWNERZORDER, SWP_NOZORDER};
	let H = HWND(Hwnd as *mut _);
	unsafe {
		let _ = SetWindowPos(H, None, R[0], R[1], R[2] - R[0], R[3] - R[1], SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE);
	}

}

pub fn other_window_at_cursor(Own: isize) -> bool {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetCursorPos, WindowFromPoint};
	let mut Pt = POINT::default();
	if unsafe { GetCursorPos(&mut Pt) }.is_err() {
		return false;
	}
	let Under = unsafe { WindowFromPoint(Pt) };
	if Under.0.is_null() {
		return false;
	}
	let Root = unsafe { GetAncestor(Under, GA_ROOT) };
	let OwnRoot = unsafe { GetAncestor(HWND(Own as *mut _), GA_ROOT) };
	!Root.0.is_null() && Root != OwnRoot && Root.0 as isize != Own

}

pub fn root_window_at(Own: isize, X: i32, Y: i32) -> Option<(isize, (i32, i32))> {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::Graphics::Gdi::ClientToScreen;
	use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, WindowFromPoint};
	let mut Pt = POINT { x: X, y: Y };
	unsafe { ClientToScreen(HWND(Own as *mut _), &mut Pt) }.ok().ok()?;
	let Under = unsafe { WindowFromPoint(Pt) };
	let Root = (!Under.0.is_null()).then(|| unsafe { GetAncestor(Under, GA_ROOT) }).filter(|R| !R.0.is_null());
	Some((Root.map_or(0, |R| R.0 as isize), (Pt.x, Pt.y)))

}

pub fn is_minimized(Hwnd: isize) -> bool {
	unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(HWND(Hwnd as *mut _)).as_bool() }
}

pub fn cursor_pos() -> Option<(i32, i32)> {

	let mut Pt = windows::Win32::Foundation::POINT::default();
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut Pt) }.ok().map(|()| (Pt.x, Pt.y))

}

pub fn maximize(Hwnd: isize) {

	use windows::Win32::UI::WindowsAndMessaging::{SW_MAXIMIZE, ShowWindow};
	unsafe {
		let _ = ShowWindow(HWND(Hwnd as *mut _), SW_MAXIMIZE);
	}

}

pub fn set_min_size(Hwnd: isize, Size: Option<(u16, u16)>) {

	use windows::Win32::Foundation::HANDLE;
	use windows::Win32::UI::WindowsAndMessaging::{RemovePropW, SetPropW};
	let H = HWND(Hwnd as *mut _);
	let Name = windows::core::w!("foldwick.MinSize");
	unsafe {
		match Size {
			Some((W, Hh)) => {
				let V = ((W as usize) << 16) | Hh as usize;
				let _ = SetPropW(H, Name, Some(HANDLE(V as *mut _)));
			}
			None => {
				let _ = RemovePropW(H, Name);
			}
		}
	}

}

pub fn set_app_id(Id: &str) {

	let W = crate::wide::wide(Id);
	if let Err(E) = unsafe { windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(windows::core::PCWSTR(W.as_ptr())) } {
		log::warn!("app id: {E}");
	}

}

pub fn set_no_transitions(Hwnd: isize) {

	use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
	let Off = 1u32;
	unsafe {
		let _ = DwmSetWindowAttribute(HWND(Hwnd as *mut _), DWMWA_TRANSITIONS_FORCEDISABLED, &Off as *const _ as _, std::mem::size_of::<u32>() as u32);
	}

}

pub fn set_rounded_no_border(Hwnd: isize) {

	use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
	let H = HWND(Hwnd as *mut _);
	let Corners = DWMWCP_ROUND;
	let Border: u32 = DWMWA_COLOR_NONE;
	unsafe {
		let _ = DwmSetWindowAttribute(H, DWMWA_WINDOW_CORNER_PREFERENCE, &Corners as *const _ as _, std::mem::size_of_val(&Corners) as u32);
		let _ = DwmSetWindowAttribute(H, DWMWA_BORDER_COLOR, &Border as *const _ as _, std::mem::size_of::<u32>() as u32);
	}

}

pub fn set_no_system_frame(Hwnd: isize) {

	use windows::Win32::Graphics::Dwm::{DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute};
	let H = HWND(Hwnd as *mut _);
	let Set = |Attr, Value: u32| unsafe {
		let _ = DwmSetWindowAttribute(H, Attr, &Value as *const u32 as _, std::mem::size_of::<u32>() as u32);
	};
	Set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND.0 as u32);
	Set(DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE);
	Set(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED.0 as u32);

}

pub fn set_border_color(Hwnd: isize, Colorref: u32) {

	use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DwmSetWindowAttribute};
	unsafe {
		let _ = DwmSetWindowAttribute(HWND(Hwnd as *mut _), DWMWA_BORDER_COLOR, &Colorref as *const _ as _, std::mem::size_of::<u32>() as u32);
	}

}

pub fn set_dark_mode(Hwnd: isize, Dark: bool) {

	use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
	let V: i32 = Dark as i32;
	unsafe {
		let _ = DwmSetWindowAttribute(HWND(Hwnd as *mut _), DWMWA_USE_IMMERSIVE_DARK_MODE, &V as *const _ as _, std::mem::size_of::<i32>() as u32);
	}

}

pub fn fit_popup_frame(Hwnd: isize, RadiusDip: u32) -> windows::core::Result<()> {

	use windows::Win32::Foundation::{POINT, RECT};
	use windows::Win32::Graphics::Gdi::ClientToScreen;
	use windows::Win32::UI::Shell::SetWindowSubclass;
	use windows::Win32::UI::WindowsAndMessaging::{
		GWL_STYLE, GetClientRect, SPI_SETNONCLIENTMETRICS, SWP_FRAMECHANGED, SWP_NOOWNERZORDER, SWP_NOZORDER,
		SendMessageW, SetWindowLongPtrW, WM_SETTINGCHANGE, WS_CAPTION, WS_EX_WINDOWEDGE, WS_POPUP,
	};
	let H = HWND(Hwnd as *mut _);
	unsafe {
		let mut Client = RECT::default();
		let mut Origin = POINT::default();
		GetClientRect(H, &mut Client)?;
		ClientToScreen(H, &mut Origin).ok()?;
		let Style = GetWindowLongPtrW(H, GWL_STYLE) as u32;
		let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		SetWindowLongPtrW(H, GWL_STYLE, ((Style & !WS_CAPTION.0) | WS_POPUP.0) as isize);
		SetWindowLongPtrW(H, GWL_EXSTYLE, (Ex & !WS_EX_WINDOWEDGE.0) as isize);
		SendMessageW(H, WM_SETTINGCHANGE, Some(WPARAM(SPI_SETNONCLIENTMETRICS.0 as usize)), None);
		SetWindowPos(H, None, Origin.x, Origin.y, Client.right, Client.bottom, SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER)?;
		SetWindowSubclass(H, Some(popup_proc), 1, RadiusDip as usize).ok()?;
		round_popup(H, RadiusDip);
	}
	Ok(())

}

unsafe extern "system" fn popup_proc(H: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM, Id: usize, Radius: usize) -> LRESULT {

	use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
	use windows::Win32::UI::WindowsAndMessaging::{WM_DPICHANGED, WM_NCDESTROY, WM_SIZE};
	unsafe {
		if Msg == WM_NCDESTROY {
			let _ = RemoveWindowSubclass(H, Some(popup_proc), Id);
		} else if matches!(Msg, WM_SIZE | WM_DPICHANGED) {
			round_popup(H, Radius as u32);
		}
		DefSubclassProc(H, Msg, Wp, Lp)
	}

}

fn round_popup(H: HWND, RadiusDip: u32) {

	use windows::Win32::Foundation::RECT;
	use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn};
	use windows::Win32::UI::HiDpi::GetDpiForWindow;
	use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
	unsafe {
		let mut R = RECT::default();
		if GetClientRect(H, &mut R).is_err() || R.right <= 0 || R.bottom <= 0 {
			return;
		}
		let Diameter = ((RadiusDip * GetDpiForWindow(H) + 48) / 96 * 2) as i32;
		let Region = CreateRoundRectRgn(0, 0, R.right + 1, R.bottom + 1, Diameter, Diameter);
		if !Region.is_invalid() && SetWindowRgn(H, Some(Region), false) == 0 {
			let _ = DeleteObject(Region.into());
		}
	}

}

pub fn look_active(Hwnd: isize) {

	use windows::Win32::Foundation::{LPARAM, WPARAM};
	use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_NCACTIVATE};
	unsafe {
		SendMessageW(HWND(Hwnd as *mut _), WM_NCACTIVATE, Some(WPARAM(1)), Some(LPARAM(0)));
	}

}

pub fn set_cloaked(Hwnd: isize, Cloaked: bool) {

	use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
	let V: i32 = Cloaked as i32;
	unsafe {
		let _ = DwmSetWindowAttribute(HWND(Hwnd as *mut _), DWMWA_CLOAK, &V as *const _ as _, std::mem::size_of::<i32>() as u32);
	}

}

pub fn set_system_corners(Hwnd: isize) {

	use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DwmSetWindowAttribute};
	let V = DWMWCP_DEFAULT;
	unsafe {
		let _ = DwmSetWindowAttribute(HWND(Hwnd as *mut _), DWMWA_WINDOW_CORNER_PREFERENCE, &V as *const _ as _, std::mem::size_of_val(&V) as u32);
	}

}

pub fn set_small_corners(Hwnd: isize) {

	use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUNDSMALL, DwmSetWindowAttribute};
	let V = DWMWCP_ROUNDSMALL;
	unsafe {
		let _ = DwmSetWindowAttribute(HWND(Hwnd as *mut _), DWMWA_WINDOW_CORNER_PREFERENCE, &V as *const _ as _, std::mem::size_of_val(&V) as u32);
	}

}

pub fn set_round_corners(Hwnd: isize) {

	use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
	let V = DWMWCP_ROUND;
	unsafe {
		let _ = DwmSetWindowAttribute(HWND(Hwnd as *mut _), DWMWA_WINDOW_CORNER_PREFERENCE, &V as *const _ as _, std::mem::size_of_val(&V) as u32);
	}

}

pub fn set_owner(Hwnd: isize, Owner: isize) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{GWLP_HWNDPARENT, SetWindowLongPtrW};
	unsafe {
		SetWindowLongPtrW(HWND(Hwnd as *mut _), GWLP_HWNDPARENT, Owner);
	}

}

pub fn raise_above_owner(Hwnd: isize) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos};
	let Owner = owner_of(Hwnd);
	let After = if Owner != 0 && owner_chain_topmost(Owner) { HWND_TOPMOST } else { HWND_TOP };
	unsafe {
		let _ = SetWindowPos(HWND(Hwnd as *mut _), Some(After), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
	}

}

pub fn owner_chain_topmost(Hwnd: isize) -> bool {

	let mut H = Hwnd;
	for _ in 0..16 {
		if H == 0 {
			return false;
		}
		if is_topmost(H) {
			return true;
		}
		H = owner_of(H);
	}
	false

}

pub fn enable(Hwnd: isize) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
	unsafe {
		let _ = EnableWindow(HWND(Hwnd as *mut _), true);
	}

}

pub fn hand_foreground(Owner: isize) -> (isize, bool) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
	use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, GA_ROOT, GetAncestor, GetWindowThreadProcessId, SetForegroundWindow};
	unsafe {
		let H = HWND(Owner as *mut _);
		let mut Pid = 0u32;
		GetWindowThreadProcessId(H, Some(&mut Pid));
		if Pid != 0 {
			let _ = AllowSetForegroundWindow(Pid);
		}
		let _ = EnableWindow(H, true);
		let Root = GetAncestor(H, GA_ROOT);
		let Top = if Root.is_invalid() { H } else { Root };
		if Top != H {
			let _ = EnableWindow(Top, true);
		}
		(Top.0 as isize, SetForegroundWindow(Top).as_bool())
	}

}

pub fn close_pending(Hwnd: isize) -> bool {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{MSG, PM_NOREMOVE, PeekMessageW, WM_CLOSE};
	if Hwnd == 0 {
		return false;
	}
	let mut Msg = MSG::default();
	unsafe { PeekMessageW(&mut Msg, Some(HWND(Hwnd as *mut _)), WM_CLOSE, WM_CLOSE, PM_NOREMOVE) }.as_bool()

}

pub fn reveal_workspace(Hwnd: isize) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{IsWindowVisible, SW_SHOW, ShowWindowAsync};
	let Window = HWND(Hwnd as *mut _);
	if Hwnd != 0 && !unsafe { IsWindowVisible(Window) }.as_bool() {
		unsafe { let _ = ShowWindowAsync(Window, SW_SHOW); }
	}

}

pub fn bring_to_front(Hwnd: isize) {
	bring_to_front_inner(Hwnd, true);
}

pub fn bring_to_front_quietly(Hwnd: isize) {
	bring_to_front_inner(Hwnd, false);
}

fn bring_to_front_inner(Hwnd: isize, AltTap: bool) {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
	use windows::Win32::UI::WindowsAndMessaging::{BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, SW_SHOW, SetForegroundWindow, ShowWindow};
	unsafe {
		let H = HWND(Hwnd as *mut _);
		let _ = ShowWindow(H, SW_SHOW);
		if SetForegroundWindow(H).as_bool() && GetForegroundWindow() == H {
			let _ = BringWindowToTop(H);
			return;
		}
		let Front = GetForegroundWindow();
		let Theirs = GetWindowThreadProcessId(Front, None);
		let Mine = GetCurrentThreadId();
		let Attached = Theirs != 0 && Theirs != Mine && AttachThreadInput(Mine, Theirs, true).as_bool();
		let _ = BringWindowToTop(H);
		let _ = SetForegroundWindow(H);
		if Attached {
			let _ = AttachThreadInput(Mine, Theirs, false);
		}
		if AltTap && GetForegroundWindow() != H {
			use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_MENU};
			let Key = |Flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, dwFlags: Flags, ..Default::default() } } };
			let Inputs = [Key(KEYBD_EVENT_FLAGS(0)), Key(KEYEVENTF_KEYUP)];
			SendInput(&Inputs, std::mem::size_of::<INPUT>() as i32);
			let _ = SetForegroundWindow(H);
			let _ = BringWindowToTop(H);
		}
		if GetForegroundWindow() != H {
			use windows::Win32::UI::WindowsAndMessaging::{HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos};
			let Flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
			let WasTopmost = is_topmost(Hwnd);
			let _ = SetWindowPos(H, Some(HWND_TOPMOST), 0, 0, 0, 0, Flags);
			if !WasTopmost {
				let _ = SetWindowPos(H, Some(HWND_NOTOPMOST), 0, 0, 0, 0, Flags);
			}
		}
	}

}

pub fn is_foreground(Hwnd: isize) -> bool {
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize == Hwnd }
}

pub fn screen_color(Hwnd: isize, X: i32, Y0: i32, Y1: i32) -> Option<[u8; 3]> {

	use windows::Win32::Foundation::{HWND, POINT};
	use windows::Win32::Graphics::Gdi::{
		BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
	};
	let H = (Y1 - Y0).max(0);
	if H == 0 {
		return None;
	}
	unsafe {
		let mut P = POINT { x: X, y: Y0 };
		if !ClientToScreen(HWND(Hwnd as *mut _), &mut P).as_bool() {
			return None;
		}
		let Screen = GetDC(None);
		let Mem = CreateCompatibleDC(Some(Screen));
		let Bmp = CreateCompatibleBitmap(Screen, 1, H);
		let Old = SelectObject(Mem, Bmp.into());
		let Copied = BitBlt(Mem, 0, 0, 1, H, Some(Screen), P.x, P.y, SRCCOPY).is_ok();
		let mut Info = BITMAPINFO {
			bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: 1, biHeight: -H, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
			..Default::default()
		};
		let mut Px = vec![0u32; H as usize];
		let Rows = if Copied { GetDIBits(Mem, Bmp, 0, H as u32, Some(Px.as_mut_ptr().cast()), &mut Info, DIB_RGB_COLORS) } else { 0 };
		SelectObject(Mem, Old);
		let _ = DeleteObject(Bmp.into());
		let _ = DeleteDC(Mem);
		ReleaseDC(None, Screen);
		if Rows <= 0 {
			return None;
		}
		let Median = |Shift: u32| {
			let mut V: Vec<u8> = Px.iter().map(|C| (C >> Shift) as u8).collect();
			V.sort_unstable();
			V[V.len() / 2]
		};
		Some([Median(16), Median(8), Median(0)])
	}

}

pub fn describe(Hwnd: isize) -> String {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowTextW, GetWindowThreadProcessId};
	if Hwnd == 0 {
		return "none".into();
	}
	unsafe {
		let H = HWND(Hwnd as *mut _);
		let mut Pid = 0u32;
		GetWindowThreadProcessId(H, Some(&mut Pid));
		let Exe = crate::tasklist::exe_of(Pid).and_then(|P| P.file_name().map(|N| N.to_string_lossy().into_owned())).unwrap_or_else(|| "?".into());
		let mut Class = [0u16; 128];
		let N = GetClassNameW(H, &mut Class);
		let mut Title = [0u16; 128];
		let T = GetWindowTextW(H, &mut Title);
		format!(
			"0x{Hwnd:x} {Exe}[{Pid}] {} '{}'",
			String::from_utf16_lossy(&Class[..N.max(0) as usize]),
			String::from_utf16_lossy(&Title[..T.max(0) as usize])
		)
	}

}

pub fn owner_of(Hwnd: isize) -> isize {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{GW_OWNER, GetWindow};
	unsafe { GetWindow(HWND(Hwnd as *mut _), GW_OWNER).map_or(0, |H| H.0 as isize) }

}

pub fn is_above(a: isize, B: isize) -> Option<bool> {

	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDNEXT, GetTopWindow, GetWindow};
	unsafe {
		let mut H = GetTopWindow(None).ok()?;
		for _ in 0..10_000 {
			let V = H.0 as isize;
			if V == a {
				return Some(true);
			}
			if V == B {
				return Some(false);
			}
			H = GetWindow(HWND(H.0), GW_HWNDNEXT).ok()?;
		}
		None
	}

}

pub fn exists(Hwnd: isize) -> bool {
	unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(windows::Win32::Foundation::HWND(Hwnd as *mut _))).as_bool() }
}

pub fn foreground() -> isize {
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize }
}

pub fn place_behind(Hwnd: isize, Behind: isize) {

	use windows::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos};
	if Behind == 0 || !exists(Behind) {
		return;
	}
	unsafe {
		let _ = SetWindowPos(HWND(Hwnd as *mut _), Some(HWND(Behind as *mut _)), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
	}

}

pub fn set_click_through(Hwnd: isize) {

	use windows::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, WS_EX_TRANSPARENT};
	let H = HWND(Hwnd as *mut _);
	unsafe {
		let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		let _ = SetWindowLongPtrW(H, GWL_EXSTYLE, (Ex | WS_EX_TRANSPARENT.0) as isize);
	}

}

pub fn rect_of(Hwnd: isize) -> Option<[i32; 4]> {

	use windows::Win32::Foundation::RECT;
	use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
	let mut R = RECT::default();
	unsafe { GetWindowRect(HWND(Hwnd as *mut _), &mut R).ok()? };
	Some([R.left, R.top, R.right, R.bottom])

}

pub fn scale_at_screen(X: i32, Y: i32) -> f32 {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
	use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
	unsafe {
		let Mon = MonitorFromPoint(POINT { x: X, y: Y }, MONITOR_DEFAULTTONEAREST);
		let (mut Dx, mut Dy) = (96u32, 96u32);
		if GetDpiForMonitor(Mon, MDT_EFFECTIVE_DPI, &mut Dx, &mut Dy).is_ok() && Dx > 0 {
			Dx as f32 / 96.0
		} else {
			1.0
		}
	}

}

pub fn no_activate_reply(Msg: u32) -> Option<isize> {

	use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEACTIVATE;
	(Msg == WM_MOUSEACTIVATE).then_some(3isize)

}

static NOACTIVATE_PREVIOUS: std::sync::Mutex<Vec<(isize, isize)>> = std::sync::Mutex::new(Vec::new());

fn no_activate_previous(Hwnd: isize) -> Option<isize> {
	NOACTIVATE_PREVIOUS.lock().unwrap_or_else(|P| P.into_inner()).iter().find(|(H, _)| *H == Hwnd).map(|(_, P)| *P)
}

unsafe extern "system" fn no_activate_proc(
	Hwnd: HWND,
	Msg: u32,
	Wp: windows::Win32::Foundation::WPARAM,
	Lp: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {

	use windows::Win32::Foundation::LRESULT;
	use windows::Win32::UI::WindowsAndMessaging::{CallWindowProcW, DefWindowProcW, WM_NCDESTROY, WNDPROC};
	let Key = Hwnd.0 as isize;
	let Some(Prev) = no_activate_previous(Key) else { return unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) } };
	if let Some(Reply) = no_activate_reply(Msg) {
		return LRESULT(Reply);
	}
	if Msg == WM_NCDESTROY {
		NOACTIVATE_PREVIOUS.lock().unwrap_or_else(|P| P.into_inner()).retain(|(H, _)| *H != Key);
	}
	unsafe { CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(Prev), Hwnd, Msg, Wp, Lp) }

}

pub fn answer_no_activate(Hwnd: isize) {

	use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GWLP_WNDPROC, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_EX_NOACTIVATE};
	if Hwnd == 0 || no_activate_previous(Hwnd).is_some() {
		return;
	}
	let H = HWND(Hwnd as *mut _);
	let Ex = unsafe { GetWindowLongPtrW(H, GWL_EXSTYLE) };
	if Ex & WS_EX_NOACTIVATE.0 as isize == 0 {
		unsafe {
			SetWindowLongPtrW(H, GWL_EXSTYLE, Ex | WS_EX_NOACTIVATE.0 as isize);
			let _ = SetWindowPos(H, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
		}
	}
	let Old = unsafe { SetWindowLongPtrW(H, GWLP_WNDPROC, no_activate_proc as *const () as usize as isize) };
	if Old == 0 {
		log::warn!("window: the clicks on {Hwnd:#x} could not be kept from activating it");
		return;
	}
	NOACTIVATE_PREVIOUS.lock().unwrap_or_else(|P| P.into_inner()).push((Hwnd, Old));

}

pub fn raise_no_activate(Hwnd: isize) {

	use windows::Win32::UI::WindowsAndMessaging::{HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos};
	unsafe {
		let _ = SetWindowPos(HWND(Hwnd as *mut _), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
	}

}

pub fn root_window_at_screen_excluding(X: i32, Y: i32, Skip: isize) -> isize {

	use windows::Win32::Foundation::RECT;
	use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
	use windows::Win32::UI::WindowsAndMessaging::{
		GW_HWNDNEXT, GetTopWindow, GetWindow, GetWindowRect, IsIconic, IsWindowVisible, WS_EX_TRANSPARENT,
	};
	unsafe {
		let mut H = GetTopWindow(None).unwrap_or_default();
		while !H.0.is_null() {
			let Raw = H.0 as isize;
			if Raw != Skip && IsWindowVisible(H).as_bool() && !IsIconic(H).as_bool() {
				let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
				if Ex & WS_EX_TRANSPARENT.0 == 0 {
					let mut Cloaked: u32 = 0;
					let _ = DwmGetWindowAttribute(H, DWMWA_CLOAKED, (&mut Cloaked as *mut u32).cast(), std::mem::size_of::<u32>() as u32);
					if Cloaked == 0 {
						let mut R = RECT::default();
						if GetWindowRect(H, &mut R).is_ok() && X >= R.left && X < R.right && Y >= R.top && Y < R.bottom {
							return Raw;
						}
					}
				}
			}
			H = GetWindow(H, GW_HWNDNEXT).unwrap_or_default();
		}
	}
	0

}

pub fn hide(Hwnd: isize) {

	use windows::Win32::UI::WindowsAndMessaging::{SWP_HIDEWINDOW, SWP_NOOWNERZORDER, SWP_NOZORDER};
	unsafe {
		let _ = SetWindowPos(
			HWND(Hwnd as *mut _),
			None,
			0,
			0,
			0,
			0,
			SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE,
		);
	}

}

#[cfg(test)]
#[test]
fn popup_frame_follows_the_client_without_changing_activation() {

	use windows::Win32::Foundation::{POINT, RECT};
	use windows::Win32::Graphics::Gdi::{ClientToScreen, CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion};
	use windows::Win32::UI::WindowsAndMessaging::{
		CreateWindowExW, DestroyWindow, GetClientRect, GetWindowLongPtrW, GetWindowRect, GWL_EXSTYLE, SWP_NOACTIVATE,
		SWP_NOMOVE, SWP_NOZORDER, SetWindowPos, WINDOW_EX_STYLE, WS_CAPTION, WS_CLIPSIBLINGS, WS_EX_NOACTIVATE,
		WS_EX_TOOLWINDOW, WS_EX_WINDOWEDGE, WS_EX_TOPMOST,
	};
	use windows::core::w;
	unsafe {
		for Activation in [WINDOW_EX_STYLE(0), WS_EX_NOACTIVATE] {
			let Ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_WINDOWEDGE | Activation;
			let H = CreateWindowExW(Ex, w!("STATIC"), w!(""), WS_CAPTION | WS_CLIPSIBLINGS, 80, 80, 525, 240, None, None, None, None).unwrap();
			let mut Origin = POINT::default();
			let mut Client = RECT::default();
			GetClientRect(H, &mut Client).unwrap();
			ClientToScreen(H, &mut Origin).ok().unwrap();
			fit_popup_frame(H.0 as isize, 4).unwrap();
			let Mask = WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
			assert_eq!(GetWindowLongPtrW(H, GWL_EXSTYLE) as u32 & Mask.0, Ex.0 & Mask.0);
			for (Width, Height) in [(Client.right, Client.bottom), (612, 480), (320, 120)] {
				if (Width, Height) != (Client.right, Client.bottom) {
					SetWindowPos(H, None, 0, 0, Width, Height, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOZORDER).unwrap();
				}
				let mut Outer = RECT::default();
				GetWindowRect(H, &mut Outer).unwrap();
				assert_eq!((Outer.left, Outer.top), (Origin.x, Origin.y));
				assert_eq!((Outer.right - Outer.left, Outer.bottom - Outer.top), (Width, Height));
				assert_eq!(crate::dock::panel::frame_insets(H.0 as isize), [0; 4]);
				let Region = CreateRectRgn(0, 0, 0, 0);
				GetWindowRgn(H, Region);
				assert!(!PtInRegion(Region, 0, 0).as_bool());
				assert!(PtInRegion(Region, Width - 1, Height / 2).as_bool());
				assert!(PtInRegion(Region, Width / 2, Height - 1).as_bool());
				assert!(!PtInRegion(Region, Width, Height / 2).as_bool());
				let _ = DeleteObject(Region.into());
			}
			DestroyWindow(H).unwrap();
		}
	}

}

#[cfg(test)]
mod hide_tests {
	use std::sync::atomic::{AtomicUsize, Ordering};

	use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
	use windows::Win32::System::LibraryLoader::GetModuleHandleW;
	use windows::Win32::UI::WindowsAndMessaging::{
		CreateWindowExW, DefWindowProcW, DestroyWindow, IsWindowVisible, RegisterClassW, SW_MAXIMIZE, SW_SHOWNA,
		ShowWindow, WINDOW_EX_STYLE, WM_MOVE, WM_SIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
	};
	use windows::core::w;

	static MOVES: AtomicUsize = AtomicUsize::new(0);
	static SIZES: AtomicUsize = AtomicUsize::new(0);

	unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

		if Msg == WM_MOVE {
			MOVES.fetch_add(1, Ordering::SeqCst);
		} else if Msg == WM_SIZE {
			SIZES.fetch_add(1, Ordering::SeqCst);
		}
		unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

	}

	#[test]
	fn hide_takes_a_window_off_screen_without_sending_move_or_size() {

		let Inst = unsafe { GetModuleHandleW(None) }.unwrap();
		let Class = w!("foldwick-hide-test-win");
		let Wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: Inst.into(), lpszClassName: Class, ..Default::default() };
		unsafe { RegisterClassW(&Wc) };

		for ShowCmd in [SW_SHOWNA, SW_MAXIMIZE] {
			let Hwnd = unsafe {
				CreateWindowExW(
					WINDOW_EX_STYLE(0),
					Class,
					w!(""),
					WS_OVERLAPPEDWINDOW,
					80,
					80,
					320,
					240,
					None,
					None,
					Some(Inst.into()),
					None,
				)
			}
			.unwrap();
			unsafe {
				let _ = ShowWindow(Hwnd, ShowCmd);
			}
			assert!(unsafe { IsWindowVisible(Hwnd) }.as_bool());

			MOVES.store(0, Ordering::SeqCst);
			SIZES.store(0, Ordering::SeqCst);
			super::hide(Hwnd.0 as isize);
			let moves = MOVES.load(Ordering::SeqCst);
			let Sizes = SIZES.load(Ordering::SeqCst);
			let Visible = unsafe { IsWindowVisible(Hwnd) }.as_bool();
			unsafe {
				let _ = DestroyWindow(Hwnd);
			}
			assert!(!Visible, "window must be hidden immediately");
			assert_eq!((moves, Sizes), (0, 0), "hide must not synchronously dispatch WM_MOVE or WM_SIZE");
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use windows::Win32::UI::WindowsAndMessaging::WM_MOUSEACTIVATE;

	#[test]
	fn only_mouse_activation_is_refused_and_everything_else_goes_to_the_window() {

		assert_eq!(no_activate_reply(WM_MOUSEACTIVATE), Some(3));
		assert_eq!(no_activate_reply(0x0200 ), None);
		assert_eq!(no_activate_reply(0x0201 ), None);
		assert_eq!(no_activate_reply(0x0204 ), None);
		assert_eq!(no_activate_reply(0), None);

	}
}

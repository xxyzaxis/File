use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use crossbeam_channel::Receiver;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC};
use windows::Win32::System::DataExchange::{COPYDATASTRUCT, GlobalGetAtomNameW};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Shell::SHFreeShared;
use windows::Win32::UI::WindowsAndMessaging::{
	AllowSetForegroundWindow, CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumPropsExW, FindWindowExW, GWL_EXSTYLE, GWL_STYLE,
	FindWindowW, GetClassNameW, GetMessageW, GetPropW, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, HICON, HWND_BROADCAST, HWND_MESSAGE, HWND_TOPMOST, ICONINFO,
	IDC_ARROW, IsWindow, KillTimer, LWA_ALPHA, LoadCursorW, MSG, PM_REMOVE, PeekMessageW, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, RemovePropW,
	SET_WINDOW_POS_FLAGS, SMTO_ABORTIFHUNG, STYLESTRUCT, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageTimeoutW,
	SendNotifyMessageW, SetLayeredWindowAttributes, SetPropW, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, UnregisterClassW, WINDOWPOS, WM_CLOSE,
	WM_COPYDATA, WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ENDSESSION, WM_QUERYENDSESSION, WM_SETTINGCHANGE, WM_STYLECHANGING, WM_TIMER, WM_WINDOWPOSCHANGING, WNDCLASSEXW,
	WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
	GetIconInfo, InSendMessage,
};
use windows::core::{BOOL, PCWSTR, PWSTR, w};

use super::core::{Core, CoreConfig};
use super::host::TrayHostConfig;
use super::handshake::Handshake;
use super::lifecycle::{EXPLORER_WAIT_MAX_POLLS, ExplorerWait, Lifecycle, TICK_MS, props_to_remove, should_mirror_prop, should_wait_for_explorer, wait_for_explorer};
use super::model::IconBitmap;
use super::pixels;
use super::relay::{MsgSender, RelayCore, TrayFinder};
use super::shared::{Shared, bump};
use super::traits::{Broadcast, IconPixels, OwnerSend, Raw, SystemClock, TrayWindow};
use crate::tray_wire::forward::{Method, Outcome, SelfIdentity, WM_TRAY_LOAD_IN_PROC, WindowInfo, method_for, shared_atom_owner_pid};
use crate::tray_wire::TRAY_CLASS;

pub const FORWARD_TIMEOUT_MS: u32 = 4000;

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut c_void)
}

fn exe_file_name(Pid: u32) -> Option<String> {
	unsafe {
		let H = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid).ok()?;
		let mut Buf = [0u16; 1024];
		let mut N = Buf.len() as u32;
		let R = QueryFullProcessImageNameW(H, PROCESS_NAME_WIN32, PWSTR(Buf.as_mut_ptr()), &mut N);
		let _ = CloseHandle(H);
		R.ok()?;
		String::from_utf16_lossy(&Buf[..N as usize]).rsplit(['\\', '/']).next().map(str::to_string)
	}
}

fn class_of(H: HWND) -> Option<String> {

	let mut Buf = [0u16; 128];
	let N = unsafe { GetClassNameW(H, &mut Buf) };
	(N > 0).then(|| String::from_utf16_lossy(&Buf[..N as usize]))

}

pub struct Win32Finder;

impl TrayFinder for Win32Finder {
	fn tray_windows(&self) -> Vec<WindowInfo> {

		let mut Out: Vec<WindowInfo> = Vec::new();
		let mut Seen = [0isize; 64usize];
		let mut SeenLen = 0usize;
		let mut After = HWND::default();
		for _ in 0..64usize {
			let Ok(H) = (unsafe { FindWindowExW(None, Some(After), w!("Shell_TrayWnd"), PCWSTR::null()) }) else {
				break;
			};
			if H.0.is_null() {
				break;
			}
			After = H;
			let raw = H.0 as isize;
			if Seen[..SeenLen].contains(&raw) {
				break;
			}
			Seen[SeenLen] = raw;
			SeenLen += 1;
			if let Some(Class) = class_of(H)
				&& Class == TRAY_CLASS
			{
				let mut Pid = 0u32;
				unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
				Out.push(WindowInfo { hwnd: raw, class: Class, pid: Pid, exe: exe_file_name(Pid) });
			}
		}
		Out

	}

	fn is_tray_window(&self, Hwnd: isize) -> bool {

		let H = hwnd_of(Hwnd);
		unsafe { IsWindow(Some(H)).as_bool() }.then(|| class_of(H)).flatten().is_some_and(|C| C == TRAY_CLASS)

	}
}

fn first_tray_hwnd() -> Option<isize> {

	let H = unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.ok()?;
	Some(H.0 as isize)

}

pub struct Win32Sender {
	pub timeout_ms: u32,
}

impl MsgSender for Win32Sender {
	fn send(&self, Target: isize, raw: Raw) -> Outcome {

		let H = hwnd_of(Target);
		unsafe {
			if !IsWindow(Some(H)).as_bool() {
				return Outcome::TargetGone;
			}
			let mut Result = 0usize;
			let R = SendMessageTimeoutW(H, raw.msg, WPARAM(raw.wparam), LPARAM(raw.lparam), SMTO_ABORTIFHUNG, self.timeout_ms, Some(&mut Result));
			if R.0 != 0 {
				Outcome::Delivered(Result as isize)
			} else if IsWindow(Some(H)).as_bool() {
				Outcome::TimedOut
			} else {
				Outcome::TargetGone
			}
		}

	}

	fn send_without_waiting(&self, Target: isize, raw: Raw) -> Outcome {

		let H = hwnd_of(Target);
		unsafe {
			if !IsWindow(Some(H)).as_bool() {
				return Outcome::TargetGone;
			}
			let _ = SendMessageTimeoutW(H, raw.msg, WPARAM(raw.wparam), LPARAM(raw.lparam), SMTO_ABORTIFHUNG, 0, None);
			if IsWindow(Some(H)).as_bool() {
				Outcome::Posted
			} else {
				Outcome::TargetGone
			}
		}

	}

	fn post(&self, Target: isize, raw: Raw) -> bool {
		unsafe { PostMessageW(Some(hwnd_of(Target)), raw.msg, WPARAM(raw.wparam), LPARAM(raw.lparam)) }.is_ok()
	}
}

pub struct Win32Owners;

impl OwnerSend for Win32Owners {
	fn is_window(&self, Hwnd: isize) -> bool {
		unsafe { IsWindow(Some(hwnd_of(Hwnd))).as_bool() }
	}

	fn owner_pid(&self, Hwnd: isize) -> Option<u32> {

		let mut Pid = 0u32;
		let Tid = unsafe { GetWindowThreadProcessId(hwnd_of(Hwnd), Some(&mut Pid)) };
		(Tid != 0 && Pid != 0).then_some(Pid)

	}

	fn owner_exe(&self, Pid: u32) -> Option<String> {
		exe_file_name(Pid)
	}

	fn allow_foreground(&self, Pid: u32) {
		let _ = unsafe { AllowSetForegroundWindow(Pid) };
	}

	fn send_notify(&self, Hwnd: isize, Msg: u32, Wparam: usize, Lparam: isize) -> bool {
		match unsafe { SendNotifyMessageW(hwnd_of(Hwnd), Msg, WPARAM(Wparam), LPARAM(Lparam)) } {
			Ok(()) => true,
			Err(E) => {
				static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
				if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
					log::warn!("tray host: a message for an icon's program could not be sent (said once in a run): {E}");
				}
				false
			}
		}
	}
}

pub struct Win32Broadcast {
	pub taskbar_created: u32,
}

impl Broadcast for Win32Broadcast {
	fn taskbar_created(&mut self) {
		if self.taskbar_created != 0 {
			unsafe {
				let _ = SendNotifyMessageW(HWND_BROADCAST, self.taskbar_created, WPARAM(0), LPARAM(0));
			}
			let Told = tell_message_only_windows(self.taskbar_created);
			log::info!("tray host: TaskbarCreated also sent to {Told} message-only windows");
		}
	}
}

fn tell_message_only_windows(Msg: u32) -> usize {

	let Own = std::process::id();
	let mut Told = 0;
	let mut After = HWND::default();
	for _ in 0..4096 {
		let Ok(H) = (unsafe { FindWindowExW(Some(HWND_MESSAGE), Some(After), PCWSTR::null(), PCWSTR::null()) }) else { break };
		if H.0.is_null() {
			break;
		}
		After = H;
		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(H, Some(&mut Pid)) };
		if Pid != 0 && Pid != Own && unsafe { SendNotifyMessageW(H, Msg, WPARAM(0), LPARAM(0)) }.is_ok() {
			Told += 1;
		}
	}
	Told

}

pub struct Win32Pixels;

fn bitmap_size(H: HBITMAP) -> Option<(u32, u32)> {

	let mut Bm = BITMAP::default();
	let N = unsafe { GetObjectW(HGDIOBJ(H.0), size_of::<BITMAP>() as i32, Some(&mut Bm as *mut _ as *mut _)) };
	(N != 0 && Bm.bmWidth > 0 && Bm.bmHeight > 0).then_some((Bm.bmWidth as u32, Bm.bmHeight as u32))

}

fn dib32(Bmp: HBITMAP, W: u32, Rows: u32) -> Option<Vec<u8>> {

	let mut Data = vec![0u8; (W as usize).checked_mul(Rows as usize)?.checked_mul(4)?];
	let mut Bmi = BITMAPINFO {
		bmiHeader: BITMAPINFOHEADER {
			biSize: size_of::<BITMAPINFOHEADER>() as u32,
			biWidth: W as i32,
			biHeight: -(Rows as i32),
			biPlanes: 1,
			biBitCount: 32,
			biCompression: BI_RGB.0,
			..Default::default()
		},
		..Default::default()
	};
	unsafe {
		let Dc = GetDC(None);
		let Lines = GetDIBits(Dc, Bmp, 0, Rows, Some(Data.as_mut_ptr() as *mut _), &mut Bmi, DIB_RGB_COLORS);
		ReleaseDC(None, Dc);
		(Lines as u32 == Rows).then_some(Data)
	}

}

fn read_icon(Hicon: isize) -> Option<IconBitmap> {

	let Icon = HICON(Hicon as *mut c_void);
	let mut Ii = ICONINFO::default();
	unsafe { GetIconInfo(Icon, &mut Ii) }.ok()?;
	let Result = (|| {
		if !Ii.hbmColor.is_invalid() {
			let (W, H) = bitmap_size(Ii.hbmColor)?;
			if W > pixels::MAX_SOURCE_PX || H > pixels::MAX_SOURCE_PX {
				return None;
			}
			let Color = dib32(Ii.hbmColor, W, H)?;
			let Mask = if Ii.hbmMask.is_invalid() { None } else { dib32(Ii.hbmMask, W, H) };
			let Bgra = pixels::from_color_and_mask(&Color, Mask.as_deref(), W, H)?;
			pixels::to_icon_bitmap(Bgra, W, H)
		} else {
			let (W, Rows) = bitmap_size(Ii.hbmMask)?;
			let H = Rows / 2;
			if H == 0 || W > pixels::MAX_SOURCE_PX || H > pixels::MAX_SOURCE_PX {
				return None;
			}
			let Mask = dib32(Ii.hbmMask, W, H * 2)?;
			let Bgra = pixels::from_monochrome(&Mask, W, H)?;
			pixels::to_icon_bitmap(Bgra, W, H)
		}
	})();
	unsafe {
		if !Ii.hbmColor.is_invalid() {
			let _ = DeleteObject(HGDIOBJ(Ii.hbmColor.0));
		}
		if !Ii.hbmMask.is_invalid() {
			let _ = DeleteObject(HGDIOBJ(Ii.hbmMask.0));
		}
	}
	Result

}

impl IconPixels for Win32Pixels {
	fn read(&self, Hicon: isize) -> Option<IconBitmap> {

		if Hicon == 0 {
			return None;
		}
		read_icon(Hicon)

	}
}

fn explorer_props(Explorer: HWND) -> Vec<(Vec<u16>, isize)> {

	unsafe extern "system" fn cb(_: HWND, Name: PCWSTR, Data: HANDLE, User: usize) -> BOOL {

		if (Name.0 as usize) <= 0xFFFF || Name.0.is_null() {
			return BOOL(1);
		}
		let Out = unsafe { &mut *(User as *mut Vec<(Vec<u16>, isize)>) };
		let mut V = Vec::new();
		let mut P = Name.0;
		unsafe {
			while *P != 0 && V.len() < 256 {
				V.push(*P);
				P = P.add(1);
			}
		}
		V.push(0);
		Out.push((V, Data.0 as isize));
		BOOL(1)

	}
	let mut Out: Vec<(Vec<u16>, isize)> = Vec::new();
	unsafe {
		EnumPropsExW(Explorer, Some(cb), LPARAM(&mut Out as *mut _ as isize));
	}
	Out

}

#[derive(Clone, Debug, Default)]
pub struct TrayWindowFacts {
	pub rect: [i32; 4],
	pub ex_style: u32,
	pub visible: bool,
	pub child_rect: Option<[i32; 4]>,
	pub props: Vec<String>,
}

pub fn read_only_facts(Hwnd: isize) -> TrayWindowFacts {

	use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
	let H = hwnd_of(Hwnd);
	let mut F = TrayWindowFacts::default();
	unsafe {
		let mut R = RECT::default();
		if GetWindowRect(H, &mut R).is_ok() {
			F.rect = [R.left, R.top, R.right, R.bottom];
		}
		F.ex_style = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
		F.visible = IsWindowVisible(H).as_bool();
		if let Ok(C) = FindWindowExW(Some(H), None, w!("TrayNotifyWnd"), PCWSTR::null()) {
			let mut Cr = RECT::default();
			if GetWindowRect(C, &mut Cr).is_ok() {
				F.child_rect = Some([Cr.left, Cr.top, Cr.right, Cr.bottom]);
			}
		}
	}
	F.props = explorer_props(H).into_iter().map(|(Name, _)| String::from_utf16_lossy(&Name[..Name.len().saturating_sub(1)])).collect();
	F

}

pub fn taskbar_created_id() -> u32 {
	unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}

pub struct Win32Window {
	hwnd: Option<HWND>,
	child: Option<HWND>,
	band: Option<HWND>,
	visible: bool,
	props: Vec<Vec<u16>>,
	class_registered: bool,
}

impl Win32Window {
	pub fn new(Visible: bool) -> Win32Window {
		Win32Window { hwnd: None, child: None, band: None, visible: Visible, props: Vec::new(), class_registered: false }
	}

	pub fn destroy_window(&mut self) {
		unsafe {
			if let Some(H) = self.hwnd.take() {
				let mut Qmsg = MSG::default();
				while PeekMessageW(&mut Qmsg, Some(H), WM_TRAY_LOAD_IN_PROC, WM_TRAY_LOAD_IN_PROC, PM_REMOVE).as_bool() {
					reclaim_own_shared_handle(Qmsg.lParam.0);
				}
				for Name in self.props.drain(..) {
					let _ = RemovePropW(H, PCWSTR(Name.as_ptr()));
				}
				self.child = None;
				let _ = DestroyWindow(H);
			}
			if let Some(B) = self.band.take() {
				let _ = DestroyWindow(B);
				EXPLORER_BAND.with(|E| E.set(0));
				crate::dock::badges::clear();
			}
		}
	}
}

impl TrayWindow for Win32Window {
	fn create(&mut self) -> Result<(), String> {

		if self.hwnd.is_some() {
			return Ok(());
		}
		unsafe {
			let Hinst = GetModuleHandleW(None).map_err(|E| format!("module handle: {E}"))?;
			let Arrow = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
			let Class = w!("Shell_TrayWnd");
			let Wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_DBLCLKS, lpfnWndProc: Some(wndproc), hInstance: Hinst.into(), hCursor: Arrow, lpszClassName: Class, ..Default::default() };
			if RegisterClassExW(&Wc) == 0 && windows::Win32::Foundation::GetLastError() != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS {
				return Err(format!("RegisterClassExW: {}", windows::core::Error::from_thread()));
			}
			let ChildClass = w!("TrayNotifyWnd");
			let Cc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(child_proc), hInstance: Hinst.into(), hCursor: Arrow, lpszClassName: ChildClass, ..Default::default() };
			let _ = RegisterClassExW(&Cc);
			self.class_registered = true;
			let Hwnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, Class, w!(""), WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS, 0, 0, 1, 1, None, None, Some(Hinst.into()), None)
				.map_err(|E| format!("CreateWindowExW: {E}"))?;
			self.hwnd = Some(Hwnd);
			self.child = CreateWindowExW(Default::default(), ChildClass, w!(""), WS_CHILD, 0, 0, 1, 1, Some(Hwnd), None, Some(Hinst.into()), None).ok();
			let Bc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(band_proc), hInstance: Hinst.into(), lpszClassName: BAND_CLASS_W, ..Default::default() };
			let _ = RegisterClassExW(&Bc);
			self.band = CreateWindowExW(Default::default(), BAND_CLASS_W, w!(""), Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(Hinst.into()), None)
				.map_err(|E| log::warn!("tray host: no taskband window, so no badges: {E}"))
				.ok();
			if self.visible {
				let Ex = GetWindowLongPtrW(Hwnd, GWL_EXSTYLE);
				SetWindowLongPtrW(Hwnd, GWL_EXSTYLE, Ex | (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize);
				let _ = SetLayeredWindowAttributes(Hwnd, Default::default(), 1, LWA_ALPHA);
				let _ = ShowWindow(Hwnd, SW_SHOWNOACTIVATE);
			}
		}
		Ok(())

	}

	fn destroy(&mut self) {

		self.destroy_window();
		unsafe {
			if self.class_registered {
				self.class_registered = false;
				if let Ok(Hinst) = GetModuleHandleW(None) {
					let _ = UnregisterClassW(CHILD_CLASS_W, Some(Hinst.into()));
					let _ = UnregisterClassW(BAND_CLASS_W, Some(Hinst.into()));
					let _ = UnregisterClassW(w!("Shell_TrayWnd"), Some(Hinst.into()));
				}
			}
		}

	}

	fn is_first(&mut self) -> bool {
		self.hwnd.is_some_and(|H| first_tray_hwnd() == Some(H.0 as isize))
	}

	fn raise(&mut self) {
		if let Some(H) = self.hwnd {
			unsafe {
				let _ = SetWindowPos(H, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
			}
		}
	}

	fn mirror(&mut self, ExplorerTray: Option<isize>) {

		let Some(Me) = self.hwnd else { return };
		let Some(T) = ExplorerTray else {
			EXPLORER_BAND.with(|E| E.set(0));
			if let Some((_, R)) = super::appbar_server::AppBarServer::band(&Win32AppBar) {
				unsafe {
					let _ = SetWindowPos(Me, None, R.left, R.top, R.right - R.left, R.bottom - R.top, SWP_NOACTIVATE | SWP_NOZORDER);
				}
			}
			let mut Name = TASKBAND_W.to_vec();
			Name.push(0);
			let Value = self.band.map_or(0, |B| B.0 as isize);
			unsafe {
				let Now = GetPropW(Me, PCWSTR(Name.as_ptr())).0 as isize;
				if Value == 0 {
					if Now != 0 {
						let _ = RemovePropW(Me, PCWSTR(Name.as_ptr()));
						self.props.retain(|P| *P != Name);
					}
				} else if Now != Value && SetPropW(Me, PCWSTR(Name.as_ptr()), Some(HANDLE(Value as *mut c_void))).is_ok() && !self.props.contains(&Name) {
					self.props.push(Name);
				}
			}
			return;
		};
		let Ex = hwnd_of(T);
		unsafe {
			let mut R = RECT::default();
			if GetWindowRect(Ex, &mut R).is_ok() {
				let _ = SetWindowPos(Me, None, R.left, R.top, (R.right - R.left).max(1), (R.bottom - R.top).max(1), SWP_NOZORDER | SWP_NOACTIVATE);
				if let (Some(Child), Ok(Ec)) = (self.child, FindWindowExW(Some(Ex), None, w!("TrayNotifyWnd"), PCWSTR::null())) {
					let mut Cr = RECT::default();
					if GetWindowRect(Ec, &mut Cr).is_ok() {
						let _ = SetWindowPos(Child, None, Cr.left - R.left, Cr.top - R.top, (Cr.right - Cr.left).max(1), (Cr.bottom - Cr.top).max(1), SWP_NOZORDER | SWP_NOACTIVATE);
					}
				}
			}
			let Theirs = explorer_props(Ex);
			let TheirNames: Vec<Vec<u16>> = Theirs.iter().map(|(N, _)| N.clone()).collect();
			for Gone in props_to_remove(&self.props, &TheirNames) {
				let _ = RemovePropW(Me, PCWSTR(Gone.as_ptr()));
				self.props.retain(|P| *P != Gone);
			}
			for (Name, Value) in Theirs {
				if !should_mirror_prop(&String::from_utf16_lossy(&Name[..Name.len().saturating_sub(1)])) {
					continue;
				}
				let Value = if Name[..Name.len().saturating_sub(1)] == *TASKBAND_W {
					EXPLORER_BAND.with(|E| E.set(Value));
					crate::dock::badges::taskband(crate::dock::badges::enabled(), self.band.map_or(0, |B| B.0 as isize), Value)
				} else {
					Value
				};
				let Now = GetPropW(Me, PCWSTR(Name.as_ptr()));
				if Now.0 as isize != Value && SetPropW(Me, PCWSTR(Name.as_ptr()), Some(HANDLE(Value as *mut c_void))).is_ok() && !self.props.contains(&Name) {
					self.props.push(Name);
				}
			}
		}

	}

	fn hwnd(&self) -> Option<isize> {
		self.hwnd.map(|H| H.0 as isize)
	}
}

const CHILD_CLASS_W: PCWSTR = w!("TrayNotifyWnd");
const BAND_CLASS_W: PCWSTR = w!("FoldwickTaskband");
const TASKBAND_W: &[u16] = &[84, 97, 115, 107, 98, 97, 110, 100, 72, 87, 78, 68];

thread_local! {
	static EXPLORER_BAND: Cell<isize> = const { Cell::new(0) };
}

unsafe extern "system" fn band_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	if Msg < 0x0400 && Msg != WM_COPYDATA {
		return unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) };
	}
	let Explorer = EXPLORER_BAND.with(Cell::get);
	let mut Answer = 0usize;
	if Explorer != 0 {
		unsafe {
			if InSendMessage().as_bool() || Msg == WM_COPYDATA {
				let _ = SendMessageTimeoutW(hwnd_of(Explorer), Msg, Wp, Lp, SMTO_ABORTIFHUNG, FORWARD_TIMEOUT_MS, Some(&mut Answer));
			} else {
				let _ = PostMessageW(Some(hwnd_of(Explorer)), Msg, Wp, Lp);
			}
		}
	}
	if Msg == crate::dock::badges::MSG_OVERLAY && crate::dock::badges::enabled() {
		let _ = catch_unwind(|| {
			let Picture = if Lp.0 == 0 { None } else { read_icon(Lp.0) };
			crate::dock::badges::overlay(Wp.0 as isize, Picture, |H| unsafe { IsWindow(Some(hwnd_of(H))).as_bool() });
		});
	}
	LRESULT(Answer as isize)

}

thread_local! {
	static CORE: RefCell<Option<Rc<Core>>> = const { RefCell::new(None) };
	static LIFE: RefCell<Option<Lifecycle<Win32Window, Win32Broadcast>>> = const { RefCell::new(None) };
	static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
	static ALLOW_VISIBLE: Cell<bool> = const { Cell::new(false) };
}

fn window_pos_changing_flags(Flags: u32, AllowVisible: bool) -> u32 {
	if AllowVisible { Flags } else { Flags & !SWP_SHOWWINDOW.0 }
}

fn style_changing_bits(StyleNew: u32, AllowVisible: bool) -> u32 {
	if AllowVisible { StyleNew } else { StyleNew & !WS_VISIBLE.0 }
}

fn core_rc() -> Option<Rc<Core>> {
	CORE.with(|C| C.try_borrow().ok().and_then(|G| G.clone()))
}

unsafe extern "system" fn child_proc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
}

unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {
	match catch_unwind(AssertUnwindSafe(|| wndproc_inner(Hwnd, Msg, Wp, Lp))) {
		Ok(R) => R,
		Err(_) => {
			log::error!("tray host: the window procedure panicked (message {Msg:#x}); the message is dropped");
			match Msg {
				WM_COPYDATA => LRESULT(0),
				_ => unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) },
			}
		}
	}
}

fn wndproc_inner(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Tc = TASKBAR_CREATED.with(Cell::get);
	match Msg {
		WM_WINDOWPOSCHANGING => {
			let Pos = Lp.0 as *mut WINDOWPOS;
			if !Pos.is_null() {
				let Pos = unsafe { &mut *Pos };
				Pos.flags = SET_WINDOW_POS_FLAGS(window_pos_changing_flags(Pos.flags.0, ALLOW_VISIBLE.with(Cell::get)));
			}
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
		}
		WM_STYLECHANGING if (Wp.0 as i32) == GWL_STYLE.0 => {
			let St = Lp.0 as *mut STYLESTRUCT;
			if !St.is_null() {
				let St = unsafe { &mut *St };
				St.styleNew = style_changing_bits(St.styleNew, ALLOW_VISIBLE.with(Cell::get));
			}
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
		}
		WM_COPYDATA => {
			let Some(core) = core_rc() else { return LRESULT(0) };
			let Cds = Lp.0 as *const COPYDATASTRUCT;
			if Cds.is_null() {
				return LRESULT(0);
			}
			let (DwData, Cb, Ptr) = unsafe { ((*Cds).dwData, (*Cds).cbData as usize, (*Cds).lpData as *const u8) };
			let Bytes: &[u8] = if Cb == 0 || Ptr.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(Ptr, Cb) } };
			let Answer = core.on_copydata(DwData, Bytes, Raw { msg: Msg, wparam: Wp.0, lparam: Lp.0 });
			let Raised = LIFE.with(|L| L.try_borrow_mut().ok().and_then(|mut G| G.as_mut().map(|Life| Life.keep_first()))).unwrap_or(false);
			if Raised {
				bump(&core.shared.counters.raised);
			}
			LRESULT(Answer)
		}
		WM_TIMER if Wp.0 == 1usize => {
			tick();
			LRESULT(0)
		}
		WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
			let Explorer = core_rc().and_then(|C| C.explorer_tray());
			LIFE.with(|L| {
				if let Ok(mut G) = L.try_borrow_mut()
					&& let Some(Life) = G.as_mut()
				{
					Life.window_mut().mirror(Explorer);
				}
			});
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
		}
		WM_QUERYENDSESSION => LRESULT(1),
		WM_ENDSESSION => {
			if Wp.0 != 0 {
				destroy_own(Hwnd);
			}
			LRESULT(0)
		}
		WM_CLOSE => {
			destroy_own(Hwnd);
			LRESULT(0)
		}
		WM_DESTROY => {
			unsafe {
				let _ = KillTimer(Some(Hwnd), 1usize);
				PostQuitMessage(0);
			}
			LRESULT(0)
		}
		M if Tc != 0 && M == Tc => {
			if let Some(core) = core_rc() {
				core.on_taskbar_created();
				let Explorer = core.explorer_tray();
				LIFE.with(|L| {
					if let Ok(mut G) = L.try_borrow_mut()
						&& let Some(Life) = G.as_mut()
					{
						Life.on_taskbar_created(Explorer);
					}
				});
			}
			LRESULT(0)
		}
		_ => match method_for(Msg, Tc) {
			Method::Local => {
				note_local(Msg);
				unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
			}
			M => {
				let Ans = match core_rc() {
					Some(core) => core.on_other(Raw { msg: Msg, wparam: Wp.0, lparam: Lp.0 }, M),
					None => 0,
				};
				if Msg == WM_TRAY_LOAD_IN_PROC {
					reclaim_own_shared_handle(Lp.0);
				}
				LRESULT(Ans)
			}
		},
	}

}

fn reclaim_own_shared_handle(Lparam: isize) -> bool {

	let raw = Lparam as usize;
	if !(0xC000..=0xFFFF).contains(&raw) {
		return false;
	}
	let mut Buf = [0u16; 64];
	let Len = unsafe { GlobalGetAtomNameW(raw as u16, &mut Buf) } as usize;
	if Len == 0 || Len >= Buf.len() {
		return false;
	}
	let Ok(Name) = String::from_utf16(&Buf[..Len]) else {
		return false;
	};
	let OwnPid = std::process::id();
	if shared_atom_owner_pid(&Name) != Some(OwnPid) {
		return false;
	}
	unsafe { SHFreeShared(HANDLE(raw as *mut c_void), OwnPid).is_ok() }

}

fn destroy_own(Hwnd: HWND) {

	let Done = LIFE.with(|L| match L.try_borrow_mut() {
		Ok(mut G) => match G.as_mut() {
			Some(Life) => {
				Life.window_mut().destroy_window();
				true
			}
			None => false,
		},
		Err(_) => false,
	});
	if !Done {
		unsafe {
			let _ = DestroyWindow(Hwnd);
		}
	}

}

fn note_local(Msg: u32) {

	let Some(core) = core_rc() else { return };
	let C = &core.shared.counters;
	if Msg >= 0xC000 {
		bump(&C.local_registered);
	} else if unsafe { InSendMessage() }.as_bool() {
		bump(&C.local_sent_by_others);
	}

}

fn tick() {

	let Some(core) = core_rc() else { return };
	core.shared.beat();
	core.end_unshown_balloons();
	let NeedExplorer = LIFE.with(|L| L.try_borrow().ok().and_then(|G| G.as_ref().map(|Life| Life.next_tick_mirrors())).unwrap_or(false));
	let Explorer = if NeedExplorer { core.explorer_tray() } else { None };
	let Work = LIFE.with(|L| L.try_borrow_mut().ok().and_then(|mut G| G.as_mut().map(|Life| Life.tick(Explorer))));
	if let Some(Work) = Work
		&& Work.raised
	{
		bump(&core.shared.counters.raised);
	}
	if let Some(Work) = Work
		&& Work.sweep
	{
		let N = core.sweep();
		if N > 0 {
			log::debug!("tray host: {N} icon(s) dropped, their windows are gone");
		}
	}

}

static RUNNING: AtomicBool = AtomicBool::new(false);

pub(crate) fn spawn(Cfg: &TrayHostConfig, shared: Arc<Shared>, Hs: Arc<Handshake>) -> Result<(JoinHandle<()>, Receiver<()>), String> {

	if RUNNING.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
		return Err("a tray host is already running in this process".into());
	}
	let (ReadyTx, ReadyRx) = crossbeam_channel::bounded::<Result<(), String>>(1);
	let (DoneTx, DoneRx) = crossbeam_channel::bounded::<()>(1);
	let Cfg = Cfg.clone();
	let HsThread = Hs.clone();
	let Spawned = std::thread::Builder::new().name("fw-tray-host".into()).spawn(move || {
		let R = catch_unwind(AssertUnwindSafe(|| host_thread(&Cfg, shared, &HsThread, &ReadyTx)));
		if R.is_err() {
			let _ = ReadyTx.send(Err("the tray host thread panicked".into()));
		}
		HsThread.cleared();
		RUNNING.store(false, Ordering::SeqCst);
		let _ = DoneTx.send(());
	});
	let Handle = match Spawned {
		Ok(H) => H,
		Err(E) => {
			RUNNING.store(false, Ordering::SeqCst);
			return Err(format!("cannot start the tray host thread: {E}"));
		}
	};
	match ReadyRx.recv_timeout(std::time::Duration::from_secs(5)) {
		Ok(Ok(())) => Ok((Handle, DoneRx)),
		Ok(Err(E)) => Err(E),
		Err(_) => {
			request_close(Hs.give_up());
			Err("the tray host did not start in time".into())
		}
	}

}

pub(crate) fn request_close(Hwnd: isize) {
	if Hwnd != 0 {
		unsafe {
			let _ = PostMessageW(Some(hwnd_of(Hwnd)), WM_CLOSE, WPARAM(0), LPARAM(0));
		}
	}
}

fn host_thread(Cfg: &TrayHostConfig, shared: Arc<Shared>, Hs: &Handshake, Ready: &crossbeam_channel::Sender<Result<(), String>>) {

	unsafe {
		let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
	}
	if Hs.gave_up() {
		return;
	}
	let Tc = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
	TASKBAR_CREATED.with(|C| C.set(Tc));
	ALLOW_VISIBLE.with(|V| V.set(Cfg.visible));
	let Exe = std::env::current_exe().ok().and_then(|P| P.file_name().map(|N| N.to_string_lossy().into_owned())).unwrap_or_else(|| "foldwick.exe".into());
	let Relay = RelayCore::new(Win32Finder, Win32Sender { timeout_ms: FORWARD_TIMEOUT_MS }, SelfIdentity { hwnd: 0, pid: std::process::id(), exe: Exe });
	let CoreCfg = CoreConfig {
		log_only: Cfg.log_only,
		rect_packing: if Cfg.log_only { None } else { Cfg.rect_packing },
		answer_first_add_as_explorer: std::env::var("FOLDWICK_TRAY_ANSWER_AS_EXPLORER").is_ok_and(|V| V.trim() == "1"),
	};
	let core = Rc::new(Core::new(shared, CoreCfg, Box::new(Relay), Box::new(Win32Pixels), Arc::new(Win32Owners), Box::new(SystemClock)));
	core.set_appbar_server(Box::new(Win32AppBar));
	CORE.with(|C| *C.borrow_mut() = Some(core.clone()));
	let mut Life = Lifecycle::new(Win32Window::new(Cfg.visible), Win32Broadcast { taskbar_created: Tc }, Cfg.broadcast_on_start);
	let ShellMode = std::env::var_os(crate::shellhost::ready::VAR).is_some();
	let mut Explorer = if ShellMode { core.explorer_tray() } else { ready_explorer_tray(&core) };
	let mut ReadySent = false;
	if should_wait_for_explorer(ShellMode, Explorer) {
		let _ = Ready.send(Ok(()));
		ReadySent = true;
		log::info!("tray host: waiting for Explorer's tray window before creating ours");
		match wait_for_explorer(
			EXPLORER_WAIT_MAX_POLLS,
			|| ready_explorer_tray(&core),
			|| core.shared.beat(),
			|| Hs.wait_gave_up(std::time::Duration::from_millis(u64::from(TICK_MS))),
		) {
			ExplorerWait::Found(H) => {
				Explorer = Some(H);
			}
			ExplorerWait::Cancelled => {
				CORE.with(|C| *C.borrow_mut() = None);
				log::info!("tray host: stopped while waiting for Explorer's tray window");
				return;
			}
			ExplorerWait::TimedOut => {
				Explorer = core.explorer_tray();
				log::warn!("tray host: Explorer's tray window did not appear in time; starting without it");
			}
		}
	}
	if Hs.gave_up() {
		CORE.with(|C| *C.borrow_mut() = None);
		return;
	}
	if let Err(E) = Life.start(Explorer) {
		if !ReadySent {
			let _ = Ready.send(Err(E));
		} else {
			log::warn!("tray host: could not start after waiting for Explorer: {E}");
		}
		CORE.with(|C| *C.borrow_mut() = None);
		return;
	}
	let Me = Life.window().hwnd().unwrap_or(0);
	core.set_self(Me);
	LIFE.with(|L| *L.borrow_mut() = Some(Life));
	let ClosedMeanwhile = Hs.published(Me);
	log::info!(
		"tray host: window made{}; Explorer's tray window {}",
		if Cfg.log_only { " (log-only: no picture or label is read)" } else { "" },
		if Explorer.is_some() { "found" } else { "not found" }
	);
	unsafe {
		SetTimer(Some(hwnd_of(Me)), 1usize, TICK_MS, None);
	}
	if ClosedMeanwhile {
		request_close(Me);
	}
	if !ReadySent {
		let _ = Ready.send(Ok(()));
	}

	unsafe {
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	}

	LIFE.with(|L| {
		if let Some(mut Life) = L.borrow_mut().take() {
			Life.stop();
		}
	});
	CORE.with(|C| *C.borrow_mut() = None);
	ALLOW_VISIBLE.with(|V| V.set(false));
	log::info!("tray host: window destroyed, programs asked to add their icons again");

}

fn ready_explorer_tray(core: &Core) -> Option<isize> {

	let Hwnd = core.explorer_tray()?;
	let mut Prop = TASKBAND_W.to_vec();
	Prop.push(0);
	let HasTaskband = unsafe { !GetPropW(hwnd_of(Hwnd), PCWSTR(Prop.as_ptr())).0.is_null() };
	HasTaskband.then_some(Hwnd)

}

#[cfg(test)]
mod gdi_tests {
	use super::*;
	use windows::Win32::Graphics::Gdi::CreateBitmap;
	use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon};

	unsafe fn make_icon(Color: Option<(&[u8], i32, i32)>, MaskBits: &[u8], MaskW: i32, MaskH: i32) -> HICON {
		unsafe {
			let HbmMask = CreateBitmap(MaskW, MaskH, 1, 1, Some(MaskBits.as_ptr() as *const _));
			let HbmColor = match Color {
				Some((Px, W, H)) => CreateBitmap(W, H, 1, 32, Some(Px.as_ptr() as *const _)),
				None => HBITMAP::default(),
			};
			let Ii = ICONINFO { fIcon: BOOL(1), xHotspot: 0, yHotspot: 0, hbmMask: HbmMask, hbmColor: HbmColor };
			let Icon = CreateIconIndirect(&Ii).expect("an icon from two bitmaps");
			let _ = DeleteObject(HGDIOBJ(HbmMask.0));
			if !HbmColor.is_invalid() {
				let _ = DeleteObject(HGDIOBJ(HbmColor.0));
			}
			Icon
		}
	}

	#[test]
	fn a_colour_icon_with_alpha_is_read_back() {

		let mut Px = vec![0u8; 16 * 16 * 4];
		for Y in 0..16 {
			for X in 0..16 {
				let O = (Y * 16 + X) * 4;
				if X < 8 {
					Px[O..O + 4].copy_from_slice(&[0, 0, 255, 255]);
				}
			}
		}
		let Mask = vec![0u8; 2 * 16];
		let Icon = unsafe { make_icon(Some((&Px, 16, 16)), &Mask, 16, 16) };
		let Bmp = read_icon(Icon.0 as isize).expect("the picture");
		unsafe {
			let _ = DestroyIcon(Icon);
		}
		assert_eq!((Bmp.width, Bmp.height), (16, 16));
		assert_eq!(&Bmp.bgra[0..4], &[0, 0, 255, 255], "left pixel: opaque red");
		assert_eq!(Bmp.bgra[(15 * 4) + 3], 0, "right pixel: transparent");

	}

	#[test]
	fn a_large_icon_is_shrunk_to_64() {

		let Px = vec![200u8; 128 * 128 * 4];
		let Mask = vec![0u8; 16 * 128];
		let Icon = unsafe { make_icon(Some((&Px, 128, 128)), &Mask, 128, 128) };
		let Bmp = read_icon(Icon.0 as isize).expect("the picture");
		unsafe {
			let _ = DestroyIcon(Icon);
		}
		assert_eq!((Bmp.width, Bmp.height), (64, 64));

	}

	#[test]
	fn a_1024_px_icon_is_read_and_shrunk() {

		let (W, H) = (1024usize, 1024usize);
		let mut Px = vec![0u8; W * H * 4];
		for Y in 0..H {
			for X in 0..W / 2 {
				let O = (Y * W + X) * 4;
				Px[O..O + 4].copy_from_slice(&[0, 0, 255, 255]);
			}
		}
		let Mask = vec![0u8; (W / 8) * H];
		let Icon = unsafe { make_icon(Some((&Px, W as i32, H as i32)), &Mask, W as i32, H as i32) };
		let Bmp = read_icon(Icon.0 as isize).expect("the picture of a 1024 px icon");
		unsafe {
			let _ = DestroyIcon(Icon);
		}
		assert_eq!((Bmp.width, Bmp.height), (64, 64));
		assert_eq!(&Bmp.bgra[0..4], &[0, 0, 255, 255], "left: opaque red");
		assert_eq!(Bmp.bgra[(63 * 4) + 3], 0, "right: transparent");

	}

	#[test]
	fn a_monochrome_icon_is_read_back() {

		let mut Bits = Vec::new();
		for Row in 0..16 {
			let Word: [u8; 2] = match Row {
				0 => [0x00, 0x00],
				1..=7 => [0xFF, 0xFF],
				_ => [0x00, 0x00],
			};
			Bits.extend_from_slice(&Word);
		}
		let Icon = unsafe { make_icon(None, &Bits, 8, 16) };
		let Bmp = read_icon(Icon.0 as isize).expect("the picture");
		unsafe {
			let _ = DestroyIcon(Icon);
		}
		assert_eq!((Bmp.width, Bmp.height), (8, 8));
		assert_eq!(&Bmp.bgra[0..4], &[0, 0, 0, 255], "AND 0, XOR 0: black");
		assert_eq!(Bmp.bgra[(8 * 4) + 3], 0, "second row: transparent");

	}

	#[test]
	fn a_null_or_bad_handle_gives_nothing() {

		assert!(Win32Pixels.read(0).is_none());
		assert!(Win32Pixels.read(0x1234_5678).is_none());

	}

	#[test]
	fn hidden_tray_host_strips_show_requests_unless_visible_is_enabled() {

		let WithShow = SWP_SHOWWINDOW.0 | SWP_NOACTIVATE.0 | SWP_NOMOVE.0 | SWP_NOSIZE.0;
		assert_eq!(window_pos_changing_flags(WithShow, false), SWP_NOACTIVATE.0 | SWP_NOMOVE.0 | SWP_NOSIZE.0);
		assert_eq!(window_pos_changing_flags(WithShow, true), WithShow);

		let WithVisible = WS_POPUP.0 | WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0 | WS_VISIBLE.0;
		assert_eq!(style_changing_bits(WithVisible, false), WS_POPUP.0 | WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0);
		assert_eq!(style_changing_bits(WithVisible, true), WithVisible);

	}

	#[test]
	fn reclaim_own_shared_handle_ignores_non_atoms_and_unrelated_atoms() {

		use windows::Win32::System::DataExchange::{GlobalAddAtomW, GlobalDeleteAtom};
		assert!(!reclaim_own_shared_handle(0));
		assert!(!reclaim_own_shared_handle(0x1234));
		assert!(!reclaim_own_shared_handle(-1));
		let Atom = unsafe { GlobalAddAtomW(w!("foldwick_test_non_marc_atom")) };
		assert!(Atom >= 0xC000);
		assert!(!reclaim_own_shared_handle(Atom as isize), "unrelated global atoms must never be freed");
		let mut Buf = [0u16; 64];
		let Len = unsafe { GlobalGetAtomNameW(Atom, &mut Buf) } as usize;
		assert_eq!(String::from_utf16_lossy(&Buf[..Len]), "foldwick_test_non_marc_atom");
		unsafe {
			GlobalDeleteAtom(Atom);
		}

	}
}

struct Win32AppBar;

impl super::appbar_server::AppBarServer for Win32AppBar {
	fn band(&self) -> Option<(u32, crate::tray_wire::Rect)> {

		use windows::Win32::Foundation::POINT;
		use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
		let mut Info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
		unsafe {
			let Mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
			if !GetMonitorInfoW(Mon, &mut Info).as_bool() {
				return None;
			}
		}
		let R = |R: RECT| crate::tray_wire::Rect { left: R.left, top: R.top, right: R.right, bottom: R.bottom };
		super::appbar_server::band_of(R(Info.rcMonitor), R(Info.rcWork))

	}

	fn write(&self, Req: &crate::tray_wire::appbar::AppBarRequest, Edge: u32, Rect: crate::tray_wire::Rect) -> bool {

		use windows::Win32::UI::Shell::{SHLockShared, SHUnlockShared};
		unsafe {
			let P = SHLockShared(HANDLE(Req.shared_memory as isize as *mut c_void), Req.source_pid);
			if P.is_null() {
				return false;
			}
			let Abd = std::slice::from_raw_parts_mut(P as *mut u8, crate::tray_wire::appbar::ABD_LEN);
			let Written = crate::tray_wire::appbar::write_reply(Abd, Edge, Rect);
			let _ = SHUnlockShared(P);
			Written
		}

	}
}

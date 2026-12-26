use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::OnceLock;

use parking_lot::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
	NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_ADD, NIM_DELETE,
	NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
	AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW, GetCursorPos,
	GetMessageW, GetSystemMetrics, HICON, HWND_NOTOPMOST, HWND_TOPMOST, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW,
	MF_SEPARATOR, MF_STRING, MSG, PostMessageW, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON,
	SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos,
	TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_CONTEXTMENU,
	WM_LBUTTONDBLCLK, WM_LBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
	Open,
	NewWindow,
	Settings,
	Quit,
}

#[derive(Clone)]
pub struct Labels {
	pub tooltip: String,
	pub open: String,
	pub new_window: String,
	pub settings: String,
	pub quit: String,
}

enum Cmd {
	Show(Labels),
	Hide,
	Notify { title: String, body: String },
	Icon,
}

struct Tray {
	hwnd: isize,
	queue: Mutex<VecDeque<Cmd>>,
	on_event: Mutex<Option<Box<dyn Fn(TrayEvent) + Send>>>,
}

static TRAY: OnceLock<Tray> = OnceLock::new();
static ICON_FILE: Mutex<String> = Mutex::new(String::new());
static ICON_RESOURCE: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(1);

pub fn set_icon_resource(Id: u16) {
	ICON_RESOURCE.store(Id, std::sync::atomic::Ordering::Relaxed);
}
const WM_CMD: u32 = WM_APP + 21;
const WM_TRAY: u32 = WM_APP + 22;

thread_local! {
	static STATE: std::cell::RefCell<(Option<Labels>, bool)> = const { std::cell::RefCell::new((None, false)) };
}

fn tray() -> &'static Tray {
	TRAY.get_or_init(|| {
		let (Tx, Rx) = std::sync::mpsc::channel::<isize>();
		std::thread::Builder::new()
			.name("fw-tray".into())
			.spawn(move || unsafe {
				let Hinst = GetModuleHandleW(None).unwrap_or_default();
				let Class = w!("foldwick.Tray");
				let Wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: Hinst.into(), lpszClassName: Class, ..Default::default() };
				RegisterClassW(&Wc);
				let Hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, Class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(Hinst.into()), None)
					.unwrap_or_default();
				let _ = Tx.send(Hwnd.0 as isize);
				let mut Msg = MSG::default();
				while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
			})
			.expect("spawn tray thread");
		let Hwnd = Rx.recv().unwrap_or(0);
		Tray { hwnd: Hwnd, queue: Mutex::new(VecDeque::new()), on_event: Mutex::new(None) }
	})
}

fn post(Cmd: Cmd) {

	let T = tray();
	T.queue.lock().push_back(Cmd);
	unsafe {
		let _ = PostMessageW(Some(HWND(T.hwnd as *mut _)), WM_CMD, WPARAM(0), LPARAM(0));
	}

}

pub fn set_handler(F: impl Fn(TrayEvent) + Send + 'static) {
	*tray().on_event.lock() = Some(Box::new(F));
}

pub fn show(Labels: Labels) {
	post(Cmd::Show(Labels));
}

pub fn hide() {
	post(Cmd::Hide);
}

pub fn set_icon_file(File: Option<&str>) {

	let File = File.map(str::trim).unwrap_or_default().to_string();
	if std::mem::replace(&mut *ICON_FILE.lock(), File.clone()) == File {
		return;
	}
	if TRAY.get().is_some() {
		post(Cmd::Icon);
	}

}

pub fn notify(Title: &str, Body: &str) {
	post(Cmd::Notify { title: Title.to_string(), body: Body.to_string() });
}

fn copy_into(Dst: &mut [u16], S: &str) {

	let V: Vec<u16> = S.encode_utf16().take(Dst.len() - 1).collect();
	Dst[..V.len()].copy_from_slice(&V);
	Dst[V.len()] = 0;

}

fn app_icon() -> HICON {
	unsafe {
		let File = ICON_FILE.lock().clone();
		if let Some(Icon) = (!File.is_empty()).then(|| crate::app_icon::load_window_icon(Some(&File), GetSystemMetrics(SM_CXSMICON))).flatten() {
			return Icon;
		}
		let Hinst = GetModuleHandleW(None).unwrap_or_default();
		let (Cx, Cy) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
		let Id = ICON_RESOURCE.load(std::sync::atomic::Ordering::Relaxed) as usize;
		LoadImageW(Some(Hinst.into()), PCWSTR(Id as *const u16), IMAGE_ICON, Cx, Cy, LR_DEFAULTCOLOR)
			.map(|H| HICON(H.0))
			.unwrap_or_default()
	}
}

fn base(Hwnd: HWND) -> NOTIFYICONDATAW {
	NOTIFYICONDATAW {
		cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
		hWnd: Hwnd,
		uID: 1u32,
		..Default::default()
	}
}

fn ensure_icon(Hwnd: HWND, Tooltip: &str) -> bool {

	if STATE.with(|S| S.borrow().1) {
		return false;
	}
	let mut Nid = base(Hwnd);
	Nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
	Nid.uCallbackMessage = WM_TRAY;
	Nid.hIcon = app_icon();
	copy_into(&mut Nid.szTip, Tooltip);
	unsafe {
		if Shell_NotifyIconW(NIM_ADD, &Nid).as_bool() {
			Nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
			let _ = Shell_NotifyIconW(NIM_SETVERSION, &Nid);
			STATE.with(|S| S.borrow_mut().1 = true);
			return true;
		}
	}
	false

}

fn remove_icon(Hwnd: HWND) {

	let Nid = base(Hwnd);
	unsafe {
		let _ = Shell_NotifyIconW(NIM_DELETE, &Nid);
	}
	STATE.with(|S| S.borrow_mut().1 = false);

}

fn run_commands(Hwnd: HWND) {

	let Some(T) = TRAY.get() else { return };
	loop {
		let Cmd = T.queue.lock().pop_front();
		let Some(Cmd) = Cmd else { break };
		match Cmd {
			Cmd::Show(L) => {
				let Tip = L.tooltip.clone();
				STATE.with(|S| S.borrow_mut().0 = Some(L));
				if !ensure_icon(Hwnd, &Tip) {
					let mut Nid = base(Hwnd);
					Nid.uFlags = NIF_TIP | NIF_SHOWTIP;
					copy_into(&mut Nid.szTip, &Tip);
					unsafe {
						let _ = Shell_NotifyIconW(NIM_MODIFY, &Nid);
					}
				}
			}
			Cmd::Hide => {
				STATE.with(|S| S.borrow_mut().0 = None);
				remove_icon(Hwnd);
			}
			Cmd::Icon => {
				if STATE.with(|S| S.borrow().1) {
					let mut Nid = base(Hwnd);
					Nid.uFlags = NIF_ICON;
					Nid.hIcon = app_icon();
					unsafe {
						let _ = Shell_NotifyIconW(NIM_MODIFY, &Nid);
					}
				}
			}
			Cmd::Notify { title: Title, body: Body } => {
				let Temporary = ensure_icon(Hwnd, "foldwick") && STATE.with(|S| S.borrow().0.is_none());
				let mut Nid = base(Hwnd);
				Nid.uFlags = NIF_INFO;
				Nid.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
				copy_into(&mut Nid.szInfoTitle, &Title);
				copy_into(&mut Nid.szInfo, &Body);
				unsafe {
					let _ = Shell_NotifyIconW(NIM_MODIFY, &Nid);
				}
				if Temporary {
					let H = Hwnd.0 as isize;
					std::thread::spawn(move || {
						std::thread::sleep(std::time::Duration::from_secs(8));
						unsafe {
							let _ = PostMessageW(Some(HWND(H as *mut _)), WM_CMD, WPARAM(1), LPARAM(0));
						}
					});
				}
			}
		}
	}

}

pub fn starts_gesture(SinceLastMs: Option<u64>, DoubleClickMs: u64) -> bool {
	SinceLastMs.is_none_or(|Ms| Ms > DoubleClickMs + 250u64)
}

thread_local! {
	static LAST_OPEN: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}

fn first_of_gesture() -> bool {

	let DoubleClick = u64::from(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() });
	LAST_OPEN.with(|Last| {
		let Now = std::time::Instant::now();
		let First = starts_gesture(Last.get().map(|T| Now.duration_since(T).as_millis() as u64), DoubleClick);
		Last.set(Some(Now));
		First
	})

}

fn fire(E: TrayEvent) {
	if let Some(T) = TRAY.get() {
		if let Some(F) = T.on_event.lock().as_ref() {
			F(E);
		}
	}
}

fn menu(Hwnd: HWND) {

	let Some(L) = STATE.with(|S| S.borrow().0.clone()) else { return };
	unsafe {
		let Ok(M) = CreatePopupMenu() else { return };
		let Ws = |S: &str| -> Vec<u16> { S.encode_utf16().chain(std::iter::once(0)).collect() };
		let (a, B, C, D) = (Ws(&L.open), Ws(&L.new_window), Ws(&L.quit), Ws(&L.settings));
		let _ = AppendMenuW(M, MF_STRING, 1, PCWSTR(a.as_ptr()));
		if !L.new_window.is_empty() {
			let _ = AppendMenuW(M, MF_STRING, 2, PCWSTR(B.as_ptr()));
		}
		if !L.settings.is_empty() {
			let _ = AppendMenuW(M, MF_STRING, 4, PCWSTR(D.as_ptr()));
		}
		let _ = AppendMenuW(M, MF_SEPARATOR, 0, PCWSTR::null());
		let _ = AppendMenuW(M, MF_STRING, 3, PCWSTR(C.as_ptr()));
		let mut Pt = POINT::default();
		let _ = GetCursorPos(&mut Pt);
		let _ = SetForegroundWindow(Hwnd);
		crate::menu_theme::apply();
		let _ = SetWindowPos(Hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
		let Id = TrackPopupMenu(M, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, Pt.x, Pt.y, Some(0), Hwnd, None);
		let _ = SetWindowPos(Hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
		let _ = DestroyMenu(M);
		match Id.0 {
			1 => fire(TrayEvent::Open),
			2 => fire(TrayEvent::NewWindow),
			3 => fire(TrayEvent::Quit),
			4 => fire(TrayEvent::Settings),
			_ => {}
		}
	}

}

unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
	let TaskbarCreated = *TASKBAR_CREATED.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
	match Msg {
		WM_CMD => {
			if Wp.0 == 1 {
				if STATE.with(|S| S.borrow().0.is_none()) {
					remove_icon(Hwnd);
				}
			} else {
				run_commands(Hwnd);
			}
			LRESULT(0)
		}
		WM_TRAY => {
			match (Lp.0 as u32) & 0xFFFF {
				X if X == WM_LBUTTONUP || X == NIN_SELECT || X == WM_LBUTTONDBLCLK => {
					if STATE.with(|S| S.borrow().0.is_some()) && first_of_gesture() {
						fire(TrayEvent::Open);
					}
				}
				X if X == WM_CONTEXTMENU => menu(Hwnd),
				_ => {}
			}
			LRESULT(0)
		}
		M if M == TaskbarCreated && TaskbarCreated != 0 => {
			STATE.with(|S| S.borrow_mut().1 = false);
			if let Some(L) = STATE.with(|S| S.borrow().0.clone()) {
				ensure_icon(Hwnd, &L.tooltip);
			}
			LRESULT(0)
		}
		_ => unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) },
	}

}

#[cfg(test)]
mod tests {
	#[test]
	fn the_messages_of_one_click_are_one_open() {

		assert!(super::starts_gesture(None, 500), "the first ever");
		for After in [0, 10, 120, 500, 750] {
			assert!(!super::starts_gesture(Some(After), 500), "{After} ms after the last one: the same gesture");
		}
		assert!(super::starts_gesture(Some(751), 500));
		assert!(super::starts_gesture(Some(60_000), 500));
		assert!(!super::starts_gesture(Some(1000), 900) && super::starts_gesture(Some(1200), 900));

	}
}

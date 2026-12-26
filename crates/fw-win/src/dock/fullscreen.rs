use super::layout::Rect;
use std::sync::RwLock;

static IGNORED: RwLock<Vec<String>> = RwLock::new(Vec::new());

pub fn parse_ignored(List: &str) -> Vec<String> {
	List.split([',', ';'])
		.map(|s| s.trim().to_ascii_lowercase())
		.filter(|s| !s.is_empty())
		.map(|s| if s.ends_with(".exe") { s } else { format!("{s}.exe") })
		.collect()
}

pub fn set_ignored_apps(List: &str) {

	let Parsed = parse_ignored(List);
	if let Ok(mut G) = IGNORED.write() {
		*G = Parsed;
	}

}

fn is_ignored_process(Pid: u32) -> bool {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
	let Ok(List) = IGNORED.read() else { return false };
	if List.is_empty() || Pid == 0 {
		return false;
	}
	unsafe {
		let Ok(H) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid) else { return false };
		let mut Buf = [0u16; 1024];
		let mut N = Buf.len() as u32;
		let IsOk = QueryFullProcessImageNameW(H, PROCESS_NAME_WIN32, windows::core::PWSTR(Buf.as_mut_ptr()), &mut N).is_ok();
		let _ = CloseHandle(H);
		if !IsOk {
			return false;
		}
		let Path = String::from_utf16_lossy(&Buf[..N as usize]).to_ascii_lowercase();
		let File = Path.rsplit(['\\', '/']).next().unwrap_or(&Path);
		List.iter().any(|X| X == File)
	}

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Foreground {
	pub rect: Rect,
	pub ignored: bool,
	pub shell: bool,
	pub own: bool,
	pub caption: bool,
	pub maximized_frame: bool,
	pub borderless_popup: bool,
	pub uwp_frame: bool,
	pub capture: bool,
}

pub const CAPTURE_EXES: [&str; 10] = [
	"SnippingTool.exe",
	"ScreenClippingHost.exe",
	"ScreenSketch.exe",
	"PSExpressCore.exe",
	"ShareX.exe",
	"Greenshot.exe",
	"Lightshot.exe",
	"flameshot.exe",
	"PixPin.exe",
	"ClickToDo.exe",
];

pub fn is_capture_exe(Path: &str) -> bool {

	let Name = Path.rsplit(['\\', '/']).next().unwrap_or(Path);
	CAPTURE_EXES.iter().any(|E| E.eq_ignore_ascii_case(Name))

}

pub fn is_capture_window(Hwnd: isize) -> bool {

	use std::sync::Mutex;
	use windows::Win32::Foundation::HWND;
	use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
	static LAST: Mutex<Option<(isize, u32, bool)>> = Mutex::new(None);
	if Hwnd == 0 {
		return false;
	}
	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(HWND(Hwnd as *mut _), Some(&mut Pid)) };
	if Pid == 0 {
		return false;
	}
	let mut Last = LAST.lock().unwrap_or_else(|P| P.into_inner());
	if let Some((H, P, Yes)) = *Last
		&& H == Hwnd
		&& P == Pid
	{
		return Yes;
	}
	let Yes = crate::tasklist::exe_of(Pid).is_some_and(|Exe| is_capture_exe(&Exe.to_string_lossy()));
	*Last = Some((Hwnd, Pid, Yes));
	Yes

}

pub fn is_capture_overlay(Hwnd: isize) -> bool {

	use windows::Win32::Foundation::{HWND, RECT};
	use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
	use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, WS_EX_TOPMOST};
	if !is_capture_window(Hwnd) {
		return false;
	}
	let H = HWND(Hwnd as *mut _);
	let mut R = RECT::default();
	let mut Mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
	unsafe {
		if GetWindowLongPtrW(H, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 {
			return false;
		}
		if GetWindowRect(H, &mut R).is_err() || !GetMonitorInfoW(MonitorFromWindow(H, MONITOR_DEFAULTTONEAREST), &mut Mi).as_bool() {
			return false;
		}
	}
	let M = Mi.rcMonitor;
	Rect::new(R.left, R.top, R.right, R.bottom).covers(&Rect::new(M.left, M.top, M.right, M.bottom))

}

pub const UWP_FRAME_CLASS: &str = "ApplicationFrameWindow";

pub const SHELL_CLASSES: [&str; 12] = [
	"#32769",
	"Shell_LightDismissOverlay",
	"Progman",
	"WorkerW",
	"Shell_TrayWnd",
	"Shell_SecondaryTrayWnd",
	"Windows.UI.Core.CoreWindow",
	"XamlExplorerHostIslandWindow",
	"MultitaskingViewFrame",
	"VirtualDesktopHotkeySwitcher",
	"LivePreview",
	"TaskListThumbnailWnd",
];

pub fn is_shell_class(Class: &str) -> bool {
	SHELL_CLASSES.iter().any(|c| c.eq_ignore_ascii_case(Class))
}

pub fn is_fullscreen(Fg: Option<&Foreground>, Monitor: Rect) -> bool {

	let Some(Fg) = Fg else { return false };
	if Fg.shell || Fg.own || Fg.ignored || Fg.maximized_frame || Fg.capture {
		return false;
	}
	if Monitor.width() <= 0 || Monitor.height() <= 0 || !Fg.rect.covers(&Monitor) {
		return false;
	}
	!Fg.caption || (Fg.uwp_frame && Fg.rect == Monitor) || Fg.borderless_popup

}

pub const WS_CAPTION_BITS: u32 = 0x00C0_0000;

pub fn has_caption(Style: u32) -> bool {
	Style & WS_CAPTION_BITS == WS_CAPTION_BITS
}

pub fn has_maximized_frame(Style: u32) -> bool {
	Style & (0x0100_0000u32 | 0x0004_0000u32) == (0x0100_0000u32 | 0x0004_0000u32)
}

pub fn is_borderless_popup(Style: u32) -> bool {
	(Style & 0x8000_0000u32) != 0 && (Style & 0x0004_0000u32) == 0
}

pub fn is_auxiliary_window(Class: &str, Style: u32, ExStyle: u32, HasOwner: bool) -> bool {

	if !HasOwner && Class.eq_ignore_ascii_case(UWP_FRAME_CLASS) {
		return false;
	}
	if Class == "#32770" {
		return true;
	}
	if ExStyle & (0x0000_0001u32 | 0x0000_0080u32) != 0 {
		return true;
	}
	if Style & 0x8000_0000u32 != 0 {
		return true;
	}
	if ExStyle & 0x0004_0000u32 != 0 {
		return false;
	}
	HasOwner || (Style & 0x0001_0000u32) == 0

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BehindWindow {
	SameAppFullscreen,
	SameAppOther,
	OtherBlocker,
}

pub fn same_app_fullscreen_behind(Behind: &[BehindWindow]) -> bool {

	for &W in Behind {
		match W {
			BehindWindow::SameAppFullscreen => return true,
			BehindWindow::SameAppOther => continue,
			BehindWindow::OtherBlocker => return false,
		}
	}
	false

}

fn has_shell_ancestor(H: windows::Win32::Foundation::HWND) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{GA_PARENT, GW_OWNER, GetAncestor, GetClassNameW, GetWindow};
	let ClassOf = |W| {
		let mut Class = [0u16; 128];
		let N = unsafe { GetClassNameW(W, &mut Class) };
		String::from_utf16_lossy(&Class[..N.max(0) as usize])
	};
	let mut Cur = H;
	for _ in 0..6 {
		let Parent = unsafe { GetAncestor(Cur, GA_PARENT) };
		let Owner = unsafe { GetWindow(Cur, GW_OWNER) }.unwrap_or_default();
		for Up in [Parent, Owner] {
			if !Up.0.is_null() && Up != Cur {
				let c = ClassOf(Up);
				if c != "#32769" && is_shell_class(&c) {
					return true;
				}
			}
		}
		if Parent.0.is_null() || Parent == Cur || ClassOf(Parent) == "#32769" {
			return false;
		}
		Cur = Parent;
	}
	false

}

pub(crate) fn window_info(H: windows::Win32::Foundation::HWND) -> Option<Foreground> {

	use windows::Win32::Foundation::RECT;
	use windows::Win32::System::Threading::GetCurrentProcessId;
	use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetClassNameW, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId};
	if H.0.is_null() {
		return None;
	}
	unsafe {
		let mut R = RECT::default();
		GetWindowRect(H, &mut R).ok()?;
		let mut Pid = 0u32;
		GetWindowThreadProcessId(H, Some(&mut Pid));
		let mut Class = [0u16; 128];
		let N = GetClassNameW(H, &mut Class);
		let Class = String::from_utf16_lossy(&Class[..N.max(0) as usize]);
		let Style = GetWindowLongPtrW(H, GWL_STYLE) as u32;
		Some(Foreground {
			rect: Rect::new(R.left, R.top, R.right, R.bottom),
			ignored: Pid != GetCurrentProcessId() && is_ignored_process(Pid),
			shell: is_shell_class(&Class) || has_shell_ancestor(H) || crate::desktop::cover::is_cover(H.0 as isize) || crate::desktop::cover::is_marked_cover(H.0 as isize),
			own: Pid == GetCurrentProcessId(),
			caption: has_caption(Style),
			maximized_frame: has_maximized_frame(Style),
			borderless_popup: is_borderless_popup(Style),
			uwp_frame: Class.eq_ignore_ascii_case(UWP_FRAME_CLASS),
			capture: is_capture_overlay(H.0 as isize),
		})
	}

}

pub fn foreground() -> Option<Foreground> {
	unsafe {
		let H = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
		window_info(H)
	}
}

pub fn on_monitor(Monitor: Rect) -> bool {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, WindowFromPoint};

	if Monitor.width() <= 0 || Monitor.height() <= 0 {
		return false;
	}

	let FgHwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
	let Fg = window_info(FgHwnd);
	if let Some(ref Fg) = Fg {
		if Fg.rect.covers(&Monitor) {
			return is_fullscreen(Some(Fg), Monitor);
		}
	}

	if let Some(ref Fg) = Fg {
		if !Fg.shell && !Fg.own && crate::dock::covered::meets(Fg.rect, Monitor) {
			let OverlapW = Fg.rect.right.min(Monitor.right) - Fg.rect.left.max(Monitor.left);
			let OverlapH = Fg.rect.bottom.min(Monitor.bottom) - Fg.rect.top.max(Monitor.top);
			if OverlapW > 16 && OverlapH > 16 {
				return is_popup_of_fullscreen(FgHwnd, Monitor);
			}
		}
	}

	let Cx = Monitor.left + Monitor.width() / 2;
	let Cy = Monitor.top + Monitor.height() / 2;
	let Child = unsafe { WindowFromPoint(POINT { x: Cx, y: Cy }) };
	if !Child.0.is_null() {
		let Root = unsafe { GetAncestor(Child, GA_ROOT) };
		if !Root.0.is_null() {
			if let Some(W) = window_info(Root) {
				if !W.shell && !W.own && W.rect.covers(&Monitor) {
					return is_fullscreen(Some(&W), Monitor);
				}
			}
		}
	}

	topmost_on_monitor(Monitor)

}

pub fn seen_on(Monitor: Rect) -> String {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetForegroundWindow, WindowFromPoint};
	let Line = |H: windows::Win32::Foundation::HWND| {
		let rect = window_info(H).map_or_else(String::new, |W| format!(" {},{} {}x{}", W.rect.left, W.rect.top, W.rect.width(), W.rect.height()));
		format!("{}{rect}", crate::window::describe(H.0 as isize))
	};
	let Middle = POINT { x: Monitor.left + Monitor.width() / 2, y: Monitor.top + Monitor.height() / 2 };
	let (Front, Middle) = unsafe { (GetForegroundWindow(), GetAncestor(WindowFromPoint(Middle), GA_ROOT)) };
	format!("in front: {}; in the middle: {}", Line(Front), Line(Middle))

}

fn is_popup_of_fullscreen(Hwnd: windows::Win32::Foundation::HWND, Monitor: Rect) -> bool {

	use windows::Win32::Foundation::RECT;
	use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
	use windows::Win32::System::Threading::GetCurrentProcessId;
	use windows::Win32::UI::WindowsAndMessaging::{
		GW_HWNDNEXT, GW_OWNER, GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowRect,
		GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
	};

	if Hwnd.0.is_null() {
		return false;
	}

	unsafe {
		let IsCloaked = |H| {
			let mut Cloaked = 0u32;
			DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut _, 4).is_ok() && Cloaked != 0
		};

		let mut Cur = Hwnd;
		let mut HasOwner = false;
		for _ in 0..8 {
			let Ok(Owner) = GetWindow(Cur, GW_OWNER) else { break };
			if Owner.0.is_null() || Owner == Cur {
				break;
			}
			HasOwner = true;
			if IsWindowVisible(Owner).as_bool() && !IsIconic(Owner).as_bool() && !IsCloaked(Owner)
				&& let Some(Info) = window_info(Owner)
				&& is_fullscreen(Some(&Info), Monitor)
			{
				return true;
			}
			Cur = Owner;
		}

		let mut FgPid = 0u32;
		GetWindowThreadProcessId(Hwnd, Some(&mut FgPid));
		let OwnPid = GetCurrentProcessId();
		if FgPid == 0 || FgPid == OwnPid {
			return false;
		}
		let Style = GetWindowLongPtrW(Hwnd, GWL_STYLE) as u32;
		let ExStyle = GetWindowLongPtrW(Hwnd, GWL_EXSTYLE) as u32;
		let mut Class = [0u16; 128];
		let N = GetClassNameW(Hwnd, &mut Class);
		let Class = String::from_utf16_lossy(&Class[..N.max(0) as usize]);
		if !is_auxiliary_window(&Class, Style, ExStyle, HasOwner) {
			return false;
		}

		let mut Behind = Vec::with_capacity(8);
		let mut Next = Hwnd;
		for _ in 0..20 {
			let Ok(H) = GetWindow(Next, GW_HWNDNEXT) else { break };
			if H.0.is_null() {
				break;
			}
			Next = H;
			if !IsWindowVisible(H).as_bool() || IsIconic(H).as_bool() || IsCloaked(H) {
				continue;
			}
			let mut R = RECT::default();
			if GetWindowRect(H, &mut R).is_err() {
				continue;
			}
			let WRect = Rect::new(R.left, R.top, R.right, R.bottom);
			let OverlapW = WRect.right.min(Monitor.right) - WRect.left.max(Monitor.left);
			let OverlapH = WRect.bottom.min(Monitor.bottom) - WRect.top.max(Monitor.top);
			if OverlapW <= 16 || OverlapH <= 16 {
				continue;
			}
			let mut Pid = 0u32;
			GetWindowThreadProcessId(H, Some(&mut Pid));
			if Pid == OwnPid {
				continue;
			}
			if Pid == FgPid {
				if let Some(Info) = window_info(H) && is_fullscreen(Some(&Info), Monitor) {
					Behind.push(BehindWindow::SameAppFullscreen);
					break;
				}
				Behind.push(BehindWindow::SameAppOther);
				continue;
			}
			let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
			let Tool = Ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0;
			let Owned = GetWindow(H, GW_OWNER).is_ok_and(|O| !O.is_invalid() && !O.0.is_null());
			if let Some(Info) = window_info(H) {
				if Info.shell {
					if Info.rect.covers(&Monitor) {
						Behind.push(BehindWindow::OtherBlocker);
						break;
					}
				} else if !Tool && !Owned {
					Behind.push(BehindWindow::OtherBlocker);
					break;
				}
			}
		}
		same_app_fullscreen_behind(&Behind)
	}

}

fn topmost_on_monitor(Monitor: Rect) -> bool {

	use windows::Win32::Foundation::{HWND, RECT};
	use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
	use windows::Win32::System::Threading::GetCurrentProcessId;
	use windows::Win32::UI::WindowsAndMessaging::{
		GW_HWNDNEXT, GW_OWNER, GWL_EXSTYLE, GetTopWindow, GetWindow, GetWindowLongPtrW, GetWindowRect,
		GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
	};

	let OwnPid = unsafe { GetCurrentProcessId() };

	unsafe {
		let mut H = match GetTopWindow(None) {
			Ok(H) if !H.0.is_null() => H,
			_ => return false,
		};

		for _ in 0..15 {
			if IsWindowVisible(H).as_bool() && !IsIconic(H).as_bool() {
				let mut R = RECT::default();
				if GetWindowRect(H, &mut R).is_ok() {
					let WRect = Rect::new(R.left, R.top, R.right, R.bottom);
					let OverlapW = WRect.right.min(Monitor.right) - WRect.left.max(Monitor.left);
					let OverlapH = WRect.bottom.min(Monitor.bottom) - WRect.top.max(Monitor.top);

					if OverlapW > 16 && OverlapH > 16 {
						let Ex = GetWindowLongPtrW(H, GWL_EXSTYLE) as u32;
						let Tool = Ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0;
						let Owned = GetWindow(H, GW_OWNER).is_ok_and(|O| !O.is_invalid() && !O.0.is_null());

						let mut Pid = 0u32;
						GetWindowThreadProcessId(H, Some(&mut Pid));

						let mut Cloaked = 0u32;
						let _ = DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut Cloaked as *mut _ as *mut _, 4);

						if !Tool && !Owned && Pid != OwnPid && Cloaked == 0 {
							if let Some(Fg) = window_info(H) {
								if Fg.shell {
									if Fg.rect.covers(&Monitor) {
										return false;
									}
								} else {
									return is_fullscreen(Some(&Fg), Monitor) || is_popup_of_fullscreen(H, Monitor);
								}
							}
						}
					}
				}
			}

			match GetWindow(HWND(H.0), GW_HWNDNEXT) {
				Ok(Next) if !Next.0.is_null() => H = Next,
				_ => break,
			}
		}
	}

	false

}

pub fn exclusive_d3d() -> bool {

	use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
	unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)

}

pub fn exclusive_full_screen() -> bool {
	exclusive_d3d() || foreground_monitor_mode_changed()
}

pub fn mode_differs(Current: (u32, u32), Saved: (u32, u32)) -> bool {
	Current.0 > 0 && Current.1 > 0 && Saved.0 > 0 && Saved.1 > 0 && Current != Saved
}

fn foreground_monitor_mode_changed() -> bool {

	use windows::Win32::Graphics::Gdi::{
		DEVMODEW, ENUM_CURRENT_SETTINGS, ENUM_REGISTRY_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFOEXW,
		MonitorFromWindow,
	};
	use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
	unsafe {
		let Mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONULL);
		if Mon.is_invalid() {
			return false;
		}
		let mut Mi = MONITORINFOEXW::default();
		Mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
		if !GetMonitorInfoW(Mon, &mut Mi.monitorInfo).as_bool() {
			return false;
		}
		let Device = windows::core::PCWSTR(Mi.szDevice.as_ptr());
		let Read = |Which| {
			let mut Dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
			if EnumDisplaySettingsW(Device, Which, &mut Dm).as_bool() { (Dm.dmPelsWidth, Dm.dmPelsHeight) } else { (0, 0) }
		};
		mode_differs(Read(ENUM_CURRENT_SETTINGS), Read(ENUM_REGISTRY_SETTINGS))
	}

}

pub fn on_primary() -> bool {

	let Some(M) = super::system::primary_monitor() else { return false };
	on_monitor(M.rect)

}

pub fn foreground_is_fullscreen() -> bool {

	use windows::Win32::Foundation::POINT;
	use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
	let Some(Fg) = foreground() else { return false };
	let Center = POINT { x: Fg.rect.left + Fg.rect.width() / 2, y: Fg.rect.top + Fg.rect.height() / 2 };
	let mut Mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
	if !unsafe { GetMonitorInfoW(MonitorFromPoint(Center, MONITOR_DEFAULTTONEAREST), &mut Mi) }.as_bool() {
		return false;
	}
	let M = Mi.rcMonitor;
	is_fullscreen(Some(&Fg), Rect::new(M.left, M.top, M.right, M.bottom))

}

#[cfg(test)]
mod tests {
	use super::*;

	const MON: Rect = Rect::new(0, 0, 1920, 1080);

	fn fg(rect: Rect) -> Foreground {
		Foreground {
			rect,
			ignored: false,
			shell: false,
			own: false,
			caption: false,
			maximized_frame: false,
			borderless_popup: false,
			uwp_frame: false,
			capture: false,
		}
	}

	#[test]
	fn the_log_line_names_the_window_in_front_and_the_one_in_the_middle() {

		let Line = seen_on(super::super::system::primary_monitor().expect("a primary monitor").rect);
		assert!(Line.starts_with("in front: ") && Line.contains("; in the middle: "), "{Line}");

	}

	#[test]
	fn a_screenshot_overlay_is_never_full_screen() {
		assert!(!is_fullscreen(Some(&Foreground { capture: true, ..fg(MON) }), MON));
	}

	#[test]
	fn capture_programs_are_known_by_their_file_name() {

		assert!(is_capture_exe(r"C:\Program Files\WindowsApps\Microsoft.ScreenSketch_11.2609.15.0_x64__8wekyb3d8bbwe\SnippingTool\SnippingTool.exe"));
		assert!(is_capture_exe("snippingtool.EXE"));
		assert!(is_capture_exe(r"C:\Windows\SystemApps\x\ScreenClippingHost.exe"));
		assert!(!is_capture_exe(r"C:\Windows\notepad.exe"));
		assert!(!is_capture_exe("SnippingToolX.exe"));
		assert!(is_capture_exe(r"C:\Program Files\WindowsApps\AdobeSystemsIncorporated.AdobePhotoshopExpress_6.11.0.0_x64__mtcwf2zmmt10c\PSExpressCore.exe"));
		assert!(is_capture_exe("sharex.exe"));
		assert!(is_capture_exe(r"C:\Program Files\PixPin\PixPin.exe"));
		assert!(is_capture_exe("ClickToDo.exe"));
		assert!(!is_capture_window(0));

	}

	#[test]
	fn the_clipboard_panels_click_catcher_is_not_a_full_screen_program() {

		assert!(is_shell_class("Shell_LightDismissOverlay"));
		let mut F = fg(Rect::new(-618, -618, 3382, 3382));
		F.caption = false;
		F.shell = is_shell_class("Shell_LightDismissOverlay");
		assert!(!is_fullscreen(Some(&F), Rect::new(0, 0, 2560, 1440)));

	}

	#[test]
	fn switching_virtual_desktops_does_not_hide_the_dock_on_any_monitor() {
		for Left in [-1920, 0, 1920] {
			let Monitor = Rect::new(Left, 0, Left + 1920, 1080);
			let Popup = Foreground { borderless_popup: true, ..fg(Monitor) };
			assert!(is_fullscreen(Some(&Popup), Monitor));
			let Switcher = Foreground { shell: is_shell_class("VirtualDesktopHotkeySwitcher"), ..Popup };
			assert!(!is_fullscreen(Some(&Switcher), Monitor));
		}
	}

	#[test]
	fn peeking_at_the_desktop_does_not_hide_the_dock() {

		let Peek = Foreground { shell: is_shell_class("LivePreview"), borderless_popup: true, ..fg(MON) };
		assert!(!is_fullscreen(Some(&Peek), MON));

	}

	#[test]
	fn a_game_covering_the_monitor_is_full_screen() {

		assert!(is_fullscreen(Some(&fg(MON)), MON));
		assert!(is_fullscreen(Some(&fg(Rect::new(-1, -1, 1921, 1081))), MON));

	}

	#[test]
	fn an_ordinary_or_smaller_window_is_not() {

		assert!(!is_fullscreen(Some(&fg(Rect::new(0, 0, 1920, 1032))), MON), "a maximised window above the taskbar");
		assert!(!is_fullscreen(Some(&fg(Rect::new(100, 100, 900, 700))), MON));
		assert!(!is_fullscreen(Some(&fg(Rect::new(-32000, -32000, -31840, -31972))), MON), "a minimised window");
		assert!(!is_fullscreen(None, MON));

	}

	#[test]
	fn a_maximised_window_with_a_title_bar_is_not_even_without_a_taskbar() {

		let Max = Foreground { caption: true, ..fg(Rect::new(-8, -8, 1928, 1088)) };
		assert!(!is_fullscreen(Some(&Max), MON));

	}

	#[test]
	fn a_frameless_maximised_window_is_not_full_screen_either() {

		let Max = Foreground { maximized_frame: true, ..fg(Rect::new(-8, -8, 1928, 1088)) };
		assert!(!is_fullscreen(Some(&Max), MON));
		assert!(is_fullscreen(Some(&fg(Rect::new(0, 0, 1920, 1080))), MON));

	}

	#[test]
	fn a_full_screen_uwp_app_keeps_its_title_bar_but_fits_the_monitor_exactly() {

		let Uwp = |rect| Foreground { caption: true, uwp_frame: true, ..fg(rect) };
		assert!(is_fullscreen(Some(&Uwp(MON)), MON));
		assert!(!is_fullscreen(Some(&Uwp(Rect::new(-8, -8, 1928, 1088))), MON));
		assert!(!is_fullscreen(Some(&Foreground { caption: true, ..fg(MON) }), MON));

	}

	#[test]
	fn a_borderless_popup_game_keeping_caption_is_full_screen() {

		let Style = 0x96CA_0000u32;
		assert!(has_caption(Style));
		assert!(!has_maximized_frame(Style));
		assert!(is_borderless_popup(Style));
		assert!(!is_borderless_popup(Style | 0x0004_0000u32), "a resizable popup with a sizing frame is not borderless");

		let Game = |rect| Foreground { caption: true, borderless_popup: true, ..fg(rect) };
		assert!(is_fullscreen(Some(&Game(MON)), MON));
		assert!(is_fullscreen(Some(&Game(Rect::new(-1, -1, 1921, 1081))), MON));
		assert!(!is_fullscreen(Some(&Game(Rect::new(100, 100, 900, 700))), MON), "a smaller popup dialog is not full screen");

	}

	#[test]
	fn an_ignored_program_is_never_full_screen() {
		assert!(!is_fullscreen(Some(&Foreground { ignored: true, borderless_popup: true, ..fg(MON) }), MON));
	}

	#[test]
	fn the_ignored_list_is_parsed_leniently() {

		assert_eq!(parse_ignored(" FL64.exe, lightshot ;; Game.EXE "), ["fl64.exe", "lightshot.exe", "game.exe"]);
		assert!(parse_ignored("  ").is_empty());

	}

	#[test]
	fn the_desktop_the_shell_and_ourselves_are_never_full_screen() {

		assert!(!is_fullscreen(Some(&Foreground { shell: true, ..fg(MON) }), MON));
		assert!(!is_fullscreen(Some(&Foreground { own: true, ..fg(MON) }), MON));

	}

	#[test]
	fn only_the_primary_monitor_counts() {

		assert!(!is_fullscreen(Some(&fg(Rect::new(1920, 0, 3840, 1080))), MON));
		assert!(!is_fullscreen(Some(&fg(MON)), Rect::new(0, 0, 0, 0)));

	}

	#[test]
	fn shell_classes_and_styles() {

		assert!(is_shell_class("Progman"));
		assert!(is_shell_class("workerw"));
		assert!(is_shell_class("Shell_TrayWnd"));
		assert!(!is_shell_class("Chrome_WidgetWin_1"));
		assert!(has_caption(0x00C0_0000 | 0x1000_0000));
		assert!(!has_caption(0x8000_0000));
		assert!(!has_caption(0x0080_0000));
		assert!(has_maximized_frame(0x0100_0000 | 0x0004_0000 | 0x1000_0000));
		assert!(!has_maximized_frame(0x0100_0000), "maximised without a sizing frame (a game)");
		assert!(!has_maximized_frame(0x0004_0000), "a sizing frame without being maximised");

	}

	#[test]
	fn the_desktop_window_at_the_end_of_an_owner_chain_is_not_a_full_screen_program() {

		use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;
		let Desktop = window_info(unsafe { GetDesktopWindow() }).expect("the desktop window can be measured");
		assert!(!is_fullscreen(Some(&Desktop), Desktop.rect), "{Desktop:?}");

	}

	#[test]
	fn an_ordinary_window_is_not_a_marked_cover() {

		use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;
		assert!(!crate::desktop::cover::is_marked_cover(0));
		assert!(!crate::desktop::cover::is_marked_cover(unsafe { GetDesktopWindow() }.0 as isize));

	}

	#[test]
	fn auxiliary_window_distinguishes_popups_from_independent_app_windows() {

		let NormalApp = WS_CAPTION_BITS | 0x0004_0000u32 | 0x0001_0000u32;
		assert!(is_auxiliary_window("#32770", NormalApp, 0, false), "standard Win32 dialog (e.g. Preferences / Open File)");
		assert!(is_auxiliary_window("PotPlayer64", NormalApp, 0x0000_0001u32, false), "modal dialog frame");
		assert!(is_auxiliary_window("PotPlayer64", NormalApp, 0x0000_0080u32, false), "floating tool panel");
		assert!(is_auxiliary_window("PotPlayer64", 0x8000_0000u32, 0, false), "custom skin popup");
		assert!(is_auxiliary_window("PotPlayer64", NormalApp, 0, true), "owned resizable panel without WS_EX_APPWINDOW");
		assert!(is_auxiliary_window("PotPlayer64", WS_CAPTION_BITS, 0, false), "non-maximizable unowned settings dialog");

		assert!(!is_auxiliary_window("Chrome_WidgetWin_1", NormalApp, 0, false), "independent second browser window");
		assert!(!is_auxiliary_window("PotPlayer64", WS_CAPTION_BITS, 0x0004_0000u32, false), "explicit taskbar app window");
		assert!(!is_auxiliary_window("PotPlayer64", NormalApp, 0x0004_0000u32, true), "hidden-owner taskbar app window");
		assert!(!is_auxiliary_window(UWP_FRAME_CLASS, WS_CAPTION_BITS, 0, false), "independent UWP app sharing ApplicationFrameHost PID");

	}

	#[test]
	fn same_app_popup_keeps_fullscreen_only_when_same_app_fullscreen_is_directly_behind() {

		assert!(same_app_fullscreen_behind(&[BehindWindow::SameAppFullscreen]));
		assert!(
			same_app_fullscreen_behind(&[BehindWindow::SameAppOther, BehindWindow::SameAppFullscreen]),
			"nested dialog (e.g. Font picker -> Preferences -> fullscreen video)"
		);
		assert!(
			!same_app_fullscreen_behind(&[BehindWindow::OtherBlocker, BehindWindow::SameAppFullscreen]),
			"an unrelated app sits between this popup and the fullscreen window"
		);
		assert!(!same_app_fullscreen_behind(&[BehindWindow::SameAppOther, BehindWindow::OtherBlocker]));
		assert!(!same_app_fullscreen_behind(&[]));

	}

	#[test]
	fn a_changed_display_mode_counts_only_when_both_modes_were_read() {

		assert!(mode_differs((1440, 1080), (2560, 1440)));
		assert!(!mode_differs((2560, 1440), (2560, 1440)));
		assert!(!mode_differs((0, 0), (2560, 1440)));
		assert!(!mode_differs((1440, 1080), (0, 0)));

	}

	#[test]
	fn the_live_read_is_sane() {

		if let Some(F) = foreground() {
			assert!(F.rect.right >= F.rect.left && F.rect.bottom >= F.rect.top, "{F:?}");
		}
		on_primary();
		on_monitor(MON);
		on_monitor(Rect::new(1920, 0, 3840, 1080));

	}
}

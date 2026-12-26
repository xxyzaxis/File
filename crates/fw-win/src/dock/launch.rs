use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
	GW_OWNER, GetClassNameW, GetLastActivePopup, GetWindow, IsIconic, IsWindow, IsWindowVisible, PostMessageW, SC_MINIMIZE, SC_RESTORE, SW_MINIMIZE, SW_RESTORE, ShowWindowAsync, WM_SYSCOMMAND,
};

use super::model::{ClickAction, IconSource, Launch};

fn let_it_come_forward() {
	crate::look::win::allow_any_foreground();
}

pub fn start(launch: &Launch) -> anyhow::Result<()> {

	let_it_come_forward();
	match launch {
		Launch::Link(P) => open_with_shell(P.as_os_str(), "", None),
		Launch::Exe { path: Path, args: Args } => open_with_shell(Path.as_os_str(), Args, Path.parent()),
		Launch::Packaged(Id) => start_packaged(Id),
	}

}

pub fn start_and_activate(launch: &Launch, Front: isize) -> anyhow::Result<()> {

	let Launch::Exe { path: Path, .. } = launch else { return start(launch) };
	start(launch)?;
	let Path = Path.clone();
	if let Err(E) = std::thread::Builder::new().name("dock-activate-program".into()).spawn(move || {
		let Target = wait_for_program_window(Front, super::foreground_root, || crate::tasklist::window_for_program(&Path), || {
			std::thread::sleep(std::time::Duration::from_millis(50));
		});
		if let Some(Hwnd) = Target
			&& crate::tasklist::window_for_program(&Path) == Some(Hwnd)
			&& super::foreground_root() == Front
		{
			use crate::switcher::activate::{activate, Win32Ops};
			let _ = activate(&mut Win32Ops, Hwnd);
		}
	}) {
		log::debug!("dock: cannot start the activation worker: {E}");
	}
	Ok(())

}

fn wait_for_program_window(Front: isize, mut Foreground: impl FnMut() -> isize, mut Find: impl FnMut() -> Option<isize>, mut Wait: impl FnMut()) -> Option<isize> {

	for Attempt in 0..=20 {
		if Foreground() != Front {
			return None;
		}
		if let Some(Hwnd) = Find() {
			return (Hwnd != Front && Foreground() == Front).then_some(Hwnd);
		}
		if Attempt < 20 {
			Wait();
		}
	}
	None

}

pub fn open_files(launch: &Launch, Files: &[std::path::PathBuf]) -> anyhow::Result<()> {

	anyhow::ensure!(!Files.is_empty(), "no files");
	let_it_come_forward();
	let Quoted = quote_all(Files);
	match launch {
		Launch::Exe { path: Path, args: Args } => {
			only_names(Path, Args, Files)?;
			open_with_shell(Path.as_os_str(), &after(Args, &Quoted), Path.parent())
		}
		Launch::Packaged(Id) => open_packaged(Id, Files),
		Launch::Link(Lnk) => {
			crate::shell::ensure_com();
			match super::pins::read_link(Lnk) {
				Some(F) if F.target.is_file() => {
					only_names(&F.target, &F.args, Files)?;
					open_with_shell(F.target.as_os_str(), &after(&F.args, &Quoted), F.target.parent())
				}
				Some(F) if F.aumid.as_deref().is_some_and(|a| !a.is_empty()) => open_packaged(F.aumid.as_deref().unwrap_or_default(), Files),
				_ => open_with_shell(Lnk.as_os_str(), &Quoted, None),
			}
		}
	}

}

pub fn only_names(Exe: &std::path::Path, Args: &str, Files: &[std::path::PathBuf]) -> anyhow::Result<()> {

	let Names: Vec<String> = Files.iter().map(|F| F.to_string_lossy().into_owned()).collect();
	let IsOk = fw_core::launchguard::takes_as_names(Exe, &split(Args), Names.iter().map(String::as_str));
	anyhow::ensure!(IsOk, "{} would read the file's name as a command", Exe.display());
	Ok(())

}

fn split(Args: &str) -> Vec<String> {

	use windows::Win32::Foundation::{HLOCAL, LocalFree};
	use windows::Win32::UI::Shell::CommandLineToArgvW;
	let Line: Vec<u16> = "program ".encode_utf16().chain(Args.encode_utf16().filter(|&c| c != 0)).chain([0]).collect();
	let mut Count = 0;
	unsafe {
		let List = CommandLineToArgvW(windows::core::PCWSTR(Line.as_ptr()), &mut Count);
		if List.is_null() {
			return Vec::new();
		}
		let Out = std::slice::from_raw_parts(List, Count.max(0) as usize).iter().skip(1).map(|P| String::from_utf16_lossy(P.as_wide())).collect();
		let _ = LocalFree(Some(HLOCAL(List.cast())));
		Out
	}

}

pub fn program_of_window(Hwnd: isize) -> Option<std::path::PathBuf> {

	let mut Pid = 0u32;
	unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(HWND(Hwnd as *mut _), Some(&mut Pid)) };
	(Pid != 0).then(|| crate::switcher::source::exe_of(Pid)).flatten()

}

fn after(First: &str, Rest: &str) -> String {
	match (First.trim(), Rest) {
		("", R) => R.to_string(),
		(F, "") => F.to_string(),
		(F, R) => format!("{F} {R}"),
	}
}

fn quote_all(Files: &[std::path::PathBuf]) -> String {
	Files
		.iter()
		.map(|F| {
			let S = F.to_string_lossy();
			if S.ends_with('\\') { format!("\"{S}\\\"") } else { format!("\"{S}\"") }
		})
		.collect::<Vec<_>>()
		.join(" ")
}

fn open_packaged(Aumid: &str, Files: &[std::path::PathBuf]) -> anyhow::Result<()> {

	let (Aumid, Files) = (Aumid.to_string(), Files.to_vec());
	std::thread::Builder::new().name("dock-open-files".into()).spawn(move || {
		if let Err(E) = activate_for_files(&Aumid, &Files) {
			log::warn!("dock: {Aumid} did not take the dropped files: {E:#}");
		}
	})?;
	Ok(())

}

fn activate_for_files(Aumid: &str, Files: &[std::path::PathBuf]) -> anyhow::Result<()> {

	use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance};
	use windows::Win32::UI::Shell::{
		ApplicationActivationManager, IApplicationActivationManager, ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists,
	};
	use windows::core::{PCWSTR, w};
	crate::shell::ensure_com();
	let Pidls: Vec<_> = Files
		.iter()
		.map(|F| {
			let W = crate::wide::wide(F.as_os_str());
			unsafe { ILCreateFromPathW(PCWSTR(W.as_ptr())) }
		})
		.filter(|P| !P.is_null())
		.collect();
	let List: Vec<_> = Pidls.iter().map(|&P| P as *const _).collect();
	let Array = unsafe { SHCreateShellItemArrayFromIDLists(&List) };
	for P in Pidls {
		unsafe { ILFree(Some(P)) };
	}
	let Array = Array?;
	let Manager: IApplicationActivationManager = unsafe { CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)? };
	let Id = crate::wide::wide(Aumid);
	unsafe { Manager.ActivateForFile(PCWSTR(Id.as_ptr()), &Array, w!("open"))? };
	Ok(())

}

fn open_with_shell(File: &std::ffi::OsStr, Args: &str, Dir: Option<&std::path::Path>) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
	use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
	use windows::core::{PCWSTR, w};
	crate::shell::ensure_com();
	let File = crate::wide::wide(File);
	let Args = (!Args.is_empty()).then(|| crate::wide::wide(Args));
	let Dir = Dir.filter(|d| !d.as_os_str().is_empty()).map(crate::wide::wide);
	let (MonMask, Monitor) = crate::shell::launch_monitor();
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: MonMask | SEE_MASK_NOASYNC,
		lpVerb: w!("open"),
		lpFile: PCWSTR(File.as_ptr()),
		lpParameters: Args.as_ref().map_or(PCWSTR::null(), |a| PCWSTR(a.as_ptr())),
		lpDirectory: Dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
		nShow: SW_SHOWNORMAL.0,
		Anonymous: Monitor,
		..Default::default()
	};
	unsafe { ShellExecuteExW(&mut Info)? };
	Ok(())

}

fn start_packaged(Aumid: &str) -> anyhow::Result<()> {
	start_packaged_with(Aumid, "")
}

pub fn start_packaged_with(Aumid: &str, Args: &str) -> anyhow::Result<()> {

	let_it_come_forward();
	let First = match crate::activate::packaged_with(Aumid, Args, crate::activate::Late::Shell) {
		Ok(()) => return Ok(()),
		Err(E) => E,
	};
	log::debug!("dock: activation of {Aumid} failed ({First}), trying the shell");
	crate::shellfolder::open(&format!("shell:AppsFolder\\{Aumid}")).map_err(|Second| anyhow::anyhow!("{First}; the shell: {Second}"))

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
	Front,
	AltTab,
}

pub fn way(Minimized: bool, RestoreTaken: bool) -> Way {
	if Minimized && !RestoreTaken { Way::AltTab } else { Way::Front }
}

pub fn restore_without_animation(Shell: bool, Win11: bool) -> bool {
	Shell || !Win11
}

fn disable_transitions(H: HWND, Disabled: bool) -> bool {

	use windows::Win32::Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute};
	let Value = u32::from(Disabled);
	unsafe { DwmSetWindowAttribute(H, DWMWA_TRANSITIONS_FORCEDISABLED, &Value as *const u32 as *const _, size_of::<u32>() as u32) }
		.inspect_err(|E| log::debug!("dock: transitions disabled={Disabled} for {H:?} refused: {E}"))
		.is_ok()

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RestorePlan {
	ShowWindow(isize),
	SysCommand(isize),
}

impl RestorePlan {
	pub(crate) fn target(self) -> isize {
		match self {
			RestorePlan::ShowWindow(H) | RestorePlan::SysCommand(H) => H,
		}
	}
}

pub(crate) fn is_delphi_app_class(Class: &str) -> bool {
	Class.eq_ignore_ascii_case("TApplication")
}

pub(crate) fn plan_restore(Hwnd: isize, Class: &str, Owner: Option<(isize, &str, bool)>, HwndMinimized: bool) -> (RestorePlan, bool) {

	if is_delphi_app_class(Class) {
		return (RestorePlan::SysCommand(Hwnd), HwndMinimized);
	}
	if let Some((OwnerHwnd, OwnerClass, OwnerMinimized)) = Owner
		&& OwnerHwnd != 0
		&& is_delphi_app_class(OwnerClass)
		&& (OwnerMinimized || !HwndMinimized)
	{
		return (RestorePlan::SysCommand(OwnerHwnd), OwnerMinimized || HwndMinimized);
	}
	(RestorePlan::ShowWindow(Hwnd), HwndMinimized)

}

fn class_of(H: HWND) -> String {

	let mut Buf = [0u16; 64];
	let N = unsafe { GetClassNameW(H, &mut Buf) };
	if N <= 0 { String::new() } else { String::from_utf16_lossy(&Buf[..N as usize]) }

}

fn delphi_app_window(H: HWND) -> Option<HWND> {

	if is_delphi_app_class(&class_of(H)) {
		return Some(H);
	}
	let Owner = unsafe { GetWindow(H, GW_OWNER) }.ok()?;
	if !Owner.is_invalid() && is_delphi_app_class(&class_of(Owner)) { Some(Owner) } else { None }

}

fn inspect_restore(H: HWND) -> (RestorePlan, bool) {

	let Class = class_of(H);
	let OwnerHwnd = unsafe { GetWindow(H, GW_OWNER) }.ok().filter(|O| !O.is_invalid());
	let OwnerInfo = OwnerHwnd.map(|O| (O.0 as isize, class_of(O), unsafe { IsIconic(O).as_bool() }));
	let HwndMin = unsafe { IsIconic(H).as_bool() };
	plan_restore(H.0 as isize, &Class, OwnerInfo.as_ref().map(|(Oh, c, M)| (*Oh, c.as_str(), *M)), HwndMin)

}

pub(crate) fn is_minimized_target(H: HWND) -> bool {
	inspect_restore(H).1
}

pub(crate) fn restore_target(H: HWND) -> HWND {
	HWND(inspect_restore(H).0.target() as *mut _)
}

pub(crate) fn restore_target_async(H: HWND) -> (HWND, bool, bool) {

	let (Plan, Minimized) = inspect_restore(H);
	let Target = HWND(Plan.target() as *mut _);
	if !Minimized {
		return (Target, false, false);
	}
	let Accepted = match Plan {
		RestorePlan::ShowWindow(_) => unsafe { ShowWindowAsync(Target, SW_RESTORE).as_bool() },
		RestorePlan::SysCommand(_) => unsafe { PostMessageW(Some(Target), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0)).is_ok() },
	};
	(Target, true, Accepted)

}

pub(crate) fn focus_target(H: HWND) -> HWND {

	let Some(App) = delphi_app_window(H) else { return H };
	let Popup = unsafe { GetLastActivePopup(App) };
	if !Popup.is_invalid() && Popup != App && unsafe { IsWindowVisible(Popup).as_bool() } { Popup } else { H }

}

pub fn activate(Hwnd: isize) {

	let H = HWND(Hwnd as *mut _);
	let (RestoreH, Minimized, Taken, Disabled) = unsafe {
		if !IsWindow(Some(H)).as_bool() {
			return;
		}
		let (Plan, Minimized) = inspect_restore(H);
		let RestoreH = HWND(Plan.target() as *mut _);
		let Shell = crate::shellhost::mode::detect() == crate::shellhost::ShellMode::Shell;
		let Disabled = Minimized && restore_without_animation(Shell, crate::osver::is_win11()) && disable_transitions(RestoreH, true);
		let Taken = if !Minimized {
			false
		} else {
			match Plan {
				RestorePlan::ShowWindow(_) => ShowWindowAsync(RestoreH, SW_RESTORE).as_bool(),
				RestorePlan::SysCommand(_) => PostMessageW(Some(RestoreH), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0)).is_ok(),
			}
		};
		(RestoreH, Minimized, Taken, Disabled)
	};
	if Taken {
		wait_restored(RestoreH, std::time::Duration::from_millis(400));
	}
	if Disabled {
		disable_transitions(RestoreH, false);
	}
	if crate::desktop::cover::is_raised() {
		crate::desktop::cover::set_raised(false);
		crate::desktop::cover::reinsert_all();
	}
	match way(Minimized, Taken) {
		Way::AltTab => unsafe { windows::Win32::UI::WindowsAndMessaging::SwitchToThisWindow(RestoreH, true) },
		Way::Front => crate::window::bring_to_front(focus_target(H).0 as isize),
	}

}

fn wait_restored(H: HWND, Limit: std::time::Duration) {

	let Start = std::time::Instant::now();
	while unsafe { IsIconic(H) }.as_bool() && unsafe { IsWindow(Some(H)) }.as_bool() && Start.elapsed() < Limit {
		std::thread::sleep(std::time::Duration::from_millis(10));
	}

}

pub(crate) fn should_fallback_minimize(FormShown: bool, FormMinimized: bool, OwnerMinimized: bool) -> bool {
	FormShown && !FormMinimized && OwnerMinimized
}

pub fn minimize(Hwnd: isize) {

	let H = HWND(Hwnd as *mut _);
	if !unsafe { IsWindow(Some(H)).as_bool() } {
		return;
	}
	if let Some(App) = delphi_app_window(H) {
		let AppId = App.0 as isize;
		unsafe {
			let _ = PostMessageW(Some(App), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0));
		}
		if App != H {
			std::thread::spawn(move || {
				let Form = HWND(Hwnd as *mut _);
				let Owner = HWND(AppId as *mut _);
				let Start = std::time::Instant::now();
				let Limit = std::time::Duration::from_millis(250);
				while Start.elapsed() < Limit {
					if !unsafe { IsWindow(Some(Form)).as_bool() } || unsafe { IsIconic(Form).as_bool() } {
						return;
					}
					std::thread::sleep(std::time::Duration::from_millis(10));
				}
				if !unsafe { IsWindow(Some(Form)).as_bool() } || !unsafe { IsWindow(Some(Owner)).as_bool() } {
					return;
				}
				let FormShown = unsafe { IsWindowVisible(Form).as_bool() };
				let FormMin = unsafe { IsIconic(Form).as_bool() };
				let OwnerMin = unsafe { IsIconic(Owner).as_bool() };
				if should_fallback_minimize(FormShown, FormMin, OwnerMin) {
					unsafe {
						let _ = PostMessageW(Some(Owner), WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0));
					}
					wait_restored(Owner, Limit);
					if unsafe { IsWindow(Some(Form)).as_bool() } {
						unsafe {
							let _ = ShowWindowAsync(Form, SW_MINIMIZE);
						}
					}
				}
			});
		}
		return;
	}
	unsafe {
		let _ = ShowWindowAsync(H, SW_MINIMIZE);
	}

}

pub fn perform(Action: ClickAction, launch: Option<&Launch>) -> anyhow::Result<()> {
	match Action {
		ClickAction::Start => match launch {
			Some(L) => {
				if let Some(Exe) = resolve_tray_chat_program(L)
					&& let Some(Hwnd) = crate::tasklist::hidden_main_window_for_program(&Exe)
				{
					restore_hidden_main_window(Hwnd);
				} else {
					start(L)?;
				}
				Ok(())
			}
			None => Ok(()),
		},
		ClickAction::Raise(H) => {
			activate(H);
			Ok(())
		}
		ClickAction::Minimize(H) => {
			minimize(H);
			Ok(())
		}
	}
}

pub fn is_tray_chat_program(Path: &std::path::Path) -> bool {
	Path.file_name().is_some_and(|Name| {
		let Name = Name.to_string_lossy();
		Name.eq_ignore_ascii_case("qq.exe") || Name.eq_ignore_ascii_case("weixin.exe") || Name.eq_ignore_ascii_case("wechat.exe")
	})
}

pub fn resolve_tray_chat_program(launch: &Launch) -> Option<std::path::PathBuf> {
	match launch {
		Launch::Exe { path: Path, .. } => is_tray_chat_program(Path).then(|| Path.clone()),
		Launch::Link(Lnk) => {
			crate::shell::ensure_com();
			let Info = super::pins::read_link(Lnk)?;
			is_tray_chat_program(&Info.target).then_some(Info.target)
		}
		Launch::Packaged(_) => None,
	}
}

pub fn restore_hidden_main_window(Hwnd: isize) {

	use windows::Win32::UI::WindowsAndMessaging::{BringWindowToTop, SW_SHOW, ShowWindow};
	let_it_come_forward();
	let H = HWND(Hwnd as *mut _);
	if !unsafe { IsWindow(Some(H)).as_bool() } {
		return;
	}
	let Minimized = unsafe { IsIconic(H).as_bool() };
	unsafe {
		let _ = ShowWindow(H, if Minimized { SW_RESTORE } else { SW_SHOW });
	}
	if Minimized {
		wait_restored(H, std::time::Duration::from_millis(400));
	}
	crate::window::bring_to_front(Hwnd);
	unsafe {
		let _ = BringWindowToTop(H);
	}

}

pub fn friendly_name(Icon: &IconSource) -> Option<String> {
	match Icon {
		IconSource::Packaged(Id) => super::pins::packaged_name(Id),
		IconSource::File(P) | IconSource::Resource { file: P, .. } => file_description(P).or_else(|| P.file_stem().map(|S| S.to_string_lossy().into_owned())),
		IconSource::Shell(_) | IconSource::Window(_) => None,
	}
}

fn file_description(P: &std::path::Path) -> Option<String> {

	use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
	use windows::Win32::UI::Shell::PropertiesSystem::{GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreFromParsingName};
	crate::shell::ensure_com();
	let W = crate::wide::wide(P);
	unsafe {
		SHGetPropertyStoreFromParsingName::<_, _, IPropertyStore>(windows::core::PCWSTR(W.as_ptr()), None, GPS_DEFAULT)
			.ok()
			.and_then(|Store| {
				let Key = windows::Win32::Foundation::PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x0cef7d53_fa64_11d1_a203_0000f81fedee), pid: 3 };
				let V = Store.GetValue(&Key).ok()?;
				let S = PropVariantToStringAlloc(&V).ok()?;
				let Out = S.to_string().ok();
				windows::Win32::System::Com::CoTaskMemFree(Some(S.0 as *const _));
				Out
			})
			.filter(|S| !S.trim().is_empty())
	}

}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KnownNames {
	pub display: Option<String>,
	pub description: Option<String>,
}

pub fn known_names(Packaged: Option<&str>, Exe: Option<&std::path::Path>) -> KnownNames {

	let (Packaged, Exe) = (Packaged.map(str::to_string), Exe.map(std::path::Path::to_path_buf));
	crate::sta::call(std::time::Duration::from_secs(5), move || KnownNames {
		display: Packaged.as_deref().and_then(super::pins::packaged_name),
		description: Exe.as_deref().and_then(file_description),
	})
	.unwrap_or_default()

}

pub fn packaged_id(Aumid: Option<&str>) -> Option<&str> {
	Aumid.filter(|a| super::model::looks_packaged(a))
}

#[cfg(test)]
mod name_tests {
	use super::packaged_id;

	#[test]
	fn only_a_packaged_apps_id_is_asked_for_a_display_name() {

		assert_eq!(packaged_id(Some("Microsoft.Paint_8wekyb3d8bbwe!App")), Some("Microsoft.Paint_8wekyb3d8bbwe!App"));
		assert_eq!(packaged_id(Some("Microsoft.VisualStudioCode")), None);
		assert_eq!(packaged_id(None), None);

	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::path::PathBuf;

	#[test]
	fn every_way_the_dock_starts_something_lets_it_come_to_the_front() {

		let Src = include_str!("launch.rs");
		for Head in ["pub fn start(", "pub fn open_files(", "pub fn start_packaged_with("] {
			let Body = Src.split(Head).nth(1).and_then(|Rest| Rest.split("\n}").next()).expect("the function is there");
			assert!(Body.contains("let_it_come_forward();"), "{Head} starts a program without the right to the foreground");
		}

	}

	#[test]
	fn nothing_to_start_is_not_an_error() {
		assert!(perform(ClickAction::Start, None).is_ok());
	}

	#[test]
	fn only_qq_and_weixin_use_the_tray_chat_restore_path() {

		assert!(is_tray_chat_program(std::path::Path::new(r"C:\Program Files\Tencent\QQNT\QQ.exe")));
		assert!(is_tray_chat_program(std::path::Path::new(r"C:\Program Files\Tencent\Weixin\Weixin.exe")));
		assert!(is_tray_chat_program(std::path::Path::new(r"C:\Program Files\Tencent\WeChat\WeChat.exe")));
		assert!(!is_tray_chat_program(std::path::Path::new(r"C:\Program Files\Google\Chrome\Application\chrome.exe")));
		assert!(!is_tray_chat_program(std::path::Path::new(r"C:\Program Files\Tencent\QQNT\QQEX.exe")));
		assert_eq!(
			resolve_tray_chat_program(&Launch::Exe { path: PathBuf::from(r"C:\Program Files\Tencent\QQNT\QQ.exe"), args: String::new() }),
			Some(PathBuf::from(r"C:\Program Files\Tencent\QQNT\QQ.exe"))
		);
		assert_eq!(resolve_tray_chat_program(&Launch::Packaged("Example.App".into())), None);

	}

	#[test]
	fn a_minimised_window_whose_restore_was_refused_is_switched_to_the_alt_tab_way() {

		assert_eq!(way(true, false), Way::AltTab, "a program that runs as administrator refuses our restore");
		assert_eq!(way(true, true), Way::Front, "the restore was taken: the usual calls follow");
		assert_eq!(way(false, false), Way::Front, "not minimised: nothing was asked, nothing was refused");
		assert_eq!(way(false, true), Way::Front);

	}

	#[test]
	fn a_window_that_is_gone_is_left_alone() {

		activate(0);
		minimize(0);
		assert!(perform(ClickAction::Raise(0), None).is_ok());
		assert!(perform(ClickAction::Minimize(0), None).is_ok());

	}

	#[test]
	fn a_restore_goes_without_animation_as_the_shell_and_on_windows_10() {

		assert!(restore_without_animation(true, true));
		assert!(restore_without_animation(true, false));
		assert!(restore_without_animation(false, false), "Windows 10 beside Explorer: the Dock stands in for the taskbar");
		assert!(!restore_without_animation(false, true), "Windows 11 beside Explorer: the animation works");

	}

	#[test]
	fn names_of_programs_and_apps() {

		let N = friendly_name(&IconSource::File(PathBuf::from(r"C:\Windows\explorer.exe"))).unwrap();
		assert!(!N.is_empty());
		eprintln!("explorer.exe is called {N:?}");
		assert_eq!(friendly_name(&IconSource::Window(5)), None);
		assert_eq!(friendly_name(&IconSource::Shell("shell:RecycleBinFolder".into())), None);

	}

	#[test]
	fn delphi_tapplication_and_owned_forms_restore_through_syscommand() {

		assert_eq!(plan_restore(10, "TApplication", None, true), (RestorePlan::SysCommand(10), true));
		assert_eq!(plan_restore(10, "tapplication", None, false), (RestorePlan::SysCommand(10), false));
		assert_eq!(plan_restore(20, "TMainForm", Some((10, "TApplication", true)), false), (RestorePlan::SysCommand(10), true));
		assert_eq!(plan_restore(20, "TMainForm", Some((10, "TApplication", false)), true), (RestorePlan::ShowWindow(20), true));
		assert_eq!(plan_restore(20, "TMainForm", Some((10, "TApplication", true)), true), (RestorePlan::SysCommand(10), true));
		assert_eq!(plan_restore(20, "TMainForm", Some((10, "TApplication", false)), false), (RestorePlan::SysCommand(10), false));
		assert_eq!(plan_restore(30, "Notepad", None, true), (RestorePlan::ShowWindow(30), true));
		assert_eq!(plan_restore(40, "Dialog", Some((30, "Notepad", true)), false), (RestorePlan::ShowWindow(40), false));

	}

	#[test]
	fn delphi_minimize_falls_back_only_when_owner_minimized_without_the_form() {

		assert!(should_fallback_minimize(true, false, true));
		assert!(!should_fallback_minimize(true, true, true));
		assert!(!should_fallback_minimize(true, true, false));
		assert!(!should_fallback_minimize(true, false, false));
		assert!(!should_fallback_minimize(false, false, true), "hidden with its owner: it is minimized already");

	}
}

#[cfg(test)]
mod open_files_tests {
	use super::{after, quote_all};
	use std::path::PathBuf;

	#[test]
	fn dropped_files_follow_the_programs_own_arguments_each_in_quotes() {

		let Files = [PathBuf::from(r"C:\My Files\a.txt"), PathBuf::from(r"D:\")];
		assert_eq!(quote_all(&Files), r#""C:\My Files\a.txt" "D:\\""#, "a root's backslash is doubled before the quote");
		assert_eq!(after("--profile work", &quote_all(&Files[..1])), r#"--profile work "C:\My Files\a.txt""#);
		assert_eq!(after("  ", r#""x""#), r#""x""#);

	}
}

#[cfg(test)]
mod program_window_tests {
	use super::wait_for_program_window;
	use std::cell::Cell;

	#[test]
	fn a_window_that_appears_after_launch_can_be_activated() {

		let Waits = Cell::new(0);
		let Hwnd = wait_for_program_window(1, || 1, || (Waits.get() == 2).then_some(2), || Waits.set(Waits.get() + 1));
		assert_eq!(Hwnd, Some(2));
		assert_eq!(Waits.get(), 2);

	}

	#[test]
	fn an_already_open_window_can_be_activated_but_one_in_front_is_left_alone() {

		assert_eq!(wait_for_program_window(1, || 1, || Some(2), || panic!("no wait")), Some(2));
		assert_eq!(wait_for_program_window(1, || 1, || Some(1), || panic!("no wait")), None);

	}

	#[test]
	fn changing_foreground_cancels_the_request_and_a_missing_window_times_out() {

		let Front = Cell::new(1);
		assert_eq!(wait_for_program_window(1, || Front.get(), || None, || Front.set(3)), None);
		let Waits = Cell::new(0);
		assert_eq!(wait_for_program_window(1, || 1, || None, || Waits.set(Waits.get() + 1)), None);
		assert_eq!(Waits.get(), 20);

	}
}

use std::path::Path;

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
use windows::Win32::UI::Shell::{
	SEE_MASK_FLAG_NO_UI, SEE_MASK_HMONITOR, SEE_MASK_INVOKEIDLIST, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHELLEXECUTEINFOW_0, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::PCWSTR;

use crate::wide::wide;

pub fn launch_monitor() -> (u32, SHELLEXECUTEINFOW_0) {

	use windows::Win32::Foundation::{HANDLE, POINT};
	use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
	use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
	let mut Pt = POINT::default();
	let Mon = unsafe {
		if GetCursorPos(&mut Pt).is_err() {
			return (0, SHELLEXECUTEINFOW_0::default());
		}
		MonitorFromPoint(Pt, MONITOR_DEFAULTTONEAREST)
	};
	if Mon.is_invalid() {
		return (0, SHELLEXECUTEINFOW_0::default());
	}
	(SEE_MASK_HMONITOR, SHELLEXECUTEINFOW_0 { hMonitor: HANDLE(Mon.0) })

}

pub fn ensure_com() {
	unsafe {
		let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
	}
}

thread_local! {
	static UI_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

thread_local! {
	static OPEN_OWNER: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

pub fn own_foreground_window() -> isize {

	use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
	let Fg = unsafe { GetForegroundWindow() };
	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(Fg, Some(&mut Pid)) };
	if !Fg.is_invalid() && Pid == std::process::id() { Fg.0 as isize } else { 0 }

}

pub fn set_open_owner(Hwnd: isize) {
	OPEN_OWNER.with(|c| c.set(Hwnd));
}

pub fn mark_ui_thread() {
	UI_THREAD.with(|c| c.set(true));
}

fn off_ui<R: Send>(f: impl FnOnce() -> R + Send) -> R {

	if !UI_THREAD.with(|c| c.get()) {
		return f();
	}
	std::thread::scope(|S| S.spawn(f).join()).unwrap_or_else(|E| std::panic::resume_unwind(E))

}

fn shell_may_ask(path: &Path, Downloaded: bool) -> bool {

	let Ext = path.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default();
	Downloaded
		|| fw_core::openrules::runs_by_itself(&Ext)
		|| matches!(Ext.as_str(), "js" | "jse" | "wsf" | "wsh" | "msc" | "cpl" | "reg")

}

fn exec(path: &Path, Verb: Option<&str>, Args: Option<&str>) -> anyhow::Result<()> {

	let NoUi = if Verb.is_none() && shell_may_ask(path, crate::fileinfo::zone_blocked(path)) {
		0
	} else {
		SEE_MASK_FLAG_NO_UI
	};
	off_ui(|| exec_here(path, Verb, Args, NoUi))

}

fn exec_here(path: &Path, Verb: Option<&str>, Args: Option<&str>, NoUi: u32) -> anyhow::Result<()> {

	ensure_com();
	let File = wide(path);
	let VerbW = Verb.map(wide);
	let ArgsW = Args.map(wide);
	let Launch = fw_core::addrcmd::launch(path);
	let dir = Launch.dir.map(wide);
	let (MonMask, Monitor) = launch_monitor();
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
		hwnd: windows::Win32::Foundation::HWND(OPEN_OWNER.with(|c| c.get()) as *mut _),
		fMask: MonMask | SEE_MASK_NOASYNC | NoUi | if Launch.address { 0 } else { SEE_MASK_INVOKEIDLIST },
		lpVerb: VerbW.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
		lpFile: PCWSTR(File.as_ptr()),
		lpParameters: ArgsW.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
		lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
		nShow: SW_SHOWNORMAL.0,
		Anonymous: Monitor,
		..Default::default()
	};
	unsafe { ShellExecuteExW(&mut Info)? };
	Ok(())

}

pub fn run_program(Program: &Path, Args: &str, dir: Option<&Path>) -> anyhow::Result<()> {
	off_ui(|| run_program_here(Program, Args, dir))
}

fn run_program_here(Program: &Path, Args: &str, dir: Option<&Path>) -> anyhow::Result<()> {

	ensure_com();
	let (File, ArgsW, DirW) = (wide(Program), wide(Args), dir.map(wide));
	let (MonMask, Monitor) = launch_monitor();
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: MonMask | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
		lpFile: PCWSTR(File.as_ptr()),
		lpParameters: PCWSTR(ArgsW.as_ptr()),
		lpDirectory: DirW.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
		nShow: SW_SHOWNORMAL.0,
		Anonymous: Monitor,
		..Default::default()
	};
	unsafe { ShellExecuteExW(&mut Info)? };
	Ok(())

}

pub fn note_recent(path: &Path) {

	use windows::Win32::UI::Shell::{SHARD_PATHW, SHAddToRecentDocs};
	if !records_recent(path) {
		return;
	}
	let File = wide(path);
	unsafe { SHAddToRecentDocs(SHARD_PATHW.0 as u32, Some(File.as_ptr().cast())) };

}

pub fn records_recent(path: &Path) -> bool {
	!path.to_string_lossy().contains("://")
}

pub(crate) fn is_run_dialog_clsid(Raw: &str) -> bool {

	let S = Raw.trim().trim_matches('"').to_ascii_lowercase();
	let S = S.strip_prefix("shell:").unwrap_or(&S);
	let S = S.strip_prefix("::").unwrap_or(S);
	S == "{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"

}

fn is_run_dialog_path(path: &Path) -> bool {

	if is_run_dialog_clsid(&path.to_string_lossy()) {
		return true;
	}
	path.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk"))
		&& off_ui(|| crate::shortcut::target_parsing_name(path)).is_some_and(|T| is_run_dialog_clsid(&T))

}

pub fn open(path: &Path) -> anyhow::Result<()> {

	let path = crate::wide::openable_path(path)?;
	let path = path.as_path();
	if path.parent().is_some_and(|P| crate::network::server_root(P).is_some()) && path.to_str().is_some_and(|S| S.starts_with(r"\\")) {
		let Root = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
		std::process::Command::new(Root.join(r"System32\rundll32.exe"))
			.arg("printui.dll,PrintUIEntry")
			.arg("/in")
			.arg(format!("/n{}", path.display()))
			.spawn()?;
		return Ok(());
	}
	if let Some(Family) = path.to_str().and_then(crate::plm::family_of_link) {
		crate::plm::after_launch(Family);
	}
	if !crate::shell_switch::explorer_is_shell() && is_run_dialog_path(path) {
		if open_run_dialog() {
			return Ok(());
		}
		anyhow::bail!("Windows' Run dialog could not be opened");
	}
	if no_app_opens(path) {
		if UI_THREAD.with(|c| c.get()) {
			let P = path.to_path_buf();
			std::thread::spawn(move || {
				if let Err(E) = open_with(&P) {
					log::warn!("open with: {E:#}");
				}
			});
			return Ok(());
		}
		return open_with(path);
	}
	match exec(path, None, None) {
		Err(E) if app_missing(&E) => {
			log::info!("open {}: its program is gone ({E:#}); showing Open with", path.display());
			if UI_THREAD.with(|c| c.get()) {
				let P = path.to_path_buf();
				std::thread::spawn(move || {
					if let Err(E) = open_with(&P) {
						log::warn!("open with: {E:#}");
					}
				});
				return Ok(());
			}
			open_with(path)
		}
		R => R,
	}

}

fn app_missing(E: &anyhow::Error) -> bool {
	E.chain().filter_map(|c| c.downcast_ref::<windows::core::Error>()).any(|W| is_app_missing(W.code().0 as u32))
}

fn is_app_missing(Hr: u32) -> bool {
	matches!(Hr, 0x8004_01F5 | 0x8007_0483)
}

fn assoc_ext(path: &Path) -> String {
	format!(".{}", fw_core::openrules::type_ext(path).unwrap_or_default())
}

fn no_app_opens(path: &Path) -> bool {

	use windows::Win32::UI::Shell::{ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR, ASSOCSTR_COMMAND, ASSOCSTR_DELEGATEEXECUTE, ASSOCSTR_FRIENDLYAPPNAME, AssocQueryStringW};
	if !path.is_file() {
		return false;
	}
	let Ext = assoc_ext(path);
	let ExtW = wide(&Ext);
	let Has = |What: ASSOCSTR| {
		let mut Buf = [0u16; 1024];
		let mut Len = Buf.len() as u32;
		let Hr = unsafe {
			AssocQueryStringW(
				ASSOCF_INIT_IGNOREUNKNOWN,
				What,
				PCWSTR(ExtW.as_ptr()),
				windows::core::w!("open"),
				Some(windows::core::PWSTR(Buf.as_mut_ptr())),
				&mut Len,
			)
		};
		Hr.is_ok()
	};
	if Has(ASSOCSTR_FRIENDLYAPPNAME) || Has(ASSOCSTR_COMMAND) || Has(ASSOCSTR_DELEGATEEXECUTE) {
		return false;
	}
	!has_class(&Ext)

}

pub fn is_known_ext(Ext: &str) -> bool {

	use windows::Win32::System::Registry::{HKEY, HKEY_CLASSES_ROOT, KEY_READ, RegCloseKey, RegOpenKeyExW};
	if Ext.is_empty() {
		return false;
	}
	let Key = wide(&format!(".{Ext}"));
	let mut h = HKEY::default();
	if unsafe { RegOpenKeyExW(HKEY_CLASSES_ROOT, PCWSTR(Key.as_ptr()), Some(0), KEY_READ, &mut h) }.is_err() {
		return false;
	}
	unsafe {
		let _ = RegCloseKey(h);
	}
	true

}

fn has_class(Ext: &str) -> bool {

	use windows::Win32::System::Registry::{HKEY_CLASSES_ROOT, RRF_RT_REG_SZ, RegGetValueW};
	let Key = wide(Ext);
	let mut Buf = [0u16; 260];
	let mut Len = (Buf.len() * 2) as u32;
	let R = unsafe { RegGetValueW(HKEY_CLASSES_ROOT, PCWSTR(Key.as_ptr()), PCWSTR::null(), RRF_RT_REG_SZ, None, Some(Buf.as_mut_ptr() as *mut _), Some(&mut Len)) };
	R.is_ok() && Buf[0] != 0

}

fn windows_chooser(Win11: bool, Delegate: Option<&str>) -> bool {
	Win11 && Delegate.is_some_and(|d| d.eq_ignore_ascii_case("{e44e9428-bdbc-4987-a099-40dc8fd255e7}"))
}

fn explorer_chooser(path: &Path, Owner: Option<windows::Win32::Foundation::HWND>) -> anyhow::Result<()> {

	use windows::Win32::UI::Shell::SEE_MASK_CLASSNAME;
	ensure_com();
	let File = wide(path);
	let (MonMask, Monitor) = launch_monitor();
	let mut Info = SHELLEXECUTEINFOW {
		cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
		fMask: MonMask | SEE_MASK_CLASSNAME | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
		hwnd: Owner.unwrap_or_default(),
		lpVerb: windows::core::w!("openas"),
		lpFile: PCWSTR(File.as_ptr()),
		lpClass: windows::core::w!("Unknown"),
		nShow: SW_SHOWNORMAL.0,
		Anonymous: Monitor,
		..Default::default()
	};
	unsafe { ShellExecuteExW(&mut Info)? };
	Ok(())

}

pub fn open_with(path: &Path) -> anyhow::Result<()> {

	use windows::Win32::Foundation::ERROR_CANCELLED;
	use windows::Win32::System::Registry::HKEY_CLASSES_ROOT;
	use windows::Win32::UI::Shell::{OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OAIF_REGISTER_EXT, OPENASINFO, SHOpenWithDialog};
	let path = crate::wide::openable_path(path)?;
	let path = path.as_path();
	let Delegate = crate::bench::reg_string(HKEY_CLASSES_ROOT, r"Unknown\shell\openas\command", "DelegateExecute");
	if windows_chooser(crate::osver::is_win11(), Delegate.as_deref()) {
		match off_ui(|| explorer_chooser(path, None)) {
			Ok(()) => return Ok(()),
			Err(E) => log::warn!("open with: File Explorer's chooser could not be shown ({E:#}); trying SHOpenWithDialog"),
		}
	}
	ensure_com();
	let File = wide(path);
	let Info = OPENASINFO { pcszFile: PCWSTR(File.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC };
	match unsafe { SHOpenWithDialog(None, &Info) } {
		Ok(()) => Ok(()),
		Err(E) if E.code() == ERROR_CANCELLED.to_hresult() => Ok(()),
		Err(E) => {
			log::warn!("open with: the chooser could not be shown ({E}); trying the openas verb");
			exec(path, Some("openas"), None)
		}
	}

}

pub fn properties(path: &Path) -> anyhow::Result<()> {

	if let Some(Id) = crate::known::known_folder_id_for(path) {
		match off_ui(|| known_folder_properties(&Id)) {
			Ok(()) => return Ok(()),
			Err(E) => log::warn!("properties of a known folder {}: {E:#}; by its path instead", path.display()),
		}
	}
	exec(path, Some("properties"), None)

}

fn known_folder_properties(Id: &windows::core::GUID) -> anyhow::Result<()> {

	use windows::Win32::System::Com::CoTaskMemFree;
	use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderIDList};
	ensure_com();
	let Verb = wide("properties");
	let (MonMask, Monitor) = launch_monitor();
	unsafe {
		let Pidl = SHGetKnownFolderIDList(Id, KF_FLAG_DEFAULT.0 as u32, None)?;
		let mut Info = SHELLEXECUTEINFOW {
			cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
			fMask: MonMask | SEE_MASK_INVOKEIDLIST | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
			lpVerb: PCWSTR(Verb.as_ptr()),
			lpIDList: Pidl as *mut _,
			nShow: SW_SHOWNORMAL.0,
			Anonymous: Monitor,
			..Default::default()
		};
		let R = ShellExecuteExW(&mut Info);
		CoTaskMemFree(Some(Pidl as *const _));
		R?;
	}
	Ok(())

}

static TERMINAL: std::sync::Mutex<(String, String, Vec<String>)> = std::sync::Mutex::new((String::new(), String::new(), Vec::new()));

pub fn set_terminal(Program: &str, Profile: &str, Args: Vec<String>) {
	*TERMINAL.lock().unwrap_or_else(|E| E.into_inner()) = (Program.trim().trim_matches('"').to_string(), Profile.trim().to_string(), Args);
}

pub fn is_windows_terminal(Program: &str) -> bool {

	let Name = Path::new(Program.trim().trim_matches('"')).file_name().map(|N| N.to_string_lossy().to_lowercase()).unwrap_or_default();
	matches!(Name.as_str(), "wt" | "wt.exe" | "windowsterminal" | "windowsterminal.exe")

}

pub fn is_inalterm(Program: &str) -> bool {

	let Name = Path::new(Program.trim().trim_matches('"')).file_name().map(|N| N.to_string_lossy().to_lowercase()).unwrap_or_default();
	matches!(Name.as_str(), "inalterm" | "inalterm.exe")

}

pub fn is_inalterm_selected() -> bool {

	let Chosen = &TERMINAL.lock().unwrap_or_else(|E| E.into_inner()).0;
	is_inalterm(Chosen)

}

fn wt_profile_in(dir: &Path, Chosen: &str, Profile: String) -> String {

	let Profile = if is_windows_terminal(Chosen) { Profile } else { String::new() };
	if !Chosen.is_empty() && !is_windows_terminal(Chosen) {
		return Profile;
	}
	crate::wt_profiles::for_wsl_folder(dir, &Profile).unwrap_or(Profile)

}

fn wt_profile_args(Profile: &str) -> Vec<String> {
	if Profile.is_empty() { Vec::new() } else { vec!["-p".into(), wt_escaped(Profile)] }
}

const WT_VALUE_OPTIONS: &[&str] = &[
	"-w", "--window", "--pos", "-s", "--size", "--saved", "-p", "--profile", "-d", "--startingDirectory", "--title", "--tabColor", "--colorScheme",
	"--sessionId",
];
const WT_PLAIN_WORDS: &[&str] = &[
	"new-tab", "nt", "split-pane", "sp", "-M", "--maximized", "-F", "--fullscreen", "-f", "--focus", "-H", "--horizontal", "-V", "--vertical", "-D",
	"--duplicate", "--suppressApplicationTitle", "--useApplicationTitle", "--appendCommandLine", "--inheritEnvironment", "--reloadEnvironment",
];

fn wt_commands(Args: &[String]) -> Vec<Vec<&str>> {

	let mut Commands = vec![Vec::new()];
	for Arg in Args {
		let mut Start = 0;
		for (At, _) in Arg.match_indices(';') {
			if Arg[..At].ends_with('\\') {
				continue;
			}
			if Start < At {
				Commands.last_mut().unwrap().push(&Arg[Start..At]);
			}
			Commands.push(Vec::new());
			Start = At + 1;
		}
		if Start < Arg.len() || Arg.is_empty() {
			Commands.last_mut().unwrap().push(&Arg[Start..]);
		}
	}
	Commands

}

fn wt_custom_args(Args: &[String], dir: &str, DefaultPs: &dyn Fn() -> bool) -> Vec<String> {

	let mut Out = Vec::new();
	for (I, Command) in wt_commands(Args).into_iter().enumerate() {
		if I > 0 {
			Out.push(";".to_string());
		}
		let (mut Own, mut Option) = (true, None);
		let (mut Start, mut Profile, mut Known) = (None, "", true);
		for Arg in Command {
			let mut Folder = None;
			if Own {
				match Option.take() {
					Some("-d" | "--startingDirectory") => Folder = Arg.strip_prefix("{folder}"),
					Some("-p" | "--profile") => Profile = Arg,
					Some(_) => {}
					None if WT_VALUE_OPTIONS.contains(&Arg) => Option = Some(Arg),
					None => {
						Own = WT_PLAIN_WORDS.contains(&Arg);
						Known &= !matches!(Arg, "-D" | "--duplicate" | "--appendCommandLine");
					}
				}
			}
			match Folder {
				Some(Rest) => {
					Out.push(format!("{}{Rest}", wt_escaped(dir)));
					Start = Some(format!("{dir}{}", Rest.replace(r"\;", ";")));
				}
				None => Out.push(Arg.to_string()),
			}
		}
		if Own && Known
			&& let Some(Start) = Start.filter(|Start| ps_misreads(Start))
			&& (if Profile.is_empty() { DefaultPs() } else { is_windows_powershell_profile(Profile) })
		{
			Out.push(powershell().to_string_lossy().into_owned());
			Out.extend(ps_start_args(&Start).iter().map(|a| wt_escaped(a)));
		}
	}
	Out

}

pub fn wt_folder_misplaced(Args: &[String]) -> bool {
	wt_custom_args(Args, "", &|| false).iter().any(|Arg| Arg.contains("{folder}"))
}

pub fn wt_arguments_for(Profile: &str) -> String {

	let mut Args = wt_profile_args(Profile);
	Args.extend(["-d".to_string(), "{folder}".to_string()]);
	command_line(&Args)

}

fn command_line(Args: &[String]) -> String {

	let Quoted = |Arg: &String| {
		if !Arg.is_empty() && !Arg.contains([' ', '\t', '"']) {
			return Arg.clone();
		}
		let (mut Out, mut Slashes) = (String::from("\""), 0);
		for c in Arg.chars() {
			if c == '"' {
				Out.push_str(&"\\".repeat(Slashes + 1));
			}
			Slashes = if c == '\\' { Slashes + 1 } else { 0 };
			Out.push(c);
		}
		Out.push_str(&"\\".repeat(Slashes));
		Out.push('"');
		Out
	};
	Args.iter().map(Quoted).collect::<Vec<_>>().join(" ")

}

fn terminal_dir_args(Program: &str, dir: &str, WtPs: bool) -> Vec<String> {
	match Program {
		"cmder.exe" => vec!["/START".into(), dir.into()],
		"conemu.exe" | "conemu64.exe" => vec!["-Dir".into(), dir.into()],
		"wt.exe" | "windowsterminal.exe" => wt_start_args(dir, WtPs),
		"wezterm.exe" | "wezterm-gui.exe" => vec!["start".into(), "--cwd".into(), dir.into()],
		"inalterm.exe" => vec!["--cwd".into(), dir.into()],
		"alacritty.exe" => vec!["--working-directory".into(), dir.into()],
		"rexapp.exe" => vec![dir.into()],
		"powershell.exe" => ps_start_args(dir),
		"pwsh.exe" => vec!["-NoExit".into()],
		_ => Vec::new(),
	}
}

pub fn open_terminal(dir: &Path) -> anyhow::Result<()> {
	off_ui(|| open_terminal_here(dir))
}

fn open_terminal_here(dir: &Path) -> anyhow::Result<()> {

	let (Chosen, Profile, Custom) = TERMINAL.lock().unwrap_or_else(|E| E.into_inner()).clone();
	let Profile = wt_profile_in(dir, &Chosen, Profile);
	let Custom = (is_windows_terminal(&Chosen) && !Custom.is_empty()).then(|| wt_custom_args(&Custom, &dir.to_string_lossy(), &wt_default_is_windows_powershell));
	let WtPs = ps_misreads(&dir.to_string_lossy()) && wt_profile_is_windows_powershell(&Profile);
	if !Chosen.is_empty() {
		let Name = Path::new(&Chosen).file_name().map(|N| N.to_string_lossy().to_lowercase()).unwrap_or_default();
		let Name = if Name.ends_with(".exe") || Name.contains('.') { Name } else { format!("{Name}.exe") };
		let Args = Custom.clone().unwrap_or_else(|| {
			let mut Args = wt_profile_args(&Profile);
			Args.extend(terminal_dir_args(&Name, &dir.to_string_lossy(), WtPs));
			Args
		});
		match std::process::Command::new(&Chosen).args(&Args).current_dir(dir).spawn() {
			Ok(_) => return Ok(()),
			Err(E) => log::warn!("terminal {Chosen}: {E}"),
		}
	}
	let d = dir.to_string_lossy();
	let Wt = match windows_terminal() {
		Some(Wt) => {
			let Args = Custom.unwrap_or_else(|| [wt_profile_args(&Profile), wt_start_args(&d, WtPs)].concat());
			std::process::Command::new(Wt).args(Args).spawn().is_ok()
		}
		None => false,
	};
	if !Wt {
		std::process::Command::new(powershell()).args(ps_start_args(&d)).current_dir(dir).spawn()?;
	}
	Ok(())

}

fn ps_misreads(dir: &str) -> bool {
	dir.contains(['[', ']'])
}

fn ps_go_to(dir: &str) -> String {
	format!("Set-Location -LiteralPath '{}'", ps_single_quoted(dir))
}

fn ps_start_args(dir: &str) -> Vec<String> {

	let mut Args = vec!["-NoExit".to_string()];
	if ps_misreads(dir) {
		Args.extend(["-Command".to_string(), ps_go_to(dir)]);
	}
	Args

}

fn wt_start_args(dir: &str, WtPs: bool) -> Vec<String> {

	let mut Args = vec!["-d".to_string(), wt_escaped(dir)];
	if WtPs && ps_misreads(dir) {
		Args.push(powershell().to_string_lossy().into_owned());
		Args.extend(ps_start_args(dir).iter().map(|a| wt_escaped(a)));
	}
	Args

}

const WT_WINDOWS_POWERSHELL: &str = "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}";

pub(crate) fn wt_default_profile(Settings: &str) -> Option<&str> {

	let Rest = &Settings[Settings.find("\"defaultProfile\"")? + "\"defaultProfile\"".len()..];
	let Rest = Rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
	Some(&Rest[..Rest.find('"')?])

}

fn wt_default_is_windows_powershell() -> bool {

	let Some(Local) = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from) else { return false };
	[
		r"Packages\Microsoft.WindowsTerminal_8wekyb3d8bbwe\LocalState\settings.json",
		r"Packages\Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe\LocalState\settings.json",
		r"Microsoft\Windows Terminal\settings.json",
	]
	.iter()
	.find_map(|P| std::fs::read_to_string(Local.join(P)).ok())
	.and_then(|S| wt_default_profile(&S).map(is_windows_powershell_profile))
	.unwrap_or(false)

}

fn is_windows_powershell_profile(Profile: &str) -> bool {
	Profile.eq_ignore_ascii_case(WT_WINDOWS_POWERSHELL) || Profile.eq_ignore_ascii_case("Windows PowerShell")
}

fn wt_profile_is_windows_powershell(Profile: &str) -> bool {
	if Profile.is_empty() { wt_default_is_windows_powershell() } else { is_windows_powershell_profile(Profile) }
}

fn windows_terminal() -> Option<std::path::PathBuf> {

	let P = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\WindowsApps\wt.exe");
	std::fs::symlink_metadata(&P).is_ok().then_some(P)

}

fn powershell() -> std::path::PathBuf {

	let Root = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
	Root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe")

}

fn wt_escaped(dir: &str) -> String {
	dir.replace(';', r"\;")
}

fn ps_single_quoted(S: &str) -> String {

	let mut Out = String::with_capacity(S.len() + 2);
	for c in S.chars() {
		if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
			Out.push(c);
		}
		Out.push(c);
	}
	Out

}

pub fn open_terminal_admin(dir: &Path) -> anyhow::Result<()> {
	off_ui(|| open_terminal_admin_here(dir))
}

pub fn run_elevated(Program: &Path, Args: &[String], dir: &Path) -> anyhow::Result<()> {
	off_ui(|| {
		ensure_com();
		let (File, Args, Verb, Cwd) = (wide(Program), wide(command_line(Args)), wide("runas"), wide(dir));
		let mut Info = SHELLEXECUTEINFOW {
			cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
			fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
			lpVerb: PCWSTR(Verb.as_ptr()),
			lpFile: PCWSTR(File.as_ptr()),
			lpParameters: PCWSTR(Args.as_ptr()),
			lpDirectory: PCWSTR(Cwd.as_ptr()),
			nShow: SW_SHOWNORMAL.0,
			..Default::default()
		};
		match unsafe { ShellExecuteExW(&mut Info) } {
			Ok(()) => Ok(()),
			Err(E) if E.code().0 as u32 == 0x8007_04C7 => Ok(()),
			Err(E) => Err(E.into()),
		}
	})
}

fn chosen_admin_terminal(Chosen: &str, dir: &Path) -> Option<(String, String)> {

	if Chosen.is_empty() || is_windows_terminal(Chosen) {
		return None;
	}
	let Name = Path::new(Chosen).file_name().map(|N| N.to_string_lossy().to_lowercase()).unwrap_or_default();
	let Name = if Name.ends_with(".exe") || Name.contains('.') { Name } else { format!("{Name}.exe") };
	let d = dir.to_string_lossy();
	let Args = match Name.as_str() {
		"powershell.exe" | "pwsh.exe" => vec!["-NoExit".into(), "-Command".into(), ps_go_to(&d)],
		"cmd.exe" if d.contains('%') => return None,
		"cmd.exe" => return Some((Chosen.to_string(), format!("/K cd /d \"{d}\""))),
		_ => terminal_dir_args(&Name, &d, false),
	};
	Some((Chosen.to_string(), command_line(&Args)))

}

fn open_terminal_admin_here(dir: &Path) -> anyhow::Result<()> {

	let Run = |File: &str, Args: &str| -> windows::core::Result<()> {
		ensure_com();
		let (File, Args, Verb, Cwd) = (wide(File), wide(Args), wide("runas"), wide(dir));
		let mut Info = SHELLEXECUTEINFOW {
			cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
			fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
			lpVerb: PCWSTR(Verb.as_ptr()),
			lpFile: PCWSTR(File.as_ptr()),
			lpParameters: PCWSTR(Args.as_ptr()),
			lpDirectory: PCWSTR(Cwd.as_ptr()),
			nShow: SW_SHOWNORMAL.0,
			..Default::default()
		};
		unsafe { ShellExecuteExW(&mut Info) }
	};
	let Declined = |E: &windows::core::Error| E.code().0 as u32 == 0x8007_04C7;
	let (Chosen, Profile, Custom) = TERMINAL.lock().unwrap_or_else(|E| E.into_inner()).clone();
	let Profile = wt_profile_in(dir, &Chosen, Profile);
	let Custom = (is_windows_terminal(&Chosen) && !Custom.is_empty()).then(|| command_line(&wt_custom_args(&Custom, &dir.to_string_lossy(), &wt_default_is_windows_powershell)));
	if let Some((File, Args)) = chosen_admin_terminal(&Chosen, dir) {
		match Run(&File, &Args) {
			Ok(()) => return Ok(()),
			Err(E) if Declined(&E) => return Ok(()),
			Err(E) => log::warn!("terminal (admin) {File}: {E}"),
		}
	}
	let First = match windows_terminal() {
		Some(Wt) => {
			let Args = Custom.unwrap_or_else(|| terminal_args(dir, &Profile, ps_misreads(&dir.to_string_lossy()) && wt_profile_is_windows_powershell(&Profile)));
			Run(&Wt.to_string_lossy(), &Args)
		}
		None => Err(windows::core::Error::from(windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult())),
	};
	match First {
		Ok(()) => Ok(()),
		Err(E) if Declined(&E) => Ok(()),
		Err(_) => match Run(&powershell().to_string_lossy(), &powershell_args(dir)) {
			Ok(()) => Ok(()),
			Err(E) if Declined(&E) => Ok(()),
			Err(E) => Err(E.into()),
		},
	}

}

fn terminal_args(dir: &Path, Profile: &str, WtPs: bool) -> String {

	let d = wt_escaped(&dir.to_string_lossy());
	let Tail = if d.ends_with('\\') { "\\" } else { "" };
	let Profile = if Profile.is_empty() {
		String::new()
	} else {
		let P = wt_escaped(&Profile.replace('"', ""));
		let Slashes = "\\".repeat(P.len() - P.trim_end_matches('\\').len());
		format!("-p \"{P}{Slashes}\" ")
	};
	let Ps = if WtPs && ps_misreads(&d) { format!(" \"{}\" {}", powershell().display(), wt_escaped(&powershell_args(dir))) } else { String::new() };
	format!("{Profile}-d \"{d}{Tail}\"{Ps}")

}

fn powershell_args(dir: &Path) -> String {
	format!("-NoExit -Command \"{}\"", ps_go_to(&dir.to_string_lossy()))
}

pub fn resolve_shell_path(S: &str) -> Option<std::path::PathBuf> {

	use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH};
	ensure_com();
	let W = crate::wide::wide(S.trim());
	unsafe {
		let Item: IShellItem = SHCreateItemFromParsingName(windows::core::PCWSTR(W.as_ptr()), None).ok()?;
		let P = Item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
		let Out = P.to_string().ok();
		windows::Win32::System::Com::CoTaskMemFree(Some(P.0 as *const _));
		Out.map(std::path::PathBuf::from)
	}

}

#[cfg(test)]
mod shell_path_tests {
	#[test]
	fn resolves_known_shell_paths() {

		let P = super::resolve_shell_path("shell:Windows").expect("shell:Windows");
		assert!(P.to_string_lossy().to_lowercase().ends_with("windows"), "{P:?}");
		assert!(super::resolve_shell_path("shell:RecycleBinFolder").is_none());

	}
}

pub fn suppress_critical_error_dialogs() {

	use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX, SetErrorMode};
	unsafe {
		SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
	}

}

pub fn notify_updated(dir: &std::path::Path) {

	use windows::Win32::UI::Shell::{SHCNE_UPDATEDIR, SHCNF_PATHW, SHChangeNotify};
	let W = crate::wide::wide(dir);
	unsafe { SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW, Some(W.as_ptr() as *const _), None) };

}

pub fn open_with_dialog(Owner: windows::Win32::Foundation::HWND, path: &Path) -> anyhow::Result<()> {

	use windows::Win32::System::Registry::HKEY_CLASSES_ROOT;
	use windows::Win32::UI::Shell::{OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OAIF_REGISTER_EXT, OPENASINFO, SHOpenWithDialog};
	let Delegate = crate::bench::reg_string(HKEY_CLASSES_ROOT, r"Unknown\shell\openas\command", "DelegateExecute");
	if windows_chooser(crate::osver::is_win11(), Delegate.as_deref()) {
		match explorer_chooser(path, Some(Owner)) {
			Ok(()) => return Ok(()),
			Err(E) => log::warn!("properties: File Explorer's chooser could not be shown ({E:#}); trying SHOpenWithDialog"),
		}
	}
	ensure_com();
	let File = wide(path);
	let Info = OPENASINFO { pcszFile: PCWSTR(File.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_REGISTER_EXT | OAIF_EXEC };
	unsafe { SHOpenWithDialog(Some(Owner), &Info)? };
	Ok(())

}

type RunFileDlgFn = unsafe extern "system" fn(
	windows::Win32::Foundation::HWND,
	windows::Win32::UI::WindowsAndMessaging::HICON,
	PCWSTR,
	PCWSTR,
	PCWSTR,
	u32,
);

static RUN_DLG_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static RUN_DLG_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

#[derive(Default)]
struct RunDialogState {
	cbt_hook: isize,
	prepared: bool,
}

thread_local! {
	static RUN_TIMER_TICKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
	static RUN_DLG_STATE: std::cell::RefCell<RunDialogState> = std::cell::RefCell::new(RunDialogState::default());
}

fn run_dialog_position(Work: [i32; 4], DlgW: i32, DlgH: i32, Dpi: u32, Rtl: bool) -> (i32, i32) {

	let Margin = (12 * Dpi.max(96) as i32 + 48) / 96;
	let MaxX = (Work[2] - DlgW).max(Work[0]);
	let MaxY = (Work[3] - DlgH).max(Work[1]);
	let RawX = if Rtl { Work[2] - DlgW - Margin } else { Work[0] + Margin };
	let RawY = Work[3] - DlgH - Margin;
	(RawX.clamp(Work[0], MaxX), RawY.clamp(Work[1], MaxY))

}

fn resolve_run_file_dlg() -> Option<RunFileDlgFn> {

	use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
	use windows::core::{PCSTR, w};
	unsafe {
		let Hmod = GetModuleHandleW(w!("shell32.dll")).or_else(|_| LoadLibraryW(w!("shell32.dll"))).ok()?;
		let Proc = GetProcAddress(Hmod, PCSTR(61usize as *const u8))?;
		Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, RunFileDlgFn>(Proc))
	}

}

pub fn open_run_dialog() -> bool {

	use std::sync::atomic::Ordering;
	use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
	use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint};
	use windows::Win32::System::Com::CoUninitialize;
	use windows::Win32::System::Threading::GetCurrentThreadId;
	use windows::Win32::UI::HiDpi::GetDpiForWindow;
	use windows::Win32::UI::WindowsAndMessaging::{
		CallNextHookEx, EnumThreadWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongW, GetWindowRect, HCBT_ACTIVATE,
		HHOOK, HICON, IsWindowVisible, KillTimer, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetTimer, SetWindowPos,
		SetWindowsHookExW, UnhookWindowsHookEx, WH_CBT, WS_EX_LAYOUTRTL,
	};
	use windows::core::BOOL;

	let Existing = RUN_DLG_HWND.load(Ordering::Acquire);
	if Existing != 0 && crate::window::exists(Existing) {
		let _ = std::thread::Builder::new().name("fw-run-focus".into()).spawn(move || {
			crate::window::bring_to_front_quietly(Existing);
		});
		return true;
	}
	let Some(RunFileDlg) = resolve_run_file_dlg() else {
		return false;
	};
	if RUN_DLG_OPEN.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
		return true;
	}

	unsafe fn is_dialog_class(hwnd: HWND) -> bool {

		let mut Buf = [0u16; 16];
		let N = unsafe { GetClassNameW(hwnd, &mut Buf) } as usize;
		N == 6 && Buf[..6] == [b'#' as u16, b'3' as u16, b'2' as u16, b'7' as u16, b'7' as u16, b'0' as u16]

	}

	unsafe fn prepare_run_dialog(hwnd: HWND) {

		let (Already, Hook) = RUN_DLG_STATE.with(|S| {
			let mut St = S.borrow_mut();
			if St.prepared {
				return (true, 0);
			}
			St.prepared = true;
			let Hook = std::mem::take(&mut St.cbt_hook);
			(false, Hook)
		});
		if Already {
			return;
		}
		RUN_DLG_HWND.store(hwnd.0 as isize, Ordering::Release);
		if Hook != 0 {
			let _ = unsafe { UnhookWindowsHookEx(HHOOK(Hook as *mut _)) };
		}
		unsafe {
			let mut Rc = RECT::default();
			if GetWindowRect(hwnd, &mut Rc).is_ok() {
				let mut Mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
				let Mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
				if GetMonitorInfoW(Mon, &mut Mi).as_bool() {
					let Work = [Mi.rcWork.left, Mi.rcWork.top, Mi.rcWork.right, Mi.rcWork.bottom];
					let Dpi = GetDpiForWindow(hwnd);
					let Rtl = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYOUTRTL.0) != 0;
					let (X, Y) = run_dialog_position(Work, Rc.right - Rc.left, Rc.bottom - Rc.top, Dpi, Rtl);
					let _ = SetWindowPos(hwnd, None, X, Y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
				}
			}
		}

	}

	unsafe extern "system" fn run_cbt_hook(Code: i32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

		if Code == HCBT_ACTIVATE as i32 {
			let hwnd = HWND(Wp.0 as *mut _);
			if unsafe { is_dialog_class(hwnd) } {
				unsafe { prepare_run_dialog(hwnd) };
			}
		}
		unsafe { CallNextHookEx(None, Code, Wp, Lp) }

	}

	unsafe extern "system" fn find_run_dialog(hwnd: HWND, Lp: LPARAM) -> BOOL {
		unsafe {
			if !IsWindowVisible(hwnd).as_bool() {
				return BOOL(1);
			}
			if is_dialog_class(hwnd) {
				*(Lp.0 as *mut isize) = hwnd.0 as isize;
				return BOOL(0);
			}
			BOOL(1)
		}
	}

	unsafe extern "system" fn bring_run_timer(_hwnd: HWND, _msg: u32, Id: usize, _time: u32) {

		let Ticks = RUN_TIMER_TICKS.with(|c| {
			let Next = c.get().saturating_add(1);
			c.set(Next);
			Next
		});
		let mut Found: isize = 0;
		unsafe {
			let _ = EnumThreadWindows(GetCurrentThreadId(), Some(find_run_dialog), LPARAM(&mut Found as *mut isize as isize));
			if Found != 0 {
				prepare_run_dialog(HWND(Found as *mut _));
				let _ = KillTimer(None, Id);
				crate::window::bring_to_front_quietly(Found);
			} else if Ticks >= 30 {
				let _ = KillTimer(None, Id);
			}
		}

	}

	struct Cleanup {
		timer_id: usize,
		com_ok: bool,
	}
	impl Drop for Cleanup {
		fn drop(&mut self) {

			if self.timer_id != 0 {
				let _ = unsafe { KillTimer(None, self.timer_id) };
			}
			RUN_DLG_STATE.with(|S| {
				let St = std::mem::take(&mut *S.borrow_mut());
				if St.cbt_hook != 0 {
					let _ = unsafe { UnhookWindowsHookEx(HHOOK(St.cbt_hook as *mut _)) };
				}
			});
			RUN_DLG_HWND.store(0, Ordering::Release);
			RUN_DLG_OPEN.store(false, Ordering::Release);
			if self.com_ok {
				unsafe { CoUninitialize() };
			}

		}
	}

	let Spawned = std::thread::Builder::new().name("fw-run-dialog".into()).spawn(move || {
		let ComOk = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
		RUN_TIMER_TICKS.with(|c| c.set(0));
		let CbtHook = unsafe { SetWindowsHookExW(WH_CBT, Some(run_cbt_hook), None, GetCurrentThreadId()) }.map_or(0, |h| h.0 as isize);
		RUN_DLG_STATE.with(|S| {
			*S.borrow_mut() = RunDialogState { cbt_hook: CbtHook, prepared: false };
		});
		let TimerId = unsafe { SetTimer(None, 0, 20, Some(bring_run_timer)) };
		let _cleanup = Cleanup { timer_id: TimerId, com_ok: ComOk };
		unsafe {
			RunFileDlg(HWND::default(), HICON::default(), PCWSTR::null(), PCWSTR::null(), PCWSTR::null(), 0);
		}
	});
	if Spawned.is_err() {
		RUN_DLG_OPEN.store(false, Ordering::Release);
		return false;
	}
	true

}

#[cfg(test)]
mod tests {
	use std::path::Path;

	#[test]
	fn a_program_is_started_on_the_pointers_monitor() {

		let (Mask, Mon) = super::launch_monitor();
		if Mask == 0 {
			assert!(unsafe { Mon.hMonitor }.is_invalid());
		} else {
			assert_eq!(Mask, windows::Win32::UI::Shell::SEE_MASK_HMONITOR);
			assert!(!unsafe { Mon.hMonitor }.is_invalid());
		}

	}

	#[test]
	fn a_dotfile_is_looked_up_by_its_own_extension() {

		assert_eq!(super::assoc_ext(Path::new(r"C:\x\notes.txt")), ".txt");
		assert_eq!(super::assoc_ext(Path::new(r"C:\x\.gitignore")), ".gitignore");
		assert_eq!(super::assoc_ext(Path::new(r"C:\x\README")), ".");

	}

	#[test]
	fn only_what_smartscreen_asks_about_lets_the_shell_show_a_window() {

		for P in [r"C:\x\setup.exe", r"C:\x\run.BAT", r"C:\x\tool.msi", r"C:\x\link.lnk", r"C:\x\a.ps1", r"C:\x\a.js"] {
			assert!(super::shell_may_ask(Path::new(P), false), "{P}");
		}
		assert!(super::shell_may_ask(Path::new(r"C:\x\photo.jpg"), true), "a downloaded file");
		for P in [r"C:\x\photo.jpg", r"C:\x\notes.txt", r"C:\x\archive.zip", r"C:\x\noext"] {
			assert!(!super::shell_may_ask(Path::new(P), false), "{P}");
		}

	}

	#[test]
	fn a_missing_program_is_told_from_other_open_failures() {

		assert!(super::is_app_missing(0x8004_01F5));
		assert!(super::is_app_missing(0x8007_0483));
		assert!(!super::is_app_missing(0x8007_0002), "the file itself missing is an error, not a missing program");
		assert!(!super::is_app_missing(0x8007_0005));
		let E = anyhow::Error::new(windows::core::Error::from_hresult(windows::core::HRESULT(0x8004_01F5u32 as i32))).context("open");
		assert!(super::app_missing(&E));

	}

	#[test]
	fn windows_own_chooser_is_used_only_while_nothing_replaced_it() {

		let Own = "{e44e9428-bdbc-4987-a099-40dc8fd255e7}";
		assert!(super::windows_chooser(true, Some(Own)));
		assert!(super::windows_chooser(true, Some(&Own.to_uppercase())), "a CLSID is the same in capitals");
		assert!(!super::windows_chooser(true, None), "360 Total Security renames the value (issue 1147)");
		assert!(!super::windows_chooser(true, Some("{00000000-0000-0000-0000-000000000000}")), "another program's");
		assert!(!super::windows_chooser(false, Some(Own)), "Windows 10 has \"Always\" in SHOpenWithDialog (issue 2528)");

	}

	#[test]
	fn a_file_type_nothing_opens_is_told_apart() {

		let dir = std::env::temp_dir().join(format!("fw-noapp-{}", std::process::id()));
		std::fs::create_dir_all(&dir).unwrap();
		let Unknown = dir.join("a.rfzzqq9");
		let Text = dir.join("a.txt");
		std::fs::write(&Unknown, b"x").unwrap();
		std::fs::write(&Text, b"x").unwrap();
		assert!(super::no_app_opens(&Unknown));
		assert!(!super::no_app_opens(&Text), "Notepad opens .txt on every Windows");
		let Dot = dir.join(".txt");
		std::fs::write(&Dot, b"x").unwrap();
		assert!(!super::no_app_opens(&Dot), "a file named .txt is a text file");
		for Name in ["a.exe", "a.bat", "a.cmd", "a.lnk", "a.cpl"] {
			let f = dir.join(Name);
			std::fs::write(&f, b"x").unwrap();
			assert!(!super::no_app_opens(&f), "{Name}");
		}
		assert!(!super::no_app_opens(&dir), "a folder is not a file");
		assert!(!super::no_app_opens(Path::new("https://foldwick.example")), "an address is not a file");
		let _ = std::fs::remove_dir_all(&dir);

	}

	#[test]
	fn addresses_are_not_recorded_as_recent() {

		assert!(super::records_recent(Path::new(r"C:\Users\me\Documents")));
		assert!(super::records_recent(Path::new(r"\\nas\share\folder")));
		assert!(!super::records_recent(Path::new("ftp://user:secret@example.com/pub")));
		assert!(!super::records_recent(Path::new("ftp://example.com/pub")));

	}

	#[test]
	fn elevated_terminal_arguments() {

		assert_eq!(super::terminal_args(Path::new(r"C:\Users\a b"), "", false), r#"-d "C:\Users\a b""#);
		assert_eq!(super::terminal_args(Path::new(r"D:\"), "", false), r#"-d "D:\\""#);
		assert_eq!(super::terminal_args(Path::new(r"C:\w"), "{2ece5bfe-50ed-5f3a-ab87-5cd4baafed2b}", false), r#"-p "{2ece5bfe-50ed-5f3a-ab87-5cd4baafed2b}" -d "C:\w""#);
		assert_eq!(super::terminal_args(Path::new(r"C:\w"), r#"My "odd";name"#, false), r#"-p "My odd\;name" -d "C:\w""#);
		assert!(super::is_windows_terminal("wt.exe") && super::is_windows_terminal(r"C:\x\WindowsTerminal.exe") && super::is_windows_terminal("WT"));
		assert!(!super::is_windows_terminal("pwsh.exe") && !super::is_windows_terminal(""));
		assert_eq!(super::wt_profile_args("Git Bash"), ["-p", "Git Bash"]);
		assert!(super::wt_profile_args("").is_empty());
		assert!(super::wt_profile_is_windows_powershell("{61C54BBD-c2c6-5271-96e7-009a87ff44bf}"));
		assert!(super::wt_profile_is_windows_powershell("Windows PowerShell"));
		assert!(!super::wt_profile_is_windows_powershell("{2ece5bfe-50ed-5f3a-ab87-5cd4baafed2b}"));
		let Ps = super::terminal_args(Path::new(r"C:\dl\[TEST]"), super::WT_WINDOWS_POWERSHELL, true);
		assert!(Ps.starts_with(r#"-p "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}" -d "C:\dl\[TEST]" "#), "{Ps}");
		assert!(Ps.ends_with(r#"-NoExit -Command "Set-Location -LiteralPath 'C:\dl\[TEST]'""#), "{Ps}");
		assert_eq!(super::powershell_args(Path::new(r"C:\it's")), r#"-NoExit -Command "Set-Location -LiteralPath 'C:\it''s'""#);

	}

	#[test]
	fn a_folder_name_stays_a_folder_name_in_the_elevated_terminal() {

		let Ps = super::powershell_args(Path::new("C:\\x\u{2019}y\u{2018}"));
		assert_eq!(Ps, "-NoExit -Command \"Set-Location -LiteralPath 'C:\\x\u{2019}\u{2019}y\u{2018}\u{2018}'\"");
		for Q in ['\u{201A}', '\u{201B}'] {
			assert_eq!(super::ps_single_quoted(&Q.to_string()), format!("{Q}{Q}"));
		}
		assert_eq!(super::terminal_args(Path::new(r"C:\a;b"), "", false), r#"-d "C:\a\;b""#);
		assert!(super::powershell().is_absolute());
		assert!(super::powershell().ends_with(r"WindowsPowerShell\v1.0\powershell.exe"));

	}

	#[test]
	fn run_file_dlg_ordinal_is_exported_by_shell32() {
		assert!(super::resolve_run_file_dlg().is_some());
	}

	#[test]
	fn run_dialog_clsid_and_shell_uri_are_recognised() {

		assert!(super::is_run_dialog_clsid("shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"));
		assert!(super::is_run_dialog_clsid("::{2559A1F3-21D7-11D4-BDAF-00C04F60B9F0}"));
		assert!(super::is_run_dialog_clsid("  \"{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}\" "));
		assert!(!super::is_run_dialog_clsid("shell:MyComputerFolder"));
		assert!(!super::is_run_dialog_clsid("shell:::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"));

	}

	#[test]
	fn run_dialog_lands_at_bottom_corner_of_work_area() {

		let Work = [0, 0, 2560, 1380];
		assert_eq!(super::run_dialog_position(Work, 413, 213, 96, false), (12, 1380 - 213 - 12));
		assert_eq!(super::run_dialog_position(Work, 413, 213, 96, true), (2560 - 413 - 12, 1380 - 213 - 12));
		assert_eq!(super::run_dialog_position(Work, 600, 300, 144, false), (18, 1380 - 300 - 18));
		assert_eq!(super::run_dialog_position([10, 20, 300, 200], 500, 300, 96, false), (10, 20));

	}
}

#[cfg(test)]
mod wt_argument_tests {
	use super::{command_line, wt_arguments_for, wt_custom_args, wt_folder_misplaced};

	fn argv(Text: &str) -> Vec<String> {

		use windows::Win32::Foundation::{HLOCAL, LocalFree};
		use windows::Win32::UI::Shell::CommandLineToArgvW;
		let Wide: Vec<u16> = format!("wt {Text}").encode_utf16().chain([0]).collect();
		let mut Count = 0;
		unsafe {
			let List = CommandLineToArgvW(windows::core::PCWSTR(Wide.as_ptr()), &mut Count);
			assert!(!List.is_null());
			let Args = std::slice::from_raw_parts(List, Count as usize).iter().skip(1).map(|P| P.to_string().unwrap()).collect();
			let _ = LocalFree(Some(HLOCAL(List.cast())));
			Args
		}

	}

	fn terminal_reads(Line: &str) -> Vec<Vec<String>> {

		let mut Commands = vec![Vec::new()];
		for Arg in argv(Line) {
			let mut Word = String::new();
			let mut Before = None;
			let mut Cut = false;
			for c in Arg.chars() {
				if c == ';' && Before != Some('\\') {
					if !Word.is_empty() {
						Commands.last_mut().unwrap().push(std::mem::take(&mut Word).replace(r"\;", ";"));
					}
					Commands.push(Vec::new());
					Cut = true;
				} else {
					Word.push(c);
				}
				Before = Some(c);
			}
			if !Word.is_empty() || !Cut {
				Commands.last_mut().unwrap().push(Word.replace(r"\;", ";"));
			}
		}
		Commands

	}

	#[test]
	fn a_profile_that_ends_in_a_backslash_stays_one_argument() {
		for P in ["x\\", "x\\\\", "two words\\", "x"] {
			assert_eq!(argv(&super::terminal_args(std::path::Path::new(r"C:\My Folder"), P, false)), ["-p", P, "-d", r"C:\My Folder"]);
		}
	}

	fn opened(Text: &str, dir: &str) -> Vec<Vec<String>> {
		terminal_reads(&command_line(&wt_custom_args(&argv(Text), dir, &|| false)))
	}

	#[test]
	fn every_tab_and_pane_gets_the_folder_as_it_is_named() {

		let Folders = [r"C:\work", r"C:\", r"C:\two words", r"C:\two words\", r"C:\a;b", r"C:\;b", r"C:\end;", r"C:\R&D (x86) [1]", r"C:\Iğdır 日本", r"\\server\share\", r"C:\{folder}"];
		let Texts = [
			r#"-d {folder} ; split-pane -p "Git Bash" -d {folder}"#,
			r#"-d {folder}; split-pane -p "Git Bash" -d {folder}"#,
			r#"-d {folder};split-pane -p "Git Bash" -d {folder}"#,
			r#"-d {folder} ;split-pane -p "Git Bash" -d {folder}"#,
			r#"-d "{folder}" ; split-pane -p "Git Bash" -d "{folder}""#,
		];
		for dir in Folders {
			for Text in Texts {
				assert_eq!(opened(Text, dir), [vec!["-d", dir], vec!["split-pane", "-p", "Git Bash", "-d", dir]], "{Text} in {dir}");
			}
		}

	}

	#[test]
	fn the_folder_follows_windows_terminals_own_options() {

		assert_eq!(opened("-w 0 nt --title x -d {folder} pwsh -NoLogo", r"C:\w"), [["-w", "0", "nt", "--title", "x", "-d", r"C:\w", "pwsh", "-NoLogo"]]);
		assert_eq!(opened("-M ; sp -V -s .3 --startingDirectory {folder}", r"C:\w"), [vec!["-M"], vec!["sp", "-V", "-s", ".3", "--startingDirectory", r"C:\w"]]);
		assert_eq!(opened(r"-d {folder}\src", r"C:\w"), [["-d", r"C:\w\src"]]);
		assert_eq!(opened(r#"--title "a\;b" -d {folder}"#, r"C:\w"), [["--title", "a;b", "-d", r"C:\w"]], "an escaped separator stays a semicolon");
		assert_eq!(opened(r#"--title "" -d {folder}"#, r"C:\w"), [["--title", "", "-d", r"C:\w"]], "an empty value keeps its place");

	}

	#[test]
	fn a_folders_name_never_gets_into_a_programs_command_line() {

		let Refused = [
			"{folder}",
			"tool --open {folder}",
			"-d {folder} tool --open {folder}",
			"nt tool sub -d {folder}",
			"-M tool -d {folder}",
			"-- tool -d {folder}",
			"--unknown -d {folder}",
			"--title {folder}",
			"--startingDirectory={folder}",
			r"-d C:\x\{folder}",
			"-d {folder} ; sp tool {folder}",
		];
		for Text in Refused {
			assert!(wt_folder_misplaced(&argv(Text)), "{Text}");
			let Line = wt_custom_args(&argv(Text), r"C:\the folder", &|| false);
			assert!(Line.iter().enumerate().all(|(i, a)| !a.contains("the folder") || (i == 1 && Line[0] == "-d")), "{Text}: {Line:?}");
		}
		for Text in ["", "-M", "-d {folder}", r"-d {folder}\src ; sp -d {folder}"] {
			assert!(!wt_folder_misplaced(&argv(Text)), "{Text}");
		}

	}

	#[test]
	fn windows_powershells_panes_are_told_a_folder_with_square_brackets() {

		let dir = r"C:\it's [a;b]";
		let Ps = super::powershell().to_string_lossy().into_owned();
		let Go = r"Set-Location -LiteralPath 'C:\it''s [a;b]'";
		let Told = |Text: &str, DefaultPs: bool| -> Vec<bool> {
			let Read = terminal_reads(&command_line(&wt_custom_args(&argv(Text), dir, &|| DefaultPs)));
			Read.iter().map(|Command| Command.ends_with(&[Ps.clone(), "-NoExit".into(), "-Command".into(), Go.into()])).collect()
		};
		assert_eq!(Told(r#"-d {folder}; sp -p "Git Bash" -d {folder}; sp -d {folder}"#, true), [true, false, true]);
		assert_eq!(Told(r#"-d {folder}; sp -p "Windows PowerShell" -d {folder}"#, false), [false, true]);
		assert_eq!(Told("-d {folder} cmd ; sp -D -d {folder} ; nt --appendCommandLine -d {folder} ; nt", true), [false, false, false, false]);
		assert_eq!(opened("-d {folder}", r"C:\work"), [["-d", r"C:\work"]]);
		assert_eq!(wt_custom_args(&argv("-d {folder}"), r"C:\work", &|| panic!("asked for nothing")), ["-d", r"C:\work"]);

	}

	#[test]
	fn a_profile_becomes_the_text_to_start_from() {

		assert_eq!(wt_arguments_for(""), "-d {folder}");
		assert_eq!(wt_arguments_for("Git Bash"), r#"-p "Git Bash" -d {folder}"#);
		for Name in ["Git Bash", "odd;name", r#"My "odd" one"#, r"ends in\", r"ends in \"] {
			let Text = wt_arguments_for(Name);
			assert!(!wt_folder_misplaced(&argv(&Text)), "{Text}");
			assert_eq!(opened(&Text, r"C:\w"), [["-p", Name, "-d", r"C:\w"]], "{Text}");
		}

	}

	#[test]
	fn a_command_line_reads_back_as_the_same_arguments() {

		let mut Words = vec![String::new()];
		let mut Last = Words.clone();
		for _ in 0..5 {
			Last = Last.iter().flat_map(|W| ['a', ' ', '\t', '\\', '"', ';'].map(|c| format!("{W}{c}"))).collect();
			Words.extend(Last.iter().cloned());
		}
		for Word in Words {
			let Args = ["first".to_string(), Word, "last".to_string()];
			assert_eq!(argv(&command_line(&Args)), Args, "{Args:?}");
		}

	}
}

#[cfg(test)]
mod terminal_tests {
	use super::terminal_dir_args;

	#[test]
	fn terminals_that_keep_their_own_start_folder_are_told_the_folder() {

		assert_eq!(terminal_dir_args("cmder.exe", r"C:\work", false), ["/START", r"C:\work"]);
		assert_eq!(terminal_dir_args("conemu64.exe", r"C:\work", false), ["-Dir", r"C:\work"]);
		assert_eq!(terminal_dir_args("wt.exe", r"C:\work", false), ["-d", r"C:\work"]);
		assert_eq!(terminal_dir_args("rexapp.exe", r"C:\work", false), [r"C:\work"]);
		assert!(terminal_dir_args("cmd.exe", r"C:\work", false).is_empty());

	}

	#[test]
	fn the_administrator_row_starts_the_terminal_chosen_in_settings() {

		let dir = std::path::Path::new(r"C:\work dir");
		assert_eq!(
			super::chosen_admin_terminal(r"C:\Tools\inalterm.exe", dir),
			Some((r"C:\Tools\inalterm.exe".into(), r#"--cwd "C:\work dir""#.into()))
		);
		assert_eq!(super::chosen_admin_terminal("cmd.exe", dir).map(|(_, a)| a), Some(r#"/K cd /d "C:\work dir""#.into()));
		assert_eq!(super::chosen_admin_terminal("cmd", std::path::Path::new(r"C:\a&calc")).map(|(_, a)| a), Some(r#"/K cd /d "C:\a&calc""#.into()), "a name is never a command");
		assert!(super::chosen_admin_terminal("cmd.exe", std::path::Path::new(r"C:\%CMDCMDLINE%&calc&")).is_none(), "nor is a variable in it");
		assert!(super::chosen_admin_terminal("pwsh.exe", std::path::Path::new(r"C:\100%")).is_some());
		assert!(super::chosen_admin_terminal("", dir).is_none());
		assert!(super::chosen_admin_terminal("wt.exe", dir).is_none());

	}

	#[test]
	fn windows_powershell_is_told_a_folder_with_square_brackets_itself() {

		let Go = r"Set-Location -LiteralPath 'C:\dl\[TEST]'";
		assert_eq!(terminal_dir_args("powershell.exe", r"C:\dl\[TEST]", false), ["-NoExit", "-Command", Go]);
		assert_eq!(terminal_dir_args("powershell.exe", r"C:\dl\a`b", false), ["-NoExit"]);
		assert_eq!(terminal_dir_args("pwsh.exe", r"C:\dl\[TEST]", false), ["-NoExit"]);
		let Ps = super::powershell().to_string_lossy().into_owned();
		assert_eq!(terminal_dir_args("wt.exe", r"C:\dl\[TEST]", true), ["-d", r"C:\dl\[TEST]", Ps.as_str(), "-NoExit", "-Command", Go]);
		assert_eq!(terminal_dir_args("wt.exe", r"C:\dl\[TEST]", false), ["-d", r"C:\dl\[TEST]"]);
		assert_eq!(terminal_dir_args("wt.exe", r"C:\work", true), ["-d", r"C:\work"]);
		let Args = terminal_dir_args("wt.exe", r"C:\it's [a;b]", true);
		assert_eq!(Args[1], r"C:\it's [a\;b]");
		assert_eq!(Args[5], r"Set-Location -LiteralPath 'C:\it''s [a\;b]'");
		assert_eq!(
			super::terminal_args(std::path::Path::new(r"C:\dl\[TEST]"), "", true),
			format!(r#"-d "C:\dl\[TEST]" "{Ps}" -NoExit -Command "{Go}""#)
		);
		assert_eq!(super::terminal_args(std::path::Path::new(r"C:\work"), "", true), r#"-d "C:\work""#);

	}

	#[test]
	fn the_default_profile_is_read_out_of_windows_terminals_settings() {

		let Text = "{\n    \"$help\": \"x\",\n    \"defaultProfile\": \"{61C54BBD-c2c6-5271-96e7-009a87ff44bf}\",\n    \"profiles\": {}\n}";
		assert!(super::wt_default_profile(Text).is_some_and(|d| d.eq_ignore_ascii_case(super::WT_WINDOWS_POWERSHELL)));
		assert_eq!(super::wt_default_profile("{ \"defaultProfile\" : \"Ubuntu\" }"), Some("Ubuntu"));
		assert_eq!(super::wt_default_profile("{ \"profiles\": {} }"), None);
		assert_eq!(super::wt_default_profile("{ \"defaultProfile\": 3 }"), None);

	}
}

#[cfg(test)]
mod recent_tests {
	#[test]
	#[ignore = "writes one entry to this PC's recent items and removes it again"]
	fn a_noted_file_is_one_of_windows_recent_items() {

		let dir = std::env::current_exe().unwrap().parent().unwrap().join("fw-recent-probe");
		std::fs::create_dir_all(&dir).unwrap();
		let File = dir.join("fw-recent-probe-341.txt");
		std::fs::write(&File, "probe").unwrap();
		let Link = crate::dock::startrecent::recent_dir().unwrap().join("fw-recent-probe-341.txt.lnk");
		let _ = std::fs::remove_file(&Link);
		super::note_recent(&File);
		let T = std::time::Instant::now();
		while !Link.exists() && T.elapsed() < std::time::Duration::from_secs(5) {
			std::thread::sleep(std::time::Duration::from_millis(100));
		}
		let There = Link.exists();
		let _ = std::fs::remove_file(&Link);
		let _ = std::fs::remove_dir_all(&dir);
		assert!(There, "no shortcut in the recent items after {:?}", T.elapsed());

	}
}

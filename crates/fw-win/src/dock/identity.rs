use std::collections::HashMap;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::tasklist::{self, Task};

unsafe extern "system" {
	fn GetApplicationUserModelId(process: HANDLE, len: *mut u32, id: *mut u16) -> i32;
}

#[link(name = "ntdll")]
unsafe extern "system" {
	fn NtQueryInformationProcess(process: HANDLE, class: u32, info: *mut std::ffi::c_void, len: u32, written: *mut u32) -> i32;
}

pub fn process_aumid(Pid: u32) -> Option<String> {
	explicit_aumid(Pid).or_else(|| packaged_aumid(Pid))
}

const IDS_FRESH: std::time::Duration = std::time::Duration::from_secs(60);

struct ShortcutIds {
	by_exe: HashMap<String, Vec<String>>,
	built_at: Option<std::time::Instant>,
}

fn shortcut_ids() -> &'static std::sync::Mutex<ShortcutIds> {

	static IDS: std::sync::OnceLock<std::sync::Mutex<ShortcutIds>> = std::sync::OnceLock::new();
	IDS.get_or_init(|| std::sync::Mutex::new(ShortcutIds { by_exe: HashMap::new(), built_at: None }))

}

fn shortcut_ids_of(Program: &std::path::Path) -> Vec<String> {

	let Key = program_key(Program);
	let mut Ids = shortcut_ids().lock().unwrap_or_else(|p| p.into_inner());
	if Ids.built_at.is_none_or(|T| T.elapsed() >= IDS_FRESH) {
		Ids.by_exe = start_menu_ids();
		Ids.built_at = Some(std::time::Instant::now());
	}
	Ids.by_exe.get(&Key).cloned().unwrap_or_default()

}

fn program_key(p: &std::path::Path) -> String {
	p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

fn start_menu_ids() -> HashMap<String, Vec<String>> {

	let mut Out = HashMap::new();
	for Root in crate::apps_direct::start_menu_roots() {
		collect_shortcut_ids(&Root, 4, &mut Out, &super::pins::read_link);
	}
	Out

}

fn collect_shortcut_ids(
	Dir: &std::path::Path,
	Depth: usize,
	Out: &mut HashMap<String, Vec<String>>,
	Read: &impl Fn(&std::path::Path) -> Option<super::pins::LinkFacts>,
) {

	let Ok(Entries) = std::fs::read_dir(Dir) else { return };
	for Entry in Entries.flatten() {
		let Path = Entry.path();
		if Entry.file_type().is_ok_and(|K| K.is_dir()) {
			if Depth > 0 {
				collect_shortcut_ids(&Path, Depth - 1, Out, Read);
			}
			continue;
		}
		if !Path.extension().is_some_and(|E| E.eq_ignore_ascii_case("lnk")) {
			continue;
		}
		if let Some(Facts) = Read(&Path) {
			if let Some(Id) = Facts.aumid.filter(|S| !S.trim().is_empty()) {
				let Ids = Out.entry(program_key(&Facts.target)).or_default();
				if !Ids.iter().any(|Known| Known.eq_ignore_ascii_case(&Id)) {
					Ids.push(Id);
				}
			}
		}
	}

}

pub fn with_implicit_ids(
	Tasks: Vec<Task>,
	shortcut_ids: impl Fn(&std::path::Path) -> Vec<String>,
	InUse: impl Fn(&std::path::Path, &[String]) -> Option<String>,
) -> Vec<Task> {

	let mut Decided: HashMap<String, Option<String>> = HashMap::new();
	Tasks
		.into_iter()
		.map(|mut T| {
			if T.app_id.is_none() && let Some(Exe) = &T.exe {
				let Id = Decided.entry(program_key(Exe)).or_insert_with(|| {
					let Candidates = shortcut_ids(Exe);
					if Candidates.is_empty() {
						return None;
					}
					InUse(Exe, &Candidates).filter(|Id| Candidates.iter().any(|Known| Known.eq_ignore_ascii_case(Id)))
				});
				T.app_id = Id.clone();
			}
			T
		})
		.collect()

}

fn id_in_use(Program: &std::path::Path, Candidates: &[String]) -> Option<String> {

	use windows::Win32::Foundation::CloseHandle;
	use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
	let Name = Program.file_name()?.to_string_lossy().into_owned();
	let Snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
	let mut Entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
	let mut Found = None;
	unsafe {
		if Process32FirstW(Snap, &mut Entry).is_ok() {
			loop {
				let End = Entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(Entry.szExeFile.len());
				if String::from_utf16_lossy(&Entry.szExeFile[..End]).eq_ignore_ascii_case(&Name)
					&& let Some(Id) = process_aumid(Entry.th32ProcessID)
					&& let Some(Candidate) = Candidates.iter().find(|c| c.eq_ignore_ascii_case(&Id))
				{
					Found = Some(Candidate.clone());
					break;
				}
				if Process32NextW(Snap, &mut Entry).is_err() {
					break;
				}
			}
		}
		let _ = CloseHandle(Snap);
	}
	Found

}

fn explicit_aumid(Pid: u32) -> Option<String> {
	unsafe {
		let H = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid).ok()?;
		let mut Buf = [0u8; 1024];
		let mut Written = 0u32;
		let Status = NtQueryInformationProcess(H, 50, Buf.as_mut_ptr() as *mut _, Buf.len() as u32, &mut Written);
		let _ = CloseHandle(H);
		if Status < 0 {
			return None;
		}
		explicit_aumid_from_info(&Buf, Written)
	}
}

fn explicit_aumid_from_info(Buf: &[u8], Written: u32) -> Option<String> {

	let Written = Written as usize;
	if Written < 6 || Written > Buf.len() {
		return None;
	}
	let Flags = u32::from_le_bytes(Buf[0..4].try_into().ok()?);
	let Len = u16::from_le_bytes(Buf[4..6].try_into().ok()?) as usize;
	if Flags & 0x1000 == 0 || Len == 0 || Len % 2 != 0 || 6 + Len > Written {
		return None;
	}
	let Units: Vec<u16> = Buf[6..6 + Len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
	let Id = String::from_utf16_lossy(&Units);
	let Id = Id.trim_end_matches('\0');
	(!Id.is_empty()).then(|| Id.to_string())

}

fn packaged_aumid(Pid: u32) -> Option<String> {
	unsafe {
		let H = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, Pid).ok()?;
		let mut Len = 512u32;
		let mut Buf = vec![0u16; Len as usize];
		let R = GetApplicationUserModelId(H, &mut Len, Buf.as_mut_ptr());
		let _ = CloseHandle(H);
		(R == 0 && Len > 1).then(|| String::from_utf16_lossy(&Buf[..(Len - 1) as usize]))
	}
}

pub fn with_process_ids(Tasks: Vec<Task>, mut Lookup: impl FnMut(u32) -> Option<String>) -> Vec<Task> {

	let mut Seen: HashMap<u32, Option<String>> = HashMap::new();
	Tasks
		.into_iter()
		.map(|mut T| {
			if T.app_id.is_none() {
				T.app_id = Seen.entry(T.pid).or_insert_with(|| Lookup(T.pid)).clone();
			}
			use_store_id(&mut T, store_id);
			T
		})
		.collect()

}

pub fn running_groups() -> Vec<(String, Vec<Task>)> {
	running_groups_on(false)
}

pub fn running_groups_on(AllDesktops: bool) -> Vec<(String, Vec<Task>)> {

	let Tasks = with_process_ids(tasklist::tasks_on(AllDesktops), process_aumid);
	tasklist::grouped(with_implicit_ids(Tasks, shortcut_ids_of, id_in_use))

}

pub(super) fn store_id(Exe: &std::path::Path) -> Option<String> {

	let Root = Exe.ancestors().find(|p| p.parent().and_then(|D| D.file_name()).is_some_and(|S| S.eq_ignore_ascii_case("WindowsApps")))?;
	let Full = Root.file_name()?.to_str()?;
	if !Full.contains('_') { return None; }
	static CACHE: std::sync::LazyLock<std::sync::Mutex<HashMap<std::path::PathBuf, Option<String>>>> = std::sync::LazyLock::new(Default::default);
	if let Some(Id) = CACHE.lock().ok()?.get(Exe) {
		return Id.clone();
	}
	let Resolve = || {
		let Installed = super::iconload::package_path(Full)?;
		if !Installed.as_os_str().eq_ignore_ascii_case(Root.as_os_str()) { return None; }
		let Relative = Exe.strip_prefix(Root).ok()?.to_str()?.replace('/', "\\");
		let Xml = std::fs::read_to_string(Installed.join("AppxManifest.xml")).ok()?;
		crate::apps::manifest_app_id(Full, &Relative, &Xml, true)
	};
	let Id = Resolve();
	CACHE.lock().ok()?.insert(Exe.to_owned(), Id.clone());
	Id

}

fn use_store_id(T: &mut Task, Resolve: impl FnOnce(&std::path::Path) -> Option<String>) {

	let Some(Exe) = &T.exe else { return };
	if T.relaunch.is_some() || T.app_id.as_deref().is_some_and(|Id| {
		super::model::looks_packaged(Id) || super::model::is_web_app(&Id.to_ascii_lowercase())
			|| Exe.file_name().is_some_and(|N| N.eq_ignore_ascii_case("firefox.exe"))
	}) { return; }
	if let Some(Id) = Resolve(Exe) {
		T.app_id = Some(Id);
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::path::PathBuf;

	fn task(Hwnd: isize, Pid: u32, Exe: &str, Id: Option<&str>) -> Task {
		Task { hwnd: Hwnd, title: String::new(), pid: Pid, exe: Some(PathBuf::from(Exe)), app_id: Id.map(String::from), minimized: false, relaunch: None }
	}

	#[test]
	fn store_desktop_windows_keep_the_start_pin_and_logo_even_after_closing() {

		use super::super::{model::{self, DockItem, IconSource, Launch, PinnedApp}, ownpins};

		let Exe = r"C:\Program Files\WindowsApps\OpenAI.Codex_1.2.3.4_x64__2p2nqsd0c76g0\app\ChatGPT.exe";
		let Logo = IconSource::Packaged("OpenAI.Codex_2p2nqsd0c76g0!App".into());
		let Pin = PinnedApp { name: "ChatGPT".into(), aumid: Some("OpenAI.Codex_2p2nqsd0c76g0!App".to_lowercase()), exe: None, launch: Launch::Packaged("OpenAI.Codex_2p2nqsd0c76g0!App".into()), icon: Logo.clone() };
		let mut Tasks = vec![task(1, 10, Exe, None), task(2, 10, Exe, Some("desktop.runtime"))];
		for T in &mut Tasks {
			use_store_id(T, |_| Some("OpenAI.Codex_2p2nqsd0c76g0!App".into()));
		}
		let Groups = tasklist::grouped(Tasks);
		let Items = model::merge(&[Pin], Groups.clone(), 2);
		let Apps: Vec<_> = Items.iter().filter_map(|I| if let DockItem::App(a) = I { Some(a) } else { None }).collect();
		assert_eq!(Apps.len(), 1);
		assert!(Apps[0].pinned && Apps[0].active && Apps[0].windows.len() == 2);
		assert_eq!(Apps[0].icon, Logo);
		let Running = model::merge(&[], Groups, 1);
		let DockItem::App(a) = &Running[0] else { panic!() };
		let Saved = ownpins::pin_from_app(a).unwrap().to_pinned();
		assert_eq!(Saved.launch, Launch::Packaged("OpenAI.Codex_2p2nqsd0c76g0!App".into()));
		let Closed = model::merge(&[Saved], vec![], 0);
		let DockItem::App(a) = &Closed[0] else { panic!() };
		assert!(!a.running());
		assert_eq!(a.icon, Logo);

	}

	#[test]
	fn store_lookup_respects_sites_other_entries_and_shared_executables() {

		for Id in ["MSEdge._crx_123", "Other_family!App", "Firefox:taskbartab"] {
			let mut T = task(1, 10, "host.exe", Some(Id));
			use_store_id(&mut T, |_| panic!("already identified"));
		}
		let Xml = r#"<Package><Applications><Application Id="One" Executable="app/host.exe"/><Application Id="Two" Executable="app\HOST.exe"/></Applications></Package>"#;
		let Full = "Sample.App_1.2.3.4_x64__publisherid";
		assert_eq!(crate::apps::manifest_app_id(Full, r"app\host.exe", Xml, true), None);
		assert_eq!(crate::apps::manifest_app_id(Full, r"other\host.exe", Xml, true), None);

	}

	#[test]
	fn a_window_without_an_id_takes_its_process_s_and_one_with_an_id_keeps_it() {

		let Tasks = vec![
			task(1, 10, r"C:\Program Files\WindowsApps\telegrammessengerllp.telegramdesktop_7.3.3.0_x64__t4vj0pshhgkwm\telegram.exe", None),
			task(2, 11, r"C:\Program Files\Google\Chrome\Application\chrome.exe", Some("Chrome")),
			task(3, 12, r"C:\Users\x\AppData\Local\Discord\app-1\discord.exe", None),
			task(4, 13, r"C:\Program Files\WindowsApps\5319275a.whatsappdesktop_2.2642.101.0_x64__cv1g1gvanyjgm\whatsapp.root.exe", None),
		];
		let Out = with_process_ids(Tasks, |Pid| match Pid {
			10 => Some("TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store".to_string()),
			13 => Some("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".to_string()),
			11 => Some("never asked".to_string()),
			_ => None,
		});
		assert_eq!(Out[0].app_id.as_deref(), Some("TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store"));
		assert_eq!(Out[1].app_id.as_deref(), Some("Chrome"), "the window's own id wins");
		assert_eq!(Out[2].app_id, None, "a program that sets neither id stays grouped by its path");
		assert_eq!(Out[0].group(), "TelegramMessengerLLP.TelegramDesktop_t4vj0pshhgkwm!Telegram.TelegramDesktop.Store".to_lowercase());
		assert_eq!(Out[3].group(), "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App".to_lowercase(), "no longer a group named after a path under WindowsApps");

	}

	#[test]
	fn a_shortcuts_id_is_read_by_the_program_it_starts() {

		use crate::dock::pins::LinkFacts;
		let Dir = std::env::temp_dir().join(format!("fw-ids-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("sub")).unwrap();
		for Name in ["qq.lnk", "also.lnk", "other.lnk", "sub/both.lnk", "notes.txt"] {
			std::fs::write(Dir.join(Name), b"").unwrap();
		}
		let Facts = |Target: &str, Id: Option<&str>| LinkFacts {
			target: PathBuf::from(Target),
			aumid: Id.map(String::from),
			args: String::new(),
			icon_file: String::new(),
			icon_index: 0,
		};
		let Read = |p: &std::path::Path| match p.file_name().and_then(|N| N.to_str()) {
			Some("qq.lnk") => Some(Facts(r"C:\Program Files\Tencent\QQNT\QQ.exe", Some("QQ"))),
			Some("also.lnk") => Some(Facts(r"c:/program files/tencent/qqnt/QQ.exe", Some("qq"))),
			Some("other.lnk") => Some(Facts(r"C:\Apps\Other.exe", None)),
			Some("both.lnk") => Some(Facts(r"C:\Apps\Same.exe", Some("Same"))),
			_ => None,
		};
		let mut Out = HashMap::new();
		collect_shortcut_ids(&Dir, 1, &mut Out, &Read);
		let Qq = &Out["c:\\program files\\tencent\\qqnt\\qq.exe"];
		assert!(Qq.len() == 1 && Qq[0].eq_ignore_ascii_case("QQ"), "a program's id, once, whatever its case: {Qq:?}");
		assert_eq!(Out["c:\\apps\\same.exe"], ["Same".to_string()], "a shortcut in a subfolder is read");
		assert_eq!(Out.len(), 2, "a shortcut that names no id adds nothing, and a file that is not one is not read");
		let mut Missing = HashMap::new();
		collect_shortcut_ids(&Dir.join("not-there"), 1, &mut Missing, &Read);
		assert!(Missing.is_empty());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_shortcuts_id_is_used_only_when_the_program_already_uses_it() {

		let Qq = r"C:\Program Files\Tencent\QQNT\QQ.exe";
		let Tasks = vec![task(1, 10, Qq, None), task(2, 11, Qq, None)];
		let Out = with_implicit_ids(Tasks, |_| vec!["QQ".into()], |_, _| Some("QQ".into()));
		assert_eq!(Out.iter().map(|t| t.app_id.as_deref()).collect::<Vec<_>>(), [Some("QQ"), Some("QQ")]);
		assert_eq!(tasklist::grouped(Out).len(), 1, "one button, as Explorer has");
		let Out = with_implicit_ids(vec![task(1, 20, r"C:\Windows\System32\cmd.exe", None)], |_| vec!["anaconda.CmdExe.anaconda3.base".into()], |_, _| None);
		assert_eq!(Out[0].app_id, None);
		let Out = with_implicit_ids(vec![task(1, 10, Qq, None)], |_| vec!["QQ".into()], |_, _| Some("Other".into()));
		assert_eq!(Out[0].app_id, None);
		let Out = with_implicit_ids(vec![task(1, 10, Qq, None)], |_| Vec::new(), |_, _| panic!("asked about a program with no ids"));
		assert_eq!(Out[0].app_id, None);

	}

	#[test]
	fn a_process_is_asked_once_however_many_windows_it_has() {

		let Tasks = vec![task(1, 10, "a.exe", None), task(2, 10, "a.exe", None), task(3, 10, "a.exe", None), task(4, 20, "b.exe", None)];
		let mut Asked = Vec::new();
		let Out = with_process_ids(Tasks, |Pid| {
			Asked.push(Pid);
			Some(format!("P{Pid}_x!A"))
		});
		assert_eq!(Asked, vec![10, 20]);
		assert!(Out.iter().take(3).all(|t| t.app_id.as_deref() == Some("P10_x!A")));
		assert_eq!(tasklist::grouped(Out).len(), 2);

	}

	fn info(Flags: u32, Id: &str) -> Vec<u8> {

		let Units: Vec<u16> = Id.encode_utf16().collect();
		let Len = (Units.len() * 2) as u16;
		let mut Buf = Vec::with_capacity(6 + Len as usize);
		Buf.extend_from_slice(&Flags.to_le_bytes());
		Buf.extend_from_slice(&Len.to_le_bytes());
		for U in Units {
			Buf.extend_from_slice(&U.to_le_bytes());
		}
		Buf

	}

	#[test]
	fn an_explicit_process_id_is_read_and_a_path_or_shortcut_is_not() {

		let Wps = info(0x5000, "Kingsoft.Office.KPrometheus");
		assert_eq!(explicit_aumid_from_info(&Wps, Wps.len() as u32).as_deref(), Some("Kingsoft.Office.KPrometheus"));
		let Ours = info(0x5080, "velopack.foldwick");
		assert_eq!(explicit_aumid_from_info(&Ours, Ours.len() as u32).as_deref(), Some("velopack.foldwick"));
		for (Flags, Path) in [
			(0x0100, r"C:\Program Files\Kingsoft\WPS Office\12.1.0.29670\office6\wps.exe"),
			(0x0801, r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\微信\微信.lnk"),
		] {
			let Buf = info(Flags, Path);
			assert_eq!(explicit_aumid_from_info(&Buf, Buf.len() as u32), None, "{Flags:#x} {Path}");
		}
		let Full = info(0x5000, "Kingsoft.Office.KPrometheus");
		assert_eq!(explicit_aumid_from_info(&Full, Full.len() as u32 - 2), None);
		let mut Odd = info(0x5000, "x");
		Odd[4] = 1;
		assert_eq!(explicit_aumid_from_info(&Odd, Odd.len() as u32), None);
		let mut Empty = info(0x5000, "");
		Empty[4] = 0;
		assert_eq!(explicit_aumid_from_info(&Empty, Empty.len() as u32), None);

	}

	#[test]
	fn the_wps_window_joins_the_pin_that_launched_it() {

		use crate::dock::model::{IconSource, Launch, PinnedApp, pin_matches};
		let Launcher = r"C:\Program Files\Kingsoft\WPS Office\ksolaunch.exe";
		let Pin = PinnedApp {
			name: "WPS Office".into(),
			aumid: Some("kingsoft.office.kprometheus".into()),
			exe: Some(Launcher.to_lowercase()),
			launch: Launch::Exe { path: PathBuf::from(Launcher), args: String::new() },
			icon: IconSource::File(PathBuf::from(Launcher)),
		};
		let mut T = task(1, 12684, r"C:\Program Files\Kingsoft\WPS Office\12.1.0.29670\office6\wps.exe", None);
		let Buf = info(0x5000, "Kingsoft.Office.KPrometheus");
		T.app_id = explicit_aumid_from_info(&Buf, Buf.len() as u32);
		assert_eq!(T.group(), "kingsoft.office.kprometheus");
		assert!(pin_matches(&Pin, &T.group(), std::slice::from_ref(&T)));

	}

	#[test]
	fn the_real_process_of_a_plain_program_has_no_explicit_or_package_id() {

		assert_eq!(process_aumid(std::process::id()), None);
		assert_eq!(process_aumid(0), None);

	}
}

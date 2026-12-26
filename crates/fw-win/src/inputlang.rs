pub mod search;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Globalization::{GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SISO639LANGNAME2, LOCALE_SLOCALIZEDDISPLAYNAME};
use windows::Win32::UI::Input::Ime::ImmGetDefaultIMEWnd;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, PostMessageW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_INPUTLANGCHANGEREQUEST};

const IMC_GETOPENSTATUS: usize = 0x0005;

fn ime_family(Lang: u16) -> Option<u16> {

	let Primary = Lang & 0x03FF;
	matches!(Primary, 0x04 | 0x11 | 0x12).then_some(Primary)

}

pub fn is_ime_language(Layout: isize) -> bool {
	ime_family(lang_id(Layout)).is_some()
}

pub fn ime_symbol(Lang: u16, Open: bool, Conv: u32) -> &'static str {

	let Native = Open && Conv & 0x0001u32 != 0;
	let Full = Conv & 0x0008u32 != 0;
	match ime_family(Lang) {
		Some(0x11) => match (Open, Native, Conv & 0x0002u32 != 0, Full) {
			(false, ..) => "A",
			(true, true, true, true) => "カ",
			(true, true, true, false) => "ｶ",
			(true, true, false, _) => "あ",
			(true, false, _, true) => "Ａ",
			(true, false, _, false) => "A",
		},
		Some(0x12) => if Native { "가" } else { "A" },
		Some(_) => if Native { "中" } else { "英" },
		None => "",
	}

}

fn ime_ask(Focus: HWND, Request: usize, Value: isize) -> Option<usize> {
	unsafe {
		let Ime = ImmGetDefaultIMEWnd(Focus);
		if Ime.0.is_null() {
			return None;
		}
		let mut Out = 0usize;
		let IsOk = SendMessageTimeoutW(Ime, 0x0283u32, WPARAM(Request), LPARAM(Value), SMTO_ABORTIFHUNG | SMTO_BLOCK, 100u32, Some(&mut Out));
		(IsOk.0 != 0).then_some(Out)
	}
}

fn ime_of(Focus: isize, Layout: isize) -> (String, Option<ImeMode>) {

	let Lang = lang_id(Layout);
	let Some(Family) = ime_family(Lang) else { return (String::new(), None) };
	let Hwnd = HWND(Focus as *mut _);
	let Some(Open) = ime_ask(Hwnd, IMC_GETOPENSTATUS, 0) else { return (String::new(), None) };
	let Conv = ime_ask(Hwnd, 0x0001usize, 0).unwrap_or(0) as u32;
	(ime_symbol(Lang, Open != 0, Conv).to_string(), (Family == 0x11).then(|| ime_mode(Open != 0, Conv)))

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImeMode {
	Hiragana,
	FullKatakana,
	FullAlpha,
	HalfKatakana,
	HalfAlpha,
	Direct,
}

impl ImeMode {
	pub const ALL: [ImeMode; 6] = [ImeMode::Hiragana, ImeMode::FullKatakana, ImeMode::FullAlpha, ImeMode::HalfKatakana, ImeMode::HalfAlpha, ImeMode::Direct];

	fn bits(self) -> Option<u32> {
		match self {
			ImeMode::Hiragana => Some(0x0001u32 | 0x0008u32),
			ImeMode::FullKatakana => Some(0x0001u32 | 0x0002u32 | 0x0008u32),
			ImeMode::FullAlpha => Some(0x0008u32),
			ImeMode::HalfKatakana => Some(0x0001u32 | 0x0002u32),
			ImeMode::HalfAlpha => Some(0),
			ImeMode::Direct => None,
		}
	}
}

pub fn ime_mode(Open: bool, Conv: u32) -> ImeMode {

	if !Open {
		return ImeMode::Direct;
	}
	let Bits = Conv & (0x0001u32 | 0x0002u32 | 0x0008u32);
	ImeMode::ALL.into_iter().find(|M| M.bits() == Some(Bits)).unwrap_or(if Conv & 0x0001u32 != 0 { ImeMode::Hiragana } else { ImeMode::HalfAlpha })

}

pub fn with_mode(Conv: u32, Mode: ImeMode) -> Option<u32> {
	Mode.bits().map(|b| (Conv & !(0x0001u32 | 0x0002u32 | 0x0008u32)) | b)
}

pub fn japanese_ime_of_foreground() -> Option<(isize, ImeMode)> {

	let (Focus, Layout) = of_foreground()?;
	if ime_family(lang_id(Layout)) != Some(0x11) {
		return None;
	}
	let Hwnd = HWND(Focus as *mut _);
	let Open = ime_ask(Hwnd, IMC_GETOPENSTATUS, 0)?;
	let Conv = ime_ask(Hwnd, 0x0001usize, 0).unwrap_or(0) as u32;
	Some((Focus, ime_mode(Open != 0, Conv)))

}

pub fn set_ime_mode(Focus: isize, Mode: ImeMode) -> bool {

	let Hwnd = HWND(Focus as *mut _);
	let Conv = ime_ask(Hwnd, 0x0001usize, 0).unwrap_or(0) as u32;
	match with_mode(Conv, Mode) {
		None => ime_ask(Hwnd, 0x0006usize, 0).is_some(),
		Some(New) => ime_ask(Hwnd, 0x0006usize, 1).is_some() && ime_ask(Hwnd, 0x0002usize, New as isize).is_some(),
	}

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImeTool {
	pub name: String,
	pub clsid: String,
	pub profile: String,
	pub lang: u16,
	pub icon: Option<(std::path::PathBuf, i32)>,
	pub layout: isize,
}

pub fn methods_of(Layouts: &[isize], Tools: &[ImeTool], NameOf: impl Fn(isize) -> String) -> Vec<ImeTool> {

	let mut Out: Vec<ImeTool> = Vec::new();
	for &Layout in Layouts {
		let Lang = lang_id(Layout);
		let Its: Vec<&ImeTool> = if is_ime_language(Layout) { Tools.iter().filter(|T| T.lang == Lang).collect() } else { Vec::new() };
		if Its.is_empty() {
			Out.push(ImeTool { name: NameOf(Layout), clsid: String::new(), profile: String::new(), lang: Lang, icon: None, layout: Layout });
		} else if !Out.iter().any(|M| M.layout == 0 && M.lang == Lang) {
			Out.extend(Its.into_iter().cloned());
		}
	}
	Out

}

pub fn active_method(Methods: &[ImeTool], Layout: isize) -> Option<usize> {
	if is_ime_language(Layout) { active_tool(Methods) } else { Methods.iter().position(|M| M.layout == Layout) }
}

pub fn language_name(Lang: u16) -> String {

	let Prefix = format!("{Lang:04X}:");
	let Tag = windows_registry::CURRENT_USER.open(r"Control Panel\International\User Profile").ok().and_then(|P| {
		P.keys().ok()?.find(|T| P.open(T).ok().is_some_and(|K| K.values().into_iter().flatten().any(|(N, _)| N.to_uppercase().starts_with(&Prefix))))
	});
	let Tag = Tag.or_else(|| {
		let mut Name = [0u16; 85];
		let N = unsafe { LCIDToLocaleName(u32::from(Lang), Some(&mut Name), 0) };
		(N > 1).then(|| String::from_utf16_lossy(&Name[..N as usize - 1]))
	});
	let Shown = Tag.and_then(|T| {
		let T = crate::wide::wide(&T);
		let mut Out = [0u16; 128];
		let M = unsafe { GetLocaleInfoEx(windows::core::PCWSTR(T.as_ptr()), LOCALE_SLOCALIZEDDISPLAYNAME, Some(&mut Out)) };
		(M > 1).then(|| String::from_utf16_lossy(&Out[..M as usize - 1]))
	});
	Shown.unwrap_or_else(|| code(Lang as isize))

}

fn layout_klid(Layout: isize) -> Option<String> {

	let Hi = ((Layout as usize >> 16) & 0xFFFF) as u16;
	if Hi & 0xF000 == 0xF000 {
		let Base = windows_registry::LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts").ok()?;
		let Id = format!("{:04x}", Hi & 0x0FFF);
		Base.keys().ok()?.find(|K| Base.open(K).ok().and_then(|X| X.get_string("Layout Id").ok()).is_some_and(|V| V.eq_ignore_ascii_case(&Id)))
	} else {
		Some(format!("0000{Hi:04x}"))
	}

}

pub fn layout_name(Layout: isize) -> String {

	let Base = windows_registry::LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts").ok();
	let Key = layout_klid(Layout).and_then(|K| Base.as_ref()?.open(&K).ok());
	Key.as_ref()
		.and_then(|K| K.get_string("Layout Display Name").ok())
		.and_then(|R| indirect_string(&R))
		.or_else(|| Key.as_ref().and_then(|K| K.get_string("Layout Text").ok()))
		.filter(|N| !N.trim().is_empty())
		.unwrap_or_else(|| language_name(lang_id(Layout)))

}

pub fn ime_tools() -> Vec<ImeTool> {

	let Ok(Profiles) = windows_registry::CURRENT_USER.open(r"Control Panel\International\User Profile") else { return Vec::new() };
	let mut Found: Vec<(u32, u16, String, String)> = Vec::new();
	for Lang in Profiles.keys().into_iter().flatten() {
		let Ok(Key) = Profiles.open(&Lang) else { continue };
		for (Name, Value) in Key.values().into_iter().flatten() {
			if let Some((Lang, Clsid, Profile)) = parse_profile_entry(&Name)
				&& ime_family(Lang).is_some()
			{
				Found.push((u32::try_from(Value).unwrap_or(u32::MAX), Lang, Clsid, Profile));
			}
		}
	}
	Found.sort();
	let mut Tools: Vec<ImeTool> = Vec::new();
	for (_, Lang, Clsid, Profile) in Found {
		if Tools.iter().any(|T| T.clsid == Clsid && T.profile == Profile) {
			continue;
		}
		let At = format!(r"SOFTWARE\Microsoft\CTF\TIP\{Clsid}\LanguageProfile\0x{:08x}\{Profile}", Lang);
		let Key = windows_registry::LOCAL_MACHINE.open(&At).ok();
		let Shown = Key.as_ref().and_then(|K| K.get_string("Display Description").ok()).and_then(|R| indirect_string(&R));
		let Name = Shown.or_else(|| Key.as_ref().and_then(|K| K.get_string("Description").ok())).filter(|N| !N.trim().is_empty()).unwrap_or_else(|| Clsid.clone());
		let Icon = Key.as_ref().and_then(|K| K.get_string("IconFile").ok()).filter(|f| !f.trim().is_empty()).map(|f| {
			let Index = Key.as_ref().and_then(|K| K.get_u32("IconIndex").ok()).map_or(0, |I| I as i32);
			(std::path::PathBuf::from(crate::localized::expand_env(&f)), Index)
		});
		Tools.push(ImeTool { name: Name, clsid: Clsid, profile: Profile, lang: Lang, icon: Icon, layout: 0 });
	}
	Tools

}

pub fn parse_profile_entry(Entry: &str) -> Option<(u16, String, String)> {

	let (Lang, Ids) = Entry.split_once(':')?;
	let Lang = u16::from_str_radix(Lang, 16).ok()?;
	let (Clsid, Profile) = (Ids.get(0..38)?, Ids.get(38..)?);
	let IsId = |s: &str| s.len() == 38 && s.starts_with('{') && s.ends_with('}');
	(IsId(Clsid) && IsId(Profile)).then(|| (Lang, Clsid.to_string(), Profile.to_string()))

}

pub fn active_tool(Tools: &[ImeTool]) -> Option<usize> {

	if input_per_window() {
		return None;
	}
	let (Clsid, Profile) = session_profile()??;
	tool_of_profile(Tools, &Clsid, &Profile)

}

pub fn tool_of_profile(Tools: &[ImeTool], Clsid: &str, Profile: &str) -> Option<usize> {

	let Bare = |s: &str| s.trim_start_matches('{').trim_end_matches('}').to_ascii_uppercase();
	Tools.iter().position(|T| Bare(&T.clsid) == Bare(Clsid) && Bare(&T.profile) == Bare(Profile))

}

fn input_per_window() -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{SPI_GETTHREADLOCALINPUTSETTINGS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
	let mut On = windows::core::BOOL(0);
	unsafe { SystemParametersInfoW(SPI_GETTHREADLOCALINPUTSETTINGS, 0, Some(&mut On as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok() && On.as_bool()

}

pub fn session_profile() -> Option<Option<(String, String)>> {

	use std::sync::{Mutex, OnceLock};
	static NOW: Mutex<Option<Option<(String, String)>>> = Mutex::new(None);
	static STARTED: OnceLock<()> = OnceLock::new();
	STARTED.get_or_init(|| {
		let _ = std::thread::Builder::new().name("ime-session".into()).spawn(|| {
			if let Err(E) = watch_session_profile(|Now| *NOW.lock().unwrap_or_else(|P| P.into_inner()) = Some(Now)) {
				log::info!("inputlang: the session's IME cannot be read ({E}); the dock shows a keyboard for it");
			}
		});
	});
	NOW.lock().unwrap_or_else(|P| P.into_inner()).clone()

}

fn watch_session_profile(Tell: impl Fn(Option<(String, String)>)) -> windows::core::Result<()> {

	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
	use windows::Win32::UI::TextServices::{CLSID_TF_InputProcessorProfiles, CLSID_TF_ThreadMgr, GUID_TFCAT_TIP_KEYBOARD, ITfInputProcessorProfileMgr, ITfThreadMgrEx, TF_INPUTPROCESSORPROFILE, TF_PROFILETYPE_INPUTPROCESSOR, TF_TMAE_NOACTIVATETIP};
	use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage};
	unsafe {
		CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
		let Threads: ITfThreadMgrEx = CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)?;
		let mut Client = 0u32;
		Threads.ActivateEx(&mut Client, TF_TMAE_NOACTIVATETIP)?;
		let Profiles: ITfInputProcessorProfileMgr = CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)?;
		loop {
			let mut Msg = MSG::default();
			while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
				let _ = TranslateMessage(&Msg);
				DispatchMessageW(&Msg);
			}
			let mut P = TF_INPUTPROCESSORPROFILE::default();
			if Profiles.GetActiveProfile(&GUID_TFCAT_TIP_KEYBOARD, &mut P).is_ok() {
				Tell((P.dwProfileType == TF_PROFILETYPE_INPUTPROCESSOR).then(|| (format!("{{{:?}}}", P.clsid), format!("{{{:?}}}", P.guidProfile))));
			}
			std::thread::sleep(std::time::Duration::from_millis(250));
		}
	}

}

pub fn ime_tools_cached() -> Vec<ImeTool> {

	use std::sync::Mutex;
	use std::time::{Duration, Instant};
	static CACHE: Mutex<Option<(Instant, Vec<ImeTool>)>> = Mutex::new(None);
	let mut C = CACHE.lock().unwrap_or_else(|P| P.into_inner());
	if let Some((At, Tools)) = C.as_ref()
		&& At.elapsed() < Duration::from_secs(10)
	{
		return Tools.clone();
	}
	let Tools = ime_tools();
	*C = Some((Instant::now(), Tools.clone()));
	Tools

}

pub const SETTINGS_ARG: &str = "--ime-settings";

pub fn settings_args(Tool: &ImeTool) -> Vec<String> {
	vec![SETTINGS_ARG.to_string(), Tool.clsid.clone(), format!("{:04x}", Tool.lang), Tool.profile.clone()]
}

pub fn settings_helper_main(Args: &[String]) -> i32 {

	let [ClsidS, Lang, ProfileS] = Args else { return 2 };
	let (Some(Clsid), Ok(Lang), Some(Profile)) = (parse_guid(ClsidS), u16::from_str_radix(Lang, 16), parse_guid(ProfileS)) else { return 2 };
	let Err(E) = show_ime_settings(&Clsid, Lang, &Profile) else {
		wait_for_own_windows();
		return 0;
	};
	log::warn!("ime settings: the IME did not show its settings ({E}); opening Windows' language page");
	let _ = crate::shell::open(std::path::Path::new("ms-settings:regionlanguage"));
	1

}

fn parse_guid(s: &str) -> Option<windows::core::GUID> {
	windows::core::GUID::try_from(s.trim_start_matches('{').trim_end_matches('}')).ok()
}

fn show_ime_settings(Clsid: &windows::core::GUID, Lang: u16, Profile: &windows::core::GUID) -> windows::core::Result<()> {

	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
	use windows::Win32::UI::TextServices::ITfFnConfigure;
	unsafe {
		let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
		let Configure: ITfFnConfigure = CoCreateInstance(Clsid, None, CLSCTX_INPROC_SERVER)?;
		Configure.Show(HWND::default(), Lang, Profile)
	}

}

pub fn activate_tool(Tool: &ImeTool) -> bool {

	let Posted = if Tool.layout != 0
		&& let Some((Hwnd, _)) = of_foreground()
	{
		unsafe { PostMessageW(Some(HWND(Hwnd as *mut _)), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(Tool.layout)) }.is_ok()
	} else {
		false
	};
	let Ids = if Tool.layout != 0 { Some((windows::core::GUID::zeroed(), windows::core::GUID::zeroed())) } else { parse_guid(&Tool.clsid).zip(parse_guid(&Tool.profile)) };
	let (Some((Clsid, Profile)), Lang, Layout) = (Ids, Tool.lang, Tool.layout) else { return Posted };
	let Run = move || -> windows::core::Result<()> {
		use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
		use windows::Win32::UI::TextServices::{CLSID_TF_InputProcessorProfiles, ITfInputProcessorProfileMgr, TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE, TF_IPPMF_FORSESSION, TF_PROFILETYPE_INPUTPROCESSOR, TF_PROFILETYPE_KEYBOARDLAYOUT};
		let Kind = if Layout != 0 { TF_PROFILETYPE_KEYBOARDLAYOUT } else { TF_PROFILETYPE_INPUTPROCESSOR };
		unsafe {
			let Started = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
			let Done = CoCreateInstance::<_, ITfInputProcessorProfileMgr>(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)
				.and_then(|Mgr| Mgr.ActivateProfile(Kind, Lang, &Clsid, &Profile, HKL(Layout as *mut _), TF_IPPMF_FORSESSION | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE));
			if Started {
				CoUninitialize();
			}
			Done
		}
	};
	match std::thread::spawn(Run).join() {
		Ok(Ok(())) => true,
		Ok(Err(E)) => {
			if !Posted {
				log::info!("inputlang: {} was not made the IME in use: {E}", Tool.name);
			}
			Posted
		}
		Err(_) => Posted,
	}

}

fn wait_for_own_windows() {

	use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, EnumWindows, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, TranslateMessage};
	use windows::core::BOOL;
	unsafe extern "system" fn ours(Hwnd: HWND, Found: LPARAM) -> BOOL {

		let mut Pid = 0u32;
		unsafe { GetWindowThreadProcessId(Hwnd, Some(&mut Pid)) };
		if Pid == std::process::id() && unsafe { IsWindowVisible(Hwnd) }.as_bool() {
			unsafe { *(Found.0 as *mut bool) = true };
			return BOOL(0);
		}
		BOOL(1)

	}
	let Began = std::time::Instant::now();
	loop {
		unsafe {
			let mut Msg = MSG::default();
			while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
				let _ = TranslateMessage(&Msg);
				DispatchMessageW(&Msg);
			}
		}
		let mut Found = false;
		unsafe {
			let _ = EnumWindows(Some(ours), LPARAM(&mut Found as *mut bool as isize));
		}
		if !Found && Began.elapsed() > std::time::Duration::from_secs(2) {
			return;
		}
		std::thread::sleep(std::time::Duration::from_millis(50));
	}

}

fn indirect_string(Reference: &str) -> Option<String> {

	use windows::Win32::UI::Shell::SHLoadIndirectString;
	if !Reference.starts_with('@') {
		return Some(Reference.to_string()).filter(|s| !s.trim().is_empty());
	}
	let From = crate::wide::wide(Reference);
	let mut Buf = [0u16; 260];
	unsafe { SHLoadIndirectString(windows::core::PCWSTR(From.as_ptr()), &mut Buf, None).ok()? };
	Some(crate::wide::from_wide(&Buf)).filter(|s| !s.trim().is_empty())

}

pub fn toggled(Lang: u16, Open: bool, Conv: u32) -> (bool, u32) {
	match ime_family(Lang) {
		Some(0x11) | None => (!Open, Conv),
		Some(_) if !Open => (true, Conv | 0x0001u32),
		Some(_) => (true, Conv ^ 0x0001u32),
	}
}

pub fn toggle_foreground_ime() -> bool {

	let Some((Focus, Layout)) = of_foreground() else { return false };
	let Lang = lang_id(Layout);
	if ime_family(Lang).is_none() {
		return false;
	}
	let Hwnd = HWND(Focus as *mut _);
	let Some(Open) = ime_ask(Hwnd, IMC_GETOPENSTATUS, 0) else { return false };
	let Conv = ime_ask(Hwnd, 0x0001usize, 0).unwrap_or(0) as u32;
	let (OpenAfter, ConvAfter) = toggled(Lang, Open != 0, Conv);
	let Opened = OpenAfter == (Open != 0) || ime_ask(Hwnd, 0x0006usize, isize::from(OpenAfter)).is_some();
	Opened && (ConvAfter == Conv || ime_ask(Hwnd, 0x0002usize, ConvAfter as isize).is_some())

}

pub fn lang_id(Layout: isize) -> u16 {
	(Layout as usize & 0xFFFF) as u16
}

fn parse_keyboard_entry(Entry: &str) -> Option<(u16, String)> {

	let (Lang, Klid) = Entry.split_once(':')?;
	let Lang = u16::from_str_radix(Lang, 16).ok()?;
	(Klid.len() == 8 && Klid.bytes().all(|b| b.is_ascii_hexdigit())).then(|| (Lang, Klid.to_ascii_lowercase()))

}

fn installed_profile_entries() -> (Vec<(u16, String)>, Vec<u16>) {

	let Ok(Profiles) = windows_registry::CURRENT_USER.open(r"Control Panel\International\User Profile") else {
		return (Vec::new(), Vec::new());
	};
	let mut Klids = Vec::new();
	let mut ImeLangs = Vec::new();
	for Lang in Profiles.keys().into_iter().flatten() {
		let Ok(Key) = Profiles.open(&Lang) else { continue };
		for (Name, _) in Key.values().into_iter().flatten() {
			if let Some(Pair) = parse_keyboard_entry(&Name) {
				Klids.push(Pair);
			} else if let Some((L, _, _)) = parse_profile_entry(&Name)
				&& !ImeLangs.contains(&L)
			{
				ImeLangs.push(L);
			}
		}
	}
	(Klids, ImeLangs)

}

fn filter_installed_layouts(List: Vec<isize>, InstalledKlids: &[(u16, String)], ImeLangs: &[u16], KlidOf: impl Fn(isize) -> Option<String>) -> Vec<isize> {

	if InstalledKlids.is_empty() && ImeLangs.is_empty() {
		return List;
	}
	List.into_iter()
		.filter(|&Layout| {
			let Lang = lang_id(Layout);
			(is_ime_language(Layout) && ImeLangs.contains(&Lang))
				|| KlidOf(Layout).is_some_and(|Klid| InstalledKlids.iter().any(|(L, K)| *L == Lang && K.eq_ignore_ascii_case(&Klid)))
		})
		.collect()

}

pub fn layouts() -> Vec<isize> {

	let Raw = unsafe {
		let N = GetKeyboardLayoutList(None);
		if N <= 0 {
			return Vec::new();
		}
		let mut List = vec![HKL::default(); N as usize];
		let Got = GetKeyboardLayoutList(Some(&mut List));
		List.truncate(Got.max(0) as usize);
		List.into_iter().map(|H| H.0 as isize).collect()
	};
	let (Klids, ImeLangs) = installed_profile_entries();
	filter_installed_layouts(Raw, &Klids, &ImeLangs, layout_klid)

}

pub fn of_foreground() -> Option<(isize, isize)> {

	use windows::Win32::UI::WindowsAndMessaging::{GUITHREADINFO, GetGUIThreadInfo};
	unsafe {
		let Fg = GetForegroundWindow();
		if Fg.0.is_null() {
			return None;
		}
		let FgTid = GetWindowThreadProcessId(Fg, None);
		if FgTid == 0 {
			return None;
		}
		let mut Info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
		let Focus = if GetGUIThreadInfo(FgTid, &mut Info).is_ok() && !Info.hwndFocus.0.is_null() { Info.hwndFocus } else { Fg };
		let Tid = match GetWindowThreadProcessId(Focus, None) {
			0 => FgTid,
			T => T,
		};
		let Hkl = GetKeyboardLayout(Tid);
		(!Hkl.0.is_null()).then_some((Focus.0 as isize, Hkl.0 as isize))
	}

}

pub fn code(Layout: isize) -> String {

	let Lang = lang_id(Layout);
	if Lang == 0 {
		return String::new();
	}
	let mut Name = [0u16; 85];
	let N = unsafe { LCIDToLocaleName(u32::from(Lang), Some(&mut Name), 0) };
	if N <= 1 {
		return String::new();
	}
	let mut Out = [0u16; 16];
	let M = unsafe { GetLocaleInfoEx(windows::core::PCWSTR(Name.as_ptr()), LOCALE_SISO639LANGNAME2, Some(&mut Out)) };
	let Three = if M > 1 { String::from_utf16_lossy(&Out[..M as usize - 1]) } else { String::new() };
	short_code(&Three, &String::from_utf16_lossy(&Name[..N as usize - 1]))

}

pub fn short_code(Iso3: &str, LocaleName: &str) -> String {

	let Iso = Iso3.trim();
	let Text = if Iso.is_empty() { LocaleName.split(['-', '_']).next().unwrap_or("").trim() } else { Iso };
	Text.chars().take(3).collect::<String>().to_uppercase()

}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Current {
	pub layouts: usize,
	pub methods: usize,
	pub ime_layout: bool,
	pub no_window: bool,
	pub code: String,
	pub has_ime: bool,
	pub ime: String,
	pub mode: Option<ImeMode>,
	pub tool: Option<ImeTool>,
}

impl Current {
	pub fn shown(&self) -> bool {
		self.languages() || self.has_ime
	}

	pub fn languages(&self) -> bool {
		self.methods >= 2
	}
}

pub fn current() -> Current {

	let List = layouts();
	let HasIme = List.iter().any(|L| is_ime_language(*L));
	let Methods = if HasIme { methods_of(&List, &ime_tools_cached(), |_| String::new()).len() } else { List.len() };
	let mut Now = Current { layouts: List.len(), methods: Methods, has_ime: HasIme, ..Default::default() };
	let Front = if Now.shown() { of_foreground() } else { None };
	Now.no_window = Now.shown() && Front.is_none();
	if let Some((Focus, Layout)) = Front {
		Now.code = code(Layout);
		(Now.ime, Now.mode) = ime_of(Focus, Layout);
		Now.ime_layout = is_ime_language(Layout);
		if Now.ime_layout {
			let Tools = ime_tools_cached();
			Now.tool = active_tool(&Tools).and_then(|I| Tools.into_iter().nth(I));
		}
	}
	Now

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_language_is_the_low_word_of_the_layout() {

		assert_eq!(lang_id(0x041F_041F), 0x041F);
		assert_eq!(lang_id(0xFFFF_FFFF_F014_0409_u64 as isize), 0x0409);
		assert_eq!(lang_id(0), 0);

	}

	#[test]
	fn the_short_name_is_three_capitals_and_falls_back_to_the_locale() {

		assert_eq!(short_code("eng", "en-US"), "ENG");
		assert_eq!(short_code("tur", "tr-TR"), "TUR");
		assert_eq!(short_code("", "tr-TR"), "TR");
		assert_eq!(short_code("  ", "sr-Cyrl-RS"), "SR");
		assert_eq!(short_code("", ""), "");
		assert_eq!(short_code("longer", "x"), "LON", "never wider than the button");

	}

	#[test]
	fn the_input_methods_are_the_layouts_with_each_ime_in_its_languages_place() {

		let (Ja, En, Tr) = (0x0411_0411, 0x0409_0409, 0x041F_041F);
		let Ime = |Name: &str, Lang: u16| ImeTool { name: Name.into(), clsid: format!("{{{Name}}}"), profile: String::new(), lang: Lang, icon: None, layout: 0 };
		let Tools = [Ime("Mozkey", 0x0411), Ime("Google", 0x0411), Ime("Korean", 0x0412)];
		let Names = |L: &[ImeTool]| L.iter().map(|M| M.name.clone()).collect::<Vec<_>>();
		let Named = |L: isize| format!("{L:x}");
		assert_eq!(Names(&methods_of(&[Ja, En], &Tools, Named)), ["Mozkey", "Google", "4090409"]);
		assert_eq!(Names(&methods_of(&[Tr, Ja], &Tools, Named)), ["41f041f", "Mozkey", "Google"]);
		assert_eq!(Names(&methods_of(&[Tr, En], &[], Named)), ["41f041f", "4090409"]);
		assert_eq!(methods_of(&[Tr, En], &Tools, Named).len(), 2, "IMEs of languages the user has no layout of are not counted");
		assert_eq!(methods_of(&[Tr], &Tools, Named).len(), 1, "one layout: nothing to switch to");
		assert_eq!(methods_of(&[Ja], &Tools, Named).len(), 2, "two IMEs of one language: something to switch to");
		assert_eq!(Names(&methods_of(&[Ja], &[], Named)), ["4110411"], "no IME read: the layout stands for its language");
		assert_eq!(Names(&methods_of(&[Ja, 0xE001_0411_u32 as isize], &Tools, Named)), ["Mozkey", "Google"], "a language's IMEs once");
		let List = methods_of(&[Ja, En], &Tools, Named);
		assert_eq!((List[2].layout, List[0].layout), (En, 0));
		assert_eq!(active_method(&List, En), Some(2), "a keyboard in front: its own row");
		assert_eq!(active_method(&List, Tr), None);

	}

	#[test]
	fn the_real_layouts_have_names() {

		let List = layouts();
		assert!(!List.is_empty(), "a Windows session has at least one layout");
		for L in &List {
			let C = code(*L);
			assert!((2..=3).contains(&C.chars().count()) && C == C.to_uppercase(), "{L:#x}: {C:?}");
		}
		let Now = current();
		assert_eq!(Now.layouts, List.len());
		assert!(Now.code.chars().count() <= 3);
		assert!(Now.shown() || Now.code.is_empty(), "with one layout without an IME there is nothing to show");
		assert!(Now.ime.is_empty() || Now.has_ime);

	}

	#[test]
	fn the_ime_symbol_is_the_one_windows_shows() {

		let (Ja, Ko, ZhCn, ZhTw, En) = (0x0411, 0x0412, 0x0804, 0x0404, 0x0409);
		assert_eq!(ime_symbol(Ja, false, 0x09), "A", "IME off");
		assert_eq!(ime_symbol(Ja, true, 0x09), "あ");
		assert_eq!(ime_symbol(Ja, true, 0x0B), "カ");
		assert_eq!(ime_symbol(Ja, true, 0x03), "ｶ");
		assert_eq!(ime_symbol(Ja, true, 0x08), "Ａ");
		assert_eq!(ime_symbol(Ja, true, 0x00), "A");
		assert_eq!(ime_symbol(Ko, true, 0x01), "가");
		assert_eq!(ime_symbol(Ko, false, 0x01), "A");
		assert_eq!(ime_symbol(ZhCn, true, 0x01), "中");
		assert_eq!(ime_symbol(ZhTw, true, 0x00), "英");
		assert_eq!(ime_symbol(En, true, 0x01), "", "no IME for English");
		assert!(is_ime_language(0xE001_0411_u32 as isize) && !is_ime_language(0x0409_0409));

	}

	#[test]
	fn the_japanese_modes_read_and_set_keep_the_other_bits() {

		assert_eq!(ime_mode(false, 0x19), ImeMode::Direct);
		assert_eq!(ime_mode(true, 0x19), ImeMode::Hiragana, "romaji (0x10) is not a mode of its own");
		assert_eq!(ime_mode(true, 0x0B), ImeMode::FullKatakana);
		assert_eq!(ime_mode(true, 0x08), ImeMode::FullAlpha);
		assert_eq!(ime_mode(true, 0x03), ImeMode::HalfKatakana);
		assert_eq!(ime_mode(true, 0x00), ImeMode::HalfAlpha);
		for M in ImeMode::ALL {
			match with_mode(0x19, M) {
				Some(C) => {
					assert_eq!(ime_mode(true, C), M, "{M:?} round trip");
					assert_eq!(C & 0x10, 0x10, "{M:?} keeps romaji input");
				}
				None => assert_eq!(M, ImeMode::Direct),
			}
		}

	}

	#[test]
	fn a_click_turns_a_japanese_ime_off_and_switches_chinese_and_korean_inside() {

		let (Ja, Ko, Zh) = (0x0411, 0x0412, 0x0804);
		assert_eq!(toggled(Ja, true, 0x19), (false, 0x19), "あ → A: the IME off");
		assert_eq!(toggled(Ja, false, 0x19), (true, 0x19));
		assert_eq!(toggled(Ko, true, 0x01), (true, 0x00), "가 → A: still on");
		assert_eq!(toggled(Ko, true, 0x00), (true, 0x01));
		assert_eq!(toggled(Zh, true, 0x09), (true, 0x08), "中 → 英, keeping full shape");
		assert_eq!(toggled(Zh, false, 0x00), (true, 0x01), "an IME that was off: on, in its own letters");
		for (L, O, C) in [(Ko, true, 0x01), (Zh, true, 0x00), (Zh, false, 0x08)] {
			let (O2, C2) = toggled(L, O, C);
			assert_ne!(ime_symbol(L, O, C), ime_symbol(L, O2, C2), "{L:#x}: the symbol changes");
		}

	}

	#[test]
	fn the_sessions_ime_is_found_by_its_text_service_and_profile() {

		let Tool = |C: &str, P: &str| ImeTool { name: String::new(), clsid: C.into(), profile: P.into(), lang: 0x0411, icon: None, layout: 0 };
		let Tools = [Tool("{10A67BC8-22FA-4A59-90DC-2546652C56BF}", "{186F700C-71CF-43FE-A00E-AACB1D9E6D3D}"), Tool("{03B5835F-F03C-411B-9CE2-AA23E1171E36}", "{A76C93D9-5523-4E90-AAFA-4DB112F9AC76}")];
		assert_eq!(tool_of_profile(&Tools, "{03b5835f-f03c-411b-9ce2-aa23e1171e36}", "{A76C93D9-5523-4E90-AAFA-4DB112F9AC76}"), Some(1), "any case");
		assert_eq!(tool_of_profile(&Tools, "10A67BC8-22FA-4A59-90DC-2546652C56BF", "186F700C-71CF-43FE-A00E-AACB1D9E6D3D"), Some(0), "without braces");
		assert_eq!(tool_of_profile(&Tools, "{10A67BC8-22FA-4A59-90DC-2546652C56BF}", "{A76C93D9-5523-4E90-AAFA-4DB112F9AC76}"), None, "another profile of the same IME");

	}

	#[test]
	fn the_ime_entries_of_the_users_language_list() {

		assert_eq!(
			parse_profile_entry("0411:{10A67BC8-22FA-4A59-90DC-2546652C56BF}{186F700C-71CF-43FE-A00E-AACB1D9E6D3D}"),
			Some((0x0411, "{10A67BC8-22FA-4A59-90DC-2546652C56BF}".to_string(), "{186F700C-71CF-43FE-A00E-AACB1D9E6D3D}".to_string()))
		);
		assert_eq!(parse_profile_entry("0411:00000411"), None, "a keyboard layout, not an IME");
		assert_eq!(parse_profile_entry("CachedLanguageName"), None);
		assert_eq!(parse_profile_entry("0411:{10A67BC8-22FA-4A59-90DC-2546652C56BF}"), None, "no profile");
		let T = ImeTool { name: "Mozkey".into(), clsid: "{A}".into(), profile: "{B}".into(), lang: 0x0411, icon: None, layout: 0 };
		assert_eq!(settings_args(&T), ["--ime-settings", "{A}", "0411", "{B}"]);
		assert_eq!(parse_guid("{10A67BC8-22FA-4A59-90DC-2546652C56BF}"), Some(windows::core::GUID::from_u128(0x10a67bc8_22fa_4a59_90dc_2546652c56bf)));

	}

	#[test]
	fn one_input_method_with_an_ime_is_read_but_has_nothing_to_switch_to() {

		let Ja = Current { layouts: 1, methods: 1, code: "JPN".into(), has_ime: true, ime: "あ".into(), mode: Some(ImeMode::Hiragana), ime_layout: true, no_window: false, tool: None };
		assert!(Ja.shown() && !Ja.languages());
		assert!(Current { methods: 2, ..Ja.clone() }.languages(), "two IMEs of one layout: something to switch to");
		assert!(!Current { layouts: 1, methods: 1, ..Default::default() }.shown());

	}

	#[test]
	fn transient_mixed_layouts_not_in_user_profile_are_filtered() {

		assert_eq!(parse_keyboard_entry("0409:00000409"), Some((0x0409, "00000409".into())));
		assert_eq!(parse_keyboard_entry("0411:{10A67BC8-22FA-4A59-90DC-2546652C56BF}{186F700C-71CF-43FE-A00E-AACB1D9E6D3D}"), None);
		let Raw = vec![0x0409_0409, 0x0816_0816, 0x0816_0409];
		let Installed = vec![(0x0409, "00000409".into()), (0x0816, "00000816".into())];
		let KlidOf = |L: isize| Some(format!("0000{:04x}", ((L as usize >> 16) & 0xFFFF) as u16));
		assert_eq!(filter_installed_layouts(Raw, &Installed, &[], KlidOf), vec![0x0409_0409, 0x0816_0816]);

	}
}

#[cfg(test)]
mod manual {
	#[test]
	#[ignore]
	fn manual_read_the_language_of_the_window_in_front() {

		let Fg = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() }.0 as isize;
		let Got = super::of_foreground();
		println!("front {Fg:#x}, keyboard's window and layout {Got:x?}, code {:?}, layouts {}", Got.map(|(_, l)| super::code(l)), super::layouts().len());
		assert!(Got.is_some_and(|(_, l)| !super::code(l).is_empty()));

	}

	#[test]
	#[ignore]
	fn manual_list_the_ime_tools() {
		for T in super::ime_tools() {
			println!("{:<28} {:?} icon {:?}", T.name, super::settings_args(&T), T.icon);
		}
	}
}

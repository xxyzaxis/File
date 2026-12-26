use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance, STGM_READ, STGM_SHARE_DENY_NONE};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithFile, IInitializeWithStream};
use windows::Win32::UI::Shell::{
	ASSOCF_INIT_DEFAULTTOSTAR, ASSOCSTR_SHELLEXTENSION, AssocQueryStringW, IInitializeWithItem, IPreviewHandler,
	IPreviewHandlerVisuals, IShellItem, SHCreateItemFromParsingName, SHCreateStreamOnFileEx,
};
use windows::Win32::UI::WindowsAndMessaging::{
	CreateWindowExW, DefWindowProcW, RegisterClassW, SW_HIDE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
	SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowPos, ShowWindowAsync, WINDOW_EX_STYLE, WNDCLASSW, WS_CLIPCHILDREN,
	WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{GUID, Interface, PCWSTR, w};

use crate::wide::wide;

const PREVIEW_HANDLER_IID: &str = "{8895b1c6-b41f-4c1c-a562-0d564250836f}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandlerLookup {
	Found(GUID),
	None,
	EmptyKey { ext: String },
	Unregistered { ext: String, clsid: String },
}

trait HandlerReg {
	fn hkcr_exists(&self, Subkey: &str) -> bool;
	fn hkcr_default(&self, Subkey: &str) -> Option<String>;
	fn hkcr_value(&self, Subkey: &str, Name: &str) -> Option<String>;
	fn user_progid(&self, _dotted_ext: &str) -> Option<String> {
		None
	}
	fn assoc_handler(&self, _dotted_ext: &str) -> Option<String> {
		None
	}
}

struct WinReg;

impl HandlerReg for WinReg {
	fn hkcr_exists(&self, Subkey: &str) -> bool {

		use windows::Win32::System::Registry::{HKEY, HKEY_CLASSES_ROOT, KEY_READ, RegCloseKey, RegOpenKeyExW};
		let W = wide(Subkey);
		let mut h = HKEY::default();
		let IsOk = unsafe { RegOpenKeyExW(HKEY_CLASSES_ROOT, PCWSTR(W.as_ptr()), None, KEY_READ, &mut h) }.is_ok();
		if IsOk {
			unsafe {
				let _ = RegCloseKey(h);
			}
		}
		IsOk

	}

	fn hkcr_default(&self, Subkey: &str) -> Option<String> {
		hkcr_reg_string(Subkey, None)
	}

	fn hkcr_value(&self, Subkey: &str, Name: &str) -> Option<String> {
		hkcr_reg_string(Subkey, Some(Name))
	}

	fn user_progid(&self, DottedExt: &str) -> Option<String> {

		use windows::Win32::UI::Shell::{ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_PROGID};
		let Ext = wide(DottedExt);
		let mut Buf = [0u16; 260];
		let mut Len = Buf.len() as u32;
		unsafe {
			AssocQueryStringW(
				ASSOCF_INIT_IGNOREUNKNOWN,
				ASSOCSTR_PROGID,
				PCWSTR(Ext.as_ptr()),
				PCWSTR::null(),
				Some(windows::core::PWSTR(Buf.as_mut_ptr())),
				&mut Len,
			)
			.ok()
			.ok()?;
		}
		let S = crate::wide::from_wide(&Buf);
		(!S.is_empty()).then_some(S)

	}

	fn assoc_handler(&self, DottedExt: &str) -> Option<String> {

		let Ext = wide(DottedExt);
		let Iid = wide(PREVIEW_HANDLER_IID);
		let mut Buf = [0u16; 260];
		let mut Len = Buf.len() as u32;
		unsafe {
			AssocQueryStringW(
				ASSOCF_INIT_DEFAULTTOSTAR,
				ASSOCSTR_SHELLEXTENSION,
				PCWSTR(Ext.as_ptr()),
				PCWSTR(Iid.as_ptr()),
				Some(windows::core::PWSTR(Buf.as_mut_ptr())),
				&mut Len,
			)
			.ok()
			.ok()?;
		}
		Some(crate::wide::from_wide(&Buf))

	}
}

fn hkcr_reg_string(Subkey: &str, Name: Option<&str>) -> Option<String> {

	use windows::Win32::System::Registry::{HKEY_CLASSES_ROOT, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW};
	let K = wide(Subkey);
	let V = Name.map(wide);
	let ValPtr = V.as_ref().map_or(PCWSTR::null(), |W| PCWSTR(W.as_ptr()));
	let mut Buf = [0u16; 260];
	let mut Len = (Buf.len() * 2) as u32;
	unsafe {
		RegGetValueW(
			HKEY_CLASSES_ROOT,
			PCWSTR(K.as_ptr()),
			ValPtr,
			RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
			None,
			Some(Buf.as_mut_ptr() as *mut _),
			Some(&mut Len),
		)
	}
	.ok()
	.ok()?;
	let N = (Len as usize / 2).min(Buf.len());
	let S = String::from_utf16_lossy(&Buf[..N]);
	Some(S.trim_end_matches('\0').to_string())

}

fn parse_clsid(Raw: &str) -> Option<GUID> {

	let S = Raw.trim();
	let Inner = match (S.strip_prefix('{'), S.ends_with('}')) {
		(Some(Rest), true) => Rest.strip_suffix('}')?,
		(None, false) => S,
		_ => return None,
	};
	GUID::try_from(Inner).ok()

}

fn format_clsid(G: &GUID) -> String {
	format!(
		"{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
		G.data1,
		G.data2,
		G.data3,
		G.data4[0],
		G.data4[1],
		G.data4[2],
		G.data4[3],
		G.data4[4],
		G.data4[5],
		G.data4[6],
		G.data4[7],
	)
}

fn is_clsid_registered(BracedClsid: &str, Reg: &impl HandlerReg) -> bool {

	for Base in ["CLSID", "WOW6432Node\\CLSID"] {
		if Reg.hkcr_exists(&format!("{Base}\\{BracedClsid}\\InprocServer32"))
			|| Reg.hkcr_exists(&format!("{Base}\\{BracedClsid}\\LocalServer32"))
		{
			return true;
		}
	}
	["CLSID", "WOW6432Node\\CLSID", "PackagedCom\\ClassIndex"].iter().any(|Base| Reg.hkcr_exists(&format!("{Base}\\{BracedClsid}")))

}

fn validate_clsid(Ext: String, Raw: &str, Reg: &impl HandlerReg) -> HandlerLookup {

	let Trimmed = Raw.trim();
	if Trimmed.is_empty() {
		return HandlerLookup::EmptyKey { ext: Ext };
	}
	let Some(Guid) = parse_clsid(Trimmed) else {
		return HandlerLookup::Unregistered { ext: Ext, clsid: Trimmed.to_string() };
	};
	let Braced = format_clsid(&Guid);
	if is_clsid_registered(&Braced, Reg) {
		HandlerLookup::Found(Guid)
	} else {
		HandlerLookup::Unregistered { ext: Ext, clsid: Braced }
	}

}

fn lookup_handler_with(Ext: &str, Reg: &impl HandlerReg) -> HandlerLookup {

	let Ext = Ext.trim_start_matches('.').to_ascii_lowercase();
	if Ext.is_empty() {
		return HandlerLookup::None;
	}
	let Dotted = format!(".{Ext}");
	if let Some(Raw) = Reg.assoc_handler(&Dotted) {
		return validate_clsid(Ext, &Raw, Reg);
	}
	let mut Roots: Vec<String> = Vec::with_capacity(4);
	let mut PushRoot = |R: String| {
		let R = R.trim().to_string();
		if !R.is_empty() && !Roots.iter().any(|X| X.eq_ignore_ascii_case(&R)) {
			Roots.push(R);
		}
	};
	PushRoot(Dotted.clone());
	if let Some(Progid) = Reg.user_progid(&Dotted).or_else(|| Reg.hkcr_default(&Dotted)) {
		PushRoot(Progid);
	}
	PushRoot(format!("SystemFileAssociations\\{Dotted}"));
	if let Some(Perceived) = Reg.hkcr_value(&Dotted, "PerceivedType") {
		let Perceived = Perceived.trim();
		if !Perceived.is_empty() {
			PushRoot(format!("SystemFileAssociations\\{Perceived}"));
		}
	}
	for Root in Roots {
		let Shellex = format!("{Root}\\shellex\\{PREVIEW_HANDLER_IID}");
		if Reg.hkcr_exists(&Shellex) {
			return match Reg.hkcr_default(&Shellex) {
				Some(Raw) => match validate_clsid(Ext, &Raw, Reg) {
					HandlerLookup::Found(_) => HandlerLookup::None,
					Broken => Broken,
				},
				None => HandlerLookup::EmptyKey { ext: Ext },
			};
		}
	}
	HandlerLookup::None

}

pub fn lookup_handler(path: &Path) -> HandlerLookup {

	if stopped_answering(path) {
		return HandlerLookup::None;
	}
	let Some(Ext) = path.extension().map(|E| E.to_string_lossy().to_ascii_lowercase()).filter(|E| !E.is_empty()) else {
		return HandlerLookup::None;
	};
	lookup_handler_with(&Ext, &WinReg)

}

pub fn handler_for(path: &Path) -> Option<GUID> {
	match lookup_handler(path) {
		HandlerLookup::Found(Clsid) => Some(Clsid),
		_ => None,
	}
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HostKind {
	Media,
	Handler,
}

struct Host {
	hwnd: HWND,
	kind: HostKind,
	owner: isize,
	path: Option<PathBuf>,
	handler: Option<IPreviewHandler>,
	player: Option<Player>,
}

struct Player {
	path: PathBuf,
	mp: windows::Win32::Media::MediaFoundation::IMFPMediaPlayer,
	pending_play: u32,
	asked: Option<(bool, std::time::Instant)>,
	start_at: Option<f64>,
}

const ASKED_HOLDS: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaEvent {
	Playing(bool),
	DoubleClick,
}

static MEDIA_EVENTS: std::sync::Mutex<Option<Box<dyn Fn(MediaEvent) + Send>>> = std::sync::Mutex::new(None);

pub fn set_media_events(f: impl Fn(MediaEvent) + Send + 'static) {
	*MEDIA_EVENTS.lock().unwrap_or_else(|E| E.into_inner()) = Some(Box::new(f));
}

fn emit(E: MediaEvent) {
	if let Some(f) = MEDIA_EVENTS.lock().unwrap_or_else(|E| E.into_inner()).as_ref() {
		f(E);
	}
}

thread_local! {
	static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	use windows::Win32::UI::WindowsAndMessaging::{KillTimer, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_PAINT, WM_SIZE, WM_TIMER};
	let Player = || HOST.with(|h| h.try_borrow().ok().and_then(|h| h.as_ref().and_then(|X| X.player.as_ref().map(|P| P.mp.clone()))));
	match Msg {
		WM_TIMER if Wp.0 == 1usize => {
			let Some(Mp) = Player() else {
				unsafe {
					let _ = KillTimer(Some(Hwnd), 1usize);
				}
				return LRESULT(0);
			};
			let Wanted = HOST.with(|h| h.try_borrow().ok().and_then(|h| h.as_ref().and_then(|X| X.player.as_ref().map(|P| P.pending_play > 0)))).unwrap_or(true);
			if !Wanted {
				unsafe {
					let _ = KillTimer(Some(Hwnd), 1usize);
				}
				return LRESULT(0);
			}
			let Ready = unsafe { Mp.GetMediaItem() }.is_ok();
			let Started = Ready && {
				apply_sound(&Mp);
				let From = HOST.with(|h| h.try_borrow_mut().ok().and_then(|mut h| h.as_mut()?.player.as_mut()?.start_at.take()));
				if let Some(Secs) = From {
					use windows::Win32::Media::MediaFoundation::MFP_POSITIONTYPE_100NS;
					let At = windows::Win32::System::Com::StructuredStorage::PROPVARIANT::from((Secs.max(0.0) * 1e7) as i64);
					unsafe {
						let _ = Mp.SetPosition(&MFP_POSITIONTYPE_100NS, &At);
					}
				}
				unsafe { Mp.Play() }.is_ok() && {
					let _ = unsafe { Mp.UpdateVideo() };
					true
				}
			};
			let GiveUp = HOST.with(|h| {
				h.try_borrow_mut().ok().and_then(|mut h| {
					let P = h.as_mut()?.player.as_mut()?;
					P.pending_play = P.pending_play.saturating_sub(1);
					Some(P.pending_play == 0)
				})
			});
			if GiveUp == Some(true) && !Started {
				log::info!("media player: gave up waiting for the media item to open (black preview)");
			}
			if Started || GiveUp != Some(false) {
				HOST.with(|h| {
					if let Ok(mut h) = h.try_borrow_mut() {
						if let Some(P) = h.as_mut().and_then(|X| X.player.as_mut()) {
							P.pending_play = 0;
						}
					}
				});
				unsafe {
					let _ = KillTimer(Some(Hwnd), 1usize);
				}
			}
			LRESULT(0)
		}
		WM_SIZE | WM_PAINT => {
			if let Some(Mp) = Player() {
				unsafe {
					let _ = Mp.UpdateVideo();
				}
			}
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
		}
		WM_LBUTTONUP => {
			media_toggle();
			LRESULT(0)
		}
		WM_LBUTTONDBLCLK => {
			emit(MediaEvent::DoubleClick);
			LRESULT(0)
		}
		_ => unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) },
	}

}

fn muted_for_tests() -> bool {
	std::env::var_os("FOLDWICK_MUTE").is_some()
}

static SOUND_VOLUME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);
static SOUND_MUTE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn sound_level(Volume: f32, Muted: bool, Tests: bool) -> (f32, bool) {
	(if Volume.is_finite() { Volume.clamp(0.0, 1.0) } else { 1.0 }, Muted || Tests)
}

fn apply_sound(Mp: &windows::Win32::Media::MediaFoundation::IMFPMediaPlayer) {

	use std::sync::atomic::Ordering::Relaxed;
	let (V, M) = sound_level(f32::from_bits(SOUND_VOLUME.load(Relaxed)), SOUND_MUTE.load(Relaxed), muted_for_tests());
	unsafe {
		let _ = Mp.SetVolume(V);
		let _ = Mp.SetMute(M);
	}

}

pub fn media_set_sound(Volume: f32, Muted: bool) {

	use std::sync::atomic::Ordering::Relaxed;
	SOUND_VOLUME.store(Volume.to_bits(), Relaxed);
	SOUND_MUTE.store(Muted, Relaxed);
	if let Some(Mp) = current_player() {
		apply_sound(&Mp);
	}

}

#[cfg(test)]
mod sound_tests {
	#[test]
	fn level_is_clamped_and_tests_stay_silent() {

		assert_eq!(super::sound_level(0.5, false, false), (0.5, false));
		assert_eq!(super::sound_level(1.7, false, false), (1.0, false));
		assert_eq!(super::sound_level(-1.0, true, false), (0.0, true));
		assert_eq!(super::sound_level(f32::NAN, false, false), (1.0, false));
		assert_eq!(super::sound_level(0.5, false, true), (0.5, true));

	}
}

pub fn is_playable(path: &Path) -> bool {

	let Ext = path.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default();
	matches!(
		Ext.as_str(),
		"mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "wmv" | "mpg" | "mpeg" | "ts" | "m2ts" | "mts" | "3gp" | "mp3" | "wav" | "m4a" | "aac" | "flac" | "wma" | "ogg" | "opus"
	)

}

pub fn mf_decodes(Codec: &str) -> bool {

	use windows::Win32::Media::MediaFoundation::{
		IMFActivate, MFMediaType_Video, MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
		MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_REGISTER_TYPE_INFO, MFTEnumEx, MFVideoFormat_H264,
		MFVideoFormat_HEVC, MFVideoFormat_VP90,
	};
	let c = Codec.to_ascii_lowercase();
	let Sub = if c.contains("hevc") || c.contains("265") {
		MFVideoFormat_HEVC
	} else if c.contains("h264") || c.contains("avc") || c.contains("264") {
		MFVideoFormat_H264
	} else if c.contains("vp9") || c.contains("vp09") {
		MFVideoFormat_VP90
	} else {
		return false;
	};
	let Input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: Sub };
	let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
	unsafe {
		let mut List: *mut Option<IMFActivate> = std::ptr::null_mut();
		let mut N = 0u32;
		let Flags = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;
		if MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, Flags, Some(&Input), None, &mut List, &mut N).is_err() || List.is_null() {
			return false;
		}
		for I in 0..N as usize {
			drop(std::ptr::read(List.add(I)));
		}
		windows::Win32::System::Com::CoTaskMemFree(Some(List as *const _));
		N > 0
	}

}

type MfpCreate = unsafe extern "system" fn(
	windows::core::PCWSTR,
	windows_core::BOOL,
	windows::Win32::Media::MediaFoundation::MFP_CREATION_OPTIONS,
	*mut core::ffi::c_void,
	HWND,
	*mut *mut core::ffi::c_void,
) -> windows_core::HRESULT;

fn mf_create() -> Option<MfpCreate> {

	use windows::Win32::System::LibraryLoader::GetProcAddress;
	use windows::core::s;
	static F: std::sync::OnceLock<Option<MfpCreate>> = std::sync::OnceLock::new();
	*F.get_or_init(|| unsafe {
		let Plat = crate::load_system_dll(w!("mfplat.dll")).ok()?;
		if let Some(Startup) = GetProcAddress(Plat, s!("MFStartup")) {
			let Startup: unsafe extern "system" fn(u32, u32) -> windows_core::HRESULT = std::mem::transmute(Startup);
			let _ = Startup(windows::Win32::Media::MediaFoundation::MF_VERSION, windows::Win32::Media::MediaFoundation::MFSTARTUP_FULL);
		}
		let Play = crate::load_system_dll(w!("mfplay.dll")).ok()?;
		let f = GetProcAddress(Play, s!("MFPCreateMediaPlayer"))?;
		Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, MfpCreate>(f))
	})

}

pub fn media_play(Owner: isize, path: &Path, Rect: Option<RECT>) {
	media_play_from(Owner, path, Rect, None)
}

pub fn media_play_from(Owner: isize, path: &Path, Rect: Option<RECT>, Start: Option<f64>) {

	use windows::Win32::Media::MediaFoundation::{IMFPMediaPlayer, MFP_OPTION_NO_REMOTE_DESKTOP_OPTIMIZATION};
	use windows::Win32::UI::WindowsAndMessaging::SetTimer;
	use windows_core::Interface;
	let Some(Hwnd) = ensure_host_window(HostKind::Media) else { return };
	let Same = HOST.with(|h| h.borrow().as_ref().is_some_and(|X| X.player.as_ref().is_some_and(|P| P.path == path)));
	if !Same {
		stop_player();
		let Some(Create) = mf_create() else {
			log::info!("media player: Media Foundation unavailable");
			return;
		};
		let W = wide(path);
		let mut Raw: *mut core::ffi::c_void = std::ptr::null_mut();
		let Hr = unsafe { Create(PCWSTR(W.as_ptr()), windows_core::BOOL(0), MFP_OPTION_NO_REMOTE_DESKTOP_OPTIMIZATION, std::ptr::null_mut(), Hwnd, &mut Raw) };
		if Hr.is_err() || Raw.is_null() {
			log::info!("media player: can't open {} ({Hr:?})", path.display());
			return;
		}
		let Mp = unsafe { IMFPMediaPlayer::from_raw(Raw) };
		HOST.with(|h| {
			if let Some(X) = h.borrow_mut().as_mut() {
				X.player = Some(Player { path: path.to_path_buf(), mp: Mp, pending_play: 0, asked: None, start_at: Start });
			}
		});
	}
	match Rect {
		Some(R) if owner_can_show(Owner) => {
			HOST.with(|h| {
				if let Some(X) = h.borrow_mut().as_mut() {
					X.owner = Owner;
				}
			});
			attach_and_position(Hwnd, Owner, R);
		}
		_ => {
			HOST.with(|h| {
				if let Some(X) = h.borrow_mut().as_mut() {
					X.owner = 0;
				}
			});
			unsafe { detach_window(Hwnd) };
		}
	}
	HOST.with(|h| {
		if let Some(P) = h.borrow_mut().as_mut().and_then(|X| X.player.as_mut()) {
			P.pending_play = 200;
			P.asked = Some((true, std::time::Instant::now()));
		}
	});
	unsafe {
		let _ = SetTimer(Some(Hwnd), 1usize, 30, None);
	}

}

fn current_player() -> Option<windows::Win32::Media::MediaFoundation::IMFPMediaPlayer> {
	HOST.with(|h| h.try_borrow().ok().and_then(|h| h.as_ref().and_then(|X| X.player.as_ref().map(|P| P.mp.clone()))))
}

fn playing_now(Mp: &windows::Win32::Media::MediaFoundation::IMFPMediaPlayer) -> bool {

	use windows::Win32::Media::MediaFoundation::MFP_MEDIAPLAYER_STATE_PLAYING;
	let (Pending, Asked) =
		HOST.with(|h| h.try_borrow().ok().and_then(|h| h.as_ref().and_then(|X| X.player.as_ref().map(|P| (P.pending_play > 0, P.asked))))).unwrap_or((false, None));
	match Asked {
		Some((Want, At)) if At.elapsed() < ASKED_HOLDS => Want,
		_ => Pending || unsafe { Mp.GetState() }.is_ok_and(|S| S == MFP_MEDIAPLAYER_STATE_PLAYING),
	}

}

fn set_playing(Want: Option<bool>) -> Option<bool> {

	use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
	let Mp = current_player()?;
	let Play = Want.unwrap_or_else(|| !playing_now(&Mp));
	let Ready = unsafe { Mp.GetMediaItem() }.is_ok();
	let Hwnd = HOST.with(|h| {
		let mut h = h.try_borrow_mut().ok()?;
		let X = h.as_mut()?;
		let P = X.player.as_mut()?;
		P.asked = Some((Play, std::time::Instant::now()));
		P.pending_play = if Play && !Ready { 200 } else { 0 };
		Some(X.hwnd)
	})?;
	unsafe {
		if Play && Ready {
			apply_sound(&Mp);
			let _ = Mp.Play();
			let _ = Mp.UpdateVideo();
		} else if Play {
			let _ = SetTimer(Some(Hwnd), 1usize, 30, None);
		} else {
			let _ = KillTimer(Some(Hwnd), 1usize);
			let _ = Mp.Pause();
		}
	}
	emit(MediaEvent::Playing(Play));
	Some(Play)

}

pub fn media_pause() {
	set_playing(Some(false));
}

pub fn media_toggle() -> Option<bool> {
	set_playing(None)
}

pub fn media_seek(Fraction: f64) {

	use windows::Win32::Media::MediaFoundation::MFP_POSITIONTYPE_100NS;
	let Some(Mp) = current_player() else { return };
	unsafe {
		let Ok(D) = Mp.GetDuration(&MFP_POSITIONTYPE_100NS) else { return };
		let Ok(Total) = i64::try_from(&D) else { return };
		let At = windows::Win32::System::Com::StructuredStorage::PROPVARIANT::from((Total as f64 * Fraction.clamp(0.0, 1.0)) as i64);
		let _ = Mp.SetPosition(&MFP_POSITIONTYPE_100NS, &At);
	}

}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaState {
	pub playing: bool,
	pub position: f64,
	pub duration: f64,
}

pub fn media_state() -> Option<MediaState> {

	use windows::Win32::Media::MediaFoundation::MFP_POSITIONTYPE_100NS;
	let Mp = current_player()?;
	unsafe {
		let Secs = |V: windows::core::Result<windows::Win32::System::Com::StructuredStorage::PROPVARIANT>| V.ok().and_then(|V| i64::try_from(&V).ok()).map_or(0.0, |T| T as f64 / 1e7);
		Some(MediaState {
			playing: playing_now(&Mp),
			position: Secs(Mp.GetPosition(&MFP_POSITIONTYPE_100NS)),
			duration: Secs(Mp.GetDuration(&MFP_POSITIONTYPE_100NS)),
		})
	}

}

pub fn media_reposition(Rect: RECT) {

	let Target = HOST.with(|h| h.borrow().as_ref().filter(|X| X.player.is_some() && X.owner != 0).map(|X| (X.hwnd, X.owner)));
	if let Some((Hwnd, Owner)) = Target {
		attach_and_position(Hwnd, Owner, Rect);
		if let Some(Mp) = current_player() {
			unsafe {
				let _ = Mp.UpdateVideo();
			}
		}
	}

}

fn stop_player() {

	let P = HOST.with(|h| h.borrow_mut().as_mut().and_then(|X| X.player.take()));
	if let Some(P) = P {
		unsafe {
			let _ = P.mp.Shutdown();
		}
	}

}

fn is_window_alive(Hwnd: isize) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::IsWindow;
	Hwnd != 0 && unsafe { IsWindow(Some(HWND(Hwnd as *mut _))).as_bool() }

}

fn owner_can_show(Owner: isize) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::IsIconic;
	is_window_alive(Owner) && !unsafe { IsIconic(HWND(Owner as *mut _)).as_bool() }

}

unsafe fn detach_window(Hwnd: HWND) {

	use windows::Win32::System::Threading::GetCurrentThreadId;
	use windows::Win32::UI::WindowsAndMessaging::{GWLP_HWNDPARENT, GetWindowThreadProcessId, SWP_HIDEWINDOW, SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW};
	unsafe {
		if GetWindowThreadProcessId(Hwnd, None) == GetCurrentThreadId() {
			let _ = SetWindowPos(Hwnd, None, 0, 0, 0, 0, SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE);
		} else {
			let _ = ShowWindowAsync(Hwnd, SW_HIDE);
		}
		SetWindowLongPtrW(Hwnd, GWLP_HWNDPARENT, 0);
	}
	SHOWN_OWNER.store(0, Ordering::SeqCst);

}

fn ensure_host_window(Kind: HostKind) -> Option<HWND> {

	let Old = HOST.with(|h| h.borrow_mut().take_if(|X| X.kind != Kind));
	if let Some(Old) = Old {
		destroy_host(Old);
	}
	HOST.with(|h| {
		let mut h = h.borrow_mut();
		if let Some(Host) = h.as_ref() {
			return Some(Host.hwnd);
		}
		unsafe {
			let Inst = GetModuleHandleW(None).ok()?;
			let Class = w!("foldwick-preview-host");
			let Wc = WNDCLASSW {
				style: windows::Win32::UI::WindowsAndMessaging::CS_DBLCLKS,
				lpfnWndProc: Some(wndproc),
				hInstance: Inst.into(),
				lpszClassName: Class,
				..Default::default()
			};
			RegisterClassW(&Wc);
			let Hwnd = CreateWindowExW(
				WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0),
				Class,
				w!(""),
				WS_POPUP | WS_CLIPCHILDREN,
				0,
				0,
				10,
				10,
				None,
				None,
				Some(Inst.into()),
				None,
			)
			.ok()?;
			crate::glass::exclude_from_capture(Hwnd.0 as isize, true);
			*h = Some(Host { hwnd: Hwnd, kind: Kind, owner: 0, path: None, handler: None, player: None });
			SHOWN.store(Hwnd.0 as isize, Ordering::SeqCst);
			SHOWN_OWNER.store(0, Ordering::SeqCst);
			Some(Hwnd)
		}
	})

}

fn unload(Handler: Option<IPreviewHandler>) {
	if let Some(Ph) = Handler {
		if Ph.as_raw() as usize == ABANDONED.load(Ordering::SeqCst) {
			std::mem::forget(Ph);
			return;
		}
		unsafe {
			let _ = Ph.Unload();
		}
	}
}

static HUNG_TYPES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static ABANDONED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

const WATCH_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

fn type_of(path: &Path) -> Option<String> {
	path.extension().map(|E| format!(".{}", E.to_string_lossy().to_lowercase()))
}

pub fn stopped_answering(path: &Path) -> bool {
	type_of(path).is_some_and(|T| HUNG_TYPES.lock().unwrap_or_else(|E| E.into_inner()).contains(&T))
}

fn watch_shown(Epoch: u64, Host: HWND, Handler: usize, path: &Path) {

	let (Host, Kind) = (Host.0 as isize, type_of(path).unwrap_or_default());
	let _ = std::thread::Builder::new().name("preview-watch".into()).spawn(move || {
		loop {
			std::thread::sleep(WATCH_EVERY);
			if GEN.load(Ordering::SeqCst) != Epoch {
				return;
			}
			let Host = HWND(Host as *mut _);
			if handler_windows(Host).into_iter().all(answers) {
				continue;
			}
			if GEN.load(Ordering::SeqCst) != Epoch {
				return;
			}
			log::warn!("preview: the handler for {Kind} files stopped answering; its preview is put away and {Kind} files are not previewed again until foldwick restarts");
			HUNG_TYPES.lock().unwrap_or_else(|E| E.into_inner()).push(Kind.clone());
			ABANDONED.store(Handler, Ordering::SeqCst);
			GEN.fetch_add(1, Ordering::SeqCst);
			unsafe { detach_window(Host) };
			return;
		}
	});

}

fn handler_windows(Host: HWND) -> Vec<HWND> {

	use windows::Win32::UI::WindowsAndMessaging::{GW_CHILD, GW_HWNDNEXT, GetWindow};
	let mut Out = Vec::new();
	let mut Next = unsafe { GetWindow(Host, GW_CHILD) }.ok();
	while let Some(W) = Next.filter(|W| !W.0.is_null()) {
		Out.push(W);
		if Out.len() >= 8 {
			break;
		}
		Next = unsafe { GetWindow(W, GW_HWNDNEXT) }.ok();
	}
	Out

}

fn answers(W: HWND) -> bool {

	use windows::Win32::UI::WindowsAndMessaging::{SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW, WM_NULL};
	let R = unsafe { SendMessageTimeoutW(W, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 5000u32, None) };
	R.0 != 0 || !unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(W)) }.as_bool()

}

pub struct Colors {
	pub background: u32,
	pub text: u32,
}

pub fn begin_show(Owner: isize) -> u64 {

	PENDING_OWNER.store(Owner, Ordering::SeqCst);
	GEN.fetch_add(1, Ordering::SeqCst).wrapping_add(1)

}

pub fn show(Owner: isize, path: &Path, Rect: RECT, Colors: &Colors) -> bool {

	let Epoch = GEN.load(Ordering::SeqCst);
	show_gen(Epoch, Owner, path, Rect, Colors)

}

pub fn show_gen(Epoch: u64, Owner: isize, path: &Path, Rect: RECT, Colors: &Colors) -> bool {

	if GEN.load(Ordering::SeqCst) != Epoch || !owner_can_show(Owner) || stopped_answering(path) {
		return false;
	}
	let Some(Hwnd) = ensure_host_window(HostKind::Handler) else { return false };
	let Same = HOST.with(|h| h.borrow().as_ref().is_some_and(|X| X.owner == Owner && X.path.as_deref() == Some(path) && X.handler.is_some()));
	if Same {
		attach_and_position(Hwnd, Owner, Rect);
		HOST.with(|h| {
			if let Some(Ph) = h.borrow().as_ref().and_then(|X| X.handler.clone()) {
				let R = client_rect(Rect);
				unsafe {
					let _ = Ph.SetRect(&R);
				}
			}
		});
		return true;
	}
	unsafe { detach_window(Hwnd) };
	let Old = HOST.with(|h| h.borrow_mut().as_mut().and_then(|X| {
		X.owner = 0;
		X.path = None;
		X.handler.take()
	}));
	unload(Old);
	if GEN.load(Ordering::SeqCst) != Epoch || !owner_can_show(Owner) {
		return false;
	}
	position_hidden(Hwnd, Rect);
	let Some(Ph) = load(Hwnd, path, Rect, Colors) else {
		return false;
	};
	if GEN.load(Ordering::SeqCst) != Epoch || !owner_can_show(Owner) {
		unload(Some(Ph));
		return false;
	}
	HOST.with(|h| {
		if let Some(X) = h.borrow_mut().as_mut() {
			X.owner = Owner;
			X.path = Some(path.to_path_buf());
			X.handler = Some(Ph.clone());
		}
	});
	attach_and_position(Hwnd, Owner, Rect);
	let R = client_rect(Rect);
	unsafe {
		let _ = Ph.SetRect(&R);
	}
	watch_shown(Epoch, Hwnd, Ph.as_raw() as usize, path);
	true

}

fn client_rect(Rect: RECT) -> RECT {
	RECT { left: 0, top: 0, right: (Rect.right - Rect.left).max(1), bottom: (Rect.bottom - Rect.top).max(1) }
}

fn show_off_screen(Hwnd: HWND, W: i32, h: i32) {
	unsafe {
		let _ = SetWindowPos(Hwnd, None, -32000, -32000, W.max(1), h.max(1), SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
	}
}

fn position_hidden(Hwnd: HWND, Rect: RECT) {

	let W = (Rect.right - Rect.left).max(1);
	let h = (Rect.bottom - Rect.top).max(1);
	unsafe {
		let _ = SetWindowPos(Hwnd, None, Rect.left, Rect.top, W, h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS);
	}

}

fn attach_and_position(Hwnd: HWND, Owner: isize, Rect: RECT) {

	use windows::Win32::UI::WindowsAndMessaging::{
		GW_HWNDPREV, GWL_EXSTYLE, GWLP_HWNDPARENT, GetWindow, GetWindowLongPtrW, GetWindowRect,
		HWND_NOTOPMOST, HWND_TOPMOST, IsWindowVisible, SetWindowLongPtrW, WS_EX_TOPMOST, SWP_NOMOVE, SWP_NOSIZE,
	};
	if !owner_can_show(Owner) {
		unsafe { detach_window(Hwnd) };
		PLACED.with(|P| P.set(None));
		return;
	}
	let W = (Rect.right - Rect.left).max(1);
	let h = (Rect.bottom - Rect.top).max(1);
	let AlreadyOwned = SHOWN_OWNER.load(Ordering::SeqCst) == Owner;
	unsafe {
		let mut Now = RECT::default();
		if AlreadyOwned
			&& IsWindowVisible(Hwnd).as_bool()
			&& GetWindowRect(Hwnd, &mut Now).is_ok()
			&& (Now.left, Now.top, Now.right - Now.left, Now.bottom - Now.top) == (Rect.left, Rect.top, W, h)
		{
			return;
		}
		if !AlreadyOwned {
			SetWindowLongPtrW(Hwnd, GWLP_HWNDPARENT, Owner);
			SHOWN_OWNER.store(Owner, Ordering::SeqCst);
		}
		let mut Flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS;
		let mut ToTop = false;
		let InsertAfter = if AlreadyOwned && IsWindowVisible(Hwnd).as_bool() {
			Flags |= SWP_NOZORDER;
			None
		} else {
			let OwnerHwnd = HWND(Owner as *mut _);
			let OwnerTopmost = GetWindowLongPtrW(OwnerHwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
			let Above = GetWindow(OwnerHwnd, GW_HWNDPREV).ok().filter(|P| !P.0.is_null());
			match Above {
				Some(P) if P == Hwnd => {
					Flags |= SWP_NOZORDER;
					None
				}
				Some(P) if OwnerTopmost || (GetWindowLongPtrW(P, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0) => Some(P),
				Some(_) | None if OwnerTopmost => Some(HWND_TOPMOST),
				_ => {
					Flags |= SWP_NOZORDER;
					ToTop = true;
					None
				}
			}
		};
		let _ = SetWindowPos(Hwnd, InsertAfter, Rect.left, Rect.top, W, h, Flags);
		if ToTop {
			let Flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
			let _ = SetWindowPos(Hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, Flags);
			let _ = SetWindowPos(Hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, Flags);
		}
	}
	PLACED.with(|P| P.set(Some((Hwnd, Rect))));
	apply_holes(Hwnd, Rect);

}

thread_local! {
	static HOLES: RefCell<Vec<RECT>> = const { RefCell::new(Vec::new()) };
	static PLACED: std::cell::Cell<Option<(HWND, RECT)>> = const { std::cell::Cell::new(None) };
	static HAS_REGION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn set_holes(Holes: Vec<RECT>) {

	HOLES.with(|h| *h.borrow_mut() = Holes);
	if let Some((Hwnd, At)) = PLACED.with(|P| P.get()) {
		apply_holes(Hwnd, At);
	}

}

pub fn host_exists() -> bool {
	SHOWN.load(Ordering::SeqCst) != 0
}

fn holes_in(At: RECT, Holes: &[RECT]) -> Vec<RECT> {
	Holes
		.iter()
		.filter_map(|R| {
			let (Left, Top, Right, Bottom) = (R.left.max(At.left), R.top.max(At.top), R.right.min(At.right), R.bottom.min(At.bottom));
			(Left < Right && Top < Bottom).then_some(RECT { left: Left - At.left, top: Top - At.top, right: Right - At.left, bottom: Bottom - At.top })
		})
		.collect()
}

fn apply_holes(Hwnd: HWND, At: RECT) {

	use windows::Win32::Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, RGN_DIFF, SetWindowRgn};
	let Holes = HOLES.with(|h| holes_in(At, &h.borrow()));
	unsafe {
		if Holes.is_empty() {
			if HAS_REGION.with(|R| R.replace(false)) {
				SetWindowRgn(Hwnd, None, true);
			}
			return;
		}
		let Rgn = CreateRectRgn(0, 0, (At.right - At.left).max(1), (At.bottom - At.top).max(1));
		for R in Holes {
			let Hole = CreateRectRgn(R.left, R.top, R.right, R.bottom);
			CombineRgn(Some(Rgn), Some(Rgn), Some(Hole), RGN_DIFF);
			let _ = DeleteObject(Hole.into());
		}
		if SetWindowRgn(Hwnd, Some(Rgn), true) == 0 {
			let _ = DeleteObject(Rgn.into());
		} else {
			HAS_REGION.with(|R| R.set(true));
		}
	}

}

unsafe fn create_handler(Clsid: &GUID) -> Option<IPreviewHandler> {
	unsafe {
		CoCreateInstance(Clsid, None, CLSCTX_LOCAL_SERVER)
			.or_else(|_| CoCreateInstance(Clsid, None, CLSCTX_INPROC_SERVER))
			.ok()
	}
}

fn load(Hwnd: HWND, path: &Path, Rect: RECT, Colors: &Colors) -> Option<IPreviewHandler> {

	let Clsid = handler_for(path)?;
	unsafe {
		let Ph = create_handler(&Clsid)?;
		let Wpath = wide(path);
		let mut IsOk = false;
		if let Ok(Init) = Ph.cast::<IInitializeWithStream>() {
			if let Ok(Stream) = SHCreateStreamOnFileEx(PCWSTR(Wpath.as_ptr()), (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None) {
				IsOk = Init.Initialize(&Stream, STGM_READ.0).is_ok();
			}
		}
		if !IsOk {
			if let Ok(Init) = Ph.cast::<IInitializeWithItem>() {
				if let Ok(Item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(Wpath.as_ptr()), None) {
					IsOk = Init.Initialize(&Item, STGM_READ.0).is_ok();
				}
			}
		}
		if !IsOk {
			if let Ok(Init) = Ph.cast::<IInitializeWithFile>() {
				IsOk = Init.Initialize(PCWSTR(Wpath.as_ptr()), STGM_READ.0).is_ok();
			}
		}
		if !IsOk {
			return None;
		}
		if let Ok(Vis) = Ph.cast::<IPreviewHandlerVisuals>() {
			let _ = Vis.SetBackgroundColor(COLORREF(bgr(Colors.background)));
			let _ = Vis.SetTextColor(COLORREF(bgr(Colors.text)));
		}
		let R = client_rect(Rect);
		Ph.SetWindow(Hwnd, &R).ok()?;
		if Ph.DoPreview().is_err() {
			show_off_screen(Hwnd, R.right, R.bottom);
			Ph.DoPreview().ok()?;
		}
		Some(Ph)
	}

}

fn bgr(c: u32) -> u32 {
	((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

pub fn hide() {

	stop_player();
	let (Hwnd, Handler) = HOST.with(|h| match h.borrow_mut().as_mut() {
		Some(X) => {
			X.owner = 0;
			X.path = None;
			(Some(X.hwnd), X.handler.take())
		}
		None => (None, None),
	});
	if let Some(Hwnd) = Hwnd {
		unsafe { detach_window(Hwnd) };
	}
	unload(Handler);

}

pub fn release_paths(Paths: &[PathBuf], Limit: std::time::Duration) -> bool {

	if SHOWN.load(Ordering::SeqCst) == 0 && PENDING_OWNER.load(Ordering::SeqCst) == 0 {
		return false;
	}
	let Paths = Paths.to_vec();
	let (Tx, Rx) = std::sync::mpsc::sync_channel(1);
	crate::sta::run_preview(move |_| {
		let Showing = HOST.with(|h| h.borrow().as_ref().and_then(|X| X.path.clone()));
		let Hit = Showing.is_some_and(|S| Paths.iter().any(|P| S.starts_with(P)));
		if Hit {
			GEN.fetch_add(1, Ordering::SeqCst);
			hide();
		}
		let _ = Tx.send(Hit);
	});
	let Released = Rx.recv_timeout(Limit).unwrap_or(false);
	if Released {
		log::info!("preview: let go of the file it showed before it is deleted");
	}
	Released

}

static SHOWN: AtomicIsize = AtomicIsize::new(0);
static SHOWN_OWNER: AtomicIsize = AtomicIsize::new(0);
static PENDING_OWNER: AtomicIsize = AtomicIsize::new(0);
static GEN: AtomicU64 = AtomicU64::new(0);

pub fn detach_for_hide() {

	GEN.fetch_add(1, Ordering::SeqCst);
	PENDING_OWNER.store(0, Ordering::SeqCst);
	let Host = SHOWN.load(Ordering::SeqCst);
	if Host != 0 {
		unsafe { detach_window(HWND(Host as *mut _)) };
	}

}

pub fn hide_for_owner(Owner: isize) {

	if Owner == 0 {
		return;
	}
	let Attached = SHOWN_OWNER.load(Ordering::SeqCst);
	let Pending = PENDING_OWNER.load(Ordering::SeqCst);
	if Attached != Owner && Pending != Owner {
		return;
	}
	GEN.fetch_add(1, Ordering::SeqCst);
	let _ = PENDING_OWNER.compare_exchange(Owner, 0, Ordering::SeqCst, Ordering::SeqCst);
	let Host = SHOWN.load(Ordering::SeqCst);
	if Host != 0 && Attached == Owner {
		unsafe { detach_window(HWND(Host as *mut _)) };
	}
	crate::sta::run_preview(move |_| hide_owned_by(Owner));

}

fn hide_owned_by(Owner: isize) {

	let Owned = HOST.with(|h| h.borrow().as_ref().is_some_and(|X| X.owner == Owner));
	if Owned {
		hide();
	}

}

pub fn detach_from(Owner: isize) {

	let Attached = SHOWN_OWNER.load(Ordering::SeqCst);
	let Pending = PENDING_OWNER.load(Ordering::SeqCst);
	if Attached != Owner && Pending != Owner {
		return;
	}
	GEN.fetch_add(1, Ordering::SeqCst);
	let _ = PENDING_OWNER.compare_exchange(Owner, 0, Ordering::SeqCst, Ordering::SeqCst);
	let Host = SHOWN.load(Ordering::SeqCst);
	if Host != 0 && Attached == Owner {
		unsafe { detach_window(HWND(Host as *mut _)) };
	}
	crate::sta::run_preview(move |_| owner_closed(Owner));

}

pub fn owner_closed(Owner: isize) {

	let Old = HOST.with(|h| {
		let mut h = h.borrow_mut();
		if h.as_ref().is_some_and(|X| X.owner == Owner) { h.take() } else { None }
	});
	let Some(Old) = Old else { return };
	destroy_host(Old);

}

fn destroy_host(Old: Host) {

	unsafe { detach_window(Old.hwnd) };
	unload(Old.handler);
	if let Some(P) = Old.player {
		unsafe {
			let _ = P.mp.Shutdown();
		}
	}
	crate::glass::exclude_from_capture(Old.hwnd.0 as isize, false);
	PLACED.with(|P| P.set(None));
	HAS_REGION.with(|R| R.set(false));
	let _ = SHOWN.compare_exchange(Old.hwnd.0 as isize, 0, Ordering::SeqCst, Ordering::SeqCst);
	unsafe {
		let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(Old.hwnd);
	}

}

pub fn reposition(Rect: RECT) {
	HOST.with(|h| {
		if let Some(X) = h.borrow().as_ref() {
			if X.handler.is_some() && X.owner != 0 {
				attach_and_position(X.hwnd, X.owner, Rect);
				if let Some(Ph) = &X.handler {
					unsafe {
						let _ = Ph.SetRect(&client_rect(Rect));
					}
				}
			}
		}
	});
}

#[cfg(test)]
mod mf_tests {
	use super::*;

	static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

	#[test]
	fn h264_has_a_decoder_and_unknown_codecs_dont() {

		assert!(super::mf_decodes("h264"));
		assert!(!super::mf_decodes("prores"));
		assert!(!super::mf_decodes("AV1 (Main Profile)"), "MFPlay can't play it, whatever is installed");
		eprintln!("hevc decoder: {}", super::mf_decodes("hevc"));

	}

	#[test]
	fn detach_for_hide_advances_generation_so_stale_show_is_skipped() {

		let _guard = TEST_LOCK.lock().unwrap_or_else(|E| E.into_inner());
		let Epoch = begin_show(0x1234);
		detach_for_hide();
		assert_ne!(GEN.load(Ordering::SeqCst), Epoch);
		assert!(!show_gen(Epoch, 0x1234, Path::new(r"C:\nonexistent.pdf"), RECT { left: 0, top: 0, right: 100, bottom: 100 }, &Colors { background: 0, text: 0 }));

	}

	#[test]
	fn a_document_never_inherits_a_hidden_video_window() {

		let _guard = TEST_LOCK.lock().unwrap_or_else(|E| E.into_inner());
		let Video = ensure_host_window(HostKind::Media).unwrap();
		hide();
		let Document = ensure_host_window(HostKind::Handler).unwrap();
		assert!(!is_window_alive(Video.0 as isize));
		assert_eq!(SHOWN.load(Ordering::SeqCst), Document.0 as isize);
		assert_eq!(ensure_host_window(HostKind::Handler), Some(Document));
		owner_closed(0);

	}

	#[test]
	fn pdf_preview_isolates_out_of_process_and_detaches_cleanly_across_threads() {

		use std::time::Duration;
		use windows::Win32::UI::WindowsAndMessaging::{
			CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindow, GetWindowThreadProcessId,
			GW_CHILD, GW_OWNER, MSG, PM_REMOVE, PeekMessageW, RegisterClassW, TranslateMessage, WINDOW_EX_STYLE,
			WNDCLASSW, WS_OVERLAPPEDWINDOW,
		};

		let _guard = TEST_LOCK.lock().unwrap_or_else(|E| E.into_inner());
		let PdfPath = std::env::temp_dir().join(format!("fw-preview-test-{}.pdf", std::process::id()));
		let TinyPdf = b"%PDF-1.4\n1 0 obj<< /Type /Catalog /Pages 2 0 R >>endobj\n2 0 obj<< /Type /Pages /Kids [3 0 R] /Count 1 >>endobj\n3 0 obj<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>endobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000058 00000 n \n0000000115 00000 n \ntrailer<< /Size 4 /Root 1 0 R >>\nstartxref\n190\n%%EOF\n";
		std::fs::write(&PdfPath, TinyPdf).unwrap();

		let Some(Clsid) = handler_for(&PdfPath) else {
			let _ = std::fs::remove_file(&PdfPath);
			return;
		};
		let EdgePdfClsid = GUID::try_from("3A84F9C2-6164-485C-A7D9-4B27F8AC009E").unwrap();

		unsafe extern "system" fn test_wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
		}
		let OwnerHwnd = unsafe {
			let Inst = GetModuleHandleW(None).unwrap();
			let Class = w!("foldwick-preview-test-owner");
			let Wc = WNDCLASSW { lpfnWndProc: Some(test_wndproc), hInstance: Inst.into(), lpszClassName: Class, ..Default::default() };
			RegisterClassW(&Wc);
			CreateWindowExW(WINDOW_EX_STYLE(0), Class, w!(""), WS_OVERLAPPEDWINDOW, 40, 40, 400, 300, None, None, Some(Inst.into()), None).unwrap()
		};
		let Owner = OwnerHwnd.0 as isize;
		let Epoch = begin_show(Owner);
		let PathForSta = PdfPath.clone();
		let (Tx, Rx) = std::sync::mpsc::channel();
		crate::sta::run_preview(move |_| {
			let IsOk = show_gen(Epoch, Owner, &PathForSta, RECT { left: 60, top: 60, right: 320, bottom: 260 }, &Colors { background: 0xFFFFFF, text: 0x000000 });
			let Host = SHOWN.load(Ordering::SeqCst);
			let ChildPid = if Host != 0 {
				unsafe {
					GetWindow(HWND(Host as *mut _), GW_CHILD).ok().filter(|c| !c.0.is_null()).map(|c| {
						let mut Pid = 0u32;
						GetWindowThreadProcessId(c, Some(&mut Pid));
						Pid
					})
				}
			} else {
				None
			};
			let _ = Tx.send((IsOk, Host, ChildPid));
		});

		let Deadline = std::time::Instant::now() + Duration::from_secs(10);
		let (IsOk, Host, ChildPid) = loop {
			if let Ok(Res) = Rx.try_recv() {
				break Res;
			}
			assert!(std::time::Instant::now() < Deadline, "PDF preview hung across threads");
			unsafe {
				let mut Msg = MSG::default();
				while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
					let _ = TranslateMessage(&Msg);
					DispatchMessageW(&Msg);
				}
			}
			std::thread::sleep(Duration::from_millis(10));
		};

		if IsOk {
			assert_ne!(Host, 0);
			let ActualOwner = unsafe { GetWindow(HWND(Host as *mut _), GW_OWNER).map(|h| h.0 as isize).unwrap_or(0) };
			assert_eq!(ActualOwner, Owner, "host attaches to owner once loaded");
			if Clsid == EdgePdfClsid
				&& let Some(Pid) = ChildPid
			{
				assert_ne!(Pid, std::process::id(), "Edge PDF preview handler should run out-of-process in prevhost.exe");
			}
		}

		detach_from(Owner);
		if Host != 0 {
			let DetachedOwner = unsafe { GetWindow(HWND(Host as *mut _), GW_OWNER).map(|h| h.0 as isize).unwrap_or(0) };
			assert_eq!(DetachedOwner, 0, "detach_from clears owner immediately");
		}
		unsafe {
			let _ = DestroyWindow(OwnerHwnd);
		}
		let (DoneTx, DoneRx) = std::sync::mpsc::channel();
		crate::sta::run_preview(move |_| {
			let _ = DoneTx.send(());
		});
		DoneRx.recv_timeout(Duration::from_secs(10)).expect("preview STA finished teardown cleanly");
		let _ = std::fs::remove_file(&PdfPath);

	}

	#[test]
	fn minimized_owner_keeps_preview_host_hidden_and_restores_cleanly() {

		use std::time::Duration;
		use windows::Win32::UI::WindowsAndMessaging::{
			CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GW_OWNER, GetWindow, IsIconic,
			IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_MINIMIZE, SW_RESTORE, ShowWindow,
			TranslateMessage, WINDOW_EX_STYLE, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
		};

		let _guard = TEST_LOCK.lock().unwrap_or_else(|E| E.into_inner());
		let Pump = |Ms: u64| {
			let Until = std::time::Instant::now() + Duration::from_millis(Ms);
			while std::time::Instant::now() < Until {
				unsafe {
					let mut Msg = MSG::default();
					while PeekMessageW(&mut Msg, None, 0, 0, PM_REMOVE).as_bool() {
						let _ = TranslateMessage(&Msg);
						DispatchMessageW(&Msg);
					}
				}
				std::thread::sleep(Duration::from_millis(5));
			}
		};
		let RunSta = |f: Box<dyn FnOnce() + Send>| {
			let (Tx, Rx) = std::sync::mpsc::channel();
			crate::sta::run_preview(move |_| {
				f();
				let _ = Tx.send(());
			});
			let Deadline = std::time::Instant::now() + Duration::from_secs(10);
			while Rx.try_recv().is_err() {
				assert!(std::time::Instant::now() < Deadline, "preview STA timed out");
				Pump(10);
			}
		};

		unsafe extern "system" fn owner_wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
		}
		let OwnerHwnd = unsafe {
			let Inst = GetModuleHandleW(None).unwrap();
			let Class = w!("foldwick-preview-minimize-test-owner");
			let Wc = WNDCLASSW { lpfnWndProc: Some(owner_wndproc), hInstance: Inst.into(), lpszClassName: Class, ..Default::default() };
			RegisterClassW(&Wc);
			CreateWindowExW(
				WINDOW_EX_STYLE(0),
				Class,
				w!(""),
				WS_OVERLAPPEDWINDOW | WS_VISIBLE,
				40,
				40,
				400,
				300,
				None,
				None,
				Some(Inst.into()),
				None,
			)
			.unwrap()
		};
		let Owner = OwnerHwnd.0 as isize;
		let Rect = RECT { left: 220, top: 60, right: 420, bottom: 260 };
		Pump(50);

		RunSta(Box::new(move || {
			let Hwnd = ensure_host_window(HostKind::Handler).expect("host window");
			HOST.with(|h| {
				if let Some(X) = h.borrow_mut().as_mut() {
					X.owner = Owner;
				}
			});
			attach_and_position(Hwnd, Owner, Rect);
		}));
		Pump(50);

		let Host = HWND(SHOWN.load(Ordering::SeqCst) as *mut _);
		assert!(!Host.0.is_null());
		assert!(unsafe { IsWindowVisible(Host).as_bool() }, "host is visible over a shown owner");
		assert_eq!(unsafe { GetWindow(Host, GW_OWNER).map(|h| h.0 as isize).unwrap_or(0) }, Owner);

		unsafe {
			let _ = ShowWindow(OwnerHwnd, SW_MINIMIZE);
		}
		Pump(100);
		assert!(unsafe { IsIconic(OwnerHwnd).as_bool() });
		assert!(!unsafe { IsWindowVisible(Host).as_bool() });

		let HostRaw = Host.0 as isize;
		RunSta(Box::new(move || {
			attach_and_position(HWND(HostRaw as *mut _), Owner, Rect);
		}));
		Pump(50);
		assert!(
			!unsafe { IsWindowVisible(Host).as_bool() },
			"attach_and_position must never re-show the preview host over a minimized owner"
		);
		assert_eq!(SHOWN_OWNER.load(Ordering::SeqCst), 0);

		let Epoch = begin_show(Owner);
		let (ShownTx, ShownRx) = std::sync::mpsc::channel();
		crate::sta::run_preview(move |_| {
			let IsOk = show_gen(Epoch, Owner, Path::new(r"C:\nonexistent.pdf"), Rect, &Colors { background: 0, text: 0 });
			let _ = ShownTx.send(IsOk);
		});
		assert!(!ShownRx.recv_timeout(Duration::from_secs(5)).unwrap());
		assert!(!unsafe { IsWindowVisible(Host).as_bool() });

		unsafe {
			let _ = ShowWindow(OwnerHwnd, SW_RESTORE);
		}
		Pump(100);
		assert!(!unsafe { IsIconic(OwnerHwnd).as_bool() });
		RunSta(Box::new(move || {
			attach_and_position(HWND(HostRaw as *mut _), Owner, Rect);
		}));
		Pump(50);
		assert!(unsafe { IsWindowVisible(Host).as_bool() }, "host shows again once owner is restored");
		assert_eq!(SHOWN_OWNER.load(Ordering::SeqCst), Owner);

		let BeforeGen = GEN.load(Ordering::SeqCst);
		hide_for_owner(Owner.wrapping_add(1));
		assert_eq!(GEN.load(Ordering::SeqCst), BeforeGen);
		assert_eq!(SHOWN_OWNER.load(Ordering::SeqCst), Owner);
		hide_for_owner(Owner);
		assert_ne!(GEN.load(Ordering::SeqCst), BeforeGen);
		assert_eq!(SHOWN_OWNER.load(Ordering::SeqCst), 0);
		RunSta(Box::new(|| {}));
		assert!(!unsafe { IsWindowVisible(Host).as_bool() });

		detach_from(Owner);
		unsafe {
			let _ = DestroyWindow(OwnerHwnd);
		}
		RunSta(Box::new(|| {}));

	}
}

#[cfg(test)]
mod watch_tests {
	use std::path::Path;

	#[test]
	fn a_hung_type_is_known_by_its_extension_in_any_case() {

		super::HUNG_TYPES.lock().unwrap().push(".rfwatchtest".into());
		assert!(super::stopped_answering(Path::new(r"C:\books\A Book.RFWATCHTEST")));
		assert!(super::handler_for(Path::new(r"C:\books\a.rfwatchtest")).is_none());
		assert!(!super::stopped_answering(Path::new(r"C:\books\a.pdf")));
		assert!(!super::stopped_answering(Path::new(r"C:\books\no extension")));

	}

	#[test]
	#[ignore]
	fn a_handler_window_that_stops_answering_is_put_away() {

		use windows::Win32::UI::WindowsAndMessaging::*;
		use windows::core::w;
		let Host = super::ensure_host_window(super::HostKind::Handler).expect("host window");
		let Raw = Host.0 as isize;
		let (Tx, Rx) = std::sync::mpsc::channel();
		std::thread::spawn(move || unsafe {
			let Child = CreateWindowExW(
				WS_EX_NOPARENTNOTIFY,
				w!("STATIC"),
				w!("hung"),
				WS_CHILD | WS_VISIBLE,
				0,
				0,
				50,
				50,
				Some(windows::Win32::Foundation::HWND(Raw as *mut _)),
				None,
				None,
				None,
			);
			Tx.send(Child.is_ok()).unwrap();
			std::thread::sleep(std::time::Duration::from_secs(30));
		});
		assert!(Rx.recv().unwrap(), "the child window was made");
		let Epoch = super::GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
		let path = Path::new(r"C:\x\book.rfhangtest");
		super::watch_shown(Epoch, Host, 0x1234, path);
		let Until = std::time::Instant::now() + std::time::Duration::from_secs(15);
		while !super::stopped_answering(path) && std::time::Instant::now() < Until {
			unsafe {
				let mut M = MSG::default();
				while PeekMessageW(&mut M, None, 0, 0, PM_REMOVE).as_bool() {
					let _ = TranslateMessage(&M);
					DispatchMessageW(&M);
				}
			}
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		assert!(super::stopped_answering(path), "the type is marked");
		assert_ne!(super::GEN.load(std::sync::atomic::Ordering::SeqCst), Epoch, "the shown generation ended");
		assert_eq!(super::ABANDONED.load(std::sync::atomic::Ordering::SeqCst), 0x1234, "the handler is let go");

	}

	#[test]
	fn holes_are_clipped_to_the_host_and_made_relative() {

		use windows::Win32::Foundation::RECT;
		let R = |Left, Top, Right, Bottom| RECT { left: Left, top: Top, right: Right, bottom: Bottom };
		let At = R(1000, 200, 1400, 800);
		assert_eq!(super::holes_in(At, &[R(800, 180, 1100, 230)]), vec![R(0, 0, 100, 30)]);
		assert_eq!(super::holes_in(At, &[R(1100, 300, 1200, 330)]), vec![R(100, 100, 200, 130)]);
		assert!(super::holes_in(At, &[R(1000, 150, 1100, 200), R(900, 300, 1000, 400)]).is_empty());

	}

	#[test]
	fn a_window_that_is_gone_is_not_a_hang() {
		assert!(super::answers(windows::Win32::Foundation::HWND(0xdead_0000usize as *mut _)), "no such window: not a hang");
	}
}

#[cfg(test)]
mod lookup_tests {
	use std::collections::{HashMap, HashSet};

	use windows::core::GUID;

	use super::{HandlerLookup, HandlerReg, PREVIEW_HANDLER_IID, lookup_handler_with};

	const SAMPLE_CLSID: &str = "{3A84F9C2-6164-485C-A7D9-4B27F8AC009E}";

	#[derive(Default)]
	struct FakeReg {
		keys: HashSet<String>,
		defaults: HashMap<String, String>,
		values: HashMap<(String, String), String>,
		user_progid: Option<String>,
		assoc_handler: Option<String>,
	}

	impl FakeReg {
		fn add_key(&mut self, Subkey: &str) {
			self.keys.insert(Subkey.to_ascii_lowercase());
		}

		fn set_default(&mut self, Subkey: &str, Value: &str) {

			let K = Subkey.to_ascii_lowercase();
			self.keys.insert(K.clone());
			self.defaults.insert(K, Value.to_string());

		}

		fn set_value(&mut self, Subkey: &str, Name: &str, Value: &str) {

			let K = Subkey.to_ascii_lowercase();
			self.keys.insert(K.clone());
			self.values.insert((K, Name.to_ascii_lowercase()), Value.to_string());

		}
	}

	impl HandlerReg for FakeReg {
		fn hkcr_exists(&self, Subkey: &str) -> bool {
			self.keys.contains(&Subkey.to_ascii_lowercase())
		}

		fn hkcr_default(&self, Subkey: &str) -> Option<String> {
			self.defaults.get(&Subkey.to_ascii_lowercase()).cloned()
		}

		fn hkcr_value(&self, Subkey: &str, Name: &str) -> Option<String> {
			self.values.get(&(Subkey.to_ascii_lowercase(), Name.to_ascii_lowercase())).cloned()
		}

		fn user_progid(&self, _dotted_ext: &str) -> Option<String> {
			self.user_progid.clone()
		}

		fn assoc_handler(&self, _dotted_ext: &str) -> Option<String> {
			self.assoc_handler.clone()
		}
	}

	#[test]
	fn found_via_inproc_or_local_server() {

		let mut Reg = FakeReg::default();
		Reg.set_default(&format!(".pdf\\shellex\\{PREVIEW_HANDLER_IID}"), SAMPLE_CLSID);
		Reg.add_key(&format!("CLSID\\{SAMPLE_CLSID}\\InprocServer32"));
		Reg.assoc_handler = Some(SAMPLE_CLSID.into());
		let Expected = GUID::try_from("3A84F9C2-6164-485C-A7D9-4B27F8AC009E").unwrap();
		assert_eq!(lookup_handler_with("PDF", &Reg), HandlerLookup::Found(Expected));

		let mut Local = FakeReg::default();
		Local.set_default(".pdf", "PDFXEdit.PDF");
		Local.set_default(&format!("PDFXEdit.PDF\\shellex\\{PREVIEW_HANDLER_IID}"), SAMPLE_CLSID);
		Local.add_key(&format!("CLSID\\{SAMPLE_CLSID}\\LocalServer32"));
		Local.assoc_handler = Some(SAMPLE_CLSID.into());
		assert_eq!(lookup_handler_with("pdf", &Local), HandlerLookup::Found(Expected));

		let mut Wow64 = FakeReg::default();
		Wow64.set_default(&format!("SystemFileAssociations\\.pdf\\shellex\\{PREVIEW_HANDLER_IID}"), SAMPLE_CLSID);
		Wow64.add_key(&format!("WOW6432Node\\CLSID\\{SAMPLE_CLSID}\\InprocServer32"));
		Wow64.assoc_handler = Some(SAMPLE_CLSID.into());
		assert_eq!(lookup_handler_with("pdf", &Wow64), HandlerLookup::Found(Expected));

		let mut Packaged = FakeReg::default();
		Packaged.set_default(&format!(".pdf\\shellex\\{PREVIEW_HANDLER_IID}"), SAMPLE_CLSID);
		Packaged.add_key(&format!("PackagedCom\\ClassIndex\\{SAMPLE_CLSID}"));
		Packaged.assoc_handler = Some(SAMPLE_CLSID.into());
		assert_eq!(lookup_handler_with("pdf", &Packaged), HandlerLookup::Found(Expected));

	}

	#[test]
	fn a_valid_handler_only_the_walk_reaches_is_not_used() {

		let mut Reg = FakeReg::default();
		Reg.set_default(".avi", "WMP11.AssocFile.AVI");
		Reg.set_value(".avi", "PerceivedType", "video");
		Reg.set_default(&format!("WMP11.AssocFile.AVI\\shellex\\{PREVIEW_HANDLER_IID}"), SAMPLE_CLSID);
		Reg.add_key(&format!("CLSID\\{SAMPLE_CLSID}\\InprocServer32"));
		assert_eq!(lookup_handler_with("avi", &Reg), HandlerLookup::None);
		Reg.set_default(&format!("SystemFileAssociations\\video\\shellex\\{PREVIEW_HANDLER_IID}"), SAMPLE_CLSID);
		assert_eq!(lookup_handler_with("avi", &Reg), HandlerLookup::None);

	}

	#[test]
	fn no_handler_key_anywhere_is_not_an_error() {

		let mut Reg = FakeReg::default();
		Reg.set_default(".xyz", "XyzApp.File");
		Reg.set_value(".xyz", "PerceivedType", "document");
		assert_eq!(lookup_handler_with("xyz", &Reg), HandlerLookup::None);

	}

	#[test]
	fn empty_or_unset_shellex_key_reports_empty_key() {

		let mut Unset = FakeReg::default();
		Unset.add_key(&format!(".pdf\\shellex\\{PREVIEW_HANDLER_IID}"));
		assert_eq!(lookup_handler_with("pdf", &Unset), HandlerLookup::EmptyKey { ext: "pdf".into() });

		let mut Empty = FakeReg::default();
		Empty.set_default(&format!(".pdf\\shellex\\{PREVIEW_HANDLER_IID}"), "   ");
		assert_eq!(lookup_handler_with("pdf", &Empty), HandlerLookup::EmptyKey { ext: "pdf".into() });

		let mut ViaProgid = FakeReg::default();
		ViaProgid.user_progid = Some("PDFXEdit.PDF".into());
		ViaProgid.set_default(&format!("PDFXEdit.PDF\\shellex\\{PREVIEW_HANDLER_IID}"), "");
		assert_eq!(lookup_handler_with("pdf", &ViaProgid), HandlerLookup::EmptyKey { ext: "pdf".into() });

	}

	#[test]
	fn clsid_without_server_registration_reports_unregistered() {

		let mut MissingClsid = FakeReg::default();
		MissingClsid.set_default(&format!(".pdf\\shellex\\{PREVIEW_HANDLER_IID}"), SAMPLE_CLSID);
		assert_eq!(
			lookup_handler_with("pdf", &MissingClsid),
			HandlerLookup::Unregistered { ext: "pdf".into(), clsid: SAMPLE_CLSID.into() }
		);

		let mut ClsidOnly = FakeReg::default();
		ClsidOnly.assoc_handler = Some(SAMPLE_CLSID.into());
		ClsidOnly.add_key(&format!("CLSID\\{SAMPLE_CLSID}"));
		let Expected = GUID::try_from("3A84F9C2-6164-485C-A7D9-4B27F8AC009E").unwrap();
		assert_eq!(lookup_handler_with("pdf", &ClsidOnly), HandlerLookup::Found(Expected));

	}

	#[test]
	fn malformed_clsid_string_reports_unregistered() {

		let mut Reg = FakeReg::default();
		Reg.set_default(&format!(".pdf\\shellex\\{PREVIEW_HANDLER_IID}"), "not-a-guid");
		assert_eq!(
			lookup_handler_with("pdf", &Reg),
			HandlerLookup::Unregistered { ext: "pdf".into(), clsid: "not-a-guid".into() }
		);

		let mut HalfBraced = FakeReg::default();
		HalfBraced.assoc_handler = Some("{3A84F9C2-6164-485C-A7D9-4B27F8AC009E".into());
		assert_eq!(
			lookup_handler_with("pdf", &HalfBraced),
			HandlerLookup::Unregistered { ext: "pdf".into(), clsid: "{3A84F9C2-6164-485C-A7D9-4B27F8AC009E".into() }
		);

	}
}

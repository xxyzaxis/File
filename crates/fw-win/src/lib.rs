pub mod accent;
pub mod activate;
pub mod appvolume;
pub mod tr;
pub mod userenv;
pub mod apppkg;
pub mod apps;
pub mod package;
pub mod autoplay;
pub mod datefmt;
pub mod folder_procs;
pub mod helper;
pub mod share;
pub mod apps_direct;
pub mod bench;
pub mod cert;
pub mod clipboard;
pub mod cliphist;
pub mod collate;
pub mod vfiles;
pub mod complete;
pub mod ctxmenu;
pub mod cursor_blur;
pub mod extpin;
pub mod memory;
pub mod menu_theme;
pub mod default_fm;
pub mod default_fm_undo;
pub mod desktop;
pub mod design;
pub mod psd_thumb;
pub mod dc_thumb;
pub mod embedded_thumb;
pub mod dialog_reg;
pub mod dialogs;
pub mod smart_app_control;
pub mod diskusage;
pub mod duplicates;
pub mod elf;
pub mod dnd;
pub mod lockers;
pub mod dock;
mod desktop_peek;
pub mod docs;
pub mod drives;
pub mod encoding;
#[cfg(windows)]
pub mod emoji;
pub mod engine_guard;
pub mod fastcopy;
pub mod fastdelete;
pub mod fastrecycle;
pub mod fileops;
pub mod foldersize;
pub mod everything;
pub mod sysparams;
pub mod overlays;
pub mod press_activate;
pub mod syncroots;
pub mod syncstatus;
pub mod git;
pub mod grant_access;
pub mod git_program;
pub mod wt_profiles;
pub use fw_glass as glass;
pub mod hotkey;
pub mod hash;
pub mod indexer;
pub mod inputlang;
pub mod known;
pub mod libraries;
pub mod ftp;
pub mod remote;
pub mod sftp;
pub mod keys;
pub mod explorer_catch;
pub mod look;
pub mod listing;
pub mod localized;
pub mod mft;
pub mod nameindex;
pub mod netprobe;
pub mod organize;
pub mod osver;
pub mod vblank;
pub mod pkgverbs;
pub mod portable;
pub mod neighbours;
pub mod openrules;
pub mod openwith;
pub mod ownfolder;
pub mod picker_uia;
pub mod taskbar_autohide;
pub mod taskbar_hide;
pub mod taskbar_pin;
pub mod taskbar_progress;
pub mod usn;
pub mod ethernet;
pub mod network;
pub mod pe;
pub mod security;
pub mod signature;
pub mod shell_switch;
pub mod plm;
pub mod desktop_colour;
pub mod statepipe;
pub mod compat;
pub mod folder_custom;
pub mod fp_guard;
pub mod fileactions;
pub mod fileinfo;
pub mod journal;
pub mod editors;
pub mod jumplist;
pub mod jumplists;
pub mod wsearch;
pub mod preview_host;
pub mod props;
pub mod protected;
pub mod propcols;
pub mod recycle;
pub mod recycle_settings;
pub mod search;
pub mod runcmd;
pub mod runfind;
pub mod settingscat;
pub mod stdhandles;
pub mod shell;
pub mod shellfolder;
pub mod sysstatus;
pub mod junction;
pub mod shortcut;
pub mod internet_shortcut;
pub mod app_icon;
pub mod convert;
pub mod convert_audio;
pub mod convert_video;
pub mod convert_documents;
pub mod device_eject;
pub mod scrollbars;
pub mod sendto;
pub mod startup;
pub mod single_instance;
pub mod snip;
pub mod ocr;
pub mod handover;
pub mod shell_window;
pub mod shellhost;
pub mod sta;
pub mod stayup;
pub mod switcher;
pub mod holders;
pub mod removal;
pub mod pane_picture;
pub mod rotate;
pub mod thumb_disk;
mod thumb_limit;
pub mod thumbs;
pub mod tray;
pub mod tray_wire;
pub mod trayhost;
pub mod watch;
pub mod weather;
pub mod weather_location;
pub mod window;
pub mod winkey;
pub mod volume;
pub mod tasklist;
pub mod sound;
pub mod toast_post;
pub mod toasts;
pub mod tree_watch;
pub mod ui_watch;
pub mod wide;
pub mod workfit;

#[cfg(test)]
pub(crate) static TEST_QUIET: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub use drives::{Drive, DriveKind, list_drives};
pub use known::{KnownFolder, known_folders};
pub use listing::{ListError, has_subfolder, list_dir, stat_entry};

pub fn explorer_age_ms() -> Option<u64> {

	use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
	let Live = fw_shellguard::win::tbwin::list_taskbar_windows().ok()?;
	let Start = Live.iter().find(|W| W.class == fw_shellguard::tbmodel::PRIMARY && W.explorer && W.start != 0)?.start;
	let Now = unsafe { GetSystemTimePreciseAsFileTime() };
	let Now = ((Now.dwHighDateTime as u64) << 32) | Now.dwLowDateTime as u64;
	Some(Now.saturating_sub(Start) / 10_000)

}

pub fn process_age_ms() -> u64 {

	use windows::Win32::Foundation::FILETIME;
	use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
	use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
	let (mut Created, mut A, mut B, mut C) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
	unsafe {
		if GetProcessTimes(GetCurrentProcess(), &mut Created, &mut A, &mut B, &mut C).is_err() {
			return 0;
		}
		let Now = GetSystemTimePreciseAsFileTime();
		let T = |F: FILETIME| ((F.dwHighDateTime as u64) << 32) | F.dwLowDateTime as u64;
		T(Now).saturating_sub(T(Created)) / 10_000
	}

}

pub(crate) unsafe fn load_system_dll(Name: windows::core::PCWSTR) -> windows::core::Result<windows::Win32::Foundation::HMODULE> {

	use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
	unsafe { LoadLibraryExW(Name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }

}

#[cfg(test)]
mod tests {
	#[test]
	fn windows_own_dlls_load_and_their_calls_are_found() {

		use windows::Win32::System::LibraryLoader::GetProcAddress;
		use windows::core::{s, w};
		unsafe {
			let Mpr = super::load_system_dll(w!("mpr.dll")).unwrap();
			assert!(GetProcAddress(Mpr, s!("WNetRestoreSingleConnectionW")).is_some());
			let Power = super::load_system_dll(w!("powrprof.dll")).unwrap();
			assert!(GetProcAddress(Power, s!("PowerGetEffectiveOverlayScheme")).is_some());
			assert!(super::load_system_dll(w!("fw-no-such-library.dll")).is_err());
		}

	}
}

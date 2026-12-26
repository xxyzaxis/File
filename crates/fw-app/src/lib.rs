#[cfg(target_os = "linux")]
extern crate fw_linux as fw_win;
pub(crate) use fw_i18n::t;
#[cfg(target_os = "linux")]
#[path = "shell/desktop/typeahead.rs"]
pub mod desktop_typeahead;
#[cfg(target_os = "linux")]
mod linux_stubs;
#[cfg(target_os = "linux")]
mod xwayland;
#[cfg(target_os = "linux")]
pub use linux_stubs::{dock, shell, video_thumb};
#[cfg(target_os = "linux")]
pub(crate) use linux_stubs::{
	admin_helper, convert_video_helper, cursor_blur, desktop_page, dock_page, fast_start, glass,
	glass_watch, gpui_platform_windows, installer, picker, seer, shell_view, shellless, snip,
	taskbar_preview, update_splash, video_thumb_helper,
};

mod actions;
#[cfg(windows)]
mod admin_helper;
mod torrent_choice;
mod state_api;
mod convert_audio;
mod convert_cli;
mod convert_defaults;
mod convert_ring;
mod convert_table;
mod convert_video;
#[cfg(windows)]
mod convert_video_helper;
#[cfg(windows)]
mod cursor_blur;
mod convert_documents;
mod aliases;
mod app_icon;
mod background;
mod cut_marks;
pub mod bench;
mod bench_view;
#[cfg(windows)]
mod fast_start;
mod brand;
mod ui_font;
mod settings_bundle;
mod settings_transfer;
mod ferry;
mod addon_look;
mod addons;
mod addons_page;
mod hyperdownload;
#[cfg(windows)]
mod hyperdrive;
mod hd_history;
mod downloads_view;
mod archive_dialog;
mod archive_collision;
mod new_folders;
mod tc_confirm;
mod archive_view;
mod bookmarks;
mod bulk_rename;
mod calc;
mod command_palette;
mod conflict_dialog;
mod ctx_menu;
mod nav_anim;
mod disk_dupes;
mod disk_usage;
#[cfg(windows)]
pub mod dock;
#[cfg(windows)]
mod desktop_page;
#[cfg(windows)]
mod dock_page;
mod fluent_menu;
mod flyout;
#[cfg(windows)]
mod glass;
#[cfg(windows)]
mod clip_panel;
#[cfg(any(windows, test))]
mod emoji_panel;
#[cfg(windows)]
mod glass_watch;
mod liquid;
mod layout_panel;
mod git_ui;
mod prompt;
mod text_menu;
mod hover_tip;
mod prop_chooser;
mod hash_panel;
mod i18n;
#[cfg(test)]
pub(crate) use fw_i18n::i18n_en;
mod folder_history;
mod folder_view;
mod icons;
mod icon_theme;
mod keymap_editor;
mod last_window;
mod launch_prefetch;
mod logfile;
mod layouts;
pub mod look;
mod image_cache;
mod flip_tiles;
mod projects;
mod sound_helper;
mod sound_tiles;
mod sound_waves;
#[cfg(windows)]
pub mod video_thumb;
#[cfg(windows)]
mod video_thumb_helper;
#[cfg(windows)]
mod installer;
mod open_rules_page;
mod ops;
mod multi_rename;
mod organizer;
#[cfg(windows)]
mod picker;
mod nav_touch;
mod ui_stall;
mod network_menu;
mod settings_find;
mod places;
mod restart_windows;
mod settings;
mod sidebar_groups;
#[cfg(windows)]
mod shellless;
#[cfg(windows)]
pub mod shell;
#[cfg(windows)]
mod snip;
mod ftp_ask;
mod sftp_ask;
#[cfg(windows)]
mod shell_view;
mod shell_address;
mod select_box;
mod seasonal;
mod settings_nav;
mod settings_cards;
mod settings_changed;
mod settings_overview;
mod settings_related;
mod settings_reset;
mod settings_risky;
mod settings_search;
mod settings_spec;
mod spring_load;
mod suggest;
mod notices;
mod settings_view;
mod share;
#[cfg(windows)]
mod taskbar_pin;
#[cfg(windows)]
mod taskbar_preview;
#[cfg(windows)]
mod update_splash;
mod shelf_view;
mod status_center;
mod stopped_drives;
mod usb_hotkey;
mod transfer_view;
mod tags;
mod undo;
mod preview;
mod preview_trace;
mod program_launch;
mod properties_view;
mod quick_commands;
mod quick_jump;
mod quick_search;
mod quicklook;
mod recent_tab_list;
mod glass_preset;
mod run_mode;
#[cfg(windows)]
mod seer;
mod run_names;
mod settings_rows;
mod search_kinds;
mod search_pipe;
mod hotkey_field;
mod recycle_groups;
mod recycle_settings_view;
mod recycle_text;
mod recycle_view;
mod rtl;
mod whats_new;
pub(crate) mod toolbar_layout;
mod theme;
mod themes;
mod theme_bundle;
mod themes_market;
mod thumb_cache;
mod workspace;

use crate::settings::SettingsExt as _;
use std::path::PathBuf;

use gpui::*;
use fw_core::Location;

use crate::workspace::Workspace;

fn restored_bounds(Cx: &App) -> Option<(WindowBounds, Option<DisplayId>)> {

	let Prefs = Cx.global::<settings::Settings>();
	saved_bounds(Prefs.window?, Prefs.window_display.as_ref(), Cx)

}

fn saved_bounds(Values: [f32; 5], Display: Option<&(String, [f32; 2])>, Cx: &App) -> Option<(WindowBounds, Option<DisplayId>)> {

	let [X, Y, W, h, Max] = Values;
	if !Values.iter().all(|V| V.is_finite()) || W < 500. || h < 350. {
		return None;
	}
	let mut B = Bounds::new(point(px(X), px(Y)), size(px(W), px(h)));
	let Display = if let Some((Key, [Dx, Dy])) = Display {
		let Saved = Cx.displays().into_iter().find(|D| D.uuid().is_ok_and(|Id| Id.to_string() == *Key));
		if let Some(D) = Saved.as_ref().cloned().or_else(|| Cx.primary_display()) {
			let Origin = Saved.filter(|_| Dx.is_finite() && Dy.is_finite())
				.map(|D| D.bounds().origin + point(px(*Dx), px(*Dy)));
			B = fit_window_bounds(B.size, Origin, D.visible_bounds());
			Some(D.id())
		} else {
			None
		}
	} else {
		B = on_primary(B.size, Cx);
		None
	};
	Some((if Max > 0.5 { WindowBounds::Maximized(B) } else { WindowBounds::Windowed(B) }, Display))

}

fn on_primary(Want: Size<Pixels>, Cx: &App) -> Bounds<Pixels> {
	match Cx.primary_display() {
		Some(D) => fit_window_bounds(Want, None, D.visible_bounds()),
		None => Bounds::centered(None, Want, Cx),
	}
}

fn like_open_window(Cx: &mut App) -> Option<(WindowBounds, Option<DisplayId>)> {

	let Mains = workspace::main_windows(Cx);
	let From = Cx.active_window().filter(|W| Mains.iter().any(|M| M.window_id() == W.window_id())).or_else(|| Mains.last().copied())?;
	let (Bounds, Display) = From.update(Cx, |_, Window, Cx| (Window.window_bounds(), Window.display(Cx))).ok()?;
	let Area = Display.as_ref().map(|D| D.visible_bounds());
	Some((next_window_bounds(Bounds, Area), Display.map(|D| D.id())))

}

fn next_window_bounds(Of: WindowBounds, Area: Option<Bounds<Pixels>>) -> WindowBounds {

	let Step = |B: Bounds<Pixels>| {
		let Next = Bounds::new(B.origin + point(px(32.0f32), px(32.0f32)), B.size);
		match Area {
			Some(A) if Next.origin.x + Next.size.width > A.origin.x + A.size.width || Next.origin.y + Next.size.height > A.origin.y + A.size.height => {
				fit_window_bounds(B.size, Some(A.origin), A)
			}
			_ => Next,
		}
	};
	match Of {
		WindowBounds::Maximized(B) => WindowBounds::Maximized(Step(B)),
		WindowBounds::Windowed(B) | WindowBounds::Fullscreen(B) => WindowBounds::Windowed(Step(B)),
	}

}

fn fit_window_bounds(Size: Size<Pixels>, Origin: Option<Point<Pixels>>, Area: Bounds<Pixels>) -> Bounds<Pixels> {

	let Size = gpui::size(Size.width.min(Area.size.width), Size.height.min(Area.size.height));
	let Center = Area.center() - point(Size.width / 2., Size.height / 2.);
	let Origin = Origin.filter(|&P| Area.contains(&Bounds::new(P, Size).center())).unwrap_or(Center);
	Bounds::new(Origin, Size)

}

#[cfg(test)]
mod placement_tests {
	use super::{fit_window_bounds, next_window_bounds};
	use gpui::{Bounds, WindowBounds, point, px, size};

	#[test]
	fn a_new_window_takes_the_open_ones_state_one_step_down() {

		let Area = Bounds::new(point(px(1920.), px(0.)), size(px(1920.), px(1040.)));
		let B = Bounds::new(point(px(2000.), px(100.)), size(px(1000.), px(700.)));
		let Stepped = Bounds::new(point(px(2032.), px(132.)), B.size);
		assert_eq!(next_window_bounds(WindowBounds::Maximized(B), Some(Area)), WindowBounds::Maximized(Stepped));
		assert_eq!(next_window_bounds(WindowBounds::Windowed(B), Some(Area)), WindowBounds::Windowed(Stepped));
		let Low = Bounds::new(point(px(2800.), px(330.)), B.size);
		assert_eq!(next_window_bounds(WindowBounds::Windowed(Low), Some(Area)), WindowBounds::Windowed(Bounds::new(Area.origin, B.size)));

	}

	#[test]
	fn restores_negative_coordinates_and_centers_on_the_fallback_screen() {

		let Secondary = Bounds::new(point(px(-1920.), px(0.)), size(px(1920.), px(1040.)));
		let Original = Bounds::new(point(px(-1750.), px(40.)), size(px(1000.), px(700.)));
		assert_eq!(fit_window_bounds(Original.size, Some(Original.origin), Secondary), Original);
		let Primary = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(720.)));
		let Centered = fit_window_bounds(Original.size, None, Primary);
		assert_eq!(Centered.center(), Primary.center());
		assert_eq!(Centered.size, Original.size);

	}
}

pub(crate) fn install_panic_log() {

	let Prev = std::panic::take_hook();
	std::panic::set_hook(Box::new(move |Info| {
		fw_win::handover::trace("panic (see crash.log)");
		if let Some(Dir) = crate::settings::app_dir() {
			let _ = std::fs::create_dir_all(&Dir);
			let Bt = std::backtrace::Backtrace::force_capture();
			let Line = format!(
				"[{}] {Info}\n{Bt}\n\n",
				chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
			);
			use std::io::Write;
			if let Ok(mut F) = std::fs::OpenOptions::new().create(true).append(true).open(Dir.join("crash.log")) {
				let _ = F.write_all(Line.as_bytes());
			}
		}
		shell::exits::on_panic(Info);
		fw_win::desktop::explorer_icons::show_back_now();
		Prev(Info);
	}));

}

pub static DEFAULT_FM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static FILE_DIALOGS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DialogReg {
	Follow,
	Enable,
}

pub(crate) fn set_file_dialogs(On: bool) -> anyhow::Result<()> {

	let r = if On { dialog_registration(DialogReg::Enable).map(|_| ()) } else { fw_win::dialog_reg::disable(fw_win::dialog_reg::CLASSES) };
	if r.is_ok() {
		mark_file_dialogs_off(!On);
	}
	r

}

fn file_dialogs_off_mark() -> Option<std::path::PathBuf> {
	settings::path().and_then(|P| P.parent().map(|Dir| Dir.join("open-save-off")))
}

pub(crate) fn mark_file_dialogs_off(Off: bool) {

	let Some(Mark) = file_dialogs_off_mark() else { return };
	if Off {
		let _ = std::fs::write(&Mark, b"");
	} else {
		let _ = std::fs::remove_file(&Mark);
	}

}

#[cfg(windows)]
pub(crate) fn file_dialogs_turned_off_by_hand() -> bool {
	file_dialogs_off_mark().is_some_and(|Mark| Mark.exists())
}

pub(crate) fn dialog_registration(Mode: DialogReg) -> anyhow::Result<bool> {

	use fw_win::dialog_reg as reg;
	let Root = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or_else(|| anyhow::anyhow!("no LOCALAPPDATA"))?).join("foldwick").join("dialog");
	if Mode == DialogReg::Follow && !Root.exists() && !reg::any_ours(reg::CLASSES) {
		return Ok(false);
	}
	let _ = std::fs::create_dir_all(&Root);
	let _lock = FileLock::take(&Root.join(".lock"));
	let Dll = if Mode == DialogReg::Enable || reg::any_ours(reg::CLASSES) { dialog_copy(&Root) } else { None };
	let mut Changed = match (Mode, &Dll) {
		(DialogReg::Enable, Some(Dll)) => {
			reg::enable(Dll, reg::CLASSES)?;
			true
		}
		(DialogReg::Enable, None) => anyhow::bail!("{} could not be copied from next to foldwick.exe", reg::DLL_NAME),
		(DialogReg::Follow, Some(Dll)) => reg::point_to(Dll, reg::CLASSES),
		(DialogReg::Follow, None) => false,
	};
	if reg::drop_dangling(reg::CLASSES) {
		log::warn!("file dialogs: the registered DLL is gone; Windows' own dialog is back");
		Changed = true;
	}
	let mut Keep: Vec<PathBuf> = reg::registered_paths(reg::CLASSES).iter().filter_map(|P| std::path::Path::new(P).parent().map(PathBuf::from)).collect();
	Keep.extend(Dll.as_deref().and_then(|D| std::path::Path::new(D).parent().map(PathBuf::from)));
	delete_old_copies(&Root, &Keep);
	Ok(Changed)

}

fn delete_old_copies(Root: &std::path::Path, Keep: &[PathBuf]) {

	let Same = |A: &std::path::Path, B: &std::path::Path| A.to_string_lossy().eq_ignore_ascii_case(&B.to_string_lossy());
	let Ok(Rd) = std::fs::read_dir(Root) else { return };
	for E in Rd.flatten() {
		let P = E.path();
		if !P.is_dir() || Keep.iter().any(|K| Same(K, &P)) {
			continue;
		}
		let Lib = P.join(fw_win::dialog_reg::DLL_NAME);
		if std::fs::remove_file(&Lib).is_ok() || !Lib.exists() {
			let _ = std::fs::remove_dir_all(&P);
		}
	}

}

#[cfg(all(test, windows))]
mod dialog_copy_tests {
	use std::os::windows::fs::OpenOptionsExt as _;

	#[test]
	fn the_registered_copy_and_loaded_copies_survive_the_clean_up() {

		let Root = std::env::temp_dir().join(format!("fw-dlgcopies-{}", std::process::id()));
		let Make = |Name: &str| {
			let D = Root.join(Name);
			std::fs::create_dir_all(&D).unwrap();
			std::fs::write(D.join(fw_win::dialog_reg::DLL_NAME), b"x").unwrap();
			std::fs::write(D.join("foldwick-exe.txt"), b"x").unwrap();
			D
		};
		let (Registered, Old, Loaded) = (Make("0.8.6-a"), Make("0.8.5-b"), Make("0.8.4-c"));
		std::fs::write(Root.join(".lock"), b"").unwrap();
		let Held = std::fs::OpenOptions::new().read(true).share_mode(1).open(Loaded.join(fw_win::dialog_reg::DLL_NAME)).unwrap();
		let Upper = std::path::PathBuf::from(Registered.to_string_lossy().to_uppercase());
		super::delete_old_copies(&Root, &[Upper]);
		assert!(Registered.join(fw_win::dialog_reg::DLL_NAME).exists(), "the registered copy was deleted");
		assert!(!Old.exists());
		assert!(Loaded.join(fw_win::dialog_reg::DLL_NAME).exists() && Loaded.join("foldwick-exe.txt").exists());
		assert!(Root.join(".lock").exists());
		drop(Held);
		let _ = std::fs::remove_dir_all(&Root);

	}

	#[test]
	fn updating_the_stable_dialog_copy_retires_a_loaded_dll() {

		let Root = std::env::temp_dir().join(format!("fw-dlgstable-{}", std::process::id()));
		let SrcDir = std::env::temp_dir().join(format!("fw-dlgsrc-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let _ = std::fs::remove_dir_all(&SrcDir);
		std::fs::create_dir_all(&SrcDir).unwrap();
		let Src = SrcDir.join(fw_win::dialog_reg::DLL_NAME);

		std::fs::write(&Src, b"old-dll").unwrap();
		let First = super::stage_dialog_dll(&Root, &Src, r"C:\fw-1\foldwick.exe").unwrap();
		let Stable = Root.join(fw_win::dialog_reg::DLL_NAME);
		assert_eq!(std::path::PathBuf::from(&First), Stable);
		assert_eq!(std::fs::read(&Stable).unwrap(), b"old-dll");
		assert_eq!(std::fs::read_to_string(Root.join("foldwick-exe.txt")).unwrap(), r"C:\fw-1\foldwick.exe");

		let Held = std::fs::OpenOptions::new().read(true).share_mode(1 | 4).open(&Stable).unwrap();

		std::fs::write(&Src, b"new-dll-v2").unwrap();
		let Second = super::stage_dialog_dll(&Root, &Src, r"C:\fw-2\foldwick.exe").unwrap();
		assert_eq!(Second, First);
		assert_eq!(std::fs::read(&Stable).unwrap(), b"new-dll-v2");
		assert_eq!(std::fs::read_to_string(Root.join("foldwick-exe.txt")).unwrap(), r"C:\fw-2\foldwick.exe");

		let Retired: Vec<_> = std::fs::read_dir(&Root).unwrap().flatten().map(|E| E.path()).filter(|P| P.is_dir()).collect();
		assert_eq!(Retired.len(), 1);
		assert_eq!(std::fs::read(Retired[0].join(fw_win::dialog_reg::DLL_NAME)).unwrap(), b"old-dll");
		assert_eq!(std::fs::read_to_string(Retired[0].join("foldwick-exe.txt")).unwrap(), r"C:\fw-1\foldwick.exe");

		let Third = super::stage_dialog_dll(&Root, &Src, r"C:\fw-2\foldwick.exe").unwrap();
		assert_eq!(Third, First);
		let RetiredAfter: Vec<_> = std::fs::read_dir(&Root).unwrap().flatten().map(|E| E.path()).filter(|P| P.is_dir()).collect();
		assert_eq!(RetiredAfter.len(), 1);

		drop(Held);
		super::delete_old_copies(&Root, &[Root.clone()]);
		assert!(!Retired[0].exists());
		assert_eq!(std::fs::read(&Stable).unwrap(), b"new-dll-v2");

		let _ = std::fs::remove_dir_all(&Root);
		let _ = std::fs::remove_dir_all(&SrcDir);

	}

	#[test]
	fn non_renamable_stable_dll_falls_back_to_versioned_copy() {

		let Root = std::env::temp_dir().join(format!("fw-dlgfallback-{}", std::process::id()));
		let SrcDir = std::env::temp_dir().join(format!("fw-dlgfallback-src-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		let _ = std::fs::remove_dir_all(&SrcDir);
		std::fs::create_dir_all(&SrcDir).unwrap();
		let Src = SrcDir.join(fw_win::dialog_reg::DLL_NAME);

		std::fs::write(&Src, b"old-dll").unwrap();
		let Stable = Root.join(fw_win::dialog_reg::DLL_NAME);
		assert!(super::stage_dialog_dll(&Root, &Src, r"C:\fw-1\foldwick.exe").is_some());

		let Held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&Stable).unwrap();
		std::fs::write(&Src, b"new-dll-v2").unwrap();
		let Fallback = std::path::PathBuf::from(super::stage_dialog_dll(&Root, &Src, r"C:\fw-2\foldwick.exe").unwrap());
		assert_ne!(Fallback, Stable);
		assert_eq!(std::fs::read(&Fallback).unwrap(), b"new-dll-v2");
		assert_eq!(std::fs::read_to_string(Fallback.with_file_name("foldwick-exe.txt")).unwrap(), r"C:\fw-2\foldwick.exe");

		drop(Held);
		let _ = std::fs::remove_dir_all(&Root);
		let _ = std::fs::remove_dir_all(&SrcDir);

	}
}

fn store_leaves_something() -> bool {

	let Helper = std::env::var_os("ProgramW6432")
		.or_else(|| std::env::var_os("ProgramFiles"))
		.is_some_and(|Pf| std::path::Path::new(&Pf).join(r"foldwick-helper\foldwick-elevated.exe").exists());
	let Autohide = crate::settings::path().and_then(|P| P.parent().map(|D| D.join(fw_win::taskbar_autohide::NOTE_FILE))).is_some_and(|N| N.exists());
	fw_win::default_fm::is_enabled(fw_win::default_fm::CLASSES)
		|| fw_win::dialog_reg::any_ours(fw_win::dialog_reg::CLASSES)
		|| fw_win::dialogs::starts_with_windows()
		|| Autohide
		|| Helper
		|| crate::addons::root().is_some_and(|r| r.exists())

}

fn dialog_copy(Root: &std::path::Path) -> Option<String> {

	let Exe = std::env::current_exe().ok()?;
	let Src = Exe.with_file_name(fw_win::dialog_reg::DLL_NAME);
	let ExeText = fw_win::package::launch_path(&Exe).display().to_string();
	stage_dialog_dll(Root, &Src, &ExeText)

}

fn files_identical(A: &std::path::Path, B: &std::path::Path) -> bool {

	let (Ok(Ma), Ok(Mb)) = (std::fs::metadata(A), std::fs::metadata(B)) else {
		return false;
	};
	Ma.len() == Mb.len() && matches!((std::fs::read(A), std::fs::read(B)), (Ok(ba), Ok(bb)) if ba == bb)

}

fn write_exe_sidecar(Path: &std::path::Path, ExeText: &str) {
	if std::fs::read_to_string(Path).ok().as_deref() != Some(ExeText) {
		let _ = std::fs::write(Path, ExeText);
	}
}

fn unique_retired_dir(Root: &std::path::Path, Len: u64, Stamp: u64) -> PathBuf {

	let Base = Root.join(format!("old-{Len:x}-{Stamp:x}"));
	if !Base.exists() {
		return Base;
	}
	for N in 1u32.. {
		let Candidate = Root.join(format!("old-{Len:x}-{Stamp:x}-{N}"));
		if !Candidate.exists() {
			return Candidate;
		}
	}
	Base

}

fn stage_versioned_dialog_dll(Root: &std::path::Path, Src: &std::path::Path, ExeText: &str, Len: u64, Stamp: u64) -> Option<String> {

	let Dir = Root.join(format!("{}-{Len:x}-{Stamp:x}", env!("CARGO_PKG_VERSION")));
	let Dst = Dir.join(fw_win::dialog_reg::DLL_NAME);
	if !Dst.exists() {
		std::fs::create_dir_all(&Dir).ok()?;
		grant_app_packages(&Dir);
		let Part = Dir.join("foldwick_dialog.dll.part");
		std::fs::copy(Src, &Part).ok()?;
		std::fs::rename(&Part, &Dst).ok()?;
	}
	write_exe_sidecar(&Dir.join("foldwick-exe.txt"), ExeText);
	Some(Dst.display().to_string())

}

fn stage_dialog_dll(Root: &std::path::Path, Src: &std::path::Path, ExeText: &str) -> Option<String> {

	let Meta = std::fs::metadata(Src).ok()?;
	let Stamp = Meta.modified().ok().and_then(|T| T.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |D| D.as_secs());
	let Dst = Root.join(fw_win::dialog_reg::DLL_NAME);
	let Sidecar = Root.join("foldwick-exe.txt");

	if !files_identical(Src, &Dst) {
		std::fs::create_dir_all(Root).ok()?;
		grant_app_packages(Root);
		let Part = Root.join("foldwick_dialog.dll.part");
		std::fs::copy(Src, &Part).ok()?;
		let mut MovedOld = None;
		if Dst.exists() {
			let OldMeta = std::fs::metadata(&Dst).ok();
			let OldLen = OldMeta.as_ref().map_or(0, std::fs::Metadata::len);
			let OldStamp = OldMeta.and_then(|M| M.modified().ok()).and_then(|T| T.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |D| D.as_secs());
			let Retired = unique_retired_dir(Root, OldLen, OldStamp);
			if std::fs::create_dir_all(&Retired).is_err() {
				let _ = std::fs::remove_file(&Part);
				return stage_versioned_dialog_dll(Root, Src, ExeText, Meta.len(), Stamp);
			}
			let RetiredSidecar = Retired.join("foldwick-exe.txt");
			if Sidecar.exists() {
				let _ = std::fs::copy(&Sidecar, &RetiredSidecar);
			} else {
				let _ = std::fs::write(&RetiredSidecar, ExeText);
			}
			let RetiredDll = Retired.join(fw_win::dialog_reg::DLL_NAME);
			if std::fs::rename(&Dst, &RetiredDll).is_err() {
				let _ = std::fs::remove_file(&Part);
				let _ = std::fs::remove_dir_all(&Retired);
				return stage_versioned_dialog_dll(Root, Src, ExeText, Meta.len(), Stamp);
			}
			MovedOld = Some((Retired, RetiredDll));
		}
		if std::fs::rename(&Part, &Dst).is_err() {
			let _ = std::fs::remove_file(&Part);
			if let Some((Retired, RetiredDll)) = MovedOld {
				let _ = std::fs::rename(&RetiredDll, &Dst);
				let _ = std::fs::remove_dir_all(&Retired);
			}
			return stage_versioned_dialog_dll(Root, Src, ExeText, Meta.len(), Stamp);
		}
	}
	write_exe_sidecar(&Sidecar, ExeText);
	Some(Dst.display().to_string())

}

struct FileLock(#[allow(dead_code)] Option<std::fs::File>);

impl FileLock {
	#[cfg(windows)]
	fn take(Path: &std::path::Path) -> FileLock {

		use std::os::windows::fs::OpenOptionsExt as _;
		for _ in 0..60 {
			if let Ok(F) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).share_mode(0).open(Path) {
				return FileLock(Some(F));
			}
			std::thread::sleep(std::time::Duration::from_millis(50));
		}
		FileLock(None)

	}

	#[cfg(not(windows))]
	fn take(_path: &std::path::Path) -> FileLock {
		FileLock(None)
	}
}

#[cfg(windows)]
fn grant_app_packages(Dir: &std::path::Path) {

	use std::os::windows::process::CommandExt;
	const CREATE_NO_WINDOW: u32 = 0x0800_0000;
	let _ = std::process::Command::new("icacls")
		.arg(Dir)
		.args(["/grant", "*S-1-15-2-1:(OI)(CI)(RX)", "*S-1-15-2-2:(OI)(CI)(RX)"])
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::null())
		.creation_flags(CREATE_NO_WINDOW)
		.status();

}

#[cfg(not(windows))]
fn grant_app_packages(_dir: &std::path::Path) {}

#[cfg(all(test, windows))]
mod grant_tests {
	#[test]
	fn app_packages_can_read_the_dialog_folder() {

		let Dir = std::env::temp_dir().join(format!("fw-grant-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		super::grant_app_packages(&Dir);
		let File = Dir.join("foldwick_dialog.dll");
		std::fs::write(&File, b"x").unwrap();
		let Saved = std::env::temp_dir().join(format!("fw-grant-{}.acl", std::process::id()));
		std::process::Command::new("icacls").arg(&File).arg("/save").arg(&Saved).output().unwrap();
		let Raw = std::fs::read(&Saved).unwrap();
		let Words: Vec<u16> = Raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
		let Sddl = String::from_utf16_lossy(&Words);
		let _ = std::fs::remove_file(&Saved);
		let _ = std::fs::remove_dir_all(&Dir);
		assert!(Sddl.contains("(A;ID;0x1200a9;;;AC)"), "{Sddl}");
		assert!(Sddl.contains("(A;ID;0x1200a9;;;S-1-15-2-2)"), "{Sddl}");

	}
}

pub fn open_main_window(
	Start: Option<Location>,
	Ipc: Option<futures::channel::mpsc::UnboundedReceiver<String>>,
	Bounds: Option<WindowBounds>,
	Cx: &mut App,
) {
	open_main_window_made(Start, Ipc, Bounds, Cx);
}

pub fn open_main_window_made(
	Start: Option<Location>,
	Ipc: Option<futures::channel::mpsc::UnboundedReceiver<String>>,
	Bounds: Option<WindowBounds>,
	Cx: &mut App,
) -> bool {

	let Made = open_main_window_handle(Start.into(), Ipc, Bounds, Cx).is_some();
	#[cfg(target_os = "linux")]
	let Made = Made || xwayland::switching();
	Made

}

pub(crate) fn open_saved_window(Saved: restart_windows::SavedWindow, Cx: &mut App) -> bool {
	open_main_window_handle(workspace::WindowStart::Saved(Saved), None, None, Cx).is_some()
}

pub fn open_main_window_in_front(Start: Option<Location>, Cx: &mut App) -> Option<fw_win::switcher::activate::Outcome> {
	open_main_window_in_front_at(Start, None, Cx)
}

pub fn open_main_window_in_front_at(
	Start: Option<Location>,
	Bounds: Option<WindowBounds>,
	Cx: &mut App,
) -> Option<fw_win::switcher::activate::Outcome> {
	open_main_window_in_front_with_start(Start.into(), Bounds, Cx)
}

fn open_main_window_in_front_with_start(
	Start: workspace::WindowStart,
	Bounds: Option<WindowBounds>,
	Cx: &mut App,
) -> Option<fw_win::switcher::activate::Outcome> {

	let (Handle, Ws) = open_main_window_handle(Start, None, Bounds, Cx)?;
	let Hwnd = Handle.update(Cx, |_, Window, _| look::window::hwnd_of(Window)).ok().filter(|h| *h != 0)?;
	let Outcome = fw_win::switcher::activate::activate(&mut fw_win::switcher::activate::Win32Ops, Hwnd);
	let _ = Handle.update(Cx, |_, Window, _| {
		let Ws = Ws.clone();
		Window.on_next_frame(move |Window, Cx| {
			let Hwnd = look::window::hwnd_of(Window);
			if Hwnd != 0 && !fw_win::window::is_foreground(Hwnd) && fw_win::window::app_in_front() {
				fw_win::switcher::activate::activate(&mut fw_win::switcher::activate::Win32Ops, Hwnd);
			}
			Ws.update(Cx, |Ws, Cx| Ws.focus_active(Window, Cx));
		});
	});
	Some(Outcome)

}

pub(crate) fn activate_main_services(Cx: &mut App) {

	if !background::try_activate_main_services() {
		return;
	}
	let s = Cx.global::<settings::Settings>().clone();
	log::info!("main services activated (catch_explorer_windows={})", s.catch_explorer_windows);
	background::sync_explorer_catch(s.catch_explorer_windows);
	if std::env::var_os("FOLDWICK_CONFIG_DIR").is_none() || std::env::var_os("FOLDWICK_STATE_API").is_some() {
		state_api::apply(s.state_api, Cx);
	}
	dock::control::start_if_wanted(&s);
	shell::keylayer::watch_main(Cx);
	organizer::init(Cx);
	ferry::init(Cx);
	Cx.background_spawn(async { crate::admin_helper::check_version() }).detach();
	#[cfg(windows)]
	Cx.background_spawn(async { ctx_menu::find_bridge() }).detach();

}

fn open_main_window_handle(
	Start: workspace::WindowStart,
	Ipc: Option<futures::channel::mpsc::UnboundedReceiver<String>>,
	Bounds: Option<WindowBounds>,
	Cx: &mut App,
) -> Option<(AnyWindowHandle, Entity<Workspace>)> {

	#[cfg(target_os = "linux")]
	if xwayland::switching() {
		return None;
	}
	#[cfg(target_os = "linux")]
	let Again = Ipc.is_none().then(|| (Start.clone(), Bounds));
	activate_main_services(Cx);
	#[cfg(windows)]
	if !background::side_process() && !background::one_shot() {
		hyperdrive::apply(Cx.global::<settings::Settings>().hyperdrive_enabled, Cx);
	}
	if !workspace::any_main_window(Cx) {
		installer::count_window_from_none(Cx);
	}
	let (Bounds, DisplayId) = match Bounds {
		Some(Bounds) => (Bounds, None),
		None => {
			let Own = match &Start {
				workspace::WindowStart::Saved(W) => W.bounds.and_then(|B| saved_bounds(B, W.display.as_ref(), Cx)),
				_ => None,
			};
			let Placed = Own.or_else(|| if workspace::any_main_window(Cx) { like_open_window(Cx) } else { restored_bounds(Cx) });
			Placed.unwrap_or_else(|| (WindowBounds::Windowed(on_primary(size(px(1280.), px(800.)), Cx)), None))
		}
	};
	let Options = gpui::WindowOptions {
		window_bounds: Some(Bounds),
		display_id: DisplayId,
		window_min_size: Some(size(px(MAIN_WINDOW_MIN_SIZE.0), px(MAIN_WINDOW_MIN_SIZE.1))),
		window_background: crate::theme::window_material(WindowBackgroundAppearance::MicaBackdrop),
		#[cfg(target_os = "linux")]
		app_id: Some(installer::window_app_id().into()),
		..fw_ui::title_bar::window_options()
	};
	match fw_ui::root::open(Options, Cx, move |Window, Cx| Cx.new(|Cx| Workspace::new(Start, Ipc, Window, Cx))) {
		Ok((Handle, Ws)) => {
			whats_new::offer(Cx);
			app_icon::on_window_opened(Cx);
			Some((Handle, Ws))
		}
		Err(E) => {
			log::error!("open window: {E:#}");
			fw_win::handover::trace("open window: failed");
			#[cfg(target_os = "linux")]
			if let Some((Start, Bounds)) = Again {
				xwayland::open_on_x11(Start, Bounds, Cx);
			}
			None
		}
	}

}

#[cfg(target_os = "windows")]
const MAIN_WINDOW_MIN_SIZE: (f32, f32) = (320., 240.);

#[cfg(not(target_os = "windows"))]
const MAIN_WINDOW_MIN_SIZE: (f32, f32) = (720., 420.);

#[cfg(all(test, target_os = "windows"))]
mod main_window_min_size_tests {
	use super::MAIN_WINDOW_MIN_SIZE;

	#[test]
	fn narrow_columns_and_half_height_zones_fit_at_both_monitor_scales() {

		let (MinimumWidth, MinimumHeight) = MAIN_WINDOW_MIN_SIZE;
		assert!(MinimumWidth <= 330.);
		for (WidthPx, HeightPx, DpiScale) in [(3200., 1840., 2.), (1920., 980., 1.25)] {
			assert!(MinimumWidth * DpiScale <= WidthPx / 4.);
			assert!(MinimumHeight * DpiScale <= HeightPx / 2.);
		}

	}
}

pub(crate) fn quit_when_idle(Cx: &mut App) {

	let Running = |Cx: &App| Cx.try_global::<status_center::OpsGlobal>().map_or(0, |G| G.0.read(Cx).running()) + quick_search::launching();
	if Running(Cx) == 0 {
		save_and_quit(Cx);
		return;
	}
	Cx.spawn(async move |Cx| loop {
		Cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
		let Done = Cx.update(|Cx| {
			if workspace::any_main_window(Cx) {
				return Some(false);
			}
			(Running(Cx) == 0).then_some(true)
		});
		match Done {
			Some(true) => {
				Cx.update(save_and_quit);
				break;
			}
			Some(false) => break,
			None => {}
		}
	})
	.detach();

}

fn save_and_quit(Cx: &mut App) {

	#[cfg(windows)]
	if hyperdrive::mount::defer(hyperdrive::mount::End::Idle, Cx) { return; }
	if !fw_win::handover::GATE.try_leave() {
		fw_win::handover::trace("quit: held back, a request is in flight");
		return;
	}
	fw_win::handover::trace("quit: leaving, requests are refused from now on");
	workspace::hide_all_windows(Cx);
	Cx.global::<settings::Settings>().clone().save();
	let (Tx, Rx) = std::sync::mpsc::channel();
	let LookLeaves = !background::one_shot() && !look::config::LookSettings::load().stays_alone();
	std::thread::spawn(move || {
		if LookLeaves {
			fw_win::single_instance::send_to(&look::ipc::app_name(), &look::ipc::Msg::Quit.encode());
		}
		fw_win::indexer::stop();
		let _ = Tx.send(());
	});
	let Stopped = Rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok();
	fw_win::handover::trace(&format!("quit: index stopped {}, ending", if Stopped { "in time" } else { "late (2 s limit)" }));
	Cx.quit();

}

pub(crate) fn log_drive_holders(Letter: char) {
	let _ = std::thread::Builder::new().name("drive-holders".into()).spawn(move || {
		let Held = fw_win::holders::own_handles_on(Letter);
		if Held.is_empty() {
			log::warn!("{Letter}: none of foldwick's own processes holds a file open on it: another program does");
		}
		for Line in Held {
			log::warn!("{Letter}: held open by {Line}");
		}
	});
}

pub(crate) fn restart(Cx: &mut App) {

	#[cfg(windows)]
	if hyperdrive::mount::defer(hyperdrive::mount::End::Restart, Cx) { return; }
	let Ok(Me) = std::env::current_exe() else { return };
	let Pid = std::process::id().to_string();
	std::thread::spawn(move || {
		fw_win::single_instance::send_to(&look::ipc::app_name(), &look::ipc::Msg::Quit.encode());
		dock::control::stop_for_update();
		let Dir = std::env::temp_dir();
		if let Err(E) = std::process::Command::new(&Me).env("FOLDWICK_AFTER_EXIT", &Pid).current_dir(Dir).spawn() {
			log::warn!("restart: the new foldwick did not start: {E}");
		}
	});
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(std::time::Duration::from_millis(600)).await;
		Cx.update(|Cx| {
			fw_win::handover::GATE.leave_now();
			workspace::save_all_sessions(Cx);
			restart_windows::remember(Cx);
			save_and_quit(Cx)
		});
	})
	.detach();

}

fn wait_for_the_old_one() {

	let Some(Pid) = std::env::var("FOLDWICK_AFTER_EXIT").ok().and_then(|P| P.trim().parse::<u32>().ok()) else { return };
	unsafe { std::env::remove_var("FOLDWICK_AFTER_EXIT") };
	#[cfg(windows)]
	{
		use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
		unsafe {
			if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, Pid) {
				let _ = WaitForSingleObject(h, 10_000);
				let _ = windows::Win32::Foundation::CloseHandle(h);
			}
		}
	}
	#[cfg(not(windows))]
	{
		let _ = Pid;
		std::thread::sleep(std::time::Duration::from_millis(400));
	}

}

fn plain_folder_launch(Args: &[String]) -> Option<String> {

	let [Arg] = Args else { return None };
	let Path = Arg.trim().trim_matches('"');
	let B = Path.as_bytes();
	let InFull = (B.len() >= 3 && B[0].is_ascii_alphabetic() && B[1] == b':' && (B[2] == b'\\' || B[2] == b'/')) || Path.starts_with(r"\\");
	let Device = Path.starts_with(r"\\?\") || Path.starts_with(r"\\.\");
	(InFull && !Device).then(|| Path.to_string())

}

fn launch_arg_path(Arg: &str, Cwd: Option<&std::path::Path>) -> String {

	if Arg.is_empty() || Arg.contains(':') || Arg.starts_with('/') || Arg.starts_with('\\') || Arg.starts_with('-') || !std::path::Path::new(Arg).is_relative() {
		return Arg.to_string();
	}
	let Some(Cwd) = Cwd else { return Arg.to_string() };
	let mut Full = Cwd.to_path_buf();
	for Part in std::path::Path::new(Arg).components() {
		match Part {
			std::path::Component::CurDir => {}
			std::path::Component::ParentDir => {
				let _ = Full.pop();
			}
			std::path::Component::Normal(Name) => Full.push(Name),
			_ => return Arg.to_string(),
		}
	}
	Full.to_string_lossy().into_owned()

}

fn full_launch_path(Arg: &str) -> String {
	in_own_names(launch_arg_path(Arg, std::env::current_dir().ok().as_deref()))
}

fn in_own_names(Path: String) -> String {

	let B = Path.as_bytes();
	let Full = Path.starts_with(r"\\") || (B.len() > 2 && B[0].is_ascii_alphabetic() && B[1] == b':');
	if !Full || !Path.contains('~') {
		return Path;
	}
	let (Tx, Rx) = std::sync::mpsc::channel();
	let Short = PathBuf::from(&Path);
	std::thread::spawn(move || {
		let _ = Tx.send(fw_win::wide::long_names(&[Short]).remove(0));
	});
	match Rx.recv_timeout(std::time::Duration::from_secs(2)) {
		Ok(Long) => Long.to_string_lossy().into_owned(),
		Err(_) => Path,
	}

}

#[cfg(all(test, windows))]
mod own_names_tests {
	use super::in_own_names;

	#[test]
	fn a_short_path_opens_under_the_folders_own_names() {

		use std::os::windows::ffi::{OsStrExt, OsStringExt};
		let Dir = std::env::temp_dir().join(format!("fw-own-names-{}", std::process::id()));
		let Deep = Dir.join("a folder with a long name").join("another one inside it");
		std::fs::create_dir_all(&Deep).unwrap();
		let Wide: Vec<u16> = Deep.as_os_str().encode_wide().chain(Some(0)).collect();
		let mut Buf = vec![0u16; 1024];
		let N = unsafe { windows::Win32::Storage::FileSystem::GetShortPathNameW(windows::core::PCWSTR(Wide.as_ptr()), Some(&mut Buf)) } as usize;
		let Short = std::ffi::OsString::from_wide(&Buf[..N]).to_string_lossy().into_owned();
		if Short.contains('~') {
			let Long = in_own_names(Short);
			assert!(Long.ends_with(r"\a folder with a long name\another one inside it"), "{Long}");
		}
		let _ = std::fs::remove_dir_all(&Dir);
		for AsItIs in [r"C:\no such folder here\AAAAAA~1", "~", "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}", r"D:\Photos"] {
			assert_eq!(in_own_names(AsItIs.to_string()), AsItIs);
		}

	}
}

fn hands_over_early(MultiInstance: bool, DefaultFileManager: bool, IsDir: Option<bool>) -> bool {
	!MultiInstance && !DefaultFileManager && IsDir != Some(false)
}

fn early_handover() -> bool {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	let Some(Message) = plain_folder_launch(&Args).map(in_own_names) else { return false };
	let Multi = std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_some();
	let DefaultFileManager = !Multi && fw_win::default_fm::is_enabled(fw_win::default_fm::CLASSES);
	let IsDir = if Multi || DefaultFileManager { None } else { is_dir_bounded(PathBuf::from(&Message), std::time::Duration::from_secs(2)) };
	if !hands_over_early(Multi, DefaultFileManager, IsDir) {
		return false;
	}
	if fw_win::single_instance::runs_elevated_elsewhere(&fw_win::single_instance::instance_name()) {
		return false;
	}
	matches!(fw_win::handover::acquire(&Message), fw_win::single_instance::Role::Forwarded)

}

#[cfg(test)]
mod early_handover_tests {
	use super::{hands_over_early, launch_arg_path, plain_folder_launch};

	fn one(A: &str) -> Vec<String> {
		vec![A.to_string()]
	}

	#[test]
	fn only_one_folder_in_full_is_a_plain_launch() {

		assert_eq!(plain_folder_launch(&one(r"D:\Photos")).as_deref(), Some(r"D:\Photos"));
		assert_eq!(plain_folder_launch(&one(r#""D:\My Photos\""#)).as_deref(), Some(r"D:\My Photos\"));
		assert_eq!(plain_folder_launch(&one("E:/")).as_deref(), Some("E:/"));
		assert_eq!(plain_folder_launch(&one(r"\\nas\share")).as_deref(), Some(r"\\nas\share"));

	}

	#[test]
	fn everything_else_goes_the_long_way() {

		for A in [
			"",
			"Photos",
			r"..\Photos",
			"--new-window",
			"--background",
			"--pick",
			r"/select,D:\a.txt",
			r"-select,D:\a.txt",
			"shell:Downloads",
			"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
			"ftp://host/dir",
			r"search-ms:query=a&crumb=location:D:\x",
			r"\\?\D:\x",
			r"\\.\pipe\x",
			"D:",
			"D:x",
		] {
			assert_eq!(plain_folder_launch(&one(A)), None, "{A:?}");
		}
		assert_eq!(plain_folder_launch(&[]), None);
		assert_eq!(plain_folder_launch(&[r"D:\a".to_string(), r"D:\b".to_string()]), None, "two folders are two tabs: the full start-up opens the rest");
		assert_eq!(plain_folder_launch(&[r"D:\a".to_string(), "--new-window".to_string()]), None);

	}

	#[test]
	fn a_relative_launch_path_is_read_from_the_folder_it_ran_in() {

		let Cwd = std::path::Path::new("work").join("docs");
		let CwdText = Cwd.to_string_lossy().into_owned();
		assert_eq!(launch_arg_path(".", Some(&Cwd)), CwdText);
		assert_eq!(launch_arg_path("..", Some(&Cwd)), "work");
		assert_eq!(launch_arg_path("photos", Some(&Cwd)), Cwd.join("photos").to_string_lossy().into_owned());
		assert_eq!(launch_arg_path(".", None), ".");
		for A in [r"D:\Photos", "shell:Downloads", "--help", r"/select,D:\a.txt", "ftp://host/dir"] {
			assert_eq!(launch_arg_path(A, Some(&Cwd)), A, "{A:?}");
		}

	}

	#[test]
	fn the_early_hand_over_leaves_the_special_launches_alone() {

		assert!(hands_over_early(false, false, Some(true)));
		assert!(hands_over_early(false, false, None));
		assert!(!hands_over_early(false, false, Some(false)));
		assert!(!hands_over_early(true, false, Some(true)));
		assert!(!hands_over_early(false, true, Some(true)));

	}
}

fn elevated_handoff_opens_one_shot(Message: &str, BackgroundStart: bool, NoWindow: bool) -> bool {
	!BackgroundStart && !NoWindow && !Message.trim().is_empty()
}

#[cfg(test)]
mod elevated_handoff_tests {
	use super::elevated_handoff_opens_one_shot;

	#[test]
	fn opens_one_shot_for_explicit_targets_only() {

		assert!(!elevated_handoff_opens_one_shot("", false, false), "empty shortcut launch keeps #1732 dialog");
		assert!(!elevated_handoff_opens_one_shot("   ", false, false), "whitespace-only message is empty");
		assert!(elevated_handoff_opens_one_shot(r"C:\Program Files (x86)\Steam\steamapps\common\Game", false, false), "folder launch opens one-shot window");
		assert!(elevated_handoff_opens_one_shot(&format!("{}{}", crate::workspace::SELECT_PREFIX, r"C:\work\a.txt"), false, false), "--select opens one-shot window");
		assert!(!elevated_handoff_opens_one_shot(crate::search_pipe::START_MSG, true, false), "background start never opens a window");
		assert!(!elevated_handoff_opens_one_shot(crate::search_pipe::START_MSG, false, true), "--no-window never opens a window");

	}
}

fn decode_file_uri_arg(s: &str) -> String {

	let Some(Rest) = s.get(..7).filter(|P| P.eq_ignore_ascii_case("file://")).map(|_| &s[7..]) else {
		return s.to_string();
	};
	let PathPart = if Rest.starts_with('/') {
		Rest
	} else if Rest.get(..10).is_some_and(|P| P.eq_ignore_ascii_case("localhost/")) {
		&Rest[9..]
	} else {
		return s.to_string();
	};
	let Bytes = PathPart.as_bytes();
	let mut Out = Vec::with_capacity(Bytes.len());
	let mut I = 0;
	while I < Bytes.len() {
		if Bytes[I] == b'%' && I + 2 < Bytes.len() {
			if let (Some(Hi), Some(Lo)) = ((Bytes[I + 1] as char).to_digit(16), (Bytes[I + 2] as char).to_digit(16)) {
				Out.push(((Hi << 4) | Lo) as u8);
				I += 3;
				continue;
			}
		}
		Out.push(Bytes[I]);
		I += 1;
	}
	String::from_utf8_lossy(&Out).into_owned()

}

fn select_arg(Args: &[String]) -> Option<String> {

	let Clean = |s: &str| Some(decode_file_uri_arg(s.trim().trim_matches('"'))).filter(|s| !s.is_empty());
	let First = Args.first()?;
	let Lower = First.to_ascii_lowercase();
	if Lower == "--select" {
		return Args.get(1).and_then(|P| Clean(P));
	}
	if Lower.starts_with("--select=") {
		return Clean(&First["--select=".len()..]);
	}
	let All = Args.join(" ");
	let Lower = All.to_ascii_lowercase();
	(Lower.starts_with("/select,") || Lower.starts_with("-select,")).then(|| Clean(&All[8..])).flatten()

}

#[cfg(test)]
mod fork_tests {
	#[test]
	fn the_lock_file_has_one_window_layer_and_it_is_our_fork() {

		let Lock = include_str!("../../../Cargo.lock");
		for Name in ["gpui", "gpui_platform", "gpui_platform_windows", "gpui_renderer_d3d11"] {
			let mut Sources = Vec::new();
			let mut Lines = Lock.lines();
			while let Some(Line) = Lines.next() {
				if Line.trim() == format!("name = \"{Name}\"") {
					let Source = Lines.by_ref().take(2).find(|L| L.starts_with("source = ")).unwrap_or("source = (a local path)");
					Sources.push(Source.to_string());
				}
			}
			assert_eq!(Sources.len(), 1, "exactly one {Name} in Cargo.lock: {Sources:?}");
			assert!(!Sources[0].contains("registry+"), "{Name} comes from the registry, the fork's patch is not applied: {}", Sources[0]);
		}

	}
}

#[cfg(test)]
mod select_arg_tests {
	fn sel(Args: &[&str]) -> Option<String> {
		super::select_arg(&Args.iter().map(|A| A.to_string()).collect::<Vec<_>>())
	}

	#[test]
	fn explorers_select_and_the_dashed_form_name_the_same_file() {

		let Want = Some(r"C:\work\a b.txt".to_string());
		assert_eq!(sel(&[r"/select,C:\work\a b.txt"]), Want);
		assert_eq!(sel(&[r#"/select,"C:\work\a b.txt""#]), Want, "quoted");
		assert_eq!(sel(&["/select,", r"C:\work\a b.txt"]), Want, "the path as the next argument");
		assert_eq!(sel(&[r"-SELECT,C:\work\a b.txt"]), Want);
		assert_eq!(sel(&["--select", r"C:\work\a b.txt"]), Want, "issue 848");
		assert_eq!(sel(&["--SELECT", r#""C:\work\a b.txt""#]), Want);
		assert_eq!(sel(&[r"--select=C:\work\a b.txt"]), Want);
		assert_eq!(sel(&["--select"]), None, "no path");
		assert_eq!(sel(&[r"C:\work"]), None, "a folder alone is not a selection");
		assert_eq!(sel(&[]), None);

	}
}

pub(crate) fn is_dir_bounded(P: PathBuf, Limit: std::time::Duration) -> Option<bool> {

	let (Tx, Rx) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let _ = Tx.send(P.is_dir());
	});
	Rx.recv_timeout(Limit).ok()

}

struct FolderChecks {
	deadline: std::time::Instant,
	checks: Vec<(String, std::sync::mpsc::Receiver<bool>)>,
}

impl FolderChecks {
	fn start(Paths: Vec<String>, Limit: std::time::Duration) -> Self {
		Self::start_with(Paths, Limit, std::path::Path::is_dir)
	}

	fn start_with(Paths: Vec<String>, Limit: std::time::Duration, IsDir: fn(&std::path::Path) -> bool) -> Self {

		let Deadline = std::time::Instant::now() + Limit;
		let Checks = Paths
			.into_iter()
			.map(|P| {
				let (Tx, Rx) = std::sync::mpsc::channel();
				let Path = PathBuf::from(&P);
				std::thread::spawn(move || {
					let _ = Tx.send(IsDir(&Path));
				});
				(P, Rx)
			})
			.collect();
		Self { deadline: Deadline, checks: Checks }

	}

	fn each_folder(self, mut Found: impl FnMut(String)) {
		for (Path, Rx) in self.checks {
			if Rx.recv_timeout(self.deadline.saturating_duration_since(std::time::Instant::now())) == Ok(true) {
				Found(Path);
			}
		}
	}
}

#[cfg(test)]
mod folder_checks_tests {
	use super::FolderChecks;
	use std::time::{Duration, Instant};

	fn fake_is_dir(P: &std::path::Path) -> bool {

		let Name = P.to_string_lossy();
		if Name.starts_with("slow") {
			std::thread::sleep(Duration::from_secs(10));
		}
		Name.ends_with("dir")

	}

	#[test]
	fn folders_come_in_order_and_shares_that_do_not_answer_cost_the_limit_once() {

		let Begun = Instant::now();
		let mut Found = Vec::new();
		let Paths = ["a-dir", "slow1-dir", "b-file", "slow2-dir", "slow3-dir", "c-dir"].map(String::from).to_vec();
		FolderChecks::start_with(Paths, Duration::from_secs(1), fake_is_dir).each_folder(|P| Found.push(P));
		assert_eq!(Found, ["a-dir", "c-dir"]);
		assert!(Begun.elapsed() < Duration::from_secs(2), "{:?}", Begun.elapsed());

	}
}

fn shell_place_bounded(Arg: &str, Limit: std::time::Duration) -> Option<fw_win::shellfolder::Place> {

	let (Tx, Rx) = std::sync::mpsc::channel();
	let Arg = Arg.to_string();
	std::thread::spawn(move || {
		let _ = Tx.send(fw_win::shellfolder::browsable(&Arg));
	});
	Rx.recv_timeout(Limit).ok().flatten().filter(|P| P.fs_path.is_none())

}

pub fn end_after_pdf(Code: i32) {
	fw_win::look::pdf::end_process_after_use(Code);
}

pub(crate) fn start_mark(Step: &str) {

	static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	if *ON.get_or_init(|| std::env::var_os("FOLDWICK_TRACE_START").is_some()) {
		eprintln!("start: {Step} at {} ms", fw_win::process_age_ms());
	}

}

fn run_ui(Interface: fw_ui::Interface, Launch: impl FnOnce(&mut App) + 'static) {

	#[cfg(windows)]
	fw_win::vblank::follow_real_rate();
	gpui_platform::application().with_assets(fw_ui::IconAssets).run(move |Cx| {
		fw_win::shell::mark_ui_thread();
		start_mark("app running");
		settings::follow_system_motion(Cx);
		fw_ui::init(Cx, Interface);
		Cx.set_cursor_hide_mode(gpui::CursorHideMode::OnTextInput);
		Launch(Cx);
	});

}

pub fn main() {

	#[cfg(windows)]
	fw_win::shell_switch::allow_ctrl_c();
	#[cfg(windows)]
	let IslandSelect = if std::env::args().nth(1).as_deref() == Some(dock::hyperisland::open::SELECT_ARG) {
		let Ok(File) = std::env::var(dock::hyperisland::open::SELECT_ENV) else { return };
		unsafe { std::env::remove_var(dock::hyperisland::open::SELECT_ENV) };
		let Path = std::path::Path::new(&File);
		if !Path.is_absolute() || File.chars().any(char::is_control) { return }
		let Some((Parent, Name)) = workspace::selection_for(Path) else { return };
		Some((File, Parent, Name))
	} else {
		None
	};
	if std::env::args().nth(1).as_deref() == Some(look::app::DISPATCH_ARG) {
		look::app::main();
		return;
	}
	if std::env::args().nth(1).as_deref() == Some(fw_win::desktop::shared_delete::ARG) {
		let Rest: Vec<String> = std::env::args().skip(2).collect();
		std::process::exit(fw_win::desktop::shared_delete::helper_main(&Rest));
	}
	#[cfg(windows)]
	if std::env::args().nth(1).as_deref() == Some(fw_win::taskbar_autohide::RELEASE_ARG) {
		if let Some(Dir) = settings::app_dir() {
			fw_win::taskbar_autohide::release(&Dir);
		}
		return;
	}
	start_mark("main");
	shell::timing::mark("main");
	wait_for_the_old_one();
	fw_win::ownfolder::leave();
	if std::env::args().nth(1).as_deref() == Some(fw_win::neighbours::ARG) {
		std::process::exit(fw_win::neighbours::helper_main());
	}
	if std::env::args().nth(1).as_deref() == Some(fw_win::inputlang::SETTINGS_ARG) {
		let Rest: Vec<String> = std::env::args().skip(2).collect();
		std::process::exit(fw_win::inputlang::settings_helper_main(&Rest));
	}
	if video_thumb_helper::is_arg(std::env::args().nth(1).as_deref()) {
		std::process::exit(video_thumb_helper::run());
	}
	if sound_helper::is_arg(std::env::args().nth(1).as_deref()) {
		std::process::exit(sound_helper::run());
	}
	if convert_audio::is_arg(std::env::args().nth(1).as_deref()) {
		let Rest: Vec<String> = std::env::args().skip(2).collect();
		std::process::exit(convert_audio::run(&Rest));
	}
	if convert_video_helper::is_arg(std::env::args().nth(1).as_deref()) {
		let Rest: Vec<String> = std::env::args().skip(2).collect();
		std::process::exit(convert_video_helper::run(&Rest));
	}
	if cursor_blur::is_arg(std::env::args().nth(1).as_deref()) {
		std::process::exit(cursor_blur::run());
	}
	if std::env::args().nth(1).as_deref() == Some("--state") {
		std::process::exit(state_api::cli_main());
	}
	if std::env::args().nth(1).as_deref() == Some(convert_cli::ARG) {
		let Rest: Vec<String> = std::env::args().skip(2).collect();
		std::process::exit(convert_cli::run(&Rest));
	}
	if std::env::args().nth(1).as_deref() == Some(convert_cli::HEIF_WORKER_ARG) {
		let Rest: Vec<_> = std::env::args_os().skip(2).collect();
		std::process::exit(convert_cli::run_heif_worker(&Rest));
	}
	if convert_table::is_arg(std::env::args().nth(1).as_deref()) {
		let Rest: Vec<String> = std::env::args().skip(2).collect();
		std::process::exit(convert_table::run(&Rest));
	}
	if std::env::args().nth(1).as_deref() == Some(shell::probe::ARG) {
		std::process::exit(shell::probe::run());
	}
	installer::startup();
	if snip::is_arg(std::env::args().nth(1).as_deref()) && snip::hand_over() {
		return;
	}
	if early_handover() {
		return;
	}
	fw_win::window::set_app_id(installer::window_app_id());
	install_panic_log();
	fw_win::fp_guard::install();
	fw_win::shell::suppress_critical_error_dialogs();
	fw_win::thumbs::keep_gdiplus_alive();
	let Filter = std::env::var("RUST_LOG").ok().filter(|F| !F.trim().is_empty()).or_else(logfile::filter_override).unwrap_or_else(|| "warn,gpui_windows=info,gpui_platform_windows=info,gpui_renderer_d3d11=info,foldwick::start=info".to_string());
	env_logger::Builder::new()
		.parse_filters(&Filter)
		.target(env_logger::Target::Pipe(Box::new(logfile::Tee::new())))
		.format_timestamp_millis()
		.init();
	start_mark("logging");
	#[cfg(windows)]
	fw_win::userenv::follow();
	shell::cover::recover_explorer_icons();
	if std::env::args().nth(1).as_deref() == Some("--shell-restart") {
		std::process::exit(shell_restart_cli(std::env::args().skip(2).collect()));
	}
	if std::env::args().nth(1).as_deref() == Some(update_splash::ARG) {
		update_splash::run();
		return;
	}
	if std::env::args().nth(1).as_deref() == Some(background::START_ARG) && std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_none() {
		let Age = fw_win::process_age_ms();
		let Started = dock::control::start_early(&settings::Settings::load());
		let AfterExplorer = fw_win::explorer_age_ms().map(|E| E.saturating_sub(fw_win::process_age_ms()));
		log::info!(
			target: "foldwick::start",
			"sign-in start: this process was created {} after Explorer's and reached this line {Age} ms later; the dock was {} at {} ms",
			AfterExplorer.map_or("an unknown time".to_string(), |ms| format!("{ms} ms")),
			if Started { "started" } else { "not started here (off, running already, or a side process)" },
			fw_win::process_age_ms()
		);
	}

	if std::env::var_os("FOLDWICK_CONFIG_DIR").is_none() && std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_none() && shell::lost_guard::looks_at_start(std::env::args().nth(1).as_deref()) {
		std::thread::spawn(shell::lost_guard::restart_if_lost);
	}

	let SettingsArg = std::env::args().nth(1).and_then(|A| A.strip_prefix("--settings=").map(str::to_string));
	let OpenLookSettings = SettingsArg.is_some();
	let Pick = (std::env::args().nth(1).as_deref() == Some("--pick")).then(|| std::env::args().nth(2)).flatten();
	let DesktopPreview = std::env::args().nth(1).as_deref() == Some(shell::desktop::args::ARG);
	let SwitcherPreview = std::env::args().nth(1).as_deref() == Some(shell::switcher::ARG);
	let BarPreview = DesktopPreview || SwitcherPreview || std::env::args().nth(1).as_deref() == Some("--bar-preview");
	let QuickSearch = std::env::args().nth(1).as_deref() == Some(quick_search::LAUNCH_ARG);
	let HdFollow = std::env::args().nth(1).and_then(|A| A.strip_prefix("--hd-follow=").map(str::to_string));
	let Dock = shell::is_host_arg(std::env::args().nth(1).as_deref());
	let SnipOnly = snip::is_arg(std::env::args().nth(1).as_deref());
	let NoWindow = std::env::args().nth(1).as_deref() == Some(search_pipe::START_ARG);
	let BackgroundStart = std::env::args().nth(1).as_deref() == Some(background::START_ARG);
	if BarPreview || Dock {
		quick_search::disable_hotkey();
	}
	if Dock {
		background::DOCK_PROCESS.store(true, std::sync::atomic::Ordering::Relaxed);
		shell::note_host_start(&std::env::args().skip(1).collect::<Vec<_>>());
	}
	let Arg = std::env::args()
		.nth(1)
		.map(|A| decode_file_uri_arg(A.trim().trim_matches('"')))
		.filter(|A| !A.is_empty());
	let Arg = Arg.filter(|_| !OpenLookSettings && Pick.is_none() && !BarPreview && !QuickSearch && !Dock && !NoWindow && !BackgroundStart && !SnipOnly);
	let NewWindow = Arg.as_deref() == Some(fw_win::jumplist::NEW_WINDOW_ARG);
	let DownloadsWindow = Arg.as_deref() == Some(downloads_view::LAUNCH_ARG);
	let Arg = Arg.filter(|_| !NewWindow && !DownloadsWindow && HdFollow.is_none());
	let WinE = Arg.as_deref() == Some(workspace::WIN_E_ARG);
	let ExplicitThisPc = WinE || Arg.as_deref().is_some_and(|A| A.eq_ignore_ascii_case(workspace::WIN_E_PLACE));
	let Arg = if WinE { Some(workspace::win_e_place().to_string()) } else { Arg };
	let ShortDir = Arg.clone().filter(|A| A.contains('~'));
	let Arg = Arg.map(|A| full_launch_path(&A));
	let ShortDir = ShortDir.filter(|A| Arg.as_ref().is_some_and(|Own| Own != A));
	let mut FirstTaken = 1;
	let Arg = match Arg {
		Some(A) if std::env::args().nth(2).is_some() && !A.starts_with("::") && !A.to_ascii_lowercase().starts_with("shell:") && !A.starts_with("/") && !A.starts_with('-') && !std::path::Path::new(&A).exists() => {
			let Later = std::env::args()
				.enumerate()
				.skip(2)
				.map(|(I, X)| (I, full_launch_path(&decode_file_uri_arg(X.trim().trim_matches('"')))))
				.find(|(_, X)| !X.is_empty() && !X.starts_with("--") && is_dir_bounded(PathBuf::from(X), std::time::Duration::from_secs(2)) == Some(true));
			match Later {
				Some((I, X)) => {
					FirstTaken = I;
					Some(X)
				}
				None => Some(A),
			}
		}
		Other => Other,
	};
	let mut Start: Option<Location> = None;
	let AllArgs = std::env::args().skip(1).collect::<Vec<_>>();
	let DashedSelect = AllArgs.first().is_some_and(|A| A.eq_ignore_ascii_case("--select") || A.to_ascii_lowercase().starts_with("--select="));
	let mut Select = {
		select_arg(&AllArgs)
			.map(|File| full_launch_path(&File))
			.filter(|File| {
				PathBuf::from(File)
					.parent()
					.is_some_and(|D| is_dir_bounded(D.to_path_buf(), std::time::Duration::from_secs(2)) != Some(false))
			})
	};
	if DashedSelect && Select.is_none() {
		log::warn!("--select: no such folder: {:?}", AllArgs.get(1..));
		std::process::exit(2);
	}
	if let Some(File) = &Select {
		let P = PathBuf::from(File);
		Start = P.parent().map(|D| Location::Path(D.to_path_buf()));
		*workspace::START_SELECT.lock().unwrap() = P.file_name().map(|N| N.to_string_lossy().into_owned());
	}
	#[cfg(windows)]
	if let Some((File, Parent, Name)) = IslandSelect {
		Select = Some(File);
		Start = Some(Parent);
		*workspace::START_SELECT.lock().unwrap() = Some(Name);
	}
	let Arg = if Select.is_some() { None } else { Arg };
	if let Some(Loc) = Arg.as_deref().and_then(Location::from_shell_name) {
		Start = Some(Loc);
	} else if let Some(Arg) = Arg {
		let ShellNamespace = Arg.starts_with("::") || Arg.to_ascii_lowercase().starts_with("shell:");
		let ShellPlace = if ShellNamespace { shell_place_bounded(&Arg, std::time::Duration::from_secs(3)) } else { None };
		if let Some(Place) = ShellPlace {
			Start = Some(Location::Shell { parsing: Place.parsing, name: Place.name });
		} else {
			let PresentDriveRoot = {
				let s = Arg.strip_prefix(r"\\?\").unwrap_or(&Arg);
				let B = s.trim_end_matches(['\\', '/']).as_bytes();
				B.len() == 2 && B[0].is_ascii_alphabetic() && B[1] == b':' && fw_win::drives::letter_present(B[0] as char)
			};
			let Cloud = fw_core::hyperdrive::is_cloud(std::path::Path::new(&Arg));
			let Server = Cloud || fw_win::network::server_root(std::path::Path::new(&Arg)).is_some()
				|| fw_win::ftp::is_remote(std::path::Path::new(&Arg))
				|| PresentDriveRoot;
			let IsDir = if ShellNamespace {
				Some(false)
			} else if Server {
				Some(true)
			} else {
				is_dir_bounded(PathBuf::from(&Arg), std::time::Duration::from_secs(2))
			};
			let Archive = !Cloud && !ShellNamespace && archive_view::is_browsable(std::path::Path::new(&Arg));
			if IsDir == Some(false) && !Archive {
				#[cfg(windows)]
				{
					fw_win::handover::trace("main: not a folder for us (or a namespace we do not list): to Explorer unless it just came from there");
					if fw_win::default_fm::is_shell_place(&Arg) {
						fw_win::explorer_catch::quiet_for(std::time::Duration::from_secs(5));
						if fw_win::default_fm::open_place_in_explorer(&Arg) {
							fw_win::handover::trace("main: a place of the shell, opened by Explorer's own verb; this process ends");
							return;
						}
					}
					if !fw_win::default_fm::forwarded_recently(&Arg) {
						fw_win::default_fm::note_forward(&Arg);
						fw_win::handover::trace("main: handed to Explorer, this process ends");
						fw_win::explorer_catch::quiet_for(std::time::Duration::from_secs(5));
						let _ = std::process::Command::new("explorer.exe").arg(&Arg).spawn();
						return;
					}
				}
				if ShellNamespace {
					return;
				}
				let P = PathBuf::from(&Arg);
				if let (Some(Dir), Some(Name)) = (P.parent().filter(|_| P.is_file()), P.file_name()) {
					Start = Some(Location::Path(Dir.to_path_buf()));
					*workspace::START_SELECT.lock().unwrap() = Some(Name.to_string_lossy().into_owned());
					Select = Some(Arg.clone());
				}
			}
			if Start.is_none() {
				Start = Some(Location::Path(PathBuf::from(Arg)));
			}
		}
	}
	let PortableBesideInstalled = fw_win::portable::data_dir().is_some()
		&& std::env::var_os("LOCALAPPDATA").is_some_and(|D| std::path::Path::new(&D).join(r"foldwick\current\foldwick.exe").is_file());
	let Registers = Pick.is_none() && !Dock && !SwitcherPreview && std::env::var_os("FOLDWICK_CONFIG_DIR").is_none() && !PortableBesideInstalled;
	let _ = std::thread::Builder::new().name("fw-start-checks".into()).spawn(move || {
		if !Dock {
			crate::archive_view::clean_temp();
			#[cfg(windows)]
			hyperdrive::transfer::temp::clean();
			crate::workspace::sweep_old_drops(&std::env::temp_dir());
		}
		if Registers {
			crate::i18n::set(settings::Settings::load_readonly().map_or(crate::i18n::Lang::System, |s| s.language));
			if let Ok(Me) = std::env::current_exe().map(|E| fw_win::package::launch_path(&E)) {
				if fw_win::default_fm::heal(&Me.display().to_string(), fw_win::default_fm::CLASSES) {
					log::warn!("default file manager re-registered to {}", Me.display());
				}
				if fw_win::default_fm::add_archives(&Me.display().to_string(), fw_win::default_fm::CLASSES) {
					log::warn!("default file manager: archive registration updated");
				}
			}
		}
		if Registers && cfg!(windows) {
			match dialog_registration(DialogReg::Follow) {
				Ok(true) => log::warn!("file dialogs: registration updated"),
				Ok(false) => {}
				Err(E) => log::warn!("file dialogs: {E:#}"),
			}
		}
		FILE_DIALOGS.store(fw_win::dialog_reg::is_enabled(fw_win::dialog_reg::CLASSES), std::sync::atomic::Ordering::Relaxed);
		DEFAULT_FM.store(
			fw_win::default_fm::is_enabled(fw_win::default_fm::CLASSES),
			std::sync::atomic::Ordering::Relaxed,
		);
		crate::admin_helper::refresh_state();
		if Registers && fw_win::package::is_packaged() {
			fw_win::package::sync_uninstall_check(store_leaves_something());
		}
	});

	let MoreFolders: Vec<String> = if matches!(Start, Some(Location::Path(_))) && Select.is_none() {
		std::env::args()
			.skip(FirstTaken + 1)
			.map(|A| full_launch_path(A.trim().trim_matches('"')))
			.filter(|A| !A.is_empty() && !A.starts_with("--"))
			.collect()
	} else {
		Vec::new()
	};
	let MoreFolders = FolderChecks::start(MoreFolders, std::time::Duration::from_secs(2));
	const SHELL_SELECT_WAIT: std::time::Duration = std::time::Duration::from_secs(4);
	let ShellSelect = match &Start {
		Some(Location::Path(Dir)) if !fw_core::hyperdrive::is_cloud(Dir) && Select.is_none() && std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_none() && std::env::var_os("FOLDWICK_INSTANCE").is_none() && fw_win::default_fm::is_enabled(fw_win::default_fm::CLASSES) => {
			let (Tx, Rx) = std::sync::mpsc::channel();
			let Dir = ShortDir.map_or_else(|| Dir.clone(), PathBuf::from);
			std::thread::spawn(move || {
				let _ = Tx.send(fw_win::shell_window::wait_for_select(&Dir, SHELL_SELECT_WAIT));
			});
			Some(Rx)
		}
		_ => None,
	};
	let ShellSelected = move |Rx: std::sync::mpsc::Receiver<Option<PathBuf>>| {
		Rx.recv_timeout(SHELL_SELECT_WAIT + std::time::Duration::from_secs(1)).ok().flatten().map(|F| format!("{}{}", workspace::SELECT_HERE_PREFIX, in_own_names(F.to_string_lossy().into_owned())))
	};

	let Message = match &Start {
		_ if OpenLookSettings => format!("{}{}", settings_view::OPEN_PAGE_PREFIX, SettingsArg.as_deref().unwrap_or_default()),
		_ if Pick.is_some() => format!("{}{}", picker::PICK_PREFIX, Pick.as_deref().unwrap_or_default()),
		_ if NewWindow => fw_win::jumplist::NEW_WINDOW_ARG.to_string(),
		_ if DownloadsWindow => downloads_view::LAUNCH_ARG.to_string(),
		_ if QuickSearch => quick_search::LAUNCH_ARG.to_string(),
		_ if HdFollow.is_some() => format!("{}{}", hyperdownload::FOLLOW_PREFIX, HdFollow.as_deref().unwrap_or_default()),
		_ if NoWindow || BackgroundStart => search_pipe::START_MSG.to_string(),
		_ if Select.is_some() => format!("{}{}", workspace::SELECT_PREFIX, Select.as_deref().unwrap_or_default()),
		_ if WinE => workspace::WIN_E_ARG.to_string(),
		Some(Location::Path(P)) => P.to_string_lossy().into_owned(),
		Some(Location::Home) => fw_core::history::HOME_SHELL_PARSING.to_owned(),
		Some(Location::RecycleBin) => "shell:RecycleBinFolder".to_string(),
		Some(Location::Shell { parsing: Parsing, .. }) => format!("{}{Parsing}", workspace::SHELL_PREFIX),
		Some(Location::Search { root: Root, query: Query }) => {
			let Enc = |s: &str| s.replace('%', "%25").replace('&', "%26");
			format!("search-ms:query={}&crumb=location:{}", Enc(Query), Enc(&Root.to_string_lossy()))
		}
		_ => String::new(),
	};
	let Multi = std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_some() || BarPreview || Dock || SnipOnly;
	let DockInstance = if Dock {
		match dock::acquire() {
			Some(Held) => Some(Held),
			None => {
				shell::exits::log_exit(shell::exits::Exit::AnotherHost, "");
				if std::env::var_os(fw_win::shellhost::ready::VAR).is_some() {
					std::process::exit(79i32);
				}
				return;
			}
		}
	} else {
		None
	};
	let (_dock_guard, mut DockMessages) = match DockInstance {
		Some((Guard, Rx)) => (Some(Guard), Some(Rx)),
		None => (None, None),
	};
	fw_win::handover::trace(&format!("main: launch, request of {} bytes, multi {Multi}", Message.len()));
	let mut ElevatedOneShot = false;
	let _instance = if Multi {
		None
	} else {
		let LeaveToElevated = || {
			log::warn!("main: foldwick already runs as administrator and cannot be reached from this process; this one ends");
			if !BackgroundStart && !NoWindow {
				crate::i18n::set(settings::Settings::load().language);
				fw_win::single_instance::notice(
					"foldwick",
					t!("foldwick zaten yönetici olarak çalışıyor ve normal açılan bir foldwick ona ulaşamıyor. O pencereyi kullanın ya da onu kapatıp foldwick'i yeniden açın."),
				);
			}
		};
		let OpenOneShot = elevated_handoff_opens_one_shot(&Message, BackgroundStart, NoWindow);
		if fw_win::single_instance::runs_elevated_elsewhere(&fw_win::single_instance::instance_name()) {
			if OpenOneShot {
				log::info!("main: foldwick already runs as administrator; opening a one-shot window beside it for this launch");
				ElevatedOneShot = true;
				None
			} else {
				LeaveToElevated();
				return;
			}
		} else {
			match fw_win::handover::acquire(&Message) {
				fw_win::single_instance::Role::Forwarded => {
					if let Some(Msg) = ShellSelect.and_then(ShellSelected) {
						fw_win::handover::send_followup(&Msg);
					}
					MoreFolders.each_folder(|folder| {
						fw_win::handover::send_followup(&folder);
					});
					return;
				}
				fw_win::single_instance::Role::Primary(_) if fw_win::single_instance::elevated_copy_runs() => {
					if OpenOneShot {
						log::info!("main: foldwick already runs as administrator; opening a one-shot window beside it for this launch");
						ElevatedOneShot = true;
						None
					} else {
						LeaveToElevated();
						return;
					}
				}
				fw_win::single_instance::Role::Primary(Guard) => Some(Guard),
			}
		}
	};
	if ElevatedOneShot {
		background::ONE_SHOT_PROCESS.store(true, std::sync::atomic::Ordering::Relaxed);
		quick_search::disable_hotkey();
	}
	let PromotablePrimary = _instance.is_some() && !Multi && !BarPreview && !Dock && !SnipOnly;
	let PrimaryInstance = _instance.is_some() && Pick.is_none() && !QuickSearch && !BarPreview && !Dock;
	cursor_blur::MAIN_OWNER.store((PrimaryInstance || Multi) && Pick.is_none() && !QuickSearch && !BarPreview && !Dock && !SnipOnly, std::sync::atomic::Ordering::Relaxed);
	let (IpcTx, IpcRx) = futures::channel::mpsc::unbounded::<String>();
	let (LaunchTx, LaunchRx) = futures::channel::mpsc::unbounded::<(String, fw_win::handover::Ack)>();
	if let Some(Gid) = &HdFollow {
		let _ = IpcTx.unbounded_send(format!("{}{Gid}", hyperdownload::FOLLOW_PREFIX));
	}
	{
		let Tx = IpcTx.clone();
		let _ = std::thread::Builder::new().name("fw-more-folders".into()).spawn(move || {
			MoreFolders.each_folder(|folder| {
				let _ = Tx.unbounded_send(folder);
			})
		});
	}
	if DownloadsWindow {
		let _ = IpcTx.unbounded_send(downloads_view::LAUNCH_ARG.to_string());
	}
	if let Some(Rx) = ShellSelect {
		let Tx = IpcTx.clone();
		std::thread::spawn(move || {
			if let Some(Msg) = ShellSelected(Rx) {
				let _ = Tx.unbounded_send(Msg);
			}
		});
	}
	if !Multi && !ElevatedOneShot {
		search_pipe::serve(IpcTx.clone());
		fw_win::handover::serve(move |M, Ack| {
			let _ = LaunchTx.unbounded_send((M, Ack));
		});
	}
	#[cfg(target_os = "linux")]
	if (!Multi || std::env::var_os("FOLDWICK_DBUS_FILEMANAGER1").is_some())
		&& !ElevatedOneShot
		&& !Dock
		&& !BarPreview
		&& !QuickSearch
		&& !SnipOnly
		&& Pick.is_none()
	{
		let Tx = IpcTx.clone();
		fw_win::filemanager1::start(move |Req| match Req {
			fw_win::filemanager1::Request::ShowItems(Paths) => {
				for P in Paths {
					let _ = Tx.unbounded_send(format!("{}{}", workspace::SELECT_PREFIX, P.display()));
				}
			}
			fw_win::filemanager1::Request::ShowFolders(Paths) => {
				for P in Paths {
					let _ = Tx.unbounded_send(P.to_string_lossy().into_owned());
				}
			}
			fw_win::filemanager1::Request::ShowItemProperties(Paths) => {
				let Joined: String = Paths
					.into_iter()
					.map(|P| P.to_string_lossy().into_owned())
					.collect::<Vec<_>>()
					.join("\0");
				if !Joined.is_empty() {
					let _ = Tx.unbounded_send(format!("{}{Joined}", workspace::PROPERTIES_PREFIX));
				}
			}
		});
	}

	gpui_platform_windows::dnd_hint::set_virtual_reader(fw_win::vfiles::drag_paths);
	gpui_platform_windows::dnd_hint::set_drop_keeper(fw_win::vfiles::keep_dropped);
	gpui_platform_windows::hybrid::set_mode(settings::start_renderer_mode(Dock));
	fast_start::before_app(!Dock && !BarPreview && Pick.is_none() && !QuickSearch && !SnipOnly && !NoWindow && !OpenLookSettings);
	start_mark("before the app");
	run_ui(fw_ui::Interface::Workspace, move |Cx| {
		ui_stall::start(Cx);
		fw_win::ui_watch::start(if Dock { "dock" } else { "file manager" });
		Cx.set_global({
			let mut s = settings::Settings::load();
			if Dock {
				dock::parts::hold_on_as_shell(&mut s);
			}
			s
		});
		start_mark("settings loaded");
		if !Dock {
			app_icon::reapply(Cx.global::<settings::Settings>().app_icon.clone());
		}
		fw_core::sort::set_turkish_collation(fw_win::encoding::user_locale_is_turkish());
		fw_core::sort::set_char_collator(fw_win::collate::compare_chars);
		if !fw_win::encoding::user_locale_is_turkish() {
			fw_core::textload::set_locale_hint(None);
		}
		settings::apply_window_theme(Cx);
		settings::prewarm_icon_pack(Cx);
		Cx.set_global(tags::load());
		Cx.set_global(stopped_drives::StoppedDrives::default());
		if !background::DOCK_PROCESS.load(std::sync::atomic::Ordering::Relaxed) {
			tags::prune_gone(Cx);
		}
		let Ops = Cx.new(status_center::Ops::new);
		Cx.observe(&Ops, |Ops, Cx| {
			status_center::sync_popup(&Ops, Cx);
			status_center::sync_taskbar(&Ops, Cx);
		})
		.detach();
		Cx.set_global(status_center::OpsGlobal(Ops));
		actions::rebind(Cx);
		Cx.on_keyboard_layout_change(actions::rebind).detach();
		keymap_editor::init(Cx);
		theme::follow_system_accent(Cx);
		if let Some(Page) = &SettingsArg {
			settings_view::open_link(Page, Cx);
		}
		if let Some(D) = settings::app_dir() {
			fw_win::fastcopy::set_journal_dir(D.join("jobs"));
		}
		if let Some(D) = settings::local_data_dir() {
			fw_win::foldersize::shared_cache().persist(D.join("foldersizes.bin"));
			fw_win::fastrecycle::set_cache_file(D.join("recycle-bins.tsv"));
		}
		match Pick.clone() {
			Some(Pipe) => {
				picker::begin(Pipe, Cx);
				#[cfg(target_os = "linux")]
				Cx.quit();
			}
			None if DesktopPreview => {
				let Args: Vec<String> = std::env::args().skip(1).collect();
				shell::desktop::open_preview(shell::desktop::args::parse(&Args, std::env::var(shell::desktop::args::ENV_DIR).ok().as_deref()), Cx)
			}
			None if SwitcherPreview => {
				if !shell::switcher::open_preview(Cx) {
					Cx.quit();
				}
			}
			None if BarPreview => taskbar_preview::open(Cx),
			None if Dock => dock::run(DockMessages.take(), Cx),
			None if SnipOnly => snip::run_standalone(Cx),
			None if QuickSearch => quick_search::toggle(Cx),
			None if NoWindow => search_pipe::watch_idle(Cx),
			None if BackgroundStart => {
				start_mark("started in the background");
				fast_start::remember(Cx);
			}
			None => {
				installer::count_start(Cx);
				start_mark("opening the window");
				let Start = if WinE {
					workspace::win_e_folder(workspace::WIN_E_ARG, Cx.global::<settings::Settings>()).or(Start)
				} else if ExplicitThisPc {
					Start
				} else {
					Start.filter(|L| !(*L == Location::Home && workspace::startup_folder(Cx.global::<settings::Settings>()).is_some()))
				};
				let First = if OpenLookSettings { Some(Location::Settings) } else { Start };
				Cx.spawn(async move |Cx| {
					let _ = Cx.update(|Cx| {
						if restart_windows::reopen(Cx) == 0 || First.is_some() {
							open_main_window(First, None, None, Cx);
						}
						start_mark("window opened");
						installer::ask_first_start(Cx);
				fast_start::remember(Cx);
					});
				})
				.detach();
				status_center::offer_resume(Cx);
			}
		}
		if SnipOnly {
			Cx.set_quit_mode(QuitMode::Explicit);
			return;
		}
		if Dock {
			Cx.set_quit_mode(QuitMode::Explicit);
			return;
		}
		background::allow_main_services_promotion(PromotablePrimary);
		if background::should_activate_main_services_at_start(Pick.is_some(), QuickSearch) {
			activate_main_services(Cx);
		}
		if !PromotablePrimary && Pick.is_none() && !QuickSearch && std::env::var_os("FOLDWICK_STATE_API").is_some() {
			let On = Cx.global::<settings::Settings>().state_api;
			state_api::apply(On, Cx);
		}
		installer::set_update_channel(Cx.global::<settings::Settings>().beta_updates);
		installer::spawn_checks(Cx, |Cx| Cx.refresh_windows());
		if !BarPreview {
			addons_page::start_checks(Cx);
		}
		if std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_none() && !BarPreview {
			let _ = std::thread::Builder::new().name("hd-host".into()).spawn(|| {
				if addons::move_out_of_the_app_folder().iter().any(|Id| Id == hyperdownload::ID) {
					hyperdownload::register_host();
				} else {
					hyperdownload::refresh_host_if_stale();
				}
				addons::sync_current();
				addons::sync_start_entries();
			});
		}
		if Cx.global::<settings::Settings>().directlook_enabled && std::env::var_os("FOLDWICK_MULTI_INSTANCE").is_none() && !BarPreview && !ElevatedOneShot {
			look::ipc::send(look::ipc::Msg::Wake, true);
		}
		{
			let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<(char, std::sync::mpsc::Sender<()>)>();
			let (StayedTx, mut StayedRx) = futures::channel::mpsc::unbounded::<char>();
			fw_win::removal::on_stayed(move |Letter| {
				let _ = StayedTx.unbounded_send(Letter);
			});
			fw_win::removal::start(move |Letter, Ack| {
				let _ = Tx.unbounded_send((Letter, Ack));
			});
			Cx.spawn(async move |Cx| {
				use futures::StreamExt;
				while let Some(Letter) = StayedRx.next().await {
					Cx.update(|Cx| workspace::restore_drive(Letter, Cx));
				}
			})
			.detach();
			Cx.spawn(async move |Cx| {
				use futures::StreamExt;
				while let Some((Letter, Ack)) = Rx.next().await {
					Cx.update(|Cx| workspace::release_drive(Letter, Cx));
					let _ = Ack.send(());
				}
			})
			.detach();
		}
		let mut IpcRx = IpcRx;
		Cx.spawn(async move |Cx| {
			use futures::StreamExt;
			while let Some(Msg) = IpcRx.next().await {
				Cx.update(|Cx| workspace::route_ipc(Msg, Cx));
			}
		})
		.detach();
		let mut LaunchRx = LaunchRx;
		Cx.spawn(async move |Cx| {
			use futures::StreamExt;
			while let Some((Msg, Ack)) = LaunchRx.next().await {
				fw_win::handover::trace("first: acting on a request");
				Cx.update(|Cx| {
					workspace::route_ipc_with_ack(Msg, Cx, move |Shown, Cx| {
						let QuitHeldBack = if Shown { Ack.done() } else { Ack.refuse() };
						if QuitHeldBack {
							last_window::settle(Cx, SwitcherPreview);
						}
					});
				});
			}
		})
		.detach();
		if !ElevatedOneShot {
			background::init(Cx);
			#[cfg(windows)]
			hyperdrive::mount::guard_sign_out(Cx);
		}
		last_window::start_gpu_log();
		quick_search::init(Cx);
		usb_hotkey::init(Cx);
		Cx.set_quit_mode(QuitMode::Explicit);
		#[cfg(windows)]
		Cx.on_app_quit(|Cx| Cx.background_spawn(async { hyperdrive::shutdown() })).detach();
		Cx.on_window_closed(move |Cx, Id| {
			workspace::save_closed_placement(Id, Cx);
			last_window::settle(Cx, SwitcherPreview);
		})
		.detach();
		Cx.activate(true);
	});
	fw_win::handover::trace("main: event loop ended");
	fw_win::clipboard::flush_on_exit();
	shell::exits::after_run();
	if dock::restart_requested() {
		restart_host_after_run();
	}

}

const EXIT_RESTART: i32 = 77;

fn restart_host_after_run() {

	if std::env::var_os(fw_win::shellhost::ready::VAR).is_some() {
		log::warn!("shell host: ending with code {EXIT_RESTART} so that the guard starts it again");
		std::process::exit(EXIT_RESTART);
	}
	let Ok(Me) = std::env::current_exe() else { return };
	let Pid = std::process::id().to_string();
	match std::process::Command::new(&Me).arg("--shell").env("FOLDWICK_AFTER_EXIT", &Pid).current_dir(std::env::temp_dir()).spawn() {
		Ok(_) => log::warn!("shell host: a new host was started to follow this one"),
		Err(E) => log::warn!("shell host: the new host did not start: {E}"),
	}

}

fn shell_restart_cli(Rest: Vec<String>) -> i32 {

	for A in &Rest {
		if let Some(Filter) = A.strip_prefix("--log=") {
			if let Err(E) = logfile::set_filter_override(Filter) {
				eprintln!("log-filter.txt: {E}");
				return 2;
			}
		}
	}
	if fw_win::single_instance::send_to(dock::control::APP, "restart") { 0 } else { 1 }

}

#![allow(dead_code, unused_variables)]

pub mod activate {
	use std::time::Duration;
	pub const ACTIVATION_WAIT: Duration = Duration::from_millis(600);
	pub fn packaged(_aumid: &str, _args: &str) -> anyhow::Result<()> { Ok(()) }
}

pub mod app_icon {
	use std::path::PathBuf;
	pub fn candidates() -> Vec<PathBuf> { Vec::new() }
	pub fn apply(_wanted: Option<&str>) -> usize { 0 }
	pub fn apply_to_windows(_wanted: Option<&str>) -> usize { 0 }
}

pub mod apps_direct {}

pub mod appvolume {
	pub fn wheel_lines() -> u32 { 3 }
	pub fn notches_of_lines(Lines: f32, LinesPerNotch: u32) -> f32 {
		Lines / LinesPerNotch.max(1) as f32
	}
}

pub mod bench {
	use std::path::{Path, PathBuf};
	use std::sync::atomic::AtomicBool;
	use std::time::Duration;

	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
	pub enum AppKind {
		Foldwick,
		Explorer,
		Files,
		FilePilot,
		Arke,
		ExplorerPlusPlus,
		DoubleCommander,
		Sigma,
	}
	impl AppKind {
		pub fn name(self) -> &'static str {
			match self {
				AppKind::Foldwick => "foldwick",
				AppKind::Explorer => "Explorer",
				AppKind::Files => "Files",
				AppKind::FilePilot => "File Pilot",
				AppKind::Arke => "Arke",
				AppKind::ExplorerPlusPlus => "Explorer++",
				AppKind::DoubleCommander => "Double Commander",
				AppKind::Sigma => "Sigma",
			}
		}
		pub fn titles_its_folder(self) -> bool { true }
		pub fn opens_a_folder(self) -> bool { !matches!(self, AppKind::Sigma) }
	}

	#[derive(Debug, Clone)]
	pub struct App {
		pub kind: AppKind,
		pub exe: PathBuf,
		pub env: Vec<(String, String)>,
	}

	#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
	pub struct OpenResult {
		pub settled_ms: f64,
		pub window_ms: f64,
		pub cpu_ms: f64,
		pub ram: u64,
		pub peak_ram: u64,
		#[serde(default)]
		pub private: u64,
		#[serde(default)]
		pub private_ws: u64,
		pub shared: bool,
		pub timed_out: bool,
		pub changes: Vec<f64>,
		pub process: String,
		#[serde(default, skip_serializing)]
		pub pid: u32,
	}

	#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
	pub struct Machine {
		pub cpu: String,
		pub cores: u32,
		pub ram_gb: u32,
		pub windows: String,
		pub disk: String,
	}

	#[derive(Debug, Clone)]
	pub struct Picture {
		pub width: u32,
		pub height: u32,
		pub rgba: Vec<u8>,
		pub png: Vec<u8>,
	}

	#[derive(Debug, Clone, Default)]
	pub struct InProcess {
		pub ms: f64,
		pub cpu_ms: f64,
		pub extra_mb: f64,
	}

	pub fn detect() -> Vec<App> { Vec::new() }
	pub fn machine(_test_dir: &Path) -> Machine {
		Machine {
			cpu: String::new(),
			cores: std::thread::available_parallelism().map_or(4, |N| N.get() as u32),
			ram_gb: 0,
			windows: "Linux".into(),
			disk: String::new(),
		}
	}
	pub fn measure_open(_app: &App, _folder: &Path, _timeout: Duration, _cancel: &AtomicBool) -> anyhow::Result<OpenResult> {
		anyhow::bail!("benchmark not supported on Linux")
	}
	pub fn shell_copy_quiet(Sources: &[PathBuf], DestDir: &Path) -> anyhow::Result<()> {
		crate::fileops::shell_copy(Sources, DestDir, 0)
	}
	pub fn shell_delete_quiet(_paths: &[PathBuf], _recycle: bool) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {
		anyhow::bail!("not supported on Linux")
	}
	pub fn shell_move_quiet(_sources: &[PathBuf], _dest_dir: &Path) -> anyhow::Result<()> {
		anyhow::bail!("not supported on Linux")
	}
	pub fn render_card(_svg: &str, _scale: f32, _fonts: &'static [&'static [u8]]) -> anyhow::Result<Picture> {
		anyhow::bail!("not supported")
	}
	pub fn close_test_windows() -> usize { 0 }
	pub fn end_process(_pid: u32, _exe: &Path) -> bool { false }
	pub fn exe_version(_exe: &Path) -> Option<String> { None }
	pub fn measure_in_process<T>(F: impl FnOnce() -> T) -> (T, InProcess) {

		let T0 = std::time::Instant::now();
		let V = F();
		(V, InProcess { ms: T0.elapsed().as_secs_f64() * 1000.0, cpu_ms: 0.0, extra_mb: 0.0 })

	}
}

pub mod cert {
	use std::path::Path;
	#[derive(Debug, Clone, Default)]
	pub struct CertInfo {
		pub subject: String,
		pub issuer: String,
		pub not_before: i64,
		pub not_after: i64,
	}
	pub fn info(_path: &Path) -> Option<CertInfo> { None }
}

pub mod compat {
	use std::path::Path;
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Mode { Win95, Win98, WinXpSp2, WinXpSp3, Vista, VistaSp1, VistaSp2, Win7, Win8 }
	impl Mode {
		pub const ALL: [Mode; 9] = [Mode::Win95, Mode::Win98, Mode::WinXpSp2, Mode::WinXpSp3, Mode::Vista, Mode::VistaSp1, Mode::VistaSp2, Mode::Win7, Mode::Win8];
		pub fn layer(self) -> &'static str { "" }
		pub fn label(self) -> &'static str { "" }
	}
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Color { C256, C16Bit }
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Dpi { Application, System, SystemEnhanced }
	#[derive(Debug, Clone, Default, PartialEq, Eq)]
	pub struct Compat {
		pub mode: Option<Mode>,
		pub color: Option<Color>,
		pub res_640: bool,
		pub disable_fso: bool,
		pub run_as_admin: bool,
		pub register_restart: bool,
		pub legacy_icc: bool,
		pub dpi: Option<Dpi>,
		pub other: Vec<String>,
	}
	pub fn read(_exe: &Path) -> Compat { Compat::default() }
	pub fn read_all_users(_exe: &Path) -> Compat { Compat::default() }
	pub fn write(_exe: &Path, _c: &Compat) -> anyhow::Result<()> { Ok(()) }
}

pub mod ctxmenu {
	use std::path::{Path, PathBuf};
	pub const MAX_DEFERRED: usize = 4;

	#[derive(Clone)]
	pub struct ShellIcon {
		pub width: u32,
		pub height: u32,
		pub bgra: Vec<u8>,
		pub monochrome: bool,
	}

	#[derive(Clone)]
	pub struct ShellItem {
		pub id: u32,
		pub label: String,
		pub hint: Option<String>,
		pub mnemonic: Option<char>,
		pub verb: String,
		pub icon: Option<ShellIcon>,
		pub enabled: bool,
		pub checked: bool,
		pub separator: bool,
		pub children: Vec<ShellItem>,
		pub deferred: Option<u8>,
	}

	#[derive(Clone)]
	pub struct ExtraItem {
		pub id: u32,
		pub label: String,
		pub enabled: bool,
	}

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub enum MenuOutcome {
		Dismissed,
		Rename,
		Invoked(String),
		Custom(u32),
		OpenLocation(PathBuf),
		NewFolder,
		NewFile(PathBuf),
	}

	#[derive(Clone)]
	pub enum ShellTarget {
		Items(Vec<PathBuf>),
		One(PathBuf),
		Background(PathBuf),
	}

	pub fn parse_label(S: &str) -> (String, Option<String>, Option<char>) {
		(S.replace('&', ""), None, None)
	}
	pub fn readable_label(Label: &str) -> &str {
		Label
	}
	pub fn build(_owner: isize, _target: &ShellTarget, _extended: bool) -> anyhow::Result<(u64, Vec<ShellItem>)> {
		Ok((0, Vec::new()))
	}
	pub fn build_deferring(_owner: isize, _target: &ShellTarget) -> anyhow::Result<(u64, Vec<ShellItem>)> {
		Ok((0, Vec::new()))
	}
	pub fn fill_deferred(_session: u64) -> anyhow::Result<Vec<(u8, Vec<ShellItem>)>> {
		Ok(Vec::new())
	}
	pub fn invoke(_owner: isize, _session: u64, _id: u32, _screen: (i32, i32)) -> anyhow::Result<MenuOutcome> {
		Ok(MenuOutcome::Dismissed)
	}
	pub fn release(_session: u64) {}
	pub fn invoke_verb(_owner: isize, _target: &ShellTarget, _verb: &str, _screen: (i32, i32)) -> anyhow::Result<()> {
		Ok(())
	}
	pub fn show_for_items(_owner: isize, _paths: &[PathBuf], _pt: (i32, i32), _extended: bool, _extras: &[ExtraItem]) -> anyhow::Result<MenuOutcome> {
		Ok(MenuOutcome::Dismissed)
	}
	pub fn show_for_one(_owner: isize, _path: &Path, _pt: (i32, i32), _extended: bool, _extras: &[ExtraItem]) -> anyhow::Result<MenuOutcome> {
		Ok(MenuOutcome::Dismissed)
	}
	pub fn show_for_background(_owner: isize, _dir: &Path, _pt: (i32, i32), _extended: bool, _extras: &[ExtraItem]) -> anyhow::Result<MenuOutcome> {
		Ok(MenuOutcome::Dismissed)
	}
	pub fn show_simple(_owner: isize, _pt: (i32, i32), _extras: &[ExtraItem]) -> Option<u32> {
		None
	}
}

pub mod default_fm {
	use std::path::PathBuf;

	pub const APP_NAME: &str = "foldwick";
	pub const CLASSES: &str = "";

	#[derive(Debug, Clone)]
	pub struct OtherHandler {
		pub command: String,
		pub program: Option<PathBuf>,
		pub program_exists: bool,
	}

	pub const DESKTOP_ID: &str = "com.foldwick.linux.desktop";

	fn query() -> Option<String> {

		let Out = std::process::Command::new("xdg-mime").args(["query", "default", "inode/directory"]).output().ok()?;
		Some(String::from_utf8_lossy(&Out.stdout).trim().to_string())

	}
	pub fn is_enabled(_classes: &str) -> bool { query().is_some_and(|D| D == DESKTOP_ID) }

	fn installed_entry() -> bool {

		let mut Roots = vec![dirs::data_dir().unwrap_or_default()];
		let Sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
		Roots.extend(Sys.split(':').map(PathBuf::from));
		Roots.iter().any(|D| D.join("applications").join(DESKTOP_ID).is_file())

	}

	pub fn entry_text(Exe: &str) -> String {
		format!(
			"[Desktop Entry]\nType=Application\nName=Foldwick\nGenericName=File Manager\nExec=\"{Exe}\" %U\nIcon=foldwick\nTerminal=false\nCategories=System;FileTools;FileManager;Utility;Core;\nMimeType=inode/directory;\nStartupWMClass=com.foldwick.linux\n"
		)
	}

	pub fn enable(Exe: &str, _classes: &str) -> anyhow::Result<()> {

		let Appimage = std::env::var("APPIMAGE").ok().filter(|V| !V.is_empty());
		let Launch = Appimage.as_deref().unwrap_or(Exe);
		if Appimage.is_some() || !installed_entry() {
			let Dir = dirs::data_dir().ok_or_else(|| anyhow::anyhow!("no data folder"))?.join("applications");
			std::fs::create_dir_all(&Dir)?;
			std::fs::write(Dir.join(DESKTOP_ID), entry_text(Launch))?;
		}
		let IsOk = std::process::Command::new("xdg-mime")
			.args(["default", DESKTOP_ID, "inode/directory"])
			.status()
			.map_err(|E| anyhow::anyhow!("xdg-mime (xdg-utils) could not be started: {E}"))?
			.success();
		anyhow::ensure!(IsOk, "xdg-mime could not set the default file manager");
		let _ = crate::dbus::filemanager1::install_service(Launch);
		crate::dbus::filemanager1::sync_registration(true);
		Ok(())

	}

	pub fn without_us(Text: &str) -> String {

		let mut Out = String::new();
		for Line in Text.lines() {
			if let Some(List) = Line.trim().strip_prefix("inode/directory=").filter(|L| L.split(';').any(|D| D == DESKTOP_ID)) {
				let Rest: Vec<&str> = List.split(';').filter(|D| !D.is_empty() && *D != DESKTOP_ID).collect();
				if Rest.is_empty() {
					continue;
				}
				Out.push_str(&format!("inode/directory={};\n", Rest.join(";")));
				continue;
			}
			Out.push_str(Line);
			Out.push('\n');
		}
		Out

	}

	pub fn disable(_classes: &str) -> anyhow::Result<()> {

		crate::dbus::filemanager1::remove_service();
		crate::dbus::filemanager1::sync_registration(false);
		let Some(path) = dirs::config_dir().map(|D| D.join("mimeapps.list")) else { return Ok(()) };
		let Ok(Text) = std::fs::read_to_string(&path) else { return Ok(()) };
		let New = without_us(&Text);
		if New != Text {
			std::fs::write(&path, New)?;
		}
		Ok(())

	}
	pub fn heal(_exe: &str, _classes: &str) -> bool { false }
	pub fn add_archives(_exe: &str, _classes: &str) -> bool { false }
	pub fn set_app_icon(_icon: Option<&str>, _classes: &str) -> bool { false }
	pub fn forwarded_recently(_arg: &str) -> bool { false }
	pub fn note_forward(_arg: &str) {}
	pub fn other_folder_handler(_classes: &str) -> Option<OtherHandler> { None }
	pub fn take_over_folders(Exe: &str, Classes: &str) -> anyhow::Result<()> { enable(Exe, Classes) }
	pub fn is_shell_place(_arg: &str) -> bool { false }
	pub fn open_place_in_explorer(_arg: &str) -> bool { false }
}

pub mod desktop {
	pub mod cover {
		pub fn is_cover(_hwnd: isize) -> bool { false }
		pub fn activate(_hwnd: isize) {}
	}
	pub mod binwatch {
		use std::path::PathBuf;
		pub fn existing_bin_dirs() -> Vec<PathBuf> { Vec::new() }
	}
	pub mod explorer_icons {
		use std::path::Path;
		pub fn show_back_now() -> bool { false }
		pub fn recover(_record: &Path) {}
	}
	pub mod regnotify {
		use std::sync::Arc;
		pub struct RegWatch;
		pub fn watch_keys_with(_keys: &[&'static str], _subtree: bool, _on_change: Arc<dyn Fn(&'static str) + Send + Sync>) -> RegWatch {
			RegWatch
		}
	}
	pub mod shared_delete {
		pub const ARG: &str = "--delete-shared-desktop";
		pub fn helper_main(_args: &[String]) -> i32 { 0 }
	}
}

pub mod desktop_colour {
	use std::path::Path;
	pub fn give_back(_dir: &Path) -> bool { false }
}

pub mod dialog_reg {
	pub const CLASSES: &str = "";
	pub const DLL_NAME: &str = "foldwick_dialog.so";
	pub fn is_enabled(_classes: &str) -> bool { false }
	pub fn any_ours(_classes: &str) -> bool { false }
	pub fn enable(_dll: &str, _classes: &str) -> anyhow::Result<()> { Ok(()) }
	pub fn disable(_classes: &str) -> anyhow::Result<()> { Ok(()) }
	pub fn point_to(_dll: &str, _classes: &str) -> bool { false }
	pub fn drop_dangling(_classes: &str) -> bool { false }
	pub fn registered_paths(_classes: &str) -> Vec<String> { Vec::new() }
}

pub mod dnd {
	use std::path::{Path, PathBuf};
	use crate::fileops::Transfer;
	pub fn default_transfer(Sources: &[PathBuf], DestDir: &Path, Ctrl: bool, Shift: bool) -> Transfer {

		if Ctrl && !Shift {
			return Transfer::Copy;
		}
		if Shift && !Ctrl {
			return Transfer::Move;
		}
		use std::os::unix::fs::MetadataExt;
		let SameDev = Sources.first().and_then(|S| std::fs::metadata(S).ok()).zip(std::fs::metadata(DestDir).ok())
			.is_some_and(|(A, B)| A.dev() == B.dev());
		if SameDev { Transfer::Move } else { Transfer::Copy }

	}
	#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
	pub struct DropEffect(pub u32);
	pub fn drag_asked() {}
	pub fn our_drag_running() -> bool { false }
	pub fn drag_out(_owner: isize, _ui_thread: u32, _paths: &[PathBuf]) -> anyhow::Result<DropEffect> { Ok(DropEffect(0)) }
	pub fn drag_out_copy_only(_owner: isize, _ui_thread: u32, _paths: &[PathBuf]) -> anyhow::Result<DropEffect> { Ok(DropEffect(0)) }
	pub fn mark_copy_only(_items: &[PathBuf], _for_how_long: std::time::Duration) {}
	pub fn drag_out_deferred(
		_owner: isize,
		_ui_thread: u32,
		_members: Vec<PathBuf>,
		_ready: std::thread::JoinHandle<anyhow::Result<Vec<PathBuf>>>,
		_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
	) -> anyhow::Result<DropEffect> {
		Ok(DropEffect(0))
	}
	pub fn drag_out_large(_owner: isize, _ui_thread: u32, _members: Vec<PathBuf>) -> anyhow::Result<DropEffect> { Ok(DropEffect(0)) }
	pub fn is_invalid_drop(Sources: &[PathBuf], Dest: &Path) -> bool {

		if Sources.is_empty() {
			return true;
		}
		Sources.iter().any(|S| Dest == S || Dest.starts_with(S) || S.parent() == Some(Dest))

	}
	pub fn is_invalid_drop_as(Sources: &[PathBuf], Dest: &Path, Kind: Transfer) -> bool {

		if Sources.is_empty() {
			return true;
		}
		if Sources.iter().any(|S| Dest == S || Dest.starts_with(S)) {
			return true;
		}
		Kind == Transfer::Move && Sources.iter().all(|S| S.parent() == Some(Dest))

	}
	pub fn set_plain_drag(_mode: u8) {}
	pub fn sweep_drag_images() {}
}

pub mod dock {
	pub fn foreground_root() -> isize { 0 }

	pub mod island {
		use super::layout::Rect;
		pub fn make_island(_hwnd: isize) -> anyhow::Result<()> { Ok(()) }
		pub fn make_popup(_hwnd: isize) -> anyhow::Result<()> { Ok(()) }
		pub fn place(_hwnd: isize, _r: Rect) -> bool { false }
		pub fn raise(_hwnd: isize) {}
		pub fn is_above(_above: isize, _below: isize) -> bool { false }
		pub fn set_visible(_hwnd: isize, _visible: bool) {}
		pub fn rect(_hwnd: isize) -> Option<Rect> { None }
	}

	pub mod startlist {
		use std::cmp::Ordering;
		pub fn compare(A: &str, B: &str, _turkish: bool) -> Ordering {
			A.to_lowercase().cmp(&B.to_lowercase())
		}
	}

	pub mod layout {
		pub const LEFT_CENTRE_SPACE: f32 = 34.0;
		#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
		#[serde(rename_all = "lowercase")]
		pub enum DockEdge { #[default] Bottom, Top, Left, Right }
		#[derive(Debug, Clone, Copy, Default)]
		pub struct Rect { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }
		impl Rect {
			pub fn new(Left: i32, Top: i32, Right: i32, Bottom: i32) -> Self {
				Self { left: Left, top: Top, right: Right, bottom: Bottom }
			}
			pub fn from_xywh(X: i32, Y: i32, W: i32, H: i32) -> Self {
				Self { left: X, top: Y, right: X + W, bottom: Y + H }
			}
			pub fn contains(&self, X: i32, Y: i32) -> bool {
				X >= self.left && X < self.right && Y >= self.top && Y < self.bottom
			}
		}
		pub fn set_radius(_r: f32) {}
		pub fn set_edge_gap(_g: f32) {}
		pub fn set_icon_gap(_g: f32) {}
		pub fn margin_bottom() -> f32 { 4.0 }
	}
	pub mod magnify {
		#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
		#[serde(rename_all = "lowercase")]
		pub enum Strength { Off, Subtle, #[default] Full }
	}
	pub mod monitors {
		#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
		#[serde(rename_all = "lowercase")]
		pub enum AppsWhere { #[default] Everywhere, WindowMonitor }
		pub fn monitor_of_window(_hwnd: isize) -> Option<isize> { None }
	}
	pub mod panel {
		use super::layout::Rect;
		pub fn any_button_down() -> bool { false }
		pub fn cursor() -> Option<(i32, i32)> { None }
		pub fn menu_orphaned(_outside: bool, _front_is_ours: bool, _ms: u64) -> bool { false }
		pub fn show_at(_hwnd: isize, _r: Rect) -> bool { false }
		pub fn hide(_hwnd: isize) {}
	}
	pub mod preview {
		pub fn set_size(_scale: f32) {}
	}
	pub mod spring {
		pub fn curve_with(t: f32, _bounce: f32) -> f32 {

			let X = t.clamp(0.0, 1.0);
			1.0 - (1.0 - X).powi(3)

		}
	}
	pub mod startrecent {
		use std::path::PathBuf;
		pub fn recent_dir() -> Option<PathBuf> { crate::recent::dir() }
		pub fn recent_tracking_on() -> bool { true }
	}
	pub mod startuser {
		pub fn current_sid() -> Option<String> { None }
	}
	pub mod status_order {
		pub const DEFAULT: &[&str] = &[];
	}
	pub mod fullscreen {
		pub fn on_monitor(_monitor: super::layout::Rect) -> bool { false }
		pub fn set_ignored_apps(_list: &str) {}
		pub fn is_capture_overlay(_hwnd: isize) -> bool { false }
		pub fn is_capture_window(_hwnd: isize) -> bool { false }
		pub fn foreground_is_fullscreen() -> bool { false }
	}
	pub mod startapps {
		use std::path::{Path, PathBuf};
		pub fn launch(_app: &crate::apps::App) -> anyhow::Result<()> {
			anyhow::bail!("not supported on Linux")
		}
		pub fn location(_app: &crate::apps::App) -> Option<PathBuf> { None }
		pub fn launch_as_admin(_app: &crate::apps::App) -> anyhow::Result<()> {
			anyhow::bail!("not supported on Linux")
		}
		pub fn launch_file_as_admin(_path: &Path) -> anyhow::Result<()> {
			anyhow::bail!("not supported on Linux")
		}
		pub fn is_cancelled(_e: &anyhow::Error) -> bool { false }
	}
	pub mod dragkeys {
		pub fn escape_down() -> bool { false }
	}
	pub mod thin {
		pub const INTENT_SLACK: f32 = 5.0;
		pub const INTENT_MS: u64 = 50;
		#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
		pub struct Intent {
			rest: Option<(i32, i32, u64)>,
		}
		impl Intent {
			pub fn inside(&mut self, Now: u64, X: i32, Y: i32, Slack: i32) -> bool {
				match self.rest {
					Some((Rx, Ry, Since)) if (X - Rx).abs() <= Slack && (Y - Ry).abs() <= Slack => {
						Now.saturating_sub(Since) >= INTENT_MS
					}
					_ => {
						self.rest = Some((X, Y, Now));
						false
					}
				}
			}
			pub fn outside(&mut self) {
				self.rest = None;
			}
		}
	}
}

pub mod engine_guard {
	pub fn shell_present() -> bool { true }
	pub fn not_run_without_shell(_name: &str) -> bool { false }
}

pub mod ethernet {}

pub mod everything {
	use std::collections::HashMap;
	use std::path::{Path, PathBuf};
	pub fn available() -> bool { false }
	pub fn folder_sizes(_dirs: &[PathBuf]) -> HashMap<PathBuf, u64> { HashMap::new() }
	pub fn forget(_parent: &Path) {}
	pub fn search(_pattern: &str, _dirs_only: bool, _max: usize) -> Vec<(PathBuf, bool)> { Vec::new() }
}

pub mod grant_access {
	use std::path::Path;
	#[derive(Clone, Copy, Debug, PartialEq, Eq)]
	pub enum Outcome { Done, Declined, Failed }
	pub fn offered_for(_dir: &Path) -> bool { false }
	pub fn grant_read(_dir: &Path) -> Outcome { Outcome::Failed }
}

pub mod explorer_catch {
	use std::path::PathBuf;
	use std::time::Duration;

	#[derive(Clone, Debug, PartialEq, Eq)]
	pub struct Caught {
		pub folder: PathBuf,
		pub selected: Option<PathBuf>,
	}

	pub fn set(_on: bool, _cb: impl Fn(Caught) + Send + 'static) {}
	pub fn quiet_for(_d: Duration) {}
	pub fn args_for(_c: &Caught) -> Vec<String> { Vec::new() }
}

pub mod extpin {}

pub mod folder_custom {
	use std::path::Path;
	#[derive(Debug, Clone, Default)]
	pub struct FolderIcon {
		pub file: String,
		pub index: i32,
	}
	pub fn expand_env(S: &str) -> String { S.to_string() }
	pub fn folder_icon(_dir: &Path) -> Option<(String, i32)> { None }
	pub fn folder_icon_info(_dir: &Path) -> Option<FolderIcon> { None }
	pub fn pick_icon(_owner: isize, _file: &str, _index: i32) -> Option<(String, i32)> { None }
	pub fn set_folder_icon(_dir: &Path, _icon: Option<(&str, i32)>) -> anyhow::Result<()> { Ok(()) }
	pub fn folder_tags(_dir: &Path) -> Vec<String> { Vec::new() }
	pub fn set_folder_tags(_dir: &Path, _tags: &[String]) -> anyhow::Result<()> { Ok(()) }
	pub fn icon_on_another_computer(_icon: &Path, _from: Option<&Path>) -> bool { false }
}

pub mod ftp {
	use std::path::Path;
	pub fn is_ftp(P: &Path) -> bool {

		let S = P.to_string_lossy().to_ascii_lowercase();
		S.starts_with("ftp://") || S.starts_with("ftps://")

	}
	pub fn is_remote(P: &Path) -> bool {
		is_ftp(P) || crate::sftp::is_sftp(P)
	}
	pub fn list(_url: &str) -> anyhow::Result<Vec<fw_core::Entry>> { anyhow::bail!("FTP not enabled yet") }
	pub fn list_or_ask(Url: &str) -> anyhow::Result<Vec<fw_core::Entry>> { list(Url) }
	#[derive(Debug, Clone)]
	pub struct Question {
		pub url: String,
		pub server: String,
		pub user: Option<String>,
		pub refused: Option<String>,
	}
	impl Question {
		pub fn decode(_error: &str, _url: &str) -> Option<Question> { None }
	}
	pub fn set_login(_url: &str, _user: String, _password: String) {}
	pub fn download(_url: &str, _dest: &Path) -> anyhow::Result<()> { anyhow::bail!("FTP not enabled yet") }
	pub fn download_into(_url: &str, _is_dir: bool, _dest_dir: &Path) -> std::io::Result<std::path::PathBuf> {
		Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "FTP not enabled yet"))
	}
	pub fn upload(_src: &Path, _url: &str) -> anyhow::Result<()> { anyhow::bail!("FTP not enabled yet") }
	pub fn upload_tree(_src: &Path, _url: &str) -> anyhow::Result<()> { anyhow::bail!("FTP not enabled yet") }
	pub fn delete(_url: &str, _is_dir: bool) -> anyhow::Result<()> { anyhow::bail!("FTP not enabled yet") }
	pub fn make_dir(_url: &str, _name: &str) -> anyhow::Result<()> { anyhow::bail!("FTP not enabled yet") }
	pub fn rename(_url: &str, _new_name: &str) -> anyhow::Result<()> { anyhow::bail!("FTP not enabled yet") }
	pub fn wininet_message(E: &anyhow::Error) -> String { E.to_string() }
}

pub mod glass {
	#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
	pub enum CaptureMode { #[default] Off, Affinity, Legacy }
	#[derive(Debug, Clone, PartialEq, Eq, Default)]
	pub enum GlassState { #[default] Off, Starting, Running, Failed(String) }
	#[derive(Debug, Clone, Copy, PartialEq)]
	pub struct LookParams {
		pub frost: f32,
		pub tint: f32,
		pub refraction: f32,
		pub saturation: f32,
	}
	impl LookParams {
		pub const DEFAULT: Self = Self { frost: 0.0, tint: 0.0, refraction: 0.0, saturation: 1.0 };
	}
	pub fn capture_mode() -> CaptureMode { CaptureMode::Off }
	pub fn state(_hwnd: isize) -> GlassState { GlassState::Off }
	pub fn attach(_hwnd: isize, _dark: bool) -> bool { false }
	pub fn detach(_hwnd: isize) {}
	pub fn set_opening(_hwnd: isize, _on: bool) {}
	pub fn set_dark(_hwnd: isize, _dark: bool) {}
	pub fn set_look(_look: LookParams) {}
	pub fn set_freezable(_hwnd: isize, _on: bool) {}
	pub fn set_freeze_when_behind(_on: bool) {}
	pub fn set_flat_maximized(_on: bool) {}
	pub fn set_tint_opacity_override(_opacity: Option<f32>) {}
	pub fn pointer_over(_hwnd: isize) {}
}

pub mod hotkey {
	#[derive(Debug, Clone, PartialEq, Eq)]
	pub enum HotkeyError {
		Invalid,
		Taken,
	}
	impl std::fmt::Display for HotkeyError {
		fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
			write!(F, "{self:?}")
		}
	}
	impl std::error::Error for HotkeyError {}
	pub fn set_handler(_f: impl Fn() + Send + 'static) {}
	pub fn set(_keys: Option<&str>) -> Result<(), HotkeyError> { Ok(()) }
	pub fn set_second_handler(_f: impl Fn() + Send + 'static) {}
	pub fn set_second(_keys: Option<&str>) -> Result<(), HotkeyError> { Ok(()) }
}

pub mod inputlang {
	pub const SETTINGS_ARG: &str = "--ime-settings";
	pub fn settings_helper_main(_args: &[String]) -> i32 { 0 }
}

pub mod internet_shortcut {
	use std::path::Path;
	#[derive(Debug, Clone, Default)]
	pub struct InternetShortcut {
		pub url: String,
		pub icon: Option<(String, i32)>,
	}
	pub fn read(path: &Path) -> Result<InternetShortcut, String> {

		let Txt = std::fs::read_to_string(path).map_err(|E| E.to_string())?;
		let mut Url = String::new();
		let mut IconFile = None;
		let mut IconIndex = 0;
		for Line in Txt.lines() {
			let Trimmed = Line.trim();
			if let Some(U) = Trimmed.strip_prefix("URL=") {
				Url = U.trim().to_string();
			} else if let Some(F) = Trimmed.strip_prefix("IconFile=") {
				let F = F.trim();
				if !F.is_empty() {
					IconFile = Some(F.to_string());
				}
			} else if let Some(I) = Trimmed.strip_prefix("IconIndex=") {
				IconIndex = I.trim().parse::<i32>().unwrap_or(0);
			}
		}
		Ok(InternetShortcut { url: Url, icon: IconFile.map(|F| (F, IconIndex)) })

	}
	pub fn save(path: &Path, _shortcut: &InternetShortcut, Url: &str, Icon: Option<(&str, i32)>) -> Result<InternetShortcut, String> {

		let mut Body = format!("[InternetShortcut]\nURL={Url}\n");
		if let Some((File, Index)) = Icon {
			Body.push_str(&format!("IconFile={File}\nIconIndex={Index}\n"));
		}
		std::fs::write(path, Body).map_err(|E| E.to_string())?;
		Ok(InternetShortcut { url: Url.to_string(), icon: Icon.map(|(F, I)| (F.to_string(), I)) })

	}
}

pub mod journal {}

pub mod jumplist {
	use std::path::{Path, PathBuf};
	pub const NEW_WINDOW_ARG: &str = "--new-window";
	pub type Category = (String, Vec<(String, PathBuf)>);
	pub fn set(_exe: &Path, _tasks: &[(&str, &str)], _categories: &[Category]) -> anyhow::Result<()> { Ok(()) }
}

pub mod jumplists {}

pub mod keys {
	pub fn shift_down() -> bool { false }
	pub fn ctrl_down() -> bool { false }
	pub fn alt_down() -> bool { false }
	pub fn left_button_down() -> bool { false }
	pub fn shifted_char(_vk: u16) -> Option<String> { None }
	pub fn unshifted_char(_vk: u16) -> Option<String> { None }
}

pub mod libraries {
	use std::path::PathBuf;
	#[derive(Debug, Clone)]
	pub struct Library {
		pub file: PathBuf,
		pub name: String,
		pub folders: Vec<PathBuf>,
		pub default_save: Option<PathBuf>,
	}
	pub fn list() -> Vec<Library> { Vec::new() }
	pub fn load(_path: &std::path::Path) -> Option<Library> { None }
}

pub mod localized {
	use std::path::{Path, PathBuf};
	pub fn expand_env(S: &str) -> String { S.to_string() }
	pub fn is_network(P: &Path) -> bool { crate::drives::is_network_path(P) }
	pub fn is_known(_p: &Path) -> bool { false }
	pub fn folder_label(P: &Path, _attrs: Option<u32>) -> Option<std::sync::Arc<str>> { crate::gvfs::mount_label(P).map(Into::into) }
	pub fn label_if_known(P: &Path) -> Option<std::sync::Arc<str>> { crate::gvfs::mount_label(P).map(Into::into) }
	pub fn warm<I: IntoIterator<Item = PathBuf>>(_dirs: I) -> usize { 0 }
}

pub mod menu_theme {
	pub fn set_wanted(_dark: Option<bool>) {}
}

pub mod mft {}

pub mod nameindex {
	use std::path::PathBuf;
	pub fn default_excluded_names() -> &'static [&'static str] {
		&[".git", "node_modules", "target", ".cache", "__pycache__"]
	}
	pub fn set_excluded(Dirs: &[PathBuf]) { crate::indexer::set_excluded(Dirs); }
	pub fn optional_excluded_names() -> &'static [&'static str] { &[] }
	pub fn set_let_in(_names: &[String]) {}
}

pub mod neighbours {
	pub const ARG: &str = "--open-with-folder";
	pub fn helper_main() -> i32 { 0 }
	pub fn opens_in_packaged_app(_p: &std::path::Path) -> bool { false }
	pub fn sort_property(_k: fw_core::sort::SortKey) -> &'static str { "" }
	pub fn launch(_file: &std::path::Path, _prop: &str, _all: bool) -> anyhow::Result<()> { Ok(()) }
}

pub mod netprobe {}

pub mod network {
	use std::path::{Path, PathBuf};
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum LinkType { Wifi, Ethernet, Other }
	#[derive(Debug, Clone)]
	pub struct Share {
		pub name: String,
		pub remark: String,
		pub printer: bool,
	}
	pub fn server_root(_p: &Path) -> Option<String> { None }
	pub fn shares(_server: &str) -> std::io::Result<Vec<Share>> { Ok(Vec::new()) }
	pub fn lan_link() -> Option<(LinkType, u32)> {

		let Routes = std::fs::read_to_string("/proc/net/route").ok()?;
		let Iface = default_route(&Routes)?;
		let Sys = Path::new("/sys/class/net").join(&Iface);
		if Sys.join("wireless").exists() {
			let Out = std::process::Command::new("iw").args(["dev", &Iface, "link"]).output().ok()?;
			return wifi_rate(&String::from_utf8_lossy(&Out.stdout)).map(|M| (LinkType::Wifi, M));
		}
		let Mbps = std::fs::read_to_string(Sys.join("speed")).ok()?.trim().parse::<i64>().ok().filter(|M| *M > 0)?;
		let Kind = if Sys.join("device").exists() { LinkType::Ethernet } else { LinkType::Other };
		Some((Kind, Mbps.min(i64::from(u32::MAX)) as u32))

	}
	fn default_route(Table: &str) -> Option<String> {
		Table.lines().skip(1).map(|L| L.split_whitespace().collect::<Vec<_>>()).find(|F| F.len() > 2 && F[1] == "00000000").map(|F| F[0].to_string())
	}
	fn wifi_rate(Text: &str) -> Option<u32> {

		let Rest = Text.lines().find_map(|L| L.trim().strip_prefix("tx bitrate:"))?;
		let M = Rest.split_whitespace().next()?.parse::<f32>().ok()?;
		(M >= 1.).then_some(M as u32)

	}
	#[cfg(test)]
	#[test]
	fn the_link_is_read_from_the_route_table_and_iw() {

		let Table = "Iface\tDestination\tGateway\tFlags\nwlp3s0\t0044A8C0\t00000000\t0001\nwlp3s0\t00000000\t0144A8C0\t0003\n";
		assert_eq!(default_route(Table).as_deref(), Some("wlp3s0"));
		assert_eq!(default_route("Iface\tDestination\n"), None);
		assert_eq!(wifi_rate("Connected to x\n\trx bitrate: 150.0 MBit/s\n\ttx bitrate: 135.0 MBit/s MCS 6\n"), Some(135));
		assert_eq!(wifi_rate("Not connected.\n"), None);

	}
	pub fn network_shortcuts() -> Vec<(String, PathBuf)> { crate::gvfs::mounts() }
	pub fn map_drive_dialog(_owner: isize) {}
	pub fn disconnect_drive_dialog(_owner: isize) {}
	#[derive(Clone, Copy, Debug, PartialEq, Eq)]
	pub enum NetCmd { SharingCenter, Adapters, Settings, AdvancedSharing, AddLocation }
	pub fn run_net_command(_c: NetCmd) {}
	#[derive(Clone, Debug, PartialEq, Eq)]
	pub enum SignInPlace {
		Drive(char),
		Share(String),
	}
	pub fn sign_in_place(_path: &std::path::Path) -> Option<SignInPlace> { None }
	pub fn sign_in_error(_text: &str) -> bool { false }
	pub fn sign_in_wanted(_path: &std::path::Path, _text: &str) -> bool { false }
	pub fn sign_in(_place: &SignInPlace) -> bool { false }
}

pub mod overlays {
	use std::path::Path;
	use std::sync::Arc;
	use std::sync::atomic::AtomicBool;
	pub fn indexes(_dir: &Path, _names: Vec<String>, _cancel: Arc<AtomicBool>) -> Vec<(String, i32)> { Vec::new() }
	pub fn picture(_index: i32, _size: u32) -> Option<crate::thumbs::Bgra> { None }
}

pub mod syncstatus {
	use std::path::Path;
	use std::sync::Arc;
	use std::sync::atomic::AtomicBool;
	pub fn read(_dir: &Path, _names: Vec<String>, _cancel: Arc<AtomicBool>) -> Vec<(String, fw_core::syncstate::SyncStatus)> { Vec::new() }
}

pub mod pkgverbs {
	use std::path::PathBuf;
	#[derive(Debug, Clone)]
	pub struct IconSpec {
		pub path: PathBuf,
		pub index: Option<i32>,
	}
	#[derive(Debug, Clone)]
	pub struct Shown {
		pub id: usize,
		pub title: String,
		pub icon: Option<IconSpec>,
		pub enabled: bool,
		pub sub: Vec<Shown>,
		pub family: String,
	}
	pub fn is_windows_terminal_family(_family: &str) -> bool { false }
	pub fn for_items(_paths: &[PathBuf], _background: bool) -> Vec<Shown> { Vec::new() }
	pub fn invoke(_id: usize) -> anyhow::Result<()> { Ok(()) }
	pub fn load_icon(_spec: &IconSpec, _size: u32) -> Option<crate::thumbs::Bgra> { None }
}

pub mod press_activate {
	pub fn install(_hwnd: isize) {}
	pub fn press_on_item() {}
}

pub mod preview_host {
	use std::path::Path;
	#[derive(Debug, Clone, Copy, Default)]
	pub struct Colors { pub background: u32, pub text: u32 }
	#[derive(Debug, Clone, Copy, PartialEq, Default)]
	pub struct MediaState {
		pub playing: bool,
		pub position: f64,
		pub duration: f64,
	}
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum MediaEvent { Playing(bool), DoubleClick }
	#[derive(Debug, Clone, PartialEq, Eq)]
	pub enum HandlerLookup {
		Found(u32),
		None,
		EmptyKey { ext: String },
		Unregistered { ext: String, clsid: String },
	}
	pub fn handler_for(_path: &Path) -> Option<u32> { None }
	pub fn lookup_handler(_path: &Path) -> HandlerLookup { HandlerLookup::None }
	pub fn is_playable(_path: &Path) -> bool { false }
	pub fn mf_decodes(_codec: &str) -> bool { false }
	pub fn begin_show(_hwnd: isize) -> u64 { 0 }
	pub fn show_gen(_epoch: u64, _hwnd: isize, _path: &Path, _rect: [i32; 4], _colors: &Colors) -> bool { false }
	pub fn reposition(_rect: [i32; 4]) {}
	pub fn hide() {}
	pub fn release_paths(_paths: &[std::path::PathBuf], _limit: std::time::Duration) -> bool { true }
	pub fn detach_for_hide() {}
	pub fn hide_for_owner(_hwnd: isize) {}
	pub fn detach_from(_hwnd: isize) {}
	pub fn set_media_events(_cb: impl Fn(MediaEvent) + Send + 'static) {}
	pub fn media_play(_hwnd: isize, _path: &Path, _rect: Option<[i32; 4]>) {}
	pub fn media_play_from(_hwnd: isize, _path: &Path, _rect: Option<[i32; 4]>, _from: Option<f64>) {}
	pub fn media_pause() {}
	pub fn media_toggle() -> Option<bool> { None }
	pub fn media_seek(_fraction: f64) {}
	pub fn media_reposition(_rect: [i32; 4]) {}
	pub fn media_state() -> Option<MediaState> { None }
	pub fn media_set_sound(_volume: f32, _muted: bool) {}
}

pub mod recycle_settings {
	pub fn windows_asks_before_recycling() -> bool { false }
	pub struct SystemBinSettings;
	impl fw_core::recycle_bin::BinSettingsStore for SystemBinSettings {
		fn read(&self) -> anyhow::Result<fw_core::recycle_bin::BinSettings> {
			Ok(fw_core::recycle_bin::BinSettings {
				volumes: Vec::new(),
				confirm_delete: false,
				confirm_locked: true,
			})
		}
		fn write(&self, _changes: &fw_core::recycle_bin::Changes) -> anyhow::Result<()> {
			Ok(())
		}
	}
}

pub mod removal {
	pub fn start(_on_eject: impl Fn(char, std::sync::mpsc::Sender<()>) + Send + 'static) {}
	pub fn on_stayed(_f: impl Fn(char) + Send + Sync + 'static) {}
}

pub mod scrollbars {
	pub fn always_shown() -> bool { false }
}

pub mod security {
	use std::ffi::CStr;
	use std::os::unix::fs::{MetadataExt, PermissionsExt};
	use std::path::Path;

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Right { Full, Modify, ReadExecute, List, Read, Write, Special }
	pub const RIGHTS: [Right; 7] = [Right::Full, Right::Modify, Right::ReadExecute, Right::List, Right::Read, Right::Write, Right::Special];
	#[derive(Debug, Clone, Default)]
	pub struct Entry {
		pub name: String,
		pub sid: String,
		pub allow: u32,
		pub deny: u32,
	}
	#[derive(Debug, Clone, Default)]
	pub struct Security {
		pub owner: Option<String>,
		pub group: Option<String>,
		pub uid: u32,
		pub gid: u32,
		pub mode: u32,
		pub entries: Vec<Entry>,
		pub null_dacl: bool,
		pub protected: bool,
	}

	fn user_name(Uid: u32) -> String {

		unsafe {
			let Pw = libc::getpwuid(Uid as libc::uid_t);
			if !Pw.is_null() && !(*Pw).pw_name.is_null() {
				if let Ok(S) = CStr::from_ptr((*Pw).pw_name).to_str() {
					return format!("{S} ({Uid})");
				}
			}
		}
		format!("uid:{Uid}")

	}

	fn group_name(Gid: u32) -> String {

		unsafe {
			let Gr = libc::getgrgid(Gid as libc::gid_t);
			if !Gr.is_null() && !(*Gr).gr_name.is_null() {
				if let Ok(S) = CStr::from_ptr((*Gr).gr_name).to_str() {
					return format!("{S} ({Gid})");
				}
			}
		}
		format!("gid:{Gid}")

	}

	pub fn format_mode(Mode: u32) -> String {

		let Bits = Mode & 0o7777;
		let mut S = String::with_capacity(9);
		for (Shift, Special, Letter) in [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')] {
			S.push(if Bits & (4 << Shift) != 0 { 'r' } else { '-' });
			S.push(if Bits & (2 << Shift) != 0 { 'w' } else { '-' });
			let X = Bits & (1 << Shift) != 0;
			S.push(match (Bits & Special != 0, X) {
				(true, true) => Letter,
				(true, false) => Letter.to_ascii_uppercase(),
				(false, true) => 'x',
				(false, false) => '-',
			});
		}
		format!("{S} ({Bits:04o})")

	}

	#[cfg(test)]
	mod tests {
		use super::format_mode;

		#[test]
		fn the_nine_permission_bits_read_like_ls() {

			assert_eq!(format_mode(0o755), "rwxr-xr-x (0755)");
			assert_eq!(format_mode(0o644), "rw-r--r-- (0644)");
			assert_eq!(format_mode(0), "--------- (0000)");
			assert_eq!(format_mode(0o100644), "rw-r--r-- (0644)");

		}

		#[test]
		fn setuid_setgid_and_sticky_take_the_place_of_x() {

			assert_eq!(format_mode(0o4755), "rwsr-xr-x (4755)", "passwd: setuid with x");
			assert_eq!(format_mode(0o4644), "rwSr--r-- (4644)", "setuid without x is a capital S");
			assert_eq!(format_mode(0o2755), "rwxr-sr-x (2755)");
			assert_eq!(format_mode(0o2745), "rwxr-Sr-x (2745)");
			assert_eq!(format_mode(0o1777), "rwxrwxrwt (1777)", "/tmp");
			assert_eq!(format_mode(0o1776), "rwxrwxrwT (1776)");
			assert_eq!(format_mode(0o7777), "rwsrwsrwt (7777)");

		}
	}

	pub fn read(path: &Path) -> anyhow::Result<Security> {

		let M = std::fs::metadata(path)?;
		let Uid = M.uid();
		let Gid = M.gid();
		let Mode = M.mode() & 0o7777;
		Ok(Security {
			owner: Some(user_name(Uid)),
			group: Some(group_name(Gid)),
			uid: Uid,
			gid: Gid,
			mode: Mode,
			entries: Vec::new(),
			null_dacl: false,
			protected: false,
		})

	}

	pub fn set_mode(path: &Path, Mode: u32) -> anyhow::Result<()> {

		let Perms = std::fs::Permissions::from_mode(Mode & 0o7777);
		std::fs::set_permissions(path, Perms)?;
		Ok(())

	}

	pub fn ticks(_mask: u32, _is_dir: bool) -> Vec<Right> { Vec::new() }
}

pub mod sendto {
	use std::path::PathBuf;
	#[derive(Debug, Clone)]
	pub struct Target {
		pub name: String,
		pub path: PathBuf,
	}
	pub fn folder() -> Option<PathBuf> { None }
	pub fn targets() -> Vec<Target> { Vec::new() }
	pub fn send(_owner: isize, Target: &std::path::Path, Paths: &[PathBuf]) -> anyhow::Result<()> {

		use std::sync::Arc;
		use std::sync::atomic::AtomicBool;
		anyhow::ensure!(Target.is_dir(), "{} is no folder to copy into", Target.display());
		let mut Tracker = crate::fileops::Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false)));
		Tracker.ask = Some(Box::new(|Conflicts| Some(vec![crate::fastcopy::Resolve::KeepBoth; Conflicts.len()])));
		crate::ops::transfer(crate::fileops::Transfer::Copy, Paths, Target, &Tracker)?;
		Ok(())

	}
	pub fn drop_on(_owner: isize, _target: &std::path::Path, _paths: &[PathBuf]) -> anyhow::Result<()> {
		anyhow::bail!("drop_on not implemented on Linux yet")
	}

	#[cfg(test)]
	mod tests {
		#[test]
		fn sending_copies_into_the_drive_and_a_taken_name_keeps_both() {

			let Root = std::env::temp_dir().join(format!("fw-sendto-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&Root);
			let (Here, Stick) = (Root.join("here"), Root.join("stick"));
			std::fs::create_dir_all(Here.join("folder")).unwrap();
			std::fs::create_dir_all(&Stick).unwrap();
			std::fs::write(Here.join("a.txt"), b"new").unwrap();
			std::fs::write(Here.join("folder/inner.txt"), b"x").unwrap();
			std::fs::write(Stick.join("a.txt"), b"old").unwrap();
			super::send(0, &Stick, &[Here.join("a.txt"), Here.join("folder")]).unwrap();
			assert_eq!(std::fs::read(Stick.join("a.txt")).unwrap(), b"old");
			let Names: Vec<String> = std::fs::read_dir(&Stick).unwrap().map(|E| E.unwrap().file_name().to_string_lossy().into_owned()).collect();
			assert_eq!(Names.len(), 3, "{Names:?}");
			assert!(Stick.join("folder/inner.txt").exists() && Here.join("a.txt").exists());
			assert!(super::send(0, &Stick.join("a.txt"), &[Here.join("a.txt")]).is_err());
			std::fs::remove_dir_all(&Root).unwrap();

		}
	}
}

pub mod settingscat {
	use std::path::Path;
	use std::sync::Arc;
	#[derive(Debug, Clone, PartialEq, Eq)]
	pub enum Launch {
		Page(String),
		Control(String),
		Command(String),
		Shell(String),
	}
	impl Launch {
		pub fn encode(&self) -> String { String::new() }
		pub fn decode(_s: &str) -> Option<Launch> { None }
		pub fn is_classic(&self) -> bool { false }
	}
	#[derive(Debug, Clone)]
	pub struct Entry {
		pub name: String,
		pub place: String,
		pub keywords: String,
		pub launch: Launch,
	}
	pub fn get_or_start(_cache_dir: &Path) -> Option<Arc<Vec<Entry>>> { None }
	pub fn open(_l: &Launch) -> anyhow::Result<()> { Ok(()) }
}

pub mod share {
	use std::path::PathBuf;
	pub struct Prepared;
	pub fn prepare(_paths: &[PathBuf]) -> anyhow::Result<Prepared> {
		anyhow::bail!("Windows share sheet is not available on Linux")
	}
	pub fn show(_hwnd: isize, _items: Prepared, _title: &str) -> anyhow::Result<()> { Ok(()) }
}

pub mod shell_switch {
	use std::path::{Path, PathBuf};
	pub fn is_on(_guard: &Path) -> bool { false }
	pub fn set(_guard: &Path, _on: bool) -> anyhow::Result<()> { Ok(()) }
	pub fn guard_next_to(_exe: &Path) -> Option<PathBuf> { None }
	pub fn has_shell_app_runtime() -> bool { false }
}

pub mod shell_window {
	use std::path::{Path, PathBuf};
	use std::time::Duration;
	pub fn wait_for_select(_dir: &Path, _timeout: Duration) -> Option<PathBuf> { None }
}

pub mod shellfolder {
	use std::path::PathBuf;
	pub const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
	pub const NETWORK: &str = "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";
	#[derive(Debug, Clone, PartialEq, Eq)]
	pub struct Place {
		pub parsing: String,
		pub name: String,
		pub fs_path: Option<PathBuf>,
	}
	#[derive(Debug, Clone, PartialEq, Eq)]
	pub struct ShellChild {
		pub name: String,
		pub parsing: String,
		pub is_folder: bool,
		pub fs_path: Option<PathBuf>,
		pub size: Option<u64>,
		pub modified_ms: Option<i64>,
		pub created_ms: Option<i64>,
	}
	pub fn is_namespace_name(_s: &str) -> bool { false }
	pub fn browsable(_s: &str) -> Option<Place> { None }
	pub fn display_name(_parsing: &str) -> Option<String> { None }
	pub fn parent(_parsing: &str) -> Option<Place> { None }
	pub fn devices() -> Vec<ShellChild> { Vec::new() }
	pub fn list(_parsing: &str, _cancel: &dyn Fn() -> bool, _on_batch: &mut dyn FnMut(Vec<ShellChild>)) -> anyhow::Result<usize> { Ok(0) }
	pub fn to_lines(_children: &[ShellChild]) -> String { String::new() }
	pub fn from_lines(_s: &str) -> Vec<ShellChild> { Vec::new() }
	pub fn copy_out(_sources: &[String], _dest: &std::path::Path) -> anyhow::Result<bool> { Ok(false) }
	pub fn open(_parsing: &str) -> anyhow::Result<()> { Ok(()) }
	pub fn last_segment(Parsing: &str) -> &str { Parsing.rsplit('/').next().unwrap_or(Parsing) }
}

pub mod shellhost {
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum ShellMode {
		Explorer,
		Shell,
	}
	pub mod mode {
		use super::ShellMode;
		pub fn detect() -> ShellMode { ShellMode::Explorer }
	}
	pub mod ready {
		pub const VAR: &str = "FOLDWICK_SHELL_READY_EVENT";
	}
}

pub mod shortcut {
	use std::path::{Path, PathBuf};
	#[derive(Debug, Clone, Default, PartialEq, Eq)]
	pub struct ShortcutInfo {
		pub target: PathBuf,
		pub args: String,
		pub working_dir: PathBuf,
		pub icon: String,
		pub icon_index: i32,
	}
	#[derive(Debug, Clone, Default, PartialEq, Eq)]
	pub struct Details {
		pub target: String,
		pub args: String,
		pub working_dir: String,
		pub comment: String,
		pub show: i32,
		pub hotkey: u16,
		pub icon: String,
		pub icon_index: i32,
		pub run_as_admin: bool,
	}
	pub fn resolve(path: &Path) -> anyhow::Result<ShortcutInfo> {

		let Target = std::fs::read_link(path)?;
		Ok(ShortcutInfo { target: Target, ..Default::default() })

	}
	pub fn create(LinkPath: &Path, Target: &Path) -> anyhow::Result<()> {

		std::os::unix::fs::symlink(Target, LinkPath)?;
		Ok(())

	}
	pub fn details(_path: &Path) -> anyhow::Result<Details> { Ok(Details::default()) }
	pub fn save(_path: &Path, _d: &Details) -> anyhow::Result<()> { Ok(()) }
	pub fn hotkey_text(_hotkey: u16) -> String { String::new() }
	pub fn is_access_denied(_err: &anyhow::Error) -> bool { false }
}

pub mod signature {
	use std::path::Path;
	#[derive(Debug, Clone, Default)]
	pub struct Signature {
		pub signer: String,
		pub issuer: String,
		pub digest: String,
		pub timestamp_ms: Option<i64>,
	}
	#[derive(Debug, Clone)]
	pub struct Signatures {
		pub list: Vec<Signature>,
		pub verdict: Result<(), String>,
	}
	impl Default for Signatures {
		fn default() -> Self { Self { list: Vec::new(), verdict: Ok(()) } }
	}
	pub fn read(_path: &Path) -> Option<Signatures> { None }
}

pub mod snip {}

pub mod smart_app_control {
	pub fn is_on() -> bool {
		false
	}
}

pub mod sound {
	pub fn notify() {}
	pub fn error() {}
}

pub mod startup {}

pub mod statepipe {
	use std::time::Duration;
	pub fn pipe_name() -> String { String::new() }
	pub fn serve(_answer: impl Fn() -> String + Send + 'static) -> bool { false }
	pub fn ask(_wait: Duration) -> Option<String> { None }
}

pub mod stayup {}

pub mod switcher {
	pub mod activate {
		pub trait ActivateOps {}
		#[derive(Debug, Clone, Copy, PartialEq, Eq)]
		pub enum Outcome { Done, Gone, Flashed }
		pub struct Win32Ops;
		impl ActivateOps for Win32Ops {}
		pub fn activate(_ops: &mut dyn ActivateOps, _hwnd: isize) -> Outcome { Outcome::Gone }
	}
	pub mod source {
		use std::path::PathBuf;
		pub fn exe_of(_pid: u32) -> Option<PathBuf> { None }
		pub fn is_on_current_virtual_desktop(_h: isize) -> bool { true }
	}
}

pub mod syncroots {
	use std::path::PathBuf;
	#[derive(Debug, Clone)]
	pub struct SyncRoot {
		pub id: String,
		pub name: String,
		pub path: PathBuf,
	}
	impl SyncRoot {
		pub fn shell_item(&self) -> Option<String> { None }
	}
	pub fn list() -> Vec<SyncRoot> { Vec::new() }
	pub fn pinned_folders() -> Vec<SyncRoot> { Vec::new() }
	pub fn without_root_items(Pinned: Vec<SyncRoot>, Roots: &[SyncRoot]) -> Vec<SyncRoot> {
		Pinned.into_iter().filter(|P| !Roots.iter().any(|R| R.path == P.path)).collect()
	}
}

pub mod sysparams {
	pub fn client_area_animation() -> bool { true }
	pub fn snap_to_default_button() -> bool { false }
	pub fn put_pointer_in(_hwnd: isize, _x: i32, _y: i32) -> bool { false }
}

pub mod sysstatus {}
pub mod taskbar_autohide {
	pub const NOTE_FILE: &str = "taskbar-autohide-before";
	pub const RELEASE_ARG: &str = "--release-taskbar-autohide";
}
pub mod taskbar_hide {}

pub mod taskbar_progress {
	#[derive(Debug, Clone, Copy, PartialEq)]
	pub enum State { None, Busy, Normal(f32), Paused(f32), Error(f32) }
	pub fn set(_hwnd: isize, _state: State) {}
}

pub mod tasklist {}
pub mod toasts {}

pub mod tray {
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum TrayEvent { Open, NewWindow, Settings, Quit }
	#[derive(Debug, Clone, Default)]
	pub struct Labels {
		pub tooltip: String,
		pub open: String,
		pub new_window: String,
		pub settings: String,
		pub quit: String,
	}
	pub fn set_handler(_f: impl Fn(TrayEvent) + Send + 'static) {}
	pub fn show(_labels: Labels) {}
	pub fn hide() {}
	pub fn set_icon_file(_file: Option<&str>) {}
	pub fn set_icon_resource(_id: u16) {}
	pub fn notify(Title: &str, Body: &str) {
		let _ = std::process::Command::new("notify-send").args(["--app-name=Foldwick", Title, Body]).spawn();
	}
}

pub mod tray_wire {}
pub mod trayhost {}

pub mod ui_watch {
	pub fn start(_what: &'static str) {}
}

pub mod usn {
	#[derive(Debug, Clone, Copy)]
	pub struct Gap;
}

pub mod vfiles {
	use std::path::{Path, PathBuf};
	use std::sync::atomic::AtomicBool;
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum Clash { KeepBoth, Skip, Replace }
	#[derive(Debug, Clone, Default)]
	pub struct Progress<'a> {
		pub bytes: (u64, u64),
		pub files: (usize, usize),
		pub current: Option<&'a str>,
	}
	#[derive(Debug, Clone, Default)]
	pub struct Pasted {
		pub arrived: Vec<PathBuf>,
		pub failed: usize,
		pub first_error: Option<String>,
		pub cancelled: bool,
	}
	pub fn clipboard_has() -> bool { false }
	pub fn clipboard_clashes(_dest: &Path) -> anyhow::Result<Vec<String>> { Ok(Vec::new()) }
	pub fn paste_clipboard_with(_dest: &Path, _clash: Clash, _progress: &mut dyn FnMut(Progress), _cancel: &AtomicBool) -> anyhow::Result<Pasted> {
		Ok(Pasted::default())
	}
	pub fn drag_paths(_data: *mut std::ffi::c_void, _fetch: bool) -> Option<Vec<PathBuf>> { None }
	pub fn keep_dropped(Paths: Vec<PathBuf>) -> Vec<PathBuf> { Paths }
}

pub mod weather {}

pub mod weather_location {
	pub fn windows_permission_cached() -> bool { false }
}

pub mod winkey {}
pub mod workfit {}

pub mod wsearch {
	use std::path::{Path, PathBuf};
	#[derive(Debug, Clone)]
	pub struct Hit {
		pub path: PathBuf,
		pub entry: fw_core::Entry,
	}
	pub fn is_indexed(_root: &Path) -> bool { false }
	pub fn search(
		_root: &Path,
		_query: &str,
		_max: usize,
		_cancel: &dyn Fn() -> bool,
		_on_batch: &mut dyn FnMut(Vec<Hit>),
	) -> anyhow::Result<u64> {
		Ok(0)
	}
}

pub mod package {
	use std::path::{Path, PathBuf};
	pub fn full_name() -> Option<String> { None }
	pub fn store_update_available() -> anyhow::Result<bool> { Ok(false) }
	pub fn launch_path(Exe: &Path) -> PathBuf {
		appimage_of(Exe, std::env::var_os("APPIMAGE").map(PathBuf::from), std::env::var_os("APPDIR").map(PathBuf::from))
			.unwrap_or_else(|| Exe.to_path_buf())
	}

	fn appimage_of(Exe: &Path, Appimage: Option<PathBuf>, Appdir: Option<PathBuf>) -> Option<PathBuf> {

		let (Appimage, Appdir) = (Appimage?, Appdir?);
		(Exe.starts_with(&Appdir) && Appimage.is_absolute()).then_some(Appimage)

	}

	#[cfg(test)]
	#[test]
	fn an_appimage_is_started_by_its_own_file() {

		let Exe = Path::new("/tmp/.mount_foldwAbc/usr/bin/foldwick");
		let (Image, Dir) = (Some(PathBuf::from("/home/u/foldwick.AppImage")), Some(PathBuf::from("/tmp/.mount_foldwAbc")));
		assert_eq!(appimage_of(Exe, Image.clone(), Dir.clone()), Image);
		assert_eq!(appimage_of(Path::new("/usr/bin/foldwick"), Image.clone(), Dir), None);
		assert_eq!(appimage_of(Exe, None, None), None);

	}
	pub fn is_packaged() -> bool { false }
	pub fn sync_uninstall_check(_needed: bool) {}
}

pub mod folder_procs {
	use std::path::{Path, PathBuf};
	use std::time::Duration;
	pub fn lies_in(Exe: &Path, Dir: &Path) -> bool { Exe.starts_with(Dir) }
	pub fn running_in(_dir: &Path) -> Vec<(u32, PathBuf)> { Vec::new() }
	pub fn end_in(_dir: &Path, _wait: Duration) -> usize { 0 }
}

pub mod holders {
	pub fn own_handles_on(_letter: char) -> Vec<String> { Vec::new() }
	pub fn all_handles_on(_letter: char) -> (Vec<String>, Vec<String>) { (Vec::new(), Vec::new()) }
}

pub mod convert {
	use std::path::{Path, PathBuf};
	use std::sync::atomic::{AtomicBool, Ordering};

	use fw_convert::{Frame, Picture, PictureFormat, PictureOptions};

	pub struct Outcome {
		pub source: PathBuf,
		pub result: anyhow::Result<PathBuf>,
	}

	fn exif_for(Source: &Path, Format: PictureFormat, Options: &PictureOptions) -> Option<Vec<u8>> {

		if Options.metadata == fw_convert::Metadata::Remove || !matches!(Format, PictureFormat::Jpeg | PictureFormat::Png | PictureFormat::Webp) {
			return None;
		}
		fw_convert::read_exif(Source).and_then(|Raw| fw_convert::prepare_exif(&Raw, Options.metadata))

	}

	fn animation(Source: &Path) -> Option<Vec<Frame>> {

		use image::AnimationDecoder as _;
		let Reader = image::ImageReader::open(Source).ok()?.with_guessed_format().ok()?;
		let Format = Reader.format()?;
		let File = Reader.into_inner();
		let Frames = match Format {
			image::ImageFormat::Gif => image::codecs::gif::GifDecoder::new(File).ok()?.into_frames().collect_frames().ok()?,
			image::ImageFormat::Png => image::codecs::png::PngDecoder::new(File).ok()?.apng().ok()?.into_frames().collect_frames().ok()?,
			image::ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(File).ok()?.into_frames().collect_frames().ok()?,
			_ => return None,
		};
		if Frames.len() < 2 {
			return None;
		}
		let (W, H) = Frames.iter().fold((0u32, 0u32), |(W, H), F| {
			(W.max(F.left().saturating_add(F.buffer().width())), H.max(F.top().saturating_add(F.buffer().height())))
		});
		if W == 0 || H == 0 {
			return None;
		}
		let mut Out = Vec::with_capacity(Frames.len());
		let mut Canvas = image::RgbaImage::new(W, H);
		for F in Frames {
			let (Num, Den) = F.delay().numer_denom_ms();
			image::imageops::replace(&mut Canvas, F.buffer(), i64::from(F.left()), i64::from(F.top()));
			Out.push(Frame { width: W, height: H, rgba: Canvas.clone().into_raw(), delay_ms: Num / Den.max(1) });
		}
		Some(Out)

	}

	pub fn picture(Source: &Path, Format: PictureFormat, Options: &PictureOptions) -> anyhow::Result<PathBuf> {

		let Dir = Source.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", Source.display()))?;
		let Name = fw_convert::target_name(Source, Format.ext());
		let Exif = exif_for(Source, Format, Options);
		if !Options.first_frame_only && fw_convert::holds_animation(Format)
			&& let Some(Frames) = animation(Source)
		{
			let Bytes = fw_convert::encode_animation(&Frames, Format, Options)?;
			return Ok(fw_convert::write_new(Dir, &Name, &Bytes)?);
		}
		let Decoded = image::ImageReader::open(Source)?.with_guessed_format()?.decode()?;
		let Rgba = Decoded.to_rgba8();
		let Bytes = fw_convert::encode_picture_with(
			Picture { width: Rgba.width(), height: Rgba.height(), rgba: Rgba.as_raw() },
			Format,
			Options,
			Exif.as_deref(),
		)?;
		Ok(fw_convert::write_new(Dir, &Name, &Bytes)?)

	}

	pub fn pictures(
		Sources: &[PathBuf],
		Format: PictureFormat,
		Options: &PictureOptions,
		Cancel: &AtomicBool,
		Progress: &(dyn Fn(u32, u32, &str) + Sync),
	) -> Vec<Outcome> {

		let Total = Sources.len() as u32;
		let mut Out = Vec::with_capacity(Sources.len());
		for (I, Source) in Sources.iter().enumerate() {
			if Cancel.load(Ordering::Relaxed) {
				break;
			}
			let Result = picture(Source, Format, Options);
			let Name = Source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
			Progress(I as u32 + 1, Total, &Name);
			Out.push(Outcome { source: Source.clone(), result: Result });
		}
		Out

	}

	pub fn pictures_with(
		Sources: &[PathBuf],
		Cancel: &AtomicBool,
		Progress: &(dyn Fn(u32, u32, &str) + Sync),
		Convert: &(dyn Fn(&Path) -> anyhow::Result<PathBuf> + Sync + std::panic::RefUnwindSafe),
	) -> Vec<Outcome> {

		let Total = Sources.len() as u32;
		let mut Out = Vec::with_capacity(Sources.len());
		for (I, Source) in Sources.iter().enumerate() {
			if Cancel.load(Ordering::Relaxed) {
				break;
			}
			let Result = Convert(Source);
			let Name = Source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
			Progress(I as u32 + 1, Total, &Name);
			Out.push(Outcome { source: Source.clone(), result: Result });
		}
		Out

	}

	#[cfg(test)]
	mod tests {
		use std::path::{Path, PathBuf};
		use std::sync::atomic::AtomicBool;

		use fw_convert::{PictureFormat, PictureOptions};

		use super::{picture, pictures};

		fn scratch(Name: &str) -> PathBuf {

			let D = std::env::temp_dir().join(format!("fw-linux-convert-{Name}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&D);
			std::fs::create_dir_all(&D).unwrap();
			D

		}

		fn png(path: &Path, W: u32, H: u32) {
			image::RgbaImage::from_pixel(W, H, image::Rgba([200, 30, 40, 255])).save(path).unwrap();
		}

		fn gif(path: &Path) {

			use image::codecs::gif::GifEncoder;
			let mut Bytes = Vec::new();
			{
				let mut Enc = GifEncoder::new(&mut Bytes);
				for Color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
					let Img = image::RgbaImage::from_pixel(8, 8, image::Rgba(Color));
					Enc.encode_frame(image::Frame::from_parts(Img, 0, 0, image::Delay::from_numer_denom_ms(100, 1))).unwrap();
				}
			}
			std::fs::write(path, Bytes).unwrap();

		}

		#[test]
		fn a_picture_is_converted_next_to_its_original() {

			let D = scratch("one");
			let Src = D.join("photo.png");
			png(&Src, 40, 20);
			let Out = picture(&Src, PictureFormat::Jpeg, &PictureOptions::default()).unwrap();
			assert_eq!(Out.parent(), Some(D.as_path()));
			assert_eq!(Out.file_name().unwrap(), "photo.jpg");
			let Back = image::open(&Out).unwrap();
			assert_eq!((Back.width(), Back.height()), (40, 20));
			assert!(Src.exists(), "the original stays");
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn the_asked_longest_side_is_kept() {

			let D = scratch("side");
			let Src = D.join("big.png");
			png(&Src, 400, 200);
			let Options = PictureOptions { max_side: Some(40), ..Default::default() };
			let Out = picture(&Src, PictureFormat::Png, &Options).unwrap();
			let Back = image::open(&Out).unwrap();
			assert_eq!((Back.width(), Back.height()), (40, 20));
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn an_icon_holds_the_usual_sizes() {

			let D = scratch("ico");
			let Src = D.join("logo.png");
			png(&Src, 300, 150);
			let Out = picture(&Src, PictureFormat::Ico, &PictureOptions::default()).unwrap();
			let Bytes = std::fs::read(&Out).unwrap();
			assert_eq!(&Bytes[..4], [0, 0, 1, 0]);
			let Count = u16::from_le_bytes([Bytes[4], Bytes[5]]);
			assert!(Count >= 4, "an icon of a 300 px picture holds several sizes, not {Count}");
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn an_animated_gif_keeps_its_frames() {

			use image::AnimationDecoder as _;
			let D = scratch("anim");
			let Src = D.join("anim.gif");
			gif(&Src);
			let Out = picture(&Src, PictureFormat::Gif, &PictureOptions::default()).unwrap();
			let Bytes = std::fs::read(&Out).unwrap();
			let Frames = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(Bytes)).unwrap().into_frames().collect_frames().unwrap();
			assert_eq!(Frames.len(), 2);
			let Still = picture(&Src, PictureFormat::Gif, &PictureOptions { first_frame_only: true, ..Default::default() }).unwrap();
			let Bytes = std::fs::read(&Still).unwrap();
			let Frames = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(Bytes)).unwrap().into_frames().collect_frames().unwrap();
			assert_eq!(Frames.len(), 1);
			let _ = std::fs::remove_dir_all(&D);

		}

		#[test]
		fn a_batch_reports_each_file_and_stops_when_cancelled() {

			let D = scratch("batch");
			for N in ["a.png", "b.png", "c.png"] {
				png(&D.join(N), 10, 10);
			}
			let Sources = [D.join("a.png"), D.join("b.png"), D.join("c.png")];
			let Seen = std::sync::Mutex::new(Vec::new());
			let Progress = |Done: u32, Total: u32, Name: &str| Seen.lock().unwrap().push((Done, Total, Name.to_string()));
			let Out = pictures(&Sources, PictureFormat::Jpeg, &PictureOptions::default(), &AtomicBool::new(false), &Progress);
			assert_eq!(Out.len(), 3);
			assert!(Out.iter().all(|o| o.result.is_ok()));
			assert_eq!(Seen.lock().unwrap().len(), 3);
			assert_eq!(Seen.lock().unwrap().last().unwrap(), &(3, 3, "c.png".to_string()));
			let Seen = std::sync::Mutex::new(Vec::new());
			let Progress = |Done: u32, Total: u32, Name: &str| Seen.lock().unwrap().push((Done, Total, Name.to_string()));
			let Out = pictures(&Sources, PictureFormat::Jpeg, &PictureOptions::default(), &AtomicBool::new(true), &Progress);
			assert!(Out.is_empty());
			assert!(Seen.lock().unwrap().is_empty());
			let _ = std::fs::remove_dir_all(&D);

		}
	}
}

pub mod convert_audio {
	pub use crate::ffmpeg_audio::convert_file;
}

pub mod convert_video {
	pub use crate::ffmpeg_video::{Reporter, Stopped, available, run};
	pub fn encoders() -> fw_convert::Encoders { fw_convert::Encoders::default() }
	pub fn encoders_cached() -> fw_convert::Encoders { fw_convert::Encoders::default() }
	pub fn default_options() -> fw_convert::VideoOptions { fw_convert::VideoOptions::default() }
}

pub mod thumb_disk {
	use std::path::{Path, PathBuf};
	use std::sync::Arc;
	use crate::thumbs::Bgra;

	#[derive(Clone, Debug, PartialEq, Eq, Hash)]
	pub struct Key;
	pub struct Store;

	pub fn configure(_dir: Option<PathBuf>, _enabled: bool, _limit_mb: u64) {}
	pub fn store() -> Option<Arc<Store>> { None }
	pub fn usage() -> Option<(u64, u64)> { None }
	pub fn clear_async(_dir: Option<PathBuf>) {}
	pub fn key_for(_path: &Path, _px: u32, _fit: u32, _kind: u8) -> Option<(Arc<Store>, Key)> { None }
	pub fn get_safe(_store: &Store, _key: &Key) -> Option<Bgra> { None }
	pub fn put_safe(_store: &Store, _key: &Key, _b: &Bgra) {}
}

pub mod wt_profiles {
	use crate::thumbs::Bgra;
	#[derive(Clone)]
	pub struct Profile {
		pub name: String,
		pub id: String,
		pub unique_name: bool,
		pub icon: Option<Bgra>,
	}
	pub fn profiles(_px: u32) -> Vec<Profile> { Vec::new() }
}

pub mod cursor_blur {
	pub const ARG: &str = "--cursor-blur";
	pub const MIN_LENGTH: u8 = 10;
	pub const MAX_LENGTH: u8 = 150;

	#[derive(Clone, Copy, Debug, PartialEq, Eq)]
	pub struct Params {
		pub opacity: u8,
		pub length: u8,
		pub min_speed: u8,
		pub hide: bool,
		pub hide_speed: u8,
		pub blur: bool,
		pub shake: bool,
	}

	impl Default for Params {
		fn default() -> Self {
			Self {
				opacity: 50,
				length: 25,
				min_speed: 29,
				hide: true,
				hide_speed: 30,
				blur: true,
				shake: false,
			}
		}
	}
}

pub mod fp_guard {
	pub fn install() {}
	pub fn taken_away() -> u32 { 0 }
}

pub mod remote {
	use std::path::{Path, PathBuf};

	use crate::sftp;

	fn is_sftp(Url: &str) -> bool { sftp::is_sftp(Path::new(Url)) }
	fn unsupported() -> std::io::Error {
		std::io::Error::new(std::io::ErrorKind::Unsupported, "FTP is not implemented on Linux yet")
	}

	pub fn delete(Url: &str, IsDir: bool) -> std::io::Result<()> { if is_sftp(Url) { sftp::delete(Url, IsDir) } else { Err(unsupported()) } }
	pub fn rename(Url: &str, NewName: &str) -> std::io::Result<()> { if is_sftp(Url) { sftp::rename(Url, NewName) } else { Err(unsupported()) } }
	pub fn make_dir(DirUrl: &str, Name: &str) -> std::io::Result<()> { if is_sftp(DirUrl) { sftp::make_dir(DirUrl, Name) } else { Err(unsupported()) } }
	pub fn new_file(DirUrl: &str, Name: &str) -> std::io::Result<()> { if is_sftp(DirUrl) { sftp::new_file(DirUrl, Name) } else { Err(unsupported()) } }
	pub fn download(Url: &str, Dest: &Path) -> std::io::Result<()> { if is_sftp(Url) { sftp::download(Url, Dest) } else { Err(unsupported()) } }
	pub fn download_into(Url: &str, IsDir: bool, DestDir: &Path) -> std::io::Result<PathBuf> {
		if is_sftp(Url) { sftp::download_into(Url, IsDir, DestDir) } else { Err(unsupported()) }
	}
	pub fn download_checked(Url: &str, IsDir: bool, DestDir: &Path, Stop: &dyn Fn() -> bool) -> std::io::Result<sftp::Fetched> {
		if is_sftp(Url) { sftp::download_checked(Url, IsDir, DestDir, Stop) } else { Err(unsupported()) }
	}
	pub fn list(Url: &str) -> std::io::Result<Vec<fw_core::Entry>> { if is_sftp(Url) { sftp::list(Url) } else { Err(unsupported()) } }
	pub fn upload_tree_as(Local: &Path, DirUrl: &str, Name: &str) -> std::io::Result<()> {
		if is_sftp(DirUrl) { sftp::upload_tree_as(Local, DirUrl, Name) } else { Err(unsupported()) }
	}
	pub fn same_name(DirUrl: &str, A: &str, B: &str) -> bool {
		if is_sftp(DirUrl) { A == B } else { A.to_lowercase() == B.to_lowercase() }
	}
	pub fn kept_name(Name: &str, IsDir: bool, Taken: &dyn Fn(&str) -> bool) -> String {

		let (Stem, Ext) = match Name.rfind('.') {
			Some(I) if I > 0 && !IsDir => (&Name[..I], &Name[I..]),
			_ => (Name, ""),
		};
		(2..).map(|N| format!("{Stem} ({N}){Ext}")).find(|C| !Taken(C)).expect("a free name")

	}
	pub fn upload(Local: &Path, DirUrl: &str) -> std::io::Result<()> { if is_sftp(DirUrl) { sftp::upload(Local, DirUrl) } else { Err(unsupported()) } }
	pub fn upload_tree(Local: &Path, DirUrl: &str) -> std::io::Result<()> { if is_sftp(DirUrl) { sftp::upload_tree(Local, DirUrl) } else { Err(unsupported()) } }
}

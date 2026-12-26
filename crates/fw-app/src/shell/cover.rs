use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::*;
use fw_core::desktop::corners;
use fw_core::desktop::cover::geometry::{TRIMMED_ROWS, cover_rect};
use fw_core::desktop::cover::plan::{self, Debounce, Have, Op, Want};
use fw_core::desktop::geom::Rect;
use fw_core::desktop::grid::{IconSize, Spacing, metrics_spaced};
use fw_core::desktop::import::{Assumption, ImportFailure, RawPosition, RawView, convert_with};
use fw_core::desktop::items::{ItemChange, Visibility};
use fw_core::desktop::layout::MonitorSpec;
use fw_core::desktop::store::Store;
use fw_core::desktop::virtuals::VirtualKind;
use fw_core::desktop::wallpaper::Wallpaper;
use fw_win::desktop::monitors::{self, MonitorInfo};
use fw_win::desktop::wallwatch::{Follower, SystemWatch, WallpaperReader};

use super::desktop::shared::{Peers, SharedStore};
use super::desktop::source::{self, Backend, Loaded};
use super::desktop::{DesktopView, Hosted};
use crate::settings::Settings;

const IMPORT_RETRY: Duration = Duration::from_millis(400u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportOutcome {
	NotNeeded(&'static str),
	Imported { fit: usize, total: usize },
	Failed(String),
}

pub fn import_once(store: &mut Store, scratch: bool, Specs: &[MonitorSpec], Read: impl FnOnce() -> Result<Vec<RawPosition>, ImportFailure>) -> ImportOutcome {
	import_view_once(store, scratch, Specs, || Read().map(RawView::from))
}

pub fn import_view_once(store: &mut Store, scratch: bool, Specs: &[MonitorSpec], Read: impl FnOnce() -> Result<RawView, ImportFailure>) -> ImportOutcome {

	if let Some(Why) = no_import(store, scratch) {
		return ImportOutcome::NotNeeded(Why);
	}
	match Read() {
		Ok(View) => take_view(store, Specs, &View),
		Err(E) => ImportOutcome::Failed(E.to_string()),
	}

}

pub fn import_at_start(store: &mut Store, scratch: bool, Asked: bool, Screens: impl FnMut() -> Vec<MonitorSpec>, Read: impl FnMut() -> Result<RawView, ImportFailure>, Wait: impl FnMut()) -> ImportOutcome {

	let WasImported = store.imported_from_explorer;
	if Asked {
		store.imported_from_explorer = false;
	}
	let Outcome = match no_import(store, scratch) {
		Some(Why) => ImportOutcome::NotNeeded(Why),
		None => match read_on_steady_screens(Screens, Read, Wait) {
			Ok((Specs, View)) => take_view(store, &Specs, &View),
			Err(Why) => ImportOutcome::Failed(Why),
		},
	};
	if Asked && !matches!(Outcome, ImportOutcome::Imported { .. }) {
		store.imported_from_explorer = WasImported;
	}
	Outcome

}

fn no_import(store: &Store, scratch: bool) -> Option<&'static str> {

	if scratch {
		return Some("a scratch folder (or a protected Desktop) has nothing to import");
	}
	if store.imported_from_explorer {
		return Some("already imported (or the layout was arranged here)");
	}
	store.blocked().map(|_| "the layout file is not writable")

}

fn read_on_steady_screens(mut Screens: impl FnMut() -> Vec<MonitorSpec>, mut Read: impl FnMut() -> Result<RawView, ImportFailure>, mut Wait: impl FnMut()) -> Result<(Vec<MonitorSpec>, RawView), String> {

	for Attempt in 0..3u32 {
		if Attempt > 0 {
			Wait();
		}
		let Before = Screens();
		let View = Read().map_err(|E| E.to_string())?;
		if !Before.is_empty() && Screens() == Before {
			return Ok((Before, View));
		}
	}
	Err("the screens did not hold still while Explorer was asked".to_string())

}

fn take_view(store: &mut Store, Specs: &[MonitorSpec], View: &RawView) -> ImportOutcome {

	let Before = store.spacing;
	let PrimaryScale = Specs.iter().find(|M| M.primary).or(Specs.first()).map_or(100, |M| M.scale_percent);
	if let Some(Sp) = View.spacing.zip(View.icon_px).and_then(|(s, Icon)| Spacing::from_view(s, Icon, PrimaryScale)) {
		store.set_spacing(Some(Sp));
	}
	let Step = View.icon_px.filter(|Icon| (16..=256).contains(Icon)).map_or_else(|| store.icon_size_step(), |Icon| IconSize::from_px(Icon as u32));
	let spacing = store.spacing;
	match convert_with(&View.positions, Specs, &|Pct| metrics_spaced(Step, Pct, spacing), Assumption::default()) {
		Ok(c) => {
			store.set_icon_size(Step);
			store.import_positions(Specs, &c.assignments, false);
			ImportOutcome::Imported { fit: c.fit, total: c.total }
		}
		Err(E) => {
			store.set_spacing(Before);
			ImportOutcome::Failed(E.to_string())
		}
	}

}

pub fn logical_bounds(rect: Rect, Scale: f32) -> (f32, f32, f32, f32) {

	let s = if Scale.is_finite() && Scale > 0.0 { Scale } else { 1.0 };
	(rect.left as f32 / s, rect.top as f32 / s, rect.width() as f32 / s, rect.height() as f32 / s)

}

pub fn is_same_display(Logical: (f32, f32, f32, f32), M: &MonitorInfo) -> bool {

	let s = M.dpi as f32 / 96.0;
	let (X, Y, W, H) = logical_bounds(M.rect, s);
	(Logical.0 - X).abs() < 1.5 && (Logical.1 - Y).abs() < 1.5 && (Logical.2 - W).abs() < 1.5 && (Logical.3 - H).abs() < 1.5

}

pub const ENV_REAL_DESKTOP: &str = "FOLDWICK_COVER_REAL_DESKTOP";

pub fn real_desktop_guard(DesktopDirGiven: bool, ConfigDirSet: bool, EnvNames: &[String], RealOk: bool) -> Option<String> {

	if RealOk || DesktopDirGiven {
		return None;
	}
	let Own = super::desktop::args::ENV_DIR;
	if let Some(Stray) = EnvNames.iter().find(|N| {
		let Up = N.to_ascii_uppercase();
		Up.starts_with("FOLDWICK_DESKTOP") && Up != Own
	}) {
		return Some(format!("{Stray} is set but the variable that is read is {Own}"));
	}
	ConfigDirSet.then(|| format!("FOLDWICK_CONFIG_DIR is set (a test copy) and {Own} is not"))

}

pub fn only_these_left<T: PartialEq>(Open: &[T], Panels: &[T], Covers: &[T]) -> bool {
	Open.iter().all(|W| Panels.contains(W) || Covers.contains(W))
}

pub fn window_ids(Cx: &App) -> Vec<WindowId> {
	Cx.try_global::<CoverHost>().map(|H| H.windows.iter().map(|W| W.handle.window_id()).collect()).unwrap_or_default()
}

pub fn refresh_dock_windows(Cx: &mut App) {

	let Covers = window_ids(Cx);
	if Covers.is_empty() {
		Cx.refresh_windows();
		return;
	}
	for W in Cx.windows() {
		if !Covers.contains(&W.window_id()) {
			let _ = W.update(Cx, |_, Window, _| Window.refresh());
		}
	}

}

fn want_of(M: &MonitorInfo) -> Want {
	Want { key: M.device_key.clone(), rect: M.rect, scale_percent: M.scale_percent, work: M.work }
}

struct Ready {
	loaded: Loaded,
	names: Vec<(VirtualKind, String)>,
	copied: bool,
}

enum Event {
	Loaded(Box<Ready>),
	Items(Vec<ItemChange>),
	Wallpaper { wp: Box<Wallpaper>, rewritten: bool },
	ZMoved,
}

struct CoverWindow {
	key: String,
	handle: WindowHandle<DesktopView>,
	view: Entity<DesktopView>,
	hwnd: isize,
	seen: Have,
	live_active: bool,
}

struct Shared {
	template: Backend,
	store: SharedStore,
	peers: Peers,
	note: Option<String>,
	names: Vec<(VirtualKind, String)>,
}

struct CoverHost {
	generation: u64,
	live_wallpaper: bool,
	live_watch_running: bool,
	app_watch_running: bool,
	windows: Vec<CoverWindow>,
	shared: Option<Shared>,
	wallpaper: Option<Wallpaper>,
	started: Instant,
	debounce: Debounce,
	debounce_running: bool,
	_follower: Follower,
	_zwatch: Option<fw_win::desktop::cover::ZWatch>,
}

pub(crate) fn cover_background(LiveWallpaper: bool) -> WindowBackgroundAppearance {
	if LiveWallpaper { WindowBackgroundAppearance::Transparent } else { WindowBackgroundAppearance::Opaque }
}

impl Global for CoverHost {}

static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn choose_wallpaper(Route: fw_core::desktop::cover::bare::Route, Com: Option<Wallpaper>, LastCom: &mut Option<Wallpaper>, Registry: impl FnOnce() -> Wallpaper) -> Wallpaper {

	use fw_core::desktop::cover::bare::Route;
	match Route {
		Route::ComThenRegistry => match Com {
			Some(W) if !W.monitors.is_empty() => {
				*LastCom = Some(W.clone());
				W
			}
			_ => LastCom.clone().unwrap_or_else(Registry),
		},
		Route::RegistryOnly => {
			*LastCom = None;
			Registry()
		}
	}

}

#[derive(Default)]
struct SystemWallpaper {
	last_com: std::sync::Mutex<Option<Wallpaper>>,
}

impl WallpaperReader for SystemWallpaper {
	fn read(&self) -> Wallpaper {

		let Infos = monitors::list();
		let Route = fw_core::desktop::cover::bare::route_for(fw_win::desktop::bare::state_now());
		let Reg = Arc::new(fw_win::desktop::registry::SystemRegistry);
		let Com = if matches!(Route, fw_core::desktop::cover::bare::Route::ComThenRegistry) {
			fw_win::desktop::wallpaper::read_com(Reg.clone()).ok()
		} else {
			None
		};
		let mut Last = self.last_com.lock().unwrap_or_else(|P| P.into_inner());
		choose_wallpaper(Route, Com, &mut Last, || fw_win::desktop::wallpaper::current_via(fw_core::desktop::cover::bare::Route::RegistryOnly, Reg, &monitors::device_rects(&Infos)))

	}
}

pub fn on_settings(Cx: &mut App) {

	if Cx.try_global::<Settings>().is_some_and(super::desktop::choices::update_from_settings)
		&& let Some(Items) = Cx.try_global::<CoverHost>().and_then(|H| H.shared.as_ref()).map(|s| super::desktop::source::SharedItems(s.template.items.0.clone()))
	{
		let Spawned = std::thread::Builder::new().name("fw-desktop-icons".into()).spawn(move || Items.reread());
		if let Err(E) = Spawned {
			log::warn!("cover: could not start the system icons' refresh: {E}");
		}
	}
	let Views: Vec<_> = Cx.try_global::<CoverHost>().map_or_else(Vec::new, |H| H.windows.iter().map(|W| W.view.clone()).collect());
	for V in Views {
		V.update(Cx, |_, Cx| Cx.notify());
	}
	sync_corner_patches(Cx);
	let want = Cx.try_global::<Settings>().is_some_and(|s| crate::dock::parts::runs(s, crate::dock::parts::Part::Desktop));
	match (want, Cx.has_global::<CoverHost>()) {
		(true, false) => start(Cx),
		(false, true) => stop(Cx),
		(true, true) => sync_live_wallpaper(Cx),
		(false, false) => {}
	}

}

fn sync_live_wallpaper(Cx: &mut App) {

	let Live = Cx.try_global::<Settings>().is_some_and(|s| s.desktop_live_wallpaper);
	let HostChanged = fw_win::desktop::wallhost::sync(Live);
	let Some(Prev) = Cx.try_global::<CoverHost>().map(|H| H.live_wallpaper) else { return };
	if Prev != Live {
		Cx.global_mut::<CoverHost>().live_wallpaper = Live;
		if Live {
			ensure_live_watch(Cx);
		} else {
			Cx.global::<CoverHost>()._follower.poke(fw_win::desktop::wallwatch::Cause::Manual);
		}
	}
	sync_live_monitors(Cx);
	if Prev != Live || HostChanged {
		Cx.foreground_executor()
			.spawn(async {
				fw_win::desktop::cover::reinsert_all();
			})
			.detach();
	}

}

fn sync_live_monitors(Cx: &mut App) -> bool {

	let Some(LiveEnabled) = Cx.try_global::<CoverHost>().map(|H| H.live_wallpaper) else { return false };
	let Rects = if LiveEnabled { fw_win::desktop::wallhost::active_wallpaper_rects() } else { Vec::new() };
	let mut Updates: Vec<(WindowHandle<DesktopView>, Entity<DesktopView>, bool)> = Vec::new();
	let mut AnyActive = false;
	let mut ReturnedToStatic = false;
	{
		let Host = Cx.global_mut::<CoverHost>();
		for W in &mut Host.windows {
			let Active = LiveEnabled && fw_win::desktop::wallhost::monitor_has_live_wallpaper(W.seen.rect, &Rects);
			AnyActive |= Active;
			if W.live_active != Active {
				W.live_active = Active;
				if !Active {
					ReturnedToStatic = true;
				}
				Updates.push((W.handle, W.view.clone(), Active));
			}
		}
	}
	if !Updates.is_empty() {
		if log::log_enabled!(log::Level::Info) {
			let Live = Updates.iter().filter(|U| U.2).count();
			log::info!("desktop cover: {} cover(s) changed, {Live} now see-through for a live wallpaper; {}", Updates.len(), fw_win::desktop::wallhost::describe_attached().join(" | "));
		}
		for (Handle, View, Active) in Updates {
			let Bg = cover_background(Active);
			let _ = Handle.update(Cx, |_, Window, _| {
				Window.set_background_appearance(Bg);
				Window.refresh();
			});
			View.update(Cx, |V, Cx| V.set_live_active(Active, Cx));
		}
		if ReturnedToStatic && let Some(Host) = Cx.try_global::<CoverHost>() && Host.wallpaper.is_none() {
			Host._follower.poke(fw_win::desktop::wallwatch::Cause::Manual);
		}
		sync_corner_patches(Cx);
	}
	follow_explorer_icons(AnyActive);
	AnyActive

}

fn explorer_icons_record() -> Option<std::path::PathBuf> {
	crate::settings::app_dir().map(|D| D.join(fw_win::desktop::explorer_icons::RECORD_FILE))
}

fn follow_explorer_icons(SeeThrough: bool) {

	let Record = explorer_icons_record();
	if SeeThrough {
		fw_win::desktop::explorer_icons::hide(Record.as_deref());
	} else {
		fw_win::desktop::explorer_icons::show_back(Record.as_deref());
	}

}

pub fn recover_explorer_icons() {
	if let Some(Record) = explorer_icons_record() {
		fw_win::desktop::explorer_icons::recover(&Record);
	}
}

fn ensure_live_watch(Cx: &mut App) {

	let Some((Generation, Live, Running)) = Cx.try_global::<CoverHost>().map(|H| (H.generation, H.live_wallpaper, H.live_watch_running)) else {
		return;
	};
	if !Live || Running {
		return;
	}
	Cx.global_mut::<CoverHost>().live_watch_running = true;
	Cx.spawn(async move |Cx| {
		let mut LastEpoch = fw_win::desktop::wallhost::spawn_epoch();
		let mut Burst: u8 = 10;
		loop {
			let Wait = Cx.update(|Cx| {
				let Some(Host) = Cx.try_global::<CoverHost>() else { return None };
				if Host.generation != Generation || !Host.live_wallpaper {
					if Host.generation == Generation {
						Cx.global_mut::<CoverHost>().live_watch_running = false;
					}
					return None;
				}
				let AnyActive = sync_live_monitors(Cx);
				let Ep = fw_win::desktop::wallhost::spawn_epoch();
				if Ep != LastEpoch {
					LastEpoch = Ep;
					Burst = 10;
				}
				if Burst > 0 {
					Burst -= 1;
					Some(Duration::from_millis(200))
				} else if AnyActive {
					Some(Duration::from_millis(1000))
				} else {
					Some(Duration::from_millis(500))
				}
			});
			match Wait {
				Some(D) => Cx.background_executor().timer(D).await,
				None => break,
			}
		}
	})
	.detach();

}

fn app_watch_wanted(Cx: &App) -> bool {
	Cx.try_global::<Settings>().is_some_and(|s| !s.desktop_live_wallpaper && !s.live_wallpaper_offered)
}

fn app_watch_wait(Looks: u32) -> Duration {
	if Looks < 24 { Duration::from_secs(5) } else { Duration::from_secs(60) }
}

fn ensure_app_watch(Cx: &mut App) {

	let Some((Generation, Running)) = Cx.try_global::<CoverHost>().map(|H| (H.generation, H.app_watch_running)) else { return };
	if Running || !app_watch_wanted(Cx) {
		return;
	}
	Cx.global_mut::<CoverHost>().app_watch_running = true;
	Cx.spawn(async move |Cx| {
		let mut Looks = 0u32;
		loop {
			let GoOn = Cx.update(|Cx| {
				let Ours = Cx.try_global::<CoverHost>().is_some_and(|H| H.generation == Generation);
				let Wanted = Ours && app_watch_wanted(Cx);
				if Ours && !Wanted {
					Cx.global_mut::<CoverHost>().app_watch_running = false;
				}
				Wanted
			});
			if !GoOn {
				break;
			}
			let Found = Cx.background_executor().spawn(async { fw_win::desktop::wallhost::wallpaper_app_running() }).await;
			if let Some(App) = Found {
				Cx.update(|Cx| {
					if app_watch_wanted(Cx) {
						log::info!("cover: {App} runs: live wallpaper support turned on by itself");
						crate::settings::update(Cx, |s| {
							s.desktop_live_wallpaper = true;
							s.live_wallpaper_offered = true;
							s.live_wallpaper_notice_due = true;
						});
						sync_live_wallpaper(Cx);
					}
				});
				continue;
			}
			Looks += 1;
			Cx.background_executor().timer(app_watch_wait(Looks)).await;
		}
	})
	.detach();

}

pub fn shell_changed(Cx: &mut App) {

	let Some(_) = Cx.try_global::<CoverHost>() else { return };
	let Live = Cx.try_global::<Settings>().is_some_and(|s| s.desktop_live_wallpaper);
	if fw_win::shellhost::mode::hide_app_runtime_desktop() {
		log::info!("shell: ShellAppRuntime's desktop window was shown, hidden again");
	}
	let HostChanged = fw_win::desktop::wallhost::sync(Live);
	Cx.global::<CoverHost>()._follower.poke(fw_win::desktop::wallwatch::Cause::Manual);
	Cx.foreground_executor()
		.spawn(async move {
			let Placed = fw_win::desktop::bare::shell_changed();
			if HostChanged && !Placed {
				fw_win::desktop::cover::reinsert_all();
			}
		})
		.detach();
	sync_live_monitors(Cx);
	sync_corner_patches(Cx);

}

pub fn layout_changed(Cx: &mut App) {

	let Some(Host) = Cx.try_global::<CoverHost>() else { return };
	let Now = Host.started.elapsed().as_millis() as u64;
	let Running = Host.debounce_running;
	let Host = Cx.global_mut::<CoverHost>();
	Host.debounce.poke(Now);
	if Running {
		return;
	}
	Host.debounce_running = true;
	Cx.spawn(async move |Cx| {
		loop {
			let Wait = Cx.update(debounce_step);
			match Wait {
				Some(Ms) => Cx.background_executor().timer(Duration::from_millis(Ms.max(10))).await,
				None => break,
			}
		}
	})
	.detach();

}

fn debounce_step(Cx: &mut App) -> Option<u64> {

	let Host = Cx.try_global::<CoverHost>()?;
	let Now = Host.started.elapsed().as_millis() as u64;
	if !Host.debounce.pending() {
		Cx.global_mut::<CoverHost>().debounce_running = false;
		return None;
	}
	if Host.debounce.due(Now) {
		let H = Cx.global_mut::<CoverHost>();
		H.debounce.done();
		H.debounce_running = false;
		reconcile(Cx);
		return None;
	}
	Host.debounce.wait_ms(Now)

}

fn start(Cx: &mut App) {

	super::desktop::init(Cx);
	let Generation = GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
	let (Tx, Rx) = futures::channel::mpsc::unbounded::<Event>();

	let EnvDir = std::env::var(super::desktop::args::ENV_DIR).ok();
	let Names: Vec<String> = std::env::vars_os().filter_map(|(K, _)| K.into_string().ok()).collect();
	let ConfigDirSet = std::env::var_os("FOLDWICK_CONFIG_DIR").is_some_and(|D| !D.is_empty());
	let RealOk = std::env::var_os(ENV_REAL_DESKTOP).is_some_and(|V| V == "1");
	let Guard = real_desktop_guard(EnvDir.as_deref().is_some_and(|D| !D.trim().is_empty()), ConfigDirSet, &Names, RealOk);
	if let Some(Why) = &Guard {
		log::warn!("cover: the real Desktop stays read-only: {Why}");
	}
	let mut Args = super::desktop::args::parse(&[], EnvDir.as_deref());
	Args.writable = Guard.is_none();
	let settings = Cx.global::<Settings>();
	let CopyWindows = settings.desktop_copy_windows;
	let visibility = Visibility { show_hidden: settings.show_hidden, show_system: settings.show_system_files, dot_hidden: false, hide_names: crate::settings::hide_names(settings) };
	let ConfigDir = crate::settings::app_dir();

	let LoadTx = Tx.clone();
	let Spawned = std::thread::Builder::new().name("fw-cover-load".into()).spawn(move || {
		let ChangeTx = parking_lot::Mutex::new(LoadTx.clone());
		let mut loaded = source::load(&Args, visibility, ConfigDir, move |c| {
			let _ = ChangeTx.lock().unbounded_send(Event::Items(c));
		});
		let scratch = loaded.backend.is_scratch();
		let (User, Public) = (fw_win::desktop::items::user_desktop_dir(), fw_win::desktop::items::public_desktop_dir());
		let Screens = || monitors::list().iter().map(|M| M.spec()).collect::<Vec<_>>();
		let Read = || fw_win::desktop::import::read_explorer_positions(User.clone(), Public.clone()).map(|P| RawView { positions: P.positions, spacing: P.spacing, icon_px: P.icon_px });
		let Outcome = import_at_start(&mut loaded.store, scratch || loaded.backend.read_only, CopyWindows, Screens, Read, || std::thread::sleep(IMPORT_RETRY));
		let Copied = CopyWindows && matches!(Outcome, ImportOutcome::Imported { .. });
		match &Outcome {
			ImportOutcome::Imported { fit: Fit, total: Total } => log::info!("cover: imported the positions of {Fit} of {Total} icons from Explorer"),
			ImportOutcome::Failed(Why) => log::warn!("cover: Explorer's icon positions were not imported: {Why}"),
			ImportOutcome::NotNeeded(Why) => log::info!("cover: no import: {Why}"),
		}
		let Names = fw_win::sta::call(Duration::from_secs(5), || VirtualKind::ALL.iter().filter_map(|K| fw_win::shellfolder::display_name(&K.parsing_name()).map(|N| (*K, N))).collect::<Vec<_>>()).unwrap_or_default();
		let _ = LoadTx.unbounded_send(Event::Loaded(Box::new(Ready { loaded, names: Names, copied: Copied })));
	});
	if let Err(E) = Spawned {
		log::error!("cover: could not start the loader: {E}");
		crate::dock::parts_status::note(crate::dock::parts::Part::Desktop, Some(crate::dock::parts::Why::NotStarted));
		return;
	}
	crate::dock::parts_status::note(crate::dock::parts::Part::Desktop, None);

	let WallTx = parking_lot::Mutex::new(Tx.clone());
	let Follower = Follower::start(&SystemWatch::standard(), Arc::new(SystemWallpaper::default()), Arc::new(fw_win::desktop::wallpaper::DiskStamper), Duration::from_millis(400), move |Wp, Changed| {
		let _ = WallTx.lock().unbounded_send(Event::Wallpaper { wp: Box::new(Wp), rewritten: Changed.rewritten });
	});
	let ZTx = parking_lot::Mutex::new(Tx.clone());
	let Zwatch = match fw_win::desktop::cover::ZWatch::start(move || {
		let _ = ZTx.lock().unbounded_send(Event::ZMoved);
	}) {
		Ok(Z) => Some(Z),
		Err(E) => {
			log::warn!("cover: the z-order watch did not start (Show Desktop will not bring the windows back): {E:#}");
			None
		}
	};
	let LiveWallpaper = Cx.try_global::<Settings>().is_some_and(|s| s.desktop_live_wallpaper);
	fw_win::desktop::wallhost::sync(LiveWallpaper);
	super::timing::mark("desktop: cover mode starts (its windows are made next)");
	if fw_win::shellhost::mode::hide_app_runtime_desktop() {
		log::info!("shell: ShellAppRuntime's desktop window hidden");
	}
	fw_win::desktop::bare::begin();
	Cx.set_global(CoverHost {
		generation: Generation,
		live_wallpaper: LiveWallpaper,
		live_watch_running: false,
		app_watch_running: false,
		windows: Vec::new(),
		shared: None,
		wallpaper: None,
		started: Instant::now(),
		debounce: Debounce::new(400u64, 2_500u64),
		debounce_running: false,
		_follower: Follower,
		_zwatch: Zwatch,
	});
	if LiveWallpaper {
		ensure_live_watch(Cx);
	}
	ensure_app_watch(Cx);
	log::info!("cover: on (generation {Generation})");
	drive(Rx, Generation, Cx);

}

fn drive(mut Rx: UnboundedReceiver<Event>, Generation: u64, Cx: &mut App) {
	Cx.spawn(async move |Cx| {
		while let Some(Ev) = Rx.next().await {
			let Alive = Cx.update(|Cx| match Cx.try_global::<CoverHost>() {
				Some(H) if H.generation == Generation => {
					on_event(Ev, Cx);
					true
				}
				_ => false,
			});
			if !Alive {
				break;
			}
		}
	})
	.detach();
}

fn on_event(Ev: Event, Cx: &mut App) {
	match Ev {
		Event::Loaded(R) => {
			let Ready { loaded, names: Names, copied: Copied } = *R;
			let Loaded { backend, store, outcome: Outcome, note: Note } = loaded;
			let LayoutNote = match Outcome {
				fw_core::desktop::store::LoadOutcome::Recovered { .. } => Some(crate::t!("Yerleşim dosyası okunamadı; yenisi kullanılıyor").to_string()),
				fw_core::desktop::store::LoadOutcome::Newer { .. } | fw_core::desktop::store::LoadOutcome::Unreadable { .. } => {
					Some(crate::t!("Yerleşim dosyası kaydedilmeyecek (daha yeni bir sürümden ya da okunamıyor)").to_string())
				}
				_ => None,
			};
			if let Some(N) = &Note {
				log::warn!("cover: {N}");
			}
			let Protected = backend.read_only && !backend.is_scratch();
			let Note = LayoutNote
				.or(Note.map(|_| crate::t!("İstenen klasör kullanılmadı; gerçek masaüstü korumalı gösteriliyor").to_string()))
				.or(Protected.then(|| crate::t!("Gerçek masaüstü korumalı: deneme kopyasına FOLDWICK_DESKTOP_DIR verilmedi").to_string()));
			let Host = Cx.global_mut::<CoverHost>();
			Host.shared = Some(Shared { template: backend, store: SharedStore::new(store), peers: Peers::default(), note: Note, names: Names });
			reconcile(Cx);
			if Copied {
				crate::settings::update(Cx, |s| s.desktop_copy_windows = false);
			}
		}
		Event::Items(Changes) => {
			for V in views(Cx) {
				V.update(Cx, |V, Cx| V.items_changed(Changes.clone(), Cx));
			}
		}
		Event::Wallpaper { wp: Wp, rewritten: Rewritten } => {
			let Wp = *Wp;
			Cx.global_mut::<CoverHost>().wallpaper = Some(Wp.clone());
			for V in views(Cx) {
				V.update(Cx, |V, Cx| V.wallpaper_changed(Wp.clone(), Rewritten, Cx));
			}
		}
		Event::ZMoved => {
			Cx.foreground_executor()
				.spawn(async {
					fw_win::desktop::cover::reinsert_if_needed();
				})
				.detach();
		}
	}
}

fn views(Cx: &App) -> Vec<Entity<DesktopView>> {
	Cx.try_global::<CoverHost>().map(|H| H.windows.iter().map(|W| W.view.clone()).collect()).unwrap_or_default()
}

fn reconcile(Cx: &mut App) {

	let Infos = monitors::list();
	let Some(Host) = Cx.try_global::<CoverHost>() else { return };
	if Host.shared.is_none() {
		return;
	}
	let want: Vec<Want> = Infos.iter().map(want_of).collect();
	let Have: Vec<Have> = Host.windows.iter().map(|W| W.seen.clone()).collect();
	let Ops = plan::reconcile(&Have, &want);
	if Ops.is_empty() {
		return;
	}
	log::info!("cover: {} monitor(s), {} change(s)", Infos.len(), Ops.len());
	for Op in &Ops {
		match Op {
			Op::Remove(Key) => remove(Key, Cx),
			Op::Create(Key) => {
				if let Some(I) = Infos.iter().position(|M| &M.device_key == Key) {
					create(&Infos, I, Cx);
				}
			}
			Op::Place(Key) => {
				if let Some(M) = Infos.iter().find(|M| &M.device_key == Key) {
					place_again(M, Cx);
				}
			}
			Op::Relayout(Key) => {
				if let Some(M) = Infos.iter().find(|M| &M.device_key == Key)
					&& let Some(W) = Cx.global_mut::<CoverHost>().windows.iter_mut().find(|W| &W.key == Key)
				{
					W.seen = Have { key: Key.clone(), rect: M.rect, scale_percent: M.scale_percent, work: M.work };
				}
			}
		}
	}
	if let Some(Shared) = Cx.try_global::<CoverHost>().and_then(|H| H.shared.as_ref()) {
		Shared.peers.prune();
	}
	let List: Vec<(String, Entity<DesktopView>)> = Cx.global::<CoverHost>().windows.iter().map(|W| (W.key.clone(), W.view.clone())).collect();
	for (Key, V) in List {
		V.update(Cx, |V, Cx| V.monitors_changed(Infos.clone(), &Key, Cx));
	}
	if Ops.iter().any(|Op| !matches!(Op, Op::Relayout(_)))
		&& let Some(Host) = Cx.try_global::<CoverHost>()
	{
		Host._follower.poke(fw_win::desktop::wallwatch::Cause::Manual);
		fw_win::desktop::wallhost::sync_geometry();
	}
	sync_live_monitors(Cx);
	sync_corner_patches(Cx);

}

fn sync_corner_patches(Cx: &mut App) {

	let Radius = Cx.try_global::<Settings>().map_or(0, |s| i32::from(s.desktop_corner_radius));
	let Shell = fw_win::shellhost::mode::detect() == fw_win::shellhost::ShellMode::Shell;
	let Bare = fw_win::desktop::bare::state_now() == fw_core::desktop::cover::bare::State::Bare || Shell;
	let Some(Host) = Cx.try_global::<CoverHost>() else { return };
	for W in &Host.windows {
		let Rects = match row_patch(W.live_active, Shell, Bare) {
			RowPatch::None => Vec::new(),
			RowPatch::WholeRow => corners::bottom_rows(W.seen.rect, TRIMMED_ROWS),
			RowPatch::Corners => {
				let Px = (Radius as f32 * W.seen.scale_percent as f32 / 100.0).round() as i32;
				corners::bottom_patches(W.seen.rect, Px, TRIMMED_ROWS)
			}
		};
		fw_win::desktop::cornerpatch::set(W.hwnd, &Rects);
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowPatch {
	None,
	WholeRow,
	Corners,
}

fn row_patch(Live: bool, Shell: bool, Bare: bool) -> RowPatch {

	if Live && !Shell {
		return RowPatch::None;
	}
	if Bare { RowPatch::WholeRow } else { RowPatch::Corners }

}

fn display_of(M: &MonitorInfo, Cx: &App) -> Option<DisplayId> {
	Cx.displays().into_iter().find(|D| {
		let B = D.bounds();
		is_same_display((f32::from(B.origin.x), f32::from(B.origin.y), f32::from(B.size.width), f32::from(B.size.height)), M)
	})
	.map(|D| D.id())
}

static REOPEN_TRIES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn reopen_later(Cx: &mut App) {

	let Attempt = REOPEN_TRIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	let Some(Ms) = fw_win::dock::monitors::reopen_delay_ms(Attempt) else {
		log::error!("cover: giving up on the window that could not be opened, until the monitors change");
		return;
	};
	Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_millis(Ms)).await;
		Cx.update(reconcile);
	})
	.detach();

}

fn create(Infos: &[MonitorInfo], Index: usize, Cx: &mut App) {

	let M = &Infos[Index];
	let Scale = M.dpi as f32 / 96.0;
	let (X, Y, W, H) = logical_bounds(cover_rect(M.rect), Scale);
	let Display = display_of(M, Cx);
	let Some(Host) = Cx.try_global::<CoverHost>() else { return };
	let Some(Shared) = Host.shared.as_ref() else { return };
	let Hosted = Hosted {
		backend: Arc::new(Shared.template.with_monitors(Infos.to_vec(), Index)),
		store: Shared.store.clone(),
		peers: Shared.peers.clone(),
		note: Shared.note.clone(),
		wallpaper: Host.wallpaper.clone(),
		virtual_names: Shared.names.clone(),
	};
	let LiveActive = Host.live_wallpaper && fw_win::desktop::wallhost::monitor_has_live_wallpaper(M.rect, &fw_win::desktop::wallhost::active_wallpaper_rects());
	let Opts = WindowOptions {
		window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(X), px(Y)), size(px(W), px(H))))),
		display_id: Display,
		titlebar: None,
		focus: false,
		show: false,
		kind: WindowKind::PopUp,
		is_movable: false,
		is_resizable: false,
		is_minimizable: false,
		window_background: cover_background(LiveActive),
		inactive_frame_interval: None,
		..Default::default()
	};
	let Handle = match Cx.open_window_sync(Opts, move |_, Cx| {
		Cx.new(|Cx| {
			let mut V = DesktopView::hosted(Hosted, Cx);
			V.set_live_active(LiveActive, Cx);
			V
		})
	}) {
		Ok(H) => H,
		Err(E) => {
			log::error!("cover: cannot open a window for a monitor: {E:#}");
			reopen_later(Cx);
			return;
		}
	};
	REOPEN_TRIES.store(0, std::sync::atomic::Ordering::Relaxed);
	let Ok(Hwnd) = Handle.update(Cx, |_, Window, _| crate::look::window::hwnd_of(Window)) else { return };
	let Ok(View) = Handle.entity(Cx) else { return };
	let Seen = Have { key: M.device_key.clone(), rect: M.rect, scale_percent: M.scale_percent, work: M.work };
	Cx.global_mut::<CoverHost>().windows.push(CoverWindow { key: M.device_key.clone(), handle: Handle, view: View.clone(), hwnd: Hwnd, seen: Seen, live_active: LiveActive });
	let rect = M.rect;
	Cx.spawn(async move |Cx| {
		match fw_win::desktop::cover::prepare(Hwnd) {
			Ok(()) => {
				if !fw_win::desktop::cover::place(Hwnd, rect) {
					log::warn!("cover: Windows refused to place the window of a monitor");
				}
			}
			Err(E) => log::error!("cover: {E:#}"),
		}
		Cx.update(|Cx| {
			View.update(Cx, |V, _| V.set_window(Hwnd));
			sync_corner_patches(Cx);
		});
	})
	.detach();

}

fn place_again(M: &MonitorInfo, Cx: &mut App) {

	let Some(W) = Cx.global_mut::<CoverHost>().windows.iter_mut().find(|W| W.key == M.device_key) else { return };
	W.seen = Have { key: M.device_key.clone(), rect: M.rect, scale_percent: M.scale_percent, work: M.work };
	let (Hwnd, rect) = (W.hwnd, M.rect);
	Cx.foreground_executor()
		.spawn(async move {
			fw_win::desktop::cover::place(Hwnd, rect);
		})
		.detach();
	sync_corner_patches(Cx);

}

fn remove(Key: &str, Cx: &mut App) {

	let Some(Host) = Cx.try_global::<CoverHost>() else { return };
	let Some(I) = Host.windows.iter().position(|W| W.key == Key) else { return };
	let W = Cx.global_mut::<CoverHost>().windows.remove(I);
	let _ = W.handle.update(Cx, |_, Window, _| Window.remove_window());

}

pub fn stop(Cx: &mut App) {

	if !Cx.has_global::<CoverHost>() {
		return;
	}
	let Host = Cx.remove_global::<CoverHost>();
	crate::dock::parts_status::note(crate::dock::parts::Part::Desktop, None);
	for W in &Host.windows {
		let _ = W.handle.update(Cx, |_, Window, _| Window.remove_window());
	}
	fw_win::desktop::cover::set_raised(false);
	fw_win::desktop::wallhost::stop();
	fw_win::desktop::bare::end();
	follow_explorer_icons(false);
	drop(Host);
	log::info!("cover: off");

}

#[cfg(test)]
mod tests {
	use super::{ImportOutcome, MonitorInfo, MonitorSpec, Rect, RawPosition, RawView, ImportFailure, RowPatch, Spacing, Store, Settings, app_watch_wait, import_at_start, import_once, import_view_once, is_same_display, logical_bounds, row_patch};
	use super::source::Mode;
	use fw_core::desktop::geom::Size;
	use fw_core::desktop::items::ItemId;

	fn spec(Device: &str, W: u32, H: u32) -> MonitorSpec {
		MonitorSpec { device: Device.into(), size: Size::new(W, H), scale_percent: 100, work: Rect::new(0, 0, W as i32, H as i32), primary: true, rect: Rect::new(0, 0, W as i32, H as i32) }
	}
	fn raw(Name: &str, X: i32, Y: i32) -> RawPosition {
		RawPosition { id: ItemId::user(Name), x: X, y: Y }
	}

	#[test]
	fn the_real_desktop_is_not_writable_for_a_test_copy_that_was_not_given_its_scratch_folder_right() {

		use super::real_desktop_guard as guard;
		let Names = |V: &[&str]| V.iter().map(|s| s.to_string()).collect::<Vec<_>>();
		assert_eq!(guard(false, false, &Names(&["PATH", "USERNAME"]), false), None);
		assert_eq!(guard(true, true, &Names(&["FOLDWICK_DESKTOP_DIR"]), false), None);
		assert!(guard(false, true, &Names(&["PATH"]), false).is_some());
		for Typo in ["FOLDWICK_DESKTOPDIR", "foldwick_desktop_folder", "FOLDWICK_DESKTOP_DIRR"] {
			assert!(guard(false, false, &Names(&[Typo]), false).is_some(), "{Typo}");
		}
		assert_eq!(guard(false, false, &Names(&["FOLDWICK_DESKTOP_DIR"]), false), None);
		assert_eq!(guard(false, true, &Names(&["FOLDWICK_DESKTOPDIR"]), true), None);
		assert!(!super::ENV_REAL_DESKTOP.to_ascii_uppercase().starts_with("FOLDWICK_DESKTOP"), "the explicit switch is not caught by the typo rule");

	}

	#[test]
	fn a_protected_desktop_is_not_imported_into() {

		let mut s = Store::default();
		let Out = import_once(&mut s, true, &[spec("A", 1920, 1080)], || panic!("a protected Desktop asks nobody"));
		assert!(matches!(Out, ImportOutcome::NotNeeded(_)));
		assert!(!s.is_dirty());

	}

	#[test]
	fn the_dock_has_nothing_left_to_show_when_only_panels_and_cover_windows_are_open() {

		use super::only_these_left;
		assert!(only_these_left(&[10, 20, 21], &[10], &[20, 21]));
		assert!(only_these_left(&[20, 21], &[], &[20, 21]), "covers alone");
		assert!(only_these_left::<u32>(&[], &[10], &[]), "nothing open");
		assert!(!only_these_left(&[1, 10, 20], &[10], &[20]));
		assert!(!only_these_left(&[10, 20, 21], &[10], &[]), "what the rule said when covers were not told apart");

	}

	#[test]
	fn the_import_takes_explorers_own_spacing_so_rows_of_99_become_neighbouring_rows() {

		let Specs = [spec("A", 1920, 1080)];
		let View = || RawView { positions: vec![raw("a", 13, 2), raw("b", 13, 101), raw("c", 13, 200), raw("d", 13, 299), raw("e", 88, 2)], spacing: Some((75, 99)), icon_px: Some(48) };
		let mut s = Store::default();
		let Out = import_view_once(&mut s, false, &Specs, || Ok(View()));
		assert!(matches!(Out, ImportOutcome::Imported { fit: 5, total: 5 }), "{Out:?}");
		assert_eq!(s.spacing, Some(Spacing::WINDOWS_11));
		let Cells = |s: &Store| {
			let L = s.layouts.values().next().unwrap().values().next().unwrap();
			["a", "b", "c", "d", "e"].map(|N| { let Slot = &L.items[ItemId::user(N).as_str()]; (Slot.col, Slot.row) })
		};
		assert_eq!(Cells(&s), [(0, 0), (0, 1), (0, 2), (0, 3), (1, 0)], "one row each, no gap");
		assert_eq!(s.metrics_at(100).pitch_y, 99);

		let mut Bare = Store::default();
		import_view_once(&mut Bare, false, &Specs, || Ok(RawView { spacing: None, icon_px: None, ..View() }));
		assert_eq!(Bare.spacing, None);
		assert_eq!(Cells(&Bare), [(0, 0), (0, 1), (0, 2), (0, 4), (1, 0)], "what the first version did");

		let mut Refused = Store::default();
		let Out = import_view_once(&mut Refused, false, &Specs, || Ok(RawView { positions: vec![raw("a", 90_000, 90_000)], spacing: Some((123, 147)), icon_px: Some(96) }));
		assert!(matches!(Out, ImportOutcome::Failed(_)));
		assert_eq!(Refused.spacing, None);
		assert_eq!(Refused.icon_size, 48);
		assert!(!Refused.imported_from_explorer);

		let mut Big = Store::default();
		let mut Hi = spec("A", 2880, 1620);
		Hi.scale_percent = 150;
		import_view_once(&mut Big, false, &[Hi], || Ok(RawView { positions: vec![raw("a", 20, 3)], spacing: Some((113, 149)), icon_px: Some(48) }));
		assert_eq!(Big.spacing, Some(Spacing::WINDOWS_11));
		assert_eq!(Big.icon_size, 48);

		let mut Small = Store::default();
		import_view_once(&mut Small, false, &Specs, || Ok(RawView { positions: vec![raw("a", 13, 2)], spacing: Some((59, 83)), icon_px: Some(32) }));
		assert_eq!(Small.icon_size, 32);
		assert_eq!(Small.spacing, Some(Spacing { icon: 32, x: 59, y: 83 }));

	}

	#[test]
	fn the_first_start_takes_explorers_positions_once() {

		let mut s = Store::default();
		let Specs = [spec("A", 1920, 1080)];
		let Out = import_once(&mut s, false, &Specs, || Ok(vec![raw("a", 75, 0), raw("b", 150, 150)]));
		assert!(matches!(Out, ImportOutcome::Imported { fit: 2, total: 2 }), "{Out:?}");
		assert!(s.imported_from_explorer && s.is_dirty());
		let Out = import_once(&mut s, false, &Specs, || panic!("must not ask Explorer again"));
		assert!(matches!(Out, ImportOutcome::NotNeeded(_)));

	}

	#[test]
	fn a_screen_that_arrives_while_explorer_is_asked_gets_its_icons() {

		let One = vec![spec("A", 1920, 1080)];
		let mut Second = spec("B", 1920, 1080);
		Second.primary = false;
		Second.rect = Rect::new(1920, 0, 3840, 1080);
		let Two = vec![spec("A", 1920, 1080), Second];
		let View = || RawView::from(vec![raw("a", 0, 0), raw("b", 1920, 0)]);
		let mut Lists = vec![One.clone(), Two.clone(), Two.clone(), Two.clone()].into_iter();
		let mut Reads = 0;
		let mut s = Store::default();
		let Out = import_at_start(&mut s, false, false, || Lists.next().unwrap(), || { Reads += 1; Ok(View()) }, || {});
		assert!(matches!(Out, ImportOutcome::Imported { fit: 2, total: 2 }), "{Out:?}");
		assert_eq!(Reads, 2);
		assert!(s.layouts.contains_key("B"));

		let mut N = 0;
		let mut s = Store::default();
		let Out = import_at_start(&mut s, false, false, || { N += 1; if N % 2 == 0 { Two.clone() } else { One.clone() } }, || Ok(View()), || {});
		assert!(matches!(Out, ImportOutcome::Failed(_)), "{Out:?}");
		assert!(s.layouts.is_empty() && !s.imported_from_explorer && !s.is_dirty());

	}

	#[test]
	fn a_requested_copy_that_fails_leaves_the_layout_as_it_was() {

		let Specs = vec![spec("A", 1920, 1080)];
		let mut s = Store::default();
		import_once(&mut s, false, &Specs, || Ok(vec![raw("a", 75, 0)]));
		let Before = s.clone();
		let Out = import_at_start(&mut s, false, true, || Specs.clone(), || Err(ImportFailure::TimedOut), || {});
		assert!(matches!(Out, ImportOutcome::Failed(_)), "{Out:?}");
		assert_eq!(s, Before);
		let Out = import_at_start(&mut s, false, true, || Specs.clone(), || Ok(RawView::from(vec![raw("a", 150, 150)])), || {});
		assert!(matches!(Out, ImportOutcome::Imported { .. }), "{Out:?}");
		assert!(s.imported_from_explorer && s.layouts != Before.layouts);

	}

	#[test]
	fn a_scratch_desktop_never_asks_explorer() {

		let mut s = Store::default();
		let Out = import_once(&mut s, true, &[spec("A", 1920, 1080)], || panic!("a scratch folder is not Explorer's desktop"));
		assert!(matches!(Out, ImportOutcome::NotNeeded(_)));
		assert!(!s.imported_from_explorer && !s.is_dirty());

	}

	#[test]
	fn a_failure_leaves_the_store_alone_and_lets_the_next_start_try_again() {

		let Specs = [spec("A", 1920, 1080)];
		for Why in [ImportFailure::NoExplorerDesktop, ImportFailure::TimedOut, ImportFailure::NoItems, ImportFailure::Com("x".into())] {
			let mut s = Store::default();
			let Out = import_once(&mut s, false, &Specs, || Err(Why.clone()));
			assert!(matches!(Out, ImportOutcome::Failed(_)), "{Why:?}");
			assert!(!s.imported_from_explorer && !s.is_dirty());
		}
		let mut s = Store::default();
		let Out = import_once(&mut s, false, &Specs, || Ok(vec![raw("a", 90_000, 90_000), raw("b", 80_000, 1)]));
		assert!(matches!(Out, ImportOutcome::Failed(_)), "{Out:?}");
		assert!(!s.imported_from_explorer);

	}

	#[test]
	fn a_layout_file_that_cannot_be_written_is_not_imported_into() {

		let Dir = std::env::temp_dir().join(format!("fw-cover-blocked-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Path = Dir.join("l.json");
		std::fs::write(&Path, r#"{"version": 99}"#).unwrap();
		let (mut s, _) = Store::load(&Path);
		assert!(s.blocked().is_some());
		let Out = import_once(&mut s, false, &[spec("A", 1920, 1080)], || panic!("not asked"));
		assert!(matches!(Out, ImportOutcome::NotNeeded(_)));
		let _ = std::fs::remove_dir_all(Dir);

	}

	#[test]
	fn logical_bounds_divide_by_the_monitors_own_scale() {

		assert_eq!(logical_bounds(Rect::new(0, 0, 2560, 1439), 1.0), (0.0, 0.0, 2560.0, 1439.0));
		assert_eq!(logical_bounds(Rect::new(3000, -600, 4500, 1000), 1.5), (2000.0, -400.0, 1000.0, 1066.6666));
		assert_eq!(logical_bounds(Rect::new(0, 0, 100, 100), 0.0), (0.0, 0.0, 100.0, 100.0), "a nonsense scale is 1");

	}

	fn info(rect: Rect, Dpi: u32) -> MonitorInfo {
		MonitorInfo { device_key: "m".into(), adapter_name: String::new(), rect, work: rect, primary: false, dpi: Dpi, scale_percent: (Dpi * 100 + 48) / 96 }
	}

	#[test]
	fn a_toolkit_display_is_matched_to_its_monitor_by_its_logical_bounds() {

		let Portrait = info(Rect::new(2560, -618, 4000, 1942), 96);
		assert!(is_same_display((2560.0, -618.0, 1440.0, 2560.0), &Portrait));
		assert!(!is_same_display((0.0, 0.0, 2560.0, 1440.0), &Portrait));
		let Scaled = info(Rect::new(3000, -600, 4500, 1000), 144);
		assert!(is_same_display((2000.0, -400.0, 1000.0, 1066.7), &Scaled));

	}

	#[test]
	fn the_desktop_comes_with_the_dock_switch_unless_its_own_value_holds_it_off() {

		use crate::dock::parts::{Part, runs};
		assert!(!runs(&Settings::default(), Part::Desktop));
		assert!(!runs(&Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap(), Part::Desktop), "a file from before the dock: off with the dock");
		let On = Settings { dock_enabled: true, ..Default::default() };
		assert!(runs(&On, Part::Desktop));
		let Back = Settings::parse_lenient_pub(&toml::to_string_pretty(&On).unwrap()).unwrap();
		assert!(runs(&Back, Part::Desktop));
		assert!(!runs(&Settings::parse_lenient_pub("dock_enabled = true\nshell_desktop_cover = false\n").unwrap(), Part::Desktop));
		assert!(!runs(&Settings::parse_lenient_pub("dock_enabled = true\nshell_desktop_cover = \"evet\"\n").unwrap(), Part::Desktop));

	}

	#[test]
	fn the_scratch_rule_applies_to_cover_mode_and_the_real_desktop_is_writable_only_when_no_folder_was_asked_for() {

		use super::source::{read_only_for, resolve_mode};
		use crate::shell::desktop::PreviewArgs;
		let Dir = std::env::temp_dir().join(format!("fw-cover-scratch-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Args = |Folder: Option<&std::path::Path>| PreviewArgs { folder: Folder.map(std::path::Path::to_path_buf), writable: true, monitor: None, ignored: Vec::new() };
		let A = Args(Some(&Dir));
		let (Mode, _) = resolve_mode(&A, None, None);
		assert_eq!(Mode, Mode::Scratch(Dir.clone()));
		assert!(!read_only_for(&A, &Mode));
		let A = Args(None);
		let (Mode, _) = resolve_mode(&A, None, None);
		assert_eq!(Mode, Mode::Real);
		assert!(!read_only_for(&A, &Mode));
		let Bad = Args(Some(&Dir.join("not-there")));
		let (Mode, Note) = resolve_mode(&Bad, None, None);
		assert_eq!(Mode, Mode::Real);
		assert!(Note.is_some());
		assert!(read_only_for(&Bad, &Mode), "a bad scratch value never makes the real Desktop writable");
		let _ = std::fs::remove_dir_all(Dir);

	}

	#[test]
	fn transient_com_failure_keeps_per_monitor_wallpapers_while_shell_exists() {

		use fw_core::desktop::cover::bare::Route;
		use fw_core::desktop::geom::Rgb;
		use fw_core::desktop::placement::Position;
		use fw_core::desktop::wallpaper::{BackgroundKind, MonitorWallpaper, Source, Wallpaper};
		use std::path::PathBuf;

		let ComWp = Wallpaper {
			source: Source::DesktopWallpaperCom,
			monitors: vec![
				MonitorWallpaper { device: "A".into(), rect: Rect::new(0, 0, 1920, 1080), picture: Some(PathBuf::from(r"C:\a.png")) },
				MonitorWallpaper { device: "B".into(), rect: Rect::new(1920, 0, 3840, 1080), picture: Some(PathBuf::from(r"C:\b.png")) },
			],
			position: Position::Fill,
			position_assumed: false,
			background: Rgb(0, 0, 0),
			kind: BackgroundKind::Picture,
			slideshow: None,
			per_desktop: Vec::new(),
		};
		let RegWp = Wallpaper {
			source: Source::Registry,
			monitors: vec![
				MonitorWallpaper { device: "A".into(), rect: Rect::new(0, 0, 1920, 1080), picture: Some(PathBuf::from(r"C:\transcoded")) },
				MonitorWallpaper { device: "B".into(), rect: Rect::new(1920, 0, 3840, 1080), picture: Some(PathBuf::from(r"C:\transcoded")) },
			],
			..ComWp.clone()
		};

		let mut Last = None;
		let First = super::choose_wallpaper(Route::ComThenRegistry, Some(ComWp.clone()), &mut Last, || RegWp.clone());
		assert_eq!(First.source, Source::DesktopWallpaperCom);
		let Transient = super::choose_wallpaper(Route::ComThenRegistry, None, &mut Last, || RegWp.clone());
		assert_eq!(Transient, ComWp);
		let Changed = Wallpaper {
			monitors: vec![
				MonitorWallpaper { device: "A".into(), rect: Rect::new(0, 0, 1920, 1080), picture: Some(PathBuf::from(r"C:\a2.png")) },
				MonitorWallpaper { device: "B".into(), rect: Rect::new(1920, 0, 3840, 1080), picture: Some(PathBuf::from(r"C:\b.png")) },
			],
			..ComWp.clone()
		};
		let Recovered = super::choose_wallpaper(Route::ComThenRegistry, Some(Changed.clone()), &mut Last, || RegWp.clone());
		assert_eq!(Recovered, Changed);
		assert_eq!(Last.as_ref(), Some(&Changed));
		let Bare = super::choose_wallpaper(Route::RegistryOnly, None, &mut Last, || RegWp.clone());
		assert_eq!(Bare.source, Source::Registry);
		assert!(Last.is_none());

	}

	#[test]
	fn live_wallpaper_setting_defaults_off_and_controls_cover_transparency() {

		use gpui::WindowBackgroundAppearance;
		let Def = Settings::default();
		assert!(!Def.desktop_live_wallpaper, "off by default so static desktops stay opaque");
		assert_eq!(super::cover_background(false), WindowBackgroundAppearance::Opaque);
		assert_eq!(super::cover_background(true), WindowBackgroundAppearance::Transparent);
		let On = Settings { desktop_live_wallpaper: true, ..Default::default() };
		let Back = Settings::parse_lenient_pub(&toml::to_string_pretty(&On).unwrap()).unwrap();
		assert!(Back.desktop_live_wallpaper);

	}

	#[test]
	fn as_the_shell_the_left_out_row_is_patched_under_a_live_wallpaper_too() {

		assert_eq!(row_patch(false, true, true), RowPatch::WholeRow);
		assert_eq!(row_patch(true, true, true), RowPatch::WholeRow, "or a line of the moving wallpaper under every maximised window");
		assert_eq!(row_patch(true, false, true), RowPatch::None);
		assert_eq!(row_patch(true, false, false), RowPatch::None);
		assert_eq!(row_patch(false, false, true), RowPatch::WholeRow);
		assert_eq!(row_patch(false, false, false), RowPatch::Corners);

	}

	#[test]
	fn the_live_wallpaper_look_rests_after_the_first_two_minutes() {

		use std::time::Duration;
		assert_eq!(app_watch_wait(1), Duration::from_secs(5));
		assert_eq!(app_watch_wait(23), Duration::from_secs(5));
		assert_eq!(app_watch_wait(24), Duration::from_secs(60));
		assert_eq!(app_watch_wait(10_000), Duration::from_secs(60));

	}
}

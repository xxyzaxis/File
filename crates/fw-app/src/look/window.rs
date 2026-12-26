use std::path::PathBuf;
use std::time::Duration;

use fw_ui::{Icon, IconName as L, tokens::icon};
use fw_ui::tokens::{space, typography};
use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};

use super::geometry::{self, Rect};
use super::viewer::{Prepared, Probe, Viewer, pick};
use crate::look::config::LookSettings;
use crate::t;
use crate::theme::{self, Palette};

const BAR_WATCH: Duration = Duration::from_millis(120);
const BAR_AWAY_LOOKS: u8 = 3;

#[derive(Default)]
struct BarAway(u8);

impl BarAway {
	fn hide_now(&mut self, Over: bool, MenuOpen: bool) -> bool {

		if Over || MenuOpen {
			self.0 = 0;
			return false;
		}
		self.0 = self.0.saturating_add(1);
		self.0 >= BAR_AWAY_LOOKS

	}
}

pub(crate) fn hwnd_of(Window: &Window) -> isize {

	use raw_window_handle::{HasWindowHandle, RawWindowHandle};
	match HasWindowHandle::window_handle(Window).map(|H| H.as_raw()) {
		Ok(RawWindowHandle::Win32(H)) => H.hwnd.get(),
		_ => 0,
	}

}

pub struct LookWindow {
	pub(crate) path: PathBuf,
	pub(crate) other: Option<PathBuf>,
	pub(crate) title: SharedString,
	pub(crate) pinned: bool,
	pub(crate) topmost: bool,
	was_active: bool,
	pub(crate) overlay_titlebar: bool,
	chrome_shown: bool,
	more_open: bool,
	pub(crate) busy: bool,
	pub(crate) drag_by_body: bool,
	drag_from: Option<Point<Pixels>>,
	pub(crate) hwnd: isize,
	load_gen: u64,
	fade_gen: u64,
	last_load: Option<std::time::Instant>,
	_watch: Option<fw_win::watch::DirWatch>,
	_watch_task: Option<Task<()>>,
	focus: FocusHandle,
	_hide: Option<Task<()>>,
	_loading: Option<Task<()>>,
	_load_abort: Option<LoadAbort>,
	_subs: Vec<Subscription>,
	viewer: Box<dyn Viewer>,
	programmatic: (f32, f32),
	user_size: Option<(f32, f32)>,
	resizing_until: Option<std::time::Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenerWatch {
	KeepWatching,
	HandOff,
	Close,
}

fn opener_watch_step(Front: isize, Hwnd: isize, Opener: isize, WasActive: bool, Pinned: bool, CloseOnLostFocus: bool) -> OpenerWatch {

	if WasActive || Front == Hwnd {
		return OpenerWatch::HandOff;
	}
	if Front != 0 && Front != Opener && !Pinned && CloseOnLostFocus {
		return OpenerWatch::Close;
	}
	OpenerWatch::KeepWatching

}

fn size_changes(Cur: (f32, f32), Size: (f32, f32)) -> bool {
	(Cur.0 - Size.0).abs() > 2.0 || (Cur.1 - Size.1).abs() > 2.0
}

fn should_reload(AutoReload: bool, Existed: bool, Exists: bool, Changed: bool) -> bool {
	Existed != Exists || (AutoReload && Exists && Changed)
}

static LOAD_ABORTS: std::sync::Mutex<Vec<(PathBuf, std::sync::Arc<std::sync::atomic::AtomicBool>)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn load_abort(Path: &std::path::Path) -> std::sync::Arc<std::sync::atomic::AtomicBool> {

	let List = LOAD_ABORTS.lock().unwrap_or_else(|E| E.into_inner());
	List.iter().find(|(P, _)| P == Path).map(|(_, A)| A.clone()).unwrap_or_default()

}

pub(crate) struct LoadAbort {
	path: PathBuf,
	flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl LoadAbort {
	fn new(Path: PathBuf) -> LoadAbort {

		let Flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
		let mut List = LOAD_ABORTS.lock().unwrap_or_else(|E| E.into_inner());
		List.retain(|(P, _)| *P != Path);
		List.push((Path.clone(), Flag.clone()));
		LoadAbort { path: Path, flag: Flag }

	}
}

impl Drop for LoadAbort {
	fn drop(&mut self) {

		self.flag.store(true, std::sync::atomic::Ordering::Relaxed);
		LOAD_ABORTS.lock().unwrap_or_else(|E| E.into_inner()).retain(|(P, F)| !(*P == self.path && std::sync::Arc::ptr_eq(F, &self.flag)));

	}
}

pub(crate) async fn load_viewer(Path: PathBuf, Cx: &mut AsyncApp) -> (Box<dyn Viewer>, Probe) {

	let probe = Cx.background_executor().spawn(async move { Probe::read(&Path) }).await;
	let mut viewer = pick(&probe);
	log::debug!("look: {} → {} (opened off the UI thread)", probe.path.display(), viewer.name());
	if let Some(Load) = viewer.loader() {
		let P = probe.clone();
		let Loaded = Cx.background_executor().spawn(async move { Load(&P) }).await;
		viewer.take_loaded(Loaded);
	}
	(viewer, probe)

}

pub(crate) struct Opening;

impl Opening {
	pub(crate) fn prepared(Path: &std::path::Path) -> Prepared {

		let mut P = Prepared::new((520.0, 220.0), file_title(Path).to_string());
		P.drag_by_body = false;
		P

	}
}

impl Viewer for Opening {
	fn name(&self) -> &'static str {
		"opening"
	}
	fn priority(&self) -> i32 {
		i32::MIN
	}
	fn can_handle(&self, _f: &Probe) -> bool {
		false
	}
	fn prepare(&mut self, F: &Probe, _cx: &mut App) -> Prepared {
		Opening::prepared(&F.path)
	}
	fn render(&mut self, Window: &mut Window, _cx: &mut App) -> AnyElement {

		let P = Palette::for_window(Window);
		v_flex()
			.size_full()
			.items_center()
			.justify_center()
			.gap_2()
			.child(Icon::new(L::LoaderCircle).size(icon::XL).text_color(P.text_secondary))
			.child(div().text_sm().text_color(P.text_secondary).child(t!("Açılıyor…")))
			.into_any_element()

	}
}

pub(crate) fn prepare_viewer(Path: &std::path::Path, Cx: &mut App) -> (Box<dyn Viewer>, Prepared) {

	let probe = Probe::read(Path);
	let mut viewer = pick(&probe);
	log::debug!("look: {} → {}", Path.display(), viewer.name());
	let Prepared = viewer.prepare(&probe, Cx);
	(viewer, Prepared)

}

impl LookWindow {
	pub(crate) fn new(
		Path: PathBuf,
		Topmost: bool,
		viewer: Box<dyn Viewer>,
		Prepared: Prepared,
		Window: &mut Window,
		Cx: &mut Context<Self>,
	) -> Self {

		let mut Subs = vec![Cx.observe_window_activation(Window, |This: &mut Self, Window, Cx| {
			if Window.is_window_active() {
				This.was_active = true;
				Window.focus(&This.focus, Cx);
				return;
			}
			if This.pinned {
				return;
			}
			if Cx.global::<LookSettings>().look_close_on_lost_focus {
				Window.remove_window();
			}
		})];
		Subs.push(Cx.observe_window_appearance(Window, |_: &mut Self, _, Cx| {
			crate::settings::follow_system_appearance(Cx);
			Cx.notify();
		}));
		Subs.push(Cx.observe_window_bounds(Window, |This: &mut Self, Window, _| {
			let B = Window.bounds();
			let Now = (f32::from(B.size.width), f32::from(B.size.height));
			let Ours = This.resizing_until.is_some_and(|T| std::time::Instant::now() < T);
			if Ours {
				This.programmatic = Now;
			} else if !Window.is_fullscreen()
				&& !Window.is_maximized()
				&& ((Now.0 - This.programmatic.0).abs() > 2.0 || (Now.1 - This.programmatic.1).abs() > 2.0)
			{
				This.user_size = Some(Now);
				This.programmatic = Now;
			}
		}));
		let Focus = Cx.focus_handle();
		if Cx.global::<LookSettings>().look_focus_on_open {
			Window.focus(&Focus, Cx);
		}
		let Hwnd = hwnd_of(Window);
		let WasActive = Window.is_window_active();
		let Opener = fw_win::window::foreground();
		if !WasActive && Opener != 0 && Opener != Hwnd {
			Cx.spawn_in(Window, async move |This, Cx| {
				loop {
					Cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
					let Front = fw_win::window::foreground();
					let Step = This.update(Cx, |This, Cx| {
						opener_watch_step(
							Front,
							Hwnd,
							Opener,
							This.was_active,
							This.pinned,
							Cx.global::<LookSettings>().look_close_on_lost_focus,
						)
					});
					match Step {
						Ok(OpenerWatch::Close) => {
							let _ = Cx.update(|Window, _| Window.remove_window());
							return;
						}
						Ok(OpenerWatch::HandOff) | Err(_) => return,
						Ok(OpenerWatch::KeepWatching) => {}
					}
				}
			})
			.detach();
		}
		let Title = file_title(&Path);
		let mut V = Self {
			path: Path,
			other: None,
			title: Title,
			pinned: false,
			topmost: Topmost,
			was_active: WasActive,
			overlay_titlebar: false,
			chrome_shown: false,
			more_open: false,
			busy: false,
			drag_by_body: true,
			drag_from: None,
			hwnd: Hwnd,
			load_gen: 0,
			fade_gen: 0,
			last_load: None,
			_watch: None,
			_watch_task: None,
			focus: Focus,
			_hide: None,
			_loading: None,
			_load_abort: None,
			_subs: Subs,
			viewer,
			programmatic: (0.0, 0.0),
			user_size: None,
			resizing_until: None,
		};
		let B = Window.bounds();
		V.programmatic = (f32::from(B.size.width), f32::from(B.size.height));
		V.apply(Prepared, false, Window, Cx);
		V

	}

	fn reload_viewer(&mut self, Resize: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		self.viewer.cleanup();
		self._loading = None;
		self._load_abort = None;
		self.busy = false;
		if let Some(Other) = &self.other {
			let (viewer, Prepared) = super::viewers::compare::open(&self.path, Other, Cx);
			self.viewer = viewer;
			self.apply(Prepared, Resize, Window, Cx);
			return;
		}
		if fw_win::drives::slow_to_read(&self.path) {
			self.load_in_background(Resize, Window, Cx);
			return;
		}
		let (viewer, Prepared) = prepare_viewer(&self.path, Cx);
		self.viewer = viewer;
		self.apply(Prepared, Resize, Window, Cx);

	}

	pub(crate) fn load_in_background(&mut self, Resize: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		self.viewer.cleanup();
		self.viewer = Box::new(Opening);
		self.busy = true;
		self.title = file_title(&self.path);
		Window.set_window_title(&self.title);
		Cx.notify();
		let Path = self.path.clone();
		self._load_abort = Some(LoadAbort::new(Path.clone()));
		self._loading = Some(Cx.spawn_in(Window, async move |This, Cx| {
			let (mut viewer, probe) = load_viewer(Path, Cx).await;
			let _ = This.update_in(Cx, |This, Window, Cx| {
				if This.path != probe.path {
					return;
				}
				This.busy = false;
				let Prepared = viewer.prepare(&probe, Cx);
				This.viewer = viewer;
				This.apply(Prepared, Resize, Window, Cx);
			});
		}));

	}

	fn apply(&mut self, Prepared: Prepared, Resize: bool, Window: &mut Window, Cx: &mut Context<Self>) {

		self.overlay_titlebar = Prepared.overlay_titlebar;
		self.drag_by_body = Prepared.drag_by_body;
		let KeepUserSize = self.user_size.is_some() && Prepared.resizable;
		let mut DrawAfterResize = false;
		if Resize && !Window.is_fullscreen() && !Window.is_maximized() && !KeepUserSize {
			let B = Window.bounds();
			let Cur = (f32::from(B.size.width), f32::from(B.size.height));
			let w = fw_win::look::win::work_area_of(self.hwnd);
			let Work = Rect { x: w[0], y: w[1], w: w[2], h: w[3] };
			let Size = geometry::fit(Prepared.preferred, Work, Prepared.fit_ratio);
			let Scale = Window.scale_factor();
			let Old = match fw_win::window::rect(self.hwnd) {
				Some((R, _)) => Rect { x: R[0] as f32 / Scale, y: R[1] as f32 / Scale, w: (R[2] - R[0]) as f32 / Scale, h: (R[3] - R[1]) as f32 / Scale },
				None => Rect { x: f32::from(B.origin.x), y: f32::from(B.origin.y), w: Cur.0, h: Cur.1 },
			};
			let R = geometry::relocate(Old, geometry::outer_for_client(Size, Old, Cur), Work);
			self.resizing_until = Some(std::time::Instant::now() + Duration::from_millis(400));
			let (Hwnd, rect, Scale) = (self.hwnd, [R.x, R.y, R.w, R.h], Window.scale_factor());
			DrawAfterResize = size_changes(Cur, Size);
			let NextGen = self.load_gen + 1;
			Cx.spawn_in(Window, async move |This, Cx| {
				fw_win::look::win::set_rect(Hwnd, rect, Scale);
				if DrawAfterResize {
					let _ = This.update(Cx, |This, Cx| {
						if This.load_gen == NextGen {
							Cx.notify();
						}
					});
				}
			})
			.detach();
			self.programmatic = Size;
		}
		self.title = Prepared.title.into();
		self.load(Window, Cx, !DrawAfterResize);

	}

	fn load(&mut self, Window: &mut Window, Cx: &mut Context<Self>, DrawNow: bool) {

		Window.set_window_title(&self.title);
		self.more_open = false;
		self.load_gen += 1;
		let Now = std::time::Instant::now();
		if !self.last_load.is_some_and(|T| Now.duration_since(T) < STEPPING) {
			self.fade_gen += 1;
		}
		self.last_load = Some(Now);
		self.watch(Window, Cx);
		if DrawNow {
			Cx.notify();
		}

	}

	fn watch(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		self._watch = None;
		self._watch_task = None;
		let Some(Dir) = self.path.parent().map(|D| D.to_path_buf()) else { return };
		let Stamp = |P: &std::path::Path| std::fs::metadata(P).ok().map(|M| (M.modified().ok(), M.len()));
		let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
		let Ok(w) = fw_win::watch::watch_dir(&Dir, Duration::from_millis(300), move || {
			let _ = Tx.unbounded_send(());
		}) else {
			return;
		};
		self._watch = Some(w);
		let Path = self.path.clone();
		let mut Last = Stamp(&Path);
		self._watch_task = Some(Cx.spawn_in(Window, async move |This, Cx| {
			use futures::StreamExt;
			while Rx.next().await.is_some() {
				let Now = Stamp(&Path);
				let Auto = This.update(Cx, |_, Cx| Cx.global::<LookSettings>().look_auto_reload).unwrap_or(false);
				let Reload = should_reload(Auto, Last.is_some(), Now.is_some(), Now != Last);
				Last = Now;
				if Reload {
					let _ = This.update_in(Cx, |V, Window, Cx| {
						if V.path == Path {
							V.reload_viewer(false, Window, Cx);
						}
					});
				}
			}
		}));

	}

	pub(crate) fn set_path(&mut self, Path: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		self.path = Path;
		self.other = None;
		let Fit = Cx.global::<LookSettings>().look_fit_each_file;
		self.reload_viewer(Fit, Window, Cx);

	}

	pub(crate) fn set_pair(&mut self, Left: PathBuf, Right: PathBuf, Window: &mut Window, Cx: &mut Context<Self>) {

		self.path = Left;
		self.other = Some(Right);
		self.reload_viewer(true, Window, Cx);

	}

	pub(crate) fn reload(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {
		self.reload_viewer(false, Window, Cx);
	}

	pub(crate) fn set_topmost(&mut self, On: bool, Cx: &mut Context<Self>) {

		self.topmost = On;
		fw_win::look::win::set_topmost(self.hwnd, On);
		Cx.notify();

	}

	fn pointer_moved(&mut self, At: Point<Pixels>, Window: &mut Window, Cx: &mut Context<Self>) {

		if !self.overlay_titlebar || self.chrome_shown || At.y < px(0.) || At.y >= theme::TITLEBAR_H {
			return;
		}
		self.chrome_shown = true;
		Cx.notify();
		self.watch_bar(Window, Cx);

	}

	fn watch_bar(&mut self, Window: &mut Window, Cx: &mut Context<Self>) {

		let Hwnd = self.hwnd;
		let Strip = (f32::from(theme::TITLEBAR_H) * Window.scale_factor()).round() as i32;
		self._hide = Some(Cx.spawn_in(Window, async move |This, Cx| {
			let mut Away = BarAway::default();
			loop {
				Cx.background_executor().timer(BAR_WATCH).await;
				let Over = fw_win::look::win::pointer_in_top_strip(Hwnd, Strip);
				let GoOn = This.update(Cx, |V, Cx| {
					if !V.chrome_shown {
						return false;
					}
					if Away.hide_now(Over, V.more_open) {
						V.chrome_shown = false;
						Cx.notify();
						return false;
					}
					true
				});
				if !matches!(GoOn, Ok(true)) {
					break;
				}
			}
		}));

	}

	fn delete_shown(&self, Permanently: bool, Cx: &mut App) {

		if self.other.is_some() || !super::system::from_app(Cx) {
			return;
		}
		crate::look::app::delete(self.path.clone(), Permanently);

	}

	fn open_file(&self) {

		let P = self.path.clone();
		fw_win::sta::run(move |_| {
			crate::open_rules_page::follow_file();
			if let Err(E) = fw_win::openrules::open(&P) {
				log::warn!("look open: {E:#}");
			}
		});

	}

	fn share(&self, Window: &Window, Cx: &mut App) {
		crate::share::open(hwnd_of(Window), vec![self.path.clone()], Cx);
	}

	fn open_with(&self) {

		let P = self.path.clone();
		fw_win::sta::run(move |_| {
			if let Err(E) = fw_win::shell::open_with(&P) {
				log::warn!("look open with: {E:#}");
			}
		});

	}

	fn drag_out(&self) {

		let Items = vec![self.path.clone()];
		#[cfg(windows)]
		let UiThread = unsafe {
			let Tid = windows::Win32::System::Threading::GetCurrentThreadId();
			let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
			Tid
		};
		#[cfg(not(windows))]
		let UiThread = 0u32;
		fw_win::sta::run_drag(move |Owner| {
			if let Err(E) = fw_win::dnd::drag_out(Owner, UiThread, &Items) {
				log::warn!("look drag: {E:#}");
			}
		});

	}

	fn is_executable(&self) -> bool {

		let Ext = self.path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
		matches!(Ext.as_str(), "exe" | "bat" | "cmd" | "msi" | "lnk" | "ps1" | "com")

	}

	fn button(&self, Id: &'static str, icon: L, Tip: SharedString, Active: bool, P: &Palette) -> Stateful<Div> {
		div()
			.id(Id)
			.size(px(32.))
			.flex()
			.items_center()
			.justify_center()
			.rounded(theme::RADIUS_SM)
			.when(Active, |D| D.bg(P.accent))
			.when(!Active, |D| D.hover(|S| S.bg(P.hover)).active(|S| S.bg(P.pressed)))
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.child(Icon::new(icon).size(icon::MD).when(Active, |I| I.text_color(P.accent_text)))
			.tooltip(move |_, Cx| fw_ui::tooltip::text(&Tip, Cx))
	}

	fn render_bar(&mut self, P: &Palette, Cx: &mut Context<Self>) -> AnyElement {

		let ShowReload = Cx.global::<LookSettings>().look_show_reload;
		let RunTip: SharedString = if self.is_executable() { t!("Çalıştır").into() } else { t!("Aç").into() };
		let Buttons = h_flex()
			.gap_0p5()
			.items_center()
			.child(
				self.button(
					"look-pin",
					if self.pinned { L::PinOff } else { L::Pin },
					if self.pinned { t!("Sabitlemeyi kaldır") } else { t!("Sabitle") }.into(),
					self.pinned,
					P,
				)
				.on_click(Cx.listener(|_, _, Window, Cx| {
					let Handle = Window.window_handle();
					Cx.defer(move |Cx| super::LookManager::toggle_pin(Handle, Cx));
				})),
			)
			.child(self.button("look-top", L::Layers, t!("Üstte tut").into(), self.topmost, P).on_click(Cx.listener(|V, _, _, Cx| {
				let On = !V.topmost;
				V.set_topmost(On, Cx);
				if Cx.try_global::<super::config::LookSettings>().is_some_and(|S| S.look_topmost != On) {
					Cx.update_global::<super::config::LookSettings, _>(|S, _| {
						S.look_topmost = On;
						S.save();
					});
				}
			})))
			.children((!cfg!(target_os = "linux")).then(|| {
				self.button("look-share", L::Share, t!("Paylaş").into(), false, P).on_click(Cx.listener(|V, _, Window, Cx| V.share(Window, Cx)))
			}))
			.child(
				self.button("look-openwith", L::LayoutGrid, t!("Birlikte aç").into(), false, P)
					.on_click(Cx.listener(|V, _, _, _| V.open_with())),
			)
			.child(self.button("look-open", L::ExternalLink, RunTip, false, P).on_click(Cx.listener(|V, _, Window, _| {
				V.open_file();
				Window.remove_window();
			})))
			.when(ShowReload, |D| {
				D.child(self.button("look-reload", L::RefreshCw, t!("Yeniden yükle").into(), false, P).on_click(Cx.listener(|V, _, Window, Cx| {
					V.reload(Window, Cx);
				})))
			})
			.child(self.button("look-more", L::Ellipsis, t!("Diğer").into(), self.more_open, P).on_click(Cx.listener(|V, _, _, Cx| {
				V.more_open = !V.more_open;
				Cx.notify();
			})));
		let Content = h_flex()
			.id("look-bar")
			.flex_1()
			.min_w_0()
			.h_full()
			.gap(space::SM)
			.pr(space::XS)
			.overflow_hidden()
			.child(typography::CAPTION.apply(
				h_flex()
					.flex_1()
					.min_w_0()
					.overflow_hidden()
					.gap(space::SM)
					.when(self.busy, |D| D.child(Icon::new(L::LoaderCircle).size(icon::SM)))
					.child(div().flex_1().min_w_0().truncate().child(self.title.clone())),
			))
			.child(Buttons.flex_shrink_0());
		let mut Bar = P.title_bar(theme::TITLEBAR_H, Content);
		if self.overlay_titlebar {
			Bar.surface = fw_ui::title_bar::Surface::Overlay;
		}
		Bar.into_any_element()

	}

	fn render_more(&self, P: &Palette, Cx: &mut Context<Self>) -> impl IntoElement {

		let ShowReload = Cx.global::<LookSettings>().look_show_reload;
		let Item = |Id: &'static str, Label: &'static str| {
			div().id(Id).px_3().py_1p5().rounded(theme::RADIUS_SM).text_sm().hover(|S| S.bg(P.hover)).child(Label)
		};
		v_flex()
			.absolute()
			.top(theme::TITLEBAR_H)
			.right(px(150.))
			.w(px(220.))
			.p_1()
			.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
			.bg(P.card_bg)
			.border_1()
			.border_color(P.border)
			.rounded(theme::RADIUS_SM)
			.shadow_lg()
			.text_color(P.text)
			.when(!ShowReload, |D| {
				D.child(Item("more-reload", t!("Yeniden yükle")).on_click(Cx.listener(|V, _, Window, Cx| {
					V.more_open = false;
					V.reload(Window, Cx);
				})))
			})
			.child(Item("more-copy", t!("Yolu kopyala")).on_click(Cx.listener(|V, _, _, Cx| {
				Cx.write_to_clipboard(ClipboardItem::new_string(V.path.to_string_lossy().into_owned()));
				V.more_open = false;
				Cx.notify();
			})))
			.children(self.viewer.more_menu().into_iter().enumerate().map(|(I, M)| {
				let Action = M.action.clone();
				div()
					.id(("more-viewer", I))
					.px_3()
					.py_1p5()
					.rounded(theme::RADIUS_SM)
					.text_sm()
					.hover(|S| S.bg(P.hover))
					.child(M.label.clone())
					.on_click(Cx.listener(move |V, _, Window, Cx| {
						V.more_open = false;
						Action(Window, Cx);
						Cx.notify();
					}))
			}))

	}

	fn render_content(&mut self, Selection: fw_ui::selection::Selection, Window: &mut Window, Cx: &mut Context<Self>) -> AnyElement {

		let Inner = self.viewer.render(Window, Cx);
		v_flex()
			.id("look-content")
			.size_full()
			.on_mouse_down(MouseButton::Left, Cx.listener(move |V, Ev: &MouseDownEvent, Window, _| {
				let OnText = Selection.is_selectable_at(Ev.position, Window);
				V.drag_from = (V.drag_by_body && Ev.click_count == 1 && !OnText).then_some(Ev.position);
			}))
			.on_mouse_up(MouseButton::Left, Cx.listener(|V, _: &MouseUpEvent, _, _| V.drag_from = None))
			.on_mouse_move(Cx.listener(|V, Ev: &MouseMoveEvent, _, _| {
				if let Some(From) = V.drag_from {
					if Ev.pressed_button == Some(MouseButton::Left) && (Ev.position - From).magnitude() > 6.0 {
						V.drag_from = None;
						V.drag_out();
					}
				}
			}))
			.child(Inner)
			.into_any_element()

	}
}

const STEPPING: Duration = Duration::from_millis(600);

fn file_title(P: &std::path::Path) -> SharedString {

	let Title = P.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_else(|| P.to_string_lossy().into_owned());
	crate::rtl::display_text(&Title).into()

}

impl Render for LookWindow {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		super::trace::mark("pencere çizildi");
		let P = Palette::for_window(Window);
		let Overlay = self.overlay_titlebar;
		let ShowBar = !Overlay || self.chrome_shown || self.more_open;
		let Selection = fw_ui::selection::Selection::for_window(Window, Cx).viewer();
		let Content = self.render_content(Selection.clone(), Window, Cx);
		let Content = if Cx.global::<LookSettings>().look_transition {
			div()
				.size_full()
				.child(Content)
				.with_animation(("look-fade", self.fade_gen), Animation::new(Duration::from_millis(140)), |D, T| D.opacity(T))
				.into_any_element()
		} else {
			Content
		};
		let Bar = ShowBar.then(|| self.render_bar(&P, Cx));
		let More = self.more_open.then(|| self.render_more(&P, Cx).into_any_element());
		div()
			.id("look-root")
			.capture_any_mouse_down(|_, _, _| fw_win::look::hook::pointer_in_preview())
			.relative()
			.size_full()
			.track_focus(&self.focus)
			.text_color(P.text)
			.when(!Overlay, |D| D.bg(P.window_bg))
			.when_some(Cx.global::<LookSettings>().look_backdrop_color, |D, C| D.bg(rgb(C)))
			.child(Selection.clone())
			.on_mouse_move(Cx.listener(|V, Ev: &MouseMoveEvent, Window, Cx| V.pointer_moved(Ev.position, Window, Cx)))
			.on_key_down(Cx.listener(move |V, Ev: &KeyDownEvent, Window, Cx| {
				let K = Ev.keystroke.key.as_str();
				let M = &Ev.keystroke.modifiers;
				if M.control || M.alt || M.shift || M.platform {
					let Ctrl = M.control && !M.alt && !M.shift && !M.platform;
					if Ctrl && K == "a" && V.viewer.name() == "email" {
						Selection.select_document("dl-email-body".into(), Window);
					} else if Ctrl && K == "a" && matches!(V.viewer.name(), "markdown" | "document") {
						Selection.select_document(fw_ui::text::DOCUMENT.into(), Window);
					} else if V.viewer.on_key(K, M, Window, Cx) {
						if Ctrl && K == "a" { Selection.clear(Window); }
						Cx.notify();
					} else if K == "delete" && M.shift && !M.control && !M.alt && !M.platform {
						V.delete_shown(true, Cx);
					} else if K == "w" && M.control && !M.alt && !M.shift && !M.platform {
						Window.remove_window();
					} else if Ctrl && matches!(K, "c" | "insert") {
						Selection.copy(Cx);
					}
					return;
				}
				match K {
					"escape" | "space" => Window.remove_window(),
					"enter" => {
						V.open_file();
						Window.remove_window();
					}
					"delete" => {
						if V.viewer.on_key(K, M, Window, Cx) {
							Cx.notify();
						} else {
							V.delete_shown(false, Cx);
						}
					}
					"f11" => Window.toggle_fullscreen(),
					"f5" => V.reload(Window, Cx),
					"left" | "right" | "up" | "down" => {
						if V.viewer.on_key(K, M, Window, Cx) {
							Cx.notify();
						} else {
							crate::look::app::step(matches!(K, "right" | "down"));
						}
					}
					_ => {}
				}
			}))
			.map(|D| {
				if Overlay {
					D.child(div().absolute().inset_0().child(Content)).when_some(Bar, |D, Bar| D.child(div().absolute().top_0().left_0().right_0().occlude().child(Bar)))
				} else {
					D.child(
						v_flex()
							.size_full()
							.when_some(Bar, |D, Bar| D.child(Bar))
							.child(div().flex_1().min_h_0().child(Content)),
					)
				}
			})
			.when_some(More, |D, M| D.child(M))
			.children(crate::prompt::current(Window, Cx))

	}
}

#[cfg(test)]
mod tests {
	use super::{BAR_AWAY_LOOKS, BarAway, OpenerWatch, opener_watch_step, should_reload, size_changes};

	#[test]
	fn the_bar_goes_after_the_pointer_was_away_a_few_looks_in_a_row() {

		let mut A = BarAway::default();
		assert!(!A.hide_now(true, false), "over the bar: it stays");
		for _ in 1..BAR_AWAY_LOOKS {
			assert!(!A.hide_now(false, false), "away for a moment: not yet");
		}
		assert!(A.hide_now(false, false), "away long enough");
		let mut B = BarAway::default();
		assert!(!B.hide_now(false, false));
		assert!(!B.hide_now(true, false));
		for _ in 1..BAR_AWAY_LOOKS {
			assert!(!B.hide_now(false, false));
		}
		assert!(B.hide_now(false, false));
		let mut C = BarAway::default();
		for _ in 0..20 {
			assert!(!C.hide_now(false, true));
		}
		assert!(!C.hide_now(false, false), "the menu closed just now: the count starts here");

	}

	#[test]
	fn a_new_picture_size_is_seen_and_a_settling_frame_is_not() {

		assert!(size_changes((800.0, 600.0), (600.0, 800.0)), "the next picture is taller than it is wide");
		assert!(size_changes((800.0, 600.0), (800.0, 603.0)));
		assert!(!size_changes((800.0, 600.0), (802.0, 598.0)), "the window settling on the size it was asked for");
		assert!(!size_changes((800.0, 600.0), (800.0, 600.0)));

	}

	#[test]
	fn deleted_or_restored_file_always_reloads() {

		assert!(should_reload(false, true, false, true));
		assert!(should_reload(false, false, true, true));
		assert!(!should_reload(false, true, true, true));
		assert!(should_reload(true, true, true, true));
		assert!(!should_reload(true, true, true, false));

	}

	#[test]
	fn opener_watcher_hands_off_after_activation_and_closes_if_unactivated_window_loses_opener() {

		assert_eq!(opener_watch_step(10, 20, 10, false, false, true), OpenerWatch::KeepWatching);
		assert_eq!(opener_watch_step(30, 20, 10, false, false, true), OpenerWatch::Close);
		assert_eq!(opener_watch_step(30, 20, 10, false, true, true), OpenerWatch::KeepWatching);
		assert_eq!(opener_watch_step(30, 20, 10, false, false, false), OpenerWatch::KeepWatching);
		assert_eq!(opener_watch_step(20, 20, 10, false, false, true), OpenerWatch::HandOff);
		assert_eq!(opener_watch_step(30, 20, 10, true, false, true), OpenerWatch::HandOff);

	}
}

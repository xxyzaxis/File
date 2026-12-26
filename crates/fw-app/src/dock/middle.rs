use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_ui::FluentBuilder as _;
use fw_win::dock::hover::Slot;
use fw_win::dock::layout::{ICON_REST, MIDDLE_HEIGHT, radius};
use fw_win::dock::magnify::{self, Frame, Presence};
use fw_win::dock::{DockItem, IconSource, PinnedApp, Place, hit, model};
use fw_win::tasklist::Task;

use super::backdrop::IslandGlass;
use super::host::{self, Kind, MonId};
use super::reorder::{self, Landing};
use super::{app_menu, feedback, hover_preview};
use super::icon_levels::{self, LevelStore};
use super::icons::{self, IconCache};
use super::look;
use super::plan;
use crate::settings::Settings;
use crate::t;

const BASELINE: f32 = (fw_win::dock::layout::MIDDLE_HEIGHT - ICON_REST) / 2.0;

const DOT_DROP: f32 = 7.0;
const MIN_MOVE: f32 = 0.25;
const PINS_EVERY: Duration = Duration::from_secs(20);

const VOL_HUD_FOR: Duration = Duration::from_millis(1300);

#[derive(Clone, Debug, PartialEq)]
struct VolHud {
	key: String,
	level: Option<fw_win::appvolume::Level>,
	serial: u64,
}

fn vol_hud_look(level: Option<fw_win::appvolume::Level>) -> (L, String, f32) {
	match level {
		None => (L::VolumeOff, "\u{2013}".to_string(), 0.0),
		Some(L) => {
			let P = L.percent();
			let Glyph = match (L.muted, P) {
				(true, _) => L::VolumeX,
				(false, 0) => L::Volume,
				(false, 1..=49) => L::Volume1,
				_ => L::Volume2,
			};
			(Glyph, P.to_string(), if L.muted { 0.0 } else { P as f32 / 100.0 })
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WheelTarget {
	None,
	App,
	Overall,
}

fn wheel_target(S: Option<&Settings>, Running: bool) -> WheelTarget {

	let (App, Overall) = match S {
		Some(S) => (S.dock_scroll_volume, S.dock_scroll_volume_overall),
		None => (true, false),
	};
	if Overall {
		WheelTarget::Overall
	} else if App && Running {
		WheelTarget::App
	} else {
		WheelTarget::None
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MiddleClick {
	AnotherInstance,
	EndTask,
}

fn middle_click_job(S: Option<&Settings>, Running: bool) -> MiddleClick {

	let EndTask = S.is_some_and(|S| S.dock_middle_click_end_task);
	if EndTask && Running {
		MiddleClick::EndTask
	} else {
		MiddleClick::AnotherInstance
	}

}

fn bell_duration(Cx: &App) -> u32 {
	plan::hover_duration(crate::settings::animations(), plan::animation_speed(Cx.try_global::<crate::settings::Settings>()))
}

pub struct MiddleIsland {
	glass: Rc<RefCell<IslandGlass>>,
	mon: MonId,
	pins: Vec<PinnedApp>,
	pins_loaded: bool,
	left_own: Vec<PinnedApp>,
	given: Vec<(PinnedApp, Option<String>)>,
	seen_order: Vec<String>,
	items: Vec<DockItem>,
	slots: Vec<Slot>,
	icon_srcs: Vec<Option<(String, Vec<IconSource>)>>,
	bin_again: bool,
	icons: IconCache,
	levels: LevelStore,
	icon_scale: f32,
	levels_peak: f32,
	icon_gen: u32,
	pointer_x: Option<f32>,
	bell_x: Option<f32>,
	drag_over: bool,
	drag_raise: Option<(usize, gpui::Task<()>)>,
	presence: Presence,
	t0: Instant,
	reported: f32,
	frozen: Option<(f32, f32)>,
	pressed_ix: Option<usize>,
	refreshing: bool,
	dirty: bool,
	hover_ix: Option<usize>,
	vol_hud: Option<VolHud>,
	vol_rest: (String, f32),
	vol_serial: u64,
	rest_items: Vec<(f32, f32)>,
	rest_prefix: f32,
	min_told: Option<(i32, i32, i32, u32, bool, bool)>,
	last_glass: [f32; 4],
	last_icons: Vec<super::empty::IconBox>,
	last_edge: f32,
	edge_pressed_ix: Option<usize>,
	gap_pressed: bool,
	gap_click: Option<gpui::Task<()>>,
	feedback: feedback::Feedback,
	feel_keys: Vec<String>,
	last_groups: Vec<(String, Vec<Task>)>,
	last_shape: Option<(model::HiddenPlaces, bool, String, bool, bool)>,
	running_everywhere: Vec<String>,
	last_foreground: isize,
	press_at: Option<(usize, f32, f32)>,
	drag: Option<reorder::Drag>,
	settle: Option<(Vec<reorder::Slide>, u64, u32)>,
	swallow_click: bool,
	icon_took: bool,
	right: reorder::RightGuard,
	last_slots: Vec<(f32, f32)>,
	drag_watch: Option<gpui::Task<()>>,
	ghost: Option<fw_win::dock::ghost::Ghost>,
	wanting: Vec<String>,
	icon_seen: std::collections::HashMap<isize, u64>,
	badges: Vec<BadgePics>,
	left_pins: Vec<(fw_win::dock::DockApp, String, Vec<IconSource>)>,
}

impl MiddleIsland {
	pub fn new(Glass: Rc<RefCell<IslandGlass>>, Mon: MonId, Cx: &mut Context<Self>) -> Self {

		let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
		super::task_feed::subscribe(Tx);
		Cx.spawn(async move |This, Cx| {
			use futures::StreamExt;
			while Rx.next().await.is_some() {
				if This.update(Cx, |Me, Cx| Me.refresh(Cx)).is_err() {
					break;
				}
			}
		})
		.detach();
		let (Pins, PinsLoaded) = if Mon.is_home() {
			Cx.spawn(async move |This, Cx| {
				loop {
					let Ok(Docks) = This.update(Cx, |_, Cx| host::secondary_dock_monitors(Cx)) else { break };
					let (Pins, Left, Given) = Cx.background_executor().spawn(async move { (super::own_pins::effective_pins(), super::own_pins::left_launchers(), super::own_pins::screen_pins(&Docks)) }).await;
					let Alive = This.update(Cx, |Me, Cx| Me.take_pins(Pins, Left, Given, Cx));
					if Alive.is_err() {
						break;
					}
					Cx.background_executor().timer(PINS_EVERY).await;
				}
			})
			.detach();
			(Vec::new(), false)
		} else {
			host::middle_island_on(MonId::HOME, Cx).map(|Home| Home.read(Cx).pins_shared()).unwrap_or_default()
		};
		let LeftOwn = if Mon.is_home() { Vec::new() } else { host::middle_island_on(MonId::HOME, Cx).map(|Home| Home.read(Cx).left_own.clone()).unwrap_or_default() };
		let Given = if Mon.is_home() { Vec::new() } else { host::middle_island_on(MonId::HOME, Cx).map(|Home| Home.read(Cx).given.clone()).unwrap_or_default() };
		let mut Me = MiddleIsland {
			glass: Glass,
			mon: Mon,
			pins: Pins,
			pins_loaded: PinsLoaded,
			left_own: LeftOwn,
			given: Given,
			items: Vec::new(),
			slots: Vec::new(),
			icon_srcs: Vec::new(),
			bin_again: false,
			icons: IconCache::default(),
			levels: LevelStore::default(),
			icon_scale: if Mon.is_home() { host::env_on(Mon, Cx).unit() } else { 0.0 },
			levels_peak: 0.0,
			icon_gen: 0,
			pointer_x: None,
			bell_x: None,
			drag_over: false,
			drag_raise: None,
			presence: Presence::new(bell_duration(Cx)),
			t0: Instant::now(),
			reported: 0.0,
			frozen: None,
			pressed_ix: None,
			seen_order: Vec::new(),
			refreshing: false,
			dirty: false,
			hover_ix: None,
			vol_hud: None,
			vol_rest: (String::new(), 0.0),
			vol_serial: 0,
			rest_items: Vec::new(),
			rest_prefix: 0.0,
			min_told: None,
			last_glass: [0.0; 4],
			last_icons: Vec::new(),
			last_edge: 0.0,
			edge_pressed_ix: None,
			gap_pressed: false,
			gap_click: None,
			feedback: feedback::Feedback::default(),
			feel_keys: Vec::new(),
			last_groups: Vec::new(),
			last_shape: None,
			running_everywhere: Vec::new(),
			last_foreground: 0,
			press_at: None,
			drag: None,
			settle: None,
			swallow_click: false,
			icon_took: false,
			right: reorder::RightGuard::default(),
			last_slots: Vec::new(),
			drag_watch: None,
			ghost: None,
			wanting: Vec::new(),
			icon_seen: std::collections::HashMap::new(),
			badges: Vec::new(),
			left_pins: Vec::new(),
		};
		super::own_pins::register(Cx.entity().downgrade(), Cx);
		Cx.observe_global::<Settings>(|Me: &mut Self, Cx| {
			let Shape = Cx.try_global::<Settings>().map(|S| (hidden_places(S, Me.mon.is_home()), S.dock_running_divider, S.dock_ignored_apps.clone(), S.dock_show_task_manager, S.dock_recent_apps));
			if Shape != Me.last_shape {
				Me.last_shape = Shape;
				let (Groups, Foreground) = (Me.last_groups.clone(), Me.last_foreground);
				Me.apply(Groups, Foreground, Cx);
			}
		})
		.detach();
		Cx.observe_global::<super::bin_feed::BinState>(|Me: &mut Self, Cx| {
			if Me.icons.mark_stale_key(&super::bin_feed::icon_key()) {
				Me.load_icons(Cx);
			} else {
				Me.bin_again = true;
			}
		})
		.detach();
		let mut Initial = model::merge(&[], Vec::new(), 0);
		if let Some(S) = Cx.try_global::<Settings>() {
			let Hidden = hidden_places(S, Me.mon.is_home());
			Initial = model::shape(Initial, Hidden, &S.dock_ignored_apps, S.dock_running_divider, S.dock_show_task_manager);
		}
		Me.items = Initial;
		Me.feel_keys = feel_keys(&Me.items);
		Me.slots = model::slots(&Me.items);
		Me.icon_srcs = icon_sources(&Me.items);
		Me.reported = Me.width();
		Me

	}

	fn now_ms(&self) -> u64 {
		self.t0.elapsed().as_millis() as u64
	}

	pub fn width(&self) -> f32 {

		if super::thin::window_titles() {
			return plan::task_width_at_rest(&self.slots, &self.running_flags());
		}
		plan::middle_width_at_rest(icon_count(&self.slots), self.slots.iter().filter(|S| **S == Slot::Separator).count())

	}

	fn running_flags(&self) -> Vec<bool> {
		self.items.iter().map(|It| matches!(It, DockItem::App(a) if a.running())).collect()
	}

	pub fn refresh(&mut self, Cx: &mut Context<Self>) {

		if self.refreshing {
			self.dirty = true;
			return;
		}
		self.refreshing = true;
		Cx.spawn(async move |This, Cx| {
			loop {
				let (Rule, ThisMonitor, Shared, Recent) = This
					.update(Cx, |Me, Cx| {
						let (Rule, Monitor) = host::apps_rule(Me.mon, Cx);
						(Rule, Monitor, host::dock_count(Cx) > 1, Cx.try_global::<Settings>().is_some_and(|S| S.dock_recent_apps))
					})
					.unwrap_or((fw_win::dock::monitors::AppsWhere::Everywhere, 0, false, false));
				let (Groups, Everywhere) = Cx
					.background_executor()
					.spawn(async move {
						let Groups = super::task_feed::running_groups(Shared);
						let Everywhere: Vec<String> = if Recent {
							super::recent_apps::ensure_loaded();
							Groups.iter().map(|(Key, _)| Key.clone()).collect()
						} else {
							Vec::new()
						};
						(fw_win::dock::monitors::filter_groups(Rule, ThisMonitor, Groups, |T: &Task| fw_win::dock::monitors::monitor_of_window(T.hwnd)), Everywhere)
					})
					.await;
				let Foreground = fw_win::dock::foreground_root();
				let Again = This.update(Cx, |Me, Cx| {
					Me.running_everywhere = Everywhere;
					Me.apply(Groups, Foreground, Cx);
					let Again = Me.dirty;
					Me.dirty = false;
					Me.refreshing = Again;
					Again
				});
				if !matches!(Again, Ok(true)) {
					break;
				}
			}
		})
		.detach();

	}

	fn apply(&mut self, Groups: Vec<(String, Vec<Task>)>, Foreground: isize, Cx: &mut Context<Self>) {

		self.last_groups.clone_from(&Groups);
		self.last_foreground = Foreground;
		let Groups = model::keep_order(&mut self.seen_order, Groups);
		let (PinsLeft, PinsMainOnly) = Cx.try_global::<Settings>().map_or((false, false), |S| (S.dock_pins_left, S.dock_pins_main_only));
		let (_, Elsewhere) = self.screen_pins(Cx);
		let Pins = pins_here(&self.pins, &Elsewhere);
		let LeftOwn = pins_here(&self.left_own, &Elsewhere);
		let OwnN = if !self.mon.is_home() && PinsMainOnly { 0 } else { LeftOwn.len() };
		let (mut Items, mut Left) = if OwnN == 0 {
			(model::merge(&Pins, Groups, Foreground), Vec::new())
		} else {
			let All: Vec<PinnedApp> = LeftOwn.iter().chain(Pins.iter()).cloned().collect();
			split_own_left(model::merge(&All, Groups, Foreground), OwnN)
		};
		if let Some(S) = Cx.try_global::<Settings>() {
			let Hidden = hidden_places(S, self.mon.is_home());
			Items = model::shape(Items, Hidden, &S.dock_ignored_apps, S.dock_running_divider, S.dock_show_task_manager);
		}
		if Cx.try_global::<Settings>().is_some_and(|S| S.dock_recent_apps) {
			let mut Skip = std::borrow::Cow::Borrowed(&self.running_everywhere[..]);
			if !Elsewhere.is_empty() {
				Skip.to_mut().extend(Elsewhere.iter().flat_map(|P| P.aumid.clone().into_iter().chain(P.exe.clone())));
			}
			Items = super::recent_apps::with_recents(Items, &Skip, Cx);
		}
		if !Left.is_empty() {
			Items.retain(|I| !matches!(I, DockItem::App(A) if !A.pinned && !A.running() && Left.iter().any(|l| l.key == A.key || l.launch == A.launch)));
		}
		Left.extend(split_idle_pins(&mut Items, self.mon.is_home(), PinsLeft, PinsMainOnly));
		self.set_left_pins(Left, Cx);
		let Wanting = wanting_attention(&Items);
		let AttentionChanged = Wanting != self.wanting;
		if AttentionChanged {
			let Bounce = Cx.try_global::<Settings>().is_some_and(|S| S.dock_attention_bounce) && crate::settings::animations();
			let Before = wanting_feel_keys(&self.items, &self.wanting);
			let After = wanting_feel_keys(&Items, &Wanting);
			self.feedback.attention(&Before, &After, self.now_ms(), Bounce);
		}
		self.wanting = Wanting;
		let BadgesChanged = self.take_badges(&Items, Cx);
		if self.take_window_icons(&Items) && Items == self.items {
			self.load_icons(Cx);
		}
		if (AttentionChanged || BadgesChanged) && Items == self.items {
			Cx.notify();
			return;
		}
		if Items == self.items {
			if self.scale_changed(Cx) {
				self.load_icons(Cx);
				Cx.notify();
			}
			return;
		}
		let SameShape = Items.len() == self.items.len() && Items.iter().zip(&self.items).all(|(A, B)| item_name(A) == item_name(B));
		self.items = Items;
		hover_preview::windows_changed(&self.glass, &self.items, Cx);
		self.min_told = None;
		if !SameShape {
			if self.drag.take().is_some() {
				self.drag_watch = None;
				self.frozen = None;
			}
			self.settle = None;
			self.press_at = None;
		}
		self.feel_keys = feel_keys(&self.items);
		if self.feedback.has_pending_start() {
			for (Item, Key) in self.items.iter().zip(&self.feel_keys) {
				if matches!(Item, DockItem::App(A) if A.running()) {
					self.feedback.window_seen(Key);
				}
			}
		}
		self.slots = model::slots(&self.items);
		let IconSrcs = icon_sources(&self.items);
		let Shapes: std::collections::HashMap<&str, (Option<&IconSource>, usize, isize)> =
			self.icon_srcs.iter().flatten().map(|(K, S)| (K.as_str(), icon_shape(S))).collect();
		for (Key, Srcs) in IconSrcs.iter().flatten() {
			if Shapes.get(Key.as_str()).is_some_and(|Shape| *Shape != icon_shape(Srcs)) {
				super::icons::forget_shared(Key);
				self.icons.mark_stale_key(Key);
			}
		}
		self.icon_srcs = IconSrcs;
		self.prune_icons(Cx);
		self.load_icons(Cx);
		let W = self.width();
		if (W - self.reported).abs() > 0.5 {
			self.reported = W;
			super::host::set_width(self.mon, Kind::Middle, W, Cx);
		}
		Cx.notify();

	}

	fn scale_changed(&self, Cx: &Context<Self>) -> bool {
		(host::env_on(self.mon, Cx).unit() - self.icon_scale).abs() > 0.001 && !super::host::size_drag_active(Cx)
	}

	pub fn size_changed(&mut self, Cx: &mut Context<Self>) {

		self.load_icons(Cx);
		Cx.notify();

	}

	pub fn visibility_changed(&mut self, Cx: &mut Context<Self>) {

		self.min_told = None;
		self.tell_min_targets(0.0, &fw_win::dock::thin::Squeeze::at(0.0), false, Cx);

	}

	fn prune_icons(&mut self, Cx: &mut Context<Self>) {

		let Live: std::collections::HashSet<String> = self.icon_srcs.iter().flatten().map(|(K, _)| K.clone()).collect();
		let Dropped = self.levels.prune(&Live, icon_levels::LIMIT);
		if !Dropped.is_empty() {
			self.icons.retain(|K| Live.contains(K));
			icon_levels::retire(Dropped, Cx);
		}

	}

	fn load_icons(&mut self, Cx: &mut Context<Self>) {

		let Env = host::env_on(self.mon, Cx);
		let Scale = Env.unit();
		let Peak = Cx.global::<Settings>().dock_hover().strength().peak();
		if self.scale_changed(Cx) || Peak > self.levels_peak + 0.001 {
			self.icon_scale = Scale;
			self.levels_peak = Peak;
			self.icon_gen = self.icon_gen.wrapping_add(1);
			self.icons.mark_stale();
		}
		let GenNow = self.icon_gen;
		let Sizes = plan::icon_sizes_with_small(Scale, self.levels_peak, Env.scale);
		let Shared = host::dock_count(Cx) > 1;
		let mut Wanted: Vec<(String, Vec<IconSource>)> = self.icon_srcs.iter().flatten().cloned().collect();
		if let Some(full) = Cx.try_global::<super::bin_feed::BinState>().and_then(|S| S.full) {
			let Bin = super::bin_feed::icon_key();
			for (_, Srcs) in Wanted.iter_mut().filter(|(K, _)| *K == Bin) {
				if let Some(Own) = fw_win::dock::model::recycle_bin_icon(full) {
					Srcs.insert(0, Own);
				}
			}
		}
		Wanted.extend(self.left_pins.iter().map(|(_, Key, Srcs)| (Key.clone(), Srcs.clone())));
		for (Key, Src) in Wanted {
			if !self.icons.start_loading(&Key, Instant::now()) {
				continue;
			}
			let Sizes = Sizes.clone();
			Cx.spawn(async move |This, Cx| {
				let Asked = Src.clone();
				let AskKey = Key.clone();
				let (Made, Kept) = Cx.background_executor().spawn(async move { icons::load_levels_shared(&AskKey, &Asked, &Sizes, Shared) }).await;
				let Retry = This.update(Cx, |Me, Cx| {
					if Me.icon_gen != GenNow {
						return false;
					}
					let Set = Made.and_then(icons::to_levels);
					let Top = Set.as_ref().map(|S| S.top().clone());
					if let Some(Set) = Set
						&& let Some(Old) = Me.levels.insert(Key.clone(), Set)
					{
						icon_levels::retire(vec![Old], Cx);
					}
					let Retry = Me.icons.finish(&Key, Top, Instant::now());
					if Me.bin_again && Key == super::bin_feed::icon_key() {
						Me.bin_again = false;
						if Me.icons.mark_stale_key(&Key) {
							Me.load_icons(Cx);
						}
					}
					Cx.notify();
					if Me.left_pins.iter().any(|(_, K, _)| *K == Key)
						&& let Some(Left) = host::left_island_on(Me.mon, Cx)
					{
						Left.update(Cx, |_, Cx| Cx.notify());
					}
					Retry
				});
				if Kept.is_some() {
					Cx.background_executor().timer(icons::SHARE_LINGER).await;
				}
				drop(Kept);
				if matches!(Retry, Ok(true)) {
					Cx.background_executor().timer(icons::RETRY_AFTER).await;
					let _ = This.update(Cx, |Me, Cx| Me.load_icons(Cx));
				}
			})
			.detach();
		}

	}

	fn pointer_moved(&mut self, X: f32, Strength: magnify::Strength, ButtonDown: bool, Cx: &mut Context<Self>) {

		if !ButtonDown && self.frozen.take().is_some() {
			Cx.notify();
		}
		if Strength == magnify::Strength::Off {
			if self.presence.is_in() {
				self.presence.leave(self.now_ms());
				Cx.notify();
			}
			return;
		}
		if Strength.peak() > self.levels_peak + 0.001 {
			self.load_icons(Cx);
		}
		let Now = self.now_ms();
		let Entering = !self.presence.is_in();
		let Delta = self.pointer_x.map_or(f32::INFINITY, |Old| (Old - X).abs());
		self.pointer_x = Some(X);
		if Entering {
			self.presence.set_duration(bell_duration(Cx));
			self.presence.set_bounce(plan::lively_bounce(Cx.try_global::<crate::settings::Settings>()), Now);
			self.presence.enter(Now);
		}
		if move_needs_frame(Strength, Entering, Delta, self.presence.settled(Now)) {
			Cx.notify();
		}

	}

	fn pointer_left(&mut self, Cx: &mut Context<Self>) {

		if self.drag.is_some() {
			return;
		}
		self.frozen = None;
		if self.presence.is_in() {
			let Now = self.now_ms();
			self.presence.set_duration(bell_duration(Cx));
			self.presence.leave(Now);
			Cx.notify();
		}

	}

	fn pressed(&mut self) {

		let Now = self.now_ms();
		self.frozen = self.bell_x.or(self.pointer_x).map(|X| (X, self.presence.value(Now)));

	}

	fn pressed_at(&mut self, At: Point<Pixels>, Clicks: usize, Cx: &mut Context<Self>) {

		let RawAt = At;
		let At = if host::vertical(Cx) { point(At.y, At.x) } else { At };
		let K = host::size_on(self.mon, Cx);
		let point = (f32::from(At.x) / K, f32::from(At.y) / K);
		if self.over_leading(point.0) {
			return;
		}
		self.gap_click = None;
		self.gap_pressed = self.press_at.is_none() && super::empty::in_gap(self.last_glass, &self.last_icons, point);
		let Rooms = self.press_at.is_none() && !(self.gap_pressed && Clicks > 1);
		let EdgeIx = if Rooms { super::empty::cell_owner(&self.last_icons, point, self.last_glass[1], self.last_edge) } else { None };
		self.edge_pressed_ix = EdgeIx;
		if let Some(Ix) = EdgeIx {
			self.item_pressed(Ix, RawAt, Cx);
		} else if shows_desktop(Clicks, self.last_glass, &self.last_icons, point) {
			if super::hyperisland::takes_double_click(Cx) {
				Cx.defer(|Cx| super::hyperisland::apply(super::hyperisland::Event::Cycle, Cx));
			} else {
				crate::shell::keylayer::toggle_show_desktop();
			}
		}
		self.pressed();

	}

	fn released_at(&mut self, At: Point<Pixels>, Cx: &mut Context<Self>) {

		let At = if host::vertical(Cx) { point(At.y, At.x) } else { At };
		let K = host::size_on(self.mon, Cx);
		let point = (f32::from(At.x) / K, f32::from(At.y) / K);
		let EdgeRelease = if self.over_leading(point.0) { None } else { super::empty::cell_owner(&self.last_icons, point, self.last_glass[1], self.last_edge) };
		let EdgeDown = self.edge_pressed_ix.take().or_else(|| {
			EdgeRelease.filter(|Ix| self.press_at.is_some_and(|(PressedIx, _, _)| PressedIx == *Ix))
		});
		let EdgeClick = EdgeDown.filter(|Ix| super::empty::item_at(&self.last_icons, point, self.last_glass[1], self.last_edge) == Some(*Ix));
		let Now = self.now_ms();
		if let Some(D) = self.drag.as_mut() {
			D.moved(f32::from(At.x) / K, f32::from(At.y) / K, self.last_glass, &self.last_slots, Now);
		}
		self.released(Cx);
		if let Some(Ix) = EdgeClick {
			if self.gap_pressed && !self.swallow_click {
				self.click_after_double(Ix, Cx);
			} else {
				self.click(Ix, Cx);
			}
		}

	}

	fn click_after_double(&mut self, Ix: usize, Cx: &mut Context<Self>) {

		let Some(Item) = self.items.get(Ix).cloned() else { return };
		let Wait = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
		self.gap_click = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Duration::from_millis(u64::from(Wait))).await;
			let _ = This.update(Cx, |Me, Cx| {
				if let Some(Ix) = Me.items.iter().position(|I| same_item(I, &Item)) {
					Me.click(Ix, Cx);
				}
			});
		}));

	}

	fn released(&mut self, Cx: &mut Context<Self>) {

		self.press_at = None;
		self.edge_pressed_ix = None;
		if self.drag.is_some() {
			self.end_drag(true, Cx);
		}
		let WasPressed = self.pressed_ix.take().is_some();
		if self.frozen.take().is_some() || WasPressed {
			Cx.notify();
		}

	}

	fn item_pressed(&mut self, Ix: usize, At: Point<Pixels>, Cx: &mut Context<Self>) {

		let At = if host::vertical(Cx) { point(At.y, At.x) } else { At };
		let K = host::size_on(self.mon, Cx);
		self.press_at = Some((Ix, f32::from(At.x) / K, f32::from(At.y) / K));
		self.swallow_click = false;
		self.right.press(false);
		if self.pressed_ix != Some(Ix) {
			self.pressed_ix = Some(Ix);
			Cx.notify();
		}

	}

	pub(super) fn docks_changed(&mut self, Cx: &mut Context<Self>) {
		if !self.given.is_empty() {
			self.reload_pins(Cx);
		}
	}

	pub fn reload_pins(&mut self, Cx: &mut Context<Self>) {

		if !self.mon.is_home() {
			return;
		}
		let Docks = host::secondary_dock_monitors(Cx);
		Cx.spawn(async move |This, Cx| {
			let (Pins, Left, Given) = Cx.background_executor().spawn(async move { (super::own_pins::effective_pins(), super::own_pins::left_launchers(), super::own_pins::screen_pins(&Docks)) }).await;
			let _ = This.update(Cx, |Me, Cx| Me.take_pins(Pins, Left, Given, Cx));
		})
		.detach();

	}

	fn take_pins(&mut self, Pins: Vec<PinnedApp>, Left: Vec<PinnedApp>, Given: Vec<(PinnedApp, Option<String>)>, Cx: &mut Context<Self>) {

		for (Id, Other) in host::middle_islands(Cx) {
			if Id != self.mon {
				let (List, Own, Given) = (Pins.clone(), Left.clone(), Given.clone());
				Other.update(Cx, |O, Cx| O.set_pins(List, Own, Given, Cx));
			}
		}
		self.set_pins(Pins, Left, Given, Cx);

	}

	fn set_pins(&mut self, Pins: Vec<PinnedApp>, Left: Vec<PinnedApp>, Given: Vec<(PinnedApp, Option<String>)>, Cx: &mut Context<Self>) {
		if !self.pins_loaded || self.pins != Pins || self.left_own != Left || self.given != Given {
			self.pins = Pins;
			self.left_own = Left;
			self.given = Given;
			self.pins_loaded = true;
			self.refresh(Cx);
		}
	}

	fn screen_pins(&self, Cx: &App) -> (Vec<PinnedApp>, Vec<PinnedApp>) {

		let Name = host::monitor_name_on(self.mon, Cx);
		split_given(&self.given, self.mon.is_home(), Name.as_deref(), pins_main_only(Cx))

	}

	pub(super) fn pin_screen(&self, App: &fw_win::dock::DockApp, Cx: &App) -> Option<bool> {

		if host::dock_count(Cx) <= 1 || pins_main_only(Cx) {
			return None;
		}
		Some(App.pinned && self.screen_pins(Cx).0.iter().any(|P| is_pin(App, P)))

	}

	fn pins_shared(&self) -> (Vec<PinnedApp>, bool) {
		(self.pins.clone(), self.pins_loaded)
	}

	fn take_badges(&mut self, Items: &[DockItem], Cx: &mut Context<Self>) -> bool {

		let mut Next = Vec::new();
		for Item in Items {
			let DockItem::App(A) = Item else { continue };
			let Some(B) = fw_win::dock::badges::of(&A.windows) else { continue };
			let Kept = self.badges.iter().find(|P| P.key == A.key && P.generation == B.generation).map(|P| (P.src, P.images.clone()));
			if let Some((Src, Images)) = Kept.or_else(|| badge_images(&B.picture)) {
				Next.push(BadgePics { key: A.key.clone(), generation: B.generation, src: Src, images: Images });
			}
		}
		let Same = Next.len() == self.badges.len() && Next.iter().zip(&self.badges).all(|(N, O)| N.key == O.key && N.generation == O.generation);
		let Old = std::mem::replace(&mut self.badges, Next);
		let Retired: Vec<_> = Old
			.into_iter()
			.flat_map(|P| P.images)
			.filter(|Img| !self.badges.iter().any(|P| P.images.iter().any(|N| std::sync::Arc::ptr_eq(Img, N))))
			.collect();
		if !Retired.is_empty() {
			Cx.defer(move |Cx| {
				for Img in Retired {
					Cx.drop_image(Img, None);
				}
			});
		}
		!Same

	}

	fn take_window_icons(&mut self, Items: &[DockItem]) -> bool {

		let mut Any = false;
		let mut Seen = std::collections::HashMap::new();
		for Item in Items {
			let DockItem::App(A) = Item else { continue };
			let [Hwnd] = A.windows[..] else { continue };
			let (Now, Before) = (fw_win::dock::iconwatch::generation(Hwnd), self.icon_seen.get(&Hwnd).copied().unwrap_or(0));
			let mut Known = Now;
			if Now != Before {
				let Key = format!("app:{}", A.key);
				super::icons::forget_shared(&Key);
				if self.icons.mark_stale_key(&Key) {
					Any = true;
				} else {
					Known = Before;
				}
			}
			Seen.insert(Hwnd, Known);
		}
		self.icon_seen = Seen;
		Any

	}

	fn icon_for(&self, Ix: usize, LogicalPx: f32, Cx: &App) -> Option<std::sync::Arc<RenderImage>> {

		let (Key, _) = self.icon_srcs.get(Ix)?.as_ref()?;
		match self.levels.get(Key) {
			Some(Set) => Some(Set.pick(LogicalPx * host::env_on(self.mon, Cx).scale).clone()),
			None => self.icons.get(Key),
		}

	}

	fn tell_min_targets(&mut self, RestWidth: f32, Sq: &fw_win::dock::thin::Squeeze, Compact: bool, Cx: &App) {

		if Compact && Sq.grow > 0.0 && !Sq.is_full() && self.min_told.is_some() {
			return;
		}
		let Some(mut Glass) = host::visible_glass_rect_on(self.mon, Kind::Middle, Cx) else { return };
		let Edge = host::dock_edge(Cx);
		Glass = fw_win::dock::layout::edge_axes(Glass, Edge);
		let Unit = host::env_on(self.mon, Cx).unit();
		let Thin = Compact && Sq.grow == 0.0;
		let Away = host::dock_away_on(self.mon, Cx);
		let Now = (Glass.left, Glass.top, Glass.bottom, Unit.to_bits(), Thin, Away);
		if self.min_told == Some(Now) {
			return;
		}
		self.min_told = Some(Now);
		let CompactFrame;
		let Spans = if Thin {
			let frame = Sq.compact_frame(&Frame::at_rest(&self.rest_items, RestWidth), &self.slots);
			CompactFrame = if host::leading_is_merged(self.mon, Cx) { plan::align_leading(frame) } else { frame };
			Glass.top = Glass.bottom - fw_win::dock::layout::px(fw_win::dock::thin::THIN_HEIGHT, Unit);
			&CompactFrame.spans
		} else {
			&self.rest_items
		};
		let Prefix = host::leading_width_on(self.mon, Cx);
		let mut Targets = Vec::new();
		if Away {
			for Item in &self.items {
				let DockItem::App(A) = Item else { continue };
				Targets.extend(A.windows.iter().map(|&H| (H, [0; 4])));
			}
		} else {
			for (Item, &(X, W)) in self.items.iter().zip(Spans) {
				let DockItem::App(A) = Item else { continue };
				let (Left, Right) = min_target_span(Glass.left, Prefix + X, W, Unit);
				let R = fw_win::dock::layout::edge_axes(fw_win::dock::layout::Rect::new(Left, Glass.top, Right, Glass.bottom), Edge);
				Targets.extend(A.windows.iter().map(|&H| (H, [R.left, R.top, R.right, R.bottom])));
			}
		}
		fw_win::shellhost::shellhook::set_min_targets(self.mon.0, Targets);

	}

	fn icon_anchor_x(&self, Ix: usize, Cx: &App) -> Option<f32> {

		let CompactThin = !super::thin::window_titles()
			&& Cx.try_global::<Settings>().is_some_and(super::thin::compact_wanted)
			&& super::thin::keep_thin_on_hover(self.mon, Cx);
		let (X, W) = anchor_span(&self.rest_items, &self.slots, Ix, CompactThin, super::thin::squeeze(self.mon, Cx), self.width())?;
		let Glass = host::visible_glass_rect_on(self.mon, Kind::Middle, Cx)?;
		Some(screen_center_x(if host::vertical(Cx) { Glass.top } else { Glass.left }, host::leading_width_on(self.mon, Cx) + X, W, host::env_on(self.mon, Cx).unit()))

	}

	fn item_scrolled(&mut self, Ix: usize, Ev: &ScrollEvent, Cx: &mut Context<Self>) {

		if self.drag.is_some() {
			return;
		}
		let Some(DockItem::App(A)) = self.items.get(Ix) else { return };
		let Target = wheel_target(Cx.try_global::<Settings>(), A.running());
		if Target == WheelTarget::None {
			return;
		}
		let Lines = match Ev.delta {
			ScrollDelta::Lines(P) => if P.y != 0.0 { P.y } else { P.x },
			ScrollDelta::Pixels(P) => f32::from(P.y) / 16.0f32,
		};
		if self.vol_rest.0 != A.key {
			self.vol_rest = (A.key.clone(), 0.0);
		}
		let Notches = fw_win::appvolume::take_notches(&mut self.vol_rest.1, fw_win::appvolume::notches_of_lines(Lines, fw_win::appvolume::wheel_lines()));
		if Notches == 0 {
			return;
		}
		let Key = A.key.clone();
		let Step = super::right::wheel_step(Cx.try_global::<Settings>(), Target == WheelTarget::Overall);
		if Target == WheelTarget::Overall {
			if let Some((Volume, Muted)) = super::right::turn_system_volume(Notches, Step) {
				self.volume_shown(Key, Some(fw_win::appvolume::Level { volume: Volume, muted: Muted }), Cx);
			}
			return;
		}
		let (Key, Mine) = (Key, A.windows.clone());
		let mut All: Vec<isize> = self.last_groups.iter().flat_map(|(_, Tasks)| Tasks.iter().map(|T| T.hwnd)).collect();
		All.extend(self.items.iter().filter_map(|I| if let DockItem::App(A) = I { Some(A.windows.iter().copied()) } else { None }).flatten());
		Cx.spawn(async move |This, Cx| {
			let level = Cx.background_executor().spawn(async move { fw_win::appvolume::nudge(&Mine, &All, Notches, i32::from(Step)) }).await;
			let _ = This.update(Cx, |Me, Cx| Me.volume_shown(Key, level, Cx));
		})
		.detach();

	}

	fn volume_shown(&mut self, Key: String, level: Option<fw_win::appvolume::Level>, Cx: &mut Context<Self>) {

		self.vol_serial += 1;
		let Serial = self.vol_serial;
		self.vol_hud = Some(VolHud { key: Key, level, serial: Serial });
		Cx.notify();
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(VOL_HUD_FOR).await;
			let _ = This.update(Cx, |Me, Cx| {
				if Me.vol_hud.as_ref().is_some_and(|H| H.serial == Serial) {
					Me.vol_hud = None;
					Cx.notify();
				}
			});
		})
		.detach();

	}

	fn item_hover(&mut self, Ix: usize, On: bool, Cx: &mut Context<Self>) {

		if self.drag.is_some() {
			return;
		}
		if Cx.global::<Settings>().dock_hover().highlights() {
			Cx.notify();
		}
		if On {
			self.hover_ix = Some(Ix);
			let Info = match (self.items.get(Ix), self.icon_anchor_x(Ix, Cx)) {
				(Some(DockItem::App(A)), Some(AnchorX)) if A.running() => {
					let S = Cx.global::<crate::settings::Settings>();
					let Reach = fw_win::dock::preview::icon_reach(S.dock_magnify.strength().peak(), BASELINE + if S.dock_labels { 13.0f32 } else { 0.0 });
					Some(hover_preview::IconInfo { app: A.clone(), icon: self.icon_for(Ix, 48.0, Cx), icon_small: self.icon_for(Ix, 16.0, Cx), anchor_x: AnchorX, reach: Reach, glass: self.glass.clone() })
				}
				_ => None,
			};
			let Info = Info.filter(|_| host::claim_active(self.mon, Cx));
			let Info = Info.filter(|_| !super::panel::is_open(Cx));
			hover_preview::icon_hover(Info, Cx);
		} else if self.hover_ix == Some(Ix) {
			self.hover_ix = None;
			hover_preview::icon_hover(None, Cx);
		}

	}

	fn right_click(&mut self, Ix: usize, Cx: &mut Context<Self>) {

		if self.right.icon_up() || self.drag.is_some() {
			return;
		}
		if !Cx.global::<Settings>().dock_app_menu {
			return;
		}
		if let (Some(DockItem::Place(place)), Some(AnchorX)) = (self.items.get(Ix), self.icon_anchor_x(Ix, Cx)) {
			if !host::claim_active(self.mon, Cx) {
				super::panel::close(fw_win::dock::panel::CloseCause::ClickOutside, Cx);
				host::force_active(self.mon, Cx);
			}
			let Spot = match place {
				Place::RecycleBin => super::island_menu::Spot::RecycleBin,
				Place::Downloads => super::island_menu::Spot::Downloads,
				Place::TaskManager => super::island_menu::Spot::TaskManager,
			};
			super::island_menu::open(
				super::island_menu::MenuRequest {
					kind: host::Kind::Middle,
					spot: Spot,
					mon: self.mon,
					offered: Vec::new(),
					tray: false,
					anchor_x: AnchorX,
					glass: self.glass.clone(),
					ime: None,
				},
				Cx,
			);
			return;
		}
		let (Some(DockItem::App(App)), Some(AnchorX)) = (self.items.get(Ix), self.icon_anchor_x(Ix, Cx)) else { return };
		if !host::claim_active(self.mon, Cx) {
			super::panel::close(fw_win::dock::panel::CloseCause::ClickOutside, Cx);
			host::force_active(self.mon, Cx);
		}
		app_menu::open(app_menu::MenuRequest { app: App.clone(), icon: self.icon_for(Ix, 18.0, Cx), anchor_x: AnchorX, glass: self.glass.clone() }, Cx);

	}

	fn over_leading(&self, X: f32) -> bool {
		self.rest_prefix > 0.0 && X < self.last_glass[0] + self.rest_prefix
	}

	fn row_right_click(&mut self, At: Point<Pixels>, Shift: bool, Cx: &mut Context<Self>) {

		let At = if host::vertical(Cx) { point(At.y, At.x) } else { At };
		let Taken = std::mem::take(&mut self.icon_took);
		if self.right.row_up() || self.drag.is_some() || Taken {
			return;
		}
		let OpenGlass = |Me: &Self, Cx: &mut App| {
			let Some((X, Y)) = fw_win::dock::panel::cursor() else { return };
			let X = if host::vertical(Cx) { Y } else { X };
			super::island_menu::open(
				super::island_menu::MenuRequest {
					kind: host::Kind::Middle,
					spot: super::island_menu::Spot::Glass,
					mon: Me.mon,
					offered: Vec::new(),
					tray: false,
					anchor_x: X as f32,
					glass: Me.glass.clone(),
					ime: None,
				},
				Cx,
			);
		};
		if Shift {
			OpenGlass(self, Cx);
			return;
		}
		let K = host::size_on(self.mon, Cx);
		let point = (f32::from(At.x) / K, f32::from(At.y) / K);
		if self.over_leading(point.0) {
			return;
		}
		if super::empty::in_gap(self.last_glass, &self.last_icons, point) {
			OpenGlass(self, Cx);
		} else if let Some(Ix) = super::empty::cell_owner(&self.last_icons, point, self.last_glass[1], self.last_edge) {
			self.right_click(Ix, Cx);
		} else if super::empty::middle_is_empty(self.last_glass, &self.last_icons, point) {
			OpenGlass(self, Cx);
		}

	}

	fn drag_over_icon(&mut self, Ix: usize, Over: bool, Cx: &mut Context<Self>) {

		if !Over {
			if self.drag_raise.as_ref().is_some_and(|(I, _)| *I == Ix) {
				self.drag_raise = None;
			}
			return;
		}
		if self.drag_raise.as_ref().is_some_and(|(I, _)| *I == Ix) {
			return;
		}
		let Some(DockItem::App(App)) = self.items.get(Ix) else {
			self.drag_raise = None;
			return;
		};
		if App.windows.is_empty() {
			self.drag_raise = None;
			return;
		}
		let task = Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Duration::from_millis(700u64)).await;
			let _ = This.update(Cx, |Me, Cx| {
				if !Me.drag_raise.as_ref().is_some_and(|(I, _)| *I == Ix) || !Cx.has_active_drag() {
					return;
				}
				let Some(DockItem::App(App)) = Me.items.get(Ix) else { return };
				let Foreground = fw_win::dock::foreground_root();
				if let fw_win::dock::ClickAction::Raise(H) = model::click_action(&fw_win::switcher::mru::last_used_first(&App.windows), Foreground, fw_win::window::is_minimized(Foreground)) {
					std::thread::spawn(move || fw_win::dock::launch::activate(H));
				}
			});
		});
		self.drag_raise = Some((Ix, task));

	}

	fn files_dropped(&mut self, Ix: usize, Files: Vec<std::path::PathBuf>, Cx: &mut Context<Self>) {

		if std::mem::take(&mut self.drag_over) {
			self.pointer_left(Cx);
		}
		self.drag_raise = None;
		if Files.is_empty() {
			return;
		}
		if let Some(DockItem::Place(Place::RecycleBin)) = self.items.get(Ix) {
			std::thread::spawn(move || {
				if let Err(E) = fw_win::fileops::delete(&Files, false) {
					log::warn!("dock: the files dropped on the Recycle Bin could not be moved there: {E:#}");
				}
			});
			Cx.notify();
			return;
		}
		let Some(DockItem::App(App)) = self.items.get(Ix).cloned() else { return };
		let launch = App.launch.clone().or_else(|| {
			let Exe = App.windows.first().and_then(|&W| fw_win::dock::launch::program_of_window(W))?;
			Some(fw_win::dock::Launch::Exe { path: Exe, args: String::new() })
		});
		let Some(launch) = launch else { return };
		let Name = App.name.clone();
		std::thread::spawn(move || {
			if let Err(E) = fw_win::dock::launch::open_files(&launch, &Files) {
				log::warn!("dock: {Name} could not open the dropped files: {E:#}");
			}
		});
		Cx.notify();

	}

	fn set_left_pins(&mut self, Apps: Vec<fw_win::dock::DockApp>, Cx: &mut Context<Self>) {

		let Same = Apps.len() == self.left_pins.len() && Apps.iter().zip(&self.left_pins).all(|(A, (B, _, _))| A == B);
		if Same {
			return;
		}
		self.left_pins = Apps
			.into_iter()
			.filter_map(|A| {
				let Srcs = item_icons(&DockItem::App(A.clone()))?;
				let Key = plan::icon_key(Srcs.first()?);
				Some((A, Key, Srcs))
			})
			.collect();
		self.load_icons(Cx);
		let N = self.left_pins.len();
		if let Some(Left) = host::left_island_on(self.mon, Cx) {
			Left.update(Cx, |L, Cx| L.pins_changed(N, Cx));
		}

	}

	pub(super) fn left_pins(&self, Px: f32) -> Vec<(fw_win::dock::DockApp, Option<std::sync::Arc<RenderImage>>)> {
		self.left_pins.iter().map(|(A, Key, _)| (A.clone(), self.levels.get(Key).map(|L| L.pick(Px).clone()).or_else(|| self.icons.get(Key)))).collect()
	}

	pub(super) fn open_app_number(&mut self, N: usize, Cx: &mut Context<Self>) {
		if let Some(Ix) = nth_app(&self.items, N) {
			self.click(Ix, Cx);
		}
	}

	fn click(&mut self, Ix: usize, Cx: &mut Context<Self>) {

		if std::mem::take(&mut self.swallow_click) {
			return;
		}
		hover_preview::clicked(Cx);
		match self.items.get(Ix).cloned() {
			Some(DockItem::App(App)) => self.click_app(Ix, App, Cx),
			Some(DockItem::Place(P)) => super::actions::open_place(P),
			_ => {}
		}

	}

	fn click_app(&mut self, Ix: usize, App: fw_win::dock::DockApp, Cx: &mut Context<Self>) {

		let Foreground = fw_win::dock::foreground_root();
		let Action = model::click_action(&fw_win::switcher::mru::last_used_first(&App.windows), Foreground, fw_win::window::is_minimized(Foreground));
		if Action == fw_win::dock::ClickAction::Start && App.launch.is_none() {
			return;
		}
		let Key = self.feel_keys.get(Ix).cloned().unwrap_or_default();
		let (Now, Animate) = (self.now_ms(), crate::settings::animations());
		let Answer = feedback::answer(Action, self.feedback.start_clicked_ago(&Key, Now));
		self.feedback.click(&Key, Answer, Now, Animate);
		match Answer {
			feedback::Answer::Start => {
				let (Tx, Rx) = futures::channel::oneshot::channel::<Option<String>>();
				let Here = super::open_here::wish_with(self.mon, &App, || self.pin_of(&App), Cx);
				super::actions::click_app_reporting(&App, Foreground, Here, move |Result| {
					let _ = Tx.send(Result);
				});
				let Failed = Key.clone();
				Cx.spawn(async move |This, Cx| {
					if let Ok(Some(Text)) = Rx.await {
						let _ = This.update(Cx, |Me, Cx| Me.start_failed(&Failed, &Text, Cx));
					}
				})
				.detach();
				if !Animate {
					Cx.spawn(async move |This, Cx| {
						Cx.background_executor().timer(Duration::from_millis(feedback::START_TIMEOUT_MS + 100)).await;
						let _ = This.update(Cx, |_, Cx| Cx.notify());
					})
					.detach();
				}
			}
			feedback::Answer::StillStarting => {}
			feedback::Answer::Raise | feedback::Answer::Minimize => super::actions::click_app(&App, Foreground),
		}
		Cx.notify();

	}

	fn start_failed(&mut self, Key: &str, Text: &str, Cx: &mut Context<Self>) {

		log::info!("dock: the start did not work: {Text}");
		let (Now, Animate) = (self.now_ms(), crate::settings::animations());
		self.feedback.failed(Key, Now, Animate);
		Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Duration::from_millis(feedback::FAILED_HOLD_MS + 100)).await;
			let _ = This.update(Cx, |_, Cx| Cx.notify());
		})
		.detach();
		Cx.notify();

	}

	fn drag_pointer(&mut self, Ev: &MouseMoveEvent, Cx: &mut Context<Self>) -> bool {

		let K = host::size_on(self.mon, Cx);
		let Pos = if host::vertical(Cx) { point(Ev.position.y, Ev.position.x) } else { Ev.position };
		let (X, Y) = (f32::from(Pos.x) / K, f32::from(Pos.y) / K);
		let Left = Ev.pressed_button == Some(MouseButton::Left);
		if self.drag.is_none() {
			let Some((Ix, X0, _)) = self.press_at else { return false };
			if !Left {
				self.press_at = None;
				return false;
			}
			if reorder::press_kind(X - X0) != reorder::Press::Drag {
				return false;
			}
			self.begin_drag(Ix, X, Cx);
			if self.drag.is_none() {
				return false;
			}
		}
		if !Left {
			self.end_drag(false, Cx);
			return true;
		}
		let Now = self.now_ms();
		let Margin = host::insets_on(self.mon, Kind::Middle, Cx).margins[if host::vertical(Cx) { 1 } else { 0 }];
		let Bx = (f32::from(Pos.x) - Margin) / K - host::leading_width_on(self.mon, Cx);
		let BellMoved = self.pointer_x.is_none_or(|Old| (Old - Bx).abs() > 0.25);
		self.pointer_x = Some(Bx);
		let Slid = self.drag.as_mut().is_some_and(|D| D.moved(X, Y, self.last_glass, &self.last_slots, Now));
		if Slid || BellMoved {
			Cx.notify();
		}
		true

	}

	fn begin_drag(&mut self, Ix: usize, X: f32, Cx: &mut Context<Self>) {

		if Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_lock_icons) {
			return;
		}
		let Speed = plan::animation_speed(Cx.try_global::<crate::settings::Settings>());
		let Dur = if crate::settings::animations() { plan::paced(reorder::SLIDE_MS, Speed) } else { 0 };
		let Bounce = plan::lively_bounce(Cx.try_global::<crate::settings::Settings>());
		let Some(Drag) = reorder::Drag::begin(reorder::kinds(&self.items), Ix, X, &self.last_slots, Dur, Bounce) else { return };
		self.drag = Some(Drag);
		self.frozen = None;
		self.settle = None;
		self.swallow_click = true;
		self.pressed_ix = None;
		self.hover_ix = None;
		hover_preview::icon_hover(None, Cx);
		self.watch_drag(Cx);
		Cx.notify();

	}

	fn watch_drag(&mut self, Cx: &mut Context<Self>) {
		self.drag_watch = Some(Cx.spawn(async move |This, Cx| {
			let mut Up = 0u32;
			loop {
				Cx.background_executor().timer(Duration::from_millis(16)).await;
				let Go = This.update(Cx, |Me, Cx| {
					if Me.drag.is_none() {
						return false;
					}
					Up = if fw_win::dock::panel::any_button_down() { 0 } else { Up + 1 };
					if fw_win::dock::dragkeys::escape_down() || Up >= 5 {
						Me.end_drag(false, Cx);
						return false;
					}
					Me.carry_picture(Cx);
					true
				});
				if !matches!(Go, Ok(true)) {
					break;
				}
			}
		}));
	}

	fn carry_picture(&mut self, Cx: &mut Context<Self>) {

		let Some(Ix) = self.drag.as_ref().map(|D| D.ix) else {
			self.ghost = None;
			return;
		};
		let Some(At) = fw_win::dock::panel::cursor() else { return };
		let Takes = matches!(self.items.get(Ix), Some(DockItem::App(_)));
		super::drop_hint::show(super::drop_hint::Hint::Off, super::drop_hint::hint(Takes, super::left::at_screen(Some(At), Cx)), Cx);
		let OnIsland = host::visible_glass_rect_on(self.mon, host::Kind::Middle, Cx).is_some_and(|R| R.contains(At.0, At.1));
		if OnIsland {
			self.ghost = None;
		} else if let Some(G) = &self.ghost {
			G.move_to(At);
		} else if let Some(Img) = self.icon_for(Ix, ICON_REST, Cx) {
			let Size = Img.size(0);
			self.ghost = Img.as_bytes(0).and_then(|Px| fw_win::dock::ghost::Ghost::show(Px, Size.width.0 as u32, Size.height.0 as u32, At));
		}

	}

	fn end_drag(&mut self, Commit: bool, Cx: &mut Context<Self>) {

		self.drag_watch = None;
		self.ghost = None;
		let Some(Drag) = self.drag.take() else { return };
		super::drop_hint::clear(Cx);
		let Now = self.now_ms();
		let Pointer = Drag.pointer();
		let ToLeft = (Commit && super::left::at_screen(fw_win::dock::panel::cursor(), Cx)).then(|| self.items.get(Drag.ix).cloned()).flatten();
		let Done = Drag.finish(Commit && ToLeft.is_none(), &self.last_slots, Now);
		if let Some(DockItem::App(App)) = ToLeft {
			super::own_pins::pin_left_app(App, Cx);
		} else if Done.drop != Landing::Nothing {
			self.commit_drop(Done.drop, Cx);
		}
		if Done.dur > 0 && Done.slides.iter().any(|S| S.from != 0.0) {
			self.settle = Some((Done.slides, Now + u64::from(Done.dur), Done.dur));
		}
		if Pointer.is_some_and(|(X, Y)| reorder::off_island(X, Y, self.last_glass)) {
			self.pointer_left(Cx);
		}
		Cx.notify();

	}

	fn commit_drop(&mut self, Landing: Landing, Cx: &mut Context<Self>) {

		let Before: Vec<String> = self.pins.iter().map(|P| P.name.clone()).collect();
		let Placed = reorder::placed(Landing, &self.items, &self.pins);
		if !reorder::apply_landing(Landing, &self.items, &mut self.pins, &mut self.seen_order) {
			return;
		}
		let Groups = self.last_groups.clone();
		let Foreground = self.last_foreground;
		self.apply(Groups, Foreground, Cx);
		if let Some(Placed) = Placed {
			super::own_pins::set_order(Placed, Before, Cx);
		}

	}

	fn right_down(&mut self, Cx: &mut Context<Self>) {

		let Carrying = self.drag.is_some();
		self.right.press(Carrying);
		if Carrying {
			self.end_drag(false, Cx);
		}

	}

	fn row_middle_click(&mut self, At: Point<Pixels>, Cx: &mut Context<Self>) {

		if std::mem::take(&mut self.icon_took) {
			return;
		}
		let At = if host::vertical(Cx) { point(At.y, At.x) } else { At };
		let K = host::size_on(self.mon, Cx);
		let point = (f32::from(At.x) / K, f32::from(At.y) / K);
		if self.over_leading(point.0) {
			return;
		}
		if let Some(Ix) = super::empty::cell_owner(&self.last_icons, point, self.last_glass[1], self.last_edge) {
			self.middle_click(Ix, Cx);
		}

	}

	fn middle_click(&mut self, Ix: usize, Cx: &mut Context<Self>) {

		let Some(DockItem::App(App)) = self.items.get(Ix) else { return };
		if middle_click_job(Cx.try_global::<Settings>(), App.running()) == MiddleClick::EndTask {
			super::actions::end_task_app(fw_win::dock::winops::refs(&App.windows), App.name.clone());
			return;
		}
		let Close = Cx.global::<Settings>().dock_middle_click_close;
		match model::icon_middle_click(!App.windows.is_empty(), Close) {
			model::IconMiddleClick::CloseLast => super::actions::close_last_window(App),
			model::IconMiddleClick::NewInstance => super::actions::middle_click_app(App, super::open_here::wish_with(self.mon, App, || self.pin_of(App), Cx)),
		}

	}

	pub(super) fn pin_of(&self, App: &fw_win::dock::DockApp) -> Option<PinnedApp> {

		let launch = App.launch.as_ref()?;
		self.left_own.iter().chain(&self.pins).find(|P| P.launch == *launch).cloned()

	}
}

fn screen_center_x(GlassLeft: i32, X: f32, W: f32, Unit: f32) -> f32 {
	GlassLeft as f32 + (X + W / 2.0) * Unit
}

fn anchor_span(Rest: &[(f32, f32)], Slots: &[Slot], Ix: usize, CompactThin: bool, Sq: fw_win::dock::thin::Squeeze, RestWidth: f32) -> Option<(f32, f32)> {
	if CompactThin && !Sq.is_full() {
		Sq.compact_frame(&Frame::at_rest(Rest, RestWidth), Slots).spans.get(Ix).copied()
	} else {
		Rest.get(Ix).copied()
	}
}

fn min_target_span(GlassLeft: i32, X: f32, W: f32, Unit: f32) -> (i32, i32) {
	((GlassLeft as f32 + X * Unit).round() as i32, (GlassLeft as f32 + (X + W) * Unit).round() as i32)
}

fn move_needs_frame(Strength: magnify::Strength, Entering: bool, Delta: f32, Settled: bool) -> bool {
	Strength != magnify::Strength::Off && (Entering || !Settled || Delta >= MIN_MOVE)
}

fn region_boxes(
	OutOfGlass: &[[f32; 4]],
	Posed: &[[f32; 4]],
	Icons: &[super::empty::IconBox],
	Edge: f32,
	Scale: f32,
	Physical: impl Fn([f32; 4]) -> [f32; 4],
) -> Vec<[f32; 4]> {

	let EdgeBoxes = super::empty::edge_boxes(Icons, Edge);
	OutOfGlass.iter().chain(Posed).chain(&EdgeBoxes).map(|B| Physical(plan::to_device(*B, Scale))).collect()

}

fn icon_count(Slots: &[Slot]) -> usize {
	Slots.iter().filter(|S| **S == Slot::Icon).count()
}

fn item_icons(Item: &DockItem) -> Option<Vec<IconSource>> {
	match Item {
		DockItem::App(A) => Some(A.icon_chain()),
		DockItem::Place(P) => Some(vec![P.icon_source()]),
		DockItem::Separator => None,
	}
}

fn icon_sources(Items: &[DockItem]) -> Vec<Option<(String, Vec<IconSource>)>> {
	Items
		.iter()
		.map(|I| match I {
			DockItem::App(A) => Some((format!("app:{}", A.key), A.icon_chain())),
			_ => item_icons(I).and_then(|Srcs| Srcs.first().map(|First| (plan::icon_key(First), Srcs.clone()))),
		})
		.collect()
}

fn icon_shape(Srcs: &[IconSource]) -> (Option<&IconSource>, usize, isize) {

	let Windows: Vec<isize> = Srcs.iter().filter_map(|S| match S {
		IconSource::Window(H) => Some(*H),
		_ => None,
	})
	.collect();
	match Windows.as_slice() {
		[One] => (Srcs.first(), 1, *One),
		[] => (Srcs.first(), 0, 0),
		_ => (Srcs.first(), 2, 0),
	}

}

fn feel_keys(Items: &[DockItem]) -> Vec<String> {
	Items.iter().map(|I| if let DockItem::App(A) = I { feedback::key_of(A) } else { String::new() }).collect()
}

fn same_item(A: &DockItem, B: &DockItem) -> bool {
	match (A, B) {
		(DockItem::App(A), DockItem::App(B)) => feedback::key_of(A) == feedback::key_of(B),
		(DockItem::Place(A), DockItem::Place(B)) => A == B,
		_ => false,
	}
}

fn item_name(Item: &DockItem) -> String {
	match Item {
		DockItem::App(A) => A.name.clone(),
		DockItem::Place(Place::RecycleBin) => t!("Geri dönüşüm kutusu").to_string(),
		DockItem::Place(Place::Downloads) => t!("İndirilenler").to_string(),
		DockItem::Place(Place::TaskManager) => t!("Görev Yöneticisi").to_string(),
		DockItem::Separator => String::new(),
	}
}

fn task_button_title(Item: &DockItem, Groups: &[(String, Vec<Task>)], Foreground: isize) -> String {

	let DockItem::App(A) = Item else { return item_name(Item) };
	if !A.running() {
		return A.name.clone();
	}
	let Tasks: Option<&[Task]> = Groups
		.iter()
		.find(|(K, Ts)| K == &A.key || Ts.iter().any(|T| A.windows.contains(&T.hwnd)))
		.map(|(_, Ts)| Ts.as_slice());
	let WinTitle = Tasks.and_then(|Ts| {
		let Fg = Ts.iter().find(|T| T.hwnd == Foreground && !T.title.trim().is_empty());
		Fg.or_else(|| {
			A.windows
				.iter()
				.find_map(|H| Ts.iter().find(|T| T.hwnd == *H && !T.title.trim().is_empty()))
		})
		.or_else(|| Ts.iter().find(|T| !T.title.trim().is_empty()))
		.map(|T| T.title.trim())
	});
	format_task_title(WinTitle, &A.name)

}

fn format_task_title(WinTitle: Option<&str>, AppName: &str) -> String {

	let Some(Wt) = WinTitle.map(str::trim).filter(|S| !S.is_empty()) else {
		return AppName.to_string();
	};
	let App = AppName.trim();
	if App.is_empty() || Wt.to_lowercase().contains(&App.to_lowercase()) {
		Wt.to_string()
	} else {
		format!("{Wt} - {App}")
	}

}

#[derive(Clone, Copy)]
struct Draw {
	x: f32,
	w: f32,
	held: bool,
	dx: f32,
	up: f32,
	grow: f32,
	opacity: f32,
	mark: Option<f32>,
	failed: bool,
}

impl Render for MiddleIsland {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		Window.keep_left_to_right(true);
		let Env = host::env_on(self.mon, Cx);
		let Mon = self.mon;
		let Vertical = host::vertical(Cx);
		let Titles = super::thin::window_titles();
		let Physical = |B: [f32; 4]| if Vertical { [B[1], B[0], B[3], B[2]] } else { B };
		let K = Env.size;
		let U = move |V: f32| px(V * K);
		let empty = self.items.is_empty();
		self.glass.borrow_mut().set_hidden(empty);
		let (Pal, Fallback) = super::host::frame_palette(&self.glass, Window);
		let Strength = Cx.global::<Settings>().dock_hover().strength();
		let Highlight = Cx.global::<Settings>().dock_hover().highlights();
		if self.drag_over && !Cx.has_active_drag() {
			self.drag_over = false;
			self.drag_raise = None;
			self.pointer_left(Cx);
		}
		let Now = self.now_ms();
		if !self.presence.settled(Now) && self.frozen.is_none() {
			Window.request_animation_frame();
		}
		let Animate = !self.feedback.is_empty() && crate::settings::animations();
		if !self.feedback.is_empty() {
			self.feedback.prune(Now);
			if self.feedback.active(Now, Animate) {
				Window.request_animation_frame();
			}
		}
		if self.settle.as_ref().is_some_and(|(_, Until, _)| Now >= *Until) {
			self.settle = None;
		}
		if self.settle.is_some() || self.drag.as_ref().is_some_and(|D| D.sliding(Now)) {
			Window.request_animation_frame();
		}
		let Sq = if Titles { fw_win::dock::thin::Squeeze::at(0.0) } else { super::thin::squeeze(Mon, Cx) };
		if super::thin::animating(Mon, Cx) {
			Window.request_animation_frame();
		}
		let mut Inset = host::insets_on(Mon, Kind::Middle, Cx);
		Inset.margins = Inset.margins.map(|V| V / K);
		if Vertical { Inset.margins = [Inset.margins[1], Inset.margins[0], Inset.margins[3], Inset.margins[2]]; }
		Inset.growth /= K;
		let [Ml, _, Mr, Mb] = Inset.margins;
		let Size = Window.viewport_size();
		let (PhysicalW, PhysicalH) = (f32::from(Size.width) / K, f32::from(Size.height) / K);
		let (Vw, Vh) = if Vertical { (PhysicalH, PhysicalW) } else { (PhysicalW, PhysicalH) };
		let Real = Vw - Ml - Mr;
		let Merged = host::leading_is_merged(Mon, Cx);
		let Prefix = host::leading_width_on(Mon, Cx);
		let RestWidth = if Merged { (Real - Prefix).clamp(0.0, self.width()) }
			else if Real > 0.0 { Real.min(self.width()) } else { self.width() };
		let Rest = if Titles { plan::task_rest_layout(&self.slots, &self.running_flags(), RestWidth) } else { plan::rest_layout(&self.slots, RestWidth) };
		let Compact = !Titles && Cx.try_global::<Settings>().is_some_and(super::thin::compact_wanted);
		let LeadRemovedFull = if Merged {
			host::left_island_on(Mon, Cx)
				.map(|Row| Row.read(Cx).leading_compact_removed(fw_win::dock::thin::Squeeze::at(0.0).icon, Cx))
				.unwrap_or(0.0)
		} else {
			0.0
		};
		let EntryWidth = Compact.then(|| {
			(Prefix - LeadRemovedFull + RestWidth - fw_win::dock::thin::Squeeze::at(0.0).removed_width(&self.slots, &Rest))
				* host::env_on(Mon, Cx).unit()
		});
		super::thin::set_entry_width(Mon, EntryWidth, Cx);
		let (Pointer, Height) = match self.frozen {
			Some((X, H)) => (Some(X), H),
			None => (self.pointer_x, self.presence.value(Now)),
		};
		self.bell_x = Pointer;
		let Height = if Titles {
			0.0
		} else if super::thin::keep_thin_on_hover(Mon, Cx) {
			Height
		} else {
			Sq.bell(Height)
		};
		let LeadRemoved = if Merged && Compact && !Sq.is_full() {
			host::left_island_on(Mon, Cx)
				.map(|Row| Row.read(Cx).leading_compact_removed(Sq.icon, Cx))
				.unwrap_or(0.0)
		} else {
			0.0
		};
		let PrefixBase = (Prefix - LeadRemoved).max(0.0);
		let RawLeadGrow = if Merged && !Titles && Height > 0.0 && Strength != magnify::Strength::Off {
			Pointer
				.and_then(|X| host::left_island_on(Mon, Cx).map(|Row| Row.read(Cx).leading_magnify_extra(X + PrefixBase, Height, Strength, Sq.icon, Compact, Cx)))
				.unwrap_or(0.0)
		} else {
			0.0
		};
		let MaxLeadGrow = Inset.growth + (RestWidth * 0.35).min(48.0);
		let LeadGrow = RawLeadGrow.min(MaxLeadGrow).max(0.0);
		let LeadRatio = if RawLeadGrow > 0.001 { LeadGrow / RawLeadGrow } else { 1.0 };
		let PrefixNow = PrefixBase + LeadGrow;
		let frame = match Pointer {
			Some(X) if Height > 0.0 && Strength != magnify::Strength::Off => {
				let X = if Compact {
					let Shift = if Merged { Sq.removed_width(&self.slots, &Rest) / 2.0 } else { 0.0 };
					Sq.rest_pointer_x(X + Shift, RestWidth, &self.slots, &Rest)
				} else { X };
				let Limit = if Merged { (RestWidth + Inset.growth - LeadGrow).max(0.0) } else { RestWidth + 2.0 * Inset.growth };
				if Merged && LeadGrow > 0.0 && Limit < RestWidth {
					let Sizes: Vec<f32> = self.slots.iter().zip(&Rest)
						.filter(|(S, _)| **S == Slot::Icon)
						.map(|(_, &(Sx, Sw))| Sw * magnify::factor(X - (Sx + Sw / 2.0), Strength, Height))
						.collect();
					Frame { spans: magnify::fit(&self.slots, &Sizes, Limit), left: 0.0, width: Limit }
				} else {
					magnify::frame(&self.slots, &Rest, RestWidth, X, Height, Strength, Limit)
				}
			}
			_ => Frame::at_rest(&Rest, RestWidth),
		};
		let Labels = !Titles && Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_labels);
		let TitleSize = f32::from(
			Cx.try_global::<crate::settings::Settings>().map_or(crate::settings::DOCK_WINDOW_TITLE_SIZE, |S| S.dock_window_title_size).clamp(10, 16),
		);
		let Baseline = BASELINE + if Labels { 13.0f32 } else { 0.0 };
		let frame = if Merged { plan::align_leading(frame) } else { frame };
		let AppRemoved = if Compact && !Sq.is_full() { Sq.removed_width(&self.slots, &frame.spans) } else { 0.0 };
		let CompactShift = if Merged && Compact && !Sq.is_full() {
			(LeadRemoved + AppRemoved) / 2.0
		} else {
			0.0
		};
		Inset.margins[0] += CompactShift + PrefixNow;
		let mut Pic = if Titles {
			plan::DockPicture {
				glass: [Ml, Inset.margins[1] + MIDDLE_HEIGHT - fw_win::dock::thin::THIN_HEIGHT, RestWidth, fw_win::dock::thin::THIN_HEIGHT],
				items: frame.spans.iter().map(|&(X, W)| (Ml + X, W)).collect(),
				out_of_glass: Vec::new(),
			}
		} else if Compact {
			let mut Margins = Inset.margins;
			if Merged {
				Margins[0] -= AppRemoved / 2.0;
			}
			super::thin::compact_picture(&frame, &self.slots, Margins, Baseline, &Sq)
		} else {
			super::thin::picture(&frame, &self.slots, Inset.margins, Baseline, &Sq)
		};
		Pic.glass[0] -= PrefixNow;
		Pic.glass[2] += PrefixNow;
		if self.rest_items != Rest || self.rest_prefix != Prefix {
			self.rest_prefix = Prefix;
			self.min_told = None;
		}
		self.rest_items.clone_from(&Rest);
		self.tell_min_targets(RestWidth, &Sq, Compact, Cx);
		self.last_slots.clone_from(&Pic.items);
		self.last_glass = Pic.glass;
		self.last_edge = Vh;
		self.last_icons.clear();
		if Titles {
			self.last_icons.extend(super::empty::task_icon_boxes(&self.slots, &Pic));
		} else {
			self.last_icons.extend(super::empty::middle_icon_boxes(&self.slots, &Pic, Inset.margins[1], Baseline, DOT_DROP + if Labels { 13.0f32 } else { 0.0 }));
		}

		let Drag = self.drag.as_ref().filter(|D| D.len() == self.items.len() && Pic.items.len() == D.len());
		let Settle = self.settle.as_ref().filter(|(S, _, _)| S.len() == self.items.len());
		let TopRoom = Vh - Mb - Baseline;
		let mut Draws: Vec<Draw> = Vec::with_capacity(self.items.len());
		let mut Posed: Vec<[f32; 4]> = Vec::new();
		for (Ix, Item) in self.items.iter().enumerate() {
			let Held = Drag.is_some_and(|D| D.ix == Ix);
			let (SlotX, X, W) = match Drag {
				Some(D) => {
					let (SlotX, W) = Pic.items[D.slot_of(Ix)];
					(SlotX, if Held { D.held_x(&Pic.items, Now) } else { D.item_x(Ix, &Pic.items, Now) }, W)
				}
				None => {
					let (X, W) = Pic.items[Ix];
					(X, X + Settle.map_or(0.0, |(S, _, Dur)| S[Ix].offset(Now, *Dur)), W)
				}
			};
			let mut Draw = Draw { x: X, w: W, held: Held, dx: 0.0, grow: 0.0, up: 0.0, opacity: 1.0, mark: None, failed: false };
			if matches!(Item, DockItem::App(_) | DockItem::Place(_)) {
				let Key = self.feel_keys.get(Ix).map_or("", String::as_str);
				let (Pose, Mark, Failed) = if self.feedback.is_empty() || Key.is_empty() {
					(feedback::Pose::default(), None, false)
				} else {
					(self.feedback.pose(Key, Now), self.feedback.mark(Key, Now, Animate), self.feedback.failed_mark(Key, Now))
				};
				let Pressed = self.pressed_ix == Some(Ix);
				Draw.grow = Pose.grow - if Pressed { 0.07f32 } else { 0.0 } + if Held { reorder::LIFT_GROW } else { 0.0 };
				Draw.up = Pose.up.min((TopRoom - W).max(0.0));
				Draw.dx = Pose.dx;
				Draw.opacity = if Pressed { 0.78f32 } else if Held { reorder::LIFT_OPACITY } else { 1.0 };
				Draw.mark = Mark;
				Draw.failed = Failed;
				if Draw.up != 0.0 || Draw.grow > 0.0 || Draw.dx != 0.0 || X != SlotX {
					let B = feedback::posed_box(X, W, TopRoom, Draw.up, Draw.dx, Draw.grow);
					if B[1] < Pic.glass[1] {
						Posed.push(B);
					}
				}
			}
			Draws.push(Draw);
		}

		let Scale = Env.unit();
		let Boxes = region_boxes(&Pic.out_of_glass, &Posed, &self.last_icons, Vh, Scale, &Physical);
		let mut GlassPx = plan::to_device(Pic.glass, Scale);
		let BottomPx = (Pic.glass[1] + Pic.glass[3]) * Scale;
		let GlassH = if K == 1.0 {
			Pic.glass[3]
		} else {
			if let Some(Rest) = host::visible_glass_rect_on(Mon, Kind::Middle, Cx) {
				GlassPx[3] = if Vertical { Rest.width() } else { Rest.height() } as f32;
			}
			GlassPx[3] / Env.scale
		};
		let GlassH = if Sq.is_full() {
			GlassH
		} else {
			let FullPx = if K == 1.0 { MIDDLE_HEIGHT * Scale } else { host::visible_glass_rect_on(Mon, Kind::Middle, Cx).map_or(MIDDLE_HEIGHT * Scale, |R| if Vertical { R.width() } else { R.height() } as f32) };
			super::thin::fit_glass(&mut GlassPx, BottomPx, &Sq, Scale, FullPx);
			GlassPx[3] / Env.scale
		};
		let Leading = if Prefix > 0.0 {
			host::left_island_on(Mon, Cx).map(|Row| {
				let EndPx = (GlassPx[1] + GlassPx[3]) / Env.scale;
				Row.update(Cx, |V, _| {
					V.set_shared_room(Prefix * K, GlassH);
					V.set_shared_magnify(Pointer.map(|X| X + PrefixBase), Height * LeadRatio, Strength, Sq.icon, Compact, Baseline);
				});
				div().absolute()
					.when(!Vertical, |D| D.left(U(Pic.glass[0])).top(px(0.)).w(U(PrefixNow)).h(px(EndPx)))
					.when(Vertical, |D| D.top(U(Pic.glass[0])).left(px(0.)).h(U(PrefixNow)).w(px(EndPx)))
					.child(Row)
			})
		} else { None };
		let PhysicalGlass = Physical(GlassPx);
		let UnifiedSolid = host::unified_solid(Cx);
		let RPx = fw_win::dock::layout::px(radius(), Scale) as f32;
		let mut Boxes = Boxes;
		if LeadGrow > 0.0 {
			let Pop = (ICON_REST * (Strength.peak() - 1.0) * Height * LeadRatio + 4.0) * Scale;
			let LeadY = (GlassPx[1] - Pop).max(0.0);
			Boxes.push(Physical([GlassPx[0], LeadY, PrefixNow * Scale, GlassPx[3] + (GlassPx[1] - LeadY)]));
		}
		if UnifiedSolid {
			let StripW = RPx.min(GlassPx[2] * 0.5);
			Boxes.push(Physical([GlassPx[0] + GlassPx[2] - StripW, GlassPx[1], StripW, GlassPx[3]]));
		}
		let Snow = (!empty && crate::seasonal::on_dock(Cx) && !self.glass.borrow().merged() && !super::snow_strip::covers(Mon, Cx))
			.then(|| crate::seasonal::snow_cap(Some(PhysicalGlass.map(|V| V / Env.scale)), RPx / Env.scale, Pal.mix < 0.5));
		let Parts = hit::parts(PhysicalGlass, RPx, &Boxes, (PhysicalW * Scale).round() as i32, (PhysicalH * Scale).round() as i32);
		host::set_middle_frame(Mon, &self.glass, PhysicalGlass, Parts, Cx);
		host::set_side_squeeze(Mon, &Sq, Cx);

		let mut Cells: Vec<AnyElement> = Vec::with_capacity(self.items.len());
		let mut HeldCell: Option<AnyElement> = None;
		let DropFill = Pal.hover_fill().hsla();
		let ShadowO = super::icon_shadow::opacity(Pal, Cx);
		for (Ix, Item) in self.items.iter().enumerate() {
			let Draw { x: X, w: W, held: Held, dx: Dx, grow: Grow, up: Up, opacity: Opacity, mark: Mark, failed: Failed } = Draws[Ix];
			let (X, W) = if matches!(Item, DockItem::Separator) { (X, W) } else { plan::whole_pixels(X, W, Scale) };
			let Cell = match Item {
				DockItem::Separator if Titles => div()
					.absolute()
					.left(U(X))
					.bottom(U(Mb + (fw_win::dock::thin::THIN_HEIGHT - 22.0) / 2.0))
					.w(U(W))
					.h(U(22.0))
					.bg(Pal.separator().hsla())
					.into_any_element(),
				DockItem::Separator => div()
					.absolute()
					.when(!Vertical, |D| D.left(U(X)).bottom(U(Mb + Baseline + (ICON_REST - 36.0) * Sq.icon / 2.0)).w(U(W)).h(U(36. * Sq.icon)))
					.when(Vertical, |D| D.top(U(X)).right(U(Mb + Baseline + (ICON_REST - 36.0) * Sq.icon / 2.0)).h(U(W)).w(U(36. * Sq.icon)))
					.bg(Pal.separator().hsla())
					.into_any_element(),
				DockItem::App(_) | DockItem::Place(_) if Titles => {
					let (Running, InFront) = match Item {
						DockItem::App(A) => (A.running(), A.active),
						_ => (false, false),
					};
					let ShowTitle = Running && W >= plan::TASK_TITLE_MIN_W;
					let IconSide = if ShowTitle { plan::TASK_ICON } else { plan::TASK_PIN_ICON };
					let DrawnPx = IconSide * Scale;
					let Shown = self.icon_srcs.get(Ix).and_then(|K| K.as_ref()).and_then(|(Key, _)| self.levels.get(Key).map(|L| L.pick(DrawnPx).clone()).or_else(|| self.icons.get(Key)));
					let Picture: AnyElement = match Shown {
						Some(Img) => gpui::img(Img).size_full().into_any_element(),
						None => div()
							.size_full()
							.rounded(U(IconSide * 0.22))
							.bg(Pal.placeholder_fill().hsla())
							.flex()
							.items_center()
							.justify_center()
							.text_size(U(IconSide * 0.48))
							.text_color(Pal.text().hsla())
							.child(plan::initial(&item_name(Item)))
							.into_any_element(),
					};
					let Wants = matches!(Item, DockItem::App(A) if self.wanting.contains(&A.key));
					let Badge = match Item {
						DockItem::App(A) => self.badges.iter().find(|P| P.key == A.key).and_then(|P| {
							let (K, Side) = fw_win::dock::badges::drawn(P.src, IconSide * Scale, P.images.len() as u32);
							P.images.get(K.max(1) as usize - 1).map(|Img| (Img.clone(), Side / Scale))
						}),
						_ => None,
					};
					let Hud = match (Item, &self.vol_hud) {
						(DockItem::App(A), Some(H)) if H.key == A.key => Some(vol_hud_look(H.level)),
						_ => None,
					};
					let Pressed = self.pressed_ix == Some(Ix);
					let BtnBg = if Pressed {
						Pal.press_plate().hsla()
					} else if InFront && Running {
						Pal.pressed_fill().hsla()
					} else if Running {
						Pal.field_fill().hsla()
					} else {
						gpui::hsla(0., 0., 0., 0.)
					};
					let IconBox = div()
						.relative()
						.flex_shrink_0()
						.w(U(IconSide))
						.h(U(IconSide))
						.child(Picture)
						.when_some(Badge, |D, (Img, Side)| D.child(gpui::img(Img).absolute().top(U(-1.0)).right(U(-1.0)).size(U(Side))))
						.when(Wants, |D| {
							let R = (IconSide * 0.34).clamp(6.0, 9.0);
							D.child(div().absolute().bottom(U(-1.0)).right(U(-1.0)).size(U(R)).rounded_full().bg(look::attention_dot().hsla()).border(U(1.0)).border_color(gpui::hsla(0., 0., 1., 0.9)))
						});
					let HoverBg = Pal.hover_fill().hsla();
					div()
						.id(("dock-item", Ix))
						.absolute()
						.left(U(X + Dx))
						.bottom(U(Mb + (fw_win::dock::thin::THIN_HEIGHT - plan::TASK_BTN_H) / 2.0 + Up))
						.w(U(W))
						.h(U(plan::TASK_BTN_H))
						.rounded(U(6.0))
						.bg(BtnBg)
						.opacity(Opacity)
						.hover(move |S| S.bg(HoverBg))
						.cursor_pointer()
						.flex()
						.flex_row()
						.items_center()
						.when(ShowTitle, |D| D.px(U(10.0)).gap(U(8.0)))
						.when(!ShowTitle, |D| D.justify_center())
						.child(IconBox)
						.when(ShowTitle, |D| {
							D.child(
								div()
									.flex_1()
									.min_w_0()
									.whitespace_nowrap()
									.overflow_hidden()
									.text_ellipsis()
									.text_size(U(TitleSize))
									.text_color(if InFront { Pal.text().hsla() } else { Pal.text_secondary().hsla() })
									.when(InFront, |D| D.font_weight(gpui::FontWeight::MEDIUM))
									.child(task_button_title(Item, &self.last_groups, self.last_foreground)),
							)
						})
						.when_some(Hud, |D, (Glyph, Text, Fill)| {
							let (Plate, Ink, Track) = (gpui::hsla(0., 0., 0., 0.84), gpui::hsla(0., 0., 1., 1.), gpui::hsla(0., 0., 1., 0.28));
							let Bar = (W * 0.45).clamp(18.0, 48.0);
							D.child(
								div()
									.absolute()
									.inset_0()
									.rounded(U(6.0))
									.bg(Plate)
									.flex()
									.flex_row()
									.items_center()
									.justify_center()
									.gap(U(5.0))
									.child(Icon::new(Glyph).size(U(13.0)).text_color(Ink))
									.child(div().text_size(U(11.0)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(Ink).child(Text))
									.when(ShowTitle, |D| D.child(div().w(U(Bar)).h(U(3.0)).rounded_full().bg(Track).child(div().h_full().w(U(Bar * Fill)).rounded_full().bg(Ink)))),
							)
						})
						.when(Running || Mark.is_some() || Failed, |D| {
							let Wide = InFront && Running;
							let (BaseW, Dh) = if ShowTitle {
								if Wide { ((W - 20.0).clamp(20.0, 48.0), 3.0) } else { (6.0, 3.0) }
							} else if Wide {
								(16.0, 3.0)
							} else {
								(6.0, 3.0)
							};
							let (Color, Size) = if Running {
								(Pal.running_dot(Wide).hsla(), 1.0)
							} else if let Some(Phase) = Mark {
								let (Fade, Size) = feedback::mark_look(Phase);
								let mut c = Pal.running_dot(false).hsla();
								c.a *= Fade;
								(c, Size)
							} else {
								(look::failed_dot().hsla(), 1.0)
							};
							let (Dw, Dh) = (BaseW * Size, Dh * Size);
							let Left = if ShowTitle {
								if Wide { 10.0 } else { 10.0 + (plan::TASK_ICON - Dw) / 2.0 }
							} else {
								(W - Dw) / 2.0
							};
							D.child(div().absolute().bottom(U(2.0)).left(U(Left)).w(U(Dw)).h(U(Dh)).rounded_full().bg(Color))
						})
						.on_mouse_down(MouseButton::Left, Cx.listener(move |Me, Ev: &MouseDownEvent, _, Cx| Me.item_pressed(Ix, Ev.position, Cx)))
						.on_click(Cx.listener(move |Me, _, _, Cx| {
							Me.press_at = None;
							Me.click(Ix, Cx)
						}))
						.drag_over::<ExternalPaths>(move |S, _, _, _| S.bg(DropFill))
						.on_drag_move::<ExternalPaths>(Cx.listener(move |Me, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| {
							Me.drag_over_icon(Ix, Ev.bounds.contains(&Ev.event.position), Cx)
						}))
						.on_drop(Cx.listener(move |Me, Paths: &ExternalPaths, _, Cx| Me.files_dropped(Ix, Paths.paths().to_vec(), Cx)))
						.on_hover(Cx.listener(move |Me, On: &bool, _, Cx| Me.item_hover(Ix, *On, Cx)))
						.on_mouse_up(MouseButton::Right, Cx.listener(move |Me, Ev: &MouseUpEvent, _, Cx| {
							if Ev.modifiers.shift {
								return;
							}
							Me.icon_took = true;
							Me.right_click(Ix, Cx);
						}))
						.on_mouse_up(MouseButton::Middle, Cx.listener(move |Me, _, _, Cx| {
							Me.icon_took = true;
							Me.middle_click(Ix, Cx)
						}))
						.on_scroll(Cx.listener(move |Me, Ev: &ScrollEvent, _, Cx| Me.item_scrolled(Ix, Ev, Cx)))
						.into_any_element()
				}
				DockItem::App(_) | DockItem::Place(_) => {
					let DrawnPx = W * Scale;
					let Shown = self.icon_srcs.get(Ix).and_then(|K| K.as_ref()).and_then(|(Key, _)| self.levels.get(Key).map(|L| L.pick(DrawnPx).clone()).or_else(|| self.icons.get(Key)));
					let Under = ShadowO.zip(self.icon_srcs.get(Ix).and_then(|K| K.as_ref())).and_then(|(O, (Key, _))| Some((self.levels.get(Key)?.shadow(DrawnPx)?, O)));
					let Picture: AnyElement = match Shown {
						Some(Img) => match Under {
							Some((S, O)) => div().relative().size_full().child(super::icon_shadow::layer(S, O)).child(gpui::img(Img).size_full()).into_any_element(),
							None => gpui::img(Img).size_full().into_any_element(),
						},
						None => div()
							.size_full()
							.rounded(U(W * 0.24))
							.bg(Pal.placeholder_fill().hsla())
							.flex()
							.items_center()
							.justify_center()
							.text_size(U(W * 0.45))
							.child(plan::initial(&item_name(Item)))
							.into_any_element(),
					};
					let (Running, InFront) = match Item {
						DockItem::App(A) => (A.running(), A.active),
						_ => (false, false),
					};
					let Posed = W + 2.0 * Grow * W;
					let Wants = matches!(Item, DockItem::App(A) if self.wanting.contains(&A.key));
					let Dot = Wants.then(|| (W * 0.26).clamp(7.0, 14.0) * Posed / W);
					let Badge = match Item {
						DockItem::App(A) => self.badges.iter().find(|P| P.key == A.key).and_then(|P| {
							let (K, Side) = fw_win::dock::badges::drawn(P.src, Posed * Scale, P.images.len() as u32);
							P.images.get(K.max(1) as usize - 1).map(|Img| (Img.clone(), Side / Scale))
						}),
						_ => None,
					};
					let HasMarks = Badge.is_some() || Dot.is_some();
					let Marks = |D: gpui::Div| {
						D.when_some(Badge, |D, (Img, Side)| D.child(gpui::img(Img).absolute().top(U(0.0)).right(U(0.0)).size(U(Side))))
							.when_some(Dot, |D, R| {
								D.child(
									div()
										.absolute()
										.bottom(U(0.0))
										.right(U(0.0))
										.size(U(R))
										.rounded_full()
										.bg(look::attention_dot().hsla())
										.border(U((R * 0.14).max(1.0)))
										.border_color(gpui::hsla(0., 0., 1., 0.9)),
								)
							})
					};
					let Hud = match (Item, &self.vol_hud) {
						(DockItem::App(A), Some(H)) if H.key == A.key => Some(vol_hud_look(H.level)),
						_ => None,
					};
					let Picture = if Grow == 0.0 && Up == 0.0 && Dx == 0.0 && Opacity == 1.0 {
						if !HasMarks { Picture } else { Marks(div().absolute().left(U(0.0)).top(U(0.0)).size(U(W)).child(Picture)).into_any_element() }
					} else {
						let G = Grow * W;
						Marks(div().absolute().when(!Vertical, |D| D.left(U(Dx - G)).top(U(-Up - G))).when(Vertical, |D| D.top(U(Dx - G)).left(U(-Up - G))).w(U(W + 2.0 * G)).h(U(W + 2.0 * G)).opacity(Opacity).child(Picture)).into_any_element()
					};
					let Plate = (Highlight && self.hover_ix == Some(Ix) && self.drag.is_none()).then(|| {
						let (Along, TowardEdge, Away) = highlight_pads(W, Baseline, GlassH / K);
						let (Pw, Ph) = (W + 2.0 * Along, W + Away + TowardEdge);
						div()
							.absolute()
							.when(!Vertical, |D| D.left(U(-Along)).top(U(-Away)).w(U(Pw)).h(U(Ph)))
							.when(Vertical, |D| D.top(U(-Along)).left(U(-Away)).h(U(Pw)).w(U(Ph)))
							.rounded(U(4.0))
							.bg(Pal.hover_fill().hsla())
					});
					div()
						.id(("dock-item", Ix))
						.absolute()
						.when(!Vertical, |D| D.left(U(X)).bottom(U(Mb + Baseline)))
						.when(Vertical, |D| D.top(U(X)).right(U(Mb + Baseline)))
						.w(U(W))
						.h(U(W))
						.cursor_pointer()
						.children(Plate)
						.child(Picture)
						.when_some(Hud, |D, (Glyph, Text, Fill)| {
							let (Plate, Ink, Track) = (gpui::hsla(0., 0., 0., 0.82), gpui::hsla(0., 0., 1., 1.), gpui::hsla(0., 0., 1., 0.28));
							let Bar = W * 0.56;
							D.child(
								div()
									.absolute()
									.left(U(0.0))
									.top(U(0.0))
									.w(U(W))
									.h(U(W))
									.rounded(U(W * 0.24))
									.bg(Plate)
									.flex()
									.flex_col()
									.items_center()
									.justify_center()
									.child(Icon::new(Glyph).size(U(W * 0.34)).text_color(Ink))
									.child(div().text_size(U(W * 0.25)).line_height(U(W * 0.30)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(Ink).child(Text))
									.child(div().mt(U(W * 0.03)).w(U(Bar)).h(U(W * 0.05)).rounded_full().bg(Track).child(div().h_full().w(U(Bar * Fill)).rounded_full().bg(Ink))),
							)
						})
						.when(Labels && !Held, |D| {
							let Lw = if Compact { Rest[Ix].1 * Sq.icon + 2.0 } else { ICON_REST + 2.0 };
							D.child(
								div()
									.absolute()
									.top(U(W + 1.0))
									.left(U((W - Lw) / 2.0))
									.w(U(Lw))
									.h(U(13.0f32))
									.flex()
									.justify_center()
									.text_size(U(10.0))
									.line_height(U(13.0f32))
									.text_color(Pal.text().hsla())
									.overflow_hidden()
									.child(div().min_w_0().whitespace_nowrap().overflow_hidden().text_ellipsis().child(item_name(Item))),
							)
						})
						.when(Running || Mark.is_some() || Failed, |D| {
							let Wide = InFront && Running;
							let (Dw, Dh) = look::running_dot_size(Wide);
							let (Color, Size) = if Running {
								(Pal.running_dot(Wide).hsla(), 1.0)
							} else if let Some(Phase) = Mark {
								let (Fade, Size) = feedback::mark_look(Phase);
								let mut c = Pal.running_dot(false).hsla();
								c.a *= Fade;
								(c, Size)
							} else {
								(look::failed_dot().hsla(), 1.0)
							};
							let (Dw, Dh) = (Dw * Size, Dh * Size);
							D.child(div().absolute().when(!Vertical, |D| D.bottom(U(-DOT_DROP - if Labels { 13.0f32 } else { 0.0 })).left(U((W - Dw) / 2.0)).w(U(Dw)).h(U(Dh))).when(Vertical, |D| D.right(U(-DOT_DROP - if Labels { 13.0f32 } else { 0.0 })).top(U((W - Dw) / 2.0)).w(U(Dh)).h(U(Dw))).rounded_full().bg(Color))
						})
						.on_mouse_down(MouseButton::Left, Cx.listener(move |Me, Ev: &MouseDownEvent, _, Cx| Me.item_pressed(Ix, Ev.position, Cx)))
						.on_click(Cx.listener(move |Me, _, _, Cx| {
							Me.press_at = None;
							Me.click(Ix, Cx)
						}))
						.drag_over::<ExternalPaths>(move |S, _, _, _| S.bg(DropFill))
						.on_drag_move::<ExternalPaths>(Cx.listener(move |Me, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| {
							Me.drag_over_icon(Ix, Ev.bounds.contains(&Ev.event.position), Cx)
						}))
						.on_drop(Cx.listener(move |Me, Paths: &ExternalPaths, _, Cx| Me.files_dropped(Ix, Paths.paths().to_vec(), Cx)))
						.on_hover(Cx.listener(move |Me, On: &bool, _, Cx| Me.item_hover(Ix, *On, Cx)))
						.on_mouse_up(MouseButton::Right, Cx.listener(move |Me, Ev: &MouseUpEvent, _, Cx| {
							if Ev.modifiers.shift {
								return;
							}
							Me.icon_took = true;
							Me.right_click(Ix, Cx);
						}))
						.on_mouse_up(MouseButton::Middle, Cx.listener(move |Me, _, _, Cx| {
							Me.icon_took = true;
							Me.middle_click(Ix, Cx)
						}))
						.on_scroll(Cx.listener(move |Me, Ev: &ScrollEvent, _, Cx| Me.item_scrolled(Ix, Ev, Cx)))
						.into_any_element()
				}
			};
			if Held {
				HeldCell = Some(Cell);
			} else {
				Cells.push(Cell);
			}
		}
		Cells.extend(HeldCell);

		let Fill = (Fallback && !empty).then(|| {
			let R = U(radius());
			let (Fx, Fy, Fw, Fh) = if UnifiedSolid {
				let X0 = PhysicalGlass[0].round();
				let Y0 = PhysicalGlass[1].round();
				let X1 = (PhysicalGlass[0] + PhysicalGlass[2]).round();
				let Y1 = (PhysicalGlass[1] + PhysicalGlass[3]).round();
				(px(X0 / Env.scale), px(Y0 / Env.scale), px((X1 - X0) / Env.scale), px((Y1 - Y0) / Env.scale))
			} else if Vertical {
				(U(Pic.glass[1]), U(Pic.glass[0]), px(GlassH), U(Pic.glass[2]))
			} else {
				(U(Pic.glass[0]), U(Pic.glass[1]), U(Pic.glass[2]), px(GlassH))
			};
			div()
				.absolute()
				.left(Fx)
				.top(Fy)
				.w(Fw)
				.h(Fh)
				.when(!UnifiedSolid, |D| D.rounded(R))
				.when(UnifiedSolid && !Vertical, |D| D.rounded_l(R))
				.when(UnifiedSolid && Vertical, |D| D.rounded_t(R))
				.bg(Pal.fallback_fill().hsla())
		});
		div()
			.size_full()
			.text_size(U(13.))
			.text_color(Pal.text().hsla())
			.children(Fill)
			.children(Snow)
			.children(super::drop_hint::overlay(super::drop_hint::middle(Cx), Pal, Some(if Vertical { [U(Pic.glass[1]), U(Pic.glass[0]), px(GlassH), U(Pic.glass[2])] } else { [U(Pic.glass[0]), U(Pic.glass[1]), U(Pic.glass[2]), px(GlassH)] }), U(radius()), false))
			.child(
				div()
					.id("dock-row")
					.absolute()
					.left(px(0.))
					.top(px(0.))
					.size_full()
					.on_mouse_move(Cx.listener(move |Me, Ev: &MouseMoveEvent, _, Cx| {
						if Me.drag_pointer(Ev, Cx) {
							super::thin::pointer_on_island(Mon, Cx);
							return;
						}
						let Strength = Cx.global::<Settings>().dock_hover().strength();
						let K = host::size_on(Mon, Cx);
						super::thin::pointer_on_island(Mon, Cx);
						let (P, Margin) = if Vertical { (Ev.position.y, 1) } else { (Ev.position.x, 0) };
						let X = (f32::from(P) - host::insets_on(Mon, Kind::Middle, Cx).margins[Margin]) / K - (CompactShift + PrefixBase);
						Me.pointer_moved(X, Strength, Ev.pressed_button.is_some(), Cx);
					}))
					.on_mouse_down(MouseButton::Right, Cx.listener(|Me, _, _, Cx| Me.right_down(Cx)))
					.on_mouse_up(MouseButton::Right, Cx.listener(|Me, Ev: &MouseUpEvent, _, Cx| Me.row_right_click(Ev.position, Ev.modifiers.shift, Cx)))
					.on_mouse_up(MouseButton::Middle, Cx.listener(|Me, Ev: &MouseUpEvent, _, Cx| Me.row_middle_click(Ev.position, Cx)))
					.on_mouse_down(MouseButton::Left, Cx.listener(|Me, Ev: &MouseDownEvent, _, Cx| Me.pressed_at(Ev.position, Ev.click_count, Cx)))
					.on_mouse_up(MouseButton::Left, Cx.listener(|Me, Ev: &MouseUpEvent, _, Cx| Me.released_at(Ev.position, Cx)))
					.on_mouse_up_out(MouseButton::Left, Cx.listener(|Me, Ev: &MouseUpEvent, _, Cx| Me.released_at(Ev.position, Cx)))
					.on_hover(Cx.listener(|Me, Hovered: &bool, _, Cx| {
						if !*Hovered {
							Me.pointer_left(Cx);
						}
					}))
					.on_drag_move::<ExternalPaths>(Cx.listener(move |Me, Ev: &DragMoveEvent<ExternalPaths>, _, Cx| {
						if !Ev.bounds.contains(&Ev.event.position) {
							if std::mem::take(&mut Me.drag_over) {
								Me.pointer_left(Cx);
							}
							return;
						}
						Me.drag_over = true;
						let Strength = Cx.global::<Settings>().dock_hover().strength();
						let K = host::size_on(Mon, Cx);
						super::thin::pointer_on_island(Mon, Cx);
						let (P, Margin) = if Vertical { (Ev.event.position.y, 1) } else { (Ev.event.position.x, 0) };
						let X = (f32::from(P) - host::insets_on(Mon, Kind::Middle, Cx).margins[Margin]) / K - (CompactShift + PrefixBase);
						Me.pointer_moved(X, Strength, false, Cx);
					}))
					.children(Leading)
					.children(Cells),
			)

	}
}

fn highlight_pads(W: f32, Baseline: f32, GlassH: f32) -> (f32, f32, f32) {

	let Along = (W * 0.33).clamp(4.0, (fw_win::dock::layout::icon_gap() * 0.8).max(4.0));
	let Below = (Baseline - 2.0f32).max(0.0);
	let Above = (GlassH - Baseline - W - 2.0f32).max(0.0);
	(Along, Along.min(Below), Along.min(Above))

}

struct BadgePics {
	key: String,
	generation: u64,
	src: u32,
	images: Vec<std::sync::Arc<RenderImage>>,
}

fn badge_images(P: &fw_win::trayhost::IconBitmap) -> Option<(u32, Vec<std::sync::Arc<RenderImage>>)> {

	let ToImage = |B: fw_win::trayhost::IconBitmap| {
		let Buf = image::RgbaImage::from_raw(B.width, B.height, B.bgra)?;
		Some(std::sync::Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))
	};
	let Images: Vec<_> = (1..=fw_win::dock::badges::MAX_FACTOR).map_while(|K| fw_win::dock::badges::enlarged(P, K).and_then(ToImage)).collect();
	(!Images.is_empty()).then(|| (P.width.max(P.height), Images))

}

fn wanting_attention(Items: &[DockItem]) -> Vec<String> {
	Items
		.iter()
		.filter_map(|I| match I {
			DockItem::App(A) if A.windows.iter().any(|H| fw_win::dock::attention::wants(*H)) => Some(A.key.clone()),
			_ => None,
		})
		.collect()
}

fn wanting_feel_keys(Items: &[DockItem], Wanting: &[String]) -> Vec<String> {
	Items
		.iter()
		.filter_map(|I| match I {
			DockItem::App(A) if Wanting.contains(&A.key) => Some(feedback::key_of(A)),
			_ => None,
		})
		.collect()
}

fn nth_app(Items: &[DockItem], N: usize) -> Option<usize> {
	Items.iter().enumerate().filter(|(_, I)| matches!(I, DockItem::App(_))).nth(N).map(|(Ix, _)| Ix)
}

fn take_idle_pins(Items: &mut Vec<DockItem>) -> Vec<fw_win::dock::DockApp> {

	let mut Out = Vec::new();
	Items.retain(|I| match I {
		DockItem::App(A) if A.pinned && !A.running() => {
			Out.push(A.clone());
			false
		}
		_ => true,
	});
	Out

}

fn hidden_places(S: &Settings, Home: bool) -> model::HiddenPlaces {

	if !Home && S.dock_places_main_only {
		return model::HiddenPlaces::ALL;
	}
	model::HiddenPlaces { recycle_bin: S.dock_hide_recycle_bin, downloads: S.dock_hide_downloads }

}

fn split_own_left(mut Items: Vec<DockItem>, N: usize) -> (Vec<DockItem>, Vec<fw_win::dock::DockApp>) {

	let Rest = Items.split_off(N.min(Items.len()));
	let Left = Items
		.into_iter()
		.filter_map(|I| match I {
			DockItem::App(A) => Some(A),
			_ => None,
		})
		.collect();
	(Rest, Left)

}

fn pins_here<'a>(Pins: &'a [PinnedApp], Elsewhere: &[PinnedApp]) -> std::borrow::Cow<'a, [PinnedApp]> {
	if Elsewhere.is_empty() { Pins.into() } else { Pins.iter().filter(|P| !Elsewhere.contains(P)).cloned().collect() }
}

fn pins_main_only(Cx: &App) -> bool {
	Cx.try_global::<Settings>().is_some_and(|S| S.dock_pins_main_only)
}

fn split_given(Given: &[(PinnedApp, Option<String>)], Home: bool, Name: Option<&str>, MainOnly: bool) -> (Vec<PinnedApp>, Vec<PinnedApp>) {

	if MainOnly {
		return (Vec::new(), Vec::new());
	}
	let (Here, Elsewhere): (Vec<_>, Vec<_>) = Given.iter().cloned().partition(|(_, Dock)| if Home { Dock.is_none() } else { Dock.is_some() && Dock.as_deref() == Name });
	(Here.into_iter().map(|(Pin, _)| Pin).collect(), Elsewhere.into_iter().map(|(Pin, _)| Pin).collect())

}

fn is_pin(App: &fw_win::dock::DockApp, Pin: &PinnedApp) -> bool {
	App.name == Pin.name && App.launch.as_ref() == Some(&Pin.launch)
}

fn split_idle_pins(Items: &mut Vec<DockItem>, Home: bool, PinsLeft: bool, PinsMainOnly: bool) -> Vec<fw_win::dock::DockApp> {

	let Left = if !Home && PinsMainOnly {
		let _ = take_idle_pins(Items);
		Vec::new()
	} else if PinsLeft {
		take_idle_pins(Items)
	} else {
		Vec::new()
	};
	while matches!(Items.first(), Some(DockItem::Separator)) {
		Items.remove(0);
	}
	model::drop_lone_separator(Items);
	Left

}

fn shows_desktop(Clicks: usize, Glass: fw_win::dock::empty_spot::Box4, Icons: &[super::empty::IconBox], point: (f32, f32)) -> bool {

	if Clicks != 2 {
		return false;
	}
	if super::empty::middle_is_empty(Glass, Icons, point) {
		return true;
	}
	fw_win::dock::empty_spot::contains(Glass, point)
		&& Icons.iter().any(|B| {
			let BandH = DOT_DROP.min(B.mark[3]);
			let Band = [B.mark[0], B.mark[1] + B.mark[3] - BandH, B.mark[2], BandH];
			fw_win::dock::empty_spot::contains(Band, point)
		})

}

#[cfg(test)]
mod tests {
	use super::format_task_title;
	use super::nth_app;
	use super::pins_here;
	use super::split_idle_pins;
	use super::split_own_left;
	use super::take_idle_pins;

	#[test]
	fn the_places_are_on_the_main_docks_only_when_asked() {

		use super::{Settings, hidden_places, model::HiddenPlaces};
		let off = Settings::default();
		assert_eq!(hidden_places(&off, true), HiddenPlaces::NONE);
		assert_eq!(hidden_places(&off, false), HiddenPlaces::NONE, "off: every dock has both");
		let On = Settings { dock_places_main_only: true, ..Default::default() };
		assert_eq!(hidden_places(&On, true), HiddenPlaces::NONE);
		assert_eq!(hidden_places(&On, false), HiddenPlaces::ALL);
		let NoBin = Settings { dock_hide_recycle_bin: true, ..On };
		assert_eq!(hidden_places(&NoBin, true), HiddenPlaces { recycle_bin: true, downloads: false }, "the main dock still follows the hide switches");
		assert_eq!(hidden_places(&NoBin, false), HiddenPlaces::ALL);

	}

	#[test]
	fn the_highlight_plate_stays_on_the_glass() {

		assert_eq!(super::highlight_pads(48.0, 12.0, 72.0), (8.0, 8.0, 8.0));
		assert_eq!(super::highlight_pads(12.0, 12.0, 72.0), (4.0, 4.0, 4.0));
		assert_eq!(super::highlight_pads(24.0, 6.0, 36.0), (7.92, 4.0, 4.0));
		let (Along, TowardEdge, Away) = super::highlight_pads(40.0, 0.0, 40.0);
		assert!(Along > 0.0 && TowardEdge == 0.0 && Away == 0.0);

	}

	#[test]
	fn task_button_title_shows_window_title_and_app_name() {

		assert_eq!(format_task_title(Some("notes.rs - Visual Studio Code"), "Visual Studio Code"), "notes.rs - Visual Studio Code");
		assert_eq!(format_task_title(Some("draft.md"), "Notepad"), "draft.md - Notepad");
		assert_eq!(format_task_title(Some("   "), "Explorer"), "Explorer");
		assert_eq!(format_task_title(None, "Explorer"), "Explorer");

	}

	#[test]
	fn a_double_click_on_the_middle_islands_glass_shows_the_desktop() {

		use super::super::empty::IconBox;
		use super::shows_desktop;
		let Glass = [0.0, 0.0, 200.0, 72.0];
		let Icons = [
			IconBox { ix: 0, icon: [80.0, 10.0, 40.0, 40.0], mark: [80.0, 50.0, 40.0, 7.0] },
			IconBox { ix: 1, icon: [140.0, 10.0, 40.0, 40.0], mark: [140.0, 50.0, 40.0, 20.0] },
		];
		let Padding = (8.0, 36.0);
		assert!(!shows_desktop(1, Glass, &Icons, Padding));
		assert!(!shows_desktop(1, Glass, &Icons, (100.0, 53.0)));
		assert!(shows_desktop(2, Glass, &Icons, Padding));
		assert!(!shows_desktop(2, Glass, &Icons, (100.0, 30.0)));
		assert!(shows_desktop(2, Glass, &Icons, (100.0, 53.0)));
		assert!(!shows_desktop(2, Glass, &Icons, (160.0, 56.0)), "the name");
		assert!(shows_desktop(2, Glass, &Icons, (160.0, 66.0)), "the mark's band");
		assert!(!shows_desktop(2, Glass, &Icons, (1.0, 1.0)));
		assert!(!shows_desktop(2, Glass, &Icons, (205.0, 36.0)));

	}

	#[test]
	fn a_click_that_waited_finds_its_own_item_again() {

		use super::same_item;
		use fw_win::dock::IconSource;
		let App = |Key: &str, Name: &str| DockItem::App(fw_win::dock::DockApp { key: Key.into(), name: Name.into(), pinned: false, launch: None, icon: IconSource::Packaged(Key.into()), windows: Vec::new(), active: false });
		assert!(same_item(&App("a", "A"), &App("a", "A - changed")));
		assert!(!same_item(&App("a", "A"), &App("b", "A")));
		let (Bin, Downloads) = (DockItem::Place(Place::RecycleBin), DockItem::Place(Place::Downloads));
		assert!(same_item(&Bin, &Bin) && !same_item(&Bin, &Downloads), "the places have no key of their own, but are told apart");
		assert!(!same_item(&Bin, &DockItem::Separator));

	}

	#[test]
	fn the_pinned_apps_that_are_not_running_leave_for_the_left_island() {

		use fw_win::dock::{IconSource, Launch, PinnedApp};
		let Pin = |Id: &str| PinnedApp { name: Id.into(), aumid: Some(Id.into()), exe: None, launch: Launch::Packaged(Id.into()), icon: IconSource::Packaged(Id.into()) };
		let Pins = vec![Pin("a"), Pin("b")];
		let Running = vec![("b".to_string(), vec![Task { hwnd: 2, title: "B".into(), pid: 2, exe: None, app_id: Some("b".into()), minimized: false, relaunch: None }])];
		let mut Items = model::merge(&Pins, Running, 0);
		let Left = take_idle_pins(&mut Items);
		assert_eq!(Left.iter().map(|a| a.key.as_str()).collect::<Vec<_>>(), ["a"], "a is pinned and not running");
		assert!(Items.iter().any(|i| matches!(i, DockItem::App(a) if a.key == "b")), "b runs: it stays in the middle");
		assert!(!Items.iter().any(|i| matches!(i, DockItem::App(a) if a.key == "a")));

	}

	#[test]
	fn a_pin_given_to_one_screen_is_only_a_running_app_on_another_screens_dock() {

		use fw_win::dock::{IconSource, Launch, PinnedApp};
		let Pin = |Id: &str| PinnedApp { name: Id.into(), aumid: Some(Id.into()), exe: None, launch: Launch::Packaged(Id.into()), icon: IconSource::Packaged(Id.into()) };
		let task = |Hwnd: isize, Id: &str| Task { hwnd: Hwnd, title: Id.into(), pid: Hwnd as u32, exe: None, app_id: Some(Id.into()), minimized: false, relaunch: None };
		let Apps = |Items: &[DockItem]| Items.iter().filter_map(|I| match I { DockItem::App(A) => Some((A.key.clone(), A.pinned)), _ => None }).collect::<Vec<_>>();
		let (Pins, Elsewhere) = (vec![Pin("a"), Pin("b"), Pin("c")], [Pin("b")]);
		assert_eq!(Apps(&model::merge(&pins_here(&Pins, &Elsewhere), Vec::new(), 0)), [("a".to_string(), true), ("c".to_string(), true)]);
		let Open = vec![("b".to_string(), vec![task(2, "b")])];
		assert_eq!(Apps(&model::merge(&pins_here(&Pins, &Elsewhere), Open, 0)), [("a".to_string(), true), ("c".to_string(), true), ("b".to_string(), false)]);
		assert!(matches!(pins_here(&Pins, &[]), std::borrow::Cow::Borrowed(_)));

	}

	#[test]
	fn the_pins_on_the_main_screen_only_are_all_on_the_main_dock_whatever_screen_they_were_given_to() {

		use fw_win::dock::{IconSource, Launch, PinnedApp};
		let Pin = |Id: &str| PinnedApp { name: Id.into(), aumid: Some(Id.into()), exe: None, launch: Launch::Packaged(Id.into()), icon: IconSource::Packaged(Id.into()) };
		let Apps = |Items: &[DockItem]| Items.iter().filter_map(|I| match I { DockItem::App(A) => Some(A.key.clone()), _ => None }).collect::<Vec<_>>();
		let Pins = vec![Pin("a"), Pin("b"), Pin("c")];
		let Given = [(Pin("b"), Some("left".to_string())), (Pin("c"), None)];
		let Shown = |Home: bool, Name: Option<&str>, MainOnly: bool| {
			let (_, Elsewhere) = super::split_given(&Given, Home, Name, MainOnly);
			let mut Items = model::merge(&pins_here(&Pins, &Elsewhere), Vec::new(), 0);
			let _ = split_idle_pins(&mut Items, Home, false, MainOnly);
			Apps(&Items)
		};
		assert_eq!(Shown(true, None, false), ["a", "c"]);
		assert_eq!(Shown(false, Some("left"), false), ["a", "b"]);
		assert_eq!(Shown(false, Some("right"), false), ["a"]);
		assert_eq!(Shown(true, None, true), ["a", "b", "c"]);
		assert!(Shown(false, Some("left"), true).is_empty());
		assert!(Shown(false, Some("right"), true).is_empty());
		assert_eq!(super::split_given(&Given, false, Some("left"), true), (Vec::new(), Vec::new()));
		assert_eq!(super::split_given(&Given, false, Some("left"), false), (vec![Pin("b")], vec![Pin("c")]));

	}

	#[test]
	fn pins_main_only_drops_idle_pins_on_secondary_monitors_only() {

		use fw_win::dock::{IconSource, Launch, PinnedApp};
		let Pin = |Id: &str| PinnedApp { name: Id.into(), aumid: Some(Id.into()), exe: None, launch: Launch::Packaged(Id.into()), icon: IconSource::Packaged(Id.into()) };
		let task = |Hwnd: isize, Id: &str| Task { hwnd: Hwnd, title: Id.into(), pid: Hwnd as u32, exe: None, app_id: Some(Id.into()), minimized: false, relaunch: None };
		let Pins = vec![Pin("a"), Pin("b")];
		let Running = || vec![("b".to_string(), vec![task(2, "b")]), ("c".to_string(), vec![task(3, "c")])];
		fn app_keys(Items: &[DockItem]) -> Vec<&str> {
			Items.iter().filter_map(|I| match I { DockItem::App(A) => Some(A.key.as_str()), _ => None }).collect()
		}

		let mut SecOff = model::merge(&Pins, Running(), 0);
		assert!(split_idle_pins(&mut SecOff, false, false, false).is_empty());
		assert_eq!(app_keys(&SecOff), ["a", "b", "c"]);
		let mut SecLeft = model::merge(&Pins, Running(), 0);
		assert_eq!(split_idle_pins(&mut SecLeft, false, true, false).iter().map(|A| A.key.as_str()).collect::<Vec<_>>(), ["a"]);
		assert_eq!(app_keys(&SecLeft), ["b", "c"]);
		let mut SecBoth = model::merge(&Pins, Running(), 0);
		assert!(split_idle_pins(&mut SecBoth, false, true, true).is_empty());
		assert_eq!(app_keys(&SecBoth), ["b", "c"]);

		let mut SecOn = model::merge(&Pins, Running(), 0);
		assert!(split_idle_pins(&mut SecOn, false, false, true).is_empty());
		assert_eq!(app_keys(&SecOn), ["b", "c"]);

		let mut HomePlain = model::merge(&Pins, Running(), 0);
		assert!(split_idle_pins(&mut HomePlain, true, false, true).is_empty());
		assert_eq!(app_keys(&HomePlain), ["a", "b", "c"]);
		let mut HomeLeft = model::merge(&Pins, Running(), 0);
		let Left = split_idle_pins(&mut HomeLeft, true, true, true);
		assert_eq!(Left.iter().map(|A| A.key.as_str()).collect::<Vec<_>>(), ["a"]);
		assert_eq!(app_keys(&HomeLeft), ["b", "c"]);

		let mut SecDiv = model::shape(model::merge(&Pins, vec![("c".to_string(), vec![task(3, "c")])], 0), model::HiddenPlaces::NONE, "", true, false);
		assert!(split_idle_pins(&mut SecDiv, false, false, true).is_empty());
		assert!(!matches!(SecDiv.first(), Some(DockItem::Separator)));
		assert_eq!(app_keys(&SecDiv), ["c"]);

		let mut SecEmpty = model::merge(&Pins, Vec::new(), 0);
		assert!(split_idle_pins(&mut SecEmpty, false, false, true).is_empty());
		assert!(app_keys(&SecEmpty).is_empty());
		assert!(!SecEmpty.iter().any(|I| matches!(I, DockItem::Separator)));

	}

	#[test]
	fn the_left_islands_own_launchers_leave_the_middle_island_whether_they_run_or_not() {

		use fw_win::dock::{IconSource, Launch, PinnedApp};
		let Pin = |Id: &str| PinnedApp { name: Id.into(), aumid: Some(Id.into()), exe: None, launch: Launch::Packaged(Id.into()), icon: IconSource::Packaged(Id.into()) };
		let task = |Hwnd: isize, Id: &str| Task { hwnd: Hwnd, title: Id.into(), pid: Hwnd as u32, exe: None, app_id: Some(Id.into()), minimized: false, relaunch: None };
		let (Own, Pins) = (vec![Pin("l"), Pin("m")], vec![Pin("p")]);
		let Running = || vec![("l".to_string(), vec![task(1, "l")]), ("r".to_string(), vec![task(2, "r")])];
		let All: Vec<PinnedApp> = Own.iter().chain(&Pins).cloned().collect();
		let (Items, Left) = split_own_left(model::merge(&All, Running(), 1), Own.len());
		assert_eq!(Left.iter().map(|a| (a.key.as_str(), a.running(), a.active)).collect::<Vec<_>>(), [("l", true, true), ("m", false, false)], "each took its own windows: the launcher shows that its app runs");
		assert_eq!(Items, model::merge(&Pins, vec![("r".to_string(), vec![task(2, "r")])], 1));
		let (Items, Left) = split_own_left(model::merge(&Pins, Running(), 0), 0);
		assert!(Left.is_empty());
		assert_eq!(Items, model::merge(&Pins, Running(), 0));

	}
	use super::{BASELINE, L, vol_hud_look, DOT_DROP, DockItem, ICON_REST, MIN_MOVE, Place, Slot, Task, icon_count, icon_shape, icon_sources, item_icons, look, magnify, model, move_needs_frame, plan};

	#[test]
	fn an_icons_shape_tells_a_lone_window_from_a_group() {

		use fw_win::dock::IconSource;
		let F = |P: &str| IconSource::File(P.into());
		let Lone = |H| [F("a.exe"), IconSource::Window(H)];
		assert_ne!(icon_shape(&Lone(1)), icon_shape(&Lone(2)), "another lone window is another picture");
		assert_eq!(
			icon_shape(&[F("a.exe"), IconSource::Window(1), IconSource::Window(2)]),
			icon_shape(&[F("a.exe"), IconSource::Window(2), IconSource::Window(1)]),
			"a group's windows stand in no order"
		);
		assert_ne!(icon_shape(&Lone(1)), icon_shape(&[F("a.exe"), IconSource::Window(1), IconSource::Window(2)]), "a group is not a lone window");
		assert_ne!(icon_shape(&Lone(1)), icon_shape(&[F("b.exe"), IconSource::Window(1)]), "another first source is another picture");

	}

	#[test]
	fn two_apps_that_share_a_program_file_keep_their_icons_apart() {

		use std::path::PathBuf;
		use fw_win::dock::IconSource;
		let task = |Hwnd: isize, Id: &str| Task {
			hwnd: Hwnd,
			title: String::new(),
			pid: Hwnd as u32,
			exe: Some(PathBuf::from(r"C:\wx\WeChatAppEx.exe")),
			app_id: Some(Id.into()),
			minimized: false,
			relaunch: None,
		};
		let Groups = |A: isize, B: isize| {
			vec![
				("tencent.wmpf.wxa_1".to_string(), vec![task(A, "tencent.wmpf.wxa_1")]),
				("tencent.wmpf.wxb_2".to_string(), vec![task(B, "tencent.wmpf.wxb_2")]),
			]
		};
		let Keys = |Items: &[DockItem]| -> Vec<(String, Vec<IconSource>)> {
			icon_sources(Items).into_iter().flatten().filter(|(K, _)| K.starts_with("app:")).collect()
		};
		let Apps = model::merge(&[], Groups(1, 2), 0);
		let Got = Keys(&Apps);
		assert_eq!(Got.len(), 2);
		assert_eq!(Got[0].1.first(), Got[1].1.first(), "the same first source: the runtime's program file");
		assert_ne!(Got[0].0, Got[1].0, "an icon per app: one applet's logo is not drawn for another");
		let Reordered = model::merge(&[], vec![("tencent.wmpf.wxa_1".to_string(), vec![task(2, "tencent.wmpf.wxa_1"), task(1, "tencent.wmpf.wxa_1")])], 0);
		assert_eq!(Keys(&Reordered)[0].0, Got[0].0);

	}

	#[test]
	fn the_nth_app_skips_the_places_and_the_separator() {

		let Items = model::merge(&[], Vec::new(), 0);
		assert_eq!(nth_app(&Items, 0), None);
		let Running = vec![
			("a".to_string(), vec![Task { hwnd: 1, title: "A".into(), pid: 1, exe: None, app_id: Some("a".into()), minimized: false, relaunch: None }]),
			("b".to_string(), vec![Task { hwnd: 2, title: "B".into(), pid: 2, exe: None, app_id: Some("b".into()), minimized: false, relaunch: None }]),
		];
		let Items = model::merge(&[], Running, 0);
		let Apps: Vec<usize> = (0..3).filter_map(|N| nth_app(&Items, N)).collect();
		assert_eq!(Apps.len(), 2);
		assert!(Apps.iter().all(|&ix| matches!(Items[ix], DockItem::App(_))));
		assert!(Apps[0] < Apps[1]);

	}

	#[test]
	fn the_icon_shows_the_level_it_was_turned_to() {

		use fw_win::appvolume::Level;
		let look = |Volume: f32, Muted: bool| vol_hud_look(Some(Level { volume: Volume, muted: Muted }));
		let (Glyph, Text, Fill) = look(0.65, false);
		assert!(matches!(Glyph, L::Volume2) && Text == "65" && (Fill - 0.65).abs() < 1e-6);
		assert!(matches!(look(0.30, false).0, L::Volume1));
		let (Glyph, Text, Fill) = look(0.0, false);
		assert!(matches!(Glyph, L::Volume) && Text == "0" && Fill == 0.0);
		let (Glyph, Text, Fill) = look(0.40, true);
		assert!(matches!(Glyph, L::VolumeX) && Text == "40" && Fill == 0.0, "muted: the number stays, the bar is empty");
		let (Glyph, Text, Fill) = vol_hud_look(None);
		assert!(matches!(Glyph, L::VolumeOff) && Text == "\u{2013}" && Fill == 0.0);
		assert_eq!(look(1.0, false).1, "100");

	}

	#[test]
	fn the_wheel_turns_the_overall_volume_when_its_switch_is_on_and_the_apps_otherwise() {

		use super::{WheelTarget, wheel_target};
		use crate::settings::Settings;
		let S = |App: bool, Overall: bool| Settings { dock_scroll_volume: App, dock_scroll_volume_overall: Overall, ..Default::default() };
		assert_eq!(wheel_target(None, true), WheelTarget::App, "without settings the wheel turns the app's own level, as it always did");
		assert_eq!(wheel_target(Some(&S(true, false)), true), WheelTarget::App);
		assert_eq!(wheel_target(Some(&S(true, false)), false), WheelTarget::None, "a pinned app that plays nothing has no level of its own");
		assert_eq!(wheel_target(Some(&S(true, true)), true), WheelTarget::Overall, "the overall switch wins beside the app's own");
		assert_eq!(wheel_target(Some(&S(false, true)), true), WheelTarget::Overall, "the overall volume is no app's: its switch alone turns it");
		assert_eq!(wheel_target(Some(&S(false, true)), false), WheelTarget::Overall, "and it turns over a pinned app's icon too");
		assert_eq!(wheel_target(Some(&S(false, false)), true), WheelTarget::None, "both off: nothing turns");
		assert_eq!(wheel_target(Some(&S(false, false)), false), WheelTarget::None);
		assert_eq!(Settings::default().dock_scroll_volume_overall, false, "the new switch is off until asked for");

	}

	#[test]
	fn a_middle_click_ends_the_task_only_with_its_switch_on_and_a_running_app() {

		use super::{MiddleClick, middle_click_job};
		use crate::settings::Settings;
		let S = |EndTask: bool| Settings { dock_middle_click_end_task: EndTask, ..Default::default() };
		assert_eq!(middle_click_job(None, true), MiddleClick::AnotherInstance, "without settings the middle click is another instance, as it always was");
		assert_eq!(middle_click_job(None, false), MiddleClick::AnotherInstance);
		assert_eq!(middle_click_job(Some(&S(false)), true), MiddleClick::AnotherInstance, "the switch off keeps the middle click as it was");
		assert_eq!(middle_click_job(Some(&S(false)), false), MiddleClick::AnotherInstance);
		assert_eq!(middle_click_job(Some(&S(true)), true), MiddleClick::EndTask, "on, a running app's task ends");
		assert_eq!(middle_click_job(Some(&S(true)), false), MiddleClick::AnotherInstance, "a pinned app that is not running has no task to end: another instance");
		assert_eq!(Settings::default().dock_middle_click_end_task, false, "the new switch is off until asked for");

	}

	#[test]
	fn a_pointer_move_draws_a_frame_only_when_something_could_look_different() {

		use magnify::Strength::{Full, Off, Subtle};
		assert!(!move_needs_frame(Off, true, 100.0, false));
		assert!(!move_needs_frame(Off, false, 100.0, true));
		assert!(move_needs_frame(Full, true, 0.0, true));
		assert!(move_needs_frame(Subtle, false, 0.0, false));
		assert!(move_needs_frame(Full, false, MIN_MOVE, true));
		assert!(move_needs_frame(Full, false, 3.0, true));
		assert!(!move_needs_frame(Full, false, MIN_MOVE - 0.01, true));
		assert!(!move_needs_frame(Full, false, 0.0, true));

	}

	#[test]
	fn a_minimize_target_is_the_icon_at_rest_on_the_screen() {

		use super::min_target_span;
		assert_eq!(min_target_span(811, 100.0, 48.0, 1.0), (911, 959));
		assert_eq!(min_target_span(811, 100.0, 48.0, 1.5), (961, 1033));
		let (L, R) = min_target_span(2811, 0.0, 48.0, 1.25);
		assert_eq!((L, R - L), (2811, 60));

	}

	#[test]
	fn an_icons_anchor_follows_the_dock_unit_at_every_size() {
		for (Unit, First, Fourth) in [(0.85, 528.9, 630.05), (1.0, 534.0, 653.0), (1.2, 540.8, 683.6), (1.4, 547.6, 714.2), (1.25 * 1.4, 559.5, 767.75)] {
			let A = super::screen_center_x(500, 12.0, 44.0, Unit);
			let B = super::screen_center_x(500, 12.0 + 54.0 + 54.0 + 11.0, 44.0, Unit);
			assert!((A - First).abs() < 0.01 && (B - Fourth).abs() < 0.01, "unit {Unit}: {A} {B}");
		}
	}

	#[test]
	fn an_icons_anchor_is_its_rest_centre_on_the_screen_at_any_scale() {

		assert_eq!(super::screen_center_x(700, 12.0, 44.0, 1.0), 734.0, "12 + 22 px into the glass");
		assert_eq!(super::screen_center_x(1050, 12.0, 44.0, 1.5), 1101.0);
		assert_eq!(super::screen_center_x(700, 12.0 + 3.0 * 54.0, 44.0, 1.0), 734.0 + 162.0);
		let Rest = plan::rest_layout(&[Slot::Icon, Slot::Icon, Slot::Separator, Slot::Icon], plan::middle_width_at_rest(3, 1));
		assert_eq!(Rest[0], (12.0, 44.0));
		assert_eq!(Rest[1].0, 66.0);

	}

	#[test]
	fn a_compact_thin_anchor_is_the_compact_centre_not_the_rest_centre() {

		let Slots = vec![Slot::Icon; 5];
		let Width = plan::middle_width_at_rest(5, 0);
		let Rest = plan::rest_layout(&Slots, Width);
		let Thin = fw_win::dock::thin::Squeeze::at(0.0);
		let Centre = |(X, W): (f32, f32)| X + W / 2.0;
		let First = super::anchor_span(&Rest, &Slots, 0, true, Thin, Width).unwrap();
		let Middle = super::anchor_span(&Rest, &Slots, 2, true, Thin, Width).unwrap();
		let Last = super::anchor_span(&Rest, &Slots, 4, true, Thin, Width).unwrap();
		assert!(Centre(First) > Centre(Rest[0]), "{First:?} against {:?}", Rest[0]);
		assert_eq!(Centre(Middle), Centre(Rest[2]));
		assert!(Centre(Last) < Centre(Rest[4]), "{Last:?} against {:?}", Rest[4]);
		assert_eq!(super::anchor_span(&Rest, &Slots, 0, false, Thin, Width), Some(Rest[0]));
		assert_eq!(super::anchor_span(&Rest, &Slots, 0, true, fw_win::dock::thin::Squeeze::FULL, Width), Some(Rest[0]));

	}

	#[test]
	fn icons_are_counted_without_the_separator() {

		assert_eq!(icon_count(&[Slot::Icon, Slot::Separator, Slot::Icon, Slot::Icon]), 3);
		assert_eq!(icon_count(&[]), 0);

	}

	#[test]
	fn the_places_have_icons_and_the_separator_has_none() {

		assert!(item_icons(&DockItem::Separator).is_none());
		assert!(item_icons(&DockItem::Place(Place::RecycleBin)).is_some());
		assert!(item_icons(&DockItem::Place(Place::Downloads)).is_some());
		assert!(item_icons(&DockItem::Place(Place::TaskManager)).is_some());

	}

	#[test]
	fn the_dock_before_the_first_refresh_is_the_two_places() {

		let Items = model::merge(&[], Vec::new(), 0);
		let Slots = model::slots(&Items);
		assert_eq!(Slots, vec![Slot::Icon, Slot::Icon]);
		assert_eq!(plan::middle_width_at_rest(2, 0), fw_win::dock::layout::middle_width(&[44.0, 44.0], 0));

	}

	fn task(Hwnd: isize, Title: &str, App: &str) -> Task {
		Task { hwnd: Hwnd, title: Title.into(), pid: Hwnd as u32, exe: Some(std::path::PathBuf::from(App)), app_id: None, minimized: false, relaunch: None }
	}

	#[test]
	fn a_refresh_that_changes_nothing_on_the_island_gives_equal_items() {

		let Groups = |T1: &str, T2: &str, Min: bool| {
			let mut B = task(11, T2, "c:/apps/b.exe");
			B.minimized = Min;
			vec![("c:/apps/a.exe".to_string(), vec![task(10, T1, "c:/apps/a.exe")]), ("c:/apps/b.exe".to_string(), vec![B])]
		};
		let Base = model::merge(&[], Groups("one", "two", false), 10);
		assert_eq!(Base, model::merge(&[], Groups("a loading page", "another", true), 10));
		assert_eq!(Base, model::merge(&[], Groups("one", "two", false), 10));
		assert_ne!(Base, model::merge(&[], Groups("one", "two", false), 11));
		let mut More = Groups("one", "two", false);
		More[0].1.push(task(12, "x", "c:/apps/a.exe"));
		assert_ne!(Base, model::merge(&[], More, 10));
		assert_ne!(Base, model::merge(&[], Groups("one", "two", false)[..1].to_vec(), 10));

	}

	#[test]
	fn the_running_marks_stand_below_the_icons_inside_the_island_and_the_icons_grow_into_the_headroom() {

		let GrownTop = BASELINE + ICON_REST * magnify::MAX_PEAK;
		let Over = GrownTop - fw_win::dock::layout::MIDDLE_HEIGHT;
		assert!(Over > 0.0 && Over + 1.0 <= fw_win::dock::layout::HEADROOM, "the grown icon reaches {Over} px over the glass; the headroom is {}", fw_win::dock::layout::HEADROOM);
		assert!(BASELINE - DOT_DROP - look::running_dot_size(true).1 >= 0.0, "the mark stays inside the island");

	}

	#[test]
	fn a_resting_icon_sits_in_the_middle_of_the_island() {

		let Above = fw_win::dock::layout::MIDDLE_HEIGHT - BASELINE - ICON_REST;
		assert_eq!(Above, BASELINE, "as much room over the icon as under it");

	}

	#[test]
	fn a_minimize_target_follows_whether_the_dock_is_away() {

		let Text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/dock/middle.rs")).unwrap().replace("\r\n", "\n");
		let Host = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/dock/host.rs")).unwrap().replace("\r\n", "\n");
		let Tell = &Text[Text.find("fn tell_min_targets").unwrap()..];
		let Tell = &Tell[..Tell.find("\n\tfn icon_anchor_x").unwrap()];
		assert!(Tell.contains("host::dock_away_on"), "the away state is asked");
		assert!(Tell.contains("[0; 4]"), "away: every window is told an empty rectangle");
		assert!(Tell.contains("min_told"), "the away state is part of what was last told");
		assert!(Host.contains("pub fn dock_away_on"), "the host names the away state");
		assert!(Host.contains("D.tucked || D.fullscreen"), "away is tucked or full-screen");
		assert!(Host.contains("visibility_changed"), "a visibility change re-tells at once");
		assert!(Text.contains("pub fn visibility_changed"), "the middle island re-tells on a visibility change");

	}

	#[test]
	fn edge_boxes_are_transformed_once_into_physical_device_pixels() {

		let icon = super::super::empty::IconBox { ix: 0, icon: [20.0, 10.0, 44.0, 44.0], mark: [20.0, 54.0, 44.0, 7.0] };
		let OutOfGlass = [[10.0, 2.0, 44.0, 44.0]];
		let Posed = [[30.0, 4.0, 44.0, 44.0]];
		let Edge = 76.0;

		let Horiz = super::region_boxes(&OutOfGlass, &Posed, &[icon], Edge, 1.5, |B| B);
		assert_eq!(Horiz, vec![[15.0, 3.0, 66.0, 66.0], [45.0, 6.0, 66.0, 66.0], [30.0, 81.0, 66.0, 33.0]]);

		let Vert = super::region_boxes(&OutOfGlass, &Posed, &[icon], Edge, 1.5, |B| [B[1], B[0], B[3], B[2]]);
		assert_eq!(Vert, vec![[3.0, 15.0, 66.0, 66.0], [6.0, 45.0, 66.0, 66.0], [81.0, 30.0, 33.0, 66.0]]);

	}
}

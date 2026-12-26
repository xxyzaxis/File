use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::*;
use fw_win::dock::hover::Slot;
use fw_win::dock::layout::MIDDLE_HEIGHT;
use fw_win::dock::magnify::{Frame, Presence};
use fw_win::dock::thin::{Model, Squeeze, Zone};
use fw_win::dock::zoomwatch::{self, ZoomWatch};

use super::host::{self, Kind, MonId};
use super::plan::{self, DockPicture};
use crate::settings::Settings;

const MAXIMIZED_TRANSITION_MS: u32 = 200;

fn transition_duration(Animations: bool, MaximizedTransition: bool, Speed: u8) -> u32 {

	if !Animations {
		return 0;
	}
	if MaximizedTransition {
		plan::paced(MAXIMIZED_TRANSITION_MS, Speed)
	} else {
		plan::hover_duration(true, Speed)
	}

}

static ENABLED: AtomicBool = AtomicBool::new(false);

static TITLES: AtomicBool = AtomicBool::new(false);

pub fn window_titles() -> bool {
	TITLES.load(Ordering::Relaxed)
}

pub fn titles_wanted(S: &Settings) -> bool {
	S.dock_window_titles && !S.dock_unified && S.dock_backdrop_always && S.dock_maximized_backdrop.is_on() && S.dock_position == crate::settings::DockPosition::Bottom
}

pub fn set_window_titles(On: bool) {
	TITLES.store(On, Ordering::Relaxed);
}
static KICK: Mutex<Option<UnboundedSender<()>>> = Mutex::new(None);

pub fn task_changed() {
	if ENABLED.load(Ordering::Relaxed)
		&& let Some(Tx) = KICK.lock().unwrap_or_else(|P| P.into_inner()).as_ref()
	{
		let _ = Tx.unbounded_send(());
	}
}

struct MonThin {
	mon: MonId,
	model: Model,
	on_band: bool,
	zone: Option<Zone>,
	grow: Presence,
	last_maximized: bool,
	waker: Option<Task<()>>,
	wake_gen: u64,
}

impl MonThin {
	fn new(Mon: MonId, Enabled: bool, KeepThinOnHover: bool, ThinWhenIdle: bool) -> MonThin {

		let mut Grow = Presence::new(plan::hover_duration(crate::settings::animations(), 100));
		Grow.enter(0);
		let mut model = Model::new();
		model.inputs.enabled = Enabled;
		model.inputs.keep_thin_on_hover = KeepThinOnHover;
		model.inputs.thin_when_idle = ThinWhenIdle;
		MonThin { mon: Mon, model, on_band: false, zone: None, grow: Grow, last_maximized: false, waker: None, wake_gen: 0 }

	}

	fn saw(&mut self, OnBand: bool, OneBar: bool) -> (bool, bool) {

		let Now = OnBand || OneBar;
		let Real = std::mem::replace(&mut self.on_band, OnBand) != OnBand;
		let Thin = std::mem::replace(&mut self.model.inputs.maximized, Now) != Now;
		if Thin && !Now {
			self.model.inputs.near = false;
		}
		(Real, Thin)

	}
}

struct ThinHost {
	mons: Vec<MonThin>,
	enabled: bool,
	keep_thin_on_hover: bool,
	thin_when_idle: bool,
	watch_maximized: bool,
	first_read_pending: bool,
	one_bar: bool,
	titles: bool,
	t0: Instant,
	watch: Option<ZoomWatch>,
	reading: bool,
	read_again: bool,
	poll_alive: bool,
	poller: Option<Task<()>>,
}

impl Global for ThinHost {}

impl ThinHost {
	fn now_ms(&self) -> u64 {
		self.t0.elapsed().as_millis() as u64
	}

	fn mon(&self, Mon: MonId) -> Option<&MonThin> {
		self.mons.iter().find(|M| M.mon == Mon)
	}

	fn mon_mut(&mut self, Mon: MonId) -> Option<&mut MonThin> {
		self.mons.iter_mut().find(|M| M.mon == Mon)
	}
}

fn me(Cx: &mut App) -> Option<&mut ThinHost> {
	if Cx.has_global::<ThinHost>() { Some(Cx.global_mut::<ThinHost>()) } else { None }
}

pub fn squeeze(Mon: MonId, Cx: &App) -> Squeeze {
	Cx.try_global::<ThinHost>().and_then(|H| H.mon(Mon).map(|M| Squeeze::at(M.grow.value(H.now_ms())))).unwrap_or(Squeeze::FULL)
}

pub fn compact_wanted(S: &Settings) -> bool {
	S.dock_compact_when_thin || S.dock_middle_low
}

pub fn keep_thin_on_hover(Mon: MonId, Cx: &App) -> bool {
	Cx.try_global::<ThinHost>().and_then(|H| H.mon(Mon).map(|M| M.model.inputs.keep_thin_on_hover)).unwrap_or(false)
}

pub fn animating(Mon: MonId, Cx: &App) -> bool {
	Cx.try_global::<ThinHost>().and_then(|H| H.mon(Mon).map(|M| !M.grow.settled(H.now_ms()))).unwrap_or(false)
}

pub fn is_maximized_on(Mon: MonId, Cx: &App) -> bool {
	Cx.try_global::<ThinHost>().and_then(|H| H.mon(Mon).map(|M| M.on_band)).unwrap_or(false)
}

pub fn is_zoomed_on(Mon: MonId, Cx: &App) -> bool {
	Cx.try_global::<ThinHost>().and_then(|H| H.mon(Mon).map(|M| M.model.inputs.zoomed)).unwrap_or(false)
}

pub fn is_read_pending(Cx: &App) -> bool {
	Cx.try_global::<ThinHost>().is_some_and(|H| H.first_read_pending)
}

pub fn band_is_thin(Cx: &App) -> bool {
	band_is_thin_on(MonId::HOME, Cx)
}

pub fn band_is_thin_on(_mon: MonId, Cx: &App) -> bool {
	match Cx.try_global::<ThinHost>() {
		Some(H) => H.enabled,
		None => Cx.try_global::<Settings>().is_some_and(|S| S.dock_thin_when_maximized),
	}
}

pub fn picture(frame: &Frame, Slots: &[Slot], Margins: [f32; 4], Baseline: f32, Sq: &Squeeze) -> DockPicture {

	let Full = plan::picture(frame, Slots, Margins, Baseline);
	if Sq.is_full() {
		return Full;
	}
	let Mt = Margins[1];
	let Glass = [Full.glass[0], Mt + MIDDLE_HEIGHT - Sq.glass_h, Full.glass[2], Sq.glass_h];
	let Items: Vec<(f32, f32)> = Slots
		.iter()
		.zip(&Full.items)
		.map(|(S, &(X, W))| match S {
			Slot::Icon => {
				let W2 = W * Sq.icon;
				(X + (W - W2) / 2.0, W2)
			}
			Slot::Separator => (X, W),
		})
		.collect();
	let Bottom = Mt + MIDDLE_HEIGHT - Baseline;
	let OutOfGlass = Slots.iter().zip(&Items).filter(|(S, _)| **S == Slot::Icon).map(|(_, &(X, W))| [X, Bottom - W, W, W]).filter(|B| B[1] < Glass[1]).collect();
	DockPicture { glass: Glass, items: Items, out_of_glass: OutOfGlass }

}

pub fn compact_picture(frame: &Frame, Slots: &[Slot], Margins: [f32; 4], Baseline: f32, Sq: &Squeeze) -> DockPicture {

	if Sq.is_full() {
		return plan::picture(frame, Slots, Margins, Baseline);
	}
	let Compact = Sq.compact_frame(frame, Slots);
	let mut Pic = plan::picture(&Compact, Slots, Margins, Baseline);
	let Bottom = Pic.glass[1] + Pic.glass[3];
	Pic.glass[1] = Bottom - Sq.glass_h;
	Pic.glass[3] = Sq.glass_h;
	let Foot = Bottom - Baseline;
	Pic.out_of_glass = Slots.iter().zip(&Pic.items).filter(|(S, _)| **S == Slot::Icon).map(|(_, &(X, W))| [X, Foot - W, W, W]).filter(|B| B[1] < Pic.glass[1]).collect();
	Pic

}

pub fn set_entry_width(Mon: MonId, WidthPx: Option<f32>, Cx: &mut App) {

	if !ENABLED.load(Ordering::Relaxed) {
		return;
	}
	let Some(Full) = host::visible_glass_rect_on(Mon, Kind::Middle, Cx) else { return };
	let Full = fw_win::dock::layout::edge_axes(Full, host::dock_edge(Cx));
	let Width = WidthPx.map_or(Full.width(), |Width| Width.round() as i32);
	if let Some(Zone) = me(Cx).and_then(|H| H.mon_mut(Mon)).and_then(|M| M.zone.as_mut()) {
		Zone.set_entry_width(Full, Width);
	}

}

pub fn fit_glass(GlassPx: &mut [f32; 4], BottomPx: f32, Sq: &Squeeze, Unit: f32, FullHPx: f32) {

	if Sq.is_full() {
		return;
	}
	let H = fw_win::dock::thin::glass_height_px(Sq, Unit, FullHPx);
	GlassPx[3] = H;
	GlassPx[1] = BottomPx - H;

}

pub fn start(Cx: &mut App) {

	if Cx.has_global::<ThinHost>() {
		return;
	}
	let (Tx, mut Rx) = unbounded::<()>();
	*KICK.lock().unwrap_or_else(|P| P.into_inner()) = Some(Tx);
	let Mons: Vec<MonThin> = host::dock_monitors(Cx).into_iter().map(|(Id, _)| MonThin::new(Id, false, false, false)).collect();
	log::info!("dock: the thin dock starts with docks {:?}", Mons.iter().map(|m| m.mon.0).collect::<Vec<_>>());
	Cx.set_global(ThinHost {
		mons: Mons,
		enabled: false,
		keep_thin_on_hover: false,
		thin_when_idle: false,
		watch_maximized: false,
		first_read_pending: false,
		one_bar: false,
		titles: false,
		t0: Instant::now().checked_sub(Duration::from_secs(5)).unwrap_or_else(Instant::now),
		watch: None,
		reading: false,
		read_again: false,
		poll_alive: false,
		poller: None,
	});
	Cx.spawn(async move |Cx| {
		while Rx.next().await.is_some() {
			Cx.update(read_maximized);
		}
	})
	.detach();
	layout_applied(Cx);
	on_settings(Cx);

}

pub fn shutdown(Cx: &mut App) {

	ENABLED.store(false, Ordering::Relaxed);
	*KICK.lock().unwrap_or_else(|P| P.into_inner()) = None;
	if Cx.has_global::<ThinHost>() {
		Cx.remove_global::<ThinHost>();
	}

}

pub fn docks_changed(Cx: &mut App) {

	if !Cx.has_global::<ThinHost>() {
		return;
	}
	let Ids: Vec<MonId> = host::dock_monitors(Cx).into_iter().map(|(Id, _)| Id).collect();
	let Some(H) = me(Cx) else { return };
	let Enabled = H.enabled;
	let KeepThinOnHover = H.keep_thin_on_hover;
	let ThinWhenIdle = H.thin_when_idle;
	let WatchMaximized = H.watch_maximized;
	H.mons.retain(|M| Ids.contains(&M.mon));
	let Have: Vec<MonId> = H.mons.iter().map(|M| M.mon).collect();
	for Id in fw_win::dock::monitors::new_ids(&Have, &Ids) {
		H.mons.push(MonThin::new(Id, Enabled, KeepThinOnHover, ThinWhenIdle));
	}
	log::info!("dock: the thin dock follows docks {:?}", H.mons.iter().map(|M| M.mon.0).collect::<Vec<_>>());
	layout_applied(Cx);
	if WatchMaximized {
		read_maximized(Cx);
	}

}

pub fn on_settings(Cx: &mut App) {

	let ThinWhenIdle = Cx.try_global::<Settings>().is_some_and(|S| S.dock_thin_when_maximized && S.dock_thin_when_idle);
	let (WantThin, KeepThinOnHover, WantBackdrop, OneBar) = Cx.try_global::<Settings>().map_or((false, false, false, false), |S| {
		(
			S.dock_thin_when_maximized || titles_wanted(S) || S.dock_middle_low,
			(S.dock_thin_when_maximized && S.dock_keep_thin_on_hover) || S.dock_middle_low,
			!S.dock_unified && S.dock_maximized_backdrop.needs_maximized_watch(S.dock_backdrop_always, S.dock_backdrop_hide_maximized),
			(!S.dock_unified && (S.dock_backdrop_always || S.dock_backdrop_hide_maximized) && S.dock_maximized_backdrop.is_on()) || S.dock_middle_low,
		)
	});
	let WantWatch = WantThin || WantBackdrop;
	let Titles = window_titles();
	let Some(H) = me(Cx) else { return };
	if H.enabled == WantThin
		&& H.keep_thin_on_hover == KeepThinOnHover
		&& H.watch_maximized == WantWatch
		&& H.one_bar == OneBar
		&& H.thin_when_idle == ThinWhenIdle
		&& H.titles == Titles
	{
		return;
	}
	H.one_bar = OneBar;
	H.thin_when_idle = ThinWhenIdle;
	H.titles = Titles;
	let WasThin = H.enabled;
	H.keep_thin_on_hover = KeepThinOnHover;
	let WasWatch = H.watch_maximized;
	H.enabled = WantThin;
	H.watch_maximized = WantWatch;
	for M in &mut H.mons {
		M.model.inputs.enabled = WantThin;
		M.model.inputs.keep_thin_on_hover = KeepThinOnHover;
		M.model.inputs.thin_when_idle = ThinWhenIdle;
		if !ThinWhenIdle {
			M.model.inputs.idle = false;
		}
		if KeepThinOnHover || Titles {
			M.model.inputs.near = false;
			M.model.inputs.open = false;
		}
	}
	ENABLED.store(WantWatch, Ordering::Relaxed);
	if WantWatch && !WasWatch {
		H.first_read_pending = true;
		H.watch = ZoomWatch::start(task_changed).map_err(|E| log::warn!("dock: cannot watch window placement: {E:#}")).ok();
	} else if !WantWatch && WasWatch {
		H.first_read_pending = false;
		H.watch = None;
		for M in &mut H.mons {
			M.model.inputs.maximized = false;
			M.on_band = false;
			M.model.inputs.idle = false;
			M.model.inputs.near = false;
		}
	}
	if WantThin {
		sync_poller(Cx);
		read_maximized(Cx);
		reevaluate_all(Cx);
		return;
	}
	if WasThin {
		H.poller = None;
		H.poll_alive = false;
		let (mut Home, mut Other) = (false, false);
		for M in &mut H.mons {
			let ThinBand = M.model.switch_off();
			Home |= ThinBand && M.mon.is_home();
			Other |= ThinBand && !M.mon.is_home();
		}
		reevaluate_all(Cx);
		if Home {
			host::apply_reserve(Cx);
		}
		if Other {
			host::apply_secondary_bands(Cx);
		}
	}
	if WantWatch {
		read_maximized(Cx);
	}

}

pub fn layout_applied(Cx: &mut App) {

	if !Cx.has_global::<ThinHost>() {
		return;
	}
	let Ids: Vec<MonId> = Cx.global::<ThinHost>().mons.iter().map(|M| M.mon).collect();
	for Id in Ids {
		let Zone = zone_now(Id, Cx);
		if let Some(H) = me(Cx)
			&& Zone.is_some()
			&& let Some(M) = H.mon_mut(Id)
		{
			M.zone = Zone;
		}
	}

}

fn zone_now(Mon: MonId, Cx: &App) -> Option<Zone> {

	let Full = host::visible_glass_rect_on(Mon, Kind::Middle, Cx)?;
	let Left = host::visible_glass_rect_on(Mon, Kind::Left, Cx).unwrap_or_default();
	let Right = host::visible_glass_rect_on(Mon, Kind::Right, Cx)?;
	let Unit = host::dock_unit_on(Mon, Cx)?;
	let Monitor = host::dock_monitors(Cx).into_iter().find(|(Id, _)| *Id == Mon)?.1.rect;
	let Edge = host::dock_edge(Cx);
	let Axes = |R| fw_win::dock::layout::edge_axes(R, Edge);
	Some(fw_win::dock::thin::zone(Axes(Full), Axes(Left), Axes(Right), Axes(Monitor), Unit))

}

pub fn pointer_on_island(Mon: MonId, Cx: &mut App) {

	if !ENABLED.load(Ordering::Relaxed) || window_titles() || host::is_fullscreen_on(Mon, Cx) {
		return;
	}
	let Some(H) = me(Cx) else { return };
	let Some(M) = H.mon_mut(Mon) else { return };
	if M.model.needs_polling() && !M.model.inputs.near {
		let _ = poll(Cx);
	}

}

fn what_to_ask(Cx: &mut App) -> Vec<(MonId, isize, Option<fw_win::dock::layout::Rect>, fw_win::dock::layout::DockEdge)> {
	host::dock_monitors(Cx).into_iter().map(|(Id, M)| (Id, M.handle, host::full_glass_span_on(Id, Cx), host::dock_edge(Cx))).collect()
}

fn read_maximized(Cx: &mut App) {

	let Some(H) = me(Cx) else { return };
	if !H.watch_maximized {
		return;
	}
	if H.reading {
		H.read_again = true;
		return;
	}
	H.reading = true;
	Cx.spawn(async move |Cx| {
		loop {
			let Asked = Cx.update(what_to_ask);
			let WantOpen = Cx.update(|Cx| Cx.try_global::<ThinHost>().is_some_and(|H| H.thin_when_idle));
			let Seen: Vec<(MonId, bool, bool, bool)> = Cx
				.background_executor()
				.spawn(async move {
					Asked
						.into_iter()
						.map(|(Id, Handle, Glass, Edge)| {
							let Handle = if Id.is_home() { fw_win::dock::primary_monitor().map_or(Handle, |P| P.handle) } else { Handle };
							let (OnBand, Zoomed, Open) = zoomwatch::band_on_edge_open(Handle, Glass, Edge, WantOpen);
							(Id, OnBand, Zoomed, WantOpen && !Open)
						})
						.collect()
				})
				.await;
			if !Cx.update(|Cx| apply_maximized(Seen, Cx)) {
				break;
			}
			Cx.background_executor().timer(Duration::from_millis(50u64)).await;
		}
	})
	.detach();

}

fn apply_maximized(Seen: Vec<(MonId, bool, bool, bool)>, Cx: &mut App) -> bool {

	let Some(H) = me(Cx) else { return false };
	let Again = std::mem::take(&mut H.read_again);
	if !Again || !H.watch_maximized {
		H.reading = false;
	}
	if !H.watch_maximized {
		return false;
	}
	let WasInitial = std::mem::replace(&mut H.first_read_pending, false);
	let ThinOn = H.enabled;
	let OneBar = H.one_bar;
	let mut Changed = Vec::new();
	let ThinWhenIdle = H.thin_when_idle;
	for (Id, OnBand, Zoomed, Idle) in Seen {
		let Some(M) = H.mon_mut(Id) else {
			log::warn!("dock: the walk asked about dock {} but the thin dock keeps no state for it", Id.0);
			continue;
		};
		let (Real, Thin) = M.saw(OnBand, OneBar);
		if Thin {
			log::info!("dock: a window on the band is {} on the monitor of dock {}", if M.model.inputs.maximized { "there" } else { "gone" }, Id.0);
		}
		if Real || Thin {
			Changed.push(Id);
		}
		let Idle = Idle && ThinWhenIdle;
		if M.model.inputs.idle != Idle {
			M.model.inputs.idle = Idle;
			if !M.model.inputs.stands() {
				M.model.inputs.near = false;
			}
			log::info!("dock: the desktop is {} on the monitor of dock {}", if Idle { "empty" } else { "no longer empty" }, Id.0);
			if !Changed.contains(&Id) {
				Changed.push(Id);
			}
		}
		if M.model.inputs.zoomed != Zoomed {
			M.model.inputs.zoomed = Zoomed;
			log::info!("dock: a maximised window is {} on the monitor of dock {}", if Zoomed { "there" } else { "gone" }, Id.0);
			if !Changed.contains(&Id) {
				Changed.push(Id);
			}
		}
	}
	if !Changed.is_empty() || WasInitial {
		if !Changed.is_empty() && ThinOn {
			sync_poller(Cx);
			for Id in Changed {
				reevaluate(Id, Cx);
			}
		}
		super::band_backdrop::refresh(Cx);
	}
	Again

}

fn should_poll(model: &Model, Titles: bool, Fullscreen: bool) -> bool {
	model.needs_polling() && !Titles && !Fullscreen
}

pub(super) fn sync_poller(Cx: &mut App) {

	let Titles = window_titles();
	let Wanted = Cx
		.try_global::<ThinHost>()
		.is_some_and(|H| H.mons.iter().any(|M| should_poll(&M.model, Titles, host::is_fullscreen_on(M.mon, Cx))));
	let Some(H) = me(Cx) else { return };
	if !Wanted {
		H.poller = None;
		H.poll_alive = false;
		return;
	}
	if H.poll_alive {
		return;
	}
	H.poll_alive = true;
	let Task = Cx.spawn(async move |Cx| {
		let mut Wait = 60u64;
		loop {
			Cx.background_executor().timer(Duration::from_millis(Wait)).await;
			match Cx.update(poll) {
				Some(Next) => Wait = Next,
				None => break,
			}
		}
	});
	if let Some(H) = me(Cx) {
		H.poller = Some(Task);
	}

}

fn poll(Cx: &mut App) -> Option<u64> {

	let Pointer = zoomwatch::pointer().map(|(X,Y,Down)| if host::vertical(Cx) { (Y,X,Down) } else { (X,Y,Down) });
	let Open = open_anything(Cx);
	let Active = host::active(Cx);
	let H = me(Cx)?;
	if !H.mons.iter().any(|M| M.model.needs_polling()) {
		H.poll_alive = false;
		return None;
	}
	let Button = Pointer.is_some_and(|(_, _, Down)| Down);
	let Now = H.now_ms();
	let mut Waiting = false;
	let mut Changed = Vec::new();
	for M in &mut H.mons {
		if !M.model.needs_polling() {
			continue;
		}
		let Near = M.model.inputs.near;
		let Titles = window_titles();
		let Inside = if Titles { Some(false) } else { M.zone.map(|Z| Pointer.is_some_and(|(X, Y, _)| Z.holds(X, Y, Near))) };
		let At = Pointer.map(|(X, Y, _)| (X, Y));
		let (Moved, Waits) = M.model.observe_pointer(Now, At, Inside, Button, !Titles && Open && Active == M.mon, M.zone.map_or(0, |Z| Z.slack));
		Waiting |= Waits;
		if Moved {
			Changed.push(M.mon);
		}
	}
	for Id in Changed {
		reevaluate(Id, Cx);
	}
	Some(next_poll(Waiting || Cx.try_global::<ThinHost>().is_some_and(|H| H.mons.iter().any(|M| M.model.inputs.near))))

}

fn next_poll(Near: bool) -> u64 {
	if Near { 16u64 } else { 60u64 }
}

fn popup_grows_thin(KeepThin: bool, AppMenuOpen: bool, IslandMenuOpen: bool, HoverPreviewShown: bool) -> bool {
	!KeepThin && (AppMenuOpen || IslandMenuOpen || HoverPreviewShown)
}

fn open_anything(Cx: &App) -> bool {

	let KeepThin = window_titles() || Cx.try_global::<Settings>().is_some_and(|S| (S.dock_thin_when_maximized && S.dock_keep_thin_on_hover) || S.dock_middle_low);
	popup_grows_thin(
		KeepThin,
		super::app_menu::is_open(Cx),
		super::island_menu::is_open_on(host::Kind::Middle, Cx),
		super::hover_preview::is_shown(Cx),
	) || super::panel::shared_start_open(Cx)

}

fn reevaluate_all(Cx: &mut App) {

	let Ids: Vec<MonId> = Cx.try_global::<ThinHost>().map(|H| H.mons.iter().map(|M| M.mon).collect()).unwrap_or_default();
	for Id in Ids {
		reevaluate(Id, Cx);
	}

}

fn reevaluate(Mon: MonId, Cx: &mut App) {

	let Open = open_anything(Cx) && host::active(Cx) == Mon;
	let Speed = plan::animation_speed(Cx.try_global::<crate::settings::Settings>());
	let Some(H) = me(Cx) else { return };
	let Now = H.now_ms();
	let Some(M) = H.mon_mut(Mon) else { return };
	M.model.inputs.open = Open;
	let Look = M.model.look(Now);
	log::debug!("dock: thin look of dock {}: {:?} -> thin {} (wake {:?})", Mon.0, M.model.inputs, Look.thin, Look.wake_at);
	let MaximizedTransition = M.last_maximized != M.model.inputs.stands();
	M.last_maximized = M.model.inputs.stands();
	let mut Motion = false;
	if Look.thin == M.grow.is_in() {
		M.grow.set_duration(transition_duration(crate::settings::animations(), MaximizedTransition, Speed));
		if Look.thin {
			M.grow.leave(Now);
		} else {
			M.grow.enter(Now);
		}
		Motion = true;
	}
	let (Band, Wake) = (Look.band, Look.wake_at);
	M.wake_gen += 1;
	let GenNow = M.wake_gen;
	let Waker = Wake.map(|At| {
		let Wait = Duration::from_millis(At.saturating_sub(Now));
		Cx.spawn(async move |Cx| {
			Cx.background_executor().timer(Wait).await;
			Cx.update(|Cx| {
				if Cx.try_global::<ThinHost>().and_then(|H| H.mon(Mon)).is_some_and(|M| M.wake_gen == GenNow) {
					reevaluate(Mon, Cx);
				}
			});
		})
	});
	if let Some(M) = me(Cx).and_then(|H| H.mon_mut(Mon)) {
		M.waker = Waker;
	}
	if Motion {
		Cx.defer(move |Cx| {
			if let Some(M) = host::middle_island_on(Mon, Cx) {
				M.update(Cx, |_, Cx| Cx.notify());
			}
		});
	}
	if Band.changed {
		log::info!("dock: the reserved band{} is now the {} one", if Mon.is_home() { "" } else { " of a second monitor" }, if Band.thin { "thin" } else { "full" });
		if Mon.is_home() {
			host::apply_reserve(Cx);
		} else {
			host::apply_secondary_bands(Cx);
		}
	}

}

#[cfg(test)]
mod tests {
	use super::{ENABLED, MAXIMIZED_TRANSITION_MS, MonId, MonThin, Model, Ordering, Slot, Squeeze, compact_picture, fit_glass, picture, plan, popup_grows_thin, should_poll, task_changed, titles_wanted, transition_duration};

	#[test]
	fn a_dock_kept_thin_without_a_window_does_not_show_the_bar_one() {

		let mut M = MonThin::new(MonId::HOME, true, false, false);
		assert_eq!(M.saw(false, true), (false, true));
		assert!(M.model.inputs.maximized && !M.on_band);
		assert_eq!(M.saw(true, true), (true, false));
		assert!(M.on_band);
		assert_eq!(M.saw(false, true), (true, false));
		assert!(M.model.inputs.maximized && !M.on_band);

	}

	#[test]
	fn maximized_transition_uses_200ms_and_hover_keeps_160ms() {

		assert_eq!(transition_duration(true, true, 100), MAXIMIZED_TRANSITION_MS);
		assert_eq!(transition_duration(true, false, 100), plan::hover_duration(true, 100));
		assert_eq!(transition_duration(true, true, 50), 2 * MAXIMIZED_TRANSITION_MS);
		assert_eq!(transition_duration(false, true, 100), 0);
		assert_eq!(transition_duration(false, false, 100), 0);

	}
	use fw_win::dock::layout::{self, ICON_REST};
	use fw_win::dock::magnify::{self, Frame};

	#[test]
	fn window_titles_count_only_in_the_one_bar_at_the_bottom() {

		use crate::settings::{DockPosition, Settings};
		let mut OneBar = Settings { dock_window_titles: true, ..Default::default() };
		assert!(!titles_wanted(&OneBar), "separate islands: the icons as always");
		OneBar.set_dock_backdrop_always(true);
		assert!(titles_wanted(&OneBar));
		assert!(!titles_wanted(&Settings { dock_position: DockPosition::Right, ..OneBar.clone() }), "a dock on the right has no room for titles");
		assert!(!titles_wanted(&Settings { dock_window_titles: false, ..OneBar }));

	}

	fn row() -> (Vec<Slot>, Vec<(f32, f32)>, f32) {

		let Slots = vec![Slot::Icon, Slot::Icon, Slot::Separator, Slot::Icon, Slot::Icon];
		let Width = plan::middle_width_at_rest(4, 1);
		(Slots.clone(), plan::rest_layout(&Slots, Width), Width)

	}

	#[test]
	fn at_the_full_squeeze_the_picture_is_the_one_of_today() {

		let (Slots, Rest, Width) = row();
		let Margins = [44.0, 12.0, 44.0, 4.0];
		for frame in [Frame::at_rest(&Rest, Width), magnify::frame(&Slots, &Rest, Width, 60.0, 1.0, magnify::Strength::Full, Width + 80.0)] {
			assert_eq!(picture(&frame, &Slots, Margins, 12.0f32, &Squeeze::FULL), plan::picture(&frame, &Slots, Margins, 12.0f32));
		}

	}

	#[test]
	fn the_thin_picture_keeps_the_bottom_edge_and_centre_and_closes_the_gaps() {

		let (Slots, Rest, Width) = row();
		let Margins = [44.0, 12.0, 44.0, 4.0];
		let frame = Frame::at_rest(&Rest, Width);
		let Full = compact_picture(&frame, &Slots, Margins, 12.0f32, &Squeeze::FULL);
		let Thin = compact_picture(&frame, &Slots, Margins, 12.0f32, &Squeeze::at(0.0));
		let Removed = 4.0 * (ICON_REST - fw_win::dock::thin::THIN_ICON);
		assert!((Thin.glass[0] - Full.glass[0] - Removed / 2.0).abs() < 1e-4);
		assert!((Thin.glass[2] - (Full.glass[2] - Removed)).abs() < 1e-4);
		assert_eq!(Thin.glass[1] + Thin.glass[3], Full.glass[1] + Full.glass[3]);
		assert_eq!(Thin.glass[3], 48.0);
		for (slot, &(_, W)) in Slots.iter().zip(&Thin.items) {
			let Expected = if *slot == Slot::Icon { fw_win::dock::thin::THIN_ICON } else { layout::SEPARATOR_WIDTH };
			assert!((W - Expected).abs() < 1e-4);
		}
		for Pair in Thin.items.windows(2) {
			assert!((Pair[1].0 - (Pair[0].0 + Pair[0].1) - layout::ICON_GAP).abs() < 1e-4);
		}
		assert!((Thin.items[0].0 - Thin.glass[0] - layout::DOCK_PADDING).abs() < 1e-4);
		let (LastX, LastW) = *Thin.items.last().unwrap();
		assert!((Thin.glass[0] + Thin.glass[2] - LastX - LastW - layout::DOCK_PADDING).abs() < 1e-4);
		assert!(Thin.out_of_glass.is_empty());

	}

	#[test]
	fn the_compact_row_expands_smoothly_with_the_height_at_every_step() {

		let (Slots, Rest, Width) = row();
		let Margins = [44.0, 12.0, 44.0, 4.0];
		let frame = Frame::at_rest(&Rest, Width);
		let mut LastWidth = 0.0;
		for Step in 0..=100 {
			let Sq = Squeeze::at(Step as f32 / 100.0);
			let P = compact_picture(&frame, &Slots, Margins, 12.0f32, &Sq);
			assert!(P.glass[2] >= LastWidth - 1e-4);
			assert!((P.glass[0] + P.glass[2] / 2.0 - (Margins[0] + Width / 2.0)).abs() < 1e-4);
			assert!((P.glass[1] + P.glass[3] - (Margins[1] + layout::MIDDLE_HEIGHT)).abs() < 1e-4);
			for Pair in P.items.windows(2) {
				assert!((Pair[1].0 - Pair[0].0 - Pair[0].1 - layout::ICON_GAP).abs() < 1e-3);
			}
			LastWidth = P.glass[2];
		}
		assert_eq!(LastWidth, Width);

	}

	#[test]
	fn compaction_preserves_fitted_gaps_and_padding_with_magnification() {

		let (Slots, _, NaturalWidth) = row();
		let Margins = [44.0, 12.0, 44.0, 4.0];
		for Width in [NaturalWidth, 160.0, 110.0] {
			let Rest = plan::rest_layout(&Slots, Width);
			for Step in 0..=20 {
				let Sq = Squeeze::at(Step as f32 / 20.0);
				let X = Sq.rest_pointer_x(Width * 0.7, Width, &Slots, &Rest);
				let frame = magnify::frame(&Slots, &Rest, Width, X, Sq.bell(1.0), magnify::Strength::Full, Width + 40.0);
				let Full = plan::picture(&frame, &Slots, Margins, 12.0f32);
				let Actual = compact_picture(&frame, &Slots, Margins, 12.0f32, &Sq);
				assert!((Actual.glass[0] + Actual.glass[2] / 2.0 - Full.glass[0] - Full.glass[2] / 2.0).abs() < 1e-3);
				for (Before, After) in Full.items.windows(2).zip(Actual.items.windows(2)) {
					let OldGap = Before[1].0 - Before[0].0 - Before[0].1;
					let NewGap = After[1].0 - After[0].0 - After[0].1;
					assert!((OldGap - NewGap).abs() < 1e-3);
				}
				assert!(Actual.glass[2] <= Full.glass[2] + 1e-3);
			}
		}

	}

	#[test]
	fn compact_zone_enters_only_under_the_visible_row_and_holds_the_full_row() {

		let Full = layout::Rect::new(100, 200, 600, 272);
		let Monitor = layout::Rect::new(0, 0, 800, 276);
		let mut Zone = fw_win::dock::thin::zone(Full, layout::Rect::default(), layout::Rect::default(), Monitor, 1.0);
		Zone.set_entry_width(Full, 338);
		assert_eq!((Zone.enter.left, Zone.enter.right), (181, 519));
		assert!(Zone.enters(350, 270));
		assert!(!Zone.enters(110, 270));
		assert!(Zone.contains(110, 270));

	}

	#[test]
	fn the_thin_picture_keeps_the_bottom_edge_the_width_and_every_icons_centre() {

		let (Slots, Rest, Width) = row();
		let Margins = [44.0, 12.0, 44.0, 4.0];
		let frame = Frame::at_rest(&Rest, Width);
		let Full = plan::picture(&frame, &Slots, Margins, 12.0f32);
		let Thin = picture(&frame, &Slots, Margins, 12.0f32, &Squeeze::at(0.0));
		assert_eq!(Thin.glass[0], Full.glass[0]);
		assert_eq!(Thin.glass[2], Full.glass[2]);
		assert_eq!(Thin.glass[1] + Thin.glass[3], Full.glass[1] + Full.glass[3]);
		assert_eq!(Thin.glass[3], 48.0);
		for ((S, A), B) in Slots.iter().zip(&Full.items).zip(&Thin.items) {
			match S {
				Slot::Icon => {
					assert!((A.0 + A.1 / 2.0 - (B.0 + B.1 / 2.0)).abs() < 1e-4, "the centre moved: {A:?} {B:?}");
					assert!((B.1 - fw_win::dock::thin::THIN_ICON).abs() < 1e-4, "an icon is THIN_ICON units thin");
				}
				Slot::Separator => assert_eq!(A, B),
			}
		}
		assert!(Thin.out_of_glass.is_empty());
		let Foot = Thin.glass[1] + Thin.glass[3] - 12.0f32;
		for (S, &(_, W)) in Slots.iter().zip(&Thin.items) {
			if *S == Slot::Icon {
				assert!(Foot - W >= Thin.glass[1], "the icon's top is inside the glass");
			}
		}

	}

	#[test]
	fn a_point_on_a_thin_icon_stays_on_that_icon_all_through_the_growth() {

		let (Slots, Rest, Width) = row();
		let Margins = [44.0, 12.0, 44.0, 4.0];
		let frame = Frame::at_rest(&Rest, Width);
		let Rect = |Sq: &Squeeze, Ix: usize| {
			let P = picture(&frame, &Slots, Margins, 12.0f32, Sq);
			let (X, W) = P.items[Ix];
			let Foot = Margins[1] + layout::MIDDLE_HEIGHT - 12.0f32;
			(X, Foot - W, X + W, Foot)
		};
		for Ix in [0usize, 1, 3, 4] {
			let (L0, T0, R0, B0) = Rect(&Squeeze::at(0.0), Ix);
			for K in 1..=20 {
				let (L, T, R, B) = Rect(&Squeeze::at(K as f32 / 20.0), Ix);
				assert!(L <= L0 + 1e-3 && T <= T0 + 1e-3 && R >= R0 - 1e-3 && (B - B0).abs() < 1e-3, "icon {Ix} at step {K}: ({L},{T},{R},{B}) does not cover ({L0},{T0},{R0},{B0})");
			}
		}

	}

	#[test]
	fn the_icon_under_the_pointer_does_not_move_sideways_while_the_dock_grows() {

		let (Slots, Rest, Width) = row();
		let Margins = [44.0, 12.0, 44.0, 4.0];
		let frame = Frame::at_rest(&Rest, Width);
		let Centre = |Sq: &Squeeze| {
			let P = picture(&frame, &Slots, Margins, 12.0f32, Sq);
			P.items[3].0 + P.items[3].1 / 2.0
		};
		let AtThin = Centre(&Squeeze::at(0.0));
		for K in 0..=20 {
			assert!((Centre(&Squeeze::at(K as f32 / 20.0)) - AtThin).abs() < 1e-3, "step {K}");
		}

	}

	#[test]
	fn the_icon_the_pointer_aims_at_is_still_under_it_at_every_step_with_the_bell_coming_in() {

		let (Slots, Rest, Width) = row();
		let Margins = [44.0, 12.0, 44.0, 4.0];
		for Ix in [0usize, 1, 3, 4] {
			let (Rx, Rw) = Rest[Ix];
			for Frac in [0.1f32, 0.3, 0.5, 0.7, 0.9] {
				let Pointer = Rx + Rw * Frac;
				let ThinW = Rw * Squeeze::at(0.0).icon;
				let ThinL = Rx + (Rw - ThinW) / 2.0;
				if Pointer < ThinL || Pointer > ThinL + ThinW {
					continue;
				}
				for K in 0..=20 {
					let Sq = Squeeze::at(K as f32 / 20.0);
					let frame = magnify::frame(&Slots, &Rest, Width, Pointer, Sq.bell(1.0), magnify::Strength::Full, Width + 80.0);
					let P = picture(&frame, &Slots, Margins, 12.0f32, &Sq);
					let (L, W) = (P.items[Ix].0 - Margins[0], P.items[Ix].1);
					assert!(Pointer >= L - 1e-3 && Pointer <= L + W + 1e-3, "icon {Ix}, pointer at {Frac} of it, step {K}: the icon spans {L}..{} and the pointer is at {Pointer}", L + W);
				}
			}
		}

	}

	#[test]
	fn the_glass_in_device_px_is_exactly_the_side_islands_when_thin_and_the_layouts_when_full() {
		for (Unit, FullPx) in [(1.0, 72.0), (1.25, 90.0), (1.5, 108.0), (0.85, 61.0), (1.4 * 1.1, 111.0)] {
			let Bottom = 1000.0;
			let Thin = Squeeze::at(0.0);
			let mut G = [10.0, Bottom - FullPx, 400.0, FullPx];
			fit_glass(&mut G, Bottom, &Thin, Unit, FullPx);
			assert_eq!(G[3], layout::px(layout::SIDE_HEIGHT, Unit) as f32, "unit {Unit}");
			assert_eq!(G[1] + G[3], Bottom);
			let mut F = [10.0, Bottom - FullPx, 400.0, FullPx];
			fit_glass(&mut F, Bottom, &Squeeze::FULL, Unit, FullPx);
			assert_eq!(F, [10.0, Bottom - FullPx, 400.0, FullPx]);
			let mut Last = G[3];
			for K in 1..10 {
				let mut M = [10.0, 0.0, 400.0, 0.0];
				fit_glass(&mut M, Bottom, &Squeeze::at(K as f32 / 10.0), Unit, FullPx);
				assert!(M[3] >= Last - 1e-3 && M[3] <= FullPx + 1e-3);
				assert!((M[1] + M[3] - Bottom).abs() < 1e-3);
				Last = M[3];
			}
		}
	}

	#[test]
	fn the_thin_icons_are_a_part_of_the_rest_size() {
		assert!((Squeeze::at(0.0).icon * ICON_REST - fw_win::dock::thin::THIN_ICON).abs() < 1e-4);
	}

	#[test]
	fn the_setting_is_on_by_default_and_a_file_from_before_it_reads_as_on_and_off_is_kept() {

		use crate::settings::Settings;
		assert!(Settings::default().dock_thin_when_maximized);
		assert!(Settings::parse_lenient_pub("theme = \"dark\"
").unwrap().dock_thin_when_maximized);
		let Off = Settings { dock_thin_when_maximized: false, ..Default::default() };
		let Back = Settings::parse_lenient_pub(&toml::to_string_pretty(&Off).unwrap()).unwrap();
		assert!(!Back.dock_thin_when_maximized);
		assert!(Settings::parse_lenient_pub("dock_thin_when_maximized = 3
").unwrap().dock_thin_when_maximized, "a wrong value falls back to the default");

	}

	#[test]
	fn compact_layout_is_off_by_default_and_round_trips() {

		use crate::settings::Settings;
		assert!(!Settings::default().dock_compact_when_thin);
		assert!(!Settings::parse_lenient_pub("dock_thin_when_maximized = true").unwrap().dock_compact_when_thin);
		let On = Settings { dock_compact_when_thin: true, ..Default::default() };
		let Back = Settings::parse_lenient_pub(&toml::to_string_pretty(&On).unwrap()).unwrap();
		assert!(Back.dock_compact_when_thin);
		assert!(super::compact_wanted(&Settings { dock_middle_low: true, ..Default::default() }));
		assert!(super::compact_wanted(&On));
		assert!(!super::compact_wanted(&Settings::default()));

	}

	#[test]
	fn a_dock_with_the_setting_off_has_no_news_to_tell() {

		ENABLED.store(false, Ordering::Relaxed);
		task_changed();

	}

	#[test]
	fn right_click_menus_do_not_grow_the_dock_when_keep_thin_on_hover_is_on() {

		assert!(!popup_grows_thin(false, false, false, false));
		assert!(popup_grows_thin(false, true, false, false));
		assert!(popup_grows_thin(false, false, true, false));
		assert!(popup_grows_thin(false, false, false, true));
		assert!(!popup_grows_thin(true, true, false, false));
		assert!(!popup_grows_thin(true, false, true, false));
		assert!(!popup_grows_thin(true, false, false, true));
		assert!(!popup_grows_thin(true, true, true, true));

	}

	#[test]
	fn poller_stops_for_keep_thin_titles_and_fullscreen_per_monitor() {

		let mut M = Model::new();
		M.inputs.enabled = true;
		M.inputs.maximized = true;
		assert!(should_poll(&M, false, false));
		assert!(!should_poll(&M, true, false), "window titles mode never expands on hover");
		assert!(!should_poll(&M, false, true), "a full-screen window covers this monitor");
		assert!([true, false].into_iter().any(|fs| should_poll(&M, false, fs)));
		M.inputs.keep_thin_on_hover = true;
		assert!(!should_poll(&M, false, false), "keep_thin_on_hover / middle_low never expands");

	}
}

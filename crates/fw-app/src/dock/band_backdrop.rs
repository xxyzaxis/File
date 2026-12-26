use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt;
use gpui::*;
use fw_win::dock::band_backdrop::{
	self, Spec, Style, blur_under_weights, merge_bar_frame, morph_rect, pill_wipe_effects, to_local_shape, unified_frame,
};
use fw_win::dock::layout::{DockEdge, Rect};
use fw_win::glass::GlassEffects;

use super::host::{self, MonId};

const WATCH_EVERY: Duration = Duration::from_secs(2);

static ON: AtomicBool = AtomicBool::new(false);
static VSYNC_ON: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug)]
pub(super) struct MonInput {
	pub mon: MonId,
	pub wanted: bool,
	pub fullscreen: bool,
	pub tucked: bool,
	pub monitor_rect: Rect,
	pub read_pending: bool,
	pub style: Style,
	pub dark: bool,
	pub use_glass: bool,
	pub edge: DockEdge,
	pub band: Rect,
	pub left_glass: Option<Rect>,
	pub middle_glass: Option<Rect>,
	pub right_glass: Option<Rect>,
	pub left_win: Option<Rect>,
	pub middle_win: Option<Rect>,
	pub right_win: Option<Rect>,
	pub radius_px: f32,
	pub solid_theme: Option<(u32, u32)>,
	pub behind_hwnd: isize,
	pub middle_hwnd: isize,
	pub unified: bool,
	pub pill: Option<Rect>,
}

#[derive(Clone, Copy, Debug)]
struct DisarmState {
	since: Instant,
	mid_seq: u64,
	post_ticks: u8,
	use_glass: bool,
}

struct MonAnim {
	mon: MonId,
	style: Style,
	pending_style: Option<Style>,
	progress: f32,
	from: f32,
	target: f32,
	started: Instant,
	dur_ms: u64,
	arming_since: Option<Instant>,
	disarming: Option<DisarmState>,
	fullscreen_hidden: bool,
	last: MonInput,
}

impl MonAnim {
	fn new(Input: MonInput, Now: Instant) -> Self {
		Self {
			mon: Input.mon,
			style: Input.style,
			pending_style: None,
			progress: 0.0,
			from: 0.0,
			target: 0.0,
			started: Now,
			dur_ms: 0,
			arming_since: None,
			disarming: None,
			fullscreen_hidden: false,
			last: Input,
		}
	}

	fn is_active(&self) -> bool {
		self.arming_since.is_some() || self.disarming.is_some() || self.progress > 0.001
	}

	fn is_animating(&self) -> bool {
		self.arming_since.is_some() || self.disarming.is_some() || self.pending_style.is_some() || (self.progress - self.target).abs() > 0.001
	}

	fn uses_glass_surface(&self) -> bool {
		matches!(self.style, Style::MergeBar | Style::Blur) && self.last.use_glass
	}
}

struct BackdropHost {
	mons: Vec<MonAnim>,
	stopping: bool,
	anim_alive: bool,
	anim_task: Option<Task<()>>,
	_right_clicks: Task<()>,
	_slow: Task<()>,
}

impl Global for BackdropHost {}

fn me(Cx: &mut App) -> Option<&mut BackdropHost> {
	if Cx.has_global::<BackdropHost>() { Some(Cx.global_mut::<BackdropHost>()) } else { None }
}

fn backdrop_duration(_style: Style, AnimationsOn: bool) -> u64 {
	if AnimationsOn { 520u64 } else { 0 }
}

fn smooth_alpha(Progress: f32, FadeEnd: f32) -> f32 {

	let T = (Progress / FadeEnd.max(0.001)).clamp(0.0, 1.0);
	T * T * (3.0 - 2.0 * T)

}

fn blur_island_tone_lock(UseGlass: bool, Weight: f32, Dark: bool) -> Option<bool> {
	(UseGlass && Weight > 0.15).then_some(Dark)
}

fn resolve_style_change(Current: Style, Incoming: Style, Active: bool, AnimationsOn: bool) -> (Style, Option<Style>) {
	if Incoming == Current {
		(Current, None)
	} else if Active && AnimationsOn {
		(Current, Some(Incoming))
	} else {
		(Incoming, None)
	}
}

fn inset_start_rect(StartRaw: Rect, WinRect: Rect, RadiusPx: f32, Edge: DockEdge) -> Rect {

	let Inset = (RadiusPx * 0.5).round() as i32;
	match Edge {
		DockEdge::Bottom => {
			let L = (StartRaw.left + Inset).min((StartRaw.left + StartRaw.right) / 2);
			let R = (StartRaw.right - Inset).max(L + 1);
			Rect::new(
				L.clamp(WinRect.left, WinRect.right),
				StartRaw.top.clamp(WinRect.top, WinRect.bottom),
				R.clamp(WinRect.left, WinRect.right),
				StartRaw.bottom.clamp(WinRect.top, WinRect.bottom),
			)
		}
		DockEdge::Right => {
			let T = (StartRaw.top + Inset).min((StartRaw.top + StartRaw.bottom) / 2);
			let B = (StartRaw.bottom - Inset).max(T + 1);
			Rect::new(
				StartRaw.left.clamp(WinRect.left, WinRect.right),
				T.clamp(WinRect.top, WinRect.bottom),
				StartRaw.right.clamp(WinRect.left, WinRect.right),
				B.clamp(WinRect.top, WinRect.bottom),
			)
		}
	}

}

fn should_hide_immediately(
	Fullscreen: bool,
	Want: f32,
	Active: bool,
	Target: f32,
	Arming: bool,
	ProbeFullscreen: impl FnOnce() -> bool,
) -> bool {

	if Fullscreen {
		return true;
	}
	Want <= 0.5 && Active && (Target > 0.5 || Arming) && ProbeFullscreen()

}

fn hide_immediately(Entry: &mut MonAnim, Inp: MonInput) {

	let NextStyle = Entry.pending_style.take().unwrap_or(Inp.style);
	Entry.style = NextStyle;
	Entry.progress = 0.0;
	Entry.from = 0.0;
	Entry.target = 0.0;
	Entry.dur_ms = 0;
	Entry.arming_since = None;
	Entry.disarming = None;
	Entry.fullscreen_hidden = Inp.fullscreen;
	Entry.last = MonInput { style: NextStyle, ..Inp };

}

fn stand_whole_after_fullscreen(Entry: &mut MonAnim, Want: f32, ReadPending: bool) {

	if !Entry.fullscreen_hidden {
		return;
	}
	if Want > 0.5 {
		Entry.fullscreen_hidden = false;
		Entry.progress = 1.0;
		Entry.from = 1.0;
		Entry.target = 1.0;
		Entry.dur_ms = 0;
		Entry.arming_since = None;
		Entry.disarming = None;
	} else if !ReadPending {
		Entry.fullscreen_hidden = false;
	}

}

fn step_linear(Progress: &mut f32, From: f32, Target: f32, Started: Instant, DurMs: u64, Now: Instant) {

	if (*Progress - Target).abs() <= 0.001 {
		return;
	}
	if DurMs == 0 {
		*Progress = Target;
		return;
	}
	let Frac = (Now.saturating_duration_since(Started).as_secs_f32() * 1000.0 / DurMs as f32).clamp(0.0, 1.0);
	*Progress = From + (Target - From) * Frac;
	if Frac >= 1.0 {
		*Progress = Target;
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LifecycleAction {
	Start,
	Refresh,
	Stop,
	Nothing,
}

fn lifecycle_action(WantOn: bool, Running: bool) -> LifecycleAction {
	match (WantOn, Running) {
		(true, false) => LifecycleAction::Start,
		(true, true) => LifecycleAction::Refresh,
		(false, true) => LifecycleAction::Stop,
		(false, false) => LifecycleAction::Nothing,
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopAction {
	RunActive,
	AnimateOut,
	StopNow,
}

fn reconcile_stop_state(HasInputs: bool, Stopping: bool, AnyActive: bool, AnimationsOn: bool) -> StopAction {
	if HasInputs {
		StopAction::RunActive
	} else if Stopping || (AnyActive && AnimationsOn) {
		StopAction::AnimateOut
	} else {
		StopAction::StopNow
	}
}

pub(super) fn start(Cx: &mut App) {
	on_settings(Cx);
}

pub(super) fn on_settings(Cx: &mut App) {

	let WantOn = Cx
		.try_global::<crate::settings::Settings>()
		.is_some_and(|S| {
			(!S.dock_unified && S.dock_maximized_backdrop.is_on())
				|| (S.dock_unified && !S.dock_opaque && !S.dock_performance && crate::settings::glass_available())
		});
	match lifecycle_action(WantOn, Cx.has_global::<BackdropHost>()) {
		LifecycleAction::Start => start_running(Cx),
		LifecycleAction::Refresh => {
			if let Some(H) = me(Cx) {
				H.stopping = false;
			}
			refresh(Cx);
		}
		LifecycleAction::Stop => {
			let AnimateOut = crate::settings::animations()
				&& Cx.try_global::<BackdropHost>().is_some_and(|H| H.mons.iter().any(|M| M.is_active() && !M.last.unified));
			if AnimateOut {
				if let Some(H) = me(Cx) {
					H.stopping = true;
				}
				refresh(Cx);
			} else {
				stop_live(Cx);
			}
		}
		LifecycleAction::Nothing => {}
	}

}

fn start_running(Cx: &mut App) {

	let (RcTx, mut RcRx) = futures::channel::mpsc::unbounded::<(u32, i32, i32)>();
	band_backdrop::on_right_click(move |Mon, X, Y| {
		let _ = RcTx.unbounded_send((Mon, X, Y));
	});
	let RightClicks = Cx.spawn(async move |Cx| {
		while let Some((Mon, X, Y)) = RcRx.next().await {
			Cx.update(|Cx| host::open_backdrop_menu(MonId(Mon), X, Y, Cx));
		}
	});
	let Slow = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(WATCH_EVERY).await;
			Cx.update(refresh);
		}
	});
	ON.store(true, Ordering::Relaxed);
	Cx.set_global(BackdropHost {
		mons: Vec::new(),
		stopping: false,
		anim_alive: false,
		anim_task: None,
		_right_clicks: RightClicks,
		_slow: Slow,
	});
	refresh(Cx);

}

fn stop_live(Cx: &mut App) {

	ON.store(false, Ordering::Relaxed);
	VSYNC_ON.store(false, Ordering::Release);
	band_backdrop::clear_right_click();
	host::sync_island_effects(&[], Cx);
	host::sync_merged_islands(&[], Cx);
	if Cx.has_global::<BackdropHost>() {
		drop(Cx.remove_global::<BackdropHost>());
	}
	super::snow_strip::stop(Cx);
	host::on_message_loop(Cx, || {
		if !ON.load(Ordering::Relaxed) {
			band_backdrop::clear();
		}
	});

}

pub(super) fn refresh(Cx: &mut App) {

	if !Cx.has_global::<BackdropHost>() {
		return;
	}
	super::host::sync_plain(Cx);
	let Inputs = host::backdrop_inputs(Cx);
	let AnimationsOn = crate::settings::animations();
	let Now = Instant::now();

	let Step = 'step: {
		let Some(H) = me(Cx) else { return };
		let mut ToneRefresh = false;
		let Action = reconcile_stop_state(Inputs.is_some(), H.stopping, H.mons.iter().any(MonAnim::is_active), AnimationsOn);

		match Action {
			StopAction::StopNow => break 'step None,
			StopAction::AnimateOut => {
				H.stopping = true;
				for Entry in &mut H.mons {
					Entry.pending_style = None;
					advance_mon(Entry, None, 0.0, AnimationsOn, Now, &mut ToneRefresh);
				}
			}
			StopAction::RunActive => {
				H.stopping = false;
				let Inputs = Inputs.unwrap();
				let ActiveIds: Vec<MonId> = Inputs.iter().map(|I| I.mon).collect();
				H.mons.retain(|M| ActiveIds.contains(&M.mon));

				for &Inp in &Inputs {
					let Entry = match H.mons.iter_mut().find(|M| M.mon == Inp.mon) {
						Some(E) => E,
						None => {
							H.mons.push(MonAnim::new(Inp, Now));
							H.mons.last_mut().unwrap()
						}
					};

					if Inp.unified {
						if Inp.fullscreen || !Inp.wanted {
							hide_immediately(Entry, Inp);
							continue;
						}
						Entry.style = Inp.style;
						Entry.pending_style = None;
						Entry.progress = 1.0;
						Entry.from = 1.0;
						Entry.target = 1.0;
						Entry.dur_ms = 0;
						Entry.arming_since = None;
						Entry.disarming = None;
						Entry.fullscreen_hidden = false;
						Entry.last = Inp;
						continue;
					}
					if Inp.fullscreen || Inp.tucked {
						hide_immediately(Entry, Inp);
						continue;
					}

					let (NextStyle, Pending) = resolve_style_change(Entry.style, Inp.style, Entry.is_active(), AnimationsOn);
					if NextStyle != Entry.style {
						Entry.style = NextStyle;
						Entry.arming_since = None;
						Entry.disarming = None;
						Entry.progress = 0.0;
						Entry.from = 0.0;
						Entry.target = 0.0;
					}
					Entry.pending_style = Pending;

					if Entry.pending_style.is_some() {
						let KeepStyle = Entry.style;
						let KeepGlass = Entry.last.use_glass;
						let KeepDark = Entry.last.dark;
						Entry.last = MonInput { style: KeepStyle, use_glass: KeepGlass, dark: KeepDark, ..Inp };
					} else if Inp.wanted || Entry.is_active() {
						Entry.last = Inp;
					}

					let Want: f32 = if Entry.pending_style.is_some() {
						0.0
					} else if Inp.read_pending && Entry.is_active() {
						Entry.target
					} else if Inp.wanted {
						1.0
					} else {
						0.0
					};
					if should_hide_immediately(
						Inp.fullscreen,
						Want,
						Entry.is_active(),
						Entry.target,
						Entry.arming_since.is_some(),
						|| fw_win::dock::fullscreen::on_monitor(Inp.monitor_rect),
					) {
						hide_immediately(Entry, Inp);
						Entry.fullscreen_hidden = true;
						continue;
					}
					stand_whole_after_fullscreen(Entry, Want, Inp.read_pending);
					log::debug!("dock: backdrop of dock {}: wanted {} want {Want} progress {:.2} behind {:#x}", Inp.mon.0, Inp.wanted, Entry.progress, Inp.behind_hwnd);
					advance_mon(Entry, Some(Inp), Want, AnimationsOn, Now, &mut ToneRefresh);
				}
			}
		}

		let mut Specs = Vec::new();
		let mut Handovers: Vec<(MonId, bool, bool, bool)> = Vec::new();
		let mut Effects: Vec<(MonId, GlassEffects, GlassEffects, GlassEffects, [Option<bool>; 3])> = Vec::new();
		let mut NeedAnim = false;
		let mut Snow: Vec<super::snow_strip::Want> = Vec::new();

		for M in &H.mons {
			NeedAnim |= M.is_animating();
			let Inp = M.last;
			let Visible = M.is_active() && Inp.behind_hwnd != 0 && (!Inp.unified || Inp.pill.is_some());
			if Visible && M.progress >= 0.999 && !M.is_animating() && !Inp.unified {
				Snow.push(super::snow_strip::Want { mon: M.mon, band: Inp.band, dark: Inp.dark, behind: Inp.behind_hwnd });
			}
			if !Visible {
				Effects.push((M.mon, GlassEffects::default(), GlassEffects::default(), GlassEffects::default(), [None; 3]));
				Handovers.push((M.mon, false, false, false));
				continue;
			}

			let mut LFx = GlassEffects::default();
			let mut MFx = GlassEffects::default();
			let mut RFx = GlassEffects::default();
			let mut Handover = (false, false, false);
			let mut ToneLocks = [None; 3];

			match M.style {
				Style::MergeBar => {
					let WinRect = if Inp.unified { Inp.pill.unwrap_or(Inp.band) } else { Inp.band };
					let StartRaw = Inp.middle_glass.unwrap_or(WinRect);
					let StartRect = Rect::new(
						StartRaw.left.clamp(WinRect.left, WinRect.right),
						StartRaw.top.clamp(WinRect.top, WinRect.bottom),
						StartRaw.right.clamp(WinRect.left, WinRect.right),
						StartRaw.bottom.clamp(WinRect.top, WinRect.bottom),
					);
					let (BarLtrb, RadiusPx, RimEdges) = if Inp.unified {
						unified_frame(StartRect, WinRect, Inp.radius_px, M.progress)
					} else {
						merge_bar_frame(StartRect, WinRect, Inp.radius_px, Inp.edge, M.progress)
					};
					let Shape = to_local_shape(BarLtrb, WinRect);
					let ActiveWipe = M.arming_since.is_none() && M.disarming.is_none() && M.progress > 0.001;

					if Inp.unified {
						if Inp.use_glass {
							LFx.clip_rect = Inp.left_win.map(|_| [0.0; 4]);
							MFx.clip_rect = Inp.middle_win.map(|_| [0.0; 4]);
							RFx.clip_rect = Inp.right_win.map(|_| [0.0; 4]);
						} else {
							Handover = (true, true, true);
						}
					} else {
						let (Pl, Pm, Pr) = pill_wipe_effects(
							ActiveWipe,
							BarLtrb,
							Inp.radius_px,
							Inp.left_glass.zip(Inp.left_win),
							Inp.middle_win,
							Inp.right_glass.zip(Inp.right_win),
							Inp.edge,
						);
						if Inp.use_glass {
							LFx = Pl;
							MFx = Pm;
							RFx = Pr;
						} else {
							Handover = (Pl.clip_rect == Some([0.0; 4]), Pm.clip_rect == Some([0.0; 4]), Pr.clip_rect == Some([0.0; 4]));
						}
					}

					Specs.push(Spec {
						mon: M.mon.0,
						rect: WinRect,
						edge: Inp.edge,
						style: M.style,
						dark: Inp.dark,
						use_glass: Inp.use_glass,
						shape: Shape,
						radius_px: RadiusPx,
						rim_edges: RimEdges,
						alpha: if Inp.unified { super::look::opacity().map_or(1.0, |V| f32::from(V.min(100)) / 100.0) } else { 1.0 },
						solid_theme: Inp.solid_theme,
						behind_hwnd: Inp.behind_hwnd,
					});
				}
				Style::Blur => {
					let WinRect = Inp.band;
					let StartRaw = Inp.middle_glass.unwrap_or(WinRect);
					let StartRect = inset_start_rect(StartRaw, WinRect, Inp.radius_px, Inp.edge);
					let (BarLtrb, RadiusPx) = morph_rect(StartRect, WinRect, Inp.radius_px, 0.0, M.progress);
					let Shape = to_local_shape(BarLtrb, WinRect);
					let Alpha = smooth_alpha(M.progress, 0.28);
					if Inp.use_glass {
						let (Lw, Mw, Rw) = blur_under_weights(BarLtrb, Alpha, Inp.left_glass, Inp.right_glass, Inp.edge);
						let DarkF = if Inp.dark { 1.0 } else { 0.0 };
						if Lw > 0.0 {
							LFx.blur_under = Lw;
							LFx.blur_under_dark = DarkF;
						}
						if Mw > 0.0 {
							MFx.blur_under = Mw;
							MFx.blur_under_dark = DarkF;
						}
						if Rw > 0.0 {
							RFx.blur_under = Rw;
							RFx.blur_under_dark = DarkF;
						}
						ToneLocks = [
							blur_island_tone_lock(true, Lw, Inp.dark),
							blur_island_tone_lock(true, Mw, Inp.dark),
							blur_island_tone_lock(true, Rw, Inp.dark),
						];
					}
					Specs.push(Spec {
						mon: M.mon.0,
						rect: WinRect,
						edge: Inp.edge,
						style: M.style,
						dark: Inp.dark,
						use_glass: Inp.use_glass,
						shape: Shape,
						radius_px: RadiusPx,
						rim_edges: [0.0; 4],
						alpha: Alpha,
						solid_theme: Inp.solid_theme,
						behind_hwnd: Inp.behind_hwnd,
					});
				}
				Style::Solid => {
					let WinRect = Inp.band;
					let StartRaw = Inp.middle_glass.unwrap_or(WinRect);
					let StartRect = inset_start_rect(StartRaw, WinRect, Inp.radius_px, Inp.edge);
					let (BarLtrb, RadiusPx) = morph_rect(StartRect, WinRect, Inp.radius_px, 0.0, M.progress);
					let Shape = to_local_shape(BarLtrb, WinRect);
					let Alpha = smooth_alpha(M.progress, 0.35);
					Specs.push(Spec {
						mon: M.mon.0,
						rect: WinRect,
						edge: Inp.edge,
						style: M.style,
						dark: Inp.dark,
						use_glass: false,
						shape: Shape,
						radius_px: RadiusPx,
						rim_edges: [0.0; 4],
						alpha: Alpha,
						solid_theme: Inp.solid_theme,
						behind_hwnd: Inp.behind_hwnd,
					});
				}
			}

			Effects.push((M.mon, LFx, MFx, RFx, ToneLocks));
			Handovers.push((M.mon, Handover.0, Handover.1, Handover.2));
		}

		let FinishedStopping = H.stopping && !NeedAnim;
		Some((Specs, Handovers, Effects, NeedAnim, FinishedStopping, ToneRefresh, Snow))
	};

	let Some((Specs, Handovers, Effects, NeedAnim, FinishedStopping, ToneRefresh, Snow)) = Step else {
		stop_live(Cx);
		return;
	};
	super::snow_strip::sync(Snow, Cx);

	if FinishedStopping {
		stop_live(Cx);
		if ToneRefresh {
			host::poll_tones_now(Cx);
		}
		return;
	}

	host::sync_island_effects(&Effects, Cx);
	host::sync_merged_islands(&Handovers, Cx);

	host::on_message_loop(Cx, move || {
		if ON.load(Ordering::Relaxed) {
			band_backdrop::sync(&Specs);
		}
	});

	if ToneRefresh {
		host::poll_tones_now(Cx);
	}

	sync_animator(NeedAnim, Cx);

}

fn advance_mon(Entry: &mut MonAnim, LiveInp: Option<MonInput>, Want: f32, AnimationsOn: bool, Now: Instant, ToneRefresh: &mut bool) {

	if Want > 0.5 && Entry.disarming.is_some() {
		Entry.disarming = None;
	}

	if (Want - Entry.target).abs() > 0.001 {
		let Dur = backdrop_duration(Entry.style, AnimationsOn);
		Entry.target = Want;
		Entry.from = Entry.progress;
		Entry.dur_ms = Dur;
		Entry.started = Now;
		if Want > 0.5 && Entry.uses_glass_surface() && Entry.progress <= 0.001 {
			Entry.arming_since = Some(Now);
		} else {
			Entry.arming_since = None;
		}
	}

	let PrevProgress = Entry.progress;
	if let Some(Since) = Entry.arming_since {
		if Entry.target <= 0.5 {
			Entry.arming_since = None;
		} else {
			let Ready = band_backdrop::glass_ready(Entry.mon.0)
				|| Now.saturating_duration_since(Since).as_millis() as u64 >= 220u64;
			if Ready {
				Entry.arming_since = None;
				Entry.from = 0.0;
				Entry.started = Now;
				Entry.dur_ms = backdrop_duration(Entry.style, AnimationsOn);
				Entry.progress = if Entry.dur_ms == 0 { Entry.target } else { 0.01 };
			}
		}
	} else if let Some(mut D) = Entry.disarming {
		let TimedOut = Now.saturating_duration_since(D.since).as_millis() as u64 >= 120u64;
		let Done = if D.use_glass {
			if fw_win::glass::present_seq(Entry.last.middle_hwnd) > D.mid_seq {
				D.post_ticks = D.post_ticks.saturating_add(1);
			}
			D.post_ticks >= 2 || TimedOut
		} else {
			D.post_ticks = D.post_ticks.saturating_add(1);
			D.post_ticks >= 3u8 || TimedOut
		};
		Entry.disarming = if Done { None } else { Some(D) };
	} else {
		step_linear(&mut Entry.progress, Entry.from, Entry.target, Entry.started, Entry.dur_ms, Now);
		if PrevProgress > 0.001 && Entry.progress <= 0.001 && Entry.target <= 0.001 {
			if Entry.style == Style::MergeBar && Entry.last.behind_hwnd != 0 {
				Entry.disarming = Some(DisarmState {
					since: Now,
					mid_seq: fw_win::glass::present_seq(Entry.last.middle_hwnd),
					post_ticks: 0,
					use_glass: Entry.last.use_glass,
				});
			} else if Entry.style == Style::Solid {
				*ToneRefresh = true;
			}
		}
	}

	if !Entry.is_active()
		&& let Some(NextStyle) = Entry.pending_style.take()
	{
		Entry.style = NextStyle;
		if let Some(Inp) = LiveInp {
			Entry.last = Inp;
			if Inp.wanted {
				let Dur = backdrop_duration(NextStyle, AnimationsOn);
				Entry.target = 1.0;
				Entry.from = 0.0;
				Entry.dur_ms = Dur;
				Entry.started = Now;
				if Entry.uses_glass_surface() {
					Entry.arming_since = Some(Now);
				}
			}
		}
	}

}

fn sync_animator(Wanted: bool, Cx: &mut App) {

	let Some(H) = me(Cx) else { return };
	if !Wanted {
		VSYNC_ON.store(false, Ordering::Release);
		H.anim_task = None;
		H.anim_alive = false;
		return;
	}
	if H.anim_alive {
		return;
	}
	H.anim_alive = true;
	VSYNC_ON.store(true, Ordering::Release);
	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
	let _ = std::thread::Builder::new().name("dock-vsync".into()).spawn(move || {
		while VSYNC_ON.load(Ordering::Acquire) {
			band_backdrop::wait_vsync();
			if !VSYNC_ON.load(Ordering::Acquire) || Tx.unbounded_send(()).is_err() {
				break;
			}
		}
	});
	let Task = Cx.spawn(async move |Cx| {
		while Rx.next().await.is_some() {
			while Rx.try_recv().is_ok() {}
			let Keep = Cx.update(|Cx| {
				if !Cx.has_global::<BackdropHost>() {
					return false;
				}
				refresh(Cx);
				Cx.try_global::<BackdropHost>().is_some_and(|H| H.anim_alive)
			});
			if !Keep {
				break;
			}
		}
	});
	if let Some(H) = me(Cx) {
		H.anim_task = Some(Task);
	}

}

pub(super) fn stop(Cx: &mut App) {

	super::snow_strip::stop(Cx);
	let WasOn = ON.swap(false, Ordering::Relaxed) || Cx.has_global::<BackdropHost>();
	VSYNC_ON.store(false, Ordering::Release);
	if !WasOn {
		return;
	}
	band_backdrop::clear_right_click();
	host::sync_island_effects(&[], Cx);
	host::sync_merged_islands(&[], Cx);
	if Cx.has_global::<BackdropHost>() {
		drop(Cx.remove_global::<BackdropHost>());
	}
	band_backdrop::clear();

}

#[cfg(test)]
mod tests {
	use std::time::Instant;

	use fw_win::dock::layout::{DockEdge, Rect};

	use super::{
		DisarmState, LifecycleAction, MonAnim, MonInput, StopAction, Style, blur_island_tone_lock, hide_immediately,
		lifecycle_action, reconcile_stop_state, resolve_style_change, should_hide_immediately, smooth_alpha,
		stand_whole_after_fullscreen,
	};
	use crate::dock::host::MonId;

	fn sample_input(Style: Style, Wanted: bool, Fullscreen: bool) -> MonInput {

		let Band = Rect::new(0, 1380, 2560, 1440);
		MonInput {
			mon: MonId::HOME,
			wanted: Wanted,
			fullscreen: Fullscreen,
			tucked: false,
			monitor_rect: Rect::new(0, 0, 2560, 1440),
			read_pending: false,
			style: Style,
			dark: true,
			use_glass: true,
			edge: DockEdge::Bottom,
			band: Band,
			left_glass: None,
			middle_glass: Some(Rect::new(900, 1388, 1660, 1436)),
			right_glass: None,
			left_win: None,
			middle_win: Some(Rect::new(900, 1388, 1660, 1436)),
			right_win: None,
			radius_px: 14.0,
			solid_theme: None,
			behind_hwnd: 100,
			middle_hwnd: 200,
			unified: false,
			pill: None,
		}

	}

	#[test]
	fn backdrop_tasks_run_only_while_the_setting_is_on() {

		assert_eq!(lifecycle_action(false, false), LifecycleAction::Nothing);
		assert_eq!(lifecycle_action(true, false), LifecycleAction::Start);
		assert_eq!(lifecycle_action(true, true), LifecycleAction::Refresh);
		assert_eq!(lifecycle_action(false, true), LifecycleAction::Stop);

	}

	#[test]
	fn reconcile_stop_state_retracts_on_off_and_cancels_if_reenabled() {

		assert_eq!(reconcile_stop_state(false, false, true, true), StopAction::AnimateOut);
		assert_eq!(reconcile_stop_state(false, true, true, true), StopAction::AnimateOut);
		assert_eq!(reconcile_stop_state(false, true, false, false), StopAction::AnimateOut);
		assert_eq!(reconcile_stop_state(false, false, false, true), StopAction::StopNow);
		assert_eq!(reconcile_stop_state(false, false, true, false), StopAction::StopNow);
		assert_eq!(reconcile_stop_state(false, false, false, false), StopAction::StopNow);
		assert_eq!(reconcile_stop_state(true, true, true, true), StopAction::RunActive);
		assert_eq!(reconcile_stop_state(true, false, false, false), StopAction::RunActive);

	}

	#[test]
	fn switching_styles_retracts_active_backdrop_before_swapping() {

		assert_eq!(resolve_style_change(Style::MergeBar, Style::Solid, true, true), (Style::MergeBar, Some(Style::Solid)));
		assert_eq!(resolve_style_change(Style::MergeBar, Style::MergeBar, true, true), (Style::MergeBar, None));
		assert_eq!(resolve_style_change(Style::MergeBar, Style::Solid, false, true), (Style::Solid, None));
		assert_eq!(resolve_style_change(Style::MergeBar, Style::Blur, true, false), (Style::Blur, None));

	}

	#[test]
	fn smooth_alpha_fades_cleanly_at_endpoints() {

		assert_eq!(smooth_alpha(0.0, 0.35), 0.0);
		assert_eq!(smooth_alpha(0.35, 0.35), 1.0);
		assert_eq!(smooth_alpha(1.0, 0.35), 1.0);
		let Mid = smooth_alpha(0.175, 0.35);
		assert!((Mid - 0.5).abs() < 0.01, "smoothstep midpoint: {Mid}");

	}

	#[test]
	fn blur_island_tone_lock_gates_on_glass_and_coverage_threshold() {

		assert_eq!(blur_island_tone_lock(false, 0.0, true), None);
		assert_eq!(blur_island_tone_lock(false, 1.0, true), None);
		assert_eq!(blur_island_tone_lock(false, 1.0, false), None);

		assert_eq!(blur_island_tone_lock(true, 0.0, true), None);
		assert_eq!(blur_island_tone_lock(true, 0.15, true), None);
		assert_eq!(blur_island_tone_lock(true, 0.15, false), None);

		assert_eq!(blur_island_tone_lock(true, 0.16, true), Some(true));
		assert_eq!(blur_island_tone_lock(true, 0.16, false), Some(false));
		assert_eq!(blur_island_tone_lock(true, 1.0, true), Some(true));
		assert_eq!(blur_island_tone_lock(true, 1.0, false), Some(false));

	}

	#[test]
	fn fullscreen_hides_immediately_and_probes_only_on_retract_start() {

		let Probes = std::cell::Cell::new(0u32);
		let CountProbe = |Ans: bool| {
			Probes.set(Probes.get() + 1);
			Ans
		};

		assert!(should_hide_immediately(true, 0.0, true, 1.0, false, || CountProbe(false)));
		assert!(should_hide_immediately(true, 1.0, true, 0.0, false, || CountProbe(false)));
		assert_eq!(Probes.get(), 0);

		assert!(!should_hide_immediately(false, 1.0, true, 1.0, false, || CountProbe(true)));
		assert!(!should_hide_immediately(false, 0.0, false, 0.0, false, || CountProbe(true)));
		assert!(!should_hide_immediately(false, 0.0, true, 0.0, false, || CountProbe(true)));
		assert_eq!(Probes.get(), 0);

		assert!(should_hide_immediately(false, 0.0, true, 1.0, false, || CountProbe(true)));
		assert!(!should_hide_immediately(false, 0.0, true, 1.0, false, || CountProbe(false)));
		assert!(should_hide_immediately(false, 0.0, true, 0.0, true, || CountProbe(true)));
		assert_eq!(Probes.get(), 3);

	}

	#[test]
	fn hide_immediately_clears_active_animation_disarm_and_pending_style() {

		let Now = Instant::now();
		let mut Entry = MonAnim::new(sample_input(Style::MergeBar, true, false), Now);
		Entry.progress = 0.85;
		Entry.from = 0.0;
		Entry.target = 1.0;
		Entry.dur_ms = 520;
		Entry.arming_since = Some(Now);
		Entry.disarming = Some(DisarmState { since: Now, mid_seq: 7, post_ticks: 1, use_glass: true });
		Entry.pending_style = Some(Style::Blur);

		hide_immediately(&mut Entry, sample_input(Style::MergeBar, false, true));

		assert!(!Entry.is_active());
		assert!(!Entry.is_animating());
		assert_eq!(Entry.progress, 0.0);
		assert_eq!(Entry.from, 0.0);
		assert_eq!(Entry.target, 0.0);
		assert_eq!(Entry.dur_ms, 0);
		assert!(Entry.arming_since.is_none());
		assert!(Entry.disarming.is_none());
		assert_eq!(Entry.style, Style::Blur, "queued style settles cleanly while hidden");
		assert!(Entry.pending_style.is_none());
		assert!(Entry.last.fullscreen);
		assert!(Entry.fullscreen_hidden);

	}

	#[test]
	fn a_wanted_bar_stands_whole_when_a_fullscreen_program_leaves() {

		let Now = Instant::now();
		let mut Entry = MonAnim::new(sample_input(Style::MergeBar, true, false), Now);
		Entry.progress = 1.0;
		Entry.target = 1.0;
		hide_immediately(&mut Entry, sample_input(Style::MergeBar, true, true));
		stand_whole_after_fullscreen(&mut Entry, 1.0, false);
		assert_eq!(Entry.progress, 1.0, "the bar is whole at once and the islands never stand alone");
		assert_eq!(Entry.target, 1.0);
		assert!(!Entry.is_animating());
		assert!(!Entry.fullscreen_hidden);

	}

	#[test]
	fn an_unwanted_bar_forgets_the_fullscreen_stay() {

		let Now = Instant::now();
		let mut Entry = MonAnim::new(sample_input(Style::MergeBar, true, false), Now);
		hide_immediately(&mut Entry, sample_input(Style::MergeBar, false, true));
		stand_whole_after_fullscreen(&mut Entry, 0.0, true);
		assert!(Entry.fullscreen_hidden, "the maximised read is still out so the stay is remembered");
		assert_eq!(Entry.progress, 0.0);
		stand_whole_after_fullscreen(&mut Entry, 0.0, false);
		assert!(!Entry.fullscreen_hidden, "not wanted on the way back so the next merge runs as a merge");
		assert_eq!(Entry.progress, 0.0);

	}
}

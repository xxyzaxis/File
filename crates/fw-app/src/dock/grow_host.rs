use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::*;
use fw_win::dock::grow::{self, Again, Arrival, Corner, FRect, Frame, Phase, Resize, Run, Shrink, Spec, Stays};
use fw_win::dock::grow_panels;
use fw_win::dock::hit;
use fw_win::dock::island;
use fw_win::dock::layout::{self, Rect};
use fw_win::dock::panel::{PanelId, Side};
use fw_win::glass::GlassOptions;

use super::backdrop::{self, IslandGlass};
use super::grow_head::{self, Layout};
use super::host::{self, Kind};
use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cfg {
	pub kind: Kind,
	pub stays: Stays,
}

pub fn config(Id: PanelId, kind: Kind, Cx: &App) -> Option<Cfg> {

	let s = Cx.try_global::<Settings>()?;
	if Id == PanelId::START && host::leading_kind(Cx) == Kind::Middle { return None; }
	stays_for(Id, kind, s.dock_start_grow, s.dock_own_start).map(|Stays| Cfg { kind, stays: Stays })

}

fn stays_for(Id: PanelId, kind: Kind, Grow: bool, OwnStart: bool) -> Option<Stays> {

	if !Grow {
		return None;
	}
	match kind {
		Kind::Left => (Id == PanelId::START && OwnStart).then_some(Stays::RowAndField),
		Kind::Right => Some(Stays::Row),
		Kind::Middle => None,
	}

}

pub fn current_id(Cx: &App) -> Option<PanelId> {
	grow_ref(Cx).map(|G| G.id)
}

pub fn cfg_of(Id: PanelId, Cx: &App) -> Option<Cfg> {
	grow_ref(Cx).filter(|G| G.id == Id).map(|G| G.cfg)
}

pub fn active_for(Id: PanelId, Cx: &App) -> bool {
	grow_ref(Cx).is_some_and(|G| G.id == Id)
}

struct Grow {
	id: PanelId,
	mon: host::MonId,
	cfg: Cfg,
	spec: Spec,
	run: Run,
	hwnd: isize,
	island: Rc<RefCell<IslandGlass>>,
	dark: bool,
	scale: f32,
	extra: i32,
	content: Rect,
	head: Option<Layout>,
	shown_at: Instant,
	began: Instant,
	frames: u32,
	plain_frames: u32,
	asked: bool,
	drawn: bool,
	sent: Option<(FRect, f32)>,
	arm: Option<Task<()>>,
	deadline: Option<Task<()>>,
	window: Rect,
	resize: Option<Resize>,
	resize_end: Option<Task<()>>,
}

fn resizes_on_a_spring(Id: PanelId) -> bool {
	Id == super::panel::NOTIFICATIONS || Id == PanelId::CONTROL_CENTRE
}

fn window_with_headroom(Id: PanelId, Grown: Rect, Scale: f32, WorkTop: i32) -> Rect {

	if Id != PanelId::CONTROL_CENTRE {
		return Grown;
	}
	let Room = layout::px(super::cc_model::detail_height(super::cc_model::DETAIL_USABLE_ROWS) + super::cc_model::GAP + 12.0, Scale);
	Rect::new(Grown.left, (Grown.top - Room).max(WorkTop), Grown.right, Grown.bottom)

}

#[derive(Default)]
struct GrowGlobal(Option<Grow>);

impl Global for GrowGlobal {}

fn grow_ref(Cx: &App) -> Option<&Grow> {
	Cx.try_global::<GrowGlobal>()?.0.as_ref()
}

fn grow_mut(Cx: &mut App) -> Option<&mut Grow> {

	if !Cx.has_global::<GrowGlobal>() {
		return None;
	}
	Cx.global_mut::<GrowGlobal>().0.as_mut()

}

fn later(Cx: &App, Job: impl FnOnce() + 'static) {
	Cx.foreground_executor()
		.spawn(async move {
			Job();
		})
		.detach();
}

fn screen_rect(R: FRect) -> Rect {
	Rect::new(R[0].floor() as i32, R[1].floor() as i32, (R[0] + R[2]).ceil() as i32, (R[1] + R[3]).ceil() as i32)
}

struct Push {
	hwnd: isize,
	dark: bool,
	parts: Vec<hit::Part>,
	shape: FRect,
	radius: f32,
	growing: bool,
}

impl Push {
	fn run(self) {

		let Glass = || {
			fw_win::glass::set_options(
				self.hwnd,
				GlassOptions { dark: self.dark, radius_px: Some(self.radius), cut_corners: true, shape: Some(self.shape), shadow: None, notch_ear: None },
			)
		};
		if self.growing {
			hit::set_region(self.hwnd, &self.parts);
			Glass();
		} else {
			Glass();
			hit::set_region(self.hwnd, &self.parts);
		}

	}
}

impl Grow {
	fn stands_in(&self, GlassUp: bool) -> bool {
		self.run.phase == Phase::Running && (GlassUp || self.drawn)
	}

	fn frame(&self, Now: u64) -> Frame {

		let mut F = self.spec.at(self.run.s_at(Now));
		if let Some(R) = &self.resize {
			F.rect = grow::glass_in(R.glass(self.spec.grown, Now).0, self.window);
			F.radius = F.radius.min(F.rect[2].min(F.rect[3]) / 2.0).max(0.0);
		}
		F

	}

	fn in_window(&self, F: &Frame) -> FRect {
		[F.rect[0] - self.window.left as f32, F.rect[1] - self.window.top as f32, F.rect[2], F.rect[3]]
	}

	fn plan_send(&mut self, F: &Frame) -> Option<Push> {

		let Shape = self.in_window(F);
		if self.sent == Some((Shape, F.radius)) {
			return None;
		}
		let Area = |s: &FRect| s[2] * s[3];
		let Growing = self.sent.is_none_or(|(Old, _)| Area(&Shape) >= Area(&Old));
		self.sent = Some((Shape, F.radius));
		let Parts = hit::parts(Shape, F.radius, &[], self.window.width(), self.window.height());
		Some(Push { hwnd: self.hwnd, dark: self.dark, parts: Parts, shape: Shape, radius: F.radius, growing: Growing })

	}
}

pub struct Prep {
	pub id: PanelId,
	pub cfg: Cfg,
	pub side: Side,
	pub island_glass: Rect,
	pub panel: Rect,
	pub hwnd: isize,
	pub island: Rc<RefCell<IslandGlass>>,
	pub dark: bool,
	pub scale: f32,
}

pub fn fits(Cfg: Cfg, IslandGlass: Rect, Panel: Rect, Scale: f32, Cx: &App) -> bool {

	let Grown = grow::grown_rect(IslandGlass, Panel);
	let Margin = layout::px(fw_win::dock::panel::GAP, Scale);
	let Kinds: Vec<Kind> = [Kind::Left, Kind::Middle, Kind::Right].into_iter().filter(|K| *K != Cfg.kind).collect();
	let Others: Vec<Rect> = Kinds.iter().map(|K| host::visible_glass_rect(*K, Cx).unwrap_or_default()).collect();
	match grow_panels::grown_if_clear(IslandGlass, Panel, cfg_corner(Cfg), &Others, Margin) {
		Ok(_) => true,
		Err(grow_panels::Blocked::CornerMoves) => {
			log::info!("dock: grow skipped: the panel is not lined up with its island's edge on this screen; it opens as an ordinary pop-up");
			false
		}
		Err(grow_panels::Blocked::ReachesIsland(I)) => {
			let (kind, Other) = (Kinds[I], Others[I]);
			log::info!(
				"dock: grow skipped: the grown glass ({}x{} px) would lie under the {kind:?} island ({}x{} px at {},{}); the panel opens as an ordinary pop-up",
				Grown.width(),
				Grown.height(),
				Other.width(),
				Other.height(),
				Other.left,
				Other.top
			);
			false
		}
	}

}

pub fn start_room(Cx: &App) -> Option<f32> {

	config(PanelId::START, Kind::Left, Cx)?;
	if host::vertical(Cx) || host::start_in_middle(Cx) {
		return None;
	}
	let (Scale, _) = host::monitor_work(Cx)?;
	let Left = host::visible_glass_rect(Kind::Left, Cx)?.left;
	let Next = [Kind::Middle, Kind::Right]
		.into_iter()
		.filter_map(|K| host::visible_glass_rect(K, Cx))
		.filter(|R| R.width() > 0 && R.height() > 0 && R.left > Left)
		.map(|R| R.left)
		.min()?;
	Some((Next - layout::px(fw_win::dock::panel::GAP, Scale) - Left) as f32 / Scale)

}

fn cfg_corner(Cfg: Cfg) -> Corner {
	match Cfg.kind {
		Kind::Right => Corner::BottomRight,
		Kind::Left | Kind::Middle => Corner::BottomLeft,
	}
}

pub fn panel_size(Cfg: Cfg, Size: (f32, f32)) -> (f32, f32) {
	match Cfg.stays {
		Stays::RowAndField => (Size.0, grow::height_without_own_row(Size.1)),
		Stays::Row => Size,
	}
}

pub fn prepare(P: Prep, Cx: &mut App) -> Option<Rect> {

	let Unit = host::side_unit(Cx)?;
	let Spec = Spec::new(P.island_glass, P.panel, Corner::from(P.side), layout::radius() * Unit, 8.0f32 * P.scale);
	let Grown = Spec.grown;
	let Extra = Grown.bottom - P.panel.bottom;
	let Content = super::panel::grown_content(P.id, Grown, P.panel, P.side);
	let Mon = host::active(Cx);
	let PinsRoom = host::left_island_on(Mon, Cx).map_or(0.0, |L| super::left::pins_extra(L.read(Cx).pins()));
	let Button = host::vertical(Cx) || super::plan::shown_search(host::content_on(Mon, Cx).search) == Some(fw_win::dock::monitors::Search::Button);
	let FieldUnits = if Button { super::plan::SEARCH_BUTTON } else { super::plan::SEARCH_W };
	let Head = (P.cfg.stays == Stays::RowAndField).then(|| grow_head::layout_with_field(P.island_glass, P.panel, Grown, Unit, P.scale, PinsRoom, FieldUnits));
	let Animate = crate::settings::animations();
	let Now = backdrop::now_ms();
	let WorkTop = host::monitor_work(Cx).map_or(Grown.top, |(_, W)| W.top);
	let BaseWindow = window_with_headroom(P.id, Grown, P.scale, WorkTop);
	if let Some(G) = grow_mut(Cx)
		&& G.id == P.id
	{
		let Was = G.spec.grown;
		let GlassNow = G.frame(Now).rect;
		let VelNow = G.resize.map_or([0.0; 4], |R| R.glass(Was, Now).1);
		let Standing = G.run.phase == Phase::Running && !G.run.is_closing() && !G.run.moving(Now);
		G.spec = Spec;
		G.extra = Extra;
		G.content = Content;
		G.head = Head;
		G.dark = P.dark;
		G.sent = None;
		let mut ResizeFor = None;
		let Held = |Need: Rect, Prev: Rect| {
			if P.id == PanelId::CONTROL_CENTRE {
				Rect::new(Need.left, Prev.top.min(Need.top), Need.right, Need.bottom)
			} else {
				Need
			}
		};
		if Animate && Standing && resizes_on_a_spring(P.id) {
			if Grown != Was {
				let R = Resize::start(GlassNow, VelNow, Grown, Now);
				G.window = Held(Resize::window(GlassNow, Grown), G.window);
				G.resize = Some(R);
				ResizeFor = Some(R.remaining_ms(Now));
				log::info!("dock: grow resize: {}x{} -> {}x{} px on a spring, {} ms", Was.width(), Was.height(), Grown.width(), Grown.height(), R.remaining_ms(Now));
			} else if G.resize.is_none() {
				G.window = Held(Grown, G.window);
			}
		} else {
			G.resize = None;
			G.resize_end = None;
			G.window = Held(Grown, G.window);
		}
		let Window = G.window;
		if let Again::TurnedBack { from: From, remaining_ms: RemainingMs } = G.run.reopen(Now, Animate) {
			log::info!("dock: grow start: turned back to opening from s={From:.2}, {RemainingMs} ms to go");
			schedule_deadline(RemainingMs, Cx);
		}
		if let Some(Ms) = ResizeFor {
			schedule_resize_end(Ms, Cx);
			Cx.defer(nudge_views);
		}
		return Some(Window);
	}
	release(Cx);
	Cx.set_global(GrowGlobal(Some(Grow {
		id: P.id,
		mon: Mon,
		cfg: P.cfg,
		spec: Spec,
		run: Run::new(Animate),
		hwnd: P.hwnd,
		island: P.island,
		dark: P.dark,
		scale: P.scale,
		extra: Extra,
		content: Content,
		head: Head,
		shown_at: Instant::now(),
		began: Instant::now(),
		frames: 0,
		plain_frames: 0,
		asked: false,
		drawn: false,
		sent: None,
		arm: None,
		deadline: None,
		window: BaseWindow,
		resize: None,
		resize_end: None,
	})));
	Some(BaseWindow)

}

fn schedule_resize_end(RemainingMs: u32, Cx: &mut App) {

	let Task = Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_millis(u64::from(RemainingMs) + 25u64)).await;
		Cx.update(end_resize);
	});
	if let Some(G) = grow_mut(Cx) {
		G.resize_end = Some(Task);
	}

}

fn end_resize(Cx: &mut App) {

	let Now = backdrop::now_ms();
	let Some(G) = grow_mut(Cx) else { return };
	let Some(R) = G.resize else { return };
	if !R.done(Now) {
		schedule_resize_end(R.remaining_ms(Now), Cx);
		return;
	}
	G.resize = None;
	G.resize_end = None;
	G.sent = None;
	let Id = G.id;
	Cx.defer(move |Cx| super::panel::place_again(Id, Cx));
	nudge_views(Cx);

}

pub fn is_closing(Id: PanelId, Cx: &App) -> bool {
	grow_ref(Cx).is_some_and(|G| G.id == Id && G.run.is_closing())
}

pub fn before_show(Cx: &mut App) -> Option<impl FnOnce() + use<>> {

	let Now = backdrop::now_ms();
	let G = grow_mut(Cx)?;
	let Hwnd = G.hwnd;
	let F = G.frame(Now);
	let Send = G.plan_send(&F);
	Some(move || {
		grow::set_frameless(Hwnd, true);
		if let Some(Send) = Send {
			Send.run();
		}
	})

}

pub fn after_move(Cx: &mut App) -> Option<impl FnOnce() + use<>> {

	let Now = backdrop::now_ms();
	let G = grow_mut(Cx)?;
	let F = G.frame(Now);
	let Send = G.plan_send(&F)?;
	Some(move || Send.run())

}

pub fn island_to_raise(Cx: &App) -> Option<isize> {

	let G = grow_ref(Cx)?;
	host::island_window_on(G.mon, G.cfg.kind, Cx).map(|(_, Hwnd)| Hwnd)

}

pub fn keep_island_above(Cx: &App) {

	let Some(G) = grow_ref(Cx) else { return };
	let Some((_, Isl)) = host::island_window_on(G.mon, G.cfg.kind, Cx) else { return };
	if island::is_above(G.hwnd, Isl) {
		later(Cx, move || island::raise(Isl));
	}

}

pub fn shown(Cx: &mut App) {

	let Some(G) = grow_mut(Cx) else { return };
	G.shown_at = Instant::now();
	if G.run.phase != Phase::Arming {
		return;
	}
	let Hwnd = G.hwnd;
	if glass_running(Hwnd) {
		start_clock(Cx);
		return;
	}
	let Task = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(Duration::from_millis(8)).await;
			if Cx.update(arm_step) {
				break;
			}
		}
	});
	if let Some(G) = grow_mut(Cx) {
		G.arm = Some(Task);
	}

}

fn glass_running(Hwnd: isize) -> bool {
	matches!(fw_win::glass::state(Hwnd), fw_win::glass::GlassState::Running)
}

fn engine(Hwnd: isize) -> grow::Engine {

	use fw_win::glass::GlassState;
	match fw_win::glass::state(Hwnd) {
		GlassState::Running => grow::Engine::Running,
		GlassState::Starting => grow::Engine::Starting,
		GlassState::Off | GlassState::Failed(_) => grow::Engine::Gone,
	}

}

fn arm_step(Cx: &mut App) -> bool {

	let Some(G) = grow_ref(Cx) else { return true };
	if G.run.phase != Phase::Arming {
		return true;
	}
	if grow::arm_done(engine(G.hwnd), G.shown_at.elapsed().as_millis() as u64) {
		start_clock(Cx);
		return true;
	}
	false

}

fn start_clock(Cx: &mut App) {

	let Now = backdrop::now_ms();
	let Some(G) = grow_mut(Cx) else { return };
	let Rem = G.run.start(Now);
	G.began = Instant::now();
	G.frames = 0;
	G.plain_frames = 0;
	G.arm = None;
	G.island.borrow_mut().set_hidden(true);
	let (A, B) = (G.spec.island, G.spec.grown);
	log::info!(
		"dock: grow start: opening, {Rem} ms (animations {}), engine {:?}, glass {}x{} -> {}x{} px, waited {:?} for the glass",
		if G.run.animate { "on" } else { "off" },
		engine(G.hwnd),
		A.width(),
		A.height(),
		B.width(),
		B.height(),
		G.shown_at.elapsed()
	);
	schedule_deadline(Rem, Cx);
	nudge_views(Cx);

}

fn schedule_deadline(RemainingMs: u32, Cx: &mut App) {

	let Task = Cx.spawn(async move |Cx| {
		Cx.background_executor().timer(Duration::from_millis(u64::from(RemainingMs) + 25u64)).await;
		Cx.update(settle);
	});
	if let Some(G) = grow_mut(Cx) {
		G.deadline = Some(Task);
	}

}

fn settle(Cx: &mut App) {

	let Now = backdrop::now_ms();
	let Some(G) = grow_mut(Cx) else { return };
	let opening = match G.run.settle(Now) {
		Arrival::Idle => return,
		Arrival::Late { remaining_ms: RemainingMs } => {
			schedule_deadline(RemainingMs, Cx);
			return;
		}
		Arrival::Opened => true,
		Arrival::Home => false,
	};
	let F = G.frame(Now);
	let Send = G.plan_send(&F);
	log::info!(
		"dock: grow end: {} finished after {} frames in {:?}, {} of them with the plain fill",
		if opening { "opening" } else { "closing" },
		G.frames,
		G.began.elapsed(),
		G.plain_frames
	);
	G.deadline = None;
	if !opening {
		G.island.borrow_mut().set_hidden(false);
	}
	if let Some(Send) = Send {
		later(Cx, move || Send.run());
	}
	if opening {
		if let Some(G) = grow_mut(Cx) {
			G.drawn = true;
		}
		keep_island_above(Cx);
	}
	nudge_views(Cx);

}

fn nudge_views(Cx: &mut App) {

	if let Some(V) = super::panel::view(Cx) {
		V.update(Cx, |_, Cx| Cx.notify());
	}
	if let Some(L) = super::panel::left_view(Cx) {
		L.update(Cx, |_, Cx| Cx.notify());
	}
	if let Some(R) = host::right_island_on(host::active(Cx), Cx) {
		Cx.defer(move |Cx| {
			R.update(Cx, |_, Cx| Cx.notify());
		});
	}
	if let Some(Id) = current_id(Cx) {
		super::panel::redraw(Id, Cx);
	}

}

pub fn begin_close(Cx: &mut App) -> Option<u32> {

	let Now = backdrop::now_ms();
	let G = grow_mut(Cx)?;
	match G.run.begin_close(Now) {
		Shrink::Nothing => {
			G.arm = None;
			G.deadline = None;
			Some(0)
		}
		Shrink::Shrinking { from: From, remaining_ms: RemainingMs } => {
			log::info!("dock: grow start: closing from s={From:.2}, {RemainingMs} ms{}", if G.run.animate { "" } else { " (animations off)" });
			G.resize = None;
			G.resize_end = None;
			G.began = Instant::now();
			G.frames = 0;
			schedule_deadline(RemainingMs, Cx);
			nudge_views(Cx);
			Some(RemainingMs + 60u32)
		}
	}

}

pub fn abort(Cx: &mut App) {
	release(Cx);
}

pub fn finish(Id: PanelId, Cx: &mut App) {
	if grow_ref(Cx).is_some_and(|G| G.id == Id) {
		release(Cx);
	}
}

fn release(Cx: &mut App) {

	if !Cx.has_global::<GrowGlobal>() {
		return;
	}
	let Some(G) = Cx.global_mut::<GrowGlobal>().0.take() else { return };
	if G.run.moving(backdrop::now_ms()) {
		log::info!("dock: grow end: cut short after {} frames in {:?}", G.frames, G.began.elapsed());
	}
	G.island.borrow_mut().set_hidden(false);
	let Hwnd = G.hwnd;
	drop(G);
	Cx.spawn(async move |Cx| {
		let Reopened = Cx.update(|Cx| grow_ref(Cx).is_some_and(|G| G.hwnd == Hwnd));
		if !Reopened {
			grow::clear_region(Hwnd);
			grow::set_frameless(Hwnd, false);
		}
	})
	.detach();
	nudge_views(Cx);

}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewFrame {
	pub content: f32,
	pub field_alpha: f32,
	pub grow: f32,
	pub wash: FRect,
	pub wash_radius: f32,
	pub wash_alpha: f32,
	pub plain: bool,
	pub extra_bottom: f32,
	pub area: FRect,
	pub line_y: Option<f32>,
	pub layout: Option<Layout>,
	pub moving: bool,
}

pub fn view_frame(Id: PanelId, Window: &mut Window, Cx: &mut App) -> Option<ViewFrame> {

	let Now = backdrop::now_ms();
	let G = grow_mut(Cx).filter(|G| G.id == Id)?;
	let F = G.frame(Now);
	let Resizing = G.resize.is_some();
	let Moving = G.run.moving(Now) || Resizing;
	if G.run.moving(Now) {
		G.frames += 1;
	}
	let Running = G.run.phase == Phase::Running;
	let Wash = G.run.wash(F.u, glass_running(G.hwnd));
	if Running && Wash.plain {
		G.plain_frames += 1;
	}
	if Running && !std::mem::replace(&mut G.asked, true) {
		Window.on_next_frame(move |_, Cx| {
			if let Some(G) = grow_mut(Cx).filter(|G| G.id == Id) {
				G.drawn = true;
				Cx.defer(nudge_views);
			}
		});
	}
	let Scale = G.scale.max(0.1);
	let Origin = (G.window.left as f32, G.window.top as f32);
	let Logical = |R: FRect| [(R[0] - Origin.0) / Scale, (R[1] - Origin.1) / Scale, R[2] / Scale, R[3] / Scale];
	let mut Area = [G.content.left as f32, G.content.top as f32, G.content.width() as f32, G.content.height() as f32];
	if Resizing {
		let To = G.spec.grown;
		let (DLeft, DTop, DRight) = (F.rect[0] - To.left as f32, F.rect[1] - To.top as f32, F.rect[0] + F.rect[2] - To.right as f32);
		if G.content.left == To.left {
			Area[0] += DLeft;
			Area[2] -= DLeft;
		}
		if G.content.right == To.right {
			Area[2] += DRight;
		}
		if G.content.top == To.top {
			Area[1] += DTop;
			Area[3] -= DTop;
		}
		Area[2] = Area[2].max(0.0);
		Area[3] = Area[3].max(0.0);
	}
	let Vf = ViewFrame {
		content: if Running { F.content } else { 0.0 },
		field_alpha: if Running { 1.0 } else { 0.0 },
		grow: if Running { F.u } else { 0.0 },
		wash: Logical(F.rect),
		wash_radius: F.radius / Scale,
		wash_alpha: Wash.alpha,
		plain: Wash.plain,
		extra_bottom: G.extra as f32 / Scale,
		area: Logical(Area),
		line_y: Some((G.spec.island.top - G.window.top) as f32 / Scale),
		layout: G.head,
		moving: Moving,
	};
	let Send = G.plan_send(&F);
	if let Some(Send) = Send {
		later(Cx, move || Send.run());
	}
	Some(Vf)

}

pub fn shape_for_attach(Id: PanelId, Cx: &App) -> Option<(FRect, f32)> {

	let G = grow_ref(Cx).filter(|G| G.id == Id)?;
	let F = G.frame(backdrop::now_ms());
	Some((G.in_window(&F), F.radius))

}

pub fn visible_rect(Cx: &App) -> Option<Rect> {

	let G = grow_ref(Cx)?;
	Some(screen_rect(G.frame(backdrop::now_ms()).rect))

}

pub fn extra_bottom(Cx: &App) -> f32 {
	grow_ref(Cx).map_or(0.0, |G| G.extra as f32 / G.scale.max(0.1))
}

pub fn head_layout(Cx: &App) -> Option<Layout> {
	grow_ref(Cx)?.head
}

pub fn field_in_row(Cx: &App) -> bool {
	grow_ref(Cx).is_some_and(|G| G.head.is_some())
}

pub fn own_row_given_up(Cx: &App) -> f32 {
	grow_ref(Cx).filter(|G| G.head.is_some()).map_or(0.0, |_| grow::OWN_ROW_H)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IslandFade {
	pub field_hidden: bool,
	pub weather: f32,
	pub moving: bool,
}

pub fn island_fade(Mon: host::MonId, kind: Kind, Cx: &App) -> Option<IslandFade> {

	let G = grow_ref(Cx)?;
	if G.cfg.kind != kind || G.mon != Mon || !G.stands_in(glass_running(G.hwnd)) {
		return None;
	}
	let FieldHidden = G.cfg.stays.field_is_the_panels();
	let Now = backdrop::now_ms();
	let Weather = if FieldHidden { super::grow_head::weather_alpha(G.frame(Now).u) } else { 1.0 };
	Some(IslandFade { field_hidden: FieldHidden, weather: Weather, moving: FieldHidden && G.run.moving(Now) })

}

#[cfg(test)]
mod tests {
	use super::{Cfg, Corner, Grow, IslandGlass, Instant, Kind, PanelId, Phase, Rc, RefCell, Rect, Run, Settings, Spec, Stays, cfg_corner, hit, panel_size, screen_rect};

	#[test]
	fn the_right_islands_panels_grow_out_of_it_the_tray_panel_too() {

		use super::stays_for;
		let Overflow = super::super::panel::OVERFLOW;
		assert_eq!(stays_for(Overflow, Kind::Right, true, true), Some(Stays::Row));
		assert_eq!(stays_for(PanelId("control-centre"), Kind::Right, true, true), Some(Stays::Row));
		assert_eq!(stays_for(PanelId::START, Kind::Left, true, true), Some(Stays::RowAndField));
		assert_eq!(stays_for(PanelId::START, Kind::Left, true, false), None, "Windows' own Start does not grow");
		assert_eq!(stays_for(PanelId("control-centre"), Kind::Right, false, true), None, "the setting is off");
		assert_eq!(stays_for(PanelId("anything"), Kind::Middle, true, true), None);

	}

	#[test]
	fn a_panel_is_anchored_by_its_islands_corner_and_only_the_start_panel_gives_up_a_row() {

		let Right = Cfg { kind: Kind::Right, stays: Stays::Row };
		let Left = Cfg { kind: Kind::Left, stays: Stays::RowAndField };
		assert_eq!(cfg_corner(Right), Corner::BottomRight);
		assert_eq!(cfg_corner(Left), Corner::BottomLeft);
		for Size in [(360.0, 480.0), (340.0, 520.0), (380.0, 300.0), (136.0, 64.0)] {
			assert_eq!(panel_size(Right, Size), Size, "the right island's panels keep the size they have");
		}

	}

	#[test]
	fn only_the_panel_with_a_header_gives_up_its_bottom_row() {

		let Start = Cfg { kind: Kind::Left, stays: Stays::RowAndField };
		assert_eq!(panel_size(Start, (642.0, 720.0)), (642.0, 655.0));
		assert_eq!(panel_size(Cfg { kind: Kind::Right, stays: Stays::Row }, (360.0, 500.0)), (360.0, 500.0));

	}

	fn a_growth() -> Grow {

		let Island = Rect::new(12, 1334, 342, 1382);
		let Panel = Rect::new(12, 606, 654, 1326);
		let Spec = Spec::new(Island, Panel, Corner::BottomLeft, 24.0, 8.0);
		let mut run = Run::new(true);
		run.start(0);
		Grow {
			id: PanelId::START,
			mon: crate::dock::host::MonId::HOME,
			cfg: Cfg { kind: Kind::Left, stays: Stays::RowAndField },
			spec: Spec,
			run,
			hwnd: 0,
			island: Rc::new(RefCell::new(IslandGlass::new())),
			dark: true,
			scale: 1.0,
			extra: 56,
			content: Panel,
			head: None,
			shown_at: Instant::now(),
			began: Instant::now(),
			frames: 0,
			plain_frames: 0,
			asked: false,
			drawn: false,
			sent: None,
			arm: None,
			deadline: None,
			window: Spec.grown,
			resize: None,
			resize_end: None,
		}

	}

	#[test]
	fn a_solid_island_keeps_its_ground_until_the_panel_has_drawn() {

		let mut G = a_growth();
		assert!(!G.stands_in(false), "the clock runs, the panel has drawn nothing yet");
		assert!(G.stands_in(true), "its glass is on the screen");
		G.drawn = true;
		assert!(G.stands_in(false));

	}

	#[test]
	fn a_frame_is_sent_once_and_the_region_follows_the_glass() {

		let mut G = a_growth();
		let First = G.plan_send(&G.frame(0)).expect("the first frame is sent");
		assert!(First.growing);
		assert_eq!(First.shape, [0.0, 728.0, 330.0, 48.0], "the island's rectangle in the grown window");
		assert!(hit::takes_pointer(&First.parts, 100, 750) && !hit::takes_pointer(&First.parts, 100, 700), "only the island's rectangle");
		assert!(G.plan_send(&G.frame(0)).is_none(), "the same frame again sends nothing");
		let Mid = G.plan_send(&G.frame(110)).expect("a bigger glass");
		assert!(Mid.growing && Mid.shape[3] > 48.0 && Mid.shape[3] < 776.0);
		assert!(hit::takes_pointer(&Mid.parts, 100, 700));
		G.run.begin_close(110);
		let Back = G.plan_send(&G.frame(150)).expect("a smaller glass");
		assert!(!Back.growing && Back.shape[3] < Mid.shape[3]);
		let mut H = a_growth();
		let Last = H.plan_send(&H.frame(220)).unwrap();
		assert_eq!(Last.shape, [0.0, 0.0, 642.0, 776.0]);
		assert!(H.plan_send(&H.frame(10_000)).is_none());
		let mut W = a_growth();
		W.run = Run::new(true);
		assert_eq!(W.frame(10_000), W.spec.at(0.0));
		let mut C = a_growth();
		C.run.begin_close(300);
		C.run.settle(1_000);
		assert_eq!(C.run.phase, Phase::Closed);
		assert_eq!(C.frame(10_000), C.spec.at(0.0));

	}

	#[test]
	fn the_setting_is_on_by_default_and_can_be_turned_off() {

		assert!(Settings::default().dock_start_grow, "on unless turned off");
		assert!(Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap().dock_start_grow);
		let On = Settings { dock_start_grow: false, ..Default::default() };
		let Back = Settings::parse_lenient_pub(&toml::to_string_pretty(&On).unwrap()).unwrap();
		assert!(!Back.dock_start_grow, "off survives a save and a load");
		assert!(Settings::parse_lenient_pub("dock_start_grow = 3\n").unwrap().dock_start_grow, "a wrong value falls back to the default");

	}

	#[test]
	fn a_rect_on_the_screen_is_rounded_out() {
		assert_eq!(screen_rect([10.4, 20.6, 100.0, 50.2]), Rect::new(10, 20, 111, 71));
	}
}

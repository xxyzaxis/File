use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures::StreamExt;
use fw_ui::{Icon, IconName as L};
use gpui::*;
use fw_ui::FluentBuilder as _;
use fw_win::dock::layout::{Rect, px as device_px};
use fw_win::dock::panel::{self as geo, CloseCause};
use fw_win::dock::tray_order::{self, Arrangement, Dest, Loaded, StableId, TrayOrder};
use fw_win::dock::tray_strip::{self as ts, ClickKind, DropTarget, Geometry, Layout, PointerButton, Press, Step, StripOutcome};
use fw_win::dock::tray_tip as rules;

use super::host::{self, Kind};
use super::look::{Env, Palette};
use super::right::RightIsland;
use super::tray_source::{self, IconKey, TrayClick, TrayIcon, TraySnapshot};

const POLL_EVERY: Duration = Duration::from_millis(16);
const KEY_WATCH_EVERY: Duration = Duration::from_millis(100);
const CLICK_SETTLE: Duration = Duration::from_millis(400);
const CHEVRON_KEY: IconKey = u64::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
	Strip(usize),
	Chevron,
	Overflow(usize),
}

#[derive(Clone, Debug)]
struct PressState {
	press: Press,
	source: Source,
	key: Option<IconKey>,
	id: Option<StableId>,
}

#[derive(Clone, Copy, Debug)]
struct Drag {
	key: IconKey,
	target: DropTarget,
}

#[derive(Clone, Copy, Debug)]
struct Keyboard {
	cursor: usize,
	on: Option<IconKey>,
	previous: isize,
	opened_at: Instant,
	been_front: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OrderLoad {
	NotYet,
	Reading,
	Done,
}

pub struct TrayState {
	right: WeakEntity<RightIsland>,
	snap: Option<TraySnapshot>,
	ids: Vec<StableId>,
	order: TrayOrder,
	order_path: Option<PathBuf>,
	order_load: OrderLoad,
	unreadable: bool,
	arr: Arrangement,
	lay: Layout,
	limit: f32,
	all_icons: bool,
	ovf: ts::OvfLimits,
	images: HashMap<IconKey, (u64, Arc<RenderImage>, Option<Arc<RenderImage>>)>,
	hover: Option<Source>,
	press: Option<PressState>,
	drag: Option<Drag>,
	kb: Option<Keyboard>,
	poll: Option<Task<()>>,
	kb_watch: Option<Task<()>>,
	_sub: Option<tray_source::Subscription>,
}

impl Global for TrayState {}

impl TrayState {
	fn icons(&self) -> &[TrayIcon] {
		self.snap.as_ref().map_or(&[], |S| &S.icons)
	}

	fn index_of(&self, Key: IconKey) -> Option<usize> {
		self.icons().iter().position(|I| I.key == Key)
	}

	fn icon_of(&self, Src: Source) -> Option<usize> {
		match Src {
			Source::Strip(J) => self.lay.visible.get(J).copied(),
			Source::Overflow(K) => self.lay.overflow.get(K).copied(),
			Source::Chevron => None,
		}
	}

	fn rearrange(&mut self) {

		self.arr = self.order.arrange(&self.ids);
		self.lay = ts::layout(&self.arr.all, &self.arr.hidden, self.limit);

	}

	fn limit_for(&self, WorkWidth: Option<f32>) -> f32 {
		if self.all_icons {
			ts::UNCAPPED
		} else {
			ts::strip_limit(WorkWidth.unwrap_or(1920.0))
		}
	}

	fn key_at_stop(&self, Stop: usize) -> Option<IconKey> {
		self.lay.visible.get(Stop).and_then(|&I| self.icons().get(I)).map(|I| I.key)
	}

	fn follow_ring(&mut self) {

		let Some(mut K) = self.kb else { return };
		let N = self.lay.visible.len();
		let Stops = ts::stops(N, self.lay.chevron);
		let Following = K.on.and_then(|Key| self.lay.visible.iter().position(|&I| self.icons().get(I).is_some_and(|Ic| Ic.key == Key)));
		K.cursor = match (K.on, Following) {
			(_, Some(J)) => J,
			(None, None) => N.min(Stops.saturating_sub(1)),
			(Some(_), None) => K.cursor.min(Stops.saturating_sub(1)),
		};
		K.on = self.key_at_stop(K.cursor);
		self.kb = Some(K);

	}

	#[must_use]
	fn set_snapshot(&mut self, Snap: Option<TraySnapshot>, WorkWidth: Option<f32>) -> Vec<Arc<RenderImage>> {

		self.limit = self.limit_for(WorkWidth);
		self.snap = Snap;
		self.ids = self.icons().iter().map(|I| I.id.clone()).collect();
		self.rearrange();
		let Old = std::mem::take(&mut self.images);
		let mut Images = HashMap::new();
		for icon in self.icons() {
			let Some(Pic) = &icon.picture else { continue };
			let Kept = Old.get(&icon.key).filter(|(G, _, _)| *G == icon.generation).cloned();
			if let Some(E) = Kept.or_else(|| to_image(Pic).map(|Img| {
				let Shadow = super::icon_shadow::of(&Img);
				(icon.generation, Img, Shadow)
			})) {
				Images.insert(icon.key, E);
			}
		}
		let Retired: Vec<Arc<RenderImage>> = Old.into_values().flat_map(|(_, A, S)| [Some(A), S]).flatten().filter(|A| !Images.values().any(|(_, B, S)| Arc::ptr_eq(A, B) || S.as_ref().is_some_and(|S| Arc::ptr_eq(A, S)))).collect();
		self.images = Images;
		if let Some(D) = self.drag
			&& self.index_of(D.key).is_none()
		{
			self.drag = None;
		}
		self.follow_ring();
		if self.snap.is_none() {
			self.kb = None;
			self.hover = None;
			SENT.with(|S| S.borrow_mut().forget());
		}
		Retired

	}

	fn move_icon(&mut self, icon: usize, dest: Dest, At: usize) -> bool {

		let Changed = self.order.reorder(&self.ids, icon, dest, At);
		if Changed {
			self.rearrange();
			self.follow_ring();
		}
		Changed

	}
}

fn to_image(Pic: &tray_source::Bitmap) -> Option<Arc<RenderImage>> {

	if !Pic.is_whole() {
		return None;
	}
	let Buf = image::RgbaImage::from_raw(Pic.width, Pic.height, ts::rgba_to_bgra(&Pic.rgba))?;
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

pub(super) fn retire(Images: Vec<Arc<RenderImage>>, Cx: &mut App) {

	if Images.is_empty() {
		return;
	}
	Cx.defer(move |Cx| {
		for Img in Images {
			Cx.drop_image(Img, None);
		}
	});

}

pub fn start(Right: Entity<RightIsland>, Cx: &mut App) {

	if !tray_source::available() || Cx.has_global::<TrayState>() {
		return;
	}
	ts::set_compact(Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_tray_compact));
	ts::set_two_rows(Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_tray_two_rows));
	let AllIcons = Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.dock_tray_all_icons);
	let Path = crate::settings::app_dir().map(|D| D.join(tray_order::FILE));
	let (Tx, mut Rx) = futures::channel::mpsc::unbounded::<()>();
	let Tx = Mutex::new(Tx);
	let Sub = tray_source::subscribe(move || {
		if let Ok(Tx) = Tx.lock() {
			let _ = Tx.unbounded_send(());
		}
	});
	Cx.set_global(TrayState {
		right: Right.downgrade(),
		snap: None,
		ids: Vec::new(),
		order: TrayOrder::new(),
		order_path: Path,
		order_load: OrderLoad::NotYet,
		unreadable: false,
		arr: Arrangement::default(),
		lay: Layout::default(),
		limit: if AllIcons { ts::UNCAPPED } else { ts::strip_limit(1920.0) },
		all_icons: AllIcons,
		ovf: ts::OvfLimits::for_work(1920.0, 1040.0),
		images: HashMap::new(),
		hover: None,
		press: None,
		drag: None,
		kb: None,
		poll: None,
		kb_watch: None,
		_sub: Sub,
	});
	let Island = Right.clone();
	Cx.observe_global::<TrayState>(move |Cx| {
		if host::dock_frame_visible_on(host::MonId::HOME, Cx) {
			Island.update(Cx, |_, Cx| Cx.notify());
		}
	})
	.detach();
	Cx.spawn(async move |Cx| {
		while Rx.next().await.is_some() {
			while Rx.try_recv().is_ok() {}
			Cx.update(refresh);
		}
	})
	.detach();
	refresh(Cx);
	if let Some(Ms) = tray_source::fake_focus_after_ms() {
		Cx.spawn(async move |Cx| {
			Cx.background_executor().timer(Duration::from_millis(Ms)).await;
			Cx.update(|Cx| {
				focus_strip(Cx);
			});
		})
		.detach();
	}

}

pub fn shutdown(Cx: &mut App) {
	if Cx.has_global::<TrayState>() {
		let St = Cx.remove_global::<TrayState>();
		let Pictures: Vec<Arc<RenderImage>> = St.images.into_values().flat_map(|(_, A, S)| [Some(A), S]).flatten().collect();
		retire(Pictures, Cx);
	}
}

pub fn apply_compact(On: bool, TwoRows: bool, Cx: &mut App) {

	let Changed = ts::set_compact(On) | ts::set_two_rows(TwoRows);
	if !Changed || !Cx.has_global::<TrayState>() {
		return;
	}
	Cx.global_mut::<TrayState>().rearrange();
	after_change(Cx);

}

pub fn apply_all_icons(On: bool, Cx: &mut App) {

	if !Cx.has_global::<TrayState>() {
		return;
	}
	let Size = host::side_size_on(host::MonId::HOME, Cx);
	let WorkWidth = host::home_work(Cx).map(|(Scale, Work)| Work.width() as f32 / (Scale * Size).max(0.01));
	let Changed = Cx.update_global::<TrayState, _>(|St, _| {
		if St.all_icons == On {
			false
		} else {
			St.all_icons = On;
			St.limit = St.limit_for(WorkWidth);
			St.rearrange();
			true
		}
	});
	if Changed {
		after_change(Cx);
	}

}

pub fn layout_changed(Cx: &mut App) {
	refresh(Cx);
}

fn refresh(Cx: &mut App) {

	if !Cx.has_global::<TrayState>() {
		return;
	}
	let Snap = tray_source::snapshot();
	let St = Cx.global::<TrayState>();
	match refresh_plan(Snap.is_some(), St.snap.is_some(), St.order_load) {
		RefreshPlan::Nothing => return,
		RefreshPlan::ReadOrder => return read_order(Cx),
		RefreshPlan::WaitForOrder => return,
		RefreshPlan::Apply => {}
	}
	let Size = host::side_size_on(host::MonId::HOME, Cx);
	let WorkWidth = host::home_work(Cx).map(|(Scale, Work)| Work.width() as f32 / (Scale * Size).max(0.01));
	let PanelLimits = host::home_work(Cx).map(|(Scale, Work)| ts::OvfLimits::for_work(Work.width() as f32 / Scale.max(0.01), Work.height() as f32 / Scale.max(0.01)));
	let Retired = Cx.update_global::<TrayState, _>(|St, _| {
		if let Some(L) = PanelLimits {
			St.ovf = L;
		}
		St.set_snapshot(Snap, WorkWidth)
	});
	retire(Retired, Cx);
	after_change(Cx);

}

fn after_change(Cx: &mut App) {

	let Some(St) = Cx.try_global::<TrayState>() else { return };
	let (Right, Extra, Gone) = (St.right.clone(), St.lay.extra_width(), St.snap.is_none());
	if let Some(R) = Right.upgrade() {
		R.update(Cx, |V, Cx| V.set_tray_extra(Extra, Cx));
	}
	if overflow_rect(Cx).is_some() {
		if Gone {
			super::panel::close(CloseCause::LayoutChanged, Cx);
		} else {
			super::panel::relayout_sized(super::panel::OVERFLOW, overflow_size(Cx), Cx);
		}
	}
	report_rects(Cx);
	let Hovered = Cx.try_global::<TrayState>().and_then(|S| S.hover);
	if let Some(Src) = Hovered {
		let Anchor = tip_anchor(Src, Cx);
		super::tray_tip::update(Anchor, Cx);
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefreshPlan {
	Nothing,
	ReadOrder,
	WaitForOrder,
	Apply,
}

fn refresh_plan(Now: bool, Before: bool, Order: OrderLoad) -> RefreshPlan {
	match (Now, Before, Order) {
		(false, false, _) => RefreshPlan::Nothing,
		(true, _, OrderLoad::NotYet) => RefreshPlan::ReadOrder,
		(true, _, OrderLoad::Reading) => RefreshPlan::WaitForOrder,
		_ => RefreshPlan::Apply,
	}
}

fn read_order(Cx: &mut App) {

	let Path = {
		let St = Cx.global_mut::<TrayState>();
		St.order_load = OrderLoad::Reading;
		St.order_path.clone()
	};
	Cx.spawn(async move |Cx| {
		let loaded = match Path {
			Some(Path) => Some(Cx.background_executor().spawn(async move { tray_order::load_checked(&Path) }).await),
			None => None,
		};
		Cx.update(|Cx| {
			if !Cx.has_global::<TrayState>() {
				return;
			}
			let St = Cx.global_mut::<TrayState>();
			match loaded {
				Some(Loaded::Found(O)) => St.order = O,
				Some(Loaded::Unreadable) => {
					log::warn!("tray: the order file cannot be read; it is set aside before anything is written");
					St.unreadable = true;
				}
				_ => {}
			}
			St.order_load = OrderLoad::Done;
			refresh(Cx);
		});
	})
	.detach();

}

fn glass_and_unit(Cx: &App) -> Option<(Rect, f32)> {
	Some((host::current_glass_rect_on(host::MonId::HOME, Kind::Right, Cx)?, host::side_unit_on(host::MonId::HOME, Cx)?))
}

pub fn shape(Cx: &App) -> Option<super::empty::TrayShape> {

	let St = Cx.try_global::<TrayState>()?;
	(St.snap.is_some() && (St.lay.chevron || !St.lay.visible.is_empty())).then_some(super::empty::TrayShape { visible: St.lay.visible.len(), chevron: St.lay.chevron })

}

pub fn overflow_rect(Cx: &App) -> Option<Rect> {
	super::panel::overflow_rect(Cx)
}

fn panel_limits(St: &TrayState, Cx: &App) -> ts::OvfLimits {

	let Island = glass_and_unit(Cx).zip(host::monitor_work(Cx)).map_or(0.0, |((Glass, _), (Scale, _))| Glass.width() as f32 / Scale.max(0.01));
	St.ovf.at_least(Island)

}

fn source_rect(Src: Source, Cx: &App) -> Option<Rect> {

	let St = Cx.try_global::<TrayState>()?;
	let (Glass, Unit) = glass_and_unit(Cx)?;
	let Edge = host::dock_edge(Cx);
	let Axes = |R| fw_win::dock::layout::edge_axes(R, Edge);
	let Glass = Axes(Glass);
	match Src {
		Source::Strip(J) => (J < St.lay.visible.len()).then(|| Axes(ts::cell_rect(Glass, Unit, J))),
		Source::Chevron => St.lay.chevron.then(|| Axes(ts::chevron_rect(Glass, Unit, St.lay.visible.len()))),
		Source::Overflow(K) => {
			let Scale = host::home_work(Cx)?.0;
			let Panel = overflow_rect(Cx)?;
			let N = St.lay.overflow.len();
			let Limits = panel_limits(St, Cx);
			(K < ts::ovf_grid(N, Limits).shown).then(|| {
				let [X, Y, W, H] = ts::ovf_cell_in(N, K, Limits);
				Rect::from_xywh(Panel.left + device_px(X, Scale), Panel.top + device_px(Y, Scale), device_px(W, Scale), device_px(H, Scale))
			})
		}
	}

}

#[derive(Default)]
struct RectMemo(Vec<(IconKey, Rect)>, Option<Option<Rect>>);

impl RectMemo {
	fn changed(&mut self, Rects: &[(IconKey, Rect)]) -> bool {

		if self.0 == Rects {
			return false;
		}
		self.0 = Rects.to_vec();
		true

	}

	fn fallback_changed(&mut self, rect: Option<Rect>) -> bool {

		if self.1 == Some(rect) {
			return false;
		}
		self.1 = Some(rect);
		true

	}

	fn forget(&mut self) {

		self.0.clear();
		self.1 = None;

	}
}

thread_local! {
	static SENT: RefCell<RectMemo> = RefCell::new(RectMemo::default());
}

pub fn report_rects(Cx: &App) {

	let Some(St) = Cx.try_global::<TrayState>() else { return };
	let Some(Snap) = &St.snap else { return };
	let Some((Glass, Unit)) = glass_and_unit(Cx) else { return };
	let Edge = host::dock_edge(Cx);
	let Axes = |R| fw_win::dock::layout::edge_axes(R, Edge);
	let Glass = Axes(Glass);
	let mut Rects: Vec<(IconKey, Rect)> = Vec::with_capacity(Snap.icons.len());
	for (J, &I) in St.lay.visible.iter().enumerate() {
		Rects.push((Snap.icons[I].key, Axes(ts::cell_rect(Glass, Unit, J))));
	}
	let Chevron = Axes(ts::chevron_rect(Glass, Unit, St.lay.visible.len()));
	for (K, &I) in St.lay.overflow.iter().enumerate() {
		let R = if overflow_rect(Cx).is_some() { source_rect(Source::Overflow(K), Cx).unwrap_or(Chevron) } else { Chevron };
		Rects.push((Snap.icons[I].key, R));
	}
	if SENT.with(|S| S.borrow_mut().fallback_changed(Some(Chevron))) {
		tray_source::report_fallback_rect(Some(Chevron));
	}
	if SENT.with(|S| S.borrow_mut().changed(&Rects)) {
		tray_source::report_icon_rects(&Rects);
	}

}

fn accent(Cx: &App) -> Hsla {
	gpui::rgb(Cx.try_global::<Env>().map_or(0x0078D4, |E| E.accent)).into()
}

fn with_alpha(mut c: Hsla, A: f32) -> Hsla {

	c.a = A;
	c

}

fn picture_of(St: &TrayState, I: usize, Size: f32, Scale: f32, Pal: Palette, Shadow: Option<f32>) -> AnyElement {

	let Some(icon) = St.icons().get(I) else { return div().size(px(Size)).into_any_element() };
	if let Some((_, Img, Under)) = St.images.get(&icon.key) {
		let Own = Img.size(0).width.0.max(0) as u32;
		let Side = px(ts::picture_size(Size, Own, Scale));
		let Picture = gpui::img(Img.clone()).size(Side);
		return match Under.clone().zip(Shadow) {
			Some((S, O)) => div().relative().size(Side).child(super::icon_shadow::layer(S, O)).child(Picture).into_any_element(),
			None => Picture.into_any_element(),
		};
	}
	div()
		.size(px(Size))
		.flex_shrink_0()
		.rounded(px(Size * 0.24))
		.bg(Pal.placeholder_fill().hsla())
		.flex()
		.items_center()
		.justify_center()
		.text_size(px(Size * 0.6))
		.child(super::plan::initial(&rules::clean(&icon.tip)))
		.into_any_element()

}

pub fn wire(Cell: Stateful<Div>, Src: Source) -> Stateful<Div> {
	Cell.on_hover(move |On: &bool, _, Cx| hover(Src, *On, Cx))
		.on_mouse_move(move |_: &MouseMoveEvent, _, Cx| hover_move(Src, Cx))
		.on_mouse_down(MouseButton::Left, move |E: &MouseDownEvent, _, Cx| press(Src, PointerButton::Left, E.click_count, Cx))
		.on_mouse_down(MouseButton::Right, move |E: &MouseDownEvent, _, Cx| {
			if Src == Source::Chevron || E.modifiers.shift {
				return;
			}
			press(Src, PointerButton::Right, E.click_count, Cx);
		})
		.on_mouse_down(MouseButton::Middle, move |E: &MouseDownEvent, _, Cx| press(Src, PointerButton::Middle, E.click_count, Cx))
}

pub fn strip_element(Pal: Palette, Cx: &App) -> Option<AnyElement> {

	let St = Cx.try_global::<TrayState>()?;
	if St.snap.is_none() || (St.lay.visible.is_empty() && !St.lay.chevron) {
		return None;
	}
	report_rects(Cx);
	let K = host::side_size_on(host::MonId::HOME, Cx);
	let Ring = accent(Cx);
	let (HoverBg, DropBg) = (Pal.hover_fill().hsla(), with_alpha(Ring, 0.35));
	let PressBg = Pal.press_plate().hsla();
	let Pressed = St.press.as_ref().filter(|P| !P.press.dragging).map(|P| P.source);
	let N = St.lay.visible.len();
	let Dragging = St.drag.as_ref().map(|D| D.key);
	let Target = St.drag.as_ref().map(|D| D.target);
	let Vertical = host::vertical(Cx);
	let Shadow = super::icon_shadow::opacity(Pal, Cx);
	let mut Row = div().id("tray-strip").relative().flex_shrink_0().when(!Vertical, |D| D.w(px(St.lay.block_width() * K)).h(px(ts::strip_h() * K))).when(Vertical, |D| D.h(px(St.lay.block_width() * K)).w(px(ts::strip_h() * K)));
	for (J, &I) in St.lay.visible.iter().enumerate() {
		let Key = St.icons()[I].key;
		let Hot = Dragging.is_none() && St.hover == Some(Source::Strip(J));
		let OnCursor = St.kb.as_ref().is_some_and(|K| K.cursor == J);
		let [Bx, By, Bw, Bh] = ts::cell_box(J);
		let Cell = div()
			.id(("tray-cell", J))
			.absolute()
			.when(!Vertical, |D| D.left(px(Bx * K)).top(px(By * K)).w(px(Bw * K)).h(px(Bh * K)))
			.when(Vertical, |D| D.top(px(Bx * K)).left(px(By * K)).h(px(Bw * K)).w(px(Bh * K)))
			.flex()
			.items_center()
			.justify_center()
			.rounded(px(6. * K))
			.border_2()
			.border_color(if OnCursor { Ring } else { transparent_black() })
			.cursor_pointer()
			.when(Hot, |D| D.bg(HoverBg))
			.when(Pressed == Some(Source::Strip(J)), |D| D.bg(PressBg))
			.when(Dragging == Some(Key), |D| D.opacity(0.35))
			.child(picture_of(St, I, ts::ICON * K, host::monitor_work(Cx).map_or(1.0, |(S, _)| S), Pal, Shadow));
		Row = Row.child(wire(Cell, Source::Strip(J)));
	}
	let FromPanel = Dragging.and_then(|Key| St.index_of(Key)).is_some_and(|I| St.lay.overflow.contains(&I));
	let Mark = match Target {
		Some(DropTarget::Strip(At)) => Some(At),
		Some(DropTarget::Island) if FromPanel => Some(N),
		_ => None,
	};
	if let Some(DropAt) = Mark {
		let [Bx, By, Bw, Bh] = if DropAt < N { ts::cell_box(DropAt) } else { N.checked_sub(1).map(ts::cell_box).map_or([0.0, 0.0, 0.0, ts::CELL], |B| [B[0] + B[2], B[1], 0.0, B[3]]) };
		let _ = Bw;
		Row = Row.child(div().absolute().when(!Vertical, |D| D.left(px(Bx * K - 1.0)).top(px((By + 2.) * K)).w(px(2.)).h(px((Bh - 4.) * K))).when(Vertical, |D| D.top(px(Bx * K - 1.0)).left(px((By + 2.) * K)).h(px(2.)).w(px((Bh - 4.) * K))).rounded_full().bg(Ring));
	}
	if St.lay.chevron {
		let ChevronHot = (Dragging.is_none() && St.hover == Some(Source::Chevron)) || Target == Some(DropTarget::Chevron);
		let ChevronCursor = St.kb.as_ref().is_some_and(|K| K.cursor == N);
		let Chevron = div()
			.id("tray-chevron")
			.absolute()
			.when(!Vertical, |D| D.left(px(ts::chevron_x(N) * K)).top(px((ts::strip_h() - ts::CELL) / 2.0 * K)).w(px(ts::CHEVRON_W * K)).h(px(ts::CELL * K)))
			.when(Vertical, |D| D.top(px(ts::chevron_x(N) * K)).left(px((ts::strip_h() - ts::CELL) / 2.0 * K)).h(px(ts::CHEVRON_W * K)).w(px(ts::CELL * K)))
			.flex()
			.items_center()
			.justify_center()
			.rounded(px(6. * K))
			.border_2()
			.border_color(if ChevronCursor { Ring } else { transparent_black() })
			.cursor_pointer()
			.when(ChevronHot, |D| D.bg(if Target == Some(DropTarget::Chevron) { DropBg } else { HoverBg }))
			.when(Pressed == Some(Source::Chevron), |D| D.bg(PressBg))
			.child(Icon::new(L::ChevronUp).size(px(14. * K)).text_color(Pal.text_secondary().hsla()));
		Row = Row.child(wire(Chevron, Source::Chevron));
	}
	Some(
		div()
			.flex()
			.when(!Vertical, |D| D.flex_row()).when(Vertical, |D| D.flex_col())
			.items_center()
			.flex_shrink_0()
			.child(Row)
			.child(div().when(!Vertical, |D| D.mx(px(ts::SEP_GAP * K)).w(px(ts::SEP_W * K)).h(px(super::plan::RIGHT_SEP_HEIGHT * K))).when(Vertical, |D| D.my(px(ts::SEP_GAP * K)).h(px(ts::SEP_W * K)).w(px(super::plan::RIGHT_SEP_HEIGHT * K))).bg(Pal.separator().hsla()))
			.into_any_element(),
	)

}

pub struct OverflowData {
	pub count: usize,
	pub total: usize,
	pub limits: ts::OvfLimits,
	pub dragged: Option<usize>,
	pub drop_into: bool,
	pub drop_gap: Option<usize>,
	pub hover: Option<usize>,
	pub pressed: Option<usize>,
}

pub fn overflow_data(Cx: &App) -> OverflowData {

	let Some(St) = Cx.try_global::<TrayState>() else {
		return OverflowData { count: 0, total: 0, limits: ts::OvfLimits::UNBOUNDED, dragged: None, drop_into: false, drop_gap: None, hover: None, pressed: None };
	};
	let Dragged = St.drag.as_ref().and_then(|D| St.index_of(D.key)).and_then(|I| St.lay.overflow.iter().position(|&O| O == I));
	let Hover = match St.hover {
		Some(Source::Overflow(K)) if St.drag.is_none() => Some(K),
		_ => None,
	};
	let Pressed = match St.press.as_ref().filter(|P| !P.press.dragging).map(|P| P.source) {
		Some(Source::Overflow(K)) => Some(K),
		_ => None,
	};
	let Total = St.lay.overflow.len();
	let Limits = panel_limits(St, Cx);
	let DropGap = match St.drag.as_ref().map(|D| D.target) {
		Some(DropTarget::OverflowAt(Gap)) => match Dragged {
			Some(Src) if Gap == Src || Gap == Src + 1 => None,
			_ => Some(Gap),
		},
		_ => None,
	};
	OverflowData {
		count: ts::ovf_grid(Total, Limits).shown,
		total: Total,
		limits: Limits,
		dragged: Dragged,
		drop_into: Dragged.is_none() && St.drag.as_ref().is_some_and(|D| matches!(D.target, DropTarget::Overflow | DropTarget::OverflowAt(_))),
		drop_gap: DropGap,
		hover: Hover,
		pressed: Pressed,
	}

}

pub fn empty_panel() -> ts::EmptyPanel {
	ts::ovf_empty(crate::t!("Gizli simge yok"), crate::t!("Gizlemek için simgeleri buraya sürükleyin"))
}

pub fn overflow_size(Cx: &App) -> (f32, f32) {

	let D = overflow_data(Cx);
	if D.total == 0 {
		let (W, H) = empty_panel().size;
		(W.max(D.limits.min_w), H)
	} else {
		ts::ovf_size_in(D.total, D.limits)
	}

}

pub fn overflow_picture(K: usize, Size: f32, Pal: Palette, Cx: &App) -> AnyElement {
	match Cx.try_global::<TrayState>().and_then(|St| St.lay.overflow.get(K).map(|&I| (St, I))) {
		Some((St, I)) => picture_of(St, I, Size, host::monitor_work(Cx).map_or(1.0, |(S, _)| S), Pal, super::icon_shadow::opacity(Pal, Cx)),
		None => div().size(px(Size)).into_any_element(),
	}
}

pub fn overflow_cols(Cx: &App) -> usize {
	Cx.try_global::<TrayState>().map_or(0, |St| ts::ovf_grid(St.lay.overflow.len(), panel_limits(St, Cx)).cols)
}

pub fn overflow_key(K: usize, Cx: &App) -> Option<IconKey> {

	let St = Cx.try_global::<TrayState>()?;
	St.icons().get(St.icon_of(Source::Overflow(K))?).map(|I| I.key)

}

pub fn overflow_position(Key: IconKey, Cx: &App) -> Option<usize> {

	let St = Cx.try_global::<TrayState>()?;
	St.lay.overflow.iter().position(|&I| St.icons().get(I).is_some_and(|Ic| Ic.key == Key))

}

pub fn overflow_key_click(Key: IconKey, kind: ClickKind, Cx: &mut App) {

	if let Some(K) = overflow_position(Key, Cx)
		&& let Some(rect) = source_rect(Source::Overflow(K), Cx)
		&& let Some(icon) = Cx.try_global::<TrayState>().and_then(|St| St.icon_of(Source::Overflow(K)))
	{
		deliver(icon, kind, (rect.left, rect.top), Cx);
	}
	super::panel::close(CloseCause::Chosen, Cx);

}

pub fn island_glass(Cx: &App) -> Option<std::rc::Rc<RefCell<super::backdrop::IslandGlass>>> {

	let Right = Cx.try_global::<TrayState>().and_then(|St| St.right.upgrade()).or_else(|| host::right_island_on(host::MonId::HOME, Cx))?;
	Some(Right.read(Cx).island_glass())

}

pub fn hover(Src: Source, On: bool, Cx: &mut App) {

	let Some(St) = Cx.try_global::<TrayState>() else { return };
	let (Current, Pressed) = (St.hover, St.press.is_some());
	if On {
		if Current != Some(Src) {
			if let Some(Old) = Current {
				tell_hover(Old, ClickKind::HoverOut, Cx);
			}
			Cx.update_global::<TrayState, _>(|S, _| S.hover = Some(Src));
			if !Pressed {
				tell_hover(Src, ClickKind::HoverIn, Cx);
			}
		}
		let Anchor = tip_anchor(Src, Cx);
		super::tray_tip::hover(Anchor, Cx);
	} else if Current == Some(Src) {
		tell_hover(Src, ClickKind::HoverOut, Cx);
		Cx.update_global::<TrayState, _>(|S, _| S.hover = None);
		Cx.defer(|Cx| {
			if Cx.try_global::<TrayState>().is_some_and(|S| S.hover.is_none()) {
				super::tray_tip::hover(None, Cx);
			}
		});
	}

}

pub fn hover_move(Src: Source, Cx: &mut App) {

	let Some(St) = Cx.try_global::<TrayState>() else { return };
	if St.hover == Some(Src) && St.press.is_none() {
		tell_hover(Src, ClickKind::HoverMove, Cx);
	}

}

fn tell_hover(Src: Source, kind: ClickKind, Cx: &App) {

	let Some(icon) = Cx.try_global::<TrayState>().and_then(|St| St.icon_of(Src)) else { return };
	let At = geo::cursor().or_else(|| source_rect(Src, Cx).map(|R| (R.left, R.top))).unwrap_or((0, 0));
	deliver(icon, kind, At, Cx);

}

fn tip_anchor(Src: Source, Cx: &App) -> Option<super::tray_tip::Anchor> {

	let St = Cx.try_global::<TrayState>()?;
	let rect = source_rect(Src, Cx)?;
	let (Key, Text) = match Src {
		Source::Chevron => (CHEVRON_KEY, crate::t!("Gizli simgeleri göster").to_string()),
		_ => {
			let icon = St.icons().get(St.icon_of(Src)?)?;
			(icon.key, rules::clean(&icon.tip))
		}
	};
	let ClearTop = match Src {
		Source::Overflow(_) => rect.top,
		_ => glass_and_unit(Cx).map_or(rect.top, |(Glass, _)| Glass.top.min(rect.top)),
	};
	(!Text.is_empty()).then_some(super::tray_tip::Anchor { key: Key, text: Text, rect, clear_top: ClearTop })

}

pub fn press(Src: Source, Button: PointerButton, Count: usize, Cx: &mut App) {

	let Some(At) = geo::cursor() else { return };
	let Some(St) = Cx.try_global::<TrayState>() else { return };
	if St.press.is_some() {
		return;
	}
	let (Key, Id) = match Src {
		Source::Chevron => (None, None),
		_ => match St.icon_of(Src).and_then(|I| St.icons().get(I)) {
			Some(icon) => (Some(icon.key), Some(icon.id.clone())),
			None => return,
		},
	};
	super::tray_tip::press(Cx);
	Cx.global_mut::<TrayState>().press = Some(PressState { press: Press { button: Button, count: Count, at: At, dragging: false }, source: Src, key: Key, id: Id });
	let Task = Cx.spawn(async move |Cx| {
		loop {
			Cx.background_executor().timer(POLL_EVERY).await;
			if !Cx.update(poll_once) {
				break;
			}
		}
	});
	Cx.global_mut::<TrayState>().poll = Some(Task);

}

fn poll_once(Cx: &mut App) -> bool {

	let Some(St) = Cx.try_global::<TrayState>() else { return false };
	let Some(mut Ps) = St.press.clone() else { return false };
	let Scale = host::home_work(Cx).map_or(1.0, |(S, _)| S);
	let Cursor = geo::cursor().unwrap_or(Ps.press.at);
	let Down = geo::any_button_down();

	let Some(Key) = Ps.key else {
		if Down {
			return true;
		}
		let Inside = source_rect(Source::Chevron, Cx).is_some_and(|R| R.contains(Cursor.0, Cursor.1));
		end_press(Cx);
		if Inside && Ps.press.button == PointerButton::Left {
			super::panel::toggle_overflow(Cx);
		}
		return false;
	};

	match ts::step(&mut Ps.press, Cursor, Down, Scale) {
		Step::Idle => {
			Cx.global_mut::<TrayState>().press = Some(Ps);
			true
		}
		Step::DragBegan => {
			Cx.update_global::<TrayState, _>(|S, _| {
				S.press = Some(Ps);
				S.drag = Some(Drag { key: Key, target: DropTarget::Nowhere });
			});
			super::tray_tip::block(true, Cx);
			true
		}
		Step::DragMove => {
			Cx.global_mut::<TrayState>().press = Some(Ps);
			if let Some(Target) = drop_target_at(Cursor, Cx)
				&& Cx.try_global::<TrayState>().and_then(|S| S.drag).is_some_and(|D| D.target != Target)
			{
				Cx.update_global::<TrayState, _>(|S, _| {
					if let Some(D) = &mut S.drag {
						D.target = Target;
					}
				});
			}
			true
		}
		Step::Released { dragged: Dragged } => {
			end_press(Cx);
			if Dragged {
				if let Some(Target) = drop_target_at(Cursor, Cx) {
					drop_icon(Key, Target, Cx);
				}
			} else {
				finish_click(&Ps, Cursor, Cx);
			}
			false
		}
	}

}

fn end_press(Cx: &mut App) {

	Cx.update_global::<TrayState, _>(|S, _| {
		S.press = None;
		S.drag = None;
		S.poll = None;
	});
	sync_tip_block(Cx);

}

fn sync_tip_block(Cx: &mut App) {

	let On = Cx.try_global::<TrayState>().is_some_and(|S| S.drag.is_some() || S.kb.is_some());
	super::tray_tip::block(On, Cx);

}

fn drop_target_at(Cursor: (i32, i32), Cx: &App) -> Option<DropTarget> {

	let St = Cx.try_global::<TrayState>()?;
	let (Glass, Unit) = glass_and_unit(Cx)?;
	if let Some(Ovf) = overflow_rect(Cx)
		&& Ovf.contains(Cursor.0, Cursor.1)
	{
		return Some(DropTarget::OverflowAt(ts::ovf_drop_slot(Ovf, Unit, St.lay.overflow.len(), panel_limits(St, Cx), Cursor)));
	}
	let Edge = host::dock_edge(Cx);
	if Edge == fw_win::dock::layout::DockEdge::Right {
		return Some(ts::drop_target(&Geometry { glass: fw_win::dock::layout::edge_axes(Glass, Edge), scale: Unit, visible: St.lay.visible.len(), chevron: St.lay.chevron, overflow: None }, (Cursor.1, Cursor.0)));
	}
	Some(ts::drop_target(&Geometry { glass: Glass, scale: Unit, visible: St.lay.visible.len(), chevron: St.lay.chevron, overflow: None }, Cursor))

}

fn drop_icon(Key: IconKey, Target: DropTarget, Cx: &mut App) {

	let Some(St) = Cx.try_global::<TrayState>() else { return };
	let Some(icon) = St.index_of(Key) else { return };
	let Some((dest, At)) = ts::drop_move_in(&St.lay.visible, &St.lay.overflow, icon, Target, ts::capacity(St.limit)) else { return };
	let Changed = Cx.update_global::<TrayState, _>(|S, _| S.move_icon(icon, dest, At));
	if Changed {
		save_order(Cx);
		after_change(Cx);
	}

}

fn finish_click(Ps: &PressState, Cursor: (i32, i32), Cx: &mut App) {

	let Some(icon) = Ps.key.and_then(|K| Cx.try_global::<TrayState>().and_then(|S| S.index_of(K))) else { return };
	if Cx.try_global::<TrayState>().and_then(|S| S.icons().get(icon)).map(|I| &I.id) != Ps.id.as_ref() {
		return;
	}
	if !source_rect(Ps.source, Cx).is_some_and(|R| R.contains(Cursor.0, Cursor.1)) {
		return;
	}
	let kind = ts::pointer_click(Ps.press.button, Ps.press.count);
	deliver(icon, kind, Cursor, Cx);
	if matches!(Ps.source, Source::Overflow(_)) {
		if ts::asks_for_menu(kind) {
			super::panel::hold_for_menu(Cx);
		} else if ts::keeps_panel_open(kind) {
			super::panel::hold_for_left_click(Cx);
		} else {
			super::panel::close(CloseCause::Chosen, Cx);
		}
	}

}

fn deliver(icon: usize, kind: ClickKind, At: (i32, i32), Cx: &App) {

	let Some((Key, Id)) = Cx.try_global::<TrayState>().and_then(|S| S.icons().get(icon)).map(|I| (I.key, I.id.clone())) else { return };
	if !tray_source::deliver_click(Key, TrayClick { kind, at: At, id: Id }) {
		log::debug!("tray: a click on an icon that is not there any more");
	}

}

static NEXT_WRITE: AtomicU64 = AtomicU64::new(1);
static LAST_WRITE: Mutex<u64> = Mutex::new(0);

fn save_order(Cx: &mut App) {

	let Some(St) = Cx.try_global::<TrayState>() else { return };
	let (Order, Path, Aside) = (St.order.clone(), St.order_path.clone(), St.unreadable);
	let Some(Path) = Path else { return };
	Cx.global_mut::<TrayState>().unreadable = false;
	let Seq = NEXT_WRITE.fetch_add(1, Ordering::SeqCst);
	Cx.background_executor()
		.spawn(async move {
			let mut Last = LAST_WRITE.lock().unwrap_or_else(|P| P.into_inner());
			if Seq < *Last {
				return;
			}
			if Aside && Path.exists() && let Err(E) = tray_order::set_aside(&Path) {
				log::warn!("tray: the unreadable order file could not be set aside, nothing is written: {E}");
				return;
			}
			match tray_order::save(&Path, &Order) {
				Ok(()) => *Last = Seq,
				Err(E) => log::warn!("tray: the order file could not be written: {E}"),
			}
		})
		.detach();

}

pub fn focus_strip(Cx: &mut App) -> bool {

	let Some(St) = Cx.try_global::<TrayState>() else { return false };
	if (St.lay.visible.is_empty() && !St.lay.chevron) || St.kb.is_some() || host::is_fullscreen(Cx) {
		return false;
	}
	let Some((Handle, Hwnd)) = host::home_island_window(Kind::Right, Cx) else { return false };
	let Some(Right) = St.right.upgrade() else { return false };
	let Some(Focus) = Right.read(Cx).focus_handle() else { return false };
	let Previous = fw_win::dock::foreground_root();
	let First = St.key_at_stop(0);
	Cx.update_global::<TrayState, _>(|S, _| {
		S.kb = Some(Keyboard { cursor: 0, on: First, previous: if Previous == Hwnd { 0 } else { Previous }, opened_at: Instant::now(), been_front: false });
	});
	sync_tip_block(Cx);
	Cx.spawn(async move |Cx| {
		let Got = ts::take_keyboard(Hwnd);
		Cx.update(|Cx| {
			if Got {
				let _ = Handle.update(Cx, |_, Window, Cx| Window.focus(&Focus, Cx));
			}
			log::info!("tray: the keyboard is in the strip ({})", if Got { "the island has the foreground" } else { "Windows refused the foreground; it is given up after a moment" });
			let Task = Cx.spawn(async move |Cx| {
				loop {
					Cx.background_executor().timer(KEY_WATCH_EVERY).await;
					if !Cx.update(|Cx| key_look(Hwnd, Cx)) {
						break;
					}
				}
			});
			if let Some(S) = Cx.try_global::<TrayState>().filter(|S| S.kb.is_some()) {
				let _ = S;
				Cx.global_mut::<TrayState>().kb_watch = Some(Task);
			}
		});
	})
	.detach();
	true

}

fn key_look(Hwnd: isize, Cx: &mut App) -> bool {

	let Some(St) = Cx.try_global::<TrayState>() else { return false };
	let Some(Kb) = St.kb else { return false };
	let Fg = fw_win::dock::foreground_root();
	let Front = Fg == Hwnd;
	if Front && !Kb.been_front {
		Cx.global_mut::<TrayState>().kb = Some(Keyboard { been_front: true, ..Kb });
	}
	if geo::lost_foreground(Hwnd, Fg, Kb.been_front || Front, Kb.opened_at.elapsed().as_millis() as u64) || host::is_fullscreen(Cx) {
		leave_keyboard(GiveBack::No, Cx);
		return false;
	}
	true

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GiveBack {
	Now,
	AfterClick,
	No,
}

fn leave_keyboard(Back: GiveBack, Cx: &mut App) {

	let Some(St) = Cx.try_global::<TrayState>() else { return };
	let Some(Kb) = St.kb else { return };
	Cx.update_global::<TrayState, _>(|S, _| {
		S.kb = None;
		S.kb_watch = None;
	});
	sync_tip_block(Cx);
	let Hwnd = host::home_island_window(Kind::Right, Cx).map_or(0, |(_, H)| H);
	if Back != GiveBack::No && Kb.previous != 0 {
		Cx.spawn(async move |Cx| {
			if Back == GiveBack::AfterClick {
				Cx.background_executor().timer(CLICK_SETTLE).await;
			}
			let Fg = fw_win::dock::foreground_root();
			if let Some(Target) = geo::restore_to(Kb.previous, Fg, Hwnd, geo::exists(Kb.previous)) {
				geo::give_back(Target);
			}
		})
		.detach();
	}

}

pub fn key_down(Ev: &KeyDownEvent, Cx: &mut App) -> bool {

	let Some(St) = Cx.try_global::<TrayState>() else { return false };
	let Some(Kb) = St.kb else { return false };
	let M = Ev.keystroke.modifiers;
	let Some(Key) = ts::nav_key(&Ev.keystroke.key, M.shift, M.control, M.alt) else { return false };
	let (Visible, Chevron) = (St.lay.visible.len(), St.lay.chevron);
	match ts::strip_nav(Key, Kb.cursor, Visible, Chevron) {
		StripOutcome::Stay => {}
		StripOutcome::Moved(c) => Cx.update_global::<TrayState, _>(|S, _| {
			let On = S.key_at_stop(c);
			if let Some(K) = &mut S.kb {
				K.cursor = c;
				K.on = On;
			}
		}),
		StripOutcome::Click(kind, _) => {
			let Target = Kb.on.and_then(|Key| {
				let St = Cx.try_global::<TrayState>()?;
				let J = St.lay.visible.iter().position(|&I| St.icons().get(I).is_some_and(|Ic| Ic.key == Key))?;
				Some((St.lay.visible[J], J))
			});
			if let Some((icon, J)) = Target
				&& let Some(rect) = source_rect(Source::Strip(J), Cx)
			{
				deliver(icon, kind, (rect.left, rect.top), Cx);
			}
			leave_keyboard(GiveBack::AfterClick, Cx);
		}
		StripOutcome::ToggleOverflow => {
			super::panel::toggle_overflow_from_keyboard(Kb.previous, Cx);
			leave_keyboard(GiveBack::No, Cx);
		}
		StripOutcome::Leave => leave_keyboard(GiveBack::Now, Cx),
	}
	true

}

#[cfg(test)]
mod tests {
	use super::{Arrangement, Arc, Dest, DropTarget, Drag, HashMap, IconKey, Instant, Keyboard, Layout, Mutex, Source, StableId, TrayOrder, TrayState, WeakEntity, rules, to_image, tray_source, ts};

	#[test]
	fn with_no_host_a_refresh_does_nothing_and_the_order_file_is_read_only_when_the_first_snapshot_comes() {

		use super::{OrderLoad::*, RefreshPlan::*, refresh_plan};
		for O in [NotYet, Reading, Done] {
			assert_eq!(refresh_plan(false, false, O), Nothing);
		}
		assert_eq!(refresh_plan(true, false, NotYet), ReadOrder);
		assert_eq!(refresh_plan(true, false, Reading), WaitForOrder);
		assert_eq!(refresh_plan(true, false, Done), Apply);
		assert_eq!(refresh_plan(true, true, Done), Apply);
		assert_eq!(refresh_plan(false, true, Done), Apply);

	}

	#[test]
	fn the_strips_padding_is_the_islands() {

		assert_eq!(ts::SIDE_PAD, super::super::plan::SIDE_PAD);
		assert_eq!(ts::SEP_GAP, super::super::plan::RIGHT_SEP_GAP);
		assert_eq!(ts::SEP_W, fw_win::dock::layout::SEPARATOR_WIDTH);

	}

	#[test]
	fn a_picture_of_the_wrong_size_is_not_converted() {

		let Good = tray_source::Bitmap { width: 2, height: 1, rgba: vec![1, 2, 3, 4, 5, 6, 7, 8] };
		assert!(to_image(&Good).is_some());
		let Bad = tray_source::Bitmap { width: 2, height: 2, rgba: vec![0; 7] };
		assert!(to_image(&Bad).is_none());
		let Empty = tray_source::Bitmap { width: 0, height: 0, rgba: vec![] };
		assert!(to_image(&Empty).is_none());

	}

	fn state(Limit: f32) -> TrayState {
		TrayState {
			right: WeakEntity::new_invalid(),
			snap: None,
			ids: Vec::new(),
			order: TrayOrder::new(),
			order_path: None,
			order_load: super::OrderLoad::Done,
			unreadable: false,
			arr: Arrangement::default(),
			lay: Layout::default(),
			limit: Limit,
			all_icons: false,
			ovf: ts::OvfLimits::for_work(2560.0, 1392.0),
			images: HashMap::new(),
			hover: None,
			press: None,
			drag: None,
			kb: None,
			poll: None,
			kb_watch: None,
			_sub: None,
		}
	}

	fn loaded(WorkWidth: f32) -> TrayState {

		let mut St = state(0.0);
		let Snap = tray_source::test_snapshot(0);
		let Ids: Vec<StableId> = Snap.icons.iter().map(|I| I.id.clone()).collect();
		for I in 0..Ids.len() {
			St.order.reorder(&Ids, I, Dest::Strip, I);
		}
		let _ = St.set_snapshot(Some(Snap), Some(WorkWidth));
		St

	}

	#[test]
	fn with_nothing_placed_by_the_user_every_icon_waits_in_the_panel_and_the_chevron_is_there() {

		let mut St = state(0.0);
		let _ = St.set_snapshot(Some(tray_source::test_snapshot(0)), Some(2560.0));
		assert!(St.lay.visible.is_empty(), "as on Windows: only what the user drags to the strip is on it");
		let Sorted = |V: &[usize]| {
			let mut V = V.to_vec();
			V.sort_unstable();
			V
		};
		assert_eq!(Sorted(&St.lay.overflow), vec![0, 1, 2, 3, 4, 5]);
		assert!(St.lay.chevron);
		assert_eq!(St.lay.extra_width(), 24.0 + 17.0, "just the chevron and the separator");
		let (dest, At) = ts::drop_move(&St.lay.visible, 1, true, DropTarget::Strip(0), 9).unwrap();
		assert!(St.move_icon(1, dest, At));
		assert_eq!(St.lay.visible, vec![1]);
		assert_eq!(Sorted(&St.lay.overflow), vec![0, 2, 3, 4, 5]);
		let mut Snap = tray_source::test_snapshot(0);
		let mut Extra = Snap.icons[0].clone();
		Extra.key = 900;
		Extra.id = StableId::from_program(r"C:\Fake\Yeni.exe", 9);
		Snap.icons.push(Extra);
		let _ = St.set_snapshot(Some(Snap), Some(2560.0));
		assert_eq!(St.lay.visible, vec![1]);
		assert_eq!(St.lay.overflow.len(), 6);

	}

	#[test]
	fn the_chevron_goes_when_every_icon_is_on_the_strip_and_nothing_waits() {

		let St = loaded(2560.0);
		assert!(St.lay.overflow.is_empty() && !St.lay.chevron, "the panel holds nothing: there is no chevron");
		assert_eq!(super::ts::ovf_grid(0, St.ovf).shown, 0);

	}

	#[test]
	fn the_panels_size_follows_its_icons_and_its_text() {

		let mut St = loaded(2560.0);
		let E = super::empty_panel();
		assert_eq!(E.size.0, ts::OVF_EMPTY_W);
		assert!(E.size.1 > ts::OVF_EMPTY_H, "a title and a hint of at least one line each");
		let mut Counts = Vec::new();
		for N in [1usize, 9, 30] {
			let mut Snap = tray_source::test_snapshot(0);
			let Template = Snap.icons[0].clone();
			Snap.icons.clear();
			for I in 0..N {
				let mut Ic = Template.clone();
				Ic.key = 1000 + I as u64;
				Ic.id = StableId::from_program(r"C:\Fake\Many.exe", I as u32);
				Snap.icons.push(Ic);
			}
			let _ = St.set_snapshot(Some(Snap), Some(2560.0));
			assert_eq!(St.lay.overflow.len(), N, "none of them was placed on the strip");
			let (Cols, Rows) = (ts::ovf_grid(N, St.ovf).cols, ts::ovf_grid(N, St.ovf).rows);
			let (W, H) = ts::ovf_size_in(N, St.ovf);
			assert!(W <= St.ovf.max_w && H <= St.ovf.max_h);
			Counts.push((N, Cols, Rows));
		}
		assert_eq!(Counts, vec![(1, 1, 1), (9, 5, 2), (30, 6, 5)]);

	}

	#[test]
	fn six_icons_fit_the_strip_and_each_has_a_picture() {

		let St = loaded(2560.0);
		assert_eq!(St.lay.visible, vec![0, 1, 2, 3, 4, 5]);
		assert!(St.lay.overflow.is_empty());
		assert!(!St.lay.chevron, "the panel holds nothing: there is no chevron");
		assert_eq!(St.images.len(), 6);
		assert_eq!(St.lay.extra_width(), 6.0 * 24.0 + 17.0);

	}

	#[test]
	fn on_a_narrow_screen_the_last_icons_go_to_the_overflow() {

		let St = loaded(480.0);
		assert_eq!(St.lay.visible, vec![0, 1, 2, 3]);
		assert_eq!(St.lay.overflow, vec![4, 5]);
		let mut St = St;
		let _ = St.set_snapshot(Some(tray_source::test_snapshot(0)), Some(2560.0));
		assert_eq!(St.lay.visible.len(), 6);

	}

	#[test]
	fn with_every_icon_shown_the_narrow_screen_holds_them_all_and_the_wide_one_too() {

		let mut St = loaded(480.0);
		assert_eq!((St.lay.visible.len(), St.lay.overflow.len()), (4, 2), "as before: the cap holds four");
		St.all_icons = true;
		St.limit = St.limit_for(None);
		St.rearrange();
		assert_eq!(St.lay.visible, vec![0, 1, 2, 3, 4, 5]);
		assert!(St.lay.overflow.is_empty());
		assert!(!St.lay.chevron, "nothing waits in the panel: there is no chevron");
		assert_eq!(St.lay.extra_width(), 6.0 * 24.0 + 17.0, "the island grows by the whole strip");
		St.all_icons = false;
		St.limit = St.limit_for(Some(480.0));
		St.rearrange();
		assert_eq!(St.lay.visible, vec![0, 1, 2, 3]);
		assert_eq!(St.lay.overflow, vec![4, 5]);

	}

	#[test]
	fn a_picture_is_made_again_only_when_its_generation_moves() {

		let mut St = loaded(2560.0);
		let First = St.images[&101].1.clone();
		let Other = St.images[&102].1.clone();
		let _ = St.set_snapshot(Some(tray_source::test_snapshot(0)), Some(2560.0));
		assert!(Arc::ptr_eq(&First, &St.images[&101].1), "the same generation: the same picture");
		let Retired = St.set_snapshot(Some(tray_source::test_snapshot(1)), Some(2560.0));
		assert!(!Arc::ptr_eq(&First, &St.images[&101].1), "the mail icon changed: a new picture");
		assert_eq!(Retired.len(), 2, "the replaced picture and its shadow are handed back to be dropped from the atlas");
		assert!(Arc::ptr_eq(&Retired[0], &First));
		assert!(Arc::ptr_eq(&Other, &St.images[&102].1), "the others did not");

	}

	#[test]
	fn an_icon_dragged_from_the_panel_onto_the_chevron_of_an_empty_strip_comes_to_the_strip() {

		let mut St = state(0.0);
		let _ = St.set_snapshot(Some(tray_source::test_snapshot(0)), Some(2560.0));
		assert!(St.lay.visible.is_empty() && St.lay.chevron);
		let Cap = ts::capacity(St.limit);
		for (icon, Want) in [(3usize, vec![3usize]), (0, vec![3, 0])] {
			let InOverflow = St.lay.overflow.contains(&icon);
			assert!(InOverflow);
			let (dest, At) = ts::drop_move(&St.lay.visible, icon, InOverflow, DropTarget::Chevron, Cap).unwrap();
			assert!(St.move_icon(icon, dest, At));
			assert_eq!(St.lay.visible, Want);
			assert!(!St.lay.overflow.contains(&icon));
		}
		let (dest, At) = ts::drop_move(&St.lay.visible, 3, St.lay.overflow.contains(&3), DropTarget::Chevron, Cap).unwrap();
		assert!(St.move_icon(3, dest, At));
		assert_eq!(St.lay.visible, vec![0]);
		assert!(St.lay.overflow.contains(&3));

	}

	#[test]
	fn hiding_and_showing_an_icon_moves_it_between_the_strip_and_the_overflow() {

		let mut St = loaded(2560.0);
		let (dest, At) = ts::drop_move(&St.lay.visible, 1, false, DropTarget::Chevron, 9).unwrap();
		assert!(St.move_icon(1, dest, At));
		assert_eq!(St.lay.visible, vec![0, 2, 3, 4, 5]);
		assert_eq!(St.lay.overflow, vec![1]);
		let (dest, At) = ts::drop_move(&St.lay.visible, 1, true, DropTarget::Strip(0), 9).unwrap();
		assert!(St.move_icon(1, dest, At));
		assert_eq!(St.lay.visible, vec![1, 0, 2, 3, 4, 5]);
		assert!(St.lay.overflow.is_empty());

	}

	#[test]
	fn pictures_that_are_replaced_or_whose_icon_went_are_retired_and_the_others_stay() {

		let mut St = loaded(2560.0);
		let Before: Vec<_> = (101..=106).map(|K| St.images[&K].1.clone()).collect();
		assert!(St.set_snapshot(Some(tray_source::test_snapshot(0)), Some(2560.0)).is_empty());
		let mut Snap = tray_source::test_snapshot(0);
		Snap.icons.retain(|I| I.key != 103);
		let Retired = St.set_snapshot(Some(Snap), Some(2560.0));
		assert_eq!(Retired.len(), 2, "the picture and its shadow");
		assert!(Arc::ptr_eq(&Retired[0], &Before[2]));
		let Retired = St.set_snapshot(None, Some(2560.0));
		assert_eq!(Retired.len(), 10);
		assert!(St.images.is_empty());

	}

	#[test]
	fn the_ring_stays_on_its_icon_when_icons_come_and_go() {

		let mut St = loaded(2560.0);
		St.kb = Some(Keyboard { cursor: 2, on: St.key_at_stop(2), previous: 0, opened_at: Instant::now(), been_front: false });
		assert_eq!(St.kb.unwrap().on, Some(103));
		let mut Snap = tray_source::test_snapshot(0);
		let mut Extra = Snap.icons[0].clone();
		Extra.key = 900;
		Extra.id = fw_win::dock::tray_order::StableId::from_program(r"C:\Fake\Yeni.exe", 9);
		Snap.icons.insert(0, Extra);
		let _ = St.set_snapshot(Some(Snap), Some(2560.0));
		let K = St.kb.unwrap();
		assert_eq!((K.cursor, K.on), (2, Some(103)));
		assert_eq!(St.lay.overflow.len(), 1);
		let Moved = St.index_of(900).unwrap();
		let (dest, At) = ts::drop_move(&St.lay.visible, Moved, true, DropTarget::Strip(0), 9).unwrap();
		assert!(St.move_icon(Moved, dest, At));
		let K = St.kb.unwrap();
		assert_eq!((K.cursor, K.on), (3, Some(103)), "the ring is where its icon is now");
		assert_eq!(St.key_at_stop(K.cursor), Some(103));
		let mut Snap = tray_source::test_snapshot(0);
		Snap.icons.retain(|I| I.key != 103);
		let _ = St.set_snapshot(Some(Snap), Some(2560.0));
		let K = St.kb.unwrap();
		assert_eq!(St.key_at_stop(K.cursor), K.on);
		assert_ne!(K.on, Some(103));

	}

	#[test]
	fn dropping_an_overflow_icon_on_the_end_gap_of_a_full_strip_shows_it() {

		let mut St = loaded(480.0);
		let Cap = ts::capacity(St.limit);
		assert_eq!((Cap, St.lay.visible.len()), (4, 4));
		assert_eq!(St.lay.overflow, vec![4, 5]);
		let (dest, At) = ts::drop_move(&St.lay.visible, 4, true, DropTarget::Strip(4), Cap).unwrap();
		assert!(St.move_icon(4, dest, At));
		assert!(St.lay.visible.contains(&4), "it is in the strip");
		assert_eq!(St.lay.visible.last(), Some(&4), "as its last cell");
		assert_eq!(St.lay.overflow.len(), 2, "the last icon of the strip made room by going to the overflow");
		let mut St = loaded(480.0);
		let (dest, At) = ts::drop_move(&St.lay.visible, 4, true, DropTarget::Strip(4), usize::MAX).unwrap();
		let _ = St.move_icon(4, dest, At);
		assert!(!St.lay.visible.contains(&4));

	}

	#[test]
	fn the_hosts_rectangles_are_resent_after_it_went_away_and_came_back() {

		let Rects = vec![(101, super::Rect::from_xywh(1, 2, 24, 24))];
		let mut M = super::RectMemo::default();
		assert!(M.changed(&Rects), "the first telling");
		assert!(!M.changed(&Rects), "nothing moved: nothing is sent");
		M.forget();
		assert!(M.changed(&Rects), "the host came back: it is told again, though nothing moved");

	}

	#[test]
	fn a_host_that_goes_away_forgets_what_it_was_told() {

		super::SENT.with(|S| {
			let _ = S.borrow_mut().changed(&[(1, super::Rect::from_xywh(0, 0, 24, 24))]);
		});
		let mut St = loaded(2560.0);
		let _ = St.set_snapshot(None, Some(2560.0));
		assert!(super::SENT.with(|S| S.borrow_mut().changed(&[(1, super::Rect::from_xywh(0, 0, 24, 24))])));

	}

	#[test]
	fn the_order_survives_the_hosts_listing_in_another_order() {

		let mut St = loaded(2560.0);
		let (dest, At) = ts::drop_move(&St.lay.visible, 5, false, DropTarget::Strip(0), 9).unwrap();
		St.move_icon(5, dest, At);
		let mut Snap = tray_source::test_snapshot(0);
		Snap.icons.reverse();
		let _ = St.set_snapshot(Some(Snap), Some(2560.0));
		let Keys: Vec<IconKey> = St.lay.visible.iter().map(|&I| St.icons()[I].key).collect();
		assert_eq!(Keys[0], 106, "the icon the user put first is first");

	}

	#[test]
	fn a_dragged_icon_that_goes_away_ends_the_drag_and_a_host_that_goes_ends_the_strip() {

		let mut St = loaded(2560.0);
		St.drag = Some(Drag { key: 103, target: DropTarget::Nowhere });
		let mut Snap = tray_source::test_snapshot(0);
		Snap.icons.retain(|I| I.key != 103);
		let _ = St.set_snapshot(Some(Snap), Some(2560.0));
		assert!(St.drag.is_none());
		assert_eq!(St.lay.visible.len(), 5);
		St.kb = Some(Keyboard { cursor: 5, on: Some(106), previous: 0, opened_at: Instant::now(), been_front: false });
		let mut Snap = tray_source::test_snapshot(0);
		Snap.icons.truncate(2);
		let _ = St.set_snapshot(Some(Snap), Some(2560.0));
		assert_eq!(St.kb.unwrap().cursor, 1, "pulled onto the last cell, which is the last stop");
		St.hover = Some(Source::Strip(0));
		let _ = St.set_snapshot(None, Some(2560.0));
		assert!(St.lay.visible.is_empty() && !St.lay.chevron);
		assert_eq!(St.lay.extra_width(), 0.0);
		assert!(St.kb.is_none() && St.hover.is_none());

	}

	#[test]
	fn the_cleaned_tip_is_what_a_tip_window_would_show() {

		let St = loaded(2560.0);
		let Tips: Vec<String> = St.icons().iter().map(|I| rules::clean(&I.tip)).collect();
		assert_eq!(Tips[0], "Posta - 3 yeni ileti");
		assert!(Tips[5].is_empty(), "the icon with no tip has no tooltip");
		assert!(Tips[3].contains('\n'));

	}

	#[test]
	fn the_subscription_callback_can_be_shared_between_threads() {

		fn needs<T: Send + Sync + 'static>(_: &T) {}
		let (Tx, _rx) = futures::channel::mpsc::unbounded::<()>();
		let Tx = Mutex::new(Tx);
		let Cb = move || {
			if let Ok(Tx) = Tx.lock() {
				let _ = Tx.unbounded_send(());
			}
		};
		needs(&Cb);

	}
}

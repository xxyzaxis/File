use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{Along, App, Axis, Bounds, Div, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
	InspectorElementId, LayoutId, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
	Point, Position, ScrollHandle, Style, Styled, TouchDragEvent, TouchPhase, UniformListScrollHandle, Window,
	div, fill, point, px, relative, size};

use crate::{Theme, motion::fade, tokens::{motion::{QUICK, SCROLL_IDLE}, radius, scroll}};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ScrollbarMode {
	Always,
	Scrolling,
	Hover,
}

pub fn vertical_indicator(Viewport: Pixels, Content: Pixels, Top: Pixels, Minimum: Pixels, Ink: Hsla) -> Option<Div> {

	let Track = Bounds::new(Point::default(), size(scroll::INDICATOR, Viewport));
	let Thumb = Thumb::with_minimum(Track, Axis::Vertical, Viewport, Content - Viewport, -Top, px(0.), Minimum)?;
	Some(div().absolute().right_0().top(Thumb.position).w(scroll::INDICATOR).h(Thumb.length)
		.rounded(radius::PILL).bg(Ink.opacity(scroll::INDICATOR_OPACITY)))

}

#[derive(Clone)]
enum Handle {
	Scroll(ScrollHandle),
	List(ListState),
}

impl Handle {
	fn bounds(&self) -> Bounds<Pixels> {
		match self {
			Self::Scroll(H) => H.bounds(),
			Self::List(L) => L.viewport_bounds(),
		}
	}

	fn max_offset(&self) -> Point<Pixels> {
		match self {
			Self::Scroll(H) => H.max_offset(),
			Self::List(L) => L.max_offset_for_scrollbar(),
		}
	}

	fn offset(&self) -> Point<Pixels> {
		match self {
			Self::Scroll(H) => H.offset(),
			Self::List(L) => L.scroll_px_offset_for_scrollbar(),
		}
	}

	fn set_offset(&self, Offset: Point<Pixels>) {
		match self {
			Self::Scroll(H) => H.set_offset(Offset),
			Self::List(L) => L.set_offset_from_scrollbar(Offset),
		}
	}

	fn hold(&self, Held: bool) {
		match self {
			Self::Scroll(_) => {}
			Self::List(L) if Held => L.scrollbar_drag_started(),
			Self::List(L) => L.scrollbar_drag_ended(),
		}
	}
}

enum Viewport {
	Handle,
	Layout,
	Rows(ScrollHandle),
	Columns(ScrollHandle),
}

pub struct Scrollbar {
	id: ElementId,
	handle: Handle,
	axis: Axis,
	mode: ScrollbarMode,
	viewport: Viewport,
	classic: Option<&'static scroll::Classic>,
}

impl Scrollbar {
	pub fn vertical(Id: impl Into<ElementId>, Handle: &ScrollHandle, Mode: ScrollbarMode) -> Self {
		Self::on(Id.into(), Handle::Scroll(Handle.clone()), Mode)
	}

	fn on(Id: ElementId, Handle: Handle, Mode: ScrollbarMode) -> Self {
		Self { id: Id, handle: Handle, axis: Axis::Vertical, mode: Mode, viewport: Viewport::Handle, classic: None }
	}

	pub fn horizontal(Id: impl Into<ElementId>, Handle: &ScrollHandle, Mode: ScrollbarMode) -> Self {
		Self { axis: Axis::Horizontal, ..Self::vertical(Id, Handle, Mode) }
	}

	pub fn list(Id: impl Into<ElementId>, Rows: &UniformListScrollHandle, Mode: ScrollbarMode) -> Self {
		Self::vertical(Id, &Rows.0.borrow().base_handle, Mode)
	}

	pub fn measured(Id: impl Into<ElementId>, Rows: &ListState, Mode: ScrollbarMode) -> Self {
		Self::on(Id.into(), Handle::List(Rows.clone()), Mode)
	}

	pub fn in_layout(mut self) -> Self {

		self.viewport = Viewport::Layout;
		self

	}

	pub fn classic(mut self, Colors: &'static scroll::Classic) -> Self {

		self.classic = Some(Colors);
		self

	}

	pub fn within_columns(mut self, Columns: &ScrollHandle) -> Self {

		self.viewport = Viewport::Rows(Columns.clone());
		self

	}

	pub fn beside_rows(mut self, Rows: &UniformListScrollHandle) -> Self {

		self.viewport = Viewport::Columns(Rows.0.borrow().base_handle.clone());
		self

	}

	fn track(&self, Bounds: Bounds<Pixels>, Layout: Bounds<Pixels>) -> Bounds<Pixels> {

		let Viewport = match &self.viewport {
			Viewport::Handle | Viewport::Columns(_) => Bounds,
			Viewport::Layout => Layout,
			Viewport::Rows(Columns) => visible_rows(Bounds, Columns.bounds()),
		};
		let Reserve = matches!(&self.viewport, Viewport::Columns(rows) if rows.max_offset().y > px(0.));
		track_bounds(Viewport, self.axis, self.classic.is_some(), Reserve)

	}
}

fn visible_rows(mut Rows: Bounds<Pixels>, Columns: Bounds<Pixels>) -> Bounds<Pixels> {

	if Columns.size.width > px(0.) {
		Rows.origin.x = Columns.origin.x;
		Rows.size.width = Columns.size.width;
	}
	Rows

}

fn track_bounds(View: Bounds<Pixels>, Axis: Axis, Classic: bool, Reserve: bool) -> Bounds<Pixels> {

	let Thickness = if Classic { scroll::CLASSIC_TRACK } else { scroll::TRACK };
	let Width = Thickness.min(View.size.along(Axis.invert()));
	match Axis {
		Axis::Vertical => Bounds::new(point(View.right() - Width, View.top()), size(Width, View.size.height)),
		Axis::Horizontal => {
			let End = if Reserve { scroll::TRACK } else { px(0.) };
			Bounds::new(point(View.left(), View.bottom() - Width), size((View.size.width - End).max(px(0.)), Width))
		}
	}

}

#[doc(hidden)]
pub struct BarLayout {
	state: Rc<State>,
	hit: Hitbox,
	thumb: Thumb,
	offset: Pixels,
}

impl Element for Scrollbar {
	type RequestLayoutState = ();
	type PrepaintState = Option<BarLayout>;

	fn id(&self) -> Option<ElementId> {
		Some(self.id.clone())
	}

	fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
		None
	}

	fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, Cx: &mut App) -> (LayoutId, ()) {

		let mut Style = Style::default();
		Style.position = Position::Absolute;
		Style.size = size(relative(1.).into(), relative(1.).into());
		(window.request_layout(Style, None, Cx), ())

	}

	fn prepaint(&mut self, Id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, Layout: Bounds<Pixels>, _: &mut (), window: &mut Window, Cx: &mut App) -> Self::PrepaintState {

		let Extent = self.handle.max_offset().along(self.axis);
		if Extent <= px(0.) || window.is_inspector_picking(Cx) {
			return None;
		}
		let Offset = self.handle.offset().along(self.axis);
		let State = window.with_element_state_mut::<Rc<State>, _>(Id?, |Slot, _| {
			let State = Slot.get_or_insert_default();
			State.activity.get().needs_track(self.mode, Offset).then(|| Rc::clone(State))
		})?;
		let Bounds = self.handle.bounds();
		let Track = self.track(Bounds, Layout);
		let Inset = if self.classic.is_some() { scroll::CLASSIC_INSET } else { scroll::INSET };
		let Some(Thumb) = Thumb::new(Track, self.axis, Bounds.size.along(self.axis), Extent, Offset, Inset) else {
			State.release(&self.handle);
			State.activity.set(Activity::default());
			return None;
		};
		let Hit = window.insert_hitbox(Track, HitboxBehavior::Normal);
		Some(BarLayout { state: State, hit: Hit, thumb: Thumb, offset: Offset })

	}

	fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), Bar: &mut Self::PrepaintState, window: &mut Window, Cx: &mut App) {
		if let Some(BarLayout { state: State, hit: Hit, thumb: Thumb, offset: Offset }) = Bar.take() {
			State.paint(self, Hit, Thumb, Offset, window, Cx);
		}
	}
}

#[derive(Clone, Copy)]
pub(crate) struct Thumb {
	axis: Axis,
	start: Pixels,
	position: Pixels,
	length: Pixels,
	travel: Pixels,
	extent: Pixels,
}

impl Thumb {
	pub(crate) fn new(Track: Bounds<Pixels>, Axis: Axis, Viewport: Pixels, Extent: Pixels, Offset: Pixels, Inset: Pixels) -> Option<Self> {
		Self::with_minimum(Track, Axis, Viewport, Extent, Offset, Inset, scroll::MIN_LENGTH)
	}

	pub(crate) fn with_minimum(Track: Bounds<Pixels>, Axis: Axis, Viewport: Pixels, Extent: Pixels, Offset: Pixels, Inset: Pixels, Minimum: Pixels) -> Option<Self> {

		let Length = Track.size.along(Axis);
		if Extent <= px(0.) || Viewport <= px(0.) || Length <= Inset * 2. || Track.size.along(Axis.invert()) <= Inset {
			return None;
		}
		let Span = (Length * (Viewport / (Viewport + Extent))).max(Minimum).min(Length);
		let Travel = Length - Span;
		let Start = Track.origin.along(Axis) + Inset;
		let Position = Start + Travel * (-Offset / Extent).clamp(0., 1.);
		Some(Self { axis: Axis, start: Start, position: Position, length: Span - Inset * 2., travel: Travel, extent: Extent })

	}

	pub(crate) fn bounds(self, Track: Bounds<Pixels>, Width: Pixels, Classic: bool) -> Bounds<Pixels> {
		match self.axis {
			Axis::Vertical => {
				let X = if Classic { Track.center().x - Width / 2. } else { Track.right() - scroll::INSET - Width };
				Bounds::new(point(X, self.position), size(Width, self.length))
			}
			Axis::Horizontal => Bounds::new(point(self.position, Track.bottom() - scroll::INSET - Width), size(self.length, Width)),
		}
	}

	pub(crate) fn grab(self, Pointer: Point<Pixels>) -> Option<Pixels> {

		let Distance = Pointer.along(self.axis) - self.position;
		(px(0.)..=self.length).contains(&Distance).then_some(Distance)

	}

	pub(crate) fn offset(self, Pointer: Point<Pixels>, Grab: Pixels) -> Option<Pixels> {

		let Distance = Pointer.along(self.axis) - Grab - self.start;
		(self.travel > px(0.)).then(|| -self.extent * (Distance / self.travel).clamp(0., 1.))

	}

	fn move_to(self, Handle: &Handle, Pointer: Point<Pixels>, Grab: Pixels) -> bool {

		let Some(Offset) = self.offset(Pointer, Grab) else { return false };
		let Current = Handle.offset();
		if Current.along(self.axis) == Offset {
			return false;
		}
		Handle.set_offset(Current.apply_along(self.axis, |_| Offset));
		true

	}
}

#[derive(Default)]
struct State {
	grab: Cell<Option<Pixels>>,
	activity: Cell<Activity>,
	timer: Cell<bool>,
}

#[derive(Clone, Copy, Default)]
struct Activity {
	offset: Pixels,
	held: bool,
	hide_at: Option<Instant>,
	opacity: Transition,
	expansion: Transition,
}

impl Activity {
	fn needs_track(&self, Mode: ScrollbarMode, Offset: Pixels) -> bool {
		Mode != ScrollbarMode::Scrolling || self.held || self.offset != Offset
			|| self.hide_at.is_some() || self.opacity.since.is_some()
	}

	fn visible(&mut self, Offset: Pixels, Held: bool, Now: Instant) -> bool {

		if Held {
			self.hide_at = None;
		} else if self.held || self.offset != Offset {
			self.hide_at = Some(Now + SCROLL_IDLE);
		} else if self.hide_at.is_some_and(|End| Now >= End) {
			self.hide_at = None;
		}
		self.offset = Offset;
		self.held = Held;
		Held || self.hide_at.is_some()

	}
}

#[derive(Clone, Copy, Default)]
struct Transition {
	from: f32,
	to: f32,
	since: Option<Instant>,
}

impl Transition {
	fn changing(&self, On: bool) -> bool {
		self.since.is_some() || (self.to > 0.) != On
	}

	fn sample(&mut self, On: bool, Now: Instant, Animate: bool) -> f32 {

		let Target = if On { 1. } else { 0. };
		let Value = self.since.map_or(self.to, |Start| fade(self.from, self.to, Now - Start, QUICK, Animate));
		if !Animate || Value == Target {
			self.to = Target;
			self.since = None;
			return Target;
		}
		if Target != self.to {
			*self = Self { from: Value, to: Target, since: Some(Now) };
		}
		Value

	}
}

impl State {
	fn paint(self: &Rc<Self>, Bar: &Scrollbar, Hit: Hitbox, Thumb: Thumb, Offset: Pixels, window: &mut Window, Cx: &mut App) {

		let mut Activity = self.activity.get();
		let Now = Instant::now();
		let Always = Bar.mode == ScrollbarMode::Always;
		let Reveal = Bar.mode == ScrollbarMode::Hover;
		let Hover = Hit.is_hovered(window);
		let OverThumb = Hover && Thumb.grab(window.mouse_position()).is_some();
		let Dragging = self.grab.get().is_some();
		let Visible = Activity.visible(Offset, Always || Hover || Dragging, Now);
		let Active = OverThumb || Dragging;
		let theme = Cx.global::<Theme>();
		let Changing = (!Always && Activity.opacity.changing(Visible)) || Activity.expansion.changing(Active);
		let Animate = Changing && !Cx.reduce_motion() && (theme.animations)();
		let Alpha = Activity.opacity.sample(Visible, Now, Animate && !Always);
		let Expansion = Activity.expansion.sample(Active, Now, Animate);
		if Activity.opacity.since.is_some() || Activity.expansion.since.is_some() {
			window.request_animation_frame();
		}
		self.activity.set(Activity);
		if let Some(End) = Activity.hide_at && !self.timer.replace(true) {
			self.wake_at_idle(End, window, Cx);
		}
		if Alpha > 0. {
			let Available = Hit.bounds.size.along(Thumb.axis.invert()) - scroll::INSET;
			let Width = (scroll::THUMB + (scroll::ACTIVE - scroll::THUMB) * Expansion).min(Available);
			let Bounds = Thumb.bounds(Hit.bounds, Width, Bar.classic.is_some());
			let Ink = if let Some(Colors) = Bar.classic {
				let mut Ink = Colors.thumb;
				Ink.a += (Colors.active.a - Ink.a) * Expansion;
				Ink
			} else {
				theme.text_secondary.opacity(scroll::REST_OPACITY + (1. - scroll::REST_OPACITY) * Expansion)
			};
			let Corner = radius::PILL.min(Width.min(Thumb.length) / 2.);
			window.paint_quad(fill(Bounds, Ink.opacity(Alpha)).corner_radii(Corner));
		}
		let Interactive = Visible || Alpha > 0.;
		if Interactive || Reveal {
			self.listen(&Bar.handle, Thumb, Hit, Interactive, Hover, OverThumb, window);
		}

	}

	fn wake_at_idle(self: &Rc<Self>, mut End: Instant, window: &Window, Cx: &App) {

		let State = Rc::downgrade(self);
		let View = window.current_view();
		window.spawn(Cx, async move |Cx| {
			loop {
				Cx.background_executor().timer(End.saturating_duration_since(Instant::now())).await;
				let Some(State) = State.upgrade() else { return };
				if let Some(Next) = State.activity.get().hide_at && Next > Instant::now() {
					End = Next;
					continue;
				}
				State.timer.set(false);
				if State.activity.get().hide_at.is_some() {
					let _ = Cx.update(|_, Cx| Cx.notify(View));
				}
				break;
			}
		}).detach();

	}

	fn take(&self, Handle: &Handle, Grab: Option<Pixels>) {

		self.grab.set(Grab);
		if Grab.is_some() {
			Handle.hold(true);
		}

	}

	fn release(&self, Handle: &Handle) {
		if self.grab.take().is_some() {
			Handle.hold(false);
		}
	}

	fn listen(self: &Rc<Self>, Handle: &Handle, Thumb: Thumb, Hit: Hitbox, Visible: bool, Hover: bool, OverThumb: bool, window: &mut Window) {

		let View = window.current_view();
		let State = self.clone();
		let Scroll = Handle.clone();
		let Track = Hit.id;
		let mut Notified = false;
		window.on_mouse_event(move |Event: &MouseMoveEvent, Phase, window, Cx| {
			if !Phase.capture() {
				return;
			}
			if let Some(Grab) = State.grab.get() && Event.dragging() {
				if Thumb.move_to(&Scroll, Event.position, Grab) && !Notified {
					Notified = true;
					Cx.notify(View);
				}
				Cx.stop_propagation();
				return;
			}
			let Inside = Track.is_hovered(window);
			if Inside != Hover || (Inside && Thumb.grab(Event.position).is_some() != OverThumb) {
				Cx.notify(View);
			}
		});
		if !Visible {
			return;
		}
		let State = self.clone();
		let Scroll = Handle.clone();
		window.on_mouse_event(move |Event: &MouseDownEvent, Phase, window, Cx| {
			if Phase.bubble() && Event.button == MouseButton::Left && Track.is_hovered(window) {
				if let Some(Grab) = Thumb.grab(Event.position) {
					State.take(&Scroll, Some(Grab));
				} else {
					Thumb.move_to(&Scroll, Event.position, Thumb.length / 2.);
				}
				Cx.stop_propagation();
				Cx.notify(View);
			}
		});
		let State = self.clone();
		let Scroll = Handle.clone();
		window.on_mouse_event(move |Event: &MouseUpEvent, Phase, _, Cx| {
			if Phase.capture() && Event.button == MouseButton::Left && let Some(Grab) = State.grab.get() {
				Thumb.move_to(&Scroll, Event.position, Grab);
				State.release(&Scroll);
				Cx.notify(View);
			}
		});
		let State = self.clone();
		let Scroll = Handle.clone();
		window.on_mouse_event(move |Event: &TouchDragEvent, Phase, window, Cx| {
			if !Phase.bubble() {
				return;
			}
			if Event.phase == TouchPhase::Started {
				if window.default_prevented() || !Hit.is_hovered_at(Event.start_position, window) {
					return;
				}
				State.take(&Scroll, Thumb.grab(Event.start_position));
			}
			let Some(Grab) = State.grab.get() else { return };
			if Event.phase != TouchPhase::Cancelled {
				Thumb.move_to(&Scroll, Event.position, Grab);
			}
			if matches!(Event.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
				State.release(&Scroll);
			}
			window.prevent_default();
			Cx.stop_propagation();
			Cx.notify(View);
		});

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn track(Height: f32) -> Bounds<Pixels> {
		Bounds::new(point(px(50.), px(30.)), size(scroll::TRACK, px(Height)))
	}

	fn vertical(Height: f32, Extent: Pixels, Offset: Pixels) -> Option<Thumb> {
		Thumb::new(track(Height), Axis::Vertical, px(Height), Extent, Offset, scroll::INSET)
	}

	#[test]
	fn rows_keep_their_height_but_use_the_visible_right_edge() {

		let Rows = Bounds::new(point(px(-400.), px(80.)), size(px(1200.), px(240.)));
		let Columns = Bounds::new(point(px(100.), px(40.)), size(px(340.), px(280.)));
		assert_eq!(visible_rows(Rows, Bounds::default()), Rows);
		let View = visible_rows(Rows, Columns);
		let Right = track_bounds(View, Axis::Vertical, false, false);
		assert_eq!(Right.top(), Rows.top());
		assert_eq!(Right.bottom(), Rows.bottom());
		assert_eq!(Right.right(), Columns.right());
		assert_eq!(track_bounds(Columns, Axis::Horizontal, false, true).right(), Right.left());
		assert_eq!(track_bounds(Columns, Axis::Horizontal, false, false).right(), Columns.right());

	}

	#[test]
	fn shorter_horizontal_track_still_scrolls_the_whole_width() {

		let View = Bounds::new(point(px(20.), px(40.)), size(px(240.), px(120.)));
		let Track = track_bounds(View, Axis::Horizontal, false, true);
		let Thumb = Thumb::new(Track, Axis::Horizontal, View.size.width, px(240.), px(-120.), scroll::INSET).unwrap();
		let Center = Thumb.bounds(Track, scroll::THUMB, false).center();
		assert_eq!(Center.x, Track.center().x);
		let Grab = Thumb.grab(Center).unwrap();
		let Handle = Handle::Scroll(ScrollHandle::new());
		Handle.set_offset(point(px(-120.), px(-23.)));
		assert!(!Thumb.move_to(&Handle, Center, Grab));
		assert!(Thumb.move_to(&Handle, View.origin, Grab));
		assert_eq!(Handle.offset(), point(px(0.), px(-23.)));
		assert!(Thumb.move_to(&Handle, point(View.right(), px(0.)), Grab));
		assert_eq!(Handle.offset(), point(px(-240.), px(-23.)));

	}

	#[test]
	fn a_measured_list_keeps_its_height_only_while_the_thumb_is_held() {

		let List = ListState::new(3, gpui::ListAlignment::Top, px(0.));
		let (Handle, State) = (Handle::List(List.clone()), State::default());
		State.take(&Handle, None);
		assert!(!List.is_scrollbar_dragging());
		State.take(&Handle, Some(px(4.)));
		assert!(List.is_scrollbar_dragging());
		State.release(&Handle);
		assert!(!List.is_scrollbar_dragging() && State.grab.get().is_none());

	}

	#[test]
	fn classic_thumb_stays_centered_and_uses_the_tree_extent() {

		let View = Bounds::new(point(px(40.), px(60.)), size(px(200.), px(300.)));
		let Track = track_bounds(View, Axis::Vertical, true, false);
		let Thumb = Thumb::new(Track, Axis::Vertical, px(200.), px(200.), px(-200.), scroll::CLASSIC_INSET).unwrap();
		assert_eq!(Thumb.travel, px(150.));
		for Width in [scroll::THUMB, scroll::ACTIVE] {
			let Bounds = Thumb.bounds(Track, Width, true);
			assert_eq!(Bounds.center().x, Track.center().x);
			assert_eq!(Bounds.bottom(), Track.bottom() - scroll::CLASSIC_INSET);
		}

	}

	#[test]
	fn collapsed_panes_have_no_thumb_even_if_the_handle_still_has_an_offset() {
		for Axis in [Axis::Vertical, Axis::Horizontal] {
			let mut View = Bounds::new(point(px(10.), px(20.)), size(px(300.), px(300.)));
			View.size = View.size.apply_along(Axis.invert(), |_| px(0.));
			let Track = track_bounds(View, Axis, false, false);
			assert!(Thumb::new(Track, Axis, px(300.), px(500.), px(-70.), scroll::INSET).is_none());
		}
	}

	#[test]
	fn only_the_hover_mode_reveals_an_auto_hidden_bar_under_the_pointer() {

		let mut Activity = Activity::default();
		let Now = Instant::now();
		assert!(Activity.needs_track(ScrollbarMode::Hover, px(0.)));
		assert!(Activity.needs_track(ScrollbarMode::Always, px(0.)));
		assert!(!Activity.needs_track(ScrollbarMode::Scrolling, px(0.)));
		assert!(Activity.needs_track(ScrollbarMode::Scrolling, px(-10.)));
		Activity.visible(px(-10.), false, Now);
		assert!(Activity.needs_track(ScrollbarMode::Scrolling, px(-10.)));
		Activity.visible(px(-10.), false, Now + SCROLL_IDLE);
		assert!(!Activity.needs_track(ScrollbarMode::Scrolling, px(-10.)));

	}

	#[test]
	fn fitting_content_has_no_track_and_a_full_thumb_cannot_reset_the_offset() {

		assert!(vertical(240., px(0.), px(0.)).is_none());
		assert!(vertical(0., px(500.), px(0.)).is_none());
		let Full = vertical(36., px(600.), px(-300.)).unwrap();
		assert_eq!(Full.offset(point(px(56.), px(60.)), px(5.)), None);

	}

	#[test]
	fn drag_preserves_the_grab_point_and_reaches_both_ends() {
		for Extent in [px(240.), px(4800.)] {
			let Thumb = vertical(240., Extent, -Extent / 2.).unwrap();
			let Y = point(px(56.), Thumb.position + px(7.));
			let Grab = Thumb.grab(Y).unwrap();
			assert_eq!(Thumb.offset(Y, Grab), Some(-Extent / 2.));
			assert_eq!(Thumb.offset(point(px(56.), px(-20.)), Grab), Some(px(0.)));
			assert_eq!(Thumb.offset(point(px(56.), px(400.)), Grab), Some(-Extent));
			assert_eq!(Thumb.offset(track(240.).center(), Thumb.length / 2.), Some(-Extent / 2.));
			let Last = vertical(240., Extent, -Extent).unwrap();
			assert_eq!(Last.position + Last.length, track(240.).bottom() - scroll::INSET);
			assert!(Last.grab(point(px(56.), track(240.).bottom())).is_none());
		}
	}

	#[test]
	fn idle_starts_after_the_last_scroll_or_release() {

		let mut Activity = Activity::default();
		let Now = Instant::now();
		assert!(!Activity.visible(px(0.), false, Now));
		assert!(Activity.visible(px(-20.), false, Now));
		assert!(Activity.visible(px(-40.), false, Now + QUICK));
		assert!(Activity.visible(px(-40.), false, Now + SCROLL_IDLE));
		assert!(!Activity.visible(px(-40.), false, Now + QUICK + SCROLL_IDLE));
		let Later = Now + SCROLL_IDLE * 2;
		assert!(Activity.visible(px(-40.), true, Later));
		assert!(Activity.hide_at.is_none());
		assert!(Activity.visible(px(-40.), false, Later + QUICK));
		assert!(!Activity.visible(px(-40.), false, Later + QUICK + SCROLL_IDLE));

	}

	#[test]
	fn reversing_a_fade_is_continuous_and_disabling_motion_settles_it() {

		let mut Fade = Transition::default();
		let Now = Instant::now();
		assert_eq!(Fade.sample(true, Now, true), 0.);
		let Midway = Now + QUICK / 2;
		let Value = Fade.sample(true, Midway, true);
		assert!(Value > 0. && Value < 1.);
		assert_eq!(Fade.sample(false, Midway, true), Value);
		assert_eq!(Fade.sample(false, Midway, false), 0.);
		assert!(Fade.since.is_none());
		assert_eq!(Fade.sample(true, Midway, false), 1.);
		assert!(Fade.since.is_none());

	}
}

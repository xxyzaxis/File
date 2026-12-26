use std::cell::Cell;
use std::rc::Rc;

use fw_core::previewpane as pp;

use super::*;

fn card_side() -> f32 {
	if crate::settings::compact_window() { 1. } else { 10.0f32 }
}

#[derive(Clone)]
struct ResizePreviewBottom;

#[derive(Clone, Copy)]
pub(super) struct BottomFrame {
	pub bottom: bool,
	pub shown: bool,
	pub stacked: bool,
	pub side_w: f32,
	pub viewport_h: f32,
}

pub struct Dock {
	height: f32,
	area_h: Rc<Cell<f32>>,
	save: Option<Task<()>>,
	told_wide: bool,
}

impl Dock {
	pub fn new(StoredHeight: f32) -> Self {
		Dock { height: pp::stored_height(StoredHeight), area_h: Rc::new(Cell::new(0.)), save: None, told_wide: false }
	}

	fn area_h(&self, ViewportH: f32) -> f32 {

		let M = self.area_h.get();
		if M > 0. { M } else { (ViewportH - 190.0f32).max(0.) }

	}

	pub fn sync_height(&mut self, Saved: f32) -> bool {

		let H = pp::stored_height(Saved);
		if (self.height - H).abs() < 0.5 {
			return false;
		}
		self.height = H;
		true

	}
}

fn top_resize_handle<T: Clone + 'static>(Id: &'static str, Payload: T) -> impl IntoElement {
	div()
		.id(Id)
		.absolute()
		.left_0()
		.w_full()
		.h(px(pp::SPLITTER))
		.top(px(-pp::SPLITTER / 2.))
		.cursor_row_resize()
		.on_mouse_down(MouseButton::Left, |_, _, Cx| Cx.stop_propagation())
		.on_drag(Payload, |_, _, _, Cx| Cx.new(|_| ResizeGhost))
}

pub(super) fn set_preview_position(Cx: &mut App, Pos: pp::PreviewPos) {
	crate::settings::update(Cx, |S| {
		S.preview_position = Pos;
		S.preview_open = true;
	});
}

impl Workspace {
	pub(super) fn preview_at_bottom(&self, Cx: &App) -> bool {
		self.picker.is_none() && Cx.global::<crate::settings::Settings>().preview_position == pp::PreviewPos::Bottom
	}

	pub(super) fn preview_stacked(&self, Cx: &App) -> bool {
		self.tabs[self.active].right.is_some() && !Cx.global::<crate::settings::Settings>().dual_pane_vertical
	}

	pub(super) fn sync_preview_height(&mut self, Cx: &mut Context<Self>) {

		let Saved = Cx.global::<crate::settings::Settings>().preview_height;
		self.preview_dock.sync_height(Saved);

	}

	pub(super) fn preview_room(&self, Bottom: bool, Stacked: bool, SideW: f32, ViewportH: f32) -> bool {
		if Bottom {
			pp::bottom_fits(self.viewport_w - SideW - card_side(), self.preview_dock.area_h(ViewportH), Stacked)
		} else {
			pp::right_fits(self.viewport_w, SideW, self.preview_w.min(PREVIEW_MIN))
		}
	}

	pub(super) fn preview_bottom_pane(&mut self, F: BottomFrame, P: &Palette, Cx: &mut Context<Self>) -> Option<AnyElement> {

		let BottomFrame { bottom: Bottom, shown: Shown, stacked: Stacked, side_w: SideW, viewport_h: ViewportH } = F;
		if !Bottom {
			if self.preview_dock.told_wide {
				self.preview_dock.told_wide = false;
				self.preview.update(Cx, |Pv, Cx| Pv.set_wide(None, Cx));
			}
			return None;
		}
		if !Shown {
			return None;
		}
		let AreaW = self.viewport_w - SideW - card_side();
		let H = pp::bottom_layout(AreaW, self.preview_dock.area_h(ViewportH), self.preview_dock.height, Stacked).pane_h?;
		let Renaming = self.active_tab().read(Cx).renaming.is_some();
		let Target = self.pane_target(Cx);
		let Pair = self.preview_pair(Cx);
		self.preview_dock.told_wide = true;
		self.preview.update(Cx, |Pv, Cx| {
			if !Renaming {
				Pv.set_target(Target, Cx);
			}
			Pv.set_pair(Pair, Cx);
			Pv.set_wide(Some((AreaW, H - 1.)), Cx);
		});
		Some(
			div()
				.w_full()
				.h(px(H))
				.flex_shrink_0()
				.relative()
				.border_t_1()
				.border_color(P.divider)
				.child(self.pane_content(P, Cx))
				.on_key_down(Cx.listener(Self::preview_key))
				.child(top_resize_handle("preview-resize-h", ResizePreviewBottom))
				.into_any_element(),
		)

	}

	pub(super) fn preview_bottom_row(&mut self, List: Div, Shelf: Option<Div>, Pane: Option<AnyElement>, Cx: &mut Context<Self>) -> AnyElement {

		let cell = self.preview_dock.area_h.clone();
		let Me = Cx.entity().downgrade();
		v_flex()
			.id("preview-bottom-row")
			.flex_1()
			.min_h_0()
			.relative()
			.on_drag_move(Cx.listener(|This, E: &DragMoveEvent<ResizePreviewBottom>, _, Cx| {
				let Stacked = This.preview_stacked(Cx);
				let H = pp::height_from_drag(f32::from(E.bounds.bottom()), f32::from(E.event.position.y), f32::from(E.bounds.size.height), Stacked);
				This.set_preview_height(H, Cx);
			}))
			.child(h_flex().flex_1().min_h_0().child(List).children(Shelf))
			.children(Pane)
			.child(
				canvas(
					move |Bounds, _, Cx| {
						let H = f32::from(Bounds.size.height);
						if (cell.replace(H) - H).abs() > 0.5 {
							let _ = Me.update(Cx, |_, Cx| Cx.notify());
						}
					},
					|_, _, _, _| {},
				)
				.absolute()
				.size_full(),
			)
			.into_any_element()

	}

	fn set_preview_height(&mut self, H: f32, Cx: &mut Context<Self>) {

		let H = pp::stored_height(H);
		if (self.preview_dock.height - H).abs() < 0.5 {
			return;
		}
		self.preview_dock.height = H;
		Cx.update_global::<crate::settings::Settings, _>(|S, _| S.preview_height = H);
		self.preview_dock.save = Some(Cx.spawn(async move |_, Cx| {
			Cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
			Cx.update(|Cx| {
				let Snapshot = Cx.global::<crate::settings::Settings>().clone();
				std::thread::spawn(move || Snapshot.save());
			});
		}));
		Cx.notify();

	}
}

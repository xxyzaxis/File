use gpui::{App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Pixels, RenderOnce,
	ScrollHandle, StatefulInteractiveElement, Styled, Window};

use crate::{scrollbar::{Scrollbar, ScrollbarMode}, v_flex};

#[derive(IntoElement)]
pub struct Vertical {
	pub id: ElementId,
	pub max_height: Pixels,
	pub content: Div,
	pub mode: ScrollbarMode,
}

impl RenderOnce for Vertical {
	fn render(self, window: &mut Window, Cx: &mut App) -> impl IntoElement {

		let Handle = window.with_global_id(self.id.clone(), |Id, window| {
			window.with_element_state_mut::<ScrollHandle, _>(Id, |Slot, _| Slot.get_or_insert_default().clone())
		});
		let Mode = match self.mode {
			ScrollbarMode::Scrolling if cfg!(target_os = "windows") || !Cx.should_auto_hide_scrollbars() => ScrollbarMode::Hover,
			Mode => Mode,
		};
		let Area = v_flex().id("rows").min_h_0().overflow_y_scroll().restrict_scroll_to_axis()
			.track_scroll(&Handle).child(self.content.flex_none());
		v_flex().id(self.id).relative().w_full().max_h(self.max_height).min_h_0()
			.child(Area).child(Scrollbar::vertical("bar", &Handle, Mode))

	}
}

use gpui::{Div, Styled, div};

#[inline]
#[track_caller]
pub fn h_flex() -> Div {
	div().flex().flex_row().items_center()
}

#[inline]
#[track_caller]
pub fn v_flex() -> Div {
	div().flex().flex_col()
}

#[cfg(test)]
mod tests {
	use super::{h_flex, v_flex};
	use gpui::{AlignItems, Display, FlexDirection, Styled};

	#[test]
	fn row_centers_children_vertically() {

		let mut Row = h_flex();
		let Style = Row.style();
		assert_eq!(Style.display, Some(Display::Flex));
		assert_eq!(Style.flex_direction, Some(FlexDirection::Row));
		assert_eq!(Style.align_items, Some(AlignItems::Center));

	}

	#[test]
	fn panes_can_stretch_to_the_full_row_height() {

		let mut Row = h_flex().items_stretch();
		assert_eq!(Row.style().align_items, Some(AlignItems::Stretch));

	}

	#[test]
	fn column_leaves_children_free_to_fill_its_width() {

		let mut Column = v_flex();
		let Style = Column.style();
		assert_eq!(Style.display, Some(Display::Flex));
		assert_eq!(Style.flex_direction, Some(FlexDirection::Column));
		assert_eq!(Style.align_items, None);

	}

	#[test]
	fn column_can_center_its_children_horizontally() {

		let mut Column = v_flex().items_center();
		assert_eq!(Column.style().align_items, Some(AlignItems::Center));

	}
}

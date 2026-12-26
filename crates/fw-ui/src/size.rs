use gpui::{AbsoluteLength, Div, Hsla, Pixels, Rems, Styled, div};

use crate::tokens::{BORDER, input, radius, space, typography};

#[inline]
pub fn rename_frame(Fill: Hsla, Accent: Hsla) -> Div {
	div().rounded(radius::SMALL).bg(Fill).border(BORDER).border_color(Accent)
}

#[inline]
pub fn row_rename_frame(Fill: Hsla, Accent: Hsla) -> Div {

	let Inset = input::NAME_PAD_X + BORDER;
	rename_frame(Fill, Accent).ml(-Inset).mr(-(Inset + input::CARET_ROOM)).px(input::NAME_PAD_X)

}

#[derive(Clone, Copy)]
pub struct RenameSize {
	pub font: AbsoluteLength,
	inset: Rems,
}

impl RenameSize {
	#[inline]
	pub fn label(Font: Pixels) -> Self {
		Self { font: Font.into(), inset: Rems::ZERO }
	}

	#[inline]
	pub fn caption() -> Self {
		Self { font: typography::CAPTION.size.into(), inset: space::XS }
	}

	#[inline]
	pub fn single<T: Styled>(self, Field: T) -> T {
		compact(Field).px(self.inset).text_size(self.font)
	}

	#[inline]
	pub(crate) fn multiline<T: Styled>(self, Field: T, TileLine: Option<Pixels>, Rem: Pixels) -> T {

		let Field = Field.text_size(self.font);
		let Inset = self.inset.to_pixels(Rem);
		match TileLine {
			Some(Line) => Field.px(Inset + input::NAME_PAD_X).line_height(Line),
			None => Field.px(Inset + input::PAD_X).py(input::PAD_Y).line_height(input::LINE),
		}

	}
}

#[inline]
fn compact<T: Styled>(Field: T) -> T {
	Field.h(input::HEIGHT).line_height(input::LINE).py(input::PAD_Y)
}

#[inline]
pub fn dock_text(Scale: f32) -> Pixels {
	typography::BODY.size.to_pixels(input::DOCK_EM * Scale)
}

#[inline]
pub fn dock_input<T: Styled>(Field: T, Font: Pixels) -> T {
	compact(Field).text_size(Font).px(input::PAD_X).ml(-input::PAD_X)
}

#[cfg(test)]
mod tests {
	use super::{RenameSize, dock_input, dock_text, row_rename_frame};
	use gpui::{Styled, black, div, px, rems, white};

	#[test]
	fn frame_keeps_the_label_origin_and_leaves_two_pixels_for_the_caret() {

		let mut Frame = row_rename_frame(black(), white());
		let Style = Frame.style();
		assert_eq!(Style.corner_radii.top_left, Some(px(6.).into()));
		assert_eq!(Style.border_widths.left, Some(px(1.).into()));
		assert_eq!(Style.padding.left, Some(px(4.).into()));
		assert_eq!(Style.margin.left, Some(px(-5.).into()));
		assert_eq!(Style.margin.right, Some(px(-7.).into()));

	}

	#[test]
	fn rename_keeps_the_label_size_and_the_window_line_metrics() {

		let mut Row = RenameSize::label(px(13.)).single(div());
		assert_eq!(Row.style().size.height, Some(rems(1.5).into()));
		assert_eq!(Row.style().padding.top, Some(px(2.).into()));
		assert_eq!(Row.style().padding.left, Some(rems(0.).into()));
		assert_eq!(Row.text_style().line_height, Some(rems(1.25).into()));
		assert_eq!(Row.text_style().font_size.unwrap().to_pixels(px(20.)), px(13.));
		let mut Caption = RenameSize::caption().single(div());
		assert_eq!(Caption.style().padding.left, Some(rems(0.25).into()));
		assert_eq!(Caption.text_style().font_size.unwrap().to_pixels(px(20.)), px(15.));

	}

	#[test]
	fn tiles_grow_by_whole_name_lines_without_vertical_padding() {

		let Size = RenameSize::label(px(12.));
		let mut Tile = Size.multiline(div(), Some(px(17.)), px(16.));
		assert_eq!(Tile.style().size.height, None);
		assert_eq!(Tile.text_style().line_height, Some(px(17.).into()));
		assert_eq!(Tile.style().padding.left, Some(px(4.).into()));
		assert_eq!(Tile.style().padding.top, None);
		let mut Row = Size.multiline(div(), None, px(16.));
		assert_eq!(Row.style().padding.left, Some(px(8.).into()));
		assert_eq!(Row.style().padding.top, Some(px(2.).into()));
		let mut Caption = RenameSize::caption().multiline(div(), None, px(20.));
		assert_eq!(Caption.style().padding.right, Some(px(13.).into()));

	}

	#[test]
	fn dock_scales_only_the_text_and_cancels_the_leading_inset() {
		for Scale in [0.75, 1., 1.25, 1.5] {
			let mut Field = dock_input(div(), dock_text(Scale));
			assert_eq!(Field.text_style().font_size, Some(px(14. * Scale).into()));
			assert_eq!(Field.style().size.height, Some(rems(1.5).into()));
			assert_eq!(Field.style().margin.left, Some(px(-8.).into()));
			assert_eq!(Field.style().padding.left, Some(px(8.).into()));
			assert_eq!(Field.style().padding.right, Some(px(8.).into()));
		}
	}
}

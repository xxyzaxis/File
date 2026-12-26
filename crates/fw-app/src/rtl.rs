use gpui::{App, Entity, Styled, Window};
use fw_ui::input::InputState;
pub use fw_ui::input::{first_strong_is_rtl, has_rtl};

pub fn display_path(Path: &str) -> String {

	if !has_rtl(Path) || !Path.contains(['\\', '/']) {
		return Path.to_owned();
	}
	let mut Out = String::from("\u{200e}");
	for Ch in Path.chars() {
		if matches!(Ch, '\\' | '/') {
			Out.push('\u{200e}');
			Out.push(Ch);
			Out.push('\u{200e}');
		} else {
			Out.push(Ch);
		}
	}
	Out

}

pub fn display_text(Text: &str) -> String {

	if Text.starts_with('\u{2067}') && Text.ends_with('\u{2069}') {
		return Text.to_owned();
	}
	if first_strong_is_rtl(Text) {
		format!("\u{2067}{Text}\u{2069}")
	} else {
		Text.to_owned()
	}

}

pub fn edit_text(Name: &str) -> (String, usize) {
	if first_strong_is_rtl(Name) {
		(format!("\u{2067}{Name}\u{2069}"), '\u{2067}'.len_utf8())
	} else {
		(Name.to_owned(), 0)
	}
}

pub fn strip_edit_marks(Text: &str) -> String {

	let mut Name = Text.to_owned();
	for At in box_marks(Text).into_iter().rev() {
		Name.remove(At);
	}
	Name

}

fn box_marks(Text: &str) -> Vec<usize> {

	let Last = Text.len().saturating_sub('\u{2069}'.len_utf8());
	if Text.starts_with('\u{2067}') && Text.ends_with('\u{2069}') {
		return vec![0, Last];
	}
	let mut Open = Vec::new();
	for (At, c) in Text.char_indices() {
		match c {
			'\u{2066}' | '\u{2067}' | '\u{2068}' => Open.push((At, c)),
			'\u{2069}' => {
				let Some((From, Mark)) = Open.pop() else { continue };
				if Mark != '\u{2067}' || !first_strong_is_rtl(&Text[From + Mark.len_utf8()..At]) {
					continue;
				}
				let Before = &Text[..From];
				let OwnTail = Before.ends_with(char::is_whitespace) && !Before.trim().is_empty();
				if From == 0 || (At == Last && !OwnTail) {
					return vec![From, At];
				}
			}
			_ => {}
		}
	}
	let Opens = Text.chars().filter(|c| matches!(c, '\u{2066}' | '\u{2067}' | '\u{2068}')).count();
	let Closes = Text.chars().filter(|c| *c == '\u{2069}').count();
	if Opens > Closes && Text.starts_with('\u{2067}') {
		return vec![0];
	}
	if Closes > Opens && Text.ends_with('\u{2069}') {
		return vec![Last];
	}
	Vec::new()

}

pub fn keep_edit_isolate(State: &Entity<InputState>, window: &mut Window, Cx: &mut App) {

	let Val = State.read(Cx).value();
	let Plain = strip_edit_marks(&Val);
	let (Shown, Offset) = edit_text(&Plain);
	if Shown == Val.as_str() {
		return;
	}
	let Range = State.read(Cx).selected_range();
	let Reversed = State.read(Cx).is_selection_reversed();
	let Marks = box_marks(&Val);
	let At = |I: usize| {
		let Gone: usize = Marks.iter().filter(|&&M| M < I).count() * '\u{2069}'.len_utf8();
		(I.saturating_sub(Gone) + Offset).min(Shown.len())
	};
	let Range = At(Range.start)..At(Range.end);
	State.update(Cx, |S, Cx| {
		S.set_value(Shown, window, Cx);
		S.set_selected_range_with_direction(Range, Reversed, Cx);
	});

}

pub fn capacity_line(Free: &str, FreeWord: &str, Total: &str) -> String {
	if has_rtl(FreeWord) && !first_strong_is_rtl(Free) {
		format!("\u{2067}\u{2066}{Free}\u{2069} {FreeWord} / \u{2066}{Total}\u{2069}\u{2069}")
	} else {
		format!("{Free} {FreeWord} / {Total}")
	}
}

pub fn size_after_name(Size: &str) -> String {
	if first_strong_is_rtl(Size) { format!("\u{202B}{Size}\u{202C}") } else { Size.to_owned() }
}

pub fn at_trailing_edge<E: Styled>(El: E, Rtl: bool) -> E {
	if Rtl { El.left_0() } else { El.right_0() }
}

pub fn at_leading_edge<E: Styled>(El: E, Rtl: bool) -> E {
	if Rtl { El.right_0() } else { El.left_0() }
}

pub fn past_trailing_edge<E: Styled>(El: E, Width: f32, Rtl: bool) -> E {
	if Rtl { El.left(gpui::px(-Width)) } else { El.right(gpui::px(-Width)) }
}

pub fn widened(From: f32, To: f32, Rtl: bool) -> f32 {
	if Rtl { From - To } else { To - From }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn display_paths_keep_disk_order() {

		for Path in [r"C:\مشاريع\العميل\Logo-v2.psd", r"\\server\Share\حساب\تقرير 2026.pdf", "/tmp/صور/ملف/"] {
			let Label = display_path(Path);
			assert_eq!(Label.replace('\u{200e}', ""), Path);
			assert_eq!(Label.matches('\u{200e}').count(), 1 + 2 * Path.matches(['\\', '/']).count());
		}
		assert_eq!(display_path(r"C:\Users\demo"), r"C:\Users\demo");

	}

	#[test]
	fn dragging_a_column_edge_outwards_widens_it_in_both_directions() {

		assert_eq!(widened(100., 140., false), 40.);
		assert_eq!(widened(100., 60., true), 40.);
		assert_eq!(widened(100., 140., true), -40.);

	}

	#[test]
	fn isolates_only_rtl_first_strong_display_text() {

		assert_eq!(display_text("سلام"), "\u{2067}سلام\u{2069}");
		assert_eq!(display_text("\u{2067}سلام\u{2069}"), "\u{2067}سلام\u{2069}");
		assert_eq!(display_text("Folder سلام"), "Folder سلام");
		assert_eq!(display_text("123 سلام"), "\u{2067}123 سلام\u{2069}");

	}

	#[test]
	fn a_rename_box_holds_the_row_isolate_and_gives_the_name_back() {

		let (Shown, Offset) = edit_text("سلام.mp4");
		assert_eq!(Shown, "\u{2067}سلام.mp4\u{2069}");
		assert_eq!(Offset, 3);
		assert_eq!(strip_edit_marks(&Shown), "سلام.mp4");
		let (Shown, Offset) = edit_text("clip.mp4");
		assert_eq!((Shown.as_str(), Offset), ("clip.mp4", 0));
		assert_eq!(strip_edit_marks(&Shown), "clip.mp4");

	}

	#[test]
	fn a_rename_box_gives_back_a_name_with_its_own_isolate_marks() {
		for Name in [
			"\u{2067}سلام\u{2069}.mp4",
			"سلام \u{2066}clip\u{2069}.mp4",
			"clip \u{2067}سلام\u{2069}.mp4",
			"\u{2066}clip\u{2069}.mp4",
		] {
			let (Shown, _) = edit_text(Name);
			assert_eq!(strip_edit_marks(&Shown), Name, "{Name:?}");
		}
	}

	#[test]
	fn half_of_the_boxes_pair_never_reaches_the_name() {

		assert_eq!(strip_edit_marks("\u{2067}سلام.mp4"), "سلام.mp4");
		assert_eq!(strip_edit_marks("سلام.mp4\u{2069}"), "سلام.mp4");
		assert_eq!(strip_edit_marks("\u{2067}سلام \u{2066}clip\u{2069}.mp4"), "سلام \u{2066}clip\u{2069}.mp4");
		assert_eq!(strip_edit_marks("clip.mp4"), "clip.mp4");
		assert_eq!(strip_edit_marks("clip \u{2067}سلام\u{2069}.mp4"), "clip \u{2067}سلام\u{2069}.mp4");

	}

	#[test]
	fn text_typed_outside_the_boxes_pair_does_not_save_the_marks() {

		assert_eq!(strip_edit_marks("\u{2067}ملف.txt\u{2069}1"), "ملف.txt1");
		assert_eq!(strip_edit_marks("x\u{2067}ملف.txt\u{2069}"), "xملف.txt");
		assert_eq!(strip_edit_marks(" \u{2067}ملف.txt\u{2069}"), " ملف.txt");
		assert_eq!(strip_edit_marks("clip \u{2067}سلام\u{2069}"), "clip \u{2067}سلام\u{2069}");

	}

	#[test]
	fn a_capacity_line_keeps_each_size_with_its_unit_in_arabic() {

		assert_eq!(capacity_line("120 GB", "فارغ", "1.00 TB"), "\u{2067}\u{2066}120 GB\u{2069} فارغ / \u{2066}1.00 TB\u{2069}\u{2069}");
		assert_eq!(capacity_line("120 GB", "free", "1.00 TB"), "120 GB free / 1.00 TB");

	}

	#[test]
	fn a_capacity_line_with_arabic_units_needs_no_marks() {
		assert_eq!(capacity_line("120 غيغابايت", "فارغ", "1.00 تيرابايت"), "120 غيغابايت فارغ / 1.00 تيرابايت");
	}

	#[test]
	fn a_size_after_a_latin_name_is_embedded_only_with_an_arabic_unit() {

		assert_eq!(size_after_name("3.70 غيغابايت"), "\u{202B}3.70 غيغابايت\u{202C}");
		assert_eq!(size_after_name("3.70 GB"), "3.70 GB");
		assert_eq!(size_after_name("3,70 ГБ"), "3,70 ГБ");

	}
}

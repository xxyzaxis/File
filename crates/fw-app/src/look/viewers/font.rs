use std::borrow::Cow;

use gpui::*;
use fw_ui::v_flex;

use crate::look::viewer::{Prepared, Probe, Viewer};

const EXTENSIONS: &[&str] = &["ttf", "otf", "ttc", "otc"];
const SIZES: &[f32] = &[12.0, 18.0, 24.0, 36.0, 48.0, 72.0];

#[derive(Default)]
pub struct FontViewer {
	info: Option<FontInfo>,
	error: Option<String>,
}

struct FontInfo {
	family: SharedString,
	style: String,
	glyphs: u16,
}

fn read_info(Data: &[u8]) -> Option<FontInfo> {

	let Face = ttf_parser::Face::parse(Data, 0).ok()?;
	let Name = |Ids: &[u16]| {
		for Id in Ids {
			let mut Fallback = None;
			for N in Face.names().into_iter().filter(|N| N.name_id == *Id) {
				if let Some(S) = N.to_string() {
					if N.language_id == 0x0409 {
						return Some(S);
					}
					Fallback.get_or_insert(S);
				}
			}
			if Fallback.is_some() {
				return Fallback;
			}
		}
		None
	};
	let Family = Name(&[ttf_parser::name_id::TYPOGRAPHIC_FAMILY, ttf_parser::name_id::FAMILY])?;
	let Style = Name(&[ttf_parser::name_id::TYPOGRAPHIC_SUBFAMILY, ttf_parser::name_id::SUBFAMILY]).unwrap_or_default();
	Some(FontInfo { family: Family.into(), style: Style, glyphs: Face.number_of_glyphs() })

}

impl Viewer for FontViewer {
	fn name(&self) -> &'static str {
		"font"
	}
	fn priority(&self) -> i32 {
		-4
	}
	fn can_handle(&self, F: &Probe) -> bool {
		F.is_file() && EXTENSIONS.contains(&F.ext.as_str())
	}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared {

		match std::fs::read(&F.path) {
			Ok(Data) => match read_info(&Data) {
				Some(Info) => {
					if let Err(E) = Cx.text_system().add_fonts(vec![Cow::Owned(Data)]) {
						self.error = Some(E.to_string());
					} else {
						self.info = Some(Info);
					}
				}
				None => self.error = Some(crate::t!("Yazı tipi okunamadı").to_string()),
			},
			Err(E) => self.error = Some(E.to_string()),
		}
		Prepared::new((900.0, 760.0), super::file_name(&F.path))

	}
	fn render(&mut self, Window: &mut Window, _cx: &mut App) -> AnyElement {

		let P = crate::theme::Palette::for_window(Window);
		let Some(Info) = &self.info else {
			return div().size_full().p_4().text_color(P.danger).child(self.error.clone().unwrap_or_default()).into_any_element();
		};
		let mut Col = v_flex()
			.gap_3()
			.child(
				v_flex()
					.gap_1()
					.child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(Info.family.clone()))
					.child(div().text_sm().text_color(P.text_secondary).child(format!("{} · {} {}", Info.style, Info.glyphs, crate::t!("glif")))),
			)
			.child(
				div()
					.font_family(Info.family.clone())
					.text_size(px(28.))
					.child("AaBbCcÇçDdEeFfGgĞğHhIıİiJjKkLlMmNnOoÖöPpRrSsŞşTtUuÜüVvYyZz 0123456789"),
			);
		for Size in SIZES {
			Col = Col.child(
				div()
					.flex()
					.items_baseline()
					.gap_3()
					.child(div().w(px(36.)).flex_shrink_0().text_xs().text_color(P.text_tertiary).child(format!("{Size}")))
					.child(
						div()
							.font_family(Info.family.clone())
							.text_size(px(*Size))
							.whitespace_nowrap()
							.overflow_hidden()
							.child("Pijamalı hasta yağız şoföre çabucak güvendi. The quick brown fox jumps over the lazy dog."),
					),
			);
		}
		div()
			.id("dl-font")
			.size_full()
			.overflow_y_scroll()
			.bg(P.content_bg)
			.text_color(P.text)
			.p_8()
			.child(Col)
			.into_any_element()

	}
	fn cleanup(&mut self) {

		self.info = None;
		self.error = None;

	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn reads_a_system_font() {

		let Path = std::path::Path::new(r"C:\Windows\Fonts\segoeui.ttf");
		let Ok(Data) = std::fs::read(Path) else { return };
		let Info = super::read_info(&Data).expect("Segoe UI parses");
		assert_eq!(&*Info.family, "Segoe UI");
		assert!(Info.glyphs > 1000);

	}
}

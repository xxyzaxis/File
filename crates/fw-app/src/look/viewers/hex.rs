use std::path::Path;
use std::sync::Arc;

use gpui::*;
use fw_ui::{h_flex, v_flex};

use crate::look::viewer::{Prepared, Probe, Viewer, looks_like_text};
use crate::t;

const SHOW_MAX: usize = 256 << 10;

const INFO_CARD: &[&str] = &["exe", "dll", "sys", "ocx", "cpl", "scr", "drv", "efi", "mui", "ax", "cer", "crt", "der", "pem"];

#[derive(Default)]
pub struct HexViewer {
	view: Option<Entity<HexView>>,
}

impl Viewer for HexViewer {
	fn name(&self) -> &'static str {
		"hex"
	}
	fn priority(&self) -> i32 {
		-50
	}
	fn can_handle(&self, F: &Probe) -> bool {
		F.is_file()
			&& !F.head.is_empty()
			&& !looks_like_text(&F.head)
			&& !INFO_CARD.contains(&F.ext.as_str())
			&& fw_win::apppkg::kind_of(&F.path).is_none()
			&& !F.head.starts_with(b"ELF")
	}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared {

		let path = F.path.clone();
		self.view = Some(Cx.new(|_| HexView::new(&path)));
		Prepared::new((980.0, 680.0), super::file_name(&F.path))

	}
	fn render(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
		self.view.as_ref().map_or_else(|| div().into_any_element(), |V| V.clone().into_any_element())
	}
	fn cleanup(&mut self) {
		self.view = None;
	}
}

pub struct HexView {
	bytes: Arc<Vec<u8>>,
	stream: Option<&'static str>,
	total: u64,
	error: Option<String>,
	scroll: UniformListScrollHandle,
}

fn read_head(path: &Path) -> std::io::Result<(Vec<u8>, u64)> {

	use std::io::Read;
	let F = std::fs::File::open(path)?;
	let Total = F.metadata()?.len();
	let mut Buf = Vec::with_capacity(SHOW_MAX.min(Total as usize));
	F.take(SHOW_MAX as u64).read_to_end(&mut Buf)?;
	Ok((Buf, Total))

}

pub(crate) fn row_text(Bytes: &[u8], Row: usize) -> (String, String, String) {

	let Start = Row * 16usize;
	let Chunk = &Bytes[Start.min(Bytes.len())..(Start + 16usize).min(Bytes.len())];
	let mut Hex = String::with_capacity(16usize * 3 + 1);
	for I in 0..16usize {
		if I == 8 {
			Hex.push(' ');
		}
		match Chunk.get(I) {
			Some(B) => Hex.push_str(&format!("{B:02X} ")),
			None => Hex.push_str("   "),
		}
	}
	let Ascii: String = Chunk.iter().map(|&B| if (0x20..0x7f).contains(&B) { B as char } else { '·' }).collect();
	(format!("{Start:08X}"), Hex.trim_end().to_string(), Ascii)

}

impl HexView {
	fn new(path: &Path) -> Self {

		let (Bytes, Total, Error) = match read_head(path) {
			Ok((B, T)) => (B, T, None),
			Err(E) => (Vec::new(), 0, Some(E.to_string())),
		};
		let Stream = raw_video_stream(&Bytes);
		Self { bytes: Arc::new(Bytes), stream: Stream, total: Total, error: Error, scroll: UniformListScrollHandle::new() }

	}
}

fn raw_video_stream(Bytes: &[u8]) -> Option<&'static str> {

	match Bytes {
		[0, 0, 0, 1, N, ..] | [0, 0, 1, N, ..] if N & 0x80 == 0 => {}
		_ => return None,
	}
	let Nals = || {
		Bytes.windows(3).enumerate().filter(|(_, W)| *W == [0, 0, 1]).map(|(I, _)| (Bytes.get(I + 3).copied(), Bytes.get(I + 4).copied()))
	};
	if Nals().any(|(N, N2)| matches!((N, N2), (Some(N), Some(N2)) if N & 0x81 == 0 && matches!((N >> 1) & 0x3F, 32..=35) && N2 & 7 != 0)) {
		return Some("H.265");
	}
	if Nals().any(|(N, _)| N.is_some_and(|N| N & 0x80 == 0 && matches!(N & 0x1F, 7..=9))) {
		return Some("H.264");
	}
	None

}

impl Render for HexView {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {

		let P = crate::theme::Palette::for_window(window);
		if let Some(E) = &self.error {
			return div().size_full().p_4().text_color(P.danger).child(E.clone()).into_any_element();
		}
		let Rows = self.bytes.len().div_ceil(16usize);
		let Partial = (self.bytes.len() as u64) < self.total;
		let Note = if Partial {
			format!("{} · {}", fw_core::format::size(self.total), t!("İlk 256 KB gösteriliyor"))
		} else {
			fw_core::format::size(self.total)
		};
		let Note = match self.stream {
			Some(Codec) => format!("{Note} · {}", t!("ham {codec} video akışı: kabı yok, bu yüzden oynatılamıyor").replace("{codec}", Codec)),
			None => Note,
		};
		let Mono = || div().font_family("Cascadia Mono").text_size(px(13.));
		let (TextC, DimC, FaintC) = (P.text, P.text_secondary, P.text_tertiary);
		let Head = h_flex()
			.px_4()
			.h(px(30.))
			.flex_shrink_0()
			.gap_6()
			.items_center()
			.border_b_1()
			.border_color(P.divider)
			.child(Mono().w(px(76.)).text_color(FaintC).child(t!("Ofset")))
			.child(Mono().w(px(420.)).text_color(FaintC).child("00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F"))
			.child(Mono().text_color(FaintC).child("ASCII"));
		let Bytes = self.bytes.clone();
		v_flex()
			.size_full()
			.bg(P.content_bg)
			.child(h_flex().px_4().py_2().gap_3().items_center().text_sm().text_color(DimC).child(Note))
			.child(Head)
			.child(
				uniform_list("hex-rows", Rows, cx.processor(move |_this, Range: std::ops::Range<usize>, _window, _cx| {
					Range
						.map(|R| {
							let (Off, Hex, Ascii) = row_text(&Bytes, R);
							h_flex()
								.px_4()
								.h(px(22.))
								.gap_6()
								.items_center()
								.child(Mono().w(px(76.)).text_color(FaintC).child(Off))
								.child(Mono().w(px(420.)).text_color(TextC).child(Hex))
								.child(Mono().text_color(DimC).child(Ascii))
								.into_any_element()
						})
						.collect()
				}))
				.track_scroll(&self.scroll)
				.flex_1(),
			)
			.into_any_element()

	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn rows_have_offset_hex_and_ascii() {

		let Data: Vec<u8> = (0u8..20).chain(b"Hi!".iter().copied()).collect();
		let (Off, Hex, Ascii) = super::row_text(&Data, 0);
		assert_eq!(Off, "00000000");
		assert_eq!(Hex, "00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F");
		assert_eq!(Ascii.chars().count(), 16);
		let (Off, Hex, Ascii) = super::row_text(&Data, 1);
		assert_eq!(Off, "00000010");
		assert_eq!(Hex, "10 11 12 13 48 69 21");
		assert_eq!(Ascii, "····Hi!");

	}
}

#[cfg(test)]
mod raw_stream_tests {
	use super::raw_video_stream;

	#[test]
	fn a_raw_video_stream_is_told_by_its_first_bytes() {

		assert_eq!(raw_video_stream(&[0, 0, 0, 1, 0x40, 0x01, 0x0C]), Some("H.265"));
		assert_eq!(raw_video_stream(&[0, 0, 0, 1, 0x67, 0x64, 0x00]), Some("H.264"));
		assert_eq!(raw_video_stream(&[0, 0, 1, 0x09, 0xF0]), Some("H.264"));
		assert_eq!(raw_video_stream(b"PK a zip"), None);
		assert_eq!(raw_video_stream(&[0, 0, 0, 1, 0x80]), None, "a forbidden bit set is no stream");
		assert_eq!(raw_video_stream(&[]), None);

	}

	#[test]
	fn a_stream_that_starts_with_a_slice_is_told_by_its_later_parameter_sets() {

		let mut H264 = vec![0, 0, 0, 1, 0x61, 0xe0, 0x40, 0x00, 0x58];
		H264.extend(std::iter::repeat_n(0x55, 1000));
		H264.extend([0, 0, 0, 1, 0x67, 0x64, 0x00, 0x1f, 0, 0, 1, 0x68, 0xee]);
		assert_eq!(raw_video_stream(&H264), Some("H.264"));
		let mut H265 = vec![0, 0, 0, 1, 0x02, 0x01, 0xd0];
		H265.extend(std::iter::repeat_n(0x55, 500));
		H265.extend([0, 0, 1, 0x28, 0x01, 0xaf, 0, 0, 0, 1, 0x40, 0x01, 0x0c]);
		assert_eq!(raw_video_stream(&H265), Some("H.265"));
		let mut Slices = vec![0, 0, 0, 1, 0x61, 0xe0];
		Slices.extend(std::iter::repeat_n(0x55, 100));
		Slices.extend([0, 0, 1, 0x41, 0x9a]);
		assert_eq!(raw_video_stream(&Slices), None);

	}
}

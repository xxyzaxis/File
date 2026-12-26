pub mod archive;
pub mod compare;
pub(crate) mod code_syntax;
pub mod csv;
pub mod document;
pub mod email;
pub mod font;
pub mod hex;
pub mod image;
pub mod info;
pub mod markdown;
pub mod pdf;
pub mod rd_video;
pub mod text;
mod text_select;
pub mod video;
pub mod zoom;

use super::viewer::Viewer;

pub fn all() -> Vec<Box<dyn Viewer>> {
	vec![
		Box::new(image::ImageViewer::default()),
		Box::new(video::VideoViewer::default()),
		Box::new(pdf::PdfViewer::default()),
		Box::new(document::DocumentViewer::default()),
		Box::new(archive::ArchiveViewer::default()),
		Box::new(markdown::MarkdownViewer::default()),
		Box::new(csv::CsvViewer::default()),
		Box::new(email::EmailViewer::default()),
		Box::new(font::FontViewer::default()),
		Box::new(hex::HexViewer::default()),
		Box::new(text::TextViewer::default()),
	]
}

pub(crate) fn file_name(P: &std::path::Path) -> String {

	let Name = P.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_else(|| P.to_string_lossy().into_owned());
	crate::rtl::display_text(&Name)

}

use std::path::{Path, PathBuf};

use anyhow::Context;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocFormat {
	Txt,
	Md,
	Html,
	Docx,
	Epub,
	Odt,
	Pdf,
}

impl DocFormat {
	pub fn source_of_ext(Ext: &str) -> Option<DocFormat> {
		match Ext {
			"txt" | "text" => Some(DocFormat::Txt),
			"md" | "markdown" => Some(DocFormat::Md),
			"html" | "htm" | "xhtml" => Some(DocFormat::Html),
			"docx" => Some(DocFormat::Docx),
			"epub" => Some(DocFormat::Epub),
			"odt" => Some(DocFormat::Odt),
			_ => None,
		}
	}

	pub fn ext(self) -> &'static str {
		match self {
			DocFormat::Txt => "txt",
			DocFormat::Md => "md",
			DocFormat::Html => "html",
			DocFormat::Docx => "docx",
			DocFormat::Epub => "epub",
			DocFormat::Odt => "odt",
			DocFormat::Pdf => "pdf",
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			DocFormat::Txt => "TXT",
			DocFormat::Md => "Markdown",
			DocFormat::Html => "HTML",
			DocFormat::Docx => "DOCX",
			DocFormat::Epub => "EPUB",
			DocFormat::Odt => "ODT",
			DocFormat::Pdf => "PDF",
		}
	}

	fn targets(self) -> &'static [DocFormat] {
		match self {
			DocFormat::Txt | DocFormat::Md | DocFormat::Html => &[DocFormat::Pdf, DocFormat::Docx],
			DocFormat::Docx | DocFormat::Epub | DocFormat::Odt => &[DocFormat::Pdf, DocFormat::Txt, DocFormat::Md, DocFormat::Html],
			DocFormat::Pdf => &[],
		}
	}
}

pub const LAYOUT_NOTE: &str = "the page layout of the source is not kept: the text is set again on A4 pages";

pub fn document_targets<'a>(Exts: impl IntoIterator<Item = &'a str>) -> Vec<DocFormat> {

	let mut Common: Option<Vec<DocFormat>> = None;
	for Ext in Exts {
		let Some(F) = DocFormat::source_of_ext(Ext) else { return Vec::new() };
		Common = Some(match Common {
			None => F.targets().to_vec(),
			Some(SoFar) => SoFar.into_iter().filter(|T| F.targets().contains(T)).collect(),
		});
	}
	Common.unwrap_or_default()

}

pub fn is_document_source(Ext: &str) -> bool {
	matches!(DocFormat::source_of_ext(Ext), Some(DocFormat::Docx | DocFormat::Epub | DocFormat::Odt))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
	pub data: Vec<u8>,
	pub ext: &'static str,
	pub width: u32,
	pub height: u32,
	pub alt: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
	pub text: String,
	pub bold: bool,
	pub italic: bool,
	pub code: bool,
	pub link: Option<String>,
}

impl Span {
	pub fn plain(Text: impl Into<String>) -> Span {
		Span { text: Text.into(), ..Span::default() }
	}

	pub fn line_break() -> Span {
		Span::plain("\n")
	}
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
	Heading(u8, Vec<Span>),
	Para(Vec<Span>),
	List { ordered: bool, start: u32, items: Vec<Vec<Block>> },
	Code(String),
	Quote(Vec<Block>),
	Table { rows: Vec<Vec<Vec<Span>>>, header: bool },
	Rule,
	Image(Image),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
	pub title: String,
	pub blocks: Vec<Block>,
	pub landscape: bool,
	pub notes: Vec<String>,
}

#[derive(Debug)]
pub struct Converted {
	pub files: Vec<PathBuf>,
	pub notes: Vec<String>,
}

pub const MAX_DOC_BYTES: u64 = 256 * 1024 * 1024;

pub fn read_document(Source: &Path) -> anyhow::Result<Document> {

	let From = DocFormat::source_of_ext(&crate::ext_of(Source)).ok_or_else(|| anyhow::anyhow!("{} is not a document the converter takes", Source.display()))?;
	let Size = std::fs::metadata(Source).with_context(|| Source.display().to_string())?.len();
	anyhow::ensure!(Size <= MAX_DOC_BYTES, "the file is larger than {} MB", MAX_DOC_BYTES / 1024 / 1024);
	let Title = Source.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_default();
	let Dir = Source.parent().unwrap_or_else(|| Path::new("."));
	let mut Doc = match From {
		DocFormat::Txt => crate::doc_read::plain(&crate::text::decode_text(&std::fs::read(Source)?)),
		DocFormat::Md => crate::doc_read::markdown(&crate::text::decode_text(&std::fs::read(Source)?), Some(Dir)),
		DocFormat::Html => crate::doc_read::html(&crate::text::decode_text(&std::fs::read(Source)?), Some(Dir)),
		DocFormat::Docx => crate::doc_read::docx(&std::fs::read(Source)?)?,
		DocFormat::Epub => crate::doc_read::epub(&std::fs::read(Source)?)?,
		DocFormat::Odt => crate::doc_read::odt(&std::fs::read(Source)?)?,
		DocFormat::Pdf => anyhow::bail!("PDF is read by the system's own renderer, not as a document"),
	};
	if Doc.title.is_empty() {
		Doc.title = Title;
	}
	Ok(Doc)

}

pub fn write_document(Doc: &Document, To: DocFormat, Notes: &mut Vec<String>) -> anyhow::Result<Vec<u8>> {
	write_document_with_template(Doc, To, None, Notes)
}

pub fn write_document_with_template(Doc: &Document, To: DocFormat, DocxTemplate: Option<&Path>, Notes: &mut Vec<String>) -> anyhow::Result<Vec<u8>> {
	match To {
		DocFormat::Txt => Ok(crate::doc_write::txt(Doc, Notes).into_bytes()),
		DocFormat::Md => Ok(crate::doc_write::markdown(Doc, Notes).into_bytes()),
		DocFormat::Html => Ok(crate::doc_write::html(Doc).into_bytes()),
		DocFormat::Docx => match DocxTemplate.filter(|P| !P.as_os_str().is_empty()) {
			Some(path) => {
				let Template = std::fs::read(path).with_context(|| format!("the DOCX template {} could not be read", path.display()))?;
				crate::doc_write::docx_with_template(Doc, Some(&Template), Notes)
			}
			None => crate::doc_write::docx(Doc, Notes),
		},
		DocFormat::Pdf => {
			let Fonts = crate::pdf::system_fonts().context("no font was found to write the PDF with (Segoe UI or Arial in the Windows fonts folder)")?;
			crate::pdf::document_pdf(Doc, &Fonts, Notes)
		}
		DocFormat::Epub | DocFormat::Odt => anyhow::bail!("{} cannot be written by the converter", To.label()),
	}
}

pub fn convert_document_file(Source: &Path, To: DocFormat) -> anyhow::Result<Converted> {
	convert_document_file_with_template(Source, To, None)
}

pub fn convert_document_file_with_template(Source: &Path, To: DocFormat, DocxTemplate: Option<&Path>) -> anyhow::Result<Converted> {

	anyhow::ensure!(
		DocFormat::source_of_ext(&crate::ext_of(Source)).is_some_and(|f| f.targets().contains(&To)),
		"{} cannot be turned into {}",
		Source.display(),
		To.label()
	);
	let From = Source.to_path_buf();
	let Template = if To == DocFormat::Docx { DocxTemplate.map(Path::to_path_buf) } else { None };
	let (Bytes, Notes) = std::thread::Builder::new()
		.name("fw-convert-document".into())
		.stack_size(128 * 1024 * 1024)
		.spawn(move || -> anyhow::Result<(Vec<u8>, Vec<String>)> {
			let mut Doc = read_document(&From)?;
			let mut Notes = std::mem::take(&mut Doc.notes);
			if To == DocFormat::Pdf && is_document_source(&crate::ext_of(&From)) {
				Notes.insert(0, LAYOUT_NOTE.to_string());
			}
			let Bytes = write_document_with_template(&Doc, To, Template.as_deref(), &mut Notes)?;
			Ok((Bytes, Notes))
		})?
		.join()
		.map_err(|_| anyhow::anyhow!("the file could not be read"))??;
	let Dir = Source.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", Source.display()))?;
	let path = crate::write_new(Dir, &crate::target_name(Source, To.ext()), &Bytes)?;
	Ok(Converted { files: vec![path], notes: Notes })

}

pub fn spans_text(Spans: &[Span]) -> String {
	Spans.iter().map(|S| S.text.as_str()).collect()
}

pub fn natural_cmp(A: &str, B: &str) -> std::cmp::Ordering {

	use std::cmp::Ordering;
	let A: Vec<char> = A.chars().flat_map(char::to_lowercase).collect();
	let B: Vec<char> = B.chars().flat_map(char::to_lowercase).collect();
	let (mut I, mut J) = (0, 0);
	while I < A.len() && J < B.len() {
		if A[I].is_ascii_digit() && B[J].is_ascii_digit() {
			let Run = |V: &[char], From: usize| V[From..].iter().take_while(|C| C.is_ascii_digit()).count();
			let (La, Lb) = (Run(&A, I), Run(&B, J));
			let Na: String = A[I..I + La].iter().collect();
			let Nb: String = B[J..J + Lb].iter().collect();
			let (Ta, Tb) = (Na.trim_start_matches('0'), Nb.trim_start_matches('0'));
			let Ord = Ta.len().cmp(&Tb.len()).then_with(|| Ta.cmp(Tb));
			if Ord != Ordering::Equal {
				return Ord;
			}
			I += La;
			J += Lb;
		} else {
			if A[I] != B[J] {
				return A[I].cmp(&B[J]);
			}
			I += 1;
			J += 1;
		}
	}
	(A.len() - I).cmp(&(B.len() - J))

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn targets_follow_the_source_and_a_mixed_selection_gets_what_all_share() {

		assert_eq!(document_targets(["md"]), [DocFormat::Pdf, DocFormat::Docx]);
		assert_eq!(document_targets(["docx"]), [DocFormat::Pdf, DocFormat::Txt, DocFormat::Md, DocFormat::Html]);
		assert_eq!(document_targets(["epub", "docx"]), [DocFormat::Pdf, DocFormat::Txt, DocFormat::Md, DocFormat::Html]);
		assert_eq!(document_targets(["odt", "epub"]), [DocFormat::Pdf, DocFormat::Txt, DocFormat::Md, DocFormat::Html]);
		assert_eq!(document_targets(["md", "docx"]), [DocFormat::Pdf], "a note and a Word file can both become a PDF");
		assert!(document_targets(["md", "png"]).is_empty());
		assert!(document_targets(Vec::<&str>::new()).is_empty());

	}

	#[test]
	fn natural_order_puts_2_before_10() {

		let mut V = vec!["img10.png", "Img2.png", "img1.png", "img02b.png"];
		V.sort_by(|A, B| natural_cmp(A, B));
		assert_eq!(V, ["img1.png", "Img2.png", "img02b.png", "img10.png"]);

	}

	fn tmp(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-convert-doc-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn png(W: u32, H: u32) -> Vec<u8> {

		let mut Out = std::io::Cursor::new(Vec::new());
		image::RgbaImage::from_pixel(W, H, image::Rgba([10, 120, 200, 255])).write_to(&mut Out, image::ImageFormat::Png).unwrap();
		Out.into_inner()

	}

	#[test]
	fn a_file_is_converted_beside_itself_with_its_picture_and_never_over_another() {

		let Dir = tmp("file");
		std::fs::write(Dir.join("pic.png"), png(30, 20)).unwrap();
		std::fs::write(Dir.join("doc.md"), "# T

text ![a picture](pic.png) and ![web](https://example.com/x.png)
").unwrap();
		let Made = convert_document_file(&Dir.join("doc.md"), DocFormat::Docx).unwrap();
		assert_eq!(Made.files, [Dir.join("doc.docx")]);
		assert_eq!(Made.notes, ["1 picture(s) that live on the web were not downloaded"]);
		let Back = crate::doc_read::docx(&std::fs::read(&Made.files[0]).unwrap()).unwrap();
		assert!(Back.blocks.iter().any(|b| matches!(b, Block::Image(i) if i.width == 30 && i.height == 20 && i.alt == "a picture")));
		let Again = convert_document_file(&Dir.join("doc.md"), DocFormat::Docx).unwrap();
		assert_eq!(Again.files, [Dir.join("doc (2).docx")]);
		assert!(convert_document_file(&Dir.join("doc.md"), DocFormat::Epub).is_err());
		assert!(convert_document_file(&Dir.join("doc.docx"), DocFormat::Docx).is_err());
		if crate::pdf::system_fonts().is_some() {
			let Pdf = convert_document_file(&Dir.join("doc.md"), DocFormat::Pdf).unwrap();
			assert!(std::fs::read(&Pdf.files[0]).unwrap().starts_with(b"%PDF-1.5"));
			assert!(!Pdf.notes.iter().any(|n| n == LAYOUT_NOTE), "a note's own layout is what the PDF has");
			let FromWord = convert_document_file(&Dir.join("doc.docx"), DocFormat::Pdf).unwrap();
			assert_eq!(FromWord.files, [Dir.join("doc (2).pdf")]);
			assert!(std::fs::read(&FromWord.files[0]).unwrap().starts_with(b"%PDF-1.5"));
			assert_eq!(FromWord.notes.first().map(String::as_str), Some(LAYOUT_NOTE));
		}
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_docx_template_carries_its_styles_theme_and_page_setup() {

		use std::io::{Read as _, Write as _};
		let Dir = tmp("template");
		std::fs::write(Dir.join("doc.md"), "# Title\n\nText **bold** and `code`.\n").unwrap();
		let Template = {
			let mut Z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
			let O = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
			{
				let mut Put = |N: &str, D: &str| {
					Z.start_file(N, O).unwrap();
					Z.write_all(D.as_bytes()).unwrap();
				};
				Put("[Content_Types].xml", r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#);
				Put("word/styles.xml", r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/><w:sz w:val="28"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:rPr><w:color w:val="123456"/><w:sz w:val="56"/></w:rPr></w:style></w:styles>"#);
				Put("word/document.xml", r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720" w:header="360" w:footer="360" w:gutter="0"/></w:sectPr></w:body></w:document>"#);
				Put("word/theme/theme1.xml", r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Custom"/>"#);
			}
			Z.finish().unwrap().into_inner()
		};
		let TemplatePath = Dir.join("reference.docx");
		std::fs::write(&TemplatePath, Template).unwrap();
		let Made = convert_document_file_with_template(&Dir.join("doc.md"), DocFormat::Docx, Some(&TemplatePath)).unwrap();
		let Bytes = std::fs::read(&Made.files[0]).unwrap();
		let mut Zip = zip::ZipArchive::new(std::io::Cursor::new(Bytes.clone())).unwrap();
		let mut Part = |Name: &str| {
			let mut S = String::new();
			Zip.by_name(Name).unwrap().read_to_string(&mut S).unwrap();
			S
		};
		let Styles = Part("word/styles.xml");
		assert!(Styles.contains("w:ascii=\"Georgia\""), "template defaults kept");
		assert!(Styles.contains("w:color w:val=\"123456\""), "template heading style used");
		assert!(Styles.contains("w:styleId=\"Code\""), "the built-in styles the template lacks are added");
		let Doc = Part("word/document.xml");
		assert!(Doc.contains("w:w=\"12240\""), "template page size used");
		assert!(Doc.contains("w:top=\"720\""), "template margins used");
		let Rels = Part("word/_rels/document.xml.rels");
		assert!(Rels.contains("relationships/theme"), "theme related");
		assert!(Zip.by_name("word/theme/theme1.xml").is_ok(), "theme part carried");
		let Back = crate::doc_read::docx(&Bytes).unwrap();
		assert!(matches!(&Back.blocks[0], Block::Heading(1, S) if spans_text(S) == "Title"));
		std::fs::write(Dir.join("bad.docx"), b"not a zip").unwrap();
		let Failure = convert_document_file_with_template(&Dir.join("doc.md"), DocFormat::Docx, Some(&Dir.join("bad.docx"))).unwrap_err();
		assert!(format!("{Failure:#}").contains("template"), "{Failure:#}");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_file_nested_thousands_deep_is_converted_not_a_crash() {

		let Dir = tmp("deep");
		std::fs::write(Dir.join("q.md"), format!("{}deep
", "> ".repeat(5000))).unwrap();
		std::fs::write(Dir.join("d.html"), format!("{}deep{}", "<div>".repeat(20000), "</div>".repeat(20000))).unwrap();
		let Q = convert_document_file(&Dir.join("q.md"), DocFormat::Docx).unwrap();
		assert!(Q.notes.iter().any(|n| n.contains("nesting deeper")), "{:?}", Q.notes);
		let D = convert_document_file(&Dir.join("d.html"), DocFormat::Docx).unwrap();
		assert!(D.files[0].exists());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn an_epub_is_read_in_spine_order_with_its_picture_and_a_protected_one_is_refused() {

		use std::io::Write;
		let Build = |Encryption: Option<&str>| {
			let mut Z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
			let O = zip::write::SimpleFileOptions::default();
			let mut Put = |N: &str, D: &[u8]| {
				Z.start_file(N, O).unwrap();
				Z.write_all(D).unwrap();
			};
			Put("META-INF/container.xml", b"<container xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"OPS/book.opf\"/></rootfiles></container>");
			Put("OPS/book.opf", b"<package xmlns=\"http://www.idpf.org/2007/opf\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>Book</dc:title></metadata><manifest><item id=\"b\" href=\"b.xhtml\" media-type=\"application/xhtml+xml\"/><item id=\"a\" href=\"a.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine><itemref idref=\"a\"/><itemref idref=\"b\"/></spine></package>");
			Put("OPS/a.xhtml", b"<html><body><h1>One</h1><p>first <img src=\"img/p%201.png\" alt=\"pic\"/></p></body></html>");
			Put("OPS/b.xhtml", b"<html><body><p>second</p></body></html>");
			Put("OPS/img/p 1.png", &png(8, 4));
			if let Some(E) = Encryption {
				Put("META-INF/encryption.xml", E.as_bytes());
			}
			Z.finish().unwrap().into_inner()
		};
		let D = crate::doc_read::epub(&Build(None)).unwrap();
		assert_eq!(D.title, "Book");
		assert!(matches!(&D.blocks[0], Block::Heading(1, s) if spans_text(s) == "One"));
		assert!(matches!(&D.blocks[2], Block::Image(i) if i.width == 8));
		assert!(matches!(D.blocks.last(), Some(Block::Para(s)) if spans_text(s) == "second"));
		let FontsOnly = "<encryption xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><EncryptedData xmlns=\"http://www.w3.org/2001/04/xmlenc#\"><EncryptionMethod Algorithm=\"http://www.idpf.org/2008/embedding\"/></EncryptedData></encryption>";
		assert!(crate::doc_read::epub(&Build(Some(FontsOnly))).is_ok(), "scrambled fonts are no protection");
		let Drm = FontsOnly.replace("http://www.idpf.org/2008/embedding", "http://www.w3.org/2001/04/xmlenc#aes128-cbc");
		let E = crate::doc_read::epub(&Build(Some(&Drm))).unwrap_err();
		assert!(format!("{E:#}").contains("protected"), "{E:#}");

	}
}

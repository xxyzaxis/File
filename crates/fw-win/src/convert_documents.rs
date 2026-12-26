use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fw_convert::{Picture, PictureFormat, PictureOptions};

use crate::convert::Outcome;

fn kept_lossless(Ext: &str) -> bool {
	!(matches!(Ext, "jpg" | "jpeg" | "jpe" | "jfif" | "webp" | "heic" | "heif" | "avif" | "jxl") || fw_convert::is_camera_raw(Ext))
}

fn decode_rgba(Source: &Path) -> anyhow::Result<(u32, u32, Vec<u8>)> {

	crate::shell::ensure_com();
	let Decoded = if fw_convert::is_camera_raw(&fw_convert::ext_of(Source)) { crate::look::decode::decode_raw_whole(Source)? } else { crate::look::decode::decode_whole(Source)? };
	let (Frame, _) = Decoded.frames.into_iter().next().ok_or_else(|| anyhow::anyhow!("the picture has no frame"))?;
	let mut Rgba = Frame.data;
	for Px in Rgba.chunks_exact_mut(4) {
		Px.swap(0, 2);
	}
	Ok((Frame.width, Frame.height, Rgba))

}

pub struct PdfMade {
	pub path: PathBuf,
	pub skipped: Vec<(PathBuf, String)>,
	pub pages: usize,
}

pub fn pictures_to_pdf(
	Sources: &[PathBuf],
	Options: &PictureOptions,
	Cancel: &AtomicBool,
	Progress: &(dyn Fn(u32, u32, &str) + Sync),
) -> anyhow::Result<Option<PdfMade>> {

	let mut Ordered: Vec<&PathBuf> = Sources.iter().collect();
	Ordered.sort_by(|a, B| fw_convert::natural_cmp(&a.file_name().unwrap_or_default().to_string_lossy(), &B.file_name().unwrap_or_default().to_string_lossy()));
	let First = Ordered.first().ok_or_else(|| anyhow::anyhow!("no pictures given"))?;
	let Dir = First.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", First.display()))?;
	let Total = Ordered.len() as u32;
	let mut Pdf = fw_convert::PicturePdf::new();
	let mut Skipped = Vec::new();
	for (I, Source) in Ordered.iter().enumerate() {
		if Cancel.load(Ordering::Relaxed) {
			return Ok(None);
		}
		let Name = Source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		let Lossless = kept_lossless(&fw_convert::ext_of(Source));
		let Added = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
			let (W, H, Rgba) = decode_rgba(Source)?;
			let Lossless = Lossless && (W as u64 * H as u64) <= 24_000_000;
			Pdf.add(&Rgba, W, H, Lossless, Options.quality)
		}))
		.unwrap_or_else(|_| Err(anyhow::anyhow!("the file could not be read as a picture")));
		if let Err(E) = Added {
			Skipped.push(((*Source).clone(), format!("{E:#}")));
		}
		Progress(I as u32 + 1, Total, &Name);
	}
	anyhow::ensure!(!Pdf.is_empty(), "none of the pictures could be read{}", Skipped.first().map(|(_, why)| format!(" ({why})")).unwrap_or_default());
	let Pages = Pdf.len();
	let Stem = if Sources.len() == 1 {
		First.file_stem().map(|S| S.to_string_lossy().into_owned())
	} else {
		Dir.file_name().map(|S| S.to_string_lossy().into_owned())
	}
	.filter(|S| !S.is_empty())
	.unwrap_or_else(|| First.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_else(|| "pictures".into()));
	let Bytes = Pdf.finish(&Stem);
	let path = fw_convert::write_new(Dir, &format!("{Stem}.pdf"), &Bytes)?;
	Ok(Some(PdfMade { path, skipped: Skipped, pages: Pages }))

}

pub fn pictures_to_pdfs(Sources: &[PathBuf], Options: &PictureOptions, Cancel: &AtomicBool, Progress: &(dyn Fn(u32, u32, &str) + Sync)) -> Vec<Outcome> {

	let Total = Sources.len() as u32;
	let mut Out = Vec::new();
	for (I, Source) in Sources.iter().enumerate() {
		if Cancel.load(Ordering::Relaxed) {
			break;
		}
		let Result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| pictures_to_pdf(std::slice::from_ref(Source), Options, Cancel, &|_, _, _| {})))
			.unwrap_or_else(|_| Err(anyhow::anyhow!("the file could not be read as a picture")))
			.and_then(|Made| Made.map(|M| M.path).ok_or_else(|| anyhow::anyhow!("cancelled")));
		let Name = Source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		Out.push(Outcome { source: Source.clone(), result: Result });
		Progress(I as u32 + 1, Total, &Name);
	}
	Out

}

const MAX_PAGE_WIDTH: u32 = crate::look::pdf::MAX_EXPORT_WIDTH;

fn page_width_for(WDip: f32, HDip: f32, Dpi: u32) -> u32 {

	let Scale = Dpi as f32 / 96.0;
	let mut Width = (WDip * Scale).round().clamp(16.0, MAX_PAGE_WIDTH as f32);
	let Height = (HDip * (Width / WDip.max(1.0))).max(1.0);
	let Pixels = f64::from(Width) * f64::from(Height);
	if Pixels > 100_000_000u64 as f64 {
		Width = (f64::from(Width) * (100_000_000u64 as f64 / Pixels).sqrt()).floor() as f32;
	}
	Width.max(16.0) as u32

}

pub struct PagesOutcome {
	pub source: PathBuf,
	pub result: anyhow::Result<Vec<PathBuf>>,
}

pub fn pdf_pages(
	Sources: &[PathBuf],
	Format: PictureFormat,
	Options: &PictureOptions,
	Dpi: u32,
	Cancel: &AtomicBool,
	Progress: &(dyn Fn(u32, u32, &str) + Sync),
) -> Vec<PagesOutcome> {

	crate::shell::ensure_com();
	let mut Opened: Vec<(PathBuf, anyhow::Result<crate::look::pdf::Pdf>)> = Sources.iter().map(|S| (S.clone(), crate::look::pdf::Pdf::open(S, None))).collect();
	let Total: u32 = Opened.iter().map(|(_, P)| P.as_ref().map_or(0, |P| P.page_count())).sum::<u32>().max(1);
	let mut Done = 0u32;
	let mut Out = Vec::new();
	for (Source, Pdf) in Opened.drain(..) {
		if Cancel.load(Ordering::Relaxed) {
			break;
		}
		let Name = Source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		let Result = Pdf.and_then(|Pdf| {
			let Count = Pdf.page_count();
			anyhow::ensure!(Count > 0, "the PDF has no pages");
			let Dir = Source.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", Source.display()))?;
			let Stem = Source.file_stem().map(|S| S.to_string_lossy().into_owned()).filter(|S| !S.is_empty()).unwrap_or_else(|| "page".into());
			let Digits = Count.to_string().len().max(2);
			let mut Made = Vec::new();
			for I in 0..Count {
				if Cancel.load(Ordering::Relaxed) {
					break;
				}
				let (WDip, HDip) = Pdf.page_size(I)?;
				let Width = page_width_for(WDip, HDip, Dpi);
				let Page = Pdf.render_up_to(I, Width, MAX_PAGE_WIDTH)?;
				let mut Rgba = Page.data;
				for Px in Rgba.chunks_exact_mut(4) {
					Px.swap(0, 2);
				}
				let Bytes = fw_convert::encode_picture(Picture { width: Page.width, height: Page.height, rgba: &Rgba }, Format, Options)?;
				drop(Rgba);
				Made.push(fw_convert::write_new(Dir, &format!("{Stem}-{:0Digits$}.{}", I + 1, Format.ext()), &Bytes)?);
				Done += 1;
				Progress(Done, Total, &Name);
			}
			Ok(Made)
		});
		Out.push(PagesOutcome { source: Source, result: Result });
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	fn temp(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-convert-docs-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn data(Name: &str) -> PathBuf {
		PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(Name)
	}

	#[test]
	fn our_pdf_is_drawn_by_windows_and_split_into_page_pictures() {

		let Dir = temp("pdf");
		let mut Md = String::from("# Merhaba dünya ÇŞĞİ\n\n");
		for I in 0..60 {
			Md.push_str(&format!("Satır {I}: Pijamalı hasta yağız şoföre çabucak güvendi. **kalın** *eğik* `kod`\n\n"));
		}
		let MdPath = Dir.join("rapor.md");
		std::fs::write(&MdPath, Md).unwrap();
		let Made = fw_convert::convert_document_file(&MdPath, fw_convert::DocFormat::Pdf).unwrap();
		let PdfPath = Made.files[0].clone();
		assert_eq!(PdfPath, Dir.join("rapor.pdf"));
		let Pdf = crate::look::pdf::Pdf::open(&PdfPath, None).unwrap();
		assert!(Pdf.page_count() >= 2, "{} pages", Pdf.page_count());
		let Img = Pdf.render(0, 600).unwrap();
		let Dark = Img.data.chunks_exact(4).filter(|P| P[0] < 100 && P[1] < 100 && P[2] < 100).count();
		let White = Img.data.chunks_exact(4).filter(|P| P[0] > 240 && P[1] > 240 && P[2] > 240).count();
		assert!(Dark > 500, "text is drawn: {Dark} dark pixels");
		assert!(White > Img.data.len() / 4 / 2, "the page is mostly white");
		drop(Pdf);
		let Out = pdf_pages(&[PdfPath.clone()], PictureFormat::Png, &PictureOptions::default(), 100, &AtomicBool::new(false), &|_, _, _| {});
		let Files = Out[0].result.as_ref().unwrap();
		assert!(Files.len() >= 2 && Files[0] == Dir.join("rapor-01.png"), "{Files:?}");
		let First = image::open(&Files[0]).unwrap();
		assert_eq!((First.width(), First.height()), (827, 1170), "A4 at 100 dpi");
		let Bad = Dir.join("bad.pdf");
		std::fs::write(&Bad, b"%PDF-1.4 broken").unwrap();
		let Out = pdf_pages(&[Bad, PdfPath], PictureFormat::Jpeg, &PictureOptions::default(), 72, &AtomicBool::new(false), &|_, _, _| {});
		assert!(Out[0].result.is_err() && Out[1].result.is_ok());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn the_width_of_a_page_picture_follows_the_dots_within_a_budget() {

		let (W, H) = (793.7_f32, 1122.5_f32);
		assert_eq!(page_width_for(W, H, 96), 794);
		assert_eq!(page_width_for(W, H, 150), 1240);
		assert_eq!(page_width_for(W, H, 300), 2480);
		assert_eq!(page_width_for(W, H, 600), 4961, "issue 3407: cut at 4096 before");
		let Big = page_width_for(W, H, 1200);
		assert!(Big < 9921 && Big > 4961, "{Big}");
		assert!(f64::from(Big) * f64::from(Big) * f64::from(H) / f64::from(W) <= 100_000_000u64 as f64);
		assert!(page_width_for(8000.0, 100.0, 1200) <= MAX_PAGE_WIDTH);
		assert_eq!(page_width_for(10.0, 10.0, 36), 16);

	}

	#[test]
	fn a_page_exported_at_600_dpi_is_wider_than_the_screens_limit() {

		let Dir = temp("pdf600");
		let MdPath = Dir.join("page.md");
		std::fs::write(&MdPath, "# Fine lines\n\nSmall labels on a technical drawing.\n").unwrap();
		let Made = fw_convert::convert_document_file(&MdPath, fw_convert::DocFormat::Pdf).unwrap();
		let Out = pdf_pages(&[Made.files[0].clone()], PictureFormat::Png, &PictureOptions::default(), 600, &AtomicBool::new(false), &|_, _, _| {});
		let Files = Out[0].result.as_ref().unwrap();
		let First = image::open(&Files[0]).unwrap();
		assert!(First.width() > crate::look::pdf::MAX_WIDTH && (4955..=4967).contains(&First.width()), "{} px wide", First.width());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn pictures_become_one_pdf_in_name_order_or_one_each() {

		let Dir = temp("pics");
		let mut Files = Vec::new();
		for (From, To) in [("look/a.png", "img10.png"), ("look/a.jpg", "img2.jpg"), ("look/a.gif", "img1.gif")] {
			let P = Dir.join(To);
			std::fs::copy(data(From), &P).unwrap();
			Files.push(P);
		}
		let Broken = Dir.join("img3.png");
		std::fs::write(&Broken, b"not a picture").unwrap();
		Files.push(Broken.clone());
		let Made = pictures_to_pdf(&Files, &PictureOptions::default(), &AtomicBool::new(false), &|_, _, _| {}).unwrap().unwrap();
		assert_eq!(Made.pages, 3);
		assert_eq!(Made.skipped.len(), 1);
		assert_eq!(Made.skipped[0].0, Broken);
		assert!(Made.path.file_name().unwrap().to_string_lossy().ends_with(".pdf"));
		let Pdf = crate::look::pdf::Pdf::open(&Made.path, None).unwrap();
		assert_eq!(Pdf.page_count(), 3);
		let Img = Pdf.render(0, 200).unwrap();
		assert!(Img.data.chunks_exact(4).any(|P| P[0] < 250 || P[1] < 250), "the picture is drawn");
		drop(Pdf);
		let Each = pictures_to_pdfs(&Files[..2], &PictureOptions::default(), &AtomicBool::new(false), &|_, _, _| {});
		assert_eq!(Each.len(), 2);
		assert_eq!(Each[0].result.as_ref().unwrap(), &Dir.join("img10.pdf"));
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

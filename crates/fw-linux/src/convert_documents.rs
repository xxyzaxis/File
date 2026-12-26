use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use fw_convert::{Picture, PictureFormat, PictureOptions};

use crate::convert::Outcome;

fn kept_lossless(Ext: &str) -> bool {
	!(matches!(Ext, "jpg" | "jpeg" | "jpe" | "jfif" | "webp" | "heic" | "heif" | "avif" | "jxl") || fw_convert::is_camera_raw(Ext))
}

fn decode_rgba(Source: &Path) -> anyhow::Result<(u32, u32, Vec<u8>)> {

	let Img = crate::thumbnails::open_oriented(Source)?;
	let (W, H) = Img.dimensions();
	Ok((W, H, Img.into_raw()))

}

pub struct PdfMade {
	pub path: PathBuf,
	pub skipped: Vec<(PathBuf, String)>,
	pub pages: usize,
}

pub struct PagesOutcome {
	pub source: PathBuf,
	pub result: anyhow::Result<Vec<PathBuf>>,
}

pub fn pictures_to_pdf(
	Sources: &[PathBuf],
	Options: &PictureOptions,
	Cancel: &AtomicBool,
	Progress: &(dyn Fn(u32, u32, &str) + Sync),
) -> anyhow::Result<Option<PdfMade>> {

	let mut Ordered: Vec<&PathBuf> = Sources.iter().collect();
	Ordered.sort_by(|A, B| fw_convert::natural_cmp(&A.file_name().unwrap_or_default().to_string_lossy(), &B.file_name().unwrap_or_default().to_string_lossy()));
	let First = Ordered.first().ok_or_else(|| anyhow::anyhow!("no pictures given"))?;
	let Dir = First.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", First.display()))?;
	let Total = Ordered.len() as u32;
	let mut pdf = fw_convert::PicturePdf::new();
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
			pdf.add(&Rgba, W, H, Lossless, Options.quality)
		}))
		.unwrap_or_else(|_| Err(anyhow::anyhow!("the file could not be read as a picture")));
		if let Err(E) = Added {
			Skipped.push(((*Source).clone(), format!("{E:#}")));
		}
		Progress(I as u32 + 1, Total, &Name);
	}
	anyhow::ensure!(!pdf.is_empty(), "none of the pictures could be read{}", Skipped.first().map(|(_, why)| format!(" ({why})")).unwrap_or_default());
	let Pages = pdf.len();
	let Stem = if Sources.len() == 1 {
		First.file_stem().map(|S| S.to_string_lossy().into_owned())
	} else {
		Dir.file_name().map(|S| S.to_string_lossy().into_owned())
	}
	.filter(|S| !S.is_empty())
	.unwrap_or_else(|| First.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_else(|| "pictures".into()));
	let Bytes = pdf.finish(&Stem);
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
		let Result = pictures_to_pdf(std::slice::from_ref(Source), Options, Cancel, &|_, _, _| {})
			.and_then(|Made| Made.map(|M| M.path).ok_or_else(|| anyhow::anyhow!("cancelled")));
		let Name = Source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		Out.push(Outcome { source: Source.clone(), result: Result });
		Progress(I as u32 + 1, Total, &Name);
	}
	Out

}

fn dpi_for(WPt: f64, HPt: f64, Dpi: u32) -> u32 {

	let (WPt, HPt) = (WPt.max(1.0), HPt.max(1.0));
	let mut Dpi = f64::from(Dpi.max(1));
	let Width = WPt * Dpi / 72.0;
	if Width > f64::from(16_384u32) {
		Dpi *= f64::from(16_384u32) / Width;
	}
	let Pixels = (WPt * Dpi / 72.0) * (HPt * Dpi / 72.0);
	if Pixels > 100_000_000u64 as f64 {
		Dpi *= (100_000_000u64 as f64 / Pixels).sqrt();
	}
	Dpi.floor().max(1.0) as u32

}

pub(crate) struct PdfInfo {
	pub(crate) pages: u32,
	pub(crate) sizes: Vec<(f64, f64)>,
}

fn page_rot_line(Line: &str) -> Option<(usize, u32)> {

	let (Number, Rest) = Line.strip_prefix("Page ")?.trim_start().split_once(' ')?;
	let Degrees = Rest.trim_start().strip_prefix("rot:")?.trim();
	Some((Number.parse().ok()?, Degrees.parse().ok()?))

}

fn page_size_line(Line: &str) -> Option<(usize, f64, f64)> {

	let (Number, Rest) = Line.strip_prefix("Page ")?.trim_start().split_once(' ')?;
	let mut Words = Rest.trim_start().strip_prefix("size:")?.split_whitespace();
	let (W, _times, H) = (Words.next()?, Words.next()?, Words.next()?);
	Some((Number.parse().ok()?, W.parse().ok()?, H.parse().ok()?))

}

fn parse_pdfinfo(Text: &str) -> PdfInfo {

	let mut Pages = 0;
	let mut Numbered: Vec<(usize, f64, f64)> = Vec::new();
	let mut Turned = std::collections::HashSet::new();
	for Line in Text.lines() {
		if let Some(N) = Line.strip_prefix("Pages:") {
			Pages = N.trim().parse().unwrap_or(0);
		} else if let Some(Size) = page_size_line(Line) {
			Numbered.push(Size);
		} else if let Some((N, Degrees)) = page_rot_line(Line) {
			if Degrees % 180 == 90 {
				Turned.insert(N);
			}
		}
	}
	for (N, W, H) in &mut Numbered {
		if Turned.contains(N) {
			std::mem::swap(W, H);
		}
	}
	Numbered.sort_by_key(|(N, _, _)| *N);
	PdfInfo { pages: Pages, sizes: Numbered.into_iter().map(|(_, W, H)| (W, H)).collect() }

}

fn poppler_said(Out: &std::process::Output) -> String {

	let Said = String::from_utf8_lossy(&Out.stderr);
	let Line = Said.lines().map(str::trim).find(|L| !L.is_empty()).unwrap_or("poppler could not read the PDF");
	Line.strip_prefix("Command Line Error: ").unwrap_or(Line).to_string()

}

pub(crate) fn need_poppler() -> anyhow::Result<()> {

	anyhow::ensure!(
		crate::on_path("pdftoppm") && crate::on_path("pdfinfo"),
		"drawing the pages of a PDF needs pdftoppm and pdfinfo from poppler: install the package poppler-utils (poppler on Arch Linux)"
	);
	Ok(())

}

pub(crate) fn pdf_info(pdf: &Path) -> anyhow::Result<PdfInfo> {

	let Out = Command::new("pdfinfo").args(["-f", "1", "-l", "100000"]).arg(std::path::absolute(pdf)?).output()?;
	anyhow::ensure!(Out.status.success(), "{}", poppler_said(&Out));
	let Info = parse_pdfinfo(&String::from_utf8_lossy(&Out.stdout));
	anyhow::ensure!(Info.pages > 0, "the PDF has no pages");
	Ok(Info)

}

struct Scratch(PathBuf);

impl Scratch {
	fn new() -> std::io::Result<Self> {

		use std::hash::{BuildHasher, Hasher};
		static COUNT: AtomicU32 = AtomicU32::new(0);
		let mut Last = None;
		for _ in 0..32 {
			let mut Hasher = std::collections::hash_map::RandomState::new().build_hasher();
			Hasher.write_u32(COUNT.fetch_add(1, Ordering::Relaxed));
			let Dir = std::env::temp_dir().join(format!("fw-pdf-pages-{}-{:016x}", std::process::id(), Hasher.finish()));
			let mut Made = std::fs::DirBuilder::new();
			#[cfg(unix)]
			std::os::unix::fs::DirBuilderExt::mode(&mut Made, 0o700);
			match Made.create(&Dir) {
				Ok(()) => return Ok(Self(Dir)),
				Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => Last = Some(E),
				Err(E) => return Err(E),
			}
		}
		Err(Last.unwrap_or_else(|| std::io::ErrorKind::AlreadyExists.into()))

	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

fn draw_page(pdf: &Path, N: u32, Dpi: u32, scratch: &Scratch) -> anyhow::Result<(u32, u32, Vec<u8>)> {

	let Base = scratch.0.join("page");
	let Page = N.to_string();
	let Out = Command::new("pdftoppm")
		.args(["-png", "-singlefile", "-r", &Dpi.to_string(), "-f", &Page, "-l", &Page])
		.arg(std::path::absolute(pdf)?)
		.arg(&Base)
		.output()?;
	anyhow::ensure!(Out.status.success(), "page {N}: {}", poppler_said(&Out));
	let File = Base.with_extension("png");
	let Img = image::open(&File)?.into_rgba8();
	let _ = std::fs::remove_file(&File);
	let (W, H) = Img.dimensions();
	Ok((W, H, Img.into_raw()))

}

pub(crate) fn render_page(pdf: &Path, N: u32, Width: u32) -> anyhow::Result<image::RgbaImage> {

	let scratch = Scratch::new()?;
	let Base = scratch.0.join("page");
	let Page = N.to_string();
	let Out = Command::new("pdftoppm")
		.args(["-png", "-singlefile", "-scale-to-x", &Width.to_string(), "-scale-to-y", "-1", "-f", &Page, "-l", &Page])
		.arg(std::path::absolute(pdf)?)
		.arg(&Base)
		.output()?;
	anyhow::ensure!(Out.status.success(), "page {N}: {}", poppler_said(&Out));
	Ok(image::open(Base.with_extension("png"))?.into_rgba8())

}

pub fn pdf_pages(
	Sources: &[PathBuf],
	Format: PictureFormat,
	Options: &PictureOptions,
	Dpi: u32,
	Cancel: &AtomicBool,
	Progress: &(dyn Fn(u32, u32, &str) + Sync),
) -> Vec<PagesOutcome> {

	let Tools = need_poppler();
	let mut Opened: Vec<(PathBuf, anyhow::Result<PdfInfo>)> = Sources
		.iter()
		.map(|S| {
			let Info = match &Tools {
				Ok(()) => pdf_info(S),
				Err(E) => Err(anyhow::anyhow!("{E}")),
			};
			(S.clone(), Info)
		})
		.collect();
	let Total: u32 = Opened.iter().map(|(_, P)| P.as_ref().map_or(0, |P| P.pages)).sum::<u32>().max(1);
	let mut Done = 0u32;
	let mut Out = Vec::new();
	for (Source, Info) in Opened.drain(..) {
		if Cancel.load(Ordering::Relaxed) {
			break;
		}
		let Name = Source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		let Result = Info.and_then(|Info| {
			let Dir = Source.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", Source.display()))?;
			let Stem = Source.file_stem().map(|S| S.to_string_lossy().into_owned()).filter(|S| !S.is_empty()).unwrap_or_else(|| "page".into());
			let Digits = Info.pages.to_string().len().max(2);
			let scratch = Scratch::new()?;
			let mut Made = Vec::new();
			for I in 0..Info.pages {
				if Cancel.load(Ordering::Relaxed) {
					break;
				}
				let (WPt, HPt) = Info.sizes.get(I as usize).copied().unwrap_or((612.0, 792.0));
				let (Width, Height, Rgba) = draw_page(&Source, I + 1, dpi_for(WPt, HPt, Dpi), &scratch)?;
				let Bytes = fw_convert::encode_picture(Picture { width: Width, height: Height, rgba: &Rgba }, Format, Options)?;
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

	fn folder(Tag: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-topdf-{Tag}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	fn picture(path: &Path, W: u32, H: u32) {
		image::RgbImage::from_pixel(W, H, image::Rgb([200, 30, 30])).save(path).unwrap();
	}

	#[test]
	fn pictures_become_the_pages_of_one_pdf_named_after_their_folder() {

		let D = folder("one");
		picture(&D.join("b.png"), 40, 30);
		picture(&D.join("a.jpg"), 30, 40);
		std::fs::write(D.join("broken.png"), b"not a picture").unwrap();
		let Sources = vec![D.join("b.png"), D.join("broken.png"), D.join("a.jpg")];
		let Made = pictures_to_pdf(&Sources, &PictureOptions::default(), &AtomicBool::new(false), &|_, _, _| {}).unwrap().unwrap();
		assert_eq!(Made.pages, 2);
		assert_eq!(Made.skipped.len(), 1);
		assert_eq!(Made.skipped[0].0, D.join("broken.png"));
		let Name = D.file_name().unwrap().to_string_lossy().into_owned();
		assert_eq!(Made.path, D.join(format!("{Name}.pdf")));
		assert!(std::fs::read(&Made.path).unwrap().starts_with(b"%PDF"));
		std::fs::remove_dir_all(&D).unwrap();

	}

	#[test]
	fn each_picture_can_be_a_pdf_of_its_own_and_nothing_is_replaced() {

		let D = folder("each");
		picture(&D.join("x.png"), 10, 10);
		std::fs::write(D.join("x.pdf"), b"already here").unwrap();
		let Out = pictures_to_pdfs(&[D.join("x.png")], &PictureOptions::default(), &AtomicBool::new(false), &|_, _, _| {});
		let Made = Out[0].result.as_ref().unwrap();
		assert_ne!(Made, &D.join("x.pdf"));
		assert_eq!(std::fs::read(D.join("x.pdf")).unwrap(), b"already here");
		std::fs::remove_dir_all(&D).unwrap();

	}

	#[test]
	fn a_cancelled_conversion_writes_nothing() {

		let D = folder("cancel");
		picture(&D.join("x.png"), 10, 10);
		let Made = pictures_to_pdf(&[D.join("x.png")], &PictureOptions::default(), &AtomicBool::new(true), &|_, _, _| {}).unwrap();
		assert!(Made.is_none());
		assert_eq!(std::fs::read_dir(&D).unwrap().count(), 1);
		std::fs::remove_dir_all(&D).unwrap();

	}

	#[test]
	fn a_page_is_drawn_at_the_dpi_asked_until_it_is_too_big() {

		assert_eq!(dpi_for(595.0, 842.0, 72), 72);
		assert_eq!(dpi_for(595.0, 842.0, 150), 150);
		let Dpi = dpi_for(7200.0, 3600.0, 600);
		assert!(f64::from(Dpi) * 7200.0 / 72.0 <= f64::from(16_384u32), "{Dpi} dpi");
		let Dpi = dpi_for(5760.0, 5760.0, 600);
		assert!((f64::from(Dpi) * 80.0).powi(2) <= 100_000_000u64 as f64, "{Dpi} dpi");
		assert_eq!(dpi_for(595.0, 842.0, 0), 1);

	}

	#[test]
	fn pdfinfo_tells_the_pages_and_their_sizes() {

		let Text = "Title:          a\nPages:          2\nPage    1 size: 595.276 x 841.89 pts (A4)\nPage    1 rot:  0\nPage    2 size: 612 x 792 pts (letter)\nPage size:      1 x 1 pts\n";
		let Info = parse_pdfinfo(Text);
		assert_eq!(Info.pages, 2);
		assert_eq!(Info.sizes, vec![(595.276, 841.89), (612.0, 792.0)]);
		assert_eq!(parse_pdfinfo("nothing useful").pages, 0);
		let Turned = parse_pdfinfo("Pages: 3\nPage    1 size: 200 x 100 pts\nPage    1 rot:  90\nPage    2 size: 200 x 100 pts\nPage    2 rot:  180\nPage    3 size: 200 x 100 pts\nPage    3 rot:  270\n");
		assert_eq!(Turned.sizes, vec![(100.0, 200.0), (200.0, 100.0), (100.0, 200.0)]);

	}

	fn coloured(path: &Path, W: u32, H: u32, Rgb: [u8; 3]) {
		image::RgbImage::from_pixel(W, H, image::Rgb(Rgb)).save(path).unwrap();
	}

	fn middle(path: &Path) -> [u8; 3] {

		let Img = image::open(path).unwrap().into_rgb8();
		Img.get_pixel(Img.width() / 2, Img.height() / 2).0

	}

	fn near(A: [u8; 3], B: [u8; 3]) -> bool {
		A.iter().zip(B).all(|(X, Y)| X.abs_diff(Y) < 12)
	}

	#[test]
	fn the_pages_of_a_pdf_come_out_as_one_picture_each() {

		if need_poppler().is_err() {
			eprintln!("poppler is not installed: skipped");
			return;
		}
		let D = folder("pages");
		coloured(&D.join("p1.png"), 80, 60, [200, 30, 30]);
		coloured(&D.join("p2.png"), 80, 60, [30, 200, 30]);
		coloured(&D.join("p3.png"), 60, 80, [30, 30, 200]);
		let Sources = vec![D.join("p1.png"), D.join("p2.png"), D.join("p3.png")];
		let pdf = pictures_to_pdf(&Sources, &PictureOptions::default(), &AtomicBool::new(false), &|_, _, _| {}).unwrap().unwrap().path;
		let Stem = pdf.file_stem().unwrap().to_string_lossy().into_owned();
		let Steps = std::sync::Mutex::new(Vec::new());
		let Out = pdf_pages(&[pdf.clone()], PictureFormat::Png, &PictureOptions::default(), 72, &AtomicBool::new(false), &|Done, Total, _| {
			Steps.lock().unwrap().push((Done, Total));
		});
		let Files = Out[0].result.as_ref().unwrap();
		assert_eq!(Files, &vec![D.join(format!("{Stem}-01.png")), D.join(format!("{Stem}-02.png")), D.join(format!("{Stem}-03.png"))]);
		assert!(near(middle(&Files[0]), [200, 30, 30]), "{:?}", middle(&Files[0]));
		assert!(near(middle(&Files[1]), [30, 200, 30]), "{:?}", middle(&Files[1]));
		assert!(near(middle(&Files[2]), [30, 30, 200]), "{:?}", middle(&Files[2]));
		let Third = image::open(&Files[2]).unwrap();
		assert!(Third.height() > Third.width());
		assert_eq!(*Steps.lock().unwrap(), vec![(1, 3), (2, 3), (3, 3)]);
		let Again = pdf_pages(&[pdf], PictureFormat::Jpeg, &PictureOptions::default(), 72, &AtomicBool::new(false), &|_, _, _| {});
		assert_eq!(Again[0].result.as_ref().unwrap().len(), 3);
		assert!(Files.iter().all(|f| f.exists()));
		assert_eq!(std::fs::read_dir(&D).unwrap().count(), 3 + 1 + 3 + 3);
		std::fs::remove_dir_all(&D).unwrap();

	}

	#[test]
	fn a_file_that_is_not_a_pdf_is_an_error_and_the_others_go_on() {

		if need_poppler().is_err() {
			eprintln!("poppler is not installed: skipped");
			return;
		}
		let D = folder("notpdf");
		coloured(&D.join("a.png"), 40, 40, [10, 10, 10]);
		let Good = pictures_to_pdf(&[D.join("a.png")], &PictureOptions::default(), &AtomicBool::new(false), &|_, _, _| {}).unwrap().unwrap().path;
		std::fs::write(D.join("broken.pdf"), b"this is not a PDF").unwrap();
		let Out = pdf_pages(&[D.join("broken.pdf"), Good], PictureFormat::Png, &PictureOptions::default(), 72, &AtomicBool::new(false), &|_, _, _| {});
		assert_eq!(Out.len(), 2);
		assert!(Out[0].result.is_err());
		assert_eq!(Out[1].result.as_ref().unwrap().len(), 1);
		std::fs::remove_dir_all(&D).unwrap();

	}

	#[test]
	fn the_scratch_folder_is_its_own_and_goes_away() {

		let (A, B) = (Scratch::new().unwrap(), Scratch::new().unwrap());
		assert_ne!(A.0, B.0);
		assert!(A.0.is_dir() && B.0.is_dir());
		let (GoneA, GoneB) = (A.0.clone(), B.0.clone());
		drop((A, B));
		assert!(!GoneA.exists() && !GoneB.exists());

	}

	#[test]
	fn a_cancelled_pdf_conversion_writes_nothing() {

		let D = folder("pagescancel");
		std::fs::write(D.join("x.pdf"), b"%PDF-1.4").unwrap();
		let Out = pdf_pages(&[D.join("x.pdf")], PictureFormat::Png, &PictureOptions::default(), 72, &AtomicBool::new(true), &|_, _, _| {});
		assert!(Out.is_empty());
		assert_eq!(std::fs::read_dir(&D).unwrap().count(), 1);
		std::fs::remove_dir_all(&D).unwrap();

	}

	fn turned_pdf(path: &Path) {

		let pdf = "%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
            3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Rotate 90/Contents 4 0 R>>endobj\n\
            4 0 obj<</Length 30>>stream\n1 0 0 rg 0 0 200 100 re f\nendstream\nendobj\ntrailer<</Root 1 0 R/Size 5>>\n%%EOF\n";
		std::fs::write(path, pdf).unwrap();

	}

	fn middle_bgra(Img: &crate::thumbs::Bgra) -> [u8; 3] {

		let At = ((Img.height / 2 * Img.width + Img.width / 2) * 4) as usize;
		[Img.data[At + 2], Img.data[At + 1], Img.data[At]]

	}

	#[test]
	fn the_preview_reads_a_pdf_page_by_page() {

		use crate::platform::look::pdf::{Pdf, MAX_WIDTH};
		if need_poppler().is_err() {
			eprintln!("poppler is not installed: skipped");
			return;
		}
		let D = folder("preview");
		coloured(&D.join("p1.png"), 80, 60, [200, 30, 30]);
		coloured(&D.join("p2.png"), 80, 60, [30, 200, 30]);
		coloured(&D.join("p3.png"), 60, 80, [30, 30, 200]);
		let Sources = vec![D.join("p1.png"), D.join("p2.png"), D.join("p3.png")];
		let path = pictures_to_pdf(&Sources, &PictureOptions::default(), &AtomicBool::new(false), &|_, _, _| {}).unwrap().unwrap().path;
		let pdf = Pdf::open(&path, None).unwrap();
		assert_eq!(pdf.page_count(), 3);
		let Points = pdf_info(&path).unwrap().sizes;
		let (W, H) = pdf.page_size(0).unwrap();
		assert!((f64::from(W) - Points[0].0 * 96.0 / 72.0).abs() < 0.01 && (f64::from(H) - Points[0].1 * 96.0 / 72.0).abs() < 0.01);
		assert!((W / H - 80.0 / 60.0).abs() < 0.02, "{W} x {H}");
		let (W, H) = pdf.page_size(2).unwrap();
		assert!(H > W);
		assert!(pdf.page_size(3).is_err());
		let First = pdf.render(0, 200).unwrap();
		assert_eq!(First.width, 200);
		assert!(First.height.abs_diff(150) <= 1, "{}", First.height);
		assert_eq!(First.data.len(), (First.width * First.height * 4) as usize);
		assert!(near(middle_bgra(&First), [200, 30, 30]), "{:?}", middle_bgra(&First));
		let Second = pdf.render(1, 120).unwrap();
		assert!(near(middle_bgra(&Second), [30, 200, 30]), "{:?}", middle_bgra(&Second));
		let Third = pdf.render(2, 100).unwrap();
		assert!(Third.height > Third.width);
		assert!(near(middle_bgra(&Third), [30, 30, 200]), "{:?}", middle_bgra(&Third));
		assert_eq!(pdf.render(0, 1).unwrap().width, 16);
		assert_eq!(pdf.render(0, MAX_WIDTH + 1000).unwrap().width, MAX_WIDTH);
		assert!(pdf.render(3, 200).is_err());
		assert_eq!(std::fs::read_dir(&D).unwrap().count(), 3 + 1);
		std::fs::remove_dir_all(&D).unwrap();

	}

	#[test]
	fn a_page_turned_a_quarter_has_the_shape_it_is_drawn_in() {

		use crate::platform::look::pdf::Pdf;
		if need_poppler().is_err() {
			eprintln!("poppler is not installed: skipped");
			return;
		}
		let D = folder("turned");
		turned_pdf(&D.join("t.pdf"));
		let pdf = Pdf::open(&D.join("t.pdf"), None).unwrap();
		let (W, H) = pdf.page_size(0).unwrap();
		assert!(H > W && (W / H - 0.5).abs() < 0.01, "{W} x {H}");
		let Img = pdf.render(0, 150).unwrap();
		assert_eq!((Img.width, Img.height), (150, 300));
		assert!(near(middle_bgra(&Img), [255, 0, 0]), "{:?}", middle_bgra(&Img));
		std::fs::remove_dir_all(&D).unwrap();

	}

	#[test]
	fn a_pdf_that_cannot_be_opened_says_whether_it_has_a_password() {

		use crate::platform::look::pdf::{Pdf, PdfError};
		if need_poppler().is_err() {
			eprintln!("poppler is not installed: skipped");
			return;
		}
		let D = folder("preview-bad");
		std::fs::write(D.join("broken.pdf"), b"this is not a PDF").unwrap();
		let Said = |R: anyhow::Result<Pdf>| R.err().and_then(|E| E.downcast::<PdfError>().ok());
		assert_eq!(Said(Pdf::open(&D.join("broken.pdf"), None)), Some(PdfError::Unreadable));
		assert_eq!(Said(Pdf::open(&D.join("missing.pdf"), None)), Some(PdfError::Unreadable));
		assert_eq!(Said(Pdf::open(&D.join("broken.pdf"), Some("secret"))), Some(PdfError::Password));
		std::fs::remove_dir_all(&D).unwrap();

	}
}

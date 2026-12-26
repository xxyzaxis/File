use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use anyhow::{Context, anyhow};
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
use windows::core::HSTRING;

use crate::thumbs::Bgra;

pub const MAX_WIDTH: u32 = 4096;

pub const MAX_EXPORT_WIDTH: u32 = 16_384;

static ENGINE_SCALE: AtomicU32 = AtomicU32::new(0);

pub struct Pdf {
	doc: PdfDocument,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PdfError {
	Password,
	Unreadable,
}

impl std::fmt::Display for PdfError {
	fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		F.write_str(match self {
			PdfError::Password => "the PDF is protected with a password",
			PdfError::Unreadable => "the file can't be read as a PDF",
		})
	}
}

impl std::error::Error for PdfError {}

fn ensure_apartment() {

	use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
	let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };

}

static USED: AtomicBool = AtomicBool::new(false);

pub fn end_process_after_use(Code: i32) {

	use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
	if USED.load(Ordering::Acquire) {
		let _ = unsafe { TerminateProcess(GetCurrentProcess(), Code as u32) };
	}

}

impl Pdf {
	pub fn open(path: &Path, Password: Option<&str>) -> anyhow::Result<Pdf> {

		ensure_apartment();
		USED.store(true, Ordering::Release);
		let File = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))
			.and_then(|Op| Op.join())
			.inspect_err(|E| log::warn!("pdf: Windows did not give the file {}: {E:?}", path.display()))
			.with_context(|| path.display().to_string())?;
		let Opened = match Password {
			Some(P) => PdfDocument::LoadFromFileWithPasswordAsync(&File, &HSTRING::from(P)).and_then(|Op| Op.join()),
			None => PdfDocument::LoadFromFileAsync(&File).and_then(|Op| Op.join()),
		};
		match Opened {
			Ok(Doc) => Ok(Pdf { doc: Doc }),
			Err(E) if E.code().0 as u32 == 0x8007_052B => Err(PdfError::Password.into()),
			Err(E) => {
				log::warn!("pdf: Windows' PDF engine did not open {}: {E:?}", path.display());
				Err(PdfError::Unreadable.into())
			}
		}

	}

	pub fn page_count(&self) -> u32 {
		self.doc.PageCount().unwrap_or(0)
	}

	pub fn page_size(&self, Index: u32) -> anyhow::Result<(f32, f32)> {

		let S = self.doc.GetPage(Index)?.Size()?;
		Ok((S.Width, S.Height))

	}

	pub fn render(&self, Index: u32, Width: u32) -> anyhow::Result<Bgra> {
		self.render_up_to(Index, Width, MAX_WIDTH)
	}

	pub fn render_up_to(&self, Index: u32, Width: u32, Widest: u32) -> anyhow::Result<Bgra> {

		let Want = Width.clamp(16, Widest);
		let Page = self.doc.GetPage(Index)?;
		let Size = Page.Size()?;
		let WantH = ((Want as f32 * Size.Height / Size.Width.max(1.0)).round() as u32).max(1);
		if engine_scale().is_none() {
			let Probe = draw(&Page, 480u32)?;
			learn_scale(480u32, Probe.width);
		}
		let mut Ask = width_to_ask(Want, engine_scale().unwrap_or(1.0));
		let mut Img = draw(&Page, Ask)?;
		learn_scale(Ask, Img.width);
		if Img.width.abs_diff(Want) > 2u32 {
			Ask = width_to_ask(Want, engine_scale().unwrap_or(1.0));
			Img = draw(&Page, Ask)?;
			learn_scale(Ask, Img.width);
		}
		if Img.width == Want && Img.height == WantH {
			return Ok(Img);
		}
		if Img.width.abs_diff(Want) <= 2u32 && Img.height.abs_diff(WantH) <= 2u32 {
			return Ok(fit_to(Img, Want, WantH));
		}
		resample(Img, Want, WantH)

	}
}

fn engine_scale() -> Option<f32> {

	let V = f32::from_bits(ENGINE_SCALE.load(Ordering::Relaxed));
	(V.is_finite() && V > 0.0).then_some(V)

}

fn scale_from(Asked: u32, Got: u32) -> Option<f32> {

	if Asked < 200 {
		return None;
	}
	let S = Got as f32 / Asked as f32;
	(0.5..=4.0).contains(&S).then_some(S)

}

fn learn_scale(Asked: u32, Got: u32) {
	if let Some(S) = scale_from(Asked, Got) {
		ENGINE_SCALE.store(S.to_bits(), Ordering::Relaxed);
	}
}

fn width_to_ask(Want: u32, Scale: f32) -> u32 {

	if !(Scale.is_finite() && Scale > 0.0) {
		return Want;
	}
	((Want as f32 / Scale).round() as u32).max(1)

}

fn fit_to(Img: Bgra, W: u32, H: u32) -> Bgra {

	let mut Data = vec![255u8; W as usize * H as usize * 4];
	let (CopyW, CopyH) = (Img.width.min(W) as usize, Img.height.min(H) as usize);
	for Y in 0..CopyH {
		let From = Y * Img.width as usize * 4;
		let To = Y * W as usize * 4;
		Data[To..To + CopyW * 4].copy_from_slice(&Img.data[From..From + CopyW * 4]);
	}
	Bgra { width: W, height: H, data: Data }

}

fn resample(Img: Bgra, W: u32, H: u32) -> anyhow::Result<Bgra> {

	let (Iw, Ih) = (Img.width, Img.height);
	let Rgba = image::RgbaImage::from_raw(Iw, Ih, Img.data).ok_or_else(|| anyhow!("page image of {Iw} x {Ih} has the wrong size"))?;
	let Scaled = image::imageops::resize(&Rgba, W, H, image::imageops::FilterType::Lanczos3);
	Ok(Bgra { width: W, height: H, data: Scaled.into_raw() })

}

fn draw(Page: &windows::Data::Pdf::PdfPage, Ask: u32) -> anyhow::Result<Bgra> {

	let Stream = InMemoryRandomAccessStream::new()?;
	let Opts = PdfPageRenderOptions::new()?;
	Opts.SetDestinationWidth(Ask)?;
	Page.RenderWithOptionsToStreamAsync(&Stream, &Opts)?.join()?;
	let Size = u32::try_from(Stream.Size()?).map_err(|_| anyhow!("page image too large"))?;
	let Reader = DataReader::CreateDataReader(&Stream.GetInputStreamAt(0)?)?;
	Reader.LoadAsync(Size)?.join()?;
	let mut Png = vec![0u8; Size as usize];
	Reader.ReadBytes(&mut Png)?;
	let Img = image::load_from_memory_with_format(&Png, image::ImageFormat::Png)?.into_rgba8();
	let (W, H) = Img.dimensions();
	let mut Data = Img.into_raw();
	for Px in Data.chunks_exact_mut(4) {
		Px.swap(0, 2);
	}
	Ok(Bgra { width: W, height: H, data: Data })

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn an_open_pdf_does_not_hold_its_file() {

		let Dir = std::env::temp_dir().join(format!("fw-pdf-hold-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let (a, B) = (Dir.join("a.pdf"), Dir.join("b.pdf"));
		tiny_pdf(&a);
		let Pdf = Pdf::open(&a, None).unwrap();
		std::fs::rename(&a, &B).expect("rename while it is open");
		std::fs::remove_file(&B).expect("delete while it is open");
		assert!(Pdf.render(0, 100).is_ok(), "and it can still be drawn");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	#[ignore]
	fn time_first_page() {
		for F in std::env::var("FW_PDFS").unwrap().split('|') {
			let T = std::time::Instant::now();
			let Pdf = Pdf::open(Path::new(F), None).unwrap();
			let Opened = T.elapsed();
			Pdf.render(0, 1024).unwrap();
			println!("{} KB, {} pages, opened in {Opened:?}, first page after {:?}", std::fs::metadata(F).unwrap().len() / 1024, Pdf.page_count(), T.elapsed());
		}
	}

	fn tiny_pdf(path: &Path) {

		let Content = b"0 0 1 rg 20 20 160 60 re f";
		let Objs = [
			"<< /Type /Catalog /Pages 2 0 R >>".to_string(),
			"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
			"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>".to_string(),
			format!("<< /Length {} >>\nstream\n{}\nendstream", Content.len(), std::str::from_utf8(Content).unwrap()),
		];
		let mut Out = b"%PDF-1.4\n".to_vec();
		let mut Offsets = Vec::new();
		for (I, O) in Objs.iter().enumerate() {
			Offsets.push(Out.len());
			Out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", I + 1, O).as_bytes());
		}
		let Xref = Out.len();
		Out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", Objs.len() + 1).as_bytes());
		for O in Offsets {
			Out.extend_from_slice(format!("{O:010} 00000 n \n").as_bytes());
		}
		Out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{Xref}\n%%EOF\n", Objs.len() + 1).as_bytes());
		std::fs::write(path, Out).unwrap();

	}

	#[test]
	fn renders_a_page() {

		let P = std::env::temp_dir().join(format!("fw-pdf-{}.pdf", std::process::id()));
		tiny_pdf(&P);
		let Pdf = Pdf::open(&P, None).unwrap();
		assert_eq!(Pdf.page_count(), 1);
		let (W, H) = Pdf.page_size(0).unwrap();
		assert!((W - 266.7).abs() < 1.0 && (H - 133.3).abs() < 1.0, "{W} x {H}");
		let Img = Pdf.render(0, 400).unwrap();
		assert_eq!((Img.width, Img.height), (400, 200));
		let At = |X: u32, Y: u32| &Img.data[((Y * Img.width + X) * 4) as usize..][..3];
		assert_eq!(At(200, 100), &[255, 0, 0]);
		assert_eq!(At(2, 2), &[255, 255, 255]);
		let _ = std::fs::remove_file(&P);
		let Bad = std::env::temp_dir().join(format!("fw-pdf-bad-{}.pdf", std::process::id()));
		std::fs::write(&Bad, b"%PDF-1.4 bozuk").unwrap();
		let E = Pdf::open(&Bad, None).err().unwrap();
		assert_eq!(E.downcast_ref::<PdfError>(), Some(&PdfError::Unreadable));
		let _ = std::fs::remove_file(&Bad);

	}

	#[test]
	fn the_width_asked_for_undoes_the_engines_factor() {

		assert_eq!(width_to_ask(400, 1.4), 286);
		assert_eq!(width_to_ask(827, 1.4), 591);
		assert_eq!(width_to_ask(400, 1.0), 400);
		assert_eq!(width_to_ask(400, 0.0), 400);
		assert_eq!(width_to_ask(400, f32::NAN), 400);
		assert_eq!(width_to_ask(1, 1.4), 1);

	}

	#[test]
	fn a_page_a_pixel_off_is_cut_or_padded_in_white_not_resampled() {

		let Img = Bgra { width: 3, height: 2, data: (0..6u8).flat_map(|I| [I, 9, 9, 9]).collect() };
		let Cut = fit_to(Bgra { width: 3, height: 2, data: Img.data.clone() }, 2, 1);
		assert_eq!((Cut.width, Cut.height), (2, 1));
		assert_eq!(Cut.data, vec![0, 9, 9, 9, 1, 9, 9, 9]);
		let Padded = fit_to(Bgra { width: 3, height: 2, data: Img.data.clone() }, 4, 3);
		assert_eq!((Padded.width, Padded.height), (4, 3));
		assert_eq!(Padded.data.len(), 4 * 3 * 4);
		assert_eq!(&Padded.data[..16], &[0, 9, 9, 9, 1, 9, 9, 9, 2, 9, 9, 9, 255, 255, 255, 255]);
		assert_eq!(&Padded.data[16..20], &[3, 9, 9, 9], "the second row starts where the picture's does");
		assert!(Padded.data[32..].iter().all(|&b| b == 255), "the added row is white");
		let Same = fit_to(Bgra { width: 3, height: 2, data: Img.data.clone() }, 3, 2);
		assert_eq!(Same.data, Img.data);

	}

	#[test]
	fn the_engines_factor_is_measured_from_a_wide_enough_page() {

		assert_eq!(scale_from(480, 672), Some(1.4));
		assert_eq!(scale_from(480, 480), Some(1.0));
		assert_eq!(scale_from(100, 140), None, "too narrow: rounding changes the factor");
		assert_eq!(scale_from(480, 5), None);
		assert_eq!(scale_from(480, 5000), None);

	}

	#[test]
	fn ending_child() {

		use windows::Win32::Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*};
		let Ok(How) = std::env::var("FOLDWICK_PDF_END_TEST") else { return };
		let mut Device = None;
		let _ = unsafe {
			D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut Device), None, None)
		};
		if How != "no-pdf" {
			let P = std::env::temp_dir().join(format!("fw-pdf-end-{}.pdf", std::process::id()));
			tiny_pdf(&P);
			Pdf::open(&P, None).unwrap().render(0, 400).unwrap();
			let _ = std::fs::remove_file(&P);
		}
		end_process_after_use(7);
		std::process::exit(3);

	}

	fn ended(How: &str) -> Option<i32> {

		let mut Child = std::process::Command::new(std::env::current_exe().unwrap())
			.args(["--exact", "look::pdf::tests::ending_child", "--nocapture"])
			.env("FOLDWICK_PDF_END_TEST", How)
			.spawn()
			.unwrap();
		let Until = std::time::Instant::now() + std::time::Duration::from_secs(10);
		while std::time::Instant::now() < Until {
			if let Some(S) = Child.try_wait().unwrap() {
				return S.code();
			}
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
		let _ = Child.kill();
		None

	}

	#[test]
	fn a_process_that_drew_a_page_ends() {

		assert_eq!(ended("no-pdf"), Some(3), "one that drew no page goes on to its usual end");
		assert_eq!(ended("pdf"), Some(7), "the process ends at once, with its own exit code");

	}
}

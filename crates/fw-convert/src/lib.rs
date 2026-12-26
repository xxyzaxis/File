pub mod audio;
pub mod doc;
mod doc_read;
mod doc_write;
pub mod mp3;
mod mp3_tables;
pub mod pdf;
pub mod picture_more;
pub mod table;
mod table_out;
pub mod text;
pub mod video;

pub use picture_more::{Deep, Frame, Metadata, encode_animation, encode_deep, holds_animation, prepare_exif, read_deep, read_exif};
pub use table::{TableFormat, TableOptions, convert_table_file, table_targets};
pub use audio::{AudioFormat, AudioOptions, audio_own_format, audio_targets, is_audio};
pub use doc::{
	Block, Converted, DocFormat, Document, convert_document_file, convert_document_file_with_template, document_targets, is_document_source, natural_cmp, read_document,
	write_document, write_document_with_template,
};
pub use pdf::PicturePdf;
pub use text::{TextFormat, convert_text_file, text_targets};
pub use video::{Encoders, VideoJob, VideoOptions, VideoQuality, VideoTarget, is_video, video_targets};

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, ensure};
use image::{ExtendedColorType, ImageEncoder};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PictureFormat {
	Png,
	Jpeg,
	Webp,
	Avif,
	Jxl,
	Bmp,
	Tiff,
	Gif,
	Ico,
	Qoi,
}

impl PictureFormat {
	pub const ALL: [PictureFormat; 10] = [Self::Jpeg, Self::Png, Self::Webp, Self::Avif, Self::Jxl, Self::Tiff, Self::Bmp, Self::Gif, Self::Ico, Self::Qoi];

	pub fn ext(self) -> &'static str {
		match self {
			Self::Png => "png",
			Self::Jpeg => "jpg",
			Self::Webp => "webp",
			Self::Avif => "avif",
			Self::Jxl => "jxl",
			Self::Bmp => "bmp",
			Self::Tiff => "tif",
			Self::Gif => "gif",
			Self::Ico => "ico",
			Self::Qoi => "qoi",
		}
	}

	pub fn label(self) -> &'static str {
		match self {
			Self::Png => "PNG",
			Self::Jpeg => "JPEG",
			Self::Webp => "WebP",
			Self::Avif => "AVIF",
			Self::Jxl => "JPEG XL",
			Self::Bmp => "BMP",
			Self::Tiff => "TIFF",
			Self::Gif => "GIF",
			Self::Ico => "ICO",
			Self::Qoi => "QOI",
		}
	}

	pub fn of_ext(Ext: &str) -> Option<Self> {
		Some(match Ext {
			"png" => Self::Png,
			"jpg" | "jpeg" | "jpe" | "jfif" => Self::Jpeg,
			"webp" => Self::Webp,
			"avif" => Self::Avif,
			"jxl" => Self::Jxl,
			"bmp" | "dib" => Self::Bmp,
			"tif" | "tiff" => Self::Tiff,
			"gif" => Self::Gif,
			"ico" => Self::Ico,
			"qoi" => Self::Qoi,
			_ => return None,
		})
	}

	pub fn lossy(self) -> bool {
		matches!(self, Self::Jpeg | Self::Jxl | Self::Webp | Self::Avif)
	}

	pub fn keeps_transparency(self) -> bool {
		!matches!(self, Self::Jpeg | Self::Bmp)
	}

	fn max_side(self) -> Option<u32> {
		match self {
			Self::Gif | Self::Jpeg => Some(65_535),
			Self::Webp => Some(16_383),
			_ => None,
		}
	}
}

const OTHER_PICTURES: &[&str] = &["heic", "heif", "tga", "dds", "exr", "hdr", "pnm", "pbm", "pgm", "ppm", "svg", "svgz", "psd"];

const CAMERA_RAW: &[&str] =
	&["arw", "cr2", "cr3", "crw", "dng", "erf", "kdc", "mef", "mos", "mrw", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2", "rwl", "sr2", "srf", "srw", "x3f"];

pub fn is_picture(Ext: &str) -> bool {
	PictureFormat::of_ext(Ext).is_some() || OTHER_PICTURES.contains(&Ext) || is_camera_raw(Ext)
}

pub fn is_camera_raw(Ext: &str) -> bool {
	CAMERA_RAW.contains(&Ext)
}

pub fn ext_of(path: &Path) -> String {
	path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase()
}

pub fn picture_targets<'a>(Exts: impl IntoIterator<Item = &'a str>) -> Vec<PictureFormat> {

	let mut AllAre: Option<Option<PictureFormat>> = None;
	for Ext in Exts {
		if !is_picture(Ext) {
			return Vec::new();
		}
		let This = PictureFormat::of_ext(Ext);
		AllAre = Some(match AllAre {
			None => This,
			Some(SoFar) if SoFar == This => SoFar,
			Some(_) => None,
		});
	}
	let Some(AllAre) = AllAre else { return Vec::new() };
	PictureFormat::ALL.into_iter().filter(|F| Some(*F) != AllAre).collect()

}

pub fn picture_own_format<'a>(Exts: impl IntoIterator<Item = &'a str>) -> Option<PictureFormat> {

	let mut Formats = Exts.into_iter().map(PictureFormat::of_ext);
	let First = Formats.next()??;
	Formats.all(|F| F == Some(First)).then_some(First)

}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PictureOptions {
	pub quality: u8,
	pub max_side: Option<u32>,
	pub background: [u8; 3],
	pub metadata: Metadata,
	pub first_frame_only: bool,
}

impl Default for PictureOptions {
	fn default() -> Self {
		Self { quality: 90, max_side: None, background: [255, 255, 255], metadata: Metadata::Remove, first_frame_only: false }
	}
}

#[derive(Clone, Copy)]
pub struct Picture<'a> {
	pub width: u32,
	pub height: u32,
	pub rgba: &'a [u8],
}

impl Picture<'_> {
	fn check(&self) -> anyhow::Result<()> {

		ensure!(self.width > 0 && self.height > 0, "the picture is empty");
		let Want = (self.width as u64) * (self.height as u64) * 4;
		ensure!(self.rgba.len() as u64 == Want, "the picture's data is {} bytes, {}x{} needs {Want}", self.rgba.len(), self.width, self.height);
		Ok(())

	}
}

fn opaque(Rgba: &[u8]) -> bool {
	Rgba.chunks_exact(4).all(|P| P[3] == 255)
}

fn flattened(Rgba: &[u8], Bg: [u8; 3]) -> Vec<u8> {

	let mut Out = Vec::with_capacity(Rgba.len() / 4 * 3);
	for P in Rgba.chunks_exact(4) {
		let A = P[3] as u32;
		for C in 0..3 {
			Out.push(((P[C] as u32 * A + Bg[C] as u32 * (255 - A) + 127) / 255) as u8);
		}
	}
	Out

}

fn rgb_of(Rgba: &[u8]) -> Vec<u8> {

	let mut Out = Vec::with_capacity(Rgba.len() / 4 * 3);
	for P in Rgba.chunks_exact(4) {
		Out.extend_from_slice(&P[..3]);
	}
	Out

}

fn fitted(W: u32, H: u32, Max: u32) -> (u32, u32) {

	let Long = W.max(H);
	if Long <= Max {
		return (W, H);
	}
	let Scale = |V: u32| ((V as u64 * Max as u64 + Long as u64 / 2) / Long as u64).max(1) as u32;
	(Scale(W), Scale(H))

}

pub fn encode_picture(Picture: Picture<'_>, Format: PictureFormat, Options: &PictureOptions) -> anyhow::Result<Vec<u8>> {
	encode_picture_with(Picture, Format, Options, None)
}

pub fn encode_picture_with(Picture: Picture<'_>, Format: PictureFormat, Options: &PictureOptions, Exif: Option<&[u8]>) -> anyhow::Result<Vec<u8>> {

	Picture.check()?;
	let Limit = match (Options.max_side, Format.max_side()) {
		(Some(A), Some(B)) => Some(A.min(B)),
		(A, B) => A.or(B),
	};
	let (W, H) = Limit.map_or((Picture.width, Picture.height), |M| fitted(Picture.width, Picture.height, M.max(1)));
	let Resized;
	let Rgba: &[u8] = if (W, H) == (Picture.width, Picture.height) {
		Picture.rgba
	} else {
		let Src = image::RgbaImage::from_raw(Picture.width, Picture.height, Picture.rgba.to_vec()).context("the picture's data does not fit its size")?;
		Resized = image::imageops::resize(&Src, W, H, image::imageops::FilterType::CatmullRom).into_raw();
		&Resized
	};
	let Solid = opaque(Rgba);
	let (Pixels, Color): (std::borrow::Cow<'_, [u8]>, ExtendedColorType) = if !Format.keeps_transparency() {
		(flattened(Rgba, Options.background).into(), ExtendedColorType::Rgb8)
	} else if Solid && !matches!(Format, PictureFormat::Ico | PictureFormat::Gif) {
		(rgb_of(Rgba).into(), ExtendedColorType::Rgb8)
	} else {
		(Rgba.into(), ExtendedColorType::Rgba8)
	};
	let mut Out = Vec::new();
	match Format {
		PictureFormat::Png => {
			use image::codecs::png::{CompressionType, FilterType, PngEncoder};
			let mut Enc = PngEncoder::new_with_quality(&mut Out, CompressionType::Default, FilterType::Adaptive);
			if let Some(X) = Exif {
				let _ = Enc.set_exif_metadata(X.to_vec());
			}
			Enc.write_image(&Pixels, W, H, Color)?
		}
		PictureFormat::Jpeg => {
			let mut Enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut Out, Options.quality.clamp(1, 100));
			if let Some(X) = Exif {
				let _ = Enc.set_exif_metadata(X.to_vec());
			}
			Enc.write_image(&Pixels, W, H, Color)?
		}
		PictureFormat::Webp if Options.quality >= 100 => {
			let mut Enc = image::codecs::webp::WebPEncoder::new_lossless(&mut Out);
			if let Some(X) = Exif {
				let _ = Enc.set_exif_metadata(X.to_vec());
			}
			Enc.write_image(&Pixels, W, H, Color)?
		}
		PictureFormat::Webp => Out = picture_more::webp_lossy(W, H, Rgba, Solid, Options.quality, Exif)?,
		PictureFormat::Avif => Out = picture_more::avif(W, H, &Pixels, Color, Options.quality)?,
		PictureFormat::Jxl => {
			Out = fw_jxl::encode(W, H, Rgba, !Solid, Options.quality.clamp(1, 100) as f32).map_err(|E| anyhow::anyhow!("JPEG XL: {E:?}"))?
		}
		PictureFormat::Bmp => image::codecs::bmp::BmpEncoder::new(&mut Out).write_image(&Pixels, W, H, Color)?,
		PictureFormat::Tiff => {
			let mut Sink = Cursor::new(Vec::new());
			image::codecs::tiff::TiffEncoder::new(&mut Sink).write_image(&Pixels, W, H, Color)?;
			Out = Sink.into_inner();
		}
		PictureFormat::Gif => image::codecs::gif::GifEncoder::new(&mut Out).encode(&Pixels, W, H, Color)?,
		PictureFormat::Ico => Out = picture_more::ico(W, H, Rgba, Options.max_side)?,
		PictureFormat::Qoi => image::codecs::qoi::QoiEncoder::new(&mut Out).write_image(&Pixels, W, H, Color)?,
	}
	ensure!(!Out.is_empty(), "the {} encoder wrote nothing", Format.label());
	Ok(Out)

}

pub fn target_name(Source: &Path, Ext: &str) -> String {

	let Stem = Source.file_stem().map(|S| S.to_string_lossy().into_owned()).filter(|S| !S.is_empty()).unwrap_or_else(|| "file".into());
	format!("{Stem}.{Ext}")

}

pub(crate) fn candidate_name(Name: &str, N: u32) -> String {

	let (Stem, Ext) = match Name.rfind('.') {
		Some(I) if I > 0 => (&Name[..I], &Name[I..]),
		_ => (Name, ""),
	};
	let Suffix = if N == 1 { String::new() } else { format!(" ({N})") };
	let (mut Bytes, mut Units) = (255usize.saturating_sub(Suffix.len() + Ext.len()), 255usize.saturating_sub(Suffix.encode_utf16().count() + Ext.encode_utf16().count()));
	let mut End = 0;
	for (I, C) in Stem.char_indices() {
		if C.len_utf8() > Bytes || C.len_utf16() > Units {
			break;
		}
		Bytes -= C.len_utf8();
		Units -= C.len_utf16();
		End = I + C.len_utf8();
	}
	let Stem = if End < Stem.len() { Stem[..End].trim_end_matches(['.', ' ']) } else { Stem };
	let Stem = if Stem.is_empty() { "file" } else { Stem };
	format!("{Stem}{Suffix}{Ext}")

}

pub fn write_new(Dir: &Path, Name: &str, Bytes: &[u8]) -> std::io::Result<PathBuf> {

	for N in 1u32.. {
		let path = Dir.join(candidate_name(Name, N));
		match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
			Ok(mut File) => {
				if let Err(E) = File.write_all(Bytes).and_then(|_| File.flush()) {
					drop(File);
					let _ = std::fs::remove_file(&path);
					return Err(E);
				}
				return Ok(path);
			}
			Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => continue,
			Err(E) => return Err(E),
		}
	}
	unreachable!("the loop over names only ends by returning")

}

#[cfg(test)]
mod tests {
	use super::*;

	fn sample(W: u32, H: u32, Alpha: bool) -> Vec<u8> {

		let mut V = Vec::with_capacity((W * H * 4) as usize);
		for Y in 0..H {
			for X in 0..W {
				let A = if Alpha && X < W / 2 && Y < H / 2 { 0 } else { 255 };
				V.extend_from_slice(&[(X * 255 / W.max(1)) as u8, (Y * 255 / H.max(1)) as u8, 128, A]);
			}
		}
		V

	}

	fn tmp(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-convert-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	#[test]
	fn a_selection_gets_targets_only_when_every_file_is_a_picture() {

		assert!(picture_targets([]).is_empty());
		assert!(picture_targets(["png", "txt"]).is_empty(), "one file that is no picture: no entry");
		assert_eq!(picture_targets(["arw", "nef"]), PictureFormat::ALL.to_vec());
		assert!(is_camera_raw("cr3") && !is_camera_raw("jpg") && is_picture("dng"));
		let Mixed = picture_targets(["png", "jpg", "heic"]);
		assert_eq!(Mixed, PictureFormat::ALL);

	}

	#[test]
	fn the_format_every_file_already_is_is_not_offered() {

		let T = picture_targets(["jpg", "jpeg", "jfif"]);
		assert!(!T.contains(&PictureFormat::Jpeg));
		assert_eq!(T.len(), PictureFormat::ALL.len() - 1);
		assert_eq!(picture_targets(["heic", "heic"]), PictureFormat::ALL);
		assert!(picture_targets(["png", "jpg"]).contains(&PictureFormat::Png));

	}

	#[test]
	fn the_own_format_is_the_one_every_file_is() {

		assert_eq!(picture_own_format(["jpg", "jpeg", "jfif"]), Some(PictureFormat::Jpeg));
		assert_eq!(picture_own_format(["png"]), Some(PictureFormat::Png));
		assert_eq!(picture_own_format(["png", "jpg"]), None);
		assert_eq!(picture_own_format(["heic"]), None, "read but not written");
		assert_eq!(picture_own_format(["jpg", "txt"]), None);
		assert_eq!(picture_own_format([]), None);

	}

	#[test]
	fn every_target_is_written_and_read_back_at_its_size() {

		let (W, H) = (40, 24);
		let Rgba = sample(W, H, true);
		for F in PictureFormat::ALL {
			let Bytes = encode_picture(Picture { width: W, height: H, rgba: &Rgba }, F, &PictureOptions::default()).unwrap_or_else(|E| panic!("{}: {E:#}", F.label()));
			if F == PictureFormat::Avif {
				let At = Bytes.windows(4).position(|B| B == b"ispe").expect("the size box") + 8;
				assert_eq!((u32::from_be_bytes(Bytes[At..At + 4].try_into().unwrap()), u32::from_be_bytes(Bytes[At + 4..At + 8].try_into().unwrap())), (W, H));
				continue;
			}
			if F == PictureFormat::Jxl {
				let Img = jxl_oxide::JxlImage::builder().read(Cursor::new(&Bytes)).expect("our JPEG XL file opens in the reference decoder");
				assert_eq!((Img.width(), Img.height()), (W, H));
				continue;
			}
			let Back = image::load_from_memory(&Bytes).unwrap_or_else(|E| panic!("{} does not read back: {E}", F.label()));
			let Want = if F == PictureFormat::Ico { (W.max(H), W.max(H)) } else { (W, H) };
			assert_eq!((Back.width(), Back.height()), Want, "{}", F.label());
			if F == PictureFormat::Ico {
				continue;
			}
			let Px = Back.to_rgba8();
			let Corner = Px.get_pixel(2, 2).0;
			if F.keeps_transparency() {
				assert_eq!(Corner[3], 0, "{}", F.label());
			} else {
				assert_eq!(Corner[3], 255, "{}", F.label());
				assert!(Corner[..3].iter().all(|c| *c > 240), "{}: {Corner:?} is not the white background", F.label());
			}
		}

	}

	#[test]
	fn the_formats_without_loss_give_the_same_pixels_back() {

		let (W, H) = (33, 17);
		let Rgba = sample(W, H, false);
		for F in [PictureFormat::Png, PictureFormat::Webp, PictureFormat::Bmp, PictureFormat::Tiff, PictureFormat::Qoi] {
			let Bytes = encode_picture(Picture { width: W, height: H, rgba: &Rgba }, F, &PictureOptions { quality: 100, ..Default::default() }).unwrap();
			assert_eq!(image::load_from_memory(&Bytes).unwrap().to_rgba8().into_raw(), Rgba, "{}", F.label());
		}

	}

	#[test]
	fn a_picture_is_fitted_into_what_was_asked_for_and_what_the_format_allows() {

		assert_eq!(fitted(4000, 3000, 2000), (2000, 1500));
		assert_eq!(fitted(100, 50, 2000), (100, 50), "never made bigger");
		assert_eq!(fitted(10_000, 1, 100), (100, 1), "never zero on a side");
		let (W, H) = (600, 300);
		let Rgba = sample(W, H, false);
		let Ico = encode_picture(Picture { width: W, height: H, rgba: &Rgba }, PictureFormat::Ico, &PictureOptions::default()).unwrap();
		let Back = image::load_from_memory(&Ico).unwrap();
		assert_eq!((Back.width(), Back.height()), (256, 256), "an icon file holds 256 pixels at most, on a square");
		let Small = encode_picture(Picture { width: W, height: H, rgba: &Rgba }, PictureFormat::Png, &PictureOptions { max_side: Some(60), ..Default::default() }).unwrap();
		let Back = image::load_from_memory(&Small).unwrap();
		assert_eq!((Back.width(), Back.height()), (60, 30));

	}

	#[test]
	fn a_bigger_photo_goes_through_our_jpeg_xl_encoder() {

		let (W, H) = (1500, 1100);
		let Rgba = sample(W, H, false);
		let Bytes = encode_picture(Picture { width: W, height: H, rgba: &Rgba }, PictureFormat::Jxl, &PictureOptions::default()).unwrap();
		let Img = jxl_oxide::JxlImage::builder().read(Cursor::new(&Bytes)).unwrap();
		assert_eq!((Img.width(), Img.height()), (W, H));
		let frame = Img.render_frame(0).expect("the reference decoder renders it");
		let Fb = frame.image_all_channels();
		let Buf = Fb.buf();
		let Ch = Fb.channels();
		let At = |X: usize, Y: usize, C: usize| Buf[(Y * W as usize + X) * Ch + C];
		assert!((At(1400, 10, 0) - At(100, 10, 0)) > 0.5, "red rises along the row");
		assert!((At(10, 1000, 1) - At(10, 100, 1)) > 0.5, "green rises down the column");

	}

	#[test]
	#[ignore = "a measurement: a few seconds in a release build, minutes in a debug one"]
	fn a_24_megapixel_photo_in_every_target() {

		let (W, H) = (6000u32, 4000u32);
		let mut Rgba = Vec::with_capacity((W * H * 4) as usize);
		let mut Seed = 0x2545_F491u32;
		for Y in 0..H {
			for X in 0..W {
				Seed ^= Seed << 13;
				Seed ^= Seed >> 17;
				Seed ^= Seed << 5;
				let N = (Seed & 15) as u32;
				Rgba.extend_from_slice(&[((X * 240 / W) + N) as u8, ((Y * 240 / H) + N) as u8, (((X + Y) * 120 / (W + H)) + N) as u8, 255]);
			}
		}
		for F in PictureFormat::ALL {
			let T = std::time::Instant::now();
			let Bytes = encode_picture(Picture { width: W, height: H, rgba: &Rgba }, F, &PictureOptions::default()).unwrap();
			println!("{:<8} {:>7.0} ms {:>8.1} MB", F.label(), T.elapsed().as_secs_f64() * 1000.0, Bytes.len() as f64 / 1_048_576.0);
		}

	}

	#[test]
	fn wrong_data_is_refused_not_written() {

		let Bad = Picture { width: 10, height: 10, rgba: &[0u8; 12] };
		assert!(encode_picture(Bad, PictureFormat::Png, &PictureOptions::default()).is_err());
		let Empty = Picture { width: 0, height: 10, rgba: &[] };
		assert!(encode_picture(Empty, PictureFormat::Png, &PictureOptions::default()).is_err());

	}

	#[test]
	fn a_file_is_never_replaced_the_name_counts_up() {

		let D = tmp("names");
		std::fs::write(D.join("photo.png"), b"the user's own file").unwrap();
		let A = write_new(&D, "photo.png", b"one").unwrap();
		let B = write_new(&D, "photo.png", b"two").unwrap();
		assert_eq!(A.file_name().unwrap(), "photo (2).png");
		assert_eq!(B.file_name().unwrap(), "photo (3).png");
		assert_eq!(std::fs::read(D.join("photo.png")).unwrap(), b"the user's own file");
		assert_eq!(std::fs::read(&B).unwrap(), b"two");
		std::fs::write(D.join("LICENSE"), b"x").unwrap();
		assert_eq!(write_new(&D, "LICENSE", b"y").unwrap().file_name().unwrap(), "LICENSE (2)");
		std::fs::write(D.join(".env"), b"x").unwrap();
		assert_eq!(write_new(&D, ".env", b"y").unwrap().file_name().unwrap(), ".env (2)");
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn a_converted_name_that_is_too_long_is_shortened_to_fit() {

		let D = tmp("long-names");
		let Name = format!("{}.png", "a".repeat(252));
		let A = write_new(&D, &Name, b"one").unwrap();
		let Made = A.file_name().unwrap().to_string_lossy().into_owned();
		assert_eq!(Made, format!("{}.png", "a".repeat(251)), "the stem gives up the room the extension needs");
		let B = write_new(&D, &Name, b"two").unwrap();
		assert_eq!(B.file_name().unwrap().to_string_lossy(), format!("{} (2).png", "a".repeat(247)));
		let Wide = format!("{}.png", "ş".repeat(130));
		let C = write_new(&D, &Wide, b"three").unwrap();
		let Made = C.file_name().unwrap().to_string_lossy().into_owned();
		assert!(Made.len() <= 255 && Made.encode_utf16().count() <= 255, "{Made}");
		assert!(Made.ends_with(".png"));
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn the_target_name_is_the_sources_name_with_the_new_extension() {

		assert_eq!(target_name(Path::new(r"C:\p\IMG_0001.HEIC"), "jpg"), "IMG_0001.jpg");
		assert_eq!(target_name(Path::new("a.b.png"), "webp"), "a.b.webp");
		assert_eq!(ext_of(Path::new(r"C:\p\IMG_0001.HEIC")), "heic");
		assert_eq!(ext_of(Path::new("noext")), "");

	}
}

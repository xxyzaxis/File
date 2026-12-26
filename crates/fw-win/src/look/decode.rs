use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, anyhow};
use image::{AnimationDecoder, DynamicImage, ImageDecoder, RgbaImage};

use crate::thumbs::Bgra;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodedSource {
	Image,
	WindowsCodec,
	EmbeddedJpeg,
	ShellThumbnail,
	ShellImage,
}

pub struct Decoded {
	pub source: DecodedSource,
	pub frames: Vec<(Bgra, u32)>,
	pub orientation: u8,
	pub exif: Vec<(String, String)>,
	pub width: u32,
	pub height: u32,
}

const RAW_EXTENSIONS: &[&str] =
	&["arw", "cr2", "cr3", "crw", "dng", "erf", "kdc", "mef", "mos", "mrw", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2", "rwl", "sr2", "srf", "srw", "x3f"];

pub fn is_raw(Ext: &str) -> bool {
	RAW_EXTENSIONS.contains(&Ext)
}

fn to_bgra(Img: RgbaImage) -> Bgra {

	let (Width, Height) = Img.dimensions();
	let mut Data = Img.into_raw();
	for Px in Data.chunks_exact_mut(4) {
		Px.swap(0, 2);
	}
	Bgra { width: Width, height: Height, data: Data }

}

fn fit(W: u32, H: u32, MaxSide: u32) -> (u32, u32) {

	let M = W.max(H);
	if M <= MaxSide || M == 0 {
		return (W, H);
	}
	let S = MaxSide as f64 / M as f64;
	(((W as f64 * S).round() as u32).max(1), ((H as f64 * S).round() as u32).max(1))

}

fn shrink_fast(Img: RgbaImage, MaxSide: u32, UseAlpha: bool, Filter: fast_image_resize::FilterType) -> RgbaImage {

	let (Nw, Nh) = fit(Img.width(), Img.height(), MaxSide);
	shrink_to(Img, Nw, Nh, UseAlpha, Filter)

}

fn shrink_to(Img: RgbaImage, Nw: u32, Nh: u32, UseAlpha: bool, Filter: fast_image_resize::FilterType) -> RgbaImage {

	use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer, images};

	let (W, H) = Img.dimensions();
	if (Nw, Nh) == (W, H) {
		return Img;
	}

	if let Ok(Src) = images::ImageRef::new(W, H, Img.as_raw(), PixelType::U8x4) {
		let mut Dst = images::Image::new(Nw, Nh, PixelType::U8x4);
		let Options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(Filter)).use_alpha(UseAlpha);
		if Resizer::new().resize(&Src, &mut Dst, &Options).is_ok() {
			if let Some(Resized) = RgbaImage::from_raw(Nw, Nh, Dst.into_vec()) {
				return Resized;
			}
		}
	}
	image::imageops::resize(&Img, Nw, Nh, image::imageops::FilterType::Triangle)

}

fn shrink(Img: RgbaImage, MaxSide: u32) -> RgbaImage {
	shrink_fast(Img, MaxSide, true, fast_image_resize::FilterType::Bilinear)
}

fn shrink_raw_preview(Img: RgbaImage, MaxSide: u32) -> RgbaImage {
	shrink_fast(Img, MaxSide, false, fast_image_resize::FilterType::Bilinear)
}

fn exif_fields(Raw: &[u8], DefaultOrientation: u8) -> (u8, Vec<(String, String)>) {

	let Ok(Ex) = exif::Reader::new().read_raw(Raw.to_vec()) else {
		return (DefaultOrientation, Vec::new());
	};
	let Orientation =
		Ex.get_field(exif::Tag::Orientation, exif::In::PRIMARY).and_then(|f| f.value.get_uint(0)).map_or(DefaultOrientation, |V| V.clamp(1, 8) as u8);
	let Fields = Ex
		.fields()
		.filter(|f| !matches!(f.tag, exif::Tag::MakerNote | exif::Tag::UserComment) && f.tag.description().is_some())
		.map(|f| (f.tag.to_string(), f.display_value().with_unit(&Ex).to_string().trim_matches('"').to_string()))
		.filter(|(_, V)| !V.is_empty() && V.len() < 200)
		.collect();
	(Orientation, Fields)

}

fn orient(Img: DynamicImage, O: u8) -> DynamicImage {
	match O {
		2 => Img.fliph(),
		3 => Img.rotate180(),
		4 => Img.flipv(),
		5 => Img.rotate90().fliph(),
		6 => Img.rotate90(),
		7 => Img.rotate270().fliph(),
		8 => Img.rotate270(),
		_ => Img,
	}
}

const MAX_FRAME_BYTES: usize = 768 << 20;

fn decode_limits() -> image::Limits {
	image::Limits::default()
}

fn frames_of<'a>(Frames: image::Frames<'a>, MaxSide: u32) -> anyhow::Result<Vec<(Bgra, u32)>> {

	let mut Out = Vec::new();
	let mut Kept = 0usize;
	for f in Frames {
		let f = f?;
		let (N, D) = f.delay().numer_denom_ms();
		let Ms = if D == 0 { 100 } else { (N / D).max(20) };
		let Frame = to_bgra(shrink(f.into_buffer(), MaxSide));
		Kept = Kept.saturating_add(Frame.data.len());
		Out.push((Frame, Ms));
		if Out.len() >= 4096usize || Kept >= MAX_FRAME_BYTES {
			break;
		}
	}
	Ok(Out)

}

fn animated(Bytes: &[u8], Format: image::ImageFormat, MaxSide: u32) -> Option<Vec<(Bgra, u32)>> {

	use image::ImageDecoder;
	use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
	let Frames = match Format {
		image::ImageFormat::Gif => {
			let mut D = GifDecoder::new(Cursor::new(Bytes)).ok()?;
			D.set_limits(decode_limits()).ok()?;
			frames_of(D.into_frames(), MaxSide).ok()?
		}
		image::ImageFormat::Png => {
			let D = PngDecoder::with_limits(Cursor::new(Bytes), decode_limits()).ok()?;
			if !D.is_apng().ok()? {
				return None;
			}
			frames_of(D.apng().ok()?.into_frames(), MaxSide).ok()?
		}
		image::ImageFormat::WebP => {
			let mut D = WebPDecoder::new(Cursor::new(Bytes)).ok()?;
			if !D.has_animation() {
				return None;
			}
			D.set_limits(decode_limits()).ok()?;
			frames_of(D.into_frames(), MaxSide).ok()?
		}
		_ => return None,
	};
	(Frames.len() > 1).then_some(Frames)

}

fn with_image_crate(Bytes: &[u8], MaxSide: u32) -> anyhow::Result<Decoded> {
	with_image_crate_frames(Bytes, MaxSide, 1, shrink, true, true)
}

fn with_image_crate_oriented(
	Bytes: &[u8],
	MaxSide: u32,
	DefaultOrientation: u8,
	Resize: fn(RgbaImage, u32) -> RgbaImage,
) -> anyhow::Result<Decoded> {
	with_image_crate_frames(Bytes, MaxSide, DefaultOrientation, Resize, true, false)
}

fn with_image_crate_frames(
	Bytes: &[u8],
	MaxSide: u32,
	DefaultOrientation: u8,
	Resize: fn(RgbaImage, u32) -> RgbaImage,
	Animate: bool,
	ManageJpeg: bool,
) -> anyhow::Result<Decoded> {

	let mut Reader = image::ImageReader::new(Cursor::new(Bytes)).with_guessed_format()?;
	Reader.limits(decode_limits());
	let Format = Reader.format().ok_or_else(|| anyhow!("unknown format"))?;
	if Animate && let Some(Frames) = animated(Bytes, Format, MaxSide) {
		let (Width, Height) = (Frames[0].0.width, Frames[0].0.height);
		return Ok(Decoded { source: DecodedSource::Image, frames: Frames, orientation: 1, exif: Vec::new(), width: Width, height: Height });
	}
	let mut Dec = Reader.into_decoder()?;
	let (Orientation, Exif) = Dec.exif_metadata().ok().flatten().map(|R| exif_fields(&R, DefaultOrientation)).unwrap_or((DefaultOrientation, Vec::new()));
	let Profile = if ManageJpeg && Format == image::ImageFormat::Jpeg && Dec.color_type() == image::ColorType::Rgb8 {
		Dec.icc_profile().ok().flatten().filter(|P| P.get(16..20) == Some(b"RGB "))
	} else {
		None
	};
	decode_limits().reserve(Dec.total_bytes())?;
	let Img = orient(DynamicImage::from_decoder(Dec)?, Orientation);
	let (Width, Height) = (Img.width(), Img.height());
	let mut Fitted = Resize(Img.into_rgba8(), MaxSide);
	if let Some(Profile) = Profile {
		let (W, H) = Fitted.dimensions();
		let Rgb = DynamicImage::ImageRgba8(Fitted).into_rgb8();
		Fitted = crate::pane_picture::profile_to_srgb(&Profile, W, H, Rgb.as_raw(), 8)
			.and_then(|Pixels| RgbaImage::from_raw(W, H, Pixels))
			.unwrap_or_else(|| DynamicImage::ImageRgb8(Rgb).into_rgba8());
	}
	Ok(Decoded { source: DecodedSource::Image, frames: vec![(to_bgra(Fitted), 0)], orientation: Orientation, exif: Exif, width: Width, height: Height })

}

pub fn svg_thumbnail(path: &Path, Size: u32) -> Option<Bgra> {

	if std::fs::metadata(path).ok()?.len() > 8 << 20 {
		return None;
	}
	let Bytes = std::fs::read(path).ok()?;
	let Decoded = std::panic::catch_unwind(|| svg(&Bytes, Size.max(16))).ok()?.ok()?;
	Decoded.frames.into_iter().next().map(|(Frame, _)| Frame)

}

fn svg(Bytes: &[u8], MaxSide: u32) -> anyhow::Result<Decoded> {
	svg_sized(Bytes, MaxSide, false)
}

pub(crate) fn svg_options<'a>() -> resvg::usvg::Options<'a> {

	use resvg::usvg;
	usvg::Options {
		image_href_resolver: usvg::ImageHrefResolver { resolve_data: usvg::ImageHrefResolver::default_data_resolver(), resolve_string: Box::new(|_, _| None) },
		..usvg::Options::default()
	}

}

fn svg_sized(Bytes: &[u8], MaxSide: u32, Exact: bool) -> anyhow::Result<Decoded> {

	use resvg::{tiny_skia, usvg};
	let mut Opt = svg_options();
	if Bytes.windows(5).any(|W| W == b"<text") {
		static FONTS: std::sync::OnceLock<std::sync::Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
		Opt.fontdb = FONTS
			.get_or_init(|| {
				let mut Db = usvg::fontdb::Database::new();
				Db.load_system_fonts();
				std::sync::Arc::new(Db)
			})
			.clone();
	}
	let Tree = usvg::Tree::from_data(Bytes, &Opt)?;
	let Size = Tree.size();
	let (W, H) = (Size.width().max(1.0), Size.height().max(1.0));
	let Target = MaxSide.min(4096).max(1) as f32;
	let S = if Exact && MaxSide < u32::MAX { Target } else { Target.min(W.max(H).max(1024.0)) } / W.max(H);
	let Side = |V: f32| ((V * S).ceil() as u32).clamp(1, 4096);
	let (Pw, Ph) = (Side(W), Side(H));
	let mut Pix = tiny_skia::Pixmap::new(Pw, Ph).ok_or_else(|| anyhow!("svg size"))?;
	resvg::render(&Tree, tiny_skia::Transform::from_scale(S, S), &mut Pix.as_mut());
	let mut Data = Pix.take();
	for Px in Data.chunks_exact_mut(4) {
		let a = Px[3] as u32;
		if a > 0 && a < 255 {
			for C in &mut Px[..3] {
				*C = ((*C as u32 * 255 + a / 2) / a).min(255) as u8;
			}
		}
		Px.swap(0, 2);
	}
	Ok(Decoded { source: DecodedSource::Image, frames: vec![(Bgra { width: Pw, height: Ph, data: Data }, 0)], orientation: 1, exif: Vec::new(), width: W.round() as u32, height: H.round() as u32 })

}

fn wic(path: &Path, MaxSide: u32) -> anyhow::Result<Decoded> {

	use windows::Win32::Foundation::GENERIC_READ;
	use windows::Win32::Graphics::Imaging::*;
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
	use windows::core::{Interface, PCWSTR};
	crate::shell::ensure_com();
	let W = crate::wide::wide(path);
	unsafe {
		let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
		let Dec = f.CreateDecoderFromFilename(PCWSTR(W.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
		let Frame = Dec.GetFrame(0)?;
		let (mut Fw, mut Fh) = (0u32, 0u32);
		Frame.GetSize(&mut Fw, &mut Fh)?;
		let (Nw, Nh) = fit(Fw, Fh, MaxSide);
		let mut Src: IWICBitmapSource = Frame.cast()?;
		if (Nw, Nh) != (Fw, Fh) {
			let Sc = f.CreateBitmapScaler()?;
			Sc.Initialize(&Src, Nw, Nh, WICBitmapInterpolationModeFant)?;
			Src = Sc.cast()?;
		}
		let Conv = f.CreateFormatConverter()?;
		Conv.Initialize(&Src, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
		let Stride = Nw * 4;
		let mut Data = vec![0u8; (Stride * Nh) as usize];
		Conv.CopyPixels(std::ptr::null(), Stride, &mut Data)?;
		Ok(Decoded { source: DecodedSource::WindowsCodec, frames: vec![(Bgra { width: Nw, height: Nh, data: Data }, 0)], orientation: 1, exif: Vec::new(), width: Fw, height: Fh })
	}

}

fn raw_embedded_jpeg(Bytes: &[u8], MaxSide: u32, RawOrientation: u8, ManageJpeg: bool) -> anyhow::Result<Decoded> {

	let mut Candidates = Vec::new();
	let mut I = 0;
	while I + 3 < Bytes.len() {
		if Bytes[I] == 0xFF && Bytes[I + 1] == 0xD8 && Bytes[I + 2] == 0xFF {
			let R = image::ImageReader::with_format(Cursor::new(&Bytes[I..]), image::ImageFormat::Jpeg);
			if let Ok((W, H)) = R.into_dimensions() {
				Candidates.push((std::cmp::Reverse(u64::from(W) * u64::from(H)), I));
			}
		}
		I += 1;
	}
	Candidates.sort_unstable();
	for (_, Start) in Candidates {
		if let Ok(mut Decoded) = with_image_crate_frames(&Bytes[Start..], MaxSide, RawOrientation, shrink, false, ManageJpeg) {
			Decoded.source = DecodedSource::EmbeddedJpeg;
			return Ok(Decoded);
		}
	}
	Err(anyhow!("no usable embedded JPEG"))

}

fn read_at(File: &mut std::fs::File, Offset: u64, Bytes: &mut [u8]) -> std::io::Result<()> {

	File.seek(SeekFrom::Start(Offset))?;
	File.read_exact(Bytes)

}

fn tiff_previews(File: &mut std::fs::File, Header: &[u8; 16]) -> Option<(Vec<(u32, u32)>, Option<u8>)> {

	let Little = match &Header[..4] {
		b"II\x2a\0" | b"II\x55\0" => true,
		b"MM\0\x2a" => false,
		_ => return None,
	};
	let Word = |B: &[u8]| {
		if Little { u16::from_le_bytes([B[0], B[1]]) } else { u16::from_be_bytes([B[0], B[1]]) }
	};
	let Long = |B: &[u8]| {
		let Bytes = [B[0], B[1], B[2], B[3]];
		if Little { u32::from_le_bytes(Bytes) } else { u32::from_be_bytes(Bytes) }
	};
	let mut Directories = vec![Long(&Header[4..])];
	let mut Previews = Vec::new();
	let mut Orientation = None;
	for Index in 0..16 {
		let Some(&Offset) = Directories.get(Index) else {
			break;
		};
		if Offset == 0 || Directories[..Index].contains(&Offset) {
			continue;
		}
		let mut Count = [0; 2];
		if read_at(File, u64::from(Offset), &mut Count).is_err() {
			continue;
		}
		let Count = usize::from(Word(&Count));
		if Count > 1024 {
			continue;
		}
		let mut Entries = vec![0; Count * 12 + 4];
		if read_at(File, u64::from(Offset) + 2, &mut Entries).is_err() {
			continue;
		}
		let (mut Jpeg, mut JpegLen, mut Strip, mut StripLen) = (0, 0, 0, 0);
		let (mut Compression, mut Photometric) = (0, None);
		for Entry in Entries[..Count * 12].chunks_exact(12) {
			let Tag = Word(Entry);
			let Kind = Word(&Entry[2..]);
			let Len = Long(&Entry[4..]);
			let Data = &Entry[8..];
			if Tag == 330 && matches!(Kind, 4 | 13) && (2..=16).contains(&Len) {
				let mut Offsets = vec![0; Len as usize * 4];
				if read_at(File, u64::from(Long(Data)), &mut Offsets).is_ok() {
					Directories.extend(Offsets.chunks_exact(4).map(Long));
				}
			} else if Len == 1 {
				let Value = match Kind {
					3 => u32::from(Word(Data)),
					4 | 13 => Long(Data),
					_ => continue,
				};
				match Tag {
					259 => Compression = Value,
					262 => Photometric = Some(Value),
					273 => Strip = Value,
					274 if Index == 0 && (1..=8).contains(&Value) => Orientation = Some(Value as u8),
					279 => StripLen = Value,
					330 => Directories.push(Value),
					513 => Jpeg = Value,
					514 => JpegLen = Value,
					_ => {}
				}
			}
		}
		if Jpeg != 0 && JpegLen != 0 {
			Previews.push((Jpeg, JpegLen));
		}
		let Canon = Index == 0 && Header.starts_with(b"II*\0\x10\0\0\0CR\x02\0") && Compression == 6 && Photometric.is_none();
		if (Canon || (matches!(Compression, 6 | 7) && matches!(Photometric, Some(2 | 6)))) && Strip != 0 && StripLen != 0 {
			Previews.push((Strip, StripLen));
		}
		let Next = Long(&Entries[Count * 12..]);
		if Next != 0 {
			Directories.push(Next);
		}
	}
	Some((Previews, Orientation))

}

fn raw_preview_rank(Dng: bool, W: u32, H: u32) -> Option<(bool, u64)> {

	let Pixels = u64::from(W) * u64::from(H);
	let Small = W.max(H) < 1024;
	(Pixels <= 100_000_000 && (!Small || (Dng && W.max(H) >= 960))).then_some((Small, Pixels))

}

pub fn decode_raw_preview(path: &Path, MaxSide: u32) -> Option<Decoded> {
	camera_jpeg(path, MaxSide, None)
}

fn camera_jpeg(path: &Path, MaxSide: u32, Detail: Option<(u8, (u32, u32))>) -> Option<Decoded> {

	let Dng = Detail.is_none() && path.extension().is_some_and(|Ext| Ext.eq_ignore_ascii_case("dng"));
	let mut File = std::fs::File::open(path).ok()?;
	let mut Header = [0; 16];
	File.read_exact(&mut Header).ok()?;
	let (Ranges, RawOrientation) = if &Header == b"FUJIFILMCCD-RAW " {
		let mut Range = [0; 8];
		read_at(&mut File, 84, &mut Range).ok()?;
		(vec![(u32::from_be_bytes(Range[..4].try_into().ok()?), u32::from_be_bytes(Range[4..].try_into().ok()?))], None)
	} else if &Header[4..12] == b"ftypcrx " {
		crate::embedded_thumb::cr3_preview_ranges(&mut File)?
	} else {
		tiff_previews(&mut File, &Header)?
	};
	let FileLen = File.metadata().ok()?.len();
	let mut Candidates = Vec::new();
	for (Offset, Len) in Ranges {
		if !(4..=32 * 1024 * 1024).contains(&Len) || u64::from(Offset) + u64::from(Len) > FileLen {
			continue;
		}
		let mut Head = vec![0; (Len as usize).min(128 * 1024)];
		if read_at(&mut File, u64::from(Offset), &mut Head).is_err() || !Head.starts_with(&[0xff, 0xd8, 0xff]) {
			continue;
		}
		let Reader = image::ImageReader::with_format(Cursor::new(Head), image::ImageFormat::Jpeg);
		if let Ok((W, H)) = Reader.into_dimensions() {
			if let Some(Rank) = raw_preview_rank(Dng, W, H) {
				if let Some((Orientation, Size)) = Detail {
					let Dims = if (5..=8).contains(&Orientation) { (H, W) } else { (W, H) };
					if !same_raw_aspect(Size, Dims) || W.max(H) < Size.0.max(Size.1).saturating_mul(2) {
						continue;
					}
				}
				Candidates.push((Rank, Offset, Len));
			}
		}
	}
	Candidates.sort_unstable();
	Candidates.dedup();
	if Detail.is_some() {
		Candidates.reverse();
	}
	for (_, Offset, Len) in Candidates {
		let mut Bytes = vec![0; Len as usize];
		if read_at(&mut File, u64::from(Offset), &mut Bytes).is_ok() {
			if let Some((Orientation, Size)) = Detail {
				let Ok(mut Decoded) = with_image_crate_frames(&Bytes, MaxSide, Orientation, shrink_raw_preview, false, true) else {
					continue;
				};
				if Decoded.orientation != Orientation || !same_raw_aspect(Size, (Decoded.width, Decoded.height)) {
					continue;
				}
				Decoded.source = DecodedSource::EmbeddedJpeg;
				return Some(Decoded);
			}
			if path.extension().is_some_and(|Ext| Ext.eq_ignore_ascii_case("dng"))
				&& let Some(Rgba) = crate::embedded_thumb::dng_jpeg(&Bytes)
			{
				let Orientation = RawOrientation.unwrap_or(1);
				let Image = orient(DynamicImage::ImageRgba8(Rgba), Orientation);
				let (Width, Height) = (Image.width(), Image.height());
				let Frame = to_bgra(shrink_raw_preview(Image.into_rgba8(), MaxSide));
				return Some(Decoded { source: DecodedSource::EmbeddedJpeg, frames: vec![(Frame, 0)], orientation: Orientation, exif: Vec::new(), width: Width, height: Height });
			}
			if let Ok(mut Decoded) = with_image_crate_frames(&Bytes, MaxSide, RawOrientation.unwrap_or(1), shrink_raw_preview, false, true) {
				Decoded.source = DecodedSource::EmbeddedJpeg;
				return Some(Decoded);
			}
		}
	}
	None

}

fn design_size(W: u32, H: u32, MaxSide: u32) -> (u32, u32) {

	let Long = W.max(H).max(1);
	let Target = 720u32.max(Long).min(MaxSide);
	let S = Target as f64 / Long as f64;
	(((W as f64 * S).round() as u32).max(1), ((H as f64 * S).round() as u32).max(1))

}

fn design(path: &Path, MaxSide: u32) -> Option<Decoded> {

	let Img = crate::design::preview(path)?;
	let (W, H) = Img.dimensions();
	let (Dw, Dh) = design_size(W, H, MaxSide);
	let Img = if (Dw, Dh) == (W, H) { Img } else { image::imageops::resize(&Img, Dw, Dh, image::imageops::FilterType::CatmullRom) };
	Some(Decoded { source: DecodedSource::Image, frames: vec![(to_bgra(Img), 0)], orientation: 1, exif: Vec::new(), width: Dw, height: Dh })

}

pub(crate) fn bgra_within(Img: RgbaImage, MaxSide: u32) -> Bgra {
	to_bgra(shrink(Img, MaxSide))
}

pub(crate) fn raw_jpeg_within(Img: RgbaImage, MaxSide: u32) -> Bgra {

	use fast_image_resize::FilterType::CatmullRom;

	let H = Img.height();
	let (Nw, Nh) = fit(Img.width(), H, MaxSide);
	let Rows = shrink_to(Img, Nw, H, false, CatmullRom);
	to_bgra(shrink_to(Rows, Nw, Nh, false, CatmullRom))

}

fn psd(Bytes: &[u8], MaxSide: u32) -> anyhow::Result<Decoded> {

	let Img = crate::psd_thumb::whole(Bytes).context("psd pixels")?;
	let (Width, Height) = Img.dimensions();
	Ok(Decoded { source: DecodedSource::Image, frames: vec![(to_bgra(shrink(Img, MaxSide)), 0)], orientation: 1, exif: Vec::new(), width: Width, height: Height })

}

pub fn dimensions(path: &Path) -> Option<(u32, u32)> {

	let Ext = path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
	if crate::design::is_design_ext(&Ext) {
		if let Some(Img) = crate::design::preview(path) {
			return Some(design_size(Img.width(), Img.height(), u32::MAX));
		}
	}
	if Ext == "svg" || Ext == "svgz" {
		let Bytes = std::fs::read(path).ok()?;
		let Tree = resvg::usvg::Tree::from_data(&Bytes, &svg_options()).ok()?;
		return Some((Tree.size().width().round() as u32, Tree.size().height().round() as u32));
	}
	if Ext == "jxl" {
		if let Some(D) = std::fs::File::open(path).ok().and_then(|f| jxl_size(&mut std::io::BufReader::new(f))) {
			return Some(D);
		}
	}
	if !is_raw(&Ext) {
		if let Ok(R) = image::ImageReader::open(path).and_then(|R| R.with_guessed_format()) {
			if let Ok(mut D) = R.into_decoder() {
				let (W, H) = D.dimensions();
				let O = D.exif_metadata().ok().flatten().map_or(1, |Raw| exif_fields(&Raw, 1).0);
				return Some(if (5..=8).contains(&O) { (H, W) } else { (W, H) });
			}
		}
	}
	use windows::Win32::Foundation::GENERIC_READ;
	use windows::Win32::Graphics::Imaging::*;
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
	use windows::core::PCWSTR;
	crate::shell::ensure_com();
	let W = crate::wide::wide(path);
	unsafe {
		let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
		let Dec = f.CreateDecoderFromFilename(PCWSTR(W.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
		let Frame = Dec.GetFrame(0).ok()?;
		let (mut Fw, mut Fh) = (0u32, 0u32);
		Frame.GetSize(&mut Fw, &mut Fh).ok()?;
		Some((Fw, Fh))
	}

}

fn jxl_size<R: Read + Seek>(R: &mut R) -> Option<(u32, u32)> {

	let mut Sig = [0u8; 12];
	R.read_exact(&mut Sig[..2]).ok()?;
	let Start = if Sig[..2] == [0xff, 0x0a] {
		0
	} else {
		R.read_exact(&mut Sig[2..]).ok()?;
		if Sig != [0, 0, 0, 0x0c, b'J', b'X', b'L', b' ', 0x0d, 0x0a, 0x87, 0x0a] {
			return None;
		}
		let mut At = 12u64;
		let mut Found = None;
		for _ in 0..64 {
			R.seek(SeekFrom::Start(At)).ok()?;
			let mut H = [0u8; 8];
			R.read_exact(&mut H).ok()?;
			let (mut Size, mut Head) = (u32::from_be_bytes([H[0], H[1], H[2], H[3]]) as u64, 8u64);
			if Size == 1 {
				let mut l = [0u8; 8];
				R.read_exact(&mut l).ok()?;
				Size = u64::from_be_bytes(l);
				Head = 16;
			}
			match &H[4..8] {
				b"jxlc" => Found = Some(At + Head),
				b"jxlp" => Found = Some(At + Head + 4),
				_ => {}
			}
			if Found.is_some() || Size < Head {
				break;
			}
			At += Size;
		}
		Found?
	};
	let mut B = [0u8; 24];
	R.seek(SeekFrom::Start(Start)).ok()?;
	let N = R.read(&mut B).ok()?;
	if N < 4 || B[..2] != [0xff, 0x0a] {
		return None;
	}
	let mut Pos = 16usize;
	let mut Bits = |K: usize| -> Option<u32> {
		let mut V = 0u32;
		for I in 0..K {
			let Byte = *B.get((Pos + I) / 8).filter(|_| (Pos + I) / 8 < N)?;
			V |= u32::from((Byte >> ((Pos + I) % 8)) & 1) << I;
		}
		Pos += K;
		Some(V)
	};
	let Small = Bits(1)? == 1;
	let Side = |Bits: &mut dyn FnMut(usize) -> Option<u32>| -> Option<u32> {
		if Small {
			return Some((Bits(5)? + 1) * 8);
		}
		let Width = [9, 13, 18, 30][Bits(2)? as usize];
		Some(Bits(Width)? + 1)
	};
	let H = Side(&mut Bits)?;
	let Ratio = Bits(3)?;
	let W = match Ratio {
		0 => Side(&mut Bits)?,
		_ => {
			let (Num, Den) = [(1, 1), (12, 10), (4, 3), (3, 2), (16, 9), (5, 4), (2, 1)][Ratio as usize - 1];
			(u64::from(H) * Num / Den) as u32
		}
	};
	let Orientation = match Bits(1) {
		Some(0) if Bits(1) == Some(1) => Bits(3).map_or(1, |O| O + 1),
		_ => 1,
	};
	Some(if Orientation > 4 { (H, W) } else { (W, H) })

}

pub fn decode_full(path: &Path, MaxSide: u32) -> anyhow::Result<Decoded> {
	decode_full_with_orientation(path, MaxSide, None, Some(crate::thumbs::Kind::Thumbnail))
}

pub fn decode_whole(path: &Path) -> anyhow::Result<Decoded> {
	decode_full_with_orientation(path, u32::MAX, None, None)
}

pub fn decode_svg_whole(path: &Path, MaxSide: u32) -> anyhow::Result<Decoded> {

	let Bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
	svg_sized(&Bytes, MaxSide, true)

}

pub fn decode_picture(path: &Path, MaxSide: u32) -> anyhow::Result<Decoded> {
	decode_full_with_orientation(path, MaxSide, None, Some(crate::thumbs::Kind::ThumbnailOnly))
}

pub fn decode_raw_whole(path: &Path) -> anyhow::Result<Decoded> {

	let Orientation = raw_container_orientation(path).unwrap_or(1);
	wic(path, u32::MAX).and_then(|D| orient_raw_wic(D, Orientation, None)).map_err(|E| {
		log::warn!("convert: RAW codec: {}: {E:#}", path.display());
		anyhow::anyhow!(crate::tr::tr("Bu RAW dosyasının tam resmi okunamadı: Windows'un \"Ham Görüntü Uzantısı\" gerekli (Microsoft Store)"))
	})

}

pub fn decode_raw_detail(path: &Path, MaxSide: u32, PreviewOrientation: u8, PreviewSize: (u32, u32)) -> anyhow::Result<Decoded> {

	if path.extension().is_some_and(|Ext| Ext.eq_ignore_ascii_case("arw"))
		&& let Some(Detail) = camera_jpeg(path, MaxSide, Some((PreviewOrientation, PreviewSize)))
	{
		return Ok(Detail);
	}
	decode_full_with_orientation(path, MaxSide, Some((PreviewOrientation, PreviewSize)), None)

}

pub fn same_raw_aspect((W, H): (u32, u32), (Nw, Nh): (u32, u32)) -> bool {

	let a = u64::from(Nw) * u64::from(H);
	let B = u64::from(W) * u64::from(Nh);
	a != 0 && B != 0 && a.abs_diff(B) <= a.max(B) / 100

}

fn raw_container_orientation(path: &Path) -> Option<u8> {

	let mut File = std::fs::File::open(path).ok()?;
	let mut Header = [0; 16];
	File.read_exact(&mut Header).ok()?;
	tiff_previews(&mut File, &Header)?.1

}

fn orient_raw_wic(mut Decoded: Decoded, Orientation: u8, PreviewSize: Option<(u32, u32)>) -> anyhow::Result<Decoded> {

	let SwapsAxes = (5..=8).contains(&Orientation);
	if Orientation == 1
		|| (SwapsAxes && PreviewSize.is_some_and(|Size| same_raw_aspect(Size, (Decoded.width, Decoded.height))))
	{
		return Ok(Decoded);
	}
	let (Pixels, Delay) = Decoded.frames.pop().context("missing WIC frame")?;
	let Image = RgbaImage::from_raw(Pixels.width, Pixels.height, Pixels.data).context("invalid WIC frame")?;
	let Image = orient(DynamicImage::ImageRgba8(Image), Orientation).into_rgba8();
	let (Width, Height) = Image.dimensions();
	Decoded.frames.push((Bgra { width: Width, height: Height, data: Image.into_raw() }, Delay));
	if SwapsAxes {
		std::mem::swap(&mut Decoded.width, &mut Decoded.height);
	}
	Decoded.orientation = Orientation;
	Ok(Decoded)

}

pub(crate) fn own_picture_thumbnail(path: &Path, Size: u32) -> Option<Bgra> {

	if std::fs::metadata(path).ok()?.len() > OWN_THUMBNAIL_MAX_FILE {
		return None;
	}
	let Bytes = std::fs::read(path).ok()?;
	let Decoded = with_image_crate_frames(&Bytes, Size, 1, shrink, false, false).or_else(|_| wic(path, Size)).ok()?;
	Decoded.frames.into_iter().next().map(|(B, _)| B)

}

const OWN_THUMBNAIL_MAX_FILE: u64 = 256 << 20;

fn decode_full_with_orientation(
	path: &Path,
	MaxSide: u32,
	RawPreview: Option<(u8, (u32, u32))>,
	ShellFallback: Option<crate::thumbs::Kind>,
) -> anyhow::Result<Decoded> {

	let Ext = path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
	if crate::design::is_design_ext(&Ext) {
		if let Some(D) = design(path, MaxSide) {
			return Ok(D);
		}
	}
	if Ext == "psb" {
		if let Some(B) = crate::psd_thumb::thumbnail(path, MaxSide.min(2048)) {
			let (Width, Height) = (B.width, B.height);
			return Ok(Decoded { source: DecodedSource::Image, frames: vec![(B, 0)], orientation: 1, exif: Vec::new(), width: Width, height: Height });
		}
	}
	let Raw = is_raw(&Ext);
	let mut RawOrientation = 1;
	if Raw {
		RawOrientation = raw_container_orientation(path).or(RawPreview.map(|(Orientation, _)| Orientation)).unwrap_or(1);
		let PreviewSize = RawPreview.map(|(_, Size)| Size);
		if let Ok(Decoded) = wic(path, MaxSide).and_then(|Decoded| orient_raw_wic(Decoded, RawOrientation, PreviewSize))
			&& PreviewSize.is_none_or(|Size| same_raw_aspect(Size, (Decoded.width, Decoded.height)))
		{
			return Ok(Decoded);
		}
	}
	let Bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
	if Ext == "svg" || Ext == "svgz" {
		return svg(&Bytes, MaxSide);
	}
	if !Raw {
		let Decoded = if ShellFallback.is_some() {
			with_image_crate(&Bytes, MaxSide)
		} else {
			with_image_crate_oriented(&Bytes, MaxSide, 1, shrink)
		};
		if let Ok(D) = Decoded {
			return Ok(D);
		}
	}
	if !Raw {
		if let Ok(D) = wic(path, MaxSide) {
			return Ok(D);
		}
	}
	if Raw {
		let Viewing = ShellFallback.is_some() || RawPreview.is_some();
		if let Ok(D) = raw_embedded_jpeg(&Bytes, MaxSide, RawOrientation, Viewing) {
			return Ok(D);
		}
	}
	if Ext == "psd" || Ext == "psb" {
		if let Ok(D) = psd(&Bytes, MaxSide) {
			return Ok(D);
		}
	}
	let Some(Kind) = ShellFallback else {
		return Err(anyhow!("no decodable detail image"));
	};
	let T = crate::thumbs::get_image(path, MaxSide.min(1024), Kind)?;
	let (Width, Height) = (T.width, T.height);
	let Source = if matches!(Kind, crate::thumbs::Kind::ThumbnailOnly) { DecodedSource::ShellThumbnail } else { DecodedSource::ShellImage };
	Ok(Decoded { source: Source, frames: vec![(T, 0)], orientation: 1, exif: Vec::new(), width: Width, height: Height })

}

#[cfg(test)]
mod tests {
	#[test]
	fn a_header_that_asks_for_terabytes_is_an_error() {

		let mut B = b"BM".to_vec();
		for V in [54i32, 0, 54, 40, 65535, -2147483647] {
			B.extend(V.to_le_bytes());
		}
		B.extend([1, 0, 24, 0]);
		B.extend([0; 24]);
		assert_eq!(B.len(), 54);
		assert!(super::with_image_crate(&B, 256).is_err());

	}

	#[test]
	fn an_svg_does_not_draw_a_file_its_image_names() {

		let Dir = std::env::temp_dir().join(format!("fw-svg-href-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Png = Dir.join("red.png");
		image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])).save(&Png).unwrap();
		let Href = Png.display().to_string().replace('&', "&amp;");
		let Svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><image width="8" height="8" href="{Href}"/></svg>"#);
		let D = super::svg_sized(Svg.as_bytes(), 16, true).unwrap();
		let _ = std::fs::remove_dir_all(&Dir);
		assert!(D.frames[0].0.data.chunks_exact(4).all(|p| p[3] == 0), "the file's pixels were drawn");
		let mut Data = Vec::new();
		image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255])).write_to(&mut std::io::Cursor::new(&mut Data), image::ImageFormat::Png).unwrap();
		let B64: String = Data
			.chunks(3)
			.flat_map(|C| {
				const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
				let N = (C[0] as u32) << 16 | (*C.get(1).unwrap_or(&0) as u32) << 8 | *C.get(2).unwrap_or(&0) as u32;
				(0..4).map(move |I| if I <= C.len() { A[(N >> (18 - 6 * I) & 63) as usize] as char } else { '=' })
			})
			.collect();
		let Inline = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><image width="8" height="8" href="data:image/png;base64,{B64}"/></svg>"#);
		let D = super::svg_sized(Inline.as_bytes(), 16, true).unwrap();
		assert!(D.frames[0].0.data.chunks_exact(4).any(|p| p[3] == 255));

	}

	#[test]
	fn a_huge_svg_is_drawn_at_the_size_asked() {

		let Svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="2000000" height="2000000"><rect width="100%" height="100%" fill="red"/></svg>"#;
		let D = super::svg_sized(Svg.as_bytes(), 256, false).unwrap();
		assert!(D.frames[0].0.width <= 256 && D.frames[0].0.height <= 256, "{}x{}", D.frames[0].0.width, D.frames[0].0.height);

	}

	#[test]
	fn a_jpeg_xl_header_gives_the_picture_size() {

		use super::jxl_size;
		use std::io::Cursor;
		assert_eq!(jxl_size(&mut Cursor::new([0xff, 0x0a, 0xb2, 0x11, 0x28, 0x9a, 0x0c, 0xe0, 0x1b])), Some((1234, 567)));
		assert_eq!(jxl_size(&mut Cursor::new([0xff, 0x0a, 0xf8, 0x01, 0x7e, 0x0c, 0xe0, 0x1b])), Some((64, 64)));
		assert_eq!(jxl_size(&mut Cursor::new([0xff, 0x0a, 0xff, 0x03])), Some((512, 256)));
		assert_eq!(jxl_size(&mut Cursor::new([0xff, 0x0a, 0xff, 0x2d])), Some((256, 512)));
		let mut Boxed = vec![0, 0, 0, 0x0c, b'J', b'X', b'L', b' ', 0x0d, 0x0a, 0x87, 0x0a];
		Boxed.extend_from_slice(&[0, 0, 0, 0x14, b'f', b't', b'y', b'p', b'j', b'x', b'l', b' ', 0, 0, 0, 0, b'j', b'x', b'l', b' ']);
		let mut C = Boxed.clone();
		C.extend_from_slice(&[0, 0, 0, 0x0e, b'j', b'x', b'l', b'c', 0xff, 0x0a, 0xf8, 0x01, 0x7e, 0x0c]);
		assert_eq!(jxl_size(&mut Cursor::new(C)), Some((64, 64)));
		let mut P = Boxed.clone();
		P.extend_from_slice(&[0, 0, 0, 0x12, b'j', b'x', b'l', b'p', 0, 0, 0, 0, 0xff, 0x0a, 0xf8, 0x01, 0x7e, 0x0c]);
		assert_eq!(jxl_size(&mut Cursor::new(P)), Some((64, 64)));
		assert_eq!(jxl_size(&mut Cursor::new(b"\x89PNG\r\n\x1a\n".to_vec())), None);
		assert_eq!(jxl_size(&mut Cursor::new(Boxed)), None);

	}

	#[test]
	fn a_raw_file_the_codec_cannot_read_is_an_error_never_its_preview() {

		let Dir = std::env::temp_dir().join(format!("fw-raw-whole-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Fake = Dir.join("broken.arw");
		std::fs::write(&Fake, [0xFF, 0xD8, 0xFF, 0xE0, 0, 16, b'J', b'F', b'I', b'F', 0, 1]).unwrap();
		assert!(super::decode_raw_whole(&Fake).is_err());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	use super::*;

	fn data(Name: &str) -> std::path::PathBuf {
		std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(Name)
	}

	#[test]
	fn an_svg_gets_a_thumbnail_of_its_size() {

		let B = svg_thumbnail(&data("look/a.svg"), 96).expect("a thumbnail");
		assert!(B.width.max(B.height) <= 96 && B.width.max(B.height) >= 48, "{}x{}", B.width, B.height);
		assert!(B.data.chunks_exact(4).any(|p| p[3] > 0), "something is drawn");
		assert!(svg_thumbnail(&data("look/a.png"), 96).is_none(), "a picture that is no SVG gives none");

	}

	#[test]
	fn decodes_common_formats() {
		for f in ["look/a.png", "look/a.jpg", "look/a.webp", "look/a.gif", "look/a.svg"] {
			let D = decode_full(&data(f), 4096).unwrap();
			assert!(D.frames[0].0.width > 0, "{f}");
		}
	}

	#[test]
	fn animated_gif_has_frames() {

		let D = decode_full(&data("look/anim.gif"), 4096).unwrap();
		assert_eq!(D.frames.len(), 3);
		assert_eq!(D.frames[0].1, 100);

	}

	#[test]
	fn exif_orientation_read() {

		let D = decode_full(&data("look/rot6.jpg"), 4096).unwrap();
		assert_eq!(D.orientation, 6);
		assert!(D.exif.iter().any(|(k, v)| k == "Model" && v.contains("Test Kamera")), "{:?}", D.exif);

	}

	#[test]
	fn only_the_first_cr2_strip_can_omit_the_photometric_tag() {

		let path = std::env::temp_dir().join(format!("fw-look-strip-{}.cr2", std::process::id()));
		let mut Bytes = b"II*\0\x10\0\0\0CR\x02\0\0\0\0\0".to_vec();
		for (Offset, Next) in [(1024u32, 58u32), (8192, 0)] {
			Bytes.extend(3u16.to_le_bytes());
			for (Tag, Kind, Value) in [(259u16, 3u16, 6), (273, 4, Offset), (279, 4, 4096)] {
				Bytes.extend(Tag.to_le_bytes());
				Bytes.extend(Kind.to_le_bytes());
				Bytes.extend(1u32.to_le_bytes());
				Bytes.extend(Value.to_le_bytes());
			}
			Bytes.extend(Next.to_le_bytes());
		}
		std::fs::write(&path, &Bytes).unwrap();
		let mut File = std::fs::File::open(&path).unwrap();
		let mut Header = [0; 16];
		File.read_exact(&mut Header).unwrap();
		assert_eq!(tiff_previews(&mut File, &Header).unwrap().0, [(1024, 4096)]);
		Header[8] = 0;
		assert!(tiff_previews(&mut File, &Header).unwrap().0.is_empty());
		drop(File);
		let _ = std::fs::remove_file(path);

	}

	#[test]
	fn raw_tiff_preview_prefers_the_smaller_usable_jpeg_and_uses_container_orientation() {

		use std::io::Write;
		let path = std::env::temp_dir().join(format!("fw-raw-preview-{}.dng", std::process::id()));
		let mut File = std::fs::File::create(&path).unwrap();
		File.write_all(b"II\x2a\0\x08\0\0\0").unwrap();
		for (Ifd, Next, JpegOffset, Width, Height) in [(8_u32, 128_u32, 1024_u32, 1600, 1200), (128, 0, 65_536, 1200, 800)] {
			let mut Jpeg = Vec::new();
			image::codecs::jpeg::JpegEncoder::new(&mut Jpeg)
				.encode(&vec![64; (Width * Height * 3) as usize], Width, Height, image::ExtendedColorType::Rgb8)
				.unwrap();
			File.seek(SeekFrom::Start(u64::from(Ifd))).unwrap();
			File.write_all(&3_u16.to_le_bytes()).unwrap();
			for (Tag, Kind, Value) in [(274_u16, 3_u16, 6), (513, 4, JpegOffset), (514, 4, Jpeg.len() as u32)] {
				File.write_all(&Tag.to_le_bytes()).unwrap();
				File.write_all(&Kind.to_le_bytes()).unwrap();
				File.write_all(&1_u32.to_le_bytes()).unwrap();
				File.write_all(&Value.to_le_bytes()).unwrap();
			}
			File.write_all(&Next.to_le_bytes()).unwrap();
			File.seek(SeekFrom::Start(u64::from(JpegOffset))).unwrap();
			File.write_all(&Jpeg).unwrap();
		}
		drop(File);
		let Decoded = decode_raw_preview(&path, 1024);
		assert_eq!(raw_container_orientation(&path), Some(6));
		std::fs::remove_file(path).unwrap();
		let Decoded = Decoded.unwrap();
		assert_eq!(Decoded.source, DecodedSource::EmbeddedJpeg);
		assert_eq!((Decoded.width, Decoded.height, Decoded.orientation), (800, 1200, 6));
		assert_eq!((Decoded.frames[0].0.width, Decoded.frames[0].0.height), (683, 1024));

	}

	#[test]
	fn arw_detail_needs_a_larger_jpeg_with_the_same_crop() {

		let path = std::env::temp_dir().join(format!("fw-camera-detail-{}.arw", std::process::id()));
		let mut Jpeg = Vec::new();
		image::codecs::jpeg::JpegEncoder::new(&mut Jpeg)
			.encode(&vec![64; 2400 * 1600 * 3], 2400, 1600, image::ExtendedColorType::Rgb8)
			.unwrap();
		let WritePreviews = |Images: &[&[u8]]| {
			let mut Bytes = b"II\x2a\0\x08\0\0\0".to_vec();
			let mut Offset = 8 + 30 * Images.len() as u32;
			for (I, Image) in Images.iter().enumerate() {
				Bytes.extend(2_u16.to_le_bytes());
				for (Tag, Value) in [(513_u16, Offset), (514, Image.len() as u32)] {
					Bytes.extend(Tag.to_le_bytes());
					Bytes.extend(4_u16.to_le_bytes());
					Bytes.extend(1_u32.to_le_bytes());
					Bytes.extend(Value.to_le_bytes());
				}
				let Next = if I + 1 == Images.len() { 0 } else { 8 + 30 * (I as u32 + 1) };
				Bytes.extend(Next.to_le_bytes());
				Offset += Image.len() as u32;
			}
			for Image in Images {
				Bytes.extend_from_slice(Image);
			}
			std::fs::write(&path, Bytes).unwrap();
		};
		WritePreviews(&[&Jpeg]);
		let Portrait = decode_raw_detail(&path, 2048, 6, (800, 1200));
		let Crop = camera_jpeg(&path, 2048, Some((1, (1024, 768))));
		let Small = camera_jpeg(&path, 2048, Some((1, (1600, 1067))));
		let mut Broken = Jpeg.clone();
		let Frame = Broken.windows(2).position(|B| B == [0xff, 0xc0]).unwrap();
		Broken[Frame + 12] = 3;
		let Header = image::ImageReader::with_format(Cursor::new(&Broken), image::ImageFormat::Jpeg);
		assert_eq!(Header.into_dimensions().unwrap(), (2400, 1600));
		assert!(with_image_crate(&Broken, 2048).is_err());
		let mut Landscape = Jpeg[..2].to_vec();
		Landscape.extend_from_slice(b"\xff\xe1\0\x22Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x01\0\0\0\0\0\0\0");
		Landscape.extend_from_slice(&Jpeg[2..]);
		assert_eq!(with_image_crate_oriented(&Landscape, 2048, 6, shrink_raw_preview).unwrap().orientation, 1);
		WritePreviews(&[&Landscape, &Broken]);
		let Rejected = camera_jpeg(&path, 2048, Some((6, (800, 1200))));
		WritePreviews(&[&Jpeg, &Landscape, &Broken]);
		let Recovered = camera_jpeg(&path, 2048, Some((6, (800, 1200))));
		std::fs::remove_file(path).unwrap();
		let D = Portrait.unwrap();
		assert_eq!(D.source, DecodedSource::EmbeddedJpeg);
		assert_eq!((D.width, D.height, D.orientation), (1600, 2400, 6));
		assert_eq!((D.frames[0].0.width, D.frames[0].0.height), (1365, 2048));
		assert!(Crop.is_none() && Small.is_none() && Rejected.is_none());
		let Recovered = Recovered.unwrap();
		assert_eq!((Recovered.width, Recovered.height, Recovered.orientation), (1600, 2400, 6));

	}

	#[test]
	fn dng_screen_preview_is_a_fallback_only() {

		let Fallback = raw_preview_rank(true, 720, 960).unwrap();
		assert!(raw_preview_rank(true, 1024, 768).unwrap() < Fallback);
		assert!(raw_preview_rank(false, 960, 720).is_none());
		assert!(raw_preview_rank(true, 256, 160).is_none());
		assert!(raw_preview_rank(true, 30000, 30000).is_none());

	}

	#[test]
	fn raw_detail_rotates_landscape_codec_pixels_once_for_a_portrait_preview() {

		let Pixel = |Value| [Value, Value, Value, 255];
		let Landscape = Decoded {
			source: DecodedSource::WindowsCodec,
			frames: vec![(Bgra { width: 3, height: 2, data: (0..6).flat_map(Pixel).collect() }, 0)],
			orientation: 1,
			exif: Vec::new(),
			width: 3,
			height: 2,
		};
		let Portrait = orient_raw_wic(Landscape, 8, Some((20, 30))).unwrap();
		assert_eq!((Portrait.width, Portrait.height), (2, 3));
		let Expected: Vec<_> = [2, 5, 1, 4, 0, 3].into_iter().flat_map(Pixel).collect();
		assert_eq!(Portrait.frames[0].0.data, Expected);
		let AlreadyOriented = orient_raw_wic(Portrait, 8, Some((20, 30))).unwrap();
		assert_eq!((AlreadyOriented.width, AlreadyOriented.height), (2, 3));
		assert_eq!(AlreadyOriented.frames[0].0.data, Expected);

	}

	#[test]
	fn invalid_raws_do_not_return_extension_icons_as_pictures() {

		let mut OutsideFile = b"II\x2a\0\x08\0\0\0\x02\0".to_vec();
		for Tag in [513_u16, 514] {
			OutsideFile.extend(Tag.to_le_bytes());
			OutsideFile.extend(4_u16.to_le_bytes());
			OutsideFile.extend(1_u32.to_le_bytes());
			OutsideFile.extend(4096_u32.to_le_bytes());
		}
		OutsideFile.extend(0_u32.to_le_bytes());
		let Cases: &[&[u8]] = &[b"", b"II\x2a\0\x08\0\0\0\x02\0", &OutsideFile];
		for (Index, Bytes) in Cases.iter().enumerate() {
			let path = std::env::temp_dir().join(format!("fw-invalid-raw-{}-{Index}.dng", std::process::id()));
			std::fs::write(&path, Bytes).unwrap();
			let Preview = decode_raw_preview(&path, 2560);
			let Picture = decode_picture(&path, 8192);
			let Detail = decode_raw_detail(&path, 8192, 1, (1, 1));
			std::fs::remove_file(&path).unwrap();
			assert!(Preview.is_none());
			assert!(Picture.is_err());
			assert!(Detail.is_err());
		}

	}

	#[test]
	fn directlook_converts_a_linear_jpeg_but_keeps_the_converter_samples() {

		use image::ImageEncoder;
		let Png = png::Decoder::new(Cursor::new(include_bytes!("../../tests/data/linear16.png"))).read_info().unwrap();
		let mut Bytes = Vec::new();
		let mut Encoder = image::codecs::jpeg::JpegEncoder::new(&mut Bytes);
		Encoder.set_icc_profile(Png.info().icc_profile.as_ref().unwrap().to_vec()).unwrap();
		Encoder.write_image(&[128; 16 * 8 * 3], 16, 8, image::ExtendedColorType::Rgb8).unwrap();

		let Preview = with_image_crate(&Bytes, 8).unwrap();
		let Frame = &Preview.frames[0].0;
		assert_eq!((Preview.width, Preview.height, Frame.width, Frame.height), (16, 8, 8, 4));
		assert!(Frame.data[2].abs_diff(188) <= 2);
		assert_eq!(Frame.data[3], 255);
		let Original = with_image_crate_oriented(&Bytes, u32::MAX, 1, shrink).unwrap();
		assert!(Original.frames[0].0.data[2].abs_diff(128) <= 1);
		let Embedded = raw_embedded_jpeg(&Bytes, 8, 6, true).unwrap();
		assert_eq!((Embedded.frames[0].0.width, Embedded.frames[0].0.height), (4, 8));
		assert!(Embedded.frames[0].0.data[2].abs_diff(188) <= 2);
		let Unconverted = raw_embedded_jpeg(&Bytes, 8, 6, false).unwrap();
		assert!(Unconverted.frames[0].0.data[2].abs_diff(128) <= 1);

	}

	#[test]
	fn raw_scan_recovers_from_a_broken_larger_jpeg_and_keeps_orientation() {

		let mut Broken = Vec::new();
		image::codecs::jpeg::JpegEncoder::new(&mut Broken).encode(&[90; 96 * 72], 96, 72, image::ExtendedColorType::L8).unwrap();
		let mut Marker = 2;
		while Broken[Marker + 1] != 0xda {
			let Len = usize::from(u16::from_be_bytes([Broken[Marker + 2], Broken[Marker + 3]]));
			if Broken[Marker + 1] == 0xc4 {
				Broken.drain(Marker..Marker + 2 + Len);
			} else {
				Marker += 2 + Len;
			}
		}
		let Header = image::ImageReader::with_format(Cursor::new(&Broken), image::ImageFormat::Jpeg);
		assert_eq!(Header.into_dimensions().unwrap(), (96, 72));
		assert!(with_image_crate(&Broken, 8192).is_err());
		let Intact = std::fs::read(data("look/a.jpg")).unwrap();
		let Original = with_image_crate(&Intact, 8192).unwrap();
		Broken.extend(Intact);

		let Decoded = raw_embedded_jpeg(&Broken, 8192, 6, true).unwrap();
		assert_eq!(Decoded.source, DecodedSource::EmbeddedJpeg);
		assert_eq!((Decoded.width, Decoded.height, Decoded.orientation), (Original.height, Original.width, 6));

	}

	#[test]
	fn large_images_are_scaled_down() {

		let D = decode_full(&data("look/a.png"), 32).unwrap();
		assert_eq!((D.frames[0].0.width, D.frames[0].0.height), (32, 24));
		assert_eq!((D.width, D.height), (64, 48));

	}

	#[test]
	fn shrink_resizes_tall_rgba_image_and_preserves_alpha() {

		let mut Img = RgbaImage::new(16, 100);
		for Y in 0..50 {
			for X in 0..16 {
				Img.put_pixel(X, Y, image::Rgba([220, 20, 30, 255]));
			}
		}
		let Out = shrink(Img, 50);
		assert_eq!(Out.dimensions(), (8, 50));
		assert_eq!(*Out.get_pixel(4, 5), image::Rgba([220, 20, 30, 255]));
		assert_eq!(Out.get_pixel(4, 45).0[3], 0);

	}

	#[test]
	fn raw_thumbnail_fits_rows_before_columns() {

		let Img = RgbaImage::from_fn(4, 4, |X, Y| {
			let Red = if (Y < 3 && X == 3) || (Y == 3 && X == 0) { 255 } else { 0 };
			image::Rgba([Red, 0, 0, 255])
		});
		let Small = raw_jpeg_within(Img, 2);
		let Reds: Vec<_> = Small.data.chunks_exact(4).map(|P| P[2]).collect();
		assert_eq!(Reds, [0, 121, 54, 63]);

	}

	#[test]
	fn raw_thumbnail_preserves_opaque_colour_and_orientation() {

		let Img = RgbaImage::from_pixel(17, 31, image::Rgba([200, 100, 40, 255]));
		let Small = raw_jpeg_within(Img, 13);
		assert_eq!((Small.width, Small.height), (7, 13));
		assert!(Small.data.chunks_exact(4).all(|pixel| pixel == [40, 100, 200, 255]));

	}

	#[test]
	fn header_dimensions() {

		assert_eq!(dimensions(&data("look/a.png")), Some((64, 48)));
		assert_eq!(dimensions(&data("look/rot6.jpg")), Some((40, 60)));
		assert_eq!(dimensions(&data("look/a.svg")), Some((80, 60)));

	}

	#[test]
	fn pixels_are_bgra() {

		let D = decode_full(&data("look/a.png"), 4096).unwrap();
		let f = &D.frames[0].0;
		let I = ((2 * f.width + 60) * 4) as usize;
		assert_eq!(&f.data[I..I + 4], &[30, 30, 200, 255]);

	}
	#[test]
	fn a_thumbnail_takes_one_frame_of_an_animation_and_the_preview_takes_them_all() {

		use image::codecs::gif::GifEncoder;
		let mut Gif = Vec::new();
		{
			let mut Enc = GifEncoder::new(&mut Gif);
			for I in 0..6u8 {
				let Frame = image::Frame::new(RgbaImage::from_pixel(16, 12, image::Rgba([I * 40, 10, 10, 255])));
				Enc.encode_frame(Frame).unwrap();
			}
		}
		let All = with_image_crate_frames(&Gif, 64, 1, shrink, true, false).unwrap();
		assert_eq!(All.frames.len(), 6);
		let One = with_image_crate_frames(&Gif, 64, 1, shrink, false, false).unwrap();
		assert_eq!(One.frames.len(), 1);
		assert_eq!((One.width, One.height), (16, 12));
		let Dir = std::env::temp_dir().join(format!("fw-own-thumb-anim-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("animation.png");
		std::fs::write(&File, &Gif).unwrap();
		let B = own_picture_thumbnail(&File, 64).expect("the first frame");
		assert_eq!((B.width, B.height), (16, 12));
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

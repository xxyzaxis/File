mod colour;

use std::path::Path;

use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Imaging::{
	IWICBitmapFrameDecode, IWICColorContext, WICColorContextProfile,
	CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
	WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICBitmapTransformFlipHorizontal, WICBitmapTransformFlipVertical,
	WICBitmapTransformOptions, WICBitmapTransformRotate0, WICBitmapTransformRotate180, WICBitmapTransformRotate270,
	WICBitmapTransformRotate90, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{Interface, PCWSTR, w};

use crate::shell::ensure_com;
use crate::thumbs::Bgra;
use crate::wide::wide;

pub fn handles(path: &Path) -> bool {

	let Ext = path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
	matches!(Ext.as_str(), "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "bmp" | "dib" | "gif" | "tif" | "tiff" | "webp")

}

fn upright(Orientation: u16) -> WICBitmapTransformOptions {
	match Orientation {
		2 => WICBitmapTransformFlipHorizontal,
		3 => WICBitmapTransformRotate180,
		4 => WICBitmapTransformFlipVertical,
		5 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
		6 => WICBitmapTransformRotate90,
		7 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
		8 => WICBitmapTransformRotate270,
		_ => WICBitmapTransformRotate0,
	}
}

fn fitted(W: u32, H: u32, Size: u32) -> (u32, u32) {

	let Long = W.max(H);
	if Long <= Size || Long == 0 {
		return (W.max(1), H.max(1));
	}
	let S = f64::from(Size) / f64::from(Long);
	(((f64::from(W) * S).round() as u32).max(1), ((f64::from(H) * S).round() as u32).max(1))

}

fn webp_profile(path: &Path) -> Option<Vec<u8>> {

	use std::io::Read;
	let mut File = std::fs::File::open(path).ok()?;
	let mut Header = [0; 38];
	File.read_exact(&mut Header).ok()?;
	if &Header[..4] != b"RIFF" || &Header[8..16] != b"WEBPVP8X" || Header[16..20] != 10u32.to_le_bytes()
		|| Header[20] & 0x20 == 0 || &Header[30..34] != b"ICCP"
	{
		return None;
	}
	let Len = u32::from_le_bytes(Header[34..38].try_into().ok()?);
	if !(128..=4 << 20).contains(&Len) || Len + 30 > u32::from_le_bytes(Header[4..8].try_into().ok()?) {
		return None;
	}
	let mut Bytes = vec![0; Len as usize];
	File.read_exact(&mut Bytes).ok()?;
	Some(Bytes)

}

fn embedded_profile(Factory: &IWICImagingFactory, Frame: &IWICBitmapFrameDecode) -> windows::core::Result<Option<IWICColorContext>> {
	unsafe {
		let mut Count = 0;
		Frame.GetColorContexts(&mut [], &mut Count)?;
		if !(1..=8).contains(&Count) {
			return Ok(None);
		}
		let mut Contexts = Vec::new();
		for _ in 0..Count {
			Contexts.push(Some(Factory.CreateColorContext()?));
		}
		Frame.GetColorContexts(&mut Contexts, &mut Count)?;

		let mut Exif = None;
		for Context in Contexts.into_iter().take(Count as usize).flatten() {
			if Context.GetType() == Ok(WICColorContextProfile) {
				return Ok(Some(Context));
			}
			if Context.GetType() == Ok(windows::Win32::Graphics::Imaging::WICColorContextExifColorSpace)
				&& Context.GetExifColorSpace() == Ok(1)
			{
				Exif = Some(Context);
			}
		}
		Ok(Exif)
	}
}

fn already_srgb(Profile: &IWICColorContext) -> bool {

	use sha2::{Digest, Sha256};
	unsafe {
		if Profile.GetType() == Ok(windows::Win32::Graphics::Imaging::WICColorContextExifColorSpace) {
			return Profile.GetExifColorSpace() == Ok(1);
		}
		let mut Bytes = [0; 3144];
		let mut Len = 0;
		Profile.GetProfileBytes(&mut Bytes, &mut Len).is_ok() && Len as usize == Bytes.len()
			&& format!("{:x}", Sha256::digest(Bytes)) == "2b3aa1645779a9e634744faf9b01e9102b0c9b88fd6deced7934df86b949af7e"
	}

}

fn document_profile(Factory: &IWICImagingFactory, Frame: &IWICBitmapFrameDecode, path: &Path) -> Option<IWICColorContext> {

	let Embedded = embedded_profile(Factory, Frame).ok().flatten();
	if Embedded.as_ref().is_some_and(|C| unsafe { C.GetType() == Ok(WICColorContextProfile) }) {
		return Embedded;
	}
	(|| unsafe {
		if !path.extension()?.eq_ignore_ascii_case("webp") {
			return None;
		}
		let Profile = Factory.CreateColorContext().ok()?;
		Profile.InitializeFromMemory(&webp_profile(path)?).ok()?;
		Some(Profile)
	})().or(Embedded)

}

pub fn source_colour(path: &Path) -> Option<String> {

	use std::io::Read;
	let Ext = path.extension()?.to_str()?.to_ascii_lowercase();
	if matches!(Ext.as_str(), "avif" | "heif" | "heic") {
		let mut Header = Vec::new();
		std::fs::File::open(path).ok()?.take(256 << 10).read_to_end(&mut Header).ok()?;
		return colour::primary_colour(&Header);
	}
	if !handles(path) && Ext != "jxl" {
		return None;
	}
	ensure_com();
	let Name = wide(path);
	unsafe {
		let Factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
		let Decoder = Factory.CreateDecoderFromFilename(PCWSTR(Name.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
		let Frame = Decoder.GetFrame(0).ok()?;
		let Profile = document_profile(&Factory, &Frame, path)?;
		if Profile.GetType().ok()? == windows::Win32::Graphics::Imaging::WICColorContextExifColorSpace {
			return (Profile.GetExifColorSpace().ok()? == 1).then(|| "sRGB (EXIF)".to_owned());
		}
		let mut Len = 0;
		if let Err(Failure) = Profile.GetProfileBytes(&mut [], &mut Len)
			&& Failure.code() != windows::Win32::Foundation::WINCODEC_ERR_INSUFFICIENTBUFFER
		{
			return None;
		}
		if !(132..=4 << 20).contains(&Len) {
			return None;
		}
		let mut Bytes = vec![0; Len as usize];
		Profile.GetProfileBytes(&mut Bytes, &mut Len).ok()?;
		colour::icc_name(Bytes.get(..Len as usize)?)
	}

}

pub(crate) fn profile_to_srgb(Bytes: &[u8], Width: u32, Height: u32, Rgb: &[u8], Bits: u16) -> Option<Vec<u8>> {

	use windows::Win32::Graphics::Imaging::{GUID_WICPixelFormat24bppRGB, GUID_WICPixelFormat48bppRGB};
	let Format = match Bits {
		8 => GUID_WICPixelFormat24bppRGB,
		16 => GUID_WICPixelFormat48bppRGB,
		_ => return None,
	};
	let Stride = Width.checked_mul(3 * u32::from(Bits / 8))?;
	if !(128..=4 << 20).contains(&Bytes.len()) || &Bytes[16..20] != b"RGB "
		|| Rgb.is_empty() || Stride.checked_mul(Height)? as usize != Rgb.len()
	{
		return None;
	}
	ensure_com();
	unsafe {
		let Factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
		let Profile = Factory.CreateColorContext().ok()?;
		Profile.InitializeFromMemory(Bytes).ok()?;
		let Bitmap = Factory.CreateBitmapFromMemory(Width, Height, &Format, Stride, Rgb).ok()?;
		let Src = Bitmap.cast().ok()?;
		let wide = || -> Option<Bgra> {
			use windows::Win32::Graphics::Imaging::GUID_WICPixelFormat64bppRGBA;
			let Converted = srgb_source(&Factory, &Profile, &Src, &GUID_WICPixelFormat64bppRGBA)?;
			let Conv = Factory.CreateFormatConverter().ok()?;
			Conv.Initialize(&Converted, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
			copy_bgra(&Conv.cast().ok()?, Width, Height)
		};
		let mut Data = (if Bits == 16 { wide() } else { None })
			.or_else(|| transform_to_srgb(&Factory, &Profile, &Src, Width, Height))?.data;
		for Pixel in Data.chunks_exact_mut(4) {
			Pixel.swap(0, 2);
		}
		Some(Data)
	}

}

fn transform_to_srgb(Factory: &IWICImagingFactory, Profile: &IWICColorContext,
	Src: &IWICBitmapSource, Width: u32, Height: u32) -> Option<Bgra> {

	let Source = srgb_source(Factory, Profile, Src, &GUID_WICPixelFormat32bppBGRA)?;
	copy_bgra(&Source, Width, Height)

}

fn srgb_source(Factory: &IWICImagingFactory, Profile: &IWICColorContext, Src: &IWICBitmapSource, Output: &windows::core::GUID) -> Option<IWICBitmapSource> {
	unsafe {
		let Srgb = Factory.CreateColorContext().ok()?;
		Srgb.InitializeFromExifColorSpace(1).ok()?;
		use windows::Win32::Graphics::Imaging::{GUID_WICPixelFormat128bppPRGBAFloat, GUID_WICPixelFormat48bppRGB, GUID_WICPixelFormat64bppRGBA};
		let Straight;
		let Format = Src.GetPixelFormat().ok()?;
		let Src = if Format == GUID_WICPixelFormat128bppPRGBAFloat || Format == GUID_WICPixelFormat48bppRGB {
			let Converter = Factory.CreateFormatConverter().ok()?;
			Converter.Initialize(Src, &GUID_WICPixelFormat64bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
			Straight = Converter.cast::<IWICBitmapSource>().ok()?;
			&Straight
		} else {
			Src
		};
		let Transform = Factory.CreateColorTransformer().ok()?;
		Transform.Initialize(Src, Profile, &Srgb, Output).ok()?;
		Transform.cast().ok()
	}
}

fn photo_preview(Factory: &IWICImagingFactory, Profile: &IWICColorContext, Source: &IWICBitmapSource,
	(W, H): (u32, u32), (Tw, Th): (u32, u32), Orientation: u16) -> Option<Bgra> {

	use windows::Win32::Graphics::Imaging::GUID_WICPixelFormat128bppPRGBAFloat;
	unsafe {
		let Scale = |Src: &IWICBitmapSource, (X, Y): (u32, u32)| -> Option<IWICBitmapSource> {
			let Scaler = Factory.CreateBitmapScaler().ok()?;
			Scaler.Initialize(Src, X, Y, WICBitmapInterpolationModeFant).ok()?;
			Scaler.cast().ok()
		};
		let Convert = |Src: &IWICBitmapSource, Format: &windows::core::GUID| -> Option<IWICBitmapSource> {
			let Conv = Factory.CreateFormatConverter().ok()?;
			Conv.Initialize(Src, Format, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
			Conv.cast().ok()
		};
		let mut Src = Source.clone();
		if W.max(H) > 4096 {
			Src = Scale(&Src, fitted(W, H, 4096))?;
		}
		Src = srgb_source(Factory, Profile, &Src, &GUID_WICPixelFormat32bppBGRA)?;
		Src = Convert(&Src, &GUID_WICPixelFormat128bppPRGBAFloat)?;
		Src = Scale(&Src, fitted(W, H, 2048))?;
		Src = Convert(&Src, &GUID_WICPixelFormat32bppBGRA)?;
		if Tw.max(Th) < 2048 {
			let Fit = Factory.CreateBitmapScaler().ok()?;
			Fit.Initialize(&Src, Tw, Th, windows::Win32::Graphics::Imaging::WICBitmapInterpolationModeHighQualityCubic).ok()?;
			Src = Fit.cast().ok()?;
		}
		if Orientation != 1 {
			let Rotator = Factory.CreateBitmapFlipRotator().ok()?;
			Rotator.Initialize(&Src, upright(Orientation)).ok()?;
			Src = Rotator.cast().ok()?;
		}
		let Out = Convert(&Src, &GUID_WICPixelFormat32bppBGRA)?;
		let (Width, Height) = if Orientation >= 5 { (Th, Tw) } else { (Tw, Th) };
		copy_bgra(&Out, Width, Height)
	}

}

fn copy_bgra(Src: &IWICBitmapSource, Width: u32, Height: u32) -> Option<Bgra> {
	unsafe {
		let Stride = Width.checked_mul(4)?;
		let mut Data = vec![0; Stride.checked_mul(Height)? as usize];
		Src.CopyPixels(std::ptr::null(), Stride, &mut Data).ok()?;
		Some(Bgra { width: Width, height: Height, data: Data })
	}
}

pub fn decode(path: &Path, Size: u32) -> anyhow::Result<Bgra> {

	ensure_com();
	let Name = wide(path);
	unsafe {
		let Factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
		let Decoder = Factory.CreateDecoderFromFilename(PCWSTR(Name.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
		let Frame = Decoder.GetFrame(0)?;
		let (mut Fw, mut Fh) = (0u32, 0u32);
		Frame.GetSize(&mut Fw, &mut Fh)?;
		anyhow::ensure!(Fw > 0 && Fh > 0, "empty picture");
		let Orientation = Frame
			.GetMetadataQueryReader()
			.ok()
			.and_then(|R| {
				let mut V = PROPVARIANT::default();
				R.GetMetadataByName(w!("System.Photo.Orientation"), &mut V).ok()?;
				u16::try_from(&V).ok()
			})
			.filter(|O| (1..=8).contains(O))
			.unwrap_or(1);
		let (Dw, Dh) = if Orientation >= 5 { (Fh, Fw) } else { (Fw, Fh) };
		let (Sw, Sh) = fitted(Dw, Dh, Size);
		let (Tw, Th) = if Orientation >= 5 { (Sh, Sw) } else { (Sw, Sh) };
		let mut Src: IWICBitmapSource = Frame.cast()?;
		let Profile = document_profile(&Factory, &Frame, path);
		let Srgb = Profile.as_ref().is_some_and(already_srgb);
		let Profile = Profile.filter(|_| !Srgb);
		if Fw.max(Fh) > 2048 && Size <= 2048
			&& let Some(Profile) = &Profile
			&& let Some(Picture) = photo_preview(&Factory, Profile, &Src, (Fw, Fh), (Tw, Th), Orientation)
		{
			return Ok(Picture);
		}
		if (Tw, Th) != (Fw, Fh) {
			let Fine = || -> Option<IWICBitmapSource> {
				use windows::Win32::Graphics::Imaging::{GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat24bppRGB};
				let Format = Src.GetPixelFormat().ok()?;
				if !Srgb || (Format != GUID_WICPixelFormat24bppBGR && Format != GUID_WICPixelFormat24bppRGB)
					|| Fw.max(Fh) > 16384 || u64::from(Fw) * u64::from(Fh) > 52_000_000 {
					return None;
				}
				let Rgb = Factory.CreateFormatConverter().ok()?;
				Rgb.Initialize(&Src, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
				let Fit = Factory.CreateBitmapScaler().ok()?;
				Fit.Initialize(&Rgb, Tw, Th, windows::Win32::Graphics::Imaging::WICBitmapInterpolationModeHighQualityCubic).ok()?;
				Fit.cast().ok()
			};
			Src = if let Some(fitted) = Fine() {
				fitted
			} else {
				let Scaler = Factory.CreateBitmapScaler()?;
				Scaler.Initialize(&Src, Tw, Th, WICBitmapInterpolationModeFant)?;
				Scaler.cast()?
			};
		}
		if Orientation != 1 {
			let Rotator = Factory.CreateBitmapFlipRotator()?;
			Rotator.Initialize(&Src, upright(Orientation))?;
			Src = Rotator.cast()?;
		}
		if let Some(Picture) = Profile.and_then(|P| transform_to_srgb(&Factory, &P, &Src, Sw, Sh)) {
			return Ok(Picture);
		}
		let Conv = Factory.CreateFormatConverter()?;
		Conv.Initialize(&Src, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
		let Stride = Sw * 4;
		let mut Data = vec![0u8; Stride as usize * Sh as usize];
		Conv.CopyPixels(std::ptr::null(), Stride, &mut Data)?;
		Ok(Bgra { width: Sw, height: Sh, data: Data })
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn corner_jpeg(path: &Path, W: u32, H: u32, O: u16) {

		use image::codecs::jpeg::JpegEncoder;
		let Img = image::RgbImage::from_fn(W, H, |X, Y| {
			let (Left, Top) = (X < W / 2, Y < H / 2);
			match (Left, Top) {
				(true, true) => image::Rgb([230, 20, 20]),
				(false, true) => image::Rgb([20, 230, 20]),
				(true, false) => image::Rgb([20, 20, 230]),
				(false, false) => image::Rgb([230, 230, 20]),
			}
		});
		let mut Jpg = Vec::new();
		JpegEncoder::new_with_quality(&mut Jpg, 95).encode_image(&Img).unwrap();
		if O != 0 {
			let mut Seg = b"Exif\0\0MM\0\x2a\0\0\0\x08".to_vec();
			Seg.extend_from_slice(&[0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, (O >> 8) as u8, O as u8, 0, 0, 0, 0, 0, 0]);
			let mut Out = vec![0xFF, 0xD8, 0xFF, 0xE1];
			Out.extend_from_slice(&((Seg.len() + 2) as u16).to_be_bytes());
			Out.extend_from_slice(&Seg);
			Out.extend_from_slice(&Jpg[2..]);
			Jpg = Out;
		}
		std::fs::write(path, Jpg).unwrap();

	}

	fn at(B: &Bgra, X: u32, Y: u32) -> (u8, u8, u8) {

		let I = ((Y * B.width + X) * 4) as usize;
		(B.data[I + 2], B.data[I + 1], B.data[I])

	}

	#[test]
	fn every_orientation_comes_out_as_quick_look_has_it() {

		let Dir = std::env::temp_dir().join(format!("fw-pane-pic-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		for O in 1..=8u16 {
			let P = Dir.join(format!("o{O}.jpg"));
			corner_jpeg(&P, 96, 64, O);
			let Ours = decode(&P, 1000).unwrap();
			let Theirs = crate::look::decode::decode_full(&P, 1000).unwrap().frames.remove(0).0;
			assert_eq!((Ours.width, Ours.height), (Theirs.width, Theirs.height), "orientation {O}: size");
			assert_eq!((Ours.width, Ours.height), if O >= 5 { (64, 96) } else { (96, 64) }, "orientation {O}: sides");
			if O == 3 {
				assert!(at(&Ours, 5, 5).0 > 200 && at(&Ours, 5, 5).1 > 200, "turned round: the yellow corner is at the top left");
			}
			let (W, H) = (Ours.width, Ours.height);
			for (X, Y) in [(5, 5), (W - 6, 5), (5, H - 6), (W - 6, H - 6)] {
				let (a, B) = (at(&Ours, X, Y), at(&Theirs, X, Y));
				let Close = |P: u8, Q: u8| P.abs_diff(Q) < 40;
				assert!(Close(a.0, B.0) && Close(a.1, B.1) && Close(a.2, B.2), "orientation {O} at ({X},{Y}): ours {a:?}, Quick Look {B:?}");
			}
		}
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn long_side_is_the_size_asked_and_small_ones_are_not_enlarged() {

		let Dir = std::env::temp_dir().join(format!("fw-pane-pic-size-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Big = Dir.join("big.jpg");
		corner_jpeg(&Big, 640, 360, 0);
		let B = decode(&Big, 160).unwrap();
		assert_eq!((B.width, B.height), (160, 90));
		let Small = Dir.join("small.jpg");
		corner_jpeg(&Small, 64, 48, 0);
		let S = decode(&Small, 384).unwrap();
		assert_eq!((S.width, S.height), (64, 48));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn png_alpha_is_straight() {

		let Dir = std::env::temp_dir().join(format!("fw-pane-pic-png-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join("a.png");
		image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 100, 50, 128])).save(&P).unwrap();
		let B = decode(&P, 64).unwrap();
		let I = 0usize;
		assert_eq!((B.data[I + 2], B.data[I + 1], B.data[I], B.data[I + 3]), (200, 100, 50, 128));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn what_wic_cannot_read_is_an_error_and_the_list_of_formats_is_short() {

		let Dir = std::env::temp_dir().join(format!("fw-pane-pic-bad-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join("not-a-picture.jpg");
		std::fs::write(&P, b"this is text").unwrap();
		assert!(decode(&P, 64).is_err());
		assert!(handles(Path::new("a.JPG")) && handles(Path::new("a.png")));
		assert!(!handles(Path::new("a.mp4")) && !handles(Path::new("a.pdf")) && !handles(Path::new("a.heic")) && !handles(Path::new("noext")));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_large_linear_photo_keeps_highlight_energy() {

		use image::ImageEncoder;
		let Png = png::Decoder::new(std::io::Cursor::new(include_bytes!("../tests/data/linear16.png"))).read_info().unwrap();
		let path = std::env::temp_dir().join(format!("fw-stripes-{}.png", std::process::id()));
		{
			let mut Enc = image::codecs::png::PngEncoder::new(std::fs::File::create(&path).unwrap());
			Enc.set_icc_profile(Png.info().icc_profile.as_ref().unwrap().to_vec()).unwrap();
			let Data = [0, 0, 0, 255, 255, 255].repeat(2048 * 4);
			Enc.write_image(&Data, 4096, 4, image::ExtendedColorType::Rgb8).unwrap();
		}
		let B = decode(&path, 1024).unwrap();
		let _ = std::fs::remove_file(path);
		assert_eq!((B.width, B.height), (1024, 1));
		assert!(at(&B, 512, 0).0.abs_diff(188) <= 2);

	}

	#[test]
	fn reads_the_profile_name_through_wic() {

		let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/linear16.png");
		let Png = png::Decoder::new(std::io::Cursor::new(include_bytes!("../tests/data/linear16.png"))).read_info().unwrap();
		let Expected = colour::icc_name(Png.info().icc_profile.as_ref().unwrap()).unwrap();
		assert_eq!(source_colour(&path), Some(Expected));

	}

	#[test]
	fn exif_srgb_is_an_identity_but_uncalibrated_is_not() {

		ensure_com();
		unsafe {
			let Factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
			for Space in [1, 65535] {
				let Context = Factory.CreateColorContext().unwrap();
				Context.InitializeFromExifColorSpace(Space).unwrap();
				assert_eq!(already_srgb(&Context), Space == 1);
			}
		}

	}

	#[test]
	fn linear_rgb_is_converted_to_srgb_without_changing_alpha() {

		let path = std::env::temp_dir().join(format!("fw-linear-{}.png", std::process::id()));
		std::fs::write(&path, include_bytes!("../tests/data/linear16.png")).unwrap();
		for Size in [8, 4] {
			let B = decode(&path, Size).unwrap();
			assert_eq!((B.width, B.height), (Size, Size));
			let (R, G, BChannel) = at(&B, 0, 0);
			assert!(R.abs_diff(188) <= 2 && G.abs_diff(137) <= 2 && BChannel.abs_diff(99) <= 2, "{R} {G} {BChannel}");
			assert!(B.data[3].abs_diff(128) <= 1);
		}
		let _ = std::fs::remove_file(path);

	}

	#[test]
	fn webp_profile_is_bounded_and_must_be_complete() {

		let path = std::env::temp_dir().join(format!("fw-icc-{}.webp", std::process::id()));
		let mut Bytes = b"RIFF\x9e\0\0\0WEBPVP8X\x0a\0\0\0\x20\0\0\0\0\0\0\0\0\0ICCP\x80\0\0\0".to_vec();
		std::fs::write(&path, &Bytes).unwrap();
		assert!(webp_profile(&path).is_none());
		Bytes.extend([7; 128]);
		std::fs::write(&path, &Bytes).unwrap();
		assert_eq!(webp_profile(&path).unwrap(), [7; 128]);
		Bytes[34..38].copy_from_slice(&u32::MAX.to_le_bytes());
		std::fs::write(&path, &Bytes).unwrap();
		assert!(webp_profile(&path).is_none());
		let _ = std::fs::remove_file(path);

	}

	#[test]
	fn fitting() {

		assert_eq!(fitted(1920, 1080, 384), (384, 216));
		assert_eq!(fitted(1080, 1920, 384), (216, 384));
		assert_eq!(fitted(100, 50, 384), (100, 50));
		assert_eq!(fitted(8000, 1, 384), (384, 1));

	}
}

use std::io::{BufReader, Cursor};
use std::path::Path;

use anyhow::{Context, ensure};
use image::{ColorType, ExtendedColorType, ImageDecoder, ImageEncoder};

use crate::{PictureFormat, PictureOptions, fitted};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Metadata {
	#[default]
	Remove,
	KeepWithoutLocation,
	Keep,
}

pub struct Frame {
	pub width: u32,
	pub height: u32,
	pub rgba: Vec<u8>,
	pub delay_ms: u32,
}

pub fn holds_animation(Format: PictureFormat) -> bool {
	matches!(Format, PictureFormat::Gif | PictureFormat::Png | PictureFormat::Webp)
}

pub(crate) fn avif(W: u32, H: u32, Pixels: &[u8], Color: ExtendedColorType, Quality: u8) -> anyhow::Result<Vec<u8>> {

	let mut Out = Vec::new();
	image::codecs::avif::AvifEncoder::new_with_speed_quality(&mut Out, 6, Quality.clamp(1, 100)).with_num_threads(Some(2)).write_image(Pixels, W, H, Color)?;
	Ok(Out)

}

pub(crate) fn webp_lossy(W: u32, H: u32, Rgba: &[u8], Solid: bool, Quality: u8, Exif: Option<&[u8]>) -> anyhow::Result<Vec<u8>> {

	let mut Enc = webp_lossy::Encoder::new(webp_lossy::Config::new(f32::from(Quality.clamp(1, 99))));
	if let Some(X) = Exif {
		Enc.set_exif(X.to_vec());
	}
	let Bytes = if Solid { Enc.encode_rgb(W, H, &crate::rgb_of(Rgba)) } else { Enc.encode_rgba(W, H, Rgba) };
	Bytes.map_err(|E| anyhow::anyhow!("WebP: {E:?}"))

}

fn ico_sizes(Long: u32, Cap: Option<u32>) -> Vec<u32> {

	let Limit = Cap.unwrap_or(256).clamp(1, 256);
	let mut Sizes: Vec<u32> = [16, 24, 32, 48, 64, 128, 256].into_iter().filter(|S| *S <= Limit && *S <= Long).collect();
	let Own = Long.clamp(1, Limit);
	if !Sizes.contains(&Own) {
		Sizes.push(Own);
		Sizes.sort_unstable();
	}
	Sizes

}

pub(crate) fn ico(W: u32, H: u32, Rgba: &[u8], Cap: Option<u32>) -> anyhow::Result<Vec<u8>> {

	use image::codecs::ico::{IcoEncoder, IcoFrame};
	let Src = image::RgbaImage::from_raw(W, H, Rgba.to_vec()).context("the picture's data does not fit its size")?;
	let mut Frames = Vec::new();
	for S in ico_sizes(W.max(H), Cap) {
		let (Fw, Fh) = fitted(W, H, S);
		let Small = if (Fw, Fh) == (W, H) { Src.clone() } else { image::imageops::resize(&Src, Fw, Fh, image::imageops::FilterType::Lanczos3) };
		let mut Canvas = image::RgbaImage::new(S, S);
		image::imageops::replace(&mut Canvas, &Small, i64::from((S - Fw) / 2), i64::from((S - Fh) / 2));
		Frames.push(IcoFrame::as_png(Canvas.as_raw(), S, S, ExtendedColorType::Rgba8)?);
	}
	let mut Out = Vec::new();
	IcoEncoder::new(&mut Out).encode_images(&Frames)?;
	Ok(Out)

}

fn fit_frames(Frames: &[Frame], Max: Option<u32>) -> anyhow::Result<(u32, u32, Vec<Frame>)> {

	let First = Frames.first().context("the animation has no frame")?;
	let (W, H) = (First.width, First.height);
	let (Nw, Nh) = Max.map_or((W, H), |M| fitted(W, H, M.max(1)));
	let mut Out = Vec::with_capacity(Frames.len());
	for F in Frames {
		ensure!((F.width, F.height) == (W, H), "the frames of the animation differ in size");
		ensure!(F.rgba.len() as u64 == u64::from(W) * u64::from(H) * 4, "a frame's data does not fit its size");
		let Rgba = if (Nw, Nh) == (W, H) {
			F.rgba.clone()
		} else {
			let Img = image::RgbaImage::from_raw(W, H, F.rgba.clone()).context("a frame's data does not fit its size")?;
			image::imageops::resize(&Img, Nw, Nh, image::imageops::FilterType::CatmullRom).into_raw()
		};
		Out.push(Frame { width: Nw, height: Nh, rgba: Rgba, delay_ms: F.delay_ms });
	}
	Ok((Nw, Nh, Out))

}

pub fn encode_animation(Frames: &[Frame], Format: PictureFormat, Options: &PictureOptions) -> anyhow::Result<Vec<u8>> {

	ensure!(holds_animation(Format), "{} holds no animation", Format.label());
	let Limit = match (Options.max_side, Format.max_side()) {
		(Some(A), Some(B)) => Some(A.min(B)),
		(A, B) => A.or(B),
	};
	let (W, H, Frames) = fit_frames(Frames, Limit)?;
	let mut Out = Vec::new();
	match Format {
		PictureFormat::Gif => {
			{
				let mut Enc = image::codecs::gif::GifEncoder::new_with_speed(&mut Out, 10);
				Enc.set_repeat(image::codecs::gif::Repeat::Infinite)?;
				for F in Frames {
					let Img = image::RgbaImage::from_raw(W, H, F.rgba).context("a frame's data does not fit its size")?;
					let Delay = image::Delay::from_numer_denom_ms(F.delay_ms.max(20), 1);
					Enc.encode_frame(image::Frame::from_parts(Img, 0, 0, Delay))?;
				}
			}
		}
		PictureFormat::Png => {
			let mut Enc = png::Encoder::new(&mut Out, W, H);
			Enc.set_color(png::ColorType::Rgba);
			Enc.set_depth(png::BitDepth::Eight);
			Enc.set_animated(Frames.len() as u32, 0)?;
			let mut Writer = Enc.write_header()?;
			for F in &Frames {
				Writer.set_frame_delay(F.delay_ms.clamp(1, 65_535) as u16, 1000)?;
				Writer.write_image_data(&F.rgba)?;
			}
			Writer.finish()?;
		}
		PictureFormat::Webp => {
			let Quality = Options.quality.clamp(1, 100);
			let mut Config = webp_lossy::AnimationConfig::default();
			Config.frames = if Quality >= 100 { webp_lossy::FrameKind::Lossless } else { webp_lossy::FrameKind::Lossy };
			let mut Anim = webp_lossy::AnimationEncoder::new(W, H, webp_lossy::Config::new(f32::from(Quality.min(99))), Config).map_err(|E| anyhow::anyhow!("WebP: {E:?}"))?;
			let mut At = 0u32;
			for F in &Frames {
				Anim.add_frame(&F.rgba, At).map_err(|E| anyhow::anyhow!("WebP: {E:?}"))?;
				At = At.saturating_add(F.delay_ms.max(20));
			}
			Out = Anim.finish_at(At).map_err(|E| anyhow::anyhow!("WebP: {E:?}"))?;
		}
		_ => unreachable!("checked above"),
	}
	ensure!(!Out.is_empty(), "the {} encoder wrote nothing", Format.label());
	Ok(Out)

}

pub struct Deep {
	pub width: u32,
	pub height: u32,
	pub rgba16: Vec<u16>,
}

pub fn read_deep(path: &Path) -> Option<Deep> {

	let Ext = crate::ext_of(path);
	if !matches!(Ext.as_str(), "png" | "tif" | "tiff") {
		return None;
	}
	let Reader = image::ImageReader::new(BufReader::new(std::fs::File::open(path).ok()?)).with_guessed_format().ok()?;
	let mut Decoder = Reader.into_decoder().ok()?;
	if !matches!(Decoder.color_type(), ColorType::L16 | ColorType::La16 | ColorType::Rgb16 | ColorType::Rgba16) {
		return None;
	}
	let Orientation = Decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
	let mut Img = image::DynamicImage::from_decoder(Decoder).ok()?;
	Img.apply_orientation(Orientation);
	let Rgba = Img.into_rgba16();
	Some(Deep { width: Rgba.width(), height: Rgba.height(), rgba16: Rgba.into_raw() })

}

pub fn encode_deep(Deep: &Deep, Format: PictureFormat, Options: &PictureOptions, Exif: Option<&[u8]>) -> anyhow::Result<Vec<u8>> {

	ensure!(matches!(Format, PictureFormat::Png | PictureFormat::Tiff), "{} cannot hold 16 bits a channel", Format.label());
	ensure!(Deep.rgba16.len() as u64 == u64::from(Deep.width) * u64::from(Deep.height) * 4, "the picture's data does not fit its size");
	let (W, H) = Options.max_side.map_or((Deep.width, Deep.height), |M| fitted(Deep.width, Deep.height, M.max(1)));
	let Resized;
	let Data: &[u16] = if (W, H) == (Deep.width, Deep.height) {
		&Deep.rgba16
	} else {
		let Src = image::ImageBuffer::<image::Rgba<u16>, _>::from_raw(Deep.width, Deep.height, Deep.rgba16.clone()).context("the picture's data does not fit its size")?;
		Resized = image::imageops::resize(&Src, W, H, image::imageops::FilterType::CatmullRom).into_raw();
		&Resized
	};
	let Solid = Data.chunks_exact(4).all(|P| P[3] == u16::MAX);
	let (Words, Color): (Vec<u16>, ExtendedColorType) = if Solid {
		(Data.chunks_exact(4).flat_map(|P| [P[0], P[1], P[2]]).collect(), ExtendedColorType::Rgb16)
	} else {
		(Data.to_vec(), ExtendedColorType::Rgba16)
	};
	let Bytes: Vec<u8> = Words.iter().flat_map(|V| V.to_ne_bytes()).collect();
	let mut Out = Vec::new();
	match Format {
		PictureFormat::Png => {
			use image::codecs::png::{CompressionType, FilterType, PngEncoder};
			let mut Enc = PngEncoder::new_with_quality(&mut Out, CompressionType::Default, FilterType::Adaptive);
			if let Some(X) = Exif {
				let _ = Enc.set_exif_metadata(X.to_vec());
			}
			Enc.write_image(&Bytes, W, H, Color)?
		}
		_ => {
			let mut Sink = Cursor::new(Vec::new());
			image::codecs::tiff::TiffEncoder::new(&mut Sink).write_image(&Bytes, W, H, Color)?;
			Out = Sink.into_inner();
		}
	}
	ensure!(!Out.is_empty(), "the {} encoder wrote nothing", Format.label());
	Ok(Out)

}

pub fn read_exif(path: &Path) -> Option<Vec<u8>> {

	let Reader = image::ImageReader::new(BufReader::new(std::fs::File::open(path).ok()?)).with_guessed_format().ok()?;
	Reader.into_decoder().ok()?.exif_metadata().ok().flatten()

}

struct Tiff {
	d: Vec<u8>,
	little: bool,
}

impl Tiff {
	fn u16(&self, At: usize) -> Option<u16> {

		let B: [u8; 2] = self.d.get(At..At.checked_add(2)?)?.try_into().ok()?;
		Some(if self.little { u16::from_le_bytes(B) } else { u16::from_be_bytes(B) })

	}
	fn u32(&self, At: usize) -> Option<u32> {

		let B: [u8; 4] = self.d.get(At..At.checked_add(4)?)?.try_into().ok()?;
		Some(if self.little { u32::from_le_bytes(B) } else { u32::from_be_bytes(B) })

	}
	fn put16(&mut self, At: usize, V: u16) {

		let B = if self.little { V.to_le_bytes() } else { V.to_be_bytes() };
		if let Some(S) = self.d.get_mut(At..At + 2) {
			S.copy_from_slice(&B);
		}

	}
	fn put32(&mut self, At: usize, V: u32) {

		let B = if self.little { V.to_le_bytes() } else { V.to_be_bytes() };
		if let Some(S) = self.d.get_mut(At..At + 4) {
			S.copy_from_slice(&B);
		}

	}
	fn zero(&mut self, At: usize, Len: usize) {

		let End = At.saturating_add(Len).min(self.d.len());
		if At < End {
			self.d[At..End].fill(0);
		}

	}

	fn blank_gps(&mut self, Ifd: usize) -> Option<()> {

		let N = self.u16(Ifd)? as usize;
		for I in 0..N {
			let E = Ifd + 2 + I * 12;
			let Size = match self.u16(E + 2)? {
				3 | 8 => 2,
				4 | 9 | 11 => 4,
				5 | 10 | 12 => 8,
				_ => 1,
			} * self.u32(E + 4)? as usize;
			if Size > 4 {
				let At = self.u32(E + 8)? as usize;
				self.zero(At, Size);
			}
		}
		self.zero(Ifd + 2, N * 12);
		self.put16(Ifd, 0);
		Some(())

	}
}

pub fn prepare_exif(Raw: &[u8], Mode: Metadata) -> Option<Vec<u8>> {

	if Mode == Metadata::Remove {
		return None;
	}
	let Raw = Raw.strip_prefix(b"Exif\0\0").unwrap_or(Raw);
	let Little = match Raw.get(..2)? {
		b"II" => true,
		b"MM" => false,
		_ => return None,
	};
	let mut T = Tiff { d: Raw.to_vec(), little: Little };
	let Ifd0 = T.u32(4)? as usize;
	let N = T.u16(Ifd0)? as usize;
	for I in 0..N {
		let E = Ifd0 + 2 + I * 12;
		match T.u16(E)? {
			0x0112 => T.put16(E + 8, 1),
			0x8825 if Mode == Metadata::KeepWithoutLocation => {
				if let Some(Gps) = T.u32(E + 8) {
					T.blank_gps(Gps as usize);
				}
			}
			_ => {}
		}
	}
	T.put32(Ifd0 + 2 + N * 12, 0);
	Some(T.d)

}

#[cfg(test)]
mod tests {
	use super::*;
	use image::AnimationDecoder;

	fn sample(W: u32, H: u32) -> Vec<u8> {
		(0..W * H).flat_map(|I| [(I % W * 255 / W) as u8, (I / W * 255 / H) as u8, 90, 255]).collect()
	}

	fn frames(N: u32, W: u32, H: u32) -> Vec<Frame> {
		(0..N)
			.map(|I| Frame { width: W, height: H, rgba: (0..W * H).flat_map(|P| [(I * 60) as u8, (P % W * 255 / W) as u8, 40, 255]).collect(), delay_ms: 100 + I * 20 })
			.collect()
	}

	#[test]
	fn an_icon_holds_the_usual_sizes_up_to_the_pictures_own() {

		assert_eq!(ico_sizes(600, None), [16, 24, 32, 48, 64, 128, 256]);
		assert_eq!(ico_sizes(40, None), [16, 24, 32, 40]);
		assert_eq!(ico_sizes(10, None), [10]);
		assert_eq!(ico_sizes(600, Some(64)), [16, 24, 32, 48, 64]);
		assert_eq!(ico_sizes(600, Some(100)), [16, 24, 32, 48, 64, 100]);
		let Bytes = ico(300, 150, &sample(300, 150), None).unwrap();
		assert_eq!(&Bytes[..4], &[0, 0, 1, 0]);
		assert_eq!(u16::from_le_bytes([Bytes[4], Bytes[5]]), 7);
		let Back = image::load_from_memory_with_format(&Bytes, image::ImageFormat::Ico).unwrap().to_rgba8();
		assert_eq!((Back.width(), Back.height()), (256, 256));
		assert_eq!(Back.get_pixel(128, 5)[3], 0, "the empty band above a wide picture is see-through");
		assert_eq!(Back.get_pixel(128, 128)[3], 255);

	}

	#[test]
	fn an_animation_keeps_every_frame_and_its_delay_in_each_animated_format() {

		let (W, H) = (24, 16);
		let Src = frames(4, W, H);
		for Format in [PictureFormat::Gif, PictureFormat::Png, PictureFormat::Webp] {
			let Bytes = encode_animation(&Src, Format, &PictureOptions::default()).unwrap_or_else(|E| panic!("{}: {E:#}", Format.label()));
			let Decoded: Vec<image::Frame> = match Format {
				PictureFormat::Gif => image::codecs::gif::GifDecoder::new(Cursor::new(&Bytes)).unwrap().into_frames().collect::<Result<_, _>>().unwrap(),
				PictureFormat::Png => {
					let D = image::codecs::png::PngDecoder::new(Cursor::new(&Bytes)).unwrap();
					assert!(D.is_apng().unwrap(), "a PNG with an animation chunk");
					D.apng().unwrap().into_frames().collect::<Result<_, _>>().unwrap()
				}
				_ => image::codecs::webp::WebPDecoder::new(Cursor::new(&Bytes)).unwrap().into_frames().collect::<Result<_, _>>().unwrap(),
			};
			assert_eq!(Decoded.len(), 4, "{}", Format.label());
			assert_eq!((Decoded[0].buffer().width(), Decoded[0].buffer().height()), (W, H), "{}", Format.label());
			let Ms = |F: &image::Frame| {
				let (N, D) = F.delay().numer_denom_ms();
				N / D.max(1)
			};
			assert!((Ms(&Decoded[0]) as i64 - 100).abs() <= 10 && (Ms(&Decoded[3]) as i64 - 160).abs() <= 10, "{}: {} {}", Format.label(), Ms(&Decoded[0]), Ms(&Decoded[3]));
		}
		let Small = encode_animation(&Src, PictureFormat::Png, &PictureOptions { max_side: Some(12), ..Default::default() }).unwrap();
		assert_eq!(image::load_from_memory(&Small).unwrap().width(), 12);
		assert!(encode_animation(&Src, PictureFormat::Jpeg, &PictureOptions::default()).is_err());
		assert!(encode_animation(&[], PictureFormat::Gif, &PictureOptions::default()).is_err());

	}

	#[test]
	fn webp_with_loss_is_smaller_and_close_and_lossless_is_exact() {

		let (W, H) = (96, 64);
		let mut Seed = 0x2545_F491u32;
		let Rgba: Vec<u8> = sample(W, H)
			.chunks_exact(4)
			.flat_map(|P| {
				Seed ^= Seed << 13;
				Seed ^= Seed >> 17;
				Seed ^= Seed << 5;
				let N = (Seed & 15) as u8;
				[P[0].saturating_add(N), P[1].saturating_add(N), P[2].saturating_add(N), 255]
			})
			.collect();
		let Lossy = webp_lossy(W, H, &Rgba, true, 80, None).unwrap();
		let Back = image::load_from_memory(&Lossy).unwrap().to_rgba8();
		assert_eq!((Back.width(), Back.height()), (W, H));
		let Failure: u64 = Back.as_raw().iter().zip(&Rgba).map(|(A, B)| u64::from(A.abs_diff(*B))).sum::<u64>() / Rgba.len() as u64;
		assert!(Failure < 12, "the average error of a quality 80 picture is {Failure}");
		let Lossless = crate::encode_picture(crate::Picture { width: W, height: H, rgba: &Rgba }, PictureFormat::Webp, &PictureOptions { quality: 100, ..Default::default() }).unwrap();
		assert_eq!(image::load_from_memory(&Lossless).unwrap().to_rgba8().into_raw(), Rgba);
		assert!(Lossy.len() < Lossless.len(), "{} against {}", Lossy.len(), Lossless.len());

	}

	#[test]
	fn avif_is_written_with_the_pictures_size_and_alpha() {

		let (W, H) = (64, 48);
		let mut Rgba = sample(W, H);
		Rgba[3] = 0;
		let Bytes = avif(W, H, &Rgba, ExtendedColorType::Rgba8, 70).unwrap();
		assert_eq!(&Bytes[4..8], b"ftyp");
		assert!(Bytes[8..32].windows(4).any(|b| b == b"avif"));
		assert!(Bytes.windows(4).any(|b| b == b"ispe"), "the size box");

	}

	fn exif_with_gps(Little: bool) -> Vec<u8> {

		let W16 = |V: u16| if Little { V.to_le_bytes() } else { V.to_be_bytes() };
		let W32 = |V: u32| if Little { V.to_le_bytes() } else { V.to_be_bytes() };
		let mut D = Vec::new();
		D.extend_from_slice(if Little { b"II" } else { b"MM" });
		D.extend_from_slice(&W16(42));
		D.extend_from_slice(&W32(8));
		D.extend_from_slice(&W16(2));
		D.extend_from_slice(&W16(0x0112));
		D.extend_from_slice(&W16(3));
		D.extend_from_slice(&W32(1));
		D.extend_from_slice(&W16(6));
		D.extend_from_slice(&[0, 0]);
		D.extend_from_slice(&W16(0x8825));
		D.extend_from_slice(&W16(4));
		D.extend_from_slice(&W32(1));
		D.extend_from_slice(&W32(38));
		D.extend_from_slice(&W32(0));
		D.extend_from_slice(&W16(1));
		D.extend_from_slice(&W16(2));
		D.extend_from_slice(&W16(5));
		D.extend_from_slice(&W32(3));
		D.extend_from_slice(&W32(56));
		D.extend_from_slice(&W32(0));
		assert_eq!(D.len(), 56);
		D.extend_from_slice(&[0xAB; 24]);
		D

	}

	#[test]
	fn the_exif_note_is_made_ready_for_an_upright_picture() {

		for Little in [true, false] {
			let Raw = exif_with_gps(Little);
			assert_eq!(prepare_exif(&Raw, Metadata::Remove), None);
			let All = prepare_exif(&Raw, Metadata::Keep).unwrap();
			let T = Tiff { d: All.clone(), little: Little };
			assert_eq!(T.u16(8 + 2 + 8), Some(1), "the turn is now 'not turned'");
			assert!(All[56..].iter().all(|b| *b == 0xAB), "the place stays when asked for");
			let NoPlace = prepare_exif(&[b"Exif\0\0".as_slice(), &Raw].concat(), Metadata::KeepWithoutLocation).unwrap();
			assert!(NoPlace[56..].iter().all(|b| *b == 0), "{Little}: the place is gone from the bytes");
			assert_eq!(Tiff { d: NoPlace.clone(), little: Little }.u16(38), Some(0), "and the GPS part has no entries");
			assert_eq!(NoPlace.len(), Raw.len());
		}
		assert_eq!(prepare_exif(b"not exif at all", Metadata::Keep), None);
		assert_eq!(prepare_exif(b"II", Metadata::Keep), None);
		let mut Bad = exif_with_gps(true);
		Bad[8 + 2 + 12 + 8..8 + 2 + 12 + 12].copy_from_slice(&u32::MAX.to_le_bytes());
		assert!(prepare_exif(&Bad, Metadata::KeepWithoutLocation).is_some());

	}

	#[test]
	fn a_16_bit_png_and_tiff_stay_16_bit_into_png_and_tiff_and_are_refused_for_the_rest() {

		let (W, H) = (20u32, 10u32);
		let Rgba16: Vec<u16> = (0..W * H).flat_map(|I| [(I * 300 % 65_536) as u16, 1000 + I as u16 * 7, 65_535 - I as u16, 65_535]).collect();
		let Deep = Deep { width: W, height: H, rgba16: Rgba16.clone() };
		let Dir = std::env::temp_dir().join(format!("fw-convert-deep-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		for Format in [PictureFormat::Png, PictureFormat::Tiff] {
			let Bytes = encode_deep(&Deep, Format, &PictureOptions::default(), None).unwrap();
			let path = Dir.join(format!("deep.{}", Format.ext()));
			std::fs::write(&path, &Bytes).unwrap();
			let Back = read_deep(&path).unwrap_or_else(|| panic!("{} reads back as a deep picture", Format.label()));
			assert_eq!((Back.width, Back.height), (W, H));
			assert_eq!(Back.rgba16, Rgba16, "{}: the words are the same", Format.label());
		}
		let mut See = Rgba16.clone();
		See[3] = 30_000;
		let Bytes = encode_deep(&Deep { width: W, height: H, rgba16: See }, PictureFormat::Png, &PictureOptions { max_side: Some(10), ..Default::default() }, None).unwrap();
		assert_eq!(image::load_from_memory(&Bytes).unwrap().color(), ColorType::Rgba16);
		assert!(encode_deep(&Deep, PictureFormat::Jpeg, &PictureOptions::default(), None).is_err());
		let Eight = crate::encode_picture(crate::Picture { width: W, height: H, rgba: &sample(W, H) }, PictureFormat::Png, &PictureOptions::default()).unwrap();
		std::fs::write(Dir.join("eight.png"), Eight).unwrap();
		assert!(read_deep(&Dir.join("eight.png")).is_none());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn exif_goes_into_jpeg_png_and_webp_and_comes_back_out() {

		let (W, H) = (16, 16);
		let Rgba = sample(W, H);
		let Note = prepare_exif(&exif_with_gps(true), Metadata::KeepWithoutLocation).unwrap();
		let Dir = std::env::temp_dir().join(format!("fw-convert-exif-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		for (Format, Quality) in [(PictureFormat::Jpeg, 90), (PictureFormat::Png, 90), (PictureFormat::Webp, 100), (PictureFormat::Webp, 80)] {
			let Bytes = crate::encode_picture_with(crate::Picture { width: W, height: H, rgba: &Rgba }, Format, &PictureOptions { quality: Quality, ..Default::default() }, Some(&Note)).unwrap();
			let path = Dir.join(format!("x{Quality}.{}", Format.ext()));
			std::fs::write(&path, Bytes).unwrap();
			let Back = read_exif(&path).unwrap_or_else(|| panic!("{} q{Quality} carries the note", Format.label()));
			assert_eq!(prepare_exif(&Back, Metadata::Keep).map(|b| b.len()), Some(Note.len()), "{} q{Quality}", Format.label());
		}
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

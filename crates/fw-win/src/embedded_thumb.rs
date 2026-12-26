use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::thumbs::Bgra;

const HEAD: usize = 256 * 1024;

const MAX_BYTES: usize = 24 << 20;

static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(On: bool) {
	ENABLED.store(On, Ordering::Relaxed);
}

pub(crate) fn enabled() -> bool {
	ENABLED.load(Ordering::Relaxed)
}

pub fn handles(path: &Path) -> bool {
	enabled()
		&& path.extension().and_then(|E| E.to_str()).is_some_and(|E| ["jpg", "jpeg", "arw", "cr2", "cr3", "nef", "dng"].iter().any(|K| E.eq_ignore_ascii_case(K)))
}

pub fn thumbnail(path: &Path, Size: u32) -> Option<Bgra> {

	#[cfg(target_os = "linux")]
	{
		return preview_rgba(path, Size).map(|Img| crate::thumbnails::to_bgra(&Img));
	}
	#[cfg(not(target_os = "linux"))]
	thumbnail_windows(path, Size)

}

#[cfg(target_os = "linux")]
pub(crate) fn preview_rgba(path: &Path, Size: u32) -> Option<image::RgbaImage> {

	let Size = Size.max(16);
	let (Jpeg, Orientation, _) = read_best_preview(path, Size)?;
	std::panic::catch_unwind(move || {
		use image::ImageDecoder;
		let mut Decoder = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(Jpeg)).ok()?;
		let mut Limits = image::Limits::default();
		Limits.reserve(Decoder.total_bytes()).ok()?;
		Decoder.set_limits(Limits).ok()?;
		let mut Img = image::DynamicImage::from_decoder(Decoder).ok()?;
		if let Some(O) = image::metadata::Orientation::from_exif(Orientation) {
			Img.apply_orientation(O);
		}
		Some(crate::thumbnails::fit(Img.into_rgba8(), Size))
	})
	.ok()
	.flatten()

}

fn read_best_preview(path: &Path, Size: u32) -> Option<(Vec<u8>, u8, bool)> {

	let mut file = File::open(path).ok()?;
	let Total = file.metadata().ok()?.len();
	let mut Head = vec![0u8; HEAD.min(Total as usize)];
	file.read_exact(&mut Head).ok()?;
	let Found = previews(&Head)?;
	let mut Best: Option<(u32, u64, usize)> = None;
	for (At, Len) in Found.jpegs {
		if Len < 1024 || Len > MAX_BYTES || At.checked_add(Len as u64).is_none_or(|End| End > Total) {
			continue;
		}
		let mut Start = vec![0u8; Len.min(64 * 1024)];
		if file.seek(SeekFrom::Start(At)).is_err() || file.read_exact(&mut Start).is_err() {
			continue;
		}
		let Ok((W, H)) = image::ImageReader::with_format(std::io::Cursor::new(&Start), image::ImageFormat::Jpeg).into_dimensions() else { continue };
		let Side = W.max(H);
		if Found.main.is_some_and(|Main| !same_shape(Main, (W, H))) {
			continue;
		}
		if Side >= Size.max(320u32) && Best.is_none_or(|(B, _, _)| Side < B) {
			Best = Some((Side, At, Len));
		}
	}
	let (_, At, Len) = Best?;
	let mut Jpeg = vec![0u8; Len];
	file.seek(SeekFrom::Start(At)).ok()?;
	file.read_exact(&mut Jpeg).ok()?;
	Some((Jpeg, Found.orientation, Found.main.is_none()))

}

#[cfg(not(target_os = "linux"))]
fn thumbnail_windows(path: &Path, Size: u32) -> Option<Bgra> {

	let Size = Size.max(16);
	let (Jpeg, Orientation, Raw) = read_best_preview(path, Size)?;
	let Dng = path.extension().is_some_and(|Ext| Ext.eq_ignore_ascii_case("dng"));
	std::panic::catch_unwind(move || {
		use image::ImageDecoder;
		let (mut Img, Profile) = if Dng && let Some(Rgba) = dng_jpeg(&Jpeg) {
			(image::DynamicImage::ImageRgba8(Rgba), None)
		} else {
			let mut Decoder = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(Jpeg)).ok()?;
			let mut Limits = image::Limits::default();
			Limits.reserve(Decoder.total_bytes()).ok()?;
			Decoder.set_limits(Limits).ok()?;
			let Profile = Decoder.icc_profile().ok().flatten();
			(image::DynamicImage::from_decoder(Decoder).ok()?, Profile)
		};
		if let Some(O) = image::metadata::Orientation::from_exif(Orientation) {
			Img.apply_orientation(O);
		}
		if let Some(Profile) = Profile.filter(|P| P.get(16..20) == Some(b"RGB ")) {
			if Img.width().max(Img.height()) > Size {
				Img = Img.resize(Size, Size, image::imageops::FilterType::Triangle);
			}
			if let Some(Rgb) = Img.as_rgb8() {
				let (W, H) = Rgb.dimensions();
				if let Some(Rgba) = crate::pane_picture::profile_to_srgb(&Profile, W, H, Rgb.as_raw(), 8)
					.and_then(|Pixels| image::RgbaImage::from_raw(W, H, Pixels))
				{
					return Some(crate::look::decode::bgra_within(Rgba, Size));
				}
			}
		}
		if Raw {
			return Some(crate::look::decode::raw_jpeg_within(Img.into_rgba8(), Size));
		}
		Some(crate::look::decode::bgra_within(Img.into_rgba8(), Size))
	})
	.ok()
	.flatten()

}

#[cfg(not(target_os = "linux"))]
pub(crate) fn dng_jpeg(Bytes: &[u8]) -> Option<image::RgbaImage> {

	use image::ImageDecoder;
	use windows::Win32::Graphics::Imaging::{
		CLSID_WICImagingFactory, CLSID_WICJpegDecoder, GUID_WICPixelFormat32bppRGBA, IWICBitmapDecoder, IWICImagingFactory,
		WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
	};
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};

	if Bytes.len() > 4 << 20 || !Bytes.starts_with(b"\xff\xd8\xff\xe0\0\x10JFIF\0") {
		return None;
	}
	let mut Header = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(Bytes)).ok()?;
	let (W, H) = Header.dimensions();
	if W.max(H) > 2048 || Header.color_type() != image::ColorType::Rgb8
		|| Header.icc_profile().ok()?.is_some() || Header.exif_metadata().ok()?.is_some()
	{
		return None;
	}
	crate::shell::ensure_com();
	unsafe {
		let Factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
		let Stream = Factory.CreateStream().ok()?;
		Stream.InitializeFromMemory(Bytes).ok()?;
		let Decoder: IWICBitmapDecoder = CoCreateInstance(&CLSID_WICJpegDecoder, None, CLSCTX_INPROC_SERVER).ok()?;
		Decoder.Initialize(&Stream, WICDecodeMetadataCacheOnDemand).ok()?;
		let Frame = Decoder.GetFrame(0).ok()?;
		let (mut Width, mut Height) = (0, 0);
		Frame.GetSize(&mut Width, &mut Height).ok()?;
		if (Width, Height) != (W, H) {
			return None;
		}
		let Converter = Factory.CreateFormatConverter().ok()?;
		Converter.Initialize(&Frame, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
		let mut Image = image::RgbaImage::new(W, H);
		Converter.CopyPixels(std::ptr::null(), W * 4, Image.as_mut()).ok()?;
		Some(Image)
	}

}

struct Previews {
	jpegs: Vec<(u64, usize)>,
	orientation: u8,
	main: Option<(u32, u32)>,
}

fn same_shape(Main: (u32, u32), Preview: (u32, u32)) -> bool {

	if Main.0 == 0 || Main.1 == 0 || Preview.0 == 0 || Preview.1 == 0 {
		return false;
	}
	let (a, B) = (Main.0 as f64 / Main.1 as f64, Preview.0 as f64 / Preview.1 as f64);
	((a - B).abs() / a) < 0.02

}

fn previews(Head: &[u8]) -> Option<Previews> {

	if Head.starts_with(&[0xFF, 0xD8]) {
		let mut Jpegs = Vec::new();
		let mut Orientation = 1;
		let mut Main = None;
		let mut I = 2;
		while I + 4 <= Head.len() && Head[I] == 0xFF {
			let Marker = Head[I + 1];
			if Marker == 0xDA {
				break;
			}
			let Len = u16::from_be_bytes([Head[I + 2], Head[I + 3]]) as usize;
			let End = (I + 2 + Len).min(Head.len());
			if (0xC0..=0xCF).contains(&Marker) && ![0xC4, 0xC8, 0xCC].contains(&Marker) && I + 9 <= Head.len() {
				let (H, W) = (u16::from_be_bytes([Head[I + 5], Head[I + 6]]), u16::from_be_bytes([Head[I + 7], Head[I + 8]]));
				Main = Some((W as u32, H as u32));
			}
			if Marker == 0xE1 && Head.get(I + 4..I + 10) == Some(b"Exif\0\0") {
				let Base = I + 10;
				if let Some(T) = Head.get(Base..End) {
					Orientation = tiff_orientation(T).unwrap_or(1);
					Jpegs.extend(tiff_jpegs(T).into_iter().map(|(O, L)| ((Base + O) as u64, L)));
				}
			}
			if Marker == 0xE2 && Head.get(I + 4..I + 8) == Some(b"MPF\0") {
				let Base = I + 8;
				if let Some(T) = Head.get(Base..End) {
					Jpegs.extend(mp_entries(T).into_iter().map(|(O, L)| ((Base + O) as u64, L)));
				}
			}
			I += 2 + Len;
		}
		return (!Jpegs.is_empty() && Main.is_some()).then_some(Previews { jpegs: Jpegs, orientation: Orientation, main: Main });
	}
	if Head.starts_with(b"II\x2a\0") || Head.starts_with(b"MM\0\x2a") {
		let mut Jpegs: Vec<(u64, usize)> = tiff_jpegs(Head).into_iter().map(|(O, L)| (O as u64, L)).collect();
		Jpegs.extend(cr2_preview(Head));
		return (!Jpegs.is_empty()).then(|| Previews { jpegs: Jpegs, orientation: tiff_orientation(Head).unwrap_or(1), main: None });
	}
	if Head.get(4..12) == Some(b"ftypcrx ") {
		return cr3_previews(Head);
	}
	None

}

const CR3_CANON_UUID: [u8; 16] = [0x85, 0xc0, 0xb6, 0x87, 0x82, 0x0f, 0x11, 0xe0, 0x81, 0x11, 0xf4, 0xce, 0x46, 0x2b, 0x6a, 0x48];
const CR3_PREVIEW_UUID: [u8; 16] = [0xea, 0xf4, 0x2b, 0x5e, 0x1c, 0x98, 0x4b, 0x88, 0xb9, 0xfb, 0xb7, 0xdc, 0x40, 0x6e, 0x4d, 0x16];

fn cr3_previews(Head: &[u8]) -> Option<Previews> {

	let To = |B: &IsoBox| B.end.min(Head.len() as u64) as usize;
	let (mut Jpegs, mut Orientation) = (Vec::new(), 1);
	for Top in iso_boxes(Head, 0, Head.len()) {
		let Uuid = Head.get(Top.body..Top.body + 16);
		match &Top.kind {
			b"moov" => {
				for Canon in iso_boxes(Head, Top.body, To(&Top)) {
					if &Canon.kind == b"uuid"
						&& Head.get(Canon.body..Canon.body + 16) == Some(&CR3_CANON_UUID[..])
						&& let Some(Cmt1) = iso_boxes(Head, Canon.body + 16, To(&Canon)).into_iter().find(|B| &B.kind == b"CMT1")
					{
						Orientation = tiff_orientation(&Head[Cmt1.body..To(&Cmt1)]).unwrap_or(1);
					}
				}
			}
			b"uuid" if Uuid == Some(&CR3_PREVIEW_UUID[..]) => {
				let Some(Prvw) = iso_boxes(Head, Top.body + 24, To(&Top)).into_iter().next().filter(|B| &B.kind == b"PRVW") else {
					continue;
				};
				let Some(Len) = Head.get(Prvw.body + 12..Prvw.body + 16) else { continue };
				let (At, Len) = (Prvw.body + 16, u32::from_be_bytes([Len[0], Len[1], Len[2], Len[3]]) as usize);
				if Head.get(At..).is_some_and(|J| J.starts_with(&[0xFF, 0xD8])) && At as u64 + Len as u64 <= Prvw.end.min(Top.end) {
					Jpegs.push((At as u64, Len));
				}
			}
			b"mdat" => break,
			_ => {}
		}
	}
	(!Jpegs.is_empty()).then_some(Previews { jpegs: Jpegs, orientation: Orientation, main: None })

}

#[cfg(not(target_os = "linux"))]
pub(crate) fn cr3_preview_ranges(file: &mut File) -> Option<(Vec<(u32, u32)>, Option<u8>)> {

	file.rewind().ok()?;
	let mut Head = Vec::new();
	file.take(HEAD as u64).read_to_end(&mut Head).ok()?;
	let Found = cr3_previews(&Head)?;
	let Ranges = Found.jpegs.into_iter().filter_map(|(At, Len)| Some((At.try_into().ok()?, Len.try_into().ok()?))).collect();
	Some((Ranges, Some(Found.orientation)))

}

struct IsoBox {
	kind: [u8; 4],
	body: usize,
	end: u64,
}

fn iso_boxes(B: &[u8], From: usize, To: usize) -> Vec<IsoBox> {

	let To = To.min(B.len());
	let mut Out = Vec::new();
	let mut At = From;
	while Out.len() < 64 && At.checked_add(8).is_some_and(|E| E <= To) {
		let Size = u32::from_be_bytes([B[At], B[At + 1], B[At + 2], B[At + 3]]) as u64;
		let Kind = [B[At + 4], B[At + 5], B[At + 6], B[At + 7]];
		let (Header, Size) = match Size {
			0 => (8, u64::MAX - At as u64),
			1 => match B.get(At + 8..At + 16).filter(|_| At + 16 <= To) {
				Some(L) => (16, u64::from_be_bytes([L[0], L[1], L[2], L[3], L[4], L[5], L[6], L[7]])),
				None => break,
			},
			N => (8, N),
		};
		if Size < Header {
			break;
		}
		let End = (At as u64).saturating_add(Size);
		Out.push(IsoBox { kind: Kind, body: At + Header as usize, end: End });
		if End >= To as u64 {
			break;
		}
		At = End as usize;
	}
	Out

}

fn cr2_preview(Head: &[u8]) -> Option<(u64, usize)> {

	if !Head.starts_with(b"II*\0\x10\0\0\0CR\x02\0") {
		return None;
	}
	let Tiff = Tiff::new(Head)?;
	let Entries = Tiff.entries(16);
	let Scalar = |Tag, Kind| {
		let (_, At) = Entries.iter().find(|(Id, _)| *Id == Tag)?;
		if Tiff.u16(At + 2)? != Kind || Tiff.u32(At + 4)? != 1 {
			return None;
		}
		if Kind == 3 { Tiff.u16(At + 8).map(u32::from) } else { Tiff.u32(At + 8) }
	};
	if Scalar(259, 3)? != 6 {
		return None;
	}
	Some((u64::from(Scalar(273, 4)?), Scalar(279, 4)? as usize))

}

struct Tiff<'a> {
	bytes: &'a [u8],
	little: bool,
}

impl<'a> Tiff<'a> {
	fn new(Bytes: &'a [u8]) -> Option<Self> {
		match Bytes.get(0..2)? {
			b"II" => Some(Self { bytes: Bytes, little: true }),
			b"MM" => Some(Self { bytes: Bytes, little: false }),
			_ => None,
		}
	}

	fn u16(&self, At: usize) -> Option<u16> {

		let B = self.bytes.get(At..At.checked_add(2)?)?;
		Some(if self.little { u16::from_le_bytes([B[0], B[1]]) } else { u16::from_be_bytes([B[0], B[1]]) })

	}

	fn u32(&self, At: usize) -> Option<u32> {

		let B = self.bytes.get(At..At.checked_add(4)?)?;
		Some(if self.little { u32::from_le_bytes([B[0], B[1], B[2], B[3]]) } else { u32::from_be_bytes([B[0], B[1], B[2], B[3]]) })

	}

	fn entries(&self, Ifd: usize) -> Vec<(u16, usize)> {

		let Some(N) = self.u16(Ifd) else { return Vec::new() };
		(0..N as usize).filter_map(|E| Some((self.u16(Ifd + 2 + E * 12)?, Ifd + 2 + E * 12))).collect()

	}

	fn next(&self, Ifd: usize) -> usize {
		self.u16(Ifd).and_then(|N| self.u32(Ifd + 2 + N as usize * 12)).unwrap_or(0) as usize
	}
}

pub(crate) fn tiff_orientation(T: &[u8]) -> Option<u8> {

	let Tiff = Tiff::new(T)?;
	let Ifd = Tiff.u32(4)? as usize;
	let (_, At) = Tiff.entries(Ifd).into_iter().find(|(Tag, _)| *Tag == 0x0112)?;
	Tiff.u16(At + 8).map(|V| V as u8).filter(|V| (1..=8).contains(V))

}

fn dng_strip(Tiff: &Tiff<'_>, Entries: &[(u16, usize)]) -> Option<(usize, usize)> {

	let Entry = |Id: u16| Entries.iter().find(|(Tag, _)| *Tag == Id).map(|&(_, At)| At);
	let Scalar = |Id: u16| {
		let At = Entry(Id)?;
		if Tiff.u32(At + 4)? != 1 {
			return None;
		}
		match Tiff.u16(At + 2)? {
			3 => Some(u32::from(Tiff.u16(At + 8)?)),
			4 => Tiff.u32(At + 8),
			_ => None,
		}
	};
	if Scalar(254)? != 1 || Scalar(259)? != 7 || Scalar(262)? != 6 || Scalar(277)? != 3
		|| (Entry(284).is_some() && Scalar(284)? != 1)
		|| (Entry(278).is_some() && Scalar(278)? < Scalar(257)?)
		|| (Entry(50970).is_some() && Scalar(50970)? != 2)
		|| Entry(34675).is_some() || Entry(347).is_some()
	{
		return None;
	}
	let Bits = Entry(258)?;
	if Tiff.u16(Bits + 2)? != 3 || Tiff.u32(Bits + 4)? != 3 {
		return None;
	}
	let At = Tiff.u32(Bits + 8)? as usize;
	if (0..3).any(|I| Tiff.u16(At + I * 2) != Some(8)) {
		return None;
	}
	Some((Scalar(273)? as usize, Scalar(279)? as usize))

}

fn tiff_jpegs(T: &[u8]) -> Vec<(usize, usize)> {

	let Some(Tiff) = Tiff::new(T) else { return Vec::new() };
	let mut Out = Vec::new();
	let mut Todo = vec![Tiff.u32(4).unwrap_or(0) as usize];
	let mut Seen = 0;
	let mut Dng = false;
	while let Some(Ifd) = Todo.pop() {
		if Ifd == 0 || Seen >= 16 {
			continue;
		}
		Seen += 1;
		let (mut Off, mut Len) = (None, None);
		let Entries = Tiff.entries(Ifd);
		if Seen == 1 {
			Dng = Entries.iter().any(|&(Tag, At)| Tag == 50706 && Tiff.u16(At + 2) == Some(1)
				&& Tiff.u32(At + 4) == Some(4) && T.get(At + 8) == Some(&1));
		}
		for &(Tag, At) in &Entries {
			match Tag {
				0x201 => Off = Tiff.u32(At + 8),
				0x202 => Len = Tiff.u32(At + 8),
				0x14A => {
					let Count = Tiff.u32(At + 4).unwrap_or(0) as usize;
					if Count == 1 {
						Todo.extend(Tiff.u32(At + 8).map(|V| V as usize));
					} else if let Some(List) = Tiff.u32(At + 8) {
						Todo.extend((0..Count.min(8)).filter_map(|K| Tiff.u32(List as usize + K * 4)).map(|V| V as usize));
					}
				}
				_ => {}
			}
		}
		if let (Some(O), Some(L)) = (Off, Len) {
			Out.push((O as usize, L as usize));
		} else if Dng {
			Out.extend(dng_strip(&Tiff, &Entries));
		}
		Todo.push(Tiff.next(Ifd));
	}
	Out

}

fn mp_entries(T: &[u8]) -> Vec<(usize, usize)> {

	let Some(Tiff) = Tiff::new(T) else { return Vec::new() };
	let Ifd = Tiff.u32(4).unwrap_or(0) as usize;
	let mut Out = Vec::new();
	for (Tag, At) in Tiff.entries(Ifd) {
		if Tag != 0xB002 {
			continue;
		}
		let (Count, List) = (Tiff.u32(At + 4).unwrap_or(0) as usize, Tiff.u32(At + 8).unwrap_or(0) as usize);
		for K in 0..(Count / 16).min(16) {
			let Kind = Tiff.u32(List + K * 16).unwrap_or(0) & 0x00FF_FFFF;
			let (Size, Offset) = (Tiff.u32(List + K * 16 + 4).unwrap_or(0) as usize, Tiff.u32(List + K * 16 + 8).unwrap_or(0) as usize);
			if matches!(Kind, 0x01_0001 | 0x01_0002) && Offset != 0 && Size != 0 {
				Out.push((Offset, Size));
			}
		}
	}
	Out

}

#[cfg(test)]
mod tests {
	use super::*;

	fn halves_jpeg(W: u32, H: u32) -> Vec<u8> {

		let Img = image::RgbImage::from_fn(W, H, |X, _| if X < W / 2 { image::Rgb([230, 20, 20]) } else { image::Rgb([20, 230, 20]) });
		let mut Out = Vec::new();
		image::codecs::jpeg::JpegEncoder::new_with_quality(&mut Out, 92).encode_image(&Img).unwrap();
		Out

	}

	fn tiff_naming(Orientation: u16, At: u32, Len: u32) -> Vec<u8> {

		let mut T = b"II\x2a\0\x08\0\0\0".to_vec();
		T.extend_from_slice(&3u16.to_le_bytes());
		for (Tag, Kind, Value) in [(0x0112u16, 3u16, Orientation as u32), (0x0201, 4, At), (0x0202, 4, Len)] {
			T.extend_from_slice(&Tag.to_le_bytes());
			T.extend_from_slice(&Kind.to_le_bytes());
			T.extend_from_slice(&1u32.to_le_bytes());
			T.extend_from_slice(&Value.to_le_bytes());
		}
		T.extend_from_slice(&0u32.to_le_bytes());
		T

	}

	fn temp(Name: &str, Bytes: &[u8]) -> std::path::PathBuf {

		let Test = std::thread::current().name().unwrap_or("t").replace("::", "-");
		let Dir = std::env::temp_dir().join(format!("fw-embedded-{}-{Test}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join(Name);
		std::fs::write(&P, Bytes).unwrap();
		P

	}

	#[cfg(not(target_os = "linux"))]
	#[test]
	fn dng_jpeg_keeps_channels_and_leaves_metadata_to_the_regular_reader() {

		let Jpeg = halves_jpeg(64, 32);
		let Img = dng_jpeg(&Jpeg).unwrap();
		assert_eq!(Img.dimensions(), (64, 32));
		assert!(Img.get_pixel(5, 5)[0] > 200 && Img.get_pixel(58, 5)[1] > 200);
		assert!(dng_jpeg(&Jpeg[..12]).is_none());
		assert!(dng_jpeg(&halves_jpeg(2049, 8)).is_none());
		let mut Exif = b"Exif\0\0".to_vec();
		Exif.extend(tiff_naming(6, 0, 0));
		let mut Tagged = Jpeg[..20].to_vec();
		Tagged.extend([0xff, 0xe1]);
		Tagged.extend(((Exif.len() + 2) as u16).to_be_bytes());
		Tagged.extend(Exif);
		Tagged.extend(&Jpeg[20..]);
		assert!(dng_jpeg(&Tagged).is_none());

	}

	#[test]
	fn only_a_single_jpeg_strip_in_the_first_cr2_directory_is_a_preview() {

		let Jpeg = halves_jpeg(800, 600);
		let mut file = b"II*\0\x10\0\0\0CR\x02\0\0\0\0\0".to_vec();
		file.extend_from_slice(&3u16.to_le_bytes());
		for (Tag, Kind, Value) in [(259u16, 3u16, 6u32), (273, 4, 512), (279, 4, Jpeg.len() as u32)] {
			file.extend_from_slice(&Tag.to_le_bytes());
			file.extend_from_slice(&Kind.to_le_bytes());
			file.extend_from_slice(&1u32.to_le_bytes());
			file.extend_from_slice(&Value.to_le_bytes());
		}
		file.resize(512, 0);
		file.extend_from_slice(&Jpeg);
		let path = temp("strip.cr2", &file);
		let B = thumbnail(&path, 384).unwrap();
		assert_eq!((B.width, B.height), (384, 288));
		let _ = std::fs::remove_dir_all(path.parent().unwrap());

		for (At, Value) in [(8, 0), (26, 1), (34, 2), (46, 2)] {
			let mut Other = file.clone();
			Other[At] = Value;
			assert!(previews(&Other).is_none());
		}

	}

	fn iso_box(Kind: &[u8; 4], Contents: &[u8]) -> Vec<u8> {

		let mut B = ((Contents.len() + 8) as u32).to_be_bytes().to_vec();
		B.extend_from_slice(Kind);
		B.extend_from_slice(Contents);
		B

	}

	fn cr3_with(PreviewUuid: [u8; 16]) -> Vec<u8> {

		let Jpeg = halves_jpeg(1620, 1080);
		let Canon = [&CR3_CANON_UUID[..], &iso_box(b"CMT1", &tiff_naming(6, 0, 0))].concat();
		let mut Prvw = vec![0, 0, 0, 0, 0, 1, 0x06, 0x54, 0x04, 0x38, 0, 1];
		Prvw.extend_from_slice(&(Jpeg.len() as u32).to_be_bytes());
		Prvw.extend_from_slice(&Jpeg);
		Prvw.extend_from_slice(&[0; 7]);
		let Preview = [&PreviewUuid[..], &[0, 0, 0, 0, 0, 0, 0, 1], &iso_box(b"PRVW", &Prvw)].concat();
		[iso_box(b"ftyp", b"crx \0\0\0\x01crx isom"), iso_box(b"moov", &iso_box(b"uuid", &Canon)), iso_box(b"uuid", &Preview), iso_box(b"mdat", &[0; 4096])]
			.concat()

	}

	#[cfg(not(target_os = "linux"))]
	#[test]
	fn directlook_uses_the_cr3_preview_and_its_orientation() {

		use crate::look::decode::{DecodedSource, decode_raw_preview};

		let file = cr3_with(CR3_PREVIEW_UUID);
		let path = temp("first.cr3", &file);
		let First = decode_raw_preview(&path, 2560).expect("the PRVW first frame");
		assert!(matches!(First.source, DecodedSource::EmbeddedJpeg));
		assert_eq!((First.width, First.height, First.orientation), (1080, 1620, 6));

		let Short = temp("short.cr3", &file[..file.len() / 2]);
		assert!(decode_raw_preview(&Short, 2560).is_none());
		let _ = std::fs::remove_dir_all(path.parent().unwrap());

	}

	#[test]
	fn a_cr3_preview_is_read_and_turned_upright() {

		let file = cr3_with(CR3_PREVIEW_UUID);
		let P = temp("canon.cr3", &file);
		assert!(handles(&P));
		let B = thumbnail(&P, 256).expect("the PRVW preview");
		assert_eq!((B.width, B.height), (171, 256), "1620 x 1080 turned a quarter, within 256");
		let I = ((20 * B.width + B.width / 2) * 4) as usize;
		assert!(B.data[I + 2] > 180 && B.data[I + 1] < 80, "red (the preview's left half) is at the top");
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

		let mut Other = cr3_with(CR3_PREVIEW_UUID);
		Other[8..12].copy_from_slice(b"heic");
		assert!(previews(&Other).is_none());
		let mut Unknown = CR3_PREVIEW_UUID;
		Unknown[15] ^= 1;
		assert!(previews(&cr3_with(Unknown)).is_none());
		let mut Long = file.clone();
		let At = Long.windows(4).position(|W| W == b"PRVW").unwrap() + 16;
		let Len = u32::from_be_bytes(Long[At..At + 4].try_into().unwrap());
		Long[At..At + 4].copy_from_slice(&(Len + 8).to_be_bytes());
		assert!(previews(&Long).is_none());
		let Found = previews(&file).unwrap();
		assert_eq!((Found.jpegs.len(), Found.orientation), (1, 6));

	}

	#[test]
	fn a_tiff_based_files_preview_is_read_shrunk_and_turned_upright() {

		let Preview = halves_jpeg(1200, 800);
		let Header = tiff_naming(6, 512, Preview.len() as u32);
		let mut file = Header.clone();
		file.resize(512, 0);
		file.extend_from_slice(&Preview);
		file.extend_from_slice(&[0u8; 4096]);
		let P = temp("turned.arw", &file);
		assert!(handles(&P));
		let B = thumbnail(&P, 256).expect("a thumbnail");
		assert_eq!((B.width, B.height), (171, 256), "1200 x 800 turned a quarter is 800 x 1200, within 256");
		let Px = |X: u32, Y: u32| {
			let I = ((Y * B.width + X) * 4) as usize;
			(B.data[I + 2], B.data[I + 1], B.data[I])
		};
		let (Top, Bottom) = (Px(B.width / 2, 20), Px(B.width / 2, B.height - 20));
		assert!(Top.0 > 180 && Top.1 < 80, "red (the preview's left half) is at the top: {Top:?}");
		assert!(Bottom.1 > 180 && Bottom.0 < 80, "green is at the bottom: {Bottom:?}");
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

	}

	#[test]
	fn a_dng_subdirectory_can_hold_a_single_jpeg_strip() {

		let Jpeg = halves_jpeg(960, 640);
		let mut file = b"II\x2a\0\x08\0\0\0".to_vec();
		let mut Directory = |At: usize, Fields: &[(u16, u16, u32, u32)]| {
			file.resize(At, 0);
			file.extend_from_slice(&(Fields.len() as u16).to_le_bytes());
			for &(Tag, Kind, Count, Value) in Fields {
				file.extend_from_slice(&Tag.to_le_bytes());
				file.extend_from_slice(&Kind.to_le_bytes());
				file.extend_from_slice(&Count.to_le_bytes());
				file.extend_from_slice(&Value.to_le_bytes());
			}
			file.extend_from_slice(&0u32.to_le_bytes());
		};
		Directory(8, &[(274, 3, 1, 6), (330, 4, 1, 64), (50706, 1, 4, 0x0401)]);
		Directory(64, &[
			(254, 4, 1, 1), (256, 4, 1, 960), (257, 4, 1, 640), (258, 3, 3, 256),
			(259, 3, 1, 7), (262, 3, 1, 6), (273, 4, 1, 512), (277, 3, 1, 3),
			(278, 4, 1, 640), (279, 4, 1, Jpeg.len() as u32), (50970, 4, 1, 2),
		]);
		file.resize(256, 0);
		file.extend_from_slice(&[8, 0, 8, 0, 8, 0]);
		file.resize(512, 0);
		file.extend_from_slice(&Jpeg);
		let P = temp("strip.dng", &file);
		let B = thumbnail(&P, 384).unwrap();
		assert_eq!((B.width, B.height), (256, 384));
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

		let Value = |Index: usize| 64 + 2 + Index * 12 + 8;
		for (At, Byte) in [
			(Value(0), 0), (Value(4), 1), (Value(5), 3), (Value(6) - 4, 2), (Value(8), 0),
			(Value(9) - 4, 2), (Value(10), 3), (256, 16), (10 + 2 * 12 + 8, 0),
		] {
			let mut Bad = file.clone();
			Bad[At] = Byte;
			assert!(previews(&Bad).is_none(), "byte {At}");
		}
		file[Value(10) - 8..Value(10) - 6].fill(0);
		assert_eq!(tiff_jpegs(&file), [(512, Jpeg.len())]);

	}

	#[test]
	fn a_preview_that_does_not_fit_gives_none() {

		let Small = halves_jpeg(160, 120);
		let mut file = tiff_naming(1, 512, Small.len() as u32);
		file.resize(512, 0);
		file.extend_from_slice(&Small);
		let P = temp("small.dng", &file);
		assert!(thumbnail(&P, 96).is_none(), "the 160 px thumbnail with its black bars is never taken");
		let Medium = halves_jpeg(800, 600);
		let mut file = tiff_naming(1, 512, Medium.len() as u32);
		file.resize(512, 0);
		file.extend_from_slice(&Medium);
		let P2 = temp("medium.dng", &file);
		assert!(thumbnail(&P2, 256).is_some());
		assert!(thumbnail(&P2, 1024).is_none(), "800 px is not enough for a 1024 px tile");
		let Outside = tiff_naming(1, 9_000_000, 50_000);
		let P3 = temp("outside.nef", &Outside);
		assert!(thumbnail(&P3, 256).is_none());
		let P4 = temp("plain.jpg", &halves_jpeg(1200, 800));
		assert!(thumbnail(&P4, 256).is_none(), "a JPEG with no EXIF and no MPF block names no preview");
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

	}

	fn multi_picture_jpeg(SecondKind: u32) -> Vec<u8> {

		let Main = halves_jpeg(96, 64);
		let Preview = halves_jpeg(1616, 1080);
		let mut Mpf = b"II\x2a\0\x08\0\0\0".to_vec();
		Mpf.extend_from_slice(&1u16.to_le_bytes());
		Mpf.extend_from_slice(&0xB002u16.to_le_bytes());
		Mpf.extend_from_slice(&7u16.to_le_bytes());
		Mpf.extend_from_slice(&32u32.to_le_bytes());
		Mpf.extend_from_slice(&26u32.to_le_bytes());
		Mpf.extend_from_slice(&0u32.to_le_bytes());
		assert_eq!(Mpf.len(), 26);
		let SegLen = 2 + 4 + Mpf.len() + 32;
		let MpfBase = 2 + 8;
		let PreviewAt = 2 + 2 + SegLen + (Main.len() - 2);
		for (Kind, Size, Offset) in [(0x03_0000u32, Main.len() as u32, 0u32), (SecondKind, Preview.len() as u32, (PreviewAt - MpfBase) as u32)] {
			Mpf.extend_from_slice(&Kind.to_le_bytes());
			Mpf.extend_from_slice(&Size.to_le_bytes());
			Mpf.extend_from_slice(&Offset.to_le_bytes());
			Mpf.extend_from_slice(&0u32.to_le_bytes());
		}
		let mut file = vec![0xFF, 0xD8, 0xFF, 0xE2];
		file.extend_from_slice(&(SegLen as u16).to_be_bytes());
		file.extend_from_slice(b"MPF\0");
		file.extend_from_slice(&Mpf);
		file.extend_from_slice(&Main[2..]);
		assert_eq!(file.len(), PreviewAt);
		file.extend_from_slice(&Preview);
		file

	}

	#[test]
	fn a_jpegs_multi_picture_preview_is_found() {

		let P = temp("camera.jpg", &multi_picture_jpeg(0x01_0002));
		let B = thumbnail(&P, 256).expect("the preview after the main picture");
		assert_eq!((B.width, B.height), (256, 171));
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

	}

	#[test]
	fn an_ultra_hdr_gain_map_is_not_taken_for_a_preview() {

		let P = temp("ultrahdr.jpg", &multi_picture_jpeg(0));
		assert!(thumbnail(&P, 256).is_none(), "the shell makes the thumbnail from the picture itself");
		let _ = std::fs::remove_dir_all(P.parent().unwrap());

	}

	#[test]
	fn a_preview_of_another_shape_than_its_jpeg_is_not_used() {

		assert!(same_shape((6000, 4000), (1616, 1080)), "a camera's 3:2 picture and its preview");
		assert!(same_shape((4000, 6000), (1080, 1616)));
		assert!(!same_shape((4000, 4000), (1616, 1080)), "cropped square, the old preview left in");
		assert!(!same_shape((6000, 4000), (1080, 1616)), "turned, the old preview left in");
		assert!(!same_shape((6000, 4000), (160, 120)), "a 4:3 thumbnail with bars for a 3:2 picture");
		assert!(!same_shape((0, 0), (1616, 1080)));

	}

	#[test]
	fn only_camera_types_are_handled_and_the_switch_turns_it_off() {

		assert!(handles(Path::new("a.JPG")) && handles(Path::new("b.arw")) && handles(Path::new("c.dng")));
		assert!(!handles(Path::new("d.png")) && !handles(Path::new("e.mp4")) && !handles(Path::new("noext")));

	}

	#[cfg(not(target_os = "linux"))]
	#[test]
	fn embedded_jpeg_uses_its_own_profile_and_the_containers_orientation() {

		use image::{ImageDecoder, ImageEncoder};
		let Png = include_bytes!("../tests/data/linear16.png");
		let mut Decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(Png)).unwrap();
		let Linear = Decoder.icc_profile().unwrap().unwrap();
		let Img = image::RgbImage::from_pixel(400, 200, image::Rgb([128, 64, 32]));
		let mut Broken = vec![0; 128];
		Broken[16..20].copy_from_slice(b"RGB ");
		for (Profile, Expected) in [(Linear, [99, 137, 188]), (Broken, [32, 64, 128])] {
			let mut Preview = Vec::new();
			let mut Encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut Preview, 100);
			Encoder.set_icc_profile(Profile).unwrap();
			Encoder.encode_image(&Img).unwrap();
			let mut file = tiff_naming(6, 512, Preview.len() as u32);
			file.resize(512, 0);
			file.extend_from_slice(&Preview);
			let P = temp("profile.nef", &file);
			let B = thumbnail(&P, 200).unwrap();
			assert_eq!((B.width, B.height), (100, 200));
			assert!(B.data[..3].iter().zip(Expected).all(|(v, e)| v.abs_diff(e) <= 5), "{:?}", &B.data[..4]);
			assert_eq!(B.data[3], 255);
			let _ = std::fs::remove_dir_all(P.parent().unwrap());
		}

	}
}

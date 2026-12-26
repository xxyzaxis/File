use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use image::RgbaImage;

pub const EXTENSIONS: &[&str] = &["cdr", "cdrt", "ai", "eps", "epsf", "fig", "kra", "ora", "sketch", "xd", "xmind", "pdn", "pip", "pix", "procreate"];

const DOS_EPS: [u8; 4] = [0xC5, 0xD0, 0xD3, 0xC6];
const ENTRY_MAX: u64 = 48 << 20;
const PIXELS_MAX: u64 = 64 << 20;
const XMP_SCAN: usize = 1 << 20;

pub fn is_design_ext(Ext: &str) -> bool {
	EXTENSIONS.contains(&Ext)
}

fn ext_of(path: &Path) -> String {
	path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase()
}

fn contains(Hay: &[u8], Needle: &[u8]) -> bool {
	find(Hay, Needle, 0).is_some()
}

fn find(Hay: &[u8], Needle: &[u8], From: usize) -> Option<usize> {

	if Needle.is_empty() || From >= Hay.len() {
		return None;
	}
	Hay[From..].windows(Needle.len()).position(|W| W == Needle).map(|I| I + From)

}

pub fn sniff(Ext: &str, Head: &[u8]) -> bool {
	match Ext {
		"ai" => Head.starts_with(b"%!PS") && contains(Head, b"xmpGImg:image"),
		"eps" | "epsf" => Head.starts_with(&DOS_EPS) || (Head.starts_with(b"%!PS") && contains(Head, b"xmpGImg:image")),
		"pdn" => Head.starts_with(b"PDN"),
		"cdr" if Head.starts_with(b"RIFF") && Head.get(8..11) == Some(b"CDR") => true,
		E if is_design_ext(E) => Head.starts_with(b"PK\x03\x04"),
		_ => false,
	}
}

fn zip_candidates(Ext: &str) -> &'static [&'static str] {
	match Ext {
		"cdr" | "cdrt" => &["previews/thumbnail.png", "metadata/thumbnails/thumbnail.bmp", "previews/page1.png", "metadata/thumbnails/page1.bmp"],
		"fig" => &["thumbnail.png"],
		"kra" => &["mergedimage.png", "preview.png"],
		"ora" => &["mergedimage.png", "Thumbnails/thumbnail.png"],
		"sketch" => &["previews/preview.png"],
		"xd" => &["preview.png", "thumbnail.png"],
		"xmind" => &["Thumbnails/thumbnail.png"],
		"pip" | "pix" => &["*.thumb.png"],
		"procreate" => &["*QuickLook/Thumbnail.png"],
		_ => &[],
	}
}

fn may_be_blank(Entry: &str) -> bool {
	Entry.contains("page")
}

fn is_blank(Img: &RgbaImage) -> bool {
	Img.pixels().all(|P| P.0[3] < 8 || (P.0[0] >= 250 && P.0[1] >= 250 && P.0[2] >= 250))
}

fn decode(Bytes: &[u8]) -> Option<RgbaImage> {

	let mut R = image::ImageReader::new(std::io::Cursor::new(Bytes)).with_guessed_format().ok()?;
	let mut Limits = image::Limits::default();
	Limits.max_alloc = Some(PIXELS_MAX * 4);
	R.limits(Limits);
	let (W, H) = R.into_dimensions().ok()?;
	if W as u64 * H as u64 > PIXELS_MAX {
		return None;
	}
	let mut R = image::ImageReader::new(std::io::Cursor::new(Bytes)).with_guessed_format().ok()?;
	let mut Limits = image::Limits::default();
	Limits.max_alloc = Some(PIXELS_MAX * 4);
	R.limits(Limits);
	Some(R.decode().ok()?.to_rgba8())

}

fn zip_preview(file: File, Ext: &str) -> Option<RgbaImage> {

	let mut Zip = zip::ZipArchive::new(BufReader::new(file)).ok()?;
	let Names: Vec<String> = Zip.file_names().filter_map(|N| N.ok().map(|N| N.into_owned())).collect();
	for Want in zip_candidates(Ext) {
		let Hit = |N: &&String| {
			let N = N.replace('\\', "/");
			match Want.strip_prefix('*') {
				Some(Tail) => N.to_ascii_lowercase().ends_with(&Tail.to_ascii_lowercase()),
				None => N.eq_ignore_ascii_case(Want),
			}
		};
		let Some(Name) = Names.iter().find(Hit) else { continue };
		let Ok(mut Entry) = Zip.by_name(Name) else { continue };
		if Entry.size() > ENTRY_MAX {
			continue;
		}
		let mut Bytes = Vec::with_capacity(Entry.size() as usize);
		if (&mut Entry).take(ENTRY_MAX + 1).read_to_end(&mut Bytes).is_err() || Bytes.len() as u64 > ENTRY_MAX {
			continue;
		}
		drop(Entry);
		let Some(Img) = decode(&Bytes) else { continue };
		if may_be_blank(Want) && is_blank(&Img) {
			continue;
		}
		return Some(Img);
	}
	None

}

fn u32_le(B: &[u8], At: usize) -> u32 {
	u32::from_le_bytes([B[At], B[At + 1], B[At + 2], B[At + 3]])
}

fn dos_eps(mut file: File) -> Option<RgbaImage> {

	let Len = file.metadata().ok()?.len();
	let mut H = [0u8; 30];
	file.read_exact(&mut H).ok()?;
	let (PsAt, PsLen, TiffAt, TiffLen) = (u32_le(&H, 4) as u64, u32_le(&H, 8) as u64, u32_le(&H, 20) as u64, u32_le(&H, 24) as u64);
	if TiffLen > 0 && TiffLen <= ENTRY_MAX && TiffAt + TiffLen <= Len {
		let mut Tiff = vec![0u8; TiffLen as usize];
		if file.seek(SeekFrom::Start(TiffAt)).is_ok() && file.read_exact(&mut Tiff).is_ok() {
			if let Some(Img) = decode(&Tiff).or_else(|| palette_tiff(&Tiff)) {
				return Some(Img);
			}
		}
	}
	if PsLen > 0 && PsAt < Len {
		let mut Ps = Vec::new();
		file.seek(SeekFrom::Start(PsAt)).ok()?;
		(&mut file).take(PsLen.min(XMP_SCAN as u64)).read_to_end(&mut Ps).ok()?;
		return xmp_thumbnail(&Ps);
	}
	None

}

fn palette_tiff(B: &[u8]) -> Option<RgbaImage> {

	let Le = match B.get(0..2)? {
		b"II" => true,
		b"MM" => false,
		_ => return None,
	};
	let U16At = |O: usize| -> Option<u32> {
		let S = B.get(O..O + 2)?;
		Some(if Le { u16::from_le_bytes([S[0], S[1]]) } else { u16::from_be_bytes([S[0], S[1]]) } as u32)
	};
	let U32At = |O: usize| -> Option<u32> {
		let S = B.get(O..O + 4)?;
		Some(if Le { u32::from_le_bytes([S[0], S[1], S[2], S[3]]) } else { u32::from_be_bytes([S[0], S[1], S[2], S[3]]) })
	};
	if U16At(2)? != 42 {
		return None;
	}
	let Ifd = U32At(4)? as usize;
	let Count = U16At(Ifd)? as usize;
	let Values = |Entry: usize| -> Option<Vec<u32>> {
		let (Ty, N) = (U16At(Entry + 2)?, U32At(Entry + 4)? as usize);
		let Size = match Ty {
			3 => 2,
			4 => 4,
			_ => return None,
		};
		if N > 1 << 20 {
			return None;
		}
		let At = if N * Size <= 4 { Entry + 8 } else { U32At(Entry + 8)? as usize };
		(0..N).map(|I| if Size == 2 { U16At(At + I * 2) } else { U32At(At + I * 4) }).collect()
	};
	let (mut W, mut H, mut Bits, mut Comp, mut Photo, mut Spp) = (0, 0, 8, 1, 0, 1);
	let (mut Offsets, mut Counts, mut Map) = (Vec::new(), Vec::new(), Vec::new());
	for I in 0..Count {
		let E = Ifd + 2 + I * 12;
		let Tag = U16At(E)?;
		let V = || Values(E).unwrap_or_default();
		let First = || V().first().copied().unwrap_or(0);
		match Tag {
			256 => W = First(),
			257 => H = First(),
			258 => Bits = First(),
			259 => Comp = First(),
			262 => Photo = First(),
			273 => Offsets = V(),
			277 => Spp = First(),
			279 => Counts = V(),
			320 => Map = V(),
			_ => {}
		}
	}
	if Comp != 1 || Photo != 3 || Bits != 8 || !(1..=2).contains(&Spp) || Map.len() < 3 * 256 || W == 0 || H == 0 {
		return None;
	}
	if W as u64 * H as u64 > PIXELS_MAX || Offsets.len() != Counts.len() {
		return None;
	}
	let Need = (W as usize).checked_mul(H as usize)?.checked_mul(Spp as usize)?;
	let mut Data = Vec::with_capacity(Need);
	for (&O, &N) in Offsets.iter().zip(&Counts) {
		let N = (N as usize).min(Need - Data.len());
		Data.extend_from_slice(B.get(O as usize..(O as usize).checked_add(N)?)?);
		if Data.len() == Need {
			break;
		}
	}
	if Data.len() < Need {
		return None;
	}
	let mut Img = RgbaImage::new(W, H);
	for (I, Px) in Img.pixels_mut().enumerate() {
		let S = &Data[I * Spp as usize..];
		let K = S[0] as usize;
		let C = |N: usize| (Map[N * 256 + K] >> 8) as u8;
		Px.0 = [C(0), C(1), C(2), if Spp == 2 { S[1] } else { 255 }];
	}
	Some(Img)

}

fn xmp_thumbnail(Bytes: &[u8]) -> Option<RgbaImage> {

	let Start = find(Bytes, b"<xmpGImg:image>", 0)? + b"<xmpGImg:image>".len();
	let End = find(Bytes, b"</xmpGImg:image>", Start)?;
	let Text = String::from_utf8_lossy(&Bytes[Start..End]).replace("&#xA;", "").replace("&#xD;", "");
	decode(&base64(&Text)?)

}

fn base64(Text: &str) -> Option<Vec<u8>> {

	let Val = |C: u8| -> Option<u32> {
		Some(match C {
			b'A'..=b'Z' => C - b'A',
			b'a'..=b'z' => C - b'a' + 26,
			b'0'..=b'9' => C - b'0' + 52,
			b'+' | b'-' => 62,
			b'/' | b'_' => 63,
			_ => return None,
		} as u32)
	};
	let mut Out = Vec::with_capacity(Text.len() * 3 / 4);
	let (mut Acc, mut N) = (0u32, 0);
	for C in Text.bytes() {
		if C.is_ascii_whitespace() {
			continue;
		}
		if C == b'=' {
			break;
		}
		Acc = (Acc << 6) | Val(C)?;
		N += 1;
		if N == 4 {
			Out.extend_from_slice(&[(Acc >> 16) as u8, (Acc >> 8) as u8, Acc as u8]);
			(Acc, N) = (0, 0);
		}
	}
	match N {
		2 => Out.push((Acc >> 4) as u8),
		3 => Out.extend_from_slice(&[(Acc >> 10) as u8, (Acc >> 2) as u8]),
		_ => {}
	}
	Some(Out)

}

fn pdn(mut file: File) -> Option<RgbaImage> {

	let mut Head = Vec::new();
	(&mut file).take(XMP_SCAN as u64).read_to_end(&mut Head).ok()?;
	let t = find(&Head, b"<thumb", 0)?;
	let Start = find(&Head, b"png=\"", t)? + 5;
	let End = find(&Head, b"\"", Start)?;
	decode(&base64(&String::from_utf8_lossy(&Head[Start..End]))?)

}

fn riff_cdr(mut file: File) -> Option<RgbaImage> {

	let Len = file.metadata().ok()?.len();
	let mut At = 12u64;
	for _ in 0..64 {
		let mut H = [0u8; 8];
		file.seek(SeekFrom::Start(At)).ok()?;
		file.read_exact(&mut H).ok()?;
		let Size = u32_le(&H, 4) as u64;
		if &H[0..4] == b"DISP" {
			if Size < 4 + 40 || Size > ENTRY_MAX || At + 8 + Size > Len {
				return None;
			}
			let mut D = vec![0u8; Size as usize];
			file.read_exact(&mut D).ok()?;
			if u32_le(&D, 0) != 8 {
				return None;
			}
			return dib(&D[4..]);
		}
		At += 8 + Size + (Size & 1);
		if At >= Len {
			return None;
		}
	}
	None

}

fn dib(D: &[u8]) -> Option<RgbaImage> {

	let Header = u32_le(D, 0) as usize;
	if Header < 40 || D.len() < Header {
		return None;
	}
	let Bits = u16::from_le_bytes([D[14], D[15]]) as usize;
	let Compression = u32_le(D, 16);
	let Used = u32_le(D, 32) as usize;
	let Colors = if Used > 0 { Used } else if Bits <= 8 { 1 << Bits } else { 0 };
	let Masks = if Compression == 3 && Header == 40 { 12 } else { 0 };
	let PixelsAt = 14 + Header + Masks + Colors * 4;
	let mut Bmp = Vec::with_capacity(14 + D.len());
	Bmp.extend_from_slice(b"BM");
	Bmp.extend_from_slice(&((14 + D.len()) as u32).to_le_bytes());
	Bmp.extend_from_slice(&[0, 0, 0, 0]);
	Bmp.extend_from_slice(&(PixelsAt as u32).to_le_bytes());
	Bmp.extend_from_slice(D);
	decode(&Bmp)

}

fn read_preview(path: &Path) -> Option<RgbaImage> {

	let Ext = ext_of(path);
	if !is_design_ext(&Ext) {
		return None;
	}
	let mut file = File::open(path).ok()?;
	let mut Head = [0u8; 12];
	file.read_exact(&mut Head).ok()?;
	file.seek(SeekFrom::Start(0)).ok()?;
	if Head.starts_with(b"PK\x03\x04") {
		return zip_preview(file, &Ext);
	}
	if Head.starts_with(b"RIFF") && &Head[8..11] == b"CDR" {
		return riff_cdr(file);
	}
	if Head.starts_with(&DOS_EPS) {
		return dos_eps(file);
	}
	if Head.starts_with(b"PDN") {
		return pdn(file);
	}
	if Head.starts_with(b"%!PS") || Head.starts_with(b"%PDF") {
		let mut Start = Vec::new();
		file.take(XMP_SCAN as u64).read_to_end(&mut Start).ok()?;
		return xmp_thumbnail(&Start);
	}
	None

}

static LAST: std::sync::Mutex<Option<(PathBuf, u64, Option<SystemTime>, RgbaImage)>> = std::sync::Mutex::new(None);

pub fn preview(path: &Path) -> Option<RgbaImage> {

	let Meta = std::fs::metadata(path).ok()?;
	let Key = (path.to_path_buf(), Meta.len(), Meta.modified().ok());
	if let Some((P, L, M, Img)) = LAST.lock().unwrap_or_else(|E| E.into_inner()).as_ref() {
		if (P, *L, *M) == (&Key.0, Key.1, Key.2) {
			return Some(Img.clone());
		}
	}
	let Img = read_preview(path)?;
	*LAST.lock().unwrap_or_else(|E| E.into_inner()) = Some((Key.0, Key.1, Key.2, Img.clone()));
	Some(Img)

}

#[cfg(test)]
mod tests {
	use std::io::Write;

	use super::*;

	fn temp(Name: &str) -> PathBuf {

		let Dir = std::env::temp_dir().join(format!("fw-design-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		Dir.join(Name)

	}

	fn png(W: u32, H: u32, Rgb: [u8; 3]) -> Vec<u8> {

		let Img = RgbaImage::from_pixel(W, H, image::Rgba([Rgb[0], Rgb[1], Rgb[2], 255]));
		let mut Out = Vec::new();
		image::DynamicImage::ImageRgba8(Img).write_to(&mut std::io::Cursor::new(&mut Out), image::ImageFormat::Png).unwrap();
		Out

	}

	fn zip_file(path: &Path, Entries: &[(&str, Vec<u8>)]) {

		let mut Z = zip::ZipWriter::new(File::create(path).unwrap());
		for (Name, Data) in Entries {
			Z.start_file(*Name, zip::write::SimpleFileOptions::default()).unwrap();
			Z.write_all(Data).unwrap();
		}
		Z.finish().unwrap();

	}

	#[test]
	fn coreldraw_shows_the_drawing() {

		let P = temp("a.cdr");
		zip_file(&P, &[("mimetype", b"application/x-vnd.corel.zcf.draw.document+zip".to_vec()), ("previews/page1.png", png(18, 25, [255, 255, 255])), ("previews/thumbnail.png", png(34, 25, [200, 30, 30]))]);
		let Img = preview(&P).expect("picture");
		assert_eq!(Img.dimensions(), (34, 25));
		assert_eq!(Img.get_pixel(3, 3).0, [200, 30, 30, 255]);
		let Q = temp("b.cdr");
		zip_file(&Q, &[("previews/page1.png", png(18, 25, [255, 255, 255]))]);
		assert!(preview(&Q).is_none());
		let R = temp("c.cdr");
		zip_file(&R, &[("previews/page1.png", png(18, 25, [10, 10, 10]))]);
		assert_eq!(preview(&R).map(|i| i.dimensions()), Some((18, 25)));

	}

	#[test]
	fn other_zip_formats() {

		let P = temp("a.kra");
		zip_file(&P, &[("preview.png", png(8, 8, [1, 2, 3])), ("mergedimage.png", png(40, 30, [9, 9, 9]))]);
		assert_eq!(preview(&P).map(|i| i.dimensions()), Some((40, 30)));
		let Q = temp("a.procreate");
		zip_file(&Q, &[("Art/QuickLook/Thumbnail.png", png(12, 16, [9, 9, 9]))]);
		assert_eq!(preview(&Q).map(|i| i.dimensions()), Some((12, 16)));

	}

	#[test]
	fn xmp_thumbnail_in_postscript() {

		let Jpeg = {
			let mut Out = Vec::new();
			image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(20, 10, image::Rgb([0, 128, 255])))
				.write_to(&mut std::io::Cursor::new(&mut Out), image::ImageFormat::Jpeg)
				.unwrap();
			Out
		};
		let B64 = {
			const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
			let mut S = String::new();
			for (I, C) in Jpeg.chunks(3).enumerate() {
				let N = (C[0] as u32) << 16 | (*C.get(1).unwrap_or(&0) as u32) << 8 | *C.get(2).unwrap_or(&0) as u32;
				for K in 0..4 {
					S.push(if K <= C.len() { T[(N >> (18 - 6 * K) & 63) as usize] as char } else { '=' });
				}
				if I % 19 == 18 {
					S.push_str("&#xA;");
				}
			}
			S
		};
		let P = temp("a.eps");
		std::fs::write(&P, format!("%!PS-Adobe-3.1 EPSF-3.0\r<xmpGImg:image>{B64}</xmpGImg:image>\r%%EOF")).unwrap();
		assert!(sniff("eps", &std::fs::read(&P).unwrap()));
		assert_eq!(preview(&P).map(|I| I.dimensions()), Some((20, 10)));

	}

	#[test]
	fn dos_eps_palette_tiff() {

		let mut t = Vec::new();
		t.extend_from_slice(b"II*\0");
		let IfdAt = 8 + 4 + 1536;
		t.extend_from_slice(&(IfdAt as u32).to_le_bytes());
		t.extend_from_slice(&[1, 255, 2, 128]);
		let mut Map = vec![0u16; 768];
		Map[1] = 0xFF00;
		Map[256 + 2] = 0xFF00;
		for V in &Map {
			t.extend_from_slice(&V.to_le_bytes());
		}
		let Tags: [(u16, u16, u32, u32); 9] =
			[(256, 3, 1, 2), (257, 3, 1, 1), (258, 3, 1, 8), (259, 3, 1, 1), (262, 3, 1, 3), (273, 4, 1, 8), (277, 3, 1, 2), (279, 4, 1, 4), (320, 3, 768, 12)];
		t.extend_from_slice(&(Tags.len() as u16).to_le_bytes());
		for (Tag, Ty, N, V) in Tags {
			t.extend_from_slice(&Tag.to_le_bytes());
			t.extend_from_slice(&Ty.to_le_bytes());
			t.extend_from_slice(&N.to_le_bytes());
			t.extend_from_slice(&V.to_le_bytes());
		}
		t.extend_from_slice(&0u32.to_le_bytes());
		let Ps = b"%!PS-Adobe-3.0 EPSF-3.0\n%%EOF\n";
		let mut F = Vec::new();
		F.extend_from_slice(&DOS_EPS);
		for V in [32u32, Ps.len() as u32, 0, 0, 32 + Ps.len() as u32, t.len() as u32] {
			F.extend_from_slice(&V.to_le_bytes());
		}
		F.extend_from_slice(&[0xFF, 0xFF, 0, 0]);
		F.extend_from_slice(Ps);
		F.extend_from_slice(&t);
		let P = temp("b.eps");
		std::fs::write(&P, &F).unwrap();
		let Img = preview(&P).expect("picture");
		assert_eq!(Img.dimensions(), (2, 1));
		assert_eq!(Img.get_pixel(0, 0).0, [255, 0, 0, 255]);
		assert_eq!(Img.get_pixel(1, 0).0, [0, 255, 0, 128]);

	}

	#[test]
	fn sniffing() {

		assert!(sniff("cdr", b"PK\x03\x04rest"));
		assert!(!sniff("cdr", &[0, 5, 0x16, 7, 0, 2, 0, 0]));
		assert!(!sniff("ai", b"%PDF-1.6\n%"));
		assert!(sniff("eps", &[0xC5, 0xD0, 0xD3, 0xC6, 32, 0]));
		assert!(!sniff("eps", b"%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox"));
		assert!(!sniff("png", b"PK\x03\x04"));

	}

	#[test]
	fn base64_decodes() {

		assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
		assert_eq!(base64("aGVs\r\nbG8h").unwrap(), b"hello!");
		assert!(base64("a*b").is_none());

	}
}

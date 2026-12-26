use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use image::RgbaImage;

use crate::thumbs::Bgra;

mod matrix;

const RESOURCES_MAX: u64 = 64 << 20;
const PIXELS_MAX: u64 = 300_000 * 300_000;

pub fn handles(path: &Path) -> bool {

	let Ext = path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
	matches!(Ext.as_str(), "psd" | "psb" | "pdd")

}

pub fn thumbnail(path: &Path, Size: u32) -> Option<Bgra> {

	let file = File::open(path).ok()?;
	let Img = read(file, Size.max(16))?;
	Some(crate::look::decode::bgra_within(Img, Size.max(16)))

}

struct Header {
	psb: bool,
	channels: u16,
	height: u32,
	width: u32,
	depth: u16,
	mode: u16,
}

fn be16(B: &[u8]) -> u16 {
	u16::from_be_bytes([B[0], B[1]])
}

fn be32(B: &[u8]) -> u32 {
	u32::from_be_bytes([B[0], B[1], B[2], B[3]])
}

fn read_u32(R: &mut impl Read) -> Option<u32> {

	let mut B = [0u8; 4];
	R.read_exact(&mut B).ok()?;
	Some(u32::from_be_bytes(B))

}

fn read_u64(R: &mut impl Read) -> Option<u64> {

	let mut B = [0u8; 8];
	R.read_exact(&mut B).ok()?;
	Some(u64::from_be_bytes(B))

}

fn header(H: &[u8; 26]) -> Option<Header> {

	if &H[0..4] != b"8BPS" {
		return None;
	}
	let Version = be16(&H[4..6]);
	if Version != 1 && Version != 2 {
		return None;
	}
	let Hd = Header { psb: Version == 2, channels: be16(&H[12..14]), height: be32(&H[14..18]), width: be32(&H[18..22]), depth: be16(&H[22..24]), mode: be16(&H[24..26]) };
	let Fits = Hd.width != 0 && Hd.height != 0 && Hd.width <= 300_000u32 && Hd.height <= 300_000u32 && Hd.channels <= 56u16 && Hd.width as u64 * Hd.height as u64 <= PIXELS_MAX;
	Fits.then_some(Hd)

}

const WHOLE_MAX: u64 = 512 << 20;

pub fn whole(B: &[u8]) -> Option<RgbaImage> {

	let Hd = header(B.first_chunk()?)?;
	let Bytes = match Hd.depth {
		8 => 1usize,
		16 => 2,
		_ => return None,
	};
	let (Planes, Alpha) = match (Hd.mode, Hd.channels) {
		(1, C) if C >= 1 => (1usize, false),
		(3, 4) => (4, true),
		(3, C) if C >= 3 => (3, false),
		(4, C) if C >= 4 => (4, false),
		_ => return None,
	};
	if Hd.width as u64 * Hd.height as u64 * 4 > WHOLE_MAX {
		return None;
	}
	let (W, H) = (Hd.width as usize, Hd.height as usize);
	let mut Rest = &B[26..];
	for Wide in [false, false, Hd.psb] {
		let Len = if Wide { u64::from_be_bytes(*Rest.first_chunk()?) } else { u32::from_be_bytes(*Rest.first_chunk()?) as u64 };
		let From = if Wide { 8 } else { 4 };
		Rest = Rest.get(From..)?.get(usize::try_from(Len).ok()?..)?;
	}
	let Compression = be16(Rest.first_chunk::<2>()?);
	let Data = &Rest[2..];
	let RowBytes = W * Bytes;
	let mut Lens = Vec::new();
	let mut At = 0usize;
	if Compression == 1 {
		let Entry = if Hd.psb { 4 } else { 2 };
		At = (Hd.channels as usize).checked_mul(H)?.checked_mul(Entry)?;
		let Table = Data.get(..At)?;
		Lens = Table.chunks_exact(Entry).take(Planes * H).map(|E| if Entry == 4 { be32(E) as usize } else { be16(E) as usize }).collect();
	} else if Compression != 0 || Data.len() < Planes * H * RowBytes {
		return None;
	}
	let mut Out = vec![255u8; W * H * 4];
	let mut Row = vec![0u8; RowBytes];
	for P in 0..Planes {
		for Y in 0..H {
			let Len = if Compression == 1 { Lens[P * H + Y] } else { RowBytes };
			let Packed = Data.get(At..At.checked_add(Len)?)?;
			At += Len;
			if Compression == 1 {
				unpack_bits(Packed, &mut Row)?;
			} else {
				Row.copy_from_slice(Packed);
			}
			for (Px, V) in Out[Y * W * 4..(Y + 1) * W * 4].chunks_exact_mut(4).zip(Row.chunks_exact(Bytes)) {
				Px[P] = V[0];
			}
		}
	}
	for Px in Out.chunks_exact_mut(4) {
		if Planes == 1 {
			Px[1] = Px[0];
			Px[2] = Px[0];
		} else if Planes == 4 && !Alpha {
			let K = Px[3] as u32;
			for C in &mut Px[..3] {
				*C = (*C as u32 * K / 255) as u8;
			}
			Px[3] = 255;
		}
	}
	RgbaImage::from_raw(Hd.width, Hd.height, Out)

}

fn read(file: File, Size: u32) -> Option<RgbaImage> {

	let mut R = BufReader::with_capacity(64 << 10, file);
	let mut H = [0u8; 26];
	R.read_exact(&mut H).ok()?;
	let Hd = header(&H)?;
	let Len = read_u32(&mut R)? as i64;
	R.seek_relative(Len).ok()?;
	let Len = read_u32(&mut R)? as u64;
	let Res = if Len <= RESOURCES_MAX {
		let mut V = vec![0u8; Len as usize];
		R.read_exact(&mut V).ok()?;
		Some(V)
	} else {
		R.seek_relative(Len as i64).ok()?;
		None
	};
	let Res = Res.as_deref().map(resources).unwrap_or_default();
	let Len = if Hd.psb { read_u64(&mut R)? } else { read_u32(&mut R)? as u64 };
	R.seek_relative(i64::try_from(Len).ok()?).ok()?;
	if Res.merged != Some(false) {
		let Start = R.stream_position().ok()?;
		if let Some(Img) = merged(R.get_mut(), Start, &Hd, Size, Res.profile.as_deref()) {
			return Some(Img);
		}
	}
	Res.thumbnail

}

#[derive(Default)]
struct Resources {
	merged: Option<bool>,
	thumbnail: Option<RgbaImage>,
	profile: Option<Vec<u8>>,
}

fn resources(mut B: &[u8]) -> Resources {

	let mut Out = Resources::default();
	let mut Untagged = false;
	while B.len() >= 12 && &B[0..4] == b"8BIM" {
		let Id = be16(&B[4..6]);
		let NameLen = B[6] as usize;
		let mut At = 6 + ((NameLen + 2) & !1);
		if B.len() < At + 4 {
			break;
		}
		let Size = be32(&B[At..At + 4]) as usize;
		At += 4;
		let Some(Data) = B.get(At..At + Size) else { break };
		match Id {
			1039 if (128..=4 << 20).contains(&Size) && &Data[16..20] == b"RGB " => Out.profile = Some(Data.to_vec()),
			1041 => Untagged = Data.first() == Some(&1),
			1057 if Data.len() >= 5 => Out.merged = Some(Data[4] != 0),
			1036 | 1033 => {
				if let Some(Img) = thumbnail_resource(Data, Id == 1033) {
					Out.thumbnail = Some(Img);
				}
			}
			_ => {}
		}
		let Next = At + ((Size + 1) & !1);
		B = B.get(Next..).unwrap_or(&[]);
	}
	if Untagged {
		Out.profile = None;
	}
	Out

}

fn thumbnail_resource(D: &[u8], Bgr: bool) -> Option<RgbaImage> {

	if D.len() < 28 || be32(&D[0..4]) != 1 {
		return None;
	}
	let mut Img = image::load_from_memory_with_format(&D[28..], image::ImageFormat::Jpeg).ok()?.to_rgba8();
	if Bgr {
		for Px in Img.pixels_mut() {
			Px.0.swap(0, 2);
		}
	}
	Some(Img)

}

fn to_byte(Value: u16) -> u8 {
	((u32::from(Value) + 128) / 257) as u8
}

fn merged(F: &mut File, Start: u64, Hd: &Header, Size: u32, Profile: Option<&[u8]>) -> Option<RgbaImage> {

	let Bytes = match Hd.depth {
		8 => 1usize,
		16 => 2,
		_ => return None,
	};
	let Planes: usize = match (Hd.mode, Hd.channels) {
		(1, C) if C >= 1 => 1,
		(3, C) if C >= 3 => 3,
		(4, C) if C >= 4 => 4,
		_ => return None,
	};
	let (W, H) = (Hd.width as usize, Hd.height as usize);
	let Step = (W.max(H) / (Size as usize * 2)).max(1);
	let Detailed = Hd.mode == 3 && Bytes == 2 && (320..=2048).contains(&Size)
		&& W.max(H) > 2048 && W.max(H) <= 8192 && Profile.is_some_and(matrix::supported);
	let (Ow, Oh) = if Detailed {
		let Long = W.max(H);
		let Fit = |n: usize| ((n * 2048 + Long / 2) / Long).max(1);
		(Fit(W), Fit(H))
	} else {
		(W.div_ceil(Step), H.div_ceil(Step))
	};
	let RowBytes = W * Bytes;

	F.seek(SeekFrom::Start(Start)).ok()?;
	let mut C = [0u8; 2];
	F.read_exact(&mut C).ok()?;
	let Compression = be16(&C);
	let DataAt = Start + 2;
	let Channels = Hd.channels as usize;
	let Left = F.metadata().ok()?.len().saturating_sub(DataAt);
	let Rows: Box<dyn Fn(usize, usize) -> (u64, usize)> = match Compression {
		0 => Box::new(move |P, Y| (DataAt + ((P * H + Y) * RowBytes) as u64, RowBytes)),
		1 => {
			let Entry = if Hd.psb { 4 } else { 2 };
			let Count = Channels.checked_mul(H)?;
			let TableLen = Count.checked_mul(Entry)?;
			if TableLen as u64 > Left {
				return None;
			}
			let mut Table = vec![0u8; TableLen];
			let mut Br = BufReader::with_capacity(256 << 10, &mut *F);
			Br.read_exact(&mut Table).ok()?;
			let Lens: Vec<u32> = Table.chunks_exact(Entry).map(|E| if Entry == 4 { be32(E) } else { be16(E) as u32 }).collect();
			let mut Offsets = Vec::with_capacity(Planes * H);
			let mut At = DataAt + Table.len() as u64;
			for &L in Lens.iter().take(Planes * H) {
				Offsets.push(At);
				At += L as u64;
			}
			Box::new(move |P, Y| (Offsets[P * H + Y], Lens[P * H + Y] as usize))
		}
		_ => return None,
	};

	let Profile = Profile.filter(|_| Planes == 3);
	let Wide = Profile.is_some() && Bytes == 2;
	let mut Out = vec![0u8; Ow * Oh * Planes * if Wide { 2 } else { 1 }];
	let mut Packed = Vec::new();
	let mut Row = vec![0u8; RowBytes];
	let Samples = if Wide && Size >= 320 && H >= 2 * Oh && (Detailed || RowBytes * Oh * Planes <= 32 << 20) { 2 } else { 1 };
	let mut First = vec![0u16; Ow];
	for P in 0..Planes {
		for Oy in 0..Oh {
			for R in 0..Samples {
				let Y = (2 * (Oy * Samples + R) + 1) * H / (2 * Oh * Samples);
				let (At, Len) = Rows(P, Y);
				F.seek(SeekFrom::Start(At)).ok()?;
				if Compression == 0 {
					F.read_exact(&mut Row).ok()?;
				} else {
					if Len as u64 > Left {
						return None;
					}
					Packed.resize(Len, 0);
					F.read_exact(&mut Packed).ok()?;
					unpack_bits(&Packed, &mut Row)?;
				}
				if Samples == 2 && R == 0 {
					for (X, V) in First.iter_mut().enumerate() {
						*V = row_sample(&Row, Bytes, X, Ow);
					}
				}
			}
			for Ox in 0..Ow {
				let I = (Oy * Ow + Ox) * Planes + P;
				let mut Value = row_sample(&Row, Bytes, Ox, Ow);
				if Samples == 2 {
					Value = (u32::from(First[Ox]) + u32::from(Value)).div_ceil(2) as u16;
				}
				if Wide {
					Out[I * 2..I * 2 + 2].copy_from_slice(&Value.to_le_bytes());
				} else {
					Out[I] = if Bytes == 2 { to_byte(Value) } else { Value as u8 };
				}
			}
		}
	}

	if let Some(Icc) = Profile {
		if Wide && let Some(Img) = matrix::convert(Icc, &Out, Ow as u32, Oh as u32) {
			if Detailed && Size < 2048 {
				let Fit = |n: usize| ((n * Size as usize + W.max(H) / 2) / W.max(H)).max(1) as u32;
				return Some(image::imageops::resize(&Img, Fit(W), Fit(H), image::imageops::FilterType::CatmullRom));
			}
			return Some(Img);
		}
		if let Some(Rgba) = crate::pane_picture::profile_to_srgb(Icc, Ow as u32, Oh as u32, &Out, Hd.depth) {
			return RgbaImage::from_raw(Ow as u32, Oh as u32, Rgba);
		}
		if Wide {
			for I in 0..Out.len() / 2 {
				Out[I] = to_byte(u16::from_le_bytes([Out[2 * I], Out[2 * I + 1]]));
			}
			Out.truncate(Out.len() / 2);
		}
	}
	let mut Img = RgbaImage::new(Ow as u32, Oh as u32);
	for (Px, S) in Img.pixels_mut().zip(Out.chunks_exact(Planes)) {
		Px.0 = match Planes {
			1 => [S[0], S[0], S[0], 255],
			3 => [S[0], S[1], S[2], 255],
			_ => {
				let K = S[3] as u32;
				[(S[0] as u32 * K / 255) as u8, (S[1] as u32 * K / 255) as u8, (S[2] as u32 * K / 255) as u8, 255]
			}
		};
	}
	Some(Img)

}

fn row_sample(Row: &[u8], Bytes: usize, X: usize, Width: usize) -> u16 {

	let Source = Row.len() / Bytes;
	if Source == Width {
		return if Bytes == 1 { Row[X] as u16 } else { be16(&Row[2 * X..]) };
	}
	if Bytes == 2 && Source % Width != 0 {
		let (a, B) = (X * Source, (X + 1) * Source);
		let (Lo, Hi) = (a / Width, (B - 1) / Width);
		let Middle: u64 = Row[(Lo + 1) * 2..Hi * 2].chunks_exact(2).map(|V| u64::from(be16(V))).sum();
		let Sum = u64::from(be16(&Row[2 * Lo..])) * ((Lo + 1) * Width - a) as u64
			+ Middle * Width as u64
			+ u64::from(be16(&Row[2 * Hi..])) * (B - Hi * Width) as u64;
		return ((Sum + Source as u64 / 2) / Source as u64) as u16;
	}
	let Edge = |I| (I * Source + Width / 2) / Width;
	let (Start, End) = (Edge(X), Edge(X + 1));
	let Span = &Row[Start * Bytes..End * Bytes];
	let Sum: u64 = if Bytes == 1 {
		Span.iter().map(|&V| V as u64).sum()
	} else {
		Span.chunks_exact(2).map(|V| be16(V) as u64).sum()
	};
	let Count = (End - Start) as u64;
	((Sum + Count / 2) / Count) as u16

}

fn unpack_bits(Src: &[u8], Dst: &mut [u8]) -> Option<()> {

	let (mut I, mut O) = (0usize, 0usize);
	while O < Dst.len() && I < Src.len() {
		let n = Src[I] as i8;
		I += 1;
		if n >= 0 {
			let n = n as usize + 1;
			let S = Src.get(I..I + n)?;
			let Room = (Dst.len() - O).min(n);
			Dst[O..O + Room].copy_from_slice(&S[..Room]);
			I += n;
			O += Room;
		} else if n != -128 {
			let n = (1 - n as isize) as usize;
			let V = *Src.get(I)?;
			I += 1;
			let Room = (Dst.len() - O).min(n);
			Dst[O..O + Room].fill(V);
			O += Room;
		}
	}
	(O == Dst.len()).then_some(())

}

#[cfg(test)]
mod tests {
	use super::*;

	fn small(Mode: u16, Channels: u16, Depth: u16, Data: &[u8]) -> Vec<u8> {

		let mut V = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
		V.extend(Channels.to_be_bytes());
		V.extend(1u32.to_be_bytes());
		V.extend(2u32.to_be_bytes());
		V.extend(Depth.to_be_bytes());
		V.extend(Mode.to_be_bytes());
		V.extend([0; 12]);
		V.extend(Data);
		V

	}

	#[test]
	fn a_whole_picture_is_read_plain_and_packed() {

		let Px = |B: &[u8]| whole(B).map(|I| I.into_raw());
		assert_eq!(Px(&small(3, 3, 8, &[0, 0, 1, 2, 3, 4, 5, 6])), Some(vec![1, 3, 5, 255, 2, 4, 6, 255]));
		assert_eq!(Px(&small(3, 4, 8, &[0, 0, 1, 2, 3, 4, 5, 6, 7, 8])), Some(vec![1, 3, 5, 7, 2, 4, 6, 8]), "with transparency");
		assert_eq!(Px(&small(1, 1, 16, &[0, 0, 9, 1, 8, 2])), Some(vec![9, 9, 9, 255, 8, 8, 8, 255]));
		assert_eq!(Px(&small(4, 4, 8, &[0, 0, 255, 0, 255, 0, 255, 0, 255, 255])), Some(vec![255, 255, 255, 255, 0, 0, 0, 255]));
		assert_eq!(Px(&small(3, 3, 8, &[0, 1, 0, 3, 0, 2, 0, 2, 1, 7, 8, 255, 4, 255, 5])), Some(vec![7, 4, 5, 255, 8, 4, 5, 255]));

	}

	#[test]
	fn a_damaged_file_is_no_picture_and_no_panic() {

		let mut Huge = small(3, 3, 8, &[])[..30].to_vec();
		Huge.extend(u32::MAX.to_be_bytes());
		assert_eq!(Huge.len(), 34);
		assert!(whole(&Huge).is_none());
		for Good in [small(3, 3, 8, &[0, 0, 1, 2, 3, 4, 5, 6]), small(3, 3, 8, &[0, 1, 0, 3, 0, 2, 0, 2, 1, 7, 8, 255, 4, 255, 5])] {
			for End in 0..Good.len() {
				assert!(whole(&Good[..End]).is_none(), "cut at {End}");
			}
			for At in 0..Good.len() {
				for V in [0, 1, 127, 128, 255] {
					let mut Bad = Good.clone();
					Bad[At] = V;
					let _ = whole(&Bad);
				}
			}
		}

	}

	#[test]
	fn sampled_rows_keep_low_bytes_and_cover_the_last_column() {

		let Row = [0, 30, 60, 100, 255];
		assert_eq!(row_sample(&Row, 1, 0, 2), 30);
		assert_eq!(row_sample(&Row, 1, 1, 2), 178);
		assert_eq!(row_sample(&[0, 255, 1, 1], 2, 0, 1), 256);
		assert_eq!(row_sample(&vec![255; 600_000], 2, 0, 1), 65535);

	}

	#[test]
	fn a_shared_16_bit_column_contributes_to_both_pixels() {

		let Row = [0, 0, 255, 255, 0, 0];
		assert_eq!(row_sample(&Row, 2, 0, 2), 21845);
		assert_eq!(row_sample(&Row, 2, 1, 2), 21845);
		let White = vec![255; 600_000];
		assert_eq!(row_sample(&White, 2, 0, 7), 65535);
		assert_eq!(row_sample(&White, 2, 6, 7), 65535);

	}

	#[test]
	fn packbits() {

		let Src = [0xFE, 0xAA, 0x02, 0x80, 0x00, 0x2A, 0xFD, 0xAA, 0x03, 0x80, 0x00, 0x2A, 0x22, 0xF7, 0xAA];
		let Want = [0xAA, 0xAA, 0xAA, 0x80, 0x00, 0x2A, 0xAA, 0xAA, 0xAA, 0xAA, 0x80, 0x00, 0x2A, 0x22, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA];
		let mut Dst = [0u8; 24];
		assert!(unpack_bits(&Src, &mut Dst).is_some());
		assert_eq!(Dst, Want);

	}

	fn tiny_psd(MergedFlag: Option<bool>) -> Vec<u8> {

		let mut V = Vec::new();
		V.extend_from_slice(b"8BPS");
		V.extend_from_slice(&1u16.to_be_bytes());
		V.extend_from_slice(&[0; 6]);
		V.extend_from_slice(&3u16.to_be_bytes());
		V.extend_from_slice(&2u32.to_be_bytes());
		V.extend_from_slice(&3u32.to_be_bytes());
		V.extend_from_slice(&8u16.to_be_bytes());
		V.extend_from_slice(&3u16.to_be_bytes());
		V.extend_from_slice(&0u32.to_be_bytes());
		let mut Res = Vec::new();
		if let Some(M) = MergedFlag {
			Res.extend_from_slice(b"8BIM");
			Res.extend_from_slice(&1057u16.to_be_bytes());
			Res.extend_from_slice(&[0, 0]);
			Res.extend_from_slice(&6u32.to_be_bytes());
			Res.extend_from_slice(&[0, 0, 0, 1, M as u8, 0]);
		}
		V.extend_from_slice(&(Res.len() as u32).to_be_bytes());
		V.extend_from_slice(&Res);
		V.extend_from_slice(&0u32.to_be_bytes());
		V.extend_from_slice(&1u16.to_be_bytes());
		let Planes: [[[u8; 3]; 2]; 3] = [[[255, 0, 0], [10, 20, 30]], [[0, 255, 0], [40, 50, 60]], [[0, 0, 255], [70, 80, 90]]];
		for _ in 0..6 {
			V.extend_from_slice(&4u16.to_be_bytes());
		}
		for P in Planes {
			for Row in P {
				V.push(2);
				V.extend_from_slice(&Row);
			}
		}
		V

	}

	fn decode(Bytes: &[u8]) -> Option<RgbaImage> {

		static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
		let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
		let Dir = std::env::temp_dir().join(format!("fw-psd-test-{}-{n}", std::process::id()));
		std::fs::write(&Dir, Bytes).unwrap();
		let R = read(File::open(&Dir).unwrap(), 512);
		let _ = std::fs::remove_file(&Dir);
		R

	}

	#[test]
	fn a_header_asking_for_huge_buffers_is_refused() {
		for (Channels, Height, Width) in [(65_535u16, 1_000_000u32, 1u32), (56, 300_000, 300_000), (3, 1, 4_000_000_000)] {
			let mut V = Vec::new();
			V.extend_from_slice(b"8BPS");
			V.extend_from_slice(&2u16.to_be_bytes());
			V.extend_from_slice(&[0; 6]);
			V.extend_from_slice(&Channels.to_be_bytes());
			V.extend_from_slice(&Height.to_be_bytes());
			V.extend_from_slice(&Width.to_be_bytes());
			V.extend_from_slice(&8u16.to_be_bytes());
			V.extend_from_slice(&3u16.to_be_bytes());
			V.extend_from_slice(&[0; 4]);
			V.extend_from_slice(&[0; 4]);
			V.extend_from_slice(&[0; 8]);
			V.extend_from_slice(&1u16.to_be_bytes());
			V.extend_from_slice(&[0; 16]);
			assert!(decode(&V).is_none());
		}
	}

	#[test]
	fn merged_rgb_uses_the_profile_unless_marked_untagged() {

		let Png = png::Decoder::new(std::io::Cursor::new(include_bytes!("../tests/data/linear16.png"))).read_info().unwrap();
		let Icc = Png.info().icc_profile.as_deref().unwrap();
		for (Version, Depth) in [(1u16, 8u16), (2, 16)] {
			for Untagged in [false, true] {
				let mut Res = b"8BIM\x04\x11\0\0\0\0\0\x01".to_vec();
				Res.extend([Untagged as u8, 0]);
				Res.extend_from_slice(b"8BIM\x04\x0f\0\0");
				Res.extend_from_slice(&(Icc.len() as u32).to_be_bytes());
				Res.extend_from_slice(Icc);
				if Icc.len() % 2 != 0 {
					Res.push(0);
				}
				let mut V = tiny_psd(None);
				V.truncate(30);
				V[4..6].copy_from_slice(&Version.to_be_bytes());
				V[22..24].copy_from_slice(&Depth.to_be_bytes());
				V.extend_from_slice(&(Res.len() as u32).to_be_bytes());
				V.extend(Res);
				V.extend(vec![0; if Version == 2 { 8 } else { 4 }]);
				V.extend([0, 0]);
				for Sample in [128, 64, 32] {
					for _ in 0..6 {
						V.push(Sample);
						if Depth == 16 {
							V.push(0);
						}
					}
				}
				if Depth == 16 {
					let First = V.len() - 36;
					V[First..First + 6].copy_from_slice(&[0, 0, 0, 255, 255, 0]);
				}
				let Img = decode(&V).unwrap();
				if Depth == 16 && Untagged {
					assert_eq!(Img.get_pixel(0, 0)[0], 0);
					assert_eq!(Img.get_pixel(1, 0)[0], 1);
					assert_eq!(Img.get_pixel(2, 0)[0], 254);
				}
				if Depth == 16 && !Untagged {
					assert!(Img.get_pixel(0, 0)[0] <= 2);
					assert!(Img.get_pixel(1, 0)[0].abs_diff(13) <= 2);
				}
				let Px = Img.get_pixel(2, 1).0;
				if Untagged {
					assert_eq!(Px, [128, 64, 32, 255]);
				} else {
					assert!(Px[0].abs_diff(188) <= 2 && Px[1].abs_diff(137) <= 2 && Px[2].abs_diff(99) <= 2, "{Px:?}");
				}
			}
		}

	}

	#[test]
	fn merged_rle_rgb() {

		let Img = decode(&tiny_psd(Some(true))).unwrap();
		assert_eq!(Img.dimensions(), (3, 2));
		assert_eq!(Img.get_pixel(0, 0).0, [255, 0, 0, 255]);
		assert_eq!(Img.get_pixel(1, 0).0, [0, 255, 0, 255]);
		assert_eq!(Img.get_pixel(2, 1).0, [30, 60, 90, 255]);

	}

	#[test]
	fn no_real_merged_data_and_no_thumbnail() {

		assert!(decode(&tiny_psd(Some(false))).is_none());
		assert!(decode(&tiny_psd(None)).is_some());

	}
}

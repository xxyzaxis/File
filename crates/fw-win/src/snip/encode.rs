use std::io::Cursor;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};

use super::frame::Frame;

fn put_u16(V: &mut Vec<u8>, X: u16) {
	V.extend_from_slice(&X.to_le_bytes());
}

fn put_u32(V: &mut Vec<u8>, X: u32) {
	V.extend_from_slice(&X.to_le_bytes());
}

fn put_i32(V: &mut Vec<u8>, X: i32) {
	V.extend_from_slice(&X.to_le_bytes());
}

fn info_header(V: &mut Vec<u8>, Size: u32, F: &Frame, Bits: u16, Compression: u32, ImageBytes: u32) {

	put_u32(V, Size);
	put_i32(V, F.width as i32);
	put_i32(V, F.height as i32);
	put_u16(V, 1);
	put_u16(V, Bits);
	put_u32(V, Compression);
	put_u32(V, ImageBytes);
	put_i32(V, 3780i32);
	put_i32(V, 3780i32);
	put_u32(V, 0);
	put_u32(V, 0);

}

pub fn dib(F: &Frame) -> Vec<u8> {

	if !F.is_consistent() {
		return Vec::new();
	}
	let (W, H) = (F.width as usize, F.height as usize);
	let Stride = (W * 3).div_ceil(4) * 4;
	let mut V = Vec::with_capacity(40 + Stride * H);
	info_header(&mut V, 40, F, 24, 0u32, (Stride * H) as u32);
	for Y in (0..H).rev() {
		let Row = &F.bgra[Y * W * 4..(Y + 1) * W * 4];
		for Px in Row.as_chunks::<4>().0 {
			V.extend_from_slice(&Px[..3]);
		}
		V.resize(V.len() + (Stride - W * 3), 0);
	}
	V

}

pub fn dibv5(F: &Frame) -> Vec<u8> {

	if !F.is_consistent() {
		return Vec::new();
	}
	let (W, H) = (F.width as usize, F.height as usize);
	let mut V = Vec::with_capacity(124 + W * H * 4);
	info_header(&mut V, 124, F, 32, 3u32, (W * H * 4) as u32);
	put_u32(&mut V, 0x00FF_0000);
	put_u32(&mut V, 0x0000_FF00);
	put_u32(&mut V, 0x0000_00FF);
	put_u32(&mut V, 0xFF00_0000);
	put_u32(&mut V, 0x7352_4742u32);
	V.extend_from_slice(&[0u8; 36]);
	put_u32(&mut V, 0);
	put_u32(&mut V, 0);
	put_u32(&mut V, 0);
	put_u32(&mut V, 4u32);
	put_u32(&mut V, 0);
	put_u32(&mut V, 0);
	put_u32(&mut V, 0);
	debug_assert_eq!(V.len(), 124);
	for Y in (0..H).rev() {
		V.extend_from_slice(&F.bgra[Y * W * 4..(Y + 1) * W * 4]);
	}
	V

}

pub fn png(F: &Frame) -> Vec<u8> {

	if !F.is_consistent() {
		return Vec::new();
	}
	let mut Rgb = Vec::with_capacity(F.bgra.len() / 4 * 3);
	for Px in F.bgra.as_chunks::<4>().0 {
		Rgb.extend_from_slice(&[Px[2], Px[1], Px[0]]);
	}
	let mut Out = Cursor::new(Vec::with_capacity(Rgb.len() / 3));
	let Enc = PngEncoder::new_with_quality(&mut Out, CompressionType::Fast, FilterType::Sub);
	if Enc.write_image(&Rgb, F.width, F.height, ExtendedColorType::Rgb8).is_err() {
		return Vec::new();
	}
	Out.into_inner()

}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Formats {
	pub dib: Vec<u8>,
	pub dibv5: Vec<u8>,
	pub png: Vec<u8>,
}

impl Formats {
	pub fn of(F: &Frame) -> Formats {
		Formats { dib: dib(F), dibv5: dibv5(F), png: png(F) }
	}

	pub fn is_complete(&self) -> bool {
		!self.dib.is_empty() && !self.dibv5.is_empty() && !self.png.is_empty()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn sample(W: u32, H: u32) -> Frame {

		let mut V = Vec::new();
		for Y in 0..H {
			for X in 0..W {
				V.extend_from_slice(&[(X * 7 + 1) as u8, (Y * 13 + 2) as u8, (X * 3 + Y * 5 + 3) as u8, 255]);
			}
		}
		Frame { width: W, height: H, bgra: V }

	}

	fn u16_at(b: &[u8], At: usize) -> u16 {
		u16::from_le_bytes([b[At], b[At + 1]])
	}
	fn u32_at(b: &[u8], At: usize) -> u32 {
		u32::from_le_bytes([b[At], b[At + 1], b[At + 2], b[At + 3]])
	}
	fn i32_at(b: &[u8], At: usize) -> i32 {
		u32_at(b, At) as i32
	}

	fn as_bmp_file(Dib: &[u8], PixelOffset: usize) -> Vec<u8> {

		let mut V = b"BM".to_vec();
		V.extend_from_slice(&((14 + Dib.len()) as u32).to_le_bytes());
		V.extend_from_slice(&[0, 0, 0, 0]);
		V.extend_from_slice(&((14 + PixelOffset) as u32).to_le_bytes());
		V.extend_from_slice(Dib);
		V

	}

	fn rgb_of(F: &Frame, X: u32, Y: u32) -> [u8; 3] {

		let P = F.pixel(X, Y);
		[P[2], P[1], P[0]]

	}

	#[test]
	fn the_dib_has_the_old_header_24_bits_and_rows_padded_to_four_bytes() {

		let F = sample(5, 3);
		let D = dib(&F);
		assert_eq!(u32_at(&D, 0), 40);
		assert_eq!((i32_at(&D, 4), i32_at(&D, 8)), (5, 3), "positive height: bottom-up");
		assert_eq!((u16_at(&D, 12), u16_at(&D, 14)), (1, 24));
		assert_eq!(u32_at(&D, 16), 0, "BI_RGB");
		let Stride = 16;
		assert_eq!(u32_at(&D, 20) as usize, Stride * 3);
		assert_eq!(D.len(), 40 + Stride * 3);
		assert_eq!(&D[40..43], &F.pixel(0, 2)[..3]);
		assert_eq!(D[40 + 15], 0, "the padding byte");
		assert_eq!(&D[40 + Stride..40 + Stride + 3], &F.pixel(0, 1)[..3]);

	}

	#[test]
	fn the_dib_decodes_to_the_same_picture() {
		for (W, H) in [(1, 1), (2, 2), (5, 3), (17, 9), (64, 48)] {
			let F = sample(W, H);
			let Bmp = as_bmp_file(&dib(&F), 40);
			let Img = image::load_from_memory_with_format(&Bmp, image::ImageFormat::Bmp).unwrap().to_rgb8();
			assert_eq!((Img.width(), Img.height()), (W, H));
			for Y in 0..H {
				for X in 0..W {
					assert_eq!(Img.get_pixel(X, Y).0, rgb_of(&F, X, Y), "{W}x{H} at {X},{Y}");
				}
			}
		}
	}

	#[test]
	fn the_dibv5_has_the_v5_header_the_masks_and_the_srgb_space() {

		let F = sample(4, 2);
		let D = dibv5(&F);
		assert_eq!(u32_at(&D, 0), 124);
		assert_eq!((i32_at(&D, 4), i32_at(&D, 8)), (4, 2));
		assert_eq!((u16_at(&D, 12), u16_at(&D, 14)), (1, 32));
		assert_eq!(u32_at(&D, 16), 3, "BI_BITFIELDS");
		assert_eq!(u32_at(&D, 20), 4 * 2 * 4);
		assert_eq!((u32_at(&D, 40), u32_at(&D, 44), u32_at(&D, 48), u32_at(&D, 52)), (0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000));
		assert_eq!(&D[56..60], b"BGRs", "LCS_sRGB, little-endian");
		assert_eq!(u32_at(&D, 108), 4);
		assert_eq!(D.len(), 124 + 4 * 2 * 4);
		assert_eq!(&D[124..128], &F.pixel(0, 1));
		assert_eq!(&D[124 + 16..124 + 20], &F.pixel(0, 0));

	}

	#[test]
	fn the_dibv5_decodes_to_the_same_picture() {
		for (W, H) in [(1, 1), (3, 2), (17, 9), (64, 48)] {
			let F = sample(W, H);
			let Bmp = as_bmp_file(&dibv5(&F), 124);
			let Img = image::load_from_memory_with_format(&Bmp, image::ImageFormat::Bmp).unwrap().to_rgba8();
			assert_eq!((Img.width(), Img.height()), (W, H));
			for Y in 0..H {
				for X in 0..W {
					let Want = rgb_of(&F, X, Y);
					let Got = Img.get_pixel(X, Y).0;
					assert_eq!(&Got[..3], &Want, "{W}x{H} at {X},{Y}");
					assert_eq!(Got[3], 255);
				}
			}
		}
	}

	#[test]
	fn the_dibv5_pixels_read_back_by_hand_equal_the_frame() {

		let F = sample(6, 4);
		let D = dibv5(&F);
		for Y in 0..4u32 {
			for X in 0..6u32 {
				let Row = 3 - Y;
				let At = 124 + ((Row * 6 + X) * 4) as usize;
				let Px = u32_at(&D, At);
				let (R, G, b, a) = ((Px >> 16) as u8, (Px >> 8) as u8, Px as u8, (Px >> 24) as u8);
				let Want = F.pixel(X, Y);
				assert_eq!([b, G, R, a], Want);
			}
		}

	}

	#[test]
	fn the_png_decodes_to_the_same_picture() {
		for (W, H) in [(1, 1), (7, 5), (64, 48), (300, 200)] {
			let F = sample(W, H);
			let Bytes = png(&F);
			assert_eq!(&Bytes[..8], b"\x89PNG\r\n\x1a\n");
			let Img = image::load_from_memory_with_format(&Bytes, image::ImageFormat::Png).unwrap().to_rgb8();
			assert_eq!((Img.width(), Img.height()), (W, H));
			for Y in 0..H {
				for X in 0..W {
					assert_eq!(Img.get_pixel(X, Y).0, rgb_of(&F, X, Y), "{W}x{H} at {X},{Y}");
				}
			}
		}
	}

	#[test]
	fn an_inconsistent_frame_makes_nothing() {

		let Bad = Frame { width: 4, height: 4, bgra: vec![0; 10] };
		assert!(dib(&Bad).is_empty() && dibv5(&Bad).is_empty() && png(&Bad).is_empty());
		assert!(!Formats::of(&Bad).is_complete());
		let Empty = Frame { width: 0, height: 0, bgra: Vec::new() };
		assert!(dib(&Empty).is_empty());
		assert!(Formats::of(&sample(3, 3)).is_complete());

	}

	#[test]
	fn a_full_screen_picture_is_made_in_reasonable_time_and_size() {

		let F = sample(1920, 1080);
		let T = std::time::Instant::now();
		let Formats = Formats::of(&F);
		let Took = T.elapsed();
		assert!(Formats.is_complete());
		assert_eq!(Formats.dib.len(), 40 + 1920 * 3 * 1080);
		assert_eq!(Formats.dibv5.len(), 124 + 1920 * 4 * 1080);
		assert!(Took.as_secs() < 30, "{Took:?}");

	}
}

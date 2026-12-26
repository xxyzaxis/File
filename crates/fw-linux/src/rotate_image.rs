use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};

const MAX_JPEG: u64 = 512 * 1024 * 1024;

fn ext_of(path: &Path) -> String {
	path.extension().map(|E| E.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn is_jpeg(path: &Path) -> bool {
	matches!(ext_of(path).as_str(), "jpg" | "jpeg" | "jfif" | "jpe")
}

pub fn can_rotate(path: &Path) -> bool {
	is_jpeg(path) || matches!(ext_of(path).as_str(), "png" | "bmp" | "gif")
}

pub fn next_orientation(Cur: u16, Clockwise: bool) -> u16 {

	const CW: [(u16, u16); 8] = [(1, 6), (6, 3), (3, 8), (8, 1), (2, 7), (7, 4), (4, 5), (5, 2)];
	let Cur = if (1..=8).contains(&Cur) { Cur } else { 1 };
	if Clockwise {
		CW.iter().find(|(A, _)| *A == Cur).map_or(6, |(_, B)| *B)
	} else {
		CW.iter().find(|(_, B)| *B == Cur).map_or(8, |(A, _)| *A)
	}

}

#[derive(Debug, PartialEq)]
enum Note {
	At { at: usize, little: bool, value: u16 },
	Missing,
	NoExif,
}

fn u16_at(D: &[u8], At: usize, Little: bool) -> Option<u16> {

	let B: [u8; 2] = D.get(At..At + 2)?.try_into().ok()?;
	Some(if Little { u16::from_le_bytes(B) } else { u16::from_be_bytes(B) })

}

fn u32_at(D: &[u8], At: usize, Little: bool) -> Option<u32> {

	let B: [u8; 4] = D.get(At..At + 4)?.try_into().ok()?;
	Some(if Little { u32::from_le_bytes(B) } else { u32::from_be_bytes(B) })

}

fn find_note(Data: &[u8]) -> Result<Note> {

	ensure!(Data.starts_with(&[0xFF, 0xD8]), "this is not a JPEG file");
	let mut Pos = 2;
	while Pos + 4 <= Data.len() {
		ensure!(Data[Pos] == 0xFF, "the JPEG file is damaged");
		let Marker = Data[Pos + 1];
		if Marker == 0xFF {
			Pos += 1;
			continue;
		}
		if Marker == 0x01 || (0xD0..=0xD9).contains(&Marker) {
			Pos += 2;
			continue;
		}
		if Marker == 0xDA {
			break;
		}
		let Len = u16_at(Data, Pos + 2, false).context("the JPEG file is damaged")? as usize;
		ensure!(Len >= 2 && Pos + 2 + Len <= Data.len(), "the JPEG file is damaged");
		let Body = &Data[Pos + 4..Pos + 2 + Len];
		if Marker == 0xE1 && Body.starts_with(b"Exif\0\0") {
			return exif_note(Data, Pos + 4 + 6, Pos + 2 + Len);
		}
		Pos += 2 + Len;
	}
	Ok(Note::NoExif)

}

fn exif_note(Data: &[u8], Start: usize, End: usize) -> Result<Note> {

	let Tiff = &Data[Start..End];
	let Little = match Tiff.get(..2) {
		Some(b"II") => true,
		Some(b"MM") => false,
		_ => bail!("the EXIF part of the JPEG file is damaged"),
	};
	ensure!(u16_at(Tiff, 2, Little) == Some(42), "the EXIF part of the JPEG file is damaged");
	let Ifd = u32_at(Tiff, 4, Little).context("the EXIF part of the JPEG file is damaged")? as usize;
	let Count = u16_at(Tiff, Ifd, Little).context("the EXIF part of the JPEG file is damaged")? as usize;
	for I in 0..Count {
		let Entry = Ifd + 2 + I * 12;
		let Tag = u16_at(Tiff, Entry, Little).context("the EXIF part of the JPEG file is damaged")?;
		if Tag == 0x0112 {
			ensure!(u16_at(Tiff, Entry + 2, Little) == Some(3) && u32_at(Tiff, Entry + 4, Little) == Some(1), "the orientation of the JPEG file is not in a form that can be changed");
			let Value = u16_at(Tiff, Entry + 8, Little).context("the EXIF part of the JPEG file is damaged")?;
			return Ok(Note::At { at: Start + Entry + 8, little: Little, value: Value });
		}
	}
	Ok(Note::Missing)

}

fn new_exif_segment(Orientation: u16) -> Vec<u8> {

	let mut S = vec![0xFF, 0xE1, 0x00, 34];
	S.extend_from_slice(b"Exif\0\0");
	S.extend_from_slice(b"MM\0\x2A\0\0\0\x08");
	S.extend_from_slice(&[0, 1]);
	S.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1]);
	S.extend_from_slice(&Orientation.to_be_bytes());
	S.extend_from_slice(&[0, 0]);
	S.extend_from_slice(&[0, 0, 0, 0]);
	S

}

fn turn_jpeg(Data: Vec<u8>, Clockwise: bool) -> Result<Vec<u8>> {
	match find_note(&Data)? {
		Note::At { at: At, little: Little, value: Value } => {
			let New = next_orientation(Value, Clockwise);
			let Bytes = if Little { New.to_le_bytes() } else { New.to_be_bytes() };
			let mut Data = Data;
			Data[At..At + 2].copy_from_slice(&Bytes);
			Ok(Data)
		}
		Note::Missing => bail!("this JPEG has EXIF information with no orientation, and cannot be turned without changing its picture"),
		Note::NoExif => {
			let Segment = new_exif_segment(next_orientation(1, Clockwise));
			let mut At = 2;
			if Data.get(2..4) == Some(&[0xFF, 0xE0]) {
				let Len = u16_at(&Data, 4, false).context("the JPEG file is damaged")? as usize;
				ensure!(Len >= 2 && 4 + Len <= Data.len(), "the JPEG file is damaged");
				At = 4 + Len;
			}
			let mut Out = Vec::with_capacity(Data.len() + Segment.len());
			Out.extend_from_slice(&Data[..At]);
			Out.extend_from_slice(&Segment);
			Out.extend_from_slice(&Data[At..]);
			Ok(Out)
		}
	}
}

#[cfg(test)]
fn orientation_of(Data: &[u8]) -> Result<u16> {
	Ok(match find_note(Data)? {
		Note::At { value: Value, .. } => Value,
		_ => 1,
	})
}

fn scratch_next_to(path: &Path) -> Result<(PathBuf, std::fs::File)> {

	use std::hash::{BuildHasher, Hasher};
	let Dir = path.parent().context("the file has no folder")?;
	for _ in 0..32 {
		let N = std::collections::hash_map::RandomState::new().build_hasher().finish();
		let Tmp = Dir.join(format!(".foldwick-rotate-{N:016x}"));
		match std::fs::OpenOptions::new().write(true).create_new(true).open(&Tmp) {
			Ok(F) => return Ok((Tmp, F)),
			Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => continue,
			Err(E) => return Err(E.into()),
		}
	}
	bail!("a place for the new file could not be made")

}

fn replace_with(path: &Path, write: impl FnOnce(&mut std::fs::File) -> Result<()>) -> Result<()> {

	let Permissions = std::fs::metadata(path)?.permissions();
	let (Tmp, mut File) = scratch_next_to(path)?;
	let Done = (|| -> Result<()> {
		write(&mut File)?;
		File.flush()?;
		File.sync_all()?;
		drop(File);
		std::fs::set_permissions(&Tmp, Permissions)?;
		std::fs::rename(&Tmp, path)?;
		Ok(())
	})();
	if Done.is_err() {
		let _ = std::fs::remove_file(&Tmp);
	}
	Done

}

fn turn_pixels(path: &Path, Clockwise: bool) -> Result<()> {

	use image::{ImageDecoder, ImageFormat};
	let Format = match ext_of(path).as_str() {
		"png" => ImageFormat::Png,
		"bmp" => ImageFormat::Bmp,
		"gif" => ImageFormat::Gif,
		_ => bail!("this kind of file cannot be turned"),
	};
	if Format == ImageFormat::Gif {
		use image::AnimationDecoder;
		let Decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(std::fs::File::open(path)?))?;
		ensure!(Decoder.into_frames().take(2).count() < 2, "an animated GIF cannot be turned");
	}
	let Decoder = image::ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
	image::Limits::default().reserve(Decoder.total_bytes())?;
	let Img = image::DynamicImage::from_decoder(Decoder)?;
	let Turned = if Clockwise { Img.rotate90() } else { Img.rotate270() };
	replace_with(path, |F| {
		let mut Out = std::io::BufWriter::new(&mut *F);
		Turned.write_to(&mut Out, Format)?;
		Out.flush()?;
		Ok(())
	})

}

pub fn rotate(path: &Path, Clockwise: bool) -> Result<()> {

	ensure!(can_rotate(path), "this kind of file cannot be turned");
	let path = std::fs::canonicalize(path)?;
	ensure!(std::fs::metadata(&path)?.is_file(), "this is not a file");
	if is_jpeg(&path) {
		ensure!(std::fs::metadata(&path)?.len() <= MAX_JPEG, "this JPEG file is too big to be turned");
		let Data = std::fs::read(&path)?;
		let Turned = turn_jpeg(Data, Clockwise)?;
		replace_with(&path, |F| Ok(F.write_all(&Turned)?))
	} else {
		turn_pixels(&path, Clockwise)
	}

}

#[cfg(test)]
mod tests {
	use super::*;
	use image::{GenericImageView, ImageDecoder, Rgb, RgbImage};

	struct Scratch(PathBuf);

	impl Scratch {
		fn new(Name: &str) -> Self {

			let Dir = std::env::temp_dir().join(format!("fw-rotate-{Name}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&Dir);
			std::fs::create_dir_all(&Dir).unwrap();
			Self(Dir)

		}

		fn file(&self, Name: &str) -> PathBuf {
			self.0.join(Name)
		}
	}

	impl Drop for Scratch {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	fn picture() -> RgbImage {
		RgbImage::from_fn(4, 2, |X, _| if X < 2 { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) })
	}

	fn jpeg_bytes() -> Vec<u8> {

		let mut Out = Vec::new();
		picture().write_to(&mut std::io::Cursor::new(&mut Out), image::ImageFormat::Jpeg).unwrap();
		Out

	}

	fn decoder_says(path: &Path) -> image::metadata::Orientation {

		let mut D = image::ImageReader::open(path).unwrap().with_guessed_format().unwrap().into_decoder().unwrap();
		D.orientation().unwrap()

	}

	#[test]
	fn the_orientations_follow_each_other_both_ways() {

		assert_eq!(next_orientation(1, true), 6);
		assert_eq!(next_orientation(6, true), 3);
		assert_eq!(next_orientation(3, true), 8);
		assert_eq!(next_orientation(8, true), 1);
		assert_eq!(next_orientation(1, false), 8);
		assert_eq!(next_orientation(6, false), 1);
		assert_eq!(next_orientation(2, true), 7);
		assert_eq!(next_orientation(0, true), 6, "what is no orientation counts as 1");
		for Start in 1..=8u16 {
			let mut O = Start;
			for _ in 0..4 {
				O = next_orientation(O, true);
			}
			assert_eq!(O, Start, "four turns are none");
			assert_eq!(next_orientation(next_orientation(Start, true), false), Start);
		}

	}

	#[test]
	fn the_kinds_that_are_offered() {

		for Yes in ["a.jpg", "a.JPEG", "a.jfif", "a.jpe", "a.png", "a.BMP", "a.gif"] {
			assert!(can_rotate(Path::new(Yes)), "{Yes}");
		}
		for No in ["a.webp", "a.ico", "a.tif", "a.heic", "a.txt", "a"] {
			assert!(!can_rotate(Path::new(No)), "{No}");
		}

	}

	#[test]
	fn a_jpeg_with_no_exif_gets_one_and_its_picture_is_not_touched() {

		let S = Scratch::new("noexif");
		let (path, Original) = (S.file("a.jpg"), jpeg_bytes());
		assert_eq!(find_note(&Original).unwrap(), Note::NoExif);
		std::fs::write(&path, &Original).unwrap();
		rotate(&path, true).unwrap();
		let After = std::fs::read(&path).unwrap();
		assert_eq!(orientation_of(&After).unwrap(), 6);
		assert_eq!(decoder_says(&path), image::metadata::Orientation::Rotate90);
		assert_eq!(After.len(), Original.len() + 36);
		let At = if Original[2..4] == [0xFF, 0xE0] { 4 + u16::from_be_bytes([Original[4], Original[5]]) as usize } else { 2 };
		assert_eq!([&After[..At], &After[At + 36..]].concat(), Original, "taking the new part out gives the old file");
		let mut Shown = image::open(&path).unwrap();
		assert_eq!(Shown.dimensions(), (4, 2), "the data is as it was");
		Shown.apply_orientation(decoder_says(&path));
		assert_eq!(Shown.dimensions(), (2, 4), "shown by the note, it stands");
		rotate(&path, true).unwrap();
		assert_eq!(orientation_of(&std::fs::read(&path).unwrap()).unwrap(), 3);
		rotate(&path, false).unwrap();
		rotate(&path, false).unwrap();
		assert_eq!(orientation_of(&std::fs::read(&path).unwrap()).unwrap(), 1);
		assert_eq!(std::fs::read(&path).unwrap().len(), Original.len() + 36, "the file did not grow again");

	}

	fn jpeg_with_exif(Little: bool, Orientation: u16) -> Vec<u8> {

		let (U16b, U32b): (fn(u16) -> [u8; 2], fn(u32) -> [u8; 4]) = if Little { (u16::to_le_bytes, u32::to_le_bytes) } else { (u16::to_be_bytes, u32::to_be_bytes) };
		let mut Tiff = Vec::new();
		Tiff.extend_from_slice(if Little { b"II" } else { b"MM" });
		Tiff.extend_from_slice(&U16b(42));
		Tiff.extend_from_slice(&U32b(8));
		Tiff.extend_from_slice(&U16b(2));
		Tiff.extend_from_slice(&U16b(0x010F));
		Tiff.extend_from_slice(&U16b(2));
		Tiff.extend_from_slice(&U32b(6));
		Tiff.extend_from_slice(&U32b(38));
		Tiff.extend_from_slice(&U16b(0x0112));
		Tiff.extend_from_slice(&U16b(3));
		Tiff.extend_from_slice(&U32b(1));
		Tiff.extend_from_slice(&U16b(Orientation));
		Tiff.extend_from_slice(&[0, 0]);
		Tiff.extend_from_slice(&U32b(0));
		Tiff.extend_from_slice(b"Canon\0");
		let mut Seg = vec![0xFF, 0xE1];
		Seg.extend_from_slice(&((2 + 6 + Tiff.len()) as u16).to_be_bytes());
		Seg.extend_from_slice(b"Exif\0\0");
		Seg.extend_from_slice(&Tiff);
		let Plain = jpeg_bytes();
		let mut Out = Plain[..2].to_vec();
		Out.extend_from_slice(&Seg);
		Out.extend_from_slice(&Plain[2..]);
		Out

	}

	#[test]
	fn an_exif_orientation_is_changed_in_place_in_either_byte_order() {
		for Little in [true, false] {
			let S = Scratch::new(if Little { "little" } else { "big" });
			let path = S.file("a.jpeg");
			let Original = jpeg_with_exif(Little, 6);
			std::fs::write(&path, &Original).unwrap();
			rotate(&path, true).unwrap();
			let After = std::fs::read(&path).unwrap();
			assert_eq!(After.len(), Original.len(), "nothing moved");
			assert_eq!(orientation_of(&After).unwrap(), 3);
			let Differing = Original.iter().zip(&After).filter(|(A, B)| A != B).count();
			assert_eq!(Differing, 1, "only the orientation's byte changed");
			assert_eq!(decoder_says(&path), image::metadata::Orientation::Rotate180);
			rotate(&path, false).unwrap();
			assert_eq!(orientation_of(&std::fs::read(&path).unwrap()).unwrap(), 6);
			assert_eq!(std::fs::read(&path).unwrap(), Original, "turned back, it is the file it was");
		}
	}

	#[test]
	fn a_jpeg_with_exif_but_no_orientation_says_so_and_is_left_alone() {

		let S = Scratch::new("missing");
		let path = S.file("a.jpg");
		let mut Tiff = Vec::new();
		Tiff.extend_from_slice(b"MM\0\x2A\0\0\0\x08\0\x01");
		Tiff.extend_from_slice(&[0x01, 0x0F, 0, 2, 0, 0, 0, 2, b'A', 0, 0, 0]);
		Tiff.extend_from_slice(&[0, 0, 0, 0]);
		let mut Seg = vec![0xFF, 0xE1];
		Seg.extend_from_slice(&((2 + 6 + Tiff.len()) as u16).to_be_bytes());
		Seg.extend_from_slice(b"Exif\0\0");
		Seg.extend_from_slice(&Tiff);
		let Plain = jpeg_bytes();
		let mut Data = Plain[..2].to_vec();
		Data.extend_from_slice(&Seg);
		Data.extend_from_slice(&Plain[2..]);
		std::fs::write(&path, &Data).unwrap();
		let Failure = rotate(&path, true).unwrap_err();
		assert!(format!("{Failure:#}").contains("no orientation"), "{Failure:#}");
		assert_eq!(std::fs::read(&path).unwrap(), Data, "the file is as it was");

	}

	#[test]
	fn damaged_and_foreign_files_are_errors_and_not_changed() {

		let S = Scratch::new("damaged");
		let path = S.file("a.jpg");
		std::fs::write(&path, b"this is no picture").unwrap();
		assert!(rotate(&path, true).is_err());
		assert_eq!(std::fs::read(&path).unwrap(), b"this is no picture");
		let Cut = S.file("cut.jpg");
		let mut Data = jpeg_with_exif(false, 6);
		Data.truncate(20);
		std::fs::write(&Cut, &Data).unwrap();
		assert!(rotate(&Cut, true).is_err());
		assert!(rotate(&S.file("missing.jpg"), true).is_err());
		let Names: Vec<_> = std::fs::read_dir(&S.0).unwrap().map(|E| E.unwrap().file_name().to_string_lossy().into_owned()).collect();
		assert!(Names.iter().all(|n| !n.starts_with(".foldwick-rotate-")), "no scratch file is left: {Names:?}");

	}

	#[test]
	fn a_png_is_turned_by_its_pixels() {

		let S = Scratch::new("png");
		let path = S.file("a.png");
		picture().save(&path).unwrap();
		rotate(&path, true).unwrap();
		let Img = image::open(&path).unwrap();
		assert_eq!(Img.dimensions(), (2, 4));
		assert_eq!(Img.get_pixel(0, 0).0[..3], [255, 0, 0]);
		assert_eq!(Img.get_pixel(0, 3).0[..3], [0, 0, 255]);
		rotate(&path, false).unwrap();
		assert_eq!(image::open(&path).unwrap().to_rgb8(), picture(), "turned back, it is the picture it was");
		rotate(&path, false).unwrap();
		let Img = image::open(&path).unwrap();
		assert_eq!(Img.get_pixel(0, 0).0[..3], [0, 0, 255], "counter-clockwise, the right half is on top");

	}

	#[test]
	fn a_png_keeps_its_transparency_and_a_bmp_is_turned() {

		let S = Scratch::new("alpha");
		let path = S.file("a.png");
		image::RgbaImage::from_fn(3, 1, |X, _| image::Rgba([10, 20, 30, if X == 0 { 0 } else { 255 }])).save(&path).unwrap();
		rotate(&path, true).unwrap();
		let Img = image::open(&path).unwrap();
		assert_eq!(Img.dimensions(), (1, 3));
		assert_eq!(Img.get_pixel(0, 0).0, [10, 20, 30, 0]);
		assert_eq!(Img.get_pixel(0, 2).0, [10, 20, 30, 255]);
		let Bmp = S.file("a.bmp");
		picture().save(&Bmp).unwrap();
		rotate(&Bmp, true).unwrap();
		assert_eq!(image::open(&Bmp).unwrap().dimensions(), (2, 4));

	}

	#[test]
	fn a_gif_of_one_picture_is_turned_and_an_animated_one_is_refused() {

		use image::{Delay, Frame};
		let S = Scratch::new("gif");
		let One = S.file("one.gif");
		picture().save(&One).unwrap();
		rotate(&One, true).unwrap();
		assert_eq!(image::open(&One).unwrap().to_rgb8().dimensions(), (2, 4));
		let Many = S.file("many.gif");
		{
			let mut Enc = image::codecs::gif::GifEncoder::new(std::fs::File::create(&Many).unwrap());
			for _ in 0..2 {
				let frame = Frame::from_parts(image::DynamicImage::ImageRgb8(picture()).to_rgba8(), 0, 0, Delay::from_numer_denom_ms(100, 1));
				Enc.encode_frame(frame).unwrap();
			}
		}
		let Before = std::fs::read(&Many).unwrap();
		let Failure = rotate(&Many, true).unwrap_err();
		assert!(format!("{Failure:#}").contains("animated"), "{Failure:#}");
		assert_eq!(std::fs::read(&Many).unwrap(), Before);

	}

	#[test]
	fn the_permissions_stay_and_a_link_is_followed() {

		use std::os::unix::fs::{PermissionsExt, symlink};
		let S = Scratch::new("perm");
		let path = S.file("a.png");
		picture().save(&path).unwrap();
		std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
		let Link = S.file("link.png");
		symlink(&path, &Link).unwrap();
		rotate(&Link, true).unwrap();
		assert!(std::fs::symlink_metadata(&Link).unwrap().file_type().is_symlink(), "the link is still a link");
		assert_eq!(image::open(&path).unwrap().to_rgb8().dimensions(), (2, 4), "the file it names was turned");
		assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);

	}
}

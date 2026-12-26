use std::path::Path;
use std::sync::Arc;

use gpui::RenderImage;
use fw_core::desktop::geom::Rect;
use fw_win::snip::clip::{ClipApi, SystemClipboard, write};
use fw_win::snip::encode::Formats;
use fw_win::snip::frame::{Part, crop_parts};
use fw_win::snip::save::{LocalTime, save_png};

use super::plan::Outcome;

#[derive(Clone)]
pub struct Source {
	pub rect: Rect,
	pub width: u32,
	pub height: u32,
	pub image: Arc<RenderImage>,
}

impl Source {
	pub fn from_frame(rect: Rect, F: fw_win::snip::frame::Frame) -> Option<Source> {

		let (Width, Height) = (F.width, F.height);
		let Buf = image::RgbaImage::from_raw(Width, Height, F.bgra)?;
		Some(Source { rect, width: Width, height: Height, image: Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])) })

	}

	fn part(&self) -> Part<'_> {
		Part { rect: self.rect, width: self.width, height: self.height, bgra: self.image.as_bytes(0).unwrap_or(&[]) }
	}
}

pub struct Made {
	pub outcome: Outcome,
	pub png: Option<Arc<Vec<u8>>>,
}

impl Made {
	pub fn failed(Why: &str) -> Made {
		Made { outcome: Outcome { size: None, copied: Err(Why.to_string()), saved: None, has_png: false }, png: None }
	}
}

pub fn process(Parts: &[Part<'_>], Region: Rect, SaveDir: Option<&Path>, Clip: &mut dyn ClipApi, Now: &LocalTime) -> Made {

	let Some(frame) = crop_parts(Parts, Region) else {
		return Made { outcome: Outcome { size: None, copied: Err("the region could not be cut".into()), saved: None, has_png: false }, png: None };
	};
	let Size = (frame.width, frame.height);
	let Formats = Formats::of(&frame);
	drop(frame);
	let Copied = write(Clip, &Formats);
	let Png = (!Formats.png.is_empty()).then(|| Arc::new(Formats.png.clone()));
	let Saved = match (SaveDir, &Png) {
		(Some(Dir), Some(Png)) => Some(save_png(Dir, Png, &stem(), Now).map_err(|E| format!("{}: {E}", Dir.display()))),
		_ => None,
	};
	Made { outcome: Outcome { size: Some(Size), copied: Copied, saved: Saved, has_png: Png.is_some() }, png: Png }

}

struct NoClipboard(String);

impl ClipApi for NoClipboard {
	fn open(&mut self) -> Result<(), String> {
		Err(self.0.clone())
	}
	fn empty(&mut self) -> Result<(), String> {
		Err(self.0.clone())
	}
	fn set(&mut self, _: fw_win::snip::clip::Format, _: &[u8]) -> Result<(), String> {
		Err(self.0.clone())
	}
	fn close(&mut self) {}
}

pub fn run(Sources: &[Source], Region: Rect, Autosave: bool) -> Made {

	let Parts: Vec<Part<'_>> = Sources.iter().map(Source::part).collect();
	let Dir = if Autosave { fw_win::snip::save::screenshots_dir() } else { None };
	let Now = fw_win::snip::save::local_time();
	match SystemClipboard::new() {
		Ok(mut Clip) => process(&Parts, Region, Dir.as_deref(), &mut Clip, &Now),
		Err(E) => process(&Parts, Region, Dir.as_deref(), &mut NoClipboard(E), &Now),
	}

}

pub fn save_now(Png: &[u8]) -> Result<std::path::PathBuf, String> {

	let Dir = fw_win::snip::save::screenshots_dir().ok_or_else(|| "the Pictures folder could not be found".to_string())?;
	save_png(&Dir, Png, &stem(), &fw_win::snip::save::local_time()).map_err(|E| format!("{}: {E}", Dir.display()))

}

fn stem() -> String {
	crate::t!("Ekran alıntısı").to_string()
}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_win::snip::clip::{Format, Written};
	use fw_win::snip::frame::Frame;

	#[derive(Default)]
	struct Fake {
		stored: Vec<(Format, Vec<u8>)>,
		fail_open: bool,
	}
	impl ClipApi for Fake {
		fn open(&mut self) -> Result<(), String> {
			if self.fail_open { Err("busy".into()) } else { Ok(()) }
		}
		fn empty(&mut self) -> Result<(), String> {
			Ok(())
		}
		fn set(&mut self, F: Format, B: &[u8]) -> Result<(), String> {

			self.stored.push((F, B.to_vec()));
			Ok(())

		}
		fn close(&mut self) {}
	}

	const NOW: LocalTime = LocalTime { year: 2026, month: 11, day: 13, hour: 3, minute: 4, second: 5 };

	fn marked(W: u32, H: u32, Tag: u8) -> Frame {

		let mut V = Vec::new();
		for Y in 0..H {
			for X in 0..W {
				V.extend_from_slice(&[X as u8, Y as u8, Tag, 255]);
			}
		}
		Frame { width: W, height: H, bgra: V }

	}

	fn two_monitors<'a>(A: &'a Frame, B: &'a Frame) -> Vec<Part<'a>> {
		vec![
			Part { rect: Rect::new(0, 0, 200, 100), width: 200, height: 100, bgra: &A.bgra },
			Part { rect: Rect::new(-120, -50, 0, 250), width: 120, height: 300, bgra: &B.bgra },
		]
	}

	struct Scratch(std::path::PathBuf);
	impl Scratch {
		fn new(Tag: &str) -> Scratch {

			let P = std::env::temp_dir().join(format!("fw-snip-finish-{Tag}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&P);
			Scratch(P)

		}
	}
	impl Drop for Scratch {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	#[test]
	fn a_source_made_from_a_captured_frame_hands_the_cut_the_same_bytes_in_the_same_order() {

		let F = marked(7, 5, 9);
		let Want = F.bgra.clone();
		let Src = Source::from_frame(Rect::new(-7, 10, 0, 15), F).expect("a frame of its own size");
		let Part = Src.part();
		assert_eq!((Part.width, Part.height, Part.rect), (7, 5, Rect::new(-7, 10, 0, 15)));
		assert_eq!(Part.bgra, &Want[..], "B G R A, top row first, no padding, no swapped channels");
		let Made = process(&[Part], Rect::new(-5, 11, -2, 13), None, &mut Fake::default(), &NOW);
		assert_eq!(Made.outcome.size, Some((3, 2)));
		let Png = Made.png.unwrap();
		let Img = image::load_from_memory_with_format(&Png, image::ImageFormat::Png).unwrap().to_rgb8();
		assert_eq!(Img.get_pixel(0, 0).0, [9, 1, 2]);
		assert_eq!(Img.get_pixel(2, 1).0, [9, 2, 4]);

	}

	#[test]
	fn a_frame_whose_bytes_are_not_its_size_makes_no_source() {

		let Bad = Frame { width: 10, height: 10, bgra: vec![0; 12] };
		assert!(Source::from_frame(Rect::new(0, 0, 10, 10), Bad).is_none());

	}

	#[test]
	fn a_snip_that_failed_before_a_picture_exists_says_so_and_offers_nothing() {

		use crate::snip::plan::{Headline, headline, offers_save};
		let M = Made::failed("BitBlt failed");
		assert_eq!(headline(&M.outcome), Headline::Failed);
		assert!(!offers_save(&M.outcome) && M.png.is_none());

	}

	#[test]
	fn a_region_across_two_monitors_reaches_the_clipboard_in_all_three_formats_and_decodes_to_the_pixels() {

		let (A, B) = (marked(200, 100, 1), marked(120, 300, 2));
		let Parts = two_monitors(&A, &B);
		let Region = Rect::new(-20, 0, 30, 40);
		let mut Clip = Fake::default();
		let Made = process(&Parts, Region, None, &mut Clip, &NOW);
		assert_eq!(Made.outcome.size, Some((50, 40)));
		assert!(matches!(Made.outcome.copied, Ok(Written::All)));
		assert_eq!(Made.outcome.saved, None);
		assert_eq!(Clip.stored.iter().map(|(f, _)| *f).collect::<Vec<_>>(), [Format::Png, Format::DibV5, Format::Dib]);
		let Png = &Clip.stored[0].1;
		let Img = image::load_from_memory_with_format(Png, image::ImageFormat::Png).unwrap().to_rgb8();
		assert_eq!((Img.width(), Img.height()), (50, 40));
		assert_eq!(Img.get_pixel(0, 0).0, [2, 50, 100], "r g b of the left monitor's pixel (100, 50)");
		assert_eq!(Img.get_pixel(20, 0).0, [1, 0, 0], "the primary's first column");
		assert_eq!(Img.get_pixel(49, 39).0, [1, 39, 29]);
		assert_eq!(i32::from_le_bytes(Clip.stored[2].1[4..8].try_into().unwrap()), 50);
		assert_eq!(Made.png.as_deref(), Some(Png));

	}

	#[test]
	fn with_the_setting_on_the_png_is_written_too_and_with_it_off_nothing_is_written() {

		let (A, B) = (marked(200, 100, 1), marked(120, 300, 2));
		let Parts = two_monitors(&A, &B);
		let S = Scratch::new("auto");
		let Dir = S.0.join("Screenshots");
		let Made = process(&Parts, Rect::new(10, 10, 60, 40), Some(&Dir), &mut Fake::default(), &NOW);
		let path = Made.outcome.saved.clone().unwrap().unwrap();
		assert_eq!(path, Dir.join("Ekran alıntısı 2026-11-13 030405.png"));
		assert_eq!(std::fs::read(&path).unwrap(), **Made.png.as_ref().unwrap(), "the file is the PNG of the clipboard");
		let S2 = Scratch::new("off");
		let Made = process(&Parts, Rect::new(10, 10, 60, 40), None, &mut Fake::default(), &NOW);
		assert_eq!(Made.outcome.saved, None);
		assert!(!S2.0.exists());

	}

	#[test]
	fn a_clipboard_that_is_busy_still_leaves_the_file_and_the_kept_png() {

		let (A, B) = (marked(200, 100, 1), marked(120, 300, 2));
		let Parts = two_monitors(&A, &B);
		let S = Scratch::new("busy");
		let mut Clip = Fake { fail_open: true, ..Default::default() };
		let Made = process(&Parts, Rect::new(10, 10, 60, 40), Some(&S.0), &mut Clip, &NOW);
		assert!(Made.outcome.copied.is_err());
		assert!(matches!(Made.outcome.saved, Some(Ok(_))));
		assert!(Made.png.is_some() && Made.outcome.has_png, "Kaydet can still be offered");
		assert!(Clip.stored.is_empty());

	}

	#[test]
	fn a_failed_save_is_reported_and_does_not_undo_the_copy() {

		let (A, B) = (marked(200, 100, 1), marked(120, 300, 2));
		let Parts = two_monitors(&A, &B);
		let S = Scratch::new("blocked");
		std::fs::create_dir_all(&S.0).unwrap();
		let File = S.0.join("not-a-folder");
		std::fs::write(&File, b"x").unwrap();
		let Made = process(&Parts, Rect::new(10, 10, 60, 40), Some(&File), &mut Fake::default(), &NOW);
		assert!(matches!(Made.outcome.copied, Ok(Written::All)));
		assert!(matches!(Made.outcome.saved, Some(Err(_))));
		assert_eq!(std::fs::read(&File).unwrap(), b"x");

	}

	#[test]
	fn a_region_that_cannot_be_cut_touches_neither_the_clipboard_nor_the_disk() {

		let (A, B) = (marked(200, 100, 1), marked(120, 300, 2));
		let Parts = two_monitors(&A, &B);
		let S = Scratch::new("nothing");
		let mut Clip = Fake::default();
		let Made = process(&Parts, Rect::new(5, 5, 5, 50), Some(&S.0), &mut Clip, &NOW);
		assert_eq!(Made.outcome.size, None);
		assert!(Made.png.is_none() && Clip.stored.is_empty() && !S.0.exists());
		let Short = [Part { rect: Rect::new(0, 0, 10, 10), width: 10, height: 10, bgra: &[0; 12] }];
		assert_eq!(process(&Short, Rect::new(0, 0, 5, 5), None, &mut Clip, &NOW).outcome.size, None);

	}

	#[test]
	fn a_clipboard_that_could_not_be_made_says_why_on_every_step() {

		let mut N = NoClipboard("no window".into());
		assert_eq!(N.open(), Err("no window".into()));
		let F = Frame { width: 1, height: 1, bgra: vec![1, 2, 3, 255] };
		let E = write(&mut N, &Formats::of(&F)).unwrap_err();
		assert!(E.contains("no window"), "{E}");

	}
}

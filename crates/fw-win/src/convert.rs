use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use rayon::prelude::*;
use fw_convert::{Picture, PictureFormat, PictureOptions};

fn exif_for(Source: &Path, Format: PictureFormat, Options: &PictureOptions) -> Option<Vec<u8>> {

	if Options.metadata == fw_convert::Metadata::Remove || !matches!(Format, PictureFormat::Jpeg | PictureFormat::Png | PictureFormat::Webp) {
		return None;
	}
	fw_convert::read_exif(Source).and_then(|Raw| fw_convert::prepare_exif(&Raw, Options.metadata))

}

pub fn picture(Source: &Path, Format: PictureFormat, Options: &PictureOptions) -> anyhow::Result<PathBuf> {

	crate::shell::ensure_com();
	let Dir = Source.parent().ok_or_else(|| anyhow::anyhow!("{} has no folder", Source.display()))?;
	let Name = fw_convert::target_name(Source, Format.ext());
	let Exif = exif_for(Source, Format, Options);
	if matches!(Format, PictureFormat::Png | PictureFormat::Tiff)
		&& let Some(Deep) = fw_convert::read_deep(Source)
	{
		let Bytes = fw_convert::encode_deep(&Deep, Format, Options, Exif.as_deref())?;
		drop(Deep);
		return Ok(fw_convert::write_new(Dir, &Name, &Bytes)?);
	}
	let Ext = fw_convert::ext_of(Source);
	let Decoded = if fw_convert::is_camera_raw(&Ext) {
		crate::look::decode::decode_raw_whole(Source)?
	} else if matches!(Ext.as_str(), "svg" | "svgz") {
		crate::look::decode::decode_svg_whole(Source, Options.max_side.unwrap_or(u32::MAX))?
	} else {
		crate::look::decode::decode_whole(Source)?
	};
	let RgbaOf = |mut Data: Vec<u8>| {
		for Px in Data.chunks_exact_mut(4) {
			Px.swap(0, 2);
		}
		Data
	};
	let Bytes = if Decoded.frames.len() > 1 && !Options.first_frame_only && fw_convert::holds_animation(Format) {
		let Frames: Vec<fw_convert::Frame> =
			Decoded.frames.into_iter().map(|(F, DelayMs)| fw_convert::Frame { width: F.width, height: F.height, rgba: RgbaOf(F.data), delay_ms: DelayMs }).collect();
		fw_convert::encode_animation(&Frames, Format, Options)?
	} else {
		let (Frame, _) = Decoded.frames.into_iter().next().ok_or_else(|| anyhow::anyhow!("the picture has no frame"))?;
		let Rgba = RgbaOf(Frame.data);
		fw_convert::encode_picture_with(Picture { width: Frame.width, height: Frame.height, rgba: &Rgba }, Format, Options, Exif.as_deref())?
	};
	Ok(fw_convert::write_new(Dir, &Name, &Bytes)?)

}

pub struct Outcome {
	pub source: PathBuf,
	pub result: anyhow::Result<PathBuf>,
}

fn workers() -> usize {
	(std::thread::available_parallelism().map_or(2, |N| N.get()) / 2).clamp(1, 6)
}

pub fn pictures(Sources: &[PathBuf], Format: PictureFormat, Options: &PictureOptions, Cancel: &AtomicBool, Progress: &(dyn Fn(u32, u32, &str) + Sync)) -> Vec<Outcome> {
	pictures_with(Sources, Cancel, Progress, &|Source| picture(Source, Format, Options))
}

pub fn pictures_with(
	Sources: &[PathBuf],
	Cancel: &AtomicBool,
	Progress: &(dyn Fn(u32, u32, &str) + Sync),
	Convert: &(dyn Fn(&Path) -> anyhow::Result<PathBuf> + Sync + std::panic::RefUnwindSafe),
) -> Vec<Outcome> {

	let Total = Sources.len() as u32;
	let Done = AtomicU32::new(0);
	let Run = || {
		Sources
			.par_iter()
			.filter_map(|Source| {
				if Cancel.load(Ordering::Relaxed) {
					return None;
				}
				let Result = std::panic::catch_unwind(|| Convert(Source)).unwrap_or_else(|_| Err(anyhow::anyhow!("the file could not be read as a picture")));
				let Name = Source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
				Progress(Done.fetch_add(1, Ordering::Relaxed) + 1, Total, &Name);
				Some(Outcome { source: Source.clone(), result: Result })
			})
			.collect()
	};
	match rayon::ThreadPoolBuilder::new().num_threads(workers().min(Sources.len().max(1))).thread_name(|I| format!("convert-{I}")).build() {
		Ok(Pool) => Pool.install(Run),
		Err(_) => Run(),
	}

}

#[cfg(test)]
mod tests {
	use super::*;

	fn data(Name: &str) -> PathBuf {
		PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(Name)
	}

	fn folder(Name: &str, Files: &[&str]) -> (PathBuf, Vec<PathBuf>) {

		let Dir = std::env::temp_dir().join(format!("fw-convert-win-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Copies = Files
			.iter()
			.map(|F| {
				let To = Dir.join(Path::new(F).file_name().unwrap());
				std::fs::copy(data(F), &To).unwrap();
				To
			})
			.collect();
		(Dir, Copies)

	}

	#[test]
	fn a_picture_is_written_next_to_its_original_and_the_original_stays() {

		let (Dir, Files) = folder("one", &["look/a.jpg"]);
		let Before = std::fs::read(&Files[0]).unwrap();
		let Out = picture(&Files[0], PictureFormat::Png, &PictureOptions::default()).unwrap();
		assert_eq!(Out, Dir.join("a.png"));
		assert_eq!(std::fs::read(&Files[0]).unwrap(), Before, "the original is not touched");
		let (a, B) = (image::open(&Files[0]).unwrap(), image::open(&Out).unwrap());
		assert_eq!((a.width(), a.height()), (B.width(), B.height()), "the whole picture, not a thumbnail of it");
		let Again = picture(&Files[0], PictureFormat::Png, &PictureOptions::default()).unwrap();
		assert_eq!(Again, Dir.join("a (2).png"));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_batch_reports_every_file_and_a_broken_one_does_not_stop_the_rest() {

		let (Dir, mut Files) = folder("batch", &["look/a.png", "look/a.jpg", "look/a.webp", "look/a.gif"]);
		let Broken = Dir.join("broken.png");
		std::fs::write(&Broken, b"this is no picture").unwrap();
		Files.push(Broken.clone());
		let Calls = AtomicU32::new(0);
		let Out = pictures(&Files, PictureFormat::Jpeg, &PictureOptions::default(), &AtomicBool::new(false), &|Done, Total, _| {
			assert!(Done >= 1 && Done <= Total && Total == 5);
			Calls.fetch_add(1, Ordering::Relaxed);
		});
		assert_eq!(Calls.load(Ordering::Relaxed), 5);
		assert_eq!(Out.len(), 5);
		for O in &Out {
			if O.source == Broken {
				assert!(O.result.is_err(), "a file that is no picture is an error, not a small thumbnail");
			} else {
				let Made = O.result.as_ref().unwrap_or_else(|E| panic!("{}: {E:#}", O.source.display()));
				assert!(image::open(Made).is_ok(), "{}", Made.display());
			}
		}
		assert!(Dir.join("a (2).jpg").is_file() || Dir.join("a (3).jpg").is_file());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_photo_the_camera_marked_as_turned_is_written_upright() {

		let (Dir, Files) = folder("turned", &["look/rot6.jpg"]);
		let Stored = image::open(&Files[0]).unwrap();
		let Out = picture(&Files[0], PictureFormat::Png, &PictureOptions::default()).unwrap();
		let Made = image::open(&Out).unwrap();
		assert_ne!(Stored.width(), Stored.height(), "the sample has to be oblong for this to say anything");
		assert_eq!((Made.width(), Made.height()), (Stored.height(), Stored.width()), "orientation 6 is a quarter turn");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn an_animated_gif_keeps_its_frames_into_png_and_webp_and_gives_one_when_asked() {

		use image::AnimationDecoder;
		let (Dir, Files) = folder("anim", &["look/anim.gif"]);
		let Count = |path: &Path, Format: PictureFormat| -> usize {
			let Bytes = std::fs::read(path).unwrap();
			match Format {
				PictureFormat::Png => image::codecs::png::PngDecoder::new(std::io::Cursor::new(Bytes)).unwrap().apng().unwrap().into_frames().count(),
				_ => image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(Bytes)).unwrap().into_frames().count(),
			}
		};
		for Format in [PictureFormat::Png, PictureFormat::Webp] {
			let Out = picture(&Files[0], Format, &PictureOptions::default()).unwrap();
			assert_eq!(Count(&Out, Format), 3, "{}", Format.label());
		}
		let Still = picture(&Files[0], PictureFormat::Png, &PictureOptions { first_frame_only: true, ..Default::default() }).unwrap();
		let D = image::codecs::png::PngDecoder::new(std::io::Cursor::new(std::fs::read(&Still).unwrap())).unwrap();
		assert!(D.is_apng().is_ok_and(|a| !a), "one frame, no animation");
		let Jpg = picture(&Files[0], PictureFormat::Jpeg, &PictureOptions::default()).unwrap();
		assert!(image::open(&Jpg).is_ok());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn an_svg_becomes_a_picture_and_the_new_formats_are_written() {

		let (Dir, Files) = folder("svg", &["look/a.svg", "look/a.png"]);
		let Out = picture(&Files[0], PictureFormat::Png, &PictureOptions::default()).unwrap();
		assert_eq!((image::open(&Out).unwrap().width(), image::open(&Out).unwrap().height()), (1024, 768));
		let Small = picture(&Files[0], PictureFormat::Png, &PictureOptions { max_side: Some(200), ..Default::default() }).unwrap();
		assert_eq!(image::open(&Small).unwrap().width(), 200);
		let Big = picture(&Files[0], PictureFormat::Png, &PictureOptions { max_side: Some(2000), ..Default::default() }).unwrap();
		assert_eq!(image::open(&Big).unwrap().width(), 2000);
		let Avif = picture(&Files[1], PictureFormat::Avif, &PictureOptions { quality: 60, ..Default::default() }).unwrap();
		assert_eq!(&std::fs::read(&Avif).unwrap()[4..8], b"ftyp");
		let Lossy = picture(&Files[1], PictureFormat::Webp, &PictureOptions::default()).unwrap();
		assert!(image::open(&Lossy).is_ok());
		let Ico = picture(&Files[1], PictureFormat::Ico, &PictureOptions::default()).unwrap();
		assert!(u16::from_le_bytes(std::fs::read(&Ico).unwrap()[4..6].try_into().unwrap()) >= 2, "several sizes inside");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn exif_is_carried_over_only_when_asked_and_never_with_the_old_turn() {

		let (Dir, Files) = folder("exif", &["look/rot6.jpg"]);
		let Plain = picture(&Files[0], PictureFormat::Jpeg, &PictureOptions::default()).unwrap();
		assert!(fw_convert::read_exif(&Plain).is_none(), "nothing carried over unless asked");
		let Kept = picture(&Files[0], PictureFormat::Jpeg, &PictureOptions { metadata: fw_convert::Metadata::Keep, ..Default::default() }).unwrap();
		let Note = fw_convert::read_exif(&Kept).expect("the note is in the result");
		assert_eq!(fw_convert::prepare_exif(&Note, fw_convert::Metadata::Keep).unwrap(), Note, "the turn already says 'not turned'");
		let (a, B) = (image::open(&Files[0]).unwrap(), image::open(&Kept).unwrap());
		assert_eq!((B.width(), B.height()), (a.height(), a.width()), "written upright");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_16_bit_tiff_stays_16_bit_into_png() {

		let Dir = std::env::temp_dir().join(format!("fw-convert-win-deep-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let (W, H) = (8u32, 6u32);
		let Words: Vec<u16> = (0..W * H).flat_map(|I| [I as u16 * 1000, 40_000 + I as u16, 7, 65_535]).collect();
		let Tif = fw_convert::encode_deep(&fw_convert::Deep { width: W, height: H, rgba16: Words.clone() }, PictureFormat::Tiff, &PictureOptions::default(), None).unwrap();
		std::fs::write(Dir.join("deep.tif"), Tif).unwrap();
		let Out = picture(&Dir.join("deep.tif"), PictureFormat::Png, &PictureOptions::default()).unwrap();
		assert_eq!(fw_convert::read_deep(&Out).expect("16 bits still").rgba16, Words);
		let Jpg = picture(&Dir.join("deep.tif"), PictureFormat::Jpeg, &PictureOptions::default()).unwrap();
		assert_eq!(image::open(&Jpg).unwrap().width(), W);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_cancelled_batch_begins_nothing() {

		let (Dir, Files) = folder("cancel", &["look/a.png", "look/a.jpg"]);
		let Out = pictures(&Files, PictureFormat::Bmp, &PictureOptions::default(), &AtomicBool::new(true), &|_, _, _| panic!("nothing was to run"));
		assert!(Out.is_empty());
		assert!(!Dir.join("a.bmp").exists());
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, anyhow};
use filmcraft_media::reader::{FileReader, open_reader_within};
use filmcraft_media::{FrameRequest, MediaInfo, SharedSource};
use filmcraft_time::Tick;

pub type Planes = filmcraft_frame::PixelData;

pub(crate) const WHOLE_FILE_MAX: u64 = 64 << 20;

#[derive(Clone, Debug)]
pub struct Frame {
	pub width: u32,
	pub height: u32,
	pub planes: Planes,
	pub color: filmcraft_color::ColorInfo,
	pub pts: f64,
}

impl Frame {
	pub fn yuv420_solid(Width: u32, Height: u32, Y: u8, U: u8, V: u8) -> Frame {

		let (Cw, Ch) = (Width.div_ceil(2) as usize, Height.div_ceil(2) as usize);
		let Planes = [Arc::new(vec![Y; (Width * Height) as usize]), Arc::new(vec![U; Cw * Ch]), Arc::new(vec![V; Cw * Ch])];
		Frame {
			width: Width,
			height: Height,
			planes: Planes::Yuv8 { planes: Planes, chroma: filmcraft_frame::Chroma::C420, alpha: None },
			color: filmcraft_color::ColorInfo::REC709,
			pts: 0.0,
		}

	}
}

impl Frame {
	pub fn yuv420_solid_16(Width: u32, Height: u32, Bits: u32, Y: u16, U: u16, V: u16) -> Frame {

		let (Cw, Ch) = (Width.div_ceil(2) as usize, Height.div_ceil(2) as usize);
		let Planes = [Arc::new(vec![Y; (Width * Height) as usize]), Arc::new(vec![U; Cw * Ch]), Arc::new(vec![V; Cw * Ch])];
		Frame {
			width: Width,
			height: Height,
			planes: Planes::Yuv16 { planes: Planes, chroma: filmcraft_frame::Chroma::C420, bits: Bits, alpha: None },
			color: filmcraft_color::ColorInfo::REC709,
			pts: 0.0,
		}

	}
}

#[derive(Clone)]
pub struct Media {
	src: SharedSource,
}

pub fn open(path: &Path) -> anyhow::Result<Media> {
	open_abortable(path, Arc::new(std::sync::atomic::AtomicBool::new(false)))
}

pub fn open_abortable(path: &Path, Abort: Arc<std::sync::atomic::AtomicBool>) -> anyhow::Result<Media> {

	crate::png::register();
	let Inner = FileReader::open(path).with_context(|| path.display().to_string())?;
	let Name = path.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	let Reader = Abortable { inner: Inner, abort: Abort };
	let Src = open_reader_within(&Name, Arc::new(Reader), &filmcraft_codecs::reader_openers(), &filmcraft_codecs::openers(), WHOLE_FILE_MAX)
		.map_err(|E| anyhow!("{Name}: {E}"))?;
	Ok(Media { src: Src })

}

struct Abortable {
	inner: FileReader,
	abort: Arc<std::sync::atomic::AtomicBool>,
}

impl filmcraft_media::ByteReader for Abortable {
	fn len(&self) -> u64 {
		filmcraft_media::ByteReader::len(&self.inner)
	}
	fn read_at(&self, Offset: u64, Buf: &mut [u8]) -> std::io::Result<()> {

		if self.abort.load(std::sync::atomic::Ordering::Relaxed) {
			return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "the file is no longer wanted"));
		}
		self.inner.read_at(Offset, Buf)

	}
}

pub fn can_open(path: &Path) -> bool {

	let Ext = path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
	filmcraft_media::VIDEO_EXTENSIONS.contains(&Ext.as_str()) || filmcraft_media::AUDIO_EXTENSIONS.contains(&Ext.as_str())

}

impl Media {
	pub(crate) fn from_source(Src: SharedSource) -> Media {
		Media { src: Src }
	}

	pub fn info(&self) -> &MediaInfo {
		self.src.info()
	}

	pub fn duration(&self) -> f64 {
		self.info().duration.seconds()
	}

	pub fn frame_at(&self, T: f64) -> anyhow::Result<Frame> {

		let F = self.src.video_frame(FrameRequest::full(Tick::from_seconds_f64(T))).map_err(|E| anyhow!("{E}"))?;
		let Pts = match self.info().video.as_ref().map(|V| V.frame_rate.as_f64()).filter(|R| *R > 0.0) {
			Some(Fps) => (T * Fps + 1e-6).floor() / Fps,
			None => F.pts.seconds(),
		};
		Ok(Frame { width: F.width, height: F.height, planes: F.data.clone(), color: F.color, pts: Pts })

	}

	pub fn audio(&self, StartSample: i64, Frames: usize, Rate: u32) -> anyhow::Result<Vec<f32>> {

		if !self.info().has_audio() {
			return Err(anyhow!("no audio stream"));
		}
		let Buf = self.src.audio(StartSample, Frames, Rate).map_err(|E| anyhow!("{E}"))?;
		let Ch = Buf.channel_count();
		let N = Buf.frames();
		let mut Out = Vec::with_capacity(N * Ch);
		for I in 0..N {
			for C in &Buf.channels {
				Out.push(C[I]);
			}
		}
		Ok(Out)

	}
}

#[cfg(test)]
mod abort_tests {
	use super::*;
	use filmcraft_media::ByteReader;
	use std::sync::atomic::{AtomicBool, Ordering};

	#[test]
	fn a_file_let_go_is_no_longer_read() {

		let path = std::env::current_exe().unwrap();
		let Abort = Arc::new(AtomicBool::new(false));
		let R = Abortable { inner: FileReader::open(&path).unwrap(), abort: Abort.clone() };
		let mut Buf = [0u8; 16];
		assert!(R.read_at(0, &mut Buf).is_ok(), "read while wanted");
		Abort.store(true, Ordering::Relaxed);
		let E = R.read_at(16, &mut Buf).unwrap_err();
		assert_eq!(E.kind(), std::io::ErrorKind::Interrupted);
		assert_eq!(R.len(), std::fs::metadata(&path).unwrap().len(), "its length is still known");

	}
}

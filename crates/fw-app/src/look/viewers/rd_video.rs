use std::path::Path;

use rustdecoder::mp4::Codec;
#[cfg(windows)]
pub use rustdecoder::window::{WindowEvent, WindowState};
#[cfg(windows)]
use rustdecoder::window::{Placement, VideoWindow, WindowOptions};

#[cfg(not(windows))]
#[derive(Debug, Clone, Default)]
pub struct WindowState {
	pub playing: bool,
	pub position: f64,
	pub duration: f64,
	pub video_size: (u32, u32),
	pub ended: bool,
	pub error: Option<String>,
	pub closed: bool,
}

#[cfg(not(windows))]
#[derive(Debug, Clone, Copy)]
pub enum WindowEvent {
	Click,
	DoubleClick,
	Wheel(i32),
	MouseMove,
	Leave,
	Closed,
}

pub fn enabled() -> bool {
	std::env::var("FOLDWICK_RUSTDECODER").is_ok_and(|V| V == "1")
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
	pub width: u32,
	pub height: u32,
	pub codec: &'static str,
}

pub fn probe(path: &Path) -> Option<Probe> {

	let Ext = path.extension()?.to_str()?.to_ascii_lowercase();
	if !matches!(Ext.as_str(), "mp4" | "mov" | "m4v" | "mkv" | "webm" | "ts" | "m2ts" | "mts" | "avi" | "mxf" | "mpg" | "mpeg" | "vob" | "m2v") {
		return None;
	}
	let Movie = rustdecoder::container::read(&mut std::fs::File::open(path).ok()?).ok()?;
	let T = Movie.video()?;
	let Codec = match T.codec {
		Codec::H264 { .. } => "H.264",
		Codec::Hevc { .. } => "HEVC",
		Codec::Vp9 { .. } => "VP9",
		Codec::Av1 { .. } => "AV1",
		_ if rustdecoder::prores::is_prores_fourcc(&T.fourcc) => "ProRes",
		_ if rustdecoder::dnx::is_dnx_fourcc(&T.fourcc) => "DNxHR",
		_ if &T.fourcc == b"mpg2" => "MPEG-2",
		_ => return None,
	};
	#[cfg(windows)]
	let (W, h) = rustdecoder::present::rotated_size(T.width, T.height, T.rotation);
	#[cfg(not(windows))]
	let (W, h) = if T.rotation == 90 || T.rotation == 270 { (T.height, T.width) } else { (T.width, T.height) };
	Some(Probe { width: W, height: h, codec: Codec })

}

pub struct Settings {
	pub volume: f32,
	pub muted: bool,
	pub looping: bool,
}

#[cfg(windows)]
pub struct RdVideo {
	win: Option<VideoWindow>,
}

#[cfg(windows)]
impl RdVideo {
	pub fn open(path: &Path, Owner: isize, Rect: [i32; 4], S: &Settings) -> Result<RdVideo, String> {
		Self::open_popup(path, Owner, Rect, S, true)
	}

	pub(crate) fn prepare_preview(path: &Path, Owner: isize, Rect: [i32; 4]) -> Result<RdVideo, String> {
		Self::open_popup(path, Owner, Rect, &Settings { volume: 1.0, muted: false, looping: false }, false)
	}

	pub(crate) fn show_preview(&self, Rect: [i32; 4], From: Option<f64>) {

		self.reposition(Rect);
		if let Some(Seconds) = From {
			self.w().seek(Seconds);
		}
		self.w().set_visible(true);
		self.w().play();

	}

	fn open_popup(path: &Path, Owner: isize, Rect: [i32; 4], S: &Settings, Start: bool) -> Result<RdVideo, String> {

		let Place = Placement::Popup { owner: Owner, x: Rect[0], y: Rect[1], width: (Rect[2] - Rect[0]).max(1) as u32, height: (Rect[3] - Rect[1]).max(1) as u32 };
		let Muted = S.muted || std::env::var_os("FOLDWICK_MUTE").is_some();
		let Opts = WindowOptions { background: [0.0, 0.0, 0.0, 1.0], audio: true, muted: Muted, volume: S.volume, looping: S.looping, autoplay: Start, visible: Start, ring: 6 };
		let Win = VideoWindow::open(path, Place, Opts).map_err(|E| E.to_string())?;
		let St = Win.state();
		if !St.has_audio && !St.audio_note.is_empty() && St.audio_note != "no audio track" {
			log::warn!("directlook: no sound for {}: {}", path.display(), St.audio_note);
		}
		Ok(RdVideo { win: Some(Win) })

	}

	fn w(&self) -> &VideoWindow {
		self.win.as_ref().expect("window present until drop")
	}

	pub fn state(&self) -> WindowState {
		self.w().state()
	}

	pub fn toggle(&self) {
		self.w().toggle();
	}

	pub fn seek_fraction(&self, F: f64) {
		self.w().seek_fraction(F);
	}

	pub fn set_volume(&self, V: f32) {
		self.w().set_volume(V);
	}

	pub fn set_muted(&self, M: bool) {
		self.w().set_muted(M);
	}

	pub fn set_looping(&self, L: bool) {
		self.w().set_looping(L);
	}

	pub fn reposition(&self, Rect: [i32; 4]) {
		self.w().set_rect(Rect[0], Rect[1], (Rect[2] - Rect[0]).max(1) as u32, (Rect[3] - Rect[1]).max(1) as u32);
	}

	pub fn take_events(&self) -> Vec<WindowEvent> {
		self.w().take_events()
	}
}

#[cfg(windows)]
impl Drop for RdVideo {
	fn drop(&mut self) {
		if let Some(W) = self.win.take() {
			W.set_visible(false);
			let _ = std::thread::Builder::new().name("rd-video-teardown".into()).spawn(move || drop(W));
		}
	}
}

#[cfg(not(windows))]
pub struct RdVideo;

#[cfg(not(windows))]
impl RdVideo {
	pub fn open(_path: &Path, _owner: isize, _rect: [i32; 4], _s: &Settings) -> Result<RdVideo, String> {
		Err("rustdecoder video popup is Windows-only".into())
	}
	pub(crate) fn prepare_preview(_path: &Path, _owner: isize, _rect: [i32; 4]) -> Result<Self, String> {
		Err("rustdecoder video popup is Windows-only".into())
	}
	pub(crate) fn show_preview(&self, _rect: [i32; 4], _resume_at: Option<f64>) {}
	pub fn state(&self) -> WindowState { WindowState::default() }
	pub fn toggle(&self) {}
	pub fn seek_fraction(&self, _f: f64) {}
	pub fn set_volume(&self, _v: f32) {}
	pub fn set_muted(&self, _m: bool) {}
	pub fn set_looping(&self, _l: bool) {}
	pub fn reposition(&self, _rect: [i32; 4]) {}
	pub fn take_events(&self) -> Vec<WindowEvent> { Vec::new() }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn off_by_default() {
		if std::env::var_os("FOLDWICK_RUSTDECODER").is_none() {
			assert!(!enabled());
		}
	}

	#[test]
	fn other_containers_are_not_probed() {

		assert_eq!(probe(Path::new("clip.mkv")), None);
		assert_eq!(probe(Path::new("clip.avi")), None);
		assert_eq!(probe(Path::new("no-such-file.mp4")), None);
		assert_eq!(probe(Path::new("noextension")), None);

	}
}

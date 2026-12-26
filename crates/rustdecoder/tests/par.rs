#![cfg(windows)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{have_ffmpeg, temp_dir};
use rustdecoder::VideoDecoder;
use rustdecoder::window::{Placement, VideoWindow, WindowOptions, letterbox};

fn make(Name: &str, Codec: &[&str], Vf: &str, Extra: &[&str]) -> PathBuf {

	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(Name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_file_name(format!("part-{Name}"));
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Status = Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-t", "1", "-vf", Vf])
		.args(Codec)
		.args(["-pix_fmt", "yuv420p"])
		.args(Extra)
		.arg(&Tmp)
		.status()
		.expect("ffmpeg");
	assert!(Status.success(), "ffmpeg could not make {Name}");
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Out

}

const H264: [&str; 4] = ["-c:v", "libx264", "-x264-params", "log-level=error"];
const HEVC: [&str; 4] = ["-c:v", "libx265", "-x265-params", "log-level=error"];

fn without_pasp(Clip: &Path, Name: &str) -> PathBuf {

	let Out = temp_dir().join(Name);
	let mut B = std::fs::read(Clip).unwrap();
	let At = B.windows(4).position(|W| W == b"pasp").expect("the clip has no pasp box");
	B[At..At + 4].copy_from_slice(b"free");
	std::fs::write(&Out, B).unwrap();
	Out

}

fn read(Clip: &Path) -> Option<(Option<(u32, u32)>, (u32, u32))> {

	let Movie = rustdecoder::container::read(&mut std::fs::File::open(Clip).unwrap()).unwrap();
	let Par = Movie.video().unwrap().par;
	match VideoDecoder::open(Clip) {
		Ok(D) => {
			let I = D.info();
			assert_eq!((I.width, I.height), (640, 360));
			Some((Par, I.display))
		}
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			None
		}
		Err(E) => panic!("open {}: {E}", Clip.display()),
	}

}

#[test]
fn square_pixels_display_the_coded_size() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make("par_square.mp4", &H264, "null", &[]);
	let Some((Par, Display)) = read(&Clip) else { return };
	assert!(Par.is_none() || Par == Some((1, 1)), "{Par:?}");
	assert_eq!(Display, (640, 360));

}

#[test]
fn h264_pasp_and_vui() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make("par_h264_43.mp4", &H264, "setsar=4/3", &[]);
	let Some((Par, Display)) = read(&Clip) else { return };
	assert_eq!(Par, Some((4, 3)), "pasp");
	assert_eq!(Display, (853, 360));
	let Bare = without_pasp(&Clip, "par_h264_43_nopasp.mp4");
	let Some((Par, Display)) = read(&Bare) else { return };
	assert_eq!(Par, None);
	assert_eq!(Display, (853, 360), "from the H.264 VUI");
	let Pal = make("par_h264_1211.mp4", &H264, "setsar=12/11", &[]);
	let Bare = without_pasp(&Pal, "par_h264_1211_nopasp.mp4");
	assert_eq!(read(&Bare).map(|r| r.1), Some((698, 360)), "12:11 from the table");

}

#[test]
fn hevc_pasp_and_vui() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make("par_hevc_43.mp4", &HEVC, "setsar=4/3", &["-tag:v", "hvc1"]);
	let Some((Par, Display)) = read(&Clip) else { return };
	assert_eq!(Par, Some((4, 3)), "pasp");
	assert_eq!(Display, (853, 360));
	let Bare = without_pasp(&Clip, "par_hevc_43_nopasp.mp4");
	let Some((Par, Display)) = read(&Bare) else { return };
	assert_eq!(Par, None);
	assert_eq!(Display, (853, 360), "from the HEVC VUI");

}

#[test]
fn matroska_display_size() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make("par_h264_43.mkv", &H264, "setsar=4/3", &[]);
	let Some((Par, Display)) = read(&Clip) else { return };
	assert_eq!(Par, Some((4, 3)), "DisplayWidth / DisplayHeight");
	assert_eq!(Display, (853, 360));
	let Wide = make("par_hevc_21.mkv", &HEVC, "setsar=9/8", &[]);
	let Some((_, Display)) = read(&Wide) else { return };
	assert_eq!(Display, (720, 360));
	let Webm = make("par_vp9_43.webm", &["-c:v", "libvpx-vp9", "-b:v", "1M"], "setsar=4/3", &[]);
	let Some((Par, Display)) = read(&Webm) else { return };
	assert!(Par.is_some());
	assert_eq!(Display, (853, 360));

}

fn wait_for(What: &str, mut F: impl FnMut() -> bool) {

	let T0 = Instant::now();
	while !F() {
		assert!(T0.elapsed() < Duration::from_secs(20), "timed out waiting for {What}");
		std::thread::sleep(Duration::from_millis(5));
	}

}

#[test]
fn the_window_letterboxes_by_the_display_aspect() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make("par_h264_43.mp4", &H264, "setsar=4/3", &[]);
	let Bg = [0.0, 0.5, 1.0, 1.0];
	let Opts = WindowOptions { background: Bg, audio: false, visible: false, autoplay: false, ..Default::default() };
	let Win = match VideoWindow::open(&Clip, Placement::TopLevel { title: "rustdecoder par".into(), width: 800, height: 600 }, Opts) {
		Ok(W) => W,
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			return;
		}
		Err(E) => panic!("open: {E}"),
	};
	wait_for("the first picture", || Win.state().picture.is_some() && Win.state().presented >= 2);
	let St = Win.state();
	assert_eq!(St.video_size, (853, 360), "the size on show");
	assert_eq!(St.size, (800, 600));
	let Want = letterbox(800, 600, 853, 360);
	assert_eq!(Want, (0, 131, 800, 338));
	let C = Win.capture().unwrap();
	let Bg8 = [0u8, 127, 255];
	let IsBg = |Y: u32| {
		let M = C.mean(0, Y, 800, 1);
		(0..3).all(|K| (M[K] - Bg8[K] as f64).abs() < 1.5)
	};
	assert!(IsBg(0) && IsBg(100) && IsBg(129) && IsBg(130), "bar above");
	assert!(IsBg(470) && IsBg(500) && IsBg(599), "bar below");
	for Y in [131, 132, 300, 467, 468] {
		assert!(!IsBg(Y), "row {Y} should be picture");
	}
	eprintln!("853x360 in 800x600: picture rows {}..{}", Want.1, Want.1 + Want.3 as i32);

}

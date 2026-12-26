#![allow(dead_code)]

pub mod av;
pub mod contclips;
#[cfg(windows)]
pub mod ffcompare;
pub mod fragclips;
pub mod mkvclips;
pub mod tracks;
#[allow(unused_imports)]
pub use fragclips::*;
pub use contclips::*;
pub use mkvclips::*;

use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const CAMERA_CLIP: &str = r"E:\gelen works 2026\dois erzincan\harbi dois\20261011_C5743.MP4";

pub fn have_ffmpeg() -> bool {
	Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|S| S.success())
}

pub fn temp_dir() -> PathBuf {

	let D = std::env::temp_dir().join("rustdecoder-tests");
	std::fs::create_dir_all(&D).unwrap();
	D

}

pub fn make_clip(Name: &str, PixFmt: &str, X265: &str, Noise: bool) -> PathBuf {

	let Out = temp_dir().join(Name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_extension("part.mp4");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let mut C = Command::new("ffmpeg");
	C.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-t", "3"]);
	if Noise {
		C.args(["-vf", "noise=alls=6:allf=t"]);
	}
	let Status = C
		.args(["-c:v", "libx265", "-pix_fmt", PixFmt, "-x265-params"])
		.arg(format!("log-level=error:{X265}"))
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

pub fn make_rotated(Clip: &std::path::Path, Name: &str, CcwDegrees: i32) -> PathBuf {

	let Out = temp_dir().join(Name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_extension("part.mp4");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Status = Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-display_rotation", &CcwDegrees.to_string(), "-i"])
		.arg(Clip)
		.args(["-c", "copy"])
		.arg(&Tmp)
		.status()
		.expect("ffmpeg");
	assert!(Status.success(), "ffmpeg could not rotate {Name}");
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Out

}

pub fn make_h264_clip(Name: &str, X264: &str, Noise: bool) -> PathBuf {

	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(Name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_extension("part.mp4");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let mut C = Command::new("ffmpeg");
	C.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-t", "3"]);
	if Noise {
		C.args(["-vf", "noise=alls=6:allf=t"]);
	}
	let Status = C.args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-x264-params"]).arg(format!("log-level=error:{X264}")).arg(&Tmp).status().expect("ffmpeg");
	assert!(Status.success(), "ffmpeg could not make {Name}");
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Out

}

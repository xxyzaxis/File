#![allow(dead_code)]

use std::path::PathBuf;
use std::process::Command;

use super::temp_dir;

pub const FRAG_H264: &[&str] = &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-x264-params", "log-level=error:keyint=15:min-keyint=15:bframes=3:scenecut=0"];
pub const FRAG_HEVC: &[&str] = &["-c:v", "libx265", "-pix_fmt", "yuv420p", "-x265-params", "log-level=error:keyint=15:min-keyint=15"];

pub fn make_frag(Name: &str, Video: &[&str], Mux: &[&str]) -> PathBuf {

	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(Name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_file_name(format!("part-{Name}"));
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Status = Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-f", "lavfi", "-i", "sine=f=440:r=48000:d=3", "-t", "3", "-vf", "noise=alls=6:allf=t"])
		.args(Video)
		.args(["-c:a", "aac", "-b:a", "96k"])
		.args(Mux)
		.args(["-f", "mp4"])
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

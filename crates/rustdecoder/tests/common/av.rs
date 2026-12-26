#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

use super::temp_dir;

pub fn make_av_clip(Name: &str, Rate: u32, Stereo: bool, Acodec: &[&str]) -> PathBuf {
	make_av_clip_codec(Name, Rate, Stereo, Acodec, false)
}

pub fn make_av_clip_h264(Name: &str, Rate: u32, Stereo: bool, Acodec: &[&str]) -> PathBuf {
	make_av_clip_codec(Name, Rate, Stereo, Acodec, true)
}

fn make_av_clip_codec(Name: &str, Rate: u32, Stereo: bool, Acodec: &[&str], H264: bool) -> PathBuf {

	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(Name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_file_name(format!("part-{Name}"));
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let mut C = Command::new("ffmpeg");
	C.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30"]);
	C.args(["-f", "lavfi", "-i"]).arg(format!("sine=f=440:r={Rate}:d=3"));
	if Stereo {
		C.args(["-f", "lavfi", "-i"]).arg(format!("sine=f=660:r={Rate}:d=3"));
		C.args(["-filter_complex", "[1:a][2:a]amerge=inputs=2[a]", "-map", "0:v", "-map", "[a]"]);
	}
	let Video: &[&str] = if H264 {
		&["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-x264-params", "log-level=error:keyint=15:min-keyint=15:bframes=3:scenecut=0"]
	} else {
		&["-c:v", "libx265", "-pix_fmt", "yuv420p", "-preset", "ultrafast", "-x265-params", "log-level=error:keyint=15:min-keyint=15"]
	};
	let Status = C
		.args(["-t", "3"])
		.args(Video)
		.args(Acodec)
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

pub fn ffmpeg_audio(Clip: &Path) -> Vec<f32> {

	let O = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(Clip).args(["-map", "0:a:0", "-f", "f32le", "-"]).output().expect("ffmpeg");
	assert!(O.status.success(), "ffmpeg could not decode the audio");
	O.stdout.chunks_exact(4).map(|C| f32::from_le_bytes([C[0], C[1], C[2], C[3]])).collect()

}

pub fn ffprobe_audio_start(Clip: &Path) -> f64 {

	let O = Command::new("ffprobe")
		.args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=start_time", "-of", "csv=p=0"])
		.arg(Clip)
		.output()
		.expect("ffprobe");
	String::from_utf8_lossy(&O.stdout).trim().parse().unwrap_or(0.0)

}

pub const AAC: &[&str] = &["-c:a", "aac", "-b:a", "128k"];
pub const PCM16: &[&str] = &["-c:a", "pcm_s16le"];
pub const PCM24: &[&str] = &["-c:a", "pcm_s24le"];

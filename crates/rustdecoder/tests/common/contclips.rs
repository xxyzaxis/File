#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

use super::temp_dir;

pub fn make_av(Name: &str, Video: &[&str], Audio: &[&str], Mux: &[&str]) -> PathBuf {

	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(Name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_file_name(format!("part-{Name}"));
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let mut C = Command::new("ffmpeg");
	C.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-f", "lavfi", "-i", "sine=f=440:r=48000:d=3", "-t", "3"]);
	C.args(Video);
	if Audio.is_empty() {
		C.arg("-an");
	} else {
		C.args(Audio);
	}
	C.args(Mux).arg(&Tmp);
	let Status = C.status().expect("ffmpeg");
	assert!(Status.success(), "ffmpeg could not make {Name}");
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Out

}

#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Pkt {
	pub pts: i64,
	pub dts: i64,
	pub size: u32,
	pub key: bool,
	pub crc: u32,
}

pub fn ffprobe_full(Clip: &Path, Stream: &str) -> Vec<Pkt> {

	let O = Command::new("ffprobe")
		.args(["-v", "error", "-select_streams", Stream, "-show_entries", "packet=pts,dts,size,flags,data_hash", "-show_data_hash", "CRC32", "-of", "compact"])
		.arg(Clip)
		.output()
		.expect("ffprobe");
	assert!(O.status.success(), "ffprobe failed");
	String::from_utf8_lossy(&O.stdout)
		.lines()
		.filter(|L| L.starts_with("packet"))
		.map(|L| {
			let Get = |K: &str| L.split('|').find_map(|F| F.strip_prefix(&format!("{K}="))).unwrap_or("");
			Pkt {
				pts: Get("pts").parse().unwrap_or(i64::MIN),
				dts: Get("dts").parse().unwrap_or(i64::MIN),
				size: Get("size").parse().unwrap(),
				key: Get("flags").starts_with('K'),
				crc: u32::from_str_radix(Get("data_hash").trim_start_matches("CRC32:"), 16).unwrap_or(0),
			}
		})
		.collect()

}

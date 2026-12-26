#![allow(dead_code)]

use std::path::PathBuf;
use std::process::Command;

use super::temp_dir;

static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn make(Name: &str, Freqs: &[u32], Acodec: &[&str], Extra: &[&str]) -> PathBuf {

	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(Name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_file_name(format!("part-{Name}"));
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let mut C = Command::new("ffmpeg");
	C.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=25"]);
	for F in Freqs {
		C.args(["-f", "lavfi", "-i"]).arg(format!("sine=f={F}:r=48000:d=2"));
	}
	C.args(["-map", "0:v"]);
	for I in 0..Freqs.len() {
		C.args(["-map", &format!("{}:a", I + 1)]);
	}
	C.args(["-t", "2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "ultrafast", "-g", "12"]);
	C.args(Acodec).args(Extra);
	if Name.ends_with(".mxf") {
		C.args(["-f", "mxf"]);
	}
	let St = C.arg(&Tmp).status().expect("ffmpeg");
	assert!(St.success(), "ffmpeg could not make {Name}");
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Out

}

pub const PCM24: &[&str] = &["-c:a", "pcm_s24le"];

pub fn two_languages(Ext: &str, Acodec: &[&str]) -> PathBuf {
	make(
		&format!("tracks_two_lang.{Ext}"),
		&[440, 880],
		Acodec,
		&[
			"-metadata:s:a:0", "language=tur", "-metadata:s:a:1", "language=eng", "-metadata:s:a:0", "title=Turkce", "-metadata:s:a:1", "title=English",
			"-metadata:s:a:0", "handler_name=Turkce", "-metadata:s:a:1", "handler_name=English", "-disposition:a:1", "default",
		],
	)
}

pub fn zero_cross_freq(X: &[f32], Ch: usize, Rate: u32) -> f64 {

	let Mono: Vec<f32> = X.chunks_exact(Ch).map(|F| F[0]).collect();
	let (A, B) = (Mono.len() / 10, Mono.len() * 9 / 10);
	let (mut First, mut Last, mut N) = (None, 0.0, 0);
	for I in A..B - 1 {
		if Mono[I] < 0.0 && Mono[I + 1] >= 0.0 {
			let T = I as f64 + (-Mono[I] as f64) / (Mono[I + 1] - Mono[I]) as f64;
			First.get_or_insert(T);
			Last = T;
			N += 1;
		}
	}
	(N - 1) as f64 * Rate as f64 / (Last - First.unwrap())

}

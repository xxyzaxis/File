#![cfg(windows)]

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::av::*;
use common::{have_ffmpeg, temp_dir};
use rustdecoder::audio::AudioDecoder;

struct Diff {
	max: f32,
	rms: f64,
}

fn diff(A: &[f32], B: &[f32]) -> Diff {

	let N = A.len().min(B.len());
	let (mut Max, mut Sum) = (0f32, 0f64);
	for I in 0..N {
		let D = (A[I] - B[I]).abs();
		Max = Max.max(D);
		Sum += (D as f64) * (D as f64);
	}
	Diff { max: Max, rms: (Sum / N.max(1) as f64).sqrt() }

}

fn best_shift(Ours: &[f32], Theirs: &[f32], Ch: usize, Range: i64) -> i64 {

	let X: Vec<f32> = Ours.iter().step_by(Ch).copied().collect();
	let Y: Vec<f32> = Theirs.iter().step_by(Ch).copied().collect();
	let (A, B) = (X.len().min(Y.len()) / 2, X.len().min(Y.len()) / 2 + 4000);
	let mut Best = (f64::MAX, 0i64);
	let mut Order: Vec<i64> = (-Range..=Range).collect();
	Order.sort_by_key(|S| S.abs());
	for S in Order {
		let mut E = 0f64;
		for I in A..B {
			let J = I as i64 - S;
			if J < 0 || J as usize >= Y.len() {
				continue;
			}
			let D = (X[I] - Y[J as usize]) as f64;
			E += D * D;
		}
		if E < Best.0 * 0.5 {
			Best = (E, S);
		}
	}
	Best.1

}

fn make(Name: &str, Rate: u32, Channels: u32, Acodec: &[&str]) -> PathBuf {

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
	match Channels {
		6 => {
			C.args(["-f", "lavfi", "-i"]).arg(format!("aevalsrc=0.5*sin(2*PI*220*t)|0.5*sin(2*PI*330*t)|0.5*sin(2*PI*440*t)|0.3*sin(2*PI*100*t)|0.5*sin(2*PI*550*t)|0.5*sin(2*PI*660*t):s={Rate}:d=3:c=5.1"));
		}
		2 => {
			C.args(["-f", "lavfi", "-i"]).arg(format!("sine=f=440:r={Rate}:d=3"));
			C.args(["-f", "lavfi", "-i"]).arg(format!("sine=f=660:r={Rate}:d=3"));
			C.args(["-filter_complex", "[1:a][2:a]amerge=inputs=2[a]", "-map", "0:v", "-map", "[a]"]);
		}
		_ => {
			C.args(["-f", "lavfi", "-i"]).arg(format!("sine=f=440:r={Rate}:d=3"));
		}
	}
	let Video: &[&str] = if Name.ends_with(".webm") {
		&["-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-b:v", "500k", "-deadline", "realtime", "-cpu-used", "8"]
	} else {
		&["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast"]
	};
	let IsOk = C.args(["-t", "3"]).args(Video).args(Acodec).arg(&Tmp).status().expect("ffmpeg").success();
	assert!(IsOk, "ffmpeg could not make {Name}");
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Out

}

struct Result_ {
	d: Diff,
	ours: usize,
	theirs: usize,
	first: f64,
	shift: i64,
	ch: usize,
	rate: u32,
}

fn compare(Clip: &Path, Label: &str) -> Option<Result_> {

	let mut Dec = match AudioDecoder::open(Clip) {
		Ok(Some(D)) => D,
		Ok(None) => panic!("no audio track in {Clip:?}"),
		Err(rustdecoder::Error::Unsupported(M)) if M.contains("no ") && M.contains("decoder installed") => {
			eprintln!("skipped {Label}: {M}");
			return None;
		}
		Err(E) => panic!("{Label}: open: {E}"),
	};
	let Info = Dec.info().clone();
	let (First, Ours) = Dec.decode_all().unwrap();
	let Theirs = ffmpeg_audio(Clip);
	let Ch = Info.channels as usize;
	let Start = ffprobe_audio_start(Clip);
	let N = Ours.len().min(Theirs.len());
	let Shift = best_shift(&Ours, &Theirs, Ch, 3000);
	let Off = Shift.unsigned_abs() as usize * Ch;
	let D = if Shift >= 0 { diff(&Ours[Off..N], &Theirs[..N - Off]) } else { diff(&Ours[..N - Off], &Theirs[Off..N]) };
	println!(
		"{Label}: {} {} Hz {Ch} ch; ours {} frames from {First:.6} s, ffmpeg {} frames (start {Start:.6} s); max abs diff {:.3e}, rms {:.3e}; best alignment shift {Shift} frames",
		Info.codec,
		Info.sample_rate,
		Ours.len() / Ch,
		Theirs.len() / Ch,
		D.max,
		D.rms
	);
	Some(Result_ { d: D, ours: Ours.len() / Ch, theirs: Theirs.len() / Ch, first: First, shift: Shift, ch: Ch, rate: Info.sample_rate })

}

fn lossy(Name: &str, Rate: u32, Channels: u32, Acodec: &[&str], Max: f32, Rms: f64, LenTol: usize, Shift: i64) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make(Name, Rate, Channels, Acodec);
	let Some(R) = compare(&Clip, Name) else { return };
	assert_eq!(R.rate, Rate);
	assert_eq!(R.ch, Channels as usize);
	assert!(R.first.abs() < 1.0 / Rate as f64, "first sample at {}", R.first);
	assert!(R.ours.abs_diff(R.theirs) <= LenTol, "length {} vs {}", R.ours, R.theirs);
	assert_eq!(R.shift, Shift, "decoded audio is shifted by {} frames", R.shift);
	assert!(R.d.max < Max, "max diff {}", R.d.max);
	assert!(R.d.rms < Rms, "rms {}", R.d.rms);

}

const OPUS: &[&str] = &["-c:a", "libopus", "-b:a", "96k"];
const FLAC: &[&str] = &["-c:a", "flac"];
const MP3: &[&str] = &["-c:a", "libmp3lame", "-b:a", "128k"];
const AC3: &[&str] = &["-c:a", "ac3", "-b:a", "192k"];
const AC3_51: &[&str] = &["-c:a", "ac3", "-b:a", "448k"];
const EAC3: &[&str] = &["-c:a", "eac3", "-b:a", "192k"];
const VORBIS: &[&str] = &["-c:a", "libvorbis", "-q:a", "4"];

#[test]
fn opus_mkv() {
	lossy("cd_opus.mkv", 48000, 2, OPUS, 1e-4, 1e-5, 0, 0);
}

#[test]
fn opus_webm() {
	lossy("cd_opus.webm", 48000, 2, OPUS, 1e-4, 1e-5, 0, 0);
}

#[test]
fn opus_mp4() {
	lossy("cd_opus.mp4", 48000, 2, OPUS, 1e-4, 1e-5, 0, 0);
}

#[test]
fn flac_mkv_is_bit_exact() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make("cd_flac.mkv", 48000, 2, FLAC);
	let Some(R) = compare(&Clip, "flac mkv") else { return };
	assert_eq!((R.ours, R.d.max), (R.theirs, 0.0));
	assert_eq!(R.first, 0.0);

}

#[test]
fn flac_mp4_is_bit_exact() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make("cd_flac.mp4", 48000, 2, &["-c:a", "flac", "-strict", "-2"]);
	let Some(R) = compare(&Clip, "flac mp4") else { return };
	assert_eq!((R.ours, R.d.max), (R.theirs, 0.0));
	assert_eq!(R.first, 0.0);

}

#[test]
fn flac_44k_mono_is_bit_exact() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make("cd_flac_mono44.mkv", 44100, 1, FLAC);
	let Some(R) = compare(&Clip, "flac mono 44.1k") else { return };
	assert_eq!((R.ours, R.d.max), (R.theirs, 0.0));

}

#[test]
fn mp3_mkv() {
	lossy("cd_mp3.mkv", 48000, 2, MP3, 1e-4, 5e-5, 1152, -528);
}

#[test]
fn mp3_mp4() {
	lossy("cd_mp3.mp4", 48000, 2, MP3, 1e-4, 5e-5, 1152, -528);
}

#[test]
fn ac3_mkv() {
	lossy("cd_ac3.mkv", 48000, 2, AC3, 0.01, 1e-3, 1536, 32);
}

#[test]
fn ac3_mp4() {
	lossy("cd_ac3.mp4", 48000, 2, AC3, 0.01, 1e-3, 1536, 32);
}

#[test]
fn ac3_51_mkv() {
	lossy("cd_ac3_51.mkv", 48000, 6, AC3_51, 0.01, 1e-3, 1536, 32);
}

#[test]
fn eac3_mkv() {
	lossy("cd_eac3.mkv", 48000, 2, EAC3, 0.01, 1e-3, 1536, 32);
}

#[test]
fn eac3_mp4() {
	lossy("cd_eac3.mp4", 48000, 2, EAC3, 0.01, 1e-3, 1536, 32);
}

#[test]
fn vorbis_mkv() {
	lossy("cd_vorbis.mkv", 48000, 2, VORBIS, 1e-5, 1e-6, 1024, -128);
}

#[test]
fn vorbis_webm() {
	lossy("cd_vorbis.webm", 48000, 2, VORBIS, 1e-5, 1e-6, 1024, -128);
}

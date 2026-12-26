#![cfg(windows)]

mod common;

use std::path::Path;

use common::av::*;
use common::have_ffmpeg;
use rustdecoder::audio::AudioDecoder;

struct Diff {
	max: f32,
	rms: f64,
	n: usize,
}

fn diff(A: &[f32], B: &[f32]) -> Diff {

	let N = A.len().min(B.len());
	let mut Max = 0f32;
	let mut Sum = 0f64;
	for I in 0..N {
		let D = (A[I] - B[I]).abs();
		Max = Max.max(D);
		Sum += (D as f64) * (D as f64);
	}
	Diff { max: Max, rms: (Sum / N.max(1) as f64).sqrt(), n: N }

}

fn open(Clip: &Path) -> Option<AudioDecoder> {
	match AudioDecoder::open(Clip) {
		Ok(Some(D)) => Some(D),
		Ok(None) => panic!("no audio track in {Clip:?}"),
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			None
		}
		Err(E) => panic!("open: {E}"),
	}
}

fn compare(Name: &str, Rate: u32, Stereo: bool, Acodec: &[&str]) -> Option<(Diff, usize, usize, u32)> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	let Clip = make_av_clip(Name, Rate, Stereo, Acodec);
	let mut Dec = open(&Clip)?;
	let Info = Dec.info().clone();
	let (First, Ours) = Dec.decode_all().unwrap();
	let Theirs = ffmpeg_audio(&Clip);
	let Ch = Info.channels as usize;
	let Start = ffprobe_audio_start(&Clip);
	println!(
		"{Name}: {} {} Hz {} ch; ours {} frames from {First:.6} s, ffmpeg {} frames (ffprobe start {Start:.6} s)",
		Info.codec,
		Info.sample_rate,
		Ch,
		Ours.len() / Ch,
		Theirs.len() / Ch
	);
	assert_eq!(Info.sample_rate, Rate);
	assert_eq!(Ch, if Stereo { 2 } else { 1 });
	assert!(First.abs() < 1.0 / Rate as f64, "first sample at {First}");
	assert!(Start.abs() < 0.001);
	let D = diff(&Ours, &Theirs);
	Some((D, Ours.len() / Ch, Theirs.len() / Ch, Info.sample_rate))

}

#[test]
fn pcm_s16_is_bit_exact() {

	let Some((D, A, B, _)) = compare("av_pcm16.mov", 48000, true, PCM16) else { return };
	println!("pcm s16le: max diff {}, rms {}, {} samples", D.max, D.rms, D.n);
	assert_eq!(A, B);
	assert_eq!(D.max, 0.0);

}

#[test]
fn pcm_s24_is_bit_exact() {

	let Some((D, A, B, _)) = compare("av_pcm24.mov", 48000, true, PCM24) else { return };
	println!("pcm s24le: max diff {}, rms {}, {} samples", D.max, D.rms, D.n);
	assert_eq!(A, B);
	assert_eq!(D.max, 0.0);

}

#[test]
fn pcm_mono_44100_is_bit_exact() {

	let Some((D, A, B, _)) = compare("av_pcm16_mono.mov", 44100, false, PCM16) else { return };
	assert_eq!(A, B);
	assert_eq!(D.max, 0.0);

}

#[test]
fn aac_stereo_48k_matches_ffmpeg() {

	let Some((D, A, B, Rate)) = compare("av_aac_st48.mp4", 48000, true, AAC) else { return };
	println!("aac stereo 48k: max abs diff {:.3e}, rms {:.3e} over {} samples; length {A} vs {B} frames", D.max, D.rms, D.n);
	assert!((A as i64 - B as i64).abs() <= 1024, "{A} vs {B}");
	let _ = Rate;
	assert!(D.max < 2e-3, "max {}", D.max);
	assert!(D.rms < 2e-4, "rms {}", D.rms);

}

#[test]
fn aac_mono_44k_matches_ffmpeg() {

	let Some((D, A, B, _)) = compare("av_aac_mono44.mp4", 44100, false, AAC) else { return };
	println!("aac mono 44.1k: max abs diff {:.3e}, rms {:.3e} over {} samples; length {A} vs {B} frames", D.max, D.rms, D.n);
	assert!((A as i64 - B as i64).abs() <= 1024, "{A} vs {B}");
	assert!(D.max < 2e-3, "max {}", D.max);
	assert!(D.rms < 2e-4, "rms {}", D.rms);

}

fn seek_matches(Name: &str, Rate: u32, Stereo: bool, Acodec: &[&str], Tol: f32) {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make_av_clip(Name, Rate, Stereo, Acodec);
	let Some(mut Dec) = open(&Clip) else { return };
	let Ch = Dec.info().channels as usize;
	let (_, All) = Dec.decode_all().unwrap();
	for T in [0.0, 0.5, 1.0, 1.2345, 2.9] {
		Dec.seek(T);
		let (First, Got) = Dec.decode_all().unwrap();
		let Frame = (T * Rate as f64).round() as usize;
		assert!((First - Frame as f64 / Rate as f64).abs() < 1e-9, "seek {T}: first sample at {First}");
		let Want = &All[Frame * Ch..];
		assert_eq!(Got.len(), Want.len(), "seek {T}");
		let Keep = Got.len() - 2048 * Ch;
		let D = diff(&Got[..Keep], &Want[..Keep]);
		println!("{Name} seek {T}: first at {First:.6}, max diff to linear decode {:.3e}", D.max);
		assert!(D.max <= Tol, "seek {T}: {}", D.max);
	}

}

#[test]
fn seek_pcm() {
	seek_matches("av_pcm16.mov", 48000, true, PCM16, 0.0);
}

#[test]
fn seek_aac() {
	seek_matches("av_aac_st48.mp4", 48000, true, AAC, 1e-4);
}

#[test]
fn tones_are_where_they_should_be() {

	if !have_ffmpeg() {
		return;
	}
	for (Name, Codec) in [("av_pcm16.mov", PCM16), ("av_aac_st48.mp4", AAC)] {
		let Clip = make_av_clip(Name, 48000, true, Codec);
		let Some(mut Dec) = open(&Clip) else { return };
		let (_, Pcm) = Dec.decode_all().unwrap();
		for (Ch, Want) in [(0usize, 440.0f64), (1, 660.0)] {
			let X: Vec<f32> = Pcm.iter().skip(Ch).step_by(2).copied().collect();
			let (A, B) = (X.len() / 10, X.len() * 9 / 10);
			let N = (A..B - 1).filter(|&I| X[I] < 0.0 && X[I + 1] >= 0.0).count();
			let F = N as f64 / ((B - A) as f64 / 48000.0);
			println!("{Name} channel {Ch}: {F:.1} Hz");
			assert!((F - Want).abs() < 3.0, "{Name} ch {Ch}: {F}");
		}
	}

}

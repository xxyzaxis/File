#![cfg(windows)]

mod common;

use std::path::Path;
use std::process::Command;

use common::have_ffmpeg;
use common::tracks::*;
use rustdecoder::audio::AudioDecoder;
use rustdecoder::container;
use rustdecoder::mp4::Movie;

fn movie(P: &Path) -> Movie {
	container::read(&mut std::fs::File::open(P).unwrap()).unwrap()
}

fn ffmpeg_track(Clip: &Path, K: usize) -> Vec<f32> {

	let O = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(Clip).args(["-map", &format!("0:a:{K}"), "-f", "f32le", "-"]).output().expect("ffmpeg");
	assert!(O.status.success());
	O.stdout.chunks_exact(4).map(|C| f32::from_le_bytes([C[0], C[1], C[2], C[3]])).collect()

}

fn lang_clip_checks(Clip: &Path, Names: bool) {

	let M = movie(Clip);
	let List = M.audio_tracks();
	println!("{}: {List:#?}", Clip.display());
	assert_eq!(List.len(), 2, "two separate tracks (different languages, not a group)");
	assert_eq!(List[0].language, "tur");
	assert_eq!(List[1].language, "eng");
	assert!(List.iter().all(|a| a.channels == 1 && a.sample_rate == 48000));
	if Names {
		assert_eq!(List[0].name, "Turkce");
		assert_eq!(List[1].name, "English");
	}
	assert!(!List[0].default, "the first is not marked");
	assert!(List[1].default, "the second is marked");
	assert_eq!(Movie::default_audio_track(&List), Some(1));
	let mut D = AudioDecoder::open(Clip).unwrap().unwrap();
	let (_, Pcm) = D.decode_all().unwrap();
	assert!((zero_cross_freq(&Pcm, 1, 48000) - 880.0).abs() < 5.0);
	let mut D = AudioDecoder::open_choice(Clip, &M, &List[0]).unwrap();
	let (_, Pcm) = D.decode_all().unwrap();
	assert!((zero_cross_freq(&Pcm, 1, 48000) - 440.0).abs() < 5.0);

}

#[test]
fn mkv_two_languages() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	lang_clip_checks(&two_languages("mkv", &["-c:a", "pcm_s16le"]), true);

}

#[test]
fn mp4_two_languages() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = two_languages("mp4", &["-c:a", "aac", "-b:a", "96k"]);
	let M = movie(&Clip);
	let List = M.audio_tracks();
	println!("{List:#?}");
	assert_eq!(List.len(), 2);
	assert_eq!((List[0].language.as_str(), List[1].language.as_str()), ("tur", "eng"));
	assert_eq!((List[0].name.as_str(), List[1].name.as_str()), ("Turkce", "English"));
	assert!(List.iter().all(|a| a.codec == "AAC"));
	assert_eq!(Movie::default_audio_track(&List), Some(1), "{:?}", List.iter().map(|a| a.default).collect::<Vec<_>>());

}

#[test]
fn mov_pcm_two_languages_not_grouped() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = two_languages("mov", &["-c:a", "pcm_s16le"]);
	let List = movie(&Clip).audio_tracks();
	assert_eq!(List.len(), 2, "mono PCM tracks of different languages stay apart");

}

fn group_checks(Clip: &Path, N: usize) {

	let M = movie(Clip);
	let List = M.audio_tracks();
	println!("{}: {List:#?}", Clip.display());
	assert_eq!(List.len(), 1, "one group");
	let G = &List[0];
	assert_eq!(G.channels as usize, N);
	assert_eq!(G.members.len(), N);
	assert_eq!(G.codec, "PCM");
	assert_eq!(Movie::default_audio_track(&List), Some(0));
	let mut D = AudioDecoder::open(Clip).unwrap().unwrap();
	assert!(D.is_group());
	assert_eq!(D.info().channels as usize, N);
	let (First, Got) = D.decode_all().unwrap();
	assert_eq!(First, 0.0);
	let Tracks: Vec<Vec<f32>> = (0..N).map(|K| ffmpeg_track(Clip, K)).collect();
	let Frames = Tracks.iter().map(Vec::len).min().unwrap();
	assert!(Frames > 90_000, "{Frames} frames");
	assert_eq!(Got.len() / N, Frames, "same length as the tracks");
	for F in 0..Frames {
		for (K, T) in Tracks.iter().enumerate() {
			assert_eq!(Got[F * N + K].to_bits(), T[F].to_bits(), "frame {F} channel {K}");
		}
	}
	for K in 0..N {
		let Mono: Vec<f32> = Got.chunks_exact(N).map(|F| F[K]).collect();
		let Hz = zero_cross_freq(&Mono, 1, 48000);
		assert!((Hz - (440.0 + 110.0 * K as f64)).abs() < 5.0, "channel {K}: {Hz} Hz");
	}
	for T in [0.5f64, 1.234567, 0.0] {
		D.seek(T);
		let (At, Part) = D.decode_all().unwrap();
		let Skip = (T * 48000.0).round() as usize;
		assert!((At - Skip as f64 / 48000.0).abs() < 1e-9, "restart at {At}, wanted {T}");
		assert_eq!(Part.len(), (Frames - Skip) * N, "length after seeking to {T}");
		assert_eq!(&Part[..], &Got[Skip * N..Frames * N], "content after seeking to {T}");
	}

}

#[test]
fn mov_four_mono_tracks_are_one_group() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	group_checks(&make("tracks_4mono.mov", &[440, 550, 660, 770], PCM24, &[]), 4);

}

#[test]
fn mxf_four_mono_tracks_are_one_group() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	group_checks(&make("tracks_4mono.mxf", &[440, 550, 660, 770], PCM24, &[]), 4);

}

#[test]
fn mxf_eight_mono_tracks_are_one_group() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let F: Vec<u32> = (0..8).map(|K| 440 + 110 * K).collect();
	group_checks(&make("tracks_8mono.mxf", &F, PCM24, &[]), 8);

}

#[test]
fn a_single_mono_track_is_not_a_group() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = make("tracks_1mono.mov", &[440], PCM24, &[]);
	let List = movie(&Clip).audio_tracks();
	assert_eq!(List.len(), 1);
	assert_eq!(List[0].channels, 1);
	assert!(!AudioDecoder::open(&Clip).unwrap().unwrap().is_group());

}

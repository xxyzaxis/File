#![cfg(windows)]

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::av::*;
use common::have_ffmpeg;
use rustdecoder::audio_out::{AudioOutput, AudioSink, OutputOptions};
use rustdecoder::player::{FakeTime, TimeSource};
use rustdecoder::playback::Playback;

#[derive(Debug, Clone, PartialEq)]
enum Ev {
	Flush,
	Push { pts: f64, frames: usize },
}

#[derive(Default)]
struct St {
	rate: u32,
	channels: usize,
	log: Vec<Ev>,
	pushed: f64,
	base: Option<f64>,
	running: bool,
	played: f64,
	since: f64,
	ended: bool,
	last: Vec<f32>,
}

struct FakeSink {
	time: Arc<FakeTime>,
	st: Mutex<St>,
}

impl FakeSink {
	fn new(Time: Arc<FakeTime>) -> Arc<Self> {
		Arc::new(FakeSink { time: Time, st: Mutex::new(St::default()) })
	}
	fn played(&self, S: &St) -> f64 {
		if S.running { S.played + (self.time.now() - S.since) } else { S.played }
	}
	fn last(&self) -> (usize, Vec<f32>) {

		let S = self.st.lock().unwrap();
		(S.channels, S.last.clone())

	}
	fn log(&self) -> Vec<Ev> {
		self.st.lock().unwrap().log.clone()
	}
}

impl AudioSink for FakeSink {
	fn set_input(&self, Rate: u32, Channels: usize) {

		let mut S = self.st.lock().unwrap();
		S.rate = Rate;
		S.channels = Channels;

	}
	fn push(&self, Pts: f64, Pcm: &[f32]) {

		let mut S = self.st.lock().unwrap();
		let Frames = Pcm.len() / S.channels;
		S.base.get_or_insert(Pts);
		S.pushed += Frames as f64 / S.rate as f64;
		S.last = Pcm.to_vec();
		S.log.push(Ev::Push { pts: Pts, frames: Frames });

	}
	fn end_of_data(&self) {
		self.st.lock().unwrap().ended = true;
	}
	fn buffered(&self) -> f64 {

		let S = self.st.lock().unwrap();
		(S.pushed - self.played(&S)).max(0.0)

	}
	fn flush(&self) {

		let mut S = self.st.lock().unwrap();
		S.log.push(Ev::Flush);
		S.pushed = 0.0;
		S.played = 0.0;
		S.running = false;
		S.base = None;
		S.ended = false;

	}
	fn play(&self) {

		let mut S = self.st.lock().unwrap();
		if !S.running {
			S.since = self.time.now();
			S.running = true;
		}

	}
	fn pause(&self) {

		let mut S = self.st.lock().unwrap();
		if S.running {
			S.played += self.time.now() - S.since;
			S.running = false;
		}

	}
	fn position(&self) -> Option<f64> {

		let S = self.st.lock().unwrap();
		S.base.map(|B| B + self.played(&S))

	}
	fn time_source(&self) -> Arc<dyn TimeSource> {
		self.time.clone()
	}
}

fn clip() -> Option<PathBuf> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	Some(make_av_clip("av_aac_st48.mp4", 48000, true, AAC))

}

fn clip_h264() -> Option<PathBuf> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	Some(make_av_clip_h264("av_h264_aac_st48.mp4", 48000, true, AAC))

}

fn open(P: &std::path::Path, Sink: Arc<FakeSink>) -> Option<Playback> {
	match Playback::open_with_sink(P, 6, Some(Sink)) {
		Ok(P) if !P.has_audio() && P.audio_note().contains("no decoder installed") => {
			eprintln!("skipped: {}", P.audio_note());
			None
		}
		Ok(P) => Some(P),
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			None
		}
		Err(E) => panic!("open: {E}"),
	}
}

fn step(Pb: &mut Playback, Time: &FakeTime) -> Option<rustdecoder::player::Shown> {

	for _ in 0..1000 {
		if Pb.audio_ended() || Pb.sink().is_none_or(|S| S.buffered() > 0.05) {
			break;
		}
		std::thread::sleep(Duration::from_millis(2));
	}
	Time.advance(1.0 / 60.0);
	let Now = Pb.time();
	Pb.player.wait_ahead(Now, Duration::from_secs(5));
	Pb.frame()

}

fn pictures_follow_the_audio_clock_in_order(Clip: PathBuf) {

	let Time = Arc::new(FakeTime::new());
	let Sink = FakeSink::new(Time.clone());
	let Some(mut Pb) = open(&Clip, Sink.clone()) else { return };
	assert!(Pb.has_audio(), "{}", Pb.audio_note());
	Pb.play();
	let mut LastSerial = 0;
	let mut LastPts = -1.0;
	let mut Shown = 0;
	let mut WorstLag = 0.0f64;
	for _ in 0..150 {
		let Some(F) = step(&mut Pb, &Time) else { continue };
		let Now = Pb.time();
		assert!(F.pts <= Now + 1e-9, "a picture from the future: {} at {Now}", F.pts);
		WorstLag = WorstLag.max(Now - F.pts);
		if F.serial != LastSerial {
			assert!(F.pts > LastPts, "pictures out of order: {} after {LastPts}", F.pts);
			LastPts = F.pts;
			LastSerial = F.serial;
			Shown += 1;
		}
		let A = Pb.audio_position().unwrap();
		assert!((A - Now).abs() < 1e-6, "audio {A} clock {Now}");
	}
	let St = Pb.stats();
	println!("2.5 s at 60 Hz: {Shown} pictures, dropped {}, late {}, worst lag {:.1} ms", St.dropped, St.late, WorstLag * 1000.0);
	assert!(Shown >= 70 && Shown <= 76, "{Shown} pictures in 2.5 s of 30 fps");
	assert_eq!(St.dropped, 0);
	assert!(WorstLag <= 1.0 / 30.0 + 0.002);
	let Log = Sink.log();
	let mut Next = 0.0;
	let mut Total = 0usize;
	for E in &Log {
		match E {
			Ev::Push { pts: Pts, frames: Frames } => {
				assert!((Pts - Next).abs() < 1e-6, "audio gap: block at {Pts}, expected {Next}");
				Next = Pts + *Frames as f64 / 48000.0;
				Total += Frames;
			}
			Ev::Flush => panic!("flush without a seek"),
		}
	}
	println!("audio queued: {Total} frames ({Next:.3} s) in {} blocks", Log.len());
	assert!(Next >= 2.5, "audio ahead of the clock");

}

fn seeking_lands_both_sides_on_the_target(Clip: PathBuf) {

	let Time = Arc::new(FakeTime::new());
	let Sink = FakeSink::new(Time.clone());
	let Some(mut Pb) = open(&Clip, Sink.clone()) else { return };
	Pb.play();
	for _ in 0..20 {
		step(&mut Pb, &Time);
	}
	for (N, Target) in [1.5f64, 0.2, 2.9, 0.0].into_iter().enumerate() {
		Pb.seek(Target);
		assert!(Pb.is_playing());
		assert!((Pb.time() - Target).abs() < 1e-9, "clock at {} after seek to {Target}", Pb.time());
		let mut FirstBlock = None;
		for _ in 0..200 {
			let Log = Sink.log();
			let Flush = Log.iter().rposition(|E| *E == Ev::Flush).expect("no flush");
			if let Some(E) = Log[Flush..].iter().find(|E| matches!(E, Ev::Push { .. })) {
				FirstBlock = Some(E.clone());
				break;
			}
			std::thread::sleep(Duration::from_millis(5));
		}
		let Some(Ev::Push { pts: Pts, .. }) = FirstBlock else { panic!("no audio after the seek to {Target}") };
		assert!((Pts - Target).abs() < 1.0 / 48000.0, "audio restarts at {Pts}, target {Target}");
		let mut First = None;
		for _ in 0..30 {
			if let Some(F) = step(&mut Pb, &Time) {
				First = Some(F);
				break;
			}
		}
		let F = First.expect("no picture after the seek");
		let After = Pb.time();
		println!("seek {N} to {Target}: audio restarts at {Pts:.6}, first picture {:.4} (clock {After:.4})", F.pts);
		assert!(F.pts <= After + 1e-9 && After - F.pts <= 1.0 / 30.0 + 1e-6, "picture {} for clock {After}", F.pts);
		let mut Last = F.pts;
		for _ in 0..30 {
			if let Some(G) = step(&mut Pb, &Time)
				&& G.pts != Last
			{
				assert!(G.pts > Last, "out of order after a seek");
				Last = G.pts;
			}
		}
		let A = Pb.audio_position().unwrap();
		assert!((A - Pb.time()).abs() < 1e-6, "audio {A} clock {}", Pb.time());
	}

}

#[test]
fn paused_playback_stands_still() {

	let Some(clip) = clip() else { return };
	let Time = Arc::new(FakeTime::new());
	let Sink = FakeSink::new(Time.clone());
	let Some(mut Pb) = open(&clip, Sink) else { return };
	Pb.play();
	for _ in 0..30 {
		step(&mut Pb, &Time);
	}
	Pb.pause();
	let T = Pb.time();
	let A = Pb.audio_position().unwrap();
	Time.advance(5.0);
	assert_eq!(Pb.time(), T);
	assert_eq!(Pb.audio_position().unwrap(), A);
	Pb.play();
	Time.advance(0.5);
	assert!((Pb.time() - T - 0.5).abs() < 1e-6);

}

#[test]
fn no_audio_track_keeps_the_system_clock() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = common::make_clip("m10_plain.mp4", "yuv420p10le", "bframes=2", false);
	let Time = Arc::new(FakeTime::new());
	let Sink = FakeSink::new(Time);
	let Some(Pb) = open(&Clip, Sink) else { return };
	assert!(!Pb.has_audio());
	assert_eq!(Pb.audio_note(), "no audio track");

}

#[test]
fn muted_device_clock_runs_in_real_time() {

	let Out = match AudioOutput::open(OutputOptions { muted: true, volume: 1.0 }) {
		Ok(O) => O,
		Err(E) => {
			eprintln!("skipped: {E}");
			return;
		}
	};
	let (Rate, Ch) = Out.device_format();
	println!("device: {} Hz {} ch ({})", Rate, Ch, Out.device_name());
	let SrcRate = 44100u32;
	Out.set_input(SrcRate, 2);
	let Tone: Vec<f32> = (0..SrcRate as usize * 2).flat_map(|I| {
		let V = (I as f64 * 2.0 * std::f64::consts::PI * 440.0 / SrcRate as f64).sin() as f32 * 0.5;
		[V, V]
	}).collect();
	Out.push(10.0, &Tone);
	assert!((Out.buffered() - 2.0).abs() < 0.05, "buffered {}", Out.buffered());
	let Clock = Out.time_source();
	let C0 = Clock.now();
	Out.play();
	let T0 = std::time::Instant::now();
	let mut Last = C0;
	for _ in 0..20 {
		std::thread::sleep(Duration::from_millis(25));
		let C = Clock.now();
		assert!(C >= Last, "clock went back: {C} after {Last}");
		Last = C;
	}
	let Wall = T0.elapsed().as_secs_f64();
	let Adv = Clock.now() - C0;
	let Pos = Out.position().unwrap();
	println!("muted device: clock advanced {Adv:.4} s in {Wall:.4} s wall, position {Pos:.4}, {} device periods, {} under-runs", Out.device_periods(), Out.underruns());
	assert!((Adv - Wall).abs() < 0.06, "clock {Adv} wall {Wall}");
	assert!((Pos - 10.0 - Adv).abs() < 0.03);
	assert!(Out.device_periods() > 5);
	Out.pause();
	let P = Clock.now();
	std::thread::sleep(Duration::from_millis(200));
	assert!((Clock.now() - P).abs() < 1e-6);
	Out.flush();
	assert!(Out.position().is_none());
	Out.push(20.0, &Tone[..44100]);
	Out.play();
	std::thread::sleep(Duration::from_millis(300));
	let Pos = Out.position().unwrap();
	println!("after flush: position {Pos:.4} (started at 20.0)");
	assert!(Pos > 20.2 && Pos < 20.45, "{Pos}");
	Out.pause();

}

#[test]
fn muted_device_under_run_stops_the_clock() {

	let Out = match AudioOutput::open(OutputOptions::default()) {
		Ok(O) => O,
		Err(E) => {
			eprintln!("skipped: {E}");
			return;
		}
	};
	let (Rate, Ch) = Out.device_format();
	Out.set_input(Rate, Ch);
	Out.push(0.0, &vec![0.0f32; (Rate as usize * 3 / 10) * Ch]);
	let Clock = Out.time_source();
	let C0 = Clock.now();
	Out.play();
	std::thread::sleep(Duration::from_millis(900));
	let Adv = Clock.now() - C0;
	println!("0.3 s queued, 0.9 s wall: clock advanced {Adv:.3} s, under-runs {}", Out.underruns());
	assert!(Adv > 0.25 && Adv < 0.36, "{Adv}");
	assert!(Out.underruns() >= 1);
	Out.end_of_data();
	let C1 = Clock.now();
	std::thread::sleep(Duration::from_millis(600));
	assert!(Clock.now() - C1 > 0.3, "{}", Clock.now() - C1);
	Out.pause();

}

macro_rules! both {
	($($name:ident),*) => {
		mod hevc {
			use super::*;
			$(#[test] fn $name() { if let Some(c) = clip() { super::$name(c) } })*
		}
		mod h264 {
			use super::*;
			$(#[test] fn $name() { if let Some(c) = clip_h264() { super::$name(c) } })*
		}
	};
}

both!(pictures_follow_the_audio_clock_in_order, seeking_lands_both_sides_on_the_target);

const MKV_H264: &[&str] = &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-x264-params", "log-level=error:keyint=15:min-keyint=15:bframes=3:scenecut=0"];
const MKV_HEVC: &[&str] = &["-c:v", "libx265", "-pix_fmt", "yuv420p", "-preset", "ultrafast", "-x265-params", "log-level=error:keyint=15:min-keyint=15"];
const MKV_VP9: &[&str] = &["-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-deadline", "good", "-cpu-used", "5", "-g", "15", "-b:v", "1M"];

fn mkv_clip(Name: &str, Video: &[&str], Audio: &[&str]) -> Option<PathBuf> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	Some(common::make_mkv(Name, Video, Audio, &[]))

}

macro_rules! containers {
	($($m:ident: $name:expr, $video:expr, $audio:expr;)*) => {
		$(mod $m {
			use super::*;
			fn clip() -> Option<PathBuf> { mkv_clip($name, $video, $audio) }
			#[test] fn pictures_follow_the_audio_clock_in_order() { if let Some(c) = clip() { super::pictures_follow_the_audio_clock_in_order(c) } }
			#[test] fn seeking_lands_both_sides_on_the_target() { if let Some(c) = clip() { super::seeking_lands_both_sides_on_the_target(c) } }
		})*
	};
}

containers! {
	mkv_h264_aac: "pb_h264_aac.mkv", MKV_H264, &["-c:a", "aac", "-b:a", "96k"];
	mkv_hevc_pcm: "pb_hevc_pcm.mkv", MKV_HEVC, &["-c:a", "pcm_s16le"];
	mkv_vp9_pcm: "pb_vp9_pcm.mkv", MKV_VP9, &["-c:a", "pcm_s16le"];
	mkv_vp9_aac: "pb_vp9_aac.mkv", MKV_VP9, &["-c:a", "aac", "-b:a", "96k"];
	webm_vp9_opus: "pb_vp9_opus.webm", MKV_VP9, &["-c:a", "libopus", "-b:a", "64k"];
	webm_vp9_vorbis: "pb_vp9_vorbis.webm", MKV_VP9, &["-c:a", "libvorbis", "-b:a", "64k"];
	mkv_h264_flac: "pb_h264_flac.mkv", MKV_H264, &["-c:a", "flac"];
	mkv_h264_mp3: "pb_h264_mp3.mkv", MKV_H264, &["-c:a", "libmp3lame", "-b:a", "128k"];
}

macro_rules! fragmented {
	($($m:ident: $name:expr, $video:expr, $mux:expr;)*) => {
		$(mod $m {
			use super::*;
			fn clip() -> Option<PathBuf> {
				if !have_ffmpeg() {
					eprintln!("skipped: ffmpeg not found");
					return None;
				}
				Some(common::make_frag($name, $video, $mux))
			}
			#[test] fn pictures_follow_the_audio_clock_in_order() { if let Some(c) = clip() { super::pictures_follow_the_audio_clock_in_order(c) } }
			#[test] fn seeking_lands_both_sides_on_the_target() { if let Some(c) = clip() { super::seeking_lands_both_sides_on_the_target(c) } }
		})*
	};
}

fragmented! {
	frag_h264_empty_moov: "frag_h264_dash_neg.mp4", common::FRAG_H264, &["-movflags", "+dash+negative_cts_offsets"];
	frag_h264_mixed: "frag_h264_mixed_neg.mp4", common::FRAG_H264, &["-movflags", "frag_keyframe+negative_cts_offsets"];
	frag_hevc_cmaf: "frag_hevc_cmaf.mp4", common::FRAG_HEVC, &["-movflags", "+cmaf"];
	frag_h264_cmaf: "frag_h264_cmaf.mp4", common::FRAG_H264, &["-movflags", "+cmaf"];
}

#[test]
fn mkv_without_a_decoder_plays_without_sound_and_says_so() {

	let Name = "pb_vp9_ac3.mkv";
	let Some(Clip) = mkv_clip(Name, MKV_VP9, &["-c:a", "ac3", "-b:a", "128k"]) else { return };
	let Time = Arc::new(FakeTime::new());
	let Sink = FakeSink::new(Time);
	let Some(mut Pb) = open(&Clip, Sink) else { return };
	if Pb.has_audio() {
		println!("{Name}: this machine has an AC-3 decoder");
		return;
	}
	println!("{Name}: audio note: {}", Pb.audio_note());
	assert!(Pb.audio_note().contains("not playable") && Pb.audio_note().contains("AC-3"), "{}", Pb.audio_note());
	Pb.play();
	let T0 = std::time::Instant::now();
	let mut Shown = 0;
	let mut Last = -1.0;
	while T0.elapsed() < Duration::from_millis(1200) {
		Pb.player.wait_ahead(Pb.time(), Duration::from_millis(50));
		if let Some(F) = Pb.frame()
			&& F.pts != Last
		{
			Last = F.pts;
			Shown += 1;
		}
		std::thread::sleep(Duration::from_millis(8));
	}
	println!("{Name}: {Shown} pictures in 1.2 s of wall time, clock at {:.3}", Pb.time());
	assert!(Shown >= 25, "{Shown}");
	assert!(Pb.time() > 1.0 && Pb.time() < 1.5);

}

fn clip_prores() -> Option<PathBuf> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	static LOCK: Mutex<()> = Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = common::temp_dir().join("av_prores_pcm_st48.mov");
	if Out.exists() {
		return Some(Out);
	}
	let Tmp = Out.with_file_name("part-av_prores_pcm_st48.mov");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Status = std::process::Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-f", "lavfi", "-i", "sine=f=440:r=48000:d=3", "-f", "lavfi", "-i", "sine=f=660:r=48000:d=3"])
		.args(["-filter_complex", "[1:a][2:a]amerge=inputs=2[a]", "-map", "0:v", "-map", "[a]", "-t", "3"])
		.args(["-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le", "-c:a", "pcm_s16le", "-f", "mov"])
		.arg(&Tmp)
		.status()
		.expect("ffmpeg");
	assert!(Status.success(), "ffmpeg could not make the ProRes clip");
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Some(Out)

}

mod mpegts {
	use super::*;

	fn clip_ts() -> Option<PathBuf> {

		if !have_ffmpeg() {
			eprintln!("skipped: ffmpeg not found");
			return None;
		}
		let V = &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-x264-params", "log-level=error:keyint=15:min-keyint=15:bframes=3:scenecut=0"];
		Some(common::make_av("pb_h264_aac.ts", V, AAC, &["-f", "mpegts"]))

	}
	#[test]
	fn pictures_follow_the_audio_clock_in_order() {
		if let Some(C) = clip_ts() {
			super::pictures_follow_the_audio_clock_in_order(C)
		}
	}
	#[test]
	fn seeking_lands_both_sides_on_the_target() {
		if let Some(C) = clip_ts() {
			super::seeking_lands_both_sides_on_the_target(C)
		}
	}
}

mod prores {
	use super::*;
	#[test]
	fn pictures_follow_the_audio_clock_in_order() {
		if let Some(C) = clip_prores() {
			super::pictures_follow_the_audio_clock_in_order(C)
		}
	}
	#[test]
	fn seeking_lands_both_sides_on_the_target() {
		if let Some(C) = clip_prores() {
			super::seeking_lands_both_sides_on_the_target(C)
		}
	}
}

fn clip_dnxhr() -> Option<PathBuf> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	static LOCK: Mutex<()> = Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = common::temp_dir().join("av_dnxhr_pcm_st48.mov");
	if Out.exists() {
		return Some(Out);
	}
	let Tmp = Out.with_file_name("part-av_dnxhr_pcm_st48.mov");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Status = std::process::Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-f", "lavfi", "-i", "sine=f=440:r=48000:d=3", "-f", "lavfi", "-i", "sine=f=660:r=48000:d=3"])
		.args(["-filter_complex", "[1:a][2:a]amerge=inputs=2[a]", "-map", "0:v", "-map", "[a]", "-t", "3"])
		.args(["-c:v", "dnxhd", "-profile:v", "dnxhr_hq", "-pix_fmt", "yuv422p", "-c:a", "pcm_s16le", "-f", "mov"])
		.arg(&Tmp)
		.status()
		.expect("ffmpeg");
	assert!(Status.success(), "ffmpeg could not make the DNxHR clip");
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Some(Out)

}

mod dnxhr {
	use super::*;
	#[test]
	fn pictures_follow_the_audio_clock_in_order() {
		if let Some(C) = clip_dnxhr() {
			super::pictures_follow_the_audio_clock_in_order(C)
		}
	}
	#[test]
	fn seeking_lands_both_sides_on_the_target() {
		if let Some(C) = clip_dnxhr() {
			super::seeking_lands_both_sides_on_the_target(C)
		}
	}
}

#[test]
fn device_reopen_keeps_the_clock_and_the_sound() {

	let Out = match AudioOutput::open(OutputOptions { muted: true, volume: 1.0 }) {
		Ok(O) => O,
		Err(E) => {
			eprintln!("skipped: {E}");
			return;
		}
	};
	let SrcRate = 44100u32;
	Out.set_input(SrcRate, 2);
	let Tone: Vec<f32> = (0..SrcRate as usize * 4).flat_map(|I| {
		let V = (I as f64 * 2.0 * std::f64::consts::PI * 440.0 / SrcRate as f64).sin() as f32 * 0.5;
		[V, V]
	}).collect();
	Out.push(10.0, &Tone);
	let Clock = Out.time_source();
	Out.play();
	std::thread::sleep(Duration::from_millis(400));
	assert_eq!(Out.reopens(), 0);
	for Round in 1..=3u64 {
		let Before = Clock.now();
		let PosBefore = Out.position().unwrap();
		let Periods = Out.device_periods();
		let T0 = std::time::Instant::now();
		assert!(Out.force_reopen(), "the reopen did not happen");
		let Took = T0.elapsed().as_secs_f64();
		let After = Clock.now();
		let PosAfter = Out.position().unwrap();
		let Step = After - Before;
		println!("reopen {Round}: took {Took:.3} s, clock {Before:.3} -> {After:.3} (+{Step:.3}), position {PosBefore:.3} -> {PosAfter:.3}, buffered {:.3}", Out.buffered());
		assert!(Step >= 0.0 && Step < Took + 0.03, "clock stepped by {Step}");
		assert!((PosAfter - 10.0 - After).abs() < 0.03, "position {PosAfter} against clock {After}");
		assert_eq!(Out.reopens(), Round);
		let T1 = std::time::Instant::now();
		std::thread::sleep(Duration::from_millis(400));
		let Adv = Clock.now() - After;
		let Wall = T1.elapsed().as_secs_f64();
		assert!((Adv - Wall).abs() < 0.06, "after the reopen: clock {Adv} wall {Wall}");
		assert!(Out.device_periods() > Periods + 10, "no device periods on the new stream");
	}
	let B = Out.buffered();
	let Expect = 4.0 - Clock.now() - 0.1;
	assert!((B - Expect).abs() < 0.08, "buffered {B}, expected {Expect}");
	Out.pause();
	let P = Clock.now();
	assert!(Out.force_reopen());
	let P2 = Clock.now();
	assert!(P2 >= P && P2 - P < 0.1, "{P} {P2}");
	std::thread::sleep(Duration::from_millis(200));
	assert!((Clock.now() - P2).abs() < 1e-6, "the clock ran while paused");
	Out.flush();
	assert!(Out.position().is_none());
	Out.push(20.0, &Tone[..44100 * 2]);
	Out.play();
	std::thread::sleep(Duration::from_millis(300));
	let Pos = Out.position().unwrap();
	assert!(Pos > 20.2 && Pos < 20.45, "{Pos}");
	Out.pause();

}

use common::tracks::*;

fn wait_block(Pb: &mut Playback, Time: &FakeTime, Sink: &FakeSink) -> (usize, Vec<f32>) {

	for _ in 0..100 {
		step(Pb, Time);
		if let Some(Ev::Push { .. }) = Sink.log().last() {
			let (Ch, Pcm) = Sink.last();
			if Pcm.len() >= 1024 * Ch {
				return (Ch, Pcm);
			}
		}
	}
	panic!("no sound queued");

}

#[test]
fn switching_the_audio_track_while_playing() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = two_languages("mkv", &["-c:a", "pcm_s16le"]);
	let Time = Arc::new(FakeTime::new());
	let Sink = FakeSink::new(Time.clone());
	let Some(mut Pb) = open(&Clip, Sink.clone()) else { return };
	assert_eq!(Pb.audio_tracks().len(), 2);
	assert_eq!(Pb.audio_track(), Some(1), "the default (English, 880 Hz) plays first");
	Pb.play();
	for _ in 0..20 {
		step(&mut Pb, &Time);
	}
	let (Ch, Pcm) = wait_block(&mut Pb, &Time, &Sink);
	assert!((zero_cross_freq(&Pcm, Ch, 48000) - 880.0).abs() < 8.0);
	let T = Pb.time();
	let Flushes = Sink.log().iter().filter(|E| **E == Ev::Flush).count();
	let T0 = std::time::Instant::now();
	Pb.set_audio_track(0).unwrap();
	let Took = T0.elapsed();
	println!("switch took {Took:?} at {T:.3} s");
	assert!(Took < Duration::from_millis(250), "switch took {Took:?}");
	assert_eq!(Pb.audio_track(), Some(0));
	assert!(Pb.is_playing());
	let Log = Sink.log();
	assert_eq!(Log.iter().filter(|E| **E == Ev::Flush).count(), Flushes + 1, "one flush for the switch");
	let Flush = Log.iter().rposition(|E| *E == Ev::Flush).unwrap();
	let Some(Ev::Push { pts: Pts, .. }) = Log[Flush..].iter().find(|E| matches!(E, Ev::Push { .. })).cloned() else { panic!("no sound after the switch") };
	assert!((Pts - T).abs() < 1.0 / 48000.0 + 1e-9, "new track starts at {Pts}, switch at {T}");
	let (Ch, Pcm) = wait_block(&mut Pb, &Time, &Sink);
	assert!((zero_cross_freq(&Pcm, Ch, 48000) - 440.0).abs() < 8.0);
	let A = Pb.audio_position().unwrap();
	assert!((A - Pb.time()).abs() < 0.05, "audio {A} clock {}", Pb.time());
	Pb.pause();
	Pb.set_audio_track(1).unwrap();
	assert!(!Pb.is_playing());
	Pb.play();
	let (Ch, Pcm) = wait_block(&mut Pb, &Time, &Sink);
	assert!((zero_cross_freq(&Pcm, Ch, 48000) - 880.0).abs() < 8.0);
	assert!(Pb.set_audio_track(5).is_err());

}

#[test]
fn camera_tracks_play_as_front_pair_and_stay_aligned_over_a_seek() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = make("tracks_4mono.mxf", &[440, 550, 660, 770], common::tracks::PCM24, &[]);
	let Time = Arc::new(FakeTime::new());
	let Sink = FakeSink::new(Time.clone());
	let Some(mut Pb) = open(&Clip, Sink.clone()) else { return };
	assert_eq!(Pb.audio_tracks().len(), 1);
	assert_eq!(Pb.audio_tracks()[0].channels, 4);
	Pb.play();
	let (Ch, Pcm) = wait_block(&mut Pb, &Time, &Sink);
	assert_eq!(Ch, 2);
	assert!((zero_cross_freq(&Pcm, 2, 48000) - 440.0).abs() < 8.0);
	let Right: Vec<f32> = Pcm.chunks_exact(2).map(|F| F[1]).collect();
	assert!((zero_cross_freq(&Right, 1, 48000) - 550.0).abs() < 8.0);
	for Target in [1.0f64, 0.3] {
		Pb.seek(Target);
		let (_, Pcm) = wait_block(&mut Pb, &Time, &Sink);
		let Right: Vec<f32> = Pcm.chunks_exact(2).map(|F| F[1]).collect();
		assert!((zero_cross_freq(&Pcm, 2, 48000) - 440.0).abs() < 8.0);
		assert!((zero_cross_freq(&Right, 1, 48000) - 550.0).abs() < 8.0);
	}

}

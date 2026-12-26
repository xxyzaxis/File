#![cfg(windows)]

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{have_ffmpeg, make_av};
use rustdecoder::audio_out::AudioSink;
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
}

struct FakeSink {
	time: Arc<FakeTime>,
	st: Mutex<St>,
}

impl FakeSink {
	fn played(&self, S: &St) -> f64 {
		if S.running { S.played + (self.time.now() - S.since) } else { S.played }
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
		S.log.push(Ev::Push { pts: Pts, frames: Frames });

	}
	fn end_of_data(&self) {}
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

#[test]
fn mpeg2_ps_with_mp2_plays_and_seeks() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let V = ["-c:v", "mpeg2video", "-pix_fmt", "yuv420p", "-b:v", "3M", "-g", "12", "-bf", "2", "-s", "640x360", "-r", "25"];
	let A = ["-c:a", "mp2", "-b:a", "128k", "-ac", "2", "-ar", "48000"];
	let Clip = make_av("pb_mpeg2_mp2.mpg", &V, &A, &["-f", "mpeg"]);
	let Time = Arc::new(FakeTime::new());
	let Sink = Arc::new(FakeSink { time: Time.clone(), st: Mutex::new(St::default()) });
	let mut Pb = match Playback::open_with_sink(&Clip, 6, Some(Sink.clone())) {
		Ok(P) => P,
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			return;
		}
		Err(E) => panic!("open: {E}"),
	};
	if !Pb.has_audio() {
		eprintln!("skipped: no MP2 decoder ({})", Pb.audio_note());
		return;
	}
	Pb.play();
	let mut LastSerial = 0;
	let mut LastPts = -1.0;
	let mut Shown = 0;
	for _ in 0..90 {
		let Some(F) = step(&mut Pb, &Time) else { continue };
		let Now = Pb.time();
		assert!(F.pts <= Now + 1e-9, "a picture from the future: {} at {Now}", F.pts);
		if F.serial != LastSerial {
			assert!(F.pts > LastPts, "pictures out of order: {} after {LastPts}", F.pts);
			LastPts = F.pts;
			LastSerial = F.serial;
			Shown += 1;
		}
		let Apos = Pb.audio_position().unwrap();
		assert!((Apos - Now).abs() < 1e-6, "audio {Apos} clock {Now}");
	}
	let St = Pb.stats();
	println!("1.5 s at 60 Hz: {Shown} pictures, dropped {}", St.dropped);
	assert!((35..=39).contains(&Shown), "{Shown} pictures in 1.5 s of 25 fps");
	assert_eq!(St.dropped, 0);
	let mut Next: Option<f64> = None;
	let mut Total = 0usize;
	for E in &Sink.st.lock().unwrap().log {
		match E {
			Ev::Push { pts: Pts, frames: Frames } => {
				if let Some(N) = Next {
					assert!((Pts - N).abs() < 1e-6, "audio gap: block at {Pts}, expected {N}");
				}
				Next = Some(Pts + *Frames as f64 / 48000.0);
				Total += Frames;
			}
			Ev::Flush => panic!("flush without a seek"),
		}
	}
	println!("audio queued: {Total} frames");
	assert!(Next.unwrap_or(0.0) >= 1.5, "audio behind the clock");
	for Target in [1.0f64, 0.2, 0.0] {
		Pb.seek(Target);
		assert!((Pb.time() - Target).abs() < 1e-3, "clock {} after a seek to {Target}", Pb.time());
		let mut First = None;
		for _ in 0..40 {
			if let Some(F) = step(&mut Pb, &Time) {
				First = Some(F);
				break;
			}
		}
		let F = First.expect("no picture after the seek");
		let After = Pb.time();
		println!("seek to {Target}: first picture {:.4} (clock {After:.4})", F.pts);
		assert!(F.pts <= After + 1e-9 && After - F.pts <= 1.0 / 25.0 + 1e-6, "picture {} for clock {After}", F.pts);
	}

}

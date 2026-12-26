use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::audio_out::AudioSink;
use crate::clock::Clock;
use crate::source::{Frame, Media};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerState {
	pub playing: bool,
	pub position: f64,
	pub duration: f64,
	pub ended: bool,
}

#[derive(Default)]
struct Ctl {
	playing: bool,
	looping: bool,
	volume: f32,
	muted: bool,
	position: f64,
	ended: bool,
	seek: Option<f64>,
	generation: u64,
}

struct Shared {
	ctl: Mutex<Ctl>,
	queue: Mutex<VecDeque<Arc<Frame>>>,
	current: Mutex<Option<Arc<Frame>>>,
	stop: AtomicBool,
	duration: f64,
	frame_dur: f64,
}

fn lock<T>(M: &Mutex<T>) -> MutexGuard<'_, T> {
	M.lock().unwrap_or_else(|E| E.into_inner())
}

pub struct Player {
	shared: Arc<Shared>,
	threads: Vec<JoinHandle<()>>,
}

impl Player {
	pub fn new(media: Media, Sink: Box<dyn AudioSink>) -> Player {

		let Info = media.info();
		let Fps = Info.video.as_ref().map(|V| V.frame_rate.as_f64()).filter(|F| *F > 0.0).unwrap_or(25.0);
		let Shared = Arc::new(Shared {
			ctl: Mutex::new(Ctl { volume: 1.0, ..Default::default() }),
			queue: Mutex::new(VecDeque::new()),
			current: Mutex::new(None),
			stop: AtomicBool::new(false),
			duration: media.duration(),
			frame_dur: 1.0 / Fps,
		});
		let mut Threads = Vec::new();
		if Info.has_video() {
			let (S, M) = (Shared.clone(), media.clone());
			Threads.push(std::thread::Builder::new().name("player-video".into()).spawn(move || video_loop(&S, &M)).expect("player video thread"));
		}
		let S = Shared.clone();
		Threads.push(std::thread::Builder::new().name("player-clock".into()).spawn(move || clock_loop(&S, &media, Sink)).expect("player clock thread"));
		Player { shared: Shared, threads: Threads }

	}

	pub fn play(&mut self) {

		let mut C = lock(&self.shared.ctl);
		if C.ended {
			C.seek = Some(0.0);
			C.position = 0.0;
			C.generation += 1;
			C.ended = false;
		}
		C.playing = true;

	}

	pub fn pause(&mut self) {
		lock(&self.shared.ctl).playing = false;
	}

	pub fn seek(&mut self, T: f64) {

		let T = T.clamp(0.0, self.shared.duration.max(0.0));
		let mut C = lock(&self.shared.ctl);
		C.seek = Some(T);
		C.position = T;
		C.generation += 1;
		C.ended = false;

	}

	pub fn set_loop(&mut self, On: bool) {
		lock(&self.shared.ctl).looping = On;
	}

	pub fn set_volume(&mut self, V: f32) {
		lock(&self.shared.ctl).volume = V.clamp(0.0, 1.0);
	}

	pub fn set_mute(&mut self, On: bool) {
		lock(&self.shared.ctl).muted = On;
	}

	pub fn state(&self) -> PlayerState {

		let C = lock(&self.shared.ctl);
		PlayerState { playing: C.playing, position: C.position, duration: self.shared.duration, ended: C.ended }

	}

	pub fn current_frame(&self) -> Option<Arc<Frame>> {

		let Pos = lock(&self.shared.ctl).position;
		let Eps = self.shared.frame_dur * 0.5;
		let mut Q = lock(&self.shared.queue);
		while Q.len() >= 2 && Q[1].pts <= Pos + Eps {
			Q.pop_front();
		}
		let mut Cur = lock(&self.shared.current);
		if let Some(F) = Q.front().filter(|F| F.pts <= Pos + Eps) {
			*Cur = Some(F.clone());
		}
		Cur.clone()

	}
}

impl Drop for Player {
	fn drop(&mut self) {

		self.shared.stop.store(true, Ordering::Relaxed);
		self.threads.clear();

	}
}

fn video_loop(S: &Shared, media: &Media) {

	let Fd = S.frame_dur;
	let mut SeenGen = u64::MAX;
	let mut Next = 0.0f64;
	while !S.stop.load(Ordering::Relaxed) {
		let (G, Pos, Playing) = {
			let C = lock(&S.ctl);
			(C.generation, C.position, C.playing)
		};
		if G != SeenGen {
			SeenGen = G;
			lock(&S.queue).clear();
			Next = Pos;
		}
		if Next + Fd < Pos {
			Next = Pos;
		}
		let Full = lock(&S.queue).len() >= 8usize;
		if Full || Next >= S.duration {
			std::thread::sleep(Duration::from_millis(if Playing { 3 } else { 15 }));
			continue;
		}
		let Idx = (Next / Fd + 1e-6).floor();
		let Ok(mut F) = media.frame_at((Idx + 0.5) * Fd) else {
			Next = (Idx + 1.0) * Fd;
			continue;
		};
		if !F.pts.is_finite() || F.pts < 0.0 {
			F.pts = Idx * Fd;
		}
		if lock(&S.ctl).generation == SeenGen {
			let mut Q = lock(&S.queue);
			if Q.back().is_none_or(|B| B.pts < F.pts) {
				Q.push_back(Arc::new(F));
			}
		}
		Next = (Idx + 1.0) * Fd;
	}

}

fn map_channels(Src: &[f32], From: usize, To: usize) -> Vec<f32> {

	if From == To || From == 0 {
		return Src.to_vec();
	}
	let Frames = Src.len() / From;
	let mut Out = Vec::with_capacity(Frames * To);
	for F in Src.chunks_exact(From) {
		if From == 1 {
			Out.extend(std::iter::repeat_n(F[0], To));
		} else if To == 2 && From >= 6 {
			let K = std::f32::consts::FRAC_1_SQRT_2;
			let Norm = 1.0 / (1.0 + 2.0 * K);
			Out.push((F[0] + K * F[2] + K * F[4]) * Norm);
			Out.push((F[1] + K * F[2] + K * F[5]) * Norm);
		} else {
			Out.extend((0..To).map(|C| if C < From { F[C] } else { 0.0 }));
		}
	}
	Out

}

fn clock_loop(S: &Shared, media: &Media, mut Sink: Box<dyn AudioSink>) {

	let AudioChannels = media.info().audio().map(|A| A.channels as usize);
	let Rate = Sink.sample_rate();
	let OutCh = Sink.channels() as usize;
	let mut Anchor = 0.0f64;
	let mut AnchorPlayed = Sink.played_frames();
	let mut AnchorAt: Option<Instant> = None;
	let mut NextSample: i64 = 0;
	let mut Pending: Vec<f32> = Vec::new();
	let mut Playing = false;
	let mut AppliedVolume = -1.0f32;
	Sink.pause(true);
	while !S.stop.load(Ordering::Relaxed) {
		let (WantPlay, Seek, Looping, Vol) = {
			let mut C = lock(&S.ctl);
			(C.playing, C.seek.take(), C.looping, if C.muted { 0.0 } else { C.volume })
		};
		if Vol != AppliedVolume {
			Sink.set_volume(Vol);
			AppliedVolume = Vol;
		}
		let PosNow = |Sink: &dyn AudioSink, AnchorAt: Option<Instant>, Anchor: f64, AnchorPlayed: u64| -> f64 {
			if AudioChannels.is_some() {
				Anchor + (Clock::audio(Sink).now() - AnchorPlayed as f64 / Rate as f64)
			} else {
				Anchor + AnchorAt.map_or(0.0, |T| Clock::wall(T).now())
			}
		};
		if let Some(T) = Seek {
			Sink.flush();
			Pending.clear();
			Anchor = T;
			AnchorPlayed = Sink.played_frames();
			AnchorAt = Playing.then(Instant::now);
			NextSample = (T * Rate as f64).round() as i64;
		}
		if WantPlay != Playing {
			if WantPlay {
				Anchor = PosNow(&*Sink, AnchorAt, Anchor, AnchorPlayed);
				AnchorPlayed = Sink.played_frames();
				AnchorAt = Some(Instant::now());
			} else {
				Anchor = PosNow(&*Sink, AnchorAt, Anchor, AnchorPlayed);
				AnchorPlayed = Sink.played_frames();
				AnchorAt = None;
			}
			Sink.pause(!WantPlay);
			Playing = WantPlay;
		}
		if Playing && let Some(Mc) = AudioChannels {
			loop {
				if Pending.is_empty() {
					if NextSample as f64 / Rate as f64 >= S.duration {
						break;
					}
					match media.audio(NextSample, 1024usize, Rate) {
						Ok(A) => {
							NextSample += (A.len() / Mc.max(1)) as i64;
							Pending = map_channels(&A, Mc, OutCh);
						}
						Err(_) => break,
					}
					if Pending.is_empty() {
						break;
					}
				}
				let W = Sink.write(&Pending);
				Pending.drain(..W * OutCh);
				if !Pending.is_empty() {
					break;
				}
			}
		}
		let mut Pos = PosNow(&*Sink, AnchorAt, Anchor, AnchorPlayed).max(0.0);
		let mut C = lock(&S.ctl);
		if C.seek.is_none() {
			if Playing && Pos >= S.duration {
				if Looping {
					C.seek = Some(0.0);
					C.generation += 1;
					Pos = 0.0;
				} else {
					Pos = S.duration;
					C.playing = false;
					C.ended = true;
				}
			}
			if Playing || Seek.is_some() {
				C.position = Pos;
			}
		}
		drop(C);
		std::thread::sleep(Duration::from_millis(if Playing || Seek.is_some() { 4 } else { 20 }));
	}

}

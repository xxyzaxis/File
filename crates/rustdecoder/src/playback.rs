use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::audio::{AudioDecoder, AudioInfo};
use crate::mp4::{AudioTrack, Movie};
use crate::audio_out::{AudioOutput, AudioSink, OutputOptions};
use crate::player::{Player, Shown, Stats, SystemTime, TimeSource};
use crate::Result;

pub struct PlaybackOptions {
	pub ring: usize,
	pub audio: bool,
	pub output: OutputOptions,
}

impl Default for PlaybackOptions {
	fn default() -> Self {
		PlaybackOptions { ring: 6, audio: true, output: OutputOptions::default() }
	}
}

enum Feed {
	Seek(f64, Sender<()>),
	Switch(Box<AudioDecoder>, f64, Sender<()>),
}

struct Audio {
	sink: Arc<dyn AudioSink>,
	info: AudioInfo,
	ended: Arc<AtomicBool>,
	cmd: Sender<Feed>,
	stop: Arc<AtomicBool>,
	thread: Mutex<Option<JoinHandle<()>>>,
}

pub struct Playback {
	pub player: Player,
	audio: Option<Audio>,
	playing: bool,
	audio_note: String,
	output: Option<Arc<AudioOutput>>,
	path: std::path::PathBuf,
	tracks: Vec<AudioTrack>,
	current: Option<usize>,
}

fn out_channels(Dec: &AudioDecoder) -> (usize, bool) {

	let Ch = Dec.info().channels as usize;
	if Dec.is_group() && Ch > 2 { (2, true) } else { (Ch, false) }

}

fn feed(mut Dec: AudioDecoder, Sink: Arc<dyn AudioSink>, Rx: std::sync::mpsc::Receiver<Feed>, Ended: Arc<AtomicBool>, Stop: Arc<AtomicBool>) {

	let Info = Dec.info().clone();
	let (mut OutCh, mut Pair) = out_channels(&Dec);
	let mut InCh = Info.channels as usize;
	Sink.set_input(Info.sample_rate, OutCh);
	let mut Done = false;
	while !Stop.load(Ordering::Relaxed) {
		let Msg = if Done || Sink.buffered() >= 0.4f64 {
			match Rx.recv_timeout(Duration::from_millis(4)) {
				Ok(M) => Some(M),
				Err(RecvTimeoutError::Timeout) => None,
				Err(RecvTimeoutError::Disconnected) => return,
			}
		} else {
			Rx.try_recv().ok()
		};
		if let Some(Feed::Switch(New, T, Ack)) = Msg {
			Dec = *New;
			(OutCh, Pair) = out_channels(&Dec);
			InCh = Dec.info().channels as usize;
			Sink.set_input(Dec.info().sample_rate, OutCh);
			Dec.seek(T);
			Sink.flush();
			Done = false;
			Ended.store(false, Ordering::SeqCst);
			let _ = Ack.send(());
			continue;
		}
		if let Some(Feed::Seek(T, Ack)) = Msg {
			Dec.seek(T);
			Sink.flush();
			Done = false;
			Ended.store(false, Ordering::SeqCst);
			let _ = Ack.send(());
			continue;
		}
		if Done || Sink.buffered() >= 0.4f64 {
			continue;
		}
		match Dec.next_block() {
			Ok(Some(B)) if Pair => {
				let Front: Vec<f32> = B.samples.chunks_exact(InCh).flat_map(|F| [F[0], F[1]]).collect();
				Sink.push(B.pts, &Front);
			}
			Ok(Some(B)) => Sink.push(B.pts, &B.samples),
			Ok(None) => {
				Sink.end_of_data();
				Done = true;
				Ended.store(true, Ordering::SeqCst);
			}
			Err(E) => {
				log::warn!("audio decode stopped: {E}");
				Sink.end_of_data();
				Done = true;
				Ended.store(true, Ordering::SeqCst);
			}
		}
	}

}

impl Playback {
	pub fn open(path: &Path, Opts: PlaybackOptions) -> Result<Playback> {

		let mut Note = String::new();
		let mut Output = None;
		let Sink: Option<Arc<dyn AudioSink>> = if Opts.audio {
			match AudioOutput::open(Opts.output) {
				Ok(O) => {
					let O = Arc::new(O);
					Output = Some(O.clone());
					Some(O)
				}
				Err(E) => {
					Note = format!("no audio output: {E}");
					None
				}
			}
		} else {
			Note = "audio switched off".into();
			None
		};
		let mut P = Self::open_with_sink(path, Opts.ring, Sink)?;
		P.output = Output;
		if P.audio.is_none() && P.audio_note.is_empty() {
			P.audio_note = Note;
		}
		Ok(P)

	}

	pub fn open_with_sink(path: &Path, Ring: usize, Sink: Option<Arc<dyn AudioSink>>) -> Result<Playback> {

		let mut Note = String::new();
		let mut Decoder = None;
		let mut Tracks = Vec::new();
		let mut Current = None;
		if Sink.is_some() {
			match std::fs::File::open(path).map_err(crate::Error::Io).and_then(|mut F| crate::container::read(&mut F)) {
				Ok(Movie) => {
					Tracks = Movie.audio_tracks();
					let First = Movie::default_audio_track(&Tracks);
					let Order: Vec<usize> = First.into_iter().chain((0..Tracks.len()).filter(|&I| Some(I) != First)).collect();
					for I in Order {
						match AudioDecoder::open_choice(path, &Movie, &Tracks[I]) {
							Ok(D) => {
								Decoder = Some(D);
								Current = Some(I);
								Note.clear();
								break;
							}
							Err(E) => Note = format!("audio track not playable: {E}"),
						}
					}
					if Tracks.is_empty() {
						Note = "no audio track".into();
					}
				}
				Err(E) => Note = format!("audio track not playable: {E}"),
			}
		}
		let Time: Arc<dyn TimeSource> = match (&Sink, &Decoder) {
			(Some(S), Some(_)) => S.time_source(),
			_ => Arc::new(SystemTime::new()),
		};
		let mut Player = Player::open_with(path, Ring, Time)?;
		if let Some(D) = &Decoder {
			Player.start_earlier(D.first_pts().max(0.0));
		}
		let DecoderOk = Decoder.is_some();
		let Audio = match (Sink, Decoder) {
			(Some(Sink), Some(Dec)) => {
				let mut Info = Dec.info().clone();
				Info.channels = out_channels(&Dec).0 as u16;
				let Ended = Arc::new(AtomicBool::new(false));
				let Stop = Arc::new(AtomicBool::new(false));
				let (Tx, Rx) = channel();
				let (S2, E2, St2) = (Sink.clone(), Ended.clone(), Stop.clone());
				let Thread = std::thread::Builder::new().name("rustdecoder-audio-feed".into()).spawn(move || feed(Dec, S2, Rx, E2, St2)).map_err(crate::Error::Io)?;
				Some(Audio { sink: Sink, info: Info, ended: Ended, cmd: Tx, stop: Stop, thread: Mutex::new(Some(Thread)) })
			}
			_ => None,
		};
		Ok(Playback { player: Player, audio: Audio, playing: false, audio_note: Note, output: None, path: path.to_path_buf(), tracks: Tracks, current: if DecoderOk { Current } else { None } })

	}

	pub fn set_volume(&self, V: f32) {
		if let Some(O) = &self.output {
			O.set_volume(V);
		}
	}

	pub fn set_muted(&self, Muted: bool) {
		if let Some(O) = &self.output {
			O.set_muted(Muted);
		}
	}

	pub fn audio_tracks(&self) -> &[AudioTrack] {
		&self.tracks
	}

	pub fn audio_track(&self) -> Option<usize> {
		self.current
	}

	pub fn set_audio_track(&mut self, I: usize) -> Result<()> {

		if self.audio.is_none() {
			return Err(crate::Error::Unsupported("no audio output to switch"));
		}
		let Choice = self.tracks.get(I).ok_or(crate::Error::Invalid("no such audio track"))?;
		if self.current == Some(I) {
			return Ok(());
		}
		let mut F = std::fs::File::open(&self.path)?;
		let Movie = crate::container::read(&mut F)?;
		let Dec = AudioDecoder::open_choice(&self.path, &Movie, Choice)?;
		let mut Info = Dec.info().clone();
		Info.channels = out_channels(&Dec).0 as u16;
		let Was = self.playing;
		self.pause();
		let T = self.player.clock.time();
		let (Tx, Rx) = channel();
		let Some(A) = self.audio.as_mut() else { return Err(crate::Error::Unsupported("no audio output to switch")) };
		if A.cmd.send(Feed::Switch(Box::new(Dec), T, Tx)).is_err() {
			return Err(crate::Error::Invalid("audio feed stopped"));
		}
		let _ = Rx.recv_timeout(Duration::from_secs(2));
		A.info = Info;
		self.current = Some(I);
		if Was {
			self.play();
		}
		Ok(())

	}

	pub fn audio_note(&self) -> &str {
		&self.audio_note
	}

	pub fn audio_info(&self) -> Option<&AudioInfo> {
		self.audio.as_ref().map(|A| &A.info)
	}

	pub fn has_audio(&self) -> bool {
		self.audio.is_some()
	}

	pub fn audio_ended(&self) -> bool {
		self.audio.as_ref().is_none_or(|A| A.ended.load(Ordering::SeqCst))
	}

	pub fn sink(&self) -> Option<&Arc<dyn AudioSink>> {
		self.audio.as_ref().map(|A| &A.sink)
	}

	pub fn is_playing(&self) -> bool {
		self.playing
	}

	pub fn time(&self) -> f64 {
		self.player.clock.time()
	}

	pub fn audio_position(&self) -> Option<f64> {
		self.audio.as_ref().and_then(|A| A.sink.position())
	}

	pub fn stats(&self) -> Stats {
		self.player.stats()
	}

	fn preroll(&mut self) {

		let T0 = Instant::now();
		if let Some(A) = &self.audio {
			while A.sink.buffered() < 0.15f64 && !A.ended.load(Ordering::SeqCst) && T0.elapsed() < Duration::from_secs(2) {
				std::thread::sleep(Duration::from_millis(2));
			}
		}
		let Now = self.player.clock.time();
		self.player.wait_ahead(Now, Duration::from_secs(2));

	}

	pub fn play(&mut self) {

		if self.playing {
			return;
		}
		self.preroll();
		if let Some(A) = &self.audio {
			A.sink.play();
		}
		self.player.clock.resume();
		self.playing = true;

	}

	pub fn pause(&mut self) {

		if !self.playing {
			return;
		}
		self.player.clock.pause();
		if let Some(A) = &self.audio {
			A.sink.pause();
		}
		self.playing = false;

	}

	pub fn seek(&mut self, T: f64) {

		let Was = self.playing;
		self.pause();
		self.player.seek(T);
		if let Some(A) = &self.audio {
			let (Tx, Rx) = channel();
			if A.cmd.send(Feed::Seek(self.player.clock.time(), Tx)).is_ok() {
				let _ = Rx.recv_timeout(Duration::from_secs(2));
			}
		}
		if Was {
			self.play();
		}

	}

	pub fn frame(&mut self) -> Option<Shown> {
		self.player.frame_now()
	}

	pub fn finished(&self) -> bool {
		self.player.finished()
	}
}

impl Drop for Playback {
	fn drop(&mut self) {
		if let Some(A) = &self.audio {
			A.stop.store(true, Ordering::SeqCst);
			A.sink.pause();
			if let Some(H) = A.thread.lock().ok().and_then(|mut G| G.take()) {
				let _ = H.join();
			}
		}
	}
}

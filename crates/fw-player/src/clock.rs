use std::time::Instant;

use crate::audio_out::AudioSink;

#[derive(Clone, Copy, Debug)]
pub struct Clock {
	secs: f64,
}

impl Clock {
	pub fn audio<S: AudioSink + ?Sized>(Sink: &S) -> Clock {
		Clock { secs: Sink.played_frames() as f64 / Sink.sample_rate().max(1) as f64 }
	}

	pub fn wall(Since: Instant) -> Clock {
		Clock { secs: Since.elapsed().as_secs_f64() }
	}

	pub fn now(&self) -> f64 {
		self.secs
	}
}

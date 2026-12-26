use std::time::Instant;

pub trait AudioSink: Send {
	fn sample_rate(&self) -> u32;
	fn channels(&self) -> u16;
	fn write(&mut self, Interleaved: &[f32]) -> usize;
	fn played_frames(&self) -> u64;
	fn pause(&mut self, On: bool);
	fn set_volume(&mut self, V: f32);
	fn flush(&mut self) {}
}

pub struct NullSink {
	rate: u32,
	channels: u16,
	written: u64,
	base: u64,
	since: Option<Instant>,
	manual: u64,
}

impl NullSink {
	pub fn new(Rate: u32, Channels: u16) -> NullSink {
		NullSink { rate: Rate, channels: Channels, written: 0, base: 0, since: None, manual: 0 }
	}

	pub fn advance_frames(&mut self, N: u64) {
		self.manual += N;
	}

	fn realtime(&self) -> u64 {

		let Run = self.since.map_or(0, |T| (T.elapsed().as_secs_f64() * self.rate as f64) as u64);
		(self.base + Run).min(self.written)

	}
}

impl AudioSink for NullSink {
	fn sample_rate(&self) -> u32 {
		self.rate
	}
	fn channels(&self) -> u16 {
		self.channels
	}
	fn write(&mut self, Interleaved: &[f32]) -> usize {

		let Frames = (Interleaved.len() / self.channels.max(1) as usize) as u64;
		let Queued = self.written - self.realtime();
		let Room = (self.rate as u64 / 5).saturating_sub(Queued);
		let N = Frames.min(Room);
		if self.since.is_some() && self.realtime() == self.written {
			self.base = self.written;
			self.since = Some(Instant::now());
		}
		self.written += N;
		N as usize

	}
	fn played_frames(&self) -> u64 {
		self.manual + self.realtime()
	}
	fn pause(&mut self, On: bool) {
		if On {
			self.base = self.realtime();
			self.since = None;
		} else if self.since.is_none() {
			self.since = Some(Instant::now());
		}
	}
	fn set_volume(&mut self, _v: f32) {}
	fn flush(&mut self) {

		self.base = self.realtime();
		self.written = self.base;
		if self.since.is_some() {
			self.since = Some(Instant::now());
		}

	}
}

#[cfg(windows)]
pub use wasapi::wasapi_sink;

#[cfg(not(windows))]
pub fn wasapi_sink() -> anyhow::Result<Box<dyn AudioSink>> {
	anyhow::bail!("WASAPI audio output is Windows-only")
}

#[cfg(windows)]
mod wasapi {
	use super::AudioSink;
	use anyhow::Context;
	use windows::Win32::Media::Audio::{
		AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient,
		IAudioClock, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
	};
	use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};

	struct Wasapi {
		client: IAudioClient,
		render: IAudioRenderClient,
		clock: IAudioClock,
		clock_freq: u64,
		buffer_frames: u32,
		rate: u32,
		channels: u16,
		volume: f32,
		started: bool,
		paused: bool,
		played_offset: u64,
	}

	unsafe impl Send for Wasapi {}

	pub fn wasapi_sink() -> anyhow::Result<Box<dyn AudioSink>> {
		unsafe {
			let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
			let En: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).context("MMDeviceEnumerator")?;
			let Dev = En.GetDefaultAudioEndpoint(eRender, eConsole).context("default audio endpoint")?;
			let mut Client: IAudioClient = Dev.Activate(CLSCTX_ALL, None).context("IAudioClient")?;
			let Mix = Client.GetMixFormat()?;
			let Wf = *Mix;
			let Rate = Wf.nSamplesPerSec;
			let mut Channels = Wf.nChannels;
			let FloatMix = Wf.wBitsPerSample == 32
				&& (Wf.wFormatTag == 3u16 || (Wf.wFormatTag == 0xFFFE && (*(Mix as *const WAVEFORMATEXTENSIBLE)).SubFormat.data1 == 3));
			let Plain = |Ch: u16| WAVEFORMATEX {
				wFormatTag: 3u16,
				nChannels: Ch,
				nSamplesPerSec: Rate,
				nAvgBytesPerSec: Rate * u32::from(Ch) * 4,
				nBlockAlign: Ch * 4,
				wBitsPerSample: 32,
				cbSize: 0,
			};
			let Convert = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
			let mut Result = if FloatMix {
				Client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000i64, 0, Mix, None)
			} else {
				Client.Initialize(AUDCLNT_SHAREMODE_SHARED, Convert, 1_000_000i64, 0, &Plain(Channels), None)
			};
			if Result.is_err() && FloatMix {
				Client = Dev.Activate(CLSCTX_ALL, None).context("IAudioClient")?;
				Result = Client.Initialize(AUDCLNT_SHAREMODE_SHARED, Convert, 1_000_000i64, 0, &Plain(Channels), None);
			}
			if Result.is_err() && Channels > 2 {
				Client = Dev.Activate(CLSCTX_ALL, None).context("IAudioClient")?;
				Channels = 2;
				Result = Client.Initialize(AUDCLNT_SHAREMODE_SHARED, Convert, 1_000_000i64, 0, &Plain(2), None);
			}
			CoTaskMemFree(Some(Mix as *const _));
			Result?;
			let BufferFrames = Client.GetBufferSize()?;
			let Render: IAudioRenderClient = Client.GetService()?;
			let Clock: IAudioClock = Client.GetService()?;
			let ClockFreq = Clock.GetFrequency()?;
			Ok(Box::new(Wasapi {
				client: Client,
				render: Render,
				clock: Clock,
				clock_freq: ClockFreq,
				buffer_frames: BufferFrames,
				rate: Rate,
				channels: Channels,
				volume: 1.0,
				started: false,
				paused: true,
				played_offset: 0,
			}))
		}
	}

	impl Wasapi {
		fn device_played(&self) -> u64 {

			let mut Pos = 0u64;
			if unsafe { self.clock.GetPosition(&mut Pos, None) }.is_err() || self.clock_freq == 0 {
				return 0;
			}
			(Pos as u128 * self.rate as u128 / self.clock_freq as u128) as u64

		}
	}

	impl AudioSink for Wasapi {
		fn sample_rate(&self) -> u32 {
			self.rate
		}
		fn channels(&self) -> u16 {
			self.channels
		}
		fn write(&mut self, Interleaved: &[f32]) -> usize {

			let Ch = self.channels as usize;
			let Padding = unsafe { self.client.GetCurrentPadding() }.unwrap_or(self.buffer_frames);
			let Room = self.buffer_frames.saturating_sub(Padding) as usize;
			let N = (Interleaved.len() / Ch).min(Room);
			if N == 0 {
				return 0;
			}
			unsafe {
				let Ok(Ptr) = self.render.GetBuffer(N as u32) else { return 0 };
				let Out = std::slice::from_raw_parts_mut(Ptr as *mut f32, N * Ch);
				for (O, I) in Out.iter_mut().zip(Interleaved) {
					*O = I * self.volume;
				}
				let _ = self.render.ReleaseBuffer(N as u32, 0);
				if !self.started && !self.paused {
					let _ = self.client.Start();
					self.started = true;
				}
			}
			N

		}
		fn played_frames(&self) -> u64 {
			self.device_played() + self.played_offset
		}
		fn pause(&mut self, On: bool) {

			self.paused = On;
			unsafe {
				if On {
					let _ = self.client.Stop();
					self.started = false;
				} else if !self.started {
					let _ = self.client.Start();
					self.started = true;
				}
			}

		}
		fn set_volume(&mut self, V: f32) {
			self.volume = V.clamp(0.0, 1.0);
		}
		fn flush(&mut self) {

			let Before = self.played_frames();
			unsafe {
				let _ = self.client.Stop();
				let _ = self.client.Reset();
			}
			self.played_offset = Before.saturating_sub(self.device_played());
			self.started = false;
			if !self.paused {
				unsafe {
					let _ = self.client.Start();
				}
				self.started = true;
			}

		}
	}

	impl Drop for Wasapi {
		fn drop(&mut self) {
			unsafe {
				let _ = self.client.Stop();
			}
		}
	}
}

#[cfg(all(test, windows))]
mod device_tests {
	#[test]
	#[ignore]
	fn the_default_output_opens() {

		let Sink = super::wasapi_sink().expect("the default output opens");
		println!("rate {} channels {}", Sink.sample_rate(), Sink.channels());

	}
}

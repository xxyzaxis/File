use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, PROPERTYKEY, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::{PCWSTR, implement};

use crate::player::TimeSource;
use crate::resample::{Resampler, map_channels};
use crate::{Error, Result};

pub trait AudioSink: Send + Sync {
	fn set_input(&self, Rate: u32, Channels: usize);
	fn push(&self, Pts: f64, Pcm: &[f32]);
	fn end_of_data(&self);
	fn buffered(&self) -> f64;
	fn flush(&self);
	fn play(&self);
	fn pause(&self);
	fn position(&self) -> Option<f64>;
	fn time_source(&self) -> Arc<dyn TimeSource>;
}

#[derive(Debug, Clone, Copy)]
pub struct OutputOptions {
	pub muted: bool,
	pub volume: f32,
}

impl Default for OutputOptions {
	fn default() -> Self {
		OutputOptions { muted: true, volume: 1.0 }
	}
}

struct SendBox<T>(T);
unsafe impl<T> Send for SendBox<T> {}
unsafe impl<T> Sync for SendBox<T> {}

#[derive(Clone, Copy, PartialEq)]
enum SampleFormat {
	F32,
	I16,
}

struct Ring {
	data: VecDeque<f32>,
	history: VecDeque<f32>,
	eos: bool,
	base_media: Option<f64>,
	written: u64,
	silence: Vec<(u64, u64)>,
	underruns: u64,
	cum: f64,
	cum_flush: f64,
	pos_zero: f64,
	last: f64,
	running: bool,
}

struct Converter {
	in_rate: u32,
	in_channels: usize,
	resampler: Option<Resampler>,
}

struct Dev {
	clock: SendBox<IAudioClock>,
	volume: SendBox<ISimpleAudioVolume>,
	freq: f64,
	rate: u32,
	channels: usize,
}

struct Inner {
	ring: Mutex<Ring>,
	conv: Mutex<Converter>,
	dev: Mutex<Dev>,
	gain: AtomicU32,
	muted: AtomicBool,
	qpc_freq: f64,
	stop: AtomicBool,
	started: AtomicU64,
	wake: SendBox<HANDLE>,
	reopen: AtomicBool,
	reopens: AtomicU64,
}

impl Inner {
	fn qpc_100ns(&self) -> f64 {

		let mut C = 0i64;
		unsafe {
			let _ = QueryPerformanceCounter(&mut C);
		}
		C as f64 * 1e7 / self.qpc_freq

	}

	fn device_secs(&self, D: &Dev, Running: bool, Last: f64) -> f64 {

		let (mut P, mut Q) = (0u64, 0u64);
		if unsafe { D.clock.0.GetPosition(&mut P, Some(&mut Q)) }.is_err() {
			return Last;
		}
		let mut S = P as f64 / D.freq;
		if Running {
			let Dt = ((self.qpc_100ns() - Q as f64) * 1e-7).clamp(0.0, 0.02);
			S += Dt;
		}
		S

	}

	fn played(&self) -> f64 {

		let mut R = self.ring.lock().unwrap();
		let D = self.dev.lock().unwrap();
		let S = (self.device_secs(&D, R.running, R.pos_zero + R.last) - R.pos_zero).max(0.0);
		let Frames = S * D.rate as f64;
		let Silent: f64 = R.silence.iter().map(|&(A, N)| (Frames - A as f64).clamp(0.0, N as f64)).sum();
		let t = R.cum + (Frames - Silent) / D.rate as f64;
		let t = t.max(R.last_total());
		R.last = t - R.cum;
		t

	}

	fn swap_device(&self, New: &Stream) {

		let mut C = self.conv.lock().unwrap();
		let mut R = self.ring.lock().unwrap();
		let mut D = self.dev.lock().unwrap();
		let Secs = (self.device_secs(&D, R.running, R.pos_zero + R.last) - R.pos_zero).max(0.0);
		let Frames = Secs * D.rate as f64;
		let SilentTotal: f64 = R.silence.iter().map(|&(_, N)| N as f64).sum();
		let SilentPlayed: f64 = R.silence.iter().map(|&(A, N)| (Frames - A as f64).clamp(0.0, N as f64)).sum();
		let Heard = Frames - SilentPlayed;
		let Lost = (R.written as f64 - SilentTotal - Heard).max(0.0);
		let Played = (R.cum + Heard / D.rate as f64).max(R.last_total());
		let Back = ((Lost.round() as usize) * D.channels).min(R.history.len());
		let Tail: Vec<f32> = R.history.iter().skip(R.history.len() - Back).copied().collect();
		for S in Tail.into_iter().rev() {
			R.data.push_front(S);
		}
		R.history.clear();
		R.cum = Played;
		R.last = 0.0;
		R.silence.clear();
		R.written = 0;
		R.running = false;
		let mut P0 = 0u64;
		let _ = unsafe { New.clock.GetPosition(&mut P0, None) };
		R.pos_zero = P0 as f64 / New.freq;
		if (New.rate, New.channels) != (D.rate, D.channels) {
			let Old: Vec<f32> = R.data.drain(..).collect();
			let mut Mapped = Vec::new();
			map_channels(&Old, D.channels, New.channels, &mut Mapped);
			let mut out = Vec::new();
			if New.rate != D.rate {
				let mut Rs = Resampler::new(D.rate, New.rate, New.channels);
				Rs.process(&Mapped, &mut out);
				Rs.finish(&mut out);
			} else {
				out = Mapped;
			}
			R.data = out.into();
		}
		C.resampler = (C.in_rate != New.rate).then(|| Resampler::new(C.in_rate, New.rate, New.channels));
		*D = Dev { clock: SendBox(New.clock.clone()), volume: SendBox(New.volume.clone()), freq: New.freq, rate: New.rate, channels: New.channels };

	}

	fn apply_mute(&self, Volume: &ISimpleAudioVolume) {

		let muted = self.muted.load(Ordering::SeqCst);
		unsafe {
			if muted {
				let _ = Volume.SetMasterVolume(0.0, std::ptr::null());
				let _ = Volume.SetMute(true, std::ptr::null());
			} else {
				let _ = Volume.SetMute(false, std::ptr::null());
				let _ = Volume.SetMasterVolume(1.0, std::ptr::null());
			}
		}

	}

	fn request_reopen(&self) {

		self.reopen.store(true, Ordering::SeqCst);
		unsafe {
			let _ = SetEvent(self.wake.0);
		}

	}
}

impl Ring {
	fn last_total(&self) -> f64 {
		self.cum + self.last
	}
}

pub struct AudioClockSource(Arc<Inner>);

impl TimeSource for AudioClockSource {
	fn now(&self) -> f64 {
		self.0.played()
	}
}

enum Cmd {
	Play(Sender<()>),
	Pause(Sender<()>),
	Flush(Sender<()>),
	Quit,
}

pub struct AudioOutput {
	inner: Arc<Inner>,
	cmd: Sender<Cmd>,
	thread: Mutex<Option<JoinHandle<()>>>,
	device_name: String,
}

impl AudioOutput {
	pub fn open(Opts: OutputOptions) -> Result<AudioOutput> {

		let (InitTx, InitRx) = channel::<std::result::Result<String, String>>();
		let (CmdTx, CmdRx) = channel::<Cmd>();
		let InnerSlot: Arc<Mutex<Option<Arc<Inner>>>> = Arc::new(Mutex::new(None));
		let Slot = InnerSlot.clone();
		let Thread = std::thread::Builder::new()
			.name("rustdecoder-audio-out".into())
			.spawn(move || render_thread(Opts, InitTx, CmdRx, Slot))
			.map_err(Error::Io)?;
		let Name = match InitRx.recv_timeout(Duration::from_secs(10)) {
			Ok(Ok(v)) => v,
			Ok(Err(E)) => {
				let _ = Thread.join();
				return Err(Error::Gpu(format!("audio output: {E}")));
			}
			Err(_) => return Err(Error::Gpu("audio output: no answer from the device".into())),
		};
		let Inner = InnerSlot.lock().unwrap().take().ok_or(Error::Gpu("audio output: not initialised".into()))?;
		Ok(AudioOutput { inner: Inner, cmd: CmdTx, thread: Mutex::new(Some(Thread)), device_name: Name })

	}

	pub fn device_name(&self) -> &str {
		&self.device_name
	}

	pub fn device_format(&self) -> (u32, usize) {

		let D = self.inner.dev.lock().unwrap();
		(D.rate, D.channels)

	}

	pub fn set_volume(&self, v: f32) {
		self.inner.gain.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
	}

	pub fn set_muted(&self, muted: bool) {

		self.inner.muted.store(muted, Ordering::SeqCst);
		let D = self.inner.dev.lock().unwrap();
		self.inner.apply_mute(&D.volume.0);

	}

	pub fn underruns(&self) -> u64 {
		self.inner.ring.lock().unwrap().underruns
	}

	pub fn device_periods(&self) -> u64 {
		self.inner.started.load(Ordering::Relaxed)
	}

	pub fn reopens(&self) -> u64 {
		self.inner.reopens.load(Ordering::SeqCst)
	}

	pub fn force_reopen(&self) -> bool {

		let Before = self.reopens();
		self.inner.request_reopen();
		let T0 = std::time::Instant::now();
		while self.reopens() == Before {
			if T0.elapsed() > Duration::from_secs(3) {
				return false;
			}
			std::thread::sleep(Duration::from_millis(2));
		}
		true

	}

	fn send(&self, Make: impl FnOnce(Sender<()>) -> Cmd) {

		let (Tx, Rx) = channel();
		if self.cmd.send(Make(Tx)).is_ok() {
			unsafe {
				let _ = SetEvent(self.inner.wake.0);
			}
			let _ = Rx.recv_timeout(Duration::from_secs(2));
		}

	}
}

impl Drop for AudioOutput {
	fn drop(&mut self) {

		self.inner.stop.store(true, Ordering::SeqCst);
		let _ = self.cmd.send(Cmd::Quit);
		unsafe {
			let _ = SetEvent(self.inner.wake.0);
		}
		if let Some(H) = self.thread.lock().ok().and_then(|mut G| G.take()) {
			let _ = H.join();
		}
		unsafe {
			let _ = windows::Win32::Foundation::CloseHandle(self.inner.wake.0);
		}

	}
}

impl AudioSink for AudioOutput {
	fn set_input(&self, Rate: u32, Channels: usize) {

		let mut C = self.inner.conv.lock().unwrap();
		let (DevRate, DevChannels) = {
			let D = self.inner.dev.lock().unwrap();
			(D.rate, D.channels)
		};
		C.in_rate = Rate;
		C.in_channels = Channels.max(1);
		C.resampler = (Rate != DevRate).then(|| Resampler::new(Rate, DevRate, DevChannels));

	}

	fn push(&self, Pts: f64, Pcm: &[f32]) {

		let mut Mapped = Vec::new();
		let mut out = Vec::new();
		{
			let mut C = self.inner.conv.lock().unwrap();
			let DevChannels = self.inner.dev.lock().unwrap().channels;
			map_channels(Pcm, C.in_channels, DevChannels, &mut Mapped);
			match C.resampler.as_mut() {
				Some(R) => R.process(&Mapped, &mut out),
				None => out = Mapped,
			}
			let mut R = self.inner.ring.lock().unwrap();
			R.base_media.get_or_insert(Pts);
			R.data.extend(out);
		}

	}

	fn end_of_data(&self) {

		let mut C = self.inner.conv.lock().unwrap();
		let mut out = Vec::new();
		if let Some(Rs) = C.resampler.as_mut() {
			Rs.finish(&mut out);
		}
		let mut R = self.inner.ring.lock().unwrap();
		R.data.extend(out);
		R.eos = true;

	}

	fn buffered(&self) -> f64 {

		let R = self.inner.ring.lock().unwrap();
		let D = self.inner.dev.lock().unwrap();
		(R.data.len() / D.channels) as f64 / D.rate as f64

	}

	fn flush(&self) {

		if let Some(Rs) = self.inner.conv.lock().unwrap().resampler.as_mut() {
			Rs.reset();
		}
		self.send(Cmd::Flush);

	}

	fn play(&self) {
		self.send(Cmd::Play);
	}

	fn pause(&self) {
		self.send(Cmd::Pause);
	}

	fn position(&self) -> Option<f64> {

		let Base = self.inner.ring.lock().unwrap().base_media?;
		let Played = self.inner.played();
		let AtFlush = self.inner.ring.lock().unwrap().cum_flush;
		Some(Base + (Played - AtFlush).max(0.0))

	}

	fn time_source(&self) -> Arc<dyn TimeSource> {
		Arc::new(AudioClockSource(self.inner.clone()))
	}
}

#[implement(IMMNotificationClient)]
struct DeviceWatcher {
	inner: Arc<Inner>,
}

#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for DeviceWatcher_Impl {
	fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> windows::core::Result<()> {
		Ok(())
	}
	fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
		Ok(())
	}
	fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
		Ok(())
	}
	fn OnDefaultDeviceChanged(&self, Flow: EDataFlow, Role: ERole, _id: &PCWSTR) -> windows::core::Result<()> {

		if Flow == eRender && Role == eConsole {
			self.inner.request_reopen();
		}
		Ok(())

	}
	fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> windows::core::Result<()> {
		Ok(())
	}
}

struct Stream {
	client: IAudioClient,
	render: IAudioRenderClient,
	clock: IAudioClock,
	volume: ISimpleAudioVolume,
	event: HANDLE,
	size: u32,
	rate: u32,
	channels: usize,
	format: SampleFormat,
	freq: f64,
}

impl Drop for Stream {
	fn drop(&mut self) {
		unsafe {
			let _ = self.client.Stop();
			let _ = windows::Win32::Foundation::CloseHandle(self.event);
		}
	}
}

fn fail<T>(What: &str, E: windows::core::Error) -> std::result::Result<T, String> {
	Err(format!("{What}: {E}"))
}

fn open_stream(En: &IMMDeviceEnumerator) -> std::result::Result<Stream, String> {
	unsafe {
		let Dev = match En.GetDefaultAudioEndpoint(eRender, eConsole) {
			Ok(D) => D,
			Err(E) => return fail("no default output device", E),
		};
		let Client: IAudioClient = match Dev.Activate(CLSCTX_ALL, None) {
			Ok(C) => C,
			Err(E) => return fail("activate", E),
		};
		let Mix = match Client.GetMixFormat() {
			Ok(M) => M,
			Err(E) => return fail("mix format", E),
		};
		let Wf = *Mix;
		let Tag = Wf.wFormatTag;
		let Bits = Wf.wBitsPerSample;
		let Format = if Tag == 3 || (Tag == 0xFFFE && {
			let Ext = &*(Mix as *const WAVEFORMATEXTENSIBLE);
			Ext.SubFormat.data1 == 3
		}) {
			(Bits == 32).then_some(SampleFormat::F32)
		} else if Tag == 1 || Tag == 0xFFFE {
			(Bits == 16).then_some(SampleFormat::I16)
		} else {
			None
		};
		let (Rate, Channels) = (Wf.nSamplesPerSec, Wf.nChannels as usize);
		let FloatForAny = WAVEFORMATEX {
			wFormatTag: 3,
			nChannels: Wf.nChannels,
			nSamplesPerSec: Rate,
			nAvgBytesPerSec: Rate * u32::from(Wf.nChannels) * 4,
			nBlockAlign: Wf.nChannels * 4,
			wBitsPerSample: 32,
			cbSize: 0,
		};
		let (Format, Flags, Asked): (SampleFormat, u32, *const WAVEFORMATEX) = match Format {
			Some(F) => (F, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, Mix),
			None => (
				SampleFormat::F32,
				AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
				&FloatForAny,
			),
		};
		if let Err(E) = Client.Initialize(AUDCLNT_SHAREMODE_SHARED, Flags, 1_000_000, 0, Asked, None) {
			CoTaskMemFree(Some(Mix as *const _));
			return Err(format!("initialize (mix format tag {Tag:#x}, {Bits} bits): {E}"));
		}
		CoTaskMemFree(Some(Mix as *const _));
		let Event = match CreateEventW(None, false, false, None) {
			Ok(H) => H,
			Err(E) => return fail("event", E),
		};
		let Make = || -> std::result::Result<Stream, String> {
			if let Err(E) = Client.SetEventHandle(Event) {
				return fail("event handle", E);
			}
			let Size = match Client.GetBufferSize() {
				Ok(S) => S,
				Err(E) => return fail("buffer size", E),
			};
			let Render: IAudioRenderClient = match Client.GetService() {
				Ok(R) => R,
				Err(E) => return fail("render client", E),
			};
			let Clock: IAudioClock = match Client.GetService() {
				Ok(R) => R,
				Err(E) => return fail("clock", E),
			};
			let Volume: ISimpleAudioVolume = match Client.GetService() {
				Ok(R) => R,
				Err(E) => return fail("session volume", E),
			};
			let Freq = Clock.GetFrequency().map_err(|E| format!("clock frequency: {E}"))? as f64;
			Ok(Stream { client: Client.clone(), render: Render, clock: Clock, volume: Volume, event: Event, size: Size, rate: Rate, channels: Channels, format: Format, freq: Freq })
		};
		match Make() {
			Ok(S) => Ok(S),
			Err(E) => {
				let _ = windows::Win32::Foundation::CloseHandle(Event);
				Err(E)
			}
		}
	}
}

fn device_lost(E: &windows::core::Error) -> bool {

	let C = E.code();
	C == AUDCLNT_E_DEVICE_INVALIDATED || C == AUDCLNT_E_RESOURCES_INVALIDATED || C == AUDCLNT_E_SERVICE_NOT_RUNNING

}

fn fill(Inner: &Inner, St: &Stream, MaxFrames: u32) -> bool {

	if MaxFrames == 0 {
		return true;
	}
	let Channels = St.channels;
	unsafe {
		let P = match St.render.GetBuffer(MaxFrames) {
			Ok(P) => P,
			Err(E) => return !device_lost(&E),
		};
		let N = MaxFrames as usize;
		let muted = Inner.muted.load(Ordering::Relaxed);
		let Gain = f32::from_bits(Inner.gain.load(Ordering::Relaxed));
		let mut Flags = 0u32;
		let mut R = Inner.ring.lock().unwrap();
		let Have = (R.data.len() / Channels).min(N);
		let Short = N - Have;
		let mut Tmp = Vec::with_capacity(Have * Channels);
		Tmp.extend(R.data.drain(..Have * Channels));
		R.history.extend(Tmp.iter().copied());
		let Keep = St.rate as usize * Channels / 4;
		if R.history.len() > Keep {
			let Extra = R.history.len() - Keep;
			R.history.drain(..Extra);
		}
		if Short > 0 && !R.eos {
			let Start = R.written + Have as u64;
			R.silence.push((Start, Short as u64));
			R.underruns += 1;
		}
		R.written += N as u64;
		drop(R);
		if muted || Have == 0 {
			Flags |= AUDCLNT_BUFFERFLAGS_SILENT.0 as u32;
		}
		match St.format {
			SampleFormat::F32 => {
				let out = std::slice::from_raw_parts_mut(P as *mut f32, N * Channels);
				if Flags != 0 {
					out.fill(0.0);
				} else {
					for (O, S) in out.iter_mut().zip(&Tmp) {
						*O = (S * Gain).clamp(-1.0, 1.0);
					}
					out[Tmp.len()..].fill(0.0);
				}
			}
			SampleFormat::I16 => {
				let out = std::slice::from_raw_parts_mut(P as *mut i16, N * Channels);
				if Flags != 0 {
					out.fill(0);
				} else {
					for (O, S) in out.iter_mut().zip(&Tmp) {
						*O = ((S * Gain).clamp(-1.0, 1.0) * 32767.0).round() as i16;
					}
					out[Tmp.len()..].fill(0);
				}
			}
		}
		match St.render.ReleaseBuffer(MaxFrames, Flags) {
			Ok(()) => true,
			Err(E) => !device_lost(&E),
		}
	}

}

fn top_up(Inner: &Inner, St: &Stream) -> bool {
	match unsafe { St.client.GetCurrentPadding() } {
		Ok(Pad) => fill(Inner, St, St.size.saturating_sub(Pad)),
		Err(E) => !device_lost(&E),
	}
}

fn render_thread(
	Opts: OutputOptions,
	InitTx: Sender<std::result::Result<String, String>>,
	CmdRx: Receiver<Cmd>,
	Slot: Arc<Mutex<Option<Arc<Inner>>>>,
) {

	unsafe {
		let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
	}
	let En: IMMDeviceEnumerator = match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
		Ok(E) => E,
		Err(E) => {
			let _ = InitTx.send(Err(format!("device enumerator: {E}")));
			return;
		}
	};
	let First = match open_stream(&En) {
		Ok(S) => S,
		Err(E) => {
			let _ = InitTx.send(Err(E));
			return;
		}
	};
	let Wake = match unsafe { CreateEventW(None, false, false, None) } {
		Ok(H) => H,
		Err(E) => {
			let _ = InitTx.send(Err(format!("event: {E}")));
			return;
		}
	};
	let mut Qf = 0i64;
	unsafe {
		let _ = QueryPerformanceFrequency(&mut Qf);
	}
	let Inner = Arc::new(Inner {
		ring: Mutex::new(Ring {
			data: VecDeque::new(),
			history: VecDeque::new(),
			eos: false,
			base_media: None,
			written: 0,
			silence: Vec::new(),
			underruns: 0,
			cum: 0.0,
			cum_flush: 0.0,
			pos_zero: 0.0,
			last: 0.0,
			running: false,
		}),
		conv: Mutex::new(Converter { in_rate: First.rate, in_channels: First.channels, resampler: None }),
		dev: Mutex::new(Dev { clock: SendBox(First.clock.clone()), volume: SendBox(First.volume.clone()), freq: First.freq, rate: First.rate, channels: First.channels }),
		gain: AtomicU32::new(Opts.volume.clamp(0.0, 1.0).to_bits()),
		muted: AtomicBool::new(Opts.muted),
		qpc_freq: Qf.max(1) as f64,
		stop: AtomicBool::new(false),
		started: AtomicU64::new(0),
		wake: SendBox(Wake),
		reopen: AtomicBool::new(false),
		reopens: AtomicU64::new(0),
	});
	Inner.apply_mute(&First.volume);
	let Watcher: IMMNotificationClient = DeviceWatcher { inner: Inner.clone() }.into();
	let Watching = unsafe { En.RegisterEndpointNotificationCallback(&Watcher) }.is_ok();
	*Slot.lock().unwrap() = Some(Inner.clone());
	let _ = InitTx.send(Ok(String::from("default render device")));

	let mut Stream = Some(First);
	let mut Running = false;
	let mut RetryAt = std::time::Instant::now();
	loop {
		let Timeout = match (&Stream, Running) {
			(None, _) => 250,
			(Some(_), true) => 500,
			(Some(_), false) => INFINITE,
		};
		let Handles = [Stream.as_ref().map_or(Wake, |S| S.event), Wake];
		let Wait = unsafe { WaitForMultipleObjects(&Handles, false, Timeout) };
		if Inner.stop.load(Ordering::SeqCst) {
			break;
		}
		while let Ok(C) = CmdRx.try_recv() {
			match C {
				Cmd::Quit => {
					if Watching {
						unsafe {
							let _ = En.UnregisterEndpointNotificationCallback(&Watcher);
						}
					}
					return;
				}
				Cmd::Pause(Ack) => {
					if Running {
						if let Some(St) = &Stream {
							unsafe {
								let _ = St.client.Stop();
							}
						}
						Running = false;
						Inner.ring.lock().unwrap().running = false;
					}
					let _ = Ack.send(());
				}
				Cmd::Play(Ack) => {
					if !Running {
						Running = true;
						if let Some(St) = &Stream {
							start(&Inner, St);
						}
					}
					let _ = Ack.send(());
				}
				Cmd::Flush(Ack) => {
					if let Some(St) = &Stream {
						flush(&Inner, St, &mut Running);
					} else {
						let mut R = Inner.ring.lock().unwrap();
						R.cum_flush = R.cum;
						R.data.clear();
						R.history.clear();
						R.eos = false;
						R.base_media = None;
						R.running = false;
						R.silence.clear();
						R.written = 0;
						R.last = 0.0;
						Running = false;
					}
					let _ = Ack.send(());
				}
			}
		}
		let mut Lost = Inner.reopen.swap(false, Ordering::SeqCst);
		if Stream.is_none() && std::time::Instant::now() >= RetryAt {
			Lost = true;
		}
		if Lost {
			match open_stream(&En) {
				Ok(New) => {
					Inner.swap_device(&New);
					Inner.apply_mute(&New.volume);
					Stream = Some(New);
					if Running {
						if let Some(St) = &Stream {
							start(&Inner, St);
						}
					}
					Inner.reopens.fetch_add(1, Ordering::SeqCst);
				}
				Err(E) => {
					log::warn!("audio output: reopening the device failed: {E}");
					if let Some(St) = Stream.take() {
						drop(St);
					}
					Inner.ring.lock().unwrap().running = false;
					RetryAt = std::time::Instant::now() + Duration::from_secs(1);
				}
			}
			continue;
		}
		if let Some(St) = &Stream {
			if Running {
				if Wait == WAIT_OBJECT_0 {
					Inner.started.fetch_add(1, Ordering::Relaxed);
				}
				if !top_up(&Inner, St) {
					Inner.request_reopen();
				}
			}
		}
	}
	if Watching {
		unsafe {
			let _ = En.UnregisterEndpointNotificationCallback(&Watcher);
		}
	}

}

fn start(Inner: &Inner, St: &Stream) {

	let Pad = unsafe { St.client.GetCurrentPadding() }.unwrap_or(0);
	fill(Inner, St, St.size.saturating_sub(Pad));
	Inner.ring.lock().unwrap().running = true;
	unsafe {
		let _ = St.client.Start();
	}

}

fn flush(Inner: &Inner, St: &Stream, Running: &mut bool) {
	unsafe {
		if *Running {
			let _ = St.client.Stop();
		}
		*Running = false;
		let (mut Before, mut After) = (0u64, 0u64);
		let _ = St.clock.GetPosition(&mut Before, None);
		let _ = St.client.Reset();
		let _ = St.clock.GetPosition(&mut After, None);
		let mut R = Inner.ring.lock().unwrap();
		let (Freq, Rate) = (St.freq, St.rate as f64);
		let B = (Before as f64 / Freq - R.pos_zero).max(0.0) * Rate;
		let Silent: f64 = R.silence.iter().map(|&(A, N)| (B - A as f64).clamp(0.0, N as f64)).sum();
		R.cum += (B - Silent) / Rate;
		R.cum_flush = R.cum;
		R.pos_zero = After as f64 / Freq;
		R.silence.clear();
		R.written = 0;
		R.last = 0.0;
		R.data.clear();
		R.history.clear();
		R.eos = false;
		R.base_media = None;
		R.running = false;
	}
}

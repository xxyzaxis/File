use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::core::{Interface};

use crate::decoder::StreamInfo;
use crate::video::VideoDecoder;
use crate::present::Source;
use crate::{Error, Result};

pub trait TimeSource: Send + Sync {
	fn now(&self) -> f64;
}

pub struct SystemTime(Instant);

impl SystemTime {
	pub fn new() -> Self {
		SystemTime(Instant::now())
	}
}

impl Default for SystemTime {
	fn default() -> Self {
		Self::new()
	}
}

impl TimeSource for SystemTime {
	fn now(&self) -> f64 {
		self.0.elapsed().as_secs_f64()
	}
}

#[derive(Default)]
pub struct FakeTime(AtomicU64);

impl FakeTime {
	pub fn new() -> Self {
		Self::default()
	}
	pub fn set(&self, t: f64) {
		self.0.store(t.to_bits(), Ordering::SeqCst);
	}
	pub fn advance(&self, Dt: f64) {
		self.set(self.now() + Dt);
	}
}

impl TimeSource for FakeTime {
	fn now(&self) -> f64 {
		f64::from_bits(self.0.load(Ordering::SeqCst))
	}
}

pub struct Clock {
	source: Arc<dyn TimeSource>,
	media: f64,
	wall: f64,
	running: bool,
}

impl Clock {
	pub fn new(Source: Arc<dyn TimeSource>) -> Self {

		let Wall = Source.now();
		Clock { source: Source, media: 0.0, wall: Wall, running: false }

	}

	pub fn time(&self) -> f64 {
		if self.running { self.media + (self.source.now() - self.wall) } else { self.media }
	}

	pub fn is_running(&self) -> bool {
		self.running
	}

	pub fn start(&mut self, Media: f64) {

		self.media = Media;
		self.wall = self.source.now();
		self.running = true;

	}

	pub fn pause(&mut self) {

		self.media = self.time();
		self.running = false;

	}

	pub fn resume(&mut self) {
		if !self.running {
			self.wall = self.source.now();
			self.running = true;
		}
	}

	pub fn seek(&mut self, Media: f64) {

		self.media = Media;
		self.wall = self.source.now();

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeekPlan {
	pub start_sample: usize,
	pub landing_pts: i64,
}

pub fn plan_seek(Pts: &[i64], Keys: &[usize], Target: i64) -> SeekPlan {

	let mut Landing: Option<usize> = None;
	let mut First: Option<usize> = None;
	for (I, &P) in Pts.iter().enumerate() {
		if First.is_none_or(|F| P < Pts[F]) {
			First = Some(I);
		}
		if P <= Target && Landing.is_none_or(|L| P > Pts[L]) {
			Landing = Some(I);
		}
	}
	let Some(L) = Landing.or(First) else { return SeekPlan { start_sample: 0, landing_pts: 0 } };
	let At = Keys.partition_point(|&K| K <= L);
	let StartSample = match At {
		0 => Keys.first().copied().unwrap_or(0),
		1 => Keys[0],
		N => Keys[N - 2],
	};
	SeekPlan { start_sample: StartSample, landing_pts: Pts[L] }

}

struct Ready {
	epoch: u64,
	slot: usize,
	pts: f64,
	texture: ID3D11Texture2D,
	left: u32,
	top: u32,
	width: u32,
	height: u32,
	bit_depth: u8,
}

enum Msg {
	Frame(Ready),
	Ended(u64),
	Failed(u64, String),
}

enum Cmd {
	Seek { epoch: u64, start: usize, skip_until: i64 },
}

#[derive(Default)]
struct Shared {
	stop: AtomicBool,
	decoded: AtomicU64,
	skipped: AtomicU64,
	in_flight: AtomicUsize,
	max_in_flight: AtomicUsize,
}

struct SendBox<T>(T);
unsafe impl<T> Send for SendBox<T> {}

fn make_ring(Dec: &VideoDecoder, Like: &ID3D11Texture2D, Slots: usize) -> Result<ID3D11Texture2D> {

	let mut D = D3D11_TEXTURE2D_DESC::default();
	unsafe { Like.GetDesc(&mut D) };
	let mut Last = String::new();
	for Binds in [D3D11_BIND_SHADER_RESOURCE.0, D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_DECODER.0, D3D11_BIND_DECODER.0] {
		let Desc = D3D11_TEXTURE2D_DESC {
			Width: D.Width,
			Height: D.Height,
			MipLevels: 1,
			ArraySize: Slots as u32,
			Format: D.Format,
			SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
			Usage: D3D11_USAGE_DEFAULT,
			BindFlags: Binds as u32,
			CPUAccessFlags: 0,
			MiscFlags: 0,
		};
		let mut t = None;
		match unsafe { Dec.gpu().device.CreateTexture2D(&Desc, None, Some(&mut t)) } {
			Ok(()) if t.is_some() => return Ok(t.unwrap()),
			Ok(()) => {}
			Err(E) => Last = format!("{E} (binds {Binds:#x}, format {}, {}x{}, {Slots} slices)", D.Format.0, D.Width, D.Height),
		}
	}
	Err(Error::Gpu(format!("ring texture: {Last}")))

}

struct Worker {
	dec: VideoDecoder,
	slots: usize,
	shared: Arc<Shared>,
	msg_tx: Sender<Msg>,
	cmd_rx: Receiver<Cmd>,
	free_rx: Receiver<usize>,
	free_tx: Sender<usize>,
	ring: Option<(ID3D11Texture2D, (u32, u32, i32))>,
}

impl Worker {
	fn run(mut self) {

		let mut Epoch = 0u64;
		let mut SkipUntil = i64::MIN;
		let mut Idle = false;
		loop {
			if self.shared.stop.load(Ordering::Relaxed) {
				return;
			}
			let mut Seek = None;
			loop {
				match self.cmd_rx.try_recv() {
					Ok(C) => Seek = Some(C),
					Err(std::sync::mpsc::TryRecvError::Empty) => break,
					Err(_) => return,
				}
			}
			if let Some(Cmd::Seek { epoch: G, start: Start, skip_until: S }) = Seek {
				Epoch = G;
				SkipUntil = S;
				self.dec.seek_to_sample(Start);
				Idle = false;
			}
			if Idle {
				match self.cmd_rx.recv_timeout(Duration::from_millis(5)) {
					Ok(Cmd::Seek { epoch: G, start: Start, skip_until: S }) => {
						Epoch = G;
						SkipUntil = S;
						self.dec.seek_to_sample(Start);
						Idle = false;
					}
					Err(RecvTimeoutError::Timeout) => {}
					Err(RecvTimeoutError::Disconnected) => return,
				}
				continue;
			}
			let Slot = match self.free_rx.recv_timeout(Duration::from_millis(5)) {
				Ok(S) => S,
				Err(RecvTimeoutError::Timeout) => continue,
				Err(RecvTimeoutError::Disconnected) => return,
			};
			let N = self.shared.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
			self.shared.max_in_flight.fetch_max(N, Ordering::SeqCst);
			match self.fill(Slot, Epoch, SkipUntil) {
				Ok(true) => {}
				Ok(false) => {
					self.give_back(Slot);
					let _ = self.msg_tx.send(Msg::Ended(Epoch));
					Idle = true;
				}
				Err(E) => {
					self.give_back(Slot);
					let _ = self.msg_tx.send(Msg::Failed(Epoch, E.to_string()));
					Idle = true;
				}
			}
		}

	}

	fn give_back(&self, Slot: usize) {

		self.shared.in_flight.fetch_sub(1, Ordering::SeqCst);
		let _ = self.free_tx.send(Slot);

	}

	fn fill(&mut self, Slot: usize, Epoch: u64, SkipUntil: i64) -> Result<bool> {
		loop {
			if self.shared.stop.load(Ordering::Relaxed) {
				return Ok(false);
			}
			let Some(F) = self.dec.next_frame()? else { return Ok(false) };
			self.shared.decoded.fetch_add(1, Ordering::Relaxed);
			if F.pts < SkipUntil {
				self.shared.skipped.fetch_add(1, Ordering::Relaxed);
				continue;
			}
			let mut D = D3D11_TEXTURE2D_DESC::default();
			unsafe { F.texture.GetDesc(&mut D) };
			let Key = (D.Width, D.Height, D.Format.0);
			if self.ring.is_none() {
				self.ring = Some((make_ring(&self.dec, &F.texture, self.slots)?, Key));
			}
			let (Ring, RingKey) = self.ring.as_ref().unwrap();
			if *RingKey != Key {
				return Err(Error::Unsupported("picture size change inside a stream"));
			}
			unsafe { self.dec.gpu().context.CopySubresourceRegion(Ring, Slot as u32, 0, 0, 0, &F.texture, F.index, None) };
			let Ts = self.dec.info().timescale.max(1) as f64;
			let Ready = Ready { epoch: Epoch, slot: Slot, pts: F.pts as f64 / Ts, texture: Ring.clone(), left: F.crop.0, top: F.crop.2, width: F.width, height: F.height, bit_depth: F.bit_depth };
			if self.msg_tx.send(Msg::Frame(Ready)).is_err() {
				return Ok(false);
			}
			return Ok(true);
		}
	}
}

#[derive(Debug, Clone)]
pub struct Shown {
	pub serial: u64,
	pub texture: ID3D11Texture2D,
	pub slice: u32,
	pub pts: f64,
	pub left: u32,
	pub top: u32,
	pub width: u32,
	pub height: u32,
	pub bit_depth: u8,
}

impl Shown {
	pub fn source(&self) -> Source {
		Source { texture: self.texture.clone(), slice: self.slice, left: self.left, top: self.top, width: self.width, height: self.height, bit_depth: self.bit_depth }
	}
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
	pub decoded: u64,
	pub skipped_by_seek: u64,
	pub dropped: u64,
	pub late: u64,
	pub shown: u64,
	pub max_in_flight: usize,
	pub ring: usize,
}

struct Current {
	ready: Ready,
	returned: bool,
}

pub struct Player {
	info: StreamInfo,
	codec: &'static str,
	device: ID3D11Device,
	context: ID3D11DeviceContext,
	pub clock: Clock,
	timescale: f64,
	pts: Vec<i64>,
	keys: Vec<usize>,
	start_time: f64,
	end_time: f64,
	frame_duration: f64,
	ring: usize,
	epoch: u64,
	shared: Arc<Shared>,
	msg_rx: Receiver<Msg>,
	cmd_tx: Sender<Cmd>,
	free_tx: Sender<usize>,
	pending: VecDeque<Ready>,
	current: Option<Current>,
	ended: bool,
	failed: Option<String>,
	serial: u64,
	dropped: u64,
	late: u64,
	shown: u64,
	thread: Mutex<Option<JoinHandle<()>>>,
}

impl Player {
	pub fn open(path: &Path, Ring: usize) -> Result<Player> {
		Self::open_with(path, Ring, Arc::new(SystemTime::new()))
	}

	pub fn open_with(path: &Path, Ring: usize, Time: Arc<dyn TimeSource>) -> Result<Player> {

		let Ring = Ring.max(2);
		let Dec = VideoDecoder::open(path)?;
		let Device = Dec.gpu().device.clone();
		let Context = Dec.gpu().context.clone();
		if let Ok(Mt) = Context.cast::<ID3D11Multithread>() {
			unsafe {
				let _ = Mt.SetMultithreadProtected(true);
			}
		}
		let Info = Dec.info().clone();
		let Codec = Dec.codec_name();
		let Track = Dec.track();
		let Timescale = Track.timescale.max(1) as f64;
		let Pts: Vec<i64> = Track.samples.iter().map(|S| S.pts).collect();
		let Keys: Vec<usize> = Track.samples.iter().enumerate().filter(|(_, S)| S.key).map(|(I, _)| I).collect();
		let First = Pts.iter().copied().min().unwrap_or(0);
		let Last = Pts.iter().copied().max().unwrap_or(0);
		let FrameDuration = if Info.frame_rate > 0.0 { 1.0 / Info.frame_rate } else { 1.0 / 30.0 };
		let Shared = Arc::new(Shared::default());
		let (MsgTx, MsgRx) = channel();
		let (CmdTx, CmdRx) = channel();
		let (FreeTx, FreeRx) = channel();
		for S in 0..Ring {
			let _ = FreeTx.send(S);
		}
		let Worker = Worker { dec: Dec, slots: Ring, shared: Shared.clone(), msg_tx: MsgTx, cmd_rx: CmdRx, free_rx: FreeRx, free_tx: FreeTx.clone(), ring: None };
		let Boxed = SendBox(Worker);
		let Thread = std::thread::Builder::new()
			.name("rustdecoder-decode".into())
			.spawn(move || {
				let B = Boxed;
				B.0.run();
			})
			.map_err(Error::Io)?;
		let mut Clock = Clock::new(Time);
		Clock.seek(First as f64 / Timescale);
		Ok(Player {
			info: Info,
			codec: Codec,
			device: Device,
			context: Context,
			clock: Clock,
			timescale: Timescale,
			pts: Pts,
			keys: Keys,
			start_time: First as f64 / Timescale,
			end_time: Last as f64 / Timescale + FrameDuration,
			frame_duration: FrameDuration,
			ring: Ring,
			epoch: 0,
			shared: Shared,
			msg_rx: MsgRx,
			cmd_tx: CmdTx,
			free_tx: FreeTx,
			pending: VecDeque::new(),
			current: None,
			ended: false,
			failed: None,
			serial: 0,
			dropped: 0,
			late: 0,
			shown: 0,
			thread: Mutex::new(Some(Thread)),
		})

	}

	pub fn info(&self) -> &StreamInfo {
		&self.info
	}

	pub fn codec_name(&self) -> &'static str {
		self.codec
	}

	pub fn device(&self) -> &ID3D11Device {
		&self.device
	}

	pub fn context(&self) -> &ID3D11DeviceContext {
		&self.context
	}

	pub fn start_earlier(&mut self, t: f64) {
		if t < self.start_time {
			self.start_time = t;
			self.clock.seek(t);
		}
	}

	pub fn range(&self) -> (f64, f64) {
		(self.start_time, self.end_time)
	}

	pub fn error(&self) -> Option<&str> {
		self.failed.as_deref()
	}

	pub fn finished(&self) -> bool {
		self.ended && self.pending.is_empty()
	}

	pub fn stats(&self) -> Stats {
		Stats {
			decoded: self.shared.decoded.load(Ordering::Relaxed),
			skipped_by_seek: self.shared.skipped.load(Ordering::Relaxed),
			dropped: self.dropped,
			late: self.late,
			shown: self.shown,
			max_in_flight: self.shared.max_in_flight.load(Ordering::Relaxed),
			ring: self.ring,
		}
	}

	pub fn in_flight(&self) -> usize {
		self.shared.in_flight.load(Ordering::SeqCst)
	}

	fn release(&mut self, Slot: usize) {

		self.shared.in_flight.fetch_sub(1, Ordering::SeqCst);
		let _ = self.free_tx.send(Slot);

	}

	fn pump(&mut self) {
		while let Ok(M) = self.msg_rx.try_recv() {
			match M {
				Msg::Frame(R) if R.epoch == self.epoch => self.pending.push_back(R),
				Msg::Frame(R) => self.release(R.slot),
				Msg::Ended(G) if G == self.epoch => self.ended = true,
				Msg::Failed(G, E) if G == self.epoch => {
					self.failed = Some(E);
					self.ended = true;
				}
				_ => {}
			}
		}
	}

	pub fn wait_ahead(&mut self, Now: f64, Timeout: Duration) -> bool {

		let T0 = Instant::now();
		loop {
			self.pump();
			let Full = self.pending.len() + self.current.is_some() as usize >= self.ring;
			if self.ended || Full || self.pending.iter().any(|R| R.pts > Now + 1e-9) {
				return true;
			}
			if T0.elapsed() > Timeout {
				return false;
			}
			std::thread::sleep(Duration::from_micros(500));
		}

	}

	pub fn frame_for(&mut self, Now: f64) -> Option<Shown> {

		self.pump();
		while self.pending.front().is_some_and(|R| R.pts <= Now + 1e-9) {
			let Next = self.pending.pop_front().unwrap();
			if let Some(Old) = self.current.take() {
				if !Old.returned {
					self.dropped += 1;
				}
				self.release(Old.ready.slot);
			}
			self.current = Some(Current { ready: Next, returned: false });
		}
		let Cur = self.current.as_mut()?;
		if !Cur.returned {
			Cur.returned = true;
			self.serial += 1;
			self.shown += 1;
			if Now - Cur.ready.pts > self.frame_duration + 1e-9 {
				self.late += 1;
			}
		}
		let R = &Cur.ready;
		Some(Shown { serial: self.serial, texture: R.texture.clone(), slice: R.slot as u32, pts: R.pts, left: R.left, top: R.top, width: R.width, height: R.height, bit_depth: R.bit_depth })

	}

	pub fn frame_now(&mut self) -> Option<Shown> {

		let t = self.clock.time();
		self.frame_for(t)

	}

	pub fn seek(&mut self, t: f64) {

		let t = t.clamp(self.start_time, self.end_time);
		let Plan = plan_seek(&self.pts, &self.keys, (t * self.timescale + 1e-6).floor() as i64);
		self.epoch += 1;
		self.ended = false;
		self.failed = None;
		if let Some(C) = self.current.take() {
			self.release(C.ready.slot);
		}
		while let Some(R) = self.pending.pop_front() {
			self.release(R.slot);
		}
		let _ = self.cmd_tx.send(Cmd::Seek { epoch: self.epoch, start: Plan.start_sample, skip_until: Plan.landing_pts });
		self.clock.seek(t);

	}
}

impl Drop for Player {
	fn drop(&mut self) {

		self.shared.stop.store(true, Ordering::SeqCst);
		if let Some(h) = self.thread.lock().ok().and_then(|mut G| G.take()) {
			let _ = h.join();
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn clock_runs_pauses_seeks() {

		let t = Arc::new(FakeTime::new());
		let mut C = Clock::new(t.clone());
		assert_eq!(C.time(), 0.0);
		t.advance(5.0);
		assert_eq!(C.time(), 0.0);
		C.start(10.0);
		t.advance(2.0);
		assert!((C.time() - 12.0).abs() < 1e-9);
		C.pause();
		t.advance(100.0);
		assert!((C.time() - 12.0).abs() < 1e-9);
		C.resume();
		t.advance(1.0);
		assert!((C.time() - 13.0).abs() < 1e-9);
		C.seek(3.0);
		t.advance(0.5);
		assert!((C.time() - 3.5).abs() < 1e-9);

	}

	#[test]
	fn seek_plan() {

		let Pts = [0, 3, 1, 2, 4, 7, 5, 6];
		let Keys = [0, 4];
		assert_eq!(plan_seek(&Pts, &Keys, 5), SeekPlan { start_sample: 0, landing_pts: 5 });
		assert_eq!(plan_seek(&Pts, &Keys, 2), SeekPlan { start_sample: 0, landing_pts: 2 });
		assert_eq!(plan_seek(&Pts, &Keys, -10), SeekPlan { start_sample: 0, landing_pts: 0 });
		assert_eq!(plan_seek(&Pts, &Keys, 100), SeekPlan { start_sample: 0, landing_pts: 7 });
		let Keys3 = [0, 4, 8];
		let Pts3 = [0, 3, 1, 2, 4, 7, 5, 6, 8, 11, 9, 10];
		assert_eq!(plan_seek(&Pts3, &Keys3, 9), SeekPlan { start_sample: 4, landing_pts: 9 });

	}
}

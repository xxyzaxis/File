use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, Once};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, w};

use crate::player::Shown;
use crate::playback::{Playback, PlaybackOptions};
use crate::present::{Colorimetry, Converter, Params, Target, rotated_size};
use crate::{Error, Result};

const FLAGS: i32 = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0;

#[derive(Debug, Clone)]
pub enum Placement {
	TopLevel { title: String, width: u32, height: u32 },
	Popup { owner: isize, x: i32, y: i32, width: u32, height: u32 },
	Child { parent: isize, x: i32, y: i32, width: u32, height: u32 },
	Existing(isize),
}

#[derive(Debug, Clone)]
pub struct WindowOptions {
	pub background: [f32; 4],
	pub audio: bool,
	pub muted: bool,
	pub volume: f32,
	pub looping: bool,
	pub autoplay: bool,
	pub visible: bool,
	pub ring: usize,
}

impl Default for WindowOptions {
	fn default() -> Self {
		WindowOptions { background: [0.0, 0.0, 0.0, 1.0], audio: true, muted: false, volume: 1.0, looping: false, autoplay: true, visible: true, ring: 6 }
	}
}

#[derive(Debug, Clone, Default)]
pub struct WindowState {
	pub playing: bool,
	pub ended: bool,
	pub position: f64,
	pub duration: f64,
	pub picture: Option<f64>,
	pub audio_position: Option<f64>,
	pub has_audio: bool,
	pub audio_note: String,
	pub presented: u64,
	pub shown: u64,
	pub dropped: u64,
	pub late: u64,
	pub size: (u32, u32),
	pub video_size: (u32, u32),
	pub codec: &'static str,
	pub volume: f32,
	pub muted: bool,
	pub error: Option<String>,
	pub closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowEvent {
	Click,
	DoubleClick,
	Wheel(i32),
	MouseMove,
	Leave,
	Closed,
}

#[derive(Debug, Clone)]
pub struct Capture {
	pub width: u32,
	pub height: u32,
	pub bgra: Vec<u8>,
}

impl Capture {
	pub fn pixel(&self, X: u32, Y: u32) -> [u8; 4] {

		let I = ((Y * self.width + X) * 4) as usize;
		[self.bgra[I + 2], self.bgra[I + 1], self.bgra[I], self.bgra[I + 3]]

	}

	pub fn mean(&self, X: u32, Y: u32, W: u32, H: u32) -> [f64; 3] {

		let mut Sum = [0u64; 3];
		for Yy in Y..(Y + H).min(self.height) {
			for Xx in X..(X + W).min(self.width) {
				let P = self.pixel(Xx, Yy);
				for K in 0..3 {
					Sum[K] += P[K] as u64;
				}
			}
		}
		let N = (W.min(self.width - X.min(self.width)) * H.min(self.height - Y.min(self.height))).max(1) as f64;
		[Sum[0] as f64 / N, Sum[1] as f64 / N, Sum[2] as f64 / N]

	}
}

pub fn letterbox(Cw: u32, Ch: u32, Vw: u32, Vh: u32) -> (i32, i32, u32, u32) {

	if Cw == 0 || Ch == 0 || Vw == 0 || Vh == 0 {
		return (0, 0, Cw, Ch);
	}
	let S = (Cw as f64 / Vw as f64).min(Ch as f64 / Vh as f64);
	let W = ((Vw as f64 * S).round() as u32).clamp(1, Cw);
	let H = ((Vh as f64 * S).round() as u32).clamp(1, Ch);
	(((Cw - W) / 2) as i32, ((Ch - H) / 2) as i32, W, H)

}

pub fn shown_size(Frame: (u32, u32), Coded: (u32, u32), Display: (u32, u32)) -> (u32, u32) {

	if Frame == Coded || Coded.0 == 0 || Coded.1 == 0 || Display.0 == 0 || Display.1 == 0 {
		return if Frame == Coded && Display.0 > 0 && Display.1 > 0 { Display } else { Frame };
	}
	let Par = (Display.0 as f64 * Coded.1 as f64) / (Display.1 as f64 * Coded.0 as f64);
	(((Frame.0 as f64 * Par).round() as u32).max(1), Frame.1)

}

enum Cmd {
	Play,
	Pause,
	Toggle,
	Seek(f64),
	Volume(f32),
	Mute(bool),
	Looping(bool),
	Background([f32; 4]),
	Redraw,
	Capture(Sender<std::result::Result<Capture, String>>),
}

struct Shared {
	state: Mutex<WindowState>,
	events: Mutex<VecDeque<WindowEvent>>,
	stop: AtomicBool,
	closed: AtomicBool,
	hwnd: AtomicU64,
}

pub struct VideoWindow {
	shared: Arc<Shared>,
	cmd: Sender<Cmd>,
	render: Option<JoinHandle<()>>,
	window: Option<JoinHandle<()>>,
	hwnd: isize,
	owns_window: bool,
}

thread_local! {
	static SHARED: std::cell::RefCell<Option<Arc<Shared>>> = const { std::cell::RefCell::new(None) };
}

unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {

	let Push = |E: WindowEvent| SHARED.with(|S| {
		if let Some(S) = S.borrow().as_ref() {
			let mut Q = S.events.lock().unwrap();
			if E == WindowEvent::MouseMove && Q.back() == Some(&E) {
				return;
			}
			Q.push_back(E);
		}
	});
	match Msg {
		WM_MOUSEMOVE => {
			let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: Hwnd, dwHoverTime: 0 };
			unsafe {
				let _ = TrackMouseEvent(&mut t);
			}
			Push(WindowEvent::MouseMove);
		}
		WM_MOUSELEAVE => Push(WindowEvent::Leave),
		WM_ERASEBKGND => return LRESULT(1),
		WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
		WM_LBUTTONDOWN => Push(WindowEvent::Click),
		WM_LBUTTONDBLCLK => Push(WindowEvent::DoubleClick),
		WM_MOUSEWHEEL => Push(WindowEvent::Wheel(((Wp.0 >> 16) & 0xffff) as u16 as i16 as i32)),
		WM_CLOSE => {
			Push(WindowEvent::Closed);
			SHARED.with(|S| {
				if let Some(S) = S.borrow().as_ref() {
					S.closed.store(true, Ordering::SeqCst);
				}
			});
		}
		WM_DESTROY => unsafe { PostQuitMessage(0) },
		_ => {}
	}
	unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }

}

fn register_class() {

	static ONCE: Once = Once::new();
	ONCE.call_once(|| unsafe {
		let Ok(Inst) = GetModuleHandleW(None) else { return };
		let Wc = WNDCLASSW {
			style: CS_DBLCLKS,
			lpfnWndProc: Some(wndproc),
			hInstance: Inst.into(),
			hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
			hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
			lpszClassName: w!("rustdecoder.VideoWindow"),
			..Default::default()
		};
		RegisterClassW(&Wc);
	});

}

fn window_thread(Place: Placement, Visible: bool, Shared: Arc<Shared>, Tx: Sender<std::result::Result<isize, String>>) {

	SHARED.with(|S| *S.borrow_mut() = Some(Shared));
	register_class();
	unsafe {
		let Inst = GetModuleHandleW(None).unwrap_or_default();
		let Hwnd = match &Place {
			Placement::TopLevel { title: Title, width: Width, height: Height } => {
				let Style = WS_OVERLAPPEDWINDOW;
				let mut R = RECT { left: 0, top: 0, right: *Width as i32, bottom: *Height as i32 };
				let _ = AdjustWindowRectEx(&mut R, Style, false, WINDOW_EX_STYLE(0));
				let t: Vec<u16> = Title.encode_utf16().chain(std::iter::once(0)).collect();
				CreateWindowExW(
					WINDOW_EX_STYLE(0),
					w!("rustdecoder.VideoWindow"),
					windows::core::PCWSTR(t.as_ptr()),
					Style,
					CW_USEDEFAULT,
					CW_USEDEFAULT,
					R.right - R.left,
					R.bottom - R.top,
					None,
					None,
					Some(Inst.into()),
					None,
				)
			}
			Placement::Popup { owner: Owner, x: X, y: Y, width: Width, height: Height } => CreateWindowExW(
				WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0),
				w!("rustdecoder.VideoWindow"),
				w!(""),
				WS_POPUP,
				*X,
				*Y,
				(*Width).max(1) as i32,
				(*Height).max(1) as i32,
				Some(HWND(*Owner as *mut _)),
				None,
				Some(Inst.into()),
				None,
			),
			Placement::Child { parent: Parent, x: X, y: Y, width: Width, height: Height } => CreateWindowExW(
				WINDOW_EX_STYLE(0),
				w!("rustdecoder.VideoWindow"),
				w!(""),
				WS_CHILD | WS_CLIPSIBLINGS,
				*X,
				*Y,
				(*Width).max(1) as i32,
				(*Height).max(1) as i32,
				Some(HWND(*Parent as *mut _)),
				None,
				Some(Inst.into()),
				None,
			),
			Placement::Existing(_) => unreachable!("no window thread for an existing window"),
		};
		let Hwnd = match Hwnd {
			Ok(H) => H,
			Err(E) => {
				let _ = Tx.send(Err(format!("CreateWindowEx: {E}")));
				return;
			}
		};
		if Visible {
			let _ = ShowWindow(Hwnd, SW_SHOWNOACTIVATE);
		}
		let _ = Tx.send(Ok(Hwnd.0 as isize));
		let mut Msg = MSG::default();
		while GetMessageW(&mut Msg, None, 0, 0).as_bool() {
			let _ = TranslateMessage(&Msg);
			DispatchMessageW(&Msg);
		}
	}

}

fn client_size(Hwnd: HWND) -> (u32, u32) {

	let mut R = RECT::default();
	unsafe {
		if GetClientRect(Hwnd, &mut R).is_err() {
			return (0, 0);
		}
	}
	((R.right - R.left).max(0) as u32, (R.bottom - R.top).max(0) as u32)

}

struct SendBox<T>(T);
unsafe impl<T> Send for SendBox<T> {}

struct Swap {
	sc: IDXGISwapChain1,
	waitable: HANDLE,
	size: (u32, u32),
	target: Option<Target>,
}

impl Drop for Swap {
	fn drop(&mut self) {
		if !self.waitable.is_invalid() {
			unsafe {
				let _ = windows::Win32::Foundation::CloseHandle(self.waitable);
			}
		}
	}
}

fn gpu<T>(What: &str, R: windows::core::Result<T>) -> Result<T> {
	R.map_err(|E| Error::Gpu(format!("{What}: {E}")))
}

fn make_swap(Device: &ID3D11Device, Hwnd: HWND, Size: (u32, u32)) -> Result<Swap> {
	unsafe {
		let Dxgi: IDXGIDevice = gpu("IDXGIDevice", Device.cast())?;
		let Adapter = gpu("GetAdapter", Dxgi.GetAdapter())?;
		let Factory: IDXGIFactory2 = gpu("IDXGIFactory2", Adapter.GetParent())?;
		let Desc = DXGI_SWAP_CHAIN_DESC1 {
			Width: Size.0.max(1),
			Height: Size.1.max(1),
			Format: DXGI_FORMAT_B8G8R8A8_UNORM,
			Stereo: false.into(),
			SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
			BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
			BufferCount: 3u32,
			Scaling: DXGI_SCALING_STRETCH,
			SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
			AlphaMode: DXGI_ALPHA_MODE_IGNORE,
			Flags: FLAGS as u32,
		};
		let Sc = gpu("CreateSwapChainForHwnd", Factory.CreateSwapChainForHwnd(Device, Hwnd, &Desc, None, None))?;
		let _ = Factory.MakeWindowAssociation(Hwnd, DXGI_MWA_NO_ALT_ENTER);
		let Sc2: IDXGISwapChain2 = gpu("IDXGISwapChain2", Sc.cast())?;
		gpu("SetMaximumFrameLatency", Sc2.SetMaximumFrameLatency(1))?;
		let Waitable = Sc2.GetFrameLatencyWaitableObject();
		Ok(Swap { sc: Sc, waitable: Waitable, size: (Desc.Width, Desc.Height), target: None })
	}
}

struct Render {
	pb: Playback,
	conv: Converter,
	swap: Swap,
	hwnd: HWND,
	shared: Arc<Shared>,
	context: ID3D11DeviceContext,
	device: ID3D11Device,
	params: Params,
	coded: (u32, u32),
	display: (u32, u32),
	background: [f32; 4],
	looping: bool,
	volume: f32,
	muted: bool,
	shown: Option<Shown>,
	drawn_serial: u64,
	dirty: bool,
	presented: u64,
	start: f64,
	end: f64,
	ended: bool,
	capture: Vec<Sender<std::result::Result<Capture, String>>>,
	staging: Option<(ID3D11Texture2D, u32, u32)>,
	codec: &'static str,
}

impl Render {
	fn apply_queued(&mut self, First: Option<Cmd>, Rx: &Receiver<Cmd>) {

		let mut Queued: Vec<Cmd> = First.into_iter().collect();
		while let Ok(C) = Rx.try_recv() {
			Queued.push(C);
		}
		let LastSeek = Queued.iter().rposition(|C| matches!(C, Cmd::Seek(_)));
		for (I, C) in Queued.into_iter().enumerate() {
			if matches!(C, Cmd::Seek(_)) && Some(I) != LastSeek {
				continue;
			}
			self.apply(C);
		}

	}

	fn apply(&mut self, C: Cmd) {
		match C {
			Cmd::Toggle if self.pb.is_playing() => self.pb.pause(),
			Cmd::Play | Cmd::Toggle => {
				if self.ended {
					self.pb.seek(self.start);
					self.ended = false;
				}
				self.pb.play();
			}
			Cmd::Pause => self.pb.pause(),
			Cmd::Seek(t) => {
				self.pb.seek(self.start + t.max(0.0));
				self.ended = false;
			}
			Cmd::Volume(V) => {
				self.volume = V.clamp(0.0, 1.0);
				self.pb.set_volume(self.volume);
			}
			Cmd::Mute(M) => {
				self.muted = M;
				self.pb.set_muted(M);
			}
			Cmd::Looping(L) => self.looping = L,
			Cmd::Background(B) => {
				self.background = B;
				self.dirty = true;
			}
			Cmd::Redraw => self.dirty = true,
			Cmd::Capture(Tx) => {
				self.capture.push(Tx);
				self.dirty = true;
			}
		}
	}

	fn resize(&mut self, Size: (u32, u32)) -> Result<()> {

		self.swap.target = None;
		unsafe {
			self.context.ClearState();
			self.context.Flush();
			gpu("ResizeBuffers", self.swap.sc.ResizeBuffers(0, Size.0, Size.1, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(FLAGS)))?;
		}
		self.swap.size = Size;
		self.dirty = true;
		Ok(())

	}

	fn back_buffer(&mut self) -> Result<Target> {

		if let Some(t) = &self.swap.target {
			return Ok(t.clone());
		}
		let Bb: ID3D11Texture2D = gpu("GetBuffer", unsafe { self.swap.sc.GetBuffer(0) })?;
		let t = self.conv.target_for(&Bb)?;
		self.swap.target = Some(t.clone());
		Ok(t)

	}

	fn draw(&mut self) -> Result<()> {

		let Target = self.back_buffer()?;
		unsafe {
			let _ = WaitForSingleObject(self.swap.waitable, 100);
		}
		self.conv.clear(&Target, self.background);
		if let Some(F) = &self.shown {
			let (Sw, Sh) = shown_size((F.width, F.height), self.coded, self.display);
			let (Vw, Vh) = rotated_size(Sw, Sh, self.params.rotation);
			let R = letterbox(Target.width, Target.height, Vw, Vh);
			self.conv.convert_rect(&F.source(), &self.params, &Target, R)?;
			self.drawn_serial = F.serial;
		}
		if !self.capture.is_empty() {
			let C = self.read_back(&Target);
			for Tx in self.capture.drain(..) {
				let _ = Tx.send(C.clone());
			}
		}
		let Hr = unsafe { self.swap.sc.Present(1, DXGI_PRESENT(0)) };
		if Hr == DXGI_ERROR_DEVICE_REMOVED || Hr == DXGI_ERROR_DEVICE_RESET {
			return Err(Error::Gpu(format!("Present: {Hr:?}")));
		}
		self.presented += 1;
		self.dirty = false;
		Ok(())

	}

	fn read_back(&mut self, t: &Target) -> std::result::Result<Capture, String> {
		unsafe {
			if self.staging.as_ref().is_none_or(|(_, W, H)| (*W, *H) != (t.width, t.height)) {
				let D = D3D11_TEXTURE2D_DESC {
					Width: t.width,
					Height: t.height,
					MipLevels: 1,
					ArraySize: 1,
					Format: DXGI_FORMAT_B8G8R8A8_UNORM,
					SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
					Usage: D3D11_USAGE_STAGING,
					CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
					..Default::default()
				};
				let mut S = None;
				self.device.CreateTexture2D(&D, None, Some(&mut S)).map_err(|E| format!("staging: {E}"))?;
				self.staging = Some((S.ok_or("no staging texture")?, t.width, t.height));
			}
			let Staging = &self.staging.as_ref().unwrap().0;
			self.context.CopyResource(Staging, &t.texture);
			let mut M = D3D11_MAPPED_SUBRESOURCE::default();
			self.context.Map(Staging, 0, D3D11_MAP_READ, 0, Some(&mut M)).map_err(|E| format!("Map: {E}"))?;
			let mut Bgra = Vec::with_capacity((t.width * t.height * 4) as usize);
			for Row in 0..t.height as usize {
				Bgra.extend_from_slice(std::slice::from_raw_parts((M.pData as *const u8).add(Row * M.RowPitch as usize), t.width as usize * 4));
			}
			self.context.Unmap(Staging, 0);
			Ok(Capture { width: t.width, height: t.height, bgra: Bgra })
		}
	}

	fn publish(&self, error: Option<&str>) {

		let Time = self.pb.time();
		let St = self.pb.stats();
		let mut S = self.shared.state.lock().unwrap();
		S.playing = self.pb.is_playing();
		S.ended = self.ended;
		S.duration = (self.end - self.start).max(0.0);
		S.position = if self.ended { S.duration } else { (Time - self.start).clamp(0.0, S.duration) };
		S.picture = self.shown.as_ref().map(|F| F.pts - self.start);
		S.audio_position = self.pb.audio_position().map(|P| P - self.start);
		S.has_audio = self.pb.has_audio();
		S.audio_note = self.pb.audio_note().to_string();
		S.presented = self.presented;
		(S.shown, S.dropped, S.late) = (St.shown, St.dropped, St.late);
		S.size = self.swap.size;
		S.video_size = self.shown.as_ref().map_or((0, 0), |F| {
			let (W, H) = shown_size((F.width, F.height), self.coded, self.display);
			rotated_size(W, H, self.params.rotation)
		});
		S.codec = self.codec;
		S.volume = self.volume;
		S.muted = self.muted;
		if let Some(E) = error.map(str::to_string).or_else(|| self.pb.player.error().map(str::to_string)) {
			S.error = Some(E);
		}
		S.closed = self.shared.closed.load(Ordering::SeqCst);

	}

	fn run(mut self, Rx: Receiver<Cmd>) {

		let mut error: Option<String> = None;
		let mut LastPublish = Instant::now() - Duration::from_secs(1);
		while !self.shared.stop.load(Ordering::SeqCst) && error.is_none() {
			self.apply_queued(None, &Rx);
			let (Cw, Ch) = client_size(self.hwnd);
			if Cw > 0 && Ch > 0 && (Cw, Ch) != self.swap.size {
				if let Err(E) = self.resize((Cw, Ch)) {
					error = Some(E.to_string());
					break;
				}
			}
			if self.pb.is_playing() && self.pb.finished() && self.pb.time() >= self.end - 1e-3 {
				if self.looping {
					self.pb.seek(self.start);
				} else {
					self.pb.pause();
					self.ended = true;
					self.dirty = true;
				}
			}
			if let Some(F) = self.pb.frame() {
				if F.serial != self.drawn_serial || self.shown.is_none() {
					self.shown = Some(F);
					self.dirty = true;
				}
			}
			if self.dirty && Cw > 0 && Ch > 0 {
				if let Err(E) = self.draw() {
					error = Some(E.to_string());
					break;
				}
			} else if self.dirty && !self.capture.is_empty() {
				for Tx in self.capture.drain(..) {
					let _ = Tx.send(Err("the window has no size".into()));
				}
				self.dirty = false;
			}
			if LastPublish.elapsed() >= Duration::from_millis(15) || self.dirty {
				self.publish(None);
				LastPublish = Instant::now();
			}
			let Wait = if self.pb.is_playing() { Duration::from_millis(1) } else { Duration::from_millis(10) };
			match Rx.recv_timeout(Wait) {
				Ok(C) => self.apply_queued(Some(C), &Rx),
				Err(RecvTimeoutError::Timeout) => {}
				Err(RecvTimeoutError::Disconnected) => break,
			}
		}
		for Tx in self.capture.drain(..) {
			let _ = Tx.send(Err("the window is closing".into()));
		}
		self.publish(error.as_deref());

	}
}

impl VideoWindow {
	pub fn open(path: &Path, Place: Placement, Opts: WindowOptions) -> Result<VideoWindow> {

		let Shared = Arc::new(Shared {
			state: Mutex::new(WindowState::default()),
			events: Mutex::new(VecDeque::new()),
			stop: AtomicBool::new(false),
			closed: AtomicBool::new(false),
			hwnd: AtomicU64::new(0),
		});
		let Pb = Playback::open(path, PlaybackOptions { ring: Opts.ring, audio: Opts.audio, output: crate::audio_out::OutputOptions { muted: Opts.muted, volume: Opts.volume } })?;
		Pb.set_volume(Opts.volume);
		Pb.set_muted(Opts.muted);

		let (Hwnd, Window, OwnsWindow) = match Place {
			Placement::Existing(H) => (H, None, false),
			P => {
				let (Tx, Rx) = channel();
				let S2 = Shared.clone();
				let Visible = Opts.visible;
				let t = std::thread::Builder::new().name("rustdecoder-window".into()).spawn(move || window_thread(P, Visible, S2, Tx)).map_err(Error::Io)?;
				match Rx.recv_timeout(Duration::from_secs(10)) {
					Ok(Ok(H)) => (H, Some(t), true),
					Ok(Err(E)) => {
						let _ = t.join();
						return Err(Error::Gpu(E));
					}
					Err(_) => return Err(Error::Gpu("window thread did not answer".into())),
				}
			}
		};
		Shared.hwnd.store(Hwnd as u64, Ordering::SeqCst);
		let Handle = HWND(Hwnd as *mut _);

		let Info = Pb.player.info().clone();
		let (Start, End) = Pb.player.range();
		let Device = Pb.player.device().clone();
		let Context = Pb.player.context().clone();
		let mut Size = client_size(Handle);
		if Size.0 == 0 || Size.1 == 0 {
			Size = (Info.width.max(1), Info.height.max(1));
		}
		let Setup = || -> Result<(Converter, Swap)> {
			let Conv = Converter::new(&Device, &Context)?;
			let Swap = make_swap(&Device, Handle, Size)?;
			Ok((Conv, Swap))
		};
		let (Conv, Swap) = match Setup() {
			Ok(V) => V,
			Err(E) => {
				if OwnsWindow {
					unsafe {
						let _ = PostMessageW(Some(Handle), WM_CLOSE, WPARAM(0), LPARAM(0));
					}
					if let Some(W) = Window {
						let _ = W.join();
					}
				}
				return Err(E);
			}
		};
		let Params = Params { colour: Colorimetry::from_vui(&Info.vui, Info.width, Info.height), rotation: Info.rotation, flip: false };
		let Codec = Pb.player.codec_name();
		let mut R = Render {
			pb: Pb,
			conv: Conv,
			swap: Swap,
			hwnd: Handle,
			shared: Shared.clone(),
			context: Context,
			device: Device,
			params: Params,
			coded: (Info.width, Info.height),
			display: Info.display,
			background: Opts.background,
			looping: Opts.looping,
			volume: Opts.volume,
			muted: Opts.muted,
			shown: None,
			drawn_serial: 0,
			dirty: true,
			presented: 0,
			start: Start,
			end: End,
			ended: false,
			capture: Vec::new(),
			staging: None,
			codec: Codec,
		};
		if let Err(E) = R.draw() {
			log::warn!("first present: {E}");
		}
		R.publish(None);
		let (Cmd, Rx) = channel();
		if Opts.autoplay {
			let _ = Cmd.send(Cmd::Play);
		}
		let Boxed = SendBox(R);
		let Render = std::thread::Builder::new()
			.name("rustdecoder-render".into())
			.spawn(move || {
				let B = Boxed;
				B.0.run(Rx);
			})
			.map_err(Error::Io)?;
		Ok(VideoWindow { shared: Shared, cmd: Cmd, render: Some(Render), window: Window, hwnd: Hwnd, owns_window: OwnsWindow })

	}

	pub fn hwnd(&self) -> isize {
		self.hwnd
	}

	pub fn play(&self) {
		let _ = self.cmd.send(Cmd::Play);
	}

	pub fn pause(&self) {
		let _ = self.cmd.send(Cmd::Pause);
	}

	pub fn toggle(&self) {
		let _ = self.cmd.send(Cmd::Toggle);
	}

	pub fn seek(&self, t: f64) {
		let _ = self.cmd.send(Cmd::Seek(t));
	}

	pub fn seek_fraction(&self, F: f64) {

		let D = self.state().duration;
		self.seek(F.clamp(0.0, 1.0) * D);

	}

	pub fn set_volume(&self, V: f32) {
		let _ = self.cmd.send(Cmd::Volume(V));
	}

	pub fn set_muted(&self, M: bool) {
		let _ = self.cmd.send(Cmd::Mute(M));
	}

	pub fn set_looping(&self, L: bool) {
		let _ = self.cmd.send(Cmd::Looping(L));
	}

	pub fn set_background(&self, Rgba: [f32; 4]) {
		let _ = self.cmd.send(Cmd::Background(Rgba));
	}

	pub fn redraw(&self) {
		let _ = self.cmd.send(Cmd::Redraw);
	}

	pub fn state(&self) -> WindowState {
		self.shared.state.lock().unwrap().clone()
	}

	pub fn take_events(&self) -> Vec<WindowEvent> {
		self.shared.events.lock().unwrap().drain(..).collect()
	}

	pub fn set_rect(&self, X: i32, Y: i32, Width: u32, Height: u32) {
		if self.owns_window {
			unsafe {
				let _ = SetWindowPos(HWND(self.hwnd as *mut _), None, X, Y, Width.max(1) as i32, Height.max(1) as i32, SWP_NOACTIVATE | SWP_NOZORDER);
			}
		}
	}

	pub fn set_visible(&self, Visible: bool) {
		if self.owns_window {
			unsafe {
				let _ = ShowWindow(HWND(self.hwnd as *mut _), if Visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
			}
		}
	}

	pub fn capture(&self) -> std::result::Result<Capture, String> {

		let (Tx, Rx) = channel();
		self.cmd.send(Cmd::Capture(Tx)).map_err(|_| "the window is closed".to_string())?;
		Rx.recv_timeout(Duration::from_secs(2)).map_err(|_| "no answer from the render thread".to_string())?

	}
}

impl Drop for VideoWindow {
	fn drop(&mut self) {

		self.shared.stop.store(true, Ordering::SeqCst);
		let _ = self.cmd.send(Cmd::Redraw);
		if let Some(H) = self.render.take() {
			let _ = H.join();
		}
		if self.owns_window {
			unsafe {
				let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
			}
			if let Some(W) = self.window.take() {
				let _ = W.join();
			}
		}

	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn letterbox_keeps_the_aspect() {

		assert_eq!(letterbox(800, 600, 1920, 1080), (0, 75, 800, 450));
		assert_eq!(letterbox(1000, 400, 1920, 1080), (144, 0, 711, 400));
		assert_eq!(letterbox(600, 600, 1080, 1920), (131, 0, 338, 600));
		assert_eq!(letterbox(640, 360, 1920, 1080), (0, 0, 640, 360));
		assert_eq!(letterbox(0, 0, 10, 10), (0, 0, 0, 0));

	}

	#[test]
	fn display_size_follows_the_pixel_aspect_ratio() {

		assert_eq!(shown_size((640, 360), (640, 360), (640, 360)), (640, 360));
		assert_eq!(shown_size((640, 360), (640, 360), (0, 0)), (640, 360));
		assert_eq!(shown_size((640, 360), (640, 360), (853, 360)), (853, 360));
		assert_eq!(letterbox(800, 600, 853, 360), (0, 131, 800, 338));
		assert_eq!(shown_size((320, 180), (640, 360), (853, 360)), (427, 180));

	}
}

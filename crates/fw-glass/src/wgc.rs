#![allow(non_snake_case)]

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Select, bounded};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
	Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureDirtyRegionMode, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Security::Authorization::AppCapabilityAccess::{AppCapability, AppCapabilityAccessStatus};
use windows::UI::WindowId;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Multithread, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, HMONITOR, MONITORINFO, MONITORINFOEXW};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible};
use windows::core::{HSTRING, IInspectable, Interface, PCWSTR};
use windows_collections::IIterable;

use super::Cmd;
use super::capture::{Dirty, MonError, Pumped, is_device_lost};
use super::gpu::{Gpu, Source};
use super::rest::Pace;

type R<T> = windows::core::Result<T>;

#[windows::core::interface("bb91f61b-218a-587d-8580-2701a74c0525")]
unsafe trait IDisplayGraphicsCaptureSession: windows::core::IUnknown {
	fn GetIids(&self, Count: *mut u32, Iids: *mut *mut windows::core::GUID) -> windows::core::HRESULT;
	fn GetRuntimeClassName(&self, Name: *mut *mut c_void) -> windows::core::HRESULT;
	fn GetTrustLevel(&self, Level: *mut i32) -> windows::core::HRESULT;
	fn SetWindowExclusionList(&self, Windows: *mut c_void, Result: *mut u64) -> windows::core::HRESULT;
	fn GetWindowExclusionList(&self, Result: *mut *mut c_void) -> windows::core::HRESULT;
}

#[windows::core::interface("71616dc8-fea5-5741-a3d8-591acc39a9ee")]
unsafe trait IDirect3D11CaptureFrame3: windows::core::IUnknown {
	fn GetIids(&self, Count: *mut u32, Iids: *mut *mut windows::core::GUID) -> windows::core::HRESULT;
	fn GetRuntimeClassName(&self, Name: *mut *mut c_void) -> windows::core::HRESULT;
	fn GetTrustLevel(&self, Level: *mut i32) -> windows::core::HRESULT;
	fn ConfigurationIteration(&self, Result: *mut u64) -> windows::core::HRESULT;
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Access {
	Allowed,
	Not(String),
	Unreadable(String),
}

impl Access {
	pub(super) fn why_not(&self) -> Option<&str> {
		match self {
			Access::Allowed => None,
			Access::Not(W) | Access::Unreadable(W) => Some(W),
		}
	}
}

pub(super) fn access() -> Access {

	let Status = AppCapability::Create(&HSTRING::from("graphicsCaptureWithoutBorder")).and_then(|C| C.CheckAccess());
	match Status {
		Ok(AppCapabilityAccessStatus::Allowed) => Access::Allowed,
		Ok(S) => {
			let Name = match S {
				AppCapabilityAccessStatus::DeniedBySystem => "denied by the system",
				AppCapabilityAccessStatus::NotDeclaredByApp => "not declared by the app",
				AppCapabilityAccessStatus::DeniedByUser => "denied by the user",
				AppCapabilityAccessStatus::UserPromptRequired => "waiting for the user's consent",
				_ => "not allowed",
			};
			Access::Not(format!("capturing without the screenshot border is {Name}"))
		}
		Err(E) => Access::Unreadable(format!("the screenshot border permission cannot be read: {E}")),
	}

}

pub(super) fn pick_backend<T>(Access: Access, Probe: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
	match Access {
		Access::Allowed => Probe(),
		Access::Not(Why) | Access::Unreadable(Why) => Err(Why),
	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WinProbe {
	Gone,
	Hidden,
	Visible,
}

pub(super) fn is_window(H: isize) -> bool {
	unsafe { IsWindow(Some(HWND(H as *mut c_void))).as_bool() }
}

pub(super) fn probe_window(H: isize) -> WinProbe {
	unsafe {
		let W = HWND(H as *mut c_void);
		let mut Pid = 0u32;
		if !IsWindow(Some(W)).as_bool() || GetWindowThreadProcessId(W, Some(&mut Pid)) == 0 || Pid != GetCurrentProcessId() {
			WinProbe::Gone
		} else if IsWindowVisible(W).as_bool() && !IsIconic(W).as_bool() {
			WinProbe::Visible
		} else {
			WinProbe::Hidden
		}
	}
}

#[derive(Default)]
pub(super) struct Exclusion {
	attached: BTreeSet<isize>,
	extras: BTreeSet<isize>,
	foreign: BTreeSet<isize>,
	menus: BTreeSet<isize>,
	shown: BTreeSet<isize>,
	version: u64,
	gone: BTreeSet<isize>,
	gone_looked: Option<Instant>,
}

const GONE_LOOK_EVERY: Duration = Duration::from_secs(1);

impl Exclusion {
	fn listed(&self, H: isize) -> bool {
		self.attached.contains(&H) || self.extras.contains(&H)
	}

	fn bump(&mut self) {

		self.version += 1;
		self.gone.clear();
		self.gone_looked = None;

	}

	fn lazy_removal(&mut self, H: isize, Now: Instant) {
		if !self.listed(H) {
			self.gone.insert(H);
			self.gone_looked.get_or_insert(Now);
		}
	}

	pub(super) fn attach(&mut self, H: isize) {
		if self.attached.insert(H) {
			self.bump();
		}
	}

	pub(super) fn detach(&mut self, H: isize) {
		if self.attached.remove(&H) {
			if !self.listed(H) {
				self.shown.remove(&H);
			}
			self.bump();
		}
	}

	pub(super) fn set_extras(&mut self, Extras: BTreeSet<isize>) {
		self.set_extras_at(Extras, Instant::now());
	}

	fn set_extras_at(&mut self, Extras: BTreeSet<isize>, Now: Instant) {

		if self.extras == Extras {
			return;
		}
		let OnlyRemovals = Extras.is_subset(&self.extras);
		let Removed: Vec<isize> = self.extras.difference(&Extras).copied().collect();
		self.extras = Extras;
		let Keep: BTreeSet<isize> = self.shown.iter().copied().filter(|H| self.listed(*H)).collect();
		self.shown = Keep;
		if OnlyRemovals {
			for H in Removed {
				self.lazy_removal(H, Now);
			}
		} else {
			self.bump();
		}

	}

	pub(super) fn set_visible(&mut self, H: isize, Visible: bool) {

		if !self.listed(H) {
			return;
		}
		if Visible {
			if self.shown.insert(H) {
				self.bump();
			}
		} else {
			self.shown.remove(&H);
		}

	}

	pub(super) fn poll_extras(&mut self, Probe: impl FnMut(isize) -> WinProbe) {
		self.poll_extras_at(Probe, Instant::now());
	}

	fn poll_extras_at(&mut self, mut Probe: impl FnMut(isize) -> WinProbe, Now: Instant) {

		let Extras: Vec<isize> = self.extras.iter().copied().collect();
		for H in Extras {
			match Probe(H) {
				WinProbe::Gone => {
					self.extras.remove(&H);
					if !self.attached.contains(&H) {
						self.shown.remove(&H);
					}
					self.lazy_removal(H, Now);
				}
				WinProbe::Hidden if !self.attached.contains(&H) => self.set_visible(H, false),
				WinProbe::Visible if !self.attached.contains(&H) => self.set_visible(H, true),
				WinProbe::Hidden | WinProbe::Visible => {}
			}
		}

	}

	#[cfg(test)]
	pub(super) fn set_extras_at_for_test(&mut self, Extras: BTreeSet<isize>, Now: Instant) {
		self.set_extras_at(Extras, Now);
	}

	#[cfg(test)]
	pub(super) fn poll_extras_at_for_test(&mut self, Probe: impl FnMut(isize) -> WinProbe, Now: Instant) {
		self.poll_extras_at(Probe, Now);
	}

	pub(super) fn settle(&mut self, Now: Instant, mut is_window: impl FnMut(isize) -> bool) {

		if self.gone.is_empty() || self.gone_looked.is_some_and(|T| Now.duration_since(T) < GONE_LOOK_EVERY) {
			return;
		}
		self.gone_looked = Some(Now);
		if self.gone.iter().any(|&H| is_window(H)) {
			self.bump();
		}

	}

	pub(super) fn nudge(&mut self) {
		self.bump();
	}

	pub(super) fn extras(&self) -> &BTreeSet<isize> {
		&self.extras
	}

	pub(super) fn set_foreign(&mut self, Foreign: &BTreeSet<isize>) -> bool {

		if self.foreign == *Foreign {
			return false;
		}
		self.foreign = Foreign.clone();
		self.bump();
		true

	}

	pub(super) fn has_foreign(&self) -> bool {
		!self.foreign.is_empty()
	}

	pub(super) fn set_menus(&mut self, Menus: &BTreeSet<isize>) -> bool {

		if self.menus == *Menus {
			return false;
		}
		self.menus = Menus.clone();
		self.bump();
		true

	}

	pub(super) fn has_menus(&self) -> bool {
		!self.menus.is_empty()
	}

	pub(super) fn version(&self) -> u64 {
		self.version
	}

	#[cfg(test)]
	pub(super) fn list(&self) -> Vec<isize> {
		self.list_for(super::crossproc::With::All)
	}

	pub(super) fn list_for(&self, with: super::crossproc::With) -> Vec<isize> {

		use super::crossproc::With;
		let mut All: BTreeSet<isize> = self.attached.union(&self.extras).copied().collect();
		if with != With::None {
			All.extend(self.foreign.iter().copied());
		}
		if with == With::All {
			All.extend(self.menus.iter().copied());
		}
		All.into_iter().collect()

	}
}

pub(super) fn is_stale(FrameIteration: u64, LastSet: u64) -> bool {
	FrameIteration < LastSet
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SizeCheck {
	Fine,
	Recreate,
	Stale,
}

pub(super) fn size_check(Content: (i32, i32), Texture: (u32, u32), Mirror: (u32, u32), Item: impl FnOnce() -> (i32, i32)) -> SizeCheck {

	let Same = |A: (i32, i32), B: (u32, u32)| A.0 >= 0 && A.1 >= 0 && (A.0 as u32, A.1 as u32) == B;
	if Same(Content, Mirror) && Texture == Mirror {
		SizeCheck::Fine
	} else if !Same(Item(), Mirror) {
		SizeCheck::Recreate
	} else {
		SizeCheck::Stale
	}

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Power {
	Mains,
	Battery,
}

pub(super) fn read_power() -> Power {

	#[repr(C)]
	#[derive(Default)]
	struct SystemPowerStatus {
		ac_line_status: u8,
		battery_flag: u8,
		battery_life_percent: u8,
		system_status_flag: u8,
		battery_life_time: u32,
		battery_full_life_time: u32,
	}
	#[link(name = "kernel32")]
	unsafe extern "system" {
		fn GetSystemPowerStatus(Status: *mut SystemPowerStatus) -> i32;
	}
	let mut St = SystemPowerStatus::default();
	if unsafe { GetSystemPowerStatus(&mut St) } == 0 {
		return Power::Mains;
	}
	if St.ac_line_status == 0 || St.system_status_flag & 1 != 0 { Power::Battery } else { Power::Mains }

}

pub(super) const FRAMES_PER_SECOND: f64 = 60.0;
pub(super) const FRAMES_PER_SECOND_ON_BATTERY: f64 = 30.0;

pub(super) fn min_interval_ticks(Hz: u32, Power: Power) -> i64 {

	let PeriodMs = if Hz > 1 { 1000.0 / Hz as f64 } else { 16.0 };
	let WantMs = 1000.0 / if Power == Power::Battery { FRAMES_PER_SECOND_ON_BATTERY } else { FRAMES_PER_SECOND };
	(PeriodMs.max(WantMs).max(4.0) * 10_000.0) as i64

}

pub(super) fn interval_for(Hz: u32, Power: Power) -> i64 {
	interval_for_pace(Hz, Power, Pace::Full)
}

pub(super) fn interval_for_pace(Hz: u32, Power: Power, Pace: Pace) -> i64 {
	super::rest::interval_ticks(interval_for_full(Hz, Power), Pace, super::rest::behind_fps())
}

fn interval_for_full(Hz: u32, Power: Power) -> i64 {

	static OVERRIDE: std::sync::OnceLock<Option<f64>> = std::sync::OnceLock::new();
	let Fps = *OVERRIDE.get_or_init(|| std::env::var("FOLDWICK_GLASS_MAX_FPS").ok().and_then(|V| V.trim().parse::<f64>().ok()).filter(|V| V.is_finite() && *V >= 0.0));
	match Fps {
		Some(0.0) => refresh_period_ticks(Hz),
		Some(F) => (refresh_period_ticks(Hz) as f64).max(1e7 / F) as i64,
		None => min_interval_ticks(Hz, Power),
	}

}

pub(super) fn refresh_period_ticks(Hz: u32) -> i64 {

	let Ms = if Hz > 1 { 1000.0 / Hz as f64 } else { 16.0 };
	(Ms.max(4.0) * 10_000.0) as i64

}

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

const PENDING_MAX: Duration = Duration::from_millis(500);

struct Live {
	item: GraphicsCaptureItem,
	pool: Direct3D11CaptureFramePool,
	session: GraphicsCaptureSession,
	disp: IDisplayGraphicsCaptureSession,
	arrived: Option<i64>,
	closed_ev: Option<i64>,
}

impl Drop for Live {
	fn drop(&mut self) {

		if let Some(T) = self.arrived.take() {
			let _ = self.pool.RemoveFrameArrived(T);
		}
		if let Some(T) = self.closed_ev.take() {
			let _ = self.item.RemoveClosed(T);
		}
		let _ = self.session.Close();
		let _ = self.pool.Close();

	}
}

pub(super) struct SessionMonitor {
	pub rect: RECT,
	pub mirror: Option<Source>,
	pub has_image: bool,
	hmon: isize,
	live: Live,
	winrt: IDirect3DDevice,
	wake: Receiver<()>,
	closed: Arc<AtomicBool>,
	dirty_ok: bool,
	hz: u32,
	interval: i64,
	interval_failed: bool,
	pace: Pace,
	arrived: Arc<AtomicU64>,
	sent: Option<u64>,
	foreign_refused: super::crossproc::Refused,
	last_set: u64,
	last_iter: Option<u64>,
	mismatched: u32,
	pending: Option<Instant>,
	pub last_set_time: Duration,
}

struct Taken {
	frame: bool,
	image: bool,
	dirty: Dirty,
}

fn hmonitor(H: isize) -> HMONITOR {
	HMONITOR(H as *mut c_void)
}

fn winrt_device(G: &Gpu) -> R<IDirect3DDevice> {

	let Dxgi: IDXGIDevice = G.dev.cast()?;
	unsafe { CreateDirect3D11DeviceFromDXGIDevice(&Dxgi)?.cast() }

}

unsafe fn monitor_rect(Hmon: isize) -> Option<RECT> {

	let mut Mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
	GetMonitorInfoW(hmonitor(Hmon), &mut Mi).as_bool().then_some(Mi.rcMonitor)

}

unsafe fn monitor_info(Hmon: isize) -> Option<(RECT, u32)> {

	let mut Mi = MONITORINFOEXW::default();
	Mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
	if !GetMonitorInfoW(hmonitor(Hmon), &mut Mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
		return None;
	}
	let mut Dm = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
	let Hz = if EnumDisplaySettingsW(PCWSTR(Mi.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut Dm).as_bool() { Dm.dmDisplayFrequency } else { 0 };
	Some((Mi.monitorInfo.rcMonitor, Hz))

}

fn iteration_of(Frame: &Direct3D11CaptureFrame) -> Option<u64> {

	let F3 = Frame.cast::<IDirect3D11CaptureFrame3>().ok()?;
	let mut N = 0u64;
	unsafe { F3.ConfigurationIteration(&mut N) }.ok().ok()?;
	Some(N)

}

fn dirty_of(Frame: &Direct3D11CaptureFrame) -> Dirty {

	let Ok(V) = Frame.DirtyRegions() else { return Dirty::All };
	let Ok(N) = V.Size() else { return Dirty::All };
	if N > 64 {
		return Dirty::All;
	}
	let mut Rects = Vec::with_capacity(N as usize);
	for I in 0..N {
		match V.GetAt(I) {
			Ok(R) => Rects.push(RECT { left: R.X, top: R.Y, right: R.X.saturating_add(R.Width), bottom: R.Y.saturating_add(R.Height) }),
			Err(_) => return Dirty::All,
		}
	}
	Dirty::Rects(Rects)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WaitEnd {
	Command,
	Other,
}

pub(super) fn wait_end(Wake: &Receiver<()>, Also: &[Receiver<()>], Cmds: Option<&Receiver<Cmd>>, Wait: Duration) -> WaitEnd {

	let mut Sel = Select::new();
	Sel.recv(Wake);
	for R in Also.iter().filter(|R| !R.same_channel(Wake)) {
		Sel.recv(R);
	}
	let CmdIx = Cmds.map(|C| Sel.recv(C));
	match (Sel.ready_timeout(Wait), Cmds) {
		(Ok(I), Some(C)) if Some(I) == CmdIx => {
			if !C.is_empty() {
				return WaitEnd::Command;
			}
			let _ = Wake.recv_timeout(Wait);
			WaitEnd::Other
		}
		_ => WaitEnd::Other,
	}

}

impl SessionMonitor {
	pub(super) fn wake(&self) -> &Receiver<()> {
		&self.wake
	}

	pub(super) unsafe fn open(G: &Gpu, Hmon: isize, Power: Power) -> Result<SessionMonitor, String> {
		SessionMonitor::open_with(G, Hmon, Power, 2i32)
	}

	pub(super) unsafe fn open_with(G: &Gpu, Hmon: isize, Power: Power, Buffers: i32) -> Result<SessionMonitor, String> {

		let (Rect, Hz) = monitor_info(Hmon).ok_or("the monitor is gone")?;
		let Step = |What: &str| {
			let What = What.to_string();
			move |E: windows::core::Error| format!("{What}: {E}")
		};
		if let Ok(Mt) = G.ctx.cast::<ID3D11Multithread>() {
			let _ = Mt.SetMultithreadProtected(true);
		}
		let Winrt = winrt_device(G).map_err(Step("the WinRT view of the device"))?;
		let Interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().map_err(Step("the capture item factory"))?;
		let Item: GraphicsCaptureItem = Interop.CreateForMonitor(hmonitor(Hmon)).map_err(Step("capture item for the monitor"))?;
		let Size = Item.Size().map_err(Step("the capture item's size"))?;
		if Size.Width <= 0 || Size.Height <= 0 {
			return Err("the capture item has no size".into());
		}
		let Pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&Winrt, FORMAT, Buffers, Size).map_err(Step("the frame pool"))?;
		let Session = match Pool.CreateCaptureSession(&Item) {
			Ok(S) => S,
			Err(E) => {
				let _ = Pool.Close();
				return Err(format!("the capture session: {E}"));
			}
		};
		let Disp = match Session.cast::<IDisplayGraphicsCaptureSession>() {
			Ok(D) => D,
			Err(E) => {
				let _ = Session.Close();
				let _ = Pool.Close();
				return Err(format!("the capture session has no window exclusion list (it needs Windows 11 24H2): {E}"));
			}
		};
		let mut Live = Live { item: Item, pool: Pool, session: Session, disp: Disp, arrived: None, closed_ev: None };

		Live.session.SetIsBorderRequired(false).map_err(Step("switching the capture border off"))?;
		Live.session.SetIsCursorCaptureEnabled(false).map_err(Step("switching the cursor capture off"))?;
		if Live.session.IsBorderRequired().unwrap_or(true) || Live.session.IsCursorCaptureEnabled().unwrap_or(true) {
			return Err("the capture border or the cursor capture could not be switched off".into());
		}
		let DirtyOk = Live.session.SetDirtyRegionMode(GraphicsCaptureDirtyRegionMode::ReportOnly).is_ok();
		let Interval = interval_for(Hz, Power);
		let IntervalFailed = Live.session.SetMinUpdateInterval(TimeSpan { Duration: Interval }).is_err();
		if IntervalFailed {
			log::info!("glass: the capture session does not take a minimum update interval (it needs Windows 11 22H2); it delivers at the display's rate");
		}

		let (Tx, Wake) = bounded::<()>(1);
		let Tx2 = Tx.clone();
		let Arrived = Arc::new(AtomicU64::new(0));
		let Arrived2 = Arrived.clone();
		Live.arrived = Some(
			Live.pool
				.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
					Arrived2.fetch_add(1, Ordering::Relaxed);
					let _ = Tx.try_send(());
					Ok(())
				}))
				.map_err(Step("the frame handler"))?,
		);
		let Closed = Arc::new(AtomicBool::new(false));
		let Closed2 = Closed.clone();
		Live.closed_ev = Some(
			Live.item
				.Closed(&TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
					Closed2.store(true, Ordering::Release);
					let _ = Tx2.try_send(());
					Ok(())
				}))
				.map_err(Step("the close handler"))?,
		);
		let Mirror = Source::new(G, Size.Width as u32, Size.Height as u32, None).map_err(Step("the mirror texture"))?;
		Live.session.StartCapture().map_err(Step("starting the capture"))?;
		Ok(SessionMonitor {
			rect: Rect,
			mirror: Some(Mirror),
			has_image: false,
			hmon: Hmon,
			live: Live,
			winrt: Winrt,
			wake: Wake,
			closed: Closed,
			dirty_ok: DirtyOk,
			hz: Hz,
			interval: Interval,
			interval_failed: IntervalFailed,
			pace: Pace::Full,
			arrived: Arrived,
			sent: None,
			foreign_refused: Default::default(),
			last_set: 0,
			last_iter: None,
			mismatched: 0,
			pending: None,
			last_set_time: Duration::ZERO,
		})

	}

	fn backend(Why: impl Into<String>) -> MonError {
		MonError::Backend(Why.into())
	}

	unsafe fn sync_exclusion(&mut self, Ex: &Exclusion) -> Result<(), MonError> {

		if self.sent == Some(Ex.version()) {
			return Ok(());
		}
		let Live = &self.live;
		let T = std::time::Instant::now();
		let (N, Count) = super::crossproc::send_list(&mut self.foreign_refused, Ex.has_foreign(), Ex.has_menus(), |with| {
			let Ids: Vec<WindowId> = Ex.list_for(with).into_iter().map(|H| WindowId { Value: H as usize as u64 }).collect();
			let Count = Ids.len();
			let It: IIterable<WindowId> = Ids.into();
			let mut N = 0u64;
			Live.disp.SetWindowExclusionList(It.as_raw(), &mut N).ok().map(|()| (N, Count)).map_err(|E| Self::backend(format!("SetWindowExclusionList: {E}")))
		})?;
		self.last_set_time = T.elapsed();
		log::debug!("glass: exclusion list of {Count} windows sent, iteration {N}, {:?}", self.last_set_time);
		self.last_set = N;
		self.sent = Some(Ex.version());
		self.pending = Some(Instant::now());
		Ok(())

	}

	unsafe fn refresh_rect(&mut self) {
		if let Some(R) = monitor_rect(self.hmon) {
			self.rect = R;
		}
	}

	pub(super) fn ready(&self) -> bool {
		self.has_image && self.pending.is_none_or(|T| T.elapsed() > PENDING_MAX)
	}

	pub(super) unsafe fn pump(
		&mut self,
		G: &Gpu,
		TimeoutMs: u32,
		Ex: &Exclusion,
		Cmds: Option<&Receiver<Cmd>>,
		Also: &[Receiver<()>],
	) -> Result<Pumped, MonError> {

		let none = || Pumped::Waited { frame: false, image: false, dirty: Dirty::none() };
		let CommandWaiting = || Cmds.is_some_and(|C| !C.is_empty());
		self.check_open()?;
		if CommandWaiting() {
			return Ok(none());
		}
		self.refresh_rect();
		self.sync_exclusion(Ex)?;
		while self.wake.try_recv().is_ok() {}
		let mut Got = self.take(G)?;
		if !Got.frame && TimeoutMs > 0 {
			if wait_end(&self.wake, Also, Cmds, Duration::from_millis(TimeoutMs as u64)) == WaitEnd::Command {
				return Ok(none());
			}
			self.check_open()?;
			if CommandWaiting() {
				return Ok(none());
			}
			Got = self.take(G)?;
		}
		Ok(Pumped::Waited { frame: Got.frame, image: Got.image, dirty: Got.dirty })

	}

	fn check_open(&self) -> Result<(), MonError> {

		if self.closed.load(Ordering::Acquire) {
			return Err(Self::backend("the capture item of the monitor was closed"));
		}
		Ok(())

	}

	unsafe fn take(&mut self, G: &Gpu) -> Result<Taken, MonError> {

		let mut Newest: Option<Direct3D11CaptureFrame> = None;
		let mut Dirty = Dirty::none();
		let mut Queued = 0usize;
		let DropFrame = |F: Option<Direct3D11CaptureFrame>| {
			if let Some(F) = F {
				let _ = F.Close();
			}
		};
		loop {
			let F = match self.live.pool.TryGetNextFrame() {
				Ok(F) => F,
				Err(E) if E.code().is_ok() => break,
				Err(E) => {
					DropFrame(Newest.take());
					return Err(if is_device_lost(&E) {
						MonError::Device(format!("device lost while taking a frame: {E}"))
					} else {
						Self::backend(format!("taking a frame: {E}"))
					});
				}
			};
			Queued += 1;
			let Some(It) = iteration_of(&F) else {
				let _ = F.Close();
				DropFrame(Newest.take());
				return Err(Self::backend("a frame has no configuration iteration (the exclusion list cannot be told apart)"));
			};
			Dirty.merge(if self.dirty_ok { dirty_of(&F) } else { Dirty::All });
			if is_stale(It, self.last_set) {
				let _ = F.Close();
				continue;
			}
			if self.last_iter != Some(It) {
				self.last_iter = Some(It);
				Dirty.merge(Dirty::All);
			}
			DropFrame(Newest.replace(F));
		}
		if Queued >= 2i32 as usize {
			Dirty.merge(Dirty::All);
		}
		let Some(Frame) = Newest else { return Ok(Taken { frame: false, image: false, dirty: Dirty::none() }) };
		let Was = self.has_image;
		let Image = self.copy_frame(G, &Frame);
		let _ = Frame.Close();
		let Image = Image?;
		if Image {
			if !Was {
				Dirty = Dirty::All;
			}
			Dirty = Dirty.or_all_if_empty();
		}
		Ok(Taken { frame: true, image: Image, dirty: if Image { Dirty } else { Dirty::none() } })

	}

	unsafe fn copy_frame(&mut self, G: &Gpu, Frame: &Direct3D11CaptureFrame) -> Result<bool, MonError> {

		let Lost = |What: &str, E: windows::core::Error| {
			if is_device_lost(&E) { MonError::Device(format!("{What}: {E}")) } else { Self::backend(format!("{What}: {E}")) }
		};
		let Surface = Frame.Surface().map_err(|E| Lost("a frame's surface", E))?;
		let Tex = Surface
			.cast::<IDirect3DDxgiInterfaceAccess>()
			.and_then(|A| A.GetInterface::<ID3D11Texture2D>())
			.map_err(|E| Lost("a frame's GPU texture", E))?;
		let mut Td = D3D11_TEXTURE2D_DESC::default();
		Tex.GetDesc(&mut Td);
		let Some(M) = self.mirror.as_ref() else { return Err(MonError::Monitor("no mirror of the monitor".into())) };
		if Td.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
			return Err(Self::backend(format!("the captured frame is {:?}, not B8G8R8A8", Td.Format)));
		}
		let Content = Frame.ContentSize().map(|S| (S.Width, S.Height)).unwrap_or((M.w as i32, M.h as i32));
		let Item = &self.live.item;
		let ItemSize = || Item.Size().map(|S| (S.Width, S.Height)).unwrap_or((0, 0));
		match size_check(Content, (Td.Width, Td.Height), (M.w, M.h), ItemSize) {
			SizeCheck::Fine => {}
			SizeCheck::Recreate => {
				self.resize(G)?;
				return Ok(false);
			}
			SizeCheck::Stale => {
				self.mismatched += 1;
				if self.mismatched > 120u32 {
					return Err(Self::backend("frames keep arriving in another size than the capture item"));
				}
				return Ok(false);
			}
		}
		G.ctx.CopyResource(&M.tex, &Tex);
		self.has_image = true;
		self.mismatched = 0;
		self.pending = None;
		Ok(true)

	}

	unsafe fn resize(&mut self, G: &Gpu) -> Result<(), MonError> {

		let Size = self.live.item.Size().map_err(|E| Self::backend(format!("the capture item's size: {E}")))?;
		if Size.Width <= 0 || Size.Height <= 0 {
			return Err(Self::backend("the capture item has no size"));
		}
		log::info!("glass: the monitor is now {}x{} px, the capture is made anew", Size.Width, Size.Height);
		self.live.pool.Recreate(&self.winrt, FORMAT, 2i32, Size).map_err(|E| Self::backend(format!("recreating the frame pool: {E}")))?;
		match Source::new(G, Size.Width as u32, Size.Height as u32, None) {
			Ok(S) => self.mirror = Some(S),
			Err(E) if is_device_lost(&E) => return Err(MonError::Device(format!("device lost: {E}"))),
			Err(E) => return Err(MonError::Monitor(format!("the mirror texture of {}x{} px could not be made: {E}", Size.Width, Size.Height))),
		}
		self.has_image = false;
		self.mismatched = 0;
		Ok(())

	}

	pub(super) fn resume(&mut self) {

		self.sent = None;
		self.pending = Some(Instant::now());

	}

	pub(super) fn arrived(&self) -> u64 {
		self.arrived.load(Ordering::Relaxed)
	}

	pub(super) unsafe fn retune(&mut self, Power: Power) -> bool {

		if let Some((_, Hz)) = monitor_info(self.hmon) {
			self.hz = Hz;
		}
		let Want = interval_for_pace(self.hz, Power, self.pace);
		if Want == self.interval {
			return false;
		}
		match self.live.session.SetMinUpdateInterval(TimeSpan { Duration: Want }) {
			Ok(()) => {
				log::debug!("glass: capture interval {:.1} ms -> {:.1} ms ({Power:?}, display {} Hz)", self.interval as f64 / 1e4, Want as f64 / 1e4, self.hz);
				self.interval = Want;
				true
			}
			Err(E) => {
				if !self.interval_failed {
					self.interval_failed = true;
					log::info!("glass: the capture interval cannot be changed on a running session: {E}");
				}
				false
			}
		}

	}

	pub(super) unsafe fn set_pace(&mut self, Pace: Pace, Power: Power) -> bool {

		if Pace == self.pace {
			return false;
		}
		self.pace = Pace;
		self.retune(Power);
		true

	}

	pub(super) fn set_interval_ticks(&mut self, Ticks: i64) {
		if self.live.session.SetMinUpdateInterval(TimeSpan { Duration: Ticks }).is_ok() {
			self.interval = Ticks;
		}
	}

	pub(super) fn hz(&self) -> u32 {
		self.hz
	}

	pub(super) fn reported_interval(&self) -> Option<i64> {
		self.live.session.MinUpdateInterval().ok().map(|T| T.Duration)
	}

	pub(super) unsafe fn reported_list(&self) -> Option<Vec<u64>> {

		let mut Raw: *mut c_void = std::ptr::null_mut();
		self.live.disp.GetWindowExclusionList(&mut Raw).ok().ok()?;
		if Raw.is_null() {
			return None;
		}
		let Insp = IInspectable::from_raw(Raw);
		let V = Insp.cast::<windows_collections::IVectorView<WindowId>>().ok()?;
		Some(V.into_iter().map(|W| W.Value).collect())

	}
}

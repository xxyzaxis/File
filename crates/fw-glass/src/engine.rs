use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use windows::Win32::Foundation::{HANDLE, HWND, LUID, POINT, RECT};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::Dwm::{
	DWM_WINDOW_CORNER_PREFERENCE, DWMWA_CLOAKED, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DWMWCP_DONOTROUND, DWMWCP_ROUNDSMALL, DwmFlush, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
	CreateDXGIFactory1, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
	DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIDevice3, IDXGIFactory2, IDXGISwapChain1,
};
use windows::Win32::Graphics::Gdi::{ClientToScreen, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::StationsAndDesktops::{
	CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
	GA_ROOTOWNER, GetAncestor, GetClientRect, GetCursorPos, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, IsZoomed, WindowFromPoint,
};
use windows::core::{BOOL, Interface};

use super::capture::{Dirty, MonError, Monitor, Pumped, is_device_lost, locate};
use super::cover;
use super::crossproc::{self, Foreign};
use super::geom::Rc;
use super::gpu::{self, Geometry, Gpu, LensList, Look, Region, Renderer, glass_pass, region_pad, reuse};
use super::lens::LensSet;
use super::rest::{self, Care};
use super::retry::SessionRetry;
use super::reveal::AffinityReveal;
use super::watch;
use super::wgc::{self, Access, Exclusion, Power};
use super::{CaptureMode, Cmd, GlassOptions, GlassState, Shadow, set_mode};

const IDLE_WAIT: Duration = Duration::from_millis(250);

const QUIET_WAIT_MS: u32 = 50;
const QUIET_AFTER: Duration = Duration::from_secs(1);

const SHAPE_ACTIVE: Duration = Duration::from_millis(120);

const INSTANT_FLUSH: Duration = Duration::from_micros(500);

const SESSION_GRACE: Duration = Duration::from_secs(5);
const COVER_EVERY: Duration = Duration::from_millis(500);
const COVER_POLL: Duration = Duration::from_millis(100);
const FROZEN_NET: Duration = Duration::from_millis(1000);
const REOPEN_PAUSES: [Duration; 3] = [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(5)];
const POWER_CHECK_EVERY: Duration = Duration::from_secs(5);
const STATS_EVERY: Duration = Duration::from_secs(5);
const DEVICE_CHECK_EVERY: Duration = Duration::from_secs(1);
const ACCESS_CHECK_EVERY: Duration = Duration::from_secs(10);
const INPUT_DESKTOP_CHECK_EVERY: Duration = Duration::from_millis(250);

fn desktop_name_ready(Name: &str) -> bool {
	Name.trim_matches('\0').eq_ignore_ascii_case("Default")
}

fn input_desktop_ready() -> bool {
	unsafe {
		let Ok(Desk) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) else { return false };
		let mut Name = [0u16; 64];
		let mut Needed = 0u32;
		let Read = GetUserObjectInformationW(HANDLE(Desk.0), UOI_NAME, Some(Name.as_mut_ptr() as *mut _), (Name.len() * 2) as u32, Some(&mut Needed));
		let _ = CloseDesktop(Desk);
		if Read.is_err() {
			return false;
		}
		let Units = (Needed as usize / 2).min(Name.len());
		desktop_name_ready(&String::from_utf16_lossy(&Name[..Units]))
	}
}

fn idle_wait(Covered: bool, Frozen: bool, Events: bool) -> Duration {
	if Covered || (Frozen && !Events) {
		COVER_POLL
	} else if Frozen {
		FROZEN_NET
	} else {
		IDLE_WAIT
	}
}

fn quiet_wait_ms(Mode: CaptureMode, LensHeld: bool) -> u32 {
	if LensHeld && Mode != CaptureMode::Session { 16u32 } else { QUIET_WAIT_MS }
}

fn hwnd_of(H: isize) -> HWND {
	HWND(H as *mut c_void)
}

enum Fail {
	Window(String),
	Device(String),
}

fn ctx(What: &str, E: windows::core::Error) -> Fail {
	if is_device_lost(&E) { Fail::Device(format!("{What}: {E}")) } else { Fail::Window(format!("{What}: {E}")) }
}

struct Gfx {
	r: Renderer,
	factory: IDXGIFactory2,
	dcomp: IDCompositionDevice,
	luid: LUID,
}

impl Gfx {
	unsafe fn new(Hmon: isize) -> Result<Gfx, String> {

		let L = locate(Hmon).map_err(|E| format!("the window's monitor is not among the DXGI outputs: {E}"))?;
		let Luid = L.adapter.GetDesc1().map_err(|E| format!("adapter description: {E}"))?.AdapterLuid;
		let gpu = Gpu::on_adapter(&L.adapter).map_err(|E| format!("cannot create the D3D11 device: {E}"))?;
		let R = Renderer::new(gpu, false)?;
		let DxgiDev: IDXGIDevice = R.g.dev.cast().map_err(|E| format!("IDXGIDevice: {E}"))?;
		let Dcomp: IDCompositionDevice = DCompositionCreateDevice(&DxgiDev).map_err(|E| format!("cannot create the DirectComposition device: {E}"))?;
		let Factory: IDXGIFactory2 = CreateDXGIFactory1().map_err(|E| format!("cannot create the DXGI factory: {E}"))?;
		Ok(Gfx { r: R, factory: Factory, dcomp: Dcomp, luid: Luid })

	}

	unsafe fn trim(&self) {

		self.r.unbind();
		self.r.g.ctx.ClearState();
		self.r.g.ctx.Flush();
		if let Ok(D) = self.r.g.dev.cast::<IDXGIDevice3>() {
			D.Trim();
		}

	}
}

fn root_owner(Hwnd: isize) -> isize {
	unsafe { GetAncestor(hwnd_of(Hwnd), GA_ROOTOWNER).0 as isize }
}

fn ours(Hwnd: isize) -> bool {

	let mut Pid = 0u32;
	unsafe { GetWindowThreadProcessId(hwnd_of(Hwnd), Some(&mut Pid)) };
	Pid != 0 && Pid == std::process::id()

}

fn front_root(Fg: isize, FgRoot: isize, Side: bool, Before: isize) -> isize {
	if Fg == 0 {
		0
	} else if Side {
		Before
	} else {
		FgRoot
	}
}

fn root_at_pointer() -> isize {
	unsafe {
		let mut P = POINT::default();
		if GetCursorPos(&mut P).is_err() {
			return 0;
		}
		let H = WindowFromPoint(P);
		if H.0.is_null() { 0 } else { GetAncestor(H, GA_ROOTOWNER).0 as isize }
	}
}

struct Target {
	sc: IDXGISwapChain1,
	_visual: IDCompositionVisual,
	target: IDCompositionTarget,
	w: u32,
	h: u32,
}

impl Target {
	unsafe fn new(Gfx: &Gfx, Hwnd: isize, W: u32, H: u32) -> Result<Target, Fail> {

		let Desc = DXGI_SWAP_CHAIN_DESC1 {
			Width: W,
			Height: H,
			Format: DXGI_FORMAT_B8G8R8A8_UNORM,
			Stereo: BOOL(0),
			SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
			BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
			BufferCount: 2,
			Scaling: DXGI_SCALING_STRETCH,
			SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
			AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
			Flags: 0,
		};
		let Sc = Gfx.factory.CreateSwapChainForComposition(&Gfx.r.g.dev, &Desc, None).map_err(|E| ctx("creating the swap chain", E))?;
		let Visual = Gfx.dcomp.CreateVisual().map_err(|E| ctx("creating the visual", E))?;
		Visual.SetContent(&Sc).map_err(|E| ctx("putting the swap chain into the visual", E))?;
		let Target = Gfx.dcomp.CreateTargetForHwnd(hwnd_of(Hwnd), false).map_err(|E| ctx("creating the composition target", E))?;
		Target.SetRoot(&Visual).map_err(|E| ctx("setting the root visual", E))?;
		Gfx.dcomp.Commit().map_err(|E| ctx("committing the composition", E))?;
		let T = Target { sc: Sc, _visual: Visual, target: Target, w: W, h: H };
		for _ in 0..2 {
			T.clear_and_present(Gfx)?;
		}
		Ok(T)

	}

	unsafe fn clear_and_present(&self, Gfx: &Gfx) -> Result<(), Fail> {

		let Back: ID3D11Texture2D = self.sc.GetBuffer(0).map_err(|E| ctx("swap chain buffer", E))?;
		let mut Rtv = None;
		Gfx.r.g.dev.CreateRenderTargetView(&Back, None, Some(&mut Rtv)).map_err(|E| ctx("render target view", E))?;
		if let Some(Rtv) = Rtv {
			Gfx.r.g.ctx.ClearRenderTargetView(&Rtv, &[0.0; 4]);
		}
		self.sc.Present(0, DXGI_PRESENT(0)).ok().map_err(|E| ctx("Present", E))

	}

	unsafe fn resize(&mut self, Gfx: &Gfx, W: u32, H: u32) -> Result<(), Fail> {

		Gfx.r.g.ctx.ClearState();
		Gfx.r.g.ctx.Flush();
		self.sc.ResizeBuffers(0, W, H, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)).map_err(|E| ctx("resizing the swap chain", E))?;
		self.w = W;
		self.h = H;
		Ok(())

	}

	unsafe fn remove(&self, Gfx: &Gfx) {

		let _ = self.target.SetRoot(None::<&IDCompositionVisual>);
		let _ = Gfx.dcomp.Commit();

	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct WinGeo {
	x: i32,
	y: i32,
	w: u32,
	h: u32,
	dpi: u32,
	square: bool,
	maximized: bool,
	round: f32,
	hmon: isize,
	also: [isize; 2],
}

impl WinGeo {
	fn window_look(&self, mut Params: super::LookParams, FlatEdges: bool) -> super::LookParams {

		if self.maximized && FlatEdges {
			Params.refraction = 0.0;
		}
		Params

	}

	fn scale(&self) -> f32 {
		self.dpi as f32 / 96.0
	}

	fn on(&self, Hmon: isize) -> bool {
		self.hmon == Hmon || (Hmon != 0 && self.also.contains(&Hmon))
	}

	fn monitors(&self) -> impl Iterator<Item = isize> + '_ {
		std::iter::once(self.hmon).chain(self.also.iter().copied().filter(|&M| M != 0))
	}
	fn radius_px(&self) -> f32 {
		if self.square { 0.0 } else { self.round * self.scale() }
	}
}

enum Seen {
	Gone,
	Hidden,
	Shown(WinGeo),
}

#[derive(Clone, Copy, Debug)]
struct DwmFacts {
	at: Instant,
	cloaked: bool,
	round: f32,
}

const DWM_ASK_EVERY: Duration = Duration::from_millis(250);

fn counts_as_cloaked(Value: u32, Opening: bool) -> bool {
	if Opening { Value & !1u32 != 0 } else { Value != 0 }
}

unsafe fn ask_dwm(H: HWND, Now: Instant) -> DwmFacts {

	let mut Cloaked = 0u32;
	let Asked = DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut c_void, size_of::<u32>() as u32).is_ok();
	let Cloaked = Asked && counts_as_cloaked(Cloaked, super::is_opening(H.0 as isize));
	let mut Pref = DWMWCP_DEFAULT;
	let Round = if DwmGetWindowAttribute(H, DWMWA_WINDOW_CORNER_PREFERENCE, &mut Pref as *mut _ as *mut c_void, size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32).is_err() || Pref == DWMWCP_DONOTROUND {
		0.0
	} else if Pref == DWMWCP_ROUNDSMALL {
		4.0f32
	} else {
		8.0f32
	};
	DwmFacts { at: Now, cloaked: Cloaked, round: Round }

}

unsafe fn measure(Hwnd: isize, Dwm: &mut BTreeMap<isize, DwmFacts>, Now: Instant) -> Seen {

	let H = hwnd_of(Hwnd);
	if !IsWindow(Some(H)).as_bool() {
		Dwm.remove(&Hwnd);
		return Seen::Gone;
	}
	if !IsWindowVisible(H).as_bool() || IsIconic(H).as_bool() {
		return Seen::Hidden;
	}
	let Facts = match Dwm.get(&Hwnd) {
		Some(F) if Now.saturating_duration_since(F.at) < DWM_ASK_EVERY => *F,
		_ => {
			let F = ask_dwm(H, Now);
			Dwm.insert(Hwnd, F);
			F
		}
	};
	if Facts.cloaked {
		return Seen::Hidden;
	}
	let mut Rc = RECT::default();
	let mut Origin = POINT { x: 0, y: 0 };
	if GetClientRect(H, &mut Rc).is_err() || !ClientToScreen(H, &mut Origin).as_bool() {
		return Seen::Hidden;
	}
	let (W, Ht) = ((Rc.right - Rc.left).max(0) as u32, (Rc.bottom - Rc.top).max(0) as u32);
	if W == 0 || Ht == 0 {
		return Seen::Hidden;
	}
	let Dpi = match GetDpiForWindow(H) {
		0 => 96,
		D => D,
	};
	let Hmon = MonitorFromWindow(H, MONITOR_DEFAULTTONEAREST);
	let mut Mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
	let Covers = GetMonitorInfoW(Hmon, &mut Mi).as_bool()
		&& Origin.x <= Mi.rcMonitor.left
		&& Origin.y <= Mi.rcMonitor.top
		&& Origin.x + W as i32 >= Mi.rcMonitor.right
		&& Origin.y + Ht as i32 >= Mi.rcMonitor.bottom;
	let Also = monitors_also(RECT { left: Origin.x, top: Origin.y, right: Origin.x + W as i32, bottom: Origin.y + Ht as i32 }, Hmon.0 as isize);
	let Maximized = IsZoomed(H).as_bool();
	Seen::Shown(WinGeo { x: Origin.x, y: Origin.y, w: W, h: Ht, dpi: Dpi, square: Covers || Maximized, maximized: Maximized, round: Facts.round, hmon: Hmon.0 as isize, also: Also })

}

unsafe fn monitors_also(R: RECT, Main: isize) -> [isize; 2] {

	unsafe extern "system" fn each(M: HMONITOR, _: HDC, _: *mut RECT, Data: windows::Win32::Foundation::LPARAM) -> BOOL {

		let V = &mut *(Data.0 as *mut Vec<isize>);
		V.push(M.0 as isize);
		BOOL(1)

	}
	let mut Found: Vec<isize> = Vec::new();
	let _ = EnumDisplayMonitors(None, Some(&R), Some(each), windows::Win32::Foundation::LPARAM(&mut Found as *mut Vec<isize> as isize));
	let mut Out = [0isize; 2];
	for (Slot, M) in Out.iter_mut().zip(Found.into_iter().filter(|&M| M != Main)) {
		*Slot = M;
	}
	Out

}

#[derive(Clone, Copy, PartialEq)]
struct Presented {
	hash: u64,
	geo: Geometry,
	look: Look,
	lenses: LensList,
	effects: super::GlassEffects,
}

struct Stats {
	since: Instant,
	frames: u32,
	with_image: u32,
	presented: u32,
	skipped: u32,
	reused: u32,
	prep: Duration,
	glass: Duration,
}

impl Stats {
	fn new(Now: Instant) -> Stats {
		Stats { since: Now, frames: 0, with_image: 0, presented: 0, skipped: 0, reused: 0, prep: Duration::ZERO, glass: Duration::ZERO }
	}
}

#[derive(Default)]
struct Turns {
	since: Option<Instant>,
	turns: u32,
	commands: BTreeMap<&'static str, u32>,
	frames: u32,
	no_frame: u32,
	timeouts: u32,
	cycles: [u64; PHASES.len()],
}

const PHASES: [&str; 5] = ["look", "sync", "frames", "draw", "housekeeping"];

#[link(name = "kernel32")]
unsafe extern "system" {
	fn QueryThreadCycleTime(thread: *mut c_void, cycles: *mut u64) -> i32;
}

fn thread_cycles() -> u64 {

	let mut C = 0u64;
	unsafe {
		QueryThreadCycleTime(windows::Win32::System::Threading::GetCurrentThread().0, &mut C);
	}
	C

}

struct Lap {
	on: bool,
	last: u64,
}

impl Lap {
	fn start(On: bool) -> Lap {
		Lap { on: On, last: if On { thread_cycles() } else { 0 } }
	}

	fn mark(&mut self, Turns: &mut Turns, Phase: usize) {

		if !self.on {
			return;
		}
		let Now = thread_cycles();
		Turns.cycles[Phase] += Now.saturating_sub(self.last);
		self.last = Now;

	}
}

impl Turns {
	fn report(&mut self, Now: Instant) -> Option<String> {

		let Since = *self.since.get_or_insert(Now);
		let Secs = Now.saturating_duration_since(Since).as_secs_f64();
		if Secs < STATS_EVERY.as_secs_f64() {
			return None;
		}
		let Per = |N: u32| N as f64 / Secs;
		let Cmds: u32 = self.commands.values().sum();
		let Names: Vec<String> = self.commands.iter().map(|(K, V)| format!("{K} {:.1}", Per(*V))).collect();
		let Parts: Vec<String> = PHASES.iter().zip(self.cycles).map(|(Name, C)| format!("{Name} {:.1}", C as f64 / Secs / 1e6)).collect();
		let Line = format!(
			"glass engine thread: {:.0} turns/s, {:.1} commands/s ({}), {:.1} frame waits/s ended by a frame, {:.1} ended without one, {:.1} command waits/s ran out; million CPU cycles/s of this thread: {}",
			Per(self.turns),
			Per(Cmds),
			if Names.is_empty() { "none".to_string() } else { Names.join(", ") },
			Per(self.frames),
			Per(self.no_frame),
			Per(self.timeouts),
			Parts.join(", "),
		);
		*self = Turns { since: Some(Now), ..Turns::default() };
		Some(Line)

	}
}

struct Win {
	hwnd: isize,
	dark: bool,
	radius_px: Option<f32>,
	cut_corners: bool,
	shape: Option<[f32; 4]>,
	shadow: Option<Shadow>,
	notch_ear: Option<[f32; 2]>,
	effects: super::GlassEffects,
	shape_changed: Option<Instant>,
	visible: bool,
	covered: bool,
	geo: Option<WinGeo>,
	target: Option<Target>,
	region: Option<Region>,
	dirty: bool,
	presented: Option<Presented>,
	stats: Stats,
	lenses: LensSet,
	lens_tick: Option<Instant>,
	stale: bool,
	care: Care,
	freezable: bool,
	frozen: bool,
	last_front: Option<Instant>,
	had_picture: bool,
	idle_since: Option<Instant>,
	last_draw: Option<Instant>,
}

impl Win {
	fn new(Hwnd: isize, Opts: GlassOptions) -> Win {
		Win {
			hwnd: Hwnd,
			dark: Opts.dark,
			radius_px: Opts.radius_px,
			cut_corners: Opts.cut_corners,
			shape: Opts.shape,
			shadow: Opts.shadow,
			notch_ear: Opts.notch_ear,
			effects: super::GlassEffects::default(),
			shape_changed: None,
			visible: false,
			covered: false,
			geo: None,
			target: None,
			region: None,
			dirty: true,
			presented: None,
			stats: Stats::new(Instant::now()),
			lenses: LensSet::new(),
			lens_tick: None,
			stale: true,
			care: Care::Front,
			freezable: false,
			frozen: false,
			last_front: None,
			had_picture: false,
			idle_since: None,
			last_draw: None,
		}
	}

	fn active(&self) -> bool {
		self.visible && !self.covered && !self.frozen
	}

	fn set_frozen(&mut self, Frozen: bool) -> bool {

		if Frozen == self.frozen {
			return false;
		}
		self.frozen = Frozen;
		if Frozen {
			return false;
		}
		self.restale();
		self.presented = None;
		true

	}

	fn set_covered(&mut self, Covered: bool) -> bool {

		if Covered == self.covered {
			return false;
		}
		self.covered = Covered;
		if Covered {
			return false;
		}
		self.restale();
		self.presented = None;
		true

	}

	fn geometry_changed(&mut self, G: WinGeo, Now: Instant) {

		self.geo = Some(G);
		self.restale();
		self.covered = false;
		self.last_front = Some(Now);
		self.care = Care::Front;
		self.set_frozen(false);

	}

	fn set_options(&mut self, Opts: GlassOptions) -> bool {

		let Before = GlassOptions { dark: self.dark, radius_px: self.radius_px, cut_corners: self.cut_corners, shape: self.shape, shadow: self.shadow, notch_ear: self.notch_ear };
		if Before == Opts {
			return false;
		}
		let Relook = Before.shape != Opts.shape && (self.covered || shape_is_empty(Before.shape));
		let ShapeGrewToFull = self.geo.is_some_and(|G| {
			let Full = (G.w as f32) * (G.h as f32);
			Full > 0.0
				&& Before.shape.is_some_and(|S| S[2].max(0.0) * S[3].max(0.0) < 0.95 * Full)
				&& Opts.shape.is_some_and(|S| S[2].max(0.0) * S[3].max(0.0) >= 0.95 * Full)
		});
		let Cheap = !ShapeGrewToFull && (Before.only_the_shape_differs(&Opts) || Before.only_the_shape_and_radius_differ(&Opts));
		self.dark = Opts.dark;
		self.radius_px = Opts.radius_px;
		self.cut_corners = Opts.cut_corners;
		if Before.shape != Opts.shape || Before.shadow != Opts.shadow || Before.notch_ear != Opts.notch_ear {
			self.shape_changed = Some(Instant::now());
		}
		self.shape = Opts.shape;
		self.shadow = Opts.shadow;
		self.notch_ear = Opts.notch_ear;
		if Cheap {
			self.dirty = true;
		} else {
			self.restale();
		}
		Relook

	}

	fn shape_moving(&self, Now: Instant) -> bool {
		self.shape_changed.is_some_and(|T| Now.saturating_duration_since(T) < SHAPE_ACTIVE)
	}

	fn draw_due(&self, Now: Instant, Gap: Duration) -> bool {
		self.shape_moving(Now) || rest::draw_due(self.care, self.stale, self.last_draw.map(|T| Now.saturating_duration_since(T)), Gap)
	}

	fn restale(&mut self) {

		self.dirty = true;
		self.stale = true;

	}
}

pub(super) fn effective_radius(Asked: Option<f32>, System: f32, W: u32, H: u32) -> f32 {
	match Asked {
		Some(R) if R.is_finite() => R.clamp(0.0, W.min(H) as f32 / 2.0),
		_ => System,
	}
}

fn shape_is_empty(Shape: Option<[f32; 4]>) -> bool {
	Shape.is_some_and(|[_, _, W, H]| W <= 0.0 || H <= 0.0)
}

fn glass_on_screen(Geo: &WinGeo, Shape: Option<[f32; 4]>) -> Option<Rc> {

	if Geo.w == 0 || Geo.h == 0 || shape_is_empty(Shape) {
		return None;
	}
	let [X, Y, Gw, Gh] = Geometry { w: Geo.w, h: Geo.h, origin: (0, 0), scale: 1.0, radius_px: 0.0, cut_corners: false, shape: Shape, shadow: None, notch_ear: None }.glass_rect();
	let R = Rc::new(Geo.x + X.floor() as i32, Geo.y + Y.floor() as i32, Geo.x + (X + Gw).ceil() as i32, Geo.y + (Y + Gh).ceil() as i32);
	(!R.is_empty()).then_some(R)

}

enum Drawn {
	Presented,
	Skipped,
}

pub(crate) fn apply_tint_opacity_override(look: &mut Look, Dark: bool, Op: f32) {

	let T = Op.clamp(0.0, 1.0);
	if Dark {
		let (Alpha, Lum) = if T <= 0.5 {
			(T * 0.20, 1.0 - T * 0.40)
		} else {
			(0.10 + (T - 0.5) * 0.90, 0.80 - (T - 0.5) * 0.50)
		};
		look.tint[3] = Alpha;
		look.lum = Lum;
	} else {
		look.tint[3] = if T <= 0.5 { T * 1.40 } else { 0.70 + (T - 0.5) * 0.44 };
		look.lum = 1.0;
	}

}

unsafe fn draw(Gfx: &Gfx, Mon: &Monitor, Others: &[&Monitor], W: &mut Win) -> Result<Drawn, Fail> {

	let Geo = W.geo.ok_or_else(|| Fail::Window("drawn before it was measured".into()))?;
	let Mirror = Mon.mirror().ok_or_else(|| Fail::Window("no mirror of the monitor".into()))?;

	let FirstDraw = W.target.is_none();
	match &mut W.target {
		None => {
			W.target = Some(Target::new(Gfx, W.hwnd, Geo.w, Geo.h)?);
		}
		Some(T) if (T.w, T.h) != (Geo.w, Geo.h) => {
			T.resize(Gfx, Geo.w, Geo.h)?;
			W.presented = None;
		}
		Some(_) => {}
	}
	let Pad = region_pad(Geo.scale());
	if !W.region.as_ref().is_some_and(|R| R.fits(Geo.w, Geo.h, Pad)) {
		W.region = Some(Region::new(&Gfx.r.g, Geo.w, Geo.h, Pad).map_err(|E| ctx("creating the backdrop texture", E))?);
		W.stale = true;
	}
	let (Some(region), Some(Target)) = (W.region.as_ref(), W.target.as_ref()) else { return Err(Fail::Window("lost its resources".into())) };

	let Mrect = Mon.rect();
	let mut G = Geometry {
		w: Geo.w,
		h: Geo.h,
		origin: (Geo.x - Mrect.left, Geo.y - Mrect.top),
		scale: Geo.scale(),
		radius_px: 0.0,
		cut_corners: W.cut_corners,
		shape: W.shape,
		shadow: W.shadow,
		notch_ear: W.notch_ear,
	};
	let [_, _, GlassW, GlassH] = G.glass_rect();
	G.radius_px = effective_radius(W.radius_px, Geo.radius_px(), GlassW as u32, GlassH as u32);
	let Params = Geo.window_look(super::look(), super::FLAT_MAXIMIZED.load(std::sync::atomic::Ordering::Acquire));
	let mut look = Look::regular(W.dark, &Params).sized(GlassW.min(GlassH) / Geo.scale()).rim_capped(super::rim_cap(W.hwnd));
	if let Some(Op) = super::tint_opacity_override() {
		apply_tint_opacity_override(&mut look, W.dark, Op);
	}
	let Lenses = W.lenses.draw_list();
	let T0 = Instant::now();
	let (mut Prepared, Hash) = match W.presented.map(|P| P.hash) {
		Some(Hash) if !W.stale => {
			W.stats.reused += 1;
			(reuse(region, Mirror, &G, &look), Hash)
		}
		_ => {
			let Extra: Vec<(&gpu::Source, (i32, i32))> = Others
				.iter()
				.filter_map(|M| M.mirror().map(|S| (S, (M.rect().left - Mrect.left, M.rect().top - Mrect.top))))
				.collect();
			let Prepared = gpu::prep_with(&Gfx.r, region, Mirror, &Extra, &G, &look, false);
			let Read = region.read_back(&Gfx.r.g, G.glass_rect()).map_err(|E| ctx("reading the backdrop back", E))?;
			if let Some(Luma) = Read.luma {
				super::set_luma(W.hwnd, Luma);
			}
			W.stale = false;
			(Prepared, Read.hash)
		}
	};
	Prepared.set_lenses(&look, &Lenses);
	Prepared.set_effects(W.effects, Geo.scale());
	let T1 = Instant::now();
	W.stats.prep += T1 - T0;
	let Now = Presented { hash: Hash, geo: G, look, lenses: Lenses, effects: W.effects };
	if W.presented == Some(Now) {
		Gfx.r.unbind();
		W.stats.skipped += 1;
		return Ok(Drawn::Skipped);
	}
	let Back: ID3D11Texture2D = Target.sc.GetBuffer(0).map_err(|E| ctx("swap chain buffer", E))?;
	let mut Rtv = None;
	Gfx.r.g.dev.CreateRenderTargetView(&Back, None, Some(&mut Rtv)).map_err(|E| ctx("render target view", E))?;
	let Some(Rtv) = Rtv else { return Err(Fail::Window("no render target view".into())) };
	glass_pass(&Gfx.r, region, &Prepared, &G, &Rtv);
	Target.sc.Present(0, DXGI_PRESENT(0)).ok().map_err(|E| ctx("Present", E))?;
	super::bump_present_seq(W.hwnd);
	W.stats.glass += T1.elapsed();
	W.stats.presented += 1;
	W.presented = Some(Now);
	W.had_picture = true;
	if FirstDraw {
		super::set_state(W.hwnd, GlassState::Running);
	}
	Ok(Drawn::Presented)

}

#[derive(Default)]
struct Parking {
	since: BTreeMap<isize, Instant>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ParkChange {
	resumed: Vec<isize>,
	expired: Vec<isize>,
}

impl Parking {
	fn is_parked(&self, Hmon: isize) -> bool {
		self.since.contains_key(&Hmon)
	}

	fn update(&mut self, Open: &[isize], Want: &BTreeSet<isize>, Now: Instant, Grace: Duration) -> ParkChange {

		self.since.retain(|K, _| Open.contains(K));
		let mut Change = ParkChange::default();
		for K in Open {
			if Want.contains(K) {
				if self.since.remove(K).is_some() {
					Change.resumed.push(*K);
				}
			} else {
				self.since.entry(*K).or_insert(Now);
			}
		}
		Change.expired = self.since.iter().filter(|(_, T)| Now.duration_since(**T) >= Grace).map(|(K, _)| *K).collect();
		for K in &Change.expired {
			self.since.remove(K);
		}
		Change

	}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Retry {
	Later,
	GiveUp,
}

#[derive(Default)]
struct Reopen {
	failed: BTreeMap<isize, (usize, Instant)>,
}

impl Reopen {
	fn due(&self, Hmon: isize, Now: Instant) -> bool {
		self.failed.get(&Hmon).is_none_or(|(_, At)| Now >= *At)
	}

	fn failed(&mut self, Hmon: isize, Now: Instant) -> Retry {

		let N = self.failed.get(&Hmon).map_or(0, |(N, _)| *N);
		match REOPEN_PAUSES.get(N) {
			Some(Pause) => {
				self.failed.insert(Hmon, (N + 1, Now + *Pause));
				Retry::Later
			}
			None => {
				self.failed.remove(&Hmon);
				Retry::GiveUp
			}
		}

	}

	fn opened(&mut self, Hmon: isize) {
		self.failed.remove(&Hmon);
	}
}

struct Engine {
	rx: Receiver<Cmd>,
	gfx: Option<Gfx>,
	wins: BTreeMap<isize, Win>,
	mons: BTreeMap<isize, Monitor>,
	stats_on: bool,
	last_device_check: Instant,
	last_activity: Instant,
	mode: CaptureMode,
	excl: Exclusion,
	foreign: Foreign,
	last_scan: Instant,
	scan_now: bool,
	menus: BTreeSet<isize>,
	turns: Turns,
	last_access_check: Instant,
	access_job: Option<Receiver<Access>>,
	instant_flushes: u32,
	power: Power,
	last_power_check: Instant,
	parked: Parking,
	last_foreground: isize,
	front_root: isize,
	last_cover_check: Instant,
	cover_due: bool,
	dwm: BTreeMap<isize, DwmFacts>,
	last_fg_rect: Option<Rc>,
	reopen: Reopen,
	session_worked: bool,
	throttle: Option<Duration>,
	session_retry: Option<SessionRetry>,
	input_desktop: Option<(Instant, bool)>,
	input_desktop_waiting: bool,
	reveal: Option<AffinityReveal>,
	reveal_until: Option<Instant>,
}

pub(super) struct Apartment(bool);

impl Apartment {
	pub(super) fn enter() -> Apartment {
		match unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
			Ok(()) => Apartment(true),
			Err(E) => {
				log::warn!("glass: the WinRT apartment could not be entered: {E}");
				Apartment(false)
			}
		}
	}
}

impl Drop for Apartment {
	fn drop(&mut self) {
		if self.0 {
			unsafe { RoUninitialize() };
		}
	}
}

pub(super) fn run(Rx: Receiver<Cmd>) {

	let _apartment = Apartment::enter();
	unsafe {
		SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
	}
	let StatsOn = std::env::var("FOLDWICK_GLASS_STATS").is_ok_and(|V| V == "1");
	let mut E = Engine::new(Rx);
	E.stats_on = StatsOn;
	while E.step() {}
	E.drop_all();

}

impl Engine {
	fn new(Rx: Receiver<Cmd>) -> Engine {
		Engine {
			rx: Rx,
			gfx: None,
			wins: BTreeMap::new(),
			mons: BTreeMap::new(),
			stats_on: false,
			last_device_check: Instant::now(),
			last_activity: Instant::now(),
			mode: CaptureMode::Off,
			excl: Exclusion::default(),
			foreign: Foreign::default(),
			last_scan: Instant::now(),
			scan_now: false,
			menus: BTreeSet::new(),
			turns: Turns::default(),
			last_access_check: Instant::now(),
			access_job: None,
			instant_flushes: 0,
			power: wgc::read_power(),
			last_power_check: Instant::now(),
			parked: Parking::default(),
			last_foreground: 0,
			front_root: 0,
			last_cover_check: Instant::now(),
			cover_due: true,
			dwm: BTreeMap::new(),
			last_fg_rect: None,
			reopen: Reopen::default(),
			session_worked: false,
			throttle: None,
			session_retry: None,
			input_desktop: None,
			input_desktop_waiting: false,
			reveal: None,
			reveal_until: None,
		}
	}

	fn command(&mut self, C: Cmd) {

		self.last_activity = Instant::now();
		*self.turns.commands.entry(C.name()).or_default() += 1;
		if let Cmd::Attach { hwnd: Hwnd, .. } | Cmd::SetOptions { hwnd: Hwnd, .. } | Cmd::Detach { hwnd: Hwnd } = &C {
			self.dwm.remove(Hwnd);
		}
		match C {
			Cmd::Attach { hwnd: Hwnd, opts: Opts } => {
				watch::start();
				self.cover_due = true;
				self.excl.attach(Hwnd);
				let IsNew = !self.wins.contains_key(&Hwnd);
				if self.mode == CaptureMode::Affinity && self.reveal_until.is_none() {
					let _ = super::reapply_affinity(Hwnd);
					if IsNew {
						unsafe {
							let _ = DwmFlush();
						}
					}
				}
				let W = self.wins.entry(Hwnd).or_insert_with(|| Win::new(Hwnd, Opts));
				W.set_options(Opts);
			}
			Cmd::SetOptions { hwnd: Hwnd, opts: Opts } => {
				if let Some(W) = self.wins.get_mut(&Hwnd)
					&& W.set_options(Opts)
				{
					self.cover_due = true;
				}
			}
			Cmd::SetEffects { hwnd: Hwnd, effects: Effects } => {
				if let Some(W) = self.wins.get_mut(&Hwnd)
					&& W.effects != Effects
				{
					W.effects = Effects;
					W.shape_changed = Some(Instant::now());
					W.dirty = true;
				}
			}
			Cmd::SetDark { hwnd: Hwnd, dark: Dark } => {
				if let Some(W) = self.wins.get_mut(&Hwnd) {
					W.dark = Dark;
					W.restale();
				}
			}
			Cmd::Shown { hwnd: Hwnd } => {
				if let Some(W) = self.wins.get_mut(&Hwnd) {
					self.dwm.remove(&Hwnd);
					self.excl.set_visible(Hwnd, false);
					self.excl.set_visible(Hwnd, true);
					W.restale();
					W.presented = None;
					self.cover_due = true;
				}
			}
			Cmd::LookChanged => {
				for W in self.wins.values_mut() {
					W.restale();
				}
			}
			Cmd::SetLens { hwnd: Hwnd, slot: Slot, lens: Lens, animate: Animate } => {
				if let Some(W) = self.wins.get_mut(&Hwnd) {
					W.lenses.set(Slot as usize, Lens, Animate);
					W.dirty = true;
				}
			}
			Cmd::Detach { hwnd: Hwnd } => {
				self.excl.detach(Hwnd);
				if let Some(W) = self.wins.remove(&Hwnd) {
					self.teardown(W);
					if !super::is_active(Hwnd) {
						super::clear_affinity(Hwnd);
					}
				}
			}
			Cmd::ExtrasChanged => self.excl.set_extras(super::extras_snapshot()),
			Cmd::Freezable { hwnd: Hwnd, on: On } => {
				if let Some(W) = self.wins.get_mut(&Hwnd) {
					W.freezable = On;
				}
			}
			Cmd::CareChanged => {}
			Cmd::ScanNow => self.scan_now = true,
			Cmd::RevealStart => self.begin_reveal(),
			Cmd::RevealEnd => self.end_reveal(),
		}

	}

	fn draw_wait(&self) -> Option<Duration> {

		let Now = Instant::now();
		let Gap = rest::gap_for(rest::behind_fps());
		self.wins
			.values()
			.filter(|W| W.active() && W.dirty && !W.shape_moving(Now))
			.filter_map(|W| rest::draw_wait(W.care, W.stale, W.last_draw.map(|T| Now.saturating_duration_since(T)), Gap))
			.min()

	}

	fn frame_wait_ms(&self) -> u32 {

		let Ms = self.frame_wait_unheld_ms();
		match self.draw_wait() {
			Some(D) => Ms.min(D.as_millis().max(1) as u32),
			None => Ms,
		}

	}

	fn frame_wait_unheld_ms(&self) -> u32 {
		if self.paced() {
			0
		} else if self.shape_moving() {
			2u32
		} else if self.last_activity.elapsed() > QUIET_AFTER {
			let Ms = quiet_wait_ms(self.mode, self.wins.values().any(|W| W.active() && W.lenses.occupied()));
			rest::quiet_wait_ms(Ms, self.mode == CaptureMode::Session, self.none_in_front())
		} else if self.mode == CaptureMode::Session && self.none_in_front() {
			QUIET_WAIT_MS
		} else {
			8u32
		}
	}

	fn none_in_front(&self) -> bool {

		let mut Any = false;
		for W in self.wins.values().filter(|W| W.active()) {
			if W.care == Care::Front {
				return false;
			}
			Any = true;
		}
		Any

	}

	fn update_care(&mut self) {

		if !self.wins.values().any(|W| W.visible && !W.covered) {
			return;
		}
		let Now = Instant::now();
		let Fg = cover::foreground();
		let Root = if Fg == 0 { 0 } else { root_owner(Fg) };
		let Side = Fg != 0 && ours(Fg) && !self.wins.get(&Root).is_some_and(|W| W.freezable);
		let FgRoot = front_root(Fg, Root, Side, self.front_root);
		self.front_root = FgRoot;
		let UnderPointer = root_at_pointer();
		let FreezeAll = super::freeze_when_behind();
		let Rules = rest::rules_on();
		let mut Thawed = false;
		for W in self.wins.values_mut().filter(|W| W.visible && !W.covered) {
			let (Facts, Last) = rest::facts_of(root_owner(W.hwnd), FgRoot, UnderPointer, W.last_front, Now, FreezeAll && W.freezable, W.had_picture);
			W.last_front = Last;
			W.care = rest::care_under(Rules, &Facts);
			Thawed |= W.set_frozen(W.care == Care::Frozen);
		}
		if Thawed {
			self.last_activity = Now;
		}
		super::set_not_front(self.wins.values().filter(|W| W.visible && W.care != Care::Front).map(|W| W.hwnd).collect());

	}

	fn sync_pace(&mut self) {

		let power = self.power;
		for (Hmon, M) in self.mons.iter_mut() {
			let Pace = rest::pace(self.wins.values().filter(|W| W.active() && W.geo.is_some_and(|G| G.hmon == *Hmon)).map(|W| W.care));
			if unsafe { M.set_pace(Pace, power) } {
				log::debug!("glass: monitor {Hmon:#x} is paced {Pace:?}");
			}
		}

	}

	fn trim_idle(&mut self, Now: Instant) {

		let mut Dropped = false;
		for W in self.wins.values_mut() {
			if W.active() {
				W.idle_since = None;
				continue;
			}
			let Since = *W.idle_since.get_or_insert(Now);
			if W.region.is_some() && rest::trim_due(Now.saturating_duration_since(Since)) {
				W.region = None;
				W.stale = true;
				Dropped = true;
			}
		}
		if Dropped
			&& !self.wins.values().any(|W| W.active())
			&& let Some(Gfx) = &self.gfx
		{
			unsafe { Gfx.trim() };
		}

	}

	fn active_set(&self) -> BTreeSet<isize> {
		self.wins.values().filter(|W| W.active()).map(|W| W.hwnd).collect()
	}

	fn lens_active(&self) -> bool {
		self.wins.values().any(|W| W.active() && W.lenses.animating())
	}

	fn shape_moving(&self) -> bool {

		let Now = Instant::now();
		self.wins.values().any(|W| W.active() && W.shape_moving(Now))

	}

	fn paced(&self) -> bool {
		self.lens_active()
	}

	fn advance_lenses(&mut self) {

		let Now = Instant::now();
		for W in self.wins.values_mut() {
			if !W.active() || !W.lenses.animating() {
				W.lens_tick = None;
				continue;
			}
			let Dt = W.lens_tick.map_or(0.0, |T| Now.duration_since(T).as_secs_f32());
			W.lens_tick = Some(Now);
			W.lenses.advance(Dt);
			if !W.lenses.animating() {
				W.lens_tick = None;
			}
			W.dirty = true;
		}

	}

	fn pace(&mut self) -> bool {

		let T = Instant::now();
		let IsOk = unsafe { DwmFlush() }.is_ok();
		if IsOk && T.elapsed() >= INSTANT_FLUSH {
			self.instant_flushes = 0;
		} else if IsOk {
			self.instant_flushes += 1;
		}
		if !IsOk || self.instant_flushes >= 3u32 {
			return self.wait_command(Duration::from_millis(4));
		}
		true

	}

	fn wait_command(&mut self, T: Duration) -> bool {

		match self.rx.recv_timeout(T) {
			Ok(C) => self.command(C),
			Err(RecvTimeoutError::Timeout) => self.turns.timeouts += 1,
			Err(RecvTimeoutError::Disconnected) => return false,
		}
		true

	}

	fn step(&mut self) -> bool {

		self.turns.turns += 1;
		if self.wins.is_empty() {
			self.release_gfx();
			match self.rx.recv() {
				Ok(C) => self.command(C),
				Err(_) => return false,
			}
		} else if !self.wins.values().any(|W| W.active()) {
			let Wait = idle_wait(self.wins.values().any(|W| W.visible && W.covered), self.wins.values().any(|W| W.visible && W.frozen), watch::running());
			if !self.wait_command(Wait) {
				return false;
			}
		}
		while let Ok(C) = self.rx.try_recv() {
			self.command(C);
		}
		if self.wins.is_empty() {
			return true;
		}
		if let Some(Deadline) = self.reveal_until {
			let Now = Instant::now();
			if Now >= Deadline {
				log::warn!("glass: reveal request timed out; restoring capture exclusion");
				self.end_reveal();
			} else {
				return self.wait_command(Deadline.saturating_duration_since(Now));
			}
		}
		let mut Lap = Lap::start(self.stats_on);
		if self.wins.values().any(|W| W.geo.is_none() || !W.visible) {
			self.measure_all();
		}
		self.update_cover();
		self.update_care();
		Lap.mark(&mut self.turns, 0);
		self.sync_monitors();
		self.sync_pace();
		Lap.mark(&mut self.turns, 1);
		let Waited = self.pump();
		Lap.mark(&mut self.turns, 2);
		if self.mode == CaptureMode::Affinity {
			while let Ok(C) = self.rx.try_recv() {
				self.command(C);
			}
			if self.reveal_until.is_some() {
				return true;
			}
		}
		let SeenBefore = self.active_set();
		self.measure_all();
		let Appeared = !self.active_set().is_subset(&SeenBefore);
		Lap.mark(&mut self.turns, 0);
		if Appeared {
			self.sync_monitors();
			self.sync_pace();
		}
		Lap.mark(&mut self.turns, 1);
		self.advance_lenses();
		self.draw_dirty();
		Lap.mark(&mut self.turns, 3);
		self.housekeeping();
		Lap.mark(&mut self.turns, 4);
		if self.paced() {
			return self.pace();
		}
		if !Waited && !Appeared && self.wins.values().any(|W| W.active()) {
			let Wait = self.throttle.take().map_or_else(|| Duration::from_millis(self.frame_wait_ms() as u64), |Left| Left.max(Duration::from_millis(1)));
			return self.wait_command(Wait);
		}
		true

	}

	fn measure_all(&mut self) {

		let mut Moved = false;
		let Keys: Vec<isize> = self.wins.keys().copied().collect();
		for K in Keys {
			match unsafe { measure(K, &mut self.dwm, Instant::now()) } {
				Seen::Gone => {
					self.drop_gone(K);
				}
				Seen::Hidden => {
					self.excl.set_visible(K, false);
					if let Some(W) = self.wins.get_mut(&K) {
						Moved |= W.visible;
						W.visible = false;
						W.covered = false;
						W.frozen = false;
					}
				}
				Seen::Shown(G) => {
					self.excl.set_visible(K, true);
					if let Some(W) = self.wins.get_mut(&K) {
						if !W.visible {
							W.visible = true;
							W.covered = false;
							W.restale();
							W.presented = None;
							self.cover_due = true;
							Moved = true;
						}
						if W.geo != Some(G) {
							W.geometry_changed(G, Instant::now());
							Moved = true;
						}
					}
				}
			}
		}
		if Moved {
			self.last_activity = Instant::now();
		}

	}

	fn cover_interval(&self) -> Duration {
		if self.wins.values().any(|W| W.visible && W.covered) { COVER_POLL } else { COVER_EVERY }
	}

	fn update_cover(&mut self) {

		let AnyVisible = self.wins.values().any(|W| W.visible);
		if !AnyVisible {
			self.last_foreground = 0;
			self.last_fg_rect = None;
			return;
		}
		let Fg = cover::foreground();
		let FgRect = if self.wins.values().any(|W| W.visible && W.covered) { cover::window_rect(Fg) } else { None };
		let FgMoved = FgRect != self.last_fg_rect;
		if !(self.cover_due || Fg != self.last_foreground || FgMoved || self.last_cover_check.elapsed() >= self.cover_interval()) {
			return;
		}
		self.cover_due = false;
		self.last_foreground = Fg;
		self.last_fg_rect = FgRect;
		self.last_cover_check = Instant::now();
		let Mine: Vec<(isize, Rc)> = self.wins.values().filter(|W| W.visible).filter_map(|W| Some((W.hwnd, glass_on_screen(&W.geo?, W.shape)?))).collect();
		let Answer = cover::covered_windows(&Mine);
		self.apply_cover(&Answer, Instant::now());

	}

	fn apply_cover(&mut self, Answer: &BTreeMap<isize, bool>, Now: Instant) {

		let mut Uncovered = false;
		for W in self.wins.values_mut().filter(|W| W.visible) {
			let Some(Geo) = W.geo else { continue };
			let Covered = glass_on_screen(&Geo, W.shape).is_some() && Answer.get(&W.hwnd).copied().unwrap_or(false);
			let Was = W.covered;
			if W.set_covered(Covered) {
				log::debug!("glass: window {:#x} is in view again", W.hwnd);
				Uncovered = true;
			} else if Covered && !Was {
				log::debug!("glass: window {:#x} is covered by other windows: no work is done for it", W.hwnd);
			}
		}
		if Uncovered {
			self.last_activity = Now;
		}

	}

	fn try_session_again(&mut self, Now: Instant) {

		if !self.session_retry.as_ref().is_some_and(|R| R.due(Now)) {
			return;
		}
		let Some(Hmon) = self.wins.values().filter(|W| W.active()).find_map(|W| W.geo.map(|G| G.hmon)) else { return };
		let power = self.power;
		let Tried = match wgc::access() {
			Access::Allowed => self.gfx.as_ref().map(|Gfx| unsafe { Monitor::open_session(&Gfx.r.g, Hmon, power) }),
			Other => Some(Err(Other.why_not().unwrap_or("not allowed").to_string())),
		};
		match Tried {
			Some(Ok(M)) => {
				log::info!("glass: a capture session could be made again; going back to it, foldwick windows are visible to screenshots and recordings again");
				self.switch_to_session(Hmon, M);
			}
			Some(Err(Why)) => {
				if let Some(R) = self.session_retry.as_mut() {
					R.failed(Now);
					log::info!("glass: the capture session still cannot be made ({Why}); try {} of the schedule failed", R.failures());
				}
			}
			None => {}
		}

	}

	fn switch_to_session(&mut self, Hmon: isize, First: Monitor) {

		self.mons.clear();
		self.mons.insert(Hmon, First);
		self.session_worked = true;
		self.reopen = Reopen::default();
		self.session_retry = None;
		self.reveal_until = None;
		super::set_revealing(false);
		self.reveal = None;
		self.mode = CaptureMode::Session;
		set_mode(CaptureMode::Session);
		self.excl.set_extras(super::extras_snapshot());
		let mut All: Vec<isize> = self.wins.keys().copied().collect();
		All.extend(self.excl.extras().iter().copied());
		for H in All {
			super::clear_affinity(H);
		}
		for W in self.wins.values_mut() {
			W.restale();
		}

	}

	fn desktop_ready(&mut self, Now: Instant) -> bool {

		if let Some((At, Ready)) = self.input_desktop
			&& Now.duration_since(At) < INPUT_DESKTOP_CHECK_EVERY
		{
			return Ready;
		}
		let Ready = input_desktop_ready();
		if Ready && self.input_desktop_waiting {
			log::info!("glass: the user's desktop is in front again; the screen capture starts");
			self.input_desktop_waiting = false;
		} else if !Ready && !self.input_desktop_waiting {
			log::info!("glass: the input desktop is not the user's yet (a lock screen or a secure desktop is in front); the screen capture waits");
			self.input_desktop_waiting = true;
		}
		self.input_desktop = Some((Now, Ready));
		Ready

	}

	fn sync_monitors(&mut self) {

		let Want: BTreeSet<isize> = self.wins.values().filter(|W| W.active()).filter_map(|W| W.geo).flat_map(|G| G.monitors().collect::<Vec<_>>()).collect();
		let Open: Vec<isize> = self.mons.keys().copied().collect();
		let Change = self.parked.update(&Open, &Want, Instant::now(), SESSION_GRACE);
		for K in Change.resumed {
			if let Some(M) = self.mons.get_mut(&K) {
				M.resume();
			}
		}
		for K in Change.expired {
			log::debug!("glass: no glass on monitor {K:#x} is seen: its capture is closed");
			self.mons.remove(&K);
		}
		let Now = Instant::now();
		if Want.iter().any(|Hmon| !self.mons.contains_key(Hmon)) && !self.desktop_ready(Now) {
			return;
		}
		for Hmon in Want {
			if self.mons.contains_key(&Hmon) || !self.reopen.due(Hmon, Now) {
				continue;
			}
			if self.gfx.is_none() {
				match unsafe { Gfx::new(Hmon) } {
					Ok(G) => self.gfx = Some(G),
					Err(Why) => {
						self.fail_on_monitor(Hmon, &Why);
						continue;
					}
				}
			}
			if self.mode == CaptureMode::Off {
				self.choose_backend(Hmon);
				if self.mons.contains_key(&Hmon) {
					continue;
				}
			}
			self.open_monitor(Hmon);
		}

	}

	fn choose_backend(&mut self, Hmon: isize) {

		let Some(Gfx) = self.gfx.as_ref() else { return };
		let power = self.power;
		let Access = wgc::access();
		let Failure = matches!(Access, Access::Allowed);
		match wgc::pick_backend(Access, || unsafe { Monitor::open_session(&Gfx.r.g, Hmon, power) }) {
			Ok(M) => {
				self.mons.insert(Hmon, M);
				self.session_worked = true;
				self.mode = CaptureMode::Session;
				set_mode(CaptureMode::Session);
				self.excl.set_extras(super::extras_snapshot());
				log::info!("glass: screen capture through a Windows.Graphics.Capture session; foldwick windows stay visible to screenshots and recordings");
				let mut All: Vec<isize> = self.wins.keys().copied().collect();
				All.extend(self.excl.extras().iter().copied());
				for H in All {
					super::clear_affinity(H);
				}
			}
			Err(Why) => self.use_affinity(&Why, false, Failure),
		}

	}

	fn use_affinity(&mut self, Why: &str, FellBack: bool, Failure: bool) {

		if FellBack {
			log::warn!("glass: the capture session failed ({Why}); falling back to Desktop Duplication, foldwick windows are hidden from screenshots and recordings");
		} else {
			log::warn!("glass: screen capture through Desktop Duplication, foldwick windows are hidden from screenshots and recordings ({Why})");
		}
		self.mode = CaptureMode::Affinity;
		set_mode(CaptureMode::Affinity);
		self.session_retry = Failure.then(|| SessionRetry::new(Instant::now()));
		if Failure {
			log::info!("glass: a capture session will be tried again in {} s, and every {} s after the first minutes", super::retry::PAUSES[0].as_secs(), super::retry::LAST_PAUSE.as_secs());
		}
		self.mons.clear();
		let Keys: Vec<isize> = self.wins.keys().copied().collect();
		for K in Keys {
			if let Err(E) = super::set_affinity(K, true) {
				self.fail_window(K, &format!("the window cannot be excluded from screen capture: {E}"));
			}
		}
		for H in super::extras_snapshot() {
			let _ = super::set_affinity(H, true);
		}
		if self.reveal.is_none() {
			self.reveal = AffinityReveal::start();
		}

	}

	fn begin_reveal(&mut self) {

		if self.mode != CaptureMode::Affinity || self.reveal_until.is_some() {
			return;
		}
		super::set_revealing(true);
		let Wins: Vec<isize> = self.wins.keys().copied().collect();
		let Extras = super::extras_snapshot();
		for H in Wins.into_iter().chain(Extras) {
			let _ = super::set_affinity(H, false);
		}
		if let Some(R) = &self.reveal {
			R.set_acknowledged(true);
		}
		self.reveal_until = Some(Instant::now() + super::reveal::REVEAL_TIMEOUT);

	}

	fn end_reveal(&mut self) {

		if self.reveal_until.take().is_none() {
			return;
		}
		super::set_revealing(false);
		if let Some(R) = &self.reveal {
			R.set_acknowledged(false);
		}
		if self.mode == CaptureMode::Affinity {
			let Wins: Vec<isize> = self.wins.keys().copied().collect();
			let Extras = super::extras_snapshot();
			for H in Wins.into_iter().chain(Extras) {
				let _ = super::set_affinity(H, true);
			}
			unsafe {
				let _ = DwmFlush();
				let _ = DwmFlush();
			}
			for M in self.mons.values_mut() {
				M.resume();
			}
		}

	}

	fn open_monitor(&mut self, Hmon: isize) {

		if self.mode == CaptureMode::Session {
			let power = self.power;
			let Opened = self.gfx.as_ref().map(|Gfx| unsafe { Monitor::open_session(&Gfx.r.g, Hmon, power) });
			match Opened {
				Some(Ok(M)) => {
					self.mons.insert(Hmon, M);
					self.session_worked = true;
					self.reopen.opened(Hmon);
					return;
				}
				Some(Err(Why)) if self.session_worked && self.reopen.failed(Hmon, Instant::now()) == Retry::Later => {
					log::info!("glass: the capture session of monitor {Hmon:#x} could not be opened again ({Why}); trying again shortly");
					return;
				}
				Some(Err(Why)) => self.use_affinity(&Why, true, true),
				None => return,
			}
		}
		let Some(Luid) = self.gfx.as_ref().map(|G| G.luid) else { return };
		match unsafe { Monitor::open(Hmon, Luid) } {
			Ok(M) => {
				self.mons.insert(Hmon, M);
			}
			Err(Why) => self.fail_on_monitor(Hmon, &Why),
		}

	}

	fn scan_foreign(&mut self, Now: Instant) {

		if !std::mem::take(&mut self.scan_now) && Now.saturating_duration_since(self.last_scan) < crossproc::SCAN_EVERY {
			return;
		}
		let Seen: Vec<&Win> = self.wins.values().filter(|W| W.active()).collect();
		if Seen.is_empty() {
			return;
		}
		self.last_scan = Now;
		let Margin = Seen.iter().filter_map(|W| W.geo).map(|G| region_pad(G.scale())).max().unwrap_or(0) as i32;
		let Mine: BTreeSet<isize> = self.wins.keys().copied().collect();
		let (Order, Menus) = crossproc::scan(&Mine);
		let Wanted = crossproc::foreign_above(&Order, Margin);
		self.foreign.update(&Wanted, Now, wgc::is_window);
		self.menus.extend(Menus);
		self.menus.retain(|H| self.foreign.set().contains(H));
		let Glass: BTreeSet<isize> = self.foreign.set().difference(&self.menus).copied().collect();
		let A = self.excl.set_foreign(&Glass);
		let B = self.excl.set_menus(&self.menus);
		if A || B {
			log::debug!("glass: left out of the capture: {} glass windows of other processes, {} menus", Glass.len(), self.menus.len());
		}

	}

	fn pump(&mut self) -> bool {

		self.throttle = None;
		if self.gfx.is_none() {
			return false;
		}
		let Now = Instant::now();
		if self.mode == CaptureMode::Affinity && self.session_retry.is_some() {
			self.try_session_again(Now);
		}
		if self.mode == CaptureMode::Session {
			self.scan_foreign(Now);
		}
		let Some(Gfx) = self.gfx.as_ref() else { return false };
		if self.mode == CaptureMode::Session {
			self.excl.poll_extras(wgc::probe_window);
			self.excl.settle(Now, wgc::is_window);
		}
		let InUse: BTreeSet<isize> = self.wins.values().filter(|W| W.active()).filter_map(|W| W.geo).flat_map(|G| G.monitors().collect::<Vec<_>>()).collect();
		let mut Budget = self.frame_wait_ms();
		let Others: Vec<Receiver<()>> = if InUse.len() > 1 { self.mons.iter().filter(|(H, _)| InUse.contains(H)).filter_map(|(_, M)| M.wake().cloned()).collect() } else { Vec::new() };
		let mut Waited = false;
		let mut Errors: Vec<(isize, MonError)> = vec![];
		let mut Fresh: Vec<(isize, Dirty)> = vec![];
		for (&Hmon, M) in self.mons.iter_mut().filter(|(H, _)| InUse.contains(H)) {
			match unsafe { M.pump(&Gfx.r.g, Budget, &self.excl, Some(&self.rx), &Others) } {
				Ok(Pumped::NoWait) => {}
				Ok(Pumped::Waited { frame: Frame, image: Image, dirty: Dirty }) => {
					if Budget > 0 {
						Waited = true;
						Budget = 0;
						if Frame {
							self.turns.frames += 1;
						} else {
							self.turns.no_frame += 1;
						}
					}
					for W in self.wins.values_mut().filter(|W| W.geo.is_some_and(|G| G.hmon == Hmon)) {
						W.stats.frames += Frame as u32;
						W.stats.with_image += Image as u32;
					}
					if Image {
						Fresh.push((Hmon, Dirty));
					}
				}
				Err(E) => Errors.push((Hmon, E)),
			}
		}
		if !Waited {
			self.throttle = self.mons.iter().filter(|(H, _)| InUse.contains(H)).filter_map(|(_, M)| M.throttled_for()).min();
		}
		for (Hmon, Dirty) in Fresh {
			let Some(R) = self.mons.get(&Hmon).map(|M| M.rect()) else { continue };
			self.note_fresh(Hmon, R, &Dirty);
		}
		for (Hmon, E) in Errors {
			match E {
				MonError::Device(Why) => {
					self.fail_all(&Why);
					return Waited;
				}
				MonError::Monitor(Why) => self.fail_on_monitor(Hmon, &Why),
				MonError::Backend(Why) => {
					self.use_affinity(&Why, true, true);
					return Waited;
				}
			}
		}
		Waited

	}

	fn note_fresh(&mut self, Hmon: isize, R: RECT, Dirty: &Dirty) -> bool {

		let mut Touched = false;
		for W in self.wins.values_mut().filter(|W| W.active()) {
			let Some(G) = W.geo.filter(|G| G.on(Hmon)) else { continue };
			if Dirty.touches(G.x - R.left, G.y - R.top, G.w, G.h, region_pad(G.scale())) {
				W.restale();
				Touched = true;
			}
		}
		if Touched {
			self.last_activity = Instant::now();
		}
		Touched

	}

	fn draw_dirty(&mut self) {

		let Now = Instant::now();
		let Gap = rest::gap_for(rest::behind_fps());
		let Todo: Vec<isize> =
			self.wins.values().filter(|W| W.active() && W.dirty && W.draw_due(Now, Gap)).map(|W| W.hwnd).collect();
		for K in Todo {
			if !unsafe { IsWindow(Some(hwnd_of(K))).as_bool() } {
				self.drop_gone(K);
				continue;
			}
			let Some(Gfx) = self.gfx.as_ref() else { return };
			let Some(W) = self.wins.get_mut(&K) else { continue };
			let Looked = W.stale;
			let Some(Hmon) = W.geo.map(|G| G.hmon) else { continue };
			if self.parked.is_parked(Hmon) {
				continue;
			}
			let Some(Mon) = self.mons.get(&Hmon) else { continue };
			let ReuseOk = !W.stale && W.presented.is_some() && Mon.mirror().is_some();
			if !Mon.has_image() && !ReuseOk {
				continue;
			}
			let Others: Vec<&Monitor> = W
				.geo
				.map(|G| G.also)
				.unwrap_or_default()
				.iter()
				.filter(|&&M| M != 0 && !self.parked.is_parked(M))
				.filter_map(|M| self.mons.get(M))
				.filter(|M| M.has_image())
				.collect();
			match unsafe { draw(Gfx, Mon, &Others, W) } {
				Ok(_) => {
					W.dirty = false;
					if Looked {
						W.last_draw = Some(Instant::now());
					}
				}
				Err(Fail::Window(Why)) => {
					let Alive = unsafe { IsWindow(Some(hwnd_of(K))).as_bool() };
					self.handle_window_draw_error(K, &Why, Alive);
				}
				Err(Fail::Device(Why)) => {
					self.fail_all(&Why);
					return;
				}
			}
		}

	}

	fn housekeeping(&mut self) {

		let Now = Instant::now();
		self.trim_idle(Now);
		if self.stats_on {
			if let Some(Line) = self.turns.report(Now) {
				log::info!("{Line}");
			}
			for W in self.wins.values_mut() {
				let S = &mut W.stats;
				if Now.duration_since(S.since) >= STATS_EVERY {
					let Draws = (S.presented + S.skipped).max(1) as f64;
					log::info!(
						"glass {:#x}: {} frames acquired, {} with an image, {} draws presented, {} skipped by the loop guard ({} draws only moved a lens or the shape), prep {:.2} ms, glass pass {:.2} ms (CPU time per draw)",
						W.hwnd,
						S.frames,
						S.with_image,
						S.presented,
						S.skipped,
						S.reused,
						S.prep.as_secs_f64() * 1000.0 / Draws,
						S.glass.as_secs_f64() * 1000.0 / S.presented.max(1) as f64,
					);
					*S = Stats::new(Now);
				}
			}
		}
		if Now.duration_since(self.last_power_check) >= POWER_CHECK_EVERY {
			self.last_power_check = Now;
			let power = wgc::read_power();
			self.power = power;
			for M in self.mons.values_mut() {
				unsafe { M.retune(power) };
			}
		}
		if Now.duration_since(self.last_device_check) >= DEVICE_CHECK_EVERY {
			self.last_device_check = Now;
			if let Some(Gfx) = &self.gfx
				&& let Err(E) = unsafe { Gfx.r.g.dev.GetDeviceRemovedReason() }
			{
				self.fail_all(&format!("the graphics device was removed: {E}"));
			}
		}
		if self.mode == CaptureMode::Session
			&& let Some(Why) = self.access_tick(Now, wgc::access)
		{
			self.use_affinity(&format!("the permission was withdrawn: {Why}"), true, false);
		}

	}

	fn access_tick(&mut self, Now: Instant, Check: impl FnOnce() -> Access + Send + 'static) -> Option<String> {

		if let Some(Job) = &self.access_job {
			match Job.try_recv() {
				Ok(Access::Not(Why)) => {
					self.access_job = None;
					return Some(Why);
				}
				Ok(_) | Err(crossbeam_channel::TryRecvError::Disconnected) => self.access_job = None,
				Err(crossbeam_channel::TryRecvError::Empty) => {}
			}
		} else if Now.duration_since(self.last_access_check) >= ACCESS_CHECK_EVERY {
			self.last_access_check = Now;
			let (Tx, Rx) = crossbeam_channel::bounded(1);
			let Spawned = std::thread::Builder::new().name("fw-glass-access".into()).spawn(move || {
				let _apartment = Apartment::enter();
				let _ = Tx.send(Check());
			});
			if Spawned.is_ok() {
				self.access_job = Some(Rx);
			}
		}
		None

	}

	fn teardown(&self, W: Win) {
		if let (Some(T), Some(Gfx)) = (&W.target, &self.gfx) {
			unsafe { T.remove(Gfx) };
		}
	}

	fn drop_gone(&mut self, Hwnd: isize) {

		self.dwm.remove(&Hwnd);
		self.wins.remove(&Hwnd);
		self.excl.detach(Hwnd);
		super::forget(Hwnd);

	}

	fn handle_window_draw_error(&mut self, Hwnd: isize, Why: &str, Alive: bool) {
		if !Alive {
			self.drop_gone(Hwnd);
		} else {
			self.fail_window(Hwnd, Why);
		}
	}

	fn fail_window(&mut self, Hwnd: isize, Why: &str) {

		self.excl.detach(Hwnd);
		if let Some(W) = self.wins.remove(&Hwnd) {
			self.teardown(W);
		}
		log::warn!("glass: window {Hwnd:#x} falls back: {Why}");
		super::fail(Hwnd, Why);

	}

	fn fail_on_monitor(&mut self, Hmon: isize, Why: &str) {

		let Victims: Vec<isize> = self.wins.values().filter(|W| W.active() && W.geo.is_some_and(|G| G.hmon == Hmon)).map(|W| W.hwnd).collect();
		for K in Victims {
			self.fail_window(K, Why);
		}
		self.mons.remove(&Hmon);

	}

	fn fail_all(&mut self, Why: &str) {

		let All: Vec<isize> = self.wins.keys().copied().collect();
		for K in All {
			self.fail_window(K, Why);
		}
		self.drop_all();

	}

	fn drop_all(&mut self) {

		let All: Vec<Win> = std::mem::take(&mut self.wins).into_values().collect();
		for W in All {
			self.teardown(W);
		}
		self.release_gfx();

	}

	fn release_gfx(&mut self) {

		self.mons.clear();
		self.parked = Parking::default();
		self.reopen = Reopen::default();
		self.session_worked = false;
		self.session_retry = None;
		self.reveal_until = None;
		super::set_revealing(false);
		self.reveal = None;
		self.gfx = None;
		self.access_job = None;
		self.mode = CaptureMode::Off;
		set_mode(CaptureMode::Off);
		self.excl = Exclusion::default();
		self.foreign = Foreign::default();
		super::set_not_front(BTreeSet::new());

	}
}

#[cfg(test)]
mod tests {
	use super::super::LookParams;
	use super::*;

	#[test]
	fn only_an_opening_windows_own_cloak_counts_as_shown() {

		assert!(!counts_as_cloaked(0, false));
		assert!(counts_as_cloaked(1u32, false), "a window its app hid for another reason stays hidden");
		assert!(!counts_as_cloaked(1u32, true));
		assert!(counts_as_cloaked(2, true), "the shell's cloak (another virtual desktop) still counts");
		assert!(counts_as_cloaked(1u32 | 4, true), "cloaked through its owner too");

	}

	#[test]
	fn only_the_users_ordinary_input_desktop_may_be_captured() {

		assert!(desktop_name_ready("Default"));
		assert!(desktop_name_ready("default"));
		assert!(desktop_name_ready("Default\0"));
		assert!(!desktop_name_ready("Winlogon"), "the lock screen and a secure desktop");
		assert!(!desktop_name_ready("Secure Desktop"));
		assert!(!desktop_name_ready(""));

	}

	#[test]
	fn a_menu_of_ours_in_front_leaves_the_window_it_came_from_in_front() {

		let (Main, Other) = (100, 200);
		assert_eq!(front_root(Main, Main, false, 0), Main);
		assert_eq!(front_root(555, 555, true, Main), Main);
		assert_eq!(front_root(Other, Other, false, Main), Other);
		assert_eq!(front_root(0, 0, false, Main), 0);

	}

	#[test]
	fn a_look_change_marks_every_window_for_a_new_draw() {

		let (_tx, Rx) = crossbeam_channel::unbounded();
		let mut E = Engine::new(Rx);
		for Hwnd in [1isize, 2] {
			let mut W = Win::new(Hwnd, GlassOptions::window(Hwnd == 1));
			W.dirty = false;
			W.stale = false;
			E.wins.insert(Hwnd, W);
		}
		E.command(Cmd::LookChanged);
		assert!(E.wins.values().all(|W| W.dirty && W.stale), "a window was not marked by the look change");

	}

	#[test]
	fn a_shape_change_is_one_draw_and_not_a_new_backdrop() {

		let Island = GlassOptions { radius_px: Some(24.0), cut_corners: true, shape: Some([28.0, 28.0, 300.0, 48.0]), shadow: Some(Shadow::SOFT), ..GlassOptions::window(true) };
		let mut W = Win::new(1, Island);
		assert!(W.dirty && W.stale, "a new window needs everything");
		let Settled = |W: &mut Win| {
			W.dirty = false;
			W.stale = false;
			W.shape_changed = None;
		};
		Settled(&mut W);
		W.set_options(Island);
		assert!(!W.dirty && !W.stale && W.shape_changed.is_none());
		W.set_options(GlassOptions { shape: Some([8.0, 28.0, 340.0, 48.0]), ..Island });
		assert!(W.dirty && !W.stale, "the backdrop is the one the region holds");
		assert_eq!(W.shape, Some([8.0, 28.0, 340.0, 48.0]));
		assert!(W.shape_changed.is_some());
		Settled(&mut W);
		W.set_options(GlassOptions { shape: Some([8.0, 28.0, 340.0, 48.0]), shadow: None, ..Island });
		assert!(W.dirty && !W.stale);
		for Changed in [GlassOptions { dark: false, ..Island }, GlassOptions { radius_px: Some(12.0), ..Island }, GlassOptions { cut_corners: false, ..Island }] {
			Settled(&mut W);
			W.set_options(Island);
			Settled(&mut W);
			W.set_options(Changed);
			assert!(W.dirty && W.stale, "{Changed:?}");
		}
		Settled(&mut W);
		W.set_options(Island);
		Settled(&mut W);
		W.set_options(GlassOptions { radius_px: Some(12.0), shape: Some([8.0, 28.0, 340.0, 300.0]), ..Island });
		assert!(W.dirty && !W.stale, "shape and radius together");
		assert_eq!(W.radius_px, Some(12.0));
		Settled(&mut W);
		W.set_options(Island);
		Settled(&mut W);
		for I in 1..=20 {
			let T = I as f32 / 20.0;
			let (Radius, Height) = (24.0 + (8.0 - 24.0) * T, 48.0 + (700.0 - 48.0) * T);
			W.set_options(GlassOptions { radius_px: Some(Radius), shape: Some([8.0, 28.0, 340.0 + 300.0 * T, Height]), ..Island });
			assert!(W.dirty && !W.stale, "frame {I}: no new backdrop");
			let Drawn = effective_radius(W.radius_px, 8.0, (340.0 + 300.0 * T) as u32, Height as u32);
			assert_eq!(Drawn, Radius.min((340.0 + 300.0 * T).min(Height).floor() / 2.0), "frame {I}: the radius of the moment is the one drawn");
			Settled(&mut W);
		}
		W.set_options(GlassOptions { radius_px: Some(12.0), shape: Some([8.0, 28.0, 340.0, 300.0]), dark: false, ..Island });
		assert!(W.dirty && W.stale, "a theme change is a new backdrop pass even with a new shape");

	}

	#[test]
	fn a_changing_shape_shortens_the_wait_and_a_resting_one_does_not() {

		let mut E = idle_engine(CaptureMode::Off);
		E.last_activity = Instant::now();
		let mut W = Win::new(1, GlassOptions { shape: Some([0.0, 0.0, 10.0, 10.0]), ..GlassOptions::window(true) });
		W.visible = true;
		E.wins.insert(1, W);
		assert!(!E.shape_moving(), "a window with a shape that never changed is at rest");
		assert_eq!(E.frame_wait_ms(), 8u32);
		E.command(Cmd::SetOptions { hwnd: 1, opts: GlassOptions { shape: Some([0.0, 0.0, 20.0, 10.0]), ..GlassOptions::window(true) } });
		assert!(E.shape_moving(), "the shape changed a moment ago");
		assert!(!E.paced(), "the display does not pace a shape: every frame would be a refresh late");
		assert_eq!(E.frame_wait_ms(), 2u32, "a short wait, so the next shape is taken soon after it is sent");
		E.wins.get_mut(&1).unwrap().shape_changed = Some(Instant::now() - SHAPE_ACTIVE - Duration::from_millis(1));
		assert!(!E.shape_moving(), "and at rest again after a moment");
		E.wins.get_mut(&1).unwrap().visible = false;
		E.wins.get_mut(&1).unwrap().shape_changed = Some(Instant::now());
		assert!(!E.shape_moving(), "a hidden window does not keep the loop running");

	}

	#[test]
	fn a_moving_shape_wins_over_the_quiet_wait_and_the_quiet_wait_comes_back() {
		for Mode in [CaptureMode::Session, CaptureMode::Affinity] {
			let mut E = idle_engine(Mode);
			let mut W = Win::new(1, GlassOptions { shape: Some([0.0, 0.0, 10.0, 10.0]), ..GlassOptions::window(true) });
			W.visible = true;
			E.wins.insert(1, W);
			assert_eq!(E.frame_wait_ms(), QUIET_WAIT_MS, "{Mode:?}: a quiet desktop");
			E.command(Cmd::SetOptions { hwnd: 1, opts: GlassOptions { shape: Some([0.0, 0.0, 20.0, 10.0]), ..GlassOptions::window(true) } });
			assert_eq!(E.frame_wait_ms(), 2u32, "{Mode:?}: a moving shape");
			E.last_activity = Instant::now().checked_sub(QUIET_AFTER * 2).unwrap_or_else(Instant::now);
			E.wins.get_mut(&1).unwrap().shape_changed = Some(Instant::now() - SHAPE_ACTIVE - Duration::from_millis(1));
			assert_eq!(E.frame_wait_ms(), QUIET_WAIT_MS, "{Mode:?}: at rest again");
		}
	}

	#[test]
	fn the_loop_guard_sees_a_new_look() {

		let Geo = Geometry { w: 400, h: 300, origin: (0, 0), scale: 1.0, radius_px: 8.0, cut_corners: false, shape: None, shadow: None, notch_ear: None };
		let Lenses = LensList::default();
		let A = Presented { hash: 7, geo: Geo, look: Look::regular(false, &LookParams::DEFAULT), lenses: Lenses, effects: super::super::GlassEffects::default() };
		let B = Presented { look: Look::regular(false, &LookParams { frost: 80.0, ..LookParams::DEFAULT }), ..A };
		let Same = A;
		assert!(Same == A && A != B);

	}

	fn idle_engine(Mode: CaptureMode) -> Engine {

		let (_tx, Rx) = crossbeam_channel::unbounded();
		let mut E = Engine::new(Rx);
		E.last_activity = Instant::now().checked_sub(QUIET_AFTER * 2).unwrap_or_else(Instant::now);
		E.mode = Mode;
		E

	}

	fn window_with_resting_lens(Hwnd: isize) -> Win {

		let mut W = Win::new(Hwnd, GlassOptions::window(true));
		W.visible = true;
		W.dirty = false;
		W.lenses.set(0, Some(super::super::LensSpec { key: 1, rect: [10.0, 10.0, 80.0, 30.0], clip: [0.0, 0.0, 200.0, 100.0], radius: 15.0 }), false);
		assert!(W.lenses.occupied() && !W.lenses.animating(), "the lens is placed and at rest");
		W

	}

	#[test]
	fn a_resting_lens_shortens_the_quiet_wait_only_where_a_command_cannot_end_it() {

		let TurnsASecond = |Ms: u32| 1000.0 / Ms as f64;
		for (Mode, Want) in [(CaptureMode::Session, QUIET_WAIT_MS), (CaptureMode::Affinity, 16u32)] {
			let mut E = idle_engine(Mode);
			E.wins.insert(1, window_with_resting_lens(1));
			assert_eq!(E.frame_wait_ms(), Want, "{Mode:?} with a lens at rest");
			println!("{Mode:?}, lens at rest, idle desktop: wait {} ms = {:.0} turns a second", E.frame_wait_ms(), TurnsASecond(E.frame_wait_ms()));
		}
		for Mode in [CaptureMode::Session, CaptureMode::Affinity] {
			let mut E = idle_engine(Mode);
			let mut W = Win::new(1, GlassOptions::window(true));
			W.visible = true;
			E.wins.insert(1, W);
			assert_eq!(E.frame_wait_ms(), QUIET_WAIT_MS);
		}
		let mut E = idle_engine(CaptureMode::Affinity);
		let mut W = window_with_resting_lens(1);
		W.visible = false;
		E.wins.insert(1, W);
		assert_eq!(E.frame_wait_ms(), QUIET_WAIT_MS);

	}

	#[test]
	fn the_short_waits_after_activity_and_while_a_lens_moves_are_unchanged() {

		let mut E = idle_engine(CaptureMode::Session);
		E.last_activity = Instant::now();
		E.wins.insert(1, window_with_resting_lens(1));
		assert_eq!(E.frame_wait_ms(), 8u32, "just after activity");
		E.last_activity = Instant::now().checked_sub(QUIET_AFTER * 2).unwrap_or_else(Instant::now);
		E.wins.get_mut(&1).unwrap().lenses.set(0, Some(super::super::LensSpec { key: 2, rect: [100.0, 10.0, 80.0, 30.0], clip: [0.0, 0.0, 200.0, 100.0], radius: 15.0 }), true);
		assert!(E.lens_active());
		assert_eq!(E.frame_wait_ms(), 0, "a sliding lens: the display paces the turn");

	}

	#[test]
	fn the_permission_check_is_not_made_on_the_engine_thread() {

		let mut E = idle_engine(CaptureMode::Session);
		let Now = E.last_access_check;
		let Due = Now + ACCESS_CHECK_EVERY;
		let NextDue = Due + ACCESS_CHECK_EVERY;
		let Timeout = Duration::from_secs(10);
		let Unexpected = || panic!("a second permission check started");
		assert!(E.access_tick(Now, Unexpected).is_none());
		assert!(E.access_job.is_none());

		let (Started, Worker) = crossbeam_channel::bounded(1);
		let (Release, Wait) = crossbeam_channel::bounded(1);
		let Check = move || {
			Started.send(std::thread::current().id()).unwrap();
			Wait.recv_timeout(Timeout).unwrap();
			Access::Not("withdrawn".into())
		};
		assert!(E.access_tick(Due, Check).is_none());
		assert_ne!(Worker.recv_timeout(Timeout).unwrap(), std::thread::current().id());
		assert!(E.access_job.is_some());
		assert!(E.access_tick(NextDue, Unexpected).is_none());
		Release.send(()).unwrap();

		let Deadline = Instant::now() + Timeout;
		let mut Reason = None;
		while E.access_job.is_some() && Instant::now() < Deadline {
			std::thread::sleep(Duration::from_millis(5));
			Reason = E.access_tick(NextDue, Unexpected);
		}
		assert_eq!(Reason.as_deref(), Some("withdrawn"));
		assert!(E.access_job.is_none());
		assert_eq!(E.last_access_check, Due);

	}

	fn geo_at(X: i32, Y: i32, W: u32, H: u32, Hmon: isize) -> WinGeo {
		WinGeo { x: X, y: Y, w: W, h: H, dpi: 96, square: false, maximized: false, round: 8.0, hmon: Hmon, also: [0; 2] }
	}

	#[test]
	fn only_maximized_windows_lose_refraction_and_keep_their_frost() {

		let mut Geo = geo_at(0, 0, 1920, 1080, 1);
		Geo.square = true;
		let P = LookParams::DEFAULT;
		assert_eq!(Geo.window_look(P, true), P);
		Geo.maximized = true;
		assert_eq!(Geo.window_look(P, false), P);
		assert_eq!(Geo.window_look(P, true), LookParams { refraction: 0.0, ..P });

	}

	fn settled_window(Hwnd: isize, Geo: WinGeo) -> Win {

		let mut W = Win::new(Hwnd, GlassOptions::window(true));
		W.visible = true;
		W.geo = Some(Geo);
		W.dirty = false;
		W.stale = false;
		let G = Geometry { w: Geo.w, h: Geo.h, origin: (Geo.x, Geo.y), scale: 1.0, radius_px: 8.0, cut_corners: false, shape: None, shadow: None, notch_ear: None };
		W.presented = Some(Presented { hash: 7, geo: G, look: Look::regular(true, &LookParams::DEFAULT), lenses: LensList::default(), effects: super::super::GlassEffects::default() });
		W

	}

	fn island(Hwnd: isize, Shape: [f32; 4]) -> Win {

		let Opts = GlassOptions { radius_px: Some(24.0), cut_corners: true, shape: Some(Shape), shadow: Some(Shadow::SOFT), ..GlassOptions::window(true) };
		let mut W = Win::new(Hwnd, Opts);
		W.visible = true;
		W.geo = Some(geo_at(100, 1300, 720, 96, 1));
		W

	}

	#[test]
	fn showing_an_island_between_visibility_polls_refreshes_its_frame_and_exclusion() {

		let mut E = idle_engine(CaptureMode::Session);
		for Hwnd in [1, 2] {
			E.wins.insert(Hwnd, settled_window(Hwnd, geo_at(0, 0, 400, 80, 1)));
			E.excl.attach(Hwnd);
			E.excl.set_visible(Hwnd, true);
		}
		let Version = E.excl.version();
		E.cover_due = false;
		E.command(Cmd::Shown { hwnd: 1 });
		let W = &E.wins[&1];
		assert!(W.dirty && W.stale && W.presented.is_none());
		assert!(E.cover_due);
		assert!(!E.wins[&2].dirty && E.wins[&2].presented.is_some());
		E.excl.set_visible(1, true);
		E.excl.set_visible(2, true);
		assert_eq!(E.excl.version(), Version + 1);

	}

	#[test]
	fn a_window_that_comes_into_view_is_drawn_at_once_from_a_fresh_backdrop_and_never_skipped() {

		let mut W = settled_window(1, geo_at(0, 0, 400, 300, 1));
		assert!(W.active());
		assert!(!W.set_covered(true), "going under other windows is not coming into view");
		assert!(W.covered && !W.active());
		assert!(!W.dirty && !W.stale && W.presented.is_some(), "being covered marks nothing and forgets nothing");
		assert!(!W.set_covered(true), "still covered: nothing");
		assert!(W.set_covered(false), "in view again");
		assert!(W.dirty && W.stale, "drawn again, from a new backdrop and not from the one it had");
		assert!(W.presented.is_none(), "and presented even if the loop guard remembers the same picture");
		assert!(!W.set_covered(false), "in view and still in view: nothing");

	}

	#[test]
	fn glass_that_is_covered_does_not_keep_the_engine_busy() {

		let mut E = idle_engine(CaptureMode::Session);
		let mut W = settled_window(1, geo_at(0, 0, 400, 300, 1));
		let Spec = |Key, X| Some(super::super::LensSpec { key: Key, rect: [X, 10.0, 80.0, 30.0], clip: [0.0, 0.0, 400.0, 300.0], radius: 15.0 });
		W.lenses.set(0, Spec(1, 10.0), false);
		W.lenses.set(0, Spec(2, 100.0), true);
		W.shape_changed = Some(Instant::now());
		E.wins.insert(1, W);
		assert!(E.lens_active() && E.shape_moving() && E.paced(), "an uncovered one does");
		E.wins.get_mut(&1).unwrap().covered = true;
		assert!(!E.lens_active() && !E.shape_moving() && !E.paced(), "a covered one does not");
		assert!(!E.wins.values().any(|W| W.active()));
		E.advance_lenses();
		assert!(E.wins.get(&1).unwrap().lens_tick.is_none(), "its lens is not stepped");
		E.last_activity = Instant::now().checked_sub(QUIET_AFTER * 2).unwrap_or_else(Instant::now);
		assert_eq!(E.frame_wait_ms(), QUIET_WAIT_MS);
		E.wins.get_mut(&1).unwrap().dirty = true;
		let Todo: Vec<isize> = E.wins.values().filter(|W| W.active() && W.dirty).map(|W| W.hwnd).collect();
		assert!(Todo.is_empty());

	}

	#[test]
	fn an_island_with_an_empty_shape_is_not_covered_and_its_real_shape_is_drawn_at_once() {

		let Geo = geo_at(100, 1300, 720, 96, 1);
		assert_eq!(glass_on_screen(&Geo, Some([0.0; 4])), None, "an empty shape shows nothing");
		assert_eq!(glass_on_screen(&Geo, Some([20.0, 10.0, 0.0, 48.0])), None);
		assert_eq!(glass_on_screen(&Geo, Some([20.0, 10.5, 300.0, 48.0])), Some(Rc::new(120, 1310, 420, 1359)), "a shape is rounded out to whole pixels");
		assert_eq!(glass_on_screen(&Geo, None), Some(Rc::new(100, 1300, 820, 1396)), "a window shows its client area");
		assert_eq!(glass_on_screen(&geo_at(0, 0, 0, 30, 1), None), None);

		let mut E = idle_engine(CaptureMode::Session);
		E.wins.insert(1, island(1, [0.0; 4]));
		E.wins.insert(2, settled_window(2, geo_at(0, 0, 400, 300, 1)));
		let AllCovered = BTreeMap::from([(1isize, true), (2isize, true)]);
		E.apply_cover(&AllCovered, Instant::now());
		assert!(!E.wins.get(&1).unwrap().covered, "an island with an empty shape is waiting for its shape, not hidden");
		assert!(E.wins.get(&2).unwrap().covered, "an ordinary window under others is");

		E.cover_due = false;
		E.command(Cmd::SetOptions { hwnd: 1, opts: GlassOptions { radius_px: Some(24.0), cut_corners: true, shape: Some([20.0, 10.0, 300.0, 48.0]), shadow: Some(Shadow::SOFT), ..GlassOptions::window(true) } });
		assert!(E.cover_due, "a glass that was nothing and is something now is looked at at once");
		E.cover_due = false;
		E.apply_cover(&AllCovered, Instant::now());
		assert!(E.wins.get(&1).unwrap().covered, "and a glass with an area that is under others is covered, as any");

	}

	#[test]
	fn a_shape_that_moves_in_a_covered_window_asks_for_a_new_look_at_the_z_order() {

		let mut E = idle_engine(CaptureMode::Session);
		E.wins.insert(1, island(1, [20.0, 10.0, 300.0, 48.0]));
		let Moved = |X: f32| GlassOptions { radius_px: Some(24.0), cut_corners: true, shape: Some([X, 10.0, 300.0, 48.0]), shadow: Some(Shadow::SOFT), ..GlassOptions::window(true) };
		E.cover_due = false;
		E.command(Cmd::SetOptions { hwnd: 1, opts: Moved(30.0) });
		assert!(!E.cover_due, "a shape that moves in a window in view: the walk is not made per animation frame");
		E.wins.get_mut(&1).unwrap().covered = true;
		E.command(Cmd::SetOptions { hwnd: 1, opts: Moved(40.0) });
		assert!(E.cover_due, "a covered window whose glass moved may be in view now");
		E.cover_due = false;
		E.command(Cmd::SetOptions { hwnd: 1, opts: Moved(40.0) });
		assert!(!E.cover_due, "the same options again: nothing");

	}

	#[test]
	fn the_z_order_is_looked_at_often_while_any_glass_is_covered_whatever_else_is_in_view() {

		let mut E = idle_engine(CaptureMode::Session);
		E.wins.insert(1, island(1, [20.0, 10.0, 300.0, 48.0]));
		E.wins.insert(2, settled_window(2, geo_at(0, 0, 400, 300, 1)));
		assert_eq!(E.cover_interval(), COVER_EVERY, "everything in view: no hurry");
		E.wins.get_mut(&2).unwrap().covered = true;
		assert_eq!(E.cover_interval(), COVER_POLL, "one covered window while the island is in view: the short interval");
		assert!(COVER_POLL <= Duration::from_millis(100));
		E.wins.get_mut(&2).unwrap().visible = false;
		assert_eq!(E.cover_interval(), COVER_EVERY, "a hidden window is not covered, it is waited for as before");

	}

	#[test]
	fn covering_a_window_and_waking_its_capture_never_change_the_state_it_reports() {

		let (Running, Starting) = (0x7e57_0001isize, 0x7e57_0002isize);
		{
			let mut St = super::super::states();
			St.insert(Running, GlassState::Running);
			St.insert(Starting, GlassState::Starting);
		}
		let mut E = idle_engine(CaptureMode::Session);
		E.wins.insert(Running, settled_window(Running, geo_at(0, 0, 400, 300, 1)));
		let mut NeverDrawn = settled_window(Starting, geo_at(500, 0, 400, 300, 1));
		NeverDrawn.presented = None;
		E.wins.insert(Starting, NeverDrawn);
		let Answer = BTreeMap::from([(Running, true), (Starting, true)]);
		let States = || (super::super::state(Running), super::super::state(Starting));
		for Round in 0..3 {
			E.apply_cover(&Answer, Instant::now());
			E.sync_monitors();
			assert!(E.wins.values().all(|w| w.covered), "round {Round}");
			assert_eq!(States(), (GlassState::Running, GlassState::Starting), "covered, round {Round}");
			E.apply_cover(&BTreeMap::new(), Instant::now());
			assert!(E.wins.values().all(|w| !w.covered));
			assert_eq!(States(), (GlassState::Running, GlassState::Starting), "in view again, round {Round}");
		}
		super::super::forget(Running);
		super::super::forget(Starting);

	}

	#[test]
	fn a_session_that_cannot_be_opened_again_is_tried_again_before_the_process_gives_the_backend_up() {

		let T0 = Instant::now();
		let mut R = Reopen::default();
		assert!(R.due(1, T0), "nothing failed yet");
		assert_eq!(R.failed(1, T0), Retry::Later);
		assert!(!R.due(1, T0 + Duration::from_millis(900)), "paused for a second");
		assert!(R.due(1, T0 + Duration::from_secs(1)));
		assert!(R.due(2, T0), "another monitor is not held back");
		let T1 = T0 + Duration::from_secs(1);
		assert_eq!(R.failed(1, T1), Retry::Later);
		assert!(!R.due(1, T1 + Duration::from_millis(1900)) && R.due(1, T1 + Duration::from_secs(2)), "then two seconds");
		let T2 = T1 + Duration::from_secs(2);
		assert_eq!(R.failed(1, T2), Retry::Later);
		assert!(!R.due(1, T2 + Duration::from_millis(4900)) && R.due(1, T2 + Duration::from_secs(5)), "then five");
		assert_eq!(R.failed(1, T2 + Duration::from_secs(5)), Retry::GiveUp, "the fourth in a row is a real failure");
		assert!(R.due(1, T2 + Duration::from_secs(5)), "and the count starts again");
		assert_eq!(R.failed(3, T0), Retry::Later);
		assert_eq!(R.failed(3, T0 + Duration::from_secs(1)), Retry::Later);
		R.opened(3);
		assert!(R.due(3, T0));
		assert_eq!(R.failed(3, T0), Retry::Later);
		assert_eq!(R.failed(3, T0 + Duration::from_secs(1)), Retry::Later);
		assert_eq!(R.failed(3, T0 + Duration::from_secs(3)), Retry::Later, "three failures are still not enough after a success");

	}

	#[test]
	fn a_picture_that_touches_no_glass_is_not_activity() {

		let Mon = RECT { left: 0, top: 0, right: 2560, bottom: 1440 };
		let mut E = idle_engine(CaptureMode::Session);
		E.wins.insert(1, settled_window(1, geo_at(1000, 500, 400, 300, 7)));
		let Far = Dirty::Rects(vec![RECT { left: 10, top: 10, right: 40, bottom: 30 }]);
		let Near = Dirty::Rects(vec![RECT { left: 1100, top: 600, right: 1120, bottom: 620 }]);
		let Quiet = |E: &mut Engine| E.last_activity = Instant::now().checked_sub(QUIET_AFTER * 2).unwrap_or_else(Instant::now);
		assert!(E.last_activity.elapsed() > QUIET_AFTER);
		assert!(!E.note_fresh(7, Mon, &Far));
		assert!(E.last_activity.elapsed() > QUIET_AFTER, "a change elsewhere on the monitor leaves the quiet clock running");
		assert_eq!(E.frame_wait_ms(), QUIET_WAIT_MS);
		assert!(!E.wins.get(&1).unwrap().dirty && !E.wins.get(&1).unwrap().stale, "and the window is not drawn again");
		assert!(!E.note_fresh(7, Mon, &Dirty::none()));
		assert!(!E.note_fresh(9, Mon, &Near));
		Quiet(&mut E);
		assert!(E.note_fresh(7, Mon, &Near), "a change under the window is");
		assert!(E.last_activity.elapsed() < QUIET_AFTER);
		let W = E.wins.get(&1).unwrap();
		assert!(W.dirty && W.stale, "and the window is drawn again from a new backdrop");
		Quiet(&mut E);
		assert!(E.note_fresh(7, Mon, &Dirty::All));
		Quiet(&mut E);
		E.wins.get_mut(&1).unwrap().covered = true;
		assert!(!E.note_fresh(7, Mon, &Dirty::All));
		assert!(E.last_activity.elapsed() > QUIET_AFTER);

	}

	#[test]
	fn a_parked_capture_is_known_as_parked_until_it_is_wanted_again() {

		let T0 = Instant::now();
		let Grace = Duration::from_secs(5);
		let mut P = Parking::default();
		let Want = |Ks: &[isize]| Ks.iter().copied().collect::<BTreeSet<_>>();
		assert!(!P.is_parked(1));
		P.update(&[1], &Want(&[]), T0, Grace);
		assert!(P.is_parked(1), "no glass is seen on it: parked");
		P.update(&[1], &Want(&[]), T0 + Duration::from_secs(1), Grace);
		assert!(P.is_parked(1));
		let C = P.update(&[1], &Want(&[1]), T0 + Duration::from_secs(2), Grace);
		assert_eq!(C.resumed, vec![1]);
		assert!(!P.is_parked(1), "wanted again: resumed, no longer parked");
		P.update(&[1], &Want(&[]), T0 + Duration::from_secs(3), Grace);
		P.update(&[1], &Want(&[]), T0 + Duration::from_secs(9), Grace);
		assert!(!P.is_parked(1), "closed after the grace time: nothing is kept");

	}

	#[test]
	fn a_session_is_kept_for_the_grace_time_then_closed_and_one_that_comes_back_is_not_trusted() {

		let T0 = Instant::now();
		let Grace = Duration::from_secs(5);
		let mut P = Parking::default();
		let Want = |Ks: &[isize]| Ks.iter().copied().collect::<BTreeSet<_>>();
		let Nothing = ParkChange::default();
		assert_eq!(P.update(&[1, 2], &Want(&[1, 2]), T0, Grace), Nothing);
		assert_eq!(P.update(&[1, 2], &Want(&[1]), T0 + Duration::from_secs(1), Grace), Nothing);
		assert_eq!(P.update(&[1, 2], &Want(&[1]), T0 + Duration::from_millis(5900), Grace), Nothing, "4.9 s: still kept");
		let C = P.update(&[1, 2], &Want(&[1, 2]), T0 + Duration::from_millis(5950), Grace);
		assert_eq!(C, ParkChange { resumed: vec![2], expired: vec![] });
		assert_eq!(P.update(&[1, 2], &Want(&[1]), T0 + Duration::from_secs(10), Grace), Nothing);
		assert_eq!(P.update(&[1, 2], &Want(&[1]), T0 + Duration::from_secs(14), Grace), Nothing);
		let C = P.update(&[1, 2], &Want(&[1]), T0 + Duration::from_secs(15), Grace);
		assert_eq!(C, ParkChange { resumed: vec![], expired: vec![2] });
		assert_eq!(P.update(&[1], &Want(&[1]), T0 + Duration::from_secs(16), Grace), Nothing);
		assert_eq!(P.update(&[1], &Want(&[]), T0 + Duration::from_secs(20), Grace), Nothing);
		let C = P.update(&[1], &Want(&[]), T0 + Duration::from_secs(25), Grace);
		assert_eq!(C.expired, vec![1]);
		assert_eq!(P.update(&[], &Want(&[]), T0 + Duration::from_secs(40), Grace), Nothing);

	}

	#[test]
	fn a_session_that_is_used_again_after_a_pause_never_draws_from_the_frames_queued_before_it() {

		let _quiet = crate::TEST_QUIET.lock().unwrap_or_else(|P| P.into_inner());
		let _apartment = super::super::check::enter_apartment();
		match super::super::check::probe_resume(Duration::from_millis(1500), Duration::from_millis(1500), (0, 0)) {
			Err(E) => println!("not run: {E}"),
			Ok(R) => {
				println!("{R:?}");
				if !R.frame_was_queued {
					println!("the capture service made no frame for the forced list: nothing to test");
					return;
				}
				assert!(!R.ready_right_after, "the mirror must not be ready before a picture made after the resume is in");
				assert!(!R.old_frame_accepted, "a frame queued before the pause was taken as the picture");
				assert!(R.fresh_ms.is_some_and(|ms| ms < 1000.0), "a new picture must follow the resume at once: {:?}", R.fresh_ms);
			}
		}

	}

	#[test]
	fn a_frozen_window_is_not_worked_for_and_a_thawed_one_is_drawn_at_once_from_a_fresh_backdrop() {

		let mut E = idle_engine(CaptureMode::Session);
		let mut W = settled_window(1, geo_at(0, 0, 400, 300, 1));
		W.freezable = true;
		W.had_picture = true;
		E.wins.insert(1, W);
		assert!(E.active_set().contains(&1));
		assert!(!E.wins.get_mut(&1).unwrap().set_frozen(true), "freezing is not thawing");
		let W = E.wins.get(&1).unwrap();
		assert!(W.frozen && !W.active(), "frozen glass is not worked for");
		assert!(!W.dirty && !W.stale && W.presented.is_some(), "freezing forgets nothing: the picture on the screen stays");
		assert!(E.active_set().is_empty() && !E.paced() && !E.shape_moving());
		assert!(!E.wins.get_mut(&1).unwrap().set_frozen(true), "still frozen: nothing");
		assert!(E.wins.get_mut(&1).unwrap().set_frozen(false), "thawed");
		let W = E.wins.get(&1).unwrap();
		assert!(W.dirty && W.stale && W.presented.is_none() && W.active(), "drawn from a fresh backdrop, and presented whatever the loop guard remembers");
		assert!(!E.wins.get_mut(&1).unwrap().set_frozen(false), "thawed and still thawed: nothing");

	}

	#[test]
	fn only_a_marked_window_with_a_picture_is_to_freeze() {

		let mut E = idle_engine(CaptureMode::Session);
		E.command(Cmd::Attach { hwnd: 1, opts: GlassOptions::window(true) });
		assert!(!E.wins[&1].freezable, "no window freezes unless the app says so (a dock island, a menu)");
		E.command(Cmd::Freezable { hwnd: 1, on: true });
		assert!(E.wins[&1].freezable);
		E.command(Cmd::Freezable { hwnd: 1, on: false });
		assert!(!E.wins[&1].freezable);
		E.command(Cmd::Freezable { hwnd: 99, on: true });
		assert!(!E.wins.contains_key(&99));
		E.command(Cmd::CareChanged);

	}

	#[test]
	fn the_quiet_wait_is_longer_while_no_glass_is_in_front() {

		let mut E = idle_engine(CaptureMode::Session);
		let mut A = settled_window(1, geo_at(0, 0, 400, 300, 1));
		A.care = Care::Behind;
		E.wins.insert(1, A);
		assert!(E.none_in_front());
		assert_eq!(E.frame_wait_ms(), 100, "twice the 50 ms of a quiet desktop with something in front");
		let mut B = settled_window(2, geo_at(500, 0, 400, 300, 1));
		B.care = Care::Front;
		E.wins.insert(2, B);
		assert!(!E.none_in_front());
		assert_eq!(E.frame_wait_ms(), QUIET_WAIT_MS);
		E.wins.get_mut(&2).unwrap().covered = true;
		assert!(E.none_in_front());
		E.wins.get_mut(&1).unwrap().visible = false;
		assert!(!E.none_in_front());
		let mut E = idle_engine(CaptureMode::Session);
		let mut A = settled_window(1, geo_at(0, 0, 400, 300, 1));
		A.care = Care::Behind;
		E.wins.insert(1, A);
		E.last_activity = Instant::now();
		assert_eq!(E.frame_wait_ms(), QUIET_WAIT_MS);
		let mut B = settled_window(2, geo_at(500, 0, 400, 300, 1));
		B.care = Care::Front;
		E.wins.insert(2, B);
		E.last_activity = Instant::now();
		assert_eq!(E.frame_wait_ms(), 8u32);
		let mut D = idle_engine(CaptureMode::Affinity);
		let mut A = settled_window(1, geo_at(0, 0, 400, 300, 1));
		A.care = Care::Behind;
		D.wins.insert(1, A);
		D.last_activity = Instant::now();
		assert_eq!(D.frame_wait_ms(), 8u32);

	}

	#[test]
	fn the_idle_clock_runs_only_for_a_window_that_is_not_worked_for() {

		let mut E = idle_engine(CaptureMode::Session);
		E.wins.insert(1, settled_window(1, geo_at(0, 0, 400, 300, 1)));
		let T0 = Instant::now();
		E.trim_idle(T0);
		assert_eq!(E.wins[&1].idle_since, None, "a window that is worked for is never idle");
		E.wins.get_mut(&1).unwrap().covered = true;
		E.trim_idle(T0);
		assert_eq!(E.wins[&1].idle_since, Some(T0));
		E.trim_idle(T0 + Duration::from_secs(3));
		assert_eq!(E.wins[&1].idle_since, Some(T0), "the clock keeps its start");
		E.wins.get_mut(&1).unwrap().covered = false;
		E.trim_idle(T0 + Duration::from_secs(4));
		assert_eq!(E.wins[&1].idle_since, None, "seen again: the clock starts over");

	}

	#[test]
	fn a_window_behind_another_is_held_to_its_own_rate_and_the_loop_wakes_for_it() {

		let mut E = idle_engine(CaptureMode::Session);
		E.last_activity = Instant::now();
		let mut Behind = settled_window(1, geo_at(0, 0, 400, 300, 1));
		Behind.care = Care::Behind;
		Behind.dirty = true;
		Behind.stale = true;
		Behind.last_draw = Some(Instant::now());
		E.wins.insert(1, Behind);
		let Held = E.draw_wait().expect("a window that drew a moment ago waits");
		assert!(Held <= Duration::from_millis(50) && Held > Duration::ZERO, "{Held:?}");
		assert!(E.frame_wait_ms() <= 50, "the turn does not wait past the moment the window may draw: {}", E.frame_wait_ms());
		E.wins.get_mut(&1).unwrap().last_draw = Some(Instant::now() - Duration::from_millis(60));
		assert_eq!(E.draw_wait(), None);
		let W = E.wins.get_mut(&1).unwrap();
		W.last_draw = Some(Instant::now());
		W.care = Care::Front;
		assert_eq!(E.draw_wait(), None);
		let W = E.wins.get_mut(&1).unwrap();
		W.care = Care::Behind;
		W.stale = false;
		assert_eq!(E.draw_wait(), None);

	}

	#[test]
	fn a_window_whose_shape_is_moving_is_not_held_back_and_is_again_once_the_shape_rests() {

		let mut E = idle_engine(CaptureMode::Session);
		E.last_activity = Instant::now();
		let mut Behind = settled_window(1, geo_at(0, 0, 400, 300, 1));
		Behind.care = Care::Behind;
		Behind.dirty = true;
		Behind.stale = true;
		Behind.last_draw = Some(Instant::now());
		E.wins.insert(1, Behind);
		let Gap = rest::gap_for(rest::BEHIND_FPS);
		assert!(E.draw_wait().is_some() && !E.wins[&1].draw_due(Instant::now(), Gap), "held: it drew a moment ago");
		E.command(Cmd::SetOptions { hwnd: 1, opts: GlassOptions { shape: Some([0.0, 10.0, 400.0, 40.0]), ..GlassOptions::window(true) } });
		let W = &E.wins[&1];
		assert!(W.dirty && W.stale && W.care == Care::Behind);
		assert!(W.draw_due(Instant::now(), Gap), "its shape is moving: drawn now");
		assert_eq!(E.draw_wait(), None, "and the loop does not wait for its gap");
		let W = E.wins.get_mut(&1).unwrap();
		W.shape_changed = Some(Instant::now() - SHAPE_ACTIVE - Duration::from_millis(1));
		W.dirty = true;
		W.last_draw = Some(Instant::now());
		assert!(!E.wins[&1].draw_due(Instant::now(), Gap));
		assert!(E.draw_wait().is_some());

	}

	#[test]
	fn a_window_that_moves_is_in_front_for_a_moment_and_a_frozen_one_thaws() {

		let Now = Instant::now();
		let mut W = settled_window(1, geo_at(0, 0, 400, 300, 1));
		W.care = Care::Behind;
		W.dirty = false;
		W.stale = false;
		W.last_draw = Some(Now);
		let Before = W.care;
		assert_eq!(Before, Care::Behind);
		W.restale();
		assert!(!rest::draw_due(W.care, W.stale, Some(Duration::from_millis(5)), rest::gap_for(rest::BEHIND_FPS)));
		W.geometry_changed(geo_at(10, 0, 500, 300, 1), Now);
		assert_eq!(W.care, Care::Front);
		assert!(W.dirty && W.stale && !W.covered);
		assert_eq!(W.geo, Some(geo_at(10, 0, 500, 300, 1)));
		assert!(rest::draw_due(W.care, W.stale, Some(Duration::from_millis(5)), rest::gap_for(rest::BEHIND_FPS)), "drawn at once, not at the slow rate");
		let (Facts, _) = rest::facts_of(0, 0, 0, W.last_front, Now + Duration::from_millis(100), false, true);
		assert_eq!(rest::care(&Facts), Care::Front);
		let (Facts, _) = rest::facts_of(0, 0, 0, W.last_front, Now + rest::HOLD, false, true);
		assert_eq!(rest::care(&Facts), Care::Behind, "and not for ever");
		let mut F = settled_window(2, geo_at(0, 0, 400, 300, 1));
		F.freezable = true;
		F.had_picture = true;
		F.set_frozen(true);
		F.care = Care::Frozen;
		assert!(!F.active());
		F.geometry_changed(geo_at(0, 0, 600, 300, 1), Now);
		assert!(F.active() && !F.frozen && F.care == Care::Front);
		assert!(F.presented.is_none(), "presented whatever the loop guard remembers");

	}

	#[test]
	fn the_idle_sleep_depends_on_what_can_wake_the_loop() {

		assert_eq!(idle_wait(true, false, true), COVER_POLL, "covered: nothing tells when it comes into view");
		assert_eq!(idle_wait(true, true, true), COVER_POLL);
		assert_eq!(idle_wait(false, true, true), FROZEN_NET, "frozen: an event thaws it");
		assert_eq!(idle_wait(false, true, false), COVER_POLL, "no event: it is looked at on a clock, as before");
		assert_eq!(idle_wait(false, false, true), IDLE_WAIT);
		assert_eq!(idle_wait(false, false, false), IDLE_WAIT);
		assert!(FROZEN_NET > COVER_POLL && FROZEN_NET <= Duration::from_secs(2));

	}

	#[test]
	fn the_wake_counters_report_per_second_after_the_period_and_start_over() {

		let T0 = Instant::now();
		let mut T = Turns::default();
		assert!(T.report(T0).is_none(), "the first look only starts the clock");
		T.turns = 500;
		T.frames = 10;
		T.no_frame = 20;
		T.timeouts = 5;
		*T.commands.entry("care").or_default() += 5;
		assert!(T.report(T0 + Duration::from_secs(1)).is_none(), "too early");
		let Line = T.report(T0 + STATS_EVERY).expect("due");
		assert!(Line.contains("100 turns/s"), "{Line}");
		assert!(Line.contains("1.0 commands/s (care 1.0)"), "{Line}");
		assert!(Line.contains("2.0 frame waits/s ended by a frame, 4.0 ended without one, 1.0 command waits/s"), "{Line}");
		assert_eq!(T.turns, 0);
		assert!(T.commands.is_empty());
		assert!(T.report(T0 + STATS_EVERY + Duration::from_secs(1)).is_none());

	}

	#[test]
	fn a_command_is_counted_by_name_and_a_care_change_changes_nothing_else() {

		let mut E = idle_engine(CaptureMode::Session);
		E.command(Cmd::CareChanged);
		E.command(Cmd::CareChanged);
		E.command(Cmd::LookChanged);
		assert_eq!(E.turns.commands.get("care"), Some(&2));
		assert_eq!(E.turns.commands.get("look"), Some(&1));

	}

	#[test]
	fn a_destroyed_window_fails_target_creation_with_e_invalidarg() {

		use windows::Win32::Foundation::{E_INVALIDARG, LPARAM, LRESULT, WPARAM};
		use windows::Win32::System::LibraryLoader::GetModuleHandleW;
		use windows::Win32::UI::WindowsAndMessaging::{
			CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
			WS_POPUP,
		};
		use windows::core::w;

		unsafe extern "system" fn wndproc(Hwnd: HWND, Msg: u32, Wp: WPARAM, Lp: LPARAM) -> LRESULT {
			unsafe { DefWindowProcW(Hwnd, Msg, Wp, Lp) }
		}

		let Ok(gpu) = (unsafe { Gpu::offscreen(true) }) else { return };
		let Ok(Dxgi) = gpu.dev.cast::<IDXGIDevice>() else { return };
		let Ok(Dcomp): windows::core::Result<IDCompositionDevice> = (unsafe { DCompositionCreateDevice(&Dxgi) }) else { return };
		let Inst = unsafe { GetModuleHandleW(None) }.unwrap();
		let Class = w!("fw-glass-destroyed-target-test");
		let Wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: Inst.into(), lpszClassName: Class, ..Default::default() };
		unsafe { RegisterClassW(&Wc) };

		let H = unsafe {
			CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, Class, w!(""), WS_POPUP, 0, 0, 100, 100, None, None, Some(Inst.into()), None)
		}
		.unwrap();
		unsafe {
			let _ = DestroyWindow(H);
		}
		assert!(!unsafe { IsWindow(Some(H)) }.as_bool());
		let Failure = unsafe { Dcomp.CreateTargetForHwnd(H, false) }.expect_err("destroyed HWND must not accept a composition target");
		assert_eq!(Failure.code(), E_INVALIDARG);

	}

	#[test]
	fn a_draw_error_on_a_destroyed_window_drops_it_quietly_without_marking_failed() {

		let (Gone, Live) = (0x7e57_0011isize, 0x7e57_0012isize);
		{
			let mut St = super::super::states();
			St.insert(Gone, GlassState::Starting);
			St.insert(Live, GlassState::Starting);
		}
		let mut E = idle_engine(CaptureMode::Session);
		let Facts = DwmFacts { at: Instant::now(), cloaked: false, round: 8.0 };
		for Hwnd in [Gone, Live] {
			E.wins.insert(Hwnd, settled_window(Hwnd, geo_at(0, 0, 200, 100, 1)));
			E.excl.attach(Hwnd);
			E.dwm.insert(Hwnd, Facts);
		}

		E.handle_window_draw_error(Gone, "creating the composition target: The parameter is incorrect. (0x80070057)", false);
		assert!(!E.wins.contains_key(&Gone));
		assert!(!E.dwm.contains_key(&Gone));
		assert_eq!(super::super::state(Gone), GlassState::Off, "a gone window is forgotten, not marked failed");

		E.handle_window_draw_error(Live, "creating the composition target: real error", true);
		assert!(!E.wins.contains_key(&Live));
		assert_eq!(super::super::state(Live), GlassState::Failed("creating the composition target: real error".into()));
		super::super::forget(Live);

	}
}

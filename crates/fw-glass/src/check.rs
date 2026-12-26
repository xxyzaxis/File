use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::{D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};

use super::capture::{MonError, Monitor, Pumped, locate};
use super::engine::Apartment;
use super::gpu::Gpu;
use super::wgc::{self, Exclusion};

pub struct Report {
	pub width: u32,
	pub height: u32,
	pub bgra: Vec<u8>,
	pub monitor: (i32, i32, i32, i32),
	pub open: Duration,
	pub list_call: Duration,
	pub first_image: Duration,
	pub frames: u32,
	pub reported: Option<usize>,
}

fn why(E: MonError) -> String {
	match E {
		MonError::Device(S) | MonError::Monitor(S) | MonError::Backend(S) => S,
	}
}

pub struct ApartmentGuard(#[allow(dead_code)] Apartment);

pub fn enter_apartment() -> ApartmentGuard {
	ApartmentGuard(Apartment::enter())
}

pub fn run(Excluded: &[isize], MaxWait: Duration, MonitorAt: (i32, i32)) -> Result<Report, String> {
	unsafe {
		SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
		if let Some(W) = wgc::access().why_not() {
			return Err(format!("not opened: {W}"));
		}
		let Hmon = MonitorFromPoint(POINT { x: MonitorAt.0, y: MonitorAt.1 }, MONITOR_DEFAULTTOPRIMARY).0 as isize;
		let Loc = locate(Hmon).map_err(|E| format!("the monitor is not among the DXGI outputs: {E}"))?;
		let G = Gpu::on_adapter(&Loc.adapter).map_err(|E| format!("the D3D11 device: {E}"))?;

		let T0 = Instant::now();
		let mut Mon = Monitor::open_session(&G, Hmon, wgc::Power::Mains)?;
		let Open = T0.elapsed();
		log::info!("glass: screen capture through a Windows.Graphics.Capture session (manual check)");

		let mut Ex = Exclusion::default();
		for &H in Excluded {
			Ex.attach(H);
			Ex.set_visible(H, true);
		}
		let Start = Instant::now();
		let (mut Frames, mut FirstImage) = (0u32, None);
		while Start.elapsed() < MaxWait && FirstImage.is_none() {
			match Mon.pump(&G, 50, &Ex, None, &[]).map_err(why)? {
				Pumped::Waited { frame: Frame, image: Image, .. } => {
					Frames += Frame as u32;
					if Image {
						FirstImage = Some(Start.elapsed());
					}
				}
				Pumped::NoWait => {}
			}
		}
		let FirstImage = FirstImage.ok_or("no picture made with the exclusion list arrived in time (a static screen sends no frame by itself)")?;
		let (ListCall, Reported) = match &Mon {
			Monitor::Session(S) => (S.last_set_time, S.reported_list().map(|L| L.len())),
			Monitor::Dup(_) => (Duration::ZERO, None),
		};
		let M = Mon.mirror().ok_or("no mirror")?;
		let mut D = D3D11_TEXTURE2D_DESC::default();
		M.tex.GetDesc(&mut D);
		D.Usage = D3D11_USAGE_STAGING;
		D.BindFlags = 0;
		D.MiscFlags = 0;
		D.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
		let mut Staging = None;
		G.dev.CreateTexture2D(&D, None, Some(&mut Staging)).map_err(|E| format!("staging texture: {E}"))?;
		let Staging = Staging.ok_or("no staging texture")?;
		G.ctx.CopyResource(&Staging, &M.tex);
		let mut Map = D3D11_MAPPED_SUBRESOURCE::default();
		G.ctx.Map(&Staging, 0, D3D11_MAP_READ, 0, Some(&mut Map)).map_err(|E| format!("reading the mirror back: {E}"))?;
		let (W, H) = (D.Width as usize, D.Height as usize);
		let mut Bgra = vec![0u8; W * H * 4];
		for Y in 0..H {
			let Row = std::slice::from_raw_parts((Map.pData as *const u8).add(Y * Map.RowPitch as usize), W * 4);
			Bgra[Y * W * 4..(Y + 1) * W * 4].copy_from_slice(Row);
		}
		G.ctx.Unmap(&Staging, 0);
		let R = Mon.rect();
		Ok(Report { width: D.Width, height: D.Height, bgra: Bgra, monitor: (R.left, R.top, R.right, R.bottom), open: Open, list_call: ListCall, first_image: FirstImage, frames: Frames, reported: Reported })
	}
}

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Graphics::Dxgi::{DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter3};
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThread, GetThreadTimes};
use windows::core::Interface;

use super::geom::Rc;
use super::gpu::{Geometry, Region, Renderer, glass_pass, offscreen_target, prep, region_pad};
use super::wgc::{Power, SessionMonitor};

#[derive(Clone, Copy, Debug)]
pub enum ProbeInterval {
	Refresh,
	Policy { on_battery: bool },
	Millis(f64),
}

#[derive(Clone, Debug)]
pub struct ProbeOpts {
	pub secs: f64,
	pub wait_ms: u32,
	pub interval: ProbeInterval,
	pub buffers: i32,
	pub window: Option<(i32, i32, u32, u32)>,
	pub drive_ms: Option<f64>,
	pub switch_power_at_half: bool,
	pub monitor_at: (i32, i32),
	pub hook: Option<fn(&'static str)>,
}

#[derive(Clone, Debug, Default)]
pub struct ProbeReport {
	pub wall: Duration,
	pub thread_cpu: Duration,
	pub thread_cycles: u64,
	pub process_cycles: u64,
	pub turns: u32,
	pub arrived: u64,
	pub frames: u32,
	pub images: u32,
	pub prepared: u32,
	pub presented: u32,
	pub skipped: u32,
	pub frames_first_half: u32,
	pub frames_second_half: u32,
	pub interval_ms: Option<f64>,
	pub interval_ms_after: Option<f64>,
	pub vram: [u64; 2],
	pub monitor: (i32, i32, i32, i32),
}

#[link(name = "kernel32")]
unsafe extern "system" {
	fn QueryThreadCycleTime(thread: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
	fn QueryProcessCycleTime(process: *mut std::ffi::c_void, cycles: *mut u64) -> i32;
}

fn cycles() -> (u64, u64) {
	unsafe {
		let (mut T, mut P) = (0u64, 0u64);
		QueryThreadCycleTime(GetCurrentThread().0, &mut T);
		QueryProcessCycleTime(GetCurrentProcess().0, &mut P);
		(T, P)
	}
}

pub fn cycles_per_second(Ms: u64) -> f64 {

	let (C0, _) = cycles();
	let T0 = Instant::now();
	while T0.elapsed() < Duration::from_millis(Ms) {
		std::hint::spin_loop();
	}
	let (C1, _) = cycles();
	(C1 - C0) as f64 / T0.elapsed().as_secs_f64()

}

fn thread_cpu() -> Duration {
	unsafe {
		let (mut C, mut E, mut K, mut U) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
		let _ = GetThreadTimes(GetCurrentThread(), &mut C, &mut E, &mut K, &mut U);
		let T = |F: FILETIME| ((F.dwHighDateTime as u64) << 32) | F.dwLowDateTime as u64;
		Duration::from_nanos((T(K) + T(U)) * 100)
	}
}

unsafe fn vram(Adapter: &windows::Win32::Graphics::Dxgi::IDXGIAdapter1) -> u64 {

	let mut Info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
	match Adapter.cast::<IDXGIAdapter3>().and_then(|A| A.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut Info)) {
		Ok(()) => Info.CurrentUsage,
		Err(_) => 0,
	}

}

pub fn probe(Opts: &ProbeOpts) -> Result<ProbeReport, String> {
	unsafe {
		SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
		if let Some(W) = wgc::access().why_not() {
			return Err(format!("not opened: {W}"));
		}
		let Hmon = MonitorFromPoint(POINT { x: Opts.monitor_at.0, y: Opts.monitor_at.1 }, MONITOR_DEFAULTTOPRIMARY).0 as isize;
		let Loc = locate(Hmon).map_err(|E| format!("the monitor is not among the DXGI outputs: {E}"))?;
		let gpu = Gpu::on_adapter(&Loc.adapter).map_err(|E| format!("the D3D11 device: {E}"))?;
		let R = Renderer::new(gpu, false)?;
		let mut Rep = ProbeReport { vram: [vram(&Loc.adapter), 0], ..Default::default() };

		let mut Mon = SessionMonitor::open_with(&R.g, Hmon, Power::Mains, Opts.buffers)?;
		match Opts.interval {
			ProbeInterval::Policy { on_battery: OnBattery } => {
				Mon.retune(if OnBattery { Power::Battery } else { Power::Mains });
			}
			ProbeInterval::Refresh => Mon.set_interval_ticks(wgc::refresh_period_ticks(Mon.hz())),
			ProbeInterval::Millis(Ms) => Mon.set_interval_ticks((Ms * 10_000.0) as i64),
		}
		Rep.interval_ms = Mon.reported_interval().map(|T| T as f64 / 1e4);
		Rep.monitor = (Mon.rect.left, Mon.rect.top, Mon.rect.right, Mon.rect.bottom);

		let mut Emu = None;
		if let Some((X, Y, W, H)) = Opts.window {
			let Pad = region_pad(1.0);
			let region = Region::new(&R.g, W, H, Pad).map_err(|E| format!("region: {E}"))?;
			let Rtv = offscreen_target(&R.g, W, H).map_err(|E| format!("target: {E}"))?;
			let Geo = Geometry { w: W, h: H, origin: (X, Y), scale: 1.0, radius_px: 8.0, cut_corners: false, shape: None, shadow: None, notch_ear: None };
			Emu = Some((region, Rtv, Geo, (X, Y, W, H)));
		}
		let Look = super::gpu::Look::regular(true, &super::look());

		let mut Ex = Exclusion::default();
		let (mut Stale, mut LastHash) = (true, None::<u64>);
		if let Some(H) = Opts.hook {
			H("opened");
		}
		let Start = Instant::now();
		let Cpu0 = thread_cpu();
		let Cyc0 = cycles();
		let Arrived0 = Mon.arrived();
		let Half = Duration::from_secs_f64(Opts.secs / 2.0);
		let mut Switched = false;
		let mut NextDrive = Instant::now();
		while Start.elapsed() < Duration::from_secs_f64(Opts.secs) {
			if let Some(Ms) = Opts.drive_ms
				&& Instant::now() >= NextDrive
			{
				Ex.nudge();
				NextDrive = Instant::now() + Duration::from_secs_f64(Ms / 1000.0);
			}
			if Opts.switch_power_at_half && !Switched && Start.elapsed() >= Half {
				Switched = true;
				Mon.retune(Power::Battery);
				Rep.interval_ms_after = Mon.reported_interval().map(|T| T as f64 / 1e4);
			}
			Rep.turns += 1;
			match Mon.pump(&R.g, Opts.wait_ms, &Ex, None, &[]).map_err(why)? {
				Pumped::Waited { frame: Frame, image: Image, dirty: Dirty } => {
					if Frame {
						Rep.frames += 1;
						if Switched {
							Rep.frames_second_half += 1;
						} else {
							Rep.frames_first_half += 1;
						}
					}
					if Image {
						Rep.images += 1;
						if let Some((_, _, _, (X, Y, W, H))) = &Emu
							&& Dirty.touches(*X, *Y, *W, *H, region_pad(1.0))
						{
							Stale = true;
						}
					}
				}
				Pumped::NoWait => {}
			}
			if let Some((region, Rtv, Geo, _)) = &Emu
				&& Stale
				&& Mon.ready()
			{
				let Some(Mirror) = Mon.mirror.as_ref() else { continue };
				let Prepared = prep(&R, region, Mirror, Geo, &Look, false);
				Rep.prepared += 1;
				let Read = region.read_back(&R.g, [0.0, 0.0, Geo.w as f32, Geo.h as f32]).map_err(|E| format!("read back: {E}"))?;
				Stale = false;
				if LastHash == Some(Read.hash) {
					Rep.skipped += 1;
				} else {
					glass_pass(&R, region, &Prepared, Geo, Rtv);
					Rep.presented += 1;
					LastHash = Some(Read.hash);
				}
			}
		}
		Rep.wall = Start.elapsed();
		Rep.thread_cpu = thread_cpu() - Cpu0;
		let Cyc1 = cycles();
		Rep.thread_cycles = Cyc1.0 - Cyc0.0;
		Rep.process_cycles = Cyc1.1 - Cyc0.1;
		Rep.arrived = Mon.arrived() - Arrived0;
		Rep.vram[1] = vram(&Loc.adapter);
		if let Some(H) = Opts.hook {
			H("finished");
		}
		Ok(Rep)
	}
}

#[derive(Clone, Debug, Default)]
pub struct ForceReport {
	pub forced_ms: Vec<Option<f64>>,
	pub control_ms: Vec<Option<f64>>,
}

pub fn probe_force(Trials: u32, Limit: Duration, MonitorAt: (i32, i32)) -> Result<ForceReport, String> {
	unsafe {
		SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
		if let Some(W) = wgc::access().why_not() {
			return Err(format!("not opened: {W}"));
		}
		let Hmon = MonitorFromPoint(POINT { x: MonitorAt.0, y: MonitorAt.1 }, MONITOR_DEFAULTTOPRIMARY).0 as isize;
		let Loc = locate(Hmon).map_err(|E| format!("the monitor is not among the DXGI outputs: {E}"))?;
		let gpu = Gpu::on_adapter(&Loc.adapter).map_err(|E| format!("the D3D11 device: {E}"))?;
		let mut Mon = SessionMonitor::open_with(&gpu, Hmon, Power::Mains, 2)?;
		let mut Ex = Exclusion::default();
		let T = Instant::now();
		while T.elapsed() < Duration::from_secs(5) {
			if let Pumped::Waited { image: true, .. } = Mon.pump(&gpu, 50, &Ex, None, &[]).map_err(why)? {
				break;
			}
		}
		let mut Rep = ForceReport::default();
		for I in 0..Trials {
			let S = Instant::now();
			while S.elapsed() < Duration::from_millis(300) {
				Mon.pump(&gpu, 2, &Ex, None, &[]).map_err(why)?;
			}
			let Forced = I % 2 == 0;
			if Forced {
				Ex.nudge();
			}
			let T0 = Instant::now();
			let mut Got = None;
			while T0.elapsed() < Limit {
				if let Pumped::Waited { frame: true, .. } = Mon.pump(&gpu, 2, &Ex, None, &[]).map_err(why)? {
					Got = Some(T0.elapsed().as_secs_f64() * 1000.0);
					break;
				}
			}
			if Forced { Rep.forced_ms.push(Got) } else { Rep.control_ms.push(Got) }
		}
		Ok(Rep)
	}
}

pub fn hold_device(Secs: f64, MonitorAt: (i32, i32), Hook: Option<fn(&'static str)>) -> Result<(), String> {
	unsafe {
		let Hmon = MonitorFromPoint(POINT { x: MonitorAt.0, y: MonitorAt.1 }, MONITOR_DEFAULTTOPRIMARY).0 as isize;
		let Loc = locate(Hmon).map_err(|E| format!("the monitor is not among the DXGI outputs: {E}"))?;
		let gpu = Gpu::on_adapter(&Loc.adapter).map_err(|E| format!("the D3D11 device: {E}"))?;
		let _r = Renderer::new(gpu, false)?;
		if let Some(H) = Hook {
			H("opened");
		}
		std::thread::sleep(Duration::from_secs_f64(Secs));
		if let Some(H) = Hook {
			H("finished");
		}
		Ok(())
	}
}

pub fn bench_copy(MonitorAt: (i32, i32), Rect: (u32, u32, u32, u32), N: u32) -> Result<(f64, f64), String> {

	use windows::Win32::Graphics::Direct3D11::{D3D11_BOX, D3D11_QUERY_DESC, D3D11_QUERY_EVENT, ID3D11Query};
	unsafe {
		let Hmon = MonitorFromPoint(POINT { x: MonitorAt.0, y: MonitorAt.1 }, MONITOR_DEFAULTTOPRIMARY).0 as isize;
		let Loc = locate(Hmon).map_err(|E| format!("the monitor is not among the DXGI outputs: {E}"))?;
		let G = Gpu::on_adapter(&Loc.adapter).map_err(|E| format!("the D3D11 device: {E}"))?;
		let (W, H) = (Loc.rect.right - Loc.rect.left, Loc.rect.bottom - Loc.rect.top);
		let A = super::gpu::Source::new(&G, W as u32, H as u32, None).map_err(|E| format!("texture: {E}"))?;
		let B = super::gpu::Source::new(&G, W as u32, H as u32, None).map_err(|E| format!("texture: {E}"))?;
		let mut Q: Option<ID3D11Query> = None;
		G.dev.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut Q)).map_err(|E| format!("query: {E}"))?;
		let Q = Q.ok_or("no query")?;
		let Finish = || {
			G.ctx.End(&Q);
			G.ctx.Flush();
			let mut Done = windows::core::BOOL(0);
			while G.ctx.GetData(&Q, Some(&mut Done as *mut _ as *mut std::ffi::c_void), 4, 0).is_err() || !Done.as_bool() {
				std::hint::spin_loop();
			}
		};
		let Bx = D3D11_BOX { left: Rect.0, top: Rect.1, front: 0, right: Rect.0 + Rect.2, bottom: Rect.1 + Rect.3, back: 1 };
		let Time = |F: &dyn Fn()| {
			for _ in 0..50 {
				F();
			}
			Finish();
			let T = Instant::now();
			for _ in 0..N {
				F();
			}
			Finish();
			T.elapsed().as_secs_f64() * 1e6 / N as f64
		};
		let Whole = Time(&|| G.ctx.CopyResource(&A.tex, &B.tex));
		let Part = Time(&|| G.ctx.CopySubresourceRegion(&A.tex, 0, Bx.left, Bx.top, 0, &B.tex, 0, Some(&Bx)));
		Ok((Whole, Part))
	}

}

pub fn cover_survey(Rect: (i32, i32, u32, u32)) -> (Vec<String>, bool) {

	let Target = Rc::xywh(Rect.0, Rect.1, Rect.2, Rect.3);
	let Rows = super::cover::survey(Target);
	let mut Covers = Vec::new();
	let mut Lines = Vec::new();
	for R in &Rows {
		let Ex = R.ex_style;
		let Flags: Vec<&str> = [(0x0008_0000u32, "LAYERED"), (0x0020_0000, "NOREDIRECTIONBITMAP"), (0x20, "TRANSPARENT"), (0x80, "TOOLWINDOW"), (0x8, "TOPMOST")]
			.iter()
			.filter(|(M, _)| Ex & M != 0)
			.map(|(_, N)| *N)
			.collect();
		if R.counts {
			Covers.extend(super::cover::solid_parts(R.frame, R.zoomed, super::cover::corner_allowance(96)));
		}
		Lines.push(format!(
			"{:<34} pid {:<6} style {:#010x} frame ({},{})-({},{}) {}{}{}{}",
			R.class,
			R.pid,
			R.style,
			R.frame.l,
			R.frame.t,
			R.frame.r,
			R.frame.b,
			if Flags.is_empty() { "-".to_string() } else { Flags.join("|") },
			R.layered.map_or(String::new(), |(a, f)| format!(" layered alpha {a} flags {f}")),
			if R.has_region { " HAS-REGION" } else { "" },
			if R.cloaked { " CLOAKED" } else { "" },
		) + if R.counts { "  => hides what is under it" } else { "  => does not count" });
	}
	(Lines, super::geom::covered_by(Target, &Covers))

}

#[derive(Clone, Debug, Default)]
pub struct ResumeReport {
	pub frame_was_queued: bool,
	pub ready_right_after: bool,
	pub old_frame_accepted: bool,
	pub fresh_ms: Option<f64>,
}

pub fn probe_resume(Pause: Duration, Limit: Duration, MonitorAt: (i32, i32)) -> Result<ResumeReport, String> {
	unsafe {
		SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
		if let Some(W) = wgc::access().why_not() {
			return Err(format!("not opened: {W}"));
		}
		let Hmon = MonitorFromPoint(POINT { x: MonitorAt.0, y: MonitorAt.1 }, MONITOR_DEFAULTTOPRIMARY).0 as isize;
		let Loc = locate(Hmon).map_err(|E| format!("the monitor is not among the DXGI outputs: {E}"))?;
		let gpu = Gpu::on_adapter(&Loc.adapter).map_err(|E| format!("the D3D11 device: {E}"))?;
		let mut Mon = Monitor::open_session(&gpu, Hmon, wgc::Power::Mains)?;
		let mut Ex = Exclusion::default();
		let T = Instant::now();
		let mut Got = false;
		while T.elapsed() < Duration::from_secs(5) && !Got {
			if let Pumped::Waited { image: true, .. } = Mon.pump(&gpu, 50, &Ex, None, &[]).map_err(why)? {
				Got = true;
			}
		}
		if !Got {
			return Err("no first picture".into());
		}
		let S = Instant::now();
		while S.elapsed() < Duration::from_millis(200) {
			Mon.pump(&gpu, 2, &Ex, None, &[]).map_err(why)?;
		}
		let Arrived0 = match &Mon {
			Monitor::Session(M) => M.arrived(),
			Monitor::Dup(_) => 0,
		};
		Ex.nudge();
		Mon.pump(&gpu, 0, &Ex, None, &[]).map_err(why)?;
		std::thread::sleep(Pause);
		let mut Rep = ResumeReport::default();
		if let Monitor::Session(M) = &Mon {
			Rep.frame_was_queued = M.arrived() > Arrived0;
		}
		Mon.resume();
		Rep.ready_right_after = Mon.has_image();
		if let Pumped::Waited { image: Image, .. } = Mon.pump(&gpu, 0, &Ex, None, &[]).map_err(why)? {
			Rep.old_frame_accepted = Image;
		}
		let T0 = Instant::now();
		while T0.elapsed() < Limit {
			if let Pumped::Waited { image: true, .. } = Mon.pump(&gpu, 5, &Ex, None, &[]).map_err(why)? {
				Rep.fresh_ms = Some(T0.elapsed().as_secs_f64() * 1000.0);
				break;
			}
		}
		Ok(Rep)
	}
}

#[derive(Clone, Debug, Default)]
pub struct DirtyReport {
	pub secs: f64,
	pub interval_ms: Option<f64>,
	pub images: u32,
	pub changed: u32,
	pub bounded: u32,
	pub inside: u64,
	pub outside: u64,
	pub violations: u32,
}

pub fn probe_dirty(Secs: f64, Interval: ProbeInterval, MonitorAt: (i32, i32)) -> Result<DirtyReport, String> {
	unsafe {
		SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
		if let Some(W) = wgc::access().why_not() {
			return Err(format!("not opened: {W}"));
		}
		let Hmon = MonitorFromPoint(POINT { x: MonitorAt.0, y: MonitorAt.1 }, MONITOR_DEFAULTTOPRIMARY).0 as isize;
		let Loc = locate(Hmon).map_err(|E| format!("the monitor is not among the DXGI outputs: {E}"))?;
		let gpu = Gpu::on_adapter(&Loc.adapter).map_err(|E| format!("the D3D11 device: {E}"))?;
		let mut Mon = SessionMonitor::open_with(&gpu, Hmon, Power::Mains, 2)?;
		match Interval {
			ProbeInterval::Policy { on_battery: OnBattery } => {
				Mon.retune(if OnBattery { Power::Battery } else { Power::Mains });
			}
			ProbeInterval::Refresh => Mon.set_interval_ticks(wgc::refresh_period_ticks(Mon.hz())),
			ProbeInterval::Millis(Ms) => Mon.set_interval_ticks((Ms * 10_000.0) as i64),
		}
		let Ex = Exclusion::default();
		let mut Rep = DirtyReport { interval_ms: Mon.reported_interval().map(|T| T as f64 / 1e4), ..Default::default() };
		let (W, H) = ((Loc.rect.right - Loc.rect.left) as usize, (Loc.rect.bottom - Loc.rect.top) as usize);
		let mut D = D3D11_TEXTURE2D_DESC::default();
		Mon.mirror.as_ref().ok_or("no mirror")?.tex.GetDesc(&mut D);
		D.Usage = D3D11_USAGE_STAGING;
		D.BindFlags = 0;
		D.MiscFlags = 0;
		D.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
		let mut Staging = None;
		gpu.dev.CreateTexture2D(&D, None, Some(&mut Staging)).map_err(|E| format!("staging texture: {E}"))?;
		let Staging = Staging.ok_or("no staging texture")?;
		let Read = |Mon: &SessionMonitor| -> Result<Vec<u8>, String> {
			gpu.ctx.CopyResource(&Staging, &Mon.mirror.as_ref().ok_or("no mirror")?.tex);
			let mut Map = D3D11_MAPPED_SUBRESOURCE::default();
			gpu.ctx.Map(&Staging, 0, D3D11_MAP_READ, 0, Some(&mut Map)).map_err(|E| format!("reading the mirror back: {E}"))?;
			let mut Out = vec![0u8; W * H * 4];
			for Y in 0..H {
				Out[Y * W * 4..(Y + 1) * W * 4].copy_from_slice(std::slice::from_raw_parts((Map.pData as *const u8).add(Y * Map.RowPitch as usize), W * 4));
			}
			gpu.ctx.Unmap(&Staging, 0);
			Ok(Out)
		};
		let mut Prev: Option<Vec<u8>> = None;
		let Start = Instant::now();
		while Start.elapsed() < Duration::from_secs_f64(Secs) {
			let Pumped::Waited { image: true, dirty: Dirty, .. } = Mon.pump(&gpu, 20, &Ex, None, &[]).map_err(why)? else { continue };
			Rep.images += 1;
			let Now = Read(&Mon)?;
			if let Some(Before) = &Prev {
				let Rects = match &Dirty {
					super::capture::Dirty::Rects(R) => Some(R),
					super::capture::Dirty::All => None,
				};
				if Rects.is_some() {
					Rep.bounded += 1;
				}
				let (mut Inside, mut Outside) = (0u64, 0u64);
				for Y in 0..H {
					let (A, B) = (&Before[Y * W * 4..(Y + 1) * W * 4], &Now[Y * W * 4..(Y + 1) * W * 4]);
					if A == B {
						continue;
					}
					for X in 0..W {
						if A[X * 4..X * 4 + 4] != B[X * 4..X * 4 + 4] {
							let Covered = Rects.is_none_or(|Rs| Rs.iter().any(|R| (X as i32) >= R.left && (X as i32) < R.right && (Y as i32) >= R.top && (Y as i32) < R.bottom));
							if Covered {
								Inside += 1;
							} else {
								Outside += 1;
							}
						}
					}
				}
				if Inside + Outside > 0 {
					Rep.changed += 1;
				}
				if Outside > 0 {
					Rep.violations += 1;
				}
				Rep.inside += Inside;
				Rep.outside += Outside;
			}
			Prev = Some(Now);
		}
		Rep.secs = Start.elapsed().as_secs_f64();
		Ok(Rep)
	}
}

pub fn probe_dirty_dup(Secs: f64, Slow: bool, MonitorAt: (i32, i32)) -> Result<DirtyReport, String> {
	unsafe {
		SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
		let Hmon = MonitorFromPoint(POINT { x: MonitorAt.0, y: MonitorAt.1 }, MONITOR_DEFAULTTOPRIMARY).0 as isize;
		let Loc = locate(Hmon).map_err(|E| format!("the monitor is not among the DXGI outputs: {E}"))?;
		let Luid = Loc.adapter.GetDesc1().map_err(|E| format!("adapter description: {E}"))?.AdapterLuid;
		let gpu = Gpu::on_adapter(&Loc.adapter).map_err(|E| format!("the D3D11 device: {E}"))?;
		let mut Mon = Monitor::open(Hmon, Luid)?;
		if Slow {
			Mon.set_pace(super::rest::Pace::Slow, wgc::Power::Mains);
		}
		let Ex = Exclusion::default();
		let mut Rep = DirtyReport { interval_ms: Slow.then(|| super::rest::gap_for(super::rest::behind_fps()).as_secs_f64() * 1000.0), ..Default::default() };
		let (W, H) = ((Loc.rect.right - Loc.rect.left) as usize, (Loc.rect.bottom - Loc.rect.top) as usize);
		let mut Staging: Option<windows::Win32::Graphics::Direct3D11::ID3D11Texture2D> = None;
		let mut Prev: Option<Vec<u8>> = None;
		let Start = Instant::now();
		while Start.elapsed() < Duration::from_secs_f64(Secs) {
			if let Some(Left) = Mon.throttled_for() {
				std::thread::sleep(Left.min(Duration::from_millis(50)));
				continue;
			}
			let Pumped::Waited { image: true, dirty: Dirty, .. } = Mon.pump(&gpu, 20, &Ex, None, &[]).map_err(why)? else { continue };
			Rep.images += 1;
			let Mirror = Mon.mirror().ok_or("no mirror")?;
			if Staging.is_none() {
				let mut D = D3D11_TEXTURE2D_DESC::default();
				Mirror.tex.GetDesc(&mut D);
				D.Usage = D3D11_USAGE_STAGING;
				D.BindFlags = 0;
				D.MiscFlags = 0;
				D.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
				let mut T = None;
				gpu.dev.CreateTexture2D(&D, None, Some(&mut T)).map_err(|E| format!("staging texture: {E}"))?;
				Staging = T;
			}
			let Staging = Staging.as_ref().ok_or("no staging texture")?;
			gpu.ctx.CopyResource(Staging, &Mirror.tex);
			let mut Map = D3D11_MAPPED_SUBRESOURCE::default();
			gpu.ctx.Map(Staging, 0, D3D11_MAP_READ, 0, Some(&mut Map)).map_err(|E| format!("reading the mirror back: {E}"))?;
			let mut Now = vec![0u8; W * H * 4];
			for Y in 0..H {
				Now[Y * W * 4..(Y + 1) * W * 4].copy_from_slice(std::slice::from_raw_parts((Map.pData as *const u8).add(Y * Map.RowPitch as usize), W * 4));
			}
			gpu.ctx.Unmap(Staging, 0);
			if let Some(Before) = &Prev {
				let Rects = match &Dirty {
					super::capture::Dirty::Rects(R) => Some(R),
					super::capture::Dirty::All => None,
				};
				if Rects.is_some() {
					Rep.bounded += 1;
				}
				let (mut Inside, mut Outside) = (0u64, 0u64);
				for Y in 0..H {
					let (A, B) = (&Before[Y * W * 4..(Y + 1) * W * 4], &Now[Y * W * 4..(Y + 1) * W * 4]);
					if A == B {
						continue;
					}
					for X in 0..W {
						if A[X * 4..X * 4 + 4] != B[X * 4..X * 4 + 4] {
							let Covered = Rects.is_none_or(|Rs| Rs.iter().any(|R| (X as i32) >= R.left && (X as i32) < R.right && (Y as i32) >= R.top && (Y as i32) < R.bottom));
							if Covered {
								Inside += 1;
							} else {
								Outside += 1;
							}
						}
					}
				}
				if Inside + Outside > 0 {
					Rep.changed += 1;
				}
				if Outside > 0 {
					Rep.violations += 1;
				}
				Rep.inside += Inside;
				Rep.outside += Outside;
			}
			Prev = Some(Now);
		}
		Rep.secs = Start.elapsed().as_secs_f64();
		Ok(Rep)
	}
}

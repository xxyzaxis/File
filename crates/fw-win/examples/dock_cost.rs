use std::time::{Duration, Instant};

use windows::Win32::Foundation::{FILETIME, HWND};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

fn ws_mb() -> (f64, f64) {

	let mut M = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
	unsafe {
		let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut M as *mut _ as *mut PROCESS_MEMORY_COUNTERS, M.cb);
	}
	(M.WorkingSetSize as f64 / 1048576.0, M.PrivateUsage as f64 / 1048576.0)

}

fn cpu_ms() -> f64 {

	let (mut C, mut E, mut K, mut U) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
	unsafe {
		let _ = GetProcessTimes(GetCurrentProcess(), &mut C, &mut E, &mut K, &mut U);
	}
	let Q = |F: FILETIME| (((F.dwHighDateTime as u64) << 32) | F.dwLowDateTime as u64) as f64 / 10_000.0;
	Q(K) + Q(U)

}

fn timed<T>(Label: &str, N: u32, mut F: impl FnMut() -> T) -> T {

	let mut Last = None;
	let C0 = cpu_ms();
	let T0 = Instant::now();
	for _ in 0..N {
		Last = Some(F());
	}
	let Wall = T0.elapsed().as_secs_f64() * 1000.0 / N as f64;
	let Cpu = (cpu_ms() - C0) / N as f64;
	println!("  {Label}: {Wall:.3} ms wall, {Cpu:.3} ms cpu per run (n={N})");
	Last.unwrap()

}

unsafe extern "system" fn count(_: HWND, L: windows::Win32::Foundation::LPARAM) -> windows::core::BOOL {

	unsafe { *(L.0 as *mut u32) += 1 };
	windows::core::BOOL(1)

}

fn tasks() {

	println!("== tasklist::tasks() + grouped() (what every task-list refresh runs on a worker thread)");
	let mut All = 0u32;
	unsafe {
		let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(Some(count), windows::Win32::Foundation::LPARAM(&mut All as *mut u32 as isize));
	}
	timed("EnumWindows alone (callback counts)", 200, || unsafe {
		let mut N = 0u32;
		let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(Some(count), windows::Win32::Foundation::LPARAM(&mut N as *mut u32 as isize));
		N
	});
	let NoCom = std::thread::spawn(|| {
		let t = fw_win::tasklist::tasks();
		(t.len(), t.iter().filter(|t| t.app_id.is_some()).count())
	})
	.join()
	.unwrap();
	fw_win::shell::ensure_com();
	let WithCom = {
		let t = fw_win::tasklist::tasks();
		(t.len(), t.iter().filter(|t| t.app_id.is_some()).count())
	};
	println!("  top-level windows enumerated: {All}; tasks found: {}; with an AppUserModelID: {} (thread without COM) vs {} (after ensure_com)", WithCom.0, NoCom.1, WithCom.1);
	let N = timed("tasks()", 100, fw_win::tasklist::tasks).len();
	timed("tasks() + grouped()", 100, || fw_win::tasklist::grouped(fw_win::tasklist::tasks()).len());
	println!("  ({N} tasks)");

}

fn pins() -> Vec<fw_win::dock::PinnedApp> {

	println!("== pins::read_pins() (runs every 20 s on a worker thread)");
	let Ws0 = ws_mb();
	let First = Instant::now();
	let P = fw_win::dock::pins::read_pins();
	println!("  first run (cold): {:.1} ms, {} pins", First.elapsed().as_secs_f64() * 1000.0, P.len());
	let Packaged = P.iter().filter(|A| matches!(A.launch, fw_win::dock::Launch::Packaged(_))).count();
	println!("  of them packaged (shell:AppsFolder lookups): {Packaged}");
	timed("read_pins()", 20, fw_win::dock::pins::read_pins);
	let Ws1 = ws_mb();
	println!("  working set {:.1} -> {:.1} MB, private {:.1} -> {:.1} MB across the pin reads (COM, shell, packaged-app lookups)", Ws0.0, Ws1.0, Ws0.1, Ws1.1);
	P

}

fn icons(Pins: &[fw_win::dock::PinnedApp]) {

	println!("== icons::icon_bgra(.., 56) for every pin + the two places (once per icon, worker threads)");
	fw_win::shell::ensure_com();
	let Ws0 = ws_mb();
	let mut Bytes = 0usize;
	let mut Srcs: Vec<fw_win::dock::IconSource> = Pins.iter().map(|P| P.icon.clone()).collect();
	Srcs.push(fw_win::dock::Place::RecycleBin.icon_source());
	Srcs.push(fw_win::dock::Place::Downloads.icon_source());
	Srcs.push(fw_win::dock::Place::TaskManager.icon_source());
	let mut Total = Duration::ZERO;
	let mut Worst = Duration::ZERO;
	for S in &Srcs {
		let t = Instant::now();
		match fw_win::dock::icons::icon_bgra(S, 56) {
			Ok(B) => Bytes += B.data.len(),
			Err(E) => println!("    failed: {E:#}"),
		}
		let D = t.elapsed();
		Total += D;
		Worst = Worst.max(D);
	}
	let N = Srcs.len() as f64;
	println!(
		"  {} icons: {:.1} ms in all (worst {:.1} ms), {:.1} KB of BGRA at 56 px, {:.1} KB at 70 px (125 %), {:.1} KB at 84 px (150 %)",
		Srcs.len(),
		Total.as_secs_f64() * 1000.0,
		Worst.as_secs_f64() * 1000.0,
		Bytes as f64 / 1024.0,
		N * 70.0 * 70.0 * 4.0 / 1024.0,
		N * 84.0 * 84.0 * 4.0 / 1024.0
	);
	let t = Instant::now();
	for S in &Srcs {
		let _ = fw_win::dock::icons::icon_bgra(S, 56);
	}
	println!("  second run (warm shell cache): {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
	let Ws1 = ws_mb();
	println!("  working set {:.1} -> {:.1} MB, private {:.1} -> {:.1} MB across the icon loads", Ws0.0, Ws1.0, Ws0.1, Ws1.1);
	let Src = fw_win::thumbs::Bgra { width: 256, height: 256, data: vec![200; 256 * 256 * 4] };
	timed("fit_square 256 -> 56", 200, || fw_win::dock::icons::fit_square(&Src, 56));
	let Src = fw_win::thumbs::Bgra { width: 64, height: 64, data: vec![200; 64 * 64 * 4] };
	timed("fit_square 64 -> 56", 200, || fw_win::dock::icons::fit_square(&Src, 56));

}

fn fullscreen() {

	println!("== the 500 ms poll of the system window");
	timed("fullscreen::on_primary()", 2000, fw_win::dock::fullscreen::on_primary);
	timed("system::primary_monitor() (every 4th tick)", 2000, fw_win::dock::primary_monitor);

}

fn known() {

	println!("== KnownFolder::Downloads.path() (called on the UI thread at every task-list refresh)");
	timed("SHGetKnownFolderPath(Downloads)", 500, || fw_win::known::KnownFolder::Downloads.path());

}

fn measure() {

	use windows::Win32::Foundation::{POINT, RECT};
	use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_WINDOW_CORNER_PREFERENCE, DwmGetWindowAttribute};
	use windows::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
	use windows::Win32::UI::HiDpi::GetDpiForWindow;
	use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetClientRect, IsIconic, IsWindow, IsWindowVisible, IsZoomed};
	println!("== the glass engine per-window measure, replicated read-only on the shell taskbar window");
	let H = unsafe { FindWindowW(windows::core::w!("Shell_TrayWnd"), None) }.unwrap_or_default();
	if H.0.is_null() {
		println!("  no taskbar window found");
		return;
	}
	let One = || unsafe {
		let _ = IsWindow(Some(H));
		let _ = IsWindowVisible(H);
		let _ = IsIconic(H);
		let mut Cloaked = 0u32;
		let _ = DwmGetWindowAttribute(H, DWMWA_CLOAKED, &mut Cloaked as *mut u32 as *mut _, 4);
		let mut Rc = RECT::default();
		let mut Origin = POINT::default();
		let _ = GetClientRect(H, &mut Rc);
		let _ = ClientToScreen(H, &mut Origin);
		let _ = GetDpiForWindow(H);
		let Hmon = MonitorFromWindow(H, MONITOR_DEFAULTTONEAREST);
		let mut Mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
		let _ = GetMonitorInfoW(Hmon, &mut Mi);
		let mut Pref = 0i32;
		let _ = DwmGetWindowAttribute(H, DWMWA_WINDOW_CORNER_PREFERENCE, &mut Pref as *mut i32 as *mut _, 4);
		let _ = IsZoomed(H);
	};
	timed("one measure()", 20000, One);
	println!("  the engine calls measure_all() at least once per turn for every window; the dock has 3 windows");

}

fn pdh() {

	use windows::Win32::System::Performance::{
		PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
		PdhGetFormattedCounterArrayW, PdhOpenQueryW,
	};
	use windows::core::w;
	println!("== the GPUI fork RendererMonitor tick (every 500 ms, in every foldwick process): the PDH GPU Engine query, replicated");
	unsafe {
		let mut Q = PDH_HQUERY::default();
		if PdhOpenQueryW(windows::core::PCWSTR::null(), 0, &mut Q) != 0 {
			println!("  PdhOpenQuery failed");
			return;
		}
		let mut C = PDH_HCOUNTER::default();
		if PdhAddEnglishCounterW(Q, w!(r"\GPU Engine(*engtype_3D)\Utilization Percentage"), 0, &mut C) != 0 {
			println!("  counter not available");
			PdhCloseQuery(Q);
			return;
		}
		PdhCollectQueryData(Q);
		let Before = ws_mb();
		let mut Buf: Vec<u8> = Vec::new();
		let mut Instances = 0u32;
		let mut Walls = Vec::new();
		let mut Cpus = 0.0;
		for _ in 0..40 {
			std::thread::sleep(Duration::from_millis(5));
			let t = Instant::now();
			let C0 = cpu_ms();
			PdhCollectQueryData(Q);
			let (mut Size, mut Count) = (0u32, 0u32);
			let St = PdhGetFormattedCounterArrayW(C, PDH_FMT_DOUBLE, &mut Size, &mut Count, None);
			if St == PDH_MORE_DATA && Size > 0 {
				Buf.resize(Size as usize, 0);
				let Items = Buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
				PdhGetFormattedCounterArrayW(C, PDH_FMT_DOUBLE, &mut Size, &mut Count, Some(Items));
			}
			Instances = Count;
			Walls.push(t.elapsed().as_secs_f64() * 1000.0);
			Cpus += cpu_ms() - C0;
		}
		Walls.sort_by(|A, B| A.partial_cmp(B).unwrap());
		println!(
			"  {Instances} GPU engine instances in the answer; per tick: median {:.2} ms wall, max {:.2} ms; mean cpu {:.2} ms (process cpu clock, coarse)",
			Walls[Walls.len() / 2],
			Walls[Walls.len() - 1],
			Cpus / 40.0
		);
		let After = ws_mb();
		println!("  working set {:.1} -> {:.1} MB, private {:.1} -> {:.1} MB over the 40 ticks", Before.0, After.0, Before.1, After.1);
		PdhCloseQuery(Q);
	}

}

fn events(Secs: u64) {

	println!("== task-list events for {Secs} s (the same hooks and the same 16 ms coalescing as the middle island of the dock)");
	use std::sync::Arc;
	use std::sync::atomic::{AtomicU32, Ordering};
	let New = || Arc::new(AtomicU32::new(0));
	let (Lists, Actives, Titles, Batches, Both, Differs) = (New(), New(), New(), New(), New(), New());
	let (L2, A2, T2, B2, C2, D2) = (Lists.clone(), Actives.clone(), Titles.clone(), Batches.clone(), Both.clone(), Differs.clone());
	let Signature = || {
		let Groups = fw_win::tasklist::grouped(fw_win::tasklist::tasks());
		let Fg = fw_win::dock::foreground_root();
		let Sig: Vec<(String, Vec<isize>, bool)> = Groups.into_iter().map(|(K, t)| { let w: Vec<isize> = t.iter().map(|t| t.hwnd).collect(); let A = w.contains(&Fg); (K, w, A) }).collect();
		Sig
	};
	let Last = std::sync::Mutex::new(Signature());
	let _w = fw_win::tasklist::watch(move |C| {
		B2.fetch_add(1, Ordering::Relaxed);
		if C.list {
			L2.fetch_add(1, Ordering::Relaxed);
		}
		if C.active {
			A2.fetch_add(1, Ordering::Relaxed);
		}
		if C.titles {
			T2.fetch_add(1, Ordering::Relaxed);
		}
		if C.list || C.active {
			C2.fetch_add(1, Ordering::Relaxed);
			let Now = Signature();
			let mut L = Last.lock().unwrap();
			if *L != Now {
				D2.fetch_add(1, Ordering::Relaxed);
				*L = Now;
			}
		}
	})
	.expect("watch");
	std::thread::sleep(Duration::from_secs(Secs));
	let (L, A, t, B, R, D) = (Lists.load(Ordering::Relaxed), Actives.load(Ordering::Relaxed), Titles.load(Ordering::Relaxed), Batches.load(Ordering::Relaxed), Both.load(Ordering::Relaxed), Differs.load(Ordering::Relaxed));
	println!("  batches {B}; with list=true {L}; with active=true {A}; with titles {t}");
	println!("  the dock refreshes on list||active: {R} refreshes in {Secs} s = {:.2} per second ({:.1} per minute)", R as f64 / Secs as f64, R as f64 * 60.0 / Secs as f64);
	println!("  of those, the ones whose result (groups, their windows, which is in front) differs from the one before: {D}");

}

fn compile() {

	use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
	use windows::Win32::Graphics::Direct3D::ID3DBlob;
	use windows::core::PCSTR;
	println!("== D3DCompile of glass.hlsl, the four entry points the engine compiles at start (VS, PSCrop, PSDown, PSGlass), OPT3");
	let Src = include_str!("../../fw-glass/src/glass.hlsl");
	let Before = ws_mb();
	let mut Total = 0usize;
	for Round in 0..3 {
		let t = Instant::now();
		let C0 = cpu_ms();
		Total = 0;
		for (Entry, Target) in [("VSMain ", "vs_5_0 "), ("PSCrop ", "ps_5_0 "), ("PSDown ", "ps_5_0 "), ("PSGlass ", "ps_5_0 ")] {
			let (mut Blob, mut Failure): (Option<ID3DBlob>, Option<ID3DBlob>) = (None, None);
			let R = unsafe {
				D3DCompile(Src.as_ptr() as *const _, Src.len(), PCSTR(b"glass.hlsl ".as_ptr()), None, None, PCSTR(Entry.as_ptr()), PCSTR(Target.as_ptr()), D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut Blob, Some(&mut Failure))
			};
			assert!(R.is_ok(), "compile {Entry}");
			Total += unsafe { Blob.unwrap().GetBufferSize() };
		}
		println!("  round {Round}: {:.0} ms wall, {:.0} ms cpu, {} bytes of bytecode in all", t.elapsed().as_secs_f64() * 1000.0, cpu_ms() - C0, Total);
	}
	let After = ws_mb();
	println!("  working set {:.1} -> {:.1} MB, private {:.1} -> {:.1} MB after 3 rounds ({Total} bytes would be embedded)", Before.0, After.0, Before.1, After.1);

}

fn offscreen() {

	println!("== glass engine fixed cost, windowless: one offscreen picture = a D3D11 device + 4 D3DCompile of glass.hlsl + one tiny draw");
	let Before = ws_mb();
	let Has = || unsafe { windows::Win32::System::LibraryLoader::GetModuleHandleW(windows::core::w!("d3dcompiler_47.dll")).is_ok() };
	println!("  before: working set {:.1} MB, private {:.1} MB; d3dcompiler_47 loaded: {}", Before.0, Before.1, Has());
	let Src = vec![120u8; 512 * 256 * 4];
	let t = Instant::now();
	let C0 = cpu_ms();
	let R = fw_win::glass::render_offscreen(&Src, 512, 256, (100, 100, 276, 48), 24.0, 1.0, true);
	println!("  first call: {:.0} ms wall, {:.0} ms cpu, ok={}", t.elapsed().as_secs_f64() * 1000.0, cpu_ms() - C0, R.is_ok());
	let After = ws_mb();
	println!("  after: working set {:.1} MB, private {:.1} MB; d3dcompiler_47 loaded: {}", After.0, After.1, Has());
	let t = Instant::now();
	let C0 = cpu_ms();
	let _ = fw_win::glass::render_offscreen(&Src, 512, 256, (100, 100, 276, 48), 24.0, 1.0, true);
	println!("  second call (device and shaders are made again on every call of this path): {:.0} ms wall, {:.0} ms cpu", t.elapsed().as_secs_f64() * 1000.0, cpu_ms() - C0);

}

fn copy() {

	use windows::Win32::Foundation::HMODULE;
	use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
	use windows::Win32::Graphics::Direct3D11::*;
	use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
	println!("== GPU time of copying the monitor into the mirror (CopyResource of a whole 2560x1440 BGRA texture) against a dirty rectangle, timestamp queries");
	unsafe {
		let (mut Dev, mut Ctx) = (None, None);
		D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, Some(&[D3D_FEATURE_LEVEL_11_0]), D3D11_SDK_VERSION, Some(&mut Dev), None, Some(&mut Ctx)).expect("device");
		let (Dev, Ctx) = (Dev.unwrap(), Ctx.unwrap());
		let Mk = |W: u32, H: u32| {
			let mut t = None;
			Dev.CreateTexture2D(
				&D3D11_TEXTURE2D_DESC { Width: W, Height: H, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, CPUAccessFlags: 0, MiscFlags: 0 },
				None,
				Some(&mut t),
			)
			.unwrap();
			t.unwrap()
		};
		for (W, H) in [(2560u32, 1440u32), (3840, 2160)] {
			let (A, B) = (Mk(W, H), Mk(W, H));
			let Q = |Kind| {
				let mut Q = None;
				Dev.CreateQuery(&D3D11_QUERY_DESC { Query: Kind, MiscFlags: 0 }, Some(&mut Q)).unwrap();
				Q.unwrap()
			};
			let measure = |Label: &str, F: &dyn Fn()| {
				let mut Us = Vec::new();
				for _ in 0..200 {
					let (Dj, T0, T1) = (Q(D3D11_QUERY_TIMESTAMP_DISJOINT), Q(D3D11_QUERY_TIMESTAMP), Q(D3D11_QUERY_TIMESTAMP));
					Ctx.Begin(&Dj);
					Ctx.End(&T0);
					for _ in 0..10 {
						F();
					}
					Ctx.End(&T1);
					Ctx.End(&Dj);
					Ctx.Flush();
					let mut D = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
					while D.Frequency == 0 {
						let _ = Ctx.GetData(&Dj, Some(&mut D as *mut _ as *mut _), size_of::<D3D11_QUERY_DATA_TIMESTAMP_DISJOINT>() as u32, 0);
						std::thread::yield_now();
					}
					let (mut V0, mut V1) = (0u64, 0u64);
					while V0 == 0 {
						let _ = Ctx.GetData(&T0, Some(&mut V0 as *mut _ as *mut _), 8, 0);
					}
					while V1 == 0 {
						let _ = Ctx.GetData(&T1, Some(&mut V1 as *mut _ as *mut _), 8, 0);
					}
					if D.Disjoint.as_bool() || D.Frequency == 0 {
						continue;
					}
					Us.push((V1 - V0) as f64 / D.Frequency as f64 * 1e6 / 10.0);
				}
				Us.sort_by(|A, B| A.partial_cmp(B).unwrap());
				println!("  {W}x{H} {Label}: median {:.1} us GPU per copy ({} samples)", Us[Us.len() / 2], Us.len());
			};
			measure("whole texture (CopyResource)", &|| Ctx.CopyResource(&B, &A));
			let Bx = D3D11_BOX { left: 100, top: H - 300, front: 0, right: 100 + 1800, bottom: H, back: 1 };
			measure("one rectangle 1800x300 (the dock band, CopySubresourceRegion)", &|| Ctx.CopySubresourceRegion(&B, 0, 100, H - 300, 0, &A, 0, Some(&Bx)));
			let Bx = D3D11_BOX { left: 100, top: H - 100, front: 0, right: 100 + 300, bottom: H - 52, back: 1 };
			measure("one rectangle 300x48 (a clock changing in the tray)", &|| Ctx.CopySubresourceRegion(&B, 0, 100, H - 100, 0, &A, 0, Some(&Bx)));
		}
	}

}

fn main() {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	let Part = Args.first().map(String::as_str).unwrap_or("all");
	let All = Part == "all";
	if All || Part == "tasks" {
		tasks();
	}
	let mut P = Vec::new();
	if All || Part == "pins" || Part == "icons" {
		P = pins();
	}
	if All || Part == "icons" {
		icons(&P);
	}
	if All || Part == "fullscreen" {
		fullscreen();
	}
	if All || Part == "known" {
		known();
	}
	if All || Part == "measure" {
		measure();
	}
	if All || Part == "pdh" {
		pdh();
	}
	if Part == "events" {
		events(Args.get(1).and_then(|S| S.parse().ok()).unwrap_or(20));
	}
	if Part == "copy" {
		copy();
	}
	if Part == "compile" {
		compile();
	}
	if Part == "offscreen" {
		offscreen();
	}

}

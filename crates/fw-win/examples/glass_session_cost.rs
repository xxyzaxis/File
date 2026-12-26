use std::time::{Duration, Instant};

use fw_win::glass::check::{self, ProbeInterval, ProbeOpts};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, GetModuleFileNameW, GetModuleHandleExW};
use windows::Win32::System::Threading::{GetCurrentProcessId, GetThreadDescription, OpenThread, THREAD_QUERY_INFORMATION, THREAD_QUERY_LIMITED_INFORMATION};
use windows::core::PCWSTR;

#[link(name = "ntdll")]
unsafe extern "system" {
	fn NtQuerySystemInformation(class: u32, buf: *mut u8, len: u32, ret: *mut u32) -> i32;
	fn NtQueryInformationThread(h: HANDLE, class: u32, info: *mut usize, len: u32, ret: *mut u32) -> i32;
}

#[derive(Clone, Copy)]
struct Row {
	tid: u64,
	switches: u32,
	cpu_100ns: u64,
}

fn sample() -> Vec<Row> {

	let Pid = unsafe { GetCurrentProcessId() } as u64;
	let mut Buf = vec![0u8; 4 << 20];
	loop {
		let mut Ret = 0u32;
		let St = unsafe { NtQuerySystemInformation(5, Buf.as_mut_ptr(), Buf.len() as u32, &mut Ret) };
		if St == 0xC0000004u32 as i32 {
			Buf = vec![0u8; Ret as usize + (1 << 20)];
			continue;
		}
		assert!(St >= 0, "NtQuerySystemInformation failed: {St:#x}");
		break;
	}
	let Rd32 = |O: usize| u32::from_le_bytes(Buf[O..O + 4].try_into().unwrap());
	let Rd64 = |O: usize| u64::from_le_bytes(Buf[O..O + 8].try_into().unwrap());
	let mut Off = 0usize;
	let mut Out = vec![];
	loop {
		let Next = Rd32(Off) as usize;
		let N = Rd32(Off + 4) as usize;
		if Rd64(Off + 80) == Pid {
			for I in 0..N {
				let T = Off + 256 + I * 80;
				Out.push(Row { tid: Rd64(T + 48), switches: Rd32(T + 64), cpu_100ns: Rd64(T) + Rd64(T + 8) });
			}
			break;
		}
		if Next == 0 {
			break;
		}
		Off += Next;
	}
	Out

}

fn describe(Tid: u64) -> (String, String) {
	unsafe {
		let Ok(h) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION | THREAD_QUERY_INFORMATION, false, Tid as u32) else { return ("(gone)".into(), String::new()) };
		let Name = GetThreadDescription(h).ok().and_then(|P| P.to_string().ok()).unwrap_or_default();
		let mut Addr = 0usize;
		NtQueryInformationThread(h, 9, &mut Addr, 8, std::ptr::null_mut());
		let _ = CloseHandle(h);
		let mut Module = String::new();
		if Addr != 0 {
			let mut Hm = Default::default();
			if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, PCWSTR(Addr as *const u16), &mut Hm).is_ok() {
				let mut Path = [0u16; 260];
				let N = GetModuleFileNameW(Some(Hm), &mut Path) as usize;
				Module = String::from_utf16_lossy(&Path[..N]).rsplit('\\').next().unwrap_or("").to_string();
			}
		}
		(Name, Module)
	}
}

static mut BEFORE: Option<(Vec<Row>, Instant)> = None;
static mut AFTER: Option<(Vec<Row>, Instant)> = None;
static mut NAMES: Vec<(u64, String, String)> = Vec::new();

fn hook(Stage: &'static str) {
	unsafe {
		match Stage {
			"opened" => BEFORE = Some((sample(), Instant::now())),
			"finished" => {
				let Rows = sample();
				#[allow(static_mut_refs)]
				{
					NAMES = Rows.iter().map(|R| {
						let (N, M) = describe(R.tid);
						(R.tid, N, M)
					}).collect();
				}
				AFTER = Some((Rows, Instant::now()));
			}
			_ => {}
		}
	}
}

fn print_threads(Label: &str) {

	#[allow(static_mut_refs)]
	let (Some((A, T0)), Some((B, T1))) = (unsafe { BEFORE.clone() }, unsafe { AFTER.clone() }) else { return };
	let El = (T1 - T0).as_secs_f64();
	let mut Rows: Vec<(f64, f64, u64)> = B
		.iter()
		.map(|R| {
			let (S0, C0) = A.iter().find(|X| X.tid == R.tid).map_or((0, 0), |X| (X.switches, X.cpu_100ns));
			(R.switches.wrapping_sub(S0) as f64 / El, R.cpu_100ns.saturating_sub(C0) as f64 / 10_000.0, R.tid)
		})
		.collect();
	Rows.sort_by(|X, Y| Y.0.total_cmp(&X.0));
	let TotalSw: f64 = Rows.iter().map(|R| R.0).sum();
	let TotalCpu: f64 = Rows.iter().map(|R| R.1).sum();
	println!("[{Label}] threads over {El:.1} s (after the session was open): {} threads, all together {TotalSw:.0} context switches/s and {TotalCpu:.1} ms CPU ({:.2} ms/s)", Rows.len(), TotalCpu / El);
	println!("  ctx/s     cpu ms   thread   name / start module");
	for (Sw, Cpu, Tid) in Rows.iter().filter(|R| R.0 >= 3.0 || R.1 >= 3.0).take(14) {
		#[allow(static_mut_refs)]
		let (Name, Module) = unsafe { NAMES.iter().find(|N| N.0 == *Tid).map(|N| (N.1.clone(), N.2.clone())).unwrap_or_default() };
		println!("{Sw:>7.1} {Cpu:>10.1} {Tid:>8}   {} {}", if Name.is_empty() { "(unnamed)" } else { &Name }, Module);
	}

}

fn arg(Args: &[String], Name: &str) -> Option<String> {
	Args.iter().position(|A| A == Name).and_then(|I| Args.get(I + 1)).cloned()
}

fn main() {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	let Cmd = Args.first().map(String::as_str).unwrap_or("run");
	let Secs: f64 = arg(&Args, "--secs").and_then(|S| S.parse().ok()).unwrap_or(10.0);
	let _apartment = check::enter_apartment();
	match Cmd {
		"copy" => {
			for (Name, R) in [("the window's region (1536 x 1024)", (150u32, 60u32, 1536u32, 1024u32)), ("a dock island's region (1024 x 512)", (700, 1100, 1024, 512)), ("a clock (300 x 48)", (2200, 1380, 300, 48))] {
				match check::bench_copy((0, 0), R, 4000) {
					Ok((Whole, Part)) => println!("copy of {Name}: {Part:.1} us each, against {Whole:.1} us for the whole monitor ({:.1}x)", Whole / Part),
					Err(E) => println!("not run: {E}"),
				}
			}
		}
		"device" => {
			if let Err(E) = check::hold_device(Secs, (0, 0), Some(hook)) {
				println!("not run: {E}");
			}
			print_threads("a D3D11 device and the renderer, no session");
		}
		"idle" => {
			std::thread::sleep(Duration::from_millis(200));
			unsafe {
				BEFORE = Some((sample(), Instant::now()));
			}
			std::thread::sleep(Duration::from_secs_f64(Secs));
			unsafe {
				AFTER = Some((sample(), Instant::now()));
			}
			print_threads("no session");
		}
		"resume" => {
			let Pause: u64 = arg(&Args, "--pause").and_then(|S| S.parse().ok()).unwrap_or(3000);
			match check::probe_resume(Duration::from_millis(Pause), Duration::from_millis(1500), (0, 0)) {
				Ok(R) => {
					println!(
						"session left alone for {Pause} ms with a frame in its pool (queued: {}); after the resume: ready right away {} (must be false), the old frame was accepted {} (must be false), the first picture made after it arrived after {:?} ms",
						R.frame_was_queued, R.ready_right_after, R.old_frame_accepted, R.fresh_ms.map(|M| (M * 10.0).round() / 10.0)
					);
				}
				Err(E) => println!("not run: {E}"),
			}
		}
		"dirty" => {
			let Secs: f64 = arg(&Args, "--secs").and_then(|S| S.parse().ok()).unwrap_or(30.0);
			let Interval = match arg(&Args, "--interval").as_deref() {
				Some("refresh") => ProbeInterval::Refresh,
				Some("battery") => ProbeInterval::Policy { on_battery: true },
				Some(Ms) => ProbeInterval::Millis(Ms.parse().unwrap_or(16.7)),
				None => ProbeInterval::Policy { on_battery: false },
			};
			let Dup = Args.iter().any(|A| A == "--dup");
			let Result = if Dup { check::probe_dirty_dup(Secs, Args.iter().any(|A| A == "--slow"), (0, 0)) } else { check::probe_dirty(Secs, Interval, (0, 0)) };
			match Result {
				Ok(R) => println!(
					"{:.1} s at an interval of {:?} ms: {} pictures, {} differed from the one before, {} of those reported a bounded list of rectangles; changed pixels inside the reported rectangles {}, OUTSIDE {} (in {} pictures; must be 0)",
					R.secs, R.interval_ms, R.images, R.changed, R.bounded, R.inside, R.outside, R.violations
				),
				Err(E) => println!("not run: {E}"),
			}
		}
		"force" => {
			let Trials: u32 = arg(&Args, "--trials").and_then(|S| S.parse().ok()).unwrap_or(10);
			match check::probe_force(Trials * 2, Duration::from_millis(1500), (0, 0)) {
				Ok(R) => {
					let Fmt = |V: &Vec<Option<f64>>| V.iter().map(|X| X.map_or("none".to_string(), |M| format!("{M:.1}"))).collect::<Vec<_>>().join(" ");
					println!("frame after the list was sent again (ms): {}", Fmt(&R.forced_ms));
					println!("frame with nothing sent, same wait    (ms): {}", Fmt(&R.control_ms));
				}
				Err(E) => println!("not run: {E}"),
			}
		}
		_ => {
			let Legacy = Args.iter().any(|A| A == "--legacy");
			let Interval = match arg(&Args, "--interval").as_deref() {
				_ if Legacy => ProbeInterval::Refresh,
				Some("refresh") => ProbeInterval::Refresh,
				Some("battery") => ProbeInterval::Policy { on_battery: true },
				Some(Ms) => ProbeInterval::Millis(Ms.parse().unwrap_or(16.7)),
				None => ProbeInterval::Policy { on_battery: false },
			};
			let Window = match arg(&Args, "--window") {
				Some(w) => {
					let V: Vec<i32> = w.split(',').filter_map(|X| X.trim().parse().ok()).collect();
					(V.len() == 4).then(|| (V[0], V[1], V[2] as u32, V[3] as u32))
				}
				None => Some((150, 60, 1100, 640)),
			};
			let Opts = ProbeOpts {
				secs: Secs,
				wait_ms: arg(&Args, "--wait").and_then(|S| S.parse().ok()).unwrap_or(50),
				interval: Interval,
				buffers: arg(&Args, "--buffers").and_then(|S| S.parse().ok()).unwrap_or(2),
				window: Window,
				drive_ms: arg(&Args, "--drive").and_then(|S| S.parse().ok()),
				switch_power_at_half: Args.iter().any(|A| A == "--switch"),
				monitor_at: arg(&Args, "--monitor").and_then(|M| {
					let V: Vec<i32> = M.split(',').filter_map(|X| X.trim().parse().ok()).collect();
					(V.len() == 2).then(|| (V[0], V[1]))
				}).unwrap_or((0, 0)),
				hook: Some(hook),
			};
			let Cps = check::cycles_per_second(200);
			match check::probe(&Opts) {
				Ok(R) => {
					let Label = if Legacy { "legacy: refresh-rate interval" } else { "now" };
					println!(
						"[{Label}] monitor {:?}; interval {:?} ms (after switch {:?}); {:.1} s wall: {} turns, {} frames announced (handler ran), {} taken, {} refreshed the mirror ({:.1}/s)",
						R.monitor, R.interval_ms, R.interval_ms_after, R.wall.as_secs_f64(), R.turns, R.arrived, R.frames, R.images, R.images as f64 / R.wall.as_secs_f64()
					);
					if Opts.switch_power_at_half {
						println!("  frames taken in the first half {}, in the second half (battery interval) {}", R.frames_first_half, R.frames_second_half);
					}
					println!(
						"  emulated window: {} draws prepared ({} presented, {} skipped by the loop guard); the loop thread used {:.1} ms CPU ({:.2} ms/s)",
						R.prepared, R.presented, R.skipped, R.thread_cpu.as_secs_f64() * 1000.0, R.thread_cpu.as_secs_f64() * 1000.0 / R.wall.as_secs_f64()
					);
					let Ms = |C: u64| C as f64 / Cps * 1000.0;
					println!(
						"  exact CPU by cycle counts ({:.2} GHz): the loop thread {:.1} ms ({:.2} ms/s), the whole process {:.1} ms ({:.2} ms/s), {:.0} us per frame taken",
						Cps / 1e9, Ms(R.thread_cycles), Ms(R.thread_cycles) / R.wall.as_secs_f64(), Ms(R.process_cycles), Ms(R.process_cycles) / R.wall.as_secs_f64(),
						Ms(R.thread_cycles) * 1000.0 / R.frames.max(1) as f64
					);
					println!("  video memory of this process on the adapter: {:.1} MiB before, {:.1} MiB with the session open", R.vram[0] as f64 / 1048576.0, R.vram[1] as f64 / 1048576.0);
					print_threads(Label);
				}
				Err(E) => println!("not run: {E}"),
			}
		}
	}

}

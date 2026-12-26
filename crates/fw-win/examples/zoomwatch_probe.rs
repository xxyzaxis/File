use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

fn cpu_ms() -> f64 {

	let (mut C, mut E, mut K, mut U) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
	unsafe {
		let _ = GetProcessTimes(GetCurrentProcess(), &mut C, &mut E, &mut K, &mut U);
	}
	let Ticks = |F: FILETIME| ((F.dwHighDateTime as u64) << 32 | F.dwLowDateTime as u64) as f64 / 10_000.0;
	Ticks(K) + Ticks(U)

}

fn main() {

	let Secs: u64 = std::env::args().nth(1).and_then(|S| S.parse().ok()).unwrap_or(10);
	let Mon = fw_win::dock::primary_monitor().expect("a primary monitor");
	println!("primary monitor {}x{} at {} dpi", Mon.rect.width(), Mon.rect.height(), Mon.dpi);

	let Told = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
	let T2 = Told.clone();
	let Watch = fw_win::dock::zoomwatch::ZoomWatch::start(move || {
		T2.fetch_add(1, Ordering::Relaxed);
	})
	.expect("the watch starts");
	let Stats = Watch.stats();
	let (Cpu0, T0) = (cpu_ms(), Instant::now());
	std::thread::sleep(Duration::from_secs(Secs));
	let (Cpu1, Dt) = (cpu_ms(), T0.elapsed().as_secs_f64());
	let N = |A: &std::sync::atomic::AtomicU64| A.load(Ordering::Relaxed) as f64;
	println!("over {Dt:.1} s (the user's own use of the desktop; the probe does nothing meanwhile):");
	println!("  hook calls               {:>8.0}  {:>7.1} per second", N(&Stats.seen), N(&Stats.seen) / Dt);
	println!("  for a whole window       {:>8.0}  {:>7.1} per second", N(&Stats.windows), N(&Stats.windows) / Dt);
	println!("  needed a style read      {:>8.0}  {:>7.1} per second", N(&Stats.style_reads), N(&Stats.style_reads) / Dt);
	println!("  passed on                {:>8.0}  {:>7.2} per second", N(&Stats.passed), N(&Stats.passed) / Dt);
	println!("  told after coalescing    {:>8.0}  {:>7.2} per second  (callback count {})", N(&Stats.told), N(&Stats.told) / Dt, Told.load(Ordering::Relaxed));
	println!("  this process's CPU       {:.1} ms in {Dt:.1} s = {:.3} % of one core", Cpu1 - Cpu0, (Cpu1 - Cpu0) / (Dt * 1000.0) * 100.0);
	drop(Watch);

	let Reads = 300;
	let T = Instant::now();
	let mut Yes = 0;
	for _ in 0..Reads {
		if fw_win::dock::zoomwatch::maximized_on(Mon.handle) {
			Yes += 1;
		}
	}
	let Per = T.elapsed().as_secs_f64() * 1e6 / Reads as f64;
	println!("the walk over the windows: {Per:.0} us per read ({Reads} reads; a maximised window was seen in {Yes} of them)");
	let T = Instant::now();
	for _ in 0..10_000 {
		let _ = fw_win::dock::zoomwatch::pointer();
	}
	println!("the cursor read (position and buttons): {:.2} us per read", T.elapsed().as_secs_f64() * 1e6 / 10_000.0);

}

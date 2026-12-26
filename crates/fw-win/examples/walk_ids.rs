use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use fw_win::nameindex::{Index, bench_plain_listing};

fn cpu_ms() -> f64 {

	use windows::Win32::Foundation::FILETIME;
	use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
	let (mut C, mut E, mut K, mut U) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
	unsafe {
		let _ = GetProcessTimes(GetCurrentProcess(), &mut C, &mut E, &mut K, &mut U);
	}
	let T = |F: FILETIME| ((F.dwHighDateTime as u64) << 32 | F.dwLowDateTime as u64) as f64 / 10_000.0;
	T(K) + T(U)

}

fn main() {

	let mut A = std::env::args().skip(1);
	let Root = PathBuf::from(A.next().expect("folder"));
	let Rounds: usize = A.next().map_or(3, |S| S.parse().unwrap());
	bench_plain_listing(true);
	let _ = Index::build(&Root, &AtomicBool::new(false));
	for R in 0..Rounds {
		for Plain in [true, false] {
			bench_plain_listing(Plain);
			let (T, C) = (Instant::now(), cpu_ms());
			let Ix = Index::build(&Root, &AtomicBool::new(false));
			println!(
				"round {R} {:<22} {:6.2} s wall, {:6.1} s CPU, {} entries",
				if Plain { "FindFirstFileEx" } else { "with file ids" },
				T.elapsed().as_secs_f64(),
				(cpu_ms() - C) / 1000.0,
				Ix.live()
			);
		}
	}

}

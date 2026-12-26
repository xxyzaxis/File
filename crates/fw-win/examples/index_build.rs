use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use fw_win::nameindex::Index;

fn private_mb() -> f64 {
	fw_win::bench::process_memory(std::process::id()).map_or(0.0, |M| M.1 as f64 / 1048576.0)
}

fn main() {

	let mut A = std::env::args().skip(1);
	let Root = PathBuf::from(A.next().expect("folder or drive"));
	let Pattern = A.next().unwrap_or_else(|| "notepad".into());
	let Before = private_mb();
	let T = Instant::now();
	let Ix = Index::build(&Root, &AtomicBool::new(false));
	let Built = T.elapsed();
	println!(
		"{}: {} entries, {} different names, built in {:.1} s ({:.0} entries/s); index {} MB, process +{:.0} MB",
		Root.display(),
		Ix.live(),
		Ix.distinct_names(),
		Built.as_secs_f64(),
		Ix.live() as f64 / Built.as_secs_f64().max(0.001),
		Ix.memory() >> 20,
		private_mb() - Before
	);
	for P in [Pattern.as_str(), "*.dll", "config"] {
		let T = Instant::now();
		let Hits = Ix.search(P, None, false, 10_000).unwrap_or_default();
		println!(
			"search {P:?}: {} hits in {:.1} ms",
			Hits.len(),
			T.elapsed().as_secs_f64() * 1000.0
		);
	}

}

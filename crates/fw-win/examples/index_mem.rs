use std::path::PathBuf;
use std::time::Instant;

use fw_win::nameindex::Index;

fn private_mb() -> f64 {
	fw_win::bench::process_memory(std::process::id()).map_or(0.0, |M| M.1 as f64 / 1048576.0)
}

fn main() -> anyhow::Result<()> {

	let mut A = std::env::args().skip(1);
	let File = PathBuf::from(A.next().expect("index file"));
	let Pattern = A.next().unwrap_or_else(|| "rapor".into());
	let Before = private_mb();
	let T = Instant::now();
	let Ix = Index::load(&File)?;
	println!(
		"loaded {} entries, {} different names in {:.2} s; index says {} MB, process +{:.0} MB",
		Ix.live(),
		Ix.distinct_names(),
		T.elapsed().as_secs_f32(),
		Ix.memory() >> 20,
		private_mb() - Before
	);
	for _ in 0..3 {
		let T = Instant::now();
		let Hits = Ix.search(&Pattern, None, false, 10_000).unwrap_or_default();
		println!("search {Pattern:?}: {} hits in {:.1} ms", Hits.len(), T.elapsed().as_secs_f64() * 1000.0);
	}
	let Out = std::env::temp_dir().join("fw-index-mem.rfidx");
	let T = Instant::now();
	Ix.save(&Out)?;
	let Size = std::fs::metadata(&Out)?.len();
	drop(Ix);
	let T2 = Instant::now();
	let Back = Index::load(&Out)?;
	println!(
		"saved in {:.2} s ({} MB on disk), loaded back in {:.2} s, {} entries",
		T.elapsed().as_secs_f32() - T2.elapsed().as_secs_f32(),
		Size >> 20,
		T2.elapsed().as_secs_f32(),
		Back.live()
	);
	let _ = std::fs::remove_file(&Out);
	Ok(())

}

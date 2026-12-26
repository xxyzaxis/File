use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use fw_win::nameindex::Index;

fn private_mb() -> f64 {
	fw_win::bench::process_memory(std::process::id()).map_or(0.0, |M| M.1 as f64 / 1048576.0)
}

fn main() -> anyhow::Result<()> {

	let mut A = std::env::args().skip(1);
	let Volume = A.next().unwrap_or_else(|| "C:".into());
	let WalkToo = A.next().as_deref() == Some("--walk");
	let Root = PathBuf::from(format!("{Volume}\\"));
	let Cancel = AtomicBool::new(false);
	let Journal = fw_win::usn::query(&Root).map(|J| (J.id, J.next));
	let Before = private_mb();
	let T = Instant::now();
	let Table = fw_win::mft::read_volume(&Volume, &Cancel)?;
	let Read = T.elapsed();
	println!(
		"{Volume}: MFT read in {:.2} s: {} records, {} names, table {} MB (process +{:.0} MB)",
		Read.as_secs_f64(),
		Table.entries.iter().filter(|e| e.used()).count(),
		Table.links.len(),
		Table.memory() >> 20,
		private_mb() - Before
	);
	let T = Instant::now();
	let Ix = Index::from_mft(&Root, &Table, Journal, &Cancel);
	println!(
		"index built in {:.2} s: {} entries, {} MB",
		T.elapsed().as_secs_f64(),
		Ix.live(),
		Ix.memory() >> 20
	);
	drop(Table);
	for P in ["notepad", "*.dll", "config"] {
		let T = Instant::now();
		let Hits = Ix.search(P, None, false, 10_000).unwrap_or_default();
		println!(
			"search {P:?}: {} hits in {:.1} ms",
			Hits.len(),
			T.elapsed().as_secs_f64() * 1000.0
		);
	}
	if WalkToo {
		let T = Instant::now();
		let W = Index::build(&Root, &Cancel);
		println!(
			"walk: {} entries in {:.2} s",
			W.live(),
			T.elapsed().as_secs_f64()
		);
	}
	Ok(())

}

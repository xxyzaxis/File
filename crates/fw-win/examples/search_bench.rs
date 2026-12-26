use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() -> anyhow::Result<()> {

	let mut A = std::env::args().skip(1);
	let Root = PathBuf::from(A.next().expect("folder"));
	let Query = A.next().expect("query");
	let Runs: usize = A.next().map_or(3, |S| S.parse().unwrap());
	let Indexed = fw_win::wsearch::is_indexed(&Root);
	println!("{} \"{Query}\" (indexed: {Indexed})", Root.display());
	let T = Instant::now();
	let Ix = fw_win::nameindex::Index::build(&Root, &std::sync::atomic::AtomicBool::new(false));
	println!("  index build: {:.1?}, {} entries, {} MB", T.elapsed(), Ix.live(), Ix.memory() >> 20);
	if std::env::var_os("HEAVIEST").is_some() {
		for (P, C) in Ix.heaviest(25, 3) {
			println!("    {C:>9}  {}", P.display());
		}
	}
	let mut IndexHits = 0;
	for _ in 0..3 {
		let T = Instant::now();
		let Hits = Ix.search(&Query, None, false, 50_000).unwrap_or_default();
		IndexHits = Hits.len();
		println!("  index query: {:.2?}  {} hits", T.elapsed(), Hits.len());
	}
	for Run in 0..Runs {
		if Indexed {
			let T = Instant::now();
			let mut First: Option<Duration> = None;
			let N = fw_win::wsearch::search(&Root, &Query, 50_000, &|| false, &mut |H| {
				if !H.is_empty() && First.is_none() {
					First = Some(T.elapsed());
				}
			})?;
			println!("  run {Run} index : first {:>8.1?}  all {:>8.1?}  {N} hits", First.unwrap_or_default(), T.elapsed());
		}
		let T = Instant::now();
		let mut First: Option<Duration> = None;
		let Q = fw_win::search::SearchQuery { root: Root.clone(), pattern: Query.clone(), include_hidden: false, max_results: 50_000 };
		let S = fw_win::search::search(&Q, &|| false, &mut |H| {
			if !H.is_empty() && First.is_none() {
				First = Some(T.elapsed());
			}
		})?;
		println!(
			"  run {Run} walk  : first {:>8.1?}  all {:>8.1?}  {} hits, {} folders, {} entries",
			First.unwrap_or_default(),
			T.elapsed(),
			S.hits,
			S.dirs_scanned,
			S.entries_scanned
		);
		if S.hits != IndexHits {
			println!("  !! walk found {} hits, the index {}", S.hits, IndexHits);
		}
	}
	Ok(())

}

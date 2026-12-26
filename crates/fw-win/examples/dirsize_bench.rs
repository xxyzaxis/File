use std::path::PathBuf;
use std::time::Instant;

use fw_win::foldersize::{SizeBatch, SizeState, folder_size, shared_cache};

fn main() {

	let Dir = PathBuf::from(std::env::args().nth(1).expect("dir"));
	let Subs: Vec<PathBuf> = std::fs::read_dir(&Dir).unwrap().flatten().filter(|E| E.file_type().is_ok_and(|T| T.is_dir())).map(|E| E.path()).collect();
	println!("{} sub-folders in {}", Subs.len(), Dir.display());
	for Round in 0..2 {
		let T = Instant::now();
		let mut Total = 0u64;
		for S in &Subs {
			Total += folder_size(S, &|| false, &mut |_| {}).map(|S| S.bytes).unwrap_or(0);
		}
		let Seq = T.elapsed();
		for S in &Subs {
			shared_cache().invalidate(S);
		}
		let T = Instant::now();
		let B = SizeBatch::start(Subs.clone());
		let mut First = None;
		while !B.finished() {
			if First.is_none() && (0..B.len()).any(|I| matches!(B.state(I), SizeState::Done(_))) {
				First = Some(T.elapsed());
			}
			std::thread::sleep(std::time::Duration::from_micros(200));
		}
		let Batch = T.elapsed();
		let Btotal: u64 = (0..B.len()).map(|I| if let SizeState::Done(S) = B.state(I) { S.bytes } else { 0 }).sum();
		let T = Instant::now();
		let B2 = SizeBatch::start(Subs.clone());
		while !B2.finished() {
			std::thread::sleep(std::time::Duration::from_micros(100));
		}
		let Cached = T.elapsed();
		println!(
			"round {Round}: one-by-one {Seq:?} | batch {Batch:?} (first folder done {First:?}) | again from cache {Cached:?} | {:.2} GB = {:.2} GB",
			Total as f64 / 1e9,
			Btotal as f64 / 1e9
		);
		for S in &Subs {
			shared_cache().invalidate(S);
		}
	}

}

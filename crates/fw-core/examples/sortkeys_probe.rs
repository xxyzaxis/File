use std::time::Instant;

use fw_core::sortkeys::{self, NO_RANK};
use fw_core::thumbcache;
use fw_core::{Entry, EntryKind, SortDir, SortKey, SortSpec, attrs};

fn main() {

	const N: usize = 100_000;
	let Entries: Vec<Entry> = (0..N)
		.map(|I| {
			let A = match I % 10 {
				0 => sortkeys::ATTR_PINNED,
				1..=3 => attrs::OFFLINE,
				_ => attrs::ARCHIVE,
			};
			Entry::new(&format!("file{:06}.txt", (I * 7919) % N), EntryKind::File, I as u64, I as i64, I as i64, A)
		})
		.collect();
	let TagRanks: Vec<u32> = (0..N).map(|I| if I % 100 == 0 { (I / 100 % 7) as u32 } else { NO_RANK }).collect();
	let Folders: Vec<String> = (0..N).map(|I| format!(r"C:\Users\x\Projects\folder{:03}\sub{}", I % 500, I % 3)).collect();

	let Time = |Label: &str, F: &mut dyn FnMut()| {
		let T = Instant::now();
		F();
		println!("{Label:<44} {:>8.1} ms", T.elapsed().as_secs_f64() * 1000.0);
	};

	let mut Idx: Vec<u32> = (0..N as u32).collect();
	println!("{N} entries (release build)");
	Time("sort by name (the default)", &mut || {
		SortSpec::default().sort_indices(&Entries, &mut Idx);
	});
	Idx = (0..N as u32).collect();
	Time("sort by size", &mut || {
		SortSpec { key: SortKey::Size, ..SortSpec::default() }.sort_indices(&Entries, &mut Idx);
	});
	Idx = (0..N as u32).collect();
	Time("sort by sync state (from attributes)", &mut || {
		SortSpec { key: SortKey::Sync, ..SortSpec::default() }.sort_indices(&Entries, &mut Idx);
	});
	let mut Ranks = Vec::new();
	Time("path ranks (500 x 3 distinct folders)", &mut || {
		Ranks = sortkeys::rank_paths(Folders.iter().map(String::as_str));
	});
	Idx = (0..N as u32).collect();
	Time("sort by path, given the ranks", &mut || {
		SortSpec { key: SortKey::Path, ..SortSpec::default() }.sort_indices_ranked(&Entries, &Ranks, &mut Idx);
	});
	Idx = (0..N as u32).collect();
	Time("sort by tag (1 000 tagged), given the ranks", &mut || {
		SortSpec { key: SortKey::Tag, dir: SortDir::Desc, ..SortSpec::default() }.sort_indices_ranked(&Entries, &TagRanks, &mut Idx);
	});
	let UntaggedLast = Idx.iter().rev().take(N - 1000).all(|&I| TagRanks[I as usize] == NO_RANK);
	println!("descending tag sort keeps the {} untagged last: {UntaggedLast}", N - 1000);

	let Items: Vec<(u64, u64, usize)> = (0..N as u64).map(|K| (K, K, 300 * 1024)).collect();
	let Total: usize = Items.iter().map(|&(_, _, B)| thumbcache::charge(B)).sum();
	let mut Gone = 0;
	Time("eviction plan, 100 000 tracked, 64 MB budget", &mut || {
		Gone = thumbcache::eviction_victims(&Items, Total, thumbcache::budget_bytes(None)).len();
	});
	println!("pictures dropped: {Gone} of {N}");

}

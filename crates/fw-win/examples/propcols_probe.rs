use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fw_win::propcols::{self, Listing, PropSource, ReadFail, SystemSource};

const WANTED: [&str; 5] = ["System.Media.Duration", "System.Image.Dimensions", "System.Photo.DateTaken", "System.Music.Artist", "System.Title"];

fn batch(Label: &str, Flags: Option<i32>, Files: &[PathBuf]) {

	let Src: Arc<dyn PropSource> = match Flags {
		Some(F) => Arc::new(SystemSource::with_flags(Duration::from_secs(5), F)),
		None => Arc::new(SystemSource::new(Duration::from_secs(5))),
	};
	let Names: Vec<Arc<str>> = WANTED.iter().map(|S| Arc::from(*S)).collect();
	let mut WithValue = [0usize; 5];
	let (mut IsOk, mut Online, mut Unavailable, mut Timeout) = (0, 0, 0, 0);
	let T = Instant::now();
	let End = propcols::read_batch(&*Src, Files.iter().cloned().enumerate(), &Names, &AtomicBool::new(false), |_, R| match R {
		Ok(Cells) => {
			IsOk += 1;
			for (I, C) in Cells.iter().enumerate() {
				WithValue[I] += usize::from(!C.value.is_empty());
			}
		}
		Err(ReadFail::OnlineOnly) => Online += 1,
		Err(ReadFail::Unavailable) => Unavailable += 1,
		Err(ReadFail::Timeout) => Timeout += 1,
	});
	let Ms = T.elapsed().as_secs_f64() * 1000.0;
	println!("{Label}: {End:?}; {IsOk} files read, {Online} online-only skipped, {Unavailable} unavailable, {Timeout} timed out");
	for (N, C) in WANTED.iter().zip(WithValue) {
		println!("  {N}: {C} values");
	}
	println!("  batch: {Ms:.1} ms ({:.2} ms a file)", if Files.is_empty() { 0.0 } else { Ms / Files.len() as f64 });

}

fn main() {

	let mut Args = std::env::args().skip(1);
	let Some(Dir) = Args.next() else {
		eprintln!("usage: propcols_probe <folder> [--compare]");
		std::process::exit(2);
	};
	let Compare = Args.any(|A| A == "--compare");

	let T = Instant::now();
	let Viewable = propcols::list_properties(Listing::Viewable);
	let TViewable = T.elapsed();
	let T = Instant::now();
	let Columns = propcols::list_properties(Listing::Column);
	println!(
		"properties the system lists: {} viewable ({:.1} ms the first time, which loads the schema), {} with a column definition ({:.1} ms)",
		Viewable.len(),
		TViewable.as_secs_f64() * 1000.0,
		Columns.len(),
		T.elapsed().as_secs_f64() * 1000.0
	);
	let Known = WANTED.iter().filter(|W| Viewable.iter().any(|P| P.canonical == **W)).count();
	println!("of the five common ones, {Known} are in the list");

	let mut Files: Vec<PathBuf> = Vec::new();
	let mut Folders = 0usize;
	if let Ok(Rd) = std::fs::read_dir(&Dir) {
		for E in Rd.flatten() {
			if Files.len() >= 200 {
				break;
			}
			match E.file_type() {
				Ok(Ft) if Ft.is_file() => Files.push(E.path()),
				Ok(_) => Folders += 1,
				Err(_) => {}
			}
		}
	}
	println!("folder: {} files taken, {Folders} folders passed over", Files.len());
	if Files.is_empty() {
		return;
	}
	batch("default flags (best effort, no oplock)", None, &Files);
	if Compare {
		batch("plus prefer-query-properties", Some(64 | 128 | 256), &Files);
		batch("plus fast-properties-only", Some(64 | 128 | 8), &Files);
		batch("default flags, second run", None, &Files);
	}

}

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use fw_win::thumbs::{Kind, Request, ThumbPool};

fn run(Files: &[PathBuf], Workers: usize) -> (f64, usize) {

	let Done = Arc::new(AtomicUsize::new(0));
	let Got = Arc::new(AtomicUsize::new(0));
	let (D, G) = (Done.clone(), Got.clone());
	let Pool = ThumbPool::new(Workers, move |R| {
		if R.image.is_some() {
			G.fetch_add(1, Ordering::SeqCst);
		}
		D.fetch_add(1, Ordering::SeqCst);
	});
	let T = Instant::now();
	for (I, F) in Files.iter().enumerate() {
		Pool.request(Request::new(I as u64, F.clone(), 256, Kind::Thumbnail));
	}
	while Done.load(Ordering::SeqCst) < Files.len() {
		std::thread::sleep(std::time::Duration::from_millis(2));
	}
	(T.elapsed().as_secs_f64() * 1000.0, Got.load(Ordering::SeqCst))

}

fn make_pictures(Dir: &Path, N: usize) -> Vec<PathBuf> {

	std::fs::create_dir_all(Dir).unwrap();
	let (W, H) = (3000u32, 2000u32);
	(0..N)
		.map(|I| {
			let P = Dir.join(format!("p{I:03}.jpg"));
			let mut Img = image::RgbImage::new(W, H);
			let mut Seed = 0x9e37_79b9u32.wrapping_mul(I as u32 + 1);
			for (X, Y, Px) in Img.enumerate_pixels_mut() {
				Seed = Seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
				let Noise = (Seed >> 24) as u8 / 8;
				*Px = image::Rgb([((X * 255 / W) as u8).wrapping_add(I as u8 * 5).wrapping_add(Noise), (Y * 255 / H) as u8, ((X ^ Y) & 255) as u8]);
			}
			Img.save(&P).unwrap();
			P
		})
		.collect()

}

fn main() {

	let Arg = std::env::args().nth(1).map(PathBuf::from);
	let Tmp = std::env::temp_dir().join(format!("fw-thumb-disk-bench-{}", std::process::id()));
	let Files: Vec<PathBuf> = match &Arg {
		Some(Dir) => {
			let mut V: Vec<PathBuf> = std::fs::read_dir(Dir)
				.unwrap()
				.flatten()
				.map(|E| E.path())
				.filter(|P| P.extension().and_then(|E| E.to_str()).is_some_and(|E| matches!(E.to_lowercase().as_str(), "jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif")))
				.collect();
			V.sort();
			V.truncate(200);
			V
		}
		None => make_pictures(&Tmp.join("pics"), 48),
	};
	let Cache = Tmp.join("cache");
	let Workers = 4;
	println!("{} pictures, {Workers} workers, cache at {}", Files.len(), Cache.display());

	fw_win::thumb_disk::configure(Some(Cache.clone()), true, 512);
	let (Cold, N) = run(&Files, Workers);
	println!("cold (fills)   : {Cold:8.1} ms  ({N} pictures)");
	std::thread::sleep(std::time::Duration::from_millis(200));
	let S = fw_win::thumb_disk::store().unwrap();
	let (Nf, Nb) = S.measure();
	println!("on disk        : {Nf} files, {} KB ({} KB each)", Nb / 1024, Nb / 1024 / Nf.max(1));

	let (Warm, N) = run(&Files, Workers);
	println!("warm (new pool): {Warm:8.1} ms  ({N} pictures)");
	let (Warm2, _) = run(&Files, Workers);
	println!("warm again     : {Warm2:8.1} ms");
	println!("speed-up cold -> warm: {:.1}x", Cold / Warm);
	fw_win::thumb_disk::configure(Some(Cache.clone()), false, 512);
	let (Off, N) = run(&Files, Workers);
	println!("cache off, shell's own cache warm: {Off:8.1} ms  ({N} pictures)");
	fw_win::thumb_disk::configure(Some(Cache.clone()), true, 512);

	let (Cleared, Bytes) = S.clear();
	println!("clear: {Cleared} files, {} KB deleted; {} left", Bytes / 1024, S.measure().0);
	if Arg.is_none() {
		let _ = std::fs::remove_dir_all(&Tmp);
	} else {
		let _ = std::fs::remove_dir_all(&Cache);
	}

}

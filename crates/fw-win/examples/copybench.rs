use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use fw_win::fileops::{Tracker, Transfer};

fn build(Src: &std::path::Path) {

	if Src.join("done.marker").exists() {
		return;
	}
	let _ = std::fs::remove_dir_all(Src);
	let T = Instant::now();
	for D in 0..200 {
		let Dir = Src.join(format!("klasör {D:03}"));
		std::fs::create_dir_all(&Dir).unwrap();
		for F in 0..100 {
			let Body: Vec<u8> = (0..4096u32).map(|I| ((I + F * 7 + D) % 251) as u8).collect();
			std::fs::write(Dir.join(format!("dosya {F:03}.txt")), Body).unwrap();
		}
	}
	let Big = Src.join("büyük");
	std::fs::create_dir_all(&Big).unwrap();
	let Chunk: Vec<u8> = (0..(1u32 << 20)).map(|I| (I % 253) as u8).collect();
	for B in 0..20 {
		use std::io::Write;
		let mut F = std::fs::File::create(Big.join(format!("video {B:02}.bin"))).unwrap();
		for _ in 0..50 {
			F.write_all(&Chunk).unwrap();
		}
	}
	std::fs::write(Src.join("done.marker"), b"").unwrap();
	println!("tree built in {:.1} s", T.elapsed().as_secs_f32());

}

fn main() {

	if std::env::var_os("BENCH_JOURNAL").is_some() {
		fw_win::fastcopy::set_journal_dir(std::env::temp_dir().join("fw-bench-journals"));
	}
	let mut Args = std::env::args().skip(1);
	let Work = Args.next().map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("fw-copybench"));
	let Runs: usize = Args.next().and_then(|S| S.parse().ok()).unwrap_or(3);
	let Src = Work.join("kaynak");
	build(&Src);
	let Only = std::env::var("BENCH_ONLY").unwrap_or_default();
	let Tops: Vec<PathBuf> = std::fs::read_dir(&Src)
		.unwrap()
		.flatten()
		.map(|E| E.path())
		.filter(|P| !P.ends_with("done.marker"))
		.filter(|P| match Only.as_str() {
			"small" => !P.ends_with("büyük"),
			"big" => P.ends_with("büyük"),
			_ => true,
		})
		.collect();
	for Run in 0..Runs {
		let Dst = Work.join(format!("hedef-{Run}"));
		let _ = std::fs::remove_dir_all(&Dst);
		std::fs::create_dir_all(&Dst).unwrap();
		let Tracker = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
		let T = Instant::now();
		let IsOk = fw_win::fastcopy::transfer(Transfer::Copy, &Tops, &Dst, Tracker).unwrap();
		let Secs = T.elapsed().as_secs_f32();
		println!("run {Run}: {Secs:.2} s (ok={IsOk}) — {:.0} MB/s", (20.0 * 50.0 + 20000.0 * 4096.0 / 1048576.0) / Secs);
		let _ = std::fs::remove_dir_all(&Dst);
	}

}

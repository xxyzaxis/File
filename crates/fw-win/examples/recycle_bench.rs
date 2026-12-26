use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn make(Dir: &Path, N: usize) {

	std::fs::create_dir_all(Dir).unwrap();
	for I in 0..N {
		let Sub = Dir.join(format!("d{:03}", I % 100));
		if I < 100 {
			std::fs::create_dir_all(&Sub).unwrap();
		}
		std::fs::write(Sub.join(format!("file{I:06}.txt")), format!("foldwick recycle bench {I}\n").repeat(8)).unwrap();
	}

}

fn ours_in_bin(Root: &Path) -> Vec<(PathBuf, PathBuf)> {

	let Some(Sid) = fw_win::dock::startuser::current_sid() else { return Vec::new() };
	let Bin = PathBuf::from(format!(r"C:\$Recycle.Bin\{Sid}"));
	let Want = Root.to_string_lossy().to_lowercase();
	let mut Out = Vec::new();
	for E in std::fs::read_dir(&Bin).into_iter().flatten().flatten() {
		let Name = E.file_name().to_string_lossy().into_owned();
		let Some(Rest) = Name.strip_prefix("$I") else { continue };
		let Ok(B) = std::fs::read(E.path()) else { continue };
		if B.len() < 28 {
			continue;
		}
		let Units: Vec<u16> = B[28..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&U| U != 0).collect();
		let Original = String::from_utf16_lossy(&Units).to_lowercase();
		if Original.starts_with(&Want) {
			Out.push((E.path(), Bin.join(format!("$R{Rest}"))));
		}
	}
	Out

}

fn clean(Root: &Path) -> usize {

	let Items = ours_in_bin(Root);
	for (I, R) in &Items {
		if R.is_dir() {
			let _ = std::fs::remove_dir_all(R);
		} else {
			let _ = std::fs::remove_file(R);
		}
		let _ = std::fs::remove_file(I);
	}
	Items.len()

}

fn main() {

	let N: usize = std::env::args().nth(1).and_then(|S| S.parse().ok()).unwrap_or(20_000);
	fw_win::shell::ensure_com();
	let Root = PathBuf::from(std::env::var("LOCALAPPDATA").unwrap()).join("fw-bench-recycle");
	let _ = std::fs::remove_dir_all(&Root);
	println!("left in the bin from an earlier run, removed: {}", clean(&Root));

	let A = Root.join("explorer-way");
	make(&A, N);
	let T = Instant::now();
	let IsOk = fw_win::fileops::delete(std::slice::from_ref(&A), false);
	let ShellS = T.elapsed().as_secs_f64();
	println!("Windows' engine: {N} files in {ShellS:.2} s ({IsOk:?}), folder gone: {}", !A.exists());

	let B = Root.join("foldwick-way");
	make(&B, N);
	let Tracker = Arc::new(fw_win::fileops::Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
	let T = Instant::now();
	let Left = fw_win::fastrecycle::recycle(std::slice::from_ref(&B), &Tracker);
	let OursS = T.elapsed().as_secs_f64();
	println!("foldwick: {N} files in {:.3} s, left for the engine: {}, folder gone: {}", OursS, Left.len(), !B.exists());
	println!("{:.0}x faster", ShellS / OursS.max(1e-6));

	println!("this run's items removed from the bin: {}", clean(&Root));
	let _ = std::fs::remove_dir_all(&Root);

}

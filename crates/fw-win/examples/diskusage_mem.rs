use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use fw_win::diskusage::{DiskTree, Progress};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::GetCurrentProcess;

fn process_mb() -> (f64, f64) {

	let mut M = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
	unsafe {
		let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut M as *mut _ as *mut PROCESS_MEMORY_COUNTERS, M.cb);
	}
	(M.PrivateUsage as f64 / 1_048_576.0, M.PeakWorkingSetSize as f64 / 1_048_576.0)

}

fn main() {

	let Root = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| r"C:\Windows".into()));
	let Before = process_mb().0;
	let progress = Progress::default();
	let T0 = Instant::now();
	let Tree = DiskTree::build(&Root, &AtomicBool::new(false), &progress);
	let Secs = T0.elapsed().as_secs_f64();
	let (Private, Peak) = process_mb();
	println!("{}: {} entries, {:.1} GB, {} files, {} folders unreadable", Root.display(), Tree.len(), Tree.size(0) as f64 / 1e9, Tree.files(0), Tree.skipped());
	println!("walk {Secs:.1} s; tree arrays + names {:.1} MB ({:.0} bytes per entry)", Tree.memory() as f64 / 1_048_576.0, Tree.memory() as f64 / Tree.len().max(1) as f64);
	println!("process private memory {Before:.0} -> {Private:.0} MB with the tree held, peak working set {Peak:.0} MB (build included)");

}

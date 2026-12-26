use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use fw_win::fileops::{Tracker, Transfer};

fn main() {

	let A: Vec<String> = std::env::args().skip(1).collect();
	let (Src, Dst, Jdir, Ms) = (PathBuf::from(&A[0]), PathBuf::from(&A[1]), PathBuf::from(&A[2]), A[3].parse::<u64>().unwrap());
	fw_win::fastcopy::set_journal_dir(Jdir);
	std::thread::spawn(move || {
		std::thread::sleep(std::time::Duration::from_millis(Ms));
		eprintln!("crash after {Ms} ms");
		std::process::exit(9);
	});
	let T = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
	let R = fw_win::fastcopy::transfer(Transfer::Copy, &[Src], &Dst, T);
	eprintln!("finished before the crash: {R:?}");

}

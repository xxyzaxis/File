use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use fw_win::fileops::{Tracker, Transfer};

fn main() {

	let mut A = std::env::args().skip(1);
	let Dest = PathBuf::from(A.next().expect("dest dir"));
	let Rounds: usize = A.next().expect("rounds").parse().unwrap();
	let Sources: Vec<PathBuf> = A.map(PathBuf::from).collect();
	if std::env::var_os("BENCH_JOURNAL").is_some() {
		fw_win::fastcopy::set_journal_dir(std::env::temp_dir().join("fw-copyvs-journals"));
	}
	let (mut Ours, mut Win) = (Vec::new(), Vec::new());
	for R in 0..Rounds {
		for Which in if R % 2 == 0 { [0, 1] } else { [1, 0] } {
			let D = Dest.join(format!("r{R}-{Which}"));
			let _ = std::fs::remove_dir_all(&D);
			std::fs::create_dir_all(&D).unwrap();
			let T = Instant::now();
			if Which == 0 {
				let Tracker = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
				fw_win::fastcopy::transfer(Transfer::Copy, &Sources, &D, Tracker).unwrap();
			} else {
				fw_win::bench::shell_copy_quiet(&Sources, &D).unwrap();
			}
			let Ms = T.elapsed().as_secs_f64() * 1000.0;
			println!("round {R} {}: {Ms:.0} ms", if Which == 0 { "ours   " } else { "windows" });
			[&mut Ours, &mut Win][Which].push(Ms);
			let _ = std::fs::remove_dir_all(&D);
		}
	}
	Ours.sort_by(f64::total_cmp);
	Win.sort_by(f64::total_cmp);
	println!("median ours {:.0} ms, windows {:.0} ms", Ours[Ours.len() / 2], Win[Win.len() / 2]);

}

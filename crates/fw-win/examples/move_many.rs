use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use fw_win::fileops::{Tracker, Transfer};

fn main() {

	let mut Args = std::env::args().skip(1);
	let Root = PathBuf::from(Args.next().expect("scratch dir"));
	let Moved: usize = Args.next().and_then(|A| A.parse().ok()).unwrap_or(10_000);
	let Others: usize = Args.next().and_then(|A| A.parse().ok()).unwrap_or(50_000);
	for Engine in ["raw", "fast"] {
		let Big = Root.join(format!("big-{Engine}"));
		let _ = std::fs::remove_dir_all(&Big);
		std::fs::create_dir_all(&Big).unwrap();
		for I in 0..400 {
			std::fs::create_dir(Big.join(format!("sub {I:03}"))).unwrap();
		}
		for I in 0..Others {
			std::fs::write(Big.join(format!("other {I:06}.png")), [0u8; 512]).unwrap();
		}
		let mut Sources = Vec::with_capacity(Moved);
		for I in 0..Moved {
			let P = Big.join(format!("pic {I:06}.png"));
			std::fs::write(&P, [0u8; 512]).unwrap();
			Sources.push(P);
		}
		let Dest = Big.join("target");
		std::fs::create_dir(&Dest).unwrap();
		let Tracker = Arc::new(Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false))));
		let T = Instant::now();
		let IsOk = match Engine {
			"fast" => fw_win::fastcopy::transfer(Transfer::Move, &Sources, &Dest, Tracker).unwrap(),
			"raw" => {
				let _ = Tracker;
				for S in &Sources {
					std::fs::rename(S, Dest.join(S.file_name().unwrap())).unwrap();
				}
				true
			}
			_ => fw_win::fileops::transfer_tracked(Transfer::Move, &Sources, &Dest, Tracker).unwrap(),
		};
		let N = std::fs::read_dir(&Dest).unwrap().count();
		println!("{Engine}: moved {N}/{Moved} in {:.2} s (ok {IsOk})", T.elapsed().as_secs_f64());
		let _ = std::fs::remove_dir_all(&Big);
	}

}

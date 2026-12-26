use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use fw_win::fileops::Tracker;

struct Out;
impl log::Log for Out {
	fn enabled(&self, _: &log::Metadata) -> bool {
		true
	}
	fn log(&self, R: &log::Record) {
		if R.target().starts_with("fw_win") {
			println!("[{}] {}", R.level(), R.args());
		}
	}
	fn flush(&self) {}
}

fn main() {

	let _ = log::set_logger(&Out).map(|_| log::set_max_level(log::LevelFilter::Info));
	let Dir = PathBuf::from(std::env::args().nth(1).expect("journal folder"));
	fw_win::fastcopy::set_journal_dir(Dir);
	for Job in fw_win::fastcopy::interrupted() {
		println!("found: {} → {} ({} of {} files done)", Job.sources[0].display(), Job.dest.display(), Job.done, Job.files);
		let First = std::sync::Mutex::new(None::<u32>);
		let T = Arc::new(Tracker::new(
			Box::new(move |_, Done, _| {
				let mut F = First.lock().unwrap();
				if F.is_none() && Done > 0 {
					*F = Some(Done);
					println!("first progress report: {:.1} %", Done as f64 / 10.0);
				}
			}),
			Arc::new(AtomicBool::new(false)),
		));
		let Start = std::time::Instant::now();
		let R = fw_win::fastcopy::resume(&Job.journal, T);
		println!("resumed in {:.2} s: {R:?}", Start.elapsed().as_secs_f64());
	}

}

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fw_core::transfer::{self as xfer, OpStats, Stage};
use fw_win::fileops::{Tracker, Transfer};

fn main() {

	let Base = std::env::temp_dir().join(format!("fw-transfer-probe-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&Base);
	let (Src, Dst) = (Base.join("kaynak"), Base.join("hedef"));
	std::fs::create_dir_all(&Src).unwrap();
	std::fs::create_dir_all(&Dst).unwrap();
	let mut Sources = Vec::new();
	for I in 0..8 {
		let P = Src.join(format!("dosya-{I}.bin"));
		std::fs::write(&P, vec![I as u8; 4 << 20]).unwrap();
		Sources.push(P);
	}

	let (Tx, Rx) = std::sync::mpsc::channel::<(u32, u32)>();
	let Tracker = Tracker::new(
		Box::new(move |T, D, _| {
			let _ = Tx.send((T, D));
		}),
		Arc::new(AtomicBool::new(false)),
	);
	Tracker.limit.store(8 << 20, Ordering::Relaxed);
	let Paused = Tracker.paused.clone();
	let Bytes = Tracker.bytes.clone();
	let Tracker = Arc::new(Tracker);
	let Started = Instant::now();
	let Worker = {
		let (Sources, Dst, Tracker) = (Sources.clone(), Dst.clone(), Tracker.clone());
		std::thread::spawn(move || fw_win::fastcopy::transfer(Transfer::Copy, &Sources, &Dst, Tracker).unwrap())
	};

	let mut Stats = OpStats::default();
	let (mut Units, mut WasPaused) = ((0u32, 0u32), false);
	let mut NextPrint = 0.0;
	println!("{:>5}  {:>6}  {:>9}  {:>10}  {:>7}  {:<16}  {:<9}  {}", "t", "done", "bytes", "speed", "eta", "ring", "card", "strip fits (text/speed/eta/buttons)");
	loop {
		let Now = Started.elapsed().as_secs_f64();
		let WantPause = (1.5..3.0).contains(&Now);
		if WantPause != WasPaused {
			Paused.store(WantPause, Ordering::Relaxed);
			if WantPause {
				Stats.pause();
			} else {
				Stats.resume(Now);
			}
			WasPaused = WantPause;
			println!("       -- {} --", if WantPause { "paused" } else { "resumed" });
		}
		while let Ok((T, D)) = Rx.try_recv() {
			if T > 0 {
				Units = (D, T);
				Stats.update(Started.elapsed().as_secs_f64(), Units, Bytes.get());
			}
		}
		let Finished = Worker.is_finished();
		if Now >= NextPrint || Finished {
			NextPrint = Now + 0.5;
			let B = Bytes.get();
			let Pace = if WasPaused { Default::default() } else { Stats.pace(Now, Units, B) };
			let Frac = (Units.1 > 0).then(|| Units.0 as f32 / Units.1 as f32);
			let Ring = xfer::ring(!Finished, Frac, Finished.then_some(0), true, (Now * 1000.0) as u64);
			let Ring = match Ring {
				xfer::Ring::Arc { steps: Steps, alpha: Alpha } => format!("arc {Steps}/{} a={Alpha:.1}", xfer::RING_STEPS),
				xfer::Ring::Spin { start: Start } => format!("spin from {Start}"),
				Other => format!("{Other:?}"),
			};
			let Card = xfer::card_stage(&xfer::CardIn { outcome: Finished.then_some(xfer::Outcome::Done), ran_ms: (Now * 1000.0) as u64, since_end_ms: 0, asking: false, dismissed: false });
			let Card = match Card {
				Stage::Hidden => "hidden".to_string(),
				Other => format!("{Other:?}"),
			};
			let Fit = xfer::strip_fit(560.0, 0);
			println!(
				"{Now:>5.1}  {:>5.0}%  {:>4}/{:<4}  {:>10}  {:>7}  {Ring:<16}  {Card:<9}  {}/{}/{}/{}",
				Frac.unwrap_or(0.0) * 100.0,
				B.0 >> 20,
				B.1 >> 20,
				Pace.speed.map_or("-".to_string(), |v| format!("{:.1} MB/s", v / 1048576.0)),
				Pace.eta_secs.map_or("-".to_string(), |v| format!("{v:.1} s")),
				Fit.text as u8,
				Fit.speed as u8,
				Fit.eta as u8,
				Fit.buttons as u8,
			);
		}
		if Finished {
			break;
		}
		std::thread::sleep(Duration::from_millis(40));
	}
	let IsOk = Worker.join().unwrap();
	println!("finished: ok={IsOk}, bytes={:?}, history bars (0..1): {:?}", Bytes.get(), Stats.bars(Started.elapsed().as_secs_f64()));
	let _ = std::fs::remove_dir_all(&Base);

}

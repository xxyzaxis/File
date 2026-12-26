#[cfg(windows)]
fn main() {

	use rustdecoder::player::Player;
	use rustdecoder::present::{Colorimetry, Converter, Params, fit, rotated_size};
	use std::time::{Duration, Instant};

	let Args: Vec<String> = std::env::args().skip(1).collect();
	let Some(Path) = Args.first() else {
		eprintln!("usage: play_headless <clip> [seconds] [out_w out_h] [--from secs]");
		std::process::exit(2);
	};
	let From: f64 = Args.iter().position(|A| A == "--from").and_then(|I| Args.get(I + 1)).and_then(|S| S.parse().ok()).unwrap_or(0.0);
	let Nums: Vec<f64> = Args.iter().skip(1).take_while(|A| *A != "--from").filter_map(|S| S.parse().ok()).collect();
	let Seconds = Nums.first().copied().unwrap_or(5.0);

	let mut Pl = Player::open(std::path::Path::new(Path), 6).expect("open");
	let Info = Pl.info().clone();
	let (Vw, Vh) = rotated_size(Info.width, Info.height, Info.rotation);
	let (Bw, Bh) = match (Nums.get(1), Nums.get(2)) {
		(Some(W), Some(H)) => (*W as u32, *H as u32),
		_ if Vh > Vw => (1080, 1920),
		_ => (1920, 1080),
	};
	let (Ow, Oh) = fit(Vw, Vh, Bw, Bh);
	println!("{}x{} {}-bit coded, rotation {}, {:.2} fps, shown {Vw}x{Vh} -> output {Ow}x{Oh}", Info.width, Info.height, Info.bit_depth, Info.rotation, Info.frame_rate);
	let mut Conv = Converter::new(Pl.device(), Pl.context()).expect("converter");
	let Colour = Colorimetry::from_vui(&Info.vui, Info.width, Info.height);
	println!("colour: {Colour:?}");
	let Params = Params { colour: Colour, rotation: Info.rotation, flip: false };
	let Target = Conv.create_target(Ow, Oh).expect("target");

	let (Start, End) = Pl.range();
	let Begin = (Start + From).min(End);
	if From > 0.0 {
		Pl.seek(Begin);
	}
	Pl.wait_ahead(Begin, Duration::from_secs(5));
	let T0 = Instant::now();
	Pl.clock.start(Begin);
	let mut Converts = 0u64;
	let mut CpuConvert = Duration::ZERO;
	let mut LastSerial = 0;
	let mut Polls = 0u64;
	let mut WorstGap = 0.0f64;
	let mut LastNew = Instant::now();
	while T0.elapsed().as_secs_f64() < Seconds && !Pl.finished() {
		Polls += 1;
		if let Some(F) = Pl.frame_now()
			&& F.serial != LastSerial
		{
			LastSerial = F.serial;
			let T = Instant::now();
			Conv.convert(&F.source(), &Params, &Target).expect("convert");
			CpuConvert += T.elapsed();
			Converts += 1;
			WorstGap = WorstGap.max(LastNew.elapsed().as_secs_f64());
			LastNew = Instant::now();
		}
		std::thread::sleep(Duration::from_micros(500));
	}
	let Wall = T0.elapsed().as_secs_f64();
	let St = Pl.stats();
	for _ in 0..10 {
		let _ = Conv.read_rgba(&Target);
		if Conv.gpu_time().1 as u64 >= Converts.saturating_sub(4) {
			break;
		}
	}
	let (GpuMs, N) = Conv.gpu_time();
	println!("played {Wall:.2} s of movie time from {Begin:.2} s: {Converts} frames converted ({:.1} fps), {Polls} polls", Converts as f64 / Wall);
	println!("shown {}, dropped {}, late {}, decoded {} (ring {}, most slots in use {})", St.shown, St.dropped, St.late, St.decoded, St.ring, St.max_in_flight);
	println!("longest wait between two new frames {:.1} ms (frame time {:.1} ms)", WorstGap * 1000.0, 1000.0 / Info.frame_rate.max(1.0));
	println!("convert: GPU {GpuMs:.3} ms per frame ({N} measured), CPU to record the commands {:.3} ms", CpuConvert.as_secs_f64() * 1000.0 / Converts.max(1) as f64);
	if let Some(E) = Pl.error() {
		println!("decoder stopped: {E}");
	}

}

#[cfg(not(windows))]
fn main() {}

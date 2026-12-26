#[cfg(windows)]
fn main() {

	use std::sync::Arc;
	use std::time::{Duration, Instant};

	use rustdecoder::audio_out::{AudioOutput, AudioSink, OutputOptions};
	use rustdecoder::playback::Playback;
	use rustdecoder::present::{Colorimetry, Converter, Params, fit, rotated_size};

	let Args: Vec<String> = std::env::args().skip(1).collect();
	let Some(Path) = Args.first() else {
		eprintln!("usage: play_av_headless <clip> [seconds] [--from secs] [--audible]");
		std::process::exit(2);
	};
	let Audible = Args.iter().any(|A| A == "--audible");
	let From: f64 = Args.iter().position(|A| A == "--from").and_then(|I| Args.get(I + 1)).and_then(|S| S.parse().ok()).unwrap_or(0.0);
	let Seconds: f64 = Args.get(1).and_then(|S| S.parse().ok()).unwrap_or(5.0);

	let Out = match AudioOutput::open(OutputOptions { muted: !Audible, volume: 1.0 }) {
		Ok(O) => Some(Arc::new(O)),
		Err(E) => {
			println!("no audio output ({E}): video only, system clock");
			None
		}
	};
	let Sink: Option<Arc<dyn AudioSink>> = Out.clone().map(|O| O as Arc<dyn AudioSink>);
	let mut Pb = Playback::open_with_sink(std::path::Path::new(Path), 6, Sink).expect("open");
	let Info = Pb.player.info().clone();
	match Pb.audio_info() {
		Some(A) => {
			let (Dr, Dc) = Out.as_ref().unwrap().device_format();
			println!(
				"audio: {} {} Hz {} ch, {:.2} s; device {Dr} Hz {Dc} ch{}; {}",
				A.codec,
				A.sample_rate,
				A.channels,
				A.duration,
				if A.sample_rate != Dr { " (resampled)" } else { "" },
				if Audible { "AUDIBLE" } else { "muted" }
			);
		}
		None => println!("no audio ({}), system clock", Pb.audio_note()),
	}
	let (Vw, Vh) = rotated_size(Info.width, Info.height, Info.rotation);
	let (Bw, Bh) = if Vh > Vw { (1080, 1920) } else { (1920, 1080) };
	let (Ow, Oh) = fit(Vw, Vh, Bw, Bh);
	println!("video: {}x{} {}-bit, rotation {}, {:.2} fps -> {Ow}x{Oh}", Info.width, Info.height, Info.bit_depth, Info.rotation, Info.frame_rate);
	let mut Conv = Converter::new(Pb.player.device(), Pb.player.context()).expect("converter");
	let Params = Params { colour: Colorimetry::from_vui(&Info.vui, Info.width, Info.height), rotation: Info.rotation, flip: false };
	let Target = Conv.create_target(Ow, Oh).expect("target");

	let (Start, End) = Pb.player.range();
	let Begin = (Start + From).min(End);
	if From > 0.0 {
		Pb.seek(Begin);
	}
	let T0 = Instant::now();
	Pb.play();
	println!("started in {:.0} ms (preroll)", T0.elapsed().as_secs_f64() * 1000.0);
	let T0 = Instant::now();
	let Clock0 = Pb.time();
	let mut LastSerial = 0;
	let mut LastPts = f64::NAN;
	let mut Converts = 0u64;
	let mut Samples: Vec<(f64, f64, f64, f64)> = Vec::new();
	let mut NextSample = 0.0;
	let mut WorstGap = 0.0f64;
	let mut LastNew = Instant::now();
	while T0.elapsed().as_secs_f64() < Seconds && !Pb.finished() {
		if let Some(F) = Pb.frame()
			&& F.serial != LastSerial
		{
			LastSerial = F.serial;
			LastPts = F.pts;
			Conv.convert(&F.source(), &Params, &Target).expect("convert");
			Converts += 1;
			WorstGap = WorstGap.max(LastNew.elapsed().as_secs_f64());
			LastNew = Instant::now();
		}
		let Wall = T0.elapsed().as_secs_f64();
		if Wall >= NextSample && LastPts.is_finite() {
			NextSample += 0.25;
			let Clock = Pb.time();
			let Audio = Pb.audio_position().unwrap_or(Clock);
			Samples.push((Wall, LastPts - Audio, LastPts - Clock, Clock - Audio));
		}
		std::thread::sleep(Duration::from_micros(500));
	}
	let Wall = T0.elapsed().as_secs_f64();
	let ClockAdv = Pb.time() - Clock0;
	let St = Pb.stats();
	println!("played {Wall:.2} s wall, movie clock advanced {ClockAdv:.3} s, {Converts} pictures converted ({:.1} fps)", Converts as f64 / Wall);
	println!("shown {}, dropped {}, late {}, decoded {} (ring {}, most slots in use {})", St.shown, St.dropped, St.late, St.decoded, St.ring, St.max_in_flight);
	println!("longest wait between two new pictures {:.1} ms (frame time {:.1} ms)", WorstGap * 1000.0, 1000.0 / Info.frame_rate.max(1.0));
	if Pb.has_audio() {
		println!("A/V drift (picture pts - sound heard, ms), every 0.25 s:");
		for (T, D, Dc, Ca) in &Samples {
			println!("  {T:5.2} s  {:+7.2}   (picture - clock {:+6.2}, clock - sound {:+6.3})", D * 1000.0, Dc * 1000.0, Ca * 1000.0);
		}
		let N = Samples.len().max(1) as f64;
		let Mean = Samples.iter().map(|S| S.1).sum::<f64>() / N;
		let (Lo, Hi) = Samples.iter().fold((f64::MAX, f64::MIN), |(L, H), S| (L.min(S.1), H.max(S.1)));
		let Slope = if Samples.len() > 2 {
			let (Sx, Sy): (f64, f64) = Samples.iter().fold((0.0, 0.0), |A, S| (A.0 + S.0, A.1 + S.1));
			let (Mx, My) = (Sx / N, Sy / N);
			let Num: f64 = Samples.iter().map(|S| (S.0 - Mx) * (S.1 - My)).sum();
			let Den: f64 = Samples.iter().map(|S| (S.0 - Mx).powi(2)).sum();
			Num / Den
		} else {
			0.0
		};
		println!("drift: mean {:+.2} ms, min {:+.2}, max {:+.2}, trend {:+.3} ms per second (one frame is {:.1} ms)", Mean * 1000.0, Lo * 1000.0, Hi * 1000.0, Slope * 1000.0, 1000.0 / Info.frame_rate.max(1.0));
		if let Some(O) = &Out {
			println!("audio under-runs {}, device periods {}", O.underruns(), O.device_periods());
		}
	}
	if let Some(E) = Pb.player.error() {
		println!("decoder stopped: {E}");
	}

}

#[cfg(not(windows))]
fn main() {}

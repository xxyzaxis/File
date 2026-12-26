#[cfg(windows)]
fn png(path: &std::path::Path, C: &rustdecoder::window::Capture) {

	use std::io::Write;
	let mut Raw = Vec::with_capacity((C.width * C.height * 4 + C.height) as usize);
	for Y in 0..C.height {
		Raw.push(0);
		for X in 0..C.width {
			let P = C.pixel(X, Y);
			Raw.extend_from_slice(&[P[0], P[1], P[2], 255]);
		}
	}
	let mut Z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
	Z.write_all(&Raw).unwrap();
	let Data = Z.finish().unwrap();
	let mut Out = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
	let mut Chunk = |Kind: &[u8; 4], Body: &[u8]| {
		Out.extend_from_slice(&(Body.len() as u32).to_be_bytes());
		let mut C = crc32fast::Hasher::new();
		C.update(Kind);
		C.update(Body);
		Out.extend_from_slice(Kind);
		Out.extend_from_slice(Body);
		Out.extend_from_slice(&C.finalize().to_be_bytes());
	};
	let mut Ihdr = Vec::new();
	Ihdr.extend_from_slice(&C.width.to_be_bytes());
	Ihdr.extend_from_slice(&C.height.to_be_bytes());
	Ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
	Chunk(b"IHDR", &Ihdr);
	Chunk(b"IDAT", &Data);
	Chunk(b"IEND", &[]);
	std::fs::write(path, Out).unwrap();

}

#[cfg(windows)]
fn main() {

	use std::path::Path;
	use std::time::{Duration, Instant};

	use rustdecoder::window::{Placement, VideoWindow, WindowOptions};

	let Args: Vec<String> = std::env::args().skip(1).collect();
	let Some(path) = Args.first() else {
		eprintln!("usage: play_window <clip> [seconds] [--size WxH] [--audible] [--save dir]");
		std::process::exit(2);
	};
	let Audible = Args.iter().any(|A| A == "--audible");
	let Seconds: f64 = Args.get(1).and_then(|S| S.parse().ok()).unwrap_or(5.0);
	let (W, H) = Args
		.iter()
		.position(|A| A == "--size")
		.and_then(|I| Args.get(I + 1))
		.and_then(|S| S.split_once('x'))
		.and_then(|(W, H)| Some((W.parse::<u32>().ok()?, H.parse::<u32>().ok()?)))
		.unwrap_or((800, 600));
	let Save = Args.iter().position(|A| A == "--save").and_then(|I| Args.get(I + 1)).map(std::path::PathBuf::from);
	if let Some(D) = &Save {
		let _ = std::fs::create_dir_all(D);
	}

	let Bg = [0.10, 0.12, 0.35, 1.0];
	let T0 = Instant::now();
	let Win = match VideoWindow::open(
		Path::new(path),
		Placement::TopLevel { title: "rustdecoder play_window".into(), width: W, height: H },
		WindowOptions { background: Bg, audio: true, muted: !Audible, volume: 1.0, ..Default::default() },
	) {
		Ok(v) => v,
		Err(E) => {
			eprintln!("open: {E}");
			std::process::exit(1);
		}
	};
	let St = Win.state();
	println!("opened in {:.0} ms: {} {}x{} picture in a {}x{} window; {}", T0.elapsed().as_secs_f64() * 1000.0, St.codec, St.video_size.0, St.video_size.1, St.size.0, St.size.1, if Audible { "AUDIBLE" } else { "muted" });
	println!("audio: {}", if St.has_audio { "yes".to_string() } else { format!("no ({})", St.audio_note) });

	let Describe = |Name: &str, C: &rustdecoder::window::Capture| {
		let (Cx, Cy) = (C.width / 2, C.height / 2);
		let Centre = C.mean(Cx.saturating_sub(8), Cy.saturating_sub(8), 16, 16);
		let Corner = C.pixel(2, 2);
		println!("  capture {Name}: {}x{}, corner rgb {:?}, centre mean rgb [{:.0} {:.0} {:.0}]", C.width, C.height, &Corner[..3], Centre[0], Centre[1], Centre[2]);
		if let Some(D) = &Save {
			png(&D.join(format!("{Name}.png")), C);
		}
	};

	let Start = Instant::now();
	let mut Samples: Vec<(f64, f64)> = Vec::new();
	let mut NextSample = 0.0;
	let mut Captured = [false; 3];
	while Start.elapsed().as_secs_f64() < Seconds {
		let El = Start.elapsed().as_secs_f64();
		let S = Win.state();
		if El >= NextSample {
			NextSample += 0.25;
			if let (Some(P), Some(A)) = (S.picture, S.audio_position) {
				Samples.push((El, P - A));
			}
		}
		for (I, Frac) in [0.25, 0.5, 0.75].into_iter().enumerate() {
			if !Captured[I] && El >= Seconds * Frac {
				Captured[I] = true;
				match Win.capture() {
					Ok(C) => Describe(&format!("at-{}pct", (Frac * 100.0) as u32), &C),
					Err(E) => println!("  capture failed: {E}"),
				}
			}
		}
		if S.ended || S.error.is_some() {
			break;
		}
		std::thread::sleep(Duration::from_millis(5));
	}
	let S = Win.state();
	println!("played {:.2} s: position {:.2} / {:.2} s, presented {}, shown {}, dropped {}, late {}", Start.elapsed().as_secs_f64(), S.position, S.duration, S.presented, S.shown, S.dropped, S.late);
	if !Samples.is_empty() {
		let N = Samples.len() as f64;
		let Mean = Samples.iter().map(|S| S.1).sum::<f64>() / N;
		let (Lo, Hi) = Samples.iter().fold((f64::MAX, f64::MIN), |(L, H), S| (L.min(S.1), H.max(S.1)));
		println!("A/V offset (picture pts - sound heard): mean {:+.2} ms, min {:+.2}, max {:+.2} over {} samples", Mean * 1000.0, Lo * 1000.0, Hi * 1000.0, Samples.len());
	}
	if let Some(E) = &S.error {
		println!("stopped with: {E}");
	}

	Win.pause();
	std::thread::sleep(Duration::from_millis(150));
	let Before = Win.state().presented;
	std::thread::sleep(Duration::from_millis(500));
	let After = Win.state().presented;
	println!("paused for 0.5 s: {} presents", After - Before);

	Win.seek(S.duration * 0.5);
	std::thread::sleep(Duration::from_millis(400));
	if let Ok(C) = Win.capture() {
		Describe("after-seek", &C);
	}
	let St = Win.state();
	println!("after seek: position {:.2}, picture {:?}, presented {}", St.position, St.picture, St.presented);

	unsafe {
		use windows::Win32::Foundation::HWND;
		use windows::Win32::UI::WindowsAndMessaging::*;
		let _ = SetWindowPos(HWND(Win.hwnd() as *mut _), None, 0, 0, 500, 500, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
	}
	std::thread::sleep(Duration::from_millis(300));
	if let Ok(C) = Win.capture() {
		Describe("after-resize", &C);
	}
	println!("closing");
	drop(Win);

}

#[cfg(not(windows))]
fn main() {}

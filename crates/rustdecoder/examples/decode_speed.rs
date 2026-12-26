#[cfg(windows)]
fn main() {

	let Args: Vec<String> = std::env::args().skip(1).collect();
	let Verbose = Args.iter().any(|A| A == "-v");
	let Args: Vec<&String> = Args.iter().filter(|A| *A != "-v").collect();
	let Some(Path) = Args.first() else {
		eprintln!("usage: decode_speed <clip> [frames] [-v]");
		std::process::exit(2);
	};
	let Max: usize = Args.get(1).and_then(|S| S.parse().ok()).unwrap_or(usize::MAX);
	let mut Dec = rustdecoder::VideoDecoder::open(std::path::Path::new(Path)).expect("open");
	let Info = Dec.info().clone();
	println!("{} {}x{} {}-bit, {} samples, {:.2} fps, adapter {}", Dec.codec_name(), Info.width, Info.height, Info.bit_depth, Info.frame_count, Info.frame_rate, Dec.adapter());
	let T0 = std::time::Instant::now();
	let mut N = 0usize;
	while N < Max {
		let Some(F) = Dec.next_frame().expect("decode") else { break };
		if Verbose {
			println!("frame {N}: POC {} pts {} surface {}", F.poc, F.pts, F.index);
		}
		N += 1;
	}
	Dec.wait_idle().expect("wait");
	let S = T0.elapsed().as_secs_f64();
	println!("{N} frames in {S:.3} s: {:.1} fps (GPU decode, no read-back; ConfigBitstreamRaw {:?}, short slice format)", N as f64 / S, Dec.config_bitstream_raw());

}

#[cfg(not(windows))]
fn main() {}

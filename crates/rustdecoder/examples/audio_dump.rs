#[cfg(windows)]
fn main() {

	let Path = std::env::args().nth(1).expect("usage: audio_dump <file>");
	eprintln!("opening");
	let mut D = match rustdecoder::audio::AudioDecoder::open(std::path::Path::new(&Path)) {
		Ok(Some(D)) => D,
		Ok(None) => return println!("no audio track"),
		Err(E) => return println!("open failed: {E}"),
	};
	println!("{:?}", D.info());
	let (mut Blocks, mut Frames, mut First) = (0, 0usize, None);
	let Ch = D.info().channels as usize;
	loop {
		match D.next_block() {
			Ok(Some(B)) => {
				First.get_or_insert(B.pts);
				Blocks += 1;
				Frames += B.samples.len() / Ch;
				if Blocks <= 3 {
					eprintln!("block {Blocks}: pts {:.6}, {} frames", B.pts, B.samples.len() / Ch);
				}
			}
			Ok(None) => break,
			Err(E) => return println!("decode failed: {E}"),
		}
	}
	println!("{Blocks} blocks, {Frames} frames, first pts {:?}", First);

}
#[cfg(not(windows))]
fn main() {}

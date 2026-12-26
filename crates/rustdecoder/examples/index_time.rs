use std::fs::File;
use std::time::Instant;

fn main() {

	let Path = std::env::args().nth(1).expect("usage: index_time <file>");
	let Size = std::fs::metadata(&Path).unwrap().len();
	let mut F = File::open(&Path).unwrap();
	let T = Instant::now();
	let Movie = rustdecoder::container::read(&mut F).unwrap();
	let Dt = T.elapsed();
	println!("{Path}: {:.2} GB indexed in {:.2} s ({:.0} MB/s), {:.1} s long", Size as f64 / 1e9, Dt.as_secs_f64(), Size as f64 / 1e6 / Dt.as_secs_f64(), Movie.duration_secs());
	let mut Buf = Vec::new();
	for Tr in &Movie.tracks {
		println!("  track {} {:?} {} samples, {}x{}, {} Hz {} ch, codec {:?}", Tr.id, Tr.kind, Tr.samples.len(), Tr.width, Tr.height, Tr.sample_rate, Tr.channels, std::mem::discriminant(&Tr.codec));
		if !Tr.samples.is_empty() {
			let Mid = Tr.samples.len() / 2;
			let T = Instant::now();
			Tr.read_sample(&mut F, Mid, &mut Buf).unwrap();
			println!("    sample {Mid} ({} bytes) read in {:.2} ms", Buf.len(), T.elapsed().as_secs_f64() * 1000.0);
		}
	}

}

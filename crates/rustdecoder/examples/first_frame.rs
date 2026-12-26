#[cfg(windows)]
fn main() {

	use std::io::Write;

	let Args: Vec<String> = std::env::args().skip(1).collect();
	if Args.len() < 2 {
		eprintln!("usage: first_frame <clip> <out.png> [frame index]");
		std::process::exit(2);
	}
	let Index: usize = Args.get(2).and_then(|S| S.parse().ok()).unwrap_or(0);
	let mut Dec = rustdecoder::VideoDecoder::open(std::path::Path::new(&Args[0])).expect("open");
	let mut Frame = None;
	for _ in 0..=Index {
		Frame = Dec.next_frame().expect("decode");
		if Frame.is_none() {
			break;
		}
	}
	let Frame = Frame.expect("the clip has fewer frames");
	let P = Dec.read_back(&Frame).expect("read back");
	println!("{}x{} {}-bit, POC {}, adapter {}", P.width, P.height, P.bit_depth, Frame.poc, Dec.adapter());

	let (W, H) = (P.width as usize, P.height as usize);
	println!("mean luma {:.1}", P.y.iter().map(|&V| V as f64).sum::<f64>() / P.y.len() as f64);
	let Shift = P.bit_depth as u32 - 8;
	let mut Rgb = Vec::with_capacity(W * H * 3);
	for Y in 0..H {
		for X in 0..W {
			let Yy = (P.y[Y * W + X] >> Shift) as f32;
			let C = (Y / 2) * W + (X / 2) * 2;
			let (U, V) = ((P.uv[C] >> Shift) as f32 - 128.0, (P.uv[C + 1] >> Shift) as f32 - 128.0);
			let L = (Yy - 16.0) * (255.0 / 219.0);
			let (U, V) = (U * (255.0 / 224.0), V * (255.0 / 224.0));
			let R = L + 1.5748 * V;
			let G = L - 0.1873 * U - 0.4681 * V;
			let B = L + 1.8556 * U;
			Rgb.extend_from_slice(&[R.clamp(0.0, 255.0) as u8, G.clamp(0.0, 255.0) as u8, B.clamp(0.0, 255.0) as u8]);
		}
	}
	std::fs::write(&Args[1], png(W as u32, H as u32, &Rgb)).expect("write");
	println!("wrote {}", Args[1]);
	let _ = std::io::stdout().flush();

}

#[cfg(windows)]
fn png(W: u32, H: u32, Rgb: &[u8]) -> Vec<u8> {

	use std::io::Write;
	let mut Raw = Vec::with_capacity(Rgb.len() + H as usize);
	for Row in Rgb.chunks(W as usize * 3) {
		Raw.push(0);
		Raw.extend_from_slice(Row);
	}
	let mut Z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
	Z.write_all(&Raw).unwrap();
	let Idat = Z.finish().unwrap();
	let mut Out = b"\x89PNG\r\n\x1a\n".to_vec();
	let mut Chunk = |Kind: &[u8; 4], Data: &[u8]| {
		Out.extend_from_slice(&(Data.len() as u32).to_be_bytes());
		Out.extend_from_slice(Kind);
		Out.extend_from_slice(Data);
		let mut C = crc32fast::Hasher::new();
		C.update(Kind);
		C.update(Data);
		Out.extend_from_slice(&C.finalize().to_be_bytes());
	};
	let mut Ihdr = Vec::new();
	Ihdr.extend_from_slice(&W.to_be_bytes());
	Ihdr.extend_from_slice(&H.to_be_bytes());
	Ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
	Chunk(b"IHDR", &Ihdr);
	Chunk(b"IDAT", &Idat);
	Chunk(b"IEND", &[]);
	Out

}

#[cfg(not(windows))]
fn main() {}

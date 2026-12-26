fn main() {

	let mut Args = std::env::args().skip(1);
	let Out = std::path::PathBuf::from(Args.next().expect("out dir"));
	let Size: u32 = Args.next().expect("size").parse().unwrap();
	std::fs::create_dir_all(&Out).unwrap();
	for (I, F) in Args.enumerate() {
		let P = std::path::Path::new(&F);
		let T = std::time::Instant::now();
		let R = fw_win::psd_thumb::thumbnail(P, Size);
		let Ms = T.elapsed().as_millis();
		let Mb = std::fs::metadata(P).map(|M| M.len() >> 20).unwrap_or(0);
		match R {
			Some(B) => {
				let mut D = B.data;
				for Px in D.chunks_exact_mut(4) {
					Px.swap(0, 2);
				}
				image::RgbaImage::from_raw(B.width, B.height, D).unwrap().save(Out.join(format!("{I:02}.png"))).unwrap();
				println!("{I:02} ok   {:>4}x{:<4} {Ms:>5} ms {Mb:>5} MB  {F}", B.width, B.height);
			}
			None => println!("{I:02} NONE           {Ms:>5} ms {Mb:>5} MB  {F}"),
		}
	}

}

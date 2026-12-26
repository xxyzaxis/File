use std::time::Instant;

fn main() -> anyhow::Result<()> {

	let Path = std::env::args().nth(1).expect("dosya yolu");
	let T = Instant::now();
	let M = fw_player::open(std::path::Path::new(&Path))?;
	let Opened = T.elapsed();
	let V = M.info().video.clone().expect("video");
	let Fps = V.frame_rate.as_f64();
	let N = (M.duration() * Fps).floor() as usize;
	let T = Instant::now();
	for I in 0..N {
		M.frame_at(I as f64 / Fps)?;
	}
	let El = T.elapsed();
	println!("{}x{} {} kare: açma {:?}, çözme {:.1} kare/s", V.width, V.height, N, Opened, N as f64 / El.as_secs_f64());
	let F = M.frame_at(0.0)?;
	for (W, H) in [(1600u32, 900u32), (V.width, V.height)] {
		let T = Instant::now();
		for _ in 0..20 {
			std::hint::black_box(fw_player::to_bgra(&F, W, H));
		}
		println!("  BGRA {W}x{H}: {:.2} ms/kare", T.elapsed().as_secs_f64() * 1000.0 / 20.0);
	}
	Ok(())

}

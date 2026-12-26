use std::time::Instant;

use fw_core::desktop::geom::Rect;
use fw_win::snip::capture;
use fw_win::snip::clip::{self, ClipApi, Format};
use fw_win::snip::encode::Formats;
use fw_win::snip::frame::{Frame, Shot};
use fw_win::snip::geom;

struct Counting {
	calls: Vec<String>,
}

impl ClipApi for Counting {
	fn open(&mut self) -> Result<(), String> {

		self.calls.push("open".into());
		Ok(())

	}
	fn empty(&mut self) -> Result<(), String> {

		self.calls.push("empty".into());
		Ok(())

	}
	fn set(&mut self, F: Format, B: &[u8]) -> Result<(), String> {

		self.calls.push(format!("set {F:?} {} bytes", B.len()));
		Ok(())

	}
	fn close(&mut self) {
		self.calls.push("close".into());
	}
}

fn main() {

	let Aware = fw_win::desktop::monitors::make_process_per_monitor_aware();
	println!("per-monitor aware: {Aware}");
	let Monitors = capture::monitors();
	for (I, M) in Monitors.iter().enumerate() {
		println!("monitor {I}: {}x{} at ({}, {}), scale {:.2}", M.rect.width(), M.rect.height(), M.rect.left, M.rect.top, M.scale);
	}
	let Limit = geom::virtual_screen(&Monitors);
	println!("virtual screen: {}x{} at ({}, {})", Limit.width(), Limit.height(), Limit.left, Limit.top);

	let T = Instant::now();
	let Captured = match capture::capture_all() {
		Ok(C) => C,
		Err(E) => {
			println!("capture FAILED: {E}");
			std::process::exit(1);
		}
	};
	println!("capture_all: {} ms in all (pixel copy {} ms)", T.elapsed().as_millis(), Captured.took.as_millis());
	let mut AllOk = Captured.shot.parts.len() == Monitors.len();
	let mut Bytes = 0usize;
	for (I, (rect, F)) in Captured.shot.parts.iter().enumerate() {
		let SizeOk = F.width as i32 == rect.width() && F.height as i32 == rect.height() && F.is_consistent();
		let Uniform = F.bgra.as_chunks::<4>().0.iter().all(|P| P == &F.bgra[..4]);
		let Opaque = F.bgra.as_chunks::<4>().0.iter().all(|P| P[3] == 255);
		Bytes += F.bgra.len();
		println!("picture {I}: {}x{} (monitor {}x{}), size matches: {SizeOk}, opaque: {Opaque}, single colour: {Uniform}", F.width, F.height, rect.width(), rect.height());
		AllOk &= SizeOk && Opaque;
	}
	println!("pictures held: {} bytes ({:.1} MB)", Bytes, Bytes as f64 / 1_048_576.0);
	println!("windows the window mode can pick: {}", Captured.windows.len());
	let InLimit = Captured.windows.iter().filter(|W| !W.rect.intersect(&Limit).is_empty()).count();
	println!("  of them on the screen: {InLimit}");

	let Mid = ((Limit.left + Limit.right) / 2, (Limit.top + Limit.bottom) / 2);
	let Region = Rect::new(Mid.0 - 300, Mid.1 - 200, Mid.0 + 300, Mid.1 + 200);
	let T = Instant::now();
	let Cut = Captured.shot.crop(Region);
	println!("crop of a {}x{} region from the real capture: {:?} in {} ms", Region.width(), Region.height(), Cut.as_ref().map(|F| (F.width, F.height)), T.elapsed().as_millis());
	AllOk &= Cut.as_ref().is_some_and(|F| (F.width as i32, F.height as i32) == (Region.width(), Region.height()));
	drop(Cut);
	drop(Captured);

	let MadeUp = Shot {
		parts: Monitors
			.iter()
			.map(|M| {
				let (W, H) = (M.rect.width() as u32, M.rect.height() as u32);
				let mut F = Frame::filled(W, H, [0, 0, 0, 255]);
				for (I, Px) in F.bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
					Px[0] = (I % W as usize) as u8;
					Px[1] = (I / W as usize) as u8;
					Px[2] = ((I / 7) % 251) as u8;
				}
				(M.rect, F)
			})
			.collect(),
	};
	let Full = MadeUp.crop(Region).expect("the made-up cut");
	let T = Instant::now();
	let Formats = Formats::of(&Full);
	println!("formats of a {}x{} picture: dib {} bytes, dibv5 {} bytes, png {} bytes, in {} ms", Full.width, Full.height, Formats.dib.len(), Formats.dibv5.len(), Formats.png.len(), T.elapsed().as_millis());
	let Whole = MadeUp.crop(Monitors.first().map_or(Region, |M| M.rect)).expect("a whole monitor");
	let T = Instant::now();
	let Big = Formats::of(&Whole);
	println!("formats of a whole first monitor ({}x{}): png {} bytes, all three in {} ms", Whole.width, Whole.height, Big.png.len(), T.elapsed().as_millis());
	AllOk &= Formats.is_complete() && Big.is_complete();

	let mut Fake = Counting { calls: Vec::new() };
	let R = clip::write(&mut Fake, &Formats);
	println!("clipboard writer against a fake: {R:?}; calls: {}", Fake.calls.join(", "));
	AllOk &= R.is_ok() && Fake.calls.first().map(String::as_str) == Some("open") && Fake.calls.last().map(String::as_str) == Some("close");

	println!("{}", if AllOk { "ALL OK" } else { "SOMETHING IS WRONG" });
	std::process::exit(if AllOk { 0 } else { 2 });

}

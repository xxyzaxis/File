use std::time::Duration;

use rustdecoder::window::{Placement, VideoWindow, WindowOptions};

fn private_and_handles() -> (f64, u32) {

	use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
	use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
	unsafe {
		let mut M = PROCESS_MEMORY_COUNTERS_EX { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
		let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut M as *mut _ as *mut PROCESS_MEMORY_COUNTERS, M.cb);
		let mut H = 0u32;
		let _ = GetProcessHandleCount(GetCurrentProcess(), &mut H);
		(M.PrivateUsage as f64 / 1048576.0, H)
	}

}

fn main() {

	let mut A = std::env::args().skip(1);
	let Clip = std::path::PathBuf::from(A.next().expect("clip"));
	let Rounds: usize = A.next().map_or(20, |S| S.parse().unwrap());
	if std::env::var_os("SOAK_HWDEC_ONLY").is_some() {
		let (Profile, Format) = rustdecoder::d3d11::h264_profile();
		let G = rustdecoder::d3d11::Gpu::open(&Profile, Format).expect("gpu");
		for I in 0..Rounds {
			let D = rustdecoder::d3d11::HwDecoder::new(&G, &Profile, Format, 640, 368, 8).expect("decoder");
			drop(D);
			unsafe {
				G.context.Flush();
			}
			let (Mb, H) = private_and_handles();
			if I == 0 || (I + 1) % 5 == 0 {
				println!("after hw decoder {:2}: {Mb:6.1} MB private, {H} handles", I + 1);
			}
		}
		return;
	}
	if std::env::var_os("SOAK_DEVICE_ONLY").is_some() {
		for I in 0..Rounds {
			let (Profile, Format) = rustdecoder::d3d11::h264_profile();
			let G = rustdecoder::d3d11::Gpu::open(&Profile, Format).expect("gpu");
			drop(G);
			let (Mb, H) = private_and_handles();
			if I == 0 || (I + 1) % 5 == 0 {
				println!("after device {:2}: {Mb:6.1} MB private, {H} handles", I + 1);
			}
		}
		return;
	}
	if std::env::var_os("SOAK_DECODER_ONLY").is_some() {
		for I in 0..Rounds {
			let mut D = rustdecoder::video::VideoDecoder::open(&Clip).expect("open");
			let Frames: usize = std::env::var("SOAK_FRAMES").ok().and_then(|V| V.parse().ok()).unwrap_or(10);
			for _ in 0..Frames {
				let _ = D.next_frame();
			}
			drop(D);
			let (Mb, H) = private_and_handles();
			if I == 0 || (I + 1) % 5 == 0 {
				println!("after decoder {:2}: {Mb:6.1} MB private, {H} handles", I + 1);
			}
		}
		return;
	}
	for I in 0..Rounds {
		let Audio = std::env::var_os("SOAK_NO_AUDIO").is_none();
		let Opts = WindowOptions { muted: true, visible: false, audio: Audio, ..Default::default() };
		let W = VideoWindow::open(&Clip, Placement::TopLevel { title: "soak".into(), width: 640, height: 360 }, Opts).expect("open");
		std::thread::sleep(Duration::from_millis(1200));
		W.seek_fraction(0.5);
		std::thread::sleep(Duration::from_millis(400));
		drop(W);
		std::thread::sleep(Duration::from_millis(300));
		let (Mb, H) = private_and_handles();
		if I == 0 || (I + 1) % 5 == 0 {
			println!("after window {:2}: {Mb:6.1} MB private, {H} handles", I + 1);
		}
	}

}

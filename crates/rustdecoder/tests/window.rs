#![cfg(windows)]

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::*;
use rustdecoder::window::{Placement, VideoWindow, WindowEvent, WindowOptions};

const BG: [f32; 4] = [0.0, 0.5, 1.0, 1.0];

fn open(Clip: &Path, W: u32, H: u32) -> Option<VideoWindow> {

	let Opts = WindowOptions { background: BG, audio: false, visible: false, autoplay: true, ..Default::default() };
	match VideoWindow::open(Clip, Placement::TopLevel { title: "rustdecoder test".into(), width: W, height: H }, Opts) {
		Ok(V) => Some(V),
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			None
		}
		Err(E) => panic!("open: {E}"),
	}

}

fn wait_for(What: &str, mut F: impl FnMut() -> bool) {

	let T0 = Instant::now();
	while !F() {
		assert!(T0.elapsed() < Duration::from_secs(20), "timed out waiting for {What}");
		std::thread::sleep(Duration::from_millis(5));
	}

}

fn resize(Win: &VideoWindow, W: i32, H: i32) {

	use windows::Win32::Foundation::{HWND, RECT};
	use windows::Win32::UI::WindowsAndMessaging::*;
	unsafe {
		let Hwnd = HWND(Win.hwnd() as *mut _);
		let mut R = RECT { left: 0, top: 0, right: W, bottom: H };
		let _ = AdjustWindowRectEx(&mut R, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0));
		let _ = SetWindowPos(Hwnd, None, 0, 0, R.right - R.left, R.bottom - R.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
	}

}

fn is_bg(C: &[f64]) -> bool {
	(0..3).all(|I| (C[I] - BG[I] as f64 * 255.0).abs() <= 0.5)
}

fn px(C: &[u8]) -> [f64; 3] {
	[C[0] as f64, C[1] as f64, C[2] as f64]
}

fn run(Clip: &Path) {

	let Some(Win) = open(Clip, 640, 480) else { return };
	wait_for("the first pictures", || Win.state().picture.is_some() && Win.state().presented >= 3);
	let St = Win.state();
	assert_eq!(St.size, (640, 480), "client size");
	assert_eq!(St.video_size, (640, 360));
	eprintln!("{} {}x{} in {}x{}: presented {}", St.codec, St.video_size.0, St.video_size.1, St.size.0, St.size.1, St.presented);

	let C = Win.capture().unwrap();
	assert_eq!((C.width, C.height), (640, 480));
	for (X, Y) in [(0, 0), (639, 0), (320, 30), (0, 59), (639, 479), (320, 450), (10, 420 + 1)] {
		assert!(is_bg(&px(&C.pixel(X, Y))), "bar pixel at {X},{Y}: {:?}", C.pixel(X, Y));
	}
	let PictureRows = (60..420).map(|Y| C.mean(0, Y, 640, 1)).collect::<Vec<_>>();
	assert!(PictureRows.iter().all(|m| !is_bg(m)), "the bars reach into the picture");
	let Mid = C.mean(300, 200, 40, 40);
	assert!(Mid.iter().any(|&v| v > 5.0), "the picture is black: {Mid:?}");

	Win.pause();
	wait_for("pause", || !Win.state().playing);
	std::thread::sleep(Duration::from_millis(150));
	let Before = Win.state().presented;
	std::thread::sleep(Duration::from_millis(600));
	let After = Win.state().presented;
	eprintln!("paused for 0.6 s: {} presents", After - Before);
	assert_eq!(Before, After, "a paused window kept presenting");

	let Was = Win.state().picture;
	Win.seek(1.5);
	wait_for("the picture after the seek", || Win.state().picture.is_some_and(|P| (P - 1.5).abs() < 0.04));
	std::thread::sleep(Duration::from_millis(100));
	let N = Win.state().presented;
	assert!(N >= After + 1 && N <= After + 3, "presents for one seek: {}", N - After);
	assert_ne!(Was, Win.state().picture);
	let C2 = Win.capture().unwrap();
	assert_ne!(C.bgra, C2.bgra, "the picture did not change with the seek");

	resize(&Win, 300, 600);
	wait_for("the resize", || Win.state().size == (300, 600));
	let C3 = Win.capture().unwrap();
	assert_eq!((C3.width, C3.height), (300, 600));
	assert!(is_bg(&px(&C3.pixel(150, 100))), "{:?}", C3.pixel(150, 100));
	assert!(is_bg(&px(&C3.pixel(150, 500))), "{:?}", C3.pixel(150, 500));
	assert!(!is_bg(&px(&C3.pixel(150, 300))), "{:?}", C3.pixel(150, 300));
	eprintln!("resized to 300x600: capture {}x{}, bars and picture as expected", C3.width, C3.height);

	let P0 = Win.state().presented;
	Win.play();
	wait_for("playing", || Win.state().presented >= P0 + 10);
	assert!(Win.take_events().is_empty());
	drop(Win);

}

#[test]
fn hevc_into_a_hidden_window() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	run(&make_clip("w_hevc.mp4", "yuv420p", "bframes=2:keyint=30", false));

}

#[test]
fn h264_into_a_hidden_window() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	run(&make_h264_clip("w_h264.mp4", "bframes=3:keyint=30:scenecut=0", false));

}

#[test]
fn volume_mute_and_end_of_stream() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_h264_clip("w_h264_end.mp4", "bframes=2:keyint=30", false);
	let Some(Win) = open(&Clip, 320, 180) else { return };
	Win.set_volume(0.3);
	Win.set_muted(true);
	wait_for("the end", || Win.state().ended);
	let St = Win.state();
	eprintln!("ended at {:.2} of {:.2} s, {} shown, {} dropped", St.position, St.duration, St.shown, St.dropped);
	assert!(!St.playing);
	assert!((St.position - St.duration).abs() < 0.05);
	assert!(St.shown >= 85, "{} pictures shown of 90", St.shown);
	Win.play();
	wait_for("the restart", || Win.state().playing && !Win.state().ended);
	assert!(Win.state().position < 1.5);
	let _ = WindowEvent::Click;

}

#[test]
fn mouse_messages_become_events() {

	use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
	use windows::Win32::UI::Controls::WM_MOUSELEAVE;
	use windows::Win32::UI::WindowsAndMessaging::*;
	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_h264_clip("w_h264_events.mp4", "bframes=2:keyint=30", false);
	let Some(Win) = open(&Clip, 320, 180) else { return };
	let Hwnd = HWND(Win.hwnd() as *mut _);
	let Post = |M: u32, Wp: usize| unsafe {
		let _ = PostMessageW(Some(Hwnd), M, WPARAM(Wp), LPARAM((20 << 16) | 30));
	};
	Post(WM_MOUSEMOVE, 0);
	Post(WM_MOUSEMOVE, 0);
	Post(WM_MOUSEMOVE, 0);
	Post(WM_LBUTTONDOWN, 1);
	Post(WM_LBUTTONDBLCLK, 1);
	Post(WM_MOUSEWHEEL, (120u16 as usize) << 16);
	Post(WM_MOUSELEAVE, 0);
	let mut Got = Vec::new();
	wait_for("the events", || {
		Got.extend(Win.take_events());
		Got.iter().position(|E| *E == WindowEvent::Wheel(120)).is_some_and(|I| Got[I..].contains(&WindowEvent::Leave))
	});
	let Moves = Got.iter().filter(|E| **E == WindowEvent::MouseMove).count();
	assert!((1..=2).contains(&Moves), "{Got:?}");
	assert_eq!(Got.last(), Some(&WindowEvent::Leave));
	Got.retain(|E| *E != WindowEvent::Leave);
	Got.dedup();
	assert_eq!(Got, [WindowEvent::MouseMove, WindowEvent::Click, WindowEvent::DoubleClick, WindowEvent::Wheel(120)]);

}

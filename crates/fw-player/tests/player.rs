use std::path::PathBuf;
use std::time::{Duration, Instant};

use fw_player::{AudioSink, Clock, NullSink, Player, open};

fn data(Name: &str) -> PathBuf {
	PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(Name)
}

fn wait_until(mut F: impl FnMut() -> bool, Ms: u64) {

	let T = Instant::now();
	while !F() && T.elapsed() < Duration::from_millis(Ms) {
		std::thread::sleep(Duration::from_millis(5));
	}

}

#[test]
fn clock_follows_audio_sink() {

	let mut S = NullSink::new(48000, 2);
	S.advance_frames(24000);
	assert!((Clock::audio(&S).now() - 0.5).abs() < 1e-6);

}

#[test]
fn null_sink_does_not_play_ahead_of_what_was_written() {

	let mut S = NullSink::new(48000, 2);
	S.pause(false);
	let N = S.write(&vec![0.0; 480 * 2]);
	assert_eq!(N, 480);
	std::thread::sleep(Duration::from_millis(50));
	assert_eq!(S.played_frames(), 480);

}

#[test]
fn plays_to_end_and_reports() {

	let mut P = Player::new(open(&data("h264.mp4")).unwrap(), Box::new(NullSink::new(48000, 2)));
	P.play();
	wait_until(|| P.state().ended, 3000);
	assert!(P.state().ended);
	assert!(P.state().position >= 0.95);

}

#[test]
fn audio_file_plays_on_audio_clock() {

	let mut P = Player::new(open(&data("silent.mp3")).unwrap(), Box::new(NullSink::new(48000, 2)));
	P.play();
	std::thread::sleep(Duration::from_millis(300));
	let Pos = P.state().position;
	assert!(Pos > 0.1 && Pos < 0.6, "position {Pos}");

}

#[test]
fn seek_shows_right_frame() {

	let mut P = Player::new(open(&data("h264.mp4")).unwrap(), Box::new(NullSink::new(48000, 2)));
	P.seek(0.5);
	wait_until(|| P.current_frame().is_some_and(|F| (F.pts - 0.5).abs() < 0.05), 1000);
	assert!((P.current_frame().unwrap().pts - 0.5).abs() < 0.05);

}

#[test]
fn looping_restarts() {

	let mut P = Player::new(open(&data("h264.mp4")).unwrap(), Box::new(NullSink::new(48000, 2)));
	P.set_loop(true);
	P.seek(0.9);
	P.play();
	std::thread::sleep(Duration::from_millis(400));
	let S = P.state();
	assert!(!S.ended && S.playing && S.position < 0.5, "{S:?}");

}

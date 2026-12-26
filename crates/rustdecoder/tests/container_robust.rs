mod common;

use std::io::Cursor;

use common::*;

struct Lcg(u64);
impl Lcg {
	fn next(&mut self) -> u64 {

		self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
		self.0 >> 33

	}
}

fn exercise(Bytes: Vec<u8>) {

	let mut C = Cursor::new(Bytes);
	if let Ok(Movie) = rustdecoder::container::read(&mut C) {
		let mut Buf = Vec::new();
		for T in &Movie.tracks {
			for I in (0..T.samples.len()).step_by(5) {
				let _ = T.read_sample(&mut C, I, &mut Buf);
			}
		}
	}

}

fn clips() -> Vec<(&'static str, std::path::PathBuf)> {

	let H264 = ["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-x264-params", "keyint=30:bframes=3"];
	let Mpeg2 = ["-c:v", "mpeg2video", "-pix_fmt", "yuv420p", "-g", "12"];
	vec![
		("ts", make_av("t_h264_aac.ts", &H264, &["-c:a", "aac", "-b:a", "96k"], &["-f", "mpegts"])),
		("m2ts", make_av("t_h264_ac3.m2ts", &H264, &["-c:a", "ac3", "-b:a", "192k"], &["-f", "mpegts", "-mpegts_m2ts_mode", "1"])),
		("avi", make_av("a_h264_mp3_b.avi", &H264, &["-c:a", "libmp3lame", "-b:a", "128k"], &["-f", "avi"])),
		("vob", make_av("p_mpeg2_ac3.vob", &Mpeg2, &["-c:a", "ac3", "-b:a", "192k"], &["-f", "vob"])),
	]

}

#[test]
fn damaged_files_do_not_panic() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let mut Rng = Lcg(12345);
	for (Name, Path) in clips() {
		let Original = std::fs::read(&Path).unwrap();
		let mut N = 0;
		for _ in 0..40 {
			let Cut = Rng.next() as usize % Original.len();
			exercise(Original[..Cut].to_vec());
			N += 1;
		}
		for Round in 0..120 {
			let mut B = Original.clone();
			let Flips = if Round < 60 { 3 } else { 200 };
			for _ in 0..Flips {
				let Span = if Rng.next() % 2 == 0 { 8192.min(B.len()) } else { B.len() };
				let At = Rng.next() as usize % Span;
				B[At] = Rng.next() as u8;
			}
			exercise(B);
			N += 1;
		}
		let mut B = Original.clone();
		let At = B.len() / 2;
		let End = At + 4000.min(B.len() - At);
		B[At..End].fill(0);
		exercise(B);
		N += 1;
		eprintln!("{Name}: {N} damaged variants read without a panic");
	}

}

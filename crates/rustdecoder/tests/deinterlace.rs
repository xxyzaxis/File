#![cfg(windows)]

mod common;

use std::process::Command;

use common::*;
use rustdecoder::VideoDecoder;
use rustdecoder::present::{Colorimetry, Converter, Params, Source};

fn interlaced_clip() -> std::path::PathBuf {

	let Out = temp_dir().join("h264_woven_motion.mp4");
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_extension("part.mp4");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let St = Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=60", "-t", "2", "-vf", "interlace=scan=tff", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-profile:v", "high"])
		.args(["-x264-params", "tff=1:bframes=2:keyint=30", "-r", "30"])
		.arg(&Tmp)
		.status()
		.expect("ffmpeg");
	assert!(St.success());
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Out

}

fn comb(Rgba: &[u8], W: usize, h: usize) -> f64 {

	let mut Sum = 0u64;
	for Y in 1..h - 1 {
		for X in 0..W {
			let At = |Yy: usize| Rgba[(Yy * W + X) * 4 + 1] as i32;
			Sum += (At(Y) - (At(Y - 1) + At(Y + 1)) / 2).unsigned_abs() as u64;
		}
	}
	Sum as f64 / (W * (h - 2)) as f64

}

#[test]
fn blending_the_fields_removes_the_comb() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = interlaced_clip();
	let mut Dec = match VideoDecoder::open(&Clip) {
		Ok(D) => D,
		Err(rustdecoder::Error::Gpu(M)) => return eprintln!("skipped: {M}"),
		Err(E) => panic!("{E}"),
	};
	let Info = Dec.info().clone();
	let mut Conv = Converter::new(&Dec.gpu().device, &Dec.gpu().context).unwrap();
	let Params = Params { colour: Colorimetry::from_vui(&Info.vui, Info.width, Info.height), rotation: 0, flip: false };
	let Target = Conv.create_target(Info.width, Info.height).unwrap();
	let (W, h) = (Info.width as usize, Info.height as usize);
	let (mut Plain, mut Blended, mut Diff) = (0.0, 0.0, 0.0);
	let mut N = 0;
	for _ in 0..20 {
		let Some(F) = Dec.next_frame().unwrap() else { break };
		Conv.set_deinterlace(false);
		Conv.convert(&Source::from_frame(&F), &Params, &Target).unwrap();
		let A = Conv.read_rgba(&Target).unwrap();
		Conv.set_deinterlace(true);
		Conv.convert(&Source::from_frame(&F), &Params, &Target).unwrap();
		let B = Conv.read_rgba(&Target).unwrap();
		Plain += comb(&A, W, h);
		Blended += comb(&B, W, h);
		Diff += A.iter().zip(&B).map(|(X, Y)| X.abs_diff(*Y) as f64).sum::<f64>() / A.len() as f64;
		N += 1;
	}
	let K = N as f64;
	eprintln!("comb measure: woven {:.3}, blended {:.3}; mean abs change {:.2}", Plain / K, Blended / K, Diff / K);
	assert!(N > 10);
	assert!(Blended < Plain, "the blend must reduce the comb");
	assert!(Diff / K < 20.0, "the blend must not wreck the picture");

}

#![cfg(windows)]

mod common;

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use common::*;
use rustdecoder::HevcDecoder;
use rustdecoder::present::{Colorimetry, Converter, Params, Source, rotated_size};

struct Err3 {
	mae: [f64; 3],
	max: [u8; 3],
	frames: usize,
	size: (u32, u32),
}

fn open(Clip: &Path) -> Option<HevcDecoder> {
	match HevcDecoder::open(Clip) {
		Ok(D) => Some(D),
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			None
		}
		Err(E) => panic!("open: {E}"),
	}
}

fn compare(Clip: &Path, Vf: &str, Frames: usize, Tweak: impl Fn(&mut Params)) -> Option<Err3> {

	let mut Dec = open(Clip)?;
	let Info = Dec.info().clone();
	let mut Conv = Converter::new(&Dec.gpu().device, &Dec.gpu().context).expect("converter");
	let mut Params = Params { colour: Colorimetry::from_vui(&Info.vui, Info.width, Info.height), rotation: Info.rotation, flip: false };
	Tweak(&mut Params);
	let (Ow, Oh) = rotated_size(Info.width, Info.height, Params.rotation);
	let Target = Conv.create_target(Ow, Oh).unwrap();
	let mut Ff = Command::new("ffmpeg")
		.args(["-v", "error", "-i"])
		.arg(Clip)
		.args(["-frames:v", &Frames.to_string(), "-vf", Vf, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
		.stdout(Stdio::piped())
		.spawn()
		.expect("ffmpeg");
	let mut Out = Ff.stdout.take().unwrap();
	let mut Refbuf = vec![0u8; (Ow * Oh * 3) as usize];
	let mut Sum = [0u64; 3];
	let mut Max = [0u8; 3];
	let mut N = 0usize;
	while N < Frames {
		let Some(F) = Dec.next_frame().unwrap() else { break };
		Conv.convert(&Source::from_frame(&F), &Params, &Target).unwrap();
		let Ours = Conv.read_rgba(&Target).unwrap();
		Out.read_exact(&mut Refbuf).expect("ffmpeg frame");
		for (A, B) in Ours.chunks_exact(4).zip(Refbuf.chunks_exact(3)) {
			for C in 0..3 {
				let D = A[C].abs_diff(B[C]);
				Sum[C] += D as u64;
				Max[C] = Max[C].max(D);
			}
		}
		N += 1;
	}
	let _ = Ff.kill();
	let _ = Ff.wait();
	let Px = (N as u64 * Ow as u64 * Oh as u64) as f64;
	Some(Err3 { mae: [Sum[0] as f64 / Px, Sum[1] as f64 / Px, Sum[2] as f64 / Px], max: Max, frames: N, size: (Ow, Oh) })

}

const FLAGS: &str = "flags=bilinear+accurate_rnd+full_chroma_int";

fn report(Name: &str, E: &Err3) {
	eprintln!("{Name}: {} frames {}x{}: mean abs error R {:.3} G {:.3} B {:.3} (max {:?})", E.frames, E.size.0, E.size.1, E.mae[0], E.mae[1], E.mae[2], E.max);
}

#[test]
fn bt709_8bit_matches_ffmpeg() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = make_clip("c709_8.mp4", "yuv420p", "bframes=3:keyint=30:min-keyint=30:colorprim=bt709:transfer=bt709:colormatrix=bt709:range=limited", false);
	let Vf = format!("scale=in_color_matrix=bt709:in_range=tv:out_range=full:{FLAGS}");
	let Some(E) = compare(&Clip, &Vf, 12, |_| {}) else { return };
	report("BT.709 8-bit", &E);
	assert!(E.mae.iter().all(|m| *m < 2.0), "{:?}", E.mae);

}

#[test]
fn bt709_10bit_matches_ffmpeg() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = make_clip("c709_10.mp4", "yuv420p10le", "bframes=3:keyint=30:min-keyint=30:colorprim=bt709:transfer=bt709:colormatrix=bt709:range=limited", false);
	let Vf = format!("scale=in_color_matrix=bt709:in_range=tv:out_range=full:{FLAGS}");
	let Some(E) = compare(&Clip, &Vf, 12, |_| {}) else { return };
	report("BT.709 10-bit", &E);
	assert!(E.mae.iter().all(|m| *m < 2.0), "{:?}", E.mae);

}

#[test]
fn untagged_sd_is_bt601() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = make_clip("c_untagged.mp4", "yuv420p", "bframes=3:keyint=30:min-keyint=30", false);
	let Vf = format!("scale=in_color_matrix=bt601:in_range=tv:out_range=full:{FLAGS}");
	let Some(E) = compare(&Clip, &Vf, 12, |_| {}) else { return };
	report("untagged 640x360 (BT.601)", &E);
	assert!(E.mae.iter().all(|m| *m < 2.0), "{:?}", E.mae);

}

#[test]
fn bt2020_full_range_10bit_matches_ffmpeg() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = make_clip("c2020_10_full.mp4", "yuv420p10le", "bframes=3:keyint=30:min-keyint=30:colorprim=bt2020:transfer=bt709:colormatrix=bt2020nc:range=full", false);
	let Vf = format!("scale=in_color_matrix=bt2020:in_range=pc:out_range=full:{FLAGS}");
	let Some(E) = compare(&Clip, &Vf, 12, |P| P.colour.bt2020_primaries = false) else { return };
	report("BT.2020 full range 10-bit", &E);
	assert!(E.mae.iter().all(|m| *m < 2.0), "{:?}", E.mae);

}

#[test]
fn rotation_matches_ffmpeg_autorotate() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Base = make_clip("c709_8.mp4", "yuv420p", "bframes=3:keyint=30:min-keyint=30:colorprim=bt709:transfer=bt709:colormatrix=bt709:range=limited", false);
	for Ccw in [90, 180, 270] {
		let Clip = make_rotated(&Base, &format!("c709_8_rot{Ccw}.mp4"), Ccw);
		let Vf = format!("scale=in_color_matrix=bt709:in_range=tv:out_range=full:{FLAGS}");
		let Some(E) = compare(&Clip, &Vf, 6, |_| {}) else { return };
		report(&format!("rotated (display_rotation {Ccw} ccw)"), &E);
		let Expect = rotated_size(640, 360, if Ccw == 180 { 180 } else { 90 });
		assert_eq!(E.size, Expect);
		assert!(E.mae.iter().all(|m| *m < 2.5), "{:?}", E.mae);
	}

}

#[test]
fn flip_mirrors() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = make_clip("c709_8.mp4", "yuv420p", "bframes=3:keyint=30:min-keyint=30:colorprim=bt709:transfer=bt709:colormatrix=bt709:range=limited", false);
	let Vf = format!("scale=in_color_matrix=bt709:in_range=tv:out_range=full:{FLAGS},hflip");
	let Some(E) = compare(&Clip, &Vf, 4, |P| P.flip = true) else { return };
	report("flipped", &E);
	assert!(E.mae.iter().all(|m| *m < 2.5), "{:?}", E.mae);

}

#[test]
fn scaling_keeps_the_picture() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Clip = make_clip("c709_8.mp4", "yuv420p", "bframes=3:keyint=30:min-keyint=30:colorprim=bt709:transfer=bt709:colormatrix=bt709:range=limited", false);
	let Some(mut Dec) = open(&Clip) else { return };
	let mut Conv = Converter::new(&Dec.gpu().device, &Dec.gpu().context).unwrap();
	let F = Dec.next_frame().unwrap().unwrap();
	let P = Params { colour: Colorimetry::from_vui(&Dec.info().vui, 640, 360), rotation: 0, flip: false };
	let Full = Conv.create_target(640, 360).unwrap();
	let Small = Conv.create_target(320, 180).unwrap();
	Conv.convert(&Source::from_frame(&F), &P, &Full).unwrap();
	Conv.convert(&Source::from_frame(&F), &P, &Small).unwrap();
	let A = Conv.read_rgba(&Full).unwrap();
	let B = Conv.read_rgba(&Small).unwrap();
	let mut Sum = 0u64;
	for Y in 0..180usize {
		for X in 0..320usize {
			for C in 0..3 {
				let At = |Xx: usize, Yy: usize| A[(Yy * 640 + Xx) * 4 + C] as u32;
				let Avg = (At(2 * X, 2 * Y) + At(2 * X + 1, 2 * Y) + At(2 * X, 2 * Y + 1) + At(2 * X + 1, 2 * Y + 1)) / 4;
				Sum += Avg.abs_diff(B[(Y * 320 + X) * 4 + C] as u32) as u64;
			}
		}
	}
	let Mae = Sum as f64 / (320.0 * 180.0 * 3.0);
	eprintln!("half size vs 2x2 average of full size: mean abs error {Mae:.3}");
	assert!(Mae < 2.0);

}

fn flat_clip(Name: &str, Y: u32, Transfer: &str) -> std::path::PathBuf {

	let Out = temp_dir().join(Name);
	if !Out.exists() {
		let Tmp = Out.with_extension("part.mp4");
		let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
		let St = Command::new("ffmpeg")
			.args(["-y", "-v", "error", "-f", "lavfi", "-i", &format!("color=c=black:s=640x360:r=30:d=1,format=yuv420p10le,geq=lum={Y}:cb=512:cr=512")])
			.args(["-c:v", "libx265", "-pix_fmt", "yuv420p10le", "-x265-params"])
			.arg(format!("log-level=error:colorprim=bt2020:transfer={Transfer}:colormatrix=bt2020nc:range=limited"))
			.arg(&Tmp)
			.status()
			.expect("ffmpeg");
		assert!(St.success());
		if std::fs::rename(&Tmp, &Out).is_err() {
			let _ = std::fs::remove_file(&Tmp);
			assert!(Out.exists(), "could not put {} in place", Out.display());
		}
	}
	Out

}

fn centre_grey(Clip: &Path) -> Option<u8> {

	let mut Dec = open(Clip)?;
	let Info = Dec.info().clone();
	let mut Conv = Converter::new(&Dec.gpu().device, &Dec.gpu().context).unwrap();
	let Colour = Colorimetry::from_vui(&Info.vui, Info.width, Info.height);
	let T = Conv.create_target(Info.width, Info.height).unwrap();
	let F = Dec.next_frame().unwrap().unwrap();
	Conv.convert(&Source::from_frame(&F), &Params { colour: Colour, rotation: 0, flip: false }, &T).unwrap();
	let Px = Conv.read_rgba(&T).unwrap();
	let At = ((Info.height / 2 * Info.width + Info.width / 2) * 4) as usize;
	assert!(Px[At].abs_diff(Px[At + 1]) <= 1 && Px[At + 1].abs_diff(Px[At + 2]) <= 1, "grey stays grey: {:?}", &Px[At..At + 3]);
	Some(Px[At + 1])

}

#[test]
fn pq_greys_are_tone_mapped() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Cases = [(327u32, 63i32), (509, 186), (573, 229), (636, 250), (723, 255)];
	for (Y, Want) in Cases {
		let Some(Got) = centre_grey(&flat_clip(&format!("flatb_pq_{Y}.mp4"), Y, "smpte2084")) else { return };
		eprintln!("PQ code {Y}: grey {Got} (expected about {Want})");
		assert!((Got as i32 - Want).abs() <= 3, "PQ code {Y}: {Got} vs {Want}");
	}

}

#[test]
fn hlg_grey_is_tone_mapped() {

	if !have_ffmpeg() {
		return eprintln!("skipped: ffmpeg not found");
	}
	let Mid = centre_grey(&flat_clip("flatb_hlg_724.mp4", 724, "arib-std-b67")).unwrap_or(0);
	let Top = centre_grey(&flat_clip("flatb_hlg_940.mp4", 940, "arib-std-b67")).unwrap_or(0);
	eprintln!("HLG codes 724 (~0.75) and 940 (1.0): grey {Mid} and {Top}");
	assert!((180..=250).contains(&Mid), "{Mid}");
	assert!(Top >= 250, "{Top}");

}

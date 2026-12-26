mod common;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use common::{have_ffmpeg, temp_dir};
use rustdecoder::prores::{self, Picture, ProResDecoder};

static LOCK: Mutex<()> = Mutex::new(());

struct Spec {
	name: &'static str,
	size: (u32, u32),
	enc: &'static [&'static str],
	pix_fmt: &'static str,
	ref_fmt: &'static str,
	frames: u32,
}

fn make(S: &Spec) -> PathBuf {

	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(format!("{}_{}x{}.mov", S.name, S.size.0, S.size.1));
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_extension("part.mov");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Status = Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-f", "lavfi", "-i"])
		.arg(format!("testsrc2=size={}x{}:rate=25", S.size.0, S.size.1))
		.args(["-frames:v", &S.frames.to_string(), "-pix_fmt", S.pix_fmt])
		.args(S.enc)
		.args(["-f", "mov"])
		.arg(&Tmp)
		.status()
		.expect("ffmpeg");
	assert!(Status.success(), "ffmpeg could not make {}", S.name);
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Out

}

fn reference(path: &Path, Fmt: &str) -> Vec<u8> {

	let O = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path).args(["-f", "rawvideo", "-pix_fmt", Fmt, "-"]).stderr(Stdio::inherit()).output().expect("ffmpeg");
	assert!(O.status.success());
	O.stdout

}

fn decode_all(path: &Path, Threads: usize) -> (Vec<Picture>, [u8; 4]) {

	let mut F = File::open(path).unwrap();
	let Movie = rustdecoder::container::read(&mut F).unwrap();
	let Track = Movie.video().unwrap();
	let Bits = prores::bits_for_fourcc(&Track.fourcc);
	let Dec = ProResDecoder::new(Threads);
	let mut Buf = Vec::new();
	let mut Out = Vec::new();
	for I in 0..Track.samples.len() {
		Track.read_sample(&mut F, I, &mut Buf).unwrap();
		let mut P = Picture::default();
		Dec.decode(&Buf, Bits, &mut P).unwrap();
		Out.push(P);
	}
	(Out, Track.fourcc)

}

fn plane_err(Ours: &[u16], Stride: usize, W: usize, H: usize, Theirs: &[u8]) -> (i32, f64, usize) {

	let mut Max = 0;
	let mut Sum = 0u64;
	let mut N = 0;
	for Y in 0..H {
		for X in 0..W {
			let A = Ours[Y * Stride + X] as i32;
			let I = (Y * W + X) * 2;
			let B = u16::from_le_bytes([Theirs[I], Theirs[I + 1]]) as i32;
			let D = (A - B).abs();
			Max = Max.max(D);
			Sum += D as u64;
			if D != 0 {
				N += 1;
			}
		}
	}
	(Max, Sum as f64 / (W * H) as f64, N)

}

fn compare(S: &Spec) -> (String, i32) {

	let path = make(S);
	let (Pics, Fourcc) = decode_all(&path, 1);
	let (Par, _) = decode_all(&path, 0);
	for (A, B) in Pics.iter().zip(&Par) {
		assert!(A.y == B.y && A.u == B.u && A.v == B.v, "{}: parallel decoding differs from single threaded", S.name);
	}
	if S.name.ends_with("tff") || S.name.ends_with("bff") {
		let mut F = File::open(&path).unwrap();
		let Movie = rustdecoder::container::read(&mut F).unwrap();
		let mut Buf = Vec::new();
		Movie.video().unwrap().read_sample(&mut F, 0, &mut Buf).unwrap();
		let Hdr = prores::parse_header(&Buf).unwrap();
		assert_eq!(Hdr.interlace, if S.name.ends_with("tff") { 1 } else { 2 }, "{} is not interlaced as asked", S.name);
	}
	let Theirs = reference(&path, S.ref_fmt);
	let AlphaPlanes = if S.ref_fmt.starts_with("yuva") { 1 } else { 0 };
	let (W, H) = (Pics[0].width as usize, Pics[0].height as usize);
	let (Cw, Ch) = {
		let (A, B) = Pics[0].chroma_size();
		(A as usize, B as usize)
	};
	let FrameBytes = (W * H * (1 + AlphaPlanes) + 2 * Cw * Ch) * 2;
	assert_eq!(Theirs.len(), FrameBytes * Pics.len(), "{}: ffmpeg frame count", S.name);
	let mut Worst = [(0, 0.0, 0usize); 3];
	for (I, P) in Pics.iter().enumerate() {
		let F = &Theirs[I * FrameBytes..][..FrameBytes];
		let E = [plane_err(&P.y, P.stride_y, W, H, &F[..W * H * 2]), plane_err(&P.u, P.stride_c, Cw, Ch, &F[W * H * 2..][..Cw * Ch * 2]), plane_err(&P.v, P.stride_c, Cw, Ch, &F[(W * H + Cw * Ch) * 2..][..Cw * Ch * 2])];
		for K in 0..3 {
			Worst[K].0 = Worst[K].0.max(E[K].0);
			Worst[K].1 += E[K].1 / Pics.len() as f64;
			Worst[K].2 += E[K].2;
		}
	}
	let Max = Worst.iter().map(|E| E.0).max().unwrap();
	let Total = (W * H + 2 * Cw * Ch) * Pics.len();
	let Fmt = |E: &(i32, f64, usize)| if E.2 == 0 { "exact".to_string() } else { format!("max {} mean {:.5}", E.0, E.1) };
	let Diff: usize = Worst.iter().map(|E| E.2).sum();
	let Line = format!(
		"| {:<12} | {:>4}x{:<4} | {} | {:<10} | {} | {} | {} | {:.3}% |",
		S.name,
		W,
		H,
		String::from_utf8_lossy(&Fourcc),
		S.ref_fmt,
		Fmt(&Worst[0]),
		Fmt(&Worst[1]),
		Fmt(&Worst[2]),
		100.0 * Diff as f64 / Total as f64
	);
	println!("{Line}");
	(Line, Max)

}

fn ks422(Profile: usize, Size: (u32, u32)) -> Spec {

	const NAMES: [&str; 4] = ["ks_proxy", "ks_lt", "ks_422", "ks_hq"];
	const ENC: [&[&str]; 4] = [&["-c:v", "prores_ks", "-profile:v", "0"], &["-c:v", "prores_ks", "-profile:v", "1"], &["-c:v", "prores_ks", "-profile:v", "2"], &["-c:v", "prores_ks", "-profile:v", "3"]];
	Spec { name: NAMES[Profile], size: Size, enc: ENC[Profile], pix_fmt: "yuv422p10le", ref_fmt: "yuv422p10le", frames: 3 }

}

fn check(Specs: Vec<Spec>) {

	if !have_ffmpeg() {
		return;
	}
	println!("| clip | size | tag | compared as | Y | U | V | samples off by 1 |");
	for S in &Specs {
		let (_, Max) = compare(S);
		assert!(Max <= 1, "{}: error {Max}", S.name);
	}

}

#[test]
fn prores_422_profiles_640() {
	check((0..4).map(|I| ks422(I, (640, 360))).collect());
}

#[test]
fn prores_422_profiles_1080() {
	check((0..4).map(|I| ks422(I, (1920, 1080))).collect());
}

#[test]
fn prores_aw_encoder() {
	check(vec![
		Spec { name: "aw_proxy", size: (640, 360), enc: &["-c:v", "prores_aw", "-profile:v", "0"], pix_fmt: "yuv422p10le", ref_fmt: "yuv422p10le", frames: 3 },
		Spec { name: "aw_hq", size: (640, 360), enc: &["-c:v", "prores_aw", "-profile:v", "3"], pix_fmt: "yuv422p10le", ref_fmt: "yuv422p10le", frames: 3 },
		Spec { name: "aw_hq", size: (1920, 1080), enc: &["-c:v", "prores_aw", "-profile:v", "3"], pix_fmt: "yuv422p10le", ref_fmt: "yuv422p10le", frames: 3 },
	]);
}

#[test]
fn prores_odd_sizes() {
	check(vec![
		Spec { name: "ks_hq", size: (650, 366), enc: &["-c:v", "prores_ks", "-profile:v", "3"], pix_fmt: "yuv422p10le", ref_fmt: "yuv422p10le", frames: 2 },
		Spec { name: "ks_lt", size: (322, 178), enc: &["-c:v", "prores_ks", "-profile:v", "1"], pix_fmt: "yuv422p10le", ref_fmt: "yuv422p10le", frames: 2 },
	]);
}

#[test]
fn prores_4444() {
	check(vec![
		Spec { name: "ks_4444", size: (640, 360), enc: &["-c:v", "prores_ks", "-profile:v", "4"], pix_fmt: "yuv444p12le", ref_fmt: "yuv444p12le", frames: 3 },
		Spec { name: "ks_4444a", size: (640, 360), enc: &["-c:v", "prores_ks", "-profile:v", "4"], pix_fmt: "yuva444p12le", ref_fmt: "yuva444p12le", frames: 3 },
		Spec { name: "ks_4444", size: (1920, 1080), enc: &["-c:v", "prores_ks", "-profile:v", "4"], pix_fmt: "yuv444p12le", ref_fmt: "yuv444p12le", frames: 3 },
		Spec { name: "ks_4444xq", size: (640, 360), enc: &["-c:v", "prores_ks", "-profile:v", "5"], pix_fmt: "yuv444p12le", ref_fmt: "yuv444p12le", frames: 3 },
		Spec { name: "aw_4444", size: (640, 360), enc: &["-c:v", "prores_aw", "-profile:v", "4"], pix_fmt: "yuv444p10le", ref_fmt: "yuv444p12le", frames: 3 },
	]);
}

#[test]
fn damaged_frames_do_not_panic() {

	if !have_ffmpeg() {
		return;
	}
	for Spec in [ks422(3, (640, 360)), Spec { name: "ks_4444", size: (640, 360), enc: &["-c:v", "prores_ks", "-profile:v", "4"], pix_fmt: "yuv444p12le", ref_fmt: "", frames: 3 }] {
		let path = make(&Spec);
		let mut F = File::open(&path).unwrap();
		let Movie = rustdecoder::container::read(&mut F).unwrap();
		let Track = Movie.video().unwrap();
		let Bits = prores::bits_for_fourcc(&Track.fourcc);
		let mut Frame = Vec::new();
		Track.read_sample(&mut F, 0, &mut Frame).unwrap();
		let Dec = ProResDecoder::new(2);
		let mut Pic = Picture::default();
		let mut Seed = 0x1234_5678_9abc_def0u64;
		let mut Next = move || {
			Seed ^= Seed << 13;
			Seed ^= Seed >> 7;
			Seed ^= Seed << 17;
			Seed
		};
		let (mut IsOk, mut Failure) = (0, 0);
		for Round in 0..400 {
			let mut D = Frame.clone();
			match Round % 4 {
				0 => D.truncate((Next() as usize) % D.len()),
				1 => {
					for _ in 0..8 {
						let I = (Next() as usize) % D.len();
						D[I] ^= 1 << (Next() % 8);
					}
				}
				2 => {
					for _ in 0..4 {
						let I = (Next() as usize) % 200.min(D.len());
						D[I] = Next() as u8;
					}
				}
				_ => {
					for _ in 0..16 {
						let I = 300 + (Next() as usize) % (D.len() - 300);
						D[I] = Next() as u8;
					}
				}
			}
			match Dec.decode(&D, Bits, &mut Pic) {
				Ok(_) => IsOk += 1,
				Err(_) => Failure += 1,
			}
		}
		println!("{}: {IsOk} damaged frames decoded to something, {Failure} refused, no panic", Spec.name);
	}

}

#[test]
fn prores_interlaced() {
	check(vec![
		Spec { name: "ks_hq_tff", size: (640, 360), enc: &["-c:v", "prores_ks", "-profile:v", "3", "-flags", "+ilme+ildct", "-top", "1"], pix_fmt: "yuv422p10le", ref_fmt: "yuv422p10le", frames: 3 },
		Spec { name: "ks_hq_bff", size: (640, 360), enc: &["-c:v", "prores_ks", "-profile:v", "3", "-flags", "+ilme+ildct", "-top", "0"], pix_fmt: "yuv422p10le", ref_fmt: "yuv422p10le", frames: 3 },
		Spec { name: "ks_hq_tff", size: (1920, 1080), enc: &["-c:v", "prores_ks", "-profile:v", "3", "-flags", "+ilme+ildct", "-top", "1"], pix_fmt: "yuv422p10le", ref_fmt: "yuv422p10le", frames: 2 },
	]);
}

#[cfg(windows)]
mod gpu {
	use super::*;
	use rustdecoder::VideoDecoder;
	use rustdecoder::present::{Colorimetry, Converter, Params, Source};
	use std::io::Read;

	const TAG: [&str; 6] = ["-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709"];

	fn present(S: &Spec, Frames: usize) {

		let path = make(S);
		let mut Dec = match VideoDecoder::open(&path) {
			Ok(D) => D,
			Err(rustdecoder::Error::Gpu(M)) => return eprintln!("skipped: {M}"),
			Err(E) => panic!("open: {E}"),
		};
		assert_eq!(Dec.codec_name(), "ProRes");
		let Info = Dec.info().clone();
		let mut Conv = Converter::new(&Dec.gpu().device, &Dec.gpu().context).unwrap();
		let Params = Params { colour: Colorimetry::from_vui(&Info.vui, Info.width, Info.height), rotation: 0, flip: false };
		let Target = Conv.create_target(Info.width, Info.height).unwrap();
		let mut Ff = Command::new("ffmpeg")
			.args(["-v", "error", "-i"])
			.arg(&path)
			.args(["-frames:v", &Frames.to_string(), "-vf", "scale=in_color_matrix=bt709:in_range=tv:out_range=full:flags=bilinear+accurate_rnd+full_chroma_int", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
			.stdout(Stdio::piped())
			.spawn()
			.expect("ffmpeg");
		let mut Out = Ff.stdout.take().unwrap();
		let mut Refbuf = vec![0u8; (Info.width * Info.height * 3) as usize];
		let (mut Sum, mut Max, mut N) = (0u64, 0u8, 0usize);
		for _ in 0..Frames {
			let F = Dec.next_frame().unwrap().expect("frame");
			Conv.convert(&Source::from_frame(&F), &Params, &Target).unwrap();
			let Ours = Conv.read_rgba(&Target).unwrap();
			Out.read_exact(&mut Refbuf).expect("ffmpeg frame");
			for (A, B) in Ours.chunks_exact(4).zip(Refbuf.chunks_exact(3)) {
				for C in 0..3 {
					let D = A[C].abs_diff(B[C]);
					Sum += D as u64;
					Max = Max.max(D);
				}
			}
			N += 1;
		}
		let _ = Ff.kill();
		let _ = Ff.wait();
		let Mae = Sum as f64 / (N as f64 * Info.width as f64 * Info.height as f64 * 3.0);
		println!("{} {}x{} on the GPU vs ffmpeg RGB: mean abs error {Mae:.3}, max {Max}", S.name, Info.width, Info.height);
		assert!(Mae < 2.0, "{Mae}");

	}

	#[test]
	fn prores_422_presents_like_ffmpeg() {

		if !have_ffmpeg() {
			return;
		}
		let mut Enc = vec!["-c:v", "prores_ks", "-profile:v", "3"];
		Enc.extend(TAG);
		let Enc: &'static [&'static str] = Box::leak(Enc.into_boxed_slice());
		present(&Spec { name: "gpu_422", size: (640, 360), enc: Enc, pix_fmt: "yuv422p10le", ref_fmt: "", frames: 4 }, 4);
		present(&Spec { name: "gpu_422_odd", size: (651, 367), enc: Enc, pix_fmt: "yuv422p10le", ref_fmt: "", frames: 3 }, 3);

	}

	#[test]
	fn prores_video_decoder_speed() {

		if !have_ffmpeg() {
			return;
		}
		for (Label, Name, Size, Frames, Enc, Fmt) in [
			("1080p 422 HQ", "ks_hq_noisy_30", (1920u32, 1080u32), 30u32, &["-vf", "noise=alls=20:allf=t", "-c:v", "prores_ks", "-profile:v", "3"][..], "yuv422p10le"),
			("2160p 422 HQ", "ks_hq_noisy_10", (3840, 2160), 10, &["-vf", "noise=alls=20:allf=t", "-c:v", "prores_ks", "-profile:v", "3"][..], "yuv422p10le"),
		] {
			let path = make(&Spec { name: Name, size: Size, enc: Enc, pix_fmt: Fmt, ref_fmt: "", frames: Frames });
			let mut Dec = match VideoDecoder::open(&path) {
				Ok(D) => D,
				Err(rustdecoder::Error::Gpu(M)) => return eprintln!("skipped: {M}"),
				Err(E) => panic!("open: {E}"),
			};
			Dec.next_frame().unwrap().unwrap();
			Dec.seek_to_sample(0);
			let T = Instant::now();
			let mut N = 0;
			for _ in 0..3 {
				Dec.seek_to_sample(0);
				while Dec.next_frame().unwrap().is_some() {
					N += 1;
				}
			}
			Dec.wait_idle().unwrap();
			let Fps = N as f64 / T.elapsed().as_secs_f64();
			println!("{Label}: VideoDecoder::next_frame (decode, pack, upload): {Fps:.1} fps on {}", Dec.adapter());
			assert!(Fps > 12.0, "{Fps}");
		}

	}

	#[test]
	fn prores_4444_presents_like_ffmpeg() {

		if !have_ffmpeg() {
			return;
		}
		let mut Enc = vec!["-c:v", "prores_ks", "-profile:v", "4"];
		Enc.extend(TAG);
		let Enc: &'static [&'static str] = Box::leak(Enc.into_boxed_slice());
		present(&Spec { name: "gpu_4444", size: (640, 360), enc: Enc, pix_fmt: "yuv444p12le", ref_fmt: "", frames: 4 }, 4);

	}
}

fn speed(Label: &str, Spec: &Spec, MustReach: f64) {

	let path = make(Spec);
	let mut F = File::open(&path).unwrap();
	let Movie = rustdecoder::container::read(&mut F).unwrap();
	let Track = Movie.video().unwrap();
	let Bits = prores::bits_for_fourcc(&Track.fourcc);
	let mut Frames = Vec::new();
	for I in 0..Track.samples.len() {
		let mut B = Vec::new();
		Track.read_sample(&mut F, I, &mut B).unwrap();
		Frames.push(B);
	}
	let Mb: f64 = Frames.iter().map(|F| F.len() as f64).sum::<f64>() / Frames.len() as f64 / 1e6;
	for Threads in [1usize, 4, 8, 0] {
		let Dec = ProResDecoder::new(Threads);
		let mut Pic = Picture::default();
		Dec.decode(&Frames[0], Bits, &mut Pic).unwrap();
		let T = Instant::now();
		let Rounds = if Threads == 1 { 1 } else { 3 };
		for _ in 0..Rounds {
			for Fr in &Frames {
				Dec.decode(Fr, Bits, &mut Pic).unwrap();
			}
		}
		let Fps = (Rounds * Frames.len()) as f64 / T.elapsed().as_secs_f64();
		println!("{Label} ({Mb:.2} MB per frame, {:.0} Mbit/s at 25 fps): {:>2} thread(s): {Fps:.1} fps", Mb * 8.0 * 25.0, Dec.threads());
		if Threads == 0 {
			assert!(Fps > MustReach / 2.0, "too slow: {Fps}");
		}
	}

}

#[test]
fn prores_speed_1080p_hq() {

	if !have_ffmpeg() {
		return;
	}
	speed("1080p 422 HQ", &Spec { name: "ks_hq_noisy_30", size: (1920, 1080), enc: &["-vf", "noise=alls=20:allf=t", "-c:v", "prores_ks", "-profile:v", "3"], pix_fmt: "yuv422p10le", ref_fmt: "", frames: 30 }, 24.0);

}

#[test]
fn prores_speed_4k_hq() {

	if !have_ffmpeg() {
		return;
	}
	speed("2160p 422 HQ", &Spec { name: "ks_hq_noisy_10", size: (3840, 2160), enc: &["-vf", "noise=alls=20:allf=t", "-c:v", "prores_ks", "-profile:v", "3"], pix_fmt: "yuv422p10le", ref_fmt: "", frames: 10 }, 25.0);

}

#[test]
fn prores_speed_4444_1080p() {

	if !have_ffmpeg() {
		return;
	}
	speed("1080p 4444 12 bit", &Spec { name: "ks_4444_noisy_20", size: (1920, 1080), enc: &["-vf", "noise=alls=20:allf=t", "-c:v", "prores_ks", "-profile:v", "4"], pix_fmt: "yuv444p12le", ref_fmt: "", frames: 20 }, 24.0);

}

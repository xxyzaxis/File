mod common;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use common::{have_ffmpeg, temp_dir};
use rustdecoder::dnx::{self, DnxDecoder};
use rustdecoder::prores::Picture;

static LOCK: Mutex<()> = Mutex::new(());

struct Spec {
	name: &'static str,
	size: (u32, u32),
	enc: &'static [&'static str],
	pix_fmt: &'static str,
	frames: u32,
	rate: u32,
}

fn make(S: &Spec) -> PathBuf {

	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(format!("dnx_{}_{}x{}.mov", S.name, S.size.0, S.size.1));
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_extension("part.mov");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Status = Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-f", "lavfi", "-i"])
		.arg(format!("testsrc2=size={}x{}:rate={}", S.size.0, S.size.1, S.rate))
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

fn reference_raw(path: &Path, Fmt: &str) -> Vec<u8> {

	let O = Command::new("ffmpeg").args(["-v", "error", "-f", "dnxhd", "-i"]).arg(path).args(["-f", "rawvideo", "-pix_fmt", Fmt, "-"]).stderr(Stdio::inherit()).output().expect("ffmpeg");
	assert!(O.status.success());
	O.stdout

}

fn decode_all(path: &Path, Threads: usize) -> Vec<Picture> {

	let mut F = File::open(path).unwrap();
	let Movie = rustdecoder::container::read(&mut F).unwrap();
	let Track = Movie.video().unwrap();
	assert!(dnx::is_dnx_fourcc(&Track.fourcc), "tag {:?}", String::from_utf8_lossy(&Track.fourcc));
	let Dec = DnxDecoder::new(Threads);
	let mut Buf = Vec::new();
	let mut Out = Vec::new();
	for I in 0..Track.samples.len() {
		Track.read_sample(&mut F, I, &mut Buf).unwrap();
		let mut P = Picture::default();
		Dec.decode(&Buf, &mut P).unwrap();
		Out.push(P);
	}
	Out

}

fn plane_err(Ours: &[u16], Stride: usize, W: usize, H: usize, Theirs: &[u8], Wide: bool) -> (i32, f64, usize) {

	let mut Max = 0;
	let mut Sum = 0u64;
	let mut N = 0;
	for Y in 0..H {
		for X in 0..W {
			let A = Ours[Y * Stride + X] as i32;
			let B = if Wide {
				let I = (Y * W + X) * 2;
				u16::from_le_bytes([Theirs[I], Theirs[I + 1]]) as i32
			} else {
				Theirs[Y * W + X] as i32
			};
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

fn compare(S: &Spec) -> i32 {

	let path = make(S);
	let Pics = decode_all(&path, 1);
	let Par = decode_all(&path, 0);
	for (A, B) in Pics.iter().zip(&Par) {
		assert!(A.y == B.y && A.u == B.u && A.v == B.v, "{}: parallel decoding differs from single threaded", S.name);
	}
	let Theirs = reference(&path, S.pix_fmt);
	let Wide = S.pix_fmt.contains("p10") || S.pix_fmt.contains("p12");
	let Bps = if Wide { 2 } else { 1 };
	let (W, H) = (Pics[0].width as usize, Pics[0].height as usize);
	let (Cw, Ch) = {
		let (A, B) = Pics[0].chroma_size();
		(A as usize, B as usize)
	};
	let FrameBytes = (W * H + 2 * Cw * Ch) * Bps;
	assert_eq!(Theirs.len(), FrameBytes * Pics.len(), "{}: ffmpeg frame count", S.name);
	let mut Worst = [(0, 0.0, 0usize); 3];
	for (I, P) in Pics.iter().enumerate() {
		let F = &Theirs[I * FrameBytes..][..FrameBytes];
		let E = [
			plane_err(&P.y, P.stride_y, W, H, &F[..W * H * Bps], Wide),
			plane_err(&P.u, P.stride_c, Cw, Ch, &F[W * H * Bps..][..Cw * Ch * Bps], Wide),
			plane_err(&P.v, P.stride_c, Cw, Ch, &F[(W * H + Cw * Ch) * Bps..][..Cw * Ch * Bps], Wide),
		];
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
	let mut F = File::open(&path).unwrap();
	let Movie = rustdecoder::container::read(&mut F).unwrap();
	let mut Buf = Vec::new();
	Movie.video().unwrap().read_sample(&mut F, 0, &mut Buf).unwrap();
	let Hdr = dnx::parse_header(&Buf).unwrap();
	println!(
		"| {:<14} | {:>4}x{:<4} | CID {} | {:>2} bit {} | {:<11} | {} | {} | {} | {:.3}% |",
		S.name,
		W,
		H,
		Hdr.cid,
		Hdr.bits,
		if Hdr.interlaced { "interlaced" } else { "progressive" },
		S.pix_fmt,
		Fmt(&Worst[0]),
		Fmt(&Worst[1]),
		Fmt(&Worst[2]),
		100.0 * Diff as f64 / Total as f64
	);
	Max

}

fn check(Specs: Vec<Spec>) {

	if !have_ffmpeg() {
		return;
	}
	println!("| clip | size | CID | format | compared as | Y | U | V | samples off by 1 |");
	let mut Bad = Vec::new();
	for S in &Specs {
		let Max = compare(S);
		if Max > if S.name.starts_with("444") { 2 } else { 1 } {
			Bad.push(format!("{}: error {Max}", S.name));
		}
	}
	assert!(Bad.is_empty(), "{Bad:?}");

}

fn hr(Name: &'static str, Profile: &'static [&'static str], PixFmt: &'static str, Size: (u32, u32), Frames: u32) -> Spec {
	Spec { name: Name, size: Size, enc: Profile, pix_fmt: PixFmt, frames: Frames, rate: 25 }
}

const LB: &[&str] = &["-c:v", "dnxhd", "-profile:v", "dnxhr_lb"];
const SQ: &[&str] = &["-c:v", "dnxhd", "-profile:v", "dnxhr_sq"];
const HQ: &[&str] = &["-c:v", "dnxhd", "-profile:v", "dnxhr_hq"];
const HQX: &[&str] = &["-c:v", "dnxhd", "-profile:v", "dnxhr_hqx"];
const H444: &[&str] = &["-c:v", "dnxhd", "-profile:v", "dnxhr_444"];

#[test]
fn dnxhr_8_bit_640() {
	check(vec![hr("lb", LB, "yuv422p", (640, 360), 3), hr("sq", SQ, "yuv422p", (640, 360), 3), hr("hq", HQ, "yuv422p", (640, 360), 3)]);
}

#[test]
fn dnxhr_8_bit_1080() {
	check(vec![hr("lb", LB, "yuv422p", (1920, 1080), 3), hr("sq", SQ, "yuv422p", (1920, 1080), 3), hr("hq", HQ, "yuv422p", (1920, 1080), 3)]);
}

#[test]
fn dnxhr_hqx_10_bit() {
	check(vec![hr("hqx", HQX, "yuv422p10le", (640, 360), 3), hr("hqx", HQX, "yuv422p10le", (1920, 1080), 3)]);
}

#[test]
fn dnxhr_12_bit_by_header_patch() {

	if !have_ffmpeg() {
		return;
	}
	println!("| clip | size | CID | format | compared as | Y | U | V | samples off by 1 |");
	for (Name, Enc, PixFmt, RefFmt) in [("hqx", HQX, "yuv422p10le", "yuv422p12le"), ("444_10", H444, "yuv444p10le", "yuv444p12le")] {
		let path = make(&hr(Name, Enc, PixFmt, (640, 360), 2));
		let mut F = File::open(&path).unwrap();
		let Movie = rustdecoder::container::read(&mut F).unwrap();
		let mut Frame = Vec::new();
		Movie.video().unwrap().read_sample(&mut F, 0, &mut Frame).unwrap();
		assert_eq!(Frame[0x21] >> 5, 2, "the clip is 10 bit");
		Frame[0x21] = (Frame[0x21] & 0x1F) | (3 << 5);
		let Raw = temp_dir().join(format!("dnx_{Name}_as12.dnxhd"));
		std::fs::write(&Raw, &Frame).unwrap();
		let Theirs = reference_raw(&Raw, RefFmt);
		let mut Pic = Picture::default();
		let Hdr = DnxDecoder::new(1).decode(&Frame, &mut Pic).unwrap();
		assert_eq!(Hdr.bits, 12);
		let (W, H) = (Pic.width as usize, Pic.height as usize);
		let (Cw, Ch) = {
			let (A, B) = Pic.chroma_size();
			(A as usize, B as usize)
		};
		assert_eq!(Theirs.len(), (W * H + 2 * Cw * Ch) * 2, "ffmpeg frame size");
		let E = [
			plane_err(&Pic.y, Pic.stride_y, W, H, &Theirs[..W * H * 2], true),
			plane_err(&Pic.u, Pic.stride_c, Cw, Ch, &Theirs[W * H * 2..][..Cw * Ch * 2], true),
			plane_err(&Pic.v, Pic.stride_c, Cw, Ch, &Theirs[(W * H + Cw * Ch) * 2..][..Cw * Ch * 2], true),
		];
		let Fmt = |E: &(i32, f64, usize)| if E.2 == 0 { "exact".to_string() } else { format!("max {} mean {:.5}", E.0, E.1) };
		let Diff: usize = E.iter().map(|X| X.2).sum();
		println!("| {:<14} | {:>4}x{:<4} | CID {} | 12 bit (header patched) | {:<11} | {} | {} | {} | {:.3}% |", Name, W, H, Hdr.cid, RefFmt, Fmt(&E[0]), Fmt(&E[1]), Fmt(&E[2]), 100.0 * Diff as f64 / (W * H + 2 * Cw * Ch) as f64);
		let Max = E.iter().map(|X| X.0).max().unwrap();
		assert!(Max <= 12, "{Name}: error {Max}");
	}

}

#[test]
fn dnxhr_444() {
	check(vec![hr("444_10", H444, "yuv444p10le", (640, 360), 3), hr("444_10", H444, "yuv444p10le", (1920, 1080), 2)]);
}

#[test]
fn dnxhr_odd_sizes() {
	check(vec![
		hr("hq", HQ, "yuv422p", (650, 366), 2),
		hr("lb", LB, "yuv422p", (322, 178), 2),
		hr("hqx", HQX, "yuv422p10le", (1001, 563), 2),
		hr("444_10", H444, "yuv444p10le", (333, 211), 2),
	]);
}

#[test]
fn dnxhd_fixed_bitrates() {
	check(vec![
		Spec { name: "hd_8_120m", size: (1920, 1080), enc: &["-c:v", "dnxhd", "-b:v", "120M"], pix_fmt: "yuv422p", frames: 3, rate: 25 },
		Spec { name: "hd_8_36m", size: (1920, 1080), enc: &["-c:v", "dnxhd", "-b:v", "36M"], pix_fmt: "yuv422p", frames: 3, rate: 25 },
		Spec { name: "hd_10_185m", size: (1920, 1080), enc: &["-c:v", "dnxhd", "-b:v", "185M"], pix_fmt: "yuv422p10le", frames: 3, rate: 25 },
		Spec { name: "hd_720_8", size: (1280, 720), enc: &["-c:v", "dnxhd", "-b:v", "90M"], pix_fmt: "yuv422p", frames: 3, rate: 25 },
		Spec { name: "hd_720_10", size: (1280, 720), enc: &["-c:v", "dnxhd", "-b:v", "180M"], pix_fmt: "yuv422p10le", frames: 3, rate: 50 },
	]);
}

#[test]
fn dnxhd_interlaced() {
	check(vec![
		Spec { name: "hd_8_i", size: (1920, 1080), enc: &["-c:v", "dnxhd", "-b:v", "120M", "-flags", "+ildct+ilme", "-top", "1"], pix_fmt: "yuv422p", frames: 3, rate: 25 },
		Spec { name: "hd_10_i", size: (1920, 1080), enc: &["-c:v", "dnxhd", "-b:v", "185M", "-flags", "+ildct+ilme", "-top", "1"], pix_fmt: "yuv422p10le", frames: 3, rate: 25 },
	]);
}

#[test]
fn damaged_frames_do_not_panic() {

	if !have_ffmpeg() {
		return;
	}
	for Spec in [
		hr("hq", HQ, "yuv422p", (640, 360), 3),
		hr("hqx", HQX, "yuv422p10le", (640, 360), 3),
		hr("444_10", H444, "yuv444p10le", (640, 360), 3),
		Spec { name: "hd_10_i", size: (1920, 1080), enc: &["-c:v", "dnxhd", "-b:v", "185M", "-flags", "+ildct+ilme", "-top", "1"], pix_fmt: "yuv422p10le", frames: 3, rate: 25 },
	] {
		let path = make(&Spec);
		let mut F = File::open(&path).unwrap();
		let Movie = rustdecoder::container::read(&mut F).unwrap();
		let mut Frame = Vec::new();
		Movie.video().unwrap().read_sample(&mut F, 0, &mut Frame).unwrap();
		let Dec = DnxDecoder::new(2);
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
						let I = (Next() as usize) % 0x300.min(D.len());
						D[I] = Next() as u8;
					}
				}
				_ => {
					for _ in 0..16 {
						let I = 0x280 + (Next() as usize) % (D.len() - 0x280);
						D[I] = Next() as u8;
					}
				}
			}
			match Dec.decode(&D, &mut Pic) {
				Ok(_) => IsOk += 1,
				Err(_) => Failure += 1,
			}
		}
		println!("{}: {IsOk} damaged frames decoded to something, {Failure} refused, no panic", Spec.name);
	}

}

#[cfg(windows)]
mod gpu {
	use super::*;
	use rustdecoder::present::{Colorimetry, Converter, Params, Source};
	use rustdecoder::VideoDecoder;
	use std::io::Read;

	const TAG: [&str; 6] = ["-color_primaries", "bt709", "-color_trc", "bt709", "-colorspace", "bt709"];

	fn present(S: &Spec, Frames: usize) {

		let path = make(S);
		let mut Dec = match VideoDecoder::open(&path) {
			Ok(D) => D,
			Err(rustdecoder::Error::Gpu(M)) => return eprintln!("skipped: {M}"),
			Err(E) => panic!("open: {E}"),
		};
		assert_eq!(Dec.codec_name(), "DNxHR");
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
		println!("{} {}x{} ({} bit) on the GPU vs ffmpeg RGB: mean abs error {Mae:.3}, max {Max}", S.name, Info.width, Info.height, Info.bit_depth);
		assert!(Mae < 2.0, "{Mae}");

	}

	#[test]
	fn dnxhr_presents_like_ffmpeg() {

		if !have_ffmpeg() {
			return;
		}
		let Tagged = |P: &[&'static str]| -> &'static [&'static str] {
			let mut v = P.to_vec();
			v.extend(TAG);
			Box::leak(v.into_boxed_slice())
		};
		present(&Spec { name: "gpu_hq", size: (640, 360), enc: Tagged(HQ), pix_fmt: "yuv422p", frames: 4, rate: 25 }, 4);
		present(&Spec { name: "gpu_hqx", size: (651, 367), enc: Tagged(HQX), pix_fmt: "yuv422p10le", frames: 3, rate: 25 }, 3);
		present(&Spec { name: "gpu_444", size: (640, 360), enc: Tagged(H444), pix_fmt: "yuv444p10le", frames: 3, rate: 25 }, 3);

	}

	#[test]
	fn dnxhr_video_decoder_speed() {

		if !have_ffmpeg() {
			return;
		}
		for (Label, Name, Size, Frames, Enc, Fmt) in [("1080p HQ", "hq_noisy", (1920u32, 1080u32), 30u32, HQ_NOISY, "yuv422p"), ("2160p HQX 10 bit", "hqx_noisy", (3840, 2160), 10, HQX_NOISY, "yuv422p10le")] {
			let path = make(&Spec { name: Name, size: Size, enc: Enc, pix_fmt: Fmt, frames: Frames, rate: 25 });
			let mut Dec = match VideoDecoder::open(&path) {
				Ok(D) => D,
				Err(rustdecoder::Error::Gpu(M)) => return eprintln!("skipped: {M}"),
				Err(E) => panic!("open: {E}"),
			};
			Dec.next_frame().unwrap().unwrap();
			let _alone = SPEED.lock().unwrap_or_else(|E| E.into_inner());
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
}

const HQ_NOISY: &[&str] = &["-vf", "noise=alls=20:allf=t", "-c:v", "dnxhd", "-profile:v", "dnxhr_hq"];
const HQX_NOISY: &[&str] = &["-vf", "noise=alls=20:allf=t", "-c:v", "dnxhd", "-profile:v", "dnxhr_hqx"];

static SPEED: Mutex<()> = Mutex::new(());

fn speed(Label: &str, Spec: &Spec, MustReach: f64) {

	let path = make(Spec);
	let _alone = SPEED.lock().unwrap_or_else(|E| E.into_inner());
	let mut F = File::open(&path).unwrap();
	let Movie = rustdecoder::container::read(&mut F).unwrap();
	let Track = Movie.video().unwrap();
	let mut Frames = Vec::new();
	for I in 0..Track.samples.len() {
		let mut B = Vec::new();
		Track.read_sample(&mut F, I, &mut B).unwrap();
		Frames.push(B);
	}
	let Mb: f64 = Frames.iter().map(|F| F.len() as f64).sum::<f64>() / Frames.len() as f64 / 1e6;
	for Threads in [1usize, 4, 8, 0] {
		let Dec = DnxDecoder::new(Threads);
		let mut Pic = Picture::default();
		Dec.decode(&Frames[0], &mut Pic).unwrap();
		let T = Instant::now();
		let Rounds = if Threads == 1 { 1 } else { 3 };
		for _ in 0..Rounds {
			for Fr in &Frames {
				Dec.decode(Fr, &mut Pic).unwrap();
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
fn dnxhr_speed_1080p_hq() {

	if !have_ffmpeg() {
		return;
	}
	speed("1080p HQ 8 bit", &Spec { name: "hq_noisy", size: (1920, 1080), enc: HQ_NOISY, pix_fmt: "yuv422p", frames: 30, rate: 25 }, 24.0);

}

#[test]
fn dnxhr_speed_4k_hqx() {

	if !have_ffmpeg() {
		return;
	}
	speed("2160p HQX 10 bit", &Spec { name: "hqx_noisy", size: (3840, 2160), enc: HQX_NOISY, pix_fmt: "yuv422p10le", frames: 10, rate: 25 }, 25.0);

}

#[test]
fn dnxhr_speed_444_1080p() {

	if !have_ffmpeg() {
		return;
	}
	speed("1080p 444 10 bit", &Spec { name: "444_noisy", size: (1920, 1080), enc: &["-vf", "noise=alls=20:allf=t", "-c:v", "dnxhd", "-profile:v", "dnxhr_444"], pix_fmt: "yuv444p10le", frames: 20, rate: 25 }, 24.0);

}

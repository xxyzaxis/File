#![cfg(windows)]

mod common;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{have_ffmpeg, temp_dir};
use rustdecoder::VideoDecoder;

struct Clip<'a> {
	name: &'a str,
	size: &'a str,
	secs: u32,
	args: &'a [&'a str],
	mux: &'a [&'a str],
}

fn make_clip(C: &Clip) -> PathBuf {

	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(C.name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_file_name(format!("part-{}", C.name));
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Status = Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-f", "lavfi", "-i"])
		.arg(format!("testsrc2=size={}:rate=25", C.size))
		.args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t", &C.secs.to_string(), "-vf", "noise=alls=5:allf=t", "-pix_fmt", "yuv420p", "-c:v"])
		.args(C.args)
		.args(["-c:a", "mp2", "-b:a", "128k", "-ac", "2"])
		.args(C.mux)
		.arg(&Tmp)
		.status()
		.expect("ffmpeg");
	assert!(Status.success(), "ffmpeg could not make {}", C.name);
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Out

}

#[derive(Debug)]
struct Report {
	frames: usize,
	ref_frames: usize,
	max_diff: u32,
	differing: u64,
	total: u64,
	hist: [u64; 9],
	pts_monotonic: bool,
	codec: &'static str,
}

fn compare(Clip: &Path) -> Option<Report> {

	let mut Dec = match VideoDecoder::open(Clip) {
		Ok(D) => D,
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			return None;
		}
		Err(E) => panic!("open {}: {E}", Clip.display()),
	};
	let Info = Dec.info().clone();
	let mut Ff = Command::new("ffmpeg")
		.args(["-v", "error", "-i"])
		.arg(Clip)
		.args(["-map", "0:v:0", "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "nv12", "-"])
		.stdout(Stdio::piped())
		.spawn()
		.expect("ffmpeg");
	let mut Out = Ff.stdout.take().unwrap();
	let mut R = Report { frames: 0, ref_frames: 0, max_diff: 0, differing: 0, total: 0, hist: [0; 9], pts_monotonic: true, codec: Dec.codec_name() };
	let (W, H) = (Info.width as usize, Info.height as usize);
	let mut RefFrame = vec![0u8; W * H * 3 / 2 + W * (H % 2)];
	let mut LastPts = i64::MIN;
	while let Some(F) = Dec.next_frame().unwrap() {
		let Planes = Dec.read_back(&F).unwrap();
		assert_eq!((Planes.width as usize, Planes.height as usize), (W, H));
		R.pts_monotonic &= F.pts > LastPts;
		LastPts = F.pts;
		let Cw = W.div_ceil(2);
		let Ch = H.div_ceil(2);
		RefFrame.resize(W * H + Cw * 2 * Ch, 0);
		if Out.read_exact(&mut RefFrame).is_err() {
			break;
		}
		if std::env::var("MPEG2_FRAMES").is_ok() {
			if R.frames == 0 {
				let _ = std::fs::write(temp_dir().join("m2dump.y"), Planes.y.iter().map(|V| *V as u8).collect::<Vec<u8>>());
			}
			let Sad: u64 = Planes.y.iter().zip(&RefFrame[..W * H]).map(|(A, B)| (*A as i32 - *B as i32).unsigned_abs() as u64).sum();
			if R.frames == 0 { let Bands: Vec<String> = (0..H / 16).map(|B| { let S: u64 = (B * 16 * W..(B + 1) * 16 * W).map(|I| (Planes.y[I] as i32 - RefFrame[I] as i32).unsigned_abs() as u64).sum(); format!("{:.0}", S as f64 / (16 * W) as f64) }).collect(); eprintln!("bands {}", Bands.join(" ")); }
			eprintln!("  y[..6]={:?} ref={:?}", &Planes.y[..6], &RefFrame[..6]);
			eprintln!("frame {} pts {}: mean |diff| luma {:.2}", R.frames, F.pts, Sad as f64 / (W * H) as f64);
		}
		R.frames += 1;
		let (Ry, Ruv) = RefFrame.split_at(W * H);
		for (A, B) in Planes.y.iter().zip(Ry).chain(Planes.uv.iter().zip(Ruv)) {
			let D = (*A as i32 - *B as i32).unsigned_abs();
			R.total += 1;
			R.hist[D.min(8) as usize] += 1;
			if D != 0 {
				R.differing += 1;
			}
			R.max_diff = R.max_diff.max(D);
		}
	}
	R.ref_frames = R.frames;
	let mut Extra = Vec::new();
	R.ref_frames += Out.read_to_end(&mut Extra).map_or(0, |N| N / RefFrame.len().max(1));
	let _ = Ff.kill();
	let _ = Ff.wait();
	Some(R)

}

fn check(C: Clip, Frames: usize, MaxDiff: u32) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_clip(&C);
	let Some(R) = compare(&Clip) else { return };
	eprintln!(
		"{}: {} ({}) {} frames, ffmpeg {}; max |diff| {}, {:.4}% of samples differ; histogram of |diff| 0..8+: {:?}; pts increasing: {}",
		C.name,
		R.codec,
		C.args.join(" "),
		R.frames,
		R.ref_frames,
		R.max_diff,
		100.0 * R.differing as f64 / R.total.max(1) as f64,
		R.hist,
		R.pts_monotonic
	);
	assert_eq!(R.frames, Frames, "{}: frame count", C.name);
	assert_eq!(R.ref_frames, Frames, "{}: ffmpeg frame count", C.name);
	assert!(R.max_diff <= MaxDiff, "{}: largest difference {} (allowed {MaxDiff})", C.name, R.max_diff);
	let Within1 = (R.hist[0] + R.hist[1]) as f64 / R.total.max(1) as f64;
	assert!(Within1 >= 0.98, "{}: only {:.2}% of samples within 1", C.name, 100.0 * Within1);
	assert!(R.pts_monotonic, "{}: presentation times not increasing", C.name);

}

#[test]
fn mpeg2_progressive_ps_no_b_frames() {
	check(Clip { name: "m2_prog_nob.mpg", size: "640x352", secs: 3, args: &["mpeg2video", "-b:v", "4M", "-g", "12", "-bf", "0"], mux: &["-f", "mpeg"] }, 75, 12);
}

#[test]
fn mpeg2_progressive_ps_b_frames() {
	check(Clip { name: "m2_prog_b.mpg", size: "640x352", secs: 3, args: &["mpeg2video", "-b:v", "4M", "-g", "12", "-bf", "2"], mux: &["-f", "mpeg"] }, 75, 12);
}

#[test]
fn mpeg2_interlaced_ps_b_frames() {
	check(Clip { name: "m2_int_b.mpg", size: "720x576", secs: 2, args: &["mpeg2video", "-b:v", "6M", "-g", "12", "-bf", "2", "-flags", "+ilme+ildct", "-top", "1"], mux: &["-f", "vob"] }, 50, 12);
}

#[test]
fn mpeg2_custom_matrices_ts() {

	let Intra: Vec<String> = (0..64).map(|I| (8 + I / 2).to_string()).collect();
	let Inter: Vec<String> = (0..64).map(|I| (16 + I / 4).to_string()).collect();
	let Intra = Intra.join(",");
	let Inter = Inter.join(",");
	let Args = ["mpeg2video", "-b:v", "4M", "-g", "12", "-bf", "2", "-intra_matrix", &Intra, "-inter_matrix", &Inter];
	check(Clip { name: "m2_matrix.ts", size: "640x352", secs: 2, args: &Args, mux: &["-f", "mpegts"] }, 50, 12);

}

#[test]
fn mpeg2_q_scale_type_and_intra_vlc() {
	check(Clip { name: "m2_qs.mpg", size: "640x352", secs: 2, args: &["mpeg2video", "-b:v", "2M", "-g", "15", "-bf", "2", "-non_linear_quant", "1", "-qmax", "28", "-intra_vlc", "1", "-alternate_scan", "1"], mux: &["-f", "mpeg"] }, 50, 12);
}

#[test]
fn mpeg2_720p_ts() {
	check(Clip { name: "m2_720.ts", size: "1280x720", secs: 2, args: &["mpeg2video", "-b:v", "8M", "-g", "12", "-bf", "2"], mux: &["-f", "mpegts"] }, 50, 12);
}

#[test]
fn mpeg2_raw_elementary_stream() {
	check(Clip { name: "m2_raw.m2v", size: "640x352", secs: 2, args: &["mpeg2video", "-b:v", "3M", "-g", "12", "-bf", "2", "-an"], mux: &["-an", "-f", "mpeg2video"] }, 50, 12);
}

#[test]
fn mpeg2_mxf() {
	check(Clip { name: "m2.mxf", size: "720x576", secs: 2, args: &["mpeg2video", "-b:v", "30M", "-g", "1", "-bf", "0", "-minrate", "30M", "-maxrate", "30M", "-bufsize", "1200k", "-flags", "+ildct+ilme", "-an"], mux: &["-an", "-f", "mxf"] }, 50, 12);
}

#[test]
fn mpeg2_mxf_long_gop() {
	check(Clip { name: "m2_long.mxf", size: "720x576", secs: 2, args: &["mpeg2video", "-b:v", "8M", "-g", "6", "-bf", "2"], mux: &["-an", "-f", "mxf"] }, 50, 12);
}

#[test]
fn mpeg1_is_refused() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make_clip(&Clip { name: "m1.mpg", size: "352x288", secs: 3, args: &["mpeg1video", "-b:v", "1150k", "-g", "12", "-bf", "2"], mux: &["-f", "mpeg"] });
	match VideoDecoder::open(&Clip) {
		Err(rustdecoder::Error::Unsupported(M)) => eprintln!("MPEG-1 refused: {M}"),
		Err(rustdecoder::Error::Gpu(M)) => eprintln!("skipped: {M}"),
		Other => panic!("MPEG-1 should be refused, got {:?}", Other.map(|d| d.codec_name())),
	}

}

#[test]
fn mp2_audio_in_a_program_stream() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_clip(&Clip { name: "m2_prog_b.mpg", size: "640x352", secs: 3, args: &["mpeg2video", "-b:v", "4M", "-g", "12", "-bf", "2"], mux: &["-f", "mpeg"] });
	let mut Dec = match rustdecoder::audio::AudioDecoder::open(&Clip) {
		Ok(Some(D)) => D,
		Ok(None) => panic!("no audio track"),
		Err(E) => {
			eprintln!("skipped: {E}");
			return;
		}
	};
	let (Rate, Ch) = (Dec.info().sample_rate, Dec.info().channels as usize);
	let (Start, Ours) = Dec.decode_all().unwrap();
	let Out = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&Clip).args(["-map", "0:a:0", "-f", "f32le", "-ac", &Ch.to_string(), "-"]).output().expect("ffmpeg");
	let Theirs: Vec<f32> = Out.stdout.chunks_exact(4).map(|B| f32::from_le_bytes([B[0], B[1], B[2], B[3]])).collect();
	let mut Best = (f64::MAX, 0i64);
	for Shift in -1200i64..=1200 {
		let mut E = 0f64;
		for I in (20000..24000).step_by(Ch) {
			let J = I as i64 - Shift * Ch as i64;
			if J < 0 || J as usize >= Theirs.len() || I >= Ours.len() {
				continue;
			}
			let D = (Ours[I] - Theirs[J as usize]) as f64;
			E += D * D;
		}
		if E < Best.0 {
			Best = (E, Shift);
		}
	}
	let N = Ours.len().min(Theirs.len()) as i64 - 2400 * Ch as i64;
	let (mut Max, mut Sum, mut Cnt) = (0f32, 0f64, 0u64);
	for I in 4800 * Ch as i64..N {
		let J = I - Best.1 * Ch as i64;
		if J < 0 || J as usize >= Theirs.len() {
			continue;
		}
		let D = (Ours[I as usize] - Theirs[J as usize]).abs();
		Max = Max.max(D);
		Sum += (D as f64) * (D as f64);
		Cnt += 1;
	}
	let Rms = (Sum / Cnt.max(1) as f64).sqrt();
	eprintln!("MP2: {Rate} Hz, {Ch} ch, starts at {Start:.4} s, {} frames ours / {} ffmpeg, best shift {} frames, max |diff| {Max:.5}, rms {Rms:.6}", Ours.len() / Ch, Theirs.len() / Ch, Best.1);
	assert!(Rms < 0.01, "MP2 decode differs: rms {Rms}");

}

#[test]
fn mpeg2_1080_height_is_cropped_from_1088() {
	check(Clip { name: "m2_1080.ts", size: "1920x1080", secs: 1, args: &["mpeg2video", "-b:v", "15M", "-g", "12", "-bf", "2", "-flags", "+ilme+ildct"], mux: &["-f", "mpegts"] }, 25, 12);
}

#[test]
fn mpeg2_422_is_refused() {

	if !have_ffmpeg() {
		return;
	}
	let Out = temp_dir().join("m2_422.mpg");
	if !Out.exists() {
		let Status = Command::new("ffmpeg")
			.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x352:rate=25", "-t", "1", "-pix_fmt", "yuv422p", "-c:v", "mpeg2video", "-b:v", "20M", "-f", "mpeg"])
			.arg(&Out)
			.status()
			.expect("ffmpeg");
		assert!(Status.success());
	}
	match VideoDecoder::open(&Out) {
		Err(rustdecoder::Error::Unsupported(M)) => eprintln!("4:2:2 refused: {M}"),
		Err(rustdecoder::Error::Gpu(M)) => eprintln!("skipped: {M}"),
		Other => panic!("4:2:2 should be refused, got {:?}", Other.map(|d| d.codec_name())),
	}

}

#[test]
fn mpeg2_seek_to_a_key_sample() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make_clip(&Clip { name: "m2_prog_b.mpg", size: "640x352", secs: 3, args: &["mpeg2video", "-b:v", "4M", "-g", "12", "-bf", "2"], mux: &["-f", "mpeg"] });
	let mut Dec = match VideoDecoder::open(&Clip) {
		Ok(D) => D,
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			return;
		}
		Err(E) => panic!("{E}"),
	};
	let mut All = std::collections::HashMap::new();
	let mut Order = Vec::new();
	while let Some(F) = Dec.next_frame().unwrap() {
		let P = Dec.read_back(&F).unwrap();
		All.insert(F.pts, P.y.iter().fold(0u64, |H, V| H.wrapping_mul(31).wrapping_add(*V as u64)));
		Order.push(F.pts);
	}
	let Keys: Vec<usize> = Dec.track().samples.iter().enumerate().filter(|(_, S)| S.key).map(|(I, _)| I).collect();
	assert!(Keys.len() >= 5, "{} key samples", Keys.len());
	let K = Keys[3];
	let KeyPts = Dec.track().samples[K].pts;
	Dec.seek_to_sample(K);
	let mut N = 0;
	let mut First = None;
	while let Some(F) = Dec.next_frame().unwrap() {
		let P = Dec.read_back(&F).unwrap();
		let H = P.y.iter().fold(0u64, |H, V| H.wrapping_mul(31).wrapping_add(*V as u64));
		assert_eq!(All.get(&F.pts), Some(&H), "picture at {} after the seek differs from the full decode", F.pts);
		First.get_or_insert(F.pts);
		N += 1;
	}
	eprintln!("seek to key sample {K} (pts {KeyPts}): {N} pictures, first at {:?}, all equal to the full decode", First);
	assert_eq!(First, Some(KeyPts));
	assert!(N >= 75 - 36 - 2);

}

#[test]
fn mpeg2_damaged_streams_do_not_panic() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make_clip(&Clip { name: "m2_prog_b.mpg", size: "640x352", secs: 3, args: &["mpeg2video", "-b:v", "4M", "-g", "12", "-bf", "2"], mux: &["-f", "mpeg"] });
	let Good = std::fs::read(&Clip).unwrap();
	let mut Seed = 12345u64;
	let mut Rnd = move || {
		Seed = Seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
		(Seed >> 33) as usize
	};
	for Round in 0..6 {
		let mut D = Good.clone();
		if Round < 2 {
			D.truncate(Good.len() * (Round + 1) / 3);
		} else {
			for _ in 0..40 {
				let I = 2048 + Rnd() % (D.len() - 2048);
				D[I] ^= 1 << (Rnd() % 8);
			}
		}
		let P = temp_dir().join(format!("m2_damaged_{Round}.mpg"));
		std::fs::write(&P, &D).unwrap();
		let Ok(mut Dec) = VideoDecoder::open(&P) else { continue };
		let mut Frames = 0;
		for _ in 0..200 {
			match Dec.next_frame() {
				Ok(Some(_)) => Frames += 1,
				Ok(None) => break,
				Err(_) => break,
			}
		}
		eprintln!("damaged {Round}: {Frames} frames, no panic");
		let _ = std::fs::remove_file(&P);
	}

}

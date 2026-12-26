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
	pix_fmt: &'a str,
	vf: &'a str,
	args: &'a [&'a str],
	two_pass: bool,
}

impl<'a> Clip<'a> {
	fn new(Name: &'a str, Args: &'a [&'a str]) -> Self {
		Self { name: Name, size: "640x360", secs: 3, pix_fmt: "yuv420p", vf: "", args: Args, two_pass: false }
	}
}

const BASE: &[&str] = &["-b:v", "1M", "-deadline", "good", "-cpu-used", "4", "-row-mt", "1"];

fn vp9_args(Extra: &[&str]) -> Vec<String> {
	BASE.iter().chain(Extra).map(|S| S.to_string()).collect()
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
	let Vf = match C.vf {
		"" => "noise=alls=6:allf=t".to_string(),
		"clean" => "null".to_string(),
		F => format!("noise=alls=6:allf=t,{F}"),
	};
	let Run = |Pass: Option<&str>, Log: &Path, Sink: &Path, Fmt: &str| {
		let mut Cmd = Command::new("ffmpeg");
		Cmd.args(["-y", "-v", "error", "-f", "lavfi", "-i"])
			.arg(format!("testsrc2=size={}:rate=30", C.size))
			.args(["-t", &C.secs.to_string(), "-vf", &Vf, "-pix_fmt", C.pix_fmt, "-c:v", "libvpx-vp9"])
			.args(C.args);
		if let Some(P) = Pass {
			Cmd.args(["-pass", P, "-passlogfile"]).arg(Log);
		}
		Cmd.args(["-f", Fmt]).arg(Sink).status().expect("ffmpeg")
	};
	let Log = temp_dir().join(format!("{}.pass", C.name));
	let Status = if C.two_pass {
		let First = Run(Some("1"), &Log, Path::new("-"), "null");
		assert!(First.success(), "ffmpeg first pass of {}", C.name);
		let Second = Run(Some("2"), &Log, &Tmp, "webm");
		let _ = std::fs::remove_file(temp_dir().join(format!("{}.pass-0.log", C.name)));
		Second
	} else {
		Run(None, &Log, &Tmp, "webm")
	};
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
	first_mismatch: Option<String>,
	fps: f64,
	sizes: Vec<(u32, u32)>,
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
	let Ten = Info.bit_depth == 10;
	let mut Ff = Command::new("ffmpeg")
		.args(["-v", "error", "-noautorotate", "-i"])
		.arg(Clip)
		.args(["-noautoscale", "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", if Ten { "p010le" } else { "nv12" }, "-"])
		.stdout(Stdio::piped())
		.spawn()
		.expect("ffmpeg");
	let mut Out = Ff.stdout.take().unwrap();
	let mut Report = Report { frames: 0, first_mismatch: None, fps: 0.0, sizes: Vec::new() };
	let T0 = std::time::Instant::now();
	let Bytes = if Ten { 2 } else { 1 };
	let mut RefFrame = Vec::new();
	loop {
		let Some(F) = Dec.next_frame().unwrap() else { break };
		let Planes = Dec.read_back(&F).unwrap();
		let (W, h) = (Planes.width as usize, Planes.height as usize);
		if Report.sizes.last() != Some(&(W as u32, h as u32)) {
			Report.sizes.push((W as u32, h as u32));
		}
		let YLen = W * h * Bytes;
		RefFrame.resize(YLen + W * (h / 2) * Bytes, 0);
		if Out.read_exact(&mut RefFrame).is_err() {
			Report.first_mismatch = Some(format!("ffmpeg has fewer frames than we decoded (we are at {})", Report.frames));
			break;
		}
		let (Ry, Ruv) = RefFrame.split_at(YLen);
		let At = |Plane: &[u8], I: usize| -> u16 {
			if Ten { u16::from_le_bytes([Plane[2 * I], Plane[2 * I + 1]]) >> 6 } else { Plane[I] as u16 }
		};
		let Bad = Planes.y.iter().enumerate().find(|(I, V)| **V != At(Ry, *I)).map(|(I, V)| format!("Y x={} y={} gpu={} ffmpeg={}", I % W, I / W, V, At(Ry, I)));
		let Bad = Bad.or_else(|| Planes.uv.iter().enumerate().find(|(I, V)| **V != At(Ruv, *I)).map(|(I, V)| format!("UV x={} y={} gpu={} ffmpeg={}", I % W, I / W, V, At(Ruv, I))));
		if let Some(B) = Bad {
			Report.first_mismatch.get_or_insert(format!("frame {} (pts {}, {W}x{h}): {B}", Report.frames, F.pts));
		}
		Report.frames += 1;
	}
	Report.fps = Report.frames as f64 / T0.elapsed().as_secs_f64();
	if Report.first_mismatch.is_none() {
		let mut Extra = [0u8; 1];
		if Out.read(&mut Extra).unwrap_or(0) > 0 {
			Report.first_mismatch = Some(format!("ffmpeg has more frames than the {} we decoded", Report.frames));
		}
	}
	let _ = Ff.kill();
	let _ = Ff.wait();
	Some(Report)

}

fn check_path(Name: &str, Clip: &Path, Frames: usize) {

	let Some(R) = compare(Clip) else { return };
	eprintln!("{Name}: {} frames compared with ffmpeg ({:.0} fps incl. read-back), sizes {:?}: {:?}", R.frames, R.fps, R.sizes, R.first_mismatch);
	assert_eq!(R.frames, Frames, "{Name}: frame count");
	assert_eq!(R.first_mismatch, None, "{Name}");

}

fn check(C: Clip, Frames: usize) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_clip(&C);
	check_path(C.name, &Clip, Frames);

}

#[test]
fn profile0_defaults() {
	check(Clip::new("vp9_default.webm", &["-b:v", "1M", "-cpu-used", "4"]), 90);
}

#[test]
fn profile0_one_pass_with_lookahead() {

	let A = vp9_args(&["-lag-in-frames", "25", "-auto-alt-ref", "1", "-g", "60"]);
	let A: Vec<&str> = A.iter().map(|S| S.as_str()).collect();
	check(Clip::new("vp9_altref.webm", &A), 90);

}

#[test]
fn profile0_two_pass_superframes() {

	let mut C = Clip::new("vp9_2pass.webm", &["-b:v", "800k", "-auto-alt-ref", "1", "-lag-in-frames", "25", "-g", "90", "-cpu-used", "2"]);
	C.two_pass = true;
	check(C, 90);

}

#[test]
fn profile0_multi_layer_alt_ref_show_existing() {

	let mut C = Clip::new("vp9_multiarf.webm", &["-b:v", "300k", "-auto-alt-ref", "6", "-enable-tpl", "1", "-lag-in-frames", "25", "-g", "150", "-cpu-used", "1"]);
	C.vf = "clean";
	C.two_pass = true;
	check(C, 90);

}

#[test]
fn profile2_10_bit_multi_layer_alt_ref() {

	let mut C = Clip::new("vp9_10bit_multiarf.webm", &["-profile:v", "2", "-b:v", "400k", "-auto-alt-ref", "6", "-enable-tpl", "1", "-lag-in-frames", "25", "-g", "150", "-cpu-used", "2"]);
	C.pix_fmt = "yuv420p10le";
	C.two_pass = true;
	check(C, 90);

}

#[test]
fn profile0_no_alt_ref() {

	let A = vp9_args(&["-lag-in-frames", "0", "-auto-alt-ref", "0", "-g", "30"]);
	let A: Vec<&str> = A.iter().map(|S| S.as_str()).collect();
	check(Clip::new("vp9_noaltref.webm", &A), 90);

}

#[test]
fn profile0_tile_columns_720p() {

	let A = vp9_args(&["-tile-columns", "2", "-lag-in-frames", "16", "-auto-alt-ref", "1"]);
	let A: Vec<&str> = A.iter().map(|S| S.as_str()).collect();
	let mut C = Clip::new("vp9_tiles720.webm", &A);
	C.size = "1280x720";
	check(C, 90);

}

#[test]
fn profile0_tile_rows() {

	let A = vp9_args(&["-tile-columns", "1", "-tile-rows", "2"]);
	let A: Vec<&str> = A.iter().map(|S| S.as_str()).collect();
	check(Clip::new("vp9_tilerows.webm", &A), 90);

}

#[test]
fn profile0_error_resilient_and_frame_parallel() {

	let A = vp9_args(&["-error-resilient", "1", "-frame-parallel", "1"]);
	let A: Vec<&str> = A.iter().map(|S| S.as_str()).collect();
	check(Clip::new("vp9_errres.webm", &A), 90);

}

#[test]
fn profile0_segmentation_aq() {

	let A = vp9_args(&["-aq-mode", "1", "-lag-in-frames", "10", "-auto-alt-ref", "1"]);
	let A: Vec<&str> = A.iter().map(|S| S.as_str()).collect();
	check(Clip::new("vp9_aq1.webm", &A), 90);
	let A = vp9_args(&["-aq-mode", "3", "-deadline", "realtime", "-lag-in-frames", "0"]);
	let A: Vec<&str> = A.iter().map(|S| S.as_str()).collect();
	check(Clip::new("vp9_aq3.webm", &A), 90);

}

#[test]
fn profile0_lossless() {
	check(Clip::new("vp9_lossless.webm", &["-lossless", "1", "-cpu-used", "5"]), 90);
}

#[test]
fn profile0_odd_size() {

	let mut C = Clip::new("vp9_odd.webm", &["-b:v", "800k", "-cpu-used", "5"]);
	C.size = "642x362";
	check(C, 90);

}

#[test]
fn profile0_loop_filter_sharpness_and_static_thresh() {
	check(Clip::new("vp9_sharp.webm", &["-b:v", "600k", "-cpu-used", "3", "-sharpness", "5", "-static-thresh", "200", "-lag-in-frames", "12", "-auto-alt-ref", "1"]), 90);
}

#[test]
fn profile2_10_bit() {

	let A = vp9_args(&["-profile:v", "2", "-lag-in-frames", "20", "-auto-alt-ref", "1"]);
	let A: Vec<&str> = A.iter().map(|S| S.as_str()).collect();
	let mut C = Clip::new("vp9_10bit.webm", &A);
	C.pix_fmt = "yuv420p10le";
	check(C, 90);

}

fn joined(Name: &str, First: &str, Second: &str) -> Option<PathBuf> {

	let Out = temp_dir().join(Name);
	if Out.exists() {
		return Some(Out);
	}
	let Mk = |Size: &str| {
		let Name = format!("vp9_join_{Size}.webm");
		let mut C = Clip::new(&Name, &["-b:v", "500k", "-cpu-used", "5", "-g", "30"]);
		C.size = Size;
		C.secs = 2;
		make_clip(&C)
	};
	let (A, B) = (Mk(First), Mk(Second));
	let List = temp_dir().join(format!("{Name}.txt"));
	let Q = |P: &Path| format!("file '{}'\n", P.to_string_lossy().replace('\\', "/"));
	std::fs::write(&List, format!("{}{}", Q(&A), Q(&B))).unwrap();
	let Tmp = Out.with_file_name(format!("part-{Name}"));
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Status = Command::new("ffmpeg").args(["-y", "-v", "error", "-f", "concat", "-safe", "0", "-i"]).arg(&List).args(["-c", "copy", "-f", "webm"]).arg(&Tmp).status().expect("ffmpeg");
	let _ = std::fs::remove_file(&List);
	if !Status.success() {
		return None;
	}
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Some(Out)

}

#[test]
fn size_change_at_a_key_frame_larger_to_smaller() {

	if !have_ffmpeg() {
		return;
	}
	let Some(P) = joined("vp9_big_small.webm", "640x360", "320x180") else { return };
	check_path("big_small", &P, 120);

}

#[test]
fn size_change_at_a_key_frame_smaller_to_larger() {

	if !have_ffmpeg() {
		return;
	}
	let Some(P) = joined("vp9_small_big.webm", "320x180", "640x360") else { return };
	check_path("small_big", &P, 120);

}

#[test]
fn h264_in_mkv() {

	if !have_ffmpeg() {
		return;
	}
	let P = common::make_mkv("gpu_h264.mkv", &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-x264-params", "log-level=error:keyint=30:bframes=3:ref=4"], &["-c:a", "aac"], &[]);
	check_path("h264 in mkv", &P, 90);

}

#[test]
fn hevc_in_mkv() {

	if !have_ffmpeg() {
		return;
	}
	let P = common::make_mkv("gpu_hevc.mkv", &["-c:v", "libx265", "-pix_fmt", "yuv420p", "-preset", "ultrafast", "-x265-params", "log-level=error:keyint=30:bframes=3"], &["-c:a", "pcm_s16le"], &[]);
	check_path("hevc in mkv", &P, 90);

}

#[test]
fn profile1_444_is_refused_clearly() {

	if !have_ffmpeg() {
		return;
	}
	let mut C = Clip::new("vp9_444.webm", &["-profile:v", "1", "-b:v", "1M", "-cpu-used", "5"]);
	C.pix_fmt = "yuv444p";
	let Clip = make_clip(&C);
	match VideoDecoder::open(&Clip) {
		Err(rustdecoder::Error::Unsupported(M)) => eprintln!("4:4:4 refused: {M}"),
		Other => panic!("4:4:4 was not refused: {:?}", Other.map(|d| d.codec_name())),
	}

}

#[test]
fn features_in_the_clips() {

	use rustdecoder::vp9::{Parser, split_superframe};
	if !have_ffmpeg() {
		return;
	}
	let mut Names: Vec<_> = std::fs::read_dir(temp_dir()).unwrap().flatten().map(|E| E.path()).filter(|P| P.file_name().is_some_and(|N| N.to_string_lossy().starts_with("vp9_") && N.to_string_lossy().ends_with(".webm"))).collect();
	Names.sort();
	for P in Names {
		let Ok(M) = rustdecoder::container::read(&mut std::fs::File::open(&P).unwrap()) else { continue };
		let Some(T) = M.video() else { continue };
		let mut F = std::fs::File::open(&P).unwrap();
		let mut Buf = Vec::new();
		let mut Parser = Parser::new();
		let (mut Packets, mut Super, mut Hidden, mut Existing, mut IntraOnly, mut Seg, mut Tiles, mut Inter, mut Key) = (0, 0, 0, 0, 0, 0, 0, 0, 0);
		let mut Filters = [0u32; 5];
		for I in 0..T.samples.len() {
			T.read_sample(&mut F, I, &mut Buf).unwrap();
			let Frames = split_superframe(&Buf).unwrap();
			Packets += 1;
			if Frames.len() > 1 {
				Super += 1;
			}
			for Fr in Frames {
				let h = Parser.parse(Fr).unwrap();
				if h.show_existing.is_some() {
					Existing += 1;
					continue;
				}
				Parser.refresh(h.refresh_frame_flags, h.width, h.height);
				Hidden += !h.show_frame as u32;
				IntraOnly += h.intra_only as u32;
				Seg += h.seg.enabled as u32;
				Tiles += (h.log2_tile_cols > 0 || h.log2_tile_rows > 0) as u32;
				Key += h.key_frame as u32;
				Inter += (!h.is_intra()) as u32;
				if !h.is_intra() {
					Filters[h.interp_filter as usize] += 1;
				}
			}
		}
		eprintln!("{}: {Packets} packets, {Super} superframes, {Key} key, {Inter} inter, {IntraOnly} intra-only, {Hidden} hidden, {Existing} show-existing, {Seg} with segmentation, {Tiles} tiled, filters {Filters:?}", P.file_name().unwrap().to_string_lossy());
	}

}

#[test]
fn clip_from_env() {

	let Some(P) = std::env::var_os("RD_CLIP") else { return };
	let Some(R) = compare(Path::new(&P)) else { return };
	eprintln!("RD_CLIP: {} frames, first mismatch {:?}, sizes {:?}", R.frames, R.first_mismatch, R.sizes);

}

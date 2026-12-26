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
	encoder: &'a str,
	args: &'a [&'a str],
	vf: &'a str,
}

impl<'a> Clip<'a> {
	fn svt(Name: &'a str, Args: &'a [&'a str]) -> Self {
		Self { name: Name, size: "640x360", secs: 3, pix_fmt: "yuv420p", encoder: "libsvtav1", args: Args, vf: "" }
	}
}

fn make_clip(C: &Clip) -> PathBuf {

	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(C.name);
	if Out.exists() {
		return Out;
	}
	let Ext = Out.extension().unwrap().to_string_lossy().to_string();
	let Tmp = Out.with_file_name(format!("part-{}", C.name));
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Vf = match C.vf {
		"" => "noise=alls=6:allf=t".to_string(),
		"clean" => "null".to_string(),
		F => format!("noise=alls=6:allf=t,{F}"),
	};
	let Status = Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-f", "lavfi", "-i"])
		.arg(format!("testsrc2=size={}:rate=30", C.size))
		.args(["-t", &C.secs.to_string(), "-vf", &Vf, "-pix_fmt", C.pix_fmt, "-c:v", C.encoder])
		.args(C.args)
		.args(["-f", if Ext == "mp4" { "mp4" } else { "webm" }])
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
	first_mismatch: Option<String>,
	fps: f64,
	sizes: Vec<(u32, u32)>,
	bad: usize,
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
		.args(["-v", "error", "-noautorotate", "-c:v", "libdav1d", "-i"])
		.arg(Clip)
		.args(["-noautoscale", "-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", if Ten { "p010le" } else { "nv12" }, "-"])
		.stdout(Stdio::piped())
		.spawn()
		.expect("ffmpeg");
	let mut Out = Ff.stdout.take().unwrap();
	let mut Report = Report { frames: 0, first_mismatch: None, fps: 0.0, sizes: Vec::new(), bad: 0 };
	let T0 = std::time::Instant::now();
	let Bytes = if Ten { 2 } else { 1 };
	let mut RefFrame = Vec::new();
	loop {
		let Some(F) = Dec.next_frame().unwrap() else { break };
		let Planes = Dec.read_back(&F).unwrap();
		let (W, H) = (Planes.width as usize, Planes.height as usize);
		if Report.sizes.last() != Some(&(W as u32, H as u32)) {
			Report.sizes.push((W as u32, H as u32));
		}
		let YLen = W * H * Bytes;
		RefFrame.resize(YLen + W.div_ceil(2) * 2 * H.div_ceil(2) * Bytes, 0);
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
			Report.first_mismatch.get_or_insert(format!("frame {} (pts {}, {W}x{H}): {B}", Report.frames, F.pts));
			Report.bad += 1;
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
	eprintln!("{Name}: {} frames compared with ffmpeg ({:.0} fps incl. read-back), sizes {:?}: {:?} ({} frames differ)", R.frames, R.fps, R.sizes, R.first_mismatch, R.bad);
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
fn svt_default_mp4_8_bit() {
	check(Clip::svt("av1_svt.mp4", &["-b:v", "1M", "-g", "60"]), 90);
}

#[test]
fn svt_default_webm_8_bit() {
	check(Clip::svt("av1_svt.webm", &["-b:v", "1M", "-g", "60"]), 90);
}

#[test]
fn svt_10_bit_mp4() {

	let mut C = Clip::svt("av1_svt10.mp4", &["-b:v", "1M", "-g", "60"]);
	C.pix_fmt = "yuv420p10le";
	check(C, 90);

}

#[test]
fn svt_10_bit_webm() {

	let mut C = Clip::svt("av1_svt10.webm", &["-b:v", "1M", "-g", "60"]);
	C.pix_fmt = "yuv420p10le";
	check(C, 90);

}

#[test]
fn svt_tiles_720p() {

	let mut C = Clip::svt("av1_svt_tiles.mp4", &["-b:v", "2M", "-g", "60", "-svtav1-params", "tile-columns=2:tile-rows=1"]);
	C.size = "1280x720";
	check(C, 90);

}

#[test]
fn svt_film_grain() {
	check(Clip::svt("av1_svt_grain.mp4", &["-b:v", "1M", "-g", "60", "-svtav1-params", "film-grain=8"]), 90);
}

#[test]
fn libaom_defaults() {

	let mut C = Clip::svt("av1_aom.mp4", &["-b:v", "1M", "-cpu-used", "6", "-g", "60", "-lag-in-frames", "16", "-row-mt", "1"]);
	C.encoder = "libaom-av1";
	check(C, 90);

}

#[test]
fn libaom_tiles_and_odd_size() {

	let mut C = Clip::svt("av1_aom_odd.webm", &["-b:v", "800k", "-cpu-used", "6", "-g", "60", "-tiles", "2x2", "-row-mt", "1"]);
	C.encoder = "libaom-av1";
	C.size = "642x362";
	check(C, 90);

}

fn aom(Name: &str, Params: &str, Extra: &[&str]) {

	let mut Args = vec!["-b:v", "1M", "-cpu-used", "6", "-g", "60", "-lag-in-frames", "16", "-row-mt", "1", "-aom-params", Params];
	Args.extend_from_slice(Extra);
	let mut C = Clip::svt(Name, &Args);
	C.encoder = "libaom-av1";
	check(C, 90);

}

#[test]
fn libaom_segmentation_aq() {
	aom("av1_aom_aq.mp4", "aq-mode=1", &[]);
}

#[test]
fn libaom_quantizer_matrices() {
	aom("av1_aom_qm.mp4", "enable-qm=1:qm-min=2:qm-max=10", &[]);
}

#[test]
fn libaom_delta_q_and_delta_lf() {
	aom("av1_aom_deltaq.mp4", "deltaq-mode=1:delta-lf-mode=1", &[]);
}

#[test]
fn svt_superres_fixed() {
	check(Clip::svt("av1_svt_superres_fixed.mp4", &["-b:v", "1M", "-g", "60", "-svtav1-params", "superres-mode=1:superres-denom=12"]), 90);
}

#[test]
fn svt_superres_random() {
	check(Clip::svt("av1_svt_superres.mp4", &["-b:v", "1M", "-g", "60", "-svtav1-params", "superres-mode=2"]), 90);
}

#[test]
fn svt_random_frame_sizes_reference_scaling() {
	check(Clip::svt("av1_svt_resize.mp4", &["-b:v", "1M", "-g", "60", "-svtav1-params", "resize-mode=2"]), 90);
}

#[test]
fn libaom_error_resilient() {
	aom("av1_aom_errres.mp4", "error-resilient=1", &[]);
}

#[test]
fn libaom_lossless() {
	aom("av1_aom_lossless.mp4", "lossless=1", &[]);
}

#[test]
fn libaom_screen_content() {
	aom("av1_aom_screen.mp4", "tune-content=screen", &[]);
}

#[test]
fn libaom_128_superblocks_and_tile_groups() {
	aom("av1_aom_sb128.mp4", "sb-size=128:tile-columns=2:num-tile-groups=2", &[]);
}

#[test]
fn decode_speed_1080p() {

	if !have_ffmpeg() {
		return;
	}
	let mut C = Clip::svt("av1_svt_1080p.mp4", &["-b:v", "6M", "-g", "120"]);
	C.size = "1920x1080";
	C.secs = 6;
	let Clip = make_clip(&C);
	let mut Dec = match VideoDecoder::open(&Clip) {
		Ok(D) => D,
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			return;
		}
		Err(E) => panic!("{E}"),
	};
	let T0 = std::time::Instant::now();
	let mut N = 0;
	while Dec.next_frame().unwrap().is_some() {
		N += 1;
	}
	Dec.wait_idle().unwrap();
	eprintln!("1080p AV1: {N} frames in {:.2} s = {:.0} fps on {}", T0.elapsed().as_secs_f64(), N as f64 / T0.elapsed().as_secs_f64(), Dec.adapter());
	assert_eq!(N, 180);

}

#[test]
fn seek_to_a_key_frame() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make_clip(&Clip::svt("av1_svt_seek.mp4", &["-b:v", "1M", "-g", "30"]));
	let mut Dec = match VideoDecoder::open(&Clip) {
		Ok(D) => D,
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			return;
		}
		Err(E) => panic!("{E}"),
	};
	let Key = Dec.track().samples.iter().enumerate().skip(1).find(|(_, S)| S.key).map(|(I, _)| I).expect("a second key frame");
	let mut FromStart = Vec::new();
	while let Some(F) = Dec.next_frame().unwrap() {
		if F.pts >= Dec.track().samples[Key].pts {
			FromStart.push(Dec.read_back(&F).unwrap());
		}
	}
	Dec.seek_to_sample(Key);
	let mut AfterSeek = Vec::new();
	while let Some(F) = Dec.next_frame().unwrap() {
		AfterSeek.push(Dec.read_back(&F).unwrap());
	}
	assert_eq!(AfterSeek.len(), FromStart.len());
	assert!(AfterSeek == FromStart, "pictures after the seek differ");

}

#[test]
fn rav1e_defaults() {

	let mut C = Clip::svt("av1_rav1e.mp4", &["-b:v", "1M", "-speed", "8", "-g", "60"]);
	C.encoder = "librav1e";
	check(C, 90);

}

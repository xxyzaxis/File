#![cfg(windows)]

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustdecoder::VideoDecoder;

fn have_ffmpeg() -> bool {
	Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|S| S.success())
}

fn temp_dir() -> PathBuf {

	let D = std::env::temp_dir().join("rustdecoder-tests");
	std::fs::create_dir_all(&D).unwrap();
	D

}

struct Clip<'a> {
	name: &'a str,
	size: &'a str,
	secs: u32,
	vf: &'a str,
	profile: &'a str,
	level: Option<&'a str>,
	x264: &'a str,
	encoder: &'a [&'a str],
}

impl<'a> Clip<'a> {
	fn new(Name: &'a str, Profile: &'a str, X264: &'a str) -> Self {
		Self { name: Name, size: "640x360", secs: 3, vf: "", profile: Profile, level: None, x264: X264, encoder: &[] }
	}
}

fn make_clip(C: &Clip) -> PathBuf {

	let Out = temp_dir().join(C.name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_extension("part.mp4");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Vf = if C.vf.is_empty() { "noise=alls=6:allf=t".to_string() } else { format!("noise=alls=6:allf=t,{}", C.vf) };
	let mut Cmd = Command::new("ffmpeg");
	Cmd.args(["-y", "-v", "error", "-f", "lavfi", "-i"]).arg(format!("testsrc2=size={}:rate=30", C.size)).args(["-t", &C.secs.to_string(), "-vf", &Vf]);
	if C.encoder.is_empty() {
		Cmd.args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-profile:v", C.profile]);
		if let Some(L) = C.level {
			Cmd.args(["-level", L]);
		}
		Cmd.arg("-x264-params").arg(C.x264);
	} else {
		Cmd.args(["-pix_fmt", "yuv420p"]).args(C.encoder);
	}
	Cmd.arg(&Tmp);
	let Status = Cmd.status().expect("ffmpeg");
	if !Status.success() && !C.encoder.is_empty() {
		return PathBuf::new();
	}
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
	bad_frames: Vec<(usize, i32)>,
}

fn compare(Clip: &Path, Max: usize) -> Option<Report> {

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
		.args(["-v", "error", "-noautorotate", "-i"])
		.arg(Clip)
		.args(["-frames:v", &Max.to_string(), "-f", "rawvideo", "-pix_fmt", "nv12", "-"])
		.stdout(Stdio::piped())
		.spawn()
		.expect("ffmpeg");
	let mut Out = Ff.stdout.take().unwrap();
	let (W, h) = (Info.width as usize, Info.height as usize);
	let YLen = W * h;
	let UvLen = W * (h / 2);
	let mut RefFrame = vec![0u8; YLen + UvLen];
	let mut Report = Report { frames: 0, first_mismatch: None, fps: 0.0, bad_frames: Vec::new() };
	let T0 = std::time::Instant::now();
	while Report.frames < Max {
		let Some(F) = Dec.next_frame().unwrap() else { break };
		let Planes = Dec.read_back(&F).unwrap();
		if Out.read_exact(&mut RefFrame).is_err() {
			Report.first_mismatch = Some(format!("ffmpeg has fewer frames than we decoded (we are at {})", Report.frames));
			break;
		}
		assert_eq!((Planes.width as usize, Planes.height as usize), (W, h));
		let (Ry, Ruv) = RefFrame.split_at(YLen);
		let Bad = Planes.y.iter().enumerate().find(|(I, V)| **V != Ry[*I] as u16).map(|(I, V)| format!("Y x={} y={} gpu={} ffmpeg={}", I % W, I / W, V, Ry[I]));
		let Bad = Bad.or_else(|| Planes.uv.iter().enumerate().find(|(I, V)| **V != Ruv[*I] as u16).map(|(I, V)| format!("UV x={} y={} gpu={} ffmpeg={}", I % W, I / W, V, Ruv[I])));
		if let Some(B) = Bad {
			if std::env::var_os("RD_DEBUG").is_some() {
				let NY = Planes.y.iter().enumerate().filter(|(I, V)| **V != Ry[*I] as u16).count();
				let NUv = Planes.uv.iter().enumerate().filter(|(I, V)| **V != Ruv[*I] as u16).count();
				eprintln!("frame {} POC {}: {NY} of {} Y and {NUv} of {} UV samples differ; first {B}", Report.frames, F.poc, Planes.y.len(), Planes.uv.len());
			}
			Report.bad_frames.push((Report.frames, F.poc));
			Report.first_mismatch.get_or_insert(format!("frame {} (POC {}): {B}", Report.frames, F.poc));
		}
		Report.frames += 1;
	}
	Report.fps = Report.frames as f64 / T0.elapsed().as_secs_f64();
	if Report.first_mismatch.is_none() && Report.frames < Max {
		let mut Extra = [0u8; 1];
		if Out.read(&mut Extra).unwrap_or(0) > 0 {
			Report.first_mismatch = Some(format!("ffmpeg has more frames than the {} we decoded", Report.frames));
		}
	}
	let _ = Ff.kill();
	let _ = Ff.wait();
	Some(Report)

}

fn check(C: Clip, Frames: usize) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_clip(&C);
	if Clip.as_os_str().is_empty() {
		eprintln!("skipped: ffmpeg cannot encode {} here", C.name);
		return;
	}
	let Some(R) = compare(&Clip, 100_000) else { return };
	eprintln!("{}: {} frames compared with ffmpeg ({:.0} fps incl. read-back): {:?}", C.name, R.frames, R.fps, R.first_mismatch);
	assert_eq!(R.frames, Frames, "{}: frame count", C.name);
	assert_eq!(R.first_mismatch, None, "{}", C.name);

}

#[test]
fn baseline_cavlc() {
	check(Clip::new("h264_base.mp4", "baseline", "keyint=30:ref=3"), 90);
}

#[test]
fn main_cabac_bframes_pyramid() {
	check(Clip::new("h264_main.mp4", "main", "bframes=3:b-pyramid=normal:keyint=30:ref=4"), 90);
}

#[test]
fn main_cavlc_bframes() {
	check(Clip::new("h264_main_cavlc.mp4", "main", "cabac=0:bframes=3:keyint=30:ref=3"), 90);
}

#[test]
fn high_8x8_transform() {
	check(Clip::new("h264_high.mp4", "high", "bframes=3:8x8dct=1:keyint=30:ref=4"), 90);
}

#[test]
fn high_custom_scaling_matrices() {
	check(Clip::new("h264_high_cqm.mp4", "high", "bframes=3:8x8dct=1:cqm=jvt:keyint=30"), 90);
}

#[test]
fn high_several_slices() {
	check(Clip::new("h264_slices.mp4", "high", "bframes=2:slices=4:keyint=30"), 90);
}

#[test]
fn weighted_prediction() {

	let mut C = Clip::new("h264_weightp.mp4", "high", "weightp=2:weightb=1:bframes=3:ref=3:keyint=60");
	C.vf = "fade=t=in:st=0:d=1.2,fade=t=out:st=1.6:d=1.2";
	check(C, 90);

}

#[test]
fn eight_reference_frames() {
	check(Clip::new("h264_ref8.mp4", "high", "ref=8:bframes=3:b-pyramid=normal:keyint=30"), 90);
}

#[test]
fn long_gop() {

	let mut C = Clip::new("h264_long.mp4", "high", "keyint=250:min-keyint=250:scenecut=0:bframes=3:b-pyramid=normal:ref=4");
	C.secs = 9;
	check(C, 270);

}

#[test]
fn open_gop() {
	check(Clip::new("h264_open.mp4", "high", "open-gop=1:keyint=24:min-keyint=24:bframes=4:b-pyramid=normal:ref=4"), 90);
}

#[test]
fn strict_pyramid_mmco() {
	check(Clip::new("h264_strict.mp4", "high", "bframes=5:b-pyramid=strict:keyint=40:ref=5"), 90);
}

#[test]
fn phone_style_1080p_level_4_1() {

	let mut C = Clip::new("h264_1080p.mp4", "high", "bframes=2:keyint=30:ref=3");
	C.size = "1920x1080";
	C.level = Some("4.1");
	check(C, 90);

}

#[test]
fn nvenc_high_bframes_pyramid() {

	let mut C = Clip::new("h264_nvenc.mp4", "high", "");
	C.encoder = &["-c:v", "h264_nvenc", "-profile:v", "high", "-bf", "3", "-b_ref_mode", "middle", "-rc-lookahead", "8", "-refs", "4"];
	check(C, 90);

}

#[test]
fn frame_pictures_in_an_interlaced_capable_stream() {
	check(Clip::new("h264_fake_interlaced.mp4", "high", "fake-interlaced=1:bframes=2:keyint=30"), 90);
}

#[test]
fn mbaff_top_field_first() {
	check(Clip::new("h264_mbaff_tff.mp4", "high", "tff=1:bframes=2:keyint=30"), 90);
}

#[test]
fn mbaff_bottom_field_first() {
	check(Clip::new("h264_mbaff_bff.mp4", "high", "bff=1:bframes=2:keyint=30"), 90);
}

fn paff_clip(Name: &'static str, Field: &'static str, Extra: &[&'static str]) -> Clip<'static> {

	let mut C = Clip::new(Name, "high", "");
	C.vf = Field;
	let mut Enc = vec!["-c:v", "h264_nvenc", "-profile:v", "high", "-flags", "+ildct+ilme"];
	Enc.extend_from_slice(Extra);
	C.encoder = Box::leak(Enc.into_boxed_slice());
	C

}

#[test]
fn paff_top_field_first() {
	check(paff_clip("h264_paff_tff.mp4", "setfield=tff", &["-bf", "0"]), 90);
}

#[test]
fn paff_bottom_field_first() {
	check(paff_clip("h264_paff_bff.mp4", "setfield=bff", &["-bf", "0"]), 90);
}

#[test]
fn paff_with_b_fields() {
	check(paff_clip("h264_paff_b.mp4", "setfield=tff", &["-bf", "3", "-b_ref_mode", "middle", "-refs", "4"]), 90);
}

fn to_transport_stream(Src: &Path, Name: &str) -> Option<PathBuf> {

	if Src.as_os_str().is_empty() {
		return None;
	}
	let Out = temp_dir().join(Name);
	if !Out.exists() {
		let Tmp = Out.with_extension("part");
		let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
		let M2ts = Name.ends_with(".m2ts");
		let mut Cmd = Command::new("ffmpeg");
		Cmd.args(["-y", "-v", "error", "-i"]).arg(Src).args(["-c", "copy", "-f", "mpegts"]);
		if M2ts {
			Cmd.args(["-mpegts_m2ts_mode", "1"]);
		}
		Cmd.arg(&Tmp);
		if !Cmd.status().is_ok_and(|S| S.success()) {
			return None;
		}
		if std::fs::rename(&Tmp, &Out).is_err() {
			let _ = std::fs::remove_file(&Tmp);
			assert!(Out.exists(), "could not put {} in place", Out.display());
		}
	}
	Some(Out)

}

fn check_ts(C: Clip, Name: &str, Frames: usize) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Src = make_clip(&C);
	let Some(Ts) = to_transport_stream(&Src, Name) else {
		eprintln!("skipped: ffmpeg cannot encode {} here", C.name);
		return;
	};
	let Some(R) = compare(&Ts, 100_000) else { return };
	eprintln!("{Name}: {} frames compared with ffmpeg: {:?}", R.frames, R.first_mismatch);
	assert_eq!(R.frames, Frames, "{Name}: frame count");
	assert_eq!(R.first_mismatch, None, "{Name}");

}

#[test]
fn interlaced_mbaff_in_a_transport_stream() {
	check_ts(Clip::new("h264_mbaff_tff.mp4", "high", "tff=1:bframes=2:keyint=30"), "h264_mbaff_tff.ts", 90);
}

#[test]
fn interlaced_paff_in_a_transport_stream() {
	check_ts(paff_clip("h264_paff_b.mp4", "setfield=tff", &["-bf", "3", "-b_ref_mode", "middle", "-refs", "4"]), "h264_paff_b.ts", 90);
}

#[test]
fn interlaced_1080i_avchd_style_m2ts() {

	let mut C = Clip::new("h264_mbaff_1080i.mp4", "high", "tff=1:bframes=2:keyint=30:ref=3");
	C.size = "1920x1080";
	C.level = Some("4.1");
	check_ts(C, "h264_mbaff_1080i.m2ts", 90);
	let mut C = paff_clip("h264_paff_1080i.mp4", "setfield=tff", &["-bf", "2"]);
	C.size = "1920x1080";
	check_ts(C, "h264_paff_1080i.m2ts", 90);

}

#[test]
fn clip_from_env() {

	let Some(P) = std::env::var_os("RD_CLIP") else { return };
	let Some(R) = compare(Path::new(&P), 100_000) else { return };
	eprintln!("RD_CLIP: {} frames, first mismatch {:?}, mismatching (frame, POC): {:?}", R.frames, R.first_mismatch, R.bad_frames);

}

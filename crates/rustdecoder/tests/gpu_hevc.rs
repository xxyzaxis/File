#![cfg(windows)]

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustdecoder::HevcDecoder;

fn have_ffmpeg() -> bool {
	Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|S| S.success())
}

fn temp_dir() -> PathBuf {

	let D = std::env::temp_dir().join("rustdecoder-tests");
	std::fs::create_dir_all(&D).unwrap();
	D

}

fn make_clip(Name: &str, PixFmt: &str, X265: &str) -> PathBuf {

	let Out = temp_dir().join(Name);
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_extension("part.mp4");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let Status = Command::new("ffmpeg")
		.args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-t", "3"])
		.args(["-vf", "noise=alls=6:allf=t"])
		.args(["-c:v", "libx265", "-pix_fmt", PixFmt, "-x265-params"])
		.arg(format!("log-level=error:{X265}"))
		.arg(&Tmp)
		.status()
		.expect("ffmpeg");
	assert!(Status.success(), "ffmpeg could not make {Name}");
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

	let mut Dec = match HevcDecoder::open(Clip) {
		Ok(D) => D,
		Err(rustdecoder::Error::Gpu(M)) => {
			eprintln!("skipped: {M}");
			return None;
		}
		Err(E) => panic!("open {}: {E}", Clip.display()),
	};
	let Info = Dec.info().clone();
	let (Pix, Bytes) = if Info.bit_depth > 8 { ("p010le", 2usize) } else { ("nv12", 1usize) };
	let mut Ff = Command::new("ffmpeg")
		.args(["-v", "error", "-noautorotate", "-i"])
		.arg(Clip)
		.args(["-frames:v", &Max.to_string(), "-f", "rawvideo", "-pix_fmt", Pix, "-"])
		.stdout(Stdio::piped())
		.spawn()
		.expect("ffmpeg");
	let mut Out = Ff.stdout.take().unwrap();
	let (W, H) = (Info.width as usize, Info.height as usize);
	let YLen = W * H * Bytes;
	let UvLen = W * (H / 2) * Bytes;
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
		assert_eq!((Planes.width as usize, Planes.height as usize), (W, H));
		let Sample = |Buf: &[u8], I: usize| -> u16 {
			if Bytes == 2 { u16::from_le_bytes([Buf[2 * I], Buf[2 * I + 1]]) >> 6 } else { Buf[I] as u16 }
		};
		{
			let (Ry, Ruv) = RefFrame.split_at(YLen);
			let Bad = Planes.y.iter().enumerate().find(|(I, V)| **V != Sample(Ry, *I)).map(|(I, V)| format!("Y x={} y={} gpu={} ffmpeg={}", I % W, I / W, V, Sample(Ry, I)));
			let Bad = Bad.or_else(|| {
				Planes.uv.iter().enumerate().find(|(I, V)| **V != Sample(Ruv, *I)).map(|(I, V)| format!("UV x={} y={} gpu={} ffmpeg={}", I % W, I / W, V, Sample(Ruv, I)))
			});
			if let Some(B) = Bad {
				if std::env::var_os("RD_DEBUG").is_some() {
					let NY = Planes.y.iter().enumerate().filter(|(I, V)| **V != Sample(Ry, *I)).count();
					let NUv = Planes.uv.iter().enumerate().filter(|(I, V)| **V != Sample(Ruv, *I)).count();
					let Mad = Planes.y.iter().enumerate().map(|(I, V)| (*V as i64 - Sample(Ry, I) as i64).unsigned_abs()).sum::<u64>() as f64 / Planes.y.len() as f64;
					eprintln!("mean abs luma difference {Mad:.2}");
					eprintln!("frame {} POC {}: {NY} of {} Y and {NUv} of {} UV samples differ; first {B}", Report.frames, F.poc, Planes.y.len(), Planes.uv.len());
				}
				Report.bad_frames.push((Report.frames, F.poc));
				Report.first_mismatch.get_or_insert(format!("frame {} (POC {}): {B}", Report.frames, F.poc));
			}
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

fn check(Name: &str, PixFmt: &str, X265: &str) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_clip(Name, PixFmt, X265);
	let Some(R) = compare(&Clip, 1000) else { return };
	eprintln!("{Name}: {} frames compared with ffmpeg ({:.0} fps incl. read-back): {:?}", R.frames, R.fps, R.first_mismatch);
	assert_eq!(R.frames, 90, "{Name}: frame count");
	assert_eq!(R.first_mismatch, None, "{Name}");

}

#[test]
fn main_8bit_bframes() {
	check("m8_b3.mp4", "yuv420p", "bframes=3:keyint=30:min-keyint=30");
}

#[test]
fn main10_bframes() {
	check("m10_b3.mp4", "yuv420p10le", "bframes=3:keyint=30:min-keyint=30");
}

#[test]
fn main10_open_gop_pyramid() {
	check("m10_open.mp4", "yuv420p10le", "bframes=6:b-pyramid=1:keyint=24:min-keyint=24:open-gop=1:ref=5");
}

#[test]
fn main_8bit_default_scaling_lists() {
	check("m8_sl.mp4", "yuv420p", "bframes=3:keyint=30:scaling-list=default");
}

#[test]
fn main10_slices_and_tiles_off() {
	check("m10_slices.mp4", "yuv420p10le", "bframes=2:keyint=30:slices=4");
}

#[test]
fn main_8bit_no_bframes() {
	check("m8_p.mp4", "yuv420p", "bframes=0:keyint=20:ref=3");
}

#[test]
fn parameter_sets_only_in_the_stream() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Made = make_clip("m10_inband.mp4", "yuv420p10le", "bframes=3:keyint=30:min-keyint=30:repeat-headers=1");
	let mut Bytes = std::fs::read(&Made).unwrap();
	let Movie = rustdecoder::container::read(&mut std::io::Cursor::new(&Bytes)).unwrap();
	let rustdecoder::mp4::Codec::Hevc { config: Config } = &Movie.video().unwrap().codec else { panic!("not HEVC") };
	let At = Bytes.windows(Config.len()).position(|W| W == &Config[..]).expect("the hvcC in the file");
	Bytes[At + 22] = 0;
	let Clip = temp_dir().join(format!("{}-m10_inband_only.mp4", std::process::id()));
	std::fs::write(&Clip, &Bytes).unwrap();
	let R = compare(&Clip, 1000);
	let _ = std::fs::remove_file(&Clip);
	let Some(R) = R else { return };
	assert_eq!((R.frames, R.first_mismatch), (90, None));

}

#[test]
fn clip_from_env() {

	let Some(P) = std::env::var_os("RD_CLIP") else { return };
	let Some(R) = compare(Path::new(&P), 1000) else { return };
	eprintln!("RD_CLIP: {} frames, first mismatch {:?}, mismatching (frame, POC): {:?}", R.frames, R.first_mismatch, R.bad_frames);

}

#[test]
fn camera_clip_first_60_frames() {

	let Clip = Path::new(r"E:\gelen works 2026\dois erzincan\harbi dois\20261011_C5743.MP4");
	if !Clip.exists() || !have_ffmpeg() {
		eprintln!("skipped: camera clip or ffmpeg not found");
		return;
	}
	let Some(R) = compare(Clip, 60) else { return };
	eprintln!("camera clip: {} frames compared with ffmpeg: {:?}; mismatching (frame, POC): {:?}", R.frames, R.first_mismatch, R.bad_frames);
	assert_eq!(R.frames, 60);
	assert_eq!(R.first_mismatch, None);

}

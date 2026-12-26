#![cfg(windows)]
#![allow(dead_code)]

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use rustdecoder::VideoDecoder;

pub fn compare_decode(Clip: &Path, Max: usize) -> Option<(usize, Option<String>)> {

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
		.args(["-fps_mode", "passthrough", "-frames:v", &Max.to_string(), "-f", "rawvideo", "-pix_fmt", "nv12", "-"])
		.stdout(Stdio::piped())
		.spawn()
		.expect("ffmpeg");
	let mut Out = Ff.stdout.take().unwrap();
	let (W, H) = (Info.width as usize, Info.height as usize);
	let YLen = W * H;
	let mut RefFrame = vec![0u8; YLen + W * (H / 2)];
	let (mut Frames, mut First) = (0usize, None);
	while Frames < Max {
		let Some(F) = Dec.next_frame().unwrap() else { break };
		let Planes = Dec.read_back(&F).unwrap();
		if Out.read_exact(&mut RefFrame).is_err() {
			First = Some(format!("ffmpeg has fewer frames than we decoded (we are at {Frames})"));
			break;
		}
		let (Ry, Ruv) = RefFrame.split_at(YLen);
		let Bad = Planes.y.iter().zip(Ry).position(|(A, B)| *A != *B as u16).map(|I| format!("Y {I}"));
		let Bad = Bad.or_else(|| Planes.uv.iter().zip(Ruv).position(|(A, B)| *A != *B as u16).map(|I| format!("UV {I}")));
		if let Some(B) = Bad {
			First.get_or_insert(format!("frame {Frames} (POC {}): {B}", F.poc));
		}
		Frames += 1;
	}
	let _ = Ff.kill();
	let _ = Ff.wait();
	Some((Frames, First))

}

#![cfg(windows)]
mod common;

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};

use common::*;
use rustdecoder::VideoDecoder;

fn compare(Clip: &Path, Max: usize) -> Option<(usize, Option<String>)> {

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

fn check(Name: &str, Video: &[&str], Mux: &[&str], Frames: usize) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_frag(Name, Video, Mux);
	let Some((N, First)) = compare(&Clip, 100_000) else { return };
	eprintln!("{Name}: {N} frames compared with ffmpeg: {First:?}");
	assert_eq!(N, Frames, "{Name}: frame count");
	assert_eq!(First, None, "{Name}");

}

#[test]
fn h264_empty_moov() {
	check("frag_h264_kf.mp4", FRAG_H264, &["-movflags", "frag_keyframe+empty_moov"], 90);
}

#[test]
fn h264_mixed() {
	check("frag_h264_mixed.mp4", FRAG_H264, &["-movflags", "frag_keyframe"], 90);
}

#[test]
fn h264_cmaf_negative_offsets() {
	check("frag_h264_cmaf.mp4", FRAG_H264, &["-movflags", "+cmaf"], 90);
}

#[test]
fn h264_one_fragment_per_frame() {
	check("frag_h264_perframe.mp4", FRAG_H264, &["-movflags", "empty_moov+default_base_moof", "-frag_duration", "1"], 90);
}

#[test]
fn hevc_empty_moov() {
	check("frag_hevc_kf.mp4", FRAG_HEVC, &["-movflags", "frag_keyframe+empty_moov"], 90);
}

#[test]
fn hevc_dash_separate_moof() {
	check("frag_hevc_sep.mp4", FRAG_HEVC, &["-movflags", "frag_keyframe+empty_moov+separate_moof"], 90);
}

#[test]
fn hevc_cmaf_negative_offsets() {
	check("frag_hevc_cmaf.mp4", FRAG_HEVC, &["-movflags", "+cmaf"], 90);
}

#[test]
fn cut_recording_decodes_what_is_whole() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make_frag("frag_h264_kf.mp4", FRAG_H264, &["-movflags", "frag_keyframe+empty_moov"]);
	let B = std::fs::read(&Clip).unwrap();
	let Moof = B.windows(4).rposition(|W| W == b"moof").unwrap() - 4;
	let Size = u32::from_be_bytes(B[Moof..Moof + 4].try_into().unwrap()) as usize;
	let Mdat = Moof + Size;
	assert_eq!(&B[Mdat + 4..Mdat + 8], b"mdat");
	let Cut = temp_dir().join("frag_h264_kf_cut_decode.mp4");
	std::fs::write(&Cut, &B[..Mdat + 8 + (B.len() - Mdat - 8) / 2]).unwrap();
	let Movie = rustdecoder::container::read(&mut std::fs::File::open(&Cut).unwrap()).unwrap();
	let N = Movie.video().unwrap().samples.len();
	let Some((Frames, First)) = compare(&Cut, N) else { return };
	eprintln!("cut file: {Frames} of {N} pictures compared with ffmpeg: {First:?}");
	assert_eq!(Frames, N);
	assert_eq!(First, None);

}

#[test]
fn control_plain_remux() {

	if !have_ffmpeg() {
		return;
	}
	let Plain = make_frag("frag_h264_plain_control.mp4", FRAG_H264, &[]);
	let Some((N, First)) = compare(&Plain, 100_000) else { return };
	eprintln!("plain remux: {N} frames, {First:?}");
	assert_eq!(First, None);

}

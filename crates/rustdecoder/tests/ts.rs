mod common;

use std::fs::File;
use std::path::Path;

use common::*;
use rustdecoder::mp4::{Codec, Kind, Storage, Track};

const H264: &[&str] = &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-x264-params", "log-level=error:keyint=30:bframes=3"];
const HEVC: &[&str] = &["-c:v", "libx265", "-pix_fmt", "yuv420p", "-preset", "ultrafast", "-x265-params", "log-level=error:keyint=30"];
const AAC: &[&str] = &["-c:a", "aac", "-b:a", "96k"];
const TS: &[&str] = &["-f", "mpegts"];
const M2TS: &[&str] = &["-f", "mpegts", "-mpegts_m2ts_mode", "1"];

#[derive(Clone, Copy, PartialEq)]
enum Bytes {
	Same,
	Header(u32),
}

fn crc(B: &[u8]) -> u32 {
	crc32fast::hash(B)
}

fn check_track(Clip: &Path, T: &Track, Stream: &str, Base: i64, Bytes: Bytes, Tol: i64) -> usize {

	let Want = ffprobe_full(Clip, Stream);
	assert_eq!(T.samples.len(), Want.len(), "{}: {Stream} packet count", Clip.display());
	let Storage::Ts(Layout) = &T.storage else { panic!("not a TS track") };
	let mut F = File::open(Clip).unwrap();
	let mut Raw = Vec::new();
	for (I, (S, W)) in T.samples.iter().zip(&Want).enumerate() {
		let Conv = |v: i64| ((v - Base) as i128 * T.timescale as i128 + 45000).div_euclid(90000) as i64;
		if W.pts != i64::MIN {
			assert!((S.pts - Conv(W.pts)).abs() <= Tol, "{Stream} packet {I}: pts {} want {}", S.pts, Conv(W.pts));
		}
		if W.dts != i64::MIN {
			assert!((S.dts - Conv(W.dts)).abs() <= Tol, "{Stream} packet {I}: dts {} want {}", S.dts, Conv(W.dts));
		}
		assert_eq!(S.key, W.key, "{Stream} packet {I}: key");
		match Bytes {
			Bytes::Same => {
				assert_eq!(Layout.raw_size(I), W.size, "{Stream} packet {I}: size");
				Layout.read_raw(&mut F, S, I, &mut Raw).unwrap();
				assert_eq!(crc(&Raw), W.crc, "{Stream} packet {I}: CRC32");
			}
			Bytes::Header(h) => assert_eq!(S.size + h, W.size, "{Stream} packet {I}: size"),
		}
	}
	Want.len()

}

fn check_nal_lengths(Clip: &Path, T: &Track) {

	let mut F = File::open(Clip).unwrap();
	let mut Buf = Vec::new();
	for I in 0..T.samples.len() {
		T.read_sample(&mut F, I, &mut Buf).unwrap();
		assert_eq!(Buf.len() as u32, T.samples[I].size, "sample {I}: size");
		let mut P = 0usize;
		while P < Buf.len() {
			assert!(P + 4 <= Buf.len(), "sample {I}: cut length");
			let N = u32::from_be_bytes(Buf[P..P + 4].try_into().unwrap()) as usize;
			P += 4 + N;
		}
		assert_eq!(P, Buf.len(), "sample {I}: NAL units do not fill the sample");
	}

}

fn earliest(Clip: &Path, Streams: &[&str]) -> i64 {
	Streams.iter().flat_map(|S| ffprobe_full(Clip, S)).map(|P| P.pts).filter(|&P| P != i64::MIN).min().unwrap()
}

struct Expect {
	video: Option<(&'static str, (u32, u32))>,
	audio: Option<(fn(&Codec) -> bool, u32, u16, Bytes, i64)>,
}

fn check_clip(Name: &str, Video: &[&str], Audio: &[&str], Mux: &[&str], Expect: Expect) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_av(Name, Video, Audio, Mux);
	let Movie = rustdecoder::container::read(&mut File::open(&Clip).unwrap()).unwrap();
	let mut Streams = Vec::new();
	if Expect.video.is_some() {
		Streams.push("v:0");
	}
	if Expect.audio.is_some() {
		Streams.push("a:0");
	}
	let Base = earliest(&Clip, &Streams);
	let mut Report = format!("{Name}: movie {:.3} s", Movie.duration_secs());
	if let Some((Fourcc, (W, h))) = Expect.video {
		let v = Movie.tracks.iter().find(|T| T.kind == Kind::Video).expect("video track");
		assert_eq!(&v.fourcc, Fourcc.as_bytes());
		assert_eq!((v.width, v.height), (W, h), "{Name}: size");
		let N = check_track(&Clip, v, "v:0", Base, Bytes::Same, 0);
		match &v.codec {
			Codec::H264 { .. } | Codec::Hevc { .. } => check_nal_lengths(&Clip, v),
			_ => {}
		}
		Report += &format!(", video {N} packets ({} sync)", v.samples.iter().filter(|s| s.key).count());
	}
	if let Some((is_codec, Rate, Channels, Bytes, Tol)) = Expect.audio {
		let A = Movie.tracks.iter().find(|T| T.kind == Kind::Audio && !T.samples.is_empty()).expect("audio track");
		assert!(is_codec(&A.codec), "{Name}: audio codec {:?}", A.codec);
		assert_eq!((A.sample_rate, A.channels), (Rate, Channels), "{Name}: audio format");
		let N = check_track(&Clip, A, "a:0", Base, Bytes, Tol);
		Report += &format!(", audio {N} packets");
	}
	assert!((Movie.duration_secs() - 3.0).abs() < 0.2, "{Name}: duration {}", Movie.duration_secs());
	eprintln!("{Report}: all match ffprobe");

}

fn is_aac(C: &Codec) -> bool {
	matches!(C, Codec::Aac { .. })
}

#[test]
fn h264_aac_ts() {
	check_clip("t_h264_aac.ts", H264, AAC, TS, Expect { video: Some(("avc1", (640, 360))), audio: Some((is_aac, 48000, 1, Bytes::Header(7), 1)) });
}

fn is_codec(Want: &'static str) -> fn(&Codec) -> bool {
	match Want {
		"hevc" => |C| matches!(C, Codec::Hevc { .. }),
		"ac3" => |C| matches!(C, Codec::Ac3 { .. }),
		"eac3" => |C| matches!(C, Codec::Eac3 { .. }),
		"mp3" => |C| matches!(C, Codec::Mp3),
		"mp2" => |C| matches!(C, Codec::Other),
		"pcm16" => |C| matches!(C, Codec::Pcm { bits: 16, float: false, big_endian: true }),
		"pcm24" => |C| matches!(C, Codec::Pcm { bits: 24, float: false, big_endian: true }),
		_ => unreachable!(),
	}
}

const V: Option<(&str, (u32, u32))> = Some(("avc1", (640, 360)));

#[test]
fn hevc_aac_ts() {
	check_clip("t_hevc_aac.ts", HEVC, AAC, TS, Expect { video: Some(("hvc1", (640, 360))), audio: Some((is_aac, 48000, 1, Bytes::Header(7), 1)) });
}

#[test]
fn h264_ac3_m2ts() {

	let A = &["-c:a", "ac3", "-b:a", "192k"];
	check_clip("t_h264_ac3.m2ts", H264, A, M2TS, Expect { video: V, audio: Some((is_codec("ac3"), 48000, 1, Bytes::Same, 1)) });

}

#[test]
fn h264_eac3_ts() {

	let A = &["-c:a", "eac3", "-b:a", "192k", "-ac", "2"];
	check_clip("t_h264_eac3.ts", H264, A, TS, Expect { video: V, audio: Some((is_codec("eac3"), 48000, 2, Bytes::Same, 1)) });

}

#[test]
fn h264_pcm_bluray_m2ts() {

	let A = &["-c:a", "pcm_bluray", "-ac", "2", "-sample_fmt", "s16"];
	check_clip("t_h264_lpcm16.m2ts", H264, A, M2TS, Expect { video: V, audio: Some((is_codec("pcm16"), 48000, 2, Bytes::Header(4), 1)) });
	let A = &["-c:a", "pcm_bluray", "-ac", "2", "-sample_fmt", "s32"];
	check_clip("t_h264_lpcm24.m2ts", H264, A, M2TS, Expect { video: V, audio: Some((is_codec("pcm24"), 48000, 2, Bytes::Header(4), 1)) });

}

#[test]
fn h264_mp3_ts() {

	let A = &["-c:a", "libmp3lame", "-b:a", "128k"];
	check_clip("t_h264_mp3.ts", H264, A, TS, Expect { video: V, audio: Some((is_codec("mp3"), 48000, 1, Bytes::Same, 1)) });

}

fn check_ps(Name: &str, Video: &[&str], Audio: &[&str], Mux: &[&str], Mpeg2: bool, ACodec: fn(&Codec) -> bool, AChannels: u16) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_av(Name, Video, Audio, Mux);
	let Movie = rustdecoder::container::read(&mut File::open(&Clip).unwrap()).unwrap();
	let v = Movie.tracks.iter().find(|T| T.kind == Kind::Video).expect("video track listed");
	assert_eq!(&v.fourcc, if Mpeg2 { b"mpg2" } else { b"mpg1" });
	assert_eq!((v.width, v.height), (640, 360));
	assert!(!v.samples.is_empty() && Movie.video().is_some());
	let A = Movie.tracks.iter().find(|T| T.kind == Kind::Audio).expect("audio track");
	assert!(ACodec(&A.codec), "{Name}: {:?}", A.codec);
	assert_eq!((A.sample_rate, A.channels), (48000, AChannels));
	let Base = earliest(&Clip, &["v:0", "a:0"]);
	let Nv = check_track(&Clip, v, "v:0", Base, Bytes::Same, 1);
	let N = check_track(&Clip, A, "a:0", Base, Bytes::Same, 1);
	eprintln!("{Name}: {Nv} video pictures ({:?}) and {N} audio packets match ffprobe", std::str::from_utf8(&v.fourcc).unwrap());

}

#[test]
fn mpeg2_ac3_vob() {

	let v = &["-c:v", "mpeg2video", "-pix_fmt", "yuv420p", "-g", "12", "-bf", "2"];
	check_ps("p_mpeg2_ac3.vob", v, &["-c:a", "ac3", "-b:a", "192k"], &["-f", "vob"], true, is_codec("ac3"), 1);

}

#[test]
fn mpeg2_mp2_mpg() {

	let v = &["-c:v", "mpeg2video", "-pix_fmt", "yuv420p", "-g", "12"];
	check_ps("p_mpeg2_mp2.mpg", v, &["-c:a", "mp2", "-b:a", "128k"], &["-f", "mpeg"], true, is_codec("mp2"), 1);

}

#[test]
fn mpeg1_mp2_mpg() {

	let v = &["-c:v", "mpeg1video", "-pix_fmt", "yuv420p", "-g", "12"];
	check_ps("p_mpeg1_mp2.mpg", v, &["-c:a", "mp2", "-b:a", "128k"], &["-f", "mpeg", "-muxrate", "2000000"], false, is_codec("mp2"), 1);

}

#[test]
fn mpeg2_mp2_ts_is_listed() {

	let v = &["-c:v", "mpeg2video", "-pix_fmt", "yuv420p", "-g", "12", "-bf", "2"];
	let A = &["-c:a", "mp2", "-b:a", "128k"];
	check_clip("t_mpeg2_mp2.ts", v, A, TS, Expect { video: Some(("mpg2", (640, 360))), audio: Some((is_codec("mp2"), 48000, 1, Bytes::Same, 1)) });

}

#[cfg(windows)]
mod decode {
	use super::*;

	fn decode(Name: &str, Video: &[&str], Audio: &[&str], Mux: &[&str]) {

		if !have_ffmpeg() {
			eprintln!("skipped: ffmpeg not found");
			return;
		}
		let Clip = make_av(Name, Video, Audio, Mux);
		let Some((N, First)) = ffcompare::compare_decode(&Clip, 100_000) else { return };
		eprintln!("{Name}: {N} frames decoded on the GPU and compared with ffmpeg: {First:?}");
		assert_eq!(N, 90, "{Name}: frame count");
		assert_eq!(First, None, "{Name}");

	}

	#[test]
	fn h264_aac_ts() {
		decode("t_h264_aac.ts", H264, AAC, TS);
	}

	#[test]
	fn h264_ac3_m2ts() {
		decode("t_h264_ac3.m2ts", H264, &["-c:a", "ac3", "-b:a", "192k"], M2TS);
	}

	#[test]
	fn hevc_aac_ts() {
		decode("t_hevc_aac.ts", HEVC, AAC, TS);
	}
}

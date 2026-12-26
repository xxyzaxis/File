mod common;

use std::fs::File;

use common::*;
use rustdecoder::mkv;
use rustdecoder::mp4::{Codec, Kind, Track};

fn compare_track(Clip: &std::path::Path, T: &Track, Stream: &str) {

	let Want = ffprobe_packets(Clip, Stream);
	let Got: Vec<Packet> = T.samples.iter().map(|S| Packet { pts: S.pts, size: S.size, key: S.key }).collect();
	assert_eq!(Got.len(), Want.len(), "{}: packet count", Clip.display());
	for (I, (G, W)) in Got.iter().zip(&Want).enumerate() {
		assert_eq!(G, W, "{}: packet {I}", Clip.display());
	}

}

fn check_nal_lengths(T: &Track, Clip: &std::path::Path, LenSize: usize) {

	let mut F = File::open(Clip).unwrap();
	let mut Buf = Vec::new();
	for I in (0..T.samples.len()).step_by(7) {
		T.read_sample(&mut F, I, &mut Buf).unwrap();
		let mut P = 0usize;
		while P < Buf.len() {
			assert!(P + LenSize <= Buf.len(), "sample {I}: cut length");
			let N = Buf[P..P + LenSize].iter().fold(0usize, |A, &B| A << 8 | B as usize);
			P += LenSize + N;
		}
		assert_eq!(P, Buf.len(), "sample {I}: NAL units do not fill the sample");
	}

}

fn check_clip(Name: &str, Video: &[&str], Audio: &[&str], Mux: &[&str], ACodec: fn(&Codec) -> bool) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_mkv(Name, Video, Audio, Mux);
	let Movie = rustdecoder::container::read(&mut File::open(&Clip).unwrap()).unwrap();
	let V = Movie.tracks.iter().find(|T| T.kind == Kind::Video).expect("video track");
	let A = Movie.tracks.iter().find(|T| T.kind == Kind::Audio).expect("audio track");
	assert!(ACodec(&A.codec), "{Name}: audio codec {:?}", A.codec);
	assert_eq!((V.width, V.height), (640, 360));
	assert_eq!((A.sample_rate, A.channels), (48000, 1));
	compare_track(&Clip, V, "v:0");
	compare_track(&Clip, A, "a:0");
	match &V.codec {
		Codec::H264 { config: Config } => check_nal_lengths(V, &Clip, (Config[4] & 3) as usize + 1),
		Codec::Hevc { config: Config } => check_nal_lengths(V, &Clip, (Config[21] & 3) as usize + 1),
		Codec::Vp9 { .. } => {
			let mut F = File::open(&Clip).unwrap();
			let mut Buf = Vec::new();
			for I in 0..V.samples.len() {
				V.read_sample(&mut F, I, &mut Buf).unwrap();
				assert_eq!(Buf[0] >> 6, 2, "VP9 frame marker, sample {I}");
			}
		}
		C => panic!("{C:?}"),
	}
	assert!((Movie.duration_secs() - 3.0).abs() < 0.1, "duration {}", Movie.duration_secs());
	let Keys = V.samples.iter().filter(|S| S.key).count();
	eprintln!("{Name}: {} video + {} audio packets match ffprobe ({Keys} sync samples, timescale {})", V.samples.len(), A.samples.len(), V.timescale);

}

const H264: &[&str] = &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-x264-params", "log-level=error:keyint=30:bframes=3"];
const HEVC: &[&str] = &["-c:v", "libx265", "-pix_fmt", "yuv420p", "-preset", "ultrafast", "-x265-params", "log-level=error:keyint=30"];
const VP9: &[&str] = &["-c:v", "libvpx-vp9", "-pix_fmt", "yuv420p", "-deadline", "good", "-cpu-used", "5", "-lag-in-frames", "25", "-auto-alt-ref", "1", "-g", "45", "-b:v", "1M"];

fn is_aac(C: &Codec) -> bool {
	matches!(C, Codec::Aac { .. })
}
fn is_pcm(C: &Codec) -> bool {
	matches!(C, Codec::Pcm { bits: 16, float: false, big_endian: false })
}
fn is_opus(C: &Codec) -> bool {
	matches!(C, Codec::Opus { .. })
}
fn is_vorbis(C: &Codec) -> bool {
	matches!(C, Codec::Vorbis { .. })
}

#[test]
fn h264_aac_in_mkv() {
	check_clip("mkv_h264_aac.mkv", H264, &["-c:a", "aac", "-b:a", "96k"], &[], is_aac);
}

#[test]
fn hevc_pcm_in_mkv() {
	check_clip("mkv_hevc_pcm.mkv", HEVC, &["-c:a", "pcm_s16le"], &[], is_pcm);
}

#[test]
fn vp9_opus_in_webm() {
	check_clip("webm_vp9_opus.webm", VP9, &["-c:a", "libopus", "-b:a", "64k"], &[], is_opus);
}

#[test]
fn vp9_vorbis_in_webm() {
	check_clip("webm_vp9_vorbis.webm", VP9, &["-c:a", "libvorbis", "-b:a", "64k"], &[], is_vorbis);
}

#[test]
fn small_clusters_and_reserved_index() {
	check_clip("mkv_h264_clusters.mkv", H264, &["-c:a", "aac"], &["-cluster_size_limit", "30000", "-cluster_time_limit", "300", "-reserve_index_space", "4000"], is_aac);
}

#[test]
fn head_only_reading_stops_after_the_first_clusters() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_mkv("mkv_h264_head.mkv", H264, &["-c:a", "aac"], &["-cluster_size_limit", "30000", "-cluster_time_limit", "300"]);
	let Full = mkv::read(&mut File::open(&Clip).unwrap()).unwrap();
	let Head = mkv::with_head_only(|| mkv::read(&mut File::open(&Clip).unwrap()).unwrap());
	let (Fv, Hv) = (Full.video().unwrap(), Head.video().unwrap());
	assert!(!Hv.samples.is_empty() && Hv.samples.len() < Fv.samples.len(), "{} of {}", Hv.samples.len(), Fv.samples.len());
	for (h, F) in Hv.samples.iter().zip(&Fv.samples) {
		assert_eq!((h.offset, h.size, h.key), (F.offset, F.size, F.key));
	}
	let Again = mkv::read(&mut File::open(&Clip).unwrap()).unwrap();
	assert_eq!(Again.video().unwrap().samples.len(), Fv.samples.len());

}

#[test]
fn a_part_further_in_is_found_through_the_index() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Small = ["-cluster_size_limit", "30000", "-cluster_time_limit", "300"];
	let Clip = make_mkv("mkv_h264_part.mkv", H264, &["-c:a", "aac"], &Small);
	let Full = mkv::read(&mut File::open(&Clip).unwrap()).unwrap();
	let Part = mkv::with_part_at(0.5, || mkv::read(&mut File::open(&Clip).unwrap()).unwrap());
	let (Fv, Pv) = (Full.video().unwrap(), Part.video().unwrap());
	assert!(!Pv.samples.is_empty() && Pv.samples.len() < Fv.samples.len(), "{} of {}", Pv.samples.len(), Fv.samples.len());
	let Key = Pv.samples.iter().find(|S| S.key).expect("a sync sample");
	assert!(Key.pts > 0 && Key.pts <= 1500, "the sync sample before the middle of 3 s, not {}", Key.pts);
	for S in &Pv.samples {
		assert!(Fv.samples.iter().any(|f| (f.offset, f.size, f.pts, f.key) == (S.offset, S.size, S.pts, S.key)));
	}
	let Live = make_mkv("mkv_h264_part_live.mkv", H264, &["-c:a", "aac"], &["-live", "1"]);
	let Part = mkv::with_part_at(0.5, || mkv::read(&mut File::open(&Live).unwrap()).unwrap());
	assert_eq!(Part.video().unwrap().samples[0].pts, mkv::read(&mut File::open(&Live).unwrap()).unwrap().video().unwrap().samples[0].pts);

}

#[test]
fn live_stream_unknown_sizes() {
	check_clip("mkv_h264_live.mkv", H264, &["-c:a", "aac"], &["-live", "1"], is_aac);
}

#[test]
fn live_webm_unknown_sizes() {
	check_clip("webm_vp9_live.webm", VP9, &["-c:a", "libopus"], &["-live", "1", "-cluster_time_limit", "500"], is_opus);
}

#[test]
fn colour_and_default_flag() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make_mkv(
		"mkv_h264_bt2020b.mkv",
		&["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-vf", "setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv"],
		&["-c:a", "aac"],
		&[],
	);
	let M = mkv::read(&mut File::open(Clip).unwrap()).unwrap();
	let V = M.video().unwrap();
	let C = V.colour.expect("Colour element");
	assert_eq!((C.matrix, C.transfer, C.primaries, C.full_range), (9, 16, 9, Some(false)));
	eprintln!("FlagDefault of the video track: {}", V.default);

}

fn vint_size(N: u64) -> Vec<u8> {

	let mut V = vec![0x01];
	V.extend_from_slice(&N.to_be_bytes()[1..]);
	V

}

fn el(Id: &[u8], Payload: &[u8]) -> Vec<u8> {

	let mut V = Id.to_vec();
	V.extend(vint_size(Payload.len() as u64));
	V.extend_from_slice(Payload);
	V

}

fn el_unknown(Id: &[u8]) -> Vec<u8> {

	let mut V = Id.to_vec();
	V.extend_from_slice(&[0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
	V

}

fn uint_el(Id: &[u8], N: u64) -> Vec<u8> {
	el(Id, &N.to_be_bytes())
}

fn block(track: u8, Rel: i16, Flags: u8, Body: &[u8]) -> Vec<u8> {

	let mut B = vec![0x80 | track];
	B.extend_from_slice(&Rel.to_be_bytes());
	B.push(Flags);
	B.extend_from_slice(Body);
	B

}

fn laced_file() -> (Vec<u8>, Vec<(i64, u32)>) {

	let mut F = el(&[0x1A, 0x45, 0xDF, 0xA3], &el(&[0x42, 0x82], b"matroska"));
	F.extend(el_unknown(&[0x18, 0x53, 0x80, 0x67]));
	F.extend(el(&[0x15, 0x49, 0xA9, 0x66], &[uint_el(&[0x2A, 0xD7, 0xB1], 1_000_000), el(&[0x44, 0x89], &10_000f32.to_be_bytes())].concat()));
	let Audio = el(
		&[0xAE],
		&[
			uint_el(&[0xD7], 1),
			uint_el(&[0x83], 2),
			uint_el(&[0x23, 0xE3, 0x83], 10_000_000),
			el(&[0x86], b"A_PCM/INT/LIT"),
			el(&[0xE1], &[el(&[0xB5], &48000f32.to_be_bytes()), uint_el(&[0x9F], 1), uint_el(&[0x62, 0x64], 16)].concat()),
		]
		.concat(),
	);
	let Video = el(
		&[0xAE],
		&[uint_el(&[0xD7], 2), uint_el(&[0x83], 1), el(&[0x86], b"V_VP9"), el(&[0xE0], &[uint_el(&[0xB0], 64), uint_el(&[0xBA], 48)].concat())].concat(),
	);
	F.extend(el(&[0x16, 0x54, 0xAE, 0x6B], &[Audio, Video].concat()));

	let mut Want = Vec::new();
	F.extend(el_unknown(&[0x1F, 0x43, 0xB6, 0x75]));
	F.extend(uint_el(&[0xE7], 1000));
	let mut Body = vec![2u8, 4, 255, 45];
	Body.extend(vec![1u8; 4]);
	Body.extend(vec![2u8; 300]);
	Body.extend(vec![3u8; 6]);
	F.extend(el(&[0xA3], &block(1, 0, 0x80 | 0x02, &Body)));
	Want.extend([(1000, 4), (1010, 300), (1020, 6)]);
	let mut Body = vec![3u8, 0x80 | 10, 0x80 | (63 + 2), 0x80 | (63 - 3)];
	Body.extend(vec![4u8; 10 + 12 + 9 + 20]);
	F.extend(el(&[0xA3], &block(1, 40, 0x80 | 0x06, &Body)));
	Want.extend([(1040, 10), (1050, 12), (1060, 9), (1070, 20)]);
	let mut Body = vec![4u8];
	Body.extend(vec![5u8; 40]);
	F.extend(el(&[0xA3], &block(1, 80, 0x80 | 0x04, &Body)));
	Want.extend([(1080, 8), (1090, 8), (1100, 8), (1110, 8), (1120, 8)]);
	F.extend(el(&[0xA3], &block(2, 0, 0x80, &[0x82; 33])));
	F.extend(el(&[0xA0], &[el(&[0xA1], &block(2, 33, 0, &[0x82; 21])), uint_el(&[0x9B], 33), el(&[0xFB], &[0xDF])].concat()));
	F.extend(el(&[0xA0], &el(&[0xA1], &block(2, 66, 0, &[0x82; 17]))));

	let mut C = uint_el(&[0xE7], 2000);
	C.extend(el(&[0xA3], &block(1, 0, 0x80, &[7u8; 480])));
	Want.push((2000, 480));
	C.extend(el(&[0xEC], &[0; 5]));
	C.extend(el(&[0xA3], &block(1, 10, 0x80, &[7u8; 480])));
	Want.push((2010, 480));
	F.extend(el(&[0x1F, 0x43, 0xB6, 0x75], &C));
	(F, Want)

}

#[test]
fn lacing_block_groups_and_unknown_sizes() {

	let (Bytes, Want) = laced_file();
	let M = mkv::read(&mut std::io::Cursor::new(&Bytes)).unwrap();
	assert_eq!(M.timescale, 1000);
	assert_eq!(M.duration, 10_000);
	let A = M.audio().unwrap();
	assert!(matches!(A.codec, Codec::Pcm { bits: 16, float: false, big_endian: false }));
	assert_eq!((A.sample_rate, A.channels), (48000, 1));
	let Got: Vec<(i64, u32)> = A.samples.iter().map(|S| (S.pts, S.size)).collect();
	assert_eq!(Got, Want);
	for (I, S) in A.samples.iter().enumerate() {
		let Body = &Bytes[S.offset as usize..S.offset as usize + S.size as usize];
		let Expect = match Want[I].0 {
			1000..=1009 => 1,
			1010..=1019 => 2,
			1020..=1039 => 3,
			1040..=1079 => 4,
			1080..=1199 => 5,
			_ => 7,
		};
		assert!(Body.iter().all(|&b| b == Expect), "frame {I} points at the wrong bytes");
	}
	let V = M.video().unwrap();
	assert!(matches!(V.codec, Codec::Vp9 { .. }));
	assert_eq!((V.width, V.height), (64, 48));
	let Got: Vec<(i64, u32, bool)> = V.samples.iter().map(|S| (S.pts, S.size, S.key)).collect();
	assert_eq!(Got, vec![(1000, 33, true), (1033, 21, false), (1066, 17, true)]);
	if have_ffmpeg() {
		let P = temp_dir().join("handbuilt_lacing.mkv");
		std::fs::write(&P, &Bytes).unwrap();
		let Ff = ffprobe_packets(&P, "a:0");
		let Ours: Vec<(i64, u32)> = Ff.iter().map(|P| (P.pts, P.size)).collect();
		let _ = std::fs::remove_file(&P);
		assert_eq!(Ours, Want, "ffprobe reads the hand-built file the same way");
	}

}

#[test]
fn cut_file_keeps_what_was_read() {

	let (Bytes, Want) = laced_file();
	let M = mkv::read(&mut std::io::Cursor::new(&Bytes[..Bytes.len() - 100])).unwrap();
	assert_eq!(M.audio().unwrap().samples.len(), Want.len() - 1);

}

#[test]
fn not_matroska_is_an_error() {

	assert!(mkv::read(&mut std::io::Cursor::new(b"RIFF....WEBP".to_vec())).is_err());
	assert!(mkv::read(&mut std::io::Cursor::new(Vec::new())).is_err());

}

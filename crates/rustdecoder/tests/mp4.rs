use std::fs::File;
use std::path::Path;

use rustdecoder::mp4::{self, Codec, Kind};

fn open(Name: &str) -> mp4::Movie {

	let P = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(Name);
	mp4::read(&mut File::open(P).unwrap()).unwrap()

}

const H264: &[(i64, i64, u32, u64, bool)] = &[
	(0, -1024, 1593, 2155, true),
	(1536, -512, 59, 3748, false),
	(512, 0, 13, 3949, false),
	(1024, 512, 13, 4178, false),
	(3072, 1024, 36, 4313, false),
	(2048, 1536, 13, 4490, false),
	(2560, 2048, 14, 4665, false),
	(4608, 2560, 46, 4841, false),
	(3584, 3072, 13, 5050, false),
	(4096, 3584, 13, 5238, false),
	(5120, 4096, 970, 5344, true),
	(6656, 4608, 25, 6486, false),
	(5632, 5120, 12, 6677, false),
	(6144, 5632, 13, 6859, false),
	(8192, 6144, 46, 7042, false),
	(7168, 6656, 14, 7253, false),
	(7680, 7168, 18, 7451, false),
	(9728, 7680, 69, 7639, false),
	(8704, 8192, 15, 7791, false),
	(9216, 8704, 16, 7996, false),
	(10240, 9216, 949, 8176, true),
	(11776, 9728, 53, 9281, false),
	(10752, 10240, 14, 9507, false),
	(11264, 10752, 15, 9704, false),
	(12288, 11264, 18, 9896, false),
];

#[test]
fn h264_with_b_frames_and_aac() {

	let M = open("h264_aac.mp4");
	let V = M.video().unwrap();
	assert_eq!(V.kind, Kind::Video);
	assert_eq!(&V.fourcc, b"avc1");
	assert!(matches!(&V.codec, Codec::H264 { config } if config[0] == 1));
	assert_eq!((V.width, V.height, V.timescale, V.rotation), (64, 48, 12800, 0));
	assert_eq!(V.samples.len(), H264.len());
	for (S, &(Pts, Dts, Size, Offset, Key)) in V.samples.iter().zip(H264) {
		assert_eq!((S.pts, S.dts, S.size, S.offset, S.key), (Pts, Dts, Size, Offset, Key));
	}
	assert!((V.frame_rate() - 25.0).abs() < 1e-9);

	let A = M.audio().unwrap();
	assert_eq!(&A.fourcc, b"mp4a");
	assert!(matches!(&A.codec, Codec::Aac { config } if config[..2] == [0x11, 0x88]));
	assert_eq!((A.channels, A.sample_rate, A.timescale), (1, 48000, 48000));
	assert_eq!(A.samples.len(), 48);
	assert_eq!(A.samples.iter().map(|S| S.size as u64).sum::<u64>(), 4126);
	assert_eq!((A.samples[0].pts, A.samples[0].size, A.samples[0].offset), (-1024, 142, 3807));
	assert_eq!((A.samples[1].pts, A.samples[1].size, A.samples[1].offset), (0, 159, 3962));
	assert!((M.duration_secs() - 1.0).abs() < 0.05);

}

#[test]
fn hevc_10_bit_rotated_mov() {

	let M = open("hevc10_rot.mov");
	let V = M.video().unwrap();
	assert_eq!(&V.fourcc, b"hvc1");
	assert!(matches!(&V.codec, Codec::Hevc { config } if config[0] == 1));
	assert_eq!((V.width, V.height, V.timescale), (64, 48, 30000));
	assert_eq!(V.rotation, 270);
	let Pts: Vec<i64> = V.samples.iter().map(|S| S.pts).collect();
	assert_eq!(Pts, [0, 3003, 2002, 1001, 5005, 4004, 8008, 7007, 6006, 10010, 9009, 14014, 12012, 11011, 13013]);
	assert_eq!(V.samples[0].dts, -2002);
	assert_eq!((V.samples[0].size, V.samples[0].offset), (719, 36));
	assert_eq!(V.samples.iter().filter(|S| S.key).count(), 2);
	assert!(V.samples[6].key);
	assert!((V.frame_rate() - 30000.0 / 1001.0).abs() < 1e-6);

}

#[test]
fn samples_read_back() {

	let P = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/hevc10.mp4");
	let mut F = File::open(&P).unwrap();
	let M = mp4::read(&mut F).unwrap();
	let V = M.video().unwrap();
	let mut Buf = Vec::new();
	V.read_sample(&mut F, 0, &mut Buf).unwrap();
	assert_eq!(Buf.len(), V.samples[0].size as usize);
	let N = u32::from_be_bytes(Buf[..4].try_into().unwrap()) as usize;
	assert!(N + 4 <= Buf.len());

}

#[test]
fn not_an_mp4() {

	let mut C = std::io::Cursor::new(b"this is plain text, not a movie".to_vec());
	assert!(mp4::read(&mut C).is_err());
	let mut C = std::io::Cursor::new(Vec::new());
	assert!(mp4::read(&mut C).is_err());

}

#[test]
#[ignore]
fn camera_file() {

	let Some(P) = std::env::var_os("RUSTDECODER_SAMPLE") else { return };
	let T = std::time::Instant::now();
	let M = mp4::read(&mut File::open(&P).unwrap()).unwrap();
	let El = T.elapsed();
	for T in &M.tracks {
		let Codec = match &T.codec {
			Codec::H264 { .. } => "h264".to_string(),
			Codec::Hevc { .. } => "hevc".to_string(),
			Codec::Aac { .. } => "aac".to_string(),
			Codec::Pcm { bits: Bits, float: Float, big_endian: BigEndian } => format!("pcm {Bits}{} {}", if *Float { "f" } else { "" }, if *BigEndian { "be" } else { "le" }),
			Codec::Vp9 { .. } => "vp9".to_string(),
			Codec::Av1 { .. } => "av1".to_string(),
			Codec::Opus { .. } => "opus".to_string(),
			Codec::Vorbis { .. } => "vorbis".to_string(),
			Codec::Flac { .. } => "flac".to_string(),
			Codec::Mp3 => "mp3".to_string(),
			Codec::Ac3 { .. } => "ac3".to_string(),
			Codec::Eac3 { .. } => "eac3".to_string(),
			Codec::Other => "other".to_string(),
		};
		eprintln!(
			"track {} {:?} {} {Codec} {}x{} rot {} {} ch {} Hz, {} samples ({} key), {:.3} fps",
			T.id,
			T.kind,
			String::from_utf8_lossy(&T.fourcc),
			T.width,
			T.height,
			T.rotation,
			T.channels,
			T.sample_rate,
			T.samples.len(),
			T.samples.iter().filter(|s| s.key).count(),
			T.frame_rate()
		);
	}
	for T in &M.tracks {
		eprintln!("track {} bytes {}", T.id, T.samples.iter().map(|s| s.size as u64).sum::<u64>());
	}
	eprintln!("read in {El:?}, {:.3} s", M.duration_secs());

}

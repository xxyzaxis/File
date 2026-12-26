mod common;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

use common::{have_ffmpeg, temp_dir};
use rustdecoder::mp4::{Codec, Kind, Movie};
use rustdecoder::mxf::{self, OperationalPattern, Wrapping};

static LOCK: Mutex<()> = Mutex::new(());

struct Spec {
	name: &'static str,
	size: (u32, u32),
	frames: u32,
	video: &'static [&'static str],
	audio: Option<(&'static [&'static str], u32)>,
	format: &'static str,
}

fn make(S: &Spec) -> PathBuf {

	let _g = LOCK.lock().unwrap_or_else(|E| E.into_inner());
	let Out = temp_dir().join(format!("mxf_{}.mxf", S.name));
	if Out.exists() {
		return Out;
	}
	let Tmp = Out.with_extension("part.mxf");
	let Tmp = Tmp.with_file_name(format!("{}{:?}-{}", std::process::id(), std::thread::current().id(), Tmp.file_name().unwrap().to_string_lossy()));
	let mut C = Command::new("ffmpeg");
	C.args(["-y", "-v", "error", "-f", "lavfi", "-i"]).arg(format!("testsrc2=size={}x{}:rate=25", S.size.0, S.size.1));
	if let Some((_, Ch)) = S.audio {
		C.args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"]);
		C.args(["-ac", &Ch.to_string()]);
	}
	C.args(["-t", &format!("{:.3}", S.frames as f64 / 25.0)]).args(S.video);
	if let Some((A, _)) = S.audio {
		C.args(A);
	}
	let Status = C.args(["-f", S.format]).arg(&Tmp).status().expect("ffmpeg");
	assert!(Status.success(), "ffmpeg could not make {}", S.name);
	if std::fs::rename(&Tmp, &Out).is_err() {
		let _ = std::fs::remove_file(&Tmp);
		assert!(Out.exists(), "could not put {} in place", Out.display());
	}
	Out

}

const DNXHD_120: &[&str] = &["-c:v", "dnxhd", "-b:v", "120M", "-pix_fmt", "yuv422p"];
const DNXHD_90: &[&str] = &["-c:v", "dnxhd", "-b:v", "90M", "-pix_fmt", "yuv422p"];
const DNXHR_HQ: &[&str] = &["-c:v", "dnxhd", "-profile:v", "dnxhr_hq", "-pix_fmt", "yuv422p"];
const PRORES_HQ: &[&str] = &["-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le"];
const X264_LONG: &[&str] = &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "12", "-bf", "2", "-x264-params", "scenecut=0"];
const X264_INTRA: &[&str] = &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-g", "1"];
const MPEG2: &[&str] = &["-c:v", "mpeg2video", "-pix_fmt", "yuv420p", "-g", "6", "-bf", "2"];
const D10: &[&str] = &[
	"-c:v", "mpeg2video", "-pix_fmt", "yuv422p", "-b:v", "50M", "-minrate", "50M", "-maxrate", "50M", "-bufsize", "2000k", "-rc_init_occupancy", "2000k", "-dc", "10",
	"-flags", "+ildct+low_delay", "-top", "1", "-g", "1", "-non_linear_quant", "1", "-intra_vlc", "1", "-qmax", "3", "-qmin", "1", "-ps", "1",
];
const PCM24: &[&str] = &["-c:a", "pcm_s24le", "-ar", "48000"];
const PCM16: &[&str] = &["-c:a", "pcm_s16le", "-ar", "48000"];

fn specs() -> Vec<Spec> {
	vec![
		Spec { name: "dnxhd1080_op1a", size: (1920, 1080), frames: 10, video: DNXHD_120, audio: Some((PCM24, 2)), format: "mxf" },
		Spec { name: "dnxhd720_atom", size: (1280, 720), frames: 10, video: DNXHD_90, audio: None, format: "mxf_opatom" },
		Spec { name: "dnxhr_hq_op1a", size: (640, 360), frames: 25, video: DNXHR_HQ, audio: Some((PCM16, 6)), format: "mxf" },
		Spec { name: "dnxhr_hq_atom", size: (640, 360), frames: 25, video: DNXHR_HQ, audio: None, format: "mxf_opatom" },
		Spec { name: "prores_op1a", size: (1280, 720), frames: 10, video: PRORES_HQ, audio: Some((PCM24, 2)), format: "mxf" },
		Spec { name: "h264_long_gop", size: (640, 360), frames: 50, video: X264_LONG, audio: Some((PCM24, 2)), format: "mxf" },
		Spec { name: "h264_intra", size: (640, 360), frames: 20, video: X264_INTRA, audio: None, format: "mxf" },
		Spec { name: "mpeg2_op1a", size: (640, 360), frames: 25, video: MPEG2, audio: Some((PCM16, 2)), format: "mxf" },
		Spec { name: "d10", size: (720, 608), frames: 10, video: D10, audio: Some((PCM24, 4)), format: "mxf_d10" },
	]
}

#[derive(Debug)]
struct Pk {
	stream: usize,
	pts: f64,
	dts: f64,
	size: usize,
	key: bool,
	crc: u32,
}

fn probe(path: &Path) -> Vec<Pk> {

	let O = Command::new("ffprobe")
		.args(["-v", "error", "-show_entries", "packet=stream_index,pts_time,dts_time,size,flags,data_hash", "-show_data_hash", "crc32", "-of", "csv=p=0"])
		.arg(path)
		.output()
		.expect("ffprobe");
	assert!(O.status.success());
	String::from_utf8_lossy(&O.stdout)
		.lines()
		.map(|L| {
			let F: Vec<&str> = L.split(',').collect();
			Pk {
				stream: F[0].parse().unwrap(),
				pts: F[1].parse().unwrap_or(f64::NAN),
				dts: F[2].parse().unwrap_or(f64::NAN),
				size: F[3].parse().unwrap(),
				key: F[4].starts_with('K'),
				crc: u32::from_str_radix(F[5].trim_start_matches("CRC32:"), 16).unwrap(),
			}
		})
		.collect()

}

fn movie(path: &Path) -> Movie {
	rustdecoder::container::read(&mut File::open(path).unwrap()).unwrap()
}

fn compare_packets(path: &Path) -> usize {

	let Mxf = mxf::parse(&mut File::open(path).unwrap()).unwrap();
	let Pk = probe(path);
	let mut F = File::open(path).unwrap();
	let mut Total = 0;
	for (Si, Tr) in Mxf.movie.tracks.iter().enumerate() {
		let Theirs: Vec<&Pk> = Pk.iter().filter(|P| P.stream == Si).collect();
		assert_eq!(Tr.samples.len(), Theirs.len(), "stream {Si}: packet count");
		let mut Buf = Vec::new();
		for (I, (S, T)) in Tr.samples.iter().zip(&Theirs).enumerate() {
			let What = format!("stream {Si} packet {I}");
			let Raw = matches!(Tr.codec, Codec::H264 { .. } | Codec::Hevc { .. });
			if Raw {
				F.seek(SeekFrom::Start(S.offset)).unwrap();
				Buf.resize(S.size as usize, 0);
				F.read_exact(&mut Buf).unwrap();
			} else {
				Tr.read_sample(&mut F, I, &mut Buf).unwrap();
			}
			assert_eq!(Buf.len(), T.size, "{What}: size");
			assert_eq!(crc32fast::hash(&Buf), T.crc, "{What}: bytes");
			assert_eq!(S.key, T.key, "{What}: key frame");
			if T.pts.is_finite() {
				assert!((Tr.seconds(S.pts) - T.pts).abs() < 1e-5, "{What}: pts {} against {}", Tr.seconds(S.pts), T.pts);
			}
			if T.dts.is_finite() {
				assert!((Tr.seconds(S.dts) - T.dts).abs() < 1e-5, "{What}: dts {} against {}", Tr.seconds(S.dts), T.dts);
			}
			Total += 1;
		}
	}
	Total

}

#[test]
fn sample_tables_match_ffprobe() {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	println!("| clip | pattern | wrapping | tracks | codec | packets compared (count, size, bytes, key, times) |");
	for S in specs() {
		let path = make(&S);
		let M = mxf::parse(&mut File::open(&path).unwrap()).unwrap();
		let N = compare_packets(&path);
		let Desc: Vec<String> = M.tracks.iter().zip(&M.movie.tracks).map(|(T, Tr)| format!("{:?} {:?} {}", T.kind, T.codec.map_or("PCM".to_string(), |c| format!("{c:?}")), String::from_utf8_lossy(&Tr.fourcc))).collect();
		println!("| {} | {:?} | {:?} | {} | {} | {N} |", S.name, M.pattern, M.tracks[0].wrapping, M.tracks.len(), Desc.join("; "));
		match S.format {
			"mxf_opatom" => {
				assert_eq!(M.pattern, OperationalPattern::Atom);
				assert_eq!(M.tracks[0].wrapping, Wrapping::Clip);
			}
			_ => {
				assert!(M.pattern.is_op1a(), "{:?}", M.pattern);
				assert_eq!(M.tracks[0].wrapping, Wrapping::Frame);
			}
		}
		assert_eq!(M.movie.video().unwrap().samples.len(), S.frames as usize, "{}", S.name);
		if let Some((_, Ch)) = S.audio {
			let A = M.movie.audio().unwrap();
			assert_eq!(A.channels as u32, Ch, "{}: audio channels", S.name);
			assert_eq!(A.sample_rate, 48000);
		}
	}

}

#[test]
fn track_properties() {

	if !have_ffmpeg() {
		return;
	}
	let All = specs();
	let Find = |N: &str| make(All.iter().find(|S| S.name == N).unwrap());
	let M = movie(&Find("dnxhd1080_op1a"));
	let V = M.video().unwrap();
	assert_eq!((V.width, V.height, V.timescale), (1920, 1080, 25));
	assert_eq!(&V.fourcc, b"AVdn");
	assert!(rustdecoder::dnx::is_dnx_fourcc(&V.fourcc));
	assert!((V.frame_rate() - 25.0).abs() < 1e-9);
	let A = M.audio().unwrap();
	assert!(matches!(A.codec, Codec::Pcm { bits: 24, float: false, big_endian: false }), "{:?}", A.codec);
	let M = movie(&Find("dnxhr_hq_op1a"));
	assert_eq!(&M.video().unwrap().fourcc, b"AVdh");
	assert!(matches!(M.audio().unwrap().codec, Codec::Pcm { bits: 16, .. }));
	assert_eq!(M.audio().unwrap().channels, 6);
	let M = movie(&Find("prores_op1a"));
	assert!(rustdecoder::prores::is_prores_fourcc(&M.video().unwrap().fourcc));
	assert_eq!(&M.video().unwrap().fourcc, b"apch");
	let M = movie(&Find("h264_long_gop"));
	let V = M.video().unwrap();
	let Codec::H264 { config: Config } = &V.codec else { panic!("{:?}", V.codec) };
	let Cfg = rustdecoder::nal::avcc(Config).unwrap();
	assert_eq!((Cfg.len_size, Cfg.units.len()), (4, 2));
	assert_eq!(V.samples.iter().filter(|S| S.key).count(), 5, "an IDR every 12 frames of 50");
	let M = movie(&Find("mpeg2_op1a"));
	let V = M.video().unwrap();
	assert_eq!((V.width, V.height, &V.fourcc), (640, 360, b"mpg2"));
	assert_eq!(V.codec, Codec::Other);
	let M = movie(&Find("d10"));
	let A = M.audio().unwrap();
	assert!(matches!(A.codec, Codec::Pcm { bits: 24, float: false, big_endian: false }));
	assert_eq!(A.fourcc, rustdecoder::mp4::AES3);
	let mut F = File::open(Find("d10")).unwrap();
	let mut Buf = Vec::new();
	A.read_sample(&mut F, 0, &mut Buf).unwrap();
	assert_eq!(Buf.len(), 1920 * 4 * 3);
	assert_eq!(M.video().unwrap().height, 576);

}

fn reference(path: &Path, Fmt: &str) -> Vec<u8> {

	let O = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(path).args(["-map", "0:v:0", "-f", "rawvideo", "-pix_fmt", Fmt, "-"]).stderr(Stdio::inherit()).output().expect("ffmpeg");
	assert!(O.status.success());
	O.stdout

}

use rustdecoder::prores::Picture;

fn picture_error(P: &Picture, Theirs: &[u8], Wide: bool) -> i32 {

	let (W, h) = (P.width as usize, P.height as usize);
	let (Cw, Ch) = {
		let (A, B) = P.chroma_size();
		(A as usize, B as usize)
	};
	let Bps = if Wide { 2 } else { 1 };
	let mut Worst = 0;
	let mut At = 0;
	for (Plane, Stride, Pw, Ph) in [(&P.y, P.stride_y, W, h), (&P.u, P.stride_c, Cw, Ch), (&P.v, P.stride_c, Cw, Ch)] {
		for Y in 0..Ph {
			for X in 0..Pw {
				let I = At + (Y * Pw + X) * Bps;
				let T = if Wide { u16::from_le_bytes([Theirs[I], Theirs[I + 1]]) as i32 } else { Theirs[I] as i32 };
				Worst = Worst.max((Plane[Y * Stride + X] as i32 - T).abs());
			}
		}
		At += Pw * Ph * Bps;
	}
	Worst

}

fn decode_dnx(path: &Path) -> Vec<Picture> {

	let mut F = File::open(path).unwrap();
	let M = rustdecoder::container::read(&mut F).unwrap();
	let T = M.video().unwrap();
	let Dec = rustdecoder::dnx::DnxDecoder::new(2);
	let mut Buf = Vec::new();
	(0..T.samples.len())
		.map(|I| {
			T.read_sample(&mut F, I, &mut Buf).unwrap();
			let mut P = Picture::default();
			Dec.decode(&Buf, &mut P).unwrap();
			P
		})
		.collect()

}

#[test]
fn dnx_in_mxf_decodes_like_ffmpeg() {

	if !have_ffmpeg() {
		return;
	}
	println!("| clip | frames | size | worst sample error |");
	for S in specs().iter().filter(|S| S.name.starts_with("dnx")) {
		let path = make(S);
		let Pics = decode_dnx(&path);
		let Theirs = reference(&path, "yuv422p");
		let (W, h) = (Pics[0].width as usize, Pics[0].height as usize);
		let Fb = W * h * 2;
		assert_eq!(Theirs.len(), Fb * Pics.len(), "{}: frame count", S.name);
		let Worst = Pics.iter().enumerate().map(|(I, P)| picture_error(P, &Theirs[I * Fb..][..Fb], false)).max().unwrap();
		let Mov = temp_dir().join(format!("mxf_{}_remux.mov", S.name));
		let St = Command::new("ffmpeg").args(["-y", "-v", "error", "-i"]).arg(&path).args(["-map", "0:v:0", "-c", "copy", "-f", "mov"]).arg(&Mov).status().unwrap();
		assert!(St.success());
		let FromMov = decode_dnx(&Mov);
		assert_eq!(FromMov.len(), Pics.len());
		assert!(Pics.iter().zip(&FromMov).all(|(a, b)| a.y == b.y && a.u == b.u && a.v == b.v), "{}: MXF and MOV pictures differ", S.name);
		println!("| {} | {} | {W}x{h} | {Worst} |", S.name, Pics.len());
		assert!(Worst <= 2, "{}: error {Worst}", S.name);
		assert!(Worst <= 1 || S.name == "dnxhd720_atom", "{}: error {Worst}", S.name);
	}

}

#[test]
fn prores_in_mxf_decodes_like_ffmpeg() {

	if !have_ffmpeg() {
		return;
	}
	let S = specs().into_iter().find(|S| S.name == "prores_op1a").unwrap();
	let path = make(&S);
	let mut F = File::open(&path).unwrap();
	let M = rustdecoder::container::read(&mut F).unwrap();
	let T = M.video().unwrap();
	let Bits = rustdecoder::prores::bits_for_fourcc(&T.fourcc);
	let Dec = rustdecoder::prores::ProResDecoder::new(2);
	let Theirs = reference(&path, "yuv422p10le");
	let mut Buf = Vec::new();
	let mut Worst = 0;
	for I in 0..T.samples.len() {
		T.read_sample(&mut F, I, &mut Buf).unwrap();
		let mut P = Picture::default();
		Dec.decode(&Buf, Bits, &mut P).unwrap();
		let Fb = P.width as usize * P.height as usize * 4;
		Worst = Worst.max(picture_error(&P, &Theirs[I * Fb..][..Fb], true));
	}
	println!("ProRes HQ in OP1a: {} frames, worst sample error {Worst}", T.samples.len());
	assert!(Worst <= 1);

}

#[cfg(windows)]
mod gpu {
	use super::*;
	use rustdecoder::VideoDecoder;

	fn h264_matches(Name: &str) {

		if !have_ffmpeg() {
			return;
		}
		let S = specs().into_iter().find(|S| S.name == Name).unwrap();
		let path = make(&S);
		let mut Dec = match VideoDecoder::open(&path) {
			Ok(D) => D,
			Err(rustdecoder::Error::Gpu(M)) => return eprintln!("skipped: {M}"),
			Err(E) => panic!("open: {E}"),
		};
		let (W, h) = (Dec.info().width as usize, Dec.info().height as usize);
		let Raw = temp_dir().join(format!("mxf_{Name}.h264"));
		let St = Command::new("ffmpeg").args(["-y", "-v", "error", "-i"]).arg(&path).args(["-map", "0:v:0", "-c", "copy", "-f", "h264"]).arg(&Raw).status().unwrap();
		assert!(St.success());
		let O = Command::new("ffmpeg").args(["-v", "error", "-f", "h264", "-i"]).arg(&Raw).args(["-fps_mode", "passthrough", "-f", "rawvideo", "-pix_fmt", "nv12", "-"]).output().unwrap();
		assert!(O.status.success());
		let Theirs = O.stdout;
		let Fb = W * h * 3 / 2;
		let mut N = 0;
		while let Some(F) = Dec.next_frame().unwrap() {
			let Planes = Dec.read_back(&F).unwrap();
			let R = &Theirs[N * Fb..][..Fb];
			assert!(Planes.y.iter().zip(&R[..W * h]).all(|(a, b)| *a == *b as u16), "{Name}: frame {N} luma differs");
			assert!(Planes.uv.iter().zip(&R[W * h..]).all(|(a, b)| *a == *b as u16), "{Name}: frame {N} chroma differs");
			N += 1;
		}
		println!("{Name}: {N} frames in display order, bit-exact with ffmpeg");
		assert_eq!(N, S.frames as usize);
		assert_eq!(Theirs.len(), Fb * N);

	}

	#[test]
	fn h264_long_gop_in_mxf_is_bit_exact() {
		h264_matches("h264_long_gop");
	}

	#[test]
	fn h264_intra_in_mxf_is_bit_exact() {
		h264_matches("h264_intra");
	}
}

#[test]
fn run_in_is_skipped() {

	if !have_ffmpeg() {
		return;
	}
	let S = specs().into_iter().find(|S| S.name == "dnxhr_hq_op1a").unwrap();
	let path = make(&S);
	let mut Bytes = std::fs::read(&path).unwrap();
	let Plain = movie(&path);
	let RunIn: Vec<u8> = (0..1000u32).map(|I| (I * 7 + 3) as u8).collect();
	Bytes.splice(0..0, RunIn.iter().copied());
	let Out = temp_dir().join("mxf_run_in.mxf");
	std::fs::write(&Out, &Bytes).unwrap();
	let M = mxf::parse(&mut File::open(&Out).unwrap()).unwrap();
	assert_eq!(M.run_in, 1000);
	let (A, B) = (Plain.video().unwrap(), M.movie.video().unwrap());
	assert_eq!(A.samples.len(), B.samples.len());
	assert!(A.samples.iter().zip(&B.samples).all(|(x, y)| y.offset == x.offset + 1000 && x.size == y.size));
	assert_eq!(movie(&Out).video().unwrap().samples.len(), A.samples.len());

}

#[test]
fn a_file_cut_before_its_footer_keeps_its_frames() {

	if !have_ffmpeg() {
		return;
	}
	for Name in ["dnxhd1080_op1a", "h264_long_gop"] {
		let S = specs().into_iter().find(|S| S.name == Name).unwrap();
		let path = make(&S);
		let Full = mxf::parse(&mut File::open(&path).unwrap()).unwrap();
		let Footer = Full.partitions.iter().find(|P| P.kind == mxf::PartitionKind::Footer).unwrap().pos;
		let V = Full.movie.video().unwrap();
		let Cut = V.samples[6].offset + V.samples[6].size as u64 / 2;
		assert!(Cut < Footer);
		let mut Bytes = vec![0u8; Cut as usize];
		File::open(&path).unwrap().read_exact(&mut Bytes).unwrap();
		let Out = temp_dir().join(format!("mxf_cut_{Name}.mxf"));
		std::fs::write(&Out, &Bytes).unwrap();
		let M = mxf::parse(&mut File::open(&Out).unwrap()).unwrap();
		let Cv = M.movie.video().unwrap();
		println!("{Name}: cut at {Cut} of {}: {} frames kept (of {}), incomplete {}", Full.movie.video().unwrap().samples.len(), Cv.samples.len(), V.samples.len(), M.incomplete);
		assert_eq!(Cv.samples.len(), 6);
		assert!(Cv.samples.iter().zip(&V.samples).all(|(a, b)| a.offset == b.offset && a.size == b.size));
		assert!(M.incomplete);
		assert!(Cv.samples.iter().zip(&V.samples).all(|(a, b)| a.key == b.key), "{Name}: key frames without an index");
		if let (Some(Fa), Some(Ca)) = (Full.movie.audio(), M.movie.audio()) {
			assert!(Ca.samples.len() >= 5 && Ca.samples.len() <= Fa.samples.len());
		}
	}

}

#[test]
fn damaged_files_do_not_panic() {

	if !have_ffmpeg() {
		return;
	}
	for Name in ["dnxhr_hq_op1a", "h264_long_gop", "d10"] {
		let S = specs().into_iter().find(|S| S.name == Name).unwrap();
		let Bytes = std::fs::read(make(&S)).unwrap();
		let Out = temp_dir().join("mxf_damaged.mxf");
		let (mut IsOk, mut Failure) = (0, 0);
		for Cut in (0..Bytes.len().min(40_000)).step_by(331).chain((40_000..Bytes.len()).step_by(Bytes.len() / 40)) {
			std::fs::write(&Out, &Bytes[..Cut]).unwrap();
			match mxf::parse(&mut File::open(&Out).unwrap()) {
				Ok(_) => IsOk += 1,
				Err(_) => Failure += 1,
			}
		}
		for At in (0..9000).step_by(29) {
			let mut B = Bytes[..Bytes.len().min(100_000)].to_vec();
			B[At] ^= 0xff;
			std::fs::write(&Out, &B).unwrap();
			match mxf::parse(&mut File::open(&Out).unwrap()) {
				Ok(_) => IsOk += 1,
				Err(_) => Failure += 1,
			}
		}
		println!("{Name}: {IsOk} damaged files read, {Failure} refused, no panic");
	}

}

#[test]
fn pcm_audio_decodes_and_matches_ffmpeg() {

	if !have_ffmpeg() {
		return;
	}
	for Name in ["dnxhd1080_op1a", "dnxhr_hq_op1a", "d10"] {
		let S = specs().into_iter().find(|S| S.name == Name).unwrap();
		let path = make(&S);
		let mut Dec = rustdecoder::audio::AudioDecoder::open(&path).unwrap().expect("audio track");
		let Ch = Dec.info().channels as usize;
		let (First, Ours) = Dec.decode_all().unwrap();
		assert_eq!(First, 0.0);
		let O = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&path).args(["-map", "0:a:0", "-f", "f32le", "-"]).output().unwrap();
		assert!(O.status.success());
		let Theirs: Vec<f32> = O.stdout.chunks_exact(4).map(|B| f32::from_le_bytes(B.try_into().unwrap())).collect();
		assert_eq!(Ours.len(), Theirs.len(), "{Name}: {Ch} channels, sample count");
		let Worst = Ours.iter().zip(&Theirs).map(|(A, B)| (A - B).abs()).fold(0.0f32, f32::max);
		println!("{Name}: {Ch} channels, {} frames, worst difference from ffmpeg {Worst:e}", Ours.len() / Ch);
		assert!(Worst < 1e-6, "{Name}: {Worst}");
	}

}

#[cfg(windows)]
mod playback {
	use super::*;
	use std::sync::Arc;
	use std::time::Duration;

	use rustdecoder::audio_out::AudioSink;
	use rustdecoder::player::{FakeTime, TimeSource};
	use rustdecoder::playback::Playback;

	#[derive(Default)]
	struct St {
		rate: u32,
		channels: usize,
		pushes: Vec<(f64, usize)>,
		pushed: f64,
		base: Option<f64>,
		running: bool,
		played: f64,
		since: f64,
	}

	struct FakeSink {
		time: Arc<FakeTime>,
		st: Mutex<St>,
	}

	impl FakeSink {
		fn played(&self, S: &St) -> f64 {
			if S.running { S.played + (self.time.now() - S.since) } else { S.played }
		}
	}

	impl AudioSink for FakeSink {
		fn set_input(&self, Rate: u32, Channels: usize) {

			let mut S = self.st.lock().unwrap();
			S.rate = Rate;
			S.channels = Channels;

		}
		fn push(&self, Pts: f64, Pcm: &[f32]) {

			let mut S = self.st.lock().unwrap();
			let Frames = Pcm.len() / S.channels;
			S.base.get_or_insert(Pts);
			S.pushed += Frames as f64 / S.rate as f64;
			S.pushes.push((Pts, Frames));

		}
		fn end_of_data(&self) {}
		fn buffered(&self) -> f64 {

			let S = self.st.lock().unwrap();
			(S.pushed - self.played(&S)).max(0.0)

		}
		fn flush(&self) {

			let mut S = self.st.lock().unwrap();
			S.pushes.clear();
			S.pushed = 0.0;
			S.played = 0.0;
			S.running = false;
			S.base = None;

		}
		fn play(&self) {

			let mut S = self.st.lock().unwrap();
			if !S.running {
				S.since = self.time.now();
				S.running = true;
			}

		}
		fn pause(&self) {

			let mut S = self.st.lock().unwrap();
			if S.running {
				S.played += self.time.now() - S.since;
				S.running = false;
			}

		}
		fn position(&self) -> Option<f64> {

			let S = self.st.lock().unwrap();
			S.base.map(|B| B + self.played(&S))

		}
		fn time_source(&self) -> Arc<dyn TimeSource> {
			self.time.clone()
		}
	}

	#[test]
	fn dnxhr_with_pcm_plays_in_sync() {

		if !have_ffmpeg() {
			return;
		}
		let S = specs().into_iter().find(|S| S.name == "dnxhr_hq_op1a").unwrap();
		let path = make(&S);
		let Time = Arc::new(FakeTime::new());
		let Sink = Arc::new(FakeSink { time: Time.clone(), st: Mutex::new(St::default()) });
		let mut Pb = match Playback::open_with_sink(&path, 6, Some(Sink.clone())) {
			Ok(P) => P,
			Err(rustdecoder::Error::Gpu(M)) => return eprintln!("skipped: {M}"),
			Err(E) => panic!("open: {E}"),
		};
		assert!(Pb.has_audio(), "{}", Pb.audio_note());
		Pb.play();
		let (mut LastSerial, mut LastPts, mut Shown, mut WorstLag) = (0, -1.0, 0, 0.0f64);
		for _ in 0..54 {
			for _ in 0..1000 {
				if Pb.audio_ended() || Sink.buffered() > 0.05 {
					break;
				}
				std::thread::sleep(Duration::from_millis(2));
			}
			Time.advance(1.0 / 60.0);
			let Now = Pb.time();
			Pb.player.wait_ahead(Now, Duration::from_secs(5));
			let Some(F) = Pb.frame() else { continue };
			assert!(F.pts <= Now + 1e-9, "a picture from the future: {} at {Now}", F.pts);
			WorstLag = WorstLag.max(Now - F.pts);
			if F.serial != LastSerial {
				assert!(F.pts > LastPts, "pictures out of order");
				(LastPts, LastSerial) = (F.pts, F.serial);
				Shown += 1;
			}
			let A = Pb.audio_position().unwrap();
			assert!((A - Now).abs() < 1e-6, "audio {A} clock {Now}");
		}
		let St = Pb.stats();
		println!("0.9 s at 60 Hz: {Shown} pictures of 25 fps, dropped {}, late {}, worst lag {:.1} ms", St.dropped, St.late, WorstLag * 1000.0);
		assert!((21..=23).contains(&Shown), "{Shown} pictures");
		assert_eq!(St.dropped, 0);
		assert!(WorstLag <= 1.0 / 25.0 + 1e-6);
		let Log = Sink.st.lock().unwrap().pushes.clone();
		let mut Next = 0.0;
		for (Pts, Frames) in &Log {
			assert!((Pts - Next).abs() < 1e-6, "audio gap: block at {Pts}, expected {Next}");
			Next = Pts + *Frames as f64 / 48000.0;
		}
		assert!(Next >= 0.9, "audio queued up to {Next}");

	}
}

#[test]
fn real_camera_mxf_if_there_is_one() {

	let Ok(P) = std::env::var("RD_MXF") else { return };
	let M = mxf::parse(&mut File::open(&P).unwrap()).unwrap();
	println!("{P}: {:?}, {} tracks, {} partitions", M.pattern, M.tracks.len(), M.partitions.len());
	for T in &M.movie.tracks {
		println!("  {:?} {} samples {}", T.kind, String::from_utf8_lossy(&T.fourcc), T.samples.len());
	}
	assert!(M.movie.tracks.iter().any(|T| T.kind == Kind::Video));

}

fn klv(Key: &[u8; 16], V: &[u8], Long: bool) -> Vec<u8> {

	let mut O = Key.to_vec();
	if Long {
		O.push(0x88);
		O.extend_from_slice(&(V.len() as u64).to_be_bytes());
	} else {
		O.extend_from_slice(&[0x83, (V.len() >> 16) as u8, (V.len() >> 8) as u8, V.len() as u8]);
	}
	O.extend_from_slice(V);
	O

}

fn set(kind: u8, Props: &[(u16, Vec<u8>)]) -> Vec<u8> {

	let Key = [0x06, 0x0e, 0x2b, 0x34, 0x02, 0x53, 0x01, 0x01, 0x0d, 0x01, 0x01, 0x01, 0x01, 0x01, kind, 0x00];
	let mut V = Vec::new();
	for (T, P) in Props {
		V.extend_from_slice(&T.to_be_bytes());
		V.extend_from_slice(&(P.len() as u16).to_be_bytes());
		V.extend_from_slice(P);
	}
	klv(&Key, &V, false)

}

fn batch(Items: &[[u8; 16]]) -> Vec<u8> {

	let mut V = (Items.len() as u32).to_be_bytes().to_vec();
	V.extend_from_slice(&16u32.to_be_bytes());
	for I in Items {
		V.extend_from_slice(I);
	}
	V

}

fn rational(N: i32, D: i32) -> Vec<u8> {
	[N.to_be_bytes(), D.to_be_bytes()].concat()
}

fn synthetic_pcm(Name: &str, EditRate: i32, Frames: usize) -> (PathBuf, Vec<u8>) {

	let Id = |N: u8| -> [u8; 16] { [N; 16] };
	let Umid = [0x77u8; 32];
	let Ec: [u8; 16] = [0x06, 0x0e, 0x2b, 0x34, 0x04, 0x01, 0x01, 0x01, 0x0d, 0x01, 0x03, 0x01, 0x02, 0x06, 0x02, 0x00];
	let SoundDef = [0x06, 0x0e, 0x2b, 0x34, 0x04, 0x01, 0x01, 0x01, 0x01, 0x03, 0x02, 0x02, 0x02, 0x00, 0x00, 0x00];
	let mut Meta = Vec::new();
	Meta.extend(set(0x2f, &[(0x3c0a, Id(1).to_vec()), (0x3b03, Id(2).to_vec())]));
	Meta.extend(set(0x18, &[(0x3c0a, Id(2).to_vec()), (0x1901, batch(&[Id(3)]))]));
	Meta.extend(set(0x37, &[(0x3c0a, Id(3).to_vec()), (0x4401, Umid.to_vec()), (0x4403, batch(&[Id(4)])), (0x4701, Id(6).to_vec())]));
	Meta.extend(set(0x3b, &[(0x3c0a, Id(4).to_vec()), (0x4801, 1u32.to_be_bytes().to_vec()), (0x4804, 0x1601_0200u32.to_be_bytes().to_vec()), (0x4b01, rational(EditRate, 1)), (0x4803, Id(5).to_vec())]));
	Meta.extend(set(0x0f, &[(0x3c0a, Id(5).to_vec()), (0x0201, SoundDef.to_vec()), (0x0202, (Frames as u64).to_be_bytes().to_vec())]));
	Meta.extend(set(
		0x48,
		&[
			(0x3c0a, Id(6).to_vec()),
			(0x3006, 1u32.to_be_bytes().to_vec()),
			(0x3004, Ec.to_vec()),
			(0x3d03, rational(48000, 1)),
			(0x3d07, 2u32.to_be_bytes().to_vec()),
			(0x3d01, 16u32.to_be_bytes().to_vec()),
			(0x3d0a, 4u16.to_be_bytes().to_vec()),
		],
	));
	let Primer = klv(&[0x06, 0x0e, 0x2b, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0d, 0x01, 0x02, 0x01, 0x01, 0x05, 0x01, 0x00], &[0, 0, 0, 0, 0, 0, 0, 18], false);
	let mut Pack = vec![0, 1, 0, 3, 0, 0, 0, 1];
	Pack.extend_from_slice(&[0; 8 * 3]);
	Pack.extend_from_slice(&((Primer.len() + Meta.len()) as u64).to_be_bytes());
	Pack.extend_from_slice(&0u64.to_be_bytes());
	Pack.extend_from_slice(&0u32.to_be_bytes());
	Pack.extend_from_slice(&0u64.to_be_bytes());
	Pack.extend_from_slice(&1u32.to_be_bytes());
	Pack.extend_from_slice(&[0x06, 0x0e, 0x2b, 0x34, 0x04, 0x01, 0x01, 0x01, 0x0d, 0x01, 0x02, 0x01, 0x10, 0x00, 0x00, 0x00]);
	Pack.extend_from_slice(&batch(&[Ec]));
	let mut F = klv(&[0x06, 0x0e, 0x2b, 0x34, 0x02, 0x05, 0x01, 0x01, 0x0d, 0x01, 0x02, 0x01, 0x01, 0x02, 0x01, 0x00], &Pack, false);
	F.extend(Primer);
	F.extend(Meta);
	let Pcm: Vec<u8> = (0..Frames * 2).flat_map(|I| ((I as i32 * 37 % 60000 - 30000) as i16).to_le_bytes()).collect();
	F.extend(klv(&[0x06, 0x0e, 0x2b, 0x34, 0x01, 0x02, 0x01, 0x01, 0x0d, 0x01, 0x03, 0x01, 0x16, 0x01, 0x02, 0x01], &Pcm, true));
	let Out = temp_dir().join(Name);
	std::fs::write(&Out, &F).unwrap();
	(Out, Pcm)

}

#[test]
fn clip_wrapped_pcm_in_an_open_file_is_cut_by_the_edit_rate() {
	for (Name, Rate, Block) in [("mxf_synth_pcm25.mxf", 25, 1920usize), ("mxf_synth_pcm48000.mxf", 48000, 1024)] {
		let Frames = 5 * Block + 700;
		let (path, Pcm) = synthetic_pcm(Name, Rate, Frames);
		let M = mxf::parse(&mut File::open(&path).unwrap()).unwrap();
		assert_eq!(M.pattern, OperationalPattern::Atom);
		assert!(M.incomplete, "an open, incomplete partition pack");
		assert_eq!(M.partitions.len(), 1);
		assert!(!M.partitions[0].closed && !M.partitions[0].complete);
		assert_eq!(M.tracks[0].wrapping, Wrapping::Clip);
		let A = M.movie.audio().unwrap();
		assert_eq!((A.channels, A.sample_rate, A.timescale), (2, 48000, 48000));
		assert!(matches!(A.codec, Codec::Pcm { bits: 16, .. }));
		assert_eq!(A.samples.len(), 6);
		let mut At = 0;
		for S in &A.samples {
			assert_eq!(S.pts, At as i64);
			assert_eq!(S.offset, A.samples[0].offset + At as u64 * 4, "blocks follow each other in the file");
			At += S.size as usize / 4;
		}
		assert_eq!(At, Frames);
		assert_eq!(A.samples[0].size as usize, Block * 4);
		let mut F = File::open(&path).unwrap();
		let mut All = Vec::new();
		let mut Buf = Vec::new();
		for I in 0..A.samples.len() {
			A.read_sample(&mut F, I, &mut Buf).unwrap();
			All.extend_from_slice(&Buf);
		}
		assert_eq!(All, Pcm);
		let mut D = rustdecoder::audio::AudioDecoder::open(&path).unwrap().unwrap();
		let (First, Out) = D.decode_all().unwrap();
		assert_eq!(First, 0.0);
		assert_eq!(Out.len(), Frames * 2);
		assert!(Out.iter().zip(Pcm.chunks_exact(2)).all(|(o, b)| *o == i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0));
	}
}

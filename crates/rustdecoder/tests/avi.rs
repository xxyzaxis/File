mod common;

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use common::*;
use rustdecoder::mp4::{Codec, Kind, Storage, Track};

const H264: &[&str] = &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-x264-params", "keyint=30:bframes=0"];
const H264_B: &[&str] = &["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-x264-params", "keyint=30:bframes=3"];
const AVI: &[&str] = &["-f", "avi"];

fn raw_bytes(F: &mut File, T: &Track, I: usize) -> Vec<u8> {

	let S = T.samples[I];
	let N = match &T.storage {
		Storage::AnnexB(A) => A.raw[I],
		_ => S.size,
	} as usize;
	let mut B = vec![0u8; N];
	F.seek(SeekFrom::Start(S.offset)).unwrap();
	F.read_exact(&mut B).unwrap();
	B

}

fn check_track(Clip: &Path, T: &Track, Stream: &str, Times: bool) -> usize {

	let Want = ffprobe_full(Clip, Stream);
	assert_eq!(T.samples.len(), Want.len(), "{}: {Stream} packet count", Clip.display());
	let mut F = File::open(Clip).unwrap();
	for (I, (S, W)) in T.samples.iter().zip(&Want).enumerate() {
		assert_eq!(S.key, W.key, "{Stream} packet {I}: key");
		let Raw = raw_bytes(&mut F, T, I);
		assert_eq!(Raw.len() as u32, W.size, "{Stream} packet {I}: size");
		assert_eq!(crc32fast::hash(&Raw), W.crc, "{Stream} packet {I}: CRC32");
		if Times {
			assert_eq!(S.dts, W.dts, "{Stream} packet {I}: dts");
			assert_eq!(S.pts, W.dts, "{Stream} packet {I}: pts");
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
			let N = u32::from_be_bytes(Buf[P..P + 4].try_into().unwrap()) as usize;
			P += 4 + N;
		}
		assert_eq!(P, Buf.len(), "sample {I}: NAL units do not fill the sample");
	}

}

fn open(Clip: &Path) -> rustdecoder::mp4::Movie {
	rustdecoder::container::read(&mut File::open(Clip).unwrap()).unwrap()
}

fn check_clip(Name: &str, Video: &[&str], Audio: &[&str], AOk: fn(&Codec) -> bool, AFmt: (u32, u16), BFrames: bool) {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return;
	}
	let Clip = make_av(Name, Video, Audio, AVI);
	let Movie = open(&Clip);
	let V = Movie.tracks.iter().find(|T| T.kind == Kind::Video).expect("video track");
	assert!(matches!(V.codec, Codec::H264 { .. }), "{Name}: {:?}", V.codec);
	assert_eq!((V.width, V.height), (640, 360));
	let Nv = check_track(&Clip, V, "v:0", !BFrames);
	check_nal_lengths(&Clip, V);
	if BFrames {
		let mut Pts: Vec<i64> = V.samples.iter().map(|S| S.pts).collect();
		assert!(V.samples.iter().all(|S| S.dts <= S.pts), "dts after pts");
		Pts.sort_unstable();
		let Step = V.samples.iter().map(|S| S.dts).max().unwrap() / (V.samples.len() as i64 - 1).max(1);
		assert!(Pts.windows(2).all(|w| w[1] - w[0] == Step.max(1)), "display slots are not a dense run: {:?}", &Pts[..10]);
		assert_eq!(Pts[0], 0);
	}
	let A = Movie.tracks.iter().find(|T| T.kind == Kind::Audio).expect("audio track");
	assert!(AOk(&A.codec), "{Name}: audio {:?}", A.codec);
	assert_eq!((A.sample_rate, A.channels), AFmt);
	let Na = check_track(&Clip, A, "a:0", false);
	let Last = A.samples.last().unwrap();
	assert!(A.seconds(Last.pts) <= 3.1 && A.seconds(Last.pts) > 2.5, "{Name}: last audio chunk at {}", A.seconds(Last.pts));
	eprintln!("{Name}: {Nv} video + {Na} audio packets match ffprobe (timescale v {} a {}), movie {:.2} s", V.timescale, A.timescale, Movie.duration_secs());

}

#[test]
fn h264_pcm() {
	check_clip("a_h264_pcm.avi", H264, &["-c:a", "pcm_s16le"], |C| matches!(C, Codec::Pcm { bits: 16, float: false, big_endian: false }), (48000, 1), false);
}

#[test]
fn h264_mp3_with_b_frames() {
	check_clip("a_h264_mp3_b.avi", H264_B, &["-c:a", "libmp3lame", "-b:a", "128k"], |C| matches!(C, Codec::Mp3), (48000, 1), true);
}

#[test]
fn h264_aac() {
	check_clip("a_h264_aac.avi", H264, &["-c:a", "aac", "-b:a", "96k"], |C| matches!(C, Codec::Aac { .. }), (48000, 1), false);
}

#[test]
fn h264_ac3() {
	check_clip("a_h264_ac3.avi", H264, &["-c:a", "ac3", "-b:a", "192k"], |C| matches!(C, Codec::Ac3 { .. }), (48000, 1), false);
}

#[test]
fn mjpeg_is_listed() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make_av("a_mjpeg_pcm.avi", &["-c:v", "mjpeg", "-pix_fmt", "yuvj420p"], &["-c:a", "pcm_s16le"], AVI);
	let Movie = open(&Clip);
	let V = Movie.tracks.iter().find(|T| T.kind == Kind::Video).unwrap();
	assert_eq!(&V.fourcc, b"MJPG");
	assert!(matches!(V.codec, Codec::Other));
	assert_eq!((V.width, V.height), (640, 360));
	check_track(&Clip, V, "v:0", true);
	assert!(V.samples.iter().all(|s| s.key));

}

fn chunk(Id: &[u8; 4], Body: &[u8]) -> Vec<u8> {

	let mut V = Id.to_vec();
	V.extend_from_slice(&(Body.len() as u32).to_le_bytes());
	V.extend_from_slice(Body);
	if Body.len() % 2 == 1 {
		V.push(0);
	}
	V

}

fn list(kind: &[u8; 4], Body: &[u8]) -> Vec<u8> {

	let mut B = kind.to_vec();
	B.extend_from_slice(Body);
	chunk(b"LIST", &B)

}

fn le32(V: &[u32]) -> Vec<u8> {
	V.iter().flat_map(|X| X.to_le_bytes()).collect()
}

fn strl(Video: bool, Indx: Option<Vec<u8>>) -> Vec<u8> {

	let mut Strh = Vec::new();
	Strh.extend_from_slice(if Video { b"vids" } else { b"auds" });
	Strh.extend_from_slice(if Video { b"MJPG" } else { &[0; 4] });
	Strh.extend_from_slice(&le32(&[0, 0, 0, 1, if Video { 25 } else { 8000 }, 0, 10, 0, 0, if Video { 0 } else { 1 }, 0, 0]));
	let mut Strf = Vec::new();
	if Video {
		Strf.extend_from_slice(&le32(&[40, 64, 48, 0x0018_0001]));
		Strf.extend_from_slice(b"MJPG");
		Strf.extend_from_slice(&le32(&[0; 5]));
	} else {
		Strf.extend_from_slice(&[1, 0, 1, 0]);
		Strf.extend_from_slice(&le32(&[8000, 8000]));
		Strf.extend_from_slice(&[1, 0, 8, 0, 0, 0]);
	}
	let mut Body = chunk(b"strh", &Strh);
	Body.extend(chunk(b"strf", &Strf));
	if let Some(I) = Indx {
		Body.extend(chunk(b"indx", &I));
	}
	list(b"strl", &Body)

}

fn hdrl(Indx: [Option<Vec<u8>>; 2]) -> Vec<u8> {

	let [Iv, Ia] = Indx;
	let mut B = chunk(b"avih", &le32(&[40000, 0, 0, 0x10, 10, 0, 2, 0, 64, 48, 0, 0, 0, 0, 0]));
	B.extend(strl(true, Iv));
	B.extend(strl(false, Ia));
	list(b"hdrl", &B)

}

fn frame(N: usize) -> Vec<u8> {
	vec![(N as u8).wrapping_mul(7) | 1; 5 + N]
}
fn sound(N: usize) -> Vec<u8> {
	vec![0x80 + N as u8; 320]
}

fn check_synthetic(Name: &str, Bytes: &[u8], Frames: usize, Keys: &[usize]) {

	let path = temp_dir().join(format!("synthetic_{Name}.avi"));
	std::fs::write(&path, Bytes).unwrap();
	let Movie = open(&path);
	let (V, A) = (&Movie.tracks[0], &Movie.tracks[1]);
	assert_eq!((V.samples.len(), A.samples.len()), (Frames, Frames));
	assert_eq!((V.width, V.height, V.timescale), (64, 48, 25));
	assert_eq!((A.sample_rate, A.channels, A.timescale), (8000, 1, 8000));
	let mut F = File::open(&path).unwrap();
	let mut Buf = Vec::new();
	for N in 0..Frames {
		V.read_sample(&mut F, N, &mut Buf).unwrap();
		assert_eq!(Buf, frame(N), "frame {N}");
		assert_eq!(V.samples[N].key, Keys.contains(&N), "frame {N} sync");
		assert_eq!(V.samples[N].pts, N as i64);
		A.read_sample(&mut F, N, &mut Buf).unwrap();
		assert_eq!(Buf, sound(N), "sound {N}");
		assert_eq!(A.samples[N].pts, 320 * N as i64);
	}

}

fn movi_with(Range: std::ops::Range<usize>, Nested: bool) -> Vec<u8> {

	let mut M = Vec::new();
	for N in Range {
		let mut Pair = chunk(b"00dc", &frame(N));
		Pair.extend(chunk(b"01wb", &sound(N)));
		if Nested && N % 2 == 0 {
			M.extend(list(b"rec ", &Pair));
		} else {
			M.extend(Pair);
		}
	}
	M

}

fn riff(kind: &[u8; 4], Parts: &[Vec<u8>]) -> Vec<u8> {

	let mut B = kind.to_vec();
	Parts.iter().for_each(|P| B.extend_from_slice(P));
	chunk(b"RIFF", &B)

}

#[test]
fn walk_without_an_index_and_with_rec_lists() {

	let Movi = list(b"movi", &movi_with(0..8, true));
	let file = riff(b"AVI ", &[hdrl([None, None]), chunk(b"JUNK", &[0; 13]), Movi]);
	check_synthetic("walk", &file, 8, &(0..8).collect::<Vec<_>>());

}

#[test]
fn idx1_relative_and_absolute_offsets() {
	for Absolute in [false, true] {
		let Head = hdrl([None, None]);
		let MoviBody = movi_with(0..6, false);
		let MoviFourcc = 12 + Head.len() + 8;
		let mut Idx = Vec::new();
		let mut Off = 4usize;
		for N in 0..6 {
			for (Id, Len, Key) in [(b"00dc", frame(N).len(), N % 3 == 0), (b"01wb", 320, true)] {
				let O = if Absolute { MoviFourcc + Off } else { Off };
				Idx.extend_from_slice(&le32(&[u32::from_le_bytes(*Id), if Key { 0x10 } else { 0 }, O as u32, Len as u32]));
				Off += 8 + Len + Len % 2;
			}
		}
		let file = riff(b"AVI ", &[Head, list(b"movi", &MoviBody), chunk(b"idx1", &Idx)]);
		check_synthetic(if Absolute { "idx1_abs" } else { "idx1_rel" }, &file, 6, &[0, 3]);
	}
}

#[test]
fn a_cut_file_keeps_its_whole_chunks() {

	let Movi = list(b"movi", &movi_with(0..8, false));
	let mut file = riff(b"AVI ", &[hdrl([None, None]), Movi]);
	let Cut = file.len() - (7 * (chunk(b"00dc", &frame(7)).len() + 8 + 320) / 2);
	file.truncate(Cut);
	let path = temp_dir().join("synthetic_cut.avi");
	std::fs::write(&path, &file).unwrap();
	let Movie = open(&path);
	let (V, A) = (Movie.tracks[0].samples.len(), Movie.tracks[1].samples.len());
	assert!((4..8).contains(&V) && (3..8).contains(&A) && V.abs_diff(A) <= 1, "{V} frames, {A} sound chunks");
	let mut F = File::open(&path).unwrap();
	let mut Buf = Vec::new();
	for N in 0..V {
		Movie.tracks[0].read_sample(&mut F, N, &mut Buf).unwrap();
		assert_eq!(Buf, frame(N));
	}

}

#[test]
fn opendml_super_index_over_two_riff_parts() {

	let SuperIndex = |ChunkId: &[u8; 4], Entries: &[(u64, u32)]| {
		let mut B = Vec::new();
		B.extend_from_slice(&[4, 0, 0, 0]);
		B.extend_from_slice(&(Entries.len() as u32).to_le_bytes());
		B.extend_from_slice(ChunkId);
		B.extend_from_slice(&[0; 12]);
		for (Off, Size) in Entries {
			B.extend_from_slice(&Off.to_le_bytes());
			B.extend_from_slice(&Size.to_le_bytes());
			B.extend_from_slice(&5u32.to_le_bytes());
		}
		B
	};
	let Header = |Pos: &[[(u64, u32); 2]; 2]| -> Vec<u8> {
		let [Pv, Pa] = [0, 1].map(|S| vec![Pos[0][S], Pos[1][S]]);
		hdrl([Some(SuperIndex(b"00dc", &Pv)), Some(SuperIndex(b"01wb", &Pa))])
	};
	let H0 = Header(&[[(0u64, 0u32); 2]; 2]);
	let PartChunks = |Range: std::ops::Range<usize>| -> (Vec<u8>, Vec<(u64, u32)>, Vec<(u64, u32)>, Vec<(u32, u32)>) {
		let (mut Bytes, mut V, mut A) = (Vec::new(), Vec::new(), Vec::new());
		for N in Range {
			let C = chunk(b"00dc", &frame(N));
			V.push((Bytes.len() as u64 + 8, frame(N).len() as u32));
			Bytes.extend(C);
			let C = chunk(b"01wb", &sound(N));
			A.push((Bytes.len() as u64 + 8, 320u32));
			Bytes.extend(C);
		}
		(Bytes, V, A, Vec::new())
	};
	let Ix = |ChunkId: &[u8; 4], Base: u64, Items: &[(u64, u32)], Keys: &[bool]| {
		let mut B = Vec::new();
		B.extend_from_slice(&[2, 0, 0, 1]);
		B.extend_from_slice(&(Items.len() as u32).to_le_bytes());
		B.extend_from_slice(ChunkId);
		B.extend_from_slice(&Base.to_le_bytes());
		B.extend_from_slice(&[0; 4]);
		for (K, (Off, Size)) in Items.iter().enumerate() {
			B.extend_from_slice(&(*Off as u32).to_le_bytes());
			B.extend_from_slice(&(if Keys[K] { *Size } else { Size | 0x8000_0000 }).to_le_bytes());
		}
		B
	};
	let (C1, V1, A1, _) = PartChunks(0..5);
	let Movi1Start = 12 + H0.len() + 12;
	let Base1 = Movi1Start as u64;
	let (V1Rel, A1Rel): (Vec<_>, Vec<_>) = (V1.iter().map(|&(O, S)| (O, S)).collect(), A1.iter().map(|&(O, S)| (O, S)).collect());
	let Keys1 = [true, false, false, false, false];
	let Ix001 = chunk(b"ix00", &Ix(b"00dc", Base1, &V1Rel, &Keys1));
	let Ix011 = chunk(b"ix01", &Ix(b"01wb", Base1, &A1Rel, &[true; 5]));
	let Movi1Len = 4 + C1.len() + Ix001.len() + Ix011.len();
	let Part1End = 12 + H0.len() + 8 + Movi1Len;
	let (C2, V2, A2, _) = PartChunks(5..10);
	let Base2 = (Part1End + 12 + 12) as u64;
	let Keys2 = [true, false, false, false, false];
	let Ix002 = chunk(b"ix00", &Ix(b"00dc", Base2, &V2, &Keys2));
	let Ix012 = chunk(b"ix01", &Ix(b"01wb", Base2, &A2, &[true; 5]));
	let PIx001 = (Movi1Start + C1.len()) as u64;
	let PIx011 = PIx001 + Ix001.len() as u64;
	let PIx002 = Base2 + C2.len() as u64;
	let PIx012 = PIx002 + Ix002.len() as u64;
	let Pos = [[(PIx001, Ix001.len() as u32), (PIx011, Ix011.len() as u32)], [(PIx002, Ix002.len() as u32), (PIx012, Ix012.len() as u32)]];
	let h = Header(&Pos);
	assert_eq!(h.len(), H0.len());
	let Movi1 = list(b"movi", &[&C1[..], &Ix001, &Ix011].concat());
	let Movi2 = list(b"movi", &[&C2[..], &Ix002, &Ix012].concat());
	let mut file = riff(b"AVI ", &[h, Movi1]);
	assert_eq!(file.len(), Part1End);
	file.extend(riff(b"AVIX", &[Movi2]));
	check_synthetic("opendml", &file, 10, &[0, 5]);

}

#[test]
#[ignore]
fn big_opendml() {

	let Some(Clip) = std::env::var_os("RUSTDECODER_BIG_AVI") else { return };
	let Clip = std::path::PathBuf::from(Clip);
	let Movie = open(&Clip);
	let V = &Movie.tracks[0];
	let A = &Movie.tracks[1];
	let Nv = check_track(&Clip, V, "v:0", true);
	let Na = check_track(&Clip, A, "a:0", true);
	let Len = std::fs::metadata(&Clip).unwrap().len();
	assert!(V.samples.last().unwrap().offset > 1 << 30, "the last frame is past 1 GB");
	eprintln!("{}: {:.2} GB, {Nv} video + {Na} audio packets match ffprobe, last frame at byte {}", Clip.display(), Len as f64 / 1e9, V.samples.last().unwrap().offset);

}

#[cfg(windows)]
mod decode {
	use super::*;

	fn decode(Name: &str, Video: &[&str], Audio: &[&str]) {

		if !have_ffmpeg() {
			return;
		}
		let Clip = make_av(Name, Video, Audio, AVI);
		let Some((N, First)) = ffcompare::compare_decode(&Clip, 100_000) else { return };
		eprintln!("{Name}: {N} frames decoded on the GPU and compared with ffmpeg: {First:?}");
		assert_eq!(N, 90, "{Name}: frame count");
		assert_eq!(First, None, "{Name}");

	}

	#[test]
	fn h264_pcm() {
		decode("a_h264_pcm.avi", H264, &["-c:a", "pcm_s16le"]);
	}

	#[test]
	fn h264_mp3_with_b_frames() {
		decode("a_h264_mp3_b.avi", H264_B, &["-c:a", "libmp3lame", "-b:a", "128k"]);
	}
}

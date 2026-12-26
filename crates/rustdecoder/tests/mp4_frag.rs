mod common;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::*;
use rustdecoder::mp4::{Kind, Track};

#[derive(Debug, PartialEq, Eq, Clone)]
struct Pkt {
	pts: i64,
	dts: i64,
	size: u32,
	key: bool,
}

fn ffprobe_pos(Clip: &Path, Stream: &str) -> Vec<(Pkt, u64)> {

	let O = Command::new("ffprobe")
		.args(["-v", "error", "-select_streams", Stream, "-show_entries", "packet=pts,dts,size,flags,pos", "-of", "compact"])
		.arg(Clip)
		.output()
		.expect("ffprobe");
	assert!(O.status.success(), "ffprobe failed");
	String::from_utf8_lossy(&O.stdout)
		.lines()
		.filter(|L| L.starts_with("packet"))
		.map(|L| {
			let Get = |K: &str| L.split('|').find_map(|F| F.strip_prefix(&format!("{K}="))).unwrap_or("");
			(
				Pkt { pts: Get("pts").parse().unwrap(), dts: Get("dts").parse().unwrap(), size: Get("size").parse().unwrap(), key: Get("flags").starts_with('K') },
				Get("pos").parse().unwrap(),
			)
		})
		.collect()

}

fn ffprobe(Clip: &Path, Stream: &str) -> Vec<Pkt> {
	ffprobe_pos(Clip, Stream).into_iter().map(|P| P.0).collect()
}

const H264: &[&str] = FRAG_H264;
const HEVC: &[&str] = FRAG_HEVC;
use common::make_frag as make;

fn compare_track(Clip: &Path, T: &Track, Stream: &str) -> usize {

	let mut Want = ffprobe_pos(Clip, Stream);
	let Got: Vec<Pkt> = T.samples.iter().map(|S| Pkt { pts: S.pts, dts: S.dts, size: S.size, key: S.key }).collect();
	let Len = std::fs::metadata(Clip).unwrap().len();
	if Want.len() == Got.len() + 1 && Want.last().is_some_and(|(P, Pos)| Pos + P.size as u64 == Len) {
		Want.pop();
	}
	assert_eq!(Got.len(), Want.len(), "{}: {Stream} packet count", Clip.display());
	let PtsShift = Want.first().map_or(0, |W| W.0.pts - Got[0].pts);
	let DtsShift = Want.first().map_or(0, |W| W.0.dts - Got[0].dts);
	for (I, (G, W)) in Got.iter().zip(&Want).enumerate() {
		assert_eq!(T.samples[I].offset, W.1, "{}: {Stream} packet {I} position", Clip.display());
		let G = Pkt { pts: G.pts + PtsShift, dts: G.dts + DtsShift, ..G.clone() };
		assert_eq!(G, W.0, "{}: {Stream} packet {I} (pts shift {PtsShift}, dts shift {DtsShift})", Clip.display());
	}
	if PtsShift != 0 || DtsShift != 0 {
		eprintln!("{}: {Stream}: ffprobe moves pts by {PtsShift}, dts by {DtsShift} (negative composition offsets)", Clip.display());
		let N = Clip.to_string_lossy();
		assert!(N.contains("cmaf") || N.contains("negcts") || N.contains("mixedneg"));
	}
	Got.len()

}

fn check(Clip: &Path) -> (usize, usize, usize) {

	let Movie = rustdecoder::container::read(&mut File::open(Clip).unwrap()).unwrap();
	let V = Movie.tracks.iter().find(|T| T.kind == Kind::Video).expect("video track");
	let A = Movie.tracks.iter().find(|T| T.kind == Kind::Audio).expect("audio track");
	assert_eq!((V.width, V.height), (640, 360));
	let Nv = compare_track(Clip, V, "v:0");
	let Na = compare_track(Clip, A, "a:0");
	let Len = std::fs::metadata(Clip).unwrap().len();
	for T in [V, A] {
		assert!(T.samples.iter().all(|S| S.offset + S.size as u64 <= Len));
	}
	(Nv, Na, V.samples.iter().filter(|S| S.key).count())

}

fn run(Name: &str, Video: &[&str], Mux: &[&str], WantVideo: usize) -> Option<PathBuf> {

	if !have_ffmpeg() {
		eprintln!("skipped: ffmpeg not found");
		return None;
	}
	let Clip = make(Name, Video, Mux);
	let (Nv, Na, Keys) = check(&Clip);
	eprintln!("{Name}: {Nv} video + {Na} audio packets match ffprobe ({Keys} keyframes)");
	assert_eq!(Nv, WantVideo);
	Some(Clip)

}

macro_rules! variants {
	($($fn:ident, $name:literal, $mux:expr;)*) => {
		mod h264 { use super::*; $(#[test] fn $fn() { run(concat!("frag_h264_", $name, ".mp4"), H264, $mux, 90); })* }
		mod hevc { use super::*; $(#[test] fn $fn() { run(concat!("frag_hevc_", $name, ".mp4"), HEVC, $mux, 90); })* }
	};
}

variants! {
	frag_keyframe_empty_moov, "kf", &["-movflags", "frag_keyframe+empty_moov"];
	default_base_moof, "dbm", &["-movflags", "frag_keyframe+empty_moov+default_base_moof"];
	frag_duration, "dur", &["-movflags", "empty_moov", "-frag_duration", "500000"];
	dash, "dash", &["-movflags", "+dash"];
	separate_moof, "sep", &["-movflags", "frag_keyframe+empty_moov+separate_moof"];
	cmaf, "cmaf", &["-movflags", "+cmaf"];
	negative_cts, "negcts", &["-movflags", "frag_keyframe+empty_moov+negative_cts_offsets", "-avoid_negative_ts", "disabled"];
	mixed_moov_and_fragments, "mixed", &["-movflags", "frag_keyframe"];
	one_fragment_per_frame, "perframe", &["-movflags", "empty_moov+default_base_moof", "-frag_duration", "1"];
}

fn top_boxes(B: &[u8]) -> Vec<(usize, usize, [u8; 4])> {

	let mut Out = Vec::new();
	let mut P = 0;
	while P + 8 <= B.len() {
		let Size = u32::from_be_bytes(B[P..P + 4].try_into().unwrap()) as usize;
		Out.push((P, Size, B[P + 4..P + 8].try_into().unwrap()));
		P += Size.max(8);
	}
	Out

}

#[test]
fn cut_in_the_middle_of_the_last_mdat() {

	let Some(Clip) = run("frag_h264_kf.mp4", H264, &["-movflags", "frag_keyframe+empty_moov"], 90) else { return };
	let B = std::fs::read(&Clip).unwrap();
	let Boxes = top_boxes(&B);
	let (Start, Size, _) = *Boxes.iter().rev().find(|X| &X.2 == b"mdat").unwrap();
	let Cut = temp_dir().join("frag_h264_kf_cut.mp4");
	std::fs::write(&Cut, &B[..Start + 8 + (Size - 8) / 2]).unwrap();
	let (Nv, Na, _) = check(&Cut);
	eprintln!("cut in the last mdat: {Nv} video + {Na} audio packets match ffprobe");
	assert!(Nv < 90 && Nv > 60);
	let (Mstart, Msize, _) = *Boxes.iter().rev().find(|X| &X.2 == b"moof").unwrap();
	let Cut2 = temp_dir().join("frag_h264_kf_cut_moof.mp4");
	std::fs::write(&Cut2, &B[..Mstart + Msize / 2]).unwrap();
	let Movie = rustdecoder::container::read(&mut File::open(&Cut2).unwrap()).unwrap();
	let V = Movie.video().unwrap();
	eprintln!("cut in the last moof: {} video packets, ffprobe says {}", V.samples.len(), ffprobe(&Cut2, "v:0").len());
	assert_eq!(V.samples.len(), ffprobe(&Cut2, "v:0").len());

}

#[test]
fn mixed_with_negative_offsets_is_continuous() {

	if !have_ffmpeg() {
		return;
	}
	let Clip = make("frag_h264_mixedneg.mp4", H264, &["-movflags", "frag_keyframe+negative_cts_offsets"]);
	let Movie = rustdecoder::container::read(&mut File::open(&Clip).unwrap()).unwrap();
	let V = Movie.video().unwrap();
	let Want = ffprobe_pos(&Clip, "v:0");
	assert_eq!(V.samples.len(), Want.len());
	for (S, (W, Pos)) in V.samples.iter().zip(&Want) {
		assert_eq!((S.size, S.offset, S.key), (W.size, *Pos, W.key));
	}
	assert!(V.samples.windows(2).all(|p| p[1].dts - p[0].dts == 512), "decode times run on in steps of one frame");
	assert!(V.samples.iter().all(|S| S.pts >= V.samples[0].dts));
	let mut Pts: Vec<i64> = V.samples.iter().map(|S| S.pts).collect();
	Pts.sort();
	assert!(Pts.windows(2).all(|p| p[1] - p[0] == 512), "every presentation time once, one frame apart");

}

#[test]
fn cut_mixed_file() {

	let Some(Clip) = run("frag_h264_mixed.mp4", H264, &["-movflags", "frag_keyframe"], 90) else { return };
	let B = std::fs::read(&Clip).unwrap();
	let Boxes = top_boxes(&B);
	let (Start, Size, _) = *Boxes.iter().rev().find(|X| &X.2 == b"mdat").unwrap();
	let Cut = temp_dir().join("frag_h264_mixed_cut.mp4");
	std::fs::write(&Cut, &B[..Start + 8 + (Size - 8) / 2]).unwrap();
	let (Nv, Na, _) = check(&Cut);
	eprintln!("cut mixed file: {Nv} video + {Na} audio packets match ffprobe");

}

fn bx(kind: &[u8; 4], Payload: &[u8]) -> Vec<u8> {

	let mut V = ((Payload.len() + 8) as u32).to_be_bytes().to_vec();
	V.extend_from_slice(kind);
	V.extend_from_slice(Payload);
	V

}

fn be(Vals: &[u32]) -> Vec<u8> {
	Vals.iter().flat_map(|V| V.to_be_bytes()).collect()
}

fn bare_moov() -> Vec<u8> {

	let mut Mvhd = vec![0u8; 100];
	Mvhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
	let mut Tkhd = vec![0u8; 84];
	Tkhd[12..16].copy_from_slice(&1u32.to_be_bytes());
	let mut Mdhd = vec![0u8; 24];
	Mdhd[12..16].copy_from_slice(&1000u32.to_be_bytes());
	let mut Hdlr = vec![0u8; 8];
	Hdlr.extend_from_slice(b"vide");
	Hdlr.extend_from_slice(&[0u8; 13]);
	let Stbl = [bx(b"stsd", &be(&[0, 0])), bx(b"stsz", &be(&[0, 0, 0])), bx(b"stts", &be(&[0, 0])), bx(b"stsc", &be(&[0, 0])), bx(b"stco", &be(&[0, 0]))].concat();
	let Minf = bx(b"minf", &bx(b"stbl", &Stbl));
	let Mdia = bx(b"mdia", &[bx(b"mdhd", &Mdhd), bx(b"hdlr", &Hdlr), Minf].concat());
	let Trak = bx(b"trak", &[bx(b"tkhd", &Tkhd), Mdia].concat());
	let Mvex = bx(b"mvex", &bx(b"trex", &be(&[0, 1, 1, 40, 0, 0x0101_0000])));
	bx(b"moov", &[bx(b"mvhd", &Mvhd), Trak, Mvex].concat())

}

#[test]
fn hand_built_fragments() {

	let mut file = bx(b"ftyp", b"iso5\0\0\0\0iso5");
	file.extend(bare_moov());
	let DataStart = file.len() as u64;
	let Build = |MoofDataOffset: i32, Tfdt: bool| -> Vec<u8> {
		let mut Tfhd = be(&[0x0000_0019, 1]);
		Tfhd.extend_from_slice(&0u64.to_be_bytes());
		Tfhd.extend(be(&[50, 100]));
		let mut RunA = be(&[0x0100_0005 | 0x800 << 0, 3]);
		RunA[0..4].copy_from_slice(&(0x0100_0000u32 | 0x0000_0805).to_be_bytes());
		RunA.extend(be(&[MoofDataOffset as u32, 0x0200_0000]));
		RunA.extend(be(&[(-100i32) as u32, 100, 0]));
		let mut RunB = be(&[0x0000_0600, 2]);
		RunB.extend(be(&[30, 0x0200_0000, 70, 0x0001_0000]));
		let mut Traf = bx(b"tfhd", &Tfhd);
		if Tfdt {
			Traf.extend(bx(b"tfdt", &[be(&[0x0100_0000]), 1000u64.to_be_bytes().to_vec()].concat()));
		}
		Traf.extend(bx(b"trun", &RunA));
		Traf.extend(bx(b"trun", &RunB));
		let Other = bx(b"traf", &bx(b"tfhd", &be(&[0, 9])));
		bx(b"moof", &[bx(b"mfhd", &be(&[0, 1])), bx(b"traf", &Traf), Other].concat())
	};
	let Size1 = Build(0, true).len() as u64;
	let First = Build((DataStart + Size1 + 8) as i32, true);
	assert_eq!(First.len() as u64, Size1);
	file.extend(&First);
	let Payload1 = 100 * 3 + 30 + 70;
	file.extend(bx(b"mdat", &vec![0xAAu8; Payload1]));
	let SecondStart = file.len() as u64;
	let Size2 = Build(0, false).len() as u64;
	let Second = Build((SecondStart + Size2 + 8) as i32, false);
	file.extend(&Second);
	file.extend(bx(b"mdat", &vec![0xBBu8; Payload1]));

	let Movie = rustdecoder::mp4::read(&mut std::io::Cursor::new(file.clone())).unwrap();
	let T = &Movie.tracks[0];
	assert_eq!(T.samples.len(), 10);
	let S = &T.samples;
	let At = DataStart + Size1 + 8;
	assert_eq!((S[0].dts, S[0].pts, S[0].size, S[0].offset, S[0].key), (1000, 900, 100, At, true));
	assert_eq!((S[1].dts, S[1].pts, S[1].size, S[1].offset, S[1].key), (1050, 1150, 100, At + 100, false));
	assert_eq!((S[2].dts, S[2].pts, S[2].offset, S[2].key), (1100, 1100, At + 200, false));
	assert_eq!((S[3].dts, S[3].size, S[3].offset, S[3].key), (1150, 30, At + 300, true));
	assert_eq!((S[4].dts, S[4].size, S[4].offset, S[4].key), (1200, 70, At + 330, false));
	assert_eq!(S[5].dts, 1250);
	assert_eq!(S[9].dts, 1450);
	assert_eq!(S[5].offset, SecondStart + Size2 + 8);
	assert_eq!(Movie.duration_secs(), (1450.0 + 50.0) / 1000.0);

	let Cut = &file[..SecondStart as usize + 20];
	let M = rustdecoder::mp4::read(&mut std::io::Cursor::new(Cut.to_vec())).unwrap();
	assert_eq!(M.tracks[0].samples.len(), 5);
	let Cut = &file[..(SecondStart + Size2 + 8) as usize + 150];
	let M = rustdecoder::mp4::read(&mut std::io::Cursor::new(Cut.to_vec())).unwrap();
	assert_eq!(M.tracks[0].samples.len(), 6);

}

#[test]
fn plain_files_are_unchanged() {

	let P = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/h264_aac.mp4");
	let M = rustdecoder::mp4::read(&mut File::open(P).unwrap()).unwrap();
	assert_eq!(M.video().unwrap().samples.len(), 25);

}

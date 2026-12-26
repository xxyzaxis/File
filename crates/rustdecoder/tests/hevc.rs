use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};

use rustdecoder::bits::BitReader;
use rustdecoder::mp4::{self, Codec};
use rustdecoder::{hevc, nal};

fn data(Name: &str) -> PathBuf {
	Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(Name)
}

fn same_as_ffmpeg(Ours: &[(String, i64)], Trace: &str) {

	let Text = std::fs::read_to_string(data(Trace)).unwrap();
	let mut Theirs: HashMap<&str, VecDeque<i64>> = HashMap::new();
	for Line in Text.lines() {
		let mut It = Line.split(' ');
		let (Some(Name), Some(V)) = (It.next(), It.next()) else { continue };
		Theirs.entry(Name).or_default().push_back(V.parse().unwrap());
	}
	assert!(Ours.len() > 20, "too little read: {Ours:?}");
	for (Name, V) in Ours {
		let Got = Theirs.get_mut(Name.as_str()).and_then(|Q| Q.pop_front());
		assert_eq!(Got, Some(*V), "{Name} (ffmpeg {Got:?}, ours {V}) in {Trace}");
	}

}

fn hvcc_of(Mp4Name: &str) -> nal::Config {

	let M = mp4::read(&mut File::open(data(Mp4Name)).unwrap()).unwrap();
	let Codec::Hevc { config: Config } = &M.video().unwrap().codec else { panic!("not HEVC") };
	nal::hvcc(Config).unwrap()

}

fn check(Cfg: &nal::Config, SpsTrace: &str, PpsTrace: &str) -> (hevc::Sps, hevc::Pps) {

	let Unit = |T: u8| Cfg.units.iter().find(|U| hevc::nal_unit_type(U) == Some(T)).unwrap();
	let Rbsp = nal::unescape(Unit(hevc::nal_type::SPS));
	let mut B = BitReader::traced(&Rbsp);
	hevc::nal_header(&mut B).unwrap();
	let Sps = hevc::sps(&mut B).unwrap();
	same_as_ffmpeg(&B.take_trace(), SpsTrace);

	let Rbsp = nal::unescape(Unit(hevc::nal_type::PPS));
	let mut B = BitReader::traced(&Rbsp);
	hevc::nal_header(&mut B).unwrap();
	let Pps = hevc::pps(&mut B).unwrap();
	same_as_ffmpeg(&B.take_trace(), PpsTrace);
	(Sps, Pps)

}

#[test]
fn x265_main10() {

	let Cfg = hvcc_of("hevc10.mp4");
	assert_eq!(Cfg.len_size, 4);
	let (Sps, Pps) = check(&Cfg, "hevc10.sps.trace", "hevc10.pps.trace");
	assert_eq!((Sps.width, Sps.height, Sps.bit_depth_luma, Sps.chroma_format_idc), (64, 48, 10, 1));
	assert_eq!(Sps.profile.profile_idc, 2);
	assert_eq!(Sps.vui.timing, Some((1001, 30000)));
	assert_eq!(Pps.sps_id, Sps.id);

}

#[test]
fn sony_xavc_hs_4k60() {

	let B = std::fs::read(data("xavc_hs.hvcC")).unwrap();
	let Cfg = nal::hvcc(&B).unwrap();
	let (Sps, Pps) = check(&Cfg, "xavc_hs.sps.trace", "xavc_hs.pps.trace");
	assert_eq!((Sps.width, Sps.height, Sps.bit_depth_luma), (3840, 2160, 10));
	assert_eq!(Sps.st_rps.len(), 17);
	assert_eq!(Sps.st_rps[0].num_delta_pocs(), 0);
	assert_eq!((Sps.st_rps[1].delta_poc_s0.as_slice(), Sps.st_rps[1].used_s0.as_slice()), (&[-1][..], &[true][..]));
	assert!(Sps.scaling_list_enabled && Sps.scaling_list.is_none());
	let Sl = Pps.scaling_list.as_ref().unwrap();
	assert_eq!(Sl.s4[0][..4], [12, 14, 14, 16]);
	assert_eq!(Pps.id, 2);
	assert_eq!(Sps.vui.timing, Some((4004, 240000)));

}

#[test]
#[ignore]
fn extract_camera_hvcc() {

	let Some(P) = std::env::var_os("RUSTDECODER_SAMPLE") else { return };
	let M = mp4::read(&mut File::open(P).unwrap()).unwrap();
	let Codec::Hevc { config: Config } = &M.video().unwrap().codec else { panic!("not HEVC") };
	std::fs::write(data("xavc_hs.hvcC"), Config).unwrap();

}

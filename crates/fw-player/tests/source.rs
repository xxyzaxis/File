use std::path::PathBuf;
use std::time::{Duration, Instant};

use fw_player::open;

fn data(Name: &str) -> PathBuf {
	PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(Name)
}

#[test]
fn opens_h264_mp4() {

	let M = open(&data("h264.mp4")).unwrap();
	let V = M.info().video.clone().unwrap();
	assert_eq!((V.width, V.height), (160, 90));
	assert!(M.info().audio_streams.is_empty());

}

#[test]
fn decodes_frames_of_each_codec() {
	for F in ["h264.mp4", "hevc.mkv", "prores.mov"] {
		let M = open(&data(F)).unwrap();
		let Fr = M.frame_at(0.5).unwrap();
		assert_eq!((Fr.width, Fr.height), (160, 90), "{F}");
	}
}

#[test]
fn decodes_png_frames_of_a_mov() {

	let M = open(&data("png.mov")).unwrap();
	let Fr = M.frame_at(0.5).unwrap();
	assert_eq!((Fr.width, Fr.height), (160, 90));
	let fw_player::Planes::Rgba8(Px) = &Fr.planes else { panic!("not RGBA") };
	assert_eq!(&Px[..4], &[255, 0, 0, 127]);

}

#[test]
fn audio_only_file() {

	let M = open(&data("silent.mp3")).unwrap();
	assert!(M.info().video.is_none());
	let A = M.audio(0, 4800, 48000).unwrap();
	assert!(!A.is_empty());
	assert!(A.iter().all(|s| s.abs() < 1e-3));

}

#[test]
fn can_open_by_extension() {

	assert!(fw_player::can_open(&data("h264.mp4")));
	assert!(fw_player::can_open(&data("silent.mp3")));
	assert!(!fw_player::can_open(std::path::Path::new("a.txt")));

}

#[test]
fn huge_file_is_not_read_whole() {

	use std::io::Write;
	use std::os::windows::io::AsRawHandle;
	use windows::Win32::Foundation::HANDLE;
	use windows::Win32::System::IO::DeviceIoControl;
	use windows::Win32::System::Ioctl::FSCTL_SET_SPARSE;
	use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
	use windows::Win32::System::Threading::GetCurrentProcess;

	let Path = std::env::temp_dir().join(format!("fw-player-huge-{}.mp4", std::process::id()));
	{
		let mut F = std::fs::File::create(&Path).unwrap();
		unsafe {
			let mut Ret = 0u32;
			DeviceIoControl(HANDLE(F.as_raw_handle()), FSCTL_SET_SPARSE, None, 0, None, 0, Some(&mut Ret), None).unwrap();
		}
		let Head = std::fs::read(data("h264.mp4")).unwrap();
		F.write_all(&Head).unwrap();
		let Total: u64 = 4 << 30;
		let Rest = Total - Head.len() as u64;
		F.write_all(&1u32.to_be_bytes()).unwrap();
		F.write_all(b"free").unwrap();
		F.write_all(&Rest.to_be_bytes()).unwrap();
		F.set_len(Total).unwrap();
	}
	let T = Instant::now();
	let Opened = open(&Path);
	let Took = T.elapsed();
	let mut Pmc = PROCESS_MEMORY_COUNTERS { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
	unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut Pmc, Pmc.cb).unwrap() };
	let IsOk = Opened.as_ref().map(|M| M.info().video.is_some()).map_err(|E| E.to_string());
	drop(Opened);
	let _ = std::fs::remove_file(&Path);
	assert_eq!(IsOk, Ok(true));
	assert!(Took < Duration::from_secs(1), "open took {Took:?}");
	assert!(Pmc.PeakPagefileUsage < 200 << 20, "peak private bytes {} MB", Pmc.PeakPagefileUsage >> 20);

}

#[test]
fn frame_pts_is_frame_start() {

	let M = open(&data("h264.mp4")).unwrap();
	assert!((M.frame_at(0.5).unwrap().pts - 0.48).abs() < 1e-6);
	assert!((M.frame_at(0.0).unwrap().pts).abs() < 1e-9);
	assert!((M.frame_at(0.9).unwrap().pts - 0.88).abs() < 1e-6);

}

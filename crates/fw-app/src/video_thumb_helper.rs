use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use fw_win::thumbs::Bgra;
use rustdecoder::VideoDecoder;
use rustdecoder::present::{Colorimetry, Converter, Params, Source};

use crate::video_thumb::Request;

pub const ARG: &str = "--thumb-helper";

const IDLE_EXIT: Duration = Duration::from_secs(5 * 60);
const HELD: Duration = Duration::from_secs(2);
const SEEK_LIMIT: Duration = Duration::from_millis(200);

const FURTHER_IN: [f64; 3] = [0.1, 0.25, 0.5];
const FURTHER_LIMIT: Duration = Duration::from_millis(1500);

pub fn is_arg(First: Option<&str>) -> bool {
	First == Some(ARG)
}

pub fn run() -> i32 {

	lower_priority();
	let (Tx, Rx) = std::sync::mpsc::channel();
	let Reader = std::thread::Builder::new().name("fw-thumb-helper-in".into()).spawn(move || {
		let mut Stdin = std::io::BufReader::new(std::io::stdin());
		loop {
			match crate::video_thumb::read_request(&mut Stdin) {
				Ok(Some(Req)) => {
					if Tx.send(Req).is_err() {
						return;
					}
				}
				Ok(None) => std::process::exit(0),
				Err(_) => std::process::exit(1),
			}
		}
	});
	if Reader.is_err() {
		return 1;
	}
	let mut Out = std::io::stdout().lock();
	let mut Converters: HashMap<usize, Converter> = HashMap::new();
	let mut Held: Option<Held> = None;
	loop {
		let Request { path, size: Size, place: Place } = match Rx.recv_timeout(if Held.is_some() { HELD } else { IDLE_EXIT }) {
			Ok(R) => R,
			Err(RecvTimeoutError::Timeout) if Held.is_some() => {
				Held = None;
				continue;
			}
			Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => return 0,
		};
		let Size = Size.clamp(16, 1024);
		let Work = || match Place {
			Some(Place) => frame(&mut Converters, &mut Held, &path, Size, Place),
			None if crate::video_thumb::is_for_shell(&path) => fw_win::thumbs::shell_picture_here(&path, Size),
			None => make(&mut Converters, &path, Size),
		};
		let Pic = if allowed(&path) { std::panic::catch_unwind(std::panic::AssertUnwindSafe(Work)).unwrap_or(None) } else { None };
		if crate::video_thumb::write_reply(&mut Out, Pic.as_ref()).is_err() || Out.flush().is_err() {
			return 1;
		}
	}

}

fn allowed(path: &Path) -> bool {

	let ForShell = crate::video_thumb::is_for_shell(path);
	path.is_absolute()
		&& (ForShell || crate::video_thumb::is_video_file(path))
		&& !path.to_string_lossy().starts_with(r"\\.\")
		&& !path.to_string_lossy().starts_with(r"\\?\GLOBALROOT")
		&& std::fs::metadata(path).is_ok_and(|M| M.is_file() || ForShell)

}

fn make(Converters: &mut HashMap<usize, Converter>, path: &Path, Size: u32) -> Option<Bgra> {

	let Until = Instant::now() + FURTHER_LIMIT;
	let mut Dec = rustdecoder::mkv::with_head_only(|| rustdecoder::VideoDecoder::open(path)).ok()?;
	let Frame = Dec.next_frame().ok()??;
	let Pic = shrink(Converters, &Dec, &Frame, Size)?;
	if is_empty_green(&Pic.data) {
		return None;
	}
	if !is_black(&Pic.data) {
		return Some(Pic);
	}
	let mut Whole = (!is_matroska(path)).then_some(Dec);
	for Place in FURTHER_IN {
		if Instant::now() >= Until {
			break;
		}
		let Pic = match &mut Whole {
			Some(Dec) => key_picture(Converters, Dec, Size, |S| {
				let (First, Last) = (S.iter().map(|S| S.pts).min()?, S.iter().map(|S| S.pts).max()?);
				Some(seek_point(S.iter().map(|S| (S.key, S.pts)), First + ((Last - First) as f64 * Place) as i64).0)
			}),
			None => rustdecoder::mkv::with_part_at(Place, || VideoDecoder::open(path))
				.ok()
				.and_then(|mut Dec| key_picture(Converters, &mut Dec, Size, part_key)),
		};
		if let Some(Pic) = Pic.filter(|P| !is_black(&P.data) && !is_empty_green(&P.data)) {
			return Some(Pic);
		}
	}
	None

}

fn key_picture(Converters: &mut HashMap<usize, Converter>, Dec: &mut VideoDecoder, Size: u32, Pick: impl FnOnce(&[rustdecoder::mp4::Sample]) -> Option<usize>) -> Option<Bgra> {

	let Key = Pick(&Dec.track().samples)?;
	Dec.seek_to_sample(Key);
	let Frame = Dec.next_frame().ok()??;
	shrink(Converters, Dec, &Frame, Size)

}

fn part_key(Samples: &[rustdecoder::mp4::Sample]) -> Option<usize> {

	let First = Samples.iter().position(|S| S.key)?;
	if Samples[First].pts > 0 { Some(First) } else { Samples.iter().rposition(|S| S.key) }

}

fn is_matroska(path: &Path) -> bool {

	use std::io::Read;
	let mut Head = Vec::new();
	std::fs::File::open(path).and_then(|F| F.take(1024).read_to_end(&mut Head)).is_ok() && rustdecoder::mkv::is_ebml(&Head)

}

struct Held {
	path: PathBuf,
	dec: VideoDecoder,
	at: Option<i64>,
}

fn frame(Converters: &mut HashMap<usize, Converter>, Held: &mut Option<Held>, path: &Path, Size: u32, Place: f32) -> Option<Bgra> {

	if Held.as_ref().is_none_or(|H| H.path != path) {
		*Held = None;
		*Held = Some(Held { path: path.to_path_buf(), dec: VideoDecoder::open(path).ok()?, at: None });
	}
	let H = Held.as_mut()?;
	let Samples = &H.dec.track().samples;
	let (First, Last) = (Samples.iter().map(|S| S.pts).min()?, Samples.iter().map(|S| S.pts).max()?);
	let Wanted = First + ((Last - First) as f64 * f64::from(Place)) as i64;
	let (Key, KeyPts) = seek_point(Samples.iter().map(|S| (S.key, S.pts)), Wanted);
	if H.at.is_none_or(|At| At > Wanted || At < KeyPts) {
		H.dec.seek_to_sample(Key);
		H.at = None;
	}
	let Until = Instant::now() + SEEK_LIMIT;
	let mut Best = None;
	while Best.is_none() || (H.at.is_some_and(|At| At < Wanted) && Instant::now() < Until) {
		let Some(F) = H.dec.next_frame().ok()? else { break };
		H.at = Some(F.pts);
		Best = Some(F);
	}
	let Some(F) = Best else {
		H.at = None;
		return None;
	};
	shrink(Converters, &H.dec, &F, Size)

}

fn seek_point(Samples: impl Iterator<Item = (bool, i64)>, Wanted: i64) -> (usize, i64) {
	Samples.enumerate().filter(|(_, (Key, Pts))| *Key && *Pts <= Wanted).map(|(I, (_, Pts))| (I, Pts)).max_by_key(|(_, Pts)| *Pts).unwrap_or((0, i64::MIN))
}

fn shrink(Converters: &mut HashMap<usize, Converter>, Dec: &VideoDecoder, Frame: &rustdecoder::Frame, Size: u32) -> Option<Bgra> {

	let Info = Dec.info().clone();
	let Params = Params { colour: Colorimetry::from_vui(&Info.vui, Info.width, Info.height), rotation: Info.rotation, flip: false };
	let Gpu = Dec.gpu();
	let Key = windows::core::Interface::as_raw(&Gpu.device) as usize;
	let mut Conv = match Converters.remove(&Key) {
		Some(c) => c,
		None => {
			low_gpu_priority(&Gpu.device);
			Converter::new(&Gpu.device, &Gpu.context).ok()?
		}
	};
	let R = Conv.thumbnail(&Source::from_frame(Frame), &Params, Size);
	if R.is_ok() {
		Converters.insert(Key, Conv);
	}
	let (W, H, mut Data) = R.ok()?;
	if W == 0 || H == 0 || W > crate::video_thumb::MAX_SIDE || H > crate::video_thumb::MAX_SIDE || Data.len() != (W * H * 4) as usize {
		return None;
	}
	for P in Data.chunks_exact_mut(4) {
		P[3] = 255;
	}
	Some(Bgra { width: W, height: H, data: Data })

}

fn lower_priority() {

	use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, PROCESS_MODE_BACKGROUND_BEGIN, SetPriorityClass};
	let How = std::env::var("FOLDWICK_VIDEO_PRIORITY").unwrap_or_default();
	unsafe {
		let _ = match How.trim() {
			"normal" => return,
			"background" => SetPriorityClass(GetCurrentProcess(), PROCESS_MODE_BACKGROUND_BEGIN),
			_ => SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS),
		};
	}

}

fn low_gpu_priority(Device: &windows::Win32::Graphics::Direct3D11::ID3D11Device) {

	use windows::Win32::Graphics::Dxgi::IDXGIDevice;
	use windows::core::Interface;
	if std::env::var("FOLDWICK_VIDEO_GPU").is_ok_and(|V| V.trim() == "normal") {
		return;
	}
	if let Ok(Dxgi) = Device.cast::<IDXGIDevice>() {
		let _ = unsafe { Dxgi.SetGPUThreadPriority(-7) };
	}

}

fn is_empty_green(Bgra: &[u8]) -> bool {

	let (mut Green, mut N) = (0u64, 0u64);
	for P in Bgra.chunks_exact(4).step_by(7) {
		let (B, G, R) = (P[0] as u32, P[1] as u32, P[2] as u32);
		if (40..=190).contains(&G) && R < 32 && B < 32 && G > R + 40 && G > B + 40 {
			Green += 1;
		}
		N += 1;
	}
	N > 0 && Green * 10 >= N * 9

}

fn is_black(Bgra: &[u8]) -> bool {

	let (mut Sum, mut N) = (0u64, 0u64);
	for P in Bgra.chunks_exact(4).step_by(7) {
		Sum += (P[0] as u64 + P[1] as u64 + P[2] as u64) / 3;
		N += 1;
	}
	N > 0 && (Sum as f64 / N as f64) < 10.0f64

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_place_is_decoded_from_the_seek_point_before_it() {

		let Samples = [(true, 0), (false, 10), (true, 20), (false, 30)];
		let At = |Wanted| super::seek_point(Samples.into_iter(), Wanted).0;
		assert_eq!((At(0), At(19), At(20), At(99)), (0, 0, 2, 2));
		assert_eq!(super::seek_point(Samples.into_iter(), -5), (0, i64::MIN), "a clip that starts late begins at its start");

	}

	#[test]
	fn a_black_first_picture_is_told_from_a_dark_one() {

		assert!(is_black(&vec![0u8; 4 * 64]));
		assert!(is_black(&[4u8, 6, 5, 255].repeat(64)));
		assert!(!is_black(&[30u8, 30, 30, 255].repeat(64)));
		assert!(!is_black(&[200u8, 200, 200, 255].repeat(64)));
		assert!(!is_black(&[]), "nothing to look at is not black");

	}

	#[test]
	fn a_part_of_a_film_shows_a_sync_sample_that_is_not_the_first_picture() {

		let Of = |V: &[(bool, i64)]| V.iter().map(|&(Key, Pts)| rustdecoder::mp4::Sample { offset: 0, size: 1, dts: Pts, pts: Pts, key: Key }).collect::<Vec<_>>();
		assert_eq!(part_key(&Of(&[(false, 90), (true, 100), (false, 110), (true, 120)])), Some(1));
		assert_eq!(part_key(&Of(&[(true, 0), (false, 10), (true, 20), (false, 30)])), Some(2));
		assert_eq!(part_key(&Of(&[(false, 5)])), None);

	}

	#[test]
	fn an_empty_green_first_picture_is_told_from_a_green_scene() {

		assert!(is_empty_green(&[0u8, 77, 0, 255].repeat(64)));
		assert!(is_empty_green(&[2u8, 110, 3, 255].repeat(64)));
		assert!(!is_empty_green(&[40u8, 160, 60, 255].repeat(64)), "grass keeps its blue and red");
		assert!(!is_empty_green(&[200u8, 200, 200, 255].repeat(64)));
		assert!(!is_empty_green(&[0u8, 20, 0, 255].repeat(64)), "a dark green picture is a picture");
		assert!(!is_empty_green(&[]), "nothing to look at is not green");

	}

	#[test]
	fn the_helper_refuses_what_is_not_a_file_of_a_container_it_reads() {

		let Dir = std::env::temp_dir().join(format!("fw-video-helper-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let IsOk = Dir.join("a.mp4");
		std::fs::write(&IsOk, b"x").unwrap();
		std::fs::create_dir_all(Dir.join("folder.mp4")).unwrap();
		assert!(allowed(&IsOk));
		assert!(allowed(&Dir.join("folder.mp4")) && crate::video_thumb::is_for_shell(&Dir.join("folder.mp4")));
		assert!(!allowed(&Dir.join("missing.pdf")) && !allowed(Path::new(r"\\.\pipe\x.pdf")) && !allowed(Path::new("a.pdf")));
		assert!(!allowed(&Dir.join("missing.mp4")));
		assert!(!allowed(Path::new("a.mp4")), "not a full path");
		assert!(!allowed(Path::new(r"\\.\pipe\x.mp4")));
		assert!(!allowed(Path::new(r"C:\Windows\notepad.exe")));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_file_that_is_no_video_gives_none() {

		let Dir = std::env::temp_dir().join(format!("fw-video-helper-b-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join("broken.mp4");
		std::fs::write(&P, b"this is not a movie").unwrap();
		let mut c = HashMap::new();
		assert!(make(&mut c, &P, 256).is_none());
		assert!(make(&mut c, &Dir.join("missing.mp4"), 256).is_none());
		let _ = std::fs::remove_dir_all(&Dir);

	}
}

use std::path::Path;

use crate::thumbs::Bgra;

pub const MIN_BYTES: u64 = 1 << 20;
const MAX_BYTES: u64 = 256 << 20;

pub fn handles(path: &Path, Len: u64) -> bool {
	crate::embedded_thumb::enabled()
		&& (MIN_BYTES..=MAX_BYTES).contains(&Len)
		&& path.extension().and_then(|E| E.to_str()).is_some_and(|E| E.eq_ignore_ascii_case("jpg") || E.eq_ignore_ascii_case("jpeg"))
}

fn threads_for(Len: u64) -> usize {

	let Cores = std::thread::available_parallelism().map_or(2, |N| N.get());
	Cores.min(8).min((Len / (512 << 10)).max(1) as usize)

}

static GATE: (std::sync::Mutex<usize>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());

struct Place;

impl Place {
	fn take(Limit: usize) -> Place {

		let mut N = GATE.0.lock().unwrap_or_else(|E| E.into_inner());
		while *N >= Limit {
			N = GATE.1.wait(N).unwrap_or_else(|E| E.into_inner());
		}
		*N += 1;
		Place

	}
}

impl Drop for Place {
	fn drop(&mut self) {

		*GATE.0.lock().unwrap_or_else(|E| E.into_inner()) -= 1;
		GATE.1.notify_one();

	}
}

pub fn thumbnail(path: &Path, Size: u32) -> Option<Bgra> {

	let Len = std::fs::metadata(path).ok()?.len();
	if !handles(path, Len) {
		return None;
	}
	let _place = Place::take(2usize);
	let Bytes = read_limited(path, crate::thumb_limit::LIMIT, |P| std::fs::read(P).ok())?;
	from_bytes(&Bytes, Size, threads_for(Len))

}

fn read_limited(path: &Path, Wait: std::time::Duration, Read: impl FnOnce(std::path::PathBuf) -> Option<Vec<u8>> + Send + 'static) -> Option<Vec<u8>> {

	let P = path.to_path_buf();
	crate::thumb_limit::run_within(Wait, path, move || Read(P)).ok().flatten()

}

pub fn from_bytes(Bytes: &[u8], Size: u32, Threads: usize) -> Option<Bgra> {

	let Size = Size.max(16);
	let (W, H, Rgb) = std::panic::catch_unwind(|| {
		let Lower = || unsafe {
			use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
			let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
		};
		let D = fw_core::dcjpeg::decode(Bytes, Size, Threads, true, &Lower)?;
		Some(fw_core::dcjpeg::to_rgb(&D))
	})
	.ok()
	.flatten()?;
	let Img = image::RgbImage::from_raw(W as u32, H as u32, Rgb)?;
	let mut Img = image::DynamicImage::ImageRgb8(Img);
	if let Some(O) = image::metadata::Orientation::from_exif(exif_orientation(Bytes)) {
		Img.apply_orientation(O);
	}
	Some(crate::look::decode::bgra_within(Img.into_rgba8(), Size))

}

fn exif_orientation(Bytes: &[u8]) -> u8 {

	let mut I = 2;
	while I + 4 <= Bytes.len() && Bytes[I] == 0xFF {
		let Marker = Bytes[I + 1];
		if Marker == 0xDA {
			break;
		}
		let Len = u16::from_be_bytes([Bytes[I + 2], Bytes[I + 3]]) as usize;
		if Marker == 0xE1 && Bytes.get(I + 4..I + 10) == Some(b"Exif\0\0") {
			let End = (I + 2 + Len).min(Bytes.len());
			return Bytes.get(I + 10..End).and_then(crate::embedded_thumb::tiff_orientation).unwrap_or(1);
		}
		I += 2 + Len;
	}
	1

}

#[cfg(test)]
mod tests {
	use super::*;

	fn field_jpeg(W: u32, H: u32) -> Vec<u8> {

		let Img = image::RgbImage::from_fn(W, H, |X, Y| {
			let G = (Y * 255 / H) as u8;
			if X < W / 2 { image::Rgb([200, G / 2, 30]) } else { image::Rgb([30, 190, G / 2 + 40]) }
		});
		let mut Out = Vec::new();
		image::codecs::jpeg::JpegEncoder::new_with_quality(&mut Out, 90).encode_image(&Img).unwrap();
		Out

	}

	fn with_orientation(Jpeg: &[u8], O: u16) -> Vec<u8> {

		let mut T = b"II\x2a\0\x08\0\0\0".to_vec();
		T.extend_from_slice(&1u16.to_le_bytes());
		for V in [0x0112u16, 3, 1, 0, O, 0] {
			T.extend_from_slice(&V.to_le_bytes());
		}
		T.extend_from_slice(&0u32.to_le_bytes());
		let mut Block = b"Exif\0\0".to_vec();
		Block.extend_from_slice(&T);
		let mut Out = Jpeg[..2].to_vec();
		Out.extend_from_slice(&[0xFF, 0xE1]);
		Out.extend_from_slice(&((Block.len() + 2) as u16).to_be_bytes());
		Out.extend_from_slice(&Block);
		Out.extend_from_slice(&Jpeg[2..]);
		Out

	}

	fn mean_diff(a: &Bgra, B: &Bgra) -> f64 {

		assert!(a.width.abs_diff(B.width) <= 1 && a.height.abs_diff(B.height) <= 1, "{}x{} against {}x{}", a.width, a.height, B.width, B.height);
		let mut Sum = 0u64;
		for Y in 0..a.height {
			for X in 0..a.width {
				let (Bx, By) = (X.min(B.width - 1), Y.min(B.height - 1));
				let (I, J) = (((Y * a.width + X) * 4) as usize, ((By * B.width + Bx) * 4) as usize);
				Sum += (0..3).map(|C| a.data[I + C].abs_diff(B.data[J + C]) as u64).sum::<u64>();
			}
		}
		Sum as f64 / (a.width * a.height * 3) as f64

	}

	fn reference(Jpeg: &[u8], Size: u32, Orientation: Option<image::metadata::Orientation>) -> Bgra {

		let mut Img = image::load_from_memory_with_format(Jpeg, image::ImageFormat::Jpeg).unwrap();
		if let Some(O) = Orientation {
			Img.apply_orientation(O);
		}
		crate::look::decode::bgra_within(Img.into_rgba8(), Size)

	}

	#[test]
	fn the_block_averages_match_a_full_decode_within_a_tolerance() {

		let Jpeg = field_jpeg(2400, 1600);
		let Want = reference(&Jpeg, 256, None);
		for Threads in [1, 4] {
			let Got = from_bytes(&Jpeg, 256, Threads).expect("a thumbnail");
			let D = mean_diff(&Got, &Want);
			assert!(D < 6.0, "{Threads} threads: mean difference {D}");
		}

	}

	#[test]
	fn threads_do_not_change_the_picture() {

		let Jpeg = field_jpeg(3000, 2000);
		let One = from_bytes(&Jpeg, 256, 1).unwrap();
		for Threads in [2, 5, 8] {
			let Many = from_bytes(&Jpeg, 256, Threads).unwrap();
			assert_eq!(One.data, Many.data, "{Threads} threads");
		}

	}

	#[test]
	fn exif_orientation_is_respected() {

		let Jpeg = with_orientation(&field_jpeg(2400, 1600), 6);
		let B = from_bytes(&Jpeg, 256, 4).expect("a thumbnail");
		assert_eq!((B.width.abs_diff(171) <= 1, B.height), (true, 256), "a 2400 x 1600 picture turned a quarter, within 256");
		let Px = |X: u32, Y: u32| {
			let I = ((Y * B.width + X) * 4) as usize;
			(B.data[I + 2], B.data[I + 1], B.data[I])
		};
		let (Top, Bottom) = (Px(B.width / 2, 20), Px(B.width / 2, B.height - 20));
		assert!(Top.0 > 150 && Top.1 < 120, "red is at the top: {Top:?}");
		assert!(Bottom.1 > 150 && Bottom.0 < 80, "green is at the bottom: {Bottom:?}");
		let Want = reference(&Jpeg, 256, Some(image::metadata::Orientation::Rotate90));
		assert!(mean_diff(&B, &Want) < 6.0);

	}

	#[test]
	fn what_it_cannot_serve_is_left_to_the_shell() {

		assert!(from_bytes(&field_jpeg(1200, 800), 256, 4).is_none());
		let Jpeg = field_jpeg(2400, 1600);
		let mut Progressive = Jpeg.clone();
		let Sof = Progressive.windows(2).position(|W| W == [0xFF, 0xC0]).unwrap();
		Progressive[Sof + 1] = 0xC2;
		assert!(from_bytes(&Progressive, 256, 4).is_none());
		let mut TwelveBit = Jpeg.clone();
		TwelveBit[Sof + 4] = 12;
		assert!(from_bytes(&TwelveBit, 256, 4).is_none());
		assert!(from_bytes(b"not a picture at all", 256, 4).is_none());
		assert!(from_bytes(&[], 256, 4).is_none());
		for Cut in [30, 300, 2000, Jpeg.len() / 2] {
			let _ = from_bytes(&Jpeg[..Cut], 256, 4);
		}
		for At in (20..400).step_by(7).chain((1000..Jpeg.len()).step_by(Jpeg.len() / 50)) {
			let mut Bad = Jpeg.clone();
			Bad[At] ^= 0xA5;
			let _ = from_bytes(&Bad, 256, 4);
		}

	}

	#[test]
	fn a_progressive_file_is_served_from_its_first_scan() {

		let Bytes = include_bytes!("../tests/data/progressive.jpg");
		let Want = reference(Bytes, 256, None);
		let Got = from_bytes(Bytes, 256, 4).expect("a thumbnail of a progressive file");
		assert!(mean_diff(&Got, &Want) < 6.0);
		let First = Bytes.windows(2).position(|W| W == [0xFF, 0xDA]).expect("a scan");
		let Rest = First + 2 + Bytes[First + 2..].windows(2).position(|W| W == [0xFF, 0xDA]).expect("a second scan");
		let mut Damaged = Bytes.to_vec();
		for B in &mut Damaged[Rest..] {
			*B ^= 0xA5;
		}
		assert_eq!(from_bytes(&Damaged, 256, 4).expect("the same thumbnail").data, Got.data);

	}

	#[test]
	fn damaged_files_never_panic_the_decoder() {

		let Base = field_jpeg(2100, 160);
		let mut WithDri = Base[..2].to_vec();
		WithDri.extend_from_slice(&[0xFF, 0xDD, 0, 4, 0, 16]);
		WithDri.extend_from_slice(&Base[2..]);
		let Progressive = include_bytes!("../tests/data/progressive.jpg").to_vec();
		let mut Seed = 0x2545_F491_4F6C_DD1Du64;
		let mut Next = move || {
			Seed ^= Seed << 13;
			Seed ^= Seed >> 7;
			Seed ^= Seed << 17;
			Seed
		};
		let Nothing = || {};
		for File in [&Base, &WithDri, &Progressive] {
			for Round in 0..1500 {
				let mut Bad = File.clone();
				for _ in 0..1 + Next() % 4 {
					let At = if Round % 2 == 0 { Next() as usize % 700.min(Bad.len()) } else { Next() as usize % Bad.len() };
					match Next() % 3 {
						0 => Bad[At] = Next() as u8,
						1 => Bad[At] ^= 1 << (Next() % 8),
						_ => Bad[At] = [0x00, 0xFF, 0xFE, 0x01][Next() as usize % 4],
					}
				}
				if Round % 11 == 0 {
					Bad.truncate(Next() as usize % Bad.len());
				}
				for Threads in [1, 3] {
					let _ = fw_core::dcjpeg::decode(&Bad, 256, Threads, true, &Nothing);
				}
			}
		}

	}

	#[test]
	fn only_a_big_jpeg_is_taken() {

		let Big = MIN_BYTES + 1;
		assert!(handles(Path::new("a.jpg"), Big));
		assert!(handles(Path::new("A.JPEG"), Big));
		assert!(!handles(Path::new("a.jpg"), MIN_BYTES - 1), "a small file is the shell's");
		assert!(!handles(Path::new("a.jpg"), 300 << 20), "too big to read whole");
		assert!(!handles(Path::new("a.png"), Big));
		assert!(!handles(Path::new("a.arw"), Big));
		assert!(!handles(Path::new("jpg"), Big));

	}

	#[test]
	fn the_gate_lets_in_no_more_than_the_limit_and_gives_places_back() {

		use std::sync::atomic::{AtomicUsize, Ordering};
		let (Inside, Peak) = (std::sync::Arc::new(AtomicUsize::new(0)), std::sync::Arc::new(AtomicUsize::new(0)));
		let Handles: Vec<_> = (0..8)
			.map(|_| {
				let (Inside, Peak) = (Inside.clone(), Peak.clone());
				std::thread::spawn(move || {
					let _p = Place::take(2);
					let Now = Inside.fetch_add(1, Ordering::SeqCst) + 1;
					Peak.fetch_max(Now, Ordering::SeqCst);
					std::thread::sleep(std::time::Duration::from_millis(20));
					Inside.fetch_sub(1, Ordering::SeqCst);
				})
			})
			.collect();
		for H in Handles {
			H.join().unwrap();
		}
		assert_eq!(Peak.load(Ordering::SeqCst), 2);
		let _ = std::thread::spawn(|| {
			let _p = Place::take(2);
			panic!("a decode that panics");
		})
		.join();
		let _a = Place::take(2);
		let _b = Place::take(2);

	}

	#[test]
	fn reads_that_never_come_back_give_their_places_back() {

		let Wait = std::time::Duration::from_millis(100);
		let Hung: Vec<_> = (0..2)
			.map(|I| {
				std::thread::spawn(move || {
					let _place = Place::take(2);
					let path = std::path::PathBuf::from(format!("{}:\\hung-{}.jpg", ['X', 'Y'][I], std::process::id()));
					read_limited(&path, Wait, |_| {
						std::thread::sleep(std::time::Duration::from_secs(3));
						Some(vec![1])
					})
				})
			})
			.collect();
		for H in Hung {
			assert_eq!(H.join().unwrap(), None, "a read that is too slow is none");
		}
		let Started = std::time::Instant::now();
		let _third = Place::take(2);
		assert!(Started.elapsed() < std::time::Duration::from_secs(1), "a place was free again: {:?}", Started.elapsed());
		let path = std::path::PathBuf::from("Z:\\ok.jpg");
		assert_eq!(read_limited(&path, std::time::Duration::from_secs(5), |_| Some(vec![7])), Some(vec![7]), "a quick read is returned");

	}
}

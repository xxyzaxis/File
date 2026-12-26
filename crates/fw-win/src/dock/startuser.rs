use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::thumbs::Bgra;

pub const SIZES: [u32; 11] = [32, 40, 48, 64, 96, 192, 208, 240, 424, 448, 1080];

const MAX_FILE: u64 = 8 * 1024 * 1024;

pub fn key_path(Sid: &str) -> String {
	format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users\{Sid}")
}

pub fn value_name(Size: u32) -> String {
	format!("Image{Size}")
}

pub fn order(Available: &[u32], Want: u32) -> Vec<u32> {

	let mut Big: Vec<u32> = Available.iter().copied().filter(|&s| s >= Want).collect();
	let mut Small: Vec<u32> = Available.iter().copied().filter(|&s| s < Want).collect();
	Big.sort_unstable();
	Big.dedup();
	Small.sort_unstable_by(|a, B| B.cmp(a));
	Small.dedup();
	Big.extend(Small);
	Big

}

pub fn is_picture_name(Path: &str) -> bool {

	let L = Path.to_ascii_lowercase();
	[".jpg", ".jpeg", ".png", ".bmp"].iter().any(|E| L.ends_with(E))

}

pub fn square_crop(W: u32, H: u32) -> (u32, u32, u32) {

	let Side = W.min(H);
	((W - Side) / 2, (H - Side) / 2, Side)

}

pub fn decode_square(Bytes: &[u8], Px: u32) -> Option<Bgra> {

	if !(1..=1024).contains(&Px) {
		return None;
	}
	let Rgba = image::load_from_memory(Bytes).ok()?.to_rgba8();
	let (W, H) = Rgba.dimensions();
	if W == 0 || H == 0 {
		return None;
	}
	let (X, Y, Side) = square_crop(W, H);
	let Cropped = image::imageops::crop_imm(&Rgba, X, Y, Side, Side).to_image();
	let mut Data = Cropped.into_raw();
	for P in Data.as_chunks_mut::<4>().0 {
		P.swap(0, 2);
	}
	Some(crate::dock::icons::fit_square(&Bgra { width: Side, height: Side, data: Data }, Px))

}

pub fn current_sid() -> Option<String> {
	unsafe {
		let mut Token = HANDLE::default();
		OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut Token).ok()?;
		let Sid = sid_of_token(Token);
		let _ = CloseHandle(Token);
		Sid
	}
}

pub(crate) unsafe fn sid_of_token(Token: HANDLE) -> Option<String> {
	unsafe {
		let mut Need = 0u32;
		let _ = GetTokenInformation(Token, TokenUser, None, 0, &mut Need);
		if Need == 0 || Need > 4096 {
			return None;
		}
		let mut Buf = vec![0u64; (Need as usize).div_ceil(8)];
		GetTokenInformation(Token, TokenUser, Some(Buf.as_mut_ptr().cast()), Need, &mut Need).ok()?;
		let User = &*(Buf.as_ptr() as *const TOKEN_USER);
		let mut Text = windows::core::PWSTR::null();
		ConvertSidToStringSidW(User.User.Sid, &mut Text).ok()?;
		let s = Text.to_string().ok();
		let _ = LocalFree(Some(HLOCAL(Text.0.cast())));
		s
	}
}

fn listed(Sid: &str) -> Vec<(u32, String)> {

	let Ok(Key) = windows_registry::LOCAL_MACHINE.open(key_path(Sid)) else { return Vec::new() };
	SIZES.iter().filter_map(|&s| Key.get_string(value_name(s)).ok().filter(|P| is_picture_name(P)).map(|P| (s, P))).collect()

}

pub fn account_picture(Px: u32) -> Option<Bgra> {

	let Sid = current_sid()?;
	let Files = listed(&Sid);
	let Sizes: Vec<u32> = Files.iter().map(|(s, _)| *s).collect();
	for Size in order(&Sizes, Px) {
		let Some((_, Path)) = Files.iter().find(|(s, _)| *s == Size) else { continue };
		let Ok(Meta) = std::fs::metadata(Path) else { continue };
		if !Meta.is_file() || Meta.len() > MAX_FILE {
			continue;
		}
		if let Some(B) = std::fs::read(Path).ok().and_then(|Bytes| decode_square(&Bytes, Px)) {
			return Some(B);
		}
	}
	None

}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_smallest_picture_that_is_big_enough_is_tried_first_then_the_smaller_ones_biggest_first() {

		let All = SIZES;
		assert_eq!(order(&All, 28), [32, 40, 48, 64, 96, 192, 208, 240, 424, 448, 1080, ]);
		assert_eq!(order(&All, 56)[..3], [64, 96, 192]);
		assert_eq!(order(&All, 56)[order(&All, 56).len() - 3..], [48, 40, 32], "the smaller ones last, the biggest of them first");
		assert_eq!(order(&[96, 32], 70), [96, 32]);
		assert_eq!(order(&[32, 48], 70), [48, 32], "all too small: the biggest first");
		assert_eq!(order(&[64], 64), [64], "an exact size");
		assert!(order(&[], 28).is_empty());
		assert_eq!(order(&[96, 96, 32], 28), [32, 96], "no repeats");

	}

	#[test]
	fn the_registry_names_are_the_ones_windows_writes() {

		assert_eq!(value_name(96), "Image96");
		assert_eq!(key_path("S-1-5-21-1-2-3-1001"), r"SOFTWARE\Microsoft\Windows\CurrentVersion\AccountPicture\Users\S-1-5-21-1-2-3-1001");

	}

	#[test]
	fn only_picture_files_are_read() {

		assert!(is_picture_name(r"C:\Users\Public\AccountPictures\S-1\x-Image96.jpg"));
		assert!(is_picture_name(r"C:\a\b.PNG"));
		assert!(is_picture_name(r"C:\a\b.bmp"));
		assert!(!is_picture_name(r"C:\a\b.accountpicture-ms"));
		assert!(!is_picture_name(r"C:\Windows\System32\cmd.exe"));
		assert!(!is_picture_name(""));

	}

	#[test]
	fn a_picture_that_is_not_square_is_cropped_in_the_middle() {

		assert_eq!(square_crop(448, 448), (0, 0, 448));
		assert_eq!(square_crop(300, 200), (50, 0, 200));
		assert_eq!(square_crop(200, 301), (0, 50, 200));

	}

	#[test]
	fn a_picture_is_decoded_to_the_size_asked_with_the_colours_in_bgra_order() {

		let mut Img = image::RgbaImage::new(4, 2);
		for (X, _, P) in Img.enumerate_pixels_mut() {
			*P = if X < 2 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 255]) };
		}
		let mut Bytes = Vec::new();
		Img.write_to(&mut std::io::Cursor::new(&mut Bytes), image::ImageFormat::Png).unwrap();
		let B = decode_square(&Bytes, 2).expect("decodes");
		assert_eq!((B.width, B.height, B.data.len()), (2, 2, 16));
		assert_eq!(&B.data[0..4], [0, 0, 255, 255], "red, as blue-green-red-alpha");
		assert_eq!(&B.data[4..8], [255, 0, 0, 255], "blue, as blue-green-red-alpha");
		assert!(decode_square(b"not a picture", 32).is_none());
		assert!(decode_square(&Bytes, 0).is_none());
		assert!(decode_square(&Bytes, 5000).is_none());

	}

	#[test]
	fn reads_this_accounts_picture_if_there_is_one() {

		let Sid = current_sid();
		eprintln!("sid read: {}", Sid.is_some());
		let Sid = Sid.expect("the process's token has a user");
		assert!(Sid.starts_with("S-1-"));
		let ListedSizes: Vec<u32> = listed(&Sid).iter().map(|(s, _)| *s).collect();
		eprintln!("sizes listed by Windows: {}", ListedSizes.len());
		let T = std::time::Instant::now();
		match account_picture(56) {
			Some(B) => {
				eprintln!("account picture read: {} x {} in {} ms", B.width, B.height, T.elapsed().as_millis());
				assert_eq!((B.width, B.height, B.data.len()), (56, 56, 56 * 56 * 4));
			}
			None => eprintln!("no account picture ({} sizes listed)", ListedSizes.len()),
		}

	}
}

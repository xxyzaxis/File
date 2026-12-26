use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::trayhost::IconBitmap;

pub const MSG_OVERLAY: u32 = 0x0400 + 79;

#[derive(Clone, Debug)]
pub struct Badge {
	pub picture: Arc<IconBitmap>,
	pub generation: u64,
}

static ON: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(1);
static BADGES: Mutex<Option<HashMap<isize, Badge>>> = Mutex::new(None);
static NOTIFY: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

pub fn taskband(Wanted: bool, Ours: isize, Explorers: isize) -> isize {
	if Wanted && Ours != 0 { Ours } else { Explorers }
}

pub fn apply(Badges: &mut HashMap<isize, Badge>, Hwnd: isize, Picture: Option<IconBitmap>, Generation: u64, Alive: impl Fn(isize) -> bool) -> bool {

	let Before = Badges.len();
	Badges.retain(|H, _| Alive(*H));
	let mut Changed = Badges.len() != Before;
	if Hwnd == 0 {
		return Changed;
	}
	match Picture {
		Some(P) => {
			Badges.insert(Hwnd, Badge { picture: Arc::new(P), generation: Generation });
			Changed = true;
		}
		None => Changed |= Badges.remove(&Hwnd).is_some(),
	}
	Changed

}

pub fn set_enabled(On: bool) {
	if ON.swap(On, Ordering::SeqCst) && !On {
		clear();
	}
}

pub fn enabled() -> bool {
	ON.load(Ordering::SeqCst)
}

pub fn on_change(Changed: impl Fn() + Send + Sync + 'static) {
	let _ = NOTIFY.set(Box::new(Changed));
}

pub fn overlay(Hwnd: isize, Picture: Option<IconBitmap>, Alive: impl Fn(isize) -> bool) {

	if !enabled() {
		return;
	}
	let Generation = NEXT.fetch_add(1, Ordering::Relaxed);
	let Set = Picture.is_some();
	let Changed = {
		let mut Guard = BADGES.lock().unwrap_or_else(|E| E.into_inner());
		apply(Guard.get_or_insert_with(HashMap::new), Hwnd, Picture, Generation, Alive)
	};
	if Changed {
		log::debug!("dock: window {Hwnd:#x} {} a badge", if Set { "has" } else { "no longer has" });
		notify();
	}

}

pub fn clear() {

	let Had = BADGES.lock().unwrap_or_else(|E| E.into_inner()).take().is_some_and(|B| !B.is_empty());
	if Had {
		notify();
	}

}

pub const SHARE: f32 = 0.5;

pub const MAX_FACTOR: u32 = 4;

pub fn drawn(Src: u32, IconPx: f32, Available: u32) -> (u32, f32) {

	if Src == 0 || !IconPx.is_finite() || IconPx <= 0.0 {
		return (1, Src as f32);
	}
	let Side = (IconPx * SHARE).max(1.0);
	let K = ((Side / Src as f32).ceil() as u32).clamp(1, Available.max(1));
	(K, Side)

}

pub fn repeated(P: &IconBitmap, K: u32) -> Option<IconBitmap> {

	let (W, H) = (P.width.checked_mul(K)?, P.height.checked_mul(K)?);
	let mut Out = Vec::with_capacity((W * H * 4) as usize);
	for Y in 0..H {
		let Row = ((Y / K) * P.width * 4) as usize;
		for X in 0..W {
			let O = Row + ((X / K) * 4) as usize;
			Out.extend_from_slice(P.bgra.get(O..O + 4)?);
		}
	}
	IconBitmap::new(W, H, Out)

}

pub fn enlarged(P: &IconBitmap, K: u32) -> Option<IconBitmap> {

	if K <= 1 {
		return repeated(P, 1);
	}
	let (W, H) = (P.width.checked_mul(K)?, P.height.checked_mul(K)?);
	let mut Pre = P.bgra.clone();
	for Px in Pre.chunks_exact_mut(4) {
		let a = Px[3] as u32;
		for C in &mut Px[..3] {
			*C = ((*C as u32 * a + 127) / 255) as u8;
		}
	}
	let Src = image::RgbaImage::from_raw(P.width, P.height, Pre)?;
	let mut Out = image::imageops::resize(&Src, W, H, image::imageops::FilterType::CatmullRom).into_raw();
	for Px in Out.chunks_exact_mut(4) {
		let a = Px[3] as u32;
		if a == 0 {
			Px[..3].fill(0);
		} else {
			for C in &mut Px[..3] {
				*C = ((*C as u32 * 255 + a / 2) / a).min(255) as u8;
			}
		}
	}
	IconBitmap::new(W, H, Out)

}

pub fn of(Windows: &[isize]) -> Option<Badge> {

	let Guard = BADGES.lock().unwrap_or_else(|E| E.into_inner());
	let Badges = Guard.as_ref()?;
	Windows.iter().find_map(|H| Badges.get(H).cloned())

}

fn notify() {
	if let Some(F) = NOTIFY.get() {
		F();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn pic() -> IconBitmap {
		IconBitmap::new(1, 1, vec![0, 0, 255, 255]).unwrap()
	}

	#[test]
	fn the_taskband_is_ours_only_while_badges_are_wanted_and_we_have_a_window() {

		assert_eq!(taskband(true, 7, 9), 7);
		assert_eq!(taskband(false, 7, 9), 9, "off: Explorer's, as before");
		assert_eq!(taskband(true, 0, 9), 9, "no window of ours: Explorer's");
		assert_eq!(taskband(true, 7, 0), 7);
		assert_eq!(taskband(false, 7, 0), 0);

	}

	#[test]
	fn a_badge_comes_changes_and_goes_with_its_window() {

		let mut B = HashMap::new();
		let All = |_: isize| true;
		assert!(apply(&mut B, 10, Some(pic()), 1, All), "a badge comes");
		assert!(apply(&mut B, 10, Some(pic()), 2, All), "a new picture is news");
		assert_eq!(B[&10].generation, 2);
		assert!(apply(&mut B, 10, None, 3, All), "taken away");
		assert!(!apply(&mut B, 10, None, 4, All), "taken away again: nothing new");
		assert!(!apply(&mut B, 0, Some(pic()), 5, All), "no window, no badge");
		assert!(B.is_empty());

	}

	#[test]
	fn a_badge_follows_the_icons_size_and_picks_the_picture_just_above_it() {

		assert_eq!(drawn(16, 44.0, 4), (2, 22.0));
		let mut Last = 0.0;
		for Icon in [44.0f32, 45.0, 50.0, 60.0, 68.2] {
			let (K, Side) = drawn(16, Icon, 4);
			assert!(Side > Last && (Side - Icon * SHARE).abs() < 0.001, "{Icon}: {Side}");
			assert!((K * 16) as f32 >= Side && ((K - 1) * 16) as f32 <= Side, "{Icon}: the picture just above it, {K}");
			Last = Side;
		}
		assert_eq!(drawn(16, 102.0, 4).0, 4);
		assert_eq!(drawn(16, 200.0, 4), (4, 100.0));
		assert_eq!(drawn(32, 37.0, 4), (1, 18.5));

	}

	#[test]
	fn a_badge_with_no_size_to_go_by_is_drawn_as_it_is() {

		assert_eq!(drawn(16, 0.0, 4), (1, 16.0));
		assert_eq!(drawn(16, f32::NAN, 4), (1, 16.0));
		assert_eq!(drawn(0, 44.0, 4), (1, 0.0));

	}

	#[test]
	fn an_enlarged_badge_is_smooth_not_blocks_and_keeps_its_colour_and_see_through_corners() {

		let (Red, none) = ([0u8, 0, 255, 255], [0u8, 0, 0, 0]);
		let P = IconBitmap::new(4, 1, [Red, Red, none, none].concat()).unwrap();
		let E = enlarged(&P, 2).unwrap();
		assert_eq!((E.width, E.height), (8, 2));
		let Px = |X: usize| E.bgra[X * 4..X * 4 + 4].to_vec();
		assert_eq!(Px(0), Red.to_vec(), "deep inside: as it was");
		assert_eq!(Px(7)[3], 0, "far outside: still see-through");
		let Alphas: Vec<u8> = (0..8).map(|X| Px(X)[3]).collect();
		assert!(Alphas.windows(2).all(|w| w[0] >= w[1]), "{Alphas:?}");
		assert!(Alphas.iter().any(|a| *a > 0 && *a < 255), "{Alphas:?}");
		for X in 0..8 {
			if Px(X)[3] > 40 {
				assert!(Px(X)[2] > 200 && Px(X)[0] < 40, "x {X}: {:?}", Px(X));
			}
		}
		assert_eq!(enlarged(&P, 1).unwrap().bgra, P.bgra, "once: the same picture");
		let Big = IconBitmap::new(16, 16, vec![0; 16 * 16 * 4]).unwrap();
		assert!(enlarged(&Big, 5).is_none(), "80 px is beyond what is kept");

	}

	#[test]
	fn repeating_pixels_keeps_their_colours_and_places() {

		let (a, B, C, D) = ([1, 2, 3, 255], [4, 5, 6, 128], [7, 8, 9, 0], [10, 11, 12, 255]);
		let P = IconBitmap::new(2, 2, [a, B, C, D].concat()).unwrap();
		let R = repeated(&P, 2).unwrap();
		assert_eq!((R.width, R.height), (4, 4));
		let Px = |X: usize, Y: usize| R.bgra[(Y * 4 + X) * 4..(Y * 4 + X) * 4 + 4].to_vec();
		assert_eq!((Px(0, 0), Px(1, 1), Px(2, 0), Px(3, 1)), (a.to_vec(), a.to_vec(), B.to_vec(), B.to_vec()));
		assert_eq!((Px(0, 2), Px(1, 3), Px(2, 2), Px(3, 3)), (C.to_vec(), C.to_vec(), D.to_vec(), D.to_vec()));
		assert_eq!(repeated(&P, 1).unwrap().bgra, P.bgra, "once: the same picture");
		let Big = IconBitmap::new(16, 16, vec![0; 16 * 16 * 4]).unwrap();
		assert!(repeated(&Big, 4).is_some(), "64 px is kept");
		assert!(repeated(&Big, 5).is_none(), "80 px is beyond what is kept");

	}

	#[test]
	fn a_closed_windows_badge_goes_with_the_next_message() {

		let mut B = HashMap::new();
		apply(&mut B, 10, Some(pic()), 1, |_| true);
		assert!(apply(&mut B, 20, None, 2, |h| h != 10), "10 is gone: its badge too, though 20 had none");
		assert!(B.is_empty());

	}
}

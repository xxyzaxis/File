use std::path::Path;

use fw_core::Location;

use crate::settings::FolderAnimPref;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavTransition {
	BottomToTop,
	TopToBottom,
	RightToLeft,
	LeftToRight,
}

impl NavTransition {
	pub const fn duration_ms(self) -> u64 {
		match self {
			Self::BottomToTop | Self::TopToBottom => 220,
			Self::RightToLeft | Self::LeftToRight => 200,
		}
	}

	pub const fn is_horizontal(self) -> bool {
		matches!(self, Self::RightToLeft | Self::LeftToRight)
	}

	pub const fn apply_pref(self, Pref: FolderAnimPref) -> Option<Self> {
		match Pref {
			FolderAnimPref::Off => None,
			FolderAnimPref::Auto => Some(self),
			FolderAnimPref::BottomToTop => Some(Self::BottomToTop),
			FolderAnimPref::TopToBottom => Some(Self::TopToBottom),
			FolderAnimPref::RightToLeft => Some(Self::RightToLeft),
			FolderAnimPref::LeftToRight => Some(Self::LeftToRight),
		}
	}
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavFrame {
	pub dx: f32,
	pub dy: f32,
	pub opacity: f32,
}

pub fn winui_decelerate(T: f32) -> f32 {

	if T <= 0.0 {
		return 0.0;
	}
	if T >= 1.0 {
		return 1.0;
	}

	let mut U = T;
	for _ in 0..6 {
		let Inv = 1.0 - U;
		let X = 3.0 * Inv * Inv * U * 0.1f32 + 3.0 * Inv * U * U * 0.2f32 + U * U * U;
		let Dx = 3.0 * Inv * Inv * 0.1f32 + 6.0 * Inv * U * (0.2f32 - 0.1f32) + 3.0 * U * U * (1.0 - 0.2f32);
		if Dx.abs() < 1e-6 {
			break;
		}
		U = (U - (X - T) / Dx).clamp(0.0, 1.0);
	}
	let Inv = 1.0 - U;
	(3.0 * Inv * Inv * U * 0.9f32 + 3.0 * Inv * U * U * 1.0f32 + U * U * U).clamp(0.0, 1.0)

}

pub fn frame(Kind: NavTransition, T: f32) -> NavFrame {

	let T = T.clamp(0.0, 1.0);
	let Rest = 1.0 - winui_decelerate(T);
	let FadeT = (T / 0.45f32).clamp(0.0, 1.0);
	let Opacity = 1.0 - (1.0 - FadeT) * (1.0 - FadeT);
	let (Dx, Dy) = match Kind {
		NavTransition::BottomToTop => (0.0, 24.0f32 * Rest),
		NavTransition::TopToBottom => (0.0, -24.0f32 * Rest),
		NavTransition::RightToLeft => (28.0f32 * Rest, 0.0),
		NavTransition::LeftToRight => (-28.0f32 * Rest, 0.0),
	};
	NavFrame { dx: Dx, dy: Dy, opacity: Opacity }

}

fn is_strict_ancestor(Ancestor: &Path, Descendant: &Path) -> bool {

	let A: Vec<String> = Ancestor.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
	let D: Vec<String> = Descendant.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
	!A.is_empty() && D.len() > A.len() && D[..A.len()] == A[..]

}

pub fn classify_navigation(From: &Location, To: &Location) -> Option<NavTransition> {

	if From == To {
		return None;
	}
	match (From, To) {
		(Location::Search { root: R1, .. }, Location::Search { root: R2, .. }) if R1 == R2 => None,
		(Location::Path(F), Location::Path(T)) => {
			if is_strict_ancestor(F, T) {
				Some(NavTransition::RightToLeft)
			} else if is_strict_ancestor(T, F) {
				Some(NavTransition::LeftToRight)
			} else {
				Some(NavTransition::BottomToTop)
			}
		}
		_ => Some(NavTransition::BottomToTop),
	}

}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::*;

	#[test]
	fn winui_curve_is_monotonic_snappy_and_bounded() {

		assert_eq!(winui_decelerate(0.0), 0.0);
		assert_eq!(winui_decelerate(1.0), 1.0);
		assert_eq!(winui_decelerate(-0.5), 0.0);
		assert_eq!(winui_decelerate(1.5), 1.0);
		let mut Prev = 0.0;
		for I in 1..=20 {
			let T = I as f32 / 20.0;
			let Y = winui_decelerate(T);
			assert!(Y >= Prev && Y <= 1.0, "non-monotonic at t={T}: {Y} < {Prev}");
			Prev = Y;
		}
		assert!(winui_decelerate(0.25) > 0.78, "got {}", winui_decelerate(0.25));

	}

	#[test]
	fn frames_start_offset_reach_full_opacity_early_and_settle_cleanly() {

		let Rtl = frame(NavTransition::RightToLeft, 0.0);
		assert!((Rtl.dx - 28.0f32).abs() < 1e-4 && Rtl.dy == 0.0 && Rtl.opacity == 0.0);

		let Ltr = frame(NavTransition::LeftToRight, 0.0);
		assert!((Ltr.dx + 28.0f32).abs() < 1e-4 && Ltr.dy == 0.0 && Ltr.opacity == 0.0);

		let Btt = frame(NavTransition::BottomToTop, 0.0);
		assert!(Btt.dx == 0.0 && (Btt.dy - 24.0f32).abs() < 1e-4 && Btt.opacity == 0.0);

		let Ttb = frame(NavTransition::TopToBottom, 0.0);
		assert!(Ttb.dx == 0.0 && (Ttb.dy + 24.0f32).abs() < 1e-4 && Ttb.opacity == 0.0);

		let Mid = frame(NavTransition::RightToLeft, 0.5);
		assert_eq!(Mid.opacity, 1.0, "text reaches full opacity before slide finishes");
		assert!(Mid.dx > 0.0 && Mid.dx < 28.0f32 * 0.2);

		for Kind in [NavTransition::BottomToTop, NavTransition::TopToBottom, NavTransition::RightToLeft, NavTransition::LeftToRight] {
			let End = frame(Kind, 1.0);
			assert_eq!((End.dx, End.dy, End.opacity), (0.0, 0.0, 1.0));
		}

	}

	#[test]
	fn apply_pref_honors_off_auto_and_all_four_fixed_directions() {

		for Raw in [NavTransition::BottomToTop, NavTransition::TopToBottom, NavTransition::RightToLeft, NavTransition::LeftToRight] {
			assert_eq!(Raw.apply_pref(FolderAnimPref::Off), None);
			assert_eq!(Raw.apply_pref(FolderAnimPref::Auto), Some(Raw));
			assert_eq!(Raw.apply_pref(FolderAnimPref::BottomToTop), Some(NavTransition::BottomToTop));
			assert_eq!(Raw.apply_pref(FolderAnimPref::TopToBottom), Some(NavTransition::TopToBottom));
			assert_eq!(Raw.apply_pref(FolderAnimPref::RightToLeft), Some(NavTransition::RightToLeft));
			assert_eq!(Raw.apply_pref(FolderAnimPref::LeftToRight), Some(NavTransition::LeftToRight));
		}
		assert!(!NavTransition::BottomToTop.is_horizontal());
		assert!(!NavTransition::TopToBottom.is_horizontal());
		assert!(NavTransition::RightToLeft.is_horizontal());
		assert!(NavTransition::LeftToRight.is_horizontal());

	}

	#[test]
	fn navigation_classification_distinguishes_drill_in_up_jump_and_search_refinement() {

		let Users = Location::Path(PathBuf::from(r"C:\Users"));
		let Me = Location::Path(PathBuf::from(r"C:\users\veeno"));
		let Dl = Location::Path(PathBuf::from(r"C:\Users\veeno\Downloads"));
		let Other = Location::Path(PathBuf::from(r"D:\Games"));

		assert_eq!(classify_navigation(&Me, &Me), None, "same folder: no animation");
		assert_eq!(classify_navigation(&Users, &Me), Some(NavTransition::RightToLeft), "entering subfolder (case-insensitive)");
		assert_eq!(classify_navigation(&Users, &Dl), Some(NavTransition::RightToLeft), "deep drill-in");
		assert_eq!(classify_navigation(&Dl, &Users), Some(NavTransition::LeftToRight), "going up to parent/ancestor");
		assert_eq!(classify_navigation(&Dl, &Other), Some(NavTransition::BottomToTop), "unrelated drive/sidebar jump");
		assert_eq!(classify_navigation(&Location::Home, &Me), Some(NavTransition::BottomToTop));

		let S1 = Location::Search { root: PathBuf::from(r"C:\Users"), query: "a".into() };
		let S2 = Location::Search { root: PathBuf::from(r"C:\Users"), query: "ab".into() };
		assert_eq!(classify_navigation(&S1, &S2), None, "typing in search must not re-trigger slide");

	}
}

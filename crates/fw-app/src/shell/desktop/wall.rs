use std::path::PathBuf;
use std::sync::Arc;

use fw_core::desktop::geom::{Rect, Rgb, Size};
use fw_core::desktop::placement::TileAnchor;
use fw_core::desktop::wallpaper::{MonitorWallpaper, Source, Wallpaper};
use fw_win::desktop::render::{ImageDecoder, RenderOptions, render_all};
use fw_win::desktop::wallcache::DiskCache;
use fw_win::desktop::wallpaper::DiskStamper;
use fw_win::thumbs::Bgra;

pub const CACHE_ENTRIES: usize = 6;

pub fn for_canvas(Wp: &Wallpaper, Canvas: usize, size: Size) -> Wallpaper {
	for_canvas_with(Wp, Canvas, size, &|_| true)
}

fn for_canvas_with(Wp: &Wallpaper, Canvas: usize, size: Size, Readable: &dyn Fn(&std::path::Path) -> bool) -> Wallpaper {

	let Picture = Wp.pictures_with(Readable).get(Canvas).cloned().flatten();
	let Device = Wp.monitors.get(Canvas).map(|M| M.device.clone()).unwrap_or_default();
	Wallpaper {
		source: Source::DesktopWallpaperCom,
		monitors: vec![MonitorWallpaper { device: Device, rect: Rect::from_size(0, 0, size.w, size.h), picture: Picture }],
		per_desktop: Vec::new(),
		..Wp.clone()
	}

}

fn monitor_index(Wp: &Wallpaper, TargetRect: Rect, TargetDevice: &str, FallbackCanvas: usize) -> Option<usize> {

	if Wp.monitors.is_empty() {
		return None;
	}
	Wp.monitors
		.iter()
		.position(|M| M.rect == TargetRect)
		.or_else(|| (!TargetDevice.is_empty()).then(|| Wp.monitors.iter().position(|M| M.device.eq_ignore_ascii_case(TargetDevice))).flatten())
		.or_else(|| (FallbackCanvas < Wp.monitors.len()).then_some(FallbackCanvas))

}

pub fn same_for_monitor(A: &Wallpaper, B: &Wallpaper, TargetRect: Rect, TargetDevice: &str, FallbackCanvas: usize, Cover: bool) -> bool {

	if A.position != B.position || A.background != B.background || A.kind != B.kind {
		return false;
	}
	let IdxA = if Cover { monitor_index(A, TargetRect, TargetDevice, FallbackCanvas) } else { (FallbackCanvas < A.monitors.len()).then_some(FallbackCanvas) };
	let IdxB = if Cover { monitor_index(B, TargetRect, TargetDevice, FallbackCanvas) } else { (FallbackCanvas < B.monitors.len()).then_some(FallbackCanvas) };
	let PicA = IdxA.and_then(|I| A.pictures().get(I).cloned().flatten());
	let PicB = IdxB.and_then(|I| B.pictures().get(I).cloned().flatten());
	if PicA != PicB {
		return false;
	}
	if Cover && (A.position == fw_core::desktop::placement::Position::Span || A.position == fw_core::desktop::placement::Position::Tile) {
		let mut Ma: Vec<_> = A.monitors.iter().map(|M| (&M.device, M.rect)).collect();
		let mut Mb: Vec<_> = B.monitors.iter().map(|M| (&M.device, M.rect)).collect();
		Ma.sort_by_key(|M| (M.1.left, M.1.top, M.0));
		Mb.sort_by_key(|M| (M.1.left, M.1.top, M.0));
		return Ma == Mb;
	}
	true

}

pub fn keep_rendered(A: &Wallpaper, B: &Wallpaper, TargetRect: Rect, TargetDevice: &str, FallbackCanvas: usize, Cover: bool, Rewritten: bool) -> bool {
	!Rewritten && same_for_monitor(A, B, TargetRect, TargetDevice, FallbackCanvas, Cover)
}

pub fn for_cover(Wp: &Wallpaper, TargetRect: Rect, TargetDevice: &str, FallbackCanvas: usize) -> Option<(Wallpaper, usize)> {
	for_cover_with(Wp, TargetRect, TargetDevice, FallbackCanvas, &|_| true)
}

fn for_cover_with(Wp: &Wallpaper, TargetRect: Rect, TargetDevice: &str, FallbackCanvas: usize, Readable: &dyn Fn(&std::path::Path) -> bool) -> Option<(Wallpaper, usize)> {

	let Idx = monitor_index(Wp, TargetRect, TargetDevice, FallbackCanvas)?;
	let Pics = Wp.pictures_with(Readable);
	let Monitors: Vec<MonitorWallpaper> = Wp
		.monitors
		.iter()
		.enumerate()
		.map(|(I, M)| MonitorWallpaper { picture: Pics.get(I).cloned().flatten(), ..M.clone() })
		.collect();
	let Resolved = Wallpaper {
		source: Source::DesktopWallpaperCom,
		monitors: Monitors,
		per_desktop: Vec::new(),
		..Wp.clone()
	};
	Some((Resolved, Idx))

}

pub struct Rendered {
	pub bitmap: Arc<Bgra>,
	pub background: Rgb,
	pub note: Option<String>,
}

pub fn render(Wp: &Wallpaper, Canvas: usize, size: Size, CacheDir: Option<PathBuf>) -> Rendered {

	let One = for_canvas_with(Wp, Canvas, size, &|P| P.exists());
	let Cache = CacheDir.map(|D| DiskCache::new(D, CACHE_ENTRIES));
	let mut Out = render_all(&One, &RenderOptions { anchor: TileAnchor::Monitor, cache: Cache.as_ref() }, &ImageDecoder, &DiskStamper);
	let M = Out.pop().expect("one monitor, one bitmap");
	Rendered { bitmap: M.bitmap, background: One.background, note: M.note }

}

pub fn render_cover(Wp: &Wallpaper, TargetRect: Rect, TargetDevice: &str, FallbackCanvas: usize, size: Size, CacheDir: Option<PathBuf>) -> Rendered {

	let Some((Resolved, Idx)) = for_cover_with(Wp, TargetRect, TargetDevice, FallbackCanvas, &|P| P.exists()) else {
		return render(Wp, FallbackCanvas, size, CacheDir);
	};
	let Cache = CacheDir.map(|D| DiskCache::new(D, CACHE_ENTRIES));
	let mut Out = render_all(&Resolved, &RenderOptions { anchor: TileAnchor::VirtualScreen, cache: Cache.as_ref() }, &ImageDecoder, &DiskStamper);
	if Idx < Out.len() && (Out[Idx].bitmap.width, Out[Idx].bitmap.height) == (size.w, size.h) {
		let M = Out.swap_remove(Idx);
		return Rendered { bitmap: M.bitmap, background: Resolved.background, note: M.note };
	}
	render(&Resolved, Idx, size, None)

}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_core::desktop::placement::Position;
	use fw_core::desktop::wallpaper::BackgroundKind;

	fn wp(Pictures: [Option<&str>; 2]) -> Wallpaper {
		Wallpaper {
			source: Source::Registry,
			monitors: vec![
				MonitorWallpaper { device: "A".into(), rect: Rect::new(0, 0, 2560, 1440), picture: Pictures[0].map(PathBuf::from) },
				MonitorWallpaper { device: "B".into(), rect: Rect::new(2560, -618, 4000, 1942), picture: Pictures[1].map(PathBuf::from) },
			],
			position: Position::Fit,
			position_assumed: false,
			background: Rgb(195, 0, 82),
			kind: BackgroundKind::Picture,
			slideshow: None,
			per_desktop: Vec::new(),
		}
	}

	#[test]
	fn the_canvas_gets_its_own_monitors_picture_in_a_rectangle_of_the_shown_size() {

		let W = wp([Some(r"C:\a.png"), Some(r"C:\b.png")]);
		let One = for_canvas(&W, 1, Size::new(720, 1280));
		assert_eq!(One.monitors.len(), 1);
		assert_eq!(One.monitors[0].picture, Some(PathBuf::from(r"C:\b.png")));
		assert_eq!(One.monitors[0].rect, Rect::new(0, 0, 720, 1280), "no negative origin: the canvas is its own world");
		assert_eq!(One.monitors[0].device, "B");
		assert_eq!((One.position, One.background), (Position::Fit, Rgb(195, 0, 82)), "mode and colour are the system's");
		assert_eq!(for_canvas(&W, 0, Size::new(10, 10)).monitors[0].picture, Some(PathBuf::from(r"C:\a.png")));

	}

	#[test]
	fn no_picture_and_solid_colour_stay_solid() {

		assert_eq!(for_canvas(&wp([None, None]), 0, Size::new(10, 10)).monitors[0].picture, None);
		let mut W = wp([Some(r"C:\a.png"), None]);
		W.kind = BackgroundKind::SolidColor;
		let One = for_canvas(&W, 0, Size::new(10, 10));
		assert_eq!(One.pictures(), vec![None], "a solid colour shows no picture");
		assert_eq!(for_canvas(&W, 9, Size::new(10, 10)).monitors[0].picture, None);

	}

	#[test]
	fn a_virtual_desktops_own_picture_is_resolved_once_and_not_again() {

		use fw_core::desktop::wallpaper::DesktopWallpaperValue;
		let mut W = wp([Some(r"C:\Themes\TranscodedWallpaper"), Some(r"C:\Themes\TranscodedWallpaper")]);
		W.per_desktop = vec![DesktopWallpaperValue { desktop: "{x}".into(), current: true, picture: Some(PathBuf::from(r"C:\original.jpg")) }];
		let One = for_canvas(&W, 0, Size::new(10, 10));
		assert_eq!(One.monitors[0].picture, Some(PathBuf::from(r"C:\original.jpg")), "the original, not the transcoded copy");
		assert!(One.per_desktop.is_empty());
		assert_eq!(One.pictures(), vec![Some(PathBuf::from(r"C:\original.jpg"))]);

	}

	#[test]
	fn rendering_a_missing_picture_gives_the_colour_and_says_why() {

		let W = wp([Some(r"C:\definitely\not\there.png"), None]);
		let R = render(&W, 0, Size::new(8, 6), None);
		assert_eq!((R.bitmap.width, R.bitmap.height), (8, 6));
		assert_eq!(&R.bitmap.data[..4], &[82, 0, 195, 255], "BGRA of the background colour");
		assert!(R.note.is_some());
		assert_eq!(R.background, Rgb(195, 0, 82));

	}

	#[test]
	fn rendering_a_real_picture_fills_the_shown_rectangle() {

		let Dir = std::env::temp_dir().join(format!("fw-deskwall-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Pic = Dir.join("red.png");
		image::RgbaImage::from_pixel(40, 20, image::Rgba([255, 0, 0, 255])).save_with_format(&Pic, image::ImageFormat::Png).unwrap();
		let mut W = wp([None, None]);
		W.monitors[0].picture = Some(Pic.clone());
		W.position = Position::Stretch;
		let Cache = Dir.join("cache");
		let R = render(&W, 0, Size::new(16, 12), Some(Cache.clone()));
		assert_eq!((R.bitmap.width, R.bitmap.height), (16, 12));
		assert_eq!(&R.bitmap.data[..4], &[0, 0, 255, 255], "red, as BGRA");
		assert!(R.note.is_none());
		let Again = render(&W, 0, Size::new(16, 12), Some(Cache));
		assert_eq!(Again.bitmap.data, R.bitmap.data);
		let _ = std::fs::remove_dir_all(Dir);

	}

	#[test]
	fn cover_mode_preserves_virtual_screen_and_matches_monitor_by_rect_or_device() {

		let mut W = wp([Some(r"C:\a.png"), Some(r"C:\b.png")]);
		W.position = Position::Span;
		let (Resolved, Idx) = for_cover(&W, Rect::new(2560, -618, 4000, 1942), "B", 0).unwrap();
		assert_eq!(Idx, 1, "matched by rect even when fallback_canvas is 0");
		assert_eq!(Resolved.monitors.len(), 2);
		assert_eq!(Resolved.monitors[0].rect, Rect::new(0, 0, 2560, 1440));
		assert_eq!(Resolved.monitors[1].rect, Rect::new(2560, -618, 4000, 1942));

		let (_, IdxDev) = for_cover(&W, Rect::new(1, 2, 3, 4), "b", 0).unwrap();
		assert_eq!(IdxDev, 1, "falls back to case-insensitive device match");

	}

	#[test]
	fn cover_mode_span_renders_distinct_slices_across_monitors() {

		let Dir = std::env::temp_dir().join(format!("fw-deskwall-span-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let Pic = Dir.join("split.png");
		let mut Img = image::RgbaImage::new(20, 10);
		for Y in 0..10 {
			for X in 0..20 {
				let Px = if X < 10 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 255]) };
				Img.put_pixel(X, Y, Px);
			}
		}
		Img.save_with_format(&Pic, image::ImageFormat::Png).unwrap();
		let W = Wallpaper {
			source: Source::DesktopWallpaperCom,
			monitors: vec![
				MonitorWallpaper { device: "A".into(), rect: Rect::new(0, 0, 10, 10), picture: Some(Pic.clone()) },
				MonitorWallpaper { device: "B".into(), rect: Rect::new(10, 0, 20, 10), picture: Some(Pic) },
			],
			position: Position::Span,
			position_assumed: false,
			background: Rgb(0, 0, 0),
			kind: BackgroundKind::Picture,
			slideshow: None,
			per_desktop: Vec::new(),
		};
		let Left = render_cover(&W, Rect::new(0, 0, 10, 10), "A", 0, Size::new(10, 10), None);
		let Right = render_cover(&W, Rect::new(10, 0, 20, 10), "B", 1, Size::new(10, 10), None);
		assert_eq!(&Left.bitmap.data[..4], &[0, 0, 255, 255], "left half is red in BGRA");
		assert_eq!(&Right.bitmap.data[..4], &[255, 0, 0, 255], "right half is blue in BGRA");
		let _ = std::fs::remove_dir_all(Dir);

	}

	#[test]
	fn same_for_monitor_handles_reordered_monitors_and_per_monitor_changes() {

		let mut A = wp([Some(r"C:\a.png"), Some(r"C:\b.png")]);
		A.position = Position::Fill;
		let mut Reordered = A.clone();
		Reordered.monitors.reverse();
		let RectB = Rect::new(2560, -618, 4000, 1942);
		assert!(same_for_monitor(&A, &Reordered, RectB, "B", 1, true));

		let mut ChangedOther = wp([Some(r"C:\changed_primary.png"), Some(r"C:\b.png")]);
		ChangedOther.position = Position::Fill;
		assert!(same_for_monitor(&A, &ChangedOther, RectB, "B", 1, true), "unrelated monitor change leaves secondary fill intact");

		let mut ChangedSelf = wp([Some(r"C:\a.png"), Some(r"C:\new_b.png")]);
		ChangedSelf.position = Position::Fill;
		assert!(!same_for_monitor(&A, &ChangedSelf, RectB, "B", 1, true));

	}

	#[test]
	fn in_place_rewrite_invalidates_rendered_wallpaper_even_with_same_path() {

		let mut A = wp([Some(r"C:\ActiveBackground.jpg"), Some(r"C:\b.png")]);
		A.position = Position::Fill;
		let RectA = Rect::new(0, 0, 2560, 1440);
		assert!(keep_rendered(&A, &A, RectA, "A", 0, true, false));
		assert!(!keep_rendered(&A, &A, RectA, "A", 0, true, true));

	}
}

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use image::imageops::{self, FilterType};
use image::{ImageBuffer, Rgba};
use fw_core::desktop::cover::bare::{Backdrop, backdrop_for};
use fw_core::desktop::geom::{Rect, Rgb, Size, virtual_screen};
use fw_core::desktop::placement::{Plan, TileAnchor, plan};
use fw_core::desktop::wallpaper::{CacheKey, Stamper, Wallpaper};

use super::wallcache::DiskCache;
use crate::thumbs::Bgra;

pub trait Decoder {
	fn decode(&self, path: &Path) -> anyhow::Result<Bgra>;
}

pub struct ImageDecoder;

impl Decoder for ImageDecoder {
	fn decode(&self, path: &Path) -> anyhow::Result<Bgra> {

		let d = crate::look::decode::decode_full(path, 16384)?;
		let (First, _) = d.frames.into_iter().next().ok_or_else(|| anyhow::anyhow!("no frame"))?;
		Ok(First)

	}
}

fn fill(W: u32, H: u32, Bg: Rgb) -> Bgra {

	let mut Data = vec![0u8; W as usize * H as usize * 4];
	for Px in Data.as_chunks_mut::<4>().0.iter_mut() {
		*Px = [Bg.2, Bg.1, Bg.0, 255];
	}
	Bgra { width: W, height: H, data: Data }

}

#[inline]
fn blend(Dst: &mut [u8], Src: &[u8]) {

	let a = Src[3] as u32;
	if a == 255 {
		Dst.copy_from_slice(&[Src[0], Src[1], Src[2], 255]);
	} else if a > 0 {
		for I in 0..3 {
			Dst[I] = ((Src[I] as u32 * a + Dst[I] as u32 * (255 - a) + 127) / 255) as u8;
		}
		Dst[3] = 255;
	}

}

fn blit(Canvas: &mut Bgra, Pic: &Bgra, X: i32, Y: i32) {

	let (Cw, Ch, Pw, Ph) = (Canvas.width, Canvas.height, Pic.width, Pic.height);
	let X0 = (-X).max(0);
	let X1 = (Cw as i32 - X).min(Pw as i32);
	if X1 <= X0 {
		return;
	}
	for Py in 0..Ph as i32 {
		let Cy = Y + Py;
		if Cy < 0 || Cy >= Ch as i32 {
			continue;
		}
		let RowS = Py as usize * Pw as usize * 4;
		let RowD = Cy as usize * Cw as usize * 4;
		let Flush = |Canvas: &mut Bgra, From: i32, To: i32| {
			let (S, d, N) = (RowS + From as usize * 4, RowD + (X + From) as usize * 4, (To - From) as usize * 4);
			Canvas.data[d..d + N].copy_from_slice(&Pic.data[S..S + N]);
		};
		let mut RunStart: Option<i32> = None;
		for Px in X0..X1 {
			let S = RowS + Px as usize * 4;
			if Pic.data[S + 3] == 255 {
				RunStart.get_or_insert(Px);
			} else {
				if let Some(From) = RunStart.take() {
					Flush(Canvas, From, Px);
				}
				let d = RowD + (X + Px) as usize * 4;
				blend(&mut Canvas.data[d..d + 4], &Pic.data[S..S + 4]);
			}
		}
		if let Some(From) = RunStart {
			Flush(Canvas, From, X1);
		}
	}

}

fn scale_crop(Pic: &Bgra, Src: Rect, W: u32, H: u32) -> Vec<u8> {

	let (Sw, Sh) = (Src.width().max(1) as u32, Src.height().max(1) as u32);
	if (Sw, Sh) == (W, H) {
		let mut Out = Vec::with_capacity(W as usize * H as usize * 4);
		for Row in 0..H {
			let Start = (((Src.top as u32 + Row) * Pic.width + Src.left as u32) * 4) as usize;
			Out.extend_from_slice(&Pic.data[Start..Start + W as usize * 4]);
		}
		return Out;
	}
	match scale_crop_wic(Pic, Src, W, H) {
		Ok(V) => V,
		Err(E) => {
			log::debug!("WIC scaling failed ({E}); using the image crate");
			scale_crop_image(Pic, Src, W, H)
		}
	}

}

fn ensure_mta() {

	use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
	thread_local! {
		static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
	}
	DONE.with(|d| {
		if !d.get() {
			let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
			d.set(true);
		}
	});

}

fn scale_crop_wic(Pic: &Bgra, Src: Rect, W: u32, H: u32) -> windows::core::Result<Vec<u8>> {

	use windows::Win32::Graphics::Imaging::*;
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
	ensure_mta();
	unsafe {
		let F: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
		let Bmp = F.CreateBitmapFromMemory(Pic.width, Pic.height, &GUID_WICPixelFormat32bppBGRA, Pic.width * 4, &Pic.data)?;
		let Clip = F.CreateBitmapClipper()?;
		Clip.Initialize(&Bmp, &WICRect { X: Src.left, Y: Src.top, Width: Src.width(), Height: Src.height() })?;
		let Sc = F.CreateBitmapScaler()?;
		Sc.Initialize(&Clip, W, H, WICBitmapInterpolationModeHighQualityCubic)?;
		let mut Out = vec![0u8; W as usize * H as usize * 4];
		Sc.CopyPixels(std::ptr::null(), W * 4, &mut Out)?;
		Ok(Out)
	}

}

fn scale_crop_image(Pic: &Bgra, Src: Rect, W: u32, H: u32) -> Vec<u8> {

	let (Sw, Sh) = (Src.width().max(1) as u32, Src.height().max(1) as u32);
	let Buf = ImageBuffer::<Rgba<u8>, &[u8]>::from_raw(Pic.width, Pic.height, &Pic.data[..]).expect("pixel buffer size");
	let View = imageops::crop_imm(&Buf, Src.left as u32, Src.top as u32, Sw, Sh);
	let Filter = if W < Sw || H < Sh { FilterType::Lanczos3 } else { FilterType::CatmullRom };
	imageops::resize(&*View, W, H, Filter).into_raw()

}

pub fn compose(Picture: Option<&Bgra>, plan: &Plan, Bg: Rgb) -> Bgra {

	let (W, H) = (plan.target.w, plan.target.h);
	let mut Canvas = fill(W, H, Bg);
	if let (Some(Pic), true) = (Picture, plan.has_picture()) {
		if let Some((Ox, Oy)) = plan.tile {
			let (Pw, Ph) = (Pic.width.max(1) as i32, Pic.height.max(1) as i32);
			let mut Y = Oy;
			while Y < H as i32 {
				let mut X = Ox;
				while X < W as i32 {
					blit(&mut Canvas, Pic, X, Y);
					X += Pw;
				}
				Y += Ph;
			}
		} else {
			let (Dw, Dh) = (plan.dst.width() as u32, plan.dst.height() as u32);
			let Scaled = Bgra { width: Dw, height: Dh, data: scale_crop(Pic, plan.src, Dw, Dh) };
			blit(&mut Canvas, &Scaled, plan.dst.left, plan.dst.top);
		}
	}
	Canvas

}

#[derive(Clone)]
pub struct MonitorBitmap {
	pub device: String,
	pub rect: Rect,
	pub bitmap: std::sync::Arc<Bgra>,
	pub from_cache: bool,
	pub note: Option<String>,
}

pub struct RenderOptions<'a> {
	pub anchor: TileAnchor,
	pub cache: Option<&'a DiskCache>,
}

pub fn render_all(Wp: &Wallpaper, Opts: &RenderOptions, Decoder: &dyn Decoder, Stamper: &dyn Stamper) -> Vec<MonitorBitmap> {

	let Rects: Vec<Rect> = Wp.monitors.iter().map(|m| m.rect).collect();
	let Vs = virtual_screen(&Rects);
	let mut Out: Vec<Option<MonitorBitmap>> = (0..Wp.monitors.len()).map(|_| None).collect();
	let solid = |I: usize, Note: Option<String>| {
		let m = &Wp.monitors[I];
		let P = Plan::solid(m.rect.size());
		MonitorBitmap { device: m.device.clone(), rect: m.rect, bitmap: std::sync::Arc::new(compose(None, &P, Wp.background)), from_cache: false, note: Note }
	};

	let stamps: std::cell::RefCell<BTreeMap<PathBuf, Option<fw_core::desktop::wallpaper::FileStamp>>> = Default::default();
	let StampOf = |P: &Path| *stamps.borrow_mut().entry(P.to_path_buf()).or_insert_with(|| Stamper.stamp(P));
	let mut ByPath: BTreeMap<PathBuf, Vec<usize>> = BTreeMap::new();
	for (I, Slot) in Out.iter_mut().enumerate() {
		let Unreadable: std::cell::RefCell<Option<PathBuf>> = Default::default();
		match backdrop_for(Wp, I, &|P| {
			let IsOk = StampOf(P).is_some();
			*Unreadable.borrow_mut() = (!IsOk).then(|| P.to_path_buf());
			IsOk
		}) {
			Backdrop::Picture { path, .. } => ByPath.entry(path).or_default().push(I),
			Backdrop::Colour(_) => *Slot = Some(solid(I, Unreadable.take().map(|P| format!("the picture file is missing: {}", P.display())))),
		}
	}
	for (path, Monitors) in ByPath {
		let Some(Stamp) = StampOf(&path) else { continue };
		let KeyOf = |I: usize| CacheKey::new(&path, Stamp, Wp.monitors[I].rect, Vs, Wp.position, Wp.background, Opts.anchor);
		let mut Misses = Vec::new();
		for &I in &Monitors {
			match Opts.cache.and_then(|C| C.get(&KeyOf(I))) {
				Some(B) if (B.width, B.height) == (Wp.monitors[I].rect.width() as u32, Wp.monitors[I].rect.height() as u32) => {
					Out[I] = Some(MonitorBitmap { device: Wp.monitors[I].device.clone(), rect: Wp.monitors[I].rect, bitmap: std::sync::Arc::new(B), from_cache: true, note: None });
				}
				_ => Misses.push(I),
			}
		}
		if Misses.is_empty() {
			continue;
		}
		match Decoder.decode(&path) {
			Ok(Pic) => {
				for I in Misses {
					let P = plan(Wp.position, Size::new(Pic.width, Pic.height), Wp.monitors[I].rect, Vs, Opts.anchor);
					let Bmp = compose(Some(&Pic), &P, Wp.background);
					if let Some(C) = Opts.cache
						&& let Err(E) = C.put(&KeyOf(I), &Bmp)
					{
						log::debug!("wallpaper cache not written: {E}");
					}
					Out[I] = Some(MonitorBitmap { device: Wp.monitors[I].device.clone(), rect: Wp.monitors[I].rect, bitmap: std::sync::Arc::new(Bmp), from_cache: false, note: None });
				}
			}
			Err(E) => {
				for I in Misses {
					Out[I] = Some(solid(I, Some(format!("the picture could not be decoded: {E:#}"))));
				}
			}
		}
	}
	Out.into_iter().map(|O| O.expect("every monitor has a bitmap")).collect()

}

pub fn spawn(Wp: Wallpaper, Anchor: TileAnchor, Cache: Option<DiskCache>, Done: impl FnOnce(Vec<MonitorBitmap>) + Send + 'static) -> std::io::Result<std::thread::JoinHandle<()>> {
	std::thread::Builder::new().name("fw-wallpaper".into()).spawn(move || {
		unsafe {
			use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
			let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
		}
		let R = render_all(&Wp, &RenderOptions { anchor: Anchor, cache: Cache.as_ref() }, &ImageDecoder, &super::wallpaper::DiskStamper);
		Done(R);
	})
}

#[cfg(test)]
#[allow(clippy::chunks_exact_to_as_chunks)]
mod tests {
	use fw_core::desktop::wallpaper::BackgroundKind;
	use super::*;
	use fw_core::desktop::placement::Position;
	use fw_core::desktop::wallpaper::{FileStamp, MonitorWallpaper, Source};
	use std::cell::{Cell, RefCell};

	const RED: [u8; 4] = [0, 0, 255, 255];
	const BLUE: [u8; 4] = [255, 0, 0, 255];
	const BG: Rgb = Rgb(10, 20, 30);
	const BG_PX: [u8; 4] = [30, 20, 10, 255];

	fn solid(W: u32, H: u32, Px: [u8; 4]) -> Bgra {
		Bgra { width: W, height: H, data: Px.repeat(W as usize * H as usize) }
	}
	fn halves(W: u32, H: u32) -> Bgra {

		let mut d = Vec::new();
		for _ in 0..H {
			for X in 0..W {
				d.extend(if X < W / 2 { RED } else { BLUE });
			}
		}
		Bgra { width: W, height: H, data: d }

	}
	fn px(B: &Bgra, X: u32, Y: u32) -> [u8; 4] {

		let I = ((Y * B.width + X) * 4) as usize;
		B.data[I..I + 4].try_into().unwrap()

	}
	fn p(Mode: Position, Pic: &Bgra, Mon: Rect) -> Plan {
		plan(Mode, Size::new(Pic.width, Pic.height), Mon, Mon, TileAnchor::VirtualScreen)
	}
	const M100: Rect = Rect::new(0, 0, 100, 100);

	#[test]
	fn fit_draws_bars_in_the_background_colour() {

		let Pic = solid(40, 20, RED);
		let B = compose(Some(&Pic), &p(Position::Fit, &Pic, M100), BG);
		assert_eq!((B.width, B.height), (100, 100));
		assert_eq!(px(&B, 50, 10), BG_PX);
		assert_eq!(px(&B, 50, 24), BG_PX);
		assert_eq!(px(&B, 50, 25), RED);
		assert_eq!(px(&B, 0, 50), RED);
		assert_eq!(px(&B, 99, 74), RED);
		assert_eq!(px(&B, 50, 75), BG_PX);
		assert_eq!(px(&B, 50, 90), BG_PX);

	}

	#[test]
	fn center_leaves_the_surroundings_alone() {

		let Pic = solid(4, 4, BLUE);
		let B = compose(Some(&Pic), &p(Position::Center, &Pic, Rect::new(0, 0, 10, 10)), BG);
		assert_eq!(px(&B, 3, 3), BLUE);
		assert_eq!(px(&B, 6, 6), BLUE);
		assert_eq!(px(&B, 2, 3), BG_PX);
		assert_eq!(px(&B, 7, 6), BG_PX);
		assert_eq!(px(&B, 0, 0), BG_PX);
		let Big = halves(20, 10);
		let B = compose(Some(&Big), &p(Position::Center, &Big, Rect::new(0, 0, 10, 10)), BG);
		assert_eq!((px(&B, 0, 0), px(&B, 4, 0), px(&B, 5, 0), px(&B, 9, 9)), (RED, RED, BLUE, BLUE));

	}

	#[test]
	fn fill_crops_exactly_without_resampling_at_one_to_one() {

		let Pic = halves(20, 10);
		let B = compose(Some(&Pic), &p(Position::Fill, &Pic, M100.intersect(&Rect::new(0, 0, 10, 10))), BG);
		assert_eq!((px(&B, 0, 0), px(&B, 4, 0), px(&B, 5, 0), px(&B, 9, 0)), (RED, RED, BLUE, BLUE));

	}

	#[test]
	fn stretch_and_a_solid_picture_survive_any_scaling() {

		let Pic = solid(7, 3, RED);
		let B = compose(Some(&Pic), &p(Position::Stretch, &Pic, M100), BG);
		assert!(B.data.chunks_exact(4).all(|c| c == RED), "a solid picture stays solid through Lanczos");
		let Small = solid(1000, 500, BLUE);
		let B = compose(Some(&Small), &p(Position::Fill, &Small, M100), BG);
		assert!(B.data.chunks_exact(4).all(|c| c == BLUE), "also when shrinking");

	}

	#[test]
	fn tile_repeats_from_the_given_origin() {

		let Pic = Bgra { width: 2, height: 2, data: [RED, BLUE, BLUE, RED].concat() };
		let Mon = Rect::new(0, 0, 5, 5);
		let plan = Plan { target: Size::new(5, 5), src: Rect::new(0, 0, 2, 2), dst: Rect::new(0, 0, 5, 5), bars: vec![], tile: Some((-1, -1)) };
		let B = compose(Some(&Pic), &plan, BG);
		for Y in 0..5u32 {
			for X in 0..5u32 {
				let (Tx, Ty) = ((X + 1) % 2, (Y + 1) % 2);
				let Want = if Tx == Ty { RED } else { BLUE };
				assert_eq!(px(&B, X, Y), Want, "({X},{Y})");
			}
		}
		let Pl = plan_for_tile(&Pic, Mon);
		assert_eq!(Pl.tile, Some((0, 0)));

	}
	fn plan_for_tile(Pic: &Bgra, Mon: Rect) -> Plan {
		plan(Position::Tile, Size::new(Pic.width, Pic.height), Mon, Mon, TileAnchor::VirtualScreen)
	}

	#[test]
	fn a_transparent_picture_shows_the_background_through() {

		let Pic = Bgra { width: 2, height: 1, data: [[1, 2, 3, 0], [200, 100, 50, 255]].concat() };
		let plan = Plan { target: Size::new(2, 1), src: Rect::new(0, 0, 2, 1), dst: Rect::new(0, 0, 2, 1), bars: vec![], tile: None };
		let B = compose(Some(&Pic), &plan, BG);
		assert_eq!(px(&B, 0, 0), BG_PX);
		assert_eq!(px(&B, 1, 0), [200, 100, 50, 255]);
		let Half = Bgra { width: 1, height: 1, data: vec![0, 0, 0, 128] };
		let plan = Plan { target: Size::new(1, 1), src: Rect::new(0, 0, 1, 1), dst: Rect::new(0, 0, 1, 1), bars: vec![], tile: None };
		let B = compose(Some(&Half), &plan, Rgb(200, 200, 200));
		assert_eq!(px(&B, 0, 0)[0], 100, "(0*128 + 200*127 + 127) / 255");
		assert_eq!(px(&B, 0, 0)[3], 255);

	}

	#[test]
	fn a_span_across_two_monitors_joins_up() {

		let Left = Rect::new(0, 0, 10, 10);
		let Right = Rect::new(10, 0, 20, 10);
		let Pic = halves(20, 10);
		let Pl = plan_all_for(&Pic, &[Left, Right]);
		let a = compose(Some(&Pic), &Pl[0], BG);
		let C = compose(Some(&Pic), &Pl[1], BG);
		assert!(a.data.chunks_exact(4).all(|x| x == RED));
		assert!(C.data.chunks_exact(4).all(|x| x == BLUE));

	}
	fn plan_all_for(Pic: &Bgra, Mons: &[Rect]) -> Vec<Plan> {
		fw_core::desktop::placement::plan_all(Position::Span, Size::new(Pic.width, Pic.height), Mons, TileAnchor::VirtualScreen)
	}

	#[test]
	fn opaque_runs_and_translucent_pixels_in_one_row_blit_correctly() {

		let Row = Bgra { width: 5, height: 1, data: [[1, 1, 1, 255], [100, 100, 100, 128], [2, 2, 2, 255], [9, 9, 9, 0], [3, 3, 3, 255]].concat() };
		let Pixels = |B: &Bgra| -> Vec<[u8; 4]> { B.data.chunks_exact(4).map(|C| C.try_into().unwrap()).collect() };
		let mut Canvas = fill(5, 1, Rgb(200, 200, 200));
		blit(&mut Canvas, &Row, 0, 0);
		assert_eq!(Pixels(&Canvas), [[1, 1, 1, 255], [150, 150, 150, 255], [2, 2, 2, 255], [200, 200, 200, 255], [3, 3, 3, 255]]);
		let mut Canvas = fill(3, 1, Rgb(0, 0, 0));
		blit(&mut Canvas, &Row, -1, 0);
		assert_eq!(Pixels(&Canvas), [[50, 50, 50, 255], [2, 2, 2, 255], [0, 0, 0, 255]]);
		let mut Canvas = fill(3, 1, Rgb(7, 7, 7));
		blit(&mut Canvas, &Row, 10, 0);
		blit(&mut Canvas, &Row, -10, 0);
		blit(&mut Canvas, &Row, 0, 4);
		assert!(Pixels(&Canvas).iter().all(|C| *C == [7, 7, 7, 255]));

	}

	#[test]
	fn the_wic_scaler_and_the_image_crate_agree() {

		let mut Data = Vec::new();
		for _ in 0..32 {
			for X in 0..64u32 {
				let V = (X * 4) as u8;
				Data.extend([V, 255 - V, 128, 255]);
			}
		}
		let Pic = Bgra { width: 64, height: 32, data: Data };
		for (Src, W, H) in [(Rect::new(0, 0, 64, 32), 16, 8), (Rect::new(8, 4, 40, 20), 64, 32), (Rect::new(0, 0, 64, 32), 100, 50)] {
			let a = scale_crop_wic(&Pic, Src, W, H).expect("WIC is available");
			let B = scale_crop_image(&Pic, Src, W, H);
			assert_eq!((a.len(), B.len()), (W as usize * H as usize * 4, W as usize * H as usize * 4));
			let Row = (H / 2) as usize * W as usize * 4;
			for X in (W as usize / 8)..(W as usize * 7 / 8) {
				for C in 0..3 {
					let (P, Q) = (a[Row + X * 4 + C] as i32, B[Row + X * 4 + C] as i32);
					assert!((P - Q).abs() <= 12, "{Src:?} -> {W}x{H}, column {X}, channel {C}: wic {P} vs image {Q}");
				}
				assert_eq!(a[Row + X * 4 + 3], 255);
			}
		}

	}

	#[test]
	fn the_scaling_worker_is_not_a_single_threaded_apartment() {

		let T = std::thread::spawn(|| {
			use windows::Win32::System::Com::{APTTYPE, APTTYPE_MAINSTA, APTTYPE_MTA, APTTYPE_NA, APTTYPE_STA, CoGetApartmentType};
			let Pic = Bgra { width: 8, height: 8, data: vec![200; 8 * 8 * 4] };
			let Out = scale_crop_wic(&Pic, Rect::new(0, 0, 8, 8), 4, 4).expect("WIC is available");
			assert_eq!(Out.len(), 4 * 4 * 4);
			let (mut Kind, mut Qual) = (APTTYPE(0), Default::default());
			unsafe { CoGetApartmentType(&mut Kind, &mut Qual) }.expect("this thread has an apartment");
			assert!(Kind != APTTYPE_STA && Kind != APTTYPE_MAINSTA, "single-threaded apartment: {Kind:?}");
			assert!(Kind == APTTYPE_MTA || Kind == APTTYPE_NA, "{Kind:?}");
		});
		T.join().unwrap();

	}

	#[test]
	fn no_picture_is_the_colour() {

		let B = compose(None, &Plan::solid(Size::new(3, 2)), BG);
		assert!(B.data.chunks_exact(4).all(|c| c == BG_PX) && B.data.len() == 24);

	}

	struct CountingDecoder {
		calls: Cell<u32>,
		pic: Bgra,
		fail: bool,
	}
	impl Decoder for CountingDecoder {
		fn decode(&self, _: &Path) -> anyhow::Result<Bgra> {

			self.calls.set(self.calls.get() + 1);
			if self.fail { anyhow::bail!("not a picture") } else { Ok(self.pic.clone()) }

		}
	}
	struct Stamps(RefCell<BTreeMap<PathBuf, FileStamp>>);
	impl Stamper for Stamps {
		fn stamp(&self, P: &Path) -> Option<FileStamp> {
			self.0.borrow().get(P).copied()
		}
	}

	fn wp(Pics: &[Option<&str>], Mode: Position) -> Wallpaper {
		Wallpaper {
			source: Source::DesktopWallpaperCom,
			monitors: Pics
				.iter()
				.enumerate()
				.map(|(I, P)| MonitorWallpaper { device: format!("M{I}"), rect: Rect::from_size(I as i32 * 100, 0, 100, 50), picture: P.map(PathBuf::from) })
				.collect(),
			position: Mode,
			position_assumed: false,
			background: BG,
			kind: BackgroundKind::Picture,
			slideshow: None,
			per_desktop: vec![],
		}
	}
	fn temp(Tag: &str) -> PathBuf {

		let d = std::env::temp_dir().join(format!("fw-render-{Tag}-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
		std::fs::create_dir_all(&d).unwrap();
		d

	}

	#[test]
	fn one_decode_for_many_monitors_and_none_for_a_second_run() {

		let Dir = temp("pipe");
		let Cache = DiskCache::new(Dir.clone(), 8);
		let Dec = CountingDecoder { calls: Cell::new(0), pic: solid(400, 300, RED), fail: false };
		let stamps = Stamps(RefCell::new([(PathBuf::from(r"D:\a.png"), FileStamp { modified_ms: 10, size: 5 })].into()));
		let W = wp(&[Some(r"D:\a.png"), Some(r"D:\a.png"), None], Position::Fill);
		let Opts = RenderOptions { anchor: TileAnchor::VirtualScreen, cache: Some(&Cache) };
		let R = render_all(&W, &Opts, &Dec, &stamps);
		assert_eq!(R.len(), 3);
		assert_eq!(Dec.calls.get(), 1, "two monitors, one picture, one decode");
		assert!(R[0].bitmap.data.chunks_exact(4).all(|c| c == RED) && !R[0].from_cache);
		assert!(R[2].bitmap.data.chunks_exact(4).all(|c| c == BG_PX), "no picture: the colour");
		assert_eq!((R[1].bitmap.width, R[1].bitmap.height), (100, 50));
		let R2 = render_all(&W, &Opts, &Dec, &stamps);
		assert_eq!(Dec.calls.get(), 1);
		assert!(R2[0].from_cache && R2[1].from_cache && !R2[2].from_cache);
		assert_eq!(R2[0].bitmap.data, R[0].bitmap.data);
		stamps.0.borrow_mut().get_mut(Path::new(r"D:\a.png")).unwrap().modified_ms = 11;
		render_all(&W, &Opts, &Dec, &stamps);
		assert_eq!(Dec.calls.get(), 2);
		let W2 = wp(&[Some(r"D:\a.png")], Position::Fit);
		render_all(&W2, &Opts, &Dec, &stamps);
		assert_eq!(Dec.calls.get(), 3);
		render_all(&W2, &Opts, &Dec, &stamps);
		assert_eq!(Dec.calls.get(), 3);
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_missing_or_broken_picture_is_a_solid_colour_with_a_note() {

		let Dec = CountingDecoder { calls: Cell::new(0), pic: solid(1, 1, RED), fail: true };
		let stamps = Stamps(RefCell::new([(PathBuf::from(r"D:\bad.png"), FileStamp { modified_ms: 1, size: 1 })].into()));
		let R = render_all(&wp(&[Some(r"D:\bad.png"), Some(r"D:\gone.png")], Position::Fill), &RenderOptions { anchor: TileAnchor::Monitor, cache: None }, &Dec, &stamps);
		assert!(R[0].note.as_deref().is_some_and(|n| n.contains("could not be decoded")));
		assert!(R[1].note.as_deref().is_some_and(|n| n.contains("missing")));
		assert_eq!(Dec.calls.get(), 1, "the missing file is not even opened");
		assert!(R.iter().all(|m| m.bitmap.data.chunks_exact(4).all(|c| c == BG_PX)));

	}

	#[test]
	fn a_solid_colour_background_draws_no_picture() {

		let Dec = CountingDecoder { calls: Cell::new(0), pic: solid(1, 1, RED), fail: false };
		let mut W = wp(&[Some(r"D:\a.png")], Position::Fill);
		W.kind = BackgroundKind::SolidColor;
		let R = render_all(&W, &RenderOptions { anchor: TileAnchor::Monitor, cache: None }, &Dec, &Stamps(RefCell::new(BTreeMap::new())));
		assert_eq!(Dec.calls.get(), 0);
		assert!(R[0].bitmap.data.chunks_exact(4).all(|c| c == BG_PX));

	}

	#[test]
	fn the_real_decoder_reads_an_extensionless_png_and_a_jpeg_by_their_bytes() {

		let Dir = temp("real");
		let mut Img = image::RgbaImage::new(8, 4);
		for (X, _, P) in Img.enumerate_pixels_mut() {
			*P = if X < 4 { image::Rgba([255, 0, 0, 255]) } else { image::Rgba([0, 0, 255, 255]) };
		}
		let Png = Dir.join("TranscodedWallpaper");
		Img.save_with_format(&Png, image::ImageFormat::Png).unwrap();
		let B = ImageDecoder.decode(&Png).unwrap();
		assert_eq!((B.width, B.height), (8, 4));
		assert_eq!(px(&B, 0, 0), RED);
		assert_eq!(px(&B, 7, 3), BLUE);
		let mut W = wp(&[None], Position::Stretch);
		W.monitors[0].picture = Some(Png.clone());
		W.monitors[0].rect = Rect::new(0, 0, 16, 8);
		let R = render_all(&W, &RenderOptions { anchor: TileAnchor::Monitor, cache: None }, &ImageDecoder, &super::super::wallpaper::DiskStamper);
		assert_eq!(R[0].note, None);
		assert_eq!((px(&R[0].bitmap, 0, 0), px(&R[0].bitmap, 15, 7)), (RED, BLUE));
		let Jpg = Dir.join("looks-like.txt");
		image::DynamicImage::ImageRgba8(Img).to_rgb8().save_with_format(&Jpg, image::ImageFormat::Jpeg).unwrap();
		let B = ImageDecoder.decode(&Jpg).unwrap();
		assert_eq!((B.width, B.height), (8, 4));
		assert!(ImageDecoder.decode(&Dir.join("missing")).is_err());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn spawn_runs_off_the_calling_thread() {

		let (Tx, Rx) = std::sync::mpsc::channel();
		let Me = std::thread::current().id();
		let mut W = wp(&[None], Position::Fill);
		W.monitors[0].picture = None;
		spawn(W, TileAnchor::Monitor, None, move |R| {
			let _ = Tx.send((std::thread::current().id(), R.len()));
		})
		.unwrap();
		let (Tid, N) = Rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
		assert_ne!(Tid, Me);
		assert_eq!(N, 1);

	}
}

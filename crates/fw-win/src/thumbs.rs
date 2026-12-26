use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use crossbeam_channel::{Receiver, Sender};
use parking_lot::Mutex;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
	BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DIBSECTION, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP,
	HGDIOBJ, ReleaseDC,
};
use windows::Win32::System::Threading::{
	GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_MODE_BACKGROUND_END, THREAD_PRIORITY_BELOW_NORMAL,
	THREAD_PRIORITY_NORMAL,
};
use windows::Win32::UI::Shell::{
	IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
	SIIGBF_INCACHEONLY, SIIGBF_RESIZETOFIT, SIIGBF_THUMBNAILONLY,
};
use windows::core::PCWSTR;

use crate::shell::ensure_com;
use crate::thumb_limit;
use crate::wide::wide;

#[derive(Clone)]
pub struct Bgra {
	pub width: u32,
	pub height: u32,
	pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
	Icon,
	Thumbnail,
	ThumbnailOnly,
	Cloud,
	CachedThumbnail,
}

pub fn is_online_only_path(path: &Path) -> bool {

	use windows::Win32::Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
	let W = wide(path);
	let a = unsafe { GetFileAttributesW(PCWSTR(W.as_ptr())) };
	a != INVALID_FILE_ATTRIBUTES && crate::propcols::is_online_only(a)

}

pub fn has_provider(Ext: &str) -> bool {

	static KNOWN: Mutex<Option<std::collections::HashMap<String, bool>>> = Mutex::new(None);
	if Ext.is_empty() || Ext.len() > 32 || !Ext.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '+' | '~')) {
		return false;
	}
	if let Some(&Known) = KNOWN.lock().get_or_insert_with(Default::default).get(Ext) {
		return Known;
	}
	let Found = provider_of(Ext).is_some_and(|P| Some(&P) != none_provider().as_ref());
	KNOWN.lock().get_or_insert_with(Default::default).insert(Ext.to_string(), Found);
	Found

}

fn none_provider() -> Option<String> {

	static NONE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
	NONE.get_or_init(|| provider_of("foldwick-no-such-type")).clone()

}

fn provider_of(Ext: &str) -> Option<String> {

	use windows::Win32::UI::Shell::{ASSOCF_NONE, ASSOCSTR_SHELLEXTENSION, AssocQueryStringW};
	let Dotted = wide(&format!(".{Ext}"));
	["{E357FCCD-A995-4576-B01F-234630154E96}", "{BB2E617C-0920-11D1-9A0B-00C04FC2D6C1}"].iter().find_map(|interface| {
		let interface = wide(interface);
		let mut Buf = [0u16; 64];
		let mut Len = Buf.len() as u32;
		let Hr = unsafe {
			AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_SHELLEXTENSION, PCWSTR(Dotted.as_ptr()), PCWSTR(interface.as_ptr()), Some(windows::core::PWSTR(Buf.as_mut_ptr())), &mut Len)
		};
		let End = Buf.iter().position(|&c| c == 0).unwrap_or(Buf.len());
		(Hr == windows::Win32::Foundation::S_OK && End > 0).then(|| String::from_utf16_lossy(&Buf[..End]).to_uppercase())
	})

}

fn foreign_picture_provider(Ext: &str) -> bool {

	static KNOWN: Mutex<Option<std::collections::HashMap<String, bool>>> = Mutex::new(None);
	let Ext = Ext.to_ascii_lowercase();
	if let Some(&Known) = KNOWN.lock().get_or_insert_with(Default::default).get(&Ext) {
		return Known;
	}
	let Found = provider_of(&Ext).is_some_and(|Clsid| {
		use windows::Win32::System::Registry::HKEY_CLASSES_ROOT;
		let Dll = crate::bench::reg_string(HKEY_CLASSES_ROOT, &format!("CLSID\\{Clsid}\\InprocServer32"), "");
		let Windir = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
		Dll.is_some_and(|d| dll_is_outside_windows(&d, &Windir))
	});
	KNOWN.lock().get_or_insert_with(Default::default).insert(Ext, Found);
	Found

}

fn dll_is_outside_windows(Dll: &str, Windir: &str) -> bool {

	let Dll = Dll.trim().trim_matches('"').replace('/', "\\").to_ascii_lowercase();
	let Windir = Windir.trim_end_matches('\\').to_ascii_lowercase();
	if Dll.is_empty() || !Dll.contains('\\') {
		return false;
	}
	!(Dll == Windir || Dll.starts_with(&format!("{Windir}\\")))

}

pub fn keep_gdiplus_alive() {

	use windows::Win32::Graphics::GdiPlus::{GdiplusStartup, GdiplusStartupInput, Status};
	static ONCE: std::sync::Once = std::sync::Once::new();
	ONCE.call_once(|| unsafe {
		let mut Token = 0usize;
		let Input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
		let St = GdiplusStartup(&mut Token, &Input, std::ptr::null_mut());
		if St != Status(0) {
			log::warn!("GdiplusStartup: {St:?}");
		}
	});

}

fn design_thumbnail(path: &Path, Size: u32) -> Option<Bgra> {

	let Ext = path.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase();
	if !crate::design::is_design_ext(&Ext) {
		return None;
	}
	if let Some(Img) = crate::design::preview(path) {
		return Some(crate::look::decode::bgra_within(Img, Size));
	}
	if Ext != "ai" {
		return None;
	}
	let mut Head = [0u8; 5];
	use std::io::Read;
	std::fs::File::open(path).ok()?.read_exact(&mut Head).ok()?;
	if &Head != b"%PDF-" {
		return None;
	}
	pdf_first_page(path, Size)

}

fn pdf_first_page(path: &Path, Size: u32) -> Option<Bgra> {

	let P = path.to_path_buf();
	std::thread::spawn(move || -> Option<Bgra> {
		let Pdf = crate::look::pdf::Pdf::open(&P, None).ok()?;
		let (W, H) = Pdf.page_size(0).ok()?;
		let Width = if H > W { (Size as f32 * W / H.max(1.0)).round() as u32 } else { Size };
		Pdf.render(0, Width.max(16)).ok()
	})
	.join()
	.ok()
	.flatten()

}

static VIDEO_THUMBNAIL: std::sync::OnceLock<fn(&Path, u32) -> Option<Bgra>> = std::sync::OnceLock::new();

pub fn set_video_thumbnail(F: fn(&Path, u32) -> Option<Bgra>) {
	let _ = VIDEO_THUMBNAIL.set(F);
}

thread_local! {
	static BURST_TILE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn in_burst() -> bool {
	BURST_TILE.with(|c| c.get())
}

const BURST: std::time::Duration = std::time::Duration::from_millis(2000);
const QUIET: std::time::Duration = std::time::Duration::from_millis(250);

struct Burst {
	until: Mutex<Option<std::time::Instant>>,
	quiet_since: Mutex<Option<std::time::Instant>>,
}

impl Default for Burst {
	fn default() -> Self {
		Self { until: Mutex::new(None), quiet_since: Mutex::new(Some(std::time::Instant::now())) }
	}
}

impl Burst {
	fn quiet(&self) {

		let mut Q = self.quiet_since.lock();
		if Q.is_none() {
			*Q = Some(std::time::Instant::now());
		}

	}

	fn start(&self) {

		let mut U = self.until.lock();
		let Now = std::time::Instant::now();
		if U.is_none_or(|t| Now >= t) {
			*U = Some(Now + BURST);
		}

	}

	fn arm(&self) {

		let mut Q = self.quiet_since.lock();
		let Quiet = Q.is_some_and(|t| t.elapsed() >= QUIET);
		*Q = None;
		drop(Q);
		if Quiet {
			self.start();
		}

	}

	fn wanted(&self) -> bool {

		let mut U = self.until.lock();
		match *U {
			Some(t) if std::time::Instant::now() < t => true,
			Some(_) => {
				*U = None;
				false
			}
			None => false,
		}

	}
}

static OUTSIDE_SHELL: std::sync::OnceLock<fn(&Path, u32) -> Option<Bgra>> = std::sync::OnceLock::new();

pub fn set_outside_shell(F: fn(&Path, u32) -> Option<Bgra>) {
	let _ = OUTSIDE_SHELL.set(F);
}

pub fn shell_picture_here(path: &Path, Size: u32) -> Option<Bgra> {

	keep_gdiplus_alive();
	shell_image(path, Size, if path.is_dir() { Kind::Thumbnail } else { Kind::ThumbnailOnly }).ok()

}

fn loads_foreign_provider(path: &Path) -> Result<bool, thumb_limit::NoAnswer> {

	if path.is_dir() {
		return holds_foreign_within(thumb_limit::LIMIT, path, foreign_picture_provider);
	}
	Ok(path.extension().is_some_and(|E| E.eq_ignore_ascii_case("pdf")) && foreign_picture_provider("pdf"))

}

fn holds_foreign_within(Wait: std::time::Duration, Folder: &Path, Foreign: impl Fn(&str) -> bool + Send + 'static) -> Result<bool, thumb_limit::NoAnswer> {

	let F = Folder.to_path_buf();
	thumb_limit::run_within(Wait, Folder, move || holds_foreign(&F, Foreign))

}

fn holds_foreign(Folder: &Path, Foreign: impl Fn(&str) -> bool) -> bool {

	let Ok(Entries) = std::fs::read_dir(Folder) else { return false };
	Entries.flatten().enumerate().any(|(I, E)| {
		I >= 2000usize
			|| Path::new(&E.file_name()).extension().and_then(|X| X.to_str()).is_some_and(|X| X.len() <= 32 && Foreign(&X.to_ascii_lowercase()))
				&& E.file_type().is_ok_and(|t| !t.is_dir())
	})

}

fn stand_in_dir() -> std::path::PathBuf {
	std::env::temp_dir().join("foldwick-icon-types")
}

pub fn stand_in(IsDir: bool, Ext: &str) -> std::path::PathBuf {

	let Fits = !Ext.is_empty() && Ext.len() <= 32 && !Ext.chars().any(|c| c.is_control() || r#"<>:"/\|?*. "#.contains(c));
	stand_in_dir().join(match (IsDir, Fits) {
		(true, _) => "folder".to_string(),
		(false, true) => format!("item.{Ext}"),
		(false, false) => "item".to_string(),
	})

}

pub fn get_image(path: &Path, Size: u32, Kind: Kind) -> anyhow::Result<Bgra> {

	if path.starts_with(stand_in_dir()) && !path.exists() {
		let _ = std::fs::create_dir_all(stand_in_dir());
		let _ = if path.file_name().is_some_and(|N| N == "folder") { std::fs::create_dir(path) } else { std::fs::write(path, b"") };
	}
	if !matches!(Kind, Kind::Icon) && is_online_only_path(path) {
		let P = path.to_path_buf();
		let Picture = match thumb_limit::run(path, move || cloud_picture(&P, Size)) {
			Ok(Picture) => Picture,
			Err(Why) => {
				log::warn!("cloud picture: the shell gave no answer for {} ({Why:?})", path.display());
				None
			}
		};
		return match (Picture, Kind) {
			(Some(B), _) => Ok(B),
			(None, Kind::ThumbnailOnly) => Err(anyhow::anyhow!("no cloud picture for {}", path.display())),
			(None, _) => shell_image(path, Size, Kind::Icon),
		};
	}
	let Kind = if matches!(Kind, Kind::Cloud) { Kind::Thumbnail } else { Kind };
	if matches!(Kind, Kind::Thumbnail) {
		if let Some(B) = design_thumbnail(path, Size) {
			return Ok(B);
		}
		if crate::embedded_thumb::handles(path)
			&& let Some(B) = crate::embedded_thumb::thumbnail(path, Size)
		{
			return Ok(B);
		}
		if let Some(B) = crate::dc_thumb::thumbnail(path, Size) {
			return Ok(B);
		}
		if crate::embedded_thumb::enabled()
			&& let Some(F) = VIDEO_THUMBNAIL.get()
			&& let Some(B) = F(path, Size)
		{
			return Ok(B);
		}
		if path.extension().is_some_and(|E| E.eq_ignore_ascii_case("svg"))
			&& let Some(B) = crate::look::decode::svg_thumbnail(path, Size)
		{
			return Ok(B);
		}
		if crate::psd_thumb::handles(path)
			&& let Some(B) = crate::psd_thumb::thumbnail(path, Size)
		{
			return Ok(B);
		}
		if in_burst() && crate::pane_picture::handles(path) && let Some(B) = crate::look::decode::own_picture_thumbnail(path, Size) {
			return Ok(B);
		}
	}
	if matches!(Kind, Kind::Icon | Kind::Thumbnail)
		&& std::fs::metadata(path).is_ok_and(|M| folder_has_own_icon(std::os::windows::fs::MetadataExt::file_attributes(&M)))
		&& let Some((File, Index)) = crate::folder_custom::folder_icon(path)
	{
		let File = std::path::PathBuf::from(crate::folder_custom::expand_env(&File));
		let File = if File.is_relative() { path.join(File) } else { File };
		if !crate::folder_custom::icon_on_another_computer(&File, Some(path))
			&& let Some(B) = crate::dock::icons::extract_resource(&File, Index, Size)
		{
			return Ok(B);
		}
	}
	if matches!(Kind, Kind::Thumbnail)
		&& is_common_picture(path)
		&& path.extension().and_then(|E| E.to_str()).is_some_and(foreign_picture_provider)
		&& let Some(B) = crate::look::decode::own_picture_thumbnail(path, Size)
	{
		return Ok(B);
	}
	if matches!(Kind, Kind::Thumbnail | Kind::ThumbnailOnly)
		&& path.extension().is_some_and(|E| E.eq_ignore_ascii_case("pdf"))
		&& foreign_picture_provider("pdf")
		&& let Some(B) = pdf_first_page(path, Size)
	{
		return Ok(B);
	}
	if matches!(Kind, Kind::Thumbnail | Kind::ThumbnailOnly)
		&& let Some(Outside) = OUTSIDE_SHELL.get()
	{
		match loads_foreign_provider(path) {
			Ok(false) => {}
			Ok(true) => {
				return match (Outside(path, Size), Kind) {
					(Some(B), _) => Ok(B),
					(None, Kind::Thumbnail) => shell_image(path, Size, Kind::Icon),
					(None, _) => Err(anyhow::anyhow!("no picture for {}", path.display())),
				};
			}
			Err(Why) => {
				log::warn!("thumbnail: the folder {} was not listed ({Why:?})", path.display());
				return Err(anyhow::anyhow!("the folder did not answer: {Why:?}"));
			}
		}
	}
	keep_gdiplus_alive();
	match Kind {
		Kind::Icon => shell_image(path, Size, Kind),
		Kind::Thumbnail | Kind::ThumbnailOnly | Kind::Cloud | Kind::CachedThumbnail => {
			let P = path.to_path_buf();
			let Wait = if on_device(path) { DEVICE_LIMIT } else { thumb_limit::LIMIT };
			match thumb_limit::run_within(Wait, path, move || shell_image(&P, Size, Kind)) {
				Ok(Answer) => Answer,
				Err(Why) => {
					log::warn!("thumbnail: the shell gave no answer for {} ({Why:?})", path.display());
					if Kind != Kind::CachedThumbnail && is_common_picture(path)
						&& let Some(B) = crate::look::decode::own_picture_thumbnail(path, Size)
					{
						return Ok(B);
					}
					Err(anyhow::anyhow!("the shell thumbnail did not answer: {Why:?}"))
				}
			}
		}
	}

}

fn shell_image(path: &Path, Size: u32, Kind: Kind) -> anyhow::Result<Bgra> {

	ensure_com();
	let W = wide(path);
	let Factory: IShellItemImageFactory = match unsafe { SHCreateItemFromParsingName(PCWSTR(W.as_ptr()), None) } {
		Ok(F) => F,
		Err(E) => match path.to_str().filter(|S| S.starts_with("::")) {
			Some(Name) => windows::core::Interface::cast(&crate::shellfolder::bind(Name).map_err(|_| E)?)?,
			None => return Err(E.into()),
		},
	};
	let Folder = matches!(Kind, Kind::Thumbnail) && path.is_dir();
	let ThumbPx = thumbnail_ask_px(Size, Folder);
	let ThumbSz = SIZE { cx: ThumbPx as i32, cy: ThumbPx as i32 };
	let IconPx = icon_step(Size);
	let IconSz = SIZE { cx: IconPx as i32, cy: IconPx as i32 };
	let GetIcon = || unsafe { Factory.GetImage(IconSz, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK) };
	let GetThumb = || unsafe { Factory.GetImage(ThumbSz, SIIGBF(SIIGBF_THUMBNAILONLY.0 | SIIGBF_RESIZETOFIT.0 | SIIGBF_BIGGERSIZEOK.0)) };
	let (Hbmp, Icon) = match Kind {
		Kind::Icon => (GetIcon()?, true),
		Kind::Thumbnail => match GetThumb() {
			Ok(H) => (H, false),
			Err(_) => {
				if is_common_picture(path)
					&& let Some(B) = crate::look::decode::own_picture_thumbnail(path, Size)
				{
					return Ok(B);
				}
				(GetIcon()?, true)
			}
		},
		Kind::ThumbnailOnly | Kind::Cloud => (GetThumb()?, false),
		Kind::CachedThumbnail => (unsafe { Factory.GetImage(ThumbSz, SIIGBF(SIIGBF_THUMBNAILONLY.0 | SIIGBF_INCACHEONLY.0 | SIIGBF_BIGGERSIZEOK.0))? }, false),
	};
	let R = hbitmap_to_bgra(Hbmp, Icon || Folder);
	unsafe {
		let _ = DeleteObject(HGDIOBJ(Hbmp.0));
	}
	if matches!(Kind, Kind::Icon) {
		return R.map(|B| fit_to(B, Size));
	}
	if Folder && !Icon && R.as_ref().is_ok_and(|B| !is_folder_preview(B)) {
		let Hbmp = GetIcon()?;
		let R = hbitmap_to_bgra(Hbmp, true);
		unsafe {
			let _ = DeleteObject(HGDIOBJ(Hbmp.0));
		}
		return R;
	}
	R

}

fn is_folder_preview(B: &Bgra) -> bool {

	let (W, H) = (B.width as usize, B.height as usize);
	if W == 0 || H == 0 || B.data.len() != W * H * 4 {
		return false;
	}
	let (mut X0, mut Y0, mut X1, mut Y1) = (W, H, 0usize, 0usize);
	let mut SeeThrough = false;
	for (I, P) in B.data.chunks_exact(4).enumerate() {
		if P[3] != 255 {
			SeeThrough = true;
		}
		if P[3] > 16 {
			let (X, Y) = (I % W, I / W);
			X0 = X0.min(X);
			Y0 = Y0.min(Y);
			X1 = X1.max(X);
			Y1 = Y1.max(Y);
		}
	}
	if !SeeThrough || X1 < X0 || Y1 < Y0 {
		return false;
	}
	(X1 - X0 + 1).max(Y1 - Y0 + 1) * 2 >= W.max(H)

}

fn cloud_picture(path: &Path, Size: u32) -> Option<Bgra> {

	use windows::Win32::Graphics::Gdi::HBITMAP;
	use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance};
	use windows::Win32::UI::Shell::{IInitializeWithItem, IShellItem, IThumbnailProvider, WTS_ALPHATYPE};
	use windows::core::Interface;
	ensure_com();
	let W = wide(path);
	let Started = std::time::Instant::now();
	let Factory: IShellItemImageFactory = unsafe { SHCreateItemFromParsingName(PCWSTR(W.as_ptr()), None) }.ok()?;
	let Sz = SIZE { cx: Size as i32, cy: Size as i32 };
	let InCache = SIIGBF(SIIGBF_THUMBNAILONLY.0 | SIIGBF_RESIZETOFIT.0 | SIIGBF_BIGGERSIZEOK.0 | SIIGBF_INCACHEONLY.0);
	let FromCache = || -> Option<Bgra> {
		let Hbmp = unsafe { Factory.GetImage(Sz, InCache) }.ok()?;
		let R = hbitmap_to_bgra(Hbmp, false).ok();
		unsafe {
			let _ = DeleteObject(HGDIOBJ(Hbmp.0));
		}
		R
	};
	if let Some(B) = FromCache() {
		log::debug!("cloud picture: {} from Windows' cache after {:?}", path.display(), Started.elapsed());
		return Some(B);
	}
	log::debug!("cloud picture: {} not in Windows' cache", path.display());
	let Some(Clsid) = crate::syncroots::thumbnail_provider(path) else {
		log::debug!("cloud picture: no thumbnail provider for {}, its icon stays", path.display());
		return None;
	};
	let Provider = || -> windows::core::Result<HBITMAP> {
		let Item: IShellItem = Factory.cast()?;
		let Handler: IThumbnailProvider = unsafe { CoCreateInstance(&Clsid, None, CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER) }?;
		unsafe { Handler.cast::<IInitializeWithItem>()?.Initialize(&Item, 0) }?;
		let (mut Hbmp, mut Alpha) = (HBITMAP::default(), WTS_ALPHATYPE::default());
		unsafe { Handler.GetThumbnail(Size, &mut Hbmp, &mut Alpha) }?;
		Ok(Hbmp)
	};
	const E_PENDING: windows::core::HRESULT = windows::core::HRESULT(0x8000000A_u32 as i32);
	let mut Answer = Provider();
	for WaitMs in [250, 500, 1000, 1500, 2000] {
		if !Answer.as_ref().is_err_and(|E| E.code() == E_PENDING) {
			break;
		}
		std::thread::sleep(std::time::Duration::from_millis(WaitMs));
		if let Some(B) = FromCache() {
			log::debug!("cloud picture: {} from Windows' cache, as the provider put it there, after {:?}", path.display(), Started.elapsed());
			return Some(B);
		}
		Answer = Provider();
	}
	match Answer {
		Ok(Hbmp) if !Hbmp.is_invalid() => {
			let R = hbitmap_to_bgra(Hbmp, false).ok();
			unsafe {
				let _ = DeleteObject(HGDIOBJ(Hbmp.0));
			}
			log::debug!("cloud picture: {} from the provider after {:?}", path.display(), Started.elapsed());
			R
		}
		Ok(_) => None,
		Err(E) => {
			log::debug!("cloud picture: {}: the provider gave no picture ({E}) after {:?}", path.display(), Started.elapsed());
			None
		}
	}

}

fn is_common_picture(path: &Path) -> bool {
	path.extension().and_then(|E| E.to_str()).is_some_and(|E| {
		["jpg", "jpeg", "jfif", "png", "bmp", "gif", "webp", "tif", "tiff"].iter().any(|X| E.eq_ignore_ascii_case(X))
	})
}

const ICON_STEPS: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

fn thumbnail_ask_px(Size: u32, Folder: bool) -> u32 {
	if Folder { Size.max(256) } else { Size }
}

fn icon_step(Size: u32) -> u32 {
	ICON_STEPS.iter().copied().find(|&S| S >= Size).unwrap_or(Size)
}

fn kept_px(Size: u32, Fit: Option<u32>) -> u32 {
	Fit.unwrap_or(Size.saturating_mul(3))
}

fn fit_to(B: Bgra, Size: u32) -> Bgra {

	let Longest = B.width.max(B.height);
	if Size == 0 || Longest <= Size || B.data.len() != (B.width as usize) * (B.height as usize) * 4 {
		return B;
	}
	let Side = |V: u32| ((V as u64 * Size as u64 + Longest as u64 / 2) / Longest as u64).max(1) as u32;
	let (W, H) = (Side(B.width), Side(B.height));
	let mut Data = B.data;
	for P in Data.chunks_exact_mut(4) {
		let a = P[3] as u32;
		if a != 255 {
			P[0] = ((P[0] as u32 * a + 127) / 255) as u8;
			P[1] = ((P[1] as u32 * a + 127) / 255) as u8;
			P[2] = ((P[2] as u32 * a + 127) / 255) as u8;
		}
	}
	let Some(Src) = image::RgbaImage::from_raw(B.width, B.height, Data) else { return Bgra { width: 0, height: 0, data: Vec::new() } };
	let mut Data = image::imageops::resize(&Src, W, H, image::imageops::FilterType::CatmullRom).into_raw();
	for P in Data.chunks_exact_mut(4) {
		let a = P[3] as u32;
		if a != 0 && a != 255 {
			P[0] = ((P[0] as u32 * 255 + a / 2) / a).min(255) as u8;
			P[1] = ((P[1] as u32 * 255 + a / 2) / a).min(255) as u8;
			P[2] = ((P[2] as u32 * 255 + a / 2) / a).min(255) as u8;
		}
	}
	Bgra { width: W, height: H, data: Data }

}

pub fn picture_only(path: &Path, Size: u32) -> Option<Bgra> {

	keep_gdiplus_alive();
	let P = path.to_path_buf();
	thumb_limit::run(path, move || picture_only_shell(&P, Size)).ok().flatten()

}

fn picture_only_shell(path: &Path, Size: u32) -> Option<Bgra> {

	ensure_com();
	let W = wide(path);
	let Factory: IShellItemImageFactory = unsafe { SHCreateItemFromParsingName(PCWSTR(W.as_ptr()), None) }.ok()?;
	let Sz = SIZE { cx: Size as i32, cy: Size as i32 };
	let Hbmp = unsafe { Factory.GetImage(Sz, SIIGBF(SIIGBF_THUMBNAILONLY.0 | SIIGBF_RESIZETOFIT.0 | SIIGBF_BIGGERSIZEOK.0)) }.ok()?;
	let R = hbitmap_to_bgra(Hbmp, false).ok();
	unsafe {
		let _ = DeleteObject(HGDIOBJ(Hbmp.0));
	}
	R

}

pub(crate) fn bgra_bytes(W: u32, H: u32) -> Option<usize> {
	(W as usize).checked_mul(H as usize)?.checked_mul(4).filter(|N| *N <= 1 << 30)
}

fn hbitmap_to_bgra(Hbmp: HBITMAP, IconOrFolder: bool) -> anyhow::Result<Bgra> {
	unsafe {
		let mut Ds = DIBSECTION::default();
		let N = GetObjectW(HGDIOBJ(Hbmp.0), std::mem::size_of::<DIBSECTION>() as i32, Some(&mut Ds as *mut _ as *mut _));
		anyhow::ensure!(N as usize >= std::mem::size_of::<BITMAP>(), "GetObject failed");
		let Bm = Ds.dsBm;
		anyhow::ensure!(!Bm.bmBits.is_null() && Bm.bmBitsPixel == 32, "unsupported bitmap");
		let W = Bm.bmWidth as u32;
		let H = Bm.bmHeight.unsigned_abs();
		let mut Data = vec![0u8; bgra_bytes(W, H).ok_or_else(|| anyhow::anyhow!("picture of {W} x {H}"))?];
		let mut Bmi = BITMAPINFO {
			bmiHeader: BITMAPINFOHEADER {
				biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
				biWidth: W as i32,
				biHeight: -(H as i32),
				biPlanes: 1,
				biBitCount: 32,
				biCompression: BI_RGB.0,
				..Default::default()
			},
			..Default::default()
		};
		let Dc = GetDC(None);
		let Lines = GetDIBits(Dc, Hbmp, 0, H, Some(Data.as_mut_ptr() as *mut _), &mut Bmi, DIB_RGB_COLORS);
		ReleaseDC(None, Dc);
		anyhow::ensure!(Lines as u32 == H, "GetDIBits failed");
		shell_alpha(&mut Data, IconOrFolder);
		Ok(Bgra { width: W, height: H, data: Data })
	}
}

fn shell_alpha(Data: &mut [u8], IconOrFolder: bool) {

	if !Data.chunks_exact(4).any(|P| P[3] != 0) {
		for P in Data.chunks_exact_mut(4) {
			P[3] = 255;
		}
		return;
	}
	if IconOrFolder && Data.chunks_exact(4).any(|P| P[3] != 0 && P[0].max(P[1]).max(P[2]) > P[3]) {
		return;
	}
	for P in Data.chunks_exact_mut(4) {
		let a = P[3] as u32;
		if a != 0 && a != 255 {
			P[0] = ((P[0] as u32 * 255 + a / 2) / a).min(255) as u8;
			P[1] = ((P[1] as u32 * 255 + a / 2) / a).min(255) as u8;
			P[2] = ((P[2] as u32 * 255 + a / 2) / a).min(255) as u8;
		}
	}

}

pub fn folder_has_own_icon(Attrs: u32) -> bool {

	Attrs & (0x1u32 | 0x4u32) != 0

}

pub fn has_unique_icon(Ext: &str) -> bool {
	matches!(Ext, "exe" | "lnk" | "ico" | "url" | "cur" | "ani" | "scr" | "cpl" | "msc" | "appref-ms" | "website" | "cdr") || registered_per_file_icon(Ext)
}

fn registered_per_file_icon(Ext: &str) -> bool {

	static KNOWN: Mutex<Option<std::collections::HashMap<String, bool>>> = Mutex::new(None);
	if Ext.is_empty() || Ext.len() > 32 || !Ext.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '+' | '~')) {
		return false;
	}
	if let Some(&Known) = KNOWN.lock().get_or_insert_with(Default::default).get(Ext) {
		return Known;
	}
	let Found = icon_registration(Ext);
	KNOWN.lock().get_or_insert_with(Default::default).insert(Ext.to_string(), Found);
	Found

}

fn is_file_icon_value(Text: &str) -> bool {

	let t = Text.trim().trim_matches('"');
	let t = t.strip_prefix('@').unwrap_or(t);
	t == "%1" || t.strip_prefix("%1,").is_some_and(|I| I.trim().trim_start_matches('-').chars().all(|c| c.is_ascii_digit()))

}

fn icon_registration(Ext: &str) -> bool {

	use windows::Win32::UI::Shell::{ASSOCF_NONE, ASSOCSTR, ASSOCSTR_DEFAULTICON, ASSOCSTR_SHELLEXTENSION, AssocQueryStringW};
	let Dotted = wide(&format!(".{Ext}"));
	let Query = |What: ASSOCSTR, Extra: Option<&[u16]>| -> Option<String> {
		let mut Buf = [0u16; 260];
		let mut Len = Buf.len() as u32;
		let Extra = Extra.map_or(PCWSTR::null(), |E| PCWSTR(E.as_ptr()));
		let Hr = unsafe { AssocQueryStringW(ASSOCF_NONE, What, PCWSTR(Dotted.as_ptr()), Extra, Some(windows::core::PWSTR(Buf.as_mut_ptr())), &mut Len) };
		let End = Buf.iter().position(|&c| c == 0).unwrap_or(Buf.len());
		(Hr == windows::Win32::Foundation::S_OK && End > 0).then(|| String::from_utf16_lossy(&Buf[..End]))
	};
	if Query(ASSOCSTR_DEFAULTICON, None).is_some_and(|V| is_file_icon_value(&V)) {
		return true;
	}
	Query(ASSOCSTR_SHELLEXTENSION, Some(&wide("{000214FA-0000-0000-C000-000000000046}"))).is_some()

}

pub struct Request {
	pub key: u64,
	pub path: PathBuf,
	pub size: u32,
	pub kind: Kind,
	pub urgent: bool,
	pub fit: Option<u32>,
	pub keep_icon: bool,
	pub plain_folder: bool,
	queued: std::time::Instant,
}

impl Request {
	pub fn new(Key: u64, path: PathBuf, Size: u32, Kind: Kind) -> Self {
		Self { key: Key, path, size: Size, kind: Kind, urgent: false, fit: None, keep_icon: false, plain_folder: false, queued: std::time::Instant::now() }
	}
}

pub struct Response {
	pub key: u64,
	pub image: Option<Arc<Bgra>>,
	pub dropped: bool,
	pub waited: std::time::Duration,
	pub took: std::time::Duration,
	pub urgent: bool,
}

fn urgent_overflow(Waiting: usize) -> usize {
	(Waiting + 1).saturating_sub(2usize)
}

fn urgent_image(path: &Path, Size: u32, Kind: Kind) -> Option<Bgra> {

	if matches!(Kind, Kind::Thumbnail) && crate::pane_picture::handles(path) && !is_online_only_path(path) {
		if let Ok(B) = crate::pane_picture::decode(path, Size) {
			return Some(B);
		}
	}
	get_image(path, Size, Kind).ok()

}

fn refresh_path_key(path: &Path) -> String {

	let S = path.to_string_lossy();
	let Trimmed = if S.len() > 3 { S.trim_end_matches(['\\', '/']) } else { S.as_ref() };
	Trimmed.to_ascii_lowercase()

}

#[derive(Clone, Default)]
struct PictureRefresh {
	folder: u32,
	files: std::collections::HashMap<Arc<str>, u32>,
}

impl PictureRefresh {
	fn generation(&self, Name: &str) -> u32 {
		self.files.get(Name).copied().unwrap_or(self.folder)
	}
}

static REFRESHED: Mutex<Option<std::collections::HashMap<String, Arc<PictureRefresh>>>> = Mutex::new(None);
static REFRESH_EPOCH: AtomicU64 = AtomicU64::new(0);
thread_local! {
	static REFRESH_GEN_CACHE: RefCell<(u64, PathBuf, Option<Arc<PictureRefresh>>)> = const { RefCell::new((0, PathBuf::new(), None)) };
}
static REBUILT_FOR_GEN: Mutex<Option<std::collections::HashMap<(String, u32, u32, u8), u32>>> = Mutex::new(None);

pub fn refresh_pictures_of(Dir: &Path) {
	refresh_named_pictures(Dir, &[]);
}

pub fn refresh_named_pictures(Dir: &Path, Names: &[Arc<str>]) {

	let mut Map = REFRESHED.lock();
	let Entry = Map.get_or_insert_with(Default::default).entry(refresh_path_key(Dir)).or_default();
	let Generation = (REFRESH_EPOCH.fetch_add(1, Ordering::Release).wrapping_add(1) as u32).max(1);
	if Names.is_empty() || Entry.files.len() + Names.len() > 1024 {
		*Entry = Arc::new(PictureRefresh { folder: Generation, ..Default::default() });
	} else {
		let State = Arc::make_mut(Entry);
		State.files.extend(Names.iter().map(|Name| (Name.clone(), Generation)));
	}

}

pub fn refresh_generation(Dir: &Path) -> u32 {
	picture_generation(Dir, "")
}

pub fn picture_generation(Dir: &Path, Name: &str) -> u32 {

	let Epoch = REFRESH_EPOCH.load(Ordering::Acquire);
	if Epoch == 0 { return 0; }
	if let Ok(Some(Cached)) = REFRESH_GEN_CACHE.try_with(|Cell| {
		let c = Cell.borrow();
		(c.0 == Epoch && c.1.as_path() == Dir).then(|| c.2.as_ref().map_or(0, |S| S.generation(Name)))
	}) {
		return Cached;
	}
	let (State, SnapEpoch) = {
		let Map = REFRESHED.lock();
		let Snap = REFRESH_EPOCH.load(Ordering::Acquire);
		(Map.as_ref().and_then(|M| M.get(&refresh_path_key(Dir)).cloned()), Snap)
	};
	let Generation = State.as_ref().map_or(0, |S| S.generation(Name));
	let _ = REFRESH_GEN_CACHE.try_with(|Cell| {
		let mut c = Cell.borrow_mut();
		c.0 = SnapEpoch;
		c.1.clear();
		c.1.push(Dir);
		c.2 = State;
	});
	Generation

}

fn needs_rebuild_for_gen(path: &Path, Size: u32, Fit: u32, Kind: u8, DirGen: u32) -> bool {

	if DirGen == 0 {
		return false;
	}
	let Rk = (refresh_path_key(path), Size, Fit, Kind);
	REBUILT_FOR_GEN.lock().as_ref().and_then(|M| M.get(&Rk).copied()) != Some(DirGen)

}

fn mark_rebuilt_for_gen(path: &Path, Size: u32, Fit: u32, Kind: u8, DirGen: u32) {

	let mut G = REBUILT_FOR_GEN.lock();
	let Map = G.get_or_insert_with(Default::default);
	if Map.len() >= 8192usize {
		Map.clear();
	}
	Map.insert((refresh_path_key(path), Size, Fit, Kind), DirGen);

}

fn remade_thumbnail(Req: &Request) -> Option<Arc<Bgra>> {

	use windows::Win32::UI::Shell::{SHCNE_UPDATEITEM, SHCNF_FLUSHNOWAIT, SHCNF_PATHW, SHChangeNotify};
	let W = crate::wide::wide(&Req.path);
	unsafe { SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW | SHCNF_FLUSHNOWAIT, Some(W.as_ptr().cast()), None) };
	let Direct = (!Req.path.is_dir()
		&& matches!(Req.kind, Kind::Thumbnail | Kind::ThumbnailOnly)
		&& is_common_picture(&Req.path))
		.then(|| crate::look::decode::own_picture_thumbnail(&Req.path, Req.size))
		.flatten();
	let Made = Direct.or_else(|| get_image(&Req.path, Req.size, Req.kind).ok())?;
	Some(Arc::new(fit_to(Made, kept_px(Req.size, Req.fit))))

}

pub fn has_own_picture(Name: &str) -> bool {
	Path::new(Name).extension().and_then(|E| E.to_str()).is_some_and(|E| ["exe", "ico", "lnk", "url", "msi"].iter().any(|X| E.eq_ignore_ascii_case(X)))
}

fn is_video_name(path: &Path) -> bool {

	const EXTS: [&str; 16] = ["mp4", "m4v", "mov", "3gp", "3g2", "mkv", "webm", "ts", "m2ts", "mts", "avi", "mpg", "mpeg", "m2v", "vob", "mxf"];
	path.extension().and_then(|E| E.to_str()).is_some_and(|E| EXTS.iter().any(|X| E.eq_ignore_ascii_case(X)))

}

fn remade(Req: &Request) -> Option<Arc<Bgra>> {

	use windows::Win32::UI::Shell::{SHCNE_UPDATEITEM, SHCNF_FLUSHNOWAIT, SHCNF_PATHW, SHChangeNotify};
	let W = crate::wide::wide(&Req.path);
	unsafe { SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW | SHCNF_FLUSHNOWAIT, Some(W.as_ptr().cast()), None) };
	let Ext = Req.path.extension().and_then(|E| E.to_str()).unwrap_or_default();
	let FromFile = (Ext.eq_ignore_ascii_case("exe") || Ext.eq_ignore_ascii_case("ico"))
		.then(|| crate::dock::icons::extract_resource(&Req.path, 0, Req.size))
		.flatten();
	let Made = FromFile.or_else(|| get_image(&Req.path, Req.size, Req.kind).ok())?;
	let Made = Arc::new(fit_to(Made, kept_px(Req.size, Req.fit)));
	let Kind = if matches!(Req.kind, Kind::Icon) { 6u8 } else { 1 };
	if let Some((Store, Key)) = crate::thumb_disk::key_for(&Req.path, Req.size, Req.fit.unwrap_or(0), Kind) {
		crate::thumb_disk::put_later(Store, Key, Made.clone());
	}
	Some(Made)

}

fn make_or_read(Req: &Request) -> Option<Arc<Bgra>> {
	make_or_read_with_cache(Req, |path, Size, Fit, Kind| crate::thumb_disk::key_for(path, Size, Fit, Kind))
}

fn make_or_read_with_cache(
	Req: &Request,
	DiskKey: impl FnOnce(&Path, u32, u32, u8) -> Option<(Arc<crate::thumb_disk::Store>, crate::thumb_disk::Key)>,
) -> Option<Arc<Bgra>> {

	if Req.plain_folder && Req.path.is_dir() {
		return get_image(&Req.path, Req.size, Kind::Icon).ok().map(|B| Arc::new(fit_to(B, kept_px(Req.size, Req.fit))));
	}
	let Make = || get_image(&Req.path, Req.size, Req.kind).ok().map(|B| Arc::new(fit_to(B, kept_px(Req.size, Req.fit))));
	if matches!(Req.kind, Kind::Cloud) || (!matches!(Req.kind, Kind::Icon) && is_online_only_path(&Req.path)) {
		return Make();
	}
	let DirGen = Req.path.parent().map(|Dir| {
		picture_generation(Dir, Req.path.file_name().and_then(|S| S.to_str()).unwrap_or(""))
	}).unwrap_or(0);
	if !matches!(Req.kind, Kind::ThumbnailOnly | Kind::CachedThumbnail)
		&& Req.path.to_str().is_some_and(has_own_picture)
		&& DirGen > 0
	{
		return remade(Req);
	}
	let Kind = match Req.kind {
		Kind::Thumbnail if is_video_name(&Req.path) => 8u8,
		Kind::Thumbnail => 1,
		Kind::ThumbnailOnly => 2,
		Kind::CachedThumbnail => return Make(),
		Kind::Cloud => return Make(),
		Kind::Icon if Req.keep_icon => 6u8,
		Kind::Icon => return Make(),
	};
	let Kind = if Req.path.is_dir() { 7u8 } else { Kind };
	let Fit = Req.fit.unwrap_or(0);
	let ForceRebuild = needs_rebuild_for_gen(&Req.path, Req.size, Fit, Kind, DirGen);
	let CacheEntry = DiskKey(&Req.path, Req.size, Fit, Kind);
	if ForceRebuild {
		let Made = remade_thumbnail(Req);
		if let Some(B) = &Made {
			if let Some((Store, Key)) = CacheEntry {
				crate::thumb_disk::put_safe(&Store, &Key, B);
			}
			mark_rebuilt_for_gen(&Req.path, Req.size, Fit, Kind, DirGen);
		}
		return Made;
	}
	let Some((Store, Key)) = CacheEntry else { return Make() };
	if let Some(B) = crate::thumb_disk::get_safe(&Store, &Key) {
		if Kind == 6u8 {
			let mut R = REFRESH.lock();
			if R.len() < 1024 {
				R.push(Request::new(0, Req.path.clone(), Req.size, Req.kind));
				if let Some(Last) = R.last_mut() {
					Last.fit = Req.fit;
					Last.keep_icon = true;
				}
			}
		}
		return Some(Arc::new(B));
	}
	let Started = std::time::Instant::now();
	let Made = Make();
	if let Some(B) = &Made
		&& (Started.elapsed() >= crate::thumb_disk::MIN_COST || Kind == 6u8)
	{
		crate::thumb_disk::put_later(Store, Key, B.clone());
	}
	Made

}

static REFRESH: Mutex<Vec<Request>> = Mutex::new(Vec::new());

fn refresh_kept_icons(Stack: &Mutex<Vec<Request>>, Foreground: bool) {

	if REFRESH.lock().is_empty() {
		return;
	}
	if Foreground {
		unsafe {
			let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
		}
		thumb_limit::set_background(true);
	}
	while Stack.lock().is_empty() {
		let Some(Req) = REFRESH.lock().pop() else { break };
		let Ok(B) = get_image(&Req.path, Req.size, Req.kind) else { continue };
		let B = fit_to(B, kept_px(Req.size, Req.fit));
		if let Some((Store, Key)) = crate::thumb_disk::key_for(&Req.path, Req.size, Req.fit.unwrap_or(0), 6u8) {
			crate::thumb_disk::put_safe(&Store, &Key, &B);
		}
	}
	if Foreground {
		unsafe {
			let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
		}
		thumb_limit::set_background(false);
	}

}

struct Lane {
	queue: Arc<Mutex<Vec<Request>>>,
	wake: Sender<()>,
}

impl Lane {
	fn spawn(OnDone: Arc<dyn Fn(Response) + Send + Sync>) -> Self {

		let Queue: Arc<Mutex<Vec<Request>>> = Arc::new(Mutex::new(Vec::new()));
		let (Wake, Rx): (Sender<()>, Receiver<()>) = crossbeam_channel::unbounded();
		for I in 0..2usize {
			let (Q, Rx, OnDone) = (Queue.clone(), Rx.clone(), OnDone.clone());
			std::thread::Builder::new()
				.name(format!("fw-thumb-urgent-{I}"))
				.spawn(move || {
					ensure_com();
					while Rx.recv().is_ok() {
						loop {
							let Req = Q.lock().pop();
							let Some(Req) = Req else { break };
							let Started = std::time::Instant::now();
							let Image = urgent_image(&Req.path, Req.size, Req.kind).map(Arc::new);
							OnDone(Response { key: Req.key, image: Image, dropped: false, waited: Started - Req.queued, took: Started.elapsed(), urgent: true });
						}
					}
				})
				.ok();
		}
		Self { queue: Queue, wake: Wake }

	}
}

const ONE_FRAME: std::time::Duration = std::time::Duration::from_millis(12);

const DEVICE_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

fn on_device(path: &Path) -> bool {
	path.to_str().is_some_and(|S| crate::shellfolder::device_of(S).is_some())
}

fn take_next(Stack: &mut Vec<Request>, QuickOnly: bool, DeviceBusy: &AtomicUsize) -> Option<Request> {

	let DeviceFull = DeviceBusy.load(Ordering::SeqCst) >= 2usize;
	let I = next_index(Stack, |R| R.queued, |R| (!QuickOnly || is_quick(R)) && !(DeviceFull && on_device(&R.path)))?;
	let Req = Stack.remove(I);
	if on_device(&Req.path) {
		DeviceBusy.fetch_add(1, Ordering::SeqCst);
	}
	Some(Req)

}

fn is_quick(Req: &Request) -> bool {

	if matches!(Req.kind, Kind::Cloud) {
		return false;
	}
	matches!(Req.kind, Kind::Icon)
		|| is_common_picture(&Req.path)
		|| crate::embedded_thumb::handles(&Req.path)
		|| crate::psd_thumb::handles(&Req.path)
		|| Req.path.extension().is_some_and(|E| E.eq_ignore_ascii_case("svg"))

}

fn next_index<T>(Stack: &[T], At: impl Fn(&T) -> std::time::Instant, MayTake: impl Fn(&T) -> bool) -> Option<usize> {

	let mut End = Stack.len();
	while End > 0 {
		let Start = frame_start(&Stack[..End], &At)?;
		if let Some(I) = (Start..End).find(|&I| MayTake(&Stack[I])) {
			return Some(I);
		}
		End = Start;
	}
	None

}

fn frame_start<T>(Stack: &[T], At: impl Fn(&T) -> std::time::Instant) -> Option<usize> {

	let Newest = At(Stack.last()?);
	let mut I = Stack.len() - 1;
	while I > 0 && Newest.saturating_duration_since(At(&Stack[I - 1])) <= ONE_FRAME {
		I -= 1;
	}
	Some(I)

}

pub struct ThumbPool {
	stack: Arc<Mutex<Vec<Request>>>,
	wake: Sender<()>,
	wake_quick: Sender<()>,
	on_done: Arc<dyn Fn(Response) + Send + Sync>,
	lane: std::sync::OnceLock<Lane>,
	burst: Arc<Burst>,
}

impl ThumbPool {
	pub fn new(Workers: usize, OnDone: impl Fn(Response) + Send + Sync + 'static) -> Self {
		Self::with_priority(Workers, false, OnDone)
	}

	pub fn with_priority(Workers: usize, Foreground: bool, OnDone: impl Fn(Response) + Send + Sync + 'static) -> Self {

		let Stack: Arc<Mutex<Vec<Request>>> = Arc::new(Mutex::new(Vec::new()));
		let (Wake, Rx): (Sender<()>, Receiver<()>) = crossbeam_channel::unbounded();
		let (WakeQuick, RxQuick): (Sender<()>, Receiver<()>) = crossbeam_channel::unbounded();
		let OnDone: Arc<dyn Fn(Response) + Send + Sync> = Arc::new(OnDone);
		let DeviceBusy = Arc::new(AtomicUsize::new(0));
		keep_gdiplus_alive();
		let Burst = Arc::new(Burst::default());
		for I in 0..=Workers {
			let QuickOnly = I == Workers;
			let Stack = Stack.clone();
			let DeviceBusy = DeviceBusy.clone();
			let Rx = if QuickOnly { RxQuick.clone() } else { Rx.clone() };
			let OnDone = OnDone.clone();
			let Burst = Burst.clone();
			std::thread::Builder::new()
				.name(if QuickOnly { "fw-thumb-quick".to_string() } else { format!("fw-thumb-{I}") })
				.spawn(move || {
					let mut Normal = Foreground;
					let Set = |Want: bool| {
						unsafe {
							let _ = SetThreadPriority(GetCurrentThread(), if Want { THREAD_MODE_BACKGROUND_END } else { THREAD_MODE_BACKGROUND_BEGIN });
							let _ = SetThreadPriority(GetCurrentThread(), if Want { THREAD_PRIORITY_NORMAL } else { THREAD_PRIORITY_BELOW_NORMAL });
						}
						thumb_limit::set_background(!Want);
					};
					Set(Foreground);
					ensure_com();
					while Rx.recv().is_ok() {
						loop {
							let Req = take_next(&mut Stack.lock(), QuickOnly, &DeviceBusy);
							let Some(Req) = Req else {
								Burst.quiet();
								BURST_TILE.with(|c| c.set(false));
								if Foreground {
									Set(true);
									Normal = true;
								} else {
									Set(false);
									Normal = false;
								}
								break;
							};
							let Want = Foreground || Burst.wanted();
							if Want != Normal {
								Set(Want);
								Normal = Want;
								BURST_TILE.with(|c| c.set(!Foreground && Want));
							}
							let Started = std::time::Instant::now();
							let Image = make_or_read(&Req);
							if on_device(&Req.path) {
								DeviceBusy.fetch_sub(1, Ordering::SeqCst);
							}
							OnDone(Response { key: Req.key, image: Image, dropped: false, waited: Started - Req.queued, took: Started.elapsed(), urgent: false });
						}
						if !QuickOnly {
							refresh_kept_icons(&Stack, Foreground);
						}
					}
				})
				.ok();
		}
		Self { stack: Stack, wake: Wake, wake_quick: WakeQuick, on_done: OnDone, lane: std::sync::OnceLock::new(), burst: Burst }

	}

	pub fn request(&self, Req: Request) {

		if Req.urgent {
			return self.request_urgent(Req);
		}
		self.burst.arm();
		let Quick = is_quick(&Req);
		let mut S = self.stack.lock();
		let Dropped: Vec<Request> = if S.len() > 512 { S.drain(0..256).collect() } else { Vec::new() };
		S.push(Req);
		drop(S);
		for d in Dropped {
			(self.on_done)(Response { key: d.key, image: None, dropped: true, waited: d.queued.elapsed(), took: std::time::Duration::ZERO, urgent: d.urgent });
		}
		let _ = self.wake.send(());
		if Quick {
			let _ = self.wake_quick.send(());
		}

	}

	fn request_urgent(&self, Req: Request) {

		let Lane = self.lane.get_or_init(|| Lane::spawn(self.on_done.clone()));
		let mut Q = Lane.queue.lock();
		let Over = urgent_overflow(Q.len());
		let Dropped: Vec<Request> = Q.drain(0..Over).collect();
		Q.push(Req);
		drop(Q);
		for d in Dropped {
			(self.on_done)(Response { key: d.key, image: None, dropped: true, waited: d.queued.elapsed(), took: std::time::Duration::ZERO, urgent: true });
		}
		let _ = Lane.wake.send(());

	}

	pub fn clear(&self) {

		self.stack.lock().clear();
		if let Some(L) = self.lane.get() {
			L.queue.lock().clear();
		}
		self.burst.start();

	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn a_picture_too_big_for_its_size_to_be_counted_is_refused() {

		assert_eq!(super::bgra_bytes(256, 256), Some(262_144));
		assert_eq!(super::bgra_bytes(65_536, 16_385), None, "in 32 bits this came to 262144");
		assert_eq!(super::bgra_bytes(u32::MAX, u32::MAX), None);

	}

	#[test]
	fn a_folder_just_opened_keeps_its_tiles_at_normal_priority() {

		let B = super::Burst::default();
		assert!(!B.wanted(), "a pool with nothing to do runs in background mode");
		B.start();
		assert!(B.wanted(), "an opened folder starts the burst");
		B.quiet();
		assert!(B.wanted(), "the queue empty between two frames is not the end of it");
		B.start();
		assert!(B.wanted(), "a second clear does not push the end further out");

	}

	#[test]
	fn an_expired_burst_is_replaced_when_the_next_folder_opens() {

		let B = super::Burst::default();
		B.start();
		let Expired = std::time::Instant::now() - std::time::Duration::from_millis(1);
		*B.until.lock() = Some(Expired);
		B.start();
		assert!(B.wanted(), "the next folder opens with a burst of its own");

	}

	#[test]
	fn the_newest_frame_is_served_first_and_in_the_order_it_asked() {

		use std::time::{Duration, Instant};
		let t = Instant::now();
		let Ms = |N: u64| t + Duration::from_millis(N);
		let Stack = [Ms(0), Ms(1), Ms(2), Ms(100), Ms(101), Ms(103)];
		assert_eq!(super::frame_start(&Stack, |x| *x), Some(3));
		assert_eq!(super::frame_start(&Stack[..3], |x| *x), Some(0));
		assert_eq!(super::frame_start(&[Ms(5)], |x| *x), Some(0));
		assert_eq!(super::frame_start::<Instant>(&[], |x| *x), None);
		let Timed = [(Ms(0), true), (Ms(100), false), (Ms(101), true), (Ms(102), true)];
		assert_eq!(super::next_index(&Timed, |x| x.0, |x| x.1), Some(2));
		assert_eq!(super::next_index(&Timed[..2], |x| x.0, |x| x.1), Some(0), "an older frame still serves");
		assert_eq!(super::next_index(&Timed[1..2], |x| x.0, |x| x.1), None, "nothing quick is waiting");

	}

	#[test]
	fn a_corel_design_has_an_icon_of_its_own() {

		assert!(super::has_unique_icon("cdr"));
		assert!(!super::has_unique_icon("txt"));

	}

	#[test]
	fn a_type_whose_icon_is_in_the_file_has_one_per_file() {

		assert!(super::is_file_icon_value("%1"));
		assert!(super::is_file_icon_value("\"%1\""));
		assert!(super::is_file_icon_value("%1,0"));
		assert!(super::is_file_icon_value("@%1"));
		assert!(!super::is_file_icon_value(r"%SystemRoot%\system32\imageres.dll,-102"));
		assert!(!super::is_file_icon_value(r"C:\x\app.exe,1"));
		assert!(!super::is_file_icon_value(""));
		assert!(!super::registered_per_file_icon("txt"));
		assert!(!super::registered_per_file_icon(""));
		assert!(!super::registered_per_file_icon(r"a\b"));

	}

	#[test]
	fn a_stand_in_has_the_type_and_nothing_a_windows_name_cannot_hold() {

		use super::stand_in;
		assert!(stand_in(true, "txt").ends_with("foldwick-icon-types/folder"));
		assert!(stand_in(false, "txt").ends_with("item.txt"));
		assert!(stand_in(false, "").ends_with("item"));
		for Odd in ["t:x", "a/b", "x?", "..", "a b", "\u{1}"] {
			assert!(stand_in(false, Odd).ends_with("item"), "{Odd}");
		}

	}

	#[test]
	fn a_picture_the_shell_cannot_thumbnail_is_decoded_here() {

		use std::path::Path;
		let Dir = std::env::temp_dir().join(format!("fw-own-thumb-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let File = Dir.join("Armadura 59656325.jpg");
		image::RgbImage::from_fn(192, 268, |X, Y| image::Rgb([(X % 256) as u8, (Y % 256) as u8, 90])).save(&File).unwrap();
		let B = super::super::look::decode::own_picture_thumbnail(&File, 64).expect("a thumbnail");
		assert!(B.width.max(B.height) <= 64 && B.height > B.width, "{}x{}", B.width, B.height);
		let _ = std::fs::remove_dir_all(&Dir);
		assert!(super::is_common_picture(Path::new("a.JPG")) && super::is_common_picture(Path::new("b.png")));
		assert!(!super::is_common_picture(Path::new("c.mp4")) && !super::is_common_picture(Path::new("d")));

	}

	#[test]
	fn a_folder_with_a_file_of_a_foreign_provider_is_told_from_one_without() {

		let Dir = std::env::temp_dir().join(format!("fw-foreign-folder-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(Dir.join("deep")).unwrap();
		std::fs::create_dir_all(Dir.join("a folder.pdf")).unwrap();
		std::fs::write(Dir.join("deep").join("a.pdf"), b"").unwrap();
		std::fs::write(Dir.join("a.txt"), b"").unwrap();
		let Holds = || super::holds_foreign(&Dir, |E| E == "pdf");
		assert!(!Holds(), "only a folder of that name, and a file deeper down");
		std::fs::write(Dir.join("b.PDF"), b"").unwrap();
		assert!(Holds());
		assert!(!super::holds_foreign(&Dir, |_| false));
		assert!(!super::holds_foreign(&Dir.join("not there"), |_| true));
		std::fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_folder_that_is_never_listed_is_given_up_on() {

		use std::time::{Duration, Instant};
		let Dir = std::env::temp_dir().join(format!("fw-stalled-folder.t{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::write(Dir.join("a.pdf"), b"").unwrap();
		assert_eq!(super::holds_foreign_within(Duration::from_secs(5), &Dir, |e| e == "pdf"), Ok(true));
		let Started = Instant::now();
		let Stalled = super::holds_foreign_within(Duration::from_millis(100), &Dir, |_| {
			std::thread::sleep(Duration::from_secs(3));
			true
		});
		assert_eq!(Stalled, Err(super::thumb_limit::NoAnswer::TooSlow));
		assert!(Started.elapsed() < Duration::from_secs(2), "not waited out: {:?}", Started.elapsed());
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_provider_dll_outside_windows_is_foreign() {

		let Win = r"C:\Windows";
		assert!(dll_is_outside_windows(r#""D:\Synology\Thumb\thumb.dll""#, Win));
		assert!(dll_is_outside_windows(r"C:\Program Files\Pack\codec.dll", Win));
		assert!(!dll_is_outside_windows(r"C:\Windows\System32\windowscodecs.dll", Win));
		assert!(!dll_is_outside_windows(r"c:\windows\system32\x.dll", r"C:\Windows\"));
		assert!(!dll_is_outside_windows("thumbcache.dll", Win));
		assert!(!dll_is_outside_windows("", Win));
		assert!(dll_is_outside_windows(r"C:\WindowsPack\x.dll", Win));

	}

	#[test]
	fn an_icon_is_asked_at_the_next_size_it_comes_in() {

		use super::icon_step;
		assert_eq!(icon_step(32), 32);
		assert_eq!(icon_step(48), 48);
		assert_eq!(icon_step(53), 64);
		assert_eq!(icon_step(60), 64);
		assert_eq!(icon_step(72), 96);
		assert_eq!(icon_step(105), 128);
		assert_eq!(icon_step(168), 256);
		assert_eq!(icon_step(300), 300, "bigger than any step: as asked");

	}

	#[test]
	fn straight_icon_edges_keep_their_colour() {
		for Edge in [[246, 243, 240, 85], [0, 159, 223, 64]] {
			let Original = [Edge, [40, 20, 10, 128]].concat();
			let mut Data = Original.clone();
			super::shell_alpha(&mut Data, true);
			assert_eq!(Data, Original);
		}
	}

	#[test]
	fn premultiplied_icons_and_opaque_thumbnails_still_give_straight_bgra() {
		for Icon in [true, false] {
			let mut Data = [255, 255, 255, 0, 64, 32, 16, 128, 20, 40, 80, 255];
			super::shell_alpha(&mut Data, Icon);
			assert_eq!(Data, [255, 255, 255, 0, 128, 64, 32, 128, 20, 40, 80, 255]);
			let mut Opaque = [10, 20, 30, 0];
			super::shell_alpha(&mut Opaque, Icon);
			assert_eq!(Opaque, [10, 20, 30, 255]);
		}
	}

	#[test]
	fn a_small_icon_in_an_empty_picture_is_no_folder_preview() {

		let Picture = |Size: usize, Drawn: std::ops::Range<usize>, Ground: u8| {
			let mut Data = vec![0u8; Size * Size * 4];
			for Y in 0..Size {
				for X in 0..Size {
					let I = (Y * Size + X) * 4;
					if Drawn.contains(&X) && Drawn.contains(&Y) {
						Data[I..I + 4].copy_from_slice(&[40, 200, 250, 255]);
					} else {
						Data[I + 3] = Ground;
					}
				}
			}
			Bgra { width: Size as u32, height: Size as u32, data: Data }
		};
		assert!(is_folder_preview(&Picture(256, 16..240, 0)));
		assert!(is_folder_preview(&Picture(96, 6..90, 0)));
		assert!(!is_folder_preview(&Picture(256, 100..140, 255)));
		assert!(!is_folder_preview(&Picture(256, 104..152, 0)));
		assert!(!is_folder_preview(&Picture(256, 112..144, 0)));
		assert!(!is_folder_preview(&Picture(64, 0..0, 0)));
		assert!(!is_folder_preview(&Bgra { width: 4, height: 4, data: vec![0; 8] }));
		assert!(is_folder_preview(&Picture(256, 64..192, 0)));
		assert!(!is_folder_preview(&Picture(256, 64..191, 0)));

	}

	#[test]
	fn a_folder_preview_is_asked_at_its_own_size() {

		use super::thumbnail_ask_px;
		for Size in [64, 80, 128, 192, 272] {
			assert_eq!(thumbnail_ask_px(Size, true), Size.max(256), "{Size}");
		}
		assert_eq!(thumbnail_ask_px(512, true), 512);
		assert_eq!(thumbnail_ask_px(128, false), 128);

	}

	#[test]
	fn a_videos_first_thumbnail_does_not_stay_at_the_frames_size() {

		use super::{Bgra, fit_to, kept_px};
		assert_eq!((kept_px(144, None), kept_px(144, Some(144)), kept_px(96, None)), (432, 144, 288));
		let Frame = || Bgra { width: 1280, height: 720, data: vec![255; 1280 * 720 * 4] };
		let Kept = fit_to(Frame(), kept_px(144, None));
		assert_eq!((Kept.width, Kept.height), (432, 243), "a list that asked in the interface's pixels");
		let Tile = fit_to(Frame(), kept_px(144, Some(144)));
		assert_eq!((Tile.width, Tile.height), (144, 81), "a tile that named its box");
		let Usual = fit_to(Bgra { width: 256, height: 144, data: vec![9; 256 * 144 * 4] }, kept_px(144, None));
		assert_eq!((Usual.width, Usual.height, Usual.data[0]), (256, 144, 9));

	}

	#[test]
	fn a_picture_bigger_than_asked_is_made_to_fit() {

		use super::{Bgra, fit_to};
		let (W, H) = (256u32, 256u32);
		let mut Data = vec![0u8; (W * H * 4) as usize];
		for Y in 37..219u32 {
			for X in 37..219u32 {
				let I = ((Y * W + X) * 4) as usize;
				Data[I..I + 4].copy_from_slice(&[40, 200, 250, 255]);
			}
		}
		let B = fit_to(Bgra { width: W, height: H, data: Data }, 168);
		assert_eq!((B.width, B.height, B.data.len()), (168, 168, 168 * 168 * 4));
		let At = |X: u32, Y: u32| -> [u8; 4] { B.data[((Y * 168 + X) * 4) as usize..][..4].try_into().unwrap() };
		assert_eq!(At(84, 84), [40, 200, 250, 255], "the middle keeps its colour");
		assert_eq!(At(2, 2)[3], 0, "the frame stays transparent");
		let Edge = (0..168).map(|X| At(X, 84)).find(|P| P[3] > 20 && P[3] < 235).expect("a part see-through pixel on the edge");
		assert!(Edge[0].abs_diff(40) <= 12 && Edge[1].abs_diff(200) <= 12 && Edge[2].abs_diff(250) <= 12, "{Edge:?}");
		let Wide = fit_to(Bgra { width: 200, height: 100, data: vec![255; 200 * 100 * 4] }, 100);
		assert_eq!((Wide.width, Wide.height), (100, 50));
		let Small = fit_to(Bgra { width: 48, height: 48, data: vec![7; 48 * 48 * 4] }, 168);
		assert_eq!((Small.width, Small.height, Small.data[0]), (48, 48, 7));

	}

	#[test]
	fn a_type_has_a_thumbnail_provider_only_when_one_is_registered_for_it() {

		assert!(super::has_provider("jpg"), "{:?}", super::provider_of("jpg"));
		assert!(!super::has_provider("foldwick-another-unknown-type"));
		assert!(!super::has_provider(""));
		assert!(!super::has_provider(r"a\b"));
		for Ext in ["mp3", "m4a", "opus", "flac", "wav", "ttf", "otf", "txt", "exe", "lnk", "url", "zip", "msi", "html", "svg", "docx", "swf", "pcraft"] {
			println!("{Ext}: {:?}", super::provider_of(Ext).filter(|p| Some(p) != super::none_provider().as_ref()));
		}

	}

	use super::*;

	#[test]
	fn exif_rotated_thumbnail_is_upright() {

		use windows::Win32::Foundation::GENERIC_WRITE;
		use windows::Win32::Graphics::Imaging::*;
		use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
		ensure_com();
		let Dir = std::env::temp_dir().join(format!("fw-thumb-exif-{}", std::process::id()));
		std::fs::create_dir_all(&Dir).unwrap();
		let P = Dir.join("r.jpg");
		let (W, H) = (64u32, 40u32);
		let mut Px = vec![0u8; (W * H * 3) as usize];
		for Y in 0..H {
			for X in 0..W {
				let I = ((Y * W + X) * 3) as usize;
				let Red = X < 16 && Y < 16;
				Px[I..I + 3].copy_from_slice(if Red { &[0, 0, 255] } else { &[200, 120, 40] });
			}
		}
		unsafe {
			let F: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
			let Bmp = F.CreateBitmapFromMemory(W, H, &GUID_WICPixelFormat24bppBGR, W * 3, &Px).unwrap();
			let Stream = F.CreateStream().unwrap();
			let Pw = wide(&P);
			Stream.InitializeFromFilename(PCWSTR(Pw.as_ptr()), GENERIC_WRITE.0).unwrap();
			let Enc = F.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null()).unwrap();
			Enc.Initialize(&Stream, WICBitmapEncoderNoCache).unwrap();
			let (mut Fe, mut Props) = (None, None);
			Enc.CreateNewFrame(&mut Fe, &mut Props).unwrap();
			let Fe = Fe.unwrap();
			Fe.Initialize(Props.as_ref()).unwrap();
			Fe.SetSize(W, H).unwrap();
			let mut Fmt = GUID_WICPixelFormat24bppBGR;
			Fe.SetPixelFormat(&mut Fmt).unwrap();
			Fe.WriteSource(&Bmp, std::ptr::null()).unwrap();
			Fe.Commit().unwrap();
			Enc.Commit().unwrap();
		}
		crate::rotate::rotate(&P, true).unwrap();
		let Img = get_image(&P, 64, Kind::Thumbnail).unwrap();
		assert!(Img.height > Img.width, "portrait after the turn: {}x{}", Img.width, Img.height);
		let At = |X: u32, Y: u32| {
			let I = ((Y * Img.width + X) * 4) as usize;
			(Img.data[I + 2], Img.data[I + 1], Img.data[I])
		};
		let (R, G, B) = At(Img.width - 3, 3);
		assert!(R > 180 && G < 90 && B < 90, "top-right should be red, got {:?}", (R, G, B));
		let (R, _, _) = At(Img.width - 3, Img.height - 3);
		assert!(R < 120, "bottom-right should not be red");
		let _ = std::fs::remove_dir_all(&Dir);

	}

	struct Seen {
		key: u64,
		dropped: bool,
		urgent: bool,
		priority: i32,
	}

	struct GatedPool {
		pool: ThumbPool,
		seen: Receiver<Seen>,
		entered: Receiver<u64>,
		gate: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
	}

	impl GatedPool {
		fn new(Workers: usize) -> Self {

			let (Tx, Seen) = crossbeam_channel::unbounded();
			let (Etx, Entered) = crossbeam_channel::unbounded();
			let Gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
			let G = Gate.clone();
			let Pool = ThumbPool::new(Workers, move |R| {
				let Priority = unsafe { windows::Win32::System::Threading::GetThreadPriority(GetCurrentThread()) };
				if R.key < 100 && !R.dropped {
					let _ = Etx.send(R.key);
					let (M, Cv) = &*G;
					let _guard = Cv.wait_while(M.lock().unwrap(), |Open| !*Open).unwrap();
				}
				let _ = Tx.send(Seen { key: R.key, dropped: R.dropped, urgent: R.urgent, priority: Priority });
			});
			Self { pool: Pool, seen: Seen, entered: Entered, gate: Gate }

		}

		fn open(&self) {

			*self.gate.0.lock().unwrap() = true;
			self.gate.1.notify_all();

		}

		fn ask(&self, Key: u64, Urgent: bool) {
			self.ask_named(Key, Urgent, "fw-thumb-no-such-file.jpg");
		}

		fn ask_named(&self, Key: u64, Urgent: bool, Name: &str) {

			let mut R = Request::new(Key, std::env::temp_dir().join(Name), 64, Kind::Thumbnail);
			R.urgent = Urgent;
			self.pool.request(R);

		}
	}

	const WAIT: std::time::Duration = std::time::Duration::from_secs(30);

	#[test]
	fn a_burst_of_urgent_requests_keeps_only_the_newest() {

		let t = GatedPool::new(1);
		for Key in 1..=2usize as u64 {
			t.ask(Key, true);
			assert_eq!(t.entered.recv_timeout(WAIT).unwrap(), Key, "the lane thread took it");
		}
		for Key in 100..110u64 {
			t.ask(Key, true);
		}
		let mut Dropped = Vec::new();
		for _ in 0..(10 - 2usize) {
			let S = t.seen.recv_timeout(WAIT).unwrap();
			assert!(S.dropped && S.urgent, "an older request was answered as dropped");
			Dropped.push(S.key);
		}
		Dropped.sort_unstable();
		assert_eq!(Dropped, (100..110 - 2usize as u64).collect::<Vec<_>>(), "the oldest ones are the dropped");
		assert!(t.seen.try_recv().is_err(), "nothing else was answered while the lane was busy");
		t.open();
		let mut Made = Vec::new();
		while Made.len() < 2usize + 2usize {
			let S = t.seen.recv_timeout(WAIT).unwrap();
			assert!(!S.dropped && S.urgent);
			Made.push(S.key);
		}
		Made.sort_unstable();
		let mut Want: Vec<u64> = (1..=2usize as u64).chain(110 - 2usize as u64..110).collect();
		Want.sort_unstable();
		assert_eq!(Made, Want, "the two that were being made and the newest waiting ones");

	}

	#[test]
	fn an_urgent_request_does_not_wait_for_busy_workers() {

		let t = GatedPool::new(2);
		t.ask(1, false);
		t.ask(2, false);
		let mut Stopped = [t.entered.recv_timeout(WAIT).unwrap(), t.entered.recv_timeout(WAIT).unwrap()];
		Stopped.sort_unstable();
		assert_eq!(Stopped, [1, 2], "both workers are stopped on a tile");
		t.ask(150, true);
		let S = t.seen.recv_timeout(WAIT).expect("the urgent request is answered while the workers are busy");
		assert_eq!((S.key, S.dropped, S.urgent), (150, false, true));
		assert_eq!(S.priority, 0, "the lane runs at normal priority");
		t.open();
		let mut Workers = Vec::new();
		for _ in 0..2 {
			Workers.push(t.seen.recv_timeout(WAIT).unwrap());
		}
		assert!(Workers.iter().all(|w| !w.urgent && w.priority < 0), "the workers run below normal priority");

	}

	#[test]
	fn a_picture_does_not_wait_for_slow_thumbnail_handlers() {

		let t = GatedPool::new(2);
		t.ask_named(1, false, "fw-thumb-no-such-file.skp");
		t.ask_named(2, false, "fw-thumb-no-such-file.3dm");
		let mut Stopped = [t.entered.recv_timeout(WAIT).unwrap(), t.entered.recv_timeout(WAIT).unwrap()];
		Stopped.sort_unstable();
		assert_eq!(Stopped, [1, 2], "both workers are stopped on a slow handler file");
		t.ask_named(150, false, "fw-thumb-no-such-file.jpg");
		let S = t.seen.recv_timeout(WAIT).expect("the picture is answered while the workers are busy");
		assert_eq!((S.key, S.dropped, S.urgent), (150, false, false));
		t.open();
		for _ in 0..2 {
			assert!(t.seen.recv_timeout(WAIT).unwrap().key < 100, "the slow files are answered after the gate opens");
		}

	}

	#[test]
	fn only_a_read_only_or_system_folder_can_have_an_icon_of_its_own() {

		assert!(!folder_has_own_icon(0x10u32));
		assert!(!folder_has_own_icon(0x10u32 | 0x2), "hidden");
		assert!(!folder_has_own_icon(0x10u32 | 0x20 | 0x2000), "archive, not indexed");
		assert!(folder_has_own_icon(0x10u32 | 0x1));
		assert!(folder_has_own_icon(0x10u32 | 0x4));
		assert!(folder_has_own_icon(0x10u32 | 0x1 | 0x4 | 0x2));

	}

	#[test]
	fn a_folder_with_its_own_icon_gets_its_own_picture() {

		let Base = std::env::temp_dir().join(format!("fw-foldericon-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		let (Plain, Own) = (Base.join("plain"), Base.join("own"));
		std::fs::create_dir_all(&Plain).unwrap();
		std::fs::create_dir_all(&Own).unwrap();
		crate::folder_custom::set_folder_icon(&Own, Some((r"C:\Windows\System32\shell32.dll", 15))).unwrap();
		let AttrsOf = |P: &Path| unsafe { windows::Win32::Storage::FileSystem::GetFileAttributesW(windows::core::PCWSTR(crate::wide::wide(P).as_ptr())) };
		let (APlain, AOwn) = (AttrsOf(&Plain), AttrsOf(&Own));
		let (IPlain, IOwn) = (get_image(&Plain, 32, Kind::Icon).unwrap(), get_image(&Own, 32, Kind::Icon).unwrap());
		let (TPlain, TOwn) = (get_image(&Plain, 32, Kind::Thumbnail).unwrap(), get_image(&Own, 32, Kind::Thumbnail).unwrap());
		let _ = crate::folder_custom::set_folder_icon(&Own, None);
		let _ = std::fs::remove_dir_all(&Base);
		assert!(!folder_has_own_icon(APlain) && folder_has_own_icon(AOwn), "plain {APlain:#x}, customised {AOwn:#x}");
		assert!(IPlain.data != IOwn.data, "the customised folder's picture is the plain folder's");
		assert!(TPlain.data != TOwn.data, "the customised folder's thumbnail must keep its custom icon");

	}

	#[test]
	fn a_plain_folder_request_gets_the_icon_of_a_folder_and_the_picture_of_a_file() {

		let Base = std::env::temp_dir().join(format!("fw-plainfolder-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		std::fs::create_dir_all(&Base).unwrap();
		let Photo = Base.join("photo.png");
		image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 30, 30, 255])).save(&Photo).unwrap();
		let Ask = |path: &Path| {
			let mut R = Request::new(1, path.to_path_buf(), 32, Kind::Thumbnail);
			R.plain_folder = true;
			make_or_read(&R).unwrap()
		};
		let (Folder, Icon) = (Ask(&Base), get_image(&Base, 32, Kind::Icon).unwrap());
		let (File, Picture) = (Ask(&Photo), get_image(&Photo, 32, Kind::Thumbnail).unwrap());
		let _ = std::fs::remove_dir_all(&Base);
		assert!(Folder.data == Icon.data, "the folder is not its plain icon");
		assert!(File.data == Picture.data, "the file lost its picture");

	}

	#[test]
	fn an_unmarked_folder_with_a_desktop_ini_is_drawn_plain() {

		let Base = std::env::temp_dir().join(format!("fw-foldericon-unmarked-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Base);
		let (Plain, Recycle) = (Base.join("plain"), Base.join("#recycle"));
		std::fs::create_dir_all(&Plain).unwrap();
		std::fs::create_dir_all(&Recycle).unwrap();
		std::fs::write(Recycle.join("desktop.ini"), "[.ShellClassInfo]\r\nIconFile=%SystemRoot%\\system32\\SHELL32.dll\r\nIconIndex=32\r\n").unwrap();
		let (IPlain, IRecycle) = (get_image(&Plain, 32, Kind::Icon).unwrap(), get_image(&Recycle, 32, Kind::Icon).unwrap());
		let _ = std::fs::remove_dir_all(&Base);
		assert!(IPlain.data == IRecycle.data, "an unmarked folder took the icon its desktop.ini names");

	}

	#[test]
	fn icon_for_exe_and_folder() {

		let Exe = PathBuf::from(r"C:\Windows\explorer.exe");
		let Img = get_image(&Exe, 32, Kind::Icon).unwrap();
		assert!(Img.width >= 32 && Img.height >= 32);
		assert!(Img.data.chunks_exact(4).any(|p| p[3] > 0));
		let Dir = get_image(Path::new(r"C:\Windows"), 32, Kind::Icon).unwrap();
		assert!(Dir.width > 0);

	}

	fn solid_bmp_16x16(R: u8, G: u8, B: u8) -> Vec<u8> {

		let PixelBytes = 16 * 16 * 3u32;
		let FileSize = 54 + PixelBytes;
		let mut Out = Vec::with_capacity(FileSize as usize);
		Out.extend_from_slice(b"BM");
		Out.extend_from_slice(&FileSize.to_le_bytes());
		Out.extend_from_slice(&0u32.to_le_bytes());
		Out.extend_from_slice(&54u32.to_le_bytes());
		Out.extend_from_slice(&40u32.to_le_bytes());
		Out.extend_from_slice(&16i32.to_le_bytes());
		Out.extend_from_slice(&16i32.to_le_bytes());
		Out.extend_from_slice(&1u16.to_le_bytes());
		Out.extend_from_slice(&24u16.to_le_bytes());
		Out.extend_from_slice(&0u32.to_le_bytes());
		Out.extend_from_slice(&PixelBytes.to_le_bytes());
		Out.extend_from_slice(&2835i32.to_le_bytes());
		Out.extend_from_slice(&2835i32.to_le_bytes());
		Out.extend_from_slice(&0u32.to_le_bytes());
		Out.extend_from_slice(&0u32.to_le_bytes());
		for _ in 0..(16 * 16) {
			Out.extend_from_slice(&[B, G, R]);
		}
		Out

	}

	#[test]
	fn named_refresh_leaves_neighbours_alone_until_f5() {

		let Dir = Path::new("named-refresh-4192");
		let Name = "a.b.JPG";
		refresh_named_pictures(Dir, &[Name.into()]);
		let First = picture_generation(Dir, Name);
		assert_ne!(First, 0);
		assert_eq!(picture_generation(Dir, "a.b.NEF"), 0);
		refresh_named_pictures(Dir, &[Name.into()]);
		assert_ne!(picture_generation(Dir, Name), First);
		refresh_pictures_of(Dir);
		assert_eq!(picture_generation(Dir, Name), refresh_generation(Dir));
		assert_ne!(picture_generation(Dir, "a.b.NEF"), 0);

	}

	#[test]
	fn refresh_pictures_of_bumps_generation_for_that_folder_only() {

		let a = PathBuf::from(format!(r"C:\fw-refresh-gen-{}\AlbumA", std::process::id()));
		let ASlash = PathBuf::from(format!(r"c:\fw-refresh-gen-{}\albuma\", std::process::id()));
		let B = PathBuf::from(format!(r"C:\fw-refresh-gen-{}\AlbumB", std::process::id()));
		assert_eq!(refresh_generation(&a), 0);
		assert_eq!(refresh_generation(&B), 0);
		refresh_pictures_of(&a);
		let G1 = refresh_generation(&a);
		assert!(G1 >= 1);
		assert_eq!(refresh_generation(&ASlash), G1);
		assert_eq!(refresh_generation(&B), 0, "unrelated folders stay untouched");
		refresh_pictures_of(&ASlash);
		assert!(refresh_generation(&a) > G1);

	}

	#[test]
	fn refresh_pictures_of_bypasses_stale_disk_cache_and_rebuilds_same_mtime_image() {

		let Base = std::env::temp_dir().join(format!(
			"fw-thumb-f5-{}-{}",
			std::process::id(),
			std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
		));
		let Folder = Base.join("photos");
		let CacheDir = Base.join("cache");
		std::fs::create_dir_all(&Folder).unwrap();
		let ImgPath = Folder.join("shot.bmp");
		std::fs::write(&ImgPath, solid_bmp_16x16(240, 10, 10)).unwrap();
		let PreservedMtime = std::fs::metadata(&ImgPath).unwrap().modified().unwrap();
		let Size = std::fs::metadata(&ImgPath).unwrap().len();
		let MtimeNs = PreservedMtime.duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64;

		let Store = Arc::new(crate::thumb_disk::Store::new(CacheDir, 16 << 20));
		let Key = crate::thumb_disk::Key::new(&ImgPath, Size, MtimeNs, 64, 0, 1);
		let Red = crate::look::decode::own_picture_thumbnail(&ImgPath, 64).unwrap();
		assert!(Store.put(&Key, &Red));

		std::fs::write(&ImgPath, solid_bmp_16x16(10, 10, 240)).unwrap();
		std::fs::OpenOptions::new().write(true).open(&ImgPath).unwrap().set_modified(PreservedMtime).unwrap();
		assert_eq!(std::fs::metadata(&ImgPath).unwrap().len(), Size);

		let Req = Request::new(1, ImgPath.clone(), 64, Kind::Thumbnail);
		let Before = make_or_read_with_cache(&Req, |_, _, _, _| Some((Store.clone(), Key.clone()))).unwrap();
		assert!(Before.data[2] > 180 && Before.data[0] < 80, "expected cached red BGRA, got {:?}", &Before.data[..4]);

		refresh_pictures_of(&Folder);
		let After = make_or_read_with_cache(&Req, |_, _, _, _| Some((Store.clone(), Key.clone()))).unwrap();
		assert!(After.data[0] > 180 && After.data[2] < 80, "expected rebuilt blue BGRA, got {:?}", &After.data[..4]);

		let CachedAgain = Store.get(&Key).unwrap();
		assert!(CachedAgain.data[0] > 180 && CachedAgain.data[2] < 80, "disk cache should hold the rebuilt blue image");
		let _ = std::fs::remove_dir_all(&Base);

	}

	#[test]
	fn a_phones_items_are_told_from_other_names() {

		let Phone = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#vid_04e8&pid_6860&ms_comp_mtp&samsung_android#8&35eb5018&0&0000#{6ac27878-a6fa-4155-ba85-f98f491d4f33}\SID-{10001,,114154254336}\{88C035FA-0000-0000-0000-000000000000}";
		assert!(on_device(Path::new(Phone)));
		assert!(on_device(Path::new(&Phone.to_lowercase())), "letters' case does not matter");
		assert!(on_device(Path::new(r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\uuid:7d5896dc-d2be-4a2a-919d-0355b639a99d")));
		for Other in [
			r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
			r"::{645FF040-5081-101B-9F08-00AA002F954E}",
			r"C:\DCIM\Camera\a.jpg",
			r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
			"",
		] {
			assert!(!on_device(Path::new(Other)), "{Other}");
		}

	}

	#[test]
	fn a_phones_pictures_are_made_two_at_a_time() {

		let Phone = |N: u64| PathBuf::from(format!(r"::{{20D04FE0-3AEA-1069-A2D8-08002B30309D}}\\\?\usb#vid_04e8&pid_6860#{{6ac27878}}\SID-{{10001,,1}}\{{{N:08X}-0000-0000-0000-000000000000}}"));
		let mut Stack: Vec<Request> = (1..=3).map(|N| Request::new(N, Phone(N), 96, Kind::Thumbnail)).collect();
		Stack.push(Request::new(9, std::env::temp_dir().join("a.jpg"), 96, Kind::Thumbnail));
		let Busy = AtomicUsize::new(0);
		let Take = |Stack: &mut Vec<Request>| take_next(Stack, false, &Busy).map(|R| R.key);
		assert_eq!(Take(&mut Stack), Some(1));
		assert_eq!(Take(&mut Stack), Some(2));
		assert_eq!(Take(&mut Stack), Some(9), "a third of the phone's waits: the disk's picture goes first");
		assert_eq!(Take(&mut Stack), None, "only the phone's is left, and two of its are being made");
		Busy.fetch_sub(1, Ordering::SeqCst);
		assert_eq!(Take(&mut Stack), Some(3), "one of the phone's was made: the next one is taken");
		assert_eq!(Busy.load(Ordering::SeqCst), 2usize);

	}
}

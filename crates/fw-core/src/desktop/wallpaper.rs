use std::path::{Path, PathBuf};

use super::geom::{Rect, Rgb, Size};
use super::placement::{Position, TileAnchor};
use super::registry::{Hive, RegRead};

pub const KEY_DESKTOP: &str = r"Control Panel\Desktop";
pub const KEY_COLORS: &str = r"Control Panel\Colors";
pub const KEY_WALLPAPERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Wallpapers";
pub const KEY_VIRTUAL_DESKTOPS: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
	DesktopWallpaperCom,
	Registry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundKind {
	Picture,
	SolidColor,
	Slideshow,
	Spotlight,
	Unknown(u32),
}

impl BackgroundKind {
	pub fn from_registry(V: Option<u32>) -> Self {
		match V {
			None | Some(0) => BackgroundKind::Picture,
			Some(1) => BackgroundKind::SolidColor,
			Some(2) => BackgroundKind::Slideshow,
			Some(3) => BackgroundKind::Spotlight,
			Some(n) => BackgroundKind::Unknown(n),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SlideshowInfo {
	pub enabled: bool,
	pub running: bool,
	pub disabled_by_remote_session: bool,
	pub shuffle: bool,
	pub tick_ms: u32,
}

impl SlideshowInfo {
	pub fn from_com(State: i32, Options: i32, TickMs: u32) -> Self {
		SlideshowInfo { enabled: State & 1 != 0, running: State & 2 != 0, disabled_by_remote_session: State & 4 != 0, shuffle: Options & 1 != 0, tick_ms: TickMs }
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorWallpaper {
	pub device: String,
	pub rect: Rect,
	pub picture: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopWallpaperValue {
	pub desktop: String,
	pub current: bool,
	pub picture: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wallpaper {
	pub source: Source,
	pub monitors: Vec<MonitorWallpaper>,
	pub position: Position,
	pub position_assumed: bool,
	pub background: Rgb,
	pub kind: BackgroundKind,
	pub slideshow: Option<SlideshowInfo>,
	pub per_desktop: Vec<DesktopWallpaperValue>,
}

impl Wallpaper {
	pub fn pictures(&self) -> Vec<Option<PathBuf>> {
		self.pictures_with(&|_| true)
	}

	pub fn pictures_with(&self, Readable: &dyn Fn(&Path) -> bool) -> Vec<Option<PathBuf>> {

		let Own = (self.source == Source::Registry)
			.then(|| self.per_desktop.iter().find(|D| D.current).and_then(|D| D.picture.clone()))
			.flatten()
			.filter(|P| Readable(P));
		self.monitors
			.iter()
			.map(|M| {
				if self.kind == BackgroundKind::SolidColor {
					return None;
				}
				match (&Own, &M.picture) {
					(Some(_), Some(P)) if !is_transcoded_copy(P) && Readable(P) => Some(P.clone()),
					_ => Own.clone().or_else(|| M.picture.clone()),
				}
			})
			.collect()

	}
}

pub fn read_registry(Reg: &dyn RegRead, Monitors: &[(String, Rect)]) -> Wallpaper {

	let Cu = Hive::CurrentUser;
	let path = Reg.string(Cu, KEY_DESKTOP, "WallPaper").map(|S| S.trim().to_string()).filter(|S| !S.is_empty()).map(PathBuf::from);
	let Style = Reg.string(Cu, KEY_DESKTOP, "WallpaperStyle").unwrap_or_default();
	let Tile = Reg.string(Cu, KEY_DESKTOP, "TileWallpaper").unwrap_or_default();
	let Parsed = Position::from_registry(&Style, &Tile);
	let Background = Reg.string(Cu, KEY_COLORS, "Background").and_then(|S| Rgb::parse_triple(&S)).unwrap_or_default();
	Wallpaper {
		source: Source::Registry,
		monitors: Monitors.iter().map(|(D, R)| MonitorWallpaper { device: D.clone(), rect: *R, picture: path.clone() }).collect(),
		position: Parsed.unwrap_or(Position::Fill),
		position_assumed: Parsed.is_none(),
		background: Background,
		kind: BackgroundKind::from_registry(Reg.dword(Cu, KEY_WALLPAPERS, "BackgroundType")),
		slideshow: None,
		per_desktop: virtual_desktops(Reg),
	}

}

pub fn guid_string(b: &[u8]) -> Option<String> {

	let b: &[u8; 16] = b.try_into().ok()?;
	let D1 = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
	let D2 = u16::from_le_bytes([b[4], b[5]]);
	let D3 = u16::from_le_bytes([b[6], b[7]]);
	Some(format!(
		"{{{D1:08x}-{D2:04x}-{D3:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
		b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
	))

}

pub fn virtual_desktops(Reg: &dyn RegRead) -> Vec<DesktopWallpaperValue> {

	let Cu = Hive::CurrentUser;
	let Some(Ids) = Reg.binary(Cu, KEY_VIRTUAL_DESKTOPS, "VirtualDesktopIDs") else { return Vec::new() };
	let Current = Reg.binary(Cu, KEY_VIRTUAL_DESKTOPS, "CurrentVirtualDesktop").and_then(|b| guid_string(&b));
	Ids.as_chunks::<16>()
		.0
		.iter()
		.filter_map(|C| guid_string(C))
		.map(|Guid| {
			let Key = format!(r"{KEY_VIRTUAL_DESKTOPS}\Desktops\{Guid}");
			let Picture = Reg.string(Cu, &Key, "Wallpaper").map(|S| S.trim().to_string()).filter(|S| !S.is_empty()).map(PathBuf::from);
			DesktopWallpaperValue { current: Current.as_deref().is_some_and(|C| C.eq_ignore_ascii_case(&Guid)), desktop: Guid, picture: Picture }
		})
		.collect()

}

pub fn is_transcoded_copy(P: &Path) -> bool {
	P.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_ascii_lowercase().starts_with("transcodedwallpaper"))
}

pub fn sniff_format(Head: &[u8]) -> Option<&'static str> {
	if Head.starts_with(&[0x89, b'P', b'N', b'G']) {
		Some("png")
	} else if Head.starts_with(&[0xFF, 0xD8, 0xFF]) {
		Some("jpeg")
	} else if Head.starts_with(b"BM") {
		Some("bmp")
	} else if Head.len() >= 12 && &Head[..4] == b"RIFF" && &Head[8..12] == b"WEBP" {
		Some("webp")
	} else if Head.starts_with(b"GIF8") {
		Some("gif")
	} else if Head.starts_with(&[0x49, 0x49, 0xBC]) {
		Some("jxr")
	} else if Head.starts_with(&[b'I', b'I', 0x2A, 0]) || Head.starts_with(&[b'M', b'M', 0, 0x2A]) {
		Some("tiff")
	} else {
		None
	}
}

pub fn is_wallpaper_setting_change(Wparam: usize) -> bool {
	Wparam == 0x14
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
	SettingChange,
	RegistryKey(&'static str),
	ThemesFolder,
	Manual,
}

pub const WATCHED_KEYS: [&str; 3] = [KEY_DESKTOP, KEY_WALLPAPERS, KEY_VIRTUAL_DESKTOPS];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
	pub modified_ms: i64,
	pub size: u64,
}

pub trait Stamper {
	fn stamp(&self, path: &Path) -> Option<FileStamp>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Changed {
	pub first: bool,
	pub monitors: bool,
	pub pictures: bool,
	pub rewritten: bool,
	pub position: bool,
	pub background: bool,
	pub kind: bool,
}

impl Changed {
	pub fn any(&self) -> bool {
		self.first || self.monitors || self.pictures || self.rewritten || self.position || self.background || self.kind
	}
}

#[derive(Default)]
pub struct Tracker {
	last: Option<(Wallpaper, Vec<Option<FileStamp>>)>,
}

type NormalizedMonitors = Vec<(String, Rect, Option<PathBuf>, Option<FileStamp>)>;

fn normalized_monitors(W: &Wallpaper, Stamps: &[Option<FileStamp>]) -> NormalizedMonitors {

	let Pics = W.pictures();
	let mut Entries: NormalizedMonitors = W
		.monitors
		.iter()
		.enumerate()
		.map(|(I, M)| (M.device.clone(), M.rect, Pics.get(I).cloned().flatten(), Stamps.get(I).copied().flatten()))
		.collect();
	Entries.sort_by(|A, b| (A.1.left, A.1.top, &A.0).cmp(&(b.1.left, b.1.top, &b.0)));
	Entries

}

impl Tracker {
	pub fn update(&mut self, Now: Wallpaper, Stamper: &dyn Stamper) -> Option<Changed> {

		let Stamps: Vec<Option<FileStamp>> = Now.pictures().iter().map(|P| P.as_deref().and_then(|P| Stamper.stamp(P))).collect();
		let Changed = match &self.last {
			None => Changed { first: true, ..Default::default() },
			Some((Old, OldStamps)) => {
				let A = normalized_monitors(Old, OldStamps);
				let b = normalized_monitors(&Now, &Stamps);
				let Monitors = A.iter().map(|E| (&E.0, E.1)).ne(b.iter().map(|E| (&E.0, E.1)));
				let Pictures = A.iter().map(|E| &E.2).ne(b.iter().map(|E| &E.2));
				let Rewritten = A.len() == b.len() && A.iter().zip(b.iter()).any(|(X, Y)| X.2 == Y.2 && X.3 != Y.3);
				Changed {
					first: false,
					monitors: Monitors,
					pictures: Pictures,
					rewritten: Rewritten,
					position: Old.position != Now.position,
					background: Old.background != Now.background,
					kind: Old.kind != Now.kind,
				}
			}
		};
		let Any = Changed.any();
		self.last = Some((Now, Stamps));
		Any.then_some(Changed)

	}
}

pub const RENDER_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheKey {
	pub path: String,
	pub modified_ms: i64,
	pub size: u64,
	pub target: Size,
	pub position: Position,
	pub background: Rgb,
	pub anchor: TileAnchor,
	pub placement: Option<(Rect, Rect)>,
}

impl CacheKey {
	pub fn new(
		path: &Path,
		Stamp: FileStamp,
		Monitor: Rect,
		VirtualScreen: Rect,
		Position: Position,
		Background: Rgb,
		Anchor: TileAnchor,
	) -> Self {

		let UsesArrangement = Position == Position::Span || (Position == Position::Tile && Anchor == TileAnchor::VirtualScreen);
		CacheKey {
			path: normalise_path(path),
			modified_ms: Stamp.modified_ms,
			size: Stamp.size,
			target: Monitor.size(),
			position: Position,
			background: Background,
			anchor: if Position == Position::Tile { Anchor } else { TileAnchor::default() },
			placement: UsesArrangement.then_some((Monitor, VirtualScreen)),
		}

	}

	pub fn canonical(&self) -> String {

		let Place = match self.placement {
			Some((M, V)) => format!("{},{},{},{}|{},{},{},{}", M.left, M.top, M.right, M.bottom, V.left, V.top, V.right, V.bottom),
			None => "-".into(),
		};
		format!(
			"rfwall{RENDER_VERSION}|{}|{}|{}|{}x{}|{}|{},{},{}|{:?}|{Place}",
			self.path,
			self.modified_ms,
			self.size,
			self.target.w,
			self.target.h,
			self.position.to_dwpos(),
			self.background.0,
			self.background.1,
			self.background.2,
			self.anchor,
		)

	}
}

pub fn normalise_path(P: &Path) -> String {

	let S = P.to_string_lossy().replace('/', "\\");
	S.strip_prefix(r"\\?\").unwrap_or(&S).to_lowercase()

}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::desktop::registry::MemRegistry;

	fn mons() -> Vec<(String, Rect)> {
		vec![("A".into(), Rect::new(0, 0, 1920, 1080)), ("B".into(), Rect::new(-1440, -560, 0, 2000))]
	}

	fn base() -> MemRegistry {
		MemRegistry::new()
			.cu_string(KEY_DESKTOP, "WallPaper", r"C:\Users\x\AppData\Roaming\Microsoft\Windows\Themes\TranscodedWallpaper")
			.cu_string(KEY_DESKTOP, "WallpaperStyle", "10")
			.cu_string(KEY_DESKTOP, "TileWallpaper", "0")
			.cu_string(KEY_COLORS, "Background", "195 0 82")
			.cu_dword(KEY_WALLPAPERS, "BackgroundType", 0)
	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn registry_fallback_reads_the_observed_values() {

		let W = read_registry(&base(), &mons());
		assert_eq!(W.source, Source::Registry);
		assert_eq!(W.position, Position::Fill);
		assert!(!W.position_assumed);
		assert_eq!(W.background, Rgb(195, 0, 82));
		assert_eq!(W.kind, BackgroundKind::Picture);
		assert_eq!(W.monitors.len(), 2);
		assert!(W.monitors.iter().all(|m| m.picture.as_deref().is_some_and(is_transcoded_copy)));
		assert!(W.per_desktop.is_empty());

	}

	#[test]
	fn registry_fallback_empty_and_odd_cases() {

		let W = read_registry(&MemRegistry::new(), &mons());
		assert!(W.monitors.iter().all(|m| m.picture.is_none()));
		assert_eq!(W.background, Rgb(0, 0, 0));
		assert!(W.position_assumed && W.position == Position::Fill);
		let R = MemRegistry::new().cu_string(KEY_DESKTOP, "WallPaper", "  ");
		assert!(read_registry(&R, &mons()).monitors[0].picture.is_none());
		let R = base().cu_string(KEY_DESKTOP, "WallpaperStyle", "0").cu_string(KEY_DESKTOP, "TileWallpaper", "1");
		assert_eq!(read_registry(&R, &mons()).position, Position::Tile);
		let R = base().cu_string(KEY_DESKTOP, "WallpaperStyle", "99");
		let W = read_registry(&R, &mons());
		assert!(W.position_assumed && W.position == Position::Fill);
		let R = base().cu_string(KEY_COLORS, "Background", "red");
		assert_eq!(read_registry(&R, &mons()).background, Rgb(0, 0, 0));
		let R = base().cu_dword(KEY_WALLPAPERS, "BackgroundType", 1);
		let W = read_registry(&R, &mons());
		assert_eq!(W.kind, BackgroundKind::SolidColor);
		assert!(W.pictures().iter().all(|p| p.is_none()));
		assert_eq!(BackgroundKind::from_registry(Some(7)), BackgroundKind::Unknown(7));
		assert_eq!(BackgroundKind::from_registry(Some(3)), BackgroundKind::Spotlight);
		assert_eq!(BackgroundKind::from_registry(Some(2)), BackgroundKind::Slideshow);

	}

	fn guid_bytes(D1: u32, D2: u16, D3: u16, D4: [u8; 8]) -> Vec<u8> {

		let mut V = D1.to_le_bytes().to_vec();
		V.extend(D2.to_le_bytes());
		V.extend(D3.to_le_bytes());
		V.extend(D4);
		V

	}

	#[test]
	fn guid_strings_use_windows_byte_order() {

		let b = guid_bytes(0x1122_3344, 0x5566, 0x7788, [0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x00]);
		assert_eq!(guid_string(&b).as_deref(), Some("{11223344-5566-7788-99aa-bbccddeeff00}"));
		assert_eq!(guid_string(&b[..15]), None);

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn per_virtual_desktop_values() {

		let A = guid_bytes(0xAAAA_0001, 1, 2, [3; 8]);
		let b = guid_bytes(0xBBBB_0002, 4, 5, [6; 8]);
		let (Ga, Gb) = (guid_string(&A).unwrap(), guid_string(&b).unwrap());
		let Both: Vec<u8> = A.iter().chain(b.iter()).copied().collect();
		let R = base()
			.cu_binary(KEY_VIRTUAL_DESKTOPS, "VirtualDesktopIDs", &Both)
			.cu_binary(KEY_VIRTUAL_DESKTOPS, "CurrentVirtualDesktop", &b)
			.cu_string(&format!(r"{KEY_VIRTUAL_DESKTOPS}\Desktops\{Ga}"), "Wallpaper", r"D:\one.jpg")
			.cu_string(&format!(r"{KEY_VIRTUAL_DESKTOPS}\Desktops\{}", Gb.to_uppercase()), "Wallpaper", r"D:\two.png");
		let W = read_registry(&R, &mons());
		assert_eq!(W.per_desktop.len(), 2);
		assert_eq!(W.per_desktop[0].desktop, Ga);
		assert!(!W.per_desktop[0].current && W.per_desktop[1].current);
		assert_eq!(W.per_desktop[1].picture.as_deref(), Some(Path::new(r"D:\two.png")));
		assert!(W.pictures().iter().all(|p| p.as_deref() == Some(Path::new(r"D:\two.png"))));
		let mut C = W.clone();
		C.source = Source::DesktopWallpaperCom;
		assert!(C.pictures().iter().all(|p| p.as_deref().is_some_and(is_transcoded_copy)));
		assert!(W.pictures_with(&|p| is_transcoded_copy(p)).iter().all(|p| p.as_deref().is_some_and(is_transcoded_copy)));
		let mut SetByCall = W.clone();
		for M in &mut SetByCall.monitors {
			M.picture = Some(PathBuf::from(r"D:\new.png"));
		}
		assert!(SetByCall.pictures().iter().all(|p| p.as_deref() == Some(Path::new(r"D:\new.png"))));
		assert!(SetByCall.pictures_with(&|p| p != Path::new(r"D:\new.png")).iter().all(|p| p.as_deref() == Some(Path::new(r"D:\two.png"))));
		let R2 = base().cu_binary(KEY_VIRTUAL_DESKTOPS, "VirtualDesktopIDs", &A).cu_binary(KEY_VIRTUAL_DESKTOPS, "CurrentVirtualDesktop", &A);
		let W2 = read_registry(&R2, &mons());
		assert!(W2.per_desktop[0].current && W2.per_desktop[0].picture.is_none());
		assert!(W2.pictures()[0].as_deref().is_some_and(is_transcoded_copy));

	}

	#[test]
	fn slideshow_flags() {

		let S = SlideshowInfo::from_com(3, 1, 600_000);
		assert!(S.enabled && S.running && S.shuffle && !S.disabled_by_remote_session);
		assert!(SlideshowInfo::from_com(4, 0, 0).disabled_by_remote_session);
		assert_eq!(SlideshowInfo::from_com(0, 0, 0), SlideshowInfo::default());

	}

	#[test]

	#[cfg_attr(not(windows), ignore = "Windows paths and APIs; a Unix test comes when the Mac port uses this")]
	fn file_types_are_sniffed_from_bytes() {

		assert_eq!(sniff_format(&[0x89, b'P', b'N', b'G', 13, 10, 26, 10]), Some("png"));
		assert_eq!(sniff_format(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpeg"));
		assert_eq!(sniff_format(b"BM\x00\x00"), Some("bmp"));
		assert_eq!(sniff_format(b"RIFF\x10\0\0\0WEBPVP8 "), Some("webp"));
		assert_eq!(sniff_format(b"RIFF\x10\0\0\0WAVEfmt "), None);
		assert_eq!(sniff_format(b"GIF89a"), Some("gif"));
		assert_eq!(sniff_format(&[0x49, 0x49, 0xBC, 0x01]), Some("jxr"));
		assert_eq!(sniff_format(b"%PDF-1.7"), None);
		assert_eq!(sniff_format(&[]), None);
		assert!(is_transcoded_copy(Path::new(r"C:\a\Themes\TranscodedWallpaper")));
		assert!(is_transcoded_copy(Path::new(r"C:\a\Themes\TranscodedWallpaperCache\x\transcodedwallpaper_1f")));
		assert!(!is_transcoded_copy(Path::new(r"C:\a\photo.jpg")));

	}

	#[test]
	fn setting_change_message() {

		assert!(is_wallpaper_setting_change(0x14));
		assert!(!is_wallpaper_setting_change(0x2F));
		assert!(!is_wallpaper_setting_change(0));

	}

	struct FakeStamps(std::cell::RefCell<Vec<(PathBuf, FileStamp)>>);
	impl Stamper for FakeStamps {
		fn stamp(&self, P: &Path) -> Option<FileStamp> {
			self.0.borrow().iter().find(|(Q, _)| Q == P).map(|(_, S)| *S)
		}
	}

	#[test]
	fn the_tracker_tells_what_changed() {

		let Stamps = FakeStamps(std::cell::RefCell::new(vec![(PathBuf::from(r"D:\a.png"), FileStamp { modified_ms: 10, size: 5 })]));
		let Mk = |Pic: &str, Pos: Position, Bg: Rgb| {
			let mut W = read_registry(&MemRegistry::new(), &mons());
			for M in &mut W.monitors {
				M.picture = Some(PathBuf::from(Pic));
			}
			W.position = Pos;
			W.background = Bg;
			W
		};
		let mut T = Tracker::default();
		assert!(T.update(Mk(r"D:\a.png", Position::Fill, Rgb(0, 0, 0)), &Stamps).unwrap().first);
		assert_eq!(T.update(Mk(r"D:\a.png", Position::Fill, Rgb(0, 0, 0)), &Stamps), None);
		let C = T.update(Mk(r"D:\a.png", Position::Fit, Rgb(0, 0, 0)), &Stamps).unwrap();
		assert!(C.position && !C.pictures && !C.rewritten && !C.background);
		let C = T.update(Mk(r"D:\a.png", Position::Fit, Rgb(1, 2, 3)), &Stamps).unwrap();
		assert!(C.background && !C.position);
		Stamps.0.borrow_mut()[0].1 = FileStamp { modified_ms: 99, size: 5 };
		let C = T.update(Mk(r"D:\a.png", Position::Fit, Rgb(1, 2, 3)), &Stamps).unwrap();
		assert!(C.rewritten && !C.pictures);
		assert_eq!(T.update(Mk(r"D:\a.png", Position::Fit, Rgb(1, 2, 3)), &Stamps), None);
		let C = T.update(Mk(r"D:\b.png", Position::Fit, Rgb(1, 2, 3)), &Stamps).unwrap();
		assert!(C.pictures && !C.rewritten);
		let mut W = Mk(r"D:\b.png", Position::Fit, Rgb(1, 2, 3));
		W.monitors.push(MonitorWallpaper { device: "C".into(), rect: Rect::new(1920, 0, 3840, 1080), picture: Some(PathBuf::from(r"D:\b.png")) });
		assert!(T.update(W, &Stamps).unwrap().monitors);

	}

	#[test]
	fn tracker_reports_in_place_rewrite_even_when_another_monitor_changes_path() {

		let Stamps = FakeStamps(std::cell::RefCell::new(vec![
			(PathBuf::from(r"D:\a.png"), FileStamp { modified_ms: 10, size: 5 }),
			(PathBuf::from(r"D:\same.jpg"), FileStamp { modified_ms: 20, size: 7 }),
			(PathBuf::from(r"D:\b.png"), FileStamp { modified_ms: 30, size: 9 }),
		]));
		let Mk = |P0: &str, P1: &str| Wallpaper {
			source: Source::DesktopWallpaperCom,
			monitors: vec![
				MonitorWallpaper { device: "M1".into(), rect: Rect::new(0, 0, 1920, 1080), picture: Some(PathBuf::from(P0)) },
				MonitorWallpaper { device: "M2".into(), rect: Rect::new(1920, 0, 3840, 1080), picture: Some(PathBuf::from(P1)) },
			],
			position: Position::Fill,
			position_assumed: false,
			background: Rgb(0, 0, 0),
			kind: BackgroundKind::Picture,
			slideshow: None,
			per_desktop: Vec::new(),
		};
		let mut T = Tracker::default();
		assert!(T.update(Mk(r"D:\a.png", r"D:\same.jpg"), &Stamps).unwrap().first);
		Stamps.0.borrow_mut()[1].1 = FileStamp { modified_ms: 99, size: 8 };
		let C = T.update(Mk(r"D:\b.png", r"D:\same.jpg"), &Stamps).unwrap();
		assert!(C.pictures && C.rewritten);

	}

	#[allow(clippy::too_many_arguments)]
	fn key(path: &str, Mtime: i64, size: u64, Mon: Rect, V: Rect, Pos: Position, Bg: Rgb, Anchor: TileAnchor) -> CacheKey {
		CacheKey::new(Path::new(path), FileStamp { modified_ms: Mtime, size }, Mon, V, Pos, Bg, Anchor)
	}

	#[test]
	fn the_cache_key_changes_with_what_changes_the_pixels() {

		let M = Rect::new(0, 0, 1920, 1080);
		let V = Rect::new(-1440, -560, 1920, 2000);
		let Base = key(r"D:\a.png", 10, 5, M, V, Position::Fill, Rgb(0, 0, 0), TileAnchor::VirtualScreen);
		let Same = |K: &CacheKey| K.canonical() == Base.canonical();
		assert!(Same(&key(r"d:/A.PNG", 10, 5, M, V, Position::Fill, Rgb(0, 0, 0), TileAnchor::VirtualScreen)), "case and slash do not matter");
		assert!(Same(&key(r"\\?\D:\a.png", 10, 5, M, V, Position::Fill, Rgb(0, 0, 0), TileAnchor::VirtualScreen)), "nor does the long-path prefix");
		assert!(Same(&key(r"D:\a.png", 10, 5, M, Rect::new(0, 0, 1920, 1080), Position::Fill, Rgb(0, 0, 0), TileAnchor::VirtualScreen)));
		assert!(Same(&key(r"D:\a.png", 10, 5, M, V, Position::Fill, Rgb(0, 0, 0), TileAnchor::Monitor)), "anchor is only for tile");
		assert!(!Same(&key(r"D:\b.png", 10, 5, M, V, Position::Fill, Rgb(0, 0, 0), TileAnchor::VirtualScreen)), "path");
		assert!(!Same(&key(r"D:\a.png", 11, 5, M, V, Position::Fill, Rgb(0, 0, 0), TileAnchor::VirtualScreen)), "modified time (rewritten in place)");
		assert!(!Same(&key(r"D:\a.png", 10, 6, M, V, Position::Fill, Rgb(0, 0, 0), TileAnchor::VirtualScreen)), "size");
		assert!(!Same(&key(r"D:\a.png", 10, 5, Rect::new(0, 0, 2560, 1440), V, Position::Fill, Rgb(0, 0, 0), TileAnchor::VirtualScreen)), "target size");
		assert!(!Same(&key(r"D:\a.png", 10, 5, M, V, Position::Fit, Rgb(0, 0, 0), TileAnchor::VirtualScreen)), "mode");
		assert!(!Same(&key(r"D:\a.png", 10, 5, M, V, Position::Fill, Rgb(0, 0, 1), TileAnchor::VirtualScreen)), "bars are baked in");
		let S1 = key(r"D:\a.png", 10, 5, M, V, Position::Span, Rgb(0, 0, 0), TileAnchor::VirtualScreen);
		let S2 = key(r"D:\a.png", 10, 5, M, Rect::new(0, 0, 3840, 1080), Position::Span, Rgb(0, 0, 0), TileAnchor::VirtualScreen);
		assert_ne!(S1.canonical(), S2.canonical());
		let T1 = key(r"D:\a.png", 10, 5, M, V, Position::Tile, Rgb(0, 0, 0), TileAnchor::VirtualScreen);
		let T2 = key(r"D:\a.png", 10, 5, M, Rect::new(0, 0, 3840, 1080), Position::Tile, Rgb(0, 0, 0), TileAnchor::VirtualScreen);
		let T3 = key(r"D:\a.png", 10, 5, M, V, Position::Tile, Rgb(0, 0, 0), TileAnchor::Monitor);
		let T4 = key(r"D:\a.png", 10, 5, M, Rect::new(0, 0, 3840, 1080), Position::Tile, Rgb(0, 0, 0), TileAnchor::Monitor);
		assert_ne!(T1.canonical(), T2.canonical());
		assert_eq!(T3.canonical(), T4.canonical());
		assert!(Base.canonical().starts_with("rfwall2|d:\\a.png|10|5|1920x1080|4|"));

	}

	#[test]
	fn tracker_ignores_monitor_enumeration_order_when_wallpapers_match() {

		let Stamps = FakeStamps(std::cell::RefCell::new(vec![
			(PathBuf::from(r"D:\primary.png"), FileStamp { modified_ms: 10, size: 5 }),
			(PathBuf::from(r"D:\secondary.png"), FileStamp { modified_ms: 20, size: 7 }),
		]));
		let M1 = MonitorWallpaper { device: "M1".into(), rect: Rect::new(0, 0, 2560, 1440), picture: Some(PathBuf::from(r"D:\primary.png")) };
		let M2 = MonitorWallpaper { device: "M2".into(), rect: Rect::new(2560, 0, 4480, 1080), picture: Some(PathBuf::from(r"D:\secondary.png")) };
		let Wp = |Monitors: Vec<MonitorWallpaper>| Wallpaper {
			source: Source::DesktopWallpaperCom,
			monitors: Monitors,
			position: Position::Fill,
			position_assumed: false,
			background: Rgb(0, 0, 0),
			kind: BackgroundKind::Picture,
			slideshow: None,
			per_desktop: Vec::new(),
		};
		let mut T = Tracker::default();
		assert!(T.update(Wp(vec![M1.clone(), M2.clone()]), &Stamps).unwrap().first);
		assert_eq!(T.update(Wp(vec![M2, M1]), &Stamps), None, "reordered monitors must not fire a wallpaper change");

	}
}

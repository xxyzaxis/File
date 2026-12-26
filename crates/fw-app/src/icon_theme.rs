use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Arc, Mutex, OnceLock}, time::SystemTime};

use gpui::RenderImage;

use crate::icons::Category;
#[cfg(test)]
use crate::settings::IconThemePref;

fn raster_px(Requested: u32) -> u32 {
	Requested.max(16)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DirKind {
	Fixed,
	Scalable,
	Threshold,
}

#[derive(Clone, Debug)]
struct ThemeDir {
	rel: String,
	size: u32,
	scale: u32,
	min_size: u32,
	max_size: u32,
	threshold: u32,
	kind: DirKind,
}

#[derive(Clone)]
struct Theme {
	inherits: Vec<String>,
	dirs: Vec<ThemeDir>,
}

fn themes_dir() -> Option<PathBuf> {
	crate::settings::app_dir().map(|D| D.join("icon-themes"))
}

static THEME_CACHE: OnceLock<Mutex<HashMap<String, Option<(PathBuf, Theme)>>>> = OnceLock::new();
static EFFECTIVE_CACHE: OnceLock<Mutex<HashMap<(String, bool), String>>> = OnceLock::new();
static RESOLVED_CACHE: OnceLock<Mutex<HashMap<(String, String, u32), Option<PathBuf>>>> = OnceLock::new();
static DECODE_CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<RenderImage>>>>> = OnceLock::new();
static PACKS_CACHE: OnceLock<Mutex<Option<(Option<SystemTime>, Vec<String>)>>> = OnceLock::new();

pub fn clear_caches() {

	for Clear in [
		|| {
			if let Some(c) = THEME_CACHE.get() { c.lock().unwrap().clear(); }
		},
		|| {
			if let Some(c) = EFFECTIVE_CACHE.get() { c.lock().unwrap().clear(); }
		},
		|| {
			if let Some(c) = RESOLVED_CACHE.get() { c.lock().unwrap().clear(); }
		},
		|| {
			if let Some(c) = DECODE_CACHE.get() { c.lock().unwrap().clear(); }
		},
	] {
		Clear();
	}
	if let Some(c) = PACKS_CACHE.get() {
		*c.lock().unwrap() = None;
	}

}

pub fn refresh_packs() {

	if let Some(c) = THEME_CACHE.get() { c.lock().unwrap().clear(); }
	if let Some(c) = EFFECTIVE_CACHE.get() { c.lock().unwrap().clear(); }
	if let Some(c) = RESOLVED_CACHE.get() { c.lock().unwrap().clear(); }
	if let Some(c) = PACKS_CACHE.get() { *c.lock().unwrap() = None; }

}

pub fn available_packs() -> Vec<String> {

	let Cache = PACKS_CACHE.get_or_init(|| Mutex::new(None));
	let mut Cache = Cache.lock().unwrap();
	if let Some((_, Packs)) = Cache.as_ref() {
		return Packs.clone();
	}
	let Packs = available_packs_in(themes_dir());
	*Cache = Some((None, Packs.clone()));
	Packs

}

fn available_packs_in(Root: Option<PathBuf>) -> Vec<String> {

	let Some(Root) = Root else { return Vec::new() };
	let mut Out: Vec<String> = std::fs::read_dir(Root)
		.into_iter()
		.flatten()
		.filter_map(Result::ok)
		.filter(|E| E.path().join("index.theme").is_file())
		.map(|E| E.file_name().to_string_lossy().into_owned())
		.collect();
	Out.sort();
	Out

}

pub fn theme_variants(Pack: &str) -> Vec<(String, String)> {
	variants_from(Pack, &available_packs())
}

fn variants_from(Pack: &str, Packs: &[String]) -> Vec<(String, String)> {

	let Base = Pack
		.rsplit_once('-')
		.filter(|(Base, Suffix)| !Base.is_empty() && !Suffix.is_empty() && Packs.iter().any(|P| P == Base))
		.map(|(Base, _)| Base)
		.unwrap_or(Pack);
	let mut Out: Vec<(String, String)> = Packs
		.iter()
		.filter(|P| P.as_str() == Base || P.strip_prefix(Base).is_some_and(|S| S.starts_with('-')))
		.map(|P| {
			let Label = match P.strip_prefix(Base).and_then(|S| S.strip_prefix('-')) {
				None | Some("") => format!("{Base} ({})", crate::t!("varsayılan")),
				Some(Suffix) => {
					let mut Chars = Suffix.chars();
					match Chars.next() {
						Some(First) => format!("{}{}", First.to_uppercase(), Chars.as_str()),
						None => P.clone(),
					}
				}
			};
			(Label, P.clone())
		})
		.collect();
	Out.sort_by(|A, B| (A.1 != Base, &A.1).cmp(&(B.1 != Base, &B.1)));
	if Out.is_empty() {
		Out.push((Pack.to_string(), Pack.to_string()));
	}
	Out

}

fn appearance_pack(Pack: &str, Dark: bool, Packs: &[String]) -> String {

	let Variants = variants_from(Pack, Packs);
	if Variants.len() < 2 {
		return Pack.to_string();
	}
	let Base = Variants[0].1.clone();
	let Suffix = |P: &str| P.strip_prefix(&Base).and_then(|S| S.strip_prefix('-')).unwrap_or("").to_ascii_lowercase();
	if !Suffix(Pack).is_empty() {
		return Pack.to_string();
	}
	let Members = if Dark {
		Variants.iter().find(|(_, P)| matches!(Suffix(P).as_str(), "dark" | "black"))
	} else {
		Variants.iter().find(|(_, P)| Suffix(P) == "light")
	};
	Members
		.or_else(|| Variants.iter().find(|(_, P)| P == &Base))
		.map(|(_, P)| P.clone())
		.unwrap_or_else(|| Pack.to_string())

}

fn effective_pack(Pack: &str) -> String {

	if Pack.is_empty() {
		return String::new();
	}
	let Cache = EFFECTIVE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
	let Key = (Pack.to_owned(), crate::settings::effective_dark());
	if let Some(Hit) = Cache.lock().unwrap().get(&Key) {
		return Hit.clone();
	}
	let Resolved = appearance_pack(Pack, Key.1, &available_packs());
	Cache.lock().unwrap().insert(Key, Resolved.clone());
	Resolved

}

fn pack_root(Name: &str) -> Option<PathBuf> {
	pack_root_in(themes_dir(), Name)
}

fn pack_root_in(Root: Option<PathBuf>, Name: &str) -> Option<PathBuf> {

	if Name.is_empty() || Name.contains(['/', '\\']) || Name == "." || Name == ".." {
		return None;
	}
	Root.map(|D| D.join(Name)).filter(|P| P.join("index.theme").is_file())

}

#[derive(Default)]
struct RawDirSection {
	size: Option<u32>,
	scale: Option<u32>,
	min_size: Option<u32>,
	max_size: Option<u32>,
	threshold: Option<u32>,
	kind: Option<DirKind>,
	context: String,
}

fn is_item_icon_dir(Rel: &str, Context: &str) -> bool {

	if matches!(Context, "actions" | "animations" | "status" | "emblems" | "emotes" | "panel" | "stock" | "intl") {
		return false;
	}
	for Seg in Rel.split(['/', '\\']) {
		let S = Seg.to_ascii_lowercase();
		if S == "symbolic" || S.starts_with("symbolic-") || S.ends_with("-symbolic") {
			return false;
		}
		if matches!(S.as_str(), "actions" | "animations" | "status" | "emblems" | "emotes" | "panel") {
			return false;
		}
	}
	true

}

fn parse_index(Root: &Path) -> Option<Theme> {

	let Bytes = read_asset(&Root.join("index.theme"))?;
	let Text = String::from_utf8(Bytes).ok()?;
	let mut Section = String::new();
	let mut Directories = Vec::new();
	let mut ScaledDirectories = Vec::new();
	let mut Inherits = Vec::new();
	let mut Sections: HashMap<String, RawDirSection> = HashMap::new();
	for Line in Text.lines() {
		let Line = Line.trim();
		if Line.is_empty() || Line.starts_with(['#', ';']) {
			continue;
		}
		if let Some(Inner) = Line.strip_prefix('[').and_then(|S| S.strip_suffix(']')) {
			Section = Inner.trim().to_ascii_lowercase();
			continue;
		}
		let Some((Key, Value)) = Line.split_once('=') else { continue };
		let (Key, Value) = (Key.trim().to_ascii_lowercase(), Value.trim());
		if Section == "icon theme" {
			match Key.as_str() {
				"directories" => Directories.extend(split_names(Value)),
				"scaleddirectories" => ScaledDirectories.extend(split_names(Value)),
				"inherits" => Inherits = split_names(Value),
				_ => {}
			}
		} else if !Section.is_empty() {
			let Entry = Sections.entry(Section.clone()).or_default();
			match Key.as_str() {
				"size" => Entry.size = Value.parse().ok(),
				"scale" => Entry.scale = Value.parse().ok(),
				"minsize" => Entry.min_size = Value.parse().ok(),
				"maxsize" => Entry.max_size = Value.parse().ok(),
				"threshold" => Entry.threshold = Value.parse().ok(),
				"context" => Entry.context = Value.to_ascii_lowercase(),
				"type" => {
					Entry.kind = match Value.to_ascii_lowercase().as_str() {
						"fixed" => Some(DirKind::Fixed),
						"scalable" => Some(DirKind::Scalable),
						"threshold" => Some(DirKind::Threshold),
						_ => None,
					};
				}
				_ => {}
			}
		}
	}
	let mut Seen = Vec::new();
	let Dirs = Directories
		.into_iter()
		.chain(ScaledDirectories)
		.filter(|Rel| Path::new(Rel).components().all(|c| matches!(c, std::path::Component::Normal(_))))
		.filter(|Rel| {
			let Low = Rel.to_ascii_lowercase();
			if Seen.contains(&Low) {
				false
			} else {
				Seen.push(Low);
				true
			}
		})
		.filter_map(|Rel| {
			let Low = Rel.to_ascii_lowercase();
			let Raw = Sections.get(&Low);
			let Context = Raw.map_or("", |R| R.context.as_str());
			if !is_item_icon_dir(&Rel, Context) {
				return None;
			}
			let Size = Raw.and_then(|R| R.size).unwrap_or(0);
			let LooksScalable = Rel.split(['/', '\\']).any(|S| S.to_ascii_lowercase().starts_with("scalable"));
			let Kind = Raw
				.and_then(|R| R.kind)
				.unwrap_or(if LooksScalable || Size == 0 { DirKind::Scalable } else { DirKind::Threshold });
			let Scale = Raw.and_then(|R| R.scale).unwrap_or(1).max(1);
			let Threshold = Raw.and_then(|R| R.threshold).unwrap_or(2);
			let MinSize = Raw.and_then(|R| R.min_size).unwrap_or(if Kind == DirKind::Scalable { 1 } else { Size });
			let MaxSize = Raw.and_then(|R| R.max_size).unwrap_or(if Kind == DirKind::Scalable { u32::MAX } else { Size });
			Some(ThemeDir { rel: Rel, size: Size, scale: Scale, min_size: MinSize, max_size: MaxSize, threshold: Threshold, kind: Kind })
		})
		.collect();
	Some(Theme { inherits: Inherits, dirs: Dirs })

}

fn split_names(Value: &str) -> Vec<String> {
	Value.split(',').map(str::trim).filter(|S| !S.is_empty()).map(str::to_owned).collect()
}

fn theme(Pack: &str) -> Option<(PathBuf, Theme)> {

	let Cache = THEME_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
	if let Some(Hit) = Cache.lock().unwrap().get(Pack) {
		return Hit.clone();
	}
	let Found = pack_root(Pack).and_then(|Root| parse_index(&Root).map(|t| (Root, t)));
	Cache.lock().unwrap().insert(Pack.to_owned(), Found.clone());
	Found

}

fn dir_rank(D: &ThemeDir, Px: u32) -> (u8, u32, u32) {

	let ScaleTie = u32::from(D.scale != 1);
	if Px >= 24 && D.kind != DirKind::Scalable && D.size > 0 && D.size < 24 {
		return (4, D.size.abs_diff(Px), ScaleTie);
	}
	match D.kind {
		DirKind::Fixed if D.size == Px => (0, 0, ScaleTie),
		DirKind::Threshold if D.size == Px => (0, 0, ScaleTie),
		DirKind::Threshold if Px >= D.size.saturating_sub(D.threshold) && Px <= D.size.saturating_add(D.threshold) => {
			(1, D.size.abs_diff(Px), ScaleTie)
		}
		DirKind::Scalable if Px >= D.min_size && Px <= D.max_size => {
			let Nominal = if D.size == 0 { Px } else { D.size };
			(2, Nominal.abs_diff(Px), ScaleTie)
		}
		DirKind::Fixed | DirKind::Threshold => (3, D.size.abs_diff(Px), ScaleTie),
		DirKind::Scalable => {
			let Dist = if Px < D.min_size { D.min_size - Px } else { Px - D.max_size };
			(3, Dist, ScaleTie)
		}
	}

}

fn find_icon(Root: &Path, t: &Theme, Names: &[&str], Px: u32, Visited: &mut Vec<String>) -> Option<PathBuf> {

	let mut Dirs: Vec<&ThemeDir> = t.dirs.iter().collect();
	Dirs.sort_by_key(|D| dir_rank(D, Px));
	for Name in Names {
		for D in &Dirs {
			for Ext in ["svg", "png"] {
				let path = Root.join(&D.rel).join(format!("{Name}.{Ext}"));
				if path.is_file() {
					return Some(path);
				}
			}
		}
	}
	for Parent in &t.inherits {
		if Visited.iter().any(|V| V.eq_ignore_ascii_case(Parent)) {
			continue;
		}
		Visited.push(Parent.clone());
		if let Some((NextRoot, Next)) = theme(Parent) {
			if let Some(path) = find_icon(&NextRoot, &Next, Names, Px, Visited) {
				return Some(path);
			}
		}
	}
	None

}

pub(crate) fn to_bgra(Buf: &mut [u8]) {
	for Pixel in Buf.chunks_exact_mut(4) {
		Pixel.swap(0, 2);
	}
}

const MAX_ICON_BYTES: u64 = 4 * 1024 * 1024;

fn read_asset(path: &Path) -> Option<Vec<u8>> {

	if std::fs::metadata(path).ok()?.len() > MAX_ICON_BYTES {
		log::warn!("icon pack asset too large: {}", path.display());
		return None;
	}
	std::fs::read(path).ok()

}

pub(crate) fn raster_svg_bytes(Svg: &[u8], Px: u32) -> Option<Arc<RenderImage>> {

	use resvg::{tiny_skia, usvg};
	static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
	let mut Opt = usvg::Options::default();
	Opt.image_href_resolver = usvg::ImageHrefResolver {
		resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
		resolve_string: Box::new(|_, _| None),
	};
	Opt.fontdb = FONTS
		.get_or_init(|| {
			let mut Db = usvg::fontdb::Database::new();
			Db.load_system_fonts();
			Arc::new(Db)
		})
		.clone();
	let Tree = usvg::Tree::from_data(&Svg, &Opt).ok()?;
	let Px = raster_px(Px);
	let Scale = Px as f32 / Tree.size().width().max(Tree.size().height()).max(1.);
	let mut Pix = tiny_skia::Pixmap::new(Px, Px)?;
	resvg::render(&Tree, tiny_skia::Transform::from_scale(Scale, Scale), &mut Pix.as_mut());
	let mut Bytes = Pix.take();
	for Pixel in Bytes.chunks_exact_mut(4) {
		let A = Pixel[3] as u16;
		if A == 0 {
			Pixel[0] = 0;
			Pixel[1] = 0;
			Pixel[2] = 0;
		} else {
			for c in &mut Pixel[..3] {
				*c = ((*c as u16 * 255 + A / 2) / A).min(255) as u8;
			}
		}
	}
	let mut Buf = image::RgbaImage::from_raw(Px, Px, Bytes)?;
	to_bgra(Buf.as_mut());
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

fn decode(path: &Path, Px: u32) -> Option<Arc<RenderImage>> {

	let Cache = DECODE_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
	let Key = format!("{}:{Px}", path.to_string_lossy());
	if let Some(Hit) = Cache.lock().unwrap().get(&Key) {
		return Hit.clone();
	}
	let Bytes = read_asset(path)?;
	let Img = if path.extension().is_some_and(|E| E.eq_ignore_ascii_case("svg")) {
		raster_svg_bytes(&Bytes, Px)
	} else {
		decode_apng(&Bytes).or_else(|| {
			image::load_from_memory(&Bytes).ok().map(|I| {
				let mut Buf = I.to_rgba8();
				to_bgra(Buf.as_mut());
				Arc::new(RenderImage::new(vec![image::Frame::new(Buf)]))
			})
		})
	};
	Cache.lock().unwrap().insert(Key, Img.clone());
	Img

}

fn decode_apng(Bytes: &[u8]) -> Option<Arc<RenderImage>> {

	use image::{AnimationDecoder, ImageDecoder};
	let Decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(Bytes)).ok()?;
	let (W, h) = Decoder.dimensions();
	if !Decoder.is_apng().ok()? || W > 512u32 || h > 512u32 {
		return None;
	}
	let mut Frames = Vec::new();
	for Frame in Decoder.apng().ok()?.into_frames().take(120usize) {
		let Frame = Frame.ok()?;
		let Delay = Frame.delay();
		let mut Buf = Frame.into_buffer();
		to_bgra(Buf.as_mut());
		Frames.push(image::Frame::from_parts(Buf, 0, 0, Delay));
	}
	(Frames.len() > 1).then(|| Arc::new(RenderImage::new(Frames)))

}

fn freedesktop_name(Cat: Category, Ext: &str) -> &'static str {
	match Ext {
		"pdf" => "application-pdf",
		"zip" => "application-zip",
		"rar" => "application-x-rar",
		"7z" => "application-x-7z-compressed",
		"tar" => "application-x-tar",
		"gz" | "tgz" => "application-x-compressed-tar",
		"xz" => "application-x-xz-compressed-tar",
		"bz2" => "application-x-bzip-compressed-tar",
		"zst" => "application-zstd",
		"iso" => "application-x-iso",
		"exe" | "msi" | "appx" | "msix" => "application-x-executable",
		"doc" | "docx" | "odt" | "rtf" => "x-office-document",
		"xls" | "xlsx" | "csv" | "ods" => "x-office-spreadsheet",
		"ppt" | "pptx" | "odp" => "x-office-presentation",
		"py" => "text-x-python",
		"rs" => "text-x-rust",
		"js" | "mjs" | "cjs" => "text-x-javascript",
		"html" | "htm" => "text-html",
		"css" => "text-css",
		"xml" => "text-xml",
		"json" => "application-json",
		"sh" | "bash" | "zsh" => "application-x-shellscript",
		"txt" | "md" | "log" | "nfo" => "text-x-generic",
		_ => match Cat {
			Category::Folder => "folder",
			Category::Image => "image-x-generic",
			Category::Video => "video-x-generic",
			Category::Audio => "audio-x-generic",
			Category::Archive => "package-x-generic",
			Category::Executable => "application-x-executable",
			_ => "text-x-generic",
		},
	}
}

pub const FOLDER_NAMES: &[&str] = &["folder", "inode-directory", "directory"];

pub fn image_names(Cat: Category, Ext: &str) -> Vec<&'static str> {
	if Cat == Category::Folder && Ext.is_empty() {
		FOLDER_NAMES.to_vec()
	} else {
		vec![freedesktop_name(Cat, Ext)]
	}
}

fn cached_path(Key: (String, String, u32), Lookup: impl FnOnce() -> Option<PathBuf>) -> Option<PathBuf> {

	let Cache = RESOLVED_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
	if let Some(Hit) = Cache.lock().unwrap().get(&Key) {
		return Hit.clone();
	}
	let Found = Lookup();
	Cache.lock().unwrap().insert(Key, Found.clone());
	Found

}

const PREWARM_NAMES: &[&str] = &[
	"folder", "inode-directory", "directory", "user-desktop", "folder-desktop", "folder-downloads", "folder-download",
	"user-downloads", "folder-documents", "user-documents", "folder-pictures", "folder-picture",
	"user-pictures", "folder-music", "user-music", "folder-video", "folder-videos", "user-videos",
	"user-home", "folder-home", "drive-harddisk", "drive-harddisk-system", "drive-removable-media",
	"drive-harddisk-usb", "drive-optical", "drive-cdrom", "network-server", "network-workgroup",
	"folder-network", "folder-remote", "folder-cloud", "utilities-terminal", "terminal", "user-trash",
	"text-x-generic", "image-x-generic", "video-x-generic", "audio-x-generic", "package-x-generic",
	"application-x-executable", "application-pdf", "application-zip", "application-x-rar",
	"application-x-7z-compressed", "application-x-tar", "application-x-compressed-tar",
	"application-x-xz-compressed-tar", "application-x-bzip-compressed-tar", "application-zstd",
	"application-x-iso", "x-office-document", "x-office-spreadsheet", "x-office-presentation",
	"text-x-python", "text-x-rust", "text-x-javascript", "text-html", "text-css", "text-xml",
	"application-json", "application-x-shellscript",
];

pub fn prewarm(Pack: &str) {

	if Pack.is_empty() {
		return;
	}
	for Name in PREWARM_NAMES {
		for Px in [crate::image_cache::ICON_PX, 64] {
			let _ = image_for_names(Pack, &[Name], Px);
		}
	}

}

pub fn image_for_names(Pack: &str, Names: &[&str], Px: u32) -> Option<Arc<RenderImage>> {

	let Pack = effective_pack(Pack);
	let Key = (Pack.clone(), Names.join("\0"), Px);
	let path = cached_path(Key, || {
		let (Root, t) = theme(&Pack)?;
		let mut Visited = vec![Pack.clone()];
		find_icon(&Root, &t, Names, Px, &mut Visited)
	})?;
	decode(&path, Px)

}

fn norm_path_key(path: &Path) -> String {

	let mut S = path.to_string_lossy().replace('/', "\\").to_lowercase();
	while S.len() > 3 && S.ends_with('\\') {
		S.pop();
	}
	S

}

fn is_special_parent_root(Parent: &Path, Roots: &[String]) -> bool {

	let Key = norm_path_key(Parent);
	if Roots.iter().any(|R| R == &Key) {
		return true;
	}
	let B = Key.as_bytes();
	if B.len() > 9 && B[1] == b':' && B[2] == b'\\' {
		if let Some(Rest) = Key[3..].strip_prefix("users\\") {
			return match Rest.split_once('\\') {
				None => !Rest.is_empty(),
				Some((User, Sub)) => !User.is_empty() && !Sub.contains('\\') && Sub.starts_with("onedrive"),
			};
		}
	}
	false

}

static KNOWN: OnceLock<(Vec<(String, &'static [&'static str], bool)>, Vec<String>)> = OnceLock::new();

pub fn prewarm_known_folders() {
	let _ = known_paths();
}

fn known_paths() -> &'static (Vec<(String, &'static [&'static str], bool)>, Vec<String>) {
	KNOWN.get_or_init(|| {
		use fw_win::known::KnownFolder;
		let All = [
			KnownFolder::Desktop,
			KnownFolder::Downloads,
			KnownFolder::Documents,
			KnownFolder::Pictures,
			KnownFolder::Music,
			KnownFolder::Videos,
			KnownFolder::Profile,
		];
		let Known = All
			.iter()
			.filter_map(|K| K.path().map(|P| (norm_path_key(&P), known_folder_names(*K), !matches!(K, KnownFolder::Profile))))
			.collect();
		let mut Roots = Vec::new();
		if let Some(P) = KnownFolder::Profile.path() {
			Roots.push(norm_path_key(&P));
		}
		for Var in ["USERPROFILE", "OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
			if let Ok(Val) = std::env::var(Var) {
				if !Val.trim().is_empty() {
					Roots.push(norm_path_key(Path::new(Val.trim())));
				}
			}
		}
		(Known, Roots)
	})
}

pub fn special_folder_names(path: &Path) -> &'static [&'static str] {

	let (Known, Roots) = known_paths();
	let Full = norm_path_key(path);
	if let Some((_, Names, _)) = Known.iter().find(|(P, _, _)| Full == *P) {
		return Names;
	}
	let Some(Parent) = path.parent() else { return &[] };
	if !is_special_parent_root(Parent, Roots) {
		return &[];
	}
	let Some(Leaf) = path.file_name().map(|N| norm_path_key(Path::new(N))) else { return &[] };
	Known
		.iter()
		.find(|(P, _, CanMatchLeaf)| {
			*CanMatchLeaf
				&& Path::new(P)
					.file_name()
					.is_some_and(|N| norm_path_key(Path::new(N)) == Leaf)
		})
		.map(|(_, Names, _)| *Names)
		.unwrap_or(&[])

}

fn known_folder_names(Kind: fw_win::known::KnownFolder) -> &'static [&'static str] {

	use fw_win::known::KnownFolder;
	match Kind {
		KnownFolder::Desktop => &["user-desktop", "folder-desktop"],
		KnownFolder::Downloads => &["folder-downloads", "folder-download", "user-downloads"],
		KnownFolder::Documents => &["folder-documents", "user-documents"],
		KnownFolder::Pictures => &["folder-pictures", "folder-picture", "user-pictures"],
		KnownFolder::Music => &["folder-music", "user-music"],
		KnownFolder::Videos => &["folder-video", "folder-videos", "user-videos"],
		KnownFolder::Profile => &["user-home", "folder-home"],
	}

}

#[cfg(test)]
pub fn image(Theme: IconThemePref, Pack: &str, Cat: Category, Ext: &str, Px: u32) -> Option<Arc<RenderImage>> {
	match Theme {
		IconThemePref::Windows | IconThemePref::Legacy => None,
		IconThemePref::Freedesktop => {
			let Names = image_names(Cat, Ext);
			image_for_names(Pack, &Names, Px)
		}
	}
}

#[cfg(test)]
mod tests {
	use std::cell::Cell;
	use std::sync::atomic::{AtomicU32, Ordering};

	use super::*;

	static SEQ: AtomicU32 = AtomicU32::new(0);

	fn unhex(S: &str) -> Vec<u8> {
		(0..S.len()).step_by(2).map(|I| u8::from_str_radix(&S[I..I + 2], 16).unwrap()).collect()
	}

	#[test]
	fn an_animated_png_keeps_its_frames_and_delays() {

		let Im = decode_apng(&unhex("89504e470d0a1a0a0000000d4948445200000004000000040806000000a9f19e7e000000086163544c0000000200000000f38d93700000001a6663544c0000000000000004000000040000000000000000006403e80000be7350fc0000001249444154789c63f8cfc0f01f1933902e00003c401fe1e08177b40000001a6663544c000000010000000400000004000000000000000000fa03e800004b362359000000156664415400000002789c636060f8ff1f15932c00001c601fe15b4a7d490000000049454e44ae426082")).expect("an APNG decodes to frames");
		assert_eq!(Im.frame_count(), 2);
		assert_eq!(Im.frame_duration(0), std::time::Duration::from_millis(100));
		assert_eq!(Im.frame_duration(1), std::time::Duration::from_millis(250));
		assert_eq!(&Im.as_bytes(0).unwrap()[..4], &[0, 0, 255, 255]);
		assert_eq!(&Im.as_bytes(1).unwrap()[..4], &[255, 0, 0, 255]);

	}

	#[test]
	fn a_still_png_is_left_to_the_plain_decoder() {

		let Bytes = unhex("89504e470d0a1a0a0000000d4948445200000004000000040806000000a9f19e7e000000086163544c0000000200000000f38d93700000001a6663544c0000000000000004000000040000000000000000006403e80000be7350fc0000001249444154789c63f8cfc0f01f1933902e00003c401fe1e08177b40000001a6663544c000000010000000400000004000000000000000000fa03e800004b362359000000156664415400000002789c636060f8ff1f15932c00001c601fe15b4a7d490000000049454e44ae426082");
		let mut Still = Bytes[..33].to_vec();
		let Idat = Bytes.windows(4).position(|W| W == b"IDAT").unwrap() - 4;
		let Len = u32::from_be_bytes(Bytes[Idat..Idat + 4].try_into().unwrap()) as usize;
		Still.extend_from_slice(&Bytes[Idat..Idat + 12 + Len]);
		Still.extend_from_slice(&Bytes[Bytes.len() - 12..]);
		assert!(decode_apng(&Still).is_none());
		assert!(image::load_from_memory(&Still).is_ok());

	}

	#[test]
	fn a_prewarmed_picture_can_cross_threads() {

		fn assert_send_sync<T: Send + Sync>() {}
		assert_send_sync::<Arc<gpui::RenderImage>>();
		assert_send_sync::<Mutex<HashMap<(String, String, u32), Option<PathBuf>>>>();

	}

	fn temp_root(Tag: &str) -> PathBuf {

		let Root = std::env::temp_dir().join(format!("foldwick-icon-{Tag}-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&Root).unwrap();
		Root

	}

	#[test]
	fn default_keeps_shell_icons() {
		assert!(image(IconThemePref::Windows, "", Category::Folder, "", 16).is_none());
	}

	#[test]
	fn freedesktop_names_cover_plain_kinds() {

		assert_eq!(freedesktop_name(Category::Folder, ""), "folder");
		assert_eq!(freedesktop_name(Category::Image, "jpg"), "image-x-generic");
		assert_eq!(freedesktop_name(Category::Other, "pdf"), "application-pdf");
		assert_eq!(freedesktop_name(Category::Code, "py"), "text-x-python");

	}

	#[test]
	fn index_theme_reads_directories_and_inheritance() {

		let Root = temp_root("index");
		std::fs::write(Root.join("index.theme"), "[Icon Theme]\nName=Test\nInherits=hicolor\nDirectories=16x16/mimetypes,scalable/mimetypes\n\n[16x16/mimetypes]\nSize=16\nContext=mimetypes\n\n[scalable/mimetypes]\nContext=mimetypes\n").unwrap();
		let t = parse_index(&Root).unwrap();
		assert_eq!(t.inherits, ["hicolor"]);
		assert_eq!(t.dirs.len(), 2);
		assert_eq!(t.dirs[0].size, 16);
		assert_eq!(t.dirs[1].size, 0);
		assert_eq!(t.dirs[1].rel, "scalable/mimetypes");
		std::fs::remove_dir_all(Root).ok();

	}

	fn fixed_dir(Rel: &str, Size: u32) -> ThemeDir {
		ThemeDir { rel: Rel.into(), size: Size, scale: 1, min_size: Size, max_size: Size, threshold: 2, kind: DirKind::Fixed }
	}

	fn scalable_dir(Rel: &str, Size: u32) -> ThemeDir {
		ThemeDir { rel: Rel.into(), size: Size, scale: 1, min_size: 1, max_size: u32::MAX, threshold: 2, kind: DirKind::Scalable }
	}

	#[test]
	fn exact_size_wins_at_its_size_and_scalable_wins_at_large_sizes() {

		let Root = temp_root("lookup");
		let Small = Root.join("16x16/mimetypes");
		let Big = Root.join("scalable/mimetypes");
		std::fs::create_dir_all(&Small).unwrap();
		std::fs::create_dir_all(&Big).unwrap();
		std::fs::write(Small.join("text-x-generic.png"), b"png").unwrap();
		std::fs::write(Big.join("text-x-generic.svg"), b"<svg/>").unwrap();
		let t = Theme { inherits: Vec::new(), dirs: vec![fixed_dir("16x16/mimetypes", 16), scalable_dir("scalable/mimetypes", 0)] };
		let Names = vec!["text-x-generic"];
		let Found = find_icon(&Root, &t, &Names, 16, &mut Vec::new()).unwrap();
		assert_eq!(Found, Small.join("text-x-generic.png"));
		let Found = find_icon(&Root, &t, &Names, 64, &mut Vec::new()).unwrap();
		assert_eq!(Found, Big.join("text-x-generic.svg"), "scalable artwork beats a 16px panel icon at 64px");
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn scalable_used_when_no_fixed_size_has_the_icon() {

		let Root = temp_root("lookup-scalable");
		let Small = Root.join("16x16/mimetypes");
		let Big = Root.join("scalable/mimetypes");
		std::fs::create_dir_all(&Small).unwrap();
		std::fs::create_dir_all(&Big).unwrap();
		std::fs::write(Big.join("text-x-generic.svg"), b"<svg/>").unwrap();
		let t = Theme { inherits: Vec::new(), dirs: vec![fixed_dir("16x16/mimetypes", 16), scalable_dir("scalable/mimetypes", 0)] };
		let Names = vec!["text-x-generic"];
		let Found = find_icon(&Root, &t, &Names, 16, &mut Vec::new()).unwrap();
		assert_eq!(Found, Big.join("text-x-generic.svg"));
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn svg_packs_rasterize_to_a_square_picture() {

		let Root = temp_root("svg");
		let path = Root.join("folder.svg");
		std::fs::write(&path, "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24'><rect width='24' height='24' fill='red'/></svg>").unwrap();
		let Img = decode(&path, 16).unwrap();
		assert_eq!(Img.as_bytes(0).unwrap().len(), (raster_px(16) * raster_px(16) * 4) as usize);
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn svg_raster_keeps_straight_alpha() {

		let Root = temp_root("svg-alpha");
		let path = Root.join("half.svg");
		std::fs::write(&path, "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24'><rect width='24' height='24' fill='#ffffff' fill-opacity='0.5'/></svg>").unwrap();
		let Img = decode(&path, 16).unwrap();
		let Bytes = Img.as_bytes(0).unwrap();
		let Px = ((8 * raster_px(16) + 8) * 4) as usize;
		assert!(Bytes[Px] > 200, "white at 50% must stay white, got {}", Bytes[Px]);
		assert!((Bytes[Px + 3] as i32 - 128).abs() < 16, "alpha should stay ~128, got {}", Bytes[Px + 3]);
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn svg_raster_is_bgra_for_gpui() {

		let Root = temp_root("svg-bgra");
		let path = Root.join("blue.svg");
		std::fs::write(&path, "<svg xmlns='http://www.w3.org/2000/svg' width='16' height='16'><rect width='16' height='16' fill='#3366cc'/></svg>").unwrap();
		let Img = decode(&path, 16).unwrap();
		let Bytes = Img.as_bytes(0).unwrap();
		assert_eq!(&Bytes[..4], &[0xcc, 0x66, 0x33, 0xff]);
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn old_xp_setting_keeps_shell_icons() {
		assert!(image(IconThemePref::Legacy, "", Category::Folder, "", 16).is_none());
	}

	#[test]
	fn a_resolved_icon_path_is_only_looked_up_once() {

		let Key = (format!("lookup-cache-{}", SEQ.fetch_add(1, Ordering::Relaxed)), "folder\0directory".into(), 16);
		let path = PathBuf::from(r"C:\theme\folder.svg");
		let Calls = Cell::new(0);
		let First = cached_path(Key.clone(), || {
			Calls.set(Calls.get() + 1);
			Some(path.clone())
		});
		let Second = cached_path(Key, || {
			Calls.set(Calls.get() + 1);
			None
		});
		assert_eq!(First.as_deref(), Some(path.as_path()));
		assert_eq!(Second, First);
		assert_eq!(Calls.get(), 1);

	}

	#[test]
	fn base_variant_follows_the_app_but_explicit_choices_stay() {

		let Packs: Vec<String> = ["Papirus", "Papirus-Dark", "Papirus-Light", "Papirus-Blue", "KDE-Modern-Classic"]
			.iter()
			.map(|S| S.to_string())
			.collect();
		assert_eq!(appearance_pack("Papirus", true, &Packs), "Papirus-Dark");
		assert_eq!(appearance_pack("Papirus", false, &Packs), "Papirus-Light");
		assert_eq!(appearance_pack("Papirus-Dark", false, &Packs), "Papirus-Dark");
		assert_eq!(appearance_pack("Papirus-Light", true, &Packs), "Papirus-Light");
		assert_eq!(appearance_pack("Papirus-Blue", true, &Packs), "Papirus-Blue");
		assert_eq!(appearance_pack("KDE-Modern-Classic", true, &Packs), "KDE-Modern-Classic");

	}

	#[test]
	fn variants_group_sibling_packs() {

		let Packs: Vec<String> = ["Papirus", "Papirus-Dark", "Papirus-Light", "KDE-Modern-Classic"]
			.iter()
			.map(|S| S.to_string())
			.collect();
		let Variants = variants_from("Papirus-Dark", &Packs);
		let Names: Vec<&str> = Variants.iter().map(|(_, P)| P.as_str()).collect();
		assert_eq!(Names, ["Papirus", "Papirus-Dark", "Papirus-Light"]);
		let Single = variants_from("KDE-Modern-Classic", &Packs);
		assert_eq!(Single.len(), 1);

	}

	#[test]
	fn special_folders_get_their_own_icon_names_without_leaking_to_subfolders() {

		use fw_win::known::KnownFolder;
		for (Kind, Parent, Expected) in [
			(KnownFolder::Downloads, r"C:\Users\x", "folder-downloads"),
			(KnownFolder::Documents, r"C:\Users\x", "folder-documents"),
			(KnownFolder::Pictures, r"C:\Users\x\OneDrive", "folder-pictures"),
		] {
			let path = Kind.path();
			let Some(Name) = path.as_deref().and_then(Path::file_name) else { continue };
			assert_eq!(special_folder_names(&Path::new(Parent).join(Name)).first(), Some(&Expected), "{Kind:?} is {Name:?} here");
			assert!(special_folder_names(&Path::new(r"C:\Users\x\Downloads").join(Name)).is_empty(), "a nested {Name:?} inside Downloads stays a plain folder");
			assert!(special_folder_names(&Path::new(r"H:\Workspace\repo").join(Name)).is_empty(), "project folders named {Name:?} stay plain folders");
		}
		assert!(special_folder_names(Path::new(r"C:\Users\x\Downloads\Subfolder")).is_empty(), "subfolders inside Downloads stay plain folders");
		assert!(special_folder_names(Path::new(r"C:\Users\x\Random")).is_empty());

	}

	#[test]
	fn localized_known_folders_get_their_own_icon_names_without_leaking_to_subfolders() {

		use fw_win::known::KnownFolder;
		for (Kind, Expected) in [
			(KnownFolder::Pictures, "folder-pictures"),
			(KnownFolder::Music, "folder-music"),
			(KnownFolder::Videos, "folder-video"),
		] {
			let Some(path) = Kind.path() else { continue };
			assert_eq!(special_folder_names(&path)[0], Expected, "{Kind:?}");
			let Nested = path.join("Subfolder");
			assert!(special_folder_names(&Nested).is_empty(), "a folder inside {Kind:?} stays plain");
		}

	}

	#[test]
	fn oversized_pack_artwork_is_refused() {

		let Root = temp_root("oversized-icon");
		let path = Root.join("huge.svg");
		std::fs::write(&path, vec![b'x'; (MAX_ICON_BYTES + 1) as usize]).unwrap();
		assert!(read_asset(&path).is_none());
		assert!(decode(&path, 32).is_none());
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn pack_names_are_single_folder_names() {

		let Root = temp_root("pack-name");
		std::fs::create_dir_all(Root.join("Valid")).unwrap();
		std::fs::write(Root.join("Valid/index.theme"), "[Icon Theme]\nName=Valid\n").unwrap();
		assert_eq!(pack_root_in(Some(Root.clone()), "Valid"), Some(Root.join("Valid")));
		for Bad in ["", ".", "..", "Valid/Sub", r"Valid\Sub", "/abs", r"C:\abs", "Missing"] {
			assert_eq!(pack_root_in(Some(Root.clone()), Bad), None, "{Bad} must not be a pack");
		}
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn only_folders_with_an_index_theme_are_packs() {

		let Root = temp_root("packs");
		for Name in ["A", "B", "C"] {
			std::fs::create_dir_all(Root.join(Name)).unwrap();
		}
		std::fs::write(Root.join("A/index.theme"), "[Icon Theme]\nName=A\n").unwrap();
		std::fs::write(Root.join("C/index.theme"), "[Icon Theme]\nName=C\n").unwrap();
		std::fs::write(Root.join("loose.txt"), b"x").unwrap();
		assert_eq!(available_packs_in(Some(Root.clone())), ["A", "C"]);
		assert!(available_packs_in(None).is_empty());
		assert!(available_packs_in(Some(Root.join("Missing"))).is_empty());
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn index_theme_ignores_comments_and_case_but_skips_escaping_directories() {

		let Root = temp_root("index-guard");
		std::fs::write(Root.join("index.theme"), "; comment\n[ICON THEME]\n# another\nNAME=Bad\nINHERITS=hicolor\nDIRECTORIES=good,../escape,/abs,C:\\outside\n\n[GOOD]\nSIZE=24\n").unwrap();
		let t = parse_index(&Root).unwrap();
		assert_eq!(t.inherits, ["hicolor"]);
		assert_eq!(t.dirs.len(), 1, "only the in-pack directory survives");
		assert_eq!(t.dirs[0].rel, "good");
		assert_eq!(t.dirs[0].size, 24);
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn missing_index_theme_is_not_a_pack() {

		let Root = temp_root("index-missing");
		assert!(parse_index(&Root).is_none());
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn icon_names_are_tried_in_order_and_svg_beats_png() {

		let Root = temp_root("name-order");
		let Dir = Root.join("32x32/places");
		let FallbackDir = Root.join("32x32/mimetypes");
		std::fs::create_dir_all(&Dir).unwrap();
		std::fs::create_dir_all(&FallbackDir).unwrap();
		std::fs::write(Dir.join("folder.svg"), b"<svg/>").unwrap();
		std::fs::write(Dir.join("folder.png"), b"png").unwrap();
		std::fs::write(FallbackDir.join("inode-directory.svg"), b"<svg/>").unwrap();
		let t = Theme { inherits: Vec::new(), dirs: vec![fixed_dir("32x32/mimetypes", 32), fixed_dir("32x32/places", 32)] };
		let Found = find_icon(&Root, &t, FOLDER_NAMES, 32, &mut Vec::new()).unwrap();
		assert_eq!(Found, Dir.join("folder.svg"), "`folder` in places beats `inode-directory` in an earlier mimetypes dir, and svg beats png");
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn actions_symbolic_and_panel_dirs_never_hijack_folder_icons() {

		let Root = temp_root("kora-papirus");
		for Rel in ["16x16/actions", "16x16/places", "places/symbolic", "places/scalable"] {
			std::fs::create_dir_all(Root.join(Rel)).unwrap();
		}
		std::fs::write(Root.join("16x16/actions/directory.svg"), b"<svg/>").unwrap();
		std::fs::write(Root.join("16x16/places/folder.svg"), b"<svg/>").unwrap();
		std::fs::write(Root.join("places/symbolic/folder.svg"), b"<svg/>").unwrap();
		std::fs::write(Root.join("places/scalable/folder.svg"), b"<svg/>").unwrap();
		std::fs::write(
			Root.join("index.theme"),
			"[Icon Theme]\nName=Test\nDirectories=16x16/actions,16x16/places,places/symbolic,places/scalable\n\n\
             [16x16/actions]\nSize=16\nContext=Actions\nType=Fixed\n\n\
             [16x16/places]\nSize=16\nContext=Places\nType=Fixed\n\n\
             [places/symbolic]\nSize=16\nContext=Places\nType=Scalable\nMinSize=8\nMaxSize=512\n\n\
             [places/scalable]\nSize=64\nContext=Places\nType=Scalable\nMinSize=8\nMaxSize=512\n",
		)
		.unwrap();
		let t = parse_index(&Root).unwrap();
		let Found = find_icon(&Root, &t, FOLDER_NAMES, 32, &mut Vec::new()).unwrap();
		assert_eq!(Found, Root.join("places/scalable/folder.svg"), "32px folder lookup skips actions, symbolic and 16pt panel glyphs");
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn inheritance_cycles_do_not_hang_the_lookup() {

		let Root = temp_root("cycle");
		let t = Theme { inherits: vec!["self".into()], dirs: Vec::new() };
		let Found = find_icon(&Root, &t, &["folder"], 16, &mut vec!["self".into()]);
		assert_eq!(Found, None, "the visited pack is not opened again");
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn svg_external_images_are_not_loaded() {

		let Root = temp_root("svg-href");
		let mut Red = image::RgbaImage::new(4, 4);
		for P in Red.pixels_mut() {
			*P = image::Rgba([255, 0, 0, 255]);
		}
		let Png = Root.join("red.png");
		Red.save(&Png).unwrap();
		let Href = format!("file:///{}", Png.to_string_lossy().replace('\\', "/"));
		let Svg = format!("<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='16' height='16'><image xlink:href='{Href}' width='16' height='16'/></svg>");
		let path = Root.join("external.svg");
		std::fs::write(&path, Svg).unwrap();
		let Bytes = decode(&path, 16).unwrap().as_bytes(0).unwrap().to_vec();
		assert_ne!(&Bytes[..4], &[0, 0, 255, 255], "SVG must not read files from the pack's host");
		assert_eq!(Bytes[3], 0, "the unresolved image draws nothing");
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn decode_caches_missing_files() {

		let Key = (format!("decode-miss-{}", SEQ.fetch_add(1, Ordering::Relaxed)), "missing".into(), 16);
		let path = PathBuf::from(format!(r"C:\foldwick-no-such-icon-{}.png", Key.0));
		let Calls = Cell::new(0);
		let Lookup = || {
			Calls.set(Calls.get() + 1);
			path.exists().then_some(path.clone())
		};
		let First = cached_path(Key.clone(), Lookup);
		let Second = cached_path(Key, Lookup);
		assert_eq!(First, None);
		assert_eq!(Second, First);
		assert_eq!(Calls.get(), 1, "a miss must be cached too");

	}

	#[test]
	fn raster_size_is_clamped() {

		assert_eq!(raster_px(8), 16);
		assert_eq!(raster_px(24), 24);
		assert_eq!(raster_px(512), 512, "large requests keep their size");

	}

	#[test]
	fn extension_aliases_share_their_icon_names() {

		for Ext in ["tgz", "gz"] {
			assert_eq!(freedesktop_name(Category::Archive, Ext), "application-x-compressed-tar");
		}
		for Ext in ["doc", "docx", "odt", "rtf"] {
			assert_eq!(freedesktop_name(Category::Other, Ext), "x-office-document");
		}
		assert_eq!(freedesktop_name(Category::Other, "zst"), "application-zstd");
		assert_eq!(freedesktop_name(Category::Executable, "msix"), "application-x-executable");
		assert_eq!(freedesktop_name(Category::Video, "mkv"), "video-x-generic");

	}
}

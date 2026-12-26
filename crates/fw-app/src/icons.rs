use crate::t;
use crate::image_cache::ImageCache;
use crate::settings::{PlaceholderIconsPref, Settings};
use gpui::{AnyElement, App, Entity, InteractiveElement, IntoElement, Pixels, Styled, img, px};
#[cfg(windows)]
use gpui::{ParentElement, div};
use fw_core::Entry;
use fw_ui::{Icon, IconName as L, LoadingIcon};
use std::path::Path;

pub fn loading_icon(Side: Pixels, Dark: bool, Fallback: Option<Category>) -> AnyElement {
	LoadingIcon::new(Side, Fallback.map(|Cat| (icon_for(Cat), crate::theme::kind_color(Cat, Dark)))).into_any_element()
}

pub struct RowIcons {
	previews: bool,
	windows: PlaceholderIconsPref,
	dark: bool,
	pub side: Pixels,
}

pub fn row_icon_side(RowH: Pixels) -> Pixels {

	let Scale = if crate::settings::explorer_metrics() { 1. } else { crate::settings::text_scale() };
	px(row_icon_side_at(Scale, f32::from(RowH)))

}

fn row_icon_side_at(TextScale: f32, RowH: f32) -> f32 {
	(16. * TextScale).round().min(RowH - 4.).max(16.)
}

#[cfg(test)]
mod row_icon_tests {
	use super::row_icon_side_at;

	#[test]
	fn a_row_icon_grows_with_the_text_and_stays_inside_its_row() {

		assert_eq!(row_icon_side_at(1., 30.), 16.);
		assert_eq!(row_icon_side_at(1.25, 30.), 20.);
		assert_eq!(row_icon_side_at(0.75, 30.), 16., "smaller text keeps the icon");
		assert_eq!(row_icon_side_at(1.25, 22.), 18., "the tightest row keeps 2 px above and below");
		assert_eq!(row_icon_side_at(1.25, 20.), 16.);
		assert_eq!(row_icon_side_at(1., 20.), 16., "nothing changes at the usual text size");

	}
}

impl RowIcons {
	pub fn new(settings: &Settings, Dark: bool, RowH: Pixels) -> Self {
		Self { previews: settings.thumbnails_for(true), windows: settings.windows_placeholder_icons, dark: Dark, side: row_icon_side(RowH) }
	}

	fn fallback(&self, IsDir: bool, Classify: impl FnOnce() -> Category) -> Option<Category> {
		(!self.windows.applies(IsDir)).then(Classify)
	}

	pub fn drive(&self, Images: &Entity<ImageCache>, Root: &Path, Cx: &mut App) -> Option<AnyElement> {

		let Im = Images.update(Cx, |C, Cx| C.shell_icon_ui(&Root.to_string_lossy(), f32::from(self.side) as u32, Cx))?;
		Some(img(Im).size(self.side).flex_shrink_0().into_any_element())

	}

	pub fn render(&self, Images: &Entity<ImageCache>, Dir: Option<&Path>, E: &Entry, AnimatedRow: Option<usize>, Cx: &mut App) -> AnyElement {

		let Some(Dir) = Dir else {
			return loading_icon(self.side, self.dark, Some(category(E)));
		};
		Images.update(Cx, |Cache, Cx| {
			let Some(Im) = Cache.row_picture(Dir, E, f32::from(self.side) as u32, self.previews, Cx) else {
				let Fallback = self.fallback(E.is_dir(), || Cache.entry_category(Dir, E, Cx));
				return loading_icon(self.side, self.dark, Fallback);
			};
			let Id = AnimatedRow.filter(|_| Im.frame_count() > 1);
			let Picture = img(Im).size(self.side).flex_shrink_0();
			match Id {
				Some(Row) => Picture.id(("anim-row-icon", Row)).into_any_element(),
				None => Picture.into_any_element(),
			}
		})

	}
}

pub fn windows_home_icon(Size: Pixels) -> AnyElement {

	#[cfg(target_os = "windows")]
	{
		windows_theme_glyph("\u{E80F}", Size)
	}
	#[cfg(not(target_os = "windows"))]
	{
		Icon::new(L::House).size(Size).into_any_element()
	}

}

#[cfg(any(windows, test))]
fn windows_theme_font_for_build(Build: u32) -> &'static str {
	if Build >= 22000 {
		"Segoe Fluent Icons"
	} else {
		"Segoe MDL2 Assets"
	}
}

#[cfg(target_os = "windows")]
pub fn windows_theme_font_family() -> &'static str {
	windows_theme_font_for_build(fw_win::osver::build())
}

#[cfg(target_os = "windows")]
pub fn windows_theme_glyph(Glyph: &'static str, Size: Pixels) -> AnyElement {
	div()
		.size(Size)
		.flex()
		.items_center()
		.justify_center()
		.font_family(windows_theme_font_family())
		.text_size(Size)
		.child(Glyph)
		.into_any_element()
}

#[cfg(any(windows, test))]
pub fn windows_theme_icon_glyph(icon: L) -> Option<&'static str> {
	Some(match icon {
		L::ArrowLeft => "\u{E72B}",
		L::ArrowRight => "\u{E72A}",
		L::ArrowDownUp | L::ArrowUpDown => "\u{E8CB}",
		L::ChevronDown => "\u{E70D}",
		L::CirclePlus | L::Plus => "\u{E710}",
		L::ClipboardCopy | L::Copy => "\u{E8C8}",
		L::ClipboardPaste => "\u{E77F}",
		L::Ellipsis => "\u{E712}",
		L::Eye => "\u{E890}",
		L::EyeOff => "\u{ED1A}",
		L::FolderInput | L::FolderPlus => "\u{E8F4}",
		L::House => "\u{E80F}",
		L::LayoutGrid => "\u{ECA5}",
		L::ListFilter => "\u{E71C}",
		L::PanelRight => "\u{EA4C}",
		L::Scissors => "\u{E8C6}",
		L::Share2 => "\u{E72D}",
		L::TextCursorInput => "\u{E8AC}",
		L::Trash => "\u{E74D}",
		L::Wrench => "\u{E946}",
		L::RotateCw => "\u{E72C}",
		L::RotateCcw => "\u{E80D}",
		L::Undo2 => "\u{E7A7}",
		L::Redo2 => "\u{E7A6}",
		_ => return None,
	})
}

#[cfg(test)]
mod windows_theme_tests {
	use super::windows_theme_icon_glyph;

	#[test]
	fn standard_actions_use_windows_glyphs_when_available() {

		use fw_ui::IconName as L;

		for (icon, Glyph) in [
			(L::ArrowLeft, "\u{E72B}"),
			(L::ArrowRight, "\u{E72A}"),
			(L::ArrowDownUp, "\u{E8CB}"),
			(L::ArrowUpDown, "\u{E8CB}"),
			(L::ChevronDown, "\u{E70D}"),
			(L::CirclePlus, "\u{E710}"),
			(L::Plus, "\u{E710}"),
			(L::ClipboardCopy, "\u{E8C8}"),
			(L::ClipboardPaste, "\u{E77F}"),
			(L::Copy, "\u{E8C8}"),
			(L::Ellipsis, "\u{E712}"),
			(L::Eye, "\u{E890}"),
			(L::EyeOff, "\u{ED1A}"),
			(L::FolderInput, "\u{E8F4}"),
			(L::FolderPlus, "\u{E8F4}"),
			(L::LayoutGrid, "\u{ECA5}"),
			(L::ListFilter, "\u{E71C}"),
			(L::PanelRight, "\u{EA4C}"),
			(L::House, "\u{E80F}"),
			(L::Scissors, "\u{E8C6}"),
			(L::Share2, "\u{E72D}"),
			(L::TextCursorInput, "\u{E8AC}"),
			(L::Trash, "\u{E74D}"),
			(L::Wrench, "\u{E946}"),
			(L::RotateCw, "\u{E72C}"),
			(L::RotateCcw, "\u{E80D}"),
			(L::Undo2, "\u{E7A7}"),
			(L::Redo2, "\u{E7A6}"),
		] {
			assert_eq!(windows_theme_icon_glyph(icon), Some(Glyph), "{}", icon.path());
		}

	}

	#[test]
	fn other_icons_keep_the_program_default() {

		use fw_ui::IconName as L;

		for icon in [
			L::Archive,
			L::ChartPie,
			L::Link,
			L::Search,
			L::Settings,
			L::SquareTerminal,
			L::Star,
		] {
			assert_eq!(windows_theme_icon_glyph(icon), None, "{}", icon.path());
		}

	}

	#[test]
	fn windows_10_uses_mdl2_and_windows_11_uses_fluent_icons() {

		assert_eq!(super::windows_theme_font_for_build(19045), "Segoe MDL2 Assets");
		assert_eq!(super::windows_theme_font_for_build(22000), "Segoe Fluent Icons");

	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
	Folder,
	Image,
	Video,
	Audio,
	Archive,
	Code,
	Document,
	Spreadsheet,
	Pdf,
	Executable,
	Text,
	Other,
}

pub fn category(E: &Entry) -> Category {

	if E.is_dir() {
		return Category::Folder;
	}
	if part_of_archive(E).is_some() {
		return Category::Archive;
	}
	category_for_ext(&E.ext)

}

pub fn part_of_archive(E: &Entry) -> Option<&'static str> {

	if E.is_dir() || E.ext.len() < 3 || !E.ext.bytes().all(|B| B.is_ascii_digit()) {
		return None;
	}
	crate::archive_view::split_part(&E.name).map(|(Ext, _)| Ext)

}

pub fn icon_ext(E: &Entry) -> &str {
	match part_of_archive(E) {
		Some(Ext) => Ext.rsplit('.').next().unwrap_or(Ext),
		None => &E.ext,
	}
}

pub const KNOWN_EXTS: &[&str] = &[
	"png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "ico", "heic", "heif", "avif", "svg", "psd", "psb", "pdd", "raw", "cr2", "cr3",
	"nef", "arw", "dng", "jfif", "exr", "jxl", "jxr", "wdp", "mp4", "mov", "mkv", "avi", "wmv", "webm", "m4v", "mpg", "mpeg",
	"flv", "mxf", "braw", "r3d", "m2ts", "mts", "3gp", "prproj", "aep", "drp", "mp3", "wav", "flac", "aac", "ogg", "m4a", "wma",
	"opus", "aiff", "aif", "mid", "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "cab", "iso", "img", "vhd",
	"vhdx", "rs", "c", "h", "cpp", "hpp", "cs", "js", "jsx", "ts", "tsx", "py", "go", "java", "kt", "swift", "rb", "php", "html",
	"htm", "css", "scss", "json", "toml", "yaml", "yml", "xml", "sh", "ps1", "bat", "cmd", "lua", "sql", "vue", "svelte",
	"dart", "zig", "mjs", "cjs", "ini", "cfg", "lock", "doc", "docx", "odt", "rtf", "udf", "pages", "ppt", "pptx", "key", "odp", "xls",
	"xlsx", "csv", "ods", "numbers", "pdf", "exe", "msi", "appx", "msix", "dll", "sys", "lnk", "url", "com", "scr", "txt", "md",
	"log", "nfo", "srt", "vtt",
];

pub fn category_for_ext(Ext: &str) -> Category {

	use Category::*;
	match Ext {
		"png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "ico" | "heic" | "heif" | "avif"
		| "svg" | "psd" | "psb" | "pdd" | "raw" | "cr2" | "cr3" | "nef" | "arw" | "dng" | "jfif" | "exr"
		| "jxl" | "jxr" | "wdp" => Image,
		"mp4" | "mov" | "mkv" | "avi" | "wmv" | "webm" | "m4v" | "mpg" | "mpeg" | "flv" | "mxf" | "braw"
		| "r3d" | "m2ts" | "mts" | "3gp" | "prproj" | "aep" | "drp" => Video,
		"mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" | "aiff" | "aif" | "mid" => Audio,
		"zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "cab" | "iso" | "img" | "vhd"
		| "vhdx" => Archive,
		"rs" | "c" | "h" | "cpp" | "hpp" | "cs" | "js" | "jsx" | "ts" | "tsx" | "py" | "go" | "java" | "kt"
		| "swift" | "rb" | "php" | "html" | "htm" | "css" | "scss" | "json" | "toml" | "yaml" | "yml"
		| "xml" | "sh" | "ps1" | "bat" | "cmd" | "lua" | "sql" | "vue" | "svelte" | "dart" | "zig" | "jsx_"
		| "mjs" | "cjs" | "ini" | "cfg" | "lock" => Code,
		"doc" | "docx" | "odt" | "rtf" | "udf" | "pages" | "ppt" | "pptx" | "key" | "odp" => Document,
		"xls" | "xlsx" | "csv" | "ods" | "numbers" => Spreadsheet,
		"pdf" => Pdf,
		"exe" | "msi" | "appx" | "msix" | "dll" | "sys" | "lnk" | "url" | "com" | "scr" => Executable,
		"txt" | "md" | "log" | "nfo" | "srt" | "vtt" => Text,
		_ => Other,
	}

}

pub fn has_thumbnail(E: &Entry) -> bool {
	has_sure_thumbnail(E) || may_have_thumbnail(E) || has_cloud_thumbnail(E)
}

pub fn has_cloud_thumbnail(E: &Entry) -> bool {
	!E.is_dir() && E.is_cloud_placeholder() && matches!(category(E), Category::Image | Category::Video | Category::Pdf)
}

pub fn has_cached_thumbnail(E: &Entry) -> bool {
	cfg!(windows) && !E.is_dir() && E.is_cloud_placeholder() && (sure_thumbnail_type(E) || thumbnail_provider(E))
}

pub fn has_own_icon(E: &Entry) -> bool {
	!E.is_dir() && !E.is_cloud_placeholder() && fw_win::thumbs::has_unique_icon(&E.ext)
}

pub fn has_sure_thumbnail(E: &Entry) -> bool {
	!E.is_dir() && !E.is_cloud_placeholder() && sure_thumbnail_type(E)
}

fn sure_thumbnail_type(E: &Entry) -> bool {
	matches!(category(E), Category::Image | Category::Video | Category::Pdf)
		|| matches!(&*E.ext, "docx" | "pptx" | "xlsx" | "psd" | "psb" | "pdd" | "blend" | "3mf" | "stl" | "glb")
		|| fw_win::design::is_design_ext(&E.ext)
}

pub fn may_have_thumbnail(E: &Entry) -> bool {
	!E.is_dir() && !E.is_cloud_placeholder() && !sure_thumbnail_type(E) && thumbnail_provider(E)
}

fn thumbnail_provider(E: &Entry) -> bool {
	category(E) != Category::Executable
		&& (fw_win::thumbs::has_provider(&E.ext) || PACKAGED_PROVIDERS.contains(&&*E.ext))
}

const PACKAGED_PROVIDERS: &[&str] = &["af", "afdesign", "afphoto", "afpub", "aftemplate", "rfa"];

pub fn icon_for(Cat: Category) -> L {

	use Category::*;
	match Cat {
		Folder => L::Folder,
		Image => L::FileImage,
		Video => L::FileVideoCamera,
		Audio => L::FileMusic,
		Archive => L::FileArchive,
		Code => L::FileCode,
		Document => L::FileText,
		Spreadsheet => L::FileSpreadsheet,
		Pdf => L::FileText,
		Executable => L::AppWindow,
		Text => L::FileText,
		Other => L::File,
	}

}

pub fn type_label(E: &Entry) -> String {
	match part_of_archive(E) {
		Some(Ext) => part_label(Ext),
		None => type_label_of(E.is_dir(), &E.ext),
	}
}

pub fn part_label(Ext: &str) -> String {
	format!("{} {}", Ext.to_uppercase(), t!("arşiv parçası"))
}

pub fn type_label_of(Dir: bool, Ext: &str) -> String {

	if Dir {
		return t!("Dosya klasörü").into();
	}
	match Ext {
		"" => t!("Dosya").into(),
		"exe" => t!("Uygulama").into(),
		"lnk" => t!("Kısayol").into(),
		"txt" => t!("Metin Belgesi").into(),
		"pdf" => t!("PDF Belgesi").into(),
		"zip" => t!("Sıkıştırılmış (zip) klasör").into(),
		Ext => format!("{} {}", Ext.to_uppercase(), t!("Dosyası")),
	}

}

#[cfg(test)]
mod category_tests {
	use super::{Category, category_for_ext};

	#[test]
	fn only_rows_showing_a_symbol_need_a_category() {

		use super::{PlaceholderIconsPref as P, RowIcons};

		for (Windows, folder, File) in [
			(P::Off, Some(Category::Folder), Some(Category::Video)),
			(P::Folders, None, Some(Category::Video)),
			(P::Files, Some(Category::Folder), None),
			(P::All, None, None),
		] {
			let Rows = RowIcons { previews: true, windows: Windows, dark: false, side: gpui::px(16.) };
			assert_eq!(Rows.fallback(true, || folder.expect("unexpected folder lookup")), folder);
			assert_eq!(Rows.fallback(false, || File.expect("unexpected file probe")), File);
		}

	}

	#[test]
	fn a_revit_family_file_may_have_a_thumbnail() {

		use super::may_have_thumbnail;
		use fw_core::EntryKind;

		let Family = fw_core::Entry::new("chair.rfa", EntryKind::File, 1, 0, 0, 0);
		assert!(may_have_thumbnail(&Family));
		let Plain = fw_core::Entry::new("chair.foldwicknosuchtype", EntryKind::File, 1, 0, 0, 0);
		assert!(!may_have_thumbnail(&Plain));

	}

	#[test]
	#[cfg(windows)]
	fn online_only_supported_types_use_cached_thumbnail_instead_of_data_decode() {

		use fw_core::entry::{Entry, EntryKind, attrs};
		let Photo = Entry::new("camera.jpg", EntryKind::File, 100, 0, 0, attrs::RECALL_ON_DATA_ACCESS);
		assert!(super::has_cached_thumbnail(&Photo));
		assert!(!super::has_sure_thumbnail(&Photo));
		for Name in ["movie.mp4", "document.pdf", "letter.docx", "table.xlsx", "slides.pptx"] {
			let Placeholder = Entry::new(Name, EntryKind::File, 100, 0, 0, attrs::RECALL_ON_DATA_ACCESS);
			assert!(super::has_cached_thumbnail(&Placeholder), "{Name}");
			assert!(!super::has_sure_thumbnail(&Placeholder));
		}
		let Program = Entry::new("program.exe", EntryKind::File, 100, 0, 0, attrs::OFFLINE);
		assert!(!super::has_cached_thumbnail(&Program));
		let Local = Entry::new("camera.jpg", EntryKind::File, 100, 0, 0, 0);
		assert!(!super::has_cached_thumbnail(&Local));
		assert!(super::has_sure_thumbnail(&Local));
		let folder = Entry::new("photos", EntryKind::Dir, 0, 0, 0, attrs::OFFLINE);
		assert!(!super::has_cached_thumbnail(&folder));

	}

	#[test]
	fn ts_is_code_by_extension() {

		assert_eq!(category_for_ext("ts"), Category::Code);
		assert_eq!(category_for_ext("m2ts"), Category::Video);

	}
}

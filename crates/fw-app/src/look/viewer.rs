use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{AnyElement, App, Modifiers, SharedString, Window};

pub const HEAD_LEN: usize = 16 * 1024;

#[derive(Clone, Debug)]
pub struct Probe {
	pub path: PathBuf,
	pub ext: String,
	pub head: Vec<u8>,
	pub is_dir: bool,
	pub exists: bool,
}

impl Probe {
	pub fn ext_of(P: &Path) -> String {
		P.extension().and_then(|E| E.to_str()).unwrap_or("").to_ascii_lowercase()
	}

	pub fn read(path: &Path) -> Probe {

		if let Some((Url, Name)) = crate::look::stream::parse(path) {
			return Probe { path: path.to_path_buf(), ext: Probe::ext_of(Path::new(&Name)), head: fw_player::stream_head(&Url, HEAD_LEN), is_dir: false, exists: true };
		}
		let VirtualItem = path.to_string_lossy().starts_with("::");
		let Meta = if VirtualItem { None } else { std::fs::metadata(path).ok() };
		let IsDir = Meta.as_ref().is_some_and(|M| M.is_dir());
		let mut Head = Vec::new();
		if Meta.as_ref().is_some_and(|M| M.is_file()) {
			if let Ok(F) = std::fs::File::open(path) {
				let _ = F.take(HEAD_LEN as u64).read_to_end(&mut Head);
			}
		}
		Probe { path: path.to_path_buf(), ext: Probe::ext_of(path), head: Head, is_dir: IsDir, exists: Meta.is_some() }

	}

	pub fn is_file(&self) -> bool {
		self.exists && !self.is_dir
	}
}

pub fn looks_like_text(Head: &[u8]) -> bool {

	if Head.windows(2).any(|W| W == [0, 0]) {
		return false;
	}
	if Head.starts_with(&[0xFF, 0xFE]) || Head.starts_with(&[0xFE, 0xFF]) {
		return true;
	}
	let N = Head.len();
	if N >= 8 {
		let ZerosAt = |Start: usize| Head.iter().skip(Start).step_by(2).filter(|&&B| B == 0).count();
		let Half = N / 2;
		if ZerosAt(1) * 10 >= Half * 7 || ZerosAt(0) * 10 >= Half * 7 {
			return true;
		}
	}
	let Control = Head.iter().filter(|&&B| B < 0x20 && !matches!(B, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b)).count();
	Control * 20 <= N

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
	Dark,
	Light,
}

pub type Loaded = Box<dyn std::any::Any + Send>;

#[derive(Clone, Debug)]
pub struct Prepared {
	pub preferred: (f32, f32),
	pub fit_ratio: f32,
	pub title: String,
	pub theme: Option<ThemeChoice>,
	pub overlay_titlebar: bool,
	pub resizable: bool,
	pub drag_by_body: bool,
}

impl Prepared {
	pub fn new(Preferred: (f32, f32), Title: impl Into<String>) -> Prepared {
		Prepared { preferred: Preferred, fit_ratio: 0.8, title: Title.into(), theme: None, overlay_titlebar: false, resizable: true, drag_by_body: true }
	}
}

#[derive(Clone)]
pub struct MoreItem {
	pub label: SharedString,
	pub action: Rc<dyn Fn(&mut Window, &mut App)>,
}

pub trait Viewer: 'static {
	fn name(&self) -> &'static str;
	fn priority(&self) -> i32;
	fn can_handle(&self, F: &Probe) -> bool;
	fn loader(&self) -> Option<fn(&Probe) -> Loaded> {
		None
	}
	fn take_loaded(&mut self, _loaded: Loaded) {}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared;
	fn render(&mut self, window: &mut Window, Cx: &mut App) -> AnyElement;
	fn more_menu(&self) -> Vec<MoreItem> {
		vec![]
	}
	fn on_key(&mut self, _key: &str, _mods: &Modifiers, _window: &mut Window, _cx: &mut App) -> bool {
		false
	}
	fn cleanup(&mut self) {}
}

pub fn pick(Probe: &Probe) -> Box<dyn Viewer> {

	let mut All = super::viewers::all();
	All.sort_by_key(|V| std::cmp::Reverse(V.priority()));
	All.into_iter().find(|V| V.can_handle(Probe)).unwrap_or_else(|| Box::new(super::viewers::info::InfoCard::default()))

}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use super::*;

	fn probe(Name: &str, Head: &[u8]) -> Probe {
		Probe { path: PathBuf::from(Name), ext: Probe::ext_of(Path::new(Name)), head: Head.to_vec(), is_dir: false, exists: true }
	}

	#[test]
	fn text_heuristic() {

		assert!(looks_like_text(b"merhaba\ndunya"));
		assert!(!looks_like_text(b"ab\0\0cd"));
		let Bin: Vec<u8> = (0u8..=255).collect();
		assert!(!looks_like_text(&Bin));
		assert!(looks_like_text(&[0xFF, 0xFE, b'a', 0, b'b', 0]));
		assert!(looks_like_text(&[b'm', 0, b'e', 0, b'r', 0, b'h', 0, b'a', 0, b'b', 0]));
		assert!(looks_like_text(b"col1\tcol2\r\nx\ty\r\n\x1b[31mred\x1b[0m"));

	}

	#[test]
	fn picks_by_priority() {

		assert_eq!(pick(&probe("a.svg", b"<svg")).name(), "image");
		assert_eq!(pick(&probe("a.zip", b"PK\x03\x04")).name(), "archive");
		assert_eq!(pick(&probe("book.EPUB", b"PK\x03\x04\x14\0\0\0")).name(), "document");
		let mut MobiHeader = [0; 78];
		MobiHeader[60..68].copy_from_slice(b"BOOKMOBI");
		for Name in ["book.MOBI", "book.azw", "book.azw3", "book.prc"] {
			assert_eq!(pick(&probe(Name, &MobiHeader)).name(), "document");
		}
		assert_eq!(pick(&probe("other.azw3", &[0; 78])).name(), "hex");
		assert_eq!(pick(&probe("rapor.docx", b"PK\x03\x04")).name(), "document");
		assert_eq!(pick(&probe("dilekce.udf", b"PK\x03\x04")).name(), "document");
		assert_eq!(pick(&probe("tablo.xlsx", b"PK\x03\x04")).name(), "document");
		assert_eq!(pick(&probe("veri.db", b"SQLite format 3\0")).name(), "document");
		assert_eq!(pick(&probe("sayfa.html", b"<!doctype html>")).name(), "document");
		assert_eq!(pick(&probe("cokme.dmp", b"MDMP\x93\xa7")).name(), "document");
		assert_eq!(pick(&probe("a.unknownext", b"\0\0\x01")).name(), "hex");
		assert_eq!(pick(&probe("setup.exe", b"MZ\x90\0\x03\0\0\0")).name(), "info");
		assert_eq!(pick(&probe("notlar.unknownext", b"metin")).name(), "text");
		assert_eq!(pick(&probe("klip.mp4", b"\0\0\0\x18ftypmp42")).name(), "video");
		assert_eq!(pick(&probe("veri.psv", b"a|b\n1|2\n")).name(), "csv");
		assert_eq!(pick(&probe("analiz.qmd", b"# Title\n")).name(), "markdown");
		assert_eq!(pick(&probe("defter.ipynb", b"{\"cells\": []}")).name(), "markdown");
		assert_eq!(pick(&probe("yazi.otc", b"ttcf\0\x02\0\0")).name(), "font");
		assert_eq!(pick(&probe("rapor.pdf", b"%PDF-1.7\n")).name(), "pdf");
		assert_eq!(pick(&probe("rapor.dat", b"%PDF-1.4\n")).name(), "pdf");
		assert_eq!(pick(&probe("afis.cdr", b"PK\x03\x04\x14\0\0\x08")).name(), "image");
		assert_eq!(pick(&probe("logo.ai", b"%PDF-1.6\n%")).name(), "pdf");
		assert_eq!(pick(&probe("logo.eps", b"\xC5\xD0\xD3\xC6\x20\0\0\0")).name(), "image");
		assert_eq!(pick(&probe("._afis.cdr", b"\0\x05\x16\x07\0\x02\0\0")).name(), "hex");

	}

	#[test]
	fn ts_is_typescript_unless_transport_stream() {

		assert_eq!(pick(&probe("app.ts", b"export const x: number = 1;\n")).name(), "text");
		let mut Ts = vec![0u8; 400];
		Ts[0] = 0x47;
		Ts[188] = 0x47;
		Ts[376] = 0x47;
		assert_eq!(pick(&probe("kayit.ts", &Ts)).name(), "video");

	}

	#[test]
	fn missing_file_goes_to_info() {
		assert_eq!(pick(&Probe::read(Path::new(r"C:\yok\x.mp4"))).name(), "info");
	}

	#[test]
	fn virtual_item_goes_to_info() {
		assert_eq!(pick(&Probe::read(Path::new("::{645FF040-5081-101B-9F08-00AA002F954E}"))).name(), "info");
	}

	#[test]
	fn folder_goes_to_info() {
		assert_eq!(pick(&Probe::read(&std::env::temp_dir())).name(), "info");
	}
}

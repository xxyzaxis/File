use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use gpui::{App, Global};
use parking_lot::Mutex;
use fw_core::cliphist::{Kept, Limits, Store};
use fw_win::cliphist::listener::{self, Listener};
use fw_win::cliphist::paste::{self, PasteResult};
use fw_win::winkey::ClipKey;
use crate::settings::Settings;

pub const ROW_H: f32 = 44.;

pub fn page_size(Height: f32) -> usize {
	((Height / ROW_H) as usize).max(1)
}

pub fn move_selection(Selected: usize, Len: usize, Key: ClipKey, Page: usize) -> usize {

	let Last = Len.saturating_sub(1);
	match Key {
		ClipKey::Up => Selected.saturating_sub(1),
		ClipKey::Down => (Selected + 1).min(Last),
		ClipKey::Home => 0,
		ClipKey::End => Last,
		ClipKey::PageUp => Selected.saturating_sub(Page),
		ClipKey::PageDown => (Selected + Page).min(Last),
		_ => Selected.min(Last),
	}

}

pub fn visible_rows(Selected: usize, Len: usize, Page: usize, Top: usize) -> std::ops::Range<usize> {

	let Start = Top.min(Selected).min(Len.saturating_sub(Page)).max((Selected + 1).saturating_sub(Page));
	Start..(Start + Page).min(Len)

}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Preview {
	Text(String),
	File(String),
	Files(usize),
	Image(Option<(u32, u32)>),
}

pub fn preview(kept: &Kept) -> Preview {
	match kept {
		Kept::Text(S) => {
			let Line = S.lines().map(str::trim).find(|L| !L.is_empty()).unwrap_or("");
			let Folded = Line.split_whitespace().flat_map(|Word| std::iter::once(' ').chain(Word.chars()));
			Preview::Text(Folded.skip(1).take(120).collect())
		}
		Kept::Files { paths: Paths, .. } if Paths.len() == 1 => {
			Preview::File(Paths[0].file_name().map_or_else(|| Paths[0].display().to_string(), |n| n.to_string_lossy().into_owned()))
		}
		Kept::Files { paths: Paths, .. } => Preview::Files(Paths.len()),
		Kept::Image { png_or_dib: PngOrDib, is_png: IsPng } => Preview::Image(image_size(PngOrDib, *IsPng)),
	}
}

pub fn image_size(Bytes: &[u8], IsPng: bool) -> Option<(u32, u32)> {

	if IsPng {
		if Bytes.len() < 24 || Bytes[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
			return None;
		}
		let W = u32::from_be_bytes(Bytes[16..20].try_into().ok()?);
		let h = u32::from_be_bytes(Bytes[20..24].try_into().ok()?);
		return Some((W, h));
	}
	if Bytes.len() < 12 {
		return None;
	}
	let W = i32::from_le_bytes(Bytes[4..8].try_into().ok()?);
	let h = i32::from_le_bytes(Bytes[8..12].try_into().ok()?);
	Some((W.unsigned_abs(), h.unsigned_abs()))

}

pub fn note_for(Result: PasteResult) -> Option<&'static str> {
	match Result {
		PasteResult::TargetElevated => Some("elevated"),
		PasteResult::NotForeground | PasteResult::KeysHeld => Some("copied"),
		PasteResult::Sent | PasteResult::Failed => None,
	}
}

pub fn selected_index(Ids: &[u64], SelectedId: Option<u64>, Fallback: usize) -> usize {
	SelectedId.and_then(|Id| Ids.iter().position(|&I| I == Id)).unwrap_or(Fallback).min(Ids.len().saturating_sub(1))
}

fn now_ms() -> u64 {
	std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |D| D.as_millis() as u64)
}

#[derive(Clone)]
pub struct Row {
	pub id: u64,
	pub pinned: bool,
	pub shown: Preview,
	pub thumb: Option<Arc<gpui::RenderImage>>,
}

static THUMBS: std::sync::LazyLock<Mutex<std::collections::HashMap<u64, Arc<gpui::RenderImage>>>> =
	std::sync::LazyLock::new(|| Mutex::new(std::collections::HashMap::new()));

pub fn thumbnail(Bytes: &[u8], IsPng: bool) -> Option<Arc<gpui::RenderImage>> {

	let Img = if IsPng { image::load_from_memory_with_format(Bytes, image::ImageFormat::Png).ok()? } else {
		image::load_from_memory_with_format(&dib_as_bmp(Bytes)?, image::ImageFormat::Bmp).ok()?
	};
	let mut Buf = Img.thumbnail(128u32, 128u32).to_rgba8();
	crate::icon_theme::to_bgra(Buf.as_mut());
	Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(Buf)])))

}

pub fn dib_as_bmp(Dib: &[u8]) -> Option<Vec<u8>> {

	let U32At = |At: usize| Dib.get(At..At + 4).map(|B| u32::from_le_bytes([B[0], B[1], B[2], B[3]]));
	let Header = U32At(0)? as usize;
	let Bits = u16::from_le_bytes([*Dib.get(14)?, *Dib.get(15)?]) as u32;
	let Compression = U32At(16)?;
	let Used = U32At(32)?;
	let Masks = if Header == 40 { match Compression { 3 => 12, 6 => 16, _ => 0 } } else { 0 };
	let Colours = if Used > 0 { Used } else if Bits <= 8 { 1 << Bits } else { 0 };
	let Offset = 14 + Header + Masks + Colours as usize * 4;
	if Header < 40 || Offset - 14 > Dib.len() {
		return None;
	}
	let Size = 14 + Dib.len();
	let mut Bmp = Vec::with_capacity(Size);
	Bmp.extend_from_slice(b"BM");
	Bmp.extend_from_slice(&(Size as u32).to_le_bytes());
	Bmp.extend_from_slice(&[0; 4]);
	Bmp.extend_from_slice(&(Offset as u32).to_le_bytes());
	Bmp.extend_from_slice(Dib);
	Some(Bmp)

}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status { Off, Unavailable, Starting, Failed, Ready }

#[derive(Clone, Copy)]
pub enum Edit { Pin(u64), Delete(u64), Clear }

struct Recording {
	listener: Arc<Listener>,
	store: Arc<Mutex<Store>>,
	changes: Arc<AtomicU64>,
	active: Arc<AtomicBool>,
}

impl Global for Recording {}

struct Starting;
impl Global for Starting {}

pub fn listener(Cx: &App) -> Option<Arc<Listener>> {
	Cx.try_global::<Recording>().map(|r| r.listener.clone())
}

fn wanted(Cx: &App) -> bool {
	crate::shell::keylayer::history_enabled(Cx)
}

pub fn status(Cx: &App) -> Status {
	if !Cx.try_global::<Settings>().is_some_and(|S| S.shell_clip_panel) { Status::Off }
	else if !wanted(Cx) { Status::Unavailable }
	else if Cx.has_global::<Recording>() { Status::Ready }
	else if Cx.has_global::<Starting>() { Status::Starting }
	else { Status::Failed }
}

pub fn sync(Cx: &mut App) {

	if !wanted(Cx) {
		if Cx.has_global::<Recording>() {
			crate::emoji_panel::cancel(Cx);
			let Recording = Cx.remove_global::<Recording>();
			Recording.active.store(false, Ordering::Release);
			Recording.listener.stop();
			Cx.background_executor().spawn(async move { Recording.store.lock().clear(false); }).detach();
		}
		return;
	}
	if Cx.has_global::<Recording>() || Cx.has_global::<Starting>() {
		return;
	}
	Cx.set_global(Starting);
	Cx.spawn(async move |Cx| {
		let Started = Cx.background_executor().spawn(async {
			let store = Arc::new(Mutex::new(Store::new(Limits::default())));
			let Changes = Arc::new(AtomicU64::new(1));
			let Active = Arc::new(AtomicBool::new(false));
			let (Items, Rev, Live) = (Arc::downgrade(&store), Changes.clone(), Active.clone());
			listener::start(move |kept| {
				let Some(Items) = Items.upgrade() else { return };
				let mut store = Items.lock();
				if Live.load(Ordering::Acquire) && store.add(kept, now_ms()).is_some() {
					Rev.fetch_add(1, Ordering::Release);
				}
			}).map(|listener| Recording { listener: Arc::new(listener), store, changes: Changes, active: Active })
		}).await;
		Cx.update(|Cx| {
			Cx.remove_global::<Starting>();
			match Started {
				Ok(Recording) if wanted(Cx) => {
					Recording.active.store(true, Ordering::Release);
					Cx.set_global(Recording);
				}
				Ok(Recording) => Recording.listener.stop(),
				Err(E) => log::warn!("clipboard history: the listener could not start: {E:#}"),
			}
			crate::shell::keylayer::history_changed(Cx);
		});
	}).detach();

}

pub fn revision(Cx: &App) -> u64 {
	Cx.try_global::<Recording>().map_or(0, |r| r.changes.load(Ordering::Acquire))
}

pub fn snapshot(Cx: &App) -> Option<gpui::Task<Vec<Row>>> {

	let store = Cx.try_global::<Recording>()?.store.clone();
	Some(Cx.background_executor().spawn(async move {
		let mut New: Vec<(u64, Vec<u8>, bool)> = Vec::new();
		let mut Rows: Vec<Row> = {
			let store = store.lock();
			let Known = THUMBS.lock();
			store.entries().map(|E| {
				if let Kept::Image { png_or_dib: PngOrDib, is_png: IsPng } = &E.kept && !Known.contains_key(&E.id) {
					New.push((E.id, PngOrDib.clone(), *IsPng));
				}
				Row { id: E.id, pinned: E.pinned, shown: preview(&E.kept), thumb: None }
			}).collect()
		};
		let Made: Vec<(u64, Arc<gpui::RenderImage>)> = New.into_iter().filter_map(|(Id, Bytes, Png)| thumbnail(&Bytes, Png).map(|T| (Id, T))).collect();
		let mut Thumbs = THUMBS.lock();
		Thumbs.extend(Made);
		Thumbs.retain(|Id, _| Rows.iter().any(|r| r.id == *Id));
		for r in &mut Rows {
			r.thumb = Thumbs.get(&r.id).cloned();
		}
		Rows
	}))

}

pub fn edit(edit: Edit, Cx: &App) {

	let Some(r) = Cx.try_global::<Recording>() else { return };
	let (store, Changes) = (r.store.clone(), r.changes.clone());
	Cx.background_executor().spawn(async move {
		let mut store = store.lock();
		match edit {
			Edit::Pin(Id) => { store.toggle_pin(Id); }
			Edit::Delete(Id) => { store.remove(Id); }
			Edit::Clear => store.clear(true),
		}
		Changes.fetch_add(1, Ordering::Release);
	}).detach();

}

pub fn paste_entry(Id: u64, Target: isize, Cx: &App) -> Option<gpui::Task<PasteResult>> {

	let r = Cx.try_global::<Recording>()?;
	let (store, listener) = (r.store.clone(), r.listener.clone());
	Some(Cx.background_executor().spawn(async move {
		let Some(Entry) = store.lock().get(Id).cloned() else { return PasteResult::Failed };
		paste::paste(&Entry.kept, Target, &listener)
	}))

}

#[cfg(test)]
mod tests {
	use super::{ClipKey, Kept, Preview, page_size, image_size, dib_as_bmp, thumbnail, move_selection, note_for, preview, selected_index, visible_rows};

	#[test]
	fn a_copied_picture_gets_a_small_copy_for_its_row() {

		let mut Dib = vec![0u8; 40];
		Dib[0] = 40;
		Dib[4..8].copy_from_slice(&2i32.to_le_bytes());
		Dib[8..12].copy_from_slice(&2i32.to_le_bytes());
		Dib[12] = 1;
		Dib[14] = 32;
		Dib.extend_from_slice(&[0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]);
		let Bmp = dib_as_bmp(&Dib).unwrap();
		assert_eq!(&Bmp[..2], b"BM");
		assert_eq!(u32::from_le_bytes([Bmp[10], Bmp[11], Bmp[12], Bmp[13]]), 54, "the pixels start after the two headers");
		let Decoded = image::load_from_memory_with_format(&Bmp, image::ImageFormat::Bmp).unwrap().to_rgba8();
		assert_eq!(Decoded.get_pixel(0, 0)[3], 255);
		assert!(thumbnail(&Dib, false).is_some());
		let mut Png = Vec::new();
		image::RgbaImage::new(600, 200).write_to(&mut std::io::Cursor::new(&mut Png), image::ImageFormat::Png).unwrap();
		let T = thumbnail(&Png, true).unwrap();
		let Size = T.size(0);
		assert_eq!((Size.width.0, Size.height.0), (128, 43));
		assert!(dib_as_bmp(&[0u8; 8]).is_none(), "too short to be a bitmap");
		assert!(thumbnail(b"not a picture", true).is_none());

	}
	use fw_win::cliphist::paste::PasteResult;
	use std::path::PathBuf;

	#[test]
	fn the_selection_stays_on_its_entry_when_the_list_moves() {

		assert_eq!(selected_index(&[9, 7, 5], Some(7), 1), 1);
		assert_eq!(selected_index(&[11, 9, 7, 5], Some(7), 1), 2);
		assert_eq!(selected_index(&[9, 5], Some(7), 1), 1);
		assert_eq!(selected_index(&[9], Some(7), 3), 0);
		assert_eq!(selected_index(&[], Some(7), 3), 0);
		assert_eq!(selected_index(&[9, 5], None, 0), 0);

	}

	#[test]
	fn the_page_fits_below_the_tabs_at_both_sizes() {

		assert_eq!(page_size(432. - 16. - 40. - 24.), 8);
		assert_eq!(page_size(232. - 16. - 40. - 24.), 3);
		assert_eq!(visible_rows(3, 12, 3, 1), 1..4);
		assert_eq!(visible_rows(1, 12, 3, 3), 1..4);
		for Page in 1..=8 {
			for Len in 1..=50 {
				for Sel in 0..Len {
					let Rows = visible_rows(Sel, Len, Page, 5);
					assert_eq!(Rows.len(), Page.min(Len));
					assert!(Rows.contains(&Sel) && Rows.end <= Len);
				}
			}
		}

	}

	#[test]
	fn up_and_down_stop_at_the_ends_and_home_end_and_pages_jump() {

		assert_eq!(move_selection(0, 5, ClipKey::Up, 8), 0);
		assert_eq!(move_selection(4, 5, ClipKey::Down, 8), 4);
		assert_eq!(move_selection(2, 5, ClipKey::Down, 8), 3);
		assert_eq!(move_selection(2, 5, ClipKey::Home, 8), 0);
		assert_eq!(move_selection(2, 5, ClipKey::End, 8), 4);
		assert_eq!(move_selection(3, 30, ClipKey::PageDown, 3), 6);
		assert_eq!(move_selection(28, 30, ClipKey::PageDown, 8), 29);
		assert_eq!(move_selection(3, 30, ClipKey::PageUp, 8), 0);
		assert_eq!(move_selection(0, 0, ClipKey::Down, 8), 0);

	}

	#[test]
	fn a_text_row_is_its_first_line_folded_and_cut() {

		assert_eq!(preview(&Kept::Text("\n  hello   big\tworld \nsecond".into())), Preview::Text("hello big world".into()));
		let Long = "x".repeat(500);
		assert_eq!(preview(&Kept::Text(Long)), Preview::Text("x".repeat(120)));

	}

	#[test]
	fn a_file_row_is_the_name_or_the_count() {

		let One = Kept::Files { paths: vec![PathBuf::from(r"C:\a\report.pdf")], move_: false };
		assert_eq!(preview(&One), Preview::File("report.pdf".into()));
		let Many = Kept::Files { paths: vec![PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c")], move_: true };
		assert_eq!(preview(&Many), Preview::Files(3));

	}

	#[test]
	fn a_picture_row_reads_its_size_from_the_head_of_the_bytes() {

		let mut Png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
		Png.extend_from_slice(&640u32.to_be_bytes());
		Png.extend_from_slice(&480u32.to_be_bytes());
		assert_eq!(image_size(&Png, true), Some((640, 480)));
		assert_eq!(image_size(&Png[..10], true), None);
		let mut Dib = vec![0u8; 40];
		Dib[0] = 40;
		Dib[4..8].copy_from_slice(&320i32.to_le_bytes());
		Dib[8..12].copy_from_slice(&(-200i32).to_le_bytes());
		assert_eq!(image_size(&Dib, false), Some((320, 200)), "a top-down bitmap has a negative height");
		assert_eq!(preview(&Kept::Image { png_or_dib: Png, is_png: true }), Preview::Image(Some((640, 480))));

	}

	#[test]
	fn only_a_refused_paste_says_something() {

		assert_eq!(note_for(PasteResult::Sent), None);
		assert_eq!(note_for(PasteResult::Failed), None);
		assert_eq!(note_for(PasteResult::TargetElevated), Some("elevated"));
		assert_eq!(note_for(PasteResult::KeysHeld), Some("copied"));
		assert_eq!(note_for(PasteResult::NotForeground), Some("copied"));

	}
}

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::*;
use fw_ui::{FluentBuilder as _, h_flex, v_flex};
use fw_win::look::decode::DecodedSource;
use fw_win::thumbs::Bgra;

use super::zoom;
use crate::look::viewer::{MoreItem, Prepared, Probe, ThemeChoice, Viewer};
use crate::look::config::LookSettings;
use crate::settings::LookImageTheme;
use crate::t;

pub const EXTENSIONS: &[&str] = &[
	"jpg", "jpeg", "jfif", "jpe", "png", "apng", "gif", "bmp", "dib", "ico", "cur", "webp", "avif", "heic", "heif", "tif", "tiff", "svg",
	"svgz", "tga", "psd", "psb", "dds", "exr", "hdr", "jxl", "qoi", "pbm", "pgm", "ppm", "pnm", "wdp", "jxr", "arw", "cr2", "cr3", "crw", "dng",
	"erf", "kdc", "mef", "mos", "mrw", "nef", "nrw", "orf", "pef", "raf", "raw", "rw2", "rwl", "sr2", "srf", "srw", "x3f",
];

#[derive(Default)]
pub struct ImageViewer {
	view: Option<Entity<ImageView>>,
	active: Option<Rc<Cell<bool>>>,
}

impl Viewer for ImageViewer {
	fn name(&self) -> &'static str {
		"image"
	}
	fn priority(&self) -> i32 {
		0
	}
	fn can_handle(&self, F: &Probe) -> bool {
		F.is_file() && (EXTENSIONS.contains(&F.ext.as_str()) || fw_win::design::sniff(&F.ext, &F.head))
	}
	fn prepare(&mut self, F: &Probe, Cx: &mut App) -> Prepared {

		let Name = super::file_name(&F.path);
		let Raw = fw_win::look::decode::is_raw(&F.ext);
		let Dims = if Raw { None } else { fw_win::look::decode::dimensions(&F.path) };
		let path = F.path.clone();
		self.cleanup();
		let Active = Rc::new(Cell::new(true));
		self.active = Some(Active.clone());
		self.view = Some(Cx.new(|Cx| ImageView::new(path, Dims, Raw, Active, Cx)));
		let (W, H) = Dims.map_or((800.0, 600.0), |(W, H)| (W as f32, H as f32));
		let Title = match Dims {
			_ if fw_win::design::is_design_ext(&F.ext) => Name,
			Some((W, H)) => format!("{W}×{H}: {Name}"),
			None => Name,
		};
		let mut P = Prepared::new((W.max(240.0), H.max(160.0)), Title);
		P.overlay_titlebar = true;
		P.drag_by_body = false;
		P.theme = Some(match Cx.global::<LookSettings>().look_image_theme {
			LookImageTheme::Dark => ThemeChoice::Dark,
			LookImageTheme::Light => ThemeChoice::Light,
		});
		P

	}
	fn render(&mut self, _window: &mut Window, _cx: &mut App) -> AnyElement {
		self.view.as_ref().map_or_else(|| div().into_any_element(), |V| V.clone().into_any_element())
	}
	fn more_menu(&self) -> Vec<MoreItem> {

		let Some(V) = self.view.clone() else { return vec![] };
		let Item = |Label: &'static str, F: fn(&mut ImageView, &mut Window, &mut Context<ImageView>)| {
			let V = V.clone();
			MoreItem { label: Label.into(), action: Rc::new(move |Window: &mut Window, Cx: &mut App| V.update(Cx, |Iv, Cx| F(Iv, Window, Cx))) }
		};
		vec![
			Item(t!("Panoya kopyala"), |V, _, Cx| V.copy(Cx)),
			Item(t!("PNG olarak kaydet…"), |V, _, Cx| V.save_png(Cx)),
			Item(t!("Sola döndür"), |V, _, Cx| V.turn(3, Cx)),
			Item(t!("Sağa döndür"), |V, _, Cx| V.turn(1, Cx)),
			Item(t!("Renkleri ters çevir"), |V, _, Cx| V.toggle_invert(Cx)),
			Item(t!("EXIF bilgisi"), |V, _, Cx| {
				V.show_exif = !V.show_exif;
				Cx.notify();
			}),
			Item(t!("Zemin: koyu/açık"), |_, _, Cx| {
				crate::look::config::update(Cx, |s| {
					s.look_image_theme = match s.look_image_theme {
						LookImageTheme::Dark => LookImageTheme::Light,
						LookImageTheme::Light => LookImageTheme::Dark,
					}
				});
				Cx.notify();
			}),
		]

	}
	fn on_key(&mut self, Key: &str, Mods: &Modifiers, _window: &mut Window, Cx: &mut App) -> bool {

		let (Some(V), Some(Quarters)) = (&self.view, turn_of_key(Key, Mods)) else { return false };
		V.update(Cx, |V, Cx| V.turn(Quarters, Cx));
		true

	}
	fn cleanup(&mut self) {

		if let Some(Active) = self.active.take() {
			Active.set(false);
		}
		self.view = None;

	}
}

impl Drop for ImageViewer {
	fn drop(&mut self) {
		self.cleanup();
	}
}

enum State {
	Loading,
	Ready,
	Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImageAction {
	Copy,
	SavePng,
}

#[derive(Default)]
struct PendingActions(Vec<ImageAction>);

impl PendingActions {
	fn push(&mut self, Action: ImageAction) {
		if !self.0.contains(&Action) {
			self.0.push(Action);
		}
	}

	fn take(&mut self) -> Vec<ImageAction> {
		std::mem::take(&mut self.0)
	}
}

fn detail_improves(Current: (u32, u32), Candidate: (u32, u32)) -> bool {

	let (W, H) = Current;
	let (Nw, Nh) = Candidate;
	Candidate != Current && Nw >= W && Nh >= H && fw_win::look::decode::same_raw_aspect(Current, Candidate)

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
	len: u64,
	modified: Option<std::time::SystemTime>,
	created: Option<std::time::SystemTime>,
}

impl FileStamp {
	fn read(path: &Path) -> Option<Self> {

		let Metadata = fs::metadata(path).ok()?;
		Some(Self { len: Metadata.len(), modified: Metadata.modified().ok(), created: Metadata.created().ok() })

	}
}

struct RawPreview {
	orientation: u8,
	size: (u32, u32),
	stamp: Option<FileStamp>,
}

pub struct ImageView {
	path: PathBuf,
	active: Rc<Cell<bool>>,
	dims: Option<(f32, f32)>,
	thumb: Option<Arc<RenderImage>>,
	delays: Vec<u32>,
	frames: Vec<Arc<RenderImage>>,
	frame: usize,
	has_alpha: bool,
	exif: Vec<(String, String)>,
	state: State,
	zoom: Option<f32>,
	offset: (f32, f32),
	drag: Option<((f32, f32), (f32, f32))>,
	label_until: Option<Instant>,
	label_task: Option<Task<()>>,
	inverted: bool,
	frames_inverted: bool,
	turned: u8,
	shown_turned: u8,
	redraw_task: Option<Task<()>>,
	redraw_generation: u64,
	show_exif: bool,
	raw_detail: Option<Task<()>>,
	pending_actions: PendingActions,
	_tasks: Vec<Task<()>>,
}

fn render_image(B: &Bgra) -> Option<Arc<RenderImage>> {
	render_image_owned(Bgra { width: B.width, height: B.height, data: B.data.clone() })
}

fn render_image_owned(B: Bgra) -> Option<Arc<RenderImage>> {

	let Buf = image::RgbaImage::from_raw(B.width, B.height, B.data)?;
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

fn pixels_of(Img: &RenderImage) -> Option<Bgra> {

	let S = Img.size(0);
	Some(Bgra { width: S.width.0 as u32, height: S.height.0 as u32, data: Img.as_bytes(0)?.to_vec() })

}

struct Ready {
	source: DecodedSource,
	width: u32,
	height: u32,
	exif: Vec<(String, String)>,
	has_alpha: bool,
	delays: Vec<u32>,
	frames: Vec<Arc<RenderImage>>,
	turned: u8,
}

impl Ready {
	fn turn(mut self, Quarters: u8) -> Self {

		if Quarters % 4 != 0 {
			(self.width, self.height) = turned_size((self.width, self.height), Quarters);
			self.frames = self.frames.iter().filter_map(|F| render_image_owned(turn_pixels(pixels_of(F)?, Quarters))).collect();
			self.turned = (self.turned + Quarters) % 4;
		}
		self

	}
}

fn ready(D: fw_win::look::decode::Decoded) -> Ready {

	let HasAlpha = D.frames.iter().any(|(B, _)| B.data.chunks_exact(4).any(|P| P[3] < 255));
	let Delays = D.frames.iter().map(|(_, Ms)| *Ms).collect();
	let Frames = D.frames.into_iter().filter_map(|(B, _)| render_image_owned(B)).collect();
	Ready { source: D.source, width: D.width, height: D.height, exif: D.exif, has_alpha: HasAlpha, delays: Delays, frames: Frames, turned: 0 }

}

fn invert_pixels(Data: &mut [u8]) {
	for Px in Data.chunks_exact_mut(4) {
		Px[0] = 255 - Px[0];
		Px[1] = 255 - Px[1];
		Px[2] = 255 - Px[2];
	}
}

fn turn_pixels(B: Bgra, Quarters: u8) -> Bgra {

	use image::imageops::{rotate90, rotate180, rotate270};
	let Turn = match Quarters % 4 {
		1 => rotate90,
		2 => rotate180,
		3 => rotate270,
		_ => return B,
	};
	let Some(Img) = image::RgbaImage::from_raw(B.width, B.height, B.data) else { return Bgra { width: 0, height: 0, data: Vec::new() } };
	let Img = Turn(&Img);
	Bgra { width: Img.width(), height: Img.height(), data: Img.into_raw() }

}

fn turned_size<T>((W, H): (T, T), Quarters: u8) -> (T, T) {
	if Quarters % 2 == 1 { (H, W) } else { (W, H) }
}

fn turns_left(Shown: u8, Wanted: u8) -> u8 {
	(Wanted + 4 - Shown) % 4
}

fn turn_of_key(Key: &str, Mods: &Modifiers) -> Option<u8> {
	(Key == "r" && Mods.control && !Mods.alt && !Mods.platform).then_some(if Mods.shift { 3 } else { 1 })
}

fn encode_png(B: Bgra, Invert: bool) -> Option<Vec<u8>> {

	let mut Rgba = B.data;
	if Invert {
		invert_pixels(&mut Rgba);
	}
	for Px in Rgba.chunks_exact_mut(4) {
		Px.swap(0, 2);
	}
	let Img = image::RgbaImage::from_raw(B.width, B.height, Rgba)?;
	let mut Out = std::io::Cursor::new(Vec::new());
	Img.write_to(&mut Out, image::ImageFormat::Png).ok()?;
	Some(Out.into_inner())

}

fn checker_tiles(Shown: (f32, f32), Dark: bool) -> Vec<AnyElement> {

	let Cols = (Shown.0 / 1024.0f32).ceil().clamp(1., 64.) as u32;
	let Rows = (Shown.1 / 1024.0f32).ceil().clamp(1., 64.) as u32;
	let Tex = checker(Dark);
	(0..Rows)
		.flat_map(|r| (0..Cols).map(move |c| (r, c)))
		.map(|(r, c)| gpui::img(Tex.clone()).absolute().left(px(c as f32 * 1024.0f32)).top(px(r as f32 * 1024.0f32)).w(px(1024.0f32)).h(px(1024.0f32)).into_any_element())
		.collect()

}

fn checker(Dark: bool) -> Arc<RenderImage> {

	thread_local! {
		static C: std::cell::RefCell<[Option<Arc<RenderImage>>; 2]> = const { std::cell::RefCell::new([None, None]) };
	}
	C.with(|c| {
		let mut c = c.borrow_mut();
		let Slot = &mut c[Dark as usize];
		Slot.get_or_insert_with(|| {
			let (N, cell) = (1024u32, 8u32);
			let (A, B) = if Dark { (0x2a, 0x36) } else { (0xff, 0xe6) };
			let mut Data = Vec::with_capacity((N * N * 4) as usize);
			for Y in 0..N {
				for X in 0..N {
					let V = if ((X / cell) + (Y / cell)) % 2 == 0 { A } else { B };
					Data.extend_from_slice(&[V, V, V, 255]);
				}
			}
			render_image(&Bgra { width: N, height: N, data: Data }).expect("checker")
		})
		.clone()
	})

}

impl ImageView {
	fn new(path: PathBuf, Dims: Option<(u32, u32)>, Raw: bool, Active: Rc<Cell<bool>>, Cx: &mut Context<Self>) -> Self {

		let mut V = Self {
			path: path.clone(),
			active: Active,
			dims: Dims.map(|(W, H)| (W as f32, H as f32)),
			thumb: None,
			delays: Vec::new(),
			frames: Vec::new(),
			frame: 0,
			has_alpha: false,
			exif: Vec::new(),
			state: State::Loading,
			zoom: None,
			offset: (0.0, 0.0),
			drag: None,
			label_until: None,
			label_task: None,
			inverted: false,
			frames_inverted: false,
			turned: 0,
			shown_turned: 0,
			redraw_task: None,
			redraw_generation: 0,
			show_exif: false,
			raw_detail: None,
			pending_actions: PendingActions::default(),
			_tasks: Vec::new(),
		};
		Cx.on_release(|V: &mut Self, Cx| {
			for Img in V.frames.drain(..).chain(V.thumb.take()) {
				Cx.drop_image(Img, None);
			}
		})
		.detach();
		if Raw {
			let Load = Cx.background_spawn(async move {
				let Stamp = FileStamp::read(&path);
				let Preview = fw_win::look::decode::decode_raw_preview(&path, 2560u32)?;
				if Stamp != FileStamp::read(&path) {
					return None;
				}
				let RawPreview = RawPreview { orientation: Preview.orientation, size: (Preview.width, Preview.height), stamp: Stamp };
				Some((ready(Preview), RawPreview))
			});
			V._tasks.push(Cx.spawn(async move |This, Cx| {
				let Preview = match Load.await {
					Some((Image, Preview)) => Some((Self::turn_like_view(&This, Image, Cx).await, Preview)),
					None => None,
				};
				let _ = This.update(Cx, |V, Cx| {
					if !V.active.get() {
						return;
					}
					match Preview {
						Some((Image, Preview)) => {
							V.loaded(Ok(Image), Some(Preview), Cx);
						}
						None => V.load_with_thumbnail(true, Cx),
					}
				});
			}));
		} else {
			V.load_with_thumbnail(false, Cx);
		}
		V

	}

	fn load_with_thumbnail(&mut self, Raw: bool, Cx: &mut Context<Self>) {

		use fw_win::look::decode::{decode_full, decode_picture};
		use fw_win::thumbs::Kind;

		let P = self.path.clone();
		let kind = if Raw { Kind::ThumbnailOnly } else { Kind::Thumbnail };
		let Thumb = Cx.background_spawn(async move { fw_win::thumbs::get_image(&P, 256, kind).ok() });
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			if let Some(t) = Thumb.await {
				let _ = This.update(Cx, |V, Cx| {
					if V.active.get() && V.frames.is_empty() {
						let t = turn_pixels(t, V.shown_turned);
						V.dims.get_or_insert((t.width as f32, t.height as f32));
						V.thumb = render_image_owned(t);
						Cx.notify();
					}
				});
			}
		}));
		let path = self.path.clone();
		let Decode = if Raw { decode_picture } else { decode_full };
		let Full = Cx.background_spawn(async move { Decode(&path, 8192u32).map(ready) });
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			let r = match Full.await {
				Ok(D) => Ok(Self::turn_like_view(&This, D, Cx).await),
				E => E,
			};
			let _ = This.update(Cx, |V, Cx| V.loaded(r, None, Cx));
		}));

	}

	async fn turn_like_view(This: &WeakEntity<Self>, D: Ready, Cx: &mut AsyncApp) -> Ready {
		match This.read_with(Cx, |V, _| V.turned) {
			Ok(Quarters) if Quarters != 0 => Cx.background_spawn(async move { D.turn(Quarters) }).await,
			_ => D,
		}
	}

	fn loaded(&mut self, r: anyhow::Result<Ready>, Preview: Option<RawPreview>, Cx: &mut Context<Self>) {

		if !self.active.get() {
			return;
		}
		match r {
			Ok(D) => {
				log::debug!("look image {} ready via {:?}", self.path.display(), D.source);
				log::debug!("look image display size: {}x{}", D.width, D.height);
				match D.source {
					DecodedSource::WindowsCodec => crate::look::trace::mark("windows codec image"),
					DecodedSource::EmbeddedJpeg => crate::look::trace::mark("embedded JPEG image"),
					DecodedSource::ShellThumbnail => crate::look::trace::mark("shell photo thumbnail"),
					_ => {}
				}
				crate::look::trace::mark(if Preview.is_some() { "raw embedded preview" } else { "tam resim" });
				self.dims = Some((D.width as f32, D.height as f32));
				self.shown_turned = D.turned;
				self.exif = D.exif;
				self.has_alpha = D.has_alpha;
				self.delays = D.delays;
				for Img in std::mem::replace(&mut self.frames, D.frames) {
					Cx.drop_image(Img, None);
				}
				self.frames_inverted = false;
				self.refresh_frames(Cx);
				if let Some(t) = self.thumb.take() {
					Cx.drop_image(t, None);
				}
				self.state = State::Ready;
				if self.frames.len() > 1 {
					self.animate(Cx);
				}
			}
			Err(E) => {
				log::warn!("look image {}: {E:#}", self.path.display());
				self.state = State::Failed(E.to_string());
			}
		}
		if let Some(Preview) = Preview {
			self.load_raw_detail(Preview, Cx);
		} else if self.raw_detail.is_none() {
			self.run_pending_actions(Cx);
		}
		Cx.notify();

	}

	fn load_raw_detail(&mut self, Preview: RawPreview, Cx: &mut Context<Self>) {

		let path = self.path.clone();
		self.raw_detail = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Duration::from_millis(60)).await;
			if !This.read_with(Cx, |V, _| V.active.get()).unwrap_or(false) {
				return;
			}
			let Result = Cx.background_spawn(async move {
				let Before = FileStamp::read(&path);
				if Preview.stamp.is_some() && Preview.stamp != Before {
					anyhow::bail!("RAW file changed after the preview was loaded");
				}
				let Decoded = fw_win::look::decode::decode_raw_detail(&path, 8192u32, Preview.orientation, Preview.size)?;
				if Before != FileStamp::read(&path) {
					anyhow::bail!("RAW file changed while loading detail");
				}
				Ok(ready(Decoded))
			}).await;
			let Result = match Result {
				Ok(D) => Ok(Self::turn_like_view(&This, D, Cx).await),
				E => E,
			};
			let _ = This.update(Cx, |V, Cx| {
				if !V.active.get() {
					return;
				}
				match Result {
					Ok(mut Detail) => {
						let FrameSize = |F: &Arc<RenderImage>| {
							let Size = F.size(0);
							(Size.width.0 as u32, Size.height.0 as u32)
						};
						if V.frames.first().zip(Detail.frames.first()).is_some_and(|(Preview, Image)| {
							detail_improves(turned_size(FrameSize(Preview), V.shown_turned), turned_size(FrameSize(Image), Detail.turned))
						}) {
							if Detail.turned != V.shown_turned {
								V.zoom = None;
							} else if let (Some(Zoom), Some((Width, _))) = (V.zoom, V.dims) {
								V.zoom = Some(Zoom * Width / Detail.width as f32);
							}
							if Detail.exif.is_empty() {
								Detail.exif = std::mem::take(&mut V.exif);
							}
							V.loaded(Ok(Detail), None, Cx);
						}
					}
					Err(E) => log::warn!("look RAW detail {}: {E:#}", V.path.display()),
				}
				V.raw_detail = None;
				V.run_pending_actions(Cx);
			});
		}));

	}

	fn run_pending_actions(&mut self, Cx: &mut Context<Self>) {
		for Action in self.pending_actions.take() {
			match Action {
				ImageAction::Copy => self.copy(Cx),
				ImageAction::SavePng => self.save_png(Cx),
			}
		}
	}

	fn wait_for_image(&mut self, Action: ImageAction) -> bool {

		if !self.active.get() {
			return true;
		}
		if matches!(self.state, State::Loading) || self.raw_detail.is_some() {
			self.pending_actions.push(Action);
			return true;
		}
		false

	}

	fn animate(&mut self, Cx: &mut Context<Self>) {

		let Delays: Vec<u32> = self.delays.clone();
		self._tasks.push(Cx.spawn(async move |This, Cx| {
			let mut I = 0usize;
			loop {
				Cx.background_executor().timer(Duration::from_millis(Delays[I % Delays.len()].max(20) as u64)).await;
				I += 1;
				if This
					.update(Cx, |V, Cx| {
						V.frame = I % V.frames.len().max(1);
						Cx.notify();
					})
					.is_err()
				{
					break;
				}
			}
		}));

	}

	fn toggle_invert(&mut self, Cx: &mut Context<Self>) {

		self.inverted = !self.inverted;
		self.refresh_frames(Cx);
		Cx.notify();

	}

	fn turn(&mut self, Quarters: u8, Cx: &mut Context<Self>) {

		self.turned = (self.turned + Quarters) % 4;
		if self.frames.is_empty() {
			let Quarters = turns_left(self.shown_turned, self.turned);
			if let Some(t) = self.thumb.take() {
				self.thumb = pixels_of(&t).and_then(|B| render_image_owned(turn_pixels(B, Quarters)));
				Cx.drop_image(t, None);
			}
			self.set_shown_turn(Quarters);
		} else {
			self.refresh_frames(Cx);
		}
		Cx.notify();

	}

	fn set_shown_turn(&mut self, Quarters: u8) {
		if Quarters != 0 {
			self.shown_turned = (self.shown_turned + Quarters) % 4;
			self.dims = self.dims.map(|D| turned_size(D, Quarters));
			self.zoom = None;
			self.drag = None;
		}
	}

	fn refresh_frames(&mut self, Cx: &mut Context<Self>) {

		self.redraw_generation = self.redraw_generation.wrapping_add(1);
		self.redraw_task = None;
		let Quarters = turns_left(self.shown_turned, self.turned);
		let Invert = self.inverted != self.frames_inverted;
		if (!Invert && Quarters == 0) || self.frames.is_empty() {
			return;
		}
		let Frames = self.frames.clone();
		let Generation = self.redraw_generation;
		let Inverted = self.inverted;
		let Work = Cx.background_spawn(async move {
			Frames.iter().map(|F| {
				let mut B = turn_pixels(pixels_of(F)?, Quarters);
				if Invert {
					invert_pixels(&mut B.data);
				}
				render_image_owned(B)
			}).collect::<Option<Vec<_>>>()
		});
		self.redraw_task = Some(Cx.spawn(async move |This, Cx| {
			let Redrawn = Work.await;
			let _ = This.update(Cx, |V, Cx| {
				if V.active.get() && V.redraw_generation == Generation {
					V.redraw_task = None;
					if let Some(Redrawn) = Redrawn {
						for Img in std::mem::replace(&mut V.frames, Redrawn) {
							Cx.drop_image(Img, None);
						}
						V.frames_inverted = Inverted;
						V.set_shown_turn(Quarters);
						Cx.notify();
					}
				}
			});
		}));

	}

	fn png_bytes(&self) -> Option<Vec<u8>> {

		let F = self.frames.get(self.frame.min(self.frames.len().saturating_sub(1)))?;
		encode_png(turn_pixels(pixels_of(F)?, turns_left(self.shown_turned, self.turned)), self.inverted != self.frames_inverted)

	}

	fn copy(&mut self, Cx: &mut Context<Self>) {

		if self.wait_for_image(ImageAction::Copy) {
			return;
		}
		if let Some(Png) = self.png_bytes() {
			Cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(ImageFormat::PNG, Png)));
		}

	}

	fn save_png(&mut self, Cx: &mut Context<Self>) {

		if self.wait_for_image(ImageAction::SavePng) {
			return;
		}
		let Some(Png) = self.png_bytes() else { return };
		let Dir = self.path.parent().map(Path::to_path_buf).unwrap_or_default();
		let Stem = self.path.file_stem().map(|S| S.to_string_lossy().into_owned()).unwrap_or_else(|| "resim".into());
		crate::look::app::png_save_started(Cx);
		let Rx = Cx.prompt_for_new_path(&Dir, Some(&format!("{Stem}.png")));
		Cx.spawn(async move |_, Cx| {
			if let Ok(Ok(Some(Target))) = Rx.await {
				if let Err(E) = Cx.background_spawn(async move { std::fs::write(Target, Png) }).await {
					log::warn!("look save png: {E}");
				}
			}
			Cx.update(crate::look::app::png_save_finished);
		})
		.detach();

	}

	fn show_label(&mut self, Cx: &mut Context<Self>) {

		self.label_until = Some(Instant::now() + Duration::from_millis(900));
		self.label_task = Some(Cx.spawn(async move |This, Cx| {
			Cx.background_executor().timer(Duration::from_millis(950)).await;
			let _ = This.update(Cx, |_, Cx| Cx.notify());
		}));

	}

	fn layout(&self, Area: (f32, f32)) -> Option<(f32, f32, (f32, f32))> {

		let Dims = self.dims?;
		let Fit = zoom::fit_zoom(Dims, Area);
		let Z = self.zoom.unwrap_or(Fit);
		Some((Z, Fit, (Dims.0 * Z, Dims.1 * Z)))

	}
}

fn area_of(Window: &Window) -> (f32, f32) {

	let S = Window.viewport_size();
	(f32::from(S.width), f32::from(S.height))

}

impl Render for ImageView {
	fn render(&mut self, Window: &mut Window, Cx: &mut Context<Self>) -> impl IntoElement {

		let Light = Cx.global::<LookSettings>().look_image_theme == LookImageTheme::Light;
		let (Bg, Fg) = if Light { (rgb(0xf3f3f3), rgb(0x1a1a1a)) } else { (rgb(0x1c1c1c), rgb(0xf0f0f0)) };
		let Area = area_of(Window);
		let Layout = self.layout(Area);
		if let Some((_, _, Shown)) = Layout {
			self.offset = zoom::clamp_offset(self.offset, Shown, Area);
		}
		let (Ox, Oy) = self.offset;
		let Image = self.frames.get(self.frame).cloned().or_else(|| self.thumb.clone());
		let Label = self.label_until.filter(|t| Instant::now() < *t).and(Layout).map(|(Z, ..)| format!("{:.0}%", Z * 100.0));

		let mut Root = div()
			.id("look-image")
			.relative()
			.size_full()
			.overflow_hidden()
			.bg(Bg)
			.on_scroll(Cx.listener(|V, Ev: &ScrollEvent, Window, Cx| {
				let Dy = match Ev.delta {
					ScrollDelta::Pixels(P) => f32::from(P.y) / 100.0,
					ScrollDelta::Lines(L) => L.y / 3.0,
				};
				if Dy == 0.0 {
					return;
				}
				let Area = area_of(Window);
				let Some((Z, Fit, _)) = V.layout(Area) else { return };
				let Nz = zoom::step(Z, Fit, Dy);
				let Cursor = (f32::from(Ev.position.x), f32::from(Ev.position.y));
				V.offset = zoom::zoom_offset(V.offset, Cursor, Z, Nz);
				V.zoom = if (Nz - Fit).abs() < 1e-6 { None } else { Some(Nz) };
				V.show_label(Cx);
				Cx.notify();
			}))
			.on_mouse_down(MouseButton::Left, Cx.listener(|V, Ev: &MouseDownEvent, _, Cx| {
				if Ev.click_count == 2 {
					V.zoom = None;
					V.show_label(Cx);
					Cx.notify();
					return;
				}
				V.drag = Some(((f32::from(Ev.position.x), f32::from(Ev.position.y)), V.offset));
			}))
			.on_mouse_up(MouseButton::Left, Cx.listener(|V, _: &MouseUpEvent, _, _| V.drag = None))
			.on_mouse_move(Cx.listener(|V, Ev: &MouseMoveEvent, _, Cx| {
				if let Some((Start, From)) = V.drag {
					if Ev.pressed_button != Some(MouseButton::Left) {
						V.drag = None;
						return;
					}
					V.offset = (From.0 + f32::from(Ev.position.x) - Start.0, From.1 + f32::from(Ev.position.y) - Start.1);
					Cx.notify();
				}
			}));

		if let (Some(ImgSrc), Some((_, _, Shown))) = (Image, Layout) {
			if self.has_alpha && !self.inverted {
				Root = Root.child(
					div()
						.absolute()
						.left(px(Ox))
						.top(px(Oy))
						.w(px(Shown.0))
						.h(px(Shown.1))
						.overflow_hidden()
						.children(checker_tiles(Shown, !Light)),
				);
			}
			Root = Root.child(gpui::img(ImgSrc).absolute().left(px(Ox)).top(px(Oy)).w(px(Shown.0)).h(px(Shown.1)).object_fit(ObjectFit::Fill));
		} else if let State::Failed(E) = &self.state {
			Root = Root.child(
				v_flex()
					.size_full()
					.items_center()
					.justify_center()
					.gap_2()
					.text_color(Fg)
					.child(t!("Bu resim açılamadı"))
					.child(div().text_xs().opacity(0.7).child(E.clone())),
			);
		}
		if let Some(L) = Label {
			Root = Root.child(
				div().absolute().inset_0().flex().items_center().justify_center().child(
					div().px_4().py_2().rounded(px(8.)).bg(hsla(0., 0., 0., 0.6)).text_color(white()).text_lg().child(L),
				),
			);
		}
		if self.show_exif && !self.exif.is_empty() {
			Root = Root.child(
				v_flex()
					.id("look-exif")
					.absolute()
					.left(px(12.))
					.bottom(px(12.))
					.max_h(px((Area.1 - 80.0).max(100.0)))
					.overflow_y_scroll()
					.p_3()
					.gap_0p5()
					.rounded(px(8.))
					.bg(hsla(0., 0., 0., 0.65))
					.text_color(white())
					.text_xs()
					.children(self.exif.iter().map(|(K, V)| h_flex().gap_2().child(div().opacity(0.7).child(K.clone())).child(V.clone()))),
			);
		}
		Root.when(matches!(self.state, State::Loading) && self.thumb.is_none(), |D| {
			D.child(div().absolute().inset_0().flex().items_center().justify_center().text_color(Fg).opacity(0.6).child(t!("Yükleniyor…")))
		})

	}
}

#[cfg(test)]
mod tests {
	use std::fs;

	use gpui::Modifiers;
	use fw_win::thumbs::Bgra;

	use super::{FileStamp, ImageAction, PendingActions, detail_improves, encode_png, invert_pixels, turn_of_key, turn_pixels, turned_size, turns_left};

	fn turned(Quarters: u8) -> (u32, u32, Vec<u8>) {

		let Data = (1..=6u8).flat_map(|N| [N, N + 10, N + 20, N + 30]).collect();
		let B = turn_pixels(Bgra { width: 3, height: 2, data: Data }, Quarters);
		assert!(B.data.chunks_exact(4).all(|P| P[1] == P[0] + 10 && P[2] == P[0] + 20 && P[3] == P[0] + 30), "a pixel's bytes stay together");
		(B.width, B.height, B.data.chunks_exact(4).map(|P| P[0]).collect())

	}

	#[test]
	fn a_turn_to_the_right_brings_the_left_column_to_the_top() {
		assert_eq!(turned(1), (2, 3, vec![4, 1, 5, 2, 6, 3]));
	}

	#[test]
	fn a_turn_to_the_left_brings_the_right_column_to_the_top() {
		assert_eq!(turned(3), (2, 3, vec![3, 6, 2, 5, 1, 4]));
	}

	#[test]
	fn two_turns_stand_the_picture_on_its_head() {
		assert_eq!(turned(2), (3, 2, vec![6, 5, 4, 3, 2, 1]));
	}

	#[test]
	fn only_an_odd_number_of_turns_swaps_width_and_height() {
		assert_eq!([0, 1, 2, 3].map(|q| turned_size((30, 20), q)), [(30, 20), (20, 30), (30, 20), (20, 30)]);
	}

	#[test]
	fn a_turn_asked_for_while_another_is_drawn_adds_only_what_is_missing() {

		assert_eq!(turns_left(0, 1), 1);
		assert_eq!(turns_left(1, 3), 2);
		assert_eq!(turns_left(3, 0), 1, "a fourth turn to the right goes on to upright");
		assert_eq!(turns_left(2, 2), 0);

	}

	#[test]
	fn ctrl_r_turns_right_and_ctrl_shift_r_left() {

		let Ctrl = Modifiers { control: true, ..Default::default() };
		assert_eq!(turn_of_key("r", &Ctrl), Some(1));
		assert_eq!(turn_of_key("r", &Modifiers { shift: true, ..Ctrl }), Some(3));
		assert_eq!(turn_of_key("r", &Modifiers { alt: true, ..Ctrl }), None);
		assert_eq!(turn_of_key("r", &Modifiers::default()), None);
		assert_eq!(turn_of_key("c", &Ctrl), None);

	}

	#[test]
	fn transparency_after_an_opaque_first_frame_needs_the_checkerboard() {

		let Frame = |Alpha| Bgra { width: 1, height: 1, data: vec![0, 0, 255, Alpha] };
		for Alpha in [255, 0, 128] {
			let Image = super::ready(fw_win::look::decode::Decoded {
				source: super::DecodedSource::Image,
				frames: vec![(Frame(255), 30), (Frame(Alpha), 70)],
				orientation: 1,
				exif: Vec::new(),
				width: 1,
				height: 1,
			});
			assert_eq!(Image.has_alpha, Alpha < 255);
			assert_eq!(Image.delays, [30, 70]);
		}

	}

	#[test]
	fn detail_must_add_pixels_without_changing_the_crop() {

		let Preview = (1616, 1080);
		assert!(detail_improves(Preview, (4608, 3072)));
		assert!(!detail_improves(Preview, Preview));
		assert!(!detail_improves(Preview, (1024, 768)));
		assert!(!detail_improves(Preview, (4000, 3000)));
		assert!(!detail_improves(Preview, (1080, 1616)));
		assert!(!detail_improves(Preview, (4000, 960)));

	}

	#[test]
	fn repeated_actions_during_decode_are_queued_once_in_order() {

		let mut Pending = PendingActions::default();
		Pending.push(ImageAction::SavePng);
		Pending.push(ImageAction::Copy);
		Pending.push(ImageAction::SavePng);
		Pending.push(ImageAction::Copy);
		assert_eq!(Pending.take(), vec![ImageAction::SavePng, ImageAction::Copy]);
		assert!(Pending.take().is_empty());
		Pending.push(ImageAction::Copy);
		assert_eq!(Pending.take(), vec![ImageAction::Copy]);

	}

	#[test]
	fn inversion_preserves_alpha_and_is_reversible() {

		let Original = [0, 64, 255, 118, 255, 1, 42, 254];
		let mut Pixels = Original;
		invert_pixels(&mut Pixels);
		assert_eq!(Pixels, [255, 191, 0, 118, 0, 254, 213, 254]);
		invert_pixels(&mut Pixels);
		assert_eq!(Pixels, Original);

	}

	#[test]
	fn png_export_applies_an_inversion_that_has_not_been_rendered_yet() {

		let Exported = encode_png(Bgra { width: 1, height: 1, data: vec![11, 37, 199, 127] }, true).unwrap();
		let Pixels = image::load_from_memory_with_format(&Exported, image::ImageFormat::Png).unwrap().into_rgba8();
		assert_eq!(Pixels.as_raw(), &[56, 218, 244, 127]);

	}

	#[test]
	fn file_stamp_detects_a_raw_replaced_at_the_same_path() {

		let path = std::env::temp_dir().join(format!("fw-look-file-stamp-{}.arw", std::process::id()));
		fs::write(&path, b"initial").unwrap();
		let Initial = FileStamp::read(&path);
		fs::write(&path, b"replacement").unwrap();
		let Replacement = FileStamp::read(&path);
		fs::remove_file(&path).unwrap();
		assert!(Initial.is_some() && Replacement.is_some());
		assert_ne!(Initial, Replacement);
		assert!(FileStamp::read(&path).is_none());

	}
}

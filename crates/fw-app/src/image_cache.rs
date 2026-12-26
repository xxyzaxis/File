use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::*;
use fw_core::Entry;
use fw_win::thumbs::{Bgra, Kind, Request, Response, ThumbPool, folder_has_own_icon, has_unique_icon};

enum Slot {
	Pending,
	Ready(Arc<RenderImage>),
	Failed,
	FailedAt(std::time::Instant),
}

const FAILED_RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

fn failed_retry_due(FailedAt: std::time::Instant, Now: std::time::Instant) -> bool {
	Now.duration_since(FailedAt) >= FAILED_RETRY_AFTER
}

fn retries(Urgent: bool, IsThumb: bool, Retried: &mut HashSet<u64>, Key: u64) -> bool {
	Urgent || (IsThumb && Retried.insert(Key))
}

#[derive(Clone)]
pub enum PackPicture {
	Ready(Arc<RenderImage>),
	Pending,
	Native,
}

pub fn clear_for_pack_change(Cx: &mut App) {

	forget_shared_icons();
	crate::thumb_cache::clear_memory(Cx);

}

pub struct ImageCache {
	pool: ThumbPool,
	map: HashMap<u64, Slot>,
	thumb_use: HashMap<u64, (u64, usize)>,
	thumb_cost: usize,
	thumb_ready: usize,
	tick: u64,
	evicted: Vec<Arc<RenderImage>>,
	retried: HashSet<u64>,
	budget: usize,
	stats: Arc<crate::thumb_cache::CacheStats>,
	device_keys: std::collections::HashSet<u64>,
	sharp: Arc<Mutex<HashMap<u64, u32>>>,
	folder_empty: HashMap<u64, Option<bool>>,
	_task: Task<()>,
	_settings_sub: Subscription,
}

pub static DEVICE_THUMB_REQUESTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn device_thumb_key(Parsing: &str, Size: u64, ModifiedMs: i64, Px: u32) -> u64 {
	key_of(&[&"device-thumb", &Parsing, &Size, &ModifiedMs, &Px])
}

fn cost(Bytes: usize) -> usize {
	fw_core::thumbcache::charge(Bytes)
}
pub const ICON_PX: u32 = 32;

static UI_SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

pub fn set_ui_scale(Scale: f32) {

	let V = ((Scale.clamp(0.5, 5.0)) * 100.0).round() as u32;
	UI_SCALE.store(V, std::sync::atomic::Ordering::Relaxed);

}

pub fn ui_px(Px: u32) -> u32 {

	let S = UI_SCALE.load(std::sync::atomic::Ordering::Relaxed);
	((Px * S + 99) / 100).max(Px)

}

pub fn row_icon_px() -> u32 {
	ui_px(16)
}

fn forget_pending(ThumbUse: &mut HashMap<u64, (u64, usize)>, ThumbCost: &mut usize, Key: u64) {
	if let Some((_, Bytes)) = ThumbUse.remove(&Key) {
		*ThumbCost -= cost(Bytes).min(*ThumbCost);
	}
}

const FOLDER_PREVIEW_MIN: u32 = ICON_PX;

pub(crate) fn picture_generation(Dir: &Path, Name: &str) -> u32 {

	#[cfg(windows)]
	{ fw_win::thumbs::picture_generation(Dir, Name) }
	#[cfg(not(windows))]
	{ let _ = Name; fw_win::thumbs::refresh_generation(Dir) }

}

fn file_picture_key(Pane: bool, Dir: &Path, Name: &str, Timestamps: &impl Hash, FileSize: u64, Size: impl Hash) -> u64 {

	let Generation = if fw_win::thumbs::has_own_picture(Name) { FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed) } else { 0 };
	let DirGen = picture_generation(Dir, Name);
	key_of(&[&(if Pane { "pane" } else { "thumb" }), &Dir, &Name, Timestamps, &FileSize, &Size, &Generation, &DirGen])

}

fn shell_state_key(Parsing: &str, Px: u32, State: u8, Fit: Option<u32>) -> u64 {
	key_of(&[&"shell-state", &Parsing, &Px, &State, &Fit])
}

static FOLDER_ICON_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

static SHARED_ICONS: Mutex<Option<HashMap<u64, Arc<RenderImage>>>> = Mutex::new(None);

fn shared_icon(Key: u64) -> Option<Arc<RenderImage>> {
	SHARED_ICONS.lock().ok()?.as_ref()?.get(&Key).cloned()
}

fn share_icon(Key: u64, Img: &Arc<RenderImage>) {
	if let Ok(mut G) = SHARED_ICONS.lock() {
		let Map = G.get_or_insert_with(HashMap::new);
		if Map.len() >= 4096usize {
			Map.clear();
		}
		Map.insert(Key, Img.clone());
	}
}

fn forget_shared_icons() {

	if let Ok(mut G) = SHARED_ICONS.lock() {
		*G = None;
	}
	if let Ok(mut G) = SHARED_THUMBS.lock() {
		*G = None;
	}

}

struct SharedThumbs {
	map: HashMap<u64, (Arc<RenderImage>, usize)>,
	order: std::collections::VecDeque<u64>,
	bytes: usize,
}
static SHARED_THUMBS: Mutex<Option<SharedThumbs>> = Mutex::new(None);
const SHARED_THUMBS_BYTES: usize = 48 << 20;

fn shared_thumb(Key: u64) -> Option<(Arc<RenderImage>, usize)> {
	SHARED_THUMBS.lock().ok()?.as_ref()?.map.get(&Key).cloned()
}

fn share_thumb(Key: u64, Img: &Arc<RenderImage>, Bytes: usize) {

	if Bytes > SHARED_THUMBS_BYTES / 8 {
		return;
	}
	let Ok(mut G) = SHARED_THUMBS.lock() else { return };
	let t = G.get_or_insert_with(|| SharedThumbs { map: HashMap::new(), order: std::collections::VecDeque::new(), bytes: 0 });
	if let Some((_, Old)) = t.map.insert(Key, (Img.clone(), Bytes)) {
		t.bytes -= Old.min(t.bytes);
		t.order.retain(|K| *K != Key);
	}
	t.order.push_back(Key);
	t.bytes += Bytes;
	while t.bytes > SHARED_THUMBS_BYTES {
		let Some(K) = t.order.pop_front() else { break };
		if let Some((_, B)) = t.map.remove(&K) {
			t.bytes -= B.min(t.bytes);
		}
	}

}

type FolderCheckKey = (PathBuf, i64, u32, u32);
static FOLDER_CHECK_DONE: OnceLock<Mutex<HashMap<FolderCheckKey, bool>>> = OnceLock::new();
static FOLDER_CHECK_BUSY: OnceLock<Mutex<HashSet<FolderCheckKey>>> = OnceLock::new();

static NAMES_ICON_DONE: OnceLock<Mutex<HashMap<(PathBuf, u32), bool>>> = OnceLock::new();
static NAMES_ICON_BUSY: OnceLock<Mutex<HashSet<(PathBuf, u32)>>> = OnceLock::new();
static CUSTOM_ICON_DONE: OnceLock<Mutex<HashMap<(PathBuf, u32), bool>>> = OnceLock::new();
static CUSTOM_ICON_BUSY: OnceLock<Mutex<HashSet<(PathBuf, u32)>>> = OnceLock::new();
type TsCheckKey = (PathBuf, i64, u64);
static TS_CHECK_DONE: OnceLock<Mutex<HashMap<TsCheckKey, bool>>> = OnceLock::new();
static TS_CHECK_BUSY: OnceLock<Mutex<HashSet<TsCheckKey>>> = OnceLock::new();

fn remember_folder_check(Key: FolderCheckKey, Found: bool) {

	let Map = FOLDER_CHECK_DONE.get_or_init(|| Mutex::new(HashMap::new()));
	let mut Map = Map.lock().unwrap();
	if Map.len() >= 4096usize {
		Map.clear();
	}
	Map.insert(Key, Found);

}

fn mark_folder_check_busy(Key: &FolderCheckKey) -> bool {

	let Map = FOLDER_CHECK_BUSY.get_or_init(|| Mutex::new(HashSet::new()));
	let mut Map = Map.lock().unwrap();
	if Map.len() >= 4096usize {
		Map.clear();
	}
	Map.insert(Key.clone())

}

pub fn refresh_folder_icons() {
	FOLDER_ICON_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

static ICON_GIVEN: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();

pub fn folder_icon_changed(folder: &Path) {

	ICON_GIVEN.get_or_init(|| Mutex::new(HashSet::new())).lock().unwrap().insert(folder.to_path_buf());
	refresh_folder_icons();

}

pub fn folder_icon_given(folder: &Path) -> bool {
	ICON_GIVEN.get().is_some_and(|S| S.lock().unwrap().contains(folder))
}

fn key_of(Parts: &[&dyn HashPart]) -> u64 {

	let mut H = std::collections::hash_map::DefaultHasher::new();
	for P in Parts {
		P.hash_part(&mut H);
	}
	H.finish()

}

trait HashPart {
	fn hash_part(&self, H: &mut std::collections::hash_map::DefaultHasher);
}
impl<T: Hash> HashPart for T {
	fn hash_part(&self, H: &mut std::collections::hash_map::DefaultHasher) {
		self.hash(H)
	}
}

fn render_pixels(Width: u32, Height: u32, Data: Vec<u8>) -> Option<Arc<RenderImage>> {

	let Buf = image::RgbaImage::from_raw(Width, Height, Data)?;
	Some(Arc::new(RenderImage::new(vec![image::Frame::new(Buf)])))

}

pub(crate) fn to_render_image(B: &Bgra) -> Option<Arc<RenderImage>> {
	render_pixels(B.width, B.height, B.data.clone())
}

fn with_sharp_pixels(B: Arc<Bgra>, BoxPx: u32) -> Arc<Bgra> {

	let Longest = B.width.max(B.height);
	if Longest == 0 || Longest > 128u32 || Longest >= BoxPx || B.data.len() != (B.width * B.height * 4) as usize {
		return B;
	}
	let Times = BoxPx.div_ceil(Longest) as usize;
	let mut Data = Vec::with_capacity(B.data.len() * Times * Times);
	for Row in B.data.chunks_exact(B.width as usize * 4) {
		let Wide: Vec<u8> = Row.chunks_exact(4).flat_map(|Px| std::iter::repeat_n(Px, Times).flatten().copied()).collect();
		for _ in 0..Times {
			Data.extend_from_slice(&Wide);
		}
	}
	Arc::new(Bgra { width: B.width * Times as u32, height: B.height * Times as u32, data: Data })

}

fn into_render_image(B: Arc<Bgra>) -> Option<Arc<RenderImage>> {

	let B = Arc::unwrap_or_clone(B);
	render_pixels(B.width, B.height, B.data)

}

impl ImageCache {
	pub fn new(Cx: &mut Context<Self>) -> Self {
		Self::make(false, Cx)
	}

	pub fn new_foreground(Cx: &mut Context<Self>) -> Self {
		Self::make(true, Cx)
	}

	fn make(Foreground: bool, Cx: &mut Context<Self>) -> Self {

		let (Tx, mut Rx) = mpsc::unbounded::<Response>();
		let Workers = std::thread::available_parallelism().map(|N| (N.get() / 4).clamp(2, 4)).unwrap_or(2);
		crate::video_thumb::register();
		let Sharp: Arc<Mutex<HashMap<u64, u32>>> = Arc::default();
		let Boxes = Sharp.clone();
		let Pool = ThumbPool::with_priority(Workers, Foreground, move |mut R| {
			if let Some(BoxPx) = Boxes.lock().ok().and_then(|mut B| B.remove(&R.key)) {
				R.image = R.image.map(|B| with_sharp_pixels(B, BoxPx));
			}
			let _ = Tx.unbounded_send(R);
		});
		let Task = Cx.spawn(async move |This, Cx| {
			while let Some(First) = Rx.next().await {
				let mut Batch = vec![First];
				while let Ok(R) = Rx.try_recv() {
					Batch.push(R);
				}
				let IsOk = This
					.update(Cx, |c, Cx| {
						for R in Batch {
							crate::preview_trace::pool_answer(R.urgent, R.dropped, R.image.is_some(), R.waited, R.took);
							if R.dropped {
								c.map.remove(&R.key);
								forget_pending(&mut c.thumb_use, &mut c.thumb_cost, R.key);
								continue;
							}
							if !matches!(c.map.get(&R.key), Some(Slot::Pending)) {
								continue;
							}
							let Bytes = R.image.as_ref().map_or(0, |B| B.data.len());
							let slot = match R.image.and_then(into_render_image) {
								Some(Img) => {
									if let Some(U) = c.thumb_use.get_mut(&R.key) {
										c.thumb_cost = c.thumb_cost - cost(U.1) + cost(Bytes);
										U.1 = Bytes;
										c.thumb_ready += 1;
										share_thumb(R.key, &Img, Bytes);
									} else {
										share_icon(R.key, &Img);
									}
									Slot::Ready(Img)
								}
								None if retries(R.urgent, c.thumb_use.contains_key(&R.key), &mut c.retried, R.key) => {
									if !R.urgent {
										Cx.spawn(async move |This, Cx| {
											Cx.background_executor().timer(FAILED_RETRY_AFTER).await;
											let _ = This.update(Cx, |_, Cx| Cx.notify());
										})
										.detach();
									}
									Slot::FailedAt(std::time::Instant::now())
								}
								None => Slot::Failed,
							};
							c.map.insert(R.key, slot);
						}
						c.evict_over_budget();
						c.release_evicted(Cx);
						Cx.notify();
					})
					.is_ok();
				if !IsOk {
					break;
				}
			}
		});
		let Stats = Arc::new(crate::thumb_cache::CacheStats::default());
		let Weak = Cx.weak_entity();
		crate::thumb_cache::register(Weak, Stats.clone(), Cx);
		let Sub = Cx.observe_global::<crate::settings::Settings>(|This, Cx| {
			let Budget = crate::thumb_cache::budget(Cx);
			if Budget != This.budget {
				This.budget = Budget;
				This.evict_over_budget();
				This.release_evicted(Cx);
				Cx.notify();
			}
		});
		Self {
			pool: Pool,
			map: HashMap::new(),
			thumb_use: HashMap::new(),
			thumb_cost: 0,
			thumb_ready: 0,
			tick: 0,
			evicted: Vec::new(),
			retried: HashSet::new(),
			budget: crate::thumb_cache::budget(Cx),
			stats: Stats,
			device_keys: std::collections::HashSet::new(),
			sharp: Sharp,
			folder_empty: HashMap::new(),
			_task: Task,
			_settings_sub: Sub,
		}

	}

	fn publish(&self) {
		self.stats.set(self.thumb_cost, self.thumb_ready);
	}

	pub fn clear_all(&mut self, Cx: &mut Context<Self>) -> (usize, usize) {

		forget_shared_icons();
		let mut Images = 0usize;
		let mut DroppedKeys = Vec::new();
		let Evicted = &mut self.evicted;
		self.map.retain(|K, slot| match slot {
			Slot::Pending => true,
			Slot::Ready(Img) => {
				Images += 1;
				Evicted.push(Img.clone());
				DroppedKeys.push(*K);
				false
			}
			Slot::Failed | Slot::FailedAt(_) => {
				DroppedKeys.push(*K);
				false
			}
		});
		self.retried.clear();
		self.folder_empty.clear();
		let mut Bytes = 0usize;
		for K in DroppedKeys {
			if let Some((_, B)) = self.thumb_use.remove(&K) {
				Bytes += B;
				self.thumb_cost -= cost(B).min(self.thumb_cost);
			}
		}
		self.thumb_ready = 0;
		self.publish();
		self.release_evicted(Cx);
		Cx.notify();
		(Images, Bytes)

	}

	fn lookup(&mut self, Key: u64, Make: impl FnOnce() -> Request, IsThumb: bool) -> Option<Arc<RenderImage>> {

		if IsThumb {
			self.tick += 1;
			let Tick = self.tick;
			match self.thumb_use.get_mut(&Key) {
				Some(U) => U.0 = Tick,
				None => {
					self.thumb_use.insert(Key, (Tick, 0));
					self.thumb_cost += cost(0);
				}
			}
		}
		if matches!(self.map.get(&Key), Some(Slot::FailedAt(at)) if failed_retry_due(*at, std::time::Instant::now())) {
			self.map.remove(&Key);
		}
		match self.map.get(&Key) {
			Some(Slot::Ready(Img)) => Some(Img.clone()),
			Some(Slot::Pending) | Some(Slot::Failed) | Some(Slot::FailedAt(_)) => None,
			None if !IsThumb && let Some(Img) = shared_icon(Key) => {
				self.map.insert(Key, Slot::Ready(Img.clone()));
				Some(Img)
			}
			None if IsThumb && let Some((Img, Bytes)) = shared_thumb(Key) => {
				if let Some(U) = self.thumb_use.get_mut(&Key) {
					self.thumb_cost = self.thumb_cost - cost(U.1) + cost(Bytes);
					U.1 = Bytes;
				}
				self.thumb_ready += 1;
				self.map.insert(Key, Slot::Ready(Img.clone()));
				Some(Img)
			}
			None => {
				self.map.insert(Key, Slot::Pending);
				self.pool.request(Make());
				None
			}
		}

	}

	fn evict_over_budget(&mut self) {

		if self.thumb_cost > self.budget {
			let Items: Vec<(u64, u64, usize)> = self.thumb_use.iter().map(|(K, (t, B))| (*K, *t, *B)).collect();
			for Key in fw_core::thumbcache::eviction_victims(&Items, self.thumb_cost, self.budget) {
				if let Some((_, Bytes)) = self.thumb_use.remove(&Key) {
					self.thumb_cost -= cost(Bytes).min(self.thumb_cost);
				}
				if let Some(Slot::Ready(Img)) = self.map.remove(&Key) {
					self.evicted.push(Img);
					self.thumb_ready = self.thumb_ready.saturating_sub(1);
				}
			}
		}
		self.publish();

	}

	fn release_evicted(&mut self, Cx: &mut Context<Self>) {

		if self.evicted.is_empty() {
			return;
		}
		let Imgs = std::mem::take(&mut self.evicted);
		Cx.defer(move |Cx| {
			for Img in Imgs {
				Cx.drop_image(Img, None);
			}
		});

	}

	pub fn icon(&mut self, Dir: &Path, E: &Entry, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
		self.icon_sized(Dir, E, row_icon_px(), Cx)
	}

	pub fn row_picture(&mut self, Dir: &Path, E: &Entry, Side: u32, Previews: bool, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		if Previews
			&& E.is_dir()
			&& let Some(P) = {
				let Px = ICON_PX.max(ui_px(Side));
				self.thumbnail_fit(Dir, E, Px, Px, Cx)
			}
		{
			return Some(P);
		}
		self.icon_sized(Dir, E, ui_px(Side), Cx)

	}

	pub fn icon_sized(&mut self, Dir: &Path, E: &Entry, Size: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		if let Some(F) = self.theme_icon_for(Dir, E, crate::icons::icon_ext(E), shell_own_picture(E), Cx) {
			return self.theme_icon(F, Size, Cx);
		}
		match self.themed_picture_async(Dir, E, false, Size, Cx) {
			PackPicture::Ready(Icon) => return Some(Icon),
			PackPicture::Pending => return None,
			PackPicture::Native => {}
		}
		self.native_icon(Dir, E, Size, Cx)

	}

	pub fn found_folder_icon(&mut self, Dir: &Path, E: &Entry, Size: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let path = Dir.join(&*E.name);
		if fw_win::sftp::is_sftp(Dir) || fw_win::ftp::is_remote(Dir) {
			return self.icon_sized(Dir, E, Size, Cx);
		}
		if let Some(F) = crate::themes::icon_file(true, crate::icons::icon_ext(E), false) {
			return self.theme_icon(F, Size, Cx);
		}
		match self.themed_picture_async(Dir, E, false, Size, Cx) {
			PackPicture::Ready(Icon) => return Some(Icon),
			PackPicture::Pending => return None,
			PackPicture::Native => {}
		}
		let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
		let Key = key_of(&[&"found-folder", &path, &Size, &Generation]);
		let R = self.lookup(Key, || Request::new(Key, path, Size, Kind::Icon), true);
		self.evict_over_budget();
		self.release_evicted(Cx);
		R

	}

	fn native_icon(&mut self, Dir: &Path, E: &Entry, Size: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let Ext = crate::icons::icon_ext(E);
		if let Some(F) = self.theme_icon_for(Dir, E, Ext, shell_own_picture(E), Cx) {
			return self.theme_icon(F, Size, Cx);
		}
		let Remote = fw_win::sftp::is_sftp(Dir);
		let Printer = !E.is_dir() && fw_win::network::server_root(Dir).is_some();
		let Unique = (shell_own_picture(E) || Printer) && !Remote;
		let Key = if Unique && E.is_dir() {
			let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
			key_of(&[&"dirpath", &Dir, &&*E.name, &E.modified_ms, &E.attrs, &Size, &Generation])
		} else if E.is_dir() {
			key_of(&[&"dir", &Size])
		} else if Unique {
			let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
			key_of(&[&"path", &Dir, &&*E.name, &E.modified_ms, &Size, &Generation])
		} else {
			key_of(&[&"ext", &Ext, &Size])
		};
		let path = picture_path(Dir, E, Remote, Unique);
		let R = self.lookup(Key, || Request::new(Key, path, Size, Kind::Icon), Unique);
		self.evict_over_budget();
		self.release_evicted(Cx);
		R

	}

	pub fn pack_picture(
		&mut self,
		Key: u64,
		Work: impl FnOnce() -> PackPicture + Send + 'static,
		Cx: &mut Context<Self>,
	) -> PackPicture {

		match self.map.get(&Key) {
			Some(Slot::Ready(Im)) => return PackPicture::Ready(Im.clone()),
			Some(Slot::Pending) => return PackPicture::Pending,
			Some(Slot::Failed) | Some(Slot::FailedAt(_)) => return PackPicture::Native,
			None => {}
		}
		self.map.insert(Key, Slot::Pending);
		let Task = Cx.background_spawn(async move { Work() });
		Cx.spawn(async move |This, Cx| {
			let Outcome = Task.await;
			let _ = This.update(Cx, |c, Cx| {
				c.map.insert(
					Key,
					match Outcome {
						PackPicture::Ready(Im) => Slot::Ready(Im),
						PackPicture::Native | PackPicture::Pending => Slot::Failed,
					},
				);
				Cx.notify();
			});
		})
		.detach();
		PackPicture::Pending

	}

	fn cached_folder_flag(
		&self,
		DoneCell: &'static OnceLock<Mutex<HashMap<(PathBuf, u32), bool>>>,
		BusyCell: &'static OnceLock<Mutex<HashSet<(PathBuf, u32)>>>,
		path: &Path,
		Cx: &mut Context<Self>,
		Check: impl FnOnce(&Path) -> bool + Send + 'static,
	) -> bool {

		let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
		let Key = (path.to_path_buf(), Generation);
		let Done = DoneCell.get_or_init(|| Mutex::new(HashMap::new()));
		if let Some(Found) = Done.lock().unwrap().get(&Key) {
			return *Found;
		}
		let Busy = BusyCell.get_or_init(|| Mutex::new(HashSet::new()));
		if Busy.lock().unwrap().insert(Key.clone()) {
			let folder = Key.0.clone();
			let Task = Cx.background_spawn(async move { Check(&folder) });
			Cx.spawn(async move |This, Cx| {
				let Found = Task.await;
				let _ = This.update(Cx, |_, Cx| {
					let mut Done = DoneCell.get_or_init(|| Mutex::new(HashMap::new())).lock().unwrap();
					if Done.len() >= 4096usize {
						Done.clear();
					}
					Done.insert(Key.clone(), Found);
					drop(Done);
					BusyCell.get_or_init(|| Mutex::new(HashSet::new())).lock().unwrap().remove(&Key);
					Cx.notify();
				});
			})
			.detach();
		}
		false

	}

	pub fn entry_category(&mut self, Dir: &Path, E: &Entry, Cx: &mut Context<Self>) -> crate::icons::Category {

		let Cat = crate::icons::category(E);
		if E.is_dir() || E.is_cloud_placeholder() || !E.ext.eq_ignore_ascii_case("ts") {
			return Cat;
		}
		let path = Dir.join(&*E.name);
		let Key: TsCheckKey = (path.clone(), E.modified_ms, E.size);
		let Done = TS_CHECK_DONE.get_or_init(|| Mutex::new(HashMap::new()));
		if let Some(&IsVideo) = Done.lock().unwrap().get(&Key) {
			return if IsVideo { crate::icons::Category::Video } else { crate::icons::Category::Code };
		}
		let Busy = TS_CHECK_BUSY.get_or_init(|| Mutex::new(HashSet::new()));
		let Insert = {
			let mut B = Busy.lock().unwrap();
			if B.len() >= 4096usize {
				B.clear();
			}
			B.insert(Key.clone())
		};
		if Insert {
			let CheckPath = path;
			let Task = Cx.background_spawn(async move { crate::video_thumb::is_video_file(&CheckPath) });
			let BusyKey = Key.clone();
			Cx.spawn(async move |This, Cx| {
				let IsVideo = Task.await;
				let _ = This.update(Cx, |_, Cx| {
					let Done = TS_CHECK_DONE.get_or_init(|| Mutex::new(HashMap::new()));
					let mut Map = Done.lock().unwrap();
					if Map.len() >= 4096usize {
						Map.clear();
					}
					Map.insert(Key, IsVideo);
					TS_CHECK_BUSY.get_or_init(|| Mutex::new(HashSet::new())).lock().unwrap().remove(&BusyKey);
					Cx.notify();
				});
			})
			.detach();
		}
		Cat

	}

	pub fn folder_names_icon(&mut self, path: &Path, Cx: &mut Context<Self>) -> bool {
		self.cached_folder_flag(&NAMES_ICON_DONE, &NAMES_ICON_BUSY, path, Cx, |folder| {
			fw_win::folder_custom::folder_icon_info(folder).is_some()
		})
	}

	pub fn custom_folder_icon_ui(&mut self, path: &Path, Px: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		if path.parent().is_none() {
			return None;
		}
		self.cached_folder_flag(&CUSTOM_ICON_DONE, &CUSTOM_ICON_BUSY, path, Cx, folder_has_custom_icon_on_disk)
			.then(|| self.shell_icon_ui(&path.to_string_lossy(), Px, Cx))
			.flatten()

	}

	fn folder_check_async(&mut self, path: PathBuf, ModifiedMs: i64, Attrs: u32, Cx: &mut Context<Self>) -> bool {

		if !folder_has_own_icon(Attrs) {
			return false;
		}
		let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
		let Key: FolderCheckKey = (path.clone(), ModifiedMs, Attrs, Generation);
		let Done = FOLDER_CHECK_DONE.get_or_init(|| Mutex::new(HashMap::new()));
		if let Some(Found) = Done.lock().unwrap().get(&Key) {
			return *Found;
		}
		if mark_folder_check_busy(&Key) {
			let Task = Cx.background_spawn(async move { folder_path_keeps_shell_icon(&path, ModifiedMs, Attrs) });
			let BusyKey = Key.clone();
			Cx.spawn(async move |This, Cx| {
				let Found = Task.await;
				let _ = This.update(Cx, |_, Cx| {
					remember_folder_check(Key, Found);
					FOLDER_CHECK_BUSY.get_or_init(|| Mutex::new(HashSet::new())).lock().unwrap().remove(&BusyKey);
					Cx.notify();
				});
			})
			.detach();
		}
		false

	}

	pub fn pack_picture_for_names(&mut self, Pack: &str, Names: &[&'static str], Px: u32, Cx: &mut Context<Self>) -> PackPicture {

		if Names.is_empty() {
			return PackPicture::Native;
		}
		let Dark = crate::settings::effective_dark();
		let Joined = Names.join("\0");
		let Key = key_of(&[&"pack", &Pack, &Dark, &Joined, &Px]);
		let Pack = Pack.to_string();
		let Names: Vec<String> = Names.iter().map(|N| (*N).to_string()).collect();
		self.pack_picture(Key, move || {
			let Names: Vec<&str> = Names.iter().map(String::as_str).collect();
			match crate::icon_theme::image_for_names(&Pack, &Names, Px) {
				Some(Icon) => PackPicture::Ready(Icon),
				None => PackPicture::Native,
			}
		}, Cx)

	}

	fn themed_picture_async(&mut self, Dir: &Path, E: &Entry, SkipThumbnailKinds: bool, Px: u32, Cx: &mut Context<Self>) -> PackPicture {

		let Pack = crate::settings::icon_theme_pack();
		if !matches!(crate::settings::icon_theme(), crate::settings::IconThemePref::Freedesktop) || Pack.is_empty() {
			return PackPicture::Native;
		}
		if SkipThumbnailKinds && (crate::icons::has_sure_thumbnail(E) || crate::icons::has_cloud_thumbnail(E)) {
			return PackPicture::Native;
		}
		let path = Dir.join(&*E.name);
		let KeepsShell = if E.is_dir() {
			self.folder_check_async(path.clone(), E.modified_ms, E.attrs, Cx)
		} else {
			has_unique_icon(&E.ext)
		};
		if KeepsShell {
			return PackPicture::Native;
		}
		let Names: Vec<&'static str> = if E.is_dir() {
			let mut Names = crate::icon_theme::special_folder_names(&path).to_vec();
			Names.extend_from_slice(crate::icon_theme::FOLDER_NAMES);
			Names
		} else {
			crate::icon_theme::image_names(crate::icons::category(E), &E.ext)
		};
		self.pack_picture_for_names(&Pack, &Names, Px, Cx)

	}

	pub fn themed_or_native_picture(
		&mut self,
		Dir: &Path,
		E: &Entry,
		Names: &[&'static str],
		Px: u32,
		LucideFallback: bool,
		Cx: &mut Context<Self>,
	) -> PackPicture {

		let Pack = crate::settings::icon_theme_pack();
		let Freedesktop = matches!(crate::settings::icon_theme(), crate::settings::IconThemePref::Freedesktop);
		if LucideFallback && !Freedesktop {
			return PackPicture::Native;
		}
		if Names.is_empty() || !Freedesktop || Pack.is_empty() {
			return self.native_icon(Dir, E, Px, Cx).map_or(PackPicture::Native, PackPicture::Ready);
		}
		let path = Dir.join(&*E.name);
		let KeepsShell = if E.is_dir() {
			self.folder_check_async(path, E.modified_ms, E.attrs, Cx)
		} else {
			has_unique_icon(&E.ext)
		};
		if KeepsShell {
			return self.native_icon(Dir, E, Px, Cx).map_or(PackPicture::Native, PackPicture::Ready);
		}
		match self.pack_picture_for_names(&Pack, Names, Px, Cx) {
			PackPicture::Native if LucideFallback => PackPicture::Native,
			PackPicture::Native => self.native_icon(Dir, E, Px, Cx).map_or(PackPicture::Native, PackPicture::Ready),
			Other => Other,
		}

	}

	fn theme_icon_for(&mut self, Dir: &Path, E: &Entry, Ext: &str, OwnPicture: bool, Cx: &mut Context<Self>) -> Option<PathBuf> {

		if !E.is_dir() {
			return crate::themes::icon_file(false, Ext, OwnPicture);
		}
		let mut empty = false;
		if Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.theme_empty_folder_icon)
			&& crate::themes::has_empty_folder_icon()
			&& can_probe_folder_empty(Dir, E)
		{
			let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
			let ProbeKey = key_of(&[&"empty_dir", &Dir, &&*E.name, &E.modified_ms, &Generation]);
			match self.folder_empty.get(&ProbeKey) {
				Some(Some(IsEmpty)) => empty = *IsEmpty,
				Some(None) => {}
				None => {
					if self.folder_empty.len() >= 4096usize {
						self.folder_empty.clear();
					}
					self.folder_empty.insert(ProbeKey, None);
					let path = Dir.join(&*E.name);
					let Work = Cx.background_spawn(async move { is_dir_empty(&path) });
					Cx.spawn(async move |This, Cx| {
						let empty = Work.await;
						let _ = This.update(Cx, |c, Cx| {
							c.folder_empty.insert(ProbeKey, Some(empty));
							if empty {
								Cx.notify();
							}
						});
					})
					.detach();
				}
			}
		}
		crate::themes::folder_icon_file(empty)

	}

	fn theme_icon(&mut self, File: std::path::PathBuf, Px: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let Key = key_of(&[&"theme", &File, &Px]);
		match self.map.get(&Key) {
			Some(Slot::Ready(Im)) => return Some(Im.clone()),
			Some(_) => return None,
			None => {}
		}
		self.map.insert(Key, Slot::Pending);
		let Work = Cx.background_spawn(async move {
			match fw_win::look::decode::decode_full(&File, Px) {
				Ok(D) => D.frames.into_iter().next().map(|(B, _)| B),
				Err(E) => {
					log::warn!("theme icon {File:?}: {E:#}");
					None
				}
			}
		});
		Cx.spawn(async move |This, Cx| {
			let B = Work.await;
			let _ = This.update(Cx, |c, Cx| {
				c.map.insert(Key, B.as_ref().and_then(to_render_image).map_or(Slot::Failed, Slot::Ready));
				Cx.notify();
			});
		})
		.detach();
		None

	}

	pub fn overlay(&mut self, Index: i32, Px: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let Key = key_of(&[&"overlay", &Index, &Px]);
		match self.map.get(&Key) {
			Some(Slot::Ready(Im)) => return Some(Im.clone()),
			Some(_) => return None,
			None => {}
		}
		self.map.insert(Key, Slot::Pending);
		let Work = Cx.background_spawn(async move { fw_win::overlays::picture(Index, Px) });
		Cx.spawn(async move |This, Cx| {
			let B = Work.await;
			let _ = This.update(Cx, |c, Cx| {
				c.map.insert(Key, B.as_ref().and_then(to_render_image).map_or(Slot::Failed, Slot::Ready));
				Cx.notify();
			});
		})
		.detach();
		None

	}

	pub fn sync_mark(&mut self, Mark: &fw_core::syncstate::SyncMark, Px: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let (path, Index) = Mark.icon.clone()?;
		let Key = key_of(&[&"sync-mark", &path, &Index, &Px]);
		match self.map.get(&Key) {
			Some(Slot::Ready(Im)) => return Some(Im.clone()),
			Some(_) => return None,
			None => {}
		}
		self.map.insert(Key, Slot::Pending);
		let Work = Cx.background_spawn(async move { fw_win::pkgverbs::load_icon(&fw_win::pkgverbs::IconSpec { path, index: Some(Index) }, Px) });
		Cx.spawn(async move |This, Cx| {
			let B = Work.await;
			let _ = This.update(Cx, |c, Cx| {
				c.map.insert(Key, B.as_ref().and_then(to_render_image).map_or(Slot::Failed, Slot::Ready));
				Cx.notify();
			});
		})
		.detach();
		None

	}

	pub fn shell_icon(&mut self, Parsing: &str, Px: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
		let PlainFolder = Cx.try_global::<crate::settings::Settings>().is_some_and(|S| S.hide_folder_thumbnails);
		let Key = key_of(&[&"shell", &Parsing, &Px, &Generation, &PlainFolder]);
		let path = std::path::PathBuf::from(Parsing);
		let mut R = self.lookup(
			Key,
			|| {
				let mut Req = Request::new(Key, path, Px, Kind::Thumbnail);
				Req.plain_folder = PlainFolder;
				Req
			},
			true,
		);
		if R.is_none() && Generation > 0 {
			let Before = key_of(&[&"shell", &Parsing, &Px, &(Generation - 1), &PlainFolder]);
			if let Some(Slot::Ready(Img)) = self.map.get(&Before) {
				R = Some(Img.clone());
			}
		}
		self.evict_over_budget();
		self.release_evicted(Cx);
		R

	}

	pub fn shell_icon_ui(&mut self, Parsing: &str, Px: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
		self.shell_icon(Parsing, ui_px(Px), Cx)
	}

	pub fn shell_icon_state_ui(&mut self, Parsing: &str, Px: u32, State: u8, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
		self.shell_icon_state(Parsing, ui_px(Px), State, None, Cx)
	}

	pub fn device_thumb(&mut self, Parsing: &str, Size: u64, ModifiedMs: i64, Px: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let Key = device_thumb_key(Parsing, Size, ModifiedMs, Px);
		self.device_keys.insert(Key);
		let Asked = !self.map.contains_key(&Key);
		let path = std::path::PathBuf::from(Parsing);
		let R = self.lookup(Key, || Request::new(Key, path, Px, Kind::Thumbnail), true);
		if Asked && matches!(self.map.get(&Key), Some(Slot::Pending)) {
			let N = DEVICE_THUMB_REQUESTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
			log::debug!("device thumb: asked the shell for {Parsing} at {Px} px ({N} so far)");
		}
		self.evict_over_budget();
		self.release_evicted(Cx);
		R

	}

	pub fn retry_failed_device_thumbs(&mut self) -> usize {

		let Before = self.map.len();
		let Keys = &self.device_keys;
		self.map.retain(|K, S| !(Keys.contains(K) && matches!(S, Slot::Failed | Slot::FailedAt(_))));
		Before - self.map.len()

	}

	pub fn shell_icon_state(&mut self, Parsing: &str, Px: u32, State: u8, Fit: Option<u32>, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let Key = shell_state_key(Parsing, Px, State, Fit);
		let R = self.lookup(Key, || {
			let mut Req = Request::new(Key, PathBuf::from(Parsing), Px, Kind::Thumbnail);
			Req.fit = Fit;
			Req
		}, true);
		self.evict_over_budget();
		self.release_evicted(Cx);
		R

	}

	pub fn tab_icon(&mut self, path: PathBuf, Px: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let Px = ui_px(Px);
		let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
		let Key = key_of(&[&"tab-icon", &path, &Px, &Generation]);
		let R = self.lookup(Key, || Request::new(Key, path, Px, Kind::Icon), true);
		self.evict_over_budget();
		self.release_evicted(Cx);
		R

	}

	pub fn path_icon(&mut self, path: PathBuf, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let Px = row_icon_px();
		let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
		let Key = key_of(&[&"path-icon", &path, &Px, &Generation]);
		let R = self.lookup(Key, || Request::new(Key, path, Px, Kind::Icon), true);
		self.evict_over_budget();
		self.release_evicted(Cx);
		R

	}

	pub fn thumbnail(&mut self, Dir: &Path, E: &Entry, Size: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
		self.thumbnail_as(Dir, E, Size, false, None, Cx)
	}

	pub fn thumbnail_fit(&mut self, Dir: &Path, E: &Entry, Size: u32, BoxPx: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
		self.thumbnail_as(Dir, E, Size, false, Some(BoxPx), Cx)
	}

	pub fn pane_picture(&mut self, Dir: &Path, E: &Entry, Size: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
		self.thumbnail_as(Dir, E, Size, true, None, Cx)
	}

	fn thumbnail_as(&mut self, Dir: &Path, E: &Entry, Size: u32, Urgent: bool, Fit: Option<u32>, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let Sharp = Fit.filter(|_| Cx.global::<crate::settings::Settings>().thumb_sharp_pixels && !E.is_dir() && crate::icons::category(E) == crate::icons::Category::Image);
		let KeySize = (Size, Fit, Sharp.is_some());
		#[cfg(windows)]
		if crate::icons::has_cached_thumbnail(E) && !fw_win::ftp::is_remote(Dir) {
			let path = Dir.join(&*E.name);
			let Key = key_of(&[&"cached-thumb", &path, &E.modified_ms, &KeySize]);
			let Found = self.lookup(Key, || {
				let mut Req = Request::new(Key, path, Size, Kind::CachedThumbnail);
				Req.fit = Fit;
				Req.urgent = Urgent;
				Req
			}, true);
			self.evict_over_budget();
			self.release_evicted(Cx);
			if Found.is_some() {
				return Found;
			}
		}
		if crate::icons::may_have_thumbnail(E) && !fw_win::ftp::is_remote(Dir) {
			let Key = file_picture_key(Urgent, Dir, &E.name, &(E.modified_ms, E.created_ms), E.size, KeySize);
			let path = Dir.join(&*E.name);
			let Own = self.lookup(
				Key,
				|| {
					let mut Req = Request::new(Key, path, Size, Kind::ThumbnailOnly);
					Req.urgent = Urgent;
					Req.fit = Fit;
					Req
				},
				true,
			);
			if Own.is_some() || Urgent {
				self.evict_over_budget();
				self.release_evicted(Cx);
				return Own;
			}
		}
		let Cloud = crate::icons::has_cloud_thumbnail(E) && !fw_win::ftp::is_remote(Dir);
		let SureThumb = crate::icons::has_sure_thumbnail(E)
			|| Cloud
			|| (!E.is_dir() && !E.is_cloud_placeholder() && self.entry_category(Dir, E, Cx) == crate::icons::Category::Video);
		let Ext = crate::icons::icon_ext(E);
		if !SureThumb
			&& let Some(F) = self.theme_icon_for(Dir, E, Ext, shell_own_picture(E), Cx)
		{
			return self.theme_icon(F, Size, Cx);
		}
		match self.themed_picture_async(Dir, E, true, Size, Cx) {
			PackPicture::Ready(Icon) => return Some(Icon),
			PackPicture::Pending => return None,
			PackPicture::Native => {}
		}
		let Sftp = fw_win::sftp::is_sftp(Dir);
		let Own = shell_own_picture(E) && !Sftp;
		let FolderPreview = E.is_dir()
			&& Size >= FOLDER_PREVIEW_MIN
			&& !Own
			&& !fw_win::ftp::is_remote(Dir)
			&& !crate::nav_touch::may_hold_archive(Dir);
		let WantsThumb = (SureThumb && !Sftp) || FolderPreview;
		let PerFile = WantsThumb || Own;
		let Key = if PerFile && E.is_dir() && !WantsThumb {
			let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
			key_of(&[&"dirpathL", &Dir, &&*E.name, &E.modified_ms, &E.attrs, &KeySize, &Generation])
		} else if PerFile {
			file_picture_key(Urgent && WantsThumb, Dir, &E.name, &(E.modified_ms, E.created_ms, Cloud), E.size, KeySize)
		} else if E.is_dir() {
			key_of(&[&"dirL", &KeySize])
		} else {
			key_of(&[&"extL", &Ext, &KeySize])
		};
		let path = picture_path(Dir, E, Sftp, PerFile);
		let kind = match (WantsThumb, Cloud) {
			(true, true) => Kind::Cloud,
			(true, false) => Kind::Thumbnail,
			(false, _) => Kind::Icon,
		};
		let Boxes = self.sharp.clone();
		let R = self.lookup(
			Key,
			|| {
				if let Some(BoxPx) = Sharp.filter(|_| WantsThumb)
					&& let Ok(mut B) = Boxes.lock()
				{
					B.insert(Key, BoxPx);
				}
				let mut Req = Request::new(Key, path, Size, kind);
				Req.urgent = Urgent && WantsThumb;
				Req.fit = Fit;
				Req.keep_icon = Own && !WantsThumb && !E.is_dir();
				Req
			},
			PerFile,
		);
		self.evict_over_budget();
		self.release_evicted(Cx);
		R

	}

	pub fn windows_icon(&mut self, Dir: &Path, E: &Entry, Size: u32, Cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {

		let KeySize = (Size, None::<u32>);
		let Sftp = fw_win::sftp::is_sftp(Dir);
		let Own = shell_own_picture(E) && !Sftp;
		let Key = if Own {
			key_of(&[&"winIconOwn", &Dir, &&*E.name, &E.modified_ms, &E.attrs, &KeySize])
		} else if E.is_dir() {
			key_of(&[&"winIconDir", &KeySize])
		} else {
			key_of(&[&"winIconExt", &crate::icons::icon_ext(E), &KeySize])
		};
		let path = picture_path(Dir, E, Sftp, Own);
		let R = self.lookup(Key, || Request::new(Key, path, Size, Kind::Icon), Own);
		if Own {
			self.evict_over_budget();
			self.release_evicted(Cx);
		}
		R

	}

	pub fn cancel_pending(&mut self) {

		self.pool.clear();
		let Map = &mut self.map;
		Map.retain(|_, S| !matches!(S, Slot::Pending));
		let mut Freed = 0;
		self.thumb_use.retain(|K, (_, B)| {
			let Keep = Map.contains_key(K);
			if !Keep {
				Freed += cost(*B);
			}
			Keep
		});
		self.thumb_cost -= Freed;
		self.publish();

	}
}

fn shell_own_picture(E: &Entry) -> bool {
	if E.is_dir() { folder_has_own_icon(E.attrs) } else { has_unique_icon(&E.ext) }
}

fn picture_path(Dir: &Path, E: &Entry, Remote: bool, Own: bool) -> PathBuf {
	if Remote || crate::icons::part_of_archive(E).is_some() || (E.is_dir() && !Own) {
		fw_win::thumbs::stand_in(E.is_dir(), crate::icons::icon_ext(E))
	} else {
		Dir.join(&*E.name)
	}
}

fn is_windows_default_folder_resource(DllLower: &str, Index: i32) -> bool {
	match DllLower {
		"shell32.dll" => matches!(Index, 3 | 4 | -4 | -5 | -173 | -235 | -236 | -237 | -238),
		"imageres.dll" => matches!(
			Index,
			-3 | -4 | -5 | -18 | -108 | -112 | -113 | -115 | -117 | -123 | -181 | -183 | -184 | -185 | -186 | -189 | -198
		),
		"windows.storage.dll" => true,
		_ => false,
	}
}

fn onedrive_folder_colour(Index: i32) -> bool {
	(8..=67).contains(&Index)
}

fn folder_icon_is_real(Info: &fw_win::folder_custom::FolderIcon, folder: &Path) -> bool {

	let Expanded = fw_win::folder_custom::expand_env(Info.file.trim());
	if Expanded.is_empty() {
		return false;
	}
	let Raw = PathBuf::from(&Expanded);
	if fw_win::folder_custom::icon_on_another_computer(&Raw, Some(folder)) {
		return false;
	}
	let FileName = Raw.file_name().and_then(|N| N.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
	if FileName == "onedrive.exe" && !onedrive_folder_colour(Info.index) {
		return false;
	}
	let IsSysDll = matches!(FileName.as_str(), "imageres.dll" | "shell32.dll" | "windows.storage.dll");
	if IsSysDll && is_windows_default_folder_resource(&FileName, Info.index) {
		return false;
	}
	let Resolved = if Raw.is_relative() {
		let Local = folder.join(&Raw);
		if Local.exists() {
			Local
		} else if !Expanded.contains(['\\', '/']) {
			std::env::var("SystemRoot").map(|R| PathBuf::from(R).join("System32").join(&Raw)).unwrap_or(Local)
		} else {
			Local
		}
	} else {
		Raw
	};
	Resolved.exists()

}

#[cfg(test)]
pub(crate) fn folder_keeps_shell_icon(Dir: &Path, E: &Entry) -> bool {

	if !folder_has_own_icon(E.attrs) {
		return false;
	}
	folder_path_keeps_shell_icon(&Dir.join(&*E.name), E.modified_ms, E.attrs)

}

fn folder_icon_shows_on_pin(Info: &fw_win::folder_custom::FolderIcon, folder: &Path) -> bool {
	folder_icon_is_real(Info, folder)
}

fn folder_has_custom_icon_on_disk(path: &Path) -> bool {

	#[cfg(target_os = "windows")]
	let Marked = std::fs::metadata(path).is_ok_and(|M| {
		use std::os::windows::fs::MetadataExt;
		folder_has_own_icon(M.file_attributes())
	});
	#[cfg(not(target_os = "windows"))]
	let Marked = false;
	Marked && fw_win::folder_custom::folder_icon_info(path).is_some_and(|Info| folder_icon_shows_on_pin(&Info, path))

}

pub(crate) fn folder_path_keeps_shell_icon(path: &Path, ModifiedMs: i64, Attrs: u32) -> bool {

	if !folder_has_own_icon(Attrs) {
		return false;
	}
	let Generation = FOLDER_ICON_GEN.load(std::sync::atomic::Ordering::Relaxed);
	let Key = (path.to_path_buf(), ModifiedMs, Attrs, Generation);
	let Done = FOLDER_CHECK_DONE.get_or_init(|| Mutex::new(HashMap::new()));
	if let Some(Hit) = Done.lock().unwrap().get(&Key) {
		return *Hit;
	}
	let Found = fw_win::folder_custom::folder_icon_info(path).is_some_and(|Info| folder_icon_is_real(&Info, path));
	remember_folder_check(Key, Found);
	Found

}

fn can_probe_folder_empty(Dir: &Path, E: &Entry) -> bool {
	E.is_dir()
		&& !E.is_cloud_placeholder()
		&& !fw_win::ftp::is_remote(Dir)
		&& !Dir.to_string_lossy().starts_with(r"\\")
		&& !crate::nav_touch::may_hold_archive(Dir)
}

fn is_dir_empty(path: &Path) -> bool {
	std::fs::read_dir(path).map(|mut It| It.next().is_none()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
	use super::{FAILED_RETRY_AFTER, cost, failed_retry_due, file_picture_key, folder_icon_is_real, folder_icon_shows_on_pin, folder_keeps_shell_icon, forget_pending, refresh_folder_icons, row_icon_px, set_ui_scale, shell_own_picture};
	use crate::settings::IconThemePref;

	#[test]
	fn moving_or_sharing_a_worker_picture_keeps_the_pixels() {

		use std::sync::Arc;
		use super::{Bgra, into_render_image, to_render_image};

		let Picture = Bgra { width: 2, height: 1, data: vec![10, 20, 30, 40, 50, 60, 70, 80] };
		let Expected = to_render_image(&Picture).unwrap();
		let Moved = into_render_image(Arc::new(Picture.clone())).unwrap();
		let Shared = Arc::new(Picture);
		let Copied = into_render_image(Shared.clone()).unwrap();
		assert_eq!(Moved.as_bytes(0), Expected.as_bytes(0));
		assert_eq!(Copied.as_bytes(0), Expected.as_bytes(0));
		assert_eq!(Shared.data, vec![10, 20, 30, 40, 50, 60, 70, 80]);
		assert!(into_render_image(Arc::new(Bgra { width: 2, height: 1, data: vec![1] })).is_none());

	}

	#[test]
	fn a_very_small_picture_keeps_its_pixels() {

		use std::sync::Arc;
		use super::{Bgra, with_sharp_pixels};

		let Two = Arc::new(Bgra { width: 2, height: 1, data: vec![1, 2, 3, 255, 9, 8, 7, 255] });
		let Big = with_sharp_pixels(Two.clone(), 5);
		assert_eq!((Big.width, Big.height, Big.data.len()), (6, 3, 6 * 3 * 4));
		for (I, Px) in Big.data.chunks_exact(4).enumerate() {
			assert_eq!(Px, if I % 6 < 3 { [1, 2, 3, 255] } else { [9, 8, 7, 255] }, "pixel {I}");
		}
		assert!(Arc::ptr_eq(&Two, &with_sharp_pixels(Two.clone(), 2)));
		let Photo = Arc::new(Bgra { width: 129, height: 1, data: vec![0; 129 * 4] });
		assert!(Arc::ptr_eq(&Photo, &with_sharp_pixels(Photo.clone(), 500)));
		let Broken = Arc::new(Bgra { width: 2, height: 2, data: vec![0; 4] });
		assert!(Arc::ptr_eq(&Broken, &with_sharp_pixels(Broken.clone(), 50)));

	}

	#[test]
	fn a_phones_picture_keeps_its_key_until_the_item_changes() {

		use super::device_thumb_key;
		let Photo = r"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\?\usb#phone\SID-{10001,,114154254336}\{88C035FA-0000-0000-0000-000000000000}";
		let K = device_thumb_key(Photo, 2_048_000, 1_700_000_000_000, 160);
		refresh_folder_icons();
		assert_eq!(device_thumb_key(Photo, 2_048_000, 1_700_000_000_000, 160), K, "F5 keeps it");
		assert_ne!(device_thumb_key(Photo, 2_048_001, 1_700_000_000_000, 160), K, "another size: changed");
		assert_ne!(device_thumb_key(Photo, 2_048_000, 1_700_000_000_001, 160), K, "another time: changed");
		assert_ne!(device_thumb_key(Photo, 2_048_000, 1_700_000_000_000, 256), K, "another size of picture");
		let Other = Photo.replace("88C035FA", "88C035FB");
		assert_ne!(device_thumb_key(&Other, 2_048_000, 1_700_000_000_000, 160), K, "another object");

	}

	#[test]
	fn the_shared_folder_picture_comes_from_a_stand_in() {

		use super::picture_path;
		use fw_core::{Entry, EntryKind};
		let Home = std::path::Path::new(r"C:\Users\a");
		let folder = Entry::new("Downloads", EntryKind::Dir, 0, 0, 0, 0);
		assert_ne!(picture_path(Home, &folder, false, false), Home.join("Downloads"));
		assert_eq!(picture_path(Home, &folder, false, true), Home.join("Downloads"), "a picture of its own");
		let File = Entry::new("a.txt", EntryKind::File, 0, 0, 0, 0);
		assert_eq!(picture_path(Home, &File, false, false), Home.join("a.txt"));

	}

	#[test]
	fn a_customised_folder_and_a_program_have_pictures_of_their_own() {

		use fw_core::{Entry, EntryKind};
		let Dir = |Attrs: u32| Entry::new("klasör", EntryKind::Dir, 0, 0, 0, 0x10 | Attrs);
		assert!(!shell_own_picture(&Dir(0)), "a plain folder");
		assert!(!shell_own_picture(&Dir(0x2)), "a hidden folder is not a customised one");
		assert!(shell_own_picture(&Dir(0x1)), "read-only: how Explorer marks a folder with desktop.ini");
		assert!(shell_own_picture(&Dir(0x4)), "a system folder (Downloads, Documents)");
		assert!(shell_own_picture(&Entry::new("a.exe", EntryKind::File, 1, 0, 0, 0x20)));
		assert!(!shell_own_picture(&Entry::new("a.txt", EntryKind::File, 1, 0, 0, 0x21)), "a read-only document is still its kind's picture");

	}
	use std::collections::HashMap;
	use std::path::Path;

	#[test]
	fn a_fitted_system_icon_keeps_its_own_size_and_state() {

		use super::shell_state_key;
		let Key = shell_state_key("bin", 48, 1, Some(48));
		assert_eq!(Key, shell_state_key("bin", 48, 1, Some(48)));
		assert_ne!(Key, shell_state_key("bin", 48, 1, None));
		assert_ne!(Key, shell_state_key("bin", 48, 1, Some(36)));
		assert_ne!(Key, shell_state_key("bin", 60, 1, Some(60)));
		assert_ne!(Key, shell_state_key("bin", 48, 2, Some(48)));

	}

	#[test]
	fn a_row_icon_is_asked_at_the_size_it_is_drawn_at() {

		for (Scale, Px) in [(1.0, 16), (1.25, 20), (1.5, 24), (1.75, 28), (2.0, 32), (3.0, 48)] {
			set_ui_scale(Scale);
			assert_eq!(row_icon_px(), Px, "at {Scale}");
		}
		set_ui_scale(1.0);

	}

	#[test]
	fn a_dropped_picture_takes_back_its_charge() {

		let mut ThumbUse: HashMap<u64, (u64, usize)> = HashMap::new();
		let mut ThumbCost = 0usize;
		ThumbUse.insert(7, (1, 0));
		ThumbCost += cost(0);
		ThumbUse.insert(8, (2, 4096));
		ThumbCost += cost(4096);
		assert!(ThumbCost > 0);
		forget_pending(&mut ThumbUse, &mut ThumbCost, 7);
		assert!(!ThumbUse.contains_key(&7));
		assert_eq!(ThumbCost, cost(4096), "only the other picture is still charged");
		forget_pending(&mut ThumbUse, &mut ThumbCost, 99);
		assert_eq!(ThumbCost, cost(4096));
		forget_pending(&mut ThumbUse, &mut ThumbCost, 8);
		assert_eq!((ThumbUse.len(), ThumbCost), (0, 0));

	}

	#[test]
	fn the_pane_has_keys_of_its_own() {

		let Dir = Path::new(r"C:\pics");
		for Pane in [false, true] {
			let Replaced = |Created: i64| file_picture_key(Pane, Dir, "a.jpg", &(5i64, Created), 1024, 384);
			assert_ne!(Replaced(1), Replaced(2));
		}
		let List = file_picture_key(false, Dir, "a.jpg", &5u64, 1024, 384);
		let Pane = file_picture_key(true, Dir, "a.jpg", &5u64, 1024, 384);
		assert_ne!(List, Pane);
		assert_eq!(Pane, file_picture_key(true, Dir, "a.jpg", &5u64, 1024, 384));
		assert_ne!(Pane, file_picture_key(true, Dir, "a.jpg", &6u64, 1024, 384), "a changed mtime is a new picture");
		assert_ne!(Pane, file_picture_key(true, Dir, "a.jpg", &5u64, 2048, 384), "a changed file size is a new picture");
		assert_ne!(Pane, file_picture_key(true, Dir, "a.jpg", &5u64, 1024, 1280), "another size is another picture");

	}

	#[test]
	fn f5_refresh_invalidates_picture_keys_for_that_folder_only() {

		let Dir = std::path::PathBuf::from(format!(r"C:\fw-key-f5-{}\output", std::process::id()));
		let Other = std::path::PathBuf::from(format!(r"C:\fw-key-f5-{}\other", std::process::id()));
		let ListBefore = file_picture_key(false, &Dir, "photo.jpg", &100u64, 4096, (256u32, Some(256u32)));
		let PaneBefore = file_picture_key(true, &Dir, "photo.jpg", &100u64, 4096, (640u32, None::<u32>));
		let OtherBefore = file_picture_key(false, &Other, "photo.jpg", &100u64, 4096, (256u32, Some(256u32)));

		fw_win::thumbs::refresh_pictures_of(&Dir);

		assert_ne!(ListBefore, file_picture_key(false, &Dir, "photo.jpg", &100u64, 4096, (256u32, Some(256u32))));
		assert_ne!(PaneBefore, file_picture_key(true, &Dir, "photo.jpg", &100u64, 4096, (640u32, None::<u32>)));
		assert_eq!(OtherBefore, file_picture_key(false, &Other, "photo.jpg", &100u64, 4096, (256u32, Some(256u32))));

	}
	#[test]
	fn a_failed_preview_picture_is_asked_for_again_after_its_rest() {

		let FailedAt = std::time::Instant::now();
		assert!(!failed_retry_due(FailedAt, FailedAt));
		assert!(!failed_retry_due(FailedAt, FailedAt + FAILED_RETRY_AFTER / 2));
		assert!(failed_retry_due(FailedAt, FailedAt + FAILED_RETRY_AFTER));

	}

	#[test]
	fn a_legacy_xp_setting_keeps_shell_icons() {

		use fw_core::{Entry, EntryKind};
		let Doc = Entry::new("a.txt", EntryKind::File, 1, 0, 0, 0x21);
		let Pic = Entry::new("a.jpg", EntryKind::File, 1, 0, 0, 0x21);
		let legacy = IconThemePref::Legacy;
		assert!(crate::icon_theme::image(legacy, "", crate::icons::category(&Doc), &Doc.ext, 16).is_none());
		assert!(crate::icon_theme::image(legacy, "", crate::icons::category(&Pic), &Pic.ext, 16).is_none());

	}

	#[test]
	fn only_a_real_desktop_ini_icon_beats_the_pack() {

		use fw_core::{Entry, EntryKind};
		let Root = std::env::temp_dir().join(format!("fw-icon-ini-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
		let folder = Root.join("Eigene");
		std::fs::create_dir_all(&folder).unwrap();
		let Icon = folder.parent().unwrap().join("my.ico");
		std::fs::write(&Icon, b"ico").unwrap();
		let E = || Entry::new("Eigene", EntryKind::Dir, 0, 0, 0, 0x10 | 0x1);
		assert!(!folder_keeps_shell_icon(&Root, &E()), "READONLY with no desktop.ini");
		std::fs::write(folder.join("desktop.ini"), "[.ShellClassInfo]\nLocalizedResourceName=@shell32.dll,-42\n").unwrap();
		refresh_folder_icons();
		assert!(!folder_keeps_shell_icon(&Root, &E()), "localization is not an icon");
		std::fs::write(folder.join("desktop.ini"), format!("[.ShellClassInfo]\nIconResource={},0\n", Icon.display())).unwrap();
		refresh_folder_icons();
		assert!(folder_keeps_shell_icon(&Root, &E()), "a user-chosen icon is");

	}

	#[test]
	fn windows_type_and_onedrive_icons_yield_to_pack_while_user_shell32_icons_win() {

		use fw_core::{Entry, EntryKind};
		let Root = std::env::temp_dir().join(format!("fw-icon-type-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
		let folder = Root.join("Pictures");
		std::fs::create_dir_all(&folder).unwrap();
		let Icon = Root.join("my.ico");
		std::fs::write(&Icon, b"ico").unwrap();
		let E = || Entry::new("Pictures", EntryKind::Dir, 0, 0, 0, 0x10 | 0x1);
		for SysIcon in ["%SystemRoot%\\system32\\imageres.dll,-112", "C:\\Windows\\System32\\shell32.dll,4", "imageres.dll,-113"] {
			std::fs::write(folder.join("desktop.ini"), format!("[.ShellClassInfo]\nIconResource={SysIcon}\n")).unwrap();
			refresh_folder_icons();
			assert!(!folder_keeps_shell_icon(&Root, &E()), "{SysIcon} is a Windows type icon");
		}
		std::fs::write(
			folder.join("desktop.ini"),
			"[.ShellClassInfo]\nLocalizedResourceName=@%SystemRoot%\\system32\\shell32.dll,-21790\nIconResource=%SystemRoot%\\system32\\imageres.dll,-108\n",
		)
		.unwrap();
		refresh_folder_icons();
		assert!(!folder_keeps_shell_icon(&Root, &E()), "localized Music folder yields to the pack");
		std::fs::write(
			folder.join("desktop.ini"),
			"[.ShellClassInfo]\nLocalizedResourceName=@%SystemRoot%\\system32\\shell32.dll,-21790\nIconResource=%SystemRoot%\\System32\\shell32.dll,127\n",
		)
		.unwrap();
		refresh_folder_icons();
		assert!(folder_keeps_shell_icon(&Root, &E()), "a chosen shell icon on a localized folder beats the pack");
		std::fs::write(folder.join("desktop.ini"), "[.ShellClassInfo]\nIconResource=C:\\Program Files\\Microsoft OneDrive\\OneDrive.exe,7\n").unwrap();
		refresh_folder_icons();
		assert!(!folder_keeps_shell_icon(&Root, &E()), "OneDrive sync stamp yields to the pack");
		std::fs::write(folder.join("desktop.ini"), "[.ShellClassInfo]\nIconResource=%SystemRoot%\\System32\\shell32.dll,127\n").unwrap();
		refresh_folder_icons();
		assert!(folder_keeps_shell_icon(&Root, &E()), "a user-chosen shell32.dll icon beats the pack");
		std::fs::write(folder.join("desktop.ini"), format!("[.ShellClassInfo]\nIconResource={},0\n", Icon.display())).unwrap();
		refresh_folder_icons();
		assert!(folder_keeps_shell_icon(&Root, &E()), "a user-chosen .ico file beats the pack");
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn a_relative_desktop_ini_icon_is_real() {

		use fw_core::{Entry, EntryKind};
		let Root = std::env::temp_dir().join(format!("fw-icon-relative-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
		let folder = Root.join("Eigene");
		std::fs::create_dir_all(&folder).unwrap();
		std::fs::write(folder.join("my.ico"), b"ico").unwrap();
		let E = || Entry::new("Eigene", EntryKind::Dir, 0, 0, 0, 0x10 | 0x1);
		for Icon in ["my.ico", ".\\my.ico"] {
			std::fs::write(folder.join("desktop.ini"), format!("[.ShellClassInfo]\nIconResource={Icon},0\n")).unwrap();
			refresh_folder_icons();
			assert!(folder_keeps_shell_icon(&Root, &E()), "{Icon} is a user-chosen icon");
		}
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn an_env_variable_in_a_desktop_ini_icon_is_expanded() {

		use fw_core::{Entry, EntryKind};
		let Ok(Temp) = std::env::var("TEMP") else { return };
		let Root = std::env::temp_dir().join(format!("fw-icon-env-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
		let folder = Root.join("Eigene");
		std::fs::create_dir_all(&folder).unwrap();
		let Icon = std::path::Path::new(&Temp).join(format!("fw-icon-env-{}.ico", std::process::id()));
		std::fs::write(&Icon, b"ico").unwrap();
		let E = || Entry::new("Eigene", EntryKind::Dir, 0, 0, 0, 0x10 | 0x1);
		std::fs::write(folder.join("desktop.ini"), format!("[.ShellClassInfo]\nIconResource=%TEMP%\\{}\n", Icon.file_name().unwrap().to_string_lossy())).unwrap();
		refresh_folder_icons();
		assert!(folder_keeps_shell_icon(&Root, &E()), "an existing %TEMP% icon is user-chosen");
		std::fs::remove_file(&Icon).ok();
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn a_windows_path_on_another_drive_is_not_blanket_rejected() {

		use fw_win::folder_custom::FolderIcon;
		let Root = std::env::temp_dir().join(format!("fw-icon-drive-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
		std::fs::create_dir_all(&Root).unwrap();
		let Icon = Root.join("my.ico");
		std::fs::write(&Icon, b"ico").unwrap();
		assert!(folder_icon_is_real(&FolderIcon { file: Icon.to_string_lossy().into_owned(), index: 0 }, &Root));
		assert!(!folder_icon_is_real(&FolderIcon { file: "C:\\Windows\\System32\\imageres.dll".into(), index: -112 }, &Root));
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn a_tile_that_failed_is_asked_for_once_more() {

		let mut Retried = std::collections::HashSet::new();
		assert!(super::retries(false, true, &mut Retried, 1));
		assert!(!super::retries(false, true, &mut Retried, 1), "once only");
		assert!(super::retries(true, true, &mut Retried, 1), "the preview pane every time");
		assert!(!super::retries(false, false, &mut Retried, 2), "a generic icon is not a picture");

	}

	#[test]
	fn refreshing_rereads_a_removed_icon() {

		use fw_core::{Entry, EntryKind};
		let Root = std::env::temp_dir().join(format!("fw-icon-refresh-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
		let folder = Root.join("Eigene");
		std::fs::create_dir_all(&folder).unwrap();
		let Icon = Root.join("my.ico");
		std::fs::write(&Icon, b"ico").unwrap();
		let E = || Entry::new("Eigene", EntryKind::Dir, 0, 0, 0, 0x10 | 0x1);
		std::fs::write(folder.join("desktop.ini"), format!("[.ShellClassInfo]\nIconResource={},0\n", Icon.display())).unwrap();
		refresh_folder_icons();
		assert!(folder_keeps_shell_icon(&Root, &E()));
		std::fs::write(folder.join("desktop.ini"), "[.ShellClassInfo]\nLocalizedResourceName=@shell32.dll,-42\n").unwrap();
		refresh_folder_icons();
		assert!(!folder_keeps_shell_icon(&Root, &E()), "F5/Properties rereads the ini");
		std::fs::remove_dir_all(Root).ok();

	}

	#[test]
	fn custom_folder_icon_on_disk_respects_attributes_and_real_icons() {

		let Root = std::env::temp_dir().join(format!(
			"fw-pinned-custom-icon-{}",
			std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
		));
		let Custom = Root.join("Custom");
		let Unmarked = Root.join("Unmarked");
		std::fs::create_dir_all(&Custom).unwrap();
		std::fs::create_dir_all(&Unmarked).unwrap();
		let Icon = Root.join("pin.ico");
		std::fs::write(&Icon, b"ico").unwrap();

		fw_win::folder_custom::set_folder_icon(&Custom, Some((&Icon.to_string_lossy(), 0))).unwrap();
		assert!(super::folder_has_custom_icon_on_disk(&Custom));

		std::fs::write(Unmarked.join("desktop.ini"), format!("[.ShellClassInfo]\nIconResource={},0\n", Icon.display())).unwrap();
		assert!(!super::folder_has_custom_icon_on_disk(&Unmarked));

		fw_win::folder_custom::set_folder_icon(&Custom, Some((r"C:\Windows\System32\imageres.dll", -112))).unwrap();
		assert!(!super::folder_has_custom_icon_on_disk(&Custom));

		let _ = fw_win::folder_custom::set_folder_icon(&Custom, None);
		assert!(!super::folder_has_custom_icon_on_disk(&Custom));
		let _ = std::fs::remove_dir_all(Root);

	}

	#[test]
	fn a_pin_shows_the_type_icon_its_desktop_ini_names() {

		use fw_win::folder_custom::FolderIcon;
		let Root = Path::new(r"D:\Users\x\Pictures");
		let Icon = |File: &str, Index: i32, _localized: bool| FolderIcon { file: File.to_string(), index: Index };
		assert!(!folder_icon_shows_on_pin(&Icon(r"%SystemRoot%\system32\imageres.dll", -113, true), Root), "Pictures: Windows' own, for the switch");
		assert!(!folder_icon_shows_on_pin(&Icon(r"%SystemRoot%\system32\imageres.dll", -189, true), Root), "Videos: Windows' own, for the switch");
		assert!(folder_icon_shows_on_pin(&Icon(r"%SystemRoot%\System32\shell32.dll", 127, true), Root), "a shell32 icon the user chose (issue 3586)");
		assert!(folder_icon_shows_on_pin(&Icon(r"%SystemRoot%\System32\shell32.dll", 34, false), Root), "the reporter's shell32.dll,34");
		assert!(!folder_icon_shows_on_pin(&Icon(r"%SystemRoot%\System32\shell32.dll", 3, false), Root), "the plain folder");
		assert!(!folder_icon_shows_on_pin(&Icon(r"C:\Program Files\Microsoft OneDrive\OneDrive.exe", 7, false), Root), "the OneDrive stamp");
		assert!(!folder_icon_shows_on_pin(&Icon(r"D:\gone\my.ico", 0, false), Root), "a missing icon file");

	}

	#[test]
	fn a_onedrive_folder_colour_is_not_taken_for_its_sync_stamp() {

		assert!(super::onedrive_folder_colour(45), "the reporter's colour, OneDrive.exe,45");
		assert!(super::onedrive_folder_colour(8) && super::onedrive_folder_colour(67));
		assert!(!super::onedrive_folder_colour(7) && !super::onedrive_folder_colour(0), "the stamps");
		assert!(!super::onedrive_folder_colour(68), "the Microsoft 365 logo");

	}

	#[test]
	fn empty_folder_probe_checks_local_dirs_and_skips_remote_or_cloud() {

		use fw_core::{Entry, EntryKind};
		let LocalDir = Entry::new("Sub", EntryKind::Dir, 0, 0, 0, 0x10);
		let File = Entry::new("a.txt", EntryKind::File, 0, 0, 0, 0x20);
		let CloudDir = Entry::new("CloudSub", EntryKind::Dir, 0, 0, 0, 0x10 | 0x0040_0000);
		assert!(super::can_probe_folder_empty(Path::new(r"C:\Projects"), &LocalDir));
		assert!(!super::can_probe_folder_empty(Path::new(r"C:\Projects"), &File));
		assert!(!super::can_probe_folder_empty(Path::new(r"C:\Projects"), &CloudDir));
		assert!(!super::can_probe_folder_empty(Path::new(r"\\server\share"), &LocalDir));
		assert!(!super::can_probe_folder_empty(Path::new("ftp://example.com/dir"), &LocalDir));
		assert!(!super::can_probe_folder_empty(Path::new(r"C:\Temp\pack.zip"), &LocalDir));

		let Root = std::env::temp_dir().join(format!("fw-empty-probe-{}", std::process::id()));
		let empty = Root.join("empty");
		let Full = Root.join("full");
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&empty).unwrap();
		std::fs::create_dir_all(&Full).unwrap();
		std::fs::write(Full.join("item.txt"), b"x").unwrap();
		assert!(super::is_dir_empty(&empty));
		assert!(!super::is_dir_empty(&Full));
		assert!(!super::is_dir_empty(&Root.join("missing")));
		let _ = std::fs::remove_dir_all(&Root);

	}
}

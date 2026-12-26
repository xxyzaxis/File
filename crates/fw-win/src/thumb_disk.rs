use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;

use crate::thumbs::Bgra;

pub const DEFAULT_LIMIT_MB: u64 = 512;
pub const MAX_PX: u32 = 512;
pub const MIN_COST: Duration = Duration::from_millis(2);

const TOUCH_AFTER: Duration = Duration::from_secs(3600);
pub const MAX_FOLDER_ENTRIES: usize = 4096;
const TMP_STALE: Duration = Duration::from_secs(3600);
const MAGIC: &[u8; 4] = b"FWTC";

const EXT: &str = "rft";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Codec {
	Jpeg = 0,
	Qoi = 1,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Key {
	text: String,
	box_px: u32,
}

impl Key {
	pub fn new(path: &Path, Size: u64, MtimeNs: u64, Px: u32, Fit: u32, Kind: u8) -> Self {

		let P = path.to_string_lossy().to_lowercase();
		Self { text: format!("{P}\n{Size}\n{MtimeNs}\n{Px}\n{Fit}\n{Kind}"), box_px: if Fit > 0 { Fit } else { Px } }

	}

	fn came_small(&self, W: u32, H: u32) -> bool {
		W.max(H) <= 128u32 && W.max(H) < self.box_px
	}

	fn name(&self) -> String {

		let (a, b) = (fnv(self.text.as_bytes(), 0xcbf2_9ce4_8422_2325), fnv(self.text.as_bytes(), 0x8422_2325_cbf2_9ce5));
		format!("{a:016x}{b:016x}")

	}
}

fn fnv(Bytes: &[u8], Start: u64) -> u64 {
	Bytes.iter().fold(Start, |H, &b| (H ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

pub struct Store {
	dir: PathBuf,
	limit: AtomicU64,
	written_since_trim: AtomicU64,
	trimmed_once: AtomicBool,
	trimming: AtomicBool,
	last_files: AtomicU64,
	last_bytes: AtomicU64,
}

impl Store {
	pub fn new(Dir: PathBuf, LimitBytes: u64) -> Self {
		Self {
			dir: Dir,
			limit: AtomicU64::new(LimitBytes),
			written_since_trim: AtomicU64::new(0),
			trimmed_once: AtomicBool::new(false),
			trimming: AtomicBool::new(false),
			last_files: AtomicU64::new(0),
			last_bytes: AtomicU64::new(0),
		}
	}

	pub fn dir(&self) -> &Path {
		&self.dir
	}

	fn file_of(&self, Key: &Key) -> PathBuf {

		let N = Key.name();
		self.dir.join(&N[..2]).join(format!("{N}.{EXT}"))

	}

	pub fn get(&self, Key: &Key) -> Option<Bgra> {

		let path = self.file_of(Key);
		let mut F = fs::File::open(&path).ok()?;
		let mut Bytes = Vec::new();
		let Age = F.metadata().ok().and_then(|M| M.modified().ok()).and_then(|T| T.elapsed().ok());
		if F.read_to_end(&mut Bytes).is_err() {
			return None;
		}
		drop(F);
		match decode(&Bytes, Key) {
			Some(b) => {
				if Age.is_some_and(|a| a > TOUCH_AFTER) {
					if let Ok(F) = fs::OpenOptions::new().write(true).open(&path) {
						let _ = F.set_modified(SystemTime::now());
					}
				}
				Some(b)
			}
			None => {
				let _ = fs::remove_file(&path);
				None
			}
		}

	}

	pub fn put(&self, Key: &Key, b: &Bgra) -> bool {

		let Some(Bytes) = encode(b, Key) else { return false };
		let path = self.file_of(Key);
		let Some(Parent) = path.parent() else { return false };
		if fs::create_dir_all(Parent).is_err() {
			return false;
		}
		static COUNTER: AtomicU64 = AtomicU64::new(0);
		let Tmp = Parent.join(format!("{}.{}.{}.tmp", Key.name(), std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
		if fs::write(&Tmp, &Bytes).is_err() {
			let _ = fs::remove_file(&Tmp);
			return false;
		}
		if fs::rename(&Tmp, &path).is_err() {
			let _ = fs::remove_file(&Tmp);
			return false;
		}
		let Written = self.written_since_trim.fetch_add(Bytes.len() as u64, Ordering::Relaxed) + Bytes.len() as u64;
		let Limit = self.limit.load(Ordering::Relaxed);
		if !self.trimmed_once.load(Ordering::Relaxed) || Written >= (Limit / 32).max(4 << 20) {
			self.trim();
		}
		true

	}

	fn walk(&self) -> Vec<(PathBuf, u64, SystemTime)> {

		let mut Out = Vec::new();
		let Ok(Top) = fs::read_dir(&self.dir) else { return Out };
		for Sub in Top.flatten() {
			let Ok(Files) = fs::read_dir(Sub.path()) else { continue };
			for F in Files.flatten() {
				let Ok(M) = F.metadata() else { continue };
				if !M.is_file() {
					continue;
				}
				let Modified = M.modified().unwrap_or(UNIX_EPOCH);
				let P = F.path();
				match P.extension().and_then(|E| E.to_str()) {
					Some(EXT) => Out.push((P, M.len(), Modified)),
					Some("tmp") => {
						if Modified.elapsed().is_ok_and(|a| a > TMP_STALE) {
							let _ = fs::remove_file(&P);
						}
					}
					_ => {}
				}
			}
		}
		Out

	}

	pub fn trim(&self) {

		if self.trimming.swap(true, Ordering::AcqRel) {
			return;
		}
		let Entries = self.walk();
		let Limit = self.limit.load(Ordering::Relaxed);
		let Victims = eviction_victims(&Entries, Limit);
		let mut LeftFiles = Entries.len() as u64;
		let mut LeftBytes: u64 = Entries.iter().map(|E| E.1).sum();
		let Sizes: std::collections::HashMap<&PathBuf, u64> = Entries.iter().map(|E| (&E.0, E.1)).collect();
		for V in Victims {
			if fs::remove_file(&V).is_ok() || !V.exists() {
				LeftFiles -= 1;
				LeftBytes = LeftBytes.saturating_sub(Sizes.get(&V).copied().unwrap_or(0));
			}
		}
		self.last_files.store(LeftFiles, Ordering::Relaxed);
		self.last_bytes.store(LeftBytes, Ordering::Relaxed);
		self.written_since_trim.store(0, Ordering::Relaxed);
		self.trimmed_once.store(true, Ordering::Relaxed);
		self.trimming.store(false, Ordering::Release);

	}

	pub fn measure(&self) -> (u64, u64) {

		let Entries = self.walk();
		let R = (Entries.len() as u64, Entries.iter().map(|E| E.1).sum());
		self.last_files.store(R.0, Ordering::Relaxed);
		self.last_bytes.store(R.1, Ordering::Relaxed);
		R

	}

	pub fn known(&self) -> (u64, u64) {
		(self.last_files.load(Ordering::Relaxed), self.last_bytes.load(Ordering::Relaxed))
	}

	pub fn clear(&self) -> (u64, u64) {

		let Entries = self.walk();
		let (mut Files, mut Bytes) = (0, 0);
		for (P, Len, _) in Entries {
			if fs::remove_file(&P).is_ok() {
				Files += 1;
				Bytes += Len;
			}
		}
		if let Ok(Top) = fs::read_dir(&self.dir) {
			for Sub in Top.flatten() {
				let _ = fs::remove_dir(Sub.path());
			}
		}
		self.measure();
		(Files, Bytes)

	}
}

pub fn eviction_victims(Entries: &[(PathBuf, u64, SystemTime)], Limit: u64) -> Vec<PathBuf> {

	let Total: u64 = Entries.iter().map(|E| E.1).sum();
	if Total <= Limit {
		return Vec::new();
	}
	let Target = Limit / 10 * 9;
	let mut Order: Vec<&(PathBuf, u64, SystemTime)> = Entries.iter().collect();
	Order.sort_by_key(|E| E.2);
	let mut Left = Total;
	let mut Out = Vec::new();
	for E in Order {
		if Left <= Target {
			break;
		}
		Left -= E.1.min(Left);
		Out.push(E.0.clone());
	}
	Out

}

fn put_u32(V: &mut Vec<u8>, N: u32) {
	V.extend_from_slice(&N.to_le_bytes());
}

fn encode(b: &Bgra, Key: &Key) -> Option<Vec<u8>> {

	use image::ExtendedColorType;
	use image::ImageEncoder;
	if b.width == 0 || b.height == 0 || b.data.len() != b.width as usize * b.height as usize * 4 {
		return None;
	}
	let Opaque = b.data.chunks_exact(4).all(|P| P[3] == 255);
	let mut Payload = Vec::with_capacity(16 * 1024);
	let Codec = if Opaque && !Key.came_small(b.width, b.height) {
		let Rgb: Vec<u8> = b.data.chunks_exact(4).flat_map(|P| [P[2], P[1], P[0]]).collect();
		image::codecs::jpeg::JpegEncoder::new_with_quality(&mut Payload, 85u8).write_image(&Rgb, b.width, b.height, ExtendedColorType::Rgb8).ok()?;
		Codec::Jpeg
	} else {
		let Rgba: Vec<u8> = b.data.chunks_exact(4).flat_map(|P| [P[2], P[1], P[0], P[3]]).collect();
		image::codecs::qoi::QoiEncoder::new(&mut Payload).write_image(&Rgba, b.width, b.height, ExtendedColorType::Rgba8).ok()?;
		Codec::Qoi
	};
	let mut V = Vec::with_capacity(Payload.len() + Key.text.len() + 40);
	V.extend_from_slice(MAGIC);
	V.push(1u8);
	V.push(Codec as u8);
	put_u32(&mut V, b.width);
	put_u32(&mut V, b.height);
	put_u32(&mut V, Key.text.len() as u32);
	V.extend_from_slice(Key.text.as_bytes());
	put_u32(&mut V, Payload.len() as u32);
	V.extend_from_slice(&Payload);
	let Sum = fnv(&V, 0xcbf2_9ce4_8422_2325);
	V.extend_from_slice(&Sum.to_le_bytes());
	Some(V)

}

fn decode(Bytes: &[u8], Key: &Key) -> Option<Bgra> {

	if Bytes.len() < 26 || &Bytes[..4] != MAGIC || Bytes[4] != 1u8 {
		return None;
	}
	let (Body, Sum) = Bytes.split_at(Bytes.len() - 8);
	if fnv(Body, 0xcbf2_9ce4_8422_2325).to_le_bytes() != Sum {
		return None;
	}
	let Codec = match Bytes[5] {
		0 => Codec::Jpeg,
		1 => Codec::Qoi,
		_ => return None,
	};
	let U32At = |At: usize| Body.get(At..At + 4).map(|S| u32::from_le_bytes([S[0], S[1], S[2], S[3]]));
	let (W, H, Klen) = (U32At(6)?, U32At(10)?, U32At(14)? as usize);
	let Kend = 18usize.checked_add(Klen)?;
	if Body.get(18..Kend)? != Key.text.as_bytes() {
		return None;
	}
	if Codec == Codec::Jpeg && Key.came_small(W, H) {
		return None;
	}
	let Plen = U32At(Kend)? as usize;
	let Payload = Body.get(Kend + 4..Kend + 4 + Plen)?;
	if Kend + 4 + Plen != Body.len() {
		return None;
	}
	let Format = if Codec == Codec::Jpeg { image::ImageFormat::Jpeg } else { image::ImageFormat::Qoi };
	let Img = image::load_from_memory_with_format(Payload, Format).ok()?;
	let Rgba = Img.to_rgba8();
	if Rgba.width() != W || Rgba.height() != H {
		return None;
	}
	let mut Data = Rgba.into_raw();
	for P in Data.chunks_exact_mut(4) {
		P.swap(0, 2);
	}
	Some(Bgra { width: W, height: H, data: Data })

}

static STORE: RwLock<Option<Arc<Store>>> = RwLock::new(None);

pub fn configure(Dir: Option<PathBuf>, Enabled: bool, LimitMb: u64) {

	let Want = if Enabled { Dir } else { None };
	let Limit = LimitMb.saturating_mul(1024 * 1024);
	let mut S = STORE.write();
	match (&*S, Want) {
		(Some(Cur), Some(D)) if Cur.dir == D => Cur.limit.store(Limit, Ordering::Relaxed),
		(_, Some(D)) => *S = Some(Arc::new(Store::new(D, Limit))),
		(_, None) => *S = None,
	}

}

pub fn store() -> Option<Arc<Store>> {
	STORE.read().clone()
}

pub fn usage() -> Option<(u64, u64)> {

	static LAST: OnceLock<parking_lot::Mutex<Option<std::time::Instant>>> = OnceLock::new();
	let S = store()?;
	let Gate = LAST.get_or_init(|| parking_lot::Mutex::new(None));
	let mut G = Gate.lock();
	if G.is_none_or(|T| T.elapsed() > Duration::from_secs(5)) {
		*G = Some(std::time::Instant::now());
		let S2 = S.clone();
		std::thread::spawn(move || {
			let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| S2.measure()));
		});
	}
	Some(S.known())

}

pub fn clear_async(Dir: Option<PathBuf>) {

	let store = store().or_else(|| Dir.map(|D| Arc::new(Store::new(D, 0))));
	let Some(S) = store else { return };
	S.last_files.store(0, Ordering::Relaxed);
	S.last_bytes.store(0, Ordering::Relaxed);
	std::thread::Builder::new()
		.name("fw-thumb-disk-clear".into())
		.spawn(move || {
			let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| S.clear()));
		})
		.ok();

}

pub fn key_for(path: &Path, Px: u32, Fit: u32, Kind: u8) -> Option<(Arc<Store>, Key)> {

	if Px > MAX_PX || Fit > MAX_PX {
		return None;
	}
	let store = store()?;
	let M = fs::metadata(path).ok()?;
	if !M.is_file() && !M.is_dir() {
		return None;
	}
	if M.is_dir() {
		let (Bytes, Newest) = folder_facts(path)?;
		return Some((store, Key::new(path, Bytes, Newest, Px, Fit, Kind)));
	}
	let Mtime = M.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
	Some((store, Key::new(path, M.len(), Mtime.as_nanos().min(u64::MAX as u128) as u64, Px, Fit, Kind)))

}

fn folder_facts(Dir: &Path) -> Option<(u64, u64)> {

	let mut Bytes = 0u64;
	let mut Newest = fs::metadata(Dir).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos().min(u64::MAX as u128) as u64;
	if let Some(Facts) = listed_without_access_stamp(Dir, Newest) {
		return Facts;
	}
	let mut Entries = 0usize;
	for E in fs::read_dir(Dir).ok()? {
		let Ok(E) = E else { return None };
		Entries += 1;
		if Entries > MAX_FOLDER_ENTRIES {
			return None;
		}
		if let Ok(M) = E.metadata() {
			Bytes += M.len();
			if let Ok(T) = M.modified()
				&& let Ok(T) = T.duration_since(UNIX_EPOCH)
			{
				Newest = Newest.max(T.as_nanos().min(u64::MAX as u128) as u64);
			}
		}
	}
	Some((Bytes, Newest))

}

fn listed_without_access_stamp(Dir: &Path, mut Newest: u64) -> Option<Option<(u64, u64)>> {

	use std::os::windows::fs::OpenOptionsExt;
	use std::os::windows::io::AsRawHandle;
	use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, FILETIME, HANDLE};
	use windows::Win32::Storage::FileSystem::{FILE_ID_EXTD_DIR_INFO, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo, GetFileInformationByHandleEx, SetFileTime};

	let F = fs::OpenOptions::new().access_mode(1u32 | 0x100u32).share_mode(7).custom_flags(0x0200_0000u32).open(Dir).ok()?;
	let H = HANDLE(F.as_raw_handle());
	let Hold = FILETIME { dwLowDateTime: u32::MAX, dwHighDateTime: u32::MAX };
	unsafe { SetFileTime(H, None, Some(&Hold), None) }.ok()?;
	let mut Bytes = 0u64;
	let mut Entries = 0usize;
	let mut Buf = vec![0u64; 8 * 1024];
	let mut Class = FileIdExtdDirectoryRestartInfo;
	loop {
		if let Err(E) = unsafe { GetFileInformationByHandleEx(H, Class, Buf.as_mut_ptr().cast(), (Buf.len() * 8) as u32) } {
			if Class == FileIdExtdDirectoryInfo && E.code() == ERROR_NO_MORE_FILES.to_hresult() {
				return Some(Some((Bytes, Newest)));
			}
			return (Class == FileIdExtdDirectoryInfo).then_some(None);
		}
		Class = FileIdExtdDirectoryInfo;
		let Base = Buf.as_ptr().cast::<u8>();
		let mut Off = 0;
		loop {
			let E = unsafe { &*Base.add(Off).cast::<FILE_ID_EXTD_DIR_INFO>() };
			let Name = unsafe { std::slice::from_raw_parts(E.FileName.as_ptr(), E.FileNameLength as usize / 2) };
			if Name != [b'.' as u16] && Name != [b'.' as u16, b'.' as u16] {
				Entries += 1;
				if Entries > MAX_FOLDER_ENTRIES {
					return Some(None);
				}
				Bytes += E.EndOfFile.max(0) as u64;
				if E.LastWriteTime >= 116_444_736_000_000_000i64 {
					Newest = Newest.max(((E.LastWriteTime - 116_444_736_000_000_000i64) as u64).saturating_mul(100));
				}
			}
			if E.NextEntryOffset == 0 {
				break;
			}
			Off += E.NextEntryOffset as usize;
		}
	}

}

pub fn get_safe(Store: &Store, Key: &Key) -> Option<Bgra> {
	std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Store.get(Key))).ok().flatten()
}

pub fn put_safe(Store: &Store, Key: &Key, b: &Bgra) {
	let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Store.put(Key, b)));
}

pub fn put_later(Store: Arc<Store>, Key: Key, b: Arc<Bgra>) {

	type Job = (Arc<Store>, Key, Arc<Bgra>);
	static QUEUE: OnceLock<Option<crossbeam_channel::Sender<Job>>> = OnceLock::new();
	let Queue = QUEUE.get_or_init(|| {
		let (Tx, Rx) = crossbeam_channel::bounded::<Job>(64usize);
		std::thread::Builder::new()
			.name("fw-thumb-write".into())
			.spawn(move || {
				unsafe {
					use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
					let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
				}
				for (Store, Key, b) in Rx {
					put_safe(&Store, &Key, &b);
				}
			})
			.ok()
			.map(|_| Tx)
	});
	let (Store, Key, b) = match Queue {
		Some(Tx) => match Tx.try_send((Store, Key, b)) {
			Ok(()) => return,
			Err(FullOrGone) => FullOrGone.into_inner(),
		},
		None => (Store, Key, b),
	};
	put_safe(&Store, &Key, &b);

}

#[cfg(test)]
mod tests {
	use super::*;

	fn temp(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-thumb-disk-{Name}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&D);
		fs::create_dir_all(&D).unwrap();
		D

	}

	fn picture(W: u32, H: u32, Alpha: bool) -> Bgra {

		let mut Data = Vec::new();
		for Y in 0..H {
			for X in 0..W {
				let a = if Alpha && X > W / 2 { 100 } else { 255 };
				Data.extend_from_slice(&[(X * 255 / W) as u8, (Y * 255 / H) as u8, ((X ^ Y) & 255) as u8, a]);
			}
		}
		Bgra { width: W, height: H, data: Data }

	}

	fn key(N: u64) -> Key {
		Key::new(Path::new(r"C:\Pictures\A.jpg"), 1000, N, 256, 0, 1)
	}

	#[test]
	fn a_changed_file_has_another_key() {

		let Base = key(1);
		assert_eq!(Base.name(), key(1).name());
		assert_ne!(Base.name(), key(2).name(), "last-write time");
		assert_ne!(Base.name(), Key::new(Path::new(r"C:\Pictures\A.jpg"), 1001, 1, 256, 0, 1).name(), "size");
		assert_ne!(Base.name(), Key::new(Path::new(r"C:\Pictures\A.jpg"), 1000, 1, 128, 0, 1).name(), "thumbnail size");
		assert_ne!(Base.name(), Key::new(Path::new(r"C:\Pictures\A.jpg"), 1000, 1, 256, 96, 1).name(), "fit");
		assert_ne!(Base.name(), Key::new(Path::new(r"C:\Pictures\A.jpg"), 1000, 1, 256, 0, 2).name(), "kind");
		assert_ne!(Base.name(), Key::new(Path::new(r"C:\Pictures\B.jpg"), 1000, 1, 256, 0, 1).name(), "path");
		assert_eq!(Base.name(), Key::new(Path::new(r"c:\pictures\a.JPG"), 1000, 1, 256, 0, 1).name());

	}

	#[test]
	fn an_opaque_picture_comes_back_as_a_jpeg_and_one_with_alpha_exactly() {

		let Dir = temp("roundtrip");
		let S = Store::new(Dir.clone(), 1 << 30);
		let Fitted = Key::new(Path::new(r"C:\Pictures\A.jpg"), 1000, 1, 256, 96, 1);
		let Opaque = picture(96, 64, false);
		assert!(S.put(&Fitted, &Opaque));
		let Back = S.get(&Fitted).expect("hit");
		assert_eq!((Back.width, Back.height), (96, 64));
		assert!(Back.data.chunks_exact(4).all(|p| p[3] == 255));
		let Worst = Back.data.iter().zip(&Opaque.data).map(|(a, b)| (*a as i32 - *b as i32).abs()).max().unwrap();
		assert!(Worst < 70, "worst channel error {Worst}");

		let Alpha = picture(40, 30, true);
		assert!(S.put(&key(2), &Alpha));
		let Back = S.get(&key(2)).expect("hit");
		assert_eq!(Back.data, Alpha.data, "QOI is lossless");
		let _ = fs::remove_dir_all(Dir);

	}

	#[test]
	fn a_very_small_picture_comes_back_exactly() {

		let Dir = temp("small");
		let S = Store::new(Dir.clone(), 1 << 30);
		let Tile = Key::new(Path::new(r"C:\Pictures\Grass.png"), 433, 1, 256, 230, 1);
		let Art = picture(16, 16, false);
		assert!(S.put(&Tile, &Art));
		assert_eq!(S.get(&Tile).expect("hit").data, Art.data);

		let mut Old = Tile.clone();
		Old.box_px = 0;
		assert!(S.put(&Old, &Art));
		assert!(S.get(&Tile).is_none());
		assert!(!S.file_of(&Tile).exists());
		let _ = fs::remove_dir_all(Dir);

	}

	#[test]
	fn a_miss_is_a_miss_and_the_wrong_key_does_not_read_another_files_picture() {

		let Dir = temp("miss");
		let S = Store::new(Dir.clone(), 1 << 30);
		assert!(S.get(&key(1)).is_none());
		assert!(S.put(&key(1), &picture(16, 16, false)));
		let Wrong = encode(&picture(16, 16, false), &key(2)).unwrap();
		fs::write(S.file_of(&key(1)), Wrong).unwrap();
		assert!(S.get(&key(1)).is_none());
		assert!(!S.file_of(&key(1)).exists());
		let _ = fs::remove_dir_all(Dir);

	}

	#[test]
	fn a_corrupt_or_half_written_file_is_a_miss_and_is_deleted() {

		let Dir = temp("corrupt");
		let S = Store::new(Dir.clone(), 1 << 30);
		for (N, Damage) in [(1u64, "cut"), (2, "flip"), (3, "garbage"), (4, "empty")] {
			assert!(S.put(&key(N), &picture(64, 64, N % 2 == 0)));
			let P = S.file_of(&key(N));
			let mut Bytes = fs::read(&P).unwrap();
			match Damage {
				"cut" => Bytes.truncate(Bytes.len() / 2),
				"flip" => {
					let At = Bytes.len() / 2;
					Bytes[At] ^= 0x55;
				}
				"garbage" => Bytes = b"not a thumbnail at all, but long enough to pass the length check".to_vec(),
				_ => Bytes.clear(),
			}
			fs::write(&P, Bytes).unwrap();
			assert!(S.get(&key(N)).is_none(), "{Damage}");
			assert!(!P.exists(), "{Damage}: the file was not deleted");
		}
		let _ = fs::remove_dir_all(Dir);

	}

	#[test]
	fn the_oldest_files_go_first_and_nothing_goes_within_the_limit() {

		let T = |S: u64| UNIX_EPOCH + Duration::from_secs(S);
		let E = |N: &str, Len: u64, At: u64| (PathBuf::from(N), Len, T(At));
		let Entries = vec![E("c", 100, 30), E("a", 100, 10), E("d", 100, 40), E("b", 100, 20)];
		assert!(eviction_victims(&Entries, 400).is_empty());
		assert_eq!(eviction_victims(&Entries, 300), vec![PathBuf::from("a"), PathBuf::from("b")]);
		assert!(eviction_victims(&Entries, 1000).is_empty());

	}

	#[test]
	fn trim_deletes_the_least_recently_used_files_and_keeps_the_newest() {

		let Dir = temp("trim");
		let S = Store::new(Dir.clone(), 1 << 30);
		for N in 1..=6u64 {
			assert!(S.put(&key(N), &picture(32, 32, true)));
			let F = fs::OpenOptions::new().write(true).open(S.file_of(&key(N))).unwrap();
			F.set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000 + N * 100)).unwrap();
		}
		let (Files, Bytes) = S.measure();
		assert_eq!(Files, 6);
		S.limit.store(Bytes / 2, Ordering::Relaxed);
		S.trim();
		let (Left, _) = S.measure();
		assert!((1..6).contains(&Left), "{Left} left");
		assert!(S.file_of(&key(6)).exists(), "the newest stays");
		assert!(!S.file_of(&key(1)).exists(), "the oldest goes");
		let _ = fs::remove_dir_all(Dir);

	}

	#[test]
	fn clear_deletes_the_files_and_a_stale_temporary_file_is_swept() {

		let Dir = temp("clear");
		let S = Store::new(Dir.clone(), 1 << 30);
		for N in 1..=3u64 {
			assert!(S.put(&key(N), &picture(32, 32, false)));
		}
		let Shard = S.file_of(&key(1)).parent().unwrap().to_path_buf();
		let Tmp = Shard.join("deadbeef.1.1.tmp");
		fs::write(&Tmp, b"half").unwrap();
		fs::OpenOptions::new().write(true).open(&Tmp).unwrap().set_modified(SystemTime::now() - Duration::from_secs(7200)).unwrap();
		S.measure();
		assert!(!Tmp.exists(), "a crashed writer's file is deleted by a walk");
		let (Files, Bytes) = S.clear();
		assert_eq!(Files, 3);
		assert!(Bytes > 0);
		assert_eq!(S.measure().0, 0);
		assert!(S.get(&key(1)).is_none());
		let _ = fs::remove_dir_all(Dir);

	}

	#[test]
	fn a_picture_put_later_is_written_by_its_own_thread() {

		let Dir = temp("later");
		let S = Arc::new(Store::new(Dir.clone(), 1 << 30));
		put_later(S.clone(), key(7), Arc::new(picture(48, 32, false)));
		let Started = std::time::Instant::now();
		while S.get(&key(7)).is_none() {
			assert!(Started.elapsed() < Duration::from_secs(10), "never written");
			std::thread::sleep(Duration::from_millis(10));
		}
		let _ = fs::remove_dir_all(Dir);

	}

	#[test]
	fn a_key_for_a_real_file_follows_its_size_and_time() {

		let Dir = temp("realfile");
		configure(Some(Dir.join("cache")), true, 64);
		let F = Dir.join("pic.bin");
		fs::write(&F, b"one").unwrap();
		let (_, K1) = key_for(&F, 256, 0, 1).expect("a file in a folder");
		fs::write(&F, b"three").unwrap();
		let (_, K2) = key_for(&F, 256, 0, 1).unwrap();
		assert_ne!(K1.name(), K2.name(), "a changed file is never shown stale");
		let (_, D1) = key_for(&Dir, 256, 0, 3).expect("a folder's picture");
		assert_ne!(D1.name(), K1.name(), "a folder and a file are different tiles");
		assert!(key_for(&F, 1024, 0, 1).is_none(), "a big picture is not kept");
		configure(Some(Dir.join("cache")), false, 64);
		assert!(key_for(&F, 256, 0, 1).is_none(), "switched off");
		let _ = fs::remove_dir_all(Dir);

	}

	#[test]
	fn a_folder_whose_pictures_changed_gets_a_new_key() {

		let Dir = temp("folderchanged");
		configure(Some(Dir.join("cache")), true, 64);
		let Album = Dir.join("album");
		fs::create_dir_all(&Album).unwrap();
		let Cover = Album.join("cover.jpg");
		fs::write(&Cover, b"old cover").unwrap();
		let Reading = |Album: &Path| {
			configure(Some(Dir.join("cache")), true, 64);
			key_for(Album, 256, 0, 3).expect("a folder's picture")
		};
		let (_, Before) = Reading(&Album);

		let FolderTime = fs::metadata(&Album).unwrap().modified().unwrap();
		fs::write(&Cover, b"new cover, other bytes and a different length").unwrap();
		assert_eq!(fs::metadata(&Album).unwrap().modified().unwrap(), FolderTime, "a save-over leaves the folder's own time alone");
		let (_, After) = Reading(&Album);
		assert_ne!(Before.name(), After.name(), "a folder whose cover was saved over is never shown stale");

		let (_, Before) = Reading(&Album);
		fs::write(Album.join("second.jpg"), b"two").unwrap();
		let (_, After) = Reading(&Album);
		assert_ne!(Before.name(), After.name(), "a file added");
		let (_, Before) = Reading(&Album);
		fs::remove_file(Album.join("second.jpg")).unwrap();
		let (_, After) = Reading(&Album);
		assert_ne!(Before.name(), After.name(), "a file removed");
		let (_, Kept) = Reading(&Album);
		let (_, Again) = Reading(&Album);
		assert_eq!(Kept.name(), Again.name(), "a folder nobody touched is the same tile");
		let _ = fs::remove_dir_all(Dir);

	}

	#[test]
	fn a_folder_with_more_entries_than_the_cap_keeps_no_picture() {

		let Dir = temp("folderbig");
		configure(Some(Dir.join("cache")), true, 64);
		let Album = Dir.join("album");
		fs::create_dir_all(&Album).unwrap();
		for I in 0..=MAX_FOLDER_ENTRIES {
			fs::write(Album.join(format!("f{I}.bin")), b"x").unwrap();
		}
		configure(Some(Dir.join("cache")), true, 64);
		assert!(key_for(&Album, 256, 0, 3).is_none(), "a folder past the cap is not read through");
		fs::remove_file(Album.join(format!("f{MAX_FOLDER_ENTRIES}.bin"))).unwrap();
		configure(Some(Dir.join("cache")), true, 64);
		assert!(key_for(&Album, 256, 0, 3).is_some(), "a folder at the cap is kept");
		let _ = fs::remove_dir_all(Dir);

	}

	#[test]
	fn a_folder_key_leaves_last_access_alone_and_matches_read_dir() {

		use std::os::windows::fs::OpenOptionsExt;
		let Dir = temp("folderatime");
		let Album = Dir.join("album");
		fs::create_dir_all(Album.join("inner")).unwrap();
		fs::write(Album.join("a.jpg"), vec![0u8; 1234]).unwrap();
		fs::write(Album.join("b.jpg"), vec![0u8; 56]).unwrap();
		let Ns = |T: std::time::SystemTime| T.duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64;
		let Own = Ns(fs::metadata(&Album).unwrap().modified().unwrap());
		let mut Want = (0u64, Own);
		for E in fs::read_dir(&Album).unwrap().flatten() {
			let M = E.metadata().unwrap();
			Want.0 += M.len();
			Want.1 = Want.1.max(Ns(M.modified().unwrap()));
		}
		let Old = UNIX_EPOCH + std::time::Duration::from_secs(1_577_836_800);
		let F = fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(&Album).unwrap();
		F.set_times(fs::FileTimes::new().set_accessed(Old)).unwrap();
		drop(F);
		assert_eq!(listed_without_access_stamp(&Album, Own), Some(Some(Want)), "the same facts as read_dir");
		assert_eq!(fs::metadata(&Album).unwrap().accessed().unwrap(), Old, "Last Access untouched");
		let _ = fs::remove_dir_all(Dir);

	}
}

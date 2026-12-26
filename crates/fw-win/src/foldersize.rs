use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use parking_lot::{Condvar, Mutex};
use fw_core::attrs;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceW, GetVolumePathNameW, WIN32_FIND_DATAW};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
use windows::core::PCWSTR;

pub use crate::hash::Cancelled;
use crate::search::for_each_raw;

use crate::wide::{from_wide, wide};

fn is_wof_file(a: u32, ReparseTag: u32) -> bool {
	a & attrs::DIRECTORY == 0 && ReparseTag == 0x8000_0017u32
}

fn counts_in_folder(a: u32, ReparseTag: u32) -> bool {
	a & attrs::REPARSE_POINT == 0 || is_wof_file(a, ReparseTag)
}

fn wof_held_bytes(path: &Path, Size: u64) -> Option<u64> {

	let Listed = crate::fileinfo::streams(path).into_iter().find(|(Name, _)| Name == "WofCompressedData").map(|(_, Bytes)| Bytes).filter(|Bytes| *Bytes > 0 && *Bytes < Size);
	if Listed.is_some() {
		return Listed;
	}
	let mut Stream = path.as_os_str().to_owned();
	Stream.push(":WofCompressedData:$DATA");
	let Direct = std::fs::metadata(PathBuf::from(Stream)).ok().map(|M| M.len()).filter(|Bytes| *Bytes > 0 && *Bytes < Size);
	Direct.or_else(|| crate::fileinfo::held_bytes(path))

}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FolderSize {
	pub bytes: u64,
	pub files: u64,
	pub dirs: u64,
	pub allocated: Option<u64>,
}

#[derive(Default)]
struct Counters {
	bytes: AtomicU64,
	files: AtomicU64,
	dirs: AtomicU64,
	allocated: AtomicU64,
}

impl Counters {
	fn snapshot(&self, TrackAlloc: bool) -> FolderSize {
		FolderSize {
			bytes: self.bytes.load(Ordering::Relaxed),
			files: self.files.load(Ordering::Relaxed),
			dirs: self.dirs.load(Ordering::Relaxed),
			allocated: TrackAlloc.then(|| self.allocated.load(Ordering::Relaxed)),
		}
	}
}

pub(crate) fn cluster_size(Dir: &Path) -> Option<u64> {

	let Src = wide(Dir);
	let mut Root = [0u16; 261];
	unsafe {
		GetVolumePathNameW(PCWSTR(Src.as_ptr()), &mut Root).ok()?;
		let (mut Spc, mut Bps) = (0u32, 0u32);
		GetDiskFreeSpaceW(PCWSTR(Root.as_ptr()), Some(&mut Spc), Some(&mut Bps), None, None).ok()?;
		let c = Spc as u64 * Bps as u64;
		(c > 0).then_some(c)
	}

}

pub fn shared_cache() -> &'static FolderSizeCache {

	static CACHE: OnceLock<FolderSizeCache> = OnceLock::new();
	CACHE.get_or_init(FolderSizeCache::default)

}

struct Job {
	batch: Arc<SizeBatch>,
	i: usize,
	root: PathBuf,
	todo: Mutex<Vec<PathBuf>>,
	started: AtomicBool,
	lane: OnceLock<Option<Arc<Lane>>>,
	hold: OnceLock<bool>,
}

struct Lane {
	busy: AtomicUsize,
	cap: usize,
}

fn lane_for(Root: &Path) -> Option<Arc<Lane>> {

	static LANES: OnceLock<Mutex<(u32, HashMap<u8, Option<Arc<Lane>>>)>> = OnceLock::new();
	let B = Root.to_str()?.as_bytes();
	if B.len() < 2 || B[1] != b':' || !B[0].is_ascii_alphabetic() {
		return None;
	}
	let Letter = B[0].to_ascii_uppercase();
	let Mask = crate::drives::drive_mask();
	let mut Lanes = LANES.get_or_init(Default::default).lock();
	if Lanes.0 != Mask {
		*Lanes = (Mask, HashMap::new());
	}
	Lanes
		.1
		.entry(Letter)
		.or_insert_with(|| {
			let Hdd = crate::drives::seek_penalty(Root) == Some(true);
			log::debug!("foldersize: drive {}: {}", Letter as char, if Hdd { "spinning, 2 at once" } else { "not limited" });
			Hdd.then(|| Arc::new(Lane { busy: AtomicUsize::new(0), cap: 2usize }))
		})
		.clone()

}

struct Sched {
	jobs: Mutex<Vec<Arc<Job>>>,
	cv: Condvar,
	next: AtomicUsize,
}

fn sched() -> &'static Sched {

	static S: OnceLock<&'static Sched> = OnceLock::new();
	S.get_or_init(|| {
		let s: &'static Sched = Box::leak(Box::new(Sched { jobs: Mutex::new(Vec::new()), cv: Condvar::new(), next: AtomicUsize::new(0) }));
		let N = std::thread::available_parallelism().map_or(4, |N| N.get()).clamp(4, 8);
		for K in 0..N {
			let _ = std::thread::Builder::new().name(format!("fw-dirsize-{K}")).spawn(move || {
				unsafe {
					let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
				}
				worker(s)
			});
		}
		s
	})

}

type Taken = (Arc<Job>, PathBuf, Option<Arc<Lane>>);

fn pick(Jobs: &[Arc<Job>], Start: usize) -> Option<Taken> {

	let N = Jobs.len();
	for K in 0..N {
		let Job = &Jobs[(Start + K) % N];
		let Lane = Job.lane.get().cloned().flatten();
		if let Some(L) = &Lane {
			if L.busy.load(Ordering::Acquire) >= L.cap {
				continue;
			}
		}
		if let Some(Dir) = Job.todo.lock().pop() {
			if let Some(L) = &Lane {
				L.busy.fetch_add(1, Ordering::AcqRel);
			}
			return Some((Job.clone(), Dir, Lane));
		}
	}
	None

}

fn take(s: &Sched) -> Taken {

	let mut Jobs = s.jobs.lock();
	loop {
		if !Jobs.is_empty() {
			let Start = s.next.fetch_add(1, Ordering::Relaxed);
			if let Some(Got) = pick(&Jobs, Start) {
				return Got;
			}
		}
		if Jobs.is_empty() {
			s.cv.wait(&mut Jobs);
		} else {
			s.cv.wait_for(&mut Jobs, Duration::from_millis(250));
		}
	}

}

fn worker(s: &'static Sched) {
	loop {
		let (Job, Dir, Lane) = take(s);
		process(s, &Job, Dir);
		if let Some(L) = Lane {
			L.busy.fetch_sub(1, Ordering::AcqRel);
			drop(s.jobs.lock());
			s.cv.notify_one();
		}
	}
}

fn finish(s: &Sched, Job: &Job) {

	let Slot = &Job.batch.slots[Job.i];
	if !Job.batch.stop.load(Ordering::Relaxed) {
		let Size = Slot.c.snapshot(Slot.cluster.get().copied().flatten().is_some());
		shared_cache().insert_at(&Job.root, Size, Slot.mtime.get().copied().flatten());
	}
	Slot.done.store(true, Ordering::Release);
	s.jobs.lock().retain(|J| !(Arc::ptr_eq(&J.batch, &Job.batch) && J.i == Job.i));

}

fn wsl_not_on_disk(Dir: &Path) -> bool {

	let s = Dir.to_string_lossy();
	let Host = |P: &str| s.get(..P.len()).filter(|H| H.eq_ignore_ascii_case(P)).map(|_| &s[P.len()..]);
	let Some(Rest) = Host(r"\\wsl.localhost\").or_else(|| Host(r"\\wsl$\")) else { return false };
	let Parts: Vec<&str> = Rest.split('\\').filter(|P| !P.is_empty()).collect();
	match Parts.as_slice() {
		[_, Top] => matches!(*Top, "proc" | "sys" | "dev"),
		[_, "mnt", Drive] => Drive.len() == 1 && Drive.as_bytes()[0].is_ascii_alphabetic(),
		_ => false,
	}

}

fn on_local_drive(Root: &Path) -> bool {

	use crate::drives::DriveKind;
	let s = Root.to_string_lossy();
	let mut c = s.strip_prefix(r"\\?\").unwrap_or(&s).chars();
	match (c.next(), c.next()) {
		(Some(L), Some(':')) if L.is_ascii_alphabetic() => matches!(crate::drives::kind_of(L), DriveKind::Fixed | DriveKind::Removable | DriveKind::RamDisk),
		_ => false,
	}

}

fn in_system_folder(Dir: &Path) -> bool {

	static ROOTS: OnceLock<Vec<String>> = OnceLock::new();
	let Roots = ROOTS.get_or_init(|| ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"].iter().filter_map(|V| std::env::var(V).ok()).filter(|R| R.len() > 3).collect());
	let s = Dir.to_string_lossy();
	let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
	Roots.iter().any(|R| s.get(..R.len()).is_some_and(|H| H.eq_ignore_ascii_case(R)) && matches!(s.as_bytes().get(R.len()), None | Some(b'\\')))

}

fn for_each_held(Dir: &Path, F: &mut impl FnMut(&WIN32_FIND_DATAW)) -> Option<Result<(), u32>> {

	use std::os::windows::fs::OpenOptionsExt;
	use std::os::windows::io::AsRawHandle;
	use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, FILETIME, GetLastError, HANDLE};
	use windows::Win32::Storage::FileSystem::{FILE_ID_EXTD_DIR_INFO, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo, GetFileInformationByHandleEx, SetFileTime};

	thread_local! {
		static BUF: std::cell::RefCell<Vec<u64>> = std::cell::RefCell::new(vec![0; 8 * 1024]);
	}
	let Folder = std::fs::OpenOptions::new().access_mode(1u32 | 0x100u32).share_mode(7).custom_flags(0x0200_0000u32).open(Dir).ok()?;
	let H = HANDLE(Folder.as_raw_handle());
	let Hold = FILETIME { dwLowDateTime: u32::MAX, dwHighDateTime: u32::MAX };
	unsafe { SetFileTime(H, None, Some(&Hold), None) }.ok()?;
	BUF.with_borrow_mut(|Buf| {
		let mut d = WIN32_FIND_DATAW::default();
		let mut Class = FileIdExtdDirectoryRestartInfo;
		loop {
			if unsafe { GetFileInformationByHandleEx(H, Class, Buf.as_mut_ptr().cast(), (Buf.len() * 8) as u32) }.is_err() {
				let E = unsafe { GetLastError() };
				return (Class == FileIdExtdDirectoryInfo).then_some(if E == ERROR_NO_MORE_FILES { Ok(()) } else { Err(E.0) });
			}
			Class = FileIdExtdDirectoryInfo;
			let Base = Buf.as_ptr().cast::<u8>();
			let mut Off = 0;
			loop {
				let E = unsafe { &*Base.add(Off).cast::<FILE_ID_EXTD_DIR_INFO>() };
				let Name = unsafe { std::slice::from_raw_parts(E.FileName.as_ptr(), E.FileNameLength as usize / 2) };
				let N = Name.len().min(d.cFileName.len() - 1);
				d.cFileName[..N].copy_from_slice(&Name[..N]);
				d.cFileName[N] = 0;
				d.dwFileAttributes = E.FileAttributes;
				d.dwReserved0 = E.ReparsePointTag;
				d.nFileSizeHigh = (E.EndOfFile >> 32) as u32;
				d.nFileSizeLow = E.EndOfFile as u32;
				F(&d);
				if E.NextEntryOffset == 0 {
					break;
				}
				Off += E.NextEntryOffset as usize;
			}
		}
	})

}

fn process(s: &Sched, Job: &Job, Dir: PathBuf) {

	let Slot = &Job.batch.slots[Job.i];
	if Job.batch.stop.load(Ordering::Relaxed) {
		let Left = Job.todo.lock().drain(..).count();
		if Slot.pending.fetch_sub(Left + 1, Ordering::AcqRel) == Left + 1 {
			finish(s, Job);
		}
		return;
	}
	if !Job.started.swap(true, Ordering::Relaxed) {
		if let Some(c) = shared_cache().get(&Job.root) {
			Slot.c.bytes.store(c.bytes, Ordering::Relaxed);
			Slot.c.files.store(c.files, Ordering::Relaxed);
			Slot.c.dirs.store(c.dirs, Ordering::Relaxed);
			Slot.c.allocated.store(c.allocated.unwrap_or(0), Ordering::Relaxed);
			let _ = Slot.cluster.set(c.allocated.map(|_| 1));
			let _ = Slot.mtime.set(dir_mtime(&Job.root));
			Slot.pending.store(0, Ordering::Release);
			finish(s, Job);
			return;
		}
		let _ = Slot.mtime.set(dir_mtime(&Job.root));
		Job.lane.get_or_init(|| lane_for(&Job.root));
		Job.hold.get_or_init(|| on_local_drive(&Job.root));
		let _ = Slot.cluster.set(cluster_size(&Job.root));
	}
	let Cluster = Slot.cluster.get().copied().flatten();
	let (mut Bytes, mut Files, mut Alloc) = (0u64, 0u64, 0u64);
	let mut Subdirs = Vec::new();
	let (mut ProbesLeft, mut CompactedHere) = (2u8, false);
	let mut Count = |d: &WIN32_FIND_DATAW| {
		let N = &d.cFileName;
		if N[0] == b'.' as u16 && (N[1] == 0 || (N[1] == b'.' as u16 && N[2] == 0)) {
			return;
		}
		let a = d.dwFileAttributes;
		let Tag = d.dwReserved0;
		if !counts_in_folder(a, Tag) {
			return;
		}
		if a & attrs::DIRECTORY != 0 {
			let Sub = Dir.join(from_wide(N));
			if !wsl_not_on_disk(&Sub) {
				Subdirs.push(Sub);
			}
		} else {
			let Size = ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64;
			Bytes += Size;
			Files += 1;
			if let Some(Cl) = Cluster {
				let path = || Dir.join(from_wide(N));
				let Held = if is_wof_file(a, Tag) {
					wof_held_bytes(&path(), Size).unwrap_or(Size)
				} else if a & (attrs::COMPRESSED | 0x200u32 | attrs::REPARSE_POINT) != 0 {
					crate::fileinfo::held_bytes(&path()).unwrap_or(Size)
				} else if Size > Cl && (CompactedHere || ProbesLeft > 0) {
					let Held = crate::fileinfo::held_bytes(&path()).map(|Held| Held.min(Size)).unwrap_or(Size);
					if Held < Size {
						CompactedHere = true;
					} else {
						ProbesLeft = ProbesLeft.saturating_sub(1);
					}
					Held
				} else {
					Size
				};
				Alloc += Held.div_ceil(Cl) * Cl;
			}
		}
	};
	let Held = if Job.hold.get().copied().unwrap_or(false) && !in_system_folder(&Dir) { for_each_held(&Dir, &mut Count) } else { None };
	let R = Held.unwrap_or_else(|| for_each_raw(&Dir, &mut Count));
	if let Err(Code) = R {
		log::debug!("foldersize: {} failed ({Code})", Dir.display());
	}
	Slot.c.bytes.fetch_add(Bytes, Ordering::Relaxed);
	Slot.c.files.fetch_add(Files, Ordering::Relaxed);
	Slot.c.dirs.fetch_add(Subdirs.len() as u64, Ordering::Relaxed);
	Slot.c.allocated.fetch_add(Alloc, Ordering::Relaxed);
	if !Subdirs.is_empty() {
		Slot.pending.fetch_add(Subdirs.len(), Ordering::AcqRel);
		let N = Subdirs.len();
		Job.todo.lock().extend(Subdirs);
		drop(s.jobs.lock());
		for _ in 0..N.min(8) {
			s.cv.notify_one();
		}
	}
	if Slot.pending.fetch_sub(1, Ordering::AcqRel) == 1 {
		finish(s, Job);
	}

}

#[derive(Default)]
struct Slot {
	c: Counters,
	pending: AtomicUsize,
	done: AtomicBool,
	cluster: OnceLock<Option<u64>>,
	mtime: OnceLock<Option<SystemTime>>,
	seed: Option<FolderSize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeState {
	Partial(u64),
	Provisional(FolderSize),
	Done(FolderSize),
}

pub struct SizeBatch {
	slots: Vec<Slot>,
	stop: AtomicBool,
}

impl SizeBatch {
	pub fn start(Dirs: Vec<PathBuf>) -> Arc<Self> {

		let B = Arc::new(SizeBatch { slots: Dirs.iter().map(|d| Slot { seed: shared_cache().provisional(d), ..Default::default() }).collect(), stop: AtomicBool::new(false) });
		let s = sched();
		let mut Jobs = s.jobs.lock();
		for (I, Dir) in Dirs.into_iter().enumerate() {
			B.slots[I].pending.store(1, Ordering::Relaxed);
			Jobs.push(Arc::new(Job { batch: B.clone(), i: I, root: Dir.clone(), todo: Mutex::new(vec![Dir]), started: AtomicBool::new(false), lane: OnceLock::new(), hold: OnceLock::new() }));
		}
		drop(Jobs);
		s.cv.notify_all();
		B

	}

	pub fn len(&self) -> usize {
		self.slots.len()
	}

	pub fn is_empty(&self) -> bool {
		self.slots.is_empty()
	}

	pub fn state(&self, I: usize) -> SizeState {

		let s = &self.slots[I];
		if s.done.load(Ordering::Acquire) {
			SizeState::Done(s.c.snapshot(s.cluster.get().copied().flatten().is_some()))
		} else if let Some(Seed) = s.seed {
			SizeState::Provisional(Seed)
		} else {
			SizeState::Partial(s.c.bytes.load(Ordering::Relaxed))
		}

	}

	pub fn totals(&self, I: usize) -> FolderSize {

		let s = &self.slots[I];
		s.c.snapshot(s.cluster.get().copied().flatten().is_some())

	}

	pub fn finished(&self) -> bool {
		self.slots.iter().all(|s| s.done.load(Ordering::Acquire))
	}

	pub fn cancel(&self) {
		self.stop.store(true, Ordering::Relaxed);
	}
}

pub fn folder_size(
	Dir: &Path,
	cancelled: &dyn Fn() -> bool,
	Progress: &mut dyn FnMut(&FolderSize),
) -> anyhow::Result<FolderSize> {

	anyhow::ensure!(Dir.is_dir(), crate::tr::tr("Klasör bulunamadı: {path}").replace("{path}", &Dir.display().to_string()));
	shared_cache().invalidate(Dir);
	let B = SizeBatch::start(vec![Dir.to_path_buf()]);
	let mut Since = std::time::Instant::now();
	while !B.finished() {
		if cancelled() {
			B.cancel();
			return Err(Cancelled.into());
		}
		std::thread::sleep(Duration::from_millis(5));
		if Since.elapsed() >= Duration::from_millis(100) {
			Since = std::time::Instant::now();
			Progress(&B.totals(0));
		}
	}
	let Total = B.totals(0);
	Progress(&Total);
	Ok(Total)

}

struct CacheEntry {
	mtime: Option<SystemTime>,
	size: FolderSize,
	seq: u64,
	provisional: bool,
}

pub const PERSIST_LIMIT: usize = 20_000;

const SAVE_DELAY: Duration = Duration::from_secs(3);

pub struct FolderSizeCache {
	map: Mutex<HashMap<String, CacheEntry>>,
	seq: AtomicU64,
	capacity: usize,
	dirty: Mutex<bool>,
	dirty_cv: Condvar,
}

impl Default for FolderSizeCache {
	fn default() -> Self {
		Self::new(PERSIST_LIMIT)
	}
}

fn key(Dir: &Path) -> String {
	Dir.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

fn dir_mtime(Dir: &Path) -> Option<SystemTime> {
	std::fs::metadata(Dir).and_then(|M| M.modified()).ok()
}

impl FolderSizeCache {
	pub fn new(Capacity: usize) -> Self {
		Self { map: Mutex::new(HashMap::new()), seq: AtomicU64::new(1), capacity: Capacity.max(16), dirty: Mutex::new(false), dirty_cv: Condvar::new() }
	}

	fn mark_dirty(&self) {

		*self.dirty.lock() = true;
		self.dirty_cv.notify_one();

	}

	pub fn get(&self, Dir: &Path) -> Option<FolderSize> {

		let Mtime = dir_mtime(Dir)?;
		let Map = self.map.lock();
		let E = Map.get(&key(Dir))?;
		(!E.provisional && E.mtime == Some(Mtime)).then_some(E.size)

	}

	pub fn provisional(&self, Dir: &Path) -> Option<FolderSize> {

		let Map = self.map.lock();
		Map.get(&key(Dir)).filter(|E| E.provisional).map(|E| E.size)

	}

	pub fn insert(&self, Dir: &Path, Size: FolderSize) {
		self.insert_at(Dir, Size, dir_mtime(Dir));
	}

	fn insert_at(&self, Dir: &Path, Size: FolderSize, Mtime: Option<SystemTime>) {

		{
			let mut Map = self.map.lock();
			if Map.len() >= self.capacity {
				let mut Seqs: Vec<u64> = Map.values().map(|E| E.seq).collect();
				Seqs.sort_unstable();
				let Cut = Seqs[Seqs.len() / 2];
				Map.retain(|_, E| E.seq > Cut);
			}
			Map.insert(key(Dir), CacheEntry { mtime: Mtime, size: Size, seq: self.seq.fetch_add(1, Ordering::Relaxed), provisional: false });
		}
		self.mark_dirty();

	}

	pub fn invalidate(&self, Dir: &Path) {

		let K = key(Dir);
		let Prefix = format!("{K}\\");
		self.map.lock().retain(|P, _| *P != K && !P.starts_with(&Prefix));
		self.mark_dirty();

	}

	pub fn invalidate_up(&self, Dir: &Path) {

		let K = key(Dir);
		let Prefix = format!("{K}\\");
		let Above: Vec<String> = Dir.ancestors().skip(1).map(key).collect();
		self.map.lock().retain(|P, _| *P != K && !P.starts_with(&Prefix) && !Above.contains(P));
		self.mark_dirty();

	}

	pub fn clear(&self) {

		self.map.lock().clear();
		self.mark_dirty();

	}

	pub fn get_or_compute(
		&self,
		Dir: &Path,
		cancelled: &dyn Fn() -> bool,
		Progress: &mut dyn FnMut(&FolderSize),
	) -> anyhow::Result<FolderSize> {

		if let Some(s) = self.get(Dir) {
			Progress(&s);
			return Ok(s);
		}
		let Before = dir_mtime(Dir);
		let Size = folder_size(Dir, cancelled, Progress)?;
		self.insert_at(Dir, Size, Before);
		Ok(Size)

	}

	pub fn save_to(&self, path: &Path, Limit: usize) -> std::io::Result<()> {

		let mut Rows: Vec<(u64, String, FolderSize)> = {
			let Map = self.map.lock();
			Map.iter().map(|(K, E)| (E.seq, K.clone(), E.size)).collect()
		};
		Rows.sort_unstable_by_key(|R| R.0);
		let Skip = Rows.len().saturating_sub(Limit);
		let Rows = &Rows[Skip..];
		let mut Buf = Vec::with_capacity(16 + Rows.len() * 64);
		Buf.extend_from_slice(FILE_MAGIC);
		Buf.extend_from_slice(&(Rows.len() as u32).to_le_bytes());
		for (_, K, s) in Rows {
			let Kb = K.as_bytes();
			let N = Kb.len().min(u16::MAX as usize);
			Buf.extend_from_slice(&(N as u16).to_le_bytes());
			Buf.extend_from_slice(&Kb[..N]);
			for V in [s.bytes, s.files, s.dirs, s.allocated.unwrap_or(NO_ALLOC)] {
				Buf.extend_from_slice(&V.to_le_bytes());
			}
		}
		let Sum = fnv1a(&Buf);
		Buf.extend_from_slice(&Sum.to_le_bytes());
		if let Some(Dir) = path.parent() {
			std::fs::create_dir_all(Dir)?;
		}
		let Tmp = path.with_extension("tmp");
		std::fs::write(&Tmp, &Buf)?;
		std::fs::rename(&Tmp, path).inspect_err(|_| {
			let _ = std::fs::remove_file(&Tmp);
		})

	}

	pub fn load_from(&self, path: &Path) -> usize {

		let Ok(Data) = std::fs::read(path) else { return 0 };
		let Some(Rows) = parse_file(&Data) else {
			log::debug!("foldersize: ignoring unreadable cache file {}", path.display());
			return 0;
		};
		let mut Map = self.map.lock();
		let mut Taken = 0;
		let Skip = Rows.len().saturating_sub(self.capacity.saturating_sub(Map.len()));
		for (K, Size) in Rows.into_iter().skip(Skip) {
			if let std::collections::hash_map::Entry::Vacant(V) = Map.entry(K) {
				V.insert(CacheEntry { mtime: None, size: Size, seq: 0, provisional: true });
				Taken += 1;
			}
		}
		Taken

	}

	pub fn persist(&'static self, path: PathBuf) {
		self.persist_with(path, SAVE_DELAY, PERSIST_LIMIT);
	}

	fn persist_with(&'static self, path: PathBuf, Delay: Duration, Limit: usize) {
		let _ = std::thread::Builder::new().name("fw-dirsize-save".into()).spawn(move || {
			unsafe {
				let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
			}
			let N = self.load_from(&path);
			log::debug!("foldersize: {N} remembered sizes from {}", path.display());
			loop {
				{
					let mut d = self.dirty.lock();
					while !*d {
						self.dirty_cv.wait(&mut d);
					}
				}
				std::thread::sleep(Delay);
				*self.dirty.lock() = false;
				if let Err(E) = self.save_to(&path, Limit) {
					log::debug!("foldersize: could not write {}: {E}", path.display());
				}
			}
		});
	}
}

const FILE_MAGIC: &[u8; 8] = b"FWSIZE\x00\x01";
const NO_ALLOC: u64 = u64::MAX;

fn fnv1a(B: &[u8]) -> u64 {
	B.iter().fold(0xcbf29ce484222325, |H, &X| (H ^ X as u64).wrapping_mul(0x100000001b3))
}

fn parse_file(Data: &[u8]) -> Option<Vec<(String, FolderSize)>> {

	let BodyLen = Data.len().checked_sub(8)?;
	let (Body, Sum) = Data.split_at(BodyLen);
	if u64::from_le_bytes(Sum.try_into().ok()?) != fnv1a(Body) || Body.get(..8)? != FILE_MAGIC {
		return None;
	}
	let Count = u32::from_le_bytes(Body.get(8..12)?.try_into().ok()?) as usize;
	let mut At: usize = 12;
	let mut take = |N: usize| -> Option<&[u8]> {
		let R = Body.get(At..At.checked_add(N)?)?;
		At += N;
		Some(R)
	};
	let mut Rows = Vec::with_capacity(Count.min(Body.len() / 34));
	for _ in 0..Count {
		let N = u16::from_le_bytes(take(2)?.try_into().ok()?) as usize;
		let K = String::from_utf8(take(N)?.to_vec()).ok()?;
		let mut V = [0u64; 4];
		for X in &mut V {
			*X = u64::from_le_bytes(take(8)?.try_into().ok()?);
		}
		Rows.push((K, FolderSize { bytes: V[0], files: V[1], dirs: V[2], allocated: (V[3] != NO_ALLOC).then_some(V[3]) }));
	}
	(At == Body.len()).then_some(Rows)

}

#[cfg(test)]
mod tests {
	use std::time::Instant;

	use super::*;

	#[test]
	fn full_lanes_are_passed_over() {

		let B = Arc::new(SizeBatch { slots: vec![Slot::default(), Slot::default()], stop: AtomicBool::new(false) });
		let Job = |I: usize, Dirs: &[&str], Lane: Option<Arc<Lane>>| {
			let J = Job {
				batch: B.clone(),
				i: I,
				root: PathBuf::from(Dirs[0]),
				todo: Mutex::new(Dirs.iter().map(PathBuf::from).collect()),
				started: AtomicBool::new(true),
				lane: OnceLock::new(),
				hold: OnceLock::new(),
			};
			let _ = J.lane.set(Lane);
			Arc::new(J)
		};
		let Hdd = Arc::new(Lane { busy: AtomicUsize::new(0), cap: 2 });
		let Jobs = vec![Job(0, &["D:\\a", "D:\\a\\1", "D:\\a\\2"], Some(Hdd.clone())), Job(1, &["C:\\b", "C:\\b\\1"], None)];
		let (_, D1, L1) = pick(&Jobs, 0).unwrap();
		let (_, D2, L2) = pick(&Jobs, 0).unwrap();
		assert!(D1.starts_with("D:\\a") && D2.starts_with("D:\\a"));
		assert!(L1.is_some() && L2.is_some());
		assert_eq!(Hdd.busy.load(Ordering::Relaxed), 2);
		let (J, D3, L3) = pick(&Jobs, 0).unwrap();
		assert_eq!(J.i, 1);
		assert!(D3.starts_with("C:\\b") && L3.is_none());
		Hdd.busy.fetch_sub(1, Ordering::AcqRel);
		let (J, _, _) = pick(&Jobs, 0).unwrap();
		assert_eq!(J.i, 0);

	}

	fn tree(Tag: &str) -> PathBuf {

		let Root = std::env::temp_dir().join(format!("fw-fsize-{Tag}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(Root.join("a/b")).unwrap();
		std::fs::create_dir_all(Root.join("empty")).unwrap();
		std::fs::write(Root.join("x.bin"), vec![1u8; 1000]).unwrap();
		std::fs::write(Root.join("a/y.bin"), vec![2u8; 5000]).unwrap();
		std::fs::write(Root.join("a/b/z.bin"), vec![3u8; 70_000]).unwrap();
		Root

	}

	#[test]
	fn sums_tree() {

		let Root = tree("sum");
		let s = folder_size(&Root, &|| false, &mut |_| {}).unwrap();
		assert_eq!((s.bytes, s.files, s.dirs), (76_000, 3, 3));
		let Alloc = s.allocated.expect("cluster size");
		assert!(Alloc >= s.bytes && Alloc < s.bytes + 3 * 64 * 1024);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn measuring_leaves_last_access_alone() {

		use std::os::windows::fs::OpenOptionsExt;
		let Root = tree("atime");
		let Old = std::time::UNIX_EPOCH + Duration::from_secs(1_577_836_800);
		let Dirs = [Root.clone(), Root.join("a"), Root.join("a/b"), Root.join("empty")];
		for d in &Dirs {
			let F = std::fs::OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(d).unwrap();
			F.set_times(std::fs::FileTimes::new().set_accessed(Old)).unwrap();
		}
		let s = folder_size(&Root, &|| false, &mut |_| {}).unwrap();
		assert_eq!((s.bytes, s.files, s.dirs), (76_000, 3, 3));
		for d in &Dirs {
			assert_eq!(std::fs::metadata(d).unwrap().accessed().unwrap(), Old, "{}", d.display());
		}
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn system_folders_are_read_the_plain_way() {

		let Windows = std::env::var("SystemRoot").unwrap();
		let Programs = std::env::var("ProgramFiles").unwrap();
		for P in [Windows.clone(), Windows.to_uppercase(), format!(r"{Windows}\System32"), format!(r"\\?\{Programs}\Common Files")] {
			assert!(in_system_folder(Path::new(&P)), "{P}");
		}
		for P in [format!("{Windows}.old"), format!("{Programs} 2"), Windows[..3].to_string(), r"D:\Windows\x".into(), r"\\nas\media".into()] {
			assert!(!in_system_folder(Path::new(&P)), "{P}");
		}

	}

	#[test]
	fn held_listing_matches_the_plain_one() {

		let Root = tree("held");
		for I in 0..900 {
			std::fs::write(Root.join(format!("a file with a fairly long name, çğü {I:04}.txt")), vec![0u8; I]).unwrap();
		}
		let Read = |Held: bool| {
			let mut Out = Vec::new();
			let mut F = |d: &WIN32_FIND_DATAW| {
				let Tag = if d.dwFileAttributes & attrs::REPARSE_POINT != 0 { d.dwReserved0 } else { 0 };
				Out.push((from_wide(&d.cFileName), d.dwFileAttributes, Tag, d.nFileSizeHigh, d.nFileSizeLow));
			};
			if Held { for_each_held(&Root, &mut F).expect("held").unwrap() } else { for_each_raw(&Root, &mut F).unwrap() }
			Out.sort();
			Out
		};
		assert_eq!(Read(true), Read(false));
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn a_compressed_file_counts_what_it_holds_on_the_disk() {

		let Root = std::env::temp_dir().join(format!("fw-fsize-compressed-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&Root).unwrap();
		let F = Root.join("zeros.bin");
		std::fs::write(&F, vec![0u8; 4 << 20]).unwrap();
		let IsOk = std::process::Command::new("compact").args(["/c", "/q"]).arg(&F).output().map(|O| O.status.success()).unwrap_or(false);
		let Held = crate::fileinfo::held_bytes(&F).unwrap();
		if IsOk && Held < 4 << 20 {
			let s = folder_size(&Root, &|| false, &mut |_| {}).unwrap();
			assert_eq!(s.bytes, 4 << 20);
			assert!(s.allocated.unwrap() < 1 << 20, "{:?}", s.allocated);
		}
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn a_wof_file_counts_and_other_reparse_points_do_not() {

		assert!(counts_in_folder(0, 0));
		assert!(counts_in_folder(attrs::DIRECTORY, 0));
		assert!(counts_in_folder(attrs::REPARSE_POINT, 0x8000_0017u32));
		assert!(!counts_in_folder(attrs::REPARSE_POINT | attrs::DIRECTORY, 0x8000_0017u32));
		for Tag in [0xA000_0003, 0xA000_000C, 0x9000_001A, 0x8000_0013, 0] {
			assert!(!counts_in_folder(attrs::REPARSE_POINT, Tag), "{Tag:#x}");
		}

	}

	#[test]
	fn a_compact_exe_file_counts_in_its_folder() {

		use std::os::windows::fs::MetadataExt;
		let Root = std::env::temp_dir().join(format!("fw-fsize-wof-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		std::fs::create_dir_all(&Root).unwrap();
		let F = Root.join("zeros.bin");
		std::fs::write(&F, vec![0u8; 4 << 20]).unwrap();
		let IsOk = std::process::Command::new("compact").args(["/c", "/q", "/exe:lzx"]).arg(&F).output().map(|O| O.status.success()).unwrap_or(false);
		let Held = crate::fileinfo::held_bytes(&F).unwrap_or(4 << 20);
		let Stream = crate::fileinfo::streams(&F).into_iter().find(|(Name, _)| Name == "WofCompressedData").map(|(_, Bytes)| Bytes);
		let Compressed = Stream.is_some_and(|Bytes| Bytes > 0 && Bytes < 1 << 20) || (Held > 0 && Held < 1 << 20);
		if IsOk && Compressed {
			let s = folder_size(&Root, &|| false, &mut |_| {}).unwrap();
			assert_eq!((s.bytes, s.files), (4 << 20, 1));
			let FileAttrs = std::fs::symlink_metadata(&F).map(|M| M.file_attributes()).unwrap_or(0);
			let (mut FindAttrs, mut FindTag) = (0, 0);
			let _ = crate::search::for_each_raw(&Root, |d| {
				if from_wide(&d.cFileName) == "zeros.bin" {
					FindAttrs = d.dwFileAttributes;
					FindTag = d.dwReserved0;
				}
			});
			let mut DirectPath = F.as_os_str().to_owned();
			DirectPath.push(":WofCompressedData:$DATA");
			let Direct = std::fs::metadata(PathBuf::from(DirectPath)).ok().map(|M| M.len());
			assert!(s.allocated.unwrap() > 0 && s.allocated.unwrap() < 1 << 20, "allocated {:?} held {} stream {:?} attrs {:#x} find attrs {:#x} find tag {:#x} direct {:?}", s.allocated, Held, Stream, FileAttrs, FindAttrs, FindTag, Direct);
		}
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn a_wsl_distributions_kernel_views_and_windows_drives_are_not_measured() {

		let No = |P: &str| super::wsl_not_on_disk(Path::new(P));
		for P in [r"\\wsl.localhost\docker-desktop\proc", r"\\wsl$\Ubuntu\sys", r"\\WSL.LOCALHOST\Ubuntu\dev", r"\\wsl.localhost\Ubuntu\mnt\c"] {
			assert!(No(P), "{P}");
		}
		for P in [
			r"\\wsl.localhost\Ubuntu\home",
			r"\\wsl.localhost\Ubuntu\home\proc",
			r"\\wsl.localhost\Ubuntu\mnt\backup",
			r"\\wsl.localhost\Ubuntu\Proc",
			r"\\wsl.localhost\proc",
			r"C:\proc",
			r"\\server\share\proc",
		] {
			assert!(!No(P), "{P}");
		}

	}

	#[test]
	fn skips_reparse_points() {

		let Root = tree("junc");
		let Target = tree("junc-target");
		let Link = Root.join("link");
		let IsOk = std::process::Command::new("cmd")
			.args(["/C", "mklink", "/J"])
			.arg(&Link)
			.arg(&Target)
			.output()
			.map(|O| O.status.success())
			.unwrap_or(false);
		let s = folder_size(&Root, &|| false, &mut |_| {}).unwrap();
		assert_eq!((s.bytes, s.files, s.dirs), (76_000, 3, 3), "junction was followed (created: {IsOk})");
		if IsOk {
			let _ = std::fs::remove_dir(&Link);
		}
		std::fs::remove_dir_all(&Root).unwrap();
		std::fs::remove_dir_all(&Target).unwrap();

	}

	#[test]
	fn cancel_and_missing() {

		let Root = tree("cancel");
		let E = folder_size(&Root, &|| true, &mut |_| {}).unwrap_err();
		assert!(E.downcast_ref::<Cancelled>().is_some());
		assert!(folder_size(Path::new(r"C:\definitely\not\here\rf"), &|| false, &mut |_| {}).is_err());
		std::fs::remove_dir_all(&Root).unwrap();

	}

	fn wait(B: &SizeBatch) {

		let T = Instant::now();
		while !B.finished() {
			assert!(T.elapsed() < Duration::from_secs(10), "batch did not finish");
			std::thread::sleep(Duration::from_millis(2));
		}

	}

	#[test]
	fn batch_sizes_each_folder_and_fills_the_cache() {

		let (R1, R2) = (tree("batch1"), tree("batch2"));
		std::fs::write(R2.join("extra.bin"), vec![0u8; 24_000]).unwrap();
		let Missing = PathBuf::from(r"C:\definitely\not\here\rf");
		let B = SizeBatch::start(vec![R1.clone(), R2.clone(), R1.join("empty"), Missing]);
		wait(&B);
		let Bytes = |I| match B.state(I) {
			SizeState::Done(s) => (s.bytes, s.files, s.dirs),
			s => panic!("{s:?}"),
		};
		assert_eq!(Bytes(0), (76_000, 3, 3));
		assert_eq!(Bytes(1), (100_000, 4, 3));
		assert_eq!(Bytes(2), (0, 0, 0));
		assert_eq!(Bytes(3), (0, 0, 0));
		assert_eq!(shared_cache().get(&R2).map(|s| s.bytes), Some(100_000));
		let B2 = SizeBatch::start(vec![R2.clone()]);
		wait(&B2);
		assert!(matches!(B2.state(0), SizeState::Done(s) if s.bytes == 100_000 && s.allocated.is_some()));
		shared_cache().invalidate(&R1);
		shared_cache().invalidate(&R2);
		std::fs::remove_dir_all(&R1).unwrap();
		std::fs::remove_dir_all(&R2).unwrap();

	}

	#[test]
	fn small_folder_is_not_held_back_by_a_big_one() {

		let Big = std::env::temp_dir().join(format!("fw-fsize-big-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Big);
		for I in 0..400 {
			std::fs::create_dir_all(Big.join(format!("d{I}/e/f"))).unwrap();
			std::fs::write(Big.join(format!("d{I}/e/f/x")), b"1").unwrap();
		}
		let Small = tree("small");
		let B1 = SizeBatch::start(vec![Big.clone()]);
		let B2 = SizeBatch::start(vec![Small.clone()]);
		wait(&B2);
		let BigDoneFirst = B1.finished();
		wait(&B1);
		assert!(matches!(B2.state(0), SizeState::Done(s) if s.bytes == 76_000));
		assert!(matches!(B1.state(0), SizeState::Done(s) if s.bytes == 400 && s.dirs == 1200));
		assert!(!BigDoneFirst, "the small folder waited for the big one");
		shared_cache().invalidate(&Big);
		shared_cache().invalidate(&Small);
		std::fs::remove_dir_all(&Big).unwrap();
		std::fs::remove_dir_all(&Small).unwrap();

	}

	#[test]
	fn cancelled_batch_finishes_without_caching() {

		let R = tree("batchcancel");
		let B = SizeBatch::start(vec![R.clone()]);
		B.cancel();
		wait(&B);
		if shared_cache().get(&R).is_none() {
			assert!(matches!(B.state(0), SizeState::Done(_)));
		}
		shared_cache().invalidate(&R);
		std::fs::remove_dir_all(&R).unwrap();

	}

	#[test]
	fn a_change_deep_inside_forgets_the_folders_above_but_not_beside() {

		let Root = tree("cache-up");
		let Cache = FolderSizeCache::default();
		for d in [Root.clone(), Root.join("a"), Root.join("a/b")] {
			Cache.get_or_compute(&d, &|| false, &mut |_| {}).unwrap();
		}
		let Beside = Root.join("beside");
		std::fs::create_dir_all(&Beside).unwrap();
		Cache.get_or_compute(&Beside, &|| false, &mut |_| {}).unwrap();
		Cache.invalidate_up(&Root.join("a").join("b"));
		assert!(Cache.get(&Root.join("a").join("b")).is_none(), "the folder itself");
		assert!(Cache.get(&Root.join("a")).is_none(), "its parent");
		assert!(Cache.get(&Root).is_none(), "further up");
		assert!(Cache.get(&Beside).is_some(), "a folder beside them keeps its size");

	}

	#[test]
	fn cache_hits_and_invalidates() {

		let Root = tree("cache");
		let Cache = FolderSizeCache::default();
		assert!(Cache.get(&Root).is_none());
		let S1 = Cache.get_or_compute(&Root, &|| false, &mut |_| {}).unwrap();
		assert_eq!(S1.bytes, 76_000);
		assert_eq!(Cache.get(&Root), Some(S1));

		std::fs::write(Root.join("a/b/z2.bin"), vec![0u8; 10]).unwrap();
		assert_eq!(Cache.get(&Root).unwrap().bytes, 76_000);
		Cache.invalidate(&Root);
		assert!(Cache.get(&Root).is_none());

		let S2 = Cache.get_or_compute(&Root, &|| false, &mut |_| {}).unwrap();
		assert_eq!(S2.bytes, 76_010);
		std::thread::sleep(Duration::from_millis(50));
		std::fs::write(Root.join("new.txt"), b"hello").unwrap();
		assert!(Cache.get(&Root).is_none());
		assert_eq!(Cache.get_or_compute(&Root, &|| false, &mut |_| {}).unwrap().bytes, 76_015);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	fn fs(Bytes: u64) -> FolderSize {
		FolderSize { bytes: Bytes, files: 2, dirs: 1, allocated: Some(Bytes + 100) }
	}

	fn temp_file(Tag: &str) -> PathBuf {

		let d = std::env::temp_dir().join(format!("fw-fsize-file-{Tag}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&d);
		std::fs::create_dir_all(&d).unwrap();
		d.join("foldersizes.bin")

	}

	#[test]
	fn cache_file_round_trip() {

		let path = temp_file("rt");
		let a = FolderSizeCache::default();
		a.insert_at(Path::new(r"C:\Data\One"), fs(10), None);
		a.insert_at(Path::new(r"C:\Data\Two\"), FolderSize { allocated: None, ..fs(20) }, None);
		a.save_to(&path, 100).unwrap();
		assert!(!path.with_extension("tmp").exists(), "temporary file left behind");
		let B = FolderSizeCache::default();
		assert_eq!(B.load_from(&path), 2);
		assert_eq!(B.provisional(Path::new(r"c:\data\one")), Some(fs(10)));
		assert_eq!(B.provisional(Path::new(r"C:\Data\Two")).map(|s| s.allocated), Some(None));
		assert!(B.get(Path::new(r"C:\Data\One")).is_none());
		let _ = std::fs::remove_dir_all(path.parent().unwrap());

	}

	#[test]
	fn bad_cache_files_are_ignored() {

		let path = temp_file("bad");
		let a = FolderSizeCache::default();
		a.insert_at(Path::new(r"C:\x"), fs(1), None);
		a.insert_at(Path::new(r"C:\y"), fs(2), None);
		a.save_to(&path, 100).unwrap();
		let Good = std::fs::read(&path).unwrap();
		let Load = |Bytes: &[u8]| {
			std::fs::write(&path, Bytes).unwrap();
			FolderSizeCache::default().load_from(&path)
		};
		assert_eq!(Load(&Good), 2);
		assert_eq!(Load(&Good[..Good.len() - 5]), 0, "truncated");
		assert_eq!(Load(&Good[..10]), 0, "cut in the header");
		let mut Flipped = Good.clone();
		Flipped[20] ^= 0xFF;
		assert_eq!(Load(&Flipped), 0, "corrupt");
		assert_eq!(Load(b"hello, this is not a cache file"), 0, "foreign");
		assert_eq!(Load(&[]), 0, "empty");
		let mut Lie = Good[..12].to_vec();
		Lie[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
		let Sum = fnv1a(&Lie);
		Lie.extend_from_slice(&Sum.to_le_bytes());
		assert_eq!(Load(&Lie), 0, "lying count");
		assert_eq!(FolderSizeCache::default().load_from(&path.with_file_name("missing.bin")), 0);
		let _ = std::fs::remove_dir_all(path.parent().unwrap());

	}

	#[test]
	fn cache_file_keeps_the_most_recent() {

		let path = temp_file("bound");
		let a = FolderSizeCache::default();
		for I in 0..50u64 {
			a.insert_at(Path::new(&format!(r"C:\f{I}")), fs(I), None);
		}
		a.save_to(&path, 20).unwrap();
		let B = FolderSizeCache::default();
		assert_eq!(B.load_from(&path), 20);
		assert!(B.provisional(Path::new(r"C:\f29")).is_none());
		assert!(B.provisional(Path::new(r"C:\f30")).is_some());
		assert!(B.provisional(Path::new(r"C:\f49")).is_some());
		let Small = FolderSizeCache::new(16);
		assert_eq!(Small.load_from(&path), 16);
		assert!(Small.provisional(Path::new(r"C:\f49")).is_some() && Small.provisional(Path::new(r"C:\f33")).is_none());
		let _ = std::fs::remove_dir_all(path.parent().unwrap());

	}

	#[test]
	fn provisional_value_is_replaced_by_a_fresh_measurement() {

		let Root = tree("prov");
		let path = temp_file("prov");
		let a = FolderSizeCache::default();
		let S1 = a.get_or_compute(&Root, &|| false, &mut |_| {}).unwrap();
		assert_eq!(S1.bytes, 76_000);
		a.save_to(&path, 100).unwrap();
		std::fs::write(Root.join("a/b/z2.bin"), vec![0u8; 500]).unwrap();

		let Fresh = shared_cache();
		Fresh.invalidate(&Root);
		assert!(Fresh.load_from(&path) >= 1);
		assert_eq!(Fresh.provisional(&Root).map(|s| s.bytes), Some(76_000));
		assert!(Fresh.get(&Root).is_none(), "a remembered value must not pass as measured");

		let B = SizeBatch::start(vec![Root.clone()]);
		assert!(matches!(B.state(0), SizeState::Provisional(s) if s.bytes == 76_000) || matches!(B.state(0), SizeState::Done(_)));
		wait(&B);
		assert!(matches!(B.state(0), SizeState::Done(s) if s.bytes == 76_500));
		assert!(Fresh.provisional(&Root).is_none());
		assert_eq!(Fresh.get(&Root).map(|s| s.bytes), Some(76_500));
		Fresh.invalidate(&Root);
		std::fs::remove_dir_all(&Root).unwrap();
		let _ = std::fs::remove_dir_all(path.parent().unwrap());

	}

	#[test]
	fn changes_are_written_in_the_background() {

		let path = temp_file("bg");
		let Cache: &'static FolderSizeCache = Box::leak(Box::default());
		Cache.persist_with(path.clone(), Duration::from_millis(50), 100);
		for I in 0..5u64 {
			Cache.insert_at(Path::new(&format!(r"C:\bg{I}")), fs(I), None);
		}
		let T = Instant::now();
		while !path.exists() {
			assert!(T.elapsed() < Duration::from_secs(5), "cache file was not written");
			std::thread::sleep(Duration::from_millis(10));
		}
		std::thread::sleep(Duration::from_millis(150));
		assert_eq!(FolderSizeCache::default().load_from(&path), 5);
		let _ = std::fs::remove_dir_all(path.parent().unwrap());

	}
}

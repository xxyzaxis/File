use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use parking_lot::{Condvar, Mutex};

const NONE: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Metric {
	#[default]
	Logical,
	OnDisk,
}

#[derive(Default)]
pub struct Progress {
	pub entries: AtomicU64,
	pub bytes: AtomicU64,
}

#[derive(Clone)]
pub struct DiskTree {
	root: PathBuf,
	parent: Vec<u32>,
	name_off: Vec<u32>,
	name_len: Vec<u16>,
	size: Vec<u64>,
	alloc: Vec<u64>,
	slot: Vec<u32>,
	dir_files: Vec<u32>,
	dir_first: Vec<u32>,
	dir_count: Vec<u32>,
	flags: Vec<u8>,
	names: Vec<u8>,
	skipped: u32,
	cancelled: bool,
}

struct Chunk {
	base: u32,
	parent: u32,
	names: Vec<u8>,
	lens: Vec<u16>,
	sizes: Vec<u64>,
	allocs: Vec<u64>,
	flags: Vec<u8>,
}

struct Queue {
	todo: Vec<(PathBuf, u32)>,
	busy: usize,
}

struct Build<'a> {
	dev: u64,
	queue: Mutex<Queue>,
	wake: Condvar,
	next: AtomicU32,
	chunks: Mutex<Vec<Chunk>>,
	cancel: &'a AtomicBool,
	progress: &'a Progress,
	skipped: AtomicU32,
}

impl Build<'_> {
	fn worker(&self) {

		unsafe {
			let Tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
			libc::setpriority(libc::PRIO_PROCESS, Tid, 10);
		}
		loop {
			let (Dir, Id) = {
				let mut Q = self.queue.lock();
				loop {
					if let Some(Job) = Q.todo.pop() {
						Q.busy += 1;
						break Job;
					}
					if Q.busy == 0 {
						return;
					}
					self.wake.wait(&mut Q);
				}
			};
			let Subs = self.list(&Dir, Id);
			let mut Q = self.queue.lock();
			Q.busy -= 1;
			let More = !Subs.is_empty();
			Q.todo.extend(Subs);
			if More || Q.busy == 0 {
				self.wake.notify_all();
			}
		}

	}

	fn list(&self, Dir: &Path, Id: u32) -> Vec<(PathBuf, u32)> {

		if self.cancel.load(Ordering::Relaxed) {
			return Vec::new();
		}
		let Ok(Read) = std::fs::read_dir(Dir) else {
			self.skipped.fetch_add(1, Ordering::Relaxed);
			return Vec::new();
		};
		let (mut Names, mut Lens, mut Sizes, mut Allocs, mut Flags, mut Subs) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
		let mut Bytes = 0u64;
		for Entry in Read.flatten() {
			let Ok(Md) = Entry.metadata() else { continue };
			let Kind = Md.file_type();
			if Kind.is_symlink() {
				continue;
			}
			let IsDir = Kind.is_dir();
			if IsDir && Md.dev() != self.dev {
				continue;
			}
			let Name = Entry.file_name();
			let Name = &Name.as_bytes()[..Name.len().min(u16::MAX as usize)];
			let (Size, Alloc) = if IsDir { (0, 0) } else { (Md.len(), Md.blocks().saturating_mul(512)) };
			if IsDir {
				Subs.push((Flags.len() as u32, Entry.path()));
			}
			Lens.push(Name.len() as u16);
			Names.extend_from_slice(Name);
			Sizes.push(Size);
			Allocs.push(Alloc);
			Flags.push(if IsDir { 1u8 } else { 0 });
			Bytes += Size;
		}
		if Lens.is_empty() {
			return Vec::new();
		}
		self.progress.entries.fetch_add(Lens.len() as u64, Ordering::Relaxed);
		self.progress.bytes.fetch_add(Bytes, Ordering::Relaxed);
		let Base = self.next.fetch_add(Lens.len() as u32, Ordering::Relaxed);
		self.chunks.lock().push(Chunk { base: Base, parent: Id, names: Names, lens: Lens, sizes: Sizes, allocs: Allocs, flags: Flags });
		Subs.into_iter().map(|(K, path)| (path, Base + K)).collect()

	}
}

impl DiskTree {
	pub fn build(Root: &Path, Cancel: &AtomicBool, Progress: &Progress) -> DiskTree {

		let B = Build {
			dev: std::fs::metadata(Root).map_or(0, |M| M.dev()),
			queue: Mutex::new(Queue { todo: vec![(Root.to_path_buf(), 0)], busy: 0 }),
			wake: Condvar::new(),
			next: AtomicU32::new(1),
			chunks: Mutex::new(Vec::new()),
			cancel: Cancel,
			progress: Progress,
			skipped: AtomicU32::new(0),
		};
		let Threads = std::thread::available_parallelism().map_or(4, |N| N.get()).clamp(4, 8);
		std::thread::scope(|S| {
			for I in 0..Threads {
				let B = &B;
				let _ = std::thread::Builder::new().name(format!("fw-diskusage-{I}")).spawn_scoped(S, move || B.worker());
			}
		});
		let Total = B.next.load(Ordering::Relaxed) as usize;
		DiskTree::assemble(Root, Total, B.chunks.into_inner(), B.skipped.load(Ordering::Relaxed), Cancel.load(Ordering::Relaxed))

	}

	fn assemble(Root: &Path, Total: usize, mut Chunks: Vec<Chunk>, Skipped: u32, Cancelled: bool) -> DiskTree {

		Chunks.sort_unstable_by_key(|C| C.base);
		let Dirs = 1 + Chunks.iter().map(|C| C.flags.iter().filter(|&&F| F & 1u8 != 0).count()).sum::<usize>();
		let mut T = DiskTree {
			root: Root.to_path_buf(),
			parent: vec![NONE; Total],
			name_off: vec![0; Total],
			name_len: vec![0; Total],
			size: vec![0; Total],
			alloc: vec![0; Total],
			slot: vec![NONE; Total],
			dir_files: Vec::with_capacity(Dirs),
			dir_first: Vec::with_capacity(Dirs),
			dir_count: Vec::with_capacity(Dirs),
			flags: vec![0; Total],
			names: Vec::with_capacity(Chunks.iter().map(|C| C.names.len()).sum()),
			skipped: Skipped,
			cancelled: Cancelled,
		};
		T.flags[0] = 1u8;
		T.new_slot(0);
		for C in Chunks {
			let Ps = T.slot[C.parent as usize] as usize;
			T.dir_count[Ps] = C.lens.len() as u32;
			T.dir_first[Ps] = C.base;
			let mut Off = 0usize;
			for (K, (&Len, &F)) in C.lens.iter().zip(&C.flags).enumerate() {
				let I = C.base as usize + K;
				T.parent[I] = C.parent;
				T.name_off[I] = T.names.len() as u32;
				T.name_len[I] = Len;
				T.flags[I] = F;
				T.names.extend_from_slice(&C.names[Off..Off + Len as usize]);
				Off += Len as usize;
				if F & 1u8 == 0 {
					T.size[I] = C.sizes[K];
					T.alloc[I] = C.allocs[K];
				} else {
					T.new_slot(I as u32);
				}
			}
		}
		for I in (1..Total).rev() {
			let P = T.parent[I];
			if P != NONE {
				let Files = T.files(I as u32);
				T.size[P as usize] += T.size[I];
				T.alloc[P as usize] += T.alloc[I];
				let Ps = T.slot[P as usize] as usize;
				T.dir_files[Ps] = T.dir_files[Ps].saturating_add(Files);
			}
		}
		T

	}

	fn new_slot(&mut self, I: u32) {

		self.slot[I as usize] = self.dir_files.len() as u32;
		self.dir_files.push(0);
		self.dir_first.push(0);
		self.dir_count.push(0);

	}

	pub fn root_path(&self) -> &Path {
		&self.root
	}

	pub fn len(&self) -> usize {
		self.parent.len()
	}

	pub fn is_empty(&self) -> bool {
		self.parent.len() <= 1
	}

	pub fn cancelled(&self) -> bool {
		self.cancelled
	}

	pub fn skipped(&self) -> u32 {
		self.skipped
	}

	pub fn memory(&self) -> usize {

		let N = self.parent.capacity();
		N * (4 + 4 + 2 + 8 + 8 + 4 + 1) + self.dir_files.capacity() * (4 + 4 + 4) + self.names.capacity()

	}

	fn raw_name(&self, I: u32) -> &[u8] {

		let (O, L) = (self.name_off[I as usize] as usize, self.name_len[I as usize] as usize);
		&self.names[O..O + L]

	}

	pub fn name(&self, I: u32) -> &str {
		std::str::from_utf8(self.raw_name(I)).unwrap_or("\u{FFFD}")
	}

	pub fn is_dir(&self, I: u32) -> bool {
		self.flags[I as usize] & 1u8 != 0
	}

	pub fn parent(&self, I: u32) -> Option<u32> {
		Some(self.parent[I as usize]).filter(|&P| P != NONE)
	}

	pub fn size(&self, I: u32) -> u64 {
		self.size[I as usize]
	}

	pub fn allocated(&self, I: u32) -> u64 {
		self.alloc[I as usize]
	}

	pub fn weight(&self, I: u32, M: Metric) -> u64 {
		match M {
			Metric::Logical => self.size(I),
			Metric::OnDisk => self.allocated(I),
		}
	}

	pub fn files(&self, I: u32) -> u32 {
		match self.slot[I as usize] {
			NONE => (self.parent[I as usize] != NONE) as u32,
			D => self.dir_files[D as usize],
		}
	}

	pub fn children(&self, I: u32) -> impl Iterator<Item = u32> + '_ {

		let Ids = match self.slot[I as usize] {
			NONE => 0..0,
			D => {
				let F = self.dir_first[D as usize];
				F..F + self.dir_count[D as usize]
			}
		};
		Ids.filter(|&C| self.parent[C as usize] != NONE)

	}

	pub fn remove(&mut self, I: u32) {

		let mut Above = self.parent(I);
		let (Size, Alloc, Files) = (self.size(I), self.allocated(I), self.files(I));
		self.parent[I as usize] = NONE;
		while let Some(P) = Above {
			let D = self.slot[P as usize] as usize;
			self.size[P as usize] -= Size;
			self.alloc[P as usize] -= Alloc;
			self.dir_files[D] = self.dir_files[D].saturating_sub(Files);
			Above = self.parent(P);
		}

	}

	pub fn lies_in(&self, I: u32, Dir: u32) -> bool {
		std::iter::successors(Some(I), |&C| self.parent(C)).any(|C| C == Dir)
	}

	pub fn sorted_children(&self, I: u32, M: Metric) -> Vec<u32> {

		let mut V: Vec<u32> = self.children(I).collect();
		V.sort_unstable_by(|&A, &B| self.weight(B, M).cmp(&self.weight(A, M)).then_with(|| self.raw_name(A).cmp(self.raw_name(B))));
		V

	}

	pub fn path(&self, I: u32) -> PathBuf {

		let mut Parts = Vec::new();
		let mut Cur = I;
		while let Some(P) = self.parent(Cur) {
			Parts.push(Cur);
			Cur = P;
		}
		let mut path = self.root.clone();
		for &C in Parts.iter().rev() {
			path.push(OsStr::from_bytes(self.raw_name(C)));
		}
		path

	}

	pub fn find(&self, path: &Path) -> Option<u32> {

		let Rel = path.strip_prefix(&self.root).ok()?;
		let mut Cur = 0u32;
		for Comp in Rel.components() {
			let Want = Comp.as_os_str().as_bytes();
			Cur = self.children(Cur).find(|&C| self.raw_name(C) == Want)?;
		}
		Some(Cur)

	}
}

pub struct DiskScan {
	cancel: Arc<AtomicBool>,
	progress: Arc<Progress>,
	result: Arc<Mutex<Option<DiskTree>>>,
}

impl DiskScan {
	pub fn start(Root: PathBuf) -> DiskScan {
		DiskScan::start_with(Root, |_, _, _| None)
	}

	pub fn start_with(Root: PathBuf, Fast: impl FnOnce(&Path, &AtomicBool, &Progress) -> Option<DiskTree> + Send + 'static) -> DiskScan {

		let Scan = DiskScan { cancel: Arc::default(), progress: Arc::default(), result: Arc::default() };
		let (Cancel, Progress, Result) = (Scan.cancel.clone(), Scan.progress.clone(), Scan.result.clone());
		let _ = std::thread::Builder::new().name("fw-diskusage".into()).spawn(move || {
			let Quick = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Fast(&Root, &Cancel, &Progress))).unwrap_or(None);
			let T = match Quick {
				Some(T) => T,
				None => {
					Progress.entries.store(0, Ordering::Relaxed);
					Progress.bytes.store(0, Ordering::Relaxed);
					DiskTree::build(&Root, &Cancel, &Progress)
				}
			};
			*Result.lock() = Some(T);
		});
		Scan

	}

	pub fn progress(&self) -> (u64, u64) {
		(self.progress.entries.load(Ordering::Relaxed), self.progress.bytes.load(Ordering::Relaxed))
	}

	pub fn take(&self) -> Option<DiskTree> {
		self.result.lock().take()
	}

	pub fn cancel(&self) {
		self.cancel.store(true, Ordering::Relaxed);
	}
}

impl Drop for DiskScan {
	fn drop(&mut self) {
		self.cancel();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::fs;

	fn temp(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-linux-diskusage-{Name}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&D);
		fs::create_dir_all(&D).unwrap();
		D

	}

	fn build(Root: &Path) -> DiskTree {
		DiskTree::build(Root, &AtomicBool::new(false), &Progress::default())
	}

	fn names(T: &DiskTree, I: u32) -> Vec<String> {
		T.sorted_children(I, Metric::Logical).into_iter().map(|C| T.name(C).to_string()).collect()
	}

	#[test]
	fn folders_total_what_lies_in_them() {

		let D = temp("totals");
		fs::create_dir_all(D.join("a/b")).unwrap();
		fs::create_dir(D.join("empty")).unwrap();
		fs::write(D.join("a/one"), vec![0u8; 1000]).unwrap();
		fs::write(D.join("a/b/two"), vec![0u8; 3000]).unwrap();
		fs::write(D.join("top"), vec![0u8; 10]).unwrap();
		let Progress = Progress::default();
		let T = DiskTree::build(&D, &AtomicBool::new(false), &Progress);
		assert!(!T.cancelled());
		assert_eq!(T.skipped(), 0);
		assert_eq!(T.size(0), 4010);
		assert_eq!(T.files(0), 3);
		assert_eq!(names(&T, 0), ["a", "top", "empty"], "biggest first, ties by name");
		let A = T.find(&D.join("a")).unwrap();
		assert!(T.is_dir(A));
		assert_eq!((T.size(A), T.files(A)), (4000, 2));
		let Two = T.find(&D.join("a/b/two")).unwrap();
		assert_eq!(T.path(Two), D.join("a/b/two"));
		assert!(T.lies_in(Two, A) && !T.lies_in(A, Two));
		assert_eq!(Progress.entries.load(Ordering::Relaxed), 6);
		assert_eq!(Progress.bytes.load(Ordering::Relaxed), 4010);
		assert!(T.allocated(0) >= 4010, "{}", T.allocated(0));
		assert_eq!(T.allocated(0), T.allocated(A) + T.allocated(T.find(&D.join("top")).unwrap()));
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn links_are_neither_counted_nor_followed() {

		let D = temp("links");
		let Outside = temp("links-outside");
		fs::write(Outside.join("big"), vec![0u8; 5000]).unwrap();
		fs::write(D.join("small"), b"12345").unwrap();
		std::os::unix::fs::symlink(&Outside, D.join("to-dir")).unwrap();
		std::os::unix::fs::symlink(Outside.join("big"), D.join("to-file")).unwrap();
		let T = build(&D);
		assert_eq!(T.size(0), 5);
		assert_eq!(names(&T, 0), ["small"]);
		let _ = fs::remove_dir_all(&D);
		let _ = fs::remove_dir_all(&Outside);

	}

	#[test]
	fn a_sparse_file_takes_less_on_disk_than_it_holds() {

		let D = temp("sparse");
		let F = fs::File::create(D.join("sparse")).unwrap();
		F.set_len(64 << 20).unwrap();
		drop(F);
		let T = build(&D);
		assert_eq!(T.size(0), 64 << 20);
		assert!(T.allocated(0) < 1 << 20, "{}", T.allocated(0));
		assert_eq!(T.weight(0, Metric::OnDisk), T.allocated(0));
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn a_name_that_is_not_utf8_keeps_its_path() {

		let D = temp("bytes");
		let Raw = OsStr::from_bytes(b"caf\xe9");
		if fs::write(D.join(Raw), b"x").is_err() {
			return;
		}
		let T = build(&D);
		let I = T.find(&D.join(Raw)).unwrap();
		assert_eq!(T.name(I), "\u{FFFD}");
		assert_eq!(T.path(I), D.join(Raw));
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn names_differing_in_case_are_two_entries() {

		let D = temp("case");
		fs::write(D.join("a"), b"1").unwrap();
		fs::write(D.join("A"), b"22").unwrap();
		let T = build(&D);
		assert_eq!(T.size(T.find(&D.join("a")).unwrap()), 1);
		assert_eq!(T.size(T.find(&D.join("A")).unwrap()), 2);
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn removing_an_entry_takes_its_size_from_every_folder_above() {

		let D = temp("remove");
		fs::create_dir_all(D.join("x/y")).unwrap();
		fs::write(D.join("x/y/f"), vec![0u8; 700]).unwrap();
		fs::write(D.join("x/g"), vec![0u8; 300]).unwrap();
		let mut T = build(&D);
		let (X, Y) = (T.find(&D.join("x")).unwrap(), T.find(&D.join("x/y")).unwrap());
		let Alloc = T.allocated(0);
		let YAlloc = T.allocated(Y);
		T.remove(Y);
		assert_eq!((T.size(0), T.size(X), T.files(0)), (300, 300, 1));
		assert_eq!(T.allocated(0), Alloc - YAlloc);
		assert_eq!(T.children(X).count(), 1);
		assert_eq!(T.find(&D.join("x/y")), None);
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn an_unreadable_folder_is_skipped() {

		use std::os::unix::fs::PermissionsExt;
		if unsafe { libc::geteuid() } == 0 {
			return;
		}
		let D = temp("unreadable");
		fs::create_dir(D.join("locked")).unwrap();
		fs::write(D.join("locked/f"), b"hidden").unwrap();
		fs::write(D.join("seen"), b"abc").unwrap();
		fs::set_permissions(D.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
		let T = build(&D);
		fs::set_permissions(D.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
		assert_eq!(T.skipped(), 1);
		assert_eq!(T.size(0), 3);
		assert!(T.find(&D.join("locked")).is_some(), "the folder itself is still listed");
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn a_cancelled_walk_keeps_only_the_root() {

		let D = temp("cancel");
		fs::write(D.join("f"), b"x").unwrap();
		let T = DiskTree::build(&D, &AtomicBool::new(true), &Progress::default());
		assert!(T.cancelled() && T.is_empty());
		assert_eq!((T.size(0), T.files(0)), (0, 0));
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn a_missing_folder_gives_an_empty_tree() {

		let T = build(Path::new("/nonexistent-fw-diskusage"));
		assert!(T.is_empty());
		assert_eq!(T.skipped(), 1);

	}

	#[test]
	fn the_walk_stays_on_one_file_system() {

		let RootDev = fs::metadata("/").unwrap().dev();
		let ProcDev = fs::metadata("/proc").map(|M| M.dev()).unwrap_or(RootDev);
		if ProcDev == RootDev {
			return;
		}
		let Progress = Progress::default();
		let Cancel = AtomicBool::new(false);
		let B = Build {
			dev: RootDev,
			queue: Mutex::new(Queue { todo: Vec::new(), busy: 0 }),
			wake: Condvar::new(),
			next: AtomicU32::new(1),
			chunks: Mutex::new(Vec::new()),
			cancel: &Cancel,
			progress: &Progress,
			skipped: AtomicU32::new(0),
		};
		let Subs = B.list(Path::new("/"), 0);
		assert!(Subs.iter().all(|(p, _)| p != Path::new("/proc")), "{Subs:?}");
		assert!(!Subs.is_empty(), "/ has folders on the same file system");

	}

	#[test]
	fn a_scan_runs_in_the_background_and_gives_its_tree_once() {

		let D = temp("scan");
		fs::write(D.join("f"), vec![0u8; 42]).unwrap();
		let Scan = DiskScan::start(D.clone());
		let T = loop {
			if let Some(T) = Scan.take() {
				break T;
			}
			std::thread::sleep(std::time::Duration::from_millis(5));
		};
		assert_eq!(T.size(0), 42);
		assert_eq!(Scan.progress(), (1, 42));
		assert!(Scan.take().is_none());
		let _ = fs::remove_dir_all(&D);

	}
}

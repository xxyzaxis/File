use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use fw_core::attrs;

use crate::search::{Matcher, for_each_raw};

const NONE: u32 = u32::MAX;

const HIDDEN: u8 = 2;

struct IdTable {
	slots: Vec<u32>,
	len: usize,
}

impl IdTable {
	fn new() -> Self {
		IdTable { slots: Vec::new(), len: 0 }
	}

	fn mask(&self) -> usize {
		self.slots.len() - 1
	}

	fn find(&self, hash: u64, Is: impl Fn(u32) -> bool) -> Option<u32> {

		if self.slots.is_empty() {
			return None;
		}
		let mut At = hash as usize & self.mask();
		loop {
			match self.slots[At] {
				NONE => return None,
				Id if Is(Id) => return Some(Id),
				_ => At = (At + 1) & self.mask(),
			}
		}

	}

	fn insert(&mut self, hash: u64, Id: u32, HashOf: impl Fn(u32) -> u64) {

		if (self.len + 1) * 8 > self.slots.len() * 7 {
			self.grow((self.len + 1).max(16), &HashOf);
		}
		let mut At = hash as usize & self.mask();
		while self.slots[At] != NONE {
			At = (At + 1) & self.mask();
		}
		self.slots[At] = Id;
		self.len += 1;

	}

	fn grow(&mut self, N: usize, HashOf: &impl Fn(u32) -> u64) {

		let Size = (N * 8 / 7 + 1).next_power_of_two().max(16);
		if Size <= self.slots.len() {
			return;
		}
		let Old = std::mem::replace(&mut self.slots, vec![NONE; Size]);
		let Mask = Size - 1;
		for Id in Old.into_iter().filter(|&Id| Id != NONE) {
			let mut At = HashOf(Id) as usize & Mask;
			while self.slots[At] != NONE {
				At = (At + 1) & Mask;
			}
			self.slots[At] = Id;
		}

	}

	fn remove(&mut self, hash: u64, Id: u32, HashOf: impl Fn(u32) -> u64) {

		if self.slots.is_empty() {
			return;
		}
		let Mask = self.mask();
		let mut At = hash as usize & Mask;
		loop {
			match self.slots[At] {
				NONE => return,
				X if X == Id => break,
				_ => At = (At + 1) & Mask,
			}
		}
		self.slots[At] = NONE;
		self.len -= 1;
		let mut Hole = At;
		let mut Next = (At + 1) & Mask;
		while self.slots[Next] != NONE {
			let Home = HashOf(self.slots[Next]) as usize & Mask;
			let Between = if Hole <= Next { Hole < Home && Home <= Next } else { Hole < Home || Home <= Next };
			if !Between {
				self.slots[Hole] = self.slots[Next];
				self.slots[Next] = NONE;
				Hole = Next;
			}
			Next = (Next + 1) & Mask;
		}

	}

	fn clear(&mut self) {

		self.slots = Vec::new();
		self.len = 0;

	}

	fn memory(&self) -> usize {
		self.slots.capacity() * 4
	}
}

pub struct Index {
	root: PathBuf,
	parent: Vec<u32>,
	name_id: Vec<u32>,
	flags: Vec<u8>,
	names: Names,
	dirs: IdTable,
	removed: usize,
	frn: HashMap<u64, u32>,
	journal: Option<(u64, i64)>,
	generation: u64,
}

struct Names {
	pool: Vec<u8>,
	off: Vec<u32>,
	lookup: IdTable,
}

impl Names {
	fn new() -> Self {
		Names { pool: Vec::new(), off: vec![0], lookup: IdTable::new() }
	}

	fn len(&self) -> usize {
		self.off.len() - 1
	}

	fn get(&self, K: u32) -> &[u8] {
		&self.pool[self.off[K as usize] as usize..self.off[K as usize + 1] as usize]
	}

	fn hash(Name: &[u8]) -> u64 {

		let mut H: u64 = 0xcbf2_9ce4_8422_2325;
		for &B in Name {
			H = (H ^ B as u64).wrapping_mul(0x0000_0100_0000_01b3);
		}
		H ^ (H >> 29)

	}

	fn intern(&mut self, Name: &[u8]) -> u32 {

		let H = Self::hash(Name);
		let (Pool, Off) = (&self.pool, &self.off);
		let Get = |K: u32| &Pool[Off[K as usize] as usize..Off[K as usize + 1] as usize];
		if let Some(K) = self.lookup.find(H, |K| Get(K) == Name) {
			return K;
		}
		let K = self.len() as u32;
		self.pool.extend_from_slice(Name);
		self.off.push(self.pool.len() as u32);
		let (Pool, Off) = (&self.pool, &self.off);
		self.lookup.insert(H, K, |J| Self::hash(&Pool[Off[J as usize] as usize..Off[J as usize + 1] as usize]));
		K

	}

	fn rebuild_lookup(&mut self) {

		let (Pool, Off) = (&self.pool, &self.off);
		let Get = |K: u32| &Pool[Off[K as usize] as usize..Off[K as usize + 1] as usize];
		let mut t = IdTable::new();
		t.grow(self.off.len() - 1, &|J| Self::hash(Get(J)));
		for K in 0..(self.off.len() - 1) as u32 {
			let Name = Get(K);
			let H = Self::hash(Name);
			if t.find(H, |J| Get(J) == Name).is_none() {
				t.insert(H, K, |J| Self::hash(Get(J)));
			}
		}
		self.lookup = t;

	}

	fn memory(&self) -> usize {
		self.pool.capacity() + self.off.capacity() * 4 + self.lookup.memory()
	}

	fn shrink(&mut self) {

		self.pool.shrink_to_fit();
		self.off.shrink_to_fit();

	}
}

struct Chunk {
	base: u32,
	parent: u32,
	ids: Vec<u32>,
	flags: Vec<u8>,
	frns: Vec<(u32, u64)>,
}

fn enters(F: u8) -> bool {
	F & 1u8 != 0 && (F & 4u8 == 0 || F & 8u8 != 0)
}

fn flags_of(a: u32, Tag: u32) -> u8 {

	let mut F = 0;
	if a & attrs::DIRECTORY != 0 {
		F |= 1u8;
	}
	if a & attrs::HIDDEN != 0 {
		F |= HIDDEN;
	}
	if a & attrs::REPARSE_POINT != 0 {
		F |= 4u8;
		if Tag & !0x0000_F000 == 0x9000_001A {
			F |= 8u8;
		}
	}
	F

}

fn fold_key(Name: &str) -> u64 {

	use std::hash::{Hash, Hasher};
	let mut H = std::collections::hash_map::DefaultHasher::new();
	for c in Name.chars().flat_map(char::to_lowercase) {
		c.hash(&mut H);
	}
	H.finish()

}

static PLAIN_LISTING: AtomicBool = AtomicBool::new(false);

#[doc(hidden)]
pub fn bench_plain_listing(On: bool) {
	PLAIN_LISTING.store(On, Ordering::Relaxed);
}

struct Listing {
	names: Vec<u8>,
	lens: Vec<u16>,
	flags: Vec<u8>,
	ids: Vec<u64>,
}

fn list(Dir: &Path) -> Listing {

	let mut Out = Listing { names: Vec::new(), lens: Vec::new(), flags: Vec::new(), ids: Vec::new() };
	let mut Push = |Name: &[u16], Attrs: u32, Tag: u32, Id: u64| {
		if Name == [b'.' as u16] || Name == [b'.' as u16, b'.' as u16] {
			return;
		}
		let Start = Out.names.len();
		for c in char::decode_utf16(Name.iter().copied()) {
			let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
			let mut Buf = [0u8; 4];
			Out.names.extend_from_slice(c.encode_utf8(&mut Buf).as_bytes());
		}
		Out.lens.push((Out.names.len() - Start).min(u16::MAX as usize) as u16);
		Out.flags.push(flags_of(Attrs, Tag));
		Out.ids.push(Id);
	};
	if PLAIN_LISTING.load(Ordering::Relaxed) || list_with_ids(Dir, &mut Push).is_none() {
		let _ = for_each_raw(Dir, |d| {
			let N = &d.cFileName;
			let End = N.iter().position(|&c| c == 0).unwrap_or(N.len());
			Push(&N[..End], d.dwFileAttributes, d.dwReserved0, 0);
		});
	}
	Out

}

pub struct RefreshPlan {
	generation: u64,
	dirs: Vec<PlanDir>,
}

struct PlanDir {
	node: u32,
	path: PathBuf,
	kids: Vec<Kid>,
}

struct Kid {
	id: u32,
	name: String,
	flags: u8,
	frn: u64,
}

pub struct Refresh {
	generation: u64,
	dirs: Vec<DirDiff>,
}

struct DirDiff {
	node: u32,
	removed: Vec<u32>,
	flags: Vec<(u32, u8)>,
	added: Vec<Added>,
}

struct Added {
	name: String,
	flags: u8,
	frn: u64,
	sub: Option<Index>,
}

pub fn read_refresh(Plan: RefreshPlan, Cancel: &AtomicBool) -> Refresh {

	let mut Out = Refresh { generation: Plan.generation, dirs: Vec::new() };
	for d in Plan.dirs {
		if Cancel.load(Ordering::Relaxed) {
			break;
		}
		let Listing { names: Names, lens: Lens, flags: Flags, ids: Ids } = list(&d.path);
		let mut Now: HashMap<String, (u8, u64)> = HashMap::new();
		let mut Off = 0usize;
		for ((&Len, &F), &Frn) in Lens.iter().zip(&Flags).zip(&Ids) {
			Now.insert(String::from_utf8_lossy(&Names[Off..Off + Len as usize]).into_owned(), (F, Frn));
			Off += Len as usize;
		}
		let mut Diff = DirDiff { node: d.node, removed: Vec::new(), flags: Vec::new(), added: Vec::new() };
		for Kid in d.kids {
			match Now.remove(&Kid.name) {
				Some((F, Frn)) => {
					let Replaced = Kid.flags & 1u8 != 0 && F & 1u8 != 0 && Kid.frn != 0 && Frn != 0 && Kid.frn != Frn;
					if Replaced || (Kid.flags & 1u8) != (F & 1u8) {
						Diff.removed.push(Kid.id);
						Now.insert(Kid.name, (F, Frn));
					} else {
						Diff.flags.push((Kid.id, F));
					}
				}
				None => Diff.removed.push(Kid.id),
			}
		}
		for (Name, (F, Frn)) in Now {
			let path = d.path.join(&Name);
			let Sub = (enters(F) && !skipped(&path) && !Cancel.load(Ordering::Relaxed)).then(|| Index::build(&path, Cancel));
			Diff.added.push(Added { name: Name, flags: F, frn: Frn, sub: Sub });
		}
		Out.dirs.push(Diff);
	}
	Out

}

pub fn refresh_locked(Lock: &parking_lot::RwLock<Option<Index>>, Dirs: &[PathBuf], Cancel: &AtomicBool) {

	let Some(Plan) = Lock.read().as_ref().map(|Ix| Ix.plan_refresh(Dirs)) else { return };
	if Plan.dirs.is_empty() {
		return;
	}
	let R = read_refresh(Plan, Cancel);
	if let Some(Ix) = Lock.write().as_mut() {
		Ix.apply_refresh(R);
	}

}

pub fn catch_up_locked(Lock: &parking_lot::RwLock<Option<Index>>, Cancel: &AtomicBool) -> Result<usize, crate::usn::Gap> {

	let (Root, (Id, From)) = {
		let G = Lock.read();
		let Ix = G.as_ref().ok_or(crate::usn::Gap::Lost)?;
		(Ix.root.clone(), Ix.journal.ok_or(crate::usn::Gap::Lost)?)
	};
	let (Frns, Next) = crate::usn::changed_folders(&Root, Id, From, 200_000)?;
	let Plan = {
		let G = Lock.read();
		let Ix = G.as_ref().ok_or(crate::usn::Gap::Lost)?;
		Ix.plan_refresh(&Ix.journal_dirs(&Frns))
	};
	let Count = Plan.dirs.len();
	let R = read_refresh(Plan, Cancel);
	if Cancel.load(Ordering::Relaxed) {
		return Ok(Count);
	}
	let mut G = Lock.write();
	let Ix = G.as_mut().ok_or(crate::usn::Gap::Lost)?;
	if Ix.journal.map(|J| J.0) == Some(Id) && Ix.apply_refresh(R) {
		Ix.journal = Some((Id, Next));
	}
	Ok(Count)

}

fn list_with_ids(Dir: &Path, Push: &mut impl FnMut(&[u16], u32, u32, u64)) -> Option<()> {

	use windows::Win32::Foundation::{CloseHandle, GENERIC_READ};
	use windows::Win32::Storage::FileSystem::{
		CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_EXTD_DIR_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo,
		GetFileInformationByHandleEx, OPEN_EXISTING,
	};
	let W = crate::wide::long_path(Dir);
	let H = unsafe { CreateFileW(windows::core::PCWSTR(W.as_ptr()), GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None) }.ok()?;
	thread_local! {
		static LIST_BUF: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
	}
	LIST_BUF.with(|Cell| {
		let mut Buf = Cell.borrow_mut();
		if Buf.len() < 8 * 1024 {
			Buf.resize(8 * 1024, 0);
		}
		let Bytes = Buf.len() * 8;
		let mut First = true;
		let IsOk;
		loop {
			let Class = if First { FileIdExtdDirectoryRestartInfo } else { FileIdExtdDirectoryInfo };
			if unsafe { GetFileInformationByHandleEx(H, Class, Buf.as_mut_ptr() as *mut _, Bytes as u32) }.is_err() {
				IsOk = !First;
				break;
			}
			First = false;
			let Base = Buf.as_ptr() as *const u8;
			let mut Off = 0usize;
			loop {
				let Info = unsafe { &*(Base.add(Off) as *const FILE_ID_EXTD_DIR_INFO) };
				let Name = unsafe { std::slice::from_raw_parts(Info.FileName.as_ptr(), Info.FileNameLength as usize / 2) };
				let Id = u64::from_le_bytes(Info.FileId.Identifier[0..8].try_into().unwrap());
				Push(Name, Info.FileAttributes, Info.ReparsePointTag, Id);
				if Info.NextEntryOffset == 0 {
					break;
				}
				Off += Info.NextEntryOffset as usize;
			}
		}
		unsafe {
			let _ = CloseHandle(H);
		}
		IsOk.then_some(())
	})

}

struct Build<'a> {
	next: &'a AtomicU32,
	chunks: &'a Mutex<Vec<Chunk>>,
	names: &'a Mutex<Names>,
	cancel: &'a AtomicBool,
	progress: &'a AtomicUsize,
}

const SKIP_NAMES: &[&str] = &["appdata", "node_modules", ".git", "__pycache__", ".cargo", ".rustup", ".gradle", ".nuget"];

const SKIP_ALWAYS: &[&str] = &["$recycle.bin", "system volume information"];

static LET_IN: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

pub fn set_let_in(Names: &[String]) {
	*LET_IN.write().unwrap() = Names.to_vec();
}

static USER_SKIP: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

pub fn set_excluded(Dirs: &[PathBuf]) {

	let V = Dirs.iter().map(|d| d.to_string_lossy().trim_end_matches('\\').to_lowercase()).collect();
	*USER_SKIP.write().unwrap() = V;

}

pub fn default_excluded_names() -> &'static [&'static str] {
	SKIP_ALWAYS
}

pub fn optional_excluded_names() -> &'static [&'static str] {
	SKIP_NAMES
}

pub fn skipped(Dir: &Path) -> bool {
	skipped_by_rule(Dir) || Dir.join("CACHEDIR.TAG").exists()
}

fn skipped_by_rule(Dir: &Path) -> bool {

	let Some(Raw) = Dir.file_name().map(|N| N.to_string_lossy()) else { return false };
	let Lowered;
	let Name: &str = if Raw.is_ascii() {
		Raw.as_ref()
	} else {
		Lowered = Raw.to_lowercase();
		&Lowered
	};
	let Named = |List: &[&str]| if Raw.is_ascii() { List.iter().any(|s| Raw.eq_ignore_ascii_case(s)) } else { List.contains(&Name) };
	if Named(SKIP_ALWAYS) || (Named(SKIP_NAMES) && !LET_IN.read().unwrap().iter().any(|L| L.eq_ignore_ascii_case(Name))) {
		return true;
	}
	{
		let User = USER_SKIP.read().unwrap();
		if !User.is_empty() {
			let Full = Dir.to_string_lossy().trim_end_matches('\\').to_lowercase();
			if User.iter().any(|U| *U == Full) {
				return true;
			}
		}
	}
	let Is = |s: &str| if Raw.is_ascii() { Raw.eq_ignore_ascii_case(s) } else { Name == s };
	if Is("containers") && is_sandbox_containers(Dir) {
		return true;
	}
	Is("windows") && std::env::var_os("WINDIR").is_some_and(|W| Path::new(&W).eq(Dir) || W.to_string_lossy().eq_ignore_ascii_case(&Dir.to_string_lossy()))

}

fn is_sandbox_containers(Dir: &Path) -> bool {

	let Lower = Dir.to_string_lossy().trim_end_matches('\\').to_lowercase();
	match std::env::var_os("ProgramData") {
		Some(Pd) => Lower == format!("{}\\microsoft\\windows\\containers", Pd.to_string_lossy().trim_end_matches('\\').to_lowercase()),
		None => Lower.ends_with("\\microsoft\\windows\\containers"),
	}

}

fn walk<'s>(Sc: &rayon::Scope<'s>, B: &'s Build<'s>, Dir: PathBuf, Id: u32) {

	if B.cancel.load(Ordering::Relaxed) {
		return;
	}
	let Listing { names: Names, lens: Lens, flags: Flags, ids: FileIds } = list(&Dir);
	if Lens.is_empty() {
		return;
	}
	let Frns: Vec<(u32, u64)> = Flags.iter().zip(&FileIds).enumerate().filter(|(_, (F, Id))| **F & 1u8 != 0 && **Id != 0).map(|(K, (_, Id))| (K as u32, *Id)).collect();
	let Base = B.next.fetch_add(Lens.len() as u32, Ordering::Relaxed);
	B.progress.fetch_add(Lens.len(), Ordering::Relaxed);
	let Ids: Vec<u32> = {
		let mut table = B.names.lock().unwrap();
		let mut Off = 0usize;
		Lens.iter()
			.map(|&Len| {
				let K = table.intern(&Names[Off..Off + Len as usize]);
				Off += Len as usize;
				K
			})
			.collect()
	};
	let mut Off = 0usize;
	for (I, (&Len, &F)) in Lens.iter().zip(&Flags).enumerate() {
		let Name = &Names[Off..Off + Len as usize];
		Off += Len as usize;
		if enters(F) {
			let Sub = Dir.join(String::from_utf8_lossy(Name).as_ref());
			let Child = Base + I as u32;
			if !skipped(&Sub) {
				Sc.spawn(move |Sc| walk(Sc, B, Sub, Child));
			}
		}
	}
	B.chunks.lock().unwrap().push(Chunk { base: Base, parent: Id, ids: Ids, flags: Flags, frns: Frns });

}

fn pool(Spinning: bool) -> rayon::ThreadPool {

	let Threads = if Spinning { 1 } else { std::thread::available_parallelism().map_or(4, |N| N.get()).clamp(4, 8) };
	rayon::ThreadPoolBuilder::new()
		.num_threads(Threads)
		.thread_name(|I| format!("fw-index-{I}"))
		.start_handler(move |_| unsafe {
			use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN, THREAD_PRIORITY_BELOW_NORMAL};
			let _ = SetThreadPriority(GetCurrentThread(), if Spinning { THREAD_MODE_BACKGROUND_BEGIN } else { THREAD_PRIORITY_BELOW_NORMAL });
		})
		.build()
		.expect("index thread pool")

}

static SPINNING_WALK: Mutex<()> = Mutex::new(());

impl Index {
	pub fn root(&self) -> &Path {
		&self.root
	}

	pub fn len(&self) -> usize {
		self.parent.len()
	}

	pub fn is_empty(&self) -> bool {
		self.parent.len() <= 1
	}

	pub fn live(&self) -> usize {
		self.parent.len() - self.removed
	}

	pub fn memory(&self) -> usize {
		self.parent.capacity() * 4 + self.name_id.capacity() * 4 + self.flags.capacity() + self.names.memory() + self.dirs.memory() + self.frn.capacity() * 13
	}

	pub fn distinct_names(&self) -> usize {
		self.names.len()
	}

	fn name(&self, I: u32) -> &str {
		std::str::from_utf8(self.names.get(self.name_id[I as usize])).unwrap_or("")
	}

	fn shrink(&mut self) {

		self.parent.shrink_to_fit();
		self.name_id.shrink_to_fit();
		self.flags.shrink_to_fit();
		self.names.shrink();

	}

	fn empty(Root: PathBuf) -> Index {

		let mut Names = Names::new();
		Names.intern(b"");
		Index { root: Root, parent: vec![NONE], name_id: vec![0], flags: vec![1u8], names: Names, dirs: IdTable::new(), removed: 0, frn: HashMap::new(), journal: None, generation: 0 }

	}

	pub fn build(Root: &Path, Cancel: &AtomicBool) -> Index {
		Self::build_counting(Root, Cancel, &AtomicUsize::new(0))
	}

	pub fn build_counting(Root: &Path, Cancel: &AtomicBool, Progress: &AtomicUsize) -> Index {

		Progress.store(1, Ordering::Relaxed);
		let Journal = crate::usn::query(Root).map(|J| (J.id, J.next));
		let Next = AtomicU32::new(1);
		let Chunks = Mutex::new(Vec::new());
		let mut table = Names::new();
		table.intern(b"");
		let Names = Mutex::new(table);
		let B = Build { next: &Next, chunks: &Chunks, names: &Names, cancel: Cancel, progress: Progress };
		let Spinning = crate::drives::seek_penalty(Root) == Some(true);
		let _one_at_a_time = Spinning.then(|| SPINNING_WALK.lock().unwrap_or_else(|E| E.into_inner()));
		if Spinning {
			log::info!("index: {} is a spinning disk: walked by one thread at background priority", Root.display());
		}
		pool(Spinning).scope(|Sc| walk(Sc, &B, Root.to_path_buf(), 0));
		let Total = Next.load(Ordering::Relaxed) as usize;
		let mut Chunks = Chunks.into_inner().unwrap();
		Chunks.sort_unstable_by_key(|c| c.base);
		let mut Ix = Index::empty(Root.to_path_buf());
		Ix.names = Names.into_inner().unwrap();
		Ix.parent.resize(Total, NONE);
		Ix.name_id.resize(Total, 0);
		Ix.flags.resize(Total, 128u8);
		for c in Chunks {
			for (K, (&Id, &F)) in c.ids.iter().zip(&c.flags).enumerate() {
				let I = c.base as usize + K;
				Ix.parent[I] = c.parent;
				Ix.name_id[I] = Id;
				Ix.flags[I] = F;
			}
			for (K, Frn) in c.frns {
				Ix.frn.insert(Frn, c.base + K);
			}
		}
		if let Some(RootId) = crate::usn::file_id(Root) {
			Ix.frn.insert(RootId, 0);
		}
		Ix.journal = Journal;
		Ix.removed = Ix.flags.iter().filter(|&&F| F & 128u8 != 0).count();
		Ix.index_dirs();
		Ix.shrink();
		Ix

	}

	pub fn from_mft(Root: &Path, t: &crate::mft::Table, Journal: Option<(u64, i64)>, Cancel: &AtomicBool) -> Index {

		let mut Ix = Index::empty(Root.to_path_buf());
		Ix.journal = Journal;
		let (Starts, Order) = t.children();
		let Kids = |Rec: u32| -> &[u32] {
			let R = Rec as usize;
			if R + 1 >= Starts.len() {
				return &[];
			}
			&Order[Starts[R] as usize..Starts[R + 1] as usize]
		};
		if t.entries.get(5u32 as usize).is_some_and(|E| E.used()) {
			Ix.frn.insert(t.file_id(5u32), 0);
		}
		let mut Queue = std::collections::VecDeque::from([(5u32, 0u32)]);
		let mut SeenDirs = vec![false; t.entries.len()];
		while let Some((Rec, Id)) = Queue.pop_front() {
			if Cancel.load(Ordering::Relaxed) {
				break;
			}
			for &K in Kids(Rec) {
				let L = &t.links[K as usize];
				if L.record == Rec || L.record < 16u32 {
					continue;
				}
				let Some(E) = t.entries.get(L.record as usize).filter(|E| E.used()) else { continue };
				let mut F = flags_of(E.attrs, 0) & !1u8;
				if E.dir() {
					F |= 1u8;
				}
				let Child = Ix.push(Id, t.name(L), F);
				if E.dir() && F & 4u8 == 0 && !std::mem::replace(&mut SeenDirs[L.record as usize], true) {
					Ix.frn.insert(t.file_id(L.record), Child);
					let path = Ix.path(Child);
					let Cache = Kids(L.record).iter().any(|&J| t.name(&t.links[J as usize]).eq_ignore_ascii_case("CACHEDIR.TAG"));
					if !Cache && !skipped_by_rule(&path) {
						Queue.push_back((L.record, Child));
					}
				}
			}
		}
		Ix.index_dirs();
		Ix.shrink();
		Ix

	}

	fn dir_hash(Parent: u32, Folded: u64) -> u64 {
		(Folded ^ (Parent as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)).rotate_left(17)
	}

	fn dir_hash_of(&self, I: u32) -> u64 {
		Self::dir_hash(self.parent[I as usize], fold_key(self.name(I)))
	}

	fn index_dirs(&mut self) {

		self.dirs.clear();
		let Dirs: Vec<u32> = (1..self.parent.len() as u32).filter(|&I| self.flags[I as usize] & (1u8 | 128u8) == 1u8).collect();
		let Hashes: Vec<u64> = Dirs.iter().map(|&I| self.dir_hash_of(I)).collect();
		let mut t = IdTable::new();
		t.grow(Dirs.len(), &|I| self.dir_hash_of(I));
		for (&I, &H) in Dirs.iter().zip(&Hashes) {
			t.insert(H, I, |_| unreachable!("sized for every folder"));
		}
		self.dirs = t;

	}

	fn child_dir(&self, Parent: u32, Key: u64) -> Option<u32> {
		self.dirs.find(Self::dir_hash(Parent, Key), |I| self.parent[I as usize] == Parent && fold_key(self.name(I)) == Key)
	}

	fn node_of(&self, path: &Path) -> Option<u32> {

		let Rel = path.strip_prefix(&self.root).ok().or_else(|| {
			let (R, P) = (self.root.to_str()?, path.to_str()?);
			(P.len() >= R.len() && P.is_char_boundary(R.len()) && P[..R.len()].to_lowercase() == R.to_lowercase()).then(|| Path::new(&P[R.len()..]))
		})?;
		let mut Id = 0u32;
		for c in Rel.components() {
			let std::path::Component::Normal(N) = c else { continue };
			Id = self.child_dir(Id, fold_key(&N.to_string_lossy()))?;
		}
		Some(Id)

	}

	fn valid(&self, mut I: u32, Hidden: bool, Under: Option<u32>) -> bool {

		let mut Inside = Under.is_none_or(|U| U == 0);
		let mut AboveUnder = false;
		while I != 0 && I != NONE {
			let F = self.flags[I as usize];
			if Some(I) == Under {
				Inside = true;
				AboveUnder = true;
			}
			if F & 128u8 != 0 || (!Hidden && !AboveUnder && F & HIDDEN != 0) {
				return false;
			}
			I = self.parent[I as usize];
		}
		Inside && I == 0

	}

	pub fn path(&self, I: u32) -> PathBuf {

		let mut Parts = Vec::new();
		let mut J = I;
		while J != 0 && J != NONE {
			Parts.push(self.name(J));
			J = self.parent[J as usize];
		}
		let mut P = self.root.clone();
		for Part in Parts.iter().rev() {
			P.push(Part);
		}
		P

	}

	pub fn search(&self, Pattern: &str, Under: Option<&Path>, IncludeHidden: bool, Max: usize) -> Option<Vec<PathBuf>> {

		let Under = match Under {
			Some(P) => {
				if P.ancestors().take_while(|a| a.starts_with(&self.root) && *a != self.root.as_path()).any(skipped) {
					return None;
				}
				Some(self.node_of(P)?)
			}
			None => None,
		};
		let (Matched, Any) = self.name_matches(Pattern);
		if !Any {
			return Some(Vec::new());
		}
		let Threads = std::thread::available_parallelism().map_or(4, |t| t.get()).clamp(1, 16);
		let Matched = &Matched;
		let N = self.parent.len();
		let Per = N.div_ceil(Threads).max(1);
		let Found = Mutex::new(Vec::<(usize, Vec<u32>)>::new());
		let Stop = AtomicBool::new(false);
		std::thread::scope(|s| {
			for t in 0..Threads {
				let (Lo, Hi) = (t * Per, ((t + 1) * Per).min(N));
				if Lo >= Hi {
					break;
				}
				let (Found, Stop) = (&Found, &Stop);
				s.spawn(move || {
					let mut Hits = Vec::new();
					for I in Lo.max(1)..Hi {
						if Stop.load(Ordering::Relaxed) {
							break;
						}
						if self.flags[I] & 128u8 != 0 {
							continue;
						}
						let K = self.name_id[I] as usize;
						let Hit = Matched[K / 64] & (1 << (K % 64)) != 0;
						if Hit && self.valid(I as u32, IncludeHidden, Under) {
							Hits.push(I as u32);
							if Hits.len() >= Max {
								break;
							}
						}
					}
					Found.lock().unwrap().push((Lo, Hits));
				});
			}
		});
		let mut Parts = Found.into_inner().unwrap();
		Parts.sort_unstable_by_key(|P| P.0);
		Some(Parts.into_iter().flat_map(|P| P.1).take(Max).map(|I| self.path(I)).collect())

	}

	fn name_matches(&self, Pattern: &str) -> (Vec<u64>, bool) {

		let M = Matcher::new(Pattern);
		let Ascii = Pattern.trim().to_ascii_lowercase();
		let Fast = !Ascii.is_empty() && Ascii.is_ascii() && !Ascii.contains(['*', '?']) && !matches!(M, Matcher::Ext(..));
		let Needle = Ascii.as_bytes();
		let Threads = std::thread::available_parallelism().map_or(4, |t| t.get()).clamp(1, 16);
		let Names = self.names.len();
		let mut Matched = vec![0u64; Names.div_ceil(64)];
		let Any = AtomicBool::new(false);
		let WordsPer = Matched.len().div_ceil(Threads).max(1);
		std::thread::scope(|s| {
			for (t, Out) in Matched.chunks_mut(WordsPer).enumerate() {
				let (M, Any) = (&M, &Any);
				s.spawn(move || {
					let Lo = t * WordsPer * 64;
					for (W, Word) in Out.iter_mut().enumerate() {
						for B in 0..64 {
							let K = Lo + W * 64 + B;
							if K >= Names {
								break;
							}
							let Name = self.names.get(K as u32);
							let Hit = if Fast && Name.is_ascii() {
								Name.len() >= Needle.len() && Name.windows(Needle.len()).any(|W| W.eq_ignore_ascii_case(Needle))
							} else {
								M.is_match(std::str::from_utf8(Name).unwrap_or(""))
							};
							if Hit {
								*Word |= 1 << B;
							}
						}
					}
					if Out.iter().any(|&W| W != 0) {
						Any.store(true, Ordering::Relaxed);
					}
				});
			}
		});
		let Any = Any.load(Ordering::Relaxed);
		(Matched, Any)

	}

	pub fn search_ranked(&self, Pattern: &str, Under: Option<&Path>, IncludeHidden: bool, Max: usize, Rank: &(dyn Fn(&str) -> Option<i32> + Sync)) -> Option<Vec<(i32, PathBuf)>> {
		self.search_ranked_entries(Pattern, Under, IncludeHidden, false, Max, Rank)
			.map(|Hits| Hits.into_iter().map(|(Sc, P, _)| (Sc, P)).collect())
	}

	pub fn search_ranked_entries(
		&self,
		Pattern: &str,
		Under: Option<&Path>,
		IncludeHidden: bool,
		DirsOnly: bool,
		Max: usize,
		Rank: &(dyn Fn(&str) -> Option<i32> + Sync),
	) -> Option<Vec<(i32, PathBuf, bool)>> {

		let Under = match Under {
			Some(P) => {
				if P.ancestors().take_while(|a| a.starts_with(&self.root) && *a != self.root.as_path()).any(skipped) {
					return None;
				}
				Some(self.node_of(P)?)
			}
			None => None,
		};
		let (Matched, Any) = self.name_matches(Pattern);
		if !Any {
			return Some(Vec::new());
		}

		let Threads = std::thread::available_parallelism().map_or(4, |t| t.get()).clamp(1, 16);
		let PerW = Matched.len().div_ceil(Threads).max(1);
		let mut Parts: Vec<Vec<(i32, u32)>> = vec![Vec::new(); Matched.len().div_ceil(PerW)];
		std::thread::scope(|s| {
			for (c, (Words, Scored)) in Matched.chunks(PerW).zip(Parts.iter_mut()).enumerate() {
				s.spawn(move || {
					for (I, &Word) in Words.iter().enumerate() {
						let W = c * PerW + I;
						let mut Bits = Word;
						while Bits != 0 {
							let B = Bits.trailing_zeros() as usize;
							Bits &= Bits - 1;
							let K = (W * 64 + B) as u32;
							if let Some(Sc) = Rank(std::str::from_utf8(self.names.get(K)).unwrap_or("")) {
								Scored.push((Sc, K));
							}
						}
					}
				});
			}
		});
		let mut Scored = Parts.concat();
		if Scored.is_empty() {
			return Some(Vec::new());
		}
		Scored.sort_unstable_by(|a, B| B.0.cmp(&a.0));
		Scored.truncate(600usize);
		let mut ScoreOf: HashMap<u32, i32> = HashMap::with_capacity(Scored.len());
		let mut Kept = vec![0u64; Matched.len()];
		for (Sc, K) in &Scored {
			ScoreOf.insert(*K, *Sc);
			Kept[*K as usize / 64] |= 1 << (*K % 64);
		}
		let N = self.parent.len();
		let Per = N.div_ceil(Threads).max(1);
		let Found = Mutex::new(Vec::<(i32, u32, u32)>::new());
		std::thread::scope(|s| {
			for t in 0..Threads {
				let (Lo, Hi) = (t * Per, ((t + 1) * Per).min(N));
				if Lo >= Hi {
					break;
				}
				let (Found, ScoreOf, Kept) = (&Found, &ScoreOf, &Kept);
				s.spawn(move || {
					let mut Hits = Vec::new();
					for I in Lo.max(1)..Hi {
						let F = self.flags[I];
						if F & 128u8 != 0 || (DirsOnly && F & 1u8 == 0) {
							continue;
						}
						let Id = self.name_id[I];
						if Kept.get(Id as usize / 64).is_none_or(|W| W >> (Id % 64) & 1 == 0) {
							continue;
						}
						let Some(&Sc) = ScoreOf.get(&Id) else { continue };
						if self.valid(I as u32, IncludeHidden, Under) {
							Hits.push((Sc, self.depth(I as u32), I as u32));
						}
					}
					Found.lock().unwrap().extend(Hits);
				});
			}
		});
		let mut Hits = Found.into_inner().unwrap();
		keep_best_hits(&mut Hits, Max);
		Some(Hits.into_iter().map(|(Sc, _, I)| (Sc, self.path(I), self.flags[I as usize] & 1u8 != 0)).collect())

	}

	fn depth(&self, mut I: u32) -> u32 {

		let mut d = 0;
		while I != 0 && I != NONE {
			d += 1;
			I = self.parent[I as usize];
		}
		d

	}

	pub fn refresh_dirs(&mut self, Dirs: &[PathBuf], Cancel: &AtomicBool) {

		let Plan = self.plan_refresh(Dirs);
		let R = read_refresh(Plan, Cancel);
		self.apply_refresh(R);

	}

	fn inside_skipped(&self, Dir: &Path) -> bool {
		Dir.ancestors().take_while(|a| a.starts_with(&self.root) && *a != self.root.as_path()).any(skipped)
	}

	pub fn plan_refresh(&self, Dirs: &[PathBuf]) -> RefreshPlan {

		let mut Nodes: Vec<(u32, PathBuf)> = Vec::new();
		for d in Dirs {
			if self.inside_skipped(d) {
				continue;
			}
			if let Some(N) = self.node_of(d) {
				if !Nodes.iter().any(|(M, _)| *M == N) {
					Nodes.push((N, d.clone()));
				}
			}
		}
		let mut Plan = RefreshPlan { generation: self.generation, dirs: Vec::new() };
		if Nodes.is_empty() {
			return Plan;
		}
		let Many = Nodes.len() > 16;
		let Wanted: HashMap<u32, usize> = if Many { Nodes.iter().enumerate().map(|(K, (N, _))| (*N, K)).collect() } else { HashMap::new() };
		let mut Kids: Vec<Vec<u32>> = vec![Vec::new(); Nodes.len()];
		for I in 1..self.parent.len() {
			if self.flags[I] & 128u8 != 0 {
				continue;
			}
			let P = self.parent[I];
			let K = if Many { Wanted.get(&P).copied() } else { Nodes.iter().position(|(N, _)| *N == P) };
			if let Some(K) = K {
				Kids[K].push(I as u32);
			}
		}
		let ChildDirs: std::collections::HashSet<u32> = Kids.iter().flatten().copied().filter(|&I| self.flags[I as usize] & 1u8 != 0).collect();
		let mut FrnOf: HashMap<u32, u64> = HashMap::new();
		if !ChildDirs.is_empty() {
			for (&Frn, &Id) in &self.frn {
				if ChildDirs.contains(&Id) {
					FrnOf.insert(Id, Frn);
				}
			}
		}
		for ((Node, path), Ids) in Nodes.into_iter().zip(Kids) {
			let Kids = Ids.into_iter().map(|I| Kid { id: I, name: self.name(I).to_string(), flags: self.flags[I as usize], frn: FrnOf.get(&I).copied().unwrap_or(0) }).collect();
			Plan.dirs.push(PlanDir { node: Node, path, kids: Kids });
		}
		Plan

	}

	pub fn apply_refresh(&mut self, R: Refresh) -> bool {

		if R.generation != self.generation {
			return false;
		}
		for d in R.dirs {
			for K in d.removed {
				self.mark_removed(d.node, K);
			}
			for (K, F) in d.flags {
				self.flags[K as usize] = F;
			}
			for a in d.added {
				let Id = self.push(d.node, &a.name, a.flags);
				if a.flags & 1u8 != 0 && a.frn != 0 {
					self.frn.insert(a.frn, Id);
				}
				if let Some(Sub) = a.sub {
					self.graft(&Sub, Id);
				}
			}
		}
		true

	}

	fn mark_removed(&mut self, Parent: u32, K: u32) {

		if self.flags[K as usize] & 128u8 != 0 {
			return;
		}
		self.flags[K as usize] |= 128u8;
		self.removed += 1;
		if self.flags[K as usize] & 1u8 != 0 {
			let H = Self::dir_hash(Parent, fold_key(self.name(K)));
			let (ParentOf, Names, NameId) = (&self.parent, &self.names, &self.name_id);
			let HashOf = |I: u32| Self::dir_hash(ParentOf[I as usize], fold_key(std::str::from_utf8(Names.get(NameId[I as usize])).unwrap_or("")));
			self.dirs.remove(H, K, HashOf);
		}

	}

	fn journal_dirs(&self, Frns: &std::collections::HashSet<u64>) -> Vec<PathBuf> {
		Frns.iter().filter_map(|F| self.frn.get(F).copied()).filter(|&N| self.valid(N, true, None)).map(|N| self.path(N)).collect()
	}

	pub fn catch_up(&mut self, Cancel: &AtomicBool) -> Result<usize, crate::usn::Gap> {

		let (Id, From) = self.journal.ok_or(crate::usn::Gap::Lost)?;
		let (Frns, Next) = crate::usn::changed_folders(&self.root, Id, From, 200_000)?;
		let Dirs = self.journal_dirs(&Frns);
		let Count = Dirs.len();
		self.refresh_dirs(&Dirs, Cancel);
		if !Cancel.load(Ordering::Relaxed) {
			self.journal = Some((Id, Next));
		}
		Ok(Count)

	}

	pub fn set_journal_next(&mut self, Next: i64) {
		if let Some((_, N)) = self.journal.as_mut() {
			*N = Next;
		}
	}

	pub fn journal(&self) -> Option<(u64, i64)> {
		self.journal
	}

	fn push(&mut self, Parent: u32, Name: &str, F: u8) -> u32 {

		let K = self.names.intern(Name.as_bytes());
		self.push_id(Parent, K, F)

	}

	fn push_id(&mut self, Parent: u32, K: u32, F: u8) -> u32 {

		let Id = self.parent.len() as u32;
		self.parent.push(Parent);
		self.name_id.push(K);
		self.flags.push(F);
		if F & 1u8 != 0 {
			let H = self.dir_hash_of(Id);
			let (ParentOf, Names, NameId) = (&self.parent, &self.names, &self.name_id);
			let HashOf = |I: u32| Self::dir_hash(ParentOf[I as usize], fold_key(std::str::from_utf8(Names.get(NameId[I as usize])).unwrap_or("")));
			self.dirs.insert(H, Id, HashOf);
		}
		Id

	}

	fn graft(&mut self, Sub: &Index, At: u32) {

		let Base = self.parent.len() as u32 - 1;
		for (&Frn, &N) in &Sub.frn {
			if N != 0 {
				self.frn.insert(Frn, Base + N);
			}
		}
		for I in 1..Sub.parent.len() as u32 {
			let F = Sub.flags[I as usize];
			let P = Sub.parent[I as usize];
			let Parent = match P {
				0 => At,
				NONE => NONE,
				P => Base + P,
			};
			let Id = self.push(Parent, Sub.name(I), F);
			debug_assert_eq!(Id, Base + I);
			if F & 128u8 != 0 {
				self.removed += 1;
			}
		}

	}

	pub fn compact(&mut self) {

		let N = self.parent.len();
		let mut Keep = vec![false; N];
		Keep[0] = true;
		let mut Map = vec![NONE; N];
		Map[0] = 0;
		let Names = std::mem::replace(&mut self.names, Names::new());
		let mut Out = Index {
			root: self.root.clone(),
			parent: vec![NONE],
			name_id: vec![0],
			flags: vec![1u8],
			names: Names,
			dirs: IdTable::new(),
			removed: 0,
			frn: HashMap::new(),
			journal: self.journal,
			generation: self.generation + 1,
		};
		for I in 1..N {
			let P = self.parent[I];
			if self.flags[I] & 128u8 != 0 || P == NONE || !Keep[P as usize] {
				continue;
			}
			Keep[I] = true;
			Map[I] = Out.push_id(Map[P as usize], self.name_id[I], self.flags[I]);
		}
		Out.frn = self.frn.iter().filter(|(_, N)| Map[**N as usize] != NONE).map(|(F, N)| (*F, Map[*N as usize])).collect();
		Out.shrink();
		*self = Out;

	}

	const MAGIC: &'static [u8; 8] = b"FWNIX\0\0\x02";
	const MAGIC_V1: &'static [u8; 8] = b"FWNIX\0\0\x01";

	pub fn save(&self, path: &Path) -> std::io::Result<()> {

		let Tmp = path.with_extension("tmp");
		{
			let mut F = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&Tmp)?);
			F.write_all(Self::MAGIC)?;
			let Root = self.root.to_string_lossy();
			F.write_all(&(Root.len() as u32).to_le_bytes())?;
			F.write_all(Root.as_bytes())?;
			F.write_all(&(self.parent.len() as u64).to_le_bytes())?;
			F.write_all(&(self.names.len() as u64).to_le_bytes())?;
			F.write_all(&(self.names.pool.len() as u64).to_le_bytes())?;
			F.write_all(as_bytes(&self.parent))?;
			F.write_all(as_bytes(&self.name_id))?;
			F.write_all(&self.flags)?;
			F.write_all(as_bytes(&self.names.off))?;
			F.write_all(&self.names.pool)?;
			let (Jid, Jnext) = self.journal.unwrap_or((0, -1));
			F.write_all(&Jid.to_le_bytes())?;
			F.write_all(&Jnext.to_le_bytes())?;
			F.write_all(&(self.frn.len() as u64).to_le_bytes())?;
			let (mut Frns, mut Nodes): (Vec<u64>, Vec<u32>) = (Vec::with_capacity(self.frn.len()), Vec::with_capacity(self.frn.len()));
			for (&K, &V) in &self.frn {
				Frns.push(K);
				Nodes.push(V);
			}
			F.write_all(as_bytes(&Frns))?;
			F.write_all(as_bytes(&Nodes))?;
			F.flush()?;
		}
		let _ = std::fs::remove_file(Self::position_file(path));
		std::fs::rename(&Tmp, path)

	}

	pub fn position_file(path: &Path) -> PathBuf {
		path.with_extension("rfpos")
	}

	const POS_MAGIC: &'static [u8; 8] = b"FWPOS\0\0\x01";

	fn position_bytes(&self) -> Vec<u8> {

		let (Jid, Jnext) = self.journal.unwrap_or((0, -1));
		let mut B = Vec::with_capacity(56);
		B.extend_from_slice(Self::POS_MAGIC);
		for V in [self.parent.len() as u64, self.names.len() as u64, self.names.pool.len() as u64, Jid] {
			B.extend_from_slice(&V.to_le_bytes());
		}
		B.extend_from_slice(&Jnext.to_le_bytes());
		let Sum = pos_checksum(&B);
		B.extend_from_slice(&Sum.to_le_bytes());
		B

	}

	pub fn save_position(&self, path: &Path) -> std::io::Result<bool> {

		use std::io::{Seek, SeekFrom};
		let mut F = std::fs::File::open(path)?;
		let mut Magic = [0u8; 8];
		F.read_exact(&mut Magic)?;
		let Rl = read_u32(&mut F)? as u64;
		F.seek(SeekFrom::Current(Rl as i64))?;
		let (N, K, Pl) = (read_u64(&mut F)?, read_u64(&mut F)?, read_u64(&mut F)?);
		if &Magic != Self::MAGIC || N != self.parent.len() as u64 || K != self.names.len() as u64 || Pl != self.names.pool.len() as u64 {
			return Ok(false);
		}
		let Some((Jid, _)) = self.journal else { return Ok(true) };
		let At = 8 + 4 + Rl + 24 + 9 * N + 4 * (K + 1) + Pl;
		F.seek(SeekFrom::Start(At))?;
		let SavedId = read_u64(&mut F)?;
		if SavedId != Jid && SavedId != 0 {
			return Ok(false);
		}
		drop(F);
		let Pos = Self::position_file(path);
		let Tmp = Pos.with_extension("rfpos.tmp");
		std::fs::write(&Tmp, self.position_bytes())?;
		std::fs::rename(&Tmp, &Pos)?;
		Ok(true)

	}

	fn read_position(&self, path: &Path) -> Option<(u64, i64)> {

		let Pos = Self::position_file(path);
		let B = std::fs::read(&Pos).ok()?;
		if B.len() != 56 || &B[..8] != Self::POS_MAGIC || pos_checksum(&B[..48]).to_le_bytes() != B[48..] {
			return None;
		}
		let U = |I: usize| u64::from_le_bytes(B[I..I + 8].try_into().unwrap());
		let (Jid, Jnext) = (U(32), U(40) as i64);
		let (Id, _) = self.journal?;
		if U(8) != self.parent.len() as u64 || U(16) != self.names.len() as u64 || U(24) != self.names.pool.len() as u64 || (Jid != Id && Id != 0) || Jnext < 0 {
			return None;
		}
		let (Written, Saved) = (std::fs::metadata(&Pos).ok()?.modified().ok()?, std::fs::metadata(path).ok()?.modified().ok()?);
		(Written >= Saved).then_some((Jid, Jnext))

	}

	pub fn load(path: &Path) -> std::io::Result<Index> {

		let Bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "not an index file");
		let File = std::fs::File::open(path)?;
		let Size = File.metadata()?.len() as usize;
		let mut F = std::io::BufReader::with_capacity(1 << 20, File);
		let mut Magic = [0u8; 8];
		F.read_exact(&mut Magic)?;
		let V1 = &Magic == Self::MAGIC_V1;
		if !V1 && &Magic != Self::MAGIC {
			return Err(Bad());
		}
		let Rl = read_u32(&mut F)? as usize;
		if Rl > 4096 {
			return Err(Bad());
		}
		let mut Root = vec![0u8; Rl];
		F.read_exact(&mut Root)?;
		let Root = PathBuf::from(String::from_utf8_lossy(&Root).into_owned());
		let N = read_u64(&mut F)? as usize;
		if V1 {
			let Nl = read_u64(&mut F)? as usize;
			if N.checked_mul(11).and_then(|X| X.checked_add(Nl)).is_none_or(|X| X > Size) {
				return Err(Bad());
			}
			return Self::load_v1(&mut F, Root, N, Nl).map_err(|_| Bad());
		}
		let K = read_u64(&mut F)? as usize;
		let Pl = read_u64(&mut F)? as usize;
		if N.checked_mul(9).and_then(|X| X.checked_add(K.checked_add(1)?.checked_mul(4)?)).and_then(|X| X.checked_add(Pl)).and_then(|X| X.checked_add(24)).is_none_or(|X| X > Size) || N == 0 {
			return Err(Bad());
		}
		let Parent = read_vec_u32(&mut F, N)?;
		let NameId = read_vec_u32(&mut F, N)?;
		let mut Flags = vec![0u8; N];
		F.read_exact(&mut Flags)?;
		let Off = read_vec_u32(&mut F, K + 1)?;
		let mut Pool = vec![0u8; Pl];
		F.read_exact(&mut Pool)?;
		if Off[0] != 0 || Off[K] as usize != Pl || Off.windows(2).any(|W| W[0] > W[1]) || std::str::from_utf8(&Pool).is_err() {
			return Err(Bad());
		}
		let Text = std::str::from_utf8(&Pool).unwrap_or("");
		if Off.iter().any(|&O| !Text.is_char_boundary(O as usize)) {
			return Err(Bad());
		}
		if (0..N).any(|I| NameId[I] as usize >= K || (Parent[I] != NONE && Parent[I] as usize >= N)) {
			return Err(Bad());
		}
		let Jid = read_u64(&mut F)?;
		let Jnext = read_u64(&mut F)? as i64;
		let Nf = read_u64(&mut F)? as usize;
		if Nf > N {
			return Err(Bad());
		}
		let mut Frns = vec![0u64; Nf];
		F.read_exact(as_bytes_mut(&mut Frns))?;
		let Nodes = read_vec_u32(&mut F, Nf)?;
		if Nodes.iter().any(|&V| V as usize >= N) {
			return Err(Bad());
		}
		let Removed = Flags.iter().filter(|&&F| F & 128u8 != 0).count();
		let mut Names = Names { pool: Pool, off: Off, lookup: IdTable::new() };
		Names.rebuild_lookup();
		let Journal = (Jnext >= 0).then_some((Jid, Jnext));
		let mut Ix = Index { root: Root, parent: Parent, name_id: NameId, flags: Flags, names: Names, dirs: IdTable::new(), removed: Removed, frn: Frns.into_iter().zip(Nodes).collect(), journal: Journal, generation: 0 };
		Ix.index_dirs();
		if let Some(P) = Ix.read_position(path) {
			Ix.journal = Some(P);
		}
		Ok(Ix)

	}

	fn load_v1(F: &mut impl Read, Root: PathBuf, N: usize, Nl: usize) -> std::io::Result<Index> {

		let Bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "not an index file");
		let Parent = read_vec_u32(F, N)?;
		let NameOff = read_vec_u32(F, N)?;
		let mut NameLen = vec![0u16; N];
		F.read_exact(as_bytes_mut(&mut NameLen))?;
		let mut Flags = vec![0u8; N];
		F.read_exact(&mut Flags)?;
		let mut Pool = vec![0u8; Nl];
		F.read_exact(&mut Pool)?;
		let Text = std::str::from_utf8(&Pool).map_err(|_| Bad())?;
		let mut Ix = Index::empty(Root);
		Ix.parent = Parent;
		Ix.flags = Flags;
		Ix.name_id = Vec::with_capacity(N);
		for I in 0..N {
			let (O, L) = (NameOff[I] as usize, NameLen[I] as usize);
			let Name = Text.get(O..O + L).ok_or_else(Bad)?;
			if Ix.parent[I] != NONE && Ix.parent[I] as usize >= N {
				return Err(Bad());
			}
			let Id = Ix.names.intern(Name.as_bytes());
			Ix.name_id.push(Id);
		}
		Ix.removed = Ix.flags.iter().filter(|&&F| F & 128u8 != 0).count();
		Ix.index_dirs();
		Ix.shrink();
		Ok(Ix)

	}
}

fn keep_best_hits(Hits: &mut Vec<(i32, u32, u32)>, Max: usize) {

	let Compare = |a: &(i32, u32, u32), B: &(i32, u32, u32)| B.0.cmp(&a.0).then(a.1.cmp(&B.1)).then(a.2.cmp(&B.2));
	if Max == 0 {
		Hits.clear();
		return;
	}
	if Hits.len() >= 256 && Max <= Hits.len() / 4 {
		if Hits.is_sorted_by(|a, B| Compare(a, B).is_le()) {
			Hits.truncate(Max);
			return;
		}
		if Hits.is_sorted_by(|a, B| Compare(a, B).is_ge()) {
			let Start = Hits.len() - Max;
			Hits.copy_within(Start.., 0);
			Hits.truncate(Max);
			Hits.reverse();
			return;
		}
		Hits.select_nth_unstable_by(Max, Compare);
		Hits.truncate(Max);
	}
	Hits.sort_unstable_by(Compare);
	Hits.truncate(Max);

}

fn pos_checksum(B: &[u8]) -> u64 {
	B.iter().fold(0xcbf2_9ce4_8422_2325u64, |H, &X| (H ^ X as u64).wrapping_mul(0x0100_0000_01b3))
}

fn read_u32(R: &mut impl Read) -> std::io::Result<u32> {

	let mut B = [0u8; 4];
	R.read_exact(&mut B)?;
	Ok(u32::from_le_bytes(B))

}

fn read_u64(R: &mut impl Read) -> std::io::Result<u64> {

	let mut B = [0u8; 8];
	R.read_exact(&mut B)?;
	Ok(u64::from_le_bytes(B))

}

fn as_bytes<T: Copy>(V: &[T]) -> &[u8] {
	unsafe { std::slice::from_raw_parts(V.as_ptr() as *const u8, std::mem::size_of_val(V)) }
}

fn as_bytes_mut<T: Copy>(V: &mut [T]) -> &mut [u8] {
	unsafe { std::slice::from_raw_parts_mut(V.as_mut_ptr() as *mut u8, std::mem::size_of_val(V)) }
}

fn read_vec_u32(R: &mut impl Read, N: usize) -> std::io::Result<Vec<u32>> {

	let mut V = vec![0u32; N];
	R.read_exact(as_bytes_mut(&mut V))?;
	Ok(V)

}

#[cfg(test)]
mod tests {
	use super::*;

	fn tree(Tag: &str) -> PathBuf {

		let Root = std::env::temp_dir().join(format!("fw-nameindex-{Tag}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		for (Dir, Files) in [("", vec!["Rapor.pdf", "notlar.txt"]), ("Proje", vec!["main.rs", "RAPOR eski.docx"]), ("Proje/Çizimler", vec!["ışık.png", "İkon.svg"])] {
			let d = Root.join(Dir);
			std::fs::create_dir_all(&d).unwrap();
			for F in Files {
				std::fs::write(d.join(F), b"x").unwrap();
			}
		}
		Root

	}

	fn names(V: &[PathBuf]) -> Vec<String> {

		let mut N: Vec<String> = V.iter().map(|P| P.file_name().unwrap().to_string_lossy().into_owned()).collect();
		N.sort();
		N

	}

	#[test]
	fn builds_and_finds_case_insensitively() {

		let Root = tree("find");
		let Ix = Index::build(&Root, &AtomicBool::new(false));
		assert_eq!(Ix.live(), 9);
		assert_eq!(names(&Ix.search("rapor", None, false, 100).unwrap()), ["RAPOR eski.docx", "Rapor.pdf"]);
		assert_eq!(names(&Ix.search("IŞIK", None, false, 100).unwrap()), ["ışık.png"]);
		assert_eq!(names(&Ix.search("*.rs", None, false, 100).unwrap()), ["main.rs"]);
		assert_eq!(names(&Ix.search("rapor", Some(&Root.join("Proje")), false, 100).unwrap()), ["RAPOR eski.docx"]);
		assert!(Ix.search("rapor", Some(&Root.join("yok")), false, 100).is_none());
		let P = Ix.search("main", None, false, 10).unwrap();
		assert_eq!(P, [Root.join("Proje").join("main.rs")]);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn the_build_counts_its_entries() {

		let Root = tree("count");
		let Progress = AtomicUsize::new(0);
		let Ix = Index::build_counting(&Root, &AtomicBool::new(false), &Progress);
		assert_eq!(Progress.load(Ordering::Relaxed), Ix.live());
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn the_walk_enters_cloud_folders_but_not_junctions() {

		let Dir = attrs::DIRECTORY | attrs::REPARSE_POINT;
		assert!(enters(flags_of(attrs::DIRECTORY, 0)));
		assert!(enters(flags_of(Dir, 0x9000_601a)), "a OneDrive folder is searched (issue 1634)");
		assert!(!enters(flags_of(Dir, 0xA000_0003)), "a junction is listed, not entered");
		assert!(!enters(flags_of(Dir, 0xA000_000C)), "a symbolic link is listed, not entered");
		assert!(!enters(flags_of(Dir, 0x9000_1018)), "a Windows Sandbox image folder is listed, not entered (issue 5489)");
		assert!(!enters(flags_of(attrs::REPARSE_POINT, 0x9000_601a)), "a cloud file is no folder");

	}

	#[test]
	fn a_cloud_reparse_folder_is_marked_and_a_junction_is_not() {

		let Dir = attrs::DIRECTORY | attrs::REPARSE_POINT;
		assert_eq!(flags_of(Dir, 0x9000_601a) & 8u8, 8u8);
		assert_eq!(flags_of(Dir, 0x9000_001a) & 8u8, 8u8);
		assert_eq!(flags_of(Dir, 0x9000_1018) & 8u8, 0);
		assert_eq!(flags_of(Dir, 0xA000_0003) & 8u8, 0);
		assert_eq!(flags_of(Dir, 0xA000_000C) & 8u8, 0);
		let F = flags_of(attrs::REPARSE_POINT, 0x9000_601a);
		assert_eq!(F & 8u8, 8u8);
		assert_eq!(F & 1u8, 0);

	}

	#[test]
	fn a_junction_is_listed_but_its_contents_are_not() {

		let Root = tree("junction");
		let Target = std::env::temp_dir().join(format!("fw-nameindex-junction-target-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Target);
		std::fs::create_dir_all(Target.join("ic")).unwrap();
		std::fs::write(Target.join("ic").join("derin.txt"), b"x").unwrap();
		let Link = Root.join("Baglanti");
		let Out = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&Link).arg(&Target).output().unwrap();
		assert!(Out.status.success(), "mklink /J failed: {}", String::from_utf8_lossy(&Out.stderr));
		let Ix = Index::build(&Root, &AtomicBool::new(false));
		assert_eq!(Ix.search("Baglanti", None, false, 10).unwrap().len(), 1);
		assert!(Ix.search("derin", None, false, 10).unwrap().is_empty());
		std::fs::remove_dir_all(&Root).unwrap();
		let _ = std::fs::remove_dir_all(&Target);

	}

	#[test]
	fn left_out_folders_stay_out_after_changes() {

		let Root = tree("skipout");
		std::fs::create_dir_all(Root.join("node_modules/pkg")).unwrap();
		std::fs::write(Root.join("node_modules/pkg/index.js"), b"x").unwrap();
		let mut Ix = Index::build(&Root, &AtomicBool::new(false));
		std::fs::write(Root.join("node_modules/yeni.js"), b"x").unwrap();
		Ix.refresh_dirs(&[Root.join("node_modules"), Root.join("node_modules/pkg")], &AtomicBool::new(false));
		assert!(names(&Ix.search("js", None, false, 100).unwrap()).is_empty());
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn a_built_in_exclusion_can_be_switched_off() {

		let Root = tree("letin");
		for d in [".Gradle/caches", ".rustup/toolchains", "$Recycle.Bin/S-1-5"] {
			std::fs::create_dir_all(Root.join(d)).unwrap();
			std::fs::write(Root.join(d).join("derin.txt"), b"x").unwrap();
		}
		let Found = || Index::build(&Root, &AtomicBool::new(false)).search("derin", None, true, 100).unwrap();
		assert!(Found().is_empty());
		set_let_in(&[".gradle".into(), "$recycle.bin".into()]);
		let Now = Found();
		let Inside = skipped(&Root.join(".Gradle"));
		set_let_in(&[]);
		assert_eq!(Now, [Root.join(".Gradle").join("caches").join("derin.txt")]);
		assert!(!Inside, "a search inside it asks the index");
		assert!(skipped(&Root.join(".Gradle")));
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn a_folder_made_again_is_read_anew() {

		let Root = tree("again");
		let mut Ix = Index::build(&Root, &AtomicBool::new(false));
		if Ix.frn.is_empty() {
			eprintln!("no file ids on this volume, skipped");
			std::fs::remove_dir_all(&Root).unwrap();
			return;
		}
		std::fs::remove_dir_all(Root.join("Proje")).unwrap();
		std::fs::create_dir_all(Root.join("Proje")).unwrap();
		std::fs::write(Root.join("Proje/yepyeni.txt"), b"x").unwrap();
		Ix.refresh_dirs(&[Root.clone()], &AtomicBool::new(false));
		assert_eq!(names(&Ix.search("yepyeni", None, false, 10).unwrap()), ["yepyeni.txt"]);
		assert!(Ix.search("main", None, false, 10).unwrap().is_empty());
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn stale_refresh_is_dropped_and_searches_go_on() {

		let Root = tree("locked");
		let mut Ix = Index::build(&Root, &AtomicBool::new(false));
		std::fs::write(Root.join("sonradan.txt"), b"x").unwrap();
		let Plan = Ix.plan_refresh(&[Root.clone()]);
		let R = read_refresh(Plan, &AtomicBool::new(false));
		Ix.compact();
		assert!(!Ix.apply_refresh(R));
		assert!(Ix.search("sonradan", None, false, 10).unwrap().is_empty());
		let Lock = parking_lot::RwLock::new(Some(Ix));
		let Held = Lock.read();
		let Plan = Held.as_ref().unwrap().plan_refresh(&[Root.clone()]);
		let R = read_refresh(Plan, &AtomicBool::new(false));
		drop(Held);
		assert!(Lock.write().as_mut().unwrap().apply_refresh(R));
		assert_eq!(names(&Lock.read().as_ref().unwrap().search("sonradan", None, false, 10).unwrap()), ["sonradan.txt"]);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	#[ignore]
	fn index_memory() {

		let P = std::env::var("FW_INDEX").unwrap();
		let t = std::time::Instant::now();
		let Ix = Index::load(Path::new(&P)).unwrap();
		let Mb = |B: usize| B as f64 / (1 << 20) as f64;
		println!("load {:.0} ms; entries {} (live {}), distinct names {}", t.elapsed().as_secs_f64() * 1000.0, Ix.len(), Ix.live(), Ix.distinct_names());
		println!("parent {:.1} MB, name_id {:.1} MB, flags {:.1} MB", Mb(Ix.parent.capacity() * 4), Mb(Ix.name_id.capacity() * 4), Mb(Ix.flags.capacity()));
		println!("names: pool {:.1} MB, offsets {:.1} MB, lookup {:.1} MB", Mb(Ix.names.pool.capacity()), Mb(Ix.names.off.capacity() * 4), Mb(Ix.names.lookup.memory()));
		println!("dirs table {:.1} MB, frn map {} entries ~{:.1} MB; total {:.1} MB", Mb(Ix.dirs.memory()), Ix.frn.len(), Mb(Ix.frn.capacity() * 13), Mb(Ix.memory()));
		for Q in ["rapor", "a", "zzzzqx", "*.pdf"] {
			let t = std::time::Instant::now();
			let N = Ix.search(Q, None, false, 3000).map_or(0, |V| V.len());
			println!("search {Q:?}: {N} hits in {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
		}

	}

	#[test]
	fn ranked_search_puts_the_best_first() {

		let Root = tree("ranked");
		for I in 0..50 {
			std::fs::write(Root.join(format!("eski rapor {I}.txt")), b"x").unwrap();
		}
		std::fs::create_dir_all(Root.join("a/b")).unwrap();
		std::fs::write(Root.join("a/b/rapor"), b"x").unwrap();
		std::fs::write(Root.join("a/rapor"), b"x").unwrap();
		let Ix = Index::build(&Root, &AtomicBool::new(false));
		let Rank = |Name: &str| {
			let N = Name.to_lowercase();
			if N == "rapor" { Some(1000) } else if N.starts_with("rapor") { Some(800) } else if N.contains("rapor") { Some(400) } else { None }
		};
		let Got = Ix.search_ranked("rapor", None, false, 3, &Rank).unwrap();
		assert_eq!(Got[0].1, Root.join("a").join("rapor"));
		assert_eq!(Got[1].1, Root.join("a").join("b").join("rapor"));
		assert_eq!(Got[2].0, 800);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn keeping_the_best_hits_matches_a_full_sort() {
		for Len in [0u32, 1, 59, 60, 61, 255, 256, 257, 600, 2000] {
			let mut Mixed: Vec<(i32, u32, u32)> = (0..Len).map(|I| (((I * 17) % 7) as i32 - 3, (I * 13) % 11, I)).collect();
			Mixed.reverse();
			let Ordered: Vec<_> = (0..Len).map(|I| (1, 2, I)).collect();
			let Reversed: Vec<_> = Ordered.iter().rev().copied().collect();
			for Hits in [&Mixed, &Ordered, &Reversed] {
				for Max in [0, 1, 7, 60, Len as usize / 4, Len as usize / 4 + 1, Len as usize, Len as usize + 1, usize::MAX] {
					let mut Expected = Hits.clone();
					Expected.sort_unstable_by(|a, B| B.0.cmp(&a.0).then(a.1.cmp(&B.1)).then(a.2.cmp(&B.2)));
					Expected.truncate(Max);
					let mut Got = Hits.clone();
					keep_best_hits(&mut Got, Max);
					assert_eq!(Got, Expected, "len {Len}, max {Max}");
				}
			}
		}
	}

	fn ranked_on_one_thread(Ix: &Index, Pattern: &str, Max: usize, Rank: &(dyn Fn(&str) -> Option<i32> + Sync)) -> Vec<(i32, PathBuf, bool)> {

		let (Matched, _) = Ix.name_matches(Pattern);
		let mut Scored: Vec<(i32, u32)> = Vec::new();
		for (W, &Word) in Matched.iter().enumerate() {
			for B in (0..64).filter(|B| Word >> B & 1 != 0) {
				let K = (W * 64 + B) as u32;
				if let Some(Sc) = Rank(std::str::from_utf8(Ix.names.get(K)).unwrap_or("")) {
					Scored.push((Sc, K));
				}
			}
		}
		Scored.sort_unstable_by(|a, B| B.0.cmp(&a.0));
		Scored.truncate(600);
		let ScoreOf: HashMap<u32, i32> = Scored.iter().map(|&(Sc, K)| (K, Sc)).collect();
		let mut Hits: Vec<(i32, u32, u32)> = (1..Ix.parent.len() as u32)
			.filter(|&I| Ix.flags[I as usize] & 128u8 == 0 && Ix.valid(I, false, None))
			.filter_map(|I| Some((*ScoreOf.get(&Ix.name_id[I as usize])?, Ix.depth(I), I)))
			.collect();
		Hits.sort_unstable_by(|a, B| B.0.cmp(&a.0).then(a.1.cmp(&B.1)).then(a.2.cmp(&B.2)));
		Hits.into_iter().take(Max).map(|(Sc, _, I)| (Sc, Ix.path(I), Ix.flags[I as usize] & 1u8 != 0)).collect()

	}

	#[test]
	fn ranked_search_on_all_threads_keeps_its_results() {

		let Root = std::env::temp_dir().join(format!("fw-nameindex-ties-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Root);
		for d in 0..3 {
			let Dir = Root.join(format!("klasör {d}"));
			std::fs::create_dir_all(&Dir).unwrap();
			for I in 0..500 {
				std::fs::write(Dir.join(format!("a{} {d}-{I}.txt", "x".repeat(I % 7))), b"x").unwrap();
			}
		}
		let Ix = Index::build(&Root, &AtomicBool::new(false));
		let Rank = |Name: &str| Name.contains('a').then(|| (Name.len() % 3) as i32);
		for Max in [0, 10, 60, 150, 151, 700, 5000] {
			let Got = Ix.search_ranked_entries("a", None, false, false, Max, &Rank).unwrap();
			assert_eq!(Got, ranked_on_one_thread(&Ix, "a", Max, &Rank), "max {Max}");
		}
		assert_eq!(Ix.search_ranked_entries("a", None, false, false, 5000, &Rank).unwrap().len(), 600);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn follows_changes_and_survives_saving() {

		let Root = tree("change");
		let mut Ix = Index::build(&Root, &AtomicBool::new(false));
		std::fs::remove_file(Root.join("notlar.txt")).unwrap();
		std::fs::write(Root.join("yeni rapor.md"), b"x").unwrap();
		std::fs::create_dir_all(Root.join("Arşiv/2026")).unwrap();
		std::fs::write(Root.join("Arşiv/2026/eski rapor.pdf"), b"x").unwrap();
		std::fs::remove_dir_all(Root.join("Proje")).unwrap();
		Ix.refresh_dirs(std::slice::from_ref(&Root), &AtomicBool::new(false));
		assert!(Ix.search("notlar", None, false, 10).unwrap().is_empty());
		assert!(Ix.search("main", None, false, 10).unwrap().is_empty());
		assert_eq!(names(&Ix.search("rapor", None, false, 10).unwrap()), ["Rapor.pdf", "eski rapor.pdf", "yeni rapor.md"]);
		let File = Root.with_extension("rfidx");
		Ix.save(&File).unwrap();
		let mut Back = Index::load(&File).unwrap();
		assert_eq!(names(&Back.search("rapor", None, false, 10).unwrap()), ["Rapor.pdf", "eski rapor.pdf", "yeni rapor.md"]);
		Back.compact();
		assert_eq!(Back.removed, 0);
		assert_eq!(names(&Back.search("rapor", None, false, 10).unwrap()), ["Rapor.pdf", "eski rapor.pdf", "yeni rapor.md"]);
		assert_eq!(Back.search("eski", Some(&Root.join("Arşiv")), false, 10).unwrap(), [Root.join("Arşiv/2026/eski rapor.pdf")]);
		std::fs::remove_file(&File).unwrap();
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn caches_are_left_out_but_still_searchable_by_walking() {

		let Root = tree("skip");
		std::fs::create_dir_all(Root.join("web/node_modules/lodash")).unwrap();
		std::fs::write(Root.join("web/node_modules/lodash/rapor.js"), b"x").unwrap();
		std::fs::create_dir_all(Root.join("build")).unwrap();
		std::fs::write(Root.join("build/CACHEDIR.TAG"), b"Signature: 8a477f597d28d172789f06886806bc55").unwrap();
		std::fs::write(Root.join("build/rapor.o"), b"x").unwrap();
		let Ix = Index::build(&Root, &AtomicBool::new(false));
		assert_eq!(names(&Ix.search("node_modules", None, false, 10).unwrap()), ["node_modules"]);
		assert_eq!(names(&Ix.search("rapor", None, false, 10).unwrap()), ["RAPOR eski.docx", "Rapor.pdf"]);
		assert!(Ix.search("rapor", Some(&Root.join("web/node_modules")), false, 10).is_none());
		assert!(Ix.search("rapor", Some(&Root.join("build")), false, 10).is_none());
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn id_table_finds_inserts_and_removes_like_a_set() {

		let hash = |Id: u32| (Id % 37) as u64 * 0x9e37_79b9;
		let mut t = IdTable::new();
		let mut Model = std::collections::HashSet::new();
		let mut X = 12345u32;
		for Step in 0..20_000 {
			X = X.wrapping_mul(1_103_515_245).wrapping_add(12345);
			let Id = (X >> 8) % 500;
			if Model.contains(&Id) && Step % 3 != 0 {
				t.remove(hash(Id), Id, hash);
				Model.remove(&Id);
			} else if !Model.contains(&Id) {
				t.insert(hash(Id), Id, hash);
				Model.insert(Id);
			}
			if Step % 997 == 0 {
				for Probe in 0..500 {
					assert_eq!(t.find(hash(Probe), |i| i == Probe).is_some(), Model.contains(&Probe), "step {Step}, id {Probe}");
				}
			}
		}
		assert_eq!(t.len, Model.len());

	}

	#[test]
	fn names_are_stored_once_and_old_files_convert() {

		let Root = tree("names");
		for d in ["a", "b", "c"] {
			std::fs::create_dir_all(Root.join(d)).unwrap();
			std::fs::write(Root.join(d).join("README.md"), b"x").unwrap();
		}
		let Ix = Index::build(&Root, &AtomicBool::new(false));
		assert_eq!(names(&Ix.search("readme", None, false, 10).unwrap()), ["README.md"; 3]);
		assert_eq!(Ix.distinct_names(), 13);
		let File = Root.with_extension("v1.rfidx");
		{
			let mut F = std::fs::File::create(&File).unwrap();
			let R = Ix.root.to_string_lossy();
			let N = Ix.parent.len();
			let mut Pool = Vec::new();
			let (mut Offs, mut Lens) = (Vec::new(), Vec::new());
			for I in 0..N as u32 {
				Offs.push(Pool.len() as u32);
				Lens.push(Ix.name(I).len() as u16);
				Pool.extend_from_slice(Ix.name(I).as_bytes());
			}
			F.write_all(Index::MAGIC_V1).unwrap();
			F.write_all(&(R.len() as u32).to_le_bytes()).unwrap();
			F.write_all(R.as_bytes()).unwrap();
			F.write_all(&(N as u64).to_le_bytes()).unwrap();
			F.write_all(&(Pool.len() as u64).to_le_bytes()).unwrap();
			F.write_all(as_bytes(&Ix.parent)).unwrap();
			F.write_all(as_bytes(&Offs)).unwrap();
			F.write_all(as_bytes(&Lens)).unwrap();
			F.write_all(&Ix.flags).unwrap();
			F.write_all(&Pool).unwrap();
		}
		let Back = Index::load(&File).unwrap();
		assert_eq!(Back.distinct_names(), 13);
		assert_eq!(Back.search("readme", Some(&Root.join("b")), false, 10).unwrap(), [Root.join("b").join("README.md")]);
		let Bytes = std::fs::read(&File).unwrap();
		std::fs::write(&File, &Bytes[..Bytes.len() - 3]).unwrap();
		assert!(Index::load(&File).is_err());
		std::fs::remove_file(&File).unwrap();
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn catches_up_from_the_change_journal() {

		let Root = tree("journal");
		if crate::usn::query(&Root).is_none() {
			eprintln!("no change journal here, skipped");
			return;
		}
		let Ix = Index::build(&Root, &AtomicBool::new(false));
		assert!(Ix.journal().is_some());
		let File = Root.with_extension("j.rfidx");
		Ix.save(&File).unwrap();
		drop(Ix);
		std::fs::write(Root.join("Proje/Çizimler/yeni rapor.png"), b"x").unwrap();
		std::fs::create_dir_all(Root.join("Yeni/İç")).unwrap();
		std::fs::write(Root.join("Yeni/İç/rapor özet.txt"), b"x").unwrap();
		std::fs::remove_file(Root.join("Rapor.pdf")).unwrap();
		std::fs::rename(Root.join("Proje"), Root.join("Projeler")).unwrap();
		let mut Back = Index::load(&File).unwrap();
		let Changed = Back.catch_up(&AtomicBool::new(false)).unwrap();
		assert!(Changed >= 1);
		let Found = Back.search("rapor", None, false, 20).unwrap();
		assert_eq!(names(&Found), ["RAPOR eski.docx", "rapor özet.txt", "yeni rapor.png"]);
		assert!(Found.contains(&Root.join("Projeler/Çizimler/yeni rapor.png")), "{Found:?}");
		assert_eq!(Back.catch_up(&AtomicBool::new(false)).unwrap(), 0);
		Back.save(&File).unwrap();
		let (Jid, Next) = Back.journal().unwrap();
		Back.set_journal_next(Next + 1);
		assert!(Back.save_position(&File).unwrap());
		assert_eq!(Index::load(&File).unwrap().journal(), Some((Jid, Next + 1)));
		Back.push(0, "başka", 0);
		assert!(!Back.save_position(&File).unwrap());
		let _ = std::fs::remove_file(Index::position_file(&File));
		std::fs::remove_file(&File).unwrap();
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn position_saves_leave_the_index_file_untouched() {

		let Root = tree("pos-untouched");
		let mut Ix = Index::build(&Root, &AtomicBool::new(false));
		Ix.journal = Some((7, 100));
		let File = Root.with_extension("pu.rfidx");
		Ix.save(&File).unwrap();
		let (Bytes, Stamp) = (std::fs::read(&File).unwrap(), std::fs::metadata(&File).unwrap().modified().unwrap());
		std::thread::sleep(std::time::Duration::from_millis(30));
		for Step in 1..=5 {
			Ix.set_journal_next(100 + Step);
			assert!(Ix.save_position(&File).unwrap());
		}
		assert_eq!(std::fs::read(&File).unwrap(), Bytes, "the index file's bytes");
		assert_eq!(std::fs::metadata(&File).unwrap().modified().unwrap(), Stamp, "the index file's modified time");
		assert_eq!(Index::load(&File).unwrap().journal(), Some((7, 105)));
		let _ = std::fs::remove_file(Index::position_file(&File));
		std::fs::remove_file(&File).unwrap();
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn a_bad_position_file_is_ignored() {

		let Root = tree("pos-bad");
		let mut Ix = Index::build(&Root, &AtomicBool::new(false));
		Ix.journal = Some((7, 100));
		let File = Root.with_extension("pb.rfidx");
		let Pos = Index::position_file(&File);
		Ix.save(&File).unwrap();
		Ix.set_journal_next(200);
		assert!(Ix.save_position(&File).unwrap());
		let Good = std::fs::read(&Pos).unwrap();
		assert_eq!(Index::load(&File).unwrap().journal(), Some((7, 200)));
		std::fs::write(&Pos, &Good[..Good.len() - 5]).unwrap();
		assert_eq!(Index::load(&File).unwrap().journal(), Some((7, 100)));
		let mut Flipped = Good.clone();
		Flipped[Good.len() - 12] ^= 1;
		std::fs::write(&Pos, &Flipped).unwrap();
		assert_eq!(Index::load(&File).unwrap().journal(), Some((7, 100)));
		let mut Other = Index::build(&Root, &AtomicBool::new(false));
		Other.journal = Some((8, 300));
		std::fs::write(&Pos, Other.position_bytes()).unwrap();
		assert_eq!(Index::load(&File).unwrap().journal(), Some((7, 100)));
		Other.journal = Some((7, 300));
		Other.push(0, "başka", 0);
		std::fs::write(&Pos, Other.position_bytes()).unwrap();
		assert_eq!(Index::load(&File).unwrap().journal(), Some((7, 100)));
		std::fs::write(&Pos, &Good).unwrap();
		assert_eq!(Index::load(&File).unwrap().journal(), Some((7, 200)));
		std::thread::sleep(std::time::Duration::from_millis(30));
		let Again = std::fs::read(&File).unwrap();
		std::fs::write(&File, &Again).unwrap();
		assert_eq!(Index::load(&File).unwrap().journal(), Some((7, 100)));
		std::fs::remove_file(&Pos).unwrap();
		std::fs::remove_file(&File).unwrap();
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn a_whole_save_replaces_the_position_file() {

		let Root = tree("pos-whole");
		let mut Ix = Index::build(&Root, &AtomicBool::new(false));
		Ix.journal = Some((7, 100));
		let File = Root.with_extension("pw.rfidx");
		Ix.save(&File).unwrap();
		Ix.set_journal_next(150);
		assert!(Ix.save_position(&File).unwrap());
		assert!(Index::position_file(&File).exists());
		Ix.push(0, "yeni", 0);
		Ix.set_journal_next(180);
		Ix.save(&File).unwrap();
		assert!(!Index::position_file(&File).exists());
		assert_eq!(Index::load(&File).unwrap().journal(), Some((7, 180)));
		Ix.push(0, "daha yeni", 0);
		assert!(!Ix.save_position(&File).unwrap());
		std::fs::remove_file(&File).unwrap();
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn an_unchanged_index_with_no_journal_is_not_written_again() {

		let Root = std::env::temp_dir().join(format!("fw-nojournal-{}", std::process::id()));
		std::fs::create_dir_all(Root.join("a")).unwrap();
		std::fs::write(Root.join("a/b.txt"), b"x").unwrap();
		let mut Ix = Index::build(&Root, &AtomicBool::new(false));
		Ix.journal = None;
		let File = Root.with_extension("nj.rfidx");
		Ix.save(&File).unwrap();
		let Before = std::fs::read(&File).unwrap();
		assert!(Ix.save_position(&File).unwrap(), "nothing to write: the file is current");
		assert_eq!(std::fs::read(&File).unwrap(), Before);
		Ix.push(0, "yeni", 0);
		assert!(!Ix.save_position(&File).unwrap(), "another shape: written whole");
		std::fs::remove_file(&File).unwrap();
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn builds_from_the_mft_as_a_walk_would() {

		use crate::mft::tests::{file_name_attr, make_record, std_info};
		use crate::mft::{ATTR_FILE_NAME, ATTR_STANDARD_INFORMATION, FLAG_DIRECTORY, FLAG_IN_USE, Table, fixup, parse_record};
		const D: u16 = FLAG_IN_USE | FLAG_DIRECTORY;
		let mut t = Table::default();
		for (Number, Flags, Attrs, Names) in [
			(5u64, D, 0x16, vec![(5u64, ".")]),
			(11, D, 0x06, vec![(5, "$Extend")]),
			(20, D, 0x10, vec![(5, "Proje")]),
			(21, FLAG_IN_USE, 0x20, vec![(20, "main.rs")]),
			(22, D, 0x10, vec![(20, "node_modules")]),
			(23, FLAG_IN_USE, 0x20, vec![(22, "x.js")]),
			(24, FLAG_IN_USE, 0x22, vec![(5, "Rapor.pdf")]),
			(25, FLAG_IN_USE, 0x20, vec![(5, "a.txt"), (20, "a.txt")]),
			(26, D, 0x10, vec![(5, "cache")]),
			(27, FLAG_IN_USE, 0x20, vec![(26, "CACHEDIR.TAG")]),
			(28, FLAG_IN_USE, 0x20, vec![(26, "big.o")]),
			(29, 0, 0x20, vec![(5, "deleted.txt")]),
		] {
			let mut a = vec![(ATTR_STANDARD_INFORMATION, std_info(0, 0, Attrs))];
			a.extend(Names.iter().map(|(P, N)| (ATTR_FILE_NAME, file_name_attr(*P, N, 1))));
			let mut Rec = make_record(Flags, 0, &a);
			assert!(fixup(&mut Rec, 512));
			if let Some(R) = parse_record(&Rec, Number) {
				t.add(R);
			}
		}
		let Root = PathBuf::from("Z:\\");
		let Ix = Index::from_mft(&Root, &t, Some((1, 2)), &AtomicBool::new(false));
		assert_eq!(Ix.live(), 8);
		assert_eq!(Ix.search("a.txt", None, false, 10).unwrap(), [Root.join("a.txt"), Root.join("Proje").join("a.txt")]);
		assert_eq!(Ix.search("main", None, false, 10).unwrap(), [Root.join("Proje").join("main.rs")]);
		assert!(Ix.search("x.js", None, false, 10).unwrap().is_empty(), "inside a folder left out");
		assert!(Ix.search("big", None, false, 10).unwrap().is_empty(), "inside a cache folder");
		assert_eq!(Ix.search("cache", None, false, 10).unwrap(), [Root.join("cache")], "the cache folder itself is found");
		assert!(Ix.search("Extend", None, true, 10).unwrap().is_empty(), "the file system's own files");
		assert!(Ix.search("deleted", None, true, 10).unwrap().is_empty(), "a free record");
		assert!(Ix.search("Rapor", None, false, 10).unwrap().is_empty(), "hidden");
		assert_eq!(Ix.search("Rapor", None, true, 10).unwrap().len(), 1);
		assert_eq!(Ix.journal(), Some((1, 2)));
		assert_eq!(Ix.frn.get(&t.file_id(20)), Ix.node_of(&Root.join("Proje")).as_ref());
		assert!((1..Ix.parent.len()).all(|i| (Ix.parent[i] as usize) < i));

	}

	#[test]
	fn hidden_entries_need_asking() {

		let Root = tree("hidden");
		let Secret = Root.join("gizli");
		std::fs::create_dir_all(&Secret).unwrap();
		std::fs::write(Secret.join("rapor gizli.txt"), b"x").unwrap();
		use std::os::windows::ffi::OsStrExt;
		let W: Vec<u16> = Secret.as_os_str().encode_wide().chain([0]).collect();
		unsafe {
			let _ = windows::Win32::Storage::FileSystem::SetFileAttributesW(windows::core::PCWSTR(W.as_ptr()), windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN);
		}
		let Ix = Index::build(&Root, &AtomicBool::new(false));
		assert!(!names(&Ix.search("gizli", None, false, 10).unwrap()).contains(&"rapor gizli.txt".to_string()));
		assert!(names(&Ix.search("gizli", None, true, 10).unwrap()).contains(&"rapor gizli.txt".to_string()));
		assert_eq!(names(&Ix.search("rapor", Some(&Secret), false, 10).unwrap()), ["rapor gizli.txt"]);
		std::fs::remove_dir_all(&Root).unwrap();

	}

	#[test]
	fn search_ranked_entries_reports_kind_and_filters_dirs_only() {

		let Root = tree("ranked-entries");
		std::fs::create_dir_all(Root.join("notes_dir")).unwrap();
		std::fs::write(Root.join("notes_file.txt"), b"x").unwrap();
		let Ix = Index::build(&Root, &AtomicBool::new(false));
		let Rank = |_: &str| Some(100);
		let Both = Ix.search_ranked_entries("notes", None, false, false, 10, &Rank).unwrap();
		assert_eq!(Both.len(), 2);
		assert!(Both.iter().any(|(_, p, d)| p.ends_with("notes_dir") && *d));
		assert!(Both.iter().any(|(_, p, d)| p.ends_with("notes_file.txt") && !*d));
		let Dirs = Ix.search_ranked_entries("notes", None, false, true, 10, &Rank).unwrap();
		assert_eq!(Dirs.len(), 1);
		assert!(Dirs[0].1.ends_with("notes_dir") && Dirs[0].2);
		std::fs::remove_dir_all(&Root).unwrap();

	}
}

impl Index {
	pub fn heaviest(&self, N: usize, DepthLimit: usize) -> Vec<(PathBuf, usize)> {

		let Len = self.parent.len();
		let mut Count = vec![0usize; Len];
		for I in (1..Len).rev() {
			if self.flags[I] & 128u8 == 0 {
				let P = self.parent[I];
				if P != NONE {
					Count[P as usize] += Count[I] + 1;
				}
			}
		}
		let Depth = |mut I: u32| {
			let mut d = 0;
			while I != 0 && I != NONE {
				d += 1;
				I = self.parent[I as usize];
			}
			d
		};
		let mut V: Vec<(u32, usize)> = (1..Len as u32).filter(|&I| self.flags[I as usize] & 1u8 != 0 && Depth(I) <= DepthLimit).map(|I| (I, Count[I as usize])).collect();
		V.sort_unstable_by(|a, B| B.1.cmp(&a.1));
		V.into_iter().take(N).map(|(I, c)| (self.path(I), c)).collect()

	}
}

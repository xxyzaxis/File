use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use parking_lot::Mutex;
use fw_core::attrs;
use windows::Win32::Foundation::{
	CloseHandle, ERROR_INVALID_FUNCTION, ERROR_INVALID_LEVEL, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, ERROR_NOT_SUPPORTED, GetLastError,
};
use windows::Win32::Storage::FileSystem::{
	CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_ID_EXTD_DIR_INFO, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ,
	FILE_SHARE_WRITE, FileIdExtdDirectoryInfo, GetDriveTypeW, GetFileInformationByHandleEx, GetVolumeInformationW,
	GetVolumePathNameW, OPEN_EXISTING,
};
use windows::core::PCWSTR;

use crate::mft::Table;
use crate::search::for_each_raw;
use crate::wide::{from_wide, long_path};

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
	ids: Vec<(u32, u128)>,
	flags: Vec<u8>,
}

struct Build<'a> {
	next: &'a AtomicU32,
	chunks: &'a Mutex<Vec<Chunk>>,
	cancel: &'a AtomicBool,
	progress: &'a Progress,
	skipped: &'a AtomicU32,
	cluster: Option<u64>,
}

struct Found {
	name: String,
	attrs: u32,
	size: u64,
	alloc: Option<u64>,
	id: u128,
}

const LIST_BUF: usize = 64 * 1024;

thread_local! {
	static LIST: RefCell<Vec<u64>> = RefCell::new(vec![0u64; LIST_BUF / 8]);
}

const EOF_AT: usize = std::mem::offset_of!(FILE_ID_EXTD_DIR_INFO, EndOfFile);
const ALLOC_AT: usize = std::mem::offset_of!(FILE_ID_EXTD_DIR_INFO, AllocationSize);
const ATTRS_AT: usize = std::mem::offset_of!(FILE_ID_EXTD_DIR_INFO, FileAttributes);
const NAME_LEN_AT: usize = std::mem::offset_of!(FILE_ID_EXTD_DIR_INFO, FileNameLength);
const ID_AT: usize = std::mem::offset_of!(FILE_ID_EXTD_DIR_INFO, FileId);
const NAME_AT: usize = std::mem::offset_of!(FILE_ID_EXTD_DIR_INFO, FileName);

fn list(Dir: &Path, F: &mut dyn FnMut(Found)) -> Result<(), u32> {

	let path = long_path(Dir);
	let Ok(H) = (unsafe {
		CreateFileW(
			PCWSTR(path.as_ptr()),
			FILE_LIST_DIRECTORY.0,
			FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
			None,
			OPEN_EXISTING,
			FILE_FLAG_BACKUP_SEMANTICS,
			None,
		)
	}) else {
		return Err(unsafe { GetLastError() }.0);
	};
	let R = LIST.with_borrow_mut(|Buf| {
		let Bytes = std::mem::size_of_val(Buf.as_slice());
		let Base = Buf.as_mut_ptr() as *mut u8;
		let mut First = true;
		loop {
			if unsafe { GetFileInformationByHandleEx(H, FileIdExtdDirectoryInfo, Base.cast(), Bytes as u32) }.is_err() {
				let e = unsafe { GetLastError() };
				break if e == ERROR_NO_MORE_FILES {
					Ok(true)
				} else if First && [ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, ERROR_INVALID_LEVEL].contains(&e) {
					Ok(false)
				} else {
					Err(e.0)
				};
			}
			First = false;
			let mut At = 0usize;
			while At + NAME_AT <= Bytes {
				let Field = |Off: usize, Len: usize| -> &[u8] { unsafe { std::slice::from_raw_parts(Base.add(At + Off), Len) } };
				let U32At = |Off: usize| u32::from_le_bytes(Field(Off, 4).try_into().unwrap());
				let U64At = |Off: usize| u64::from_le_bytes(Field(Off, 8).try_into().unwrap());
				let NameLen = (U32At(NAME_LEN_AT) as usize).min(Bytes - (At + NAME_AT)) / 2;
				let Units = Field(NAME_AT, NameLen * 2).as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c));
				let Name: String = char::decode_utf16(Units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect();
				F(Found {
					name: Name,
					attrs: U32At(ATTRS_AT),
					size: U64At(EOF_AT),
					alloc: Some(U64At(ALLOC_AT)),
					id: u128::from_le_bytes(Field(ID_AT, 16).try_into().unwrap()),
				});
				let Next = U32At(0) as usize;
				if Next == 0 {
					break;
				}
				At += Next;
			}
		}
	});
	unsafe {
		let _ = CloseHandle(H);
	}
	match R {
		Ok(true) => Ok(()),
		Ok(false) => for_each_raw(Dir, |d| {
			F(Found {
				name: from_wide(&d.cFileName),
				attrs: d.dwFileAttributes,
				size: ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64,
				alloc: None,
				id: 0,
			})
		}),
		Err(e) => Err(e),
	}

}

fn ids_name_one_file(Root: &Path) -> bool {

	let Src = crate::wide::wide(Root);
	let mut Vol = [0u16; 261];
	let mut Fs = [0u16; 32];
	unsafe {
		GetVolumePathNameW(PCWSTR(Src.as_ptr()), &mut Vol).is_ok()
			&& GetDriveTypeW(PCWSTR(Vol.as_ptr())) != 4u32
			&& GetVolumeInformationW(PCWSTR(Vol.as_ptr()), None, None, None, None, Some(&mut Fs)).is_ok()
			&& matches!(from_wide(&Fs).to_ascii_uppercase().as_str(), "NTFS" | "REFS")
	}

}

fn walk<'s>(Sc: &rayon::Scope<'s>, b: &'s Build<'s>, Dir: PathBuf, Id: u32) {

	if b.cancel.load(Ordering::Relaxed) {
		return;
	}
	let (mut Names, mut Lens, mut Sizes, mut Allocs, mut Ids, mut Flags, mut Subs) =
		(Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
	let (mut Bytes, mut Entries) = (0u64, 0u64);
	let R = list(&Dir, &mut |d| {
		if d.name == "." || d.name == ".." {
			return;
		}
		let a = d.attrs;
		if a & attrs::REPARSE_POINT != 0 {
			return;
		}
		let Name = d.name;
		let IsDir = a & attrs::DIRECTORY != 0;
		let Size = if IsDir { 0 } else { d.size };
		let Alloc = match d.alloc {
			_ if IsDir => 0,
			Some(0) if Size > 0 && a & (attrs::OFFLINE | attrs::RECALL_ON_OPEN | attrs::RECALL_ON_DATA_ACCESS) == 0 => {
				crate::fileinfo::size_on_disk(&Dir.join(&Name), Size).unwrap_or(0)
			}
			Some(N) => N,
			None => b.cluster.map_or(Size, |Cl| Size.div_ceil(Cl) * Cl),
		};
		if IsDir {
			Subs.push((Flags.len() as u32, Name.clone()));
		} else if d.id != 0 {
			Ids.push((Flags.len() as u32, d.id));
		}
		Lens.push(Name.len().min(u16::MAX as usize) as u16);
		Names.extend_from_slice(&Name.as_bytes()[..Name.len().min(u16::MAX as usize)]);
		Sizes.push(Size);
		Allocs.push(Alloc);
		Flags.push(if IsDir { 1u8 } else { 0 });
		Bytes += Size;
		Entries += 1;
	});
	if R.is_err() {
		b.skipped.fetch_add(1, Ordering::Relaxed);
	}
	if Lens.is_empty() {
		return;
	}
	b.progress.entries.fetch_add(Entries, Ordering::Relaxed);
	b.progress.bytes.fetch_add(Bytes, Ordering::Relaxed);
	let Base = b.next.fetch_add(Lens.len() as u32, Ordering::Relaxed);
	for (K, Name) in Subs {
		let Sub = Dir.join(Name);
		let Child = Base + K;
		Sc.spawn(move |Sc| walk(Sc, b, Sub, Child));
	}
	b.chunks.lock().push(Chunk { base: Base, parent: Id, names: Names, lens: Lens, sizes: Sizes, allocs: Allocs, ids: Ids, flags: Flags });

}

fn pool() -> rayon::ThreadPool {
	rayon::ThreadPoolBuilder::new()
		.num_threads(std::thread::available_parallelism().map_or(4, |N| N.get()).clamp(4, 8))
		.thread_name(|I| format!("fw-diskusage-{I}"))
		.start_handler(|_| unsafe {
			use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
			let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
		})
		.build()
		.expect("disk usage thread pool")
}

impl DiskTree {
	pub fn build(Root: &Path, Cancel: &AtomicBool, Progress: &Progress) -> DiskTree {

		let Next = AtomicU32::new(1);
		let Chunks = Mutex::new(Vec::new());
		let Skipped = AtomicU32::new(0);
		let Cluster = crate::foldersize::cluster_size(Root);
		let b = Build { next: &Next, chunks: &Chunks, cancel: Cancel, progress: Progress, skipped: &Skipped, cluster: Cluster };
		pool().scope(|Sc| walk(Sc, &b, Root.to_path_buf(), 0));
		let Total = Next.load(Ordering::Relaxed) as usize;
		let (Skipped, Cancelled) = (Skipped.load(Ordering::Relaxed), Cancel.load(Ordering::Relaxed));
		DiskTree::assemble(Root, Total, Chunks.into_inner(), Skipped, Cancelled, ids_name_one_file(Root))

	}

	fn assemble(Root: &Path, Total: usize, mut Chunks: Vec<Chunk>, Skipped: u32, Cancelled: bool, IdsTrusted: bool) -> DiskTree {

		Chunks.sort_unstable_by_key(|c| c.base);
		let Dirs = 1 + Chunks.iter().map(|c| c.flags.iter().filter(|&&F| F & 1u8 != 0).count()).sum::<usize>();
		let mut Ids: Vec<(u128, u32)> = Vec::with_capacity(Chunks.iter().map(|c| c.ids.len()).sum());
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
			names: Vec::with_capacity(Chunks.iter().map(|c| c.names.len()).sum()),
			skipped: Skipped,
			cancelled: Cancelled,
		};
		T.flags[0] = 1u8;
		T.new_slot(0);
		for c in Chunks {
			let Ps = T.slot[c.parent as usize] as usize;
			T.dir_count[Ps] = c.lens.len() as u32;
			T.dir_first[Ps] = c.base;
			let mut Off = 0usize;
			for (K, (&Len, &F)) in c.lens.iter().zip(&c.flags).enumerate() {
				let I = c.base as usize + K;
				T.parent[I] = c.parent;
				T.name_off[I] = T.names.len() as u32;
				T.name_len[I] = Len;
				T.flags[I] = F;
				T.names.extend_from_slice(&c.names[Off..Off + Len as usize]);
				Off += Len as usize;
				if F & 1u8 == 0 {
					T.size[I] = c.sizes[K];
					T.alloc[I] = c.allocs[K];
				} else {
					T.new_slot(I as u32);
				}
			}
			Ids.extend(c.ids.iter().map(|&(K, Id)| (Id, c.base + K)));
		}
		if IdsTrusted {
			Ids.sort_unstable();
			for Group in Ids.chunk_by(|a, b| a.0 == b.0).filter(|G| G.len() > 1) {
				T.merge_links(Group);
			}
		}
		drop(Ids);
		for I in (1..Total).rev() {
			let P = T.parent[I];
			if P != NONE {
				let Ps = T.slot[P as usize] as usize;
				let (Size, Alloc, Files) = (T.size[I], T.alloc[I], T.files(I as u32));
				T.size[P as usize] += Size;
				T.alloc[P as usize] += Alloc;
				T.dir_files[Ps] = T.dir_files[Ps].saturating_add(Files);
			}
		}
		T

	}

	pub fn from_mft(Root: &Path, table: &Table, Cancel: &AtomicBool, Progress: &Progress) -> Option<DiskTree> {

		let N = table.entries.len();
		if N <= 5u32 as usize {
			return None;
		}
		let (Starts, Order) = table.children();
		let Kids = |Rec: u32| -> &[u32] {
			match (Starts.get(Rec as usize), Starts.get(Rec as usize + 1)) {
				(Some(&a), Some(&b)) if a <= b && b as usize <= Order.len() => &Order[a as usize..b as usize],
				_ => &[],
			}
		};
		let Counts = |L: &crate::mft::Link| -> Option<&crate::mft::Entry> {
			let e = table.entries.get(L.record as usize)?;
			(e.used() && L.record >= 24u32 && e.attrs & attrs::REPARSE_POINT == 0 && !table.name(L).is_empty()).then_some(e)
		};
		let mut Start = 5u32;
		for Comp in Root.components() {
			let std::path::Component::Normal(Name) = Comp else { continue };
			let Want = Name.to_string_lossy();
			Start = Kids(Start).iter().find_map(|&K| {
				let L = &table.links[K as usize];
				let e = Counts(L)?;
				(e.dir() && table.name(L).eq_ignore_ascii_case(&Want)).then_some(L.record)
			})?;
		}
		let mut Seen = vec![false; N];
		Seen[Start as usize] = true;
		let mut Queue: Vec<(u32, u32)> = vec![(Start, 0)];
		let mut Chunks = Vec::new();
		let mut Next = 1u32;
		let mut At = 0;
		while At < Queue.len() {
			if At % 4096 == 0 && Cancel.load(Ordering::Relaxed) {
				return None;
			}
			let (Rec, Id) = Queue[At];
			At += 1;
			let (mut Names, mut Lens, mut Sizes, mut Allocs, mut Ids, mut Flags) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
			for &K in Kids(Rec) {
				let L = &table.links[K as usize];
				let Some(e) = Counts(L) else { continue };
				if e.dir() && std::mem::replace(&mut Seen[L.record as usize], true) {
					continue;
				}
				let Name = table.name(L);
				let Cut = (0..=Name.len().min(u16::MAX as usize)).rev().find(|&I| Name.is_char_boundary(I)).unwrap_or(0);
				if Cut == 0 {
					continue;
				}
				if e.dir() {
					Queue.push((L.record, Next + Flags.len() as u32));
				}
				if !e.dir() {
					Ids.push((Lens.len() as u32, u128::from(L.record) + 1));
				}
				Lens.push(Cut as u16);
				Names.extend_from_slice(&Name.as_bytes()[..Cut]);
				Sizes.push(if e.dir() { 0 } else { e.size });
				Allocs.push(if e.dir() { 0 } else { e.alloc });
				Flags.push(if e.dir() { 1u8 } else { 0 });
			}
			if Lens.is_empty() {
				continue;
			}
			let Base = Next;
			Next = Next.checked_add(Lens.len() as u32)?;
			Progress.entries.fetch_add(Lens.len() as u64, Ordering::Relaxed);
			Progress.bytes.fetch_add(Sizes.iter().sum::<u64>(), Ordering::Relaxed);
			Chunks.push(Chunk { base: Base, parent: Id, names: Names, lens: Lens, sizes: Sizes, allocs: Allocs, ids: Ids, flags: Flags });
		}
		Some(DiskTree::assemble(Root, Next as usize, Chunks, 0, false, true))

	}

	fn merge_links(&mut self, Group: &[(u128, u32)]) {

		let Some(Keep) = Group.iter().map(|&(_, I)| I).min_by_key(|&I| self.path(I)) else { return };
		let (mut Size, mut Alloc) = (self.size[Keep as usize], self.alloc[Keep as usize]);
		if Group.iter().any(|&(_, I)| self.size[I as usize] != Size) {
			let P = self.path(Keep);
			match std::fs::metadata(&P) {
				Ok(M) => {
					Size = M.len();
					Alloc = crate::fileinfo::size_on_disk(&P, Size).unwrap_or(Alloc);
				}
				Err(_) => {
					Size = Group.iter().map(|&(_, I)| self.size[I as usize]).max().unwrap_or(Size);
					Alloc = Group.iter().map(|&(_, I)| self.alloc[I as usize]).max().unwrap_or(Alloc);
				}
			}
		}
		for &(_, I) in Group {
			let I = I as usize;
			if I == Keep as usize {
				(self.size[I], self.alloc[I]) = (Size, Alloc);
			} else {
				self.flags[I] |= 2u8;
				(self.size[I], self.alloc[I]) = (0, 0);
			}
		}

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

	pub fn name(&self, I: u32) -> &str {

		let (O, L) = (self.name_off[I as usize] as usize, self.name_len[I as usize] as usize);
		std::str::from_utf8(&self.names[O..O + L]).unwrap_or("")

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

	pub fn is_extra_link(&self, I: u32) -> bool {
		self.flags[I as usize] & 2u8 != 0
	}

	pub fn weight(&self, I: u32, M: Metric) -> u64 {
		match M {
			Metric::Logical => self.size(I),
			Metric::OnDisk => self.allocated(I),
		}
	}

	pub fn files(&self, I: u32) -> u32 {
		match self.slot[I as usize] {
			NONE => (self.parent[I as usize] != NONE && self.flags[I as usize] & 2u8 == 0) as u32,
			d => self.dir_files[d as usize],
		}
	}

	pub fn children(&self, I: u32) -> impl Iterator<Item = u32> + '_ {

		let Ids = match self.slot[I as usize] {
			NONE => 0..0,
			d => {
				let F = self.dir_first[d as usize];
				F..F + self.dir_count[d as usize]
			}
		};
		Ids.filter(|&c| self.parent[c as usize] != NONE)

	}

	pub fn remove(&mut self, I: u32) {

		let mut Above = self.parent(I);
		let (Size, Alloc, Files) = (self.size(I), self.allocated(I), self.files(I));
		self.parent[I as usize] = NONE;
		while let Some(P) = Above {
			let d = self.slot[P as usize] as usize;
			self.size[P as usize] -= Size;
			self.alloc[P as usize] -= Alloc;
			self.dir_files[d] = self.dir_files[d].saturating_sub(Files);
			Above = self.parent(P);
		}

	}

	pub fn lies_in(&self, I: u32, Dir: u32) -> bool {
		std::iter::successors(Some(I), |&c| self.parent(c)).any(|c| c == Dir)
	}

	pub fn sorted_children(&self, I: u32, M: Metric) -> Vec<u32> {

		let mut V: Vec<u32> = self.children(I).collect();
		V.sort_unstable_by(|&a, &b| self.weight(b, M).cmp(&self.weight(a, M)).then_with(|| self.name(a).cmp(self.name(b))));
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
		for &c in Parts.iter().rev() {
			path.push(self.name(c));
		}
		path

	}

	pub fn find(&self, path: &Path) -> Option<u32> {

		let Rel = path.strip_prefix(&self.root).ok()?;
		let mut Cur = 0u32;
		for Comp in Rel.components() {
			let Want = Comp.as_os_str().to_string_lossy();
			Cur = self.children(Cur).find(|&c| self.name(c).eq_ignore_ascii_case(&Want))?;
		}
		Some(Cur)

	}
}

pub fn mft_volume(Root: &Path) -> Option<char> {

	let Letter = drive_letter(Root)?;
	if crate::drives::kind_of(Letter) != crate::drives::DriveKind::Fixed || !is_ntfs(Letter) {
		return None;
	}
	mft_pays_off(crate::drives::seek_penalty(Path::new(&format!("{Letter}:\\")))).then_some(Letter)

}

pub fn drive_letter(P: &Path) -> Option<char> {

	let S = P.to_string_lossy();
	let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
	let b = S.as_bytes();
	(b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/')).then(|| (b[0] as char).to_ascii_uppercase())

}

pub fn mft_pays_off(SeekPenalty: Option<bool>) -> bool {
	SeekPenalty == Some(true)
}

fn is_ntfs(Letter: char) -> bool {

	use windows::Win32::Storage::FileSystem::GetVolumeInformationW;
	use windows::core::PCWSTR;
	let W = crate::wide::wide(&format!("{Letter}:\\"));
	let mut Fs = [0u16; 32];
	unsafe { GetVolumeInformationW(PCWSTR(W.as_ptr()), None, None, None, None, Some(&mut Fs)) }.is_ok()
		&& String::from_utf16_lossy(&Fs[..Fs.iter().position(|&c| c == 0).unwrap_or(0)]).eq_ignore_ascii_case("NTFS")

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
			let Quick = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Fast(&Root, &Cancel, &Progress))).unwrap_or_else(|_| {
				log::warn!("disk usage: the file table path panicked, walking instead");
				None
			});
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

	fn temp_tree(Tag: &str) -> PathBuf {

		let Root = std::env::temp_dir().join(format!("fw-diskusage-test-{Tag}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&Root);
		fs::create_dir_all(Root.join("a/deep")).unwrap();
		fs::create_dir_all(Root.join("b")).unwrap();
		fs::create_dir_all(Root.join("empty")).unwrap();
		fs::write(Root.join("top.txt"), vec![1u8; 100]).unwrap();
		fs::write(Root.join("a/one.bin"), vec![1u8; 1000]).unwrap();
		fs::write(Root.join("a/deep/two.mp4"), vec![1u8; 5000]).unwrap();
		fs::write(Root.join("a/deep/three.dll"), vec![1u8; 20]).unwrap();
		fs::write(Root.join("b/four.zip"), vec![1u8; 300]).unwrap();
		Root

	}

	fn build(Root: &Path) -> DiskTree {
		DiskTree::build(Root, &AtomicBool::new(false), &Progress::default())
	}

	#[test]
	fn totals_are_subtree_sums() {

		let Root = temp_tree("totals");
		let Progress = Progress::default();
		let T = DiskTree::build(&Root, &AtomicBool::new(false), &Progress);
		assert_eq!(T.len(), 10);
		assert_eq!(Progress.entries.load(Ordering::Relaxed), 9);
		assert_eq!(Progress.bytes.load(Ordering::Relaxed), 6420);
		assert_eq!(T.size(0), 6420);
		assert_eq!(T.files(0), 5);
		let a = T.find(&Root.join("a")).unwrap();
		assert_eq!(T.size(a), 6020);
		assert_eq!(T.files(a), 3);
		let Deep = T.find(&Root.join("a").join("deep")).unwrap();
		assert_eq!(T.size(Deep), 5020);
		assert_eq!(T.parent(Deep), Some(a));
		assert_eq!(T.path(Deep), Root.join("a").join("deep"));
		let Empty = T.find(&Root.join("empty")).unwrap();
		assert!(T.is_dir(Empty) && T.size(Empty) == 0 && T.children(Empty).next().is_none());
		for I in 0..T.len() as u32 {
			if T.is_dir(I) {
				assert_eq!(T.children(I).map(|c| T.size(c)).sum::<u64>(), T.size(I));
				assert_eq!(T.children(I).map(|c| T.allocated(c)).sum::<u64>(), T.allocated(I));
			}
		}
		let Two = T.find(&Root.join("a").join("deep").join("two.mp4")).unwrap();
		assert!(T.allocated(Two) >= 5000);
		let Order: Vec<&str> = T.sorted_children(0, Metric::Logical).into_iter().map(|c| T.name(c)).collect();
		assert_eq!(Order, ["a", "b", "top.txt", "empty"]);
		assert!(T.memory() > 0 && !T.cancelled());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_hard_linked_file_counts_once() {

		let Root = temp_tree("links");
		fs::hard_link(Root.join("b/four.zip"), Root.join("a/four-link.zip")).unwrap();
		let T = build(&Root);
		assert_eq!(T.size(0), 6420);
		assert_eq!(T.files(0), 5);
		let (a, b) = (T.find(&Root.join("a")).unwrap(), T.find(&Root.join("b")).unwrap());
		let (Link, Four) = (T.find(&Root.join("a/four-link.zip")).unwrap(), T.find(&Root.join("b/four.zip")).unwrap());
		let (Kept, Extra) = (Link, Four);
		assert_eq!((T.size(Kept), T.is_extra_link(Kept)), (300, false));
		assert_eq!((T.size(Extra), T.allocated(Extra), T.files(Extra), T.is_extra_link(Extra)), (0, 0, 0, true));
		assert_eq!(T.size(a) + T.size(b), 6320);
		assert_eq!(T.allocated(0), T.children(0).map(|c| T.allocated(c)).sum::<u64>());
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_link_with_an_old_size_in_its_folder_counts_the_file_as_it_is() {

		let Root = temp_tree("stale");
		fs::create_dir_all(Root.join("x")).unwrap();
		fs::create_dir_all(Root.join("y")).unwrap();
		fs::write(Root.join("x/a.log"), b"x").unwrap();
		fs::hard_link(Root.join("x/a.log"), Root.join("y/b.log")).unwrap();
		{
			use std::io::Write as _;
			let mut F = fs::OpenOptions::new().append(true).open(Root.join("y/b.log")).unwrap();
			F.write_all(&vec![0u8; 100_000]).unwrap();
		}
		let T = build(&Root);
		let Kept = T.find(&Root.join("x/a.log")).unwrap();
		assert_eq!(T.size(Kept), 100_001);
		assert!(T.is_extra_link(T.find(&Root.join("y/b.log")).unwrap()));
		assert_eq!(T.size(0), 6420 + 100_001);
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_removed_entry_leaves_every_folder_above_it() {

		let Root = temp_tree("remove");
		let mut T = build(&Root);
		let Id = |T: &DiskTree, P: &str| T.find(&Root.join(P));
		let (a, Deep, One) = (Id(&T, "a").unwrap(), Id(&T, "a/deep").unwrap(), Id(&T, "a/one.bin").unwrap());
		let Two = Id(&T, "a/deep/two.mp4").unwrap();
		assert!(T.lies_in(Two, a) && T.lies_in(a, a) && T.lies_in(a, 0) && !T.lies_in(a, Deep) && !T.lies_in(One, Deep));
		T.remove(Deep);
		assert_eq!((T.size(a), T.files(a)), (1000, 1));
		assert_eq!((T.size(0), T.files(0)), (1400, 3));
		assert_eq!(T.allocated(0), T.children(0).map(|c| T.allocated(c)).sum::<u64>());
		assert_eq!(T.sorted_children(a, Metric::Logical), [One]);
		assert_eq!((Id(&T, "a/deep"), Id(&T, "a/deep/two.mp4"), Id(&T, "a/one.bin")), (None, None, Some(One)));
		T.remove(Deep);
		T.remove(Two);
		T.remove(One);
		assert_eq!((T.size(a), T.files(a), T.allocated(a)), (0, 0, 0));
		assert_eq!((T.size(0), T.files(0)), (400, 2));
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn missing_folder_is_an_empty_tree() {

		let T = build(Path::new(r"C:\fw-diskusage-no-such-folder"));
		assert!(T.is_empty());
		assert_eq!(T.size(0), 0);
		assert_eq!(T.skipped(), 1);

	}

	#[test]
	fn cancel_stops_the_walk() {

		let Root = temp_tree("cancel");
		let T = DiskTree::build(&Root, &AtomicBool::new(true), &Progress::default());
		assert!(T.cancelled());
		assert!(T.len() <= 1);
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn dropping_a_scan_cancels_and_a_scan_finishes() {

		let Root = temp_tree("scan");
		let Scan = DiskScan::start(Root.clone());
		let mut Tree = None;
		for _ in 0..200 {
			Tree = Scan.take();
			if Tree.is_some() {
				break;
			}
			std::thread::sleep(std::time::Duration::from_millis(25));
		}
		assert_eq!(Tree.expect("scan finished").size(0), 6420);
		assert_eq!(Scan.progress().0, 9);
		drop(Scan);
		let _ = fs::remove_dir_all(&Root);

	}

	use crate::mft::tests::{file_name_attr, make_record, non_resident_data, resident, std_info};
	use crate::mft::{Record, fixup, parse_record};

	fn rec(Number: u64, Dir: bool, Attrs: u32, Names: &[(u64, &str)], Size: Option<u64>) -> Option<Record> {

		let mut a: Vec<(u32, Vec<u8>)> = vec![(0x10, std_info(0, 0, Attrs))];
		for (Parent, Name) in Names {
			a.push((0x30, file_name_attr(*Parent, Name, 1)));
		}
		match Size {
			Some(S) if S < 400 => a.push((0x80, resident(&vec![1u8; S as usize], 0))),
			Some(S) => {
				let mut d = non_resident_data(S, 0, &[]);
				d[0x28..0x30].copy_from_slice(&S.next_multiple_of(4096).to_le_bytes());
				a.push((0x80, d))
			}
			None => {}
		}
		let mut R = make_record(if Dir { 3 } else { 1 }, 0, &a);
		assert!(fixup(&mut R, 512));
		parse_record(&R, Number)

	}

	fn table() -> Table {

		let mut T = Table::default();
		let All = [
			rec(5, true, 0x10, &[(5, ".")], None),
			rec(0, false, 0x6, &[(5, "$MFT")], Some(1 << 20)),
			rec(30, true, 0x10, &[(5, "Docs")], None),
			rec(31, false, 0x20, &[(30, "a.txt")], Some(300)),
			rec(32, false, 0x20, &[(30, "b.bin"), (30, "b-link.bin")], Some(5000)),
			rec(33, true, 0x10, &[(30, "Deep")], None),
			rec(34, false, 0x20, &[(33, "c.dat")], Some(20)),
			rec(35, true, 0x10, &[(5, "Empty")], None),
			rec(36, false, 0x20, &[(5, "top.txt")], Some(100)),
			rec(37, true, 0x410, &[(5, "Link")], None),
			rec(38, false, 0x20, &[(37, "inside.txt")], Some(999)),
		];
		for R in All.into_iter().flatten() {
			T.add(R);
		}
		T

	}

	fn from_table(Root: &str) -> Option<DiskTree> {
		DiskTree::from_mft(Path::new(Root), &table(), &AtomicBool::new(false), &Progress::default())
	}

	#[test]
	fn a_tree_from_the_file_table_has_the_walks_totals() {

		let Progress = Progress::default();
		let T = DiskTree::from_mft(Path::new(r"D:\"), &table(), &AtomicBool::new(false), &Progress).unwrap();
		assert_eq!(T.len(), 9);
		assert_eq!(Progress.entries.load(Ordering::Relaxed), 8);
		assert_eq!(T.size(0), 300 + 5000 + 20 + 100);
		assert_eq!(T.files(0), 4);
		let Docs = T.find(Path::new(r"D:\Docs")).unwrap();
		assert_eq!(T.size(Docs), 5_320);
		assert_eq!(T.files(Docs), 3);
		let Deep = T.find(Path::new(r"D:\docs\DEEP")).expect("names match without regard to case");
		assert_eq!((T.size(Deep), T.parent(Deep), T.path(Deep)), (20, Some(Docs), PathBuf::from(r"D:\").join("Docs").join("Deep")));
		let Empty = T.find(Path::new(r"D:\Empty")).unwrap();
		assert!(T.is_dir(Empty) && T.children(Empty).next().is_none());
		assert!(T.find(Path::new(r"D:\Link")).is_none() && T.find(Path::new(r"D:\$MFT")).is_none());
		for I in 0..T.len() as u32 {
			if T.is_dir(I) {
				assert_eq!(T.children(I).map(|c| T.size(c)).sum::<u64>(), T.size(I));
				assert_eq!(T.children(I).map(|c| T.allocated(c)).sum::<u64>(), T.allocated(I));
			}
			assert!(T.allocated(I) >= T.size(I));
		}
		let Order: Vec<&str> = T.sorted_children(Docs, Metric::Logical).into_iter().map(|c| T.name(c)).collect();
		assert_eq!(Order, ["b-link.bin", "a.txt", "Deep", "b.bin"]);
		assert!(!T.cancelled() && T.skipped() == 0);

	}

	#[test]
	fn the_walk_and_the_file_table_give_the_same_totals_for_the_same_folder() {

		let Root = std::env::temp_dir().join(format!("fw-diskusage-test-same-{}", std::process::id()));
		let _ = fs::remove_dir_all(&Root);
		fs::create_dir_all(Root.join("Deep")).unwrap();
		fs::write(Root.join("a.txt"), vec![1u8; 300]).unwrap();
		fs::write(Root.join("b.bin"), vec![1u8; 5000]).unwrap();
		fs::hard_link(Root.join("b.bin"), Root.join("b-link.bin")).unwrap();
		fs::write(Root.join("Deep").join("c.dat"), vec![1u8; 20]).unwrap();
		let Walked = build(&Root);
		let table = from_table(r"D:\Docs").unwrap();
		if ids_name_one_file(&Root) {
			assert_eq!((Walked.size(0), Walked.files(0)), (table.size(0), table.files(0)));
		}
		let b = table.find(Path::new(r"D:\Docs\b.bin")).unwrap();
		let Link = table.find(Path::new(r"D:\Docs\b-link.bin")).unwrap();
		assert_eq!(table.allocated(b) + table.allocated(Link), 8192);
		assert_eq!(table.allocated(table.find(Path::new(r"D:\Docs\a.txt")).unwrap()), 304);
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn a_subfolder_is_its_own_tree() {

		let T = from_table(r"D:\Docs").unwrap();
		assert_eq!(T.len(), 6);
		assert_eq!(T.size(0), 5_320);
		assert_eq!(T.root_path(), Path::new(r"D:\Docs"));
		assert_eq!(T.path(T.find(Path::new(r"D:\Docs\Deep\c.dat")).unwrap()), PathBuf::from(r"D:\Docs\Deep\c.dat"));
		assert_eq!(from_table(r"\\?\D:\Docs\Deep").unwrap().size(0), 20);

	}

	#[test]
	fn a_folder_that_is_not_in_the_table_is_left_to_the_walk() {

		assert!(from_table(r"D:\Nope").is_none());
		assert!(from_table(r"D:\Docs\a.txt").is_none(), "a file is not a folder");
		assert!(from_table(r"D:\Link").is_none(), "a junction is not followed");

	}

	#[test]
	fn a_cancelled_read_of_the_table_gives_nothing() {
		assert!(DiskTree::from_mft(Path::new(r"D:\"), &table(), &AtomicBool::new(true), &Progress::default()).is_none());
	}

	#[test]
	fn a_damaged_table_cannot_loop_or_panic() {

		let mut T = Table::default();
		for R in [
			rec(5, true, 0x10, &[(5, ".")], None),
			rec(30, true, 0x10, &[(5, "A"), (31, "A-again")], None),
			rec(31, true, 0x10, &[(30, "B"), (5, "B-again")], None),
			rec(32, false, 0x20, &[(900_000, "orphan.txt")], Some(5)),
		]
		.into_iter()
		.flatten()
		{
			T.add(R);
		}
		let Tree = DiskTree::from_mft(Path::new(r"D:\"), &T, &AtomicBool::new(false), &Progress::default()).unwrap();
		assert!(Tree.len() <= 4 && Tree.size(0) == 0);
		let Empty = DiskTree::from_mft(Path::new(r"D:\"), &Table::default(), &AtomicBool::new(false), &Progress::default());
		assert!(Empty.is_none_or(|T| T.is_empty()));

	}

	#[test]
	fn a_scan_takes_the_fast_tree_and_falls_back_to_the_walk() {

		let Root = temp_tree("fast");
		let Wait = |Scan: &DiskScan| {
			for _ in 0..400 {
				if let Some(T) = Scan.take() {
					return T;
				}
				std::thread::sleep(std::time::Duration::from_millis(25));
			}
			panic!("scan did not finish");
		};
		let Scan = DiskScan::start_with(Root.clone(), |_, _, P| {
			P.entries.store(7, Ordering::Relaxed);
			from_table(r"D:\Docs")
		});
		let T = Wait(&Scan);
		assert_eq!(T.size(0), 5_320);
		assert_eq!(Scan.progress().0, 7);
		let Scan = DiskScan::start_with(Root.clone(), |_, _, P| {
			P.entries.store(7, Ordering::Relaxed);
			None
		});
		assert_eq!(Wait(&Scan).size(0), 6420);
		assert_eq!(Scan.progress().0, 9);
		let Scan = DiskScan::start_with(Root.clone(), |_, _, _| panic!("the helper's answer broke the reader"));
		assert_eq!(Wait(&Scan).size(0), 6420);
		let _ = fs::remove_dir_all(&Root);

	}

	#[test]
	fn the_file_table_is_for_spinning_disks_only() {

		assert!(mft_pays_off(Some(true)));
		assert!(!mft_pays_off(Some(false)), "an SSD walks faster than it reads and builds");
		assert!(!mft_pays_off(None), "a disk that cannot be asked keeps the walk");
		for (P, L) in [
			(r"C:\", Some('C')),
			(r"c:\Users\x", Some('C')),
			("D:", Some('D')),
			("d:/x/y", Some('D')),
			(r"\\?\E:\x", Some('E')),
			(r"\\server\share\x", None),
			(r"\\?\UNC\server\share", None),
			("relative\\x", None),
			("", None),
			("C", None),
			("CD:\\x", None),
			(r"1:\x", None),
			(r"C:x", None),
		] {
			assert_eq!(drive_letter(Path::new(P)), L, "{P}");
		}
		assert_eq!(mft_volume(Path::new(r"\\server\share\x")), None);

	}
}

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use parking_lot::Mutex;
use rayon::prelude::*;
use fw_core::attrs;

use crate::diskusage::DiskTree;

pub const HEAD: u64 = 64 * 1024;
const BUF: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
	Sizes = 0,
	Starts = 1,
	Whole = 2,
	Done = 3,
}

#[derive(Default)]
pub struct Progress {
	phase: AtomicU8,
	pub files_done: AtomicU64,
	pub files_total: AtomicU64,
	pub bytes_done: AtomicU64,
	pub bytes_total: AtomicU64,
}

impl Progress {
	pub fn phase(&self) -> Phase {
		match self.phase.load(Ordering::Relaxed) {
			0 => Phase::Sizes,
			1 => Phase::Starts,
			2 => Phase::Whole,
			_ => Phase::Done,
		}
	}

	fn start(&self, Phase: Phase, Files: u64, Bytes: u64) {

		self.files_done.store(0, Ordering::Relaxed);
		self.bytes_done.store(0, Ordering::Relaxed);
		self.files_total.store(Files, Ordering::Relaxed);
		self.bytes_total.store(Bytes, Ordering::Relaxed);
		self.phase.store(Phase as u8, Ordering::Relaxed);

	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dup {
	pub path: PathBuf,
	pub modified: u64,
	pub links: Vec<PathBuf>,
	pub protected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
	pub size: u64,
	pub files: Vec<Dup>,
}

impl Group {
	pub fn wasted(&self) -> u64 {

		let Plain = self.files.iter().filter(|d| d.links.is_empty()).count() as u64;
		let Keep = if Plain as usize == self.files.len() { 1 } else { 0 };
		self.size * Plain.saturating_sub(Keep)

	}
}

#[derive(Debug, Default, Clone)]
pub struct Outcome {
	pub groups: Vec<Group>,
	pub skipped: u32,
	pub cancelled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
	pub path: PathBuf,
	pub size: u64,
}

pub fn size_groups(Tree: &DiskTree, Under: u32, Min: u64, Cancel: &AtomicBool) -> Vec<Vec<Candidate>> {

	let Min = Min.max(1);
	let mut Files = Vec::new();
	let mut Stack = vec![Under];
	let SizeOf = |F: u32| if Tree.is_extra_link(F) { std::fs::metadata(Tree.path(F)).map_or(0, |M| M.len()) } else { Tree.size(F) };
	while let Some(d) = Stack.pop() {
		if Cancel.load(Ordering::Relaxed) {
			return Vec::new();
		}
		if !Tree.is_dir(d) {
			Files.push((d, SizeOf(d)));
			continue;
		}
		for c in Tree.children(d) {
			if Tree.is_dir(c) {
				Stack.push(c);
			} else {
				let Size = SizeOf(c);
				if Size >= Min {
					Files.push((c, Size));
				}
			}
		}
	}
	Files.retain(|&(_, Size)| Size >= Min);
	group_sizes(Files.into_iter())
		.into_iter()
		.map(|G| G.into_iter().map(|(F, Size)| Candidate { path: Tree.path(F), size: Size }).collect())
		.collect()

}

fn group_sizes<T>(Items: impl Iterator<Item = (T, u64)>) -> Vec<Vec<(T, u64)>> {

	let mut By: HashMap<u64, Vec<(T, u64)>> = HashMap::new();
	for (t, s) in Items {
		By.entry(s).or_default().push((t, s));
	}
	By.into_values().filter(|G| G.len() > 1).collect()

}

fn split_by<T, K: std::hash::Hash + Eq>(Group: Vec<T>, Key: impl Fn(&T) -> K) -> Vec<Vec<T>> {

	let mut At: HashMap<K, usize> = HashMap::new();
	let mut Out: Vec<Vec<T>> = Vec::new();
	for t in Group {
		let I = *At.entry(Key(&t)).or_insert_with(|| {
			Out.push(Vec::new());
			Out.len() - 1
		});
		Out[I].push(t);
	}
	Out.retain(|G| G.len() > 1);
	Out

}

#[derive(Debug, Clone)]
struct Read1 {
	path: PathBuf,
	size: u64,
	modified: u64,
	protected: bool,
	id: (u32, u64),
	head: [u8; 32],
}

fn merge_links(Group: Vec<Read1>) -> Vec<(Read1, Vec<PathBuf>)> {

	let mut Out: Vec<(Read1, Vec<PathBuf>)> = Vec::new();
	for R in Group {
		match Out.iter_mut().find(|(O, _)| O.id == R.id) {
			Some((_, Links)) => Links.push(R.path),
			None => Out.push((R, Vec::new())),
		}
	}
	Out

}

fn order(Groups: &mut [Group]) {

	for G in Groups.iter_mut() {
		G.files.sort_by(|a, B| a.path.cmp(&B.path));
	}
	Groups.sort_by(|a, B| B.wasted().cmp(&a.wasted()).then(B.size.cmp(&a.size)).then_with(|| a.files[0].path.cmp(&B.files[0].path)));

}

const SKIP_ATTRS: u32 = attrs::OFFLINE | attrs::RECALL_ON_OPEN | attrs::RECALL_ON_DATA_ACCESS | attrs::REPARSE_POINT | attrs::DIRECTORY;

fn look(path: &Path) -> Option<(u64, u64, u32)> {

	use windows::Win32::Storage::FileSystem::{GetFileAttributesExW, GetFileExInfoStandard, WIN32_FILE_ATTRIBUTE_DATA};
	let W = crate::wide::wide(path.as_os_str());
	let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
	unsafe { GetFileAttributesExW(windows::core::PCWSTR(W.as_ptr()), GetFileExInfoStandard, (&mut d as *mut WIN32_FILE_ATTRIBUTE_DATA).cast()) }.ok()?;
	let Size = ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64;
	let Modified = ((d.ftLastWriteTime.dwHighDateTime as u64) << 32) | d.ftLastWriteTime.dwLowDateTime as u64;
	Some((Size, Modified, d.dwFileAttributes))

}

pub fn unchanged(path: &Path, Size: u64, Modified: u64) -> bool {
	look(path).is_some_and(|(s, M, a)| s == Size && M == Modified && a & SKIP_ATTRS == 0)
}

pub fn protected_roots() -> Vec<String> {

	use windows::Win32::System::Com::CoTaskMemFree;
	use windows::Win32::UI::Shell::{FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, FOLDERID_Windows, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
	let mut Out: Vec<String> = Vec::new();
	for Id in [&FOLDERID_Windows, &FOLDERID_ProgramFiles, &FOLDERID_ProgramFilesX86, &FOLDERID_ProgramData] {
		if let Ok(P) = unsafe { SHGetKnownFolderPath(Id, KF_FLAG_DEFAULT, None) } {
			let s = unsafe { P.to_string() }.ok();
			unsafe { CoTaskMemFree(Some(P.0 as *const _)) };
			Out.extend(s);
		}
	}
	for V in ["windir", "SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"] {
		Out.extend(std::env::var(V).ok());
	}
	let mut Out: Vec<String> = Out.into_iter().filter(|R| !R.is_empty()).map(|R| format!("{}\\", R.trim_end_matches('\\').to_lowercase())).collect();
	Out.sort();
	Out.dedup();
	Out

}

pub fn is_protected(path: &Path, Attributes: u32, Roots: &[String]) -> bool {

	if Attributes & attrs::SYSTEM != 0 {
		return true;
	}
	let P = format!("{}\\", path.to_string_lossy().to_lowercase());
	if Roots.iter().any(|R| P.starts_with(R.as_str())) {
		return true;
	}
	let Bytes = P.as_bytes();
	if Bytes.len() > 3 && Bytes[1] == b':' && Bytes[2] == b'\\' {
		let First = P[3..].split('\\').next().unwrap_or("");
		return matches!(First, "windows" | "program files" | "program files (x86)" | "programdata" | "$recycle.bin" | "system volume information");
	}
	false

}

fn open(path: &Path) -> Option<File> {

	use windows::Win32::Storage::FileSystem::{FILE_FLAG_SEQUENTIAL_SCAN, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
	std::fs::OpenOptions::new()
		.read(true)
		.share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
		.custom_flags(FILE_FLAG_SEQUENTIAL_SCAN.0)
		.open(path)
		.ok()

}

fn file_id(F: &File) -> Option<(u32, u64)> {

	use windows::Win32::Foundation::HANDLE;
	use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
	let mut Info = BY_HANDLE_FILE_INFORMATION::default();
	unsafe { GetFileInformationByHandle(HANDLE(F.as_raw_handle()), &mut Info) }.ok()?;
	Some((Info.dwVolumeSerialNumber, ((Info.nFileIndexHigh as u64) << 32) | Info.nFileIndexLow as u64))

}

fn hash(F: &mut File, Limit: u64, Cancel: &AtomicBool, Progress: &Progress) -> Option<[u8; 32]> {

	let mut H = blake3::Hasher::new();
	let mut Buf = vec![0u8; BUF.min(Limit as usize).max(1)];
	let mut Left = Limit;
	while Left > 0 {
		if Cancel.load(Ordering::Relaxed) {
			return None;
		}
		let Want = Buf.len().min(Left as usize);
		let N = F.read(&mut Buf[..Want]).ok()?;
		if N == 0 {
			return None;
		}
		H.update(&Buf[..N]);
		Left -= N as u64;
		Progress.bytes_done.fetch_add(N as u64, Ordering::Relaxed);
	}
	Some(*H.finalize().as_bytes())

}

fn read_start(c: &Candidate, Roots: &[String], Cancel: &AtomicBool, Progress: &Progress) -> Option<Read1> {

	let (Size, Modified, a) = look(&c.path)?;
	if a & SKIP_ATTRS != 0 || Size != c.size {
		return None;
	}
	let mut F = open(&c.path)?;
	let Id = file_id(&F)?;
	let Head = hash(&mut F, Size.min(HEAD), Cancel, Progress)?;
	Some(Read1 { path: c.path.clone(), size: Size, modified: Modified, protected: is_protected(&c.path, a, Roots), id: Id, head: Head })

}

fn read_whole(R: &Read1, Cancel: &AtomicBool, Progress: &Progress) -> Option<[u8; 32]> {

	let mut F = open(&R.path)?;
	if file_id(&F)? != R.id || F.metadata().ok()?.len() != R.size {
		return None;
	}
	hash(&mut F, R.size, Cancel, Progress)

}

pub fn find(Groups: Vec<Vec<Candidate>>, Threads: usize, Cancel: &AtomicBool, Progress: &Progress) -> Outcome {

	let Pool = match rayon::ThreadPoolBuilder::new()
		.num_threads(Threads.max(1))
		.thread_name(|I| format!("fw-duplicates-{I}"))
		.start_handler(|_| unsafe {
			use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
			let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
		})
		.build()
	{
		Ok(P) => P,
		Err(e) => {
			log::warn!("duplicates: no thread pool: {e}");
			return Outcome::default();
		}
	};
	Pool.install(|| find_in(Groups, Cancel, Progress))

}

fn find_in(Groups: Vec<Vec<Candidate>>, Cancel: &AtomicBool, Progress: &Progress) -> Outcome {

	let Skipped = AtomicU32::new(0);
	let Roots = protected_roots();
	let All: Vec<Candidate> = Groups.into_iter().flatten().collect();
	Progress.start(Phase::Starts, All.len() as u64, All.iter().map(|c| c.size.min(HEAD)).sum());
	let read: Vec<Read1> = All
		.par_iter()
		.filter_map(|c| {
			let R = read_start(c, &Roots, Cancel, Progress);
			Progress.files_done.fetch_add(1, Ordering::Relaxed);
			if R.is_none() && !Cancel.load(Ordering::Relaxed) {
				Skipped.fetch_add(1, Ordering::Relaxed);
			}
			R
		})
		.collect();
	if Cancel.load(Ordering::Relaxed) {
		return Outcome { cancelled: true, ..Outcome::default() };
	}
	let mut Pending: Vec<Vec<(Read1, Vec<PathBuf>)>> = Vec::new();
	for G in split_by(read, |R| (R.size, R.head)) {
		let G = merge_links(G);
		if G.len() > 1 {
			Pending.push(G);
		}
	}
	let (Done, Whole): (Vec<_>, Vec<_>) = Pending.into_iter().partition(|G| G[0].0.size <= HEAD);
	let mut Out: Vec<Group> = Done.into_iter().map(to_group).collect();
	let Todo: Vec<&(Read1, Vec<PathBuf>)> = Whole.iter().flatten().collect();
	Progress.start(Phase::Whole, Todo.len() as u64, Todo.iter().map(|(R, _)| R.size).sum());
	let Hashed: Mutex<HashMap<PathBuf, [u8; 32]>> = Mutex::default();
	Todo.par_iter().for_each(|(R, _)| {
		let H = read_whole(R, Cancel, Progress);
		Progress.files_done.fetch_add(1, Ordering::Relaxed);
		match H {
			Some(H) => {
				Hashed.lock().insert(R.path.clone(), H);
			}
			None if !Cancel.load(Ordering::Relaxed) => {
				Skipped.fetch_add(1, Ordering::Relaxed);
			}
			None => {}
		}
	});
	if Cancel.load(Ordering::Relaxed) {
		return Outcome { cancelled: true, ..Outcome::default() };
	}
	let Hashed = Hashed.into_inner();
	for G in Whole {
		let Known: Vec<_> = G.into_iter().filter_map(|e| Hashed.get(&e.0.path).map(|H| (*H, e))).collect();
		Out.extend(split_by(Known, |(H, _)| *H).into_iter().map(|G| to_group(G.into_iter().map(|(_, e)| e).collect())));
	}
	order(&mut Out);
	Progress.phase.store(Phase::Done as u8, Ordering::Relaxed);
	Outcome { groups: Out, skipped: Skipped.into_inner(), cancelled: false }

}

fn to_group(G: Vec<(Read1, Vec<PathBuf>)>) -> Group {
	Group {
		size: G[0].0.size,
		files: G.into_iter().map(|(R, Links)| Dup { path: R.path, modified: R.modified, links: Links, protected: R.protected }).collect(),
	}
}

pub fn readers_for(Root: &Path) -> usize {

	let Letter = crate::diskusage::drive_letter(Root);
	let Penalty = Letter.and_then(|L| crate::drives::seek_penalty(Path::new(&format!("{L}:\\"))));
	if Penalty == Some(true) { 1 } else { 4 }

}

pub struct DupScan {
	cancel: Arc<AtomicBool>,
	progress: Arc<Progress>,
	result: Arc<Mutex<Option<Outcome>>>,
}

impl DupScan {
	pub fn start(Tree: Arc<DiskTree>, Under: u32, Min: u64) -> DupScan {

		let Scan = DupScan { cancel: Arc::default(), progress: Arc::default(), result: Arc::default() };
		let (Cancel, Progress, Result) = (Scan.cancel.clone(), Scan.progress.clone(), Scan.result.clone());
		let _ = std::thread::Builder::new().name("fw-duplicates".into()).spawn(move || {
			let Groups = size_groups(&Tree, Under, Min, &Cancel);
			let Threads = readers_for(Tree.root_path());
			drop(Tree);
			let Out = if Cancel.load(Ordering::Relaxed) { Outcome { cancelled: true, ..Outcome::default() } } else { find(Groups, Threads, &Cancel, &Progress) };
			*Result.lock() = Some(Out);
		});
		Scan

	}

	pub fn progress(&self) -> &Progress {
		&self.progress
	}

	pub fn take(&self) -> Option<Outcome> {
		self.result.lock().take()
	}

	pub fn cancel(&self) {
		self.cancel.store(true, Ordering::Relaxed);
	}
}

impl Drop for DupScan {
	fn drop(&mut self) {
		self.cancel();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::fs;
	use std::sync::atomic::AtomicBool;

	fn temp(Name: &str) -> PathBuf {

		let d = std::env::temp_dir().join(format!("fw-dups-{Name}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&d);
		fs::create_dir_all(&d).unwrap();
		d

	}

	fn search(Dir: &Path, Min: u64) -> Outcome {

		let Tree = DiskTree::build(Dir, &AtomicBool::new(false), &crate::diskusage::Progress::default());
		let Groups = size_groups(&Tree, 0, Min, &AtomicBool::new(false));
		find(Groups, 2, &AtomicBool::new(false), &Progress::default())

	}

	fn names(G: &Group) -> Vec<String> {
		G.files.iter().map(|d| d.path.file_name().unwrap().to_string_lossy().into_owned()).collect()
	}

	#[test]
	fn sizes_only_one_file_has_are_dropped() {

		let G = group_sizes([("a", 5), ("b", 7), ("c", 5), ("d", 9), ("e", 9), ("f", 9)].into_iter());
		let mut Lens: Vec<usize> = G.iter().map(Vec::len).collect();
		Lens.sort();
		assert_eq!(Lens, vec![2, 3]);

	}

	#[test]
	fn a_split_keeps_order_and_drops_lone_keys() {
		assert_eq!(split_by(vec![1, 2, 3, 4, 5, 6], |n| n % 4), vec![vec![1, 5], vec![2, 6]]);
	}

	#[test]
	fn the_biggest_waste_comes_first() {

		let d = |P: &str| Dup { path: P.into(), modified: 0, links: Vec::new(), protected: false };
		let mut G = vec![
			Group { size: 10, files: vec![d("b"), d("a")] },
			Group { size: 4, files: vec![d("x"), d("y"), d("z"), d("w")] },
			Group { size: 100, files: vec![d("m"), d("n")] },
		];
		order(&mut G);
		assert_eq!(G.iter().map(Group::wasted).collect::<Vec<_>>(), vec![100, 12, 10]);
		assert_eq!(G[2].files[0].path, PathBuf::from("a"));

	}

	#[test]
	fn identical_files_are_found_and_lookalikes_are_not() {

		let Dir = temp("find");
		let Big: Vec<u8> = (0..200_000u32).map(|I| (I % 251) as u8).collect();
		fs::write(Dir.join("a.bin"), &Big).unwrap();
		fs::create_dir(Dir.join("sub")).unwrap();
		fs::write(Dir.join("sub").join("a copy.bin"), &Big).unwrap();
		let mut Tail = Big.clone();
		*Tail.last_mut().unwrap() ^= 1;
		fs::write(Dir.join("tail.bin"), &Tail).unwrap();
		let mut Head = Big.clone();
		Head[0] ^= 1;
		fs::write(Dir.join("head.bin"), &Head).unwrap();
		fs::write(Dir.join("s1.txt"), b"same small text").unwrap();
		fs::write(Dir.join("s2.txt"), b"same small text").unwrap();
		fs::write(Dir.join("e1"), b"").unwrap();
		fs::write(Dir.join("e2"), b"").unwrap();

		let Out = search(&Dir, 1);
		assert!(!Out.cancelled);
		assert_eq!(Out.skipped, 0);
		assert_eq!(Out.groups.len(), 2, "{:?}", Out.groups);
		assert_eq!(Out.groups[0].size, 200_000);
		assert_eq!(names(&Out.groups[0]), vec!["a.bin", "a copy.bin"]);
		assert_eq!(names(&Out.groups[1]), vec!["s1.txt", "s2.txt"]);

		let Out = search(&Dir, 1000);
		assert_eq!(Out.groups.len(), 1);
		fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn hard_links_of_one_file_are_one_file() {

		let Dir = temp("links");
		let Body = vec![7u8; 100_000];
		fs::write(Dir.join("one.bin"), &Body).unwrap();
		fs::hard_link(Dir.join("one.bin"), Dir.join("one link.bin")).unwrap();
		assert!(search(&Dir, 1).groups.is_empty());
		fs::write(Dir.join("two.bin"), &Body).unwrap();
		let Out = search(&Dir, 1);
		assert_eq!(Out.groups.len(), 1);
		let G = &Out.groups[0];
		assert_eq!(G.files.len(), 2);
		assert_eq!(G.wasted(), 100_000);
		assert_eq!(G.files.iter().map(|d| d.links.len()).sum::<usize>(), 1);
		fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_copy_with_other_names_frees_nothing() {

		let d = |P: &str, Links: usize| Dup { path: P.into(), modified: 0, links: vec![PathBuf::from("other"); Links], protected: false };
		let G = Group { size: 10, files: vec![d("a", 0), d("b", 0), d("c", 0)] };
		assert_eq!(G.wasted(), 20);
		let G = Group { size: 10, files: vec![d("a", 1), d("b", 0), d("c", 0)] };
		assert_eq!(G.wasted(), 20);
		let G = Group { size: 10, files: vec![d("a", 1), d("b", 2)] };
		assert_eq!(G.wasted(), 0);

	}

	#[test]
	fn a_file_gone_since_the_tree_was_made_is_skipped() {

		let Dir = temp("gone");
		for N in ["x", "y", "z"] {
			fs::write(Dir.join(N), b"twelve bytes").unwrap();
		}
		let Tree = DiskTree::build(&Dir, &AtomicBool::new(false), &crate::diskusage::Progress::default());
		fs::remove_file(Dir.join("z")).unwrap();
		let Groups = size_groups(&Tree, 0, 1, &AtomicBool::new(false));
		let Out = find(Groups, 1, &AtomicBool::new(false), &Progress::default());
		assert_eq!(Out.skipped, 1);
		assert_eq!(Out.groups.len(), 1);
		assert_eq!(Out.groups[0].files.len(), 2);
		fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_cancelled_search_finds_nothing() {

		let Dir = temp("cancel");
		fs::write(Dir.join("a"), b"0123456789").unwrap();
		fs::write(Dir.join("b"), b"0123456789").unwrap();
		let Tree = DiskTree::build(&Dir, &AtomicBool::new(false), &crate::diskusage::Progress::default());
		let Groups = size_groups(&Tree, 0, 1, &AtomicBool::new(false));
		let Out = find(Groups, 1, &AtomicBool::new(true), &Progress::default());
		assert!(Out.cancelled);
		assert!(Out.groups.is_empty());
		fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_changed_file_is_told() {

		let Dir = temp("changed");
		let P = Dir.join("f");
		fs::write(&P, b"abc").unwrap();
		let (Size, Modified, _) = look(&P).unwrap();
		assert!(unchanged(&P, Size, Modified));
		fs::write(&P, b"abcd").unwrap();
		assert!(!unchanged(&P, Size, Modified));
		assert!(!unchanged(&Dir.join("nothing"), Size, Modified));
		fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn a_search_under_a_folder_stays_in_it() {

		let Dir = temp("under");
		fs::create_dir(Dir.join("in")).unwrap();
		fs::write(Dir.join("in").join("a"), b"same").unwrap();
		fs::write(Dir.join("in").join("b"), b"same").unwrap();
		fs::write(Dir.join("c"), b"same").unwrap();
		let Tree = DiskTree::build(&Dir, &AtomicBool::new(false), &crate::diskusage::Progress::default());
		let Under = Tree.find(&Dir.join("in")).unwrap();
		let Groups = size_groups(&Tree, Under, 1, &AtomicBool::new(false));
		assert_eq!(Groups.len(), 1);
		assert_eq!(Groups[0].len(), 2);
		fs::remove_dir_all(&Dir).unwrap();

	}

	#[test]
	fn what_windows_and_programs_keep_is_protected() {

		let Roots = vec![r"c:\windows\".to_string(), r"c:\program files\".to_string(), r"c:\programdata\".to_string()];
		let P = |path: &str, a: u32| is_protected(Path::new(path), a, &Roots);
		assert!(P(r"C:\Windows\System32\DriverStore\FileRepository\nv\a.sys", 0));
		assert!(P(r"c:\WINDOWS\WinSxS\Backup\a.dll", 0));
		assert!(P(r"C:\Program Files\App\b.dll", 0));
		assert!(P(r"C:\ProgramData\NVIDIA Corporation\x.bin", 0));
		assert!(!P(r"C:\WindowsApps-mine\a.dll", 0));
		assert!(!P(r"C:\Program Files Old\b.dll", 0));
		assert!(!P(r"C:\Users\me\Documents\a.dll", 0));
		assert!(P(r"C:\Users\me\pagefile.sys", attrs::SYSTEM));
		assert!(!P(r"C:\Users\me\a.txt", attrs::HIDDEN));
		assert!(P(r"D:\Windows\System32\a.dll", 0));
		assert!(P(r"D:\Program Files (x86)\App\a.dll", 0));
		assert!(P(r"E:\$Recycle.Bin\S-1-5-21\$R123.txt", 0));
		assert!(P(r"E:\System Volume Information\x", 0));
		assert!(!P(r"D:\data\Windows\a.dll", 0));
		assert!(!P(r"D:\WindowsBackup\a.dll", 0));

	}

	#[test]
	fn the_real_system_folders_are_listed() {

		let Roots = protected_roots();
		assert!(!Roots.is_empty());
		assert!(Roots.iter().all(|r| r.ends_with('\\') && *r == r.to_lowercase()));
		let Windir = std::env::var("windir").unwrap();
		assert!(is_protected(&Path::new(&Windir).join("System32").join("kernel32.dll"), 0, &Roots));

	}
}

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use fw_win::diskusage::{DiskTree, Progress};
use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, GetLastError, HANDLE};
use windows::Win32::Storage::FileSystem::{
	CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
	FIND_FIRST_EX_FLAGS, FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW,
	FindNextFileW, FileFullDirectoryInfo, GetFileInformationByHandleEx, OPEN_EXISTING, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

#[derive(Default)]
struct Totals {
	entries: AtomicU64,
	files: AtomicU64,
	dirs: AtomicU64,
	bytes: AtomicU64,
	alloc: AtomicU64,
	skipped: AtomicU64,
}

type Item = (String, u32, u64, u64);

fn wide(P: &Path) -> Vec<u16> {

	let S = P.as_os_str().to_string_lossy();
	let S = if S.starts_with(r"\\") { S.into_owned() } else { format!(r"\\?\{S}") };
	S.encode_utf16().chain(std::iter::once(0)).collect()

}

fn list_ff(Dir: &Path, Large: bool, Out: &mut Vec<Item>) -> bool {

	let Pattern = wide(&Dir.join("*"));
	let mut D = WIN32_FIND_DATAW::default();
	let Flags = if Large { FIND_FIRST_EX_LARGE_FETCH } else { FIND_FIRST_EX_FLAGS(0) };
	let Ok(H) = (unsafe {
		FindFirstFileExW(PCWSTR(Pattern.as_ptr()), FindExInfoBasic, &mut D as *mut _ as *mut _, FindExSearchNameMatch, None, Flags)
	}) else {
		return false;
	};
	loop {
		let Len = D.cFileName.iter().position(|&C| C == 0).unwrap_or(D.cFileName.len());
		let Name = String::from_utf16_lossy(&D.cFileName[..Len]);
		let Size = ((D.nFileSizeHigh as u64) << 32) | D.nFileSizeLow as u64;
		Out.push((Name, D.dwFileAttributes, Size, 0));
		if unsafe { FindNextFileW(H, &mut D) }.is_err() {
			break;
		}
	}
	unsafe {
		let _ = FindClose(H);
	}
	true

}

fn list_gfi(Dir: &Path, Buf: &mut [u64], Out: &mut Vec<Item>) -> bool {

	let path = wide(Dir);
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
		return false;
	};
	let Bytes = std::mem::size_of_val(Buf) as u32;
	let IsOk = loop {
		if unsafe { GetFileInformationByHandleEx(H, FileFullDirectoryInfo, Buf.as_mut_ptr().cast(), Bytes) }.is_err() {
			break unsafe { GetLastError() } == ERROR_NO_MORE_FILES;
		}
		let B: &[u8] = unsafe { std::slice::from_raw_parts(Buf.as_ptr().cast(), Bytes as usize) };
		let mut At = 0usize;
		loop {
			let U32At = |O: usize| u32::from_le_bytes(B[At + O..At + O + 4].try_into().unwrap());
			let U64At = |O: usize| u64::from_le_bytes(B[At + O..At + O + 8].try_into().unwrap());
			let Next = U32At(0) as usize;
			let NameLen = U32At(60) as usize;
			let Name: Vec<u16> =
				B[At + 68..At + 68 + NameLen].as_chunks::<2>().0.iter().map(|&C| u16::from_le_bytes(C)).collect();
			Out.push((String::from_utf16_lossy(&Name), U32At(56), U64At(40), U64At(48)));
			if Next == 0 {
				break;
			}
			At += Next;
		}
	};
	unsafe {
		let _ = CloseHandle(H);
	}
	IsOk

}

#[derive(Clone, Copy)]
enum Lister {
	Ff { large: bool },
	Gfi { kb: usize },
}

fn walk<'s>(Sc: &rayon::Scope<'s>, T: &'s Totals, How: Lister, Dir: PathBuf) {

	let mut Items = Vec::new();
	let IsOk = match How {
		Lister::Ff { large: Large } => list_ff(&Dir, Large, &mut Items),
		Lister::Gfi { kb: Kb } => {
			let mut Buf = vec![0u64; Kb * 1024 / 8];
			list_gfi(&Dir, &mut Buf, &mut Items)
		}
	};
	if !IsOk {
		T.skipped.fetch_add(1, Ordering::Relaxed);
	}
	for (Name, Attrs, Size, Alloc) in Items {
		if Name == "." || Name == ".." || Attrs & 0x400u32 != 0 {
			continue;
		}
		T.entries.fetch_add(1, Ordering::Relaxed);
		if Attrs & 0x10u32 != 0 {
			T.dirs.fetch_add(1, Ordering::Relaxed);
			let Sub = Dir.join(&Name);
			Sc.spawn(move |Sc| walk(Sc, T, How, Sub));
		} else {
			T.files.fetch_add(1, Ordering::Relaxed);
			T.bytes.fetch_add(Size, Ordering::Relaxed);
			T.alloc.fetch_add(Alloc, Ordering::Relaxed);
		}
	}

}

fn pool() -> rayon::ThreadPool {
	rayon::ThreadPoolBuilder::new()
		.num_threads(std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(4, 8))
		.start_handler(|_| unsafe {
			use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
			let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
		})
		.build()
		.unwrap()
}

fn mft(Root: &Path, T: &Totals) -> anyhow::Result<(f64, f64)> {

	use std::os::windows::fs::OpenOptionsExt as _;
	let Volume = match Root.components().next() {
		Some(std::path::Component::Prefix(P)) => match P.kind() {
			std::path::Prefix::Disk(D) | std::path::Prefix::VerbatimDisk(D) => format!("{}:", D as char),
			_ => anyhow::bail!("the MFT is read from a drive letter, not from {}", Root.display()),
		},
		_ => anyhow::bail!("the MFT is read from a drive letter, not from {}", Root.display()),
	};
	let T0 = Instant::now();
	let Table = fw_win::mft::read_volume(&Volume, &AtomicBool::new(false))?;
	let Read = T0.elapsed().as_secs_f64();
	let T1 = Instant::now();
	let RootRec = if Root.parent().is_none() {
		5u32
	} else {
		let F = std::fs::OpenOptions::new().read(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0).open(Root)?;
		file_id(&F)? as u32
	};
	let n = Table.entries.len();
	let mut Start = vec![0u32; n + 1];
	for L in &Table.links {
		Start[L.parent as usize + 1] += 1;
	}
	for I in 0..n {
		Start[I + 1] += Start[I];
	}
	let mut Fill = Start.clone();
	let mut Kids = vec![0u32; Table.links.len()];
	for L in &Table.links {
		let P = L.parent as usize;
		Kids[Fill[P] as usize] = L.record;
		Fill[P] += 1;
	}
	let mut Stack = vec![RootRec];
	while let Some(D) = Stack.pop() {
		for &K in &Kids[Start[D as usize] as usize..Start[D as usize + 1] as usize] {
			let E = &Table.entries[K as usize];
			if !E.used() || K == D || E.attrs & 0x400u32 != 0 {
				continue;
			}
			T.entries.fetch_add(1, Ordering::Relaxed);
			if E.dir() {
				T.dirs.fetch_add(1, Ordering::Relaxed);
				Stack.push(K);
			} else {
				T.files.fetch_add(1, Ordering::Relaxed);
				T.bytes.fetch_add(E.size, Ordering::Relaxed);
			}
		}
	}
	Ok((Read, T1.elapsed().as_secs_f64()))

}

fn file_id(F: &std::fs::File) -> anyhow::Result<u64> {

	use std::os::windows::io::AsRawHandle as _;
	use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
	let mut I = BY_HANDLE_FILE_INFORMATION::default();
	unsafe { GetFileInformationByHandle(HANDLE(F.as_raw_handle()), &mut I)? };
	Ok((((I.nFileIndexHigh as u64) << 32) | I.nFileIndexLow as u64) & fw_win::mft::REF_MASK)

}

fn main() -> anyhow::Result<()> {

	let mut Args: Vec<String> = std::env::args().skip(1).collect();
	let Root = PathBuf::from(Args.remove(0));
	let Rounds = Args.iter().position(|A| A == "--rounds").and_then(|I| Args.get(I + 1)).map_or(1, |n| n.parse().unwrap_or(1));
	let Methods: Vec<&String> = Args.iter().filter(|A| !A.starts_with("--") && A.parse::<u32>().is_err()).collect();
	let pool = pool();
	for Round in 1..=Rounds {
		let Order: Vec<&&String> = if Round % 2 == 0 { Methods.iter().rev().collect() } else { Methods.iter().collect() };
		for M in Order {
			let T = Totals::default();
			let T0 = Instant::now();
			let Extra = match M.as_str() {
				"tree" => {
					let Tree = DiskTree::build(&Root, &AtomicBool::new(false), &Progress::default());
					T.entries.store(Tree.len() as u64 - 1, Ordering::Relaxed);
					T.files.store(Tree.files(0) as u64, Ordering::Relaxed);
					T.bytes.store(Tree.size(0), Ordering::Relaxed);
					T.alloc.store(Tree.allocated(0), Ordering::Relaxed);
					T.skipped.store(Tree.skipped() as u64, Ordering::Relaxed);
					String::new()
				}
				"ff" | "ff-small" => {
					let How = Lister::Ff { large: M.as_str() == "ff" };
					pool.scope(|Sc| walk(Sc, &T, How, Root.clone()));
					String::new()
				}
				G if G.starts_with("gfi") => {
					let Kb = G.trim_start_matches("gfi").trim_end_matches('k').parse().unwrap_or(64);
					pool.scope(|Sc| walk(Sc, &T, Lister::Gfi { kb: Kb }, Root.clone()));
					String::new()
				}
				"mft" => match mft(&Root, &T) {
					Ok((Read, Sum)) => format!(" (MFT read {Read:.2} s, subtree {Sum:.2} s)"),
					Err(E) => {
						println!("mft: {E}");
						continue;
					}
				},
				Other => {
					println!("unknown method {Other}");
					continue;
				}
			};
			let Secs = T0.elapsed().as_secs_f64();
			println!(
				"round {Round} {M:>8}: {Secs:7.2} s  {:>9} entries {:>9} files {:>8} dirs {:>9.2} GB  on disk {:>9.2} GB  unreadable {}{Extra}",
				T.entries.load(Ordering::Relaxed),
				T.files.load(Ordering::Relaxed),
				T.dirs.load(Ordering::Relaxed),
				T.bytes.load(Ordering::Relaxed) as f64 / 1e9,
				T.alloc.load(Ordering::Relaxed) as f64 / 1e9,
				T.skipped.load(Ordering::Relaxed),
			);
		}
	}
	Ok(())

}

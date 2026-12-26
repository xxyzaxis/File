use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use windows::Win32::Storage::FileSystem::{
	COPY_FILE_FAIL_IF_EXISTS, COPY_FILE_RESTARTABLE, COPYFILE2_CALLBACK_CHUNK_FINISHED, COPYFILE2_EXTENDED_PARAMETERS, COPYFILE2_MESSAGE,
	COPYFILE2_MESSAGE_ACTION, COPYFILE2_PROGRESS_CANCEL, COPYFILE2_PROGRESS_CONTINUE, CopyFile2, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_READONLY,
	FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAGS_AND_ATTRIBUTES, GetFileAttributesW, MOVE_FILE_FLAGS, MOVEFILE_REPLACE_EXISTING, MoveFileExW, SetFileAttributesW,
};
use windows::core::PCWSTR;

use crate::fileops::{Names, NoRoom, Tracker, Transfer};
use crate::wide::long_path;

const BIG: u64 = 8 << 20;
const RESTARTABLE_MIN: u64 = 2 << 30;
const RENAME_WEIGHT: u64 = 64 << 10;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Verify {
	#[default]
	Off,
	Quick,
	Full,
}

#[derive(Clone, Debug)]
pub struct Conflict {
	pub src: PathBuf,
	pub dst: PathBuf,
	pub src_dir: bool,
	pub dst_dir: bool,
	pub src_size: u64,
	pub dst_size: u64,
	pub src_time: Option<SystemTime>,
	pub dst_time: Option<SystemTime>,
}

impl Conflict {
	pub fn mismatched(&self) -> bool {
		self.src_dir != self.dst_dir
	}
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Resolve {
	Replace,
	Skip,
	KeepBoth,
	As(String),
}

fn plain_name(Name: &str) -> bool {

	let n = Name.trim();
	!n.is_empty() && n != "." && n != ".." && !n.contains(['\\', '/', ':']) && n == Name

}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
	Copy,
	Rename,
}

#[derive(Clone, Debug)]
struct Job {
	src: PathBuf,
	dst: PathBuf,
	size: u64,
	op: Op,
	replace: bool,
	resume: bool,
}

#[derive(Default)]
struct Plan {
	dirs: Vec<PathBuf>,
	jobs: Vec<Job>,
	conflicts: Vec<(Conflict, Job)>,
	undo: Vec<(PathBuf, PathBuf)>,
	new_dirs: Vec<(PathBuf, PathBuf)>,
	src_dirs: Vec<PathBuf>,
	whole: Vec<PathBuf>,
	apart: Vec<DirFallback>,
	taken: HashSet<String>,
	replaced: u64,
}

fn same_file(a: &Path, b: &Path) -> bool {

	use std::os::windows::fs::OpenOptionsExt;
	use std::os::windows::io::AsRawHandle;
	use windows::Win32::Foundation::HANDLE;
	use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
	const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;

	let Id = |p: &Path| -> Option<(u32, u32, u32)> {
		let f = std::fs::OpenOptions::new()
			.access_mode(0)
			.share_mode(7)
			.custom_flags(FILE_FLAG_BACKUP_SEMANTICS | 0x0020_0000u32)
			.open(p)
			.ok()?;
		let mut Info = BY_HANDLE_FILE_INFORMATION::default();
		unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut Info) }.ok()?;
		Some((Info.dwVolumeSerialNumber, Info.nFileIndexHigh, Info.nFileIndexLow))
	};
	matches!((Id(a), Id(b)), (Some(x), Some(y)) if x == y)

}

fn listed_ids(Dir: &Path) -> Option<(u32, Option<HashMap<OsString, u128>>)> {

	use std::os::windows::ffi::OsStringExt;
	use std::os::windows::fs::OpenOptionsExt;
	use std::os::windows::io::AsRawHandle;
	use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE};
	use windows::Win32::Storage::FileSystem::{
		BY_HANDLE_FILE_INFORMATION, FILE_ID_EXTD_DIR_INFO, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
	};

	const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
	let f = std::fs::OpenOptions::new().access_mode(1u32).share_mode(7).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(Dir).ok()?;
	let H = HANDLE(f.as_raw_handle());
	let mut Info = BY_HANDLE_FILE_INFORMATION::default();
	unsafe { GetFileInformationByHandle(H, &mut Info) }.ok()?;
	let mut Ids = HashMap::new();
	let mut Buf = vec![0u64; 8 * 1024];
	let mut Class = FileIdExtdDirectoryRestartInfo;
	loop {
		if let Err(e) = unsafe { GetFileInformationByHandleEx(H, Class, Buf.as_mut_ptr().cast(), (Buf.len() * 8) as u32) } {
			let Done = Class == FileIdExtdDirectoryInfo && e.code() == ERROR_NO_MORE_FILES.to_hresult();
			return Some((Info.dwVolumeSerialNumber, Done.then_some(Ids)));
		}
		Class = FileIdExtdDirectoryInfo;
		let Base = Buf.as_ptr().cast::<u8>();
		let mut Off = 0;
		loop {
			let e = unsafe { &*Base.add(Off).cast::<FILE_ID_EXTD_DIR_INFO>() };
			let Name = unsafe { std::slice::from_raw_parts(e.FileName.as_ptr(), e.FileNameLength as usize / 2) };
			Ids.insert(OsString::from_wide(Name), u128::from_le_bytes(e.FileId.Identifier));
			if e.NextEntryOffset == 0 {
				break;
			}
			Off += e.NextEntryOffset as usize;
		}
	}

}

fn key(p: &Path) -> String {
	p.to_string_lossy().to_lowercase()
}

pub(crate) fn is_reparse(M: &std::fs::Metadata) -> bool {

	use std::os::windows::fs::MetadataExt;
	M.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0

}

struct HasLink;

impl Plan {
	fn top(&mut self, Src: &Path, DestDir: &Path, Rename: bool, Name: Option<&std::ffi::OsStr>) {

		let Some(Name) = Name.or(Src.file_name()) else {
			self.whole.push(Src.to_path_buf());
			return;
		};
		let Dst = DestDir.join(Name);
		let Meta = match std::fs::symlink_metadata(Src) {
			Ok(M) if !is_reparse(&M) => M,
			_ => {
				self.whole.push(Src.to_path_buf());
				return;
			}
		};
		if Meta.is_dir() && inside(DestDir, Src) {
			self.whole.push(Src.to_path_buf());
			return;
		}
		let mut Sub = Plan { taken: std::mem::take(&mut self.taken), ..Default::default() };
		match Sub.visit(Src, &Dst, &Meta, Rename) {
			Ok(()) => {
				self.taken = std::mem::take(&mut Sub.taken);
				self.dirs.extend(Sub.dirs);
				self.jobs.extend(Sub.jobs);
				self.conflicts.extend(Sub.conflicts);
				self.undo.extend(Sub.undo);
				self.new_dirs.extend(Sub.new_dirs);
				self.src_dirs.extend(Sub.src_dirs);
			}
			Err(HasLink) => {
				let mut Taken = std::mem::take(&mut Sub.taken);
				for J in Sub.jobs.iter().chain(Sub.conflicts.iter().map(|c| &c.1)) {
					Taken.remove(&key(&J.dst));
				}
				for d in &Sub.dirs {
					Taken.remove(&key(d));
				}
				self.taken = Taken;
				self.whole.push(Src.to_path_buf());
			}
		}

	}

	fn visit(&mut self, Src: &Path, Dst: &Path, Meta: &std::fs::Metadata, Rename: bool) -> Result<(), HasLink> {
		self.visit_known(Src, Dst, Meta, Rename, None)
	}

	fn visit_known(&mut self, Src: &Path, Dst: &Path, Meta: &std::fs::Metadata, Rename: bool, Known: Option<(std::fs::Metadata, bool)>) -> Result<(), HasLink> {

		if self.taken.contains(&key(Dst)) {
			let Free = self.free_name(Dst, Meta.is_dir());
			return self.visit(Src, &Free, Meta, Rename);
		}
		let (There, Same) = match Known {
			Some((d, Same)) => (Some(d), Same),
			None => {
				let There = std::fs::symlink_metadata(Dst).ok();
				let Same = There.is_some() && same_file(Src, Dst);
				(There, Same)
			}
		};
		if Same {
			return Ok(());
		}
		match There {
			None if Rename => {
				self.taken.insert(key(Dst));
				self.jobs.push(Job { src: Src.into(), dst: Dst.into(), size: RENAME_WEIGHT, op: Op::Rename, replace: false, resume: false });
				self.undo.push((Src.into(), Dst.into()));
			}
			None if Meta.is_dir() => {
				self.new_tree(Src, Dst)?;
				self.undo.push((Src.into(), Dst.into()));
			}
			None => {
				self.taken.insert(key(Dst));
				self.jobs.push(Job { src: Src.into(), dst: Dst.into(), size: Meta.len(), op: Op::Copy, replace: false, resume: false });
				self.undo.push((Src.into(), Dst.into()));
			}
			Some(d) if Meta.is_dir() && d.is_dir() && !is_reparse(&d) => {
				self.src_dirs.push(Src.into());
				let Items: Vec<(OsString, std::io::Result<std::fs::Metadata>)> =
					std::fs::read_dir(Src).and_then(|Rd| Rd.map(|e| e.map(|e| (e.file_name(), e.metadata()))).collect()).map_err(|_| HasLink)?;
				let Most = Items.len().saturating_mul(64);
				let Listed: HashMap<OsString, std::fs::Metadata> = std::fs::read_dir(Dst)
					.map(|R| R.take(Most + 1).flatten().filter_map(|e| Some((e.file_name(), e.metadata().ok()?))).collect())
					.unwrap_or_default();
				let Ids = (Listed.len() <= Most).then(|| listed_ids(Src).zip(listed_ids(Dst))).flatten();
				let OneFile = |Name: &OsString| -> Option<bool> {
					let ((Sv, s), (Dv, d)) = Ids.as_ref()?;
					if Sv != Dv {
						return Some(false);
					}
					let (a, b) = (*s.as_ref()?.get(Name)?, *d.as_ref()?.get(Name)?);
					let Real = |X: u128| X != 0 && X != u128::MAX && X != u64::MAX as u128;
					(Real(a) && Real(b)).then_some(a == b)
				};
				for (Name, M) in Items {
					let M = M.map_err(|_| HasLink)?;
					if is_reparse(&M) {
						return Err(HasLink);
					}
					let Known = Listed.get(&Name).and_then(|d| Some((d.clone(), OneFile(&Name)?)));
					self.visit_known(&Src.join(&Name), &Dst.join(&Name), &M, Rename, Known)?;
				}
			}
			Some(d) => {
				use std::os::windows::fs::MetadataExt;
				let c = Conflict {
					src: Src.into(),
					dst: Dst.into(),
					src_dir: Meta.is_dir(),
					dst_dir: d.is_dir(),
					src_size: if Meta.is_dir() { 0 } else { Meta.len() },
					dst_size: if d.is_dir() { 0 } else { d.file_size() },
					src_time: Meta.modified().ok(),
					dst_time: d.modified().ok(),
				};
				if Meta.is_dir() {
					check_tree(Src)?;
				}
				let Size = if Rename { RENAME_WEIGHT } else { Meta.len() };
				self.conflicts.push((c, Job { src: Src.into(), dst: Dst.into(), size: Size, op: if Rename { Op::Rename } else { Op::Copy }, replace: false, resume: false }));
			}
		}
		Ok(())

	}

	fn new_tree(&mut self, Src: &Path, Dst: &Path) -> Result<(), HasLink> {

		self.taken.insert(key(Dst));
		self.dirs.push(Dst.into());
		self.new_dirs.push((Src.into(), Dst.into()));
		let mut Stack = vec![(Src.to_path_buf(), Dst.to_path_buf())];
		while let Some((From, To)) = Stack.pop() {
			let Rd = std::fs::read_dir(&From).map_err(|_| HasLink)?;
			for e in Rd {
				let e = e.map_err(|_| HasLink)?;
				let M = e.metadata().map_err(|_| HasLink)?;
				if is_reparse(&M) {
					return Err(HasLink);
				}
				let (a, b) = (e.path(), To.join(e.file_name()));
				if M.is_dir() {
					self.dirs.push(b.clone());
					self.new_dirs.push((a.clone(), b.clone()));
					Stack.push((a, b));
				} else {
					self.jobs.push(Job { src: a, dst: b, size: M.len(), op: Op::Copy, replace: false, resume: false });
				}
			}
		}
		Ok(())

	}

	fn resolve(&mut self, Answers: &[Resolve]) {

		let Conflicts = std::mem::take(&mut self.conflicts);
		for ((c, mut Job), R) in Conflicts.into_iter().zip(Answers.iter().cloned()) {
			let mut R = if R == Resolve::Replace && c.mismatched() { Resolve::KeepBoth } else { R };
			if R == Resolve::Replace && self.taken.contains(&key(&Job.dst)) {
				R = Resolve::KeepBoth;
			}
			match R {
				Resolve::Skip => {}
				Resolve::Replace => {
					Job.replace = true;
					self.replaced += c.dst_size;
					self.taken.insert(key(&Job.dst));
					self.undo.push((Job.src.clone(), Job.dst.clone()));
					self.jobs.push(Job);
				}
				Resolve::KeepBoth | Resolve::As(_) => {
					let Wanted = match &R {
						Resolve::As(Name) if plain_name(Name) => Some(c.dst.with_file_name(Name)),
						_ => None,
					};
					let Dst = match Wanted {
						Some(w) if !self.taken.contains(&key(&w)) && std::fs::symlink_metadata(&w).is_err() => w,
						Some(w) => self.free_name(&w, c.src_dir),
						None => self.free_name(&c.dst, c.src_dir),
					};
					if Job.op == Op::Rename || !c.src_dir {
						self.taken.insert(key(&Dst));
						self.undo.push((Job.src.clone(), Dst.clone()));
						self.jobs.push(Job { dst: Dst, ..Job });
					} else {
						let Planned = (self.dirs.len(), self.new_dirs.len(), self.jobs.len());
						if self.new_tree(&c.src, &Dst).is_ok() {
							self.undo.push((c.src.clone(), Dst));
						} else {
							self.dirs.truncate(Planned.0);
							self.new_dirs.truncate(Planned.1);
							self.jobs.truncate(Planned.2);
							self.taken.insert(key(&Dst));
							self.apart.push(DirFallback { src: c.src.clone(), parent: Dst.parent().unwrap_or(Path::new("")).to_path_buf(), dst: Dst });
						}
					}
				}
			}
		}

	}

	fn free_name(&self, Dst: &Path, IsDir: bool) -> PathBuf {

		let Dir = Dst.parent().unwrap_or(Path::new(""));
		let Name = Dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
		let (Stem, Ext) = match Name.rfind('.') {
			Some(I) if I > 0 && !IsDir => (Name[..I].to_string(), Name[I..].to_string()),
			_ => (Name.clone(), String::new()),
		};
		(2..)
			.map(|n| Dir.join(format!("{Stem} ({n}){Ext}")))
			.find(|p| !self.taken.contains(&key(p)) && std::fs::symlink_metadata(p).is_err())
			.expect("a free name")

	}
}

fn check_tree(Dir: &Path) -> Result<(), HasLink> {

	let mut Stack = vec![Dir.to_path_buf()];
	while let Some(d) = Stack.pop() {
		for e in std::fs::read_dir(&d).map_err(|_| HasLink)? {
			let e = e.map_err(|_| HasLink)?;
			let M = e.metadata().map_err(|_| HasLink)?;
			if is_reparse(&M) {
				return Err(HasLink);
			}
			if M.is_dir() {
				Stack.push(e.path());
			}
		}
	}
	Ok(())

}

fn plan(Sources: &[PathBuf], DestDir: &Path, Rename: bool, names: &Names) -> Plan {

	let mut p = Plan::default();
	for s in Sources {
		p.top(s, DestDir, Rename, names.get(s).map(|n| n.as_os_str()));
	}
	p

}

fn order(Jobs: Vec<Job>) -> Vec<Job> {

	let (mut Big, Small): (Vec<Job>, Vec<Job>) = Jobs.into_iter().partition(|J| J.size >= BIG);
	Big.sort_by_key(|J| std::cmp::Reverse(J.size));
	let mut Folders: Vec<std::collections::VecDeque<Job>> = Vec::new();
	let mut At: std::collections::HashMap<PathBuf, usize> = Default::default();
	for J in Small {
		let Parent = J.dst.parent().map(Path::to_path_buf).unwrap_or_default();
		let Ix = *At.entry(Parent).or_insert_with(|| {
			Folders.push(Default::default());
			Folders.len() - 1
		});
		Folders[Ix].push_back(J);
	}
	let mut Out = Big;
	loop {
		let Before = Out.len();
		for Q in Folders.iter_mut() {
			if let Some(J) = Q.pop_front() {
				Out.push(J);
			}
		}
		if Out.len() == Before {
			break;
		}
	}
	Out

}

struct Run<'a> {
	tracker: &'a Tracker,
	tag: String,
	restartable: bool,
	total: u64,
	done: AtomicU64,
	cancel: AtomicI32,
	clock: Mutex<(Instant, u64)>,
	last_report: Mutex<Instant>,
}

impl Run<'_> {
	fn cancelled(&self) -> bool {

		if self.tracker.cancel.load(Ordering::Relaxed) {
			self.cancel.store(1, Ordering::Relaxed);
		}
		self.cancel.load(Ordering::Relaxed) != 0

	}

	fn wait_if_paused(&self) {

		if !self.tracker.paused.load(Ordering::Relaxed) {
			return;
		}
		let From = Instant::now();
		while self.tracker.paused.load(Ordering::Relaxed) && !self.cancelled() {
			std::thread::sleep(Duration::from_millis(100));
		}
		let mut c = self.clock.lock().unwrap();
		c.0 += From.elapsed();

	}

	fn add(&self, Bytes: u64, Name: Option<&Path>) {

		self.done.fetch_add(Bytes, Ordering::Relaxed);
		let Limit = self.tracker.limit.load(Ordering::Relaxed);
		if Limit > 0 {
			let Wait = {
				let mut c = self.clock.lock().unwrap();
				c.1 += Bytes;
				let Due = Duration::from_secs_f64(c.1 as f64 / Limit as f64);
				Due.saturating_sub(c.0.elapsed())
			};
			if !Wait.is_zero() {
				std::thread::sleep(Wait.min(Duration::from_millis(500)));
			}
		}
		let mut Last = self.last_report.lock().unwrap();
		if Last.elapsed() >= Duration::from_millis(50) {
			*Last = Instant::now();
			drop(Last);
			self.report(Name);
		}

	}

	fn report(&self, Name: Option<&Path>) {

		let d = self.done.load(Ordering::Relaxed).min(self.total);
		let Permille = (d as u128 * 1000 / self.total.max(1) as u128) as u32;
		self.tracker.bytes.set(d, self.total);
		(self.tracker.on_progress)(1000, Permille, Name.and_then(|n| n.file_name()).map(|n| n.to_string_lossy().into_owned()));

	}
}

struct FileCtx<'a> {
	run: &'a Run<'a>,
	name: &'a Path,
	sent: Cell<u64>,
}

unsafe extern "system" fn on_chunk(Msg: *const COPYFILE2_MESSAGE, Ctx: *const core::ffi::c_void) -> COPYFILE2_MESSAGE_ACTION {

	let (Msg, Ctx) = unsafe { (&*Msg, &*(Ctx as *const FileCtx)) };
	if Msg.Type == COPYFILE2_CALLBACK_CHUNK_FINISHED {
		let Total = unsafe { Msg.Info.ChunkFinished.uliTotalBytesTransferred };
		let Delta = Total.saturating_sub(Ctx.sent.replace(Total));
		Ctx.run.add(Delta, Some(Ctx.name));
	}
	Ctx.run.wait_if_paused();
	if Ctx.run.cancelled() { COPYFILE2_PROGRESS_CANCEL } else { COPYFILE2_PROGRESS_CONTINUE }

}

fn hold_source(Src: &Path) -> Option<std::fs::File> {

	use std::os::windows::fs::OpenOptionsExt;
	const FILE_SHARE_READ_WRITE: u32 = 1 | 2;
	std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ_WRITE).open(Src).ok()

}

const HOLD_MIN: u64 = 1 << 20;

fn copies_restartably(Journal: bool, Size: u64, Src: &Path, Dst: &Path) -> bool {
	Journal && Size >= RESTARTABLE_MIN && !crate::drives::is_network_path(Src) && !crate::drives::is_network_path(Dst)
}

fn copy_file(Src: &Path, Dst: &Path, Size: u64, Run: &Run, Restart: bool) -> windows::core::Result<()> {

	let _held = (Size >= HOLD_MIN).then(|| hold_source(Src)).flatten();
	let (s, d) = (long_path(Src), long_path(Dst));
	let mut Flags = if Restart { 0 } else { COPY_FILE_FAIL_IF_EXISTS.0 };
	if copies_restartably(Run.restartable, Size, Src, Dst) {
		Flags |= COPY_FILE_RESTARTABLE.0;
	}
	let Ctx = FileCtx { run: Run, name: Src, sent: Cell::new(0) };
	let Params = COPYFILE2_EXTENDED_PARAMETERS {
		dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
		dwCopyFlags: windows::Win32::Storage::FileSystem::COPYFILE_FLAGS(Flags),
		pfCancel: Run.cancel.as_ptr() as *mut windows_core::BOOL,
		pProgressRoutine: Some(on_chunk),
		pvCallbackContext: &Ctx as *const FileCtx as *mut core::ffi::c_void,
	};
	let R = unsafe { CopyFile2(PCWSTR(s.as_ptr()), PCWSTR(d.as_ptr()), Some(&Params)) };
	Run.add(Size.max(1).saturating_sub(Ctx.sent.get()), None);
	R

}

fn move_into_place(From: &Path, To: &Path, Replace: bool) -> windows::core::Result<()> {

	let (f, T) = (long_path(From), long_path(To));
	let Flags = if Replace { MOVEFILE_REPLACE_EXISTING } else { MOVE_FILE_FLAGS(0) };
	let R = unsafe { MoveFileExW(PCWSTR(f.as_ptr()), PCWSTR(T.as_ptr()), Flags) };
	if R.is_err() && Replace {
		unsafe {
			let a = GetFileAttributesW(PCWSTR(T.as_ptr()));
			if a != u32::MAX && a & FILE_ATTRIBUTE_READONLY.0 != 0 {
				let _ = SetFileAttributesW(PCWSTR(T.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(a & !FILE_ATTRIBUTE_READONLY.0));
				return MoveFileExW(PCWSTR(f.as_ptr()), PCWSTR(T.as_ptr()), Flags);
			}
		}
	}
	R

}

fn part_name(Dst: &Path, Tag: &str) -> PathBuf {

	let Name = Dst.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
	Dst.with_file_name(format!(".{Name}.{Tag}.rfpart"))

}

fn copy_or_resume(J: &Job, To: &Path, Run: &Run) -> windows::core::Result<()> {

	if J.resume && std::fs::symlink_metadata(To).is_ok() {
		match copy_file(&J.src, To, J.size, Run, true) {
			Ok(()) => {
				log::info!("fastcopy: carried on {} where it stopped", J.dst.display());
				return Ok(());
			}
			Err(e) if Run.cancelled() => return Err(e),
			Err(e) => {
				log::info!("fastcopy: resume of {} failed ({e}), copying it again", J.dst.display());
				let _ = std::fs::remove_file(To);
			}
		}
	}
	copy_file(&J.src, To, J.size, Run, false)

}

pub static DROP_WSL_ZONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn on_wsl(p: &Path) -> bool {

	let s = p.to_string_lossy().to_lowercase();
	let s = s.strip_prefix(r"\\?\unc\").or_else(|| s.strip_prefix(r"\\")).unwrap_or("");
	s.starts_with(r"wsl.localhost\") || s.starts_with(r"wsl$\")

}

fn wsl_zone_files(File: &Path) -> [PathBuf; 2] {

	let mut a = File.as_os_str().to_owned();
	a.push(":Zone.Identifier");
	let mut b = File.as_os_str().to_owned();
	b.push("\u{F03A}Zone.Identifier");
	[PathBuf::from(a), PathBuf::from(b)]

}

fn drop_wsl_zone(Dst: &Path) {

	if !DROP_WSL_ZONE.load(Ordering::Relaxed) || !on_wsl(Dst) {
		return;
	}
	for f in wsl_zone_files(Dst) {
		if std::fs::remove_file(&f).is_ok() {
			log::info!("fastcopy: dropped the download mark beside {}", Dst.display());
			break;
		}
	}

}

fn run_job(J: &Job, Run: &Run) -> windows::core::Result<()> {

	let R = run_job_inner(J, Run);
	if R.is_ok() && J.op == Op::Copy {
		drop_wsl_zone(&J.dst);
	}
	R

}

fn run_job_inner(J: &Job, Run: &Run) -> windows::core::Result<()> {
	match J.op {
		Op::Rename => {
			let R = move_into_place(&J.src, &J.dst, J.replace);
			Run.add(J.size, Some(&J.src));
			R
		}
		Op::Copy if J.replace => {
			let Tmp = part_name(&J.dst, &Run.tag);
			if !J.resume {
				let _ = std::fs::remove_file(&Tmp);
			}
			copy_or_resume(J, &Tmp, Run)?;
			drop_wsl_zone(&Tmp);
			move_into_place(&Tmp, &J.dst, true).inspect_err(|_| {
				let _ = std::fs::remove_file(&Tmp);
			})
		}
		Op::Copy => copy_or_resume(J, &J.dst, Run),
	}
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DirFallback {
	src: PathBuf,
	parent: PathBuf,
	dst: PathBuf,
}

#[derive(Default)]
pub struct Outcome {
	pub undo: Vec<(PathBuf, PathBuf)>,
	pub failed: Vec<(PathBuf, PathBuf)>,
	failed_dirs: Vec<DirFallback>,
	pub whole: Vec<PathBuf>,
	copied: Vec<(PathBuf, PathBuf)>,
	src_dirs: Vec<PathBuf>,
	cancelled: bool,
	blocked: bool,
}

fn execute(Kind: Transfer, Sources: &[PathBuf], DestDir: &Path, Tracker: &Tracker, Threads: usize, Rename: bool) -> (Outcome, Option<Jr>) {

	let mut p = plan(Sources, DestDir, Rename, &Tracker.names.lock().unwrap());
	if !p.conflicts.is_empty() {
		let List: Vec<Conflict> = p.conflicts.iter().map(|c| c.0.clone()).collect();
		let Answers = match &Tracker.ask {
			Some(Ask) => Ask(&List),
			None => Some(vec![Resolve::KeepBoth; List.len()]),
		};
		match Answers {
			Some(a) => p.resolve(&a),
			None => return (Outcome { cancelled: true, ..Default::default() }, None),
		}
	}
	let Need = p.jobs.iter().filter(|J| J.op == Op::Copy).map(|J| J.size).sum::<u64>().saturating_sub(p.replaced);
	let Ask = |Free| Tracker.no_room.as_ref().map_or(NoRoom::Anyway, |Ask| Ask(DestDir, Need, Free));
	if !settle_room(|| short_of_room(Need, Sources, DestDir), Ask) {
		return (Outcome { cancelled: true, ..Default::default() }, None);
	}
	p.jobs = order(std::mem::take(&mut p.jobs));
	let Jr = journal_start(Kind, Rename, Tracker.verify_mode(), Sources, DestDir, &p);
	let n = p.jobs.len();
	let Out = run_jobs(p, Tracker, Threads, Jr.as_ref().map(|J| (J, (0..n).collect::<Vec<_>>())), Vec::new());
	(Out, Jr)

}

fn settle_room(Short: impl Fn() -> Option<u64>, Ask: impl Fn(u64) -> NoRoom) -> bool {

	while let Some(Free) = Short() {
		match Ask(Free) {
			NoRoom::Retry => {}
			NoRoom::Anyway => return true,
			NoRoom::Cancel => return false,
		}
	}
	true

}

fn short_of_room(Need: u64, Sources: &[PathBuf], Dir: &Path) -> Option<u64> {

	use std::os::windows::fs::MetadataExt;
	let (Free, Total) = crate::drives::space_of(Dir)?;
	if Free >= Need || Total == 0 {
		return None;
	}
	let Compressed = std::fs::metadata(Dir).is_ok_and(|M| M.file_attributes() & FILE_ATTRIBUTE_COMPRESSED.0 != 0);
	let Root = format!("{}\\", volume_key(Dir));
	let Shared = Sources.iter().all(|s| same_volume(s, Dir)) && crate::drives::label_and_fs_of(Path::new(&Root)).is_some_and(|(_, Fs)| Fs == "ReFS");
	(!Compressed && !Shared).then_some(Free)

}

fn make_dirs(Dirs: &[PathBuf], mut Mkdir: impl FnMut(&Path) -> std::io::Result<()>) -> (Vec<PathBuf>, bool) {

	let mut Order: Vec<&PathBuf> = Dirs.iter().collect();
	Order.sort_by_key(|d| d.components().count());
	let mut Failed: Vec<PathBuf> = Vec::new();
	let mut blocked = false;
	for d in Order {
		if Failed.iter().any(|f| d.starts_with(f)) {
			continue;
		}
		if let Err(e) = Mkdir(d) {
			if e.kind() == std::io::ErrorKind::AlreadyExists && std::fs::symlink_metadata(d).is_ok_and(|M| M.is_dir()) {
				continue;
			}
			log::warn!("fastcopy: mkdir {}: {e}", d.display());
			blocked = blocked || d.parent().is_some_and(|Parent| crate::protected::refused(Parent, &e));
			Failed.push(d.clone());
		}
	}
	(Failed, blocked)

}

fn prune_failed_dirs(p: &mut Plan, FailedDirs: &[PathBuf], Journal: &mut Option<(&Jr, Vec<usize>)>) -> Vec<DirFallback> {

	if FailedDirs.is_empty() {
		return Vec::new();
	}
	let mut Fallbacks = Vec::new();
	let mut Handed: Vec<PathBuf> = Vec::new();
	for d in FailedDirs {
		let Some((Src, _)) = p.new_dirs.iter().find(|(_, Dst)| Dst == d) else {
			continue;
		};
		let Some(Parent) = d.parent().filter(|p| !p.as_os_str().is_empty()) else {
			continue;
		};
		Fallbacks.push(DirFallback { src: Src.clone(), parent: Parent.to_path_buf(), dst: d.clone() });
		Handed.push(d.clone());
	}
	if Handed.is_empty() {
		return Fallbacks;
	}
	let Under = |path: &Path| Handed.iter().any(|d| path.starts_with(d));
	if let Some((_, Ix)) = Journal.as_mut() {
		let mut KeptJobs = Vec::with_capacity(p.jobs.len());
		let mut KeptIx = Vec::with_capacity(Ix.len());
		for (J, I) in std::mem::take(&mut p.jobs).into_iter().zip(std::mem::take(Ix)) {
			if !Under(&J.dst) {
				KeptJobs.push(J);
				KeptIx.push(I);
			}
		}
		p.jobs = KeptJobs;
		*Ix = KeptIx;
	} else {
		p.jobs.retain(|J| !Under(&J.dst));
	}
	p.new_dirs.retain(|(_, Dst)| !Under(Dst));
	p.undo.retain(|(_, Dst)| !Under(Dst));
	Fallbacks

}

fn run_jobs(p: Plan, Tracker: &Tracker, Threads: usize, Journal: Option<(&Jr, Vec<usize>)>, Already: Vec<(PathBuf, PathBuf)>) -> Outcome {
	run_jobs_with_mkdir(p, Tracker, Threads, Journal, Already, |d| std::fs::create_dir(d))
}

fn run_jobs_with_mkdir(
	mut p: Plan,
	Tracker: &Tracker,
	Threads: usize,
	mut Journal: Option<(&Jr, Vec<usize>)>,
	Already: Vec<(PathBuf, PathBuf)>,
	Mkdir: impl FnMut(&Path) -> std::io::Result<()>,
) -> Outcome {

	let (FailedDirPaths, blocked) = make_dirs(&p.dirs, Mkdir);
	let mut FailedDirs = prune_failed_dirs(&mut p, &FailedDirPaths, &mut Journal);
	FailedDirs.append(&mut p.apart);
	let Jobs = std::mem::take(&mut p.jobs);
	let Tag = Journal.as_ref().and_then(|(Jr, _)| Jr.path.file_stem()).map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| std::process::id().to_string());
	let Run = Run {
		tracker: Tracker,
		tag: Tag,
		restartable: Journal.is_some(),
		total: Jobs.iter().map(|J| J.size.max(1)).sum::<u64>().max(1),
		done: AtomicU64::new(0),
		cancel: AtomicI32::new(0),
		clock: Mutex::new((Instant::now(), 0)),
		last_report: Mutex::new(Instant::now() - Duration::from_secs(1)),
	};
	let Next = AtomicUsize::new(0);
	let Failed = Mutex::new(Vec::new());
	let Done = Mutex::new(Vec::new());
	std::thread::scope(|s| {
		for _ in 0..Threads.clamp(1, Jobs.len().max(1)) {
			s.spawn(|| {
				loop {
					Run.wait_if_paused();
					if Run.cancelled() {
						return;
					}
					let I = Next.fetch_add(1, Ordering::Relaxed);
					let Some(J) = Jobs.get(I) else { return };
					match run_job(J, &Run) {
						Ok(()) => {
							Done.lock().unwrap().push(I);
							if let Some((Jr, Ix)) = &Journal {
								Jr.done(Ix[I]);
							}
						}
						Err(e) => {
							if !Run.cancelled() {
								log::info!("fastcopy: {} → shell ({e})", J.src.display());
								Failed.lock().unwrap().push(I);
							}
						}
					}
				}
			});
		}
	});
	Run.report(None);
	if let Some((Jr, _)) = &Journal {
		Jr.sync();
	}
	let Cancelled = Run.cancelled();
	for (Src, Dst) in &p.new_dirs {
		if let Ok(M) = std::fs::metadata(Src) {
			use std::os::windows::fs::MetadataExt;
			let w = long_path(Dst);
			unsafe {
				let _ = SetFileAttributesW(PCWSTR(w.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(M.file_attributes()));
			}
		}
	}
	let Failed: Vec<(PathBuf, PathBuf)> = Failed
		.into_inner()
		.unwrap()
		.into_iter()
		.map(|I| (Jobs[I].src.clone(), Jobs[I].dst.clone()))
		.collect();
	let DoneIndices = Done.into_inner().unwrap();
	let DonePairs: HashSet<(&Path, &Path)> = DoneIndices.iter().map(|&I| (Jobs[I].src.as_path(), Jobs[I].dst.as_path())).collect();
	let JobPairs: HashSet<(&Path, &Path)> = Jobs.iter().map(|J| (J.src.as_path(), J.dst.as_path())).collect();
	let Undo: Vec<(PathBuf, PathBuf)> = p
		.undo
		.into_iter()
		.filter(|(s, d)| {
			if JobPairs.contains(&(s.as_path(), d.as_path())) {
				DonePairs.contains(&(s.as_path(), d.as_path()))
			} else {
				!Cancelled || DoneIndices.iter().any(|&I| Jobs[I].dst.starts_with(d))
			}
		})
		.collect();
	let mut Copied = Already;
	Copied.extend(DoneIndices.into_iter().filter(|&I| Jobs[I].op == Op::Copy).map(|I| (Jobs[I].src.clone(), Jobs[I].dst.clone())));
	Outcome { undo: Undo, failed: Failed, failed_dirs: FailedDirs, whole: p.whole, copied: Copied, src_dirs: p.src_dirs, cancelled: Cancelled, blocked }

}

fn notify_folders<'a>(Parents: impl Iterator<Item = &'a Path>, DestDir: &Path) {

	let mut Seen: HashSet<&Path> = HashSet::new();
	for p in Parents {
		if p != DestDir && Seen.insert(p) {
			crate::shell::notify_updated(p);
		}
	}
	crate::shell::notify_updated(DestDir);

}

pub fn copy(Sources: &[PathBuf], DestDir: &Path, Tracker: &Tracker, Threads: usize) -> Outcome {

	let (Out, Jr) = execute(Transfer::Copy, Sources, DestDir, Tracker, Threads, false);
	if let Some(J) = Jr {
		J.close();
	}
	Out

}

fn own_names(Paths: &[PathBuf]) -> Vec<PathBuf> {
	Paths
		.iter()
		.zip(crate::wide::long_names(Paths))
		.map(|(s, Long)| match Long.file_name() {
			Some(Name) if s.file_name() != Some(Name) => s.with_file_name(Name),
			_ => s.clone(),
		})
		.collect()
}

pub fn transfer(Kind: Transfer, Sources: &[PathBuf], DestDir: &Path, Tracker: Arc<Tracker>) -> anyhow::Result<bool> {

	let Sources: &[PathBuf] = &own_names(Sources);
	{
		let mut names = Tracker.names.lock().unwrap();
		if !names.is_empty() {
			let (Keys, Values): (Vec<_>, Vec<_>) = names.drain().unzip();
			names.extend(own_names(&Keys).into_iter().zip(Values));
		}
	}
	crate::fileops::refuse_into_own_folder(Sources, DestDir)?;
	if !DestDir.exists() && local_fs(DestDir) {
		let _ = std::fs::create_dir_all(DestDir);
	}
	let SameDir = Sources.iter().all(|s| s.parent() == Some(DestDir));
	if SameDir || !local_fs(DestDir) || !Sources.iter().all(|s| local_fs(s)) {
		return crate::fileops::transfer_tracked(Kind, Sources, DestDir, Tracker);
	}
	let (Here, There): (Vec<PathBuf>, Vec<PathBuf>) = Sources.iter().cloned().partition(|s| Kind == Transfer::Move && same_volume(s, DestDir));
	let mut IsOk = true;
	if !Here.is_empty() {
		let (Out, Jr) = execute(Transfer::Move, &Here, DestDir, &Tracker, 1, true);
		let R = finish(Transfer::Move, &Here, DestDir, &Tracker, Out);
		if let Some(J) = Jr {
			J.close();
		}
		IsOk &= R?;
	}
	if !There.is_empty() && !Tracker.cancel.load(Ordering::Relaxed) {
		let Threads = threads_for(&There, DestDir);
		let (Out, Jr) = execute(Kind, &There, DestDir, &Tracker, Threads, false);
		let R = finish(Kind, &There, DestDir, &Tracker, Out);
		if let Some(J) = Jr {
			J.close();
		}
		IsOk &= R?;
	}
	notify_folders(Sources.iter().filter_map(|s| s.parent()), DestDir);
	Ok(IsOk && !Tracker.cancel.load(Ordering::Relaxed))

}

fn finish(Kind: Transfer, Sources: &[PathBuf], DestDir: &Path, Tracker: &Arc<Tracker>, Out: Outcome) -> anyhow::Result<bool> {

	if !Out.cancelled && (Out.blocked || ((!Out.failed.is_empty() || !Out.failed_dirs.is_empty() || !Out.whole.is_empty()) && crate::protected::refuses(DestDir))) {
		Tracker.results.lock().unwrap().extend(Out.undo.iter().filter(|(_, To)| To.exists()).cloned());
		return Err(crate::protected::Blocked.into());
	}
	Tracker.results.lock().unwrap().extend(Out.undo.iter().cloned());
	if Out.cancelled || Tracker.cancel.load(Ordering::Relaxed) {
		return Ok(false);
	}
	Tracker.bytes.set(0, 0);
	let mut IsOk = true;
	let mut Left = 0usize;
	if !Out.whole.is_empty() {
		IsOk &= absorb_no_shell(crate::fileops::transfer_tracked(Kind, &Out.whole, DestDir, Tracker.clone()), Out.whole.len(), &mut Left)?;
	}
	let mut DirsByParent: Vec<(PathBuf, Vec<&DirFallback>)> = Vec::new();
	for f in &Out.failed_dirs {
		match DirsByParent.iter_mut().find(|(p, _)| p == &f.parent) {
			Some((_, V)) => V.push(f),
			None => DirsByParent.push((f.parent.clone(), vec![f])),
		}
	}
	let mut Files = Out.failed.clone();
	for (Parent, Group) in DirsByParent {
		let T = leftover_tracker(Tracker);
		let mut Srcs = Vec::with_capacity(Group.len());
		for f in &Group {
			Srcs.push(f.src.clone());
			leftover_name(&T, &f.src, &f.dst);
		}
		Files.retain(|(f, To)| {
			let Beside = To.parent() == Some(Parent.as_path());
			if Beside {
				Srcs.push(f.clone());
				leftover_name(&T, f, To);
			}
			!Beside
		});
		IsOk &= absorb_no_shell(crate::fileops::transfer_tracked(Kind, &Srcs, &Parent, T.clone()), Srcs.len(), &mut Left)?;
		if !Out.undo.iter().any(|(_, Made)| crate::fileops::name_inside(&Parent, Made)) {
			Tracker.results.lock().unwrap().append(&mut T.results.lock().unwrap());
		}
	}
	let mut ByDir: Vec<(PathBuf, Vec<(PathBuf, PathBuf)>)> = Vec::new();
	for (f, To) in &Files {
		let Some(d) = To.parent() else { continue };
		match ByDir.iter_mut().find(|(X, _)| X == d) {
			Some((_, V)) => V.push((f.clone(), To.clone())),
			None => ByDir.push((d.to_path_buf(), vec![(f.clone(), To.clone())])),
		}
	}
	for (d, Files) in ByDir {
		let T = leftover_tracker(Tracker);
		for (f, To) in &Files {
			leftover_name(&T, f, To);
		}
		let Fs: Vec<PathBuf> = Files.into_iter().map(|(f, _)| f).collect();
		IsOk &= absorb_no_shell(crate::fileops::transfer_tracked(Kind, &Fs, &d, T), Fs.len(), &mut Left)?;
	}
	let Mode = match (Tracker.verify_mode(), Kind) {
		(Verify::Off, Transfer::Move) => Verify::Quick,
		(M, _) => M,
	};
	let Bad = check(&Out.copied, Mode, Tracker);
	if Tracker.cancel.load(Ordering::Relaxed) {
		return Ok(false);
	}
	if Kind == Transfer::Move {
		let BadSet: HashSet<&PathBuf> = Bad.iter().collect();
		let Files: Vec<PathBuf> = Out.copied.iter().filter(|(s, _)| !BadSet.contains(s)).map(|(s, _)| s.clone()).collect();
		let mut Dirs: Vec<PathBuf> = Out.src_dirs.clone();
		for (s, _) in &Out.undo {
			if s.is_dir() && Sources.iter().any(|T| s.starts_with(T)) {
				walk_dirs(s, &mut Dirs);
			}
		}
		Dirs.retain(|d| !Out.failed_dirs.iter().any(|f| d.starts_with(&f.src)));
		Dirs.sort_by_key(|d| d.components().count());
		Dirs.dedup();
		if !crate::fastdelete::remove_verified(&Files, &Dirs) {
			log::info!("fastcopy: some sources stay (skipped, failed or changed meanwhile)");
		}
	}
	if !Bad.is_empty() {
		let names: Vec<String> = Bad.iter().take(5).filter_map(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).collect();
		anyhow::bail!("{}: {} ({})", NOT_VERIFIED, Bad.len(), names.join(", "));
	}
	if Left > 0 {
		let Op = if Kind == Transfer::Copy { crate::engine_guard::Op::Copy } else { crate::engine_guard::Op::Move };
		return Err(crate::engine_guard::PartlyDone { op: Op, left: Some(Left) }.into());
	}
	Ok(IsOk)

}

fn leftover_tracker(Main: &Arc<Tracker>) -> Arc<Tracker> {

	let To = Main.clone();
	let mut T = Tracker::new(Box::new(move |Total, Done, Name| (To.on_progress)(Total, Done, Name)), Main.cancel.clone());
	T.paused = Main.paused.clone();
	*T.names.get_mut().unwrap() = Main.names.lock().unwrap().clone();
	Arc::new(T)

}

fn leftover_name(T: &Tracker, Src: &Path, Dst: &Path) {

	let mut names = T.names.lock().unwrap();
	match (Dst.file_name(), Src.file_name()) {
		(Some(New), Some(Own)) if New != Own => {
			names.insert(Src.to_path_buf(), New.to_os_string());
		}
		_ => {
			names.remove(Src);
		}
	}

}

fn absorb_no_shell(R: anyhow::Result<bool>, Items: usize, Left: &mut usize) -> anyhow::Result<bool> {
	match R {
		Err(e) if e.downcast_ref::<crate::engine_guard::NoShellEngine>().is_some() => {
			*Left += Items;
			Ok(false)
		}
		Other => Other,
	}
}

static JOURNAL_DIR: OnceLock<PathBuf> = OnceLock::new();
const JOURNAL_SYNC: Duration = Duration::from_millis(250);

pub fn set_journal_dir(Dir: PathBuf) {

	let _ = std::fs::create_dir_all(&Dir);
	let _ = JOURNAL_DIR.set(Dir);

}

struct Jr {
	w: Mutex<(crate::journal::Writer, Instant)>,
	path: PathBuf,
}

impl Jr {
	fn done(&self, Index: usize) {

		let mut G = self.w.lock().unwrap();
		let _ = G.0.record(&["F", &Index.to_string()]);
		if G.1.elapsed() >= JOURNAL_SYNC {
			let _ = G.0.sync();
			G.1 = Instant::now();
		}

	}
	fn sync(&self) {
		let _ = self.w.lock().unwrap().0.sync();
	}
	fn close(self) {

		let Jr { w, path } = self;
		drop(w);
		let _ = std::fs::remove_file(&path);

	}
}

fn ps(p: &Path) -> String {
	p.to_string_lossy().into_owned()
}

fn journal_start(Kind: Transfer, Rename: bool, Verify: Verify, Sources: &[PathBuf], Dest: &Path, p: &Plan) -> Option<Jr> {

	let Dir = JOURNAL_DIR.get()?;
	static N: AtomicUsize = AtomicUsize::new(0);
	let Stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
	let path = Dir.join(format!("{}-{Stamp}-{}.jrn", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
	let mut w = crate::journal::Writer::create(&path).map_err(|e| log::warn!("journal: {}: {e}", path.display())).ok()?;
	let b = |X: bool| if X { "1" } else { "0" };
	let Written = (|| -> std::io::Result<()> {
		let mut Head = vec!["B".to_string(), (if Kind == Transfer::Move { "m" } else { "c" }).into(), b(Rename).into(), (Verify as u8).to_string(), ps(Dest)];
		Head.extend(Sources.iter().map(|X| ps(X)));
		w.record(&Head.iter().map(String::as_str).collect::<Vec<_>>())?;
		for d in &p.dirs {
			w.record(&["D", &ps(d)])?;
		}
		for (a, c) in &p.new_dirs {
			w.record(&["N", &ps(a), &ps(c)])?;
		}
		for d in &p.src_dirs {
			w.record(&["S", &ps(d)])?;
		}
		for X in &p.whole {
			w.record(&["W", &ps(X)])?;
		}
		for f in &p.apart {
			w.record(&["A", &ps(&f.src), &ps(&f.dst)])?;
		}
		for J in &p.jobs {
			w.record(&["J", if J.op == Op::Copy { "c" } else { "r" }, b(J.replace), &J.size.to_string(), &ps(&J.src), &ps(&J.dst)])?;
		}
		w.record(&["P"])?;
		w.sync()
	})();
	if let Err(e) = Written {
		log::warn!("journal: {}: {e}", path.display());
		drop(w);
		let _ = std::fs::remove_file(&path);
		return None;
	}
	Some(Jr { w: Mutex::new((w, Instant::now())), path })

}

#[derive(Clone, Debug)]
pub struct Interrupted {
	pub journal: PathBuf,
	pub kind: Transfer,
	pub verify: Verify,
	pub sources: Vec<PathBuf>,
	pub dest: PathBuf,
	pub files: usize,
	pub done: usize,
}

struct Loaded {
	info: Interrupted,
	rename: bool,
	records: Vec<Vec<String>>,
}

fn load(path: &Path) -> Option<Loaded> {

	let Records = crate::journal::read(path).ok()?;
	let Head = Records.first().filter(|R| R.len() >= 5 && R[0] == "B")?;
	if !Records.iter().any(|R| R[0] == "P") {
		return None;
	}
	let Kind = if Head[1] == "m" { Transfer::Move } else { Transfer::Copy };
	let Verify = match Head[3].as_str() {
		"1" => Verify::Quick,
		"2" => Verify::Full,
		_ => Verify::Off,
	};
	let Files = Records.iter().filter(|R| R[0] == "J").count();
	let Done = Records.iter().filter(|R| R[0] == "F").filter_map(|R| R.get(1)?.parse::<usize>().ok()).collect::<HashSet<_>>().len();
	Some(Loaded {
		rename: Head[2] == "1",
		info: Interrupted { journal: path.to_path_buf(), kind: Kind, verify: Verify, sources: Head[5..].iter().map(PathBuf::from).collect(), dest: PathBuf::from(&Head[4]), files: Files, done: Done },
		records: Records,
	})

}

pub fn interrupted() -> Vec<Interrupted> {

	let Some(Dir) = JOURNAL_DIR.get() else { return Vec::new() };
	let Ok(Rd) = std::fs::read_dir(Dir) else { return Vec::new() };
	let mut Out = Vec::new();
	for e in Rd.flatten() {
		let path = e.path();
		if path.extension().and_then(|X| X.to_str()) != Some("jrn") || crate::journal::in_use(&path) {
			continue;
		}
		match load(&path) {
			Some(L) => Out.push(L.info),
			None => {
				let _ = std::fs::remove_file(&path);
			}
		}
	}
	Out.sort_by(|a, b| a.journal.cmp(&b.journal));
	Out

}

pub fn discard(Journal: &Path) {
	let _ = std::fs::remove_file(Journal);
}

pub fn resume(Journal: &Path, Tracker: Arc<Tracker>) -> anyhow::Result<bool> {

	let Some(L) = load(Journal) else {
		discard(Journal);
		return Ok(true);
	};
	let Tag = Journal.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
	let mut p = Plan::default();
	let mut Finished: HashSet<usize> = HashSet::new();
	let mut Jobs: Vec<Job> = Vec::new();
	for R in &L.records {
		match (R[0].as_str(), R.len()) {
			("D", 2) => p.dirs.push(PathBuf::from(&R[1])),
			("N", 3) => p.new_dirs.push((PathBuf::from(&R[1]), PathBuf::from(&R[2]))),
			("S", 2) => p.src_dirs.push(PathBuf::from(&R[1])),
			("W", 2) => p.whole.push(PathBuf::from(&R[1])),
			("A", 3) => {
				let Dst = PathBuf::from(&R[2]);
				p.apart.push(DirFallback { src: PathBuf::from(&R[1]), parent: Dst.parent().unwrap_or(Path::new("")).to_path_buf(), dst: Dst });
			}
			("J", 6) => Jobs.push(Job {
				op: if R[1] == "r" { Op::Rename } else { Op::Copy },
				replace: R[2] == "1",
				size: R[3].parse().unwrap_or(0),
				src: PathBuf::from(&R[4]),
				dst: PathBuf::from(&R[5]),
				resume: false,
			}),
			("F", 2) => {
				if let Ok(I) = R[1].parse() {
					Finished.insert(I);
				}
			}
			_ => {}
		}
	}
	let mut Already = Vec::new();
	let mut Index = Vec::new();
	for (I, mut J) in Jobs.into_iter().enumerate() {
		let SrcThere = std::fs::symlink_metadata(&J.src).is_ok();
		let DstThere = std::fs::symlink_metadata(&J.dst).is_ok();
		match J.op {
			Op::Rename => {
				if !SrcThere {
					continue;
				}
			}
			Op::Copy => {
				let Tmp = part_name(&J.dst, &Tag);
				if !SrcThere {
					let _ = std::fs::remove_file(&Tmp);
					continue;
				}
				if DstThere && Finished.contains(&I) {
					let _ = std::fs::remove_file(&Tmp);
					Already.push((J.src.clone(), J.dst.clone()));
					continue;
				}
				if copies_restartably(true, J.size, &J.src, &J.dst) && (if J.replace { std::fs::symlink_metadata(&Tmp).is_ok() } else { DstThere }) {
					J.resume = true;
				} else {
					let _ = std::fs::remove_file(&Tmp);
					J.replace = J.replace || DstThere;
				}
			}
		}
		Index.push(I);
		p.jobs.push(J);
	}
	if !L.rename && L.info.kind == Transfer::Move {
		for s in &L.info.sources {
			if s.is_dir() && !p.whole.contains(s) {
				walk_dirs(s, &mut p.src_dirs);
			}
		}
	}
	let w = crate::journal::rewrite(Journal, &L.records)?;
	let Jr = Jr { w: Mutex::new((w, Instant::now())), path: Journal.to_path_buf() };
	Tracker.set_verify(L.info.verify);
	let Threads = if L.rename { 4 } else { threads_for(&L.info.sources, &L.info.dest) };
	let Out = run_jobs(p, &Tracker, Threads, Some((&Jr, Index)), Already);
	let Kind = if L.rename { Transfer::Move } else { L.info.kind };
	let R = finish(Kind, &L.info.sources, &L.info.dest, &Tracker, Out);
	Jr.close();
	notify_folders(L.info.sources.iter().filter_map(|s| s.parent()), &L.info.dest);
	R

}

pub const NOT_VERIFIED: &str = "Doğrulanamayan dosyalar";
pub const VERIFYING: &str = "Doğrulanıyor…";

fn walk_dirs(Dir: &Path, Out: &mut Vec<PathBuf>) {

	let mut Stack = vec![Dir.to_path_buf()];
	while let Some(d) = Stack.pop() {
		if let Ok(Rd) = std::fs::read_dir(&d) {
			for e in Rd.flatten() {
				if e.file_type().is_ok_and(|T| T.is_dir()) {
					Stack.push(e.path());
				}
			}
		}
		Out.push(d);
	}

}

fn check(Pairs: &[(PathBuf, PathBuf)], Mode: Verify, Tracker: &Tracker) -> Vec<PathBuf> {

	if Mode == Verify::Off || Pairs.is_empty() {
		return Vec::new();
	}
	if Mode == Verify::Full {
		(Tracker.on_progress)(1000, 0, Some(VERIFYING.to_string()));
	}
	let Next = AtomicUsize::new(0);
	let Bad = Mutex::new(Vec::new());
	let Threads = Pairs.first().map_or(2, |(a, b)| threads_for(std::slice::from_ref(a), b)).min(8);
	std::thread::scope(|s| {
		for _ in 0..Threads {
			s.spawn(|| {
				loop {
					if Tracker.cancel.load(Ordering::Relaxed) {
						return;
					}
					let I = Next.fetch_add(1, Ordering::Relaxed);
					let Some((a, b)) = Pairs.get(I) else { return };
					let Same = match Mode {
						Verify::Quick => same_meta(a, b),
						_ => same_meta(a, b) && same_bytes(a, b).unwrap_or(false),
					};
					if !Same {
						log::warn!("fastcopy: {} does not match {}", b.display(), a.display());
						Bad.lock().unwrap().push(a.clone());
					}
					if Mode == Verify::Full && I % 16 == 0 {
						(Tracker.on_progress)(1000, (I * 1000 / Pairs.len()) as u32, None);
					}
				}
			});
		}
	});
	Bad.into_inner().unwrap()

}

fn same_meta(a: &Path, b: &Path) -> bool {

	let (Ok(Ma), Ok(Mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else { return false };
	if Ma.len() != Mb.len() {
		return false;
	}
	match (Ma.modified(), Mb.modified()) {
		(Ok(X), Ok(Y)) => X.duration_since(Y).or_else(|_| Y.duration_since(X)).is_ok_and(|d| d <= Duration::from_secs(2)),
		_ => false,
	}

}

fn same_readers(Fa: &mut impl std::io::Read, Fb: &mut impl std::io::Read, Ba: &mut [u8], Bb: &mut [u8]) -> std::io::Result<bool> {
	loop {
		let n = Fb.read(Bb)?;
		if n == 0 {
			return Ok(Fa.read(&mut Ba[..1])? == 0);
		}
		let mut M = 0;
		while M < n {
			let K = Fa.read(&mut Ba[M..n])?;
			if K == 0 {
				return Ok(false);
			}
			M += K;
		}
		if Ba[..n] != Bb[..n] {
			return Ok(false);
		}
	}
}

fn same_bytes(a: &Path, b: &Path) -> std::io::Result<bool> {

	use std::os::windows::fs::OpenOptionsExt;
	const CHUNK: usize = 1 << 20;

	struct Aligned(*mut u8, std::alloc::Layout);
	impl Drop for Aligned {
		fn drop(&mut self) {
			unsafe { std::alloc::dealloc(self.0, self.1) }
		}
	}
	let mut Fa = std::fs::OpenOptions::new().read(true).custom_flags(0x0800_0000u32).open(a)?;
	let mut Fb = std::fs::OpenOptions::new().read(true).custom_flags(0x2000_0000u32).open(b)?;
	let Layout = std::alloc::Layout::from_size_align(CHUNK, 4096).expect("layout");
	let Buf = Aligned(unsafe { std::alloc::alloc(Layout) }, Layout);
	if Buf.0.is_null() {
		return Ok(false);
	}
	let Bb = unsafe { std::slice::from_raw_parts_mut(Buf.0, CHUNK) };
	let mut Ba = vec![0u8; CHUNK];
	same_readers(&mut Fa, &mut Fb, &mut Ba, Bb)

}

fn inside(Inner: &Path, Outer: &Path) -> bool {

	let Norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
	let (I, O) = (Norm(Inner), Norm(Outer));
	I == O || I.strip_prefix(&O).is_some_and(|Rest| Rest.starts_with('\\'))

}

fn same_volume(a: &Path, b: &Path) -> bool {

	use std::path::Component;
	let Root = |p: &Path| match p.components().next() {
		Some(Component::Prefix(X)) => Some(X.as_os_str().to_string_lossy().to_lowercase()),
		_ => None,
	};
	Root(a).is_some() && Root(a) == Root(b)

}

static DISK_OVERRIDES: std::sync::RwLock<Vec<(String, crate::drives::DiskKind)>> = std::sync::RwLock::new(Vec::new());

pub fn set_disk_overrides(List: Vec<(String, crate::drives::DiskKind)>) {
	*DISK_OVERRIDES.write().unwrap_or_else(|e| e.into_inner()) = List;
}

pub fn kind_for(p: &Path) -> crate::drives::DiskKind {

	let Key = volume_key(p);
	let Chosen = DISK_OVERRIDES.read().unwrap_or_else(|e| e.into_inner()).iter().find(|(K, _)| K.eq_ignore_ascii_case(&Key)).map(|(_, Kind)| *Kind);
	Chosen.unwrap_or_else(|| crate::drives::disk_kind(p))

}

pub fn threads_for_kind(Kind: crate::drives::DiskKind, Cores: usize) -> usize {

	use crate::drives::DiskKind::*;
	match Kind {
		Hdd | UsbStick => 1,
		Network | Unknown => 2,
		SataSsd => Cores.clamp(4, 8),
		NvmeSsd | DramlessSsd => Cores.clamp(4, 16),
	}

}

fn threads_for(Sources: &[PathBuf], Dest: &Path) -> usize {

	let Cores = std::thread::available_parallelism().map_or(4, |n| n.get());
	let Paths = Sources.iter().map(PathBuf::as_path).chain(std::iter::once(Dest));
	let mut Most = Cores.clamp(4, 16);
	let mut Seen = std::collections::HashSet::new();
	for p in Paths {
		if !Seen.insert(volume_key(p)) {
			continue;
		}
		Most = Most.min(threads_for_kind(kind_for(p), Cores));
	}
	Most

}

fn volume_key(p: &Path) -> String {

	let s = p.to_string_lossy();
	let s = s.strip_prefix(r"\\?\UNC\").map(|R| format!(r"\\{R}")).unwrap_or_else(|| s.strip_prefix(r"\\?\").unwrap_or(&s).to_string());
	if s.len() >= 2 && s.as_bytes()[1] == b':' {
		return s[..2].to_ascii_uppercase();
	}
	if let Some(Rest) = s.strip_prefix(r"\\") {
		let mut Parts = Rest.split('\\');
		return format!(r"\\{}\{}", Parts.next().unwrap_or(""), Parts.next().unwrap_or("")).to_lowercase();
	}
	s

}

fn local_fs(p: &Path) -> bool {

	let s = p.to_string_lossy();
	(s.len() >= 3 && s.as_bytes()[1] == b':') || s.starts_with(r"\\") && !s.starts_with(r"\\?\")

}

#[cfg(test)]
mod leftover_tests {
	use super::*;

	#[test]
	fn the_shells_leftovers_report_on_the_operations_card_and_obey_its_pause() {

		let Seen = Arc::new(std::sync::Mutex::new(Vec::new()));
		let s = Seen.clone();
		let Main = Arc::new(Tracker::new(Box::new(move |T, d, n| s.lock().unwrap().push((T, d, n))), Arc::new(std::sync::atomic::AtomicBool::new(false))));
		let T = leftover_tracker(&Main);
		(T.on_progress)(10, 4, Some("big.iso".into()));
		assert_eq!(*Seen.lock().unwrap(), vec![(10, 4, Some("big.iso".to_string()))]);
		Main.paused.store(true, Ordering::Relaxed);
		assert!(T.paused.load(Ordering::Relaxed), "the card's Pause holds the shell's part");
		Main.cancel.store(true, Ordering::Relaxed);
		assert!(T.cancel.load(Ordering::Relaxed));
		T.results.lock().unwrap().push(("a".into(), "b".into()));
		assert!(Main.results.lock().unwrap().is_empty(), "its results stay its own");

	}
}

#[cfg(test)]
mod tests {

	#[test]
	fn only_big_journaled_copies_between_local_paths_are_restartable() {

		use std::path::Path;
		let Big = super::RESTARTABLE_MIN;
		let Local = std::env::temp_dir().join("big.bin");
		assert!(super::copies_restartably(true, Big, &Local, &Local));
		assert!(!super::copies_restartably(true, Big - 1, &Local, &Local), "under 2 GB: plain");
		assert!(!super::copies_restartably(false, Big, &Local, &Local), "no journal: plain");
		for network in [Path::new(r"\\server\share\big.bin"), Path::new(r"\\?\UNC\server\share\big.bin")] {
			assert!(!super::copies_restartably(true, Big, network, &Local));
			assert!(!super::copies_restartably(true, Big, &Local, network));
		}

	}

	#[test]
	fn a_file_being_copied_cannot_be_deleted() {

		let Dir = std::env::temp_dir().join(format!("fw-hold-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&Dir);
		std::fs::create_dir_all(&Dir).unwrap();
		let Src = Dir.join("a.bin");
		std::fs::write(&Src, vec![7u8; 4096]).unwrap();
		let Held = hold_source(&Src).expect("held");
		assert_eq!(std::fs::remove_file(&Src).unwrap_err().raw_os_error(), Some(32), "in use");
		assert!(std::fs::rename(&Src, Dir.join("b.bin")).is_err());
		assert_eq!(std::fs::read(&Src).unwrap().len(), 4096);
		let (s, d) = (long_path(&Src), long_path(&Dir.join("c.bin")));
		unsafe { CopyFile2(PCWSTR(s.as_ptr()), PCWSTR(d.as_ptr()), None) }.unwrap();
		drop(Held);
		std::fs::remove_file(&Src).unwrap();
		let _ = std::fs::remove_dir_all(&Dir);

	}
	#[test]
	fn each_kind_of_disk_gets_its_number_of_files_at_once() {

		use crate::drives::DiskKind::*;
		assert_eq!(super::threads_for_kind(Hdd, 32), 1);
		assert_eq!(super::threads_for_kind(UsbStick, 32), 1);
		assert_eq!(super::threads_for_kind(Network, 32), 2);
		assert_eq!(super::threads_for_kind(SataSsd, 32), 8);
		assert_eq!(super::threads_for_kind(NvmeSsd, 32), 16);
		assert_eq!(super::threads_for_kind(DramlessSsd, 2), 4);
		super::set_disk_overrides(vec![("Q:".into(), Hdd)]);
		assert_eq!(super::kind_for(std::path::Path::new(r"q:\x\y")), Hdd);
		super::set_disk_overrides(Vec::new());

	}

	#[test]
	fn volume_keys_group_by_drive_and_share() {

		use super::volume_key;
		use std::path::Path;
		assert_eq!(volume_key(Path::new(r"c:\a\b.txt")), "C:");
		assert_eq!(volume_key(Path::new(r"\\?\C:\uzun\yol")), "C:");
		assert_eq!(volume_key(Path::new(r"\\NAS\Paylaşım\x")), r"\\nas\paylaşım");
		assert_eq!(volume_key(Path::new(r"\\?\UNC\nas\paylaşım\y")), r"\\nas\paylaşım");

	}

	use super::*;

	#[test]
	fn wsl_paths_and_their_download_mark_files() {

		assert!(on_wsl(Path::new(r"\\wsl.localhost\Ubuntu\home\me\a.jpg")));
		assert!(on_wsl(Path::new(r"\\WSL$\Ubuntu\tmp")));
		assert!(on_wsl(Path::new(r"\\?\UNC\wsl.localhost\Debian\x")));
		assert!(!on_wsl(Path::new(r"C:\wsl.localhost\x")));
		assert!(!on_wsl(Path::new(r"\\nas\wsl.localhost")));
		let [a, b] = wsl_zone_files(Path::new(r"\\wsl.localhost\Ubuntu\a.jpg"));
		assert_eq!(a, Path::new(r"\\wsl.localhost\Ubuntu\a.jpg:Zone.Identifier"));
		assert_eq!(b.to_string_lossy(), "\\\\wsl.localhost\\Ubuntu\\a.jpg\u{F03A}Zone.Identifier");

	}

	#[test]
	fn same_file_through_another_path() {

		let Dir = std::env::temp_dir().join(format!("fw-samefile-{}", std::process::id()));
		std::fs::create_dir_all(Dir.join("sub")).unwrap();
		let (a, b) = (Dir.join("a.txt"), Dir.join("b.txt"));
		std::fs::write(&a, "x").unwrap();
		std::fs::write(&b, "x").unwrap();
		assert!(same_file(&a, &Dir.join("sub").join("..").join("A.TXT")));
		assert!(same_file(&Dir, &Dir.join("sub").join("..")));
		assert!(!same_file(&a, &b));
		assert!(!same_file(&a, &Dir.join("missing")));
		let _ = std::fs::remove_dir_all(&Dir);

	}

	#[test]
	fn a_merge_knows_a_hard_link_of_the_source() {

		let base = base("merge-listed");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		std::fs::create_dir_all(Src.join("alt")).unwrap();
		std::fs::create_dir_all(Dst.join("kaynak/alt")).unwrap();
		for n in ["bağlı.txt", "farklı.txt", "Harf.txt", "yeni.txt", "alt/iç.txt", "alt/başka.txt"] {
			std::fs::write(Src.join(n), n).unwrap();
		}
		for n in ["bağlı.txt", "alt/iç.txt"] {
			std::fs::hard_link(Src.join(n), Dst.join("kaynak").join(n)).unwrap();
		}
		std::fs::write(Dst.join("kaynak/farklı.txt"), b"eski").unwrap();
		std::fs::write(Dst.join("kaynak/harf.txt"), b"eski").unwrap();
		std::fs::write(Dst.join("kaynak/alt/başka.txt"), b"eski").unwrap();
		for I in 0..130 {
			std::fs::write(Dst.join(format!("kaynak/alt/eski {I}.txt")), b"eski").unwrap();
		}
		let p = plan(&[Src.clone()], &Dst, false, &Names::new());
		let mut Asked: Vec<PathBuf> = p.conflicts.iter().map(|c| c.0.dst.clone()).collect();
		let mut Want: Vec<PathBuf> = ["farklı.txt", "Harf.txt", "alt/başka.txt"].iter().map(|n| Dst.join("kaynak").join(n)).collect();
		Asked.sort();
		Want.sort();
		assert_eq!(Asked, Want);
		assert_eq!(p.jobs.iter().map(|j| j.dst.clone()).collect::<Vec<_>>(), vec![Dst.join("kaynak/yeni.txt")]);
		let Ids = |d: &Path| listed_ids(d).and_then(|(_, Ids)| Ids);
		if let (Some(a), Some(b)) = (Ids(&Src), Ids(&Dst.join("kaynak"))) {
			let n = |s: &str| OsString::from(s);
			assert_eq!(a.get(&n("bağlı.txt")), b.get(&n("bağlı.txt")));
			assert_ne!(a.get(&n("farklı.txt")), b.get(&n("farklı.txt")));
		}
		let _ = std::fs::remove_dir_all(&base);

	}
	use std::sync::atomic::AtomicBool;

	fn tracker() -> Tracker {
		Tracker::new(Box::new(|_, _, _| {}), Arc::new(AtomicBool::new(false)))
	}

	#[test]
	fn resume_after_a_crash() {

		let b = base("resume");
		let Src = b.join("kaynak");
		tree(&Src);
		let Dst = b.join("hedef");
		std::fs::create_dir_all(Dst.join("kaynak")).unwrap();
		std::fs::write(Dst.join("kaynak/kök.txt"), b"eski").unwrap();
		set_journal_dir(std::env::temp_dir().join("fw-journals-test"));
		let T = answering(Resolve::Replace);
		let mut p = plan(std::slice::from_ref(&Src), &Dst, false, &Names::new());
		let List: Vec<Conflict> = p.conflicts.iter().map(|c| c.0.clone()).collect();
		p.resolve(&vec![Resolve::Replace; List.len()]);
		p.jobs = order(std::mem::take(&mut p.jobs));
		let Jr = journal_start(Transfer::Copy, false, Verify::Full, std::slice::from_ref(&Src), &Dst, &p).expect("journal");
		for d in &p.dirs {
			let _ = std::fs::create_dir(d);
		}
		let Tag = Jr.path.file_stem().unwrap().to_string_lossy().into_owned();
		let Run = Run { tracker: &T, tag: Tag.clone(), restartable: true, total: 1, done: AtomicU64::new(0), cancel: AtomicI32::new(0), clock: Mutex::new((Instant::now(), 0)), last_report: Mutex::new(Instant::now()) };
		let n = p.jobs.len();
		for (I, J) in p.jobs.iter().enumerate().take(n / 3) {
			run_job(J, &Run).unwrap();
			if I % 4 != 0 {
				Jr.done(I);
			}
		}
		let Partial = p.jobs[n / 3].clone();
		std::fs::write(&Partial.dst, b"yarim").unwrap();
		let Rep = p.jobs.iter().find(|J| J.replace).expect("the replace job").dst.clone();
		let Name = Rep.file_name().unwrap().to_string_lossy().into_owned();
		std::fs::write(Rep.with_file_name(format!(".{Name}.{Tag}.rfpart")), b"yarim").unwrap();
		Jr.sync();
		let Journal = Jr.path.clone();
		drop(Jr);
		let Found = interrupted().into_iter().find(|I| I.journal == Journal).expect("the cut job is found");
		assert_eq!(Found.dest, Dst);
		assert!(Found.done > 0 && Found.done < Found.files);
		let mut T2 = tracker();
		T2.ask = Some(Box::new(|_| panic!("resume must not ask")));
		assert!(resume(&Journal, Arc::new(T2)).unwrap());
		same(&Src, &Dst.join("kaynak"));
		assert!(!Journal.exists(), "the journal is removed once the job is done");
		let Leftovers = std::fs::read_dir(Dst.join("kaynak")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".rfpart")).count();
		assert_eq!(Leftovers, 0);
		let _ = std::fs::remove_dir_all(&b);

	}

	fn answering(R: Resolve) -> Tracker {

		let mut T = tracker();
		T.ask = Some(Box::new(move |c| Some(vec![R.clone(); c.len()])));
		T

	}

	#[test]
	fn copy_as_keeps_the_one_there_and_names_the_arriving_one() {

		let b = base("copyas");
		let (Src, Dst) = (b.join("src"), b.join("dst"));
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Src.join("a.txt"), b"yeni").unwrap();
		std::fs::write(Dst.join("a.txt"), b"eski").unwrap();
		std::fs::write(Dst.join("taken.txt"), b"var").unwrap();
		let One = || vec![Src.join("a.txt")];
		transfer(Transfer::Copy, &One(), &Dst, Arc::new(answering(Resolve::As("b.txt".into())))).unwrap();
		assert_eq!(std::fs::read(Dst.join("b.txt")).unwrap(), b"yeni");
		assert_eq!(std::fs::read(Dst.join("a.txt")).unwrap(), b"eski", "the one there is kept");
		transfer(Transfer::Copy, &One(), &Dst, Arc::new(answering(Resolve::As("taken.txt".into())))).unwrap();
		assert_eq!(std::fs::read(Dst.join("taken.txt")).unwrap(), b"var");
		assert_eq!(std::fs::read(Dst.join("taken (2).txt")).unwrap(), b"yeni");
		transfer(Transfer::Copy, &One(), &Dst, Arc::new(answering(Resolve::As(r"..\out.txt".into())))).unwrap();
		assert!(!b.join("out.txt").exists());
		assert_eq!(std::fs::read(Dst.join("a (2).txt")).unwrap(), b"yeni");
		let _ = std::fs::remove_dir_all(&b);

	}

	fn base(Name: &str) -> PathBuf {

		let b = std::env::temp_dir().join(format!("fw-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&b);
		std::fs::create_dir_all(&b).unwrap();
		crate::wide::long_names(&[b]).remove(0)

	}

	fn tree(Root: &Path) {

		let _ = std::fs::remove_dir_all(Root);
		std::fs::create_dir_all(Root.join("a/b/c")).unwrap();
		std::fs::create_dir_all(Root.join("boş klasör")).unwrap();
		std::fs::write(Root.join("kök.txt"), b"merhaba").unwrap();
		std::fs::write(Root.join("a/boş.dat"), b"").unwrap();
		let Big: Vec<u8> = (0..3_000_000u32).map(|I| (I * 31 % 251) as u8).collect();
		std::fs::write(Root.join("a/b/büyük.bin"), &Big).unwrap();
		for I in 0..300 {
			std::fs::write(Root.join(format!("a/b/c/f{I}.txt")), format!("dosya {I}").repeat(I + 1)).unwrap();
		}

	}

	fn same(a: &Path, b: &Path) {

		let Ma = std::fs::metadata(a).unwrap();
		let Mb = std::fs::metadata(b).unwrap();
		assert_eq!(Ma.is_dir(), Mb.is_dir(), "{}", b.display());
		if Ma.is_dir() {
			let mut Na: Vec<_> = std::fs::read_dir(a).unwrap().map(|e| e.unwrap().file_name()).collect();
			let mut Nb: Vec<_> = std::fs::read_dir(b).unwrap().map(|e| e.unwrap().file_name()).collect();
			Na.sort();
			Nb.sort();
			assert_eq!(Na, Nb, "{}", b.display());
			for n in Na {
				same(&a.join(&n), &b.join(&n));
			}
		} else {
			assert_eq!(std::fs::read(a).unwrap(), std::fs::read(b).unwrap(), "{}", b.display());
			assert_eq!(Ma.modified().unwrap(), Mb.modified().unwrap(), "{}", b.display());
		}

	}

	fn same_bytes_tree(a: &Path, b: &Path) {

		let mut Stack = vec![(a.to_path_buf(), b.to_path_buf())];
		while let Some((X, Y)) = Stack.pop() {
			for e in std::fs::read_dir(&X).unwrap() {
				let e = e.unwrap();
				let (p, Q) = (e.path(), Y.join(e.file_name()));
				if p.is_dir() {
					Stack.push((p, Q));
				} else {
					assert_eq!(std::fs::read(&p).unwrap(), std::fs::read(&Q).unwrap(), "{}", Q.display());
				}
			}
		}

	}

	#[test]
	fn copies_a_tree_exactly() {

		let base = base("fastcopy");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		tree(&Src);
		std::fs::create_dir_all(&Dst).unwrap();
		let T = tracker();
		let Out = copy(&[Src.clone(), Src.join("kök.txt")], &Dst, &T, 8);
		assert!(Out.whole.is_empty() && Out.failed.is_empty());
		assert_eq!(Out.undo.len(), 2);
		same(&Src, &Dst.join("kaynak"));
		same(&Src.join("kök.txt"), &Dst.join("kök.txt"));
		let Out = copy(&[Src.clone()], &Dst, &T, 8);
		assert!(Out.whole.is_empty());
		assert!(Dst.join("kaynak/kök (2).txt").exists());
		assert!(Dst.join("kaynak/a/b/c/f7 (2).txt").exists());
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn the_tracker_ends_with_every_byte_counted() {

		let base = base("fastcopy-bytes");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Src.join("a.bin"), vec![7u8; 300_000]).unwrap();
		std::fs::write(Src.join("b.bin"), vec![9u8; 120_000]).unwrap();
		let T = tracker();
		assert_eq!(T.bytes.get(), (0, 0), "nothing is counted before a report");
		let Out = copy(&[Src.join("a.bin"), Src.join("b.bin")], &Dst, &T, 2);
		assert!(Out.whole.is_empty() && Out.failed.is_empty());
		assert_eq!(T.bytes.get(), (420_000, 420_000));
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn the_byte_count_is_cleared_when_the_copy_stage_is_over() {

		let base = base("fastcopy-bytes-end");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Src.join("a.bin"), vec![7u8; 200_000]).unwrap();
		let T = Arc::new(tracker());
		let IsOk = transfer(Transfer::Copy, &[Src.join("a.bin")], &Dst, T.clone()).unwrap();
		assert!(IsOk);
		assert!(Dst.join("a.bin").exists());
		assert_eq!(T.bytes.get(), (0, 0));
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn an_item_arrives_under_the_name_asked_for() {

		let b = base("names5266");
		let (Src, Dst) = (b.join("src"), b.join("dst"));
		std::fs::create_dir_all(Src.join("album (2)")).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Src.join("album (2)").join("in.txt"), b"in").unwrap();
		let Named = |mut T: Tracker, List: &[(&str, &str)]| {
			*T.names.get_mut().unwrap() = List.iter().map(|(From, To)| (Src.join(From), OsString::from(To))).collect();
			Arc::new(T)
		};
		for Kind in [Transfer::Copy, Transfer::Move] {
			std::fs::write(Src.join("photo (2).jpg"), b"mine").unwrap();
			std::fs::write(Src.join("other.jpg"), b"other").unwrap();
			let T = Named(tracker(), &[("photo (2).jpg", "photo.jpg"), ("album (2)", "album")]);
			let Items = [Src.join("photo (2).jpg"), Src.join("album (2)"), Src.join("other.jpg")];
			assert!(transfer(Kind, &Items, &Dst, T.clone()).unwrap());
			assert_eq!(std::fs::read(Dst.join("photo.jpg")).unwrap(), b"mine", "{Kind:?}");
			assert_eq!(std::fs::read(Dst.join("album").join("in.txt")).unwrap(), b"in", "{Kind:?}");
			assert!(Dst.join("other.jpg").exists() && !Dst.join("photo (2).jpg").exists(), "{Kind:?}");
			assert!(T.results.lock().unwrap().contains(&(Src.join("photo (2).jpg"), Dst.join("photo.jpg"))), "{Kind:?}");
			assert_eq!(Src.join("photo (2).jpg").exists(), Kind == Transfer::Copy);
			std::fs::remove_dir_all(&Dst).unwrap();
			std::fs::create_dir_all(&Dst).unwrap();
		}
		std::fs::write(Src.join("photo (2).jpg"), b"mine").unwrap();
		std::fs::write(Dst.join("photo.jpg"), b"new").unwrap();
		transfer(Transfer::Move, &[Src.join("photo (2).jpg")], &Dst, Named(answering(Resolve::Skip), &[("photo (2).jpg", "photo.jpg")])).unwrap();
		assert_eq!(std::fs::read(Dst.join("photo.jpg")).unwrap(), b"new");
		assert_eq!(std::fs::read(Src.join("photo (2).jpg")).unwrap(), b"mine");
		let _ = std::fs::remove_dir_all(&b);

	}

	#[test]
	fn conflicts_replace_skip_keep_both() {

		let base = base("conflicts");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		std::fs::create_dir_all(Src.join("alt")).unwrap();
		std::fs::create_dir_all(Dst.join("kaynak/alt")).unwrap();
		std::fs::write(Src.join("alt/aynı.txt"), b"yeni").unwrap();
		std::fs::write(Src.join("alt/yeni.txt"), b"sadece kaynakta").unwrap();
		std::fs::write(Dst.join("kaynak/alt/aynı.txt"), b"eski").unwrap();
		std::fs::write(Dst.join("kaynak/alt/sadece hedefte.txt"), "kalır".as_bytes()).unwrap();
		let Asked = Arc::new(Mutex::new(Vec::new()));
		let mut T = tracker();
		let A2 = Asked.clone();
		T.ask = Some(Box::new(move |c| {
			A2.lock().unwrap().extend(c.iter().map(|c| c.dst.clone()));
			Some(vec![Resolve::Skip; c.len()])
		}));
		transfer(Transfer::Copy, &[Src.clone()], &Dst, Arc::new(T)).unwrap();
		assert_eq!(*Asked.lock().unwrap(), vec![Dst.join("kaynak/alt/aynı.txt")], "only the clashing file is asked");
		assert_eq!(std::fs::read(Dst.join("kaynak/alt/aynı.txt")).unwrap(), b"eski");
		assert_eq!(std::fs::read(Dst.join("kaynak/alt/yeni.txt")).unwrap(), b"sadece kaynakta");
		assert!(Dst.join("kaynak/alt/sadece hedefte.txt").exists());
		transfer(Transfer::Copy, &[Src.clone()], &Dst, Arc::new(answering(Resolve::KeepBoth))).unwrap();
		assert_eq!(std::fs::read(Dst.join("kaynak/alt/aynı (2).txt")).unwrap(), b"yeni");
		assert_eq!(std::fs::read(Dst.join("kaynak/alt/aynı.txt")).unwrap(), b"eski");
		let Target = Dst.join("kaynak/alt/aynı.txt");
		let mut Perm = std::fs::metadata(&Target).unwrap().permissions();
		Perm.set_readonly(true);
		std::fs::set_permissions(&Target, Perm).unwrap();
		transfer(Transfer::Copy, &[Src.clone()], &Dst, Arc::new(answering(Resolve::Replace))).unwrap();
		assert_eq!(std::fs::read(&Target).unwrap(), b"yeni");
		let Leftovers = std::fs::read_dir(Dst.join("kaynak/alt")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".rfpart")).count();
		assert_eq!(Leftovers, 0);
		let mut T = tracker();
		T.ask = Some(Box::new(|_| None));
		std::fs::write(Src.join("alt/başka.txt"), b"x").unwrap();
		assert!(!transfer(Transfer::Copy, &[Src.clone()], &Dst, Arc::new(T)).unwrap());
		assert!(!Dst.join("kaynak/alt/başka.txt").exists());
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn a_copy_that_does_not_fit_is_asked_about_until_it_does() {

		let Asked = Cell::new(0);
		let Answer = |R: NoRoom| {
			let Asked = &Asked;
			move |Free| {
				assert_eq!(Free, 5);
				Asked.set(Asked.get() + 1);
				R
			}
		};
		assert!(settle_room(|| None, Answer(NoRoom::Cancel)));
		assert_eq!(Asked.get(), 0, "it fits: nothing is asked");
		assert!(!settle_room(|| Some(5), Answer(NoRoom::Cancel)));
		assert!(settle_room(|| Some(5), Answer(NoRoom::Anyway)));
		Asked.set(0);
		assert!(settle_room(|| (Asked.get() < 2).then_some(5), Answer(NoRoom::Retry)));
		assert_eq!(Asked.get(), 2);

	}

	#[test]
	fn replaced_files_make_room_for_the_new_ones() {

		let b = base("room");
		let (Src, Dst) = (b.join("src"), b.join("dst"));
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		for f in ["a", "b"] {
			std::fs::write(Src.join(f), [0; 10]).unwrap();
			std::fs::write(Dst.join(f), [0; 7]).unwrap();
		}
		let mut p = plan(&[Src.join("a"), Src.join("b")], &Dst, false, &Names::new());
		p.resolve(&[Resolve::Replace, Resolve::KeepBoth]);
		assert_eq!(p.replaced, 7);
		let From = [PathBuf::from(r"\\server\share\a")];
		assert_eq!(short_of_room(1, &From, &Dst), None);
		assert!(short_of_room(u64::MAX, &From, &Dst).is_some());
		let _ = std::fs::remove_dir_all(&b);

	}

	#[test]
	fn keep_both_never_takes_a_planned_name() {

		let base = base("freename");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Src.join("a.txt"), b"yeni a").unwrap();
		std::fs::write(Src.join("a (2).txt"), b"kaynaktaki a (2)").unwrap();
		std::fs::write(Dst.join("a.txt"), b"eski a").unwrap();
		transfer(Transfer::Copy, &[Src.join("a.txt"), Src.join("a (2).txt")], &Dst, Arc::new(answering(Resolve::KeepBoth))).unwrap();
		assert_eq!(std::fs::read(Dst.join("a.txt")).unwrap(), b"eski a");
		assert_eq!(std::fs::read(Dst.join("a (2).txt")).unwrap(), b"kaynaktaki a (2)");
		assert_eq!(std::fs::read(Dst.join("a (3).txt")).unwrap(), b"yeni a");
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn two_sources_of_one_name_are_not_planned_onto_one_destination() {

		let base = base("twonames-plan");
		let (a, b, Dst) = (base.join("a"), base.join("b"), base.join("hedef"));
		std::fs::create_dir_all(&a).unwrap();
		std::fs::create_dir_all(&b).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(a.join("rapor.txt"), b"birinci").unwrap();
		std::fs::write(b.join("rapor.txt"), b"ikinci").unwrap();
		std::fs::write(Dst.join("rapor.txt"), b"eski").unwrap();
		let mut p = plan(&[a.join("rapor.txt"), b.join("rapor.txt")], &Dst, false, &Names::new());
		let n = p.conflicts.len();
		assert_eq!(n, 2, "both sources clash with the file there");
		p.resolve(&vec![Resolve::Replace; n]);
		let mut Dsts: Vec<PathBuf> = p.jobs.iter().map(|J| J.dst.clone()).collect();
		Dsts.sort();
		Dsts.dedup();
		assert_eq!(Dsts.len(), 2, "one destination per source: {:?}", p.jobs.iter().map(|J| &J.dst).collect::<Vec<_>>());
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn a_move_replacing_two_sources_of_one_name_keeps_both() {

		let base = base("twonames-move");
		let (a, b, Dst) = (base.join("a"), base.join("b"), base.join("hedef"));
		std::fs::create_dir_all(&a).unwrap();
		std::fs::create_dir_all(&b).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		let (X, Y) = (a.join("rapor.txt"), b.join("rapor.txt"));
		std::fs::write(&X, b"birinci").unwrap();
		std::fs::write(&Y, b"ikinci").unwrap();
		std::fs::write(Dst.join("rapor.txt"), b"eski").unwrap();
		assert!(transfer(Transfer::Move, &[X.clone(), Y.clone()], &Dst, Arc::new(answering(Resolve::Replace))).unwrap());
		assert!(!X.exists() && !Y.exists(), "both sources moved");
		assert_eq!(std::fs::read(Dst.join("rapor.txt")).unwrap(), b"birinci");
		assert_eq!(std::fs::read(Dst.join("rapor (2).txt")).unwrap(), b"ikinci");
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn moves_on_one_volume_rename_and_merge() {

		let base = base("rename");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		tree(&Src);
		std::fs::create_dir_all(Dst.join("kaynak/a")).unwrap();
		std::fs::write(Dst.join("kaynak/kök.txt"), b"eski").unwrap();
		std::fs::write(Dst.join("kaynak/a/hedefte.txt"), "kalır".as_bytes()).unwrap();
		let T = Arc::new(answering(Resolve::Skip));
		assert!(transfer(Transfer::Move, &[Src.clone()], &Dst, T.clone()).unwrap());
		assert_eq!(std::fs::read(Dst.join("kaynak/kök.txt")).unwrap(), b"eski");
		assert_eq!(std::fs::read(Src.join("kök.txt")).unwrap(), b"merhaba");
		assert!(Dst.join("kaynak/a/b/c/f299.txt").exists());
		assert!(Dst.join("kaynak/a/hedefte.txt").exists());
		assert!(!Src.join("a").exists(), "emptied folders go");
		assert!(Src.exists(), "the source keeps the skipped file");
		let Res = T.results.lock().unwrap().clone();
		assert!(!Res.iter().any(|(_, d)| *d == Dst.join("kaynak")), "{Res:?}");
		let Lone = base.join("tek");
		std::fs::create_dir_all(Lone.join("iç")).unwrap();
		assert!(transfer(Transfer::Move, &[Lone.clone()], &Dst, Arc::new(tracker())).unwrap());
		assert!(!Lone.exists() && Dst.join("tek/iç").is_dir());
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn an_item_named_in_its_short_form_keeps_its_own_name() {

		let base = base("short-name");
		let (From, Dst) = (base.join("a folder with a long name"), base.join("hedef"));
		std::fs::create_dir_all(&Dst).unwrap();
		for (Kind, Name) in [(Transfer::Move, "a moved folder - Copy (6)"), (Transfer::Copy, "a copied folder - Copy (7)")] {
			let Src = From.join(Name);
			std::fs::create_dir_all(Src.join("inner")).unwrap();
			let w = long_path(&Src);
			let mut Buf = vec![0u16; 1024];
			let n = unsafe { windows::Win32::Storage::FileSystem::GetShortPathNameW(PCWSTR(w.as_ptr()), Some(&mut Buf)) } as usize;
			let Short = PathBuf::from(String::from_utf16_lossy(&Buf[..n]).trim_start_matches(r"\\?\"));
			if Short.file_name() == Src.file_name() {
				continue;
			}
			let T = Arc::new(tracker());
			assert!(transfer(Kind, &[Short.clone()], &Dst, T.clone()).unwrap());
			let names: Vec<_> = std::fs::read_dir(&Dst).unwrap().flatten().map(|e| e.file_name()).collect();
			assert!(names.iter().any(|n| n == Name), "{Short:?} arrived as {names:?}");
			assert!(Dst.join(Name).join("inner").is_dir());
			assert_eq!(Src.exists(), Kind == Transfer::Copy);
			assert_eq!(*T.results.lock().unwrap(), [(Short.with_file_name(Name), Dst.join(Name))], "undo knows the real name");
		}
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn undo_moves_back_into_a_folder_the_merge_removed() {

		let base = base("undo-merge");
		let (Gone, Dst) = (base.join("kaynak").join("Fotoğraflar"), base.join("hedef"));
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Dst.join("resim.jpg"), b"jpg").unwrap();
		assert!(transfer(Transfer::Move, &[Dst.join("resim.jpg")], &Gone, Arc::new(tracker())).unwrap());
		assert_eq!(std::fs::read(Gone.join("resim.jpg")).unwrap(), b"jpg");
		assert!(!Dst.join("resim.jpg").exists());
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn move_deletes_sources_only_after_everything_arrived() {

		let base = base("fastmove");
		let (Src, Keep, Dst) = (base.join("kaynak"), base.join("kopya-referans"), base.join("hedef"));
		tree(&Src);
		tree(&Keep);
		std::fs::create_dir_all(&Dst).unwrap();
		let Lone = base.join("tek dosya.txt");
		std::fs::write(&Lone, b"tek").unwrap();
		let T = Arc::new(tracker());
		let (Out, Jr) = execute(Transfer::Move, &[Src.clone(), Lone.clone()], &Dst, &T, 8, false);
		assert!(finish(Transfer::Move, &[Src.clone(), Lone.clone()], &Dst, &T, Out).unwrap());
		if let Some(J) = Jr {
			J.close();
		}
		assert!(!Src.exists() && !Lone.exists(), "sources removed");
		same_bytes_tree(&Keep, &Dst.join("kaynak"));
		assert_eq!(std::fs::read(Dst.join("tek dosya.txt")).unwrap(), b"tek");
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn verify_catches_a_changed_copy() {

		let base = base("verify");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		tree(&Src);
		std::fs::create_dir_all(&Dst).unwrap();
		let T = tracker();
		T.set_verify(Verify::Full);
		assert!(transfer(Transfer::Copy, &[Src.clone()], &Dst, Arc::new(T)).unwrap(), "a clean copy verifies");
		let Pairs = vec![(Src.join("a/b/büyük.bin"), Dst.join("kaynak/a/b/büyük.bin"))];
		assert!(check(&Pairs, Verify::Full, &tracker()).is_empty());
		let f = Dst.join("kaynak/a/b/büyük.bin");
		let Time = std::fs::metadata(&f).unwrap().modified().unwrap();
		let mut Bytes = std::fs::read(&f).unwrap();
		Bytes[1_500_000] ^= 0xFF;
		std::fs::write(&f, &Bytes).unwrap();
		std::fs::File::options().write(true).open(&f).unwrap().set_modified(Time).unwrap();
		assert!(check(&Pairs, Verify::Quick, &tracker()).is_empty(), "size and time still match");
		assert_eq!(check(&Pairs, Verify::Full, &tracker()), vec![Src.join("a/b/büyük.bin")]);
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn pause_holds_and_speed_limit_slows() {

		let base = base("pause");
		let Src = base.join("kaynak");
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::create_dir_all(base.join("hedef")).unwrap();
		std::fs::write(Src.join("2mb.bin"), vec![1u8; 2 << 20]).unwrap();
		let T = tracker();
		T.limit.store(4 << 20, Ordering::Relaxed);
		let Start = Instant::now();
		copy(&[Src.join("2mb.bin")], &base.join("hedef"), &T, 2);
		assert!(Start.elapsed() >= Duration::from_millis(350), "{:?}", Start.elapsed());
		let T = Arc::new(tracker());
		T.paused.store(true, Ordering::Relaxed);
		let T2 = T.clone();
		let (S2, D2) = (Src.clone(), base.join("hedef2"));
		std::fs::create_dir_all(&D2).unwrap();
		let H = std::thread::spawn(move || copy(&[S2.join("2mb.bin")], &D2, &T2, 2).undo.len());
		std::thread::sleep(Duration::from_millis(400));
		assert!(!base.join("hedef2/2mb.bin").exists(), "nothing copied while paused");
		T.paused.store(false, Ordering::Relaxed);
		assert_eq!(H.join().unwrap(), 1);
		assert!(base.join("hedef2/2mb.bin").exists());
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn order_spreads_small_files_over_folders() {

		let J = |d: &str, f: &str, Size: u64| Job { src: PathBuf::from(format!("s/{d}/{f}")), dst: PathBuf::from(format!("d/{d}/{f}")), size: Size, op: Op::Copy, replace: false, resume: false };
		let Jobs = vec![J("a", "1", 10), J("a", "2", 10), J("a", "3", 10), J("b", "1", 10), J("b", "2", 10), J("c", "big", 100 << 20)];
		let order: Vec<String> = order(Jobs).iter().map(|J| J.dst.to_string_lossy().replace('\\', "/")).collect();
		assert_eq!(order, ["d/c/big", "d/a/1", "d/b/1", "d/a/2", "d/b/2", "d/a/3"]);

	}

	#[test]
	fn inside_is_case_insensitive() {

		assert!(inside(Path::new(r"c:\a\alt"), Path::new(r"C:\A")));
		assert!(inside(Path::new(r"C:\A"), Path::new(r"c:/a/")));
		assert!(!inside(Path::new(r"C:\ab"), Path::new(r"C:\a")));

	}

	#[test]
	fn volumes_and_self_nesting() {

		assert!(same_volume(Path::new(r"C:\a"), Path::new(r"c:\b\c")));
		assert!(!same_volume(Path::new(r"C:\a"), Path::new(r"D:\a")));
		assert!(same_volume(Path::new(r"\\nas\paylaşım\a"), Path::new(r"\\NAS\paylaşım\b")));
		assert!(!same_volume(Path::new(r"\\nas\a\x"), Path::new(r"\\nas\b\x")));
		let base = base("fastnest");
		std::fs::create_dir_all(base.join("a/alt")).unwrap();
		let T = tracker();
		let Out = copy(&[base.join("a")], &base.join("a/alt"), &T, 2);
		assert!(Out.undo.is_empty() && Out.whole == vec![base.join("a")]);
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn cancel_stops_without_partial_files() {

		let base = base("fastcopy-c");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		tree(&Src);
		std::fs::create_dir_all(&Dst).unwrap();
		let T = tracker();
		T.cancel.store(true, Ordering::Relaxed);
		let _ = copy(&[Src.clone()], &Dst, &T, 4);
		let mut Stack = vec![Dst.join("kaynak")];
		while let Some(d) = Stack.pop() {
			for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
				let p = e.path();
				if p.is_dir() {
					Stack.push(p);
				} else {
					let Rel = p.strip_prefix(Dst.join("kaynak")).unwrap();
					assert_eq!(std::fs::read(&p).unwrap(), std::fs::read(Src.join(Rel)).unwrap());
				}
			}
		}
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn a_folder_kept_beside_that_cannot_be_listed_goes_to_the_shell_whole() {

		let base = base("keep-both-gone");
		let (Pack, Dst) = (base.join("src").join("Pack"), base.join("dst"));
		let (Src, Merged) = (Pack.join("sub"), Dst.join("Pack"));
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::create_dir_all(&Merged).unwrap();
		std::fs::write(Merged.join("sub"), b"a file of that name").unwrap();
		let mut p = plan(std::slice::from_ref(&Pack), &Dst, false, &Names::new());
		assert_eq!(p.conflicts.len(), 1);
		std::fs::remove_dir_all(&Src).unwrap();
		p.resolve(&[Resolve::KeepBoth]);
		assert_eq!(p.apart, [DirFallback { src: Src, parent: Merged.clone(), dst: Merged.join("sub (2)") }]);
		assert!(p.whole.is_empty() && p.jobs.is_empty() && p.dirs.is_empty() && p.new_dirs.is_empty() && p.undo.is_empty());
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn a_resumed_job_still_hands_over_a_folder_kept_beside() {

		if crate::engine_guard::not_run_without_shell("fastcopy::tests::a_resumed_job_still_hands_over_a_folder_kept_beside") {
			return;
		}
		for Kind in [Transfer::Copy, Transfer::Move] {
			let base = base("keep-both-resumed");
			let (Pack, Dst) = (base.join("src").join("Pack"), base.join("dst"));
			let (Sub, Merged) = (Pack.join("sub"), Dst.join("Pack"));
			std::fs::create_dir_all(Sub.join("empty")).unwrap();
			std::fs::create_dir_all(&Merged).unwrap();
			std::fs::write(Sub.join("f.txt"), b"data").unwrap();
			std::fs::write(Merged.join("sub"), b"a file of that name").unwrap();
			set_journal_dir(std::env::temp_dir().join("fw-journals-test"));
			let p = Plan { apart: vec![DirFallback { src: Sub.clone(), parent: Merged.clone(), dst: Merged.join("sub (2)") }], ..Default::default() };
			let Jr = journal_start(Kind, false, Verify::Off, std::slice::from_ref(&Pack), &Dst, &p).expect("journal");
			let Journal = Jr.path.clone();
			drop(Jr);
			assert!(resume(&Journal, Arc::new(tracker())).unwrap());
			assert_eq!(std::fs::read(Merged.join("sub (2)/f.txt")).unwrap(), b"data");
			assert!(Merged.join("sub (2)/empty").is_dir());
			assert_eq!(std::fs::read(Merged.join("sub")).unwrap(), b"a file of that name");
			assert_eq!(Sub.exists(), Kind == Transfer::Copy);
			let _ = std::fs::remove_dir_all(&base);
		}

	}

	fn done_by_us(Base: &Path) -> (PathBuf, PathBuf, Outcome) {

		let (Src, Dst) = (Base.join("kaynak"), Base.join("hedef"));
		std::fs::create_dir_all(Src.join("tree")).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Src.join("done.txt"), b"copied by our engine").unwrap();
		std::fs::write(Src.join("locked.txt"), b"our engine could not copy this one").unwrap();
		std::fs::copy(Src.join("done.txt"), Dst.join("done.txt")).unwrap();
		let Pair = (Src.join("done.txt"), Dst.join("done.txt"));
		let Out = Outcome {
			undo: vec![Pair.clone()],
			failed: vec![(Src.join("locked.txt"), Dst.join("locked.txt"))],
			failed_dirs: Vec::new(),
			whole: vec![Src.join("tree")],
			copied: vec![Pair],
			src_dirs: Vec::new(),
			cancelled: false,
			blocked: false,
		};
		(Src, Dst, Out)

	}

	#[test]
	fn a_copy_whose_leftovers_need_a_missing_shell_says_how_many_are_left_and_not_that_nothing_changed() {

		let base = base("fastcopy-noshell-copy");
		let (Src, Dst, Out) = done_by_us(&base);
		let T = Arc::new(tracker());
		let Sources = [Src.join("done.txt"), Src.join("locked.txt"), Src.join("tree")];
		let R = crate::engine_guard::with_no_shell(|| finish(Transfer::Copy, &Sources, &Dst, &T, Out));
		let e = R.expect_err("two items could not be copied");
		let Partly = e.downcast_ref::<crate::engine_guard::PartlyDone>().expect("the typed error, not the shell's refusal");
		assert_eq!((Partly.op, Partly.left), (crate::engine_guard::Op::Copy, Some(2)));
		assert!(!e.to_string().contains("Nothing was changed"), "{e}");
		assert!(Dst.join("done.txt").exists(), "what our engine copied stays");
		assert_eq!(T.results.lock().unwrap().len(), 1, "and its undo pair was recorded");
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn a_move_with_leftovers_the_shell_must_do_still_removes_the_sources_that_were_copied_and_checked() {

		let base = base("fastcopy-noshell-move");
		let (Src, Dst, Out) = done_by_us(&base);
		let T = Arc::new(tracker());
		let Sources = [Src.join("done.txt"), Src.join("locked.txt"), Src.join("tree")];
		let R = crate::engine_guard::with_no_shell(|| finish(Transfer::Move, &Sources, &Dst, &T, Out));
		let e = R.expect_err("two items could not be moved");
		assert_eq!(e.downcast_ref::<crate::engine_guard::PartlyDone>().map(|p| (p.op, p.left)), Some((crate::engine_guard::Op::Move, Some(2))));
		assert!(!Src.join("done.txt").exists(), "the move is not left half done: the checked copy's source is gone");
		assert!(Dst.join("done.txt").exists());
		assert!(Src.join("locked.txt").exists() && Src.join("tree").exists(), "what was not moved stays where it was");
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn other_errors_from_the_shell_engine_still_end_the_finish_as_before() {

		let mut Left = 0;
		assert!(absorb_no_shell(Err(anyhow::anyhow!("disk full")), 3, &mut Left).is_err());
		assert_eq!(Left, 0);
		assert!(absorb_no_shell(Ok(true), 3, &mut Left).unwrap());
		assert!(!absorb_no_shell(Err(crate::engine_guard::NoShellEngine { op: crate::engine_guard::Op::Copy }.into()), 3, &mut Left).unwrap());
		assert_eq!(Left, 3);

	}

	#[test]
	fn cancelled_replace_does_not_record_untouched_undo() {

		let base = base("fastcopy-cancel-replace-undo");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Src.join("a.txt"), b"new").unwrap();
		std::fs::write(Dst.join("a.txt"), b"old").unwrap();
		let mut T = answering(Resolve::Replace);
		T.cancel.store(true, Ordering::Relaxed);
		let T = Arc::new(T);
		let IsOk = transfer(Transfer::Copy, &[Src.join("a.txt")], &Dst, T.clone()).unwrap();
		assert!(!IsOk);
		assert!(T.results.lock().unwrap().is_empty(), "cancelled replace must not record untouched undo pairs");
		assert_eq!(std::fs::read(Dst.join("a.txt")).unwrap(), b"old");
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn resume_does_not_skip_unrecorded_replace_with_same_meta() {

		let base = base("fastcopy-resume-replace");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		let SrcFile = Src.join("a.txt");
		let DstFile = Dst.join("a.txt");
		std::fs::write(&SrcFile, b"AAAA").unwrap();
		std::fs::write(&DstFile, b"BBBB").unwrap();
		let Mtime = std::fs::metadata(&SrcFile).unwrap().modified().unwrap();
		std::fs::File::options().write(true).open(&DstFile).unwrap().set_modified(Mtime).unwrap();

		set_journal_dir(std::env::temp_dir().join("fw-journals-test"));
		let mut p = plan(std::slice::from_ref(&SrcFile), &Dst, false, &Names::new());
		let Len = p.conflicts.len();
		p.resolve(&vec![Resolve::Replace; Len]);
		let Jr = journal_start(Transfer::Move, false, Verify::Quick, std::slice::from_ref(&SrcFile), &Dst, &p).expect("journal");
		let Journal = Jr.path.clone();
		drop(Jr);

		assert!(resume(&Journal, Arc::new(tracker())).unwrap());
		assert_eq!(std::fs::read(&DstFile).unwrap(), b"AAAA", "unrecorded replace with same size+mtime must not be skipped");
		assert!(!SrcFile.exists(), "move deletes verified source after replacing");
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn resume_cross_volume_move_removes_empty_source_dirs() {

		let base = base("fastcopy-resume-dirs");
		let (Src, Dst) = (base.join("kaynak"), base.join("hedef"));
		std::fs::create_dir_all(Src.join("sub")).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Src.join("sub/f.txt"), b"data").unwrap();

		set_journal_dir(std::env::temp_dir().join("fw-journals-test"));
		let p = plan(std::slice::from_ref(&Src), &Dst, false, &Names::new());
		let Jr = journal_start(Transfer::Move, false, Verify::Quick, std::slice::from_ref(&Src), &Dst, &p).expect("journal");
		let Journal = Jr.path.clone();
		drop(Jr);

		assert!(resume(&Journal, Arc::new(tracker())).unwrap());
		assert_eq!(std::fs::read(Dst.join("kaynak/sub/f.txt")).unwrap(), b"data");
		assert!(!Src.exists(), "resumed cross-volume move must remove empty source folders");
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn same_readers_handles_short_reads() {

		struct ShortReader<'a> {
			data: &'a [u8],
			step: usize,
		}
		impl std::io::Read for ShortReader<'_> {
			fn read(&mut self, Buf: &mut [u8]) -> std::io::Result<usize> {

				let n = self.data.len().min(Buf.len()).min(self.step);
				Buf[..n].copy_from_slice(&self.data[..n]);
				self.data = &self.data[n..];
				Ok(n)

			}
		}
		let a: Vec<u8> = (0..100u8).collect();
		let mut BDiff = a.clone();
		BDiff[95] ^= 0xFF;
		let mut Ba = [0u8; 64];
		let mut Bb = [0u8; 64];

		assert!(same_readers(&mut ShortReader { data: &a, step: 7 }, &mut ShortReader { data: &a, step: 13 }, &mut Ba, &mut Bb).unwrap());
		assert!(!same_readers(&mut ShortReader { data: &a, step: 7 }, &mut ShortReader { data: &BDiff, step: 13 }, &mut Ba, &mut Bb).unwrap());
		assert!(!same_readers(&mut ShortReader { data: &a, step: 7 }, &mut ShortReader { data: &a[..99], step: 13 }, &mut Ba, &mut Bb).unwrap());
		assert!(!same_readers(&mut ShortReader { data: &a[..99], step: 7 }, &mut ShortReader { data: &a, step: 13 }, &mut Ba, &mut Bb).unwrap());

	}

	#[test]
	fn failed_top_level_dir_mkdir_hands_off_folder_and_prunes_children() {

		let base = base("mkdir-top-3637");
		let (Src, Dst) = (base.join("src"), base.join("dst"));
		let Profiles = Src.join("Profiles");
		std::fs::create_dir_all(Profiles.join("nested")).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Profiles.join("a.txt"), b"alpha").unwrap();
		std::fs::write(Profiles.join("nested/b.txt"), b"beta").unwrap();
		let Sibling = Src.join("sibling.txt");
		std::fs::write(&Sibling, b"ok").unwrap();

		set_journal_dir(std::env::temp_dir().join("fw-journals-test"));
		let mut p = plan(&[Profiles.clone(), Sibling.clone()], &Dst, false, &Names::new());
		p.jobs = order(std::mem::take(&mut p.jobs));
		let Jr = journal_start(Transfer::Copy, false, Verify::Off, &[Profiles.clone(), Sibling.clone()], &Dst, &p).expect("journal");
		let n = p.jobs.len();
		let SiblingIx = p.jobs.iter().position(|J| J.src == Sibling).expect("sibling job");

		let Denied = Dst.join("Profiles");
		let Out = run_jobs_with_mkdir(p, &tracker(), 2, Some((&Jr, (0..n).collect())), Vec::new(), |d| {
			if d == Denied {
				Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"))
			} else {
				std::fs::create_dir(d)
			}
		});
		let Jpath = Jr.path.clone();
		drop(Jr);

		assert_eq!(Out.failed_dirs, vec![DirFallback { src: Profiles.clone(), parent: Dst.clone(), dst: Denied }]);
		assert!(Out.failed.is_empty(), "pruned child jobs must not land in failed single files");
		assert_eq!(Out.copied, vec![(Sibling.clone(), Dst.join("sibling.txt"))]);
		assert_eq!(Out.undo, vec![(Sibling.clone(), Dst.join("sibling.txt"))]);

		let Records = crate::journal::read(&Jpath).unwrap();
		let Finished: Vec<usize> = Records.iter().filter(|R| R[0] == "F").map(|R| R[1].parse().unwrap()).collect();
		assert_eq!(Finished, vec![SiblingIx], "journal indices must stay aligned after pruning");
		let _ = std::fs::remove_file(&Jpath);
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn failed_empty_dir_mkdir_is_not_silently_dropped() {

		let base = base("mkdir-empty-3637");
		let (Src, Dst) = (base.join("src"), base.join("dst"));
		let Empty = Src.join("Empty");
		std::fs::create_dir_all(&Empty).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();

		let p = plan(std::slice::from_ref(&Empty), &Dst, false, &Names::new());
		let Out = run_jobs_with_mkdir(p, &tracker(), 1, None, Vec::new(), |_| {
			Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"))
		});

		assert_eq!(Out.failed_dirs, vec![DirFallback { src: Empty, parent: Dst.clone(), dst: Dst.join("Empty") }]);
		assert!(Out.undo.is_empty());
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn failed_nested_dir_mkdir_keeps_siblings_and_hands_off_outermost_failed() {

		let base = base("mkdir-nested-3637");
		let (Src, Dst) = (base.join("src"), base.join("dst"));
		let Root = Src.join("Root");
		std::fs::create_dir_all(Root.join("Locked/Deep")).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Root.join("ok.txt"), b"ok").unwrap();
		std::fs::write(Root.join("Locked/Deep/in.txt"), b"secret").unwrap();

		let p = plan(std::slice::from_ref(&Root), &Dst, false, &Names::new());
		let LockedDst = Dst.join("Root/Locked");
		let Out = run_jobs_with_mkdir(p, &tracker(), 2, None, Vec::new(), |d| {
			if d == LockedDst {
				Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"))
			} else {
				std::fs::create_dir(d)
			}
		});

		assert_eq!(Out.copied, vec![(Root.join("ok.txt"), Dst.join("Root/ok.txt"))]);
		assert!(Out.failed.is_empty());
		assert_eq!(Out.failed_dirs, vec![DirFallback { src: Root.join("Locked"), parent: Dst.join("Root"), dst: LockedDst }]);
		assert_eq!(Out.undo, vec![(Root.clone(), Dst.join("Root"))]);

		let T = Arc::new(tracker());
		assert!(finish(Transfer::Copy, std::slice::from_ref(&Root), &Dst, &T, Out).unwrap());
		assert_eq!(std::fs::read(Dst.join("Root/Locked/Deep/in.txt")).unwrap(), b"secret");
		assert_eq!(*T.results.lock().unwrap(), vec![(Root, Dst.join("Root"))]);
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn failed_renamed_dir_mkdir_hands_off_with_resolved_name() {

		let base = base("mkdir-rename-3637");
		let (Src, Dst) = (base.join("src"), base.join("dst"));
		let Folder = Src.join("Profiles");
		std::fs::create_dir_all(&Folder).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Folder.join("cfg.ini"), b"v=1").unwrap();
		std::fs::write(Dst.join("Profiles"), b"existing file").unwrap();

		let mut p = plan(std::slice::from_ref(&Folder), &Dst, false, &Names::new());
		let n = p.conflicts.len();
		p.resolve(&vec![Resolve::KeepBoth; n]);
		let RenamedDst = Dst.join("Profiles (2)");
		let Out = run_jobs_with_mkdir(p, &tracker(), 1, None, Vec::new(), |_| {
			Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"))
		});
		assert_eq!(Out.failed_dirs, vec![DirFallback { src: Folder.clone(), parent: Dst.clone(), dst: RenamedDst.clone() }]);

		let T = Arc::new(tracker());
		let IsOk = finish(Transfer::Copy, std::slice::from_ref(&Folder), &Dst, &T, Out).unwrap();
		assert!(IsOk);
		assert_eq!(std::fs::read(RenamedDst.join("cfg.ini")).unwrap(), b"v=1");
		assert!(T.results.lock().unwrap().iter().any(|(s, d)| s == &Folder && d == &RenamedDst));
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn a_file_refused_beside_a_folder_goes_to_the_shell_with_it() {

		let base = base("mkdir-beside-5899");
		let (Src, Dst) = (base.join("src"), base.join("dst"));
		let (Folder, File, Other) = (Src.join("Pack"), Src.join("loose.txt"), Src.join("other.txt"));
		std::fs::create_dir_all(&Folder).unwrap();
		std::fs::create_dir_all(Dst.join("sub")).unwrap();
		std::fs::write(Folder.join("item.txt"), b"in").unwrap();
		std::fs::write(&File, b"loose").unwrap();
		std::fs::write(&Other, b"other").unwrap();
		std::fs::write(Dst.join("loose.txt"), b"old").unwrap();
		let Out = Outcome {
			failed: vec![(File.clone(), Dst.join("loose (2).txt")), (Other.clone(), Dst.join("sub/other.txt"))],
			failed_dirs: vec![DirFallback { src: Folder.clone(), parent: Dst.clone(), dst: Dst.join("Pack") }],
			..Default::default()
		};
		let T = Arc::new(tracker());
		assert!(finish(Transfer::Copy, &[Folder.clone(), File.clone(), Other], &Dst, &T, Out).unwrap());
		assert_eq!(std::fs::read(Dst.join("Pack/item.txt")).unwrap(), b"in");
		assert_eq!(std::fs::read(Dst.join("loose.txt")).unwrap(), b"old");
		assert_eq!(std::fs::read(Dst.join("loose (2).txt")).unwrap(), b"loose");
		assert_eq!(std::fs::read(Dst.join("sub/other.txt")).unwrap(), b"other");
		let Made = T.results.lock().unwrap().clone();
		assert!(Made.contains(&(Folder, Dst.join("Pack"))) && Made.contains(&(File, Dst.join("loose (2).txt"))), "one call has both: {Made:?}");
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn a_failed_file_keeps_its_new_name_on_the_way_through_the_shell() {

		let base = base("leftover-name");
		let (Src, Dst) = (base.join("src"), base.join("dst"));
		std::fs::create_dir_all(&Src).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Src.join("a.txt"), b"new").unwrap();
		std::fs::write(Src.join("b.txt"), b"plain").unwrap();
		std::fs::write(Dst.join("a.txt"), b"old").unwrap();
		let Out = Outcome {
			undo: Vec::new(),
			failed: vec![(Src.join("a.txt"), Dst.join("a (2).txt")), (Src.join("b.txt"), Dst.join("b.txt"))],
			failed_dirs: Vec::new(),
			whole: Vec::new(),
			copied: Vec::new(),
			src_dirs: Vec::new(),
			cancelled: false,
			blocked: false,
		};
		let T = Arc::new(tracker());
		assert!(finish(Transfer::Copy, &[Src.join("a.txt"), Src.join("b.txt")], &Dst, &T, Out).unwrap());
		assert_eq!(std::fs::read(Dst.join("a.txt")).unwrap(), b"old", "the file that was there stays as it was");
		assert_eq!(std::fs::read(Dst.join("a (2).txt")).unwrap(), b"new");
		assert_eq!(std::fs::read(Dst.join("b.txt")).unwrap(), b"plain");
		let _ = std::fs::remove_dir_all(&base);

	}

	#[test]
	fn failed_dir_move_hands_off_through_finish() {

		let base = base("mkdir-move-3637");
		let (Src, Dst) = (base.join("src"), base.join("dst"));
		let Folder = Src.join("Pack");
		std::fs::create_dir_all(&Folder).unwrap();
		std::fs::create_dir_all(&Dst).unwrap();
		std::fs::write(Folder.join("item.txt"), b"moved").unwrap();

		let p = plan(std::slice::from_ref(&Folder), &Dst, false, &Names::new());
		let Out = run_jobs_with_mkdir(p, &tracker(), 1, None, Vec::new(), |_| {
			Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"))
		});

		let T = Arc::new(tracker());
		let IsOk = finish(Transfer::Move, std::slice::from_ref(&Folder), &Dst, &T, Out).unwrap();
		assert!(IsOk);
		assert!(!Folder.exists(), "shell move must relocate the source folder");
		assert_eq!(std::fs::read(Dst.join("Pack/item.txt")).unwrap(), b"moved");
		assert!(T.results.lock().unwrap().iter().any(|(s, d)| s == &Folder && d == &Dst.join("Pack")));
		let _ = std::fs::remove_dir_all(&base);

	}
}

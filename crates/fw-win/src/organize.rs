use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use fw_core::organize::safety::{ProtectedPaths, is_inside, is_partial_download, norm};
use fw_core::organize::{Dest, FileFact, FileKind, Step, numbered_name};
use fw_core::{Entry, attrs};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeNameForVolumeMountPointW, MoveFileExW};
use windows::core::PCWSTR;

use crate::wide::{long_path, wide};

fn tx(S: &'static str) -> &'static str {
	S
}

pub const SETTLE_MS: i64 = 10_000;
pub const AUTO_CAP: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
	Gone,
	NotAFile,
	Hidden,
	Partial,
	OutsideRoot,
	Link,
	InUse,
	TooYoung,
	NoRecycleBin,
	BinRefuses,
	Changed,
}

impl Why {
	pub fn text(self) -> &'static str {
		match self {
			Why::Gone => tx("Dosya artık yok"),
			Why::NotAFile => tx("Dosya değil"),
			Why::Hidden => tx("Gizli ya da sistem dosyası"),
			Why::Partial => tx("Henüz yazılıyor (kısmi indirme)"),
			Why::OutsideRoot => tx("İzlenen klasörün dışında"),
			Why::Link => tx("Bağlantı (sembolik) dosya"),
			Why::InUse => tx("Başka bir uygulama kullanıyor"),
			Why::TooYoung => tx("Az önce değişti: biraz beklenecek"),
			Why::NoRecycleBin => tx("Bu sürücüde Geri Dönüşüm Kutusu yok"),
			Why::BinRefuses => tx("Geri Dönüşüm Kutusu kapalı ya da bu dosya için fazla büyük"),
			Why::Changed => tx("Planlandıktan sonra değişti"),
		}
	}

	pub fn retry_later(self) -> bool {
		matches!(self, Why::InUse | Why::TooYoung | Why::Changed)
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skip {
	pub path: PathBuf,
	pub why: Why,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
	pub path: PathBuf,
	pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
	pub token: u64,
	pub moves: Vec<(PathBuf, PathBuf)>,
	pub recycled: Vec<(PathBuf, PathBuf)>,
	pub created_dirs: Vec<PathBuf>,
}

impl Record {
	pub fn count(&self) -> usize {
		self.moves.len() + self.recycled.len()
	}
}

#[derive(Debug, Clone, Default)]
pub struct Report {
	pub record: Record,
	pub failed: Vec<Failure>,
	pub skipped: Vec<Skip>,
	pub deferred_by_cap: usize,
	pub cancelled: bool,
}

impl Report {
	pub fn retry_later(&self) -> Vec<PathBuf> {
		self.skipped.iter().filter(|S| S.why.retry_later()).map(|S| S.path.clone()).collect()
	}
}

#[derive(Debug, Clone, Copy)]
pub struct RunOptions {
	pub automatic: bool,
	pub cap: usize,
	pub now_ms: i64,
}

impl RunOptions {
	pub fn manual(NowMs: i64) -> Self {
		Self { automatic: false, cap: usize::MAX, now_ms: NowMs }
	}
	pub fn automatic(NowMs: i64) -> Self {
		Self { automatic: true, cap: AUTO_CAP, now_ms: NowMs }
	}
}

pub trait Recycler {
	fn can_recycle(&self, path: &Path) -> bool;
	fn bin_takes(&self, _path: &Path) -> bool {
		true
	}
	fn recycle(&self, Paths: &[PathBuf]) -> anyhow::Result<Vec<(PathBuf, PathBuf)>>;
}

pub struct ShellRecycler {
	pub tracker: Arc<crate::fileops::Tracker>,
}

impl Recycler for ShellRecycler {
	fn can_recycle(&self, path: &Path) -> bool {
		on_fixed_drive(path)
	}

	fn bin_takes(&self, path: &Path) -> bool {
		bin_accepts(bin_settings(path), std::fs::metadata(verbatim(path)).map_or(0, |M| M.len()))
	}

	fn recycle(&self, Paths: &[PathBuf]) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {

		let Before = self.tracker.results.lock().unwrap().len();
		crate::fileops::delete_tracked(Paths, false, self.tracker.clone())?;
		let Results = self.tracker.results.lock().unwrap();
		Ok(Results[Before.min(Results.len())..].to_vec())

	}
}

pub(crate) fn on_fixed_drive(path: &Path) -> bool {

	let S = path.to_string_lossy();
	let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
	let b = S.as_bytes();
	if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
		return false;
	}
	let Root = wide(format!("{}:\\", b[0] as char));
	unsafe { GetDriveTypeW(PCWSTR(Root.as_ptr())) == 3 }

}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BinSettings {
	pub disabled: bool,
	pub max_bytes: Option<u64>,
	pub drive_bytes: u64,
}

pub fn bin_accepts(S: BinSettings, Size: u64) -> bool {

	if S.disabled {
		return false;
	}
	match (S.max_bytes, S.drive_bytes) {
		(Some(Max), _) => Size <= Max,
		(None, 0) => true,
		(None, Drive) => Size <= Drive / 10,
	}

}

pub fn bin_settings(path: &Path) -> BinSettings {

	use windows_registry::{CURRENT_USER, LOCAL_MACHINE};
	let mut Out = BinSettings::default();
	let S = path.to_string_lossy();
	let S = S.strip_prefix(r"\\?\").unwrap_or(&S);
	let b = S.as_bytes();
	if b.len() < 3 || !b[0].is_ascii_alphabetic() {
		return Out;
	}
	let Root = wide(format!("{}:\\", b[0] as char));
	let (mut Free, mut Total) = (0u64, 0u64);
	unsafe {
		let _ = GetDiskFreeSpaceExW(PCWSTR(Root.as_ptr()), Some(&mut Free), Some(&mut Total), None);
	}
	Out.drive_bytes = Total;

	let PolicyOn = |K: windows_registry::Key| K.get_u32("NoRecycleFiles").is_ok_and(|V| V != 0);
	if CURRENT_USER.open(r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer").is_ok_and(PolicyOn) || LOCAL_MACHINE.open(r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer").is_ok_and(PolicyOn) {
		Out.disabled = true;
		return Out;
	}
	let mut Name = [0u16; 64];
	if unsafe { GetVolumeNameForVolumeMountPointW(PCWSTR(Root.as_ptr()), &mut Name) }.is_ok() {
		let N = String::from_utf16_lossy(&Name[..Name.iter().position(|&c| c == 0).unwrap_or(Name.len())]);
		if let Some(Guid) = N.split_once('{').and_then(|(_, R)| R.split_once('}')).map(|(G, _)| G) {
			let Key = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{{{Guid}}}");
			if let Ok(K) = CURRENT_USER.open(&Key) {
				Out.disabled = K.get_u32("NukeOnDelete").is_ok_and(|V| V != 0);
				Out.max_bytes = K.get_u32("MaxCapacity").ok().map(|Mb| Mb as u64 * 1024 * 1024);
			}
		}
	}
	Out

}

fn verbatim(P: &Path) -> PathBuf {

	let mut W = long_path(P);
	W.pop();
	PathBuf::from(OsString::from_wide(&W))

}

pub fn move_no_replace(From: &Path, To: &Path) -> std::io::Result<()> {

	let (a, b) = (long_path(From), long_path(To));
	match unsafe { MoveFileExW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr()), Default::default()) } {
		Ok(()) => Ok(()),
		Err(E) => {
			let Code = E.code().0 & 0xFFFF;
			if Code == 17i32 { copy_then_remove(From, To) } else { Err(std::io::Error::from_raw_os_error(Code)) }
		}
	}

}

static COPY_TOKENS: AtomicU64 = AtomicU64::new(1);

pub(crate) fn copy_then_remove(From: &Path, To: &Path) -> std::io::Result<()> {

	if exists(To) {
		return Err(std::io::ErrorKind::AlreadyExists.into());
	}
	let dir = To.parent().unwrap_or(Path::new(""));
	let Tmp = dir.join(format!(".fw-moving-{}-{}.part", std::process::id(), COPY_TOKENS.fetch_add(1, Ordering::Relaxed)));
	if let Err(E) = std::fs::copy(verbatim(From), verbatim(&Tmp)) {
		remove_own_file(&Tmp);
		return Err(E);
	}
	if let Err(E) = move_no_replace(&Tmp, To) {
		remove_own_file(&Tmp);
		return Err(E);
	}
	if let Err(E) = remove_source(From) {
		remove_own_file(To);
		return Err(E);
	}
	Ok(())

}

fn remove_source(From: &Path) -> std::io::Result<()> {
	std::fs::remove_file(verbatim(From))
}

fn remove_own_file(P: &Path) {
	let _ = std::fs::remove_file(verbatim(P));
}

fn remove_empty_dir(P: &Path) {
	let _ = std::fs::remove_dir(verbatim(P));
}

fn is_link_meta(M: &std::fs::Metadata) -> bool {
	M.file_type().is_symlink()
}

fn entry_is_link(dir: &Path, E: &Entry) -> bool {
	E.is_symlink() && std::fs::symlink_metadata(verbatim(&dir.join(&*E.name))).map_or(true, |M| is_link_meta(&M))
}

fn free_to_take(path: &Path, a: u32) -> bool {

	if a & (attrs::OFFLINE | attrs::RECALL_ON_OPEN | attrs::RECALL_ON_DATA_ACCESS) != 0 {
		return true;
	}
	std::fs::OpenOptions::new().read(true).share_mode(1).open(verbatim(path)).is_ok()

}

fn time_ms(T: std::io::Result<std::time::SystemTime>) -> i64 {
	T.ok().and_then(|T| T.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}

fn inspect(step: &Step, Opts: &RunOptions) -> Result<(), Why> {

	use std::os::windows::fs::MetadataExt;
	let Src = &step.source;
	let Meta = std::fs::symlink_metadata(verbatim(Src)).map_err(|_| Why::Gone)?;
	let a = Meta.file_attributes();
	if is_link_meta(&Meta) {
		return Err(Why::Link);
	}
	if Meta.is_dir() || a & attrs::DIRECTORY != 0 {
		return Err(Why::NotAFile);
	}
	if a & (attrs::HIDDEN | attrs::SYSTEM) != 0 {
		return Err(Why::Hidden);
	}
	let Name = Src.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	if is_partial_download(&Name) {
		return Err(Why::Partial);
	}
	let Parent = Src.parent().map(norm).unwrap_or_default();
	let Root = norm(&step.root);
	if !(Parent == Root || (step.subfolders && is_inside(&Parent, &Root))) {
		return Err(Why::OutsideRoot);
	}
	if let Some(Why) = bad_ancestor(Src, &Root) {
		return Err(Why);
	}
	if step.modified_ms > 0 && (Meta.len() != step.size || (time_ms(Meta.modified()) - step.modified_ms).abs() > 1000) {
		return Err(Why::Changed);
	}
	if !free_to_take(Src, a) {
		return Err(Why::InUse);
	}
	if Opts.automatic {
		let Newest = time_ms(Meta.modified()).max(time_ms(Meta.created()));
		if Opts.now_ms - Newest < SETTLE_MS {
			return Err(Why::TooYoung);
		}
	}
	Ok(())

}

fn bad_ancestor(Src: &Path, RootNorm: &str) -> Option<Why> {

	use std::os::windows::fs::MetadataExt;
	let mut Cur = Src.parent();
	while let Some(dir) = Cur {
		let N = norm(dir);
		if N == RootNorm || !is_inside(&N, RootNorm) {
			break;
		}
		match std::fs::symlink_metadata(verbatim(dir)) {
			Ok(M) => {
				if is_link_meta(&M) {
					return Some(Why::Link);
				}
				if M.file_attributes() & (attrs::HIDDEN | attrs::SYSTEM) != 0 {
					return Some(Why::Hidden);
				}
			}
			Err(_) => return Some(Why::Gone),
		}
		Cur = dir.parent();
	}
	None

}

fn ensure_dir(dir: &Path, Created: &mut Vec<PathBuf>) -> std::io::Result<()> {

	let mut Missing = Vec::new();
	let mut Cur = dir;
	loop {
		match std::fs::symlink_metadata(verbatim(Cur)) {
			Ok(M) => {
				if !M.is_dir() && Missing.is_empty() {
					return Err(std::io::Error::other(tx("Hedef bir klasör değil, aynı adlı bir dosya var")));
				}
				break;
			}
			Err(E) if E.kind() != std::io::ErrorKind::NotFound => return Err(E),
			Err(_) => {
				Missing.push(Cur.to_path_buf());
				match Cur.parent() {
					Some(P) if !P.as_os_str().is_empty() => Cur = P,
					_ => break,
				}
			}
		}
	}
	if Missing.is_empty() {
		return Ok(());
	}
	std::fs::create_dir_all(verbatim(dir))?;
	Created.extend(Missing.into_iter().rev());
	Ok(())

}

static TOKENS: AtomicU64 = AtomicU64::new(1);

pub fn run(Steps: &[Step], Opts: &RunOptions, Recycler: &dyn Recycler, Progress: &dyn Fn(usize, usize, &str), Cancel: &AtomicBool) -> Report {

	let mut Rep = Report { record: Record { token: TOKENS.fetch_add(1, Ordering::Relaxed), ..Record::default() }, ..Report::default() };
	let Take = Steps.len().min(Opts.cap);
	Rep.deferred_by_cap = Steps.len() - Take;
	let mut Bin: Vec<&Step> = Vec::new();
	for (I, St) in Steps[..Take].iter().enumerate() {
		if Cancel.load(Ordering::Relaxed) {
			Rep.cancelled = true;
			break;
		}
		let Name = St.source.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
		Progress(I, Take, &Name);
		if let Err(Why) = inspect(St, Opts) {
			Rep.skipped.push(Skip { path: St.source.clone(), why: Why });
			continue;
		}
		match &St.dest {
			Dest::Recycle => {
				if !Recycler.can_recycle(&St.source) {
					Rep.skipped.push(Skip { path: St.source.clone(), why: Why::NoRecycleBin });
				} else if !Recycler.bin_takes(&St.source) {
					Rep.skipped.push(Skip { path: St.source.clone(), why: Why::BinRefuses });
				} else {
					Bin.push(St);
				}
			}
			Dest::Move(dest) => match do_move(&St.source, dest, &mut Rep.record.created_dirs) {
				Ok(Done) => Rep.record.moves.push((St.source.clone(), Done)),
				Err(E) => Rep.failed.push(Failure { path: St.source.clone(), message: E }),
			},
		}
	}
	let mut Checked: Vec<&Step> = Vec::new();
	if !Rep.cancelled {
		for St in Bin {
			match inspect(St, Opts) {
				Ok(()) => Checked.push(St),
				Err(Why) => Rep.skipped.push(Skip { path: St.source.clone(), why: Why }),
			}
		}
	}
	let Bin = Checked;
	if !Bin.is_empty() && !Rep.cancelled {
		let Paths: Vec<PathBuf> = Bin.iter().map(|S| S.source.clone()).collect();
		Progress(Take, Take, "");
		match Recycler.recycle(&Paths) {
			Ok(Pairs) => {
				for P in &Paths {
					if !Pairs.iter().any(|(Orig, _)| norm(Orig) == norm(P)) {
						Rep.failed.push(Failure { path: P.clone(), message: tx("Geri Dönüşüm Kutusu'na gönderilemedi").to_string() });
					}
				}
				Rep.record.recycled = Pairs;
			}
			Err(E) => {
				for P in Paths {
					Rep.failed.push(Failure { path: P, message: format!("{E:#}") });
				}
			}
		}
	}
	Progress(Take, Take, "");
	Rep

}

fn do_move(Src: &Path, dest: &Path, Created: &mut Vec<PathBuf>) -> Result<PathBuf, String> {

	let MadeBefore = Created.len();
	let R = move_into(Src, dest, Created);
	if R.is_err() {
		for d in Created.drain(MadeBefore..).rev() {
			remove_empty_dir(&d);
		}
	}
	R

}

fn move_into(Src: &Path, dest: &Path, Created: &mut Vec<PathBuf>) -> Result<PathBuf, String> {

	if let Some(dir) = dest.parent() {
		ensure_dir(dir, Created).map_err(|E| format!("{}: {E}", tx("Hedef klasör oluşturulamadı")))?;
	}
	let dir = dest.parent().map(Path::to_path_buf).unwrap_or_default();
	let Name = dest.file_name().map(|N| N.to_string_lossy().into_owned()).unwrap_or_default();
	let mut Target = dest.to_path_buf();
	for N in 2..=60u32 {
		match move_no_replace(Src, &Target) {
			Ok(()) => return Ok(Target),
			Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => Target = dir.join(numbered_name(&Name, N)),
			Err(E) => return Err(E.to_string()),
		}
	}
	Err(tx("Hedefte aynı ad bulundu").to_string())

}

#[derive(Debug, Clone, Default)]
pub struct UndoReport {
	pub restored: usize,
	pub failed: Vec<Failure>,
}

pub fn undo_moves(Rec: &Record) -> UndoReport {

	let mut Out = UndoReport::default();
	for (From, To) in Rec.moves.iter().rev() {
		let Fail = |Out: &mut UndoReport, M: &'static str| Out.failed.push(Failure { path: To.clone(), message: M.to_string() });
		if std::fs::symlink_metadata(verbatim(To)).is_err() {
			Fail(&mut Out, tx("Dosya artık yok"));
			continue;
		}
		if std::fs::symlink_metadata(verbatim(From)).is_ok() {
			Fail(&mut Out, tx("Eski yeri başka bir dosya tutuyor"));
			continue;
		}
		if let Some(dir) = From.parent() {
			let _ = std::fs::create_dir_all(verbatim(dir));
		}
		match move_no_replace(To, From) {
			Ok(()) => Out.restored += 1,
			Err(E) => Out.failed.push(Failure { path: To.clone(), message: E.to_string() }),
		}
	}
	for d in Rec.created_dirs.iter().rev() {
		remove_empty_dir(d);
	}
	Out

}

pub fn redo_moves(Rec: &Record) -> UndoReport {

	let mut Out = UndoReport::default();
	let mut Created = Vec::new();
	for (From, To) in &Rec.moves {
		if std::fs::symlink_metadata(verbatim(From)).is_err() || std::fs::symlink_metadata(verbatim(To)).is_ok() {
			Out.failed.push(Failure { path: From.clone(), message: tx("Dosya taşınamadı").to_string() });
			continue;
		}
		let R = match To.parent() {
			Some(dir) => ensure_dir(dir, &mut Created).and_then(|_| move_no_replace(From, To)),
			None => move_no_replace(From, To),
		};
		match R {
			Ok(()) => Out.restored += 1,
			Err(E) => Out.failed.push(Failure { path: From.clone(), message: E.to_string() }),
		}
	}
	Out

}

fn fact_of_entry(dir: &Path, E: &Entry, classify: fn(&str) -> FileKind) -> FileFact {

	let path = dir.join(&*E.name);
	let mut F = FileFact::new(path.clone(), E.size, E.modified_ms, E.created_ms, classify(&E.ext));
	F.hidden = E.is_hidden() || E.is_system();
	if &*E.ext == "lnk" {
		F.link_target = crate::shortcut::resolve(&path).ok().map(|I| I.target).filter(|T| !T.as_os_str().is_empty());
	}
	F

}

pub fn scan(Root: &Path, Subfolders: bool, Classify: fn(&str) -> FileKind, Protected: &ProtectedPaths, Cancelled: &dyn Fn() -> bool) -> Vec<FileFact> {

	let mut Facts = Vec::new();
	let mut Stack: Vec<(PathBuf, u32)> = vec![(Root.to_path_buf(), 0)];
	while let Some((dir, Depth)) = Stack.pop() {
		if Cancelled() {
			break;
		}
		let mut Subdirs = Vec::new();
		let R = crate::list_dir(&dir, 4096, Cancelled, &mut |Batch| {
			for E in Batch {
				if E.is_dir() {
					if Subfolders && Depth < 24 && !E.is_hidden() && !E.is_system() && !entry_is_link(&dir, &E) {
						Subdirs.push(dir.join(&*E.name));
					}
				} else if !entry_is_link(&dir, &E) {
					Facts.push(fact_of_entry(&dir, &E, Classify));
				}
			}
		});
		if let Err(E) = R {
			log::debug!("organize scan {}: {E}", dir.display());
		}
		for d in Subdirs {
			if !Protected.is_app_file(&d) {
				Stack.push((d, Depth + 1));
			}
		}
	}
	Facts

}

pub fn facts_for_names(dir: &Path, Names: &[String], Classify: fn(&str) -> FileKind) -> Vec<FileFact> {

	let mut Out = Vec::new();
	for N in Names {
		if let Ok(Some(E)) = crate::stat_entry(dir, N)
			&& !E.is_dir()
			&& !entry_is_link(dir, &E)
		{
			Out.push(fact_of_entry(dir, &E, Classify));
		}
	}
	Out

}

pub fn facts_for_paths(Paths: &[PathBuf], Classify: fn(&str) -> FileKind) -> Vec<FileFact> {

	let mut Out = Vec::new();
	for P in Paths {
		let (Some(dir), Some(Name)) = (P.parent(), P.file_name()) else { continue };
		Out.extend(facts_for_names(dir, &[Name.to_string_lossy().into_owned()], Classify));
	}
	Out

}

pub fn folder_problem(Root: &Path) -> Option<String> {
	std::fs::read_dir(verbatim(Root)).err().map(|E| E.to_string())
}

pub fn exists(P: &Path) -> bool {
	std::fs::symlink_metadata(verbatim(P)).is_ok()
}

#[cfg(test)]
mod tests {
	use super::*;
	use fw_core::organize::{Action, Condition, Join, NameOp, PlanContext, Rule, plan};
	use std::cell::RefCell;

	fn classify(Ext: &str) -> FileKind {
		match Ext {
			"jpg" | "png" => FileKind::Image,
			"txt" | "pdf" => FileKind::Document,
			_ => FileKind::Other,
		}
	}

	struct Dir(PathBuf);
	impl Dir {
		fn new(Name: &str) -> Dir {

			let d = std::env::temp_dir().join(format!("fw-organize-{}-{Name}", std::process::id()));
			let _ = std::fs::remove_dir_all(&d);
			std::fs::create_dir_all(&d).unwrap();
			Dir(d)

		}
		fn p(&self, Rel: &str) -> PathBuf {
			self.0.join(Rel)
		}
		fn write(&self, Rel: &str, Body: &str) -> PathBuf {

			let P = self.p(Rel);
			std::fs::create_dir_all(P.parent().unwrap()).unwrap();
			std::fs::write(&P, Body).unwrap();
			P

		}
		fn old(&self, Rel: &str, Body: &str) -> PathBuf {

			let P = self.write(Rel, Body);
			let F = std::fs::OpenOptions::new().write(true).open(&P).unwrap();
			let T = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
			use std::os::windows::fs::FileTimesExt;
			F.set_times(std::fs::FileTimes::new().set_modified(T).set_accessed(T).set_created(T)).unwrap();
			P

		}
	}
	impl Drop for Dir {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(verbatim(&self.0));
		}
	}

	struct FakeBin {
		dir: PathBuf,
		sent: RefCell<Vec<PathBuf>>,
		fail: bool,
	}
	impl FakeBin {
		fn new(dir: &Dir) -> Self {
			FakeBin { dir: dir.p("$bin"), sent: RefCell::new(Vec::new()), fail: false }
		}
	}
	impl Recycler for FakeBin {
		fn can_recycle(&self, _: &Path) -> bool {
			true
		}
		fn recycle(&self, Paths: &[PathBuf]) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {

			anyhow::ensure!(!self.fail, "no bin");
			std::fs::create_dir_all(&self.dir)?;
			let mut Out = Vec::new();
			for (I, P) in Paths.iter().enumerate() {
				let To = self.dir.join(format!("{I}-{}", P.file_name().unwrap().to_string_lossy()));
				std::fs::rename(P, &To)?;
				self.sent.borrow_mut().push(P.clone());
				Out.push((P.clone(), To));
			}
			Ok(Out)

		}
	}

	fn now() -> i64 {
		time_ms(Ok(std::time::SystemTime::now()))
	}

	fn rule(dir: &Path, Name: &str, Conditions: Vec<Condition>, action: Action) -> Rule {
		Rule { id: 1, name: Name.into(), folder: dir.to_path_buf(), conditions: Conditions, action, ..Rule::default() }
	}

	fn ext(List: &[&str]) -> Condition {
		Condition::Extension { list: List.iter().map(|S| S.to_string()).collect() }
	}

	fn make_plan(Rules: &[Rule], Root: &Path, Subfolders: bool) -> fw_core::organize::Plan {

		let Protected = ProtectedPaths::default();
		let Facts = scan(Root, Subfolders, classify, &Protected, &|| false);
		let Ex = |P: &Path| exists(P);
		let Ctx = PlanContext::new(now(), classify, &Ex, &Protected);
		plan(Rules, &Facts, &Ctx)

	}

	fn go(Steps: &[Step], Opts: &RunOptions, Bin: &dyn Recycler) -> Report {
		run(Steps, Opts, Bin, &|_, _, _| {}, &AtomicBool::new(false))
	}

	fn names(dir: &Path) -> Vec<String> {

		let mut V: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|E| E.file_name().to_string_lossy().into_owned()).collect();
		V.sort();
		V

	}

	#[test]
	fn files_move_and_the_destination_folders_are_made() {

		let d = Dir::new("move");
		d.write("a.jpg", "A");
		d.write("b.JPG", "B");
		d.write("c.txt", "C");
		let R = rule(&d.p(""), "resimler", vec![ext(&["jpg"])], Action::MoveToTemplate { template: format!(r"{}\Resimler\{{kind}}\{{ext}}", d.p("hedef").display()) });
		let P = make_plan(&[R], &d.0, false);
		assert_eq!(P.steps.len(), 2, "{P:?}");
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert!(Rep.failed.is_empty() && Rep.skipped.is_empty(), "{Rep:?}");
		assert_eq!(Rep.record.moves.len(), 2);
		assert_eq!(std::fs::read_to_string(d.p(r"hedef\Resimler\Images\jpg\a.jpg")).unwrap(), "A");
		assert_eq!(std::fs::read_to_string(d.p(r"hedef\Resimler\Images\JPG\b.JPG")).unwrap(), "B");
		assert_eq!(names(&d.0), ["c.txt", "hedef"]);
		let Made: Vec<String> = Rep.record.created_dirs.iter().map(|P| P.strip_prefix(&d.0).unwrap().to_string_lossy().into_owned()).collect();
		assert_eq!(Made, ["hedef", r"hedef\Resimler", r"hedef\Resimler\Images", r"hedef\Resimler\Images\jpg"]);

	}

	#[test]
	fn a_taken_name_is_numbered_never_overwritten() {

		let d = Dir::new("clash");
		d.write("a.txt", "yeni");
		d.write(r"hedef\a.txt", "eski");
		d.write(r"hedef\a (2).txt", "eski2");
		let R = rule(&d.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: d.p("hedef") });
		let P = make_plan(&[R], &d.0, false);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert_eq!(Rep.record.moves, [(d.p("a.txt"), d.p(r"hedef\a (3).txt"))]);
		assert_eq!(std::fs::read_to_string(d.p(r"hedef\a.txt")).unwrap(), "eski");
		assert_eq!(std::fs::read_to_string(d.p(r"hedef\a (2).txt")).unwrap(), "eski2");
		assert_eq!(std::fs::read_to_string(d.p(r"hedef\a (3).txt")).unwrap(), "yeni");

	}

	#[test]
	fn a_name_taken_after_the_plan_is_numbered_when_the_step_runs() {

		let d = Dir::new("late-clash");
		d.write("a.txt", "yeni");
		let R = rule(&d.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: d.p("hedef") });
		let P = make_plan(&[R], &d.0, false);
		assert_eq!(P.steps[0].dest, Dest::Move(d.p(r"hedef\a.txt")));
		d.write(r"hedef\a.txt", "baska");
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert_eq!(std::fs::read_to_string(d.p(r"hedef\a.txt")).unwrap(), "baska");
		assert_eq!(std::fs::read_to_string(d.p(r"hedef\a (2).txt")).unwrap(), "yeni");
		assert_eq!(Rep.record.moves[0].1, d.p(r"hedef\a (2).txt"));

	}

	#[test]
	fn clashes_inside_one_plan_are_numbered() {

		let d = Dir::new("plan-clash");
		d.write(r"x\a.txt", "1");
		d.write(r"y\a.txt", "2");
		d.write(r"z\a.txt", "3");
		let mut R = rule(&d.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: PathBuf::from("hedef") });
		R.subfolders = true;
		let P = make_plan(std::slice::from_ref(&R), &d.0, true);
		assert!(P.steps.is_empty() && P.loops.len() == 1);
		let Out = Dir::new("plan-clash-out");
		R.action = Action::MoveTo { folder: Out.p("hedef") };
		let P = make_plan(&[R], &d.0, true);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert!(Rep.failed.is_empty(), "{Rep:?}");
		assert_eq!(names(&Out.p("hedef")), ["a (2).txt", "a (3).txt", "a.txt"]);

	}

	#[test]
	fn what_must_not_be_touched_is_skipped_when_the_step_runs() {

		let d = Dir::new("skip");
		let Hidden = d.write("gizli.txt", "x");
		let Sys = d.write("sistem.txt", "x");
		let Part = d.write("film.mp4.crdownload", "x");
		let IsOk = d.write("iyi.txt", "x");
		let Locked = d.write("kilitli.txt", "x");
		let Folder = d.p("klasor.txt");
		std::fs::create_dir_all(&Folder).unwrap();
		let Set = |P: &Path, a: u32| {
			use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
			let W = wide(P);
			unsafe { SetFileAttributesW(PCWSTR(W.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(a)).unwrap() };
		};
		Set(&Hidden, attrs::HIDDEN);
		Set(&Sys, attrs::SYSTEM);
		let _writer = std::fs::OpenOptions::new().write(true).share_mode(1 | 2 | 4).open(&Locked).unwrap();
		let step = |P: &PathBuf| Step {
			source: P.clone(),
			dest: Dest::Move(d.p("hedef").join(P.file_name().unwrap())),
			rule_id: 1,
			rule_name: "r".into(),
			root: d.0.clone(),
			subfolders: false,
			size: 0,
			modified_ms: 0,
		};
		let Outside = Dir::new("skip-outside");
		let Stray = Outside.write("disarida.txt", "x");
		let Steps: Vec<Step> = [&Hidden, &Sys, &Part, &IsOk, &Locked, &Folder, &Stray, &d.p("yok.txt")].iter().map(|P| step(P)).collect();
		let Rep = go(&Steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		let Why: Vec<(String, Why)> = Rep.skipped.iter().map(|S| (S.path.file_name().unwrap().to_string_lossy().into_owned(), S.why)).collect();
		assert_eq!(
			Why,
			[
				("gizli.txt".to_string(), Why::Hidden),
				("sistem.txt".to_string(), Why::Hidden),
				("film.mp4.crdownload".to_string(), Why::Partial),
				("kilitli.txt".to_string(), Why::InUse),
				("klasor.txt".to_string(), Why::NotAFile),
				("disarida.txt".to_string(), Why::OutsideRoot),
				("yok.txt".to_string(), Why::Gone),
			]
		);
		assert_eq!(Rep.record.moves.len(), 1);
		assert!(!IsOk.exists() && d.p(r"hedef\iyi.txt").exists());
		assert!(Hidden.exists() && Sys.exists() && Part.exists() && Locked.exists() && Stray.exists());
		assert!(Rep.failed.is_empty());

	}

	#[test]
	fn an_automatic_run_waits_for_files_that_just_changed() {

		let d = Dir::new("young");
		let Fresh = d.write("yeni.txt", "x");
		let Old = d.old("eski.txt", "x");
		let R = rule(&d.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: d.p("hedef") });
		let P = make_plan(&[R], &d.0, false);
		assert_eq!(P.steps.len(), 2);
		let Rep = go(&P.steps, &RunOptions::automatic(now()), &FakeBin::new(&d));
		assert_eq!(Rep.record.moves.len(), 1);
		assert!(!Old.exists() && Fresh.exists());
		assert_eq!(Rep.skipped, [Skip { path: Fresh.clone(), why: Why::TooYoung }]);
		assert_eq!(Rep.retry_later(), [Fresh.clone()]);
		let P = make_plan(&[rule(&d.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: d.p("hedef") })], &d.0, false);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert_eq!(Rep.record.moves.len(), 1);
		let D2 = Dir::new("young2");
		let Fresh = D2.write("yeni.txt", "x");
		let R = rule(&D2.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: D2.p("hedef") });
		let P = make_plan(&[R], &D2.0, false);
		let Rep = go(&P.steps, &RunOptions::automatic(now() + 11_000), &FakeBin::new(&D2));
		assert_eq!(Rep.record.moves.len(), 1);
		assert!(!Fresh.exists());

	}

	#[test]
	fn at_most_the_cap_per_run_the_rest_waits() {

		let d = Dir::new("cap");
		for I in 0..520 {
			d.old(&format!("f{I:03}.txt"), "x");
		}
		let R = rule(&d.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: d.p("hedef") });
		let P = make_plan(std::slice::from_ref(&R), &d.0, false);
		assert_eq!(P.steps.len(), 520);
		let Rep = go(&P.steps, &RunOptions::automatic(now()), &FakeBin::new(&d));
		assert_eq!(Rep.record.moves.len(), AUTO_CAP);
		assert_eq!(Rep.deferred_by_cap, 20);
		assert_eq!(std::fs::read_dir(d.p("hedef")).unwrap().count(), 500);
		let P = make_plan(&[R], &d.0, false);
		assert_eq!(P.steps.len(), 20);
		let Rep = go(&P.steps, &RunOptions::automatic(now()), &FakeBin::new(&d));
		assert_eq!((Rep.record.moves.len(), Rep.deferred_by_cap), (20, 0));
		let D2 = Dir::new("cap2");
		for I in 0..520 {
			D2.write(&format!("f{I:03}.txt"), "x");
		}
		let R = rule(&D2.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: D2.p("hedef") });
		let P = make_plan(&[R], &D2.0, false);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&D2));
		assert_eq!(Rep.record.moves.len(), 520);

	}

	#[test]
	fn one_failure_does_not_stop_the_others() {

		let d = Dir::new("fail");
		d.write("a.txt", "1");
		d.write("b.txt", "2");
		d.write("c.txt", "3");
		let R = rule(
			&d.p(""),
			"r",
			vec![ext(&["txt"])],
			Action::MoveToTemplate { template: format!(r"{}\{{name}}", d.p("hedef").display()) },
		);
		d.write("hedef", "ben bir dosyayım");
		let P = make_plan(&[R], &d.0, false);
		assert_eq!(P.steps.len(), 3);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert_eq!(Rep.failed.len(), 3, "the folder cannot be made for any of them");
		assert!(Rep.failed.iter().all(|f| !f.message.is_empty()));
		std::fs::remove_file(d.p("hedef")).unwrap();
		d.write(r"hedef\b", "ben de bir dosyayım");
		let R = rule(
			&d.p(""),
			"r",
			vec![ext(&["txt"])],
			Action::MoveToTemplate { template: format!(r"{}\{{name}}", d.p("hedef").display()) },
		);
		let P = make_plan(&[R], &d.0, false);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert_eq!(Rep.failed.len(), 1);
		assert_eq!(Rep.failed[0].path, d.p("b.txt"));
		assert_eq!(Rep.record.moves.len(), 2);
		assert!(d.p("b.txt").exists() && !d.p("a.txt").exists() && !d.p("c.txt").exists());

	}

	#[test]
	fn recycling_goes_through_the_bin_only() {

		let d = Dir::new("bin");
		d.write("a.tmpx", "1");
		d.write("b.tmpx", "2");
		d.write("c.txt", "3");
		let R = rule(&d.p(""), "çöp", vec![ext(&["tmpx"])], Action::Recycle);
		let P = make_plan(&[R], &d.0, false);
		let Bin = FakeBin::new(&d);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &Bin);
		assert_eq!(Rep.record.recycled.len(), 2);
		assert_eq!(Bin.sent.borrow().len(), 2);
		assert!(!d.p("a.tmpx").exists() && !d.p("b.tmpx").exists() && d.p("c.txt").exists());
		let D2 = Dir::new("bin2");
		D2.write("a.tmpx", "1");
		let R = rule(&D2.p(""), "çöp", vec![ext(&["tmpx"])], Action::Recycle);
		let P = make_plan(&[R], &D2.0, false);
		let mut Bin = FakeBin::new(&D2);
		Bin.fail = true;
		let Rep = go(&P.steps, &RunOptions::manual(now()), &Bin);
		assert_eq!(Rep.failed.len(), 1);
		assert!(D2.p("a.tmpx").exists());
		struct NoBin;
		impl Recycler for NoBin {
			fn can_recycle(&self, _: &Path) -> bool {
				false
			}
			fn recycle(&self, _: &[PathBuf]) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {
				panic!("must not be asked")
			}
		}
		let Rep = go(&P.steps, &RunOptions::manual(now()), &NoBin);
		assert_eq!(Rep.skipped, [Skip { path: D2.p("a.tmpx"), why: Why::NoRecycleBin }]);
		assert!(D2.p("a.tmpx").exists());

	}

	#[test]
	fn this_file_cannot_delete_for_good() {

		let Src = include_str!("organize.rs");
		let Code = Src.split("#[cfg(test)]").next().unwrap();
		for Forbidden in ["remove_dir_all", "fastdelete", "DeleteFile", "delete_permanent", "delete_tracked(paths, true", "permanent: true"] {
			assert!(!Code.contains(Forbidden), "found {Forbidden}");
		}
		assert_eq!(Code.matches("remove_dir(").count(), 1);
		assert_eq!(Code.matches("remove_file(").count(), 2);
		assert!(Code.contains("fn remove_source(") && Code.contains("fn remove_own_file("));
		assert!(Code.contains("delete_tracked(Paths, false"));

	}

	#[test]
	fn one_undo_puts_the_whole_run_back() {

		let d = Dir::new("undo");
		d.write("a.jpg", "A");
		d.write("b.jpg", "B");
		d.write("c.pdf", "C");
		d.write("d.tmpx", "D");
		let Rules = [
			rule(&d.p(""), "resimler", vec![ext(&["jpg"])], Action::MoveToTemplate { template: format!(r"{}\Arşiv\{{ext}}", d.p("hedef").display()) }),
			Rule { id: 2, ..rule(&d.p(""), "pdf", vec![Condition::Name { op: NameOp::StartsWith, text: "c".into() }], Action::Rename { template: "yeni {name}.{ext}".into() }) },
			Rule { id: 3, ..rule(&d.p(""), "çöp", vec![ext(&["tmpx"])], Action::Recycle) },
		];
		let Before = names(&d.0);
		let P = make_plan(&Rules, &d.0, false);
		let Bin = FakeBin::new(&d);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &Bin);
		assert_eq!((Rep.record.moves.len(), Rep.record.recycled.len()), (3, 1), "{Rep:?}");
		assert!(Rep.failed.is_empty());
		assert_eq!(std::fs::read_to_string(d.p("yeni c.pdf")).unwrap(), "C");
		let U = undo_moves(&Rep.record);
		assert_eq!((U.restored, U.failed.len()), (3, 0), "{U:?}");
		assert_eq!(std::fs::read_to_string(d.p("a.jpg")).unwrap(), "A");
		assert_eq!(std::fs::read_to_string(d.p("b.jpg")).unwrap(), "B");
		assert_eq!(std::fs::read_to_string(d.p("c.pdf")).unwrap(), "C");
		assert!(!d.p("hedef").exists(), "the folders the run made are removed");
		assert_eq!(Rep.record.recycled.len(), 1);
		assert!(Rep.record.recycled[0].1.exists());
		let mut NowNames = names(&d.0);
		NowNames.retain(|N| N != "$bin");
		let mut Want = Before.clone();
		Want.retain(|N| N != "d.tmpx");
		assert_eq!(NowNames, Want);
		let R = redo_moves(&Rep.record);
		assert_eq!((R.restored, R.failed.len()), (3, 0), "{R:?}");
		assert!(d.p(r"hedef\Arşiv\jpg\a.jpg").exists() && d.p("yeni c.pdf").exists());

	}

	#[test]
	fn undo_leaves_what_it_cannot_put_back_and_says_so() {

		let d = Dir::new("undo-conflict");
		d.write("a.txt", "A");
		d.write("b.txt", "B");
		let R = rule(&d.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: d.p("hedef") });
		let P = make_plan(&[R], &d.0, false);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert_eq!(Rep.record.moves.len(), 2);
		d.write("a.txt", "YENİ");
		std::fs::remove_file(d.p(r"hedef\b.txt")).unwrap();
		let U = undo_moves(&Rep.record);
		assert_eq!(U.restored, 0);
		assert_eq!(U.failed.len(), 2);
		assert_eq!(std::fs::read_to_string(d.p("a.txt")).unwrap(), "YENİ");
		assert!(d.p(r"hedef\a.txt").exists(), "kept, not lost");
		assert!(d.p("hedef").exists());

	}

	#[test]
	fn scan_lists_files_below_when_asked_and_skips_hidden_folders() {

		let d = Dir::new("scan");
		d.write("a.txt", "1");
		d.write(r"alt\b.txt", "2");
		d.write(r"alt\derin\c.txt", "3");
		d.write(r"gizli\d.txt", "4");
		let W = wide(d.p("gizli"));
		unsafe {
			windows::Win32::Storage::FileSystem::SetFileAttributesW(PCWSTR(W.as_ptr()), windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(attrs::HIDDEN)).unwrap();
		}
		let Protected = ProtectedPaths::default();
		let Flat = scan(&d.0, false, classify, &Protected, &|| false);
		assert_eq!(Flat.len(), 1);
		let mut Deep: Vec<String> = scan(&d.0, true, classify, &Protected, &|| false).iter().map(|F| F.name.clone()).collect();
		Deep.sort();
		assert_eq!(Deep, ["a.txt", "b.txt", "c.txt"]);
		let some = facts_for_names(&d.0, &["a.txt".to_string(), "yok.txt".to_string(), "alt".to_string()], classify);
		assert_eq!(some.len(), 1);
		assert_eq!(some[0].name, "a.txt");
		assert_eq!(some[0].size, 1);
		assert!(some[0].modified_ms > 0 && some[0].created_ms > 0);
		let ByPath = facts_for_paths(&[d.p(r"alt\derin\c.txt")], classify);
		assert_eq!(ByPath.len(), 1);
		let mut Protected = ProtectedPaths::default();
		Protected.app_dirs.push(d.p("alt"));
		let mut Deep: Vec<String> = scan(&d.0, true, classify, &Protected, &|| false).iter().map(|F| F.name.clone()).collect();
		Deep.sort();
		assert_eq!(Deep, ["a.txt"]);

	}

	fn hold_open_without_delete_share(P: &Path) -> std::fs::File {
		std::fs::OpenOptions::new().read(true).share_mode(1).open(P).unwrap()
	}

	#[test]
	fn a_failed_move_leaves_no_empty_folders_behind() {

		let d = Dir::new("fail-dirs");
		let a = d.write("a.txt", "1");
		let R = rule(&d.p(""), "r", vec![ext(&["txt"])], Action::MoveToTemplate { template: format!(r"{}\yeni\{{ext}}", d.p("hedef").display()) });
		let P = make_plan(&[R], &d.0, false);
		let _holder = hold_open_without_delete_share(&a);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert_eq!(Rep.failed.len(), 1, "{Rep:?}");
		assert!(a.exists());
		assert!(!d.p("hedef").exists(), "the folders made for the move that failed are gone again");
		assert!(Rep.record.created_dirs.is_empty());

	}

	#[test]
	fn a_hidden_or_linked_folder_on_the_way_puts_a_file_out_of_bounds() {

		let d = Dir::new("ancestors");
		let Inner = d.write(r"gizli\derin\x.txt", "x");
		let Plain = d.write(r"acik\y.txt", "y");
		let W = wide(d.p("gizli"));
		unsafe {
			windows::Win32::Storage::FileSystem::SetFileAttributesW(PCWSTR(W.as_ptr()), windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(attrs::HIDDEN)).unwrap();
		}
		let Elsewhere = Dir::new("ancestors-elsewhere");
		let Through = Elsewhere.write("z.txt", "z");
		let Junction = d.p("kisayol");
		let IsOk = std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&Junction).arg(&Elsewhere.0).stdout(std::process::Stdio::null()).status().is_ok_and(|S| S.success());
		assert!(IsOk, "mklink /J (a junction needs no privilege) failed");
		let step = |P: &Path| Step {
			source: P.to_path_buf(),
			dest: Dest::Move(d.p("hedef").join(P.file_name().unwrap())),
			rule_id: 1,
			rule_name: "r".into(),
			root: d.0.clone(),
			subfolders: true,
			size: 0,
			modified_ms: 0,
		};
		let Steps = vec![step(&Inner), step(&Plain), step(&Junction.join("z.txt"))];
		let Rep = go(&Steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert_eq!(Rep.record.moves.len(), 1, "{Rep:?}");
		assert!(Rep.skipped.contains(&Skip { path: Inner.clone(), why: Why::Hidden }));
		assert!(Inner.exists());
		assert!(Rep.skipped.contains(&Skip { path: Junction.join("z.txt"), why: Why::Link }));
		assert!(Through.exists());
		let Seen: Vec<String> = scan(&d.0, true, classify, &ProtectedPaths::default(), &|| false).iter().map(|F| F.name.clone()).collect();
		assert!(!Seen.contains(&"z.txt".to_string()), "{Seen:?}");
		std::fs::remove_dir(&Junction).unwrap();

	}

	#[test]
	fn a_reparse_point_that_is_not_a_link_is_an_ordinary_file() {

		let d = Dir::new("plain");
		let F = d.write("a.txt", "1");
		let M = std::fs::symlink_metadata(&F).unwrap();
		assert!(!is_link_meta(&M));
		let E = Entry::new("a.txt", fw_core::entry::EntryKind::File, 1, 0, 0, attrs::REPARSE_POINT);
		assert!(E.is_symlink());
		assert!(!entry_is_link(&d.0, &E));
		let Gone = Entry::new("yok.txt", fw_core::entry::EntryKind::File, 1, 0, 0, attrs::REPARSE_POINT);
		assert!(entry_is_link(&d.0, &Gone));
		let Plain = Entry::new("a.txt", fw_core::entry::EntryKind::File, 1, 0, 0, 0);
		assert!(!entry_is_link(&d.0, &Plain));

	}

	#[test]
	fn a_file_that_is_not_the_planned_one_any_more_stays() {

		let d = Dir::new("changed");
		let a = d.old("a.txt", "kisa");
		let b = d.old("b.txt", "kisa");
		let R = rule(&d.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: d.p("hedef") });
		let P = make_plan(&[R], &d.0, false);
		assert_eq!(P.steps.len(), 2);
		assert!(P.steps.iter().all(|s| s.modified_ms > 0 && s.size == 4));
		std::fs::write(&a, "cok daha uzun bir icerik").unwrap();
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert_eq!(Rep.skipped, [Skip { path: a.clone(), why: Why::Changed }]);
		assert_eq!(Rep.record.moves.len(), 1);
		assert!(a.exists() && !b.exists());
		let D2 = Dir::new("changed-bin");
		let c = D2.write("c.tmpx", "1");
		let R = rule(&D2.p(""), "çöp", vec![ext(&["tmpx"])], Action::Recycle);
		let P = make_plan(&[R], &D2.0, false);
		std::fs::write(&c, "iki baytlik degil").unwrap();
		let Bin = FakeBin::new(&D2);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &Bin);
		assert_eq!(Rep.skipped, [Skip { path: c.clone(), why: Why::Changed }]);
		assert!(Bin.sent.borrow().is_empty() && c.exists());

	}

	#[test]
	fn the_bin_must_be_able_to_take_the_file_or_it_stays() {

		let On = BinSettings { disabled: false, max_bytes: Some(100 << 20), drive_bytes: 1 << 40 };
		assert!(bin_accepts(On, 100 << 20));
		assert!(!bin_accepts(On, (100 << 20) + 1), "bigger than the bin");
		assert!(!bin_accepts(BinSettings { disabled: true, ..On }, 1), "the bin is off for this drive");
		let Dflt = BinSettings { disabled: false, max_bytes: None, drive_bytes: 1000 };
		assert!(bin_accepts(Dflt, 100) && !bin_accepts(Dflt, 101));
		assert!(bin_accepts(BinSettings::default(), u64::MAX), "nothing is known: the drive check decides alone");
		struct Refuses;
		impl Recycler for Refuses {
			fn can_recycle(&self, _: &Path) -> bool {
				true
			}
			fn bin_takes(&self, _: &Path) -> bool {
				false
			}
			fn recycle(&self, _: &[PathBuf]) -> anyhow::Result<Vec<(PathBuf, PathBuf)>> {
				panic!("must not be asked")
			}
		}
		let d = Dir::new("bin-refuses");
		d.write("a.tmpx", "1");
		let R = rule(&d.p(""), "çöp", vec![ext(&["tmpx"])], Action::Recycle);
		let P = make_plan(&[R], &d.0, false);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &Refuses);
		assert_eq!(Rep.skipped, [Skip { path: d.p("a.tmpx"), why: Why::BinRefuses }]);
		assert!(d.p("a.tmpx").exists());
		let S = bin_settings(&d.0);
		assert!(S.drive_bytes > 0, "{S:?}");

	}

	#[test]
	fn a_move_to_another_drive_never_leaves_a_half_or_a_second_copy() {

		let d = Dir::new("xcopy");
		let a = d.write("a.txt", "icerik");
		let Target = d.p(r"hedef\a.txt");
		std::fs::create_dir_all(d.p("hedef")).unwrap();
		copy_then_remove(&a, &Target).unwrap();
		assert!(!a.exists());
		assert_eq!(std::fs::read_to_string(&Target).unwrap(), "icerik");
		assert_eq!(names(&d.p("hedef")), ["a.txt"], "no temporary file is left");
		let b = d.write("b.txt", "yeni");
		d.write(r"hedef\b.txt", "eski");
		let E = copy_then_remove(&b, &d.p(r"hedef\b.txt")).unwrap_err();
		assert_eq!(E.kind(), std::io::ErrorKind::AlreadyExists);
		assert_eq!(std::fs::read_to_string(d.p(r"hedef\b.txt")).unwrap(), "eski");
		assert!(b.exists());
		let c = d.write("c.txt", "uc");
		let _holder = hold_open_without_delete_share(&c);
		assert!(copy_then_remove(&c, &d.p(r"hedef\c.txt")).is_err());
		assert!(c.exists());
		assert_eq!(names(&d.p("hedef")), ["a.txt", "b.txt"]);

	}

	#[test]
	fn a_folder_that_cannot_be_listed_says_why() {

		let d = Dir::new("problem");
		assert_eq!(folder_problem(&d.0), None);
		assert!(folder_problem(&d.p("yok")).is_some());
		let F = d.write("a.txt", "x");
		assert!(folder_problem(&F).is_some());

	}

	#[test]
	fn a_cancelled_run_stops_between_steps() {

		let d = Dir::new("cancel");
		for I in 0..5 {
			d.write(&format!("f{I}.txt"), "x");
		}
		let R = rule(&d.p(""), "r", vec![ext(&["txt"])], Action::MoveTo { folder: d.p("hedef") });
		let P = make_plan(&[R], &d.0, false);
		let Cancel = AtomicBool::new(false);
		let N = std::cell::Cell::new(0);
		let Rep = run(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d), &|_, _, _| {
			N.set(N.get() + 1);
			if N.get() == 3 {
				Cancel.store(true, Ordering::Relaxed);
			}
		}, &Cancel);
		assert!(Rep.cancelled);
		assert_eq!(Rep.record.moves.len(), 3);
		assert_eq!(undo_moves(&Rep.record).restored, 3);

	}

	#[test]
	fn names_with_a_trailing_dot_or_space_are_found_where_they_are() {

		let d = Dir::new("dots");
		let Weird = verbatim(&d.p("garip. "));
		std::fs::write(&Weird, "x").unwrap();
		let Facts = scan(&d.0, false, classify, &ProtectedPaths::default(), &|| false);
		assert_eq!(Facts.len(), 1);
		assert_eq!(Facts[0].name, "garip. ");
		let R = rule(&d.p(""), "r", vec![], Action::MoveTo { folder: d.p("hedef") });
		let Ex = |P: &Path| exists(P);
		let Protected = ProtectedPaths::default();
		let Ctx = PlanContext::new(now(), classify, &Ex, &Protected);
		let P = plan(&[R], &Facts, &Ctx);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert!(Rep.failed.is_empty() && Rep.skipped.is_empty(), "{Rep:?}");
		assert!(exists(&d.p("hedef").join("garip. ")));
		assert!(!exists(&d.p("garip. ")));

	}

	#[test]
	fn the_plan_and_the_runner_agree_on_rules_with_any() {

		let d = Dir::new("any");
		d.write("a.jpg", "1");
		d.write("rapor-final.docx", "2");
		d.write("c.bin", "3");
		let mut R = rule(&d.p(""), "r", vec![ext(&["jpg"]), Condition::Name { op: NameOp::StartsWith, text: "RAPOR".into() }], Action::MoveTo { folder: d.p("hedef") });
		R.join = Join::Any;
		let P = make_plan(&[R], &d.0, false);
		let Rep = go(&P.steps, &RunOptions::manual(now()), &FakeBin::new(&d));
		assert_eq!(Rep.record.moves.len(), 2);
		assert_eq!(names(&d.0), ["c.bin", "hedef"]);

	}
}

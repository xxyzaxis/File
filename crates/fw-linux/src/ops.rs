use std::collections::HashSet;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::fastcopy::{Conflict, Resolve};
use crate::fileops::{Tracker, Transfer};

#[derive(Default)]
struct Totals {
	items: u32,
	bytes: u64,
}

fn measure(P: &Path, T: &mut Totals) {

	let Ok(Md) = std::fs::symlink_metadata(P) else { return };
	if Md.is_dir() {
		T.items += 1;
		if let Ok(Rd) = std::fs::read_dir(P) {
			for E in Rd.flatten() {
				measure(&E.path(), T);
			}
		}
	} else {
		T.items += 1;
		T.bytes += Md.len();
	}

}

struct Run<'a> {
	tracker: &'a Tracker,
	done_items: u32,
	total_items: u32,
	done_bytes: u64,
	total_bytes: u64,
	last_report: Option<std::time::Instant>,
	errors: Vec<String>,
}

impl Run<'_> {
	fn cancelled(&self) -> bool {

		while self.tracker.paused.load(Ordering::Relaxed) && !self.tracker.cancel.load(Ordering::Relaxed) {
			std::thread::sleep(Duration::from_millis(100));
		}
		self.tracker.cancel.load(Ordering::Relaxed)

	}
	fn step(&mut self, Name: &Path) {

		self.done_items = (self.done_items + 1).min(self.total_items.max(1));
		self.last_report = Some(std::time::Instant::now());
		let Label = Name.file_name().map(|N| N.to_string_lossy().into_owned());
		(self.tracker.on_progress)(self.total_items.max(1), self.done_items, Label);

	}
	fn add_bytes(&mut self, N: u64) {

		self.done_bytes += N;
		self.tracker.bytes.set(self.done_bytes, self.total_bytes);

	}
	fn add_chunk(&mut self, N: u64, Name: &Path) {

		self.add_bytes(N);
		if self.last_report.is_none_or(|T| T.elapsed() >= Duration::from_millis(50)) {
			self.last_report = Some(std::time::Instant::now());
			let Label = Name.file_name().map(|N| N.to_string_lossy().into_owned());
			(self.tracker.on_progress)(self.total_items.max(1), self.done_items, Label);
		}

	}
	fn drop_bytes(&mut self, N: u64) {

		self.total_bytes = self.total_bytes.saturating_sub(N).max(self.done_bytes);
		self.tracker.bytes.set(self.done_bytes, self.total_bytes);

	}
	fn fail(&mut self, P: &Path, E: &std::io::Error) {

		self.tracker.failures.lock().unwrap().push((E.raw_os_error().unwrap_or(-1), Some(P.to_path_buf())));
		self.errors.push(format!("{}: {E}", P.display()));

	}
}

fn keep_both_name(Dir: &Path, Name: &str, IsDir: bool) -> PathBuf {
	free_name(Dir, Name, IsDir, &HashSet::new())
}

fn free_name(Dir: &Path, Name: &str, IsDir: bool, Taken: &HashSet<&Path>) -> PathBuf {

	let (Stem, Ext) = if IsDir { (Name, "") } else { split_ext(Name) };
	for N in 2..100_000 {
		let Candidate = if Ext.is_empty() { format!("{Stem} ({N})") } else { format!("{Stem} ({N}).{Ext}") };
		let P = Dir.join(Candidate);
		if std::fs::symlink_metadata(&P).is_err() && !Taken.contains(P.as_path()) {
			return P;
		}
	}
	Dir.join(Name)

}

fn split_ext(Name: &str) -> (&str, &str) {
	match Name.rfind('.') {
		Some(I) if I > 0 => (&Name[..I], &Name[I + 1..]),
		_ => (Name, ""),
	}
}

fn exists(P: &Path) -> bool {
	std::fs::symlink_metadata(P).is_ok()
}

fn check_arrival(Src: &Path, Dst: &mut PathBuf, Replace: Option<(u64, u64)>) -> std::io::Result<()> {

	let Md = match std::fs::symlink_metadata(&*Dst) {
		Ok(Md) => Md,
		Err(E) if E.kind() == std::io::ErrorKind::NotFound => return Ok(()),
		Err(E) => return Err(E),
	};
	if Replace == Some((Md.dev(), Md.ino())) {
		return Ok(());
	}
	let Name = Dst.file_name().unwrap_or_default().to_string_lossy();
	let Next = keep_both_name(Dst.parent().unwrap_or(Path::new(".")), &Name, Src.is_dir());
	if Next == *Dst {
		return Err(std::io::ErrorKind::AlreadyExists.into());
	}
	*Dst = Next;
	Ok(())

}

fn copy_file(Src: &Path, Dst: &Path, Run: &mut Run) -> std::io::Result<bool> {

	let Md = std::fs::symlink_metadata(Src)?;
	if Md.file_type().is_symlink() {
		let Target = std::fs::read_link(Src)?;
		if exists(Dst) {
			std::fs::remove_file(Dst)?;
		}
		std::os::unix::fs::symlink(Target, Dst)?;
		return Ok(true);
	}
	let mut From = std::fs::File::open(Src)?;
	let Tmp = Dst.with_file_name(format!(".{}.fw-part", Dst.file_name().unwrap_or_default().to_string_lossy()));
	let mut To = std::fs::OpenOptions::new().write(true).create(true).truncate(true).open(&Tmp)?;
	let mut Buf = vec![0u8; 1 << 20];
	let Limit = Run.tracker.limit.load(Ordering::Relaxed);
	let Started = std::time::Instant::now();
	let mut Copied: u64 = 0;
	loop {
		if Run.cancelled() {
			drop(To);
			let _ = std::fs::remove_file(&Tmp);
			return Ok(false);
		}
		let N = From.read(&mut Buf)?;
		if N == 0 {
			break;
		}
		To.write_all(&Buf[..N])?;
		Copied += N as u64;
		Run.add_chunk(N as u64, Src);
		if Limit > 0 {
			let Should = Duration::from_secs_f64(Copied as f64 / Limit as f64);
			if let Some(Wait) = Should.checked_sub(Started.elapsed()) {
				std::thread::sleep(Wait);
			}
		}
	}
	To.set_permissions(std::fs::Permissions::from_mode(Md.mode() & 0o7777))?;
	if let (Ok(A), Ok(M)) = (Md.accessed(), Md.modified()) {
		let _ = To.set_times(std::fs::FileTimes::new().set_accessed(A).set_modified(M));
	}
	To.sync_all().ok();
	drop(To);
	std::fs::rename(&Tmp, Dst)?;
	Ok(true)

}

fn copy_tree(Src: &Path, Dst: &Path, Run: &mut Run) -> bool {

	if Run.cancelled() {
		return false;
	}
	let Md = match std::fs::symlink_metadata(Src) {
		Ok(M) => M,
		Err(E) => {
			Run.fail(Src, &E);
			return true;
		}
	};
	if Md.is_dir() {
		let Merging = Dst.is_dir();
		if !Merging {
			if exists(Dst) {
				if let Err(E) = std::fs::remove_file(Dst) {
					Run.fail(Dst, &E);
					return true;
				}
			}
			if let Err(E) = std::fs::create_dir(Dst) {
				Run.fail(Dst, &E);
				return true;
			}
		}
		Run.step(Src);
		let Entries: Vec<_> = match std::fs::read_dir(Src) {
			Ok(Rd) => Rd.flatten().map(|E| {
				let Target = Dst.join(E.file_name());
				let Old = if Merging {
					std::fs::symlink_metadata(&Target).ok().map(|Md| (Md.dev(), Md.ino()))
				} else { None };
				(E.path(), Target, Old)
			}).collect(),
			Err(E) => {
				Run.fail(Src, &E);
				return true;
			}
		};
		for (Child, mut Target, Old) in Entries {
			if let Err(E) = check_arrival(&Child, &mut Target, Old) {
				Run.fail(&Target, &E);
				continue;
			}
			if !copy_tree(&Child, &Target, Run) {
				return false;
			}
		}
		let _ = std::fs::set_permissions(Dst, std::fs::Permissions::from_mode(Md.mode() & 0o7777));
		true
	} else {
		if Dst.is_dir() && !Md.file_type().is_symlink() {
			if let Err(E) = std::fs::remove_dir_all(Dst) {
				Run.fail(Dst, &E);
				return true;
			}
		}
		match copy_file(Src, Dst, Run) {
			Ok(true) => {
				Run.step(Src);
				true
			}
			Ok(false) => false,
			Err(E) => {
				Run.fail(Src, &E);
				true
			}
		}
	}

}

fn remove_any(P: &Path) -> std::io::Result<()> {

	let Md = std::fs::symlink_metadata(P)?;
	if Md.is_dir() { std::fs::remove_dir_all(P) } else { std::fs::remove_file(P) }

}

pub fn transfer(Kind: Transfer, Sources: &[PathBuf], DestDir: &Path, Tracker: &Tracker) -> anyhow::Result<bool> {

	std::fs::create_dir_all(DestDir)?;
	let Kept;
	let Sources = if Kind == Transfer::Move {
		let Selected: HashSet<&Path> = Sources.iter().map(PathBuf::as_path).collect();
		Kept = Sources.iter().filter(|S| !S.ancestors().skip(1).any(|P| Selected.contains(P)))
			.cloned().collect::<Vec<_>>();
		Kept.as_slice()
	} else {
		Sources
	};
	let mut Replacements = std::collections::HashMap::new();
	let mut Plan: Vec<(PathBuf, PathBuf)> = Vec::new();
	let mut ConflictIndices = Vec::new();
	let mut Conflicts: Vec<Conflict> = Vec::new();
	for Src in Sources {
		let Some(Name) = Tracker.arriving_name(Src) else { continue };
		let Dst = DestDir.join(&Name);
		if Dst == *Src {
			if Kind == Transfer::Move {
				continue;
			}
			let IsDir = Src.is_dir();
			Plan.push((Src.clone(), keep_both_name(DestDir, &Name.to_string_lossy(), IsDir)));
			continue;
		}
		if DestDir.starts_with(Src) {
			anyhow::bail!("cannot put a folder inside itself: {}", Src.display());
		}
		if exists(&Dst) {
			ConflictIndices.push(Plan.len());
			let (Sm, Dm) = (std::fs::symlink_metadata(Src).ok(), std::fs::symlink_metadata(&Dst).ok());
			if let Some(Md) = &Dm {
				Replacements.insert((Src.clone(), Dst.clone()), (Md.dev(), Md.ino()));
			}
			Conflicts.push(Conflict {
				src: Src.clone(),
				dst: Dst.clone(),
				src_dir: Sm.as_ref().is_some_and(|M| M.is_dir()),
				dst_dir: Dm.as_ref().is_some_and(|M| M.is_dir()),
				src_size: Sm.as_ref().map_or(0, |M| M.len()),
				dst_size: Dm.as_ref().map_or(0, |M| M.len()),
				src_time: Sm.and_then(|M| M.modified().ok()),
				dst_time: Dm.and_then(|M| M.modified().ok()),
			});
		}
		Plan.push((Src.clone(), Dst));
	}
	if !Conflicts.is_empty() {
		let Answers = match &Tracker.ask {
			Some(Ask) => match Ask(&Conflicts) {
				Some(A) => A,
				None => return Ok(false),
			},
			None => vec![Resolve::Replace; Conflicts.len()],
		};
		let mut Skip = vec![false; Plan.len()];
		for ((C, R), I) in Conflicts.iter().zip(Answers).zip(ConflictIndices) {
			match R {
				Resolve::Replace => {
					if C.src_dir != C.dst_dir {
						let Replace = Replacements.remove(&Plan[I]);
						let (Src, Dst) = &mut Plan[I];
						check_arrival(Src, Dst, Replace)?;
						if *Dst == C.dst && exists(Dst) {
							remove_any(Dst)?;
						}
					}
				}
				Resolve::Skip => {
					Skip[I] = true;
				}
				Resolve::KeepBoth => {
					Replacements.remove(&Plan[I]);
					let Name = C.dst.file_name().unwrap_or_default().to_string_lossy().into_owned();
					Plan[I].1 = keep_both_name(DestDir, &Name, C.src_dir);
				}
				Resolve::As(Name) => {
					Replacements.remove(&Plan[I]);
					Plan[I].1 = DestDir.join(Name);
				}
			}
		}
		let mut Skipped = Skip.into_iter();
		Plan.retain(|_| !Skipped.next().unwrap());
	}

	let mut Taken = HashSet::with_capacity(Plan.len());
	for (Src, Dst) in Plan.iter_mut() {
		if Taken.contains(Dst.as_path()) {
			let Name = Dst.file_name().unwrap_or_default().to_string_lossy().into_owned();
			*Dst = free_name(DestDir, &Name, Src.is_dir(), &Taken);
		}
		Taken.insert(Dst.as_path());
	}
	drop(Taken);

	let mut Totals = Totals::default();
	for (Src, _) in &Plan {
		measure(Src, &mut Totals);
	}
	let mut Run = Run { tracker: Tracker, done_items: 0, total_items: Totals.items, done_bytes: 0, total_bytes: Totals.bytes, last_report: None, errors: Vec::new() };
	Tracker.bytes.set(0, Totals.bytes);
	(Tracker.on_progress)(Totals.items.max(1), 0, None);

	for Item in &mut Plan {
		if Run.cancelled() {
			return Ok(false);
		}
		let Replace = Replacements.remove(Item);
		if let Err(E) = check_arrival(&Item.0, &mut Item.1, Replace) {
			Run.fail(&Item.1, &E);
			continue;
		}
		let (Src, Dst) = &*Item;
		if Kind == Transfer::Move {
			if !Dst.is_dir() || !Src.is_dir() {
				if exists(Dst) && Dst.is_dir() != Src.is_dir() {
					if let Err(E) = remove_any(Dst) {
						Run.fail(Dst, &E);
						continue;
					}
				}
				match std::fs::rename(Src, Dst) {
					Ok(()) => {
						let mut T = Totals::default();
						measure(Dst, &mut T);
						Run.drop_bytes(T.bytes);
						Run.done_items = Run.done_items.saturating_add(T.items.saturating_sub(1));
						Run.step(Dst);
						Tracker.results.lock().unwrap().push((Src.clone(), Dst.clone()));
						continue;
					}
					Err(E) if E.raw_os_error() == Some(libc::EXDEV) => {}
					Err(E) => {
						Run.fail(Src, &E);
						continue;
					}
				}
			}
		}
		let Before = Run.errors.len();
		if !copy_tree(Src, Dst, &mut Run) {
			return Ok(false);
		}
		Tracker.results.lock().unwrap().push((Src.clone(), Dst.clone()));
		if Kind == Transfer::Move && Run.errors.len() == Before {
			if let Err(E) = remove_any(Src) {
				Run.fail(Src, &E);
			}
		}
	}
	if !Run.errors.is_empty() {
		anyhow::bail!("{} item(s) failed:\n{}", Run.errors.len(), Run.errors.join("\n"));
	}
	Ok(true)

}

fn delete_tree(P: &Path, Run: &mut Run) -> bool {

	if Run.cancelled() {
		return false;
	}
	let Md = match std::fs::symlink_metadata(P) {
		Ok(M) => M,
		Err(E) => {
			if E.kind() != std::io::ErrorKind::NotFound {
				Run.fail(P, &E);
			}
			return true;
		}
	};
	if Md.is_dir() {
		if let Ok(Rd) = std::fs::read_dir(P) {
			for E in Rd.flatten() {
				if !delete_tree(&E.path(), Run) {
					return false;
				}
			}
		}
		if let Err(E) = std::fs::remove_dir(P) {
			Run.fail(P, &E);
		}
	} else if let Err(E) = std::fs::remove_file(P) {
		Run.fail(P, &E);
	} else {
		Run.add_bytes(Md.len());
	}
	Run.step(P);
	true

}

pub fn delete_permanent(Paths: &[PathBuf], Tracker: &Tracker) -> anyhow::Result<bool> {

	let mut Totals = Totals::default();
	for P in Paths {
		measure(P, &mut Totals);
	}
	let mut Run = Run { tracker: Tracker, done_items: 0, total_items: Totals.items, done_bytes: 0, total_bytes: Totals.bytes, last_report: None, errors: Vec::new() };
	for P in Paths {
		if !delete_tree(P, &mut Run) {
			return Ok(false);
		}
	}
	if !Run.errors.is_empty() {
		anyhow::bail!("{} item(s) could not be deleted:\n{}", Run.errors.len(), Run.errors.join("\n"));
	}
	Ok(true)

}

fn trash_into(Trash: &fw_core::freedesktop_trash::Trash, Paths: &[PathBuf], Tracker: &Tracker) -> anyhow::Result<bool> {

	let mut Totals = Totals::default();
	for P in Paths {
		measure(P, &mut Totals);
	}
	let mut Run = Run { tracker: Tracker, done_items: 0, total_items: Totals.items, done_bytes: 0, total_bytes: Totals.bytes, last_report: None, errors: Vec::new() };
	Tracker.bytes.set(0, Totals.bytes);
	(Tracker.on_progress)(Totals.items.max(1), 0, None);
	for P in Paths {
		if Run.cancelled() {
			return Ok(false);
		}
		let mut One = Totals::default();
		measure(P, &mut One);
		match Trash.trash(std::slice::from_ref(P)).pop() {
			Some((_, Ok(Dest))) => {
				Tracker.results.lock().unwrap().push((P.clone(), Dest));
				Run.done_items = Run.done_items.saturating_add(One.items.saturating_sub(1));
				Run.add_bytes(One.bytes);
				Run.step(P);
			}
			Some((_, Err(E))) => {
				Run.fail(P, &E);
				Run.step(P);
			}
			None => {}
		}
	}
	if !Run.errors.is_empty() {
		anyhow::bail!("{} item(s) could not be moved to the trash:\n{}", Run.errors.len(), Run.errors.join("\n"));
	}
	Ok(true)

}

pub fn delete_tracked(Paths: &[PathBuf], Permanent: bool, Tracker: &Tracker) -> anyhow::Result<bool> {

	if Permanent {
		return delete_permanent(Paths, Tracker);
	}
	let Some(Trash) = fw_core::freedesktop_trash::Trash::from_env() else {
		anyhow::bail!("no home folder: the trash cannot be found");
	};
	trash_into(&Trash, Paths, Tracker)

}

#[cfg(test)]
mod tests {
	use super::*;
	use std::sync::Arc;

	fn tracker() -> Tracker {
		Tracker::new(Box::new(|_, _, _| {}), Arc::new(Default::default()))
	}

	fn scratch(Name: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-linux-ops-{Name}-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&D);
		std::fs::create_dir_all(&D).unwrap();
		D

	}

	#[test]
	fn copy_into_same_folder_keeps_both() {

		let D = scratch("same");
		std::fs::write(D.join("a.txt"), b"x").unwrap();
		let T = tracker();
		assert!(transfer(Transfer::Copy, &[D.join("a.txt")], &D, &T).unwrap());
		assert_eq!(std::fs::read(D.join("a (2).txt")).unwrap(), b"x");
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn an_item_arrives_under_the_name_asked_for() {

		let D = scratch("names5266");
		std::fs::create_dir(D.join("out")).unwrap();
		std::fs::write(D.join("photo (2).jpg"), b"mine").unwrap();
		let T = tracker();
		T.names.lock().unwrap().insert(D.join("photo (2).jpg"), "photo.jpg".into());
		assert!(transfer(Transfer::Move, &[D.join("photo (2).jpg")], &D.join("out"), &T).unwrap());
		assert_eq!(std::fs::read(D.join("out/photo.jpg")).unwrap(), b"mine");
		assert!(!D.join("photo (2).jpg").exists() && !D.join("out/photo (2).jpg").exists());
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn copy_and_move_a_tree_with_a_link() {

		let D = scratch("tree");
		std::fs::create_dir_all(D.join("src/inner")).unwrap();
		std::fs::write(D.join("src/inner/f"), b"hello").unwrap();
		std::os::unix::fs::symlink("inner/f", D.join("src/link")).unwrap();
		std::fs::create_dir(D.join("out")).unwrap();
		let T = tracker();
		assert!(transfer(Transfer::Copy, &[D.join("src")], &D.join("out"), &T).unwrap());
		assert_eq!(std::fs::read(D.join("out/src/inner/f")).unwrap(), b"hello");
		assert_eq!(std::fs::read_link(D.join("out/src/link")).unwrap(), PathBuf::from("inner/f"));
		assert_eq!(T.results.lock().unwrap().len(), 1);
		std::fs::create_dir(D.join("moved")).unwrap();
		assert!(transfer(Transfer::Move, &[D.join("src")], &D.join("moved"), &tracker()).unwrap());
		assert!(!D.join("src").exists());
		assert!(D.join("moved/src/inner/f").exists());
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn a_move_by_rename_reports_no_bytes_arriving_at_once() {

		let D = scratch("rename-bytes");
		std::fs::create_dir(D.join("out")).unwrap();
		std::fs::write(D.join("big.bin"), vec![0u8; 2 * 1024 * 1024]).unwrap();
		let T = tracker();
		assert!(transfer(Transfer::Move, &[D.join("big.bin")], &D.join("out"), &T).unwrap());
		assert!(D.join("out/big.bin").exists());
		let (Done, Total) = T.bytes.get();
		assert_eq!((Done, Total), (0, 0), "a rename writes nothing: neither the speed nor the bytes left may count it");
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn conflicts_are_asked_and_skip_is_kept() {

		let D = scratch("conflict");
		std::fs::create_dir(D.join("out")).unwrap();
		std::fs::write(D.join("a"), b"new").unwrap();
		std::fs::write(D.join("out/a"), b"old").unwrap();
		let mut T = tracker();
		T.ask = Some(Box::new(|C| {
			assert_eq!(C.len(), 1);
			Some(vec![Resolve::Skip])
		}));
		assert!(transfer(Transfer::Copy, &[D.join("a")], &D.join("out"), &T).unwrap());
		assert_eq!(std::fs::read(D.join("out/a")).unwrap(), b"old");
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn a_conflict_kept_under_a_typed_name_leaves_the_old_file() {

		let D = scratch("as");
		std::fs::create_dir(D.join("out")).unwrap();
		std::fs::write(D.join("a"), b"new").unwrap();
		std::fs::write(D.join("out/a"), b"old").unwrap();
		let mut T = tracker();
		T.ask = Some(Box::new(|_| Some(vec![Resolve::As("b".into())])));
		assert!(transfer(Transfer::Move, &[D.join("a")], &D.join("out"), &T).unwrap());
		assert_eq!(std::fs::read(D.join("out/a")).unwrap(), b"old");
		assert_eq!(std::fs::read(D.join("out/b")).unwrap(), b"new");
		assert!(!D.join("a").exists());
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn keep_both_respects_a_suffix_reserved_earlier_in_the_plan() {

		let D = scratch("planned-suffix");
		for Dir in ["left", "right", "out"] {
			std::fs::create_dir(D.join(Dir)).unwrap();
		}
		let Files = [D.join("left/a.txt"), D.join("left/a (2).txt"), D.join("right/a.txt")];
		for (I, path) in Files.iter().enumerate() {
			std::fs::write(path, [I as u8]).unwrap();
		}
		let T = tracker();
		assert!(transfer(Transfer::Copy, &Files, &D.join("out"), &T).unwrap());
		for (I, Name) in ["a.txt", "a (2).txt", "a (3).txt"].iter().enumerate() {
			assert_eq!(std::fs::read(D.join("out").join(Name)).unwrap(), [I as u8]);
		}
		assert_eq!(T.results.lock().unwrap().len(), Files.len());
		let _ = std::fs::remove_dir_all(D);

	}

	#[test]
	fn moving_siblings_with_a_common_prefix_keeps_both() {

		let D = scratch("move-prefix");
		std::fs::create_dir_all(D.join("a/inner")).unwrap();
		std::fs::write(D.join("ab"), b"neighbour").unwrap();
		std::fs::write(D.join("a/inner/item"), b"inside").unwrap();
		let Items = [D.join("a/inner/item"), D.join("ab"), D.join("a")];
		let T = tracker();
		assert!(transfer(Transfer::Move, &Items, &D.join("out"), &T).unwrap());
		assert_eq!(std::fs::read(D.join("out/ab")).unwrap(), b"neighbour");
		assert_eq!(std::fs::read(D.join("out/a/inner/item")).unwrap(), b"inside");
		assert_eq!(T.results.lock().unwrap().len(), 2);
		std::fs::remove_dir_all(D).unwrap();

	}

	#[test]
	fn conflict_choices_stay_with_their_files_when_a_row_is_skipped() {

		let D = scratch("mixed-conflicts");
		let Out = D.join("out");
		std::fs::create_dir(&Out).unwrap();
		let Paths: Vec<_> = ["a", "b", "c", "d", "e"].iter().map(|P| D.join(P)).collect();
		for P in &Paths { std::fs::write(P, P.file_name().unwrap().as_encoded_bytes()).unwrap(); }
		for Name in ["a", "c", "d", "e"] { std::fs::write(Out.join(Name), b"old").unwrap(); }
		let mut T = tracker();
		T.ask = Some(Box::new(|Cs| {
			assert_eq!(Cs.len(), 4);
			Some(vec![Resolve::Skip, Resolve::KeepBoth, Resolve::As("renamed".into()), Resolve::Replace])
		}));
		assert!(transfer(Transfer::Copy, &Paths, &Out, &T).unwrap());
		for Name in ["a", "c", "d"] { assert_eq!(std::fs::read(Out.join(Name)).unwrap(), b"old"); }
		for (Name, Text) in [("b", "b"), ("c (2)", "c"), ("renamed", "d"), ("e", "e")] {
			assert_eq!(std::fs::read(Out.join(Name)).unwrap(), Text.as_bytes());
		}
		assert_eq!(T.results.lock().unwrap().len(), 4);
		std::fs::remove_dir_all(D).unwrap();

	}

	#[test]
	fn delete_permanent_removes_a_tree() {

		let D = scratch("del");
		std::fs::create_dir_all(D.join("x/y")).unwrap();
		std::fs::write(D.join("x/y/z"), b"1").unwrap();
		assert!(delete_permanent(&[D.join("x")], &tracker()).unwrap());
		assert!(!D.join("x").exists());
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn a_late_arrival_is_kept_and_undo_records_the_actual_name() {

		let D = scratch("late-arrival");
		for (Kind, Name) in [(Transfer::Copy, "copy"), (Transfer::Move, "move")] {
			let Out = D.join(Name);
			let Src = D.join("note.txt");
			std::fs::write(&Src, b"second").unwrap();
			let First = Out.join("note.txt");
			let T = Tracker::new(Box::new(move |_, Done, _| {
				if Done == 0 {
					std::fs::write(&First, b"first").unwrap();
				}
			}), Arc::new(Default::default()));
			assert!(transfer(Kind, std::slice::from_ref(&Src), &Out, &T).unwrap());
			assert_eq!(std::fs::read(Out.join("note.txt")).unwrap(), b"first");
			assert_eq!(std::fs::read(Out.join("note (2).txt")).unwrap(), b"second");
			assert_eq!(Src.exists(), Kind == Transfer::Copy);
			assert_eq!(*T.results.lock().unwrap(), vec![(Src, Out.join("note (2).txt"))]);
		}
		std::fs::remove_dir_all(D).unwrap();

	}

	#[test]
	fn a_replace_answer_does_not_apply_to_a_new_occupant() {

		let D = scratch("changed-replacement");
		let Out = D.join("out");
		std::fs::create_dir(&Out).unwrap();
		std::fs::write(D.join("a"), b"mine").unwrap();
		std::fs::write(Out.join("a"), b"old").unwrap();
		let path = Out.clone();
		let mut T = tracker();
		T.ask = Some(Box::new(move |_| {
			std::fs::rename(path.join("a"), path.join("saved")).unwrap();
			std::fs::write(path.join("a"), b"other").unwrap();
			Some(vec![Resolve::Replace])
		}));
		assert!(transfer(Transfer::Move, &[D.join("a")], &Out, &T).unwrap());
		assert_eq!(std::fs::read(Out.join("saved")).unwrap(), b"old");
		assert_eq!(std::fs::read(Out.join("a")).unwrap(), b"other");
		assert_eq!(std::fs::read(Out.join("a (2)")).unwrap(), b"mine");
		std::fs::remove_dir_all(D).unwrap();

	}

	#[test]
	fn a_folder_merge_still_replaces_existing_children_and_keeps_unrelated_files() {

		let D = scratch("merge-alias");
		std::fs::create_dir_all(D.join("src")).unwrap();
		std::fs::create_dir_all(D.join("out/src")).unwrap();
		std::fs::write(D.join("src/a"), b"new").unwrap();
		std::fs::write(D.join("out/src/a"), b"old").unwrap();
		std::fs::write(D.join("out/src/b"), b"other").unwrap();
		assert!(transfer(Transfer::Move, &[D.join("src")], &D.join("out"), &tracker()).unwrap());
		assert_eq!(std::fs::read(D.join("out/src/a")).unwrap(), b"new");
		assert_eq!(std::fs::read(D.join("out/src/b")).unwrap(), b"other");
		std::fs::remove_dir_all(D).unwrap();

	}

	#[test]
	fn two_sources_of_one_name_both_arrive() {

		let D = scratch("twice");
		for Sub in ["a", "b", "out"] {
			std::fs::create_dir(D.join(Sub)).unwrap();
		}
		std::fs::write(D.join("a/report.txt"), b"first").unwrap();
		std::fs::write(D.join("b/report.txt"), b"second").unwrap();
		let Sources = [D.join("a/report.txt"), D.join("b/report.txt")];
		assert!(transfer(Transfer::Copy, &Sources, &D.join("out"), &tracker()).unwrap());
		assert_eq!(std::fs::read(D.join("out/report.txt")).unwrap(), b"first");
		assert_eq!(std::fs::read(D.join("out/report (2).txt")).unwrap(), b"second");
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn replacing_twice_keeps_the_second_file_beside_the_first() {

		let D = scratch("twice-replace");
		for Sub in ["a", "b", "out"] {
			std::fs::create_dir(D.join(Sub)).unwrap();
		}
		std::fs::write(D.join("a/report.txt"), b"first").unwrap();
		std::fs::write(D.join("b/report.txt"), b"second").unwrap();
		std::fs::write(D.join("out/report.txt"), b"old").unwrap();
		let mut T = tracker();
		T.ask = Some(Box::new(|C| {
			assert_eq!(C.len(), 2, "one clash for each source");
			Some(vec![Resolve::Replace; C.len()])
		}));
		let Sources = [D.join("a/report.txt"), D.join("b/report.txt")];
		assert!(transfer(Transfer::Move, &Sources, &D.join("out"), &T).unwrap());
		assert_eq!(std::fs::read(D.join("out/report.txt")).unwrap(), b"first");
		assert_eq!(std::fs::read(D.join("out/report (2).txt")).unwrap(), b"second");
		assert!(!D.join("a/report.txt").exists() && !D.join("b/report.txt").exists(), "both sources moved");
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn trashing_a_file_moves_it_to_the_trash_and_records_it() {

		let D = scratch("trash");
		let Trash = fw_core::freedesktop_trash::Trash::new(D.join("Trash"));
		let F = D.join("notes.txt");
		std::fs::write(&F, b"hello").unwrap();
		let T = tracker();
		assert!(trash_into(&Trash, &[F.clone()], &T).unwrap());
		assert!(!F.exists(), "the deleted file left its folder");
		let Items = Trash.list().unwrap();
		assert_eq!(Items.len(), 1);
		assert_eq!(Items[0].original_path, F);
		assert_eq!(Items[0].deletion_date.len(), 19, "YYYY-MM-DDTHH:MM:SS");
		let Results = T.results.lock().unwrap();
		assert_eq!(Results.len(), 1);
		assert_eq!(Results[0], (F, Items[0].trashed_path.clone()));
		assert!(T.failures.lock().unwrap().is_empty());
		drop(Results);
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn a_file_that_cannot_be_trashed_is_reported_and_the_rest_goes() {

		let D = scratch("trash-fail");
		let Trash = fw_core::freedesktop_trash::Trash::new(D.join("Trash"));
		let IsOk = D.join("ok.txt");
		std::fs::write(&IsOk, b"x").unwrap();
		let Missing = D.join("gone.txt");
		let T = tracker();
		let Failure = trash_into(&Trash, &[Missing.clone(), IsOk.clone()], &T).unwrap_err();
		assert!(Failure.to_string().contains("gone.txt"), "{Failure}");
		assert!(!IsOk.exists());
		assert_eq!(T.results.lock().unwrap().len(), 1);
		assert_eq!(T.failures.lock().unwrap().len(), 1);
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn a_folder_and_a_file_inside_it_are_moved_once() {

		let D = scratch("nested");
		std::fs::create_dir_all(D.join("src/sub")).unwrap();
		std::fs::write(D.join("src/sub/f.txt"), b"x").unwrap();
		std::fs::create_dir(D.join("out")).unwrap();
		for Sources in [[D.join("src/sub/f.txt"), D.join("src")], [D.join("src"), D.join("src/sub/f.txt")]] {
			assert!(transfer(Transfer::Move, &Sources, &D.join("out"), &tracker()).unwrap(), "{Sources:?}");
			assert_eq!(std::fs::read(D.join("out/src/sub/f.txt")).unwrap(), b"x");
			std::fs::rename(D.join("out/src"), D.join("src")).unwrap();
		}
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn a_failed_move_keeps_the_file_it_would_have_replaced() {

		let D = scratch("move-fails");
		std::fs::create_dir(D.join("out")).unwrap();
		std::fs::write(D.join("a"), b"new").unwrap();
		std::fs::write(D.join("out/a"), b"old").unwrap();
		let Src = D.join("a");
		let Vanish = Src.clone();
		let mut T = tracker();
		T.ask = Some(Box::new(move |_| {
			std::fs::remove_file(&Vanish).unwrap();
			Some(vec![Resolve::Replace])
		}));
		assert!(transfer(Transfer::Move, &[Src], &D.join("out"), &T).is_err());
		assert_eq!(std::fs::read(D.join("out/a")).unwrap(), b"old", "a failed move leaves the destination as it was");
		let _ = std::fs::remove_dir_all(&D);

	}

	#[test]
	fn progress_reports_total_before_done_and_emits_mid_file_chunks() {

		let D = scratch("progress-order");
		std::fs::create_dir(D.join("out")).unwrap();
		std::fs::write(D.join("a"), b"1").unwrap();
		std::fs::write(D.join("b"), b"2").unwrap();
		let Reports = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(u32, u32)>::new()));
		let Seen = Reports.clone();
		let T = Tracker::new(
			Box::new(move |Total, Done, _| {
				Seen.lock().unwrap().push((Total, Done));
			}),
			std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
		);
		assert!(transfer(Transfer::Copy, &[D.join("a"), D.join("b")], &D.join("out"), &T).unwrap());
		let Reports = Reports.lock().unwrap();
		assert_eq!(Reports.first().copied(), Some((2, 0)));
		assert_eq!(Reports.last().copied(), Some((2, 2)));
		assert!(Reports.iter().all(|&(Total, Done)| Total == 2 && Done <= Total), "{Reports:?}");
		drop(Reports);

		let Big = D.join("big.bin");
		let Size = (2 << 20) as u64;
		std::fs::write(&Big, vec![0xAB; Size as usize]).unwrap();
		let Bytes = Arc::new(crate::fileops::ByteProgress::default());
		let ChunkReports = Arc::new(std::sync::Mutex::new(Vec::<(u32, u32, Option<String>, (u64, u64))>::new()));
		let SeenChunks = ChunkReports.clone();
		let BytesRead = Bytes.clone();
		let mut T2 = Tracker::new(
			Box::new(move |Total, Done, Name| {
				SeenChunks.lock().unwrap().push((Total, Done, Name, BytesRead.get()));
			}),
			Arc::new(std::sync::atomic::AtomicBool::new(false)),
		);
		T2.bytes = Bytes;
		assert!(transfer(Transfer::Copy, &[Big], &D.join("out"), &T2).unwrap());
		let ChunkReports = ChunkReports.lock().unwrap();
		assert!(
			ChunkReports.iter().any(|(Total, Done, Name, (bd, bt))| {
				*Total == 1 && *Done == 0 && Name.as_deref() == Some("big.bin") && *bd > 0 && *bd < *bt
			}),
			"expected a mid-file progress report with partial bytes: {ChunkReports:?}"
		);
		assert_eq!(ChunkReports.last().map(|(Total, Done, _, b)| (*Total, *Done, *b)), Some((1, 1, (Size, Size))));
		let _ = std::fs::remove_dir_all(&D);

	}
}

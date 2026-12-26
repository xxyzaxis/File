use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;

use anyhow::{Context, Result};

use super::{quarantine, timeconv, unique_path};

pub(crate) const SMALL: u64 = 4 << 20;
pub(crate) fn threads() -> usize {
	std::thread::available_parallelism().map_or(8, |N| N.get() * 2).clamp(4, 32)
}

const BUDGET: u64 = 64 << 20;

struct Job {
	wanted: PathBuf,
	data: Vec<u8>,
	mtime: Option<SystemTime>,
	mode: Option<u32>,
}

#[derive(Default)]
struct Shared {
	files: AtomicU64,
	bytes: AtomicU64,
	renamed: AtomicU64,
	error: Mutex<Option<anyhow::Error>>,
	failed: AtomicBool,
	stop: AtomicBool,
	queued: Mutex<u64>,
	room: Condvar,
	mark: crate::zone::Mark,
	made: Mutex<HashSet<PathBuf>>,
}

pub(crate) struct ParWriter {
	tx: Option<SyncSender<Job>>,
	threads: Vec<std::thread::JoinHandle<()>>,
	sh: Arc<Shared>,
}

pub(crate) fn write_new(Wanted: &Path, Data: &[u8], Mtime: Option<SystemTime>, Mode: Option<u32>, Mark: &crate::zone::Mark, Made: &Mutex<HashSet<PathBuf>>) -> Result<bool> {

	if let Some(Parent) = Wanted.parent() {
		if !Made.lock().unwrap().contains(Parent) {
			quarantine::create_dir_all(Mark, Parent).with_context(|| crate::tr::tr("Klasör oluşturulamadı: {path}").replace("{path}", &Parent.display().to_string()))?;
			Made.lock().unwrap().insert(Parent.to_path_buf());
		}
	}
	let mut Target = Wanted.to_path_buf();
	let mut File = loop {
		match fs::OpenOptions::new().write(true).create_new(true).open(&Target) {
			Ok(F) => break F,
			Err(E) if E.kind() == std::io::ErrorKind::AlreadyExists => {
				let Next = unique_path(Wanted, true);
				if Next == Target {
					return Err(E).with_context(|| crate::tr::tr("Dosya oluşturulamadı: {path}").replace("{path}", &Target.display().to_string()));
				}
				Target = Next;
			}
			Err(E) => return Err(E).with_context(|| crate::tr::tr("Dosya oluşturulamadı: {path}").replace("{path}", &Target.display().to_string())),
		}
	};
	let Mode = quarantine::file(Mark, &File, Mode);
	let Res = File.write_all(Data).with_context(|| crate::tr::tr("Yazılamadı: {path}").replace("{path}", &Target.display().to_string()));
	if Res.is_ok() {
		crate::zone::put(Mark, &Target);
		if let Some(T) = Mtime {
			timeconv::set_created(&File, T);
			let _ = File.set_modified(T);
		}
		super::links::set_mode(&File, Mode);
	}
	drop(File);
	if let Err(E) = Res {
		let _ = fs::remove_file(&Target);
		return Err(E);
	}
	Ok(Target != Wanted)

}

impl ParWriter {
	pub(crate) fn new(Threads: usize) -> Self {

		let Sh = Arc::new(Shared { mark: crate::MARK.with(|M| M.borrow().clone()), ..Default::default() });
		let (Tx, Rx) = sync_channel::<Job>(1024);
		let Rx = Arc::new(Mutex::new(Rx));
		let Threads = (0..Threads.max(1))
			.map(|I| {
				let (Rx, Sh) = (Rx.clone(), Sh.clone());
				std::thread::Builder::new().name(format!("fw-unpack-write-{I}")).spawn(move || worker(&Rx, &Sh)).expect("writer thread")
			})
			.collect();
		Self { tx: Some(Tx), threads: Threads, sh: Sh }

	}

	pub(crate) fn submit(&self, Wanted: PathBuf, Data: Vec<u8>, Mtime: Option<SystemTime>, Mode: Option<u32>) -> Result<()> {

		self.check()?;
		let N = Data.len() as u64;
		{
			let mut Q = self.sh.queued.lock().unwrap();
			while *Q > 0 && *Q + N > BUDGET && !self.sh.failed.load(Ordering::Relaxed) {
				Q = self.sh.room.wait(Q).unwrap();
			}
			*Q += N;
		}
		self.check()?;
		if let Some(Tx) = &self.tx {
			Tx.send(Job { wanted: Wanted, data: Data, mtime: Mtime, mode: Mode }).map_err(|_| anyhow::anyhow!(crate::tr::tr("yazıcı durdu")))?;
		}
		Ok(())

	}

	pub(crate) fn check(&self) -> Result<()> {

		if self.sh.failed.load(Ordering::Relaxed) {
			if let Some(E) = self.sh.error.lock().unwrap().take() {
				return Err(E);
			}
			anyhow::bail!(crate::tr::tr("Yazma hatası"));
		}
		Ok(())

	}

	pub(crate) fn abandon(&self) {
		self.sh.stop.store(true, Ordering::Relaxed);
	}

	pub(crate) fn finish(mut self) -> Result<(u64, u64, u64)> {

		self.tx.take();
		for T in self.threads.drain(..) {
			let _ = T.join();
		}
		self.check()?;
		let Sh = &self.sh;
		Ok((Sh.files.load(Ordering::Relaxed), Sh.bytes.load(Ordering::Relaxed), Sh.renamed.load(Ordering::Relaxed)))

	}
}

impl Drop for ParWriter {
	fn drop(&mut self) {

		self.sh.stop.store(true, Ordering::Relaxed);
		self.tx.take();
		for T in self.threads.drain(..) {
			let _ = T.join();
		}

	}
}

fn worker(Rx: &Mutex<Receiver<Job>>, Sh: &Shared) {
	loop {
		let Job = match Rx.lock().unwrap().recv() {
			Ok(J) => J,
			Err(_) => return,
		};
		let N = Job.data.len() as u64;
		if !Sh.stop.load(Ordering::Relaxed) && !Sh.failed.load(Ordering::Relaxed) {
			match write_new(&Job.wanted, &Job.data, Job.mtime, Job.mode, &Sh.mark, &Sh.made) {
				Ok(Renamed) => {
					Sh.files.fetch_add(1, Ordering::Relaxed);
					Sh.bytes.fetch_add(N, Ordering::Relaxed);
					if Renamed {
						Sh.renamed.fetch_add(1, Ordering::Relaxed);
					}
				}
				Err(E) => {
					let mut Slot = Sh.error.lock().unwrap();
					if Slot.is_none() {
						*Slot = Some(E);
					}
					Sh.failed.store(true, Ordering::Relaxed);
				}
			}
		}
		drop(Job);
		*Sh.queued.lock().unwrap() -= N;
		Sh.room.notify_all();
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn tmp(Tag: &str) -> PathBuf {

		let D = std::env::temp_dir().join(format!("fw-parwrite-{Tag}-{}", std::process::id()));
		let _ = fs::remove_dir_all(&D);
		fs::create_dir_all(&D).unwrap();
		D

	}

	#[test]
	fn writes_everything_and_renames_clashes() {

		let D = tmp("ok");
		let Pw = ParWriter::new(8);
		for I in 0..500u32 {
			Pw.submit(D.join(format!("a/b{}/f{I}.txt", I % 7)), format!("içerik {I}").into_bytes(), None, None).unwrap();
		}
		for K in 0..3u8 {
			Pw.submit(D.join("aynı.txt"), vec![K; 10], None, None).unwrap();
		}
		let (Files, Bytes, Renamed) = Pw.finish().unwrap();
		assert_eq!((Files, Renamed), (503, 2));
		assert!(Bytes > 0);
		assert_eq!(fs::read(D.join("a/b3/f10.txt")).unwrap(), b"i\xc3\xa7erik 10");
		let mut Got: Vec<Vec<u8>> = ["aynı.txt", "aynı (2).txt", "aynı (3).txt"].iter().map(|N| fs::read(D.join(N)).unwrap()).collect();
		Got.sort();
		assert_eq!(Got, vec![vec![0u8; 10], vec![1u8; 10], vec![2u8; 10]]);
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn an_error_reaches_the_reader() {

		let D = tmp("err");
		fs::write(D.join("dosya"), b"x").unwrap();
		let Pw = ParWriter::new(4);
		Pw.submit(D.join("dosya/içinde.txt"), b"y".to_vec(), None, None).unwrap();
		let Failure = Pw.finish().unwrap_err();
		assert!(format!("{Failure:#}").contains("Klasör oluşturulamadı"), "{Failure:#}");
		let _ = fs::remove_dir_all(&D);

	}

	#[test]
	fn abandon_and_drop_do_not_hang() {

		let D = tmp("drop");
		let Pw = ParWriter::new(2);
		for I in 0..200u32 {
			Pw.submit(D.join(format!("f{I}")), vec![0; 1000], None, None).unwrap();
		}
		Pw.abandon();
		drop(Pw);
		let _ = fs::remove_dir_all(&D);

	}
}

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{Context, Result};

use super::{Cancelled, ExtractStats, PasswordError, Progress, links, names, parwrite, quarantine, sanitize, timeconv};

pub(crate) fn map_err(E: rarchive::Error) -> anyhow::Error {
	match E {
		rarchive::Error::NeedPassword => PasswordError::Required.into(),
		rarchive::Error::BadPassword => PasswordError::Wrong.into(),
		E => anyhow::anyhow!(describe(&E)),
	}
}

pub(crate) fn describe(E: &rarchive::Error) -> String {

	use rarchive::Error as E;
	match E {
		E::Io(X) => crate::tr::tr("Arşiv dosyası okunamadı: {error}").replace("{error}", &X.to_string()),
		E::NotArchive => crate::tr::tr("Bu dosya bir arşiv değil ya da başı bozuk.").into(),
		E::OldFormat => crate::tr::tr("Bu, RAR 1.3/1.4 biçiminde çok eski bir arşiv (1990'lar); foldwick bu biçimi açmıyor. WinRAR ya da 7-Zip açabilir.").into(),
		E::Unsupported(What) => unsupported(What),
		E::Corrupt(What) => crate::tr::tr("Arşiv bozuk ya da yarım inmiş; yeniden indirmeyi deneyin. (Ayrıntı: {what})").replace("{what}", What),
		E::BadChecksum(Name) => crate::tr::tr("\"{name}\" bozuk çıktı (sağlama tutmuyor). Arşiv hasarlı olabilir; yeniden indirmeyi deneyin.").replace("{name}", Name),
		E::NeedPassword => crate::tr::tr("Bu arşiv parola ile korunuyor.").into(),
		E::BadPassword => crate::tr::tr("Parola yanlış.").into(),
	}

}

fn unsupported(What: &str) -> String {

	let Feature = match What {
		"old RAR encryption" => {
			return crate::tr::tr("Bu arşiv RAR 1.5/2.0'ın eski şifrelemesini kullanıyor; foldwick bunu açmıyor. WinRAR ya da 7-Zip açabilir.").into();
		}
		"missing volume" => {
			return crate::tr::tr("Çok parçalı arşivin bir parçası eksik. Bütün parçaları (.part1.rar, .part2.rar… ya da .rar, .r00, .r01…) aynı klasöre koyup tekrar deneyin.").into();
		}
		"dictionary larger than 4 GB" => crate::tr::tr("4 GB'tan büyük sözlük (RAR 7)"),
		"RAR compression method" | "unknown RAR 5 compression version" => crate::tr::tr("bilinmeyen RAR sıkıştırma yöntemi"),
		"ZIP volume set" => crate::tr::tr("parçalara bölünmüş ZIP"),
		"ZIP compression or encryption method" | "ZIP compression method" => crate::tr::tr("ZIP sıkıştırma ya da şifreleme yöntemi (PKWARE güçlü şifreleme olabilir)"),
		"ZIP AES strength" => crate::tr::tr("ZIP AES şifreleme gücü"),
		"encryption version" | "encryption method" => crate::tr::tr("şifreleme yöntemi"),
		"members of unknown size" => crate::tr::tr("boyutu kayıtlı olmayan dosyalar"),
		"unknown header type" => crate::tr::tr("bilinmeyen başlık türü"),
		W if W.starts_with("7z") => crate::tr::tr("7z sıkıştırma yöntemi ya da başlık biçimi"),
		Other => Other,
	};
	crate::tr::tr("Bu arşiv henüz desteklenmeyen bir özellik kullanıyor: {feature}.").replace("{feature}", Feature)

}

pub(crate) fn mtime(E: &rarchive::Entry) -> Option<std::time::SystemTime> {
	E.mtime.or_else(|| {
		let T = E.dos_time?;
		let (Y, Mo, D) = ((T >> 25) as u16 + 1980, ((T >> 21) & 15) as u8, ((T >> 16) & 31) as u8);
		let (H, Mi, S) = (((T >> 11) & 31) as u8, ((T >> 5) & 63) as u8, ((T & 31) * 2) as u8);
		timeconv::dos_local_to_systemtime(Y, Mo, D, H, Mi, S)
	})
}

struct Shared<'a> {
	dest: &'a Path,
	names: &'a names::Names,
	only: &'a crate::Only,
	rar: bool,
	max: u64,
	mark: crate::zone::Mark,
	done: AtomicU64,
	cancel: AtomicBool,
	stats: Mutex<ExtractStats>,
	current: Mutex<String>,
	error: Mutex<Option<anyhow::Error>>,
	relinked: Mutex<std::collections::HashMap<std::path::PathBuf, std::path::PathBuf>>,
	reporting: AtomicU64,
	born: std::time::Instant,
	links: Mutex<links::Links>,
	new_dirs: std::collections::HashSet<PathBuf>,
	collision: crate::collision::CollisionFilter,
	entry_base: usize,
	entry_len: usize,
}

const HOLD_AFTER_MS: u64 = 150;

impl Shared<'_> {
	fn now_ms(&self) -> u64 {
		self.born.elapsed().as_millis() as u64 + 1
	}

	fn hold(&self) {
		loop {
			let Since = self.reporting.load(Ordering::Relaxed);
			if Since == 0 || self.now_ms().saturating_sub(Since) < HOLD_AFTER_MS || self.cancel.load(Ordering::Relaxed) {
				return;
			}
			std::thread::sleep(std::time::Duration::from_millis(20));
		}
	}
}

struct DiskSink<'a> {
	sh: &'a Shared<'a>,
	open: Option<OpenFile>,
	pool: Option<&'a parwrite::ParWriter>,
	small: Option<SmallFile>,
	link: Option<(PathBuf, Vec<u8>)>,
}

struct SmallFile {
	wanted: PathBuf,
	mtime: Option<std::time::SystemTime>,
	mode: Option<u32>,
	data: Vec<u8>,
}

struct OpenFile {
	w: BufWriter<File>,
	target: PathBuf,
	over: Option<PathBuf>,
	mtime: Option<std::time::SystemTime>,
	mode: Option<u32>,
	written: u64,
}

impl DiskSink<'_> {
	fn fail(&self, E: anyhow::Error) -> io::Error {

		self.sh.error.lock().unwrap().get_or_insert(E);
		io::Error::other("extraction stopped")

	}

	fn check_cancel(&self) -> io::Result<()> {

		self.sh.hold();
		if self.sh.cancel.load(Ordering::Relaxed) { Err(self.fail(Cancelled.into())) } else { Ok(()) }

	}
}

#[cfg_attr(not(windows), allow(dead_code))]
struct IoPriority(i32, i32);

#[cfg(not(windows))]
impl IoPriority {
	fn raise() -> Self {
		IoPriority(0, 0)
	}
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
	fn GetCurrentThread() -> isize;
	fn GetThreadPriority(thread: isize) -> i32;
	fn SetThreadPriority(thread: isize, priority: i32) -> i32;
	fn GetThreadPriorityBoost(thread: isize, disabled: *mut i32) -> i32;
	fn SetThreadPriorityBoost(thread: isize, disable: i32) -> i32;
}

#[cfg(windows)]
impl IoPriority {
	fn raise() -> Self {
		unsafe {
			let T = GetCurrentThread();
			let Old = GetThreadPriority(T);
			let mut NoBoost = 0;
			GetThreadPriorityBoost(T, &mut NoBoost);
			if Old < 0 {
				SetThreadPriority(T, 0);
			}
			if NoBoost != 0 {
				SetThreadPriorityBoost(T, 0);
			}
			IoPriority(Old, NoBoost)
		}
	}
}

#[cfg(windows)]
impl Drop for IoPriority {
	fn drop(&mut self) {
		unsafe {
			if self.0 < 0 {
				SetThreadPriority(GetCurrentThread(), self.0);
			}
			if self.1 != 0 {
				SetThreadPriorityBoost(GetCurrentThread(), 1);
			}
		}
	}
}

impl rarchive::Sink for DiskSink<'_> {
	fn begin(&mut self, E: &rarchive::Entry) -> io::Result<bool> {

		self.check_cancel()?;
		let _io = IoPriority::raise();
		let Name = self.sh.names.of_entry(E);
		let Rel = match sanitize(&Name) {
			Ok(Some(R)) => R,
			Ok(None) => return Ok(false),
			Err(X) => return Err(self.fail(X)),
		};
		if !self.sh.only.wants(&Rel) {
			return Ok(false);
		}
		let Attributes = if self.sh.rar { links::attributes_of_rar(E) } else { E.attributes };
		if E.is_link {
			if links::is_link(Attributes) && links::can_make(E.size) {
				self.link = Some((Rel, Vec::new()));
				return Ok(true);
			}
			self.sh.stats.lock().unwrap().skipped += 1;
			return Ok(false);
		}
		let Order = {
			let Addr = E as *const rarchive::Entry as usize;
			let Stride = std::mem::size_of::<rarchive::Entry>();
			Addr.checked_sub(self.sh.entry_base)
				.filter(|Off| Off % Stride == 0)
				.map(|Off| Off / Stride)
				.filter(|&I| I < self.sh.entry_len)
		};
		if !self.sh.collision.admits(&Rel, E.is_dir, Order) {
			return Ok(false);
		}
		let Mode = links::mode_of(Attributes);
		let At = {
			let mut Relinked = self.sh.relinked.lock().unwrap_or_else(|P| P.into_inner());
			match crate::unlinked(self.sh.dest, &Rel, E.is_dir, &mut Relinked) {
				Ok(R) => R,
				Err(X) => {
					drop(Relinked);
					return Err(self.fail(X));
				}
			}
		};
		let (Wanted, Over) = self.sh.only.settle(&Rel, self.sh.dest.join(&At));
		if E.is_dir {
			quarantine::create_dir_all(&self.sh.mark, &Wanted)
				.map_err(|X| self.fail(anyhow::Error::new(X).context(crate::tr::tr("Klasör oluşturulamadı: {path}").replace("{path}", &Wanted.display().to_string()))))?;
			if self.sh.new_dirs.contains(&Rel) && let Ok(Made) = File::open(&Wanted) {
				links::set_mode(&Made, Mode);
			}
			self.sh.stats.lock().unwrap().dirs += 1;
			return Ok(false);
		}
		let YieldsName = self.sh.collision.file_yields_name(&Rel);
		let NextFree = |P: &Path| if YieldsName { super::numbered_path(P, true) } else { super::unique_path(P, true) };
		if self.pool.is_some() && !Over && !YieldsName && E.size <= parwrite::SMALL {
			*self.sh.current.lock().unwrap() = Name;
			self.small = Some(SmallFile { wanted: Wanted, mtime: mtime(E), mode: Mode, data: Vec::with_capacity(E.size as usize) });
			return Ok(true);
		}
		if let Some(Parent) = Wanted.parent() {
			quarantine::create_dir_all(&self.sh.mark, Parent)
				.map_err(|X| self.fail(anyhow::Error::new(X).context(crate::tr::tr("Klasör oluşturulamadı: {path}").replace("{path}", &Parent.display().to_string()))))?;
		}
		let mut Target = NextFree(&Wanted);
		let file = loop {
			match std::fs::OpenOptions::new().write(true).create_new(true).open(&Target) {
				Ok(F) => break F,
				Err(X) if X.kind() == io::ErrorKind::AlreadyExists && NextFree(&Wanted) != Target => {
					Target = NextFree(&Wanted)
				}
				Err(X) => {
					return Err(self.fail(anyhow::Error::new(X).context(crate::tr::tr("Dosya oluşturulamadı: {path}").replace("{path}", &Target.display().to_string()))));
				}
			}
		};
		let Mode = quarantine::file(&self.sh.mark, &file, Mode);
		if Target != Wanted && !Over {
			self.sh.stats.lock().unwrap().renamed += 1;
		}
		*self.sh.current.lock().unwrap() = Name;
		let Over = (Over && Target != Wanted).then_some(Wanted);
		self.open = Some(OpenFile { w: BufWriter::with_capacity(1 << 20, file), target: Target, over: Over, mtime: mtime(E), mode: Mode, written: 0 });
		Ok(true)

	}

	fn data(&mut self, B: &[u8]) -> io::Result<()> {

		self.check_cancel()?;
		if let Some((_, To)) = self.link.as_mut() {
			To.extend_from_slice(B);
		} else if let Some(S) = self.small.as_mut() {
			S.data.extend_from_slice(B);
		} else if let Some(O) = self.open.as_mut() {
			if let Err(X) = O.w.write_all(B) {
				let Target = O.target.display().to_string();
				return Err(self.fail(anyhow::Error::new(X).context(crate::tr::tr("Yazılamadı: {target}").replace("{target}", &Target.to_string()))));
			}
			O.written += B.len() as u64;
		}
		let Done = self.sh.done.fetch_add(B.len() as u64, Ordering::Relaxed) + B.len() as u64;
		if Done > self.sh.max {
			return Err(self.fail(crate::too_big()));
		}
		Ok(())

	}

	fn end(&mut self, _: &rarchive::Entry) -> io::Result<()> {

		if let Some((Rel, To)) = self.link.take() {
			self.sh.links.lock().unwrap().add(Rel, To);
			return Ok(());
		}
		if let (Some(S), Some(Pool)) = (self.small.take(), self.pool) {
			return Pool.submit(S.wanted, S.data, S.mtime, S.mode).map_err(|X| self.fail(X));
		}
		let Some(O) = self.open.take() else { return Ok(()) };
		let _io = IoPriority::raise();
		let Target = O.target.clone();
		let file = match O.w.into_inner() {
			Ok(F) => F,
			Err(X) => {
				let _ = std::fs::remove_file(&Target);
				return Err(self.fail(anyhow::Error::new(X.into_error()).context(crate::tr::tr("Yazılamadı: {path}").replace("{path}", &Target.display().to_string()))));
			}
		};
		crate::zone::put(&self.sh.mark, &Target);
		if let Some(T) = O.mtime {
			timeconv::set_created(&file, T);
			let _ = file.set_modified(T);
		}
		links::set_mode(&file, O.mode);
		drop(file);
		if let Some(Err(X)) = O.over.map(|Old| crate::put_over(&Target, &Old)) {
			let _ = std::fs::remove_file(&Target);
			return Err(self.fail(X));
		}
		let mut St = self.sh.stats.lock().unwrap();
		St.files += 1;
		St.bytes += O.written;
		Ok(())

	}
}

impl Drop for DiskSink<'_> {
	fn drop(&mut self) {
		if let Some(O) = self.open.take() {
			drop(O.w);
			let _ = std::fs::remove_file(&O.target);
		}
	}
}

#[cfg(windows)]
fn free_bytes(Dir: &Path) -> Option<u64> {

	use std::os::windows::ffi::OsStrExt;
	let W: Vec<u16> = Dir.as_os_str().encode_wide().chain(Some(0)).collect();
	let mut Free = 0u64;
	unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(windows::core::PCWSTR(W.as_ptr()), Some(&mut Free), None, None) }.ok()?;
	Some(Free)

}

#[cfg(not(windows))]
fn free_bytes(_: &Path) -> Option<u64> {
	None
}

fn room(Need: u64, Free: Option<u64>) -> Result<()> {

	let Some(Free) = Free.filter(|&F| Need > F) else { return Ok(()) };
	let Gb = |N: u64| format!("{:.2} GB", N as f64 / (1u64 << 30) as f64);
	Err(anyhow::anyhow!(crate::tr::tr("Yeterli yer yok: arşiv {need} olarak açılıyor, hedefte {free} boş yer var.").replace("{need}", &Gb(Need)).replace("{free}", &Gb(Free))))

}

#[cfg(test)]
mod hold_tests {
	use super::{HOLD_AFTER_MS, Shared};
	use std::sync::atomic::Ordering;
	use std::time::{Duration, Instant};

	fn shared<'a>(Dest: &'a std::path::Path, only: &'a crate::Only) -> Shared<'a> {
		Shared {
			dest: Dest,
			names: Box::leak(Box::default()),
			only,
			rar: false,
			max: u64::MAX,
			mark: None,
			done: Default::default(),
			cancel: Default::default(),
			stats: Default::default(),
			current: Default::default(),
			error: Default::default(),
			relinked: Default::default(),
			collision: Default::default(),
			entry_base: 0,
			entry_len: 0,
			reporting: Default::default(),
			born: Instant::now() - Duration::from_secs(10),
			links: Default::default(),
			new_dirs: Default::default(),
		}
	}

	#[test]
	fn a_writer_waits_while_the_progress_callback_is_held_and_not_otherwise() {

		let only = crate::Only::default();
		let Sh = shared(std::path::Path::new("."), &only);
		let T = Instant::now();
		Sh.hold();
		Sh.reporting.store(Sh.now_ms(), Ordering::Relaxed);
		Sh.hold();
		assert!(T.elapsed() < Duration::from_millis(HOLD_AFTER_MS), "an ordinary report must not hold a writer");
		Sh.reporting.store(Sh.now_ms() - HOLD_AFTER_MS - 50, Ordering::Relaxed);
		std::thread::scope(|S| {
			let T = Instant::now();
			S.spawn(|| {
				std::thread::sleep(Duration::from_millis(300));
				Sh.reporting.store(0, Ordering::Relaxed);
			});
			Sh.hold();
			assert!(T.elapsed() >= Duration::from_millis(250), "the writer went on while the card was paused");
		});
		Sh.reporting.store(Sh.now_ms() - HOLD_AFTER_MS - 50, Ordering::Relaxed);
		Sh.cancel.store(true, Ordering::Relaxed);
		let T = Instant::now();
		Sh.hold();
		assert!(T.elapsed() < Duration::from_millis(100));

	}
}

#[cfg(test)]
mod room_tests {
	use super::room;

	#[test]
	fn refuses_only_when_it_is_known_not_to_fit() {

		assert!(room(10, Some(9)).is_err());
		assert!(room(10, Some(10)).is_ok());
		assert!(room(10, None).is_ok(), "unknown free space: go ahead as before");
		let E = room(9 << 30, Some(8 << 30)).unwrap_err().to_string();
		assert!(E.contains("9.00 GB") && E.contains("8.00 GB"), "{E}");

	}
}

pub(crate) fn extract(
	A: rarchive::Archive,
	Rar: bool,
	Dest: &Path,
	only: &crate::Only,
	Collision: &crate::collision::CollisionFilter,
	progress: &mut dyn FnMut(Progress),
	cancelled: &dyn Fn() -> bool,
) -> Result<ExtractStats> {

	let names = names::Names::of(&A);
	let (mut Total, mut Small) = (0u64, 0usize);
	let mut NewDirs = std::collections::HashSet::new();
	for E in A.entries() {
		let Rel = sanitize(&names.of_entry(E))?;
		if E.is_dir && links::mode_of(if Rar { links::attributes_of_rar(E) } else { E.attributes }).is_some() && let Some(R) = Rel.as_deref() && std::fs::symlink_metadata(Dest.join(R)).is_err() {
			NewDirs.insert(R.to_path_buf());
		}
		if !E.is_dir && Rel.as_deref().is_some_and(|R| only.wants(R)) {
			Total += E.size;
			Small += (E.size <= parwrite::SMALL) as usize;
		}
	}
	std::fs::create_dir_all(Dest).with_context(|| crate::tr::tr("Klasör oluşturulamadı: {path}").replace("{path}", &Dest.display().to_string()))?;
	let Free = free_bytes(Dest);
	if room(Total, Free).is_err() {
		let mut Taken = 0u64;
		for E in A.entries() {
			if let Ok(Some(Rel)) = sanitize(&names.of_entry(E))
				&& !E.is_dir
				&& only.wants(&Rel)
				&& let Ok(M) = std::fs::metadata(Dest.join(&Rel))
			{
				Taken = Taken.saturating_add(M.len());
			}
		}
		room(Total, Free.map(|F| F.saturating_add(Taken)))?;
	}
	let Sh = Shared {
		dest: Dest,
		names: &names,
		only,
		rar: Rar,
		max: crate::MAX_BYTES.with(|M| M.get()),
		mark: crate::MARK.with(|M| M.borrow().clone()),
		done: AtomicU64::new(0),
		cancel: AtomicBool::new(cancelled()),
		stats: Mutex::new(ExtractStats::default()),
		current: Mutex::new(String::new()),
		error: Mutex::new(None),
		relinked: Mutex::new(std::collections::HashMap::new()),
		reporting: AtomicU64::new(0),
		born: std::time::Instant::now(),
		links: Mutex::default(),
		new_dirs: NewDirs,
		collision: Collision.clone(),
		entry_base: A.entries().as_ptr() as usize,
		entry_len: A.entries().len(),
	};
	let Report = |progress: &mut dyn FnMut(Progress), Sh: &Shared| {
		let Current = Sh.current.lock().unwrap().clone();
		Sh.reporting.store(Sh.now_ms(), Ordering::Relaxed);
		progress(Progress { done_bytes: Sh.done.load(Ordering::Relaxed), total_bytes: Total, current: Current });
		Sh.reporting.store(0, Ordering::Relaxed);
	};
	let Pool = (A.is_solid() && Small > 1).then(|| parwrite::ParWriter::new(parwrite::threads().min(Small)));
	let result = std::thread::scope(|S| {
		let (Tx, Rx) = std::sync::mpsc::channel();
		let (A, Sh) = (&A, &Sh);
		S.spawn(move || {
			let mut R = A.extract_parallel(rarchive::threads(), || DiskSink { sh: Sh, open: None, pool: Pool.as_ref(), small: None, link: None });
			if let Some(Pool) = Pool {
				if R.is_err() {
					Pool.abandon();
				}
				match Pool.finish() {
					Ok((Files, Bytes, Renamed)) => {
						let mut St = Sh.stats.lock().unwrap();
						St.files += Files;
						St.bytes += Bytes;
						St.renamed += Renamed;
					}
					Err(X) => {
						Sh.error.lock().unwrap().get_or_insert(X);
						R = R.and(Err(rarchive::Error::Io(io::Error::other("writing stopped"))));
					}
				}
			}
			let _ = Tx.send(R);
		});
		loop {
			match Rx.recv_timeout(std::time::Duration::from_millis(25)) {
				Ok(R) => break R,
				Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
					if cancelled() {
						Sh.cancel.store(true, Ordering::Relaxed);
					}
					Report(progress, Sh);
				}
				Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break Err(rarchive::Error::Corrupt("extraction thread ended")),
			}
		}
	});
	if let Err(E) = result {
		if let Some(Own) = Sh.error.lock().unwrap().take() {
			return Err(Own);
		}
		return Err(map_err(E));
	}
	*Sh.current.lock().unwrap() = String::new();
	Report(progress, &Sh);
	let mut Stats = Sh.stats.into_inner().unwrap();
	Sh.links.into_inner().unwrap().make(Dest, only, &Sh.mark, &mut Sh.relinked.into_inner().unwrap(), &mut Stats)?;
	Ok(Stats)

}
